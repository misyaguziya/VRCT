//! Local ASR server lifecycle for Whisper GGML and speech.cpp. Speech through speech.cpp is one of the models of local transcription: the engine "Whisper" (local
//! transcription) with MIC_SPEECH_MODEL / SPEAKER_SPEECH_MODEL set ("" is the Whisper weight, as
//! SELECTED_LLAMA_MODEL beside CTranslate2's weight). A side's session hears the first of its candidate
//! languages the model knows (`plan`); when it knows none, the fallback engine (TRANSCRIPTION_FALLBACK_ENGINE:
//! the local Whisper by default, an online engine only when chosen, or none) takes the side, and that is told.
//! Each model has a `speech.exe serve` of its own (a server takes one recognition model), started in
//! the background when a session that uses it starts. Until it is ready the utterances are dropped; a
//! model that is not installed, a server that cannot start or one that died twice stops the session.
//!
//! The state the UI sees (`speech_server_state`) is the servers' together: "starting" while one
//! starts, else "ready" while one runs, else "unavailable" when one failed (start_failed / crashed) or
//! a session needed a model that is not installed while no server ran (model_missing), else "stopped".
//! Beside it, `models` has the state of each model on its own: every model that has a server or that
//! a side uses. A model with a server is that server's state (Starting: "starting", Running: "ready",
//! Failed: "unavailable" with its reason). One without a server is "unavailable" / "model_missing" once
//! a session needed it and it was not installed, else "stopped". The push goes out when the aggregate or
//! any model changes.
use super::basic::validated;
use super::features::gguf_model_ok;
use super::audio::Kind;
use super::App;
use crate::asr::{ApiError, WhisperApi, SERVER_UNAVAILABLE, TIMEOUT};
use crate::errors;
use crate::ipc::{self, Reply};
use crate::local_server::{start_whisper_server, start_speech_server, LocalServer};
use crate::logs;
use crate::net::Http;
use crate::pyjson::py_str;
use crate::transcriber::SpeechServer;
use crate::weights::{self, CatalogModel};
use anyhow::Result;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, Mutex, Weak};

type Data = Option<Value>;

/// (speech.exe, the model, --device, the log) -> the server once it is ready
type StartFn = Arc<dyn Fn(&Path, &Path, &str, &Path) -> Result<LocalServer> + Send + Sync>;

struct Running {
    server: LocalServer,
    /// without the system proxy: the server is on this PC
    http: Http,
}

enum Phase {
    Starting,
    Running(Running),
    /// start_failed / crashed: not tried again until the table or the device changes
    Failed(&'static str),
}

/// The server of one model
struct Slot {
    model: &'static CatalogModel,
    /// the thread that starts the server hands it over only to the slot it was started for
    token: u64,
    /// the server was started again after a failure and has not served a request since
    restarted: bool,
    phase: Phase,
}

/// What the UI is told: the state and its reason
#[derive(Clone, Copy, PartialEq)]
struct State(&'static str, Option<&'static str>);

const STOPPED: State = State("stopped", None);

struct Inner {
    slots: Vec<Slot>,
    next_token: u64,
    whisper_sessions: usize,
    /// an utterance needed a model that is not installed while no server ran (told once; looked at
    /// again at each utterance, as the model may be downloaded)
    missing: bool,
    /// the models an utterance needed while they were not installed (their own model_missing)
    missing_models: BTreeSet<String>,
    /// the state last pushed
    told: Value,
}

impl Default for Inner {
    fn default() -> Self {
        Self { slots: vec![], next_token: 0, whisper_sessions: 0, missing: false, missing_models: BTreeSet::new(), told: state_json(STOPPED, BTreeMap::new()) }
    }
}

impl Slot {
    fn state(&self) -> State {
        match self.phase {
            Phase::Starting => State("starting", None),
            Phase::Running(_) => State("ready", None),
            Phase::Failed(reason) => State("unavailable", Some(reason)),
        }
    }
}

impl Inner {
    /// The state of every model that has a slot or that is `named` (by either table)
    fn models(&self, named: &BTreeSet<String>) -> BTreeMap<String, State> {
        let mut models: BTreeMap<String, State> = named.iter().map(|id| (id.clone(), STOPPED)).collect();
        for id in &self.missing_models {
            if let Some(m) = models.get_mut(id) {
                *m = State("unavailable", Some("model_missing"));
            }
        }
        for s in &self.slots {
            models.insert(s.model.id.clone(), s.state());
        }
        models
    }

    fn state(&self) -> State {
        let any = |f: fn(&Phase) -> bool| self.slots.iter().any(|s| f(&s.phase));
        if any(|p| matches!(p, Phase::Starting)) {
            State("starting", None)
        } else if any(|p| matches!(p, Phase::Running(_))) {
            State("ready", None)
        } else if let Some(reason) = self.slots.iter().find_map(|s| if let Phase::Failed(r) = s.phase { Some(r) } else { None }) {
            State("unavailable", Some(reason))
        } else if self.missing {
            State("unavailable", Some("model_missing"))
        } else {
            STOPPED
        }
    }
}

pub struct SpeechCpp {
    inner: Mutex<Inner>,
    start: Mutex<StartFn>,
    /// the transcription routes last pushed
    pub(super) routes_told: Mutex<Value>,
    /// the pushes (the printed lines of a test are its thread's; the server is started on another)
    #[cfg(test)]
    pushed: Mutex<Vec<(String, Value)>>,
    /// the aggregate (state, reason) `take_pushed` saw last
    #[cfg(test)]
    seen: Mutex<Value>,
}

impl Default for SpeechCpp {
    fn default() -> Self {
        Self { inner: Mutex::default(), start: Mutex::new(Arc::new(start_speech_server)), routes_told: Mutex::new(Value::Null), #[cfg(test)] pushed: Mutex::default(), #[cfg(test)] seen: Mutex::new(json!({"state": "stopped", "reason": null})) }
    }
}

/// A push to the UI
fn push(app: &App, status: i64, name: &str, result: Value) {
    #[cfg(test)]
    app.speech.pushed.lock().unwrap().push((name.to_string(), result.clone()));
    let _ = app.run(status, name, result);
}

fn state_json(state: State, models: BTreeMap<String, State>) -> Value {
    let models: Map<String, Value> = models.into_iter().map(|(id, m)| (id, json!({"state": m.0, "reason": m.1}))).collect();
    json!({"state": state.0, "reason": state.1, "models": models})
}

/// The error pushed once when speech.cpp cannot be used (the sessions that use it stop)
fn tell(app: &App, model: &str, reason: &str) {
    ipc::log(format!("local ASR is unavailable ({reason}, {model})"));
    let mut details = json!({"reason": reason, "model": model});
    if weights::model(model).is_some_and(CatalogModel::is_whisper_ggml) { details["engine"] = json!("whisper.cpp"); }
    let reply = errors::error_response("TRANSCRIPTION_SPEECH_UNAVAILABLE", Value::Null, Some(details), None);
    push(app, reply.status, "error_speech_server", reply.result);
}

impl SpeechCpp {
    /// The state, pushed when it is not the one last pushed
    fn publish(&self, g: &mut Inner, app: &App) {
        let state = Self::view(g, app);
        if state != g.told {
            g.told = state.clone();
            push(app, 200, "speech_server_state", state);
        }
    }

