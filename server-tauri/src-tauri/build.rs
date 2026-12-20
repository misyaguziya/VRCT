fn main() {
    // the exe's version strings: package.json's version, as tauri.conf.json's (VRCT's src-tauri does the same)
    println!("cargo:rerun-if-changed=../package.json");
    // the exe's icon: with a rerun-if-changed above, cargo would not run this again for new icons
    println!("cargo:rerun-if-changed=icons");
    let package: serde_json::Value = serde_json::from_slice(&std::fs::read("../package.json").expect("package.json")).expect("package.json");
    std::env::set_var("CARGO_PKG_VERSION", package["version"].as_str().expect("package.json version"));
    // ctranslate2.dll delay-loaded: the AMD part's ROCm one is loaded in its place at the start
    // (vrct_server::gpu::preload_amd), before the first CTranslate2 call
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:ctranslate2.dll");
    println!("cargo:rustc-link-arg-bins=delayimp.lib");
    tauri_build::build()
}
