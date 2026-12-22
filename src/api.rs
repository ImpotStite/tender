use std::collections::BTreeMap;

use futures_util::StreamExt;
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedSender;

use crate::harness::types::ModelOverride;

pub const DEFAULT_ENDPOINT: &str = "https://api.fortytwo.network/v1";

pub const QWEN_MODEL: &str = "qwen/qwen4-35b-a3b";
/// Retired id. Fortytwo now returns `404 model_not_found`; kept for historical session lookups.
pub const QWEN_RETIRED_MODEL: &str = "qwen/qwen3.8-27b";
pub const DEEPSEEK_MODEL: &str = "deepseek/deepseek-v4.1-flash-1214";
/// Previous id. Live API currently redirects it to `deepseek/deepseek-v4.1-flash-1214`.
pub const DEEPSEEK_PREV_MODEL: &str = "deepseek/deepseek-v4.1-flash-1017";
pub const LASER_BLUE_MODEL: &str = "fortytwo/laser-blue";
pub const NEMOTRON_MODEL: &str = "nvidia/nemotron-3.5-super-vl";

pub const QWEN_CONTEXT_TOKENS: u32 = 1_048_576;
pub const DEEPSEEK_CONTEXT_TOKENS: u32 = 1_048_576;
pub const LASER_BLUE_CONTEXT_TOKENS: u32 = 1_048_576;
pub const NEMOTRON_CONTEXT_TOKENS: u32 = 262_144;
/// Fallback window for an unknown paid id. Matches Qwen4.
pub const CONTEXT_TOKENS: u32 = QWEN_CONTEXT_TOKENS;

pub const QWEN_MAX_OUTPUT: u32 = 131_072;
pub const DEEPSEEK_MAX_OUTPUT: u32 = 262_144;
pub const LASER_BLUE_MAX_OUTPUT: u32 = 262_144;
pub const NEMOTRON_MAX_OUTPUT: u32 = 235_929;
/// Highest published output cap. `/max-tokens` accepts up to this, and each request is clamped per model.
pub const MAX_OUTPUT_TOKENS: u32 = DEEPSEEK_MAX_OUTPUT;
/// Published Fortytwo web search fee per search that returns results (empty results included).
pub const WEB_SEARCH_COST_PER_REQUEST: f64 = 0.008;

/// Dollars per million tokens: input, cached input, and output.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelRates {
    pub input: f64,
    pub cached: f64,
    pub output: f64,
    pub promotional: bool,
}

/// Published rates for DeepSeek V4.1 Flash 1214 (`deepseek/deepseek-v4.1-flash-1214`).
pub const DEEPSEEK_RATES: ModelRates = ModelRates {
    input: 0.15,
    cached: 0.003,
    output: 0.60,
    promotional: false,
};

/// List prices for Laser Blue (`fortytwo/laser-blue`).
pub const LASER_BLUE_CATALOG: ModelRates = ModelRates {
    input: 0.225,
    cached: 0.004,
    output: 0.90,
    promotional: false,
};

/// Laser Blue platform rates, 50% below catalog.
pub const LASER_BLUE_RATES: ModelRates = ModelRates {
    input: 0.113,
    cached: 0.002,
    output: 0.45,
    promotional: true,
};

/// List prices for Qwen4 (`qwen/qwen4-35b-a3b`). Promotions are not on the pricing page.
pub const QWEN_CATALOG: ModelRates = ModelRates {
    input: 0.06,
    cached: 0.003,
    output: 0.36,
    promotional: false,
};

/// Qwen4 platform rates, 80% below catalog.
pub const QWEN_RATES: ModelRates = ModelRates {
    input: 0.012,
    cached: 0.0006,
    output: 0.072,
    promotional: true,
};

pub const NEMOTRON_RATES: ModelRates = ModelRates {
    input: 0.15,
    cached: 0.015,
    output: 0.45,
    promotional: false,
};

pub const FREE_RATES: ModelRates = ModelRates {
    input: 0.0,
    cached: 0.0,
    output: 0.0,
    promotional: false,
};

impl ModelRates {
    pub fn cost(self, tokens_in: u32, tokens_out: u32, tokens_cached: u32) -> f64 {
        let cached = tokens_cached.min(tokens_in);
        let fresh = tokens_in - cached;
        (fresh as f64 / 1_000_000.0) * self.input
            + (cached as f64 / 1_000_000.0) * self.cached
            + (tokens_out as f64 / 1_000_000.0) * self.output
    }
}

/// Returns `true` when `model` ends with `:free` (case-insensitive).
pub fn is_free_model(model: &str) -> bool {
    let bytes = model.trim().as_bytes();
    bytes.len() >= 5 && bytes[bytes.len() - 5..].eq_ignore_ascii_case(b":free")
}

fn strip_free_suffix(model: &str) -> &str {
    let trimmed = model.trim();
    if is_free_model(trimmed) {
        &trimmed[..trimmed.len() - 5]
    } else {
        trimmed
    }
}

fn catalog_id(model: &str) -> &str {
    match strip_free_suffix(model) {
        QWEN_RETIRED_MODEL => QWEN_MODEL,
        DEEPSEEK_PREV_MODEL => DEEPSEEK_MODEL,
        other => other,
    }
}