    fn view(g: &Inner, app: &App) -> Value {
        state_json(g.state(), g.models(&side_models(app)))
    }

    pub fn state_json(&self, app: &App) -> Value {
        Self::view(&self.inner.lock().unwrap(), app)
    }

    /// The server of `model` for one utterance: Err(None) while it is started (never waited for here,
    /// the audio thread must go on), Err(Some(reason)) when it cannot be used (model_missing,
    /// start_failed, crashed). The first need starts it.
    pub fn serve(&self, app: &App, model: &'static CatalogModel) -> Result<WhisperApi, Option<&'static str>> {
        let mut g = self.inner.lock().unwrap();
        if model.is_whisper_ggml() && model.id != app.config.get_str("WHISPER_WEIGHT_TYPE") {
            return Err(None);
        }
        let api = self.serve_locked(&mut g, app, model);
        self.publish(&mut g, app);
        api
    }

    fn serve_locked(&self, g: &mut Inner, app: &App, model: &'static CatalogModel) -> Result<WhisperApi, Option<&'static str>> {
        if let Some(slot) = g.slots.iter_mut().find(|s| s.model.id == model.id) {
            let r = match &mut slot.phase {
                Phase::Running(r) => r,
                Phase::Starting => return Err(None),
                Phase::Failed(reason) => return Err(Some(*reason)),
            };
            if r.server.is_running() {
                // the request carries the name the server knows the model by (GGUF's own), not the catalog's id
                return Ok(WhisperApi { http: r.http.clone(), api_key: String::new(), base_url: r.server.base_url(),
                                       model: model.speech_name.clone().unwrap_or_default(),
                                       engine_name: format!("{}:{}", if model.is_whisper_ggml() { "whisper.cpp" } else { "speech.cpp" }, model.id), minimal_request: true,
                                       takes_language: model.takes_language });
            }
            ipc::log(format!("local ASR server ended: {}", model.id));
            self.crashed(g, app, model);
            return Err(g.slots.iter().find(|s| s.model.id == model.id).and_then(|s| if let Phase::Failed(r) = s.phase { Some(r) } else { None }));
        }
        let installed = if model.is_whisper_ggml() { super::features::whisper_weight_ok(app, &model.id) } else { gguf_model_ok(app, model) };
        if !installed {
            if g.missing_models.insert(model.id.clone()) {
                tell(app, &model.id, "model_missing");
            }
            g.missing = g.slots.iter().all(|s| matches!(s.phase, Phase::Failed(_)));
            return Err(Some("model_missing"));
        }
        g.missing_models.remove(&model.id);
        g.missing = false;
        self.start_slot(g, app, model);
        Err(None)
    }

    pub(crate) fn current(&self, api: &WhisperApi) -> bool {
        self.inner.lock().unwrap().slots.iter().any(|s| matches!(&s.phase, Phase::Running(r) if r.server.base_url() == api.base_url))
    }

    /// What came of a request to `api`: a connection that failed or a server that does not answer (or
    /// is gone) is a crash; another failure only costs that utterance
    pub fn done(&self, app: &App, api: &WhisperApi, failure: Option<&ApiError>) {
        let mut g = self.inner.lock().unwrap();
        // a failure of an earlier server says nothing of the one running now
        let Some(slot) = g.slots.iter_mut().find(|s| matches!(&s.phase, Phase::Running(r) if r.server.base_url() == api.base_url)) else { return };
        let Some(failure) = failure else {
            slot.restarted = false;
            return;
        };
        let model = slot.model;
        let Phase::Running(r) = &mut slot.phase else { return };
        if !r.server.is_running() || *failure == SERVER_UNAVAILABLE || *failure == TIMEOUT {
            self.crashed(&mut g, app, model);
            self.publish(&mut g, app);
        }
    }

    /// The server of `model` is gone or broken: started once more, then given up
    fn crashed(&self, g: &mut Inner, app: &App, model: &'static CatalogModel) {
        let Some(slot) = g.slots.iter_mut().find(|s| s.model.id == model.id) else { return };
        if std::mem::replace(&mut slot.restarted, true) {
            slot.phase = Phase::Failed("crashed");
            tell(app, &model.id, "crashed");
        } else {
            self.start_slot(g, app, model);
        }
    }

    /// Starts the server of `model` on its own thread; a failure to start is the end of it (Failed)
    fn start_slot(&self, g: &mut Inner, app: &App, model: &'static CatalogModel) {
        let token = g.next_token;
        g.next_token += 1;
        match g.slots.iter_mut().find(|s| s.model.id == model.id) {
            Some(slot) => (slot.token, slot.phase) = (token, Phase::Starting),
            None => g.slots.push(Slot { model, token, restarted: false, phase: Phase::Starting }),
        }
        let me = app.me();
        // A child that died during GPU inference gets one fresh CPU attempt.
        let restarted = g.slots.iter().any(|s| s.model.id == model.id && s.restarted);
        let device = if restarted && model.is_whisper_ggml() { "cpu" } else { server_device(app) };
        ipc::log(format!("local ASR server of {} starting ({device}); utterances are dropped until it is ready", model.id));
        let spawned = std::thread::Builder::new().name("speech-server-start".into()).spawn(move || {
            let Some(app) = me.upgrade() else { return };
            let start = app.speech.start.lock().unwrap().clone();
            let started = (|| {
                let path = model.dir(&app.config.env().path_local).join(&model.weights.files[0].path);
                let log = app.config.env().path_local.join("logs").join(format!("speech_server_{}.log", model.id));
                let server = if model.is_whisper_ggml() {
                    let exe = app.model.resources.dir.join("whisper/whisper-server.exe");
                    let wanted = || app.speech.inner.lock().unwrap().slots.iter().any(|s| s.token == token);
                    start_whisper_server(&exe, &path, device, &log, &wanted)?
                } else {
                    start(&app.model.resources.speech_exe(), &path, device, &log)?
                };
                Ok::<_, anyhow::Error>(Running { server, http: Http::local()? })
            })();
            let mut g = app.speech.inner.lock().unwrap();
            let Some(slot) = g.slots.iter_mut().find(|s| s.model.id == model.id && s.token == token && matches!(s.phase, Phase::Starting)) else {
                // the models or the device changed meanwhile: this server is not wanted (dropped: killed)
                return;
            };
            match started {
                Ok(running) => {
                    ipc::log(format!("local ASR server of {} ready (port {})", model.id, running.server.port()));
                    slot.phase = Phase::Running(running);
                }
                Err(e) => {
                    logs::error("local ASR server start", &format!("{e:#}"));
                    slot.phase = Phase::Failed("start_failed");
                    tell(&app, &model.id, "start_failed");
                }
            }
            app.speech.publish(&mut g, &app);
        });
        if let Err(e) = spawned {
            logs::error("local ASR server start", &e);
            if let Some(slot) = g.slots.iter_mut().find(|s| s.model.id == model.id) {
                slot.phase = Phase::Failed("start_failed");
            }
            tell(app, &model.id, "start_failed");
        }
    }

    /// Every server stopped and every state forgotten: the next session that needs one starts it again
    /// (the device changed, the app's end)
    pub fn stop(&self, app: &App) {
        self.retain(app, |_| false);
    }

    /// The servers of the models the sides use go on, the others stop; what failed is tried again at the
    /// next need (a session that starts)
    pub fn follow_sides(&self, app: &App) {
        let used = side_models(app);
        let whisper = app.config.get_str("WHISPER_WEIGHT_TYPE");
        let uses_whisper = [Kind::Mic, Kind::Speaker].into_iter().any(|kind| match plan(app, kind) {
            Plan::Engine(engine) | Plan::Fallback { engine: Some(engine), .. } => engine == "Whisper",
            _ => false,
        });
        self.retain(app, |id| used.contains(id) || (uses_whisper && id == whisper));
    }

    /// The servers of the models `keep` names go on (one that is being started too); the others stop,
    /// and what failed is tried again at the next need
    fn retain(&self, app: &App, keep: impl Fn(&str) -> bool) {
        let mut g = self.inner.lock().unwrap();
        g.slots.retain(|s| !matches!(s.phase, Phase::Failed(_)) && keep(&s.model.id));
        g.missing = false;
        g.missing_models.clear();
        self.publish(&mut g, app);
    }

    /// The pushes since the last call: the changes of the aggregate (state, reason) and the errors
    /// (a push that changed only a model's state is not one; see `drain_states`)
    #[cfg(test)]
    pub(crate) fn take_pushed(&self) -> (Vec<(String, Value)>, Vec<Value>) {
        let pushed = std::mem::take(&mut *self.pushed.lock().unwrap());
        let mut seen = self.seen.lock().unwrap();
        let mut states = vec![];
        for (_, v) in pushed.iter().filter(|(n, _)| n == "speech_server_state") {
            let now = json!({"state": v["state"], "reason": v["reason"]});
            if std::mem::replace(&mut *seen, now) != *seen {
                states.push((v["state"].as_str().unwrap().to_string(), v["reason"].clone()));
            }
        }
        (states, pushed.into_iter().filter(|(n, _)| n == "error_speech_server").map(|(_, v)| v).collect())
    }

    /// The whole payloads of the state pushes since the last call (the errors are dropped)
    #[cfg(test)]
    pub(crate) fn drain_states(&self) -> Vec<Value> {
        std::mem::take(&mut *self.pushed.lock().unwrap()).into_iter().filter(|(n, _)| n == "speech_server_state").map(|(_, v)| v).collect()
    }

    #[cfg(test)]
    pub(crate) fn set_start(&self, start: StartFn) {
        *self.start.lock().unwrap() = start;
    }

    /// The process of the server of the model `id` once it is ready
    #[cfg(test)]
    pub(crate) fn pid(&self, id: &str) -> Option<u32> {
        let g = self.inner.lock().unwrap();
        g.slots.iter().find(|s| s.model.id == id).and_then(|s| if let Phase::Running(r) = &s.phase { Some(r.server.pid()) } else { None })
    }

    #[cfg(test)]
    pub(crate) fn failed(&self, id: &str) -> Option<&'static str> {
        let g = self.inner.lock().unwrap();
        g.slots.iter().find(|s| s.model.id == id).and_then(|s| if let Phase::Failed(r) = s.phase { Some(r) } else { None })
    }

    #[cfg(test)]
    pub(crate) fn restarted(&self, id: &str) -> bool {
        self.inner.lock().unwrap().slots.iter().any(|s| s.model.id == id && s.restarted)
    }
}

const SPEECH_MODEL_KEYS: [&str; 2] = ["MIC_SPEECH_MODEL", "SPEAKER_SPEECH_MODEL"];

/// The speech.cpp model a side uses: its engine is local transcription ("Whisper") with a model set
pub fn side_model(app: &App, kind: Kind) -> Option<&'static CatalogModel> {
    let x = kind.x();
    if app.config.get_str(&format!("{x}_TRANSCRIPTION_ENGINE")) != "Whisper" {
        return None;
    }
    weights::speech_model(&app.config.get_str(&format!("{x}_SPEECH_MODEL")))
}

/// The models the sides use (in use: kept, listed in the state, not deleted)
pub fn side_models(app: &App) -> BTreeSet<String> {
    [Kind::Mic, Kind::Speaker].into_iter().filter_map(|kind| side_model(app, kind)).map(|m| m.id.clone()).collect()
}

/// How a side transcribes with its settings and languages now
#[derive(Clone, Debug, PartialEq)]
pub enum Plan {
    /// the side's engine (not a speech.cpp model)
    Engine(String),
    /// the speech.cpp model, for the first candidate it knows (language, country)
    Speech { model: &'static str, language: String, country: String },
    /// the model knows none of the candidates (`language` is the first): the fallback engine instead, or none
    Fallback { model: &'static str, language: String, engine: Option<String> },
}

pub fn plan(app: &App, kind: Kind) -> Plan {
    let Some(model) = side_model(app, kind) else {
        return Plan::Engine(app.config.get_str(&format!("{}_TRANSCRIPTION_ENGINE", kind.x())));
    };
    let candidates = super::audio::candidates(app, kind);
    if let Some((language, country)) = candidates.iter().find(|(l, _)| model.speech_languages.contains(l)) {
        return Plan::Speech { model: &model.id, language: language.clone(), country: country.clone() };
    }
    let language = candidates.first().map(|(l, _)| l.clone()).unwrap_or_default();
    Plan::Fallback { model: &model.id, language, engine: fallback_engine(app) }
}

/// The engines that may be the fallback: local Whisper, or an online engine the user chose ("" for none).
/// Deepgram is not one: its models know only some languages.
pub const FALLBACK_ENGINES: [&str; 6] = ["", "Whisper", "Google", "Groq_Whisper", "OpenAI_Whisper", "Custom_Whisper"];

/// TRANSCRIPTION_FALLBACK_ENGINE when it can be used: Whisper with its weight installed, an online engine
/// that is available (its key works); else None (never another online engine than the one chosen)
fn fallback_engine(app: &App) -> Option<String> {
    let engine = app.config.get_str("TRANSCRIPTION_FALLBACK_ENGINE");
    let usable = match engine.as_str() {
        "" => false,
        "Whisper" => super::features::whisper_weight_ok(app, &app.config.get_str("WHISPER_WEIGHT_TYPE")),
        e => app.config.get("SELECTABLE_TRANSCRIPTION_ENGINE_STATUS")[e] == json!(true),
    };
    usable.then_some(engine)
}

/// A session starts on a fallback: told once (the side, the language, the model, the engine taken or none)
pub fn tell_fallback(app: &App, kind: Kind, plan: &Plan) {
    let Plan::Fallback { model, language, engine } = plan else { return };
    ipc::log(format!("speech.cpp: {model} does not recognize {language} on the {}; {}", kind.label(),
                     engine.as_ref().map_or("nothing is transcribed".into(), |e| format!("{e} is used"))));
    let details = json!({"source": kind.label(), "language": language, "model": model, "engine": engine.clone().unwrap_or_default()});
    let reply = errors::error_response("TRANSCRIPTION_SPEECH_NOT_ASSIGNED", Value::Null, Some(details), None);
    push(app, reply.status, "error_speech_server", reply.result);
}

/// What each side does now ("今の認識"): {mic|speaker: {engine, model, language, route, fallback}} where route
/// is "engine" (the side's engine), "speech" (its speech.cpp model), "fallback" (the fallback engine) or "none"
pub fn routes_json(app: &App) -> Value {
    let side = |kind: Kind| match plan(app, kind) {
        Plan::Engine(engine) => {
            let (_, model) = super::audio::transcription_engine_and_model(app, kind);
            json!({"engine": engine, "model": model, "language": null, "route": "engine", "fallback": null})
        }
        Plan::Speech { model, language, .. } => json!({"engine": "Whisper", "model": model, "language": language, "route": "speech", "fallback": null}),
        Plan::Fallback { model, language, engine } => json!({"engine": "Whisper", "model": model, "language": language,
                                                              "route": if engine.is_some() { "fallback" } else { "none" }, "fallback": engine}),
    };
    json!({"mic": side(Kind::Mic), "speaker": side(Kind::Speaker)})
}

/// The routes pushed when they changed since the last push
pub fn publish_routes(app: &App) {
    let routes = routes_json(app);
    let mut told = app.speech.routes_told.lock().unwrap();
    if *told != routes {
        *told = routes.clone();
        drop(told);
        push(app, 200, "transcription_routes", routes);
    }
}

/// Both recorders can use the same Whisper weights. Release the child when the last one stops.
pub struct WhisperSession(Weak<App>);

impl WhisperSession {
    pub(crate) fn new(app: &App) -> Self {
        app.speech.inner.lock().unwrap().whisper_sessions += 1;
        Self(app.me())
    }

    pub(crate) fn app(&self) -> Option<Arc<App>> { self.0.upgrade() }
}

impl Drop for WhisperSession {
    fn drop(&mut self) {
        if let Some(app) = self.app() {
            let mut g = app.speech.inner.lock().unwrap();
            g.whisper_sessions -= 1;
            if g.whisper_sessions == 0 {
                g.slots.retain(|slot| !slot.model.is_whisper_ggml());
                app.speech.publish(&mut g, &app);
            }
        }
    }
}

/// A session's way to the server of its model, for one candidate language
pub struct Handle {
    pub app: Weak<App>,
    pub model: &'static CatalogModel,
    pub name: String,
    pub candidate: (String, String),
}

impl SpeechServer for Handle {
    fn name(&self) -> &str {
        &self.name
    }

    fn candidate(&self) -> &(String, String) {
        &self.candidate
    }

    fn api(&self) -> Result<WhisperApi, Option<String>> {
        let app = self.app.upgrade().ok_or(Some("stopped".to_string()))?;
        app.speech.serve(&app, self.model).map_err(|reason| reason.map(String::from))
    }

    fn done(&self, api: &WhisperApi, failure: Option<&ApiError>) {
        if let Some(app) = self.app.upgrade() {
            app.speech.done(&app, api, failure);
        }
    }
}

// ----------------------------------------------------------------------------------- handlers

/// A side's model ("" for the Whisper weight): the servers of models no side uses stop, and the sessions follow
fn set_side_model(app: &App, key: &str, data: Data) -> Result<Reply> {
    let before = app.config.get(key);
    let reply = validated(app, key, json!(py_str(&data.unwrap_or(Value::Null))))?;
    if reply.status == 200 && app.config.get(key) != before {
        app.speech.follow_sides(app);
        super::audio::follow_transcription_plans(app);
    }
    Ok(reply)
}

pub fn set_mic_speech_model(app: &App, data: Data) -> Result<Reply> {
    set_side_model(app, SPEECH_MODEL_KEYS[0], data)
}

pub fn set_speaker_speech_model(app: &App, data: Data) -> Result<Reply> {
    set_side_model(app, SPEECH_MODEL_KEYS[1], data)
}

pub fn set_transcription_fallback_engine(app: &App, data: Data) -> Result<Reply> {
    let reply = validated(app, "TRANSCRIPTION_FALLBACK_ENGINE", json!(py_str(&data.unwrap_or(Value::Null))))?;
    super::audio::follow_transcription_plans(app);
    Ok(reply)
}

pub fn get_transcription_routes(app: &App, _: Data) -> Result<Reply> {
    Ok(Reply::ok(routes_json(app)))
}

pub fn get_speech_server_state(app: &App, _: Data) -> Result<Reply> {
    Ok(Reply::ok(app.speech.state_json(app)))
}

/// The device the servers are started with: the transcription device's (Whisper's), as speech.cpp
/// knows it. When it changes the servers stop, and the next utterance that needs one starts it again.
pub(super) fn server_device(app: &App) -> &'static str {
    if app.config.get("SELECTED_TRANSCRIPTION_COMPUTE_DEVICE")["device"] == "cpu" { "cpu" } else { "auto" }
}

#[cfg(test)]
pub(crate) mod fake {
    //! This test program as speech.cpp's server: started again with the name of `child` (the other
    //! tests, run normally, skip it). `mode` "ok" answers until killed; "die" ends 500 ms after its first
    //! /health. A request must carry the model's name as speech.cpp's server knows it and no `temperature`.
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, OnceLock};
    use std::time::Duration;

