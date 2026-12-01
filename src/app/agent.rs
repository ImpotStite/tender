use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::task::JoinHandle;

use crate::api;
use crate::harness::config::{write_isolated_config, OpenCodeConfigInput};
use crate::harness::opencode::OpenCodeClient;
use crate::harness::process::{HarnessProcess, SpawnOptions};
use crate::harness::types::{
    AgentEvent, AgentMessage, AgentMode, AgentRole, AgentSessionSummary, ContextGauge, FileDiff,
    HarnessClient, HarnessStatus, ModelOverride, PermissionDecision, PermissionPolicy,
    PromptRequest, ProxyConfig, ProxyHandle, ProxyUsageEvent, QuestionPromptState,
};
use crate::proxy;

use super::*;

static TOKEN_SEQ: AtomicU64 = AtomicU64::new(1);
const AGENT_LOG_LIMIT: usize = 500;

pub(crate) struct RevertPayload {
    pub restored_prompt: Option<String>,
    pub remaining: Vec<AgentMessage>,
    pub diffs: Vec<FileDiff>,
}

pub(crate) enum AgentOp {
    PromptFailed(String),
    SessionsLoaded(Result<Vec<AgentSessionSummary>, String>),
    SessionActivated {
        summary: AgentSessionSummary,
        messages: Vec<AgentMessage>,
        diffs: Vec<FileDiff>,
        note: Option<String>,
    },
    SessionDeleted {
        session_id: String,
        result: Result<(), String>,
    },
    Reverted(Result<RevertPayload, String>),
    OperationFailed(String),
}

pub(crate) struct AgentRuntime {
    pub proxy: Option<ProxyHandle>,
    pub process: Option<HarnessProcess>,
    pub client: OpenCodeClient,
    pub event_rx: UnboundedReceiver<AgentEvent>,
    pub usage_rx: UnboundedReceiver<ProxyUsageEvent>,
    pub event_job: Option<JoinHandle<()>>,
    pub op_tx: UnboundedSender<AgentOp>,
    pub op_rx: UnboundedReceiver<AgentOp>,
    pub pending_ops: Vec<JoinHandle<()>>,
    pub model_overrides: BTreeMap<String, ModelOverride>,
    pub version: String,
    pub handoff_warned_75: bool,
}

fn generate_local_token() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = TOKEN_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = u64::from(std::process::id());
    format!("tnd_{pid:08x}_{seq:08x}_{nanos:016x}")
}

pub(crate) fn parse_mcp_servers(settings: &Value) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    let Some(map) = settings.get("mcp").and_then(Value::as_object) else {
        return out;
    };
    for (name, val) in map {
        if val.is_object() {
            out.insert(name.clone(), val.clone());
        }
    }
    out
}