/// Billed Fortytwo rates for `model`. IDs ending in `:free` are $0.
/// Unknown paid IDs fall back to the current Qwen rates.
pub fn rates_for(model: &str) -> ModelRates {
    if is_free_model(model) {
        return FREE_RATES;
    }
    match catalog_id(model) {
        DEEPSEEK_MODEL => DEEPSEEK_RATES,
        LASER_BLUE_MODEL => LASER_BLUE_RATES,
        NEMOTRON_MODEL => NEMOTRON_RATES,
        _ => QWEN_RATES,
    }
}

pub fn rates_are_known(model: &str) -> bool {
    let id = model.trim();
    is_free_model(id)
        || matches!(
            catalog_id(id),
            DEEPSEEK_MODEL | LASER_BLUE_MODEL | QWEN_MODEL | NEMOTRON_MODEL
        )
}

/// Published context window in tokens for `model`. A `:free` id keeps its base model's window.
pub fn context_window_for(model: &str) -> u32 {
    match catalog_id(model) {
        DEEPSEEK_MODEL => DEEPSEEK_CONTEXT_TOKENS,
        LASER_BLUE_MODEL => LASER_BLUE_CONTEXT_TOKENS,
        NEMOTRON_MODEL => NEMOTRON_CONTEXT_TOKENS,
        _ => QWEN_CONTEXT_TOKENS,
    }
}

/// Published maximum output for `model`.
pub fn max_output_for(model: &str) -> u32 {
    match catalog_id(model) {
        DEEPSEEK_MODEL => DEEPSEEK_MAX_OUTPUT,
        LASER_BLUE_MODEL => LASER_BLUE_MAX_OUTPUT,
        NEMOTRON_MODEL => NEMOTRON_MAX_OUTPUT,
        _ => QWEN_MAX_OUTPUT,
    }
}

/// Clamps a requested output cap to the model's published maximum.
pub fn clamped_max_output(model: &str, requested: u32) -> u32 {
    requested.clamp(1, max_output_for(model))
}

/// Parses optional `model_overrides` (`model_id -> { context, input, cached, output }`) from settings.
pub fn parse_model_overrides(settings: &Value) -> BTreeMap<String, ModelOverride> {
    let mut out = BTreeMap::new();
    let Some(map) = settings.get("model_overrides").and_then(Value::as_object) else {
        return out;
    };
    let pos_f64 = |obj: &serde_json::Map<String, Value>, key: &str| {
        obj.get(key)
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite() && *v >= 0.0)
    };
    for (id, val) in map {
        let Some(obj) = val.as_object() else {
            continue;
        };
        let context = obj
            .get("context")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .filter(|&v| v > 0);
        out.insert(
            id.clone(),
            ModelOverride {
                context,
                input: pos_f64(obj, "input"),
                cached: pos_f64(obj, "cached"),
                output: pos_f64(obj, "output"),
            },
        );
    }
    out
}

/// Resolves rates for `model`, applying any configured `model_overrides` on top of catalog defaults.
/// Models ending in `:free` remain $0 regardless of overrides.
pub fn rates_for_with_overrides(
    model: &str,
    overrides: &BTreeMap<String, ModelOverride>,
) -> ModelRates {
    if is_free_model(model) {
        return FREE_RATES;
    }
    let base = rates_for(model);
    let Some(ov) = overrides.get(model.trim()) else {
        return base;
    };
    let has_rate_override = ov.input.is_some() || ov.cached.is_some() || ov.output.is_some();
    ModelRates {
        input: ov.input.unwrap_or(base.input),
        cached: ov.cached.unwrap_or(base.cached),
        output: ov.output.unwrap_or(base.output),
        promotional: if has_rate_override {
            false
        } else {
            base.promotional
        },
    }
}

/// Resolves context window size for `model`, honoring `model_overrides` when configured.
pub fn context_window_for_with_overrides(
    model: &str,
    overrides: &BTreeMap<String, ModelOverride>,
) -> u32 {
    overrides
        .get(model.trim())
        .and_then(|ov| ov.context)
        .filter(|&ctx| ctx > 0)
        .unwrap_or_else(|| context_window_for(model))
}

pub fn format_per_million(rate: f64) -> String {
    if rate == 0.0 {
        return "$0".to_string();
    }
    let mut text = format!("{rate:.4}");
    while text.contains('.') && text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    format!("${text}")
}

pub fn rates_note(model: &str) -> Option<String> {
    if is_free_model(model) {
        return Some("free tier ($0 per 1M tokens)".to_string());
    }
    match catalog_id(model.trim()) {
        QWEN_MODEL if QWEN_RATES.promotional => Some(format!(
            "80% off, catalog {} / {} / {}",
            format_per_million(QWEN_CATALOG.input),
            format_per_million(QWEN_CATALOG.cached),
            format_per_million(QWEN_CATALOG.output)
        )),
        LASER_BLUE_MODEL if LASER_BLUE_RATES.promotional => Some(format!(
            "50% off, catalog {} / {} / {}",
            format_per_million(LASER_BLUE_CATALOG.input),
            format_per_million(LASER_BLUE_CATALOG.cached),
            format_per_million(LASER_BLUE_CATALOG.output)
        )),
        _ => None,
    }
}

pub fn prompt_budget(model: &str, max_output: u32) -> u32 {
    prompt_budget_with_overrides(model, max_output, &BTreeMap::new())
}

