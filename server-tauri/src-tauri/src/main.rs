//! VRCT-Server's window and tray (design-lite.md §3.5, §4). The server runs in this process
//! (vrct-server's Controller); closing the window leaves it in the tray, Quit stops it.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod update;

use std::path::PathBuf;
use std::sync::Arc;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, State, WindowEvent, Wry};
use tauri_plugin_dialog::DialogExt;
use vrct_server::control::{ConfigChange, Controller, Status};
use vrct_server::Paths;

type Ctl<'a> = State<'a, Arc<Controller>>;

struct Tray {
    show: MenuItem<Wry>,
    quit: MenuItem<Wry>,
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[tauri::command]
fn status(c: Ctl) -> Status {
    c.status()
}

#[tauri::command]
fn start(c: Ctl) -> Result<(), String> {
    c.start().map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn stop(c: Ctl) {
    c.stop();
}

/// Off the window's thread: another process may have the settings file, or the disk be slow
async fn changed(c: Ctl<'_>, change: impl FnOnce(&Controller) -> anyhow::Result<()> + Send + 'static) -> Result<(), String> {
    let c = c.inner().clone();
    tauri::async_runtime::spawn_blocking(move || change(&c)).await.map_err(text)?.map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn save_config(c: Ctl<'_>, change: ConfigChange) -> Result<(), String> {
    changed(c, |c| c.change_config(change)).await
}

#[tauri::command]
async fn choose_model_root(window: tauri::WebviewWindow, c: Ctl<'_>, title: String) -> Result<(), String> {
    let controller = c.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let current = controller.config().model_root.unwrap_or_else(|| controller.paths.data.clone());
        let mut dialog = window.dialog().file().set_parent(&window).set_title(title);
        if current.is_dir() {
            dialog = dialog.set_directory(current);
        }
        if let Some(folder) = dialog.blocking_pick_folder() {
            let root = folder.into_path().map_err(text)?;
            controller.set_model_root(Some(root)).map_err(|e| format!("{e:#}"))?;
        }
        Ok(())
    }).await.map_err(text)?
}

#[tauri::command]
async fn reset_model_root(c: Ctl<'_>) -> Result<(), String> {
    changed(c, |c| c.set_model_root(None)).await
}

/// The first-use guide closed (false: skipped or finished) or shown again from the settings page (true)
#[tauri::command]
async fn set_steps_shown(c: Ctl<'_>, shown: bool) -> Result<(), String> {
    changed(c, move |c| c.set_steps_shown(shown)).await
}

#[tauri::command]
async fn new_key(c: Ctl<'_>) -> Result<(), String> {
    changed(c, |c| c.new_key()).await
}

#[tauri::command]
fn download(c: Ctl, id: String) -> Result<(), String> {
    c.download(&id).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn cancel_download(c: Ctl, id: String) {
    c.cancel_download(&id);
}

/// Off the window's thread: it waits for the request the model may be answering
#[tauri::command]
async fn delete_model(c: Ctl<'_>, id: String) -> Result<(), String> {
    let c = c.inner().clone();
    tauri::async_runtime::spawn_blocking(move || c.delete(&id)).await.map_err(text)?.map_err(|e| format!("{e:#}"))
}

/// A GPU part of CTranslate2, "nvidia" or "amd" (cancelled with cancel_download and its id)
#[tauri::command]
fn download_gpu_part(c: Ctl, id: String) -> Result<(), String> {
    c.download_gpu_part(&id).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn delete_gpu_part(c: Ctl, id: String) -> Result<(), String> {
    c.delete_gpu_part(&id).map_err(|e| format!("{e:#}"))
}

/// A license page of a model (VRCT's models tab links) or the update's release page in the browser
#[tauri::command]
fn open_link(url: String) -> Result<(), String> {
    if !vrct_server::license_link(&url) && !update::release_page(&url) {
        return Err(format!("not a license or release link: {url}"));
    }
    std::process::Command::new("explorer").arg(&url).spawn().map(drop).map_err(text)
}

/// The tray menu in the screen's language
#[tauri::command]
fn tray_labels(tray: State<Tray>, show: String, quit: String) -> Result<(), String> {
    tray.show.set_text(show).map_err(text)?;
    tray.quit.set_text(quit).map_err(text)
}

fn show_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            // the settings, logs and default model storage in %LOCALAPPDATA%\VRCT-Server;
            // speech.cpp, llama.cpp and translation_settings in the app's resources
            // (VRCT_SERVER_DATA: another folder, for testing)
            let data = match std::env::var_os("VRCT_SERVER_DATA") {
                Some(dir) => PathBuf::from(dir),
                None => std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")).join("VRCT-Server"),
            };
            let paths = Paths { resources: app.path().resource_dir()?, data: data.clone() };
            let controller = Controller::new(data.join("config.json"), paths)?;
            // a port in use is shown on the screen
            let _ = controller.start();
            app.manage(controller);

            let show = MenuItem::with_id(app, "show", "Show", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &quit])?;
            TrayIconBuilder::with_id("main")
                .icon(app.default_window_icon().cloned().expect("the app's icon"))
                .tooltip("VRCT-Server")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => show_window(app),
                    "quit" => {
                        app.state::<Arc<Controller>>().stop();
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                        show_window(tray.app_handle());
                    }
                })
                .build(app)?;
            app.manage(Tray { show, quit });
            Ok(())
        })
        .on_window_event(|window, event| {
            // the server goes on in the tray
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![status, start, stop, save_config, choose_model_root, reset_model_root, new_key, download, cancel_download, delete_model, download_gpu_part, delete_gpu_part, open_link, set_steps_shown, tray_labels, update::check_update, update::install_update])
        .run(tauri::generate_context!())
        .expect("VRCT-Server");
}
