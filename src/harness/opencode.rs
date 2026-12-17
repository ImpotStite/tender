use std::collections::{HashMap, HashSet};
use std::time::Duration;

use futures_util::StreamExt;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedSender;

use crate::api::parse_sse_data;
use crate::harness::types::wire::{
    WireApiError, WireEvent, WireMessageEnvelope, WirePart, WireSession, WireSessionStatus,
    WireSnapshotFileDiff,
};
use crate::harness::types::{
    AgentEvent, AgentMessage, AgentRole, AgentSessionSummary, FileDiff, HarnessClient,
    HarnessFuture, PermissionDecision, PromptRequest, SubagentItem, ToolCallItem, ToolCallStatus,
};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const RECONNECT_MAX_MS: u64 = 4_000;
const SSE_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const SSE_IDLE_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Debug)]
pub struct OpenCodeClient {
    base_url: String,
    client: reqwest::Client,
    auth_header: Option<String>,
}

impl OpenCodeClient {
    pub fn new(base_url: impl Into<String>, client: reqwest::Client) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            client,
            auth_header: None,
        }
    }

    pub fn set_server_auth(&mut self, username: &str, password: &str) {
        let token = encode_base64(format!("{username}:{password}").as_bytes());
        self.auth_header = Some(format!("Basic {token}"));
    }

    pub fn with_server_auth(
        base_url: impl Into<String>,
        client: reqwest::Client,
        username: &str,
        password: &str,
    ) -> Self {
        let mut this = Self::new(base_url, client);
        this.set_server_auth(username, password);
        this
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn http_client(&self) -> &reqwest::Client {
        &self.client
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }

    fn request(&self, method: reqwest::Method, url: String) -> reqwest::RequestBuilder {
        let mut builder = self.client.request(method, url);
        if let Some(header) = &self.auth_header {
            builder = builder.header(reqwest::header::AUTHORIZATION, header);
        }
        builder
    }

    async fn send_json<T: DeserializeOwned>(
        &self,
        builder: reqwest::RequestBuilder,
    ) -> Result<T, String> {
        let resp = tokio::time::timeout(REQUEST_TIMEOUT, builder.send())
            .await
            .map_err(|_| "OpenCode server request timed out.".to_string())?
            .map_err(|err| format!("OpenCode server connection failed: {err}"))?;
        let resp = check_response(resp).await?;
        tokio::time::timeout(REQUEST_TIMEOUT, resp.json::<T>())
            .await
            .map_err(|_| "OpenCode server response timed out.".to_string())?
            .map_err(|err| format!("Could not decode OpenCode JSON: {err}"))
    }

    async fn send_empty(&self, builder: reqwest::RequestBuilder) -> Result<(), String> {
        let resp = tokio::time::timeout(REQUEST_TIMEOUT, builder.send())
            .await
            .map_err(|_| "OpenCode server request timed out.".to_string())?
            .map_err(|err| format!("OpenCode server connection failed: {err}"))?;
        check_response(resp).await?;
        Ok(())
    }
}

fn decode_list<T: DeserializeOwned>(value: Value) -> Result<Vec<T>, String> {
    let items = value.get("data").cloned().unwrap_or(value);
    serde_json::from_value(items).map_err(|err| format!("Could not decode OpenCode JSON: {err}"))
}

fn decode_messages(session_id: &str, value: Value) -> Result<Vec<AgentMessage>, String> {
    let items = value.get("data").cloned().unwrap_or(value);
    if let Ok(envelopes) = serde_json::from_value::<Vec<WireMessageEnvelope>>(items.clone()) {
        return Ok(envelopes
            .into_iter()
            .map(WireMessageEnvelope::into_domain)
            .collect());
    }
    let Some(list) = items.as_array() else {
        return Err("Could not decode OpenCode messages.".to_string());
    };
    Ok(list
        .iter()
        .filter_map(|item| v2_message(session_id, item))
        .collect())
}

