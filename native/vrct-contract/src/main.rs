//! IPC contract tests (docs/rust_backend_design_2026-10-11.md §8).
//!
//! The backend is driven only through its stdin / stdout, the way the UI does, or with --direct by
//! calling it (vrct_backend::app::Backend, what the stdio is around). Its answers are compared with
//! baseline.json, the checked answers of an earlier build (native/README.md):
//!
//!   vrct-contract run --exe <VRCT-sidecar.exe> [--direct] --out <report.json> [--against baseline.json]
//!   vrct-contract compare <a.json> <b.json> [--pushes] [--screen]
//!   vrct-contract accept <report.json>     (writes baseline.json from a checked report)
//!
//! `run` copies the backend into a fresh folder under native/target/contract-run/ (its config.json
//! and logs are written next to it, never into the real install), cuts it off from the network
//! with a dead proxy (the "offline" start, same every time), waits for
//! /run/initialization_complete, then sends cases/*.toml in order and records every answer.
//! --direct: nothing of the sidecar runs, only its folder is used. This program copies itself there
//! and runs the backend in that process (`drive`), as VRCT-sidecar.exe would.
//! --config: the settings to start with (e.g. an OSC address where no VRChat is); the defaults without it.
//! `compare` checks two reports case by case with each case's rule (exact / shape / status); one with
//! problems or stderr lines is a difference too. --pushes, for two runs on one PC: also everything pushed
//! from the start to the shutdown (baseline.json has no such record), and the values of the shape cases.
//! Pushes come from several threads: another order alone is told, not a difference, but those of one
//! name must come in the same order.
//! --screen: one of the two came through the app's screen (app-bridge/bridge.py), where 1.0 is 1.
//! `accept` keeps only what the rules compare (a shape's values blanked, a status's result dropped),
//! so baseline.json holds nothing of the PC it ran on (device names, the GPU, the weights there).
use anyhow::{bail, Context, Result};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vrct_backend::ipc::{self, Message};

