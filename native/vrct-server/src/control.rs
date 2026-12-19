//! What the screen (and the command line) drives: the settings, starting and stopping the server,
//! the downloads, and the state to show.
use crate::download::{DownloadState, Downloads};
use crate::engine::{local_starter, Engine};
use crate::http::{serve, AppState};
use crate::{Config, Log, Paths};
use anyhow::{Context, Result};
use serde::Serialize;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use vrct_backend::asr::Languages;
use vrct_backend::net::Http;
use vrct_backend::translate::Translator;
use vrct_backend::weights::{self, Family};

struct Running {
    shutdown: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<std::io::Result<()>>,
    listen: SocketAddr,
    asr: Option<Arc<Engine>>,
    mt: Option<Arc<Engine>>,
}

pub struct Controller {
    config_path: PathBuf,
    pub paths: Paths,
    config: Mutex<Config>,
    pub log: Arc<Log>,
    downloads: Arc<Downloads>,
    runtime: tokio::runtime::Runtime,
    running: Mutex<Option<Running>>,
    /// why the last start failed
    error: Mutex<Option<String>>,
}

#[derive(Serialize)]
pub struct Feature {
    pub model: Option<String>,
    /// "off", "stopped", "starting", "missing" (not downloaded), "ready" or "failed"
    pub state: &'static str,
    pub detail: Option<String>,
}

#[derive(Serialize)]
pub struct ModelInfo {
    pub id: String,
    /// "asr" or "mt"
    pub kind: &'static str,
    pub size: u64,
    pub languages: Vec<String>,
    pub license: String,
    pub download: DownloadState,
}

#[derive(Serialize)]
pub struct Status {
    pub running: bool,
    pub listen: Option<String>,
    pub error: Option<String>,
    /// this PC's private IPv4 addresses, the one the default route goes out of first
    pub addresses: Vec<String>,
    pub config: Config,
    pub asr: Feature,
    pub mt: Feature,
    pub models: Vec<ModelInfo>,
    pub log: Vec<String>,
}

/// This PC's private IPv4 addresses (what its name resolves to), the one of the default route
/// first (found by connecting a UDP socket: no packet is sent)
fn addresses() -> Vec<String> {
    use std::net::{IpAddr, ToSocketAddrs};
    let route = std::net::UdpSocket::bind("0.0.0.0:0").ok()
        .filter(|s| s.connect("192.0.2.1:9").is_ok()).and_then(|s| s.local_addr().ok()).map(|a| a.ip());
    let name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "localhost".into());
    let mut found: Vec<IpAddr> = route.into_iter().collect();
    found.extend((name.as_str(), 0).to_socket_addrs().into_iter().flatten().map(|a| a.ip()));
    let mut out: Vec<String> = vec![];
    for ip in found.into_iter().filter(|ip| ip.is_ipv4() && !ip.is_loopback() && crate::http::private_address(*ip)) {
        if !out.contains(&ip.to_string()) {
            out.push(ip.to_string());
        }
    }
    out
}

impl Controller {
    pub fn new(config_path: PathBuf, paths: Paths) -> Result<Arc<Self>> {
        let config = Config::load_or_create(&config_path)?;
        let log = Arc::new(Log::to_file(&paths.log()));
        Ok(Arc::new(Self {
            config_path,
            paths,
            config: Mutex::new(config),
            log,
            downloads: Arc::default(),
            runtime: tokio::runtime::Runtime::new()?,
            running: Mutex::new(None),
            error: Mutex::new(None),
        }))
    }

    pub fn config(&self) -> Config {
        self.config.lock().unwrap().clone()
    }

    /// Checks and saves `config`; a running server is restarted with it. A multi-language model
    /// whose languages do not have the chosen one gets its first.
    pub fn set_config(&self, mut config: Config) -> Result<()> {
        if let Some(m) = config.asr_model.as_deref().and_then(weights::speech_model) {
            if !m.speech_languages.contains(&config.asr_language) {
                config.asr_language = m.speech_languages[0].clone();
            }
        }
        config.check()?;
        config.save(&self.config_path)?;
        *self.config.lock().unwrap() = config;
        if self.running.lock().unwrap().is_some() {
            self.stop();
            self.start()?;
        }
        Ok(())
    }

    /// The command line's options for this run, not saved (checked by the caller)
    pub fn set_config_for_run(&self, config: Config) {
        *self.config.lock().unwrap() = config;
    }

    pub fn new_key(&self) -> Result<()> {
        let mut config = self.config();
        config.api_key = crate::new_api_key();
        self.set_config(config)
    }

    pub fn start(&self) -> Result<()> {
        let result = self.try_start();
        *self.error.lock().unwrap() = result.as_ref().err().map(|e| format!("{e:#}"));
        if let Err(e) = &result {
            self.log.line(&format!("start failed: {e:#}"));
        }
        result
    }