pub(crate) fn parse_opencode_path(settings: &Value) -> Option<PathBuf> {
    settings
        .get("opencode_path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

pub(crate) fn parse_permission_policy(settings: &Value) -> PermissionPolicy {
    settings
        .get("permission_policy")
        .and_then(Value::as_str)
        .and_then(PermissionPolicy::parse)
        .unwrap_or_default()
}

fn upsert_session(sessions: &mut Vec<AgentSessionSummary>, summary: AgentSessionSummary) {
    if let Some(existing) = sessions.iter_mut().find(|s| s.id == summary.id) {
        *existing = summary;
    } else {
        sessions.insert(0, summary);
    }
}

fn push_bounded_logs(dst: &mut std::collections::VecDeque<String>, lines: Vec<String>) {
    dst.clear();
    for line in lines {
        if dst.len() >= AGENT_LOG_LIMIT {
            dst.pop_front();
        }
        dst.push_back(line);
    }
}

impl App {
    pub(super) fn ready_harness_status(&self) -> HarnessStatus {
        let version = self
            .agent_rt
            .as_ref()
            .map(|rt| rt.version.clone())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "opencode".to_string());
        HarnessStatus::Ready { version }
    }

    fn matches_active_session(&self, session_id: &str) -> bool {
        self.agent
            .session_id
            .as_deref()
            .is_none_or(|active| active == session_id)
    }

    pub fn ensure_agent_started(&mut self) -> Result<(), String> {
        if self.agent_rt.is_some() {
            return Ok(());
        }
        let Some(key) = api::api_key() else {
            self.open_setup();
            return Err(api::MISSING_API_KEY.to_string());
        };
        let settings = history::load_settings();
        let binary_override = parse_opencode_path(&settings);
        let model_overrides = api::parse_model_overrides(&settings);
        let mcp = parse_mcp_servers(&settings);
        let local_token = generate_local_token();
        let (usage_tx, usage_rx) = unbounded_channel();

        self.agent.status = HarnessStatus::Starting;
        let mut proxy_handle = match self.rt.block_on(proxy::spawn(
            ProxyConfig {
                upstream_endpoint: api::endpoint(),
                upstream_api_key: key,
                local_token: local_token.clone(),
                mirror_reasoning_content: true,
            },
            usage_tx,
        )) {
            Ok(handle) => handle,
            Err(err) => {
                self.agent.status = HarnessStatus::Error(err.clone());
                return Err(err);
            }
        };

        let base_dir = history::base_dir();
        let config_root = match write_isolated_config(
            &base_dir,
            &OpenCodeConfigInput {
                proxy_base_url: proxy_handle.base_url(),
                local_token,
                policy: self.agent.policy,
                default_model: self.model.clone(),
                model_overrides: model_overrides.clone(),
                mcp,
            },
        ) {
            Ok(root) => root,
            Err(err) => {
                proxy_handle.stop();
                self.agent.status = HarnessStatus::Error(err.clone());
                return Err(err);
            }
        };

        let mut process = match self.rt.block_on(HarnessProcess::spawn(SpawnOptions {
            binary_override,
            workspace: self.workspace.clone(),
            config_root,
        })) {
            Ok(proc) => proc,
            Err(err) => {
                proxy_handle.stop();
                self.agent.status = HarnessStatus::Error(err.clone());
                return Err(err);
            }
        };

        let version = process.version().to_string();
        let client = OpenCodeClient::new(process.base_url(), self.client.clone());
        let (event_tx, event_rx) = unbounded_channel();
        let sse_client = client.clone();
        let event_job = self.rt.spawn(async move {
            let _ = sse_client.subscribe_events(event_tx).await;
        });

        let session = match self.rt.block_on(client.create_session(None)) {
            Ok(session) => session,
            Err(err) => {
                event_job.abort();
                process.stop();
                proxy_handle.stop();
                self.agent.status = HarnessStatus::Error(err.clone());
                return Err(err);
            }
        };

        let (op_tx, op_rx) = unbounded_channel();
        push_bounded_logs(&mut self.agent.logs, process.logs());
        self.agent.session_id = Some(session.id.clone());
        upsert_session(&mut self.agent.sessions, session);
        self.agent.status = HarnessStatus::Ready {
            version: version.clone(),
        };
        self.agent.gauge = ContextGauge {
            used_tokens: 0,
            window_tokens: api::context_window_for_with_overrides(&self.model, &model_overrides),
        };
        self.agent_rt = Some(AgentRuntime {
            proxy: Some(proxy_handle),
            process: Some(process),
            client,
            event_rx,
            usage_rx,
            event_job: Some(event_job),
            op_tx,
            op_rx,
            pending_ops: Vec::new(),
            model_overrides,
            version,
            handoff_warned_75: false,
        });
        self.refresh_agent_sessions();
        Ok(())
    }

    pub fn attach_agent_client(
        &mut self,
        client: OpenCodeClient,
        proxy_handle: Option<ProxyHandle>,
        usage_rx: UnboundedReceiver<ProxyUsageEvent>,
        version: impl Into<String>,
        model_overrides: BTreeMap<String, ModelOverride>,
    ) {
        self.shutdown_agent();
        let version = version.into();
        let (event_tx, event_rx) = unbounded_channel();
        let sse_client = client.clone();
        let event_job = self.rt.spawn(async move {
            let _ = sse_client.subscribe_events(event_tx).await;
        });
        let (op_tx, op_rx) = unbounded_channel();
        self.agent.status = HarnessStatus::Ready {
            version: version.clone(),
        };
        self.agent.gauge = ContextGauge {
            used_tokens: 0,
            window_tokens: api::context_window_for_with_overrides(&self.model, &model_overrides),
        };
        self.agent_rt = Some(AgentRuntime {
            proxy: proxy_handle,
            process: None,
            client,
            event_rx,
            usage_rx,
            event_job: Some(event_job),
            op_tx,
            op_rx,
            pending_ops: Vec::new(),
            model_overrides,
            version,
            handoff_warned_75: false,
        });
    }

    pub fn enter_agent_mode(&mut self, mode: AgentMode) {
        if !mode.is_agent() {
            self.enter_chat_mode();
            return;
        }
        if !self.agent.mode.is_agent() && self.streaming {
            self.stop();
        }
        if let Err(err) = self.ensure_agent_started() {
            self.push(Message::error(err));
            return;
        }
        self.agent.mode = mode;
        self.cache_width = 0;
        self.toast(format!("Mode: {}", mode.badge()));
    }

    pub fn enter_chat_mode(&mut self) {
        if self.agent.mode.is_agent() && self.streaming {
            self.abort_agent();
        }
        self.agent.mode = AgentMode::Chat;
        self.cache_width = 0;
        self.toast("Mode: CHAT");
    }

    pub fn restart_agent_harness(&mut self) {
        self.shutdown_agent();
        if self.agent.mode.is_agent() {
            match self.ensure_agent_started() {
                Ok(()) => self.toast("Agent harness restarted."),
                Err(err) => self.push(Message::error(err)),
            }
        } else {
            self.toast("Agent harness stopped.");
        }
    }

    pub fn shutdown_agent(&mut self) {
        if let Some(mut rt) = self.agent_rt.take() {
            if let Some(job) = rt.event_job.take() {
                job.abort();
            }
            for job in rt.pending_ops.drain(..) {
                job.abort();
            }
            if let Some(mut proc) = rt.process.take() {
                proc.stop();
            }
            if let Some(mut proxy_handle) = rt.proxy.take() {
                proxy_handle.stop();
            }
        }
        self.agent.status = HarnessStatus::Stopped;
        self.agent.compacting = false;
    }

    pub fn agent_logs_snapshot(&mut self) -> Vec<String> {
        if let Some(ref rt) = self.agent_rt {
            if let Some(ref proc) = rt.process {
                push_bounded_logs(&mut self.agent.logs, proc.logs());
            }
        }
        self.agent.logs.iter().cloned().collect()
    }

    pub(crate) fn drain_agent(&mut self) -> bool {
        let (events, usage_events, ops) = {
            let Some(ref mut rt) = self.agent_rt else {
                return false;
            };
            rt.pending_ops.retain(|job| !job.is_finished());
            let mut events = Vec::new();
            while let Ok(ev) = rt.event_rx.try_recv() {
                events.push(ev);
            }
            let mut usage_events = Vec::new();
            while let Ok(ev) = rt.usage_rx.try_recv() {
                usage_events.push(ev);
            }
            let mut ops = Vec::new();
            while let Ok(op) = rt.op_rx.try_recv() {
                ops.push(op);
            }
            (events, usage_events, ops)
        };
        let any = !events.is_empty() || !usage_events.is_empty() || !ops.is_empty();
        for ev in events {
            self.on_agent_event(ev);
        }
        for ev in usage_events {
            self.on_proxy_usage(ev);
        }
        for op in ops {
            self.on_agent_op(op);
        }
        any
    }

    fn on_agent_op(&mut self, op: AgentOp) {
        match op {
            AgentOp::PromptFailed(err) => {
                if let Some(message) = self.pending_assistant() {
                    message.pending = false;
                    if message.body.trim().is_empty() && message.reasoning.trim().is_empty() {
                        message.kind = Kind::Error;
                        message.body = err.clone();
                    } else {
                        self.push(Message::error(err));
                    }
                } else {
                    self.push(Message::error(err));
                }
                self.streaming = false;
                self.agent.compacting = false;
                self.agent.status = self.ready_harness_status();
                self.cache_stable = usize::MAX;
                self.cache_width = 0;
            }
            AgentOp::SessionsLoaded(Ok(sessions)) => {
                self.agent.sessions = sessions;
            }
            AgentOp::SessionsLoaded(Err(err)) => {
                self.toast(format!("Could not refresh sessions: {err}"));
            }
            AgentOp::SessionActivated {
                summary,
                messages,
                diffs,
                note,
            } => {
                self.load_agent_session_view(summary, messages, diffs);
                if let Some(msg) = note {
                    self.push(Message::note(msg));
                }
            }
            AgentOp::SessionDeleted { session_id, result } => match result {
                Ok(()) => {
                    self.agent.sessions.retain(|s| s.id != session_id);
                    if self.agent.session_id.as_deref() == Some(session_id.as_str()) {
                        self.reset_agent_canvas();
                        self.agent.session_id = None;
                    }
                    self.push(Message::note("Agent session deleted."));
                }
                Err(err) => self.push(Message::error(err)),
            },
            AgentOp::Reverted(Ok(RevertPayload {
                restored_prompt,
                remaining,
                diffs,
            })) => {
                self.apply_agent_messages_and_diffs(remaining, diffs);
                if let Some(prompt) = restored_prompt {
                    self.input = prompt;
                    self.cursor = self.input.chars().count();
                }
                self.push(Message::note(
                    "Last turn reverted. Prompt restored to input.",
                ));
            }
            AgentOp::Reverted(Err(err)) | AgentOp::OperationFailed(err) => {
                self.push(Message::error(err));
            }
        }
    }

    pub(crate) fn reset_agent_canvas(&mut self) {
        self.pending_user = None;
        self.messages.clear();
        self.agent.tools.clear();
        self.agent.subagents.clear();
        self.agent.diffs.clear();
        self.agent.pending_permissions.clear();
        self.agent.active_question = None;
        self.agent.question_state = QuestionPromptState::default();
        self.agent.gauge.used_tokens = 0;
        self.agent.compacting = false;
        self.expanded_code.clear();
        self.expanded_tools.clear();
        self.expanded_diffs.clear();
        self.expanded_reasoning.clear();
        if let Some(ref mut rt) = self.agent_rt {
            rt.handoff_warned_75 = false;
        }
        self.scroll = 0;
        self.stick = true;
        self.notify_ready = false;
        self.cache_stable = usize::MAX;
        self.cache_width = 0;
    }

    fn apply_agent_messages_and_diffs(
        &mut self,
        agent_messages: Vec<AgentMessage>,
        diffs: Vec<FileDiff>,
    ) {
        self.messages.clear();
        self.agent.tools.clear();
        self.agent.subagents.clear();
        for msg in agent_messages {
            match msg.role {
                AgentRole::User => self.messages.push(Message::user(msg.text)),
                AgentRole::Assistant => {
                    let mut assistant = Message::assistant();
                    assistant.pending = false;
                    assistant.body = msg.text;
                    assistant.reasoning = msg.reasoning;
                    if msg.tokens_in > 0 || msg.tokens_out > 0 {
                        assistant.tokens_in = Some(msg.tokens_in);
                        assistant.tokens_out = Some(msg.tokens_out);
                        assistant.tokens_cached = Some(msg.tokens_cached);
                    }
                    self.messages.push(assistant);
                    self.agent.tools.extend(msg.tools);
                    self.agent.subagents.extend(msg.subagents);
                }
            }
        }
        self.agent.diffs = diffs;
        self.cache_stable = usize::MAX;
        self.cache_width = 0;
    }

    fn load_agent_session_view(
        &mut self,
        summary: AgentSessionSummary,
        messages: Vec<AgentMessage>,
        diffs: Vec<FileDiff>,
    ) {
        let sid = summary.id.clone();
        upsert_session(&mut self.agent.sessions, summary);
        self.reset_agent_canvas();
        self.agent.session_id = Some(sid);
        self.apply_agent_messages_and_diffs(messages, diffs);
        if let Some(last) = self.messages.iter().rev().find(|m| m.tokens_in.is_some()) {
            let used = last
                .tokens_in
                .unwrap_or(0)
                .saturating_add(last.tokens_out.unwrap_or(0));
            let window = self
                .agent_rt
                .as_ref()
                .map(|rt| api::context_window_for_with_overrides(&self.model, &rt.model_overrides))
                .unwrap_or_else(|| api::context_window_for(&self.model));
            self.agent.gauge = ContextGauge {
                used_tokens: used,
                window_tokens: window,
            };
        }
    }

    pub fn on_agent_event(&mut self, event: AgentEvent) {
        match event {
            AgentEvent::Connected => {
                if matches!(
                    self.agent.status,
                    HarnessStatus::Stopped | HarnessStatus::Starting | HarnessStatus::Error(_)
                ) {
                    self.agent.status = self.ready_harness_status();
                }
            }
            AgentEvent::SessionCreated(summary) => {
                if self.agent.session_id.is_none() {
                    self.agent.session_id = Some(summary.id.clone());
                }
                upsert_session(&mut self.agent.sessions, summary);
            }
            AgentEvent::SessionUpdated(summary) => {
                upsert_session(&mut self.agent.sessions, summary);
            }
            AgentEvent::SessionDeleted { session_id } => {
                self.agent.sessions.retain(|s| s.id != session_id);
                if self.agent.session_id.as_deref() == Some(session_id.as_str()) {
                    self.reset_agent_canvas();
                    self.agent.session_id = None;
                }
            }
            AgentEvent::SessionBusy { session_id } => {
                if !self.matches_active_session(&session_id) {
                    return;
                }
                if self.agent.session_id.is_none() {
                    self.agent.session_id = Some(session_id);
                }
                self.agent.status = HarnessStatus::Busy;
                self.streaming = true;
            }
            AgentEvent::SessionIdle { session_id } => {
                if !self.matches_active_session(&session_id) {
                    return;
                }
                if let Some(message) = self.pending_assistant() {
                    message.pending = false;
                }
                self.streaming = false;
                self.agent.compacting = false;
                self.agent.status = self.ready_harness_status();
                if !self.stick {
                    self.notify_ready = true;
                }
                self.cache_stable = usize::MAX;
                self.cache_width = 0;

                if let Some(next_text) = self.message_queue.pop_front() {
                    if let Some(pos) = self
                        .messages
                        .iter()
                        .position(|m| m.kind == Kind::Queued && m.body == next_text)
                    {
                        self.messages.remove(pos);
                    }
                    self.send(next_text);
                }
            }
            AgentEvent::SessionCompacting { session_id } => {
                if !self.matches_active_session(&session_id) {
                    return;
                }
                self.agent.compacting = true;
                self.agent.status = HarnessStatus::Compacting;
                self.toast("Compacting context…");
            }
            AgentEvent::SessionCompacted { session_id } => {
                if !self.matches_active_session(&session_id) {
                    return;
                }
                self.agent.compacting = false;
                self.agent.status = if self.streaming {
                    HarnessStatus::Busy
                } else {
                    self.ready_harness_status()
                };
                if let Some(ref mut rt) = self.agent_rt {
                    rt.handoff_warned_75 = false;
                }
                self.toast("Context compacted.");
            }
            AgentEvent::SessionDiff { session_id, diffs } => {
                if !self.matches_active_session(&session_id) {
                    return;
                }
                self.agent.diffs = diffs;
                self.cache_width = 0;
            }
            AgentEvent::TextDelta {
                session_id, delta, ..
            } => {
                if !self.matches_active_session(&session_id) || delta.is_empty() {
                    return;
                }
                if self.agent.session_id.is_none() {
                    self.agent.session_id = Some(session_id);
                }
                let now = Instant::now();
                if self.stream_first_token.is_none() {
                    self.stream_first_token = Some(now);
                    if let Some(start) = self.stream_start {
                        self.stream_ttft_ms = Some(now.duration_since(start).as_millis());
                    }
                    if let Some(r_start) = self.reasoning_start {
                        self.reasoning_elapsed_secs =
                            Some(now.duration_since(r_start).as_secs_f32());
                    }
                }
                if self.pending_assistant().is_none() {
                    self.messages.push(Message::assistant());
                }
                if let Some(message) = self.pending_assistant() {
                    message.body.push_str(&delta);
                }
                self.stick_if_needed();
            }
            AgentEvent::ReasoningDelta {
                session_id, delta, ..
            } => {
                if !self.matches_active_session(&session_id) || delta.is_empty() {
                    return;
                }
                if self.agent.session_id.is_none() {
                    self.agent.session_id = Some(session_id);
                }
                if self.reasoning_start.is_none() {
                    self.reasoning_start = Some(Instant::now());
                }
                if let Some(r_start) = self.reasoning_start {
                    self.reasoning_elapsed_secs = Some(r_start.elapsed().as_secs_f32());
                }
                if self.pending_assistant().is_none() {
                    self.messages.push(Message::assistant());
                }
                if let Some(message) = self.pending_assistant() {
                    message.reasoning.push_str(&delta);
                }
                self.stick_if_needed();
            }
            AgentEvent::ToolUpdated { session_id, tool } => {
                if !self.matches_active_session(&session_id) {
                    return;
                }
                if let Some(existing) = self.agent.tools.iter_mut().find(|t| t.id == tool.id) {
                    *existing = tool;
                } else {
                    self.agent.tools.push(tool);
                }
                self.cache_width = 0;
                self.stick_if_needed();
            }
            AgentEvent::SubagentUpdated {
                session_id,
                subagent,
            } => {
                if !self.matches_active_session(&session_id) {
                    return;
                }
                if let Some(existing) = self
                    .agent
                    .subagents
                    .iter_mut()
                    .find(|s| s.id == subagent.id)
                {
                    *existing = subagent;
                } else {
                    self.agent.subagents.push(subagent);
                }
                self.cache_width = 0;
                self.stick_if_needed();
            }
            AgentEvent::StepFinished {
                session_id,
                tokens_in,
                tokens_out,
                tokens_cached,
                cost,
                ..
            } => {
                if !self.matches_active_session(&session_id) {
                    return;
                }
                if tokens_in > 0 || tokens_out > 0 {
                    if let Some(message) = self
                        .messages
                        .iter_mut()
                        .rev()
                        .find(|m| m.kind == Kind::Assistant)
                    {
                        message.tokens_in = Some(tokens_in);
                        message.tokens_out = Some(tokens_out);
                        message.tokens_cached = Some(tokens_cached);
                    }
                    // When no proxy is attached (e.g., offline unit tests), track step stats here.
                    let proxy_tracks_usage =
                        self.agent_rt.as_ref().is_some_and(|rt| rt.proxy.is_some());
                    if !proxy_tracks_usage {
                        self.session_in = self.session_in.saturating_add(tokens_in);
                        self.session_out = self.session_out.saturating_add(tokens_out);
                        self.session_cached = self.session_cached.saturating_add(tokens_cached);
                        if cost > 0.0 {
                            self.session_cost += cost;
                        } else {
                            self.session_cost += api::rates_for(&self.model).cost(
                                tokens_in,
                                tokens_out,
                                tokens_cached,
                            );
                        }
                        self.agent.gauge = ContextGauge {
                            used_tokens: tokens_in.saturating_add(tokens_out),
                            window_tokens: api::context_window_for(&self.model),
                        };
                    }
                }
            }
            AgentEvent::PermissionAsked(req) => {
                if !self.matches_active_session(&req.session_id) {
                    return;
                }
                if !self
                    .agent
                    .pending_permissions
                    .iter()
                    .any(|p| p.id == req.id)
                {
                    self.agent.pending_permissions.push_back(req);
                }
            }
            AgentEvent::PermissionResolved { request_id, .. } => {
                self.agent
                    .pending_permissions
                    .retain(|req| req.id != request_id);
            }
            AgentEvent::QuestionAsked(req) => {
                if !self.matches_active_session(&req.session_id) {
                    return;
                }
                let custom_first = req
                    .questions
                    .first()
                    .is_some_and(|q| q.options.is_empty() && q.custom);
                self.agent.active_question = Some(req);
                self.agent.question_state = QuestionPromptState {
                    custom_mode: custom_first,
                    ..QuestionPromptState::default()
                };
            }
            AgentEvent::QuestionResolved { request_id, .. } => {
                if self
                    .agent
                    .active_question
                    .as_ref()
                    .is_some_and(|q| q.id == request_id)
                {
                    self.agent.active_question = None;
                    self.agent.question_state = QuestionPromptState::default();
                }
            }
            AgentEvent::Error {
                session_id,
                message,
            } => {
                if let Some(sid) = session_id {
                    if !self.matches_active_session(&sid) {
                        return;
                    }
                }
                if let Some(msg) = self.pending_assistant() {
                    msg.pending = false;
                }
                self.streaming = false;
                self.agent.compacting = false;
                self.agent.status = self.ready_harness_status();
                self.push(Message::error(message));
            }
            AgentEvent::Disconnected { reason } => {
                if let Some(msg) = self.pending_assistant() {
                    msg.pending = false;
                }
                self.streaming = false;
                self.agent.compacting = false;
                self.agent.status = HarnessStatus::Error(reason.clone());
                self.push(Message::error(format!(
                    "Agent event stream disconnected: {reason}"
                )));
            }
        }
    }

    pub fn on_proxy_usage(&mut self, event: ProxyUsageEvent) {
        let cached = event.cached_tokens.unwrap_or(0);
        let overrides = self.agent_rt.as_ref().map(|rt| &rt.model_overrides);
        let rates = match overrides {
            Some(ov) => api::rates_for_with_overrides(&event.model, ov),
            None => api::rates_for(&event.model),
        };
        let window_tokens = match overrides {
            Some(ov) => api::context_window_for_with_overrides(&event.model, ov),
            None => api::context_window_for(&event.model),
        };
        self.session_in = self.session_in.saturating_add(event.prompt_tokens);
        self.session_out = self.session_out.saturating_add(event.completion_tokens);
        if cached > 0 {
            self.session_cached = self.session_cached.saturating_add(cached);
        }
        self.session_cost += rates.cost(event.prompt_tokens, event.completion_tokens, cached);
        self.agent.gauge = ContextGauge {
            used_tokens: event.prompt_tokens.saturating_add(event.completion_tokens),
            window_tokens,
        };
        if let Some(message) = self
            .messages
            .iter_mut()
            .rev()
            .find(|m| m.kind == Kind::Assistant)
        {
            message.tokens_in = Some(event.prompt_tokens);
            message.tokens_out = Some(event.completion_tokens);
            message.tokens_cached = event.cached_tokens;
        }
        if self.agent.gauge.percent() >= 75 {
            let should_warn = self.agent_rt.as_mut().is_some_and(|rt| {
                if rt.handoff_warned_75 {
                    false
                } else {
                    rt.handoff_warned_75 = true;
                    true
                }
            });
            if should_warn {
                self.toast("Context reached >= 75% — use /handoff to continue in a fresh session.");
            }
        }
    }

    pub(crate) fn build_agent_prompt_request(&self, text: String) -> PromptRequest {
        PromptRequest {
            text,
            provider_id: "fortytwo".to_string(),
            model_id: self.model.clone(),
            agent: self.agent.mode.opencode_agent().map(str::to_string),
            variant: Some(self.effort.clone()),
            system: None,
        }
    }

    pub(super) fn send_agent_prompt(&mut self, text: String) {
        if self.streaming {
            return;
        }
        if self.history.last().map(String::as_str) != Some(text.as_str()) {
            self.history.push(text.clone());
        }
        if let Err(err) = self.ensure_agent_started() {
            self.push(Message::error(err));
            return;
        }
        self.messages.push(Message::user(text.clone()));
        self.messages.push(Message::assistant());
        self.streaming = true;
        self.stick = true;
        self.stream_start = Some(Instant::now());
        self.stream_first_token = None;
        self.stream_tokens_seen = 0;
        self.stream_tok_per_sec = None;
        self.stream_rate_estimated = false;
        self.stream_ttft_ms = None;
        self.reasoning_start = None;
        self.reasoning_elapsed_secs = None;
        self.cache_width = 0;

        let req = self.build_agent_prompt_request(text);
        let session_id = self.agent.session_id.clone();
        let Some(ref mut rt) = self.agent_rt else {
            return;
        };
        let client = rt.client.clone();
        let op_tx = rt.op_tx.clone();
        let job = self.rt.spawn(async move {
            let sid = match session_id {
                Some(id) => id,
                None => match client.create_session(None).await {
                    Ok(summary) => {
                        let id = summary.id.clone();
                        let _ = op_tx.send(AgentOp::SessionActivated {
                            summary,
                            messages: Vec::new(),
                            diffs: Vec::new(),
                            note: None,
                        });
                        id
                    }
                    Err(err) => {
                        let _ = op_tx.send(AgentOp::PromptFailed(err));
                        return;
                    }
                },
            };
            if let Err(err) = client.send_prompt(&sid, req).await {
                let _ = op_tx.send(AgentOp::PromptFailed(err));
            }
        });
        rt.pending_ops.push(job);
    }

    pub(super) fn abort_agent(&mut self) {
        if let Some(ref mut rt) = self.agent_rt {
            if let Some(sid) = self.agent.session_id.clone() {
                let client = rt.client.clone();
                let job = self.rt.spawn(async move {
                    let _ = client.abort(&sid).await;
                });
                rt.pending_ops.push(job);
            }
        }
        self.streaming = false;
        self.interrupt_pending = false;
        self.agent.compacting = false;
        self.agent.status = self.ready_harness_status();
        if let Some(message) = self.pending_assistant() {
            message.pending = false;
            if message.body.trim().is_empty() && message.reasoning.trim().is_empty() {
                message.kind = Kind::Note;
                message.body = "Interrupted.".into();
            } else {
                message.partial = true;
            }
        }
        self.discard_queue();
        self.cache_width = 0;
    }

    pub fn refresh_agent_sessions(&mut self) {
        let Some(ref mut rt) = self.agent_rt else {
            return;
        };
        let client = rt.client.clone();
        let op_tx = rt.op_tx.clone();
        let job = self.rt.spawn(async move {
            let res = client.list_sessions().await;
            let _ = op_tx.send(AgentOp::SessionsLoaded(res));
        });
        rt.pending_ops.push(job);
    }

    pub fn new_agent_session(&mut self) {
        if self.streaming {
            self.abort_agent();
        }
        self.reset_agent_canvas();
        let Some(ref mut rt) = self.agent_rt else {
            self.agent.session_id = None;
            self.push(Message::note("Started a fresh Agent session."));
            return;
        };
        let client = rt.client.clone();
        let op_tx = rt.op_tx.clone();
        let job = self.rt.spawn(async move {
            match client.create_session(None).await {
                Ok(summary) => {
                    let _ = op_tx.send(AgentOp::SessionActivated {
                        summary,
                        messages: Vec::new(),
                        diffs: Vec::new(),
                        note: Some("Started a new Agent session.".to_string()),
                    });
                }
                Err(err) => {
                    let _ = op_tx.send(AgentOp::OperationFailed(err));
                }
            }
        });
        rt.pending_ops.push(job);
    }

    pub fn open_agent_session(&mut self, session_id: String) {
        if self.streaming {
            self.abort_agent();
        }
        let summary_opt = self
            .agent
            .sessions
            .iter()
            .find(|s| s.id == session_id)
            .cloned();
        let Some(ref mut rt) = self.agent_rt else {
            return;
        };
        let client = rt.client.clone();
        let op_tx = rt.op_tx.clone();
        let job = self.rt.spawn(async move {
            let summary = match summary_opt {
                Some(s) => s,
                None => match client.list_sessions().await {
                    Ok(list) => match list.into_iter().find(|s| s.id == session_id) {
                        Some(s) => s,
                        None => {
                            let _ = op_tx.send(AgentOp::OperationFailed(format!(
                                "Agent session not found: {session_id}"
                            )));
                            return;
                        }
                    },
                    Err(err) => {
                        let _ = op_tx.send(AgentOp::OperationFailed(err));
                        return;
                    }
                },
            };
            let messages = match client.get_messages(&session_id).await {
                Ok(m) => m,
                Err(err) => {
                    let _ = op_tx.send(AgentOp::OperationFailed(err));
                    return;
                }
            };
            let diffs = client.get_diff(&session_id, None).await.unwrap_or_default();
            let title = summary.title.clone();
            let _ = op_tx.send(AgentOp::SessionActivated {
                summary,
                messages,
                diffs,
                note: Some(format!("Resumed Agent session “{title}”.")),
            });
        });
        rt.pending_ops.push(job);
    }

    pub fn delete_agent_session(&mut self, session_id: String) {
        if self.agent.session_id.as_deref() == Some(session_id.as_str()) && self.streaming {
            self.abort_agent();
        }
        let Some(ref mut rt) = self.agent_rt else {
            self.agent.sessions.retain(|s| s.id != session_id);
            return;
        };
        let client = rt.client.clone();
        let op_tx = rt.op_tx.clone();
        let sid = session_id.clone();
        let job = self.rt.spawn(async move {
            let result = client.delete_session(&sid).await;
            let _ = op_tx.send(AgentOp::SessionDeleted {
                session_id: sid,
                result,
            });
        });
        rt.pending_ops.push(job);
    }

    pub fn fork_agent_session(&mut self) {
        let Some(sid) = self.agent.session_id.clone() else {
            self.push(Message::error("No active Agent session to fork."));
            return;
        };
        let Some(ref mut rt) = self.agent_rt else {
            self.push(Message::error("Agent harness is not running."));
            return;
        };
        let client = rt.client.clone();
        let op_tx = rt.op_tx.clone();
        let job = self.rt.spawn(async move {
            let forked = match client.fork(&sid, None).await {
                Ok(s) => s,
                Err(err) => {
                    let _ = op_tx.send(AgentOp::OperationFailed(err));
                    return;
                }
            };
            let messages = client.get_messages(&forked.id).await.unwrap_or_default();
            let diffs = client.get_diff(&forked.id, None).await.unwrap_or_default();
            let id = forked.id.clone();
            let _ = op_tx.send(AgentOp::SessionActivated {
                summary: forked,
                messages,
                diffs,
                note: Some(format!("Forked Agent session ({id}).")),
            });
        });
        rt.pending_ops.push(job);
    }

    pub fn revert_agent_turn(&mut self) {
        if self.streaming {
            self.abort_agent();
        }
        let Some(sid) = self.agent.session_id.clone() else {
            self.push(Message::error("No active Agent session to undo."));
            return;
        };
        let Some(ref mut rt) = self.agent_rt else {
            self.push(Message::error("Agent harness is not running."));
            return;
        };
        let client = rt.client.clone();
        let op_tx = rt.op_tx.clone();
        let job = self.rt.spawn(async move {
            let msgs = match client.get_messages(&sid).await {
                Ok(m) => m,
                Err(err) => {
                    let _ = op_tx.send(AgentOp::Reverted(Err(err)));
                    return;
                }
            };
            let Some(last_user) = msgs.iter().rev().find(|m| m.role == AgentRole::User) else {
                let _ = op_tx.send(AgentOp::Reverted(Err(
                    "There is no turn to undo in this Agent session.".to_string(),
                )));
                return;
            };
            let user_id = last_user.id.clone();
            let user_text = last_user.text.clone();
            if let Err(err) = client.revert(&sid, &user_id).await {
                let _ = op_tx.send(AgentOp::Reverted(Err(err)));
                return;
            }
            let remaining = client.get_messages(&sid).await.unwrap_or_default();
            let diffs = client.get_diff(&sid, None).await.unwrap_or_default();
            let _ = op_tx.send(AgentOp::Reverted(Ok(RevertPayload {
                restored_prompt: Some(user_text),
                remaining,
                diffs,
            })));
        });
        rt.pending_ops.push(job);
    }

    pub fn reply_agent_permission(&mut self, decision: PermissionDecision) {
        let Some(req) = self.agent.pending_permissions.pop_front() else {
            return;
        };
        let Some(ref mut rt) = self.agent_rt else {
            return;
        };
        let client = rt.client.clone();
        let op_tx = rt.op_tx.clone();
        let job = self.rt.spawn(async move {
            if let Err(err) = client.reply_permission(&req.id, decision, None).await {
                let _ = op_tx.send(AgentOp::OperationFailed(err));
            }
        });
        rt.pending_ops.push(job);
    }

    pub fn submit_agent_question_answer(&mut self) {
        let Some(ref req) = self.agent.active_question else {
            return;
        };
        let q_idx = self.agent.question_state.question_index;
        let Some(q) = req.questions.get(q_idx) else {
            self.agent.active_question = None;
            self.agent.question_state = QuestionPromptState::default();
            return;
        };
        let answer = if self.agent.question_state.custom_mode || q.options.is_empty() {
            let trimmed = self.agent.question_state.custom_input.trim();
            if trimmed.is_empty() {
                return;
            }
            vec![trimmed.to_string()]
        } else {
            let idx = self
                .agent
                .question_state
                .selected_option
                .min(q.options.len() - 1);
            vec![q.options[idx].label.clone()]
        };
        self.agent.question_state.answers.push(answer);

        let next_idx = q_idx + 1;
        if next_idx < req.questions.len() {
            let custom_next =
                req.questions[next_idx].options.is_empty() && req.questions[next_idx].custom;
            self.agent.question_state.question_index = next_idx;
            self.agent.question_state.selected_option = 0;
            self.agent.question_state.custom_input.clear();
            self.agent.question_state.custom_mode = custom_next;
            return;
        }

        let request_id = req.id.clone();
        let answers = std::mem::take(&mut self.agent.question_state.answers);
        self.agent.active_question = None;
        self.agent.question_state = QuestionPromptState::default();

        let Some(ref mut rt) = self.agent_rt else {
            return;
        };
        let client = rt.client.clone();
        let op_tx = rt.op_tx.clone();
        let job = self.rt.spawn(async move {
            if let Err(err) = client.reply_question(&request_id, answers).await {
                let _ = op_tx.send(AgentOp::OperationFailed(err));
            }
        });
        rt.pending_ops.push(job);
    }

    pub fn reject_agent_question(&mut self) {
        let Some(req) = self.agent.active_question.take() else {
            return;
        };
        self.agent.question_state = QuestionPromptState::default();
        let Some(ref mut rt) = self.agent_rt else {
            return;
        };
        let client = rt.client.clone();
        let op_tx = rt.op_tx.clone();
        let job = self.rt.spawn(async move {
            if let Err(err) = client.reject_question(&req.id).await {
                let _ = op_tx.send(AgentOp::OperationFailed(err));
            }
        });
        rt.pending_ops.push(job);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::types::{
        AgentEvent, AgentMode, FileDiff, PermissionDecision, PermissionRequest, QuestionItem,
        QuestionOption, QuestionRequest, SubagentItem, ToolCallItem, ToolCallStatus,
    };

    fn dummy_app() -> App {
        let mut app = App::demo().expect("demo");
        app.agent.mode = AgentMode::Build;
        app.agent.session_id = Some("ses_1".into());
        app.agent.status = HarnessStatus::Ready {
            version: "1.19.5".into(),
        };
        app
    }

    #[test]
    fn agent_event_state_machine_updates_stream_tools_diffs_and_modals() {
        let mut app = dummy_app();
        app.messages.push(Message::user("fix"));
        app.messages.push(Message::assistant());

        app.on_agent_event(AgentEvent::SessionBusy {
            session_id: "ses_1".into(),
        });
        assert!(app.streaming);
        assert_eq!(app.agent.status, HarnessStatus::Busy);

        app.on_agent_event(AgentEvent::ReasoningDelta {
            session_id: "ses_1".into(),
            message_id: "msg_1".into(),
            part_id: "prt_r".into(),
            delta: "checking files".into(),
        });
        app.on_agent_event(AgentEvent::ToolUpdated {
            session_id: "ses_1".into(),
            tool: ToolCallItem {
                id: "call_1".into(),
                message_id: "msg_1".into(),
                tool: "bash".into(),
                title: Some("cargo test".into()),
                status: ToolCallStatus::Running,
                input_summary: "cargo test".into(),
                input_detail: "{}".into(),
                output: None,
                diff: None,
                error: None,
                started_ms: Some(1),
                ended_ms: None,
            },
        });
        assert_eq!(app.agent.tools.len(), 1);
        assert_eq!(app.agent.tools[0].status, ToolCallStatus::Running);

        app.on_agent_event(AgentEvent::ToolUpdated {
            session_id: "ses_1".into(),
            tool: ToolCallItem {
                id: "call_1".into(),
                message_id: "msg_1".into(),
                tool: "bash".into(),
                title: Some("cargo test".into()),
                status: ToolCallStatus::Completed,
                input_summary: "cargo test".into(),
                input_detail: "{}".into(),
                output: Some("ok".into()),
                diff: None,
                error: None,
                started_ms: Some(1),
                ended_ms: Some(2),
            },
        });
        assert_eq!(app.agent.tools.len(), 1);
        assert_eq!(app.agent.tools[0].status, ToolCallStatus::Completed);

        app.on_agent_event(AgentEvent::SubagentUpdated {
            session_id: "ses_1".into(),
            subagent: SubagentItem {
                id: "sub_1".into(),
                agent: "explore".into(),
                description: "Scan tests".into(),
                status: ToolCallStatus::Running,
            },
        });
        app.on_agent_event(AgentEvent::SessionDiff {
            session_id: "ses_1".into(),
            diffs: vec![FileDiff {
                file: "src/lib.rs".into(),
                patch: "+pub fn ok() {}".into(),
                additions: 1,
                deletions: 0,
                status: Some("modified".into()),
            }],
        });
        app.on_agent_event(AgentEvent::TextDelta {
            session_id: "ses_1".into(),
            message_id: "msg_1".into(),
            part_id: "prt_t".into(),
            delta: "All green.".into(),
        });
        app.on_agent_event(AgentEvent::PermissionAsked(PermissionRequest {
            id: "per_1".into(),
            session_id: "ses_1".into(),
            permission: "edit".into(),
            patterns: vec!["src/lib.rs".into()],
            always: vec![],
            filepath: Some("src/lib.rs".into()),
            command: None,
            diff: None,
            call_id: Some("call_1".into()),
        }));
        assert!(app.modal_open());
        app.on_agent_event(AgentEvent::PermissionResolved {
            session_id: "ses_1".into(),
            request_id: "per_1".into(),
            decision: PermissionDecision::Once,
        });
        assert!(app.agent.pending_permissions.is_empty());

        app.on_agent_event(AgentEvent::QuestionAsked(QuestionRequest {
            id: "que_1".into(),
            session_id: "ses_1".into(),
            questions: vec![QuestionItem {
                header: "Mode".into(),
                question: "Pick one".into(),
                options: vec![QuestionOption {
                    label: "Fast".into(),
                    description: "Quick path".into(),
                }],
                multiple: false,
                custom: true,
            }],
            call_id: None,
        }));
        assert!(app.agent.active_question.is_some());
        app.on_agent_event(AgentEvent::QuestionResolved {
            session_id: "ses_1".into(),
            request_id: "que_1".into(),
        });
        assert!(app.agent.active_question.is_none());

        app.on_agent_event(AgentEvent::SessionIdle {
            session_id: "ses_1".into(),
        });
        assert!(!app.streaming);
        assert_eq!(
            app.messages.last().map(|m| m.body.as_str()),
            Some("All green.")
        );
        assert_eq!(app.agent.subagents.len(), 1);
        assert_eq!(app.agent.diffs.len(), 1);
    }

    #[test]
    fn proxy_usage_updates_gauge_cost_and_triggers_75pct_toast_once() {
        let mut app = dummy_app();
        let base_in = app.session_in;
        let base_out = app.session_out;
        let base_cost = app.session_cost;
        let client = OpenCodeClient::new("http://127.0.0.1:9", reqwest::Client::new());
        let (_usage_tx, usage_rx) = unbounded_channel();
        app.attach_agent_client(client, None, usage_rx, "1.19.5", BTreeMap::new());

        app.on_proxy_usage(ProxyUsageEvent {
            model: "qwen/qwen3.8-27b".into(),
            prompt_tokens: 200_000,
            completion_tokens: 1_000,
            cached_tokens: Some(50_000),
        });
        assert_eq!(app.session_in, base_in + 200_000);
        assert_eq!(app.session_out, base_out + 1_000);
        assert!(app.session_cost > base_cost);
        assert!(app.agent.gauge.percent() >= 75);
        assert!(
            app.toast_text().is_some_and(|t| t.contains("/handoff")),
            "expected >=75% /handoff toast, got {:?}",
            app.toast_text()
        );

        app.toasts.clear();
        app.on_proxy_usage(ProxyUsageEvent {
            model: "qwen/qwen3.8-27b".into(),
            prompt_tokens: 210_000,
            completion_tokens: 500,
            cached_tokens: None,
        });
        assert!(app.toast_text().is_none());
    }

    #[test]
    fn permission_and_question_modal_key_handlers_and_fold_clicks() {
        use crossterm::event::{
            Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
        };

        let mut app = dummy_app();
        for id in ["per_1", "per_2", "per_3"] {
            app.agent.pending_permissions.push_back(PermissionRequest {
                id: id.into(),
                session_id: "ses_1".into(),
                permission: "edit".into(),
                patterns: vec!["a.rs".into()],
                always: vec![],
                filepath: Some("a.rs".into()),
                command: None,
                diff: None,
                call_id: None,
            });
        }
        app.handle(Event::Key(KeyEvent::new(
            KeyCode::Char('y'),
            KeyModifiers::NONE,
        )));
        assert_eq!(app.agent.pending_permissions.len(), 2);
        app.handle(Event::Key(KeyEvent::new(
            KeyCode::Char('a'),
            KeyModifiers::NONE,
        )));
        assert_eq!(app.agent.pending_permissions.len(), 1);
        app.handle(Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
        assert!(app.agent.pending_permissions.is_empty());

        app.on_agent_event(AgentEvent::QuestionAsked(QuestionRequest {
            id: "que_1".into(),
            session_id: "ses_1".into(),
            questions: vec![
                QuestionItem {
                    header: "Step 1".into(),
                    question: "Pick option".into(),
                    options: vec![
                        QuestionOption {
                            label: "Alpha".into(),
                            description: "First".into(),
                        },
                        QuestionOption {
                            label: "Beta".into(),
                            description: "Second".into(),
                        },
                    ],
                    multiple: false,
                    custom: false,
                },
                QuestionItem {
                    header: "Step 2".into(),
                    question: "Extra note".into(),
                    options: vec![QuestionOption {
                        label: "Preset".into(),
                        description: "Default".into(),
                    }],
                    multiple: false,
                    custom: true,
                },
            ],
            call_id: None,
        }));
        app.handle(Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)));
        app.handle(Event::Key(KeyEvent::new(
            KeyCode::Enter,
            KeyModifiers::NONE,
        )));
        assert_eq!(app.agent.question_state.question_index, 1);
        assert_eq!(
            app.agent.question_state.answers,
            vec![vec!["Beta".to_string()]]
        );

        app.handle(Event::Key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)));
        assert!(app.agent.question_state.custom_mode);
        for ch in ['o', 'k', '!'] {
            app.handle(Event::Key(KeyEvent::new(
                KeyCode::Char(ch),
                KeyModifiers::NONE,
            )));
        }
        app.handle(Event::Key(KeyEvent::new(
            KeyCode::Backspace,
            KeyModifiers::NONE,
        )));
        assert_eq!(app.agent.question_state.custom_input, "ok");
        app.handle(Event::Key(KeyEvent::new(
            KeyCode::Enter,
            KeyModifiers::NONE,
        )));
        assert!(app.agent.active_question.is_none());

        app.on_agent_event(AgentEvent::QuestionAsked(QuestionRequest {
            id: "que_2".into(),
            session_id: "ses_1".into(),
            questions: vec![QuestionItem {
                header: "Cancel".into(),
                question: "Abort?".into(),
                options: vec![],
                multiple: false,
                custom: true,
            }],
            call_id: None,
        }));
        app.handle(Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
        assert!(app.agent.active_question.is_none());

        // Verify Tool and Diff fold clicks toggle expanded sets.
        app.fold_keys.push(FoldKey::Tool(0, 0));
        app.fold_hits.push(ClickHit {
            row: 5,
            x: 0,
            width: 40,
            kind: ClickKind::Fold,
            index: 0,
        });
        app.fold_keys.push(FoldKey::Diff(0, 0));
        app.fold_hits.push(ClickHit {
            row: 8,
            x: 0,
            width: 40,
            kind: ClickKind::Fold,
            index: 1,
        });
        app.handle(Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 4,
            row: 5,
            modifiers: KeyModifiers::NONE,
        }));
        assert!(app.expanded_tools.contains(&(0, 0)));
        app.handle(Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 4,
            row: 8,
            modifiers: KeyModifiers::NONE,
        }));
        assert!(app.expanded_diffs.contains(&(0, 0)));
    }
}
