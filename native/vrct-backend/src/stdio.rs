//! VRCT-sidecar.exe's pipes with the UI, around the backend's requests and messages (ipc.rs). A module
//! of the executable (main.rs), not of the library: base64, lines, the write queue and the watchdog are
//! only the sidecar's.
//!
//! In: one line of stdin = {"endpoint": str, "data": base64(JSON) | null}. Out: one line of stdout =
//! {"status", "endpoint", "result"} for answers and pushes, {"status": 348, "log", "data"} for logs
//! (the UI drops them). One thread writes stdout: answers are never dropped and go first, logs wait
//! in a queue of 200 (the oldest dropped). 50 failed writes in a row: the UI is gone, the process ends.
use base64::Engine as _;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{BufRead, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use vrct_backend::ipc::{self, Dispatcher, Message, Reply};
use vrct_backend::{logs, platform, pyjson};

// -------------------------------------------------------------------------------------- stdout

const LOG_QUEUE_MAX: usize = 200;
const MAX_CONSECUTIVE_STDOUT_FAILURES: u32 = 50;

#[derive(Default)]
struct Lines {
    answers: VecDeque<String>,
    logs: VecDeque<String>,
}

/// The lines waiting for the writing thread
#[derive(Default)]
pub struct Output {
    lines: Mutex<Lines>,
    ready: Condvar,
}

impl Output {
    /// Starts the writing thread. `gone` runs once nobody reads `to` any more.
    pub fn start(to: impl Write + Send + 'static, gone: impl FnOnce() + Send + 'static) -> Arc<Output> {
        let output = Arc::new(Output::default());
        let me = output.clone();
        std::thread::Builder::new().name("stdout".into()).spawn(move || me.write_lines(to, gone)).expect("stdout writer");
        output
    }

    /// Answers first, then logs
    fn write_lines(&self, mut to: impl Write, gone: impl FnOnce()) {
        let mut failures = 0;
        while failures < MAX_CONSECUTIVE_STDOUT_FAILURES {
            let line = {
                let mut lines = self.lines.lock().unwrap();
                loop {
                    if let Some(line) = lines.answers.pop_front().or_else(|| lines.logs.pop_front()) {
                        break line;
                    }
                    lines = self.ready.wait(lines).unwrap();
                }
            };
            if to.write_all(line.as_bytes()).and_then(|()| to.write_all(b"\n")).and_then(|()| to.flush()).is_ok() {
                failures = 0;
                continue;
            }
            failures += 1;
            logs::ERROR.write("stdout: write failed");
        }
        gone();
    }

    /// An answer or a push
    fn answer(&self, endpoint: Option<&str>, reply: Reply) {
        let mut line = json!({"status": reply.status, "endpoint": endpoint, "result": null});
        line["result"] = reply.result;
        let line = pyjson::dumps(&line, None, true);
        self.lines.lock().unwrap().answers.push_back(line);
        self.ready.notify_one();
    }

    /// What the backend tells unasked
    pub fn message(&self, message: Message) {
        match message {
            Message::Push { endpoint, reply } => self.answer(endpoint.as_deref(), reply),
            Message::Log { log, data } => {
                let line = pyjson::dumps(&json!({"status": 348, "log": log, "data": data}), None, true);
                let mut lines = self.lines.lock().unwrap();
                if lines.logs.len() >= LOG_QUEUE_MAX {
                    lines.logs.pop_front();
                }
                lines.logs.push_back(line);
                drop(lines);
                self.ready.notify_one();
            }
        }
    }
}

// --------------------------------------------------------------------------------------- stdin

/// how often stdin is looked at: often while the UI is talking, less when it has been quiet
const STDIN_POLL: Duration = Duration::from_millis(10);
const STDIN_POLL_IDLE: Duration = Duration::from_millis(50);
const STDIN_ACTIVE: Duration = Duration::from_secs(2);

/// stdin, read only once something came. A read left waiting on the UI's pipe holds the handle,
/// so everything else that looks at stdin waits for the UI's next line: OpenBLAS's libgfortran
/// checks it while loading, which held the first Whisper transcription for up to 20 s.
pub struct PolledStdin(std::mem::ManuallyDrop<std::fs::File>, Instant);

impl PolledStdin {
    pub fn new() -> Self {
        use std::os::windows::io::{AsRawHandle, FromRawHandle};
        // the process's stdin handle, not closed here
        Self(std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_handle(std::io::stdin().as_raw_handle()) }),
             Instant::now())
    }
}

