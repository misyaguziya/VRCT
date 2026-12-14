//! The local server process (src/local_server.rs) against a fake server (this test program, started
//! again) standing in for speech.cpp. The ignored tests run the real
//! speech.exe: VRCT_SPEECH_EXE (speech.exe), VRCT_SPEECH_MODEL (a GGUF) and optionally
//! VRCT_SPEECH_WAV (a 16 kHz mono 16-bit speech WAV; default native/testdata/whisper/audio/ja00.wav):
//!   cargo test --release -p vrct-backend --test local_server speech_cpp_transcribes_a_wav -- --ignored --nocapture
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Duration;
use vrct_backend::local_server::{start_speech_server, LocalServer};

/// This test program itself stands in for speech.cpp: started with a test's name (`--exact`) and the
/// port, it runs that "child" test, which is a server (the other tests, run normally, skip it)
fn fake_server() -> PathBuf {
    std::env::current_exe().unwrap()
}

fn fake_args(child: &str, rest: &[&str]) -> Vec<String> {
    ["--exact", child, "--nocapture", "--test-threads=1"].into_iter().chain(rest.iter().copied()).map(String::from).collect()
}

/// The arguments after the child's name, or None when this is a normal run of the tests
fn child_args(child: &str) -> Option<Vec<String>> {
    let args: Vec<String> = std::env::args().collect();
    args.iter().any(|a| a == child).then(|| args.iter().skip_while(|a| *a != "--test-threads=1").skip(1).cloned().collect())
}

#[test]
fn child_ready() {
    let Some(args) = child_args("child_ready") else { return };
    std::thread::sleep(Duration::from_millis(300));
    let server = tiny_http::Server::http(format!("127.0.0.1:{}", args[0])).unwrap();
    for request in server.incoming_requests() {
        let _ = request.respond(tiny_http::Response::from_string("ok"));
    }
}

#[test]
fn child_exit() {
    if child_args("child_exit").is_some() {
        std::process::exit(3);
    }
}

/// Runs, never listens; its process id goes to the file in the second argument
#[test]
fn child_never() {
    let Some(args) = child_args("child_never") else { return };
    std::fs::write(&args[1], std::process::id().to_string()).unwrap();
    std::thread::sleep(Duration::from_secs(600));
}

#[test]
fn child_owns_starting_server() {
    let Some(args) = child_args("child_owns_starting_server") else { return };
    let args = fake_args("child_spawns_descendant", &[&args[0], "声 \"A\"\\", "", "{port}"]);
    let _ = LocalServer::start(&fake_server(), &args, "/health", Duration::from_secs(30), &log("owner"));
}

#[test]
fn child_spawns_descendant() {
    let Some(args) = child_args("child_spawns_descendant") else { return };
    assert_eq!(&args[1..3], ["声 \"A\"\\", ""]);
    assert!(args[3].parse::<u16>().unwrap() > 0);
    let mut child = std::process::Command::new(fake_server()).args(fake_args("child_waits", &[])).spawn().unwrap();
    let pending = Path::new(&args[0]).with_extension("tmp");
    std::fs::write(&pending, format!("{} {}", std::process::id(), child.id())).unwrap();
    std::fs::rename(pending, &args[0]).unwrap();
    child.wait().unwrap();
}

#[test]
fn child_waits() {
    if child_args("child_waits").is_some() { std::thread::sleep(Duration::from_secs(30)); }
}

#[test]
fn losing_the_owner_during_startup_ends_the_server_and_its_descendant() {
    use std::os::windows::process::CommandExt;
    use std::time::Instant;
    let marker = log("starting server processes");
    std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
    let _ = std::fs::remove_file(&marker);
    let mut owner = std::process::Command::new(fake_server())
        .args(fake_args("child_owns_starting_server", &[marker.to_str().unwrap()]))
        .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW).spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let pids = loop {
        let text = std::fs::read_to_string(&marker).unwrap_or_default();
        let ids: Vec<u32> = text.split_whitespace().filter_map(|s| s.parse().ok()).collect();
        if ids.len() == 2 || Instant::now() >= deadline { break ids; }
        std::thread::sleep(Duration::from_millis(20));
    };
    owner.kill().unwrap();
    owner.wait().unwrap();
    assert_eq!(pids.len(), 2, "the server must have started its own child before the owner is killed");
    let deadline = Instant::now() + Duration::from_secs(5);
    while pids.iter().any(|&pid| alive(pid)) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(pids.iter().all(|&pid| !alive(pid)), "server tree survived the owner: {pids:?}");
}

