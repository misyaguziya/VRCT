//! What the screen (and the command line) drives: the settings, starting and stopping the server,
//! the downloads, and the state to show.
use crate::download::{DownloadState, Downloads};
use crate::engine::{local_starter, Engine};
use crate::http::{serve, whisper_languages, AppState, Downloaded};
use crate::gpu::{Part, AMD, NVIDIA};
use crate::{served, served_models, Config, Log, Paths};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use vrct_backend::asr::Languages;
use vrct_backend::net::Http;
use vrct_backend::translate::Translator;
use vrct_backend::weights::{CatalogModel, Family, LicenseDetails};

/// How long a deletion waits for the request the model is answering
const RELEASE_WAIT: Duration = Duration::from_secs(60);

struct Running {
    shutdown: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<std::io::Result<()>>,
    listen: SocketAddr,
    asr: Arc<Engine>,
    mt: Arc<Engine>,
}

/// The settings in use (with the command line's for this run) and their file
struct Settings {
    path: PathBuf,
    now: Mutex<Config>,
    /// held by the one change that is being saved. Not `now`: the settings are read (by the screen, once a
    /// second) while a change waits for the file
    saving: Mutex<()>,
}

impl Settings {
    fn now(&self) -> Config {
        self.now.lock().unwrap().clone()
    }

    /// Saves one change. In use only once it is saved, with what another process changed in the file
    fn change(&self, change: impl FnOnce(&mut Config) -> Result<()>) -> Result<()> {
        let _one = self.saving.lock().unwrap();
        let saved = Config::change(&self.path, &self.now(), change)?;
        *self.now.lock().unwrap() = saved;
        Ok(())
    }

    /// The same, unless `set` says there is nothing to change; the rest stays as it is in this run. True when saved
    fn change_only(&self, set: impl Fn(&mut Config) -> bool) -> Result<bool> {
        let _one = self.saving.lock().unwrap();
        let mut now = self.now();
        if !set(&mut now) {
            return Ok(false);
        }
        Config::change(&self.path, &now, |config| { set(config); Ok(()) })?;
        set(&mut self.now.lock().unwrap());
        Ok(true)
    }
}

pub struct Controller {
    pub paths: Paths,
    /// The model root in use for this process, including by unfinished downloads and deletions.
    model_root: PathBuf,
    settings: Arc<Settings>,
    pub log: Arc<Log>,
    downloads: Arc<Downloads>,
    runtime: tokio::runtime::Runtime,
    /// shared with the GPU part's download, which reloads the models when it is there
    running: Arc<Mutex<Option<Running>>>,
    /// why the last start failed
    error: Mutex<Option<String>>,
    /// translation_settings/languages/languages.yml (the translation models' languages), Null when unreadable
    translation_languages: serde_yaml::Value,
    /// transcription_languages.json (the Whisper models' languages)
    transcription_languages: Languages,
}

#[derive(Serialize)]
pub struct Feature {
    /// the model loaded (the last one a request named)
    pub model: Option<String>,
    /// "stopped" (the server), "idle" (nothing loaded yet), "starting", "missing" (deleted while it
    /// started), "ready" or "failed"
    pub state: &'static str,
    pub detail: Option<String>,
    /// where the ready model runs: "cuda" / "cpu" for a CTranslate2 model, "" for a server
    pub device: Option<&'static str>,
}

/// Where the CTranslate2 models go and the GPU parts
#[derive(Serialize)]
pub struct Gpu {
    /// "cuda" or "cpu": where a CTranslate2 model is loaded now
    pub ct2_device: &'static str,
    /// "nvidia" or "amd": the GPU "cuda" is in this run
    pub vendor: &'static str,
    pub parts: Vec<GpuPart>,
}

#[derive(Serialize)]
pub struct GpuPart {
    pub id: &'static str,
    /// the download (bytes) and the bytes on disk once it is there
    pub size: u64,
    pub disk_size: u64,
    pub download: DownloadState,
    /// (the screen's text key, URL)
    pub licenses: &'static [(&'static str, &'static str)],
    /// `gpu::reason`
    pub reason: &'static str,
}