const INIT_TIMEOUT: Duration = Duration::from_secs(300);
const CASE_TIMEOUT: Duration = Duration::from_secs(90);
const WATCHDOG_FEED: Duration = Duration::from_secs(15);

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "lowercase")]
enum Rule {
    /// status and result are equal
    #[default]
    Exact,
    /// status is equal and result has the same JSON shape (types, object keys; an empty list
    /// matches any list)
    Shape,
    /// only the status is equal
    Status,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
struct Case {
    name: String,
    endpoint: String,
    /// JSON value sent as base64(JSON) in "data"; absent = null
    data: Option<Value>,
    /// sent verbatim as "data" instead (to test broken payloads)
    raw_data: Option<String>,
    #[serde(default)]
    rule: Rule,
    /// the status the backend must answer, checked on every run (not only in compare)
    expect_status: Option<u16>,
    /// the pushes sent before the answer are compared too (endpoint, status and result, exactly)
    #[serde(default)]
    pushes: bool,
}

#[derive(Deserialize)]
struct CaseFile {
    #[serde(default)]
    case: Vec<Case>,
}

#[derive(Serialize, Deserialize)]
struct Answer {
    name: String,
    endpoint: String,
    status: Option<i64>,
    result: Value,
    /// endpoints of the pushes seen while waiting for this answer, in order
    pushes: Vec<String>,
    /// those pushes in full ({endpoint, status, result}); kept in baseline.json only for a case
    /// with `pushes = true`
    #[serde(default)]
    push_results: Vec<Value>,
    ms: u128,
}

#[derive(Serialize, Deserialize)]
struct Report {
    backend: String,
    cases: Vec<Case>,
    init: Value,
    init_ms: u128,
    /// everything that came but the answers (and the logs), from the start to the shutdown, in order
    #[serde(default)]
    told: Vec<Value>,
    answers: Vec<Answer>,
    stderr: Vec<String>,
    problems: Vec<String>,
}

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn load_cases() -> Result<Vec<Case>> {
    let mut files: Vec<PathBuf> = fs::read_dir(crate_dir().join("cases"))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .collect();
    files.sort();
    let mut cases = Vec::new();
    for f in files {
        let parsed: CaseFile = toml::from_str(&fs::read_to_string(&f)?).with_context(|| f.display().to_string())?;
        cases.extend(parsed.case);
    }
    Ok(cases)
}

// ------------------------------------------------------------------------------------- run dir

fn copy_tree(src: &Path, dst: &Path, skip: &[&str]) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if skip.contains(&name.as_str()) || name.ends_with(".log") || name == "config.json" || name.starts_with("config.old-") {
            continue;
        }
        let (from, to) = (entry.path(), dst.join(&name));
        if entry.file_type()?.is_dir() {
            copy_tree(&from, &to, skip)?;
        } else {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

/// A directory junction (no admin rights needed) so the copy reads the real model weights.
fn junction(link: &Path, target: &Path) -> Result<()> {
    let status = Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .stdout(Stdio::null())
        .status()?;
    if !status.success() {
        bail!("mklink /J {} failed", link.display());
    }
    Ok(())
}

fn fresh_run_dir(name: &str) -> Result<PathBuf> {
    let target = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from)
        .unwrap_or_else(|| crate_dir().parent().unwrap().join("target"));
    let dir = target.join("contract-run").join(name);
    if dir.exists() {
        // a junction inside is removed as a link (remove_dir), never followed
        for entry in fs::read_dir(&dir)? {
            let p = entry?.path();
            if fs::symlink_metadata(&p)?.file_type().is_symlink() || is_junction(&p) {
                fs::remove_dir(&p)?;
            }
        }
        fs::remove_dir_all(&dir)?;
    }
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn is_junction(p: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    fs::symlink_metadata(p).is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
}

// ------------------------------------------------------------------------------------- backend

/// The way into the backend
#[derive(Clone)]
enum Way {
    /// lines on the sidecar's stdin
    Stdio(Arc<Mutex<ChildStdin>>),
    /// calls in this process; the answers go where the pushes go
    Direct(Arc<vrct_backend::app::Backend>, Sender<Value>),
}

struct Backend {
    way: Way,
    lines: Receiver<Value>,
    told: RefCell<Vec<Value>>,
    child: Option<Child>,
    stderr: Arc<Mutex<Vec<String>>>,
}

/// Offline, the same way on every run: a proxy nobody listens on
fn offline(cmd: &mut Command) {
    for key in ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy", "ALL_PROXY"] {
        cmd.env(key, "http://127.0.0.1:9");
    }
    cmd.env("NO_PROXY", "").env("no_proxy", "");
}

impl Backend {
    fn spawn(mut cmd: Command) -> Result<Backend> {
        offline(&mut cmd);
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        let way = Way::Stdio(Arc::new(Mutex::new(child.stdin.take().unwrap())));
        let (tx, lines) = mpsc::channel();
        let stdout = child.stdout.take().unwrap();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if line.trim().is_empty() {
                    continue;
                }
                let value = serde_json::from_str(&line).unwrap_or_else(|_| json!({"unparsed": line}));
                if tx.send(value).is_err() {
                    break;
                }
            }
        });
        let stderr = Arc::new(Mutex::new(Vec::new()));
        let (err_pipe, sink) = (child.stderr.take().unwrap(), stderr.clone());
        std::thread::spawn(move || {
            for line in BufReader::new(err_pipe).lines().map_while(Result::ok) {
                sink.lock().unwrap().push(line);
            }
        });
        Ok(Backend { way, lines, told: RefCell::default(), child: Some(child), stderr }.fed())
    }

    /// The backend in this process, its files beside this executable
    fn open() -> Result<Backend> {
        let (tx, lines) = mpsc::channel();
        let told = tx.clone();
        ipc::set_output(move |message| {
            let _ = told.send(match message {
                Message::Push { endpoint, reply } => json!({"status": reply.status, "endpoint": endpoint, "result": reply.result}),
                Message::Log { log, data } => json!({"status": 348, "log": log, "data": data}),
            });
        });
        let dir = vrct_backend::config::executable_dir();
        let backend = vrct_backend::app::Backend::open(dir.clone(), dir.join("_internal"))?;
        let starting = backend.clone();
        std::thread::spawn(move || if let Err(e) = starting.initialize() {
            eprintln!("initialization failed: {e:#}");
            std::process::exit(1);
        });
        Ok(Backend { way: Way::Direct(backend, tx), lines, told: RefCell::default(), child: None, stderr: Arc::default() }.fed())
    }

    /// The UI feeds the watchdog every 20 s from the start
    fn fed(self) -> Backend {
        let way = self.way.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(WATCHDOG_FEED);
            if send(&way, "/run/feed_watchdog", None, None).is_err() {
                break;
            }
        });
        self
    }

    /// Whether `v` (from `next`) is the answer of `endpoint`, then not kept in `told`. On stdout a push of
    /// the same name looks the same; a direct answer is known by its "answer".
    fn is_answer(&self, v: &Value, endpoint: &str) -> bool {
        let answer = v["endpoint"] == endpoint && (self.child.is_some() || v["answer"] == true);
        if answer {
            self.told.borrow_mut().pop();
        }
        answer
    }

    /// Next line that is not a log (348), the watchdog feeder's answer or the keyboard's state
    /// (its dictionaries are prepared in the background once the VR UI is on, which no case turns
    /// on: were one to, the state would come any time)
    fn next(&self, deadline: Instant) -> Result<Option<Value>> {
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(v) => {
                    if v["status"] == 348 || v["endpoint"] == "/run/feed_watchdog" {
                        continue;
                    }
                    self.told.borrow_mut().push(json!({"endpoint": v["endpoint"], "status": v["status"], "result": v["result"]}));
                    if v["endpoint"] == "/run/keyboard_state" {
                        continue;
                    }
                    return Ok(Some(v));
                }
                Err(RecvTimeoutError::Timeout) => return Ok(None),
                Err(RecvTimeoutError::Disconnected) => bail!("backend exited"),
            }
        }
    }
}

