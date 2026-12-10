//! Speech through speech.cpp: SPEECH_LANGUAGE_MODELS names, per language, the model that recognizes it;
//! SPEAKER_SPEECH_LANGUAGE_MODELS overrides it for the speaker (a model, or "" for none: the selected
//! engine), a language it does not name being the same as the microphone (`assigned`).
//! Each model has a `speech.exe serve` of its own (a server takes one recognition model), started in
//! the background the first time an utterance needs it (the model installed). Until it is ready, and
//! whenever it cannot be used, the selected engine takes the utterance: the transcriber asks `api()`
//! for each one (transcriber.rs), so the table, the device and the language apply from the next
//! utterance without restarting the microphone or the speaker.
//!
//! The state the UI sees (`speech_server_state`) is the servers' together: "starting" while one
//! starts, else "ready" while one runs, else "unavailable" when one failed (start_failed / crashed) or
//! an utterance needed a model that is not installed while no server ran (model_missing), else "stopped".
//! Beside it, `models` has the state of each model on its own: every model that has a server or that
//! either table names. A model with a server is that server's state (Starting: "starting",
//! Running: "ready", Failed: "unavailable" with its reason). One without a server is "unavailable" /
//! "model_missing" once an utterance needed it and it was not installed (until its next utterance finds it
//! installed and starts it, or the table changes), else "stopped". The push goes out when the aggregate or
//! any model changes.
use super::basic::validated;
use super::features::gguf_model_ok;
use super::audio::Kind;
use super::App;
use crate::asr::{ApiError, WhisperApi, SERVER_UNAVAILABLE, TIMEOUT};
use crate::errors;
use crate::ipc::{self, Reply};
use crate::local_server::{start_speech_server, LocalServer};
use crate::logs;
use crate::net::Http;
use crate::pyjson::py_str;
use crate::transcriber::SpeechRoute;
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
        Self { slots: vec![], next_token: 0, missing: false, missing_models: BTreeSet::new(), told: state_json(STOPPED, BTreeMap::new()) }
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
    /// the pushes (the printed lines of a test are its thread's; the server is started on another)
    #[cfg(test)]
    pushed: Mutex<Vec<(String, Value)>>,
    /// the aggregate (state, reason) `take_pushed` saw last
    #[cfg(test)]
    seen: Mutex<Value>,
}

