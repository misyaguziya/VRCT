//! The handlers of the features that are not the pipeline (controller.py): OSC, the WebSocket
//! and OBS browser source servers, the word filter, the chat log, transliteration, telemetry, the
//! folders, software updates and weight downloads.
use super::llama::{license_accepted, license_required};
use super::{current, App};
use crate::config::py_eq;
use crate::errors;
use crate::ipc::{self, Reply};
use crate::logs::{self, LogFile};
use crate::platform::{self, ip_address};
use crate::pyfmt;
use crate::pyjson::{py_int, py_str};
use crate::update::{self, Updater};
use crate::weights;
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type Data = Option<Value>;

fn data_or_null(data: Data) -> Value {
    data.unwrap_or(Value::Null)
}

fn int_of(app: &App, name: &str) -> i64 {
    app.config.get(name).as_i64().unwrap_or_default()
}

/// Only answered: the watchdog fed is the one of whoever sends this (VRCT-sidecar.exe's, stdio.rs)
pub fn feed_watchdog(_: &App, _: Data) -> Result<Reply> {
    Ok(Reply::ok(true))
}

// ---------------------------------------------------------------------------------------- OSC

/// enableOscQuery / disableOscQuery
pub fn push_osc_query(app: &App, enabled: bool, mute_sync_disabled: bool) -> Result<()> {
    let disabled: Vec<&str> = if mute_sync_disabled { vec!["vrc_mic_mute_sync"] } else { vec![] };
    app.run(200, "enable_osc_query", json!({"data": enabled, "disabled_functions": disabled}))
}

/// After the OSC address changed or OSC started: without OSCQuery, mic mute sync goes off
pub fn sync_osc_query(app: &App) -> Result<()> {
    if app.model.osc.is_osc_query_enabled() {
        return push_osc_query(app, true, false);
    }
    let mute_sync = app.config.get_bool("VRC_MIC_MUTE_SYNC");
    if mute_sync {
        super::audio::set_disable_vrc_mic_mute_sync(app, None)?;
    }
    push_osc_query(app, false, mute_sync)
}

pub fn set_osc_ip_address(app: &App, data: Data) -> Result<Reply> {
    let data = data_or_null(data);
    if ip_address(&data).is_none() {
        return Ok(errors::error("VALIDATION_INVALID_IP", app.config.get("OSC_IP_ADDRESS")));
    }
    let attempt = || -> Result<()> {
        let ip = data.as_str().ok_or_else(|| anyhow!("OSC address {data} is not a string"))?;
        app.model.osc.set_ip(ip)?;
        app.config.set("OSC_IP_ADDRESS", data.clone())?;
        sync_osc_query(app)
    };
    match attempt() {
        Ok(()) => current(app, "OSC_IP_ADDRESS"),
        Err(e) => {
            logs::error("set OSC IP address", &format!("{e:#}"));
            let _ = app.model.osc.set_ip(&app.config.get_str("OSC_IP_ADDRESS"));
            Ok(errors::error("VALIDATION_CANNOT_SET_IP", app.config.get("OSC_IP_ADDRESS")))
        }
    }
}

pub fn set_osc_port(app: &App, data: Data) -> Result<Reply> {
    let Some(port) = data.as_ref().and_then(py_int) else {
        return Ok(errors::error_response("VALIDATION_OSC_PORT_INVALID", app.config.get("OSC_PORT"), None,
                                         Some("OSC port must be a number".into())));
    };
    app.config.set("OSC_PORT", json!(port))?;
    app.model.osc.set_port(int_of(app, "OSC_PORT"))?;
    current(app, "OSC_PORT")
}

pub fn typing_message_box(app: &App, _: Data) -> Result<Reply> {
    if app.config.get_bool("SEND_MESSAGE_TO_VRC") {
        app.model.osc.send_typing(true)?;
    }
    Ok(Reply::ok(true))
}

pub fn stop_typing_message_box(app: &App, _: Data) -> Result<Reply> {
    if app.config.get_bool("SEND_MESSAGE_TO_VRC") {
        app.model.osc.send_typing(false)?;
    }
    Ok(Reply::ok(true))
}

// -------------------------------------------------------------------------- WebSocket and OBS

fn host(app: &App) -> String {
    app.config.get_str("WEBSOCKET_HOST")
}

/// isAvailableWebSocketServer for a value from the UI (only a string can be bound)
fn available(host: &Value, port: i64) -> bool {
    host.as_str().is_some_and(|h| platform::is_available_server(h, port))
}

pub fn set_web_socket_host(app: &App, data: Data) -> Result<Reply> {
    let data = data_or_null(data);
    let attempt = || -> Result<Reply> {
        if ip_address(&data).is_none_or(|ip| ip.is_unspecified()) {
            return Ok(errors::error("VALIDATION_INVALID_IP", app.config.get("WEBSOCKET_HOST")));
        }
        let servers = &app.model.servers;
        if !servers.websocket_alive() {
            app.config.set("WEBSOCKET_HOST", data.clone())?;
        } else if py_eq(&data, &app.config.get("WEBSOCKET_HOST")) {
        } else if available(&data, int_of(app, "WEBSOCKET_PORT")) {
            let new_host = data.as_str().unwrap_or_default();
            servers.stop_websocket();
            servers.start_websocket(&app.config, new_host, int_of(app, "WEBSOCKET_PORT"));
            app.config.set("WEBSOCKET_HOST", data.clone())?;
            // the OBS page's server stays on the host the WebSocket server listens on
            if app.config.get_bool("OBS_BROWSER_SOURCE") {
                servers.stop_obs();
                servers.start_obs(&app.config, new_host, int_of(app, "OBS_BROWSER_SOURCE_PORT"));
            }
        } else {
            return Ok(errors::error("WEBSOCKET_HOST_INVALID", app.config.get("WEBSOCKET_HOST")));
        }
        current(app, "WEBSOCKET_HOST")
    };
    Ok(attempt().unwrap_or_else(|e| {
        logs::error("set WebSocket host", &format!("{e:#}"));
        errors::error("WEBSOCKET_HOST_INVALID", app.config.get("WEBSOCKET_HOST"))
    }))
}

pub fn set_web_socket_port(app: &App, data: Data) -> Result<Reply> {
    let Some(port) = data.as_ref().and_then(py_int) else {
        return Ok(errors::error_response("WEBSOCKET_PORT_INVALID", app.config.get("WEBSOCKET_PORT"), None,
                                         Some("WebSocket port must be a number".into())));
    };
    let attempt = || -> Result<Reply> {
        let servers = &app.model.servers;
        if !servers.websocket_alive() {
            app.config.set("WEBSOCKET_PORT", json!(port))?;
        } else if port == int_of(app, "WEBSOCKET_PORT") {
        } else if platform::is_available_server(&host(app), port) {
            servers.stop_websocket();
            servers.start_websocket(&app.config, &host(app), port);
            app.config.set("WEBSOCKET_PORT", json!(port))?;
        } else {
            return Ok(errors::error("WEBSOCKET_PORT_UNAVAILABLE", app.config.get("WEBSOCKET_PORT")));
        }
        current(app, "WEBSOCKET_PORT")
    };
    Ok(attempt().unwrap_or_else(|e| {
        logs::error("set WebSocket port", &format!("{e:#}"));
        errors::error("WEBSOCKET_PORT_UNAVAILABLE", app.config.get("WEBSOCKET_PORT"))
    }))
}

pub fn get_web_socket_auth_token(app: &App, _: Data) -> Result<Reply> {
    current(app, "WEBSOCKET_AUTH_TOKEN")
}

pub fn set_enable_web_socket_server(app: &App, _: Data) -> Result<Reply> {
    let attempt = || -> Result<Reply> {
        if app.config.get("WEBSOCKET_SERVER") == json!(false) {
            if !platform::is_available_server(&host(app), int_of(app, "WEBSOCKET_PORT")) {
                return Ok(errors::error("WEBSOCKET_SERVER_UNAVAILABLE", app.config.get("WEBSOCKET_SERVER")));
            }
            app.model.servers.start_websocket(&app.config, &host(app), int_of(app, "WEBSOCKET_PORT"));
            app.config.set("WEBSOCKET_SERVER", json!(true))?;
        }
        current(app, "WEBSOCKET_SERVER")
    };
    Ok(attempt().unwrap_or_else(|e| {
        logs::error("enable WebSocket server", &format!("{e:#}"));
        errors::error("WEBSOCKET_SERVER_UNAVAILABLE", app.config.get("WEBSOCKET_SERVER"))
    }))
}

