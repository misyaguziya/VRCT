//! The selected GGUF is shared by offline translation and the online engines’ fallback.
use super::{basic::validated, current, engines, features::gguf_model_ok, App};
use crate::errors;
use crate::ipc::Reply;
use crate::local_server::{start_llama_server, start_nllb_server, LocalServer, LLAMA_READY_TIMEOUT};
use crate::logs;
use crate::net::Http;
use crate::translate::{llamacpp, nllbcpp, Translation};
use crate::weights::{self, CatalogModel, Family};
use anyhow::Result;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

type StartFn = dyn Fn(&Path, &Path, &str, &Path, &dyn Fn() -> bool) -> Result<LocalServer> + Send + Sync;

const LICENSE_REQUIRED: &str = "license_required";

/// Whether the desktop app may get, select and run the model: a PLaMo model only once the user has
/// accepted its license. Models already on this PC are no exception.
pub(super) fn license_accepted(app: &App, model: &CatalogModel) -> bool {
    !model.is_plamo_licensed() || app.config.get_bool("PLAMO_LICENSE_ACCEPTED")
}

fn unavailable(reason: &str) -> Reply {
    errors::error_response("TRANSLATION_LLAMA_UNAVAILABLE", Value::Null, Some(json!({"reason": reason})), None)
}

pub(super) fn license_required() -> Reply {
    unavailable(LICENSE_REQUIRED)
}

#[derive(Default)]
enum Phase {
    #[default]
    Stopped,
    Missing,
    /// PLaMo selected without its license accepted
    Unlicensed,
    Starting,
    Running(LocalServer, Http),
    Failed(&'static str),
}

impl Phase {
    fn state(&self) -> Value {
        let (state, reason) = match self {
            Self::Stopped => ("stopped", None),
            Self::Missing => ("unavailable", Some("model_missing")),
            Self::Unlicensed => ("unavailable", Some(LICENSE_REQUIRED)),
            Self::Starting => ("starting", None),
            Self::Running(..) => ("ready", None),
            Self::Failed(reason) => ("unavailable", Some(*reason)),
        };
        json!({"state": state, "reason": reason})
    }
}

#[derive(Default)]
struct Inner {
    phase: Phase,
    restarted: bool,
    /// Cancel a pending load and ignore replies from earlier processes, even if a port was reused.
    wanted: Arc<AtomicBool>,
    closed: bool,
}

impl Inner {
    fn set(&mut self, app: &App, phase: Phase) {
        let state = phase.state();
        let changed = self.phase.state() != state;
        self.phase = phase;
        if changed {
            app.llama.ready.notify_all();
            let _ = app.run(200, "llama_server_state", state.clone());
            if let Some(reason) = state["reason"].as_str() {
                let reply = unavailable(reason);
                let _ = app.run(reply.status, "error_llama_server", reply.result);
            }
        }
    }

    fn stop(&mut self, app: &App) {
        self.wanted.store(false, Ordering::Release);
        self.restarted = false;
        self.set(app, Phase::Stopped);
    }
}

pub(crate) struct LlamaCpp {
    inner: Mutex<Inner>,
    ready: Condvar,
    /// Serializes model/device changes and enabling translation, and the server lifecycle.
    selection: Mutex<()>,
    /// Serializes loading across model/device changes. Translation never acquires this lock.
    start: Mutex<Box<StartFn>>,
}

impl Default for LlamaCpp {
    fn default() -> Self {
        Self { inner: Mutex::default(), ready: Condvar::new(), selection: Mutex::new(()), start: Mutex::new(Box::new(start_llama_server)) }
    }
}

fn local_server_device(selected: &Value) -> &'static str {
    if selected["device"] == "cpu" { "cpu" } else { "auto" }
}

