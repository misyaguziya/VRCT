//! VRCT.exe の中で動くバックエンド (native/vrct-backend) と、メイン画面のつなぎ。
//! 要求は同期コマンド 1 つ (async のコマンドは呼ばれた順に動くとは限らない)、返事と通知は、出た順のまま
//! 1 本の Channel に流す。
use serde_json::{json, Value};
use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex, Once, OnceLock};
use std::time::Duration;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager};
use vrct_backend::app::{init, overlay, Backend};
use vrct_backend::ipc::{self, Message, Reply};
use vrct_backend::{config, logs, platform};

/// 開いたバックエンド。開けなかったら None
static BACKEND: OnceLock<Option<Arc<Backend>>> = OnceLock::new();
static APP: OnceLock<AppHandle> = OnceLock::new();
static PAGE: Mutex<Page> = Mutex::new(Page::new());

/// 終了処理が済んでから、これを過ぎても残っていたらプロセスを止める。インストーラーは、窓を閉じてから 10 秒しか
/// 待たないので、終了処理の上限 (init::SHUTDOWN_LIMIT) と足してそれより短くする
const EXIT_GRACE: Duration = Duration::from_secs(1);
/// 終了処理が長引くときに窓を消すまでの時間
const WINDOW_STAYS: Duration = Duration::from_secs(2);
/// 終わる前に、ログが書き終わるのを待つ時間
const LOGGED_BY: Duration = Duration::from_millis(500);

// ------------------------------------------------------------------------------------- 画面へ

/// 画面が覚えていて、起動のときか変わったときにしか届かず、設定 (/get/data/*) にもないもの。
/// 読み込み直した画面には、最後の値を送り直す
const KEPT: [&str; 10] = [
    "/run/initialization_progress",
    "/run/startup_download_failed",
    "/run/startup_download_slow",
    "/run/connected_network",
    "/run/software_update_info",
    "/run/enable_osc_query",
    "/run/vr_panel_steamvr",
    "/run/vr_panel_launcher_intro",
    "/run/vr_panel_log_out_of_view",
    // VR 画面で開いていた窓 (変わるたびの答え)。作り直した VR 画面が開き直す
    "/run/vr_panel_windows",
];

/// メイン画面への 1 本の列
struct Page {
    channel: Option<Channel<Value>>,
    /// 最初の画面がつながる前に出たもの
    waiting: Vec<Value>,
    kept: Vec<(String, Value)>,
    /// /run/initialization_complete を出した
    opened: bool,
}

impl Page {
    const fn new() -> Self {
        Page { channel: None, waiting: Vec::new(), kept: Vec::new(), opened: false }
    }

    /// 画面からの要求を、バックエンドに渡す前に見る
    fn asked(&mut self, endpoint: &str) {
        // 失敗した取得への答え: 画面も失敗の表示を消している。答えの返事を待つと、その前に来た次の失敗まで消える
        if matches!(endpoint, "/run/retry_startup_download" | "/run/open_without_models") {
            self.kept.retain(|(name, _)| !name.starts_with("/run/startup_download_"));
        }
    }

    fn tell(&mut self, endpoint: Option<String>, reply: Reply) {
        let message = json!({"status": reply.status, "endpoint": endpoint, "result": reply.result});
        match endpoint.as_deref() {
            Some("/run/initialization_complete") => self.opened = true,
            Some(name) if reply.status == 200 && KEPT.contains(&name) => {
                self.kept.retain(|(kept, _)| kept != name);
                self.kept.push((name.into(), message.clone()));
            }
            // バックエンドを開けなかった
            None if reply.status == 500 => self.kept.push((String::new(), message.clone())),
            _ => {}
        }
        match &self.channel {
            // 送れないのは、その画面がもうないとき
            Some(channel) => drop(channel.send(message)),
            None => self.waiting.push(message),
        }
    }