pub fn set_disable_web_socket_server(app: &App, _: Data) -> Result<Reply> {
    if app.config.get_bool("WEBSOCKET_SERVER") {
        // the OBS page gets its messages through this server: it goes off too
        if app.config.get_bool("OBS_BROWSER_SOURCE") {
            app.config.set("OBS_BROWSER_SOURCE", json!(false))?;
            app.model.servers.stop_obs();
        }
        app.config.set("WEBSOCKET_SERVER", json!(false))?;
        app.model.servers.stop_websocket();
    }
    current(app, "WEBSOCKET_SERVER")
}

pub fn set_enable_obs_browser_source(app: &App, _: Data) -> Result<Reply> {
    if app.config.get_bool("OBS_BROWSER_SOURCE") {
        return current(app, "OBS_BROWSER_SOURCE");
    }
    let servers = &app.model.servers;
    if !servers.websocket_alive() {
        if !platform::is_available_server(&host(app), int_of(app, "WEBSOCKET_PORT")) {
            return Ok(errors::error_response("OBS_BROWSER_SOURCE_SERVER_UNAVAILABLE", app.config.get("OBS_BROWSER_SOURCE"),
                                             None, Some("WebSocket server host or port is not available".into())));
        }
        servers.start_websocket(&app.config, &host(app), int_of(app, "WEBSOCKET_PORT"));
        app.config.set("WEBSOCKET_SERVER", json!(true))?;
    }
    let port = py_int(&app.config.get("OBS_BROWSER_SOURCE_PORT")).ok_or_else(|| anyhow!("OBS_BROWSER_SOURCE_PORT"))?;
    if !platform::is_available_server(&host(app), port) {
        return Ok(errors::error("OBS_BROWSER_SOURCE_PORT_UNAVAILABLE", app.config.get("OBS_BROWSER_SOURCE_PORT")));
    }
    servers.start_obs(&app.config, &host(app), port);
    if !servers.obs_alive() {
        return Ok(errors::error("OBS_BROWSER_SOURCE_SERVER_UNAVAILABLE", app.config.get("OBS_BROWSER_SOURCE")));
    }
    app.config.set("OBS_BROWSER_SOURCE", json!(true))?;
    current(app, "OBS_BROWSER_SOURCE")
}

pub fn set_disable_obs_browser_source(app: &App, _: Data) -> Result<Reply> {
    if app.config.get_bool("OBS_BROWSER_SOURCE") {
        app.config.set("OBS_BROWSER_SOURCE", json!(false))?;
        app.model.servers.stop_obs();
    }
    current(app, "OBS_BROWSER_SOURCE")
}

pub fn set_obs_browser_source_port(app: &App, data: Data) -> Result<Reply> {
    let Some(port) = data.as_ref().and_then(py_int) else {
        return Ok(errors::error_response("OBS_BROWSER_SOURCE_PORT_UNAVAILABLE", app.config.get("OBS_BROWSER_SOURCE_PORT"),
                                         None, Some("OBS Browser Source port must be a number".into())));
    };
    let servers = &app.model.servers;
    if !servers.obs_alive() {
        app.config.set("OBS_BROWSER_SOURCE_PORT", json!(port))?;
        return current(app, "OBS_BROWSER_SOURCE_PORT");
    }
    if py_eq(&json!(port), &app.config.get("OBS_BROWSER_SOURCE_PORT")) {
        return current(app, "OBS_BROWSER_SOURCE_PORT");
    }
    if !platform::is_available_server(&host(app), port) {
        return Ok(errors::error("OBS_BROWSER_SOURCE_PORT_UNAVAILABLE", app.config.get("OBS_BROWSER_SOURCE_PORT")));
    }
    servers.stop_obs();
    servers.start_obs(&app.config, &host(app), port);
    if !servers.obs_alive() {
        app.config.set("OBS_BROWSER_SOURCE", json!(false))?;
        return Ok(errors::error("OBS_BROWSER_SOURCE_SERVER_UNAVAILABLE", app.config.get("OBS_BROWSER_SOURCE")));
    }
    app.config.set("OBS_BROWSER_SOURCE_PORT", json!(port))?;
    current(app, "OBS_BROWSER_SOURCE_PORT")
}

/// _pushObsBrowserSourceSettings: open OBS pages apply the display settings at once
fn push_obs_settings(app: &App) {
    if !app.config.get_bool("OBS_BROWSER_SOURCE") || !app.model.servers.websocket_alive() {
        return;
    }
    let c = |name: &str| app.config.get(name);
    app.model.servers.websocket_send(&json!({
        "type": "SETTINGS_UPDATED",
        "settings": {
            "maxMessages": c("OBS_BROWSER_SOURCE_MAX_MESSAGES"),
            "displayDuration": c("OBS_BROWSER_SOURCE_DISPLAY_DURATION"),
            "fadeoutDuration": c("OBS_BROWSER_SOURCE_FADEOUT_DURATION"),
            "fontSize": c("OBS_BROWSER_SOURCE_FONT_SIZE"),
            "fontColor": c("OBS_BROWSER_SOURCE_FONT_COLOR"),
            "outlineThickness": c("OBS_BROWSER_SOURCE_FONT_OUTLINE_THICKNESS"),
            "outlineColor": c("OBS_BROWSER_SOURCE_FONT_OUTLINE_COLOR"),
        },
    }));
}

fn obs_int(app: &App, data: Data, name: &str, code: &str, message: &str) -> Result<Reply> {
    let Some(value) = data.as_ref().and_then(py_int) else {
        return Ok(errors::error_response(code, app.config.get(name), None, Some(message.into())));
    };
    app.config.set(name, json!(value))?;
    push_obs_settings(app);
    current(app, name)
}

/// _HEX_COLOR_RE on str(data).strip(), kept upper-case
fn obs_color(app: &App, data: Data, name: &str, code: &str) -> Result<Reply> {
    let color = pyfmt::strip(&py_str(&data_or_null(data))).to_string();
    let b = color.as_bytes();
    if !(b.len() == 7 && b[0] == b'#' && b[1..].iter().all(u8::is_ascii_hexdigit)) {
        return Ok(errors::error(code, app.config.get(name)));
    }
    app.config.set(name, json!(color.to_uppercase()))?;
    push_obs_settings(app);
    current(app, name)
}

pub fn set_obs_browser_source_max_messages(app: &App, data: Data) -> Result<Reply> {
    obs_int(app, data, "OBS_BROWSER_SOURCE_MAX_MESSAGES", "OBS_BROWSER_SOURCE_MAX_MESSAGES_INVALID",
            "OBS Browser Source max messages must be a number")
}

pub fn set_obs_browser_source_display_duration(app: &App, data: Data) -> Result<Reply> {
    obs_int(app, data, "OBS_BROWSER_SOURCE_DISPLAY_DURATION", "OBS_BROWSER_SOURCE_DISPLAY_DURATION_INVALID",
            "OBS Browser Source display duration must be a number")
}

pub fn set_obs_browser_source_fadeout_duration(app: &App, data: Data) -> Result<Reply> {
    obs_int(app, data, "OBS_BROWSER_SOURCE_FADEOUT_DURATION", "OBS_BROWSER_SOURCE_FADEOUT_DURATION_INVALID",
            "OBS Browser Source fadeout duration must be a number")
}

pub fn set_obs_browser_source_font_size(app: &App, data: Data) -> Result<Reply> {
    obs_int(app, data, "OBS_BROWSER_SOURCE_FONT_SIZE", "OBS_BROWSER_SOURCE_FONT_SIZE_INVALID",
            "OBS Browser Source font size must be a number")
}

pub fn set_obs_browser_source_font_outline_thickness(app: &App, data: Data) -> Result<Reply> {
    obs_int(app, data, "OBS_BROWSER_SOURCE_FONT_OUTLINE_THICKNESS", "OBS_BROWSER_SOURCE_FONT_OUTLINE_THICKNESS_INVALID",
            "OBS Browser Source outline thickness must be a number")
}

pub fn set_obs_browser_source_font_color(app: &App, data: Data) -> Result<Reply> {
    obs_color(app, data, "OBS_BROWSER_SOURCE_FONT_COLOR", "OBS_BROWSER_SOURCE_FONT_COLOR_INVALID")
}

pub fn set_obs_browser_source_font_outline_color(app: &App, data: Data) -> Result<Reply> {
    obs_color(app, data, "OBS_BROWSER_SOURCE_FONT_OUTLINE_COLOR", "OBS_BROWSER_SOURCE_FONT_OUTLINE_COLOR_INVALID")
}

// ------------------------------------------------------------------------ simple service toggles

pub fn set_enable_clipboard(app: &App, _: Data) -> Result<Reply> {
    if app.config.get("ENABLE_CLIPBOARD") == json!(false) {
        app.config.set("ENABLE_CLIPBOARD", json!(true))?;
    }
    current(app, "ENABLE_CLIPBOARD")
}

