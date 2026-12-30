//! The pinned whisper-server's multipart API (separate from the online Whisper APIs).
use crate::asr::{ApiError, WhisperApi, SERVER_ERROR, SERVER_UNAVAILABLE, TIMEOUT};
use crate::net::Body;
use reqwest::blocking::multipart::{Form, Part};
use serde_json::Value;
use std::time::Duration;

pub(crate) fn language_code<'a>(model: &str, language: &'a str) -> &'a str {
    if language == "yue" && !model.starts_with("large-v3") { "zh" } else { language }
}

pub(crate) fn recognize(api: &WhisperApi, wav: Vec<u8>, candidate: &str, force: bool, prompt: Option<String>,
                        min_logprob: f64, max_silence: f64) -> Result<(String, f64, bool), ApiError> {
    let mut form = Form::new()
        .part("file", Part::bytes(wav).file_name("audio.wav").mime_str("audio/wav").unwrap())
        .text("response_format", "verbose_json")
        .text("language", if force { candidate.to_owned() } else { "auto".into() })
        .text("no_language_probabilities", force.to_string())
        .text("logprob_thold", min_logprob.to_string())
        .text("no_speech_thold", max_silence.to_string());
    if let Some(prompt) = prompt {
        form = form.text("prompt", prompt);
    }
    let root = api.base_url.strip_suffix("/v1").ok_or(SERVER_ERROR)?;
    let response = api.http.send(reqwest::Method::POST, &format!("{root}/inference"), &[], Some(Body::Multipart(form)),
                                 Some(Duration::from_secs(120))).map_err(|err| {
        if err.downcast_ref::<reqwest::Error>().is_some_and(reqwest::Error::is_timeout) { TIMEOUT } else { SERVER_UNAVAILABLE }
    })?;
    if !response.status().is_success() {
        return Err(if response.status().is_server_error() { SERVER_UNAVAILABLE } else { SERVER_ERROR });
    }
    parse(&response.json().map_err(|_| SERVER_ERROR)?, candidate, force, min_logprob, max_silence)
}

fn parse(data: &Value, candidate: &str, force: bool, min_logprob: f64, max_silence: f64) -> Result<(String, f64, bool), ApiError> {
    let mut text = String::new();
    for s in data["segments"].as_array().ok_or(SERVER_ERROR)? {
        let segment = s["text"].as_str().ok_or(SERVER_ERROR)?;
        if segment.is_empty() { continue; }
        if s["avg_logprob"].as_f64().ok_or(SERVER_ERROR)? >= min_logprob
            && s["no_speech_prob"].as_f64().ok_or(SERVER_ERROR)? <= max_silence {
            text.push_str(segment);
        }
    }
    if force { return Ok((text, 1.0, true)); }
    let confidence = data["detected_language_probability"].as_f64().ok_or(SERVER_ERROR)?;
    let probabilities = data["language_probabilities"].as_object().ok_or(SERVER_ERROR)?;
    // The verbose language names are English words. The probability table uses Whisper codes.
    let matches = probabilities.get(candidate).and_then(Value::as_f64) == Some(confidence);
    Ok((text, confidence, matches))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rejects_segments_and_matches_language_codes() {
        let response = json!({"detected_language_probability":0.9,"language_probabilities":{"en":0.9,"ja":0.1},
            "segments":[{"text":"low","avg_logprob":-1.2,"no_speech_prob":0.1},
                        {"text":"silence","avg_logprob":-0.2,"no_speech_prob":0.8},
                        {"text":"hello","avg_logprob":-1.0,"no_speech_prob":0.6}]});
        assert_eq!(parse(&response,"ja",false,-1.0,0.6), Ok(("hello".into(),0.9,false)));
        assert_eq!(parse(&response,"en",false,-1.0,0.6), Ok(("hello".into(),0.9,true)));
        assert_eq!(parse(&response,"ja",true,-1.0,0.6), Ok(("hello".into(),1.0,true)));
        assert!(parse(&json!({"segments":[{"text":"unknown"}]}),"en",true,-1.0,0.6).is_err());
        assert_eq!(language_code("base","yue"),"zh");
        assert_eq!(language_code("large-v3-turbo-int8","yue"),"yue");
    }
}
