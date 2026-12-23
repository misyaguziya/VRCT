//! The selected translation and Whisper models at start-up: downloaded when they are not on the PC.
//! The main UI opens after that. Only a failed download asks the user: once more, or open without.
use super::features::{download_weight, gguf_model_ok, whisper_weight_ok};
use super::llama::license_accepted;
use super::App;
use crate::ipc::{self, Reply};
use crate::platform;
use crate::weights::{self, CatalogModel, Outcome};
use anyhow::Result;
use serde_json::{json, Value};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

#[derive(Clone, Copy, Default, PartialEq)]
enum State {
    #[default]
    Working,
    /// a download failed: waiting for the user
    Asking,
    Retry,
    Open,
    /// VRCT is closing
    Closed,
}

#[derive(Default)]
pub struct StartupModels {
    state: Mutex<State>,
    changed: Condvar,
}

impl StartupModels {
    /// Only an answer to the question counts: a second press while downloading does nothing.
    fn answer(&self, answer: State) {
        let mut state = self.state.lock().unwrap();
        if *state == State::Asking {
            *state = answer;
            self.changed.notify_all();
        }
    }

    pub(super) fn close(&self) {
        *self.state.lock().unwrap() = State::Closed;
        self.changed.notify_all();
    }

    fn closed(&self) -> bool {
        *self.state.lock().unwrap() == State::Closed
    }

    fn ask(&self, failures: &Value) -> State {
        let mut state = self.state.lock().unwrap();
        if *state != State::Closed {
            *state = State::Asking;
            ipc::print_response(200, Some("/run/startup_download_failed"), failures);
        }
        let mut state = self.changed.wait_while(state, |s| *s == State::Asking).unwrap();
        let answer = *state;
        if answer != State::Closed {
            *state = State::Working;
        }
        answer
    }
}

pub fn retry_startup_download(app: &App, _: Option<Value>) -> Result<Reply> {
    app.model.startup_models.answer(State::Retry);
    Ok(Reply::ok(true))
}

/// Not saved: the next start tries to download again.
pub fn open_without_models(app: &App, _: Option<Value>) -> Result<Reply> {
    app.model.startup_models.answer(State::Open);
    Ok(Reply::ok(true))
}

/// The selected models that are not on the PC (not a PLaMo whose license is not accepted)
fn missing(app: &App) -> Vec<&'static CatalogModel> {
    ["SELECTED_LLAMA_MODEL", "WHISPER_WEIGHT_TYPE"].iter()
        .filter_map(|setting| weights::model(&app.config.get_str(setting)))
        .filter(|m| license_accepted(app, m) && !installed(app, m))
        .collect()
}

fn installed(app: &App, m: &CatalogModel) -> bool {
    if m.family.kind() == "whisper" { whisper_weight_ok(app, &m.id) } else { gguf_model_ok(app, m) }
}

/// false: VRCT is closing
pub(super) fn prepare(app: &App) -> bool {
    prepare_with(app, &|| platform::free_space(&app.config.env().path_local), &|m| download_weight(app, m.family.kind(), &m.id, true))
}

/// The free space the downloads of all these models take together
fn space_needed(app: &App, models: &[&CatalogModel]) -> u64 {
    models.iter().map(|m| weights::bytes_left(&app.config.env().path_local, m)).sum::<u64>() + weights::DISK_MARGIN
}

