//! Speech recognition over the network (models/transcription): the legacy Google web recognizer
//! (google_speech.py), OpenAI-compatible transcription APIs (Groq / OpenAI / custom) and Deepgram
//! (transcription_providers.py, transcription_openai_compatible.py, transcription_deepgram.py).
//! They take the audio already encoded (FLAC / 16 kHz WAV, made by vrct-audio as PcmAudio does).
use crate::net::{Body, Http};
use crate::openai;
use anyhow::{Context, Result};
use reqwest::blocking::multipart::{Form, Part};
use reqwest::Method;
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

/// transcription_lang (native/data/transcription_languages.json): language -> country -> engine -> code
pub struct Languages(Value);

impl Languages {
    pub fn load(path: &Path) -> Result<Self> {
        Ok(Self(serde_json::from_slice(&std::fs::read(path)?)?))
    }

    pub fn new(table: Value) -> Self {
        Self(table)
    }

    /// The whole table (language -> country -> engine -> code), in its order
    pub fn table(&self) -> &Value {
        &self.0
    }

    pub fn code(&self, language: &str, country: &str, engine: &str) -> Option<&str> {
        self.0.get(language)?.get(country)?.get(engine)?.as_str()
    }

    fn entry(&self, language: &str, country: &str) -> Option<&Value> {
        self.0.get(language)?.get(country)
    }
}

/// A failed recognition: Transient may pass by itself (a timeout, a connection failure, a 5xx),
/// so the phrase is skipped; Fatal does not (a wrong key, a rate limit, a failure on this PC)
#[derive(Debug, PartialEq, Eq)]
pub enum AsrError {
    Transient(String),
    Fatal(String),
    Google(GoogleFailure),
}

impl AsrError {
    pub(crate) fn is_transient(&self) -> bool {
        match self {
            Self::Transient(_) => true,
            Self::Fatal(_) => false,
            Self::Google(failure) => failure.is_transient(),
        }
    }
}

impl std::fmt::Display for AsrError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Transient(message) | Self::Fatal(message) => f.write_str(message),
            Self::Google(failure) => write!(f, "{failure}"),
        }
    }
}

impl From<String> for AsrError {
    fn from(e: String) -> Self {
        AsrError::Fatal(e)
    }
}

/// What `Http::send` gives for a request that did not get its response: timed out, not connected,
/// or cut while it was sent (not one that could not be made: a bad URL or header)
pub fn transient_send(e: &anyhow::Error) -> bool {
    e.downcast_ref::<reqwest::Error>().is_some_and(|e| e.is_timeout() || e.is_connect() || e.is_request())
}

/// A response that may be different next time: the server's own failure (5xx)
pub fn transient_status(status: u16) -> bool {
    status >= 500
}

