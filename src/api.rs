use futures_util::StreamExt;
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedSender;

const BASE: &str = "https://api.fortytwo.network/v1";

/// Published context window for qwen/qwen3.8-27b.
pub const CONTEXT_TOKENS: u32 = 262_144;
/// Published maximum output size for the same model.
pub const MAX_OUTPUT_TOKENS: u32 = 235_929;
/// Dollars per million tokens: input, cached input, and output.
pub const PRICE_INPUT_PER_M: f64 = 0.425;
pub const PRICE_CACHED_PER_M: f64 = 0.085;
pub const PRICE_OUTPUT_PER_M: f64 = 2.55;

pub fn prompt_budget(max_output: u32) -> u32 {
    let reserved = max_output.clamp(1, MAX_OUTPUT_TOKENS);
    CONTEXT_TOKENS.saturating_sub(reserved)
}

/// Removes the oldest turns after the system message until the prompt fits the budget.
/// The latest message is always kept. Returns the number of removed messages.
pub fn trim_chat_messages(messages: &mut Vec<Value>, budget: u32) -> usize {
    fn text_tokens(text: &str) -> u32 {
        if text.is_empty() {
            0
        } else {
            ((text.chars().count() as u32) / 4).max(1)
        }
    }
    fn part_tokens(part: &Value) -> u32 {
        if let Some(text) = part.get("text").and_then(Value::as_str) {
            return text_tokens(text);
        }
        if let Some(url) = part
            .get("image_url")
            .and_then(|value| value.get("url"))
            .and_then(Value::as_str)
        {
            return 85 + (url.len() as u32 / 16).max(1);
        }
        0
    }
    fn content_tokens(content: &Value) -> u32 {
        match content {
            Value::String(text) => text_tokens(text),
            Value::Array(parts) => parts.iter().map(part_tokens).fold(0u32, u32::saturating_add),
            _ => 0,
        }
    }
    fn tokens(messages: &[Value]) -> u32 {
        messages.iter().fold(0u32, |total, message| {
            let extra = message
                .get("content")
                .map(content_tokens)
                .unwrap_or(0);
            total.saturating_add(extra)
        })
    }

    let mut removed = 0;
    while messages.len() > 2 && tokens(messages) > budget {
        messages.remove(1);
        removed += 1;
    }
    removed
}

pub const DEFAULT_MODEL: &str = "qwen/qwen3.8-27b";
pub const MISSING_API_KEY: &str =
    "No API key. Set FORTYTWO_API_KEY, or run Tender and enter it on first launch.";
pub const SYSTEM: &str =
    "You are a terminal assistant. Respond in the user's language. Be clear and direct.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UsageStats {
    pub prompt: u32,
    pub completion: u32,
    pub cached: Option<u32>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Delta {
    Models(Vec<String>),
    ModelsFailed(String),
    Content(String),
    Reasoning(String),
    Usage(UsageStats),
    Done,
    Failed(String),
}

pub const DEFAULT_ENDPOINT: &str = BASE;

pub fn normalize_endpoint(raw: &str) -> String {
    raw.trim().trim_end_matches('/').to_string()
}

pub fn validate_setup(key: &str, endpoint: &str) -> Result<(String, String), &'static str> {
    let key = key.trim();
    if key.is_empty() {
        return Err("Enter an API key.");
    }
    let endpoint = normalize_endpoint(endpoint);
    let host = if let Some(rest) = endpoint.strip_prefix("https://") {
        rest
    } else if let Some(rest) = endpoint.strip_prefix("http://") {
        rest
    } else {
        return Err("The endpoint must start with http:// or https://.");
    };
    if host.is_empty() {
        return Err("The endpoint must start with http:// or https://.");
    }
    Ok((key.to_string(), endpoint))
}

pub fn endpoint_from_settings(settings: &Value) -> String {
    if let Ok(value) = std::env::var("FORTYTWO_BASE_URL") {
        let value = normalize_endpoint(&value);
        if !value.is_empty() {
            return value;
        }
    }
    settings
        .get("endpoint")
        .and_then(Value::as_str)
        .map(normalize_endpoint)
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| DEFAULT_ENDPOINT.to_string())
}

fn env_api_key() -> Option<String> {
    std::env::var("FORTYTWO_API_KEY")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn config_api_key(settings: &Value) -> Option<String> {
    settings
        .get("api_key")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

pub fn api_key_from_settings(settings: &Value) -> Option<String> {
    env_api_key().or_else(|| config_api_key(settings))
}

pub fn api_key() -> Option<String> {
    api_key_from_settings(&crate::history::load_settings())
}

pub fn require_api_key() -> Result<String, String> {
    api_key().ok_or_else(|| MISSING_API_KEY.to_string())
}

pub fn endpoint() -> String {
    endpoint_from_settings(&crate::history::load_settings())
}

pub fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(20))
        .timeout(std::time::Duration::from_secs(360))
        .build()
        .map_err(|err| format!("Could not create the HTTP client: {err}"))
}