fn v2_message(session_id: &str, item: &Value) -> Option<AgentMessage> {
    let kind = item.get("type").and_then(Value::as_str)?;
    let id = item.get("id").and_then(Value::as_str)?.to_string();
    let created_ms = item
        .get("time")
        .and_then(|time| time.get("created"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    match kind {
        "user" | "synthetic" | "system" => Some(AgentMessage {
            id,
            session_id: session_id.to_string(),
            role: AgentRole::User,
            text: item
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            reasoning: String::new(),
            tools: Vec::new(),
            subagents: Vec::new(),
            created_ms,
            completed_ms: None,
            tokens_in: 0,
            tokens_out: 0,
            tokens_cached: 0,
            cost: 0.0,
        }),
        "assistant" => {
            let mut text = String::new();
            let mut reasoning = String::new();
            let mut tools = Vec::new();
            if let Some(parts) = item.get("content").and_then(Value::as_array) {
                for part in parts {
                    match part.get("type").and_then(Value::as_str) {
                        Some("text") => {
                            if !text.is_empty() {
                                text.push('\n');
                            }
                            text.push_str(part.get("text").and_then(Value::as_str).unwrap_or(""));
                        }
                        Some("reasoning") => {
                            if !reasoning.is_empty() {
                                reasoning.push('\n');
                            }
                            reasoning
                                .push_str(part.get("text").and_then(Value::as_str).unwrap_or(""));
                        }
                        Some("tool") => {
                            let status = part
                                .pointer("/state/status")
                                .and_then(Value::as_str)
                                .unwrap_or("running");
                            tools.push(ToolCallItem {
                                id: part
                                    .get("id")
                                    .and_then(Value::as_str)
                                    .unwrap_or("tool")
                                    .to_string(),
                                message_id: id.clone(),
                                tool: part
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .unwrap_or("tool")
                                    .to_string(),
                                title: None,
                                status: match status {
                                    "completed" => ToolCallStatus::Completed,
                                    "error" => ToolCallStatus::Error,
                                    _ => ToolCallStatus::Running,
                                },
                                input_summary: String::new(),
                                input_detail: String::new(),
                                output: None,
                                diff: None,
                                error: part
                                    .pointer("/state/error/message")
                                    .and_then(Value::as_str)
                                    .map(str::to_string),
                                started_ms: None,
                                ended_ms: None,
                            });
                        }
                        _ => {}
                    }
                }
            }
            Some(AgentMessage {
                id,
                session_id: session_id.to_string(),
                role: AgentRole::Assistant,
                text,
                reasoning,
                tools,
                subagents: Vec::new(),
                created_ms,
                completed_ms: item
                    .get("time")
                    .and_then(|time| time.get("completed"))
                    .and_then(Value::as_u64),
                tokens_in: 0,
                tokens_out: 0,
                tokens_cached: 0,
                cost: item.get("cost").and_then(Value::as_f64).unwrap_or(0.0),
            })
        }
        _ => None,
    }
}

pub(crate) fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    let mut index = 0;
    while index + 3 <= input.len() {
        let n = (u32::from(input[index]) << 16)
            | (u32::from(input[index + 1]) << 8)
            | u32::from(input[index + 2]);
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(TABLE[((n >> 6) & 63) as usize] as char);
        out.push(TABLE[(n & 63) as usize] as char);
        index += 3;
    }
    let rest = input.len() - index;
    if rest == 1 {
        let n = u32::from(input[index]) << 16;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push('=');
        out.push('=');
    } else if rest == 2 {
        let n = (u32::from(input[index]) << 16) | (u32::from(input[index + 1]) << 8);
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(TABLE[((n >> 6) & 63) as usize] as char);
        out.push('=');
    }
    out
}

async fn check_response(resp: reqwest::Response) -> Result<reqwest::Response, String> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let body = tokio::time::timeout(REQUEST_TIMEOUT, resp.bytes())
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default();
    if let Ok(err) = serde_json::from_slice::<WireApiError>(&body) {
        if !err.data.message.trim().is_empty() {
            return Err(format!("{}: {}", err.name, err.data.message.trim()));
        }
        return Err(err.name);
    }
    let text = String::from_utf8_lossy(&body).trim().to_string();
    if text.is_empty() {
        Err(format!("OpenCode HTTP error {}", status.as_u16()))
    } else {
        Err(format!("OpenCode HTTP {}: {text}", status.as_u16()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PartKind {
    Text,
    Reasoning,
}

#[derive(Default)]
struct SseTracker {
    msg_roles: HashMap<String, AgentRole>,
    part_kinds: HashMap<String, PartKind>,
    part_streamed_bytes: HashMap<String, usize>,
    idle_sessions: HashSet<String>,
    emitted_errors: HashSet<(String, String)>,
}

impl SseTracker {
    fn bound_caches(&mut self) {
        if self.msg_roles.len() > 2_000 {
            self.msg_roles.clear();
        }
        if self.part_streamed_bytes.len() > 2_000 || self.part_kinds.len() > 2_000 {
            self.part_streamed_bytes.clear();
            self.part_kinds.clear();
        }
        if self.emitted_errors.len() > 512 {
            self.emitted_errors.clear();
        }
        if self.idle_sessions.len() > 256 {
            self.idle_sessions.clear();
        }
    }

    fn map_event(&mut self, wire: WireEvent) -> Vec<AgentEvent> {
        self.bound_caches();
        match wire {
            WireEvent::ServerConnected => vec![AgentEvent::Connected],
            WireEvent::ServerHeartbeat | WireEvent::Ignored { .. } => Vec::new(),
            WireEvent::SessionCreated(ev) => {
                vec![AgentEvent::SessionCreated(ev.info.into_summary())]
            }
            WireEvent::SessionUpdated(ev) => {
                vec![AgentEvent::SessionUpdated(ev.info.into_summary())]
            }
            WireEvent::SessionDeleted(ev) => {
                self.idle_sessions.remove(&ev.session_id);
                vec![AgentEvent::SessionDeleted {
                    session_id: ev.session_id,
                }]
            }
            WireEvent::SessionStatus(ev) => match ev.status {
                WireSessionStatus::Busy => {
                    self.idle_sessions.remove(&ev.session_id);
                    vec![AgentEvent::SessionBusy {
                        session_id: ev.session_id,
                    }]
                }
                WireSessionStatus::Idle => {
                    if self.idle_sessions.insert(ev.session_id.clone()) {
                        vec![AgentEvent::SessionIdle {
                            session_id: ev.session_id,
                        }]
                    } else {
                        Vec::new()
                    }
                }
                WireSessionStatus::Retry { attempt, message } => {
                    self.idle_sessions.remove(&ev.session_id);
                    vec![AgentEvent::Error {
                        session_id: Some(ev.session_id),
                        message: format!("Retrying (attempt {attempt}): {message}"),
                    }]
                }
            },
            WireEvent::SessionIdle(ev) => {
                if self.idle_sessions.insert(ev.session_id.clone()) {
                    vec![AgentEvent::SessionIdle {
                        session_id: ev.session_id,
                    }]
                } else {
                    Vec::new()
                }
            }
            WireEvent::SessionCompacted(ev) => vec![AgentEvent::SessionCompacted {
                session_id: ev.session_id,
            }],
            WireEvent::SessionDiff(ev) => vec![AgentEvent::SessionDiff {
                session_id: ev.session_id,
                diffs: ev.diff.into_iter().map(|d| d.into_domain()).collect(),
            }],
            WireEvent::SessionError(ev) => {
                let is_abort = ev
                    .error
                    .as_ref()
                    .is_some_and(|e| e.name == "MessageAbortedError");
                if is_abort {
                    return Vec::new();
                }
                let message = ev
                    .error
                    .map(|e| {
                        if e.data.message.trim().is_empty() {
                            e.name
                        } else {
                            e.data.message
                        }
                    })
                    .unwrap_or_else(|| "OpenCode session error.".to_string());
                vec![AgentEvent::Error {
                    session_id: ev.session_id,
                    message,
                }]
            }
            WireEvent::MessageUpdated(ev) => {
                match ev.info {
                    crate::harness::types::wire::WireMessageInfo::User { id, .. } => {
                        self.msg_roles.insert(id, AgentRole::User);
                    }
                    crate::harness::types::wire::WireMessageInfo::Assistant {
                        id,
                        session_id,
                        error: Some(err),
                        ..
                    } => {
                        self.msg_roles.insert(id.clone(), AgentRole::Assistant);
                        if err.name == "MessageAbortedError" {
                            return Vec::new();
                        }
                        if !self.emitted_errors.insert((id, err.name.clone())) {
                            return Vec::new();
                        }
                        let msg = if err.data.message.trim().is_empty() {
                            err.name
                        } else {
                            err.data.message
                        };
                        return vec![AgentEvent::Error {
                            session_id: Some(session_id),
                            message: msg,
                        }];
                    }
                    crate::harness::types::wire::WireMessageInfo::Assistant { id, .. } => {
                        self.msg_roles.insert(id, AgentRole::Assistant);
                    }
                }
                Vec::new()
            }
            WireEvent::MessagePartUpdated(ev) => self.map_part_updated(ev.session_id, ev.part),
            WireEvent::MessagePartDelta(ev) => {
                if ev.delta.is_empty()
                    || self.msg_roles.get(&ev.message_id) == Some(&AgentRole::User)
                {
                    return Vec::new();
                }
                self.idle_sessions.remove(&ev.session_id);
                let kind = if ev.field == "reasoning" {
                    PartKind::Reasoning
                } else if ev.field == "text" {
                    self.part_kinds
                        .get(&ev.part_id)
                        .copied()
                        .unwrap_or(PartKind::Text)
                } else {
                    return Vec::new();
                };
                let streamed = self
                    .part_streamed_bytes
                    .entry(ev.part_id.clone())
                    .or_insert(0);
                *streamed += ev.delta.len();
                match kind {
                    PartKind::Text => vec![AgentEvent::TextDelta {
                        session_id: ev.session_id,
                        message_id: ev.message_id,
                        part_id: ev.part_id,
                        delta: ev.delta,
                    }],
                    PartKind::Reasoning => vec![AgentEvent::ReasoningDelta {
                        session_id: ev.session_id,
                        message_id: ev.message_id,
                        part_id: ev.part_id,
                        delta: ev.delta,
                    }],
                }
            }
            WireEvent::PermissionAsked(req) => vec![AgentEvent::PermissionAsked(req.into_domain())],
            WireEvent::PermissionReplied(ev) => vec![AgentEvent::PermissionResolved {
                session_id: ev.session_id,
                request_id: ev.request_id,
                decision: ev.reply,
            }],
            WireEvent::QuestionAsked(req) => vec![AgentEvent::QuestionAsked(req.into_domain())],
            WireEvent::QuestionReplied(ev) | WireEvent::QuestionRejected(ev) => {
                vec![AgentEvent::QuestionResolved {
                    session_id: ev.session_id,
                    request_id: ev.request_id,
                }]
            }
        }
    }

    fn map_part_updated(&mut self, session_id: String, part: WirePart) -> Vec<AgentEvent> {
        match &part {
            WirePart::Text {
                id,
                message_id,
                text,
                ignored,
                ..
            } => {
                self.part_kinds.insert(id.clone(), PartKind::Text);
                if *ignored || self.msg_roles.get(message_id) == Some(&AgentRole::User) {
                    return Vec::new();
                }
                self.idle_sessions.remove(&session_id);
                let prev = self.part_streamed_bytes.get(id).copied().unwrap_or(0);
                let mut start = prev.min(text.len());
                while start < text.len() && !text.is_char_boundary(start) {
                    start += 1;
                }
                if text.len() > start {
                    let tail = text[start..].to_string();
                    self.part_streamed_bytes.insert(id.clone(), text.len());
                    if !tail.is_empty() {
                        return vec![AgentEvent::TextDelta {
                            session_id,
                            message_id: message_id.clone(),
                            part_id: id.clone(),
                            delta: tail,
                        }];
                    }
                }
                Vec::new()
            }
            WirePart::Reasoning {
                id,
                message_id,
                text,
                ..
            } => {
                self.part_kinds.insert(id.clone(), PartKind::Reasoning);
                if self.msg_roles.get(message_id) == Some(&AgentRole::User) {
                    return Vec::new();
                }
                self.idle_sessions.remove(&session_id);
                let prev = self.part_streamed_bytes.get(id).copied().unwrap_or(0);
                let mut start = prev.min(text.len());
                while start < text.len() && !text.is_char_boundary(start) {
                    start += 1;
                }
                if text.len() > start {
                    let tail = text[start..].to_string();
                    self.part_streamed_bytes.insert(id.clone(), text.len());
                    if !tail.is_empty() {
                        return vec![AgentEvent::ReasoningDelta {
                            session_id,
                            message_id: message_id.clone(),
                            part_id: id.clone(),
                            delta: tail,
                        }];
                    }
                }
                Vec::new()
            }
            WirePart::Tool { .. } => {
                self.idle_sessions.remove(&session_id);
                if let Some(tool) = part.to_tool_call() {
                    return vec![AgentEvent::ToolUpdated { session_id, tool }];
                }
                Vec::new()
            }
            WirePart::Subtask {
                id,
                description,
                agent,
                ..
            } => {
                self.idle_sessions.remove(&session_id);
                vec![AgentEvent::SubagentUpdated {
                    session_id,
                    subagent: SubagentItem {
                        id: id.clone(),
                        agent: agent.clone(),
                        description: description.clone(),
                        status: ToolCallStatus::Running,
                    },
                }]
            }
            WirePart::StepFinish {
                message_id,
                reason,
                cost,
                tokens,
                ..
            } => {
                self.idle_sessions.remove(&session_id);
                let t = tokens.clone().unwrap_or_default();
                let total_in = t
                    .input
                    .saturating_add(t.cache.read)
                    .saturating_add(t.cache.write);
                vec![AgentEvent::StepFinished {
                    session_id,
                    message_id: message_id.clone(),
                    reason: reason.clone(),
                    tokens_in: total_in.min(u64::from(u32::MAX)) as u32,
                    tokens_out: t.output.min(u64::from(u32::MAX)) as u32,
                    tokens_cached: t.cache.read.min(u64::from(u32::MAX)) as u32,
                    cost: *cost,
                }]
            }
            WirePart::Compaction { .. } => {
                self.idle_sessions.remove(&session_id);
                vec![AgentEvent::SessionCompacting { session_id }]
            }
            WirePart::StepStart { .. } | WirePart::Patch { .. } | WirePart::Unknown => Vec::new(),
        }
    }
}

fn form_answer(answers: &[Vec<String>]) -> Value {
    let mut answer = serde_json::Map::new();
    for (index, values) in answers.iter().enumerate() {
        let key = format!("q{index}");
        match values.as_slice() {
            [] => {}
            [one] => {
                answer.insert(key, Value::String(one.clone()));
            }
            many => {
                answer.insert(
                    key,
                    Value::Array(many.iter().cloned().map(Value::String).collect()),
                );
            }
        }
    }
    Value::Object(answer)
}

impl HarnessClient for OpenCodeClient {
    fn health(&self) -> HarnessFuture<'_, String> {
        Box::pin(async move {
            let info: Value = self
                .send_json(self.request(reqwest::Method::GET, self.url("/api/info")))
                .await?;
            let version = info
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let healthy = info
                .get("healthy")
                .and_then(Value::as_bool)
                .unwrap_or(!version.is_empty());
            if healthy && !version.is_empty() {
                Ok(version)
            } else {
                Err("OpenCode server reported unhealthy.".to_string())
            }
        })
    }

    fn list_sessions(&self) -> HarnessFuture<'_, Vec<AgentSessionSummary>> {
        Box::pin(async move {
            let payload: Value = self
                .send_json(self.request(reqwest::Method::GET, self.url("/api/session?limit=100")))
                .await?;
            let sessions: Vec<WireSession> = decode_list(payload)?;
            Ok(sessions
                .into_iter()
                .map(WireSession::into_summary)
                .collect())
        })
    }

    fn create_session(&self, title: Option<&str>) -> HarnessFuture<'_, AgentSessionSummary> {
        let title = title.map(str::to_string);
        Box::pin(async move {
            let body = match title {
                Some(title) if !title.trim().is_empty() => json!({ "title": title }),
                _ => json!({}),
            };
            let session: WireSession = self
                .send_json(
                    self.request(reqwest::Method::POST, self.url("/api/session"))
                        .json(&body),
                )
                .await?;
            Ok(session.into_summary())
        })
    }

    fn get_messages<'a>(&'a self, session_id: &'a str) -> HarnessFuture<'a, Vec<AgentMessage>> {
        Box::pin(async move {
            let path = format!("/api/session/{session_id}/message?limit=200");
            let payload: Value = self
                .send_json(self.request(reqwest::Method::GET, self.url(&path)))
                .await?;
            let revert_cutoff = self
                .send_json::<WireSession>(self.request(
                    reqwest::Method::GET,
                    self.url(&format!("/api/session/{session_id}")),
                ))
                .await
                .ok()
                .and_then(|session| session.revert.map(|rev| rev.message_id));
            Ok(decode_messages(session_id, payload)?
                .into_iter()
                .filter(|msg| match revert_cutoff.as_deref() {
                    Some(cutoff) if !cutoff.is_empty() => msg.id.as_str() < cutoff,
                    _ => true,
                })
                .collect())
        })
    }

    fn send_prompt<'a>(&'a self, session_id: &'a str, req: PromptRequest) -> HarnessFuture<'a, ()> {
        Box::pin(async move {
            let path = format!("/api/session/{session_id}/prompt");
            let mut body = json!({ "text": req.text });
            if !req.model_id.is_empty() {
                body["model"] = json!({
                    "providerID": req.provider_id,
                    "modelID": req.model_id,
                });
            }
            if let Some(agent) = req.agent.filter(|s| !s.is_empty()) {
                body["agent"] = Value::String(agent);
            }
            if let Some(variant) = req.variant.filter(|s| !s.is_empty()) {
                body["variant"] = Value::String(variant);
            }
            if let Some(system) = req.system.filter(|s| !s.is_empty()) {
                body["system"] = Value::String(system);
            }
            self.send_empty(
                self.request(reqwest::Method::POST, self.url(&path))
                    .json(&body),
            )
            .await
        })
    }

    fn abort<'a>(&'a self, session_id: &'a str) -> HarnessFuture<'a, ()> {
        Box::pin(async move {
            let path = format!("/api/session/{session_id}/interrupt");
            self.send_empty(self.request(reqwest::Method::POST, self.url(&path)))
                .await
        })
    }

    fn revert<'a>(
        &'a self,
        session_id: &'a str,
        message_id: &'a str,
    ) -> HarnessFuture<'a, AgentSessionSummary> {
        Box::pin(async move {
            let stage = format!("/api/session/{session_id}/revert/stage");
            let session: WireSession = self
                .send_json(
                    self.request(reqwest::Method::POST, self.url(&stage))
                        .json(&json!({ "messageID": message_id })),
                )
                .await?;
            let commit = format!("/api/session/{session_id}/revert/commit");
            self.send_empty(self.request(reqwest::Method::POST, self.url(&commit)))
                .await?;
            Ok(session.into_summary())
        })
    }

    fn fork<'a>(
        &'a self,
        session_id: &'a str,
        message_id: Option<&'a str>,
    ) -> HarnessFuture<'a, AgentSessionSummary> {
        Box::pin(async move {
            let path = format!("/api/session/{session_id}/fork");
            let body = match message_id {
                Some(id) if !id.is_empty() => json!({ "messageID": id }),
                _ => json!({}),
            };
            let session: WireSession = self
                .send_json(
                    self.request(reqwest::Method::POST, self.url(&path))
                        .json(&body),
                )
                .await?;
            Ok(session.into_summary())
        })
    }

    fn delete_session<'a>(&'a self, session_id: &'a str) -> HarnessFuture<'a, ()> {
        Box::pin(async move {
            let path = format!("/api/session/{session_id}");
            self.send_empty(self.request(reqwest::Method::DELETE, self.url(&path)))
                .await
        })
    }

    fn get_diff<'a>(
        &'a self,
        session_id: &'a str,
        message_id: Option<&'a str>,
    ) -> HarnessFuture<'a, Vec<FileDiff>> {
        Box::pin(async move {
            let path = format!("/api/session/{session_id}/diff");
            let mut req = self.request(reqwest::Method::GET, self.url(&path));
            if let Some(id) = message_id.filter(|s| !s.is_empty()) {
                req = req.query(&[("from", id)]);
            }
            let diffs: Vec<WireSnapshotFileDiff> = self.send_json(req).await?;
            Ok(diffs
                .into_iter()
                .map(WireSnapshotFileDiff::into_domain)
                .collect())
        })
    }

    fn reply_permission<'a>(
        &'a self,
        session_id: &'a str,
        request_id: &'a str,
        decision: PermissionDecision,
        message: Option<&'a str>,
    ) -> HarnessFuture<'a, ()> {
        Box::pin(async move {
            let path = format!("/api/session/{session_id}/permission/{request_id}/reply");
            let mut body = json!({ "decision": decision });
            if let Some(msg) = message.filter(|s| !s.is_empty()) {
                body["message"] = Value::String(msg.to_string());
            }
            self.send_empty(
                self.request(reqwest::Method::POST, self.url(&path))
                    .json(&body),
            )
            .await
        })
    }

    fn reply_question<'a>(
        &'a self,
        session_id: &'a str,
        request_id: &'a str,
        answers: Vec<Vec<String>>,
    ) -> HarnessFuture<'a, ()> {
        Box::pin(async move {
            let path = format!("/api/session/{session_id}/form/{request_id}/reply");
            self.send_empty(
                self.request(reqwest::Method::POST, self.url(&path))
                    .json(&json!({ "answer": form_answer(&answers) })),
            )
            .await
        })
    }

    fn reject_question<'a>(
        &'a self,
        session_id: &'a str,
        request_id: &'a str,
    ) -> HarnessFuture<'a, ()> {
        Box::pin(async move {
            let path = format!("/api/session/{session_id}/form/{request_id}");
            self.send_empty(self.request(reqwest::Method::DELETE, self.url(&path)))
                .await
        })
    }

    fn subscribe_events(&self, tx: UnboundedSender<AgentEvent>) -> HarnessFuture<'_, ()> {
        Box::pin(async move {
            let mut attempt = 0u64;
            let mut tracker = SseTracker::default();
            let mut disconnected_reported = false;
            while !tx.is_closed() {
                let connect_res = tokio::time::timeout(
                    SSE_CONNECT_TIMEOUT,
                    self.request(reqwest::Method::GET, self.url("/api/event"))
                        .header("Accept", "text/event-stream")
                        .send(),
                )
                .await;
                let resp = match connect_res {
                    Ok(Ok(resp)) => match check_response(resp).await {
                        Ok(ok) => ok,
                        Err(err) => {
                            if !disconnected_reported {
                                disconnected_reported = true;
                                if tx.send(AgentEvent::Disconnected { reason: err }).is_err() {
                                    return Ok(());
                                }
                            }
                            attempt += 1;
                            tokio::time::sleep(reconnect_delay(attempt)).await;
                            continue;
                        }
                    },
                    Ok(Err(err)) => {
                        if !disconnected_reported {
                            disconnected_reported = true;
                            if tx
                                .send(AgentEvent::Disconnected {
                                    reason: err.to_string(),
                                })
                                .is_err()
                            {
                                return Ok(());
                            }
                        }
                        attempt += 1;
                        tokio::time::sleep(reconnect_delay(attempt)).await;
                        continue;
                    }
                    Err(_) => {
                        if !disconnected_reported {
                            disconnected_reported = true;
                            if tx
                                .send(AgentEvent::Disconnected {
                                    reason: "SSE connect timed out".to_string(),
                                })
                                .is_err()
                            {
                                return Ok(());
                            }
                        }
                        attempt += 1;
                        tokio::time::sleep(reconnect_delay(attempt)).await;
                        continue;
                    }
                };

                attempt = 0;
                let mut stream = resp.bytes_stream();
                let mut buf = Vec::new();
                let mut stream_err = false;
                loop {
                    match tokio::time::timeout(SSE_IDLE_TIMEOUT, stream.next()).await {
                        Ok(Some(Ok(bytes))) => {
                            if !bytes.is_empty() {
                                disconnected_reported = false;
                            }
                            buf.extend_from_slice(&bytes);
                            while let Some(pos) = buf.iter().position(|b| *b == b'\n') {
                                let line: Vec<u8> = buf.drain(..=pos).collect();
                                let text = String::from_utf8_lossy(&line);
                                if !dispatch_sse_line(&text, &mut tracker, &tx) {
                                    return Ok(());
                                }
                            }
                        }
                        Ok(Some(Err(err))) => {
                            if !disconnected_reported {
                                disconnected_reported = true;
                                let _ = tx.send(AgentEvent::Disconnected {
                                    reason: err.to_string(),
                                });
                            }
                            stream_err = true;
                            break;
                        }
                        Err(_) => {
                            if !disconnected_reported {
                                disconnected_reported = true;
                                let _ = tx.send(AgentEvent::Disconnected {
                                    reason: "SSE stream idle timeout".to_string(),
                                });
                            }
                            stream_err = true;
                            break;
                        }
                        Ok(None) => break,
                    }
                }
                if !stream_err && !buf.is_empty() {
                    let text = String::from_utf8_lossy(&buf);
                    if !dispatch_sse_line(&text, &mut tracker, &tx) {
                        return Ok(());
                    }
                }
                if tx.is_closed() {
                    return Ok(());
                }
                if !stream_err && !disconnected_reported {
                    disconnected_reported = true;
                    if tx
                        .send(AgentEvent::Disconnected {
                            reason: "SSE stream ended".to_string(),
                        })
                        .is_err()
                    {
                        return Ok(());
                    }
                }
                attempt += 1;
                tokio::time::sleep(reconnect_delay(attempt)).await;
            }
            Ok(())
        })
    }
}

