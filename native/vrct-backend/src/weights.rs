//! Weight files: the models of the catalog (native/data/model_catalog.json), their download from
//! Hugging Face (or a mirror, HF_ENDPOINT) checked file by file against the catalog's SHA-256 and
//! resumed from a `.part`, and the verified marker (utils.py isWeightVerifiedCache /
//! writeWeightVerifiedCache), whose format v3.6.x already wrote.
//!
//! No Hugging Face token is sent (the Python backend's huggingface_hub sent a stored one implicitly;
//! these repos are public).
use crate::net::{DownloadError, Http};
use anyhow::{bail, Result};
use serde_json::{json, Map, Value};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, UNIX_EPOCH};

pub const MARKER: &str = ".weight_verified.json";
const ATTEMPTS: u32 = 3;
/// Multiplied by the attempt number (2 s, 4 s)
const BACKOFF: Duration = Duration::from_secs(2);

// --------------------------------------------------------------------------------- the catalog

/// The models VRCT has checked (native/data/model_catalog.json, `cargo xtask model-catalog-files`):
/// each at a fixed commit, with every file's size and SHA-256. Nothing else is downloaded.
const CATALOG: &str = include_str!("../../data/model_catalog.json");

/// What a model is: the settings and folder it belongs to and the tokenizer it is read with
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Family {
    Whisper,
    M2m100,
    Nllb,
    /// speech.cpp's GGUF models
    Speech,
    Llama,
    NllbCpp,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PromptStyle {
    Hy,
    Plamo,
}

impl Family {
    /// The weights folder (`weights/<kind>/<id>`) and the settings' name (`<KIND>_WEIGHT_TYPE`)
    pub fn kind(self) -> &'static str {
        match self {
            Family::Whisper => "whisper",
            Family::Speech => "speech",
            // Share the existing selectable GGUF model setting and download IPC.
            Family::Llama | Family::NllbCpp => "llama",
            Family::M2m100 | Family::Nllb => "ctranslate2",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Family::Whisper => "whisper",
            Family::M2m100 => "m2m100",
            Family::Nllb => "nllb",
            Family::Speech => "speech",
            Family::Llama => "llama",
            Family::NllbCpp => "nllb-cpp",
        }
    }
}

#[derive(Debug)]
pub struct CatalogFile {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug)]
pub struct CatalogRepo {
    pub repo: String,
    /// a commit (40 hex digits)
    pub revision: String,
    pub files: Vec<CatalogFile>,
}

#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct LicenseDetails {
    // Keys in config_page.models.license for the localized text and link labels.
    #[serde(skip_serializing_if = "Option::is_none")]
    changes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    redistribution: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    sources: Vec<LicenseSource>,
}

#[derive(Debug, serde::Deserialize, serde::Serialize)]
struct LicenseSource {
    label: String,
    url: String,
}

#[derive(Debug)]
pub struct CatalogModel {
    /// the weight type: the settings' value, the folder's name and the push's weight_type
    pub id: String,
    pub family: Family,
    /// Recognition models offered by the Models tab's "Try higher accuracy" filter.
    pub high_accuracy: bool,
    /// Offline translation: the key in the selected language table
    pub languages: Option<String>,
    pub prompt_style: Option<PromptStyle>,
    /// speech.cpp: the VRCT languages (names of transcription_languages.json) it recognizes
    pub speech_languages: Vec<String>,
    /// speech.cpp: the name its server knows the model by (GGUF's own: a request must carry it, /v1/models lists it)
    pub speech_name: Option<String>,
    /// speech.cpp: the model takes a `language` (the Whisper column's code of the one candidate language); Haas-ja refuses it
    pub takes_language: bool,
    pub license: String,
    pub commercial_use: String,
    pub author: String,
    pub license_url: String,
    pub notice_url: Option<String>,
    pub license_details: Option<LicenseDetails>,
    pub weights: CatalogRepo,
    /// Temporary loopback distribution while the quantized model has no public host.
    pub local_endpoint: Option<String>,
    /// CTranslate2: the tokenizer, kept in the Hugging Face cache layout under `tokenizer/`
    pub tokenizer: Option<CatalogRepo>,
}

impl CatalogModel {
    /// The bytes of every file, the tokenizer's too
    pub fn size(&self) -> u64 {
        self.weights.files.iter().chain(self.tokenizer.iter().flat_map(|t| &t.files)).map(|f| f.size).sum()
    }

    /// `<root>/weights/<kind>/<id>`
    pub fn dir(&self, root: &Path) -> PathBuf {
        let folder = if self.is_whisper_ggml() { "whisper-ggml" } else { self.family.kind() };
        root.join("weights").join(folder).join(&self.id)
    }

    pub fn is_whisper_ggml(&self) -> bool {
        self.family == Family::Whisper && self.weights.repo == "ggerganov/whisper.cpp"
    }

    /// The PLaMo Community License has to be accepted before the desktop app gets or uses the model.
    pub fn is_plamo_licensed(&self) -> bool {
        self.license == "PLaMo Community License"
    }

    pub fn verifies_weight_hash(&self) -> bool {
        self.is_whisper_ggml() || self.family == Family::NllbCpp
    }
}

/// Only relative paths and safe formats. Binary weights must be CT2 model.bin or the expected GGML file.
fn safe_path(path: &str, ggml: Option<&str>) -> bool {
    let p = Path::new(path);
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let pickle = ["pt", "pth", "pkl", "pickle", "ckpt"].contains(&ext.as_str()) || (ext == "bin" && path != "model.bin" && Some(path) != ggml);
    !path.is_empty() && !path.contains([':', '\\']) && !pickle && p.components().all(|c| matches!(c, Component::Normal(_)))
}