/// A failed API transcription with the ErrorCode the Python provider raises, and whether it is
/// transient (`AsrError`)
#[derive(Debug, PartialEq, Eq)]
pub struct ApiError(pub &'static str, pub bool);

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for ApiError {}

pub const AUTH_FAILED: ApiError = ApiError("TRANSCRIPTION_API_AUTH_FAILED", false);
pub const RATE_LIMITED: ApiError = ApiError("TRANSCRIPTION_API_RATE_LIMITED", false);
pub const TIMEOUT: ApiError = ApiError("TRANSCRIPTION_API_TIMEOUT", true);
pub const SERVER_ERROR: ApiError = ApiError("TRANSCRIPTION_API_SERVER_ERROR", false);
/// SERVER_ERROR from a connection failure or a 5xx
pub const SERVER_UNAVAILABLE: ApiError = ApiError("TRANSCRIPTION_API_SERVER_ERROR", true);

/// transcription_providers._HTTP_TIMEOUT (connect 10 s, read 60 s)
const HTTP_TIMEOUT: Duration = Duration::from_secs(60);

// ---- Google (legacy web recognizer) ----------------------------------------------------------

/// The key every SpeechRecognition-derived client uses
const GOOGLE_LEGACY_KEY: &str = "AIzaSyBOti4mM-6x9WDnZIjIeyEU21OpBXqWBgw";

/// GoogleSpeechClient.recognize after the FLAC encoding: (joined transcripts, mean confidence).
/// Any transport, HTTP or format failure is an error (GoogleRequestError).
pub fn google_recognize(http: &Http, flac: &[u8], rate: u32, language: &str) -> Result<(String, f64), AsrError> {
    google_request(http, flac, rate, language, Duration::from_secs(10)).map_err(AsrError::Google)
}

/// Safe to include in logs and notices. The HTTP error, URL and response body can contain secrets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "reason", content = "status", rename_all = "snake_case")]
pub enum GoogleFailure {
    Http(u16),
    Timeout,
    Connection,
    Redirect,
    Response,
    Request,
}

impl GoogleFailure {
    fn is_transient(self) -> bool {
        match self {
            Self::Http(status) => transient_status(status),
            Self::Timeout | Self::Connection => true,
            Self::Redirect | Self::Response | Self::Request => false,
        }
    }
}

impl std::fmt::Display for GoogleFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Http(status) => write!(f, "Google returned HTTP {status}."),
            Self::Timeout => f.write_str("The request to Google timed out."),
            Self::Connection => f.write_str("Communication with Google failed."),
            Self::Redirect => f.write_str("Could not follow a redirect while contacting Google."),
            Self::Response => f.write_str("Google returned an unexpected response."),
            Self::Request => f.write_str("Could not send the speech recognition request to Google."),
        }
    }
}

fn google_request(http: &Http, flac: &[u8], rate: u32, language: &str, timeout: Duration) -> Result<(String, f64), GoogleFailure> {
    let query = form_urlencode(&[("client", "chromium"), ("lang", language), ("key", GOOGLE_LEGACY_KEY), ("pFilter", "0")]);
    let url = format!("https://www.google.com/speech-api/v2/recognize?{query}");
    let headers = [("content-type", format!("audio/x-flac; rate={rate}"))];
    let response = http
        .send(Method::POST, &url, &headers, Some(Body::Bytes(flac.to_vec())), Some(timeout))
        .map_err(|e| {
            let request_error = e.downcast_ref::<reqwest::Error>();
            if request_error.is_some_and(|e| e.is_timeout()) {
                GoogleFailure::Timeout
            } else if request_error.is_some_and(|e| e.is_redirect()) {
                GoogleFailure::Redirect
            } else if transient_send(&e) {
                GoogleFailure::Connection
            } else {
                GoogleFailure::Request
            }
        })?;
    if !response.status().is_success() {
        return Err(GoogleFailure::Http(response.status().as_u16()));
    }
    let text = response.text().map_err(|e| {
        if e.is_timeout() { GoogleFailure::Timeout } else { GoogleFailure::Connection }
    })?;
    parse_google_response(&text).map_err(|_| GoogleFailure::Response)
}

/// urllib.parse.urlencode (quote_plus)
fn form_urlencode(pairs: &[(&str, &str)]) -> String {
    let enc = |s: &str| -> String {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => (b as char).to_string(),
                b' ' => "+".to_string(),
                b => format!("%{b:02X}"),
            })
            .collect()
    };
    pairs.iter().map(|(k, v)| format!("{}={}", enc(k), enc(v))).collect::<Vec<_>>().join("&")
}

