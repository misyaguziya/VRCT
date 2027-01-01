//! Start-up and shutdown (Controller.init / shutdown / updateConfigSettings): the weights, every
//! engine's status, the services the settings turn on, then all /get/data/* values to the UI.
use super::auth_check::KeyCheck;
use super::engines::{translation_engines, update_transcription_engine, update_translation_engine_and_engine_list};
use super::features::{self, add_keywords, speech_weight_ok, whisper_weight_ok};
use super::{audio, routes, App};
use crate::ipc;
use crate::logs;
use crate::platform;
use crate::net::Http;
use crate::translate::deepl::DeepL;
use crate::translate::WEB_TRANSLATOR_TIMEOUT_SECONDS;
use crate::translate::llm::{select_plamo_model, Engine, LlmClient};
use anyhow::{anyhow, Result};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

const ENGINE_CHECK_BUDGET: Duration = Duration::from_secs(10);
const WEB_TRANSLATORS: [&str; 3] = ["Google", "Bing", "Papago"];
const WEB_TRANSLATOR_RETRY_DELAY: Duration = Duration::from_secs(30);
const WEB_TRANSLATOR_MAX_RETRY_DELAY: Duration = Duration::from_secs(300);

fn progress(app: &App, step: i64) -> Result<()> {
    app.run(200, "initialization_progress", json!(step))
}

/// isConnectedNetwork: www.google.com answers 200 within 3 s
fn connected_network(app: &App) -> bool {
    app.model.http.get("http://www.google.com", &[], Some(Duration::from_secs(3))).is_ok_and(|r| r.status() == 200)
}

// ------------------------------------------------------------------------------ engine checks

#[derive(Default)]
struct Found {
    status: bool,
    key_check: KeyCheck,
    deepl: Option<DeepL>,
    models: Option<Vec<String>>,
    selected: Option<String>,
    /// Deepgram: model -> its languages
    languages: Map<String, Value>,
    /// the translator's client for the engine, ready with the selected model
    client: Option<(Engine, LlmClient)>,
}

/// config.SELECTED_X_MODEL if listed, else the first (IndexError on an empty list)
fn pick(app: &App, x: &str, models: &[String]) -> Result<String> {
    let selected = app.config.get(&format!("SELECTED_{x}_MODEL"));
    if let Some(s) = selected.as_str().filter(|s| models.iter().any(|m| m == s)) {
        return Ok(s.to_string());
    }
    models.first().cloned().ok_or_else(|| anyhow!("IndexError: list index out of range"))
}

fn key_of(app: &App, setting: &str, engine: &str) -> Option<String> {
    app.config.get(setting).get(engine).and_then(Value::as_str).map(String::from)
}

const REGISTRY: [(Engine, &str); 5] = [(Engine::Plamo, "PLAMO"), (Engine::Gemini, "GEMINI"), (Engine::OpenAi, "OPENAI"),
                                       (Engine::Groq, "GROQ"), (Engine::OpenRouter, "OPENROUTER")];

fn check_translation_engine(app: &App, engine: &str, online: bool, http: Http, settings: &Path) -> Result<Found> {
    let mut f = Found::default();
    // a client with the models listed and the selected one set (models empty: no selection)
    let with_models = |f: &mut Found, engine: Engine, x: &str, mut client: LlmClient| -> Result<()> {
        let models = client.get_model_list()?;
        if models.is_empty() {
            return Ok(());
        }
        let selected = if engine == Engine::Plamo {
            select_plamo_model(&models, &app.config.get_str("SELECTED_PLAMO_MODEL")).map(str::to_owned)
        } else {
            Some(pick(app, x, &models)?)
        };
        if let Some(model) = &selected {
            f.status = client.set_model(model)?;
        }
        f.models = Some(models);
        f.selected = selected;
        client.use_http(app.model.http.clone());
        f.client = Some((engine, client));
        Ok(())
    };
    match engine {
        "CTranslate2" => f.status = !app.config.get_str("SELECTED_LLAMA_MODEL").is_empty(),
        "DeepL_API" => {
            if let Some(key) = key_of(app, "AUTH_KEYS", engine).filter(|k| !k.is_empty()) {
                match DeepL::check_key(http, &key) {
                    Ok(mut client) => {
                        client.use_http(app.model.http.clone());
                        f.deepl = Some(client);
                        f.status = true;
                        f.key_check = KeyCheck::Usable;
                    }
                    Err(error) => f.key_check = KeyCheck::from_error(engine, &error),
                }
            }
        }
        "LMStudio" => {
            let url = app.config.get("LMSTUDIO_URL");
            if let Some(url) = url.as_str() {
                let mut client = LlmClient::new(Engine::LmStudio, http, settings, Some(url))?;
                if client.set_base_url(Some(url)) {
                    with_models(&mut f, Engine::LmStudio, "LMSTUDIO", client)?;
                }
            }
        }
        "OpenAI_Compatible" => {
            let url = app.config.get_str("OPENAI_COMPATIBLE_URL");
            if let Some(key) = key_of(app, "AUTH_KEYS", engine).filter(|k| !k.is_empty()).filter(|_| !url.is_empty()) {
                let mut client = LlmClient::new(Engine::OpenAiCompatible, http, settings, Some(&url))?;
                match client.load_auth_key(&key) {
                    Ok(()) => {
                        with_models(&mut f, Engine::OpenAiCompatible, "OPENAI_COMPATIBLE", client)?;
                        if f.status {
                            f.key_check = KeyCheck::Usable;
                        }
                    }
                    Err(error) => f.key_check = KeyCheck::from_error(engine, &error),
                }
            }
        }
        "Ollama" => {
            let client = LlmClient::new(Engine::Ollama, http, settings, None)?;
            if client.authentication_check() {
                with_models(&mut f, Engine::Ollama, "OLLAMA", client)?;
            }
        }
        _ => match REGISTRY.iter().find(|(e, _)| e.key() == engine) {
            Some(&(e, x)) => {
                if let Some(key) = key_of(app, "AUTH_KEYS", engine).filter(|k| !k.is_empty()) {
                    let mut client = LlmClient::new(e, http, settings, None)?;
                    match client.load_auth_key(&key) {
                        Ok(()) => {
                            with_models(&mut f, e, x, client)?;
                            if f.models.is_some() {
                                f.key_check = KeyCheck::Usable;
                            }
                        }
                        Err(error) => f.key_check = KeyCheck::from_error(engine, &error),
                    }
                }
            }
            None => f.status = online,
        },
    }
    Ok(f)
}