pub fn set_disable_clipboard(app: &App, _: Data) -> Result<Reply> {
    if app.config.get_bool("ENABLE_CLIPBOARD") {
        app.config.set("ENABLE_CLIPBOARD", json!(false))?;
    }
    current(app, "ENABLE_CLIPBOARD")
}

pub fn set_enable_convert_message_to_romaji(app: &App, _: Data) -> Result<Reply> {
    super::dictionary::toggle(app, "CONVERT_MESSAGE_TO_ROMAJI", true)
}

pub fn set_disable_convert_message_to_romaji(app: &App, _: Data) -> Result<Reply> {
    super::dictionary::toggle(app, "CONVERT_MESSAGE_TO_ROMAJI", false)
}

pub fn set_enable_convert_message_to_hiragana(app: &App, _: Data) -> Result<Reply> {
    super::dictionary::toggle(app, "CONVERT_MESSAGE_TO_HIRAGANA", true)
}

pub fn set_disable_convert_message_to_hiragana(app: &App, _: Data) -> Result<Reply> {
    super::dictionary::toggle(app, "CONVERT_MESSAGE_TO_HIRAGANA", false)
}

/// addKeywords: MIC_WORD_FILTER's words into the filter
pub fn add_keywords(app: &App) {
    let mut keywords = app.model.keywords.lock().unwrap();
    for word in app.config.get("MIC_WORD_FILTER").as_array().into_iter().flatten() {
        // flashtext adds what `in` and `lower()` accept; config keeps strings only
        if let Some(word) = word.as_str() {
            keywords.add(word);
        }
    }
}

/// sorted(set(data), key=data.index): the first of each equal value, in order. A string gives
/// its characters; anything else that is not a list of hashable values fails (500).
fn unique(data: &Value) -> Result<Vec<Value>> {
    let items: Vec<Value> = match data {
        Value::Array(a) => a.clone(),
        Value::String(s) => s.chars().map(|c| json!(c.to_string())).collect(),
        other => bail!("TypeError: {other} is not a list"),
    };
    let mut out: Vec<Value> = vec![];
    for item in items {
        if matches!(item, Value::Array(_) | Value::Object(_)) {
            bail!("TypeError: unhashable type");
        }
        if !out.iter().any(|o| py_eq(o, &item)) {
            out.push(item);
        }
    }
    Ok(out)
}

pub fn set_mic_word_filter(app: &App, data: Data) -> Result<Reply> {
    app.config.set("MIC_WORD_FILTER", json!(unique(&data_or_null(data))?))?;
    *app.model.keywords.lock().unwrap() = Default::default();
    add_keywords(app);
    current(app, "MIC_WORD_FILTER")
}

pub fn set_transcription_hint_words(app: &App, data: Data) -> Result<Reply> {
    app.config.set("TRANSCRIPTION_HINT_WORDS", json!(unique(&data_or_null(data))?))?;
    current(app, "TRANSCRIPTION_HINT_WORDS")
}

/// startLogger: logs/<start time>.log
pub fn start_logger(app: &App) -> Result<()> {
    let dir = app.config.env().path_local.join("logs");
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(format!("{}.log", chrono::Local::now().format("%Y-%m-%d_%H-%M-%S")));
    *app.model.logger.lock().unwrap() = Some(LogFile::at(file.to_string_lossy().into_owned(), "log", "INFO"));
    Ok(())
}

pub fn set_enable_logger_feature(app: &App, _: Data) -> Result<Reply> {
    if app.config.get("LOGGER_FEATURE") == json!(false) {
        start_logger(app)?;
        app.config.set("LOGGER_FEATURE", json!(true))?;
    }
    current(app, "LOGGER_FEATURE")
}

pub fn set_disable_logger_feature(app: &App, _: Data) -> Result<Reply> {
    if app.config.get_bool("LOGGER_FEATURE") {
        *app.model.logger.lock().unwrap() = None;
        app.config.set("LOGGER_FEATURE", json!(false))?;
    }
    current(app, "LOGGER_FEATURE")
}

/// The weight download host as a label (telemetry: whether the mirror fails more)
fn download_source(endpoint: &str) -> &'static str {
    if endpoint.contains("hf-mirror.com") { "hf-mirror" } else if endpoint.contains("huggingface.co") { "huggingface" } else { "other" }
}

fn telemetry_start_props(app: &App) -> Value {
    let vendor = |name| {
        let selected = app.config.get(name);
        match (selected["device"].as_str(), selected["vendor"].as_str()) {
            (Some("vulkan"), _) => "vulkan",
            (Some("cuda"), Some("amd")) => "amd",
            (Some("cuda"), Some("nvidia")) => "nvidia",
            _ => "cpu",
        }
    };
    let tab = app.config.get_str("SELECTED_TAB_NO");
    let category = |selected: &Value, list| {
        let allowed = app.config.get(list);
        allowed.as_array().and_then(|items| items.iter().find(|item| *item == selected))
            .cloned().unwrap_or_else(|| json!("unknown"))
    };
    let engines = app.config.get("SELECTED_TRANSLATION_ENGINES");
    let overlay = ["OVERLAY_SMALL_LOG", "OVERLAY_LARGE_LOG", "OVERLAY_VR_PANEL"]
        .iter().any(|key| app.config.get_bool(key));
    // Config values sent as labels: short names only, never free text
    let label = |value: &Value| match value.as_str() {
        Some(s) if !s.is_empty() && s.len() <= 40 && s.chars().all(|c| c.is_ascii_alphanumeric() || " ()-_.".contains(c)) => json!(s),
        _ => json!("unknown"),
    };
    let targets: Vec<String> = app.config.get("SELECTED_TARGET_LANGUAGES")[&tab].as_object().into_iter().flatten()
        .filter(|(_, v)| v["enable"] == json!(true))
        .map(|(_, v)| label(&v["language"]).as_str().unwrap_or_default().to_string())
        .collect();
    let hint_words = match app.config.get("TRANSCRIPTION_HINT_WORDS") {
        Value::Array(words) => !words.is_empty(),
        Value::String(words) => !words.trim().is_empty(),
        _ => false,
    };
    let vram = match crate::compute::max_vram_gib() {
        None | Some(0) => "none",
        Some(..=7) => "<8",
        Some(8..=11) => "8-11",
        Some(_) => "12+",
    };
    let form = app.config.get_str("OVERLAY_VR_PANEL_FORM");
    // the engine and the model each side uses (none for Google: "")
    let (mic, speaker) = (super::audio::transcription_engine_and_model(app, super::audio::Kind::Mic), super::audio::transcription_engine_and_model(app, super::audio::Kind::Speaker));
    let model_label = |model: &str| if model.is_empty() { json!("") } else { label(&json!(model)) };
    json!({
        // A: which features are on at startup (OCR and VR keyboard use: ocr_count / keyboard_count in session_summary)
        "overlay_small": app.config.get_bool("OVERLAY_SMALL_LOG"),
        "overlay_large": app.config.get_bool("OVERLAY_LARGE_LOG"),
        "overlay_vr_panel": app.config.get_bool("OVERLAY_VR_PANEL"),
        "vr_panel_form": if ["history", "multi_line", "single_line"].contains(&form.as_str()) { form.as_str() } else { "unknown" },
        "obs_browser_source": app.config.get_bool("OBS_BROWSER_SOURCE"),
        "websocket_server": app.config.get_bool("WEBSOCKET_SERVER"),
        "send_to_vrchat": app.config.get_bool("SEND_MESSAGE_TO_VRC"),
        "hint_words": hint_words,
        // B: languages, models and the GPU memory class
        "source_language": label(&app.config.get("SELECTED_YOUR_LANGUAGES")[&tab]["1"]["language"]),
        "target_languages": targets.join(","),
        "whisper_weight": label(&app.config.get("WHISPER_WEIGHT_TYPE")),
        "vram": vram,
        "device": vendor("SELECTED_TRANSLATION_COMPUTE_DEVICE"),
        "transcription_device": vendor("SELECTED_TRANSCRIPTION_COMPUTE_DEVICE"),
        "translation_engine": category(&engines[tab], "SELECTABLE_TRANSLATION_ENGINE_LIST"),
        // the microphone's (the one engine of earlier versions: kept for the dashboards)
        "transcription_engine": category(&app.config.get("MIC_TRANSCRIPTION_ENGINE"), "SELECTABLE_TRANSCRIPTION_ENGINE_LIST"),
        "mic_transcription_engine": category(&json!(mic.0), "SELECTABLE_TRANSCRIPTION_ENGINE_LIST"),
        "mic_transcription_model": model_label(&mic.1),
        "speaker_transcription_engine": category(&json!(speaker.0), "SELECTABLE_TRANSCRIPTION_ENGINE_LIST"),
        "speaker_transcription_model": model_label(&speaker.1),
        "ui_language": category(&app.config.get("UI_LANGUAGE"), "SELECTABLE_UI_LANGUAGE_LIST"),
        "vr_overlay": if overlay { "on" } else { "off" },
    })
}

