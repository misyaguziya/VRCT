//! process.log and error.log (utils.setupLogger): "asctime - name - LEVEL - message" lines in the
//! working directory, truncated in place at 10 MB (TruncatingFileHandler: no numbered backups,
//! which Tauri's dev watcher would pick up).
use std::borrow::Cow;
use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, MutexGuard, Once};
use std::time::Duration;

const MAX_BYTES: u64 = 10 * 1024 * 1024;

pub struct LogFile {
    /// relative to the working directory, as the Python backend's
    file_name: Cow<'static, str>,
    name: &'static str,
    level: &'static str,
    // opened on the first write (delay=True)
    file: Mutex<Option<File>>,
}

/// logging's asctime: "2026-10-12 17:30:24,008"
pub fn asctime() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S,%3f").to_string()
}

impl LogFile {
    pub const fn new(file_name: &'static str, name: &'static str, level: &'static str) -> Self {
        Self { file_name: Cow::Borrowed(file_name), name, level, file: Mutex::new(None) }
    }

    /// A log at `path` (the chat log: logs/<start time>.log)
    pub fn at(path: String, name: &'static str, level: &'static str) -> Self {
        Self { file_name: Cow::Owned(path), name, level, file: Mutex::new(None) }
    }

    fn path(&self) -> PathBuf {
        PathBuf::from(&*self.file_name)
    }

    fn line(&self, message: &str) -> String {
        format!("{} - {} - {} - {message}\n", asctime(), self.name, self.level)
    }

    /// One record. A failure to write is dropped (the log must not stop the backend).
    pub fn write(&self, message: &str) {
        self.append(&self.line(message));
    }

    fn append(&self, line: &str) {
        let mut file = self.file.lock().unwrap_or_else(|e| e.into_inner());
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

/// How long a record is waited for. A disk that takes longer does not stop VRCT: its records go on waiting,
/// and nobody waits for them again until it has written one.
const WAIT: Duration = Duration::from_secs(1);

/// A log written by a thread of its own, the records in the order they came
pub struct QueuedLog {
    log: LogFile,
    queue: Mutex<Queue>,
    added: Condvar,
    written: Condvar,
    writer: Once,
}

struct Queue {
    /// not in the file yet; MAX_BYTES at most (the file holds no more), later ones are lost
    lines: VecDeque<String>,
    bytes: usize,
    /// the number of the last record taken in, and of the last one written
    last: u64,
    done: u64,
    lost: u64,
    late: bool,
}

impl Queue {
    fn add(&mut self, line: String) {
        self.bytes += line.len();
        self.last += 1;
        self.lines.push_back(line);
    }
}

impl QueuedLog {
    const fn new(log: LogFile) -> Self {
        let queue = Queue { lines: VecDeque::new(), bytes: 0, last: 0, done: 0, lost: 0, late: false };
        Self { log, queue: Mutex::new(queue), added: Condvar::new(), written: Condvar::new(), writer: Once::new() }
    }

    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// One record, from a thread that must not wait for the disk (the UI's). Returns its number for `wait`
    pub fn write_later(&'static self, message: &str) -> u64 {
        self.writer.call_once(|| {
            std::thread::Builder::new().name("log".into()).spawn(move || self.write_all()).expect("log thread");
        });
        let mut queue = self.queue();
        let line = self.log.line(message);
        if queue.bytes + line.len() > MAX_BYTES as usize {
            queue.lost += 1;
            return 0;
        }
        queue.add(line);
        self.added.notify_one();
        queue.last
    }

    /// One record, in the file (with those before it) when this returns, unless the disk takes too long
    pub fn write(&'static self, message: &str) {
        self.wait(self.write_later(message));
    }

    /// Until the record with this number is in the file, or WAIT
    pub fn wait(&self, record: u64) {
        let queue = self.queue();
        let (mut queue, waited) = self.written.wait_timeout_while(queue, WAIT, |q| q.done < record && !q.late).unwrap_or_else(|e| e.into_inner());
        if waited.timed_out() {
            queue.late = true;
            self.written.notify_all();
        }
    }

    /// Before the process ends: the records still waiting, as far as the disk takes them in this time
    pub fn flush(&self, limit: Duration) {
        drop(self.written.wait_timeout_while(self.queue(), limit, |q| q.done < q.last));
    }

    fn write_all(&self) {
        loop {
            let mut queue = self.added.wait_while(self.queue(), |q| q.lines.is_empty()).unwrap_or_else(|e| e.into_inner());
            let line = queue.lines.pop_front().expect("one");
            drop(queue);
            self.log.append(&line);
            let mut queue = self.queue();
            queue.bytes -= line.len();
            queue.done += 1;
            queue.late = false;
            // after the records that were waiting; `flush` waits for it too
            let lost = std::mem::take(&mut queue.lost);
            if lost > 0 {
                queue.add(self.log.line(&format!("{lost} records were lost: the disk was too slow")));
            }
            self.written.notify_all();
        }
    }

    pub fn clear(&self) {
        self.log.clear();
    }

    /// A disk that does not answer: nobody writes the file until this is dropped
    #[cfg(test)]
    pub(crate) fn stuck(&self) -> MutexGuard<'_, Option<File>> {
        self.log.file.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub static PROCESS: QueuedLog = QueuedLog::new(LogFile::new("process.log", "process", "INFO"));
pub static ERROR: LogFile = LogFile::new("error.log", "error", "ERROR");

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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// Nobody waits longer than WAIT, the records waiting are limited, and what fits is written in its order
    #[test]
    fn a_disk_that_stops_costs_neither_time_nor_memory() {
        let path = std::env::temp_dir().join(format!("vrct-stuck-{}.log", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let log: &'static QueuedLog = Box::leak(Box::new(QueuedLog::new(LogFile::at(path.to_string_lossy().into_owned(), "test", "INFO"))));
        log.write("before");
        let read = || std::fs::read_to_string(&path).unwrap();
        assert!(read().ends_with(" - test - INFO - before\n"));

        let stuck = log.stuck();
        let started = Instant::now();
        let big = "x".repeat(1 << 20);
        for n in 0..30 {
            log.write(&format!("{n} {big}"));
        }
        log.flush(Duration::from_millis(100));
        assert!(started.elapsed() < WAIT + Duration::from_secs(5), "{:?}", started.elapsed());
        assert!(log.queue().bytes <= MAX_BYTES as usize && log.queue().lost > 0);
        drop(stuck);

        // at the end of VRCT nothing comes after them
        log.flush(Duration::from_secs(30));
        assert!(read().ends_with(" - 21 records were lost: the disk was too slow\n"), "the number of lost records is missing");
        log.write("after");
        let text = read();
        let records: Vec<&str> = text.lines().map(|l| l.split(" - ").nth(3).unwrap().split(' ').next().unwrap()).collect();
        // (the file is emptied at MAX_BYTES, so the first ones may be gone)
        assert_eq!(records[records.len() - 3..], ["8", "21", "after"]);
        std::fs::remove_file(&path).unwrap();
    }
}
