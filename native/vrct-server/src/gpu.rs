//! The GPU parts of CTranslate2, downloaded only when the user asks (the settings page), from the
//! sources, versions and SHA-256 VRCT pins in native/third_party.toml. The installer has the CPU
//! ctranslate2.dll only.
//!
//! NVIDIA: cuBLAS from NVIDIA's wheel on PyPI ([nvidia-cublas-cu12]). The CPU ctranslate2.dll loads
//! cublas64_12.dll by name at the first GPU call (CUDA_DYNAMIC_LOADING), so the two DLLs are loaded
//! here first by their full paths, without a restart. cuDNN is not needed: the Windows wheel is
//! built without it.
//!
//! AMD: another ctranslate2.dll (CTranslate2's ROCm wheel, [ctranslate2-rocm]) and the ROCm
//! libraries it needs ([rocm-libraries]), as VRCT's ct2-rocm folder. The apps delay-load
//! ctranslate2.dll (their build.rs), and `preload_amd` loads the ROCm one by its full path at the
//! start, before anything calls CTranslate2 (VRCT's preload_rocm): a switch between the two needs
//! a restart.
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use vrct_backend::net::{DownloadError, Http};
use vrct_backend::weights::Outcome;

/// One download of a part: what is taken out of it lands flat in the part's folder, but the
/// folders of `dirs`, which keep their path under `base`
pub struct Source {
    pub url: &'static str,
    pub sha256: &'static str,
    /// the download's bytes
    pub size: u64,
    /// the wheel to open inside the download (CTranslate2 publishes a zip of wheels)
    pub nested: Option<&'static str>,
    /// the folder of the files in the wheel
    pub base: &'static str,
    /// (file under `base`, size): the DLLs, in the order they are loaded
    pub files: &'static [(&'static str, u64)],
    /// folders under `base` taken whole (the ROCm kernel libraries)
    pub dirs: &'static [&'static str],
    /// the license in the wheel, kept as License.txt
    pub license: Option<&'static str>,
}

/// A license text downloaded beside the part (the wheel has none)
pub struct Notice {
    pub name: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
}

pub struct Part {
    pub id: &'static str,
    pub sources: &'static [Source],
    pub notices: &'static [Notice],
    /// the bytes on disk once it is there (measured)
    pub disk_size: u64,
    /// (the screen's text key, URL) of the licenses shown
    pub licenses: &'static [(&'static str, &'static str)],
}

/// cuBLAS 12.8.4.1 (CUDA 12): third_party.toml's [nvidia-cublas-cu12]. Its license, NVIDIA's CUDA
/// EULA, lists cublas.dll and cublasLt.dll in Attachment A (distributable).
pub const NVIDIA: Part = Part {
    id: "nvidia",
    sources: &[Source {
        url: "https://files.pythonhosted.org/packages/70/61/7d7b3c70186fb651d0fbd35b01dbfc8e755f69fd58f817f3d0f642df20c3/nvidia_cublas_cu12-12.8.4.1-py3-none-win_amd64.whl",
        sha256: "47e9b82132fa8d2b4944e708049229601448aaad7e6f296f630f2d1a32de35af",
        size: 567_544_208,
        nested: None,
        base: "nvidia/cublas/bin/",
        files: &[("cublasLt64_12.dll", 674_667_520), ("cublas64_12.dll", 113_716_224)],
        dirs: &[],
        license: Some("nvidia_cublas_cu12-12.8.4.1.dist-info/License.txt"),
    }],
    notices: &[],
    disk_size: 674_667_520 + 113_716_224,
    licenses: &[("gpu_part_license", "https://docs.nvidia.com/cuda/eula/index.html")],
};

/// A file of ROCm/rocm-libraries at the tag rocm-7.2.0
macro_rules! rocm_tag {
    ($path:literal) => {
        concat!("https://raw.githubusercontent.com/ROCm/rocm-libraries/5b515cf1bca9959fb434c2414cf79b42fe25e93b/", $path)
    };
}