fn send(way: &Way, endpoint: &str, data: Option<&Value>, raw: Option<&str>) -> Result<()> {
    let stdin = match way {
        Way::Stdio(stdin) => stdin,
        Way::Direct(backend, answers) => {
            // broken base64 is only the stdio's: it gives the backend {} instead
            let data = raw.map(|_| json!({})).or_else(|| data.cloned());
            let (answers, name) = (answers.clone(), endpoint.to_string());
            backend.request(endpoint.into(), data, move |reply| {
                let _ = answers.send(json!({"status": reply.status, "endpoint": name, "result": reply.result, "answer": true}));
            });
            return Ok(());
        }
    };
    let data = match (raw, data) {
        (Some(raw), _) => Value::String(raw.to_string()),
        (None, Some(v)) => Value::String(base64::engine::general_purpose::STANDARD.encode(serde_json::to_vec(v)?)),
        (None, None) => Value::Null,
    };
    let line = serde_json::to_string(&json!({"endpoint": endpoint, "data": data}))?;
    let mut w = stdin.lock().unwrap();
    writeln!(w, "{line}")?;
    w.flush()?;
    Ok(())
}

fn run(backend_name: &str, backend: Backend, out: &Path) -> Result<()> {
    let cases = load_cases()?;
    let mut problems = Vec::new();
    let started = Instant::now();
    let deadline = started + INIT_TIMEOUT;
    let init = loop {
        match backend.next(deadline)? {
            Some(v) if v["endpoint"] == "/run/initialization_complete" => break v["result"].clone(),
            // offline the selected models cannot be downloaded: the start goes on without them
            Some(v) => {
                if v["endpoint"] == "/run/startup_download_failed" {
                    send(&backend.way, "/run/open_without_models", None, None)?;
                }
            }
            None => bail!("no /run/initialization_complete within {INIT_TIMEOUT:?}"),
        }
    };
    let init_ms = started.elapsed().as_millis();
    eprintln!("{backend_name}: initialized in {init_ms} ms, {} cases", cases.len());
    let mut answers = Vec::new();
    for case in &cases {
        let t = Instant::now();
        send(&backend.way, &case.endpoint, case.data.as_ref(), case.raw_data.as_deref())?;
        let (mut pushes, mut push_results) = (Vec::new(), Vec::new());
        let answer = loop {
            match backend.next(t + CASE_TIMEOUT)? {
                Some(v) if backend.is_answer(&v, &case.endpoint) => break Some(v),
                Some(v) => {
                    pushes.push(v["endpoint"].as_str().unwrap_or("?").to_string());
                    push_results.push(json!({"endpoint": v["endpoint"], "status": v["status"], "result": v["result"]}));
                }
                None => break None,
            }
        };
        let (status, result) = match &answer {
            Some(v) => (v["status"].as_i64(), v["result"].clone()),
            None => {
                problems.push(format!("{}: no answer within {CASE_TIMEOUT:?}", case.name));
                (None, Value::Null)
            }
        };
        if let (Some(want), Some(got)) = (case.expect_status, status) {
            if want as i64 != got {
                problems.push(format!("{}: status {got}, expected {want}", case.name));
            }
        }
        // a 500 is a problem unless the case expects it (a bad value the handler does not check,
        // as in the Python version)
        if status == Some(500) && case.expect_status != Some(500) {
            problems.push(format!("{}: 500 {result}", case.name));
        }
        answers.push(Answer { name: case.name.clone(), endpoint: case.endpoint.clone(), status, result, pushes,
                              push_results, ms: t.elapsed().as_millis() });
    }
    // what the last cases still have to tell
    let end = Instant::now() + Duration::from_secs(3);
    while backend.next(end)?.is_some() {}
    send(&backend.way, "/run/shutdown", None, None)?;
    let end = Instant::now() + Duration::from_secs(30);
    let stopped = loop {
        match backend.next(end) {
            Ok(Some(v)) if backend.is_answer(&v, "/run/shutdown") => break format!("{} {}", v["status"], v["result"]),
            Ok(Some(_)) => {}
            Ok(None) => break "no answer".into(),
            Err(e) => break format!("{e:#}"),
        }
    };
    if stopped != "200 true" {
        problems.push(format!("/run/shutdown: {stopped}, expected 200 true"));
    }
    if let Some(mut child) = backend.child {
        child.kill().ok(); // as the UI does, 2 s after /run/shutdown
        child.wait()?;
    }
    let stderr = backend.stderr.lock().unwrap().clone();
    let report = Report { backend: backend_name.to_string(), cases, init, init_ms, told: backend.told.take(), answers, stderr, problems };
    fs::write(out, serde_json::to_string_pretty(&report)?)?;
    println!("{backend_name}: {} answers, {} problems, {} stderr lines -> {}",
             report.answers.len(), report.problems.len(), report.stderr.len(), out.display());
    for p in &report.problems {
        println!("  problem: {p}");
    }
    for l in report.stderr.iter().take(20) {
        println!("  stderr: {l}");
    }
    Ok(())
}

