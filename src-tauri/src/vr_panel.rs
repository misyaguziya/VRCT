//! VR 画面 (vr.html) を、窓を持たない WebView2 に描かせる (composition hosting)。オーバーレイ (vrct-overlay) は、その絵の
//! 入る Visual を撮り、レーザーの操作はここから WebView2 へ直接渡す。今までの方式 (画面の外に出した窓を撮り、窓へ
//! メッセージを送る) は lib.rs の create_vr_panel_window に残してあり、VRCT_VR_PANEL=window で戻せる。
//! この WebView2 には Tauri の IPC が付かないので、VR 画面が使う分だけを WebView2 のメッセージで通す (SHIM、read)。
//! WebView2 と Visual はメインスレッドだけで触る。
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::atomic::{AtomicU8, Ordering::SeqCst};
use std::sync::{mpsc, Arc, LazyLock, Mutex, OnceLock};
use std::time::Duration;
use tauri::{AppHandle, Emitter, EventId, Listener, Manager};
use vrct_backend::app::overlay::host::{Item, MouseEvent, PanelHost, PanelSource, View as Shown};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    take_pwstr, AddScriptToExecuteOnDocumentCreatedCompletedHandler, ContentLoadingEventHandler,
    CreateCoreWebView2CompositionControllerCompletedHandler, NavigationStartingEventHandler, NewWindowRequestedEventHandler,
    WebMessageReceivedEventHandler, WebResourceRequestedEventHandler,
};
use windows::core::{w, Error, IUnknown, Interface, Result, HSTRING, PWSTR};
use windows::Graphics::Capture::GraphicsCaptureItem;
use windows::System::DispatcherQueueController;
use windows::Win32::Foundation::{E_FAIL, E_POINTER, HWND, POINT, RECT};
use windows::Win32::System::WinRT::{CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP};
use windows::UI::Composition::{Compositor, ContainerVisual};
use windows_numerics::Vector2;

/// 何も指定しないときの方式。true: 画面の外に出した窓を撮る (今まで)、false: 窓を持たない
const WINDOW_BY_DEFAULT: bool = false;
/// 既定の並びの大きさ (src-ui/views/vr/vr_layout.json の atlas)。オーバーレイが並びに合わせて変える
const INITIAL_SIZE: (u32, u32) = (1690, 1448);
/// 同じ量のホイールで、窓を撮る方式と同じだけ動かすための倍率。窓へ送ると、使っているデスクトップでは 1 通で 2 回動いた
/// (試作で測った。入力を受けていないデスクトップでは 1 回)。HMD で今の方式より速ければ 1 にする
const WHEEL: i32 = 2;
/// Tauri の窓が画面のファイルを読むのと同じ場所
const ORIGIN: &str = "http://tauri.localhost";
const CREATION_LIMIT: Duration = Duration::from_secs(30);

/// VR 画面が受け取る知らせ (vr-panel-probe はここから出す) と、出してよい知らせ
const LISTENED: [&str; 3] = ["vr-panel-state", "vr-panel-pointer", PROBE_EVENT];
const PROBE_EVENT: &str = "vr-panel-probe";
const READY_EVENT: &str = "vr-panel-ready";
const REQUEST_EVENT: &str = "vr-panel-stdout";
const EMITTED: [&str; 3] = [READY_EVENT, REQUEST_EVENT, "vr-panel-config-page"];
/// バックエンドへの要求のうち、VR 画面が使うもの
static REQUESTS: LazyLock<HashSet<String>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../src-ui/logics/common/vrPanelRequests.json")).expect("vrPanelRequests.json")
});