    /// 戻り値: 起動が終わった後に読み込み直した画面なので、設定も送り直す
    fn connect(&mut self, channel: Channel<Value>) -> bool {
        let reloaded = self.channel.is_some();
        let missed = if reloaded {
            self.kept.iter().map(|(_, message)| message.clone()).collect()
        } else {
            std::mem::take(&mut self.waiting)
        };
        for message in missed {
            let _ = channel.send(message);
        }
        self.channel = Some(channel);
        reloaded && self.opened
    }
}

fn page() -> std::sync::MutexGuard<'static, Page> {
    PAGE.lock().unwrap_or_else(|e| e.into_inner())
}

// --------------------------------------------------------------------------------- 画面から

/// 画面が読み込まれるたびに呼ぶ。
/// 同期コマンドなので、読み込み直しが重なっても、後の画面が必ず後につながる
#[tauri::command]
pub fn connect_backend(channel: Channel<Value>) -> bool {
    if page().connect(channel) {
        if let Some(backend) = BACKEND.get().cloned().flatten() {
            std::thread::spawn(move || backend.resend_settings());
        }
    }
    true
}

/// バックエンドが要求を受けられるようになってから (開けなかったときも) 戻る
#[tauri::command]
pub async fn wait_for_backend() {
    let _ = tauri::async_runtime::spawn_blocking(|| BACKEND.wait().is_some()).await;
}

/// 要求 {"endpoint", "data"}。受けた順に渡すため同期コマンドにする。返事は Channel に届く
#[tauri::command]
pub fn backend_request(request: Value) -> Result<(), String> {
    let backend = BACKEND.get().and_then(Option::as_ref).ok_or("the backend is not open")?;
    let endpoint = request["endpoint"].as_str().ok_or("no endpoint")?.to_string();
    // data がないことと null は違う
    let data = request.get("data").cloned();
    let name = endpoint.clone();
    page().asked(&endpoint);
    backend.request(endpoint, data, move |reply| page().tell(Some(name), reply));
    Ok(())
}

// --------------------------------------------------------------------------------- 前回の終わり方

/// 動いている間だけあるファイル (作業フォルダーから)。前からあれば、前回は終了処理を通らずに終わっている。
/// 統計の記録 (telemetry_state.json の running) は、統計を切っている人にはないので使えない
const RUNNING_FILE: &str = "logs/running";
/// 開いたまま持つ: 2 つ目の VRCT は開けないので、動いている 1 つ目を「前回」と取り違えず、消しもしない
static RUNNING: Mutex<Option<File>> = Mutex::new(None);

/// 前からあったか、と、開いたファイル
fn mark_running(path: &Path) -> (bool, Option<File>) {
    let found = path.exists();
    let _ = path.parent().map(std::fs::create_dir_all);
    let file = OpenOptions::new().write(true).create(true).truncate(false).share_mode(0).open(path).ok();
    (found && file.is_some(), file)
}

fn unmark_running(path: &Path, file: Option<File>) {
    if file.is_some() {
        drop(file);
        let _ = std::fs::remove_file(path);
    }
}

// --------------------------------------------------------------------------------- 始めと終わり

/// Tauri より前に呼ぶ (作業フォルダーと DPI の設定)。バックエンドは自分のスレッドで開く: 画面のスレッドは
/// COM の STA で、音声の処理が使えない
pub fn start() {
    let local = config::executable_dir();
    let prepared = platform::prepare_process(&local);
    ipc::set_output(|message| {
        // ログは process.log にある (画面は使わない)
        if let Message::Push { endpoint, reply } = message {
            page().tell(endpoint, reply);
        }
    });
    ipc::set_quit(|| if let Some(app) = APP.get() { quit(app) });
    // VR 画面の描画先を登録する。
    overlay::set_panel_source(crate::vr_panel::source());
    let (unclean, file) = mark_running(Path::new(RUNNING_FILE));
    *RUNNING.lock().unwrap() = file;
    std::thread::Builder::new().name("backend".into()).spawn(move || run(local, prepared, unclean)).expect("backend thread");
}

