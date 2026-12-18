//! Telemetry against the Python backend (native/testdata/telemetry/telemetry.json, written by
//! native/reference/export_telemetry.py): the state file after each app run, and the events sent
//! (name and properties; Python sent them to Aptabase, Rust sends them to PostHog).
mod support;

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Arc;
use std::time::Duration;
use support::Mock;
use vrct_backend::telemetry::{today, Telemetry};

const OK: &[u8] = br#"{"results": {}}"#;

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

/// The events of one captured PostHog request as {eventName, props}, checking they are anonymous
fn posthog_events(record: &Value) -> Vec<Value> {
    let body = &record["body"]["json"];
    assert!(record["url"].as_str().unwrap().ends_with("/i/v1/analytics/events"), "{}", record["url"]);
    assert_eq!(record["headers"]["authorization"], "Bearer phc_test");
    body["batch"].as_array().unwrap().iter().map(|e| {
        assert_eq!(e["options"]["process_person_profile"], false, "{e}");
        assert!(e["uuid"].as_str().is_some_and(|u| u.len() == 36), "{e}");
        assert!(e["timestamp"].as_str().is_some_and(|t| t.ends_with('Z')), "{e}");
        assert!(uuid_like(e["distinct_id"].as_str().unwrap()), "{e}");
        let props = e["properties"].as_object().unwrap();
        // Exactly these PostHog properties: anything new the SDK starts adding must be looked at.
        let mut ours: Vec<&str> = props.keys().map(String::as_str).filter(|k| k.starts_with('$')).collect();
        ours.sort();
        assert_eq!(ours, ["$app_version", "$lib", "$lib_version", "$lib_version__major",
                          "$lib_version__minor", "$lib_version__patch", "$os", "$os_version"], "{e}");
        let own: serde_json::Map<String, Value> = props.iter().filter(|(k, _)| !k.starts_with('$'))
            .map(|(k, v)| (k.clone(), v.clone())).collect();
        json!({"eventName": e["event"], "props": own})
    }).collect()
}