/// ページから見た Tauri の IPC (@tauri-apps/api の event が使う分)
const SHIM: &str = r#"(() => {
  const callbacks = new Map(), waiting = new Map(); let next = 1;
  window.chrome.webview.addEventListener("message", ({ data }) => {
    if ("event" in data) { callbacks.get(data.handler)?.(data.event); return; }
    const reply = waiting.get(data.id); waiting.delete(data.id);
    if ("error" in data) reply?.reject(data.error); else reply?.resolve(data.result);
  });
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener() {} };
  window.__TAURI_INTERNALS__ = {
    metadata: { currentWindow: { label: "vr_panel" }, currentWebview: { label: "vr_panel", windowLabel: "vr_panel" } },
    transformCallback(callback) { callbacks.set(next, callback); return next++; },
    unregisterCallback(id) { callbacks.delete(id); },
    invoke: (cmd, args = {}) => new Promise((resolve, reject) => {
      waiting.set(next, { resolve, reject }); window.chrome.webview.postMessage({ id: next++, cmd, args });
    }),
  };
})();"#;

/// 窓を撮る方式で動くか
pub fn in_a_window() -> bool {
    window_wanted(std::env::var("VRCT_VR_PANEL").ok().as_deref())
        // デスクトップに出して触るための窓 (lib.rs)
        || cfg!(debug_assertions) && std::env::var_os("VRCT_DESKTOP_VR_PANEL").is_some()
}

fn window_wanted(chosen: Option<&str>) -> bool {
    match chosen {
        Some("window") => true,
        Some("visual") => false,
        _ => WINDOW_BY_DEFAULT,
    }
}

// ------------------------------------------------------------------------------- オーバーレイから

static APP: OnceLock<AppHandle> = OnceLock::new();
/// 準備のできたページ
static SHOWN: Mutex<Option<Shown>> = Mutex::new(None);

struct Host;

/// オーバーレイに渡すもの (バックエンドを始める前に呼ぶ)
pub fn source() -> PanelSource {
    if in_a_window() { PanelSource::Window(std::process::id()) } else { PanelSource::View(Arc::new(Host)) }
}

pub fn set_app(app: &AppHandle) {
    let _ = APP.set(app.clone());
}

fn shown() -> std::sync::MutexGuard<'static, Option<Shown>> {
    SHOWN.lock().unwrap_or_else(|e| e.into_inner())
}

/// 呼んだ順に、メインスレッドで
fn on_main(run: impl FnOnce() + Send + 'static) {
    if let Some(app) = APP.get() {
        let _ = app.run_on_main_thread(run);
    }
}

impl PanelHost for Host {
    fn view(&self) -> Option<Shown> {
        shown().clone()
    }

    fn resize(&self, width: u32, height: u32) {
        on_main(move || {
            SIZE.set((width, height));
            with_view(View::resize);
        });
    }

    fn mouse(&self, view: u64, event: MouseEvent) {
        on_main(move || { with_view(|now| if now.page.get() == view { now.mouse(event) }); });
    }

    fn probe(&self, number: u64) {
        on_main(move || {
            PROBE.set(Some(number));
            with_view(|view| view.tell(PROBE_EVENT, &number.to_string()));
        });
    }
}

// ----------------------------------------------------------------------------------- メインスレッド

/// 1 度だけ作り、WebView2 を作り直しても使い続ける
struct Stage {
    _queue: DispatcherQueueController,
    compositor: Compositor,
    /// WebView2 の親。一度も表示しない
    parent: HWND,
}

struct View {
    root: ContainerVisual,
    comp: ICoreWebView2CompositionController,
    controller: ICoreWebView2Controller,
    webview: ICoreWebView2,
    /// 今のページの番号。準備ができるまでは 0
    page: Cell<u64>,
    /// ページが listen したもの: (番号, 知らせ, handler)
    listeners: RefCell<Vec<(u64, String, u64)>>,
    /// メイン画面からの知らせの受け口 (今のパネルにしたときに付け、閉じるときに外す)
    forwards: RefCell<Vec<EventId>>,
}

thread_local! {
    static STAGE: RefCell<Option<Stage>> = const { RefCell::new(None) };
    static VIEW: RefCell<Option<Rc<View>>> = const { RefCell::new(None) };
    static SIZE: Cell<(u32, u32)> = const { Cell::new(INITIAL_SIZE) };
    /// 最後に頼まれた番号。ページが後から listen しても描けるように覚えておく
    static PROBE: Cell<Option<u64>> = const { Cell::new(None) };
    static NEXT: Cell<u64> = const { Cell::new(1) };
    static REFUSED: RefCell<HashSet<String>> = RefCell::default();
}

