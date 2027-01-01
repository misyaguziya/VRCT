//! The translation engines with a key, a server or a model list (controller.py's
//! TRANSLATION_PROVIDER_REGISTRY / CONNECTION_PROVIDER_REGISTRY handlers, DeepL, OpenAI-compatible):
//! a new key replaces the existing connection after validation.
use super::engines::update_translation_engine_and_engine_list;
use super::{current, App};
use crate::config::Rejected;
use crate::errors;
use crate::ipc::{self, Reply};
use crate::logs;
use crate::pyjson::py_str;
use crate::translate::deepl::DeepL;
use crate::translate::llm::{append_prompt_instructions, select_plamo_model, Engine, LlmClient};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};

type Data = Option<Value>;

pub fn get_translation_prompt_settings(app: &App, _: Data) -> Result<Reply> {
    let saved = app.config.get("TRANSLATION_PROMPT_INSTRUCTIONS");
    let translator = app.model.translator.read().unwrap();
    let mut settings = serde_json::Map::new();
    for engine in Engine::ALL {
        let mut prompt = match translator.llm_client(engine) {
            Some(client) => client.prompt_template().to_owned(),
            None => {
                let document = engine.read_prompt(translator.settings_dir());
                match document {
                    Ok(document) => {
                        let Some(template) = document["system_prompt"].as_str() else { continue };
                        template.to_owned()
                    }
                    Err(error) => {
                        logs::error("read translation prompt", &format!("{error:#}"));
                        continue;
                    }
                }
            }
        };
        let instructions = saved[engine.key()].as_str().unwrap_or_default();
        append_prompt_instructions(&mut prompt, instructions);
        settings.insert(engine.key().into(), json!({"prompt": prompt, "instructions": instructions}));
    }
    Ok(Reply::ok(settings))
}

pub fn set_translation_prompt_settings(app: &App, data: Data) -> Result<Reply> {
    let data = data.unwrap_or_default();
    let (Some(engine), Some(instructions)) = (data["engine"].as_str(), data["instructions"].as_str()) else {
        return Ok(errors::error("GENERAL_EXCEPTION", Value::Null));
    };
    if !Engine::ALL.iter().any(|candidate| candidate.key() == engine) {
        return Ok(errors::error("GENERAL_EXCEPTION", Value::Null));
    }
    app.config.put_item("TRANSLATION_PROMPT_INSTRUCTIONS", engine, json!(instructions.trim()));
    app.config.request_save(false);
    get_translation_prompt_settings(app, None)
}

/// An engine of the key + model list registry (translation_providers.py's TranslationEngineSpec)
struct KeySpec {
    engine: Engine,
    min_length: usize,
    prefix: &'static str,
    error_auth_invalid: &'static str,
    error_auth_failed: &'static str,
    error_model_invalid: &'static str,
    list: &'static str,
    selected: &'static str,
}

/// An engine reached by a server (ConnectionEngineSpec)
struct ServerSpec {
    engine: Engine,
    error_connection_failed: &'static str,
    error_model_invalid: &'static str,
    list: &'static str,
    selected: &'static str,
}

const PLAMO: KeySpec = KeySpec { engine: Engine::Plamo, min_length: 72, prefix: "", error_auth_invalid: "AUTH_PLAMO_LENGTH",
    error_auth_failed: "AUTH_PLAMO_FAILED", error_model_invalid: "MODEL_PLAMO_INVALID", list: "PLAMO", selected: "PLAMO" };
const GEMINI: KeySpec = KeySpec { engine: Engine::Gemini, min_length: 39, prefix: "", error_auth_invalid: "AUTH_GEMINI_LENGTH",
    error_auth_failed: "AUTH_GEMINI_FAILED", error_model_invalid: "MODEL_GEMINI_INVALID", list: "GEMINI", selected: "GEMINI" };
const OPENAI: KeySpec = KeySpec { engine: Engine::OpenAi, min_length: 164, prefix: "sk-", error_auth_invalid: "AUTH_OPENAI_INVALID",
    error_auth_failed: "AUTH_OPENAI_FAILED", error_model_invalid: "MODEL_OPENAI_INVALID", list: "OPENAI", selected: "OPENAI" };
