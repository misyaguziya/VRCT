//! VRCT-Server (D:\VRCT-work\PF-VRCT-server-design\design-lite.md): speech.cpp and llama.cpp as
//! child processes, behind the requests VRCT's "Custom" transcription and "OpenAI Compatible"
//! translation send. The request's `model` says which downloaded model answers. VRCT's own code does the work: `local_server` starts the children,
//! `weights::download_model` fetches the models, `llamacpp::translate` asks llama.cpp and
//! `Translator::language_code` maps the language names.
pub mod control;
pub mod download;
pub mod engine;
pub mod gpu;
pub mod http;

use anyhow::{bail, Context, Result};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use vrct_backend::weights::{self, CatalogModel, Family};

pub const DEFAULT_PORT: u16 = 2233;

/// The settings file (`%LOCALAPPDATA%\VRCT-Server\config.json`). The models are VRCT's choice
/// (the request's `model`); the device and the fallback language are set here.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub port: u16,
    /// The address to listen on: 127.0.0.1 (this PC only), one of this PC's LAN addresses, or
    /// 0.0.0.0 (every interface). Requests from outside the private addresses are refused anyway (§5.3).
    pub host: String,
    pub api_key: String,
    /// "auto" (the first GPU, else the CPU) or "cpu", for both children
    pub device: String,
    /// the VRCT language (transcription_languages.json) a multi-language model hears when VRCT
    /// sends no `language` (VRCT sends one only when it has one candidate)
    pub asr_language: String,
    pub hf_endpoint: String,
    /// Models go in the weights subfolder of this directory. None uses the server data directory.
    pub model_root: Option<PathBuf>,
    /// the models the last requests loaded (written as they become ready), loaded again when the
    /// server starts if they are still downloaded
    pub last_asr_model: Option<String>,
    pub last_mt_model: Option<String>,
    /// the first-use guide (a popup per step) is hidden: VRCT got its first answer, or it was skipped
    /// or finished (the settings page shows it again)
    pub steps_hidden: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            host: "127.0.0.1".into(),
            api_key: String::new(),
            device: "auto".into(),
            asr_language: "Japanese".into(),
            hf_endpoint: "https://huggingface.co".into(),
            model_root: None,
            last_asr_model: None,
            last_mt_model: None,
            steps_hidden: false,
        }
    }
}

/// 32 random bytes, base64url
pub fn new_api_key() -> String {
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes).expect("random bytes");
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

impl Config {
    /// `path` as it is now, None when there is none
    fn read(path: &Path) -> Result<Option<Self>> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).with_context(|| format!("parse {}", path.display())).map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).with_context(|| path.display().to_string()),
        }
    }

    /// Reads `path` (written with the defaults when missing); a key is made and saved when there is none
    pub fn load_or_create(path: &Path) -> Result<Self> {
        match Self::read(path)? {
            Some(config) if !config.api_key.is_empty() => Ok(config),
            _ => Self::change(path, &Self::default(), |config| {
                if config.api_key.is_empty() {
                    config.api_key = new_api_key();
                }
                Ok(())
            }),
        }
    }

    /// Saves one change, with the rest as the file has it: another process (the screen, `vrct-server`) may have
    /// changed it since this one read it, and saves before or after this, not meanwhile. `known` when there is
    /// no file, or nothing usable in it. Returns what is saved.
    pub fn change(path: &Path, known: &Self, change: impl FnOnce(&mut Self) -> Result<()>) -> Result<Self> {
        let _alone = lock(path).with_context(|| path.display().to_string())?;
        let mut config = match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).ok().filter(|config: &Self| config.api_key.is_empty() || config.check().is_ok()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e).with_context(|| path.display().to_string()),
        }.unwrap_or_else(|| known.clone());
        change(&mut config)?;
        config.write(path)?;
        Ok(config)
    }

    /// All of them, whatever the file has
    pub fn save(&self, path: &Path) -> Result<()> {
        let _alone = lock(path).with_context(|| path.display().to_string())?;
        self.write(path)
    }

    fn write(&self, path: &Path) -> Result<()> {
        use std::io::Write;

        let bytes = serde_json::to_vec_pretty(self)?;
        let mut suffix = [0; 8];
        getrandom::getrandom(&mut suffix)
            .map_err(|e| anyhow::anyhow!("could not name temporary settings file: {e}"))?;
        let mut name = path.file_name().context("settings file name")?.to_os_string();
        name.push(format!(".tmp-{:016x}", u64::from_le_bytes(suffix)));
        let tmp = path.with_file_name(name);
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp)
            .with_context(|| path.display().to_string())?;
        let result = (|| {
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&tmp, path)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        result.with_context(|| path.display().to_string())
    }

    pub fn check(&self) -> Result<()> {
        if !matches!(self.device.as_str(), "auto" | "cpu") {
            bail!("device must be \"auto\" or \"cpu\", not {}", self.device);
        }
        if !listenable(&self.host) {
            bail!("host must be 127.0.0.1, 0.0.0.0 or a private address of this PC, not {}", self.host);
        }
        if self.api_key.trim().is_empty() {
            bail!("api_key is empty");
        }
        if !served_models(Family::Speech).any(|m| m.speech_languages.contains(&self.asr_language)) {
            bail!("asr_language {} is not one a speech.cpp model recognizes", self.asr_language);
        }
        Ok(())
    }
}

