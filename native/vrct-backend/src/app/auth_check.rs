//! Startup key checks. A definitive rejection is the only failure that may clear a saved key.
use crate::openai;
use crate::net::HttpError;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

/// A startup result can be applied only if the service was untouched during the check.
#[derive(Default)]
pub(super) struct EngineEdits(Mutex<HashMap<String, Arc<Mutex<u64>>>>);

impl EngineEdits {
    pub(super) fn service(&self, engine: &str) -> Arc<Mutex<u64>> {
        Arc::clone(self.0.lock().unwrap().entry(engine.to_owned()).or_default())
    }
}

pub(super) fn begin_edit(service: &Mutex<u64>) -> MutexGuard<'_, u64> {
    let mut revision = service.lock().unwrap();
    *revision += 1;
    revision
}

/// Serialize the commit with startup and other settings operations, advancing the revision so
/// startup checks begun during the HTTP request cannot later overwrite the committed changes.
pub(super) fn finish_edit(service: &Mutex<u64>, pending: u64) -> Option<MutexGuard<'_, u64>> {
    let mut revision = service.lock().unwrap();
    if *revision != pending {
        return None;
    }
    *revision += 1;
    Some(revision)
}


#[derive(Default, PartialEq, Eq)]
pub(super) enum KeyCheck {
    Usable,
    Invalid,
    #[default]
    Unknown,
}

impl KeyCheck {
    pub(super) fn from_error(service: &str, error: &anyhow::Error) -> Self {
        let (status, body) = if let Some(HttpError { status, body }) = error.downcast_ref::<HttpError>() {
            (*status, body)
        } else if let Some(openai::Error::Status(status, body)) = error.downcast_ref::<openai::Error>() {
            (*status, body)
        } else {
            return Self::Unknown;
        };
        let json = || serde_json::from_str::<Value>(body).unwrap_or_default();
        let invalid = match service {
            // DeepL's documented 403 also means a missing scope.
            "DeepL_API" => status == 401,
            "Plamo_API" => status == 401,
            "Gemini_API" => status == 400 && json().pointer("/error/details")
                .and_then(Value::as_array).is_some_and(|details| details.iter().any(|detail|
                    detail["reason"] == "API_KEY_INVALID" && detail["domain"] == "googleapis.com")),
            "OpenAI_API" | "OpenAI_Whisper" => status == 401 && {
                let response = json();
                response["error"]["code"] == "invalid_api_key"
                    || response["error"]["message"].as_str()
                        .is_some_and(|message| message.starts_with("Incorrect API key provided"))
            },
            "Groq_API" | "Groq_Whisper" => status == 401,
            "OpenRouter_API" => status == 401,
            "OpenAI_Compatible" => status == 401,
            "Custom_Whisper" => status == 401,
            "Deepgram" => status == 401 && json()["err_code"] == "INVALID_AUTH",
            _ => false,
        };
        if invalid { Self::Invalid } else { Self::Unknown }
    }
}