    const CHILD: &str = "app::speech::fake::child";

    /// Two more speech.cpp models than the catalog has (it offers only the proven ones), to test with several
    pub fn models() -> &'static [CatalogModel] {
        static MODELS: OnceLock<Vec<CatalogModel>> = OnceLock::new();
        MODELS.get_or_init(|| {
            let entry = |id: &str, language: &str| format!(r#"{{"id": "{id}", "family": "speech", "languages": ["{language}"], "speech_name": "Name-{id}",
                "license": "MIT", "repo": "a/b", "revision": "0123456789abcdef0123456789abcdef01234567",
                "commercial_use": "allowed", "author": "Test", "license_url": "https://example.com/v1/LICENSE",
                "files": [{{"path": "{id}.gguf", "size": 16, "sha256": "{}"}}]}}"#, "0".repeat(64));
            weights::parse_catalog(&format!(r#"{{"version": 1, "models": [{}, {}]}}"#, entry("fake-ja", "Japanese"), entry("fake-en", "English"))).unwrap()
        })
    }

    /// A starter whose n-th server runs as `modes[n]` (the last for the ones after), and how many were started
    pub fn starter(modes: &'static [&'static str]) -> (StartFn, Arc<AtomicUsize>) {
        let count = Arc::new(AtomicUsize::new(0));
        let counted = count.clone();
        let start = move |_: &Path, model: &Path, _: &str, log: &Path| {
            let n = counted.fetch_add(1, Ordering::SeqCst);
            let mode = modes[n.min(modes.len() - 1)];
            // the name its model has in the catalog (found by its file)
            let file = model.file_name().unwrap().to_string_lossy().into_owned();
            let name = weights::catalog().iter().chain(models()).find(|m| m.weights.files[0].path == file).unwrap().speech_name.clone().unwrap();
            let args: Vec<String> = ["--exact", CHILD, "--nocapture", "--test-threads=1", "{port}", mode, &name].map(String::from).into();
            LocalServer::start(&std::env::current_exe().unwrap(), &args, "/health", Duration::from_secs(30), log)
        };
        (Arc::new(start), count)
    }

