//! The two GGUF models use different llama-server endpoints and prompt formats.
use crate::net::{Body, Http};
use crate::weights::PromptStyle;
use anyhow::{Context, Result};
use reqwest::Method;
use serde_json::{json, Value};
use std::time::Duration;

pub fn chinese_pair(source: &str, target: &str) -> bool {
    [source, target].iter().any(|name| matches!(*name, "Chinese Simplified" | "Chinese Traditional" | "Yue Chinese"))
}

fn request(style: PromptStyle, chinese: bool, target: &str, text: &str) -> (&'static str, Value) {
    match style {
        PromptStyle::Hy => {
            let content = if chinese {
                format!("将以下文本翻译为{target}，注意只需要输出翻译后的结果，不要额外解释：\n\n{text}")
            } else {
                format!("Translate the following text into {target}. Note that you should only output the translated result without any additional explanation:\n\n{text}")
            };
            ("chat/completions", json!({
                "messages": [{"role": "user", "content": content}],
                "temperature": 0.7, "top_k": 20, "top_p": 0.6, "repeat_penalty": 1.05, "max_tokens": 512,
            }))
        }
        PromptStyle::Plamo => ("completions", json!({
            "prompt": format!("<|plamo:tag|>dataset<|plamo:msg|>translation<|plamo:tag|>input<|plamo:msg|>{text}<|plamo:tag|>output<|plamo:key|>lang<|plamo:val|>{target}<|plamo:msg|>"),
            "temperature": 0, "max_tokens": 512, "stop": ["<|plamo:tag|>", "<|plamo:bos|>"],
        })),
    }
}

pub fn translate(http: &Http, base_url: &str, style: PromptStyle, chinese: bool, target: &str, text: &str) -> Result<String> {
    let (endpoint, body) = request(style, chinese, target, text);
    let reply = http.send(Method::POST, &format!("{base_url}/{endpoint}"), &[], Some(Body::Json(body)), Some(Duration::from_secs(120)))?
        .error_for_status()?.json::<Value>()?;
    let choice = &reply["choices"][0];
    let content = match style {
        PromptStyle::Hy => &choice["message"]["content"],
        PromptStyle::Plamo => &choice["text"],
    };
    Ok(content.as_str().context("llama.cpp response has no translation")?.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_requests() {
        let (path, body) = request(PromptStyle::Hy, false, "English", "今日は。");
        assert_eq!(path, "chat/completions");
        assert_eq!(body, json!({
            "messages": [{"role":"user","content":"Translate the following text into English. Note that you should only output the translated result without any additional explanation:\n\n今日は。"}],
            "temperature":0.7, "top_k":20, "top_p":0.6, "repeat_penalty":1.05, "max_tokens":512
        }));
        let (_, body) = request(PromptStyle::Hy, true, "日语", "你好");
        assert_eq!(body["messages"][0]["content"], "将以下文本翻译为日语，注意只需要输出翻译后的结果，不要额外解释：\n\n你好");
        assert_eq!(request(PromptStyle::Plamo, false, "zh-hant", "a\nb"), ("completions", json!({
            "prompt": "<|plamo:tag|>dataset<|plamo:msg|>translation<|plamo:tag|>input<|plamo:msg|>a\nb<|plamo:tag|>output<|plamo:key|>lang<|plamo:val|>zh-hant<|plamo:msg|>",
            "temperature":0, "max_tokens":512, "stop":["<|plamo:tag|>", "<|plamo:bos|>"]
        })));
    }
}
