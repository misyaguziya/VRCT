//! The settings (config.py: Config).
//!
//! The 156 properties, their order, kinds, types, how they are saved and their defaults come from
//! native/data/config_schema.json (written from config.py by native/reference/export_config_schema.py);
//! only the checks are here, by property name. Values are kept as the JSON the UI and config.json
//! use, with Python's semantics: an `int` property takes a bool too (isinstance), None passes the
//! type check, a check that raises rejects.
//!
//! config.json: the serialized properties in their declared order, json.dump(indent=4,
//! ensure_ascii=False), written to a temporary file then renamed. A change is saved 2 s after the
//! last one (debounce) or at once (immediate_save).
use crate::{logs, pyjson};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

const SCHEMA: &str = include_str!("../../data/config_schema.json");
const DEBOUNCE: Duration = Duration::from_secs(2);
/// How long a config.json that another program holds (a virus scanner) is tried again at the start
const READ_AGAIN_FOR: Duration = Duration::from_secs(2);
const RENAME_AGAIN_FOR: Duration = Duration::from_millis(500);
/// No delete sharing can look like a real permissions problem. Keep this wait shorter.
const RENAME_ACCESS_DENIED_FOR: Duration = Duration::from_millis(150);
/// How many config.old-<n>.json there can be
const KEPT_CONFIGS: usize = 10;
/// The suffixes a beta / release-candidate version has (the installer's .onInit decides the same way)
const BETA_MARKERS: [&str; 2] = ["-beta", "-rc"];
/// The audio hosts of the Python backend's PortAudio: the Rust backend has WASAPI only, they move there
const PORTAUDIO_HOSTS: [&str; 4] = ["MME", "Windows DirectSound", "Windows WDM-KS", "Windows WASAPI"];
pub const RUST_HOST_NAME: &str = "Windows WASAPI";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Type {
    Bool,
    Int,
    Float,
    Str,
    Dict,
    List,
}

/// A property of the schema
#[derive(Debug)]
pub struct Prop {
    pub name: String,
    validated: bool,
    types: Vec<Type>,
    /// a fixed list of allowed values, or a check (by name, in `allowed`)
    allowed_list: Option<Vec<Value>>,
    has_allowed: bool,
    pub readonly: bool,
    pub serialize: bool,
    pub immediate_save: bool,
    /// None: depends on the PC (Env)
    default: Option<Value>,
}

fn schema() -> &'static (Vec<Prop>, HashMap<String, usize>) {
    static SCHEMA_PROPS: OnceLock<(Vec<Prop>, HashMap<String, usize>)> = OnceLock::new();
    SCHEMA_PROPS.get_or_init(|| {
        let v: Value = serde_json::from_str(SCHEMA).expect("config_schema.json");
        let props: Vec<Prop> = v["properties"].as_array().unwrap().iter().map(|p| {
            let types = p["type"].as_array().map(|t| t.iter().map(|n| match n.as_str().unwrap() {
                "bool" => Type::Bool,
                "int" => Type::Int,
                "float" => Type::Float,
                "str" => Type::Str,
                "dict" => Type::Dict,
                "list" => Type::List,
                other => panic!("config_schema.json: type {other}"),
            }).collect()).unwrap_or_default();
            Prop {
                name: p["name"].as_str().unwrap().into(),
                validated: p["kind"] == "validated",
                types,
                allowed_list: p["allowed"].as_array().cloned(),
                has_allowed: p["allowed"] == "callable",
                readonly: p["readonly"].as_bool().unwrap_or(false),
                serialize: p["serialize"].as_bool().unwrap_or(true),
                immediate_save: p["immediate_save"].as_bool().unwrap_or(false),
                default: p.get("default").cloned(),
            }
        }).collect();
        let index = props.iter().enumerate().map(|(i, p)| (p.name.clone(), i)).collect();
        (props, index)
    })
}

pub fn props() -> &'static [Prop] {
    &schema().0
}

/// The schema's default of `name` (None: no such property, or the default depends on the PC)
pub fn default_of(name: &str) -> Option<&'static Value> {
    let (props, index) = schema();
    props[*index.get(name)?].default.as_ref()
}

/// The microphones by host and the speakers, for the device checks (the device manager's lists)
#[derive(Clone, Debug, Default)]
pub struct DeviceLists {
    pub mic: Vec<(String, Vec<String>)>,
    pub speaker: Vec<String>,
}

/// What the defaults and checks need from the PC
pub struct Env {
    /// config.json, logs/ and the weights are here (the executable's folder)
    pub path_local: PathBuf,
    /// getComputeDeviceList(): CPU first
    pub compute_devices: Vec<Value>,
    /// the default microphone (host, device) and speaker
    pub default_mic: (String, String),
    pub default_speaker: String,
    pub devices: Arc<dyn Fn() -> DeviceLists + Send + Sync>,
    /// transcription_lang (language -> country -> engine -> code), for the language checks
    pub transcription_lang: Value,
    /// a new WEBSOCKET_AUTH_TOKEN (secrets.token_urlsafe(32))
    pub new_token: fn() -> String,
}

/// A value the check rejected (ConfigValidationError): which property and the value
#[derive(Clone, PartialEq)]
pub struct Rejected {
    pub name: String,
    pub value: Value,
}

impl Rejected {
    fn is_secret(&self) -> bool {
        matches!(self.name.as_str(), "AUTH_KEYS" | "TRANSCRIPTION_AUTH_KEYS" | "WEBSOCKET_AUTH_TOKEN")
    }

    /// The existing message for an IPC response whose secret data is masked separately in logs.
    pub(crate) fn response_message(&self) -> String {
        format!("Invalid value for {}: {}", self.name, pyjson::repr(&self.value))
    }
}

impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.is_secret() {
            write!(f, "Invalid value for {}", self.name)
        } else {
            f.write_str(&self.response_message())
        }
    }
}

impl std::fmt::Debug for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut debug = f.debug_struct("Rejected");
        debug.field("name", &self.name);
        if !self.is_secret() {
            debug.field("value", &self.value);
        }
        debug.finish()
    }
}

impl std::error::Error for Rejected {}

struct Inner {
    env: Env,
    values: Mutex<Vec<Value>>,
    /// config.json was there but not read at the start: the next save writes it even with nothing changed
    unread: AtomicBool,
    /// when the debounced save is due
    save_at: Mutex<Option<Instant>>,
    save_due: Condvar,
    /// this run's settings as saved last (before the first save: config.json as it was read, or the defaults
    /// when it was there and could not be). What differs from them is this run's change; held while config.json is written
    saved: Mutex<Map<String, Value>>,
    /// the debounced saves wait until this is false
    #[cfg(test)]
    held: AtomicBool,
}

/// The settings (cheap to clone, shared)
#[derive(Clone)]
pub struct Config(Arc<Inner>);

// ------------------------------------------------------------------------------------- Python semantics

/// isinstance(value, types): a bool is an int too; None always passes (ManagedProperty)
fn is_instance(value: &Value, types: &[Type]) -> bool {
    types.iter().any(|t| match t {
        Type::Bool => value.is_boolean(),
        Type::Int => value.is_boolean() || value.as_number().is_some_and(|n| !n.is_f64()),
        Type::Float => value.as_number().is_some_and(|n| n.is_f64()),
        Type::Str => value.is_string(),
        Type::Dict => value.is_object(),
        Type::List => value.is_array(),
    })
}

/// A number as Python compares it (True == 1)
fn py_number(v: &Value) -> Option<f64> {
    match v {
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

/// Python's ==
pub fn py_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(a, b)| py_eq(a, b)),
        (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| py_eq(v, w))),
        _ => match (py_number(a), py_number(b)) {
            (Some(x), Some(y)) => x == y,
            _ => a == b,
        },
    }
}

fn contains(list: &Value, value: &Value) -> bool {
    match list {
        Value::Array(items) => items.iter().any(|i| py_eq(i, value)),
        // `in` a dict's keys
        Value::Object(map) => value.as_str().is_some_and(|k| map.contains_key(k)),
        _ => false,
    }
}

fn is_int(v: &Value) -> bool {
    is_instance(v, &[Type::Int])
}

fn is_number(v: &Value) -> bool {
    is_instance(v, &[Type::Int, Type::Float])
}

/// float(v)
fn to_float(v: &Value) -> Value {
    json!(py_number(v).unwrap_or(0.0))
}

// ------------------------------------------------------------------------------------- the checks

/// The values the checks read (`inst.X`)
pub struct View<'a> {
    values: &'a [Value],
    env: &'a Env,
}

impl View<'_> {
    pub fn get(&self, name: &str) -> &Value {
        &self.values[schema().1[name]]
    }
}

/// The allowed-values checks (ManagedProperty's `allowed` callables). None: no such check.
fn allowed(name: &str, v: &Value, c: &View) -> Option<bool> {
    let in_list = |list: &str| contains(c.get(list), v);
    // _allowed_in_populated: an empty / unset list allows anything, as does None
    let in_populated = |list: &str| {
        let l = c.get(list);
        l.as_array().is_none_or(|a| a.is_empty()) || v.is_null() || contains(l, v)
    };
    let number_in = |low: f64, high: f64| py_number(v).is_some_and(|n| low <= n && n <= high);
    Some(match name {
        "SEND_MESSAGE_BUTTON_TYPE" => in_list("SEND_MESSAGE_BUTTON_TYPE_LIST"),
        "UI_LANGUAGE" => in_list("SELECTABLE_UI_LANGUAGE_LIST"),
        "WEBSOCKET_HOST" => v.as_str().and_then(|s| s.parse::<std::net::IpAddr>().ok()).is_some_and(|ip| !ip.is_unspecified()),
        "SELECTED_TAB_NO" => in_list("SELECTABLE_TAB_NO_LIST"),
        "MIC_TRANSCRIPTION_ENGINE" | "SPEAKER_TRANSCRIPTION_ENGINE" => in_list("SELECTABLE_TRANSCRIPTION_ENGINE_LIST"),
        "SELECTED_RELEASE_CHANNEL" => in_list("SELECTABLE_RELEASE_CHANNEL_LIST"),
        "WHISPER_WEIGHT_TYPE" => in_list("SELECTABLE_WHISPER_WEIGHT_TYPE_LIST"),
        "SELECTED_LLAMA_MODEL" => in_list("SELECTABLE_LLAMA_WEIGHT_TYPE_LIST"),
        // a side's local transcription model: "" for the Whisper weight, else a speech.cpp model of the catalog (installed or not)
        "MIC_SPEECH_MODEL" | "SPEAKER_SPEECH_MODEL" => v == "" || v.as_str().and_then(crate::weights::speech_model).is_some(),
        "TRANSCRIPTION_FALLBACK_ENGINE" => v.as_str().is_some_and(|e| crate::app::speech::FALLBACK_ENGINES.contains(&e)),
        "SELECTED_PLAMO_MODEL" => in_populated("SELECTABLE_PLAMO_MODEL_LIST"),
        "SELECTED_GEMINI_MODEL" => in_populated("SELECTABLE_GEMINI_MODEL_LIST"),
        "SELECTED_OPENAI_MODEL" => in_populated("SELECTABLE_OPENAI_MODEL_LIST"),
        "SELECTED_GROQ_MODEL" => in_populated("SELECTABLE_GROQ_MODEL_LIST"),
        "SELECTED_OPENROUTER_MODEL" => in_populated("SELECTABLE_OPENROUTER_MODEL_LIST"),
        "SELECTED_LMSTUDIO_MODEL" => in_populated("SELECTABLE_LMSTUDIO_MODEL_LIST"),
        "SELECTED_OPENAI_COMPATIBLE_MODEL" => in_populated("SELECTABLE_OPENAI_COMPATIBLE_MODEL_LIST"),
        "SELECTED_OLLAMA_MODEL" => in_populated("SELECTABLE_OLLAMA_MODEL_LIST"),
        "SELECTED_GROQ_WHISPER_MODEL" => in_populated("SELECTABLE_GROQ_WHISPER_MODEL_LIST"),
        "SELECTED_OPENAI_WHISPER_MODEL" => in_populated("SELECTABLE_OPENAI_WHISPER_MODEL_LIST"),
        "SELECTED_CUSTOM_WHISPER_MODEL" => in_populated("SELECTABLE_CUSTOM_WHISPER_MODEL_LIST"),
        "SELECTED_DEEPGRAM_MODEL" => in_populated("SELECTABLE_DEEPGRAM_MODEL_LIST"),
        "OCR_SOURCE_LANGUAGE" => in_list("SELECTABLE_OCR_SOURCE_LANGUAGE_LIST"),
        // len(None) raises: rejected
        "OCR_WINDOW_TITLE" => v.as_str().is_some_and(|s| !s.is_empty()),
        "OCR_POLL_INTERVAL_MS" => number_in(100.0, 5000.0),
        "OCR_MIN_CONFIDENCE" => number_in(0.1, 0.99),
        "OCR_BUBBLE_MIN_TEXT_LENGTH" => number_in(1.0, 50.0),
        // the VR keyboard (below it, it could not be found again in VR)
        "KEYBOARD_OPACITY" => number_in(0.2, 1.0),
        // the keyboard's width (m) as last made in VR: the widths a grab can make (vrct-overlay)
        "KEYBOARD_WIDTH" => number_in(0.05, 3.0),
        // percent of the keys' own sound
        "KEYBOARD_KEY_SOUND_VOLUME" => number_in(0.0, 100.0),
        // the trigger depth (percent) that presses the keyboard's keys; 0: SteamVR's click. Not to 100:
        // a trigger that never reads 1.0 could then press nothing, this setting included (it is on the keyboard)
        "KEYBOARD_TRIGGER_DEPTH" => v.as_u64().is_some_and(|n| n == 0 || (5..=95).contains(&n)),
        // the lasers tilted up from the controllers' tips (degrees), to point where VRChat's do
        "OVERLAY_VR_LASER_PITCH" => number_in(-30.0, 30.0),
        // where the weights come from (a mirror of the Hub): https only, an origin (a "/" after it is dropped where used)
        "HF_ENDPOINT" => v.as_str().and_then(|s| reqwest::Url::parse(s).ok()).is_some_and(|u| {
            u.scheme() == "https" && u.host_str().is_some() && u.username().is_empty() && u.password().is_none()
                && u.path() == "/" && u.query().is_none() && u.fragment().is_none()
        }),
        _ => return None,
    })
}