fn prepare_with(app: &App, free_space: &dyn Fn() -> Option<u64>, download: &(dyn Fn(&'static CatalogModel) -> Outcome + Sync)) -> bool {
    let startup = &app.model.startup_models;
    loop {
        let missing = missing(app);
        if missing.is_empty() || startup.closed() {
            return !startup.closed();
        }
        let get = |m: &'static CatalogModel| {
            let outcome = download(m);
            // a download that a request started before this one goes on by itself
            while app.model.downloads.lock().unwrap().contains_key(&m.id) && !startup.closed() {
                std::thread::sleep(Duration::from_millis(200));
            }
            outcome
        };
        // checked for all of them at once: each download only knows its own size
        let outcomes: Vec<Outcome> = if free_space().is_some_and(|free| free < space_needed(app, &missing)) {
            missing.iter().map(|_| Outcome::Failed("disk_space")).collect()
        } else {
            std::thread::scope(|scope| {
                let running: Vec<_> = missing.iter().map(|m| scope.spawn(move || get(m))).collect();
                running.into_iter().map(|r| r.join().unwrap_or(Outcome::Failed("download"))).collect()
            })
        };
        if startup.closed() {
            return false;
        }
        let failed: Vec<_> = missing.into_iter().zip(outcomes).filter(|(m, _)| !installed(app, m)).collect();
        // what a retry needs: enough for every model still missing
        let size = space_needed(app, &failed.iter().map(|(m, _)| *m).collect::<Vec<_>>());
        let failures: Vec<Value> = failed.into_iter().map(|(m, outcome)| {
            let reason = match outcome {
                Outcome::Failed(reason) => reason,
                Outcome::Cancelled => "network",
                Outcome::Done => "download",
            };
            json!({"weight_type": m.id, "kind": m.family.kind(), "reason": reason, "size": size})
        }).collect();
        if failures.is_empty() {
            return true;
        }
        match startup.ask(&json!(failures)) {
            State::Open => return true,
            State::Closed => return false,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{init, test_app_with, test_server};
    use crate::net::Http;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{mpsc, Arc};
    use std::time::Instant;

    const NLLB: &str = "nllb-200-distilled-600m-q4_k_m";
    const PLAMO: &str = "plamo-3-translate-0.8b";

    /// A new profile, as main.rs makes it
    fn new_profile(http: Http) -> Arc<App> {
        let app = test_app_with(9, http);
        app.config.load();
        app
    }

    /// A stand-in file with the marker of a verified download
    fn install(app: &App, m: &CatalogModel) {
        let dir = m.dir(&app.config.env().path_local);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(&m.weights.files[0].path), b"GGUF").unwrap();
        weights::write_marker_for_test(&dir, m);
        assert!(installed(app, m), "{}", m.id);
    }

    fn wait_for(what: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !what() {
            assert!(Instant::now() < end, "timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn asking(app: &App) -> bool {
        *app.model.startup_models.state.lock().unwrap() == State::Asking
    }

    /// `prepare_with` on its own thread: its answer and what it pushed
    fn start(app: &Arc<App>, download: impl Fn(&App, &'static CatalogModel) -> Outcome + Send + Sync + 'static)
             -> mpsc::Receiver<(bool, Vec<Value>)> {
        start_with(app, || None, download)
    }

    fn start_with(app: &Arc<App>, free_space: impl Fn() -> Option<u64> + Send + 'static,
                  download: impl Fn(&App, &'static CatalogModel) -> Outcome + Send + Sync + 'static)
                  -> mpsc::Receiver<(bool, Vec<Value>)> {
        let (app, (tx, rx)) = (app.clone(), mpsc::channel());
        std::thread::spawn(move || {
            let opened = prepare_with(&app, &free_space, &|m| download(&app, m));
            let failed = ipc::take_printed().into_iter().filter(|p| p["endpoint"] == "/run/startup_download_failed")
                .map(|p| p["result"].clone()).collect();
            let _ = tx.send((opened, failed));
        });
        rx
    }

    fn end(rx: &mpsc::Receiver<(bool, Vec<Value>)>) -> (bool, Vec<Value>) {
        rx.recv_timeout(Duration::from_secs(10)).unwrap()
    }

    #[test]
    fn a_new_profile_gets_nllb_and_whisper_base_at_the_same_time_and_opens_without_a_question() {
        let app = new_profile(Http::new().unwrap());
        let both = std::sync::Barrier::new(2);
        let requested = Arc::new(Mutex::new(vec![]));
        let ids = requested.clone();
        let (opened, failed) = end(&start(&app, move |app, m| {
            both.wait(); // passes only when the two run together
            ids.lock().unwrap().push(m.id.clone());
            install(app, m);
            Outcome::Done
        }));
        assert!(opened && failed.is_empty());
        requested.lock().unwrap().sort();
        assert_eq!(*requested.lock().unwrap(), ["base", NLLB]);
        // the next start: nothing to get
        assert!(prepare_with(&app, &|| None, &|m| panic!("{} requested", m.id)));
    }

    #[test]
    fn installed_models_open_with_no_request() {
        let requests = Arc::new(AtomicUsize::new(0));
        let count = requests.clone();
        let root = test_server(move |_| { count.fetch_add(1, Ordering::SeqCst); (404, vec![]) });
        let app = new_profile(Http::redirected(&root).unwrap());
        for id in [NLLB, "base"] {
            install(&app, weights::model(id).unwrap());
        }
        assert!(prepare(&app));
        assert_eq!(requests.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_failure_waits_for_the_other_download_then_retry_gets_only_the_missing_one() {
        let app = new_profile(Http::new().unwrap());
        let (release, gate) = mpsc::channel::<()>();
        let (gate, calls) = (Mutex::new(gate), Arc::new(Mutex::new(vec![])));
        let seen = calls.clone();
        let rx = start(&app, move |app, m| {
            seen.lock().unwrap().push(m.id.clone());
            if m.id == NLLB && seen.lock().unwrap().iter().filter(|id| *id == NLLB).count() == 1 {
                return Outcome::Failed("disk_space");
            }
            if m.id == "base" {
                gate.lock().unwrap().recv().unwrap();
            }
            install(app, m);
            Outcome::Done
        });
        wait_for(|| calls.lock().unwrap().len() == 2);
        std::thread::sleep(Duration::from_millis(50));
        assert!(!asking(&app), "asked while Whisper was still downloading");
        // no question yet: an early press is not kept for later
        retry_startup_download(&app, None).unwrap();
        release.send(()).unwrap();
        wait_for(|| asking(&app));
        for _ in 0..3 {
            retry_startup_download(&app, None).unwrap();
        }
        let (opened, failed) = end(&rx);
        assert!(opened);
        assert_eq!(failed, [json!([{"weight_type": NLLB, "kind": "llama", "reason": "disk_space",
                                    "size": weights::model(NLLB).unwrap().size() + weights::DISK_MARGIN}])]);
        assert_eq!(calls.lock().unwrap()[2..], [NLLB]);
    }

    /// Each fits alone, the two do not: nothing starts, and the space it asks for is enough
    #[test]
    fn the_space_is_checked_for_both_downloads_together() {
        use std::sync::atomic::AtomicU64;
        let app = new_profile(Http::new().unwrap());
        let [nllb, base] = [NLLB, "base"].map(|id| weights::model(id).unwrap());
        // 1 MiB of Whisper is already here
        let dir = base.dir(&app.config.env().path_local);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{}.part", base.weights.files[0].path)), vec![0; 1 << 20]).unwrap();
        let needed = nllb.size() + base.size() - (1 << 20) + weights::DISK_MARGIN;
        let (free, calls) = (Arc::new(AtomicU64::new(needed - 1)), Arc::new(AtomicUsize::new(0)));
        let (now, count) = (free.clone(), calls.clone());
        let rx = start_with(&app, move || Some(now.load(Ordering::SeqCst)), move |app, m| {
            count.fetch_add(1, Ordering::SeqCst);
            install(app, m);
            Outcome::Done
        });
        wait_for(|| asking(&app));
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        free.store(needed, Ordering::SeqCst);
        retry_startup_download(&app, None).unwrap();
        let (opened, failed) = end(&rx);
        assert!(opened);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(failed, [json!([
            {"weight_type": NLLB, "kind": "llama", "reason": "disk_space", "size": needed},
            {"weight_type": "base", "kind": "whisper", "reason": "disk_space", "size": needed},
        ])]);
    }

    #[test]
    fn opening_without_the_models_is_not_remembered() {
        let app = new_profile(Http::new().unwrap());
        let calls = Arc::new(AtomicUsize::new(0));
        for start_no in 1..=2 {
            let count = calls.clone();
            let rx = start(&app, move |_, _| { count.fetch_add(1, Ordering::SeqCst); Outcome::Failed("network") });
            wait_for(|| asking(&app));
            open_without_models(&app, None).unwrap();
            let (opened, failed) = end(&rx);
            assert!(opened);
            assert_eq!(failed[0].as_array().unwrap().len(), 2);
            assert_eq!(calls.load(Ordering::SeqCst), 2 * start_no);
        }
    }

    #[test]
    fn closing_ends_the_wait_for_the_user_and_the_start() {
        let app = new_profile(Http::new().unwrap());
        let rx = start(&app, |_, _| Outcome::Failed("network"));
        wait_for(|| asking(&app));
        // (the services' stops, waited for up to 5 s each, come after it)
        let closing = app.clone();
        let shutdown = std::thread::spawn(move || init::shutdown(&closing, None).unwrap());
        assert!(!rx.recv_timeout(Duration::from_secs(3)).unwrap().0);
        shutdown.join().unwrap();
        assert!(!prepare_with(&app, &|| None, &|m| panic!("{} requested", m.id)));
    }

    #[test]
    fn an_unaccepted_plamo_is_not_downloaded_and_does_not_hold_the_start() {
        let app = new_profile(Http::new().unwrap());
        app.config.set("SELECTED_LLAMA_MODEL", json!(PLAMO)).unwrap();
        let (opened, failed) = end(&start(&app, |app, m| {
            assert_eq!(m.id, "base");
            install(app, m);
            Outcome::Done
        }));
        assert!(opened && failed.is_empty());
        assert_eq!(app.config.get_str("SELECTED_LLAMA_MODEL"), PLAMO);
        app.config.set("PLAMO_LICENSE_ACCEPTED", json!(true)).unwrap();
        assert_eq!(missing(&app).iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), [PLAMO]);
    }

    /// The selected engines do not matter, a speech.cpp model is never downloaded here
    #[test]
    fn cloud_and_speech_users_get_the_two_selected_models_too() {
        let app = new_profile(Http::new().unwrap());
        app.config.set("SELECTED_LLAMA_MODEL", json!("hy-mt3-1.8b")).unwrap();
        app.config.set("WHISPER_WEIGHT_TYPE", json!("small")).unwrap();
        for setting in ["MIC_TRANSCRIPTION_ENGINE", "SPEAKER_TRANSCRIPTION_ENGINE"] {
            app.config.set(setting, json!("Google")).unwrap();
        }
        assert_eq!(missing(&app).iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["hy-mt3-1.8b", "small"]);
    }

    #[test]
    fn a_profile_of_an_older_version_gets_its_migrated_models() {
        for (saved, expected) in [
            (json!({"CTRANSLATE2_WEIGHT_TYPE": "nllb-200-distilled-600M-ct2-int8", "WHISPER_WEIGHT_TYPE": "small"}), [NLLB, "small"]),
            (json!({"SELECTED_LLAMA_MODEL": "hy-mt3-1.8b"}), ["hy-mt3-1.8b", "base"]),
            (json!({"WHISPER_WEIGHT_TYPE": "large-v1"}), [NLLB, "large-v3"]),
            (json!({"WHISPER_WEIGHT_TYPE": "large-v2"}), [NLLB, "large-v3"]),
        ] {
            let app = test_app_with(9, Http::new().unwrap());
            std::fs::write(app.config.env().path_local.join("config.json"), saved.to_string()).unwrap();
            app.config.load();
            assert_eq!(missing(&app).iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), expected);
        }
    }

    /// The real download against a local server: refused by the source, then no server at all
    #[test]
    fn the_reasons_of_a_failed_start_come_from_the_model_source() {
        let root = test_server(|_| (404, vec![]));
        let app = new_profile(Http::redirected(&root).unwrap());
        let rx = start(&app, |app, m| download_weight(app, m.family.kind(), &m.id, true));
        wait_for(|| asking(&app));
        open_without_models(&app, None).unwrap();
        let (_, failed) = end(&rx);
        assert_eq!(failed[0].as_array().unwrap().len(), 2);
        assert!(failed[0].as_array().unwrap().iter().all(|f| f["reason"] == "not_found"), "{failed:?}");
    }
}