pub async fn list_models(
    client: reqwest::Client,
    key: String,
    endpoint: String,
    tx: UnboundedSender<Delta>,
) {
    match fetch_models(&client, &key, &endpoint).await {
        Ok(ids) => {
            let _ = tx.send(Delta::Models(ids));
        }
        Err(message) => {
            let _ = tx.send(Delta::ModelsFailed(message));
        }
    }
}

pub async fn fetch_models(
    client: &reqwest::Client,
    key: &str,
    endpoint: &str,
) -> Result<Vec<String>, String> {
    let result = client
        .get(format!("{endpoint}/models"))
        .bearer_auth(key)
        .send()
        .await;
    let resp = match result {
        Ok(resp) => resp,
        Err(err) if err.is_timeout() => {
            return Err("The model took too long to respond.".to_string());
        }
        Err(err) => return Err(format!("Could not connect: {err}")),
    };
    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(http_error(status, &body));
    }
    let payload: Value = match resp.json().await {
        Ok(payload) => payload,
        Err(err) if err.is_timeout() => {
            return Err("The model took too long to respond.".to_string());
        }
        Err(err) => return Err(format!("Could not parse the response: {err}")),
    };
    let mut ids = Vec::new();
    if let Some(items) = payload.get("data").and_then(|v| v.as_array()) {
        for item in items {
            if let Some(id) = item.get("id").and_then(|v| v.as_str()) {
                ids.push(id.to_string());
            }
        }
    }
    Ok(ids)
}

pub async fn stream_chat(
    client: reqwest::Client,
    key: String,
    model: String,
    effort: String,
    max_tokens: u32,
    messages: Vec<Value>,
    endpoint: String,
    tx: UnboundedSender<Delta>,
) {
    let payload = json!({
        "model": model,
        "messages": messages,
        "stream": true,
        "stream_options": { "include_usage": true },
        "reasoning_effort": effort,
        "max_tokens": max_tokens,
    });
    let result = client
        .post(format!("{endpoint}/chat/completions"))
        .bearer_auth(&key)
        .header("Accept", "text/event-stream")
        .json(&payload)
        .send()
        .await;
    let resp = match result {
        Ok(resp) => resp,
        Err(err) if err.is_timeout() => {
            let _ = tx.send(Delta::Failed(
                "The model took too long to respond.".to_string(),
            ));
            return;
        }
        Err(err) => {
            let _ = tx.send(Delta::Failed(format!("Could not connect: {err}")));
            return;
        }
    };
    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        let _ = tx.send(Delta::Failed(http_error(status, &body)));
        return;
    }

    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !content_type.contains("text/event-stream") {
        let payload: Value = match resp.json().await {
            Ok(payload) => payload,
            Err(err) if err.is_timeout() => {
                let _ = tx.send(Delta::Failed(
                    "The model took too long to respond.".to_string(),
                ));
                return;
            }
            Err(err) => {
                let _ = tx.send(Delta::Failed(format!(
                    "Could not parse the response: {err}"
                )));
                return;
            }
        };
        for delta in parse_chat_value(&payload, false) {
            let failed = matches!(delta, Delta::Failed(_));
            if tx.send(delta).is_err() || failed {
                return;
            }
        }
        let _ = tx.send(Delta::Done);
        return;
    }

    let mut stream = resp.bytes_stream();
    let mut raw = Vec::new();
    while let Some(item) = stream.next().await {
        let chunk = match item {
            Ok(chunk) => chunk,
            Err(err) if err.is_timeout() => {
                let _ = tx.send(Delta::Failed(
                    "The model took too long to respond.".to_string(),
                ));
                return;
            }
            Err(err) => {
                let _ = tx.send(Delta::Failed(format!("Flux interrompu : {err}")));
                return;
            }
        };
        raw.extend_from_slice(&chunk);
        while let Some(pos) = raw.iter().position(|byte| *byte == b'\n') {
            let mut line = raw.drain(..=pos).collect::<Vec<_>>();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            let text = String::from_utf8_lossy(&line);
            if emit_line(&text, &tx) {
                return;
            }
        }
    }
    if !raw.is_empty() {
        let text = String::from_utf8_lossy(&raw);
        if emit_line(&text, &tx) {
            return;
        }
    }
    let _ = tx.send(Delta::Done);
}

