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

/// Saved preferences remain available for retry on a later launch. Effective getters only report
/// enabled when the reader is actually open.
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
    if state.job.is_some() || !(state.romaji || state.hiragana) { return; }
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
                Ok(reader) => {
                    *app.model.transliterator.lock().unwrap() = Some(reader);
                    for (name, selected, endpoint) in [
                        (ROMAJI, state.romaji, "/get/data/convert_message_to_romaji"),
                        (HIRAGANA, state.hiragana, "/get/data/convert_message_to_hiragana")
                    ] {
                        // Both settings accept booleans unconditionally.
                        app.config.set(name, json!(selected)).unwrap();
                        ipc::print_response(200, Some(endpoint), &json!(selected));
                    }
                    state.phase = "ready";
                }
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
    if matches!(state.phase, "cancelled" | "failed" | "offline" | "missing") {
        start(app, &mut state);
        state.publish();
    }
    Ok(Reply::ok(true))
}

pub fn cancel(app: &App, _: Option<Value>) -> Result<Reply> {
    let state = app.model.dictionary.lock().unwrap();
    if let Some(job) = &state.job {
        job.store(true, Ordering::SeqCst);
        app.config.set(ROMAJI, json!(false))?;
        app.config.set(HIRAGANA, json!(false))?;
    }
    Ok(Reply::ok(true))
}

pub(super) fn toggle(app: &App, name: &str, on: bool) -> Result<Reply> {
    let mut state = app.model.dictionary.lock().unwrap();
    // Retry restores the earlier choice. A fresh checkbox click after a stopped attempt starts
    // with that choice alone; a second click during the same transfer joins the running job.
    if on && matches!(state.phase, "cancelled" | "offline" | "failed" | "missing") {
        state.romaji = false;
        state.hiragana = false;
    }
    if name == ROMAJI { state.romaji = on; } else { state.hiragana = on; }
    if on && state.phase == "ready" {
        let mut reader = app.model.transliterator.lock().unwrap();
        if reader.is_none() {
            *reader = FULL.cached(&app.config.env().path_local).and_then(|p| open(app, &p).ok());
        }
        if reader.is_none() { state.phase = "missing"; }
    }
    if on && state.phase != "ready" {
        start(app, &mut state);
        state.publish();
    } else {
        app.config.set(name, json!(on))?;
        if !state.romaji && !state.hiragana {
            *app.model.transliterator.lock().unwrap() = None;
            if let Some(job) = &state.job { job.store(true, Ordering::SeqCst); }
        }
        state.publish();
    }
    Ok(Reply::ok(effective(app, name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_at_start_keeps_both_preferences_for_manual_retry() {
        let app = super::super::test_app(9);
        app.config.set(ROMAJI, json!(true)).unwrap();
        app.config.set(HIRAGANA, json!(true)).unwrap();
        initialize(&app);
        let state = app.model.dictionary.lock().unwrap();
        assert_eq!(state.phase, "missing");
        assert!(state.romaji && state.hiragana && state.job.is_none());
        assert!(!effective(&app, ROMAJI) && !effective(&app, HIRAGANA));
    }
}
