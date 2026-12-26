//! 画面の WebView2 のプロセスが落ちたときに、画面を作り直す。バックエンドは動き続け、作り直した画面には、読み込み直した
//! 画面と同じように今の状態を送る (backend.rs の connect_backend)。VR 画面は、メイン画面が読み込まれると作り直す
//! (VrPanelSyncController)。描画の補助のプロセス (GPU など) は WebView2 が自分で起動し直すので数えない。
//! メイン画面が落ちずに固まったら VRCT を終える (watch_answers)。
use crate::{backend, startup_log};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, WebviewWindow, WebviewWindowBuilder};
use webview2_com::{ExecuteScriptCompletedHandler, Microsoft::Web::WebView2::Win32::*, ProcessFailedEventHandler};
use windows::core::{w, Result};

/// この時間にこの回数まで作り直す。超えたら、設定を保存して VRCT を終える
const LIMIT: (usize, Duration) = (3, Duration::from_secs(600));
static FAILURES: Mutex<Failures> = Mutex::new(Failures { times: Vec::new(), given_up: false });
/// 進んでいるメインの窓の入れ替えの数。ある間は、窓がなくなっても VRCT を終えない
static REPLACING: AtomicUsize = AtomicUsize::new(0);

pub fn is_replacing() -> bool {
    REPLACING.load(SeqCst) > 0
}

/// 入れ替えの間だけ持つ。重なっても、最後の 1 つが終わるまで続く
struct Replacing;

impl Replacing {
    fn begin() -> Self {
        REPLACING.fetch_add(1, SeqCst);
        Self
    }
}

impl Drop for Replacing {
    fn drop(&mut self) {
        REPLACING.fetch_sub(1, SeqCst);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Page {
    Main,
    VrPanel,
}

#[derive(Debug, PartialEq)]
enum Answer {
    Nothing,
    Reload,
    /// メインの窓を作り直す
    Replace,
    Quit,
}

/// 両方の画面を一緒に数える
struct Failures {
    times: Vec<Instant>,
    given_up: bool,
}

impl Failures {
    fn answer(&mut self, page: Page, kind: COREWEBVIEW2_PROCESS_FAILED_KIND, now: Instant) -> Answer {
        let answer = match (page, kind) {
            (_, COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED) => Answer::Reload,
            // 同じ WebView2 の環境の画面は全部閉じている。知らせは画面ごとに来るので、メインの分だけ見る
            (Page::Main, COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED) => Answer::Replace,
            _ => return Answer::Nothing,
        };
        if self.given_up {
            return Answer::Nothing;
        }
        self.times.retain(|&at| now.duration_since(at) < LIMIT.1);
        if self.times.len() >= LIMIT.0 {
            self.given_up = true;
            return Answer::Quit;
        }
        self.times.push(now);
        answer
    }
}

/// 画面の WebView2 を見張る
pub fn watch_page(app: &AppHandle, webview: &ICoreWebView2, page: Page) -> Result<()> {
    let app = app.clone();
    let handler = ProcessFailedEventHandler::create(Box::new(move |webview, args| {
        if page == Page::VrPanel && !crate::vr_panel::is_current(webview.as_ref()) {
            return Ok(());
        }
        let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
        if let Some(args) = args {
            unsafe { args.ProcessFailedKind(&mut kind)? };
        }
        if page == Page::VrPanel && (kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED) {
            crate::vr_panel::page_ended();
        }
        let answer = FAILURES.lock().unwrap_or_else(|e| e.into_inner()).answer(page, kind, Instant::now());
        if answer != Answer::Nothing {
            startup_log(&format!("A WebView2 process of {page:?} ended ({}): {answer:?}", kind.0));
        }
        match answer {
            Answer::Nothing => {}
            Answer::Reload => webview.map_or(Ok(()), |webview| unsafe { webview.Reload() })?,
            Answer::Replace => replace(&app),
            Answer::Quit => backend::quit(&app),
        }
        Ok(())
    }));
    unsafe { webview.add_ProcessFailed(&handler, &mut 0) }
}

/// メインの窓の WebView2 を見張る
pub fn watch(window: &WebviewWindow) {
    let app = window.app_handle().clone();
    let watched = window.with_webview(move |webview| {
        let added = unsafe { webview.controller().CoreWebView2() }.and_then(|page| watch_page(&app, &page, Page::Main));
        if let Err(error) = added {
            startup_log(&format!("The main window's WebView2 could not be watched: {error}"));
        }
    });
    if let Err(error) = watched {
        startup_log(&format!("The main window's WebView2 could not be watched: {error}"));
    }
}

// --------------------------------------------------------------------------------- 固まった画面

/// メイン画面にこの間隔で聞き、続けてこの回数 (60 秒) 答えなければ、固まったとみなす
const ASK_EVERY: Duration = Duration::from_secs(5);
const UNANSWERED: u32 = 12;

/// 続けて答えなかった回数と、窓を作り直していた回数
#[derive(Default)]
struct Silence {
    unanswered: u32,
    replacing: u32,
}

impl Silence {
    /// 聞いてから `passed` 後に、答えがあったか。戻り値: 固まっている
    fn heard(&mut self, answered: bool, replacing: bool, passed: Duration) -> bool {
        // 窓を作り直す間は、答えられない。それも終わらないことがあるので、同じ 60 秒まで
        self.replacing = if replacing { self.replacing + 1 } else { 0 };
        let excused = replacing && self.replacing <= UNANSWERED;
        // 時計では数えない: 予定より長くたっていたら、PC がスリープしていたか、重くてこちらも動けなかった
        self.unanswered = if answered || excused || passed > ASK_EVERY * 2 { 0 } else { self.unanswered + 1 };
        self.unanswered >= UNANSWERED
    }
}

/// `every` ごとに聞く。戻り値: 固まった。false: VRCT が終わり始めた
fn wait_for_silence(every: Duration, ask: impl Fn(Arc<AtomicBool>), replacing: impl Fn() -> bool, ending: impl Fn() -> bool) -> bool {
    let (answered, mut silence) = (Arc::new(AtomicBool::new(false)), Silence::default());
    loop {
        let asked = Instant::now();
        ask(answered.clone());
        std::thread::sleep(every);
        if ending() {
            return false;
        }
        if silence.heard(answered.swap(false, SeqCst), replacing(), asked.elapsed()) {
            return true;
        }
    }
}

/// ページのスクリプトが動けるかを聞く。ページのタイマーは使わない: 見えない窓では間引かれる
fn ask(webview: &ICoreWebView2, answered: Arc<AtomicBool>) -> Result<()> {
    let handler = ExecuteScriptCompletedHandler::create(Box::new(move |result, _| {
        if result.is_ok() {
            answered.store(true, SeqCst);
        }
        Ok(())
    }));
    unsafe { webview.ExecuteScript(w!("0"), &handler) }
}

/// メイン画面が固まったら VRCT を終える。画面から止められないまま、録音と送信を続けないため。
/// 画面のスレッドが固まったときも、聞けないので答えがない
pub fn watch_answers(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let ask = |answered| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.with_webview(move |webview| {
                    let _ = unsafe { webview.controller().CoreWebView2() }.and_then(|page| ask(&page, answered));
                });
            }
        };
        if wait_for_silence(ASK_EVERY, ask, is_replacing, backend::is_quitting) {
            backend::quit_frozen(&app);
        }
    });
}

