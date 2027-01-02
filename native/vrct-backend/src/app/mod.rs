//! The application (controller.py / model.py): the settings, the services, the endpoints' handlers
//! and the start / shutdown sequences. Handlers take the request's data and answer
//! {"status", "result"}; pushes go out through `run` (run_mapping's names).
pub mod getters;
mod audio;
mod basic;
mod engines;
mod features;
mod dictionary;
pub mod init;
mod auth_check;
mod keyboard;
mod llama;
mod local_chat_send_sound;
mod model;
mod ocr;
pub mod overlay;
mod pipeline;
mod services;
pub(crate) mod speech;
mod startup_models;
mod transcription_api;
mod transcript_repeats;
mod translation_api;
pub mod routes;

pub use model::{Model, Resources};

use crate::config::{Config, Env};
use crate::ipc::{self, Dispatcher, Reply};
use crate::{compute, devices, errors, net, websocket};
use anyhow::{anyhow, Result};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};

const WORKERS: usize = 3;

/// The whole backend. The caller says where the
/// messages go (`ipc::set_output`), then `open`s it, `request`s and, on a thread that may wait, `initialize`s it.
pub type Backend = Dispatcher<App>;

impl Backend {
    /// Takes requests from here on (those not answered during the start wait for its end). `local`:
    /// where config.json and the weights are, `resources`: the bundled data and DLLs. Once per process:
    /// its threads never end. The caller has called platform::prepare_process (the working directory,
    /// where the logs are, and the process's DPI awareness).
    pub fn open(local: PathBuf, resources: PathBuf) -> Result<Arc<Backend>> {
        let transcription_lang: Value = serde_json::from_str(include_str!("../../../data/transcription_languages.json"))?;
        let devices = devices::snapshot();
        let config = Config::new(Env {
            path_local: local,
            compute_devices: vec![compute::transcription_device(false), compute::transcription_device(true)],
            default_mic: devices.default_mic,
            default_speaker: devices.default_speaker,
            devices: Arc::new(|| devices::snapshot().lists()),
            transcription_lang: transcription_lang.clone(),
            new_token: websocket::new_auth_token,
        });
        config.load();
        let model = Model::new(net::Http::new()?, Resources { dir: resources }, transcription_lang, &config)?;
        let app = App::new(config, model);
        report_panics(&app);
        register_error_hook(&app);
        let backend = Dispatcher::new(app, routes::all_routes());
        backend.start_workers(WORKERS);
        Ok(backend)
    }

    /// The start (the downloads the user is asked about included): once, then every endpoint answers
    pub fn initialize(&self) -> Result<()> {
        init::init(&self.context)?;
        self.set_initialized();
        Ok(())
    }

    /// For a UI that was loaded again after the start: the settings as at the end of the start, then
    /// which features are on (they are off at a start, so nothing else tells them)
    pub fn resend_settings(&self) {
        let app = &*self.context;
        startup_models::open_main_window(app, || init::update_config_settings(app));
        for (feature, setting) in [("translation", "ENABLE_TRANSLATION"), ("transcription_send", "ENABLE_TRANSCRIPTION_SEND"),
                                   ("transcription_receive", "ENABLE_TRANSCRIPTION_RECEIVE"), ("ocr_capture", "ENABLE_OCR_CAPTURE"),
                                   ("check_mic_threshold", "ENABLE_CHECK_ENERGY_SEND"),
                                   ("check_speaker_threshold", "ENABLE_CHECK_ENERGY_RECEIVE")] {
            ipc::print_response(200, Some(&format!("/set/enable/{feature}")), &app.config.get(setting));
        }
    }
}

/// Every handler, by the snake_case of its Controller method's name
pub mod handlers {
    pub use super::audio::*;
    pub use super::basic::*;
    pub use super::engines::*;
    pub use super::features::*;
    pub use super::dictionary::{get_sudachi_dictionary, get_convert_message_to_romaji, get_convert_message_to_hiragana};
    pub use super::init::shutdown;
    pub use super::keyboard::*;
    pub use super::llama::{accept_plamo_license, get_llama_server_state, set_selected_llama_model};
    pub use super::ocr::*;
    pub use super::overlay::*;
    pub use super::speech::{get_speech_server_state, get_transcription_routes, set_mic_speech_model, set_speaker_speech_model, set_transcription_fallback_engine};
    pub use super::startup_models::{open_without_models, retry_startup_download};
    pub use super::pipeline::{send_message_box, set_enable_translation};
    pub use super::getters::*;
    pub use super::transcription_api::*;
    pub use super::translation_api::*;
}

