//! Request, reply and push contracts on the in-process dispatcher.
use serde_json::{json, Value};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, Once};
use std::time::{Duration, Instant};
use vrct_backend::app::routes::all_routes;
use vrct_backend::ipc::{self, Dispatch, Dispatcher, Handler, Message, Reply, Route};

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
        let dir = std::env::temp_dir().join(format!("vrct-ipc-contract-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_current_dir(dir).unwrap();
        ipc::set_output(|m| if let Some(told) = TOLD.lock().unwrap().as_ref() { told(m) });
    });
    guard
}

/// A way into a backend. What it says is read as the UI gets it: {"status", "endpoint", "result"},
/// logs {"status": 348, "log", "data"}.
struct Door {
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
    Door { send, said: rx }
}

impl Door {
    /// Answers and pushes up to and with the next answer to `endpoint`
    fn until(&self, endpoint: &str) -> Vec<Value> {
        let mut all = vec![];
        loop {
            let v = self.said.recv_timeout(Duration::from_secs(60)).unwrap_or_else(|e| panic!("{endpoint}: {e}"));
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
                Ok(v) => assert_eq!(v["status"], 348, "{v}"),
                Err(RecvTimeoutError::Timeout) => return,
                Err(e) => panic!("{e}"),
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
    Route { during_init, handler, dispatch: Dispatch::Shared }
}

fn backend(initialized: bool) -> Arc<Dispatcher<Context>> {
    let backend = Dispatcher::new(Arc::new(Context::default()), vec![
        ("/run/echo", route(true, echo)),
        ("/run/later", route(false, echo)),
        ("/run/shutdown", route(true, echo)),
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

fn with_backend(initialized: bool, check: impl Fn(&Door, &Dispatcher<Context>)) {
    let _alone = alone();
    let backend = backend(initialized);
    check(&direct(backend.clone()), &backend);
}

#[test]
fn requests_preserve_data_and_return_expected_statuses() {
    let large = json!({"text": "音声認識😀\"\\\n".repeat(100_000)});
    with_backend(true, |door, _| {
        for data in [json!("日本語😀"), json!({"b": 1, "a": [1.5, null, false]}), json!(""), json!({}), json!([]), large.clone()] {
            assert_eq!(door.ask("/run/echo", Some(data.clone())), [said(200, "/run/echo", data)]);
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
    with_backend(true, |door, _| {
        let pushed = |n| said(200, "/run/pushed", json!(n));
        assert_eq!(door.ask("/run/pushes", Some(json!(9))), [pushed(1), pushed(2), pushed(3), said(200, "/run/pushes", json!(9))]);
        door.assert_quiet();
    });
}

#[test]
fn a_push_named_like_the_request_is_not_its_answer() {
    with_backend(true, |door, backend| {
        // The UI receives the push and the answer with the same endpoint.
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
    with_backend(false, |door, backend| {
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
fn blocked_requests_give_up_with_423() {
    let _alone = alone();
    let locked = direct(backend(false));
    let backend = backend(true);
    let busy = direct(backend.clone());
    let gate = backend.context.gate.lock().unwrap();
    (busy.send)("/set/enable/slow", None);
    std::thread::sleep(Duration::from_millis(300));
    (locked.send)("/run/later", None);
    (busy.send)("/set/disable/slow", None);
    assert_eq!(busy.until("/set/disable/slow"), [said(423, "/set/disable/slow", json!("Locked endpoint (busy)"))]);
    assert_eq!(locked.until("/run/later"), [said(423, "/run/later", Value::Null)]);
    drop(gate);
    assert_eq!(busy.until("/set/enable/slow"), [said(200, "/set/enable/slow", json!(true))]);
}

// the VR keyboard's operations, sent without waiting for the answers, each first one slow
#[test]
fn the_ordered_operations_keep_their_order() {
    let ordered: Vec<&'static str> = all_routes().into_iter().filter(|(_, r)| r.dispatch == Dispatch::Ordered).map(|(e, _)| e).collect();
    assert_eq!(ordered, ["/run/keyboard_key", "/run/keyboard_select", "/run/keyboard_clear", "/run/keyboard_cursor",
                         "/set/data/keyboard_language", "/set/enable/keyboard_chinese_simplified",
                         "/set/disable/keyboard_chinese_simplified", "/set/enable/keyboard_dictation",
                         "/set/disable/keyboard_dictation"]);
    let _alone = alone();
    let handler: Handler<Context> = |c, data| {
        let n = data.and_then(|d| d.as_i64()).unwrap();
        if n % 9 == 0 {
            std::thread::sleep(Duration::from_millis(30));
        }
        c.seen.lock().unwrap().push(n);
        Ok(Reply::ok(n))
    };
    let routes = ordered.iter().map(|&e| (e, Route { during_init: true, handler, dispatch: Dispatch::Ordered })).collect();
    let backend = Dispatcher::new(Arc::new(Context::default()), routes);
    backend.start_workers(3);
    let door = direct(backend.clone());
    let sent: Vec<(i64, &str)> = (0..90).map(|n| (n, ordered[n as usize % 9])).collect();
    for (n, endpoint) in &sent {
        (door.send)(endpoint, Some(json!(n)));
    }
    for (n, endpoint) in &sent {
        assert_eq!(door.until(endpoint), [said(200, endpoint, json!(n))]);
    }
    assert_eq!(*backend.context.seen.lock().unwrap(), (0..90).collect::<Vec<_>>());
}

#[test]
fn keys_reach_the_ui_but_no_log() {
    with_backend(true, |door, _| {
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