/// google_speech.parse_google_response
pub fn parse_google_response(text: &str) -> Result<(String, f64)> {
    let malformed = || anyhow::anyhow!("Malformed Google recognition response");
    let (mut transcripts, mut confidences) = (vec![], vec![]);
    for line in text.lines().filter(|l| !crate::pyfmt::strip(l).is_empty()) {
        let v: Value = serde_json::from_str(line).map_err(|_| malformed())?;
        let results = v.get("result").ok_or_else(malformed)?.as_array().ok_or_else(malformed)?;
        let Some(candidate) = results.first() else { continue };
        let candidate = candidate.as_object().ok_or_else(malformed)?;
        let alternatives = match candidate.get("alternative") {
            None => continue,
            Some(a) => a.as_array().ok_or_else(malformed)?,
        };
        let Some(best) = alternatives.first() else { continue };
        let best = best.as_object().ok_or_else(malformed)?;
        let Some(transcript) = best.get("transcript") else { continue };
        let transcript = transcript.as_str().ok_or_else(malformed)?;
        // type(confidence) in (int, float): JSON booleans are not numbers here
        let confidence = match best.get("confidence") {
            None => 0.5,
            Some(c) => c.as_f64().filter(|_| c.is_number()).ok_or_else(malformed)?,
        };
        if !confidence.is_finite() || !(0.0..=1.0).contains(&confidence) {
            return Err(malformed());
        }
        transcripts.push(transcript.to_string());
        confidences.push(confidence);
    }
    if transcripts.is_empty() {
        return Ok((String::new(), 0.0));
    }
    let sum: f64 = confidences.iter().sum();
    Ok((transcripts.join(" "), sum / confidences.len() as f64))
}

// ---- OpenAI-compatible transcription (Groq / OpenAI / custom) ------------------------------

fn map_openai(e: openai::Error) -> ApiError {
    match e {
        openai::Error::Status(401, _) => AUTH_FAILED,
        openai::Error::Status(429, _) => RATE_LIMITED,
        openai::Error::Timeout => TIMEOUT,
        openai::Error::Connection(_) => SERVER_UNAVAILABLE,
        openai::Error::Status(status, _) if transient_status(status) => SERVER_UNAVAILABLE,
        _ => SERVER_ERROR,
    }
}

/// OpenAICompatibleTranscriptionProvider
pub struct WhisperApi {
    pub http: Http,
    pub api_key: String,
    pub base_url: String,
    pub model: String,
    /// "Groq_Whisper" / "OpenAI_Whisper" / "Custom_Whisper": the column of transcription_lang
    pub engine_name: String,
    /// speech.cpp's server: it refuses `temperature` and any model name but its own, so that is
    /// not sent, nor an empty `model` (it answers {"text", "segments"} as verbose_json)
    pub minimal_request: bool,
    /// speech.cpp model that takes a `language` (catalog's takes_language): always sent, as the Whisper column's code
    pub takes_language: bool,
}

