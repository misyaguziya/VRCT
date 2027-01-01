//! These fixtures exercise startup and the settings handlers with a loopback HTTP server.
use super::{init_engines, App, Duration, Instant};
use crate::net::Http;
use crate::app::{test_app_with, transcription_api as speech, translation_api as translation};
use crate::asr::{Deepgram, Languages, WhisperApi};
use crate::ipc::Reply;
use crate::translate::{llm::Engine, Translation};
use anyhow::Result;
use serde_json::{json, Value};
use std::sync::{atomic::{AtomicBool, Ordering}, Arc};

type Handler = fn(&App, Option<Value>) -> Result<Reply>;

struct Provider {
    name: &'static str,
    model_key: &'static str,
    model: &'static str,
    llm: Option<Engine>,
    speech: bool,
    prefix: &'static str,
    len: usize,
    save: Handler,
    delete: Handler,
}

macro_rules! provider {
    ($name:literal, $key:literal, $model:literal, $llm:expr, $speech:literal, $prefix:literal, $len:literal, $save:path, $delete:path) => {
        Provider { name: $name, model_key: $key, model: $model, llm: $llm, speech: $speech,
            prefix: $prefix, len: $len, save: $save, delete: $delete }
    };
}

const PROVIDERS: [Provider; 11] = [
    provider!("DeepL_API", "", "", None, false, "", 36, translation::set_deepl_auth_key, translation::del_deepl_auth_key),
    provider!("Plamo_API", "PLAMO", "plamo-3.0-translate", Some(Engine::Plamo), false, "", 72, translation::set_plamo_auth_key, translation::del_plamo_auth_key),
    provider!("Gemini_API", "GEMINI", "gemini-z", Some(Engine::Gemini), false, "", 39, translation::set_gemini_auth_key, translation::del_gemini_auth_key),
    provider!("OpenAI_API", "OPENAI", "gpt-z", Some(Engine::OpenAi), false, "sk-", 164, translation::set_open_ai_auth_key, translation::del_open_ai_auth_key),
    provider!("Groq_API", "GROQ", "gpt-z", Some(Engine::Groq), false, "gsk", 40, translation::set_groq_auth_key, translation::del_groq_auth_key),
    provider!("OpenRouter_API", "OPENROUTER", "gpt-z", Some(Engine::OpenRouter), false, "", 20, translation::set_open_router_auth_key, translation::del_open_router_auth_key),
    provider!("OpenAI_Compatible", "OPENAI_COMPATIBLE", "gpt-z", Some(Engine::OpenAiCompatible), false, "", 20, translation::set_open_ai_compatible_auth_key, translation::del_open_ai_compatible_auth_key),
    provider!("Groq_Whisper", "GROQ_WHISPER", "whisper-z", None, true, "", 20, speech::set_groq_whisper_auth_key, speech::del_groq_whisper_auth_key),
    provider!("OpenAI_Whisper", "OPENAI_WHISPER", "whisper-z", None, true, "", 20, speech::set_open_ai_whisper_auth_key, speech::del_open_ai_whisper_auth_key),
    provider!("Custom_Whisper", "CUSTOM_WHISPER", "whisper-z", None, true, "", 20, speech::set_custom_whisper_auth_key, speech::del_custom_whisper_auth_key),
    provider!("Deepgram", "DEEPGRAM", "nova-z", None, true, "", 20, speech::set_deepgram_auth_key, speech::del_deepgram_auth_key),
];

impl Provider {
    fn key_setting(&self) -> &str {
        if self.speech { "TRANSCRIPTION_AUTH_KEYS" } else { "AUTH_KEYS" }
    }

    fn available(&self, app: &App) -> bool {
        let status = if self.speech { "SELECTABLE_TRANSCRIPTION_ENGINE_STATUS" } else { "SELECTABLE_TRANSLATION_ENGINE_STATUS" };
        app.config.get(status)[self.name] == true
    }

    fn list_setting(&self) -> String {
        format!("SELECTABLE_{}_MODEL_LIST", self.model_key)
    }

    fn model_setting(&self) -> String {
        format!("SELECTED_{}_MODEL", self.model_key)
    }

    fn key(&self, letter: char) -> String {
        format!("{}{}", self.prefix, letter.to_string().repeat(self.len - self.prefix.len()))
    }

