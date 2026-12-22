//! One child per feature with the model the request names: a server (speech.cpp for transcription,
//! llama.cpp for translation) or a CTranslate2 model in the app (Whisper, m2m100, NLLB, on the CPU): started on its own thread when a request needs it, swapped when another
//! model is named, restarted once when it is lost (as VRCT's app/speech.rs does), and asked one
//! request at a time.
use crate::{Log, Paths};
use anyhow::{bail, Result};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vrct_backend::local_server::{start_llama_server, start_speech_server, LocalServer};
use vrct_backend::net::Http;
use vrct_backend::translate::ctranslate2::Ct2Translator;
use vrct_backend::weights::{CatalogModel, Family};
use vrct_whisper::WhisperModel;

/// Requests of one feature waiting or running; more are refused with 503 (design §2.3)
pub const MAX_QUEUED: usize = 4;

/// A running child: its OpenAI-style base URL (".../v1"), and the process (none for a test's fake),
/// or a model in the app (`ct2`, asked directly)
pub struct Child {
    pub base_url: String,
    pub http: Http,
    process: Option<Mutex<LocalServer>>,
    pub ct2: Option<Mutex<InProcess>>,
    /// where a CTranslate2 model runs: "cuda" or "cpu" ("" for a server)
    pub device: &'static str,
}

/// A CTranslate2 model loaded in the app (freed when its child is dropped)
pub enum InProcess {
    Whisper(WhisperModel),
    Translator(Ct2Translator),
}

impl Child {
    pub fn local(server: LocalServer) -> Result<Self> {
        Ok(Self { base_url: server.base_url(), http: Http::local()?, process: Some(Mutex::new(server)), ct2: None, device: "" })
    }

    /// A server that is not a process of ours (the tests' fakes)
    pub fn remote(base_url: String) -> Result<Self> {
        Ok(Self { base_url, http: Http::local()?, process: None, ct2: None, device: "" })
    }