impl WhisperApi {
    /// transcribe(audio, language, country, avg_logprob, no_speech_prob, force_language):
    /// (text, confidence, is_definitive). `wav` is the 16 kHz / 16 bit WAV.
    // the parameters of the Python method
    #[allow(clippy::too_many_arguments)]
    pub fn transcribe(&self, languages: &Languages, wav: &[u8], language: &str, country: &str, avg_logprob: f64,
                      no_speech_prob: f64, force_language: bool) -> Result<(String, f64, bool), ApiError> {
        // ponytail: Python raises KeyError here (outside its try) for a language missing from the
        // table; VRCT only offers languages that are in it
        let force_language = force_language || self.takes_language;
        let column = if self.takes_language { "Whisper" } else { &self.engine_name };
        let source_language = if force_language {
            Some(languages.code(language, country, column).ok_or(SERVER_ERROR)?.to_string())
        } else {
            None
        };
        let base = if self.base_url.is_empty() { openai::DEFAULT_BASE_URL } else { &self.base_url };
        let headers = [("accept", "application/json".to_string()), ("authorization", format!("Bearer {}", self.api_key))];
        let form = || {
            let mut form = Form::new();
            if !(self.minimal_request && self.model.is_empty()) {
                form = form.text("model", self.model.clone());
            }
            if let Some(l) = &source_language {
                form = form.text("language", l.clone());
            }
            let file = Part::bytes(wav.to_vec()).file_name("audio.wav").mime_str("audio/wav").unwrap();
            form = form.text("response_format", "verbose_json");
            if !self.minimal_request {
                form = form.text("temperature", "0.0");
            }
            Some(Body::Multipart(form.part("file", file)))
        };
        let response = openai::send(&self.http, Method::POST, &openai::url(base, "audio/transcriptions"), &headers, &form,
                                    HTTP_TIMEOUT)
            .map_err(map_openai)?;
        let segments = response.get("segments").and_then(Value::as_array).cloned().unwrap_or_default();
        let mut accepted: Vec<f64> = vec![];
        let mut text = String::new();
        if !segments.is_empty() {
            for s in &segments {
                let avg = s.get("avg_logprob").and_then(Value::as_f64).unwrap_or(0.0);
                let nsp = s.get("no_speech_prob").and_then(Value::as_f64).unwrap_or(0.0);
                if avg < avg_logprob || nsp > no_speech_prob {
                    continue;
                }
                text += s.get("text").and_then(Value::as_str).unwrap_or("");
                accepted.push(avg);
            }
        } else {
            text = response.get("text").and_then(Value::as_str).unwrap_or("").to_string();
        }
        if text.is_empty() {
            return Ok((String::new(), 0.0, false));
        }
        let confidence = if accepted.is_empty() {
            0.5
        } else {
            (accepted.iter().sum::<f64>() / accepted.len() as f64).exp()
        };
        let detected = response.get("language").and_then(Value::as_str);
        let is_definitive = force_language
            || detected.is_some_and(|d| languages.code(language, country, column) == Some(d));
        Ok((text, confidence, is_definitive))
    }
}

/// checkTranscriptionApiKey: the model list can be fetched
pub fn check_whisper_api_key(http: &Http, api_key: &str, base_url: &str) -> bool {
    let base = if base_url.is_empty() { openai::DEFAULT_BASE_URL } else { base_url };
    openai::list_models(http, base, api_key, openai::DEFAULT_TIMEOUT).is_ok()
}

/// getAvailableTranscriptionModels(api_key, base_url, keyword_filter)
pub fn whisper_api_models(http: &Http, api_key: &str, base_url: &str, keywords: Option<&[&str]>) -> Result<Vec<String>> {
    let base = if base_url.is_empty() { openai::DEFAULT_BASE_URL } else { base_url };
    let models = openai::list_models(http, base, api_key, openai::DEFAULT_TIMEOUT)?;
    let mut ids: Vec<String> = models.iter().filter_map(|m| m.get("id").and_then(Value::as_str))
        .filter(|id| !id.is_empty()).map(str::to_owned).collect();
    if let Some(keywords) = keywords.filter(|k| !k.is_empty()) {
        ids.retain(|m| keywords.iter().any(|kw| m.to_lowercase().contains(kw)));
    }
    ids.sort();
    Ok(ids)
}

/// transcription_openai_compatible.TRANSCRIPTION_MODEL_KEYWORDS
pub const TRANSCRIPTION_MODEL_KEYWORDS: [&str; 2] = ["whisper", "transcribe"];

// ---- Deepgram -----------------------------------------------------------------------------

const DEEPGRAM_BASE_URL: &str = "https://api.deepgram.com/v1";

/// DeepgramProvider
pub struct Deepgram {
    pub http: Http,
    pub api_key: String,
    pub model: String,
    pub model_languages: Vec<String>,
}