/// panic も失敗として返す (くわしいことは記録されている)
fn caught<T>(start: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(start)).unwrap_or_else(|_| Err("panic (see error.log)".into()))
}

/// 始められなかったことと、その理由を画面に知らせる
fn tell_failure(error: &str) {
    page().tell(None, Reply { status: 500, result: json!(format!("Error: {error}")) });
}

fn run(local: PathBuf, prepared: std::io::Result<()>, unclean: bool) {
    let resources = local.join("_internal");
    let opened = caught(|| {
        prepared.map_err(|error| error.to_string())?;
        Backend::open(local, resources).map_err(|error| format!("{error:#}"))
    });
    let backend = match opened {
        Ok(backend) => backend,
        Err(error) => {
            logs::error("open", &error);
            tell_failure(&error);
            let _ = BACKEND.set(None);
            return;
        }
    };
    let _ = BACKEND.set(Some(backend.clone()));
    // 初期化に失敗したときは、画面を残してバックエンドの終了処理を行う。
    if let Err(error) = caught(|| backend.initialize().map_err(|error| format!("{error:#}"))) {
        logs::error("init", &error);
        ipc::log(format!("Initialization failed: {error}"));
        tell_failure(&error);
        backend.context.model.telemetry.track_error("INIT_FAILED");
        close();
    } else if unclean {
        page().tell(Some("/run/unclean_exit".into()), Reply::ok(true));
    }
}

pub fn set_app(app: &AppHandle) {
    let _ = APP.set(app.clone());
}

/// バックエンドの終了処理。画面のスレッドでは呼ばない。何度呼んでもよい: 止めるのは 1 回だけで、その間に呼んだ
/// ほうは終わるのを待ち、後から変わった設定と統計を残す (init::shutdown)
fn close() {
    // 最初に消す: Windows の終了で途中で止められても、異常とは数えない
    let running = RUNNING.lock().unwrap().take();
    unmark_running(Path::new(RUNNING_FILE), running);
    if let Some(backend) = BACKEND.get().and_then(Option::as_ref) {
        // panic は記録されている。ここで止まると VRCT が終わらない
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| init::shutdown(&backend.context, None)));
    }
    logs::PROCESS.flush(LOGGED_BY);
}

/// 自分のプロセスを止める。process::exit は、ほかのスレッドを止めてから DLL の後始末をし、そこで止まることがある
fn end_process() {
    use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
    let _ = unsafe { TerminateProcess(GetCurrentProcess(), 0) };
}

static QUITTING: Once = Once::new();

/// 終わり始めた後か
#[cfg(windows)]
pub fn is_quitting() -> bool {
    QUITTING.is_completed()
}

/// 終了処理をしてから VRCT を終える。すぐに戻る
pub fn quit(app: &AppHandle) {
    quit_as(app, false);
}

/// メイン画面が固まった (recovery.rs) ので、終了処理をして終える。正しい終わり方とは残さない: 次の起動で、前回の
/// 終わり方の知らせが出て、理由が error.log にある。もう終わり始めていたら、何もしない
#[cfg(windows)]
pub fn quit_frozen(app: &AppHandle) {
    quit_as(app, true);
}

fn quit_as(app: &AppHandle, frozen: bool) {
    let (window, app) = (app.get_webview_window("main"), app.clone());
    let hide = move || drop(window.map(|window| window.hide()));
    end(hide, move || app.exit(0), frozen); // exit は before_exit へ
}

