//! The transcription APIs (controller.py: Groq / OpenAI Whisper, a custom server, Deepgram): a key
//! replaces the previous key only when it lists models. Each recording session builds its provider.
use super::engines::{fallback_unsupported_languages_for_transcription_engine, update_transcription_engine, TRANSCRIPTION_ENGINE_KEYS};
use super::translation_api::exception;
use super::{current, App};
use crate::asr;
use crate::errors;
use crate::ipc::{self, Reply};
use crate::logs;
use crate::pyjson::py_str;
use anyhow::Result;
use serde_json::{json, Map, Value};

type Data = Option<Value>;
/// (model name, its languages)
type Models = Vec<(String, Vec<String>)>;

const GROQ_WHISPER_BASE_URL: &str = "https://api.groq.com/openai/v1";
const OPENAI_WHISPER_BASE_URL: &str = "https://api.openai.com/v1";

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Api {
    Groq,
    OpenAi,
    Custom,
    Deepgram,
}

impl Api {
    pub(super) fn for_engine(engine: &str) -> Option<Self> {
        [Self::Groq, Self::OpenAi, Self::Custom, Self::Deepgram].into_iter().find(|api| api.key() == engine)
    }

    fn key(self) -> &'static str {
        match self {
            Api::Groq => "Groq_Whisper",
            Api::OpenAi => "OpenAI_Whisper",
            Api::Custom => "Custom_Whisper",
            Api::Deepgram => "Deepgram",
        }
    }

    fn display(self) -> &'static str {
        match self {
            Api::Groq => "Groq Whisper",
            Api::OpenAi => "OpenAI Whisper",
            Api::Custom => "Custom Whisper",
            Api::Deepgram => "Deepgram",
        }
    }

    /// The X of SELECTABLE_X_MODEL_LIST / SELECTED_X_MODEL
    pub(super) fn x(self) -> &'static str {
        match self {
            Api::Groq => "GROQ_WHISPER",
            Api::OpenAi => "OPENAI_WHISPER",
            Api::Custom => "CUSTOM_WHISPER",
            Api::Deepgram => "DEEPGRAM",
        }
    }
}

fn list_name(api: Api) -> String {
    format!("SELECTABLE_{}_MODEL_LIST", api.x())
}

fn selected_name(api: Api) -> String {
    format!("SELECTED_{}_MODEL", api.x())
}

fn push_list(app: &App, api: Api) -> Result<()> {
    app.run(200, &format!("selectable_{}_model_list", api.x().to_lowercase()), app.config.get(&list_name(api)))
}

fn push_selected(app: &App, api: Api) -> Result<()> {
    app.run(200, &format!("selected_{}_model", api.x().to_lowercase()), app.config.get(&selected_name(api)))
}

fn set_key(app: &App, api: Api, value: Value) {
    app.config.put_item("TRANSCRIPTION_AUTH_KEYS", api.key(), value);
    app.config.request_save(false);
}

fn key(app: &App, api: Api) -> Value {
    app.config.get("TRANSCRIPTION_AUTH_KEYS").get(api.key()).cloned().unwrap_or(Value::Null)
}

fn status(app: &App, api: Api, available: bool) {
    app.config.put_item("SELECTABLE_TRANSCRIPTION_ENGINE_STATUS", api.key(), json!(available));
}

/// The key checked at `base_url` (Deepgram: its own API) and its models (name, languages)
pub(super) fn fetch_models(http: &crate::net::Http, api: Api, api_key: &str, base_url: &str) -> Result<Models> {
    if api == Api::Deepgram {
        return asr::fetch_deepgram_models(http, api_key);
    }
    let keywords = (api != Api::Custom).then_some(&asr::TRANSCRIPTION_MODEL_KEYWORDS[..]);
    Ok(asr::whisper_api_models(http, api_key, base_url, keywords)?
        .into_iter().map(|name| (name, vec![])).collect())
}

