//! The way into the backend (mainloop.py / utils.py): requests and what comes back, as Rust values.
//! The caller delivers them to the UI.
//!
//! In: `Dispatcher::request`, an endpoint and its JSON value. Out: the request's one answer goes to its
//! `reply`; the pushes and the logs, which no request asked for, go to the output of `set_output`.
//! Requests go to a few workers. A feature's enable / disable share one lock (one at a time; busy:
//! requeued every 50 ms, 423 after ~20 s). Endpoints not ready during initialization answer 423 after
//! being requeued every 100 ms for ~30 s. Ordered endpoints (the VR keyboard's keys) go to their own
//! worker instead, one at a time in the order they came (a busy one requeued would let a later key pass).
//! Inline endpoints only admit or reject requests, without blocking the caller or waiting for workers.
use crate::{logs, pyjson};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

const LOCK_BUSY_RETRY: Duration = Duration::from_millis(50);
const LOCK_BUSY_MAX_RETRIES: u32 = 400;
const ENDPOINT_LOCKED_RETRY: Duration = Duration::from_millis(100);
const ENDPOINT_LOCKED_MAX_RETRIES: u32 = 300;
/// Answers sent so often they are kept out of process.log (the VR UI's pointer, the trigger depth's meter)
const UNLOGGED_ENDPOINTS: [&str; 2] = ["/run/vr_panel_pointer", "/get/data/keyboard_trigger_level"];

fn logged(endpoint: Option<&str>) -> bool {
    !endpoint.is_some_and(|e| UNLOGGED_ENDPOINTS.contains(&e))
}
const SENSITIVE_MARKERS: [&str; 6] = ["auth_key", "api_key", "password", "token", "secret", "translation_prompt_settings"];
const MASKED: &str = "***MASKED***";

// ------------------------------------------------------------------------------------- output

/// What the backend tells unasked
pub enum Message {
    /// A push carries a status, optional endpoint, and result.
    Push { endpoint: Option<String>, reply: Reply },
    /// {"status": 348, "log", "data"}: what process.log got too (the UI drops it)
    Log { log: String, data: String },
}

type Output = Box<dyn Fn(Message) + Send + Sync>;
static OUTPUT: OnceLock<Output> = OnceLock::new();

/// Where the messages go: once per process, before `Backend::open` (what is told earlier is lost).
/// Called on whichever thread has something to tell (a request's log: the thread that called `request`),
/// at times with a lock of the backend held. So it must not wait, not call into the backend and not
/// panic (that thread may be a worker, which would end). With no output set (VRCT-Server) they are only logged.
pub fn set_output(output: impl Fn(Message) + Send + Sync + 'static) {
    assert!(OUTPUT.set(Box::new(output)).is_ok(), "the output is set once");
}

static QUIT: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// How the whole app (UI and backend) ends: once per process, before `Backend::open`. Called when the
/// backend ends it itself (an update's installer has started), on a thread that may wait.
pub fn set_quit(quit: impl Fn() + Send + Sync + 'static) {
    assert!(QUIT.set(Box::new(quit)).is_ok(), "the end is set once");
}

pub(crate) fn quit() {
    if let Some(quit) = QUIT.get() {
        quit();
    }
}

#[cfg(not(test))]
fn tell(message: Message) {
    if let Some(output) = OUTPUT.get() {
        output(message);
    }
}