fn hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn parse_repo(v: &Value, ggml: Option<&str>) -> Result<CatalogRepo> {
    let str_of = |key: &str| v[key].as_str().map(String::from).ok_or_else(|| anyhow::anyhow!("no {key}"));
    let (repo, revision) = (str_of("repo")?, str_of("revision")?);
    let name_ok = |s: &str| !s.is_empty() && !s.starts_with('.') && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    if repo.split('/').count() != 2 || !repo.split('/').all(name_ok) {
        bail!("bad repo {repo}");
    }
    if !hex(&revision, 40) {
        bail!("{repo}: revision {revision} is not a commit");
    }
    let mut files = vec![];
    for f in v["files"].as_array().into_iter().flatten() {
        let file = CatalogFile {
            path: f["path"].as_str().unwrap_or("").to_string(),
            size: f["size"].as_u64().unwrap_or(0),
            sha256: f["sha256"].as_str().unwrap_or("").to_string(),
        };
        if !safe_path(&file.path, ggml) || file.size == 0 || !hex(&file.sha256, 64) {
            bail!("{repo}: bad file {f}");
        }
        if files.iter().any(|g: &CatalogFile| g.path == file.path) {
            bail!("{repo}: {} twice", file.path);
        }
        files.push(file);
    }
    if files.is_empty() {
        bail!("{repo}: no files");
    }
    Ok(CatalogRepo { repo, revision, files })
}

/// A name of transcription_languages.json
fn known_language(name: &str) -> bool {
    static LANGUAGES: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    LANGUAGES.get_or_init(|| serde_json::from_str(include_str!("../../data/transcription_languages.json")).expect("transcription_languages.json"))
        .get(name).is_some()
}

/// model_catalog.json, every entry checked (a bad one is refused, not skipped)
pub fn parse_catalog(text: &str) -> Result<Vec<CatalogModel>> {
    let v: Value = serde_json::from_str(text)?;
    if v["version"] != 1 {
        bail!("catalog version {}", v["version"]);
    }
    let mut models: Vec<CatalogModel> = vec![];
    for m in v["models"].as_array().into_iter().flatten() {
        let id = m["id"].as_str().unwrap_or("").to_string();
        let id_ok = !id.is_empty() && !id.starts_with('.') && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
        if !id_ok || models.iter().any(|o| o.id == id) {
            bail!("bad or repeated id {id:?}");
        }
        let family = match m["family"].as_str() {
            Some("whisper") => Family::Whisper,
            Some("m2m100") => Family::M2m100,
            Some("nllb") => Family::Nllb,
            Some("speech") => Family::Speech,
            Some("llama") => Family::Llama,
            Some("nllb-cpp") => Family::NllbCpp,
            other => bail!("{id}: unknown family {other:?}"),
        };
        let languages = m["languages"].as_str().map(String::from);
        let high_accuracy = match &m["high_accuracy"] {
            Value::Null => false,
            Value::Bool(b) if matches!(family, Family::Whisper | Family::Speech) => *b,
            _ => bail!("{id}: high_accuracy is a boolean for recognition models"),
        };
        let takes_language = match &m["takes_language"] {
            Value::Null => false,
            Value::Bool(b) if family == Family::Speech => *b,
            _ => bail!("{id}: takes_language is a boolean of speech.cpp models"),
        };
        let (speech_languages, speech_name) = if family == Family::Speech {
            let list = m["languages"].as_array().filter(|a| !a.is_empty());
            let names: Option<Vec<String>> = list.and_then(|a| a.iter().map(|n| n.as_str().filter(|n| known_language(n)).map(String::from)).collect());
            let name = m["speech_name"].as_str().filter(|n| !n.is_empty()).map(String::from);
            match (names, name) {
                (Some(names), Some(name)) => (names, Some(name)),
                _ => bail!("{id}: speech.cpp models have languages (names of transcription_languages.json) and a speech_name"),
            }
        } else {
            (vec![], None)
        };
        let tokenizer = if m["tokenizer"].is_null() { None } else { Some(parse_repo(&m["tokenizer"], None).map_err(|e| e.context(id.clone()))?) };
        let ct2 = family.kind() == "ctranslate2";
        if tokenizer.is_some() != ct2 || languages.as_deref().is_some_and(|s| !s.is_empty()) != (ct2 || family.kind() == "llama") {
            bail!("{id}: invalid tokenizer or language table for {}", family.name());
        }
        let ggml = (family == Family::Whisper && m["repo"] == "ggerganov/whisper.cpp").then(|| {
            format!("ggml-{}.bin", if id == "large-v3-turbo-int8" { "large-v3-turbo-q8_0" } else { &id })
        });
        let weights = parse_repo(m, ggml.as_deref()).map_err(|e| e.context(id.clone()))?;
        if ggml.is_some_and(|name| weights.files.len() != 1 || weights.files[0].path != name) {
            bail!("{id}: expected one GGML file for this Whisper model");
        }
        if family.kind() == "llama" && (weights.files.len() != 1 || !weights.files[0].path.ends_with(".gguf")) {
            bail!("{id}: expected one GGUF");
        }
        let local_endpoint = match &m["local_endpoint"] {
            Value::Null => None,
            Value::String(url) if family == Family::NllbCpp => {
                let endpoint = reqwest::Url::parse(url)?;
                if !endpoint.port().is_some_and(|port| *url == format!("http://127.0.0.1:{port}")) {
                    bail!("{id}: expected a loopback HTTP origin with an explicit port");
                }
                Some(url.clone())
            }
            _ => bail!("{id}: unexpected local_endpoint"),
        };
        let prompt_style = match (family, &m["prompt_style"]) {
            (Family::Llama, style) => {
                Some(match style.as_str() {
                    Some("hy") => PromptStyle::Hy,
                    Some("plamo") => PromptStyle::Plamo,
                    _ => bail!("{id}: unknown prompt style {style}"),
                })
            }
            (_, Value::Null) => None,
            _ => bail!("{id}: unexpected prompt style"),
        };
        let required = |key: &str| m[key].as_str().filter(|s| !s.trim().is_empty()).map(String::from)
            .ok_or_else(|| anyhow::anyhow!("{id}: missing {key}"));
        models.push(CatalogModel {
            license: required("license")?,
            commercial_use: required("commercial_use")?,
            author: required("author")?,
            license_url: required("license_url")?,
            notice_url: m["notice_url"].as_str().map(String::from),
            license_details: serde_json::from_value(m["license_details"].clone())?,
            weights,
            local_endpoint,
            prompt_style,
            id,
            family,
            high_accuracy,
            languages,
            speech_languages,
            speech_name,
            takes_language,
            tokenizer,
        });
    }
    Ok(models)
}

