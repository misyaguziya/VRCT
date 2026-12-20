//! The API (design §2): `GET /{asr,mt}/v1/models`, `POST /asr/v1/audio/transcriptions`,
//! `POST /mt/v1/chat/completions`, all behind the Bearer key, private addresses only (§5.3). The
//! lists have the downloaded models; a request's `model` is the one that answers.
use crate::engine::{Child, Engine, InProcess, Unavailable};
use crate::Log;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Multipart, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use vrct_backend::asr::Languages;
use vrct_backend::translate::{llamacpp, Translator};
use vrct_backend::weights::{CatalogModel, Family};

/// VRCT sends at most 15 s of 16 kHz 16 bit audio (~480 KB)
pub const MAX_AUDIO: usize = 2 * 1024 * 1024;
/// A request waits this long for a model still being loaded, then 503 (VRCT gives up at 60 s)
pub const LOADING_WAIT: Duration = Duration::from_secs(20);
/// 401s in a row from one address before it gets 429 for LOCKOUT
const MAX_AUTH_FAILURES: u32 = 10;
const LOCKOUT: Duration = Duration::from_secs(60);
/// speech.cpp's answer must come before VRCT's 60 s timeout
const ASR_CHILD_TIMEOUT: Duration = Duration::from_secs(55);

/// Whether a model can be used: downloaded, and not being downloaded or deleted
pub type Downloaded = Arc<dyn Fn(&CatalogModel) -> bool + Send + Sync>;

pub struct AppState {
    pub api_key: String,
    pub asr: Arc<Engine>,
    /// the VRCT language a multi-language model recognizes when VRCT sends none
    pub asr_language: String,
    pub mt: Arc<Engine>,
    pub downloaded: Downloaded,
    /// languages.yml, for the language names of VRCT's prompt
    pub translator: Translator,
    /// transcription_languages.json
    pub languages: Languages,
    pub log: Arc<Log>,
    /// LOADING_WAIT (shorter in the tests)
    pub loading_wait: Duration,
    auth_failures: Mutex<HashMap<IpAddr, (u32, Option<Instant>)>>,
    next_id: AtomicU64,
}

impl AppState {
    #[allow(clippy::too_many_arguments)]
    pub fn new(api_key: String, asr: Arc<Engine>, asr_language: String, mt: Arc<Engine>, downloaded: Downloaded,
               translator: Translator, languages: Languages, log: Arc<Log>) -> Self {
        Self { api_key, asr, asr_language, mt, downloaded, translator, languages, log, loading_wait: LOADING_WAIT,
               auth_failures: Mutex::default(), next_id: AtomicU64::new(1) }
    }
}

type Shared = Arc<AppState>;

pub fn router(state: Shared) -> Router {
    Router::new()
        .route("/asr/v1/models", get(asr_models))
        .route("/mt/v1/models", get(mt_models))
        .route("/asr/v1/audio/transcriptions", post(transcribe))
        .route("/mt/v1/chat/completions", post(chat))
        // the multipart's other fields and boundaries beside the audio
        .layer(DefaultBodyLimit::max(MAX_AUDIO + 64 * 1024))
        .layer(middleware::from_fn_with_state(state.clone(), guard))
        .with_state(state)
}

/// Serves until `shutdown` completes
pub async fn serve(listener: tokio::net::TcpListener, state: Shared,
                   shutdown: impl std::future::Future<Output = ()> + Send + 'static) -> std::io::Result<()> {
    axum::serve(listener, router(state).into_make_service_with_connect_info::<SocketAddr>()).with_graceful_shutdown(shutdown).await
}

/// `{"error": {...}}` as OpenAI's; a 503 says "do not retry" (VRCT then skips the utterance)
pub fn error(status: StatusCode, code: &str, message: &str) -> Response {
    let kind = if status.is_server_error() { "server_error" } else { "invalid_request_error" };
    let body = Json(json!({"error": {"message": message, "type": kind, "code": code}}));
    if status == StatusCode::SERVICE_UNAVAILABLE {
        (status, [("x-should-retry", "false")], body).into_response()
    } else {
        (status, body).into_response()
    }
}

