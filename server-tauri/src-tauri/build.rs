fn main() {
    // the exe's version strings: package.json's version, as tauri.conf.json's (VRCT's src-tauri does the same)
    println!("cargo:rerun-if-changed=../package.json");
    // the exe's icon: with a rerun-if-changed above, cargo would not run this again for new icons
    println!("cargo:rerun-if-changed=icons");
    let package: serde_json::Value = serde_json::from_slice(&std::fs::read("../package.json").expect("package.json")).expect("package.json");
    std::env::set_var("CARGO_PKG_VERSION", package["version"].as_str().expect("package.json version"));
    tauri_build::build()
}