// ------------------------------------------------------------------------------------- compare

/// Same types and object keys; a list is compared by its first item (an empty list matches any)
fn same_shape(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same_shape(v, w)))
        }
        (Value::Array(x), Value::Array(y)) => match (x.first(), y.first()) {
            (Some(p), Some(q)) => same_shape(p, q),
            _ => true,
        },
        (Value::String(_), Value::String(_)) | (Value::Number(_), Value::Number(_))
        | (Value::Bool(_), Value::Bool(_)) | (Value::Null, Value::Null) => true,
        _ => false,
    }
}

fn same(rule: Rule, a: (Option<i64>, &Value), b: (Option<i64>, &Value)) -> bool {
    a.0 == b.0
        && match rule {
            Rule::Exact => a.1 == b.1,
            Rule::Shape => same_shape(a.1, b.1),
            Rule::Status => true,
        }
}

/// The same shape with the values blanked (a list keeps only its first item)
fn blank(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), blank(v))).collect()),
        Value::Array(a) => Value::Array(a.first().map(blank).into_iter().collect()),
        Value::String(_) => json!(""),
        Value::Number(_) => json!(0),
        Value::Bool(_) => json!(false),
        Value::Null => Value::Null,
    }
}

/// What the rule compares, and nothing else
fn kept(rule: Rule, v: &Value) -> Value {
    match rule {
        Rule::Exact => v.clone(),
        Rule::Shape => blank(v),
        Rule::Status => Value::Null,
    }
}