/// CTranslate2 4.9.0's ROCm build (MIT; hipCUB BSD-3-Clause and spdlog MIT inside) and ROCm 7.2's
/// hipBLAS, rocBLAS, rocSOLVER and hipBLASLt (MIT; rocSOLVER BSD-2-Clause, with LAPACK / MAGMA BSD-3-Clause) with their kernel
/// libraries: third_party.toml's [ctranslate2-rocm] and [rocm-libraries], as VRCT's ct2-rocm. The
/// license texts come from the tags (rocm-libraries' rocm-7.2.0 is commit 5b515cf1).
pub const AMD: Part = Part {
    id: "amd",
    sources: &[
        Source {
            url: "https://github.com/OpenNMT/CTranslate2/releases/download/v4.9.0/rocm-python-wheels-Windows.zip",
            sha256: "99cbc7210f035d04ed2f38aa653e79b2b1dcc90cb7503af72d880785b66b7f84",
            size: 194_022_876,
            nested: Some("temp-windows/ctranslate2-4.9.0-cp311-cp311-win_amd64.whl"),
            base: "ctranslate2/",
            files: &[("ctranslate2.dll", 118_549_504)],
            dirs: &[],
            license: None,
        },
        Source {
            url: "https://repo.radeon.com/rocm/windows/rocm-rel-7.2/rocm_sdk_libraries_custom-7.2.0.dev0-py3-none-win_amd64.whl",
            sha256: "29a155b8f0da7b4ea05481ba665dc08749462a66bfc7cee27a6976bdea41f0cc",
            size: 492_439_790,
            nested: None,
            base: "_rocm_sdk_libraries_custom/bin/",
            files: &[("hipblas.dll", 795_648), ("rocsolver.dll", 74_854_400), ("rocblas.dll", 33_479_680), ("libhipblaslt.dll", 6_121_984)],
            dirs: &["rocblas/library/", "hipblaslt/library/"],
            license: None,
        },
    ],
    notices: &[
        Notice { name: "CTranslate2-LICENSE", url: "https://raw.githubusercontent.com/OpenNMT/CTranslate2/v4.9.0/LICENSE",
                 sha256: "54aa79d9fe3c09e67a16dcd95b9e88676405a6ec174efda31036983cf7672ecb" },
        Notice { name: "hipcub-LICENSE.txt", url: rocm_tag!("projects/hipcub/LICENSE.txt"),
                 sha256: "af1b0bce89e2ab523e43a09ddb8a2e52838e8d772fe89d4c29e86965cb627bc1" },
        Notice { name: "spdlog-LICENSE", url: "https://raw.githubusercontent.com/gabime/spdlog/76fb40d95455f249bd70824ecfcae7a8f0930fa3/LICENSE",
                 sha256: "a7241a379cb98d37788f82c2fc2e484c3ae85dae881fd3406f0637644850926f" },
        Notice { name: "hipblas-LICENSE.md", url: rocm_tag!("projects/hipblas/LICENSE.md"),
                 sha256: "fec91d5fe42b9fef3e0d8088e769c113f8dd6eda614b6bc5a646feacb16c88a4" },
        Notice { name: "rocblas-LICENSE.md", url: rocm_tag!("projects/rocblas/LICENSE.md"),
                 sha256: "b57f384b03b348ca6dc3694dafa3ed7e69003a910fcd9e402eca514f4d86af83" },
        Notice { name: "rocsolver-LICENSE.md", url: rocm_tag!("projects/rocsolver/LICENSE.md"),
                 sha256: "a037bdde286c83bb33b905fbabe2aa4187553b7abe41ae281aa1b2dab89ef95a" },
        Notice { name: "hipblaslt-LICENSE.md", url: rocm_tag!("projects/hipblaslt/LICENSE.md"),
                 sha256: "b185aaa652b0bf066c37a0d6314ce4bf4521e4a3c9bf46edd2f6a777ac522223" },
        Notice { name: "hipblas-common-LICENSE.md", url: rocm_tag!("projects/hipblas-common/LICENSE.md"),
                 sha256: "b185aaa652b0bf066c37a0d6314ce4bf4521e4a3c9bf46edd2f6a777ac522223" },
        Notice { name: "tensile-LICENSE.md", url: rocm_tag!("shared/tensile/LICENSE.md"),
                 sha256: "b185aaa652b0bf066c37a0d6314ce4bf4521e4a3c9bf46edd2f6a777ac522223" },
    ],
    disk_size: 118_549_504 + 795_648 + 74_854_400 + 33_479_680 + 6_121_984 + 123_471_785 + 665_208_229,
    licenses: &[("gpu_part_license_ct2", "https://github.com/OpenNMT/CTranslate2/blob/v4.9.0/LICENSE"),
                ("gpu_part_license_rocm", "https://github.com/ROCm/rocm-libraries/tree/rocm-7.2.0")],
};

