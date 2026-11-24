//! Aptabase telemetry: daily startup and error events, plus the previous clean session's summary.
//! The daily dedup fields in telemetry_state.json are shared with v3.6.x.
//!
//! Kept as the Python version sends it: osVersion is "10" (Python 3.11's platform.release() on
//! Windows 10 and 11). Changed from it: the event timestamp is UTC (the SDK sent local time with a
//! "Z"), and enabling telemetry while running starts sending (the SDK started only on the first init).
use crate::net::{Body, Http};
use reqwest::Method;
use serde_json::{json, Map, Value};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAX_BATCH: usize = 25;
const FLUSH_INTERVAL: Duration = Duration::from_secs(10);
const SEND_TIMEOUT: Duration = Duration::from_secs(30);
const SESSION_TIMEOUT: Duration = Duration::from_secs(3600);
/// Python waited 5 s for the client to stop and 5 s for its loop to end
const STOP_WAIT: Duration = Duration::from_secs(10);

pub(crate) struct PendingStop(Option<mpsc::Receiver<()>>);

impl PendingStop {
    pub(crate) fn wait(self) {
        if let Some(done) = self.0 {
            let _ = done.recv_timeout(STOP_WAIT);
        }
    }
}

const KINDS: [&str; 4] = ["mic", "speaker", "ocr", "chat"];
// ponytail: keep the latest 500 timings per series so a long session uses bounded memory.
const MAX_SAMPLES: usize = 500;

#[derive(Default)]
struct Usage {
    count: u64,
    translated: u64,
    translate_ms: VecDeque<u64>,
    asr_ms: VecDeque<u64>,
}

fn sample(series: &mut VecDeque<u64>, ms: u64) {
    if series.len() == MAX_SAMPLES {
        series.pop_front();
    }
    series.push_back(ms);
}

fn median(series: &mut VecDeque<u64>) -> Option<f64> {
    let values = series.make_contiguous();
    let n = values.len();
    if n == 0 { return None }
    values.sort_unstable();
    Some((values[(n - 1) / 2] as f64 + values[n / 2] as f64) / 2.0)
}

struct Session {
    started: Instant,
    kinds: [Usage; KINDS.len()],
}

impl Session {
    fn summary(mut self, startup: Option<Duration>) -> Value {
        let elapsed = self.started.elapsed();
        let mut props = json!({"session_minutes": elapsed.as_secs() / 60});
        // none when the initialization did not finish
        if let Some(startup) = startup {
            props["startup_ms"] = json!(startup.as_millis() as u64);
        }
        for (kind, usage) in KINDS.iter().zip(&mut self.kinds) {
            props[format!("{kind}_count")] = json!(usage.count);
            props[format!("{kind}_translated")] = json!(usage.translated);
            if let Some(ms) = median(&mut usage.translate_ms) {
                props[format!("{kind}_translate_ms_p50")] = json!(ms);
            }
            if let Some(ms) = median(&mut usage.asr_ms) {
                props[format!("{kind}_asr_ms_p50")] = json!(ms);
            }
        }
        props
    }
}

// State files can be edited. Only these numeric fields can cross the wire on the next run.
fn valid_summary(value: &Value) -> bool {
    value.as_object().is_some_and(|props| !props.is_empty() && props.iter().all(|(key, value)| {
        if matches!(key.as_str(), "startup_ms" | "session_minutes") { return value.is_u64() }
        let Some((kind, field)) = key.split_once('_') else { return false };
        match field {
            "count" | "translated" => KINDS.contains(&kind) && value.is_u64(),
            "translate_ms_p50" => KINDS.contains(&kind) && value.as_f64().is_some_and(|n| n >= 0.0),
            "asr_ms_p50" => matches!(kind, "mic" | "speaker") && value.as_f64().is_some_and(|n| n >= 0.0),
            _ => false,
        }
    }))
}

/// date.today().isoformat()
pub fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// The event's time: UTC, ISO 8601 with microseconds and "Z"
fn utc_iso_now() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.6fZ").to_string()
}

/// The daily dedup state (models/telemetry/state.py)
struct State {
    path: Option<PathBuf>,
    data: Map<String, Value>,
}