    pub fn in_process(model: InProcess, device: &'static str) -> Result<Self> {
        Ok(Self { base_url: String::new(), http: Http::local()?, process: None, ct2: Some(Mutex::new(model)), device })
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
    /// nothing loaded
    Idle,
    Preparing,
    /// its files went away before it started
    Missing,
    Ready(Arc<Child>),
    Failed(String),
}

struct Inner {
    /// the model loaded (or being loaded, or that failed)
    model: Option<&'static CatalogModel>,
    state: State,
    /// restarted once since the last request that worked
    restarted: bool,
    /// counts the loads: a load that finishes after another began (or after a release) is dropped
    generation: u64,
}

/// One feature's child: the model the request names is loaded, one at a time; another model's
/// request swaps it (requests take turns, so a swap never cuts one off)
pub struct Engine {
    starter: Starter,
    inner: Mutex<Inner>,
    queued: AtomicUsize,
    turn: tokio::sync::Semaphore,
    log: Arc<Log>,
    /// told each model that becomes ready (the settings remember it for the next start)
    on_ready: Mutex<Option<OnReady>>,
    /// told each request the model answered (the first one hides the screen's first-use guide)
    on_answered: Mutex<Option<OnAnswered>>,
}

pub type OnReady = Arc<dyn Fn(&'static CatalogModel) + Send + Sync>;
pub type OnAnswered = Arc<dyn Fn() + Send + Sync>;

/// Why a request cannot be served now
pub enum Unavailable {
    /// still being loaded / restarted, or too many requests: 503
    Busy(&'static str),
    /// not downloaded (deleted meanwhile, or being deleted)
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
    /// Nothing is loaded until a request names a model
    pub fn new(starter: Starter, log: Arc<Log>) -> Arc<Self> {
        Arc::new(Self {
            starter,
            inner: Mutex::new(Inner { model: None, state: State::Idle, restarted: false, generation: 0 }),
            queued: AtomicUsize::new(0),
            turn: tokio::sync::Semaphore::new(1),
            log,
            on_ready: Mutex::new(None),
            on_answered: Mutex::new(None),
        })
    }

    pub fn on_ready(&self, f: OnReady) {
        *self.on_ready.lock().unwrap() = Some(f);
    }

    pub fn on_answered(&self, f: OnAnswered) {
        *self.on_answered.lock().unwrap() = Some(f);
    }

    /// Loads `model` without a request (the one used last, when the server starts)
    pub fn preload(self: &Arc<Self>, model: &'static CatalogModel) {
        let mut g = self.inner.lock().unwrap();
        if g.model.is_none() {
            self.log.line(&format!("{} loading (used last time)", model.id));
            self.load(&mut g, model);
        }
    }

    /// Loads `model` on its own thread, dropping what was loaded
    fn load(self: &Arc<Self>, g: &mut Inner, model: &'static CatalogModel) {
        g.generation += 1;
        let generation = g.generation;
        if let Some(old) = g.model.filter(|old| old.id != model.id && matches!(g.state, State::Ready(_))) {
            self.log.line(&format!("{} unloaded for {}", old.id, model.id));
        }
        (g.model, g.state) = (Some(model), State::Preparing);
        let me = self.clone();
        std::thread::spawn(move || {
            let started = (me.starter)(model);
            let mut g = me.inner.lock().unwrap();
            if g.generation != generation {
                // swapped or released meanwhile: the child (if any) is stopped as it is dropped
                return;
            }
            let ready = started.is_ok();
            g.state = match started {
                Ok(child) => {
                    me.log.line(&format!("{} ready", model.id));
                    State::Ready(Arc::new(child))
                }
                Err(e) if e.is::<NotDownloaded>() => {
                    me.log.line(&format!("{} is not downloaded", model.id));
                    State::Missing
                }
                Err(e) => {
                    me.log.line(&format!("{} failed: {e:#}", model.id));
                    State::Failed(format!("{e:#}"))
                }
            };
            drop(g);
            if ready {
                let f = me.on_ready.lock().unwrap().clone();
                if let Some(f) = f {
                    f(model);
                }
            }
        });
    }

    /// The model loaded and "idle", "starting", "missing", "ready" or "failed", and the failure
    pub fn state(&self) -> (Option<&'static str>, &'static str, Option<String>) {
        let g = self.inner.lock().unwrap();
        let model = g.model.map(|m| m.id.as_str());
        match &g.state {
            State::Idle => (None, "idle", None),
            State::Preparing => (model, "starting", None),
            State::Missing => (model, "missing", None),
            State::Ready(_) => (model, "ready", None),
            State::Failed(e) => (model, "failed", Some(e.clone())),
        }
    }

    /// Where the loaded model runs ("cuda", "cpu"; "" for a server), once it is ready
    pub fn device(&self) -> Option<&'static str> {
        match &self.inner.lock().unwrap().state {
            State::Ready(child) => Some(child.device),
            _ => None,
        }
    }

    /// Loads the CTranslate2 model running on `device` again, so it goes where it now can (the GPU
    /// part came, or went); requests under way keep the child they have
    pub fn reload_ct2(self: &Arc<Self>, device: &str) {
        let mut g = self.inner.lock().unwrap();
        let (Some(model), State::Ready(child)) = (g.model, &g.state) else { return };
        if child.ct2.is_some() && child.device == device {
            self.log.line(&format!("{} loading again (the GPU part changed)", model.id));
            self.load(&mut g, model);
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

    /// This request's turn (one request at a time goes to the child), then `model`'s child: loaded
    /// when another one is (or none), waited for up to `wait`. `downloaded` is asked once the turn
    /// is ours, so a model being deleted is not loaded again.
    pub async fn ready(self: &Arc<Self>, model: &'static CatalogModel, wait: Duration, downloaded: &(dyn Fn(&CatalogModel) -> bool + Sync))
                       -> Result<(Arc<Child>, tokio::sync::SemaphorePermit<'_>), Unavailable> {
        let permit = self.turn.acquire().await.expect("the semaphore is never closed");
        if !downloaded(model) {
            return Err(Unavailable::Missing);
        }
        {
            let mut g = self.inner.lock().unwrap();
            let same = g.model.is_some_and(|m| m.id == model.id);
            if !same || matches!(g.state, State::Idle | State::Missing) {
                g.restarted = false;
                self.load(&mut g, model);
            }
        }
        let deadline = Instant::now() + wait;
        loop {
            let state = self.inner.lock().unwrap().state.clone();
            match state {
                State::Ready(child) => return Ok((child, permit)),
                State::Failed(e) => return Err(Unavailable::Failed(e)),
                State::Missing | State::Idle => return Err(Unavailable::Missing),
                State::Preparing if Instant::now() >= deadline => return Err(Unavailable::Busy("model_loading")),
                // ponytail: polled every 100 ms, a Notify if many requests ever wait at once
                State::Preparing => tokio::time::sleep(Duration::from_millis(100)).await,
            }
        }
    }

    /// Unloads `id` once the request under way (if any) is done; true when it was loaded. The
    /// child process is gone when this returns, so its files can be deleted.
    pub async fn release(&self, id: &str) -> bool {
        let _turn = self.turn.acquire().await.expect("the semaphore is never closed");
        let child = {
            let mut g = self.inner.lock().unwrap();
            if !g.model.is_some_and(|m| m.id == id) {
                return false;
            }
            g.generation += 1;
            g.model = None;
            match std::mem::replace(&mut g.state, State::Idle) {
                State::Ready(child) => Some(child),
                _ => None,
            }
        };
        self.log.line(&format!("{id} unloaded"));
        if let Some(child) = child {
            // the request that just finished may still hold its handle for a moment
            while Arc::strong_count(&child) > 1 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
        true
    }

    /// What came of a request to `child`: Ok resets the restart; a failure with the child gone or not
    /// answering (`lost`) restarts it once, a second time it is failed
    pub fn done(self: &Arc<Self>, child: &Arc<Child>, result: Result<(), bool>) {
        let mut g = self.inner.lock().unwrap();
        let State::Ready(current) = &g.state else { return };
        if !Arc::ptr_eq(current, child) {
            return;
        }
        let model = g.model.expect("a ready child has its model");
        match result {
            Ok(()) => {
                g.restarted = false;
                drop(g);
                let f = self.on_answered.lock().unwrap().clone();
                if let Some(f) = f {
                    f();
                }
            }
            Err(lost) if lost || !child.alive() => {
                if std::mem::replace(&mut g.restarted, true) {
                    self.log.line(&format!("{} lost again, not restarted", model.id));
                    g.state = State::Failed("crashed".into());
                } else {
                    self.log.line(&format!("{} lost, restarting", model.id));
                    self.load(&mut g, model);
                }
            }
            Err(_) => {}
        }
    }
}

/// The children of VRCT's own: speech.exe / llama-server.exe from `<resources>` with the model under
/// `<model_root>/weights`, or the CTranslate2 model loaded in the app: on the GPU (NVIDIA / AMD) when the
/// downloaded part allows it (`gpu::ct2_device`), else (or when that fails) on the CPU;
/// `NotDownloaded` when it is not there (nothing is downloaded here: see `download`)
pub fn local_starter(paths: Paths, model_root: std::path::PathBuf, device: String, log: Arc<Log>) -> Starter {
    Arc::new(move |m: &'static CatalogModel| {
        if !crate::download::present(m, &model_root) {
            return Err(NotDownloaded.into());
        }
        if crate::in_process(m) {
            if crate::gpu::ct2_device(&device, &paths.data) == "cuda" {
                if crate::gpu::load_gpu(&paths.data) {
                    let vendor = if crate::gpu::ct2_vendor() == "amd" { "AMD" } else { "NVIDIA" };
                    log.line(&format!("{} starting on the {vendor} GPU", m.id));
                    match load_ct2(m, &model_root, &paths.data, "cuda") {
                        Ok(model) => return Child::in_process(model, "cuda"),
                        Err(e) => log.line(&format!("{} failed on the GPU, on the CPU instead: {e:#}", m.id)),
                    }
                } else {
                    log.line("the NVIDIA part's DLLs did not load: the CPU instead");
                }
            }
            log.line(&format!("{} starting on the CPU", m.id));
            return Child::in_process(load_ct2(m, &model_root, &paths.data, "cpu")?, "cpu");
        }
        let gguf = m.dir(&model_root).join(&m.weights.files[0].path);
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

/// A CTranslate2 model on `device` ("cuda": the first NVIDIA GPU, or the Radeon the AMD part
/// found) with VRCT's "auto" compute type (getBestComputeType, which knows the GTX cards by their name)
fn load_ct2(m: &CatalogModel, model_root: &std::path::Path, data: &std::path::Path, device: &str) -> Result<InProcess> {
    let (index, compute_type) = if device == "cpu" { (0, vrct_ct2::best_compute_type("cpu", 0, "cpu")) } else { crate::gpu::gpu_compute(data) };
    Ok(match m.family {
        Family::Whisper => InProcess::Whisper(WhisperModel::new(&m.dir(model_root), device, index, compute_type)?),
        _ => InProcess::Translator(Ct2Translator::load(model_root, &m.id, device, index, compute_type)?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_queue_takes_four() {
        let engine = Engine::new(Arc::new(|_| bail!("not started")), Arc::new(Log::stderr_only()));
        let slots: Vec<_> = (0..MAX_QUEUED).map(|_| engine.enter().unwrap()).collect();
        assert!(engine.enter().is_none());
        drop(slots);
        assert!(engine.enter().is_some());
    }
}
