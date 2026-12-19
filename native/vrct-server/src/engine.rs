//! One child server per feature (speech.cpp for transcription, llama.cpp for translation): prepared
//! (fetched, started) on its own thread when the server starts, restarted once when it is lost (as
//! VRCT's app/speech.rs does), and asked one request at a time.
use crate::{Log, Paths};
use anyhow::{bail, Result};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vrct_backend::local_server::{start_llama_server, start_speech_server, LocalServer};
use vrct_backend::net::Http;
use vrct_backend::weights::{CatalogModel, Family};

/// Requests of one feature waiting or running; more are refused with 503 (design §2.3)
pub const MAX_QUEUED: usize = 4;

/// A running child: its OpenAI-style base URL (".../v1"), and the process (none for a test's fake)
pub struct Child {
    pub base_url: String,
    pub http: Http,
    process: Option<Mutex<LocalServer>>,
}

impl Child {
    pub fn local(server: LocalServer) -> Result<Self> {
        Ok(Self { base_url: server.base_url(), http: Http::local()?, process: Some(Mutex::new(server)) })
    }

    /// A server that is not a process of ours (the tests' fakes)
    pub fn remote(base_url: String) -> Result<Self> {
        Ok(Self { base_url, http: Http::local()?, process: None })
    }

    fn alive(&self) -> bool {
        self.process.as_ref().is_none_or(|p| p.lock().unwrap().is_running())
    }
}

/// Fetches the model when needed and starts its child (blocking; run on its own thread)
pub type Starter = Arc<dyn Fn(&'static CatalogModel) -> Result<Child> + Send + Sync>;

/// The starter's error when the model is not downloaded (the user downloads it on the screen)
#[derive(Debug)]
pub struct NotDownloaded;

impl std::fmt::Display for NotDownloaded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the model is not downloaded")
    }
}

impl std::error::Error for NotDownloaded {}

#[derive(Clone)]
enum State {
    Preparing,
    /// waits for its download (`start` again once it is there)
    Missing,
    Ready(Arc<Child>),
    Failed(String),
}

struct Inner {
    state: State,
    /// restarted once since the last request that worked
    restarted: bool,
}

pub struct Engine {
    pub model: &'static CatalogModel,
    starter: Starter,
    inner: Mutex<Inner>,
    queued: AtomicUsize,
    turn: tokio::sync::Semaphore,
    log: Arc<Log>,
}