impl State {
    fn load(path: Option<PathBuf>) -> Self {
        let mut data = Map::new();
        let loaded = path.as_ref().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        let loaded = loaded.as_ref().and_then(Value::as_object);
        data.insert("last_app_started_date".into(), loaded.and_then(|o| o.get("last_app_started_date")).cloned().unwrap_or(Value::Null));
        // `loaded.get("errors_sent") or {}`
        let errors = loaded.and_then(|o| o.get("errors_sent")).and_then(Value::as_object).cloned().unwrap_or_default();
        data.insert("errors_sent".into(), Value::Object(errors));
        if let Some(running) = loaded.and_then(|o| o.get("running")).and_then(Value::as_bool) {
            data.insert("running".into(), json!(running));
        }
        if let Some(summary) = loaded.and_then(|o| o.get("pending_summary")) {
            data.insert("pending_summary".into(), summary.clone());
        }
        Self { path, data }
    }

    fn save(&self) {
        let Some(path) = &self.path else { return };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        // json.dump(indent=2, ensure_ascii=False)
        // Replace the previous complete state only after writing the new one.
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, serde_json::to_vec_pretty(&self.data).unwrap()).is_ok() {
            let _ = std::fs::rename(tmp, path);
        }
    }

    fn errors_today(&self, today: &str) -> Vec<Value> {
        self.data["errors_sent"].get(today).and_then(Value::as_array).cloned().unwrap_or_default()
    }

    fn should_send_app_started_today(&self) -> bool {
        self.data["last_app_started_date"] != today()
    }

    fn mark_app_started_sent_today(&mut self) {
        let today = today();
        let errors = self.errors_today(&today);
        let pruned = if self.data["errors_sent"].get(&today).is_some() { json!({ &today: errors }) } else { json!({}) };
        self.data.insert("last_app_started_date".into(), json!(today));
        self.data.insert("errors_sent".into(), pruned);
    }

    fn should_send_error_today(&self, code: &str) -> bool {
        !self.errors_today(&today()).contains(&json!(code))
    }

    fn mark_error_sent_today(&mut self, code: &str) {
        let today = today();
        let mut errors = self.errors_today(&today);
        if !errors.contains(&json!(code)) {
            errors.push(json!(code));
        }
        self.data.insert("errors_sent".into(), json!({ &today: errors }));
    }
}

struct Queue {
    events: Vec<Value>,
    stop: Option<bool>, // Some(flush)
    panic_dirty: bool,
}

/// The Aptabase client: a thread that sends the queue
struct Client {
    shared: Arc<(Mutex<Queue>, Condvar)>,
    done: mpsc::Receiver<()>,
    app_version: String,
    session: Option<(String, Instant)>,
}

impl Client {
    /// None when the key is missing or not an EU / US key (the SDK refused it and nothing was sent)
    fn start(http: &Http, app_key: Option<&str>, app_version: &str, inner: Weak<Mutex<Inner>>) -> Option<Self> {
        let key = app_key?.to_string();
        let parts: Vec<&str> = key.split('-').collect();
        let host = match (parts.len(), parts.first(), parts.get(1)) {
            (3, Some(&"A"), Some(&"EU")) => "https://eu.aptabase.com",
            (3, Some(&"A"), Some(&"US")) => "https://us.aptabase.com",
            _ => return None,
        };
        let url = format!("{host}/api/v0/events");
        let shared = Arc::new((Mutex::new(Queue { events: vec![], stop: None, panic_dirty: false }), Condvar::new()));
        let (done_tx, done) = mpsc::channel();
        let (http, s) = (http.clone(), shared.clone());
        std::thread::Builder::new().name("telemetry".into()).spawn(move || {
            let (lock, wake) = &*s;
            let mut queue = lock.lock().unwrap();
            let mut next = Instant::now() + FLUSH_INTERVAL;
            loop {
                if let Some(flush) = queue.stop {
                    if flush {
                        drop(send_batch(lock, queue, &http, &url, &key));
                    }
                    break;
                }
                if std::mem::take(&mut queue.panic_dirty) {
                    // The hook only queued the event. Persist its dedup marker off the panicking thread.
                    drop(queue);
                    if let Some(inner) = inner.upgrade() {
                        let i = inner.lock().unwrap();
                        if i.client.as_ref().is_some_and(|c| Arc::ptr_eq(&c.shared, &s)) {
                            i.state.save();
                        }
                    }
                    queue = lock.lock().unwrap();
                    next = Instant::now();
                    continue;
                }
                let now = Instant::now();
                if now >= next || queue.events.len() >= MAX_BATCH {
                    queue = send_batch(lock, queue, &http, &url, &key);
                    if now >= next {
                        next = now + FLUSH_INTERVAL;
                    }
                    continue;
                }
                queue = wake.wait_timeout(queue, next - now).unwrap().0;
            }
            let _ = done_tx.send(());
        }).ok()?;
        Some(Self { shared, done, app_version: app_version.into(), session: None })
    }

