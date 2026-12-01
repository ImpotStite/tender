use std::collections::HashMap;
use std::time::Duration;

use futures_util::StreamExt;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedSender;

use crate::api::parse_sse_data;
use crate::harness::types::wire::{
    WireApiError, WireEvent, WireHealth, WireMessageEnvelope, WirePart, WireSession,
    WireSessionStatus, WireSnapshotFileDiff,
};
use crate::harness::types::{
    AgentEvent, AgentMessage, AgentRole, AgentSessionSummary, FileDiff, HarnessClient,
    HarnessFuture, PermissionDecision, PromptRequest, SubagentItem, ToolCallStatus,
};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const RECONNECT_MAX_MS: u64 = 4_000;

#[derive(Clone, Debug)]
pub struct OpenCodeClient {
    base_url: String,
    client: reqwest::Client,
}

impl OpenCodeClient {
    pub fn new(base_url: impl Into<String>, client: reqwest::Client) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            client,
        }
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
}

impl SseTracker {
    fn map_event(&mut self, wire: WireEvent) -> Vec<AgentEvent> {
        match wire {
            WireEvent::ServerConnected => vec![AgentEvent::Connected],
            WireEvent::ServerHeartbeat | WireEvent::Ignored { .. } => Vec::new(),
            WireEvent::SessionCreated(ev) => {
                vec![AgentEvent::SessionCreated(ev.info.into_summary())]
            }
            WireEvent::SessionUpdated(ev) => {
                vec![AgentEvent::SessionUpdated(ev.info.into_summary())]
            }
            WireEvent::SessionDeleted(ev) => vec![AgentEvent::SessionDeleted {
                session_id: ev.session_id,
            }],
            WireEvent::SessionStatus(ev) => match ev.status {
                WireSessionStatus::Busy => vec![AgentEvent::SessionBusy {
                    session_id: ev.session_id,
                }],
                WireSessionStatus::Idle => vec![AgentEvent::SessionIdle {
                    session_id: ev.session_id,
                }],
                WireSessionStatus::Retry { attempt, message } => vec![AgentEvent::Error {
                    session_id: Some(ev.session_id),
                    message: format!("Retrying (attempt {attempt}): {message}"),
                }],
            },
            WireEvent::SessionIdle(ev) => vec![AgentEvent::SessionIdle {
                session_id: ev.session_id,
            }],
            WireEvent::SessionCompacted(ev) => vec![AgentEvent::SessionCompacted {
                session_id: ev.session_id,
            }],
            WireEvent::SessionDiff(ev) => vec![AgentEvent::SessionDiff {
                session_id: ev.session_id,
                diffs: ev.diff.into_iter().map(|d| d.into_domain()).collect(),
            }],
            WireEvent::SessionError(ev) => {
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
                        self.msg_roles.insert(id, AgentRole::Assistant);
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
                    || ev.field != "text"
                    || self.msg_roles.get(&ev.message_id) == Some(&AgentRole::User)
                {
                    return Vec::new();
                }
                let kind = self
                    .part_kinds
                    .get(&ev.part_id)
                    .copied()
                    .unwrap_or(PartKind::Text);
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
                let prev = self.part_streamed_bytes.get(id).copied().unwrap_or(0);
                if text.len() > prev && text.is_char_boundary(prev) {
                    let tail = text[prev..].to_string();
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
                let prev = self.part_streamed_bytes.get(id).copied().unwrap_or(0);
                if text.len() > prev && text.is_char_boundary(prev) {
                    let tail = text[prev..].to_string();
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
            } => vec![AgentEvent::SubagentUpdated {
                session_id,
                subagent: SubagentItem {
                    id: id.clone(),
                    agent: agent.clone(),
                    description: description.clone(),
                    status: ToolCallStatus::Running,
                },
            }],
            WirePart::StepFinish {
                message_id,
                reason,
                cost,
                tokens,
                ..
            } => {
                let t = tokens.clone().unwrap_or_default();
                vec![AgentEvent::StepFinished {
                    session_id,
                    message_id: message_id.clone(),
                    reason: reason.clone(),
                    tokens_in: t.input.min(u64::from(u32::MAX)) as u32,
                    tokens_out: t.output.min(u64::from(u32::MAX)) as u32,
                    tokens_cached: t.cache.read.min(u64::from(u32::MAX)) as u32,
                    cost: *cost,
                }]
            }
            WirePart::Compaction { .. } => vec![AgentEvent::SessionCompacting { session_id }],
            WirePart::StepStart { .. } | WirePart::Patch { .. } | WirePart::Unknown => Vec::new(),
        }
    }
}

impl HarnessClient for OpenCodeClient {
    fn health(&self) -> HarnessFuture<'_, String> {
        Box::pin(async move {
            let health: WireHealth = self
                .send_json(self.client.get(self.url("/global/health")))
                .await?;
            if health.healthy {
                Ok(health.version)
            } else {
                Err("OpenCode server reported unhealthy.".to_string())
            }
        })
    }

    fn list_sessions(&self) -> HarnessFuture<'_, Vec<AgentSessionSummary>> {
        Box::pin(async move {
            let sessions: Vec<WireSession> = self
                .send_json(self.client.get(self.url("/session")))
                .await?;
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
                .send_json(self.client.post(self.url("/session")).json(&body))
                .await?;
            Ok(session.into_summary())
        })
    }