fn next() -> u64 {
    NEXT.replace(NEXT.get() + 1)
}

/// WebView2 の呼び出しは窓のメッセージを回すことがあるので、借りたままにしない
fn with_view<T>(run: impl FnOnce(&View) -> T) -> Option<T> {
    let view = VIEW.with(|view| view.borrow().clone())?;
    Some(run(&view))
}

/// 今のパネルからの知らせか。時間切れで使わないもの、閉じたものからの知らせで、今のパネルに触らないため
pub fn is_current(sender: Option<&ICoreWebView2>) -> bool {
    let Some(Ok(sender)) = sender.map(|sender| sender.cast::<IUnknown>()) else { return false };
    with_view(|view| view.webview.cast::<IUnknown>().is_ok_and(|current| current == sender)) == Some(true)
}

/// ページのプロセスが終わった (recovery.rs)。最後の絵は残り、次のページの絵が出るまで触れない
pub fn page_ended() {
    with_view(View::new_page);
}

/// 親の窓を動かした後に呼ぶ (offscreen.rs)
pub fn parent_moved() {
    with_view(|view| unsafe { view.controller.NotifyParentWindowPositionChanged() });
}

impl View {
    fn resize(&self) {
        let (width, height) = SIZE.get();
        let done = self.root.SetSize(Vector2 { X: width as f32, Y: height as f32 }).and_then(|_| unsafe {
            self.controller.SetBounds(RECT { left: 0, top: 0, right: width as i32, bottom: height as i32 })
        });
        match done {
            Ok(()) => {
                if let Some(shown) = shown().as_mut() {
                    (shown.size, shown.revision) = ((width, height), next());
                }
            }
            Err(error) => crate::startup_log(&format!("The VR panel could not be resized: {error}")),
        }
    }

    fn mouse(&self, event: MouseEvent) {
        let (left, none) = (COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_LEFT_BUTTON, COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_NONE);
        let (kind, keys, data, x, y) = match event {
            MouseEvent::Move { x, y, pressed } => (COREWEBVIEW2_MOUSE_EVENT_KIND_MOVE, if pressed { left } else { none }, 0, x, y),
            MouseEvent::Down { x, y } => (COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_DOWN, left, 0, x, y),
            MouseEvent::Up { x, y } => (COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_UP, none, 0, x, y),
            MouseEvent::Wheel { x, y, delta } => (COREWEBVIEW2_MOUSE_EVENT_KIND_WHEEL, none, delta * WHEEL, x, y),
        };
        let _ = unsafe { self.comp.SendMouseInput(kind, keys, data as u32, POINT { x, y }) };
    }

    fn post(&self, message: &str) {
        let _ = unsafe { self.webview.PostWebMessageAsJson(&HSTRING::from(message)) };
    }