/// baseline.json from a checked report: only what the rules compare
fn accept(report: &Path, out: &Path) -> Result<()> {
    let mut r: Report = serde_json::from_str(&fs::read_to_string(report)?)?;
    if !r.problems.is_empty() {
        bail!("{} has problems; fix them first:\n  {}", report.display(), r.problems.join("\n  "));
    }
    let by_endpoint: BTreeMap<String, Rule> = r.cases.iter().map(|c| (c.endpoint.clone(), c.rule)).collect();
    if let Some(init) = r.init.as_object_mut() {
        for (key, v) in init.iter_mut() {
            *v = kept(by_endpoint.get(key).copied().unwrap_or_default(), v);
        }
    }
    let by_name: BTreeMap<String, (Rule, bool)> = r.cases.iter().map(|c| (c.name.clone(), (c.rule, c.pushes))).collect();
    for a in &mut r.answers {
        let (rule, pushes) = by_name.get(&a.name).copied().unwrap_or_default();
        a.result = kept(rule, &a.result);
        if !pushes {
            a.push_results.clear();
        }
        a.ms = 0;
    }
    r.backend = "baseline".into();
    r.init_ms = 0;
    r.told.clear();
    r.stderr.clear();
    fs::write(out, serde_json::to_string_pretty(&r)? + "\n")?;
    println!("{} -> {}", report.display(), out.display());
    Ok(())
}

/// Made anew at every start: not compared between two runs on one PC
const NEW_AT_EVERY_START: [&str; 2] = ["tooltip_epoch", "/get/data/websocket_auth_token"];

fn without_new(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(m.iter().filter(|(k, _)| !NEW_AT_EVERY_START.contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), without_new(v))).collect()),
        _ => v.clone(),
    }
}

/// As JavaScript has it: a whole number is the same with and without ".0"
fn as_in_js(v: &mut Value) {
    match v {
        Value::Object(m) => m.values_mut().for_each(as_in_js),
        Value::Array(a) => a.iter_mut().for_each(as_in_js),
        Value::Number(n) => if let Some(f) = n.as_f64().filter(|f| n.is_f64() && f.fract() == 0.0 && f.abs() < 9e15) {
            *v = json!(f as i64);
        },
        _ => {}
    }
}

fn read_report(path: &Path, screen: bool) -> Result<Report> {
    let mut report: Value = serde_json::from_str(&fs::read_to_string(path)?)?;
    if screen {
        as_in_js(&mut report);
    }
    Ok(serde_json::from_value(report)?)
}