/// Loopback, the private ranges, link-local and IPv6's ULA
pub fn private_address(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => private_address(IpAddr::V4(v4)),
            None => v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00 || (v6.segments()[0] & 0xffc0) == 0xfe80,
        },
    }
}

/// The same time whatever the key is like
fn same_key(given: &[u8], key: &[u8]) -> bool {
    given.len() == key.len() && given.iter().zip(key).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

async fn guard(State(s): State<Shared>, ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request, next: Next) -> Response {
    let ip = peer.ip();
    if !private_address(ip) {
        s.log.line(&format!("403 {ip} not a private address"));
        return error(StatusCode::FORBIDDEN, "forbidden", "only private network addresses may connect");
    }
    let now = Instant::now();
    if s.auth_failures.lock().unwrap().get(&ip).and_then(|(_, until)| *until).is_some_and(|until| until > now) {
        return error(StatusCode::TOO_MANY_REQUESTS, "too_many_auth_failures", "too many wrong API keys; wait a minute");
    }
    let given = request.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer "));
    if !given.is_some_and(|k| same_key(k.as_bytes(), s.api_key.as_bytes())) {
        let mut failures = s.auth_failures.lock().unwrap();
        let entry = failures.entry(ip).or_insert((0, None));
        entry.0 += 1;
        if entry.0 >= MAX_AUTH_FAILURES {
            *entry = (0, Some(now + LOCKOUT));
        }
        s.log.line(&format!("401 {ip} wrong API key"));
        return error(StatusCode::UNAUTHORIZED, "invalid_api_key", "incorrect API key");
    }
    s.auth_failures.lock().unwrap().remove(&ip);
    next.run(request).await
}

/// The downloaded models of the feature: the ones VRCT can choose
fn models(s: &AppState, family: Family) -> Json<Value> {
    let data: Vec<Value> = crate::served_models(family).filter(|m| (s.downloaded)(m))
        .map(|m| json!({"id": m.id, "object": "model", "created": 0, "owned_by": "vrct-server"})).collect();
    Json(json!({"object": "list", "data": data}))
}

async fn asr_models(State(s): State<Shared>) -> Json<Value> {
    models(&s, Family::Speech)
}

async fn mt_models(State(s): State<Shared>) -> Json<Value> {
    models(&s, Family::Llama)
}

/// A model that is not downloaded (or was deleted): 400, which VRCT does not retry and stops on, as
/// it will not come back by itself (a 5xx would make VRCT skip the utterance and send again)
fn not_downloaded(id: &str) -> Response {
    error(StatusCode::BAD_REQUEST, "model_not_downloaded", &format!(
        "The model {id} is not downloaded on VRCT Server. Download it on VRCT Server's model page, or choose another model in VRCT."))
}

/// The model a request names: 404 when VRCT Server has no such model, 400 when it is not downloaded
// the response is what the handler returns at once
#[allow(clippy::result_large_err)]
fn requested(s: &AppState, family: Family, name: Option<&str>) -> Result<&'static CatalogModel, Response> {
    let name = name.unwrap_or("").trim();
    if name.is_empty() {
        return Err(error(StatusCode::BAD_REQUEST, "model_required", "model is required (one of GET /models)"));
    }
    let Some(model) = crate::served(family, name) else {
        return Err(error(StatusCode::NOT_FOUND, "model_not_found", &format!("VRCT Server has no model {name}. Choose one of GET /models.")));
    };
    if !(s.downloaded)(model) {
        return Err(not_downloaded(name));
    }
    Ok(model)
}

fn unavailable(model: &CatalogModel, u: Unavailable) -> Response {
    match u {
        Unavailable::Busy(why) => error(StatusCode::SERVICE_UNAVAILABLE, why, "the model is not ready yet"),
        Unavailable::Missing => not_downloaded(&model.id),
        Unavailable::Failed(e) => error(StatusCode::INTERNAL_SERVER_ERROR, "engine_failed", &e),
    }
}

