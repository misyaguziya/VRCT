//! The message pipeline (controller.py's _processMessage with message_pipeline.py's specs): a
//! message from the microphone, the speaker, OCR or the chat box goes through the word filter,
//! translation and transliteration, then to VRChat (OSC), the overlays, the clipboard, the UI, the
//! WebSocket clients and the chat log.
#[path = "chat_brackets.rs"]
mod chat_brackets;

use self::chat_brackets::ChatBrackets;
use super::engines::change_to_offline_process;
use super::transcript_repeats::collapse_repeats;
use super::{current, overlay, App};
use crate::ipc::{self, Reply};
use crate::logs;
use crate::translate::llm::HistoryItem;
use crate::translate::Translation;
use crate::translit;
use anyhow::{anyhow, Result};
use serde_json::{json, Map, Value};
use std::borrow::Cow;
use std::time::Instant;

const HISTORY_MAX_ITEMS: usize = 20;

/// MessageDirectionSpec: how one source of messages differs
pub struct Spec {
    kind: &'static str,
    speech_transcript: bool,
    word_filter: bool,
    /// detectRepeatSendMessage (true) / detectRepeatReceiveMessage (false)
    repeat: Option<bool>,
    /// getInputTranslate (your language to the targets) or getOutputTranslate (to your language)
    input: bool,
    own_from_your_language: bool,
    feature_gate: Option<&'static str>,
    osc_gate: Option<&'static str>,
    local_send_sound: bool,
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

pub const MIC: Spec = Spec { kind: "mic", speech_transcript: true, word_filter: true, repeat: Some(true), input: true, own_from_your_language: true,
    feature_gate: Some("ENABLE_TRANSCRIPTION_SEND"), osc_gate: Some("SEND_MESSAGE_TO_VRC"), local_send_sound: true, format: "SEND",
    overlay_direction: "send", overlay_small_log: false, clipboard: true, ws_type: "SENT", ws_src: "SELECTED_YOUR_LANGUAGES",
    ws_dst: "SELECTED_TARGET_LANGUAGES", logger_prefix: "[SENT]", push: Some("transcription_mic"), source: None };
pub const SPEAKER: Spec = Spec { kind: "speaker", speech_transcript: true, word_filter: true, repeat: Some(false), input: false, own_from_your_language: false,
    feature_gate: Some("ENABLE_TRANSCRIPTION_RECEIVE"), osc_gate: Some("SEND_RECEIVED_MESSAGE_TO_VRC"), local_send_sound: false, format: "RECEIVED",
    overlay_direction: "receive", overlay_small_log: true, clipboard: false, ws_type: "RECEIVED",
    ws_src: "SELECTED_TARGET_LANGUAGES", ws_dst: "SELECTED_YOUR_LANGUAGES", logger_prefix: "[RECEIVED]",
    push: Some("transcription_speaker"), source: None };
pub const OCR: Spec = Spec { kind: "ocr", speech_transcript: false, word_filter: true, repeat: None, input: false, own_from_your_language: false,
    feature_gate: Some("ENABLE_OCR_CAPTURE"), osc_gate: None, local_send_sound: false, format: "RECEIVED", overlay_direction: "receive",
    overlay_small_log: false, clipboard: false, ws_type: "RECEIVED", ws_src: "SELECTED_TARGET_LANGUAGES",
    ws_dst: "SELECTED_YOUR_LANGUAGES", logger_prefix: "[OCR]", push: Some("transcription_ocr"), source: Some("ocr") };
pub const CHAT: Spec = Spec { kind: "chat", speech_transcript: false, word_filter: false, repeat: None, input: true, own_from_your_language: true,
    feature_gate: None, osc_gate: Some("SEND_MESSAGE_TO_VRC"), local_send_sound: true, format: "SEND", overlay_direction: "send",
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

/// Try the selected engine, then the local model on failure.
pub(super) fn translate_one(app: &App, engine: &str, source: &str, target: &str, country: &str, message: &str) -> Translation {
    let offline = engine == "CTranslate2";
    let report = |reason: &str| app.model.telemetry.track_error_detail("TRANSLATION_FAILED",
        &json!({"engine": engine, "reason": failure_kind(reason)}));
    if !offline {
        let history = app.model.translation_history.lock().unwrap().clone();
        let settings = app.config.get("TRANSLATION_PROMPT_INSTRUCTIONS");
        let instructions = settings[engine].as_str().unwrap_or_default();
        match app.model.translator.read().unwrap().translate(engine, "", source, target, country, message, &history, instructions) {
            text @ Translation::Text(_) => return text,
            Translation::Failed(reason) => report(&reason),
            Translation::Unsupported => {}
        }
    }

    // The same offline backend handles direct requests and fallback from a web engine.
    #[cfg(test)]
    if let Some(fake) = app.model.translator.read().unwrap().offline_fake {
        return fake("CTranslate2", target, message);
    }
    let result = app.llama.translate(app, source, target, message);
    if let Translation::Failed(reason) = &result {
        if offline { report(reason); }
        logs::error("translate", reason);
    }
    result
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
    // Check the raw text before collapsing so the word filter and whole-message dedup keep
    // matching the same input.
    let filtered = spec.word_filter && !app.model.keywords.lock().unwrap().extract(message).is_empty();
    if !filtered && spec.repeat.is_some_and(|send| detect_repeat(app, send, message)) {
        return Ok(None);
    }
    let collapsed = if spec.speech_transcript { collapse_repeats(message) } else { Cow::Borrowed(message) };
    let message = collapsed.as_ref();
    if filtered {
        app.run(200, "word_filter", json!({"message": format!("Detected by word filter: {message}")}))?;
        return Ok(None);
    }
    let started = Instant::now();
    let mut translate_ms = 0;
    let mut translated = false;
    let mut translation = vec![];
    let translate_enabled = app.config.get_bool("ENABLE_TRANSLATION");
    let bracket_mode = if translate_enabled && spec.kind == CHAT.kind && app.config.get_bool("PROTECT_CHAT_BRACKETS") {
        ChatBrackets::parse(message)
    } else {
        Ok(None)
    };
    let brackets = bracket_mode.as_ref().ok().and_then(Option::as_ref);
    let mut original_only = bracket_mode.is_err();
    let mut display_message = message;
    if let Some(brackets) = brackets.filter(|brackets| !brackets.needs_translation) {
        original_only = true;
        display_message = &brackets.original;
    }
    if translate_enabled && !original_only {
        let t = Instant::now();
        let selected_tab = tab(app);
        let engine = crate::pyjson::py_str(&app.config.get("SELECTED_TRANSLATION_ENGINES")[&selected_tab]);
        let offline = engine == "CTranslate2";
        let results = translate(app, &engine, spec.input, brackets.map_or(message, |b| &b.masked), language);
        let failed = results.iter().any(|r| matches!(r, Translation::Failed(_)));
        original_only = brackets.is_some() && results.is_empty();
        translation = results.into_iter().map(|r| {
            let restored = match (r, brackets) {
                (Translation::Text(text), Some(brackets)) => brackets.restore(&text),
                (Translation::Text(text), None) => Some(text),
                _ => None,
            };
            translated |= restored.is_some();
            restored.unwrap_or_else(|| message.to_owned())
        }).collect();
        if let Some(brackets) = brackets.filter(|_| translated) {
            display_message = &brackets.original;
        }
        if failed && !offline && change_to_offline_process(app, &selected_tab, &engine)? {
            app.run_error("error_translation_engine", "TRANSLATION_ENGINE_LIMIT", Value::Null)?;
        }
        translate_ms = t.elapsed().as_millis();
    }
    // Keep raw input for keyboard recall. All display and formatting use the processed original.
    let entered_message = message;
    let message = display_message;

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
                translit_translation.push(if translation_on && !original_only && target["language"] == json!("Japanese") && target["enable"] == json!(true) {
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
            let (original, translations) = if original_only || !app.config.get_bool("SEND_ONLY_TRANSLATED_MESSAGES") {
                (message, translation.as_slice())
            } else if !translation_on {
                (message, &[][..])
            } else {
                ("", translation.as_slice())
            };
            let osc_message = format_message(app, spec.format, translations, original);
            let sent = app.model.osc.send_message(&osc_message, app.config.get_bool("NOTIFICATION_VRC_SFX"))?;
            if sent && spec.local_send_sound
                && (!original.trim().is_empty() || translations.iter().any(|text| !text.trim().is_empty()))
            {
                app.local_chat_send_sound.play(&app.config);
            }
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
    // LLMs also receive recent translation history. Keep protected text out of later requests.
    if matches!(bracket_mode, Ok(None)) {
        add_history(app, spec.kind, message);
    }
    if spec.input {
        // the main window logs it as sent: the VR keyboard's ↑ ↓ call back the same
        super::keyboard::sent(app, entered_message);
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
    use std::time::Duration;
    use vrchat_osc::rosc::{self, OscPacket, OscType};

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
            self.set("SELECTED_TRANSLATION_ENGINES", json!({"1":"Google","2":"Google","3":"Google"}));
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

    const BRACKET_INPUT: &str = "Visit [Moon Garden] and [Moon Garden].";
    const MASKED_INPUT: &str = "Visit ZXQ001QXZ and ZXQ002QXZ .";
    const RESTORED: &str = "See Moon Garden, then Moon Garden.";

    impl Rig {
        fn send_box(&self, message: &str) -> Value {
            let routes = super::super::routes::all_routes();
            let route = &routes.iter().find(|(path, _)| *path == "/run/send_message_box").unwrap().1;
            (route.handler)(&self.app, Some(json!({"id": "test", "message": message}))).unwrap().result
        }

        fn bracket_fake(&self, fake: fn(&str, &str, &str) -> Translation) {
            self.fake(fake);
            self.set("PROTECT_CHAT_BRACKETS", json!(true));
        }
    }

    #[test]
    fn brackets_on_every_selectable_engine() {
        let r = rig();
        r.set("SELECTED_LLAMA_MODEL", json!("plamo-3-translate-2b"));
        r.set("NOTIFICATION_VRC_SFX", json!(false));
        r.set("SEND_ONLY_TRANSLATED_MESSAGES", json!(true));
        let engines = r.app.config.get("SELECTABLE_TRANSLATION_ENGINE_LIST");
        for engine in engines.as_array().unwrap() {
            r.app.config.put_item("SELECTABLE_TRANSLATION_ENGINE_STATUS", engine.as_str().unwrap(), json!(true));
        }
        assert_eq!(json!(super::super::engines::translation_engines(&r.app).unwrap()), engines);
        for engine in engines.as_array().unwrap() {
            let engine = engine.as_str().unwrap();
            let select = || {
                let answer = super::super::engines::set_selected_translation_engines(&r.app,
                    Some(json!({"1":engine, "2":"CTranslate2", "3":"CTranslate2"}))).unwrap();
                assert_eq!(answer.result["1"], engine);
            };
            let fake = |engine: &str, target: &str, input: &str| {
                assert_eq!(target, "English");
                assert_eq!(input, MASKED_INPUT);
                Translation::Text(format!("{engine} See ZXQ002QXZ, then ZXQ001QXZ."))
            };
            r.bracket_fake(fake);
            r.app.model.translator.write().unwrap().offline_fake = Some(fake);
            select();
            let reply = r.send_box(BRACKET_INPUT);
            let expected = format!("{engine} {RESTORED}");
            assert_eq!(reply["original"]["message"], "Visit Moon Garden and Moon Garden.");
            assert_eq!(reply["translations"][0]["message"], expected);
            let mut buf = [0; 512];
            let size = r.osc.recv(&mut buf).unwrap();
            let (_, OscPacket::Message(packet)) = rosc::decoder::decode_udp(&buf[..size]).unwrap() else {
                panic!("expected a chatbox OSC message");
            };
            assert_eq!(packet.addr, "/chatbox/input");
            assert_eq!(packet.args, [OscType::String(expected), OscType::Bool(true), OscType::Bool(false)]);
            assert!(r.chatbox().is_empty(), "{engine}");

            let bad = |_: &str, _: &str, input: &str| {
                assert_eq!(input, MASKED_INPUT);
                Translation::Text("A bad response with ZXQ001QXZ only".into())
            };
            r.bracket_fake(bad);
            r.app.model.translator.write().unwrap().offline_fake = Some(bad);
            select();
            let reply = r.send_box(BRACKET_INPUT);
            assert_eq!(reply["original"]["message"], BRACKET_INPUT);
            assert_eq!(reply["translations"][0]["message"], BRACKET_INPUT);
            assert_eq!(r.chatbox(), [BRACKET_INPUT], "{engine}");
        }
        assert!(r.app.model.translation_history.lock().unwrap().is_empty());
    }

    #[test]
    fn brackets_preserve_send_format_and_fall_back_per_target() {
        let r = rig();
        r.two_targets();
        r.set("SEND_MESSAGE_FORMAT_PARTS", json!({"message":{"prefix":"<","suffix":">"},
            "translation":{"prefix":"(","suffix":")","separator":" | "},"separator":" / ","translation_first":true}));
        r.bracket_fake(|engine, target, input| {
            assert_eq!(input, MASKED_INPUT);
            match (engine, target) {
                ("Google", "English") => Translation::Failed("mock error".into()),
                ("CTranslate2", "English") => Translation::Text("See ZXQ002QXZ, then ZXQ001QXZ.".into()),
                ("Google", "Korean") => Translation::Text("Unknown ZXQ003QXZ and ZXQ002QXZ.".into()),
                _ => panic!("unexpected translation {engine} {target}"),
            }
        });
        let mut translator = r.app.model.translator.write().unwrap();
        translator.offline_fake = translator.fake;
        drop(translator);
        let reply = r.send_box(BRACKET_INPUT);
        assert_eq!(reply["translations"][0]["message"], RESTORED);
        assert_eq!(reply["translations"][1]["message"], BRACKET_INPUT);
        assert_eq!(r.chatbox(), [format!("({RESTORED} | {BRACKET_INPUT}) / <Visit Moon Garden and Moon Garden.>")]);
        assert_eq!(r.app.config.get("SELECTED_TRANSLATION_ENGINES")["1"], "Google");

        let fail = |_: &str, _: &str, input: &str| {
            assert_eq!(input, MASKED_INPUT);
            Translation::Failed("mock error".into())
        };
        r.bracket_fake(fail);
        r.app.model.translator.write().unwrap().offline_fake = Some(fail);
        r.set("SEND_ONLY_TRANSLATED_MESSAGES", json!(true));
        let reply = r.send_box(BRACKET_INPUT);
        assert_eq!(reply["translations"][0]["message"], BRACKET_INPUT);
        assert_eq!(reply["translations"][1]["message"], BRACKET_INPUT);
        assert_eq!(r.chatbox(), [format!("({BRACKET_INPUT} | {BRACKET_INPUT})")]);
        assert_eq!(r.app.config.get("SELECTED_TRANSLATION_ENGINES")["1"], "CTranslate2");
    }

    #[test]
    fn brackets_skip_translation_for_whole_spans_and_invalid_syntax() {
        let r = rig();
        r.two_targets();
        r.bracket_fake(|_, _, _| panic!("translation must not be called"));
        r.set("SEND_ONLY_TRANSLATED_MESSAGES", json!(true));
        for (input, expected) in [("[Moon Garden]、[ Star Garden ]!", "Moon Garden、 Star Garden !"),
                                  ("Visit [] and [Valid].", "Visit [] and [Valid]."),
                                  ("[ ]", "[ ]"), ("[Moon [Garden]]", "[Moon [Garden]]"),
                                  ("[Moon", "[Moon"), ("Moon]", "Moon]")] {
            let reply = r.send_box(input);
            assert_eq!(reply["original"]["message"], expected);
            assert_eq!(reply["translations"], json!([]));
            assert_eq!(r.chatbox(), [expected]);
        }
        let mut targets = r.app.config.get("SELECTED_TARGET_LANGUAGES");
        for target in targets["1"].as_object_mut().unwrap().values_mut() {
            target["enable"] = json!(false);
        }
        r.set("SELECTED_TARGET_LANGUAGES", targets);
        assert_eq!(r.send_box(BRACKET_INPUT)["translations"], json!([]));
        assert_eq!(r.chatbox(), [BRACKET_INPUT]);
    }

    #[test]
    fn brackets_default_off_and_only_apply_to_translated_chat() {
        let r = rig();
        assert_eq!(r.app.config.get("PROTECT_CHAT_BRACKETS"), false);
        std::fs::write(r.app.config.path_config(), br#"{"NOTIFICATION_VRC_SFX":false}"#).unwrap();
        r.app.config.load();
        r.set("OSC_PORT", json!(r.osc.local_addr().unwrap().port()));
        r.fake(echo);
        let send_echo = |input: &str| {
            let reply = r.send_box(input);
            assert_eq!(reply["original"]["message"], input);
            assert_eq!(reply["translations"][0]["message"], format!("{input} [English]"));
            assert_eq!(r.chatbox(), [format!("{input}\n{input} [English]")]);
        };
        send_echo(BRACKET_INPUT);
        let routes = super::super::routes::all_routes();
        for (endpoint, expected) in [("/get/data/protect_chat_brackets", false),
                                     ("/set/enable/protect_chat_brackets", true)] {
            let route = &routes.iter().find(|(path, _)| *path == endpoint).unwrap().1;
            assert_eq!((route.handler)(&r.app, None).unwrap().result, expected);
        }
        r.app.config.save_to_file().unwrap();
        r.app.config.load();
        assert_eq!(r.app.config.get("PROTECT_CHAT_BRACKETS"), true);
        send_echo("Visit Moon Garden. ［案内］");
        r.set("ENABLE_TRANSCRIPTION_SEND", json!(true));
        r.process(&MIC, BRACKET_INPUT, None);
        assert_eq!(r.chatbox(), [format!("{BRACKET_INPUT}\n{BRACKET_INPUT} [English]")]);
        r.set("ENABLE_TRANSCRIPTION_RECEIVE", json!(true));
        r.set("SEND_RECEIVED_MESSAGE_TO_VRC", json!(true));
        r.process(&SPEAKER, BRACKET_INPUT, Some("English"));
        assert_eq!(r.chatbox(), [format!("{BRACKET_INPUT}\n{BRACKET_INPUT} [Japanese]")]);
        r.set("ENABLE_TRANSLATION", json!(false));
        assert_eq!(r.send_box(BRACKET_INPUT)["translations"], json!([]));
        assert_eq!(r.chatbox(), [BRACKET_INPUT]);
    }

    #[test]
    fn brackets_reject_changed_markers_and_preserve_escapes() {
        let brackets = ChatBrackets::parse(r"See \[the sign\], then [ Moon Garden ] at [Star Garden].").unwrap().unwrap();
        assert_eq!(brackets.original, "See [the sign], then  Moon Garden  at Star Garden.");
        assert_eq!(brackets.restore("At ZXQ004QXZ, see ZXQ001QXZ the sign ZXQ002QXZ , then ZXQ003QXZ.").unwrap(),
            "At Star Garden, see [the sign], then  Moon Garden .");
        for translated in ["ZXQ001QXZ ZXQ002QXZ ZXQ003QXZ",
                           "ZXQ001QXZ ZXQ002QXZ ZXQ003QXZ ZXQ004QXZ ZXQ002QXZ",
                           "ZXQ001QXZ zxq002qxz ZXQ003QXZ ZXQ004QXZ",
                           "ZXQ001QXZ ZXQ002QXZ ZXQ003QXZ ZXQ003QXZ",
                           "ZXQ001QXZ ZXQ002QXZ ZXQ003QXZ ZXQ005QXZ",
                           "ZXQ001QXZ ZXQ002QXZ ZXQ003QXZ ZXQ004QXZ ZXQ005QXZ",
                           "ZXQ001QXZ ZXQ002QXZ ZXQ003QXZ AZXQ004QXZ"] {
            assert_eq!(brackets.restore(translated), None, "{translated}");
        }
        let collision = ChatBrackets::parse("Visit zxq001qxz and [Moon Garden].").unwrap().unwrap();
        assert_eq!(collision.masked, "Visit zxq001qxz and ZXQX001QXZ .");
        assert_eq!(collision.restore("See zxq001qxz and ZXQX001QXZ.").unwrap(), "See zxq001qxz and Moon Garden.");
        let adjacent = ChatBrackets::parse("先に[Moon Garden]へ。").unwrap().unwrap();
        assert_eq!(adjacent.masked, "先に ZXQ001QXZ へ。");
        assert_eq!(adjacent.restore("先到ZXQ001QXZ吧。").as_deref(), Some("先到Moon Garden吧。"));
    }

    #[test]
    fn brackets_discard_invalid_translations_before_sending() {
        let r = rig();
        r.bracket_fake(|_, _, input| {
            let (case, masked) = input.split_once(' ').unwrap();
            assert_eq!(masked, MASKED_INPUT);
            Translation::Text(match case {
                "duplicate" => "ZXQ001QXZ ZXQ001QXZ ZXQ002QXZ",
                "changed" => "zxq001qxz ZXQ002QXZ",
                "substituted" => "ZXQ003QXZ ZXQ002QXZ",
                "fullwidth" => "ZXQ001QXZ ZXQ002QXZ ＺＸＱ００１ＱＸＺ",
                "split" => "ZXQ001QXZ ZXQ002QXZ Z XQ001 QXZ",
                "zero-width" => "ZXQ001QXZ ZXQ002QXZ Z\u{200b}XQ001QXZ",
                "missing-suffix" => "ZXQ001QXZ then ＺＸＱ００１ＱＸ and ZXQ002QXZ.",
                "other-digits" => "ZXQ001QXZ and ZXQ002QXZ, then ＺＸＱ٠٠١ＱＸＺ.",
                "mixed-prefix" => "Z Ｘ\u{200b}Ｑ, then ZXQ001QXZ and ZXQ002QXZ.",
                _ => panic!("unexpected test case {case}"),
            }.into())
        });
        for case in ["duplicate", "changed", "substituted", "fullwidth", "split", "zero-width",
                     "missing-suffix", "other-digits", "mixed-prefix"] {
            let input = format!("{case} {BRACKET_INPUT}");
            let reply = r.send_box(&input);
            assert_eq!(reply["translations"][0]["message"], input);
            assert_eq!(r.chatbox(), [format!("{input}\n{input}")]);
        }
    }

    #[test]
    fn brackets_check_split_marker_collisions_in_the_send_path() {
        let r = rig();
        let lookalikes = "ＺＸＱ００１ＱＸＺ Z XQX001QXZ Z\u{200b}XQXX";
        let input = format!("Visit {lookalikes} [Moon Garden] and [Star Garden].");
        r.bracket_fake(|_, _, message| {
            let (text, masked) = message.rsplit_once(" ZXQXXX001QXZ").unwrap();
            assert_eq!(text, "Visit ＺＸＱ００１ＱＸＺ Z XQX001QXZ Z\u{200b}XQXX");
            assert_eq!(masked, " and ZXQXXX002QXZ .");
            Translation::Text(format!("先にZXQXXX002QXZ、次にZXQXXX001QXZへ。 {text}"))
        });
        let display = format!("Visit {lookalikes} Moon Garden and Star Garden.");
        let translated = format!("先にStar Garden、次にMoon Gardenへ。 Visit {lookalikes}");
        let reply = r.send_box(&input);
        assert_eq!(reply["original"]["message"], display);
        assert_eq!(reply["translations"][0]["message"], translated);
        assert_eq!(r.chatbox(), [format!("{display}\n{translated}")]);

        r.bracket_fake(|_, _, message| Translation::Text(format!("{message} Z XQXXX001QXZ")));
        let reply = r.send_box(&input);
        assert_eq!(reply["translations"][0]["message"], input);
        assert_eq!(r.chatbox(), [format!("{input}\n{input}")]);
    }

    #[test]
    fn brackets_allow_only_source_literals_from_shorter_prefixes() {
        let r = rig();
        r.set("SEND_ONLY_TRANSLATED_MESSAGES", json!(true));
        let bare = "Visit ZXQ and [Moon Garden].";
        r.bracket_fake(|_, _, masked| {
            assert_eq!(masked, "Visit ZXQ and ZXQX001QXZ .");
            Translation::Text("Meet ZXQX001QXZ; stray ZXQ001QXZ.".into())
        });
        assert_eq!(r.send_box(bare)["translations"][0]["message"], bare);
        assert_eq!(r.chatbox(), [bare]);

        r.bracket_fake(|_, _, message| {
            let (case, masked) = message.split_once(' ').unwrap();
            let translated = match case {
                "keep-bare" | "grow-bare" => {
                    assert_eq!(masked, "Visit ZXQ and ZXQX001QXZ .");
                    if case == "keep-bare" { "Meet ZXQX001QXZ and ZXQ." }
                    else { "Meet ZXQ and ZXQX001QXZ and ZXQ." }
                }
                "hidden" => {
                    assert_eq!(masked, "Visit ZXQX001QXZ today.");
                    "Meet ZXQX001QXZ and ZXQ001QXZ."
                }
                _ => {
                    assert_eq!(masked, "Visit ZXQXX and ZXQ001QXZ and ZXQXXX001QXZ .");
                    match case {
                        "keep-complete" => "Meet ZXQXXX001QXZ and ＺＸＱ００１ＱＸＺ and ZXQXX.",
                        "grow-complete" => "zxq001qxz before ZXQXXX001QXZ and ＺＸＱ００１ＱＸＺ.",
                        "unused-middle" => "Meet ZXQXXX001QXZ; stray ZXQX001QXZ.",
                        "unused-deep" => "Meet ZXQXXX001QXZ; stray ZXQXX001QXZ.",
                        _ => panic!("unexpected case {case}"),
                    }
                }
            };
            Translation::Text(translated.into())
        });
        let extended = "Visit ZXQXX and ZXQ001QXZ and [Moon Garden].";
        for (case, source, restored) in [
            ("keep-bare", bare, Some("Meet Moon Garden and ZXQ.")),
            ("grow-bare", bare, None),
            ("keep-complete", extended, Some("Meet Moon Garden and ＺＸＱ００１ＱＸＺ and ZXQXX.")),
            ("grow-complete", extended, None),
            ("unused-middle", extended, None),
            ("unused-deep", extended, None),
            ("hidden", "Visit [ZXQ001QXZ] today.", None),
        ] {
            let input = format!("{case} {source}");
            let expected = restored.unwrap_or(&input);
            let reply = r.send_box(&input);
            assert_eq!(reply["translations"][0]["message"], expected, "{case}");
            assert_eq!(r.chatbox(), [expected], "{case}");
        }
    }

    #[test]
    fn brackets_distinguish_damaged_literals_from_bare_prefixes() {
        let r = rig();
        r.set("SEND_ONLY_TRANSLATED_MESSAGES", json!(true));
        r.bracket_fake(|_, _, message| {
            let (case, masked) = message.split_once(' ').unwrap();
            let (literal, translated) = match case {
                "missing-suffix" => ("ZXQ", "Meet ZXQX001QXZ and ZXQ001QX."),
                "other-digits" => ("ZXQ", "Meet ZXQX001QXZ and ZXQ٠٠١QXZ."),
                "split-extended" => ("ZXQ", "Meet ZXQX001QXZ and Z XQ Ｘ ٠٠١ ＱＸ."),
                "keep-partial" => ("ZXQ001QX", "Meet ZXQX001QXZ with Z ＸＱ００１ Q X."),
                "keep-inner-loss" => ("ZXQ001QZ", "Meet ZXQX001QXZ with Z XQ００１ Q Z."),
                "keep-other-digits" => ("ZXQ٠٠١QXZ", "Meet ZXQX001QXZ with ＺＸＱ٠٠١ＱＸＺ."),
                "grow-partial" => ("ZXQ001QX", "ZXQ001QX; meet ZXQX001QXZ with Z XQ001QX."),
                "grow-other-digits" => ("ZXQ٠٠١QXZ", "ZXQ٠٠١QXZ; meet ZXQX001QXZ with ZXQ٠٠١QXZ."),
                "replace-partial" => ("ZXQ001QX", "Meet ZXQX001QXZ with ZXQ٠٠١QXZ."),
                "replace-inner-loss" => ("ZXQ001QZ", "Meet ZXQX001QXZ with ZXQ001XZ."),
                _ => panic!("unexpected case {case}"),
            };
            assert_eq!(masked, format!("Visit {literal} and ZXQX001QXZ ."));
            Translation::Text(translated.into())
        });
        for (case, literal, restored) in [
            ("missing-suffix", "ZXQ", None),
            ("other-digits", "ZXQ", None),
            ("split-extended", "ZXQ", None),
            ("keep-partial", "ZXQ001QX", Some("Meet Moon Garden with Z ＸＱ００１ Q X.")),
            ("keep-inner-loss", "ZXQ001QZ", Some("Meet Moon Garden with Z XQ００１ Q Z.")),
            ("keep-other-digits", "ZXQ٠٠١QXZ", Some("Meet Moon Garden with ＺＸＱ٠٠١ＱＸＺ.")),
            ("grow-partial", "ZXQ001QX", None),
            ("grow-other-digits", "ZXQ٠٠١QXZ", None),
            ("replace-partial", "ZXQ001QX", None),
            ("replace-inner-loss", "ZXQ001QZ", None),
        ] {
            let input = format!("{case} Visit {literal} and [Moon Garden].");
            let expected = restored.unwrap_or(&input);
            let reply = r.send_box(&input);
            assert_eq!(reply["translations"][0]["message"], expected, "{case}");
            assert_eq!(r.chatbox(), [expected], "{case}");
        }
    }

    #[test]
    fn brackets_keep_bare_prefix_separate_from_reordered_words() {
        let r = rig();
        r.set("SEND_ONLY_TRANSLATED_MESSAGES", json!(true));
        r.bracket_fake(|_, _, masked| {
            assert_eq!(masked, "Bring the ZXQ xylophone to ZXQX001QXZ .");
            Translation::Text("Prenez le xylophone ZXQ à ZXQX001QXZ.".into())
        });
        let reply = r.send_box("Bring the ZXQ xylophone to [Moon Garden].");
        let expected = "Prenez le xylophone ZXQ à Moon Garden.";
        assert_eq!(reply["translations"][0]["message"], expected);
        assert_eq!(r.chatbox(), [expected]);
    }

    #[test]
    fn brackets_keep_escaped_pairs_matched_in_the_send_path() {
        let r = rig();
        r.set("SEND_ONLY_TRANSLATED_MESSAGES", json!(true));
        r.bracket_fake(|_, _, input| {
            let (case, masked) = input.split_once(' ').unwrap();
            let answer = if case == "single" {
                assert_eq!(masked, "Meet near ZXQ001QXZ the sign and ZXQ002QXZ .");
                "See ZXQ002QXZ and ZXQ001QXZ the sign."
            } else {
                assert_eq!(masked, "Meet ZXQ001QXZ one ZXQ002QXZ and ZXQ003QXZ two ZXQ004QXZ at ZXQ005QXZ .");
                match case {
                    "reversed" => "ZXQ002QXZ one ZXQ001QXZ, ZXQ003QXZ two ZXQ004QXZ at ZXQ005QXZ.",
                    "crossed" => "ZXQ001QXZ one ZXQ003QXZ two ZXQ002QXZ ZXQ004QXZ at ZXQ005QXZ.",
                    "wrong-close" => "ZXQ001QXZ one ZXQ004QXZ, ZXQ003QXZ two ZXQ002QXZ at ZXQ005QXZ.",
                    "moved" => "At ZXQ005QXZ, meet ZXQ003QXZ two ZXQ004QXZ and ZXQ001QXZ one ZXQ002QXZ.",
                    _ => panic!("unexpected case {case}"),
                }
            };
            Translation::Text(answer.into())
        });
        let paired = r"Meet \[one\] and \[two\] at [Moon].";
        for case in ["reversed", "crossed", "wrong-close"] {
            let input = format!("{case} {paired}");
            let reply = r.send_box(&input);
            assert_eq!(reply["translations"][0]["message"], input);
            assert_eq!(r.chatbox(), [input]);
        }
        for (input, expected) in [(format!("moved {paired}"), "At Moon, meet [two] and [one]."),
                                   (r"single Meet near \[the sign and [Moon].".into(), "See Moon and [the sign.")] {
            let reply = r.send_box(&input);
            assert_eq!(reply["translations"][0]["message"], expected);
            assert_eq!(r.chatbox(), [expected]);
        }
    }

    #[test]
    fn brackets_keep_unpaired_escapes_from_taking_a_partner() {
        let r = rig();
        r.set("SEND_ONLY_TRANSLATED_MESSAGES", json!(true));
        r.bracket_fake(|_, _, input| {
            let (case, masked) = input.split_once(' ').unwrap();
            assert_eq!(masked, match case {
                "wrong-open" | "move-open" => "Meet ZXQ001QXZ loose and ZXQ002QXZ one ZXQ003QXZ at ZXQ004QXZ .",
                _ => "Meet loose ZXQ001QXZ and ZXQ002QXZ one ZXQ003QXZ at ZXQ004QXZ .",
            });
            Translation::Text(match case {
                "wrong-open" => "Meet ZXQ002QXZ one and ZXQ001QXZ loose ZXQ003QXZ at ZXQ004QXZ.",
                "wrong-close" => "Meet ZXQ002QXZ one ZXQ001QXZ then loose ZXQ003QXZ at ZXQ004QXZ.",
                "move-open" => "At ZXQ004QXZ, ZXQ002QXZ one ZXQ003QXZ and ZXQ001QXZ loose.",
                "move-close" => "At ZXQ004QXZ, ZXQ002QXZ one ZXQ003QXZ and loose ZXQ001QXZ.",
                _ => panic!("unexpected case {case}"),
            }.into())
        });
        let open = r"Meet \[loose and \[one\] at [Moon].";
        let close = r"Meet loose\] and \[one\] at [Moon].";
        for (input, translated) in [
            (format!("wrong-open {open}"), None),
            (format!("wrong-close {close}"), None),
            (format!("move-open {open}"), Some("At Moon, [one] and [loose.")),
            (format!("move-close {close}"), Some("At Moon, [one] and loose].")),
        ] {
            let expected = translated.unwrap_or(&input);
            let reply = r.send_box(&input);
            assert_eq!(reply["translations"][0]["message"], expected);
            assert_eq!(r.chatbox(), [expected]);
        }
    }

    #[test]
    fn local_chat_send_sound_setting_defaults_off_and_is_saved() {
        let r = rig();
        let config = &r.app.config;
        std::fs::write(config.path_config(), br#"{"NOTIFICATION_VRC_SFX":false}"#).unwrap();
        config.load();
        let route = |endpoint| {
            let (_, route) = super::super::routes::all_routes().into_iter()
                .find(|(path, _)| *path == endpoint).unwrap();
            (route.handler)(&r.app, None).unwrap().result
        };
        assert_eq!(route("/get/data/local_chat_send_sound"), json!(false));
        assert_eq!(route("/set/enable/local_chat_send_sound"), json!(true));
        config.save_to_file().unwrap();
        let saved: Value = serde_json::from_slice(&std::fs::read(config.path_config()).unwrap()).unwrap();
        assert_eq!(saved["LOCAL_CHAT_SEND_SOUND"], json!(true));
        assert_eq!(saved["NOTIFICATION_VRC_SFX"], json!(false));
        assert_eq!(route("/set/disable/local_chat_send_sound"), json!(false));
        config.load();
        assert_eq!(route("/get/data/local_chat_send_sound"), json!(true));
    }

    #[test]
    fn local_chat_send_sound_is_independent_of_vrchat_notification() {
        let r = rig();
        assert_eq!(r.app.config.get("LOCAL_CHAT_SEND_SOUND"), json!(false));
        let send = || send_message_box(&r.app, Some(json!({"id": "test", "message": "hello"}))).unwrap();
        let mut expected_sounds = 0;
        for local in [false, true] {
            for notification in [false, true] {
                r.set("LOCAL_CHAT_SEND_SOUND", json!(local));
                r.set("NOTIFICATION_VRC_SFX", json!(notification));
                send();
                let mut buf = [0; 128];
                let n = r.osc.recv(&mut buf).unwrap();
                let (_, OscPacket::Message(message)) = rosc::decoder::decode_udp(&buf[..n]).unwrap() else {
                    panic!("expected OSC message");
                };
                assert_eq!(message.addr, "/chatbox/input");
                assert_eq!(message.args, [OscType::String("hello".into()), OscType::Bool(true), OscType::Bool(notification)]);
                expected_sounds += usize::from(local);
                assert_eq!(r.app.local_chat_send_sound.count(), expected_sounds, "local={local}, notification={notification}");
            }
        }
        assert!(r.chatbox().is_empty());
    }

    #[test]
    fn local_chat_send_sound_plays_once_for_a_mic_message_with_two_translations() {
        let r = rig();
        r.set("LOCAL_CHAT_SEND_SOUND", json!(true));
        r.set("ENABLE_TRANSCRIPTION_SEND", json!(true));
        r.two_targets();
        r.fake(echo);
        r.process(&MIC, "hello", None);
        r.process(&MIC, "hello", None); // duplicate
        assert_eq!(r.chatbox(), ["hello\nhello [English]\nhello [Korean]"]);
        assert_eq!(r.app.local_chat_send_sound.count(), 1);
    }

    #[test]
    fn local_chat_send_sound_is_silent_when_only_format_marks_are_sent() {
        let r = rig();
        r.set("LOCAL_CHAT_SEND_SOUND", json!(true));
        r.set("ENABLE_TRANSCRIPTION_SEND", json!(true));
        r.fake(echo);
        r.set("SEND_ONLY_TRANSLATED_MESSAGES", json!(true));
        let mut targets = r.app.config.get("SELECTED_TARGET_LANGUAGES");
        for target in targets["1"].as_object_mut().unwrap().values_mut() {
            target["enable"] = json!(false);
        }
        r.set("SELECTED_TARGET_LANGUAGES", targets);
        let mut format = r.app.config.get("SEND_MESSAGE_FORMAT_PARTS");
        format["message"]["prefix"] = json!("[");
        format["message"]["suffix"] = json!("]");
        r.set("SEND_MESSAGE_FORMAT_PARTS", format);

        r.process(&CHAT, "typed", None);
        r.process(&MIC, "dictated", None);
        assert_eq!(r.chatbox(), ["[]", "[]"]);
        assert_eq!(r.app.local_chat_send_sound.count(), 0);
    }

    #[test]
    fn local_chat_send_sound_is_silent_for_received_text_and_no_send() {
        let r = rig();
        r.set("LOCAL_CHAT_SEND_SOUND", json!(true));
        r.set("ENABLE_TRANSCRIPTION_RECEIVE", json!(true));
        r.set("SEND_RECEIVED_MESSAGE_TO_VRC", json!(true));
        r.process(&SPEAKER, "received", Some("English"));
        assert_eq!(r.chatbox(), ["received"]);
        assert_eq!(r.app.local_chat_send_sound.count(), 0);

        send_message_box(&r.app, Some(json!({"id": "empty", "message": ""}))).unwrap();
        r.fake(echo);
        let mut targets = r.app.config.get("SELECTED_TARGET_LANGUAGES");
        for target in targets["1"].as_object_mut().unwrap().values_mut() {
            target["enable"] = json!(false);
        }
        r.set("SELECTED_TARGET_LANGUAGES", targets);
        r.set("SEND_ONLY_TRANSLATED_MESSAGES", json!(true));
        r.process(&CHAT, "no enabled translation targets", None);
        r.set("ENABLE_TRANSLATION", json!(false));

        r.set("ENABLE_TRANSCRIPTION_SEND", json!(true));
        r.app.model.keywords.lock().unwrap().add("filtered");
        r.process(&MIC, "filtered", None);
        r.set("SEND_MESSAGE_TO_VRC", json!(false));
        r.process(&CHAT, "sending off", None);
        r.process(&MIC, "also sending off", None);
        assert!(r.chatbox().is_empty());

        r.set("SEND_MESSAGE_TO_VRC", json!(true));
        super::super::features::typing_message_box(&r.app, None).unwrap();
        let mut buf = [0; 128];
        let n = r.osc.recv(&mut buf).unwrap();
        assert!(matches!(rosc::decoder::decode_udp(&buf[..n]),
                         Ok((_, OscPacket::Message(message))) if message.addr == "/chatbox/typing"));
        let too_large_for_udp = "x".repeat(70_000);
        assert!(process(&r.app, &CHAT, &too_large_for_udp, None, None, None).is_err());
        r.app.model.osc.clear_sender();
        assert!(process(&r.app, &CHAT, "failed send", None, None, None).is_err());
        assert!(process(&r.app, &MIC, "failed mic send", None, None, None).is_err());
        assert!(r.chatbox().is_empty());
        assert_eq!(r.app.local_chat_send_sound.count(), 0);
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
    fn when_offline_fails_too_the_engine_switches_and_the_error_is_pushed() {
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

    /// The change lands while the failed message waits for the selection lock
    #[test]
    fn a_choice_made_as_the_translation_fails_is_kept() {
        use std::sync::atomic::{AtomicBool, Ordering};
        static FAILED: AtomicBool = AtomicBool::new(false);
        for (name, value) in [("SELECTED_TRANSLATION_ENGINES", json!({"1": "DeepL_API", "2": "DeepL_API", "3": "DeepL_API"})),
                              ("SELECTED_TAB_NO", json!("2"))] {
            let r = rig();
            r.fake(|engine, _, _| {
                FAILED.store(true, Ordering::SeqCst);
                Translation::Failed(format!("{engine} failed"))
            });
            r.set("SELECTED_TRANSLATION_ENGINES", json!({"1": "Google", "2": "DeepL_API", "3": "DeepL_API"}));
            for engine in ["Google", "DeepL_API"] {
                r.app.config.put_item("SELECTABLE_TRANSLATION_ENGINE_STATUS", engine, json!(true));
            }
            let status = r.app.config.get("SELECTABLE_TRANSLATION_ENGINE_STATUS");
            FAILED.store(false, Ordering::SeqCst);
            let selection = r.app.translation_selection.lock().unwrap();
            let app = r.app.clone();
            let message = std::thread::spawn(move || {
                process(&app, &CHAT, "こんにちは", None, None, None).unwrap();
                ipc::take_printed()
            });
            while !FAILED.load(Ordering::SeqCst) {
                assert!(!message.is_finished());
                std::thread::sleep(Duration::from_millis(1));
            }
            std::thread::sleep(Duration::from_millis(200)); // until it waits for the lock
            r.set(name, value);
            let chosen = r.app.config.get("SELECTED_TRANSLATION_ENGINES");
            drop(selection);
            let told: Vec<Value> = message.join().unwrap().into_iter().filter(|m| m["status"] != 348).collect();
            assert_eq!(told, Vec::<Value>::new(), "{name}");
            // the same whatever the timing: the switch itself checks what failed
            assert!(!change_to_offline_process(&r.app, "1", "Google").unwrap(), "{name}");
            assert_eq!(r.app.config.get("SELECTED_TRANSLATION_ENGINES"), chosen, "{name}");
            assert_eq!(r.app.config.get("SELECTABLE_TRANSLATION_ENGINE_STATUS"), status, "{name}");
        }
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
    fn repeat_collapse_reaches_translation_ui_vrchat_and_log_from_both_audio_sources() {
        let r = rig();
        r.set("ENABLE_TRANSCRIPTION_SEND", json!(true));
        r.set("ENABLE_TRANSCRIPTION_RECEIVE", json!(true));
        r.set("SEND_RECEIVED_MESSAGE_TO_VRC", json!(true));
        r.set("LOGGER_FEATURE", json!(true));
        let path = r.app.config.env().path_local.join("chat.log");
        *r.app.model.logger.lock().unwrap() = Some(crate::logs::LogFile::at(path.to_string_lossy().into(), "log", "INFO"));
        r.fake(echo);

        for (spec, endpoint, target, log_tag) in [
            (&MIC, "/run/transcription_send_mic_message", "English", "[SENT]"),
            (&SPEAKER, "/run/transcription_receive_speaker_message", "Japanese", "[RECEIVED]"),
        ] {
            let original = "はいはいはい";
            let translation = format!("{original} [{target}]");
            r.process(spec, &"はい".repeat(20), None);
            let pushes = r.pushes();
            assert_eq!(pushes.len(), 1);
            assert_eq!(pushes[0].0, endpoint);
            assert_eq!(pushes[0].1["original"]["message"], original);
            assert_eq!(pushes[0].1["translations"][0]["message"], translation);
            assert_eq!(r.chatbox(), [format!("{original}\n{translation}")]);
            assert!(std::fs::read_to_string(&path).unwrap().trim_end().ends_with(
                &format!("{log_tag} {original} ({translation})")
            ));

            // Distinct raw transcripts that shorten to the same text still go through.
            r.process(spec, original, None);
            assert_eq!(r.pushes().len(), 1);
            assert_eq!(r.chatbox(), [format!("{original}\n{translation}")]);
        }
    }

    #[test]
    fn repeat_collapse_leaves_typed_and_ocr_text_intact() {
        let r = rig();
        let text = "は".repeat(20);
        let message = r.process(&CHAT, &text, None).unwrap();
        assert_eq!(message["original"]["message"], text);
        assert_eq!(r.chatbox(), [text.clone()]);

        r.set("ENABLE_OCR_CAPTURE", json!(true));
        r.process(&OCR, &text, Some("Japanese"));
        assert_eq!(r.pushes()[0].1["original"]["message"], text);
    }

    #[test]
    fn repeat_collapse_keeps_filtering_the_raw_transcript() {
        let r = rig();
        r.set("ENABLE_TRANSCRIPTION_SEND", json!(true));
        let raw = "x".repeat(20);
        r.app.model.keywords.lock().unwrap().add(&raw);
        r.process(&MIC, &raw, None);
        assert_eq!(r.pushes(), [("/run/word_filter".to_string(), json!({
            "message": "Detected by word filter: xxx",
        }))]);
        assert!(r.chatbox().is_empty());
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
