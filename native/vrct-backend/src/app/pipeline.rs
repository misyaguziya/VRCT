//! The message pipeline (controller.py's _processMessage with message_pipeline.py's specs): a
//! message from the microphone, the speaker, OCR or the chat box goes through the word filter,
//! translation and transliteration, then to VRChat (OSC), the overlays, the clipboard, the UI, the
//! WebSocket clients and the chat log.
use super::engines::change_to_ctranslate2_process;
use super::{current, overlay, App};
use crate::ipc::{self, Reply};
use crate::logs;
use crate::translate::ctranslate2::Ct2Translator;
use crate::translate::llm::HistoryItem;
use crate::translate::Translation;
use crate::translit;
use anyhow::{anyhow, Result};
use serde_json::{json, Map, Value};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const HISTORY_MAX_ITEMS: usize = 20;

/// MessageDirectionSpec: how one source of messages differs
pub struct Spec {
    kind: &'static str,
    word_filter: bool,
    /// detectRepeatSendMessage (true) / detectRepeatReceiveMessage (false)
    repeat: Option<bool>,
    /// getInputTranslate (your language to the targets) or getOutputTranslate (to your language)
    input: bool,
    own_from_your_language: bool,
    feature_gate: Option<&'static str>,
    osc_gate: Option<&'static str>,
    format: &'static str,
    overlay_direction: &'static str,
    overlay_small_log: bool,
    clipboard: bool,
    ws_type: &'static str,
    ws_src: &'static str,
    ws_dst: &'static str,
    logger_prefix: &'static str,
    /// pushed to this run_mapping name; None: returned (the chat box)
    push: Option<&'static str>,
    source: Option<&'static str>,
}

pub const MIC: Spec = Spec { kind: "mic", word_filter: true, repeat: Some(true), input: true, own_from_your_language: true,
    feature_gate: Some("ENABLE_TRANSCRIPTION_SEND"), osc_gate: Some("SEND_MESSAGE_TO_VRC"), format: "SEND",
    overlay_direction: "send", overlay_small_log: false, clipboard: true, ws_type: "SENT", ws_src: "SELECTED_YOUR_LANGUAGES",
    ws_dst: "SELECTED_TARGET_LANGUAGES", logger_prefix: "[SENT]", push: Some("transcription_mic"), source: None };
pub const SPEAKER: Spec = Spec { kind: "speaker", word_filter: true, repeat: Some(false), input: false, own_from_your_language: false,
    feature_gate: Some("ENABLE_TRANSCRIPTION_RECEIVE"), osc_gate: Some("SEND_RECEIVED_MESSAGE_TO_VRC"), format: "RECEIVED",
    overlay_direction: "receive", overlay_small_log: true, clipboard: false, ws_type: "RECEIVED",
    ws_src: "SELECTED_TARGET_LANGUAGES", ws_dst: "SELECTED_YOUR_LANGUAGES", logger_prefix: "[RECEIVED]",
    push: Some("transcription_speaker"), source: None };
pub const OCR: Spec = Spec { kind: "ocr", word_filter: true, repeat: None, input: false, own_from_your_language: false,
    feature_gate: Some("ENABLE_OCR_CAPTURE"), osc_gate: None, format: "RECEIVED", overlay_direction: "receive",
    overlay_small_log: false, clipboard: false, ws_type: "RECEIVED", ws_src: "SELECTED_TARGET_LANGUAGES",
    ws_dst: "SELECTED_YOUR_LANGUAGES", logger_prefix: "[OCR]", push: Some("transcription_ocr"), source: Some("ocr") };
pub const CHAT: Spec = Spec { kind: "chat", word_filter: false, repeat: None, input: true, own_from_your_language: true,
    feature_gate: None, osc_gate: Some("SEND_MESSAGE_TO_VRC"), format: "SEND", overlay_direction: "send",
    overlay_small_log: false, clipboard: false, ws_type: "CHAT", ws_src: "SELECTED_YOUR_LANGUAGES",
    ws_dst: "SELECTED_TARGET_LANGUAGES", logger_prefix: "[CHAT]", push: None, source: None };

fn tab(app: &App) -> String {
    crate::pyjson::py_str(&app.config.get("SELECTED_TAB_NO"))
}

/// config.X[config.SELECTED_TAB_NO]
fn of_tab(app: &App, name: &str) -> Value {
    app.config.get(name).get(tab(app)).cloned().unwrap_or(Value::Null)
}

fn your_language(app: &App) -> Value {
    of_tab(app, "SELECTED_YOUR_LANGUAGES")["1"].clone()
}

// ---------------------------------------------------------------------------------- history

/// datetime.now().isoformat(): microseconds unless they are 0
fn isoformat_now() -> String {
    let now = chrono::Local::now();
    if now.timestamp_subsec_micros() == 0 {
        now.format("%Y-%m-%dT%H:%M:%S").to_string()
    } else {
        now.format("%Y-%m-%dT%H:%M:%S%.6f").to_string()
    }
}

/// addTranslationHistory: the last 20 messages, the context of the LLM engines
pub fn add_history(app: &App, source: &str, text: &str) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    let mut history = app.model.translation_history.lock().unwrap();
    history.push(HistoryItem { source: source.into(), text: text.into(), timestamp: Some(isoformat_now()) });
    let excess = history.len().saturating_sub(HISTORY_MAX_ITEMS);
    history.drain(..excess);
}