/// Held while the settings file is read, changed and written: `<path>.lock`, which nobody else can open until this
/// is dropped or its process has ended (it is gone then). One held by another is waited for.
fn lock(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE;

    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut name = path.as_os_str().to_os_string();
    name.push(".lock");
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let opened = std::fs::OpenOptions::new().write(true).create(true).truncate(false).share_mode(0)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE).open(&name);
        match opened {
            // ERROR_ACCESS_DENIED: it is being deleted
            Err(e) if [ERROR_SHARING_VIOLATION, ERROR_ACCESS_DENIED].map(|code| Some(code as i32)).contains(&e.raw_os_error())
                && Instant::now() < until => std::thread::sleep(Duration::from_millis(5)),
            opened => return opened,
        }
    }
}

/// The catalog's models VRCT-Server serves for a feature (`Family::Speech`: transcription,
/// `Family::Llama`: translation), in the order of VRCT's models tab: Whisper then speech.cpp, the
/// llama.cpp ones with a prompt then the CTranslate2 ones (m2m100, NLLB)
pub fn served_models(feature: Family) -> impl Iterator<Item = &'static CatalogModel> {
    let families: &[Family] = if feature == Family::Speech { &[Family::Whisper, Family::Speech] } else { &[Family::Llama, Family::M2m100, Family::Nllb] };
    families.iter().flat_map(|&family| {
        (if family == Family::Whisper { weights::ct2_whisper_catalog() } else { weights::catalog() }).iter().filter(move |m| m.family == family && (family != Family::Llama || m.prompt_style.is_some()))
    })
}

/// A model run in the app by CTranslate2 (Whisper, m2m100, NLLB), on the CPU only for now
pub fn in_process(m: &CatalogModel) -> bool {
    matches!(m.family, Family::Whisper | Family::M2m100 | Family::Nllb)
}

/// `id` if it is one of `served_models(family)`
pub fn served(family: Family, id: &str) -> Option<&'static CatalogModel> {
    served_models(family).find(|m| m.id == id)
}

/// A link of the models' license details (license, notice or source) or the GPU part's license:
/// the only pages the screen opens
pub fn license_link(url: &str) -> bool {
    [gpu::NVIDIA, gpu::AMD].iter().any(|p| p.licenses.iter().any(|(_, u)| *u == url)) || url.starts_with("https://") && weights::catalog().iter().chain(weights::ct2_whisper_catalog()).any(|m| {
        m.license_url == url || m.notice_url.as_deref() == Some(url)
            || serde_json::to_value(&m.license_details).is_ok_and(|v| v.to_string().contains(&format!("\"url\":{}", serde_json::Value::from(url))))
    })
}

/// An address the server may listen on: loopback, every interface, or a private address
pub fn listenable(host: &str) -> bool {
    host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback() || ip.is_unspecified() || http::private_address(ip))
}

/// Where things are: `resources` as VRCT's `_internal` (speech/speech.exe, llama/llama-server.exe,
/// translation_settings/), `data` for the logs, GPU components, and default model root
#[derive(Clone, Debug)]
pub struct Paths {
    pub resources: PathBuf,
    pub data: PathBuf,
}

impl Paths {
    pub fn log(&self) -> PathBuf {
        self.data.join("logs").join("server.log")
    }
}

/// The server's log: stderr, `<data>/logs/server.log` (cut at 10 MB as VRCT's logs are) and the
/// last lines for the screen. Never the recognized text or the translations (D-9).
pub struct Log {
    file: Option<vrct_backend::logs::LogFile>,
    recent: std::sync::Mutex<std::collections::VecDeque<String>>,
}

/// Lines kept for the screen
const RECENT_LINES: usize = 200;

impl Log {
    pub fn to_file(path: &Path) -> Self {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        Self { file: Some(vrct_backend::logs::LogFile::at(path.to_string_lossy().into_owned(), "vrct-server", "INFO")), recent: Default::default() }
    }

    pub fn stderr_only() -> Self {
        Self { file: None, recent: Default::default() }
    }