impl Default for SpeechCpp {
    fn default() -> Self {
        Self { inner: Mutex::default(), start: Mutex::new(Arc::new(start_speech_server)), #[cfg(test)] pushed: Mutex::default(), #[cfg(test)] seen: Mutex::new(json!({"state": "stopped", "reason": null})) }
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

/// The error pushed once when speech.cpp cannot be used (the selected engine keeps transcribing)
fn tell(app: &App, model: &str, reason: &str) {
    ipc::log(format!("speech.cpp is unavailable ({reason}, {model}); the selected transcription engine is used"));
    let reply = errors::error_response("TRANSCRIPTION_SPEECH_UNAVAILABLE", Value::Null, Some(json!({"reason": reason})), None);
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
        state_json(g.state(), g.models(&assigned_models(app)))
    }

    pub fn state_json(&self, app: &App) -> Value {
        Self::view(&self.inner.lock().unwrap(), app)
    }

    /// The API of the server of the model `assigned` to `language` on that side, None when the
    /// selected engine takes the utterance (see `serve`)
    pub fn api(&self, app: &App, speaker: bool, language: &str) -> Option<WhisperApi> {
        let model = weights::speech_model(&assigned(app, speaker, language)?)?;
        self.serve(app, model)
    }

    /// The server of `model` for one utterance, None when the selected engine takes it: the model is
    /// not installed, speech.cpp cannot be used, or the server is not ready yet (it is being started:
    /// never waited for here, the audio thread must go on)
    fn serve(&self, app: &App, model: &'static CatalogModel) -> Option<WhisperApi> {
        let mut g = self.inner.lock().unwrap();
        let api = self.serve_locked(&mut g, app, model);
        self.publish(&mut g, app);
        api
    }

    fn serve_locked(&self, g: &mut Inner, app: &App, model: &'static CatalogModel) -> Option<WhisperApi> {
        if let Some(slot) = g.slots.iter_mut().find(|s| s.model.id == model.id) {
            let Phase::Running(r) = &mut slot.phase else { return None };
            if r.server.is_running() {
                // the request carries the name the server knows the model by (GGUF's own), not the catalog's id
                return Some(WhisperApi { http: r.http.clone(), api_key: String::new(), base_url: r.server.base_url(),
                                         model: model.speech_name.clone().unwrap_or_default(),
                                         engine_name: format!("speech.cpp:{}", model.id), minimal_request: true,
                                         takes_language: model.takes_language });
            }
            ipc::log("speech.cpp server ended");
            self.crashed(g, app, model);
            return None;
        }
        if !gguf_model_ok(app, model) {
            g.missing_models.insert(model.id.clone());
            // another model's server running is no reason to tell: it is told when no server runs
            if g.slots.iter().all(|s| matches!(s.phase, Phase::Failed(_))) && !std::mem::replace(&mut g.missing, true) {
                tell(app, &model.id, "model_missing");
            }
            return None;
        }
        g.missing = false;
        g.missing_models.remove(&model.id);
        self.start_slot(g, app, model);
        None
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
        let device = app.config.get_str("SELECTED_SPEECH_DEVICE");
        ipc::log(format!("speech.cpp server of {} starting ({device}); the selected engine takes its languages until it is ready", model.id));
        let spawned = std::thread::Builder::new().name("speech-server-start".into()).spawn(move || {
            let Some(app) = me.upgrade() else { return };
            let start = app.speech.start.lock().unwrap().clone();
            let started = (|| {
                let path = model.dir(&app.config.env().path_local).join(&model.weights.files[0].path);
                let log = app.config.env().path_local.join("logs").join(format!("speech_server_{}.log", model.id));
                let server = start(&app.model.resources.speech_exe(), &path, &device, &log)?;
                Ok::<_, anyhow::Error>(Running { server, http: Http::local()? })
            })();
            let mut g = app.speech.inner.lock().unwrap();
            let Some(slot) = g.slots.iter_mut().find(|s| s.model.id == model.id && s.token == token && matches!(s.phase, Phase::Starting)) else {
                // the table or the device changed meanwhile: this server is not wanted (dropped: killed)
                return;
            };
            match started {
                Ok(running) => {
                    ipc::log(format!("speech.cpp server of {} ready (port {})", model.id, running.server.port()));
                    slot.phase = Phase::Running(running);
                }
                Err(e) => {
                    logs::error("speech.cpp server start", &format!("{e:#}"));
                    slot.phase = Phase::Failed("start_failed");
                    tell(&app, &model.id, "start_failed");
                }
            }
            app.speech.publish(&mut g, &app);
        });
        if let Err(e) = spawned {
            logs::error("speech.cpp server start", &e);
            if let Some(slot) = g.slots.iter_mut().find(|s| s.model.id == model.id) {
                slot.phase = Phase::Failed("start_failed");
            }
            tell(app, &model.id, "start_failed");
        }
    }

    /// Every server stopped and every state forgotten: the next utterance that needs one starts it again
    /// (the device changed, the app's end)
    pub fn stop(&self, app: &App) {
        self.retain(app, |_| false);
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

/// The model speech.cpp recognizes `language` with on that side (None: the selected engine does):
/// the speaker's own table first (a model, or "" for none), else the microphone's
pub fn assigned(app: &App, speaker: bool, language: &str) -> Option<String> {
    let own = if speaker { app.config.get("SPEAKER_SPEECH_LANGUAGE_MODELS")[language].as_str().map(String::from) } else { None };
    own.or_else(|| app.config.get("SPEECH_LANGUAGE_MODELS")[language].as_str().map(String::from)).filter(|id| !id.is_empty())
}

/// Every model either table names (in use: kept, listed in the state, not deleted)
pub fn assigned_models(app: &App) -> BTreeSet<String> {
    TABLES.iter().flat_map(|k| app.config.get(k).as_object().cloned().unwrap_or_default().into_values())
        .filter_map(|v| v.as_str().filter(|id| !id.is_empty()).map(String::from)).collect()
}

const TABLES: [&str; 2] = ["SPEECH_LANGUAGE_MODELS", "SPEAKER_SPEECH_LANGUAGE_MODELS"];

/// For the microphone and the speaker: (the language, its model) when its utterances go to speech.cpp
/// (one candidate language with a model assigned on that side)
pub fn routes(app: &App) -> [Option<(String, String)>; 2] {
    [Kind::Mic, Kind::Speaker].map(|kind| match super::audio::candidates(app, kind).as_slice() {
        [(language, _)] => assigned(app, kind == Kind::Speaker, language).map(|m| (language.clone(), m)),
        _ => None,
    })
}

/// After the languages changed (the swap): a side that went to speech.cpp `before` and now goes to the
/// selected engine is told (never silently), with its new language
pub fn tell_unassigned(app: &App, before: &[Option<(String, String)>; 2]) {
    let after = routes(app);
    for (i, kind) in [Kind::Mic, Kind::Speaker].into_iter().enumerate() {
        let (Some((_, model)), None) = (&before[i], &after[i]) else { continue };
        let language = match super::audio::candidates(app, kind).as_slice() { [(l, _)] => json!(l), _ => Value::Null };
        ipc::log(format!("speech.cpp: the {} no longer has a model for {language} (was {model}); the selected engine is used", kind.label()));
        let details = json!({"source": kind.label(), "language": language, "model": model});
        let reply = errors::error_response("TRANSCRIPTION_SPEECH_NOT_ASSIGNED", Value::Null, Some(details), None);
        push(app, reply.status, "error_speech_server", reply.result);
    }
}

/// The transcriber's way to the app's servers, for the microphone or the speaker (`.1`)
pub struct Route(pub Weak<App>, pub bool);

impl SpeechRoute for Route {
    fn api(&self, language: &str) -> Option<WhisperApi> {
        let app = self.0.upgrade()?;
        app.speech.api(&app, self.1, language)
    }

    fn done(&self, api: &WhisperApi, failure: Option<&ApiError>) {
        if let Some(app) = self.0.upgrade() {
            app.speech.done(&app, api, failure);
        }
    }
}

// ----------------------------------------------------------------------------------- handlers

/// A table is set: the servers of models neither table names stop, a failed one is tried again at the next need
fn set_table(app: &App, key: &str, data: Data) -> Result<Reply> {
    let before = app.config.get(key);
    let reply = validated(app, key, data.unwrap_or(Value::Null))?;
    if reply.status == 200 && app.config.get(key) != before {
        let named = assigned_models(app);
        app.speech.retain(app, |id| named.contains(id));
    }
    Ok(reply)
}

pub fn set_speech_language_models(app: &App, data: Data) -> Result<Reply> {
    set_table(app, "SPEECH_LANGUAGE_MODELS", data)
}

pub fn set_speaker_speech_language_models(app: &App, data: Data) -> Result<Reply> {
    set_table(app, "SPEAKER_SPEECH_LANGUAGE_MODELS", data)
}

/// {language: the speech.cpp models of the catalog that recognize it, in the catalog's order}, installed or not
pub fn get_selectable_speech_language_models(_: &App, _: Data) -> Result<Reply> {
    let mut languages = Map::new();
    for m in weights::catalog().iter().filter(|m| m.family == weights::Family::Speech) {
        for language in &m.speech_languages {
            languages.entry(language.clone()).or_insert_with(|| json!([])).as_array_mut().unwrap().push(json!(m.id));
        }
    }
    Ok(Reply::ok(Value::Object(languages)))
}

pub fn get_speech_server_state(app: &App, _: Data) -> Result<Reply> {
    Ok(Reply::ok(app.speech.state_json(app)))
}

/// The device the servers are started with: when it changed, the next utterance that needs one starts it again
pub fn set_selected_speech_device(app: &App, data: Data) -> Result<Reply> {
    let before = app.config.get("SELECTED_SPEECH_DEVICE");
    let reply = validated(app, "SELECTED_SPEECH_DEVICE", json!(py_str(&data.unwrap_or(Value::Null))))?;
    if reply.status == 200 && app.config.get("SELECTED_SPEECH_DEVICE") != before {
        app.speech.stop(app);
    }
    Ok(reply)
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

    fn map(app: &App, table: Value) -> Reply {
        set_speech_language_models(app, Some(table)).unwrap()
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

    #[test]
    fn nothing_starts_for_a_language_without_a_model() {
        let app = super::super::test_app(9);
        let _model = fake::Model::install(&app);
        let (start, count) = fake::starter(&["ok"]);
        app.speech.set_start(start);
        assert!(app.speech.api(&app, false, "Japanese").is_none());
        map(&app, json!({"Japanese": HAAS}));
        assert!(app.speech.api(&app, false, "English").is_none());
        assert_eq!(count.load(Ordering::SeqCst), 0);
        assert_eq!(agg(&app.speech.state_json(&app)), json!({"state": "stopped", "reason": null}));
        assert_eq!(pushes(&app), (vec![], vec![]));
    }

    /// No model of the table is installed: the first utterance that needs one tells it once (the error,
    /// and the state "unavailable" for model_missing); once it is installed the server starts
    #[test]
    fn a_missing_model_is_told_once_and_nothing_starts() {
        let app = super::super::test_app(9);
        let (start, count) = fake::starter(&["ok"]);
        app.speech.set_start(start);
        map(&app, json!({"Japanese": HAAS}));
        pushes(&app);
        assert!(app.speech.api(&app, false, "Japanese").is_none() && app.speech.api(&app, false, "Japanese").is_none());
        let (states, errors) = pushes(&app);
        assert_eq!(states, [state("unavailable", json!("model_missing"))]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0]["error_code"], json!("TRANSCRIPTION_SPEECH_UNAVAILABLE"));
        assert_eq!(errors[0]["details"], json!({"reason": "model_missing"}));
        assert_eq!(errors[0]["category"], json!("transcription"));
        assert_eq!(count.load(Ordering::SeqCst), 0);
        assert_eq!(agg(&app.speech.state_json(&app)), json!({"state": "unavailable", "reason": "model_missing"}));
        // once it is installed the server starts, with no change of the table
        let _model = fake::Model::install(&app);
        assert!(app.speech.api(&app, false, "Japanese").is_none());
        wait_for("the server", || app.speech.api(&app, false, "Japanese").is_some());
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert_eq!(pushes(&app), (vec![state("starting", Value::Null), state("ready", Value::Null)], vec![]));
        app.speech.stop(&app);
    }

    /// stopped -> starting -> ready, the API of a ready server, and back to stopped when the table
    /// empties, the device changes (the next need starts one with it) or the app ends
    #[test]
    fn the_state_follows_the_server_and_it_stops_with_the_table_and_the_device() {
        let app = super::super::test_app(9);
        let _model = fake::Model::install(&app);
        let (start, count) = fake::starter(&["ok"]);
        app.speech.set_start(start);
        map(&app, json!({"Japanese": HAAS}));
        assert_eq!(pushes(&app), (vec![], vec![]));
        // not ready: the selected engine takes this one
        assert!(app.speech.api(&app, false, "Japanese").is_none());
        assert_eq!(agg(&app.speech.state_json(&app)), json!({"state": "starting", "reason": null}));
        wait_for("the server", || app.speech.api(&app, false, "Japanese").is_some());
        let api = app.speech.api(&app, false, "Japanese").unwrap();
        // the request carries the name the server knows the model by
        assert!(api.minimal_request && !api.takes_language && api.model == "Haas-ja-v1.0" && api.api_key.is_empty() && api.base_url.starts_with("http://127.0.0.1:"));
        assert_eq!(api.engine_name, "speech.cpp:haas-ja-v1.0");
        let pid = app.speech.pid(HAAS).unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert_eq!(agg(&app.speech.state_json(&app)), json!({"state": "ready", "reason": null}));
        assert_eq!(get_speech_server_state(&app, None).unwrap().result, app.speech.state_json(&app));
        // the same table again, or another language of a model that is in it: the server goes on
        map(&app, json!({"Japanese": HAAS}));
        assert_eq!(set_selected_speech_device(&app, Some(json!("auto"))).unwrap().status, 200);
        assert_eq!(app.speech.pid(HAAS), Some(pid));
        // another device: stopped, and the next need starts one; a device that is not one changes nothing
        assert_eq!(set_selected_speech_device(&app, Some(json!("cpu"))).unwrap().result, json!("cpu"));
        assert_eq!(app.speech.pid(HAAS), None);
        assert_eq!(agg(&app.speech.state_json(&app)), json!({"state": "stopped", "reason": null}));
        assert_eq!(set_selected_speech_device(&app, Some(json!("gpu"))).unwrap().status, 400);
        wait_for("the server", || app.speech.api(&app, false, "Japanese").is_some());
        assert_eq!(count.load(Ordering::SeqCst), 2);
        // the table empty: stopped, and nothing starts
        assert_eq!(map(&app, json!({})).result, json!({}));
        assert_eq!(app.speech.pid(HAAS), None);
        assert!(app.speech.api(&app, false, "Japanese").is_none());
        assert_eq!(count.load(Ordering::SeqCst), 2);
        let (states, errors) = pushes(&app);
        assert_eq!(states, [state("starting", Value::Null), state("ready", Value::Null), state("stopped", Value::Null),
                            state("starting", Value::Null), state("ready", Value::Null), state("stopped", Value::Null)]);
        assert_eq!(errors, Vec::<Value>::new());
        // the app's end: nothing is left to stop, nothing is pushed
        app.speech.stop(&app);
        assert_eq!(pushes(&app), (vec![], vec![]));
    }

    /// Each model has a server of its own, started at its first need; a model that is not installed
    /// costs nothing while another server runs; a table without a model stops its server only
    #[test]
    fn each_model_has_its_own_server() {
        let app = super::super::test_app(9);
        let [ja, en] = fake::models() else { panic!() };
        let _ja = fake::Model::install_of(&app, ja);
        let (start, count) = fake::starter(&["ok"]);
        app.speech.set_start(start);
        assert!(app.speech.serve(&app, ja).is_none());
        wait_for("the first server", || app.speech.serve(&app, ja).is_some());
        // the second model is not installed: the selected engine takes its languages; nothing is told, the first goes on
        assert!(app.speech.serve(&app, en).is_none());
        assert_eq!(agg(&app.speech.state_json(&app)), json!({"state": "ready", "reason": null}));
        let _en = fake::Model::install_of(&app, en);
        assert!(app.speech.serve(&app, en).is_none());
        wait_for("the second server", || app.speech.serve(&app, en).is_some());
        assert_eq!(count.load(Ordering::SeqCst), 2);
        let (a, b) = (app.speech.serve(&app, ja).unwrap(), app.speech.serve(&app, en).unwrap());
        assert_ne!(a.base_url, b.base_url);
        assert_eq!((a.model.as_str(), b.model.as_str()), ("Name-fake-ja", "Name-fake-en"));
        assert_eq!((a.engine_name.as_str(), b.engine_name.as_str()), ("speech.cpp:fake-ja", "speech.cpp:fake-en"));
        let (states, errors) = pushes(&app);
        assert_eq!(states, [state("starting", Value::Null), state("ready", Value::Null), state("starting", Value::Null), state("ready", Value::Null)]);
        assert_eq!(errors, Vec::<Value>::new());
        // the table keeps one: the other's server stops, state stays ready
        let pid = app.speech.pid("fake-ja");
        app.speech.retain(&app, |id| id == "fake-ja");
        assert_eq!((app.speech.pid("fake-ja"), app.speech.pid("fake-en")), (pid, None));
        assert_eq!(pushes(&app), (vec![], vec![]));
        app.speech.retain(&app, |_| false);
        assert_eq!(pushes(&app).0, [state("stopped", Value::Null)]);
    }

    /// `models` follows each model that has a server (fake-ja, fake-en): a push goes out whenever any
    /// entry changes, also when the aggregate does not
    #[test]
    fn the_state_has_each_models_own_state() {
        let app = super::super::test_app(9);
        let [ja, en] = fake::models() else { panic!() };
        let _ja = fake::Model::install_of(&app, ja);
        let (start, _) = fake::starter(&["ok"]);
        app.speech.set_start(start);
        let seen = |app: &App| app.speech.drain_states().iter().map(per_model).collect::<Vec<_>>();
        assert_eq!(app.speech.state_json(&app)["models"], json!({}));
        // the server of fake-ja starts; fake-en is not installed and not in the table (it is no entry: a server
        // that is not there, a model the table does not name)
        assert!(app.speech.serve(&app, ja).is_none());
        wait_for("the first server", || app.speech.serve(&app, ja).is_some());
        assert!(app.speech.serve(&app, en).is_none());
        assert_eq!(seen(&app), [json!({"fake-ja": "starting"}), json!({"fake-ja": "ready"})]);
        // installed: the next need starts it, and its entry is the server's
        let _en = fake::Model::install_of(&app, en);
        assert!(app.speech.serve(&app, en).is_none());
        wait_for("the second server", || app.speech.serve(&app, en).is_some());
        assert_eq!(seen(&app), [json!({"fake-ja": "ready", "fake-en": "starting"}), json!({"fake-ja": "ready", "fake-en": "ready"})]);
        // one model's server goes: its entry (no longer in the table either) is gone, the other stays
        app.speech.retain(&app, |id| id == "fake-ja");
        assert_eq!(seen(&app), [json!({"fake-ja": "ready"})]);
        app.speech.retain(&app, |_| false);
        assert_eq!(seen(&app), [json!({})]);
    }

    /// The models the table names are there from the table on: stopped until needed, model_missing once it
    /// was and the model is not installed, the server's state after; a table change adds and drops entries
    #[test]
    fn the_models_of_the_table_are_listed_before_they_have_a_server() {
        let app = super::super::test_app(9);
        let (start, _) = fake::starter(&["ok"]);
        app.speech.set_start(start);
        let seen = |app: &App| app.speech.drain_states().iter().map(per_model).collect::<Vec<_>>();
        map(&app, json!({"Japanese": HAAS}));
        assert_eq!(seen(&app), [json!({HAAS: "stopped"})]);
        assert_eq!(get_speech_server_state(&app, None).unwrap().result["models"], json!({HAAS: {"state": "stopped", "reason": null}}));
        // the model is not installed: needed, it is model_missing (and the aggregate with it)
        assert!(app.speech.api(&app, false, "Japanese").is_none());
        assert_eq!(seen(&app), [json!({HAAS: "unavailable/model_missing"})]);
        let pushed = app.speech.state_json(&app);
        assert_eq!(pushed, json!({"state": "unavailable", "reason": "model_missing", "models": {HAAS: {"state": "unavailable", "reason": "model_missing"}}}));
        // a second model that is installed: its server runs while the first is missing (the aggregate is ready)
        let _haas = fake::Model::install(&app);
        map(&app, json!({"Japanese": HAAS, "English": QWEN}));
        seen(&app);
        assert!(app.speech.api(&app, false, "Japanese").is_none());
        wait_for("the server", || app.speech.api(&app, false, "Japanese").is_some());
        assert!(app.speech.api(&app, false, "English").is_none());
        assert_eq!(seen(&app), [json!({HAAS: "starting", QWEN: "stopped"}), json!({HAAS: "ready", QWEN: "stopped"}), json!({HAAS: "ready", QWEN: "unavailable/model_missing"})]);
        assert_eq!(agg(&app.speech.state_json(&app)), json!({"state": "ready", "reason": null}));
        // the table changes: the entries go with it (the old need is forgotten)
        map(&app, json!({}));
        assert_eq!(seen(&app), [json!({})]);
        assert_eq!(app.speech.state_json(&app), json!({"state": "stopped", "reason": null, "models": {}}));
    }

    /// A connection failure: the server is started once more; a second failure before it served anything
    /// ends the use of it (told once); a failure of another kind only costs the utterance
    #[test]
    fn a_failing_server_is_restarted_once_then_given_up() {
        let app = super::super::test_app(9);
        let _model = fake::Model::install(&app);
        let (start, count) = fake::starter(&["ok"]);
        app.speech.set_start(start);
        map(&app, json!({"Japanese": HAAS}));
        app.speech.api(&app, false, "Japanese");
        wait_for("the server", || app.speech.api(&app, false, "Japanese").is_some());
        let api = app.speech.api(&app, false, "Japanese").unwrap();
        // not a crash
        app.speech.done(&app, &api, Some(&SERVER_ERROR));
        assert!(app.speech.pid(HAAS).is_some());
        pushes(&app);
        app.speech.done(&app, &api, Some(&SERVER_UNAVAILABLE));
        assert_eq!(app.speech.pid(HAAS), None);
        assert_eq!(agg(&app.speech.state_json(&app)), json!({"state": "starting", "reason": null}));
        wait_for("the restarted server", || app.speech.api(&app, false, "Japanese").is_some());
        assert_eq!(count.load(Ordering::SeqCst), 2);
        let api = app.speech.api(&app, false, "Japanese").unwrap();
        // a request that worked: a later failure is a first one again
        app.speech.done(&app, &api, None);
        assert!(!app.speech.restarted(HAAS));
        app.speech.done(&app, &api, Some(&SERVER_UNAVAILABLE));
        wait_for("the second restart", || app.speech.api(&app, false, "Japanese").is_some());
        assert_eq!(count.load(Ordering::SeqCst), 3);
        let api = app.speech.api(&app, false, "Japanese").unwrap();
        // and the one after it, with nothing served in between
        assert_eq!(pushes(&app).1.len(), 0);
        app.speech.done(&app, &api, Some(&TIMEOUT));
        let (states, errors) = pushes(&app);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0]["details"], json!({"reason": "crashed"}));
        assert_eq!(states.last(), Some(&state("unavailable", json!("crashed"))));
        assert!(app.speech.api(&app, false, "Japanese").is_none() && app.speech.api(&app, false, "Japanese").is_none());
        assert_eq!((count.load(Ordering::SeqCst), app.speech.failed(HAAS)), (3, Some("crashed")));
        assert_eq!(pushes(&app), (vec![], vec![]));
        // the table changed and back: a new run
        map(&app, json!({}));
        assert_eq!(app.speech.failed(HAAS), None);
        assert_eq!(agg(&app.speech.state_json(&app)), json!({"state": "stopped", "reason": null}));
        map(&app, json!({"Japanese": HAAS}));
        app.speech.api(&app, false, "Japanese");
        wait_for("the server", || app.speech.api(&app, false, "Japanese").is_some());
        assert_eq!(count.load(Ordering::SeqCst), 4);
        app.speech.stop(&app);
    }

    #[test]
    fn a_server_that_cannot_start_is_unavailable_and_not_tried_again() {
        let app = super::super::test_app(9);
        let _model = fake::Model::install(&app);
        let count = Arc::new(AtomicUsize::new(0));
        let counted = count.clone();
        app.speech.set_start(Arc::new(move |_, _, _, _| {
            counted.fetch_add(1, Ordering::SeqCst);
            anyhow::bail!("no speech.exe")
        }));
        map(&app, json!({"Japanese": HAAS}));
        pushes(&app);
        app.speech.api(&app, false, "Japanese");
        wait_for("the failure", || app.speech.failed(HAAS).is_some());
        for _ in 0..3 {
            assert!(app.speech.api(&app, false, "Japanese").is_none());
        }
        assert_eq!(count.load(Ordering::SeqCst), 1);
        let (states, errors) = pushes(&app);
        assert_eq!(states, [state("starting", Value::Null), state("unavailable", json!("start_failed"))]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0]["details"], json!({"reason": "start_failed"}));
        // a change of the table tries again
        map(&app, json!({}));
        map(&app, json!({"Japanese": HAAS}));
        app.speech.api(&app, false, "Japanese");
        wait_for("the second failure", || count.load(Ordering::SeqCst) == 2 && app.speech.failed(HAAS).is_some());
    }

    /// The table: a model of the catalog that recognizes the language, installed or not; anything else is
    /// refused as a setting of another kind is, with the value sent, and the table stays
    #[test]
    fn the_table_is_checked_and_the_models_are_listed_by_language() {
        let app = super::super::test_app(9);
        assert_eq!(get_speech_language_models_value(&app), json!({}));
        let ok = map(&app, json!({"Japanese": HAAS}));
        assert_eq!((ok.status, ok.result), (200, json!({"Japanese": HAAS})));
        for bad in [json!({"Japanese": "no-such-model"}), json!({"English": HAAS}), json!({"Klingon": HAAS}), json!({"Japanese": "base"}),
                    json!({"Japanese": "nllb-200-distilled-600M-ct2-int8"}), json!({"Japanese": 1}), json!({"Japanese": null}),
                    json!(["Japanese"]), json!("Japanese"), json!(null)] {
            let refused = map(&app, bad.clone());
            assert_eq!((refused.status, refused.result["error_code"].clone(), refused.result["data"].clone()),
                       (400, json!("VALIDATION_CONFIG_VALUE_INVALID"), bad.clone()), "{bad}");
            assert_eq!(get_speech_language_models_value(&app), json!({"Japanese": HAAS}));
        }
        assert_eq!(set_speech_language_models(&app, None).unwrap().status, 400);
        assert_eq!(get_selectable_speech_language_models(&app, None).unwrap().result["Japanese"],
                   json!([HAAS, "qwen3-asr-1.7b", "cohere-transcribe-2.0", "cohere-transcribe-2.0-q4k", "cohere-transcribe-2.0-nano"]));
        assert_eq!(get_selectable_speech_language_models(&app, None).unwrap().result["English"],
                   json!(["qwen3-asr-1.7b", "cohere-transcribe-2.0", "cohere-transcribe-2.0-q4k", "cohere-transcribe-2.0-nano"]));
        assert_eq!(get_speech_server_state(&app, None).unwrap().result,
                   json!({"state": "stopped", "reason": null, "models": {HAAS: {"state": "stopped", "reason": null}}}));
    }

    /// The speaker's own table: a language it names (a model, or "" for none) is its own, any other
    /// is the microphone's; "" only there. Both tables' models are listed, kept and in use
    #[test]
    fn the_speaker_has_its_own_table_over_the_microphones() {
        let app = super::super::test_app(9);
        map(&app, json!({"Japanese": HAAS, "English": QWEN}));
        let speaker = |t: Value| set_speaker_speech_language_models(&app, Some(t)).unwrap();
        assert_eq!(speaker(json!({"Japanese": ""})).status, 200);
        assert_eq!((assigned(&app, false, "Japanese"), assigned(&app, true, "Japanese")), (Some(HAAS.into()), None));
        assert_eq!(assigned(&app, true, "English"), Some(QWEN.into()));
        assert_eq!(speaker(json!({"Japanese": QWEN})).status, 200);
        assert_eq!(assigned(&app, true, "Japanese"), Some(QWEN.into()));
        // checked as the microphone's table is ("" allowed only here)
        for bad in [json!({"English": HAAS}), json!({"Japanese": "base"}), json!({"Japanese": null}), json!("Japanese")] {
            assert_eq!(speaker(bad.clone()).status, 400, "{bad}");
        }
        assert_eq!(map(&app, json!({"Japanese": ""})).status, 400);
        assert_eq!(app.config.get("SPEAKER_SPEECH_LANGUAGE_MODELS"), json!({"Japanese": QWEN}));
        // a model only the speaker's table names: listed, and in use
        map(&app, json!({}));
        assert_eq!(per_model(&app.speech.state_json(&app)), json!({QWEN: "stopped"}));
        assert_eq!(assigned_models(&app), BTreeSet::from([QWEN.to_string()]));
        speaker(json!({}));
        assert_eq!(app.speech.state_json(&app)["models"], json!({}));
    }

    /// The microphone and the speaker each go to the server of their own model for the same language
    #[test]
    fn the_microphone_and_the_speaker_use_their_own_models() {
        let app = super::super::test_app(9);
        let _haas = fake::Model::install(&app);
        let _qwen = fake::Model::install_of(&app, weights::model(QWEN).unwrap());
        let (start, count) = fake::starter(&["ok"]);
        app.speech.set_start(start);
        map(&app, json!({"Japanese": HAAS}));
        set_speaker_speech_language_models(&app, Some(json!({"Japanese": QWEN}))).unwrap();
        wait_for("the microphone's server", || app.speech.api(&app, false, "Japanese").is_some());
        wait_for("the speaker's server", || app.speech.api(&app, true, "Japanese").is_some());
        assert_eq!(app.speech.api(&app, false, "Japanese").unwrap().engine_name, format!("speech.cpp:{HAAS}"));
        assert_eq!(app.speech.api(&app, true, "Japanese").unwrap().engine_name, format!("speech.cpp:{QWEN}"));
        assert_eq!(count.load(Ordering::SeqCst), 2);
        // none on the speaker: its server stops, the microphone's goes on
        let pid = app.speech.pid(HAAS);
        set_speaker_speech_language_models(&app, Some(json!({"Japanese": ""}))).unwrap();
        assert_eq!((app.speech.pid(HAAS), app.speech.pid(QWEN)), (pid, None));
        assert!(app.speech.api(&app, true, "Japanese").is_none());
        app.speech.stop(&app);
    }

    /// The swap: a side that went to speech.cpp and now has no model for its new language is told
    /// (TRANSCRIPTION_SPEECH_NOT_ASSIGNED with the side and the language); one that keeps a model is not
    #[test]
    fn a_side_left_without_a_model_by_the_swap_is_told() {
        let app = super::super::test_app(9);
        let swap = |app: &App| super::super::engines::swap_your_language_and_target_language(app, None).unwrap();
        // the defaults: you Japanese, the target English
        map(&app, json!({"Japanese": HAAS}));
        pushes(&app);
        assert_eq!(routes(&app), [Some(("Japanese".into(), HAAS.into())), None]);
        swap(&app);
        // the microphone hears English now (no model), the speaker Japanese (the microphone's model)
        assert_eq!(routes(&app), [None, Some(("Japanese".into(), HAAS.into()))]);
        let told = pushes(&app).1;
        assert_eq!(told.len(), 1, "{told:?}");
        assert_eq!(told[0]["error_code"], json!("TRANSCRIPTION_SPEECH_NOT_ASSIGNED"));
        assert_eq!(told[0]["details"], json!({"source": "mic", "language": "English", "model": HAAS}));
        // none on the speaker for Japanese: back, the microphone has it again and the speaker loses nothing
        set_speaker_speech_language_models(&app, Some(json!({"Japanese": ""}))).unwrap();
        assert_eq!(routes(&app), [None, None]);
        swap(&app);
        assert_eq!(pushes(&app).1, Vec::<Value>::new());
        // the speaker's English has a model of its own; swapped, neither side has one for its new language
        set_speaker_speech_language_models(&app, Some(json!({"Japanese": "", "English": QWEN}))).unwrap();
        assert_eq!(routes(&app), [Some(("Japanese".into(), HAAS.into())), Some(("English".into(), QWEN.into()))]);
        swap(&app);
        let told: Vec<Value> = pushes(&app).1.into_iter().map(|t| t["details"].clone()).collect();
        assert_eq!(told, [json!({"source": "mic", "language": "English", "model": HAAS}),
                          json!({"source": "speaker", "language": "Japanese", "model": QWEN})]);
    }

    fn get_speech_language_models_value(app: &App) -> Value {
        app.config.get("SPEECH_LANGUAGE_MODELS")
    }
}