const GROQ: KeySpec = KeySpec { engine: Engine::Groq, min_length: 40, prefix: "gsk", error_auth_invalid: "AUTH_GROQ_INVALID",
    error_auth_failed: "AUTH_GROQ_FAILED", error_model_invalid: "MODEL_GROQ_INVALID", list: "GROQ", selected: "GROQ" };
const OPENROUTER: KeySpec = KeySpec { engine: Engine::OpenRouter, min_length: 20, prefix: "", error_auth_invalid: "AUTH_OPENROUTER_INVALID",
    error_auth_failed: "AUTH_OPENROUTER_FAILED", error_model_invalid: "MODEL_OPENROUTER_INVALID", list: "OPENROUTER", selected: "OPENROUTER" };
const LMSTUDIO: ServerSpec = ServerSpec { engine: Engine::LmStudio, error_connection_failed: "CONNECTION_LMSTUDIO_FAILED",
    error_model_invalid: "MODEL_LMSTUDIO_INVALID", list: "LMSTUDIO", selected: "LMSTUDIO" };
const OLLAMA: ServerSpec = ServerSpec { engine: Engine::Ollama, error_connection_failed: "CONNECTION_OLLAMA_FAILED",
    error_model_invalid: "MODEL_OLLAMA_INVALID", list: "OLLAMA", selected: "OLLAMA" };

/// SELECTABLE_X_MODEL_LIST / SELECTED_X_MODEL and their pushes (selectable_x_model_list / selected_x_model)
fn list_name(x: &str) -> String {
    format!("SELECTABLE_{x}_MODEL_LIST")
}

fn selected_name(x: &str) -> String {
    format!("SELECTED_{x}_MODEL")
}

fn push_list(app: &App, x: &str) -> Result<()> {
    app.run(200, &format!("selectable_{}_model_list", x.to_lowercase()), app.config.get(&list_name(x)))
}

fn push_selected(app: &App, x: &str) -> Result<()> {
    app.run(200, &format!("selected_{}_model", x.to_lowercase()), app.config.get(&selected_name(x)))
}

fn display_name(engine: Engine) -> &'static str {
    let key = engine.key();
    key.strip_suffix("_API").unwrap_or(key)
}

/// Save one field without replacing concurrent edits to another service.
fn set_auth_key(app: &App, key: &str, value: Value) {
    app.config.put_item("AUTH_KEYS", key, value);
    app.config.request_save(false);
}

fn auth_key(app: &App, key: &str) -> Value {
    app.config.get("AUTH_KEYS").get(key).cloned().unwrap_or(Value::Null)
}

fn status(app: &App, key: &str, available: bool) {
    app.config.put_item("SELECTABLE_TRANSLATION_ENGINE_STATUS", key, json!(available));
}

fn refresh_registry_engine(app: &App, engine: Engine) -> Result<()> {
    update_translation_engine_and_engine_list(app)?;
    if engine == Engine::Plamo {
        app.run(200, "selectable_language_list", app.model.list_language_and_country(&app.config))?;
    }
    Ok(())
}

fn model_to_keep(app: &App, x: &str, models: &[String]) -> Option<String> {
    let saved = app.config.get_str(&selected_name(x));
    if x == PLAMO.list {
        return select_plamo_model(models, &saved).map(str::to_owned);
    }
    models.iter().find(|m| m.as_str() == saved).or_else(|| models.first()).cloned()
}

/// Save the model list and keep a valid selection, or choose the provider's default.
fn take_models(app: &App, x: &str, models: Vec<String>) -> Result<()> {
    let selected = model_to_keep(app, x, &models);
    store_models(app, x, models, selected)
}

fn store_models(app: &App, x: &str, models: Vec<String>, selected: Option<String>) -> Result<()> {
    app.config.set(&list_name(x), json!(models))?;
    push_list(app, x)?;
    if x != PLAMO.list && selected.is_none() {
        return Err(anyhow!("IndexError: list index out of range"));
    }
    app.config.set(&selected_name(x), json!(selected))?;
    Ok(())
}

fn key_candidate(app: &App, engine: Engine, base_url: Option<&str>) -> Result<LlmClient> {
    let settings = app.model.translator.read().unwrap().settings_dir().to_path_buf();
    LlmClient::new(engine, app.model.http.clone(), &settings, base_url)
}