/// 1 回目だけ働く。ディスクが答えなくても、期限までに終わる: 期限の時計と終了処理を先に始め、ログは別のスレッドで書く
fn end(hide: impl FnOnce() + Send + 'static, exit: impl FnOnce() + Send + 'static, frozen: bool) {
    QUITTING.call_once(|| {
        std::thread::spawn(move || {
            std::thread::sleep(WINDOW_STAYS);
            hide();
            std::thread::sleep(init::SHUTDOWN_LIMIT + EXIT_GRACE - WINDOW_STAYS);
            end_process();
        });
        if frozen {
            // ファイルを残す。閉じるのも待つことがあるので、プロセスの終わりに任せる
            if let Ok(mut running) = RUNNING.try_lock() {
                std::mem::forget(running.take());
            }
        }
        let (logging, logged) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            close();
            let _ = logged.recv_timeout(LOGGED_BY); // 書き終わったか、書くものがなければ、すぐに戻る
            exit();
            std::thread::sleep(EXIT_GRACE);
            end_process();
        });
        if frozen {
            std::thread::spawn(move || {
                let _logging = logging;
                crate::startup_log("The main window does not answer; closing VRCT");
                logs::error("main window", &"the screen did not answer for a minute, so VRCT was closed");
            });
        }
    });
}

