//! 画面の WebView2 のプロセスが落ちたときに、画面を作り直す。バックエンドは動き続け、作り直した画面には、読み込み直した
//! 画面と同じように今の状態を送る (backend.rs の connect_backend)。VR 画面は、メイン画面が読み込まれると作り直す
//! (VrPanelSyncController)。落ちずに固まったものは見つけられない。
//! 描画の補助のプロセス (GPU など) は WebView2 が自分で起動し直すので数えない
use crate::{backend, startup_log};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, WebviewWindow, WebviewWindowBuilder};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, ProcessFailedEventHandler};
use windows::core::Result;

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
    fn overlapping_replacements_last_until_the_last_one() {
        let (first, second) = (Replacing::begin(), Replacing::begin());
        drop(first);
        assert!(is_replacing());
        drop(second);
        assert!(!is_replacing());
    }
}