/// telemetryInit: the state is kept beside config.json
pub fn telemetry_init(app: &App, enabled: bool) {
    let path = app.config.env().path_local.join("telemetry_state.json");
    let props = if enabled { telemetry_start_props(app) } else { Value::Null };
    app.model.telemetry.init(enabled, &app.config.get_str("VERSION"), Some(&path), props);
}

pub fn set_enable_telemetry(app: &App, _: Data) -> Result<Reply> {
    if app.config.get("ENABLE_TELEMETRY") == json!(false) {
        app.config.set("ENABLE_TELEMETRY", json!(true))?;
        telemetry_init(app, true);
    }
    current(app, "ENABLE_TELEMETRY")
}

pub fn set_disable_telemetry(app: &App, _: Data) -> Result<Reply> {
    if app.config.get_bool("ENABLE_TELEMETRY") {
        app.config.set("ENABLE_TELEMETRY", json!(false))?;
        telemetry_init(app, false);
    }
    current(app, "ENABLE_TELEMETRY")
}

fn explorer(path: &std::path::Path) -> Result<Reply> {
    std::process::Command::new("explorer").arg(path).spawn()?;
    Ok(Reply::ok(true))
}

pub fn open_filepath_licenses(app: &App, _: Data) -> Result<Reply> {
    let dir = app.model.resources.dir.join("licenses");
    anyhow::ensure!(dir.is_dir(), "Missing license directory");
    explorer(&dir)
}

pub fn open_filepath_logs(app: &App, _: Data) -> Result<Reply> {
    explorer(&app.config.env().path_local.join("logs"))
}

pub fn open_filepath_config_file(app: &App, _: Data) -> Result<Reply> {
    explorer(&app.config.env().path_local)
}

// ------------------------------------------------------------------------------------ updates

fn updater<'a>(app: &'a App, log: &'a dyn Fn(&str)) -> Updater<'a> {
    let settings = update::Settings {
        channel: app.config.get_str("SELECTED_RELEASE_CHANNEL"),
        version: app.config.get_str("VERSION"),
        ui_language: app.config.get_str("UI_LANGUAGE"),
        path_local: app.config.env().path_local.clone(),
    };
    Updater { http: &app.model.http, settings, log }
}

fn print_log(line: &str) {
    ipc::log(line);
}

/// checkSoftwareUpdated: pushed to the UI
pub fn check_software_updated(app: &App) -> Result<()> {
    let (available, version) = updater(app, &print_log).check_software_updated();
    app.run(200, "software_update_info", json!({"is_update_available": available, "new_version": version}))
}

pub fn list_available_releases(app: &App, _: Data) -> Result<Reply> {
    // null (not []) when the list could not be fetched: the UI tells that from "none exist"
    let Some(releases) = updater(app, &print_log).list_available_releases() else { return Ok(Reply::ok(Value::Null)) };
    Ok(Reply::ok(releases.iter().map(|r| json!({
        "tag": r.tag, "version": r.version, "is_prerelease": r.is_prerelease, "published_at": r.published_at,
    })).collect::<Vec<_>>()))
}

/// _runSoftwareUpdate on its own thread: the installer starts and the app (UI and backend) quits;
/// back here means it failed, which the UI is told
fn run_update(app: &App, edition: &'static str, endpoint: &'static str, data: Data) -> Result<Reply> {
    let target = data.filter(super::engines::truthy).map(|d| py_str(&d));
    let me = app.me();
    std::thread::spawn(move || {
        let Some(app) = me.upgrade() else { return };
        let launch = |args: &[String], cwd: &std::path::Path| {
            match std::process::Command::new(cwd.join(&args[0])).args(&args[1..]).current_dir(cwd).spawn() {
                Ok(_) => {
                    // a clean exit for telemetry (saves the summary, clears the running flag)
                    let _ = app.model.telemetry.begin_shutdown();
                    platform::terminate_parent();
                    std::process::exit(0);
                }
                Err(e) => logs::error("start the installer", &e),
            }
        };
        let result = updater(&app, &print_log).update(edition, target.as_deref(), &launch);
        if result == update::SETUP_LAUNCHED {
            return;
        }
        let code = if result == update::SETUP_VERIFY_FAILED { "UPDATE_SOFTWARE_VERIFY" } else { "UPDATE_SOFTWARE_DOWNLOAD" };
        let _ = app.run_error(endpoint, code, json!(target));
    });
    Ok(Reply::ok(true))
}

pub fn update_software(app: &App, data: Data) -> Result<Reply> {
    run_update(app, "cpu", "update_software", data)
}

// ------------------------------------------------------------------------------------ weights

/// checkWhisperWeight
pub fn whisper_weight_ok(app: &App, weight_type: &str) -> bool {
    weights::model(weight_type).filter(|m| m.is_whisper_ggml()).is_some_and(|m|
        weights::single_weight_verified(m, &m.dir(&app.config.env().path_local)))
}

/// The speech.cpp model `weight_type` of the catalog is on this PC (see weights::gguf_loads)
pub fn speech_weight_ok(app: &App, weight_type: &str) -> bool {
    weights::speech_model(weight_type).is_some_and(|m| gguf_model_ok(app, m))
}

pub fn gguf_model_ok(app: &App, m: &weights::CatalogModel) -> bool {
    let dir = m.dir(&app.config.env().path_local);
    if m.verifies_weight_hash() {
        weights::single_weight_verified(m, &dir)
    } else {
        weights::check(&dir, &|p| weights::gguf_loads(m, p))
    }
}

/// Weight download progress throttle: at 100 %, 1 % more, or 0.5 s later
struct Progress {
    last: Mutex<(f64, Option<Instant>)>,
}

impl Progress {
    fn due(&self, progress: f64) -> bool {
        let mut last = self.last.lock().unwrap();
        let due = progress >= 1.0 || progress - last.0 >= 0.01 || last.1.is_none_or(|t| t.elapsed() >= Duration::from_millis(500));
        if due {
            *last = (progress, Some(Instant::now()));
        }
        due
    }
}

type Downloads = Mutex<HashMap<String, Arc<AtomicBool>>>;

/// A download in `Model::downloads`, taken out when it ends (a panic too); only its own entry
struct Registered<'a>(&'a Downloads, &'a str, Arc<AtomicBool>);

impl Drop for Registered<'_> {
    fn drop(&mut self) {
        let mut downloads = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if downloads.get(self.1).is_some_and(|c| Arc::ptr_eq(c, &self.2)) {
            downloads.remove(self.1);
        }
    }
}

/// `run` (one download) once more while a cancel was taken back by a new request; a cancel that
/// stands takes the download out of `downloads` under the same lock (so a request after it starts
/// a new one, a request before it takes the cancel back)
fn run_until_settled(downloads: &Downloads, id: &str, cancel: &Arc<AtomicBool>,
                     mut run: impl FnMut() -> weights::Outcome) -> weights::Outcome {
    loop {
        let outcome = run();
        if outcome != weights::Outcome::Cancelled {
            return outcome;
        }
        let mut downloads = downloads.lock().unwrap();
        if cancel.load(Ordering::SeqCst) {
            if downloads.get(id).is_some_and(|c| Arc::ptr_eq(c, cancel)) {
                downloads.remove(id);
            }
            return outcome;
        }
    }
}

