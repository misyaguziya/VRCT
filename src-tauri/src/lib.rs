use tauri::{Manager, PhysicalPosition, Runtime, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use std::fs::{create_dir_all, OpenOptions};
use std::io::{Error, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg_attr(not(feature = "backend"), path = "sidecar.rs")]
mod backend;
#[cfg(windows)]
mod offscreen;
#[cfg(windows)]
mod webview_runtime;

// WebView2は同じプロセス内の全ウィンドウで起動引数が一致している必要があるため、
// tauri.conf.json の main ウィンドウと同じ値にする。Tauri既定の --disable-features に加えて、
// 隠れたウィンドウの描画停止を無効にする (VRパネルは画面外に置いて撮影するため)。
const BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,CalculateNativeWinOcclusion --disable-backgrounding-occluded-windows --disable-renderer-backgrounding";

// VRオーバーレイに映す画面。バックエンドは本体の PID と VR パネル専用の Win32 クラスで探す。
// VR UI が ON の間だけ作る (set_vr_panel_window)。OFF の間も動かしておくと、使わない人にも負荷がかかる
fn create_vr_panel_window<R: Runtime, M: Manager<R>>(manager: &M) -> tauri::Result<()> {
    // 開発用: VRCT_DESKTOP_VR_PANEL を付けて起動すると、VR 画面をデスクトップに出してマウスで触れる
    // (値はその縮小率。数でなければ 0.6: 全体が1枚の画面に入るように)
    let desktop = cfg!(debug_assertions).then(|| std::env::var("VRCT_DESKTOP_VR_PANEL").ok()).flatten()
        .map(|zoom| zoom.parse::<f64>().ok().filter(|z| *z > 0.0).unwrap_or(0.6));
    let zoom = desktop.unwrap_or(1.0);
    let builder = WebviewWindowBuilder::new(manager, "vr_panel", WebviewUrl::App("vr.html".into()));
    #[cfg(windows)]
    let builder = builder.window_classname("VRCT.VrPanel"); // vrct-overlay/src/window.rs と同じ値
    let window = builder
        .title("VRCT VR Panel")
        // 既定の並び (src-ui/views/vr/vr_layout.json の atlas)。ログの大きさを変えるとバックエンドが合わせて変える
        .inner_size(1690.0 * zoom, 1448.0 * zoom)
        .decorations(desktop.is_some())
        .resizable(desktop.is_some())
        .skip_taskbar(desktop.is_none())
        .focused(false)
        .visible(false)
        .additional_browser_args(BROWSER_ARGS)
        .build()?;
    // 画面外に置く。Windows ではビルダーの .position() が効かず既定の位置 (画面内) に出るため、
    // 作ってから動かし、動かした後で表示する (撮影のため、表示状態で画面外に置いておく)
    if desktop.is_some() {
        window.set_position(PhysicalPosition::new(0, 0))?;
    } else {
        keep_offscreen(&window)?;
    }
    ignore_text_scale(&window, window.scale_factor()?);
    if desktop.is_some() {
        window.set_zoom(zoom)?;
    }
    window.show()?;
    Ok(())
}

// デスクトップ全体の外に置き、モニターの構成が変わったら置き直す (offscreen.rs)。
// 窓の見張りは窓を持つスレッド (メインのイベントループ) でしか付けられない
#[cfg(windows)]
fn keep_offscreen<R: Runtime>(window: &tauri::WebviewWindow<R>) -> tauri::Result<()> {
    // 読めなければ以前の固定の位置 (窓は出して VR 画面を映す)
    let x = offscreen::offscreen_x().unwrap_or_else(|error| {
        startup_log(&format!("Virtual desktop width could not be read: {error}"));
        -10000
    });
    window.set_position(PhysicalPosition::new(x, 0))?;
    let hwnd = window.hwnd()?.0 as isize;
    window.run_on_main_thread(move || {
        if let Err(error) = offscreen::keep(windows::Win32::Foundation::HWND(hwnd as *mut _)) {
            startup_log(&format!("VR panel could not be kept outside the desktop: {error}"));
        }
    })
}

#[cfg(not(windows))]
fn keep_offscreen<R: Runtime>(window: &tauri::WebviewWindow<R>) -> tauri::Result<()> {
    window.set_position(PhysicalPosition::new(-10000, -10000))
}

// VR画面に Windows の「テキストのサイズ」(アクセシビリティ) を反映させない。
// WebView2 の描画倍率は既定で「モニターのDPI × テキストのサイズ」になり、VR画面では中身だけが大きく描かれる。
// バックエンド (vrct-overlay) はDPIの倍率で領域を切り出してVRに映すので、100% 以外だとずれて操作できなくなる。
// メイン画面は配置し直されて崩れないので、テキストのサイズをそのまま反映する。
// 自動の追従を止めるので、DPI が変わったら呼び直す (WindowEvent::ScaleFactorChanged)
fn ignore_text_scale<R: Runtime>(window: &tauri::WebviewWindow<R>, scale: f64) {
    #[cfg(windows)]
    {
        let label = window.label().to_string();
        let result = window.with_webview(move |webview| {
            use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Controller3;
            use windows_core::Interface;
            let applied = webview.controller().cast::<ICoreWebView2Controller3>().and_then(|controller| unsafe {
                controller.SetShouldDetectMonitorScaleChanges(false)?;
                controller.SetRasterizationScale(scale)
            });
            if let Err(error) = applied {
                startup_log(&format!("Text scale could not be ignored ({label}): {error}"));
            }
        });
        if let Err(error) = result {
            startup_log(&format!("Text scale could not be ignored ({}): {error}", window.label()));
        }
    }
    #[cfg(not(windows))]
    let _ = (window, scale);
}

// メイン画面のプロセスが落ちたら、設定を保存して VRCT を終える (sidecar の版では、画面からの合図が 60 秒来ないと
// sidecar がそうしていた)。描画の補助のプロセス (GPU など) は WebView2 が自分で起動し直すので数えない
#[cfg(all(windows, feature = "backend"))]
fn quit_when_the_page_dies(window: &tauri::WebviewWindow) {
    use webview2_com::{Microsoft::Web::WebView2::Win32::*, ProcessFailedEventHandler};
    let app = window.app_handle().clone();
    let watched = window.with_webview(move |webview| {
        let handler = ProcessFailedEventHandler::create(Box::new(move |_, args| {
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            if let Some(args) = args {
                unsafe { args.ProcessFailedKind(&mut kind)? };
            }
            if matches!(kind, COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED
                              | COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED) {
                startup_log(&format!("The main window's WebView2 process ended ({}); closing VRCT", kind.0));
                backend::quit(&app);
            }
            Ok(())
        }));
        let added = unsafe { webview.controller().CoreWebView2().and_then(|page| page.add_ProcessFailed(&handler, &mut 0)) };
        if let Err(error) = added {
            startup_log(&format!("The main window's WebView2 could not be watched: {error}"));
        }
    });
    if let Err(error) = watched {
        startup_log(&format!("The main window's WebView2 could not be watched: {error}"));
    }
}

fn startup_log_path(executable_path: &Path) -> PathBuf {
    executable_path
        .parent()
        .unwrap_or(Path::new("."))
        .join("logs")
        .join("startup.log")
}

fn startup_log(message: &str) {
    let Ok(executable_path) = std::env::current_exe() else {
        return;
    };
    let log_path = startup_log_path(&executable_path);
    let Some(log_directory) = log_path.parent() else {
        return;
    };
    if create_dir_all(log_directory).is_err() {
        return;
    }
    let Ok(mut log_file) = OpenOptions::new().create(true).append(true).open(log_path) else {
        return;
    };
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs());
    let _ = writeln!(log_file, "[{timestamp}] {message}");
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    startup_log("VRCT startup began");
    #[cfg(windows)]
    webview_runtime::use_installed_runtime();
    backend::start();
    let result = tauri::Builder::default()
        .setup(|app| {
            backend::set_app(app.handle());
            let main_window = app.get_webview_window("main").ok_or_else(|| {
                Error::other("main webview window was not created")
            })?;
            main_window.show()?;
            if let Err(error) = main_window.set_focus() {
                startup_log(&format!("Main window focus failed: {error}"));
            }
            startup_log("Main window is ready");
            #[cfg(all(windows, feature = "backend"))]
            quit_when_the_page_dies(&main_window);

            #[cfg(debug_assertions)]
            { main_window.open_devtools(); }

            Ok(())
        })
        // 画面外の vr_panel ウィンドウが残ることがあるため「最後のウィンドウが閉じたら終了」に頼れない。
        // main が閉じたらアプリを終了する。バックエンドを持つ版では、終了処理が済むまで窓を残す
        // (× のボタン、Alt+F4、タスクバー、インストーラーのどれもここに来る)。
        .on_window_event(|window, event| match event {
            WindowEvent::CloseRequested { api, .. } if window.label() == "main" && cfg!(feature = "backend") => {
                api.prevent_close();
                backend::quit(window.app_handle());
            }
            WindowEvent::Destroyed if window.label() == "main" => backend::quit(window.app_handle()),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } if window.label() == "vr_panel" => {
                if let Some(webview_window) = window.app_handle().get_webview_window(window.label()) {
                    ignore_text_scale(&webview_window, *scale_factor);
                }
            }
            _ => {}
        })
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .invoke_handler(tauri::generate_handler![get_font_list, set_vr_panel_window, backend::connect_backend,
                                                  backend::wait_for_backend, backend::backend_request])
        .build(tauri::generate_context!())
        // Windows の終了では、窓を閉じる要求が来ずにここへ来る
        .map(|app| app.run(|_, event| if let tauri::RunEvent::Exit = event { backend::before_exit() }));
    match result {
        Ok(()) => startup_log("VRCT event loop ended"),
        Err(error) => {
            startup_log(&format!("VRCT startup failed: {error}"));
            panic!("error while running tauri application: {error}");
        }
    }
}


