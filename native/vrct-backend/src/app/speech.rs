//! Japanese speech through speech.cpp (Haas-ja): one `speech.exe serve` for the whole app, started in
//! the background the first time a Japanese-only utterance needs it (SPEECH_JAPANESE on, the model
//! installed). Until it is ready, and whenever it cannot be used, the selected engine takes the
//! utterance: the transcriber asks `api()` for each one (transcriber.rs), so the setting, the device
//! and the language apply from the next utterance without restarting the microphone or the speaker.
use super::basic::validated;
use super::features::speech_weight_ok;
use super::{current, App};
use crate::asr::{ApiError, WhisperApi, SERVER_UNAVAILABLE, TIMEOUT};
use crate::errors;
use crate::ipc::{self, Reply};
use crate::local_server::{start_speech_server, LocalServer};
use crate::logs;
use crate::net::Http;
use crate::pyjson::py_str;
use crate::transcriber::SpeechRoute;
use anyhow::Result;
use serde_json::{json, Value};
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

#[derive(Default)]
struct Inner {
    running: Option<Running>,
    starting: bool,
    /// `stop` adds one: a start that began before it is dropped when it ends
    generation: u64,
    /// speech.cpp could not be used (told once) until the setting is turned off and on, or the device
    /// or the model changes
    unavailable: bool,
    /// the server was started again after a failure and has not served a request since
    restarted: bool,
    /// the model is not installed (told once; looked at again at each utterance, as it may be downloaded)
    missing_told: bool,
}

pub struct SpeechCpp {
    inner: Mutex<Inner>,
    start: Mutex<StartFn>,
}

impl Default for SpeechCpp {
    fn default() -> Self {
        Self { inner: Mutex::default(), start: Mutex::new(Arc::new(start_speech_server)) }
    }
}

/// The error pushed once when speech.cpp cannot be used (the selected engine keeps transcribing)
fn tell(app: &App, reason: &str) {
    ipc::log(format!("speech.cpp is unavailable ({reason}); the selected transcription engine is used"));
    let reply = errors::error_response("TRANSCRIPTION_SPEECH_UNAVAILABLE", Value::Null, Some(json!({"reason": reason})), None);
    let _ = app.run(reply.status, "error_speech_japanese", reply.result);
}

impl SpeechCpp {
    /// The server's API for one Japanese-only utterance, None when the selected engine takes it: the
    /// setting is off, the model is missing, speech.cpp is unavailable, or the server is not ready yet
    /// (it is being started: never waited for here, the audio thread must go on)
    pub fn api(&self, app: &App) -> Option<WhisperApi> {
        if !app.config.get_bool("SPEECH_JAPANESE") {
            return None;
        }
        let mut g = self.inner.lock().unwrap();
        if g.unavailable {
            return None;
        }
        if let Some(r) = &mut g.running {
            if r.server.is_running() {
                return Some(WhisperApi { http: r.http.clone(), api_key: String::new(), base_url: r.server.base_url(), model: String::new(),
                                         engine_name: "speech.cpp".into(), minimal_request: true });
            }
            ipc::log("speech.cpp server ended");
            self.crashed(&mut g, app);
            return None;
        }
        if g.starting {
            return None;
        }
        if !speech_weight_ok(app, &app.config.get_str("SPEECH_WEIGHT_TYPE")) {
            if !std::mem::replace(&mut g.missing_told, true) {
                tell(app, "model_missing");
            }
            return None;
        }
        g.missing_told = false;
        self.begin_start(&mut g, app);
        None
    }

    /// What came of a request to `api`: a connection that failed or a server that does not answer (or
    /// is gone) is a crash; another failure only costs that utterance
    pub fn done(&self, app: &App, api: &WhisperApi, failure: Option<&ApiError>) {
        let mut g = self.inner.lock().unwrap();
        let Some(failure) = failure else {
            g.restarted = false;
            return;
        };
        // a failure of an earlier server says nothing of the one running now
        let Some(r) = g.running.as_mut().filter(|r| r.server.base_url() == api.base_url) else { return };
        if !r.server.is_running() || *failure == SERVER_UNAVAILABLE || *failure == TIMEOUT {
            self.crashed(&mut g, app);
        }
    }

    /// The server is gone or broken: started once more, then given up
    fn crashed(&self, g: &mut Inner, app: &App) {
        g.running = None;
        if g.starting || g.unavailable {
            return;
        }
        if std::mem::replace(&mut g.restarted, true) {
            g.unavailable = true;
            tell(app, "crashed");
        } else {
            self.begin_start(g, app);
        }
    }