/// A model of the catalog with what VRCT's models tab shows of it
#[derive(Serialize)]
pub struct ModelInfo {
    pub id: String,
    /// "asr" or "mt"
    pub kind: &'static str,
    pub size: u64,
    /// the VRCT language names it takes (a translation model's input languages)
    pub languages: Vec<String>,
    /// a translation model's output languages when they are not its input ones
    pub target_languages: Option<Vec<String>>,
    /// VRCT's "Try higher accuracy" pick
    pub high_accuracy: bool,
    /// a CTranslate2 model (Whisper, m2m100, NLLB): run in the app, on the CPU only
    pub ct2: bool,
    pub license: String,
    /// "allowed", "conditional" or "non_commercial"
    pub commercial_use: String,
    pub author: String,
    pub license_url: String,
    pub notice_url: Option<String>,
    pub license_details: Option<&'static LicenseDetails>,
    pub download: DownloadState,
}

/// (input, output if different) language names of a translation model in languages.yml (its
/// LlamaCpp or CTranslate2 table), as VRCT's models tab reads them (modelLanguages.js getModelLanguages)
pub fn translation_languages(table: &serde_yaml::Value, m: &CatalogModel) -> (Vec<String>, Option<Vec<String>>) {
    let (section, key) = vrct_backend::weights::offline_language_table(&m.id);
    let entry = &table[section][key];
    let names = |side: &str| -> Vec<String> {
        entry[side].as_mapping().into_iter().flatten().filter_map(|(k, _)| k.as_str().map(String::from)).collect()
    };
    let (source, target) = (names("source"), names("target"));
    let same = source.len() == target.len() && source.iter().all(|n| target.contains(n));
    (source, (!same).then_some(target))
}

/// What the screen's settings page changed, the rest None: its copy of the settings can be old
#[derive(Default, serde::Deserialize)]
pub struct ConfigChange {
    pub host: Option<String>,
    pub port: Option<u16>,
    pub device: Option<String>,
    pub asr_language: Option<String>,
}