const LICENSE: &str = "License.txt";

fn size_of(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

impl Part {
    /// `<data>/gpu/<id>`
    pub fn dir(&self, data: &Path) -> PathBuf {
        data.join("gpu").join(self.id)
    }

    /// The download's bytes, every source
    pub fn size(&self) -> u64 {
        self.sources.iter().map(|s| s.size).sum()
    }

    fn dlls(&self) -> impl Iterator<Item = (&'static str, u64)> + '_ {
        self.sources.iter().flat_map(|s| s.files.iter().copied())
    }

    /// Every DLL at its size and the licenses (written last: a cut extraction has none)
    pub fn present(&self, data: &Path) -> bool {
        let dir = self.dir(data);
        self.dlls().all(|(name, size)| size_of(&dir.join(name)) == size)
            && self.sources.iter().all(|s| s.license.is_none() || dir.join(LICENSE).is_file())
            && self.notices.iter().all(|n| dir.join(n.name).is_file())
    }

    /// `<data>/gpu/<id>-<n>.part` while it downloads, `.dl` once its SHA-256 is checked
    fn download(&self, data: &Path, n: usize, ext: &str) -> PathBuf {
        data.join("gpu").join(format!("{}-{n}.{ext}", self.id))
    }
}

fn failure(e: DownloadError) -> Outcome {
    match e {
        DownloadError::Other(e) if e.downcast_ref::<std::io::Error>().is_some() => Outcome::Failed("write"),
        DownloadError::Other(e) if e.downcast_ref::<reqwest::Error>().is_some_and(|e| e.is_connect() || e.is_timeout()) => {
            Outcome::Failed("offline")
        }
        _ => Outcome::Failed("network"),
    }
}

/// Downloads each source (a `.part` left by a cancel or a cut is resumed, a source already checked
/// is kept), checks its SHA-256, downloads the license texts, takes the files out and removes the
/// downloads
pub fn fetch(part: &Part, http: &Http, data: &Path, cancel: &AtomicBool, progress: &dyn Fn(f64)) -> Outcome {
    if std::fs::create_dir_all(data.join("gpu")).is_err() {
        return Outcome::Failed("write");
    }
    let total = part.size() as f64;
    let mut before = 0;
    for (n, source) in part.sources.iter().enumerate() {
        let (partial, checked) = (part.download(data, n, "part"), part.download(data, n, "dl"));
        if !checked.is_file() {
            let mut from = size_of(&partial);
            if from > source.size {
                from = 0;
            }
            let report = |done: u64| progress(((before + done) as f64 / total).min(1.0));
            let got = match get(http, source.url, &partial, from, cancel, &report) {
                // the server would not resume: from the start
                Err(DownloadError::RangeIgnored) => get(http, source.url, &partial, 0, cancel, &report),
                other => other,
            };
            if cancel.load(Ordering::SeqCst) {
                return Outcome::Cancelled;
            }
            if let Err(e) = got {
                return failure(e);
            }
            match sha256_of(&partial) {
                Ok(hash) if hash == source.sha256 => {}
                // not the pinned file: nothing of it is kept
                Ok(_) => {
                    let _ = std::fs::remove_file(&partial);
                    return Outcome::Failed("sha256");
                }
                Err(_) => return Outcome::Failed("write"),
            }
            if std::fs::rename(&partial, &checked).is_err() {
                return Outcome::Failed("write");
            }
        }
        before += source.size;
    }
    let mut notices = vec![];
    for notice in part.notices {
        let mut text = vec![];
        if let Err(e) = http.download_from(notice.url, 0, &mut |chunk, _| {
            text.extend_from_slice(chunk);
            Ok(())
        }) {
            return failure(e);
        }
        if sha256_hex(&text) != notice.sha256 {
            return Outcome::Failed("sha256");
        }
        notices.push(text);
    }
    let dir = part.dir(data);
    let extracted = part.sources.iter().enumerate().try_for_each(|(n, s)| extract(&part.download(data, n, "dl"), s, &dir))
        .and_then(|()| part.notices.iter().zip(&notices).try_for_each(|(n, text)| std::fs::write(dir.join(n.name), text)));
    if extracted.is_err() {
        let _ = std::fs::remove_dir_all(&dir);
        return Outcome::Failed("write");
    }
    for n in 0..part.sources.len() {
        let _ = std::fs::remove_file(part.download(data, n, "dl"));
    }
    Outcome::Done
}

fn get(http: &Http, url: &str, partial: &Path, from: u64, cancel: &AtomicBool, progress: &dyn Fn(u64)) -> Result<(), DownloadError> {
    let mut file = std::fs::OpenOptions::new().create(true).append(from > 0).write(true).truncate(from == 0).open(partial)?;
    let mut done = from;
    http.download_from(url, from, &mut |chunk, _| {
        if cancel.load(Ordering::SeqCst) {
            return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "cancelled"));
        }
        file.write_all(chunk)?;
        done += chunk.len() as u64;
        progress(done);
        Ok(())
    })
}

