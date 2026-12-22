/// package.json's "version" (tauri.conf.json points at package.json too)
fn app_version() -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../package.json");
    println!("cargo:rerun-if-changed={path}");
    let text = std::fs::read_to_string(path).expect("package.json");
    let after = text.split("\"version\"").nth(1).expect("no version in package.json");
    after.split('"').nth(1).expect("version").to_string()
}

fn main() {
    println!("cargo:rustc-env=VRCT_VERSION={}", app_version());
}