impl LlamaCpp {
    fn start(&self, g: &mut Inner, app: &App, model: &'static CatalogModel) {
        g.wanted.store(false, Ordering::Release);
        let wanted = Arc::new(AtomicBool::new(true));
        g.wanted = wanted.clone();
        g.set(app, Phase::Starting);
        let weak = app.me();
        let compute_device = app.config.get("SELECTED_TRANSLATION_COMPUTE_DEVICE");
        let is_nllb = model.family == Family::NllbCpp;
        let force_cpu = is_nllb && g.restarted;
        let (thread, log_label) = if is_nllb { ("nllb-server-start", "nllb.cpp server start") }
            else { ("llama-server-start", "llama.cpp server start") };
        let spawned = std::thread::Builder::new().name(thread.into()).spawn(move || {
            let Some(app) = weak.upgrade() else { return };
            let start = app.llama.start.lock().unwrap();
            let current = || wanted.load(Ordering::Acquire);
            if !current() {
                return;
            }
            let root = &app.config.env().path_local;
            let gguf = model.dir(root).join(&model.weights.files[0].path);
            let device = if force_cpu { "cpu" } else { local_server_device(&compute_device) };
            let started = if is_nllb {
                start_nllb_server(&app.model.resources.dir.join("nllb"), &gguf, device, &root.join("logs/nllb_server.log"), &current)
            } else {
                start(&app.model.resources.llama_exe(), &gguf, device, &root.join("logs/llama_server.log"), &current)
            }.and_then(|server| Ok(Phase::Running(server, Http::local()?)));
            let mut g = app.llama.inner.lock().unwrap();
            if current() {
                match started {
                    Ok(ready) => g.set(&app, ready),
                    Err(e) => {
                        logs::error(log_label, &format!("{e:#}"));
                        g.set(&app, Phase::Failed("start_failed"));
                    }
                }
            }
        });
        if let Err(e) = spawned {
            logs::error(log_label, &e);
            g.set(app, Phase::Failed("start_failed"));
        }
    }

    fn ensure_started(&self, g: &mut Inner, app: &App, model: &'static CatalogModel) {
        if g.closed { return; }
        match &mut g.phase {
            Phase::Stopped | Phase::Missing | Phase::Unlicensed => {
                if !license_accepted(app, model) {
                    g.set(app, Phase::Unlicensed);
                } else if gguf_model_ok(app, model) {
                    self.start(g, app, model);
                } else {
                    g.set(app, Phase::Missing);
                }
            }
            Phase::Running(server, _) => {
                if !server.is_running() {
                    self.crashed(g, app, model);
                }
            }
            Phase::Starting | Phase::Failed(_) => {}
        }
    }

    fn crashed(&self, g: &mut Inner, app: &App, model: &'static CatalogModel) {
        if std::mem::replace(&mut g.restarted, true) {
            g.set(app, Phase::Failed("crashed"));
        } else {
            self.start(g, app, model);
        }
    }

    pub(super) fn translate(&self, app: &App, source: &str, target: &str, text: &str) -> Translation {
        let mut g = self.inner.lock().unwrap();
        let id = app.config.get_str("SELECTED_LLAMA_MODEL");
        let Some(model) = weights::model(&id) else { return Translation::Failed("unknown llama.cpp model".into()) };
        let is_nllb = model.family == Family::NllbCpp;
        if !is_nllb && model.prompt_style.is_none() {
            return Translation::Failed("invalid local translation model".into());
        }
        let Some((source_code, target_code)) = app.model.translator.read().unwrap().language_code("CTranslate2", &id, "", source, target) else {
            return Translation::Unsupported;
        };
        if source == target {
            return Translation::Text(text.into());
        }
        if g.closed {
            return Translation::Failed("stopped".into());
        }
        self.ensure_started(&mut g, app, model);
        let wanted = g.wanted.clone();
        if matches!(g.phase, Phase::Starting) {
            let (guard, _) = self.ready.wait_timeout_while(g, LLAMA_READY_TIMEOUT, |inner| {
                wanted.load(Ordering::Acquire) && matches!(inner.phase, Phase::Starting)
            }).unwrap();
            g = guard;
            if !wanted.load(Ordering::Acquire) {
                return Translation::Failed("selection_changed".into());
            }
        }
        let (http, url) = match &g.phase {
            Phase::Running(server, http) => (http.clone(), if is_nllb { server.origin() } else { server.base_url() }),
            Phase::Starting => return Translation::Failed("start_timeout".into()),
            Phase::Missing => return Translation::Failed("model_missing".into()),
            Phase::Unlicensed => return Translation::Failed(LICENSE_REQUIRED.into()),
            Phase::Failed(reason) => return Translation::Failed((*reason).into()),
            Phase::Stopped => return Translation::Failed("stopped".into()),
        };
        drop(g);
        let result = match model.prompt_style {
            Some(style) => llamacpp::translate(&http, &url, style, llamacpp::chinese_pair(source, target), &target_code, text),
            None => nllbcpp::translate(&http, &url, &source_code, &target_code, text),
        };
        match result {
            Ok(text) => Translation::Text(text),
            Err(e) => {
                let mut g = self.inner.lock().unwrap();
                if wanted.load(Ordering::Acquire) {
                    let lost = e.downcast_ref::<reqwest::Error>().is_some_and(|e| e.is_connect() || e.is_timeout());
                    if let Phase::Running(server, _) = &mut g.phase {
                        if lost || !server.is_running() {
                            self.crashed(&mut g, app, model);
                        }
                    }
                }
                let backend = if is_nllb { "nllb.cpp" } else { "llama.cpp" };
                Translation::Failed(format!("{backend}: {e:#}"))
            }
        }
    }