fn log(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("vrct-local-server-{}", std::process::id())).join(format!("{name}.log"))
}

fn start(child: &str, name: &str, timeout: Duration) -> anyhow::Result<LocalServer> {
    LocalServer::start(&fake_server(), &fake_args(child, &["{port}"]), "/health", timeout, &log(name))
}

fn alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return false;
        }
        let mut code = 0;
        let ok = GetExitCodeProcess(handle, &mut code) != 0;
        CloseHandle(handle);
        ok && code == 259 // STILL_ACTIVE
    }
}

fn get(url: &str) -> u16 {
    reqwest::blocking::Client::builder().no_proxy().build().unwrap().get(url).send().unwrap().status().as_u16()
}

#[test]
fn a_server_that_gets_ready_answers_at_its_base_url() {
    let mut server = start("child_ready", "ready", Duration::from_secs(20)).unwrap();
    assert_eq!(server.base_url(), format!("http://127.0.0.1:{}/v1", server.port()));
    assert_eq!(get(&format!("{}/models", server.base_url())), 200);
    assert!(server.is_running());
    let pid = server.pid();
    server.stop();
    assert!(!alive(pid), "stop() ends the process");
}

#[test]
fn a_server_that_ends_before_it_is_ready_is_an_error_with_its_status() {
    let e = start("child_exit", "exit", Duration::from_secs(20)).err().expect("no server").to_string();
    assert!(e.contains("ended before it was ready") && e.contains('3'), "{e}");
}

#[test]
fn a_server_that_is_never_ready_times_out_and_is_killed() {
    // no server comes back on an error: the child tells its pid in a file
    let pid_file = log("never.pid");
    let _ = std::fs::remove_file(&pid_file);
    let args = fake_args("child_never", &["{port}", &pid_file.to_string_lossy()]);
    let e = LocalServer::start(&fake_server(), &args, "/health", Duration::from_secs(2), &log("never")).err().expect("no server");
    assert!(e.to_string().contains("not ready within"), "{e}");
    let pid: u32 = std::fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
    assert!(!alive(pid), "the child is killed");
}

#[test]
fn dropping_the_server_kills_the_process() {
    let server = start("child_ready", "drop", Duration::from_secs(20)).unwrap();
    let pid = server.pid();
    assert!(alive(pid));
    drop(server);
    assert!(!alive(pid));
}

#[test]
fn a_missing_exe_is_an_error() {
    assert!(LocalServer::start(Path::new(r"C:\no\such\speech.exe"), &[], "/health", Duration::from_secs(1), &log("missing")).is_err());
}

/// The real speech.exe with a real model: the speech WAV comes out as text through the
/// OpenAI-compatible client
#[test]
#[ignore = "needs VRCT_SPEECH_EXE and VRCT_SPEECH_MODEL"]
fn speech_cpp_transcribes_a_wav() {
    let (Some(exe), Some(model)) = (std::env::var_os("VRCT_SPEECH_EXE"), std::env::var_os("VRCT_SPEECH_MODEL")) else {
        panic!("set VRCT_SPEECH_EXE and VRCT_SPEECH_MODEL");
    };
    let wav = std::env::var_os("VRCT_SPEECH_WAV").map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../testdata/whisper/audio/ja00.wav"));
    let wav = std::fs::read(&wav).unwrap_or_else(|e| panic!("{}: {e}", wav.display()));
    let mut server = start_speech_server(Path::new(&exe), Path::new(&model), "auto", &log("speech")).unwrap();
    assert!(server.is_running());
    let api = |model: &str| vrct_backend::asr::WhisperApi {
        http: vrct_backend::net::Http::new().unwrap(),
        api_key: String::new(),
        base_url: server.base_url(),
        model: model.into(),
        engine_name: "Custom_Whisper".into(),
        minimal_request: true,
        takes_language: false,
    };
    let languages = vrct_backend::asr::Languages::new(json!({}));
    // the request carries the name the server knows the model by (the catalog's speech_name), and the server refuses another
    let name = vrct_backend::weights::speech_model("haas-ja-v1.0").unwrap().speech_name.clone().unwrap();
    assert!(api("not-the-model").transcribe(&languages, &wav, "Japanese", "Japan", -1.0, 0.6, false).is_err());
    let (text, _, _) = api(&name).transcribe(&languages, &wav, "Japanese", "Japan", -1.0, 0.6, false).expect("transcribe");
    println!("speech.cpp: {text}");
    assert!(!text.trim().is_empty());
}