fn uuid_like(s: &str) -> bool {
    s.len() == 36 && s.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

/// Drops the later launches of a day (app_started with first_today false), as the daily events
/// Python sent
fn first_of_day(events: Vec<Value>) -> Vec<Value> {
    events.into_iter().filter(|e| !(e["eventName"] == "app_started" && e["props"]["first_today"] == false)).collect()
}

const FLAGS: [&str; 4] = ["first_run", "first_today", "first_this_week", "first_this_month"];

/// The Python reference's Aptabase requests as {eventName, props}
fn aptabase_events(record: &Value) -> Vec<Value> {
    record["body"]["json"].as_array().unwrap().iter()
        .map(|e| json!({"eventName": e["eventName"], "props": e["props"]})).collect()
}

#[test]
fn telemetry_matches_python() {
    let data: Value = serde_json::from_slice(&std::fs::read(native().join("testdata/telemetry/telemetry.json")).unwrap()).unwrap();
    let status = Arc::new(AtomicU16::new(200));
    let s = status.clone();
    let mock = Mock::start(Box::new(move |_: &Value| {
        let status = s.load(Ordering::SeqCst);
        (status, vec![], if status == 200 { OK.to_vec() } else { br#"{"error": "server"}"#.to_vec() })
    }));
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
        let t = Telemetry::with_host(Some("phc_test".into()), &mock.root);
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
        file.as_object_mut().unwrap().remove("last_app_started_week");
        file.as_object_mut().unwrap().remove("last_app_started_month");
        let expected = step["state_file"].as_str().unwrap().replace("<today>", &today).replace("<yesterday>", &yesterday);
        if file != serde_json::from_str::<Value>(&expected).unwrap() {
            problems.push(format!("{label}: state file {file:?} != {}", step["state_file"]));
        }
        // Batches may split differently; compare the events delivered, in order.
        let rust: Vec<Value> = first_of_day(mock.take().iter().flat_map(posthog_events).collect()).into_iter()
            .filter(|e| e["eventName"] != "session_summary")
            .map(|mut e| {
                for flag in FLAGS {
                    e["props"].as_object_mut().unwrap().remove(flag);
                }
                e
            }).collect();
        let python: Vec<Value> = step["requests"].as_array().unwrap().iter().flat_map(aptabase_events).collect();
        if rust != python {
            problems.push(format!("{label}: events {rust:?} != {python:?}"));
        }
    }
    let _ = std::fs::remove_dir_all(&temp);
    for p in &problems {
        eprintln!("{p}");
    }
    assert!(problems.is_empty(), "{} problems", problems.len());
}

#[test]
fn no_key_sends_nothing_but_still_dedups() {
    let mock = Mock::start(Box::new(|_: &Value| (200, vec![], OK.to_vec())));
    let storage = std::env::temp_dir().join(format!("vrct-telemetry-nokey-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&storage);
    for key in [None, Some("A-SH-123".to_string()), Some("bad".to_string())] {
        let t = Telemetry::with_host(key, &mock.root);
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
    Telemetry::with_host(Some("phc_test".into()), &mock.root)
}

fn setup(label: &str) -> (Mock, PathBuf) {
    let mock = Mock::start(Box::new(|_| (200, vec![], OK.to_vec())));
    let path = std::env::temp_dir().join(format!("vrct-telemetry-{label}-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    (mock, path)
}

/// The events sent, without the later launches of the day
fn events(mock: &Mock) -> Vec<Value> {
    first_of_day(mock.take().iter().flat_map(posthog_events).collect())
}

#[test]
fn startup_props_and_previous_session_summary_reach_posthog() {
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
    first.record_keyboard_send();
    for ms in 0..502 {
        first.record_message("chat", None, Some(ms));
    }
    first.shutdown();
    first.shutdown();
    let sent = events(&mock);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["eventName"], "app_started");
    let mut with_flags = props.clone();
    for flag in FLAGS {
        with_flags[flag] = json!(true);
    }
    assert_eq!(sent[0]["props"], with_flags);
    let summary = json!({
        "mic_count": 3, "mic_translated": 2, "mic_translate_ms_p50": 6.0, "mic_asr_ms_p50": 40.0,
        "speaker_count": 1, "speaker_translated": 0, "speaker_asr_ms_p50": 81.0,
        "ocr_count": 1, "ocr_translated": 1, "ocr_translate_ms_p50": 10.0,
        "chat_count": 502, "chat_translated": 502, "chat_translate_ms_p50": 251.5,
        "startup_ms": 492, "session_minutes": 0, "keyboard_count": 1,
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

/// PostHog's per-event "retry" is resent with the same uuid; a rejected key is not resent.
#[test]
fn retry_results_are_resent_and_rejections_dropped() {
    let status = Arc::new(AtomicU16::new(200));
    let calls = Arc::new(AtomicU16::new(0));
    let (s, c) = (status.clone(), calls.clone());
    let mock = Mock::start(Box::new(move |request: &Value| {
        let first = c.fetch_add(1, Ordering::SeqCst) == 0;
        let results: serde_json::Map<String, Value> = request["body"]["json"]["batch"].as_array().into_iter().flatten()
            .map(|e| (e["uuid"].as_str().unwrap().to_string(),
                      json!({"result": if first && e["event"] == "error" { "retry" } else { "ok" }})))
            .collect();
        (s.load(Ordering::SeqCst), vec![], json!({"results": results}).to_string().into_bytes())
    }));
    let path = std::env::temp_dir().join(format!("vrct-telemetry-retry-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let t = Telemetry::with_host(Some("phc_test".into()), &mock.root);
    t.init(true, "3.6.0", Some(&path), json!({}));
    t.track_error("E2");
    std::thread::sleep(Duration::from_secs(11)); // FLUSH_INTERVAL: the first send, error asked to retry
    t.shutdown(); // the final flush resends it
    let sent = mock.take();
    assert_eq!(sent.len(), 2, "{sent:?}");
    let retried = &sent[1]["body"]["json"]["batch"];
    assert_eq!(retried.as_array().unwrap().len(), 1);
    assert_eq!(retried[0]["event"], "error");
    assert_eq!(retried[0]["uuid"], sent[0]["body"]["json"]["batch"][1]["uuid"]);

    status.store(401, Ordering::SeqCst);
    let t = Telemetry::with_host(Some("phc_test".into()), &mock.root);
    std::fs::remove_file(&path).unwrap();
    t.init(true, "3.6.0", Some(&path), json!({}));
    std::thread::sleep(Duration::from_secs(11));
    t.shutdown(); // nothing left to resend
    assert_eq!(mock.take().len(), 1);
    std::fs::remove_file(path).unwrap();
}

/// Each launch sends app_started; its flags count users per day / week / month and new users.
/// Error details: only the label fields are sent, and they are part of the daily dedup key.
#[test]
fn launch_flags_and_error_details() {
    let (mock, path) = setup("flags");
    let now = chrono::Local::now();
    let (week, month) = (now.format("%G-W%V").to_string(), now.format("%Y-%m").to_string());
    let launch = || {
        let t = client(&mock);
        t.init(true, "3.6.0", Some(&path), json!({}));
        t
    };
    let flags = |e: &Value| FLAGS.map(|f| e["props"][f].as_bool().unwrap());
    let t = launch();
    t.shutdown();
    let sent = mock.take().iter().flat_map(posthog_events).collect::<Vec<_>>();
    assert_eq!(flags(&sent[0]), [true; 4]);

    let mut state = read_state(&path);
    assert_eq!((&state["last_app_started_week"], &state["last_app_started_month"]), (&json!(week), &json!(month)));
    state["last_app_started_date"] = json!(yesterday());
    std::fs::write(&path, state.to_string()).unwrap();
    let t = launch();
    t.shutdown();
    let t = launch();
    let details = json!({"weight_type": "base", "reason": "network", "source": "huggingface",
                         "error": "C:/Users/private/file", "engine": "has/slash"});
    t.track_error_detail("WEIGHT_WHISPER_DOWNLOAD", &details);
    t.track_error_detail("WEIGHT_WHISPER_DOWNLOAD", &details);
    t.track_error_detail("WEIGHT_WHISPER_DOWNLOAD", &json!({"reason": "sha256"}));
    t.shutdown();
    let sent: Vec<Value> = mock.take().iter().flat_map(posthog_events).filter(|e| e["eventName"] != "session_summary").collect();
    let names: Vec<&str> = sent.iter().map(|e| e["eventName"].as_str().unwrap()).collect();
    assert_eq!(names, ["app_started", "app_started", "error", "error"]);
    assert_eq!(flags(&sent[0]), [false, true, false, false]);
    assert_eq!(flags(&sent[1]), [false; 4]);
    assert_eq!(sent[2]["props"], json!({"error_code": "WEIGHT_WHISPER_DOWNLOAD", "weight_type": "base",
                                        "reason": "network", "source": "huggingface"}));
    assert_eq!(sent[3]["props"], json!({"error_code": "WEIGHT_WHISPER_DOWNLOAD", "reason": "sha256"}));
    assert_eq!(read_state(&path)["errors_sent"][today()],
               json!(["WEIGHT_WHISPER_DOWNLOAD:network:huggingface:base", "WEIGHT_WHISPER_DOWNLOAD:sha256"]));
    std::fs::remove_file(path).unwrap();
}