fn check_transcription_engine(app: &App, engine: &str, whisper: bool, online: bool, http: &Http) -> Result<Found> {
    let mut f = Found::default();
    let Some(api) = super::transcription_api::Api::for_engine(engine) else {
        f.status = if engine == "Whisper" { whisper } else { online };
        return Ok(f);
    };
    let url = super::transcription_api::base_url(app, api);
    if let Some(key) = key_of(app, "TRANSCRIPTION_AUTH_KEYS", engine).filter(|k| !k.is_empty()) {
        if api == super::transcription_api::Api::Custom && url.is_empty() {
            return Ok(f);
        }
        match super::transcription_api::fetch_models(http, api, &key, &url) {
            Ok(models) if !models.is_empty() => {
                if api == super::transcription_api::Api::Deepgram {
                    f.languages = models.iter().map(|(name, languages)| (name.clone(), json!(languages))).collect();
                }
                let names: Vec<_> = models.into_iter().map(|(name, _)| name).collect();
                f.selected = Some(pick(app, api.x(), &names)?);
                f.models = Some(names);
                f.status = true;
                f.key_check = KeyCheck::Usable;
            }
            Ok(_) => {}
            Err(error) => f.key_check = KeyCheck::from_error(engine, &error),
        }
    }
    Ok(f)
}

type FinishedProbe = (String, bool, Found, f64, Instant);

struct CheckedEngines {
    // A busy service has no entry and is left to the edit in progress.
    revisions: HashMap<String, u64>,
    results: HashMap<String, (Found, f64)>,
}

impl CheckedEngines {
    fn new() -> Self {
        Self { revisions: HashMap::new(), results: HashMap::new() }
    }
}

fn engine_names(app: &App, list: &str) -> Vec<String> {
    app.config.get(list).as_array().into_iter().flatten()
        .filter_map(|e| e.as_str().map(String::from)).collect()
}

/// Only the caller applies results. A worker can neither change settings nor hold the translator
/// lock. Dropping the receiver discards late replies even if a request finishes during shutdown.
fn check_all(app: &App, translation: &[String], transcription: &[String], online: bool, whisper: bool,
             budget: Duration) -> (CheckedEngines, CheckedEngines) {
    let settings = app.model.translator.read().unwrap().settings_dir().to_path_buf();
    let app = app.me().upgrade().expect("startup owns the app");
    let started = Instant::now();
    let deadline = started + budget;
    let (send, receive) = mpsc::channel();
    let (mut translations, mut transcriptions) = (CheckedEngines::new(), CheckedEngines::new());
    for (engine, is_translation) in translation.iter().map(|e| (e, true)).chain(transcription.iter().map(|e| (e, false))) {
        let service = app.engine_edits.service(engine);
        let Ok(revision) = service.try_lock() else { continue };
        let revisions = if is_translation { &mut translations.revisions } else { &mut transcriptions.revisions };
        revisions.insert(engine.clone(), *revision);
        let (send, app, engine, settings) = (send.clone(), Arc::clone(&app), engine.clone(), settings.clone());
        std::thread::spawn(move || {
            let now = Instant::now();
            let http = app.model.http.until(deadline);
            let result = if is_translation {
                check_translation_engine(&app, &engine, online, http, &settings)
            } else {
                check_transcription_engine(&app, &engine, whisper, online, &http)
            };
            let found = result.unwrap_or_else(|_| {
                ipc::log(format!("Unable to check {engine}"));
                Found::default()
            });
            let _ = send.send((engine, is_translation, found, now.elapsed().as_secs_f64(), Instant::now()));
        });
    }
    drop(send);
    collect_probes(receive, deadline, &mut translations, &mut transcriptions);
    (translations, transcriptions)
}

fn collect_probes(receive: mpsc::Receiver<FinishedProbe>, deadline: Instant,
                  translations: &mut CheckedEngines, transcriptions: &mut CheckedEngines) {
    while let Ok((engine, is_translation, found, elapsed, finished)) =
        receive.recv_timeout(deadline.saturating_duration_since(Instant::now()))
    {
        if finished > deadline {
            continue;
        }
        let results = if is_translation { &mut translations.results } else { &mut transcriptions.results };
        results.insert(engine, (found, elapsed));
    }
}

fn set_or_log(app: &App, name: &str, value: Value) {
    if let Err(e) = app.config.set(name, value) {
        logs::error(&format!("set {name}"), &e);
    }
}

fn clear_models(app: &App, x: &str) {
    set_or_log(app, &format!("SELECTABLE_{x}_MODEL_LIST"), json!([]));
    set_or_log(app, &format!("SELECTED_{x}_MODEL"), Value::Null);
}

fn apply_models(app: &App, x: &str, f: &Found) {
    set_or_log(app, &format!("SELECTABLE_{x}_MODEL_LIST"), json!(f.models));
    set_or_log(app, &format!("SELECTED_{x}_MODEL"), json!(f.selected));
}