fn queue_full() -> Response {
    error(StatusCode::SERVICE_UNAVAILABLE, "queue_full", "too many requests are waiting")
}

/// A request that did not get its answer from the child: the child may be gone
fn lost(e: &anyhow::Error) -> bool {
    e.downcast_ref::<reqwest::Error>().is_some_and(|e| e.is_connect() || e.is_timeout())
}

// ---- transcription ------------------------------------------------------------------------

/// The seconds of a 16 kHz, 16 bit, mono PCM WAV
pub fn wav_seconds(wav: &[u8]) -> Result<f64, &'static str> {
    wav_samples(wav).map(|pcm| pcm.len() as f64 / 32000.0)
}

/// The PCM samples of a 16 kHz, 16 bit, mono PCM WAV
fn wav_samples(wav: &[u8]) -> Result<&[u8], &'static str> {
    if wav.len() < 12 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return Err("not a WAV file");
    }
    let (mut at, mut format_ok) = (12, false);
    while at + 8 <= wav.len() {
        let id = &wav[at..at + 4];
        let size = u32::from_le_bytes(wav[at + 4..at + 8].try_into().unwrap()) as usize;
        let body = &wav[at + 8..(at + 8).saturating_add(size).min(wav.len())];
        if id == b"fmt " {
            let field = |i: usize| body.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
            let rate = body.get(4..8).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
            if field(0) != Some(1) || field(2) != Some(1) || rate != Some(16000) || field(14) != Some(16) {
                return Err("the WAV must be PCM, 16 bit, mono, 16 kHz");
            }
            format_ok = true;
        } else if id == b"data" {
            if !format_ok {
                return Err("the WAV has no format before its data");
            }
            return Ok(&body[..body.len() & !1]);
        }
        at += 8 + size + (size & 1);
    }
    Err("the WAV has no data")
}

fn language_code(languages: &Languages, name: &str, column: &str) -> Option<String> {
    languages.table().get(name)?.as_object()?.values().find_map(|c| c.get(column)?.as_str().map(String::from))
}

/// The VRCT languages a Whisper model recognizes: every one with a Whisper code (VRCT's models tab,
/// modelLanguages.js)
pub fn whisper_languages(languages: &Languages) -> Vec<String> {
    languages.table().as_object().into_iter().flatten().map(|(name, _)| name.clone())
        .filter(|name| language_code(languages, name, "Whisper").is_some()).collect()
}

/// The VRCT language of a request: the one whose Custom_Whisper code VRCT sent (among the model's),
/// else the fixed one (a one-language model's own). Gives (the Whisper code speech.cpp / Whisper
/// takes, the Custom_Whisper code to answer), None when the model does not recognize it.
pub fn resolve_language(languages: &Languages, model: &CatalogModel, requested: Option<&str>, fixed: &str) -> Option<(String, String)> {
    let known = if model.family == Family::Whisper { whisper_languages(languages) } else { model.speech_languages.clone() };
    let name = match requested {
        Some(code) => known.iter().find(|name| language_code(languages, name, "Custom_Whisper").as_deref() == Some(code))?,
        None if known.len() == 1 => &known[0],
        None => known.iter().find(|name| *name == fixed)?,
    };
    Some((language_code(languages, name, "Whisper")?, language_code(languages, name, "Custom_Whisper")?))
}

/// No 100 ms of the audio reaches this RMS: nothing to recognize. VRCT's own microphone threshold
/// defaults to 300 (the same RMS), so a third of it only drops what VRCT would not have heard.
const SILENCE_RMS: u32 = 100;

/// Whether the audio is (almost) silent: speech.cpp makes words up from silence ("ええ。")
pub fn silent(pcm: &[u8]) -> bool {
    pcm.chunks(3200).all(|window| vrct_audio::rms(window).is_ok_and(|rms| rms < SILENCE_RMS))
}