const POSITION_KEYS: [&str; 6] = ["x_pos", "y_pos", "z_pos", "x_rotation", "y_rotation", "z_rotation"];

/// _overlay_small_validator / _overlay_large_validator: the same keys; a bad entry keeps its value
fn overlay_log_settings(v: &Value, current: &Value) -> Option<Value> {
    let (map, cur) = (v.as_object()?, current.as_object()?);
    // locked was added later: a setting saved without it keeps its position, locked off
    let mut map = map.clone();
    map.entry("locked").or_insert(json!(false));
    if map.len() != cur.len() || !map.keys().all(|k| cur.contains_key(k)) {
        return None;
    }
    let mut new = cur.clone();
    for (k, x) in &map {
        let k = k.as_str();
        if (k == "locked" && x.is_boolean()) || (k == "tracker" && x.as_str().is_some_and(|t| ["HMD", "LeftHand", "RightHand"].contains(&t))) {
            new.insert(k.into(), x.clone());
        } else if (POSITION_KEYS.contains(&k) || k == "opacity" || k == "ui_scaling") && is_number(x) {
            new.insert(k.into(), to_float(x));
        } else if (k == "display_duration" || k == "fadeout_duration") && is_int(x) {
            new.insert(k.into(), x.clone());
        }
    }
    Some(Value::Object(new))
}

/// _validate_overlay_vr_window: known keys only (missing ones keep their value); Playspace too
fn overlay_vr_window(v: &Value, current: &Value) -> Option<Value> {
    let (map, cur) = (v.as_object()?, current.as_object()?);
    if !map.keys().all(|k| cur.contains_key(k)) {
        return None;
    }
    let mut new = cur.clone();
    for (k, x) in map {
        let k = k.as_str();
        if (k == "tracker" && x.as_str().is_some_and(|t| ["HMD", "LeftHand", "RightHand", "Playspace"].contains(&t)))
            || ((k == "locked" || k == "placed") && x.is_boolean())
        {
            new.insert(k.into(), x.clone());
        } else if (POSITION_KEYS.contains(&k) || k == "opacity" || k == "ui_scaling") && is_number(x) {
            new.insert(k.into(), to_float(x));
        } else if ["display_duration", "fadeout_duration", "width", "height", "font_size"].contains(&k) && is_int(x) && !x.is_boolean() {
            new.insert(k.into(), x.clone());
        }
    }
    Some(Value::Object(new))
}

/// The log window's subtitle forms: some of the forms, each with some of its keys (the others keep
/// their value: a move in VR is not undone by a change made elsewhere)
fn overlay_vr_subtitles(v: &Value, current: &Value) -> Option<Value> {
    use vrct_overlay::layout::{PANEL_OPACITY_RANGE, PANEL_SIZE_RANGE, SUBTITLE_FONT_SIZE_RANGE, SUBTITLE_MIN_HEIGHT, WIDTH_RANGE_M};
    let (map, cur) = (v.as_object()?, current.as_object()?);
    // a value out of its range keeps the old one, as one of another type does
    let in_range = |k: &str, x: &Value| {
        let Some(n) = py_number(x) else { return true };
        let ((min_w, _), (max_w, max_h)) = PANEL_SIZE_RANGE;
        match k {
            "opacity" => (PANEL_OPACITY_RANGE.0..=PANEL_OPACITY_RANGE.1).contains(&n),
            "display_duration" | "fadeout_duration" => n >= 0.0,
            // the widths a grab can make
            "ui_scaling" => (WIDTH_RANGE_M.0..=WIDTH_RANGE_M.1).contains(&n),
            "width" => (min_w as f64..=max_w as f64).contains(&n),
            "height" => (SUBTITLE_MIN_HEIGHT as f64..=max_h as f64).contains(&n),
            "font_size" => (SUBTITLE_FONT_SIZE_RANGE.0 as f64..=SUBTITLE_FONT_SIZE_RANGE.1 as f64).contains(&n),
            _ => true,
        }
    };
    let mut new = cur.clone();
    for (form, x) in map {
        let x = x.as_object()?.iter().filter(|(k, x)| in_range(k, x)).map(|(k, x)| (k.clone(), x.clone())).collect();
        new.insert(form.clone(), overlay_vr_window(&Value::Object(x), cur.get(form)?)?);
    }
    Some(Value::Object(new))
}

/// validateDictStructure: the same keys all the way down, each value of its type
fn dict_structure(v: &Value, structure: &Value) -> bool {
    let (Some(map), Some(st)) = (v.as_object(), structure.as_object()) else { return false };
    if map.len() != st.len() || !map.keys().all(|k| st.contains_key(k)) {
        return false;
    }
    st.iter().all(|(k, t)| match t {
        Value::Object(_) => dict_structure(&map[k], t),
        Value::String(t) => match t.as_str() {
            "str" => map[k].is_string(),
            "bool" => map[k].is_boolean(),
            _ => false,
        },
        _ => false,
    })
}

/// The selected languages (_selected_your_languages_validator / _selected_target_languages_validator):
/// an entry with an unknown language / country or a non-bool enable keeps its old value
fn selected_languages(v: &Value, old: &Value, lang: &Value, loading: bool) -> Option<Value> {
    let map = v.as_object()?;
    let mut new = Map::new();
    for (k0, v0) in map {
        // v0.items() on a non-dict raises: rejected
        let entries = v0.as_object()?;
        let mut inner = Map::new();
        for (k1, v1) in entries {
            let get = |key: &str| v1.as_object().and_then(|o| o.get(key)).cloned().unwrap_or(Value::Null);
            if !v1.is_object() {
                return None;
            }
            let (language, country, enable) = (get("language"), get("country"), get("enable"));
            let known = match (language.as_str(), country.as_str()) {
                (Some(name), Some(region)) => match lang.get(name) {
                    Some(countries) => countries.get(region).is_some(),
                    // Retain a renamed translation-only preset on every reload. New microphone
                    // and speaker selections still require a supported language/country pair.
                    None => loading && LANGUAGE_ALIASES.iter().any(|&(_, new)| new == name),
                },
                _ => false,
            };
            let entry = if known && enable.is_boolean() {
                json!({"language": language, "country": country, "enable": enable})
            } else {
                old.get(k0).and_then(|o| o.get(k1)).cloned().unwrap_or(Value::Null)
            };
            inner.insert(k1.clone(), entry);
        }
        new.insert(k0.clone(), Value::Object(inner));
    }
    Some(Value::Object(new))
}

/// The ValidatedProperty checks: the value to keep (normalized), None to reject
fn validate(name: &str, v: &Value, c: &View, loading: bool) -> Option<Value> {
    let current = c.get(name);
    match name {
        "LOCAL_CHAT_SEND_SOUND_VOLUME" => v.as_u64().filter(|&volume| volume <= 100).map(|_| v.clone()),
        "MAIN_WINDOW_GEOMETRY" => {
            let (map, cur) = (v.as_object()?, current.as_object()?);
            if map.len() != cur.len() || !map.keys().all(|k| cur.contains_key(k)) {
                return None;
            }
            Some(Value::Object(map.iter().map(|(k, x)| (k.clone(), if is_int(x) { x.clone() } else { cur[k].clone() })).collect()))
        }
        "HOTKEYS" => {
            let (mut map, cur) = (v.as_object()?.clone(), current.as_object()?);
            // Older configs and clients only know the original four actions.
            map.entry("toggle_ocr_capture").or_insert_with(|| current["toggle_ocr_capture"].clone());
            if map.len() != cur.len() || !map.keys().all(|k| cur.contains_key(k)) {
                return None;
            }
            Some(Value::Object(map.iter().map(|(k, x)| {
                (k.clone(), if x.is_array() || x.is_null() { x.clone() } else { cur.get(k).cloned().unwrap_or(Value::Null) })
            }).collect()))
        }
        // the current keys only; a missing or non-str / None value keeps its value
        "AUTH_KEYS" | "TRANSCRIPTION_AUTH_KEYS" => {
            let (map, cur) = (v.as_object()?, current.as_object()?);
            Some(Value::Object(cur.iter().map(|(k, old)| {
                let x = map.get(k).filter(|x| x.is_string() || x.is_null());
                (k.clone(), x.unwrap_or(old).clone())
            }).collect()))
        }
        "SELECTED_TRANSCRIPTION_COMPUTE_TYPE" => {
            let device = "SELECTED_TRANSCRIPTION_COMPUTE_DEVICE";
            v.is_string().then_some(())?;
            contains(c.get(device).get("compute_types").unwrap_or(&json!([])), v).then(|| v.clone())
        }
        "OVERLAY_SMALL_LOG_SETTINGS" | "OVERLAY_LARGE_LOG_SETTINGS" => overlay_log_settings(v, current),
        "OVERLAY_VR_PANEL_SETTINGS" | "OVERLAY_VR_LAUNCHER_SETTINGS" => overlay_vr_window(v, current),
        "OVERLAY_VR_SUBTITLE_SETTINGS" => overlay_vr_subtitles(v, current),
        "SEND_MESSAGE_FORMAT_PARTS" | "RECEIVED_MESSAGE_FORMAT_PARTS" => {
            let structure = json!({"message": {"prefix": "str", "suffix": "str"}, "separator": "str",
                                   "translation": {"prefix": "str", "separator": "str", "suffix": "str"}, "translation_first": "bool"});
            dict_structure(v, &structure).then(|| v.clone())
        }
        "MIC_WORD_FILTER" | "TRANSCRIPTION_HINT_WORDS" => {
            let mut seen = Vec::<&str>::new();
            for s in v.as_array()?.iter().filter_map(Value::as_str) {
                if !seen.contains(&s) {
                    seen.push(s);
                }
            }
            Some(json!(seen))
        }
        "TRANSLATION_PROMPT_INSTRUCTIONS" => v.as_object()?.values().all(Value::is_string).then(|| v.clone()),
        "SELECTED_TRANSLATION_ENGINES" => {
            let map = v.as_object()?;
            // the list is dict_keys: `in` hashes the value, a list / dict raises
            if map.values().any(|x| x.is_array() || x.is_object()) {
                return None;
            }
            let engines = c.get("SELECTABLE_TRANSLATION_ENGINE_LIST");
            Some(Value::Object(map.iter().map(|(k, x)| {
                (k.clone(), if contains(engines, x) { x.clone() } else { current.get(k).cloned().unwrap_or(Value::Null) })
            }).collect()))
        }
        "SELECTED_YOUR_LANGUAGES" | "SELECTED_TARGET_LANGUAGES" => selected_languages(v, current, &c.env.transcription_lang, loading),
        "SELECTED_MIC_HOST" => {
            let host = v.as_str()?;
            // the device-less state kept across a removal
            if host == "NoHost" {
                return Some(v.clone());
            }
            let hosts: Vec<String> = (c.env.devices)().mic.into_iter().map(|(h, _)| h).collect();
            if PORTAUDIO_HOSTS.contains(&host) && hosts.iter().any(|h| h == RUST_HOST_NAME) {
                return Some(json!(RUST_HOST_NAME));
            }
            hosts.iter().any(|h| h == host).then(|| v.clone())
        }
        "SELECTED_MIC_DEVICE" => {
            let device = v.as_str()?;
            if device == "NoDevice" {
                return Some(v.clone());
            }
            let host = c.get("SELECTED_MIC_HOST").as_str().unwrap_or_default().to_string();
            let names = (c.env.devices)().mic.into_iter().find(|(h, _)| *h == host).map(|(_, n)| n).unwrap_or_default();
            if names.iter().any(|n| n == device) {
                return Some(v.clone());
            }
            // an MME name is cut at 31 characters: the WASAPI device it starts
            names.into_iter().find(|n| n.starts_with(device)).map(Value::String)
        }
        "SPEAKER_SOURCE_MEMORY" => {
            let app = v["app"].as_str()?;
            let device = v["device"].as_str()?;
            let auto = v["auto"].as_bool()?;
            ((app.is_empty() || vrct_audio::devices::application_exe(app).is_some())
                && vrct_audio::devices::application_exe(device).is_none())
                .then(|| json!({ "app": app, "device": device, "auto": auto }))
        }
        "SELECTED_SPEAKER_DEVICE" => {
            let device = v.as_str()?;
            (device == "NoDevice" || crate::devices::valid_speaker(device, &(c.env.devices)().speaker)).then(|| v.clone())
        }
        "SELECTED_TRANSCRIPTION_COMPUTE_DEVICE" => {
            let device = match v["device"].as_str()? {
                "cpu" => crate::compute::transcription_device(true),
                "cuda" | "vulkan" => crate::compute::transcription_device(false),
                _ => return None,
            };
            // A persisted CT2 adapter can belong to a different machine or edition.
            let saved_ct2 = loading && matches!(v["device"].as_str(), Some("cpu" | "cuda"))
                && v["device_index"].as_u64().is_some() && v["device_name"].is_string()
                && v["compute_types"].as_array().is_some_and(|a| !a.is_empty() && a.iter().all(Value::is_string));
            (v == &device || saved_ct2 || c.env.compute_devices.iter().any(|d| py_eq(d, v))).then_some(device)
        }
        "SELECTED_TRANSLATION_COMPUTE_DEVICE" => {
            let auto = crate::compute::transcription_device(false);
            let cpu = crate::compute::transcription_device(true);
            if v == &auto || v == &cpu {
                Some(v.clone())
            } else if loading {
                match v["device"].as_str()? {
                    "cpu" => Some(cpu),
                    "cuda" => Some(auto),
                    _ => None,
                }
            } else {
                None
            }
        }
        _ => panic!("no check for {name}"),
    }
}

