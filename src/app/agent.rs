use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::time::Instant;

use serde_json::Value;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::task::JoinHandle;

use crate::api;
pub(crate) use crate::harness::config::parse_permission_policy;
use crate::harness::config::{
    configured_model_ids, generate_local_token, parse_mcp_servers, parse_opencode_path,
    write_process_config, OpenCodeConfigInput,
};
use crate::harness::opencode::OpenCodeClient;
use crate::harness::process::{HarnessProcess, SpawnOptions};
use crate::harness::types::{
    AgentEvent, AgentMessage, AgentMode, AgentRole, AgentSessionSummary, ContextGauge, FileDiff,
    HarnessClient, HarnessStatus, ModelOverride, PermissionDecision, PermissionPolicy,
    PermissionRequest, PromptRequest, ProxyConfig, ProxyHandle, ProxyUsageEvent,
    QuestionPromptState, QuestionRequest,
};
use crate::proxy;

use super::*;

const AGENT_LOG_LIMIT: usize = 500;
const CHAT_HANDOFF_MAX_CHARS: usize = 12_000;
const AGENT_STILL_STARTING: &str = "Agent is still starting.";

pub(crate) struct AgentStartBundle {
    pub proxy: ProxyHandle,
    pub process: HarnessProcess,
    pub client: OpenCodeClient,
    pub usage_rx: UnboundedReceiver<ProxyUsageEvent>,
    pub session: Option<AgentSessionSummary>,
    pub model_overrides: BTreeMap<String, ModelOverride>,
    pub configured_models: HashSet<String>,
    pub version: String,
}

#[allow(clippy::too_many_arguments)]
async fn start_agent_bundle(
    endpoint: String,
    key: String,
    settings: Value,
    policy: PermissionPolicy,
    model: String,
    extra_models: Vec<String>,
    reuse_session_id: Option<String>,
    workspace: PathBuf,
    base_dir: PathBuf,
) -> Result<AgentStartBundle, String> {
    let binary_override = parse_opencode_path(&settings);
    let model_overrides = api::parse_model_overrides(&settings);
    let mcp = parse_mcp_servers(&settings);
    let local_token = generate_local_token();
    let (usage_tx, usage_rx) = unbounded_channel();

    let mut proxy_handle = proxy::spawn(
        ProxyConfig {
            upstream_endpoint: endpoint,
            upstream_api_key: key,
            local_token: local_token.clone(),
            mirror_reasoning_content: true,
        },
        usage_tx,
    )
    .await?;

    let cfg_input = OpenCodeConfigInput {
        proxy_base_url: proxy_handle.base_url(),
        local_token,
        policy,
        default_model: model,
        extra_models,
        model_overrides: model_overrides.clone(),
        mcp,
    };
    let configured_models: HashSet<String> = configured_model_ids(&cfg_input).into_iter().collect();

    let (config_root, run_dir) = match write_process_config(&base_dir, &cfg_input) {
        Ok(paths) => paths,
        Err(err) => {
            proxy_handle.stop();
            return Err(err);
        }
    };

    let mut process = match HarnessProcess::spawn(SpawnOptions {
        binary_override,
        workspace,
        config_root,
        xdg_config_override: Some(run_dir.join("xdg_config")),
        ephemeral_run_dir: Some(run_dir),
    })
    .await
    {
        Ok(proc) => proc,
        Err(err) => {
            proxy_handle.stop();
            return Err(err);
        }
    };

    let http = match api::loopback_client() {
        Ok(c) => c,
        Err(err) => {
            process.stop();
            proxy_handle.stop();
            return Err(err);
        }
    };
    let version = process.version().to_string();
    let client = OpenCodeClient::with_server_auth(
        process.base_url(),
        http,
        "opencode",
        &process.server_password,
    );
    let session = if reuse_session_id.is_some() {
        None
    } else {
        match client.create_session(None).await {
            Ok(session) => Some(session),
            Err(err) => {
                process.stop();
                proxy_handle.stop();
                return Err(err);
            }
        }
    };

    Ok(AgentStartBundle {
        proxy: proxy_handle,
        process,
        client,
        usage_rx,
        session,
        model_overrides,
        configured_models,
        version,
    })
}

fn assistant_has_content(msg: &Message) -> bool {
    !msg.body.trim().is_empty()
        || !msg.reasoning.trim().is_empty()
        || !msg.tools.is_empty()
        || !msg.subagents.is_empty()
        || !msg.diffs.is_empty()
}

pub(crate) fn strip_chat_handoff_wrapper(prompt: &str) -> &str {
    const START: &str = "[Conversation history from Chat mode";
    const END: &str = "[End of prior conversation history]";
    if prompt.starts_with(START) {
        if let Some(pos) = prompt.find(END) {
            return prompt[pos + END.len()..].trim_start_matches(['\r', '\n']);
        }
    }
    prompt
}

pub(crate) fn build_chat_to_agent_context(messages: &[Message], from_idx: usize) -> Option<String> {
    if from_idx >= messages.len() {
        return None;
    }
    let mut entries: Vec<String> = Vec::new();
    let mut total_chars = 0usize;
    for msg in messages[from_idx..].iter().rev() {
        let label = match msg.kind {
            Kind::User => "User",
            Kind::Assistant if !msg.pending => "Assistant",
            _ => continue,
        };
        let body = msg.body.trim();
        if body.is_empty() {
            continue;
        }
        let chunk = format!("{label}: {body}");
        if !entries.is_empty() && total_chars + chunk.len() > CHAT_HANDOFF_MAX_CHARS {
            break;
        }
        total_chars += chunk.len() + 2;
        entries.push(chunk);
    }
    if entries.is_empty() {
        return None;
    }
    entries.reverse();
    Some(format!(
        "[Conversation history from Chat mode — continue seamlessly from this context]\n{}\n[End of prior conversation history]",
        entries.join("\n\n")
    ))
}

pub(crate) struct RevertPayload {
    pub restored_prompt: Option<String>,
    pub remaining: Vec<AgentMessage>,
    pub diffs: Vec<FileDiff>,
}

pub(crate) enum AgentOp {
    PromptFailed(String),
    SessionsLoaded(Result<Vec<AgentSessionSummary>, String>),
    SessionActivated {
        gen: u64,
        summary: AgentSessionSummary,
        messages: Vec<AgentMessage>,
        diffs: Vec<FileDiff>,
        note: Option<String>,
    },
    SessionDeleted {
        session_id: String,
        result: Result<(), String>,
    },
    Reverted {
        gen: u64,
        result: Result<RevertPayload, String>,
    },
    RegenReady {
        gen: u64,
        prompt: String,
        remaining: Vec<AgentMessage>,
        diffs: Vec<FileDiff>,
    },
    HandoffReady {
        summary: String,
        session: AgentSessionSummary,
    },
    PermissionDenied {
        request: PermissionRequest,
        err: String,
    },
    QuestionFailed {
        request: QuestionRequest,
        answers: Vec<Vec<String>>,
        err: String,
    },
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
    pub configured_models: HashSet<String>,
    pub version: String,
    pub handoff_warned_75: bool,
}

fn upsert_session(sessions: &mut Vec<AgentSessionSummary>, summary: AgentSessionSummary) {
    if let Some(existing) = sessions.iter_mut().find(|s| s.id == summary.id) {
        *existing = summary;
    } else {
        sessions.insert(0, summary);
    }
}

fn upsert_tool(
    list: &mut Vec<crate::harness::types::ToolCallItem>,
    mut tool: crate::harness::types::ToolCallItem,
) {
    if let Some(existing) = list.iter_mut().find(|t| t.id == tool.id) {
        if tool.tool.is_empty() {
            tool.tool = existing.tool.clone();
        }
        if tool.title.is_none() {
            tool.title = existing.title.clone();
        }
        if tool.input_summary.is_empty() && matches!(tool.input_detail.trim(), "" | "{}" | "null") {
            tool.input_summary = existing.input_summary.clone();
            tool.input_detail = existing.input_detail.clone();
        }
        if tool.output.is_none() {
            tool.output = existing.output.clone();
        }
        if tool.diff.is_none() {
            tool.diff = existing.diff.clone();
        }
        if tool.started_ms.is_none() {
            tool.started_ms = existing.started_ms;
        }
        if tool.ended_ms.is_none() {
            tool.ended_ms = existing.ended_ms;
        }
        *existing = tool;
    } else {
        list.push(tool);
    }
}

fn upsert_subagent(
    list: &mut Vec<crate::harness::types::SubagentItem>,
    sub: crate::harness::types::SubagentItem,
) {
    if let Some(existing) = list.iter_mut().find(|s| s.id == sub.id) {
        *existing = sub;
    } else {
        list.push(sub);
    }
}