    fn try_start(&self) -> Result<()> {
        let mut running = self.running.lock().unwrap();
        if running.is_some() {
            return Ok(());
        }
        let config = self.config();
        config.check()?;
        let host = config.host.as_str();
        let listener = std::net::TcpListener::bind((host, config.port)).with_context(|| format!("listen on {host}:{}", config.port))?;
        listener.set_nonblocking(true)?;
        let listen = listener.local_addr()?;
        let translator = Translator::new(Http::local()?, &self.paths.resources.join("translation_settings"))
            .with_context(|| format!("translation_settings in {}", self.paths.resources.display()))?;
        let languages = Languages::new(serde_json::from_str(include_str!("../../data/transcription_languages.json"))?);
        let starter = local_starter(self.paths.clone(), config.device.clone(), self.log.clone());
        let asr = config.asr()?.map(|m| Engine::new(m, starter.clone(), self.log.clone()));
        let mt = config.mt()?.map(|m| Engine::new(m, starter.clone(), self.log.clone()));
        let state = Arc::new(AppState::new(config.api_key.clone(), asr.clone(), config.asr_language.clone(), mt.clone(),
                                           translator, languages, self.log.clone()));
        let (shutdown, stopped) = tokio::sync::oneshot::channel::<()>();
        let task = {
            let _runtime = self.runtime.enter();
            let listener = tokio::net::TcpListener::from_std(listener)?;
            self.runtime.spawn(serve(listener, state, async { let _ = stopped.await; }))
        };
        self.log.line(&format!("started on {listen} (asr {}, mt {}, device {})", config.asr_model.as_deref().unwrap_or("off"),
                               config.mt_model.as_deref().unwrap_or("off"), config.device));
        *running = Some(Running { shutdown, task, listen, asr, mt });
        Ok(())
    }

    /// Stops listening (requests under way get up to 5 s) and the children
    pub fn stop(&self) {
        let Some(running) = self.running.lock().unwrap().take() else { return };
        let _ = running.shutdown.send(());
        let task = running.task;
        let finished = self.runtime.block_on(async {
            let abort = task.abort_handle();
            let done = tokio::time::timeout(Duration::from_secs(5), task).await.is_ok();
            if !done {
                abort.abort();
            }
            done
        });
        drop((running.asr, running.mt));
        self.log.line(if finished { "stopped" } else { "stopped (requests under way were cut)" });
    }

    /// Downloads the catalog's model `id`; a running server starts its child once it is there
    pub fn download(self: &Arc<Self>, id: &str) -> Result<()> {
        let m = weights::model(id).filter(|m| matches!(m.family, Family::Speech | Family::Llama))
            .with_context(|| format!("{id} is not a model VRCT Server can use"))?;
        let me = self.clone();
        self.downloads.start(m, self.paths.data.clone(), self.config().hf_endpoint, self.log.clone(), move |ok| {
            if !ok {
                return;
            }
            if let Some(running) = me.running.lock().unwrap().as_ref() {
                for engine in running.asr.iter().chain(&running.mt).filter(|e| e.model.id == m.id) {
                    engine.downloaded();
                }
            }
        });
        Ok(())
    }

    pub fn cancel_download(&self, id: &str) {
        self.downloads.cancel(id);
    }

    pub fn download_state(&self, id: &str) -> Option<DownloadState> {
        weights::model(id).map(|m| self.downloads.state(m, &self.paths.data))
    }

    pub fn status(&self) -> Status {
        let config = self.config();
        let running = self.running.lock().unwrap();
        let feature = |model: &Option<String>, engine: Option<&Arc<Engine>>| {
            let (state, detail) = match (model, engine) {
                (None, _) => ("off", None),
                (Some(_), None) => ("stopped", None),
                (Some(_), Some(e)) => e.state(),
            };
            Feature { model: model.clone(), state, detail }
        };
        let models = weights::catalog().iter().filter_map(|m| {
            let kind = match m.family {
                Family::Speech => "asr",
                Family::Llama => "mt",
                _ => return None,
            };
            Some(ModelInfo { id: m.id.clone(), kind, size: m.size(), languages: m.speech_languages.clone(), license: m.license.clone(),
                             download: self.downloads.state(m, &self.paths.data) })
        }).collect();
        Status {
            running: running.is_some(),
            listen: running.as_ref().map(|r| r.listen.to_string()),
            error: self.error.lock().unwrap().clone(),
            addresses: addresses(),
            asr: feature(&config.asr_model, running.as_ref().and_then(|r| r.asr.as_ref())),
            mt: feature(&config.mt_model, running.as_ref().and_then(|r| r.mt.as_ref())),
            config,
            models,
            log: self.log.recent(),
        }
    }
}
