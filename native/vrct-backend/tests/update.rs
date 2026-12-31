//! Software updates against the Python backend (native/testdata/update/update.json, written by
//! native/reference/export_update.py): results, installer arguments, the written setup file,
//! requests, and packaging.version's comparisons.
mod support;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use support::{compare_requests, Mock};
use vrct_backend::net::Http;
use vrct_backend::update::{channel_for_version, is_version_supported, reset_releases_cache, Settings, Updater, Version};

/// The releases cache is process-wide: the tests that touch it run one at a time
static CACHE_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn native() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// export_update.make_setup
fn make_setup(size: usize) -> Vec<u8> {
    (0..size).map(|i| ((i * 7 + 3) % 251) as u8).collect()
}

#[test]
fn unpinned_410_repair_downloads_411_when_it_is_latest() {
    let setup = make_setup(2_000_001);
    let body = setup.clone();
    let sha = format!("{:x}", Sha256::digest(&setup));
    let mock = Mock::start(Box::new(move |request| {
        let url = request["url"].as_str().unwrap();
        let response = if url.ends_with("/releases/latest") {
            serde_json::to_vec(&json!({
                "name": "4.1.1",
                "tag_name": "v4.1.1",
                "assets": [{
                    "name": "VRCT_4.1.1_x64-setup.exe.sha256",
                    "browser_download_url": "https://github.com/misyaguziya/VRCT/releases/download/v4.1.1/VRCT_4.1.1_x64-setup.exe.sha256",
                }],
            })).unwrap()
        } else if url.ends_with("/v4.1.1/VRCT_4.1.1_x64-setup.exe.sha256") {
            sha.as_bytes().to_vec()
        } else if url == "https://huggingface.co/ms-software/VRCT/resolve/main/VRCT_setup.exe" {
            body.clone()
        } else {
            return (404, vec![], vec![]);
        };
        (200, vec![], response)
    }));
    let http = Http::redirected(&mock.root).unwrap();
    let dir = std::env::temp_dir().join(format!("vrct-update-410-repair-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let updater = Updater {
        http: &http,
        settings: Settings {
            channel: "stable".into(),
            version: "4.1.0".into(),
            ui_language: "en".into(),
            path_local: dir.clone(),
        },
        log: &|_| {},
    };
    let args = RefCell::new(vec![]);
    assert_eq!(updater.update("cpu", None, &|command, cwd| {
        assert_eq!(cwd, dir);
        assert_eq!(std::fs::read(cwd.join("VRCT_setup.exe")).unwrap(), setup);
        args.replace(command.to_vec());
    }), "launched");
    assert_eq!(args.into_inner(), ["VRCT_setup.exe", "/EDITION=cpu", "/UILANG=en", "/CHANNEL=stable"]);
    let requests = mock.take();
    let urls: Vec<_> = requests.iter().map(|request| request["url"].as_str().unwrap()).collect();
    assert_eq!(urls, [
        "https://api.github.com/repos/misyaguziya/VRCT/releases/latest",
        "https://github.com/misyaguziya/VRCT/releases/download/v4.1.1/VRCT_4.1.1_x64-setup.exe.sha256",
        "https://huggingface.co/ms-software/VRCT/resolve/main/VRCT_setup.exe",
    ]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn update_matches_python() {
    let _guard = CACHE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let data: Value = serde_json::from_slice(&std::fs::read(native().join("testdata/update/update.json")).unwrap()).unwrap();
    let setup = make_setup(data["setup_size"].as_u64().unwrap() as usize);
    let sha: String = Sha256::digest(&setup).iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(sha, data["setup_sha256"].as_str().unwrap());
    let releases = data["releases"].clone();
    let latest = releases[2].clone();
    let (setup_body, sha_body) = (setup.clone(), sha.clone());
    // export_update.responder
    let mock = Mock::start(Box::new(move |entry: &Value| {
        let url = entry["url"].as_str().unwrap();
        let text = |status, t: String| (status, vec![("content-type", "text/plain".to_string())], t.into_bytes());
        if url.ends_with("/releases/latest") {
            return (200, vec![], serde_json::to_vec(&latest).unwrap());
        }
        if url.ends_with("/releases") {
            return (200, vec![], serde_json::to_vec(&releases).unwrap());
        }
        if url.ends_with("ok.sha256") {
            return text(200, format!("{}  VRCT_setup.exe\n", sha_body.to_uppercase()));
        }
        if url.ends_with("beta2.sha256") {
            return text(200, sha_body.clone());
        }
        if url.ends_with("bad.sha256") {
            return text(200, "0".repeat(64));
        }
        if url.ends_with("broken.sha256") {
            return text(500, "error".into());
        }
        if url.ends_with("VRCT_setup.exe") {
            if url.contains("/v3.4.0/") || url.contains("/v3.6.1-rc.1/") {
                return text(404, "not found".into());
            }
            return (200, vec![("content-type", "application/octet-stream".into())], setup_body.clone());
        }
        (404, vec![], br#"{"error": "not found"}"#.to_vec())
    }));
    let http = Http::redirected(&mock.root).unwrap();
    let temp = std::env::temp_dir().join(format!("vrct-update-test-{}", std::process::id()));
    std::fs::create_dir_all(&temp).unwrap();
    let mut problems = vec![];
    for step in data["steps"].as_array().unwrap() {
        let label = step["step"].as_str().unwrap();
        let settings = Settings {
            channel: step["settings"]["SELECTED_RELEASE_CHANNEL"].as_str().unwrap().into(),
            version: step["settings"]["VERSION"].as_str().unwrap().into(),
            ui_language: "ja".into(),
            path_local: temp.clone(),
        };
        let _ = std::fs::remove_file(temp.join("VRCT_setup.exe"));
        let _ = std::fs::remove_file(temp.join("releases_cache.json"));
        reset_releases_cache(); // each step makes its own requests, as the Python ones did
        let updater = Updater { http: &http, settings, log: &|_| {} };
        let launched = RefCell::new(vec![]);
        let launch = |args: &[String], cwd: &Path| launched.borrow_mut().push(json!({"args": args, "cwd_is_local": cwd == temp.as_path()}));
        let result = if label.starts_with("check") {
            let (update, version) = updater.check_software_updated();
            json!({"is_update_available": update, "new_version": version})
        } else if label == "list releases" {
            json!(updater.list_available_releases().unwrap().into_iter().map(|r| json!({"tag": r.tag, "version": r.version,
                "is_prerelease": r.is_prerelease, "published_at": r.published_at})).collect::<Vec<_>>())
        } else {
            let mut words = label.split(' ').skip(1);
            let edition = words.next().unwrap();
            let target = words.nth(1).filter(|t| *t != "None");
            let r = updater.update(edition, target, &launch);
            if r == "launched" {
                launched.borrow_mut().push(json!("quit"));
            }
            json!(r)
        };
        if result != step["result"] {
            problems.push(format!("{label}: result {result} != {}", step["result"]));
        }
        if json!(*launched.borrow()) != step["launched"] {
            problems.push(format!("{label}: launched {:?} != {}", launched.borrow(), step["launched"]));
        }
        let written = std::fs::read(temp.join("VRCT_setup.exe")).is_ok_and(|b| b == setup);
        if json!(written) != step["setup_written"] {
            problems.push(format!("{label}: setup written {written} != {}", step["setup_written"]));
        }
        problems.extend(compare_requests(label, step["requests"].as_array().unwrap(), &mock.take()));
    }
    for case in data["compare"].as_array().unwrap() {
        let (a, b) = (case["a"].as_str().unwrap(), case["b"].as_str().unwrap());
        let got = match (Version::parse(a), Version::parse(b)) {
            (Some(x), Some(y)) => (json!(x > y), json!(x == y)),
            _ => (Value::Null, Value::Null),
        };
        if got != (case["gt"].clone(), case["eq"].clone()) {
            problems.push(format!("compare {a:?} {b:?}: {got:?} != {} {}", case["gt"], case["eq"]));
        }
    }
    for (v, expected) in data["supported"].as_object().unwrap() {
        if json!(is_version_supported(v)) != *expected {
            problems.push(format!("supported {v:?} != {expected}"));
        }
    }
    for (v, expected) in data["channel"].as_object().unwrap() {
        if channel_for_version(v) != expected.as_str().unwrap() {
            problems.push(format!("channel {v:?} != {expected}"));
        }
    }
    let _ = std::fs::remove_dir_all(&temp);
    eprintln!("{} steps, {} comparisons, problems {}", data["steps"].as_array().unwrap().len(),
              data["compare"].as_array().unwrap().len(), problems.len());
    for p in problems.iter().take(30) {
        eprintln!("{p}");
    }
    assert!(problems.is_empty(), "{} problems", problems.len());
}

/// master d2bdcf3c: the version picker starts at 3.6.0 (its betas are in: they sort below 3.6.0)
#[test]
fn versions_before_3_6_0_are_not_supported() {
    for v in ["3.6.0", "3.6.0-beta.1", "3.6.0-beta.10", "3.6.1", "3.7.0-beta.2", "3.10.0"] {
        assert!(is_version_supported(v), "{v}");
    }
    for v in ["3.5.1", "3.5.1-beta.1", "3.5.9", "3.4.3", "not a version"] {
        assert!(!is_version_supported(v), "{v}");
    }
}

fn beta_updater<'a>(http: &'a Http, dir: &Path) -> Updater<'a> {
    let settings = Settings { channel: "beta".into(), version: "3.6.0".into(), ui_language: "ja".into(), path_local: dir.to_path_buf() };
    Updater { http, settings, log: &|_| {} }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("vrct-update-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn releases_body() -> Vec<u8> {
    serde_json::to_vec(&json!([
        {"name": "3.6.1-beta.1", "tag_name": "v3.6.1-beta.1", "prerelease": true, "published_at": "2026-01-01T00:00:00Z"},
        {"name": "3.6.0", "tag_name": "v3.6.0", "prerelease": false, "published_at": "2025-12-01T00:00:00Z"},
    ])).unwrap()
}

#[test]
fn check_and_list_share_one_releases_request() {
    let _guard = CACHE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    reset_releases_cache();
    let body = releases_body();
    let mock = Mock::start(Box::new(move |_: &Value| (200, vec![], body.clone())));
    let http = Http::redirected(&mock.root).unwrap();
    let dir = scratch("share");
    let updater = beta_updater(&http, &dir);
    assert_eq!(updater.check_software_updated(), (true, Some(json!("3.6.1-beta.1"))));
    assert_eq!(updater.list_available_releases().unwrap().len(), 2);
    assert_eq!(mock.take().len(), 1);
    reset_releases_cache();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn failed_fetch_without_saved_list_is_not_empty() {
    let _guard = CACHE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    reset_releases_cache();
    let mock = Mock::start(Box::new(|_: &Value| (403, vec![("x-ratelimit-reset", "1700000000".to_string())], b"{}".to_vec())));
    let http = Http::redirected(&mock.root).unwrap();
    let dir = scratch("failed");
    let updater = beta_updater(&http, &dir);
    assert_eq!(updater.list_available_releases(), None);
    assert_eq!(updater.check_software_updated(), (false, Some(json!(""))));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn saved_list_is_used_when_the_fetch_fails() {
    let _guard = CACHE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    reset_releases_cache();
    let dir = scratch("saved");
    let body = releases_body();
    let ok = Mock::start(Box::new(move |_: &Value| (200, vec![], body.clone())));
    let http = Http::redirected(&ok.root).unwrap();
    assert_eq!(beta_updater(&http, &dir).list_available_releases().unwrap().len(), 2);
    assert!(dir.join("releases_cache.json").is_file());
    // the process forgets (a restart) and GitHub is rate limited
    reset_releases_cache();
    let limited = Mock::start(Box::new(|_: &Value| (403, vec![], b"{}".to_vec())));
    let http = Http::redirected(&limited.root).unwrap();
    let list = beta_updater(&http, &dir).list_available_releases().unwrap();
    assert_eq!(list.iter().map(|r| r.version.as_str()).collect::<Vec<_>>(), ["3.6.1-beta.1", "3.6.0"]);
    // a corrupt file is no fallback
    std::fs::write(dir.join("releases_cache.json"), b"{not json").unwrap();
    assert_eq!(beta_updater(&http, &dir).list_available_releases(), None);
    let _ = std::fs::remove_dir_all(&dir);
}