    fn seed(&self, app: &App, letter: char, model: &str) {
        let mut keys = app.config.get(self.key_setting());
        keys[self.name] = json!(self.key(letter));
        app.config.set(self.key_setting(), keys).unwrap();
        if !self.model_key.is_empty() {
            app.config.set(&self.list_setting(), json!([model])).unwrap();
            app.config.set(&self.model_setting(), json!(model)).unwrap();
        }
    }
}

fn app_at(root: &str) -> Arc<App> {
    let app = test_app_with(9, Http::redirected(root).unwrap());
    app.config.set("OPENAI_COMPATIBLE_URL", json!(format!("{root}/compatible"))).unwrap();
    app.config.set("TRANSCRIPTION_CUSTOM_URL", json!(format!("{root}/custom"))).unwrap();
    app
}

fn disk(app: &App) -> Value {
    app.config.save_to_file().unwrap();
    serde_json::from_slice(&std::fs::read(app.config.path_config()).unwrap()).unwrap()
}

fn assert_key(saved: &Value, provider: &Provider, key: Option<&str>) {
    assert!(saved[provider.key_setting()][provider.name] == json!(key), "{} key differs", provider.name);
}

fn assert_model(app: &App, saved: &Value, provider: &Provider, model: Option<&str>) {
    if !provider.model_key.is_empty() {
        assert!(app.config.get(&provider.model_setting()) == json!(model), "{} selected model differs", provider.name);
        assert!(saved[provider.model_setting()] == json!(model), "{} persisted model differs", provider.name);
    }
}

/// One combined response keeps the fixture independent of provider origins and tests model selection
/// with an earlier, valid model in the list.
fn good(path: &str) -> Vec<u8> {
    let body = if path.ends_with("/translate") {
        json!({"translations":[{"text":"ok"}]})
    } else if path.ends_with("/chat/completions") {
        json!({"choices":[{"message":{"content":"ok"}}]})
    } else if path.ends_with(":generateContent") {
        json!({"candidates":[{"content":{"parts":[{"text":"ok"}]}}]})
    } else if path.ends_with("/audio/transcriptions") {
        json!({"text":"ok"})
    } else if path.starts_with("/v1/listen") {
        json!({"results":{"channels":[{"alternatives":[{"transcript":"ok"}]}]}})
    } else if path.ends_with("/auth/key") {
        json!({"data":{"label":"fixture"}})
    } else {
        let models = ["gemini-a", "gemini-z"].map(|name| json!({
            "name": format!("models/{name}"), "supportedGenerationMethods": ["generateContent"]
        }));
        let data = ["gpt-a", "gpt-z", "whisper-a", "whisper-z", "plamo-3.0-translate"].map(|id| json!({"id": id}));
        let stt = ["nova-a", "nova-z"].map(|name| json!({"name": name, "batch": true, "languages": ["en"]}));
        json!({"models": models, "data": data, "stt": stt})
    };
    serde_json::to_vec(&body).unwrap()
}

const INVALID_401: &str = r#"{"error":{"code":"invalid_api_key"},"err_code":"INVALID_AUTH"}"#;
const PERMISSION_401: &str = r#"{"error":{"code":"ip_not_authorized"},"err_code":"INSUFFICIENT_PERMISSIONS"}"#;
const INVALID_GEMINI: &str = r#"{"error":{"details":[{"reason":"API_KEY_INVALID","domain":"googleapis.com"}]}}"#;
const BUDGET: Duration = Duration::from_secs(10);

#[test]
fn key_keep_baseline_startup_500_keeps_keys_and_models() {
    let root = crate::app::test_server(|_| (500, vec![]));
    let app = app_at(&root);
    for p in &PROVIDERS {
        p.seed(&app, 'o', p.model);
    }
    init_engines(&app, false, false, BUDGET);
    let saved = disk(&app);
    for p in &PROVIDERS {
        assert!(saved[p.key_setting()][p.name] == json!(p.key('o')), "baseline startup removed a saved key for {}", p.name);
        assert_model(&app, &saved, p, Some(p.model));
        assert!(!p.available(&app), "{}", p.name);
    }
}