fn channel_for_version(version: &str) -> &'static str {
    if BETA_MARKERS.iter().any(|m| version.contains(m)) { "beta" } else { "stable" }
}

const LANGUAGE_ALIASES: &[(&str, &str)] = &[
    ("Myanmar", "Burmese"),
    ("Tagalog", "Filipino"),
    ("Kiswahili", "Swahili"),
    ("Persian/Farsi", "Persian"),
    ("Haitian creole", "Haitian Creole"),
    ("Nynorsk", "Norwegian Nynorsk"),
    ("Eastern Panjabi", "Punjabi"),
    ("Nyanja", "Chichewa"),
    ("Sesotho", "Southern Sotho"),
];

fn migrate_language_names(data: &mut Map<String, Value>) {
    for key in ["SELECTED_YOUR_LANGUAGES", "SELECTED_TARGET_LANGUAGES"] {
        let Some(tabs) = data.get_mut(key).and_then(Value::as_object_mut) else { continue };
        for (tab, entries) in tabs {
            let Some(slots) = entries.as_object_mut() else { continue };
            for (slot, entry) in slots {
                if entry["language"] == "Tamil" && entry["country"] == "malaysia" {
                    entry["country"] = json!("Malaysia");
                }
                let Some(name) = entry.get_mut("language") else { continue };
                if let Some(&(old, new)) = LANGUAGE_ALIASES.iter().find(|&&(old, _)| name.as_str() == Some(old)) {
                    logs::PROCESS.write(&format!("Migrated {key}[{tab}][{slot}]: {old} -> {new}"));
                    *name = json!(new);
                }
            }
        }
    }
    // The beta.1 per-language speech.cpp overrides are consumed by the next migration.
    for key in ["SPEECH_LANGUAGE_MODELS", "SPEAKER_SPEECH_LANGUAGE_MODELS"] {
        let Some(models) = data.get_mut(key).and_then(Value::as_object_mut) else { continue };
        for &(old, new) in LANGUAGE_ALIASES {
            if let Some(model) = models.remove(old) {
                models.entry(new).or_insert(model);
                logs::PROCESS.write(&format!("Migrated {key}: {old} -> {new}"));
            }
        }
    }
}

/// Both legacy formats store language/country names shared by translation and recognition.
/// Only presets using the affected offline model lose these choices. The model-token changes
/// (Javanese, Santali and Cantonese) do not change any saved names.
fn migrate_removed_offline_languages(data: &mut Map<String, Value>) {
    // These legacy language names cannot be restored by the common language validator.
    let removed = ["Modern Standard Arabic (Romanized)", "Minangkabau (Arabic script)", "Breton"];
    const YOUR: &str = "SELECTED_YOUR_LANGUAGES";
    const TARGET: &str = "SELECTED_TARGET_LANGUAGES";
    for tab in ["1", "2", "3"] {
        let engine = data.get("SELECTED_TRANSLATION_ENGINES").and_then(|engines| engines[tab].as_str()).unwrap_or("CTranslate2");
        if engine != "CTranslate2" {
            continue;
        }
        let mut occupied = Vec::new();
        let mut replacements = Vec::new();
        for (key, slot) in [(YOUR, "1"), (TARGET, "1"), (TARGET, "2"), (TARGET, "3")] {
            let entry = data.get(key).or_else(|| default_of(key)).map(|v| &v[tab][slot]);
            let Some(entry) = entry else { continue };
            let Some(name) = entry["language"].as_str() else { continue };
            if removed.contains(&name) {
                replacements.push((key, slot, entry["enable"] == true));
            } else if key == YOUR || entry["enable"] == true {
                occupied.push(name.to_owned());
            }
        }
        // Keep valid enabled choices (including later slots) and assign the enabled replacements first.
        replacements.sort_by_key(|&(_, _, enabled)| !enabled);
        for (key, slot, _) in replacements {
            let mut defaults = [("Japanese", "Japan"), ("English", "United States"), ("French", "France"), ("German", "Germany")];
            if key == TARGET {
                defaults.swap(0, 1);
            }
            // At most three other slots can already occupy these four languages.
            let (language, country) = defaults.into_iter().find(|(l, _)| !occupied.iter().any(|name| name == l)).unwrap();
            let entry = &mut data.get_mut(key).unwrap()[tab][slot];
            logs::PROCESS.write(&format!("Migrated {key}[{tab}][{slot}]: {} -> {language} ({country})", entry["language"]));
            entry["language"] = json!(language);
            entry["country"] = json!(country);
            occupied.push(language.into());
        }
    }
}

const NLLB_CPP_MODEL: &str = "nllb-200-distilled-600m-q4_k_m";

/// Settings saved by earlier versions, in the form of this one. The old keys are not in the schema,
/// so they are dropped at the next save.
fn migrate(data: &mut Map<String, Value>) {
    if let Some(weight) = data.get_mut("WHISPER_WEIGHT_TYPE").filter(|v| matches!(v.as_str(), Some("large-v1" | "large-v2"))) {
        *weight = json!("large-v3");
    }
    if let Some(precision) = data.get_mut("SELECTED_TRANSCRIPTION_COMPUTE_TYPE") {
        *precision = json!("auto"); // GGML weights determine the precision.
    }
    migrate_language_names(data);
    // Legacy files used one raw WASAPI name for both kinds. Auto always followed playback.
    if !data.contains_key("SPEAKER_SOURCE_MEMORY") {
        let selected = data.get("SELECTED_SPEAKER_DEVICE").and_then(Value::as_str).unwrap_or_default();
        let app = vrct_audio::devices::application_exe(selected).is_some();
        let auto = data.get("AUTO_SPEAKER_SELECT").and_then(Value::as_bool).unwrap_or(!app);
        let memory = json!({ "app": if app { selected } else { "" },
                             "device": if app { "" } else { selected }, "auto": auto });
        if app && auto {
            data.remove("SELECTED_SPEAKER_DEVICE"); // use the current default output
        }
        data.insert("AUTO_SPEAKER_SELECT".into(), json!(auto));
        data.insert("SPEAKER_SOURCE_MEMORY".into(), memory);
    }
    // one engine for both sides -> an engine per side (the same one)
    if let Some(engine) = data.get("SELECTED_TRANSCRIPTION_ENGINE").cloned() {
        for key in ["MIC_TRANSCRIPTION_ENGINE", "SPEAKER_TRANSCRIPTION_ENGINE"] {
            data.entry(key).or_insert_with(|| engine.clone());
        }
    }
    // the speech.cpp tables of 4.0.0-beta.1 ({language: model}; the speaker's over the microphone's, "" for
    // none) -> a model per side: a side whose one candidate language on the selected tab went to speech.cpp
    // keeps that model, as local transcription. The rest of the tables is dropped.
    let mic_table = data.remove("SPEECH_LANGUAGE_MODELS").unwrap_or(Value::Null);
    let speaker_table = data.remove("SPEAKER_SPEECH_LANGUAGE_MODELS").unwrap_or(Value::Null);
    let tab = data.get("SELECTED_TAB_NO").and_then(Value::as_str).unwrap_or("1").to_string();
    for (x, setting, own) in [("MIC", "SELECTED_YOUR_LANGUAGES", &Value::Null), ("SPEAKER", "SELECTED_TARGET_LANGUAGES", &speaker_table)] {
        let enabled: Vec<&str> = data.get(setting).and_then(|s| s.get(&tab)).and_then(Value::as_object).into_iter().flatten()
            .filter(|(_, v)| v["enable"] == json!(true)).filter_map(|(_, v)| v["language"].as_str()).collect();
        let [language] = enabled[..] else { continue };
        let model = own.get(language).or_else(|| mic_table.get(language)).and_then(Value::as_str).unwrap_or_default();
        if !model.is_empty() && !data.contains_key(&format!("{x}_SPEECH_MODEL")) {
            data.insert(format!("{x}_SPEECH_MODEL"), json!(model));
            data.insert(format!("{x}_TRANSCRIPTION_ENGINE"), json!("Whisper"));
        }
    }
    // speech.cpp's own device of 4.0.0-beta.1 (auto / cpu) is dropped: speech.cpp follows the transcription
    // device now. Its "cpu" is not moved to the transcription device, which would slow Whisper down on a GPU.
    data.remove("SELECTED_SPEECH_DEVICE");
    let gguf = data.get("SELECTED_LLAMA_MODEL").and_then(Value::as_str)
        .and_then(crate::weights::model)
        .is_some_and(|m| matches!(m.family, crate::weights::Family::Llama | crate::weights::Family::NllbCpp));
    if !gguf {
        // All five legacy CT2 choices, including the implicit NLLB 600M default, use this replacement.
        migrate_removed_offline_languages(data);
        data.insert("SELECTED_LLAMA_MODEL".into(), json!(NLLB_CPP_MODEL));
    }
}

// ------------------------------------------------------------------------------------- the store

impl Config {
    /// init_config(): the defaults (the PC's from `env`)
    pub fn new(env: Env) -> Config {
        let token = (env.new_token)();
        let values = props().iter().map(|p| {
            // the version of this build (package.json), not the schema's copy from config.py
            if p.name == "VERSION" {
                return json!(env!("VRCT_VERSION"));
            }
            if let Some(d) = &p.default {
                return d.clone();
            }
            let local = env.path_local.to_string_lossy().into_owned();
            match p.name.as_str() {
                "PATH_LOCAL" => json!(local),
                "PATH_CONFIG" => json!(env.path_local.join("config.json").to_string_lossy()),
                "PATH_LOGS" => json!(env.path_local.join("logs").to_string_lossy()),
                "SELECTABLE_COMPUTE_DEVICE_LIST" => json!(env.compute_devices),
                "SELECTED_TRANSCRIPTION_COMPUTE_DEVICE" => crate::compute::transcription_device(false),
                "SELECTED_TRANSLATION_COMPUTE_DEVICE" => crate::compute::transcription_device(false),
                "SELECTED_MIC_HOST" => json!(env.default_mic.0),
                "SELECTED_MIC_DEVICE" => json!(env.default_mic.1),
                "SELECTED_SPEAKER_DEVICE" => json!(env.default_speaker),
                "WEBSOCKET_AUTH_TOKEN" => json!(token),
                other => panic!("config_schema.json: no default for {other}"),
            }
        }).collect();
        let _ = std::fs::create_dir_all(env.path_local.join("logs"));
        let config = Config(Arc::new(Inner {
            env,
            values: Mutex::new(values),
            unread: AtomicBool::new(false),
            save_at: Mutex::new(None),
            save_due: Condvar::new(),
            saved: Mutex::default(),
            #[cfg(test)]
            held: AtomicBool::new(false),
        }));
        let weak = Arc::downgrade(&config.0);
        std::thread::Builder::new().name("config_save".into()).spawn(move || Config::saver(weak)).expect("config saver");
        config
    }

    /// The debounced saves (threading.Timer)
    fn saver(inner: std::sync::Weak<Inner>) {
        loop {
            let Some(inner) = inner.upgrade() else { return };
            let mut at = inner.save_at.lock().unwrap();
            #[cfg(test)]
            while inner.held.load(Ordering::SeqCst) {
                at = inner.save_due.wait_timeout(at, Duration::from_millis(10)).unwrap().0;
            }
            match *at {
                Some(due) if Instant::now() >= due => {
                    *at = None;
                    drop(at);
                    if let Err(e) = Config(inner).save_changes() {
                        logs::error("saveConfigToFile", &e);
                    }
                }
                Some(due) => drop(inner.save_due.wait_timeout(at, due - Instant::now()).unwrap()),
                // woken by a save request (or once a second to notice the end)
                None => drop(inner.save_due.wait_timeout(at, Duration::from_secs(1)).unwrap()),
            }
        }
    }

    pub fn env(&self) -> &Env {
        &self.0.env
    }

    /// The value (a copy)
    pub fn get(&self, name: &str) -> Value {
        self.0.values.lock().unwrap()[schema().1[name]].clone()
    }

    /// Read settings together before another request can change them.
    pub(crate) fn get_many<const N: usize>(&self, names: [&str; N]) -> [Value; N] {
        let values = self.0.values.lock().unwrap();
        names.map(|name| values[schema().1[name]].clone())
    }

    pub fn get_bool(&self, name: &str) -> bool {
        self.get(name).as_bool().unwrap_or(false)
    }

    pub fn get_str(&self, name: &str) -> String {
        self.get(name).as_str().unwrap_or_default().to_string()
    }

    /// `config.NAME = value`: checked as config.py does, then saved (debounced or at once)
    pub fn set(&self, name: &str, value: Value) -> Result<(), Rejected> {
        self.set_checked(name, value, false)
    }

    fn set_checked(&self, name: &str, value: Value, loading: bool) -> Result<(), Rejected> {
        let index = schema().1[name];
        let prop = &props()[index];
        let rejected = || Rejected { name: name.into(), value: value.clone() };
        assert!(!prop.readonly, "read-only property {name}");
        let mut values = self.0.values.lock().unwrap();
        let view = View { values: &values, env: &self.0.env };
        let stored = if prop.validated {
            validate(name, &value, &view, loading).ok_or_else(rejected)?
        } else {
            if !prop.types.is_empty() && !value.is_null() && !is_instance(&value, &prop.types) {
                return Err(rejected());
            }
            let ok = match &prop.allowed_list {
                Some(list) => list.iter().any(|a| py_eq(a, &value)),
                None if prop.has_allowed => allowed(name, &value, &view).expect("a check for every callable allowed"),
                None => true,
            };
            if !ok {
                return Err(rejected());
            }
            value.clone()
        };
        values[index] = stored;
        drop(values);
        // `load` saves once at its end: before it, the settings not read yet are still the defaults
        if prop.serialize && !loading {
            self.request_save(prop.immediate_save);
        }
        Ok(())
    }