pub struct App {
    pub config: Config,
    pub model: Model,
    /// Serializes language settings with translation candidate updates sent to the UI.
    translation_selection: Mutex<()>,
    engine_edits: auth_check::EngineEdits,
    /// The microphone and the speaker (their sessions are the lifecycle locks)
    pub audio: audio::Audio,
    /// The speech.cpp server for Japanese speech
    pub speech: speech::SpeechCpp,
    pub(crate) llama: llama::LlamaCpp,
    local_chat_send_sound: local_chat_send_sound::LocalChatSendSound,
    me: Weak<App>,
}

impl App {
    pub fn new(config: Config, model: Model) -> Arc<App> {
        let app = Arc::new_cyclic(|me| {
            let _ = model.overlay_app.set(me.clone());
            App {
                config,
                model,
                translation_selection: Mutex::new(()),
                engine_edits: auth_check::EngineEdits::default(),
                audio: audio::Audio::default(),
                speech: speech::SpeechCpp::default(),
                llama: llama::LlamaCpp::default(),
                local_chat_send_sound: Default::default(),
                me: me.clone(),
            }
        });
        dictionary::initialize(&app);
        app
    }

    /// For the threads and callbacks that outlive a request
    pub fn me(&self) -> Weak<App> {
        self.me.clone()
    }

    /// self.run(status, self.run_mapping[name], result): a name not in run_mapping fails as the
    /// KeyError did (the handler answers 500)
    pub fn run(&self, status: i64, name: &str, result: impl Into<Value>) -> Result<()> {
        let endpoint = routes::run_endpoint(name)
            .ok_or_else(|| anyhow!("KeyError: {name:?} is not in run_mapping"))?;
        ipc::print_response(status, Some(endpoint), &result.into());
        Ok(())
    }

    /// self.run_mapping.get(name, default) (the device-loss pushes)
    pub fn run_or(&self, status: i64, name: &str, default: &str, result: impl Into<Value>) {
        let endpoint = routes::run_endpoint(name).unwrap_or(default);
        ipc::print_response(status, Some(endpoint), &result.into());
    }

    /// An error response pushed to `name` (VRCTError.create_error_response then self.run)
    pub fn run_error(&self, name: &str, code: &str, data: Value) -> Result<()> {
        let reply = errors::error(code, data);
        self.run(reply.status, name, reply.result)
    }
}

/// {"status": 200, "result": config.NAME}
pub fn current(app: &App, name: &str) -> Result<Reply> {
    Ok(Reply::ok(app.config.get(name)))
}

/// The tests' App: as Backend::open makes it, with config.json in a fresh folder, the data from
/// native/data, OSC to a port on this PC (a socket the test reads) and no devices
#[cfg(test)]
pub(crate) fn test_app(osc_port: u16) -> Arc<App> {
    test_app_with(osc_port, crate::net::Http::new().unwrap())
}

/// `test_app` with its HTTP (e.g. `Http::redirected` to `test_server`)
#[cfg(test)]
pub(crate) fn test_app_with(osc_port: u16, http: crate::net::Http) -> Arc<App> {
    let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../data");
    let cpu = crate::compute::transcription_device(true);
    test_app_with_resources(osc_port, http, Resources { dir: data }, vec![cpu])
}

/// `test_app` with both local inference device choices
#[cfg(test)]
pub(crate) fn test_app_with_gpu() -> Arc<App> {
    let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../data");
    let devices = vec![
        crate::compute::transcription_device(true),
        crate::compute::transcription_device(false),
    ];
    test_app_with_resources(9, crate::net::Http::local().unwrap(), Resources { dir: data }, devices)
}