    /// ページの listen へ。payload は JSON
    fn tell(&self, event: &str, payload: &str) {
        for (id, name, handler) in self.listeners.borrow().iter().filter(|(_, name, _)| name == event) {
            self.post(&format!(r#"{{"handler":{handler},"event":{{"event":"{name}","id":{id},"payload":{payload}}}}}"#));
        }
    }

    /// 新しいページが始まった。前のページの listen と番号は使わない
    fn new_page(&self) {
        *shown() = None;
        self.page.set(0);
        self.listeners.borrow_mut().clear();
    }

    /// ページが listen を終えた。ここから撮って触れる
    fn ready(&self) {
        if self.page.get() != 0 {
            return;
        }
        match GraphicsCaptureItem::CreateFromVisual(&self.root) {
            Ok(item) => {
                self.page.set(next());
                // 版の違う windows crate へは、生の参照で渡す
                let item = unsafe { Item::from_raw(item.into_raw()) };
                *shown() = Some(Shown { id: self.page.get(), revision: next(), size: SIZE.get(), item });
            }
            Err(error) => crate::startup_log(&format!("The VR panel cannot be captured: {error}")),
        }
    }

    /// メイン画面からの知らせをページへ。出したスレッドで呼ばれる
    fn forward(&self, app: &AppHandle) {
        self.forwards.replace(LISTENED.iter().filter(|&&event| event != PROBE_EVENT).map(|&event| {
            app.listen_any(event, move |message| {
                let payload = if message.payload().is_empty() { "null".into() } else { message.payload().to_string() };
                on_main(move || { with_view(|view| view.tell(event, &payload)); });
            })
        }).collect());
    }

    fn close(&self, app: &AppHandle) {
        for id in self.forwards.take() {
            app.unlisten(id);
        }
        let _ = unsafe { self.controller.Close() };
    }
}

// ------------------------------------------------------------------------------------- 作る・消す

/// 作ったものを、待っている側が受け取るか、時間切れであきらめるか。先に決めた方だけが通る
#[derive(Clone, Default)]
struct Handover(Arc<AtomicU8>);

impl Handover {
    fn settle(&self, as_: u8) -> bool {
        self.0.compare_exchange(0, as_, SeqCst, SeqCst).is_ok()
    }

    /// できた。false なら、もう待っていない
    fn deliver(&self) -> bool {
        self.settle(1)
    }

    /// あきらめる。false なら、もうできている
    fn give_up(&self) -> bool {
        self.settle(2)
    }

    /// 答えを待つ。時間切れのときにもうできていれば、答えが届くのは待たない
    fn wait(&self, answer: &mpsc::Receiver<Result<()>>, limit: Duration) -> std::result::Result<(), String> {
        match answer.recv_timeout(limit) {
            Ok(result) => result.map_err(|error| error.to_string()),
            Err(_) if self.give_up() => Err("WebView2 did not answer".into()),
            Err(_) => Ok(()),
        }
    }
}

/// VR 画面を作る。できるまで待つので、メインスレッドで呼ばない
pub fn open(app: &AppHandle) -> std::result::Result<(), String> {
    let (tx, rx) = mpsc::channel();
    let handover = Handover::default();
    let main = app.get_webview_window("main").ok_or("there is no main window")?;
    let (handle, given) = (app.clone(), handover.clone());
    main.with_webview(move |webview| {
        if with_view(|_| ()).is_some() {
            given.deliver();
            let _ = tx.send(Ok(()));
            return;
        }
        let app = handle.clone();
        create(&handle, &webview.environment(), Box::new(move |made| {
            let view = match made {
                Ok(view) if given.deliver() => view,
                // 遅れて届いたものは、自分だけを片付ける。今のパネルには触らない
                Ok(view) => return view.close(&app),
                Err(error) => {
                    let _ = tx.send(Err(error));
                    return;
                }
            };
            VIEW.with(|now| *now.borrow_mut() = Some(view.clone()));
            let _ = tx.send(Ok(()));
            view.forward(&app);
            // 作っている間に大きさが変わっていても合わせる
            view.resize();
        }));
    }).map_err(|error| error.to_string())?;
    handover.wait(&rx, CREATION_LIMIT)
}

/// VR 画面を消す
pub fn close(app: &AppHandle) -> std::result::Result<(), String> {
    *shown() = None;
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let view = VIEW.with(|view| view.borrow_mut().take());
        if let Some(view) = view {
            view.close(&handle);
        }
    }).map_err(|error| error.to_string())
}

fn stage() -> Result<(Compositor, HWND)> {
    STAGE.with(|stage| {
        let mut stage = stage.borrow_mut();
        if stage.is_none() {
            // Compositor には、同じスレッドの DispatcherQueue が要る
            let queue = unsafe {
                CreateDispatcherQueueController(DispatcherQueueOptions {
                    dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
                    threadType: DQTYPE_THREAD_CURRENT,
                    apartmentType: DQTAT_COM_STA,
                })?
            };
            let compositor = Compositor::new()?;
            let parent = unsafe {
                CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("STATIC"), w!("VRCT VR Panel host"), WS_POPUP,
                                crate::offscreen::offscreen_x()?, 0, INITIAL_SIZE.0 as i32, INITIAL_SIZE.1 as i32, None, None, None, None)?
            };
            crate::offscreen::keep(parent)?;
            *stage = Some(Stage { _queue: queue, compositor, parent });
        }
        let stage = stage.as_ref().unwrap();
        Ok((stage.compositor.clone(), stage.parent))
    })
}