pub(super) fn base_url(app: &App, api: Api) -> String {
    match api {
        Api::Groq => GROQ_WHISPER_BASE_URL.into(),
        Api::OpenAi => OPENAI_WHISPER_BASE_URL.into(),
        Api::Custom => app.config.get_str("TRANSCRIPTION_CUSTOM_URL"),
        Api::Deepgram => String::new(),
    }
}

/// The models in the settings (Deepgram: with their languages), the selected one kept if listed
fn take_models(app: &App, api: Api, models: Models) -> Result<()> {
    let names: Vec<&String> = models.iter().map(|(n, _)| n).collect();
    app.config.set(&list_name(api), json!(names))?;
    if api == Api::Deepgram {
        let languages: Map<String, Value> = models.iter().map(|(n, l)| (n.clone(), json!(l))).collect();
        app.config.set("DEEPGRAM_MODEL_LANGUAGES", Value::Object(languages))?;
    }
    push_list(app, api)?;
    let selected = app.config.get(&selected_name(api));
    if !names.iter().any(|n| json!(n) == selected) {
        app.config.set(&selected_name(api), json!(names[0]))?;
    }
    push_selected(app, api)
}

fn set_auth_key(app: &App, api: Api, data: Data) -> Result<Reply> {
    let service = app.engine_edits.service(api.key());
    ipc::log(format!("Set {} Auth Key", api.display()));
    let data = crate::pyfmt::strip(&py_str(&data.unwrap_or(Value::Null))).to_string();
    let attempt = || -> Result<Reply> {
        let failed = || errors::error("TRANSCRIPTION_API_AUTH_FAILED", key(app, api));
        if data.is_empty() {
            return Ok(failed());
        }
        let (revision, url) = {
            let edit = super::auth_check::begin_edit(&service);
            (*edit, base_url(app, api))
        };
        let models = fetch_models(&app.model.http, api, &data, &url);
        let Some(_edit) = super::auth_check::finish_edit(&service, revision) else {
            return Ok(failed());
        };
        let Ok(models) = models else { return Ok(failed()) };
        if models.is_empty() {
            let code = if api == Api::Custom { "REMOTE_MODELS_MISSING" } else { "TRANSCRIPTION_API_AUTH_FAILED" };
            return Ok(errors::error(code, key(app, api)));
        }
        set_key(app, api, json!(data));
        status(app, api, true);
        take_models(app, api, models)?;
        update_transcription_engine(app, &[])?;
        Ok(Reply::ok(key(app, api)))
    };
    Ok(attempt().unwrap_or_else(|_| {
        logs::error(&format!("set {} auth key", api.key()), &"Unable to save transcription key");
        exception(&anyhow::anyhow!("Unable to save transcription key"), key(app, api))
    }))
}

fn del_auth_key(app: &App, api: Api) -> Result<Reply> {
    let service = app.engine_edits.service(api.key());
    let _edit = super::auth_check::begin_edit(&service);
    set_key(app, api, Value::Null);
    app.config.set(&list_name(api), json!([]))?;
    if api == Api::Deepgram {
        app.config.set("DEEPGRAM_MODEL_LANGUAGES", json!({}))?;
    }
    app.config.set(&selected_name(api), Value::Null)?;
    push_list(app, api)?;
    push_selected(app, api)?;
    status(app, api, false);
    update_transcription_engine(app, &[])?;
    Ok(Reply::ok(key(app, api)))
}

/// A model of the saved list, else MODEL_TRANSCRIPTION_INVALID
fn set_model(app: &App, api: Api, data: Data) -> Result<Reply> {
    let service = app.engine_edits.service(api.key());
    let _edit = super::auth_check::begin_edit(&service);
    let data = data.unwrap_or(Value::Null);
    ipc::print_log(&format!("Set {} Model", api.display()), &data);
    let data = json!(py_str(&data));
    if !app.config.get(&list_name(api)).as_array().is_some_and(|l| l.contains(&data)) {
        return Ok(errors::error("MODEL_TRANSCRIPTION_INVALID", app.config.get(&selected_name(api))));
    }
    app.config.set(&selected_name(api), data)?;
    // Deepgram's languages differ by model: the selection and the list follow when it is in use
    if api == Api::Deepgram && TRANSCRIPTION_ENGINE_KEYS.iter().any(|key| app.config.get_str(key) == "Deepgram") {
        fallback_unsupported_languages_for_transcription_engine(app)?;
        app.run(200, "selectable_language_list", app.model.list_language_and_country(&app.config))?;
    }
    current(app, &selected_name(api))
}