fn prepare_key_model(app: &App, client: &mut LlmClient, x: &str, models: &[String]) -> Result<Option<String>> {
    anyhow::ensure!(!models.is_empty(), "No translation models available");
    let selected = model_to_keep(app, x, models);
    if let Some(model) = &selected {
        anyhow::ensure!(client.set_model(model)?, "Unable to select translation model");
    }
    Ok(selected)
}

/// The selected model on the engine's client (setXModel)
fn use_selected_model(app: &App, engine: Engine, x: &str) -> Result<bool> {
    let model = app.config.get_str(&selected_name(x));
    if engine == Engine::Plamo && model.is_empty() {
        return Ok(false);
    }
    app.model.translator.write().unwrap().set_model(engine, &model)
}

/// create_exception_error_response: "Error: {e}", the exception's type
pub fn exception(error: &anyhow::Error, data: Value) -> Reply {
    let kind = if error.downcast_ref::<Rejected>().is_some() { "ConfigValidationError" } else { "Exception" };
    // anyhow's Display uses the outermost error; keep that message in the IPC response.
    let original = error.chain().next().and_then(|cause| cause.downcast_ref::<Rejected>())
        .map(Rejected::response_message);
    let message: &dyn std::fmt::Display = match &original {
        Some(text) => text,
        None => error,
    };
    errors::exception_response(message, kind, data, "GENERAL_EXCEPTION")
}

// ------------------------------------------------------------------------------------- the key + model list engines

fn set_registry_auth_key(app: &App, spec: &KeySpec, data: Data) -> Result<Reply> {
    let service = app.engine_edits.service(spec.engine.key());
    let key = spec.engine.key();
    ipc::log(format!("Set {} Auth Key", display_name(spec.engine)));
    let data = py_str(&data.unwrap_or(Value::Null));
    let attempt = || -> Result<Reply> {
        if !(data.starts_with(spec.prefix) && data.chars().count() >= spec.min_length) {
            return Ok(errors::error(spec.error_auth_invalid, auth_key(app, key)));
        }
        let revision = *super::auth_check::begin_edit(&service);
        let mut client = key_candidate(app, spec.engine, None)?;
        client.load_auth_key(&data)?;
        let models = client.get_model_list()?;
        let selected = prepare_key_model(app, &mut client, spec.selected, &models)?;
        let Some(_edit) = super::auth_check::finish_edit(&service, revision) else {
            return Ok(errors::error(spec.error_auth_failed, auth_key(app, key)));
        };
        let has_selection = selected.is_some();
        set_auth_key(app, key, json!(data));
        store_models(app, spec.list, models, selected)?;
        app.model.translator.write().unwrap().put_client(spec.engine, Some(client));
        status(app, key, spec.engine != Engine::Plamo || has_selection);
        push_selected(app, spec.selected)?;
        refresh_registry_engine(app, spec.engine)?;
        Ok(Reply::ok(auth_key(app, key)))
    };
    Ok(attempt().unwrap_or_else(|_| {
        logs::error(&format!("set {key} auth key"), &"Unable to save translation key");
        errors::error(spec.error_auth_failed, auth_key(app, key))
    }))
}

fn del_registry_auth_key(app: &App, spec: &KeySpec) -> Result<Reply> {
    let service = app.engine_edits.service(spec.engine.key());
    let _edit = super::auth_check::begin_edit(&service);
    let key = spec.engine.key();
    if spec.engine == Engine::Plamo {
        app.model.translator.write().unwrap().put_client(spec.engine, None);
    }
    set_auth_key(app, key, Value::Null);
    app.config.set(&list_name(spec.list), json!([]))?;
    app.config.set(&selected_name(spec.selected), Value::Null)?;
    push_list(app, spec.list)?;
    push_selected(app, spec.selected)?;
    status(app, key, false);
    refresh_registry_engine(app, spec.engine)?;
    Ok(Reply::ok(auth_key(app, key)))
}