impl Deepgram {
    /// transcribe(...): (text, confidence, True); the language is given when it resolves for the
    /// model (force_language), otherwise detected.
    pub fn transcribe(&self, languages: &Languages, wav: &[u8], language: &str, country: &str,
                      force_language: bool) -> Result<(String, f64, bool), ApiError> {
        let resolved = if force_language { resolve_deepgram_language(languages, language, country, &self.model_languages) } else { None };
        let mut params = vec![("model", self.model.as_str())];
        match &resolved {
            Some(code) => params.push(("language", code)),
            None => params.push(("detect_language", "true")),
        }
        let url = format!("{DEEPGRAM_BASE_URL}/listen?{}", form_urlencode(&params));
        let headers = [("authorization", format!("Token {}", self.api_key)), ("content-type", "audio/wav".to_string())];
        let response = match self.http.send(Method::POST, &url, &headers, Some(Body::Bytes(wav.to_vec())), Some(HTTP_TIMEOUT)) {
            Ok(r) => r,
            Err(e) if e.downcast_ref::<reqwest::Error>().is_some_and(|e| e.is_timeout()) => return Err(TIMEOUT),
            Err(e) if transient_send(&e) => return Err(SERVER_UNAVAILABLE),
            Err(_) => return Err(SERVER_ERROR),
        };
        match response.status().as_u16() {
            200 => {}
            401 | 403 => return Err(AUTH_FAILED),
            429 => return Err(RATE_LIMITED),
            status if transient_status(status) => return Err(SERVER_UNAVAILABLE),
            _ => return Err(SERVER_ERROR),
        }
        // response.json() in two steps: a body that could not be read is the connection's failure
        let body = response.bytes().map_err(|_| SERVER_UNAVAILABLE)?;
        let payload: Value = serde_json::from_slice(&body).map_err(|_| SERVER_ERROR)?;
        let Some(alternative) = payload.pointer("/results/channels/0/alternatives/0") else {
            return Ok((String::new(), 0.0, false));
        };
        let text = alternative.get("transcript").and_then(Value::as_str).unwrap_or("").to_string();
        if text.is_empty() {
            return Ok((String::new(), 0.0, false));
        }
        let confidence = alternative.get("confidence").and_then(Value::as_f64).unwrap_or(0.0);
        Ok((text, confidence, true))
    }
}

/// checkDeepgramApiKey
pub fn check_deepgram_key(http: &Http, api_key: &str) -> bool {
    let headers = [("authorization", format!("Token {api_key}"))];
    http.get(&format!("{DEEPGRAM_BASE_URL}/models"), &headers, Some(HTTP_TIMEOUT)).is_ok_and(|r| r.status().as_u16() == 200)
}

pub fn deepgram_models(http: &Http, api_key: &str) -> Vec<(String, Vec<String>)> {
    fetch_deepgram_models(http, api_key).unwrap_or_default()
}

/// getAvailableDeepgramModelsDetailed: the batch-capable STT models (name, languages), by name
pub(crate) fn fetch_deepgram_models(http: &Http, api_key: &str) -> Result<Vec<(String, Vec<String>)>> {
    let headers = [("authorization", format!("Token {api_key}"))];
    let response = http.get(&format!("{DEEPGRAM_BASE_URL}/models"), &headers, Some(HTTP_TIMEOUT))?;
    if !response.status().is_success() {
        return Err(crate::net::http_error(response)?.into());
    }
    let body: Value = response.json()?;
    let models = body.get("stt").and_then(Value::as_array).context("missing Deepgram model list")?;
    let mut seen = std::collections::HashSet::new();
    let mut result = vec![];
    for m in models {
        let name = m.get("name").and_then(Value::as_str).unwrap_or("");
        if name.is_empty() || m.get("batch") != Some(&json!(true)) || !seen.insert(name.to_string()) {
            continue;
        }
        let langs = m.get("languages").and_then(Value::as_array).map(|l| {
            l.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect()
        }).unwrap_or_default();
        result.push((name.to_string(), langs));
    }
    result.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(result)
}