type Made = Box<dyn FnOnce(Result<Rc<View>>)>;

/// 1 回だけ、できたもの (ページを開き始めたところ) か、できなかった理由を `done` に渡す。できなかったものは閉じてある
fn create(app: &AppHandle, environment: &ICoreWebView2Environment, done: Made) {
    let done = Rc::new(Cell::new(Some(done)));
    let finish = move |made| if let Some(done) = done.take() { done(made) };
    let started = stage().and_then(|(compositor, parent)| {
        let root = compositor.CreateContainerVisual()?;
        let (app, assets, finish) = (app.clone(), environment.clone(), finish.clone());
        let handler = CreateCoreWebView2CompositionControllerCompletedHandler::create(Box::new(move |error, comp| {
            let view = error.and_then(|_| comp.ok_or_else(|| Error::from(E_POINTER))).and_then(|comp| {
                let controller: ICoreWebView2Controller = comp.cast()?;
                set_up(&app, &assets, root, comp).inspect_err(|_| drop(unsafe { controller.Close() }))
            });
            match view {
                Ok((view, page)) => navigate(&app, view, page, finish),
                Err(error) => finish(Err(error)),
            }
            Ok(())
        }));
        unsafe { environment.cast::<ICoreWebView2Environment3>()?.CreateCoreWebView2CompositionController(parent, &handler) }
    });
    if let Err(error) = started {
        finish(Err(error));
    }
}

/// SHIM を入れてからページを開く
fn navigate(app: &AppHandle, view: Rc<View>, page: String, finish: impl FnOnce(Result<Rc<View>>) + Clone + 'static) {
    let (app, made, then) = (app.clone(), view.clone(), finish.clone());
    let failed = {
        let app = app.clone();
        move |view: &View, error| {
            view.close(&app);
            Err(error)
        }
    };
    let late = failed.clone();
    let handler = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |error, _| {
        let opened = error.and_then(|_| unsafe { made.webview.Navigate(&HSTRING::from(&page)) });
        then(match opened {
            Ok(()) => Ok(made),
            Err(error) => late(&made, error),
        });
        Ok(())
    }));
    if let Err(error) = unsafe { view.webview.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(SHIM), &handler) } {
        finish(failed(&view, error));
    }
}

/// ページを開く手前まで。戻すのは、開くページの URL も
fn set_up(app: &AppHandle, environment: &ICoreWebView2Environment, root: ContainerVisual, comp: ICoreWebView2CompositionController) -> Result<(Rc<View>, String)> {
    unsafe {
        comp.SetRootVisualTarget(&root.cast::<IUnknown>()?)?;
        let controller: ICoreWebView2Controller = comp.cast()?;
        // ページの 1 px を Visual の 1 px にする。画面の表示倍率とテキストのサイズは入れない
        let scale: ICoreWebView2Controller3 = controller.cast()?;
        scale.SetBoundsMode(COREWEBVIEW2_BOUNDS_MODE_USE_RAW_PIXELS)?;
        scale.SetShouldDetectMonitorScaleChanges(false)?;
        scale.SetRasterizationScale(1.0)?;
        controller.SetIsVisible(true)?;
        let webview = controller.CoreWebView2()?;
        // Tauri の窓と同じ
        let settings = webview.Settings()?;
        settings.SetIsStatusBarEnabled(false)?;
        settings.SetIsZoomControlEnabled(false)?;
        settings.SetAreDevToolsEnabled(cfg!(debug_assertions))?;

        let dev = app.config().build.dev_url.as_ref().filter(|_| tauri::is_dev()).and_then(|url| url.join("vr.html").ok());
        let page = dev.as_ref().map_or_else(|| format!("{ORIGIN}/vr.html"), |url| url.to_string());
        if dev.is_none() {
            serve_assets(app, environment, &webview)?;
        }
        guard(app, &webview, &page)?;
        let (receiver, own) = (app.clone(), page.clone());
        webview.add_WebMessageReceived(&WebMessageReceivedEventHandler::create(Box::new(move |sender, args| {
            let Some(args) = args else { return Ok(()) };
            let (mut source, mut message) = (PWSTR::null(), PWSTR::null());
            args.Source(&mut source)?;
            args.WebMessageAsJson(&mut message)?;
            let (source, message) = (take_pwstr(source), take_pwstr(message));
            if source == own && is_current(sender.as_ref()) {
                receive(&receiver, &message);
            }
            Ok(())
        })), &mut 0)?;
        let view = View { root, comp, controller, webview, page: Cell::new(0), listeners: RefCell::default(), forwards: RefCell::default() };
        Ok((Rc::new(view), page))
    }
}