    fn get_messages<'a>(&'a self, session_id: &'a str) -> HarnessFuture<'a, Vec<AgentMessage>> {
        Box::pin(async move {
            let path = format!("/session/{session_id}/message");
            let envelopes: Vec<WireMessageEnvelope> =
                self.send_json(self.client.get(self.url(&path))).await?;
            Ok(envelopes
                .into_iter()
                .map(WireMessageEnvelope::into_domain)
                .collect())
        })
    }

    fn send_prompt<'a>(&'a self, session_id: &'a str, req: PromptRequest) -> HarnessFuture<'a, ()> {
        Box::pin(async move {
            let path = format!("/session/{session_id}/prompt_async");
            let mut body = json!({
                "parts": [{ "type": "text", "text": req.text }],
                "model": {
                    "providerID": req.provider_id,
                    "modelID": req.model_id,
                },
            });
            if let Some(agent) = req.agent.filter(|s| !s.is_empty()) {
                body["agent"] = Value::String(agent);
            }
            if let Some(variant) = req.variant.filter(|s| !s.is_empty()) {
                body["variant"] = Value::String(variant);
            }
            if let Some(system) = req.system.filter(|s| !s.is_empty()) {
                body["system"] = Value::String(system);
            }
            self.send_empty(self.client.post(self.url(&path)).json(&body))
                .await
        })
    }

    fn abort<'a>(&'a self, session_id: &'a str) -> HarnessFuture<'a, ()> {
        Box::pin(async move {
            let path = format!("/session/{session_id}/abort");
            self.send_empty(self.client.post(self.url(&path))).await
        })
    }