/// Download a desktop model from the shared catalog.
/// kind ("whisper", "speech" or "llama"), on its
/// own thread (`wait`: on this one, at start-up, which gets how it ended).
/// Done means: finished (`wait`), started (not `wait`), or already downloading: that download goes
/// on and tells its end by push (asked by the user, not `wait`, a cancel asked for it is taken back).
pub fn download_weight(app: &App, kind: &'static str, weight_type: &str, wait: bool) -> weights::Outcome {
    let (title, code) = match kind {
        "whisper" => ("Whisper", "WEIGHT_WHISPER_DOWNLOAD"),
        "speech" => ("speech.cpp", "WEIGHT_SPEECH_DOWNLOAD"),
        "llama" => ("llama.cpp", "WEIGHT_LLAMA_DOWNLOAD"),
        _ => return weights::Outcome::Failed("unknown"),
    };
    let Some(m) = weights::model(weight_type).filter(|m| m.family.kind() == kind) else {
        logs::error(&format!("download {title} weight"), &format!("unknown weight type {weight_type}"));
        return weights::Outcome::Failed("unknown");
    };
    if !license_accepted(app, m) {
        return weights::Outcome::Failed("license");
    }
    let title = if m.family == weights::Family::NllbCpp { "nllb.cpp" } else { title };
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut downloads = app.model.downloads.lock().unwrap();
        if let Some(running) = downloads.get(&m.id) {
            // the user asking again takes their cancel back; the start-up's retry (`wait`) does not
            if !wait {
                running.store(false, Ordering::SeqCst);
            }
            return weights::Outcome::Done;
        }
        downloads.insert(m.id.clone(), cancel.clone());
    }
    let me = app.me();
    let job = move || {
        let Some(app) = me.upgrade() else { return weights::Outcome::Cancelled };
        let _registered = Registered(&app.model.downloads, &m.id, cancel.clone());
        let progress = Progress { last: Mutex::new((-1.0, None)) };
        let on_progress = |p: f64| {
            if progress.due(p) {
                ipc::print_log(&format!("{title} Weight Download Progress"), &json!(p));
                let _ = app.run(200, &format!("download_progress_{kind}_weight"), json!({"weight_type": m.id, "progress": p}));
            }
        };
        let endpoint = app.config.get_str("HF_ENDPOINT");
        let failed = |reason: Option<&str>| {
            let mut details = json!({"weight_type": m.id, "source": download_source(m.local_endpoint.as_deref().unwrap_or(&endpoint))});
            if let Some(reason) = reason {
                details["reason"] = json!(reason);
                if reason == "disk_space" {
                    details["size"] = json!(weights::bytes_left(&app.config.env().path_local, m) + weights::DISK_MARGIN);
                }
            }
            let reply = errors::error_response(code, Value::Null, Some(details), None);
            app.model.startup_models.tell_failure(&app, &format!("error_{kind}_weight"), reply);
        };
        let log = |message: &str, detail: &str| ipc::print_log(message, &json!(detail));
        let loads: &dyn Fn(&std::path::Path) -> bool = match kind {
            "whisper" => &|dir| weights::weight_files_match(m, dir),
            "speech" | "llama" => &|p| weights::gguf_loads(m, p),
            _ => unreachable!(),
        };
        // shown before the first data, which can take minutes to come
        on_progress(1.0 - weights::bytes_left(&app.config.env().path_local, m) as f64 / m.size().max(1) as f64);
        let outcome = run_until_settled(&app.model.downloads, &m.id, &cancel, || {
            weights::fetch_model(&app.model.http, endpoint.trim_end_matches('/'), &app.config.env().path_local, m,
                                    loads, &cancel, &on_progress, &log)
        });
        match outcome {
            weights::Outcome::Done => {
                let ok = match kind {
                    "whisper" => whisper_weight_ok(&app, &m.id),
                    "speech" | "llama" => gguf_model_ok(&app, m),
                    _ => unreachable!(),
                };
                if ok {
                    downloaded(&app, m);
                } else {
                    // the catalog's files that do not load
                    failed(None);
                }
            }
            weights::Outcome::Failed(reason) => failed(Some(reason)),
            weights::Outcome::Cancelled => ipc::log(format!("{title} weight download cancelled: {}", m.id)),
        }
        outcome
    };
    if wait {
        job()
    } else {
        std::thread::spawn(job);
        weights::Outcome::Done
    }
}

/// The settings that say the weights of `m` are on this PC
pub(super) fn set_installed(app: &App, m: &weights::CatalogModel) {
    let kind = m.family.kind();
    if kind == "whisper" && app.config.get_str("WHISPER_WEIGHT_TYPE") == m.id {
        app.config.put_item("SELECTABLE_TRANSCRIPTION_ENGINE_STATUS", "Whisper", json!(true));
    }
    app.config.put_item(&format!("SELECTABLE_{}_WEIGHT_TYPE_DICT", kind.to_uppercase()), &m.id, json!(true));
}

/// The weights of `m` have come: told, and what waited for them uses them without a restart
pub(super) fn downloaded(app: &App, m: &weights::CatalogModel) {
    let kind = m.family.kind();
    app.model.startup_models.tell_installed(|| {
        set_installed(app, m);
        let _ = app.run(200, &format!("downloaded_{kind}_weight"), json!(m.id));
    });
    match kind {
        "llama" => app.llama.model_arrived(app, &m.id),
        // a side whose speech.cpp model does not know its language falls back to Whisper
        "whisper" => super::audio::follow_transcription_plans(app),
        _ => {}
    }
}

pub fn download_whisper_weight(app: &App, data: Data) -> Result<Reply> {
    download_weight(app, "whisper", &py_str(&data_or_null(data)), false);
    Ok(Reply::ok(true))
}

/// Started by the user only (a speech.cpp model is never downloaded at start-up)
pub fn download_speech_weight(app: &App, data: Data) -> Result<Reply> {
    download_weight(app, "speech", &py_str(&data_or_null(data)), false);
    Ok(Reply::ok(true))
}

pub fn download_llama_weight(app: &App, data: Data) -> Result<Reply> {
    Ok(match download_weight(app, "llama", &py_str(&data_or_null(data)), false) {
        weights::Outcome::Failed("license") => license_required(),
        _ => Reply::ok(true),
    })
}

/// The catalog: the models that can be downloaded (`size`: the bytes of all their files; `languages`:
/// of the speech.cpp models, the languages they recognize)
pub fn get_model_catalog(_: &App, _: Data) -> Result<Reply> {
    Ok(Reply::ok(weights::catalog().iter().filter(|m| m.family.kind() != "ctranslate2").map(|m| {
        let mut model = json!({"id": m.id, "family": m.family.name(), "size": m.size(), "license": m.license,
            "commercial_use": m.commercial_use, "author": m.author, "license_url": m.license_url,
            "notice_url": m.notice_url, "repo": m.weights.repo});
        if m.high_accuracy {
            model["high_accuracy"] = json!(true);
        }
        if m.family == weights::Family::Speech {
            model["languages"] = json!(m.speech_languages);
        }
        if m.family == weights::Family::NllbCpp {
            model["languages"] = json!(m.languages);
        }
        if let Some(details) = &m.license_details {
            model["license_details"] = json!(details);
        }
        model
    }).collect::<Vec<_>>()))
}

/// (the bytes of the files under `dir`, whether one is a `.part`): a linked folder is not entered
fn folder_usage(dir: &std::path::Path) -> (u64, bool) {
    let (mut bytes, mut partial) = (0, false);
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            let (b, p) = folder_usage(&entry.path());
            bytes += b;
            partial |= p;
        } else if kind.is_file() {
            bytes += entry.metadata().map(|m| m.len()).unwrap_or(0);
            partial |= entry.file_name().to_string_lossy().ends_with(".part");
        }
    }
    (bytes, partial)
}

/// The model is the one its family's setting selects; a speech.cpp model is in use while a side's local
/// transcription uses it (MIC_SPEECH_MODEL / SPEAKER_SPEECH_MODEL). Each GGUF selection is the
/// model for offline translation.
fn in_use(app: &App, m: &weights::CatalogModel) -> bool {
    let llama = app.config.get_str("SELECTED_LLAMA_MODEL");
    match m.family {
        weights::Family::Llama | weights::Family::NllbCpp => return llama == m.id,
        _ => {}
    }
    if m.family == weights::Family::Speech {
        return super::speech::side_models(app).contains(&m.id);
    }
    app.config.get_str(&format!("{}_WEIGHT_TYPE", m.family.kind().to_uppercase())) == m.id
}

/// The catalog's models on this PC: the bytes of their folders, installed (SELECTABLE_*_DICT),
/// a download left part way, selected, downloading
fn model_list(app: &App) -> Value {
    let root = &app.config.env().path_local;
    let downloads = app.model.downloads.lock().unwrap();
    Value::Array(weights::catalog().iter().filter(|m| m.family.kind() != "ctranslate2").map(|m| {
        let upper = m.family.kind().to_uppercase();
        let (bytes, partial) = folder_usage(&m.dir(root));
        json!({
            "id": m.id, "family": m.family.name(), "bytes": bytes,
            "installed": app.config.get(&format!("SELECTABLE_{upper}_WEIGHT_TYPE_DICT"))[&m.id] == json!(true),
            "partial": partial,
            "in_use": in_use(app, m),
            "downloading": downloads.contains_key(&m.id),
        })
    }).collect())
}

pub fn get_model_list(app: &App, _: Data) -> Result<Reply> {
    Ok(Reply::ok(model_list(app)))
}

