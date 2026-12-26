//! process.log and error.log (utils.setupLogger): "asctime - name - LEVEL - message" lines in the
//! working directory, truncated in place at 10 MB (TruncatingFileHandler: no numbered backups,
//! which Tauri's dev watcher would pick up).
use std::borrow::Cow;
use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

const MAX_BYTES: u64 = 10 * 1024 * 1024;

pub struct LogFile {
    /// relative to the working directory, as the Python backend's
    file_name: Cow<'static, str>,
    name: &'static str,
    level: &'static str,
    // opened on the first write (delay=True)
    file: Mutex<Option<File>>,
    /// the records not in the file yet, in their order. Never held while the disk is waited for
    pending: Mutex<Vec<String>>,
}

/// logging's asctime: "2026-10-12 17:30:24,008"
pub fn asctime() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S,%3f").to_string()
}

impl LogFile {
    pub const fn new(file_name: &'static str, name: &'static str, level: &'static str) -> Self {
        Self { file_name: Cow::Borrowed(file_name), name, level, file: Mutex::new(None), pending: Mutex::new(Vec::new()) }
    }

    /// A log at `path` (the chat log: logs/<start time>.log)
    pub fn at(path: String, name: &'static str, level: &'static str) -> Self {
        Self { file_name: Cow::Owned(path), name, level, file: Mutex::new(None), pending: Mutex::default() }
    }

    fn path(&self) -> PathBuf {
        PathBuf::from(&*self.file_name)
    }

    /// One record, in the file (with those before it) when this returns. A failure to write is dropped
    /// (the log must not stop the backend).
    pub fn write(&self, message: &str) {
        self.push(message);
        self.drain();
    }

    fn push(&self, message: &str) {
        let line = format!("{} - {} - {} - {message}\n", asctime(), self.name, self.level);
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).push(line);
    }

    /// Writes the records still pending
    pub fn drain(&self) {
        let mut file = self.file.lock().unwrap_or_else(|e| e.into_inner());
        let lines = std::mem::take(&mut *self.pending.lock().unwrap_or_else(|e| e.into_inner()));
        for line in lines {
            self.append(&mut file, &line);
        }
    }

    fn append(&self, file: &mut Option<File>, line: &str) {
        if file.is_none() {
            *file = OpenOptions::new().create(true).append(true).open(self.path()).ok();
        }
        let Some(f) = file.as_mut() else { return };
        // shouldRollover: the record would reach maxBytes
        if f.seek(SeekFrom::End(0)).map(|end| end + line.len() as u64 >= MAX_BYTES).unwrap_or(false) {
            *file = File::create(self.path()).ok();
        }
        if let Some(f) = file.as_mut() {
            let _ = f.write_all(line.as_bytes());
            let _ = f.flush();
        }
    }

    /// removeLog: emptied (the start of each run)
    pub fn clear(&self) {
        let mut file = self.file.lock().unwrap_or_else(|e| e.into_inner());
        *file = None;
        let _ = File::create(self.path());
    }
}

#[cfg(test)]
impl LogFile {
    /// A disk that does not answer: nobody writes the file until this is dropped
    pub(crate) fn stuck(&self) -> std::sync::MutexGuard<'_, Option<File>> {
        self.file.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub static PROCESS: LogFile = LogFile::new("process.log", "process", "INFO");
pub static ERROR: LogFile = LogFile::new("error.log", "error", "ERROR");

/// A record of process.log from a thread that must not wait for the disk (the UI's): another one writes it,
/// at once.
pub fn process_later(message: &str) {
    static WRITER: OnceLock<std::thread::Thread> = OnceLock::new();
    PROCESS.push(message);
    WRITER.get_or_init(|| {
        let writer = std::thread::Builder::new().name("process_log".into()).spawn(|| loop {
            PROCESS.drain();
            std::thread::park();
        });
        writer.expect("log thread").thread().clone()
    }).unpark();
}

/// errorLogging: what failed, in error.log (Rust has no traceback; the error's chain instead)
pub fn error(context: &str, error: &dyn std::fmt::Display) {
    ERROR.write(&format!("{context}: {error}"));
}

/// The panic hook writes details to error.log and crash_trace.log.
pub fn log_panics() {
    std::panic::set_hook(Box::new(|info| {
        let thread = std::thread::current().name().unwrap_or("?").to_string();
        let backtrace = std::backtrace::Backtrace::force_capture();
        let message = format!("panic in thread {thread}: {info}\n{backtrace}");
        error("panic", &message);
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open("crash_trace.log") {
            let _ = writeln!(f, "{message}");
        }
    }));
}