impl Read for PolledStdin {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        // not a pipe (a console, a file) or a closed one: read as it is
        while platform::pipe_available(&self.0) == Some(0) {
            std::thread::sleep(if self.1.elapsed() < STDIN_ACTIVE { STDIN_POLL } else { STDIN_POLL_IDLE });
        }
        self.1 = Instant::now();
        self.0.read(buf)
    }
}

/// receiver: the lines of `input` to the backend, their answers to `output`. At the end of input it
/// keeps waiting (the watchdog ends the process when the UI is gone).
pub fn start_receiver<C: Send + Sync + 'static>(input: impl Read + Send + 'static, backend: Arc<Dispatcher<C>>,
                                                output: Arc<Output>, watchdog: Arc<Watchdog>) {
    std::thread::Builder::new().name("main_receiver".into()).spawn(move || {
        let mut input = std::io::BufReader::new(input);
        let mut line = String::new();
        loop {
            line.clear();
            match input.read_line(&mut line) {
                Ok(0) | Err(_) => std::thread::sleep(Duration::from_millis(100)),
                Ok(_) => receive(&line, &backend, &output, &watchdog),
            }
        }
    }).expect("receiver thread");
}

fn receive<C: Send + Sync + 'static>(line: &str, backend: &Dispatcher<C>, output: &Arc<Output>, watchdog: &Arc<Watchdog>) {
    let received: Value = match serde_json::from_str(line.trim()) {
        Ok(v) => v,
        Err(e) => return logs::error("receiver: JSONDecodeError", &e),
    };
    // falsy ({} / null / ...) is dropped, as `if received_data:`
    let Some(object) = received.as_object().filter(|o| !o.is_empty()) else { return };
    let data = object.get("data").filter(|d| !d.is_null()).map(decode_data);
    let Some(endpoint) = object.get("endpoint").and_then(Value::as_str).map(String::from) else {
        // no request the backend could take: answered here as an unknown endpoint
        ipc::print_log("None", &json!({"receive_data": data}));
        ipc::print_log("None", &json!({"status": 404, "send_data": null}));
        return ipc::print_response(404, None, &Value::Null);
    };
    let (output, watchdog) = (output.clone(), watchdog.clone());
    backend.request(endpoint.clone(), data, move |reply| {
        match endpoint.as_str() {
            "/run/feed_watchdog" if reply.status == 200 => watchdog.feed(),
            // the UI is about to end this process: nobody feeds from here on
            "/run/shutdown" if reply.status == 200 => watchdog.stop(),
            _ => {}
        }
        output.answer(Some(&endpoint), reply);
    });
}

/// encodeBase64: base64 JSON, {} when it is not
fn decode_data(data: &Value) -> Value {
    let decoded = data.as_str().ok_or_else(|| anyhow::anyhow!("data is not a string")).and_then(|s| {
        let bytes = base64::engine::general_purpose::STANDARD.decode(s)?;
        Ok(serde_json::from_slice::<Value>(&bytes)?)
    });
    decoded.unwrap_or_else(|e| {
        logs::error("encodeBase64", &e);
        json!({})
    })
}

// ------------------------------------------------------------------------------------ watchdog

/// models/watchdog: the UI feeds it every 20 s; checked every `interval`, a feed older than
/// `timeout` calls the callback (again at each check until it ends the process)
pub struct Watchdog {
    last_feed: Mutex<Instant>,
    started: AtomicBool,
    stopped: Arc<AtomicBool>,
}

