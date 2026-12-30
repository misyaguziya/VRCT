//! OCR of VRChat chat bubbles, as models/ocr does it: the YOLOX bubble detector
//! (ocr_bubble_detector.py) and RapidOCR 3.9.2 with VRCT's settings (ocr_engine_rapidocr.py,
//! ocr_languages.py). OpenCV / numpy / RapidOCR are ported so the results match bit for bit; the
//! Apache-2.0 notices are in cv.rs and rapidocr.rs (LICENSE-APACHE-2.0). Also the other ONNX model of
//! the backend, Silero VAD (silero.rs), on the same onnxruntime.
pub mod cv;
pub mod detector;
pub mod engine;
pub mod npy;
pub mod rapidocr;
pub mod silero;

use ort::session::Session;
use std::path::Path;
use std::sync::OnceLock;

pub type R<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// Loads onnxruntime.dll from the executable's folder or its `_internal` (the installed layout),
/// once per process; every session shares it.
pub fn init_ort() -> R<()> {
    static INIT: OnceLock<Result<(), String>> = OnceLock::new();
    INIT.get_or_init(|| {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let dir = exe.parent().ok_or("no exe dir")?;
        let dll = [dir.join("onnxruntime.dll"), dir.join("_internal").join("onnxruntime.dll")]
            .into_iter().find(|p| p.is_file()).unwrap_or_else(|| dir.join("onnxruntime.dll"));
        let builder = ort::init_from(&dll).map_err(|e| format!("{}: {e}", dll.display()))?;
        builder.with_name("vrct").commit();
        Ok(())
    })
    .clone()
    .map_err(Into::into)
}

/// ocr_languages.ocr_onnx_threads: half the cores, at most 4, so VRChat / SteamVR keep the rest.
pub fn onnx_threads() -> usize {
    (std::thread::available_parallelism().map_or(2, |n| n.get()) / 2).clamp(1, 4)
}

/// The threads of each RapidOCR session (det / cls / rec): at most 2 (PF-VRCT-66: the same text as 4 with a
/// third less CPU). VRCT_OCR_THREADS (1-8) overrides it, to measure against another count.
pub fn ocr_threads() -> usize {
    threads_from(std::env::var("VRCT_OCR_THREADS").ok().as_deref())
}

fn threads_from(env: Option<&str>) -> usize {
    match env.and_then(|v| v.trim().parse::<usize>().ok()) {
        Some(n @ 1..=8) => n,
        _ => onnx_threads().min(2),
    }
}

/// onnxruntime's threads of the OCR's sessions, below normal priority from their start (so VR UI and
/// VRChat come first). No other thread of the process is touched.
struct LoweredThreads;

impl ort::environment::ThreadManager for LoweredThreads {
    type Thread = std::thread::JoinHandle<()>;

    fn create(&self, work: impl FnOnce() + Send + 'static) -> ort::Result<Self::Thread> {
        std::thread::Builder::new().name("ocr_onnx".into()).spawn(move || {
            lower_current_thread();
            work();
        }).map_err(ort::Error::wrap)
    }

    fn join(thread: Self::Thread) -> ort::Result<()> {
        let _ = thread.join();
        Ok(())
    }
}

fn lower_current_thread() {
    // (declared here: a dependency more would change VRCT-Server's lockfile)
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> *mut std::ffi::c_void;
        fn SetThreadPriority(thread: *mut std::ffi::c_void, priority: i32) -> i32;
    }
    const THREAD_PRIORITY_BELOW_NORMAL: i32 = -1;
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
}

/// A CPU session as the OCR opens them (intra = `threads`, inter = 1), its threads below normal priority.
pub fn cpu_session(path: &Path, threads: usize) -> R<Session> {
    init_ort()?;
    fn open(path: &Path, threads: usize) -> ort::Result<Session> {
        Session::builder()?.with_intra_threads(threads)?.with_inter_threads(1)?.with_thread_manager(LoweredThreads)?.commit_from_file(path)
    }
    Ok(open(path, threads)?)
}

#[cfg(test)]
mod tests {
    #[test]
    fn ocr_uses_at_most_two_threads_unless_overridden() {
        assert_eq!(super::threads_from(None), super::onnx_threads().min(2));
        assert!(super::threads_from(None) <= 2);
        assert_eq!(super::threads_from(Some("4")), 4);
        assert_eq!(super::threads_from(Some("0")), super::threads_from(None));
        assert_eq!(super::threads_from(Some("x")), super::threads_from(None));
    }
}