/// Every push of the two runs, whatever case they came in: how often each came, and each name's order
fn compare_told(a: &Report, b: &Report) -> Vec<String> {
    let mut times: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let (ta, tb): (Vec<String>, Vec<String>) = (a.told.iter().map(|v| without_new(v).to_string()).collect(), b.told.iter().map(|v| without_new(v).to_string()).collect());
    ta.iter().for_each(|v| times.entry(v.clone()).or_default().0 += 1);
    tb.iter().for_each(|v| times.entry(v.clone()).or_default().1 += 1);
    println!("{} / {} pushes; {}", ta.len(), tb.len(), if ta == tb { "in the same order" } else { "not in the same order" });
    let mut diffs: Vec<String> = times.into_iter().filter(|(_, (x, y))| x != y)
        .map(|(v, (x, y))| format!("push {v}:\n    {}: {x} times\n    {}: {y} times", a.backend, b.backend)).collect();
    let (na, nb) = (by_name(&a.told), by_name(&b.told));
    diffs.extend(na.iter().filter(|(name, x)| nb.get(*name).is_some_and(|y| *x != y && sorted(x) == sorted(y)))
        .map(|(name, _)| format!("push {name}: not in the same order")));
    diffs
}

fn by_name(told: &[Value]) -> BTreeMap<String, Vec<String>> {
    let mut names: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for v in told {
        names.entry(v["endpoint"].to_string()).or_default().push(without_new(v).to_string());
    }
    names
}

fn sorted(pushes: &[String]) -> Vec<&String> {
    let mut pushes: Vec<&String> = pushes.iter().collect();
    pushes.sort();
    pushes
}

/// `all_pushes`: two runs on one PC, where a shape's values are the same too, but the ones made anew
fn compare(a: &Path, b: &Path, all_pushes: bool, screen: bool) -> Result<bool> {
    let (a, b) = (read_report(a, screen)?, read_report(b, screen)?);
    let rules: BTreeMap<&str, Rule> = a.cases.iter().map(|c| (c.endpoint.as_str(), c.rule)).collect();
    let mut diffs = Vec::new();
    for r in [&a, &b] {
        diffs.extend(r.problems.iter().map(|p| format!("{} has a problem: {p}", r.backend)));
        diffs.extend(r.stderr.iter().map(|l| format!("{} wrote to stderr: {l}", r.backend)));
    }
    let same_here = |endpoint: &str, rule: Rule, a: (Option<i64>, &Value), b: (Option<i64>, &Value)| {
        if all_pushes && rule == Rule::Shape && !NEW_AT_EVERY_START.contains(&endpoint) {
            same(Rule::Exact, (a.0, &without_new(a.1)), (b.0, &without_new(b.1)))
        } else {
            same(rule, a, b)
        }
    };
    // the start-up bundle: every /get/data/* value, with the rule of that endpoint's case
    let (ia, ib) = (a.init.as_object(), b.init.as_object());
    if let (Some(ia), Some(ib)) = (ia, ib) {
        for key in ia.keys().chain(ib.keys().filter(|k| !ia.contains_key(*k))) {
            let rule = rules.get(key.as_str()).copied().unwrap_or_default();
            let (va, vb) = (ia.get(key).unwrap_or(&Value::Null), ib.get(key).unwrap_or(&Value::Null));
            if !ia.contains_key(key) || !ib.contains_key(key) || !same_here(key, rule, (Some(200), va), (Some(200), vb)) {
                diffs.push(format!("init {key}:\n    {}: {va}\n    {}: {vb}", a.backend, b.backend));
            }
        }
    }
    for (x, y) in a.answers.iter().zip(&b.answers) {
        let case = a.cases.iter().find(|c| c.name == x.name);
        let rule = case.map(|c| c.rule).unwrap_or_default();
        if case.is_some_and(|c| c.pushes) && x.push_results != y.push_results {
            diffs.push(format!("{} [pushes]:\n    {}: {}\n    {}: {}", x.name, a.backend, json!(x.push_results),
                               b.backend, json!(y.push_results)));
        }
        if x.name != y.name {
            bail!("the reports ran different cases ({} / {})", x.name, y.name);
        }
        if !same_here(&x.endpoint, rule, (x.status, &x.result), (y.status, &y.result)) {
            diffs.push(format!("{} [{rule:?}]:\n    {}: {:?} {}\n    {}: {:?} {}", x.name, a.backend, x.status, x.result,
                               b.backend, y.status, y.result));
        }
    }
    if a.answers.len() != b.answers.len() {
        diffs.push(format!("answer count {} / {}", a.answers.len(), b.answers.len()));
    }
    if all_pushes {
        if let Some(r) = [&a, &b].into_iter().find(|r| r.told.is_empty()) {
            bail!("{} has no record of the pushes", r.backend);
        }
        diffs.extend(compare_told(&a, &b));
    }
    for d in &diffs {
        println!("DIFF {d}");
    }
    println!("{} differences ({} cases, {} start-up values)", diffs.len(), a.answers.len(),
             a.init.as_object().map_or(0, |m| m.len()));
    Ok(diffs.is_empty())
}