fn emit_line(line: &str, tx: &UnboundedSender<Delta>) -> bool {
    for delta in parse_sse_line(line) {
        let failed = matches!(delta, Delta::Failed(_));
        if tx.send(delta).is_err() || failed {
            return true;
        }
    }
    false
}

fn parse_sse_line(line: &str) -> Vec<Delta> {
    let Some(data) = line.trim().strip_prefix("data:") else {
        return Vec::new();
    };
    let data = data.trim();
    if data.is_empty() || data == "[DONE]" {
        return Vec::new();
    }
    let value: Value = match serde_json::from_str(data) {
        Ok(value) => value,
        Err(_) => return Vec::new(),
    };
    parse_chat_value(&value, true)
}

fn parse_chat_value(value: &Value, streaming: bool) -> Vec<Delta> {
    if let Some(err) = value.get("error") {
        let message = err
            .get("message")
            .and_then(Value::as_str)
            .or_else(|| err.as_str())
            .unwrap_or("The model returned an error.");
        return vec![Delta::Failed(message.to_string())];
    }
    let mut out = Vec::new();
    if let Some(usage) = value.get("usage") {
        let prompt = usage.get("prompt_tokens").and_then(|v| v.as_u64());
        let completion = usage.get("completion_tokens").and_then(|v| v.as_u64());
        let cached = usage
            .get("prompt_tokens_details")
            .and_then(|d| d.get("cached_tokens"))
            .and_then(|v| v.as_u64())
            .map(|c| c.min(u32::MAX as u64) as u32);

        if let (Some(prompt), Some(completion)) = (prompt, completion) {
            out.push(Delta::Usage(UsageStats {
                prompt: prompt.min(u32::MAX as u64) as u32,
                completion: completion.min(u32::MAX as u64) as u32,
                cached,
            }));
        }
    }
    if let Some(choices) = value.get("choices").and_then(|v| v.as_array()) {
        for choice in choices {
            let delta = if streaming {
                choice.get("delta")
            } else {
                choice.get("message")
            };
            let Some(delta) = delta else {
                continue;
            };
            let reasoning = delta
                .get("reasoning")
                .and_then(|v| v.as_str())
                .or_else(|| delta.get("reasoning_content").and_then(|v| v.as_str()))
                .unwrap_or("");
            if !reasoning.is_empty() {
                out.push(Delta::Reasoning(reasoning.to_string()));
            }
            if let Some(content) = delta.get("content") {
                let content = content_text(content);
                if !content.is_empty() {
                    out.push(Delta::Content(content));
                }
            }
        }
    }
    out
}

fn content_text(content: &Value) -> String {
    if let Some(text) = content.as_str() {
        return text.to_string();
    }
    let Some(parts) = content.as_array() else {
        return String::new();
    };
    let mut text = String::new();
    for part in parts {
        if let Some(value) = part.as_str() {
            text.push_str(value);
        } else if let Some(value) = part.get("text").and_then(Value::as_str) {
            text.push_str(value);
        }
    }
    text
}