fn sha256_of(path: &Path) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    std::io::copy(&mut std::fs::File::open(path)?, &mut hash)?;
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Takes the source's DLLs (checked against their sizes), its folders and its license out of the
/// download (out of the wheel inside it, for CTranslate2's zip) into `dir`
pub fn extract(download: &Path, source: &Source, dir: &Path) -> std::io::Result<()> {
    let file = std::fs::File::open(download)?;
    match source.nested {
        None => extract_wheel(zip::ZipArchive::new(file)?, source, dir),
        Some(member) => {
            let mut wheel = vec![];
            zip::ZipArchive::new(file)?.by_name(member)?.read_to_end(&mut wheel)?;
            extract_wheel(zip::ZipArchive::new(std::io::Cursor::new(wheel))?, source, dir)
        }
    }
}

fn extract_wheel<R: std::io::Read + std::io::Seek>(mut zip: zip::ZipArchive<R>, source: &Source, dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let copy = |zip: &mut zip::ZipArchive<R>, path: &str, target: &Path| -> std::io::Result<u64> {
        let mut entry = zip.by_name(path)?;
        std::io::copy(&mut entry, &mut std::fs::File::create(target)?)
    };
    for (name, size) in source.files {
        let copied = copy(&mut zip, &format!("{}{name}", source.base), &dir.join(name))?;
        if copied != *size {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("{name}: {copied} bytes")));
        }
    }
    for sub in source.dirs {
        let prefix = format!("{}{sub}", source.base);
        let names: Vec<String> = zip.file_names().filter(|n| n.starts_with(&prefix) && !n.ends_with('/')).map(String::from).collect();
        if names.is_empty() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("{sub}: empty")));
        }
        std::fs::create_dir_all(dir.join(sub))?;
        for name in names {
            let rest = &name[prefix.len()..];
            // flat folders only (as in the wheel): nothing lands outside `dir`
            if rest.contains(['/', '\\']) || rest.contains("..") {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, name));
            }
            copy(&mut zip, &name, &dir.join(sub).join(rest))?;
        }
    }
    if let Some(license) = source.license {
        copy(&mut zip, license, &dir.join(LICENSE))?;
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

fn system32(name: &str) -> Option<windows_sys::Win32::Foundation::HMODULE> {
    use windows_sys::Win32::System::LibraryLoader::{LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
    let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let module = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
    (!module.is_null()).then_some(module)
}

fn symbol<T: Copy>(module: windows_sys::Win32::Foundation::HMODULE, name: &std::ffi::CStr) -> Option<T> {
    let f = unsafe { windows_sys::Win32::System::LibraryLoader::GetProcAddress(module, name.as_ptr().cast()) }?;
    Some(unsafe { std::mem::transmute_copy(&f) })
}

/// How many NVIDIA GPUs the driver sees (0 without one), asked once. From nvcuda.dll, not
/// CTranslate2: its device count is the AMD GPUs' with the ROCm ctranslate2.dll.
pub fn nvidia_gpus() -> usize {
    static COUNT: OnceLock<usize> = OnceLock::new();
    *COUNT.get_or_init(|| {
        let Some(cuda) = system32("nvcuda.dll") else { return 0 };
        let init: Option<unsafe extern "system" fn(u32) -> i32> = symbol(cuda, c"cuInit");
        let count: Option<unsafe extern "system" fn(*mut i32) -> i32> = symbol(cuda, c"cuDeviceGetCount");
        let (Some(init), Some(count)) = (init, count) else { return 0 };
        let mut n = 0;
        if unsafe { init(0) } == 0 && unsafe { count(&mut n) } == 0 { n.max(0) as usize } else { 0 }
    })
}

/// What the start found for the AMD part (`preload_amd`)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Amd {
    /// not tried: no part, the CPU setting, NVIDIA first, or CTranslate2 already loaded
    NotTried,
    /// no amdhip64_7.dll (the Adrenalin driver) in System32
    NoDriver,
    /// no Radeon with kernels in the part
    NoGpu,
    /// the ROCm ctranslate2.dll or its kernel paths failed
    Failed,
    /// the ROCm ctranslate2.dll is loaded; CTranslate2's "cuda" device index of the first usable Radeon
    Active(i32),
}

static AMD_START: OnceLock<Amd> = OnceLock::new();

pub fn amd() -> Amd {
    AMD_START.get().copied().unwrap_or(Amd::NotTried)
}

/// The ROCm one is tried only when the device allows a GPU, its part is there and NVIDIA's cannot
/// run (both usable: NVIDIA, as VRCT's editions never had both)
pub fn try_amd(device: &str, amd_part: bool, nvidia_part: bool, nvidia_gpus: usize) -> bool {
    device != "cpu" && amd_part && !(nvidia_part && nvidia_gpus > 0)
}

/// At the start, before anything calls CTranslate2: loads the ROCm ctranslate2.dll when `try_amd`,
/// else (or when it fails) the CPU one stays, delay-loaded at the first call. Once per run.
pub fn preload_amd(device: &str, data: &Path, log: &dyn Fn(&str)) -> Amd {
    *AMD_START.get_or_init(|| {
        // nvcuda.dll is asked only with NVIDIA's part there
        let nvidia = NVIDIA.present(data);
        if !try_amd(device, AMD.present(data), nvidia, if nvidia { nvidia_gpus() } else { 0 }) {
            return Amd::NotTried;
        }
        if module_loaded("ctranslate2.dll") {
            log("AMD GPU part: ctranslate2.dll is already loaded (not delay-loaded), on the CPU");
            return Amd::NotTried;
        }
        let found = load_rocm(&AMD.dir(data));
        log(&match found {
            Amd::Active(index) => format!("AMD GPU part loaded: Radeon device {index}"),
            Amd::NoDriver => "AMD GPU part: no amdhip64_7.dll in System32 (update the AMD Adrenalin driver), on the CPU".into(),
            Amd::NoGpu => "AMD GPU part: no Radeon the part has kernels for, on the CPU".into(),
            Amd::Failed => format!("AMD GPU part: the ROCm ctranslate2.dll did not load ({}), on the CPU", std::io::Error::last_os_error()),
            Amd::NotTried => unreachable!(),
        });
        found
    })
}

fn module_loaded(name: &str) -> bool {
    let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
    !unsafe { windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(wide.as_ptr()) }.is_null()
}

/// The native libraries read getenv(): the CRT's environment and the process's (VRCT's set_runtime_env)
fn set_runtime_env(name: &str, value: &str) -> bool {
    unsafe extern "C" {
        fn _putenv_s(name: *const std::ffi::c_char, value: *const std::ffi::c_char) -> i32;
    }
    let (Ok(c_name), Ok(c_value)) = (std::ffi::CString::new(name), std::ffi::CString::new(value)) else { return false };
    std::env::set_var(name, value);
    unsafe { _putenv_s(c_name.as_ptr(), c_value.as_ptr()) == 0 }
}

/// The path as ASCII for getenv() (the 8.3 name of a folder with other characters), or None
fn ascii_path(path: &Path) -> Option<String> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    if let Some(s) = path.to_str().filter(|s| s.is_ascii()) {
        return Some(s.to_owned());
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut short = vec![0u16; 1024];
    let n = unsafe { windows_sys::Win32::Storage::FileSystem::GetShortPathNameW(wide.as_ptr(), short.as_mut_ptr(), short.len() as u32) };
    short.truncate(n as usize);
    std::ffi::OsString::from_wide(&short).into_string().ok().filter(|s| n > 0 && s.is_ascii())
}

/// The gfx architectures the kernel libraries are built for (VRCT's bundled_arches: rocBLAS's,
/// within hipBLASLt's when it has any)
fn kernel_arches(dir: &Path) -> Vec<String> {
    let scan = |sub: &str| -> Vec<String> {
        let mut arches: Vec<String> = std::fs::read_dir(dir.join(sub)).into_iter().flatten().flatten()
            .flat_map(|e| e.file_name().to_string_lossy().split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|s| s.starts_with("gfx")).map(String::from).collect::<Vec<_>>())
            .collect();
        arches.sort();
        arches.dedup();
        arches
    };
    let (mut arches, lt) = (scan("rocblas/library"), scan("hipblaslt/library"));
    if !lt.is_empty() {
        arches.retain(|a| lt.contains(a));
    }
    arches
}