#[derive(Serialize)]
pub struct Status {
    pub running: bool,
    pub listen: Option<String>,
    pub error: Option<String>,
    /// this PC's private IPv4 addresses, the one the default route goes out of first
    pub addresses: Vec<String>,
    pub config: Config,
    pub models_folder: PathBuf,
    pub next_models_folder: Option<PathBuf>,
    pub asr: Feature,
    pub mt: Feature,
    pub models: Vec<ModelInfo>,
    pub gpu: Gpu,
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
        let model_root = config.model_root.clone().unwrap_or_else(|| paths.data.clone());
        crate::gpu::clean(&paths.data);
        let log = Arc::new(Log::to_file(&paths.log()));
        // before anything calls CTranslate2
        crate::gpu::preload_amd(&config.device, &paths.data, &|line| log.line(line));
        let languages = paths.resources.join("translation_settings").join("languages").join("languages.yml");
        let translation_languages = std::fs::read(languages).ok().and_then(|b| serde_yaml::from_slice(&b).ok()).unwrap_or_default();
        Ok(Arc::new(Self {
            translation_languages,
            transcription_languages: transcription_languages()?,
            paths,
            model_root,
            settings: Arc::new(Settings { path: config_path, now: Mutex::new(config), saving: Mutex::new(()) }),
            log,
            downloads: Arc::default(),
            runtime: tokio::runtime::Runtime::new()?,
            running: Arc::default(),
            error: Mutex::new(None),
        }))
    }

    pub fn config(&self) -> Config {
        self.settings.now()
    }

    /// Saves what the screen changed. A running server is restarted with it, and with what another process
    /// changed in the file
    pub fn change_config(&self, change: ConfigChange) -> Result<()> {
        self.change(|config| {
            let ConfigChange { host, port, device, asr_language } = change;
            config.port = port.unwrap_or(config.port);
            for (setting, value) in [(&mut config.host, host), (&mut config.device, device), (&mut config.asr_language, asr_language)] {
                if let Some(value) = value {
                    *setting = value;
                }
            }
            config.check()
        })
    }

    fn change(&self, change: impl FnOnce(&mut Config) -> Result<()>) -> Result<()> {
        self.settings.change(change)?;
        if self.running.lock().unwrap().is_some() {
            self.stop();
            self.start()?;
        }
        Ok(())
    }

    /// Apply the folder on the next app launch so in-flight model work keeps its current paths.
    pub fn set_model_root(&self, root: Option<PathBuf>) -> Result<()> {
        use std::io::Write;

        if root.as_ref().is_some_and(|path| !path.is_absolute()) {
            bail!("model folder must be an absolute path");
        }
        let folder = root.as_ref().unwrap_or(&self.paths.data).join("weights");
        let probe = folder.join(format!(".vrct-write-test-{}", crate::new_api_key()));
        let verify = || -> std::io::Result<()> {
            std::fs::create_dir_all(&folder)?;
            let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&probe)?;
            let write = file.write_all(b"VRCT-Server");
            drop(file);
            let cleanup = std::fs::remove_file(&probe);
            write.and(cleanup)
        };
        verify().with_context(|| format!("cannot use model folder {}", folder.display()))?;

        self.settings.change_only(|config| {
            config.model_root = root.clone();
            true
        }).map(drop)
    }

    /// The command line's options for this run, not saved (checked by the caller)
    pub fn set_config_for_run(&self, config: Config) {
        *self.settings.now.lock().unwrap() = config;
    }

    /// Hides the first-use guide (skipped or finished) or shows it again (the settings page)
    pub fn set_steps_shown(&self, shown: bool) -> Result<()> {
        set_steps_hidden(&self.settings, !shown).map(drop)
    }

    pub fn new_key(&self) -> Result<()> {
        self.change(|config| {
            config.api_key = crate::new_api_key();
            Ok(())
        })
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
        let languages = transcription_languages()?;
        let starter = local_starter(self.paths.clone(), self.model_root.clone(), config.device.clone(), self.log.clone());
        let asr = Engine::new(starter.clone(), self.log.clone());
        let mt = Engine::new(starter, self.log.clone());
        let (downloads, model_root) = (self.downloads.clone(), self.model_root.clone());
        let downloaded: Downloaded = Arc::new(move |m| downloads.state(m, &model_root) == DownloadState::Downloaded);
        let hiding = Arc::new(AtomicBool::new(false));
        for (engine, family, last) in [(&asr, Family::Speech, &config.last_asr_model), (&mt, Family::Llama, &config.last_mt_model)] {
            let (settings, log) = (self.settings.clone(), self.log.clone());
            engine.on_ready(Arc::new(move |m| remember(&settings, &log, family, &m.id)));
            let (settings, log, hiding) = (self.settings.clone(), self.log.clone(), hiding.clone());
            engine.on_answered(Arc::new(move || {
                if settings.now().steps_hidden || hiding.swap(true, Ordering::SeqCst) {
                    return;
                }
                // the answer does not wait for the file. What cannot be saved now is tried again at the next answer
                let (settings, log, hiding) = (settings.clone(), log.clone(), hiding.clone());
                std::thread::spawn(move || {
                    match set_steps_hidden(&settings, true) {
                        Ok(true) => log.line("VRCT got its first answer: the first-use guide is hidden"),
                        Ok(false) => {}
                        Err(e) => log.line(&format!("could not save the settings: {e:#}")),
                    }
                    hiding.store(false, Ordering::SeqCst);
                });
            }));
            preload(engine, family, last.as_deref(), &downloaded);
        }
        let state = Arc::new(AppState::new(config.api_key.clone(), asr.clone(), config.asr_language.clone(), mt.clone(),
                                           downloaded, translator, languages, self.log.clone()));
        let (shutdown, stopped) = tokio::sync::oneshot::channel::<()>();
        let task = {
            let _runtime = self.runtime.enter();
            let listener = tokio::net::TcpListener::from_std(listener)?;
            self.runtime.spawn(serve(listener, state, async { let _ = stopped.await; }))
        };
        self.log.line(&format!("started on {listen} (device {})", config.device));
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

    /// Downloads the catalog's model `id` (VRCT lists it once it is there)
    pub fn download(&self, id: &str) -> Result<()> {
        let m = model(id)?;
        self.downloads.start(m, self.model_root.clone(), self.config().hf_endpoint, self.log.clone());
        Ok(())
    }

    /// Deletes a downloaded model. One loaded is unloaded first, once the request it is answering
    /// (if any) has its answer; requests that name it meanwhile get model_not_downloaded. A download
    /// under way is cancelled instead (`cancel_download`).
    pub fn delete(&self, id: &str) -> Result<()> {
        let m = model(id)?;
        self.downloads.begin_delete(id)?;
        let engines: Vec<Arc<Engine>> = self.running.lock().unwrap().iter().flat_map(|r| [r.asr.clone(), r.mt.clone()]).collect();
        let released = self.runtime.block_on(async {
            tokio::time::timeout(RELEASE_WAIT, async {
                for engine in &engines {
                    engine.release(id).await;
                }
            }).await.is_ok()
        });
        if !released {
            self.downloads.finish_delete(m, &self.model_root, false)?;
            bail!("{id} is still answering a request; try again");
        }
        self.downloads.finish_delete(m, &self.model_root, true).with_context(|| format!("delete {}", m.dir(&self.model_root).display()))?;
        self.log.line(&format!("{id} deleted"));
        Ok(())
    }

    /// Downloads a GPU part; once it is there, the CTranslate2 models running on the CPU are
    /// loaded again on the GPU when it can be used without a restart (`gpu::ct2_device`)
    pub fn download_gpu_part(&self, id: &str) -> Result<()> {
        let part = gpu_part(id)?;
        let (running, settings, data) = (self.running.clone(), self.settings.clone(), self.paths.data.clone());
        self.downloads.start_part(part, self.paths.data.clone(), self.log.clone(), move || {
            if crate::gpu::ct2_device(&settings.now().device, &data) != "cuda" {
                return;
            }
            for engine in running.lock().unwrap().iter().flat_map(|r| [&r.asr, &r.mt]) {
                engine.reload_ct2("cpu");
            }
        });
        Ok(())
    }

    /// Deletes a GPU part; the CTranslate2 models on its GPU are loaded again on the CPU. The DLLs
    /// loaded in this run are removed at the next start (see `gpu::remove`).
    pub fn delete_gpu_part(&self, id: &str) -> Result<()> {
        let part = gpu_part(id)?;
        self.downloads.begin_delete(part.id)?;
        let result = crate::gpu::remove(part, &self.paths.data);
        self.downloads.end_delete(part.id);
        result.with_context(|| format!("delete {}", part.dir(&self.paths.data).display()))?;
        if crate::gpu::ct2_device(&self.config().device, &self.paths.data) != "cuda" {
            for engine in self.running.lock().unwrap().iter().flat_map(|r| [&r.asr, &r.mt]) {
                engine.reload_ct2("cuda");
            }
        }
        self.log.line(&format!("the {id} GPU part deleted"));
        Ok(())
    }

    pub fn cancel_download(&self, id: &str) {
        self.downloads.cancel(id);
    }

    pub fn download_state(&self, id: &str) -> Option<DownloadState> {
        model(id).ok().map(|m| self.downloads.state(m, &self.model_root))
    }

    pub fn status(&self) -> Status {
        let config = self.config();
        let running = self.running.lock().unwrap();
        let feature = |engine: Option<&Arc<Engine>>| match engine {
            None => Feature { model: None, state: "stopped", detail: None, device: None },
            Some(e) => {
                let (model, state, detail) = e.state();
                Feature { model: model.map(String::from), state, detail, device: e.device() }
            }
        };
        let models = [(Family::Speech, "asr"), (Family::Llama, "mt")].into_iter().flat_map(|(family, kind)| {
            served_models(family).map(move |m| (m, kind))
        }).map(|(m, kind)| {
            let (languages, target_languages) = match m.family {
                Family::Speech => (m.speech_languages.clone(), None),
                Family::Whisper => (whisper_languages(&self.transcription_languages), None),
                _ => translation_languages(&self.translation_languages, m),
            };
            ModelInfo {
                id: m.id.clone(), kind, size: m.size(), languages, target_languages, high_accuracy: m.high_accuracy, ct2: crate::in_process(m),
                license: m.license.clone(), commercial_use: m.commercial_use.clone(), author: m.author.clone(),
                license_url: m.license_url.clone(), notice_url: m.notice_url.clone(), license_details: m.license_details.as_ref(),
                download: self.downloads.state(m, &self.model_root),
            }
        }).collect();
        let next_root = config.model_root.as_ref().unwrap_or(&self.paths.data);
        Status {
            running: running.is_some(),
            listen: running.as_ref().map(|r| r.listen.to_string()),
            error: self.error.lock().unwrap().clone(),
            addresses: addresses(),
            asr: feature(running.as_ref().map(|r| &r.asr)),
            mt: feature(running.as_ref().map(|r| &r.mt)),
            gpu: self.gpu(&config.device),
            models_folder: self.model_root.join("weights"),
            next_models_folder: (next_root != &self.model_root).then(|| next_root.join("weights")),
            config,
            models,
            log: self.log.recent(),
        }
    }
}