#[test]
fn key_keep_startup_response_matrix() {
    for (status, body) in [
        (500, ""), (429, ""), (402, ""), (403, ""), (456, ""),
        (200, "<html>portal</html>"), (200, "{}"), (200, r#"{"data":[],"models":[],"stt":[]}"#),
        (401, INVALID_401), (401, PERMISSION_401),
        (400, INVALID_GEMINI), (400, r#"{"error":{"details":[{"reason":"API_KEY_SERVICE_BLOCKED","domain":"googleapis.com"}]}}"#),
    ] {
        let root = crate::app::test_server(move |_| (status, body.as_bytes().to_vec()));
        let app = app_at(&root);
        for p in &PROVIDERS {
            p.seed(&app, 'o', p.model);
        }
        let before_lists: Vec<_> = PROVIDERS.iter().map(|p| (!p.model_key.is_empty())
            .then(|| app.config.get(&p.list_setting()))).collect();
        init_engines(&app, false, false, BUDGET);
        let saved = disk(&app);
        for (p, before_list) in PROVIDERS.iter().zip(before_lists) {
            let invalid = match p.name {
                "Gemini_API" => status == 400 && body == INVALID_GEMINI,
                "OpenAI_API" | "OpenAI_Whisper" | "Deepgram" => status == 401 && body == INVALID_401,
                _ => status == 401,
            };
            let previous = p.key('o');
            assert!(saved[p.key_setting()][p.name] == json!((!invalid).then_some(previous)), "{} HTTP {status}", p.name);
            assert!(!p.available(&app), "{} HTTP {status}", p.name);
            // The existing invalid-key path clears models for compatible translation and ASR.
            let clears_models = invalid && (p.speech || p.name == "OpenAI_Compatible");
            assert_model(&app, &saved, p, (!clears_models).then_some(p.model));
            if let Some(list) = before_list {
                assert_eq!(app.config.get(&p.list_setting()), if clears_models { json!([]) } else { list });
            }
        }
    }
}

#[test]
fn key_keep_restart_reuses_model_after_refused_connection() {
    let reserved = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = reserved.local_addr().unwrap();
    let root = format!("http://{address}");
    drop(reserved);
    let first = app_at(&root);
    for p in &PROVIDERS {
        p.seed(&first, 'o', p.model);
    }
    init_engines(&first, false, false, BUDGET);
    let saved = disk(&first);
    for p in &PROVIDERS {
        assert_key(&saved, p, Some(&p.key('o')));
        assert_model(&first, &saved, p, Some(p.model));
        assert!(!p.available(&first), "{}", p.name);
    }

    let server = tiny_http::Server::http(address).unwrap();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let body = good(request.url());
            let _ = request.respond(tiny_http::Response::from_data(body));
        }
    });
    let second = app_at(&root);
    std::fs::copy(first.config.path_config(), second.config.path_config()).unwrap();
    second.config.load();
    init_engines(&second, false, false, BUDGET);
    let saved = disk(&second);
    for p in &PROVIDERS {
        assert!(p.available(&second), "{}", p.name);
        assert_key(&saved, p, Some(&p.key('o')));
        assert_model(&second, &saved, p, Some(p.model));
    }
}

fn candidate_server(status: Option<u16>) -> String {
    use std::io::{BufRead, BufReader, Read, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let root = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut reader = BufReader::new(&mut stream);
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                continue;
            }
            let path = line.split_whitespace().nth(1).unwrap_or("").to_owned();
            let mut old = false;
            let mut new = false;
            let mut len = 0;
            loop {
                line.clear();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some((name, value)) = line.split_once(':') {
                    if name.eq_ignore_ascii_case("authorization") || name.eq_ignore_ascii_case("x-goog-api-key") {
                        old = value.trim().ends_with("oooo");
                        new = value.trim().ends_with("nnnn");
                    } else if name.eq_ignore_ascii_case("content-length") {
                        len = value.trim().parse::<usize>().unwrap_or(0);
                    }
                }
            }
            let _ = std::io::copy(&mut reader.take(len as u64), &mut std::io::sink());
            if new && status.is_none() {
                // Drop the socket before sending anything.
                continue;
            }
            let code = if new { status.unwrap() } else if old { 200 } else { 401 };
            let body = if code == 200 { good(&path) } else { INVALID_401.as_bytes().to_vec() };
            let _ = write!(stream, "HTTP/1.1 {code} Fixture\r\nContent-Length: {}\r\nConnection: close\r\nx-should-retry: false\r\n\r\n", body.len());
            let _ = stream.write_all(&body);
        }
    });
    root
}