/// _setTranslationEngineModel (the registry and the server engines)
fn set_engine_model(app: &App, engine: Engine, x: &str, error_model_invalid: &str, data: Data) -> Result<Reply> {
    let service = app.engine_edits.service(engine.key());
    let _edit = super::auth_check::begin_edit(&service);
    let data = data.unwrap_or(Value::Null);
    ipc::print_log(&format!("Set {} Model", display_name(engine)), &data);
    let data = py_str(&data);
    let attempt = || -> Result<Reply> {
        if !app.model.translator.write().unwrap().set_model(engine, &data)? {
            return Ok(errors::error(error_model_invalid, app.config.get(&selected_name(x))));
        }
        app.config.set(&selected_name(x), json!(data))?;
        use_selected_model(app, engine, x)?;
        if engine == Engine::Plamo {
            status(app, engine.key(), true);
            refresh_registry_engine(app, engine)?;
        }
        current(app, &selected_name(x))
    };
    Ok(attempt().unwrap_or_else(|e| {
        logs::error(&format!("set {} model", engine.key()), &format!("{e:#}"));
        errors::error(error_model_invalid, app.config.get(&selected_name(x)))
    }))
}

macro_rules! registry {
    ($($spec:ident: $set_key:ident, $del_key:ident, $set_model:ident;)*) => {$(
        pub fn $set_key(app: &App, data: Data) -> Result<Reply> {
            set_registry_auth_key(app, &$spec, data)
        }
        pub fn $del_key(app: &App, _: Data) -> Result<Reply> {
            del_registry_auth_key(app, &$spec)
        }
        pub fn $set_model(app: &App, data: Data) -> Result<Reply> {
            set_engine_model(app, $spec.engine, $spec.selected, $spec.error_model_invalid, data)
        }
    )*};
}

registry! {
    PLAMO: set_plamo_auth_key, del_plamo_auth_key, set_plamo_model;
    GEMINI: set_gemini_auth_key, del_gemini_auth_key, set_gemini_model;
    OPENAI: set_open_ai_auth_key, del_open_ai_auth_key, set_open_ai_model;
    GROQ: set_groq_auth_key, del_groq_auth_key, set_groq_model;
    OPENROUTER: set_open_router_auth_key, del_open_router_auth_key, set_open_router_model;
}

// ------------------------------------------------------------------------------------- the server engines

/// The server engine unavailable: no models, told to the UI
fn server_unavailable(app: &App, spec: &ServerSpec) -> Result<()> {
    status(app, spec.engine.key(), false);
    app.config.set(&list_name(spec.list), json!([]))?;
    app.config.set(&selected_name(spec.selected), Value::Null)?;
    push_list(app, spec.list)?;
    push_selected(app, spec.selected)?;
    update_translation_engine_and_engine_list(app)
}

/// The server answered: its models, the selected one on the client, the engines updated
fn server_available(app: &App, spec: &ServerSpec) -> Result<()> {
    status(app, spec.engine.key(), true);
    let models = app.model.translator.write().unwrap().get_model_list(spec.engine)?;
    app.config.set(&list_name(spec.list), json!(models))?;
    push_list(app, spec.list)?;
    if models.is_empty() {
        return Err(anyhow!("No {} models available", spec.engine.key()));
    }
    take_models(app, spec.list, models)?;
    use_selected_model(app, spec.engine, spec.selected)?;
    push_selected(app, spec.selected)?;
    update_translation_engine_and_engine_list(app)
}

/// _checkTranslationEngineConnection: LM Studio at its URL, Ollama on this PC
fn check_server(app: &App, spec: &ServerSpec) -> Result<Reply> {
    ipc::log(format!("Check Translator {} Connection", spec.engine.key()));
    let attempt = || -> Result<bool> {
        let connected = match spec.engine {
            Engine::LmStudio => {
                let url = app.config.get("LMSTUDIO_URL");
                app.model.translator.write().unwrap().set_lmstudio_url(url.as_str())?
            }
            _ => app.model.translator.write().unwrap().check_ollama()?,
        };
        if connected {
            server_available(app, spec)?;
        }
        Ok(connected)
    };
    match attempt() {
        Ok(true) => Ok(Reply::ok(true)),
        Ok(false) => {
            server_unavailable(app, spec)?;
            Ok(errors::error(spec.error_connection_failed, json!(false)))
        }
        Err(e) => {
            logs::error(&format!("check {}", spec.engine.key()), &format!("{e:#}"));
            server_unavailable(app, spec)?;
            Ok(errors::error(spec.error_connection_failed, json!(false)))
        }
    }
}

