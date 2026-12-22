//! The selected GGUF is shared by offline translation and the online engines’ fallback.
use super::{basic::validated, engines, features::gguf_model_ok, App};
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

#[derive(Default)]
enum Phase {
    #[default]
    Stopped,
    Missing,
    Starting,
    Running(LocalServer, Http),
    Failed(&'static str),
}

impl Phase {
    fn state(&self) -> Value {
        let (state, reason) = match self {
            Self::Stopped => ("stopped", None),
            Self::Missing => ("unavailable", Some("model_missing")),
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
                let reply = errors::error_response("TRANSLATION_LLAMA_UNAVAILABLE", Value::Null, Some(json!({"reason": reason})), None);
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
    /// Serializes model/device changes and enabling translation, including CT2 loads.
    selection: Mutex<()>,
    /// Serializes loading across model/device changes. Translation never acquires this lock.
    start: Mutex<Box<StartFn>>,
}

impl Default for LlamaCpp {
    fn default() -> Self {
        Self { inner: Mutex::default(), ready: Condvar::new(), selection: Mutex::new(()), start: Mutex::new(Box::new(start_llama_server)) }
    }
}

/// The device of a local server (llama.cpp from the translation device, speech.cpp from the transcription
/// device): "cpu" only when a GPU could have been chosen and the CPU was. The list holds the GPUs CT2 can
/// use (CUDA / ROCm), so the CPU edition, Intel GPUs and unsupported Radeons list none, yet both servers
/// reach them through Vulkan: "auto" (the first GPU, else the CPU). ponytail: the first GPU, not the
/// selected one; map device_index to Vulkan if a multi-GPU machine needs it
pub(super) fn local_server_device(selected: &Value, devices: &[Value]) -> &'static str {
    if selected["device"] == "cpu" && devices.iter().any(|d| d["device"] != "cpu") { "cpu" } else { "auto" }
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
            let device = if force_cpu { "cpu" } else { local_server_device(&compute_device, &app.config.env().compute_devices) };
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
            Phase::Stopped | Phase::Missing => {
                if gguf_model_ok(app, model) {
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

    /// Called under the selection lock. A cancelled GGUF startup must release its process
    /// before CT2 can take its place in memory.
    fn prepare(&self, app: &App, turn_on: bool, mut g: MutexGuard<'_, Inner>) -> Result<()> {
        let enabled = app.config.get_bool("ENABLE_TRANSLATION");
        let active = turn_on || enabled;
        let model = weights::model(&app.config.get_str("SELECTED_LLAMA_MODEL"));
        if let Some(model) = model {
            super::pipeline::configure_ctranslate2(app, false)?;
            if active {
                self.ensure_started(&mut g, app, model);
            }
        } else {
            drop(g);
            let _finished = self.start.lock().unwrap();
            if active {
                let loaded = super::pipeline::configure_ctranslate2(app, true);
                if enabled && !matches!(loaded, Ok(true)) {
                    app.config.set("ENABLE_TRANSLATION", json!(false))?;
                    app.run(200, "enable_translation", json!(false))?;
                }
                if !loaded? { return Ok(()); }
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

    /// Model inventory and download verification can also instantiate a CT2 translator.
    pub(super) fn with_ct2_selected<T>(&self, app: &App, check: impl FnOnce() -> T) -> Option<T> {
        let _selection = self.selection.lock().unwrap();
        app.config.get_str("SELECTED_LLAMA_MODEL").is_empty().then(check)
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
        let gguf = !app.config.get_str("SELECTED_LLAMA_MODEL").is_empty();
        if gguf || key == "SELECTED_LLAMA_MODEL" {
            app.llama.prepare(app, false, g)?;
        }
    }
    Ok((reply?, changed))
}

pub fn set_selected_llama_model(app: &App, data: Option<Value>) -> Result<Reply> {
    const KEY: &str = "SELECTED_LLAMA_MODEL";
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
    use std::sync::atomic::AtomicUsize;
    use std::time::{Duration, Instant};

    const HY: &str = "hy-mt3-1.8b";
    const PLAMO: &str = "plamo-3-translate-0.8b";
    const PLAMO_2B: &str = "plamo-3-translate-2b";
    const NLLB: &str = "nllb-200-distilled-600m-q4_k_m";
    const CHILD: &str = "app::llama::tests::child";

    #[test]
    fn the_cpu_edition_still_uses_the_gpu() {
        let cpu = json!({"device": "cpu"});
        let gpu = json!({"device": "cuda"});
        assert_eq!(local_server_device(&cpu, std::slice::from_ref(&cpu)), "auto");
        assert_eq!(local_server_device(&cpu, &[cpu.clone(), gpu.clone()]), "cpu");
        assert_eq!(local_server_device(&gpu, &[cpu.clone(), gpu.clone()]), "auto");
    }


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
        assert_eq!(code(&app.config.get_str("CTRANSLATE2_WEIGHT_TYPE"), "Japanese", "English"), "eng_Latn");
        assert_eq!(app.llama.translate(&app, "English", "Tibetan", "hello"), Translation::Unsupported);
        assert_eq!(app.llama.translate(&app, "Tibetan", "English", "hello"), Translation::Unsupported);
        assert_eq!(state(&app)["state"], "stopped");
    }

    #[test]
    fn both_model_settings_refresh_the_public_engine_and_language_choices() {
        let app = test_app(9);
        let ct2 = app.config.get_str("CTRANSLATE2_WEIGHT_TYPE");
        let other = "m2m100_418M-ct2-int8";
        assert!(!app.config.get("SELECTABLE_TRANSLATION_ENGINE_LIST").as_array().unwrap().contains(&json!("LlamaCpp")));
        let supported = |name| app.model.is_language_supported_by_engine(&app.config, "CTranslate2", name);
        let refreshed = || {
            let pushes = crate::ipc::take_printed();
            for endpoint in ["/run/selected_translation_engines", "/run/translation_engines", "/run/selectable_language_list"] {
                assert!(pushes.iter().any(|p| p["endpoint"] == endpoint), "{endpoint}");
            }
        };
        crate::ipc::take_printed();
        set_selected_llama_model(&app, Some(json!(HY))).unwrap();
        refreshed();
        assert_eq!(engines::translation_engines(&app).unwrap(), ["CTranslate2"]);
        assert!(supported("Tibetan"));
        set_selected_llama_model(&app, Some(json!(PLAMO))).unwrap();
        refreshed();
        assert!(!supported("Tibetan"));
        super::super::basic::set_ctranslate2_weight_type(&app, Some(json!(other))).unwrap();
        refreshed();
        assert!(!supported("Tibetan"));
        set_selected_llama_model(&app, Some(json!(""))).unwrap();
        refreshed();
        assert!(engines::translation_engines(&app).unwrap().is_empty());
        app.config.put_item("SELECTABLE_CTRANSLATE2_WEIGHT_TYPE_DICT", &ct2, json!(true));
        super::super::basic::set_ctranslate2_weight_type(&app, Some(json!(ct2))).unwrap();
        refreshed();
        assert!(supported("Tibetan"));
        assert_eq!(engines::translation_engines(&app).unwrap(), ["CTranslate2"]);
    }

    #[test]
    fn offline_route_tries_ct2_once_and_respects_the_selected_language_table() {
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        let app = test_app(9);
        let offline = |target| super::super::pipeline::translate_one(&app, "CTranslate2", "English", target, "", "hello");
        let missing_ct2 = Translation::Failed("no CTranslate2 model".into());
        assert_eq!(offline("Japanese"), missing_ct2);
        assert_eq!(state(&app)["state"], "stopped");
        app.model.translator.write().unwrap().fake = Some(|engine, _, _| {
            assert_eq!(engine, "CTranslate2");
            CALLS.fetch_add(1, Ordering::SeqCst);
            Translation::Failed("CT2 failed".into())
        });
        let failed = Translation::Failed("CT2 failed".into());
        assert_eq!(offline("Japanese"), failed);
        assert_eq!(CALLS.load(Ordering::SeqCst), 1);
        set_selected_llama_model(&app, Some(json!(PLAMO))).unwrap();
        assert_eq!(offline("Japanese"), Translation::Failed("model_missing".into()));
        assert_eq!(state(&app)["reason"], "model_missing");
        assert_eq!(CALLS.load(Ordering::SeqCst), 1);
        assert_eq!(offline("Tibetan"), Translation::Unsupported);
        assert_eq!(CALLS.load(Ordering::SeqCst), 1);
        set_selected_llama_model(&app, Some(json!(""))).unwrap();
        app.model.translator.write().unwrap().fake = None;
        assert_eq!(offline("Japanese"), missing_ct2);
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
    fn enabling_gguf_prewarms_without_ct2_and_an_http_error_stays_failed() {
        let app = test_app(9);
        let _installed = Model::install_of(&app, weights::model(HY).unwrap());
        let starts = fake_server(&app, "error");
        assert_eq!(set_enable_translation(&app, None).unwrap().result, false); // CT2 weights missing
        set_selected_llama_model(&app, Some(json!(HY))).unwrap();
        app.config.set("SELECTED_TRANSLATION_ENGINES", json!({"1":"Google","2":"Google","3":"Google"})).unwrap();
        assert_eq!(set_enable_translation(&app, None).unwrap().result, true);
        wait_for(|| state(&app)["state"] == "ready"); // no utterance yet
        assert!(app.model.translator.read().unwrap().ctranslate2.is_none());
        app.model.translator.write().unwrap().fake = Some(|_, _, _| panic!("unexpected CT2 fallback"));
        assert!(matches!(translate_one(&app, "CTranslate2", "Japanese", "English", "", "こんにちは"),
                         Translation::Failed(reason) if reason.contains("503")));
        assert_eq!(set_disable_translation(&app, None).unwrap().result, false);
        assert_eq!(state(&app)["state"], "ready");
        assert_eq!(set_enable_translation(&app, None).unwrap().result, true);
        set_selected_llama_model(&app, Some(json!(""))).unwrap();
        assert_eq!(state(&app)["state"], "stopped");
        assert!(!app.config.get_bool("ENABLE_TRANSLATION")); // restoring CT2 attempted the missing weights
        assert_eq!(starts.lock().unwrap().len(), 1);
    }

    #[test]
    fn changing_selection_stops_the_server() {
        let app = test_app_with_gpu();
        let _hy = Model::install_of(&app, weights::model(HY).unwrap());
        let _plamo = Model::install_of(&app, weights::model(PLAMO).unwrap());
        let starts = fake_server(&app, "ok");
        app.config.set("ENABLE_TRANSLATION", json!(true)).unwrap();
        let devices = &app.config.env().compute_devices;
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
            set_selected_translation_compute_device(&app, Some(app.config.env().compute_devices[1].clone())).unwrap();
            assert_eq!(utterance.join().unwrap(), Translation::Failed("selection_changed".into()));
        });
        drop(app.llama.start.lock().unwrap());
        assert_eq!(state(&app), json!({"state":"stopped","reason":null}));
    }

    #[test]
    fn failed_start_does_not_try_ct2() {
        let app = test_app(9);
        set_selected_llama_model(&app, Some(json!(HY))).unwrap();
        let _installed = Model::install_of(&app, weights::model(HY).unwrap());
        *app.llama.start.lock().unwrap() = Box::new(|_, _, _, _, _| anyhow::bail!("test start failed"));
        app.model.translator.write().unwrap().fake = Some(|_, _, _| panic!("unexpected CT2 fallback"));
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
        engines::change_to_ctranslate2_process(&app).unwrap();
        assert_eq!(app.config.get("SELECTED_TRANSLATION_ENGINES")["1"], "CTranslate2");
        assert_eq!(translate_one(&app, "CTranslate2", "Japanese", "English", "", "こんにちは"), Translation::Text("hello".into()));
        assert_eq!(starts.lock().unwrap().len(), 1);
    }

    /// VRCT_LLAMA_STAGE is the staged _internal directory. VRCT_LLAMA_MODELS holds the two
    /// catalog GGUFs on the same volume as the temporary test directory (hard links avoid copies).
    #[test]
    #[ignore = "requires staged Vulkan llama-server and both GGUF models"]
    fn real_models_cpu_and_vulkan() {
        let resources = Resources { dir: PathBuf::from(std::env::var_os("VRCT_LLAMA_STAGE").unwrap()) };
        let models = PathBuf::from(std::env::var_os("VRCT_LLAMA_MODELS").unwrap());
        let rocm = crate::compute::installed_edition(&resources.dir) == "amd";
        let devices = crate::compute::device_list(rocm, &resources.dir);
        let app = test_app_with_resources(9, Http::local().unwrap(), resources, devices);
        let devices = &app.config.env().compute_devices;
        let cpu = devices.iter().find(|d| d["device"] == "cpu").unwrap();
        let gpu = devices.iter().find(|d| d["device"] != "cpu");
        if gpu.is_none() {
            println!("LLAMA_E2E CT2 has no selectable GPU; llama uses Vulkan auto for the CPU list entry");
        }
        let offline = || super::super::pipeline::translate_one(&app, "CTranslate2", "Japanese", "English", "", "今日はいい天気ですね。");
        for model in weights::catalog().iter().filter(|m| m.family == weights::Family::Llama) {
            let id = model.id.as_str();
            let dir = model.dir(&app.config.env().path_local);
            let gguf = &model.weights.files[0].path;
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::hard_link(models.join(gguf), dir.join(gguf)).unwrap();
            for device in std::iter::once(cpu).chain(gpu) {
                set_disable_translation(&app, None).unwrap();
                set_selected_llama_model(&app, Some(json!(id))).unwrap();
                assert_eq!(set_selected_translation_compute_device(&app, Some(device.clone())).unwrap().result, *device);
                let name = format!("{}->{}", device["device_name"].as_str().unwrap(), local_server_device(device, devices));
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
                // deselecting ends the server: its RAM and VRAM go back to the system
                let pid = match &app.llama.inner.lock().unwrap().phase {
                    Phase::Running(server, _) => server.pid(),
                    _ => panic!("{id}: server stopped during translation"),
                };
                let pids = || std::process::Command::new("tasklist").args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
                    .output().map(|o| String::from_utf8_lossy(&o.stdout).lines().filter(|l| l.contains("llama-server")).map(String::from).collect::<Vec<_>>())
                    .unwrap_or_default();
                let vram = || std::process::Command::new("nvidia-smi").args(["--query-gpu=memory.used", "--format=csv,noheader"])
                    .output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
                println!("LLAMA_E2E {id} {name} selected: vram={} servers={:?}", vram(), pids());
                set_selected_llama_model(&app, Some(json!(""))).unwrap();
                assert!(pids().is_empty(), "llama-server still running after deselect: {:?}", pids());
                std::thread::sleep(Duration::from_secs(1));
                println!("LLAMA_E2E {id} {name} deselected: vram={} servers={:?}", vram(), pids());
            }
        }
        app.llama.shutdown(&app);
    }
}