// ------------------------------------------------------------------------------------- main

fn arg(args: &[String], flag: &str) -> Option<String> {
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned()
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("run") => {
            let out = PathBuf::from(arg(&args, "--out").context("--out")?);
            let name = arg(&args, "--name").unwrap_or_else(|| "backend".into());
            let dir = fresh_run_dir(&name)?;
            let exe = PathBuf::from(arg(&args, "--exe").context("run needs --exe <sidecar.exe>")?);
            copy_tree(exe.parent().unwrap(), &dir, &["weights", "logs", "ime"])?;
            if let Some(weights) = arg(&args, "--weights") {
                junction(&dir.join("weights"), Path::new(&weights))?;
            }
            if let Some(config) = arg(&args, "--config") {
                fs::copy(config, dir.join("config.json"))?;
            }
            if args.iter().any(|a| a == "--direct") {
                let me = dir.join("vrct-contract.exe");
                fs::copy(std::env::current_exe()?, &me)?;
                let mut cmd = Command::new(me);
                offline(&mut cmd);
                // the sidecar's own DLL folder (main.rs: add_dll_directory)
                let path = std::env::var_os("PATH").unwrap_or_default();
                cmd.env("PATH", std::env::join_paths(std::iter::once(dir.join("_internal")).chain(std::env::split_paths(&path)))?);
                cmd.current_dir(&dir).args(["drive", "--name", &name, "--out"]).arg(std::path::absolute(&out)?);
                if !cmd.status()?.success() {
                    bail!("the direct run failed");
                }
            } else {
                let mut cmd = Command::new(dir.join(exe.file_name().unwrap()));
                cmd.current_dir(&dir);
                run(&name, Backend::spawn(cmd)?, &out)?;
            }
            if let Some(baseline) = arg(&args, "--against") {
                if !compare(Path::new(&baseline), &out, false, false)? {
                    std::process::exit(1);
                }
            }
            Ok(())
        }
        // run --direct, in the run folder
        Some("drive") => run(&arg(&args, "--name").context("--name")?, Backend::open()?, Path::new(&arg(&args, "--out").context("--out")?)),
        Some("compare") => {
            let (a, b) = (args.get(1).context("a.json")?, args.get(2).context("b.json")?);
            let given = |flag: &str| args.iter().any(|a| a == flag);
            if !compare(Path::new(a), Path::new(b), given("--pushes"), given("--screen"))? {
                std::process::exit(1);
            }
            Ok(())
        }
        Some("accept") => accept(Path::new(args.get(1).context("report.json")?), &crate_dir().join("baseline.json")),
        _ => bail!("usage: vrct-contract run --exe <exe> [--direct] [--weights <dir>] [--config <config.json>] --name <n> --out <json> [--against <baseline.json>]\n       vrct-contract compare <a.json> <b.json> [--pushes] [--screen]\n       vrct-contract accept <report.json>"),
    }
}