pub fn check_translator_lm_studio_connection(app: &App, _: Data) -> Result<Reply> {
    check_server(app, &LMSTUDIO)
}

pub fn check_translator_ollama_connection(app: &App, _: Data) -> Result<Reply> {
    check_server(app, &OLLAMA)
}

pub fn get_translator_lm_studio_connection(app: &App, _: Data) -> Result<Reply> {
    Ok(Reply::ok(app.model.translator.write().unwrap().lmstudio_connected))
}

pub fn get_translator_ollama_connection(app: &App, _: Data) -> Result<Reply> {
    Ok(Reply::ok(app.model.translator.write().unwrap().ollama_connected))
}

/// The server's models now (not the saved list: local servers add and remove models)
pub fn get_translator_lm_studio_model_list(app: &App, _: Data) -> Result<Reply> {
    Ok(Reply::ok(json!(app.model.translator.write().unwrap().get_model_list(Engine::LmStudio)?)))
}

pub fn get_translator_ollama_model_list(app: &App, _: Data) -> Result<Reply> {
    Ok(Reply::ok(json!(app.model.translator.write().unwrap().get_model_list(Engine::Ollama)?)))
}

pub fn set_translator_lm_studio_model(app: &App, data: Data) -> Result<Reply> {
    set_engine_model(app, Engine::LmStudio, LMSTUDIO.selected, LMSTUDIO.error_model_invalid, data)
}

pub fn set_translator_ollama_model(app: &App, data: Data) -> Result<Reply> {
    set_engine_model(app, Engine::Ollama, OLLAMA.selected, OLLAMA.error_model_invalid, data)
}

/// setTranslatorLMStudioURL: kept only when the server answers with models
pub fn set_translator_lm_studio_url(app: &App, data: Data) -> Result<Reply> {
    let data = data.unwrap_or(Value::Null);
    ipc::print_log("Set Translator LMStudio URL", &data);
    let data = py_str(&data);
    let attempt = || -> Result<bool> {
        if !app.model.translator.write().unwrap().set_lmstudio_url(Some(&data))? {
            return Ok(false);
        }
        app.config.set("LMSTUDIO_URL", json!(data))?;
        server_available(app, &LMSTUDIO)?;
        Ok(true)
    };
    let ok = attempt().unwrap_or_else(|e| {
        logs::error("set LMStudio URL", &format!("{e:#}"));
        false
    });
    if ok {
        return current(app, "LMSTUDIO_URL");
    }
    server_unavailable(app, &LMSTUDIO)?;
    Ok(errors::error("CONNECTION_LMSTUDIO_URL_INVALID", app.config.get("LMSTUDIO_URL")))
}

// ------------------------------------------------------------------------------------- DeepL

pub fn set_deepl_auth_key(app: &App, data: Data) -> Result<Reply> {
    let service = app.engine_edits.service("DeepL_API");
    ipc::log("Set DeepL Auth Key");
    let key = "DeepL_API";
    let data = py_str(&data.unwrap_or(Value::Null));
    let attempt = || -> Result<Reply> {
        // the free (":fx", 39) and pro (36) keys
        if ![36, 39].contains(&data.chars().count()) {
            return Ok(errors::error("AUTH_DEEPL_LENGTH", auth_key(app, key)));
        }
        let revision = *super::auth_check::begin_edit(&service);
        let Ok(candidate) = DeepL::check_key(app.model.http.clone(), &data) else {
            return Ok(errors::error("AUTH_DEEPL_FAILED", auth_key(app, key)));
        };
        let Some(_edit) = super::auth_check::finish_edit(&service, revision) else {
            return Ok(errors::error("AUTH_DEEPL_FAILED", auth_key(app, key)));
        };
        set_auth_key(app, key, json!(data));
        app.model.translator.write().unwrap().put_deepl(Some(candidate));
        status(app, key, true);
        update_translation_engine_and_engine_list(app)?;
        Ok(Reply::ok(auth_key(app, key)))
    };
    Ok(attempt().unwrap_or_else(|_| {
        logs::error("set DeepL auth key", &"Unable to save translation key");
        errors::error("AUTH_DEEPL_FAILED", auth_key(app, key))
    }))
}

