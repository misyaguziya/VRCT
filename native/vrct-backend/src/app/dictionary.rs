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
        state.job = None;
        if cancel.load(Ordering::SeqCst) {
            state.phase = "cancelled";
        } else {
            match result {
                Ok(_) => state.phase = "ready",
                Err(Outcome::Failed(reason)) => {
                    state.phase = if reason == "offline" { "offline" } else { "failed" };
                    state.reason = Some(reason);
                }
                Err(Outcome::Cancelled) => state.phase = "cancelled",
                Err(Outcome::Done) => unreachable!(),
            }
        }
        state.publish();
    });
}

pub fn retry(app: &App, _: Option<Value>) -> Result<Reply> {
    let mut state = app.model.dictionary.lock().unwrap();
    if matches!(state.phase, "unavailable" | "cancelled" | "failed" | "offline" | "missing") {
        // A missing dictionary can leave saved settings from a previous launch. Installing
        // it should make the options available, even after a restart, without selecting them.
        if state.romaji || state.hiragana {
            app.config.set(ROMAJI, json!(false))?;
            app.config.set(HIRAGANA, json!(false))?;
            app.config.save_to_file()?;
            state.romaji = false;
            state.hiragana = false;
        }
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
    if on {
        if state.phase != "ready" {
            return Ok(Reply::ok(false));
        }
        let mut reader = app.model.transliterator.lock().unwrap();
        if reader.is_none() {
            *reader = FULL.cached(&app.config.env().path_local).and_then(|p| open(app, &p).ok());
        }
        if reader.is_none() {
            state.phase = "unavailable";
            state.publish();
            return Ok(Reply::ok(false));
        }
    }
    app.config.set(name, json!(on))?;
    if name == ROMAJI { state.romaji = on; } else { state.hiragana = on; }
    if !state.romaji && !state.hiragana {
        *app.model.transliterator.lock().unwrap() = None;
    }
    state.publish();
    Ok(Reply::ok(on))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_at_start_reports_affected_options_but_rejects_enabling_them() {
        let app = super::super::test_app(9);
        app.config.set(ROMAJI, json!(true)).unwrap();
        app.config.set(HIRAGANA, json!(true)).unwrap();
        initialize(&app);
        assert_eq!(toggle(&app, ROMAJI, true).unwrap(), Reply::ok(false));
        assert_eq!(toggle(&app, HIRAGANA, true).unwrap(), Reply::ok(false));
        let state = app.model.dictionary.lock().unwrap();
        assert_eq!(state.phase, "missing");
        assert!(state.romaji && state.hiragana && state.job.is_none());
        assert!(!effective(&app, ROMAJI) && !effective(&app, HIRAGANA));
    }

    #[test]
    fn unavailable_dictionary_rejects_both_enable_requests_without_starting_a_download() {
        let app = super::super::test_app(9);
        for phase in ["unavailable", "downloading", "verifying", "failed", "offline", "cancelled", "missing", "ready"] {
            // Include a cache that disappeared after the last "ready" snapshot.
            app.model.dictionary.lock().unwrap().phase = phase;
            for name in [ROMAJI, HIRAGANA] {
                assert_eq!(toggle(&app, name, true).unwrap(), Reply::ok(false));
                assert!(!app.config.get_bool(name));
            }
            let state = app.model.dictionary.lock().unwrap();
            assert_eq!(state.phase, if phase == "ready" { "unavailable" } else { phase });
            assert!(!state.romaji && !state.hiragana && state.job.is_none());
        }
    }
}
