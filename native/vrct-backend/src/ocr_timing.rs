//! PF-VRCT-66: a CSV row per OCR tick (times, counts, CPU, the texts), to count the bubbles missed or
//! read late in real VRChat. Off unless VRCT_OCR_TIMING=1; then logs/ocr_timing_<start>.csv.
//! Nothing here runs or is written while it is off.
use std::fs::File;
use std::io::Write;
use std::time::Instant;

/// One OCR run of a tick: its time, the merged text ("" when nothing read) and whether it went out
pub struct Bubble {
    pub ms: f64,
    pub text: String,
    pub emitted: bool,
}

/// What one tick did
#[derive(Default)]
pub struct Tick {
    pub frame: bool,
    pub capture_ms: f64,
    pub yolox_ms: f64,
    pub detected: usize,
    /// over MAX_CANDIDATES_PER_TICK, never read
    pub skipped_cap: usize,
    /// not started: the tick's OCR budget ran out
    pub skipped_deadline: usize,
    pub bubbles: Vec<Bubble>,
    pub total_ms: f64,
}

pub struct OcrTiming {
    file: File,
    threads: usize,
    cpus: f64,
    /// process CPU (user + kernel, 100 ns) and wall time at the last row
    last: (u64, Instant),
}

const HEADER: &str = "time,ocr_threads,frame,capture_ms,yolox_ms,detected,read,skipped_deadline,skipped_cap,\
ocr_ms,ocr_total_ms,total_ms,wait_ms,cpu_percent,emitted_count,texts,emitted\n";

/// GetProcessTimes: this process's user + kernel time, in 100 ns
fn process_cpu() -> u64 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut c, mut e, mut k, mut u) = (zero, zero, zero, zero);
    if unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) } == 0 {
        return 0;
    }
    let t = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
    t(k) + t(u)
}

/// A CSV field: quoted, quotes doubled
fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

impl OcrTiming {
    /// Some only when VRCT_OCR_TIMING=1; the file is made here
    pub fn from_env(log: &dyn Fn(String)) -> Option<Self> {
        if std::env::var("VRCT_OCR_TIMING").ok()?.trim() != "1" {
            return None;
        }
        let path = std::path::Path::new("logs")
            .join(format!("ocr_timing_{}.csv", chrono::Local::now().format("%Y%m%d_%H%M%S")));
        let mut file = match File::create(&path) {
            Ok(f) => f,
            Err(e) => {
                log(format!("OCR timing: cannot create {}: {e}", path.display()));
                return None;
            }
        };
        file.write_all(HEADER.as_bytes()).ok()?;
        log(format!("OCR timing: writing {}", std::path::absolute(&path).unwrap_or(path).display()));
        let cpus = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
        Some(Self { file, threads: vrct_ocr::ocr_threads(), cpus, last: (process_cpu(), Instant::now()) })
    }

    /// The row of a tick, after its wait was decided. CPU: the process's share of all CPUs since the last row.
    pub fn write(&mut self, tick: &Tick, wait_ms: f64) {
        let (cpu, now) = (process_cpu(), Instant::now());
        let wall = now.duration_since(self.last.1).as_secs_f64();
        let cpu_percent = if wall > 0.0 { cpu.saturating_sub(self.last.0) as f64 / 1e7 / (wall * self.cpus) * 100.0 } else { 0.0 };
        self.last = (cpu, now);
        let ms: Vec<f64> = tick.bubbles.iter().map(|b| (b.ms * 10.0).round() / 10.0).collect();
        let texts: Vec<&str> = tick.bubbles.iter().map(|b| b.text.as_str()).collect();
        let emitted: Vec<bool> = tick.bubbles.iter().map(|b| b.emitted).collect();
        let row = format!(
            "{},{},{},{:.1},{:.1},{},{},{},{},{},{:.1},{:.1},{:.1},{:.1},{},{},{}\n",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"), self.threads, u8::from(tick.frame), tick.capture_ms,
            tick.yolox_ms, tick.detected, tick.bubbles.len(), tick.skipped_deadline, tick.skipped_cap,
            quoted(&serde_json::to_string(&ms).unwrap_or_default()), tick.bubbles.iter().map(|b| b.ms).sum::<f64>(),
            tick.total_ms, wait_ms, cpu_percent, emitted.iter().filter(|e| **e).count(),
            quoted(&serde_json::to_string(&texts).unwrap_or_default()),
            quoted(&serde_json::to_string(&emitted).unwrap_or_default()),
        );
        // a failure to write is dropped (measuring must not stop the OCR)
        let _ = self.file.write_all(row.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_row_keeps_texts_with_quotes_commas_and_line_breaks_in_one_field() {
        let path = std::env::temp_dir().join(format!("vrct_ocr_timing_{}.csv", std::process::id()));
        let mut timing = super::OcrTiming { file: std::fs::File::create(&path).unwrap(), threads: 2, cpus: 8.0,
                                            last: (super::process_cpu(), std::time::Instant::now()) };
        let bubble = |text: &str, emitted| super::Bubble { ms: 12.34, text: text.into(), emitted };
        let tick = super::Tick { frame: true, detected: 3, skipped_deadline: 1, total_ms: 50.0,
                                 bubbles: vec![bubble("say \"hi\", ok\nnext", true), bubble("", false)], ..Default::default() };
        timing.write(&tick, 700.0);
        let row = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert!(row.contains(r#","[12.3,12.3]",24.7,50.0,700.0,"#), "{row}");
        assert!(row.ends_with(r#",1,"[""say \""hi\"", ok\nnext"",""""]","[true,false]"
"#), "{row}");
    }

    #[test]
    fn off_without_the_variable() {
        // the test process does not set VRCT_OCR_TIMING
        if std::env::var_os("VRCT_OCR_TIMING").is_none() {
            assert!(super::OcrTiming::from_env(&|_| {}).is_none());
        }
    }
}