#[cfg(test)]
pub(crate) fn test_app_with_resources(osc_port: u16, http: crate::net::Http, resources: Resources, compute_devices: Vec<Value>) -> Arc<App> {
    use crate::config::{DeviceLists, Env};
    use serde_json::json;
    static RUN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = RUN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vrct-app-test-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let transcription_lang: Value = serde_json::from_str(include_str!("../../../data/transcription_languages.json")).unwrap();
    let config = Config::new(Env {
        path_local: dir,
        compute_devices,
        default_mic: ("NoHost".into(), "NoDevice".into()),
        default_speaker: "NoDevice".into(),
        devices: Arc::new(DeviceLists::default),
        transcription_lang: transcription_lang.clone(),
        new_token: || "token".into(),
    });
    config.set("OSC_PORT", json!(osc_port)).unwrap();
    let model = Model::new(http, resources, transcription_lang, &config).unwrap();
    App::new(config, model)
}

/// A local HTTP server for the tests, answering each request's path with `respond`; its root
/// (for `Http::redirected`). ponytail: it runs until the test process ends.
#[cfg(test)]
pub(crate) fn test_server(respond: impl Fn(&str) -> (u16, Vec<u8>) + Send + 'static) -> String {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let root = format!("http://{}", server.server_addr().to_ip().unwrap());
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let (status, body) = respond(request.url());
            let _ = request.respond(tiny_http::Response::from_data(body).with_status_code(status));
        }
    });
    root
}

/// Every panic goes to telemetry too, after what the process does with it
fn report_panics(app: &App) {
    let me = app.me();
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        before(info);
        if let Some(app) = me.upgrade() {
            app.model.telemetry.track_panic(info.location().map(|loc| (loc.file(), loc.line())));
        }
    }));
}

/// register_error_report_hook(model.telemetryTrackError): every error code goes to telemetry
fn register_error_hook(app: &std::sync::Arc<App>) {
    let me = app.me();
    errors::register_hook(move |code, details| {
        if let Some(app) = me.upgrade() {
            app.model.telemetry.track_error_detail(code, details);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// What a UI loaded again is told: the settings, then which features are on
    #[test]
    fn a_reloaded_ui_is_told_the_settings_and_what_is_on() {
        let backend = Dispatcher::new(test_app(9), routes::all_routes());
        backend.context.config.set("TRANSPARENCY", json!(80)).unwrap();
        backend.context.config.put("ENABLE_TRANSLATION", json!(true));
        ipc::take_printed();
        backend.resend_settings();
        let told: Vec<Value> = ipc::take_printed().into_iter().filter(|m| m["status"] == 200).collect();
        let settings = told.iter().position(|m| m["endpoint"] == "/run/initialization_complete").unwrap();
        assert_eq!(told[settings]["result"]["/get/data/transparency"], 80);
        let switches: Vec<(&str, &Value)> = told[settings + 1..].iter().map(|m| (m["endpoint"].as_str().unwrap(), &m["result"])).collect();
        assert_eq!(switches, [("/set/enable/translation", &json!(true)), ("/set/enable/transcription_send", &json!(false)),
                              ("/set/enable/transcription_receive", &json!(false)), ("/set/enable/ocr_capture", &json!(false)),
                              ("/set/enable/check_mic_threshold", &json!(false)), ("/set/enable/check_speaker_threshold", &json!(false))]);
    }

    /// Whoever closes VRCT meanwhile waits for the one shutdown that stops everything
    #[test]
    fn a_second_shutdown_waits_for_the_first() {
        let app = test_app(9);
        let transcribing = app.audio.mic.lock().unwrap(); // holds the first one
        let close = || std::thread::spawn({ let app = app.clone(); move || init::shutdown(&app, None).unwrap() });
        let first = close();
        while app.model.closing.try_lock().is_ok() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let second = close();
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(!first.is_finished() && !second.is_finished());
        drop(transcribing);
        first.join().unwrap();
        let began = *app.model.closing.lock().unwrap();
        second.join().unwrap();
        assert!(began.is_some() && began == *app.model.closing.lock().unwrap(), "stopped twice");
    }
}