pub fn prompt_budget_with_overrides(
    model: &str,
    max_output: u32,
    overrides: &BTreeMap<String, ModelOverride>,
) -> u32 {
    let reserved = max_output.clamp(1, MAX_OUTPUT_TOKENS);
    context_window_for_with_overrides(model, overrides).saturating_sub(reserved)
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
            Value::Array(parts) => parts
                .iter()
                .map(part_tokens)
                .fold(0u32, u32::saturating_add),
            _ => 0,
        }
    }
    fn tokens(messages: &[Value]) -> u32 {
        messages.iter().fold(0u32, |total, message| {
            let extra = message.get("content").map(content_tokens).unwrap_or(0);
            total.saturating_add(extra)
        })
    }

    let mut removed = 0;
    while messages.len() > 2 && tokens(messages) > budget {
        let role = messages[1]
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        messages.remove(1);
        removed += 1;
        if role == "user"
            && messages.len() > 2
            && messages[1].get("role").and_then(Value::as_str) == Some("assistant")
        {
            messages.remove(1);
            removed += 1;
        }
    }
    removed
}

pub const DEFAULT_MODEL: &str = QWEN_MODEL;
pub const EFFORTS: [&str; 7] = ["none", "minimal", "low", "medium", "high", "xhigh", "max"];
pub const MISSING_API_KEY: &str =
    "No API key. Set FORTYTWO_API_KEY, or run Tender and enter it on first launch.";
pub const SYSTEM: &str =
    "You are a terminal assistant. Respond in the user's language. Be clear and direct.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UsageStats {
    pub prompt: u32,
    pub completion: u32,
    pub cached: Option<u32>,
    pub web_search_requests: Option<u32>,
}

impl UsageStats {
    pub fn cost(self, rates: ModelRates) -> f64 {
        let token_cost = rates.cost(self.prompt, self.completion, self.cached.unwrap_or(0));
        let search_cost =
            f64::from(self.web_search_requests.unwrap_or(0)) * WEB_SEARCH_COST_PER_REQUEST;
        token_cost + search_cost
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Delta {
    Models(Vec<String>),
    ModelsFailed(String),
    Content(String),
    Reasoning(String),
    Usage(UsageStats),
    Truncated,
    Done,
    Failed(String),
}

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

const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);
const MODELS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
const STREAM_IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);

pub fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .build()
        .map_err(|err| format!("Could not create the HTTP client: {err}"))
}

/// HTTP client configured with `.no_proxy()` for loopback calls to `127.0.0.1`.
pub fn loopback_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .no_proxy()
        .build()
        .map_err(|err| format!("Could not create the loopback HTTP client: {err}"))
}

async fn with_timeout<T, F>(duration: std::time::Duration, future: F) -> Result<T, String>
where
    F: std::future::Future<Output = T>,
{
    tokio::time::timeout(duration, future)
        .await
        .map_err(|_| "The server took too long to respond.".to_string())
}

pub async fn list_models(
    client: reqwest::Client,
    key: String,
    endpoint: String,
    tx: UnboundedSender<Delta>,
) {
    let delta = match fetch_models(&client, &key, &endpoint).await {
        Ok(ids) => Delta::Models(ids),
        Err(message) => Delta::ModelsFailed(message),
    };
    let _ = tx.send(delta);
}

fn transport_error(err: reqwest::Error, context: &str) -> String {
    if err.is_timeout() {
        "The server took too long to respond.".to_string()
    } else {
        format!("{context}: {err}")
    }
}

async fn checked(resp: reqwest::Response) -> Result<reqwest::Response, String> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let body = tokio::time::timeout(MODELS_TIMEOUT, resp.text())
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default();
    Err(http_error(status, &body))
}

pub async fn fetch_models(
    client: &reqwest::Client,
    key: &str,
    endpoint: &str,
) -> Result<Vec<String>, String> {
    let resp = with_timeout(
        MODELS_TIMEOUT,
        client
            .get(format!("{endpoint}/models"))
            .bearer_auth(key)
            .send(),
    )
    .await?
    .map_err(|err| transport_error(err, "Could not connect"))?;
    let checked_resp = checked(resp).await?;
    let payload: Value = with_timeout(MODELS_TIMEOUT, checked_resp.json())
        .await?
        .map_err(|err| transport_error(err, "Could not parse the response"))?;
    let ids = payload
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| item.get("id").and_then(Value::as_str))
        .map(str::to_string)
        .collect();
    Ok(ids)
}

pub struct ChatRequest {
    pub key: String,
    pub endpoint: String,
    pub model: String,
    pub effort: String,
    pub max_tokens: u32,
    pub messages: Vec<Value>,
}

/// Streams one completion into `tx`, always ending with `Done` or `Failed`
/// unless the receiver is dropped first.
pub async fn stream_chat(
    client: reqwest::Client,
    request: ChatRequest,
    tx: UnboundedSender<Delta>,
) {
    match run_chat(&client, request, &tx).await {
        Ok(true) => {
            let _ = tx.send(Delta::Done);
        }
        Ok(false) => {}
        Err(message) => {
            let _ = tx.send(Delta::Failed(message));
        }
    }
}

