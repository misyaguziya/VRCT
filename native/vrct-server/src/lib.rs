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
    /// Reads `path` (written with the defaults when missing); a key is made and saved when there is none
    pub fn load_or_create(path: &Path) -> Result<Self> {
        let mut config: Config = match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).with_context(|| format!("parse {}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::default(),
            Err(e) => return Err(e).with_context(|| path.display().to_string()),
        };
        if config.api_key.is_empty() || !path.exists() {
            if config.api_key.is_empty() {
                config.api_key = new_api_key();
            }
            config.save(path)?;
        }
        Ok(config)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        use std::io::Write;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let contents = serde_json::to_vec_pretty(self)?;
        let temp = path.with_extension(format!("tmp-{}", std::process::id()));
        let write = || -> std::io::Result<()> {
            {
                let mut file = std::fs::File::create(&temp)?;
                file.write_all(&contents)?;
                file.sync_all()?;
            }
            std::fs::rename(&temp, path)
        };
        let result = write();
        if result.is_err() {
            let _ = std::fs::remove_file(temp);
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