/// Words alone that mean nothing (said or made up from noise), after `plain`
const FILLERS: &[&str] = &[
    "あ", "い", "う", "え", "お", "ん", "えと", "あの", "その", "ふ", "は", "へ", "ほ",
    "ア", "ウ", "エ", "オ", "ン", "エト",
    "uh", "um", "uhm", "umm", "hm", "m", "mh", "ah", "eh", "er", "erm", "oh", "huh",
    "嗯", "啊", "呃", "哦", "额", "음", "어", "아", "으", "흠",
];

/// What speech.cpp writes for silence and noise, after `plain`
const MADE_UP: &[&str] = &[
    "ご視聴ありがとうございました", "チャンネル登録よろしくお願いします", "thankyouforwatching", "thanksforwatching",
];

/// One word, lowercase, without long marks, small kana and repeats ("えーーっと" -> "えと", "Hmmm" -> "hm")
fn plain(word: &str) -> String {
    let mut out = String::new();
    for c in word.chars().flat_map(char::to_lowercase) {
        if !"ー〜~っッぁぃぅぇぉァィゥェォ".contains(c) && !out.ends_with(c) {
            out.push(c);
        }
    }
    out
}

/// Whether a transcript is only fillers ("あー、えー。") or a phrase speech.cpp makes up from silence
pub fn meaningless(text: &str) -> bool {
    let words: Vec<String> = text.split(|c: char| !c.is_alphanumeric() && !"ー〜~".contains(c))
        .filter(|w| !w.is_empty()).map(plain).collect();
    let whole: String = text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    !words.is_empty() && (words.iter().all(|w| FILLERS.contains(&w.as_str())) || MADE_UP.contains(&whole.as_str()))
}

/// speech.cpp's answer as VRCT reads it: the text, our language code, the length, and the segments
/// with only what speech.cpp gave (no made-up scores, design §2.2)
fn transcription(child: &Value, language: &str, duration: f64) -> Value {
    let text = child.get("text").and_then(Value::as_str).unwrap_or("");
    let segments: Option<Vec<Value>> = child.get("segments").and_then(Value::as_array).map(|segments| {
        segments.iter().enumerate().map(|(i, s)| {
            let mut out = json!({"id": s.get("id").cloned().unwrap_or(json!(i)), "text": s.get("text").cloned().unwrap_or(json!(""))});
            for key in ["start", "end", "avg_logprob", "no_speech_prob"] {
                if let Some(v) = s.get(key).filter(|v| v.is_number()) {
                    out[key] = v.clone();
                }
            }
            out
        }).collect()
    });
    let said = if text.is_empty() {
        segments.iter().flatten().filter_map(|s| s["text"].as_str()).collect::<Vec<_>>().join(" ")
    } else {
        text.to_string()
    };
    if (text.is_empty() && segments.as_ref().is_none_or(Vec::is_empty)) || meaningless(&said) {
        return json!({"text": "", "segments": []});
    }
    let mut out = json!({"text": text, "language": language, "duration": duration});
    if let Some(segments) = segments {
        out["segments"] = json!(segments);
    }
    out
}

fn ask_speech(child: &Child, model: &CatalogModel, language: Option<String>, wav: Vec<u8>) -> anyhow::Result<Value> {
    use reqwest::blocking::multipart::{Form, Part};
    use vrct_backend::net::Body;
    // as VRCT asks its own speech.cpp (asr.rs, minimal_request): the GGUF's name, no temperature
    let mut form = Form::new();
    if let Some(name) = &model.speech_name {
        form = form.text("model", name.clone());
    }
    if let Some(language) = language {
        form = form.text("language", language);
    }
    let form = form.text("response_format", "verbose_json").part("file", Part::bytes(wav).file_name("audio.wav").mime_str("audio/wav")?);
    let url = vrct_backend::openai::url(&child.base_url, "audio/transcriptions");
    let response = child.http.send(reqwest::Method::POST, &url, &[], Some(Body::Multipart(form)), Some(ASR_CHILD_TIMEOUT))?;
    Ok(response.error_for_status()?.json()?)
}