pub fn ct2_whisper_catalog() -> &'static [CatalogModel] {
    static MODELS: std::sync::OnceLock<Vec<CatalogModel>> = std::sync::OnceLock::new();
    MODELS.get_or_init(|| parse_catalog(include_str!("../../data/ct2_whisper_catalog.json")).expect("CT2 Whisper catalog"))
}

pub fn catalog() -> &'static [CatalogModel] {
    static MODELS: std::sync::OnceLock<Vec<CatalogModel>> = std::sync::OnceLock::new();
    MODELS.get_or_init(|| parse_catalog(CATALOG).expect("model_catalog.json"))
}

/// The catalog's model `id`
pub fn model(id: &str) -> Option<&'static CatalogModel> {
    catalog().iter().find(|m| m.id == id)
}

/// The catalog's speech.cpp model `id`
pub fn speech_model(id: &str) -> Option<&'static CatalogModel> {
    model(id).filter(|m| m.family == Family::Speech)
}

/// The catalog's CTranslate2 model `id`
pub fn ctranslate2_model(id: &str) -> Result<&'static CatalogModel> {
    model(id).filter(|m| m.family.kind() == "ctranslate2").ok_or_else(|| anyhow::anyhow!("unknown weight type {id}"))
}

/// Section and model key in languages.yml for the offline translation model.
pub fn offline_language_table(weight_type: &str) -> (&'static str, &str) {
    let model = model(weight_type);
    let section = if model.is_some_and(|m| m.family == Family::Llama) { "LlamaCpp" } else { "CTranslate2" };
    (section, model.and_then(|m| m.languages.as_deref()).unwrap_or(weight_type))
}

// ------------------------------------------------------------------------ the verified marker

/// {relative path: {size, mtime}} of the files under `root`, mtime as Python's round(st_mtime, 3)
fn file_stats(root: &Path) -> Map<String, Value> {
    fn walk(root: &Path, dir: &Path, out: &mut Map<String, Value>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut dirs = vec![];
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else { continue };
            // os.walk lists a linked directory but does not go into it
            if kind.is_dir() || (kind.is_symlink() && path.is_dir()) {
                if kind.is_dir() {
                    dirs.push(path);
                }
                continue;
            }
            if entry.file_name() == MARKER {
                continue;
            }
            let Ok(meta) = std::fs::metadata(&path) else { continue };
            let Some(mtime) = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()) else { continue };
            // st_mtime is sec + nsec * 1e-9; "{:.3}" rounds the exact value half to even, as round() does
            let mtime = mtime.as_secs() as f64 + mtime.subsec_nanos() as f64 * 1e-9;
            let mtime: f64 = format!("{mtime:.3}").parse().unwrap();
            let rel = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            out.insert(rel, json!({"size": meta.len(), "mtime": mtime}));
        }
        for d in dirs {
            walk(root, &d, out);
        }
    }
    let mut out = Map::new();
    walk(root, root, &mut out);
    out
}

/// The files under `root` are the ones recorded when they last loaded (same set, sizes and mtimes)
pub fn is_verified(root: &Path) -> bool {
    verified_for(root, None)
}

fn verified_for(root: &Path, digest: Option<&str>) -> bool {
    let Ok(text) = std::fs::read(root.join(MARKER)) else { return false };
    let Ok(marker) = serde_json::from_slice::<Value>(&text) else { return false };
    if digest.is_some() && marker["sha256"].as_str() != digest { return false; }
    let Some(recorded) = marker.get("verified_files").and_then(Value::as_object).filter(|r| !r.is_empty()) else {
        return false;
    };
    let current = file_stats(root);
    // compared as numbers: Python reads 1700000000.0 and 1700000000 as equal
    let same = |a: &Value, b: &Value| ["size", "mtime"].iter().all(|k| {
        a.get(k).and_then(Value::as_f64).is_some_and(|x| b.get(k).and_then(Value::as_f64) == Some(x))
    }) && a.as_object().map(|o| o.len()) == b.as_object().map(|o| o.len());
    current.len() == recorded.len() && current.iter().all(|(k, v)| recorded.get(k).is_some_and(|r| same(v, r)))
}

pub fn write_verified(root: &Path) {
    write_marker(root, None);
}

/// The marker of a verified download, for a stand-in file
#[cfg(test)]
pub(crate) fn write_marker_for_test(root: &Path, m: &CatalogModel) {
    write_marker(root, Some(&m.weights.files[0].sha256));
}

fn write_marker(root: &Path, digest: Option<&str>) {
    let stats = file_stats(root);
    if !stats.is_empty() {
        let mut marker = json!({"verified_files": stats});
        if let Some(digest) = digest { marker["sha256"] = json!(digest); }
        let _ = std::fs::write(root.join(MARKER), serde_json::to_vec(&marker).unwrap());
    }
}

/// Check catalog weights on disk without instantiating the native translator.
pub fn weight_files_match(m: &CatalogModel, dir: &Path) -> bool {
    m.weights.files.iter().all(|file| {
        let path = dir.join(&file.path);
        size_of(&path) == file.size && sha256_of(&path).is_ok_and(|hash| hash == file.sha256)
    })
}

/// A GGUF model is there: every file of the catalog at its size (a download cut short is not
/// one; the SHA-256 is checked when it comes) and each .gguf starting with "GGUF"
pub fn gguf_loads(m: &CatalogModel, dir: &Path) -> bool {
    m.weights.files.iter().all(|f| {
        let path = f.path.split('/').fold(dir.to_path_buf(), |p, part| p.join(part));
        let mut magic = [0u8; 4];
        size_of(&path) == f.size
            && (!f.path.ends_with(".gguf") || std::fs::File::open(&path).and_then(|mut file| file.read_exact(&mut magic)).is_ok() && &magic == b"GGUF")
    })
}

