//! Design §6.1: VRCT's own clients (asr::WhisperApi, asr::check_whisper_api_key,
//! translate::llm::LlmClient) against the server, with fake speech.cpp / llama.cpp children.
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vrct_backend::asr::{self, Languages, WhisperApi};
use vrct_backend::net::Http;
use vrct_backend::translate::llm::{Engine as Llm, HistoryItem, LlmClient};
use vrct_backend::translate::Translator;
use vrct_backend::weights;
use vrct_server::engine::{Child, Engine, Starter};
use vrct_server::http::{serve, AppState};
use vrct_server::Log;

const KEY: &str = "test-key-0123456789";
const SETTINGS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../data/translation_settings");

fn languages() -> Languages {
    Languages::new(serde_json::from_str(include_str!("../../data/transcription_languages.json")).unwrap())
}

/// (path, body) of each request a fake child got
type Seen = Arc<Mutex<Vec<(String, String)>>>;

/// A fake child at "http://127.0.0.1:<port>/v1" answering every request with `answer`
fn fake_child(answer: &'static str) -> (String, Seen) {
    slow_child(answer, Duration::ZERO)
}

/// A fake child that answers `delay` after each request
fn slow_child(answer: &'static str, delay: Duration) -> (String, Seen) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1", server.server_addr().to_ip().unwrap());
    let seen = Arc::new(Mutex::new(vec![]));
    let kept = seen.clone();
    std::thread::spawn(move || {
        for mut request in server.incoming_requests() {
            let mut body = vec![];
            let _ = std::io::Read::read_to_end(request.as_reader(), &mut body);
            kept.lock().unwrap().push((request.url().to_string(), String::from_utf8_lossy(&body).into_owned()));
            std::thread::sleep(delay);
            let _ = request.respond(tiny_http::Response::from_string(answer)
                .with_header("content-type: application/json".parse::<tiny_http::Header>().unwrap()));
        }
    });
    (base, seen)
}

/// A URL nothing listens on
fn dead_url() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    format!("http://{}/v1", listener.local_addr().unwrap())
}

fn starter(urls: Vec<String>, calls: Arc<AtomicUsize>, delay: Duration) -> Starter {
    Arc::new(move |_| {
        std::thread::sleep(delay);
        let n = calls.fetch_add(1, Ordering::SeqCst);
        Child::remote(urls[n.min(urls.len() - 1)].clone())
    })
}

/// The ids of the models the fake server has downloaded
type Have = Arc<Mutex<Vec<String>>>;

struct Server {
    base: String,
    asr: Arc<Engine>,
}

fn not_started() -> Starter {
    Arc::new(|_| anyhow::bail!("not started"))
}

/// A server with the model of `asr` / `mt` downloaded, started by its starter
fn start_server(asr: Option<(&str, Starter)>, mt: Option<(&str, Starter)>, loading_wait: Duration) -> Server {
    let have: Have = Arc::new(Mutex::new(asr.iter().chain(&mt).map(|(id, _)| id.to_string()).collect()));
    let (asr, mt) = (asr.map_or_else(not_started, |(_, s)| s), mt.map_or_else(not_started, |(_, s)| s));
    start_server_with(asr, mt, have, loading_wait)
}

fn start_server_with(asr: Starter, mt: Starter, have: Have, loading_wait: Duration) -> Server {
    let log = Arc::new(Log::stderr_only());
    let (asr, mt) = (Engine::new(asr, log.clone()), Engine::new(mt, log.clone()));
    let translator = Translator::new(Http::local().unwrap(), std::path::Path::new(SETTINGS)).unwrap();
    let listed = have.clone();
    let downloaded: vrct_server::http::Downloaded = Arc::new(move |m| listed.lock().unwrap().contains(&m.id));
    let mut state = AppState::new(KEY.into(), asr.clone(), "Japanese".into(), mt, downloaded, translator, languages(), log);
    state.loading_wait = loading_wait;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    std::thread::spawn(move || {
        tokio::runtime::Runtime::new().unwrap().block_on(async move {
            serve(tokio::net::TcpListener::from_std(listener).unwrap(), Arc::new(state), std::future::pending()).await.unwrap();
        })
    });
    Server { base, asr }
}

/// A 400 Hz square wave (RMS 3000): sound the server sends on to speech.cpp
fn wav(seconds: f64) -> Vec<u8> {
    let pcm: Vec<u8> = (0..(seconds * 16000.0) as usize).flat_map(|i| (if i % 40 < 20 { 3000i16 } else { -3000 }).to_le_bytes()).collect();
    vrct_audio::audioop::wav(&pcm, 16000, 2)
}

fn silence(seconds: f64) -> Vec<u8> {
    vrct_audio::audioop::wav(&vec![0u8; (seconds * 32000.0) as usize], 16000, 2)
}

fn custom(base: &str, key: &str) -> WhisperApi {
    // as app/audio.rs builds the "Custom_Whisper" engine
    WhisperApi { http: Http::new().unwrap(), api_key: key.into(), base_url: format!("{base}/asr/v1"), model: "qwen3-asr-0.6b".into(),
                 engine_name: "Custom_Whisper".into(), minimal_request: false, takes_language: false }
}

fn field(body: &str, name: &str) -> Option<String> {
    let rest = body.split(&format!("name=\"{name}\"")).nth(1)?;
    rest.trim_start_matches(['\r', '\n']).lines().next().map(String::from)
}

const SPEECH_ANSWER: &str = r#"{"text": "こんにちは", "segments": [{"start": 0.0, "end": 1.0, "text": "こんにちは"}]}"#;
const LLAMA_ANSWER: &str = r#"{"choices": [{"message": {"role": "assistant", "content": " Hello \n"}}]}"#;

#[test]
fn vrct_custom_transcription_accepts_the_server() {
    let (child, seen) = fake_child(SPEECH_ANSWER);
    let server = start_server(Some(("qwen3-asr-0.6b", starter(vec![child], Default::default(), Duration::ZERO))), None, Duration::from_secs(5));
    let http = Http::new().unwrap();
    let base = format!("{}/asr/v1", server.base);
    // the settings: the key is checked with the model list, which has the one model
    assert!(asr::check_whisper_api_key(&http, KEY, &base));
    assert!(!asr::check_whisper_api_key(&http, "wrong", &base));
    assert_eq!(asr::whisper_api_models(&http, KEY, &base, None).unwrap(), ["qwen3-asr-0.6b"]);

    // one candidate language: VRCT forces it ("ja")
    let languages = languages();
    let api = custom(&server.base, KEY);
    let (text, confidence, definitive) = api.transcribe(&languages, &wav(1.0), "Japanese", "Japan", -0.8, 0.6, true).unwrap();
    assert_eq!((text.as_str(), definitive), ("こんにちは", true));
    // no scores from the child: VRCT takes the segment as it is (confidence exp(0))
    assert_eq!(confidence, 1.0);
    // several candidates: no language sent, the server's fixed one (Japanese) answers "ja", which VRCT takes as definitive
    let (_, _, definitive) = api.transcribe(&languages, &wav(1.0), "Japanese", "Japan", -0.8, 0.6, false).unwrap();
    assert!(definitive);
    let (_, _, definitive) = api.transcribe(&languages, &wav(1.0), "English", "United States", -0.8, 0.6, false).unwrap();
    assert!(!definitive, "the server recognized Japanese, not English");

    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 3);
    for (path, body) in seen.iter() {
        assert_eq!(path, "/v1/audio/transcriptions");
        // as VRCT asks its own speech.cpp: the GGUF's name, the Whisper code, no temperature
        assert_eq!(field(body, "model").as_deref(), Some("Qwen3-ASR-0.6B"));
        assert_eq!(field(body, "language").as_deref(), Some("ja"));
        assert_eq!(field(body, "response_format").as_deref(), Some("verbose_json"));
        assert!(!body.contains("temperature"), "{body}");
    }
}

