#[path = "src/app/local_chat_send_sound/wav.rs"]
mod send_sound_wav;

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
    for (_, file, wav) in send_sound_wav::ASSETS {
        println!("cargo:rerun-if-changed=src/app/{file}");
        if let Err(reason) = send_sound_wav::pcm16_data_range(wav) {
            panic!("{file}: {reason}. Use a 16-bit WAVE_FORMAT_PCM (tag 1) RIFF/WAV file.");
        }
    }
}
