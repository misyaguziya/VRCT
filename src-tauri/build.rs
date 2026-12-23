fn main() {
    // The exe's FileVersion / ProductVersion strings: tauri-winres takes them from CARGO_PKG_VERSION
    // (this crate's 0.0.0). The app's version is package.json's, as tauri.conf.json's.
    println!("cargo:rerun-if-changed=../package.json");
    let package: serde_json::Value =
        serde_json::from_slice(&std::fs::read("../package.json").expect("package.json")).expect("package.json");
    let version = package["version"].as_str().expect("package.json version");
    std::env::set_var("CARGO_PKG_VERSION", version);
    // ここに並べたコマンドは、capabilities で許した窓からしか呼べなくなる
    let commands = tauri_build::AppManifest::new()
        .commands(&["get_font_list", "set_vr_panel_window", "connect_backend", "wait_for_backend", "backend_request"]);
    if let Err(error) = tauri_build::try_build(tauri_build::Attributes::new().app_manifest(commands)) {
        panic!("{error:#}");
    }
}