/// checkWhisperWeight / checkCTranslate2Weight: the marker, else whether the model loads (then the marker is written)
pub fn check(path: &Path, loads: &dyn Fn(&Path) -> bool) -> bool {
    check_for(path, None, loads)
}

pub(crate) fn single_weight_verified(m: &CatalogModel, dir: &Path) -> bool {
    check_for(dir, Some(&m.weights.files[0].sha256), &|p| weight_files_match(m, p))
}

fn check_for(path: &Path, digest: Option<&str>, loads: &dyn Fn(&Path) -> bool) -> bool {
    if verified_for(path, digest) {
        return true;
    }
    let ok = loads(path);
    if ok {
        write_marker(path, digest);
    }
    ok
}

/// `{endpoint}/{repo}/resolve/{revision}/{path}`, the path quoted as huggingface_hub.hf_hub_url does
/// (urllib.parse.quote: letters, digits and "_.-~/" kept)
pub fn resolve_url(endpoint: &str, repo: &str, revision: &str, path: &str) -> String {
    use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
    const QUOTE: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC.remove(b'_').remove(b'.').remove(b'-').remove(b'~').remove(b'/');
    format!("{endpoint}/{repo}/resolve/{revision}/{}", utf8_percent_encode(path, QUOTE))
}

/// downloadFile: up to 3 attempts, none more after a 4xx other than 429; a failed attempt's file is removed.
/// `expected`: the size to count `progress` against when the server does not tell it (GitHub's
/// archives come chunked); up to 0.99 then, as it is only about
pub(crate) fn download_file(http: &Http, url: &str, path: &Path, progress: Option<&dyn Fn(f64)>, expected: Option<u64>,
                 what: &str, log: &dyn Fn(&str, &str)) -> bool {
    for attempt in 1..=ATTEMPTS {
        let result = (|| {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut file = std::fs::File::create(path)?;
            let mut total = 0u64;
            http.download(url, &mut |chunk, length| {
                file.write_all(chunk)?;
                total += chunk.len() as u64;
                match (progress, length, expected) {
                    (Some(f), Some(length @ 1..), _) => f(total as f64 / length as f64),
                    (Some(f), _, Some(expected @ 1..)) => f((total as f64 / expected as f64).min(0.99)),
                    _ => {}
                }
                Ok(())
            })
        })();
        match result {
            Ok(()) => return true,
            Err(e) => {
                let _ = std::fs::remove_file(path);
                if let DownloadError::Status(status @ 400..=499) = e {
                    if status != 429 {
                        return false;
                    }
                }
                if attempt < ATTEMPTS {
                    log(&format!("{what} file download failed, retrying ({attempt}/{})", ATTEMPTS - 1), url);
                    std::thread::sleep(BACKOFF * attempt);
                }
            }
        }
    }
    false
}

/// How a model's download ended
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    Done,
    /// why, for the UI: "network" (not got: the connection or the server), "not_found" (the source
    /// does not have it), "write" (the file cannot be written), "sha256" (got, but not the catalog's
    /// file) or "disk_space". `download_model` tells "not_found" and "write" as "network".
    Failed(&'static str),
    /// stopped (`cancel`): the `.part` files are kept for the next time
    Cancelled,
}

/// left free on the drive beside the files
pub(crate) const DISK_MARGIN: u64 = 64 << 20;

/// `path` + ".part": the file while it comes
fn part_of(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".part");
    name.into()
}

fn size_of(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

fn sha256_of(path: &Path) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    let mut file = std::fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            return Ok(format!("{:x}", hash.finalize()));
        }
        hash.update(&buf[..n]);
    }
}

/// The rest of `url` into `part` (`size` bytes in all): from the bytes it has, or from the start
/// when the server cannot resume. `on_bytes` gets the bytes the part has. Ok(true): the part keeps
/// bytes from before this call (resumed), Ok(false): all of it came now. `stopped` is set when it
/// stopped for `cancel` (whatever the flag says afterwards).
fn get_part(http: &Http, url: &str, part: &Path, size: u64, cancel: &AtomicBool, stopped: &std::cell::Cell<bool>,
            on_bytes: &dyn Fn(u64)) -> std::result::Result<bool, DownloadError> {
    if let Some(parent) = part.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let have = size_of(part);
    if have == size {
        return Ok(true);
    }
    let mut file = std::fs::File::options().create(true).write(true).truncate(false).open(part)?;
    let mut get = |from: u64| {
        file.set_len(from)?;
        file.seek(SeekFrom::Start(from))?;
        let mut got = from;
        let result = http.download_interruptible(url, from, Some(cancel), &mut |chunk, _| {
            if cancel.load(Ordering::SeqCst) {
                stopped.set(true);
                return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "cancelled"));
            }
            if chunk.len() as u64 > size.saturating_sub(got) {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "download exceeds pinned size"));
            }
            file.write_all(chunk)?;
            got += chunk.len() as u64;
            on_bytes(got);
            Ok(())
        });
        if matches!(result, Err(DownloadError::Cancelled)) { stopped.set(true); }
        result
    };
    let from = if have > size { 0 } else { have };
    match get(from) {
        Err(DownloadError::RangeIgnored | DownloadError::Status(416)) if from > 0 => get(0).map(|()| false),
        result => result.map(|()| from > 0),
    }
}

/// The complete `part`: its SHA-256 checked, then named `path` (an older file there is replaced).
/// false: not the file (the part is removed)
fn finish(part: &Path, path: &Path, sha256: &str) -> std::io::Result<bool> {
    if sha256_of(part)? != sha256 {
        let _ = std::fs::remove_file(part);
        return Ok(false);
    }
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    std::fs::rename(part, path)?;
    Ok(true)
}