#[test]
fn silence_is_not_recognized_and_fillers_alone_come_back_empty() {
    let (child, seen) = fake_child(SPEECH_ANSWER);
    let server = start_server(Some(("qwen3-asr-0.6b", starter(vec![child], Default::default(), Duration::ZERO))), None, Duration::from_secs(5));
    let api = custom(&server.base, KEY);
    let (text, _, _) = api.transcribe(&languages(), &silence(1.0), "Japanese", "Japan", -0.8, 0.6, true).unwrap();
    assert_eq!(text, "");
    assert!(seen.lock().unwrap().is_empty(), "silence must not reach speech.cpp");

    let (child, seen) = fake_child(r#"{"text":"ええ。","segments":[{"id":0,"text":"ええ。","start":0.0,"end":1.0}]}"#);
    let server = start_server(Some(("qwen3-asr-0.6b", starter(vec![child], Default::default(), Duration::ZERO))), None, Duration::from_secs(5));
    let (text, _, _) = custom(&server.base, KEY).transcribe(&languages(), &wav(1.0), "Japanese", "Japan", -0.8, 0.6, true).unwrap();
    assert_eq!(text, "");
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[test]
fn a_language_the_model_does_not_know_is_400_and_a_one_language_model_gets_none() {
    let (child, seen) = fake_child(SPEECH_ANSWER);
    let server = start_server(Some(("haas-ja-v1.0", starter(vec![child], Default::default(), Duration::ZERO))), None, Duration::from_secs(5));
    let languages = languages();
    let mut api = custom(&server.base, KEY);
    api.model = "haas-ja-v1.0".into();
    assert_eq!(api.transcribe(&languages, &wav(1.0), "English", "United States", -0.8, 0.6, true), Err(asr::SERVER_ERROR));
    let (text, _, definitive) = api.transcribe(&languages, &wav(1.0), "Japanese", "Japan", -0.8, 0.6, true).unwrap();
    assert_eq!((text.as_str(), definitive), ("こんにちは", true));
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    // Haas-ja refuses a language field
    assert_eq!(field(&seen[0].1, "language"), None);
}

#[test]
fn the_answer_has_the_language_code_and_only_the_scores_the_child_gave() {
    let (child, _) = fake_child(r#"{"text": "a b", "segments": [{"start": 0, "end": 1, "text": "a", "avg_logprob": -0.2}, {"text": " b", "no_speech_prob": 0.9}]}"#);
    let server = start_server(Some(("qwen3-asr-0.6b", starter(vec![child], Default::default(), Duration::ZERO))), None, Duration::from_secs(5));
    let form = reqwest::blocking::multipart::Form::new().text("model", "qwen3-asr-0.6b").text("language", "en").text("response_format", "verbose_json")
        .part("file", reqwest::blocking::multipart::Part::bytes(wav(1.5)).file_name("audio.wav"));
    let answer: Value = reqwest::blocking::Client::new().post(format!("{}/asr/v1/audio/transcriptions", server.base))
        .bearer_auth(KEY).multipart(form).send().unwrap().json().unwrap();
    assert_eq!(answer, json!({"text": "a b", "language": "en", "duration": 1.5, "segments": [
        {"id": 0, "start": 0, "end": 1, "text": "a", "avg_logprob": -0.2}, {"id": 1, "text": " b", "no_speech_prob": 0.9}]}));
    // VRCT drops the segment over its no_speech_prob threshold
    let (text, _, _) = custom(&server.base, KEY).transcribe(&languages(), &wav(1.0), "English", "United States", -0.8, 0.6, true).unwrap();
    assert_eq!(text, "a");
}

#[test]
fn vrct_openai_compatible_translation_accepts_the_server() {
    let (child, seen) = fake_child(LLAMA_ANSWER);
    let server = start_server(None, Some(("hy-mt3-1.8b", starter(vec![child], Default::default(), Duration::ZERO))), Duration::from_secs(5));
    let settings = std::path::Path::new(SETTINGS);
    let base = format!("{}/mt/v1", server.base);
    let mut client = LlmClient::new(Llm::OpenAiCompatible, Http::new().unwrap(), settings, Some(&base)).unwrap();
    assert!(!client.set_auth_key("wrong").unwrap());
    assert!(client.set_auth_key(KEY).unwrap());
    assert_eq!(client.get_model_list().unwrap(), ["hy-mt3-1.8b"]);
    assert!(client.set_model("hy-mt3-1.8b").unwrap());
    // the history and the extra instructions VRCT adds are not passed to the translation model
    client.set_context_history(vec![HistoryItem { source: "mic".into(), text: "secret context".into(), timestamp: None }]);
    assert_eq!(client.translate("こんにちは", "Japanese", "English", "Be polite.").unwrap(), "Hello");
    // the same language: the text itself, the child not asked
    assert_eq!(client.translate("こんにちは", "Japanese", "Japanese", "").unwrap(), "こんにちは");
    // Chinese: Hy's Chinese prompt with the model's name of the language
    client.translate("Hello", "English", "Chinese Simplified", "").unwrap();
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0].0, "/v1/chat/completions");
    let body: Value = serde_json::from_str(&seen[0].1).unwrap();
    assert_eq!(body["messages"], json!([{"role": "user", "content":
        "Translate the following text into English. Note that you should only output the translated result without any additional explanation:\n\nこんにちは"}]));
    assert!(!seen[0].1.contains("secret context") && !seen[0].1.contains("polite"));
    let body: Value = serde_json::from_str(&seen[1].1).unwrap();
    assert!(body["messages"][0]["content"].as_str().unwrap().starts_with("将以下文本翻译为"), "{body}");
}

#[test]
fn malformed_chat_json_returns_400_and_the_next_request_succeeds() {
    // nested like the RUSTSEC-2026-0650 example: serde_json 1.0.152 overflows the stack here
    let mut nested = "1".to_string();
    for _ in 0..150 {
        let text = format!("{}{nested}{}", "[".repeat(120), "]".repeat(120)).replace('\\', "\\u005c").replace('"', "\\u0022");
        nested = format!(r#"{{"$serde_json::private::RawValue":"{text}"}}"#);
    }
    let (child, _) = fake_child(LLAMA_ANSWER);
    let server = start_server(None, Some(("hy-mt3-1.8b", starter(vec![child], Default::default(), Duration::ZERO))), Duration::from_secs(5));
    let client = reqwest::blocking::Client::new();
    let url = format!("{}/mt/v1/chat/completions", server.base);
    let invalid = client.post(&url).bearer_auth(KEY).header("content-type", "application/json")
        .body(nested).send().unwrap();
    assert_eq!(invalid.status(), 400);
    assert_eq!(invalid.json::<Value>().unwrap()["error"]["code"], "invalid_json");
    let response = client.post(&url).bearer_auth(KEY).json(&chat("hy-mt3-1.8b")).send().unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.json::<Value>().unwrap()["choices"][0]["message"]["content"], "Hello");
}

#[test]
fn a_language_pair_the_model_does_not_know_is_400() {
    let (child, _) = fake_child(LLAMA_ANSWER);
    let server = start_server(None, Some(("hy-mt3-1.8b", starter(vec![child], Default::default(), Duration::ZERO))), Duration::from_secs(5));
    let request = json!({"model": "hy-mt3-1.8b", "stream": false, "messages": [
        {"role": "system", "content": "Translate the user provided text from Japanese to Klingon."}, {"role": "user", "content": "x"}]});
    let response = reqwest::blocking::Client::new().post(format!("{}/mt/v1/chat/completions", server.base)).bearer_auth(KEY)
        .json(&request).send().unwrap();
    assert_eq!(response.status(), 400);
    assert_eq!(response.json::<Value>().unwrap()["error"]["code"], "unsupported_language");
    let request = json!({"model": "hy-mt3-1.8b", "messages": [{"role": "system", "content": "You translate."}, {"role": "user", "content": "x"}]});
    let response = reqwest::blocking::Client::new().post(format!("{}/mt/v1/chat/completions", server.base)).bearer_auth(KEY)
        .json(&request).send().unwrap();
    assert_eq!(response.status(), 400);
    assert_eq!(response.json::<Value>().unwrap()["error"]["code"], "unsupported_prompt");
}

#[test]
fn while_the_model_loads_vrct_skips_the_utterance_without_retrying() {
    let (child, _) = fake_child(SPEECH_ANSWER);
    let server = start_server(Some(("qwen3-asr-0.6b", starter(vec![child], Default::default(), Duration::from_secs(3)))), None,
                              Duration::from_millis(200));
    // the model is listed while it loads, so VRCT's settings can be done first
    assert_eq!(asr::whisper_api_models(&Http::new().unwrap(), KEY, &format!("{}/asr/v1", server.base), None).unwrap(), ["qwen3-asr-0.6b"]);
    let started = Instant::now();
    let failure = custom(&server.base, KEY).transcribe(&languages(), &wav(1.0), "Japanese", "Japan", -0.8, 0.6, true);
    // a transient failure (the utterance is skipped), at once: x-should-retry: false stopped the SDK's retries
    assert_eq!(failure, Err(asr::SERVER_UNAVAILABLE));
    assert!(started.elapsed() < Duration::from_millis(1500), "{:?}", started.elapsed());
    let response = reqwest::blocking::Client::new().get(format!("{}/asr/v1/models", server.base)).bearer_auth(KEY).send().unwrap();
    assert_eq!(response.status(), 200);
}

#[test]
fn a_lost_child_is_restarted_once() {
    let calls = Arc::new(AtomicUsize::new(0));
    let (child, _) = fake_child(LLAMA_ANSWER);
    let server = start_server(None, Some(("hy-mt3-1.8b", starter(vec![dead_url(), child], calls.clone(), Duration::ZERO))), Duration::from_secs(5));
    let mut client = LlmClient::new(Llm::OpenAiCompatible, Http::new().unwrap(), std::path::Path::new(SETTINGS),
                                    Some(&format!("{}/mt/v1", server.base))).unwrap();
    assert!(client.set_auth_key(KEY).unwrap());
    assert!(client.set_model("hy-mt3-1.8b").unwrap());
    // the first child is gone: 500, and a new child is started, which the SDK's retry of the 500 reaches
    assert_eq!(client.translate("こんにちは", "Japanese", "English", "").unwrap(), "Hello");
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    // lost twice in a row: failed for good
    let calls = Arc::new(AtomicUsize::new(0));
    let server = start_server(None, Some(("hy-mt3-1.8b", starter(vec![dead_url()], calls.clone(), Duration::ZERO))), Duration::from_secs(5));
    let post = || reqwest::blocking::Client::new().post(format!("{}/mt/v1/chat/completions", server.base)).bearer_auth(KEY)
        .json(&json!({"model": "hy-mt3-1.8b", "messages": [{"role": "system", "content": "Translate the user provided text from Japanese to English."},
                                   {"role": "user", "content": "x"}]})).send().unwrap();
    let codes: Vec<Value> = (0..3).map(|_| post().json::<Value>().unwrap()["error"]["code"].clone()).collect();
    assert_eq!(codes, ["inference_failed", "inference_failed", "engine_failed"]);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[test]
fn wrong_keys_in_a_row_get_429_and_nothing_downloaded_lists_nothing() {
    let server = start_server(None, None, Duration::from_secs(5));
    let client = reqwest::blocking::Client::new();
    let models = |key: &str| client.get(format!("{}/mt/v1/models", server.base)).bearer_auth(key).send().unwrap();
    assert_eq!(models(KEY).json::<Value>().unwrap(), json!({"object": "list", "data": []}));
    assert_eq!(client.get(format!("{}/asr/v1/models", server.base)).send().unwrap().status(), 401);
    for _ in 0..9 {
        assert_eq!(models("wrong").status(), 401);
    }
    assert_eq!(models("wrong").status(), 429);
    // locked out for a minute, the right key too
    assert_eq!(models(KEY).status(), 429);
    let response = client.post(format!("{}/mt/v1/chat/completions", server.base)).bearer_auth(KEY).json(&json!({})).send().unwrap();
    assert_eq!(response.status(), 429);
}

/// VRCT's clients against a running server with real models: VRCT_SERVER_E2E="http://127.0.0.1:<port>|<key>"
/// (the defaults: qwen3-asr-0.6b fixed to Japanese, hy-mt3-1.8b). Prints what came back.
#[test]
#[ignore = "needs a running vrct-server with real models"]
fn e2e_real_models() {
    let target = std::env::var("VRCT_SERVER_E2E").expect("VRCT_SERVER_E2E");
    let (base, key) = target.split_once('|').unwrap();
    let audio = |name: &str| std::fs::read(format!("{}/../testdata/whisper/audio/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let languages = languages();
    let api = custom(base, key);
    for (file, language, country, force) in [("ja00.wav", "Japanese", "Japan", true), ("en00.wav", "English", "United States", true),
                                             ("ja01.wav", "Japanese", "Japan", false), ("silence.wav", "Japanese", "Japan", true)] {
        let started = Instant::now();
        let result = api.transcribe(&languages, &audio(file), language, country, -0.8, 0.6, force);
        println!("asr {file} force={force}: {result:?} in {:?}", started.elapsed());
        assert!(result.is_ok(), "{file}");
    }
    let form = reqwest::blocking::multipart::Form::new().text("model", "qwen3-asr-0.6b").text("language", "ja").text("response_format", "verbose_json")
        .part("file", reqwest::blocking::multipart::Part::bytes(audio("ja00.wav")).file_name("audio.wav"));
    let raw: Value = reqwest::blocking::Client::new().post(format!("{base}/asr/v1/audio/transcriptions"))
        .bearer_auth(key).multipart(form).send().unwrap().json().unwrap();
    println!("asr raw answer: {raw}");

    let mut client = LlmClient::new(Llm::OpenAiCompatible, Http::new().unwrap(), std::path::Path::new(SETTINGS), Some(&format!("{base}/mt/v1"))).unwrap();
    assert!(client.set_auth_key(key).unwrap());
    assert!(client.set_model("hy-mt3-1.8b").unwrap());
    for (text, source, target) in [("こんにちは。今日はいい天気ですね。", "Japanese", "English"), ("Thank you for coming.", "English", "Japanese"),
                                   ("Good morning.", "English", "Chinese Simplified")] {
        let started = Instant::now();
        let result = client.translate(text, source, target, "");
        println!("mt {source}->{target}: {result:?} in {:?}", started.elapsed());
        assert!(result.is_ok());
    }
}

#[test]
fn the_controller_starts_without_downloading_and_tells_the_state() {
    use vrct_server::control::{ConfigChange, Controller};
    use vrct_server::download::DownloadState;
    let dir = std::env::temp_dir().join(format!("vrct-server-controller-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = vrct_server::Paths { resources: concat!(env!("CARGO_MANIFEST_DIR"), "/../data").into(), data: dir.clone() };
    let controller = Controller::new(dir.join("config.json"), paths).unwrap();
    controller.change_config(ConfigChange { port: Some(0), ..Default::default() }).unwrap();
    // the model used last was deleted meanwhile: nothing is loaded, and no error
    let mut config = controller.config();
    config.last_asr_model = Some("kanaria-v1.0".into());
    controller.set_config_for_run(config);
    controller.start().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let status = controller.status();
    assert!(status.running);
    assert_eq!((status.asr.state, status.mt.state), ("idle", "idle"));
    assert!(status.models.iter().all(|m| m.download == DownloadState::NotDownloaded));
    // nothing was fetched
    assert!(!dir.join("weights").exists());
    let base = format!("http://{}", status.listen.unwrap());
    let key = controller.config().api_key;
    let failure = custom(&base, &key).transcribe(&languages(), &wav(1.0), "Japanese", "Japan", -0.8, 0.6, true);
    assert_eq!(failure, Err(asr::SERVER_ERROR), "not downloaded: VRCT stops, it does not skip and send again");
    assert_eq!(asr::whisper_api_models(&Http::new().unwrap(), &key, &format!("{base}/asr/v1"), None).unwrap(), Vec::<String>::new());

    // deleting: the model's folder (named from the catalog) goes, whatever is in it
    let folder = weights::model("kanaria-v1.0").unwrap().dir(&dir);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("part.gguf.part"), b"x").unwrap();
    controller.delete("kanaria-v1.0").unwrap();
    assert!(!folder.exists());
    assert!(controller.delete("not-a-model").is_err());
    controller.stop();
    assert!(!controller.status().running);
    assert!(reqwest::blocking::Client::new().get(format!("{base}/asr/v1/models")).send().is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn model_folder_changes_on_restart_and_leaves_the_data_folder_in_place() {
    use vrct_server::{control::{ConfigChange, Controller}, download::DownloadState, Paths};
    let dir = std::env::temp_dir().join(format!("vrct-server-model-folder-{}", std::process::id()));
    let data = dir.join("data");
    let external = dir.join("external");
    let config_path = data.join("config.json");
    let paths = Paths { resources: concat!(env!("CARGO_MANIFEST_DIR"), "/../data").into(), data: data.clone() };
    let controller = Controller::new(config_path.clone(), paths.clone()).unwrap();
    assert_eq!(controller.status().models_folder, data.join("weights"));
    assert!(controller.set_model_root(Some(config_path.clone())).is_err());
    assert_eq!(controller.config().model_root, None);

    controller.set_model_root(Some(external.clone())).unwrap();
    assert!(std::fs::read_dir(external.join("weights")).unwrap().next().is_none());
    controller.change_config(ConfigChange { port: Some(0), device: Some("cpu".into()), ..Default::default() }).unwrap();
    let model = weights::model("kanaria-v1.0").unwrap();
    let folder = model.dir(&external);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("path-test"), b"fixture").unwrap();
    weights::write_verified(&folder);
    assert_eq!(controller.download_state(&model.id), Some(DownloadState::NotDownloaded));
    assert_eq!(controller.status().next_models_folder, Some(external.join("weights")));
    drop(controller);

    let controller = Controller::new(config_path.clone(), paths.clone()).unwrap();
    controller.start().unwrap();
    let status = controller.status();
    assert_eq!(status.models_folder, external.join("weights"));
    assert_eq!(status.next_models_folder, None);
    assert_eq!(controller.download_state(&model.id), Some(DownloadState::Downloaded));
    let list: Value = reqwest::blocking::Client::new()
        .get(format!("http://{}/asr/v1/models", status.listen.unwrap()))
        .bearer_auth(controller.config().api_key).send().unwrap().json().unwrap();
    assert_eq!(list["data"][0]["id"], model.id);
    controller.delete(&model.id).unwrap();
    assert!(!folder.exists());
    assert!(config_path.is_file());
    assert!(paths.log().is_file());
    assert!(!external.join("logs").exists());
    controller.set_model_root(None).unwrap();
    assert_eq!(controller.status().next_models_folder, Some(data.join("weights")));
    controller.stop();
    drop(controller);

    let controller = Controller::new(config_path, paths).unwrap();
    assert_eq!(controller.status().models_folder, data.join("weights"));
    drop(controller);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(windows)]
#[test]
fn an_existing_model_folder_without_write_permission_is_not_saved() {
    use vrct_server::{control::Controller, Config, Paths};

    let dir = std::env::temp_dir().join(format!("vrct-server-model-folder-readonly-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let candidate = dir.join("candidate");
    let weights = candidate.join("weights");
    std::fs::create_dir_all(&weights).unwrap();
    let data = dir.join("data");
    let config_path = data.join("config.json");
    let paths = Paths { resources: concat!(env!("CARGO_MANIFEST_DIR"), "/../data").into(), data };
    let controller = Controller::new(config_path.clone(), paths).unwrap();

    // Deny file creation only on this fresh directory. Leave it accessible for metadata and listing.
    let permissions = |args: &[&str]| {
        std::process::Command::new("icacls").arg(&weights).args(args).output().unwrap().status
    };
    assert!(permissions(&["/deny", "*S-1-1-0:(WD)"]).success());
    let result = controller.set_model_root(Some(candidate));
    assert!(permissions(&["/remove:d", "*S-1-1-0"]).success());
    let error = result.unwrap_err();
    assert!(error.to_string().contains(weights.to_string_lossy().as_ref()));
    let cause = error.root_cause().downcast_ref::<std::io::Error>().unwrap();
    assert_eq!(cause.kind(), std::io::ErrorKind::PermissionDenied);
    assert_eq!(controller.config().model_root, None);
    assert_eq!(Config::load_or_create(&config_path).unwrap().model_root, None);
    drop(controller);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(windows)]
#[test]
fn deleting_a_model_rejects_reparse_points_in_its_path_and_clears_the_job() {
    use vrct_server::{control::Controller, download::DownloadState, Paths};

    let dir = std::env::temp_dir().join(format!("vrct-server-delete-links-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let root = dir.join("server");
    let outside = dir.join("separate-test-folder");
    std::fs::create_dir_all(&outside).unwrap();
    let model = weights::model("kanaria-v1.0").unwrap();
    let folder = model.dir(&root);
    let paths = Paths { resources: concat!(env!("CARGO_MANIFEST_DIR"), "/../data").into(), data: root.clone() };
    let controller = Controller::new(root.join("config.json"), paths).unwrap();

    for link in [root.join("weights"), folder.parent().unwrap().into(), folder.clone()] {
        let fixture = outside.join(folder.strip_prefix(&link).unwrap()).join("keep");
        std::fs::create_dir_all(fixture.parent().unwrap()).unwrap();
        std::fs::write(&fixture, b"fixture").unwrap();
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        let output = std::process::Command::new("cmd").args(["/C", "mklink", "/J"])
            .arg(&link).arg(&outside).output().unwrap();
        assert!(output.status.success(), "mklink: {}", String::from_utf8_lossy(&output.stderr));

        let result = controller.delete(&model.id);
        let link_exists = std::fs::symlink_metadata(&link).is_ok();
        if link_exists {
            std::fs::remove_dir(&link).unwrap();
        }
        assert!(format!("{:#}", result.unwrap_err()).contains("link or reparse point"));
        assert!(link_exists && fixture.is_file());
        assert_ne!(controller.download_state(&model.id), Some(DownloadState::Deleting));
    }

    // The same controller can still remove a regular directory after the rejected attempts.
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("test.txt"), b"fixture").unwrap();
    controller.delete(&model.id).unwrap();
    assert!(!folder.exists());
    drop(controller);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The asr starter of `models`: each start is counted by its model, each model has its child
fn per_model(children: Vec<(&'static str, String)>, started: Arc<Mutex<Vec<String>>>) -> Starter {
    Arc::new(move |m| {
        started.lock().unwrap().push(m.id.clone());
        Child::remote(children.iter().find(|(id, _)| *id == m.id).unwrap().1.clone())
    })
}

fn post_raw(base: &str, path: &str, body: Value) -> reqwest::blocking::Response {
    reqwest::blocking::Client::new().post(format!("{base}{path}")).bearer_auth(KEY).json(&body).send().unwrap()
}

fn chat(model: &str) -> Value {
    json!({"model": model, "stream": false, "messages": [
        {"role": "system", "content": "Translate the user provided text from Japanese to English."}, {"role": "user", "content": "こんにちは"}]})
}

#[test]
fn the_request_names_the_model_and_another_model_swaps_it() {
    let (qwen, qwen_seen) = fake_child(SPEECH_ANSWER);
    let (haas, haas_seen) = fake_child(SPEECH_ANSWER);
    let started = Arc::new(Mutex::new(vec![]));
    let have: Have = Arc::new(Mutex::new(vec!["qwen3-asr-0.6b".into(), "haas-ja-v1.0".into()]));
    let server = start_server_with(per_model(vec![("qwen3-asr-0.6b", qwen), ("haas-ja-v1.0", haas)], started.clone()), not_started(),
                                   have, Duration::from_secs(5));
    let mut api = custom(&server.base, KEY);
    let mut ask = |model: &str| {
        api.model = model.into();
        api.transcribe(&languages(), &wav(1.0), "Japanese", "Japan", -0.8, 0.6, true).unwrap().0
    };
    assert_eq!(ask("qwen3-asr-0.6b"), "こんにちは");
    assert_eq!(server.asr.state().0, Some("qwen3-asr-0.6b"));
    assert_eq!(ask("haas-ja-v1.0"), "こんにちは");
    assert_eq!(server.asr.state().0, Some("haas-ja-v1.0"), "one model loaded at a time: swapped");
    assert_eq!(ask("haas-ja-v1.0"), "こんにちは");
    assert_eq!(*started.lock().unwrap(), ["qwen3-asr-0.6b", "haas-ja-v1.0"], "the same model is not started again");
    assert_eq!(ask("qwen3-asr-0.6b"), "こんにちは");
    assert_eq!(started.lock().unwrap().len(), 3);
    // each child got its own model's requests, with its GGUF's name
    assert_eq!(qwen_seen.lock().unwrap().len(), 2);
    let haas_seen = haas_seen.lock().unwrap();
    assert_eq!(haas_seen.len(), 2);
    assert_eq!(field(&haas_seen[0].1, "model").as_deref(), weights::model("haas-ja-v1.0").unwrap().speech_name.as_deref());
}

#[test]
fn the_lists_have_the_downloaded_models_only() {
    let have: Have = Arc::new(Mutex::new(vec!["kanaria-v1.0".into()]));
    let server = start_server_with(not_started(), not_started(), have.clone(), Duration::from_secs(5));
    let http = Http::new().unwrap();
    // VRCT's Custom settings: its list (not filtered by name)
    assert_eq!(asr::whisper_api_models(&http, KEY, &format!("{}/asr/v1", server.base), None).unwrap(), ["kanaria-v1.0"]);
    let mut client = LlmClient::new(Llm::OpenAiCompatible, Http::new().unwrap(), std::path::Path::new(SETTINGS),
                                    Some(&format!("{}/mt/v1", server.base))).unwrap();
    assert!(client.set_auth_key(KEY).unwrap());
    assert_eq!(client.get_model_list().unwrap(), Vec::<String>::new(), "no translation model downloaded");
    have.lock().unwrap().extend(["plamo-3-translate-0.8b".to_string(), "hy-mt3-1.8b".to_string()]);
    assert_eq!(client.get_model_list().unwrap(), ["hy-mt3-1.8b", "plamo-3-translate-0.8b"]);
    assert!(client.set_model("plamo-3-translate-0.8b").unwrap());
    assert!(!client.set_model("plamo-3-translate-2b").unwrap(), "not downloaded: not in the list");
    assert_eq!(asr::whisper_api_models(&http, KEY, &format!("{}/asr/v1", server.base), None).unwrap(), ["kanaria-v1.0"]);
}

#[test]
fn a_model_not_downloaded_is_400_and_vrct_stops_rather_than_retrying() {
    let (child, seen) = fake_child(LLAMA_ANSWER);
    let have: Have = Arc::new(Mutex::new(vec![]));
    let server = start_server_with(not_started(), starter(vec![child], Default::default(), Duration::ZERO), have, Duration::from_secs(5));
    let response = post_raw(&server.base, "/mt/v1/chat/completions", chat("hy-mt3-1.8b"));
    assert_eq!(response.status(), 400);
    let body: Value = response.json().unwrap();
    assert_eq!(body["error"]["code"], "model_not_downloaded");
    assert!(body["error"]["message"].as_str().unwrap().contains("hy-mt3-1.8b"), "{body}");
    // VRCT's transcription: a failure that is not transient (the session stops with the error shown)
    let mut api = custom(&server.base, KEY);
    api.model = "kanaria-v1.0".into();
    let started = Instant::now();
    assert_eq!(api.transcribe(&languages(), &wav(1.0), "Japanese", "Japan", -0.8, 0.6, true), Err(asr::SERVER_ERROR));
    assert!(started.elapsed() < Duration::from_millis(500), "not retried: {:?}", started.elapsed());
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn a_model_the_server_does_not_have_is_404_with_its_own_code() {
    let (child, _) = fake_child(SPEECH_ANSWER);
    let server = start_server(Some(("qwen3-asr-0.6b", starter(vec![child], Default::default(), Duration::ZERO))), None, Duration::from_secs(5));
    for (path, name) in [("/mt/v1/chat/completions", "gpt-4o"), ("/mt/v1/chat/completions", "qwen3-asr-0.6b")] {
        let response = post_raw(&server.base, path, chat(name));
        assert_eq!(response.status(), 404, "{name}");
        assert_eq!(response.json::<Value>().unwrap()["error"]["code"], "model_not_found");
    }
    let mut api = custom(&server.base, KEY);
    api.model = "whisper-1".into();
    assert_eq!(api.transcribe(&languages(), &wav(1.0), "Japanese", "Japan", -0.8, 0.6, true), Err(asr::SERVER_ERROR));
    // a request without a model
    let mut request = chat("");
    request.as_object_mut().unwrap().remove("model");
    let response = post_raw(&server.base, "/mt/v1/chat/completions", request);
    assert_eq!(response.json::<Value>().unwrap()["error"]["code"], "model_required");
}

#[test]
fn deleting_a_model_in_use_waits_for_its_request_then_unloads_it() {
    let (child, _) = slow_child(SPEECH_ANSWER, Duration::from_millis(800));
    let started = Arc::new(Mutex::new(vec![]));
    let have: Have = Arc::new(Mutex::new(vec!["qwen3-asr-0.6b".into()]));
    let server = start_server_with(per_model(vec![("qwen3-asr-0.6b", child)], started.clone()), not_started(), have.clone(),
                                   Duration::from_secs(5));
    let base = server.base.clone();
    let under_way = std::thread::spawn(move || custom(&base, KEY).transcribe(&languages(), &wav(1.0), "Japanese", "Japan", -0.8, 0.6, true));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(server.asr.state(), (Some("qwen3-asr-0.6b"), "ready", None));
    // as Controller::delete: marked as being deleted (no longer downloaded), then released
    have.lock().unwrap().clear();
    let t = Instant::now();
    let released = tokio::runtime::Runtime::new().unwrap().block_on(server.asr.release("qwen3-asr-0.6b"));
    assert!(released);
    assert!(t.elapsed() >= Duration::from_millis(300), "waited for the request under way: {:?}", t.elapsed());
    assert_eq!(under_way.join().unwrap().unwrap().0, "こんにちは", "the request under way got its answer");
    assert_eq!(server.asr.state(), (None, "idle", None));
    // the next request: not downloaded (VRCT stops), and it is not loaded again
    assert_eq!(custom(&server.base, KEY).transcribe(&languages(), &wav(1.0), "Japanese", "Japan", -0.8, 0.6, true), Err(asr::SERVER_ERROR));
    assert_eq!(started.lock().unwrap().len(), 1);
    // a model not loaded: nothing to release
    assert!(!tokio::runtime::Runtime::new().unwrap().block_on(server.asr.release("haas-ja-v1.0")));
}

#[test]
fn the_model_used_last_is_loaded_at_start_unless_it_was_deleted() {
    use vrct_server::control::preload;
    use vrct_backend::weights::Family;
    let (child, _) = fake_child(SPEECH_ANSWER);
    let started = Arc::new(Mutex::new(vec![]));
    let engine = Engine::new(per_model(vec![("kanaria-v1.0", child)], started.clone()), Arc::new(Log::stderr_only()));
    let remembered = Arc::new(Mutex::new(vec![]));
    let seen = remembered.clone();
    engine.on_ready(Arc::new(move |m| seen.lock().unwrap().push(m.id.clone())));
    let nothing: vrct_server::http::Downloaded = Arc::new(|_| false);
    let all: vrct_server::http::Downloaded = Arc::new(|_| true);
    // deleted, unknown, or none: left alone
    assert!(!preload(&engine, Family::Speech, Some("kanaria-v1.0"), &nothing));
    assert!(!preload(&engine, Family::Speech, Some("no-such-model"), &all));
    assert!(!preload(&engine, Family::Speech, Some("hy-mt3-1.8b"), &all), "a translation model is not a transcription one");
    assert!(!preload(&engine, Family::Speech, None, &all));
    assert_eq!(engine.state(), (None, "idle", None));
    // still downloaded: loaded at once, before any request
    assert!(preload(&engine, Family::Speech, Some("kanaria-v1.0"), &all));
    assert_eq!(engine.state().1, "starting");
    let deadline = Instant::now() + Duration::from_secs(5);
    while engine.state().1 != "ready" && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(engine.state(), (Some("kanaria-v1.0"), "ready", None));
    assert_eq!(*started.lock().unwrap(), ["kanaria-v1.0"]);
    assert_eq!(*remembered.lock().unwrap(), ["kanaria-v1.0"]);
}

#[test]
fn the_model_a_request_loads_is_remembered() {
    let (qwen, _) = fake_child(SPEECH_ANSWER);
    let (haas, _) = fake_child(SPEECH_ANSWER);
    let have: Have = Arc::new(Mutex::new(vec!["qwen3-asr-0.6b".into(), "haas-ja-v1.0".into()]));
    let server = start_server_with(per_model(vec![("qwen3-asr-0.6b", qwen), ("haas-ja-v1.0", haas)], Default::default()), not_started(),
                                   have, Duration::from_secs(5));
    let remembered = Arc::new(Mutex::new(vec![]));
    let seen = remembered.clone();
    server.asr.on_ready(Arc::new(move |m| seen.lock().unwrap().push(m.id.clone())));
    let mut api = custom(&server.base, KEY);
    for model in ["qwen3-asr-0.6b", "haas-ja-v1.0"] {
        api.model = model.into();
        api.transcribe(&languages(), &wav(1.0), "Japanese", "Japan", -0.8, 0.6, true).unwrap();
    }
    assert_eq!(*remembered.lock().unwrap(), ["qwen3-asr-0.6b", "haas-ja-v1.0"]);
}

#[test]
fn the_controller_saves_the_model_used_last_and_keeps_it_over_the_screen_s_settings() {
    use vrct_server::control::{ConfigChange, Controller};
    let dir = std::env::temp_dir().join(format!("vrct-server-last-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = vrct_server::Paths { resources: concat!(env!("CARGO_MANIFEST_DIR"), "/../data").into(), data: dir.clone() };
    let controller = Controller::new(dir.join("config.json"), paths).unwrap();
    let mut config = controller.config();
    config.last_mt_model = Some("hy-mt3-1.8b".into());
    config.save(&dir.join("config.json")).unwrap();
    let controller = Controller::new(dir.join("config.json"), vrct_server::Paths { resources: concat!(env!("CARGO_MANIFEST_DIR"), "/../data").into(), data: dir.clone() }).unwrap();
    controller.change_config(ConfigChange { device: Some("cpu".into()), ..Default::default() }).unwrap();
    let saved = vrct_server::Config::load_or_create(&dir.join("config.json")).unwrap();
    assert_eq!((saved.device.as_str(), saved.last_mt_model.as_deref()), ("cpu", Some("hy-mt3-1.8b")));
    let _ = std::fs::remove_dir_all(&dir);
}


#[test]
fn the_screen_gets_each_model_s_languages_and_license_as_vrct_s_models_tab_shows_them() {
    use vrct_server::control::Controller;
    let dir = std::env::temp_dir().join(format!("vrct-server-model-info-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = vrct_server::Paths { resources: concat!(env!("CARGO_MANIFEST_DIR"), "/../data").into(), data: dir.clone() };
    let status = serde_json::to_value(Controller::new(dir.join("config.json"), paths).unwrap().status()).unwrap();
    let model = |id: &str| status["models"].as_array().unwrap().iter().find(|m| m["id"] == id).cloned().unwrap();
    // transcription: the catalog's languages and "higher accuracy" pick
    let haas = model("haas-ja-v1.0");
    assert_eq!((haas["languages"].clone(), haas["high_accuracy"].clone()), (serde_json::json!(["Japanese"]), true.into()));
    // translation: languages.yml's table, the same both ways
    let plamo = model("plamo-3-translate-2b");
    assert_eq!(plamo["languages"].as_array().unwrap().len(), 53);
    assert!(plamo["target_languages"].is_null());
    assert_eq!((plamo["commercial_use"].as_str(), plamo["license"].as_str()), (Some("conditional"), Some("PLaMo Community License")));
    // the license details and their links
    let klab = model("klab-asr-v1.0");
    assert_eq!(klab["commercial_use"], "non_commercial");
    assert!(klab["license_details"]["sources"].as_array().is_some_and(|s| !s.is_empty()));
    let link = klab["license_details"]["sources"][0]["url"].as_str().unwrap();
    assert!(vrct_server::license_link(link) && vrct_server::license_link(klab["license_url"].as_str().unwrap()));
    assert!(!vrct_server::license_link("https://example.com/") && !vrct_server::license_link("file:///C:/Windows"));
    // VRCT's models tab order (the "all" priority keeps it): llama.cpp then CTranslate2, Whisper then speech.cpp
    let ids = |kind: &str| -> Vec<String> {
        status["models"].as_array().unwrap().iter().filter(|m| m["kind"] == kind).map(|m| m["id"].as_str().unwrap().to_string()).collect()
    };
    assert_eq!(ids("mt"), ["hy-mt3-1.8b", "plamo-3-translate-0.8b", "plamo-3-translate-2b", "m2m100_418M-ct2-int8", "m2m100_1.2B-ct2-int8",
                           "nllb-200-distilled-600M-ct2-int8", "nllb-200-distilled-1.3B-ct2-int8", "nllb-200-3.3B-ct2-int8"]);
    assert_eq!(ids("asr")[..9], ["tiny", "base", "small", "medium", "large-v1", "large-v2", "large-v3", "large-v3-turbo-int8", "large-v3-turbo"]);
    assert_eq!(ids("asr")[9], "haas-ja-v1.0");
    // CTranslate2: run in the app on the CPU, Whisper's languages, languages.yml's CTranslate2 table, NLLB non-commercial
    let (tiny, nllb, m2m100) = (model("tiny"), model("nllb-200-distilled-600M-ct2-int8"), model("m2m100_418M-ct2-int8"));
    assert!(tiny["ct2"] == true && nllb["ct2"] == true && haas["ct2"] == false && plamo["ct2"] == false);
    assert_eq!(tiny["languages"].as_array().unwrap().len(), 69);
    assert_eq!((nllb["commercial_use"].as_str(), nllb["license"].as_str()), (Some("non_commercial"), Some("CC-BY-NC-4.0")));
    assert!(nllb["languages"].as_array().unwrap().len() > 100 && m2m100["languages"].as_array().unwrap().iter().any(|l| l == "Japanese"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_model_s_answer_is_told_and_requests_it_did_not_answer_are_not() {
    let (qwen, _) = fake_child(SPEECH_ANSWER);
    let have: Have = Arc::new(Mutex::new(vec!["qwen3-asr-0.6b".into()]));
    let server = start_server_with(per_model(vec![("qwen3-asr-0.6b", qwen)], Default::default()), not_started(), have, Duration::from_secs(5));
    let answered = Arc::new(AtomicUsize::new(0));
    let count = answered.clone();
    server.asr.on_answered(Arc::new(move || { count.fetch_add(1, Ordering::SeqCst); }));
    let mut api = custom(&server.base, KEY);
    // silence is answered by the server itself, a model not downloaded is refused: no model answered
    api.model = "qwen3-asr-0.6b".into();
    let _ = api.transcribe(&languages(), &silence(1.0), "Japanese", "Japan", -0.8, 0.6, true);
    api.model = "haas-ja-v1.0".into();
    assert!(api.transcribe(&languages(), &wav(1.0), "Japanese", "Japan", -0.8, 0.6, true).is_err());
    assert_eq!(answered.load(Ordering::SeqCst), 0);
    api.model = "qwen3-asr-0.6b".into();
    api.transcribe(&languages(), &wav(1.0), "Japanese", "Japan", -0.8, 0.6, true).unwrap();
    assert_eq!(answered.load(Ordering::SeqCst), 1);
}

#[test]
fn the_steps_stay_hidden_once_closed_until_the_settings_page_shows_them_again() {
    use vrct_server::control::{ConfigChange, Controller};
    let dir = std::env::temp_dir().join(format!("vrct-server-steps-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = || vrct_server::Paths { resources: concat!(env!("CARGO_MANIFEST_DIR"), "/../data").into(), data: dir.clone() };
    let saved = || vrct_server::Config::load_or_create(&dir.join("config.json")).unwrap().steps_hidden;
    let controller = Controller::new(dir.join("config.json"), paths()).unwrap();
    assert!(!controller.config().steps_hidden && !saved());
    // closed: saved, and another change from the screen does not bring them back
    controller.set_steps_shown(false).unwrap();
    assert!(saved());
    controller.change_config(ConfigChange { device: Some("cpu".into()), ..Default::default() }).unwrap();
    assert!(saved());
    // still hidden after a restart of the app
    let controller = Controller::new(dir.join("config.json"), paths()).unwrap();
    assert!(controller.config().steps_hidden);
    // shown again from the settings page
    controller.set_steps_shown(true).unwrap();
    assert!(!saved() && !controller.config().steps_hidden);
    let _ = std::fs::remove_dir_all(&dir);
}

const NLLB: &str = "nllb-200-distilled-600M-ct2-int8";

#[test]
fn ct2_models_are_listed_in_vrct_s_order_and_the_request_s_model_swaps_to_them() {
    let (tiny, _) = fake_child(SPEECH_ANSWER);
    let (kanaria, _) = fake_child(SPEECH_ANSWER);
    let started = Arc::new(Mutex::new(vec![]));
    let have: Have = Arc::new(Mutex::new(vec!["kanaria-v1.0".into(), "tiny".into(), NLLB.into(), "hy-mt3-1.8b".into()]));
    let server = start_server_with(per_model(vec![("tiny", tiny), ("kanaria-v1.0", kanaria)], started.clone()), not_started(), have,
                                   Duration::from_secs(5));
    let http = Http::new().unwrap();
    // VRCT sorts the Custom list by name
    assert_eq!(asr::whisper_api_models(&http, KEY, &format!("{}/asr/v1", server.base), None).unwrap(), ["kanaria-v1.0", "tiny"]);
    let mut client = LlmClient::new(Llm::OpenAiCompatible, Http::new().unwrap(), std::path::Path::new(SETTINGS),
                                    Some(&format!("{}/mt/v1", server.base))).unwrap();
    assert!(client.set_auth_key(KEY).unwrap());
    assert_eq!(client.get_model_list().unwrap(), ["hy-mt3-1.8b", NLLB]);
    let mut api = custom(&server.base, KEY);
    for model in ["tiny", "kanaria-v1.0", "tiny"] {
        api.model = model.into();
        api.transcribe(&languages(), &wav(1.0), "Japanese", "Japan", -0.8, 0.6, true).unwrap();
        assert_eq!(server.asr.state().0, Some(model), "one model at a time, CTranslate2 or not");
    }
    assert_eq!(*started.lock().unwrap(), ["tiny", "kanaria-v1.0", "tiny"]);
}

#[test]
fn a_ct2_model_missing_or_unknown_is_refused_and_its_language_names_become_codes() {
    let have: Have = Arc::new(Mutex::new(vec![NLLB.into()]));
    let server = start_server_with(not_started(), not_started(), have, Duration::from_secs(5));
    let response = post_raw(&server.base, "/mt/v1/chat/completions", chat("m2m100_418M-ct2-int8"));
    assert_eq!((response.status().as_u16(), response.json::<Value>().unwrap()["error"]["code"].clone()), (400, json!("model_not_downloaded")));
    let response = post_raw(&server.base, "/mt/v1/chat/completions", chat("nllb-200-distilled-9B-ct2-int8"));
    assert_eq!((response.status().as_u16(), response.json::<Value>().unwrap()["error"]["code"].clone()), (404, json!("model_not_found")));
    // a language languages.yml has no code for: 400 before the model is loaded
    let request = json!({"model": NLLB, "messages": [
        {"role": "system", "content": "Translate the user provided text from Japanese to Klingon."}, {"role": "user", "content": "x"}]});
    let response = post_raw(&server.base, "/mt/v1/chat/completions", request);
    assert_eq!((response.status().as_u16(), response.json::<Value>().unwrap()["error"]["code"].clone()), (400, json!("unsupported_language")));
    // VRCT's English names in the prompt become the model's codes (languages.yml's CTranslate2 table)
    let translator = Translator::new(Http::local().unwrap(), std::path::Path::new(SETTINGS)).unwrap();
    let code = |model: &str, source: &str, target: &str| translator.language_code("CTranslate2", model, "", source, target);
    assert_eq!(code(NLLB, "Japanese", "English"), Some(("jpn_Jpan".into(), "eng_Latn".into())));
    assert_eq!(code(NLLB, "English", "Chinese Traditional"), Some(("eng_Latn".into(), "zho_Hant".into())));
    assert_eq!(code("m2m100_418M-ct2-int8", "Japanese", "English"), Some(("ja".into(), "en".into())));
    // Whisper hears every language with a Whisper code; without one asked, the fixed one
    let tiny = vrct_server::served(vrct_backend::weights::Family::Speech, "tiny").unwrap();
    assert!(tiny.weights.files.iter().any(|f| f.path == "model.bin"));
    let resolve = |asked: Option<&str>| vrct_server::http::resolve_language(&languages(), tiny, asked, "Japanese");
    assert_eq!(resolve(Some("en")), Some(("en".into(), "en".into())));
    assert_eq!(resolve(None), Some(("ja".into(), "ja".into())));
    assert_eq!(resolve(Some("xx")), None);
}

#[test]
fn a_ct2_model_is_deleted_like_the_others() {
    use vrct_server::control::Controller;
    let dir = std::env::temp_dir().join(format!("vrct-server-ct2-delete-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = vrct_server::Paths { resources: concat!(env!("CARGO_MANIFEST_DIR"), "/../data").into(), data: dir.clone() };
    let controller = Controller::new(dir.join("config.json"), paths).unwrap();
    for id in ["tiny", NLLB] {
        let family = if id == "tiny" { vrct_backend::weights::Family::Speech } else { vrct_backend::weights::Family::Llama };
        let folder = vrct_server::served(family, id).unwrap().dir(&dir);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("model.bin"), b"part").unwrap();
        assert_eq!(serde_json::to_value(controller.download_state(id)).unwrap()["state"], "not_downloaded", "a cut download is not one");
        controller.delete(id).unwrap();
        assert!(!folder.exists(), "{id}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// VRCT_SERVER_CT2_DATA: a data folder with weights/whisper/tiny and the NLLB 600M model downloaded
#[test]
#[ignore = "needs the real Whisper tiny and NLLB 600M models"]
fn ct2_real_models_answer_on_the_cpu() {
    let data = std::path::PathBuf::from(std::env::var("VRCT_SERVER_CT2_DATA").expect("VRCT_SERVER_CT2_DATA"));
    let paths = vrct_server::Paths { resources: concat!(env!("CARGO_MANIFEST_DIR"), "/../data").into(), data: data.clone() };
    let log = Arc::new(Log::stderr_only());
    let starter = vrct_server::engine::local_starter(paths, data, "gpu".into(), log);
    let have: Have = Arc::new(Mutex::new(vec!["tiny".into(), NLLB.into()]));
    let server = start_server_with(starter.clone(), starter, have, Duration::from_secs(60));
    let audio = |name: &str| std::fs::read(format!("{}/../testdata/whisper/audio/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let mut api = custom(&server.base, KEY);
    api.model = "tiny".into();
    for (file, language, country) in [("en00.wav", "English", "United States"), ("ja00.wav", "Japanese", "Japan")] {
        let started = Instant::now();
        let result = api.transcribe(&languages(), &audio(file), language, country, -0.8, 0.6, true);
        println!("asr tiny {file}: {result:?} in {:?}", started.elapsed());
        assert!(result.is_ok_and(|(text, _, _)| !text.is_empty()), "{file}");
    }
    assert_eq!(api.transcribe(&languages(), &silence(1.0), "Japanese", "Japan", -0.8, 0.6, true).map(|r| r.0), Ok(String::new()));
    let mut client = LlmClient::new(Llm::OpenAiCompatible, Http::new().unwrap(), std::path::Path::new(SETTINGS),
                                    Some(&format!("{}/mt/v1", server.base))).unwrap();
    assert!(client.set_auth_key(KEY).unwrap());
    assert!(client.set_model(NLLB).unwrap());
    for (text, source, target) in [("こんにちは。今日はいい天気ですね。", "Japanese", "English"), ("Thank you for coming.", "English", "Japanese"),
                                   ("Good morning.", "English", "Chinese Simplified")] {
        let started = Instant::now();
        let result = client.translate(text, source, target, "");
        println!("mt nllb {source}->{target}: {result:?} in {:?}", started.elapsed());
        assert!(result.is_ok_and(|t| !t.is_empty()));
    }
}

// ---- the GPU parts (NVIDIA / AMD) ---------------------------------------------------------------

use vrct_server::gpu::{self, Amd, Notice, Part, Source};

fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    for (name, body) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(body).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

/// Serves `files` by path, with Range ("bytes=N-") as GitHub and PyPI do
fn serve_files(files: Vec<(&'static str, Vec<u8>)>) -> String {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.server_addr().to_ip().unwrap());
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let Some((_, body)) = files.iter().find(|(path, _)| request.url() == *path) else {
                let _ = request.respond(tiny_http::Response::empty(404));
                continue;
            };
            let from = request.headers().iter().find(|h| h.field.equiv("Range"))
                .and_then(|h| h.value.as_str().strip_prefix("bytes=")?.trim_end_matches('-').parse::<usize>().ok());
            let _ = match from {
                Some(from) => request.respond(tiny_http::Response::from_data(body[from..].to_vec()).with_status_code(206)
                    .with_header(format!("Content-Range: bytes {from}-{}/{}", body.len() - 1, body.len()).parse::<tiny_http::Header>().unwrap())),
                None => request.respond(tiny_http::Response::from_data(body.clone())),
            };
        }
    });
    base
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("vrct-server-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// An AMD-like part: a zip with the wheel inside (its DLL among others) and a wheel with DLLs and
/// kernel folders, plus a license text; `wrong` breaks one SHA-256 ("zip" / "notice")
fn fake_amd(base: &str, zip: &[u8], wheel: &[u8], notice: &[u8], wrong: &str) -> &'static Part {
    let sha = |bytes: &[u8], what: &str| leak(if wrong == what { "0".repeat(64) } else { sha256_hex(bytes) });
    let sources = vec![
        Source { url: leak(format!("{base}/rocm.zip")), sha256: sha(zip, "zip"), size: zip.len() as u64, nested: Some("w/ct2-cp311.whl"),
                 base: "ct2/", files: &[("ctranslate2.dll", 5)], dirs: &[], license: None },
        Source { url: leak(format!("{base}/libs.whl")), sha256: sha(wheel, "wheel"), size: wheel.len() as u64, nested: None,
                 base: "r/bin/", files: &[("hipblas.dll", 3), ("rocblas.dll", 2)], dirs: &["rocblas/library/"], license: None },
    ];
    let notices = vec![Notice { name: "LICENSE", url: leak(format!("{base}/LICENSE")), sha256: sha(notice, "notice") }];
    Box::leak(Box::new(Part { id: "amd", sources: Box::leak(sources.into_boxed_slice()), notices: Box::leak(notices.into_boxed_slice()),
                              disk_size: 0, licenses: gpu::AMD.licenses }))
}

fn names(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

#[test]
fn the_part_takes_only_its_dlls_and_license_out_of_the_wheel_once_its_sha256_is_nvidia_s() {
    let dir = temp("gpu-fetch");
    let wheel = zip_of(&[("p/bin/a.dll", b"aaaa"), ("p/bin/b.dll", b"bb"), ("p/bin/nvblas.dll", b"x"), ("p/include/a.h", b"h"),
                         ("p.dist-info/License.txt", b"EULA")]);
    let base = serve_files(vec![("/part.whl", wheel.clone())]);
    let nvidia = |sha256: String, size: u64| -> &'static Part {
        let source = Source { url: leak(format!("{base}/part.whl")), sha256: leak(sha256), size, nested: None, base: "p/bin/",
                              files: &[("a.dll", 4), ("b.dll", 2)], dirs: &[], license: Some("p.dist-info/License.txt") };
        Box::leak(Box::new(Part { id: "nvidia", sources: Box::leak(Box::new([source])), notices: &[], disk_size: 6, licenses: gpu::NVIDIA.licenses }))
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    // another file than the pinned one: refused, nothing kept
    let wrong = nvidia("0".repeat(64), wheel.len() as u64);
    let data = dir.join("data");
    assert!(matches!(gpu::fetch(wrong, &Http::local().unwrap(), &data, &cancel, &|_| {}), weights::Outcome::Failed("sha256")));
    assert!(!wrong.present(&data));
    assert!(names(&data.join("gpu")).is_empty());
    // the pinned one: the two DLLs and the license, flat; the wheel removed
    let part = nvidia(sha256_hex(&wheel), wheel.len() as u64);
    assert!(matches!(gpu::fetch(part, &Http::local().unwrap(), &data, &cancel, &|_| {}), weights::Outcome::Done));
    assert!(part.present(&data));
    assert_eq!(names(&part.dir(&data)), ["License.txt", "a.dll", "b.dll"]);
    assert_eq!(names(&data.join("gpu")), ["nvidia"]);
    // a DLL of another size than the pinned one is not taken
    std::fs::write(dir.join("source.whl"), &wheel).unwrap();
    let odd = Source { files: &[("a.dll", 5)], ..part.sources[0] };
    assert!(gpu::extract(&dir.join("source.whl"), &odd, &dir.join("odd")).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_amd_part_takes_the_wheel_in_the_zip_the_rocm_dlls_their_kernels_and_the_license_texts_and_resumes() {
    let dir = temp("gpu-amd");
    let inner = zip_of(&[("ct2/ctranslate2.dll", b"ROCM!"), ("ct2/libiomp5md.dll", b"omp"), ("ct2/_ext.pyd", b"py")]);
    let zip = zip_of(&[("w/ct2-cp310.whl", b"other"), ("w/ct2-cp311.whl", &inner)]);
    let wheel = zip_of(&[("r/bin/hipblas.dll", b"hip"), ("r/bin/rocblas.dll", b"rb"), ("r/bin/MIOpen.dll", b"big"),
                         ("r/bin/rocblas/library/TensileLibrary_gfx1100.dat", b"k1"), ("r/bin/rocblas/library/Kernels.so-000-gfx1100.hsaco", b"k2"),
                         ("r/bin/hipblaslt/library/x.dat", b"lt")]);
    let notice = b"MIT License".to_vec();
    let base = serve_files(vec![("/rocm.zip", zip.clone()), ("/libs.whl", wheel.clone()), ("/LICENSE", notice.clone())]);
    let (http, data) = (Http::local().unwrap(), dir.join("data"));
    let cancel = std::sync::atomic::AtomicBool::new(false);
    // a license text that is not the pinned one: refused, the checked downloads are kept for the next try
    let part = fake_amd(&base, &zip, &wheel, &notice, "notice");
    assert!(matches!(gpu::fetch(part, &http, &data, &cancel, &|_| {}), weights::Outcome::Failed("sha256")));
    assert!(!part.present(&data));
    assert_eq!(names(&data.join("gpu")), ["amd-0.dl", "amd-1.dl"]);
    std::fs::remove_file(data.join("gpu").join("amd-1.dl")).unwrap();
    // a download of another SHA-256: refused and removed
    let part = fake_amd(&base, &zip, &wheel, &notice, "wheel");
    assert!(matches!(gpu::fetch(part, &http, &data, &cancel, &|_| {}), weights::Outcome::Failed("sha256")));
    assert_eq!(names(&data.join("gpu")), ["amd-0.dl"]);
    // cancelled: nothing more is written
    let part = fake_amd(&base, &zip, &wheel, &notice, "");
    cancel.store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(matches!(gpu::fetch(part, &http, &data, &cancel, &|_| {}), weights::Outcome::Cancelled));
    cancel.store(false, std::sync::atomic::Ordering::SeqCst);
    // a cut download (the first half there) resumes from where it stopped
    std::fs::write(data.join("gpu").join("amd-1.part"), &wheel[..wheel.len() / 2]).unwrap();
    let progress = Mutex::new(vec![]);
    assert!(matches!(gpu::fetch(part, &http, &data, &cancel, &|p| progress.lock().unwrap().push(p)), weights::Outcome::Done));
    assert!(part.present(&data));
    let first = progress.lock().unwrap()[0];
    assert!(first > (zip.len() + wheel.len() / 2) as f64 / (zip.len() + wheel.len()) as f64 - 1e-9, "resumed: {first}");
    let amd = part.dir(&data);
    assert_eq!(names(&amd), ["LICENSE", "ctranslate2.dll", "hipblas.dll", "rocblas", "rocblas.dll"]);
    assert_eq!(names(&amd.join("rocblas").join("library")), ["Kernels.so-000-gfx1100.hsaco", "TensileLibrary_gfx1100.dat"]);
    assert_eq!(std::fs::read(amd.join("ctranslate2.dll")).unwrap(), b"ROCM!");
    assert_eq!(names(&data.join("gpu")), ["amd"]);
    // deleted like the NVIDIA part
    gpu::remove(part, &data).unwrap();
    assert!(!part.present(&data) && names(&data.join("gpu")).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn nvidia_first_when_both_parts_can_run_and_each_part_says_why_it_is_used_or_not() {
    use gpu::{reason, try_amd, AMD, NVIDIA};
    // the ROCm ctranslate2.dll is tried only with its part, a GPU setting and NVIDIA's unusable
    assert!(try_amd("auto", true, false, 0));
    assert!(try_amd("auto", true, false, 1), "an NVIDIA GPU without its part");
    assert!(try_amd("auto", true, true, 0), "NVIDIA's part without an NVIDIA GPU");
    assert!(!try_amd("auto", true, true, 1), "both: NVIDIA");
    assert!(!try_amd("cpu", true, false, 0));
    assert!(!try_amd("auto", false, false, 0));
    // NVIDIA's line
    assert_eq!(reason(&NVIDIA, "auto", false, Amd::NotTried, false, 1), "absent");
    assert_eq!(reason(&NVIDIA, "cpu", true, Amd::NotTried, true, 1), "cpu_setting");
    assert_eq!(reason(&NVIDIA, "auto", true, Amd::NotTried, true, 1), "on_gpu");
    assert_eq!(reason(&NVIDIA, "auto", true, Amd::NotTried, true, 0), "no_gpu");
    assert_eq!(reason(&NVIDIA, "auto", true, Amd::Active(0), true, 1), "restart", "AMD loaded at the start");
    // AMD's line
    assert_eq!(reason(&AMD, "auto", false, Amd::NotTried, false, 0), "absent");
    assert_eq!(reason(&AMD, "cpu", true, Amd::NotTried, false, 0), "cpu_setting");
    assert_eq!(reason(&AMD, "auto", true, Amd::Active(1), false, 0), "on_gpu");
    assert_eq!(reason(&AMD, "auto", true, Amd::NotTried, true, 1), "other_gpu");
    assert_eq!(reason(&AMD, "auto", true, Amd::NoDriver, false, 0), "no_driver");
    assert_eq!(reason(&AMD, "auto", true, Amd::NoGpu, false, 0), "no_gpu");
    assert_eq!(reason(&AMD, "auto", true, Amd::Failed, false, 0), "failed");
    assert_eq!(reason(&AMD, "auto", true, Amd::NotTried, false, 0), "restart", "downloaded in this run");
    assert_eq!(gpu::amd(), Amd::NotTried, "nothing tried in this test binary");
}

/// Without amdhip64_7.dll (no AMD driver, as on this PC) the ROCm ctranslate2.dll is not loaded:
/// the CPU one stays
#[test]
fn without_the_amd_driver_the_rocm_dll_is_not_loaded() {
    if std::path::Path::new(r"C:\Windows\System32\amdhip64_7.dll").exists() {
        eprintln!("skipped: this PC has the AMD driver");
        return;
    }
    let dir = temp("gpu-no-driver");
    std::fs::write(dir.join("ctranslate2.dll"), b"not a dll").unwrap();
    assert_eq!(gpu::load_rocm(&dir), Amd::NoDriver);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn without_the_part_or_with_the_cpu_setting_the_ct2_models_go_to_the_cpu_and_the_part_is_deleted_like_a_model() {
    use vrct_server::control::Controller;
    let dir = temp("gpu-state");
    assert_eq!(gpu::ct2_device("auto", &dir), "cpu", "no part");
    // the parts there (files of their sizes, sparse)
    for part in [&gpu::NVIDIA, &gpu::AMD] {
        let folder = part.dir(&dir);
        std::fs::create_dir_all(&folder).unwrap();
        for (name, size) in part.sources.iter().flat_map(|s| s.files) {
            std::fs::File::create(folder.join(name)).unwrap().set_len(*size).unwrap();
        }
        for name in part.notices.iter().map(|n| n.name).chain(["License.txt"]) {
            std::fs::write(folder.join(name), "license").unwrap();
        }
        assert!(part.present(&dir));
    }
    assert_eq!(gpu::ct2_device("cpu", &dir), "cpu", "the device setting is CPU");
    assert_eq!(gpu::ct2_device("auto", &dir), if gpu::nvidia_gpus() > 0 { "cuda" } else { "cpu" });
    let paths = vrct_server::Paths { resources: concat!(env!("CARGO_MANIFEST_DIR"), "/../data").into(), data: dir.clone() };
    let controller = Controller::new(dir.join("config.json"), paths.clone()).unwrap();
    let status = serde_json::to_value(controller.status()).unwrap();
    let parts = &status["gpu"]["parts"];
    assert_eq!((parts[0]["id"].as_str(), parts[1]["id"].as_str()), (Some("nvidia"), Some("amd")));
    assert_eq!((parts[0]["download"]["state"].as_str(), parts[1]["download"]["state"].as_str()), (Some("downloaded"), Some("downloaded")));
    assert_eq!(parts[0]["size"], gpu::NVIDIA.size());
    assert_eq!(parts[1]["size"], 194_022_876 + 492_439_790);
    // the test binary links ctranslate2.dll (no delay-load): AMD is never loaded here
    assert_eq!(parts[1]["reason"], if gpu::nvidia_gpus() > 0 { "other_gpu" } else { "restart" });
    assert!(controller.delete_gpu_part("other").is_err());
    controller.delete_gpu_part("amd").unwrap();
    controller.delete_gpu_part("nvidia").unwrap();
    let status = serde_json::to_value(controller.status()).unwrap();
    let parts = &status["gpu"]["parts"];
    assert_eq!((parts[0]["download"]["state"].as_str(), parts[1]["download"]["state"].as_str(), status["gpu"]["ct2_device"].as_str()),
               (Some("not_downloaded"), Some("not_downloaded"), Some("cpu")));
    assert_eq!((parts[0]["reason"].as_str(), parts[1]["reason"].as_str()), (Some("absent"), Some("absent")));
    // a folder a previous run could not remove (its DLLs were loaded) goes at the next start
    std::fs::create_dir_all(dir.join("gpu").join("amd.deleted-1")).unwrap();
    let _ = Controller::new(dir.join("config.json"), paths).unwrap();
    assert!(!dir.join("gpu").join("amd.deleted-1").exists());
    for (_, url) in gpu::NVIDIA.licenses.iter().chain(gpu::AMD.licenses) {
        assert!(vrct_server::license_link(url));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The real AMD part from GitHub and repo.radeon.com (686 MB) into VRCT_SERVER_GPU_DATA: the pinned
/// SHA-256, the files of VRCT's ct2-rocm, and (without the AMD driver) the CPU kept
#[test]
#[ignore = "needs the network (686 MB)"]
fn the_real_amd_part_downloads_and_without_the_driver_is_not_loaded() {
    let data = std::path::PathBuf::from(std::env::var("VRCT_SERVER_GPU_DATA").expect("VRCT_SERVER_GPU_DATA"));
    let started = Instant::now();
    let outcome = gpu::fetch(&gpu::AMD, &Http::new().unwrap(), &data, &std::sync::atomic::AtomicBool::new(false), &|_| {});
    println!("AMD part fetched: {outcome:?} in {:?}", started.elapsed());
    assert!(matches!(outcome, weights::Outcome::Done));
    assert!(gpu::AMD.present(&data));
    let dir = gpu::AMD.dir(&data);
    let mut total = 0;
    let mut stack = vec![dir.clone()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            if e.file_type().unwrap().is_dir() { stack.push(e.path()) } else if !e.file_name().to_string_lossy().contains("LICENSE") { total += e.metadata().unwrap().len() }
        }
    }
    println!("{} on disk (without the licenses)", total);
    assert_eq!(total, gpu::AMD.disk_size);
    println!("{:?}", names(&dir));
    if !std::path::Path::new(r"C:\Windows\System32\amdhip64_7.dll").exists() {
        assert_eq!(gpu::load_rocm(&dir), Amd::NoDriver);
    }
}

/// VRCT_SERVER_CT2_DATA as for ct2_real_models_answer_on_the_cpu; the NVIDIA part is downloaded
/// there from PyPI when it is not (567 MB)
#[test]
#[ignore = "needs the network (or the part downloaded), an NVIDIA GPU and the real models"]
fn ct2_real_models_answer_on_the_nvidia_gpu_with_the_downloaded_part() {
    let data = std::path::PathBuf::from(std::env::var("VRCT_SERVER_CT2_DATA").expect("VRCT_SERVER_CT2_DATA"));
    if !gpu::NVIDIA.present(&data) {
        let started = Instant::now();
        let outcome = gpu::fetch(&gpu::NVIDIA, &Http::new().unwrap(), &data, &std::sync::atomic::AtomicBool::new(false), &|_| {});
        println!("part fetched: {} in {:?}", matches!(outcome, weights::Outcome::Done), started.elapsed());
    }
    assert!(gpu::NVIDIA.present(&data));
    let audio = std::fs::read(format!("{}/../testdata/whisper/audio/ja00.wav", env!("CARGO_MANIFEST_DIR"))).unwrap();
    for device in ["auto", "cpu"] {
        let paths = vrct_server::Paths { resources: concat!(env!("CARGO_MANIFEST_DIR"), "/../data").into(), data: data.clone() };
        let starter = vrct_server::engine::local_starter(paths, data.clone(), device.into(), Arc::new(Log::stderr_only()));
        let have: Have = Arc::new(Mutex::new(vec!["tiny".into(), NLLB.into()]));
        let server = start_server_with(starter.clone(), starter, have, Duration::from_secs(60));
        let mut api = custom(&server.base, KEY);
        api.model = "tiny".into();
        for n in 0..3 {
            let started = Instant::now();
            let result = api.transcribe(&languages(), &audio, "Japanese", "Japan", -0.8, 0.6, true);
            println!("{device} asr tiny ja00 #{n}: {result:?} in {:?} on {:?}", started.elapsed(), server.asr.device());
            assert!(result.is_ok_and(|(text, _, _)| !text.is_empty()));
        }
        assert_eq!(server.asr.device(), Some(if device == "auto" { "cuda" } else { "cpu" }));
        let mut client = LlmClient::new(Llm::OpenAiCompatible, Http::new().unwrap(), std::path::Path::new(SETTINGS),
                                        Some(&format!("{}/mt/v1", server.base))).unwrap();
        assert!(client.set_auth_key(KEY).unwrap());
        assert!(client.set_model(NLLB).unwrap());
        for n in 0..3 {
            let started = Instant::now();
            let result = client.translate("こんにちは。今日はいい天気ですね。明日は友達と映画を見に行く予定です。", "Japanese", "English", "");
            println!("{device} mt nllb #{n}: {result:?} in {:?}", started.elapsed());
            assert!(result.is_ok());
        }
    }
    for m in ["cublas64_12.dll", "cudnn64_9.dll"] {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = std::ffi::OsStr::new(m).encode_wide().chain([0]).collect();
        let loaded = !unsafe { windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(wide.as_ptr()) }.is_null();
        println!("{m} loaded: {loaded}");
    }
}