pub fn del_deepl_auth_key(app: &App, _: Data) -> Result<Reply> {
    let service = app.engine_edits.service("DeepL_API");
    let _edit = super::auth_check::begin_edit(&service);
    let key = "DeepL_API";
    set_auth_key(app, key, Value::Null);
    status(app, key, false);
    update_translation_engine_and_engine_list(app)?;
    Ok(Reply::ok(auth_key(app, key)))
}

// ------------------------------------------------------------------------------------- OpenAI-compatible

const COMPATIBLE: &str = "OpenAI_Compatible";
const COMPATIBLE_X: &str = "OPENAI_COMPATIBLE";

pub fn set_open_ai_compatible_auth_key(app: &App, data: Data) -> Result<Reply> {
    let service = app.engine_edits.service(COMPATIBLE);
    ipc::log("Set OpenAI Compatible Auth Key");
    let data = crate::pyfmt::strip(&py_str(&data.unwrap_or(Value::Null))).to_string();
    let attempt = || -> Result<Reply> {
        if data.is_empty() {
            return Ok(errors::error("AUTH_OPENAI_COMPATIBLE_INVALID", auth_key(app, COMPATIBLE)));
        }
        let (revision, url) = {
            let edit = super::auth_check::begin_edit(&service);
            (*edit, app.config.get("OPENAI_COMPATIBLE_URL"))
        };
        let mut client = key_candidate(app, Engine::OpenAiCompatible, url.as_str())?;
        if client.load_auth_key(&data).is_err() {
            return Ok(errors::error("AUTH_OPENAI_COMPATIBLE_FAILED", auth_key(app, COMPATIBLE)));
        }
        let models = client.get_model_list()?;
        if models.is_empty() {
            return Ok(errors::error("REMOTE_MODELS_MISSING", auth_key(app, COMPATIBLE)));
        }
        let selected = prepare_key_model(app, &mut client, COMPATIBLE_X, &models)?;
        let Some(_edit) = super::auth_check::finish_edit(&service, revision) else {
            return Ok(errors::error("AUTH_OPENAI_COMPATIBLE_FAILED", auth_key(app, COMPATIBLE)));
        };
        set_auth_key(app, COMPATIBLE, json!(data));
        store_models(app, COMPATIBLE_X, models, selected)?;
        app.model.translator.write().unwrap().put_client(Engine::OpenAiCompatible, Some(client));
        status(app, COMPATIBLE, true);
        push_selected(app, COMPATIBLE_X)?;
        update_translation_engine_and_engine_list(app)?;
        Ok(Reply::ok(auth_key(app, COMPATIBLE)))
    };
    Ok(attempt().unwrap_or_else(|_| {
        logs::error("set OpenAI compatible auth key", &"Unable to save translation key");
        errors::error("AUTH_OPENAI_COMPATIBLE_FAILED", auth_key(app, COMPATIBLE))
    }))
}

pub fn del_open_ai_compatible_auth_key(app: &App, _: Data) -> Result<Reply> {
    let service = app.engine_edits.service(COMPATIBLE);
    let _edit = super::auth_check::begin_edit(&service);
    set_auth_key(app, COMPATIBLE, Value::Null);
    app.config.set(&list_name(COMPATIBLE_X), json!([]))?;
    app.config.set(&selected_name(COMPATIBLE_X), Value::Null)?;
    push_list(app, COMPATIBLE_X)?;
    push_selected(app, COMPATIBLE_X)?;
    status(app, COMPATIBLE, false);
    update_translation_engine_and_engine_list(app)?;
    Ok(Reply::ok(auth_key(app, COMPATIBLE)))
}

