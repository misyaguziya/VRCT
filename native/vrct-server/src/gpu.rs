//! The NVIDIA part of CTranslate2, downloaded only when the user asks (the settings page): cuBLAS
//! from NVIDIA's own wheel on PyPI, the version and SHA-256 VRCT pins in native/third_party.toml
//! (nvidia-cublas-cu12). The installer has the CPU ctranslate2.dll only; it loads
//! cublas64_12.dll by name at the first GPU call (CUDA_DYNAMIC_LOADING), so the two DLLs are loaded
//! here first by their full paths. cuDNN is not needed: the Windows wheel is built without it
//! (ctranslate2.dll never names cudnn64_9.dll, and it stays unloaded on the GPU).
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use vrct_backend::net::{DownloadError, Http};
use vrct_backend::weights::Outcome;

pub struct Part {
    pub id: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    /// the wheel's bytes (what is downloaded)
    pub size: u64,
    /// (path in the wheel, size) of the DLLs to take out, in the order they are loaded
    pub files: &'static [(&'static str, u64)],
    /// the license in the wheel, kept beside the DLLs as License.txt
    pub license: &'static str,
    pub license_url: &'static str,
}

/// cuBLAS 12.8.4.1 (CUDA 12): third_party.toml's [nvidia-cublas-cu12]. Its license, NVIDIA's CUDA
/// EULA, lists cublas.dll and cublasLt.dll in Attachment A (distributable).
pub const NVIDIA: Part = Part {
    id: "nvidia",
    url: "https://files.pythonhosted.org/packages/70/61/7d7b3c70186fb651d0fbd35b01dbfc8e755f69fd58f817f3d0f642df20c3/nvidia_cublas_cu12-12.8.4.1-py3-none-win_amd64.whl",
    sha256: "47e9b82132fa8d2b4944e708049229601448aaad7e6f296f630f2d1a32de35af",
    size: 567_544_208,
    files: &[("nvidia/cublas/bin/cublasLt64_12.dll", 674_667_520), ("nvidia/cublas/bin/cublas64_12.dll", 113_716_224)],
    license: "nvidia_cublas_cu12-12.8.4.1.dist-info/License.txt",
    license_url: "https://docs.nvidia.com/cuda/eula/index.html",
};

const LICENSE: &str = "License.txt";

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn size_of(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

impl Part {
    /// `<data>/gpu/<id>`
    pub fn dir(&self, data: &Path) -> PathBuf {
        data.join("gpu").join(self.id)
    }

    /// The bytes on disk once it is there
    pub fn disk_size(&self) -> u64 {
        self.files.iter().map(|(_, size)| size).sum()
    }

    /// Every DLL at its size, and the license
    pub fn present(&self, data: &Path) -> bool {
        let dir = self.dir(data);
        self.files.iter().all(|(path, size)| size_of(&dir.join(file_name(path))) == *size) && dir.join(LICENSE).is_file()
    }

    fn wheel(&self, data: &Path) -> PathBuf {
        data.join("gpu").join(format!("{}.whl", self.id))
    }
}

/// Downloads the wheel (a `.part` left by a cancel or a cut is resumed), checks its SHA-256, takes
/// the DLLs and the license out of it, and removes it
pub fn fetch(part: &Part, http: &Http, data: &Path, cancel: &AtomicBool, progress: &dyn Fn(f64)) -> Outcome {
    let wheel = part.wheel(data);
    let partial = wheel.with_extension("whl.part");
    if std::fs::create_dir_all(wheel.parent().unwrap()).is_err() {
        return Outcome::Failed("write");
    }
    let mut from = size_of(&partial);
    if from > part.size {
        from = 0;
    }
    let got = get(http, part, &partial, from, cancel, progress);
    let got = match got {
        // the server would not resume: from the start
        Err(DownloadError::RangeIgnored) => get(http, part, &partial, 0, cancel, progress),
        other => other,
    };
    if cancel.load(Ordering::SeqCst) {
        return Outcome::Cancelled;
    }
    match got {
        Ok(()) => {}
        Err(DownloadError::Other(e)) if e.downcast_ref::<std::io::Error>().is_some() => return Outcome::Failed("write"),
        Err(DownloadError::Other(e)) if e.downcast_ref::<reqwest::Error>().is_some_and(|e| e.is_connect() || e.is_timeout()) => {
            return Outcome::Failed("offline")
        }
        Err(_) => return Outcome::Failed("network"),
    }
    match sha256_of(&partial) {
        Ok(hash) if hash == part.sha256 => {}
        // not NVIDIA's file: nothing of it is kept
        Ok(_) => {
            let _ = std::fs::remove_file(&partial);
            return Outcome::Failed("sha256");
        }
        Err(_) => return Outcome::Failed("write"),
    }
    let dir = part.dir(data);
    if extract(&partial, part, &dir).is_err() {
        let _ = std::fs::remove_dir_all(&dir);
        return Outcome::Failed("write");
    }
    let _ = std::fs::remove_file(&partial);
    Outcome::Done
}

fn get(http: &Http, part: &Part, partial: &Path, from: u64, cancel: &AtomicBool, progress: &dyn Fn(f64)) -> Result<(), DownloadError> {
    let mut file = std::fs::OpenOptions::new().create(true).append(from > 0).write(true).truncate(from == 0).open(partial)?;
    let mut done = from;
    http.download_from(part.url, from, &mut |chunk, _| {
        if cancel.load(Ordering::SeqCst) {
            return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "cancelled"));
        }
        file.write_all(chunk)?;
        done += chunk.len() as u64;
        progress((done as f64 / part.size as f64).min(1.0));
        Ok(())
    })
}