impl Default for Watchdog {
    fn default() -> Self {
        Self { last_feed: Mutex::new(Instant::now()), started: AtomicBool::new(false), stopped: Arc::new(AtomicBool::new(false)) }
    }
}

impl Watchdog {
    pub fn feed(&self) {
        *self.last_feed.lock().unwrap() = Instant::now();
    }

    pub fn start(self: &Arc<Self>, timeout: Duration, interval: Duration, on_timeout: impl Fn() + Send + 'static) {
        if self.started.swap(true, Ordering::SeqCst) {
            return;
        }
        self.feed();
        let me = self.clone();
        let _ = std::thread::Builder::new().name("watchdog".into()).spawn(move || {
            while !me.stopped.load(Ordering::SeqCst) {
                if me.last_feed.lock().unwrap().elapsed() > timeout {
                    on_timeout();
                }
                std::thread::sleep(interval);
            }
        });
    }

    /// The thread ends at its next check (a daemon thread in Python too)
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
    use std::sync::{MutexGuard, Once};
    use vrct_backend::app::routes::all_routes;
    use vrct_backend::ipc::{Handler, Route};

    // ---- the two ways in: Dispatcher::request itself, and lines through this module

    type Told = Box<dyn Fn(Message) + Send>;
    type Ask = Box<dyn Fn(&str, Option<Value>)>;

    /// The process has one output for pushes and logs (ipc::set_output): the test running now takes it
    static TOLD: Mutex<Option<Told>> = Mutex::new(None);

    /// One test at a time, in a folder of its own (process.log is in the working directory)
    fn alone() -> MutexGuard<'static, ()> {
        static ALONE: Mutex<()> = Mutex::new(());
        static SETUP: Once = Once::new();
        let guard = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        SETUP.call_once(|| {
            let dir = std::env::temp_dir().join(format!("vrct-stdio-test-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            std::env::set_current_dir(dir).unwrap();
            ipc::set_output(|m| if let Some(told) = TOLD.lock().unwrap().as_ref() { told(m) });
        });
        guard
    }

    /// The writing end of an in-memory pipe
    struct Pipe(Sender<Vec<u8>>);

    impl Write for Pipe {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.send(buf.to_vec()).map_err(|_| std::io::ErrorKind::BrokenPipe)?;
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Its reading end: the bytes left from the last chunk, then the next one
    struct PipeEnd(Receiver<Vec<u8>>, Vec<u8>);

    impl Read for PipeEnd {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.1.is_empty() {
                self.1 = self.0.recv().unwrap_or_default();
            }
            let n = buf.len().min(self.1.len());
            buf[..n].copy_from_slice(&self.1[..n]);
            self.1.drain(..n);
            Ok(n)
        }
    }

    fn pipe() -> (Pipe, PipeEnd) {
        let (tx, rx) = mpsc::channel();
        (Pipe(tx), PipeEnd(rx, vec![]))
    }

    /// A way into a backend. What it says is read as the UI gets it: {"status", "endpoint", "result"},
    /// logs {"status": 348, "log", "data"}.
    struct Door {
        name: &'static str,
        send: Ask,
        said: Receiver<Value>,
    }

    fn said(status: i64, endpoint: &str, result: Value) -> Value {
        json!({"status": status, "endpoint": endpoint, "result": result})
    }

    fn direct<C: Send + Sync + 'static>(backend: Arc<Dispatcher<C>>) -> Door {
        let (tx, rx) = mpsc::channel();
        let told = tx.clone();
        *TOLD.lock().unwrap() = Some(Box::new(move |m| {
            let _ = told.send(match m {
                Message::Push { endpoint, reply } => said(reply.status, &endpoint.unwrap(), reply.result),
                Message::Log { log, data } => json!({"status": 348, "log": log, "data": data}),
            });
        }));
        let send = Box::new(move |endpoint: &str, data| {
            let (tx, name) = (tx.clone(), endpoint.to_string());
            backend.request(endpoint.into(), data, move |r| {
                let _ = tx.send(said(r.status, &name, r.result));
            });
        });
        Door { name: "direct", send, said: rx }
    }