fn upsert_diff(list: &mut Vec<FileDiff>, diff: FileDiff) {
    if let Some(existing) = list.iter_mut().find(|d| d.file == diff.file) {
        *existing = diff;
    } else {
        list.push(diff);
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
        self.agent.session_id.as_deref() == Some(session_id)
    }

    fn install_agent_bundle(&mut self, bundle: AgentStartBundle) {
        let (event_tx, event_rx) = unbounded_channel();
        let sse_client = bundle.client.clone();
        let event_job = self.rt.spawn(async move {
            let _ = sse_client.subscribe_events(event_tx).await;
        });
        let (op_tx, op_rx) = unbounded_channel();
        push_bounded_logs(&mut self.agent.logs, bundle.process.logs());
        if let Some(session) = bundle.session {
            if self.agent.mode.is_agent() && self.agent.session_id.is_none() {
                self.agent.session_id = Some(session.id.clone());
            }
            upsert_session(&mut self.agent.sessions, session);
            self.agent.gauge.used_tokens = 0;
        }
        self.agent.status = HarnessStatus::Ready {
            version: bundle.version.clone(),
        };
        self.agent.gauge.window_tokens =
            api::context_window_for_with_overrides(&self.model, &bundle.model_overrides);
        self.agent_rt = Some(AgentRuntime {
            proxy: Some(bundle.proxy),
            process: Some(bundle.process),
            client: bundle.client,
            event_rx,
            usage_rx: bundle.usage_rx,
            event_job: Some(event_job),
            op_tx,
            op_rx,
            pending_ops: Vec::new(),
            model_overrides: bundle.model_overrides,
            configured_models: bundle.configured_models,
            version: bundle.version,
            handoff_warned_75: false,
        });
        self.refresh_agent_sessions();
    }

    pub(crate) fn start_agent_background(&mut self, auto_fallback: bool) {
        if self.agent_rt.is_some() || self.agent_startup_job.is_some() {
            return;
        }
        let Some(key) = api::api_key() else {
            return;
        };
        let settings = history::load_settings();
        let endpoint = api::endpoint();
        let policy = self.agent.policy;
        let model = self.model.clone();
        let extra_models = self.models.clone();
        let reuse_session_id = self.agent.session_id.clone();
        let workspace = self.workspace.clone();
        let base_dir = history::base_dir();
        self.agent.status = HarnessStatus::Starting;
        self.agent_auto_fallback = auto_fallback;
        self.agent_startup_job = Some(self.rt.spawn(start_agent_bundle(
            endpoint,
            key,
            settings,
            policy,
            model,
            extra_models,
            reuse_session_id,
            workspace,
            base_dir,
        )));
    }

    pub fn ensure_agent_started(&mut self) -> Result<(), String> {
        if self.agent_rt.is_some() {
            return Ok(());
        }
        self.agent_auto_fallback = false;
        if self
            .agent_startup_job
            .as_ref()
            .is_some_and(|job| !job.is_finished())
        {
            return Err(AGENT_STILL_STARTING.to_string());
        }
        if let Some(job) = self.agent_startup_job.take() {
            return match self.rt.block_on(job) {
                Ok(Ok(bundle)) => {
                    self.install_agent_bundle(bundle);
                    Ok(())
                }
                Ok(Err(err)) => {
                    self.agent.status = HarnessStatus::Error(err.clone());
                    Err(err)
                }
                Err(err) => {
                    let msg = format!("Agent startup failed: {err}");
                    self.agent.status = HarnessStatus::Error(msg.clone());
                    Err(msg)
                }
            };
        }
        if api::api_key().is_none() {
            self.open_setup();
            return Err(api::MISSING_API_KEY.to_string());
        }
        self.start_agent_background(false);
        Err(AGENT_STILL_STARTING.to_string())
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
        let configured_models = configured_model_ids(&OpenCodeConfigInput {
            default_model: self.model.clone(),
            extra_models: self.models.clone(),
            model_overrides: model_overrides.clone(),
            ..OpenCodeConfigInput::default()
        })
        .into_iter()
        .collect();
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
            configured_models,
            version,
            handoff_warned_75: false,
        });
    }

    pub(crate) fn sync_messages_to_conv(&mut self) {
        let system = self
            .conv
            .messages
            .first()
            .filter(|entry| entry.role == history::Role::System)
            .cloned()
            .unwrap_or_else(|| history::Entry::system(&self.default_system_prompt));
        let mut entries = vec![system];
        for msg in &self.messages {
            match msg.kind {
                Kind::User => entries.push(history::Entry::user(msg.body.clone())),
                Kind::Assistant if !msg.pending => {
                    if msg.body.trim().is_empty() && msg.reasoning.trim().is_empty() {
                        continue;
                    }
                    let mut assistant = history::Entry::assistant(msg.body.clone(), msg.partial);
                    assistant.reasoning = msg.reasoning.clone();
                    assistant.tokens_in = msg.tokens_in;
                    assistant.tokens_out = msg.tokens_out;
                    assistant.tokens_cached = msg.tokens_cached;
                    entries.push(assistant);
                }
                _ => {}
            }
        }
        self.conv.model = self.model.clone();
        self.conv.effort = self.effort.clone();
        self.conv.messages = entries;
        self.save_conv_if_started();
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
        let carries_context =
            build_chat_to_agent_context(&self.messages, self.agent_synced_msg_count).is_some();
        self.agent.mode = mode;
        self.cache_width = 0;
        if carries_context {
            self.toast(format!("Mode: {} (context carried over)", mode.badge()));
        } else {
            self.toast(format!("Mode: {}", mode.badge()));
        }
    }

    pub fn enter_chat_mode(&mut self) {
        self.agent_auto_fallback = false;
        if !self.agent.mode.is_agent() {
            return;
        }
        if self.streaming {
            self.abort_agent();
        }
        self.agent_op_gen = self.agent_op_gen.wrapping_add(1);
        self.agent.pending_permissions.clear();
        self.agent.active_question = None;
        self.pending_questions.clear();
        self.agent.question_state = QuestionPromptState::default();
        self.sync_messages_to_conv();
        self.agent_synced_msg_count = self.messages.len();
        self.last_agent_synced_before_send = None;
        self.agent.mode = AgentMode::Chat;
        self.cache_width = 0;
        self.toast("Mode: CHAT (Agent disabled; context preserved)");
    }

    pub(crate) fn restart_agent_preserving_session(&mut self, preserved_sid: Option<String>) {
        self.shutdown_agent();
        self.agent.session_id = preserved_sid;
        if self.agent.mode.is_agent() {
            if let Err(err) = self.ensure_agent_started() {
                self.push(Message::error(err));
            }
        }
    }

    pub fn set_permission_policy(&mut self, policy: PermissionPolicy) {
        self.agent.policy = policy;
        if let Err(err) = history::save_settings(&serde_json::json!({
            "permission_policy": policy.as_str(),
        })) {
            self.push(Message::error(format!(
                "Could not save permission policy: {err}"
            )));
            return;
        }
        let has_proc = self
            .agent_rt
            .as_ref()
            .is_some_and(|rt| rt.process.is_some());
        if has_proc {
            if self.streaming {
                self.push(Message::note(format!(
                    "Permissions: {} (run /harness restart after turn).",
                    policy.as_str()
                )));
            } else {
                let preserved_sid = self.agent.session_id.clone();
                self.restart_agent_preserving_session(preserved_sid);
                self.push(Message::note(format!(
                    "Permissions: {} (harness restarted).",
                    policy.as_str()
                )));
            }
        } else {
            self.push(Message::note(format!("Permissions: {}.", policy.as_str())));
        }
    }

    pub fn restart_agent_harness(&mut self) {
        let preserved_sid = self.agent.session_id.clone();
        self.shutdown_agent();
        self.agent.session_id = preserved_sid;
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
        self.agent_auto_fallback = false;
        self.agent_op_gen = self.agent_op_gen.wrapping_add(1);
        if let Some(job) = self.agent_startup_job.take() {
            job.abort();
        }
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
        if self.agent.mode.is_agent() {
            if let Some(msg) = self.pending_assistant() {
                msg.pending = false;
                if assistant_has_content(msg) {
                    msg.partial = true;
                } else {
                    msg.kind = Kind::Note;
                    msg.body = "Agent harness stopped.".into();
                }
            }
            self.streaming = false;
            self.interrupt_pending = false;
            self.discard_queue();
        }
        self.agent.pending_permissions.clear();
        self.agent.active_question = None;
        self.pending_questions.clear();
        self.agent.question_state = QuestionPromptState::default();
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
        let mut any = false;
        if self
            .agent_startup_job
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
        {
            if let Some(job) = self.agent_startup_job.take() {
                let auto_fallback = self.agent_auto_fallback;
                self.agent_auto_fallback = false;
                match self.rt.block_on(job) {
                    Ok(Ok(bundle)) => {
                        self.install_agent_bundle(bundle);
                        self.pump_agent_queue();
                    }
                    Ok(Err(err)) => {
                        if auto_fallback {
                            self.agent.mode = AgentMode::Chat;
                            self.agent.status = HarnessStatus::Stopped;
                            self.toast(format!("Agent unavailable — using Chat mode ({err})"));
                        } else {
                            self.agent.status = HarnessStatus::Error(err.clone());
                            self.push(Message::error(err));
                        }
                    }
                    Err(err) => {
                        let msg = format!("Agent startup failed: {err}");
                        if auto_fallback {
                            self.agent.mode = AgentMode::Chat;
                            self.agent.status = HarnessStatus::Stopped;
                            self.toast(format!("Agent unavailable — using Chat mode ({msg})"));
                        } else {
                            self.agent.status = HarnessStatus::Error(msg.clone());
                            self.push(Message::error(msg));
                        }
                    }
                }
                any = true;
            }
        }
        let (events, usage_events, ops) = {
            let Some(ref mut rt) = self.agent_rt else {
                return any;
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
        if !events.is_empty() || !usage_events.is_empty() || !ops.is_empty() {
            any = true;
        }
        for op in ops {
            self.on_agent_op(op);
        }
        for ev in usage_events {
            self.on_proxy_usage(ev);
        }
        for ev in events {
            self.on_agent_event(ev);
        }
        any
    }

    fn on_agent_op(&mut self, op: AgentOp) {
        match op {
            AgentOp::PromptFailed(err) => {
                if !self.agent.mode.is_agent() {
                    self.last_agent_synced_before_send = None;
                    return;
                }
                if let Some(prev) = self.last_agent_synced_before_send.take() {
                    self.agent_synced_msg_count = prev.min(self.messages.len());
                }
                if let Some(message) = self.pending_assistant() {
                    message.pending = false;
                    if !assistant_has_content(message) {
                        message.kind = Kind::Error;
                        message.body = err.clone();
                    } else {
                        message.partial = true;
                        self.push(Message::error(err));
                    }
                } else {
                    self.push(Message::error(err));
                }
                self.streaming = false;
                self.agent.compacting = false;
                self.agent.status = self.ready_harness_status();
                self.discard_queue();
                self.cache_stable = usize::MAX;
                self.cache_width = 0;
            }
            AgentOp::SessionsLoaded(Ok(sessions)) => {
                self.agent.sessions = sessions;
                self.session_picker_selected =
                    self.session_picker_selected.min(self.agent.sessions.len());
            }
            AgentOp::SessionsLoaded(Err(err)) => {
                self.toast(format!("Could not refresh sessions: {err}"));
            }
            AgentOp::SessionActivated {
                gen,
                summary,
                messages,
                diffs,
                note,
            } => {
                if gen != self.agent_op_gen || !self.agent.mode.is_agent() {
                    return;
                }
                self.load_agent_session_view(summary, messages, diffs);
                if let Some(msg) = note {
                    self.push(Message::note(msg));
                }
            }
            AgentOp::SessionDeleted { session_id, result } => match result {
                Ok(()) => {
                    self.agent.sessions.retain(|s| s.id != session_id);
                    self.session_picker_selected =
                        self.session_picker_selected.min(self.agent.sessions.len());
                    if self.agent.session_id.as_deref() == Some(session_id.as_str()) {
                        self.reset_agent_canvas();
                    }
                    self.push(Message::note("Agent session deleted."));
                }
                Err(err) => self.push(Message::error(err)),
            },
            AgentOp::Reverted {
                gen,
                result:
                    Ok(RevertPayload {
                        restored_prompt,
                        remaining,
                        diffs,
                    }),
            } => {
                if gen != self.agent_op_gen || !self.agent.mode.is_agent() {
                    return;
                }
                self.apply_agent_messages_and_diffs(remaining, diffs);
                self.recompute_agent_gauge_from_messages();
                if let Some(prompt) = restored_prompt {
                    let clean = strip_chat_handoff_wrapper(&prompt).to_string();
                    self.input = clean;
                    self.cursor = self.input.chars().count();
                    self.input_view_scroll = 0;
                    self.clear_input_selection();
                }
                self.clear_selection();
                self.expanded_code.clear();
                self.expanded_tools.clear();
                self.expanded_diffs.clear();
                self.expanded_reasoning.clear();
                self.push(Message::note(
                    "Last turn reverted. Prompt restored to input.",
                ));
            }
            AgentOp::Reverted {
                gen,
                result: Err(err),
            } => {
                if gen == self.agent_op_gen && self.agent.mode.is_agent() {
                    self.push(Message::error(err));
                }
            }
            AgentOp::RegenReady {
                gen,
                prompt,
                remaining,
                diffs,
            } => {
                if gen != self.agent_op_gen || !self.agent.mode.is_agent() {
                    return;
                }
                self.apply_agent_messages_and_diffs(remaining, diffs);
                self.recompute_agent_gauge_from_messages();
                self.cache_width = 0;
                self.send_agent_prompt(prompt);
            }
            AgentOp::HandoffReady { summary, session } => {
                self.start_handoff_turn(summary, session);
            }
            AgentOp::PermissionDenied { request, err } => {
                self.agent.pending_permissions.push_front(request);
                self.push(Message::error(err));
            }
            AgentOp::QuestionFailed {
                request,
                answers,
                err,
            } => {
                let _answers = answers;
                self.restore_agent_question(request);
                self.push(Message::error(err));
            }
            AgentOp::OperationFailed(err) => {
                self.push(Message::error(err));
            }
        }
    }

    pub(super) fn recompute_agent_gauge_from_messages(&mut self) {
        let window = self
            .agent_rt
            .as_ref()
            .map(|rt| api::context_window_for_with_overrides(&self.model, &rt.model_overrides))
            .unwrap_or_else(|| api::context_window_for(&self.model));
        let used = self
            .messages
            .iter()
            .rev()
            .find(|m| m.tokens_in.is_some())
            .map(|last| {
                last.tokens_in
                    .unwrap_or(0)
                    .saturating_add(last.tokens_out.unwrap_or(0))
            })
            .unwrap_or(0);
        self.agent.gauge = ContextGauge {
            used_tokens: used,
            window_tokens: window,
        };
    }

    pub(crate) fn reset_agent_canvas(&mut self) {
        if self.streaming && self.agent.mode.is_agent() {
            self.streaming = false;
        }
        self.agent_hold_events = false;
        self.pending_user = None;
        self.messages.clear();
        self.message_queue.clear();
        self.interrupt_pending = false;
        self.agent.session_id = None;
        self.clear_transient_session_state();
        self.conv = self.new_conversation();
        self.scroll = 0;
        self.stick = true;
        self.notify_ready = false;
        self.agent_synced_msg_count = 0;
        self.last_agent_synced_before_send = None;
        self.cache_stable = usize::MAX;
        self.cache_width = 0;
    }

    pub(super) fn apply_agent_messages_and_diffs(
        &mut self,
        agent_messages: Vec<AgentMessage>,
        diffs: Vec<FileDiff>,
    ) {
        self.messages.clear();
        self.agent.tools.clear();
        self.agent.subagents.clear();
        for msg in agent_messages {
            match msg.role {
                AgentRole::User => {
                    let text = strip_chat_handoff_wrapper(&msg.text);
                    self.messages.push(Message::user(text));
                }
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
                    assistant.tools = msg.tools.clone();
                    assistant.subagents = msg.subagents.clone();
                    self.messages.push(assistant);
                    self.agent.tools.extend(msg.tools);
                    self.agent.subagents.extend(msg.subagents);
                }
            }
        }
        if !diffs.is_empty() {
            if let Some(last) = self
                .messages
                .iter_mut()
                .rev()
                .find(|m| m.kind == Kind::Assistant)
            {
                last.diffs = diffs.clone();
            }
        }
        self.agent.diffs = diffs;
        self.agent_synced_msg_count = self.messages.len();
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
        self.recompute_agent_gauge_from_messages();
    }

    fn active_assistant_mut(&mut self) -> &mut Message {
        if let Some(pos) = self
            .messages
            .iter()
            .rposition(|m| m.kind == Kind::Assistant && m.pending)
        {
            return &mut self.messages[pos];
        }
        if self
            .messages
            .last()
            .is_some_and(|m| m.kind == Kind::Assistant)
        {
            return self.messages.last_mut().expect("last assistant");
        }
        self.messages.push(Message::assistant());
        self.messages.last_mut().expect("pushed assistant")
    }

    pub fn on_agent_event(&mut self, event: AgentEvent) {
        let in_agent = self.agent.mode.is_agent();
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
                if in_agent && self.agent.session_id.is_none() {
                    self.agent.session_id = Some(summary.id.clone());
                }
                upsert_session(&mut self.agent.sessions, summary);
            }
            AgentEvent::SessionUpdated(summary) => {
                upsert_session(&mut self.agent.sessions, summary);
            }
            AgentEvent::SessionDeleted { session_id } => {
                self.agent.sessions.retain(|s| s.id != session_id);
                self.session_picker_selected =
                    self.session_picker_selected.min(self.agent.sessions.len());
                if self.agent.session_id.as_deref() == Some(session_id.as_str()) {
                    self.reset_agent_canvas();
                }
            }
            AgentEvent::SessionBusy { session_id } => {
                if self.agent_hold_events || !in_agent || !self.matches_active_session(&session_id)
                {
                    return;
                }
                self.agent.status = HarnessStatus::Busy;
                self.streaming = true;
            }
            AgentEvent::SessionIdle { session_id } => {
                if !in_agent || !self.matches_active_session(&session_id) {
                    return;
                }
                self.agent_hold_events = false;
                for sub in &mut self.agent.subagents {
                    if sub.status == crate::harness::types::ToolCallStatus::Running {
                        sub.status = crate::harness::types::ToolCallStatus::Completed;
                    }
                }
                if let Some(message) = self.pending_assistant() {
                    message.pending = false;
                    for sub in &mut message.subagents {
                        if sub.status == crate::harness::types::ToolCallStatus::Running {
                            sub.status = crate::harness::types::ToolCallStatus::Completed;
                        }
                    }
                }
                self.streaming = false;
                self.agent.compacting = false;
                self.agent.status = self.ready_harness_status();
                self.agent_synced_msg_count = self.messages.len();
                self.last_agent_synced_before_send = None;
                if !self.stick {
                    self.notify_ready = true;
                }
                self.cache_stable = usize::MAX;
                self.cache_width = 0;

                self.pump_agent_queue();
            }
            AgentEvent::SessionCompacting { session_id } => {
                if !in_agent || !self.matches_active_session(&session_id) {
                    return;
                }
                self.agent.compacting = true;
                self.agent.status = HarnessStatus::Compacting;
                self.toast("Compacting context…");
            }
            AgentEvent::SessionCompacted { session_id } => {
                if !in_agent || !self.matches_active_session(&session_id) {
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
                if !in_agent || !self.matches_active_session(&session_id) {
                    return;
                }
                let round_diffs: Vec<FileDiff> = diffs
                    .iter()
                    .filter(|d| !self.agent.diffs.contains(d))
                    .cloned()
                    .collect();
                self.agent.diffs = diffs;
                let attach =
                    if round_diffs.is_empty() && self.messages.iter().all(|m| m.diffs.is_empty()) {
                        self.agent.diffs.clone()
                    } else {
                        round_diffs
                    };
                if !attach.is_empty() {
                    let prefer_prior = self
                        .messages
                        .iter()
                        .rposition(|m| m.kind == Kind::Assistant && m.pending)
                        .and_then(|pos| {
                            let cur = &self.messages[pos];
                            if cur.tools.is_empty() && cur.body.trim().is_empty() {
                                self.messages[..pos]
                                    .iter()
                                    .rposition(|m| m.kind == Kind::Assistant && !m.pending)
                            } else {
                                None
                            }
                        });
                    let target = match prefer_prior {
                        Some(idx) => &mut self.messages[idx],
                        None => self.active_assistant_mut(),
                    };
                    for diff in attach {
                        upsert_diff(&mut target.diffs, diff);
                    }
                }
                self.cache_stable = usize::MAX;
                self.cache_width = 0;
            }
            AgentEvent::TextDelta {
                session_id, delta, ..
            } => {
                if self.agent_hold_events
                    || !in_agent
                    || !self.matches_active_session(&session_id)
                    || delta.is_empty()
                {
                    return;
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
                    self.push_turn_before_queued(Message::assistant(), None);
                }
                if let Some(message) = self.pending_assistant() {
                    message.body.push_str(&delta);
                }
                self.stick_if_needed();
            }
            AgentEvent::ReasoningDelta {
                session_id, delta, ..
            } => {
                if self.agent_hold_events
                    || !in_agent
                    || !self.matches_active_session(&session_id)
                    || delta.is_empty()
                {
                    return;
                }
                if self.reasoning_start.is_none() {
                    self.reasoning_start = Some(Instant::now());
                }
                if let Some(r_start) = self.reasoning_start {
                    self.reasoning_elapsed_secs = Some(r_start.elapsed().as_secs_f32());
                }
                if self.pending_assistant().is_none() {
                    self.push_turn_before_queued(Message::assistant(), None);
                }
                if let Some(message) = self.pending_assistant() {
                    message.reasoning.push_str(&delta);
                }
                self.stick_if_needed();
            }
            AgentEvent::ToolUpdated { session_id, tool } => {
                if self.agent_hold_events || !in_agent || !self.matches_active_session(&session_id)
                {
                    return;
                }
                upsert_tool(&mut self.agent.tools, tool.clone());
                upsert_tool(&mut self.active_assistant_mut().tools, tool);
                self.cache_stable = usize::MAX;
                self.cache_width = 0;
                self.stick_if_needed();
            }
            AgentEvent::SubagentUpdated {
                session_id,
                subagent,
            } => {
                if !in_agent || !self.matches_active_session(&session_id) {
                    return;
                }
                upsert_subagent(&mut self.agent.subagents, subagent.clone());
                upsert_subagent(&mut self.active_assistant_mut().subagents, subagent);
                self.cache_stable = usize::MAX;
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
                if !in_agent || !self.matches_active_session(&session_id) {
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
                    self.cache_stable = usize::MAX;
                    self.cache_width = 0;
                    // When no proxy is attached (e.g., offline unit tests), track step stats here.
                    let proxy_tracks_usage =
                        self.agent_rt.as_ref().is_some_and(|rt| rt.proxy.is_some());
                    if !proxy_tracks_usage {
                        self.session_in = self.session_in.saturating_add(tokens_in);
                        self.session_out = self.session_out.saturating_add(tokens_out);
                        self.session_cached = self.session_cached.saturating_add(tokens_cached);
                        self.session_cost_tracked = true;
                        if !api::is_free_model(&self.model) {
                            if cost > 0.0 {
                                self.session_cost += cost;
                            } else {
                                self.session_cost += api::rates_for(&self.model).cost(
                                    tokens_in,
                                    tokens_out,
                                    tokens_cached,
                                );
                            }
                        }
                    }
                    let window = self
                        .agent_rt
                        .as_ref()
                        .map(|rt| {
                            api::context_window_for_with_overrides(&self.model, &rt.model_overrides)
                        })
                        .unwrap_or_else(|| api::context_window_for(&self.model));
                    self.agent.gauge = ContextGauge {
                        used_tokens: tokens_in.saturating_add(tokens_out),
                        window_tokens: window,
                    };
                    self.maybe_toast_handoff_75();
                }
            }
            AgentEvent::PermissionAsked(req) => {
                if !in_agent || !self.matches_active_session(&req.session_id) {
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
                if !in_agent {
                    return;
                }
                self.agent
                    .pending_permissions
                    .retain(|req| req.id != request_id);
            }
            AgentEvent::QuestionAsked(req) => {
                if !in_agent || !self.matches_active_session(&req.session_id) {
                    return;
                }
                if let Some(ref active) = self.agent.active_question {
                    if active.id != req.id && !self.pending_questions.iter().any(|q| q.id == req.id)
                    {
                        self.pending_questions.push_back(req);
                    }
                    return;
                }
                self.activate_question(req);
            }
            AgentEvent::QuestionResolved { request_id, .. } => {
                if !in_agent {
                    return;
                }
                self.pending_questions.retain(|q| q.id != request_id);
                if self
                    .agent
                    .active_question
                    .as_ref()
                    .is_some_and(|q| q.id == request_id)
                {
                    self.agent.active_question = None;
                    self.agent.question_state = QuestionPromptState::default();
                    self.promote_next_question();
                }
            }
            AgentEvent::Error {
                session_id,
                message,
            } => {
                if !in_agent {
                    return;
                }
                if let Some(sid) = session_id {
                    if !self.matches_active_session(&sid) {
                        return;
                    }
                }
                if message.starts_with("Retrying (attempt ") {
                    self.streaming = true;
                    self.agent.status = HarnessStatus::Busy;
                    self.toast(message);
                    return;
                }
                if let Some(msg) = self.pending_assistant() {
                    msg.pending = false;
                    if assistant_has_content(msg) {
                        msg.partial = true;
                    }
                }
                self.streaming = false;
                self.agent.compacting = false;
                self.agent.status = self.ready_harness_status();
                self.discard_queue();
                self.cache_stable = usize::MAX;
                self.cache_width = 0;
                self.push(Message::error(message));
            }
            AgentEvent::Disconnected { reason } => {
                let already_errored = matches!(self.agent.status, HarnessStatus::Error(_));
                self.agent.status = HarnessStatus::Error(reason.clone());
                if !in_agent || already_errored {
                    return;
                }
                if let Some(msg) = self.pending_assistant() {
                    msg.pending = false;
                    if assistant_has_content(msg) {
                        msg.partial = true;
                    }
                }
                self.streaming = false;
                self.agent.compacting = false;
                self.discard_queue();
                self.cache_stable = usize::MAX;
                self.cache_width = 0;
                self.push(Message::error(format!(
                    "Agent event stream disconnected: {reason}"
                )));
            }
        }
    }

    fn activate_question(&mut self, req: crate::harness::types::QuestionRequest) {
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

    fn restore_agent_question(&mut self, request: QuestionRequest) {
        if self.agent.active_question.is_some() {
            self.pending_questions.push_front(request);
        } else {
            self.activate_question(request);
        }
    }

    fn promote_next_question(&mut self) {
        if self.agent.active_question.is_none() {
            if let Some(next) = self.pending_questions.pop_front() {
                self.activate_question(next);
            }
        }
    }

    fn maybe_toast_handoff_75(&mut self) {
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

    pub fn on_proxy_usage(&mut self, event: ProxyUsageEvent) {
        if !self.agent.mode.is_agent() {
            return;
        }
        let cached = event.cached_tokens.unwrap_or(0);
        let effective_model = if event.model.trim().is_empty() {
            self.model.as_str()
        } else {
            event.model.as_str()
        };
        let overrides = self.agent_rt.as_ref().map(|rt| &rt.model_overrides);
        let rates = match overrides {
            Some(ov) => api::rates_for_with_overrides(effective_model, ov),
            None => api::rates_for(effective_model),
        };
        let window_tokens = match overrides {
            Some(ov) => api::context_window_for_with_overrides(effective_model, ov),
            None => api::context_window_for(effective_model),
        };
        self.session_in = self.session_in.saturating_add(event.prompt_tokens);
        self.session_out = self.session_out.saturating_add(event.completion_tokens);
        if cached > 0 {
            self.session_cached = self.session_cached.saturating_add(cached);
        }
        self.session_cost += rates.cost(event.prompt_tokens, event.completion_tokens, cached);
        self.session_cost_tracked = true;
        let used = event.prompt_tokens.saturating_add(event.completion_tokens);
        let is_aux_shrink = self.streaming
            && self.agent.gauge.used_tokens > 0
            && used.saturating_mul(2) < self.agent.gauge.used_tokens;
        if !is_aux_shrink {
            self.agent.gauge = ContextGauge {
                used_tokens: used,
                window_tokens,
            };
            let skip_unscoped = event.request_id.is_some()
                && !self.streaming
                && !self
                    .messages
                    .iter()
                    .any(|m| m.kind == Kind::Assistant && m.pending);
            if !skip_unscoped {
                if let Some(message) = self
                    .messages
                    .iter_mut()
                    .rev()
                    .find(|m| m.kind == Kind::Assistant)
                {
                    let smaller_aux = !self.streaming
                        && message
                            .tokens_in
                            .is_some_and(|prev| event.prompt_tokens < prev);
                    if !smaller_aux {
                        message.tokens_in = Some(event.prompt_tokens);
                        message.tokens_out = Some(event.completion_tokens);
                        message.tokens_cached = event.cached_tokens;
                    }
                }
            }
            self.cache_stable = usize::MAX;
            self.cache_width = 0;
        }
        self.maybe_toast_handoff_75();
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

    pub(super) fn send_agent_prompt(&mut self, text: String) -> bool {
        self.launch_agent_prompt(text, true)
    }

    fn pump_agent_queue(&mut self) {
        let Some(next_text) = self.message_queue.pop_front() else {
            return;
        };
        if self.launch_agent_prompt(next_text.clone(), false) {
            if let Some(pos) = self
                .messages
                .iter()
                .position(|m| m.kind == Kind::Queued && m.body == next_text)
            {
                self.messages.remove(pos);
            }
        } else {
            self.message_queue.push_front(next_text);
        }
    }

    fn launch_agent_prompt(&mut self, text: String, enqueue_if_deferred: bool) -> bool {
        if self.streaming {
            return false;
        }
        if self.agent_hold_events {
            if enqueue_if_deferred {
                self.queue_outgoing(text);
            }
            return false;
        }
        if let Err(err) = self.ensure_agent_started() {
            if err == AGENT_STILL_STARTING {
                if enqueue_if_deferred {
                    self.queue_outgoing(text);
                }
            } else {
                self.push(Message::error(err));
            }
            return false;
        }
        if enqueue_if_deferred && !self.message_queue.is_empty() {
            self.queue_outgoing(text);
            self.pump_agent_queue();
            return false;
        }
        if self.history.last().map(String::as_str) != Some(text.as_str()) {
            self.history.push(text.clone());
        }
        self.agent_op_gen = self.agent_op_gen.wrapping_add(1);
        if self.agent.session_id.is_none() {
            let client = match self.agent_rt.as_ref() {
                Some(rt) => rt.client.clone(),
                None => return false,
            };
            match self.rt.block_on(client.create_session(None)) {
                Ok(summary) => {
                    self.agent.session_id = Some(summary.id.clone());
                    upsert_session(&mut self.agent.sessions, summary);
                }
                Err(err) => {
                    self.push(Message::error(err));
                    return false;
                }
            }
        }
        let prior_context =
            build_chat_to_agent_context(&self.messages, self.agent_synced_msg_count);
        let wire_text = match prior_context {
            Some(ctx) => format!("{ctx}\n\n{text}"),
            None => text.clone(),
        };
        let req = self.build_agent_prompt_request(wire_text);
        let Some(sid) = self.agent.session_id.clone() else {
            return false;
        };
        let (client, op_tx) = {
            let Some(rt) = self.agent_rt.as_ref() else {
                return false;
            };
            (rt.client.clone(), rt.op_tx.clone())
        };
        self.last_agent_synced_before_send = Some(self.agent_synced_msg_count);
        let after = self.push_turn_before_queued(Message::user(text), Some(Message::assistant()));
        self.agent_synced_msg_count = after;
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
        let job = self.rt.spawn(async move {
            if let Err(err) = client.send_prompt(&sid, req).await {
                let _ = op_tx.send(AgentOp::PromptFailed(err));
            }
        });
        if let Some(rt) = self.agent_rt.as_mut() {
            rt.pending_ops.push(job);
        }
        true
    }

    pub(super) fn abort_agent(&mut self) {
        self.agent_hold_events = true;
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
            if !assistant_has_content(message) {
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
        let op_gen = self.agent_op_gen;
        let Some(ref mut rt) = self.agent_rt else {
            self.push(Message::note("Started a fresh Agent session."));
            return;
        };
        let client = rt.client.clone();
        let op_tx = rt.op_tx.clone();
        let job = self.rt.spawn(async move {
            match client.create_session(None).await {
                Ok(summary) => {
                    let _ = op_tx.send(AgentOp::SessionActivated {
                        gen: op_gen,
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
        self.agent_op_gen = self.agent_op_gen.wrapping_add(1);
        let op_gen = self.agent_op_gen;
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
                gen: op_gen,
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
            self.session_picker_selected =
                self.session_picker_selected.min(self.agent.sessions.len());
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
        if self.streaming {
            self.abort_agent();
        }
        let Some(sid) = self.agent.session_id.clone() else {
            self.push(Message::error("No active Agent session to fork."));
            return;
        };
        self.agent_op_gen = self.agent_op_gen.wrapping_add(1);
        let op_gen = self.agent_op_gen;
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
                gen: op_gen,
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
        self.agent_op_gen = self.agent_op_gen.wrapping_add(1);
        let op_gen = self.agent_op_gen;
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
                    let _ = op_tx.send(AgentOp::Reverted {
                        gen: op_gen,
                        result: Err(err),
                    });
                    return;
                }
            };
            let Some(last_user) = msgs.iter().rev().find(|m| m.role == AgentRole::User) else {
                let _ = op_tx.send(AgentOp::Reverted {
                    gen: op_gen,
                    result: Err("There is no turn to undo in this Agent session.".to_string()),
                });
                return;
            };
            let user_id = last_user.id.clone();
            let user_text = last_user.text.clone();
            if let Err(err) = client.revert(&sid, &user_id).await {
                let _ = op_tx.send(AgentOp::Reverted {
                    gen: op_gen,
                    result: Err(err),
                });
                return;
            }
            let remaining = client.get_messages(&sid).await.unwrap_or_default();
            let diffs = client.get_diff(&sid, None).await.unwrap_or_default();
            let _ = op_tx.send(AgentOp::Reverted {
                gen: op_gen,
                result: Ok(RevertPayload {
                    restored_prompt: Some(user_text),
                    remaining,
                    diffs,
                }),
            });
        });
        rt.pending_ops.push(job);
    }

    pub fn reply_agent_permission(&mut self, decision: PermissionDecision) {
        let Some(req) = self.agent.pending_permissions.pop_front() else {
            return;
        };
        let (client, op_tx) = {
            let Some(rt) = self.agent_rt.as_ref() else {
                self.agent.pending_permissions.push_front(req);
                return;
            };
            (rt.client.clone(), rt.op_tx.clone())
        };
        let job = self.rt.spawn(async move {
            if let Err(err) = client
                .reply_permission(&req.session_id, &req.id, decision, None)
                .await
            {
                let _ = op_tx.send(AgentOp::PermissionDenied { request: req, err });
            }
        });
        if let Some(rt) = self.agent_rt.as_mut() {
            rt.pending_ops.push(job);
        }
    }

    pub fn submit_agent_question_answer(&mut self) {
        let Some(ref req) = self.agent.active_question else {
            return;
        };
        let q_idx = self.agent.question_state.question_index;
        let Some(q) = req.questions.get(q_idx) else {
            self.agent.active_question = None;
            self.agent.question_state = QuestionPromptState::default();
            self.promote_next_question();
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

        let request = req.clone();
        let request_id = request.id.clone();
        let answers = std::mem::take(&mut self.agent.question_state.answers);
        self.agent.active_question = None;
        self.agent.question_state = QuestionPromptState::default();
        self.promote_next_question();

        let (client, op_tx) = {
            let Some(rt) = self.agent_rt.as_ref() else {
                self.restore_agent_question(request);
                return;
            };
            (rt.client.clone(), rt.op_tx.clone())
        };
        let answers_sent = answers.clone();
        let job = self.rt.spawn(async move {
            if let Err(err) = client
                .reply_question(&request.session_id, &request_id, answers_sent)
                .await
            {
                let _ = op_tx.send(AgentOp::QuestionFailed {
                    request,
                    answers,
                    err,
                });
            }
        });
        if let Some(rt) = self.agent_rt.as_mut() {
            rt.pending_ops.push(job);
        }
    }

    pub fn reject_agent_question(&mut self) {
        let Some(req) = self.agent.active_question.take() else {
            return;
        };
        self.agent.question_state = QuestionPromptState::default();
        self.promote_next_question();
        let (client, op_tx) = {
            let Some(rt) = self.agent_rt.as_ref() else {
                self.restore_agent_question(req);
                return;
            };
            (rt.client.clone(), rt.op_tx.clone())
        };
        let job = self.rt.spawn(async move {
            if let Err(err) = client.reject_question(&req.session_id, &req.id).await {
                let _ = op_tx.send(AgentOp::OperationFailed(err));
            }
        });
        if let Some(rt) = self.agent_rt.as_mut() {
            rt.pending_ops.push(job);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::types::{
        AgentEvent, AgentMessage, AgentMode, AgentRole, FileDiff, PermissionDecision,
        PermissionRequest, QuestionItem, QuestionOption, QuestionRequest, SubagentItem,
        ToolCallItem, ToolCallStatus,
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
            prompt_tokens: 800_000,
            completion_tokens: 1_000,
            cached_tokens: Some(50_000),
            request_id: None,
        });
        assert_eq!(app.session_in, base_in + 800_000);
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
            request_id: None,
        });
        assert!(app.toast_text().is_none());
    }

    #[test]
    fn permission_and_question_modal_key_handlers_and_fold_clicks() {
        use crossterm::event::{
            Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
        };

        let mut app = dummy_app();
        let client = OpenCodeClient::new("http://127.0.0.1:9", reqwest::Client::new());
        let (_tx, rx) = unbounded_channel();
        app.attach_agent_client(client, None, rx, "1.19.5", BTreeMap::new());
        app.agent.mode = AgentMode::Build;
        app.agent.session_id = Some("ses_1".into());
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

    #[test]
    fn chat_and_agent_modes_carry_conversation_context_cleanly() {
        let mut app = App::demo().expect("demo");
        let client = OpenCodeClient::new("http://127.0.0.1:9", reqwest::Client::new());
        let (_tx, rx) = unbounded_channel();
        app.attach_agent_client(client, None, rx, "1.19.5", BTreeMap::new());
        app.agent.session_id = Some("ses_ctx".into());

        // Turn completed in Chat mode first.
        app.seed_turn(
            "We need a Python fibonacci helper.",
            "Sure, I can draft `fib(n)` first.",
            "",
        );

        // Switching to Agent builds carry-over context from unsynced Chat turns.
        let carried = build_chat_to_agent_context(&app.messages, app.agent_synced_msg_count)
            .expect("expected carry-over context");
        assert!(carried.contains("User: We need a Python fibonacci helper."));
        assert!(carried.contains("Assistant: Sure, I can draft `fib(n)` first."));

        // Sending in Agent keeps UI prompt clean and updates agent_synced_msg_count so it is not repeated.
        app.enter_agent_mode(AgentMode::Build);
        app.send_agent_prompt("Now write it into fib.py".into());
        assert_eq!(app.messages[2].body, "Now write it into fib.py");
        assert!(app.agent_synced_msg_count >= 3);
        assert!(build_chat_to_agent_context(&app.messages, app.agent_synced_msg_count).is_none());

        // Finish agent response and modify workspace diff, then turn Agent off via `/agent off`.
        app.on_agent_event(AgentEvent::TextDelta {
            session_id: "ses_ctx".into(),
            message_id: "m1".into(),
            part_id: "p1".into(),
            delta: "Wrote fib.py and ran tests.".into(),
        });
        app.on_agent_event(AgentEvent::SessionDiff {
            session_id: "ses_ctx".into(),
            diffs: vec![FileDiff {
                file: "fib.py".into(),
                patch: "+def fib(n): ...".into(),
                additions: 5,
                deletions: 0,
                status: Some("added".into()),
            }],
        });
        app.on_agent_event(AgentEvent::SessionIdle {
            session_id: "ses_ctx".into(),
        });

        app.command("/agent off");
        assert!(!app.agent.mode.is_agent());
        // History and Chat transcript retain all turns plus workspace file context.
        assert!(app
            .conv
            .messages
            .iter()
            .any(|e| e.content.contains("Wrote fib.py")));
        let chat_payload = app.transcript();
        let sys = chat_payload[0]["content"].as_str().unwrap();
        assert!(sys.contains("fib.py (+5/-0)"));
        let all_payload_text: String = chat_payload
            .iter()
            .filter_map(|v| v["content"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(all_payload_text.contains("Now write it into fib.py"));
        assert!(all_payload_text.contains("Wrote fib.py and ran tests."));

        // Follow-up Chat turn carries back into Agent cleanly when re-enabled.
        app.seed_turn(
            "Should fib raise on negative inputs?",
            "Yes, raise ValueError.",
            "",
        );
        let delta = build_chat_to_agent_context(&app.messages, app.agent_synced_msg_count)
            .expect("expected new chat delta");
        assert!(!delta.contains("fibonacci helper"));
        assert!(delta.contains("Should fib raise on negative inputs?"));
        assert!(delta.contains("Yes, raise ValueError."));
    }

    #[test]
    fn permissions_default_ask_and_choice_menu_workflow() {
        assert_eq!(
            crate::harness::config::parse_permission_policy(&serde_json::json!({})),
            PermissionPolicy::Ask
        );

        let mut app = App::demo().expect("demo");
        assert_eq!(app.agent.policy, PermissionPolicy::Ask);

        app.command("/permissions");
        assert_eq!(app.choice_menu, Some(crate::app::ChoiceMenu::Permissions));
        let opts = app.choice_options(crate::app::ChoiceMenu::Permissions);
        assert_eq!(opts.len(), 3);
        assert!(opts[0].0.contains("auto — "));
        assert!(opts[1].0.contains("ask — "));
        assert!(opts[2].0.contains("strict — "));

        app.execute_palette_action(crate::app::PaletteAction::SetPermissions(
            PermissionPolicy::Strict,
        ));
        assert_eq!(app.agent.policy, PermissionPolicy::Strict);
        assert_eq!(app.toast_text(), Some("Permissions: strict."));
        app.execute_palette_action(crate::app::PaletteAction::SetPermissions(
            PermissionPolicy::Auto,
        ));
        assert_eq!(app.agent.policy, PermissionPolicy::Auto);
        // Missing policy is Ask. Put that back so later tests do not see Auto or Strict.
        app.execute_palette_action(crate::app::PaletteAction::SetPermissions(
            PermissionPolicy::Ask,
        ));
        assert_eq!(app.agent.policy, PermissionPolicy::Ask);
    }

    #[test]
    fn retry_error_keeps_pending_round_intact_and_toasts() {
        let mut app = App::demo().expect("demo");
        app.agent.mode = AgentMode::Build;
        app.agent.session_id = Some("ses_retry".into());
        app.agent.status = HarnessStatus::Busy;
        app.streaming = true;
        app.messages.clear();
        app.messages.push(Message::user("run bash"));
        let mut assistant = Message::assistant();
        assistant.reasoning = "checking workspace".into();
        assistant.tools.push(ToolCallItem {
            id: "call_1".into(),
            message_id: "m_1".into(),
            tool: "bash".into(),
            title: None,
            status: ToolCallStatus::Completed,
            input_summary: "pwd".into(),
            input_detail: "{}".into(),
            output: Some("ok".into()),
            diff: None,
            error: None,
            started_ms: Some(1),
            ended_ms: Some(5),
        });
        app.messages.push(assistant);

        app.on_agent_event(AgentEvent::Error {
            session_id: Some("ses_retry".into()),
            message: "Retrying (attempt 1): The request rate quota has been reached.".into(),
        });

        assert!(app.streaming);
        assert_eq!(app.agent.status, HarnessStatus::Busy);
        assert!(app
            .toast_text()
            .is_some_and(|t| t.contains("Retrying (attempt 1)")));
        assert_eq!(app.messages.len(), 2);
        assert!(app.messages[1].pending);
        assert!(!app.messages.iter().any(|m| m.kind == Kind::Error));

        app.on_agent_event(AgentEvent::TextDelta {
            session_id: "ses_retry".into(),
            message_id: "m_1".into(),
            part_id: "p_1".into(),
            delta: "Done cleanly after retry.".into(),
        });
        app.on_agent_event(AgentEvent::SessionIdle {
            session_id: "ses_retry".into(),
        });

        assert!(!app.streaming);
        assert_eq!(app.messages.len(), 2);
        assert!(!app.messages[1].pending);
        assert_eq!(app.messages[1].tools.len(), 1);
        assert_eq!(app.messages[1].body, "Done cleanly after retry.");
    }

    #[test]
    fn free_models_always_accrue_zero_cost_in_agent_mode() {
        let mut app = App::demo().expect("demo");
        app.agent.mode = AgentMode::Build;
        app.agent.session_id = Some("ses_free".into());
        app.model = "deepseek/deepseek-v4.1-flash-1017:free".into();
        app.session_cost = 0.0;
        app.session_in = 0;
        app.session_out = 0;
        app.session_cached = 0;

        app.on_proxy_usage(ProxyUsageEvent {
            model: "deepseek/deepseek-v4.1-flash-1017:free".into(),
            prompt_tokens: 120_000,
            completion_tokens: 8_000,
            cached_tokens: Some(40_000),
            request_id: None,
        });
        assert_eq!(app.session_cost, 0.0);
        assert_eq!(app.agent.gauge.window_tokens, 1_048_576);

        app.on_proxy_usage(ProxyUsageEvent {
            model: String::new(),
            prompt_tokens: 10_000,
            completion_tokens: 1_000,
            cached_tokens: None,
            request_id: None,
        });
        assert_eq!(app.session_cost, 0.0);
        assert_eq!(app.agent.gauge.window_tokens, 1_048_576);

        app.on_agent_event(AgentEvent::StepFinished {
            session_id: "ses_free".into(),
            message_id: "m_1".into(),
            reason: "stop".into(),
            tokens_in: 50_000,
            tokens_out: 2_000,
            tokens_cached: 10_000,
            cost: 0.42,
        });
        assert_eq!(app.session_cost, 0.0);
    }

    #[test]
    fn regression_agent_mode_gates_events_rotates_canvas_and_orders_queued_turns() {
        let mut app = App::demo().expect("demo");
        app.agent.mode = AgentMode::Chat;
        app.agent.session_id = None;
        app.session_in = 0;
        app.session_cost = 0.0;
        assert!(!app.matches_active_session("ses_1"));

        app.on_agent_event(AgentEvent::TextDelta {
            session_id: "ses_1".into(),
            message_id: "m_1".into(),
            part_id: "p_1".into(),
            delta: "should ignore".into(),
        });
        app.on_proxy_usage(ProxyUsageEvent {
            model: "qwen/qwen3.8-27b".into(),
            prompt_tokens: 1000,
            completion_tokens: 500,
            cached_tokens: None,
            request_id: None,
        });
        assert!(app.messages.is_empty());
        assert_eq!(app.session_in, 0);
        assert_eq!(app.session_cost, 0.0);

        let old_id = app.conv.id.clone();
        app.reset_agent_canvas();
        assert_ne!(app.conv.id, old_id);
        assert!(app.agent.session_id.is_none());

        let client = OpenCodeClient::new("http://127.0.0.1:9", reqwest::Client::new());
        let (_tx, rx) = unbounded_channel();
        app.attach_agent_client(client, None, rx, "1.19.5", BTreeMap::new());
        app.agent.mode = AgentMode::Build;
        app.agent.session_id = Some("ses_q".into());

        app.send_agent_prompt("Turn A".into());
        app.messages.push(Message::queued("Turn B"));
        app.message_queue.push_back("Turn B".into());

        app.on_agent_event(AgentEvent::TextDelta {
            session_id: "ses_q".into(),
            message_id: "m_a".into(),
            part_id: "p_a".into(),
            delta: "Reply A".into(),
        });
        app.on_agent_event(AgentEvent::SessionIdle {
            session_id: "ses_q".into(),
        });

        assert_eq!(app.messages.len(), 4);
        assert!(app.messages[0].kind == Kind::User);
        assert_eq!(app.messages[0].body, "Turn A");
        assert!(app.messages[1].kind == Kind::Assistant);
        assert_eq!(app.messages[1].body, "Reply A");
        assert!(!app.messages[1].pending);
        assert!(app.messages[2].kind == Kind::User);
        assert_eq!(app.messages[2].body, "Turn B");
        assert!(app.messages[3].kind == Kind::Assistant);
        assert!(app.messages[3].pending);
    }

    #[test]
    fn regression_ctrl_a_does_not_approve_permission_and_questions_queue() {
        let mut app = App::demo().expect("demo");
        let client = OpenCodeClient::new("http://127.0.0.1:9", reqwest::Client::new());
        let (_tx, rx) = unbounded_channel();
        app.attach_agent_client(client, None, rx, "1.19.5", BTreeMap::new());
        app.agent.mode = AgentMode::Build;
        app.agent.session_id = Some("ses_perm".into());

        app.on_agent_event(AgentEvent::PermissionAsked(PermissionRequest {
            id: "per_1".into(),
            session_id: "ses_perm".into(),
            permission: "bash".into(),
            patterns: vec!["rm -rf /tmp/x".into()],
            always: vec![],
            filepath: None,
            command: Some("rm -rf /tmp/x".into()),
            diff: None,
            call_id: None,
        }));
        assert_eq!(app.agent.pending_permissions.len(), 1);
        app.handle(Event::Key(KeyEvent::new(
            KeyCode::Char('a'),
            KeyModifiers::CONTROL,
        )));
        assert_eq!(
            app.agent.pending_permissions.len(),
            1,
            "Ctrl+A must not trigger 'a' allow"
        );
        app.handle(Event::Key(KeyEvent::new(
            KeyCode::Char('a'),
            KeyModifiers::NONE,
        )));
        assert!(app.agent.pending_permissions.is_empty());

        app.on_agent_event(AgentEvent::QuestionAsked(QuestionRequest {
            id: "q_1".into(),
            session_id: "ses_perm".into(),
            questions: vec![QuestionItem {
                header: "First".into(),
                question: "Pick first".into(),
                options: vec![QuestionOption {
                    label: "Opt1".into(),
                    description: "".into(),
                }],
                multiple: false,
                custom: false,
            }],
            call_id: None,
        }));
        app.on_agent_event(AgentEvent::QuestionAsked(QuestionRequest {
            id: "q_2".into(),
            session_id: "ses_perm".into(),
            questions: vec![QuestionItem {
                header: "Second".into(),
                question: "Pick second".into(),
                options: vec![QuestionOption {
                    label: "Opt2".into(),
                    description: "".into(),
                }],
                multiple: false,
                custom: false,
            }],
            call_id: None,
        }));
        assert_eq!(
            app.agent.active_question.as_ref().map(|q| q.id.as_str()),
            Some("q_1")
        );
        assert_eq!(app.pending_questions.len(), 1);

        app.handle(Event::Key(KeyEvent::new(
            KeyCode::Enter,
            KeyModifiers::NONE,
        )));
        assert_eq!(
            app.agent.active_question.as_ref().map(|q| q.id.as_str()),
            Some("q_2")
        );
        assert!(app.pending_questions.is_empty());
    }

    fn one_option_question(id: &str) -> QuestionRequest {
        QuestionRequest {
            id: id.into(),
            session_id: "ses_1".into(),
            questions: vec![QuestionItem {
                header: "Mode".into(),
                question: "Pick".into(),
                options: vec![QuestionOption {
                    label: "A".into(),
                    description: String::new(),
                }],
                multiple: false,
                custom: false,
            }],
            call_id: None,
        }
    }

    #[test]
    fn abort_holds_late_text_until_the_turn_goes_idle() {
        let mut app = dummy_app();
        let client = OpenCodeClient::new("http://127.0.0.1:9", reqwest::Client::new());
        let (_tx, rx) = unbounded_channel();
        app.attach_agent_client(client, None, rx, "1.19.5", BTreeMap::new());
        app.agent.mode = AgentMode::Build;
        app.agent.session_id = Some("ses_1".into());
        app.streaming = true;
        app.messages.push(Message::user("fix"));
        let mut assistant = Message::assistant();
        assistant.body = "partial".into();
        app.messages.push(assistant);

        app.abort_agent();
        assert!(app.agent_hold_events);
        assert!(!app.streaming);
        let before = app.messages.len();
        app.on_agent_event(AgentEvent::SessionBusy {
            session_id: "ses_1".into(),
        });
        assert!(!app.streaming);
        app.on_agent_event(AgentEvent::TextDelta {
            session_id: "ses_1".into(),
            message_id: "m".into(),
            part_id: "p".into(),
            delta: " late".into(),
        });
        assert_eq!(app.messages.len(), before);
        assert!(app.messages.iter().all(|m| !m.body.contains("late")));

        app.messages.push(Message::queued("next"));
        app.message_queue.push_back("next".into());
        app.on_agent_event(AgentEvent::SessionIdle {
            session_id: "ses_1".into(),
        });
        assert!(!app.agent_hold_events);
        assert!(app.streaming);
        assert!(app
            .messages
            .iter()
            .any(|m| m.kind == Kind::User && m.body == "next"));
        assert!(!app.messages.iter().any(|m| m.kind == Kind::Queued));
        assert!(app.messages.iter().all(|m| !m.body.contains("late")));
    }

    #[test]
    fn held_prompt_is_queued_instead_of_starting() {
        let mut app = dummy_app();
        app.agent_hold_events = true;
        assert!(!app.send_agent_prompt("later".into()));
        assert!(!app.streaming);
        assert_eq!(app.message_queue.len(), 1);
        assert_eq!(app.message_queue[0], "later");
        assert!(app
            .messages
            .iter()
            .any(|m| m.kind == Kind::Queued && m.body == "later"));
    }

    #[test]
    fn a_new_prompt_waits_behind_one_already_queued() {
        let mut app = dummy_app();
        let client = OpenCodeClient::new("http://127.0.0.1:9", reqwest::Client::new());
        let (_tx, rx) = unbounded_channel();
        app.attach_agent_client(client, None, rx, "1.19.5", BTreeMap::new());
        app.agent.mode = AgentMode::Build;
        app.agent.session_id = Some("ses_1".into());
        app.message_queue.push_back("first".into());
        app.messages.push(Message::queued("first"));
        assert!(!app.send_agent_prompt("second".into()));
        assert!(app.streaming);
        assert!(app
            .messages
            .iter()
            .any(|m| m.kind == Kind::User && m.body == "first"));
        assert!(!app
            .messages
            .iter()
            .any(|m| m.kind == Kind::Queued && m.body == "first"));
        assert_eq!(
            app.message_queue.front().map(String::as_str),
            Some("second")
        );
    }

    #[test]
    fn slash_agent_text_queues_while_streaming_or_held() {
        let mut app = dummy_app();
        let client = OpenCodeClient::new("http://127.0.0.1:9", reqwest::Client::new());
        let (_tx, rx) = unbounded_channel();
        app.attach_agent_client(client, None, rx, "1.19.5", BTreeMap::new());
        app.agent.mode = AgentMode::Build;
        app.agent.session_id = Some("ses_1".into());
        app.streaming = true;
        app.command("/agent inspect the logs");
        assert_eq!(
            app.message_queue.front().map(String::as_str),
            Some("inspect the logs")
        );
        assert!(app.streaming);

        app.streaming = false;
        app.agent_hold_events = true;
        app.command("/agent second item");
        assert!(app.message_queue.iter().any(|text| text == "second item"));
        assert!(!app.streaming);
    }

    #[test]
    fn apply_agent_messages_strips_chat_handoff_preamble() {
        let mut app = dummy_app();
        let wrapped = concat!(
            "[Conversation history from Chat mode]\nUser: hi\n\n",
            "[End of prior conversation history]\n\nWrite the file",
        );
        app.apply_agent_messages_and_diffs(
            vec![AgentMessage {
                id: "1".into(),
                session_id: "ses_1".into(),
                role: AgentRole::User,
                text: wrapped.into(),
                reasoning: String::new(),
                tools: Vec::new(),
                subagents: Vec::new(),
                created_ms: 0,
                completed_ms: None,
                tokens_in: 0,
                tokens_out: 0,
                tokens_cached: 0,
                cost: 0.0,
            }],
            Vec::new(),
        );
        assert_eq!(app.messages.len(), 1);
        assert_eq!(app.messages[0].body, "Write the file");
        assert!(!app.messages[0]
            .body
            .contains("Conversation history from Chat mode"));
    }

    #[test]
    fn proxy_usage_does_not_clobber_a_settled_turn() {
        let mut app = dummy_app();
        let mut assistant = Message::assistant();
        assistant.pending = false;
        assistant.tokens_in = Some(1_000);
        assistant.tokens_out = Some(100);
        app.messages.push(assistant);
        app.streaming = false;
        app.session_in = 0;
        app.session_out = 0;

        app.on_proxy_usage(ProxyUsageEvent {
            model: "qwen/qwen3.8-27b".into(),
            prompt_tokens: 50,
            completion_tokens: 10,
            cached_tokens: None,
            request_id: Some("req_aux".into()),
        });
        assert_eq!(app.session_in, 50);
        assert_eq!(app.session_out, 10);
        assert_eq!(app.messages[0].tokens_in, Some(1_000));
        assert_eq!(app.messages[0].tokens_out, Some(100));

        app.on_proxy_usage(ProxyUsageEvent {
            model: "qwen/qwen3.8-27b".into(),
            prompt_tokens: 40,
            completion_tokens: 5,
            cached_tokens: None,
            request_id: None,
        });
        assert_eq!(app.session_in, 90);
        assert_eq!(app.messages[0].tokens_in, Some(1_000));
        assert_eq!(app.messages[0].tokens_out, Some(100));
    }

    #[test]
    fn permission_reply_without_runtime_keeps_the_request() {
        let mut app = dummy_app();
        app.agent.pending_permissions.push_back(PermissionRequest {
            id: "per_1".into(),
            session_id: "ses_1".into(),
            permission: "edit".into(),
            patterns: vec!["a.rs".into()],
            always: vec![],
            filepath: Some("a.rs".into()),
            command: None,
            diff: None,
            call_id: None,
        });
        app.reply_agent_permission(PermissionDecision::Once);
        assert_eq!(app.agent.pending_permissions.len(), 1);
        assert_eq!(app.agent.pending_permissions[0].id, "per_1");
    }

    #[test]
    fn question_answer_without_runtime_restores_the_question() {
        let mut app = dummy_app();
        app.on_agent_event(AgentEvent::QuestionAsked(one_option_question("que_1")));
        app.on_agent_event(AgentEvent::QuestionAsked(one_option_question("que_2")));
        app.submit_agent_question_answer();
        assert_eq!(
            app.agent.active_question.as_ref().map(|q| q.id.as_str()),
            Some("que_2")
        );
        assert_eq!(
            app.pending_questions.front().map(|q| q.id.as_str()),
            Some("que_1")
        );

        app.agent.active_question = None;
        app.pending_questions.clear();
        app.on_agent_op(AgentOp::QuestionFailed {
            request: one_option_question("que_9"),
            answers: vec![vec!["A".into()]],
            err: "network".into(),
        });
        assert_eq!(
            app.agent.active_question.as_ref().map(|q| q.id.as_str()),
            Some("que_9")
        );
        assert!(app.messages.iter().any(|m| m.kind == Kind::Error));
    }
}