/// VR 画面のほかは開かない
fn guard(app: &AppHandle, webview: &ICoreWebView2, page: &str) -> Result<()> {
    let page = page.to_string();
    unsafe {
        webview.add_NavigationStarting(&NavigationStartingEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut uri = PWSTR::null();
            args.Uri(&mut uri)?;
            if take_pwstr(uri) != page {
                args.SetCancel(true)?;
            }
            Ok(())
        })), &mut 0)?;
        webview.add_NewWindowRequested(&NewWindowRequestedEventHandler::create(Box::new(|_, args| {
            args.map_or(Ok(()), |args| args.SetHandled(true))
        })), &mut 0)?;
        crate::recovery::watch_page(app, webview, crate::recovery::Page::VrPanel)?;
        // SHIM より前。前のページからの要求は、もう来ない
        webview.add_ContentLoading(&ContentLoadingEventHandler::create(Box::new(|sender, _| {
            if is_current(sender.as_ref()) {
                with_view(View::new_page);
            }
            Ok(())
        })), &mut 0)
    }
}

/// Tauri の窓に返すものと同じヘッダー (tauri の protocol/tauri.rs)
fn headers(mime_type: &str, csp: Option<&str>) -> String {
    let csp = csp.map(|csp| format!("\r\nContent-Security-Policy: {csp}")).unwrap_or_default();
    format!("Content-Type: {mime_type}\r\nAccess-Control-Allow-Origin: {ORIGIN}{csp}")
}

/// 画面のファイルを、Tauri の窓と同じ所 (exe に埋め込んだもの) から出す
fn serve_assets(app: &AppHandle, environment: &ICoreWebView2Environment, webview: &ICoreWebView2) -> Result<()> {
    let (app, environment) = (app.clone(), environment.clone());
    unsafe {
        webview.AddWebResourceRequestedFilter(&HSTRING::from(format!("{ORIGIN}/*")), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
        webview.add_WebResourceRequested(&WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut uri = PWSTR::null();
            args.Request()?.Uri(&mut uri)?;
            let uri = take_pwstr(uri);
            let path = uri.strip_prefix(ORIGIN).and_then(|path| path.split(['?', '#']).next()).unwrap_or_default().to_string();
            let response = match app.asset_resolver().get(path) {
                Some(asset) => {
                    let body = SHCreateMemStream(Some(&asset.bytes)).ok_or_else(|| Error::from(E_FAIL))?;
                    environment.CreateWebResourceResponse(&body, 200, w!("OK"), &HSTRING::from(headers(&asset.mime_type, asset.csp_header.as_deref())))?
                }
                None => environment.CreateWebResourceResponse(None, 404, w!("Not Found"), w!(""))?,
            };
            args.SetResponse(&response)
        })), &mut 0)
    }
}

// ----------------------------------------------------------------------------------- ページから

