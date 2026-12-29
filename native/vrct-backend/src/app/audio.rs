//! The microphone and the speaker (model.py's MicSession / SpeakerSession / AudioLifecycleWorker,
//! device_manager.py and controller.py's audio handlers): one recorder per device for the
//! transcription and the volume meter, the device lists and their changes, the automatic
//! selection, and VRChat's mute.
use super::pipeline;
use super::{current, App};
use crate::devices::{self, Snapshot, NO_DEVICE, NO_HOST};
use crate::errors;
use crate::ipc::{self, Reply};
use crate::logs;
use crate::osc::OscEvent;
use crate::pyjson::py_str;
use crate::recorder::{Failure, Recorder, Segmenting, STOP_TIMEOUT};
use crate::transcriber::{Engine, Transcriber, Transcript};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::Duration;
use vrct_audio::endpoints::{ActiveEndpointTracker, DeviceWatcher, Flow};

type Data = Option<Value>;

const MONITOR_WAIT: Duration = Duration::from_secs(2);

// ------------------------------------------------------------------------------------ worker

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct WorkerState {
    queue: VecDeque<(Option<&'static str>, Job)>,
    pending: HashSet<&'static str>,
    stopped: bool,
}

/// AudioLifecycleWorker: device changes run one at a time on their own thread, so the device
/// monitor never waits. A coalesce key drops a job while the same one waits to start.
pub struct Worker {
    state: Arc<(Mutex<WorkerState>, Condvar)>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Worker {
    fn new(name: &str) -> Self {
        let state: Arc<(Mutex<WorkerState>, Condvar)> = Arc::default();
        let s = state.clone();
        let thread = std::thread::Builder::new().name(name.into()).spawn(move || loop {
            let job = {
                let mut st = s.0.lock().unwrap();
                loop {
                    if let Some((key, job)) = st.queue.pop_front() {
                        if let Some(key) = key {
                            st.pending.remove(key);
                        }
                        break job;
                    }
                    if st.stopped {
                        return;
                    }
                    st = s.1.wait(st).unwrap();
                }
            };
            job();
        }).ok();
        Self { state, thread: Mutex::new(thread) }
    }

    /// False when stopped or the same key is waiting
    pub fn enqueue(&self, key: Option<&'static str>, job: impl FnOnce() + Send + 'static) -> bool {
        let mut st = self.state.0.lock().unwrap();
        if st.stopped || key.is_some_and(|k| !st.pending.insert(k)) {
            return false;
        }
        st.queue.push_back((key, Box::new(job)));
        self.state.1.notify_one();
        true
    }

    /// No jobs from now on; the ones queued still run, and are waited for.
    fn stop(&self) {
        {
            let mut st = self.state.0.lock().unwrap();
            if st.stopped {
                return;
            }
            st.stopped = true;
            self.state.1.notify_all();
        }
        if let Some(thread) = self.thread.lock().unwrap().take() {
            let _ = thread.join();
        }
    }
}

/// A job on the worker that needs the app
fn enqueue(app: &App, worker: &Worker, key: Option<&'static str>, job: fn(&App)) {
    let me = app.me();
    worker.enqueue(key, move || {
        if let Some(app) = me.upgrade() {
            job(&app);
        }
    });
}

// ----------------------------------------------------------------------------------- session

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Mic,
    Speaker,
}

impl Kind {
    pub(super) fn label(self) -> &'static str {
        match self {
            Kind::Mic => "mic",
            Kind::Speaker => "speaker",
        }
    }

    pub(super) fn x(self) -> &'static str {
        match self {
            Kind::Mic => "MIC",
            Kind::Speaker => "SPEAKER",
        }
    }

    fn session(self, app: &App) -> &Mutex<Session> {
        match self {
            Kind::Mic => &app.audio.mic,
            Kind::Speaker => &app.audio.speaker,
        }
    }
}

/// The pipeline's failure told once per start (_pipeline_error_started / _notified)
#[derive(Default)]
struct ErrorGate {
    started: AtomicBool,
    notified: AtomicBool,
    #[cfg(test)]
    cleanup_pushes: Mutex<Vec<Value>>,
}

struct Running {
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<()>,
}

/// _AudioDeviceSession: the recorder of one device, for the features on (transcript, energy).
/// Its mutex is the lifecycle lock (mic_lifecycle_lock / speaker_lifecycle_lock).
pub struct Session {
    kind: Kind,
    transcript: bool,
    energy: bool,
    recorder: Option<Arc<Recorder>>,
    transcribing: Option<Running>,
    active_device: Option<String>,
    generation: u64,
    gate: Arc<ErrorGate>,
    /// how the running transcription was made (a change of it starts the session again)
    plan: Option<super::speech::Plan>,
}

static GENERATIONS: AtomicU64 = AtomicU64::new(0);

/// What the session tells the controller (transcript_fnc)
enum Event {
    /// {"text": False}: no device
    NoDevice,
    Text(Transcript, bool),
    Failure(Failure),
}

impl Session {
    fn new(kind: Kind) -> Self {
        Self { kind, transcript: false, energy: false, recorder: None, transcribing: None, active_device: None, generation: 0,
               gate: Arc::default(), plan: None }
    }

    fn running(&self) -> bool {
        self.recorder.is_some()
    }

    /// _resolve_device: the device to record, None when there is none
    fn resolve_device(&self, app: &App, device: Option<String>) -> Option<String> {
        if let Some(device) = device {
            return (device != NO_DEVICE).then_some(device);
        }
        let snapshot = devices::snapshot();
        let (name, valid) = match self.kind {
            Kind::Mic => {
                let host = app.config.get_str("SELECTED_MIC_HOST");
                let name = app.config.get_str("SELECTED_MIC_DEVICE");
                let valid = snapshot.mic_devices(&host).is_some_and(|devices| devices.contains(&name));
                (name, valid)
            }
            Kind::Speaker => {
                let name = app.config.get_str("SELECTED_SPEAKER_DEVICE");
                let valid = devices::valid_speaker(&name, &snapshot.speaker);
                (name, valid)
            }
        };
        (name != NO_DEVICE && valid).then_some(name)
    }

    /// reconfigure: Some(true) on, Some(false) off, None as is. Nothing happens when the
    /// features and the device are the same and it runs.
    fn reconfigure(&mut self, app: &App, transcript: Option<bool>, energy: Option<bool>, device: Option<String>) -> Result<()> {
        let (t, e) = (transcript.unwrap_or(self.transcript), energy.unwrap_or(self.energy));
        let resolved = self.resolve_device(app, device);
        let unchanged = t == self.transcript && e == self.energy && resolved == self.active_device;
        if unchanged && (!(t || e) || self.running()) {
            return Ok(());
        }
        self.stop();
        self.transcript = t;
        self.energy = e;
        if t || e {
            self.start(app, resolved)?;
        }
        Ok(())
    }

    fn pause(&self) {
        if let Some(r) = &self.recorder {
            r.pause();
        }
    }

    fn resume(&self) {
        if let Some(r) = &self.recorder {
            r.resume();
        }
    }

    fn start(&mut self, app: &App, device: Option<String>) -> Result<()> {
        let kind = self.kind;
        let Some(device) = device else {
            if self.transcript {
                transcript_event(app, kind, Event::NoDevice);
            }
            if self.energy {
                energy_event(app, kind, None);
            }
            self.transcript = false;
            self.energy = false;
            self.active_device = None;
            return Ok(());
        };
        self.active_device = Some(device.clone());
        self.generation = GENERATIONS.fetch_add(1, Ordering::SeqCst) + 1;
        self.gate = Arc::default();
        let gate = self.gate.clone();
        // told through transcript_fnc, which only a transcription has
        let tell = self.transcript;
        let fail = |session: &mut Session, failure: Failure, error: anyhow::Error| -> anyhow::Error {
            logs::error(&format!("{} start ({})", kind.label(), failure.code), &format!("{error:#}"));
            let failure = if session.stop() { Failure::new("CLEANUP_TIMEOUT", "cleanup") } else { failure };
            if tell {
                notify(app, kind, &gate, failure);
            }
            error
        };
        let opened = create_recorder(app, kind, &device, self.transcript, self.energy).or_else(|e| {
            // the selected device does not open: the default one is selected (and told) instead
            let Some(default) = default_device(kind, &device) else { return Err(e) };
            logs::error(&format!("open {} {device:?}", kind.label()), &format!("{e:#}"));
            ipc::log(format!("{} device {device:?} could not be opened; the default {:?} is selected", capitalized(kind), default.1));
            select_device(app, kind, &default)?;
            self.active_device = Some(default.1.clone());
            create_recorder(app, kind, &default.1, self.transcript, self.energy)
        });
        let recorder = match opened {
            Ok(r) => Arc::new(r),
            Err(e) => return Err(fail(self, Failure::new("AUDIO_OPEN_ERROR", "recording"), e)),
        };
        self.recorder = Some(recorder.clone());
        if !self.transcript {
            return Ok(());
        }
        let plan = super::speech::plan(app, kind);
        let transcriber = match create_transcriber(app, kind, &recorder, &plan) {
            Ok(t) => t,
            Err(e) => return Err(fail(self, Failure::new("TRANSCRIBER_INIT_ERROR", "asr"), e)),
        };
        self.plan = Some(plan);
        let stop = Arc::new(AtomicBool::new(false));
        let (me, generation, flag) = (app.me(), self.generation, stop.clone());
        let thread = std::thread::Builder::new().name(format!("{}-transcription", kind.label()))
            .spawn(move || send_transcripts(me, kind, generation, gate, recorder, transcriber, flag))?;
        self.transcribing = Some(Running { stop, thread });
        Ok(())
    }