    /// A model installed (a file of the catalog's size that starts with GGUF), removed when dropped
    pub struct Model(std::path::PathBuf);

    impl Model {
        /// Haas-ja
        pub fn install(app: &App) -> Self {
            Self::install_of(app, weights::model("haas-ja-v1.0").unwrap())
        }

        pub fn install_real(app: &App, m: &CatalogModel, source: &std::path::Path) -> Self {
            let dir = m.dir(&app.config.env().path_local);
            std::fs::create_dir_all(&dir).unwrap();
            let installed = Self(dir);
            let file = installed.0.join(&m.weights.files[0].path);
            // Hard links share the read-only GGUF. A fixture on another volume needs a copy.
            std::fs::hard_link(source, &file).or_else(|_| std::fs::copy(source, &file).map(|_| ())).unwrap();
            installed
        }

        pub fn install_of(app: &App, m: &CatalogModel) -> Self {
            let dir = m.dir(&app.config.env().path_local);
            std::fs::create_dir_all(&dir).unwrap();
            let file = std::fs::File::create(dir.join(&m.weights.files[0].path)).unwrap();
            std::io::Write::write_all(&mut &file, b"GGUF").unwrap();
            file.set_len(m.weights.files[0].size).unwrap();
            Self(dir)
        }
    }