impl Controller {
    fn gpu(&self, device: &str) -> Gpu {
        let data = &self.paths.data;
        let nvidia_part = NVIDIA.present(data);
        let parts = [&NVIDIA, &AMD].into_iter().map(|part| GpuPart {
            id: part.id, size: part.size(), disk_size: part.disk_size, download: self.downloads.part_state(part, data),
            licenses: part.licenses,
            reason: crate::gpu::reason(part, device, part.present(data), crate::gpu::amd(), nvidia_part, crate::gpu::nvidia_gpus()),
        }).collect();
        Gpu { ct2_device: crate::gpu::ct2_device(device, data), vendor: crate::gpu::ct2_vendor(), parts }
    }
}

fn gpu_part(id: &str) -> Result<&'static Part> {
    [&NVIDIA, &AMD].into_iter().find(|p| p.id == id).with_context(|| format!("{id} is not a GPU part"))
}

fn transcription_languages() -> Result<Languages> {
    Ok(Languages::new(serde_json::from_str(include_str!("../../data/transcription_languages.json"))?))
}

/// A model of the catalog VRCT-Server serves
fn model(id: &str) -> Result<&'static vrct_backend::weights::CatalogModel> {
    served(Family::Speech, id).or_else(|| served(Family::Llama, id)).with_context(|| format!("{id} is not a model VRCT-Server can use"))
}