    /// Starts the server on its own thread; a failure to start is the end of it (unavailable)
    fn begin_start(&self, g: &mut Inner, app: &App) {
        g.starting = true;
        let generation = g.generation;
        let me = app.me();
        let weight = app.config.get_str("SPEECH_WEIGHT_TYPE");
        let device = app.config.get_str("SELECTED_SPEECH_DEVICE");
        ipc::log(format!("speech.cpp server starting ({device}); the selected engine takes Japanese until it is ready"));
        let spawned = std::thread::Builder::new().name("speech-server-start".into()).spawn(move || {
            let Some(app) = me.upgrade() else { return };
            let start = app.speech.start.lock().unwrap().clone();
            let started = (|| {
                let m = crate::weights::model(&weight).ok_or_else(|| anyhow::anyhow!("unknown model {weight}"))?;
                let model = m.dir(&app.config.env().path_local).join(&m.weights.files[0].path);
                let log = app.config.env().path_local.join("logs").join("speech_server.log");
                let server = start(&app.model.resources.speech_exe(), &model, &device, &log)?;
                Ok::<_, anyhow::Error>(Running { server, http: Http::local()? })
            })();
            let mut g = app.speech.inner.lock().unwrap();
            if g.generation != generation {
                // the setting, the device or the model changed meanwhile: this server is not wanted (dropped: killed)
                return;
            }
            g.starting = false;
            match started {
                Ok(running) => {
                    ipc::log(format!("speech.cpp server ready (port {})", running.server.port()));
                    g.running = Some(running);
                }
                Err(e) => {
                    logs::error("speech.cpp server start", &format!("{e:#}"));
                    g.unavailable = true;
                    tell(&app, "start_failed");
                }
            }
        });
        if let Err(e) = spawned {
            logs::error("speech.cpp server start", &e);
            g.starting = false;
            g.unavailable = true;
            tell(app, "start_failed");
        }
    }

    /// The server stopped and every state forgotten: the next utterance that needs it starts it again
    /// (the setting turned off or on, the device or the model changed, the app's end)
    pub fn stop(&self) {
        let mut g = self.inner.lock().unwrap();
        let generation = g.generation + 1;
        *g = Inner { generation, ..Inner::default() };
    }

    #[cfg(test)]
    pub(crate) fn set_start(&self, start: StartFn) {
        *self.start.lock().unwrap() = start;
    }

    #[cfg(test)]
    pub(crate) fn state(&self) -> (bool, bool, bool, Option<u32>) {
        let mut g = self.inner.lock().unwrap();
        (g.starting, g.unavailable, g.restarted, g.running.as_mut().map(|r| r.server.pid()))
    }
}

/// The transcriber's way to the app's server
pub struct Route(pub Weak<App>);

impl SpeechRoute for Route {
    fn api(&self) -> Option<WhisperApi> {
        let app = self.0.upgrade()?;
        app.speech.api(&app)
    }

    fn done(&self, api: &WhisperApi, failure: Option<&ApiError>) {
        if let Some(app) = self.0.upgrade() {
            app.speech.done(&app, api, failure);
        }
    }
}

// ----------------------------------------------------------------------------------- handlers

/// The run starts anew: no server, no unavailable state
fn switch(app: &App, on: bool) -> Result<Reply> {
    if app.config.get_bool("SPEECH_JAPANESE") != on {
        app.config.set("SPEECH_JAPANESE", json!(on))?;
        app.speech.stop();
    }
    current(app, "SPEECH_JAPANESE")
}

pub fn set_enable_speech_japanese(app: &App, _: Data) -> Result<Reply> {
    switch(app, true)
}

pub fn set_disable_speech_japanese(app: &App, _: Data) -> Result<Reply> {
    switch(app, false)
}

/// A setting the server is started with: when it changed, the next utterance that needs it starts it again
pub fn validated_restarting(app: &App, name: &str, value: Value) -> Result<Reply> {
    let before = app.config.get(name);
    let reply = validated(app, name, value)?;
    if reply.status == 200 && app.config.get(name) != before {
        app.speech.stop();
    }
    Ok(reply)
}

pub fn set_selected_speech_device(app: &App, data: Data) -> Result<Reply> {
    validated_restarting(app, "SELECTED_SPEECH_DEVICE", json!(py_str(&data.unwrap_or(Value::Null))))
}