    pub fn line(&self, message: &str) {
        let time = vrct_backend::logs::asctime();
        eprintln!("{time} {message}");
        if let Some(file) = &self.file {
            file.write(message);
        }
        let mut recent = self.recent.lock().unwrap();
        if recent.len() == RECENT_LINES {
            recent.pop_front();
        }
        // "HH:MM:SS message"
        recent.push_back(format!("{} {message}", time.get(11..19).unwrap_or(&time)));
    }

    pub fn recent(&self) -> Vec<String> {
        self.recent.lock().unwrap().iter().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn a_failed_config_replacement_leaves_the_original_bytes() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};

        let dir = std::env::temp_dir().join(format!("vrct-server-save-{}", std::process::id()));
        let path = dir.join("config.json");
        let mut config = Config { api_key: "dummy-save-test".into(), ..Config::default() };
        config.save(&path).unwrap();
        let original = std::fs::read(&path).unwrap();
        // Direct writes are allowed, but replacing the destination requires FILE_SHARE_DELETE.
        let existing = std::fs::OpenOptions::new().read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE).open(&path).unwrap();
        config.port += 1;
        let result = config.save(&path);
        let contents = std::fs::read(&path).unwrap();
        let entries = std::fs::read_dir(&dir).unwrap().count();
        drop(existing);
        std::fs::remove_dir_all(&dir).unwrap();

        assert_ne!(contents, serde_json::to_vec_pretty(&config).unwrap());
        assert_eq!(contents, original);
        assert!(result.is_err());
        assert_eq!(entries, 1, "the failed save removes its temporary file");
    }

    #[test]
    fn saving_succeeds_with_the_fixed_temp_name_already_taken() {
        let dir = std::env::temp_dir().join(format!("vrct-server-occupied-temp-{}", std::process::id()));
        let path = dir.join("config.json");
        let fixed_temp = dir.join("config.json.tmp");
        std::fs::create_dir_all(&fixed_temp).unwrap();
        let config = Config { api_key: "dummy-occupied-temp-test".into(), ..Config::default() };

        let result = config.save(&path);
        let saved = std::fs::read(&path);
        let fixed_temp_is_untouched = fixed_temp.is_dir();
        std::fs::remove_dir_all(&dir).unwrap();

        result.expect("saving must succeed even when config.json.tmp is already taken");
        assert_eq!(saved.unwrap(), serde_json::to_vec_pretty(&config).unwrap());
        assert!(fixed_temp_is_untouched);
    }

    #[test]
    fn concurrent_saves_leave_one_complete_config() {
        let dir = std::env::temp_dir().join(format!("vrct-server-concurrent-save-{}", std::process::id()));
        let path = dir.join("config.json");
        let first = Config { api_key: "dummy-first-save".into(), ..Config::default() };
        let second = Config { api_key: "dummy-second-save".repeat(64), ..first.clone() };
        first.save(&path).unwrap();
        let ready = std::sync::Barrier::new(2);

        std::thread::scope(|scope| {
            scope.spawn(|| {
                ready.wait();
                first.save(&path).unwrap();
            });
            ready.wait();
            second.save(&path).unwrap();
        });

        let contents = std::fs::read(&path).unwrap();
        let entries = std::fs::read_dir(&dir).unwrap().count();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(contents == serde_json::to_vec_pretty(&first).unwrap()
            || contents == serde_json::to_vec_pretty(&second).unwrap());
        assert_eq!(entries, 1);
    }

    #[test]
    fn the_settings_get_a_key_and_are_checked() {
        let dir = std::env::temp_dir().join(format!("vrct-server-config-{}", std::process::id()));
        let path = dir.join("config.json");
        let _ = std::fs::remove_dir_all(&dir);
        let config = Config::load_or_create(&path).unwrap();
        assert_eq!(config.api_key.len(), 43);
        assert_eq!(Config::load_or_create(&path).unwrap().api_key, config.api_key, "kept");
        config.check().unwrap();
        let bad = |change: fn(&mut Config)| {
            let mut c = config.clone();
            change(&mut c);
            c.check().is_err()
        };
        assert!(bad(|c| c.asr_language = "Klingon".into()));
        assert!(served(Family::Speech, "qwen3-asr-0.6b").is_some() && served(Family::Speech, "hy-mt3-1.8b").is_none());
        assert!(served(Family::Llama, "hy-mt3-1.8b").is_some() && served(Family::Llama, "qwen3-asr-0.6b").is_none());
        assert!(bad(|c| c.device = "cuda".into()));
        assert!(bad(|c| c.host = "8.8.8.8".into()), "a public address");
        assert!(bad(|c| c.host = "localhost".into()), "an address, not a name");
        for host in ["127.0.0.1", "0.0.0.0", "192.168.1.20", "10.0.0.5", "::"] {
            assert!(listenable(host), "{host}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