fn apply_translation_engines(app: &App, engines: &[String], mut checks: CheckedEngines) {
    for engine in engines {
        let service = app.engine_edits.service(engine);
        let Ok(revision) = service.try_lock() else { continue };
        if checks.revisions.get(engine) != Some(&*revision) {
            continue;
        }
        let (mut f, elapsed) = checks.results.remove(engine).unwrap_or_default();
        let applying = Instant::now();
        ipc::log(format!("Start check {engine}"));
        if let Some(client) = f.deepl.take() {
            app.model.translator.write().unwrap().put_deepl(Some(client));
        } else if engine == "DeepL_API" && f.key_check == KeyCheck::Invalid {
            app.model.translator.write().unwrap().put_deepl(None);
        }
        if let Some((e, client)) = f.client.take() {
            let keep_client = f.status || e == Engine::Plamo;
            app.model.translator.write().unwrap().put_client(e, keep_client.then_some(client));
        }
        app.config.put_item("SELECTABLE_TRANSLATION_ENGINE_STATUS", engine, json!(f.status));
        if f.key_check == KeyCheck::Invalid {
            app.config.put_item("AUTH_KEYS", engine, Value::Null);
            app.config.request_save(false);
            ipc::log(format!("{engine} auth key is invalid"));
        } else if f.status {
            ipc::log(format!("{engine} is valid/available"));
        }
        let x = match engine.as_str() {
            "LMStudio" => Some("LMSTUDIO"),
            "OpenAI_Compatible" => Some("OPENAI_COMPATIBLE"),
            "Ollama" => Some("OLLAMA"),
            _ => None,
        };
        if let (Some(x), false) = (x, f.status) {
            if engine != "OpenAI_Compatible" || f.key_check == KeyCheck::Invalid
                || key_of(app, "AUTH_KEYS", engine).is_none_or(|k| k.is_empty())
            {
                clear_models(app, x);
            }
        }
        let x = x.or_else(|| REGISTRY.iter().find(|(e, _)| e.key() == engine).map(|(_, x)| *x));
        if let (Some(x), true, true) = (x, f.models.is_some(), f.status || engine == "Plamo_API") {
            apply_models(app, x, &f);
        }
        ipc::log(format!("{engine} check completed (check {elapsed:.2}s, apply {:.2}s)", applying.elapsed().as_secs_f64()));
    }
}

/// A failed startup check disables the web translators together. Recover them independently and
/// publish the new list without changing the current selection or languages.
fn recheck_web_translators(app: &App, pending: &mut Vec<&'static str>, mut probe: impl FnMut(&str) -> bool) -> Result<()> {
    let mut restored = Vec::new();
    pending.retain(|engine| {
        if !probe(engine) {
            return true;
        }
        restored.push(*engine);
        false
    });
    if restored.is_empty() {
        return Ok(());
    }

    let _selection = app.translation_selection.lock().unwrap();
    for engine in restored {
        app.config.put_item("SELECTABLE_TRANSLATION_ENGINE_STATUS", engine, json!(true));
        ipc::log(format!("{engine} web translation is available"));
    }
    app.run(200, "translation_engines", json!(translation_engines(app)?))
}

fn recover_web_translators(app: &App) {
    let me = app.me();
    std::thread::spawn(move || {
        let mut pending = WEB_TRANSLATORS.to_vec();
        let mut delay = WEB_TRANSLATOR_RETRY_DELAY;
        while !pending.is_empty() {
            std::thread::sleep(delay);
            let Some(app) = me.upgrade() else { return };
            if let Err(e) = recheck_web_translators(&app, &mut pending, |engine| {
                // Exercise the same provider as real translation with a fixed word and no user data.
                vrct_translator_engines::translate_text(
                    Some("Hello"), &engine.to_ascii_lowercase(), Some("en"), Some("ja"), Some(WEB_TRANSLATOR_TIMEOUT_SECONDS),
                ).is_ok_and(|text| !text.trim().is_empty())
            }) {
                logs::error("refresh web translators", &format!("{e:#}"));
            }
            delay = (delay * 2).min(WEB_TRANSLATOR_MAX_RETRY_DELAY);
        }
    });
}

fn apply_transcription_engines(app: &App, engines: &[String], mut checks: CheckedEngines) {
    for engine in engines {
        let service = app.engine_edits.service(engine);
        let Ok(revision) = service.try_lock() else { continue };
        if checks.revisions.get(engine) != Some(&*revision) {
            continue;
        }
        let (f, elapsed) = checks.results.remove(engine).unwrap_or_default();
        app.config.put_item("SELECTABLE_TRANSCRIPTION_ENGINE_STATUS", engine, json!(f.status));
        if f.key_check == KeyCheck::Invalid {
            app.config.put_item("TRANSCRIPTION_AUTH_KEYS", engine, Value::Null);
            app.config.request_save(false);
            ipc::log(format!("{engine} transcription auth key is invalid"));
        } else if f.status {
            ipc::log(format!("{engine} transcription engine is valid/available (check {elapsed:.2}s)"));
        }
        let Some(api) = super::transcription_api::Api::for_engine(engine) else { continue };
        let x = api.x();
        if !f.status && (f.key_check == KeyCheck::Invalid
            || key_of(app, "TRANSCRIPTION_AUTH_KEYS", engine).is_none_or(|k| k.is_empty()))
        {
            set_or_log(app, &format!("SELECTABLE_{x}_MODEL_LIST"), json!([]));
            if x == "DEEPGRAM" {
                set_or_log(app, "DEEPGRAM_MODEL_LANGUAGES", json!({}));
            }
            set_or_log(app, &format!("SELECTED_{x}_MODEL"), Value::Null);
        } else if f.models.is_some() {
            set_or_log(app, &format!("SELECTABLE_{x}_MODEL_LIST"), json!(f.models));
            if x == "DEEPGRAM" {
                set_or_log(app, "DEEPGRAM_MODEL_LANGUAGES", Value::Object(f.languages.clone()));
            }
            set_or_log(app, &format!("SELECTED_{x}_MODEL"), json!(f.selected));
        }
    }
}

fn init_engines(app: &App, whisper: bool, online: bool, budget: Duration) {
    let started = Instant::now();
    let translation = engine_names(app, "SELECTABLE_TRANSLATION_ENGINE_LIST");
    let transcription = engine_names(app, "SELECTABLE_TRANSCRIPTION_ENGINE_LIST");
    let (translation_results, transcription_results) = check_all(app, &translation, &transcription, online, whisper, budget);
    apply_translation_engines(app, &translation, translation_results);
    apply_transcription_engines(app, &transcription, transcription_results);
    ipc::log(format!("Engine Status Init completed ({:.2}s)", started.elapsed().as_secs_f64()));
}

/// updateDownloadedXModelWeight: the selected weight from the start-up check, the others loaded
fn update_weight_dict(app: &App, dict: &str, selected: &str, available: bool, ok: &dyn Fn(&str) -> bool) {
    let types: Vec<String> = app.config.get(dict).as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
    for t in types {
        let value = if t == selected { available } else { ok(&t) };
        app.config.put_item(dict, &t, json!(value));
    }
}

