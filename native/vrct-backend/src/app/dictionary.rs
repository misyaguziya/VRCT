use super::App;
use crate::ipc::{self, Reply};
use crate::sudachi_dict::FULL;
use crate::translit::Transliterator;
use crate::weights::Outcome;
use anyhow::Result;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const ROMAJI: &str = "CONVERT_MESSAGE_TO_ROMAJI";
const HIRAGANA: &str = "CONVERT_MESSAGE_TO_HIRAGANA";
const ENDPOINT: &str = "/get/data/sudachi_dictionary";

pub struct State {
    phase: &'static str,
    percent: u64,
    romaji: bool,
    hiragana: bool,
    reason: Option<&'static str>,
    job: Option<Arc<AtomicBool>>,
}

impl Default for State {
    fn default() -> Self {
        Self { phase: "unavailable", percent: 0, romaji: false, hiragana: false, reason: None, job: None }
    }
}

impl State {
    fn snapshot(&self) -> Value {
        json!({"phase": self.phase, "percent": self.percent, "romaji": self.romaji,
               "hiragana": self.hiragana, "reason": self.reason})
    }

    fn publish(&self) {
        ipc::print_response(200, Some(ENDPOINT), &self.snapshot());
    }
}

fn open(app: &App, path: &std::path::Path) -> Result<Transliterator> {
    Transliterator::new(&app.model.resources.sudachi(), path)
}

/// Remember which options were affected so the startup message can name them.
pub(super) fn initialize(app: &App) {
    let mut state = app.model.dictionary.lock().unwrap();
    let local = &app.config.env().path_local;
    let resources = &app.model.resources.dir;
    state.romaji = app.config.get_bool(ROMAJI);
    state.hiragana = app.config.get_bool(HIRAGANA);
    let wanted = state.romaji || state.hiragana;
    if !wanted && FULL.cached(local).is_some() {
        state.phase = "ready";
        return;
    }
    if FULL.cached(local).is_some() || FULL.legacy(local, resources).is_some() {
        if let Ok(reader) = FULL.install(local, resources, None, &AtomicBool::new(false), &|_, _| {}, |p| open(app, p)) {
            state.phase = "ready";
            if wanted { *app.model.transliterator.lock().unwrap() = Some(reader); }
            return;
        }
    }
    state.phase = if wanted { "missing" } else { "unavailable" };
}

pub fn get_sudachi_dictionary(app: &App, _: Option<Value>) -> Result<Reply> {
    Ok(Reply::ok(app.model.dictionary.lock().unwrap().snapshot()))
}

fn effective(app: &App, name: &str) -> bool {
    app.config.get_bool(name) && app.model.transliterator.lock().unwrap().is_some()
}

pub fn get_convert_message_to_romaji(app: &App, _: Option<Value>) -> Result<Reply> {
    Ok(Reply::ok(effective(app, ROMAJI)))
}
pub fn get_convert_message_to_hiragana(app: &App, _: Option<Value>) -> Result<Reply> {
    Ok(Reply::ok(effective(app, HIRAGANA)))
}

fn start(app: &App, state: &mut State) {
    let cancel = Arc::new(AtomicBool::new(false));
    state.job = Some(cancel.clone());
    state.phase = "downloading";
    state.percent = 0;
    state.reason = None;
    let me = app.me();
    std::thread::spawn(move || {
        let Some(app) = me.upgrade() else { return };
        let progress = |phase, percent| {
            let mut state = app.model.dictionary.lock().unwrap();
            if (state.phase, state.percent) != (phase, percent) {
                state.phase = phase;
                state.percent = percent;
                state.publish();
            }
        };
        let result = FULL.install(&app.config.env().path_local, &app.model.resources.dir, Some(&app.model.http),
                                  &cancel, &progress, |p| open(&app, p));
        let mut state = app.model.dictionary.lock().unwrap();
        let result = if cancel.load(Ordering::SeqCst) { Err(Outcome::Cancelled) } else { result };
        finish(&app, &mut state, result);
    });
}

fn finish(app: &App, state: &mut State, result: Result<Transliterator, Outcome>) {
    state.job = None;
    match result {
        Ok(reader) => {
            if state.romaji || state.hiragana {
                *app.model.transliterator.lock().unwrap() = Some(reader);
            }
            for (name, selected, endpoint) in [
                (ROMAJI, state.romaji, "/get/data/convert_message_to_romaji"),
                (HIRAGANA, state.hiragana, "/get/data/convert_message_to_hiragana"),
            ] {
                // Both settings accept booleans unconditionally.
                app.config.set(name, json!(selected)).unwrap();
                ipc::print_response(200, Some(endpoint), &json!(selected));
            }
            state.phase = "ready";
        }
        Err(outcome) => {
            state.romaji = false;
            state.hiragana = false;
            state.phase = match outcome {
                Outcome::Cancelled => "cancelled",
                Outcome::Failed(reason) => {
                    state.reason = Some(reason);
                    if reason == "offline" { "offline" } else { "failed" }
                }
                Outcome::Done => unreachable!(),
            };
        }
    }
    state.publish();
}