/// Receive a pinned file into its .part, resume/retry, and publish only after SHA-256 verification.
#[allow(clippy::too_many_arguments)]
pub(crate) fn download_verified(http: &Http, url: &str, path: &Path, size: u64, sha256: &str,
                                cancel: &AtomicBool, on_bytes: &dyn Fn(u64), verifying: &dyn Fn(),
                                log: &dyn Fn(&str, &str)) -> Outcome {
    let part = part_of(path);
    let mut reason = None;
    for attempt in 1..=ATTEMPTS {
        if cancel.load(Ordering::SeqCst) {
            return Outcome::Cancelled;
        }
        let stopped = std::cell::Cell::new(false);
        let result = get_part(http, url, &part, size, cancel, &stopped, on_bytes);
        // stopped for the cancel: not an attempt that failed, even when the cancel was taken back
        // meanwhile (the caller sees the flag and goes on from the part)
        if stopped.get() || cancel.load(Ordering::SeqCst) {
            return Outcome::Cancelled;
        }
        reason = match result {
            Ok(resumed) => match { verifying(); finish(&part, path, sha256) } {
                Ok(true) => None,
                // the bytes from an earlier attempt may be the wrong ones: once more from the start
                Ok(false) if resumed => Some("sha256"),
                // all of it came now and is not the catalog's file: getting it again gives the same
                Ok(false) => {
                    log("weight file is not the catalog's (sha256)", url);
                    return Outcome::Failed("sha256");
                }
                Err(e) => {
                    log(&format!("cannot keep the downloaded file: {e}"), url);
                    Some("write")
                }
            },
            Err(DownloadError::Status(status @ 400..=499)) if status != 429 => {
                log(&format!("weight file download failed ({status})"), url);
                return Outcome::Failed(if matches!(status, 404 | 410) { "not_found" } else { "network" });
            }
            Err(DownloadError::Other(e)) if e.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::InvalidData) => {
                let _ = std::fs::remove_file(&part);
                return Outcome::Failed("sha256");
            }
            Err(DownloadError::Other(e)) if e.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::StorageFull) => Some("disk_full"),
            Err(DownloadError::Other(e)) if e.downcast_ref::<std::io::Error>().is_some() => Some("write"),
            Err(DownloadError::Other(e)) if e.downcast_ref::<reqwest::Error>().is_some_and(|e| e.is_connect() || e.is_timeout()) => Some("offline"),
            Err(_) => Some("network"),
        };
        let Some(why) = reason else { break };
        if attempt < ATTEMPTS {
            log(&format!("weight file download failed ({why}), retrying ({attempt}/{})", ATTEMPTS - 1), url);
            std::thread::sleep(BACKOFF * attempt);
        }
    }
    if let Some(reason) = reason {
        return Outcome::Failed(reason);
    }
    Outcome::Done
}

/// downloadWhisperWeight / downloadCTranslate2Weight for a model of the catalog, unless it already
/// loads: its files at the catalog's commit from `endpoint` (no "/" at the end), then the
/// tokenizer's in the Hugging Face cache layout v3.6.x's transformers wrote
/// (`tokenizer/models--org--name/snapshots/<commit>/`, `refs/main` once they are all there). A file
/// of the catalog's size is not fetched again. Up to 3 attempts a file, each resuming its `.part`;
/// none more after a 4xx other than 429, nor after a file got whole in one attempt that is not the
/// catalog's. `progress`: the bytes of the whole model there, 0 to 1.
#[allow(clippy::too_many_arguments)]
pub fn download_model(http: &Http, endpoint: &str, root: &Path, m: &CatalogModel, loads: &dyn Fn(&Path) -> bool,
                      cancel: &AtomicBool, progress: &dyn Fn(f64), log: &dyn Fn(&str, &str)) -> Outcome {
    // The reasons VRCT Server knows
    match fetch(http, endpoint, root, m, loads, cancel, progress, log) {
        Outcome::Failed("write" | "disk_full" | "not_found" | "offline") => Outcome::Failed("network"),
        other => other,
    }
}

/// The bytes of a desktop app's model still to get: a stopped download goes on from its `.part`
pub(crate) fn bytes_left(root: &Path, m: &CatalogModel) -> u64 {
    let dir = m.dir(root);
    m.weights.files.iter().map(|f| f.size.saturating_sub(size_of(&part_of(&dir.join(&f.path))))).sum()
}

/// `download_model` with every reason, for the desktop app
#[allow(clippy::too_many_arguments)]
pub(crate) fn fetch_model(http: &Http, endpoint: &str, root: &Path, m: &CatalogModel, loads: &dyn Fn(&Path) -> bool,
                          cancel: &AtomicBool, progress: &dyn Fn(f64), log: &dyn Fn(&str, &str)) -> Outcome {
    match fetch(http, endpoint, root, m, loads, cancel, progress, log) {
        Outcome::Failed("disk_full") => Outcome::Failed("disk_space"),
        Outcome::Failed("offline") => Outcome::Failed("network"),
        other => other,
    }
}