/// Returns `Ok(false)` when streaming stopped early because the receiver is gone
/// or the API already reported a failure.
async fn run_chat(
    client: &reqwest::Client,
    request: ChatRequest,
    tx: &UnboundedSender<Delta>,
) -> Result<bool, String> {
    let payload = json!({
        "model": request.model,
        "messages": request.messages,
        "stream": true,
        "stream_options": { "include_usage": true },
        "reasoning_effort": request.effort,
        "max_tokens": clamped_max_output(&request.model, request.max_tokens),
    });
    let resp = with_timeout(
        STREAM_IDLE_TIMEOUT,
        client
            .post(format!("{}/chat/completions", request.endpoint))
            .bearer_auth(&request.key)
            .header("Accept", "text/event-stream")
            .json(&payload)
            .send(),
    )
    .await?
    .map_err(|err| transport_error(err, "Could not connect"))?;
    let resp = checked(resp).await?;

    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !content_type.contains("text/event-stream") {
        let payload: Value = with_timeout(STREAM_IDLE_TIMEOUT, resp.json())
            .await?
            .map_err(|err| transport_error(err, "Could not parse the response"))?;
        return Ok(forward(parse_chat_value(&payload, false), tx));
    }

    let mut stream = resp.bytes_stream();
    let mut raw = Vec::new();
    let mut last_usage: Option<UsageStats> = None;
    let mut saw_done = false;
    let mut saw_finish = false;
    while let Some(item) = with_timeout(STREAM_IDLE_TIMEOUT, stream.next()).await? {
        let chunk = item.map_err(|err| transport_error(err, "The stream was interrupted"))?;
        if push_sse_chunk(&mut raw, &chunk, SSE_LINE_MAX).is_err() {
            if !drain_sse_lines(
                &mut raw,
                &mut last_usage,
                &mut saw_done,
                &mut saw_finish,
                tx,
            ) {
                return Ok(false);
            }
            if let Some(stats) = last_usage.take() {
                if !forward(vec![Delta::Usage(stats)], tx) {
                    return Ok(false);
                }
            }
            return Err("The stream sent a line larger than 1 MiB without a newline.".to_string());
        }
        if !drain_sse_lines(
            &mut raw,
            &mut last_usage,
            &mut saw_done,
            &mut saw_finish,
            tx,
        ) {
            return Ok(false);
        }
    }
    if !take_sse_line(
        &String::from_utf8_lossy(&raw),
        &mut last_usage,
        &mut saw_done,
        &mut saw_finish,
        tx,
    ) {
        return Ok(false);
    }
    if !saw_done && !saw_finish && !forward(vec![Delta::Truncated], tx) {
        return Ok(false);
    }
    if let Some(stats) = last_usage {
        if !forward(vec![Delta::Usage(stats)], tx) {
            return Ok(false);
        }
    }
    Ok(true)
}

const SSE_LINE_MAX: usize = 1024 * 1024;

/// Appends `chunk` to the SSE buffer. Fails when a line would grow past `limit`
/// without a newline, so the caller can stop the stream.
fn push_sse_chunk(raw: &mut Vec<u8>, chunk: &[u8], limit: usize) -> Result<(), ()> {
    let mut pending = raw.iter().rev().take_while(|byte| **byte != b'\n').count();
    for &byte in chunk {
        if byte != b'\n' && pending >= limit {
            return Err(());
        }
        raw.push(byte);
        if byte == b'\n' {
            pending = 0;
        } else {
            pending += 1;
        }
    }
    Ok(())
}

fn drain_sse_lines(
    raw: &mut Vec<u8>,
    last_usage: &mut Option<UsageStats>,
    saw_done: &mut bool,
    saw_finish: &mut bool,
    tx: &UnboundedSender<Delta>,
) -> bool {
    while let Some(pos) = raw.iter().position(|byte| *byte == b'\n') {
        let line: Vec<u8> = raw.drain(..=pos).collect();
        if !take_sse_line(
            &String::from_utf8_lossy(&line),
            last_usage,
            saw_done,
            saw_finish,
            tx,
        ) {
            return false;
        }
    }
    true
}

fn take_sse_line(
    line_str: &str,
    last_usage: &mut Option<UsageStats>,
    saw_done: &mut bool,
    saw_finish: &mut bool,
    tx: &UnboundedSender<Delta>,
) -> bool {
    let (done, finish) = sse_line_status(line_str);
    *saw_done |= done;
    *saw_finish |= finish;
    let mut rest = Vec::new();
    for delta in parse_sse_line(line_str) {
        match delta {
            Delta::Usage(stats) => *last_usage = Some(stats),
            other => rest.push(other),
        }
    }
    forward(rest, tx)
}

fn sse_line_status(line: &str) -> (bool, bool) {
    let Some(rest) = line.trim().strip_prefix("data:") else {
        return (false, false);
    };
    let data = rest.trim();
    if data == "[DONE]" {
        return (true, false);
    }
    let Ok(value) = serde_json::from_str::<Value>(data) else {
        return (false, false);
    };
    let finish = value
        .get("choices")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|choice| {
            choice
                .get("finish_reason")
                .and_then(Value::as_str)
                .is_some_and(|reason| !reason.is_empty())
        });
    (false, finish)
}

/// Sends `deltas` and reports whether the stream should keep going.
fn forward(deltas: Vec<Delta>, tx: &UnboundedSender<Delta>) -> bool {
    for delta in deltas {
        let failed = matches!(delta, Delta::Failed(_));
        if tx.send(delta).is_err() || failed {
            return false;
        }
    }
    true
}

const NULL_STRIP_KEYS: &[&str] = &[
    "reasoning_effort",
    "max_tokens",
    "max_completion_tokens",
    "temperature",
    "top_p",
    "stop",
    "seed",
    "tools",
    "tool_choice",
    "response_format",
    "parallel_tool_calls",
    "user",
    "frequency_penalty",
    "presence_penalty",
    "logprobs",
    "top_logprobs",
    "stream_options",
];