/// Deletes a model of the catalog (its folder, named from the catalog only): not the selected one
/// nor one downloading. Answers the model list.
pub fn delete_model(app: &App, data: Data) -> Result<Reply> {
    let data = data_or_null(data);
    let Some(m) = data.as_str().and_then(weights::model).filter(|m| m.family.kind() != "ctranslate2") else {
        return Ok(errors::error("WEIGHT_UNKNOWN", data));
    };
    let upper = m.family.kind().to_uppercase();
    {
        // held while deleting: no download of it starts meanwhile
        let downloads = app.model.downloads.lock().unwrap();
        if downloads.contains_key(&m.id) || in_use(app, m) {
            return Ok(errors::error("WEIGHT_IN_USE", data));
        }
        let dir = m.dir(&app.config.env().path_local);
        let removed = if dir.exists() { std::fs::remove_dir_all(&dir) } else { Ok(()) };
        // part of it may be gone: not installed either way
        app.config.put_item(&format!("SELECTABLE_{upper}_WEIGHT_TYPE_DICT"), &m.id, json!(false));
        if let Err(e) = removed {
            logs::error("delete weight", &format!("{}: {e}", dir.display()));
            return Ok(errors::error_response("WEIGHT_DELETE_FAILED", data, Some(json!({"error": e.to_string()})), None));
        }
    }
    ipc::log(format!("Weight deleted: {}", m.id));
    Ok(Reply::ok(model_list(app)))
}

/// Stops the download of a model (at its next chunk; the .part is kept): false when none runs
pub fn cancel_weight_download(app: &App, data: Data) -> Result<Reply> {
    let id = py_str(&data_or_null(data));
    let downloads = app.model.downloads.lock().unwrap();
    let Some(cancel) = downloads.get(&id) else { return Ok(Reply::ok(false)) };
    cancel.store(true, Ordering::SeqCst);
    Ok(Reply::ok(true))
}

