use crate::net::{Body, Http};
use anyhow::{ensure, Context, Result};
use reqwest::Method;
use serde_json::{json, Value};
use std::time::Duration;

pub(crate) fn translate(http: &Http, origin: &str, source: &str, target: &str, text: &str) -> Result<String> {
    let body = Body::Json(json!({"text": text, "src": source, "tgt": target}));
    let reply = http.send(Method::POST, &format!("{origin}/translate"), &[], Some(body), Some(Duration::from_secs(125)))?
        .error_for_status()?.json::<Value>()?;
    let translated = reply["translation"].as_str().context("response has no translation")?.trim();
    ensure!(!translated.is_empty() || text.trim().is_empty(), "response has an empty translation");
    Ok(translated.to_string())
}
