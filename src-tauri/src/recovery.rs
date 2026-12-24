//! 画面の WebView2 のプロセスが落ちたときに、画面を作り直す。バックエンドは動き続け、作り直した画面には、読み込み直した
//! 画面と同じように今の状態を送る (backend.rs の connect_backend)。VR 画面は、メイン画面が読み込まれると作り直す
//! (VrPanelSyncController)。落ちずに固まったものは見つけられない。
//! 描画の補助のプロセス (GPU など) は WebView2 が自分で起動し直すので数えない
use crate::{backend, startup_log};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, WebviewWindow, WebviewWindowBuilder};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, ProcessFailedEventHandler};

/// この時間にこの回数まで作り直す。超えたら、設定を保存して VRCT を終える
const LIMIT: (usize, Duration) = (3, Duration::from_secs(600));
static TIMES: Mutex<Vec<Instant>> = Mutex::new(Vec::new());
/// メインの窓を入れ替えている間。窓がなくなっても VRCT を終えない
static REPLACING: AtomicBool = AtomicBool::new(false);

pub fn is_replacing() -> bool {
    REPLACING.load(SeqCst)
}

/// 作り直してよいか (よければ 1 回と数える)
pub fn again(what: &str) -> bool {
    let yes = count(&mut TIMES.lock().unwrap_or_else(|e| e.into_inner()), Instant::now());
    startup_log(&format!("{what}; {}", if yes { "making it again" } else { "too often, giving up" }));
    yes
}

fn count(times: &mut Vec<Instant>, now: Instant) -> bool {
    times.retain(|&at| now.duration_since(at) < LIMIT.1);
    let yes = times.len() < LIMIT.0;
    if yes {
        times.push(now);
    }
    yes
}

/// メインの窓の WebView2 を見張る
pub fn watch(window: &WebviewWindow) {
    let app = window.app_handle().clone();
    let watched = window.with_webview(move |webview| {
        let handler = ProcessFailedEventHandler::create(Box::new(move |page, args| {
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            if let Some(args) = args {
                unsafe { args.ProcessFailedKind(&mut kind)? };
            }
            match kind {
                // 同じ WebView2 の環境の画面は、VR 画面も含めて全部閉じている
                COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => {
                    if again("WebView2's browser process ended") { replace(&app) } else { backend::quit(&app) }
                }
                COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED => {
                    if !again("The main window's WebView2 process ended") {
                        backend::quit(&app);
                    } else if let Some(page) = page {
                        unsafe { page.Reload()? };
                    }
                }
                _ => {}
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

/// メインの窓を、同じ場所に新しく作る
fn replace(app: &AppHandle) {
    REPLACING.store(true, SeqCst);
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
        REPLACING.store(false, SeqCst);
        match replaced {
            Ok(()) => startup_log("The main window was made again"),
            Err(error) => {
                startup_log(&format!("The main window could not be made again: {error}; closing VRCT"));
                backend::quit(&app);
            }
        }
    });
}

fn replace_main(app: &AppHandle) -> tauri::Result<()> {
    let config = app.config().app.windows.first().ok_or(tauri::Error::WindowNotFound)?.clone();
    let mut state = None;
    if let Some(old) = app.get_webview_window(&config.label) {
        state = Some((old.outer_position()?, old.inner_size()?, old.is_maximized()?, old.is_minimized()?, old.is_focused()?));
        old.destroy()?;
        crate::wait_until_gone(app, &config.label);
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
    window.show()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_that_keeps_dying_is_given_up() {
        let (mut times, start) = (vec![], Instant::now());
        let at = |seconds| start + Duration::from_secs(seconds);
        assert_eq!([0, 1, 2, 3, 599].map(|s| count(&mut times, at(s))), [true, true, true, false, false]);
        // 10 分前のものは数えない。断った分も数えない
        assert_eq!([600, 600, 601].map(|s| count(&mut times, at(s))), [true, false, true]);
    }
}