/// Where the weights come from: an https origin, kept as read back (no spaces around, no "/" at
/// the end, the host in lower case); anything else goes to the check as it was sent
pub fn set_hf_endpoint(app: &App, data: Data) -> Result<Reply> {
    let value = match data_or_null(data) {
        Value::String(s) => match reqwest::Url::parse(s.trim()) {
            Ok(url) if url.scheme() == "https" && url.username().is_empty() && url.password().is_none()
                && url.path() == "/" && url.query().is_none() && url.fragment().is_none() => {
                json!(url.origin().ascii_serialization())
            }
            _ => json!(s),
        },
        other => other,
    };
    super::basic::validated(app, "HF_ENDPOINT", value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telemetry_uses_only_selected_categories() {
        let app = super::super::test_app(9);
        let defaults = telemetry_start_props(&app);
        assert_eq!(defaults["device"], "vulkan");
        assert_eq!(defaults["vr_overlay"], "off");
        app.config.set("SELECTED_TAB_NO", json!("2")).unwrap();
        app.config.set("SELECTED_TRANSLATION_ENGINES", json!({"1":"CTranslate2", "2":"DeepL_API", "3":"CTranslate2"})).unwrap();
        app.config.set("UI_LANGUAGE", json!("ja")).unwrap();
        app.config.set("OVERLAY_VR_PANEL", json!(true)).unwrap();
        for (key, vendor) in [("SELECTED_TRANSLATION_COMPUTE_DEVICE", "amd"), ("SELECTED_TRANSCRIPTION_COMPUTE_DEVICE", "nvidia")] {
            app.config.put(key, json!({"device":"cuda", "vendor":vendor, "device_name":"private model"}));
        }
        let props = telemetry_start_props(&app);
        let expected = json!({"device":"amd", "transcription_device":"nvidia", "translation_engine":"DeepL_API",
            "transcription_engine":"Google", "ui_language":"ja", "vr_overlay":"on", "overlay_vr_panel": true,
            "overlay_small": false, "vr_panel_form": "history", "hint_words": false,
            "source_language": "Japanese", "target_languages": "English"});
        for (key, value) in expected.as_object().unwrap() {
            assert_eq!(&props[key], value, "{key}");
        }
        assert!(["none", "<8", "8-11", "12+"].contains(&props["vram"].as_str().unwrap()), "{props}");
        assert!(!props.to_string().contains("private"), "{props}");
        app.config.set("TRANSCRIPTION_HINT_WORDS", json!(["Alice"])).unwrap();
        assert_eq!(telemetry_start_props(&app)["hint_words"], true);
        app.config.put("SELECTED_TRANSLATION_ENGINES", json!({"2":"private text"}));
        assert_eq!(telemetry_start_props(&app)["translation_engine"], "unknown");
        // each side's engine and model; a Custom engine's URL and model are the user's own: never sent
        app.config.set("MIC_TRANSCRIPTION_ENGINE", json!("Whisper")).unwrap();
        app.config.set("SPEAKER_TRANSCRIPTION_ENGINE", json!("Custom_Whisper")).unwrap();
        app.config.put("TRANSCRIPTION_CUSTOM_URL", json!("http://private.example/v1"));
        app.config.put("SELECTED_CUSTOM_WHISPER_MODEL", json!("private-model"));
        let props = telemetry_start_props(&app);
        for (key, value) in [("mic_transcription_engine", "Whisper"), ("mic_transcription_model", "base"),
                             ("speaker_transcription_engine", "Custom_Whisper"), ("speaker_transcription_model", "custom"),
                             ("transcription_engine", "Whisper")] {
            assert_eq!(props[key], value, "{key}");
        }
        assert!(!props.to_string().contains("private"), "{props}");
        app.config.set("SPEAKER_TRANSCRIPTION_ENGINE", json!("Google")).unwrap();
        assert_eq!(telemetry_start_props(&app)["speaker_transcription_model"], "");
    }

    #[test]
    fn a_model_already_downloading_or_unknown_is_not_started() {
        let app = super::super::test_app(9);
        // one running, asked to stop: the start-up's retry (wait) leaves the stop as it is
        let running = Arc::new(AtomicBool::new(true));
        app.model.downloads.lock().unwrap().insert("tiny".into(), running.clone());
        assert_eq!(download_weight(&app, "whisper", "tiny", true), weights::Outcome::Done);
        assert!(running.load(Ordering::SeqCst), "the user's cancel stands");
        // the user asking again takes it back
        assert_eq!(download_weight(&app, "whisper", "tiny", false), weights::Outcome::Done);
        assert!(Arc::ptr_eq(&app.model.downloads.lock().unwrap()["tiny"], &running), "the running one kept");
        assert!(!running.load(Ordering::SeqCst), "its cancel taken back");
        // another model family is not accepted
        assert_eq!(download_weight(&app, "whisper", "hy-mt3-1.8b", true), weights::Outcome::Failed("unknown"));
        assert_eq!(download_weight(&app, "whisper", "nope", true), weights::Outcome::Failed("unknown"));
        assert_eq!(app.model.downloads.lock().unwrap().len(), 1);
        ipc::take_printed();
    }

    #[test]
    fn a_model_is_deleted_only_when_known_not_selected_and_not_downloading() {
        let app = super::super::test_app(9);
        let root = app.config.env().path_local.clone();
        let reply = |r: Reply| (r.status, r.result.get("error_code").cloned());
        assert_eq!(reply(delete_model(&app, Some(json!("../weights"))).unwrap()), (400, Some(json!("WEIGHT_UNKNOWN"))));
        assert_eq!(reply(delete_model(&app, Some(json!(1))).unwrap()), (400, Some(json!("WEIGHT_UNKNOWN"))));
        // selected
        assert_eq!(reply(delete_model(&app, Some(json!("base"))).unwrap()), (400, Some(json!("WEIGHT_IN_USE"))));
        // downloading
        app.model.downloads.lock().unwrap().insert("tiny".into(), Arc::default());
        assert_eq!(reply(delete_model(&app, Some(json!("tiny"))).unwrap()), (400, Some(json!("WEIGHT_IN_USE"))));
        assert!(cancel_weight_download(&app, Some(json!("tiny"))).unwrap().result == json!(true));
        assert!(app.model.downloads.lock().unwrap()["tiny"].load(std::sync::atomic::Ordering::SeqCst));
        assert!(cancel_weight_download(&app, Some(json!("small"))).unwrap().result == json!(false));
        app.model.downloads.lock().unwrap().clear();
        // a model there and not selected: its folder goes, the dict says false
        let dir = root.join("weights/whisper-ggml/tiny");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("model.bin.part"), b"xx").unwrap();
        app.config.put_item("SELECTABLE_WHISPER_WEIGHT_TYPE_DICT", "tiny", json!(true));
        let tiny = |list: &Value| list.as_array().unwrap().iter().find(|m| m["id"] == "tiny").unwrap().clone();
        let before = model_list(&app);
        assert_eq!(tiny(&before), json!({"id": "tiny", "family": "whisper", "bytes": 2, "installed": true, "partial": true,
                                         "in_use": false, "downloading": false}));
        let after = delete_model(&app, Some(json!("tiny"))).unwrap();
        assert_eq!(after.status, 200);
        assert_eq!((tiny(&after.result)["installed"].clone(), tiny(&after.result)["bytes"].clone()), (json!(false), json!(0)));
        assert!(!dir.exists() && root.join("weights/whisper-ggml").exists());
        // not there: fine
        assert_eq!(delete_model(&app, Some(json!("tiny"))).unwrap().status, 200);
        // a file that cannot go (held open without sharing): an error with the OS's, not installed any more
        let small = root.join("weights/whisper-ggml/small");
        std::fs::create_dir_all(&small).unwrap();
        use std::os::windows::fs::OpenOptionsExt;
        let held = std::fs::File::options().create(true).write(true).truncate(true).share_mode(0).open(small.join("model.bin")).unwrap();
        app.config.put_item("SELECTABLE_WHISPER_WEIGHT_TYPE_DICT", "small", json!(true));
        let failed = delete_model(&app, Some(json!("small"))).unwrap();
        assert_eq!((failed.status, failed.result["error_code"].clone()), (400, json!("WEIGHT_DELETE_FAILED")));
        assert!(failed.result["details"]["error"].as_str().is_some_and(|e| !e.is_empty()), "{}", failed.result);
        assert_eq!(app.config.get("SELECTABLE_WHISPER_WEIGHT_TYPE_DICT")["small"], json!(false));
        drop(held);
        ipc::take_printed();
    }

    #[test]
    fn retired_whisper_files_do_not_appear_in_the_model_inventory() {
        let app = super::super::test_app(9);
        let root = &app.config.env().path_local;
        for id in ["large-v1", "large-v2"] {
            let dir = root.join("weights/whisper-ggml").join(id);
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join(format!("ggml-{id}.bin"));
            std::fs::write(&file, b"old model file").unwrap();

            let list = get_model_list(&app, None).unwrap().result;
            assert!(list.as_array().unwrap().iter().all(|m| m["id"] != id));
            let reply = delete_model(&app, Some(json!(id))).unwrap();
            assert_eq!(reply.result["error_code"], "WEIGHT_UNKNOWN");
            assert!(file.is_file());
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn a_cancel_taken_back_runs_the_download_again_and_one_that_stands_takes_it_out() {
        let downloads: Downloads = Mutex::default();
        let cancel = Arc::new(AtomicBool::new(false));
        downloads.lock().unwrap().insert("tiny".into(), cancel.clone());
        // stopped, then asked again before it ended: once more
        let mut runs = 0;
        let outcome = run_until_settled(&downloads, "tiny", &cancel, || {
            runs += 1;
            if runs == 1 {
                cancel.store(true, Ordering::SeqCst);
                cancel.store(false, Ordering::SeqCst);
                weights::Outcome::Cancelled
            } else {
                weights::Outcome::Done
            }
        });
        assert_eq!((outcome, runs), (weights::Outcome::Done, 2));
        assert!(downloads.lock().unwrap().contains_key("tiny"), "taken out by its Registered, not here");
        // a cancel that stands: out of the table at once
        cancel.store(true, Ordering::SeqCst);
        assert_eq!(run_until_settled(&downloads, "tiny", &cancel, || weights::Outcome::Cancelled), weights::Outcome::Cancelled);
        assert!(downloads.lock().unwrap().is_empty());
        // another download of the same model in the table is not taken out
        let other = Arc::new(AtomicBool::new(false));
        downloads.lock().unwrap().insert("tiny".into(), other.clone());
        run_until_settled(&downloads, "tiny", &cancel, || weights::Outcome::Cancelled);
        assert!(Arc::ptr_eq(&downloads.lock().unwrap()["tiny"], &other));
    }

    #[test]
    fn after_a_cancel_a_new_request_downloads_again_and_tells_its_end() {
        let app_cell: Arc<std::sync::OnceLock<std::sync::Weak<App>>> = Arc::default();
        let (cell, requests) = (app_cell.clone(), Arc::new(std::sync::atomic::AtomicUsize::new(0)));
        let counted = requests.clone();
        let root = super::super::test_server(move |_| {
            // the first request is cancelled while it comes, the next one is not found
            if counted.fetch_add(1, Ordering::SeqCst) == 0 {
                let app = cell.get().unwrap().upgrade().unwrap();
                assert_eq!(cancel_weight_download(&app, Some(json!("tiny"))).unwrap().result, json!(true));
                return (200, vec![b'x'; 10]);
            }
            (404, b"not found".to_vec())
        });
        let app = super::super::test_app_with(9, crate::net::Http::redirected(&root).unwrap());
        app_cell.set(app.me()).unwrap();
        ipc::take_printed();
        assert_eq!(download_weight(&app, "whisper", "tiny", true), weights::Outcome::Cancelled);
        let printed = ipc::take_printed();
        assert!(!printed.iter().any(|p| p["endpoint"].as_str().is_some_and(|e| e.contains("weight") && !e.contains("progress"))),
                "a cancel tells nothing: {printed:?}");
        assert!(app.model.downloads.lock().unwrap().is_empty());
        // asked again: it runs, and its end comes (here the failure, with the model and why)
        assert_eq!(download_weight(&app, "whisper", "tiny", true), weights::Outcome::Failed("not_found"));
        let printed = ipc::take_printed();
        let error = printed.iter().find(|p| p["endpoint"] == "/run/error_whisper_weight").unwrap_or_else(|| panic!("{printed:?}"));
        assert_eq!(error["status"], json!(400));
        assert_eq!(error["result"]["error_code"], json!("WEIGHT_WHISPER_DOWNLOAD"));
        assert_eq!(error["result"]["data"], Value::Null);
        assert_eq!(error["result"]["details"], json!({"weight_type": "tiny", "reason": "not_found", "source": "huggingface"}));
        assert_eq!(requests.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn hf_endpoint_is_kept_as_read_back() {
        let app = super::super::test_app(9);
        assert_eq!(set_hf_endpoint(&app, Some(json!("  https://HF-Mirror.com/  "))).unwrap().result, json!("https://hf-mirror.com"));
        assert_eq!(set_hf_endpoint(&app, Some(json!("https://example.com:443"))).unwrap().result, json!("https://example.com"));
        for sent in ["https://example.com/x", "http://Example.com/", "https://:p@a.com"] {
            let bad = set_hf_endpoint(&app, Some(json!(sent))).unwrap();
            assert_eq!((bad.status, bad.result["data"].clone()), (400, json!(sent)), "{sent}");
        }
        assert_eq!(app.config.get("HF_ENDPOINT"), json!("https://example.com"));
        ipc::take_printed();
    }

    #[test]
    fn every_downloadable_model_exposes_its_license_and_a_fixed_text_url() {
        let catalog = get_model_catalog(&super::super::test_app(9), None).unwrap().result;
        let rows = catalog.as_array().unwrap();
        assert_eq!(rows.len(), 21);
        let pinned_file = regex::Regex::new(r"^https://(github\.com|huggingface\.co)/[^/]+/[^/]+/blob/[0-9a-f]{40}/.+$").unwrap();
        for row in rows {
            let id = &row["id"];
            for key in ["license", "author"] {
                assert!(row[key].as_str().is_some_and(|value| !value.trim().is_empty()), "{id}: {key}");
            }
            assert!(matches!(row["commercial_use"].as_str(), Some("non_commercial" | "conditional" | "allowed")), "{id}: commercial use");
            let url = row["license_url"].as_str().expect("license URL");
            assert!(pinned_file.is_match(url) || matches!(url, "https://creativecommons.org/licenses/by-nc/4.0/legalcode.en"
                | "https://creativecommons.org/licenses/by/4.0/legalcode.en"), "{id}: {url}");
            if let Some(notice_url) = row["notice_url"].as_str() {
                assert!(pinned_file.is_match(notice_url), "{id}: {notice_url}");
            }
        }
    }

    #[test]
    fn the_catalog_answers_the_sizes_and_licenses() {
        let catalog = get_model_catalog(&super::super::test_app(9), None).unwrap().result;
        let rows = catalog.as_array().unwrap();
        assert_eq!(rows.len(), 21);
        assert!(rows.iter().all(|m| !matches!(m["family"].as_str(), Some("m2m100" | "nllb"))));
        let nllb_cpp = catalog.as_array().unwrap().iter().find(|m| m["id"] == "nllb-200-distilled-600m-q4_k_m").unwrap();
        assert_eq!(nllb_cpp["family"], "nllb-cpp");
        assert_eq!(nllb_cpp["size"], 451_831_360);
        assert_eq!(nllb_cpp["languages"], "nllb-200-distilled-600M-ct2-int8");
        let haas = catalog.as_array().unwrap().iter().find(|m| m["id"] == "haas-ja-v1.0").unwrap();
        assert_eq!((haas["family"].clone(), haas["size"].clone()), (json!("speech"), json!(656_381_472)));
        // the languages of the speech.cpp models only
        assert_eq!(haas["languages"], json!(["Japanese"]));
        let cohere = catalog.as_array().unwrap().iter().find(|m| m["id"] == "cohere-transcribe-2.0").unwrap();
        assert_eq!(cohere["high_accuracy"], true);
        assert_eq!((cohere["family"].clone(), cohere["license"].clone(), cohere["size"].clone()),
                   (json!("speech"), json!("Apache-2.0"), json!(2_294_619_296_u64)));
        assert_eq!(cohere["languages"].as_array().unwrap().len(), 14);
        let cohere_q4k = catalog.as_array().unwrap().iter().find(|m| m["id"] == "cohere-transcribe-2.0-q4k").unwrap();
        assert!(cohere_q4k.get("high_accuracy").is_none());
        assert_eq!((cohere_q4k["family"].clone(), cohere_q4k["license"].clone(), cohere_q4k["size"].clone()),
                   (json!("speech"), json!("Apache-2.0"), json!(1_223_161_888_u64)));
        assert_eq!(cohere_q4k["languages"].as_array().unwrap().len(), 14);
        let cohere_nano = catalog.as_array().unwrap().iter().find(|m| m["id"] == "cohere-transcribe-2.0-nano").unwrap();
        assert_eq!((cohere_nano["family"].clone(), cohere_nano["size"].clone()), (json!("speech"), json!(493_259_520_u64)));
    }

    #[test]
    fn llama_weight_uses_its_own_download_and_error_endpoint() {
        let root = super::super::test_server(|_| (404, b"not found".to_vec()));
        let app = super::super::test_app_with(9, crate::net::Http::redirected(&root).unwrap());
        assert_eq!(download_weight(&app, "llama", "base", true), weights::Outcome::Failed("unknown"));
        assert_eq!(download_weight(&app, "llama", "hy-mt3-1.8b", true), weights::Outcome::Failed("not_found"));
        let printed = ipc::take_printed();
        let error = printed.iter().find(|p| p["endpoint"] == "/run/error_llama_weight").unwrap();
        assert_eq!(error["result"]["error_code"], "WEIGHT_LLAMA_DOWNLOAD");
        assert_eq!(error["result"]["details"]["weight_type"], "hy-mt3-1.8b");
    }

    /// A source that never answers must not look like an ordinary start
    #[test]
    fn a_download_shows_how_far_it_is_before_any_data() {
        let root = super::super::test_server(|_| (404, vec![]));
        let app = super::super::test_app_with(9, crate::net::Http::redirected(&root).unwrap());
        let m = weights::model("tiny").unwrap();
        let first = || {
            download_weight(&app, "whisper", "tiny", true);
            ipc::take_printed().into_iter().find(|p| p["endpoint"] == "/run/download_progress_whisper_weight").map(|p| p["result"].clone())
        };
        assert_eq!(first(), Some(json!({"weight_type": "tiny", "progress": 0.0})));
        let dir = m.dir(&app.config.env().path_local);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{}.part", m.weights.files[0].path)), vec![0; m.size() as usize / 10]).unwrap();
        let progress = first().unwrap()["progress"].as_f64().unwrap();
        assert!((progress - 0.1).abs() < 1e-6, "{progress}");
    }

    /// A speech.cpp model is its own family: the other families' ids are refused, a failure is told
    /// with its own endpoint and error code, and the model list shows it
    #[test]
    fn a_speech_model_is_downloaded_apart_from_the_other_families() {
        let root = super::super::test_server(|_| (404, b"not found".to_vec()));
        let app = super::super::test_app_with(9, crate::net::Http::redirected(&root).unwrap());
        assert_eq!(download_weight(&app, "speech", "base", true), weights::Outcome::Failed("unknown"));
        assert_eq!(download_weight(&app, "whisper", "haas-ja-v1.0", true), weights::Outcome::Failed("unknown"));
        assert_eq!(download_weight(&app, "ctranslate2", "haas-ja-v1.0", true), weights::Outcome::Failed("unknown"));
        ipc::take_printed();
        assert_eq!(download_weight(&app, "speech", "haas-ja-v1.0", true), weights::Outcome::Failed("not_found"));
        let printed = ipc::take_printed();
        let error = printed.iter().find(|p| p["endpoint"] == "/run/error_speech_weight").unwrap_or_else(|| panic!("{printed:?}"));
        assert_eq!(error["result"]["error_code"], json!("WEIGHT_SPEECH_DOWNLOAD"));
        assert_eq!(error["result"]["details"], json!({"weight_type": "haas-ja-v1.0", "reason": "not_found", "source": "huggingface"}));
        let list = model_list(&app);
        let haas = list.as_array().unwrap().iter().find(|m| m["id"] == "haas-ja-v1.0").unwrap();
        assert_eq!((haas["family"].clone(), haas["installed"].clone(), haas["in_use"].clone()), (json!("speech"), json!(false), json!(false)));
        assert!(!speech_weight_ok(&app, "haas-ja-v1.0") && !speech_weight_ok(&app, "base"));
        ipc::take_printed();
    }

    /// A speech.cpp model is in use while a side's local transcription uses it: then it cannot be deleted
    #[test]
    fn a_speech_model_is_in_use_while_a_side_uses_it() {
        use super::super::speech::{set_mic_speech_model, set_speaker_speech_model};
        let app = super::super::test_app(9);
        let _model = super::super::speech::fake::Model::install(&app);
        let in_use = |app: &App| {
            let list = model_list(app);
            list.as_array().unwrap().iter().find(|m| m["id"] == "haas-ja-v1.0").unwrap()["in_use"].clone()
        };
        assert_eq!(in_use(&app), json!(false));
        set_mic_speech_model(&app, Some(json!("haas-ja-v1.0"))).unwrap();
        // the microphone's engine is not local transcription: not used
        assert_eq!(in_use(&app), json!(false));
        app.config.set("MIC_TRANSCRIPTION_ENGINE", json!("Whisper")).unwrap();
        assert_eq!(in_use(&app), json!(true));
        let refused = delete_model(&app, Some(json!("haas-ja-v1.0"))).unwrap();
        assert_eq!((refused.status, refused.result["error_code"].clone()), (400, json!("WEIGHT_IN_USE")));
        assert!(speech_weight_ok(&app, "haas-ja-v1.0"));
        // another family's selected model is in use whatever that setting is
        let whisper = delete_model(&app, Some(json!(app.config.get_str("WHISPER_WEIGHT_TYPE")))).unwrap();
        assert_eq!(whisper.result["error_code"], json!("WEIGHT_IN_USE"));
        set_mic_speech_model(&app, Some(json!(""))).unwrap();
        assert_eq!(in_use(&app), json!(false));
        // the speaker's counts too
        app.config.set("SPEAKER_TRANSCRIPTION_ENGINE", json!("Whisper")).unwrap();
        set_speaker_speech_model(&app, Some(json!("haas-ja-v1.0"))).unwrap();
        assert_eq!(in_use(&app), json!(true));
        set_speaker_speech_model(&app, Some(json!(""))).unwrap();
        assert_eq!(in_use(&app), json!(false));
        let deleted = delete_model(&app, Some(json!("haas-ja-v1.0"))).unwrap();
        assert_eq!(deleted.status, 200);
        assert!(!speech_weight_ok(&app, "haas-ja-v1.0"));
        // a side may use a model that is not installed (the UI then offers the download)
        assert_eq!(set_mic_speech_model(&app, Some(json!("haas-ja-v1.0"))).unwrap().result, json!("haas-ja-v1.0"));
        ipc::take_printed();
    }

    #[test]
    fn unique_as_python() {
        assert_eq!(unique(&json!(["test", "テスト", "test"])).unwrap(), [json!("test"), json!("テスト")]);
        assert_eq!(unique(&json!("aba")).unwrap(), [json!("a"), json!("b")]);
        assert_eq!(unique(&json!([1, true, 1.0, 2])).unwrap(), [json!(1), json!(2)]);
        assert!(unique(&json!([[1]])).is_err());
        assert!(unique(&json!(null)).is_err());
        assert!(unique(&json!({"a": 1})).is_err());
    }
}