// --------------------------------------------------------------------------------------- OSC

/// The OSC events (MuteSelf, avatar change) go to the microphone's mute sync
fn start_osc(app: &App) {
    let me = app.me();
    app.model.osc.start_receive(move |event| {
        if let Some(app) = me.upgrade() {
            audio::on_osc_event(&app, event);
        }
    });
}

/// init_osc_receive_background
fn init_osc(app: &App) -> Result<()> {
    start_osc(app);
    if app.model.osc.is_osc_query_enabled() {
        features::push_osc_query(app, true, false)?;
        if app.config.get_bool("VRC_MIC_MUTE_SYNC") {
            audio::init_vrc_mic_mute_sync(app)?;
        }
    } else {
        features::sync_osc_query(app)?;
    }
    Ok(())
}

fn background(app: &App, label: &'static str, job: fn(&App) -> Result<()>) {
    let me = app.me();
    std::thread::spawn(move || {
        let Some(app) = me.upgrade() else { return };
        match job(&app) {
            Ok(()) => ipc::log(format!("[Background] {label} completed")),
            Err(e) => {
                logs::error(label, &format!("{e:#}"));
                ipc::log(format!("[Background] {label} failed"));
            }
        }
    });
}

// ------------------------------------------------------------------------------------- init

/// Controller.init
pub(super) fn init(app: &App) -> Result<()> {
    ipc::log("Start Initialization");
    features::telemetry_init(app, app.config.get_bool("ENABLE_TELEMETRY"));
    // _bootstrapModel: the overlay's callbacks tell their state at once
    super::overlay::push_initial_state(app)?;

    if !super::startup_models::prepare(app) {
        return Ok(());
    }
    // The start-up time does not include the downloads.
    let started = Instant::now();
    if !app.config.get_str("SELECTED_LLAMA_MODEL").is_empty() {
        app.llama.prepare_translation(app, false)?;
    }
    let online = connected_network(app);
    app.run(200, "connected_network", json!(online))?;
    ipc::log(format!("Connected Network: {}", if online { "True" } else { "False" }));
    progress(app, 1)?;

    let whisper = whisper_weight_ok(app, &app.config.get_str("WHISPER_WEIGHT_TYPE"));
    update_weight_dict(app, "SELECTABLE_LLAMA_WEIGHT_TYPE_DICT", "", false, &|id| {
        crate::weights::model(id).is_some_and(|m| features::gguf_model_ok(app, m))
    });
    init_engines(app, whisper, online, ENGINE_CHECK_BUDGET);
    progress(app, 2)?;

    ipc::log("Set Translation Engine");
    update_translation_engine_and_engine_list(app)?;
    ipc::log("Set Transcription Engine");
    update_weight_dict(app, "SELECTABLE_WHISPER_WEIGHT_TYPE_DICT", &app.config.get_str("WHISPER_WEIGHT_TYPE"), whisper,
                       &|t| whisper_weight_ok(app, t));
    update_transcription_engine(app, &[])?;
    // speech.cpp models: only checked, never downloaded here
    update_weight_dict(app, "SELECTABLE_SPEECH_WEIGHT_TYPE_DICT", "", false, &|t| speech_weight_ok(app, t));

    progress(app, 3)?;

    ipc::log("Set Word Filter");
    add_keywords(app);

    ipc::log("Check Software Updated (Background)");
    background(app, "Software update check", features::check_software_updated);

    ipc::log("Init Logger");
    if app.config.get_bool("LOGGER_FEATURE") {
        features::start_logger(app)?;
    }
    progress(app, 4)?;

    ipc::log("Init OSC Receive (Background)");
    background(app, "OSC Receive initialization", init_osc);

    ipc::log("Init Device Manager");
    audio::init_devices(app)?;

    ipc::log("Init Overlay");
    super::overlay::sync_overlay_running(app)?;

    ipc::log("Init WebSocket Server");
    init_servers(app)?;

    ipc::log("Revalidate Selected Models");
    app.config.revalidate_selected_models();

    ipc::log("Update settings");
    super::startup_models::open_main_window(app, || update_config_settings(app));
    app.model.telemetry.record_startup(started.elapsed());
    ipc::log(format!("End Initialization ({:.2}s)", started.elapsed().as_secs_f64()));
    if !online {
        recover_web_translators(app);
    }
    Ok(())
}

/// The WebSocket server (needed by the OBS page) and the OBS page's server, when on and their ports are free
fn init_servers(app: &App) -> Result<()> {
    let (host, ws_port) = (app.config.get_str("WEBSOCKET_HOST"), app.config.get("WEBSOCKET_PORT").as_i64().unwrap_or(-1));
    let servers = &app.model.servers;
    if app.config.get_bool("OBS_BROWSER_SOURCE") && app.config.get("WEBSOCKET_SERVER") == json!(false) {
        app.config.set("WEBSOCKET_SERVER", json!(true))?;
    }
    if app.config.get_bool("WEBSOCKET_SERVER") {
        if platform::is_available_server(&host, ws_port) {
            servers.start_websocket(&app.config, &host, ws_port);
        } else {
            app.config.set("WEBSOCKET_SERVER", json!(false))?;
            servers.stop_websocket();
            ipc::log("WebSocket server host or port is not available");
        }
    }
    ipc::log("Init OBS Browser Source Server");
    if app.config.get_bool("OBS_BROWSER_SOURCE") {
        let obs_port = app.config.get("OBS_BROWSER_SOURCE_PORT").as_i64().unwrap_or(-1);
        if !app.config.get_bool("WEBSOCKET_SERVER") {
            app.config.set("OBS_BROWSER_SOURCE", json!(false))?;
            servers.stop_obs();
            ipc::log("OBS Browser Source requires WebSocket Server");
        } else if platform::is_available_server(&host, obs_port) {
            servers.start_obs(&app.config, &host, obs_port);
        } else {
            app.config.set("OBS_BROWSER_SOURCE", json!(false))?;
            servers.stop_obs();
            ipc::log("OBS Browser Source server host or port is not available");
        }
    }
    Ok(())
}