/// amdhip64_7.dll from System32, the first Radeon the kernels are for, then the ROCm
/// ctranslate2.dll by its full path and the kernel paths (VRCT's preload_rocm and radeon_devices)
pub fn load_rocm(dir: &Path) -> Amd {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::LibraryLoader::{LoadLibraryExW, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR};
    // VRCT sets it before anything of ROCm loads (the code object cache off)
    set_runtime_env("AMD_COMGR_CACHE", "0");
    let Some(hip) = system32("amdhip64_7.dll") else { return Amd::NoDriver };
    // ROCm 7.2's hipDeviceProp_tR0600: 1472 bytes, gcnArchName at 1160 (VRCT's hip_abi.rs)
    #[repr(C, align(8))]
    struct Properties([u8; 1472]);
    let count: Option<unsafe extern "system" fn(*mut i32) -> i32> = symbol(hip, c"hipGetDeviceCount");
    let properties: Option<unsafe extern "system" fn(*mut Properties, i32) -> i32> = symbol(hip, c"hipGetDevicePropertiesR0600");
    let (Some(count), Some(properties)) = (count, properties) else { return Amd::NoDriver };
    let mut n = 0;
    if unsafe { count(&mut n) } != 0 {
        n = 0;
    }
    let supported = kernel_arches(dir);
    let usable = (0..n).find(|&index| {
        let mut prop = Properties([0; 1472]);
        let ok = unsafe { properties(&mut prop, index) } == 0;
        ok && std::ffi::CStr::from_bytes_until_nul(&prop.0[1160..1160 + 256]).ok()
                .and_then(|name| name.to_str().ok()).and_then(|name| name.split(':').next())
                .is_some_and(|arch| supported.iter().any(|s| s == arch))
    });
    let Some(index) = usable else { return Amd::NoGpu };
    let (Some(rocblas), Some(hipblaslt)) = (ascii_path(&dir.join("rocblas").join("library")), ascii_path(&dir.join("hipblaslt").join("library"))) else {
        return Amd::Failed;
    };
    let wide: Vec<u16> = dir.join("ctranslate2.dll").as_os_str().encode_wide().chain([0]).collect();
    let ct2 = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS) };
    if ct2.is_null() {
        return Amd::Failed;
    }
    if !set_runtime_env("ROCBLAS_TENSILE_LIBPATH", &rocblas) || !set_runtime_env("HIPBLASLT_TENSILE_LIBPATH", &hipblaslt) {
        unsafe { windows_sys::Win32::Foundation::FreeLibrary(ct2) };
        return Amd::Failed;
    }
    Amd::Active(index)
}

