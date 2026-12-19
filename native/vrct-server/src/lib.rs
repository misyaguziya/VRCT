//! VRCT Server (D:\VRCT-work\PF-VRCT-server-design\design-lite.md): speech.cpp and llama.cpp as
//! child processes, behind the three requests VRCT's "Custom" transcription and "OpenAI Compatible"
//! translation send. VRCT's own code does the work: `local_server` starts the children,
//! `weights::download_model` fetches the models, `llamacpp::translate` asks llama.cpp and
//! `Translator::language_code` maps the language names.
pub mod control;
pub mod download;
pub mod engine;
pub mod http;

use anyhow::{bail, Context, Result};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use vrct_backend::weights::{self, CatalogModel, Family};

pub const DEFAULT_PORT: u16 = 2233;

/// The settings file (`%LOCALAPPDATA%\VRCT-Server\config.json`). The models and the language are
/// fixed here; VRCT's request does not change them (D-8).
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
    /// a speech.cpp model of the catalog; null turns transcription off
    pub asr_model: Option<String>,
    /// the VRCT language (transcription_languages.json) used when VRCT sends no `language`
    pub asr_language: String,
    /// a llama.cpp model of the catalog; null turns translation off
    pub mt_model: Option<String>,
    pub hf_endpoint: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            host: "127.0.0.1".into(),
            api_key: String::new(),
            device: "auto".into(),
            asr_model: Some("qwen3-asr-0.6b".into()),
            asr_language: "Japanese".into(),
            mt_model: Some("hy-mt3-1.8b".into()),
            hf_endpoint: "https://huggingface.co".into(),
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
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, serde_json::to_vec_pretty(self)?).with_context(|| path.display().to_string())
    }

    pub fn asr(&self) -> Result<Option<&'static CatalogModel>> {
        let Some(id) = self.asr_model.as_deref() else { return Ok(None) };
        let model = weights::speech_model(id).with_context(|| format!("asr_model {id} is not a speech.cpp model of the catalog"))?;
        if model.speech_languages.len() > 1 && !model.speech_languages.contains(&self.asr_language) {
            bail!("asr_language {} is not one {id} recognizes: {:?}", self.asr_language, model.speech_languages);
        }
        Ok(Some(model))
    }

    pub fn mt(&self) -> Result<Option<&'static CatalogModel>> {
        let Some(id) = self.mt_model.as_deref() else { return Ok(None) };
        Ok(Some(weights::model(id).filter(|m| m.family == Family::Llama && m.prompt_style.is_some())
            .with_context(|| format!("mt_model {id} is not a llama.cpp model of the catalog"))?))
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
        self.asr()?;
        self.mt()?;
        Ok(())
    }
}

/// An address the server may listen on: loopback, every interface, or a private address
pub fn listenable(host: &str) -> bool {
    host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback() || ip.is_unspecified() || http::private_address(ip))
}

/// Where things are: `resources` as VRCT's `_internal` (speech/speech.exe, llama/llama-server.exe,
/// translation_settings/), `data` for the weights and logs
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
        assert!(bad(|c| c.asr_model = Some("hy-mt3-1.8b".into())));
        assert!(bad(|c| c.mt_model = Some("qwen3-asr-0.6b".into())));
        assert!(bad(|c| c.device = "cuda".into()));
        assert!(bad(|c| c.host = "8.8.8.8".into()), "a public address");
        assert!(bad(|c| c.host = "localhost".into()), "an address, not a name");
        for host in ["127.0.0.1", "0.0.0.0", "192.168.1.20", "10.0.0.5", "::"] {
            assert!(listenable(host), "{host}");
        }
        // a one-language model ignores the language
        let mut c = config.clone();
        (c.asr_model, c.asr_language) = (Some("haas-ja-v1.0".into()), "English".into());
        c.check().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