    fn event(&mut self, name: &str, props: Value) -> Value {
        let now = Instant::now();
        let session = match self.session.take() {
            Some((id, last)) if now - last <= SESSION_TIMEOUT => id,
            _ => {
                let t = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
                (t.as_secs() * 100_000_000 + (t.subsec_nanos() % 100_000_000) as u64).to_string()
            }
        };
        self.session = Some((session.clone(), now));
        json!({
            "timestamp": utc_iso_now(),
            "sessionId": session,
            "eventName": name,
            "systemProps": {"locale": "en-US", "osName": "Windows", "osVersion": "10", "deviceModel": "AMD64",
                            "isDebug": false, "appVersion": self.app_version, "sdkVersion": "aptabase-python@0.1.0"},
            "props": props,
        })
    }

    fn track(&mut self, name: &str, props: Value) {
        let event = self.event(name, props);
        let (lock, wake) = &*self.shared;
        lock.lock().unwrap().events.push(event);
        wake.notify_one();
    }

    /// Stops the thread, sending one more batch first when `flush`
    fn request_stop(self, flush: bool) -> mpsc::Receiver<()> {
        let (lock, wake) = &*self.shared;
        lock.lock().unwrap().stop = Some(flush);
        wake.notify_one();
        self.done
    }
}

/// Sends up to 25 queued events without holding the lock; on failure they go back to the front
fn send_batch<'a>(lock: &'a Mutex<Queue>, mut queue: MutexGuard<'a, Queue>, http: &Http, url: &str, key: &str)
                  -> MutexGuard<'a, Queue> {
    let n = queue.events.len().min(MAX_BATCH);
    let batch: Vec<Value> = queue.events.drain(..n).collect();
    if batch.is_empty() {
        return queue;
    }
    drop(queue);
    let ok = http.send(Method::POST, url, &[("App-Key", key.to_string())], Some(Body::Json(json!(batch))), Some(SEND_TIMEOUT))
        .is_ok_and(|r| r.status().is_success());
    let mut queue = lock.lock().unwrap();
    if !ok {
        queue.events.splice(0..0, batch);
    }
    queue
}

struct Inner {
    state: State,
    client: Option<Client>,
    session: Option<Session>,
    // Process initialization is timed once, including when the user enables telemetry later.
    startup: Option<Duration>,
}

/// models/telemetry.Telemetry
pub struct Telemetry {
    http: Http,
    app_key: Option<String>,
    inner: Arc<Mutex<Inner>>,
}

impl Telemetry {
    /// `app_key`: the build's Aptabase key (none in forks and local builds: nothing is sent)
    pub fn new(http: Http, app_key: Option<String>) -> Self {
        let inner = Inner { state: State::load(None), client: None, session: None, startup: None };
        Self { http, app_key, inner: Arc::new(Mutex::new(inner)) }
    }

    /// Starts sending when enabled (if not sending yet), with "app_started" unless it was sent
    /// today; when disabled, stops sending and drops what is queued.
    pub fn init(&self, enabled: bool, app_version: &str, storage_path: Option<&Path>, started_props: Value) {
        let mut i = self.inner.lock().unwrap();
        if i.session.is_none() {
            if let Some(path) = storage_path {
                i.state = State::load(Some(path.to_path_buf()));
            }
        }
        if !enabled {
            i.session = None;
            let done = i.client.take().map(|c| c.request_stop(false));
            let pending = i.state.data.remove("pending_summary");
            if i.state.data.get("running") == Some(&Value::Bool(true)) || pending.is_some() {
                i.state.data.remove("running");
                i.state.save();
            }
            drop(i);
            PendingStop(done).wait();
            return;
        }
        if i.session.is_some() { return }

        i.session = Some(Session { started: Instant::now(), kinds: Default::default() });
        i.client = Client::start(&self.http, self.app_key.as_deref(), app_version, Arc::downgrade(&self.inner));
        if i.state.should_send_app_started_today() {
            if let Some(c) = &mut i.client {
                c.track("app_started", started_props);
            }
            i.state.mark_app_started_sent_today();
        }
        if let Some(summary) = i.state.data.remove("pending_summary").filter(valid_summary) {
            if let Some(c) = &mut i.client {
                c.track("session_summary", summary);
            }
        }
        let previous = i.state.data.insert("running".into(), json!(true));
        if previous == Some(Value::Bool(true)) {
            i.track_error("UNCLEAN_EXIT");
        }
        i.state.save();
    }

