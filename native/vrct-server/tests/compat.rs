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

/// A fake child at "http://127.0.0.1:<port>/v1" answering every request with `answer`, keeping
/// (path, body) of each
/// (path, body) of each request a fake child got
type Seen = Arc<Mutex<Vec<(String, String)>>>;

fn fake_child(answer: &'static str) -> (String, Seen) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1", server.server_addr().to_ip().unwrap());
    let seen = Arc::new(Mutex::new(vec![]));
    let kept = seen.clone();
    std::thread::spawn(move || {
        for mut request in server.incoming_requests() {
            let mut body = vec![];
            let _ = std::io::Read::read_to_end(request.as_reader(), &mut body);
            kept.lock().unwrap().push((request.url().to_string(), String::from_utf8_lossy(&body).into_owned()));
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

struct Server {
    base: String,
}

fn start_server(asr: Option<(&str, Starter)>, mt: Option<(&str, Starter)>, loading_wait: Duration) -> Server {
    let log = Arc::new(Log::stderr_only());
    let asr = asr.map(|(id, s)| Engine::new(weights::speech_model(id).unwrap(), s, log.clone()));
    let mt = mt.map(|(id, s)| Engine::new(weights::model(id).unwrap(), s, log.clone()));
    let translator = Translator::new(Http::local().unwrap(), std::path::Path::new(SETTINGS)).unwrap();
    let mut state = AppState::new(KEY.into(), asr, "Japanese".into(), mt, translator, languages(), log);
    state.loading_wait = loading_wait;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    std::thread::spawn(move || {
        tokio::runtime::Runtime::new().unwrap().block_on(async move {
            serve(tokio::net::TcpListener::from_std(listener).unwrap(), Arc::new(state), std::future::pending()).await.unwrap();
        })
    });
    Server { base }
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
    let api = custom(&server.base, KEY);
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
    let form = reqwest::blocking::multipart::Form::new().text("language", "en").text("response_format", "verbose_json")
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
fn the_model_name_in_a_request_does_not_matter() {
    // the server answers with the model chosen on its screen, whatever name the request carries
    let (asr_child, _) = fake_child(SPEECH_ANSWER);
    let (mt_child, _) = fake_child(LLAMA_ANSWER);
    let server = start_server(Some(("qwen3-asr-0.6b", starter(vec![asr_child], Default::default(), Duration::ZERO))),
                              Some(("hy-mt3-1.8b", starter(vec![mt_child], Default::default(), Duration::ZERO))), Duration::from_secs(5));
    let mut api = custom(&server.base, KEY);
    api.model = "another-model".into();
    let (text, _, _) = api.transcribe(&languages(), &wav(1.0), "Japanese", "Japan", -0.8, 0.6, true).unwrap();
    assert_eq!(text, "こんにちは");
    let request = json!({"model": "another-model", "stream": false, "messages": [
        {"role": "system", "content": "Translate the user provided text from Japanese to English."}, {"role": "user", "content": "こんにちは"}]});
    let response = reqwest::blocking::Client::new().post(format!("{}/mt/v1/chat/completions", server.base)).bearer_auth(KEY)
        .json(&request).send().unwrap();
    assert_eq!(response.status(), 200);
    let body = response.json::<Value>().unwrap();
    assert_eq!((body["model"].as_str(), body["choices"][0]["message"]["content"].as_str()), (Some("hy-mt3-1.8b"), Some("Hello")));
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
    let request = json!({"messages": [{"role": "system", "content": "You translate."}, {"role": "user", "content": "x"}]});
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
        .json(&json!({"messages": [{"role": "system", "content": "Translate the user provided text from Japanese to English."},
                                   {"role": "user", "content": "x"}]})).send().unwrap();
    let codes: Vec<Value> = (0..3).map(|_| post().json::<Value>().unwrap()["error"]["code"].clone()).collect();
    assert_eq!(codes, ["inference_failed", "inference_failed", "engine_failed"]);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[test]
fn wrong_keys_in_a_row_get_429_and_a_feature_off_lists_nothing() {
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

#[test]
fn a_feature_that_is_off_is_404() {
    let server = start_server(None, None, Duration::from_secs(5));
    let response = reqwest::blocking::Client::new().post(format!("{}/mt/v1/chat/completions", server.base)).bearer_auth(KEY)
        .json(&json!({})).send().unwrap();
    assert_eq!(response.status(), 404);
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
    let form = reqwest::blocking::multipart::Form::new().text("language", "ja").text("response_format", "verbose_json")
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
fn a_model_not_downloaded_is_503_with_what_to_do_and_starts_once_downloaded() {
    let present = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (child, _) = fake_child(LLAMA_ANSWER);
    let there = present.clone();
    let starter: Starter = Arc::new(move |_| {
        if !there.load(Ordering::SeqCst) {
            return Err(vrct_server::engine::NotDownloaded.into());
        }
        Child::remote(child.clone())
    });
    let log = Arc::new(Log::stderr_only());
    let engine = Engine::new(weights::model("hy-mt3-1.8b").unwrap(), starter, log.clone());
    let translator = Translator::new(Http::local().unwrap(), std::path::Path::new(SETTINGS)).unwrap();
    let state = AppState::new(KEY.into(), None, "Japanese".into(), Some(engine.clone()), translator, languages(), log);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    std::thread::spawn(move || {
        tokio::runtime::Runtime::new().unwrap().block_on(async move {
            serve(tokio::net::TcpListener::from_std(listener).unwrap(), Arc::new(state), std::future::pending()).await.unwrap();
        })
    });
    let post = || reqwest::blocking::Client::new().post(format!("{base}/mt/v1/chat/completions")).bearer_auth(KEY)
        .json(&json!({"messages": [{"role": "system", "content": "Translate the user provided text from Japanese to English."},
                                   {"role": "user", "content": "x"}]})).send().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(engine.state().0, "missing");
    let response = post();
    assert_eq!(response.status(), 503);
    assert_eq!(response.headers()["x-should-retry"], "false");
    let body: Value = response.json().unwrap();
    assert_eq!(body["error"]["code"], "model_not_downloaded");
    assert!(body["error"]["message"].as_str().unwrap().contains("hy-mt3-1.8b"), "{body}");
    // still listed, so VRCT's settings can be done first
    let models: Value = reqwest::blocking::Client::new().get(format!("{base}/mt/v1/models")).bearer_auth(KEY).send().unwrap().json().unwrap();
    assert_eq!(models["data"][0]["id"], "hy-mt3-1.8b");
    present.store(true, Ordering::SeqCst);
    engine.downloaded();
    assert_eq!(post().status(), 200);
}

#[test]
fn the_controller_starts_without_downloading_and_tells_the_state() {
    use vrct_server::control::Controller;
    use vrct_server::download::DownloadState;
    let dir = std::env::temp_dir().join(format!("vrct-server-controller-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = vrct_server::Paths { resources: concat!(env!("CARGO_MANIFEST_DIR"), "/../data").into(), data: dir.clone() };
    let controller = Controller::new(dir.join("config.json"), paths).unwrap();
    let mut config = controller.config();
    config.port = 0;
    controller.set_config(config).unwrap();
    controller.start().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let status = controller.status();
    assert!(status.running);
    assert_eq!((status.asr.state, status.mt.state), ("missing", "missing"));
    assert!(status.models.iter().all(|m| m.download == DownloadState::NotDownloaded));
    // nothing was fetched
    assert!(!dir.join("weights").exists());
    let base = format!("http://{}", status.listen.unwrap());
    let key = controller.config().api_key;
    let failure = custom(&base, &key).transcribe(&languages(), &wav(1.0), "Japanese", "Japan", -0.8, 0.6, true);
    assert_eq!(failure, Err(asr::SERVER_UNAVAILABLE), "skipped by VRCT, not a stop");
    controller.stop();
    assert!(!controller.status().running);
    assert!(reqwest::blocking::Client::new().get(format!("{base}/asr/v1/models")).send().is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