    fn prepare(&self, app: &App, turn_on: bool, mut g: MutexGuard<'_, Inner>) -> Result<()> {
        let enabled = app.config.get_bool("ENABLE_TRANSLATION");
        if turn_on && !enabled && matches!(g.phase, Phase::Unlicensed) {
            g.stop(app); // tell again why nothing is translated
        }
        if turn_on || enabled {
            if let Some(model) = weights::model(&app.config.get_str("SELECTED_LLAMA_MODEL")) {
                self.ensure_started(&mut g, app, model);
            }
        }
        if turn_on && !enabled {
            app.config.set("ENABLE_TRANSLATION", json!(true))?;
        }
        Ok(())
    }

    pub(super) fn prepare_translation(&self, app: &App, turn_on: bool) -> Result<()> {
        let _selection = self.selection.lock().unwrap();
        self.prepare(app, turn_on, self.inner.lock().unwrap())
    }

    /// The selected model was missing and is on this PC now: it starts if translation waits for it.
    pub(super) fn model_arrived(&self, app: &App, id: &str) {
        let _selection = self.selection.lock().unwrap();
        let mut g = self.inner.lock().unwrap();
        if matches!(g.phase, Phase::Missing) && app.config.get_str("SELECTED_LLAMA_MODEL") == id {
            g.stop(app);
            if let Err(e) = self.prepare(app, false, g) {
                logs::error("start the downloaded model", &format!("{e:#}"));
            }
        }
    }

    pub(super) fn shutdown(&self, app: &App) {
        let mut g = self.inner.lock().unwrap();
        g.closed = true;
        g.stop(app);
        drop(g);
        drop(self.start.lock().unwrap());
    }
}

pub fn get_llama_server_state(app: &App, _: Option<Value>) -> Result<Reply> {
    Ok(Reply::ok(app.llama.inner.lock().unwrap().phase.state()))
}

/// Serialize a setting change with server startup so pending loads of the old selection are cancelled.
pub(super) fn update_selection(app: &App, key: &str, update: impl FnOnce() -> Result<Reply>) -> Result<(Reply, bool)> {
    let _selection = app.llama.selection.lock().unwrap();
    let mut g = app.llama.inner.lock().unwrap();
    let before = app.config.get(key);
    let reply = update();
    let changed = app.config.get(key) != before;
    if changed {
        g.stop(app);
        app.llama.prepare(app, false, g)?;
    }
    Ok((reply?, changed))
}

/// The user accepted the PLaMo Community License. If it held back a model on this PC, that starts now.
pub fn accept_plamo_license(app: &App, _: Option<Value>) -> Result<Reply> {
    const KEY: &str = "PLAMO_LICENSE_ACCEPTED";
    let _selection = app.llama.selection.lock().unwrap();
    if !app.config.get_bool(KEY) {
        app.config.put(KEY, json!(true));
        // accepted only once it is in the file, else the next start asks again
        if let Err(e) = app.config.save_to_file() {
            app.config.put(KEY, json!(false));
            app.config.request_save(false); // another save may have written it meanwhile
            logs::error("save the PLaMo license acceptance", &e);
            return Ok(unavailable("license_not_saved"));
        }
    }
    let mut g = app.llama.inner.lock().unwrap();
    if matches!(g.phase, Phase::Unlicensed) {
        g.stop(app);
        if weights::model(&app.config.get_str("SELECTED_LLAMA_MODEL")).is_some_and(|m| gguf_model_ok(app, m)) {
            app.llama.prepare(app, false, g)?;
        }
    }
    current(app, KEY)
}