#[cfg(test)]
thread_local! {
    /// In the tests: what this thread told (pushes and logs), instead of the output
    static PRINTED: std::cell::RefCell<Vec<Value>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// In the tests: what this thread told since the last call, as the UI gets it
#[cfg(test)]
pub fn take_printed() -> Vec<Value> {
    PRINTED.with(|p| p.take())
}

#[cfg(test)]
fn tell(message: Message) {
    let value = match message {
        Message::Push { endpoint, reply } => json!({"status": reply.status, "endpoint": endpoint, "result": reply.result}),
        Message::Log { log, data } => json!({"status": 348, "log": log, "data": data}),
    };
    PRINTED.with(|p| p.borrow_mut().push(value));
}

/// _isSensitiveEndpoint: a name (endpoint or log label, spaces as "_") with a secret's marker
pub fn is_sensitive(name: &str) -> bool {
    let lowered = name.to_lowercase().replace(' ', "_");
    SENSITIVE_MARKERS.iter().any(|m| lowered.contains(m))
}

fn mask_value(value: &Value) -> Value {
    match value {
        Value::Null => Value::Null,
        Value::String(s) if s.is_empty() => value.clone(),
        _ => Value::String(MASKED.into()),
    }
}

/// _maskSensitiveData: secret-looking keys and the keyboard's UI-only resend input.
fn mask_data(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            Value::Object(map.iter().map(|(k, v)| {
                (k.clone(), if k == "submitted_message" || is_sensitive(k) { mask_value(v) } else { mask_data(v) })
            }).collect())
        }
        Value::Array(items) => Value::Array(items.iter().map(mask_data).collect()),
        _ => value.clone(),
    }
}

/// printLog: process.log and a 348 message (the data masked under a secret's label)
pub fn print_log(log: &str, data: &Value) {
    print_log_with(|line| logs::PROCESS.write(line), log, data);
}

fn print_log_with(write: impl FnOnce(&str), log: &str, data: &Value) {
    let data = pyjson::py_str(&if is_sensitive(log) { mask_value(data) } else { data.clone() });
    write(&pyjson::repr(&json!({"status": 348, "log": log, "data": data})));
    tell(Message::Log { log: log.into(), data });
}

/// printLog(text) with no data
pub fn log(text: impl AsRef<str>) {
    print_log(text.as_ref(), &Value::Null);
}

/// An answer or a push in process.log, its secrets masked
fn log_response(status: i64, endpoint: Option<&str>, result: &Value) {
    if logged(endpoint) {
        let logged = if endpoint.is_some_and(is_sensitive) { mask_value(result) } else { mask_data(result) };
        logs::PROCESS.write(&pyjson::repr(&json!({"status": status, "endpoint": endpoint, "result": logged})));
    }
}

/// printResponse: a push (logged masked, sent as it is)
pub fn print_response(status: i64, endpoint: Option<&str>, result: &Value) {
    log_response(status, endpoint, result);
    tell(Message::Push { endpoint: endpoint.map(String::from), reply: Reply { status, result: result.clone() } });
}

// ------------------------------------------------------------------------------------- requests

/// A handler's answer ({"status", "result"})
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub status: i64,
    pub result: Value,
}

impl Reply {
    pub fn ok(result: impl Into<Value>) -> Reply {
        Reply { status: 200, result: result.into() }
    }
}

pub type Handler<C> = fn(&C, Option<Value>) -> anyhow::Result<Reply>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Dispatch {
    Shared,
    Ordered,
    Inline,
}

/// An endpoint's handler, scheduling, and availability during initialization.
pub struct Route<C> {
    pub during_init: bool,
    pub handler: Handler<C>,
    pub dispatch: Dispatch,
}

struct Request {
    /// its record in process.log (0: none)
    record: u64,
    endpoint: String,
    data: Option<Value>,
    reply: Box<dyn FnOnce(Reply) + Send>,
    attempt: u32,
}

impl Request {
    /// The one answer
    fn answer(self, status: i64, result: Value) {
        log_response(status, Some(&self.endpoint), &result);
        (self.reply)(Reply { status, result });
    }
}

/// The requests waiting, the workers and the locks
pub struct Dispatcher<C: Send + Sync + 'static> {
    pub context: Arc<C>,
    routes: HashMap<&'static str, Route<C>>,
    locks: HashMap<String, Mutex<()>>,
    queue: Mutex<VecDeque<Request>>,
    ready: Condvar,
    /// the ordered endpoints' requests, for their one worker
    ordered: Mutex<VecDeque<Request>>,
    ordered_ready: Condvar,
    initialized: AtomicBool,
}

/// enable / disable of a feature share a lock
fn lock_key(endpoint: &str) -> String {
    for prefix in ["/set/enable/", "/set/disable/"] {
        if let Some(rest) = endpoint.strip_prefix(prefix) {
            return format!("/lock/set/{rest}");
        }
    }
    endpoint.to_string()
}