// ------------------------------------------------------------------------------ translation

/// changeTranslatorCTranslate2Model: the selected weight on the selected device
fn load_ctranslate2(app: &App) -> Result<Ct2Translator> {
    let device = app.config.get("SELECTED_TRANSLATION_COMPUTE_DEVICE");
    let (name, index) = (device["device"].as_str().unwrap_or("cpu").to_string(), device["device_index"].as_i64().unwrap_or(0));
    let mut compute_type = app.config.get_str("SELECTED_TRANSLATION_COMPUTE_TYPE");
    if compute_type == "auto" {
        compute_type = crate::compute::best_compute_type(&device).into();
    }
    Ct2Translator::load(&app.config.env().path_local, &app.config.get_str("CTRANSLATE2_WEIGHT_TYPE"), &name, index as i32, &compute_type)
}

/// The kind of a translation failure for telemetry, from the error text.
/// ponytail: guessed from the text; give the engines a typed error if these labels turn out wrong.
fn failure_kind(text: &str) -> &'static str {
    let text = text.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| text.contains(w));
    if has(&["timed out", "timeout"]) {
        "timeout"
    } else if has(&["401", "403", "unauthorized", "forbidden", "not authenticated", "api key"]) {
        "auth"
    } else if has(&["429", "too many requests", "rate limit", "quota"]) {
        "rate_limit"
    } else if has(&["500", "502", "503", "504", "server error", "unavailable", "bad gateway"]) {
        "server"
    } else if has(&["dns", "connect", "network", "unreachable"]) {
        "network"
    } else {
        "other"
    }
}