/// setOpenAICompatibleURL: without a key only kept; with one, kept once it answers with models
pub fn set_open_ai_compatible_url(app: &App, data: Data) -> Result<Reply> {
    let service = app.engine_edits.service(COMPATIBLE);
    let _edit = super::auth_check::begin_edit(&service);
    let data = data.unwrap_or(Value::Null);
    ipc::print_log("Set OpenAI Compatible URL", &data);
    let data = crate::pyfmt::strip(&py_str(&data)).to_string();
    let unavailable = || -> Result<()> {
        status(app, COMPATIBLE, false);
        app.config.set(&list_name(COMPATIBLE_X), json!([]))?;
        app.config.set(&selected_name(COMPATIBLE_X), Value::Null)?;
        push_list(app, COMPATIBLE_X)?;
        push_selected(app, COMPATIBLE_X)?;
        update_translation_engine_and_engine_list(app)
    };
    let attempt = || -> Result<Reply> {
        if data.is_empty() {
            return Ok(errors::error("CONNECTION_OPENAI_COMPATIBLE_URL_INVALID", app.config.get("OPENAI_COMPATIBLE_URL")));
        }
        let key = auth_key(app, COMPATIBLE);
        let key = key.as_str().filter(|k| !k.is_empty());
        let Some(key) = key else {
            app.config.set("OPENAI_COMPATIBLE_URL", json!(data))?;
            return current(app, "OPENAI_COMPATIBLE_URL");
        };
        let models = {
            let mut translator = app.model.translator.write().unwrap();
            if translator.authenticate_llm(Engine::OpenAiCompatible, key, Some(&data))? {
                Some(translator.get_model_list(Engine::OpenAiCompatible)?)
            } else {
                None
            }
        };
        let Some(models) = models else {
            unavailable()?;
            return Ok(errors::error("CONNECTION_OPENAI_COMPATIBLE_URL_INVALID", app.config.get("OPENAI_COMPATIBLE_URL")));
        };
        if models.is_empty() {
            unavailable()?;
            return Ok(errors::error("REMOTE_MODELS_MISSING", app.config.get("OPENAI_COMPATIBLE_URL")));
        }
        app.config.set("OPENAI_COMPATIBLE_URL", json!(data))?;
        status(app, COMPATIBLE, true);
        take_models(app, COMPATIBLE_X, models)?;
        use_selected_model(app, Engine::OpenAiCompatible, COMPATIBLE_X)?;
        push_selected(app, COMPATIBLE_X)?;
        update_translation_engine_and_engine_list(app)?;
        current(app, "OPENAI_COMPATIBLE_URL")
    };
    Ok(attempt().unwrap_or_else(|e| {
        logs::error("set OpenAI compatible URL", &format!("{e:#}"));
        exception(&e, app.config.get("OPENAI_COMPATIBLE_URL"))
    }))
}

