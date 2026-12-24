//! backend.rs の代わり (--no-default-features): バックエンドは、画面が起動する VRCT-sidecar.exe の中で動く
use serde_json::Value;
use tauri::ipc::Channel;
use tauri::AppHandle;

#[tauri::command]
pub fn connect_backend(_channel: Channel<Value>) -> bool {
    false
}

#[tauri::command]
pub async fn wait_for_backend() {}

#[tauri::command]
pub fn backend_request(_request: Value) -> Result<(), String> {
    Err("the backend is VRCT-sidecar.exe".into())
}

pub fn start() {}

pub fn set_app(_app: &AppHandle) {}

pub fn quit(app: &AppHandle) {
    app.exit(0);
}

pub fn before_exit() {}