/// updateConfigSettings: every /get/data/* (but the releases, a slow GitHub request) to the UI
/// at once; a getter that fails gives null
pub fn update_config_settings(app: &App) {
    let mut settings = Map::new();
    for (endpoint, route) in routes::all_routes() {
        // (the trigger's level is read live by its meter, not a setting)
        if !endpoint.starts_with("/get/data/") || endpoint == "/get/data/available_releases"
            || endpoint == "/get/data/keyboard_trigger_level" {
            continue;
        }
        let result = match (route.handler)(app, None) {
            Ok(reply) => reply.result,
            Err(e) => {
                logs::error(&format!("updateConfigSettings {endpoint}"), &format!("{e:#}"));
                ipc::log(format!("updateConfigSettings: failed to collect {endpoint}"));
                Value::Null
            }
        };
        settings.insert(endpoint.to_string(), result);
    }
    // A web translator may have recovered since its getter ran: its push must not be followed by the older list.
    let _selection = app.translation_selection.lock().unwrap();
    if let Ok(engines) = translation_engines(app) {
        settings.insert("/get/data/selectable_translation_engines".into(), json!(engines));
    }
    let _ = app.run(200, "initialization_complete", Value::Object(settings));
}

// ----------------------------------------------------------------------------------- shutdown

/// From the first call of `shutdown` to its return, whatever does not stop (the installer gives VRCT
/// 10 s to end)
pub const SHUTDOWN_LIMIT: Duration = Duration::from_secs(8);
// Within it: by when the settings are saved, the audio is stopped, everything else is, and the settings
// are saved again. What is late is left behind, so that it takes no time from the rest.
const SAVED_BY: Duration = Duration::from_secs(2);
const AUDIO_BY: Duration = Duration::from_secs(5);
const STOPPED_BY: Duration = Duration::from_secs(7);
const SAVED_AGAIN_BY: Duration = Duration::from_millis(7800);
/// Time allowed to finish sending telemetry during shutdown.
const SENT_BY: Duration = Duration::from_secs(2);

/// One part of the shutdown, on a thread of its own
struct Stop {
    label: &'static str,
    done: mpsc::Receiver<()>,
}

fn begin(app: &App, label: &'static str, stop: impl FnOnce(&App) + Send + 'static) -> Stop {
    let (ended, done) = mpsc::channel::<()>();
    let me = app.me();
    #[cfg(test)]
    let stuck = tests::STUCK.with(|s| s.borrow().contains(&label));
    #[cfg(test)]
    tests::BEGUN.with(|b| b.borrow_mut().push((label, Instant::now())));
    std::thread::spawn(move || {
        let _ended = ended; // dropped at the end, after a panic too
        #[cfg(test)]
        if stuck {
            std::thread::sleep(Duration::from_secs(60));
        }
        if let Some(app) = me.upgrade() {
            stop(&app);
        }
    });
    Stop { label, done }
}

/// Waits for all of them until `until`; one that is late is named in the log and left behind (the
/// process ends anyway)
fn wait_for(until: Instant, stops: impl IntoIterator<Item = Stop>) {
    for Stop { label, done } in stops {
        if done.recv_timeout(until.saturating_duration_since(Instant::now())) == Err(mpsc::RecvTimeoutError::Timeout) {
            ipc::log(format!("shutdown: {label} の停止が時間内に終わりませんでした(プロセス終了時に破棄されます)"));
        }
    }
}

/// What changed since the last save, or could not be saved then
fn save_changes(app: &App) {
    if let Err(e) = app.config.save_changes() {
        logs::error("save config", &e);
    }
}