// VR UI の ON/OFF に合わせて、VR画面のウィンドウを作る・消す (メイン画面が設定に合わせて呼ぶ)。
// ウィンドウを作るので async にする (同期コマンドから作ると Windows で固まることがある)
//
// OFF→ON を素早く繰り返すと、destroy を頼んだ直後はラベルが残っていて、ON が「もうある」と見なされて
// 何もせず、そのあとウィンドウが消えて無い状態になる。呼び出しを1つずつにし (VR_PANEL_LOCK)、
// destroy はウィンドウが消えるのを待ってから戻る。
static VR_PANEL_LOCK: tauri::async_runtime::Mutex<()> = tauri::async_runtime::Mutex::const_new(());

#[tauri::command]
async fn set_vr_panel_window(app: tauri::AppHandle, open: bool) -> Result<(), String> {
    let _guard = VR_PANEL_LOCK.lock().await;
    match (open, app.get_webview_window("vr_panel")) {
        (true, None) => create_vr_panel_window(&app).map_err(|error| {
            startup_log(&format!("VR panel window creation failed: {error}"));
            error.to_string()
        }),
        (false, Some(window)) => {
            window.destroy().map_err(|error| error.to_string())?;
            // 消えるのを待つ (最大2秒)。待たずに戻ると、次の ON がまだ残っているウィンドウを見てしまう
            for _ in 0..40 {
                if app.get_webview_window("vr_panel").is_none() {
                    break;
                }
                tauri::async_runtime::spawn_blocking(|| std::thread::sleep(std::time::Duration::from_millis(50)))
                    .await
                    .map_err(|error| error.to_string())?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}


use font_kit::{source::SystemSource};
use std::collections::HashSet;

#[tauri::command]
async fn get_font_list() -> Vec<String> {
    let source = SystemSource::new();
    let mut font_families = HashSet::new();

    if let Ok(fonts) = source.all_fonts() {
        for font in fonts {
            if let Ok(info) = font.load() {
                font_families.insert(info.family_name().to_string());
            }
        }
    }

    font_families.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::startup_log_path;
    use std::path::Path;

    #[test]
    fn startup_log_is_stored_next_to_the_application() {
        assert_eq!(
            startup_log_path(Path::new(r"C:\VRCT\VRCT.exe")),
            Path::new(r"C:\VRCT\logs\startup.log")
        );
    }
}