/// A Whisper model in the app, asked as VRCT asks its own (transcriber.rs: the language forced, no
/// timestamps), answered in speech.cpp's verbose_json shape so `transcription` reads it the same way
fn ask_whisper(model: &vrct_whisper::WhisperModel, language: &str, wav: &[u8]) -> anyhow::Result<Value> {
    let pcm = wav_samples(wav).map_err(anyhow::Error::msg)?;
    let audio: Vec<f32> = pcm.as_chunks::<2>().0.iter().map(|&b| f32::from(i16::from_le_bytes(b)) / 32768.0).collect();
    let options = vrct_whisper::TranscribeOptions {
        language: Some(model.language_code(language).to_owned()),
        without_timestamps: true,
        ..Default::default()
    };
    let (segments, _) = model.transcribe(&audio, &options)?;
    let text: String = segments.iter().map(|s| s.text.as_str()).collect();
    let segments: Vec<Value> = segments.iter().map(|s| json!({"id": s.id, "start": s.start, "end": s.end, "text": s.text,
                                                                "avg_logprob": s.avg_logprob, "no_speech_prob": s.no_speech_prob})).collect();
    Ok(json!({"text": text.trim(), "segments": segments}))
}

async fn transcribe(State(s): State<Shared>, ConnectInfo(peer): ConnectInfo<SocketAddr>, mut multipart: Multipart) -> Response {
    let engine = s.asr.clone();
    let (mut file, mut language, mut format, mut model) = (None, None, None, None);
    loop {
        let field = match multipart.next_field().await {
            Ok(Some(field)) => field,
            Ok(None) => break,
            Err(e) => return error(e.status(), "invalid_request", &e.body_text()),
        };
        let name = field.name().unwrap_or("").to_string();
        let value = match field.bytes().await {
            Ok(v) => v,
            Err(e) => return error(e.status(), "invalid_request", &e.body_text()),
        };
        let text = || String::from_utf8_lossy(&value).into_owned();
        match name.as_str() {
            "file" => file = Some(value.to_vec()),
            "language" => language = Some(text()).filter(|l| !l.is_empty()),
            "response_format" => format = Some(text()),
            "model" => model = Some(text()),
            // temperature and the rest: not used
            _ => {}
        }
    }
    let Some(wav) = file.filter(|f| f.len() <= MAX_AUDIO) else {
        return error(StatusCode::BAD_REQUEST, "invalid_file", "a WAV file of up to 2 MB is required");
    };
    if format.as_deref().is_some_and(|f| f != "verbose_json" && f != "json") {
        return error(StatusCode::BAD_REQUEST, "unsupported_response_format", "response_format must be verbose_json or json");
    }
    let (duration, quiet) = match wav_samples(&wav) {
        Ok(pcm) => (pcm.len() as f64 / 32000.0, silent(pcm)),
        Err(e) => return error(StatusCode::BAD_REQUEST, "invalid_audio", e),
    };
    let model_cat = match requested(&s, Family::Speech, model.as_deref()) {
        Ok(m) => m,
        Err(response) => return response,
    };
    let Some((child_language, answer_language)) = resolve_language(&s.languages, model_cat, language.as_deref(), &s.asr_language) else {
        return error(StatusCode::BAD_REQUEST, "unsupported_language", "the model does not recognize this language");
    };
    if quiet {
        s.log.line(&format!("asr {} {duration:.1}s silent, not recognized", peer.ip()));
        return Json(json!({"text": "", "segments": []})).into_response();
    }
    let Some(_slot) = engine.enter() else { return queue_full() };
    let (child, _turn) = match engine.ready(model_cat, s.loading_wait, &*s.downloaded).await {
        Ok(ready) => ready,
        Err(u) => return unavailable(model_cat, u),
    };
    let started = Instant::now();
    let asked = child.clone();
    let result = tokio::task::spawn_blocking(move || match &asked.ct2 {
        Some(model) => match &*model.lock().unwrap() {
            InProcess::Whisper(whisper) => ask_whisper(whisper, &child_language, &wav),
            InProcess::Translator(_) => Err(anyhow::anyhow!("not a transcription model")),
        },
        None => ask_speech(&asked, model_cat, model_cat.takes_language.then_some(child_language), wav),
    }).await.unwrap_or_else(|e| Err(anyhow::anyhow!("{e}")));
    engine.done(&child, result.as_ref().map(|_| ()).map_err(lost));
    let ms = started.elapsed().as_millis();
    match result {
        Ok(answer) => {
            s.log.line(&format!("asr {} {} {duration:.1}s {ms}ms {answer_language}", peer.ip(), model_cat.id));
            Json(transcription(&answer, &answer_language, duration)).into_response()
        }
        Err(e) => {
            s.log.line(&format!("asr {} {} {duration:.1}s {ms}ms failed: {}", peer.ip(), model_cat.id, error_kind(&e)));
            error(StatusCode::INTERNAL_SERVER_ERROR, "inference_failed", if child.ct2.is_some() { "Whisper failed" } else { "speech.cpp failed" })
        }
    }
}