/// resolveDeepgramLanguageCode: the model's own code for the language (Google's regional code
/// exactly, else Whisper's base code), None when nothing matches or the model is "multi".
pub fn resolve_deepgram_language(languages: &Languages, language: &str, country: &str, model_languages: &[String]) -> Option<String> {
    let entry = languages.entry(language, country)?;
    // {lowercase: first original}, in order
    let mut normalized: Vec<(String, String)> = vec![];
    for code in model_languages.iter().filter(|c| !c.is_empty()) {
        if !normalized.iter().any(|(n, _)| *n == code.to_lowercase()) {
            normalized.push((code.to_lowercase(), code.clone()));
        }
    }
    if normalized.is_empty() || normalized.iter().any(|(n, _)| n == "multi") {
        return None;
    }
    if let Some(google) = entry.get("Google").and_then(Value::as_str).filter(|g| !g.is_empty()) {
        if let Some((_, original)) = normalized.iter().find(|(n, _)| *n == google.to_lowercase()) {
            return Some(original.clone());
        }
    }
    let whisper = entry.get("Whisper").and_then(Value::as_str).filter(|w| !w.is_empty())?;
    let base = |c: &str| c.split('-').next().unwrap_or("").to_lowercase();
    let wanted = base(whisper);
    normalized.iter().find(|(n, _)| base(n) == wanted).map(|(_, original)| original.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn google_response_failures_expose_only_the_status_or_a_fixed_reason() {
        let body = format!(
            "{{\"result\":[{{\"alternative\":[{{\"transcript\":\"mock-transcript\"}}]}}]}}\n?key={GOOGLE_LEGACY_KEY}&lang=mock-query"
        );
        for (status, reason, expected_log) in [
            (400, GoogleFailure::Http(400), "Google returned HTTP 400."),
            (429, GoogleFailure::Http(429), "Google returned HTTP 429."),
            (503, GoogleFailure::Http(503), "Google returned HTTP 503."),
            (200, GoogleFailure::Response, "Google returned an unexpected response."),
        ] {
            let body = body.clone().into_bytes();
            let root = crate::app::test_server(move |_| (status, body.clone()));
            let http = Http::redirected(&root).unwrap();
            let error = google_recognize(&http, &[], 16000, "mock-query").unwrap_err();
            let diagnostic = format!("{error:?} {error} {}", json!(reason));
            for sensitive in [GOOGLE_LEGACY_KEY, "mock-query", "mock-transcript", "?key="] {
                assert!(!diagnostic.contains(sensitive), "Google failure exposed request or response data");
            }
            assert_eq!(error, AsrError::Google(reason));
            assert_eq!(error.to_string(), expected_log);
        }
    }

    #[test]
    fn google_redirect_limit_is_a_fatal_failure_without_the_redirect_url() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let http = Http::redirected(&format!("http://{}", server.server_addr())).unwrap();
        let location = tiny_http::Header::from_bytes(
            &b"Location"[..], &b"/redirect?key=mock-redirect-key&lang=mock-redirect-query"[..],
        ).unwrap();
        let replies = std::thread::spawn(move || {
            // reqwest stops at the default redirect limit before asking for another response.
            while let Ok(Some(request)) = server.recv_timeout(Duration::from_secs(2)) {
                if request.respond(tiny_http::Response::from_string("mock-transcript").with_status_code(307)
                    .with_header(location.clone())).is_err() {
                    break;
                }
            }
        });
        let error = google_recognize(&http, &[], 16000, "mock-query").unwrap_err();
        assert!(!error.is_transient());
        let diagnostic = format!("{error:?} {error}");
        for sensitive in [GOOGLE_LEGACY_KEY, "mock-query", "mock-redirect-key", "mock-redirect-query", "mock-transcript"] {
            assert!(!diagnostic.contains(sensitive), "Google redirect failure exposed request or response data");
        }
        assert_eq!(error, AsrError::Google(GoogleFailure::Redirect));
        assert_eq!(error.to_string(), "Could not follow a redirect while contacting Google.");
        replies.join().unwrap();
    }

    #[test]
    fn google_timeout_and_connection_failure_have_distinct_safe_reasons() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let root = format!("http://{}", listener.local_addr().unwrap());
        let http = Http::redirected(&root).unwrap();
        // An open socket that never sends HTTP headers.
        assert_eq!(google_request(&http, &[], 16000, "mock-query", Duration::from_millis(200)),
                   Err(GoogleFailure::Timeout));
        drop(listener);
        // The port no longer accepts connections.
        let error = google_recognize(&http, &[], 16000, "mock-query").unwrap_err();
        assert_eq!(error, AsrError::Google(GoogleFailure::Connection));
        assert_eq!(error.to_string(), "Communication with Google failed.");
    }

    #[test]
    fn openai_errors_are_classified() {
        let status = |s| map_openai(openai::Error::Status(s, String::new()));
        assert_eq!(map_openai(openai::Error::Timeout), TIMEOUT);
        assert_eq!(map_openai(openai::Error::Connection(String::new())), SERVER_UNAVAILABLE);
        for s in [500, 502, 503, 504] {
            assert_eq!(status(s), SERVER_UNAVAILABLE, "{s}");
        }
        for s in [401, 403, 408, 409, 429] {
            assert!(!status(s).1, "{s}");
        }
        assert_eq!(map_openai(openai::Error::Other(String::new())), SERVER_ERROR);
    }

    /// speech.cpp's request: a model that takes a language carries the Whisper column's code of it even
    /// though the caller does not force one; Haas-ja's carries none (it refuses the field)
    #[test]
    fn a_speech_cpp_request_carries_a_language_only_for_models_that_take_one() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base_url = format!("http://{}/v1", server.server_addr().to_ip().unwrap());
        let bodies = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let seen = bodies.clone();
        std::thread::spawn(move || {
            for mut request in server.incoming_requests() {
                let mut body = String::new();
                std::io::Read::read_to_string(request.as_reader(), &mut body).unwrap();
                seen.lock().unwrap().push(body);
                let _ = request.respond(tiny_http::Response::from_string(r#"{"text": "hi"}"#));
            }
        });
        let languages = Languages::new(json!({"English": {"United States": {"Whisper": "en", "Google": "en-US"}}}));
        let api = |takes_language| WhisperApi { http: Http::local().unwrap(), api_key: String::new(), base_url: base_url.clone(),
                                                model: "M".into(), engine_name: "speech.cpp:m".into(), minimal_request: true, takes_language };
        let (text, _, definitive) = api(true).transcribe(&languages, b"wav", "English", "United States", -1.0, 0.6, false).unwrap();
        assert_eq!((text.as_str(), definitive), ("hi", true));
        api(false).transcribe(&languages, b"wav", "English", "United States", -1.0, 0.6, false).unwrap();
        let bodies = bodies.lock().unwrap();
        let field = |b: &str| b.split("name=\"language\"").nth(1).is_some_and(|rest| rest.trim_start().lines().next() == Some("en"));
        assert!(field(&bodies[0]) && bodies[0].contains("name=\"model\"") && !bodies[0].contains("temperature"), "{}", bodies[0]);
        assert!(!bodies[1].contains("name=\"language\"") && bodies[1].contains("name=\"model\""), "{}", bodies[1]);
    }

    /// A request that cannot be made is not transient: a custom URL that is no URL, a key that
    /// cannot be a header
    #[test]
    fn a_request_that_cannot_be_made_is_fatal() {
        let languages = Languages::new(json!({}));
        let api = |base_url: &str, api_key: &str| WhisperApi {
            http: Http::new().unwrap(),
            api_key: api_key.into(),
            base_url: base_url.into(),
            model: "whisper-1".into(),
            engine_name: "Custom_Whisper".into(),
            minimal_request: false,
            takes_language: false,
        };
        for api in [api("not a url", "key"), api("http://127.0.0.1:9/v1", "bad\nkey")] {
            assert_eq!(api.transcribe(&languages, b"", "Japanese", "Japan", -0.8, 0.6, false), Err(SERVER_ERROR), "{}", api.base_url);
        }
    }
}