pub fn set_open_ai_compatible_model(app: &App, data: Data) -> Result<Reply> {
    let service = app.engine_edits.service(COMPATIBLE);
    let _edit = super::auth_check::begin_edit(&service);
    let data = data.unwrap_or(Value::Null);
    ipc::print_log("Set OpenAI Compatible Model", &data);
    let data = py_str(&data);
    let selected = selected_name(COMPATIBLE_X);
    let attempt = || -> Result<Reply> {
        if !app.model.translator.write().unwrap().set_model(Engine::OpenAiCompatible, &data)? {
            return Ok(errors::error("MODEL_OPENAI_COMPATIBLE_INVALID", app.config.get(&selected)));
        }
        app.config.set(&selected, json!(data))?;
        use_selected_model(app, Engine::OpenAiCompatible, COMPATIBLE_X)?;
        current(app, &selected)
    };
    Ok(attempt().unwrap_or_else(|e| {
        logs::error("set OpenAI compatible model", &format!("{e:#}"));
        exception(&e, app.config.get(&selected))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_config_validation_reply_keeps_its_existing_message() {
        let error = anyhow::Error::from(Rejected { name: "AUTH_KEYS".into(), value: json!("dummy-rejected-key") });
        let reply = exception(&error, Value::Null);
        assert_eq!(reply.status, 400);
        assert_eq!(reply.result["message"], "Error: Invalid value for AUTH_KEYS: 'dummy-rejected-key'");
        assert_eq!(reply.result["details"]["exception_type"], "ConfigValidationError");

        let reply = exception(&error.context("could not set the key"), Value::Null);
        assert_eq!(reply.result["message"], "Error: could not set the key");
        assert_eq!(reply.result["details"]["exception_type"], "ConfigValidationError");
    }

    #[test]
    fn remote_model_settings_distinguish_empty_lists_from_invalid_responses() {
        use super::super::transcription_api::{set_custom_whisper_auth_key, set_custom_whisper_url};

        let base = super::super::test_server(|path| match path {
            "/empty/models" => (200, br#"{"object":"list","data":[]}"#.to_vec()),
            "/ready/models" => (200, br#"{"object":"list","data":[{"id":"example-model"}]}"#.to_vec()),
            "/filtered/models" => (200, br#"{"object":"list","data":[{"id":"text-embedding-3-small"}]}"#.to_vec()),
            "/missing-data/models" => (200, br#"{"object":"list"}"#.to_vec()),
            "/non-array/models" => (202, br#"{"data":{}}"#.to_vec()),
            "/invalid/models" => (401, br#"{"error":{"code":"invalid_api_key"}}"#.to_vec()),
            _ => (404, vec![]),
        });
        let app = super::super::test_app_with(9, crate::net::Http::local().unwrap());
        for (set_url, set_key, auth_failed, connection_failed) in [
            (set_custom_whisper_url as fn(&App, Data) -> Result<Reply>,
             set_custom_whisper_auth_key as fn(&App, Data) -> Result<Reply>,
             "TRANSCRIPTION_API_AUTH_FAILED", "CONNECTION_TRANSCRIPTION_CUSTOM_URL_INVALID"),
            (set_open_ai_compatible_url, set_open_ai_compatible_auth_key,
             "AUTH_OPENAI_COMPATIBLE_FAILED", "CONNECTION_OPENAI_COMPATIBLE_URL_INVALID"),
        ] {
            let set_url = |path: &str| set_url(&app, Some(json!(format!("{base}/{path}")))).unwrap();
            let set_key = || set_key(&app, Some(json!("test-key"))).unwrap();
            assert_eq!(set_url("empty").status, 200);
            assert_eq!(set_key().result["error_code"], "REMOTE_MODELS_MISSING");
            for path in ["missing-data", "non-array", "invalid"] {
                assert_eq!(set_url(path).status, 200);
                assert_eq!(set_key().result["error_code"], auth_failed);
            }
            assert_eq!(set_url("ready").status, 200);
            assert_eq!(set_key().status, 200);
            assert_eq!(set_url("empty").result["error_code"], "REMOTE_MODELS_MISSING");
            for path in ["missing-data", "non-array", "invalid"] {
                assert_eq!(set_url(path).result["error_code"], connection_failed);
            }
        }
        let filtered = Some(json!(format!("{base}/filtered")));
        assert_eq!(set_open_ai_compatible_url(&app, filtered).unwrap().result["error_code"], "REMOTE_MODELS_MISSING");
    }

    #[test]
    fn prompt_instructions_are_saved_per_service_and_can_be_cleared() {
        let app = super::super::test_app(9);
        let property = "TRANSLATION_PROMPT_INSTRUCTIONS";
        let defaults = get_translation_prompt_settings(&app, None).unwrap().result;
        assert_eq!(defaults.as_object().unwrap().len(), Engine::ALL.len());
        let default_prompt = defaults["OpenAI_API"]["prompt"].as_str().unwrap();
        assert!(default_prompt.contains("{output_lang}"));

        let instructions = "Preserve {VRChat} world names.";
        let saved = set_translation_prompt_settings(&app, Some(json!({
            "engine": "OpenAI_API", "instructions": format!("  {instructions}\n"),
        }))).unwrap();
        assert_eq!(saved.status, 200);
        assert_eq!(saved.result["OpenAI_API"]["instructions"], instructions);
        assert_eq!(saved.result["OpenAI_API"]["prompt"], format!("{}\n\n{instructions}", default_prompt.trim_end()));
        assert_eq!(saved.result["Plamo_API"], defaults["Plamo_API"]);
        assert_eq!(set_translation_prompt_settings(&app, Some(json!({
            "engine": "DeepL_API", "instructions": instructions,
        }))).unwrap().status, 400);

        app.config.save_to_file().unwrap();
        app.config.put(property, json!({}));
        app.config.load();
        assert_eq!(get_translation_prompt_settings(&app, None).unwrap().result, saved.result);
        let cleared = set_translation_prompt_settings(&app, Some(json!({
            "engine": "OpenAI_API", "instructions": " \n",
        }))).unwrap();
        assert_eq!(cleared.result, defaults);
    }
}