/// Controller.shutdown (/run/shutdown, and before the process ends): config.json saved, the audio, the
/// servers and the services stopped. Returns within SHUTDOWN_LIMIT of the first call; the caller
/// then ends the process (that ends what was left behind, and the child servers with it). A call while
/// another runs waits for it. It waits, so not on the UI's thread.
pub fn shutdown(app: &App, _: Option<Value>) -> Result<ipc::Reply> {
    let called = Instant::now();
    let mut closing = app.model.closing.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(first) = *closing {
        // everything is stopped; what the UI set since is saved, and the exit is clean also when
        // telemetry began after the first call (VRCT closed as it started)
        let limit = first + SAVED_AGAIN_BY;
        let until = if called < limit { limit } else { called + SAVED_BY };
        if Instant::now() < until {
            wait_for(until, [begin(app, "settings", save_changes),
                             begin(app, "telemetry state", |a| { a.model.telemetry.begin_shutdown(); })]);
        }
        return Ok(ipc::Reply::ok(true));
    }
    *closing = Some(called);

    let (tell_telemetry, telemetry) = mpsc::channel();
    let first = [
        begin(app, "settings", save_changes),
        // a clean exit from here on (the usage saved), however the rest goes
        begin(app, "telemetry state", move |a| {
            let _ = tell_telemetry.send(a.model.telemetry.begin_shutdown());
        }),
    ];
    // sends while the rest stops
    let telemetry = begin(app, "telemetry", move |_| if let Ok(sending) = telemetry.recv() { sending.wait() });
    app.model.startup_models.close();
    // the weight downloads stop at their next chunk (their .part files are kept; not waited for)
    for cancel in app.model.downloads.lock().unwrap().values() {
        cancel.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    // their ports are free at once for a VRCT started meanwhile; what a transcription still hears is not
    // sent there, and starts neither again
    let ports = [
        begin(app, "OBS browser source server", |a| a.model.servers.stop_obs()),
        begin(app, "WebSocket server", |a| a.model.servers.close_websocket()),
    ];
    let audio = [
        // VRChat's typing indicator is not left on
        begin(app, "typing indicator", super::keyboard::indicator_off),
        begin(app, "microphone", |a| audio::shutdown(a, audio::Kind::Mic)),
        begin(app, "speaker", |a| audio::shutdown(a, audio::Kind::Speaker)),
    ];
    // nothing is recorded or sent on while a slow disk is waited for
    wait_for(called + SAVED_BY, first);
    // before the local servers: a transcription that ends now still uses them, and would start them again
    wait_for(called + AUDIO_BY, audio);
    wait_for(called + STOPPED_BY, [
        begin(app, "translation server", |a| a.llama.shutdown(a)),
        begin(app, "speech server", |a| a.speech.stop(a)),
        begin(app, "OSC receive server", |a| a.model.osc.stop_receive()),
        begin(app, "Overlay", super::overlay::shutdown),
    ].into_iter().chain(ports));
    wait_for(called + SENT_BY, [telemetry]);
    wait_for(called + SAVED_AGAIN_BY, [begin(app, "settings", save_changes)]);
    Ok(ipc::Reply::ok(true))
}

#[cfg(test)]
#[path = "key_keep_tests.rs"]
mod key_keep_tests;

#[cfg(test)]
#[path = "key_keep_review_tests.rs"]
mod key_keep_review_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_translation_recovers_per_provider_after_startup_failure() {
        let app = super::super::test_app(9);
        let before = app.config.get("SELECTED_TRANSLATION_ENGINES");
        let status = || app.config.get("SELECTABLE_TRANSLATION_ENGINE_STATUS");
        let mut pending = WEB_TRANSLATORS.to_vec();

        recheck_web_translators(&app, &mut pending, |_| false).unwrap();
        assert_eq!(pending, WEB_TRANSLATORS);
        assert_eq!(status()["Papago"], false);

        recheck_web_translators(&app, &mut pending, |engine| {
            assert!(app.translation_selection.try_lock().is_ok(), "the provider probe must run outside the selection lock");
            engine == "Papago"
        }).unwrap();
        assert_eq!(pending, ["Google", "Bing"]);
        assert_eq!(status()["Papago"], true);
        assert_eq!(status()["Google"], false);

        let mut probed = Vec::new();
        recheck_web_translators(&app, &mut pending, |engine| {
            probed.push(engine.to_owned());
            true
        }).unwrap();
        assert_eq!(probed, ["Google", "Bing"]);
        assert!(pending.is_empty());
        assert_eq!(status()["Bing"], true);
        assert_eq!(status()["DeepL_API"], false);
        assert_eq!(app.config.get("SELECTED_TRANSLATION_ENGINES"), before);
    }

    #[test]
    fn plamo_keeps_a_valid_selection_and_allows_a_new_choice_after_the_trial_ends() {
        use std::sync::{atomic::{AtomicBool, Ordering}, Arc};

        let trial = "plamo-3.0-translate-trial";
        let paid = "plamo-3.0-translate";
        let expired = Arc::new(AtomicBool::new(false));
        let trial_expired = expired.clone();
        let root = super::super::test_server(move |path| {
            if path != "/v1/models" {
                return (404, vec![]);
            }
            let mut models = vec![json!({"id": paid})];
            if !trial_expired.load(Ordering::Relaxed) {
                models.push(json!({"id": trial}));
            }
            (200, serde_json::to_vec(&json!({"data": models})).unwrap())
        });
        let app = super::super::test_app_with(9, crate::net::Http::redirected(&root).unwrap());
        let available = || app.config.get("SELECTABLE_TRANSLATION_ENGINE_STATUS")["Plamo_API"] == true;
        let selected = || app.config.get("SELECTED_PLAMO_MODEL");
        assert_eq!(super::super::translation_api::set_plamo_auth_key(&app, Some(json!("k".repeat(72)))).unwrap().status, 200);
        assert!(!available());
        assert_eq!(selected(), Value::Null);

        assert_eq!(super::super::translation_api::set_plamo_model(&app, Some(json!(trial))).unwrap().status, 200);
        assert!(available());
        assert!(app.model.is_language_supported_by_engine(&app.config, "Plamo_API", "Bengali"));
        assert!(!app.model.is_language_supported_by_engine(&app.config, "Plamo_API", "Portuguese"));
        init_engines(&app, false, false, ENGINE_CHECK_BUDGET);
        assert!(available());
        assert_eq!(selected(), trial);

        expired.store(true, Ordering::Relaxed);
        for _ in 0..2 {
            init_engines(&app, false, false, ENGINE_CHECK_BUDGET);
            assert!(!available());
            assert_eq!(selected(), Value::Null);
            assert_eq!(app.config.get("SELECTABLE_PLAMO_MODEL_LIST"), json!([paid]));
        }
        assert_eq!(super::super::translation_api::set_plamo_model(&app, Some(json!(paid))).unwrap().status, 200);
        assert!(available());
        assert_eq!(selected(), paid);
        assert_eq!(super::super::translation_api::del_plamo_auth_key(&app, None).unwrap().status, 200);
        assert_eq!(super::super::translation_api::set_plamo_model(&app, Some(json!(paid))).unwrap().status, 400);
        assert!(!available());
    }

    #[test]
    fn shutdown_with_nothing_running_saves_the_settings_at_once_and_twice_is_fine() {
        let app = super::super::test_app(9);
        unsaved(&app, 80);
        let started = Instant::now();
        assert_eq!(shutdown(&app, None).unwrap(), ipc::Reply::ok(true));
        assert!(started.elapsed() < AUDIO_BY, "{:?}", started.elapsed()); // nothing is waited for (0.2 s; a busy PC takes longer)
        let saved: Value = serde_json::from_slice(&std::fs::read(app.config.path_config()).unwrap()).unwrap();
        assert_eq!(saved["TRANSPARENCY"], json!(80));
        assert_eq!(shutdown(&app, None).unwrap(), ipc::Reply::ok(true));
        ipc::take_printed();
    }

    thread_local! {
        /// The parts that never end in a shutdown called on this thread
        pub(super) static STUCK: std::cell::RefCell<Vec<&'static str>> = const { std::cell::RefCell::new(Vec::new()) };
        /// The parts begun on this thread, and when
        pub(super) static BEGUN: std::cell::RefCell<Vec<(&'static str, Instant)>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    const PARTS: [&str; 13] = ["settings", "telemetry state", "typing indicator", "microphone", "speaker", "translation server",
                               "speech server", "OSC receive server", "OBS browser source server", "WebSocket server", "Overlay",
                               "telemetry", "none"];

    fn on_disk(path: &std::path::Path) -> Value {
        std::fs::read(path).ok().and_then(|f| serde_json::from_slice(&f).ok()).unwrap_or_default()
    }

    /// A changed setting that only the shutdown saves (no debounced save is due)
    fn unsaved(app: &App, transparency: i64) {
        app.config.request_save(true);
        app.config.put("TRANSPARENCY", json!(transparency));
    }

    /// An App whose telemetry runs (nothing is sent: no key), and its state file
    fn app_with_telemetry() -> (std::sync::Arc<App>, std::path::PathBuf) {
        let app = super::super::test_app(9);
        let state = app.config.env().path_local.join("telemetry_state.json");
        app.model.telemetry.init(true, "test", Some(&state), json!({}));
        assert_eq!(on_disk(&state)["running"], true);
        (app, state)
    }

    /// Whatever hangs, the settings and the clean exit are saved, everything else is stopped, the late
    /// one is named, and it returns in time; so does a second call made meanwhile
    #[test]
    fn shutdown_goes_on_without_what_does_not_stop() {
        let run = |stuck: Vec<&'static str>| {
            let (app, state) = app_with_telemetry();
            unsaved(&app, 80);
            STUCK.with(|s| s.replace(stuck.clone()));
            let second = std::thread::spawn({
                let app = app.clone();
                move || {
                    std::thread::sleep(Duration::from_secs(1));
                    shutdown(&app, None).unwrap();
                    Instant::now()
                }
            });
            ipc::take_printed();
            let started = Instant::now();
            assert_eq!(shutdown(&app, None).unwrap(), ipc::Reply::ok(true));
            let took = started.elapsed();
            let late: Vec<String> = ipc::take_printed().iter().filter_map(|m| m["log"].as_str())
                .filter_map(|l| Some(l.strip_prefix("shutdown: ")?.split(" の停止").next()?.to_string())).collect();
            let second = second.join().unwrap() - started;
            println!("{stuck:?}: {took:.2?}, the second call {second:.2?}, late: {late:?}");
            assert!(stuck.iter().all(|s| *s == "none" || late.iter().any(|l| l == s)), "{stuck:?}: {late:?}");
            if !stuck.contains(&"settings") {
                assert_eq!(on_disk(&app.config.path_config())["TRANSPARENCY"], json!(80), "{stuck:?}");
            }
            // stuck in the first call, the second one still tells it (unless the first took all the time)
            assert_eq!(on_disk(&state)["running"], json!(stuck.len() == PARTS.len()), "{stuck:?}");
            // in time (telemetry alone is given up at SENT_BY), and nothing else was late
            let limit = if stuck == ["telemetry"] || stuck == ["telemetry state"] { SENT_BY } else { SHUTDOWN_LIMIT };
            took < limit + Duration::from_secs(1) && second < SHUTDOWN_LIMIT + Duration::from_secs(1)
                && late.iter().all(|l| stuck.iter().any(|s| s == l) || l == "telemetry" && stuck.contains(&"telemetry state"))
        };
        // again when a busy PC gave the threads no time; a part that waits for the stuck one is late each time
        let run = |stuck: Vec<&'static str>| assert!((0..3).any(|_| run(stuck.clone())), "{stuck:?}: late three times");
        std::thread::scope(|s| {
            for part in PARTS {
                s.spawn(move || run(vec![part]));
            }
            s.spawn(move || run(PARTS.to_vec()));
        });
    }

    /// A disk that does not answer keeps nobody recording: the audio stops while the settings still wait for it
    #[test]
    fn the_audio_stops_at_once_though_the_settings_cannot_be_saved() {
        let app = super::super::test_app(9);
        STUCK.with(|s| s.replace(vec!["settings"]));
        let started = Instant::now();
        shutdown(&app, None).unwrap();
        let begun = BEGUN.with(|b| b.take());
        for part in ["microphone", "speaker", "typing indicator", "WebSocket server"] {
            let after = begun.iter().find(|(label, _)| *label == part).expect(part).1 - started;
            assert!(after < SAVED_BY / 2, "{part}: {after:?}");
        }
        ipc::take_printed();
    }

    /// Closed while a transcription does not end: the server it uses is ended all the same
    #[test]
    fn shutdown_leaves_no_server_behind_a_stuck_transcription() {
        use super::super::speech::fake;
        let app = super::super::test_app(9);
        let _model = fake::Model::install(&app);
        app.speech.set_start(fake::starter(&["ok"]).0);
        let model = crate::weights::model("haas-ja-v1.0").unwrap();
        let _ = app.speech.serve(&app, model);
        let started = Instant::now();
        let pid = loop {
            if let Some(pid) = app.speech.pid(&model.id) {
                break pid;
            }
            assert!(started.elapsed() < Duration::from_secs(30), "the server did not start");
            std::thread::sleep(Duration::from_millis(50));
        };
        assert!(platform::process_name(pid).is_some());
        let _transcribing = app.audio.mic.lock().unwrap();
        ipc::take_printed();
        shutdown(&app, None).unwrap();
        // a busy PC may need longer to end a process than the shutdown waits
        let returned = Instant::now();
        while platform::process_name(pid).is_some() {
            assert!(returned.elapsed() < Duration::from_secs(30), "the server is still there");
            std::thread::sleep(Duration::from_millis(5));
        }
        let late: Vec<String> = ipc::take_printed().iter().filter_map(|m| Some(m["log"].as_str()?.to_string())).filter(|l| l.starts_with("shutdown: ")).collect();
        println!("the server ended {:.2?} after the shutdown returned; late: {late:?}", returned.elapsed());
    }

    /// The settings are saved whatever the audio does, and once more when they changed meanwhile
    #[test]
    fn shutdown_saves_the_settings_first_and_what_changes_during_it() {
        let app = super::super::test_app(9);
        let path = app.config.path_config();
        unsaved(&app, 80);
        assert_ne!(on_disk(&path)["TRANSPARENCY"], 80);
        let mic = app.audio.mic.lock().unwrap(); // a transcription that does not end yet
        // the last save comes after AUDIO_BY while the microphone is held: before it, only the first one writes
        let started = Instant::now();
        let closing = std::thread::spawn({ let app = app.clone(); move || shutdown(&app, None).unwrap() });
        while on_disk(&path)["TRANSPARENCY"] != 80 && started.elapsed() < AUDIO_BY {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(started.elapsed() < AUDIO_BY, "not saved first");
        app.config.put("TRANSPARENCY", json!(60));
        drop(mic);
        closing.join().unwrap();
        assert_eq!(on_disk(&path)["TRANSPARENCY"], json!(60));
        // set after the shutdown: the second call (the window that closes) saves it
        app.config.put("TRANSPARENCY", json!(70));
        shutdown(&app, None).unwrap();
        assert_eq!(on_disk(&path)["TRANSPARENCY"], json!(70));
        // telemetry that began after the first call ends as a clean exit too
        let state = app.config.env().path_local.join("telemetry_state.json");
        app.model.telemetry.init(true, "test", Some(&state), json!({}));
        assert_eq!(on_disk(&state)["running"], true);
        shutdown(&app, None).unwrap();
        assert_eq!(on_disk(&state)["running"], false);
    }

    /// VRCT started again while this one still closes: what the new one saved is not written over by a call
    /// that has nothing new, nor by the save of the last change that was still due
    #[test]
    fn a_later_shutdown_saves_only_what_changed() {
        let app = super::super::test_app(9);
        let path = app.config.path_config();
        // (nothing can be read just as it is written)
        let saved = || (0..100).find_map(|_| {
            let value = on_disk(&path)["TRANSPARENCY"].as_i64();
            if value.is_none() {
                std::thread::sleep(Duration::from_millis(10));
            }
            value
        }).expect("nothing saved");
        app.config.set("TRANSPARENCY", json!(80)).unwrap(); // its save is due in 2 s
        shutdown(&app, None).unwrap();
        assert_eq!(saved(), 80);
        std::fs::write(&path, r#"{"TRANSPARENCY": 50}"#).unwrap(); // the new VRCT
        shutdown(&app, None).unwrap();
        assert_eq!(saved(), 50);
        std::thread::sleep(Duration::from_millis(2500));
        assert_eq!(saved(), 50, "the save that was due");
        // changed since: saved, and tried again when that failed
        app.config.put("TRANSPARENCY", json!(70));
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap(); // cannot be written
        shutdown(&app, None).unwrap();
        std::fs::remove_dir(&path).unwrap();
        shutdown(&app, None).unwrap();
        assert_eq!(saved(), 70);
    }

    /// Two VRCTs of one folder: what the one closed first changed stays when the other closes
    #[test]
    fn a_shutdown_with_nothing_new_keeps_what_another_vrct_saved() {
        let app = super::super::test_app(9);
        app.config.load();
        let path = app.config.path_config();
        let mut other = on_disk(&path);
        other["AUTH_KEYS"]["DeepL_API"] = json!("the other's");
        std::fs::write(&path, other.to_string()).unwrap();
        shutdown(&app, None).unwrap();
        assert_eq!(on_disk(&path)["AUTH_KEYS"]["DeepL_API"], "the other's");
    }

    /// None of the saves (the debounced one, the first and the last of a shutdown) writes over a
    /// config.json that was not read and cannot be kept; the next one after it can be keeps it.
    #[test]
    fn no_save_loses_a_config_that_was_not_read() {
        use std::os::windows::fs::OpenOptionsExt;
        const BROKEN: &str = r#"{"AUTH_KEYS": {"DeepL_API": "#;
        let app = super::super::test_app(9);
        let path = app.config.path_config();
        std::fs::write(&path, BROKEN).unwrap();
        app.config.load();
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&path).unwrap(); // others can only read it
        let intact = || std::fs::read_to_string(&path).unwrap() == BROKEN;
        app.config.set("TRANSPARENCY", json!(71)).unwrap(); // its save is due in 2 s
        std::thread::sleep(Duration::from_millis(2500));
        assert!(intact(), "the debounced save");
        shutdown(&app, None).unwrap();
        assert!(intact(), "the shutdown");
        drop(held);
        shutdown(&app, None).unwrap();
        // (a busy disk can take longer than the shutdown waits)
        assert!((0..1000).any(|_| on_disk(&path)["TRANSPARENCY"] == 71 || { std::thread::sleep(Duration::from_millis(10)); false }));
        assert_eq!(std::fs::read_to_string(path.with_file_name("config.old-1.json")).unwrap(), BROKEN);
    }

    /// The ports of the WebSocket and OBS servers are free for the next VRCT while a transcription does
    /// not end, and what it still hears neither fails, nor waits for a client, nor starts them again
    #[test]
    fn shutdown_frees_the_ports_before_a_transcription_ends() {
        let app = super::super::test_app(9);
        app.config.put("SEND_MESSAGE_TO_VRC", json!(false));
        let free = |port| std::net::TcpListener::bind(("127.0.0.1", port));
        let [ws, obs] = [free(0), free(0)].map(|l| l.unwrap().local_addr().unwrap().port());
        app.model.servers.start_websocket(&app.config, "127.0.0.1", ws.into());
        app.model.servers.start_obs(&app.config, "127.0.0.1", obs.into());
        assert!(app.model.servers.websocket_alive() && app.model.servers.obs_alive());
        let _client = std::net::TcpStream::connect(("127.0.0.1", ws)).unwrap(); // says nothing: closed after 5 s
        std::thread::sleep(Duration::from_millis(200));
        let transcribing = app.audio.mic.lock().unwrap();
        let started = Instant::now();
        let closing = std::thread::spawn({ let app = app.clone(); move || shutdown(&app, None).unwrap() });
        while (free(ws).is_err() || free(obs).is_err()) && started.elapsed() < AUDIO_BY {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(started.elapsed() < AUDIO_BY, "the ports are still taken");
        let heard = Instant::now();
        let reply = super::super::pipeline::send_message_box(&app, Some(json!({"id": "1", "message": "the last one"}))).unwrap();
        assert_eq!((reply.status, &reply.result["original"]["message"]), (200, &json!("the last one")));
        assert!(heard.elapsed() < Duration::from_secs(2), "waited {:?}", heard.elapsed());
        drop(transcribing);
        closing.join().unwrap();
        assert!(!app.model.servers.websocket_alive() && !app.model.servers.obs_alive());
        assert!(free(ws).is_ok() && free(obs).is_ok());
    }
}