    pub fn record_startup(&self, elapsed: Duration) {
        self.inner.lock().unwrap().startup = Some(elapsed);
    }

    pub fn record_message(&self, kind: &str, asr_ms: Option<i64>, translate_ms: Option<u128>) {
        let mut i = self.inner.lock().unwrap();
        let Some(session) = &mut i.session else { return };
        let Some(index) = KINDS.iter().position(|k| *k == kind) else { return };
        let usage = &mut session.kinds[index];
        usage.count += 1;
        if let Some(ms) = translate_ms {
            usage.translated += 1;
            sample(&mut usage.translate_ms, u64::try_from(ms).unwrap_or(u64::MAX));
        }
        if matches!(kind, "mic" | "speaker") {
            if let Some(ms) = asr_ms.and_then(|ms| u64::try_from(ms).ok()) {
                sample(&mut usage.asr_ms, ms);
            }
        }
    }

    /// Sends what is queued (when enabled) and stops
    pub fn shutdown(&self) {
        self.begin_shutdown().wait();
    }

    pub(crate) fn begin_shutdown(&self) -> PendingStop {
        let mut i = self.inner.lock().unwrap();
        let Some(session) = i.session.take() else { return PendingStop(None) };
        let summary = session.summary(i.startup);
        i.state.data.insert("pending_summary".into(), summary);
        i.state.data.insert("running".into(), json!(false));
        i.state.save();
        PendingStop(i.client.take().map(|c| c.request_stop(true)))
    }

    /// "error" with `error_code`, once a day per code (marked before it is sent, also when nothing sends)
    pub fn track_error(&self, error_code: &str) {
        let mut i = self.inner.lock().unwrap();
        if i.track_error(error_code) {
            i.state.save();
        }
    }

    /// Best effort: the panicking thread may already own either lock. Never do file or network I/O here.
    pub fn track_panic(&self, location: Option<(&str, u32)>) {
        let Ok(mut i) = self.inner.try_lock() else { return };
        if !i.state.should_send_error_today("PANIC") { return }
        let Some(c) = &mut i.client else { return };
        let shared = Arc::clone(&c.shared);
        let Ok(mut queue) = shared.0.try_lock() else { return };
        let mut props = json!({"error_code": "PANIC"});
        if let Some((file, line)) = location {
            if let Some(name) = file.rsplit(['/', '\\']).next().filter(|s| !s.is_empty()) {
                props["location"] = json!(format!("{name}:{line}"));
            }
        }
        queue.events.push(c.event("error", props));
        i.state.mark_error_sent_today("PANIC");
        queue.panic_dirty = true;
        shared.1.notify_one();
    }

    pub fn is_enabled(&self) -> bool {
        self.inner.lock().unwrap().session.is_some()
    }
}

impl Inner {
    fn track_error(&mut self, code: &str) -> bool {
        if self.session.is_none() || code.is_empty() || !self.state.should_send_error_today(code) {
            return false;
        }
        self.state.mark_error_sent_today(code);
        if let Some(c) = &mut self.client {
            c.track("error", json!({"error_code": code}));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panic_hook_returns_while_either_lock_is_held() {
        let t = Arc::new(Telemetry::new(Http::redirected("http://127.0.0.1:1").unwrap(), Some("A-EU-test".into())));
        t.init(true, "test", None, json!({}));
        let inner = t.inner.lock().unwrap();
        let shared = Arc::clone(&inner.client.as_ref().unwrap().shared);
        let queue = shared.0.lock().unwrap();
        // Release the locks on timeout as well, so a regression fails instead of hanging the suite.
        let try_hook = || {
            let (tx, rx) = mpsc::channel();
            let t = t.clone();
            std::thread::spawn(move || {
                t.track_panic(Some(("private/file.rs", 42)));
                let _ = tx.send(());
            });
            rx.recv_timeout(Duration::from_secs(2)).expect("panic hook blocked");
        };
        try_hook();
        drop(inner);
        try_hook();
        drop(queue);
        t.init(false, "test", None, Value::Null);
    }
}
