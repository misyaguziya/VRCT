//! Telemetry against the Python backend (native/testdata/telemetry/telemetry.json, written by
//! native/reference/export_telemetry.py): the events sent and the state file after each app run.
mod support;

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Arc;
use std::time::Duration;
use support::{compare_requests, Mock};
use vrct_backend::net::Http;
use vrct_backend::telemetry::{today, Telemetry};

fn native() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn yesterday() -> String {
    let t = today();
    let (mut y, mut m, mut d): (u32, u32, u32) = (t[0..4].parse().unwrap(), t[5..7].parse().unwrap(), t[8..10].parse().unwrap());
    if d > 1 {
        d -= 1;
    } else {
        if m > 1 { m -= 1 } else { m = 12; y -= 1 }
        let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
        d = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][m as usize - 1];
    }
    format!("{y:04}-{m:02}-{d:02}")
}

/// export_telemetry.normalize_request
fn normalize_request(mut record: Value) -> Value {
    let timestamp = regex::Regex::new(r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d{6})?Z$").unwrap();
    for event in record["body"]["json"].as_array_mut().into_iter().flatten() {
        assert!(timestamp.is_match(event["timestamp"].as_str().unwrap()), "{}", event["timestamp"]);
        assert!(event["sessionId"].as_str().unwrap().bytes().all(|b| b.is_ascii_digit()));
        event["timestamp"] = json!("<timestamp>");
        event["sessionId"] = json!("<session>");
    }
    record
}

