//! The selected translation and Whisper models at start-up: downloaded when they are not on the PC.
//! The main UI opens after that. A failed download asks the user: once more, or open without. Downloads
//! that take longer than `OPEN_AFTER` go on in the background when the user opens without them.
use super::features::{download_weight, gguf_model_ok, set_installed, whisper_weight_ok};
use super::llama::license_accepted;
use super::App;
use crate::ipc::{self, Reply};
use crate::platform;
use crate::weights::{self, CatalogModel, Outcome};
use anyhow::Result;
use serde_json::{json, Value};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// From the first download of a start until the user may open without waiting for the rest
const OPEN_AFTER: Duration = Duration::from_secs(5 * 60);

type Download = dyn Fn(&App, &'static CatalogModel) -> Outcome + Send + Sync;

#[derive(Clone, Copy, Default, PartialEq)]
enum State {
    #[default]
    Working,
    /// still downloading after `OPEN_AFTER`: the user may open, or go on waiting
    Slow,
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
    /// The failed downloads the user was not told of: the UI hides them until the main window opens
    /// (None: it is open, or its failure screen shows them)
    untold: Mutex<Option<Vec<(String, Value)>>>,
}

impl StartupModels {
    /// Only an answer to the question counts: a second press while downloading does nothing.
    fn answer(&self, answer: State) {
        let mut state = self.state.lock().unwrap();
        if *state == State::Asking || (*state == State::Slow && answer == State::Open) {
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

    /// Whether the downloads finished, else the user opened (or closed) VRCT before that
    fn wait(&self, finished: &dyn Fn() -> bool, open_from: Instant) -> bool {
        let mut state = self.state.lock().unwrap();
        loop {
            if matches!(*state, State::Open | State::Closed) {
                return false;
            }
            if finished() {
                return true;
            }
            let left = open_from.saturating_duration_since(Instant::now());
            if *state == State::Working && left.is_zero() {
                *state = State::Slow;
                ipc::print_response(200, Some("/run/startup_download_slow"), &json!(true));
            }
            state = match *state {
                State::Slow => self.changed.wait(state).unwrap(),
                _ => self.changed.wait_timeout(state, left).unwrap().0,
            };
        }
    }

    /// The models are here: the UI shows the rest of the start-up, not the offer to open without them.
    fn finish(&self) {
        let mut state = self.state.lock().unwrap();
        if *state == State::Slow {
            *state = State::Working;
            ipc::print_response(200, Some("/run/startup_download_slow"), &json!(false));
        }
    }

    /// A download ended with an error: told now, and once more when the UI opens if it hides it now
    pub(super) fn tell_failure(&self, app: &App, name: &str, reply: Reply) {
        let mut untold = self.untold.lock().unwrap();
        if let Some(untold) = untold.as_mut() {
            untold.push((name.into(), reply.result.clone()));
        }
        let _ = app.run(reply.status, name, reply.result);
    }

    /// `tell` while the main window is not being opened: its settings are then older or newer as a whole
    pub(super) fn tell_installed(&self, tell: impl FnOnce()) {
        let _opening = self.untold.lock().unwrap();
        tell();
    }

    fn ask(&self, failures: &Value) -> State {
        *self.untold.lock().unwrap() = None;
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
    selected(app).filter(|m| license_accepted(app, m) && !installed(app, m)).collect()
}

fn installed(app: &App, m: &CatalogModel) -> bool {
    if m.family.kind() == "whisper" { whisper_weight_ok(app, &m.id) } else { gguf_model_ok(app, m) }
}

/// false: VRCT is closing
pub(super) fn prepare(app: &App) -> bool {
    prepare_with(app, OPEN_AFTER, &|| platform::free_space(&app.config.env().path_local),
                 Arc::new(|app, m| download_weight(app, m.family.kind(), &m.id, true)))
}

/// Opens the main window. A download may have ended while the start-up went on without it: the
/// settings follow its files, and its failure is told.
pub(super) fn open_main_window(app: &App, open: impl FnOnce()) {
    let mut untold = app.model.startup_models.untold.lock().unwrap();
    for m in selected(app).filter(|m| installed(app, m)) {
        set_installed(app, m);
    }
    open();
    for (name, result) in untold.take().into_iter().flatten() {
        let _ = app.run(400, &name, result);
    }
}

fn selected(app: &App) -> impl Iterator<Item = &'static CatalogModel> + '_ {
    ["SELECTED_LLAMA_MODEL", "WHISPER_WEIGHT_TYPE"].iter().filter_map(|setting| weights::model(&app.config.get_str(setting)))
}

/// The free space the downloads of all these models take together
fn space_needed(app: &App, models: &[&CatalogModel]) -> u64 {
    models.iter().map(|m| weights::bytes_left(&app.config.env().path_local, m)).sum::<u64>() + weights::DISK_MARGIN
}

/// Starts the downloads, each on its own thread: they go on when nobody waits for them any more
fn start_downloads(app: &App, models: &[&'static CatalogModel], download: &Arc<Download>) -> Arc<Mutex<Vec<Option<Outcome>>>> {
    let outcomes = Arc::new(Mutex::new(vec![None; models.len()]));
    for (i, &m) in models.iter().enumerate() {
        let (me, download, outcomes) = (app.me(), download.clone(), outcomes.clone());
        std::thread::spawn(move || {
            let Some(app) = me.upgrade() else { return };
            let startup = &app.model.startup_models;
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let outcome = download(&app, m);
                // a download that a request started before this one goes on by itself
                while app.model.downloads.lock().unwrap().contains_key(&m.id) && !startup.closed() {
                    std::thread::sleep(Duration::from_millis(200));
                }
                outcome
            }));
            outcomes.lock().unwrap()[i] = Some(outcome.unwrap_or(Outcome::Failed("download")));
            drop(startup.state.lock().unwrap()); // `wait` is not between its check and its sleep
            startup.changed.notify_all();
        });
    }
    outcomes
}

fn prepare_with(app: &App, open_after: Duration, free_space: &dyn Fn() -> Option<u64>, download: Arc<Download>) -> bool {
    let startup = &app.model.startup_models;
    let mut first_download = None;
    loop {
        let missing = missing(app);
        if missing.is_empty() || startup.closed() {
            return !startup.closed();
        }
        // checked for all of them at once: each download only knows its own size
        let outcomes: Vec<Outcome> = if free_space().is_some_and(|free| free < space_needed(app, &missing)) {
            missing.iter().map(|_| Outcome::Failed("disk_space")).collect()
        } else {
            // (a retry does not start the time again)
            let open_from = *first_download.get_or_insert_with(Instant::now) + open_after;
            *startup.untold.lock().unwrap() = Some(vec![]);
            let outcomes = start_downloads(app, &missing, &download);
            if !startup.wait(&|| outcomes.lock().unwrap().iter().all(Option::is_some), open_from) {
                return !startup.closed();
            }
            let outcomes = outcomes.lock().unwrap().iter().flatten().cloned().collect();
            outcomes
        };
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
            startup.finish();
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
    use std::sync::mpsc;

    const NLLB: &str = "nllb-200-distilled-600m-q4_k_m";
    const PLAMO: &str = "plamo-3-translate-0.8b";

    /// A new profile, as Backend::open makes it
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
        start_with(app, OPEN_AFTER, || None, download)
    }

    fn start_with(app: &Arc<App>, open_after: Duration, free_space: impl Fn() -> Option<u64> + Send + 'static,
                  download: impl Fn(&App, &'static CatalogModel) -> Outcome + Send + Sync + 'static)
                  -> mpsc::Receiver<(bool, Vec<Value>)> {
        let (app, (tx, rx), download) = (app.clone(), mpsc::channel(), Arc::new(download));
        std::thread::spawn(move || {
            let opened = prepare_with(&app, open_after, &free_space, download);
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
        assert!(prepare_with(&app, OPEN_AFTER, &|| None, Arc::new(|_, m| panic!("{} requested", m.id))));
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
        let rx = start_with(&app, OPEN_AFTER, move || Some(now.load(Ordering::SeqCst)), move |app, m| {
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
        assert!(!prepare_with(&app, OPEN_AFTER, &|| None, Arc::new(|_, m| panic!("{} requested", m.id))));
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

    const SOON: Duration = Duration::from_millis(100);

    fn state_is(app: &App, state: State) -> bool {
        *app.model.startup_models.state.lock().unwrap() == state
    }

    /// Downloads that go on until the returned sender is dropped, then end as `end` does
    fn held(end: impl Fn(&App, &'static CatalogModel) -> Outcome + Send + Sync + 'static)
            -> (mpsc::Sender<()>, Arc<AtomicUsize>, impl Fn(&App, &'static CatalogModel) -> Outcome + Send + Sync + 'static) {
        let ((release, gate), calls) = (mpsc::channel::<()>(), Arc::new(AtomicUsize::new(0)));
        let (gate, count) = (Mutex::new(gate), calls.clone());
        (release, calls, move |app: &App, m: &'static CatalogModel| {
            count.fetch_add(1, Ordering::SeqCst);
            let _ = gate.lock().unwrap().recv();
            end(app, m)
        })
    }

    fn arrive(app: &App, m: &'static CatalogModel) -> Outcome {
        install(app, m);
        crate::app::features::downloaded(app, m);
        Outcome::Done
    }

    #[test]
    fn the_user_may_open_without_waiting_after_five_minutes() {
        assert_eq!(OPEN_AFTER, Duration::from_secs(300));
    }

    #[test]
    fn before_that_time_an_open_request_does_nothing() {
        let app = new_profile(Http::new().unwrap());
        let (release, calls, download) = held(arrive);
        let rx = start(&app, download);
        wait_for(|| calls.load(Ordering::SeqCst) == 2);
        open_without_models(&app, None).unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err(), "opened");
        assert!(state_is(&app, State::Working));
        drop(release);
        assert!(end(&rx).0);
        assert!(missing(&app).is_empty());
    }

    #[test]
    fn a_user_who_goes_on_waiting_gets_the_models_or_the_failure_question() {
        for fails in [false, true] {
            let app = new_profile(Http::new().unwrap());
            let (release, _, download) = held(move |app, m| if fails { Outcome::Failed("network") } else { arrive(app, m) });
            let rx = start_with(&app, SOON, || None, download);
            wait_for(|| state_is(&app, State::Slow));
            retry_startup_download(&app, None).unwrap(); // no failure to retry
            assert!(state_is(&app, State::Slow));
            drop(release);
            if fails {
                wait_for(|| asking(&app));
                open_without_models(&app, None).unwrap();
            }
            let (opened, failed) = end(&rx);
            assert_eq!((opened, failed.len()), (true, fails as usize));
        }
    }

    /// The offer to open goes away when every model is here, not while one is still downloading. After a
    /// failure the question replaces it, and a retry brings it back.
    #[test]
    fn the_offer_to_open_ends_with_the_downloads() {
        for (open_after, fails, expected) in [(SOON, false, vec![true, false]), (SOON, true, vec![true, true, false]), (OPEN_AFTER, false, vec![])] {
            let app = new_profile(Http::new().unwrap());
            let ((release, gate), (tx, rx)) = (mpsc::channel::<()>(), mpsc::channel());
            let (gate, count, started) = (Mutex::new(gate), AtomicUsize::new(0), app.clone());
            std::thread::spawn(move || {
                let opened = prepare_with(&started, open_after, &|| None, Arc::new(move |app: &App, m: &'static CatalogModel| {
                    if m.id == NLLB {
                        let _ = gate.lock().unwrap().recv();
                        if fails && count.fetch_add(1, Ordering::SeqCst) == 0 {
                            return Outcome::Failed("network");
                        }
                    }
                    arrive(app, m)
                }));
                let told: Vec<Value> = ipc::take_printed().into_iter().filter(|p| p["endpoint"] == "/run/startup_download_slow").map(|p| p["result"].clone()).collect();
                let _ = tx.send((opened, told));
            });
            let slow = open_after == SOON;
            wait_for(|| missing(&app).len() == 1 && state_is(&app, if slow { State::Slow } else { State::Working }));
            std::thread::sleep(Duration::from_millis(50));
            assert!(!slow || state_is(&app, State::Slow), "NLLB is still downloading");
            release.send(()).unwrap();
            if fails {
                wait_for(|| asking(&app));
                retry_startup_download(&app, None).unwrap();
                wait_for(|| state_is(&app, State::Slow));
                release.send(()).unwrap();
            }
            assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), (true, json!(expected).as_array().unwrap().clone()));
        }
    }

    /// Opened once, however often it is pressed; the same downloads go on, and the models work when
    /// they are here. The engines' status is not the one found while they were missing.
    #[test]
    fn opening_keeps_the_downloads_and_their_models_work_without_a_restart() {
        use crate::app::pipeline::set_enable_translation;
        for turned_on_before in [true, false] {
            let app = new_profile(Http::new().unwrap());
            let (release, calls, download) = held(arrive);
            let rx = start_with(&app, SOON, || None, download);
            wait_for(|| state_is(&app, State::Slow));
            for _ in 0..3 {
                open_without_models(&app, None).unwrap();
            }
            assert_eq!(end(&rx), (true, vec![]));
            let whisper = weights::model("base").unwrap();
            app.config.put_item("SELECTABLE_TRANSCRIPTION_ENGINE_STATUS", "Whisper", json!(false));
            open_main_window(&app, || {});
            assert_eq!(app.config.get("SELECTABLE_LLAMA_WEIGHT_TYPE_DICT")[NLLB], false);
            assert_eq!(app.speech.serve(&app, whisper).err(), Some(Some("model_missing")));
            let state = || crate::app::llama::get_llama_server_state(&app, None).unwrap().result;
            if turned_on_before {
                set_enable_translation(&app, None).unwrap();
                assert_eq!(state()["reason"], "model_missing");
            }
            drop(release);
            wait_for(|| missing(&app).is_empty() && app.config.get("SELECTABLE_TRANSCRIPTION_ENGINE_STATUS")["Whisper"] == true);
            wait_for(|| app.config.get("SELECTABLE_LLAMA_WEIGHT_TYPE_DICT")[NLLB] == true);
            if !turned_on_before {
                assert_eq!(state()["state"], "stopped");
                set_enable_translation(&app, None).unwrap();
            }
            // (it has started: this PC's tests have no nllb-server to go on with)
            wait_for(|| matches!(state()["reason"].as_str(), None | Some("start_failed")) && state()["state"] != "stopped");
            assert_eq!(app.speech.serve(&app, whisper).err(), Some(None), "starting");
            assert_eq!(calls.load(Ordering::SeqCst), 2);
            app.speech.stop(&app);
            app.llama.shutdown(&app);
        }
    }

    #[test]
    fn a_side_that_falls_back_to_whisper_uses_it_once_it_is_here() {
        use crate::app::speech;
        let app = new_profile(Http::new().unwrap());
        // the speaker hears English, which Haas-ja does not know
        for (key, value) in [("SPEAKER_TRANSCRIPTION_ENGINE", "Whisper"), ("SPEAKER_SPEECH_MODEL", "haas-ja-v1.0"), ("TRANSCRIPTION_FALLBACK_ENGINE", "Whisper")] {
            app.config.set(key, json!(value)).unwrap();
        }
        speech::publish_routes(&app);
        let route = || app.speech.routes_told.lock().unwrap()["speaker"]["route"].clone();
        assert_eq!(route(), "none");
        arrive(&app, weights::model("base").unwrap());
        assert_eq!(route(), "fallback");
    }

    /// What ended before the main window opened: its settings are right and its failure is told once
    #[test]
    fn the_main_window_opens_with_what_ended_meanwhile() {
        let root = test_server(|_| (404, vec![]));
        let app = new_profile(Http::redirected(&root).unwrap());
        let (release, gate) = mpsc::channel::<()>();
        let gate = Mutex::new(gate);
        let rx = start_with(&app, SOON, || None, move |app, m| {
            if m.id == NLLB {
                let _ = gate.lock().unwrap().recv();
                return arrive(app, m);
            }
            download_weight(app, m.family.kind(), &m.id, true)
        });
        wait_for(|| state_is(&app, State::Slow));
        open_without_models(&app, None).unwrap();
        assert!(end(&rx).0);
        drop(release);
        wait_for(|| missing(&app).len() == 1);
        // the start-up had looked before the file came
        app.config.put_item("SELECTABLE_LLAMA_WEIGHT_TYPE_DICT", NLLB, json!(false));
        let told = |open: &dyn Fn()| {
            ipc::take_printed();
            open_main_window(&app, open);
            ipc::take_printed().into_iter().filter(|p| p["endpoint"] == "/run/error_whisper_weight").collect::<Vec<_>>()
        };
        let errors = told(&|| assert_eq!(app.config.get("SELECTABLE_LLAMA_WEIGHT_TYPE_DICT")[NLLB], true));
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!((&errors[0]["status"], &errors[0]["result"]["details"]["reason"]), (&json!(400), &json!("not_found")));
        assert!(told(&|| {}).is_empty());
        // the Models tab gets it again: a failure is told once, by the download
        assert_eq!(download_weight(&app, "whisper", "base", true), Outcome::Failed("not_found"));
        assert_eq!(ipc::take_printed().iter().filter(|p| p["endpoint"] == "/run/error_whisper_weight").count(), 1);
        assert!(told(&|| {}).is_empty());
    }

    #[test]
    fn a_retry_does_not_start_the_time_again() {
        let app = new_profile(Http::new().unwrap());
        let (release, calls, blocked) = held(arrive);
        let first = AtomicUsize::new(0);
        let rx = start_with(&app, Duration::from_secs(3), || None, move |app, m| {
            if first.fetch_add(1, Ordering::SeqCst) < 2 { Outcome::Failed("network") } else { blocked(app, m) }
        });
        wait_for(|| asking(&app));
        std::thread::sleep(Duration::from_secs(3));
        let retried = Instant::now();
        retry_startup_download(&app, None).unwrap();
        wait_for(|| state_is(&app, State::Slow));
        assert!(retried.elapsed() < Duration::from_secs(2), "{:?}", retried.elapsed());
        wait_for(|| calls.load(Ordering::SeqCst) == 2);
        open_without_models(&app, None).unwrap();
        assert!(end(&rx).0);
        drop(release);
    }

    #[test]
    fn a_model_chosen_meanwhile_stays_selected() {
        let app = new_profile(Http::new().unwrap());
        let (release, _, download) = held(arrive);
        let rx = start_with(&app, SOON, || None, download);
        wait_for(|| state_is(&app, State::Slow));
        open_without_models(&app, None).unwrap();
        assert!(end(&rx).0);
        crate::app::llama::set_selected_llama_model(&app, Some(json!("hy-mt3-1.8b"))).unwrap();
        crate::app::basic::set_whisper_weight_type(&app, Some(json!("small"))).unwrap();
        drop(release);
        wait_for(|| app.config.get("SELECTABLE_LLAMA_WEIGHT_TYPE_DICT")[NLLB] == true
                 && app.config.get("SELECTABLE_WHISPER_WEIGHT_TYPE_DICT")["base"] == true);
        assert_eq!(app.config.get_str("SELECTED_LLAMA_MODEL"), "hy-mt3-1.8b");
        assert_eq!(app.config.get_str("WHISPER_WEIGHT_TYPE"), "small");
        assert_eq!(app.config.get("SELECTABLE_TRANSCRIPTION_ENGINE_STATUS")["Whisper"], false);
    }

    /// A source that sends each model little by little: the Range header (or "") of every request
    fn slow_source() -> (String, Arc<Mutex<Vec<String>>>) {
        use std::io::{BufRead, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let root = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(vec![]));
        let seen = requests.clone();
        std::thread::spawn(move || {
            for mut socket in listener.incoming().flatten() {
                let seen = seen.clone();
                std::thread::spawn(move || {
                    let lines: Vec<String> = std::io::BufReader::new(socket.try_clone().unwrap()).lines().map_while(Result::ok).take_while(|l| !l.is_empty()).collect();
                    let range = lines.iter().find_map(|l| l.to_lowercase().strip_prefix("range: bytes=").map(String::from)).unwrap_or_default();
                    let path = lines[0].split(' ').nth(1).unwrap().to_string();
                    seen.lock().unwrap().push(range.clone());
                    let size = weights::catalog().iter().find(|m| path.ends_with(&m.weights.files[0].path)).unwrap().size();
                    let from: u64 = range.trim_end_matches('-').parse().unwrap_or(0);
                    let status = if from > 0 { format!("206 Partial Content\r\nContent-Range: bytes {from}-{}/{size}", size - 1) } else { "200 OK".into() };
                    let _ = write!(socket, "HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n", size - from);
                    while socket.write_all(&[0; 4096]).is_ok() {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                });
            }
        });
        (root, requests)
    }

    /// The real downloads: the same transfer goes on after the opening, a second request does not
    /// start another, a cancel ends it quietly, closing VRCT keeps the .part for the next start
    #[test]
    fn the_transfer_goes_on_in_the_background_until_it_is_cancelled_or_vrct_closes() {
        use crate::app::features::{cancel_weight_download, download_whisper_weight};
        let (root, requests) = slow_source();
        let app = new_profile(Http::redirected(&root).unwrap());
        let part = |id: &str| {
            let m = weights::model(id).unwrap();
            std::fs::metadata(m.dir(&app.config.env().path_local).join(format!("{}.part", m.weights.files[0].path))).map_or(0, |f| f.len())
        };
        let real = |app: &App, m: &'static CatalogModel| download_weight(app, m.family.kind(), &m.id, true);
        let rx = start_with(&app, SOON, || None, real);
        wait_for(|| state_is(&app, State::Slow) && part("base") > 0 && part(NLLB) > 0);
        open_without_models(&app, None).unwrap();
        assert!(end(&rx).0);
        open_main_window(&app, || {});
        let opened = part(NLLB);
        wait_for(|| part(NLLB) > opened);
        download_whisper_weight(&app, Some(json!("base"))).unwrap();
        assert_eq!(cancel_weight_download(&app, Some(json!("base"))).unwrap().result, true);
        wait_for(|| !app.model.downloads.lock().unwrap().contains_key("base"));
        assert!(state_is(&app, State::Open), "no question after the opening");
        assert_eq!(*requests.lock().unwrap(), ["", ""]);
        let closing = Instant::now();
        init::shutdown(&app, None).unwrap();
        wait_for(|| app.model.downloads.lock().unwrap().is_empty());
        assert!(closing.elapsed() < Duration::from_secs(10), "{:?}", closing.elapsed());
        let kept = [part(NLLB), part("base")];
        assert!(kept[0] > opened && kept[1] > 0);
        // the next start goes on from there
        let next = new_profile(Http::redirected(&root).unwrap());
        for id in [NLLB, "base"] {
            let m = weights::model(id).unwrap();
            let (from, to) = (m.dir(&app.config.env().path_local), m.dir(&next.config.env().path_local));
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::rename(from, to).unwrap();
        }
        let _rx = start_with(&next, SOON, || None, real);
        wait_for(|| requests.lock().unwrap().len() == 4);
        let mut ranges = requests.lock().unwrap()[2..].to_vec();
        let mut expected = kept.map(|n| format!("{n}-"));
        ranges.sort();
        expected.sort();
        assert_eq!(ranges, expected);
        init::shutdown(&next, None).unwrap();
    }

    /// A press just as the downloads end or fail: opened once, never stuck
    #[test]
    fn a_press_at_the_very_end_never_hangs() {
        for n in 0..60 {
            let app = new_profile(Http::new().unwrap());
            let (release, _, download) = held(move |app, m| if n % 2 == 0 { Outcome::Failed("network") } else { arrive(app, m) });
            let rx = start_with(&app, Duration::from_millis(5), || None, download);
            wait_for(|| state_is(&app, State::Slow));
            let pressing = app.clone();
            let press = std::thread::spawn(move || for _ in 0..20 { open_without_models(&pressing, None).unwrap(); });
            std::thread::sleep(Duration::from_micros(n * 20));
            drop(release);
            press.join().unwrap();
            // when the failure came first, its screen has the button too
            let opened = (0..200).find_map(|_| {
                let ended = rx.recv_timeout(Duration::from_millis(50)).ok();
                open_without_models(&app, None).unwrap();
                ended
            });
            assert!(opened.expect("stuck").0);
            assert!(rx.recv().is_err(), "opened twice");
        }
    }
}