/// Where the CTranslate2 models go: "cuda" (CTranslate2's name for both vendors' GPU) when the
/// device allows it and the GPU of the run can work (the ROCm one loaded at the start and its part
/// still there; else NVIDIA's part with an NVIDIA GPU), else "cpu"
pub fn ct2_device(device: &str, data: &Path) -> &'static str {
    let gpu = match amd() {
        Amd::Active(_) => AMD.present(data),
        _ => NVIDIA.present(data) && nvidia_gpus() > 0,
    };
    if device != "cpu" && gpu { "cuda" } else { "cpu" }
}

/// The vendor of the GPU the CTranslate2 models use in this run
pub fn ct2_vendor() -> &'static str {
    if matches!(amd(), Amd::Active(_)) { "amd" } else { "nvidia" }
}

/// The settings page's line for a part: on_gpu, cpu_setting, absent, restart (it works after a
/// restart), other_gpu (NVIDIA's is used), no_gpu, no_driver, failed
pub fn reason(part: &Part, device: &str, present: bool, amd: Amd, nvidia_part: bool, nvidia_gpus: usize) -> &'static str {
    if !present {
        return "absent";
    }
    if device == "cpu" {
        return "cpu_setting";
    }
    let active = matches!(amd, Amd::Active(_));
    if part.id == NVIDIA.id {
        return if nvidia_gpus == 0 { "no_gpu" } else if active { "restart" } else { "on_gpu" };
    }
    match amd {
        Amd::Active(_) => "on_gpu",
        _ if nvidia_part && nvidia_gpus > 0 => "other_gpu",
        Amd::NoDriver => "no_driver",
        Amd::NoGpu => "no_gpu",
        Amd::Failed => "failed",
        Amd::NotTried => "restart",
    }
}