    fn revert<'a>(
        &'a self,
        session_id: &'a str,
        message_id: &'a str,
    ) -> HarnessFuture<'a, AgentSessionSummary> {
        Box::pin(async move {
            let path = format!("/session/{session_id}/revert");
            let session: WireSession = self
                .send_json(
                    self.client
                        .post(self.url(&path))
                        .json(&json!({ "messageID": message_id })),
                )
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
            let path = format!("/session/{session_id}/fork");
            let body = match message_id {
                Some(id) if !id.is_empty() => json!({ "messageID": id }),
                _ => json!({}),
            };
            let session: WireSession = self
                .send_json(self.client.post(self.url(&path)).json(&body))
                .await?;
            Ok(session.into_summary())
        })
    }

    fn delete_session<'a>(&'a self, session_id: &'a str) -> HarnessFuture<'a, ()> {
        Box::pin(async move {
            let path = format!("/session/{session_id}");
            self.send_empty(self.client.delete(self.url(&path))).await
        })
    }

    fn get_diff<'a>(
        &'a self,
        session_id: &'a str,
        message_id: Option<&'a str>,
    ) -> HarnessFuture<'a, Vec<FileDiff>> {
        Box::pin(async move {
            let path = format!("/session/{session_id}/diff");
            let mut req = self.client.get(self.url(&path));
            if let Some(id) = message_id.filter(|s| !s.is_empty()) {
                req = req.query(&[("messageID", id)]);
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
        request_id: &'a str,
        decision: PermissionDecision,
        message: Option<&'a str>,
    ) -> HarnessFuture<'a, ()> {
        Box::pin(async move {
            let path = format!("/permission/{request_id}/reply");
            let mut body = json!({ "reply": decision });
            if let Some(msg) = message.filter(|s| !s.is_empty()) {
                body["message"] = Value::String(msg.to_string());
            }
            self.send_empty(self.client.post(self.url(&path)).json(&body))
                .await
        })
    }

    fn reply_question<'a>(
        &'a self,
        request_id: &'a str,
        answers: Vec<Vec<String>>,
    ) -> HarnessFuture<'a, ()> {
        Box::pin(async move {
            let path = format!("/question/{request_id}/reply");
            self.send_empty(
                self.client
                    .post(self.url(&path))
                    .json(&json!({ "answers": answers })),
            )
            .await
        })
    }

    fn reject_question<'a>(&'a self, request_id: &'a str) -> HarnessFuture<'a, ()> {
        Box::pin(async move {
            let path = format!("/question/{request_id}/reject");
            self.send_empty(self.client.post(self.url(&path))).await
        })
    }

    fn subscribe_events(&self, tx: UnboundedSender<AgentEvent>) -> HarnessFuture<'_, ()> {
        Box::pin(async move {
            let mut attempt = 0u64;
            while !tx.is_closed() {
                let resp = self
                    .client
                    .get(self.url("/event"))
                    .header("Accept", "text/event-stream")
                    .send()
                    .await;
                let resp = match resp {
                    Ok(resp) => match check_response(resp).await {
                        Ok(ok) => ok,
                        Err(err) => {
                            if tx.send(AgentEvent::Disconnected { reason: err }).is_err() {
                                return Ok(());
                            }
                            attempt += 1;
                            tokio::time::sleep(reconnect_delay(attempt)).await;
                            continue;
                        }
                    },
                    Err(err) => {
                        if tx
                            .send(AgentEvent::Disconnected {
                                reason: err.to_string(),
                            })
                            .is_err()
                        {
                            return Ok(());
                        }
                        attempt += 1;
                        tokio::time::sleep(reconnect_delay(attempt)).await;
                        continue;
                    }
                };

                attempt = 0;
                let mut tracker = SseTracker::default();
                let mut stream = resp.bytes_stream();
                let mut buf = Vec::new();
                while let Some(chunk) = stream.next().await {
                    let bytes = match chunk {
                        Ok(bytes) => bytes,
                        Err(err) => {
                            let _ = tx.send(AgentEvent::Disconnected {
                                reason: err.to_string(),
                            });
                            break;
                        }
                    };
                    buf.extend_from_slice(&bytes);
                    while let Some(pos) = buf.iter().position(|b| *b == b'\n') {
                        let line: Vec<u8> = buf.drain(..=pos).collect();
                        let text = String::from_utf8_lossy(&line);
                        if !dispatch_sse_line(&text, &mut tracker, &tx) {
                            return Ok(());
                        }
                    }
                }
                if !buf.is_empty() {
                    let text = String::from_utf8_lossy(&buf);
                    if !dispatch_sse_line(&text, &mut tracker, &tx) {
                        return Ok(());
                    }
                }
                if tx.is_closed() {
                    return Ok(());
                }
                if tx
                    .send(AgentEvent::Disconnected {
                        reason: "SSE stream ended".to_string(),
                    })
                    .is_err()
                {
                    return Ok(());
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
                        ("GET", "/global/health") => {
                            (200, "application/json", fixture("health.json"))
                        }
                        ("GET", "/session") => {
                            (200, "application/json", fixture("session_list.json"))
                        }
                        ("POST", "/session") => {
                            (200, "application/json", fixture("session_create.json"))
                        }
                        ("GET", p) if p.ends_with("/message") && !p.contains("ses_missing") => {
                            (200, "application/json", fixture("messages_after_tool.json"))
                        }
                        ("POST", p) if p.ends_with("/prompt_async") => {
                            if json_body.get("parts").is_none() {
                                (400, "application/json", fixture("error_400.json"))
                            } else {
                                (204, "application/json", Vec::new())
                            }
                        }
                        ("POST", p) if p.ends_with("/abort") => {
                            (200, "application/json", fixture("session_abort.json"))
                        }
                        ("POST", p) if p.ends_with("/revert") => {
                            (200, "application/json", fixture("session_revert.json"))
                        }
                        ("POST", p) if p.ends_with("/fork") => {
                            (200, "application/json", fixture("session_fork.json"))
                        }
                        ("DELETE", p) if p.starts_with("/session/") => {
                            (200, "application/json", b"true".to_vec())
                        }
                        ("GET", p) if p.contains("/diff") => {
                            (200, "application/json", fixture("session_diff.json"))
                        }
                        ("POST", p) if p.starts_with("/permission/") && p.ends_with("/reply") => {
                            (200, "application/json", fixture("permission_reply.json"))
                        }
                        ("POST", p) if p.starts_with("/question/") && p.ends_with("/reply") => {
                            (200, "application/json", fixture("question_reply.json"))
                        }
                        ("POST", p) if p.starts_with("/question/") && p.ends_with("/reject") => {
                            (200, "application/json", b"true".to_vec())
                        }
                        ("GET", "/event") => {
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
            .reply_permission("per_1", PermissionDecision::Once, None)
            .await
            .unwrap();
        client
            .reply_question("que_1", vec![vec!["Proxy".to_string()]])
            .await
            .unwrap();
        client.reject_question("que_1").await.unwrap();
        client.delete_session(&sid).await.unwrap();

        let err = client.get_messages("ses_missing").await.unwrap_err();
        assert!(err.contains("Session not found") || err.contains("NotFoundError"));

        let recorded = calls.lock().await;
        assert!(recorded.iter().any(|(m, p, b)| m == "POST"
            && p.ends_with("/prompt_async")
            && b["variant"] == "medium"));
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
                        if text_accum.contains("Hello from FortyTwo mock!") {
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
            text_accum.matches("Hello from FortyTwo mock!").count(),
            1,
            "should not double-emit delta + snapshot: {text_accum}"
        );
        assert!(saw_edit_tool);
        assert!(saw_perm);
        assert!(saw_question);
        assert!(saw_idle);
    }
}