#[test]
fn telemetry_matches_python() {
    let data: Value = serde_json::from_slice(&std::fs::read(native().join("testdata/telemetry/telemetry.json")).unwrap()).unwrap();
    let status = Arc::new(AtomicU16::new(200));
    let s = status.clone();
    let mock = Mock::start(Box::new(move |_: &Value| {
        let status = s.load(Ordering::SeqCst);
        (status, vec![], if status == 200 { b"{}".to_vec() } else { br#"{"error": "server"}"#.to_vec() })
    }));
    let http = Http::redirected(&mock.root).unwrap();
    let temp = std::env::temp_dir().join(format!("vrct-telemetry-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    let storage = temp.join("sub").join("telemetry_state.json");
    let (today, yesterday) = (today(), yesterday());
    let mut problems = vec![];
    for step in data["steps"].as_array().unwrap() {
        let label = step["step"].as_str().unwrap();
        status.store(step["status"].as_u64().unwrap() as u16, Ordering::SeqCst);
        if let Some(before) = step["before"].as_str() {
            std::fs::create_dir_all(storage.parent().unwrap()).unwrap();
            std::fs::write(&storage, before.replace("<today>", &today).replace("<yesterday>", &yesterday)).unwrap();
        }
        let t = Telemetry::new(http.clone(), Some(data["app_key"].as_str().unwrap().into()));
        for call in step["calls"].as_array().unwrap() {
            match call[0].as_str().unwrap() {
                "init" => t.init(call[1].as_bool().unwrap(), "3.6.0", Some(&storage), json!({})),
                "track_error" => t.track_error(call[1].as_str().unwrap()),
                "shutdown" => t.shutdown(),
                other => panic!("{other}"),
            }
        }
        // Compare the original fields and events against the unchanged Python reference.
        let mut file = read_state(&storage);
        file.as_object_mut().unwrap().remove("running");
        file.as_object_mut().unwrap().remove("pending_summary");
        let expected = step["state_file"].as_str().unwrap().replace("<today>", &today).replace("<yesterday>", &yesterday);
        if file != serde_json::from_str::<Value>(&expected).unwrap() {
            problems.push(format!("{label}: state file {file:?} != {}", step["state_file"]));
        }
        let rust: Vec<Value> = mock.take().into_iter().map(normalize_request).filter_map(|mut record| {
            let events = record["body"]["json"].as_array_mut().unwrap();
            events.retain(|e| e["eventName"] != "session_summary");
            (!events.is_empty()).then_some(record)
        }).collect();
        problems.extend(compare_requests(label, step["requests"].as_array().unwrap(), &rust));
    }
    let _ = std::fs::remove_dir_all(&temp);
    for p in &problems {
        eprintln!("{p}");
    }
    assert!(problems.is_empty(), "{} problems", problems.len());
}

#[test]
fn no_key_sends_nothing_but_still_dedups() {
    let mock = Mock::start(Box::new(|_: &Value| (200, vec![], b"{}".to_vec())));
    let http = Http::redirected(&mock.root).unwrap();
    let storage = std::env::temp_dir().join(format!("vrct-telemetry-nokey-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&storage);
    for key in [None, Some("A-SH-123".to_string()), Some("bad".to_string())] {
        let t = Telemetry::new(http.clone(), key);
        t.init(true, "3.6.0", Some(&storage), json!({}));
        t.track_error("E1");
        t.shutdown();
    }
    assert!(mock.take().is_empty());
    let state: Value = serde_json::from_slice(&std::fs::read(&storage).unwrap()).unwrap();
    assert_eq!(state["last_app_started_date"], today());
    assert_eq!(state["errors_sent"], json!({today(): ["E1"]}));
    assert_eq!(state["running"], false);
    let _ = std::fs::remove_file(&storage);
}

fn read_state(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn client(mock: &Mock) -> Telemetry {
    Telemetry::new(Http::redirected(&mock.root).unwrap(), Some("A-EU-test".into()))
}

fn setup(label: &str) -> (Mock, PathBuf) {
    let mock = Mock::start(Box::new(|_| (200, vec![], b"{}".to_vec())));
    let path = std::env::temp_dir().join(format!("vrct-telemetry-{label}-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    (mock, path)
}

fn events(mock: &Mock) -> Vec<Value> {
    mock.take().into_iter().flat_map(|r| r["body"]["json"].as_array().unwrap().clone()).collect()
}

#[test]
fn startup_props_and_previous_session_summary_reach_aptabase() {
    let (mock, path) = setup("summary");
    let first = client(&mock);
    let props = json!({"device":"amd", "transcription_device":"cpu", "translation_engine":"DeepL_API",
                       "transcription_engine":"Whisper", "ui_language":"ja", "vr_overlay":"on"});
    first.init(true, "3.6.0", Some(&path), props.clone());
    first.record_startup(Duration::from_millis(492));
    first.record_message("mic", Some(60), Some(0));
    first.record_message("mic", Some(20), None);
    first.record_message("mic", None, Some(12));
    first.record_message("speaker", Some(81), None);
    first.record_message("ocr", Some(999), Some(10));
    for ms in 0..502 {
        first.record_message("chat", None, Some(ms));
    }
    first.shutdown();
    first.shutdown();
    let sent = events(&mock);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["eventName"], "app_started");
    assert_eq!(sent[0]["props"], props);
    let summary = json!({
        "mic_count": 3, "mic_translated": 2, "mic_translate_ms_p50": 6.0, "mic_asr_ms_p50": 40.0,
        "speaker_count": 1, "speaker_translated": 0, "speaker_asr_ms_p50": 81.0,
        "ocr_count": 1, "ocr_translated": 1, "ocr_translate_ms_p50": 10.0,
        "chat_count": 502, "chat_translated": 502, "chat_translate_ms_p50": 251.5,
        "startup_ms": 492, "session_minutes": 0,
    });
    assert_eq!(read_state(&path)["pending_summary"], summary);
    let next = client(&mock);
    next.init(true, "3.6.0", Some(&path), props.clone());
    next.init(true, "3.6.0", Some(&path), props);
    let state = read_state(&path);
    assert!(state.get("pending_summary").is_none());
    assert_eq!(state["running"], true);
    next.shutdown();
    let sent = events(&mock);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["eventName"], "session_summary");
    assert_eq!(sent[0]["props"], summary);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn disabling_discards_active_and_pending_usage() {
    let (mock, path) = setup("disable");
    let t = client(&mock);
    t.init(false, "3.6.0", Some(&path), Value::Null);
    t.record_message("chat", None, Some(500));
    t.track_error("INIT_FAILED");
    t.track_panic(None);
    t.shutdown();
    assert!(!path.exists());

    t.init(true, "3.6.0", Some(&path), json!({}));
    t.record_message("chat", None, Some(500));
    t.init(false, "3.6.0", Some(&path), Value::Null);
    let disabled = read_state(&path);
    t.record_message("mic", Some(50), None);
    t.track_error("INIT_FAILED");
    t.shutdown();
    assert_eq!(read_state(&path), disabled);
    assert!(disabled.get("pending_summary").is_none());
    assert_ne!(disabled["running"], true);
    assert!(events(&mock).is_empty());

    t.init(true, "3.6.0", Some(&path), json!({}));
    t.shutdown();
    assert_eq!(read_state(&path)["pending_summary"]["chat_count"], 0);
    let next = client(&mock);
    next.init(false, "3.6.0", Some(&path), Value::Null);
    assert!(read_state(&path).get("pending_summary").is_none());
    next.init(true, "3.6.0", Some(&path), json!({}));
    next.shutdown();
    assert!(events(&mock).is_empty());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn unclean_exit_and_panic_are_daily_and_only_send_the_source_basename() {
    let (mock, path) = setup("stability");
    std::fs::write(&path, json!({"running":true, "last_app_started_date":today(),
        "pending_summary":{"chat_count":1, "private":"unexpected"}}).to_string()).unwrap();
    for run in 0..2 {
        let t = client(&mock);
        t.init(true, "3.6.0", Some(&path), json!({}));
        for _ in 0..10 {
            t.track_panic(Some((r"C:\Users\private\.cargo/registry/src/lib.rs", 84)));
            std::thread::yield_now();
        }
        t.shutdown();
        let mut state = read_state(&path);
        assert_eq!(state["running"], false);
        let sent = events(&mock);
        if run == 0 {
            assert_eq!(sent.len(), 2);
            assert!(sent.iter().all(|e| e["eventName"] == "error"));
            assert_eq!(sent[0]["props"], json!({"error_code":"UNCLEAN_EXIT"}));
            assert_eq!(sent[1]["props"], json!({"error_code":"PANIC", "location":"lib.rs:84"}));
            state["running"] = json!(true);
            std::fs::write(&path, state.to_string()).unwrap();
        } else {
            assert_eq!(sent.len(), 1);
            assert_eq!(sent[0]["eventName"], "session_summary");
        }
    }
    std::fs::remove_file(path).unwrap();
}