#[test]
#[ignore = "needs VRCT_SPEECH_EXE and VRCT_SPEECH_KANARIA_MODEL"]
fn kanaria_accepts_ten_ms_of_silence() {
    let exe = std::env::var_os("VRCT_SPEECH_EXE").expect("set VRCT_SPEECH_EXE");
    let model = std::env::var_os("VRCT_SPEECH_KANARIA_MODEL").expect("set VRCT_SPEECH_KANARIA_MODEL");
    let server = start_speech_server(Path::new(&exe), Path::new(&model), "cpu", &log("kanaria")).unwrap();
    let kanaria = vrct_backend::weights::speech_model("kanaria-v1.0").unwrap();
    let api = vrct_backend::asr::WhisperApi {
        http: vrct_backend::net::Http::new().unwrap(),
        api_key: String::new(),
        base_url: server.base_url(),
        model: kanaria.speech_name.clone().unwrap(),
        engine_name: "speech.cpp:kanaria-v1.0".into(),
        minimal_request: true,
        takes_language: kanaria.takes_language,
    };
    let wav = vrct_audio::audioop::wav(&[0; 160 * 2], 16000, 2);
    let languages = vrct_backend::asr::Languages::new(json!({}));
    let (text, _, _) = api.transcribe(&languages, &wav, "Japanese", "Japan", -1.0, 0.6, false).expect("transcribe silence");
    assert_eq!(text, "");
}

/// The real speech.exe with Qwen3-ASR 1.7B: an English WAV comes out as text with the language hint the
/// catalog's takes_language sends (the Whisper column's "en"). VRCT_SPEECH_EXE, VRCT_SPEECH_QWEN_MODEL
/// (the GGUF) and VRCT_SPEECH_QWEN_WAV (a 16 kHz mono 16-bit English WAV, e.g. a FLEURS one):
///   cargo test --release -p vrct-backend --test local_server qwen3_asr -- --ignored --nocapture
#[test]
#[ignore = "needs VRCT_SPEECH_EXE, VRCT_SPEECH_QWEN_MODEL and VRCT_SPEECH_QWEN_WAV"]
fn qwen3_asr_transcribes_an_english_wav_with_the_language_hint() {
    let (Some(exe), Some(model), Some(wav)) = (std::env::var_os("VRCT_SPEECH_EXE"), std::env::var_os("VRCT_SPEECH_QWEN_MODEL"),
                                               std::env::var_os("VRCT_SPEECH_QWEN_WAV")) else {
        panic!("set VRCT_SPEECH_EXE, VRCT_SPEECH_QWEN_MODEL and VRCT_SPEECH_QWEN_WAV");
    };
    let wav = std::fs::read(&wav).unwrap_or_else(|e| panic!("{}: {e:?}", PathBuf::from(&wav).display()));
    let mut server = start_speech_server(Path::new(&exe), Path::new(&model), "auto", &log("qwen")).unwrap();
    assert!(server.is_running());
    let qwen = vrct_backend::weights::speech_model("qwen3-asr-1.7b").unwrap();
    let api = vrct_backend::asr::WhisperApi {
        http: vrct_backend::net::Http::new().unwrap(),
        api_key: String::new(),
        base_url: server.base_url(),
        model: qwen.speech_name.clone().unwrap(),
        engine_name: "speech.cpp:qwen3-asr-1.7b".into(),
        minimal_request: true,
        takes_language: qwen.takes_language,
    };
    let languages = vrct_backend::asr::Languages::new(serde_json::from_str(include_str!("../../data/transcription_languages.json")).unwrap());
    let (text, _, definitive) = api.transcribe(&languages, &wav, "English", "United States", -1.0, 0.6, false).expect("transcribe");
    println!("qwen3-asr: {text}");
    assert!(!text.trim().is_empty() && definitive);
}