    /// _stop: everything stopped and released; true when something did not stop in time
    fn stop(&mut self) -> bool {
        let mut timed_out = false;
        if let Some(Running { stop, thread }) = self.transcribing.take() {
            stop.store(true, Ordering::SeqCst);
            if thread.thread().id() != std::thread::current().id() && !join(thread, STOP_TIMEOUT) {
                timed_out = true;
                ipc::log(format!("{} transcription thread did not terminate within timeout", capitalized(self.kind)));
            }
        }
        if let Some(recorder) = self.recorder.take() {
            if !recorder.stop() {
                timed_out = true;
                ipc::log(format!("{} recorder did not stop within timeout", capitalized(self.kind)));
            }
            recorder.clear_phrases();
        }
        self.active_device = None;
        self.transcript = false;
        self.energy = false;
        self.plan = None;
        timed_out
    }

    /// The transcription started again when its plan is not the one the settings give now
    fn follow_plan(&mut self, app: &App) {
        if self.transcribing.is_none() || self.plan.as_ref() == Some(&super::speech::plan(app, self.kind)) {
            return;
        }
        let energy = self.energy;
        self.stop();
        (self.transcript, self.energy) = (true, energy);
        let device = self.resolve_device(app, None);
        match self.start(app, device) {
            Ok(()) if self.kind == Kind::Mic => apply_mute(app, self),
            Ok(()) => {}
            Err(e) => logs::error(&format!("restart {} transcription", self.kind.label()), &format!("{e:#}")),
        }
    }
}

/// After a change of the engines, the speech.cpp models or the languages: a running transcription that
/// would now be made otherwise is started again on its worker, and the routes are told
pub(super) fn follow_transcription_plans(app: &App) {
    enqueue(app, &app.audio.mic_worker, Some("mic_follow_plan"), |a| a.audio.mic.lock().unwrap().follow_plan(a));
    enqueue(app, &app.audio.speaker_worker, Some("speaker_follow_plan"), |a| a.audio.speaker.lock().unwrap().follow_plan(a));
    super::speech::publish_routes(app);
}

/// The default device to move to when `device` does not open: (host, device), or None when there
/// is no other device
fn default_device(kind: Kind, device: &str) -> Option<(String, String)> {
    if kind == Kind::Speaker && vrct_audio::devices::application_exe(device).is_some() {
        return None;
    }
    let s = devices::snapshot();
    let default = match kind {
        Kind::Mic => s.default_mic,
        Kind::Speaker => (String::new(), s.default_speaker),
    };
    (default.1 != NO_DEVICE && default.1 != device).then_some(default)
}

/// The selection moved to `device` and told to the UI (as when a selected device goes away)
fn select_device(app: &App, kind: Kind, (host, device): &(String, String)) -> Result<()> {
    match kind {
        Kind::Mic => update_selected_mic_device(app, host, device),
        Kind::Speaker => update_selected_speaker_device(app, device),
    }
}

fn capitalized(kind: Kind) -> &'static str {
    match kind {
        Kind::Mic => "Mic",
        Kind::Speaker => "Speaker",
    }
}

fn join(thread: std::thread::JoinHandle<()>, timeout: Duration) -> bool {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = thread.join();
        let _ = tx.send(());
    });
    rx.recv_timeout(timeout).is_ok()
}

fn int(app: &App, name: &str) -> i64 {
    app.config.get(name).as_i64().unwrap_or_default()
}

fn float(app: &App, name: &str) -> f64 {
    app.config.get(name).as_f64().unwrap_or_default()
}

/// _create_recorder: the energy threshold, or VAD when it is on; the record timeout at most the
/// phrase timeout
fn create_recorder(app: &App, kind: Kind, device: &str, transcript: bool, energy: bool) -> Result<Recorder> {
    let x = kind.x();
    let record_timeout = float(app, &format!("{x}_RECORD_TIMEOUT")).min(float(app, &format!("{x}_PHRASE_TIMEOUT")));
    let segmenting = if app.config.get_bool(&format!("{x}_ENABLE_VAD")) {
        Segmenting::Vad { silero: crate::recorder::silero_dir(&app.model.resources.dir) }
    } else {
        Segmenting::Energy { threshold: float(app, &format!("{x}_THRESHOLD")),
                             dynamic: app.config.get_bool(&format!("{x}_AUTOMATIC_THRESHOLD")) }
    };
    let on_energy: Option<Box<dyn Fn(u32) + Send>> = energy.then(|| {
        let me = app.me();
        Box::new(move |e: u32| {
            if let Some(app) = me.upgrade() {
                energy_event(&app, kind, Some(e));
            }
        }) as Box<dyn Fn(u32) + Send>
    });
    Recorder::start(device, segmenting, record_timeout, kind.label(), transcript, on_energy, Arc::new(ipc::log))
        .map_err(|e| anyhow!(e))
}

/// The transcription engine's key, model or URL (_resolve_api_transcription_kwargs)
fn auth(app: &App, engine: &str) -> String {
    app.config.get("TRANSCRIPTION_AUTH_KEYS").get(engine).and_then(Value::as_str).unwrap_or_default().to_string()
}