fn sha256_of(path: &Path) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    std::io::copy(&mut std::fs::File::open(path)?, &mut hash)?;
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Takes only the part's DLLs (checked against their sizes) and its license out of the wheel,
/// flat into `dir`
pub fn extract(wheel: &Path, part: &Part, dir: &Path) -> std::io::Result<()> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(wheel)?)?;
    std::fs::create_dir_all(dir)?;
    let wanted = part.files.iter().map(|(path, size)| (*path, Some(*size), file_name(path))).chain([(part.license, None, LICENSE)]);
    for (path, size, name) in wanted {
        let mut entry = zip.by_name(path)?;
        let target = dir.join(name);
        let copied = std::io::copy(&mut entry, &mut std::fs::File::create(&target)?)?;
        if size.is_some_and(|size| size != copied) {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("{path}: {copied} bytes")));
        }
    }
    Ok(())
}

/// Removes the part. Its DLLs cannot be deleted while they are loaded (until the app restarts), so
/// the folder is first moved aside and removed now or at the next start (`clean`).
pub fn remove(part: &Part, data: &Path) -> std::io::Result<()> {
    let dir = part.dir(data);
    if !dir.exists() {
        return Ok(());
    }
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let aside = data.join("gpu").join(format!("{}.deleted-{stamp}", part.id));
    std::fs::rename(&dir, &aside)?;
    let _ = std::fs::remove_dir_all(&aside);
    Ok(())
}

/// Removes what `remove` could not (the DLLs a previous run had loaded)
pub fn clean(data: &Path) {
    for entry in std::fs::read_dir(data.join("gpu")).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().contains(".deleted-") {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// How many NVIDIA GPUs CUDA sees (0 without an NVIDIA driver), asked once
pub fn nvidia_gpus() -> usize {
    static COUNT: OnceLock<usize> = OnceLock::new();
    *COUNT.get_or_init(vrct_ct2::cuda_device_count)
}

/// Where the CTranslate2 models go: the NVIDIA GPU when the device allows it ("auto"), the part is
/// there and there is an NVIDIA GPU; else the CPU
pub fn ct2_device(device: &str, data: &Path) -> &'static str {
    if device != "cpu" && NVIDIA.present(data) && nvidia_gpus() > 0 { "cuda" } else { "cpu" }
}

/// Loads the part's DLLs by their full paths, once per run (ctranslate2.dll then finds them by
/// name). Plain AddDllDirectory does not do it: ctranslate2.dll's LoadLibrary searches the default
/// folders only, and a missing cuBLAS makes its next call hang, so the GPU is not tried without it.
pub fn load(part: &Part, data: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::LibraryLoader::{LoadLibraryExW, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR};
    static LOADED: Mutex<bool> = Mutex::new(false);
    let mut loaded = LOADED.lock().unwrap();
    if !*loaded {
        let dir = part.dir(data);
        *loaded = part.files.iter().all(|(path, _)| {
            let wide: Vec<u16> = dir.join(file_name(path)).as_os_str().encode_wide().chain([0]).collect();
            let module = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS) };
            !module.is_null()
        });
    }
    *loaded
}