macro_rules! apis {
    ($($api:ident: $set_key:ident, $del_key:ident, $set_model:ident;)*) => {$(
        pub fn $set_key(app: &App, data: Data) -> Result<Reply> {
            set_auth_key(app, Api::$api, data)
        }
        pub fn $del_key(app: &App, _: Data) -> Result<Reply> {
            del_auth_key(app, Api::$api)
        }
        pub fn $set_model(app: &App, data: Data) -> Result<Reply> {
            set_model(app, Api::$api, data)
        }
    )*};
}

apis! {
    Groq: set_groq_whisper_auth_key, del_groq_whisper_auth_key, set_groq_whisper_model;
    OpenAi: set_open_ai_whisper_auth_key, del_open_ai_whisper_auth_key, set_open_ai_whisper_model;
    Custom: set_custom_whisper_auth_key, del_custom_whisper_auth_key, set_custom_whisper_model;
    Deepgram: set_deepgram_auth_key, del_deepgram_auth_key, set_deepgram_model;
}

/// setCustomWhisperURL: without a key only kept; with one, kept once it lists models
pub fn set_custom_whisper_url(app: &App, data: Data) -> Result<Reply> {
    let service = app.engine_edits.service(Api::Custom.key());
    let data = data.unwrap_or(Value::Null);
    ipc::print_log("Set Custom Whisper URL", &data);
    let data = crate::pyfmt::strip(&py_str(&data)).to_string();
    let api = Api::Custom;
    let unavailable = |code| -> Result<Reply> {
        status(app, api, false);
        app.config.set(&list_name(api), json!([]))?;
        app.config.set(&selected_name(api), Value::Null)?;
        push_list(app, api)?;
        push_selected(app, api)?;
        update_transcription_engine(app, &[])?;
        Ok(errors::error(code, app.config.get("TRANSCRIPTION_CUSTOM_URL")))
    };
    let attempt = || -> Result<Reply> {
        let (revision, saved_key) = {
            let edit = super::auth_check::begin_edit(&service);
            let saved_key = key(app, api);
            if saved_key.as_str().is_none_or(str::is_empty) {
                app.config.set("TRANSCRIPTION_CUSTOM_URL", json!(data))?;
                return current(app, "TRANSCRIPTION_CUSTOM_URL");
            }
            (*edit, saved_key)
        };
        let models = fetch_models(&app.model.http, api, saved_key.as_str().unwrap_or_default(), &data);
        let Some(_edit) = super::auth_check::finish_edit(&service, revision) else {
            return Ok(errors::error("CONNECTION_TRANSCRIPTION_CUSTOM_URL_INVALID", app.config.get("TRANSCRIPTION_CUSTOM_URL")));
        };
        match models {
            Ok(models) if !models.is_empty() => {
                app.config.set("TRANSCRIPTION_CUSTOM_URL", json!(data))?;
                status(app, api, true);
                take_models(app, api, models)?;
                update_transcription_engine(app, &[])?;
                current(app, "TRANSCRIPTION_CUSTOM_URL")
            }
            Ok(_) => unavailable("REMOTE_MODELS_MISSING"),
            Err(_) => unavailable("CONNECTION_TRANSCRIPTION_CUSTOM_URL_INVALID"),
        }
    };
    Ok(attempt().unwrap_or_else(|e| {
        logs::error("set custom whisper URL", &format!("{e:#}"));
        exception(&e, app.config.get("TRANSCRIPTION_CUSTOM_URL"))
    }))
}
