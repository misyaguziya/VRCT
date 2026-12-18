//! PostHog telemetry: a startup event per launch (flagged when it is the first of the day, week,
//! month or ever), daily error events, and the previous clean session's summary.
//! The daily dedup fields in telemetry_state.json are shared with v3.6.x (which sent to Aptabase).
//!
//! Anonymous by construction: the distinct id is the session id (a random UUID, renewed after an
//! hour idle) and no person profile is processed. GeoIP is left on for the country: the project's
//! "GeoIP (country only)" transformation, which replaces the standard GeoIP, adds nothing finer, and
//! "Discard client IP data" drops the IP. The client cannot enforce either setting.
//!
//! ponytail: reqwest 0.13 (the SDK's) is built without its system-proxy feature; the Windows
//! system proxy still works because hyper-util is shared with our reqwest 0.12, which enables it.
//! If the two stop sharing hyper-util, enable reqwest 0.13's "system-proxy" here (issue #124).
use posthog::{ClientOptionsBuilder, Error, Event, EventStatus};
use serde_json::{json, Map, Value};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

/// PostHog US cloud. ponytail: fixed; make it a build-time value if the project ever moves region.
const HOST: &str = "https://us.i.posthog.com";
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
    keyboard: u64,
}

impl Session {
    fn summary(mut self, startup: Option<Duration>) -> Value {
        let elapsed = self.started.elapsed();
        let mut props = json!({"session_minutes": elapsed.as_secs() / 60, "keyboard_count": self.keyboard});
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
        if matches!(key.as_str(), "startup_ms" | "session_minutes" | "keyboard_count") { return value.is_u64() }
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
        for key in ["last_app_started_week", "last_app_started_month"] {
            if let Some(value) = loaded.and_then(|o| o.get(key)).filter(|v| v.is_string()) {
                data.insert(key.into(), value.clone());
            }
        }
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

    /// Today, this ISO week and this month, as they are stored
    fn periods() -> [(&'static str, &'static str, String); 3] {
        let now = chrono::Local::now();
        [("first_today", "last_app_started_date", today()),
         ("first_this_week", "last_app_started_week", now.format("%G-W%V").to_string()),
         ("first_this_month", "last_app_started_month", now.format("%Y-%m").to_string())]
    }

    /// Which periods this launch is the first of: users per day / week / month and new users are
    /// counted from these, with no id that links launches.
    fn launch_flags(&self) -> Map<String, Value> {
        let mut flags = Map::new();
        flags.insert("first_run".into(), json!(self.data["last_app_started_date"].is_null()));
        for (flag, key, value) in Self::periods() {
            flags.insert(flag.into(), json!(self.data.get(key) != Some(&json!(value))));
        }
        flags
    }

    fn mark_app_started(&mut self) {
        let today = today();
        let errors = self.errors_today(&today);
        let pruned = if self.data["errors_sent"].get(&today).is_some() { json!({ &today: errors }) } else { json!({}) };
        for (_, key, value) in Self::periods() {
            self.data.insert(key.into(), json!(value));
        }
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

/// A queued event, turned into a PostHog event when its batch is sent. The uuid is fixed here so a
/// resent event is deduplicated by PostHog.
struct Pending {
    uuid: uuid::Uuid,
    name: String,
    session: String,
    at: chrono::DateTime<chrono::Utc>,
    props: Value,
}

struct Queue {
    events: Vec<Pending>,
    stop: Option<bool>, // Some(flush)
    panic_dirty: bool,
}

/// The sending thread: our queue (so the panic hook never blocks), sent in batches with posthog
struct Client {
    shared: Arc<(Mutex<Queue>, Condvar)>,
    done: mpsc::Receiver<()>,
    app_version: String,
    session: Option<(String, Instant)>,
}

impl Client {
    /// None without a PostHog project key (forks and local builds: nothing is sent)
    fn start(app_key: Option<&str>, host: &str, app_version: &str, inner: Weak<Mutex<Inner>>) -> Option<Self> {
        let key = app_key.filter(|k| k.starts_with("phc_"))?;
        let options = ClientOptionsBuilder::default()
            .api_key(key.to_string())
            .host(host)
            .is_server(false)
            // Retryable failures go back to the front of our queue and are retried on the next flush.
            .max_capture_attempts(1u32)
            .request_timeout_seconds(SEND_TIMEOUT.as_secs())
            .build()
            .ok()?;
        let shared = Arc::new((Mutex::new(Queue { events: vec![], stop: None, panic_dirty: false }), Condvar::new()));
        let (done_tx, done) = mpsc::channel();
        let s = shared.clone();
        std::thread::Builder::new().name("telemetry".into()).spawn(move || {
            // ponytail: the SDK also spawns its own (idle) queue thread; we only use its immediate batch send.
            let posthog = posthog::client(options);
            let (lock, wake) = &*s;
            let mut queue = lock.lock().unwrap();
            let mut next = Instant::now() + FLUSH_INTERVAL;
            loop {
                if let Some(flush) = queue.stop {
                    if flush {
                        drop(send_batch(lock, queue, &posthog));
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
                    queue = send_batch(lock, queue, &posthog);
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

    fn event(&mut self, name: &str, props: Value) -> Pending {
        let now = Instant::now();
        let session = match self.session.take() {
            Some((id, last)) if now - last <= SESSION_TIMEOUT => id,
            _ => uuid::Uuid::new_v4().to_string(),
        };
        self.session = Some((session.clone(), now));
        let mut props = props;
        if let Value::Object(map) = &mut props {
            map.insert("$app_version".into(), json!(self.app_version));
        }
        Pending { uuid: uuid::Uuid::now_v7(), name: name.into(), session, at: chrono::Utc::now(), props }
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

fn to_posthog(p: &Pending) -> Event {
    let mut event = Event::new(p.name.as_str(), p.session.as_str());
    event.set_uuid(p.uuid);
    let _ = event.insert_option("process_person_profile", false);
    let _ = event.set_timestamp(p.at);
    for (k, v) in p.props.as_object().into_iter().flatten() {
        let _ = event.insert_prop(k.as_str(), v);
    }
    event
}

/// Sends up to 25 queued events without holding the lock. Events PostHog asks to retry, and whole
/// batches that failed for a retryable reason, go back to the front; the rest are done or dropped.
fn send_batch<'a>(lock: &'a Mutex<Queue>, mut queue: MutexGuard<'a, Queue>, posthog: &posthog::Client)
                  -> MutexGuard<'a, Queue> {
    let n = queue.events.len().min(MAX_BATCH);
    let batch: Vec<Pending> = queue.events.drain(..n).collect();
    if batch.is_empty() {
        return queue;
    }
    drop(queue);
    let result = posthog.capture_batch_immediate(batch.iter().map(to_posthog).collect(), false);
    let retry: Vec<Pending> = match result {
        Ok(summary) => {
            let results = summary.event_results();
            batch.into_iter().filter(|p| results.get(&p.uuid).is_some_and(|r| r.result == EventStatus::Retry)).collect()
        }
        // Resending cannot fix a bad key, an exhausted quota or a rejected request.
        Err(Error::Unauthorized | Error::BillingLimitExceeded(_) | Error::BadRequest(_)) => vec![],
        Err(_) => batch,
    };
    let mut queue = lock.lock().unwrap();
    queue.events.splice(0..0, retry);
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
    host: String,
    app_key: Option<String>,
    inner: Arc<Mutex<Inner>>,
}

impl Telemetry {
    /// `app_key`: the build's PostHog project key (none in forks and local builds: nothing is sent)
    pub fn new(app_key: Option<String>) -> Self {
        Self::with_host(app_key, HOST)
    }

    /// `host`: the PostHog ingestion host (tests point it at a local server)
    pub fn with_host(app_key: Option<String>, host: &str) -> Self {
        let inner = Inner { state: State::load(None), client: None, session: None, startup: None };
        Self { host: host.into(), app_key, inner: Arc::new(Mutex::new(inner)) }
    }

    /// Starts sending when enabled (if not sending yet), with "app_started" and its first_* flags;
    /// when disabled, stops sending and drops what is queued.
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

        i.session = Some(Session { started: Instant::now(), kinds: Default::default(), keyboard: 0 });
        i.client = Client::start(self.app_key.as_deref(), &self.host, app_version, Arc::downgrade(&self.inner));
        let mut props = started_props;
        if let Value::Object(map) = &mut props {
            map.extend(i.state.launch_flags());
        }
        if let Some(c) = &mut i.client {
            c.track("app_started", props);
        }
        i.state.mark_app_started();
        if let Some(summary) = i.state.data.remove("pending_summary").filter(valid_summary) {
            if let Some(c) = &mut i.client {
                c.track("session_summary", summary);
            }
        }
        let previous = i.state.data.insert("running".into(), json!(true));
        if previous == Some(Value::Bool(true)) {
            i.track_error("UNCLEAN_EXIT", &Value::Null);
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

    /// A message the VR keyboard sent (to the chatbox) or pasted
    pub fn record_keyboard_send(&self) {
        if let Some(session) = &mut self.inner.lock().unwrap().session {
            session.keyboard += 1;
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
        self.track_error_detail(error_code, &Value::Null);
    }

    /// As track_error, with the safe fields of `details` (see DETAIL_KEYS); once a day per code and
    /// detail values
    pub fn track_error_detail(&self, error_code: &str, details: &Value) {
        let mut i = self.inner.lock().unwrap();
        if i.track_error(error_code, details) {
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

/// The error details that may be sent: fixed labels (engine, failure kind, mic/speaker, stage,
/// model id, download source), never messages or paths. Callers of errors::error_response must
/// only put fixed labels under these keys: the character check below also passes short English text.
/// `model` is the transcription model of the side (never a Custom engine's: "custom").
const DETAIL_KEYS: [&str; 6] = ["engine", "model", "reason", "source", "stage", "weight_type"];

fn safe_details(details: &Value) -> Map<String, Value> {
    DETAIL_KEYS.iter().filter_map(|key| {
        let value = details.get(key)?.as_str()?;
        let label = !value.is_empty() && value.len() <= 40
            && value.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-. ".contains(&b));
        label.then(|| (key.to_string(), json!(value)))
    }).collect()
}

impl Inner {
    fn track_error(&mut self, code: &str, details: &Value) -> bool {
        let details = safe_details(details);
        // the dedup key: the code, then the detail values in DETAIL_KEYS order
        let key = std::iter::once(code).chain(details.values().filter_map(Value::as_str)).collect::<Vec<_>>().join(":");
        if self.session.is_none() || code.is_empty() || !self.state.should_send_error_today(&key) {
            return false;
        }
        self.state.mark_error_sent_today(&key);
        if let Some(c) = &mut self.client {
            let mut props = details;
            props.insert("error_code".into(), json!(code));
            c.track("error", Value::Object(props));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panic_hook_returns_while_either_lock_is_held() {
        let t = Arc::new(Telemetry::with_host(Some("phc_test".into()), "http://127.0.0.1:1"));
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