/// What failed, without anything of the request (no text in the log)
fn error_kind(e: &anyhow::Error) -> String {
    match e.downcast_ref::<reqwest::Error>() {
        Some(e) if e.is_timeout() => "timeout".into(),
        Some(e) if e.is_connect() => "connection".into(),
        Some(e) => e.status().map_or("http".into(), |s| format!("HTTP {}", s.as_u16())),
        None => "other".into(),
    }
}

// ---- translation --------------------------------------------------------------------------

/// The fixed sentence of VRCT's prompt (translation_openai_compatible.yml)
static LANGUAGES_IN_PROMPT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Translate the user provided text from (.+?) to (.+?)\.").unwrap());

/// (source, target, text) of VRCT's request: the languages from the system (or developer) message,
/// the text of the last user message
pub fn translation_request(request: &Value) -> Result<(String, String, String), (&'static str, &'static str)> {
    let messages = request.get("messages").and_then(Value::as_array).ok_or(("invalid_request", "messages is required"))?;
    let content = |m: &Value| m.get("content").and_then(Value::as_str).map(String::from);
    let role = |m: &Value| m.get("role").and_then(Value::as_str).unwrap_or("").to_string();
    let system = messages.iter().find(|m| matches!(role(m).as_str(), "system" | "developer")).and_then(content)
        .ok_or(("unsupported_prompt", "no system message"))?;
    let text = messages.iter().rev().find(|m| role(m) == "user").and_then(content).ok_or(("invalid_request", "no user message"))?;
    let found = LANGUAGES_IN_PROMPT.captures(&system).ok_or(("unsupported_prompt", "the languages are not in the system message"))?;
    Ok((found[1].to_string(), found[2].to_string(), text))
}