/// Extracts the JSON payload from a single SSE `data:` line, skipping empty or `[DONE]` markers.
pub fn parse_sse_data(line: &str) -> Option<&str> {
    let data = line.trim().strip_prefix("data:")?.trim();
    if data.is_empty() || data == "[DONE]" {
        None
    } else {
        Some(data)
    }
}

/// Parses OpenAI/Fortytwo `usage` objects, supporting nested `prompt_tokens_details.cached_tokens`,
/// top-level `cached_tokens` as a fallback, and `server_tool_use.web_search_requests`.
pub fn parse_usage_value(usage: &Value) -> Option<UsageStats> {
    let prompt = usage.get("prompt_tokens").and_then(Value::as_u64)?;
    let completion = usage.get("completion_tokens").and_then(Value::as_u64)?;
    let cached = usage
        .get("prompt_tokens_details")
        .and_then(|details| details.get("cached_tokens"))
        .and_then(Value::as_u64)
        .or_else(|| usage.get("cached_tokens").and_then(Value::as_u64))
        .map(|count| count.min(u32::MAX as u64) as u32);
    let web_search_requests = usage
        .get("server_tool_use")
        .and_then(|tool_use| tool_use.get("web_search_requests"))
        .and_then(Value::as_u64)
        .map(|count| count.min(u32::MAX as u64) as u32);
    Some(UsageStats {
        prompt: prompt.min(u32::MAX as u64) as u32,
        completion: completion.min(u32::MAX as u64) as u32,
        cached,
        web_search_requests,
    })
}

/// Extracts non-empty reasoning text from either `reasoning` or `reasoning_content`.
pub fn parse_reasoning_delta(delta: &Value) -> Option<&str> {
    delta
        .get("reasoning")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .or_else(|| {
            delta
                .get("reasoning_content")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
        })
}

/// Normalizes an OpenAI-compatible chat request for Fortytwo without touching `messages`.
#[allow(dead_code)]
pub fn normalize_chat_request_body(body: &mut Value) {
    let Some(obj) = body.as_object_mut() else {
        return;
    };
    if let Some(reasoning) = obj.remove("reasoning") {
        let effort = reasoning
            .as_object()
            .and_then(|map| map.get("effort"))
            .and_then(Value::as_str)
            .map(str::to_string);
        if let Some(effort) = effort {
            let needs_effort = obj.get("reasoning_effort").is_none_or(Value::is_null);
            if needs_effort {
                obj.insert("reasoning_effort".to_string(), Value::String(effort));
            }
        }
    }
    for key in NULL_STRIP_KEYS {
        if obj.get(*key).is_some_and(Value::is_null) {
            obj.remove(*key);
        }
    }
}