pub fn set_selected_llama_model(app: &App, data: Option<Value>) -> Result<Reply> {
    const KEY: &str = "SELECTED_LLAMA_MODEL";
    if data.as_ref().and_then(Value::as_str).and_then(weights::model).is_some_and(|m| !license_accepted(app, m)) {
        return Ok(license_required());
    }
    let (reply, changed) = update_selection(app, KEY, || validated(app, KEY, data.unwrap_or(Value::Null)))?;
    if changed {
        engines::offline_model_changed(app)?;
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{basic::{set_disable_translation, set_selected_translation_compute_device}, pipeline::{set_enable_translation, translate_one}, getters, speech::fake::Model, test_app, test_app_with_gpu, test_app_with_resources, Resources};
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    const HY: &str = "hy-mt3-1.8b";
    const PLAMO: &str = "plamo-3-translate-0.8b";
    const PLAMO_2B: &str = "plamo-3-translate-2b";
    const NLLB: &str = "nllb-200-distilled-600m-q4_k_m";
    const CHILD: &str = "app::llama::tests::child";


    fn state(app: &App) -> Value {
        get_llama_server_state(app, None).unwrap().result
    }

    fn wait_for(mut check: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(120);
        while !check() {
            assert!(Instant::now() < deadline, "llama.cpp did not reach the expected state");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn translate(app: &App) -> Translation {
        app.llama.translate(app, "Japanese", "English", "今日はいい天気ですね。")
    }

    #[test]
    fn settings_and_language_tables() {
        let app = test_app(9);
        accept_plamo_license(&app, None).unwrap();
        assert_eq!(getters::get_selectable_llama_models(&app, None).unwrap().result, json!([HY, PLAMO, PLAMO_2B, NLLB]));
        assert_eq!(getters::get_selected_llama_model(&app, None).unwrap().result, "");
        assert_eq!(set_selected_llama_model(&app, Some(json!(HY))).unwrap().status, 200);
        assert_eq!(set_selected_llama_model(&app, Some(json!("base"))).unwrap().status, 400);
        assert_eq!(getters::get_selectable_llama_weight_type_dict(&app, None).unwrap().result,
                   json!({HY:false, PLAMO:false, PLAMO_2B:false, NLLB:false}));
        assert_eq!(translate(&app), Translation::Failed("model_missing".into()));
        assert_eq!(state(&app), json!({"state":"unavailable","reason":"model_missing"}));
        let printed = crate::ipc::take_printed();
        assert!(printed.iter().any(|p| p["endpoint"] == "/run/llama_server_state" && p["result"] == state(&app)));
        assert!(printed.iter().any(|p| p["endpoint"] == "/run/error_llama_server"
            && p["result"]["error_code"] == "TRANSLATION_LLAMA_UNAVAILABLE"));
        let code = |id, src, dst| app.model.translator.read().unwrap().language_code("CTranslate2", id, "", src, dst).unwrap().1;
        assert_eq!(code(HY, "Japanese", "English"), "English");
        assert_eq!(code(HY, "Chinese Traditional", "Japanese"), "日语");
        assert_eq!(code(HY, "Chinese Simplified", "English"), "英语");
        assert_eq!(code(HY, "Yue Chinese", "English"), "英语");
        assert_eq!(code(HY, "Chinese Simplified", "Punjabi"), "旁遮普语");
        assert_eq!(code(PLAMO, "Punjabi", "Persian"), "fa");
        assert_eq!(code(HY, "Japanese", "Chinese Traditional"), "繁体中文");
        assert_eq!(code(PLAMO, "Japanese", "Chinese Simplified"), "zh-hans");
        assert_eq!(code(PLAMO, "English", "Chinese Traditional"), "zh-hant");
        assert_eq!(code(PLAMO_2B, "Japanese", "English"), "en");
        assert_eq!(code(PLAMO_2B, "English", "Japanese"), "ja");
        assert_eq!(code(NLLB, "Japanese", "English"), "eng_Latn");
        assert_eq!(code(NLLB, "English", "Japanese"), "jpn_Jpan");
        assert_eq!(set_selected_llama_model(&app, Some(json!(PLAMO_2B))).unwrap().status, 200);
        assert!(!app.model.is_language_supported_by_engine(&app.config, "CTranslate2", "Tibetan"));
        assert_eq!(app.llama.translate(&app, "English", "Tibetan", "hello"), Translation::Unsupported);
        assert_eq!(app.llama.translate(&app, "Tibetan", "English", "hello"), Translation::Unsupported);
        assert_eq!(state(&app)["state"], "stopped");
    }

    #[test]
    fn plamo_is_not_selected_downloaded_or_started_until_its_license_is_accepted() {
        let requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = requests.clone();
        let root = super::super::test_server(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
            (404, vec![])
        });
        let app = super::super::test_app_with(9, Http::redirected(&root).unwrap());
        let starts = fake_server(&app, "ok");
        let refused = |r: Reply| assert_eq!((r.status, &r.result["error_code"], &r.result["details"]["reason"]),
            (400, &json!("TRANSLATION_LLAMA_UNAVAILABLE"), &json!("license_required")));
        let notices = || crate::ipc::take_printed().iter()
            .filter(|p| p["endpoint"] == "/run/error_llama_server" && p["result"]["details"]["reason"] == "license_required").count();
        assert_eq!(app.config.get("PLAMO_LICENSE_ACCEPTED"), false);
        for id in [PLAMO, PLAMO_2B] {
            refused(set_selected_llama_model(&app, Some(json!(id))).unwrap());
            refused(super::super::features::download_llama_weight(&app, Some(json!(id))).unwrap());
        }
        assert_eq!(app.config.get_str("SELECTED_LLAMA_MODEL"), "");
        assert_eq!(set_selected_llama_model(&app, Some(json!(NLLB))).unwrap().status, 200);

        // the model an earlier version selected and downloaded: kept, but not run
        app.config.set("SELECTED_LLAMA_MODEL", json!(PLAMO)).unwrap();
        let _installed = Model::install_of(&app, weights::model(PLAMO).unwrap());
        app.model.translator.write().unwrap().fake = Some(|_, _, _| panic!("unexpected web engine fallback"));
        crate::ipc::take_printed();
        assert_eq!(set_enable_translation(&app, None).unwrap().result, true);
        assert_eq!(notices(), 1);
        let engines = app.config.get("SELECTED_TRANSLATION_ENGINES");
        for _ in 0..2 {
            assert_eq!(translate_one(&app, "CTranslate2", "Japanese", "English", "", "こんにちは"),
                       Translation::Failed(LICENSE_REQUIRED.into()));
        }
        assert_eq!(notices(), 0, "once, not for every utterance");
        assert_eq!(app.config.get("SELECTED_TRANSLATION_ENGINES"), engines);
        assert_eq!(app.config.get_str("SELECTED_LLAMA_MODEL"), PLAMO);
        assert_eq!(state(&app), json!({"state":"unavailable","reason":"license_required"}));
        // turning translation on once more tells it again
        set_disable_translation(&app, None).unwrap();
        crate::ipc::take_printed();
        set_enable_translation(&app, None).unwrap();
        assert_eq!(notices(), 1);
        assert!(starts.lock().unwrap().is_empty());

        // accepted: the model on this PC starts without a restart or a request
        assert_eq!(accept_plamo_license(&app, None).unwrap().result, true);
        wait_for(|| state(&app)["state"] == "ready");
        assert_eq!(translate(&app), Translation::Text("hello".into()));
        assert_eq!(requests.load(Ordering::SeqCst), 0);
        // for both sizes, and saved at once
        assert_eq!(set_selected_llama_model(&app, Some(json!(PLAMO_2B))).unwrap().status, 200);
        let saved: Value = serde_json::from_slice(&std::fs::read(app.config.path_config()).unwrap()).unwrap();
        assert_eq!(saved["PLAMO_LICENSE_ACCEPTED"], true);
        assert_eq!(super::super::features::download_llama_weight(&app, Some(json!(PLAMO_2B))).unwrap().status, 200);
        wait_for(|| requests.load(Ordering::SeqCst) > 0);
        app.llama.shutdown(&app);
    }

    #[test]
    fn a_license_acceptance_that_cannot_be_saved_is_not_one() {
        let app = test_app(9);
        app.config.hold_debounced_saves(true); // the one asked for below comes after everything this test does
        app.config.request_save(true); // no save of the set-up is left to come
        let tmp = format!("{}.tmp", app.config.path_config().display());
        std::fs::create_dir_all(&tmp).unwrap(); // the file cannot be written
        let refused = accept_plamo_license(&app, None).unwrap();
        assert_eq!((refused.status, refused.result["details"]["reason"].clone()), (400, json!("license_not_saved")));
        assert_eq!(app.config.get("PLAMO_LICENSE_ACCEPTED"), false);
        assert_eq!(set_selected_llama_model(&app, Some(json!(PLAMO))).unwrap().status, 400);
        std::fs::remove_dir(&tmp).unwrap();
        // a save of another setting that came in between does not leave it in the file
        let path = app.config.path_config();
        let saved = || std::fs::read(&path).ok().and_then(|f| serde_json::from_slice::<Value>(&f).ok()).unwrap_or_default();
        app.config.put("PLAMO_LICENSE_ACCEPTED", json!(true));
        app.config.save_changes().unwrap();
        assert_eq!(saved()["PLAMO_LICENSE_ACCEPTED"], true);
        app.config.put("PLAMO_LICENSE_ACCEPTED", json!(false));
        app.config.hold_debounced_saves(false);
        wait_for(|| saved()["PLAMO_LICENSE_ACCEPTED"] == false);
        assert_eq!(accept_plamo_license(&app, None).unwrap().result, true);
    }

    #[test]
    fn accepting_the_license_does_not_restart_another_running_model() {
        let app = test_app(9);
        let _installed = Model::install_of(&app, weights::model(HY).unwrap());
        let starts = fake_server(&app, "ok");
        set_selected_llama_model(&app, Some(json!(HY))).unwrap();
        set_enable_translation(&app, None).unwrap();
        wait_for(|| state(&app)["state"] == "ready");
        accept_plamo_license(&app, None).unwrap();
        assert_eq!(state(&app)["state"], "ready");
        assert_eq!(starts.lock().unwrap().len(), 1);
        app.llama.shutdown(&app);
    }

    #[test]
    fn child() {
        let argv: Vec<_> = std::env::args().collect();
        if !argv.iter().any(|a| a == CHILD) { return; }
        let port = &argv[argv.len() - 2];
        let server = tiny_http::Server::http(format!("127.0.0.1:{port}")).unwrap();
        for request in server.incoming_requests() {
            let completion = request.url() != "/health";
            let body = match request.url() {
                "/health" => "ok",
                "/v1/chat/completions" => r#"{"choices":[{"message":{"content":"  hello  "}}]}"#,
                "/v1/completions" => r#"{"choices":[{"text":"  hello  "}]}"#,
                path => panic!("unexpected path {path}"),
            };
            let status = if completion && argv.last().unwrap() == "error" { 503 } else { 200 };
            request.respond(tiny_http::Response::from_string(body).with_status_code(status)).unwrap();
            if completion && argv.last().unwrap() == "die" { return; }
        }
    }

    fn fake_server(app: &App, mode: &'static str) -> Arc<Mutex<Vec<String>>> {
        let devices = Arc::new(Mutex::new(Vec::new()));
        let started = devices.clone();
        *app.llama.start.lock().unwrap() = Box::new(move |_, _, device, log, _| {
            started.lock().unwrap().push(device.to_owned());
            let args = ["--exact", CHILD, "--nocapture", "--test-threads=1", "{port}", mode].map(String::from);
            LocalServer::start(&std::env::current_exe()?, &args, "/health", Duration::from_secs(30), log)
        });
        devices
    }

    #[test]
    fn a_crash_is_restarted_only_once() {
        let app = test_app(9);
        set_selected_llama_model(&app, Some(json!(HY))).unwrap();
        let _installed = Model::install_of(&app, weights::model(HY).unwrap());
        let starts = fake_server(&app, "die");
        assert_eq!(translate(&app), Translation::Text("hello".into()));
        wait_for(|| {
            translate(&app);
            state(&app)["reason"] == "crashed"
        });
        assert_eq!(translate(&app), Translation::Failed("crashed".into()));
        assert_eq!(starts.lock().unwrap().len(), 2);
        app.model.translator.write().unwrap().fake = Some(|_, _, _| Translation::Text("fallback".into()));
        assert_eq!(super::super::pipeline::translate_one(&app, "CTranslate2", "Japanese", "English", "", "こんにちは"),
                   Translation::Failed("crashed".into()));
    }

    #[test]
    fn enabling_gguf_prewarms_and_an_http_error_stays_failed() {
        let app = test_app(9);
        let _installed = Model::install_of(&app, weights::model(HY).unwrap());
        let starts = fake_server(&app, "error");
        set_selected_llama_model(&app, Some(json!(HY))).unwrap();
        app.config.set("SELECTED_TRANSLATION_ENGINES", json!({"1":"Google","2":"Google","3":"Google"})).unwrap();
        assert_eq!(set_enable_translation(&app, None).unwrap().result, true);
        wait_for(|| state(&app)["state"] == "ready"); // no utterance yet
        app.model.translator.write().unwrap().fake = Some(|_, _, _| panic!("unexpected web engine fallback"));
        assert!(matches!(translate_one(&app, "CTranslate2", "Japanese", "English", "", "こんにちは"),
                         Translation::Failed(reason) if reason.contains("503")));
        assert_eq!(set_disable_translation(&app, None).unwrap().result, false);
        assert_eq!(state(&app)["state"], "ready");
        assert_eq!(set_enable_translation(&app, None).unwrap().result, true);
        set_selected_llama_model(&app, Some(json!(NLLB))).unwrap();
        assert_eq!(state(&app)["reason"], "model_missing");
        assert!(app.config.get_bool("ENABLE_TRANSLATION"));
        assert_eq!(starts.lock().unwrap().len(), 1);
    }

    #[test]
    fn changing_selection_stops_the_server() {
        let app = test_app_with_gpu();
        accept_plamo_license(&app, None).unwrap();
        let _hy = Model::install_of(&app, weights::model(HY).unwrap());
        let _plamo = Model::install_of(&app, weights::model(PLAMO).unwrap());
        let starts = fake_server(&app, "ok");
        app.config.set("ENABLE_TRANSLATION", json!(true)).unwrap();
        let devices = &app.config.env().compute_devices;
        set_selected_translation_compute_device(&app, Some(devices[0].clone())).unwrap();
        for (model, device) in [(HY, &devices[0]), (PLAMO, &devices[0]), (PLAMO, &devices[1]), (PLAMO, &devices[0])] {
            set_selected_llama_model(&app, Some(json!(model))).unwrap();
            assert_eq!(set_selected_translation_compute_device(&app, Some(device.clone())).unwrap().result, *device);
            wait_for(|| state(&app)["state"] == "ready");
            assert_eq!(translate(&app), Translation::Text("hello".into()));
            set_selected_translation_compute_device(&app, Some(device.clone())).unwrap();
            assert_eq!(state(&app)["state"], "ready");
        }
        assert_eq!(*starts.lock().unwrap(), ["cpu", "cpu", "auto", "cpu"]);
        app.llama.shutdown(&app);
        assert_eq!(translate(&app), Translation::Failed("stopped".into()));
    }

    #[test]
    fn a_changed_selection_discards_a_pending_start() {
        let app = test_app_with_gpu();
        set_selected_llama_model(&app, Some(json!(HY))).unwrap();
        let _installed = Model::install_of(&app, weights::model(HY).unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        *app.llama.start.lock().unwrap() = Box::new(move |_, _, _, _, wanted| {
            tx.send(()).unwrap();
            wait_for(|| !wanted());
            anyhow::bail!("cancelled")
        });
        std::thread::scope(|scope| {
            let utterance = scope.spawn(|| translate(&app));
            rx.recv_timeout(Duration::from_secs(10)).unwrap();
            set_selected_translation_compute_device(&app, Some(app.config.env().compute_devices[0].clone())).unwrap();
            assert_eq!(utterance.join().unwrap(), Translation::Failed("selection_changed".into()));
        });
        drop(app.llama.start.lock().unwrap());
        assert_eq!(state(&app), json!({"state":"stopped","reason":null}));
    }

    #[test]
    fn a_failed_start_is_reported() {
        let app = test_app(9);
        set_selected_llama_model(&app, Some(json!(HY))).unwrap();
        let _installed = Model::install_of(&app, weights::model(HY).unwrap());
        *app.llama.start.lock().unwrap() = Box::new(|_, _, _, _, _| anyhow::bail!("test start failed"));
        app.model.translator.write().unwrap().fake = Some(|_, _, _| panic!("unexpected web engine fallback"));
        for _ in 0..2 {
            assert_eq!(translate_one(&app, "CTranslate2", "Japanese", "English", "", "こんにちは"),
                       Translation::Failed("start_failed".into()));
        }
    }

    #[test]
    fn online_failure_waits_for_the_starting_gguf_and_translates_the_same_utterance() {
        let app = test_app(9);
        let _installed = Model::install_of(&app, weights::model(HY).unwrap());
        let starts = fake_server(&app, "ok");
        set_selected_llama_model(&app, Some(json!(HY))).unwrap();
        app.model.translator.write().unwrap().fake = Some(|engine, _, _| {
            assert_eq!(engine, "Google");
            Translation::Failed("network".into())
        });
        // Hold the starter while the utterance falls back from Google.
        let starter = app.llama.start.lock().unwrap();
        std::thread::scope(|scope| {
            let utterance = scope.spawn(|| translate_one(&app, "Google", "Japanese", "English", "", "こんにちは"));
            wait_for(|| state(&app)["state"] == "starting");
            assert!(!utterance.is_finished());
            drop(starter);
            assert_eq!(utterance.join().unwrap(), Translation::Text("hello".into()));
        });
        app.config.set("SELECTED_TRANSLATION_ENGINES", json!({"1":"Google","2":"Google","3":"Google"})).unwrap();
        assert!(engines::change_to_offline_process(&app, "1", "Google").unwrap());
        assert_eq!(app.config.get("SELECTED_TRANSLATION_ENGINES")["1"], "CTranslate2");
        assert_eq!(translate_one(&app, "CTranslate2", "Japanese", "English", "", "こんにちは"), Translation::Text("hello".into()));
        assert_eq!(starts.lock().unwrap().len(), 1);
    }

    /// VRCT_LLAMA_STAGE is the staged _internal directory. VRCT_LLAMA_MODELS holds the llama.cpp
    /// catalog GGUFs on the same volume as the temporary test directory (hard links avoid copies).
    #[test]
    #[ignore = "requires staged Vulkan llama-server and the llama.cpp catalog GGUFs"]
    fn real_models_cpu_and_vulkan() {
        let resources = Resources { dir: PathBuf::from(std::env::var_os("VRCT_LLAMA_STAGE").unwrap()) };
        let models = PathBuf::from(std::env::var_os("VRCT_LLAMA_MODELS").unwrap());
        let devices = [crate::compute::transcription_device(true), crate::compute::transcription_device(false)];
        let app = test_app_with_resources(9, Http::local().unwrap(), resources, devices.to_vec());
        let [cpu, vulkan] = &devices;
        accept_plamo_license(&app, None).unwrap();
        let offline = || super::super::pipeline::translate_one(&app, "CTranslate2", "Japanese", "English", "", "今日はいい天気ですね。");
        for model in weights::catalog().iter().filter(|m| m.family == weights::Family::Llama) {
            let id = model.id.as_str();
            let dir = model.dir(&app.config.env().path_local);
            let gguf = &model.weights.files[0].path;
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::hard_link(models.join(gguf), dir.join(gguf)).unwrap();
            for (device, other_device) in [(cpu, vulkan), (vulkan, cpu)] {
                assert_eq!(set_selected_llama_model(&app, Some(json!(id))).unwrap().status, 200);
                assert_eq!(set_selected_translation_compute_device(&app, Some(device.clone())).unwrap().result, *device);
                let name = format!("{}->{}", device["device_name"].as_str().unwrap(), local_server_device(device));
                let start = Instant::now();
                assert_eq!(set_enable_translation(&app, None).unwrap().result, true);
                wait_for(|| {
                    let s = state(&app);
                    assert_ne!(s["state"], "unavailable", "{s}");
                    s["state"] == "ready"
                });
                let load = start.elapsed();
                println!("LLAMA_E2E {id} {name} load={load:.2?}");
                for run in 1..=3 {
                    let start = Instant::now();
                    let Translation::Text(output) = offline() else { panic!("{id}/{name} run {run}: translation failed") };
                    let elapsed = start.elapsed();
                    assert!(output.chars().any(|c| c.is_ascii_alphabetic()) && !output.contains("<|plamo:"), "{id}: {output}");
                    println!("LLAMA_E2E {id} {name} run={run} request={elapsed:.2?} {output}");
                }
                let pid = match &app.llama.inner.lock().unwrap().phase {
                    Phase::Running(server, _) => server.pid(),
                    _ => panic!("{id}: server stopped during translation"),
                };
                let server_running = || {
                    let output = std::process::Command::new("tasklist")
                        .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
                        .output()
                        .expect("run tasklist");
                    assert!(output.status.success(), "tasklist failed for PID {pid}: {}", output.status);
                    String::from_utf8_lossy(&output.stdout).lines().any(|line| line.starts_with("\"llama-server.exe\","))
                };
                let vram = || std::process::Command::new("nvidia-smi").args(["--query-gpu=memory.used", "--format=csv,noheader"])
                    .output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
                println!("LLAMA_E2E {id} {name} selected: vram={} pid={pid}", vram());
                // Disabling translation leaves the server warm. Changing the device then stops it
                // without prewarming a replacement.
                assert_eq!(set_disable_translation(&app, None).unwrap().result, false);
                assert!(server_running(), "{id}/{name}: llama-server PID {pid} missing before the device change");
                assert_eq!(set_selected_translation_compute_device(&app, Some(other_device.clone())).unwrap().result, *other_device);
                assert_eq!(state(&app)["state"], "stopped");
                assert!(!server_running(), "{id}/{name}: llama-server PID {pid} still running after the device change");
                std::thread::sleep(Duration::from_secs(1));
                println!("LLAMA_E2E {id} {name} stopped: vram={}", vram());
            }
        }
        app.llama.shutdown(&app);
    }
}