impl<C: Send + Sync + 'static> Dispatcher<C> {
    pub fn new(context: Arc<C>, routes: Vec<(&'static str, Route<C>)>) -> Arc<Self> {
        let locks = routes.iter().map(|(e, _)| (lock_key(e), Mutex::new(()))).collect();
        Arc::new(Self {
            context,
            routes: routes.into_iter().collect(),
            locks,
            queue: Mutex::new(VecDeque::new()),
            ready: Condvar::new(),
            ordered: Mutex::new(VecDeque::new()),
            ordered_ready: Condvar::new(),
            initialized: AtomicBool::new(false),
        })
    }

    pub fn routes(&self) -> impl Iterator<Item = (&&'static str, &Route<C>)> {
        self.routes.iter()
    }

    /// Every endpoint answers from now on
    pub fn set_initialized(&self) {
        self.initialized.store(true, Ordering::SeqCst);
    }

    fn enqueue(&self, request: Request) {
        let ordered = self.routes.get(request.endpoint.as_str()).is_some_and(|r| r.dispatch == Dispatch::Ordered);
        if ordered {
            self.ordered.lock().unwrap().push_back(request);
            self.ordered_ready.notify_one();
            return;
        }
        self.queue.lock().unwrap().push_back(request);
        self.ready.notify_one();
    }

    /// Queue a request unless its handler only needs to make an inline admission decision.
    /// Ordered endpoints keep the order of these calls. `reply` runs once on the thread handling
    /// the request, so it must not wait or panic. The caller never waits for the request log.
    pub fn request(&self, endpoint: String, data: Option<Value>, reply: impl FnOnce(Reply) + Send + 'static) {
        let mut record = 0;
        if logged(Some(&endpoint)) {
            print_log_with(|line| record = logs::PROCESS.write_later(line), &endpoint, &json!({"receive_data": data}));
        }
        let mut request = Request { record, endpoint, data, reply: Box::new(reply), attempt: 0 };
        if self.routes.get(request.endpoint.as_str()).is_some_and(|r| r.dispatch == Dispatch::Inline) {
            // Admission must not wait for an IPC worker, the disk, or the admitted operation.
            let (status, result) = self.call(0, &request.endpoint, request.data.take());
            request.answer(status, result);
        } else {
            self.enqueue(request);
        }
    }

    pub fn start_workers(self: &Arc<Self>, count: usize) {
        for i in 0..count.max(1) {
            let this = self.clone();
            std::thread::Builder::new().name(format!("main_handler_{i}")).spawn(move || this.worker()).expect("worker thread");
        }
        let this = self.clone();
        std::thread::Builder::new().name("ordered_handler".into()).spawn(move || this.ordered_worker()).expect("ordered worker thread");
    }

    /// The ordered endpoints, one request at a time in the order they came
    fn ordered_worker(&self) {
        loop {
            let mut request = {
                let mut queue = self.ordered.lock().unwrap();
                loop {
                    if let Some(r) = queue.pop_front() {
                        break r;
                    }
                    queue = self.ordered_ready.wait(queue).unwrap();
                }
            };
            let (status, result) = self.call(request.record, &request.endpoint, request.data.take());
            print_log(&request.endpoint, &json!({"status": status, "send_data": result}));
            request.answer(status, result);
        }
    }

    fn call(&self, record: u64, endpoint: &str, data: Option<Value>) -> (i64, Value) {
        // the request's log is in the file before its handler, which may end the process
        if record != 0 {
            logs::PROCESS.wait(record);
        }
        // the result of an unknown or locked endpoint is None ("Invalid endpoint" / "Locked endpoint"
        // were never sent)
        let Some(route) = self.routes.get(endpoint) else { return (404, Value::Null) };
        if !route.during_init && !self.initialized.load(Ordering::SeqCst) {
            return (423, Value::Null);
        }
        let handler = route.handler;
        let context = &self.context;
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handler(context, data))) {
            Ok(Ok(reply)) => (reply.status, reply.result),
            Ok(Err(e)) => {
                logs::error(endpoint, &format!("{e:#}"));
                (500, json!("Internal error"))
            }
            // the panic hook logged it
            Err(_) => (500, json!("Internal error")),
        }
    }

    fn worker(&self) {
        loop {
            let request = {
                let mut queue = self.queue.lock().unwrap();
                loop {
                    if let Some(r) = queue.pop_front() {
                        break r;
                    }
                    queue = self.ready.wait(queue).unwrap();
                }
            };
            let (status, result) = match self.locks.get(&lock_key(&request.endpoint)) {
                Some(lock) => {
                    let Ok(_guard) = lock.try_lock() else {
                        // the same feature is busy
                        if request.attempt >= LOCK_BUSY_MAX_RETRIES {
                            log(format!("{}: lock busy retry limit ({LOCK_BUSY_MAX_RETRIES}) exceeded; responding 423", request.endpoint));
                            print_log(&request.endpoint, &json!({"status": 423, "send_data": "Locked endpoint (busy)"}));
                            request.answer(423, json!("Locked endpoint (busy)"));
                            continue;
                        }
                        std::thread::sleep(LOCK_BUSY_RETRY);
                        self.enqueue(Request { attempt: request.attempt + 1, ..request });
                        continue;
                    };
                    self.call(request.record, &request.endpoint, request.data.clone())
                }
                None => self.call(request.record, &request.endpoint, request.data.clone()),
            };
            if status == 423 && request.attempt < ENDPOINT_LOCKED_MAX_RETRIES {
                std::thread::sleep(ENDPOINT_LOCKED_RETRY);
                self.enqueue(Request { attempt: request.attempt + 1, ..request });
                continue;
            }
            if status == 423 {
                log(format!("{}: endpoint-locked retry limit ({ENDPOINT_LOCKED_MAX_RETRIES}) exceeded; responding 423", request.endpoint));
            }
            if logged(Some(&request.endpoint)) {
                print_log(&request.endpoint, &json!({"status": status, "send_data": result}));
            }
            request.answer(status, result);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // the VR keyboard's keys: in the order they came, even when the first takes long (a busy
    // endpoint requeued would let the later ones pass)
    #[test]
    fn ordered_requests_are_handled_in_the_order_they_came() {
        fn key(seen: &Mutex<Vec<i64>>, data: Option<Value>) -> anyhow::Result<Reply> {
            let n = data.and_then(|d| d.as_i64()).unwrap();
            if n == 1 {
                std::thread::sleep(Duration::from_millis(150));
            }
            seen.lock().unwrap().push(n);
            Ok(Reply::ok(n))
        }
        let routes = vec![("/run/key", Route { during_init: true, handler: key as Handler<Mutex<Vec<i64>>>, dispatch: Dispatch::Ordered })];
        let dispatcher = Dispatcher::new(Arc::new(Mutex::new(vec![])), routes);
        dispatcher.start_workers(3);
        for n in 1..=4 {
            dispatcher.request("/run/key".into(), Some(json!(n)), |_| ());
        }
        let started = std::time::Instant::now();
        while dispatcher.context.lock().unwrap().len() < 4 && started.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(*dispatcher.context.lock().unwrap(), [1, 2, 3, 4]);
    }

    /// Held by a test that stops process.log
    static STUCK_DISK: Mutex<()> = Mutex::new(());

    /// The UI's thread asks: a disk that does not answer must not stop it. The log has the requests in
    /// their order all the same, each before its handler runs (a handler may end the process).
    #[test]
    fn a_stuck_disk_does_not_hold_up_a_request_and_its_log_comes_before_its_handler() {
        fn look(seen: &Mutex<Vec<Vec<i64>>>, _: Option<Value>) -> anyhow::Result<Reply> {
            let (log, mark) = (std::fs::read_to_string("process.log")?, format!("stuck disk {} no. ", std::process::id()));
            seen.lock().unwrap().push(log.lines().filter_map(|l| l.split_once(&mark)?.1.chars().next()?.to_string().parse().ok()).collect());
            Ok(Reply::ok(true))
        }
        let routes = vec![("/run/look", Route { during_init: true, handler: look as Handler<Mutex<Vec<Vec<i64>>>>, dispatch: Dispatch::Ordered })];
        let dispatcher = Dispatcher::new(Arc::new(Mutex::new(vec![])), routes);
        dispatcher.start_workers(1);
        let _one_at_a_time = STUCK_DISK.lock().unwrap_or_else(|e| e.into_inner());
        let stuck = logs::PROCESS.stuck();
        let (asked, all) = std::sync::mpsc::channel();
        let ui = std::thread::spawn({
            let dispatcher = dispatcher.clone();
            move || {
                for n in 1..=3 {
                    dispatcher.request("/run/look".into(), Some(json!(format!("stuck disk {} no. {n}", std::process::id()))), |_| ());
                }
                let _ = asked.send(());
            }
        });
        let answered = all.recv_timeout(Duration::from_secs(5));
        drop(stuck);
        ui.join().unwrap();
        assert!(answered.is_ok(), "the requests waited for the disk");
        let started = std::time::Instant::now();
        while dispatcher.context.lock().unwrap().len() < 3 {
            assert!(started.elapsed() < Duration::from_secs(10), "not handled");
            std::thread::sleep(Duration::from_millis(10));
        }
        for (n, logged) in dispatcher.context.lock().unwrap().iter().enumerate() {
            assert!(logged.len() > n && logged[..] == [1, 2, 3][..logged.len()], "request {}: {logged:?}", n + 1);
        }
    }

    /// What is not logged (the VR pointer) goes on while the disk does not answer, also behind requests that are
    #[test]
    fn a_stuck_disk_does_not_hold_up_a_request_that_is_not_logged() {
        fn note(seen: &Mutex<Vec<String>>, data: Option<Value>) -> anyhow::Result<Reply> {
            seen.lock().unwrap().push(data.unwrap().as_str().unwrap().into());
            Ok(Reply::ok(true))
        }
        let route = || Route { during_init: true, handler: note as Handler<Mutex<Vec<String>>>, dispatch: Dispatch::Shared };
        let dispatcher = Dispatcher::new(Arc::new(Mutex::new(vec![])), vec![("/run/note", route()), (UNLOGGED_ENDPOINTS[0], route())]);
        dispatcher.start_workers(1);
        let _one_at_a_time = STUCK_DISK.lock().unwrap_or_else(|e| e.into_inner());
        let stuck = logs::PROCESS.stuck();
        dispatcher.request(UNLOGGED_ENDPOINTS[0].into(), Some(json!("first")), |_| ());
        dispatcher.request("/run/note".into(), Some(json!("logged")), |_| ());
        dispatcher.request(UNLOGGED_ENDPOINTS[0].into(), Some(json!("last")), |_| ());
        let started = std::time::Instant::now();
        let seen = || dispatcher.context.lock().unwrap().clone();
        while seen().len() < 3 && started.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let seen = seen();
        drop(stuck);
        assert_eq!(seen, ["first", "logged", "last"]);
    }

    #[test]
    fn masks_like_python() {
        assert!(is_sensitive("/set/data/openrouter_auth_key"));
        assert!(is_sensitive("Set OpenRouter Auth Key"));
        assert!(!is_sensitive("/get/data/ui_language"));
        let v = json!({"/get/data/deepl_auth_key": "k", "/get/data/x": {"token": "", "a": [{"secret": 1}]}, "n": null});
        assert_eq!(mask_data(&v), json!({"/get/data/deepl_auth_key": MASKED, "/get/data/x": {"token": "", "a": [{"secret": MASKED}]}, "n": null}));
        assert_eq!(lock_key("/set/enable/translation"), "/lock/set/translation");
        assert_eq!(lock_key("/set/disable/translation"), "/lock/set/translation");
        assert_eq!(lock_key("/get/data/x"), "/get/data/x");
    }

    #[test]
    fn masks_keyboard_resend_input_in_ipc_logs() {
        let push = json!({"to": "vrct", "submitted_message": r"Visit [Moon Garden] near \[the sign\].",
            "message": {"original": {"message": "Visit Moon Garden near [the sign]."}}});
        let masked = mask_data(&push);
        assert_eq!(masked["submitted_message"], MASKED);
        assert_eq!(masked["message"], push["message"]);
    }
}