fn parse_sse_line(line: &str) -> Vec<Delta> {
    let Some(data) = parse_sse_data(line) else {
        return Vec::new();
    };
    let value: Value = match serde_json::from_str(data) {
        Ok(value) => value,
        Err(_) => {
            if data.starts_with('{') {
                return vec![Delta::Failed(
                    "The stream returned invalid data.".to_string(),
                )];
            }
            return Vec::new();
        }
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
    if let Some(stats) = value.get("usage").and_then(parse_usage_value) {
        out.push(Delta::Usage(stats));
    }
    if let Some(choices) = value.get("choices").and_then(|v| v.as_array()) {
        let mut truncated = false;
        for choice in choices {
            if choice.get("finish_reason").and_then(Value::as_str) == Some("length") {
                truncated = true;
            }
            let delta = if streaming {
                choice.get("delta")
            } else {
                choice.get("message")
            };
            let Some(delta) = delta else {
                continue;
            };
            if let Some(reasoning) = parse_reasoning_delta(delta) {
                out.push(Delta::Reasoning(reasoning.to_string()));
            }
            if let Some(content) = delta.get("content") {
                let content = content_text(content);
                if !content.is_empty() {
                    out.push(Delta::Content(content));
                }
            }
        }
        if truncated {
            out.push(Delta::Truncated);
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
        let request_id = value
            .get("request_id")
            .and_then(Value::as_str)
            .or_else(|| error.get("request_id").and_then(Value::as_str))
            .map(str::trim)
            .filter(|id| !id.is_empty());
        let with_id = |text: String| match request_id {
            Some(id) => format!("{text} [{id}]"),
            None => text,
        };

        if let Some(c) = code {
            if c == "context_length_exceeded" {
                let text = match message {
                    Some(msg) => format!("Maximum context length exceeded. ({msg})"),
                    None => "Maximum context length exceeded.".to_string(),
                };
                return with_id(text);
            }
            let explanation = match c {
                "invalid_request" => "Invalid request.",
                "unsupported_content_type" => "Unsupported content type.",
                "zdr_storage_not_supported" => {
                    "Server-side storage is not supported (zero data retention)."
                }
                "invalid_api_key" => "The API key is invalid, expired, or disabled.",
                "payment_hold" => "Credits are on hold after a payment dispute.",
                "insufficient_quota" => "Credit balance depleted.",
                "account_spend_limit_reached" => "Monthly account limit reached.",
                "account_suspended" => "The account is suspended.",
                "account_restricted" => "The account is restricted.",
                "web_search_disabled" => "Web search is disabled for this API key or account.",
                "billing_limit_exceeded" => "API key spending limit exceeded.",
                "rate_limit_exceeded" => "Per-minute or per-hour request limit reached.",
                "concurrency_limit_exceeded" => "Too many concurrent requests.",
                "token_quota_exceeded" => "Free-model token quota exceeded. Try again later.",
                "capacity_exhausted" => "Server capacity is temporarily exhausted.",
                "model_not_found" => "Model not found or unavailable.",
                "request_timeout" => "The request body timed out.",
                "request_too_large" => "The request or image exceeds the size limit.",
                "upstream_timeout" => "The upstream server timed out.",
                "upstream_error" => "Internal server error during generation.",
                "admission_unavailable" | "server_draining" => {
                    "The service is temporarily unavailable. Please try again."
                }
                _ => "",
            };
            if !explanation.is_empty() {
                let text = match message {
                    Some(msg) => format!("{explanation} ({msg})"),
                    None => explanation.to_string(),
                };
                return with_id(text);
            }
        }

        if let Some(msg) = message {
            return with_id(msg.to_string());
        }
    }

    match status.as_u16() {
        400 => "Invalid request.".into(),
        401 => "The API key was rejected or is invalid.".into(),
        402 => "Insufficient credits.".into(),
        403 => "Access denied.".into(),
        404 => "Model or endpoint not found.".into(),
        408 => "The request timed out.".into(),
        413 => "The request or image exceeds the size limit.".into(),
        415 => "Unsupported content type.".into(),
        429 => "Too many requests. Try again shortly.".into(),
        500..=599 => "Fortytwo Network service error.".into(),
        _ => format!("HTTP error {}.", status.as_u16()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::types::ModelOverride;
    use std::collections::BTreeMap;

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
    fn parses_sse_finish_reason_length() {
        let truncated_empty = r#"data: {"choices":[{"delta":{},"finish_reason":"length"}]}"#;
        assert_eq!(parse_sse_line(truncated_empty), vec![Delta::Truncated]);

        let truncated_with_reasoning = r#"data: {"choices":[{"delta":{"reasoning":"still thinking"},"finish_reason":"length"}]}"#;
        assert_eq!(
            parse_sse_line(truncated_with_reasoning),
            vec![
                Delta::Reasoning("still thinking".to_string()),
                Delta::Truncated
            ]
        );

        let stopped = r#"data: {"choices":[{"delta":{},"finish_reason":"stop"}]}"#;
        assert!(parse_sse_line(stopped).is_empty());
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
                web_search_requests: None,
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
                web_search_requests: None,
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
            http_error(reqwest::StatusCode::BAD_REQUEST, ""),
            "Invalid request."
        );
        assert_eq!(
            http_error(reqwest::StatusCode::UNAUTHORIZED, ""),
            "The API key was rejected or is invalid."
        );
        assert_eq!(
            http_error(reqwest::StatusCode::FORBIDDEN, ""),
            "Access denied."
        );
        assert_eq!(
            http_error(reqwest::StatusCode::REQUEST_TIMEOUT, ""),
            "The request timed out."
        );
        assert_eq!(
            http_error(reqwest::StatusCode::PAYLOAD_TOO_LARGE, ""),
            "The request or image exceeds the size limit."
        );
        assert_eq!(
            http_error(reqwest::StatusCode::UNSUPPORTED_MEDIA_TYPE, ""),
            "Unsupported content type."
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
    fn maps_fortytwo_error_codes_and_request_id() {
        let body =
            r#"{"error":{"code":"web_search_disabled","message":"off"},"request_id":"req_abc"}"#;
        let text = http_error(reqwest::StatusCode::FORBIDDEN, body);
        assert!(text.contains("Web search is disabled"));
        assert!(text.contains("[req_abc]"));

        let zdr = r#"{"error":{"code":"zdr_storage_not_supported","message":"no store"}}"#;
        assert!(http_error(reqwest::StatusCode::BAD_REQUEST, zdr).contains("zero data retention"));

        let hold = r#"{"error":{"code":"payment_hold"}}"#;
        assert!(http_error(reqwest::StatusCode::PAYMENT_REQUIRED, hold).contains("on hold"));

        let quota = r#"{"error":{"code":"token_quota_exceeded"}}"#;
        assert!(http_error(reqwest::StatusCode::TOO_MANY_REQUESTS, quota).contains("token quota"));
    }

    #[test]
    fn names_the_published_context_window() {
        let body = r#"{"error":{"code":"context_length_exceeded","message":"too long"}}"#;
        let text = http_error(reqwest::StatusCode::BAD_REQUEST, body);
        assert!(text.contains("Maximum context length exceeded"));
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
        assert_ne!(
            messages.get(1).and_then(|m| m["role"].as_str()),
            Some("assistant")
        );
    }

    #[test]
    fn trim_drops_user_and_assistant_pairs() {
        let mut messages = vec![
            json!({"role": "system", "content": "s"}),
            json!({"role": "user", "content": "aaaa"}),
            json!({"role": "assistant", "content": "bbbb"}),
            json!({"role": "user", "content": "cccc"}),
        ];
        let removed = trim_chat_messages(&mut messages, 3);
        assert!(removed >= 2);
        assert_eq!(messages[0]["role"], "system");
        assert_eq!(messages.last().unwrap()["content"], "cccc");
        assert!(messages.iter().all(|m| m["role"] != "assistant"));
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

    #[test]
    fn published_rates_match_the_fortytwo_catalog() {
        assert_eq!(
            rates_for("deepseek/deepseek-v4.1-flash-1214"),
            DEEPSEEK_RATES
        );
        assert_eq!(
            rates_for("deepseek/deepseek-v4.1-flash-1017"),
            DEEPSEEK_RATES
        );
        assert!(rates_are_known("deepseek/deepseek-v4.1-flash-1214"));
        assert!(rates_are_known("fortytwo/laser-blue"));
        assert_eq!(rates_for("fortytwo/laser-blue"), LASER_BLUE_RATES);
        assert!(rates_for("fortytwo/laser-blue").promotional);
        assert_eq!(context_window_for("fortytwo/laser-blue"), 1_048_576);
        assert_eq!(max_output_for("fortytwo/laser-blue"), 262_144);
        assert_eq!(max_output_for("deepseek/deepseek-v4.1-flash-1214"), 262_144);
        assert_eq!(rates_for("qwen/qwen4-35b-a3b"), QWEN_RATES);
        assert_eq!(rates_for("qwen/qwen3.8-27b"), QWEN_RATES);
        assert_eq!(rates_for("qwen/qwen4-35b-a3b:free"), FREE_RATES);
        assert_eq!(rates_for("nvidia/nemotron-3.5-super-vl"), NEMOTRON_RATES);
        assert_eq!(rates_for("nvidia/nemotron-3.5-super-vl:free"), FREE_RATES);
        assert_eq!(rates_for("anything:free"), FREE_RATES);
        assert_eq!(rates_for("anything:FREE"), FREE_RATES);
        assert_eq!(rates_for("  custom/model:Free  "), FREE_RATES);
        assert!(is_free_model("anything:free"));
        assert!(is_free_model("anything:FREE"));
        assert!(is_free_model("  custom/model:Free  "));
        assert!(!is_free_model("free/model-v1"));
        assert_eq!(rates_for("unknown-paid"), QWEN_RATES);
        assert!(!rates_are_known("unknown-paid"));
        assert!(rates_are_known("qwen/qwen4-35b-a3b"));
        assert!(rates_are_known("qwen/qwen3.8-27b"));
        assert!(rates_are_known("custom/anything:free"));
        assert!(!rates_for("deepseek/deepseek-v4.1-flash-1017").promotional);
        assert!(rates_for("qwen/qwen4-35b-a3b").promotional);
        assert!(rates_for("qwen/qwen3.8-27b").promotional);
        assert!(!rates_for("nvidia/nemotron-3.5-super-vl").promotional);
        assert_eq!(format_per_million(0.425), "$0.425");
        assert_eq!(format_per_million(0.30), "$0.3");
        assert_eq!(format_per_million(0.014), "$0.014");
        assert_eq!(format_per_million(1.20), "$1.2");
        assert_eq!(format_per_million(0.15), "$0.15");
        assert_eq!(format_per_million(0.017), "$0.017");
        assert_eq!(format_per_million(0.0), "$0");
        let qwen_note = rates_note("qwen/qwen4-35b-a3b").unwrap_or_default();
        assert!(qwen_note.contains("80% off"));
        assert!(qwen_note.contains("$0.06"));
        let laser_note = rates_note("fortytwo/laser-blue").unwrap_or_default();
        assert!(laser_note.contains("50% off"));
        assert!(laser_note.contains("$0.225"));
        assert!(rates_note("qwen/qwen4-35b-a3b:free")
            .unwrap_or_default()
            .contains("free"));
        assert!(rates_note("custom/anything:free")
            .unwrap_or_default()
            .contains("free"));
        assert!(rates_note("deepseek/deepseek-v4.1-flash-1214").is_none());
        assert!(rates_note("deepseek/deepseek-v4.1-flash-1017").is_none());
        assert!(rates_note("nvidia/nemotron-3.5-super-vl").is_none());
        assert!(rates_note("unknown-paid").is_none());
        assert_eq!(
            context_window_for("deepseek/deepseek-v4.1-flash-1017"),
            1_048_576
        );
        assert_eq!(
            context_window_for("deepseek/deepseek-v4.1-flash-1017:free"),
            1_048_576
        );
        assert_eq!(context_window_for("qwen/qwen4-35b-a3b"), 1_048_576);
        assert_eq!(context_window_for("qwen/qwen4-35b-a3b:FREE"), 1_048_576);
        assert_eq!(context_window_for("qwen/qwen3.8-27b"), 1_048_576);
        assert_eq!(context_window_for("nvidia/nemotron-3.5-super-vl"), 262_144);
        assert_eq!(max_output_for("qwen/qwen4-35b-a3b"), 131_072);
        assert_eq!(max_output_for("deepseek/deepseek-v4.1-flash-1017"), 262_144);
        assert_eq!(max_output_for("nvidia/nemotron-3.5-super-vl"), 235_929);
        assert_eq!(
            prompt_budget("deepseek/deepseek-v4.1-flash-1017", 2_048),
            1_048_576 - 2_048
        );
        assert_eq!(
            prompt_budget("qwen/qwen4-35b-a3b", 2_048),
            1_048_576 - 2_048
        );
    }

    #[test]
    fn prompt_budget_uses_override_context() {
        let mut overrides = BTreeMap::new();
        overrides.insert(
            "custom/model".to_string(),
            ModelOverride {
                context: Some(1000),
                input: None,
                cached: None,
                output: None,
            },
        );
        let reserved = 128u32;
        assert_eq!(
            prompt_budget_with_overrides("custom/model", reserved, &overrides),
            1000 - reserved
        );
        assert_eq!(
            prompt_budget("qwen/qwen3.8-27b", 2_048),
            prompt_budget_with_overrides("qwen/qwen3.8-27b", 2_048, &BTreeMap::new())
        );
    }

    #[test]
    fn push_sse_chunk_stops_when_a_line_exceeds_the_limit() {
        let mut raw = Vec::new();
        assert!(push_sse_chunk(&mut raw, b"ok\n", 4).is_ok());
        assert!(push_sse_chunk(&mut raw, b"1234", 4).is_ok());
        assert!(push_sse_chunk(&mut raw, b"5", 4).is_err());
        assert!(raw.ends_with(b"1234"));
        assert!(!raw.windows(5).any(|window| window == b"12345"));
    }

    #[test]
    fn parses_usage_details_and_fallback() {
        let with_search = parse_usage_value(&json!({
            "prompt_tokens": 100,
            "completion_tokens": 25,
            "prompt_tokens_details": { "cached_tokens": 60 },
            "cached_tokens": 10,
            "server_tool_use": { "web_search_requests": 2 }
        }))
        .unwrap();
        assert_eq!(
            with_search,
            UsageStats {
                prompt: 100,
                completion: 25,
                cached: Some(60),
                web_search_requests: Some(2),
            }
        );
        let expected_cost = DEEPSEEK_RATES.cost(100, 25, 60) + 2.0 * WEB_SEARCH_COST_PER_REQUEST;
        assert!((with_search.cost(DEEPSEEK_RATES) - expected_cost).abs() < 1e-12);
        assert_eq!(
            parse_usage_value(&json!({
                "prompt_tokens": 50,
                "completion_tokens": 12,
                "cached_tokens": 30
            })),
            Some(UsageStats {
                prompt: 50,
                completion: 12,
                cached: Some(30),
                web_search_requests: None,
            })
        );
        assert_eq!(parse_usage_value(&json!({ "prompt_tokens": 10 })), None);
    }

    #[test]
    fn parses_reasoning_delta_variants() {
        assert_eq!(
            parse_reasoning_delta(&json!({ "reasoning": "step 1" })),
            Some("step 1")
        );
        assert_eq!(
            parse_reasoning_delta(&json!({ "reasoning_content": "step 2" })),
            Some("step 2")
        );
        assert_eq!(parse_reasoning_delta(&json!({ "reasoning": "" })), None);
    }

    #[test]
    fn normalizes_chat_request_body_without_touching_messages() {
        let messages = json!([
            { "role": "system", "content": "sys" },
            { "role": "user", "content": "prefix" }
        ]);
        let mut body = json!({
            "model": "qwen/qwen3.8-27b",
            "reasoning": { "effort": "medium" },
            "temperature": null,
            "tools": null,
            "messages": messages.clone()
        });
        normalize_chat_request_body(&mut body);
        assert_eq!(body.get("reasoning"), None);
        assert_eq!(body.get("reasoning_effort"), Some(&json!("medium")));
        assert_eq!(body.get("temperature"), None);
        assert_eq!(body.get("tools"), None);
        assert_eq!(body.get("messages"), Some(&messages));

        let mut existing = json!({
            "reasoning": { "effort": "low" },
            "reasoning_effort": "high",
            "reasoning_extra": null,
            "max_tokens": null
        });
        normalize_chat_request_body(&mut existing);
        assert_eq!(existing.get("reasoning"), None);
        assert_eq!(existing.get("reasoning_effort"), Some(&json!("high")));
        assert_eq!(existing.get("max_tokens"), None);
        assert_eq!(existing.get("reasoning_extra"), Some(&Value::Null));

        let mut effortless = json!({
            "reasoning": { "enabled": true },
            "messages": messages
        });
        normalize_chat_request_body(&mut effortless);
        assert_eq!(effortless.get("reasoning"), None);
        assert_eq!(effortless.get("reasoning_effort"), None);
    }

    #[test]
    fn resolves_model_overrides_over_catalog_defaults() {
        let settings = json!({
            "model_overrides": {
                "qwen/qwen3.8-27b": {
                    "context": 131072,
                    "input": 0.50,
                    "output": 2.00
                },
                "custom/partner-model": {
                    "context": 524288,
                    "input": 0.10,
                    "cached": 0.02,
                    "output": 0.40
                },
                "paid-override-attempt:free": {
                    "context": 524288,
                    "input": 9.99,
                    "cached": 5.55,
                    "output": 19.99
                }
            }
        });
        let overrides = parse_model_overrides(&settings);
        let qwen = rates_for_with_overrides("qwen/qwen3.8-27b", &overrides);
        assert_eq!(qwen.input, 0.50);
        assert_eq!(qwen.cached, QWEN_RATES.cached);
        assert_eq!(qwen.output, 2.00);
        assert!(!qwen.promotional);
        assert_eq!(
            context_window_for_with_overrides("qwen/qwen3.8-27b", &overrides),
            131_072
        );

        let custom = rates_for_with_overrides("custom/partner-model", &overrides);
        assert_eq!(custom.input, 0.10);
        assert_eq!(custom.cached, 0.02);
        assert_eq!(custom.output, 0.40);
        assert_eq!(
            context_window_for_with_overrides("custom/partner-model", &overrides),
            524_288
        );
        assert_eq!(
            rates_for_with_overrides("other-paid", &overrides),
            QWEN_RATES
        );
        assert_eq!(
            rates_for_with_overrides("other:free", &overrides),
            FREE_RATES
        );
        assert_eq!(
            rates_for_with_overrides("paid-override-attempt:free", &overrides),
            FREE_RATES
        );
        assert_eq!(
            context_window_for_with_overrides("paid-override-attempt:free", &overrides),
            524_288
        );
    }
}