/// Loads NVIDIA's DLLs by their full paths, once per run (ctranslate2.dll then finds them by
/// name). Plain AddDllDirectory does not do it: ctranslate2.dll's LoadLibrary searches the default
/// folders only, and a missing cuBLAS makes its next call hang, so the GPU is not tried without it.
/// With the ROCm ctranslate2.dll (loaded at the start) there is nothing to load.
pub fn load_gpu(data: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::LibraryLoader::{LoadLibraryExW, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR};
    if matches!(amd(), Amd::Active(_)) {
        return true;
    }
    static LOADED: Mutex<bool> = Mutex::new(false);
    let mut loaded = LOADED.lock().unwrap();
    if !*loaded {
        let dir = NVIDIA.dir(data);
        *loaded = NVIDIA.dlls().all(|(name, _)| {
            let wide: Vec<u16> = dir.join(name).as_os_str().encode_wide().chain([0]).collect();
            let module = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS) };
            !module.is_null()
        });
    }
    *loaded
}

/// The GPU's compute type for a CTranslate2 model (VRCT's "auto": getBestComputeType)
pub fn gpu_compute(data: &Path) -> (i32, &'static str) {
    use vrct_backend::compute::{best_compute_type, device_list};
    match amd() {
        Amd::Active(index) => {
            let types = vrct_ct2::supported_compute_types("cuda", index).unwrap_or_default();
            (index, best_compute_type(&serde_json::json!({"vendor": "amd", "compute_types": types})))
        }
        _ => (0, device_list(false, data).iter().find(|d| d["device"] == "cuda").map_or("float32", best_compute_type)),
    }
}