    /// The lines typed into a backend's stdin and the lines read from its stdout
    fn piped<C: Send + Sync + 'static>(backend: Arc<Dispatcher<C>>, watchdog: Arc<Watchdog>) -> (Pipe, impl Iterator<Item = String>) {
        let (stdin, input) = pipe();
        let (to, stdout) = pipe();
        let output = Output::start(to, || {});
        let told = output.clone();
        *TOLD.lock().unwrap() = Some(Box::new(move |m| told.message(m)));
        start_receiver(input, backend, output, watchdog);
        (stdin, std::io::BufReader::new(stdout).lines().map_while(Result::ok))
    }

    fn stdio<C: Send + Sync + 'static>(backend: Arc<Dispatcher<C>>) -> Door {
        let (stdin, lines) = piped(backend, Arc::default());
        let (tx, rx) = mpsc::channel();
        let lines = lines.map(|l| serde_json::from_str(&l).unwrap());
        std::thread::spawn(move || lines.for_each(|v| { let _ = tx.send(v); }));
        let stdin = Mutex::new(stdin);
        let send = Box::new(move |endpoint: &str, data: Option<Value>| {
            // as the UI does (useStdoutToPython.js): no "data" without a value
            let mut line = json!({"endpoint": endpoint});
            if let Some(data) = data {
                line["data"] = json!(base64::engine::general_purpose::STANDARD.encode(serde_json::to_vec(&data).unwrap()));
            }
            writeln!(stdin.lock().unwrap(), "{line}").unwrap();
        });
        Door { name: "stdio", send, said: rx }
    }

    impl Door {
        /// Answers and pushes up to and with the next answer to `endpoint`
        fn until(&self, endpoint: &str) -> Vec<Value> {
            let mut all = vec![];
            loop {
                let v = self.said.recv_timeout(Duration::from_secs(60)).unwrap_or_else(|e| panic!("{}: {endpoint}: {e}", self.name));
                let last = v["endpoint"] == endpoint;
                if v["status"] != 348 {
                    all.push(v);
                }
                if last {
                    return all;
                }
            }
        }

        fn ask(&self, endpoint: &str, data: Option<Value>) -> Vec<Value> {
            (self.send)(endpoint, data);
            self.until(endpoint)
        }

        /// Nothing (but logs) comes any more
        fn assert_quiet(&self) {
            let end = Instant::now() + Duration::from_millis(300);
            loop {
                match self.said.recv_timeout(end.saturating_duration_since(Instant::now())) {
                    Ok(v) => assert_eq!(v["status"], 348, "{}: {v}", self.name),
                    Err(RecvTimeoutError::Timeout) => return,
                    Err(e) => panic!("{}: {e}", self.name),
                }
            }
        }
    }

    #[derive(Default)]
    struct Context {
        seen: Mutex<Vec<i64>>,
        /// held: /run/slow waits
        gate: Mutex<()>,
    }

    fn echo(_: &Context, data: Option<Value>) -> anyhow::Result<Reply> {
        Ok(Reply::ok(data.unwrap_or(Value::Null)))
    }

    fn route(during_init: bool, handler: Handler<Context>) -> Route<Context> {
        Route { during_init, handler, ordered: false }
    }

    fn backend(initialized: bool) -> Arc<Dispatcher<Context>> {
        let backend = Dispatcher::new(Arc::new(Context::default()), vec![
            ("/run/echo", route(true, echo)),
            ("/run/later", route(false, echo)),
            ("/run/shutdown", route(true, echo)),
            ("/run/feed_watchdog", route(true, echo)),
            ("/set/data/openai_auth_key", route(true, echo)),
            ("/run/fails", route(true, |_, _| anyhow::bail!("broken"))),
            ("/run/panics", route(true, |_, _| panic!("broken"))),
            ("/run/pushes", route(true, |_, data| {
                for n in 1..=3 {
                    ipc::print_response(200, Some("/run/pushed"), &json!(n));
                }
                Ok(Reply::ok(data.unwrap_or(Value::Null)))
            })),
            // as the dictionaries' getters and the stops of a transcription: a push named like the request
            ("/run/same_name", route(true, |_, _| {
                ipc::print_response(400, Some("/run/same_name"), &json!("the push"));
                Ok(Reply::ok("the answer"))
            })),
            ("/set/enable/slow", route(true, |c, _| {
                drop(c.gate.lock().unwrap());
                Ok(Reply::ok(true))
            })),
            ("/set/disable/slow", route(true, echo)),
        ]);
        if initialized {
            backend.set_initialized();
        }
        backend.start_workers(3);
        backend
    }

    const KEY: &str = "sk-only-in-the-answer";

    /// The same check on a fresh backend through each way in
    fn both(initialized: bool, check: impl Fn(&Door, &Dispatcher<Context>)) {
        let _alone = alone();
        for door in [direct, stdio] {
            let backend = backend(initialized);
            check(&door(backend.clone()), &backend);
        }
    }

    #[test]
    fn both_ways_give_the_same_answers() {
        let large = json!({"text": "音声認識😀\"\\\n".repeat(100_000)});
        both(true, |door, _| {
            for data in [json!("日本語😀"), json!({"b": 1, "a": [1.5, null, false]}), json!(""), json!({}), json!([]), large.clone()] {
                assert_eq!(door.ask("/run/echo", Some(data.clone())), [said(200, "/run/echo", data)], "{}", door.name);
            }
            assert_eq!(door.ask("/run/echo", None), [said(200, "/run/echo", Value::Null)]);
            assert_eq!(door.ask("/run/no_such", None), [said(404, "/run/no_such", Value::Null)]);
            assert_eq!(door.ask("/run/fails", None), [said(500, "/run/fails", json!("Internal error"))]);
            assert_eq!(door.ask("/run/panics", None), [said(500, "/run/panics", json!("Internal error"))]);
            assert_eq!(door.ask("/run/shutdown", None), [said(200, "/run/shutdown", Value::Null)]);
            door.assert_quiet();
        });
    }

    // a reloaded page starts over on what is told once: nothing may come twice
    #[test]
    fn pushes_come_before_the_answer_and_each_once() {
        both(true, |door, _| {
            let pushed = |n| said(200, "/run/pushed", json!(n));
            assert_eq!(door.ask("/run/pushes", Some(json!(9))), [pushed(1), pushed(2), pushed(3), said(200, "/run/pushes", json!(9))]);
            door.assert_quiet();
        });
    }

    #[test]
    fn a_push_named_like_the_request_is_not_its_answer() {
        both(true, |door, backend| {
            // stdout has no other mark than the name: the push, then the answer
            (door.send)("/run/same_name", None);
            assert_eq!(door.until("/run/same_name"), [said(400, "/run/same_name", json!("the push"))]);
            assert_eq!(door.until("/run/same_name"), [said(200, "/run/same_name", json!("the answer"))]);
            // called, the answer alone comes back
            let (tx, answer) = mpsc::channel();
            backend.request("/run/same_name".into(), None, move |r| tx.send(r).unwrap());
            assert_eq!(answer.recv().unwrap(), Reply::ok("the answer"));
            assert!(answer.recv().is_err());
            assert_eq!(door.until("/run/same_name"), [said(400, "/run/same_name", json!("the push"))]);
            door.assert_quiet();
        });
    }

    #[test]
    fn a_request_before_the_end_of_the_start_waits_for_it() {
        both(false, |door, backend| {
            (door.send)("/run/later", Some(json!(1)));
            assert_eq!(door.ask("/run/echo", Some(json!(2))), [said(200, "/run/echo", json!(2))]);
            door.assert_quiet();
            backend.set_initialized();
            assert_eq!(door.until("/run/later"), [said(200, "/run/later", json!(1))]);
            door.assert_quiet();
        });
    }

    // takes the retries' real time (~30 s for the start, ~20 s for a busy feature)
    #[test]
    fn both_ways_give_up_with_423() {
        let _alone = alone();
        // the pushes and logs go to the way in opened last; only the answers are looked at here
        let locked: Vec<Door> = [direct, stdio].map(|door| door(backend(false))).into();
        let busy: Vec<(Door, Arc<Dispatcher<Context>>)> = [direct, stdio].map(|door| {
            let backend = backend(true);
            (door(backend.clone()), backend)
        }).into();
        let gates: Vec<_> = busy.iter().map(|(_, backend)| backend.context.gate.lock().unwrap()).collect();
        for (door, _) in &busy {
            (door.send)("/set/enable/slow", None);
        }
        std::thread::sleep(Duration::from_millis(300));
        for door in locked.iter() {
            (door.send)("/run/later", None);
        }
        for (door, _) in &busy {
            (door.send)("/set/disable/slow", None);
        }
        for (door, _) in &busy {
            assert_eq!(door.until("/set/disable/slow"), [said(423, "/set/disable/slow", json!("Locked endpoint (busy)"))]);
        }
        for door in &locked {
            assert_eq!(door.until("/run/later"), [said(423, "/run/later", Value::Null)]);
        }
        drop(gates);
        for (door, _) in &busy {
            assert_eq!(door.until("/set/enable/slow"), [said(200, "/set/enable/slow", json!(true))]);
        }
    }

    // the VR keyboard's operations, sent without waiting for the answers, each first one slow
    #[test]
    fn the_ordered_operations_keep_their_order_both_ways() {
        let ordered: Vec<&'static str> = all_routes().into_iter().filter(|(_, r)| r.ordered).map(|(e, _)| e).collect();
        assert_eq!(ordered, ["/run/keyboard_key", "/run/keyboard_select", "/run/keyboard_clear", "/run/keyboard_cursor",
                             "/set/data/keyboard_language", "/set/enable/keyboard_chinese_simplified",
                             "/set/disable/keyboard_chinese_simplified", "/set/enable/keyboard_dictation",
                             "/set/disable/keyboard_dictation"]);
        let _alone = alone();
        for door in [direct, stdio] {
            let handler: Handler<Context> = |c, data| {
                let n = data.and_then(|d| d.as_i64()).unwrap();
                if n % 9 == 0 {
                    std::thread::sleep(Duration::from_millis(30));
                }
                c.seen.lock().unwrap().push(n);
                Ok(Reply::ok(n))
            };
            let routes = ordered.iter().map(|&e| (e, Route { during_init: true, handler, ordered: true })).collect();
            let backend = Dispatcher::new(Arc::new(Context::default()), routes);
            backend.start_workers(3);
            let door = door(backend.clone());
            let sent: Vec<(i64, &str)> = (0..90).map(|n| (n, ordered[n as usize % 9])).collect();
            for (n, endpoint) in &sent {
                (door.send)(endpoint, Some(json!(n)));
            }
            for (n, endpoint) in &sent {
                assert_eq!(door.until(endpoint), [said(200, endpoint, json!(n))], "{}", door.name);
            }
            assert_eq!(*backend.context.seen.lock().unwrap(), (0..90).collect::<Vec<_>>());
        }
    }

    #[test]
    fn keys_reach_the_ui_but_no_log_both_ways() {
        both(true, |door, _| {
            assert_eq!(door.ask("/set/data/openai_auth_key", Some(json!(KEY))), [said(200, "/set/data/openai_auth_key", json!(KEY))]);
            // as /run/initialization_complete: every setting at once
            let settings = json!({"/get/data/deepl_auth_key": KEY, "nested": [{"api_key": KEY}]});
            ipc::print_response(200, Some("/run/pushed"), &settings);
            assert_eq!(door.until("/run/pushed"), [said(200, "/run/pushed", settings)]);
            // what was said about them on the way
            (door.send)("/set/data/openai_auth_key", Some(json!(KEY)));
            let logs: Vec<Value> = std::iter::from_fn(|| door.said.recv_timeout(Duration::from_millis(300)).ok())
                .filter(|v| v["status"] == 348).collect();
            assert_eq!(logs.len(), 2, "{logs:?}");
            assert!(logs.iter().all(|l| l["log"] == "/set/data/openai_auth_key" && l["data"] == "***MASKED***"), "{logs:?}");
        });
        let log = std::fs::read_to_string("process.log").unwrap();
        assert!(log.contains("/set/data/openai_auth_key") && log.contains("/get/data/deepl_auth_key"));
        assert!(!log.contains(KEY));
    }

    // ---- what only the stdio has: broken lines, the lines' form, the write queue, the watchdog

    #[test]
    fn broken_lines_are_dropped_or_answered_as_before() {
        let _alone = alone();
        let (mut stdin, mut lines) = piped(backend(true), Arc::default());
        for dropped in ["", "not json", "{", "null", "{}", "[1]", "\"text\"", "\u{0}"] {
            writeln!(stdin, "{dropped}").unwrap();
        }
        stdin.write_all(b"{\"endpoint\": \"\xff\xfe\"}\n").unwrap();
        let mut next = move || lines.find(|l| !l.starts_with("{\"status\": 348")).unwrap();
        for (line, answer) in [
            (r#"{"endpoint": "/run/echo"}"#, r#"{"status": 200, "endpoint": "/run/echo", "result": null}"#),
            (r#"{"endpoint": "/run/echo", "data": null}"#, r#"{"status": 200, "endpoint": "/run/echo", "result": null}"#),
            (r#"{"endpoint": "/run/echo", "data": "eyJhIjogMX0="}"#, r#"{"status": 200, "endpoint": "/run/echo", "result": {"a": 1}}"#),
            (r#"{"endpoint": "/run/echo", "data": "%%%"}"#, r#"{"status": 200, "endpoint": "/run/echo", "result": {}}"#),
            (r#"{"endpoint": "/run/echo", "data": "bm90IGpzb24="}"#, r#"{"status": 200, "endpoint": "/run/echo", "result": {}}"#),
            (r#"{"endpoint": "/run/echo", "data": 5}"#, r#"{"status": 200, "endpoint": "/run/echo", "result": {}}"#),
            (r#"{"endpoint": "/run/echo", "data": "IuaXpSI="}"#, r#"{"status": 200, "endpoint": "/run/echo", "result": "\u65e5"}"#),
            (r#"{"data": "e30="}"#, r#"{"status": 404, "endpoint": null, "result": null}"#),
            (r#"{"endpoint": 3}"#, r#"{"status": 404, "endpoint": null, "result": null}"#),
        ] {
            writeln!(stdin, "{line}\r").unwrap();
            assert_eq!(next(), answer, "{line}");
        }
    }

    /// Holds the first write until `go`, then keeps the lines (or fails every write)
    struct Slow {
        go: Receiver<()>,
        kept: Arc<Mutex<String>>,
    }

    impl Write for Slow {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            let _ = self.go.recv();
            self.kept.lock().unwrap().push_str(std::str::from_utf8(buf).unwrap());
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn answers_go_first_and_only_the_oldest_logs_are_dropped() {
        let (go, wait) = mpsc::channel();
        let kept = Arc::new(Mutex::new(String::new()));
        let output = Output::start(Slow { go: wait, kept: kept.clone() }, || {});
        output.answer(Some("/first"), Reply::ok(true));
        std::thread::sleep(Duration::from_millis(100)); // being written
        for n in 0..LOG_QUEUE_MAX + 5 {
            output.message(Message::Log { log: format!("log {n}"), data: "None".into() });
        }
        for n in 0..300 {
            output.message(Message::Push { endpoint: Some("/push".into()), reply: Reply::ok(n) });
        }
        drop(go);
        let expected = 1 + 300 + LOG_QUEUE_MAX;
        let end = Instant::now() + Duration::from_secs(10);
        while kept.lock().unwrap().lines().count() < expected && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
        let kept = kept.lock().unwrap();
        let lines: Vec<&str> = kept.lines().collect();
        assert_eq!(lines.len(), expected);
        assert_eq!(lines[0], r#"{"status": 200, "endpoint": "/first", "result": true}"#);
        assert_eq!(lines[300], r#"{"status": 200, "endpoint": "/push", "result": 299}"#);
        assert_eq!(lines[301], r#"{"status": 348, "log": "log 5", "data": "None"}"#);
        assert_eq!(lines[expected - 1], r#"{"status": 348, "log": "log 204", "data": "None"}"#);
    }

    /// Fails every write but the 40th
    struct Broken(u32);

    impl Write for Broken {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0 += 1;
            // (a written line is two writes: the line and its end)
            if self.0 == 40 || self.0 == 41 { Ok(buf.len()) } else { Err(std::io::ErrorKind::BrokenPipe.into()) }
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn fifty_failed_writes_in_a_row_mean_the_ui_is_gone() {
        let _alone = alone();
        let (tx, gone) = mpsc::channel();
        let output = Output::start(Broken(0), move || { let _ = tx.send(()); });
        // 39 fail, one is written, 49 fail
        for _ in 0..39 + 1 + 49 {
            output.answer(None, Reply::ok(true));
        }
        assert!(gone.recv_timeout(Duration::from_millis(500)).is_err());
        output.answer(None, Reply::ok(true));
        gone.recv_timeout(Duration::from_secs(5)).unwrap();
    }

    const TIMEOUT: Duration = Duration::from_millis(150);
    const INTERVAL: Duration = Duration::from_millis(20);

    fn counted(dog: &Arc<Watchdog>) -> Arc<AtomicUsize> {
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        dog.start(TIMEOUT, INTERVAL, move || {
            c.fetch_add(1, Ordering::SeqCst);
        });
        calls
    }

    #[test]
    fn the_ui_feeds_the_watchdog_and_its_shutdown_stops_it() {
        let _alone = alone();
        let dog = Arc::new(Watchdog::default());
        let (mut stdin, mut lines) = piped(backend(true), dog.clone());
        // seen on the watchdog itself, once answered: no time to keep on a busy PC
        let mut ask = |endpoint: &str| {
            writeln!(stdin, r#"{{"endpoint": "{endpoint}"}}"#).unwrap();
            let answer = lines.find(|l| !l.starts_with("{\"status\": 348")).unwrap();
            assert_eq!(answer, format!(r#"{{"status": 200, "endpoint": "{endpoint}", "result": null}}"#));
        };
        for _ in 0..2 {
            let before = *dog.last_feed.lock().unwrap();
            ask("/run/feed_watchdog");
            assert!(*dog.last_feed.lock().unwrap() > before);
        }
        assert!(!dog.stopped.load(Ordering::SeqCst));
        ask("/run/shutdown");
        assert!(dog.stopped.load(Ordering::SeqCst));
    }

    #[test]
    fn a_fed_watchdog_stays_quiet_and_a_hungry_one_calls() {
        let dog = Arc::new(Watchdog::default());
        let calls = counted(&dog);
        for _ in 0..10 {
            std::thread::sleep(Duration::from_millis(50));
            dog.feed();
        }
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        std::thread::sleep(TIMEOUT * 3);
        // every check after the timeout calls (main.rs's escalate runs once)
        assert!(calls.load(Ordering::SeqCst) >= 2);
        dog.stop();
    }

    #[test]
    fn starting_twice_watches_once_and_stop_ends_it() {
        let dog = Arc::new(Watchdog::default());
        let first = counted(&dog);
        let second = counted(&dog);
        std::thread::sleep(TIMEOUT * 2);
        assert!(first.load(Ordering::SeqCst) >= 1);
        assert_eq!(second.load(Ordering::SeqCst), 0);
        dog.stop();
        std::thread::sleep(INTERVAL * 3);
        let after_stop = first.load(Ordering::SeqCst);
        std::thread::sleep(INTERVAL * 5);
        assert_eq!(first.load(Ordering::SeqCst), after_stop);
    }
}