/// Why a request cannot be served now
pub enum Unavailable {
    /// still being loaded / restarted, or too many requests: 503
    Busy(&'static str),
    /// not downloaded: 503 too (VRCT skips the utterance), with what to do
    Missing,
    /// fetching or starting failed for good: 500
    Failed(String),
}

/// A place in the feature's queue (counted until dropped)
pub struct Slot<'a>(&'a Engine);

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.queued.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Engine {
    /// The engine of `model`, started at once
    pub fn new(model: &'static CatalogModel, starter: Starter, log: Arc<Log>) -> Arc<Self> {
        let engine = Arc::new(Self {
            model,
            starter,
            inner: Mutex::new(Inner { state: State::Preparing, restarted: false }),
            queued: AtomicUsize::new(0),
            turn: tokio::sync::Semaphore::new(1),
            log,
        });
        engine.start();
        engine
    }

    pub fn start(self: &Arc<Self>) {
        self.inner.lock().unwrap().state = State::Preparing;
        let me = self.clone();
        std::thread::spawn(move || {
            let started = (me.starter)(me.model);
            let state = match started {
                Ok(child) => {
                    me.log.line(&format!("{} ready", me.model.id));
                    State::Ready(Arc::new(child))
                }
                Err(e) if e.is::<NotDownloaded>() => {
                    me.log.line(&format!("{} is not downloaded", me.model.id));
                    State::Missing
                }
                Err(e) => {
                    me.log.line(&format!("{} failed: {e:#}", me.model.id));
                    State::Failed(format!("{e:#}"))
                }
            };
            me.inner.lock().unwrap().state = state;
        });
    }

    /// "starting", "missing", "ready" or "failed", and the failure
    pub fn state(&self) -> (&'static str, Option<String>) {
        match &self.inner.lock().unwrap().state {
            State::Preparing => ("starting", None),
            State::Missing => ("missing", None),
            State::Ready(_) => ("ready", None),
            State::Failed(e) => ("failed", Some(e.clone())),
        }
    }

    /// Starts the child once its model has been downloaded
    pub fn downloaded(self: &Arc<Self>) {
        if matches!(self.inner.lock().unwrap().state, State::Missing) {
            self.start();
        }
    }

    /// A place in the queue, None when it is full
    pub fn enter(&self) -> Option<Slot<'_>> {
        if self.queued.fetch_add(1, Ordering::SeqCst) >= MAX_QUEUED {
            self.queued.fetch_sub(1, Ordering::SeqCst);
            return None;
        }
        Some(Slot(self))
    }

    /// The child once it is ready, waiting up to `wait` while it is prepared, then this request's
    /// turn (one request at a time goes to the child)
    pub async fn ready(&self, wait: Duration) -> Result<(Arc<Child>, tokio::sync::SemaphorePermit<'_>), Unavailable> {
        let deadline = Instant::now() + wait;
        let child = loop {
            let state = self.inner.lock().unwrap().state.clone();
            match state {
                State::Ready(child) => break child,
                State::Failed(e) => return Err(Unavailable::Failed(e)),
                State::Missing => return Err(Unavailable::Missing),
                State::Preparing if Instant::now() >= deadline => return Err(Unavailable::Busy("model_loading")),
                // ponytail: polled every 100 ms, a Notify if many requests ever wait at once
                State::Preparing => tokio::time::sleep(Duration::from_millis(100)).await,
            }
        };
        let permit = self.turn.acquire().await.expect("the semaphore is never closed");
        Ok((child, permit))
    }

    /// What came of a request to `child`: Ok resets the restart; a failure with the child gone or not
    /// answering (`lost`) restarts it once, a second time it is failed
    pub fn done(self: &Arc<Self>, child: &Arc<Child>, result: Result<(), bool>) {
        let mut g = self.inner.lock().unwrap();
        let State::Ready(current) = &g.state else { return };
        if !Arc::ptr_eq(current, child) {
            return;
        }
        match result {
            Ok(()) => g.restarted = false,
            Err(lost) if lost || !child.alive() => {
                if std::mem::replace(&mut g.restarted, true) {
                    self.log.line(&format!("{} lost again, not restarted", self.model.id));
                    g.state = State::Failed("crashed".into());
                } else {
                    self.log.line(&format!("{} lost, restarting", self.model.id));
                    drop(g);
                    self.start();
                }
            }
            Err(_) => {}
        }
    }
}

/// The children of VRCT's own: speech.exe / llama-server.exe from `<resources>` with the model under
/// `<data>/weights`, `NotDownloaded` when it is not there (nothing is downloaded here: see `download`)
pub fn local_starter(paths: Paths, device: String, log: Arc<Log>) -> Starter {
    Arc::new(move |m: &'static CatalogModel| {
        if !crate::download::present(m, &paths.data) {
            return Err(NotDownloaded.into());
        }
        let gguf = m.dir(&paths.data).join(&m.weights.files[0].path);
        let logs = paths.data.join("logs");
        log.line(&format!("{} starting ({device})", m.id));
        let server = match m.family {
            Family::Speech => start_speech_server(&paths.resources.join("speech").join("speech.exe"), &gguf, &device,
                                                  &logs.join("speech_server.log"))?,
            Family::Llama => start_llama_server(&paths.resources.join("llama").join("llama-server.exe"), &gguf, &device,
                                                &logs.join("llama_server.log"), &|| true)?,
            other => bail!("{other:?} is not served"),
        };
        Child::local(server)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_queue_takes_four() {
        let engine = Engine::new(vrct_backend::weights::model("hy-mt3-1.8b").unwrap(), Arc::new(|_| bail!("not started")), Arc::new(Log::stderr_only()));
        let slots: Vec<_> = (0..MAX_QUEUED).map(|_| engine.enter().unwrap()).collect();
        assert!(engine.enter().is_none());
        drop(slots);
        assert!(engine.enter().is_some());
    }
}