fn http_error(status: reqwest::StatusCode, body: &str) -> String {
    if let Ok(value) = serde_json::from_str::<Value>(body) {
        let error = value.get("error").unwrap_or(&value);
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .or_else(|| error.as_str());
        let code = error.get("code").and_then(Value::as_str);

        if let Some(c) = code {
            if c == "context_length_exceeded" {
                let explanation = format!(
                    "Maximum context length exceeded ({} tokens).",
                    CONTEXT_TOKENS
                );
                if let Some(msg) = message {
                    return format!("{explanation} ({msg})");
                }
                return explanation;
            }
            let explanation = match c {
                "invalid_api_key" => "The API key is invalid, expired, or disabled.",
                "insufficient_quota" => "Credit balance depleted.",
                "account_spend_limit_reached" => "Monthly account limit reached.",
                "billing_limit_exceeded" => "API key spending limit exceeded.",
                "rate_limit_exceeded" => "Per-minute or per-hour request limit reached.",
                "concurrency_limit_exceeded" => "Too many concurrent requests.",
                "capacity_exhausted" => "Server capacity is temporarily exhausted.",
                "model_not_found" => "Model not found or unavailable.",
                "upstream_timeout" => "The upstream server timed out.",
                "upstream_error" => "Internal server error during generation.",
                "admission_unavailable" | "server_draining" => {
                    "The service is temporarily unavailable. Please try again."
                }
                _ => "",
            };
            if !explanation.is_empty() {
                if let Some(msg) = message {
                    return format!("{explanation} ({msg})");
                }
                return explanation.to_string();
            }
        }

        if let Some(msg) = message {
            return msg.to_string();
        }
    }

    match status.as_u16() {
        401 => "The API key was rejected or is invalid.".into(),
        402 => "Insufficient credits.".into(),
        404 => "Model or endpoint not found.".into(),
        429 => "Too many requests. Try again shortly.".into(),
        500..=599 => "FortyTwo Network service error.".into(),
        _ => format!("HTTP error {}.", status.as_u16()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sse_data_content() {
        let line = r#"data: {"choices":[{"delta":{"content":"Hello!"}}]}"#;
        let deltas = parse_sse_line(line);
        assert_eq!(deltas, vec![Delta::Content("Hello!".to_string())]);
    }

    #[test]
    fn parses_sse_data_reasoning() {
        let line = r#"data: {"choices":[{"delta":{"reasoning_content":"I am thinking..."}}]}"#;
        let deltas = parse_sse_line(line);
        assert_eq!(
            deltas,
            vec![Delta::Reasoning("I am thinking...".to_string())]
        );
    }

    #[test]
    fn parses_sse_done_and_empty() {
        assert!(parse_sse_line("data: [DONE]").is_empty());
        assert!(parse_sse_line("").is_empty());
        assert!(parse_sse_line("ping").is_empty());
    }

    #[test]
    fn parses_sse_usage() {
        let line = r#"data: {"usage":{"prompt_tokens":12,"completion_tokens":42}}"#;
        let deltas = parse_sse_line(line);
        assert_eq!(
            deltas,
            vec![Delta::Usage(UsageStats {
                prompt: 12,
                completion: 42,
                cached: None,
            })]
        );
    }

    #[test]
    fn parses_sse_usage_with_prompt_caching() {
        let line = r#"data: {"usage":{"prompt_tokens":100,"completion_tokens":50,"prompt_tokens_details":{"cached_tokens":80}}}"#;
        let deltas = parse_sse_line(line);
        assert_eq!(
            deltas,
            vec![Delta::Usage(UsageStats {
                prompt: 100,
                completion: 50,
                cached: Some(80),
            })]
        );
    }

    #[test]
    fn parses_api_error_message() {
        let line = r#"data: {"error":{"message":"Quota exceeded"}}"#;
        let deltas = parse_sse_line(line);
        assert_eq!(deltas, vec![Delta::Failed("Quota exceeded".to_string())]);
    }

    #[test]
    fn handles_http_status_errors() {
        assert_eq!(
            http_error(reqwest::StatusCode::UNAUTHORIZED, ""),
            "The API key was rejected or is invalid."
        );
        assert_eq!(
            http_error(reqwest::StatusCode::TOO_MANY_REQUESTS, ""),
            "Too many requests. Try again shortly."
        );
        assert_eq!(
            http_error(reqwest::StatusCode::NOT_FOUND, ""),
            "Model or endpoint not found."
        );
        assert_eq!(
            http_error(reqwest::StatusCode::PAYMENT_REQUIRED, ""),
            "Insufficient credits."
        );
    }

    #[test]
    fn names_the_published_context_window() {
        let body = r#"{"error":{"code":"context_length_exceeded","message":"too long"}}"#;
        let text = http_error(reqwest::StatusCode::BAD_REQUEST, body);
        assert!(text.contains(&CONTEXT_TOKENS.to_string()));
        assert!(text.contains("too long"));
    }

    #[test]
    fn drops_oldest_turns_but_keeps_the_latest() {
        let mut messages = vec![
            json!({"role": "system", "content": "system"}),
            json!({"role": "user", "content": "aaaa"}),
            json!({"role": "assistant", "content": "bbbb"}),
            json!({"role": "user", "content": "cccc"}),
        ];
        let removed = trim_chat_messages(&mut messages, 2);
        assert!(removed >= 1);
        assert_eq!(messages.first().unwrap()["role"], "system");
        assert_eq!(messages.last().unwrap()["content"], "cccc");
        assert!(messages.len() >= 2);
    }

    #[test]
    fn validates_the_setup_fields() {
        assert!(validate_setup("  ", "https://api.fortytwo.network/v1").is_err());
        assert!(validate_setup("secret", "api.fortytwo.network").is_err());
        assert!(validate_setup("secret", "https://").is_err());
        assert_eq!(
            validate_setup(" secret ", "https://api.fortytwo.network/v1/").unwrap(),
            (
                "secret".to_string(),
                "https://api.fortytwo.network/v1".to_string()
            )
        );
    }

    #[test]
    fn reads_the_api_key_only_from_config_when_present() {
        assert!(config_api_key(&json!({})).is_none());
        assert!(config_api_key(&json!({"api_key": "   "})).is_none());
        assert_eq!(
            config_api_key(&json!({"api_key": " saved-key "})).as_deref(),
            Some("saved-key")
        );
    }
}