    /// Internal state not checked (the dynamically built lists and statuses: SELECTABLE_*)
    pub fn put(&self, name: &str, value: Value) {
        self.0.values.lock().unwrap()[schema().1[name]] = value;
    }

    /// `config.NAME[key] = value` on a mutable-tracked dict (the statuses): not checked, not saved
    pub fn put_item(&self, name: &str, key: &str, value: Value) {
        let mut values = self.0.values.lock().unwrap();
        if let Some(map) = values[schema().1[name]].as_object_mut() {
            map.insert(key.into(), value);
        }
    }

    /// saveConfig: a debounced save in 2 s (pushed back by each change), or now
    pub fn request_save(&self, immediate: bool) {
        if immediate {
            *self.0.save_at.lock().unwrap() = None;
            if let Err(e) = self.save_to_file() {
                logs::error("saveConfigToFile", &e);
            }
        } else {
            *self.0.save_at.lock().unwrap() = Some(Instant::now() + DEBOUNCE);
            self.0.save_due.notify_one();
        }
    }

    /// The serialized properties, in their declared order
    pub fn serialized(&self) -> Map<String, Value> {
        let values = self.0.values.lock().unwrap();
        props().iter().zip(values.iter()).filter(|(p, _)| p.serialize && !p.readonly).map(|(p, v)| (p.name.clone(), v.clone())).collect()
    }

    /// While held, a debounced save that is due waits; it is made once they are let go
    #[cfg(test)]
    pub(crate) fn hold_debounced_saves(&self, held: bool) {
        self.0.held.store(held, Ordering::SeqCst);
    }

    pub fn path_config(&self) -> PathBuf {
        PathBuf::from(self.get_str("PATH_CONFIG"))
    }

    /// saveConfigToFile: written to config.json.tmp, synced, then renamed over config.json. One with no
    /// usable settings is kept first; until that works nothing is saved. A setting this run did not
    /// change since its last save stays as the file has it: another VRCT of this folder may have changed it.
    pub fn save_to_file(&self) -> std::io::Result<()> {
        self.save(true)
    }

    /// save_to_file, unless the last save has it all already: a VRCT that closes while the next one runs
    /// does not write over what that one saved
    pub fn save_changes(&self) -> std::io::Result<()> {
        self.save(false)
    }

    fn save(&self, unchanged_too: bool) -> std::io::Result<()> {
        let mut saved = self.0.saved.lock().unwrap();
        if !unchanged_too && !self.0.unread.load(Ordering::SeqCst) && *saved == self.serialized() {
            return Ok(());
        }
        let alone = create_alone(&self.path_tmp())?;
        self.write(&mut saved, alone)
    }

    fn path_tmp(&self) -> PathBuf {
        PathBuf::from(format!("{}.tmp", self.path_config().display()))
    }

    /// `f`: config.json.tmp, held until it is config.json. Another VRCT saves before this reads the file or
    /// after it is replaced. When this fails (the file cannot be read for now, too) nothing has changed.
    fn write(&self, saved: &mut Map<String, Value>, mut f: std::fs::File) -> std::io::Result<()> {
        use std::io::Write;
        let (path, tmp) = (self.path_config(), self.path_tmp());
        let settings = self.serialized();
        let mut on_disk = Map::new();
        // as it is now: another VRCT may have repaired it since the start
        let mut unusable = false;
        match read_config(&path) {
            Ok(text) if text.is_empty() => {}
            Ok(text) => match serde_json::from_str(&text) {
                Ok(settings) => on_disk = settings,
                Err(e) => {
                    logs::error("saveConfigToFile", &json_error(&e));
                    unusable = true;
                }
            },
            // not UTF-8
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => unusable = true,
            // a folder, or no right to read it, since the start: that does not pass
            Err(e) if self.0.unread.load(Ordering::SeqCst) && !in_use(&e) => unusable = true,
            Err(e) => return Err(e),
        }
        let mut merged = settings.clone();
        for (name, value) in &mut merged {
            let Some(other) = on_disk.remove(name) else { continue };
            let before = saved.get(name);
            if before == Some(value) {
                *value = other;
            } else if matches!(name.as_str(), "AUTH_KEYS" | "TRANSCRIPTION_AUTH_KEYS") {
                // one setting for the keys of all the services: each is a change of its own
                let (Value::Object(keys), Some(Value::Object(before)), Value::Object(other)) = (value, before, other) else { continue };
                for (service, key) in other {
                    if before.get(&service) == keys.get(&service) {
                        keys.insert(service, key);
                    }
                }
            }
        }
        f.write_all(pyjson::dump_config(&Value::Object(merged)).as_bytes())?;
        f.sync_all()?;
        if unusable {
            keep_config(&path)?;
        }
        rename_config(&tmp, &path)?;
        self.0.unread.store(false, Ordering::SeqCst);
        *saved = settings;
        Ok(())
    }

    /// load_config(): config.json's known, saved properties through their checks (a rejected one
    /// keeps its default, logged), the release channel from the running version, the installer's
    /// UI language, then saved. A config.json that does not parse keeps the in-memory defaults
    /// and is left on disk without saving here: the next save keeps it under another name, unless it
    /// can be read by then. What another VRCT saves meanwhile is read too.
    pub fn load(&self) {
        let mut saved = self.0.saved.lock().unwrap();
        let read = || read_config(&self.path_config());
        let mut text = read();
        if self.get_str("SELECTED_LLAMA_MODEL").is_empty() {
            // New profiles, and existing files without a readable model selection.
            self.put("SELECTED_LLAMA_MODEL", json!(NLLB_CPP_MODEL));
        }
        // Read again when another VRCT saved while the settings were checked (that can take seconds: the
        // audio devices, so nobody is kept from saving). One that saves each time ends it at the last try;
        // the save below keeps its changes all the same.
        let mut alone = None;
        for _ in 0..5 {
            let read_all = match &text {
                Ok(text) if text.is_empty() => true,
                Ok(text) => self.take(text).map(|settings| *saved = settings).is_some(),
                Err(e) => {
                    logs::error("read config.json", e);
                    false
                }
            };
            self.0.unread.store(!read_all, Ordering::SeqCst);
            if !read_all {
                // only what this run changes from here on goes over the file's settings
                *saved = self.serialized();
                if text.is_ok() {
                    return;
                }
            }
            drop(alone.take());
            alone = Some(create_alone(&self.path_tmp()));
            match (&alone, read()) {
                (Some(Ok(_)), Ok(now)) if !text.as_ref().is_ok_and(|text| *text == now) => text = Ok(now),
                _ => break,
            }
        }
        let version = self.get_str("VERSION");
        if let Err(e) = self.set("SELECTED_RELEASE_CHANNEL", json!(channel_for_version(&version))) {
            logs::error("load_config", &e);
        }
        let marker = self.0.env.path_local.join("installer_language.txt");
        let selection = match std::fs::read_to_string(&marker) {
            Ok(s) => Some(s),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => { logs::error("read installer language", &e); None }
        };
        if let Some(language) = selection.as_deref() {
            // An empty or unknown marker from an older installer keeps the saved language.
            let _ = self.set("UI_LANGUAGE", json!(language.trim()));
        }
        if let Err(e) = alone.expect("tried").and_then(|alone| self.write(&mut saved, alone)) {
            logs::error("saveConfigToFile", &e);
        } else if selection.is_some() {
            if let Err(e) = std::fs::remove_file(&marker) {
                logs::error("remove installer language", &e);
            }
        }
    }

    /// config.json's settings through their checks. Returns them as they were read, None when it does not parse
    fn take(&self, text: &str) -> Option<Map<String, Value>> {
        let read: Map<String, Value> = serde_json::from_str(text).map_err(|e| logs::error("load_config", &json_error(&e))).ok()?;
        let mut data = read.clone();
        migrate(&mut data);
        for (key, value) in data {
            let Some(&index) = schema().1.get(&key) else { continue };
            let p = &props()[index];
            if p.readonly || !p.serialize {
                continue;
            }
            if let Err(e) = self.set_checked(&key, value, true) {
                logs::error("load_config", &e);
            }
        }
        Some(read)
    }

    /// revalidate_selected_models: a selected model no longer in its (non-empty) list becomes the first
    pub fn revalidate_selected_models(&self) {
        for (selected, list) in [
            ("SELECTED_PLAMO_MODEL", "SELECTABLE_PLAMO_MODEL_LIST"),
            ("SELECTED_GEMINI_MODEL", "SELECTABLE_GEMINI_MODEL_LIST"),
            ("SELECTED_OPENAI_MODEL", "SELECTABLE_OPENAI_MODEL_LIST"),
            ("SELECTED_GROQ_MODEL", "SELECTABLE_GROQ_MODEL_LIST"),
            ("SELECTED_OPENROUTER_MODEL", "SELECTABLE_OPENROUTER_MODEL_LIST"),
            ("SELECTED_LMSTUDIO_MODEL", "SELECTABLE_LMSTUDIO_MODEL_LIST"),
            ("SELECTED_OPENAI_COMPATIBLE_MODEL", "SELECTABLE_OPENAI_COMPATIBLE_MODEL_LIST"),
            ("SELECTED_OLLAMA_MODEL", "SELECTABLE_OLLAMA_MODEL_LIST"),
            ("SELECTED_GROQ_WHISPER_MODEL", "SELECTABLE_GROQ_WHISPER_MODEL_LIST"),
            ("SELECTED_OPENAI_WHISPER_MODEL", "SELECTABLE_OPENAI_WHISPER_MODEL_LIST"),
            ("SELECTED_CUSTOM_WHISPER_MODEL", "SELECTABLE_CUSTOM_WHISPER_MODEL_LIST"),
            ("SELECTED_DEEPGRAM_MODEL", "SELECTABLE_DEEPGRAM_MODEL_LIST"),
        ] {
            let (current, items) = (self.get(selected), self.get(list));
            let Some(first) = items.as_array().and_then(|a| a.first()) else { continue };
            if !current.is_null() && !contains(&items, &current) {
                if let Err(e) = self.set(selected, first.clone()) {
                    logs::error("revalidate_selected_models", &e);
                }
            }
        }
    }
}

/// config.json's text, "" when there is none
fn read_config(path: &Path) -> std::io::Result<String> {
    use std::io::ErrorKind::{InvalidData, NotFound};
    let until = Instant::now() + READ_AGAIN_FOR;
    loop {
        match std::fs::read_to_string(path) {
            Err(e) if e.kind() == NotFound => return Ok(String::new()),
            // InvalidData: not UTF-8
            Err(e) if e.kind() != InvalidData && Instant::now() < until => std::thread::sleep(Duration::from_millis(100)),
            result => return result,
        }
    }
}

/// Another program has the file open: that passes
fn in_use(e: &std::io::Error) -> bool {
    use windows_sys::Win32::Foundation::{ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION};
    [ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION].iter().any(|&code| e.raw_os_error() == Some(code as i32))
}

/// A new, empty file that nobody else can write until it is dropped (it can be read and renamed). One that
/// another VRCT writes right now is waited for.
fn create_alone(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ_DELETE: u32 = 1 | 4;
    let until = Instant::now() + READ_AGAIN_FOR;
    loop {
        match std::fs::OpenOptions::new().write(true).create(true).truncate(true).share_mode(FILE_SHARE_READ_DELETE).open(path) {
            Err(e) if in_use(&e) && Instant::now() < until => std::thread::sleep(Duration::from_millis(10)),
            result => return result,
        }
    }
}

fn rename_config(from: &Path, to: &Path) -> std::io::Result<()> {
    let started = Instant::now();
    retry_rename(|| std::fs::rename(from, to), || started.elapsed(), std::thread::sleep)
}

fn retry_rename(
    mut rename: impl FnMut() -> std::io::Result<()>,
    elapsed: impl Fn() -> Duration,
    mut sleep: impl FnMut(Duration),
) -> std::io::Result<()> {
    use windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED;
    loop {
        let error = match rename() {
            Ok(()) => return Ok(()),
            Err(error) => error,
        };
        let retry_for = if in_use(&error) {
            RENAME_AGAIN_FOR
        } else if error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) {
            RENAME_ACCESS_DENIED_FOR
        } else {
            return Err(error);
        };
        let remaining = retry_for.saturating_sub(elapsed());
        if remaining.is_zero() {
            return Err(error);
        }
        sleep(Duration::from_millis(10).min(remaining));
        if elapsed() >= retry_for {
            return Err(error);
        }
    }
}

/// Where a config.json does not parse. Not serde_json's own message: it can quote a value (an API key).
fn json_error(e: &serde_json::Error) -> String {
    format!("config.json: {:?} error at line {} column {}", e.classify(), e.line(), e.column())
}

/// Renames config.json to the first free config.old-<n>.json (it needs no reading and no space). With
/// all of them taken the last is replaced: the first ones, more likely the user's own settings, stay.
fn keep_config(path: &Path) -> std::io::Result<()> {
    let name = |n: usize| path.with_file_name(format!("config.old-{n}.json"));
    let kept = (1..KEPT_CONFIGS).map(name).find(|p| matches!(p.try_exists(), Ok(false))).unwrap_or_else(|| name(KEPT_CONFIGS));
    match rename_config(path, &kept) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()), // removed meanwhile
        Err(e) => Err(e),
        Ok(()) => {
            logs::PROCESS.write(&format!("config.json could not be read: kept as {}", kept.file_name().unwrap_or_default().display()));
            Ok(())
        }
    }
}

/// setupDownloadUrl's channel rule, for callers
pub fn release_channel(version: &str) -> &'static str {
    channel_for_version(version)
}

