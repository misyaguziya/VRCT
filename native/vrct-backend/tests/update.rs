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

#[test]
fn beta1_same_version_repair_requires_the_published_checksum_and_never_uses_main() {
    const RELEASE: &str = "https://api.github.com/repos/misyaguziya/VRCT/releases/tags/v4.1.0-beta.1";
    const CHECKSUM: &str = "https://github.com/misyaguziya/VRCT/releases/download/v4.1.0-beta.1/VRCT_4.1.0-beta.1_x64-setup.exe.sha256";
    const SETUP: &str = "https://huggingface.co/ms-software/VRCT-beta/resolve/v4.1.0-beta.1/VRCT_setup.exe";
    let setup = vec![b'N'; 1024 * 1024 + 1];
    let checksum = format!("{:x}", Sha256::digest(&setup));
    let dir = scratch("repair-410-beta1");
    let installer = dir.join("VRCT_setup.exe");
    for (case, expected, checksum_requests, setup_requests) in [
        ("published prerelease", "launched", 1, 1),
        ("explicit same version", "launched", 1, 1),
        ("missing release", "verify_failed", 0, 0),
        ("wrong ref", "verify_failed", 0, 0),
        ("wrong release name", "verify_failed", 0, 0),
        ("draft missing", "verify_failed", 0, 0),
        ("draft null", "verify_failed", 0, 0),
        ("draft string", "verify_failed", 0, 0),
        ("draft number", "verify_failed", 0, 0),
        ("draft true", "verify_failed", 0, 0),
        ("prerelease missing", "verify_failed", 0, 0),
        ("prerelease null", "verify_failed", 0, 0),
        ("prerelease string", "verify_failed", 0, 0),
        ("prerelease number", "verify_failed", 0, 0),
        ("prerelease false", "verify_failed", 0, 0),
        ("missing checksum", "verify_failed", 0, 0),
        ("wrong checksum asset", "verify_failed", 0, 0),
        ("wrong checksum URL", "verify_failed", 0, 0),
        ("invalid checksum", "verify_failed", 3, 0),
        ("unavailable checksum", "verify_failed", 3, 0),
        ("wrong setup bytes", "verify_failed", 1, 1),
        ("unavailable setup", "download_failed", 1, 5),
    ] {
        let _ = std::fs::remove_file(&installer);
        let setup_body = setup.clone();
        let sha_body = checksum.clone();
        let mock = Mock::start(Box::new(move |request| {
            let url = request["url"].as_str().unwrap();
            match url {
                RELEASE if case == "missing release" => (404, vec![], vec![]),
                RELEASE => {
                    let mut release = json!({
                        "name": "4.1.0-beta.1", "tag_name": "v4.1.0-beta.1", "draft": false, "prerelease": true,
                        "assets": [{"name": "VRCT_4.1.0-beta.1_x64-setup.exe.sha256", "browser_download_url": CHECKSUM}],
                    });
                    match case {
                        "wrong ref" => release["tag_name"] = json!("v4.0.0"),
                        "wrong release name" => release["name"] = json!("4.0.0-beta.5"),
                        "draft missing" => { release.as_object_mut().unwrap().remove("draft"); }
                        "draft null" => release["draft"] = Value::Null,
                        "draft string" => release["draft"] = json!("false"),
                        "draft number" => release["draft"] = json!(0),
                        "draft true" => release["draft"] = json!(true),
                        "prerelease missing" => { release.as_object_mut().unwrap().remove("prerelease"); }
                        "prerelease null" => release["prerelease"] = Value::Null,
                        "prerelease string" => release["prerelease"] = json!("true"),
                        "prerelease number" => release["prerelease"] = json!(1),
                        "prerelease false" => release["prerelease"] = json!(false),
                        "missing checksum" => release["assets"] = json!([]),
                        "wrong checksum asset" => release["assets"][0]["name"] = json!("other.exe.sha256"),
                        "wrong checksum URL" => release["assets"][0]["browser_download_url"] = json!("https://example.invalid/other.sha256"),
                        _ => {}
                    }
                    (200, vec![], serde_json::to_vec(&release).unwrap())
                }
                CHECKSUM if case == "unavailable checksum" => (503, vec![], vec![]),
                CHECKSUM if case == "invalid checksum" => (200, vec![], vec![b'z'; 64]),
                CHECKSUM => (200, vec![], sha_body.as_bytes().to_vec()),
                SETUP if case == "wrong setup bytes" => (200, vec![], vec![b'O'; setup_body.len()]),
                SETUP if case == "unavailable setup" => (404, vec![], vec![]),
                SETUP => (200, vec![], setup_body.clone()),
                _ => (404, vec![], vec![]),
            }
        }));
        let http = Http::redirected(&mock.root).unwrap();
        let settings = Settings {
            channel: "beta".into(), version: "4.1.0-beta.1".into(), ui_language: "ja".into(),
            path_local: dir.clone(),
        };
        let updater = Updater { http: &http, settings, log: &|_| {} };
        let launched = RefCell::new(vec![]);
        let target = (case == "explicit same version").then_some("4.1.0-beta.1");
        let status = updater.update("cpu", target, &|args, cwd| {
            assert_eq!(cwd, dir.as_path());
            launched.borrow_mut().push(args.to_vec());
        });
        assert_eq!(status, expected, "{case}");
        if expected == "launched" {
            assert_eq!(*launched.borrow(), vec![vec![
                "VRCT_setup.exe", "/EDITION=cpu", "/UILANG=ja", "/CHANNEL=beta", "/VERSION=4.1.0-beta.1",
            ]], "{case}");
            assert_eq!(std::fs::read(&installer).unwrap(), setup);
        } else {
            assert!(launched.borrow().is_empty() && !installer.exists(), "{case}");
        }
        let requests = mock.take();
        let urls: Vec<&str> = requests.iter().map(|request| request["url"].as_str().unwrap()).collect();
        let mut expected_urls = vec![RELEASE];
        expected_urls.extend(std::iter::repeat_n(CHECKSUM, checksum_requests));
        expected_urls.extend(std::iter::repeat_n(SETUP, setup_requests));
        assert_eq!(urls, expected_urls, "{case}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn beta1_fixed_repair_keeps_other_beta_install_paths() {
    let _guard = CACHE_TESTS.lock().unwrap_or_else(|error| error.into_inner());
    const OLD: &str = "4.0.0-beta.5";
    const NEW: &str = "4.1.0-beta.1";
    const RELEASES: &str = "https://api.github.com/repos/misyaguziya/VRCT/releases";
    const CHECKSUM: &str = "https://github.com/misyaguziya/VRCT/releases/download/mock.sha256";
    let dir = scratch("repair-410-beta1-other");
    let installer = dir.join("VRCT_setup.exe");
    let setup = vec![b'M'; 1024 * 1024 + 1];
    let checksum = format!("{:x}", Sha256::digest(&setup));

    for (installed, target) in [(OLD, None), (NEW, Some(OLD)), (OLD, Some(NEW))] {
        reset_releases_cache();
        let release_version = target.unwrap_or(OLD);
        let release = json!({
            "name": release_version, "tag_name": format!("v{release_version}"),
            "draft": false, "prerelease": true,
            "assets": [{"name": "mock.sha256", "browser_download_url": CHECKSUM}],
        });
        let revision = target.map_or_else(|| "main".into(), |version| format!("v{version}"));
        let url = format!("https://huggingface.co/ms-software/VRCT-beta/resolve/{revision}/VRCT_setup.exe");
        let wanted_url = url.clone();
        let setup_body = setup.clone();
        let digest_body = checksum.clone();
        let mock = Mock::start(Box::new(move |request| {
            let link = request["url"].as_str().unwrap();
            match link {
                RELEASES => (200, vec![], serde_json::to_vec(&json!([release])).unwrap()),
                CHECKSUM => (200, vec![], digest_body.as_bytes().to_vec()),
                _ if link == wanted_url => (200, vec![], setup_body.clone()),
                _ => (404, vec![], vec![]),
            }
        }));
        let http = Http::redirected(&mock.root).unwrap();
        let settings = Settings {
            channel: "beta".into(), version: installed.into(), ui_language: "ja".into(),
            path_local: dir.clone(),
        };
        let updater = Updater { http: &http, settings, log: &|_| {} };
        let launch_args = RefCell::new(vec![]);
        let result = updater.update("cpu", target, &|args, _| launch_args.borrow_mut().push(args.to_vec()));
        assert_eq!(result, "launched", "installed={installed} target={target:?}");
        let mut expected = vec!["VRCT_setup.exe".into(), "/EDITION=cpu".into(), "/UILANG=ja".into(), "/CHANNEL=beta".into()];
        if let Some(version) = target {
            expected.push(format!("/VERSION={version}"));
        }
        assert_eq!(*launch_args.borrow(), vec![expected]);
        assert_eq!(std::fs::read(&installer).unwrap(), setup);
        let requests = mock.take();
        let urls: Vec<&str> = requests.iter().map(|request| request["url"].as_str().unwrap()).collect();
        assert_eq!(urls, [RELEASES, CHECKSUM, url.as_str()]);
    }
    reset_releases_cache();
    std::fs::remove_dir_all(&dir).unwrap();
}