#[allow(clippy::too_many_arguments)]
fn fetch(http: &Http, endpoint: &str, root: &Path, m: &CatalogModel, loads: &dyn Fn(&Path) -> bool,
         cancel: &AtomicBool, progress: &dyn Fn(f64), log: &dyn Fn(&str, &str)) -> Outcome {
    let dir = m.dir(root);
    let tokenizer = m.tokenizer.as_ref().map(|t| (t, dir.join("tokenizer").join(format!("models--{}", t.repo.replace('/', "--")))));
    let tokenizer_there = m.tokenizer.as_ref().is_none_or(|t| {
        crate::hf_cache::snapshot_dir(&dir.join("tokenizer"), &t.repo).is_ok_and(|s| t.files.iter().all(|f| s.join(&f.path).is_file()))
    });
    let verify_hash = m.verifies_weight_hash();
    if tokenizer_there && (if verify_hash { single_weight_verified(m, &dir) } else { check(&dir, loads) }) {
        progress(1.0);
        return Outcome::Done;
    }
    let mut files: Vec<(String, PathBuf, &CatalogFile)> = vec![];
    for (repo, base) in std::iter::once((&m.weights, dir.clone()))
        .chain(tokenizer.iter().map(|(t, cache)| (*t, cache.join("snapshots").join(&t.revision)))) {
        for f in &repo.files {
            let path = f.path.split('/').fold(base.clone(), |p, part| p.join(part));
            let source = m.local_endpoint.as_deref().unwrap_or(endpoint);
            files.push((resolve_url(source, &repo.repo, &repo.revision, &f.path), path, f));
        }
    }
    // A failed digest check above requires a replacement even at the expected size.
    let there = |path: &Path, f: &CatalogFile| !verify_hash && path.is_file() && size_of(path) == f.size;
    let todo: Vec<_> = files.iter().filter(|(_, path, f)| !there(path, f)).collect();
    let mut done: u64 = files.iter().filter(|(_, path, f)| there(path, f)).map(|(_, _, f)| f.size).sum();
    if !todo.is_empty() {
        if let Err(e) = std::fs::create_dir_all(&dir) {
            log(&format!("cannot make the weights folder: {e}"), &m.id);
            return Outcome::Failed("write");
        }
        let need = todo.iter().map(|(_, path, f)| f.size.saturating_sub(size_of(&part_of(path)))).sum::<u64>() + DISK_MARGIN;
        if let Some(free) = crate::platform::free_space(&dir) {
            if free < need {
                log(&format!("not enough disk space ({free} bytes free, {need} needed)"), &m.id);
                return Outcome::Failed("disk_space");
            }
        }
    }
    let total = m.size().max(1) as f64;
    for (url, path, f) in todo {
        let outcome = download_verified(http, url, path, f.size, &f.sha256, cancel,
            &|got| progress(((done + got) as f64 / total).min(1.0)), &|| {}, log);
        match outcome {
            Outcome::Done => {}
            other => return other,
        }
        done += f.size;
    }
    // the snapshot is named only once it is complete
    if let Some((t, cache)) = &tokenizer {
        let named = std::fs::create_dir_all(cache.join("refs")).and_then(|()| std::fs::write(cache.join("refs").join("main"), &t.revision));
        if let Err(e) = named {
            log(&format!("cannot name the tokenizer snapshot: {e}"), &t.repo);
            return Outcome::Failed("write");
        }
    }
    progress(1.0);
    Outcome::Done
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(list: &Value) -> Vec<&str> {
        list.as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect()
    }

    /// A stop for the cancel is told as such, apart from the flag (which may be taken back before
    /// download_model looks at it: then it is Cancelled, not a failed attempt)
    #[test]
    fn a_stop_for_the_cancel_is_told_whatever_the_flag_says_after() {
        let root = crate::app::test_server(|_| (200, vec![b'x'; 100]));
        let http = Http::redirected(&root).unwrap();
        let dir = std::env::temp_dir().join(format!("vrct-weights-stop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let part = dir.join("model.bin.part");
        let (cancel, stopped) = (AtomicBool::new(true), std::cell::Cell::new(false));
        assert!(get_part(&http, "https://huggingface.co/a/b/resolve/x/model.bin", &part, 100, &cancel, &stopped, &|_| {}).is_err());
        assert!(stopped.get());
        // not cancelled: not stopped
        cancel.store(false, Ordering::SeqCst);
        let stopped = std::cell::Cell::new(false);
        assert!(get_part(&http, "https://huggingface.co/a/b/resolve/x/model.bin", &part, 100, &cancel, &stopped, &|_| {}).is_ok());
        assert!(!stopped.get());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The desktop app tells why a download failed; VRCT Server keeps the reasons it knows
    #[test]
    fn the_desktop_gets_the_reason_of_a_failed_download() {
        let dir = std::env::temp_dir().join(format!("vrct-weights-reason-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("file");
        std::fs::write(&file, b"").unwrap();
        let m = model("base").unwrap();
        let cancel = AtomicBool::new(false);
        let both = |status: u16, root: &Path| {
            let http = Http::redirected(&crate::app::test_server(move |_| (status, vec![]))).unwrap();
            let loads: &dyn Fn(&Path) -> bool = &|_| false;
            (fetch_model(&http, "https://huggingface.co", root, m, loads, &cancel, &|_| {}, &|_, _| {}),
             download_model(&http, "https://huggingface.co", root, m, loads, &cancel, &|_| {}, &|_, _| {}))
        };
        let failed = Outcome::Failed;
        assert_eq!(both(404, &dir), (failed("not_found"), failed("network")));
        assert_eq!(both(403, &dir), (failed("network"), failed("network")));
        // the folder cannot be made below a file
        assert_eq!(both(200, &file), (failed("write"), failed("network")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_catalog_is_the_selectable_weight_types_in_their_order() {
        for kind in ["whisper", "speech", "llama"] {
            let upper = kind.to_uppercase();
            let catalog: Vec<&str> = catalog().iter().filter(|m| m.family.kind() == kind).map(|m| m.id.as_str()).collect();
            let list = crate::config::default_of(&format!("SELECTABLE_{upper}_WEIGHT_TYPE_LIST")).unwrap();
            let dict = crate::config::default_of(&format!("SELECTABLE_{upper}_WEIGHT_TYPE_DICT")).unwrap();
            assert_eq!(catalog, ids(list), "{kind}");
            assert_eq!(catalog, dict.as_object().unwrap().keys().map(String::as_str).collect::<Vec<_>>(), "{kind}");
        }
    }

    #[test]
    fn desktop_and_server_whisper_ids_keep_separate_weights() {
        let legacy = ct2_whisper_catalog();
        assert_eq!(legacy.len(), 9);
        for old in legacy {
            assert!(old.weights.files.iter().any(|f| f.path == "model.bin"));
            if matches!(old.id.as_str(), "large-v1" | "large-v2") {
                assert!(model(&old.id).is_none(), "{} is now Server-only", old.id);
                continue;
            }
            let desktop = model(&old.id).unwrap();
            assert!(desktop.is_whisper_ggml());
            assert_eq!(desktop.weights.files.len(), 1);
            assert_ne!(desktop.dir(Path::new("root")), old.dir(Path::new("root")));
        }
    }

    #[test]
    fn ggml_marker_requires_the_catalog_digest() {
        let dir = std::env::temp_dir().join(format!("vrct-ggml-marker-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut m = parse_catalog(CATALOG).unwrap().into_iter().find(|m| m.id == "base").unwrap();
        let file = dir.join(&m.weights.files[0].path);
        std::fs::write(&file, b"data").unwrap();
        m.weights.files[0].size = 4;
        write_verified(&dir); // An old-style marker, even at the expected size, is insufficient.
        assert!(!single_weight_verified(&m, &dir));
        m.weights.files[0].sha256 = sha256_of(&file).unwrap();
        assert!(single_weight_verified(&m, &dir));
        assert!(verified_for(&dir, Some(&m.weights.files[0].sha256)));
        m.weights.files[0].sha256 = "0".repeat(64);
        assert!(!single_weight_verified(&m, &dir));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn every_ctranslate2_model_has_a_language_table_and_its_tokenizer() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../data/translation_settings/languages/languages.yml");
        let yaml: serde_yaml::Value = serde_yaml::from_slice(&std::fs::read(path).unwrap()).unwrap();
        for m in catalog().iter().filter(|m| m.family.kind() == "ctranslate2") {
            let key = m.languages.as_deref().unwrap();
            assert!(yaml["CTranslate2"][key]["source"].is_mapping(), "{}: {key}", m.id);
            let files: Vec<&str> = m.tokenizer.as_ref().unwrap().files.iter().map(|f| f.path.as_str()).collect();
            let expected: &[&str] = if m.family == Family::M2m100 { &["sentencepiece.bpe.model", "vocab.json"] } else { &["tokenizer.json"] };
            assert_eq!(files, expected, "{}", m.id);
        }
        assert_eq!(offline_language_table("nllb-200-3.3B-ct2-int8"), ("CTranslate2", "nllb-200-3.3B-ct2-int8"));
        assert_eq!(offline_language_table("not-in-the-catalog"), ("CTranslate2", "not-in-the-catalog"));
    }

    #[test]
    fn llama_models_require_one_gguf_a_prompt_and_a_language_table() {
        let mut catalog: Value = serde_json::from_str(CATALOG).unwrap();
        let hy = model("hy-mt3-1.8b").unwrap();
        let plamo = model("plamo-3-translate-0.8b").unwrap();
        let plamo_2b = model("plamo-3-translate-2b").unwrap();
        assert_eq!((hy.family, hy.prompt_style, hy.size()), (Family::Llama, Some(PromptStyle::Hy), 1_348_432_160));
        assert_eq!((plamo.family, plamo.prompt_style, plamo.size()), (Family::Llama, Some(PromptStyle::Plamo), 573_126_848));
        assert_eq!((plamo_2b.family, plamo_2b.prompt_style, plamo_2b.size()), (Family::Llama, Some(PromptStyle::Plamo), 1_807_203_040));
        for (m, language_key) in [(hy, &hy.id), (plamo, &plamo.id), (plamo_2b, &plamo.id)] {
            assert_eq!(offline_language_table(&m.id), ("LlamaCpp", language_key.as_str()));
            assert_eq!(m.dir(Path::new("root")), Path::new("root").join("weights/llama").join(&m.id));
        }
        let entry = catalog["models"].as_array_mut().unwrap().iter().find(|m| m["id"] == hy.id).unwrap();
        for (key, value) in [("prompt_style", json!("other")), ("languages", Value::Null), ("files", json!([]))] {
            let mut bad = entry.clone();
            bad[key] = value;
            assert!(parse_catalog(&json!({"version":1, "models":[bad]}).to_string()).is_err(), "{key}");
        }
    }

    #[test]
    fn nllb_cpp_uses_the_same_flores_codes_as_the_ct2_model() {
        let model = model("nllb-200-distilled-600m-q4_k_m").unwrap();
        let table = offline_language_table(&model.id);
        assert_eq!(table, offline_language_table("nllb-200-distilled-600M-ct2-int8"));
        let yaml: serde_yaml::Value = serde_yaml::from_str(include_str!("../../data/translation_settings/languages/languages.yml")).unwrap();
        let languages = &yaml[table.0][table.1];
        for side in ["source", "target"] {
            assert_eq!(languages[side].as_mapping().unwrap().len(), 202);
            for (name, code) in [("Japanese", "jpn_Jpan"), ("English", "eng_Latn"), ("Chinese Traditional", "zho_Hant")] {
                assert_eq!(languages[side][name], code);
            }
        }
        assert!(model.verifies_weight_hash() && model.tokenizer.is_none() && model.prompt_style.is_none());
    }

    /// speech info FILE --json reads general.name and the supported languages from the pinned GGUF.
    #[test]
    fn every_speech_request_matches_its_gguf_metadata() {
        let info: Value = serde_json::from_str(include_str!("../../testdata/weights/speech_info.json")).unwrap();
        let table: Value = serde_json::from_str(include_str!("../../data/transcription_languages.json")).unwrap();
        for model in catalog().iter().filter(|m| m.family == Family::Speech) {
            let file = &model.weights.files[0];
            let meta = info.get(&file.sha256).unwrap_or_else(|| panic!("{}: record speech info for {}", model.id, file.path));
            assert_eq!(model.speech_name.as_deref(), meta["name"].as_str(), "{}", model.id);
            let codes = meta["languages"].as_array().unwrap();
            for language in &model.speech_languages {
                for (country, engines) in table[language].as_object().unwrap() {
                    assert!(codes.contains(&engines["Whisper"]), "{}: {language}/{country}", model.id);
                }
            }
        }
    }

    /// A speech.cpp model is there when its files are whole: the catalog's size, and "GGUF" first
    #[test]
    fn a_speech_model_loads_only_when_its_files_are_whole() {
        let m = model("haas-ja-v1.0").unwrap();
        assert_eq!((m.family, m.family.kind(), m.languages.is_none(), m.tokenizer.is_none()), (Family::Speech, "speech", true, true));
        assert_eq!((m.speech_languages.clone(), m.speech_name.as_deref()), (vec!["Japanese".to_string()], Some("Haas-ja-v1.0")));
        assert!(speech_model("haas-ja-v1.0").is_some() && speech_model("base").is_none());
        // only Qwen3-ASR takes a language
        assert!(!m.takes_language && speech_model("qwen3-asr-1.7b").unwrap().takes_language);
        assert!(ctranslate2_model("haas-ja-v1.0").is_err() && ctranslate2_model("base").is_err());
        let (path, size) = (&m.weights.files[0].path, m.weights.files[0].size);
        let dir = std::env::temp_dir().join(format!("vrct-speech-loads-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!gguf_loads(m, &dir), "no file");
        let write = |len: u64, head: &[u8]| {
            let mut file = std::fs::File::create(dir.join(path)).unwrap();
            file.write_all(head).unwrap();
            file.set_len(len).unwrap();
        };
        write(size - 1, b"GGUF");
        assert!(!gguf_loads(m, &dir), "cut short");
        write(size, b"NOPE");
        assert!(!gguf_loads(m, &dir), "not a GGUF");
        write(size, b"GGUF");
        assert!(gguf_loads(m, &dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_bad_catalog_entry_is_refused() {
        let file = r#"{"path": "model.bin", "size": 1, "sha256": "0000000000000000000000000000000000000000000000000000000000000000"}"#;
        let rev = "0123456789abcdef0123456789abcdef01234567";
        let catalog = |model: &str| format!(r#"{{"version": 1, "models": [{model}]}}"#);
        let whisper = |id: &str, rev: &str, file: &str| catalog(&format!(
            r#"{{"id": "{id}", "family": "whisper", "license": "MIT", "commercial_use": "allowed", "author": "Test",
                 "license_url": "https://example.com/v1/LICENSE", "repo": "a/b", "revision": "{rev}", "files": [{file}]}}"#));
        assert_eq!(parse_catalog(&whisper("tiny", rev, file)).unwrap()[0].size(), 1);
        for bad_id in ["", ".x", "a/b", "a b", "..", r"a\\b"] {
            assert!(parse_catalog(&whisper(bad_id, rev, file)).is_err(), "{bad_id}");
        }
        assert!(parse_catalog(&whisper("tiny", "main", file)).is_err());
        assert!(parse_catalog(&whisper("tiny", &rev.to_uppercase(), file)).is_err());
        for path in ["../model.bin", "/model.bin", "C:/model.bin", "C:model.bin", "a/../../b", "model.bin:x", r"a\\b", "",
                     "pytorch_model.bin", "x.pt", "x.PTH", "x.pkl", "x.pickle", "x.ckpt", "./config.json"] {
            let f = file.replace("model.bin", path);
            assert!(parse_catalog(&whisper("tiny", rev, &f)).is_err(), "{path}");
        }
        assert!(parse_catalog(&whisper("tiny", rev, "")).is_err(), "no files");
        assert!(parse_catalog(&whisper("tiny", rev, &file.replace("\"size\": 1", "\"size\": 0"))).is_err());
        assert!(parse_catalog(&whisper("tiny", rev, &file.replace("000\"", "00\""))).is_err(), "short sha256");
        assert!(parse_catalog(&whisper("tiny", rev, &format!("{file}, {file}"))).is_err(), "the same file twice");
        let one = whisper("tiny", rev, file);
        let inner = &one[r#"{"version": 1, "models": ["#.len()..one.len() - 2];
        assert!(parse_catalog(&catalog(&format!("{inner}, {inner}"))).is_err(), "the same id twice");
        assert!(parse_catalog(&one.replace("\"whisper\"", "\"gguf\"")).is_err(), "unknown family");
        assert!(parse_catalog(&one.replace("\"whisper\"", "\"nllb\"")).is_err(), "CTranslate2 without languages");
        // a speech.cpp model has a non-empty array of known languages and the name its server knows it by
        let speech = |extra: &str| one.replace("\"whisper\"", "\"speech\"").replace("\"license\"", &format!("{extra}, \"license\""));
        let name = "\"speech_name\": \"X\"";
        assert!(parse_catalog(&speech(&format!("\"languages\": [\"Japanese\"], {name}"))).is_ok());
        for extra in [name.to_string(), format!("\"languages\": \"Japanese\", {name}"), format!("\"languages\": [], {name}"),
                      format!("\"languages\": [\"Klingon\"], {name}"), format!("\"languages\": [1], {name}"),
                      "\"languages\": [\"Japanese\"]".to_string(), "\"languages\": [\"Japanese\"], \"speech_name\": \"\"".to_string()] {
            assert!(parse_catalog(&speech(&extra)).is_err(), "{extra}");
        }
        // takes_language: a boolean of speech.cpp models, false when absent
        let base = format!("\"languages\": [\"Japanese\"], {name}");
        assert!(parse_catalog(&speech(&format!("{base}, \"takes_language\": true"))).unwrap()[0].takes_language);
        assert!(!parse_catalog(&speech(&format!("{base}, \"takes_language\": false"))).unwrap()[0].takes_language);
        assert!(parse_catalog(&speech(&format!("{base}, \"takes_language\": \"yes\""))).is_err());
        assert!(parse_catalog(&one.replace("\"license\"", "\"takes_language\": true, \"license\"")).is_err(), "not a speech.cpp model");
        assert!(parse_catalog(&one.replace("\"a/b\"", "\"../b\"")).is_err());
        assert!(parse_catalog(&one.replace("\"version\": 1", "\"version\": 2")).is_err());
    }
}