#[derive(Debug, PartialEq)]
enum Request<'a> {
    Listen { event: &'a str, handler: u64 },
    Unlisten { id: u64 },
    Emit { event: &'a str, payload: &'a Value },
}

/// 通すのは、vr.html が使っているものだけ。Err は断ったもの
fn read<'a>(cmd: &'a str, args: &'a Value) -> std::result::Result<Request<'a>, String> {
    let event = args["event"].as_str().unwrap_or_default();
    match cmd {
        "plugin:event|listen" if LISTENED.contains(&event) => {
            Ok(Request::Listen { event, handler: args["handler"].as_u64().ok_or("no handler")? })
        }
        "plugin:event|unlisten" => Ok(Request::Unlisten { id: args["eventId"].as_u64().ok_or("no eventId")? }),
        "plugin:event|emit" if EMITTED.contains(&event) => {
            let payload = &args["payload"];
            if event == REQUEST_EVENT {
                let path = payload["path"].as_str().unwrap_or_default();
                if !REQUESTS.contains(path) {
                    return Err(format!("request {path}"));
                }
            }
            Ok(Request::Emit { event, payload })
        }
        _ => Err(format!("{cmd} {event}")),
    }
}

/// {id, cmd, args}。答えは {id, result} か {id, error}
fn receive(app: &AppHandle, message: &str) {
    let Ok(message) = serde_json::from_str::<Value>(message) else { return };
    let done = read(message["cmd"].as_str().unwrap_or_default(), &message["args"]).and_then(|request| match request {
        Request::Listen { event, handler } => {
            let id = next();
            with_view(|view| view.listeners.borrow_mut().push((id, event.into(), handler)));
            Ok(json!(id))
        }
        Request::Unlisten { id } => {
            with_view(|view| view.listeners.borrow_mut().retain(|(listener, _, _)| *listener != id));
            Ok(Value::Null)
        }
        Request::Emit { event, payload } => {
            if event == READY_EVENT {
                with_view(View::ready);
            }
            app.emit(event, payload).map(|_| Value::Null).map_err(|error| error.to_string())
        }
    });
    let id = &message["id"];
    let reply = match &done {
        Ok(result) => json!({"id": id, "result": result}),
        Err(error) => {
            let error: String = error.chars().take(100).collect();
            if REFUSED.with(|refused| refused.borrow_mut().insert(error.clone())) {
                crate::startup_log(&format!("Not allowed for the VR panel: {error}"));
            }
            json!({"id": id, "error": format!("not allowed for the VR panel: {error}")})
        }
    };
    with_view(|view| {
        view.post(&reply.to_string());
        if let (Ok(id), Some(PROBE_EVENT), Some(number)) = (&done, message["args"]["event"].as_str(), PROBE.get()) {
            if id.is_u64() {
                view.tell(PROBE_EVENT, &number.to_string());
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_way_is_chosen_by_the_variable_and_else_by_the_constant() {
        assert!(window_wanted(Some("window")));
        assert!(!window_wanted(Some("visual")));
        for other in [None, Some(""), Some("1")] {
            assert_eq!(window_wanted(other), WINDOW_BY_DEFAULT);
        }
    }

    #[test]
    fn a_panel_made_too_late_is_not_taken_and_one_made_in_time_is_not_given_up() {
        let late = Handover::default();
        assert!(late.give_up() && !late.deliver());
        let in_time = Handover::default();
        assert!(in_time.deliver() && !in_time.give_up());
    }

    #[test]
    fn a_panel_made_just_before_the_limit_is_not_waited_for_without_an_end() {
        // できたと決まり、答えはまだ (残した tx からは、いつまでも来ない)
        let (_tx, answer) = mpsc::channel();
        let made = Handover::default();
        assert!(made.deliver());
        let (done, waited) = mpsc::channel();
        std::thread::spawn(move || done.send(made.wait(&answer, Duration::ZERO)));
        assert_eq!(waited.recv_timeout(Duration::from_secs(10)), Ok(Ok(())));
    }

    #[test]
    fn files_come_with_the_headers_of_tauris_windows() {
        assert_eq!(headers("text/html", None), "Content-Type: text/html\r\nAccess-Control-Allow-Origin: http://tauri.localhost");
        assert!(headers("text/html", Some("default-src 'self'")).ends_with("\r\nContent-Security-Policy: default-src 'self'"));
        // Tauri は、ここに書いたヘッダーも付ける。書くときは headers にも足す
        let config: Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert!(config["app"]["security"]["headers"].is_null());
    }

    fn emit(event: &str, payload: Value) -> Value {
        json!({"event": event, "payload": payload})
    }

    #[test]
    fn what_the_page_uses_is_let_through() {
        for event in LISTENED {
            let args = json!({"event": event, "target": {"kind": "Any"}, "handler": 3});
            assert_eq!(read("plugin:event|listen", &args), Ok(Request::Listen { event, handler: 3 }));
        }
        assert_eq!(read("plugin:event|unlisten", &json!({"event": "vr-panel-state", "eventId": 7})), Ok(Request::Unlisten { id: 7 }));
        for (event, payload) in [("vr-panel-ready", Value::Null), ("vr-panel-config-page", json!(true)),
                                 ("vr-panel-stdout", json!({"path": "/run/keyboard_key", "value": "a"})),
                                 ("vr-panel-stdout", json!({"path": "/set/data/selected_tab_no", "value": "1", "languageRequest": {}}))] {
            assert_eq!(read("plugin:event|emit", &emit(event, payload.clone())), Ok(Request::Emit { event, payload: &payload }));
        }
    }

    #[test]
    fn everything_else_is_refused() {
        // コマンド、プラグイン、ほかの窓あて
        for cmd in ["backend_request", "connect_backend", "wait_for_backend", "set_vr_panel_window", "get_font_list", "",
                    "plugin:event|emit_to", "plugin:shell|open", "plugin:shell|spawn", "plugin:window|close",
                    "plugin:webview|create_webview_window", "plugin:global-shortcut|register", "plugin:app|version"] {
            for args in [Value::Null, json!({"event": "vr-panel-ready", "payload": null, "handler": 1, "eventId": 1})] {
                assert!(read(cmd, &args).is_err(), "{cmd}");
            }
        }
        // 知らせ: 受け取るものを出す、出すものを受け取る、Tauri のもの、知らないもの
        for event in ["vr-panel-ready", "vr-panel-stdout", "vr-panel-config-page", "tauri://close-requested", "other", ""] {
            assert!(read("plugin:event|listen", &json!({"event": event, "handler": 1})).is_err(), "{event}");
        }
        for event in ["vr-panel-state", "vr-panel-pointer", "vr-panel-probe", "tauri://close-requested", "other", ""] {
            assert!(read("plugin:event|emit", &emit(event, Value::Null)).is_err(), "{event}");
        }
        // 要求: 終わらせる、更新する、開く、取り込む、鍵、メイン画面だけのもの、形の違うもの
        for path in ["/run/shutdown", "/run/update_software", "/run/open_filepath_logs", "/run/download_ctranslate2_weight",
                     "/set/data/deepl_auth_key", "/get/data/deepl_auth_key", "/delete/data/deepl_auth_key", "/run/send_message_box",
                     "/set/disable/overlay_vr_panel", "/set/data/main_window_geometry", "/run/keyboard_key/", "/RUN/keyboard_key", ""] {
            assert!(read("plugin:event|emit", &emit("vr-panel-stdout", json!({"path": path}))).is_err(), "{path}");
        }
        for payload in [Value::Null, json!("/run/keyboard_key"), json!({"path": ["/run/keyboard_key"]}), json!({"endpoint": "/run/keyboard_key"})] {
            assert!(read("plugin:event|emit", &emit("vr-panel-stdout", payload)).is_err());
        }
        assert!(read("plugin:event|listen", &json!({"event": "vr-panel-state"})).is_err());
        assert!(read("plugin:event|unlisten", &json!({"event": "vr-panel-state"})).is_err());
    }
}