fn reconnect_delay(attempt: u64) -> Duration {
    Duration::from_millis((attempt.saturating_mul(250)).clamp(150, RECONNECT_MAX_MS))
}

fn dispatch_sse_line(
    line: &str,
    tracker: &mut SseTracker,
    tx: &UnboundedSender<AgentEvent>,
) -> bool {
    let Some(payload) = parse_sse_data(line) else {
        return true;
    };
    let Ok(wire) = WireEvent::from_slice(payload.as_bytes()) else {
        return true;
    };
    for event in tracker.map_event(wire) {
        if tx.send(event).is_err() {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;
    use tokio::sync::{mpsc::unbounded_channel, Mutex};

    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        let path: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/opencode")
            .join(name);
        std::fs::read(&path).unwrap()
    }

    #[test]
    fn reasoning_delta_reaches_the_transcript() {
        let mut tracker = SseTracker::default();
        let wire = WireEvent::from_slice(
            br#"{"type":"session.reasoning.delta","data":{"sessionID":"ses_1","assistantMessageID":"msg_1","ordinal":0,"delta":"think"}}"#,
        )
        .unwrap();
        let events = tracker.map_event(wire);
        assert!(matches!(
            events.as_slice(),
            [AgentEvent::ReasoningDelta { delta, .. }] if delta == "think"
        ));
    }

    async fn spawn_mock_opencode(
        drop_first_sse: bool,
    ) -> (String, Arc<Mutex<Vec<(String, String, Value)>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let calls_bg = Arc::clone(&calls);
        let sse_hits = Arc::new(AtomicUsize::new(0));

        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let calls_conn = Arc::clone(&calls_bg);
                let sse_hits_conn = Arc::clone(&sse_hits);
                tokio::spawn(async move {
                    let (r, mut w) = stream.into_split();
                    let mut reader = BufReader::new(r);
                    let mut req_line = String::new();
                    if reader.read_line(&mut req_line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    let mut parts = req_line.split_whitespace();
                    let method = parts.next().unwrap_or("").to_string();
                    let target = parts.next().unwrap_or("").to_string();
                    let mut content_len = 0usize;
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                            break;
                        }
                        let trimmed = line.trim_end_matches(['\r', '\n']);
                        if trimmed.is_empty() {
                            break;
                        }
                        if let Some((k, v)) = trimmed.split_once(':') {
                            if k.eq_ignore_ascii_case("content-length") {
                                content_len = v.trim().parse().unwrap_or(0);
                            }
                        }
                    }
                    let mut body = vec![0u8; content_len];
                    if content_len > 0 {
                        let _ = reader.read_exact(&mut body).await;
                    }
                    let json_body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                    calls_conn.lock().await.push((
                        method.clone(),
                        target.clone(),
                        json_body.clone(),
                    ));

                    let (status, ct, payload): (u16, &str, Vec<u8>) = match (
                        method.as_str(),
                        target.as_str(),
                    ) {
                        ("GET", p) if p.split('?').next() == Some("/api/info") => {
                            (200, "application/json", fixture("health.json"))
                        }
                        ("GET", p) if p.split('?').next() == Some("/api/session") => {
                            (200, "application/json", fixture("session_list.json"))
                        }
                        ("POST", "/api/session") => {
                            (200, "application/json", fixture("session_create.json"))
                        }
                        ("GET", p)
                            if p.split('?')
                                .next()
                                .is_some_and(|path| path.ends_with("/message"))
                                && !p.contains("ses_missing") =>
                        {
                            (200, "application/json", fixture("messages_after_tool.json"))
                        }
                        ("POST", p)
                            if p.split('?')
                                .next()
                                .is_some_and(|path| path.ends_with("/prompt")) =>
                        {
                            if json_body.get("text").is_none() {
                                (400, "application/json", fixture("error_400.json"))
                            } else {
                                (204, "application/json", Vec::new())
                            }
                        }
                        ("POST", p) if p.ends_with("/interrupt") => {
                            (200, "application/json", fixture("session_abort.json"))
                        }
                        ("POST", p) if p.ends_with("/revert/stage") => {
                            (200, "application/json", fixture("session_revert.json"))
                        }
                        ("POST", p) if p.ends_with("/revert/commit") => {
                            (204, "application/json", Vec::new())
                        }
                        ("POST", p) if p.ends_with("/fork") => {
                            (200, "application/json", fixture("session_fork.json"))
                        }
                        ("DELETE", p) if p.starts_with("/api/session/") => {
                            (200, "application/json", b"true".to_vec())
                        }
                        ("GET", p) if p.contains("/diff") => {
                            (200, "application/json", fixture("session_diff.json"))
                        }
                        ("POST", p) if p.contains("/permission/") && p.ends_with("/reply") => {
                            (200, "application/json", fixture("permission_reply.json"))
                        }
                        ("POST", p) if p.contains("/form/") && p.ends_with("/reply") => {
                            (200, "application/json", fixture("question_reply.json"))
                        }
                        ("GET", p) if p.split('?').next() == Some("/api/event") => {
                            let hit = sse_hits_conn.fetch_add(1, Ordering::Relaxed);
                            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
                            let _ = w.write_all(head.as_bytes()).await;
                            if drop_first_sse && hit == 0 {
                                let _ = w.write_all(b"data: {\"type\":\"server.connected\",\"properties\":{}}\n\n").await;
                                let _ = w.flush().await;
                                return;
                            }
                            let _ = w.write_all(&fixture("sse_stream.txt")).await;
                            let _ = w.flush().await;
                            return;
                        }
                        _ => (404, "application/json", fixture("error_404.json")),
                    };

                    let head = format!(
                        "HTTP/1.1 {status} OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        payload.len()
                    );
                    let _ = w.write_all(head.as_bytes()).await;
                    let _ = w.write_all(&payload).await;
                    let _ = w.flush().await;
                });
            }
        });

        (format!("http://127.0.0.1:{port}"), calls)
    }

    #[tokio::test]
    async fn exercises_confirmed_rest_routes_against_mock_opencode() {
        let (base, calls) = spawn_mock_opencode(false).await;
        let client = OpenCodeClient::new(base, reqwest::Client::new());

        assert_eq!(client.health().await.unwrap(), "1.19.5");
        let listed = client.list_sessions().await.unwrap();
        assert_eq!(listed.len(), 1);
        let created = client.create_session(Some("Spike Session")).await.unwrap();
        let sid = created.id.clone();

        let msgs = client.get_messages(&sid).await.unwrap();
        assert_eq!(msgs.len(), 6);
        assert!(msgs
            .iter()
            .any(|m| m.tools.iter().any(|t| t.tool == "edit")));

        client
            .send_prompt(
                &sid,
                PromptRequest {
                    text: "Say hello".to_string(),
                    provider_id: "fortytwo".to_string(),
                    model_id: "qwen/qwen3.8-27b".to_string(),
                    agent: Some("build".to_string()),
                    variant: Some("medium".to_string()),
                    system: None,
                },
            )
            .await
            .unwrap();
        client.abort(&sid).await.unwrap();
        let forked = client.fork(&sid, Some("msg_1")).await.unwrap();
        assert!(forked.title.contains("fork"));
        let reverted = client.revert(&sid, "msg_1").await.unwrap();
        assert_eq!(reverted.id, sid);
        assert!(client.get_diff(&sid, None).await.unwrap().is_empty());
        client
            .reply_permission("ses_1", "per_1", PermissionDecision::Once, None)
            .await
            .unwrap();
        client
            .reply_question("ses_1", "que_1", vec![vec!["Proxy".to_string()]])
            .await
            .unwrap();
        client.reject_question("ses_1", "que_1").await.unwrap();
        client.delete_session(&sid).await.unwrap();

        let err = client.get_messages("ses_missing").await.unwrap_err();
        assert!(err.contains("Session not found") || err.contains("NotFoundError"));

        let recorded = calls.lock().await;
        assert!(recorded.iter().any(|(m, p, b)| m == "POST"
            && p.split('?')
                .next()
                .is_some_and(|path| path.ends_with("/prompt"))
            && b["variant"] == "medium"));
        assert!(recorded.iter().any(|(m, p, b)| m == "POST"
            && p.split('?')
                .next()
                .is_some_and(|path| path.ends_with("/permission/per_1/reply"))
            && b["decision"] == "once"));
        assert!(recorded.iter().any(|(m, p, b)| m == "POST"
            && p.split('?')
                .next()
                .is_some_and(|path| path.ends_with("/form/que_1/reply"))
            && b["answer"]["q0"] == "Proxy"));
    }

    #[tokio::test]
    async fn streams_fixture_sse_events_and_reconnects_after_drop() {
        let (base, _) = spawn_mock_opencode(true).await;
        let client = OpenCodeClient::new(base, reqwest::Client::new());
        let (tx, mut rx) = unbounded_channel();
        let handle = tokio::spawn(async move {
            let _ = client.subscribe_events(tx).await;
        });

        let mut disconnected = false;
        let mut saw_reasoning = false;
        let mut saw_text = false;
        let mut saw_edit_tool = false;
        let mut saw_perm = false;
        let mut saw_question = false;
        let mut saw_idle = false;
        let mut text_accum = String::new();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout(Duration::from_millis(1500), rx.recv()).await {
                Ok(Some(ev)) => match ev {
                    AgentEvent::Disconnected { .. } => disconnected = true,
                    AgentEvent::ReasoningDelta {
                        session_id, delta, ..
                    } if session_id == "ses_dce02a1daffexRkO5Pe6P3wsTG" => {
                        if delta.contains("Let me think briefly.") {
                            saw_reasoning = true;
                        }
                    }
                    AgentEvent::TextDelta {
                        session_id, delta, ..
                    } if session_id == "ses_dce02a1daffexRkO5Pe6P3wsTG" => {
                        text_accum.push_str(&delta);
                        if text_accum.contains("Hello from Fortytwo mock!") {
                            saw_text = true;
                        }
                    }
                    AgentEvent::ToolUpdated { tool, .. } if tool.tool == "edit" => {
                        saw_edit_tool = true;
                    }
                    AgentEvent::PermissionAsked(req) if req.permission == "edit" => {
                        saw_perm = true;
                    }
                    AgentEvent::QuestionAsked(q) if !q.questions.is_empty() => {
                        saw_question = true;
                    }
                    AgentEvent::SessionIdle { .. } if saw_question => {
                        saw_idle = true;
                        break;
                    }
                    _ => {}
                },
                _ => break,
            }
        }

        handle.abort();
        assert!(disconnected, "expected reconnect after initial drop");
        assert!(saw_reasoning);
        assert!(saw_text);
        assert_eq!(
            text_accum.matches("Hello from Fortytwo mock!").count(),
            1,
            "should not double-emit delta + snapshot: {text_accum}"
        );
        assert!(saw_edit_tool);
        assert!(saw_perm);
        assert!(saw_question);
        assert!(saw_idle);
    }

    #[test]
    fn basic_auth_header_uses_local_base64() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"a"), "YQ==");
        assert_eq!(encode_base64(b"ab"), "YWI=");
        assert_eq!(encode_base64(b"abc"), "YWJj");
        assert_eq!(encode_base64(b"hi"), "aGk=");
        let mut client = OpenCodeClient::new("http://127.0.0.1:9", reqwest::Client::new());
        assert!(client.auth_header.is_none());
        client.set_server_auth("a", "b");
        assert_eq!(client.auth_header.as_deref(), Some("Basic YTpi"));
        let authed = OpenCodeClient::with_server_auth(
            "http://127.0.0.1:9/",
            reqwest::Client::new(),
            "a",
            "b",
        );
        assert_eq!(authed.base_url(), "http://127.0.0.1:9");
        assert_eq!(authed.auth_header.as_deref(), Some("Basic YTpi"));
    }

    #[test]
    fn sse_tracker_dedups_idle_suppresses_abort_and_tracks_part_kind() {
        let mut tracker = SseTracker::default();

        let idle_status = WireEvent::from_slice(
            br#"{"type":"session.status","properties":{"sessionID":"ses_1","status":{"type":"idle"}}}"#,
        )
        .unwrap();
        let idle_ev =
            WireEvent::from_slice(br#"{"type":"session.idle","properties":{"sessionID":"ses_1"}}"#)
                .unwrap();
        assert_eq!(
            tracker.map_event(idle_status),
            vec![AgentEvent::SessionIdle {
                session_id: "ses_1".to_string()
            }]
        );
        assert!(tracker.map_event(idle_ev).is_empty());

        let abort_err = WireEvent::from_slice(
            br#"{"type":"session.error","properties":{"sessionID":"ses_1","error":{"name":"MessageAbortedError","data":{"message":"aborted"}}}}"#,
        )
        .unwrap();
        assert!(tracker.map_event(abort_err).is_empty());

        let msg_updated = WireEvent::from_slice(
            br#"{"type":"message.updated","properties":{"sessionID":"ses_1","info":{"id":"msg_a1","sessionID":"ses_1","parentID":"msg_u1","role":"assistant","time":{"created":1}}}}"#,
        )
        .unwrap();
        assert!(tracker.map_event(msg_updated).is_empty());

        let reasoning_part = WireEvent::from_slice(
            br#"{"type":"message.part.updated","properties":{"sessionID":"ses_1","part":{"id":"prt_r1","sessionID":"ses_1","messageID":"msg_a1","type":"reasoning","text":"think "}}}"#,
        )
        .unwrap();
        let first = tracker.map_event(reasoning_part);
        assert!(matches!(
            first.as_slice(),
            [AgentEvent::ReasoningDelta { delta, .. }] if delta == "think "
        ));

        let delta_ev = WireEvent::from_slice(
            br#"{"type":"message.part.delta","properties":{"sessionID":"ses_1","messageID":"msg_a1","partID":"prt_r1","field":"text","delta":"more"}}"#,
        )
        .unwrap();
        let second = tracker.map_event(delta_ev);
        assert!(matches!(
            second.as_slice(),
            [AgentEvent::ReasoningDelta { delta, .. }] if delta == "more"
        ));

        let full_snapshot = WireEvent::from_slice(
            br#"{"type":"message.part.updated","properties":{"sessionID":"ses_1","part":{"id":"prt_r1","sessionID":"ses_1","messageID":"msg_a1","type":"reasoning","text":"think more!"}}}"#,
        )
        .unwrap();
        let third = tracker.map_event(full_snapshot);
        assert!(matches!(
            third.as_slice(),
            [AgentEvent::ReasoningDelta { delta, .. }] if delta == "!"
        ));
    }

    #[tokio::test]
    async fn get_messages_filters_reverted_messages() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let (r, mut w) = stream.into_split();
                    let mut reader = BufReader::new(r);
                    let mut req_line = String::new();
                    if reader.read_line(&mut req_line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).await.unwrap_or(0) == 0
                            || line.trim().is_empty()
                        {
                            break;
                        }
                    }
                    let target = req_line.split_whitespace().nth(1).unwrap_or("");
                    let path = target.split('?').next().unwrap_or(target);
                    let body = if path == "/api/session/ses_rev" {
                        r#"{"id":"ses_rev","title":"Rev","directory":".","time":{"created":1,"updated":2},"revert":{"messageID":"msg_2"}}"#
                    } else {
                        r#"[
                            {"info":{"id":"msg_1","sessionID":"ses_rev","role":"user","time":{"created":1}},"parts":[{"id":"p1","sessionID":"ses_rev","messageID":"msg_1","type":"text","text":"keep"}]},
                            {"info":{"id":"msg_2","sessionID":"ses_rev","role":"assistant","parentID":"msg_1","time":{"created":2}},"parts":[{"id":"p2","sessionID":"ses_rev","messageID":"msg_2","type":"text","text":"reverted"}]},
                            {"info":{"id":"msg_3","sessionID":"ses_rev","role":"user","time":{"created":3}},"parts":[{"id":"p3","sessionID":"ses_rev","messageID":"msg_3","type":"text","text":"also reverted"}]}
                        ]"#
                    };
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = w.write_all(head.as_bytes()).await;
                    let _ = w.write_all(body.as_bytes()).await;
                    let _ = w.flush().await;
                });
            }
        });

        let client =
            OpenCodeClient::new(format!("http://127.0.0.1:{port}"), reqwest::Client::new());
        let msgs = client.get_messages("ses_rev").await.unwrap();
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].id, "msg_1");
        assert_eq!(msgs[0].text, "keep");
    }
}