/// The folder of the running executable (PATH_LOCAL of a frozen build)
pub fn executable_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(dir: &Path) -> Env {
        Env {
            path_local: dir.to_path_buf(),
            compute_devices: vec![json!({"device": "cpu", "device_index": 0, "device_name": "cpu", "compute_types": ["auto", "float32", "int8"]})],
            default_mic: ("Windows WASAPI".into(), "Mic A".into()),
            default_speaker: "Speaker A".into(),
            devices: Arc::new(|| DeviceLists {
                mic: vec![("Windows WASAPI".into(), vec!["Mic A".into(), "Microphone (Realtek High Definition Audio)".into()])],
                speaker: vec!["Speaker A".into()],
            }),
            transcription_lang: json!({"Japanese": {"Japan": {"Google": "ja-JP"}}, "English": {"United States": {"Google": "en-US"}}}),
            new_token: || "token".into(),
        }
    }

    #[test]
    fn existing_hotkeys_gain_an_unassigned_chat_shortcut() {
        let dir = std::env::temp_dir().join(format!("vrct-hotkeys-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let old = json!({"toggle_translation": ["Ctrl", "T"], "toggle_vrct_visibility": null,
            "toggle_transcription_send": null, "toggle_transcription_receive": null});
        std::fs::write(dir.join("config.json"), json!({"HOTKEYS": old}).to_string()).unwrap();
        let config = Config::new(env(&dir));
        config.load();
        let mut expected = old.clone();
        expected["toggle_ocr_capture"] = Value::Null;
        assert_eq!(config.get("HOTKEYS"), expected);
        expected["toggle_ocr_capture"] = json!(["Ctrl", "O"]);
        config.set("HOTKEYS", expected.clone()).unwrap();
        config.set("HOTKEYS", old).unwrap();
        assert_eq!(config.get("HOTKEYS"), expected);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn installer_language_applies_once_and_survives_restart() {
        let root = std::env::temp_dir().join(format!("vrct-installer-languages-{}", std::process::id()));
        for lang in ["en", "ja", "ko", "zh-Hant", "zh-Hans"] {
            let dir = root.join(lang);
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("config.json");
            let marker = dir.join("installer_language.txt");
            let old_lang = if lang == "en" { "ja" } else { "en" };
            let saved = json!({"UI_LANGUAGE": old_lang, "MIC_WORD_FILTER": ["単語"]});
            std::fs::write(&path, saved.to_string()).unwrap();
            std::fs::write(&marker, lang).unwrap();
            let app = Config::new(env(&dir));
            app.load();
            assert_eq!(app.get_str("UI_LANGUAGE"), lang);
            assert!(!marker.exists());
            let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(saved["UI_LANGUAGE"], lang);
            assert_eq!(saved["MIC_WORD_FILTER"], json!(["単語"]));
            drop(app);
            let restarted = Config::new(env(&dir));
            restarted.load();
            assert_eq!(restarted.get_str("UI_LANGUAGE"), lang);
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn installer_language_is_retried_if_config_cannot_be_saved() {
        let dir = std::env::temp_dir().join(format!("vrct-installer-language-retry-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let marker = dir.join("installer_language.txt");
        std::fs::write(&marker, "ja").unwrap();
        // Block the temporary configuration file, then release it on the next launch.
        std::fs::create_dir(dir.join("config.json.tmp")).unwrap();
        Config::new(env(&dir)).load();
        assert!(marker.exists());
        std::fs::remove_dir(dir.join("config.json.tmp")).unwrap();
        let app = Config::new(env(&dir));
        app.load();
        assert_eq!(app.get_str("UI_LANGUAGE"), "ja");
        assert!(!marker.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn speaker_sources_survive_legacy_load_and_restart() {
        let dir = std::env::temp_dir().join(format!("vrct-speaker-source-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (selected, auto, active, app, device) in [
            ("Speaker A", false, "Speaker A", "", "Speaker A"),
            ("Speaker A", true, "Speaker A", "", "Speaker A"),
            ("Offline.exe [Application]", false, "Offline.exe [Application]", "Offline.exe [Application]", ""),
            ("Offline.exe [Application]", true, "Speaker A", "Offline.exe [Application]", ""),
        ] {
            for (version, mut data) in [
                ("beta1", json!({"SELECTED_TRANSCRIPTION_ENGINE": "Whisper"})),
                ("develop", json!({"MIC_TRANSCRIPTION_ENGINE": "Google"})),
            ] {
                let fixture = dir.join(format!("{version}-{selected}-{auto}"));
                std::fs::create_dir_all(&fixture).unwrap();
                data["AUTO_SPEAKER_SELECT"] = json!(auto);
                data["SELECTED_SPEAKER_DEVICE"] = json!(selected);
                std::fs::write(fixture.join("config.json"), data.to_string()).unwrap();
                for _ in 0..2 {
                    let config = Config::new(env(&fixture));
                    config.load();
                    assert_eq!(config.get_str("SELECTED_SPEAKER_DEVICE"), active);
                    assert_eq!(config.get_bool("AUTO_SPEAKER_SELECT"), auto);
                    assert_eq!(config.get("SPEAKER_SOURCE_MEMORY"), json!({"auto": auto, "device": device, "app": app}));
                }
            }
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn one_transcription_engine_becomes_one_per_side() {
        let dir = std::env::temp_dir().join(format!("vrct-config-engine-migrate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.json"), r#"{"SELECTED_TRANSCRIPTION_ENGINE": "Whisper"}"#).unwrap();
        let config = Config::new(env(&dir));
        config.load();
        assert_eq!(config.get_str("MIC_TRANSCRIPTION_ENGINE"), "Whisper");
        assert_eq!(config.get_str("SPEAKER_TRANSCRIPTION_ENGINE"), "Whisper");
        let saved = std::fs::read_to_string(dir.join("config.json")).unwrap();
        assert!(!saved.contains("SELECTED_TRANSCRIPTION_ENGINE"), "{saved}");
        // a side already set is kept
        // A previous Config can still have a debounced save in flight.
        let preset = dir.join("preset-side");
        std::fs::create_dir_all(&preset).unwrap();
        std::fs::write(preset.join("config.json"), r#"{"SELECTED_TRANSCRIPTION_ENGINE": "Whisper", "SPEAKER_TRANSCRIPTION_ENGINE": "Google"}"#).unwrap();
        let config = Config::new(env(&preset));
        config.load();
        assert_eq!(config.get_str("SPEAKER_TRANSCRIPTION_ENGINE"), "Google");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn language_names_survive_load_and_resave_in_both_config_formats() {
        for legacy in [true, false] {
            let dir = std::env::temp_dir().join(format!("vrct-language-aliases-{}-{legacy}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let mut data = if legacy {
                json!({"VERSION":"3.6.1", "SELECTED_TRANSCRIPTION_ENGINE":"Google"})
            } else {
                json!({"VERSION":"4.0.0-beta.2", "MIC_TRANSCRIPTION_ENGINE":"Whisper", "SPEAKER_TRANSCRIPTION_ENGINE":"Google"})
            };
            data["SELECTED_TRANSLATION_ENGINES"] = json!({"1":"Google", "2":"Bing", "3":"CTranslate2"});
            data["CTRANSLATE2_WEIGHT_TYPE"] = json!("nllb-200-distilled-600M-ct2-int8");
            let cases = [
                ("Myanmar", "Burmese", "Myanmar"), ("Tagalog", "Filipino", "Philippines"),
                ("Persian/Farsi", "Persian", "Iran"), ("Kiswahili", "Swahili", "Kenya"),
                ("Haitian creole", "Haitian Creole", "Haiti"), ("Nynorsk", "Norwegian Nynorsk", "Norway"),
                ("Eastern Panjabi", "Punjabi", "India"), ("Nyanja", "Chichewa", "Malawi"),
                ("Sesotho", "Southern Sotho", "Lesotho"), ("Tamil", "Tamil", "Malaysia"),
            ];
            let mut expected = json!({});
            for (i, tab) in ["1", "2", "3"].iter().enumerate() {
                for (j, (key, slot)) in [("SELECTED_YOUR_LANGUAGES", "1"), ("SELECTED_TARGET_LANGUAGES", "1"),
                    ("SELECTED_TARGET_LANGUAGES", "2"), ("SELECTED_TARGET_LANGUAGES", "3")].iter().enumerate() {
                    let (old, new, country) = cases[(i * 4 + j) % cases.len()];
                    let entry = json!({"language":old, "country":country, "enable":j != 3});
                    data[*key][*tab][*slot] = entry.clone();
                    if country == "Malaysia" {
                        data[*key][*tab][*slot]["country"] = json!("malaysia");
                    }
                    expected[*key][*tab][*slot] = entry;
                    expected[*key][*tab][*slot]["language"] = json!(new);
                }
            }
            let path = dir.join("config.json");
            std::fs::write(&path, data.to_string()).unwrap();
            for _ in 0..2 {
                let mut settings = env(&dir);
                settings.transcription_lang = serde_json::from_str(include_str!("../../data/transcription_languages.json")).unwrap();
                let config = Config::new(settings);
                config.load();
                let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
                for (key, slots) in expected.as_object().unwrap() {
                    assert_eq!(&config.get(key), slots);
                    assert_eq!(&saved[key], slots);
                }
                assert_eq!(config.get_str("MIC_TRANSCRIPTION_ENGINE"), if legacy { "Google" } else { "Whisper" });
                assert_eq!(config.get_str("SPEAKER_TRANSCRIPTION_ENGINE"), "Google");
            }
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn nllb_script_migration_precedes_language_validation_in_both_config_formats() {
        for legacy in [true, false] {
            let dir = std::env::temp_dir().join(format!("vrct-nllb-script-{}-{legacy}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let mut data = if legacy {
                json!({"SELECTED_TRANSCRIPTION_ENGINE":"Whisper"})
            } else {
                json!({"MIC_TRANSCRIPTION_ENGINE":"Whisper","SPEAKER_TRANSCRIPTION_ENGINE":"Google"})
            };
            let key = "SELECTED_TARGET_LANGUAGES";
            data[key] = default_of(key).unwrap().clone();
            data[key]["3"]["1"] = json!({"language":"Modern Standard Arabic (Romanized)","country":"Saudi Arabia","enable":true});
            data[key]["3"]["2"] = json!({"language":"Minangkabau (Arabic script)","country":"Indonesia","enable":true});
            std::fs::write(dir.join("config.json"), data.to_string()).unwrap();
            for _ in 0..2 {
                let mut env = env(&dir);
                env.transcription_lang = serde_json::from_str(include_str!("../../data/transcription_languages.json")).unwrap();
                let config = Config::new(env);
                config.load();
                assert_eq!(config.get(key)["3"]["1"], json!({"language":"English","country":"United States","enable":true}));
                assert_eq!(config.get(key)["3"]["2"], json!({"language":"French","country":"France","enable":true}));
                assert_eq!(config.get_str("MIC_TRANSCRIPTION_ENGINE"), "Whisper");
                assert_eq!(config.get_str("SPEAKER_TRANSCRIPTION_ENGINE"), if legacy { "Whisper" } else { "Google" });
            }
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// 4.0.0-beta.1's speech.cpp tables: a side whose one language on the selected tab went to speech.cpp keeps
    /// that model as local transcription (the speaker's table first, "" for none); the others keep their engine
    #[test]
    fn the_speech_tables_become_a_model_per_side() {
        let dir = std::env::temp_dir().join(format!("vrct-config-speech-migrate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let load = |text: &str| {
            std::fs::write(dir.join("config.json"), text).unwrap();
            let config = Config::new(env(&dir));
            config.load();
            ["MIC_TRANSCRIPTION_ENGINE", "MIC_SPEECH_MODEL", "SPEAKER_TRANSCRIPTION_ENGINE", "SPEAKER_SPEECH_MODEL"].map(|k| config.get_str(k))
        };
        let languages = r#""SELECTED_TAB_NO": "2",
            "SELECTED_YOUR_LANGUAGES": {"2": {"1": {"language": "Japanese", "country": "Japan", "enable": true}}},
            "SELECTED_TARGET_LANGUAGES": {"2": {"1": {"language": "English", "country": "United States", "enable": true},
                                               "2": {"language": "Korean", "country": "South Korea", "enable": false}}}"#;
        // the microphone's Japanese and English: both sides
        assert_eq!(load(&format!(r#"{{"SELECTED_TRANSCRIPTION_ENGINE": "Google", {languages},
            "SPEECH_LANGUAGE_MODELS": {{"Japanese": "haas-ja-v1.0", "English": "qwen3-asr-1.7b"}}}}"#)),
                   ["Whisper", "haas-ja-v1.0", "Whisper", "qwen3-asr-1.7b"].map(String::from));
        // the speaker's own: "" is none (its engine stays), a model is its own
        assert_eq!(load(&format!(r#"{{"SELECTED_TRANSCRIPTION_ENGINE": "Google", {languages},
            "SPEECH_LANGUAGE_MODELS": {{"Japanese": "haas-ja-v1.0", "English": "qwen3-asr-1.7b"}},
            "SPEAKER_SPEECH_LANGUAGE_MODELS": {{"English": ""}}}}"#)), ["Whisper", "haas-ja-v1.0", "Google", ""].map(String::from));
        assert_eq!(load(&format!(r#"{{"SELECTED_TRANSCRIPTION_ENGINE": "Google", {languages},
            "SPEAKER_SPEECH_LANGUAGE_MODELS": {{"English": "cohere-transcribe-2.0"}}}}"#)), ["Google", "", "Whisper", "cohere-transcribe-2.0"].map(String::from));
        // two enabled targets did not go to speech.cpp: kept as they were
        let two = languages.replace(r#""enable": false"#, r#""enable": true"#);
        assert_eq!(load(&format!(r#"{{"SELECTED_TRANSCRIPTION_ENGINE": "Google", {two}, "SELECTED_SPEECH_DEVICE": "cpu",
            "SPEECH_LANGUAGE_MODELS": {{"English": "qwen3-asr-1.7b"}}}}"#)), ["Google", "", "Google", ""].map(String::from));
        let saved = std::fs::read_to_string(dir.join("config.json")).unwrap();
        assert!(!saved.contains("SPEECH_LANGUAGE_MODELS"), "{saved}");
        // speech.cpp's own device is gone (it follows the transcription device)
        assert!(!saved.contains("SPEECH_DEVICE"), "{saved}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fresh_config_selects_and_saves_nllb() {
        let dir = std::env::temp_dir().join(format!("vrct-config-fresh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let key = "SELECTED_LLAMA_MODEL";
        let id = NLLB_CPP_MODEL;

        let config = Config::new(env(&dir));
        assert!(!config.path_config().exists());
        config.load();
        assert_eq!(config.get(key), id);
        assert!(config.get("SELECTABLE_LLAMA_WEIGHT_TYPE_LIST").as_array().unwrap().contains(&json!(id)));
        let saved: Value = serde_json::from_slice(&std::fs::read(config.path_config()).unwrap()).unwrap();
        assert_eq!(saved[key], id);

        let restored = Config::new(env(&dir));
        restored.load();
        assert_eq!(restored.get(key), id);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Models from before the consent existed are no exception: a missing key is not accepted
    #[test]
    fn the_plamo_license_is_unaccepted_by_default_and_survives_a_reload() {
        let dir = std::env::temp_dir().join(format!("vrct-config-plamo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.json"), r#"{"SELECTED_LLAMA_MODEL":"plamo-3-translate-0.8b"}"#).unwrap();
        for accepted in [false, true] {
            let config = Config::new(env(&dir));
            config.load();
            assert_eq!(config.get("PLAMO_LICENSE_ACCEPTED"), accepted);
            assert_eq!(config.get_str("SELECTED_LLAMA_MODEL"), "plamo-3-translate-0.8b");
            config.set("PLAMO_LICENSE_ACCEPTED", json!(true)).unwrap();
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn existing_ct2_and_implicit_defaults_migrate_once() {
        let root = std::env::temp_dir().join(format!("vrct-config-existing-{}", std::process::id()));
        let key = "SELECTED_LLAMA_MODEL";
        let old_key = "CTRANSLATE2_WEIGHT_TYPE";
        let engines = json!({"1":"Google","2":"CTranslate2","3":"Bing"});
        let mut cases = vec![
            ("".into(), NLLB_CPP_MODEL),
            (json!({"SELECTED_TRANSCRIPTION_ENGINE":"Whisper"}).to_string(), NLLB_CPP_MODEL),
            (json!({(key):"", "SELECTED_TRANSLATION_ENGINES":engines}).to_string(), NLLB_CPP_MODEL),
        ];
        for old in ["nllb-200-distilled-600M-ct2-int8", "nllb-200-distilled-1.3B-ct2-int8",
                    "nllb-200-3.3B-ct2-int8", "m2m100_418M-ct2-int8", "m2m100_1.2B-ct2-int8"] {
            cases.push((json!({(key):"", (old_key):old}).to_string(), NLLB_CPP_MODEL));
        }
        for id in ["hy-mt3-1.8b", "plamo-3-translate-0.8b", "plamo-3-translate-2b", NLLB_CPP_MODEL] {
            cases.push((json!({(key):id, (old_key):"m2m100_418M-ct2-int8"}).to_string(), id));
        }
        for (i, (raw, expected)) in cases.into_iter().enumerate() {
            let dir = root.join(i.to_string());
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("config.json");
            std::fs::write(&path, raw).unwrap();
            let config = Config::new(env(&dir));
            config.load();
            assert_eq!(config.get_str(key), expected, "case {i}");
            let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(saved[key], expected);
            assert!(saved.get(old_key).is_none());
            if i == 2 {
                assert_eq!(saved["SELECTED_TRANSLATION_ENGINES"], engines);
            }
            let restored = Config::new(env(&dir));
            restored.load();
            assert_eq!(restored.get_str(key), expected);
            let resaved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(resaved, saved);
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn malformed_config_uses_the_offline_default_in_memory_without_saving_on_load() {
        let dir = std::env::temp_dir().join(format!("vrct-config-malformed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        let malformed = b"{\"SELECTED_LLAMA_MODEL\":";
        std::fs::write(&path, malformed).unwrap();

        let config = Config::new(env(&dir));
        config.load();
        assert_eq!(config.get_str("SELECTED_LLAMA_MODEL"), NLLB_CPP_MODEL);
        assert_eq!(std::fs::read(&path).unwrap(), malformed);
        assert!(!dir.join("config.json.tmp").exists());

        config.save_to_file().unwrap();
        let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["SELECTED_LLAMA_MODEL"], NLLB_CPP_MODEL);
        assert_eq!(std::fs::read(dir.join("config.old-1.json")).unwrap(), malformed);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// An empty folder for one test, with this config.json
    fn folder(name: &str, config: &[u8]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vrct-config-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.json"), config).unwrap();
        dir
    }

    /// Another program has the file open: nobody else can read it, `share` says what they can do
    fn hold(path: &Path, share: u32) -> std::fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new().read(true).share_mode(share).open(path).unwrap()
    }

    fn kept(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.starts_with("config.old-")).collect();
        names.sort();
        names
    }

    const MINE: &[u8] = br#"{"UI_LANGUAGE": "ko", "AUTH_KEYS": {"DeepL_API": "my-key"}}"#;

    fn rename_after_release(from: &Path, to: &Path, held: std::fs::File, code: i32) {
        let elapsed = std::cell::Cell::new(Duration::ZERO);
        let mut held = Some(held);
        let mut attempts = 0;
        retry_rename(
            || {
                attempts += 1;
                let result = std::fs::rename(from, to);
                if attempts == 1 {
                    assert_eq!(result.as_ref().unwrap_err().raw_os_error(), Some(code));
                }
                result
            },
            || elapsed.get(),
            |delay| {
                drop(held.take().unwrap());
                elapsed.set(elapsed.get() + delay);
            },
        ).unwrap();
        assert_eq!(attempts, 2);
    }

    fn rename_config_after_release(name: &str, held_name: &str, code: i32) {
        let dir = folder(name, MINE);
        let path = dir.join("config.json");
        let tmp = dir.join("config.json.tmp");
        std::fs::write(&tmp, b"{}").unwrap();
        let held = hold(&dir.join(held_name), 3); // share reads and writes, but not deletion
        rename_after_release(&tmp, &path, held, code);
        let bytes = std::fs::read(&path).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(bytes, b"{}");
    }

    #[test]
    fn rename_config_retries_a_sharing_violation_on_the_temporary_file() {
        rename_config_after_release("rename-sharing", "config.json.tmp", 32);
    }

    #[test]
    fn rename_config_retries_access_denied_on_the_destination() {
        rename_config_after_release("rename-denied", "config.json", 5);
    }

    #[test]
    fn rename_config_stops_retrying_and_leaves_the_previous_settings() {
        for (name, held_name, code) in [
            ("save-sharing", "config.json.tmp", 32),
            ("save-denied", "config.json", 5),
        ] {
            let dir = folder(name, MINE);
            let path = dir.join("config.json");
            std::fs::write(dir.join("config.json.tmp"), b"stale").unwrap();
            let held = hold(&dir.join(held_name), 3);
            let config = Config::new(env(&dir));
            let result = config.save_to_file();
            drop(held);
            let bytes = std::fs::read(&path).unwrap();
            std::fs::remove_dir_all(&dir).unwrap();
            assert_eq!(result.unwrap_err().raw_os_error(), Some(code));
            assert_eq!(bytes, MINE);
        }
    }

    #[test]
    fn rename_config_uses_the_deadline_for_each_error() {
        for (code, limit_ms) in [(32, 500), (5, 150)] {
            let elapsed = std::cell::Cell::new(Duration::ZERO);
            let deadline = Duration::from_millis(limit_ms);
            let result = retry_rename(
                || {
                    assert!(elapsed.get() < deadline, "rename reached the deadline for error {code}");
                    Err(std::io::Error::from_raw_os_error(code))
                },
                || elapsed.get(),
                |delay| elapsed.set(elapsed.get() + delay),
            );
            assert_eq!(elapsed.get(), deadline);
            assert_eq!(result.unwrap_err().raw_os_error(), Some(code));
        }
    }

    #[test]
    fn rename_config_returns_the_last_error_if_sleep_passes_the_deadline() {
        let elapsed = std::cell::Cell::new(Duration::ZERO);
        let mut attempts = 0;
        let result = retry_rename(
            || {
                attempts += 1;
                match attempts {
                    1 => Err(std::io::Error::from_raw_os_error(32)),
                    2 => Err(std::io::Error::from_raw_os_error(5)),
                    _ => Ok(()),
                }
            },
            || elapsed.get(),
            |delay| {
                let now = elapsed.get();
                elapsed.set(if now.is_zero() { delay } else { Duration::from_millis(151) });
            },
        );
        assert_eq!(attempts, 2);
        assert_eq!(result.unwrap_err().raw_os_error(), Some(5));
    }

    #[test]
    fn rename_config_retries_when_keeping_a_damaged_file() {
        let dir = folder("rename-backup", b"broken");
        let path = dir.join("config.json");
        let backup = dir.join("config.old-1.json");
        let held = hold(&path, 3);
        rename_after_release(&path, &backup, held, 32);
        let bytes = std::fs::read(&backup).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(bytes, b"broken");
    }

    #[test]
    fn rename_config_preserves_the_backup_if_the_final_rename_fails() {
        let dir = folder("keep-before-blocked-rename", b"broken");
        let tmp = dir.join("config.json.tmp");
        std::fs::write(&tmp, b"stale").unwrap();
        let held = hold(&tmp, 3);
        let config = Config::new(env(&dir));
        let result = config.save_to_file();
        drop(held);
        let preserved = std::fs::read(dir.join("config.old-1.json")).unwrap();
        assert!(!dir.join("config.json").exists());
        assert!(serde_json::from_slice::<Value>(&std::fs::read(tmp).unwrap()).unwrap().is_object());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(result.unwrap_err().raw_os_error(), Some(32));
        assert_eq!(preserved, b"broken");
    }

    /// A start that ends while the settings are read leaves them all in config.json, not the first ones
    /// with the defaults of the others
    #[test]
    fn the_settings_read_so_far_are_not_saved() {
        // the properties saved at once come first; the microphone and the speaker ask for the devices
        let text = r#"{"MESSAGE_BOX_RATIO": 20, "MAIN_WINDOW_GEOMETRY": {"x_pos": 1, "y_pos": 2, "width": 900, "height": 700},
            "HOTKEYS": {"toggle_vrct_visibility": null, "toggle_translation": null, "toggle_transcription_send": null, "toggle_transcription_receive": null},
            "PLAMO_LICENSE_ACCEPTED": true, "SELECTED_MIC_HOST": "Windows WASAPI", "SELECTED_SPEAKER_DEVICE": "Speaker A",
            "AUTH_KEYS": {"DeepL_API": "my-key"}}"#;
        let at_once: Vec<&str> = props().iter().filter(|p| p.serialize && p.immediate_save).map(|p| p.name.as_str()).collect();
        let first: Map<String, Value> = serde_json::from_str(text).unwrap();
        assert!(at_once.iter().all(|name| first.keys().take(4).any(|k| k == name)), "{at_once:?}");
        let dir = folder("part", text.as_bytes());
        let path = dir.join("config.json");
        let seen = Arc::new(Mutex::new(vec![]));
        let mut env = env(&dir);
        env.devices = Arc::new({
            let (devices, path, seen) = (env.devices, path.clone(), seen.clone());
            move || {
                seen.lock().unwrap().push(std::fs::read_to_string(&path).unwrap());
                devices()
            }
        });
        let config = Config::new(env);
        config.load();
        let seen = seen.lock().unwrap();
        assert!(!seen.is_empty() && seen.iter().all(|s| s == text), "config.json was written while it was read");
        let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!((&saved["MESSAGE_BOX_RATIO"], &saved["AUTH_KEYS"]["DeepL_API"]), (&json!(20), &json!("my-key")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_save_of_a_start_is_tried_again() {
        let dir = folder("again", MINE);
        std::fs::create_dir(dir.join("config.json.tmp")).unwrap(); // nothing can be saved
        let config = Config::new(env(&dir));
        config.load();
        assert_eq!(std::fs::read(dir.join("config.json")).unwrap(), MINE);
        std::fs::remove_dir(dir.join("config.json.tmp")).unwrap();
        let saved = || std::fs::read(dir.join("config.json")).ok().and_then(|f| serde_json::from_slice::<Value>(&f).ok()).unwrap_or_default();
        let until = Instant::now() + Duration::from_secs(20);
        while saved().get("SELECTED_RELEASE_CHANNEL").is_none() {
            assert!(Instant::now() < until, "not saved again");
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(saved()["AUTH_KEYS"]["DeepL_API"], "my-key");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Two VRCTs of one folder: each saves what it changed itself, whatever its own copy of the rest is
    #[test]
    fn a_save_keeps_what_another_vrct_changed() {
        let dir = folder("two", MINE);
        let [one, two] = [(); 2].map(|_| Config::new(env(&dir)));
        one.load();
        two.load();
        let saved = || serde_json::from_slice::<Value>(&std::fs::read(dir.join("config.json")).unwrap()).unwrap();
        let mut keys = one.get("AUTH_KEYS");
        keys["DeepL_API"] = json!("new-key");
        one.set("AUTH_KEYS", keys).unwrap();
        one.save_changes().unwrap();
        two.set("TRANSPARENCY", json!(70)).unwrap(); // (its window moved, for example)
        two.save_changes().unwrap();
        assert_eq!((&saved()["AUTH_KEYS"]["DeepL_API"], &saved()["TRANSPARENCY"]), (&json!("new-key"), &json!(70)));
        one.set("UI_LANGUAGE", json!("ja")).unwrap();
        one.save_to_file().unwrap();
        assert_eq!((&saved()["UI_LANGUAGE"], &saved()["TRANSPARENCY"]), (&json!("ja"), &json!(70)));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A save that fails, or that cannot read the file for a moment, takes back nothing another VRCT saved
    #[test]
    fn a_failed_save_does_not_bring_back_old_settings() {
        let dir = folder("failed", MINE);
        let path = dir.join("config.json");
        let [one, two] = [(); 2].map(|_| Config::new(env(&dir)));
        one.load();
        two.load();
        two.set("TRANSPARENCY", json!(70)).unwrap();
        two.save_changes().unwrap();
        one.set("UI_LANGUAGE", json!("ja")).unwrap();
        let saved = || serde_json::from_slice::<Value>(&std::fs::read(&path).unwrap()).unwrap();
        let failed = [("replaced", 1 | 2), ("read", 4)].map(|(what, share)| {
            let held = hold(&path, share);
            let failed = one.save_changes().is_err();
            drop(held);
            (what, failed, saved()["TRANSPARENCY"].clone())
        });
        let _ = one.save_changes();
        assert_eq!((&saved()["UI_LANGUAGE"], &saved()["TRANSPARENCY"]), (&json!("ja"), &json!(70)), "{failed:?}");
        assert_eq!(failed, [("replaced", true, json!(70)), ("read", true, json!(70))]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Another VRCT saves after this one read config.json and before its first save
    #[test]
    fn what_another_vrct_saves_while_this_one_starts_is_kept() {
        let dir = folder("starts", br#"{"UI_LANGUAGE": "ko", "SELECTED_MIC_HOST": "Windows WASAPI", "AUTH_KEYS": {"DeepL_API": "my-key"}}"#);
        let path = dir.join("config.json");
        let mut env = env(&dir);
        env.devices = Arc::new({
            let (devices, path, other) = (env.devices, path.clone(), std::sync::Once::new());
            move || {
                // (the microphone's check asks for the devices)
                other.call_once(|| std::fs::write(&path, r#"{"UI_LANGUAGE": "ja", "SELECTED_MIC_HOST": "Windows WASAPI", "TRANSPARENCY": 70, "AUTH_KEYS": {"DeepL_API": "new-key"}}"#).unwrap());
                devices()
            }
        });
        let config = Config::new(env);
        config.load();
        let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        for (name, value) in [("UI_LANGUAGE", json!("ja")), ("TRANSPARENCY", json!(70))] {
            assert_eq!((&saved[name], config.get(name)), (&value, value.clone()), "{name}");
        }
        assert_eq!((&saved["AUTH_KEYS"]["DeepL_API"], &config.get("AUTH_KEYS")["DeepL_API"]), (&json!("new-key"), &json!("new-key")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Two VRCTs of one folder, each with a new API key of another service
    #[test]
    fn api_keys_of_two_services_changed_in_two_vrcts_are_both_kept() {
        for (name, [a, b, c]) in [("AUTH_KEYS", ["OpenAI_API", "Groq_API", "DeepL_API"]), ("TRANSCRIPTION_AUTH_KEYS", ["Groq_Whisper", "Deepgram", "OpenAI_Whisper"])] {
            let dir = folder("keys", json!({name: {c: "my-key"}}).to_string().as_bytes());
            let [one, two] = [(); 2].map(|_| Config::new(env(&dir)));
            one.load();
            two.load();
            let change = |config: &Config, service: &str, key: &str| {
                let mut keys = config.get(name);
                assert!(keys.get(service).is_some(), "{service}");
                keys[service] = json!(key);
                config.set(name, keys).unwrap();
                config.save_changes().unwrap();
            };
            let saved = || serde_json::from_slice::<Value>(&std::fs::read(dir.join("config.json")).unwrap()).unwrap()[name].clone();
            change(&one, a, "one");
            change(&two, b, "two");
            assert_eq!((&saved()[a], &saved()[b], &saved()[c]), (&json!("one"), &json!("two"), &json!("my-key")), "{name}");
            // the same service: the last change stays
            change(&one, b, "last");
            assert_eq!((&saved()[a], &saved()[b]), (&json!("one"), &json!("last")), "{name}");
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    /// Both write config.json.tmp: neither fails, nor loses what the other saved
    #[test]
    fn two_vrcts_that_save_at_the_same_time_lose_nothing() {
        let dir = folder("together", MINE);
        let [one, two] = [(); 2].map(|_| Config::new(env(&dir)));
        one.load();
        two.load();
        let start = std::sync::Barrier::new(2);
        let saves = |config: &Config, name: &str| {
            start.wait();
            (50..90).filter_map(|n| {
                // the other's turn: one that saves without a break can keep it waiting too long
                std::thread::sleep(Duration::from_millis(20));
                config.set(name, json!(n)).unwrap();
                config.save_changes().err()
            }).map(|e| e.to_string()).collect::<Vec<_>>()
        };
        let failed = std::thread::scope(|s| {
            let other = s.spawn(|| saves(&two, "UI_SCALING"));
            (saves(&one, "TRANSPARENCY"), other.join().unwrap())
        });
        assert_eq!(failed, (vec![], vec![]));
        let saved: Value = serde_json::from_slice(&std::fs::read(dir.join("config.json")).unwrap()).unwrap();
        assert_eq!((&saved["TRANSPARENCY"], &saved["UI_SCALING"]), (&json!(89), &json!(89)));
        assert!(!dir.join("config.json.tmp").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn legacy_watchdog_settings_do_not_prevent_config_reload() {
        let dir = folder("legacy-watchdog", br#"{
            "UI_LANGUAGE": "ja",
            "WATCHDOG_TIMEOUT": 90,
            "WATCHDOG_INTERVAL": 30
        }"#);
        let config = Config::new(env(&dir));
        config.load();
        assert_eq!(config.get_str("UI_LANGUAGE"), "ja");
        let saved: Value = serde_json::from_slice(&std::fs::read(config.path_config()).unwrap()).unwrap();
        for key in ["WATCHDOG_TIMEOUT", "WATCHDOG_INTERVAL"] {
            assert!(!schema().1.contains_key(key));
            assert!(saved.get(key).is_none());
        }

        let restored = Config::new(env(&dir));
        restored.load();
        assert_eq!(restored.get_str("UI_LANGUAGE"), "ja");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Both VRCTs start with a config.json that does not parse. One saves a new one: what the other saves later
    /// goes into that
    #[test]
    fn settings_another_vrct_has_repaired_are_not_replaced() {
        let dir = folder("repaired", b"broken");
        let [one, two] = [(); 2].map(|_| Config::new(env(&dir)));
        one.load();
        two.load();
        let saved = || serde_json::from_slice::<Value>(&std::fs::read(dir.join("config.json")).unwrap()).unwrap();
        one.set("UI_LANGUAGE", json!("ja")).unwrap();
        one.save_changes().unwrap();
        two.set("TRANSPARENCY", json!(70)).unwrap();
        two.save_changes().unwrap();
        assert_eq!((&saved()["UI_LANGUAGE"], &saved()["TRANSPARENCY"]), (&json!("ja"), &json!(70)));
        assert_eq!(kept(&dir), ["config.old-1.json"]);
        assert_eq!(std::fs::read(dir.join("config.old-1.json")).unwrap(), b"broken");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Another program has config.json open during the start: this run has the defaults, the file keeps its settings
    #[test]
    fn a_config_that_cannot_be_read_for_now_keeps_its_settings() {
        const FILE_SHARE_DELETE: u32 = 4; // it can be renamed, not read
        let dir = folder("unreadable", MINE);
        let held = hold(&dir.join("config.json"), FILE_SHARE_DELETE);
        let config = Config::new(env(&dir));
        config.load();
        config.set("TRANSPARENCY", json!(70)).unwrap();
        let failed = config.save_changes().is_err();
        drop(held);
        config.save_changes().unwrap();
        assert_eq!((failed, kept(&dir)), (true, vec![]));
        let saved: Value = serde_json::from_slice(&std::fs::read(dir.join("config.json")).unwrap()).unwrap();
        assert_eq!((&saved["UI_LANGUAGE"], &saved["AUTH_KEYS"]["DeepL_API"], &saved["TRANSPARENCY"]), (&json!("ko"), &json!("my-key"), &json!(70)));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_unusable_config_is_kept_before_the_defaults_are_saved() {
        // text in another encoding, a folder
        let dir = folder("encoding", b"{\"UI_LANGUAGE\": \"\xff\"}");
        Config::new(env(&dir)).load();
        assert_eq!(std::fs::read(dir.join("config.old-1.json")).unwrap(), b"{\"UI_LANGUAGE\": \"\xff\"}");
        std::fs::remove_file(dir.join("config.json")).unwrap();
        std::fs::create_dir(dir.join("config.json")).unwrap();
        std::fs::write(dir.join("config.json").join("mine.txt"), "mine").unwrap();
        Config::new(env(&dir)).load();
        assert_eq!(std::fs::read(dir.join("config.old-2.json").join("mine.txt")).unwrap(), b"mine");
        assert!(dir.join("config.json").is_file());
        // the new one is read, and moved by no later save
        let next = Config::new(env(&dir));
        next.load();
        next.save_to_file().unwrap();
        assert_eq!(kept(&dir), ["config.old-1.json", "config.old-2.json"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_config_that_cannot_be_kept_is_not_overwritten() {
        let dir = folder("held", MINE);
        let path = dir.join("config.json");
        let held = hold(&path, 0);
        let config = Config::new(env(&dir));
        config.load();
        assert!(config.save_to_file().is_err());
        drop(held);
        assert_eq!(std::fs::read(&path).unwrap(), MINE);
        assert!(kept(&dir).is_empty());
        // once it can be read, what this run changed is saved into it
        config.set("UI_LANGUAGE", json!("ja")).unwrap();
        config.save_to_file().unwrap();
        assert!(kept(&dir).is_empty());
        let next = Config::new(env(&dir));
        next.load();
        assert_eq!((next.get_str("UI_LANGUAGE"), &next.get("AUTH_KEYS")["DeepL_API"]), ("ja".into(), &json!("my-key")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Nothing holds config.json here: Windows would let it be replaced, and only the failed rename says no
    #[test]
    fn a_config_with_no_name_left_to_keep_it_is_not_overwritten() {
        let dir = folder("names", b"broken");
        let path = dir.join("config.json");
        let taken = |n: usize| dir.join(format!("config.old-{n}.json"));
        for n in 1..=KEPT_CONFIGS {
            std::fs::create_dir_all(taken(n).join("full")).unwrap(); // a file cannot replace it
        }
        let config = Config::new(env(&dir));
        config.load();
        assert!(config.save_to_file().is_err());
        assert!(config.save_changes().is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"broken");
        std::fs::remove_dir_all(taken(3)).unwrap();
        config.save_changes().unwrap();
        assert_eq!(std::fs::read(taken(3)).unwrap(), b"broken");
        assert!(serde_json::from_slice::<Value>(&std::fs::read(&path).unwrap()).is_ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_config_held_for_a_moment_is_read() {
        let dir = folder("moment", MINE);
        let held = hold(&dir.join("config.json"), 0);
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(held);
        });
        let config = Config::new(env(&dir));
        config.load();
        release.join().unwrap();
        assert_eq!(config.get_str("UI_LANGUAGE"), "ko");
        assert!(kept(&dir).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn kept_configs_are_limited_and_the_first_ones_stay() {
        let dir = folder("limit", b"");
        for n in 1..=KEPT_CONFIGS + 2 {
            std::fs::write(dir.join("config.json"), format!("broken {n}")).unwrap();
            let config = Config::new(env(&dir));
            config.load();
            config.save_to_file().unwrap();
        }
        assert_eq!(kept(&dir).len(), KEPT_CONFIGS);
        for n in 1..KEPT_CONFIGS {
            assert_eq!(std::fs::read_to_string(dir.join(format!("config.old-{n}.json"))).unwrap(), format!("broken {n}"));
        }
        let last = std::fs::read_to_string(dir.join(format!("config.old-{KEPT_CONFIGS}.json"))).unwrap();
        assert_eq!(last, format!("broken {}", KEPT_CONFIGS + 2));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_log_of_a_broken_config_has_none_of_it() {
        // serde_json quotes a value of the wrong type: the first is such a file
        for text in [r#""my-key""#, r#"{"AUTH_KEYS": {"DeepL_API": "my-key"#, r#"{"AUTH_KEYS": my-key}"#] {
            let error = serde_json::from_str::<Map<String, Value>>(text).unwrap_err();
            let logged = json_error(&error);
            assert!(!logged.contains("my-key") && logged.contains("line 1"), "{logged}");
        }
    }

    fn reject_setting(name: &str, value: Value) -> Rejected {
        let dir = folder(name, b"");
        let config = Config::new(env(&dir));
        let rejected = config.set(name, value).unwrap_err();
        drop(config);
        std::fs::remove_dir_all(dir).unwrap();
        rejected
    }

    fn check_secret_rejection(name: &str, value: Value) {
        let rejected = reject_setting(name, value);
        let wrapped = anyhow::Error::from(rejected.clone()).context("loading config");
        for text in [rejected.to_string(), format!("{rejected:?}"), format!("{rejected:#?}"),
            format!("{wrapped:#}"), format!("{wrapped:?}"), format!("{wrapped:#?}")]
        {
            assert!(text.contains(name), "{text}");
            assert!(!text.contains("dummy-config-secret"), "{text}");
        }
    }

    #[test]
    fn translation_key_rejections_omit_values_from_error_formats() {
        check_secret_rejection("AUTH_KEYS", json!("dummy-config-secret"));
    }

    #[test]
    fn transcription_key_rejections_omit_values_from_error_formats() {
        check_secret_rejection("TRANSCRIPTION_AUTH_KEYS", json!("dummy-config-secret"));
    }

    #[test]
    fn websocket_token_rejections_omit_values_from_error_formats() {
        check_secret_rejection("WEBSOCKET_AUTH_TOKEN", json!(["dummy-config-secret"]));
    }

    #[test]
    fn ordinary_rejection_formats_keep_the_property_and_value() {
        let rejected = reject_setting("UI_LANGUAGE", json!("not a language"));
        assert_eq!(rejected.to_string(), "Invalid value for UI_LANGUAGE: 'not a language'");
        assert_eq!(format!("{rejected:?}"), "Rejected { name: \"UI_LANGUAGE\", value: String(\"not a language\") }");
    }

    #[test]
    fn a_first_start_keeps_nothing() {
        let dir = folder("first", b"");
        std::fs::remove_file(dir.join("config.json")).unwrap();
        Config::new(env(&dir)).load();
        assert!(dir.join("config.json").is_file() && kept(&dir).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn offline_engine_and_model_survive_config_reload() {
        let dir = std::env::temp_dir().join(format!("vrct-config-offline-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let config = Config::new(env(&dir));
        let engines = config.get("SELECTED_TRANSLATION_ENGINES");
        let mut obsolete = engines.clone();
        obsolete["1"] = json!("LlamaCpp");
        config.set("SELECTED_TRANSLATION_ENGINES", obsolete).unwrap();
        assert_eq!(config.get("SELECTED_TRANSLATION_ENGINES"), engines);
        for id in ["hy-mt3-1.8b", NLLB_CPP_MODEL] {
            config.set("SELECTED_LLAMA_MODEL", json!(id)).unwrap();
            config.save_to_file().unwrap();
            let restored = Config::new(env(&dir));
            restored.load();
            assert_eq!(restored.get("SELECTED_LLAMA_MODEL"), id);
            assert_eq!(restored.get("SELECTED_TRANSLATION_ENGINES"), engines);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn whisper_migration_keeps_the_model_language_and_explicit_cpu() {
        let dir = std::env::temp_dir().join(format!("vrct-whisper-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let settings = json!({"WHISPER_WEIGHT_TYPE":"large-v3-turbo-int8","MIC_TRANSCRIPTION_ENGINE":"Whisper",
            "SELECTED_YOUR_LANGUAGES":{"1":{"1":{"language":"English","country":"United States","enable":true}}},
            "SELECTED_TRANSCRIPTION_COMPUTE_DEVICE":{"device":"cpu","device_name":"cpu","device_index":0,"compute_types":["int8"]},
            "SELECTED_TRANSCRIPTION_COMPUTE_TYPE":"int8"});
        std::fs::write(dir.join("config.json"), settings.to_string()).unwrap();
        let config = Config::new(env(&dir));
        config.load();
        assert_eq!(config.get("WHISPER_WEIGHT_TYPE"), "large-v3-turbo-int8");
        assert_eq!(config.get("MIC_TRANSCRIPTION_ENGINE"), "Whisper");
        assert_eq!(config.get("SELECTED_YOUR_LANGUAGES")["1"]["1"]["language"], "English");
        assert_eq!(config.get("SELECTED_TRANSCRIPTION_COMPUTE_DEVICE"), crate::compute::transcription_device(true));
        assert_eq!(config.get("SELECTED_TRANSCRIPTION_COMPUTE_TYPE"), "auto");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn retired_whisper_weights_are_migrated_and_saved_on_load() {
        let dir = std::env::temp_dir().join(format!("vrct-whisper-retired-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        let key = "WHISPER_WEIGHT_TYPE";
        for profile in [
            json!({"SELECTED_TRANSCRIPTION_ENGINE": "Whisper"}), // v3.6 / CT2
            json!({"MIC_TRANSCRIPTION_ENGINE": "Whisper", "SPEAKER_TRANSCRIPTION_ENGINE": "Whisper",
                   "SPEAKER_SPEECH_MODEL": "haas-ja-v1.0", "TRANSCRIPTION_FALLBACK_ENGINE": "Whisper",
                   "SELECTED_CUSTOM_WHISPER_MODEL": "large-v2"}),
        ] {
            for (saved, expected) in [
                ("large-v1", "large-v3"), ("large-v2", "large-v3"), ("tiny", "tiny"), ("base", "base"),
                ("small", "small"), ("medium", "medium"), ("large-v3", "large-v3"),
                ("large-v3-turbo-int8", "large-v3-turbo-int8"), ("large-v3-turbo", "large-v3-turbo"),
            ] {
                let mut settings = profile.clone();
                settings[key] = json!(saved);
                std::fs::write(&path, settings.to_string()).unwrap();

                let config = Config::new(env(&dir));
                config.load();
                assert_eq!(config.get(key), expected, "loaded {saved}");
                let persisted: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
                assert_eq!(persisted[key], expected, "saved {saved}");

                let restarted = Config::new(env(&dir));
                restarted.load();
                assert_eq!(restarted.get(key), expected, "reloaded {saved}");
                assert_eq!(restarted.get("MIC_TRANSCRIPTION_ENGINE"), "Whisper");
                assert_eq!(restarted.get("SPEAKER_TRANSCRIPTION_ENGINE"), "Whisper");
                assert_eq!(restarted.get("TRANSCRIPTION_FALLBACK_ENGINE"), "Whisper");
                for key in ["SPEAKER_SPEECH_MODEL", "SELECTED_CUSTOM_WHISPER_MODEL"] {
                    if let Some(value) = profile.get(key) {
                        assert_eq!(restarted.get(key), *value);
                    }
                }
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn legacy_translation_cpu_stays_cpu_and_cuda_becomes_auto() {
        let dir = std::env::temp_dir().join(format!("vrct-translation-device-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let key = "SELECTED_TRANSLATION_COMPUTE_DEVICE";
        let cpu = crate::compute::transcription_device(true);
        let auto = crate::compute::transcription_device(false);
        for (saved, expected) in [
            (json!({"device":"cpu","device_name":"cpu","device_index":0,"compute_types":["auto","int8"]}), cpu.clone()),
            (json!({"device":"cuda","device_name":"GPU","device_index":0,"compute_types":["auto"],"vendor":"amd"}), auto),
            (cpu.clone(), cpu),
        ] {
            for (model, expected_model) in [("", NLLB_CPP_MODEL), ("hy-mt3-1.8b", "hy-mt3-1.8b")] {
                let path = dir.join("config.json");
                std::fs::write(&path, json!({(key): saved, "SELECTED_LLAMA_MODEL": model}).to_string()).unwrap();
                let config = Config::new(env(&dir));
                config.load();
                assert_eq!(config.get(key), expected);
                assert_eq!(config.get_str("SELECTED_LLAMA_MODEL"), expected_model);
                let persisted: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
                assert_eq!(persisted[key], expected);
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn v400_translation_and_transcription_devices_migrate_separately() {
        let dir = folder("v400-devices", b"");
        let cpu = crate::compute::transcription_device(true);
        let auto = crate::compute::transcription_device(false);
        let saved_gpu = json!({"device":"cuda","device_index":0,"device_name":"NVIDIA GPU","compute_types":["auto","float16","int8"],"vendor":"nvidia"});
        let saved_cpu = json!({"device":"cpu","device_index":0,"device_name":"cpu","compute_types":["auto","int8"]});
        let keys = ["SELECTED_TRANSLATION_COMPUTE_DEVICE", "SELECTED_TRANSCRIPTION_COMPUTE_DEVICE"];
        for [translation, transcription] in [
            [(&saved_gpu, &auto, &cpu), (&saved_cpu, &cpu, &auto)],
            [(&saved_cpu, &cpu, &auto), (&saved_gpu, &auto, &cpu)],
        ] {
            let path = dir.join("config.json");
            std::fs::write(&path, json!({(keys[0]): translation.0, (keys[1]): transcription.0}).to_string()).unwrap();
            let config = Config::new(env(&dir));
            // The opposite device: a value that load() rejects stays, and does not look like the migrated one.
            config.put(keys[0], translation.2.clone());
            config.put(keys[1], transcription.2.clone());
            config.load();
            let persisted: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            for (key, (saved, expected, _)) in keys.into_iter().zip([translation, transcription]) {
                assert_eq!(config.get(key), *expected, "loaded {key} from {saved}");
                assert_eq!(persisted[key], *expected, "saved {key} from {saved}");
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn checks_like_python() {
        let dir = std::env::temp_dir().join(format!("vrct-config-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let c = Config::new(env(&dir));
        // isinstance(True, int)
        assert!(c.set("TRANSPARENCY", json!(true)).is_ok());
        assert!(c.set("TRANSPARENCY", json!(80.5)).is_err());
        assert!(c.set("TRANSPARENCY", Value::Null).is_ok());
        assert!(c.set("UI_LANGUAGE", json!("xx")).is_err());
        assert!(c.set("UI_LANGUAGE", json!("ja")).is_ok());
        assert!(c.set("OCR_POLL_INTERVAL_MS", json!(99)).is_err());
        assert!(c.set("OCR_POLL_INTERVAL_MS", Value::Null).is_err());
        assert!(c.set("WEBSOCKET_HOST", json!("0.0.0.0")).is_err());
        assert!(c.set("WEBSOCKET_HOST", json!("::1")).is_ok());
        // a Hub mirror: an https origin
        for ok in ["https://huggingface.co", "https://hf-mirror.com/", "https://127.0.0.1:8443"] {
            assert!(c.set("HF_ENDPOINT", json!(ok)).is_ok(), "{ok}");
        }
        for bad in [json!("http://huggingface.co"), json!("https://hf-mirror.com/x"), json!("https://a.com?b"), json!("https://a.com#b"),
                    json!("https://u:p@a.com"), json!("ftp://a.com"), json!("huggingface.co"), json!(""), json!(1), Value::Null] {
            assert!(c.set("HF_ENDPOINT", bad.clone()).is_err(), "{bad}");
        }
        assert_eq!(c.get("HF_ENDPOINT"), json!("https://127.0.0.1:8443"));
        // a bad entry keeps its old value
        c.set("MAIN_WINDOW_GEOMETRY", json!({"x_pos": 1, "y_pos": "a", "width": 2, "height": 3})).unwrap();
        assert_eq!(c.get("MAIN_WINDOW_GEOMETRY"), json!({"x_pos": 1, "y_pos": 0, "width": 2, "height": 3}));
        c.set("OVERLAY_SMALL_LOG_SETTINGS", json!({"x_pos": 1, "y_pos": 0.0, "z_pos": 0.0, "x_rotation": 0.0, "y_rotation": 0.0,
            "z_rotation": 0.0, "display_duration": 2.5, "fadeout_duration": 1, "opacity": 1, "ui_scaling": 1.0, "tracker": "Playspace"})).unwrap();
        let s = c.get("OVERLAY_SMALL_LOG_SETTINGS");
        assert_eq!((s["x_pos"].clone(), s["display_duration"].clone(), s["tracker"].clone()), (json!(1.0), json!(5), json!("HMD")));
        // a setting saved before "locked" existed keeps its position, locked off; only a bool locks
        c.set("OVERLAY_LARGE_LOG_SETTINGS", json!({"x_pos": 0.3, "y_pos": 0.0, "z_pos": 0.0, "x_rotation": 0.0, "y_rotation": 0.0,
            "z_rotation": 0.0, "display_duration": 5, "fadeout_duration": 2, "opacity": 1.0, "ui_scaling": 1.0, "tracker": "LeftHand"})).unwrap();
        let l = c.get("OVERLAY_LARGE_LOG_SETTINGS");
        assert_eq!((l["x_pos"].clone(), l["locked"].clone()), (json!(0.3), json!(false)));
        let with = |locked: Value| json!({"x_pos": 0.3, "y_pos": 0.0, "z_pos": 0.0, "x_rotation": 0.0, "y_rotation": 0.0,
            "z_rotation": 0.0, "display_duration": 5, "fadeout_duration": 2, "opacity": 1.0, "ui_scaling": 1.0, "tracker": "LeftHand", "locked": locked});
        c.set("OVERLAY_LARGE_LOG_SETTINGS", with(json!(true))).unwrap();
        assert_eq!(c.get("OVERLAY_LARGE_LOG_SETTINGS")["locked"], json!(true));
        c.set("OVERLAY_LARGE_LOG_SETTINGS", with(json!("yes"))).unwrap();
        assert_eq!(c.get("OVERLAY_LARGE_LOG_SETTINGS")["locked"], json!(true));
        for name in ["MIC_WORD_FILTER", "TRANSCRIPTION_HINT_WORDS"] {
            assert_eq!(c.set(name, json!(["a", 1, "a", "b"])), Ok(()));
            assert_eq!(c.get(name), json!(["a", "b"]));
        }
        // the Rust backend's devices: PortAudio hosts move to WASAPI, an MME name cut at 31 characters
        c.set("SELECTED_MIC_HOST", json!("MME")).unwrap();
        assert_eq!(c.get("SELECTED_MIC_HOST"), json!("Windows WASAPI"));
        c.set("SELECTED_MIC_DEVICE", json!("Microphone (Realtek High Defini")).unwrap();
        assert_eq!(c.get("SELECTED_MIC_DEVICE"), json!("Microphone (Realtek High Definition Audio)"));
        assert!(c.set("SELECTED_SPEAKER_DEVICE", json!("nope")).is_err());
        c.set("SELECTED_SPEAKER_DEVICE", json!("Offline.exe [Application]")).unwrap();
        assert_eq!(c.get("SELECTED_SPEAKER_DEVICE"), json!("Offline.exe [Application]"));
        c.set("SELECTED_YOUR_LANGUAGES", json!({"1": {"1": {"language": "English", "country": "United States", "enable": false}}})).unwrap();
        c.set("SELECTED_YOUR_LANGUAGES", json!({"1": {"1": {"language": "Klingon", "country": "x", "enable": true}}, "9": {"1": {}}})).unwrap();
        assert_eq!(c.get("SELECTED_YOUR_LANGUAGES"),
                   json!({"1": {"1": {"language": "English", "country": "United States", "enable": false}}, "9": {"1": null}}));
        c.save_to_file().unwrap();
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("config.json")).unwrap()).unwrap();
        assert_eq!(saved["UI_LANGUAGE"], json!("ja"));
        assert!(saved.get("VERSION").is_none() && saved.get("ENABLE_TRANSLATION").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