#[cfg(test)]
pub(crate) mod fake {
    //! This test program as speech.cpp's server: started again with the name of `child` (the other
    //! tests, run normally, skip it). `mode` "ok" answers until killed; "die" ends 500 ms after its first
    //! /health.
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    const CHILD: &str = "app::speech::fake::child";

    /// A starter whose n-th server runs as `modes[n]` (the last for the ones after), and how many were started
    pub fn starter(modes: &'static [&'static str]) -> (StartFn, Arc<AtomicUsize>) {
        let count = Arc::new(AtomicUsize::new(0));
        let counted = count.clone();
        let start = move |_: &Path, _: &Path, _: &str, log: &Path| {
            let n = counted.fetch_add(1, Ordering::SeqCst);
            let mode = modes[n.min(modes.len() - 1)];
            let args: Vec<String> = ["--exact", CHILD, "--nocapture", "--test-threads=1", "{port}", mode].map(String::from).into();
            LocalServer::start(&std::env::current_exe().unwrap(), &args, "/health", Duration::from_secs(30), log)
        };
        (Arc::new(start), count)
    }

    /// The model installed (a file of the catalog's size that starts with GGUF), removed when dropped
    pub struct Model(std::path::PathBuf);

    impl Model {
        pub fn install(app: &App) -> Self {
            let m = crate::weights::model("haas-ja-v1.0").unwrap();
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
        let (port, mode) = (rest[0].clone(), rest[1].clone());
        let server = tiny_http::Server::http(format!("127.0.0.1:{port}")).unwrap();
        for mut request in server.incoming_requests() {
            let health = request.url() == "/health";
            // speech.cpp refuses a `temperature` and a model name that is not its own
            let mut sent = vec![];
            let _ = std::io::Read::read_to_end(request.as_reader(), &mut sent);
            let refused = [&b"name=\"temperature\""[..], b"name=\"model\""].iter().any(|f| sent.windows(f.len()).any(|w| w == *f));
            if refused {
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
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(30);
        while !done() {
            assert!(Instant::now() < end, "timed out: {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn pushed(code: &str) -> usize {
        ipc::take_printed().iter().filter(|p| p["endpoint"] == "/run/error_speech_japanese" && p["result"]["error_code"] == code).count()
    }

    #[test]
    fn nothing_starts_while_the_setting_is_off() {
        let app = super::super::test_app(9);
        let _model = fake::Model::install(&app);
        let (start, count) = fake::starter(&["ok"]);
        app.speech.set_start(start);
        assert!(app.speech.api(&app).is_none());
        assert_eq!((count.load(Ordering::SeqCst), app.speech.state().0), (0, false));
    }

    #[test]
    fn a_missing_model_is_told_once_and_nothing_starts() {
        let app = super::super::test_app(9);
        let (start, count) = fake::starter(&["ok"]);
        app.speech.set_start(start);
        set_enable_speech_japanese(&app, None).unwrap();
        ipc::take_printed();
        assert!(app.speech.api(&app).is_none() && app.speech.api(&app).is_none());
        let printed = ipc::take_printed();
        let told: Vec<_> = printed.iter().filter(|p| p["endpoint"] == "/run/error_speech_japanese").collect();
        assert_eq!(told.len(), 1, "{printed:?}");
        assert_eq!(told[0]["result"]["details"], json!({"reason": "model_missing"}));
        assert_eq!(told[0]["result"]["category"], json!("transcription"));
        assert_eq!(count.load(Ordering::SeqCst), 0);
        // once it is installed the server starts, without turning the setting off and on
        let _model = fake::Model::install(&app);
        assert!(app.speech.api(&app).is_none());
        wait_for("the server", || app.speech.api(&app).is_some());
        assert_eq!(count.load(Ordering::SeqCst), 1);
        app.speech.stop();
    }

    #[test]
    fn the_server_starts_on_the_first_need_and_stops_with_the_setting_the_device_and_the_model() {
        let app = super::super::test_app(9);
        let _model = fake::Model::install(&app);
        let (start, count) = fake::starter(&["ok"]);
        app.speech.set_start(start);
        set_enable_speech_japanese(&app, None).unwrap();
        // not ready: the selected engine takes this one
        assert!(app.speech.api(&app).is_none());
        wait_for("the server", || app.speech.api(&app).is_some());
        let api = app.speech.api(&app).unwrap();
        assert!(api.minimal_request && api.model.is_empty() && api.api_key.is_empty() && api.base_url.starts_with("http://127.0.0.1:"));
        let pid = app.speech.state().3.unwrap();
        // the same server for the next utterance
        assert_eq!(app.speech.state().3, Some(pid));
        assert_eq!(count.load(Ordering::SeqCst), 1);
        // the same device: nothing changes; another: the server stops and the next need starts one
        assert_eq!(set_selected_speech_device(&app, Some(json!("auto"))).unwrap().status, 200);
        assert_eq!(app.speech.state().3, Some(pid));
        assert_eq!(set_selected_speech_device(&app, Some(json!("cpu"))).unwrap().result, json!("cpu"));
        assert_eq!(app.speech.state().3, None);
        assert_eq!(set_selected_speech_device(&app, Some(json!("gpu"))).unwrap().status, 400);
        wait_for("the server", || app.speech.api(&app).is_some());
        assert_eq!(count.load(Ordering::SeqCst), 2);
        // the model
        super::super::basic::set_speech_weight_type(&app, Some(json!("haas-ja-v1.0"))).unwrap();
        assert!(app.speech.state().3.is_some());
        // the setting off: stopped, and nothing starts
        assert_eq!(set_disable_speech_japanese(&app, None).unwrap().result, json!(false));
        assert_eq!(app.speech.state().3, None);
        assert!(app.speech.api(&app).is_none());
        assert_eq!(count.load(Ordering::SeqCst), 2);
    }

    /// A connection failure: the server is started once more; a second failure before it served anything
    /// ends the use of it (told once); a failure of another kind only costs the utterance
    #[test]
    fn a_failing_server_is_restarted_once_then_given_up() {
        let app = super::super::test_app(9);
        let _model = fake::Model::install(&app);
        let (start, count) = fake::starter(&["ok"]);
        app.speech.set_start(start);
        set_enable_speech_japanese(&app, None).unwrap();
        app.speech.api(&app);
        wait_for("the server", || app.speech.api(&app).is_some());
        let api = app.speech.api(&app).unwrap();
        // not a crash
        app.speech.done(&app, &api, Some(&SERVER_ERROR));
        assert!(app.speech.state().3.is_some());
        ipc::take_printed();
        app.speech.done(&app, &api, Some(&SERVER_UNAVAILABLE));
        assert_eq!(app.speech.state().3, None);
        wait_for("the restarted server", || app.speech.api(&app).is_some());
        assert_eq!(count.load(Ordering::SeqCst), 2);
        let api = app.speech.api(&app).unwrap();
        // a request that worked: a later failure is a first one again
        app.speech.done(&app, &api, None);
        assert!(!app.speech.state().2);
        app.speech.done(&app, &api, Some(&SERVER_UNAVAILABLE));
        wait_for("the second restart", || app.speech.api(&app).is_some());
        assert_eq!(count.load(Ordering::SeqCst), 3);
        let api = app.speech.api(&app).unwrap();
        // and the one after it, with nothing served in between
        assert_eq!(pushed("TRANSCRIPTION_SPEECH_UNAVAILABLE"), 0);
        app.speech.done(&app, &api, Some(&TIMEOUT));
        assert_eq!(pushed("TRANSCRIPTION_SPEECH_UNAVAILABLE"), 1);
        assert!(app.speech.api(&app).is_none() && app.speech.api(&app).is_none());
        assert_eq!((count.load(Ordering::SeqCst), app.speech.state().1), (3, true));
        assert_eq!(pushed("TRANSCRIPTION_SPEECH_UNAVAILABLE"), 0);
        // off and on: a new run
        set_disable_speech_japanese(&app, None).unwrap();
        set_enable_speech_japanese(&app, None).unwrap();
        assert!(!app.speech.state().1);
        app.speech.api(&app);
        wait_for("the server", || app.speech.api(&app).is_some());
        assert_eq!(count.load(Ordering::SeqCst), 4);
        app.speech.stop();
    }

    #[test]
    fn a_server_that_cannot_start_is_unavailable_and_not_tried_again() {
        let app = super::super::test_app(9);
        let _model = fake::Model::install(&app);
        let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = count.clone();
        app.speech.set_start(Arc::new(move |_, _, _, _| {
            counted.fetch_add(1, Ordering::SeqCst);
            anyhow::bail!("no speech.exe")
        }));
        set_enable_speech_japanese(&app, None).unwrap();
        app.speech.api(&app);
        wait_for("the failure", || app.speech.state().1);
        for _ in 0..3 {
            assert!(app.speech.api(&app).is_none());
        }
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }
}