/// Loads the model used last when the server starts: only one still downloaded (one deleted is left
/// alone); a failure shows on the screen as the feature's state, the server runs on. True when started.
pub fn preload(engine: &Arc<Engine>, family: Family, last: Option<&str>, downloaded: &Downloaded) -> bool {
    match last.and_then(|id| served(family, id)).filter(|m| downloaded(m)) {
        Some(m) => {
            engine.preload(m);
            true
        }
        None => false,
    }
}

/// Saves whether the first-use guide is hidden; true when it changed
fn set_steps_hidden(settings: &Settings, hidden: bool) -> Result<bool> {
    settings.change_only(|config| std::mem::replace(&mut config.steps_hidden, hidden) != hidden)
}

/// Saves `id` as the model last used for `family` (when it changed)
fn remember(settings: &Settings, log: &Log, family: Family, id: &str) {
    let last = |config: &mut Config| if family == Family::Speech { &mut config.last_asr_model } else { &mut config.last_mt_model }.replace(id.to_string());
    if let Err(e) = settings.change_only(|config| last(config).as_deref() != Some(id)) {
        log.line(&format!("could not save the settings: {e:#}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn controller(name: &str) -> (Arc<Controller>, PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("vrct-server-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("config.json");
        let paths = Paths { resources: concat!(env!("CARGO_MANIFEST_DIR"), "/../data").into(), data: dir.clone() };
        (Controller::new(path.clone(), paths).unwrap(), path, dir)
    }

    /// Two changes in the settings page before it has read the settings again
    #[test]
    fn an_old_screen_brings_back_neither_the_key_nor_its_own_last_change() {
        let (controller, path, dir) = controller("old-screen");
        Config { api_key: "made by the command line".into(), ..controller.config() }.save(&path).unwrap();
        // as App.jsx sends them
        for change in [serde_json::json!({"device": "cpu"}), serde_json::json!({"asr_language": "English"})] {
            controller.change_config(serde_json::from_value(change).unwrap()).unwrap();
        }
        let saved = Config::load_or_create(&path).unwrap();
        assert_eq!((saved.api_key.as_str(), saved.device.as_str(), saved.asr_language.as_str()), ("made by the command line", "cpu", "English"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The screen and the command line save at the same time, each something else
    #[test]
    fn the_screen_and_the_command_line_lose_nothing_of_each_other() {
        let (controller, path, dir) = controller("both");
        let together = std::sync::Barrier::new(2);
        let lost = (3000..3060).filter(|&port| {
            std::thread::scope(|s| {
                let command_line = s.spawn(|| {
                    together.wait();
                    Config::change(&path, &Config::default(), |config| { config.api_key = format!("key {port}"); Ok(()) })
                });
                together.wait();
                let screen = controller.change_config(ConfigChange { port: Some(port), ..Default::default() });
                command_line.join().unwrap().unwrap();
                screen.unwrap();
            });
            let saved = Config::load_or_create(&path).unwrap();
            (saved.port, saved.api_key) != (port, format!("key {port}"))
        }).count();
        assert_eq!(lost, 0, "of 60 times");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The command line has the settings file for long: the screen asks for the state once a second meanwhile
    #[test]
    fn the_state_can_be_read_while_a_change_waits_for_the_file() {
        let (controller, path, dir) = controller("waits");
        std::thread::scope(|s| {
            let held = crate::lock(&path).unwrap();
            let change = s.spawn(|| controller.change_config(ConfigChange { device: Some("cpu".into()), ..Default::default() }));
            std::thread::sleep(Duration::from_millis(300));
            let started = std::time::Instant::now();
            assert_eq!(controller.status().config.device, "auto");
            let (took, waiting) = (started.elapsed(), !change.is_finished());
            drop(held);
            change.join().unwrap().unwrap();
            assert!(took < Duration::from_secs(3) && waiting, "{took:?}, the change still waited: {waiting}");
        });
        assert_eq!(controller.config().device, "cpu");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The guide closed and the model used last: neither counts as saved when it is not, so the next time saves it
    #[test]
    fn what_could_not_be_saved_is_saved_the_next_time() {
        let (controller, path, dir) = controller("not-saved");
        let aside = dir.join("aside.json");
        let save = || {
            remember(&controller.settings, &controller.log, Family::Speech, "haas-ja-v1.0");
            controller.set_steps_shown(false)
        };
        std::fs::rename(&path, &aside).unwrap();
        std::fs::create_dir(&path).unwrap(); // nothing can be read or saved
        let told = save();
        std::fs::remove_dir(&path).unwrap();
        std::fs::rename(&aside, &path).unwrap();
        let shown = controller.config();
        save().unwrap();
        let saved = Config::load_or_create(&path).unwrap();
        assert_eq!((saved.last_asr_model.as_deref(), saved.steps_hidden), (Some("haas-ja-v1.0"), true));
        assert_eq!((shown.last_asr_model, shown.steps_hidden, told.is_err()), (None, false, true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `vrct-server --new-key` while the screen is open: nothing the screen saves later brings the old key back
    #[test]
    fn a_key_made_by_the_command_line_stays_whatever_is_saved_next() {
        let (controller, path, dir) = controller("other-key");
        let saved = || Config::load_or_create(&path).unwrap();
        let new_key = |key: &str| Config { api_key: key.into(), ..saved() }.save(&path).unwrap();

        new_key("made while a model was loaded");
        remember(&controller.settings, &controller.log, Family::Speech, "haas-ja-v1.0");
        assert_eq!((saved().api_key.as_str(), saved().last_asr_model.as_deref()), ("made while a model was loaded", Some("haas-ja-v1.0")));
        new_key("made before the guide closed");
        controller.set_steps_shown(false).unwrap();
        assert_eq!((saved().api_key.as_str(), saved().steps_hidden), ("made before the guide closed", true));
        new_key("made before the folder changed");
        controller.set_model_root(Some(dir.join("models"))).unwrap();
        assert_eq!((saved().api_key.as_str(), saved().model_root), ("made before the folder changed", Some(dir.join("models"))));

        // the settings page. The server goes on with the new key
        new_key("made before the settings changed");
        controller.change_config(ConfigChange { device: Some("cpu".into()), port: Some(2244), ..Default::default() }).unwrap();
        for config in [saved(), controller.config()] {
            assert_eq!((config.api_key.as_str(), config.device.as_str(), config.port), ("made before the settings changed", "cpu", 2244));
            assert_eq!((config.last_asr_model.as_deref(), config.steps_hidden, config.model_root), (Some("haas-ja-v1.0"), true, Some(dir.join("models"))));
        }
        // the screen's own new key is taken, and a file that cannot be read as settings is replaced as before
        controller.new_key().unwrap();
        assert_ne!(saved().api_key, "made before the settings changed");
        assert_eq!(saved().api_key, controller.config().api_key);
        std::fs::write(&path, "broken").unwrap();
        controller.change_config(ConfigChange::default()).unwrap();
        assert_eq!((saved().api_key, saved().port), (controller.config().api_key, 2244));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