/// getTranslate: the engine, else CTranslate2 (retried 2 s while it fails with a model loaded).
pub(super) fn translate_one(app: &App, engine: &str, source: &str, target: &str, country: &str, message: &str) -> Translation {
    let weight_type = app.config.get_str("CTRANSLATE2_WEIGHT_TYPE");
    let offline = engine == "CTranslate2";
    let report = |reason: &str| app.model.telemetry.track_error_detail("TRANSLATION_FAILED",
        &json!({"engine": engine, "reason": failure_kind(reason)}));
    if !offline {
        let history = app.model.translation_history.lock().unwrap().clone();
        let settings = app.config.get("TRANSLATION_PROMPT_INSTRUCTIONS");
        let instructions = settings[engine].as_str().unwrap_or_default();
        match app.model.translator.read().unwrap().translate(engine, &weight_type, source, target, country, message, &history, instructions) {
            text @ Translation::Text(_) => return text,
            Translation::Failed(reason) => report(&reason),
            Translation::Unsupported => {}
        }
    }

    // The same offline backend handles direct requests and fallback from a web engine.
    if !app.config.get_str("SELECTED_LLAMA_MODEL").is_empty() {
        let result = app.llama.translate(app, source, target, message);
        if let Translation::Failed(reason) = &result {
            if offline { report(reason); }
            logs::error("translate", reason);
        }
        return result;
    }
    let mut attempts = if offline { 1 } else { 20 };
    loop {
        let translator = app.model.translator.read().unwrap();
        let result = translator.translate("CTranslate2", &weight_type, source, target, country, message, &[], "");
        let Translation::Failed(reason) = &result else { return result };
        attempts -= 1;
        if attempts == 0 || translator.ctranslate2.is_none() {
            if offline {
                report(reason);
            }
            logs::error("translate", reason);
            return result;
        }
        drop(translator);
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// getInputTranslate / getOutputTranslate: one result per enabled target.
fn translate(app: &App, engine: &str, input: bool, message: &str, source: Option<&str>) -> Vec<Translation> {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let (source, targets) = if input {
        let source = source.map_or_else(|| text(&your_language(app)["language"]), String::from);
        let targets: Vec<(String, String)> = of_tab(app, "SELECTED_TARGET_LANGUAGES").as_object().into_iter().flatten()
            .map(|(_, v)| v)
            .filter(|v| v["enable"] == json!(true) && (!v["language"].is_null() || !v["country"].is_null()))
            .map(|v| (text(&v["language"]), text(&v["country"])))
            .collect();
        (source, targets)
    } else {
        let source = source.map_or_else(|| text(&of_tab(app, "SELECTED_TARGET_LANGUAGES")["1"]["language"]), String::from);
        let your = your_language(app);
        (source, vec![(text(&your["language"]), text(&your["country"]))])
    };
    if targets.len() <= 1 {
        return targets.iter().map(|(language, country)| translate_one(app, engine, &source, language, country, message)).collect();
    }
    // the targets at once, as Python's pool (a cloud engine is mostly waiting on the network); the
    // results in the targets' order
    std::thread::scope(|s| {
        let running: Vec<_> = targets.iter()
            .map(|(language, country)| s.spawn(|| translate_one(app, engine, &source, language, country, message)))
            .collect();
        running.into_iter().map(|t| t.join().unwrap_or_else(|_| Translation::Failed("translation thread panicked".into()))).collect()
    })
}

fn transliterate(app: &App, text: &str) -> Value {
    let (hiragana, romaji) = (app.config.get_bool("CONVERT_MESSAGE_TO_HIRAGANA"), app.config.get_bool("CONVERT_MESSAGE_TO_ROMAJI"));
    if !hiragana && !romaji {
        return json!([]);
    }
    let reader = app.model.transliterator.lock().unwrap();
    let Some(reader) = reader.as_ref() else { return json!([]) };
    match translit::convert_message(reader, text, hiragana, romaji) {
        Ok(readings) => json!(readings),
        Err(e) => {
            ipc::log(format!("Sudachi: {e}"));
            json!([])
        }
    }
}

/// messageFormatter: the message and the translations as the format parts say
pub fn format_message(app: &App, format: &str, translation: &[String], message: &str) -> String {
    let parts = app.config.get(if format == "RECEIVED" { "RECEIVED_MESSAGE_FORMAT_PARTS" } else { "SEND_MESSAGE_FORMAT_PARTS" });
    let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let message_part = s(&parts["message"]["prefix"]) + message + &s(&parts["message"]["suffix"]);
    let translation_part = s(&parts["translation"]["prefix"]) + &translation.join(&s(&parts["translation"]["separator"]))
        + &s(&parts["translation"]["suffix"]);
    if !translation.is_empty() && !message.is_empty() {
        if parts["translation_first"] == json!(true) {
            translation_part + &s(&parts["separator"]) + &message_part
        } else {
            message_part + &s(&parts["separator"]) + &translation_part
        }
    } else if !translation.is_empty() {
        translation_part
    } else {
        message_part
    }
}

// --------------------------------------------------------------------------------- pipeline

fn detect_repeat(app: &App, send: bool, message: &str) -> bool {
    let previous = if send { &app.model.previous_send_message } else { &app.model.previous_receive_message };
    let mut previous = previous.lock().unwrap();
    let repeated = *previous == message;
    *previous = message.to_string();
    repeated
}

/// _processMessage: None when filtered out or pushed; the chat box's answer otherwise
pub fn process(app: &App, spec: &Spec, message: &str, language: Option<&str>, msg_id: Option<Value>, asr_ms: Option<i64>)
               -> Result<Option<Value>> {
    if spec.word_filter && !app.model.keywords.lock().unwrap().extract(message).is_empty() {
        app.run(200, "word_filter", json!({"message": format!("Detected by word filter: {message}")}))?;
        return Ok(None);
    }
    if spec.repeat.is_some_and(|send| detect_repeat(app, send, message)) {
        return Ok(None);
    }
    let started = Instant::now();
    let mut translate_ms = 0;
    let mut translated = false;
    let mut translation = vec![];
    if app.config.get_bool("ENABLE_TRANSLATION") {
        let t = Instant::now();
        let selected_tab = tab(app);
        let engine = crate::pyjson::py_str(&app.config.get("SELECTED_TRANSLATION_ENGINES")[&selected_tab]);
        // Settings can change while a server request is in flight. Only an unchanged
        // CT2 primary can mark the offline engine unavailable.
        let offline = engine == "CTranslate2";
        let ct2_primary = offline && app.config.get_str("SELECTED_LLAMA_MODEL").is_empty();
        let ct2_weight = ct2_primary.then(|| app.config.get_str("CTRANSLATE2_WEIGHT_TYPE"));
        let results = translate(app, &engine, spec.input, message, language);
        translated = results.iter().any(|r| matches!(r, Translation::Text(_)));
        let failed = results.iter().any(|r| matches!(r, Translation::Failed(_)));
        translation = results.into_iter().map(|r| match r {
            Translation::Text(text) => text,
            _ => message.to_owned(),
        }).collect();
        let can_disable = !offline || ct2_weight.is_some_and(|weight| app.config.get_str("SELECTED_LLAMA_MODEL").is_empty()
            && weight == app.config.get_str("CTRANSLATE2_WEIGHT_TYPE"));
        if failed && can_disable && tab(app) == selected_tab && of_tab(app, "SELECTED_TRANSLATION_ENGINES") == engine {
            change_to_ctranslate2_process(app)?;
            app.run_error("error_translation_engine", "TRANSLATION_ENGINE_LIMIT", Value::Null)?;
        }
        translate_ms = t.elapsed().as_millis();
    }

    let translit_on = (app.config.get_bool("CONVERT_MESSAGE_TO_HIRAGANA") || app.config.get_bool("CONVERT_MESSAGE_TO_ROMAJI"))
        && app.model.transliterator.lock().unwrap().is_some();
    let translation_on = app.config.get_bool("ENABLE_TRANSLATION");
    let slots: Vec<String> = app.config.get("SELECTED_TAB_TARGET_LANGUAGES_NO_LIST").as_array().into_iter().flatten()
        .map(crate::pyjson::py_str).collect();
    let mut translit_message = json!([]);
    let mut translit_translation: Vec<Value> = vec![];
    let at = |i: usize| translation.get(i).ok_or_else(|| anyhow!("IndexError: list index out of range"));
    if translit_on {
        let own_japanese = if spec.own_from_your_language {
            your_language(app)["language"] == json!("Japanese")
        } else {
            language == Some("Japanese")
        };
        if own_japanese {
            translit_message = transliterate(app, message);
        }
        if spec.input {
            let targets = of_tab(app, "SELECTED_TARGET_LANGUAGES");
            for (i, no) in slots.iter().enumerate() {
                let target = &targets[no.as_str()];
                translit_translation.push(if translation_on && target["language"] == json!("Japanese") && target["enable"] == json!(true) {
                    transliterate(app, at(i)?)
                } else {
                    json!([])
                });
            }
        } else {
            translit_translation.push(if translation_on && your_language(app)["language"] == json!("Japanese") {
                transliterate(app, at(0)?)
            } else {
                json!([])
            });
        }
    } else {
        translit_translation = vec![json!([]); if spec.input { slots.len() } else { 1 }];
    }

    let mut payload = Map::new();
    if let Some(id) = &msg_id {
        payload.insert("id".into(), id.clone());
    }
    payload.insert("original".into(), json!({"message": message, "transliteration": translit_message}));
    payload.insert("translations".into(), json!(translation.iter().zip(&translit_translation)
        .map(|(m, t)| json!({"message": m, "transliteration": t})).collect::<Vec<_>>()));
    if let Some(source) = spec.source {
        payload.insert("source".into(), json!(source));
    }

    if spec.feature_gate.is_none_or(|gate| app.config.get_bool(gate)) {
        if spec.osc_gate.is_some_and(|gate| app.config.get_bool(gate)) {
            let osc_message = if !app.config.get_bool("SEND_ONLY_TRANSLATED_MESSAGES") {
                format_message(app, spec.format, &translation, message)
            } else if !translation_on {
                format_message(app, spec.format, &[], message)
            } else {
                format_message(app, spec.format, &translation, "")
            };
            app.model.osc.send_message(&osc_message, app.config.get_bool("NOTIFICATION_VRC_SFX"))?;
        }
        let translit_translation = json!(translit_translation);
        let only_translated = app.config.get_bool("OVERLAY_SHOW_ONLY_TRANSLATED_MESSAGES");
        fn shown(only_translated: bool, own: Option<&str>) -> Option<&str> {
            own.filter(|_| !only_translated)
        }
        if spec.overlay_small_log && app.config.get_bool("OVERLAY_SMALL_LOG") && overlay::is_available(app)
            && (!only_translated || !translation.is_empty()) {
            overlay::small_log(app, shown(only_translated, Some(message)), shown(only_translated, language), &translation, &of_tab(app, "SELECTED_YOUR_LANGUAGES"),
                               &translit_message, &translit_translation)?;
        }
        if app.config.get_bool("OVERLAY_LARGE_LOG") && overlay::is_available(app) && (!only_translated || !translation.is_empty()) {
            let (own, list) = if spec.overlay_direction == "send" {
                (your_language(app)["language"].as_str().map(String::from), of_tab(app, "SELECTED_TARGET_LANGUAGES"))
            } else {
                (language.map(String::from), of_tab(app, "SELECTED_YOUR_LANGUAGES"))
            };
            overlay::large_log(app, spec.overlay_direction, shown(only_translated, Some(message)), shown(only_translated, own.as_deref()), &translation, &list,
                               &translit_message, &translit_translation)?;
        }
        if spec.clipboard && app.config.get_bool("ENABLE_CLIPBOARD") {
            let text = format_message(app, spec.format, &translation, message);
            let window = app.model.app_name.get();
            crate::clipboard::copy_and_paste(&text, window.as_deref(), &|line| ipc::log(line));
        }
        if let Some(name) = spec.push {
            app.run(200, name, Value::Object(payload.clone()))?;
        }
        if app.model.servers.websocket_alive() {
            app.model.servers.websocket_send(&json!({
                "type": spec.ws_type,
                "src_languages": of_tab(app, spec.ws_src),
                "dst_languages": of_tab(app, spec.ws_dst),
                "message": message,
                "translation": translation,
                "transliteration": translit_translation,
            }));
        }
        if app.config.get_bool("LOGGER_FEATURE") {
            if let Some(logger) = &*app.model.logger.lock().unwrap() {
                let joined = if translation.is_empty() { String::new() } else { format!(" ({})", translation.join("/")) };
                logger.write(&format!("{} {message}{joined}", spec.logger_prefix));
            }
        }
    }
    add_history(app, spec.kind, message);
    if spec.input {
        // the main window logs it as sent: the VR keyboard's ↑ ↓ call back the same
        super::keyboard::sent(app, message);
    }

    let elapsed = started.elapsed().as_millis();
    let asr = asr_ms.map(|ms| format!("asr={ms}ms ")).unwrap_or_default();
    ipc::log(format!("[latency][{}] {asr}translate={translate_ms}ms output={}ms total={}ms", spec.kind,
                     elapsed - translate_ms, elapsed as i64 + asr_ms.unwrap_or(0)));
    if app.config.get_bool("ENABLE_TELEMETRY") {
        app.model.telemetry.record_message(spec.kind, asr_ms, translated.then_some(translate_ms));
    }
    Ok(spec.push.is_none().then(|| {
        let mut out = Map::new();
        out.insert("id".into(), msg_id.unwrap_or(Value::Null));
        out.extend(payload.into_iter().filter(|(k, _)| k != "id"));
        Value::Object(out)
    }))
}

// --------------------------------------------------------------------------------- handlers

/// chatMessage (/run/send_message_box)
pub fn send_message_box(app: &App, data: Option<Value>) -> Result<Reply> {
    let data = data.unwrap_or(Value::Null);
    let field = |key: &str| data.get(key).cloned().ok_or_else(|| anyhow!("KeyError: {key:?}"));
    let (id, message) = (field("id")?, field("message")?);
    let message = message.as_str().ok_or_else(|| anyhow!("message is not a string"))?;
    if message.is_empty() {
        add_history(app, "chat", message);
        return Ok(Reply::ok(json!({"id": id, "original": {"message": message, "transliteration": []}, "translations": []})));
    }
    Ok(Reply::ok(process(app, &CHAT, message, None, Some(id), None)?.unwrap_or(Value::Null)))
}

/// detectVRAMError's message checks (a CUDA allocation that failed)
fn vram_error(error: &anyhow::Error) -> Option<String> {
    let text = format!("{error:#}");
    (text.contains("CUDA out of memory") || text.contains("CUBLAS_STATUS_ALLOC_FAILED")).then_some(text)
}

/// Release the old model before allocating another. Selecting a GGUF only releases it.
fn configure_ct2_slot<T>(slot: &mut Option<T>, selected: bool, changed: bool, load: impl FnOnce() -> Result<T>) -> Result<()> {
    if !selected {
        *slot = None;
    } else if changed || slot.is_none() {
        *slot = None;
        *slot = Some(load()?);
    }
    Ok(())
}

pub(super) fn configure_ctranslate2(app: &App, selected: bool) -> Result<bool> {
    if !selected && app.model.translator.read().unwrap().ctranslate2.is_none() {
        return Ok(true);
    }
    let mut translator = app.model.translator.write().unwrap();
    let changed = app.model.translator_changed.swap(false, Ordering::SeqCst);
    match configure_ct2_slot(&mut translator.ctranslate2, selected, changed, || load_ctranslate2(app)) {
        Ok(()) => Ok(true),
        Err(e) => {
            if let Some(message) = vram_error(&e) {
                ipc::log("VRAM error detected, reverting device setting");
                app.run_error("error_translation_enable_vram_overflow", "TRANSLATION_VRAM_ENABLE", json!(message))?;
            } else {
                logs::error("load CTranslate2", &format!("{e:#}"));
            }
            Ok(false)
        }
    }
}

pub fn set_enable_translation(app: &App, _: Option<Value>) -> Result<Reply> {
    app.llama.prepare_translation(app, true)?;
    current(app, "ENABLE_TRANSLATION")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::translate::Translation;
    use std::net::UdpSocket;
    use std::sync::Arc;
    use vrchat_osc::rosc::{self, OscPacket, OscType};

    #[test]
    fn switching_offline_models_releases_ct2_and_loads_it_again_when_restored() {
        let mut slot = Some("old CT2");
        configure_ct2_slot(&mut slot, false, false, || panic!("CT2 loaded alongside GGUF")).unwrap();
        assert!(slot.is_none());
        configure_ct2_slot(&mut slot, true, false, || Ok("selected CT2")).unwrap();
        assert_eq!(slot, Some("selected CT2"));
        configure_ct2_slot(&mut slot, true, false, || panic!("unchanged CT2 loaded twice")).unwrap();
    }

    #[test]
    fn offline_translation_lists_supported_scripts_and_language_codes() {
        let app = crate::app::test_app(9);
        let translator = app.model.translator.read().unwrap();
        let code = |id, target| translator.language_code("CTranslate2", id, "", "English", target).map(|(_, t)| t);
        for model in crate::weights::catalog() {
            match model.family {
                crate::weights::Family::M2m100 => {
                    assert_eq!(code(&model.id, "Javanese").as_deref(), Some("jv"));
                    assert_eq!(code(&model.id, "Tibetan"), None);
                }
                crate::weights::Family::Nllb => {
                    assert_eq!(code(&model.id, "Santali").as_deref(), Some("sat_Beng"));
                    assert_eq!(code(&model.id, "Modern Standard Arabic (Romanized)"), None);
                    assert_eq!(code(&model.id, "Minangkabau (Arabic script)"), None);
                }
                _ => {}
            }
        }
    }

    #[test]
    #[ignore = "needs VRCT_MODEL_ROOT, VRCT_MODEL_ID and VRCT_CT2_DEVICE"]
    fn ct2_translation_through_the_app() {
        let (model, root, device) = crate::app::ct2_test_selection();
        let app = crate::app::test_app(9);
        app.config.set("CTRANSLATE2_WEIGHT_TYPE", json!(model.id)).unwrap();
        let compute = crate::compute::best_compute_type(&device);
        let translator = Ct2Translator::load(&root, &model.id, device["device"].as_str().unwrap(),
            device["device_index"].as_i64().unwrap() as i32, compute).unwrap();
        let tables: serde_yaml::Value = serde_yaml::from_str(include_str!("../../../data/translation_settings/languages/languages.yml")).unwrap();
        let table = &tables["CTranslate2"][model.languages.as_ref().unwrap().as_str()];
        for side in ["source", "target"] {
            for code in table[side].as_mapping().unwrap().values().map(|v| v.as_str().unwrap()) {
                let prefix = translator.target_prefix(code).unwrap();
                assert_eq!(translator.source_tokens("", code).unwrap().first(), prefix.first(), "{}: {side} {code}", model.id);
            }
        }
        app.model.translator.write().unwrap().ctranslate2 = Some(translator);
        let result = translate_one(&app, "CTranslate2", "Japanese", "English", "", "今日はいい天気ですね。");
        println!("CT2 {} {device} {compute} translation={result:?}", model.id);
        assert!(matches!(result, Translation::Text(s) if !s.trim().is_empty()));
        // Exercise both directions through the names whose model tokens changed.
        let language = match model.family {
            crate::weights::Family::M2m100 => "Javanese",
            crate::weights::Family::Nllb => "Santali",
            _ => unreachable!(),
        };
        let Translation::Text(translated) = translate_one(&app, "CTranslate2", "English", language, "", "Good morning.") else {
            panic!("{}: cannot translate to {language}", model.id);
        };
        assert!(!translated.trim().is_empty());
        let back = translate_one(&app, "CTranslate2", language, "English", "", &translated);
        println!("{} {language}: {translated} -> {back:?}", model.id);
        assert!(matches!(back, Translation::Text(s) if !s.trim().is_empty()));
    }

    #[test]
    fn translation_failure_kinds() {
        for (text, kind) in [("Google: operation timed out", "timeout"), ("DeepL: HTTP 403 Forbidden", "auth"),
                             ("OpenAI: 429 Too Many Requests", "rate_limit"), ("Bing: 503 Service Unavailable", "server"),
                             ("Papago: error sending request: dns error", "network"), ("no CTranslate2 model", "other")] {
            assert_eq!(failure_kind(text), kind, "{text}");
        }
    }

    /// An App whose OSC goes to `osc` (what VRChat would get)
    struct Rig {
        app: Arc<App>,
        osc: UdpSocket,
    }

    fn rig() -> Rig {
        let osc = UdpSocket::bind("127.0.0.1:0").unwrap();
        osc.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
        let http = crate::net::Http::redirected("http://127.0.0.1:1").unwrap();
        let app = super::super::test_app_with(osc.local_addr().unwrap().port(), http);
        ipc::take_printed();
        Rig { app, osc }
    }

    impl Rig {
        fn set(&self, name: &str, value: Value) {
            self.app.config.set(name, value).unwrap();
        }

        /// The texts sent to VRChat's chat box
        fn chatbox(&self) -> Vec<String> {
            let mut buf = [0u8; 4096];
            let mut texts = vec![];
            while let Ok(n) = self.osc.recv(&mut buf) {
                if let Ok((_, OscPacket::Message(m))) = rosc::decoder::decode_udp(&buf[..n]) {
                    assert_eq!(m.addr, "/chatbox/input");
                    if let Some(OscType::String(s)) = m.args.first() {
                        texts.push(s.clone());
                    }
                }
            }
            texts
        }

        /// The pushes since the last call (endpoint, result); the logs are left out
        fn pushes(&self) -> Vec<(String, Value)> {
            ipc::take_printed().into_iter().filter(|v| v["status"] != 348)
                .map(|v| (v["endpoint"].as_str().unwrap_or_default().to_string(), v["result"].clone())).collect()
        }

        fn process(&self, spec: &Spec, message: &str, language: Option<&str>) -> Option<Value> {
            process(&self.app, spec, message, language, None, None).unwrap()
        }

        fn fake(&self, fake: fn(&str, &str, &str) -> Translation) {
            self.app.model.translator.write().unwrap().fake = Some(fake);
            self.set("ENABLE_TRANSLATION", json!(true));
        }

        /// tab 1 translates to English and Korean
        fn two_targets(&self) {
            let mut targets = self.app.config.get("SELECTED_TARGET_LANGUAGES");
            targets["1"]["2"] = json!({"language": "Korean", "country": "South Korea", "enable": true});
            self.set("SELECTED_TARGET_LANGUAGES", targets);
        }
    }

    fn echo(_engine: &str, target: &str, message: &str) -> Translation {
        Translation::Text(format!("{message} [{target}]"))
    }

    fn all_fail(engine: &str, _target: &str, _message: &str) -> Translation {
        Translation::Failed(format!("{engine} failed"))
    }

    fn only_ctranslate2(engine: &str, target: &str, message: &str) -> Translation {
        if engine == "CTranslate2" { echo(engine, target, message) } else { all_fail(engine, target, message) }
    }

    #[test]
    fn chat_without_translation_sends_the_message_and_answers_it() {
        let r = rig();
        let answer = process(&r.app, &CHAT, "hello", None, Some(json!("id-1")), None).unwrap().unwrap();
        assert_eq!(answer, json!({"id": "id-1", "original": {"message": "hello", "transliteration": []}, "translations": []}));
        assert_eq!(r.chatbox(), ["hello"]);
        assert_eq!(r.pushes(), []); // the chat box answers, it does not push
    }

    #[test]
    fn missing_reader_preserves_japanese_text_and_translations() {
        let r = rig();
        r.fake(echo);
        r.set("CONVERT_MESSAGE_TO_ROMAJI", json!(true));
        super::super::dictionary::initialize(&r.app);
        let answer = r.process(&CHAT, "こんにちは", None).unwrap();
        assert_eq!(answer["original"], json!({"message": "こんにちは", "transliteration": []}));
        assert_eq!(answer["translations"], json!([{"message": "こんにちは [English]", "transliteration": []}]));
    }

    #[test]
    fn chat_is_not_sent_to_vrchat_when_sending_is_off() {
        let r = rig();
        r.set("SEND_MESSAGE_TO_VRC", json!(false));
        assert!(r.process(&CHAT, "hello", None).is_some());
        assert_eq!(r.chatbox(), Vec::<String>::new());
    }

    #[test]
    fn chat_translates_to_every_enabled_target_in_order() {
        let r = rig();
        r.two_targets();
        r.fake(echo);
        let answer = r.process(&CHAT, "こんにちは", None).unwrap();
        assert_eq!(answer["translations"], json!([
            {"message": "こんにちは [English]", "transliteration": []},
            {"message": "こんにちは [Korean]", "transliteration": []},
        ]));
        // messageFormatter's default: the message, a new line, the translations one per line
        assert_eq!(r.chatbox(), ["こんにちは\nこんにちは [English]\nこんにちは [Korean]"]);
    }

    #[test]
    fn only_the_translations_go_to_vrchat_when_asked() {
        let r = rig();
        r.fake(echo);
        r.set("SEND_ONLY_TRANSLATED_MESSAGES", json!(true));
        r.process(&CHAT, "こんにちは", None);
        assert_eq!(r.chatbox(), ["こんにちは [English]"]);
        // with translation off there is nothing else to send: the message
        r.set("ENABLE_TRANSLATION", json!(false));
        r.process(&CHAT, "またね", None);
        assert_eq!(r.chatbox(), ["またね"]);
    }

    #[test]
    fn the_format_parts_shape_the_message_to_vrchat() {
        let r = rig();
        r.two_targets();
        r.fake(echo);
        r.set("SEND_MESSAGE_FORMAT_PARTS", json!({"message": {"prefix": "[", "suffix": "]"}, "separator": " / ",
            "translation": {"prefix": "(", "separator": ", ", "suffix": ")"}, "translation_first": true}));
        r.process(&CHAT, "やあ", None);
        assert_eq!(r.chatbox(), ["(やあ [English], やあ [Korean]) / [やあ]"]);
    }

    #[test]
    fn a_failed_engine_falls_back_to_ctranslate2_without_an_error() {
        let r = rig();
        r.fake(only_ctranslate2);
        r.set("SELECTED_TRANSLATION_ENGINES", json!({"1": "DeepL_API", "2": "CTranslate2", "3": "CTranslate2"}));
        let answer = r.process(&CHAT, "こんにちは", None).unwrap();
        assert_eq!(answer["translations"][0]["message"], json!("こんにちは [English]"));
        assert_eq!(r.pushes(), []);
        assert_eq!(r.app.config.get("SELECTED_TRANSLATION_ENGINES")["1"], json!("DeepL_API"));
    }

    #[test]
    fn when_ctranslate2_fails_too_the_engine_switches_and_the_error_is_pushed() {
        let r = rig();
        r.fake(all_fail);
        r.set("SELECTED_TRANSLATION_ENGINES", json!({"1": "DeepL_API", "2": "CTranslate2", "3": "CTranslate2"}));
        let answer = r.process(&CHAT, "こんにちは", None).unwrap();
        // the message stands in for its translation
        assert_eq!(answer["translations"][0]["message"], json!("こんにちは"));
        assert_eq!(r.app.config.get("SELECTED_TRANSLATION_ENGINES")["1"], json!("CTranslate2"));
        let pushes = r.pushes();
        let names: Vec<&str> = pushes.iter().map(|(e, _)| e.as_str()).collect();
        assert_eq!(names, ["/run/selected_translation_engines", "/run/translation_engines", "/run/error_translation_engine"]);
        assert_eq!(pushes[2].1["error_code"], json!("TRANSLATION_ENGINE_LIMIT"));
    }

    #[test]
    fn the_mic_word_filter_stops_the_message() {
        let r = rig();
        r.set("ENABLE_TRANSCRIPTION_SEND", json!(true));
        r.app.model.keywords.lock().unwrap().add("secret");
        assert_eq!(r.process(&MIC, "this is secret", None), None);
        assert_eq!(r.pushes(), [("/run/word_filter".to_string(), json!({"message": "Detected by word filter: this is secret"}))]);
        assert_eq!(r.chatbox(), Vec::<String>::new());
        // the chat box has no word filter
        assert!(r.process(&CHAT, "this is secret", None).is_some());
    }

    #[test]
    fn the_same_mic_message_twice_goes_out_once() {
        let r = rig();
        r.set("ENABLE_TRANSCRIPTION_SEND", json!(true));
        r.process(&MIC, "hello", None);
        r.process(&MIC, "hello", None);
        assert_eq!(r.chatbox(), ["hello"]);
        assert_eq!(r.pushes().len(), 1);
        // the speaker keeps its own last message
        r.set("ENABLE_TRANSCRIPTION_RECEIVE", json!(true));
        r.process(&SPEAKER, "hello", Some("English"));
        r.process(&MIC, "again", None);
        assert_eq!(r.pushes().len(), 2);
    }

    #[test]
    fn the_mic_pushes_its_message_to_the_ui_and_vrchat() {
        let r = rig();
        r.set("ENABLE_TRANSCRIPTION_SEND", json!(true));
        r.fake(echo);
        assert_eq!(r.process(&MIC, "おはよう", None), None);
        assert_eq!(r.pushes(), [("/run/transcription_send_mic_message".to_string(), json!({
            "original": {"message": "おはよう", "transliteration": []},
            "translations": [{"message": "おはよう [English]", "transliteration": []}],
        }))]);
        assert_eq!(r.chatbox(), ["おはよう\nおはよう [English]"]);
    }

    #[test]
    fn a_mic_message_while_sending_is_off_goes_nowhere_but_the_history() {
        let r = rig();
        r.process(&MIC, "おはよう", None);
        assert_eq!(r.pushes(), []);
        assert_eq!(r.chatbox(), Vec::<String>::new());
        assert_eq!(r.app.model.translation_history.lock().unwrap().last().map(|h| h.text.clone()), Some("おはよう".into()));
    }

    #[test]
    fn the_speaker_translates_into_your_language_and_echoes_to_vrchat_only_when_asked() {
        let r = rig();
        r.set("ENABLE_TRANSCRIPTION_RECEIVE", json!(true));
        r.fake(echo);
        r.process(&SPEAKER, "good morning", Some("English"));
        let pushes = r.pushes();
        assert_eq!(pushes[0].0, "/run/transcription_receive_speaker_message");
        assert_eq!(pushes[0].1["translations"], json!([{"message": "good morning [Japanese]", "transliteration": []}]));
        assert_eq!(r.chatbox(), Vec::<String>::new());
        r.set("SEND_RECEIVED_MESSAGE_TO_VRC", json!(true));
        r.process(&SPEAKER, "good night", Some("English"));
        assert_eq!(r.chatbox(), ["good night\ngood night [Japanese]"]);
    }

    #[test]
    fn ocr_text_is_marked_as_ocr_and_never_sent_to_vrchat() {
        let r = rig();
        r.set("ENABLE_OCR_CAPTURE", json!(true));
        r.set("SEND_RECEIVED_MESSAGE_TO_VRC", json!(true));
        r.process(&OCR, "안녕하세요", Some("Korean"));
        let pushes = r.pushes();
        assert_eq!(pushes[0].0, "/run/transcription_ocr_message");
        assert_eq!(pushes[0].1["source"], json!("ocr"));
        assert_eq!(r.chatbox(), Vec::<String>::new());
        let history = r.app.model.translation_history.lock().unwrap();
        assert_eq!(history.last().map(|h| h.source.clone()), Some("ocr".into()));
    }

    #[test]
    fn the_chat_log_gets_the_message_with_its_kind() {
        let r = rig();
        let path = r.app.config.env().path_local.join("chat.log");
        *r.app.model.logger.lock().unwrap() = Some(crate::logs::LogFile::at(path.to_string_lossy().into(), "log", "INFO"));
        r.set("LOGGER_FEATURE", json!(true));
        r.fake(echo);
        r.process(&CHAT, "やあ", None);
        let log = std::fs::read_to_string(&path).unwrap();
        assert!(log.trim_end().ends_with("[CHAT] やあ (やあ [English])"), "{log}");
    }

    #[test]
    fn the_latency_line_carries_the_recognition_time() {
        let r = rig();
        r.set("ENABLE_TRANSCRIPTION_SEND", json!(true));
        process(&r.app, &MIC, "hello", None, None, Some(120)).unwrap();
        let logs: Vec<String> = ipc::take_printed().into_iter().filter(|v| v["status"] == 348)
            .filter_map(|v| v["log"].as_str().map(String::from)).collect();
        assert!(logs.iter().any(|l| l.starts_with("[latency][mic] asr=120ms translate=0ms")), "{logs:?}");
    }

    #[test]
    fn only_completed_messages_and_real_translations_enter_the_session_summary() {
        let r = rig();
        r.set("ENABLE_TELEMETRY", json!(true));
        let path = r.app.config.env().path_local.join("telemetry_state.json");
        r.app.model.telemetry.init(true, "test", Some(&path), json!({}));
        r.set("ENABLE_TRANSCRIPTION_SEND", json!(true));
        r.app.model.keywords.lock().unwrap().add("filtered");
        process(&r.app, &MIC, "filtered", None, None, Some(300)).unwrap();
        r.fake(|_, _, _| Translation::Unsupported);
        process(&r.app, &MIC, "unsupported", None, None, Some(20)).unwrap();
        r.fake(echo);
        r.two_targets();
        process(&r.app, &MIC, "translated", None, None, Some(80)).unwrap();
        r.app.model.telemetry.shutdown();
        let state: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let summary = &state["pending_summary"];
        assert_eq!(summary["mic_count"], 2);
        assert_eq!(summary["mic_translated"], 1);
        assert_eq!(summary["mic_asr_ms_p50"], 50.0);
        assert!(summary["mic_translate_ms_p50"].is_number());
    }
}