/// 画面のスレッドの終わり (RunEvent::Exit)。戻らず、ここで終わる: この後にあるのは、窓と画面の資源の片付けと、
/// tao の process::exit だけ (プラグインは先に済んでいる)。Windows の終了では、ここで初めて終了処理をする。ほかでは
/// 2 回目で、1 回目の後に始まった統計も正常な終了として残す
pub fn before_exit() {
    QUITTING.call_once(|| ()); // 固まったとは数えない
    let _ = std::thread::spawn(close).join();
    end_process();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    use tauri::ipc::InvokeResponseBody;

    /// 受け取ったものを並べる画面
    fn screen() -> (Channel<Value>, Arc<Mutex<Vec<Value>>>) {
        let got = Arc::new(Mutex::new(vec![]));
        let to = got.clone();
        let channel = Channel::new(move |body| {
            if let InvokeResponseBody::Json(text) = body {
                to.lock().unwrap().push(serde_json::from_str(&text).unwrap());
            }
            Ok(())
        });
        (channel, got)
    }

    fn taken(got: &Arc<Mutex<Vec<Value>>>) -> Vec<(String, Value)> {
        std::mem::take(&mut *got.lock().unwrap()).into_iter()
            .map(|m| (m["endpoint"].as_str().unwrap().to_string(), m["result"].clone())).collect()
    }

    fn told(page: &mut Page, endpoint: &str, result: Value) {
        page.tell(Some(endpoint.into()), Reply::ok(result));
    }

    fn is(endpoint: &str, result: Value) -> (String, Value) {
        (endpoint.into(), result)
    }

    #[test]
    fn the_first_page_gets_everything_and_a_reloaded_one_the_state() {
        let mut page = Page::new();
        told(&mut page, "/run/initialization_progress", json!(1));
        told(&mut page, "/run/startup_download_failed", json!(["model"]));
        let (first, got) = screen();
        assert!(!page.connect(first));
        assert_eq!(taken(&got), [is("/run/initialization_progress", json!(1)), is("/run/startup_download_failed", json!(["model"]))]);

        // 起動の途中の読み込み直し: 今の状態だけ。答えた質問は出さない
        page.asked("/run/retry_startup_download");
        told(&mut page, "/run/retry_startup_download", json!(true));
        told(&mut page, "/run/initialization_progress", json!(2));
        told(&mut page, "/run/transcription_send_mic_message", json!("once"));
        assert_eq!(taken(&got).len(), 3);
        let (second, got_second) = screen();
        assert!(!page.connect(second));
        assert_eq!(taken(&got_second), [is("/run/initialization_progress", json!(2))]);
        assert_eq!(taken(&got), []);

        // 起動が終わった後の読み込み直し: 設定も送り直す
        told(&mut page, "/run/initialization_complete", json!({}));
        assert_eq!(taken(&got_second), [is("/run/initialization_complete", json!({}))]);
        assert!(page.connect(screen().0));
    }

    /// 再試行がすぐ失敗し、その知らせが再試行への返事より先に来たとき
    #[test]
    fn a_question_asked_before_the_last_answer_came_back_is_kept() {
        let mut page = Page::new();
        page.connect(screen().0);
        told(&mut page, "/run/startup_download_failed", json!(["first"]));
        page.asked("/run/retry_startup_download");
        told(&mut page, "/run/startup_download_failed", json!(["again"]));
        told(&mut page, "/run/retry_startup_download", json!(true));
        let (reloaded, got) = screen();
        page.connect(reloaded);
        assert_eq!(taken(&got), [is("/run/startup_download_failed", json!(["again"]))]);
    }

    /// 読み込み直しが重なったとき: open が終わる前でも、後からつないだ画面に届く
    #[test]
    fn the_last_page_connected_is_the_one_told() {
        let (old, got_old) = screen();
        let (new, got_new) = screen();
        connect_backend(old);
        connect_backend(new);
        page().tell(Some("/run/initialization_complete".into()), Reply::ok(true));
        assert_eq!(taken(&got_new), [is("/run/initialization_complete", json!(true))]);
        assert_eq!(taken(&got_old), []);
    }

    #[test]
    fn a_reloaded_page_is_told_too_that_the_backend_could_not_open() {
        let mut page = Page::new();
        page.tell(None, Reply { status: 500, result: json!("Error") });
        for _ in 0..2 {
            let (screen, got) = screen();
            page.connect(screen);
            assert_eq!(got.lock().unwrap().as_slice(), [json!({"status": 500, "endpoint": null, "result": "Error"})]);
        }
    }

    /// 空の一時フォルダー
    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vrct-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// バックエンドを開くのに要るファイル
    fn add_files(dir: &Path) {
        for folder in ["translation_settings/languages", "translation_settings/prompt"] {
            let (from, to) = (Path::new(env!("CARGO_MANIFEST_DIR")).join("../native/data").join(folder), dir.join("_internal").join(folder));
            std::fs::create_dir_all(&to).unwrap();
            for file in std::fs::read_dir(from).unwrap().map(Result::unwrap) {
                std::fs::copy(file.path(), to.join(file.file_name())).unwrap();
            }
        }
    }

    /// このファイルを開くほうを、このプロセスが終わるまで待たせる (答えないディスクの代わり): 開くと oplock の解除を
    /// 求められるが、それに答えない
    fn stall(path: &Path) {
        use std::os::windows::io::IntoRawHandle;
        const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
        const FSCTL_REQUEST_BATCH_OPLOCK: u32 = 0x0009_0008;
        const ERROR_IO_PENDING: i32 = 997;
        #[link(name = "kernel32")]
        extern "system" {
            fn DeviceIoControl(file: *mut c_void, code: u32, input: *const c_void, input_size: u32, output: *mut c_void, output_size: u32, returned: *mut u32, overlapped: *mut c_void) -> i32;
        }
        std::fs::write(path, "").unwrap();
        let file = OpenOptions::new().read(true).custom_flags(FILE_FLAG_OVERLAPPED).open(path).unwrap();
        // OVERLAPPED
        let overlapped = Box::leak(Box::new([0usize; 4]));
        let (none, mut returned) = (std::ptr::null_mut::<c_void>(), 0);
        let taken = unsafe { DeviceIoControl(file.into_raw_handle(), FSCTL_REQUEST_BATCH_OPLOCK, none, 0, none, 0, &mut returned, overlapped.as_mut_ptr().cast()) };
        assert_eq!((taken, std::io::Error::last_os_error().raw_os_error()), (0, Some(ERROR_IO_PENDING)), "{}", path.display());
    }

    const ENDING: &str = "VRCT_TEST_ENDING";

    /// このテストをもう 1 つ `dir` で起動し、そちらが `ending` のファイルを作ってから終わるまでの時間
    fn ends_after(test: &str, dir: &Path) -> Duration {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap()).env(ENDING, dir)
            .envs(["HTTP_PROXY", "HTTPS_PROXY"].map(|name| (name, "http://127.0.0.1:9"))).env_remove("NO_PROXY")
            .args(["--exact", &format!("backend::tests::{test}")]).spawn().unwrap();
        let (started, mut ending) = (std::time::Instant::now(), None);
        let code = loop {
            if ending.is_none() && dir.join("ending").exists() {
                ending = Some(std::time::Instant::now());
            }
            if let Some(code) = child.try_wait().unwrap() {
                break Some(code);
            }
            if started.elapsed() > Duration::from_secs(90) || ending.is_some_and(|at| at.elapsed() > Duration::from_secs(20)) {
                let _ = child.kill();
                break None;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(code.expect("still there").code(), Some(0));
        ending.expect("ended before").elapsed()
    }

    /// 画面が固まり、ディスクも答えない (process.log、error.log、config.json.tmp が開けない)
    #[test]
    fn a_frozen_screen_ends_vrct_though_the_disk_does_not_answer() {
        if let Some(dir) = std::env::var_os(ENDING).map(PathBuf::from) {
            std::env::set_current_dir(&dir).unwrap();
            stall(Path::new("process.log"));
            let Ok(backend) = Backend::open(dir.clone(), dir.join("_internal")) else { panic!("not opened") };
            let _ = BACKEND.set(Some(backend.clone()));
            *RUNNING.lock().unwrap() = mark_running(Path::new(RUNNING_FILE)).1;
            backend.context.config.set("TRANSPARENCY", json!(70)).unwrap();
            stall(Path::new("error.log"));
            stall(Path::new("config.json.tmp"));
            std::fs::write("ending", "").unwrap();
            end(|| (), || (), true);
            std::thread::sleep(Duration::from_secs(60));
            return;
        }
        let dir = folder("frozen-disk");
        add_files(&dir);
        std::fs::write(dir.join("config.json"), r#"{"ENABLE_TELEMETRY": false}"#).unwrap();
        let took = ends_after("a_frozen_screen_ends_vrct_though_the_disk_does_not_answer", &dir);
        println!("ended after {took:.2?}");
        assert!(took < init::SHUTDOWN_LIMIT + EXIT_GRACE + Duration::from_secs(3), "{took:?}");
        assert!(dir.join(RUNNING_FILE).exists(), "the next start would not tell it");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// 閉じている途中で、画面が固まったと見えた: 正しい終わり方のまま
    #[test]
    fn an_end_already_begun_stays_a_proper_one() {
        if let Some(dir) = std::env::var_os(ENDING).map(PathBuf::from) {
            std::env::set_current_dir(&dir).unwrap();
            *RUNNING.lock().unwrap() = mark_running(Path::new(RUNNING_FILE)).1;
            std::fs::write("ending", "").unwrap();
            end(|| (), || std::thread::sleep(Duration::from_secs(1)), false);
            end(|| (), || (), true);
            std::thread::sleep(Duration::from_secs(60));
            return;
        }
        let dir = folder("ending");
        ends_after("an_end_already_begun_stays_a_proper_one", &dir);
        assert!(!dir.join(RUNNING_FILE).exists() && !dir.join("error.log").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// 本物のバックエンドを、開けないときと、初期化できないとき。前からの画面にも、読み込み直した画面にも、理由が届く。
    /// (バックエンドはプロセスに 1 つなので、このテストをもう 1 つ起動して、そちらで開く。外へはつながせない)
    #[test]
    fn a_start_that_failed_is_told_with_its_reason() {
        const CHILD: &str = "VRCT_TEST_FAILED_START";
        if let Some(dir) = std::env::var_os(CHILD).map(PathBuf::from) {
            ipc::set_output(|message| if let Message::Push { endpoint, reply } = message { page().tell(endpoint, reply) });
            let (first, got) = screen();
            connect_backend(first);
            let started = std::thread::spawn({ let dir = dir.clone(); move || run(dir.clone(), std::env::set_current_dir(&dir), false) });
            // モデルを取れない: なしで進む
            while !started.is_finished() {
                if got.lock().unwrap().iter().any(|m| m["endpoint"] == "/run/startup_download_failed") {
                    got.lock().unwrap().clear();
                    backend_request(json!({"endpoint": "/run/open_without_models"})).unwrap();
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            started.join().unwrap();
            let failure = |got: &Arc<Mutex<Vec<Value>>>| got.lock().unwrap().iter().find(|m| m["status"] == 500).cloned().expect("nothing told");
            let told = failure(&got);
            assert!(told["endpoint"].is_null() && told["result"].as_str().unwrap().len() > "Error: ".len(), "{told}");
            let (reloaded, got) = screen();
            connect_backend(reloaded);
            assert_eq!(failure(&got), told);
            return;
        }
        let root = folder("failed-start");
        let [no_files, no_logs] = ["open", "init"].map(|name| root.join(name));
        std::fs::create_dir_all(&no_files).unwrap(); // _internal がない
        // 会話の記録を logs フォルダーに作れない
        std::fs::create_dir_all(&no_logs).unwrap();
        std::fs::write(no_logs.join("logs"), "").unwrap();
        std::fs::write(no_logs.join("config.json"), r#"{"ENABLE_TELEMETRY": false, "LOGGER_FEATURE": true, "OSC_IP_ADDRESS": "192.0.2.1"}"#).unwrap();
        add_files(&no_logs);
        for dir in [no_files, no_logs] {
            let ended = std::process::Command::new(std::env::current_exe().unwrap()).env(CHILD, &dir)
                .envs(["HTTP_PROXY", "HTTPS_PROXY"].map(|name| (name, "http://127.0.0.1:9"))).env_remove("NO_PROXY")
                .args(["--exact", "backend::tests::a_start_that_failed_is_told_with_its_reason"]).output().unwrap();
            assert!(ended.status.success(), "{}: {}{}", dir.display(), String::from_utf8_lossy(&ended.stdout), String::from_utf8_lossy(&ended.stderr));
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_panic_at_the_start_is_a_failure_with_a_reason() {
        assert_eq!(caught::<()>(|| panic!("broken")), Err("panic (see error.log)".into()));
        assert_eq!(caught(|| Ok(1)), Ok(1));
    }

    /// 本物のバックエンドを一時フォルダーで開いて閉じる。2 回目は、後から変わった設定も残す
    #[test]
    fn closing_saves_the_settings_each_time() {
        let dir = std::env::temp_dir().join(format!("vrct-close-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let backend = Backend::open(dir.clone(), Path::new(env!("CARGO_MANIFEST_DIR")).join("../native/data")).unwrap();
        assert!(BACKEND.set(Some(backend.clone())).is_ok());
        assert_eq!(backend_request(json!({})), Err("no endpoint".into()));
        assert_eq!(backend_request(json!({"endpoint": 42})), Err("no endpoint".into()));
        for transparency in [80, 70] {
            backend.context.config.set("TRANSPARENCY", json!(transparency)).unwrap();
            close();
            let saved: Value = serde_json::from_slice(&std::fs::read(dir.join("config.json")).unwrap()).unwrap();
            assert_eq!(saved["TRANSPARENCY"], transparency);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// DLL の後始末と同じ所で止まる: ExitProcess は、ほかのスレッドを止めた後に、これも呼ぶ
    #[used]
    #[link_section = ".CRT$XLC"]
    static AT_EXIT: extern "system" fn(*mut c_void, u32, *mut c_void) = hang_at_exit;
    static HANG: AtomicBool = AtomicBool::new(false);

    extern "system" fn hang_at_exit(_: *mut c_void, reason: u32, _: *mut c_void) {
        const DLL_PROCESS_DETACH: u32 = 0;
        while reason == DLL_PROCESS_DETACH && HANG.load(SeqCst) {
            std::thread::sleep(Duration::from_secs(60));
        }
    }

    /// 後始末が戻らなくても、プロセスは終わり、コードは 0。(このテストをもう 1 つ起動して、そちらを終わらせる)
    #[test]
    fn the_process_ends_though_its_exit_would_hang() {
        const CHILD: &str = "VRCT_TEST_EXIT";
        if std::env::var_os(CHILD).is_some() {
            HANG.store(true, SeqCst);
            before_exit();
            std::process::exit(0); // tao
        }
        let mut child = std::process::Command::new(std::env::current_exe().unwrap()).env(CHILD, "1")
            .args(["--exact", "backend::tests::the_process_ends_though_its_exit_would_hang"]).spawn().unwrap();
        let ended = (0..300).find_map(|_| {
            std::thread::sleep(Duration::from_millis(100));
            child.try_wait().unwrap()
        });
        let _ = child.kill();
        assert_eq!(ended.expect("still there").code(), Some(0));
    }

    /// capabilities と build.rs: VRCT のコマンドは main の窓だけが呼べる
    #[test]
    fn only_the_main_window_may_call_the_commands() {
        use tauri::test::{get_ipc_response, mock_builder, INVOKE_KEY};
        let app = mock_builder().build(tauri::generate_context!()).unwrap();
        for label in ["main", "vr_panel", "other"] {
            tauri::WebviewWindowBuilder::new(&app, label, Default::default()).build().unwrap();
        }
        let refused = |command: &str, label: &str| {
            let request = tauri::webview::InvokeRequest {
                cmd: command.into(),
                callback: tauri::ipc::CallbackFn(0),
                error: tauri::ipc::CallbackFn(1),
                url: "http://tauri.localhost".parse().unwrap(),
                body: Default::default(),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.into(),
            };
            // コマンドは登録していないので、許された窓でも「ない」と返る
            get_ipc_response(&app.get_webview_window(label).unwrap(), request).unwrap_err().to_string().contains("not allowed")
        };
        for command in ["get_font_list", "set_vr_panel_window", "connect_backend", "wait_for_backend", "backend_request"] {
            for label in ["main", "vr_panel", "other"] {
                assert_eq!(refused(command, label), label != "main", "{command} from {label}");
            }
        }
        // リンクを開ける。プロセスの起動や標準入力の操作は許可しない。
        for (command, expected) in [("open", false), ("spawn", true), ("execute", true), ("stdin_write", true)] {
            assert_eq!(refused(&format!("plugin:shell|{command}"), "main"), expected, "{command}");
        }
    }

    #[test]
    fn only_a_run_that_ended_without_closing_is_unclean() {
        let dir = std::env::temp_dir().join(format!("vrct-running-{}", std::process::id()));
        let path = dir.join("logs/running");
        let (unclean, first) = mark_running(&path);
        assert!(!unclean && first.is_some());
        // 同時に動く 2 つ目
        let (unclean, second) = mark_running(&path);
        assert!(!unclean && second.is_none());
        unmark_running(&path, second);
        assert!(path.exists());
        // 強制終了 (ファイルが残る) の次と、正しく終わった次
        drop(first);
        let (unclean, file) = mark_running(&path);
        assert!(unclean);
        unmark_running(&path, file);
        assert!(!mark_running(&path).0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_start_that_ended_before_the_page_came_is_told_once() {
        let mut page = Page::new();
        told(&mut page, "/run/initialization_complete", json!({}));
        let (first, got) = screen();
        assert!(!page.connect(first));
        assert_eq!(taken(&got), [is("/run/initialization_complete", json!({}))]);
    }
}
