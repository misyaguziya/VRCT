fn main() {
    // the exe's icon (once a rerun-if-changed is printed, cargo runs this again only for the paths named)
    println!("cargo:rerun-if-changed=icons");
    // ctranslate2.dll delay-loaded: the AMD part's ROCm one is loaded in its place at the start
    // (vrct_server::gpu::preload_amd), before the first CTranslate2 call
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:ctranslate2.dll");
    println!("cargo:rustc-link-arg-bins=delayimp.lib");
    tauri_build::build()
}