    impl Drop for Model {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn child() {
        let args: Vec<String> = std::env::args().collect();
        if !args.iter().any(|a| a == CHILD) {
            return;
        }
        let rest: Vec<&String> = args.iter().skip_while(|a| *a != "--test-threads=1").skip(1).collect();
        let (port, mode, name) = (rest[0].clone(), rest[1].clone(), rest[2].clone());
        let server = tiny_http::Server::http(format!("127.0.0.1:{port}")).unwrap();
        for mut request in server.incoming_requests() {
            let health = request.url() == "/health";
            let mut sent = vec![];
            let _ = std::io::Read::read_to_end(request.as_reader(), &mut sent);
            let has = |f: &[u8]| sent.windows(f.len()).any(|w| w == f);
            // speech.cpp refuses a `temperature` and a model name that is not its own
            let own_model = format!("name=\"model\"\r\n\r\n{name}\r\n");
            if !health && (has(b"name=\"temperature\"") || !has(own_model.as_bytes())) {
                let _ = request.respond(tiny_http::Response::from_string("refused").with_status_code(400));
                continue;
            }
            let body = if health { "ok" } else { r#"{"text": "こんにちは"}"# };
            let _ = request.respond(tiny_http::Response::from_string(body));
            if health && mode == "die" {
                std::thread::spawn(|| {
                    std::thread::sleep(Duration::from_millis(500));
                    std::process::exit(0);
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asr::SERVER_ERROR;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    const HAAS: &str = "haas-ja-v1.0";
    const QWEN: &str = "qwen3-asr-1.7b";

    fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(30);
        while !done() {
            assert!(Instant::now() < end, "timed out: {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn model(id: &str) -> &'static CatalogModel {
        weights::model(id).unwrap()
    }

    /// The side's local transcription with the speech.cpp model `id` ("" for the Whisper weight)
    fn local(app: &App, kind: Kind, id: &str) -> Reply {
        app.config.set(&format!("{}_TRANSCRIPTION_ENGINE", kind.x()), json!("Whisper")).unwrap();
        match kind {
            Kind::Mic => set_mic_speech_model(app, Some(json!(id))).unwrap(),
            Kind::Speaker => set_speaker_speech_model(app, Some(json!(id))).unwrap(),
        }
    }

    /// Why the server of `m` gives no API (None: it is starting)
    fn err(app: &App, m: &'static CatalogModel) -> Option<&'static str> {
        match app.speech.serve(app, m) {
            Ok(_) => panic!("the server is ready"),
            Err(e) => e,
        }
    }

    /// The API of the server of `id` when it is ready
    fn ready(app: &App, id: &str) -> Option<WhisperApi> {
        app.speech.serve(app, model(id)).ok()
    }

    /// The pushes since the last look: the states and the errors
    fn pushes(app: &App) -> (Vec<(String, Value)>, Vec<Value>) {
        app.speech.take_pushed()
    }

    /// The aggregate of a state payload: its state and reason
    fn agg(v: &Value) -> Value {
        json!({"state": v["state"], "reason": v["reason"]})
    }

    /// {model: "state" or "state/reason"} of a state payload
    fn per_model(v: &Value) -> Value {
        Value::Object(v["models"].as_object().unwrap().iter().map(|(id, m)| {
            let text = match m["reason"].as_str() { Some(r) => format!("{}/{r}", m["state"].as_str().unwrap()), None => m["state"].as_str().unwrap().to_string() };
            (id.clone(), json!(text))
        }).collect())
    }

    fn state(name: &str, reason: Value) -> (String, Value) {
        (name.into(), reason)
    }

    fn set_targets(app: &App, languages: &[&str]) {
        let mut targets = app.config.get("SELECTED_TARGET_LANGUAGES");
        for (i, slot) in ["1", "2", "3"].iter().enumerate() {
            let language = languages.get(i).copied();
            targets["1"][slot]["enable"] = json!(language.is_some());
            if let Some(l) = language {
                targets["1"][slot]["language"] = json!(l);
                targets["1"][slot]["country"] = json!(if l == "Japanese" { "Japan" } else if l == "Korean" { "South Korea" } else { "United States" });
            }
        }
        app.config.set("SELECTED_TARGET_LANGUAGES", targets).unwrap();
    }

    #[test]
    fn nothing_starts_until_a_session_needs_it() {
        let app = super::super::test_app(9);
        let _model = fake::Model::install(&app);
        let (start, count) = fake::starter(&["ok"]);
        app.speech.set_start(start);
        local(&app, Kind::Mic, HAAS);
        assert_eq!(count.load(Ordering::SeqCst), 0);
        assert_eq!(app.speech.state_json(&app), json!({"state": "stopped", "reason": null, "models": {HAAS: {"state": "stopped", "reason": null}}}));
        // a model set on a side whose engine is not local transcription is not used
        app.config.set("MIC_TRANSCRIPTION_ENGINE", json!("Google")).unwrap();
        assert_eq!(side_models(&app), BTreeSet::new());
        assert_eq!(plan(&app, Kind::Mic), Plan::Engine("Google".into()));
    }

    /// A model that is not installed: told once per need (the error, and the state "unavailable" for
    /// model_missing); once it is installed the server starts
    #[test]
    fn a_missing_model_is_told_and_nothing_starts() {
        let app = super::super::test_app(9);
        let (start, count) = fake::starter(&["ok"]);
        app.speech.set_start(start);
        local(&app, Kind::Mic, HAAS);
        pushes(&app);
        assert_eq!(err(&app, model(HAAS)), Some("model_missing"));
        assert_eq!(err(&app, model(HAAS)), Some("model_missing"));
        let (states, errors) = pushes(&app);
        assert_eq!(states, [state("unavailable", json!("model_missing"))]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0]["error_code"], json!("TRANSCRIPTION_SPEECH_UNAVAILABLE"));
        assert_eq!(errors[0]["details"], json!({"reason": "model_missing", "model": HAAS}));
        assert_eq!(errors[0]["category"], json!("transcription"));
        assert_eq!(count.load(Ordering::SeqCst), 0);
        // once it is installed the server starts
        let _model = fake::Model::install(&app);
        assert_eq!(err(&app, model(HAAS)), None);
        wait_for("the server", || ready(&app, HAAS).is_some());
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert_eq!(pushes(&app), (vec![state("starting", Value::Null), state("ready", Value::Null)], vec![]));
        app.speech.stop(&app);
    }

    /// stopped -> starting -> ready, the API of a ready server, and back to stopped when no side uses
    /// it, the device changes (the next need starts one with it) or the app ends
    #[test]
    fn the_state_follows_the_server_and_it_stops_with_the_side_and_the_device() {
        let app = super::super::test_app_with_gpu();
        let [cpu, gpu] = [0, 1].map(|i| app.config.env().compute_devices[i].clone());
        let set_device = |device: &Value| super::super::basic::set_selected_transcription_compute_device(&app, Some(device.clone())).unwrap();
        set_device(&gpu);
        assert_eq!(server_device(&app), "auto");
        let _model = fake::Model::install(&app);
        let (start, count) = fake::starter(&["ok"]);
        app.speech.set_start(start);
        local(&app, Kind::Mic, HAAS);
        pushes(&app);
        assert_eq!(err(&app, model(HAAS)), None);
        assert_eq!(agg(&app.speech.state_json(&app)), json!({"state": "starting", "reason": null}));
        wait_for("the server", || ready(&app, HAAS).is_some());
        let api = ready(&app, HAAS).unwrap();
        // the request carries the name the server knows the model by
        assert!(api.minimal_request && !api.takes_language && api.model == "Haas-ja-v1.0" && api.api_key.is_empty() && api.base_url.starts_with("http://127.0.0.1:"));
        assert_eq!(api.engine_name, "speech.cpp:haas-ja-v1.0");
        let pid = app.speech.pid(HAAS).unwrap();
        assert_eq!(get_speech_server_state(&app, None).unwrap().result, app.speech.state_json(&app));
        // the same model again, the speaker on it too, the same device: the server goes on (one for both)
        local(&app, Kind::Mic, HAAS);
        local(&app, Kind::Speaker, HAAS);
        set_device(&gpu);
        assert_eq!(app.speech.pid(HAAS), Some(pid));
        // the transcription device to the CPU: speech.cpp's too, so stopped, and the next need starts one
        set_device(&cpu);
        assert_eq!(server_device(&app), "cpu");
        assert_eq!(app.speech.pid(HAAS), None);
        err(&app, model(HAAS));
        wait_for("the server", || ready(&app, HAAS).is_some());
        assert_eq!(count.load(Ordering::SeqCst), 2);
        // one side back to the Whisper weight: the other still uses it
        local(&app, Kind::Speaker, "");
        assert!(app.speech.pid(HAAS).is_some());
        // no side uses it: stopped
        local(&app, Kind::Mic, "");
        assert_eq!(app.speech.pid(HAAS), None);
        let (states, errors) = pushes(&app);
        assert_eq!(states, [state("starting", Value::Null), state("ready", Value::Null), state("stopped", Value::Null),
                            state("starting", Value::Null), state("ready", Value::Null), state("stopped", Value::Null)]);
        assert_eq!(errors, Vec::<Value>::new());
        app.speech.stop(&app);
        assert_eq!(pushes(&app), (vec![], vec![]));
    }

    /// Each model has a server of its own
    #[test]
    fn each_model_has_its_own_server() {
        let app = super::super::test_app(9);
        let [ja, en] = fake::models() else { panic!() };
        let _ja = fake::Model::install_of(&app, ja);
        let (start, count) = fake::starter(&["ok"]);
        app.speech.set_start(start);
        err(&app, ja);
        wait_for("the first server", || app.speech.serve(&app, ja).is_ok());
        // the second model is not installed: told, the first goes on
        assert_eq!(err(&app, en), Some("model_missing"));
        assert_eq!(agg(&app.speech.state_json(&app)), json!({"state": "ready", "reason": null}));
        let _en = fake::Model::install_of(&app, en);
        err(&app, en);
        wait_for("the second server", || app.speech.serve(&app, en).is_ok());
        assert_eq!(count.load(Ordering::SeqCst), 2);
        let (a, b) = (app.speech.serve(&app, ja).unwrap(), app.speech.serve(&app, en).unwrap());
        assert_ne!(a.base_url, b.base_url);
        assert_eq!((a.model.as_str(), b.model.as_str()), ("Name-fake-ja", "Name-fake-en"));
        let (states, errors) = pushes(&app);
        assert_eq!(states, [state("starting", Value::Null), state("ready", Value::Null), state("starting", Value::Null), state("ready", Value::Null)]);
        assert_eq!(errors.iter().map(|e| e["details"].clone()).collect::<Vec<_>>(), [json!({"reason": "model_missing", "model": "fake-en"})]);
        let pid = app.speech.pid("fake-ja");
        app.speech.retain(&app, |id| id == "fake-ja");
        assert_eq!((app.speech.pid("fake-ja"), app.speech.pid("fake-en")), (pid, None));
        app.speech.retain(&app, |_| false);
        assert_eq!(pushes(&app).0, [state("stopped", Value::Null)]);
    }

    /// The models the sides use are listed from the setting on: stopped until needed, model_missing once
    /// a session needed it and it is not installed, the server's state after
    #[test]
    fn the_models_of_the_sides_are_listed_before_they_have_a_server() {
        let app = super::super::test_app(9);
        let (start, _) = fake::starter(&["ok"]);
        app.speech.set_start(start);
        let seen = |app: &App| app.speech.drain_states().iter().map(per_model).collect::<Vec<_>>();
        local(&app, Kind::Mic, HAAS);
        assert_eq!(seen(&app), [json!({HAAS: "stopped"})]);
        err(&app, model(HAAS));
        assert_eq!(seen(&app), [json!({HAAS: "unavailable/model_missing"})]);
        let _haas = fake::Model::install(&app);
        local(&app, Kind::Speaker, QWEN);
        seen(&app);
        err(&app, model(HAAS));
        wait_for("the server", || ready(&app, HAAS).is_some());
        assert_eq!(err(&app, model(QWEN)), Some("model_missing"));
        assert_eq!(seen(&app), [json!({HAAS: "starting", QWEN: "stopped"}), json!({HAAS: "ready", QWEN: "stopped"}), json!({HAAS: "ready", QWEN: "unavailable/model_missing"})]);
        assert_eq!(agg(&app.speech.state_json(&app)), json!({"state": "ready", "reason": null}));
        local(&app, Kind::Mic, "");
        local(&app, Kind::Speaker, "");
        assert_eq!(app.speech.state_json(&app), json!({"state": "stopped", "reason": null, "models": {}}));
    }

    /// A connection failure: the server is started once more (meanwhile it is "starting"); a second
    /// failure before it served anything ends the use of it (told once, then refused); a failure of another
    /// kind only costs the utterance. A session that starts tries again.
    #[test]
    fn a_failing_server_is_restarted_once_then_given_up() {
        let app = super::super::test_app(9);
        let _model = fake::Model::install(&app);
        let (start, count) = fake::starter(&["ok"]);
        app.speech.set_start(start);
        local(&app, Kind::Mic, HAAS);
        err(&app, model(HAAS));
        wait_for("the server", || ready(&app, HAAS).is_some());
        let api = ready(&app, HAAS).unwrap();
        app.speech.done(&app, &api, Some(&SERVER_ERROR));
        assert!(app.speech.pid(HAAS).is_some());
        pushes(&app);
        app.speech.done(&app, &api, Some(&SERVER_UNAVAILABLE));
        assert_eq!(app.speech.pid(HAAS), None);
        assert_eq!(err(&app, model(HAAS)), None);
        wait_for("the restarted server", || ready(&app, HAAS).is_some());
        assert_eq!(count.load(Ordering::SeqCst), 2);
        let api = ready(&app, HAAS).unwrap();
        app.speech.done(&app, &api, None);
        assert!(!app.speech.restarted(HAAS));
        app.speech.done(&app, &api, Some(&SERVER_UNAVAILABLE));
        wait_for("the second restart", || ready(&app, HAAS).is_some());
        let api = ready(&app, HAAS).unwrap();
        assert_eq!(pushes(&app).1.len(), 0);
        app.speech.done(&app, &api, Some(&TIMEOUT));
        let (states, errors) = pushes(&app);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0]["details"], json!({"reason": "crashed", "model": HAAS}));
        assert_eq!(states.last(), Some(&state("unavailable", json!("crashed"))));
        assert_eq!(err(&app, model(HAAS)), Some("crashed"));
        assert_eq!((count.load(Ordering::SeqCst), app.speech.failed(HAAS)), (3, Some("crashed")));
        // a session that starts: a new run
        app.speech.follow_sides(&app);
        assert_eq!(app.speech.failed(HAAS), None);
        err(&app, model(HAAS));
        wait_for("the server", || ready(&app, HAAS).is_some());
        assert_eq!(count.load(Ordering::SeqCst), 4);
        app.speech.stop(&app);
    }

    #[test]
    fn a_server_that_cannot_start_is_unavailable_until_a_session_starts() {
        let app = super::super::test_app(9);
        let _model = fake::Model::install(&app);
        let count = Arc::new(AtomicUsize::new(0));
        let counted = count.clone();
        app.speech.set_start(Arc::new(move |_, _, _, _| {
            counted.fetch_add(1, Ordering::SeqCst);
            anyhow::bail!("no speech.exe")
        }));
        local(&app, Kind::Mic, HAAS);
        pushes(&app);
        err(&app, model(HAAS));
        wait_for("the failure", || app.speech.failed(HAAS).is_some());
        for _ in 0..3 {
            assert_eq!(err(&app, model(HAAS)), Some("start_failed"));
        }
        assert_eq!(count.load(Ordering::SeqCst), 1);
        let (states, errors) = pushes(&app);
        assert_eq!(states, [state("starting", Value::Null), state("unavailable", json!("start_failed"))]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0]["details"], json!({"reason": "start_failed", "model": HAAS}));
        app.speech.follow_sides(&app);
        err(&app, model(HAAS));
        wait_for("the second failure", || count.load(Ordering::SeqCst) == 2 && app.speech.failed(HAAS).is_some());
    }

    /// A side's model: "" or a speech.cpp model of the catalog (installed or not); the fallback: local
    /// Whisper, an online engine but Deepgram, or ""
    #[test]
    fn the_side_models_and_the_fallback_are_checked() {
        let app = super::super::test_app(9);
        assert_eq!(app.config.get("MIC_SPEECH_MODEL"), json!(""));
        assert_eq!(app.config.get("TRANSCRIPTION_FALLBACK_ENGINE"), json!("Whisper"));
        for id in [HAAS, QWEN, ""] {
            assert_eq!(set_speaker_speech_model(&app, Some(json!(id))).unwrap().result, json!(id));
        }
        for bad in [json!("no-such-model"), json!("base"), json!("nllb-200-distilled-600M-ct2-int8"), json!("hy-mt3-1.8b"), json!(1)] {
            let refused = set_mic_speech_model(&app, Some(bad.clone())).unwrap();
            assert_eq!((refused.status, refused.result["error_code"].clone()), (400, json!("VALIDATION_CONFIG_VALUE_INVALID")), "{bad}");
        }
        assert_eq!(app.config.get("MIC_SPEECH_MODEL"), json!(""));
        for engine in FALLBACK_ENGINES {
            assert_eq!(set_transcription_fallback_engine(&app, Some(json!(engine))).unwrap().status, 200, "{engine}");
        }
        for bad in ["Deepgram", "SpeechCpp", "x"] {
            assert_eq!(set_transcription_fallback_engine(&app, Some(json!(bad))).unwrap().status, 400, "{bad}");
        }
    }

    /// The plan of a side: the first candidate its model knows; none known: the fallback engine when it
    /// can be used (local Whisper needs its weight, an online engine must be chosen and available), else none
    #[test]
    fn a_side_hears_the_first_language_its_model_knows_or_falls_back() {
        let app = super::super::test_app(9);
        // the defaults: you Japanese, the target English
        local(&app, Kind::Mic, "parakeet-tdt-0.6b-v3");
        local(&app, Kind::Speaker, "parakeet-tdt-0.6b-v3");
        assert_eq!(plan(&app, Kind::Mic), Plan::Fallback { model: "parakeet-tdt-0.6b-v3", language: "Japanese".into(), engine: None });
        assert_eq!(plan(&app, Kind::Speaker), Plan::Speech { model: "parakeet-tdt-0.6b-v3", language: "English".into(), country: "United States".into() });
        local(&app, Kind::Mic, HAAS);
        local(&app, Kind::Speaker, QWEN);
        assert_eq!(plan(&app, Kind::Mic), Plan::Speech { model: HAAS, language: "Japanese".into(), country: "Japan".into() });
        assert_eq!(plan(&app, Kind::Speaker), Plan::Speech { model: QWEN, language: "English".into(), country: "United States".into() });
        // several targets: the first the model knows
        local(&app, Kind::Speaker, HAAS);
        set_targets(&app, &["English", "Japanese"]);
        assert_eq!(plan(&app, Kind::Speaker), Plan::Speech { model: HAAS, language: "Japanese".into(), country: "Japan".into() });
        // none it knows: the fallback, local Whisper by default (its weight is not installed here: none)
        set_targets(&app, &["English", "Korean"]);
        assert_eq!(plan(&app, Kind::Speaker), Plan::Fallback { model: HAAS, language: "English".into(), engine: None });
        // an online fallback only when it was chosen and it is available
        set_transcription_fallback_engine(&app, Some(json!("Google"))).unwrap();
        assert_eq!(plan(&app, Kind::Speaker), Plan::Fallback { model: HAAS, language: "English".into(), engine: None });
        app.config.put_item("SELECTABLE_TRANSCRIPTION_ENGINE_STATUS", "Google", json!(true));
        assert_eq!(plan(&app, Kind::Speaker), Plan::Fallback { model: HAAS, language: "English".into(), engine: Some("Google".into()) });
        set_transcription_fallback_engine(&app, Some(json!(""))).unwrap();
        assert_eq!(plan(&app, Kind::Speaker), Plan::Fallback { model: HAAS, language: "English".into(), engine: None });
        // "今の認識"
        set_transcription_fallback_engine(&app, Some(json!("Google"))).unwrap();
        assert_eq!(routes_json(&app), json!({
            "mic": {"engine": "Whisper", "model": HAAS, "language": "Japanese", "route": "speech", "fallback": null},
            "speaker": {"engine": "Whisper", "model": HAAS, "language": "English", "route": "fallback", "fallback": "Google"}}));
        app.config.set("MIC_TRANSCRIPTION_ENGINE", json!("Google")).unwrap();
        assert_eq!(routes_json(&app)["mic"], json!({"engine": "Google", "model": "", "language": null, "route": "engine", "fallback": null}));
        // told when a session starts on a fallback
        pushes(&app);
        tell_fallback(&app, Kind::Speaker, &plan(&app, Kind::Speaker));
        let told = pushes(&app).1;
        assert_eq!(told.len(), 1, "{told:?}");
        assert_eq!(told[0]["error_code"], json!("TRANSCRIPTION_SPEECH_NOT_ASSIGNED"));
        assert_eq!(told[0]["details"], json!({"source": "speaker", "language": "English", "model": HAAS, "engine": "Google"}));
    }

    /// The swap takes the engines and the models with the languages: mic Japanese / Haas-ja, speaker
    /// English / Qwen3 -> mic English / Qwen3, speaker Japanese / Haas-ja, both still on speech.cpp
    #[test]
    fn the_swap_takes_the_engines_and_models_with_the_languages() {
        let app = super::super::test_app(9);
        let swap = |app: &App| super::super::engines::swap_your_language_and_target_language(app, None).unwrap();
        local(&app, Kind::Mic, HAAS);
        local(&app, Kind::Speaker, HAAS);
        app.config.set("SPEAKER_SPEECH_MODEL", json!("")).unwrap();
        publish_routes(&app);
        app.speech.pushed.lock().unwrap().clear();
        // mic Haas-ja, speaker Whisper weight: never seen half swapped (speaker Haas-ja on English)
        swap(&app);
        let routes: Vec<Value> = app.speech.pushed.lock().unwrap().iter().filter(|(n, _)| n == "transcription_routes").map(|(_, r)| r.clone()).collect();
        assert_eq!(routes, vec![routes_json(&app)]);
        assert_eq!(routes[0]["speaker"]["route"], json!("speech"));
        swap(&app);
        local(&app, Kind::Speaker, QWEN);
        swap(&app);
        assert_eq!((app.config.get_str("MIC_SPEECH_MODEL"), app.config.get_str("SPEAKER_SPEECH_MODEL")), (QWEN.into(), HAAS.into()));
        assert_eq!(plan(&app, Kind::Mic), Plan::Speech { model: QWEN, language: "English".into(), country: "United States".into() });
        assert_eq!(plan(&app, Kind::Speaker), Plan::Speech { model: HAAS, language: "Japanese".into(), country: "Japan".into() });
        // an engine per side goes with it
        app.config.set("SPEAKER_TRANSCRIPTION_ENGINE", json!("Google")).unwrap();
        swap(&app);
        assert_eq!((app.config.get_str("MIC_TRANSCRIPTION_ENGINE"), app.config.get_str("SPEAKER_TRANSCRIPTION_ENGINE")), ("Google".into(), "Whisper".into()));
        assert_eq!(plan(&app, Kind::Speaker), Plan::Speech { model: QWEN, language: "English".into(), country: "United States".into() });
        assert_eq!(app.speech.routes_told.lock().unwrap().clone(), routes_json(&app));
    }
}