fn verify_previous_connection(app: &App, p: &Provider) {
    let text = if let Some(engine) = p.llm {
        app.model.translator.read().unwrap().llm_client(engine).unwrap()
            .translate("input", "en", "ja", "").unwrap_or_default()
    } else if p.speech {
        let saved_key = app.config.get(p.key_setting())[p.name].as_str().unwrap_or_default().to_owned();
        let languages = Languages::new(json!({}));
        let model = app.config.get_str(&p.model_setting());
        let result = if p.name == "Deepgram" {
            Deepgram { http: app.model.http.clone(), api_key: saved_key, model, model_languages: vec!["en".into()] }
                .transcribe(&languages, &[], "English", "United States", false)
        } else {
            WhisperApi { http: app.model.http.clone(), api_key: saved_key,
                base_url: app.config.get_str("TRANSCRIPTION_CUSTOM_URL"), model, engine_name: p.name.into(),
                minimal_request: false, takes_language: false }
                .transcribe(&languages, &[], "English", "United States", -1.0, 0.6, false)
        };
        result.map(|(text, _, _)| text).unwrap_or_default()
    } else {
        match app.model.translator.read().unwrap().translate(p.name, "", "Japanese", "English", "United States", "input", &[], "") {
            Translation::Text(text) => text,
            _ => String::new(),
        }
    };
    assert_eq!(text, "ok", "{}", p.name);
}

#[test]
fn key_keep_baseline_save_401_keeps_previous_connection() {
    let app = app_at(&candidate_server(Some(401)));
    for p in &PROVIDERS {
        p.seed(&app, 'o', p.model);
    }
    init_engines(&app, false, false, BUDGET);
    for p in &PROVIDERS {
        assert!(p.available(&app), "fixture did not initialize {}", p.name);
    }
    // Verify the rejected response and capture on-disk changes before asserting.
    let mut changed = Vec::new();
    let mut replies = Vec::new();
    for p in &PROVIDERS {
        let reply = (p.save)(&app, Some(json!(p.key('n')))).unwrap();
        let saved = disk(&app);
        assert_eq!(reply.status, 400, "{}", p.name);
        if saved[p.key_setting()][p.name] != json!(p.key('o')) {
            changed.push(p.name);
        }
        if reply.result["data"] != json!(p.key('o')) {
            replies.push(p.name);
        }
    }
    assert!(changed.is_empty(), "baseline rejected save changed saved settings for {changed:?}");
    assert!(replies.is_empty(), "previous key reply differs for {replies:?}");
    for p in &PROVIDERS {
        verify_previous_connection(&app, p);
    }
}

#[test]
fn key_keep_save_failures_and_explicit_delete() {
    for status in [Some(500), None] {
        let app = app_at(&candidate_server(status));
        for p in &PROVIDERS {
            p.seed(&app, 'o', p.model);
        }
        init_engines(&app, false, false, BUDGET);
        for p in &PROVIDERS {
            assert!(p.available(&app), "fixture did not initialize {}", p.name);
        }
        for p in &PROVIDERS {
            let candidate = p.key('n');
            for failed_key in [" ", &candidate] {
                let before = (!p.model_key.is_empty()).then(|| app.config.get(&p.list_setting()));
                let reply = (p.save)(&app, Some(json!(failed_key))).unwrap();
                assert_eq!(reply.status, 400, "{}", p.name);
                assert!(reply.result["error_code"].is_string(), "{}", p.name);
                assert!(reply.result["data"] == json!(p.key('o')), "{} previous key reply", p.name);
                let saved = disk(&app);
                assert_key(&saved, p, Some(&p.key('o')));
                assert_model(&app, &saved, p, Some(p.model));
                if let Some(list) = before {
                    assert_eq!(app.config.get(&p.list_setting()), list);
                }
                assert!(p.available(&app), "{}", p.name);
                verify_previous_connection(&app, p);
            }
            assert_eq!((p.delete)(&app, None).unwrap().status, 200);
            let saved = disk(&app);
            assert_key(&saved, p, None);
            assert_model(&app, &saved, p, None);
            assert!(!p.available(&app), "{}", p.name);
        }
    }
}