fn clear_missing_preferences(app: &App, state: &mut State) -> Result<()> {
    if state.phase == "missing" {
        // The missing snapshot names the saved options. A new request starts with a fresh choice.
        app.config.set(ROMAJI, json!(false))?;
        app.config.set(HIRAGANA, json!(false))?;
        app.config.save_to_file()?;
        state.romaji = false;
        state.hiragana = false;
    }
    Ok(())
}

pub fn retry(app: &App, _: Option<Value>) -> Result<Reply> {
    let mut state = app.model.dictionary.lock().unwrap();
    if matches!(state.phase, "unavailable" | "cancelled" | "failed" | "offline" | "missing") {
        clear_missing_preferences(app, &mut state)?;
        start(app, &mut state);
        state.publish();
    }
    Ok(Reply::ok(true))
}

pub fn cancel(app: &App, _: Option<Value>) -> Result<Reply> {
    let state = app.model.dictionary.lock().unwrap();
    if let Some(job) = &state.job {
        job.store(true, Ordering::SeqCst);
    }
    Ok(Reply::ok(true))
}

pub(super) fn toggle(app: &App, name: &str, on: bool) -> Result<Reply> {
    let mut state = app.model.dictionary.lock().unwrap();
    if on && state.phase == "ready" {
        let mut reader = app.model.transliterator.lock().unwrap();
        if reader.is_none() {
            *reader = FULL.cached(&app.config.env().path_local).and_then(|p| open(app, &p).ok());
            if reader.is_none() { state.phase = "unavailable"; }
        }
    }
    if on { clear_missing_preferences(app, &mut state)?; }
    if name == ROMAJI { state.romaji = on; } else { state.hiragana = on; }
    if on && state.phase != "ready" {
        if state.job.is_none() { start(app, &mut state); }
    } else {
        app.config.set(name, json!(on))?;
        if !state.romaji && !state.hiragana {
            *app.model.transliterator.lock().unwrap() = None;
            if let Some(job) = &state.job { job.store(true, Ordering::SeqCst); }
        }
    }
    state.publish();
    Ok(Reply::ok(effective(app, name)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    #[test]
    fn missing_at_start_can_download_again_and_failure_leaves_both_off() {
        let (requested, request) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let server = super::super::test_server(move |path| {
            assert!(path.ends_with("-full.zip"));
            requested.send(()).unwrap();
            wait.recv_timeout(Duration::from_secs(5)).unwrap();
            (404, vec![])
        });
        let app = super::super::test_app_with(9, crate::net::Http::redirected(&server).unwrap());
        app.config.set(ROMAJI, json!(true)).unwrap();
        app.config.set(HIRAGANA, json!(true)).unwrap();
        initialize(&app);
        assert_eq!(app.model.dictionary.lock().unwrap().phase, "missing");
        assert!(!effective(&app, ROMAJI) && !effective(&app, HIRAGANA));

        assert_eq!(toggle(&app, HIRAGANA, true).unwrap(), Reply::ok(false));
        request.recv_timeout(Duration::from_secs(5)).unwrap();
        {
            let state = app.model.dictionary.lock().unwrap();
            assert_eq!(state.phase, "downloading");
            assert!(!state.romaji && state.hiragana && state.job.is_some());
        }
        release.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.model.dictionary.lock().unwrap().job.is_some() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        let state = app.model.dictionary.lock().unwrap();
        assert_eq!(state.phase, "failed");
        assert!(!state.romaji && !state.hiragana);
        assert!(!app.config.get_bool(ROMAJI) && !app.config.get_bool(HIRAGANA));
    }

    #[test]
    fn verified_reader_enables_only_the_requested_option() {
        let app = super::super::test_app(9);
        let dir = &app.config.env().path_local;
        // Build a one-word dictionary so this test runs offline on a fresh checkout.
        let mut builder = sudachi::dic::build::DictBuilder::new_system();
        builder.read_conn(b"1 1\n0 0 0").unwrap();
        builder.read_lexicon("猫,0,0,0,猫,名詞,普通名詞,一般,*,*,*,ネコ,猫,*,A,*,*,*,*".as_bytes()).unwrap();
        let dic = dir.join("system.dic");
        builder.compile(&mut std::fs::File::create(&dic).unwrap()).unwrap();
        std::fs::copy(app.model.resources.sudachi().join("char.def"), dir.join("char.def")).unwrap();
        std::fs::write(dir.join("sudachi.json"), json!({
            "characterDefinitionFile": "char.def",
            "oovProviderPlugin": [{"class": "com.worksap.nlp.sudachi.SimpleOovPlugin",
                "oovPOS": ["名詞","普通名詞","一般","*","*","*"], "leftId": 0, "rightId": 0, "cost": 0}]
        }).to_string()).unwrap();
        let reader = Transliterator::new(dir, &dic).unwrap();
        let mut state = app.model.dictionary.lock().unwrap();
        state.phase = "verifying";
        state.romaji = true;
        assert!(!effective(&app, ROMAJI));
        finish(&app, &mut state, Ok(reader));
        assert_eq!(state.phase, "ready");
        assert!(effective(&app, ROMAJI));
        assert!(!effective(&app, HIRAGANA));
    }
}
