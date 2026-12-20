//! ctranslate2.dll delay-loaded (as VRCT's sidecar): the AMD part's ROCm one is loaded in its
//! place at the start (gpu::preload_amd), before the first CTranslate2 call
fn main() {
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:ctranslate2.dll");
    println!("cargo:rustc-link-arg-bins=delayimp.lib");
    // the bin's unit tests do not call CTranslate2 (LNK4199: nothing to delay-load)
    println!("cargo:rustc-link-arg-bins=/IGNORE:4199");
}