async fn chat(State(s): State<Shared>, ConnectInfo(peer): ConnectInfo<SocketAddr>, body: Bytes) -> Response {
    let engine = s.mt.clone();
    let Ok(request) = serde_json::from_slice::<Value>(&body) else {
        return error(StatusCode::BAD_REQUEST, "invalid_json", "the body is not JSON");
    };
    if request.get("stream").and_then(Value::as_bool) == Some(true) {
        return error(StatusCode::BAD_REQUEST, "stream_unsupported", "streaming is not supported");
    }
    let (source, target, text) = match translation_request(&request) {
        Ok(r) => r,
        Err((code, message)) => return error(StatusCode::BAD_REQUEST, code, message),
    };
    let model = match requested(&s, Family::Llama, request.get("model").and_then(Value::as_str)) {
        Ok(m) => m,
        Err(response) => return response,
    };
    // as VRCT's own offline translation: the model's names (llama.cpp, app/llama.rs) or codes
    // (CTranslate2) of the languages in languages.yml
    let Some((source_code, target_code)) = s.translator.language_code("CTranslate2", &model.id, "", &source, &target) else {
        return error(StatusCode::BAD_REQUEST, "unsupported_language", "the model does not translate this language pair");
    };
    let answer = |content: String| {
        let id = s.next_id.fetch_add(1, Ordering::Relaxed);
        let created = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        Json(json!({"id": format!("vrct-{id}"), "object": "chat.completion", "created": created, "model": model.id,
                    "choices": [{"index": 0, "message": {"role": "assistant", "content": content}, "finish_reason": "stop"}]}))
            .into_response()
    };
    if source == target {
        return answer(text);
    }
    let Some(_slot) = engine.enter() else { return queue_full() };
    let (child, _turn) = match engine.ready(model, s.loading_wait, &*s.downloaded).await {
        Ok(ready) => ready,
        Err(u) => return unavailable(model, u),
    };
    let started = Instant::now();
    let chinese = llamacpp::chinese_pair(&source, &target);
    let asked = child.clone();
    let result = tokio::task::spawn_blocking(move || match (&asked.ct2, model.prompt_style) {
        (Some(in_app), _) => match &*in_app.lock().unwrap() {
            InProcess::Translator(translator) => translator.translate(&text, &source_code, &target_code),
            InProcess::Whisper(_) => Err(anyhow::anyhow!("not a translation model")),
        },
        (None, Some(style)) => llamacpp::translate(&asked.http, &asked.base_url, style, chinese, &target_code, &text),
        (None, None) => Err(anyhow::anyhow!("{} has no prompt", model.id)),
    }).await.unwrap_or_else(|e| Err(anyhow::anyhow!("{e}")));
    engine.done(&child, result.as_ref().map(|_| ()).map_err(lost));
    let ms = started.elapsed().as_millis();
    match result {
        Ok(translation) => {
            s.log.line(&format!("mt {} {} {source}->{target} {ms}ms", peer.ip(), model.id));
            answer(translation)
        }
        Err(e) => {
            s.log.line(&format!("mt {} {} {source}->{target} {ms}ms failed: {}", peer.ip(), model.id, error_kind(&e)));
            error(StatusCode::INTERNAL_SERVER_ERROR, "inference_failed", if child.ct2.is_some() { "CTranslate2 failed" } else { "llama.cpp failed" })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_private_addresses() {
        for ok in ["127.0.0.1", "10.1.2.3", "172.16.0.1", "172.31.255.255", "192.168.1.20", "169.254.1.1", "::1", "fd00::1", "fe80::1", "::ffff:192.168.0.2"] {
            assert!(private_address(ok.parse().unwrap()), "{ok}");
        }
        for no in ["8.8.8.8", "172.32.0.1", "100.64.0.1", "2001:db8::1", "::ffff:8.8.8.8"] {
            assert!(!private_address(no.parse().unwrap()), "{no}");
        }
    }

    #[test]
    fn wav_checks() {
        let wav = vrct_audio::audioop::wav(&[0u8; 32000], 16000, 2);
        assert_eq!(wav_seconds(&wav), Ok(1.0));
        assert!(wav_seconds(&vrct_audio::audioop::wav(&[0u8; 100], 44100, 2)).is_err());
        assert!(wav_seconds(b"not a wav").is_err());
    }

    #[test]
    fn silence_and_fillers() {
        let quiet: Vec<u8> = (0..16000).flat_map(|i| (if i % 2 == 0 { 60i16 } else { -60 }).to_le_bytes()).collect();
        assert!(silent(&quiet));
        assert!(silent(&[]));
        // one loud 100 ms is enough to be heard
        let mut word = quiet.clone();
        word[16000..19200].copy_from_slice(&(0..1600).flat_map(|i| (if i % 2 == 0 { 2000i16 } else { -2000 }).to_le_bytes()).collect::<Vec<_>>());
        assert!(!silent(&word));
        for text in ["ええ。", "あー、えー。", "えーっと…", "うー", "Uh, um.", "Hmmm...", "ご視聴ありがとうございました。", "Thank you for watching!", "嗯。"] {
            assert!(meaningless(text), "{text}");
        }
        for text in ["", "ええ、そうです。", "はい", "うん", "あの人", "Oh, hello.", "ありがとうございました", "Thank you."] {
            assert!(!meaningless(text), "{text}");
        }
    }
}