#[test]
fn key_keep_late_rejection_cannot_clear_edited_settings() {
    let done = Arc::new(AtomicBool::new(false));
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let root = format!("http://{}", server.server_addr().to_ip().unwrap());
    let completed = done.clone();
    let (release, delayed) = std::sync::mpsc::channel();
    let (seen, contacted) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut requests = Vec::new();
        // Collect the eleven requests without replying to any of them.
        for request in server.incoming_requests().take(11) {
            requests.push(request);
        }
        let _ = seen.send(());
        let _ = delayed.recv_timeout(Duration::from_secs(8));
        for request in requests {
            let _ = request.respond(tiny_http::Response::from_data(INVALID_401).with_status_code(401));
        }
        completed.store(true, Ordering::SeqCst);
    });
    let app = app_at(&root);
    app.config.put("SELECTABLE_TRANSLATION_ENGINE_LIST", json!(PROVIDERS[..7].iter().map(|p| p.name).collect::<Vec<_>>()));
    for p in &PROVIDERS {
        p.seed(&app, 'o', p.model);
    }
    let started = Instant::now();
    init_engines(&app, false, false, Duration::from_secs(2));
    assert!(started.elapsed() < Duration::from_secs(4));
    assert!(contacted.recv_timeout(Duration::from_secs(1)).is_ok(), "some mock requests never arrived");
    assert!(app.model.translator.try_write().is_ok(), "DeepL probe holds the translator lock");
    assert!(!done.load(Ordering::SeqCst));
    let saved = disk(&app);
    for p in &PROVIDERS {
        assert!(!p.available(&app), "{}", p.name);
        assert_key(&saved, p, Some(&p.key('o')));
        assert_model(&app, &saved, p, Some(p.model));
    }

    for p in &PROVIDERS {
        p.seed(&app, 'n', if p.model.is_empty() { "" } else { "later-model" });
    }
    let url = format!("{root}/later");
    app.config.set("OPENAI_COMPATIBLE_URL", json!(url)).unwrap();
    app.config.set("TRANSCRIPTION_CUSTOM_URL", json!(url)).unwrap();
    let new_engines = json!({"1":"OpenAI_Compatible","2":"CTranslate2","3":"CTranslate2"});
    app.config.put("SELECTED_TRANSLATION_ENGINES", new_engines.clone());
    let _ = release.send(());
    let wait = Instant::now() + Duration::from_secs(2);
    while !done.load(Ordering::SeqCst) && Instant::now() < wait {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(done.load(Ordering::SeqCst));
    let saved = disk(&app);
    assert_eq!(saved["OPENAI_COMPATIBLE_URL"], url);
    assert_eq!(saved["TRANSCRIPTION_CUSTOM_URL"], url);
    assert_eq!(saved["SELECTED_TRANSLATION_ENGINES"], new_engines);
    for p in &PROVIDERS {
        assert_key(&saved, p, Some(&p.key('n')));
        assert_model(&app, &saved, p, Some("later-model"));
    }
}

/// Each configured provider can stall independently. Delay its first reply, so the
/// baseline can finish if DeepL times out and retries the request.
fn timing_server(stall: bool) -> String {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let root = format!("http://{}", server.server_addr().to_ip().unwrap());
    std::thread::spawn(move || {
        let mut seen = std::collections::HashSet::new();
        for request in server.incoming_requests() {
            let path = request.url().to_owned();
            let delay = stall && matches!(path.as_str(), "/compatible/models" | "/v2/translate")
                && seen.insert(path.clone());
            std::thread::spawn(move || {
                if delay {
                    std::thread::sleep(Duration::from_secs(12));
                }
                let _ = request.respond(tiny_http::Response::from_data(good(&path)));
            });
        }
    });
    root
}

#[test]
#[ignore = "manual before/after timing"]
fn key_keep_timing() {
    for label in ["ready", "refused", "stalled"] {
        for with_deepl in [false, true] {
            let root = if label == "refused" {
                let reserved = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
                format!("http://{}", reserved.local_addr().unwrap())
            } else {
                timing_server(label == "stalled")
            };
            let app = app_at(&root);
            let compatible = &PROVIDERS[6];
            compatible.seed(&app, 'o', compatible.model);
            let deepl = &PROVIDERS[0];
            if with_deepl {
                deepl.seed(&app, 'o', deepl.model);
            }
            let started = Instant::now();
            init_engines(&app, false, false, BUDGET);
            let elapsed = started.elapsed();
            if label == "ready" {
                assert!(compatible.available(&app), "ready translation fixture did not connect");
                if with_deepl {
                    assert!(deepl.available(&app), "ready DeepL fixture did not connect");
                }
            }
            println!("{label} deepl={with_deepl} {:.3}s", elapsed.as_secs_f64());
        }
    }
}
