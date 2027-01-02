use super::*;
use crate::app::{test_app_with, test_server, transcription_api, translation_api};
use std::sync::atomic::{AtomicBool, Ordering};
use tiny_http::{Response, Server};

const WAIT: Duration = Duration::from_secs(5);
const COMPATIBLE: &str = "OpenAI_Compatible";
const CUSTOM: &str = "Custom_Whisper";
const MODEL_LIST: &str = r#"{"data":[{"id":"gpt-fixture"}]}"#;
const SPEECH_LIST: &str = r#"{"data":[{"id":"whisper-fixture"}]}"#;

fn app_at(root: &str) -> Arc<App> {
    test_app_with(9, Http::redirected(root).unwrap())
}

fn set_key(app: &App, setting: &str, engine: &str, value: &str) {
    app.config.put_item(setting, engine, json!(value));
}

fn save(app: &App) -> Value {
    app.config.save_to_file().unwrap();
    serde_json::from_slice(&std::fs::read(app.config.path_config()).unwrap()).unwrap()
}

#[test]
fn key_keep_startup_retries_temporary_429() {
    let deepl = AtomicBool::new(false);
    let compatible = AtomicBool::new(false);
    let root = test_server(move |path| {
        if path == "/v2/translate" {
            if !deepl.swap(true, Ordering::Relaxed) {
                return (429, vec![]);
            }
            return (200, br#"{"translations":[{"text":"ok"}]}"#.to_vec());
        }
        if path == "/compatible/models" {
            if !compatible.swap(true, Ordering::Relaxed) {
                return (429, vec![]);
            }
            return (200, MODEL_LIST.as_bytes().to_vec());
        }
        (404, vec![])
    });
    let app = app_at(&root);
    app.config.put("SELECTABLE_TRANSLATION_ENGINE_LIST", json!(["DeepL_API", COMPATIBLE]));
    app.config.set("OPENAI_COMPATIBLE_URL", json!(format!("{root}/compatible"))).unwrap();
    set_key(&app, "AUTH_KEYS", "DeepL_API", &"o".repeat(36));
    set_key(&app, "AUTH_KEYS", COMPATIBLE, &"o".repeat(20));

    init_engines(&app, false, false, ENGINE_CHECK_BUDGET);
    let status = app.config.get("SELECTABLE_TRANSLATION_ENGINE_STATUS");
    assert_eq!(status["DeepL_API"], true);
    assert_eq!(status[COMPATIBLE], true);
    assert_eq!(save(&app)["SELECTED_OPENAI_COMPATIBLE_MODEL"], "gpt-fixture");
}

#[test]
fn key_keep_startup_does_not_wait_beyond_budget_for_retry_after() {
    let server = Server::http("127.0.0.1:0").unwrap();
    let root = format!("http://{}", server.server_addr().to_ip().unwrap());
    let fixture = std::thread::spawn(move || {
        let request = server.recv_timeout(WAIT).unwrap().expect("model check request");
        let retry = tiny_http::Header::from_bytes(&b"Retry-After"[..], &b"5"[..]).unwrap();
        request.respond(Response::empty(429).with_header(retry)).unwrap();
    });
    let http = Http::redirected(&root).unwrap().until(Instant::now() + Duration::from_secs(2));
    let reply = crate::openai::list_models(&http, &root, "fixture", WAIT);
    assert!(matches!(reply, Err(crate::openai::Error::Status(429, _))));
    fixture.join().unwrap();
}

#[test]
fn key_keep_startup_leaves_edits_made_during_confirmation() {
    let server = Server::http("127.0.0.1:0").unwrap();
    let root = format!("http://{}", server.server_addr().to_ip().unwrap());
    let app = app_at(&root);
    app.config.put("SELECTABLE_TRANSLATION_ENGINE_LIST", json!([COMPATIBLE]));
    app.config.set("OPENAI_COMPATIBLE_URL", json!(format!("{root}/compatible"))).unwrap();
    set_key(&app, "AUTH_KEYS", COMPATIBLE, &"o".repeat(20));

    let (seen, confirmed) = mpsc::channel();
    let (release, edited) = mpsc::channel();
    let fixture = std::thread::spawn(move || {
        let initial = server.recv_timeout(WAIT).unwrap().expect("startup request");
        seen.send(()).unwrap();
        let save_request = server.recv_timeout(WAIT).unwrap().expect("key edit request");
        save_request.respond(Response::from_string(MODEL_LIST)).unwrap();
        edited.recv_timeout(WAIT).unwrap();
        // Arrive while the startup receiver is still open, before its deadline.
        initial.respond(Response::empty(401)).unwrap();
    });

    let new_key = "n".repeat(20);
    std::thread::scope(|scope| {
        let startup = scope.spawn(|| init_engines(&app, false, false, ENGINE_CHECK_BUDGET));
        confirmed.recv_timeout(WAIT).unwrap();
        let reply = translation_api::set_open_ai_compatible_auth_key(&app, Some(json!(new_key))).unwrap();
        assert_eq!(reply.status, 200);
        release.send(()).unwrap();
        startup.join().unwrap();
    });
    fixture.join().unwrap();

    let saved = save(&app);
    assert!(saved["AUTH_KEYS"][COMPATIBLE] == new_key, "startup overwrote the edited key");
    assert_eq!(saved["SELECTED_OPENAI_COMPATIBLE_MODEL"], "gpt-fixture");
    assert_eq!(app.config.get("SELECTABLE_TRANSLATION_ENGINE_STATUS")[COMPATIBLE], true);
}

#[test]
fn key_keep_discards_a_decoded_rejection_queued_after_deadline() {
    let root = test_server(|_| (401, vec![]));
    let app = app_at(&root);
    app.config.set("OPENAI_COMPATIBLE_URL", json!(format!("{root}/compatible"))).unwrap();
    let previous = "o".repeat(20);
    set_key(&app, "AUTH_KEYS", COMPATIBLE, &previous);
    let engine = COMPATIBLE.to_owned();
    let settings = app.model.translator.read().unwrap().settings_dir().to_path_buf();
    let deadline = Instant::now();

    // Let the transport finish the real mock response so the collector receives a definitive
    // rejection even though its own deadline passed. No edit revision can hide a lost time check.
    let found = check_translation_engine(&app, &engine, false, app.model.http.clone(), &settings).unwrap();
    assert!(found.key_check == KeyCheck::Invalid, "fixture did not decode a definitive rejection");
    let finished = Instant::now();
    assert!(finished > deadline);
    let (sender, receiver) = mpsc::channel();
    assert!(sender.send((engine.clone(), true, found, 0.0, finished)).is_ok());
    drop(sender);
    let mut translations = CheckedEngines::new();
    translations.revisions.insert(engine.clone(), 0);
    collect_probes(receiver, deadline, &mut translations, &mut CheckedEngines::new());
    assert!(translations.results.is_empty(), "collector accepted a result stamped after its deadline");
    apply_translation_engines(&app, &[engine], translations);
    assert!(save(&app)["AUTH_KEYS"][COMPATIBLE] == previous, "late rejection deleted the key");
}

#[test]
fn key_keep_custom_whisper_url_can_change_during_key_validation() {
    let server = Server::http("127.0.0.1:0").unwrap();
    let root = format!("http://{}", server.server_addr().to_ip().unwrap());
    let app = app_at(&root);
    app.config.set("TRANSCRIPTION_CUSTOM_URL", json!(format!("{root}/old"))).unwrap();
    let previous = "o".repeat(20);
    set_key(&app, "TRANSCRIPTION_AUTH_KEYS", CUSTOM, &previous);

    let (seen, contacted) = mpsc::channel();
    let (release, changed) = mpsc::channel();
    let fixture = std::thread::spawn(move || {
        let candidate = server.recv_timeout(WAIT).unwrap().expect("key request");
        assert_eq!(candidate.url(), "/old/models");
        seen.send(()).unwrap();
        let url_request = server.recv_timeout(WAIT).unwrap().expect("URL edit must reach the server before the save returns");
        assert_eq!(url_request.url(), "/later/models");
        url_request.respond(Response::from_string(SPEECH_LIST)).unwrap();
        changed.recv_timeout(WAIT).unwrap();
        candidate.respond(Response::from_string(SPEECH_LIST)).unwrap();
    });

    let new_url = format!("{root}/later");
    std::thread::scope(|scope| {
        let pending = scope.spawn(|| transcription_api::set_custom_whisper_auth_key(&app, Some(json!("n".repeat(20)))).unwrap());
        contacted.recv_timeout(WAIT).unwrap();
        let url_reply = transcription_api::set_custom_whisper_url(&app, Some(json!(new_url))).unwrap();
        assert_eq!(url_reply.status, 200);
        release.send(()).unwrap();
        let reply = pending.join().unwrap();
        assert_eq!(reply.status, 400);
        assert!(reply.result["data"] == previous, "superseded edit returned a different key");
    });
    fixture.join().unwrap();
    let saved = save(&app);
    assert!(saved["TRANSCRIPTION_AUTH_KEYS"][CUSTOM] == previous, "superseded edit replaced the key");
    assert_eq!(saved["TRANSCRIPTION_CUSTOM_URL"], new_url);
    assert_eq!(saved["SELECTED_CUSTOM_WHISPER_MODEL"], "whisper-fixture");
}

#[test]
fn key_keep_gemini_accepts_empty_final_model_page() {
    let root = test_server(|path| {
        if path.contains("pageToken=end") {
            return (200, b"{}".to_vec());
        }
        (200, br#"{"models":[{"name":"models/gemini-fixture","supportedGenerationMethods":["generateContent"]}],"nextPageToken":"end"}"#.to_vec())
    });
    let app = app_at(&root);
    app.config.put("SELECTABLE_TRANSLATION_ENGINE_LIST", json!(["Gemini_API"]));
    set_key(&app, "AUTH_KEYS", "Gemini_API", &"o".repeat(39));
    init_engines(&app, false, false, ENGINE_CHECK_BUDGET);
    assert_eq!(app.config.get("SELECTABLE_TRANSLATION_ENGINE_STATUS")["Gemini_API"], true);
    assert_eq!(save(&app)["SELECTED_GEMINI_MODEL"], "gemini-fixture");
}