/// A local Whisper selection stays local even when its GGML weight has yet to be downloaded.
pub(crate) fn engine_named(app: &App, engine: &str) -> Result<Engine> {
    let s = |name: &str| app.config.get(name).as_str().unwrap_or_default().to_string();
    let http = app.model.http.clone();
    Ok(match engine {
        "Whisper" => {
            let model = crate::weights::model(&app.config.get_str("WHISPER_WEIGHT_TYPE"))
                .filter(|m| m.is_whisper_ggml()).ok_or_else(|| anyhow!("unknown Whisper model"))?;
            let session = super::speech::WhisperSession::new(app);
            app.speech.follow_sides(app);
            if let Err(Some(reason)) = app.speech.serve(app, model) {
                return Err(anyhow!("whisper.cpp {}: {reason}", model.id));
            }
            Engine::WhisperCpp(session)
        }
        engine @ ("Groq_Whisper" | "OpenAI_Whisper" | "Custom_Whisper") => {
            let (base_url, model) = match engine {
                "Groq_Whisper" => ("https://api.groq.com/openai/v1".into(), s("SELECTED_GROQ_WHISPER_MODEL")),
                "OpenAI_Whisper" => ("https://api.openai.com/v1".into(), s("SELECTED_OPENAI_WHISPER_MODEL")),
                _ => (s("TRANSCRIPTION_CUSTOM_URL"), s("SELECTED_CUSTOM_WHISPER_MODEL")),
            };
            Engine::Api(crate::asr::WhisperApi { http, api_key: auth(app, engine), base_url, model, engine_name: engine.into(), minimal_request: false, takes_language: false })
        }
        "Deepgram" => {
            let model = s("SELECTED_DEEPGRAM_MODEL");
            let languages = app.config.get("DEEPGRAM_MODEL_LANGUAGES").get(&model).and_then(Value::as_array)
                .map(|l| l.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
            Engine::Deepgram(crate::asr::Deepgram { http, api_key: auth(app, "Deepgram"), model, model_languages: languages })
        }
        _ => Engine::Google,
    })
}

/// _create_transcriber, as the side's plan says: its engine, its speech.cpp model (the server is started
/// here and not waited for; a model that is not installed or a server that failed is an error), or the
/// fallback engine (told), or none
fn create_transcriber(app: &App, kind: Kind, recorder: &Recorder, plan: &super::speech::Plan) -> Result<Transcriber> {
    use super::speech::Plan;
    let x = kind.x();
    let engine = match plan {
        Plan::Engine(engine) => engine_named(app, engine)?,
        Plan::Speech { model, language, country } => {
            let model = crate::weights::speech_model(model).ok_or_else(|| anyhow!("unknown speech.cpp model {model}"))?;
            // a server that failed before is tried again by a session that starts
            app.speech.follow_sides(app);
            if let Err(Some(reason)) = app.speech.serve(app, model) {
                return Err(anyhow!("speech.cpp {}: {reason}", model.id));
            }
            Engine::Speech(Box::new(super::speech::Handle { app: app.me(), model, name: format!("speech.cpp:{}", model.id),
                                                            candidate: (language.clone(), country.clone()) }))
        }
        Plan::Fallback { engine, .. } => {
            super::speech::tell_fallback(app, kind, plan);
            match engine {
                Some(engine) => engine_named(app, engine)?,
                None => Engine::Idle,
            }
        }
    };
    Ok(Transcriber::new(kind.label(), kind == Kind::Speaker, recorder, float(app, &format!("{x}_PHRASE_TIMEOUT")),
                        int(app, &format!("{x}_MAX_PHRASES")).max(0) as usize,
                        app.config.get_bool(&format!("{x}_ENABLE_VAD")), engine, app.model.http.clone()))
}

/// The side's engine and its model, as telemetry may send them: the Whisper weight, the API's model
/// (a Custom engine's model is the user's own text: "custom"), none for Google
pub(super) fn transcription_engine_and_model(app: &App, kind: Kind) -> (String, String) {
    let engine = app.config.get_str(&format!("{}_TRANSCRIPTION_ENGINE", kind.x()));
    let model = match engine.as_str() {
        "Whisper" => super::speech::side_model(app, kind).map_or_else(|| app.config.get_str("WHISPER_WEIGHT_TYPE"), |m| m.id.clone()),
        "Groq_Whisper" => app.config.get_str("SELECTED_GROQ_WHISPER_MODEL"),
        "OpenAI_Whisper" => app.config.get_str("SELECTED_OPENAI_WHISPER_MODEL"),
        "Custom_Whisper" => "custom".into(),
        "Deepgram" => app.config.get_str("SELECTED_DEEPGRAM_MODEL"),
        _ => String::new(),
    };
    (engine, model)
}

/// The candidate languages: yours for the microphone, the targets for the speaker (enabled ones)
pub(super) fn candidates(app: &App, kind: Kind) -> Vec<(String, String)> {
    let setting = if kind == Kind::Mic { "SELECTED_YOUR_LANGUAGES" } else { "SELECTED_TARGET_LANGUAGES" };
    let tab = py_str(&app.config.get("SELECTED_TAB_NO"));
    app.config.get(setting).get(&tab).and_then(Value::as_object).into_iter().flatten()
        .filter(|(_, v)| v["enable"] == json!(true))
        .map(|(_, v)| (v["language"].as_str().unwrap_or_default().into(), v["country"].as_str().unwrap_or_default().into()))
        .collect()
}

/// sendTranscript, until stopped: the recorder's failure or the engine's stops the session
fn send_transcripts(me: Weak<App>, kind: Kind, generation: u64, gate: Arc<ErrorGate>, recorder: Arc<Recorder>,
                    mut transcriber: Transcriber, stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::SeqCst) {
        let Some(app) = me.upgrade() else { return };
        if let Some(failure) = recorder.take_error() {
            let _ = pipeline_error(&app, kind, generation, gate, failure);
            break;
        }
        // muted: what was gathered before goes and nothing is transcribed until resumed
        if recorder.is_paused() {
            transcriber.clear();
            recorder.clear_phrases();
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        let x = kind.x();
        let hints = app.config.get("TRANSCRIPTION_HINT_WORDS");
        let hint_words: Vec<_> = hints.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let result = transcriber.transcribe_queue(&recorder, &app.model.transcription_lang, &candidates(&app, kind),
                                                  float(&app, &format!("{x}_AVG_LOGPROB")), float(&app, &format!("{x}_NO_SPEECH_PROB")),
                                                  int(&app, &format!("{x}_NO_REPEAT_NGRAM_SIZE")).max(0) as usize,
                                                  &hint_words, &|l| ipc::log(l));
        if let Err(failure) = result {
            let _ = pipeline_error(&app, kind, generation, gate, failure);
            break;
        }
        // a transcription that finished after the mute is not told
        if recorder.is_paused() {
            transcriber.clear();
            continue;
        }
        while let Some(t) = transcriber.take_transcript() {
            transcript_event(&app, kind, Event::Text(t, transcriber.last_recognition_error));
        }
    }
    recorder.clear_phrases();
}

/// _handle_pipeline_error: once per start; the session is stopped on another thread, then told
fn pipeline_error(app: &App, kind: Kind, generation: u64, gate: Arc<ErrorGate>, failure: Failure)
                  -> Option<std::thread::JoinHandle<()>> {
    if gate.started.swap(true, Ordering::SeqCst) {
        return None;
    }
    let me = app.me();
    std::thread::Builder::new().name(format!("{}-transcription-error-cleanup", kind.label())).spawn(move || {
        let Some(app) = me.upgrade() else { return };
        let timed_out = {
            let mut session = kind.session(&app).lock().unwrap();
            // a session started again since is not this one
            session.generation == generation && session.stop()
        };
        let failure = if timed_out { Failure { code: "CLEANUP_TIMEOUT", stage: "cleanup", ..failure } } else { failure };
        notify(&app, kind, &gate, failure);
        #[cfg(test)]
        {
            // The test IPC collector is local to the thread that emits the pushes.
            *gate.cleanup_pushes.lock().unwrap() = ipc::take_printed();
        }
    }).ok()
}

fn notify(app: &App, kind: Kind, gate: &ErrorGate, failure: Failure) {
    if !gate.notified.swap(true, Ordering::SeqCst) {
        transcript_event(app, kind, Event::Failure(failure));
    }
}

// ------------------------------------------------------------------------- controller side

/// micMessage / speakerMessage
fn transcript_event(app: &App, kind: Kind, event: Event) {
    if let Err(e) = handle_transcript(app, kind, event) {
        logs::error(&format!("{} message", kind.label()), &format!("{e:#}"));
    }
}

fn handle_transcript(app: &App, kind: Kind, event: Event) -> Result<()> {
    let recognition_error = match &event {
        Event::Failure(_) => true,
        Event::Text(_, error) => *error,
        Event::NoDevice => false,
    };
    // muted in VRChat: what the microphone heard is dropped
    if kind == Kind::Mic && !recognition_error && muted_by_vrchat(app) {
        return Ok(());
    }
    if recognition_error {
        // telemetry: which engine stopped or failed, at which stage (no message text)
        let (code, stage) = match &event {
            Event::Failure(f) => (f.code, f.stage),
            _ => ("TRANSCRIPTION_RECOGNITION_FAILED", "asr"),
        };
        let (engine, model) = transcription_engine_and_model(app, kind);
        app.model.telemetry.track_error_detail(code, &json!({"source": kind.label(), "stage": stage, "engine": engine, "model": model}));
        let payload = match &event {
            Event::Failure(f) => {
                disable_after_pipeline_error(app, kind)?;
                let mut payload = json!({"error_code": f.code, "stage": f.stage, "source": kind.label(),
                                         "message": errors::message(f.code), "recoverable": false});
                if let Some(reason) = f.google {
                    let mut message = format!("Google speech recognition stopped. {reason}");
                    if f.code == "CLEANUP_TIMEOUT" {
                        message.push_str(&format!(" {}.", errors::message(f.code)));
                    }
                    payload["message"] = json!(message);
                    payload["google_failure"] = json!(reason);
                }
                payload
            }
            _ => json!({"message": format!("{} speech recognition request failed. Check your network connection.", capitalized(kind)),
                        "data": null}),
        };
        return app.run(200, "transcription_recognition_error", payload);
    }
    match event {
        // the same error code as the volume check, so the UI shows its device message
        Event::NoDevice => app.run_error("error_device", if kind == Kind::Mic { "DEVICE_NO_MIC" } else { "DEVICE_NO_SPEAKER" }, Value::Null),
        // the VR keyboard's microphone: what was heard goes into its text, to be sent from there
        Event::Text(t, _) if !t.text.is_empty() && kind == Kind::Mic && super::keyboard::keyboard_dictating(app) => {
            super::keyboard::dictated(app, &t.text);
            Ok(())
        }
        Event::Text(t, _) if !t.text.is_empty() => {
            let spec = if kind == Kind::Mic { &pipeline::MIC } else { &pipeline::SPEAKER };
            pipeline::process(app, spec, &t.text, t.language.as_deref(), None, Some(t.asr_ms as i64)).map(|_| ())
        }
        _ => Ok(()),
    }
}

/// _disableTranscriptionAfterPipelineError: the stopped transcription is off in the settings and the UI
fn disable_after_pipeline_error(app: &App, kind: Kind) -> Result<()> {
    let (name, endpoint, default) = match kind {
        Kind::Mic => ("ENABLE_TRANSCRIPTION_SEND", "disable_transcription_send", "/set/disable/transcription_send"),
        Kind::Speaker => ("ENABLE_TRANSCRIPTION_RECEIVE", "disable_transcription_receive", "/set/disable/transcription_receive"),
    };
    app.config.set(name, json!(false))?;
    app.run_or(200, endpoint, default, json!(false));
    if kind == Kind::Mic {
        super::keyboard::transcription_stopped(app);
    }
    Ok(())
}

/// progressBarMicEnergy / progressBarSpeakerEnergy (None: no device)
fn energy_event(app: &App, kind: Kind, energy: Option<u32>) {
    let result = match (energy, kind) {
        (None, Kind::Mic) => app.run_error("error_device", "DEVICE_NO_MIC", Value::Null),
        (None, Kind::Speaker) => app.run_error("error_device", "DEVICE_NO_SPEAKER", Value::Null),
        (Some(e), Kind::Mic) => app.run(200, "check_mic_volume", json!(e)),
        (Some(e), Kind::Speaker) => app.run(200, "check_speaker_volume", json!(e)),
    };
    if let Err(e) = result {
        logs::error("energy", &format!("{e:#}"));
    }
}

/// A CUDA allocation that failed (detectVRAMError)
fn vram_error(error: &anyhow::Error) -> Option<String> {
    let text = format!("{error:#}");
    (text.contains("CUDA out of memory") || text.contains("CUBLAS_STATUS_ALLOC_FAILED")).then_some(text)
}

/// startTranscriptionSendMessage / ReceiveMessage: whether it started
fn start_transcription(app: &App, kind: Kind) -> Result<bool> {
    let (name, vram_code, vram_endpoint, endpoint, default) = match kind {
        Kind::Mic => ("ENABLE_TRANSCRIPTION_SEND", "TRANSCRIPTION_VRAM_MIC", "error_transcription_mic_vram_overflow",
                      "disable_transcription_send", "/set/disable/transcription_send"),
        Kind::Speaker => ("ENABLE_TRANSCRIPTION_RECEIVE", "TRANSCRIPTION_VRAM_SPEAKER", "error_transcription_speaker_vram_overflow",
                          "disable_transcription_receive", "/set/disable/transcription_receive"),
    };
    let mut session = kind.session(app).lock().unwrap();
    let started = session.reconfigure(app, Some(true), None, None).map(|()| {
        let on = session.transcript;
        if on && kind == Kind::Mic {
            apply_mute(app, &session);
        }
        on
    });
    match started {
        Ok(true) => Ok(true),
        Ok(false) => {
            app.config.set(name, json!(false))?;
            Ok(false)
        }
        Err(e) => {
            match vram_error(&e) {
                Some(message) => {
                    app.run_error(vram_endpoint, vram_code, json!(message))?;
                    let _ = session.reconfigure(app, Some(false), None, None);
                    if app.config.get_bool(name) {
                        app.run_or(200, endpoint, default, json!(false));
                    }
                }
                None => logs::error(&format!("start {} transcription", kind.label()), &format!("{e:#}")),
            }
            app.config.set(name, json!(false))?;
            Ok(false)
        }
    }
}

fn stop_transcription(app: &App, kind: Kind) -> Result<()> {
    kind.session(app).lock().unwrap().reconfigure(app, Some(false), None, None)
}

fn set_energy(app: &App, kind: Kind, on: bool) -> Result<()> {
    kind.session(app).lock().unwrap().reconfigure(app, None, Some(on), None)
}

/// reconfigureMicDevice / reconfigureSpeakerDevice: the session moves to the selected device
/// (the speaker's endpoint tracker waits meanwhile)
fn reopen(app: &App, kind: Kind) -> Result<()> {
    let tracker = (kind == Kind::Speaker).then(|| app.audio.monitor.tracker.lock().unwrap());
    if let Some(Some(t)) = tracker.as_deref() {
        t.pause();
    }
    let result = kind.session(app).lock().unwrap().reconfigure(app, None, None, None);
    if let Some(Some(t)) = tracker.as_deref() {
        t.resume();
    }
    result
}

/// VRChat's mute holds the microphone (mute sync on, muted). Not while the VR keyboard's microphone
/// types: it is turned on there on purpose, and what it hears is not sent until ↵
fn muted_by_vrchat(app: &App) -> bool {
    app.config.get_bool("VRC_MIC_MUTE_SYNC") && *app.model.mic_mute_status.lock().unwrap() == Some(true)
        && !super::keyboard::keyboard_dictating(app)
}

/// changeMicTranscriptStatus: paused while VRChat mutes (with mute sync on); the caller holds the lock
fn apply_mute(app: &App, session: &Session) {
    if muted_by_vrchat(app) {
        session.pause();
    } else {
        session.resume();
    }
}

pub fn change_mic_transcript_status(app: &App) -> Result<()> {
    apply_mute(app, &app.audio.mic.lock().unwrap());
    Ok(())
}

/// setMuteSelfStatus: VRChat's MuteSelf now
pub fn read_mute_self(app: &App) {
    *app.model.mic_mute_status.lock().unwrap() = app.model.osc.mute_self();
}

/// changeHandlerMute / changeHandlerAvatar (on the OSC receive thread: nothing waits here)
pub fn on_osc_event(app: &App, event: OscEvent) {
    if !app.config.get_bool("VRC_MIC_MUTE_SYNC") {
        return;
    }
    match event {
        OscEvent::MuteSelf(muted) => {
            let mut status = app.model.mic_mute_status.lock().unwrap();
            if *status == Some(!muted) {
                *status = Some(muted);
                enqueue(app, &app.audio.mic_worker, None, |a| {
                    let _ = change_mic_transcript_status(a);
                });
            }
        }
        // the avatar loaded: MuteSelf can be read now (on its own thread: an HTTP wait)
        OscEvent::AvatarChange => enqueue(app, &app.audio.avatar_worker, None, |a| {
            let mute = a.model.osc.mute_self();
            ipc::print_log("OSC: MuteSelf read on avatar change", &json!({"mute": mute}));
            let Some(mute) = mute else { return };
            let mut status = a.model.mic_mute_status.lock().unwrap();
            if *status == Some(mute) {
                return;
            }
            *status = Some(mute);
            drop(status);
            enqueue(a, &a.audio.mic_worker, None, |a| {
                let _ = change_mic_transcript_status(a);
            });
        }),
    }
}

/// _initVrcMicMuteSync: MuteSelf when VRChat is already up (else on its avatar change)
pub fn init_vrc_mic_mute_sync(app: &App) -> Result<()> {
    read_mute_self(app);
    if app.model.mic_mute_status.lock().unwrap().is_some() {
        change_mic_transcript_status(app)?;
    }
    Ok(())
}

// --------------------------------------------------------------------------- device monitor

#[derive(Default)]
struct Flags {
    list: bool,
    mic_auto: bool,
    speaker_auto: bool,
}

/// DeviceManager's monitoring and the speaker's endpoint tracker
pub struct Monitor {
    flags: Mutex<Flags>,
    /// prev_*: the lists last told to the UI (empty at first, as in Python)
    prev: Mutex<Snapshot>,
    last_speaker_list: Mutex<Vec<String>>,
    speaker_selection: Mutex<()>,
    running: Mutex<Option<Running>>,
    notified: Arc<(Mutex<bool>, Condvar)>,
    tracker: Mutex<Option<ActiveEndpointTracker>>,
}

impl Default for Monitor {
    fn default() -> Self {
        Self {
            flags: Mutex::default(),
            prev: Mutex::new(Snapshot {
                mic: vec![(NO_HOST.into(), vec![NO_DEVICE.into()])],
                default_mic: (NO_HOST.into(), NO_DEVICE.into()),
                speaker: vec![NO_DEVICE.into()],
                default_speaker: NO_DEVICE.into(),
            }),
            running: Mutex::new(None),
            speaker_selection: Mutex::default(),
            last_speaker_list: Mutex::new(vec![NO_DEVICE.into()]),
            notified: Arc::default(),
            tracker: Mutex::new(None),
        }
    }
}

fn notify_monitor(notified: &(Mutex<bool>, Condvar)) {
    *notified.0.lock().unwrap() = true;
    notified.1.notify_all();
}

/// _syncMonitoringLifecycleLocked: the monitor runs while any of the flags is on
fn sync_monitoring(app: &App, flags: &MutexGuard<Flags>) {
    let mut running = app.audio.monitor.running.lock().unwrap();
    if flags.list || flags.mic_auto || flags.speaker_auto {
        if running.as_ref().is_some_and(|r| !r.thread.is_finished()) {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let (me, flag) = (app.me(), stop.clone());
        if let Ok(thread) = std::thread::Builder::new().name("device_monitoring".into()).spawn(move || monitoring(me, flag)) {
            *running = Some(Running { stop, thread });
        }
    } else if let Some(r) = running.take() {
        r.stop.store(true, Ordering::SeqCst);
        notify_monitor(&app.audio.monitor.notified);
        let _ = join(r.thread, Duration::from_millis(500));
    }
}

fn set_flag(app: &App, set: impl FnOnce(&mut Flags)) {
    let mut flags = app.audio.monitor.flags.lock().unwrap();
    set(&mut flags);
    sync_monitoring(app, &flags);
}

/// monitoring: a device change (or every 2 s without the change notifications) reads the devices again
fn monitoring(me: Weak<App>, stop: Arc<AtomicBool>) {
    let notified = match me.upgrade() {
        Some(app) => app.audio.monitor.notified.clone(),
        None => return,
    };
    let n = notified.clone();
    let watcher = DeviceWatcher::start(move || notify_monitor(&n))
        .map_err(|e| logs::error("device watcher", &e)).ok();
    while !stop.load(Ordering::SeqCst) {
        let was_notified = {
            let mut flag = notified.0.lock().unwrap();
            *flag = false;
            let (mut flag, _) = notified.1.wait_timeout_while(flag, MONITOR_WAIT, |f| !*f).unwrap();
            std::mem::take(&mut *flag)
        };
        if stop.load(Ordering::SeqCst) {
            break;
        }
        if !was_notified && watcher.is_some() {
            continue;
        }
        let Some(app) = me.upgrade() else { break };
        let (mic_auto, speaker_auto) = {
            let f = app.audio.monitor.flags.lock().unwrap();
            (f.mic_auto, f.speaker_auto)
        };
        if mic_auto {
            enqueue(&app, &app.audio.mic_worker, None, stop_access_mic);
        }
        let now = devices::update();
        let restart_speaker = speaker_auto && (was_notified || {
            let prev = app.audio.monitor.prev.lock().unwrap();
            prev.default_speaker != now.default_speaker || prev.loopbacks().ne(now.loopbacks())
        });
        if restart_speaker {
            enqueue(&app, &app.audio.speaker_worker, None, stop_access_speaker);
        }
        notice_changes(&app, &now, mic_auto, speaker_auto);
        if mic_auto {
            enqueue(&app, &app.audio.mic_worker, None, restart_access_mic);
        }
        if restart_speaker {
            enqueue(&app, &app.audio.speaker_worker, None, restart_access_speaker);
        }
    }
    drop(watcher);
}

/// _applyDeviceDiffs + noticeUpdateDevices
fn notice_changes(app: &App, now: &Snapshot, mic_auto: bool, speaker_auto: bool) {
    let mut prev = app.audio.monitor.prev.lock().unwrap();
    let default_mic = prev.default_mic.1 != now.default_mic.1;
    let default_speaker = prev.default_speaker != now.default_speaker;
    let hosts = |s: &Snapshot| s.mic.iter().map(|(h, _)| h.clone()).collect::<Vec<_>>();
    let host_list = hosts(&prev) != hosts(now);
    let mic_list = prev.mic != now.mic;
    let speaker_list = prev.speaker != now.speaker;
    let loopbacks_changed = prev.loopbacks().ne(now.loopbacks());
    *prev = now.clone();
    drop(prev);
    let log = |r: Result<()>| {
        if let Err(e) = r {
            logs::error("device change", &format!("{e:#}"));
        }
    };
    if default_mic && mic_auto {
        log(update_selected_mic_device(app, &now.default_mic.0, &now.default_mic.1));
    }
    if host_list {
        log(push_mic_host_list(app));
    }
    if mic_list {
        log(update_mic_device_list(app));
    }
    if default_speaker || loopbacks_changed {
        let _selection = app.audio.monitor.speaker_selection.lock().unwrap();
        if default_speaker && speaker_auto && app.config.get_bool("AUTO_SPEAKER_SELECT") {
            log(update_selected_speaker_device(app, &now.default_speaker));
        }
        if loopbacks_changed {
            log(sync_speaker_selection(app));
        }
    }
    if speaker_list {
        log(speaker_device_list(app, false).map(drop));
    }
}

/// The microphone's transcription runs: VRCT's microphone is on, or the VR keyboard types with it
fn mic_transcribing(app: &App) -> bool {
    app.config.get_bool("ENABLE_TRANSCRIPTION_SEND") || super::keyboard::keyboard_dictating(app)
}

/// The VR keyboard's microphone: the session started (VRCT's switch untouched), and VRChat's mute
/// lets it through. Whether it runs
pub fn start_mic_for_keyboard(app: &App) -> bool {
    let started = {
        let mut session = app.audio.mic.lock().unwrap();
        if session.transcript {
            Ok(true)
        } else {
            session.reconfigure(app, Some(true), None, None).map(|()| session.transcript)
        }
    };
    match started {
        Ok(true) => {
            let _ = change_mic_transcript_status(app);
            true
        }
        Ok(false) => false,
        Err(e) => {
            match vram_error(&e) {
                Some(message) => {
                    let _ = app.run_error("error_transcription_mic_vram_overflow", "TRANSCRIPTION_VRAM_MIC", json!(message));
                }
                None => logs::error("start mic transcription for the keyboard", &format!("{e:#}")),
            }
            let _ = app.audio.mic.lock().unwrap().reconfigure(app, Some(false), None, None);
            false
        }
    }
}

/// The VR keyboard's microphone done: the session stops unless VRCT's microphone is on (then
/// VRChat's mute holds it again)
pub fn release_mic_for_keyboard(app: &App) -> Result<()> {
    if app.config.get_bool("ENABLE_TRANSCRIPTION_SEND") {
        change_mic_transcript_status(app)
    } else {
        stop_transcription(app, Kind::Mic)
    }
}

fn stop_access_mic(app: &App) {
    if mic_transcribing(app) {
        let _ = stop_transcription(app, Kind::Mic);
    }
    if app.config.get_bool("ENABLE_CHECK_ENERGY_SEND") {
        let _ = set_energy(app, Kind::Mic, false);
    }
}

fn stop_access_speaker(app: &App) {
    if app.config.get_bool("ENABLE_TRANSCRIPTION_RECEIVE") {
        let _ = stop_transcription(app, Kind::Speaker);
    }
    if app.config.get_bool("ENABLE_CHECK_ENERGY_RECEIVE") {
        let _ = set_energy(app, Kind::Speaker, false);
    }
}

fn restart_access_mic(app: &App) {
    if app.config.get_bool("ENABLE_TRANSCRIPTION_SEND") {
        let _ = start_transcription(app, Kind::Mic);
    } else if super::keyboard::keyboard_dictating(app) && !start_mic_for_keyboard(app) {
        super::keyboard::transcription_stopped(app);
    }
    if app.config.get_bool("ENABLE_CHECK_ENERGY_SEND") {
        let _ = set_energy(app, Kind::Mic, true);
    }
}

fn restart_access_speaker(app: &App) {
    if app.config.get_bool("ENABLE_TRANSCRIPTION_RECEIVE") {
        let _ = start_transcription(app, Kind::Speaker);
    }
    if app.config.get_bool("ENABLE_CHECK_ENERGY_RECEIVE") {
        let _ = set_energy(app, Kind::Speaker, true);
    }
}

/// updateSelectedMicDevice
fn update_selected_mic_device(app: &App, host: &str, device: &str) -> Result<()> {
    app.config.set("SELECTED_MIC_HOST", json!(host))?;
    app.config.set("SELECTED_MIC_DEVICE", json!(device))?;
    app.run(200, "selected_mic_host", app.config.get("SELECTED_MIC_HOST"))?;
    app.run(200, "selected_mic_device", app.config.get("SELECTED_MIC_DEVICE"))
}

fn update_selected_speaker_device(app: &App, device: &str) -> Result<()> {
    app.config.set("SELECTED_SPEAKER_DEVICE", json!(device))?;
    app.run(200, "selected_speaker_device", json!(device))
}

fn mic_hosts() -> Vec<String> {
    devices::snapshot().mic.into_iter().map(|(h, _)| h).collect()
}

/// getListMicDevice: the selected host's microphones
fn mic_device_list(app: &App) -> Vec<String> {
    devices::snapshot().mic_devices(&app.config.get_str("SELECTED_MIC_HOST")).cloned().unwrap_or_else(|| vec![NO_DEVICE.into()])
}

fn push_mic_host_list(app: &App) -> Result<()> {
    app.run(200, "selectable_mic_host_list", json!(mic_hosts()))
}

/// updateMicDeviceList: a selection that went is moved (or the transcription stops), then the list
fn update_mic_device_list(app: &App) -> Result<()> {
    sync_mic_selection(app)?;
    app.run(200, "selectable_mic_device_list", json!(mic_device_list(app)))
}

fn speaker_device_list(app: &App, refresh_apps: bool) -> Result<Vec<String>> {
    let mut last = app.audio.monitor.last_speaker_list.lock().unwrap();
    let names = if refresh_apps { devices::refresh_speaker_apps() } else { devices::snapshot().speaker };
    if *last != names {
        app.run(200, "selectable_speaker_device_list", json!(names))?;
        last.clone_from(&names);
    }
    Ok(names)
}

/// _getAvailableDefaultMicSelection: the default microphone, else the first one
fn fallback_mic(s: &Snapshot) -> Option<(String, String)> {
    let listed = |host: &str, device: &str| host != NO_HOST && device != NO_DEVICE && s.mic_devices(host).is_some_and(|d| d.iter().any(|n| n == device));
    if listed(&s.default_mic.0, &s.default_mic.1) {
        return Some(s.default_mic.clone());
    }
    s.mic.iter().filter(|(h, _)| h != NO_HOST)
        .find_map(|(h, d)| d.iter().find(|n| *n != NO_DEVICE).map(|n| (h.clone(), n.clone())))
}

fn fallback_speaker(s: &Snapshot) -> Option<String> {
    if s.default_speaker != NO_DEVICE && s.speaker.contains(&s.default_speaker) {
        return Some(s.default_speaker.clone());
    }
    s.loopbacks().next().cloned()
}

/// _synchronizeMicSelectionAfterDeviceUpdate
fn sync_mic_selection(app: &App) -> Result<()> {
    let s = devices::snapshot();
    let (host, device) = (app.config.get_str("SELECTED_MIC_HOST"), app.config.get_str("SELECTED_MIC_DEVICE"));
    if host != NO_HOST && device != NO_DEVICE && s.mic_devices(&host).is_some_and(|d| d.contains(&device)) {
        return Ok(());
    }
    if let Some((h, d)) = fallback_mic(&s) {
        update_selected_mic_device(app, &h, &d)?;
        if !app.config.get_bool("AUTO_MIC_SELECT") && (mic_transcribing(app) || app.config.get_bool("ENABLE_CHECK_ENERGY_SEND")) {
            enqueue(app, &app.audio.mic_worker, Some("mic_device_fallback"), |a| {
                if let Err(e) = reopen(a, Kind::Mic) {
                    logs::error("mic device fallback", &format!("{e:#}"));
                }
            });
        }
        return Ok(());
    }
    if host != NO_HOST || device != NO_DEVICE {
        app.config.set("SELECTED_MIC_HOST", json!(NO_HOST))?;
        app.config.set("SELECTED_MIC_DEVICE", json!(NO_DEVICE))?;
        app.run(200, "selected_mic_host", json!(NO_HOST))?;
        app.run(200, "selected_mic_device", json!(NO_DEVICE))?;
    }
    disable_after_device_loss(app, Kind::Mic)
}

fn sync_speaker_selection(app: &App) -> Result<()> {
    let s = devices::snapshot();
    let device = app.config.get_str("SELECTED_SPEAKER_DEVICE");
    if device != NO_DEVICE && devices::valid_speaker(&device, &s.speaker) {
        return Ok(());
    }
    if let Some(d) = fallback_speaker(&s) {
        update_selected_speaker_device(app, &d)?;
        if !app.config.get_bool("AUTO_SPEAKER_SELECT")
            && (app.config.get_bool("ENABLE_TRANSCRIPTION_RECEIVE") || app.config.get_bool("ENABLE_CHECK_ENERGY_RECEIVE")) {
            enqueue(app, &app.audio.speaker_worker, Some("speaker_device_fallback"), |a| {
                if let Err(e) = reopen(a, Kind::Speaker) {
                    logs::error("speaker device fallback", &format!("{e:#}"));
                }
            });
        }
        return Ok(());
    }
    if device != NO_DEVICE {
        app.config.set("SELECTED_SPEAKER_DEVICE", json!(NO_DEVICE))?;
        app.run(200, "selected_speaker_device", json!(NO_DEVICE))?;
    }
    disable_after_device_loss(app, Kind::Speaker)
}

/// _disableAudioAfterDeviceLoss: the transcription and the meter go off (the session stops on the worker)
fn disable_after_device_loss(app: &App, kind: Kind) -> Result<()> {
    let (t_name, e_name, t_endpoint, t_default, e_endpoint, e_default) = match kind {
        Kind::Mic => ("ENABLE_TRANSCRIPTION_SEND", "ENABLE_CHECK_ENERGY_SEND", "disable_transcription_send",
                      "/set/disable/transcription_send", "disable_check_mic_threshold", "/set/disable/check_mic_threshold"),
        Kind::Speaker => ("ENABLE_TRANSCRIPTION_RECEIVE", "ENABLE_CHECK_ENERGY_RECEIVE", "disable_transcription_receive",
                          "/set/disable/transcription_receive", "disable_check_speaker_threshold", "/set/disable/check_speaker_threshold"),
    };
    let (transcription, energy) = (app.config.get_bool(t_name), app.config.get_bool(e_name));
    // the keyboard's microphone ends too
    let dictating = kind == Kind::Mic && super::keyboard::keyboard_dictating(app);
    if dictating {
        super::keyboard::transcription_stopped(app);
    }
    if !(transcription || energy || dictating) {
        return Ok(());
    }
    app.config.set(t_name, json!(false))?;
    app.config.set(e_name, json!(false))?;
    if transcription {
        app.run_or(200, t_endpoint, t_default, json!(false));
    }
    if energy {
        app.run_or(200, e_endpoint, e_default, json!(false));
    }
    let (worker, key): (&Worker, &'static str) = match kind {
        Kind::Mic => (&app.audio.mic_worker, "mic_device_loss_stop"),
        Kind::Speaker => (&app.audio.speaker_worker, "speaker_device_loss_stop"),
    };
    let me = app.me();
    worker.enqueue(Some(key), move || {
        if let Some(app) = me.upgrade() {
            let mut session = kind.session(&app).lock().unwrap();
            let _ = session.reconfigure(&app, Some(false), Some(false), None);
        }
    });
    Ok(())
}

/// The speaker that plays now (Auto Speaker Select): its loopback selected and recorded
fn on_active_speaker(app: &App, endpoint: Option<String>) {
    let Some(endpoint) = endpoint else { return };
    let s = devices::snapshot();
    let target = endpoint.trim();
    let loopback = format!("{target}{}", vrct_audio::devices::LOOPBACK_SUFFIX);
    let found = s.speaker.iter().find(|n| n.trim() == loopback)
        .or_else(|| s.loopbacks().find(|n| n.trim().starts_with(target)));
    let Some(device) = found.cloned() else { return };
    if let Err(e) = update_selected_speaker_device(app, &device) {
        logs::error("active speaker", &format!("{e:#}"));
    }
    enqueue(app, &app.audio.speaker_worker, Some("speaker_reconfigure"), |a| {
        if let Err(e) = reopen(a, Kind::Speaker) {
            logs::error("speaker reconfigure", &format!("{e:#}"));
        }
    });
}

/// applyAutoMicSelect: the lists and the default told now, then followed
fn apply_auto_mic_select(app: &App) -> Result<()> {
    let s = devices::update();
    push_mic_host_list(app)?;
    update_mic_device_list(app)?;
    update_selected_mic_device(app, &s.default_mic.0, &s.default_mic.1)?;
    set_flag(app, |f| f.mic_auto = true);
    Ok(())
}

fn apply_auto_speaker_select(app: &App) -> Result<()> {
    let s = devices::update();
    sync_speaker_selection(app)?;
    speaker_device_list(app, false)?;
    update_selected_speaker_device(app, &s.default_speaker)?;
    {
        let mut tracker = app.audio.monitor.tracker.lock().unwrap();
        if tracker.is_none() {
            let me = app.me();
            *tracker = Some(ActiveEndpointTracker::start(Flow::Render, move |name| {
                if let Some(app) = me.upgrade() {
                    on_active_speaker(&app, name);
                }
            }));
        }
    }
    set_flag(app, |f| f.speaker_auto = true);
    Ok(())
}

// ------------------------------------------------------------------------------------- state

/// The audio state of the app
pub struct Audio {
    pub mic: Mutex<Session>,
    pub speaker: Mutex<Session>,
    pub mic_worker: Worker,
    pub speaker_worker: Worker,
    /// the MuteSelf queries after an avatar change, one at a time
    pub avatar_worker: Worker,
    pub monitor: Monitor,
}

impl Default for Audio {
    fn default() -> Self {
        Self {
            mic: Mutex::new(Session::new(Kind::Mic)),
            speaker: Mutex::new(Session::new(Kind::Speaker)),
            mic_worker: Worker::new("mic_lifecycle_worker"),
            speaker_worker: Worker::new("speaker_lifecycle_worker"),
            avatar_worker: Worker::new("osc_avatar_query"),
            monitor: Monitor::default(),
        }
    }
}

/// init: the device lists followed, the automatic selections on
pub fn init_devices(app: &App) -> Result<()> {
    set_flag(app, |f| f.list = true);
    ipc::log("Init Auto Device Selection");
    if app.config.get_bool("AUTO_MIC_SELECT") {
        apply_auto_mic_select(app)?;
    }
    {
        let _selection = app.audio.monitor.speaker_selection.lock().unwrap();
        if app.config.get_bool("AUTO_SPEAKER_SELECT") {
            apply_auto_speaker_select(app)?;
        }
    }
    Ok(())
}

/// Controller.shutdown's audio part for one side. It waits for as long as that takes: init::shutdown
/// calls it on a thread of its own for each side, and goes on without it when it takes too long.
pub(super) fn shutdown(app: &App, kind: Kind) {
    set_flag(app, |f| *f = Flags::default());
    match kind {
        Kind::Mic => app.audio.mic_worker.stop(),
        Kind::Speaker => {
            app.audio.monitor.tracker.lock().unwrap().take();
            app.audio.speaker_worker.stop();
        }
    }
    kind.session(app).lock().unwrap().stop();
}

// ----------------------------------------------------------------------------------- handlers

pub fn get_mic_host_list(_: &App, _: Data) -> Result<Reply> {
    Ok(Reply::ok(json!(mic_hosts())))
}

pub fn get_mic_device_list(app: &App, _: Data) -> Result<Reply> {
    Ok(Reply::ok(json!(mic_device_list(app))))
}

pub fn get_speaker_device_list(app: &App, _: Data) -> Result<Reply> {
    Ok(Reply::ok(json!(speaker_device_list(app, true)?)))
}

/// setSelectedMicHost: the device kept when the host has it, else the host's first
pub fn set_selected_mic_host(app: &App, data: Data) -> Result<Reply> {
    let previous = app.config.get("SELECTED_MIC_DEVICE");
    app.config.set("SELECTED_MIC_HOST", data.unwrap_or(Value::Null))?;
    let list = mic_device_list(app);
    if list.iter().any(|d| json!(d) == previous) {
        app.config.set("SELECTED_MIC_DEVICE", previous)?;
    } else {
        app.config.set("SELECTED_MIC_DEVICE", json!(list.first().cloned().unwrap_or_else(|| NO_DEVICE.into())))?;
    }
    reopen(app, Kind::Mic)?;
    app.run(200, "selectable_mic_device_list", json!(mic_device_list(app)))?;
    app.run(200, "selected_mic_device", app.config.get("SELECTED_MIC_DEVICE"))?;
    current(app, "SELECTED_MIC_HOST")
}

pub fn set_selected_mic_device(app: &App, data: Data) -> Result<Reply> {
    app.config.set("SELECTED_MIC_DEVICE", data.unwrap_or(Value::Null))?;
    reopen(app, Kind::Mic)?;
    current(app, "SELECTED_MIC_DEVICE")
}

pub fn get_speaker_source(app: &App, _: Data) -> Result<Reply> {
    let _selection = app.audio.monitor.speaker_selection.lock().unwrap();
    current(app, "SPEAKER_SOURCE_MEMORY")
}

// One operation for both windows. Stop (and join) the endpoint tracker before installing an
// application. Keep the inactive selection and the last manual playback selection across restarts.
pub fn set_speaker_source(app: &App, data: Data) -> Result<Reply> {
    let _selection = app.audio.monitor.speaker_selection.lock().unwrap();
    let request = data.unwrap_or_default();
    let previous = app.config.get_str("SELECTED_SPEAKER_DEVICE");
    let was_auto = app.config.get_bool("AUTO_SPEAKER_SELECT");
    let mut memory = app.config.get("SPEAKER_SOURCE_MEMORY");
    if vrct_audio::devices::application_exe(&previous).is_some() && !was_auto {
        memory["app"] = json!(previous);
    } else {
        memory["auto"] = json!(was_auto);
        if !was_auto || memory["device"] == "" {
            memory["device"] = json!(previous);
        }
    }
    let (target, auto) = match request["kind"].as_str() {
        Some("app") => {
            let target = request["target"].as_str().or(memory["app"].as_str()).unwrap_or_default();
            anyhow::ensure!(vrct_audio::devices::application_exe(target).is_some(), "Invalid application");
            (target.to_owned(), false)
        }
        Some("device") => {
            let auto = request["auto"].as_bool().unwrap_or(memory["auto"] == true);
            let snapshot = devices::snapshot();
            let target = if let Some(name) = request["target"].as_str() {
                anyhow::ensure!(!auto && snapshot.loopbacks().any(|d| d == name), "Unavailable playback device");
                name.to_owned()
            } else {
                memory["device"].as_str().filter(|d| snapshot.loopbacks().any(|n| n == d))
                    .map(str::to_owned).or_else(|| fallback_speaker(&snapshot)).unwrap_or_else(|| NO_DEVICE.into())
            };
            (target, auto)
        }
        _ => anyhow::bail!("Invalid speaker source"),
    };
    let is_app = request["kind"] == "app";
    if is_app {
        memory["app"] = json!(target);
    } else {
        memory["auto"] = json!(auto);
        if !auto {
            memory["device"] = json!(target);
        }
    }
    let apply = || -> Result<()> {
        set_speaker_auto(app, auto)?;
        if !auto {
            update_selected_speaker_device(app, &target)?;
        }
        reopen(app, Kind::Speaker)?;
        app.config.set("SPEAKER_SOURCE_MEMORY", memory)?;
        Ok(())
    };
    if let Err(error) = apply() {
        // Restore the previous configuration before the UI reads back the actual state.
        set_speaker_auto(app, was_auto)?;
        if !was_auto {
            update_selected_speaker_device(app, &previous)?;
        }
        reopen(app, Kind::Speaker)?;
        return Err(error);
    }
    app.run_or(200, "auto_speaker_select", "/get/data/auto_speaker_select", json!(auto));
    current(app, "SPEAKER_SOURCE_MEMORY")
}

pub fn set_selected_speaker_device(app: &App, data: Data) -> Result<Reply> {
    let _selection = app.audio.monitor.speaker_selection.lock().unwrap();
    app.config.set("SELECTED_SPEAKER_DEVICE", data.unwrap_or(Value::Null))?;
    reopen(app, Kind::Speaker)?;
    current(app, "SELECTED_SPEAKER_DEVICE")
}

pub fn set_enable_auto_mic_select(app: &App, _: Data) -> Result<Reply> {
    if app.config.get("AUTO_MIC_SELECT") == json!(false) {
        apply_auto_mic_select(app)?;
        app.config.set("AUTO_MIC_SELECT", json!(true))?;
    }
    current(app, "AUTO_MIC_SELECT")
}

pub fn set_disable_auto_mic_select(app: &App, _: Data) -> Result<Reply> {
    if app.config.get_bool("AUTO_MIC_SELECT") {
        set_flag(app, |f| f.mic_auto = false);
        app.config.set("AUTO_MIC_SELECT", json!(false))?;
    }
    current(app, "AUTO_MIC_SELECT")
}

fn set_speaker_auto(app: &App, auto: bool) -> Result<()> {
    if app.config.get_bool("AUTO_SPEAKER_SELECT") != auto {
        if auto {
            apply_auto_speaker_select(app)?;
        } else {
            app.audio.monitor.tracker.lock().unwrap().take();
            set_flag(app, |f| f.speaker_auto = false);
        }
        app.config.set("AUTO_SPEAKER_SELECT", json!(auto))?;
    }
    Ok(())
}

pub fn set_enable_auto_speaker_select(app: &App, _: Data) -> Result<Reply> {
    let _selection = app.audio.monitor.speaker_selection.lock().unwrap();
    set_speaker_auto(app, true)?;
    current(app, "AUTO_SPEAKER_SELECT")
}

pub fn set_disable_auto_speaker_select(app: &App, _: Data) -> Result<Reply> {
    let _selection = app.audio.monitor.speaker_selection.lock().unwrap();
    set_speaker_auto(app, false)?;
    current(app, "AUTO_SPEAKER_SELECT")
}

fn energy_switch(app: &App, kind: Kind, name: &str, on: bool) -> Result<Reply> {
    if app.config.get(name) == json!(!on) {
        set_energy(app, kind, on)?;
        app.config.set(name, json!(on))?;
    }
    current(app, name)
}

pub fn set_enable_check_mic_threshold(app: &App, _: Data) -> Result<Reply> {
    energy_switch(app, Kind::Mic, "ENABLE_CHECK_ENERGY_SEND", true)
}

pub fn set_disable_check_mic_threshold(app: &App, _: Data) -> Result<Reply> {
    energy_switch(app, Kind::Mic, "ENABLE_CHECK_ENERGY_SEND", false)
}

pub fn set_enable_check_speaker_threshold(app: &App, _: Data) -> Result<Reply> {
    energy_switch(app, Kind::Speaker, "ENABLE_CHECK_ENERGY_RECEIVE", true)
}

pub fn set_disable_check_speaker_threshold(app: &App, _: Data) -> Result<Reply> {
    energy_switch(app, Kind::Speaker, "ENABLE_CHECK_ENERGY_RECEIVE", false)
}

fn transcription_switch(app: &App, kind: Kind, name: &str, on: bool) -> Result<Reply> {
    if on && app.config.get(name) == json!(false) {
        let started = start_transcription(app, kind)?;
        app.config.set(name, json!(started))?;
    } else if !on && app.config.get_bool(name) {
        app.config.set(name, json!(false))?;
        if kind == Kind::Mic && super::keyboard::keyboard_dictating(app) {
            // the session goes on for the keyboard's microphone (VRChat's mute does not hold it)
            change_mic_transcript_status(app)?;
        } else {
            stop_transcription(app, kind)?;
        }
    }
    current(app, name)
}

pub fn set_enable_transcription_send(app: &App, _: Data) -> Result<Reply> {
    transcription_switch(app, Kind::Mic, "ENABLE_TRANSCRIPTION_SEND", true)
}

pub fn set_disable_transcription_send(app: &App, _: Data) -> Result<Reply> {
    transcription_switch(app, Kind::Mic, "ENABLE_TRANSCRIPTION_SEND", false)
}

pub fn set_enable_transcription_receive(app: &App, _: Data) -> Result<Reply> {
    transcription_switch(app, Kind::Speaker, "ENABLE_TRANSCRIPTION_RECEIVE", true)
}

pub fn set_disable_transcription_receive(app: &App, _: Data) -> Result<Reply> {
    transcription_switch(app, Kind::Speaker, "ENABLE_TRANSCRIPTION_RECEIVE", false)
}

pub fn set_enable_vrc_mic_mute_sync(app: &App, _: Data) -> Result<Reply> {
    if app.config.get("VRC_MIC_MUTE_SYNC") == json!(false) {
        if !app.model.osc.is_osc_query_enabled() {
            return Ok(errors::error("VRC_MIC_MUTE_SYNC_OSC_DISABLED", app.config.get("VRC_MIC_MUTE_SYNC")));
        }
        app.config.set("VRC_MIC_MUTE_SYNC", json!(true))?;
        read_mute_self(app);
        change_mic_transcript_status(app)?;
    }
    current(app, "VRC_MIC_MUTE_SYNC")
}

pub fn set_disable_vrc_mic_mute_sync(app: &App, _: Data) -> Result<Reply> {
    if app.config.get_bool("VRC_MIC_MUTE_SYNC") {
        app.config.set("VRC_MIC_MUTE_SYNC", json!(false))?;
        change_mic_transcript_status(app)?;
    }
    current(app, "VRC_MIC_MUTE_SYNC")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The recovery comes after the list of the translators was collected and before the settings are sent
    #[test]
    fn the_settings_sent_to_the_ui_include_a_translator_that_recovered_meanwhile() {
        let app = crate::app::test_app(9);
        // a getter after the translators' changes this list, and a later one waits for the downloads
        *app.audio.monitor.last_speaker_list.lock().unwrap() = vec!["not listed yet".into()];
        let collecting = app.model.downloads.lock().unwrap();
        let sending = std::thread::spawn({
            let app = app.clone();
            move || {
                super::super::init::update_config_settings(&app);
                ipc::take_printed()
            }
        });
        while *app.audio.monitor.last_speaker_list.lock().unwrap() == ["not listed yet"] {
            assert!(!sending.is_finished());
            std::thread::sleep(Duration::from_millis(1));
        }
        app.config.put_item("SELECTABLE_TRANSLATION_ENGINE_STATUS", "Google", json!(true));
        drop(collecting);
        let told = sending.join().unwrap();
        let settings = told.iter().find(|m| m["endpoint"] == "/run/initialization_complete").unwrap();
        assert_eq!(settings["result"]["/get/data/selectable_translation_engines"], json!(["Google"]));
    }

    #[test]
    fn worker_runs_in_order_and_coalesces_waiting_jobs() {
        let worker = Worker::new("test");
        let log = Arc::new(Mutex::new(vec![]));
        let (gate_tx, gate_rx) = mpsc::channel::<()>();
        let l = log.clone();
        // the first job holds the worker so the next ones wait
        worker.enqueue(None, move || {
            let _ = gate_rx.recv();
            l.lock().unwrap().push("first");
        });
        for name in ["a", "b"] {
            let l = log.clone();
            worker.enqueue(Some("key"), move || l.lock().unwrap().push(name));
        }
        let l = log.clone();
        worker.enqueue(None, move || l.lock().unwrap().push("last"));
        gate_tx.send(()).unwrap();
        worker.stop();
        assert_eq!(*log.lock().unwrap(), ["first", "a", "last"]);
        assert!(!worker.enqueue(None, || {}));
    }

    // The tests' App selects "NoDevice" (no recording starts on this PC); OSC goes to a closed port.

    fn app() -> Arc<App> {
        let app = super::super::test_app(9);
        ipc::take_printed();
        app
    }

    /// (status, endpoint, result) of the pushes, without the logs
    fn pushes() -> Vec<(i64, String, Value)> {
        pushes_from(ipc::take_printed())
    }

    fn pushes_from(printed: Vec<Value>) -> Vec<(i64, String, Value)> {
        printed.into_iter().filter(|v| v["status"] != 348)
            .map(|v| (v["status"].as_i64().unwrap(), v["endpoint"].as_str().unwrap_or_default().to_string(), v["result"].clone()))
            .collect()
    }

    fn text(text: &str) -> Event {
        Event::Text(Transcript { text: text.into(), language: Some("Japanese".into()), confidence: 1.0, asr_ms: 10 }, false)
    }

    #[test]
    fn local_chat_send_sound_is_silent_for_a_mic_transcript_dropped_by_mute_sync() {
        let osc = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        osc.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
        let app = super::super::test_app(osc.local_addr().unwrap().port());
        for setting in ["LOCAL_CHAT_SEND_SOUND", "ENABLE_TRANSCRIPTION_SEND", "SEND_MESSAGE_TO_VRC", "VRC_MIC_MUTE_SYNC"] {
            app.config.set(setting, json!(true)).unwrap();
        }
        *app.model.mic_mute_status.lock().unwrap() = Some(true);
        handle_transcript(&app, Kind::Mic, text("muted")).unwrap();
        assert!(osc.recv(&mut [0; 128]).is_err());
        assert_eq!(app.local_chat_send_sound.count(), 0);

        *app.model.mic_mute_status.lock().unwrap() = Some(false);
        handle_transcript(&app, Kind::Mic, text("unmuted")).unwrap();
        assert!(osc.recv(&mut [0; 128]).is_ok());
        assert_eq!(app.local_chat_send_sound.count(), 1);
    }

    #[test]
    fn transcription_without_a_device_says_so_and_stays_off() {
        let app = app();
        let reply = set_enable_transcription_send(&app, None).unwrap();
        assert_eq!(reply, Reply::ok(false));
        assert!(!app.config.get_bool("ENABLE_TRANSCRIPTION_SEND"));
        assert!(!app.audio.mic.lock().unwrap().running());
        let pushes_mic = pushes();
        assert_eq!((pushes_mic.len(), pushes_mic[0].0, pushes_mic[0].1.as_str()), (1, 400, "/run/error_device"));
        assert_eq!(pushes_mic[0].2["error_code"], json!("DEVICE_NO_MIC"));
        assert_eq!(pushes_mic[0].2["message"], json!("No mic device detected"));
        // the speaker the same
        assert_eq!(set_enable_transcription_receive(&app, None).unwrap(), Reply::ok(false));
        assert_eq!(pushes()[0].2["error_code"], json!("DEVICE_NO_SPEAKER"));
    }

    #[test]
    fn missing_application_remains_the_selected_capture() {
        let app = app();
        let name = "Offline.exe [Application]";
        app.config.set("SELECTED_SPEAKER_DEVICE", json!(name)).unwrap();
        sync_speaker_selection(&app).unwrap();
        assert!(pushes().is_empty());
        assert_eq!(app.config.get_str("SELECTED_SPEAKER_DEVICE"), name);
        assert_eq!(default_device(Kind::Speaker, name), None);
        assert_eq!(app.audio.speaker.lock().unwrap().resolve_device(&app, None).as_deref(), Some(name));
    }

    #[test]
    fn the_volume_check_without_a_device_says_so_and_stays_off() {
        let app = app();
        set_enable_check_mic_threshold(&app, None).unwrap();
        let pushes = pushes();
        assert_eq!((pushes[0].0, pushes[0].1.as_str()), (400, "/run/error_device"));
        assert_eq!(pushes[0].2["error_code"], json!("DEVICE_NO_MIC"));
        assert!(!app.audio.mic.lock().unwrap().running());
    }

    #[test]
    fn turning_off_what_is_off_does_nothing() {
        let app = app();
        assert_eq!(set_disable_transcription_send(&app, None).unwrap(), Reply::ok(false));
        assert_eq!(set_disable_check_speaker_threshold(&app, None).unwrap(), Reply::ok(false));
        assert_eq!(pushes(), []);
    }

    #[test]
    fn a_mic_message_goes_through_the_pipeline_unless_vrchat_mutes_it() {
        let app = app();
        app.config.set("ENABLE_TRANSCRIPTION_SEND", json!(true)).unwrap();
        app.config.set("SEND_MESSAGE_TO_VRC", json!(false)).unwrap();
        app.config.set("VRC_MIC_MUTE_SYNC", json!(true)).unwrap();
        *app.model.mic_mute_status.lock().unwrap() = Some(true);
        transcript_event(&app, Kind::Mic, text("ミュート中"));
        assert_eq!(pushes(), []);
        *app.model.mic_mute_status.lock().unwrap() = Some(false);
        transcript_event(&app, Kind::Mic, text("話せる"));
        let pushes = pushes();
        assert_eq!(pushes[0].1, "/run/transcription_send_mic_message");
        assert_eq!(pushes[0].2["original"]["message"], json!("話せる"));
        // nothing heard: nothing to do
        transcript_event(&app, Kind::Mic, text(""));
        assert_eq!(super::tests::pushes(), []);
    }

    #[test]
    fn while_the_keyboard_dictates_what_the_mic_hears_goes_into_its_text() {
        use super::super::keyboard::{keyboard_dictating, set_disable_keyboard_dictation, set_enable_keyboard_dictation};
        let app = app();
        let switch_told = |got: &[(i64, String, Value)]| got.iter().any(|p| p.1.contains("transcription_send"));
        // no device: the microphone does not start, nor does dictation
        assert_eq!(set_enable_keyboard_dictation(&app, None).unwrap(), Reply::ok(false));
        assert!(!switch_told(&pushes()));
        // the session running (as if started): dictation on, VRCT's microphone switch untouched
        app.audio.mic.lock().unwrap().transcript = true;
        assert_eq!(set_enable_keyboard_dictation(&app, None).unwrap(), Reply::ok(true));
        assert!(!app.config.get_bool("ENABLE_TRANSCRIPTION_SEND"));
        assert!(!switch_told(&pushes()));
        // what it hears goes into the keyboard, not sent
        transcript_event(&app, Kind::Mic, text("こんにちは"));
        let got = pushes();
        assert_eq!(got.iter().map(|p| p.1.as_str()).collect::<Vec<_>>(), ["/run/keyboard_state"]);
        assert_eq!(got[0].2["text"], json!("こんにちは"));
        // VRChat's mute does not hold it (it was turned on here on purpose)
        app.config.set("VRC_MIC_MUTE_SYNC", json!(true)).unwrap();
        *app.model.mic_mute_status.lock().unwrap() = Some(true);
        transcript_event(&app, Kind::Mic, text("ミュート中"));
        assert_eq!(pushes()[0].2["text"], json!("こんにちはミュート中"));
        *app.model.mic_mute_status.lock().unwrap() = Some(false);
        // VRCT's microphone turned on and off meanwhile: dictation goes on
        app.config.set("ENABLE_TRANSCRIPTION_SEND", json!(true)).unwrap();
        set_disable_transcription_send(&app, None).unwrap();
        assert!(keyboard_dictating(&app));
        // off: the session stops (VRCT's microphone is off), nothing told about its switch
        assert_eq!(set_disable_keyboard_dictation(&app, None).unwrap(), Reply::ok(false));
        assert!(!app.audio.mic.lock().unwrap().transcript);
        assert!(!switch_told(&pushes()));
        // VRCT's microphone on, the keyboard not dictating: what it hears is sent
        app.config.set("ENABLE_TRANSCRIPTION_SEND", json!(true)).unwrap();
        transcript_event(&app, Kind::Mic, text("送る"));
        assert_eq!(pushes()[0].1, "/run/transcription_send_mic_message");
    }

    #[test]
    fn a_failed_request_is_told_and_the_message_dropped() {
        let app = app();
        app.config.set("ENABLE_TRANSCRIPTION_SEND", json!(true)).unwrap();
        let failed = Event::Text(Transcript { text: "途中".into(), language: None, confidence: 0.0, asr_ms: 0 }, true);
        transcript_event(&app, Kind::Mic, failed);
        assert_eq!(pushes(), [(200, "/run/transcription_recognition_error".to_string(),
                               json!({"message": "Mic speech recognition request failed. Check your network connection.", "data": null}))]);
        // told even while VRChat mutes the mic
        app.config.set("VRC_MIC_MUTE_SYNC", json!(true)).unwrap();
        *app.model.mic_mute_status.lock().unwrap() = Some(true);
        transcript_event(&app, Kind::Mic, Event::Text(Transcript { text: String::new(), language: None, confidence: 0.0, asr_ms: 0 }, true));
        assert_eq!(pushes().len(), 1);
    }

    #[test]
    fn a_pipeline_failure_turns_the_transcription_off_and_tells_the_ui() {
        let app = app();
        app.config.set("ENABLE_TRANSCRIPTION_RECEIVE", json!(true)).unwrap();
        transcript_event(&app, Kind::Speaker, Event::Failure(Failure::new("AUDIO_OPEN_ERROR", "recording")));
        assert!(!app.config.get_bool("ENABLE_TRANSCRIPTION_RECEIVE"));
        let pushes = pushes();
        // the UI's switch is told as if it had been turned off there
        assert_eq!(pushes[0], (200, "/set/disable/transcription_receive".to_string(), json!(false)));
        assert_eq!(pushes[1].1, "/run/transcription_recognition_error");
        assert_eq!(pushes[1].2["error_code"], json!("AUDIO_OPEN_ERROR"));
        assert_eq!(pushes[1].2["source"], json!("speaker"));
        assert_eq!(pushes[1].2["recoverable"], json!(false));
    }

    #[test]
    fn a_google_pipeline_failure_sends_its_safe_reason_to_the_existing_notice() {
        let app = app();
        let root = crate::app::test_server(|_| {
            (400, b"https://example.invalid/?key=mock-api-key&lang=mock-query mock-transcript".to_vec())
        });
        let http = crate::net::Http::redirected(&root).unwrap();
        let error = crate::asr::google_recognize(&http, &[], 16000, "mock-query").unwrap_err();
        let crate::asr::AsrError::Google(reason) = error else { panic!("expected a Google failure") };
        let failure = Failure { google: Some(reason), ..Failure::new("ASR_ERROR", "asr") };
        app.config.set("ENABLE_TRANSCRIPTION_RECEIVE", json!(true)).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let (generation, gate) = {
            let mut session = app.audio.speaker.lock().unwrap();
            session.transcript = true;
            session.transcribing = Some(Running { stop: stop.clone(), thread: std::thread::spawn(|| {}) });
            (session.generation, session.gate.clone())
        };
        let cleanup = pipeline_error(&app, Kind::Speaker, generation, gate.clone(), failure.clone()).unwrap();
        assert!(pipeline_error(&app, Kind::Speaker, generation, gate.clone(), failure).is_none());
        cleanup.join().unwrap();
        assert!(stop.load(Ordering::SeqCst));
        assert!(!app.audio.speaker.lock().unwrap().transcript);
        assert!(!app.config.get_bool("ENABLE_TRANSCRIPTION_RECEIVE"));
        let printed = std::mem::take(&mut *gate.cleanup_pushes.lock().unwrap());
        assert_eq!(pushes_from(printed), [
            (200, "/set/disable/transcription_receive".into(), json!(false)),
            (200, "/run/transcription_recognition_error".into(), json!({
                "error_code": "ASR_ERROR", "stage": "asr", "source": "speaker", "recoverable": false,
                "message": "Google speech recognition stopped. Google returned HTTP 400.",
                "google_failure": {"reason": "http", "status": 400}
            })),
        ]);
    }

    #[test]
    fn a_google_pipeline_failure_with_cleanup_timeout_reports_both_reasons() {
        let app = app();
        let failure = Failure { google: Some(crate::asr::GoogleFailure::Http(400)), ..Failure::new("CLEANUP_TIMEOUT", "cleanup") };
        transcript_event(&app, Kind::Speaker, Event::Failure(failure));
        let messages = pushes();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[1].1, "/run/transcription_recognition_error");
        assert_eq!(messages[1].2["error_code"], "CLEANUP_TIMEOUT");
        assert_eq!(messages[1].2["stage"], "cleanup");
        assert_eq!(messages[1].2["google_failure"], json!({"reason": "http", "status": 400}));
        assert_eq!(messages[1].2["message"], "Google speech recognition stopped. Google returned HTTP 400. Audio transcription cleanup timed out.");
    }

    #[test]
    fn a_failure_is_told_once_per_start() {
        let app = app();
        let gate = ErrorGate::default();
        for _ in 0..3 {
            notify(&app, Kind::Mic, &gate, Failure::new("AUDIO_OPEN_ERROR", "recording"));
        }
        let told = pushes().into_iter().filter(|p| p.1 == "/run/transcription_recognition_error").count();
        assert_eq!(told, 1);
    }
}