/// メインの窓を、同じ場所に新しく作る
fn replace(app: &AppHandle) {
    let replacing = Replacing::begin();
    let app = app.clone();
    std::thread::spawn(move || {
        let replaced = tauri::async_runtime::block_on(async {
            // VR 画面を作る・消すのと重ねない
            let _guard = crate::VR_PANEL_LOCK.lock().await;
            let _ = crate::vr_panel::close(&app);
            // 窓を撮る方式 (開発者用) では、VR 画面も窓
            if let Some(panel) = app.get_webview_window("vr_panel") {
                let _ = panel.destroy();
                crate::wait_until_gone(&app, "vr_panel");
            }
            replace_main(&app)
        });
        drop(replacing);
        match replaced {
            Ok(true) => startup_log("The main window was made again"),
            Ok(false) => {}
            Err(error) => {
                startup_log(&format!("The main window could not be made again: {error}; closing VRCT"));
                backend::quit(&app);
            }
        }
    });
}

/// VRCT を終えているところなら作らない (false)
fn replace_main(app: &AppHandle) -> tauri::Result<bool> {
    if backend::is_quitting() {
        return Ok(false);
    }
    let config = app.config().app.windows.first().ok_or(tauri::Error::WindowNotFound)?.clone();
    let mut state = None;
    if let Some(old) = app.get_webview_window(&config.label) {
        state = Some((old.outer_position()?, old.inner_size()?, old.is_maximized()?, old.is_minimized()?, old.is_focused()?));
        old.destroy()?;
        crate::wait_until_gone(app, &config.label);
    }
    if backend::is_quitting() {
        return Ok(false);
    }
    let focused = state.is_some_and(|(.., focused)| focused);
    let window = WebviewWindowBuilder::from_config(app, &config)?.visible(false).focused(focused).build()?;
    watch(&window);
    if let Some((position, size, maximized, minimized, _)) = state {
        if minimized {
            // 元の場所は読めない: 画面が、保存してある場所に置く
            window.minimize()?;
        } else {
            window.set_position(position)?;
            window.set_size(size)?;
            if maximized {
                window.maximize()?;
            }
        }
    }
    if !backend::is_quitting() {
        window.show()?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RENDERER: COREWEBVIEW2_PROCESS_FAILED_KIND = COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED;
    const BROWSER: COREWEBVIEW2_PROCESS_FAILED_KIND = COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED;

    #[test]
    fn past_the_limit_either_page_quits_vrct_once() {
        use {Answer::*, Page::*};
        let start = Instant::now();
        let answers = |failed: &[(u64, Page, COREWEBVIEW2_PROCESS_FAILED_KIND)]| {
            let mut failures = Failures { times: vec![], given_up: false };
            failed.iter().map(|&(s, page, kind)| failures.answer(page, kind, start + Duration::from_secs(s))).collect::<Vec<_>>()
        };
        for (last, other) in [(Main, VrPanel), (VrPanel, Main)] {
            assert_eq!(answers(&[(0, last, RENDERER), (1, other, RENDERER), (2, Main, BROWSER), (3, last, RENDERER),
                                 (3, other, RENDERER), (4, Main, BROWSER), (700, last, RENDERER)]),
                       [Reload, Reload, Replace, Quit, Nothing, Nothing, Nothing]);
        }
        // 10 分前のものは数えない
        assert_eq!(answers(&[(0, Main, RENDERER), (300, VrPanel, RENDERER), (301, VrPanel, RENDERER), (600, VrPanel, RENDERER), (601, Main, RENDERER)]),
                   [Reload, Reload, Reload, Reload, Quit]);
        // browser の終わりは 1 回だけ数える。GPU などの終わりは数えない
        let gpu = COREWEBVIEW2_PROCESS_FAILED_KIND_GPU_PROCESS_EXITED;
        assert_eq!(answers(&[(0, VrPanel, BROWSER), (0, Main, BROWSER), (1, Main, gpu), (1, VrPanel, gpu)]), [Nothing, Replace, Nothing, Nothing]);
    }

    #[test]
    fn only_a_page_silent_for_a_minute_of_running_time_is_frozen() {
        let frozen_after = |heard: &[(u32, bool, u64)]| {
            let (mut silence, mut asked) = (Silence::default(), 0);
            heard.iter().flat_map(|&(times, answered, seconds)| (0..times).map(move |_| (answered, Duration::from_secs(seconds))))
                .find_map(|(answered, passed)| { asked += 1; silence.heard(answered, false, passed).then_some(asked) })
        };
        assert_eq!(frozen_after(&[(100, false, 5)]), Some(12));
        assert_eq!(ASK_EVERY * UNANSWERED, Duration::from_secs(60));
        // 答えていた画面が、途中で固まる
        assert_eq!(frozen_after(&[(50, true, 5), (100, false, 5)]), Some(62));
        // 55 秒の重い処理や読み込み直しが、答えをはさんで続く
        assert_eq!(frozen_after(&[(11, false, 5), (1, true, 5), (11, false, 5), (1, true, 5), (11, false, 5)]), None);
        // スリープ (8 時間) と、その前後の答えられない間。こちらも動けないほど重い PC
        assert_eq!(frozen_after(&[(11, false, 5), (1, false, 8 * 3600), (11, false, 5), (1, true, 5)]), None);
        assert_eq!(frozen_after(&[(100, false, 11)]), None);
    }

    /// 窓の作り直しが終わらない (画面のスレッドが固まった) ときも、いつかは終える。終わる作り直しは数えない
    #[test]
    fn a_replacement_that_does_not_end_is_frozen_too() {
        let frozen_after = |heard: &[(u32, bool, bool)]| {
            let (mut silence, mut asked) = (Silence::default(), 0);
            heard.iter().flat_map(|&(times, answered, replacing)| (0..times).map(move |_| (answered, replacing)))
                .find_map(|(answered, replacing)| { asked += 1; silence.heard(answered, replacing, ASK_EVERY).then_some(asked) })
        };
        assert_eq!(frozen_after(&[(100, false, true)]), Some(24));
        // 55 秒の作り直しと、新しい画面が読み込まれる間。それを 2 回
        assert_eq!(frozen_after(&[(11, false, true), (11, false, false), (1, true, false), (11, false, true), (1, true, false)]), None);
        let tick = Duration::from_millis(1);
        assert!(wait_for_silence(tick, |_| (), || true, || false));
        assert!(!wait_for_silence(tick, |_| (), || true, || true), "VRCT ends already");
    }

    /// 本物の WebView2 に、VRCT の窓と同じ引数で聞く。窓は表に出さず、データは一時フォルダーに置く
    #[test]
    fn a_hidden_busy_or_reloaded_page_answers_and_a_frozen_one_does_not() {
        use webview2_com::{CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler};
        use windows::core::HSTRING;
        use windows::Win32::Foundation::RECT;
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        use windows::Win32::UI::WindowsAndMessaging::*;

        /// 窓の知らせを回しながら待つ
        fn until(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
            let started = Instant::now();
            while !done() {
                if started.elapsed() > limit {
                    return false;
                }
                let mut message = MSG::default();
                while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
                    unsafe { DispatchMessageW(&message) };
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            true
        }
        let window = |x: i32| unsafe {
            CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, w!("STATIC"), w!("VRCT test"), WS_POPUP, x, 0, 300, 200, None, None, None, None).unwrap()
        };

        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let data = std::env::temp_dir().join(format!("vrct-answers-{}", std::process::id()));
        let parent = window(-32000);
        let made: std::rc::Rc<std::cell::RefCell<Option<ICoreWebView2Controller>>> = Default::default();
        let options = CoreWebView2EnvironmentOptions::default();
        unsafe { options.set_additional_browser_arguments(crate::BROWSER_ARGS.into()) };
        let to = made.clone();
        let environment_made = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |error, environment| {
            error?;
            let to = to.clone();
            let controller_made = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |error, controller| {
                error?;
                *to.borrow_mut() = controller;
                Ok(())
            }));
            unsafe { environment.unwrap().CreateCoreWebView2Controller(parent, &controller_made) }
        }));
        unsafe {
            CreateCoreWebView2EnvironmentWithOptions(None, &HSTRING::from(data.as_os_str()), &ICoreWebView2EnvironmentOptions::from(options), &environment_made)
        }.unwrap();
        assert!(until(Duration::from_secs(60), || made.borrow().is_some()), "no WebView2");
        let controller = made.borrow().clone().unwrap();
        let page = unsafe { controller.CoreWebView2() }.unwrap();
        let run = |script: &str| unsafe { page.ExecuteScript(&HSTRING::from(script), None) }.unwrap();
        let answers = |limit: u64| {
            let answered = Arc::new(AtomicBool::new(false));
            ask(&page, answered.clone()).unwrap();
            until(Duration::from_secs(limit), || answered.load(SeqCst))
        };

        unsafe {
            controller.SetBounds(RECT { left: 0, top: 0, right: 300, bottom: 200 }).unwrap();
            let _ = ShowWindow(parent, SW_SHOWNOACTIVATE);
            page.NavigateToString(w!("<p>page</p>")).unwrap();
        }
        assert!(answers(30), "shown");
        // ほかの窓の裏
        let cover = window(-32000);
        unsafe {
            let _ = ShowWindow(cover, SW_SHOWNOACTIVATE);
            SetWindowPos(cover, Some(HWND_TOPMOST), -32000, 0, 300, 200, SWP_NOACTIVATE).unwrap();
        }
        assert!(answers(30), "behind another window");
        // 最小化。ページが見えない扱いで、タイマーが間引かれるときも
        let _ = unsafe { ShowWindow(parent, SW_MINIMIZE) };
        assert!(answers(30), "minimized");
        unsafe { controller.SetIsVisible(false) }.unwrap();
        assert!(answers(30), "not visible");
        // 重い処理の間は答えず、終われば、待っていた答えが来る
        run("const end = Date.now() + 3000; while (Date.now() < end);");
        assert!(!answers(1), "busy");
        assert!(answers(30), "no longer busy");
        // 読み込み直し
        for _ in 0..3 {
            unsafe { page.Reload() }.unwrap();
            assert!(answers(30), "reloaded");
        }
        // 固まった: もう答えない。聞いた側は待たされない
        run("for (;;);");
        assert!(!answers(5), "frozen");

        // 固まったページは閉じても残るので、このテストの WebView2 のプロセスを止める
        let mut browser = 0;
        unsafe {
            page.BrowserProcessId(&mut browser).unwrap();
            let _ = controller.Close();
        }
        let _ = std::process::Command::new("taskkill").args(["/f", "/t", "/pid", &browser.to_string()]).output();
        unsafe {
            let _ = DestroyWindow(cover);
            let _ = DestroyWindow(parent);
        }
        let _ = until(Duration::from_secs(10), || std::fs::remove_dir_all(&data).is_ok());
    }

    #[test]
    fn overlapping_replacements_last_until_the_last_one() {
        let (first, second) = (Replacing::begin(), Replacing::begin());
        drop(first);
        assert!(is_replacing());
        drop(second);
        assert!(!is_replacing());
    }
}
