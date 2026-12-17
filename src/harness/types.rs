#![allow(dead_code)]

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::UnboundedSender;

pub type HarnessFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send + 'a>>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyUsageEvent {
    pub model: String,
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub cached_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProxyConfig {
    pub upstream_endpoint: String,
    pub upstream_api_key: String,
    pub local_token: String,
    pub mirror_reasoning_content: bool,
}

#[derive(Debug)]
pub struct ProxyHandle {
    pub port: u16,
    pub local_token: String,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    task: Option<tokio::task::JoinHandle<()>>,
    connections: std::sync::Arc<std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>>,
}

impl ProxyHandle {
    pub fn new(
        port: u16,
        local_token: String,
        shutdown: tokio::sync::oneshot::Sender<()>,
        task: tokio::task::JoinHandle<()>,
        connections: std::sync::Arc<std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>>,
    ) -> Self {
        Self {
            port,
            local_token,
            shutdown: Some(shutdown),
            task: Some(task),
            connections,
        }
    }

    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }

    pub fn stop(&mut self) {
        self.abort_connections();
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(task) = self.task.take() {
            task.abort();
        }
        self.abort_connections();
    }

    fn abort_connections(&self) {
        let mut guard = self
            .connections
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        for handle in guard.drain(..) {
            handle.abort();
        }
    }
}

impl Drop for ProxyHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentMode {
    #[default]
    Chat,
    Build,
    Plan,
}

impl AgentMode {
    pub fn is_agent(self) -> bool {
        !matches!(self, Self::Chat)
    }

    pub fn opencode_agent(self) -> Option<&'static str> {
        match self {
            Self::Chat => None,
            Self::Build => Some("build"),
            Self::Plan => Some("plan"),
        }
    }

    pub fn badge(self) -> &'static str {
        match self {
            Self::Chat => "CHAT",
            Self::Build => "AGENT · BUILD",
            Self::Plan => "AGENT · PLAN",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PermissionPolicy {
    Strict,
    #[default]
    Ask,
    Auto,
}

impl PermissionPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Strict => "strict",
            Self::Ask => "ask",
            Self::Auto => "auto",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "strict" => Some(Self::Strict),
            "ask" => Some(Self::Ask),
            "auto" => Some(Self::Auto),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PermissionDecision {
    Once,
    Always,
    Reject,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum HarnessStatus {
    #[default]
    Stopped,
    Starting,
    Ready {
        version: String,
    },
    Busy,
    Compacting,
    Error(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelOverride {
    pub context: Option<u32>,
    pub input: Option<f64>,
    pub cached: Option<f64>,
    pub output: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolCallStatus {
    #[default]
    Pending,
    Running,
    Completed,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallItem {
    pub id: String,
    pub message_id: String,
    pub tool: String,
    pub title: Option<String>,
    pub status: ToolCallStatus,
    pub input_summary: String,
    pub input_detail: String,
    pub output: Option<String>,
    pub diff: Option<String>,
    pub error: Option<String>,
    pub started_ms: Option<u64>,
    pub ended_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentItem {
    pub id: String,
    pub agent: String,
    pub description: String,
    pub status: ToolCallStatus,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionRequest {
    pub id: String,
    pub session_id: String,
    pub permission: String,
    pub patterns: Vec<String>,
    pub always: Vec<String>,
    pub filepath: Option<String>,
    pub command: Option<String>,
    pub diff: Option<String>,
    pub call_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionOption {
    pub label: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionItem {
    pub header: String,
    pub question: String,
    pub options: Vec<QuestionOption>,
    #[serde(default)]
    pub multiple: bool,
    #[serde(default)]
    pub custom: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionRequest {
    pub id: String,
    pub session_id: String,
    pub questions: Vec<QuestionItem>,
    pub call_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDiff {
    pub file: String,
    pub patch: String,
    pub additions: u32,
    pub deletions: u32,
    pub status: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AgentSessionSummary {
    pub id: String,
    pub title: String,
    pub directory: String,
    pub parent_id: Option<String>,
    pub created_ms: u64,
    pub updated_ms: u64,
    pub cost: f64,
    pub tokens_in: u32,
    pub tokens_out: u32,
    pub tokens_cached: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentRole {
    User,
    Assistant,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AgentMessage {
    pub id: String,
    pub session_id: String,
    pub role: AgentRole,
    pub text: String,
    pub reasoning: String,
    pub tools: Vec<ToolCallItem>,
    pub subagents: Vec<SubagentItem>,
    pub created_ms: u64,
    pub completed_ms: Option<u64>,
    pub tokens_in: u32,
    pub tokens_out: u32,
    pub tokens_cached: u32,
    pub cost: f64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptRequest {
    pub text: String,
    pub provider_id: String,
    pub model_id: String,
    pub agent: Option<String>,
    pub variant: Option<String>,
    pub system: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AgentEvent {
    Connected,
    SessionCreated(AgentSessionSummary),
    SessionUpdated(AgentSessionSummary),
    SessionDeleted {
        session_id: String,
    },
    SessionBusy {
        session_id: String,
    },
    SessionIdle {
        session_id: String,
    },
    SessionCompacting {
        session_id: String,
    },
    SessionCompacted {
        session_id: String,
    },
    SessionDiff {
        session_id: String,
        diffs: Vec<FileDiff>,
    },
    TextDelta {
        session_id: String,
        message_id: String,
        part_id: String,
        delta: String,
    },
    ReasoningDelta {
        session_id: String,
        message_id: String,
        part_id: String,
        delta: String,
    },
    ToolUpdated {
        session_id: String,
        tool: ToolCallItem,
    },
    SubagentUpdated {
        session_id: String,
        subagent: SubagentItem,
    },
    StepFinished {
        session_id: String,
        message_id: String,
        reason: String,
        tokens_in: u32,
        tokens_out: u32,
        tokens_cached: u32,
        cost: f64,
    },
    PermissionAsked(PermissionRequest),
    PermissionResolved {
        session_id: String,
        request_id: String,
        decision: PermissionDecision,
    },
    QuestionAsked(QuestionRequest),
    QuestionResolved {
        session_id: String,
        request_id: String,
    },
    Error {
        session_id: Option<String>,
        message: String,
    },
    Disconnected {
        reason: String,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ContextGauge {
    pub used_tokens: u32,
    pub window_tokens: u32,
}

impl ContextGauge {
    pub fn percent(self) -> u32 {
        if self.window_tokens == 0 {
            return 0;
        }
        ((u64::from(self.used_tokens) * 100) / u64::from(self.window_tokens)).min(100) as u32
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QuestionPromptState {
    pub question_index: usize,
    pub selected_option: usize,
    pub custom_input: String,
    pub custom_mode: bool,
    pub answers: Vec<Vec<String>>,
}

#[derive(Clone, Debug, Default)]
pub struct AgentState {
    pub mode: AgentMode,
    pub policy: PermissionPolicy,
    pub status: HarnessStatus,
    pub session_id: Option<String>,
    pub sessions: Vec<AgentSessionSummary>,
    pub pending_permissions: VecDeque<PermissionRequest>,
    pub active_question: Option<QuestionRequest>,
    pub question_state: QuestionPromptState,
    pub gauge: ContextGauge,
    pub compacting: bool,
    pub logs: VecDeque<String>,
    pub tools: Vec<ToolCallItem>,
    pub subagents: Vec<SubagentItem>,
    pub diffs: Vec<FileDiff>,
}

/// Backend-agnostic control interface implemented by OpenCode (and future ACP adapters).
pub trait HarnessClient: Send + Sync {
    fn health(&self) -> HarnessFuture<'_, String>;
    fn list_sessions(&self) -> HarnessFuture<'_, Vec<AgentSessionSummary>>;
    fn create_session(&self, title: Option<&str>) -> HarnessFuture<'_, AgentSessionSummary>;
    fn get_messages<'a>(&'a self, session_id: &'a str) -> HarnessFuture<'a, Vec<AgentMessage>>;
    fn send_prompt<'a>(&'a self, session_id: &'a str, req: PromptRequest) -> HarnessFuture<'a, ()>;
    fn abort<'a>(&'a self, session_id: &'a str) -> HarnessFuture<'a, ()>;
    fn revert<'a>(
        &'a self,
        session_id: &'a str,
        message_id: &'a str,
    ) -> HarnessFuture<'a, AgentSessionSummary>;
    fn fork<'a>(
        &'a self,
        session_id: &'a str,
        message_id: Option<&'a str>,
    ) -> HarnessFuture<'a, AgentSessionSummary>;
    fn delete_session<'a>(&'a self, session_id: &'a str) -> HarnessFuture<'a, ()>;
    fn get_diff<'a>(
        &'a self,
        session_id: &'a str,
        message_id: Option<&'a str>,
    ) -> HarnessFuture<'a, Vec<FileDiff>>;
    fn reply_permission<'a>(
        &'a self,
        session_id: &'a str,
        request_id: &'a str,
        decision: PermissionDecision,
        message: Option<&'a str>,
    ) -> HarnessFuture<'a, ()>;
    fn reply_question<'a>(
        &'a self,
        session_id: &'a str,
        request_id: &'a str,
        answers: Vec<Vec<String>>,
    ) -> HarnessFuture<'a, ()>;
    fn reject_question<'a>(
        &'a self,
        session_id: &'a str,
        request_id: &'a str,
    ) -> HarnessFuture<'a, ()>;
    fn subscribe_events(&self, tx: UnboundedSender<AgentEvent>) -> HarnessFuture<'_, ()>;
}

/// Wire DTOs. Fixtures are OpenCode 1.19.5. Live traffic is OpenCode 2 (`/api/...`, `data` events).
pub mod wire {
    use std::collections::BTreeMap;

    use serde::Deserialize;

    use super::{
        AgentMessage, AgentRole, AgentSessionSummary, FileDiff, PermissionDecision,
        PermissionRequest, QuestionItem, QuestionOption, QuestionRequest, SubagentItem,
        ToolCallItem, ToolCallStatus,
    };

    fn clamp_u32(val: u64) -> u32 {
        val.min(u64::from(u32::MAX)) as u32
    }

    fn total_prompt_tokens(tokens: &WireTokens) -> u32 {
        clamp_u32(
            tokens
                .input
                .saturating_add(tokens.cache.read)
                .saturating_add(tokens.cache.write),
        )
    }

    fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
    where
        T: Default + Deserialize<'de>,
        D: serde::Deserializer<'de>,
    {
        let val = serde_json::Value::deserialize(deserializer)?;
        if val.is_null() {
            return Ok(T::default());
        }
        Ok(T::deserialize(val).unwrap_or_default())
    }

    fn deserialize_lenient_option<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
    where
        T: Deserialize<'de>,
        D: serde::Deserializer<'de>,
    {
        let val = serde_json::Value::deserialize(deserializer)?;
        if val.is_null() {
            return Ok(None);
        }
        Ok(T::deserialize(val).ok())
    }

    #[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
    pub struct WireHealth {
        pub healthy: bool,
        pub version: String,
    }

    #[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
    pub struct WireTokenCache {
        #[serde(default)]
        pub read: u64,
        #[serde(default)]
        pub write: u64,
    }

    #[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
    pub struct WireTokens {
        #[serde(default)]
        pub total: Option<u64>,
        #[serde(default)]
        pub input: u64,
        #[serde(default)]
        pub output: u64,
        #[serde(default)]
        pub reasoning: u64,
        #[serde(default)]
        pub cache: WireTokenCache,
    }

    #[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
    pub struct WireSessionTime {
        #[serde(default)]
        pub created: u64,
        #[serde(default)]
        pub updated: u64,
        #[serde(default)]
        pub compacting: Option<u64>,
    }

    #[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
    pub struct WireRevert {
        #[serde(rename = "messageID")]
        pub message_id: String,
        #[serde(rename = "partID", default)]
        pub part_id: Option<String>,
        #[serde(default)]
        pub snapshot: Option<String>,
        #[serde(default)]
        pub diff: Option<String>,
    }

    #[derive(Clone, Debug, Deserialize, PartialEq)]
    pub struct WireSession {
        pub id: String,
        #[serde(default)]
        pub slug: String,
        #[serde(rename = "projectID", default)]
        pub project_id: String,
        #[serde(default)]
        pub directory: String,
        #[serde(rename = "parentID", default)]
        pub parent_id: Option<String>,
        #[serde(default)]
        pub title: String,
        #[serde(default)]
        pub version: String,
        #[serde(default)]
        pub cost: f64,
        #[serde(default, deserialize_with = "deserialize_lenient_option")]
        pub tokens: Option<WireTokens>,
        #[serde(default)]
        pub time: WireSessionTime,
        #[serde(default)]
        pub revert: Option<WireRevert>,
    }

    impl WireSession {
        pub fn into_summary(self) -> AgentSessionSummary {
            let tokens = self.tokens.unwrap_or_default();
            AgentSessionSummary {
                id: self.id,
                title: self.title,
                directory: self.directory,
                parent_id: self.parent_id,
                created_ms: self.time.created,
                updated_ms: self.time.updated,
                cost: self.cost,
                tokens_in: total_prompt_tokens(&tokens),
                tokens_out: clamp_u32(tokens.output),
                tokens_cached: clamp_u32(tokens.cache.read),
            }
        }
    }

    #[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
    pub struct WireErrorData {
        #[serde(default, deserialize_with = "deserialize_null_default")]
        pub message: String,
    }

    #[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
    pub struct WireApiError {
        pub name: String,
        #[serde(default)]
        pub data: WireErrorData,
    }

    #[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
    pub struct WireUserTime {
        pub created: u64,
    }

    #[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
    pub struct WireAssistantTime {
        pub created: u64,
        #[serde(default)]
        pub completed: Option<u64>,
    }

    #[derive(Clone, Debug, Deserialize, PartialEq)]
    #[serde(tag = "role")]
    pub enum WireMessageInfo {
        #[serde(rename = "user")]
        User {
            id: String,
            #[serde(rename = "sessionID")]
            session_id: String,
            time: WireUserTime,
            #[serde(default)]
            agent: String,
        },
        #[serde(rename = "assistant")]
        Assistant {
            id: String,
            #[serde(rename = "sessionID")]
            session_id: String,
            #[serde(rename = "parentID", default)]
            parent_id: String,
            time: WireAssistantTime,
            #[serde(default)]
            cost: f64,
            #[serde(default)]
            tokens: Option<WireTokens>,
            #[serde(default)]
            error: Option<WireApiError>,
            #[serde(default)]
            finish: Option<String>,
        },
    }

    #[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
    pub struct WireSnapshotFileDiff {
        #[serde(default)]
        pub file: String,
        #[serde(default)]
        pub patch: String,
        #[serde(default)]
        pub before: Option<String>,
        #[serde(default)]
        pub after: Option<String>,
        #[serde(default)]
        pub additions: u32,
        #[serde(default)]
        pub deletions: u32,
        #[serde(default)]
        pub status: Option<String>,
    }

    fn synthesize_unified_patch(file: &str, before: Option<&str>, after: Option<&str>) -> String {
        let b_lines: Vec<&str> = before.unwrap_or("").lines().collect();
        let a_lines: Vec<&str> = after.unwrap_or("").lines().collect();
        let mut prefix = 0usize;
        while prefix < b_lines.len() && prefix < a_lines.len() && b_lines[prefix] == a_lines[prefix]
        {
            prefix += 1;
        }
        let mut suffix = 0usize;
        while prefix + suffix < b_lines.len()
            && prefix + suffix < a_lines.len()
            && b_lines[b_lines.len() - 1 - suffix] == a_lines[a_lines.len() - 1 - suffix]
        {
            suffix += 1;
        }
        let b_end = b_lines.len() - suffix;
        let a_end = a_lines.len() - suffix;
        if prefix >= b_end && prefix >= a_end {
            return String::new();
        }
        let mut out = String::new();
        let display = if file.trim().is_empty() { "file" } else { file };
        out.push_str(&format!("--- a/{display}\n+++ b/{display}\n"));
        out.push_str(&format!(
            "@@ -{},{} +{},{} @@\n",
            prefix + 1,
            b_end.saturating_sub(prefix),
            prefix + 1,
            a_end.saturating_sub(prefix)
        ));
        for line in &b_lines[prefix..b_end] {
            out.push('-');
            out.push_str(line);
            out.push('\n');
        }
        for line in &a_lines[prefix..a_end] {
            out.push('+');
            out.push_str(line);
            out.push('\n');
        }
        out
    }

    impl WireSnapshotFileDiff {
        pub fn into_domain(self) -> FileDiff {
            let patch = if !self.patch.trim().is_empty() {
                self.patch
            } else if self.before.is_some() || self.after.is_some() {
                synthesize_unified_patch(&self.file, self.before.as_deref(), self.after.as_deref())
            } else {
                String::new()
            };
            FileDiff {
                file: self.file,
                patch,
                additions: self.additions,
                deletions: self.deletions,
                status: self.status,
            }
        }
    }

    #[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
    pub struct WireToolMetadata {
        #[serde(default, deserialize_with = "deserialize_lenient_option")]
        pub diff: Option<String>,
        #[serde(default, deserialize_with = "deserialize_lenient_option")]
        pub filediff: Option<WireSnapshotFileDiff>,
        #[serde(default, deserialize_with = "deserialize_lenient_option")]
        pub filepath: Option<String>,
    }

    #[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
    pub struct WireToolTimeStart {
        pub start: u64,
    }

    #[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
    pub struct WireToolTimeRange {
        pub start: u64,
        pub end: u64,
    }

    #[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
    #[serde(tag = "status", rename_all = "lowercase")]
    pub enum WireToolState {
        Pending {
            #[serde(default)]
            input: BTreeMap<String, serde_json::Value>,
            #[serde(default)]
            raw: String,
        },
        Running {
            #[serde(default)]
            input: BTreeMap<String, serde_json::Value>,
            #[serde(default)]
            title: Option<String>,
            #[serde(default)]
            metadata: Option<WireToolMetadata>,
            #[serde(default)]
            time: Option<WireToolTimeStart>,
        },
        Completed {
            #[serde(default)]
            input: BTreeMap<String, serde_json::Value>,
            #[serde(default)]
            output: String,
            #[serde(default)]
            title: String,
            #[serde(default)]
            metadata: Option<WireToolMetadata>,
            #[serde(default)]
            time: Option<WireToolTimeRange>,
        },
        Error {
            #[serde(default)]
            input: BTreeMap<String, serde_json::Value>,
            #[serde(default)]
            error: String,
            #[serde(default)]
            metadata: Option<WireToolMetadata>,
            #[serde(default)]
            time: Option<WireToolTimeRange>,
        },
    }

    #[derive(Clone, Debug, Deserialize, PartialEq)]
    #[serde(tag = "type")]
    #[allow(clippy::large_enum_variant)]
    pub enum WirePart {
        #[serde(rename = "text")]
        Text {
            id: String,
            #[serde(rename = "sessionID")]
            session_id: String,
            #[serde(rename = "messageID")]
            message_id: String,
            #[serde(default)]
            text: String,
            #[serde(default)]
            synthetic: bool,
            #[serde(default)]
            ignored: bool,
        },
        #[serde(rename = "reasoning")]
        Reasoning {
            id: String,
            #[serde(rename = "sessionID")]
            session_id: String,
            #[serde(rename = "messageID")]
            message_id: String,
            #[serde(default)]
            text: String,
        },
        #[serde(rename = "tool")]
        Tool {
            id: String,
            #[serde(rename = "sessionID")]
            session_id: String,
            #[serde(rename = "messageID")]
            message_id: String,
            #[serde(rename = "callID")]
            call_id: String,
            tool: String,
            state: WireToolState,
        },
        #[serde(rename = "step-start")]
        StepStart {
            id: String,
            #[serde(rename = "sessionID")]
            session_id: String,
            #[serde(rename = "messageID")]
            message_id: String,
            #[serde(default)]
            snapshot: Option<String>,
        },
        #[serde(rename = "step-finish")]
        StepFinish {
            id: String,
            #[serde(rename = "sessionID")]
            session_id: String,
            #[serde(rename = "messageID")]
            message_id: String,
            #[serde(default)]
            reason: String,
            #[serde(default)]
            snapshot: Option<String>,
            #[serde(default)]
            cost: f64,
            #[serde(default)]
            tokens: Option<WireTokens>,
        },
        #[serde(rename = "subtask")]
        Subtask {
            id: String,
            #[serde(rename = "sessionID")]
            session_id: String,
            #[serde(rename = "messageID")]
            message_id: String,
            #[serde(default)]
            prompt: String,
            #[serde(default)]
            description: String,
            #[serde(default)]
            agent: String,
            #[serde(default)]
            command: Option<String>,
        },
        #[serde(rename = "patch")]
        Patch {
            id: String,
            #[serde(rename = "sessionID")]
            session_id: String,
            #[serde(rename = "messageID")]
            message_id: String,
            #[serde(default)]
            hash: String,
            #[serde(default)]
            files: Vec<String>,
        },
        #[serde(rename = "compaction")]
        Compaction {
            id: String,
            #[serde(rename = "sessionID")]
            session_id: String,
            #[serde(rename = "messageID")]
            message_id: String,
            #[serde(default)]
            auto: bool,
            #[serde(default)]
            overflow: Option<bool>,
        },
        #[serde(other)]
        Unknown,
    }

    fn summarize_tool_input(input: &BTreeMap<String, serde_json::Value>) -> (String, String) {
        if input.is_empty() {
            return (String::new(), String::new());
        }
        let summary = [
            "filePath",
            "path",
            "command",
            "pattern",
            "url",
            "query",
            "description",
        ]
        .iter()
        .find_map(|key| input.get(*key).and_then(serde_json::Value::as_str))
        .or_else(|| input.values().find_map(serde_json::Value::as_str))
        .map(|s| crate::text::one_line(s, 80))
        .unwrap_or_else(|| {
            let keys: Vec<&str> = input.keys().map(String::as_str).collect();
            keys.join(", ")
        });
        let detail = serde_json::to_string_pretty(input).unwrap_or_default();
        (summary, detail)
    }

    fn extract_diff(metadata: Option<&WireToolMetadata>) -> Option<String> {
        metadata.and_then(|meta| {
            meta.diff.clone().or_else(|| {
                meta.filediff
                    .as_ref()
                    .map(|fd| fd.clone().into_domain().patch)
                    .filter(|p| !p.trim().is_empty())
            })
        })
    }

    impl WirePart {
        pub fn to_tool_call(&self) -> Option<ToolCallItem> {
            let Self::Tool {
                message_id,
                call_id,
                tool,
                state,
                ..
            } = self
            else {
                return None;
            };
            let item = match state {
                WireToolState::Pending { input, .. } => {
                    let (input_summary, input_detail) = summarize_tool_input(input);
                    ToolCallItem {
                        id: call_id.clone(),
                        message_id: message_id.clone(),
                        tool: tool.clone(),
                        title: None,
                        status: ToolCallStatus::Pending,
                        input_summary,
                        input_detail,
                        output: None,
                        diff: None,
                        error: None,
                        started_ms: None,
                        ended_ms: None,
                    }
                }
                WireToolState::Running {
                    input,
                    title,
                    metadata,
                    time,
                } => {
                    let (input_summary, input_detail) = summarize_tool_input(input);
                    ToolCallItem {
                        id: call_id.clone(),
                        message_id: message_id.clone(),
                        tool: tool.clone(),
                        title: title.clone(),
                        status: ToolCallStatus::Running,
                        input_summary,
                        input_detail,
                        output: None,
                        diff: extract_diff(metadata.as_ref()),
                        error: None,
                        started_ms: time.as_ref().map(|t| t.start),
                        ended_ms: None,
                    }
                }
                WireToolState::Completed {
                    input,
                    output,
                    title,
                    metadata,
                    time,
                } => {
                    let (input_summary, input_detail) = summarize_tool_input(input);
                    ToolCallItem {
                        id: call_id.clone(),
                        message_id: message_id.clone(),
                        tool: tool.clone(),
                        title: (!title.is_empty()).then(|| title.clone()),
                        status: ToolCallStatus::Completed,
                        input_summary,
                        input_detail,
                        output: Some(output.clone()),
                        diff: extract_diff(metadata.as_ref()),
                        error: None,
                        started_ms: time.as_ref().map(|t| t.start),
                        ended_ms: time.as_ref().map(|t| t.end),
                    }
                }
                WireToolState::Error {
                    input,
                    error,
                    metadata,
                    time,
                } => {
                    let (input_summary, input_detail) = summarize_tool_input(input);
                    ToolCallItem {
                        id: call_id.clone(),
                        message_id: message_id.clone(),
                        tool: tool.clone(),
                        title: None,
                        status: ToolCallStatus::Error,
                        input_summary,
                        input_detail,
                        output: None,
                        diff: extract_diff(metadata.as_ref()),
                        error: Some(error.clone()),
                        started_ms: time.as_ref().map(|t| t.start),
                        ended_ms: time.as_ref().map(|t| t.end),
                    }
                }
            };
            Some(item)
        }
    }

    #[derive(Clone, Debug, Deserialize, PartialEq)]
    pub struct WireMessageEnvelope {
        pub info: WireMessageInfo,
        #[serde(default)]
        pub parts: Vec<WirePart>,
    }

    impl WireMessageEnvelope {
        pub fn into_domain(self) -> AgentMessage {
            let (id, session_id, role, created_ms, completed_ms, tokens, cost) = match self.info {
                WireMessageInfo::User {
                    id,
                    session_id,
                    time,
                    ..
                } => (
                    id,
                    session_id,
                    AgentRole::User,
                    time.created,
                    None,
                    WireTokens::default(),
                    0.0,
                ),
                WireMessageInfo::Assistant {
                    id,
                    session_id,
                    time,
                    cost,
                    tokens,
                    ..
                } => (
                    id,
                    session_id,
                    AgentRole::Assistant,
                    time.created,
                    time.completed,
                    tokens.unwrap_or_default(),
                    cost,
                ),
            };
            let mut text = String::new();
            let mut reasoning = String::new();
            let mut tools = Vec::new();
            let mut subagents = Vec::new();
            for part in &self.parts {
                match part {
                    WirePart::Text {
                        text: chunk,
                        ignored: false,
                        ..
                    } => {
                        if !text.is_empty() && !chunk.is_empty() {
                            text.push('\n');
                        }
                        text.push_str(chunk);
                    }
                    WirePart::Reasoning { text: chunk, .. } => {
                        if !reasoning.is_empty() && !chunk.is_empty() {
                            reasoning.push('\n');
                        }
                        reasoning.push_str(chunk);
                    }
                    WirePart::Tool { .. } => {
                        if let Some(item) = part.to_tool_call() {
                            tools.push(item);
                        }
                    }
                    WirePart::Subtask {
                        id,
                        description,
                        agent,
                        ..
                    } => {
                        subagents.push(SubagentItem {
                            id: id.clone(),
                            agent: agent.clone(),
                            description: description.clone(),
                            status: if completed_ms.is_some() {
                                ToolCallStatus::Completed
                            } else {
                                ToolCallStatus::Running
                            },
                        });
                    }
                    _ => {}
                }
            }
            AgentMessage {
                id,
                session_id,
                role,
                text,
                reasoning,
                tools,
                subagents,
                created_ms,
                completed_ms,
                tokens_in: total_prompt_tokens(&tokens),
                tokens_out: clamp_u32(tokens.output),
                tokens_cached: clamp_u32(tokens.cache.read),
                cost,
            }
        }
    }

    #[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
    pub struct WirePermissionMetadata {
        #[serde(default, deserialize_with = "deserialize_lenient_option")]
        pub filepath: Option<String>,
        #[serde(default, deserialize_with = "deserialize_lenient_option")]
        pub command: Option<String>,
        #[serde(default, deserialize_with = "deserialize_lenient_option")]
        pub diff: Option<String>,
    }

    #[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
    pub struct WirePermissionTool {
        #[serde(rename = "messageID")]
        pub message_id: String,
        #[serde(rename = "callID")]
        pub call_id: String,
    }

    #[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
    pub struct WirePermissionRequest {
        pub id: String,
        #[serde(rename = "sessionID")]
        pub session_id: String,
        pub permission: String,
        #[serde(default)]
        pub patterns: Vec<String>,
        #[serde(default, deserialize_with = "deserialize_null_default")]
        pub metadata: WirePermissionMetadata,
        #[serde(default)]
        pub always: Vec<String>,
        #[serde(default)]
        pub tool: Option<WirePermissionTool>,
    }

    impl WirePermissionRequest {
        pub fn into_domain(self) -> PermissionRequest {
            PermissionRequest {
                id: self.id,
                session_id: self.session_id,
                permission: self.permission,
                patterns: self.patterns,
                always: self.always,
                filepath: self.metadata.filepath,
                command: self.metadata.command,
                diff: self.metadata.diff,
                call_id: self.tool.map(|tool| tool.call_id),
            }
        }
    }

    #[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
    pub struct WireQuestionOption {
        pub label: String,
        pub description: String,
    }

    #[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
    pub struct WireQuestionInfo {
        pub question: String,
        pub header: String,
        #[serde(default)]
        pub options: Vec<WireQuestionOption>,
        #[serde(default)]
        pub multiple: bool,
        #[serde(default)]
        pub custom: Option<bool>,
    }

    #[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
    pub struct WireQuestionRequest {
        pub id: String,
        #[serde(rename = "sessionID")]
        pub session_id: String,
        #[serde(default)]
        pub questions: Vec<WireQuestionInfo>,
        #[serde(default)]
        pub tool: Option<WirePermissionTool>,
    }

    impl WireQuestionRequest {
        pub fn into_domain(self) -> QuestionRequest {
            QuestionRequest {
                id: self.id,
                session_id: self.session_id,
                questions: self
                    .questions
                    .into_iter()
                    .map(|q| QuestionItem {
                        header: q.header,
                        question: q.question,
                        options: q
                            .options
                            .into_iter()
                            .map(|opt| QuestionOption {
                                label: opt.label,
                                description: opt.description,
                            })
                            .collect(),
                        multiple: q.multiple,
                        custom: q.custom.unwrap_or(true),
                    })
                    .collect(),
                call_id: self.tool.map(|tool| tool.call_id),
            }
        }
    }

    #[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
    #[serde(tag = "type", rename_all = "lowercase")]
    pub enum WireSessionStatus {
        Idle,
        Busy,
        Retry {
            #[serde(default)]
            attempt: u32,
            #[serde(default)]
            message: String,
        },
    }

    #[derive(Clone, Debug, Deserialize, PartialEq)]
    pub struct WireSessionEvent {
        #[serde(rename = "sessionID")]
        pub session_id: String,
        pub info: WireSession,
    }

    #[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
    pub struct WireSessionIdProps {
        #[serde(rename = "sessionID")]
        pub session_id: String,
    }

    #[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
    pub struct WireSessionStatusEvent {
        #[serde(rename = "sessionID")]
        pub session_id: String,
        pub status: WireSessionStatus,
    }

    #[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
    pub struct WireSessionDiffEvent {
        #[serde(rename = "sessionID")]
        pub session_id: String,
        #[serde(default)]
        pub diff: Vec<WireSnapshotFileDiff>,
    }

    #[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
    pub struct WireSessionErrorEvent {
        #[serde(rename = "sessionID", default)]
        pub session_id: Option<String>,
        #[serde(default)]
        pub error: Option<WireApiError>,
    }

    #[derive(Clone, Debug, Deserialize, PartialEq)]
    pub struct WireMessageUpdatedEvent {
        #[serde(rename = "sessionID")]
        pub session_id: String,
        pub info: WireMessageInfo,
    }

    #[derive(Clone, Debug, Deserialize, PartialEq)]
    pub struct WireMessagePartUpdatedEvent {
        #[serde(rename = "sessionID")]
        pub session_id: String,
        pub part: WirePart,
        #[serde(default)]
        pub time: Option<u64>,
    }

    #[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
    pub struct WireMessagePartDeltaEvent {
        #[serde(rename = "sessionID")]
        pub session_id: String,
        #[serde(rename = "messageID")]
        pub message_id: String,
        #[serde(rename = "partID")]
        pub part_id: String,
        pub field: String,
        pub delta: String,
    }

    #[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
    pub struct WirePermissionRepliedEvent {
        #[serde(rename = "sessionID")]
        pub session_id: String,
        #[serde(rename = "requestID")]
        pub request_id: String,
        pub reply: PermissionDecision,
    }

    #[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
    pub struct WireQuestionRepliedEvent {
        #[serde(rename = "sessionID")]
        pub session_id: String,
        #[serde(rename = "requestID")]
        pub request_id: String,
    }

    #[derive(Clone, Debug, PartialEq)]
    pub enum WireEvent {
        ServerConnected,
        ServerHeartbeat,
        SessionCreated(WireSessionEvent),
        SessionUpdated(WireSessionEvent),
        SessionDeleted(WireSessionEvent),
        SessionStatus(WireSessionStatusEvent),
        SessionIdle(WireSessionIdProps),
        SessionDiff(WireSessionDiffEvent),
        SessionCompacted(WireSessionIdProps),
        SessionError(WireSessionErrorEvent),
        MessageUpdated(WireMessageUpdatedEvent),
        MessagePartUpdated(WireMessagePartUpdatedEvent),
        MessagePartDelta(WireMessagePartDeltaEvent),
        PermissionAsked(WirePermissionRequest),
        PermissionReplied(WirePermissionRepliedEvent),
        QuestionAsked(WireQuestionRequest),
        QuestionReplied(WireQuestionRepliedEvent),
        QuestionRejected(WireQuestionRepliedEvent),
        Ignored { kind: String },
    }

    #[derive(Deserialize)]
    struct RawEventEnvelope {
        #[serde(rename = "type")]
        kind: String,
        #[serde(default)]
        properties: Option<serde_json::Value>,
        #[serde(default)]
        data: Option<serde_json::Value>,
    }

    fn event_payload(env: &RawEventEnvelope) -> serde_json::Value {
        if let Some(data) = env.data.as_ref().filter(|value| !value.is_null()) {
            return data.clone();
        }
        env.properties.clone().unwrap_or(serde_json::Value::Null)
    }

    fn str_field(value: &serde_json::Value, key: &str) -> String {
        value
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string()
    }

    fn session_from_v2(props: &serde_json::Value) -> WireSessionEvent {
        let session_id = str_field(props, "sessionID");
        let info = WireSession {
            id: if session_id.is_empty() {
                str_field(props, "id")
            } else {
                session_id.clone()
            },
            slug: str_field(props, "slug"),
            project_id: str_field(props, "projectID"),
            directory: str_field(props, "directory"),
            parent_id: props
                .get("parentID")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string),
            title: str_field(props, "title"),
            version: str_field(props, "version"),
            cost: props
                .get("cost")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0),
            tokens: None,
            time: WireSessionTime::default(),
            revert: None,
        };
        let session_id = if session_id.is_empty() {
            info.id.clone()
        } else {
            session_id
        };
        WireSessionEvent { session_id, info }
    }

    fn text_delta(props: &serde_json::Value, field: &str) -> WireMessagePartDeltaEvent {
        let ordinal = props
            .get("ordinal")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        WireMessagePartDeltaEvent {
            session_id: str_field(props, "sessionID"),
            message_id: str_field(props, "assistantMessageID"),
            part_id: format!("{field}-{ordinal}"),
            field: field.to_string(),
            delta: str_field(props, "delta"),
        }
    }

    fn tool_update(props: &serde_json::Value, state: WireToolState) -> WireMessagePartUpdatedEvent {
        let session_id = str_field(props, "sessionID");
        let message_id = str_field(props, "assistantMessageID");
        let id = str_field(props, "id");
        let name = str_field(props, "name");
        WireMessagePartUpdatedEvent {
            session_id: session_id.clone(),
            part: WirePart::Tool {
                id: id.clone(),
                session_id,
                message_id,
                call_id: id,
                tool: name,
                state,
            },
            time: None,
        }
    }

    fn content_text(props: &serde_json::Value) -> String {
        let direct = str_field(props, "text");
        if !direct.is_empty() {
            return direct;
        }
        props
            .get("content")
            .and_then(serde_json::Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| {
                        if item.get("type").and_then(serde_json::Value::as_str) == Some("text") {
                            item.get("text").and_then(serde_json::Value::as_str)
                        } else {
                            None
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default()
    }

    fn string_list(value: &serde_json::Value, key: &str) -> Vec<String> {
        value
            .get(key)
            .and_then(serde_json::Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn meta_string(metadata: &serde_json::Value, key: &str) -> Option<String> {
        metadata
            .get(key)
            .and_then(serde_json::Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    }

    fn permission_from_payload(props: serde_json::Value) -> Option<WirePermissionRequest> {
        if props.get("permission").is_some() {
            return serde_json::from_value(props).ok();
        }
        props.get("action")?;
        let metadata = props
            .get("metadata")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        let source = props.get("source");
        let call_id = source
            .and_then(|src| src.get("id").or_else(|| src.get("callID")))
            .and_then(serde_json::Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_string);
        let message_id = source
            .and_then(|src| src.get("messageID"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string();
        let tool = call_id.map(|id| WirePermissionTool {
            message_id,
            call_id: id,
        });
        Some(WirePermissionRequest {
            id: str_field(&props, "id"),
            session_id: str_field(&props, "sessionID"),
            permission: str_field(&props, "action"),
            patterns: string_list(&props, "resources"),
            metadata: WirePermissionMetadata {
                filepath: meta_string(&metadata, "filepath"),
                command: meta_string(&metadata, "command"),
                diff: meta_string(&metadata, "diff"),
            },
            always: string_list(&props, "save"),
            tool,
        })
    }

    fn form_body(props: &serde_json::Value) -> Option<&serde_json::Value> {
        if props
            .get("form")
            .and_then(|form| form.get("fields"))
            .is_some()
        {
            return props.get("form");
        }
        props.get("fields").map(|_| props)
    }

    fn field_to_question(field: &serde_json::Value) -> Option<WireQuestionInfo> {
        let kind = field.get("type").and_then(serde_json::Value::as_str)?;
        if kind == "external" {
            return None;
        }
        let key = str_field(field, "key");
        let title = str_field(field, "title");
        let description = str_field(field, "description");
        let header = if title.is_empty() {
            key.clone()
        } else {
            title.clone()
        };
        let question = if !description.is_empty() {
            description
        } else if !title.is_empty() {
            title
        } else {
            key
        };
        let options: Vec<WireQuestionOption> = field
            .get("options")
            .and_then(serde_json::Value::as_array)
            .map(|opts| {
                opts.iter()
                    .filter_map(|opt| {
                        let label = str_field(opt, "label");
                        if label.is_empty() {
                            None
                        } else {
                            Some(WireQuestionOption {
                                label,
                                description: str_field(opt, "description"),
                            })
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        let multiple = kind == "multiselect";
        let custom = match kind {
            "number" | "integer" | "boolean" => Some(true),
            "string" if options.is_empty() => Some(true),
            _ => field.get("custom").and_then(serde_json::Value::as_bool),
        };
        Some(WireQuestionInfo {
            question,
            header,
            options,
            multiple,
            custom,
        })
    }

    fn question_from_form(props: &serde_json::Value) -> Option<WireQuestionRequest> {
        let form = form_body(props)?;
        let fields = form.get("fields").and_then(serde_json::Value::as_array)?;
        let questions: Vec<WireQuestionInfo> =
            fields.iter().filter_map(field_to_question).collect();
        if questions.is_empty() {
            return None;
        }
        let tool = form
            .get("metadata")
            .and_then(|meta| meta.get("tool"))
            .and_then(|tool| {
                let call_id = {
                    let id = str_field(tool, "id");
                    if id.is_empty() {
                        str_field(tool, "callID")
                    } else {
                        id
                    }
                };
                if call_id.is_empty() {
                    None
                } else {
                    Some(WirePermissionTool {
                        message_id: str_field(tool, "messageID"),
                        call_id,
                    })
                }
            });
        Some(WireQuestionRequest {
            id: str_field(form, "id"),
            session_id: str_field(form, "sessionID"),
            questions,
            tool,
        })
    }

    fn request_id_field(props: &serde_json::Value) -> String {
        for key in ["requestID", "formID", "id"] {
            let value = str_field(props, key);
            if !value.is_empty() {
                return value;
            }
        }
        String::new()
    }

    fn tool_input(props: &serde_json::Value) -> BTreeMap<String, serde_json::Value> {
        props
            .get("input")
            .and_then(serde_json::Value::as_object)
            .map(|map| map.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default()
    }

    impl WireEvent {
        pub fn from_slice(bytes: &[u8]) -> Result<Self, serde_json::Error> {
            let env: RawEventEnvelope = serde_json::from_slice(bytes)?;
            let props = event_payload(&env);
            match env.kind.as_str() {
                "server.connected" => Ok(Self::ServerConnected),
                "server.heartbeat" => Ok(Self::ServerHeartbeat),
                "session.created" | "session.updated" | "session.deleted" => {
                    let event = if props.get("info").is_some() {
                        serde_json::from_value(props)?
                    } else {
                        session_from_v2(&props)
                    };
                    Ok(match env.kind.as_str() {
                        "session.updated" => Self::SessionUpdated(event),
                        "session.deleted" => Self::SessionDeleted(event),
                        _ => Self::SessionCreated(event),
                    })
                }
                "session.status" => Ok(Self::SessionStatus(serde_json::from_value(props)?)),
                "session.idle"
                | "session.execution.succeeded"
                | "session.execution.interrupted" => Ok(Self::SessionIdle(WireSessionIdProps {
                    session_id: str_field(&props, "sessionID"),
                })),
                "session.execution.started" => Ok(Self::SessionStatus(WireSessionStatusEvent {
                    session_id: str_field(&props, "sessionID"),
                    status: WireSessionStatus::Busy,
                })),
                "session.execution.failed" | "session.step.failed" => {
                    let message = props
                        .get("error")
                        .and_then(|err| err.get("message"))
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("OpenCode session error.")
                        .to_string();
                    Ok(Self::SessionError(WireSessionErrorEvent {
                        session_id: Some(str_field(&props, "sessionID")),
                        error: Some(WireApiError {
                            name: "Error".to_string(),
                            data: WireErrorData { message },
                        }),
                    }))
                }
                "session.diff" => match serde_json::from_value(props) {
                    Ok(event) => Ok(Self::SessionDiff(event)),
                    Err(_) => Ok(Self::Ignored { kind: env.kind }),
                },
                "session.compacted" | "session.compaction.started" => {
                    Ok(Self::SessionCompacted(WireSessionIdProps {
                        session_id: str_field(&props, "sessionID"),
                    }))
                }
                "session.error" => Ok(Self::SessionError(serde_json::from_value(props)?)),
                "message.updated" => Ok(Self::MessageUpdated(serde_json::from_value(props)?)),
                "message.part.updated" => {
                    Ok(Self::MessagePartUpdated(serde_json::from_value(props)?))
                }
                "message.part.delta" => Ok(Self::MessagePartDelta(serde_json::from_value(props)?)),
                "session.text.delta" => Ok(Self::MessagePartDelta(text_delta(&props, "text"))),
                "session.reasoning.delta" => {
                    Ok(Self::MessagePartDelta(text_delta(&props, "reasoning")))
                }
                "session.tool.input.started" => Ok(Self::MessagePartUpdated(tool_update(
                    &props,
                    WireToolState::Running {
                        input: BTreeMap::new(),
                        title: None,
                        metadata: None,
                        time: None,
                    },
                ))),
                "session.tool.called" | "session.tool.progress" => {
                    Ok(Self::MessagePartUpdated(tool_update(
                        &props,
                        WireToolState::Running {
                            input: tool_input(&props),
                            title: None,
                            metadata: None,
                            time: None,
                        },
                    )))
                }
                "session.tool.success" => Ok(Self::MessagePartUpdated(tool_update(
                    &props,
                    WireToolState::Completed {
                        input: tool_input(&props),
                        output: content_text(&props),
                        title: String::new(),
                        metadata: None,
                        time: None,
                    },
                ))),
                "session.tool.failed" => Ok(Self::MessagePartUpdated(tool_update(
                    &props,
                    WireToolState::Error {
                        input: tool_input(&props),
                        error: props
                            .get("error")
                            .and_then(|err| err.get("message"))
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("tool failed")
                            .to_string(),
                        metadata: None,
                        time: None,
                    },
                ))),
                "session.step.ended" => {
                    let tokens = props
                        .get("tokens")
                        .cloned()
                        .unwrap_or(serde_json::Value::Null);
                    let parsed: Option<WireTokens> = serde_json::from_value(tokens).ok();
                    Ok(Self::MessagePartUpdated(WireMessagePartUpdatedEvent {
                        session_id: str_field(&props, "sessionID"),
                        part: WirePart::StepFinish {
                            id: "step".to_string(),
                            session_id: str_field(&props, "sessionID"),
                            message_id: str_field(&props, "assistantMessageID"),
                            reason: str_field(&props, "finish"),
                            snapshot: None,
                            cost: props
                                .get("cost")
                                .and_then(serde_json::Value::as_f64)
                                .unwrap_or(0.0),
                            tokens: parsed,
                        },
                        time: None,
                    }))
                }
                "permission.asked" => match permission_from_payload(props) {
                    Some(event) => Ok(Self::PermissionAsked(event)),
                    None => Ok(Self::Ignored { kind: env.kind }),
                },
                "question.asked" => match serde_json::from_value(props) {
                    Ok(event) => Ok(Self::QuestionAsked(event)),
                    Err(_) => Ok(Self::Ignored { kind: env.kind }),
                },
                "permission.replied" => match serde_json::from_value(props) {
                    Ok(event) => Ok(Self::PermissionReplied(event)),
                    Err(_) => Ok(Self::Ignored { kind: env.kind }),
                },
                "question.replied" | "form.replied" | "question.rejected" | "form.cancelled" => {
                    let request_id = request_id_field(&props);
                    let event = WireQuestionRepliedEvent {
                        session_id: str_field(&props, "sessionID"),
                        request_id,
                    };
                    if env.kind.ends_with("rejected") || env.kind.ends_with("cancelled") {
                        Ok(Self::QuestionRejected(event))
                    } else {
                        Ok(Self::QuestionReplied(event))
                    }
                }
                "form.created" => {
                    if let Some(event) = question_from_form(&props) {
                        Ok(Self::QuestionAsked(event))
                    } else {
                        match serde_json::from_value(props) {
                            Ok(event) => Ok(Self::QuestionAsked(event)),
                            Err(_) => Ok(Self::Ignored { kind: env.kind }),
                        }
                    }
                }
                _ => Ok(Self::Ignored { kind: env.kind }),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::wire::*;
    use super::*;

    fn fixture_path(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("opencode")
            .join(name)
    }

    fn read_fixture(name: &str) -> Vec<u8> {
        let path = fixture_path(name);
        fs::read(&path).unwrap_or_else(|err| panic!("missing fixture {}: {err}", path.display()))
    }

    #[test]
    fn context_gauge_percent_clamps_and_handles_zero() {
        assert_eq!(
            ContextGauge {
                used_tokens: 100,
                window_tokens: 0
            }
            .percent(),
            0
        );
        assert_eq!(
            ContextGauge {
                used_tokens: 131_072,
                window_tokens: 262_144
            }
            .percent(),
            50
        );
        assert_eq!(
            ContextGauge {
                used_tokens: 500_000,
                window_tokens: 262_144
            }
            .percent(),
            100
        );
    }

    #[test]
    fn deserializes_health_and_sessions() {
        let health: WireHealth = serde_json::from_slice(&read_fixture("health.json")).unwrap();
        assert!(health.healthy);
        assert_eq!(health.version, "1.19.5");

        let created: WireSession =
            serde_json::from_slice(&read_fixture("session_create.json")).unwrap();
        assert!(created.id.starts_with("ses_"));
        assert_eq!(created.into_summary().title, "Spike Session");

        let list: Vec<WireSession> =
            serde_json::from_slice(&read_fixture("session_list.json")).unwrap();
        assert_eq!(list.len(), 1);

        let forked: WireSession =
            serde_json::from_slice(&read_fixture("session_fork.json")).unwrap();
        assert!(forked.title.contains("fork"));

        let reverted: WireSession =
            serde_json::from_slice(&read_fixture("session_revert.json")).unwrap();
        assert!(reverted.revert.is_some());
    }

    #[test]
    fn deserializes_messages_tools_and_diffs() {
        let text_msgs: Vec<WireMessageEnvelope> =
            serde_json::from_slice(&read_fixture("messages_after_text.json")).unwrap();
        assert_eq!(text_msgs.len(), 2);
        let assistant = text_msgs[1].clone().into_domain();
        assert_eq!(assistant.role, AgentRole::Assistant);
        assert!(assistant.reasoning.contains("Let me think briefly."));
        assert!(assistant.text.contains("Hello from Fortytwo mock!"));
        assert_eq!(assistant.tokens_cached, 64);

        let tool_msgs: Vec<WireMessageEnvelope> =
            serde_json::from_slice(&read_fixture("messages_after_tool.json")).unwrap();
        let all_tools: Vec<ToolCallItem> = tool_msgs
            .into_iter()
            .flat_map(|env| env.into_domain().tools)
            .collect();
        assert!(all_tools.iter().any(|t| t.tool == "read"
            && t.status == ToolCallStatus::Completed
            && t.input_summary.contains("sample.txt")));
        let edit_tool = all_tools
            .iter()
            .find(|t| t.tool == "edit")
            .expect("edit tool present");
        assert_eq!(edit_tool.status, ToolCallStatus::Completed);
        assert!(edit_tool
            .diff
            .as_deref()
            .is_some_and(|diff| diff.contains("+hello tender harness v2")));

        let question_msgs: Vec<WireMessageEnvelope> =
            serde_json::from_slice(&read_fixture("messages_after_question.json")).unwrap();
        assert!(question_msgs.iter().any(|m| m
            .parts
            .iter()
            .any(|p| matches!(p, WirePart::Tool { tool, .. } if tool == "question"))));
    }

    #[test]
    fn deserializes_permissions_questions_diffs_and_errors() {
        let perms: Vec<WirePermissionRequest> =
            serde_json::from_slice(&read_fixture("permission_list.json")).unwrap();
        assert_eq!(perms.len(), 1);
        let perm = perms[0].clone().into_domain();
        assert_eq!(perm.permission, "edit");
        assert!(perm
            .filepath
            .as_deref()
            .is_some_and(|p| p.ends_with("sample.txt")));
        assert!(perm
            .diff
            .as_deref()
            .is_some_and(|d| d.contains("+hello tender harness v2")));

        let questions: Vec<WireQuestionRequest> =
            serde_json::from_slice(&read_fixture("question_list.json")).unwrap();
        assert_eq!(questions.len(), 1);
        let question = questions[0].clone().into_domain();
        assert_eq!(question.questions.len(), 1);
        assert_eq!(question.questions[0].header, "Target");
        assert_eq!(question.questions[0].options.len(), 2);

        let empty_diff: Vec<WireSnapshotFileDiff> =
            serde_json::from_slice(&read_fixture("session_diff.json")).unwrap();
        assert!(empty_diff.is_empty());

        let populated_diff: Vec<WireSnapshotFileDiff> = serde_json::from_str(
            r#"[{"file":"src/main.rs","patch":"@@ -1 +1 @@\n-a\n+b","additions":1,"deletions":1,"status":"modified"}]"#,
        )
        .unwrap();
        assert_eq!(populated_diff[0].clone().into_domain().additions, 1);

        let err_404: WireApiError =
            serde_json::from_slice(&read_fixture("error_404.json")).unwrap();
        assert_eq!(err_404.name, "NotFoundError");

        let err_400: WireApiError =
            serde_json::from_slice(&read_fixture("error_400.json")).unwrap();
        assert_eq!(err_400.name, "BadRequest");
    }

    #[test]
    fn deserializes_entire_sse_stream_fixture() {
        let raw = String::from_utf8(read_fixture("sse_stream.txt")).unwrap();
        let mut count = 0usize;
        let mut saw_connected = false;
        let mut saw_session_created = false;
        let mut saw_session_status = false;
        let mut saw_session_idle = false;
        let mut saw_part_updated = false;
        let mut saw_part_delta = false;
        let mut saw_perm_asked = false;
        let mut saw_perm_replied = false;
        let mut saw_q_asked = false;
        let mut saw_q_replied = false;
        let mut saw_deleted = false;

        for line in raw.lines() {
            let Some(payload) = crate::api::parse_sse_data(line) else {
                continue;
            };
            let event = WireEvent::from_slice(payload.as_bytes())
                .unwrap_or_else(|err| panic!("failed SSE line `{payload}`: {err}"));
            count += 1;
            match event {
                WireEvent::ServerConnected => saw_connected = true,
                WireEvent::SessionCreated(_) => saw_session_created = true,
                WireEvent::SessionStatus(_) => saw_session_status = true,
                WireEvent::SessionIdle(_) => saw_session_idle = true,
                WireEvent::MessagePartUpdated(_) => saw_part_updated = true,
                WireEvent::MessagePartDelta(_) => saw_part_delta = true,
                WireEvent::PermissionAsked(_) => saw_perm_asked = true,
                WireEvent::PermissionReplied(_) => saw_perm_replied = true,
                WireEvent::QuestionAsked(_) => saw_q_asked = true,
                WireEvent::QuestionReplied(_) => saw_q_replied = true,
                WireEvent::SessionDeleted(_) => saw_deleted = true,
                _ => {}
            }
        }

        assert!(count >= 200, "expected >=200 SSE events, got {count}");
        assert!(saw_connected);
        assert!(saw_session_created);
        assert!(saw_session_status);
        assert!(saw_session_idle);
        assert!(saw_part_updated);
        assert!(saw_part_delta);
        assert!(saw_perm_asked);
        assert!(saw_perm_replied);
        assert!(saw_q_asked);
        assert!(saw_q_replied);
        assert!(saw_deleted);
    }

    #[test]
    fn regression_wire_tokens_diff_synthesis_and_null_tolerance() {
        let session: WireSession = serde_json::from_str(
            r#"{
                "id":"ses_tok",
                "title":"Tokens",
                "directory":".",
                "time":{"created":1,"updated":2},
                "tokens":{"input":120,"output":30,"cache":{"read":400,"write":25}}
            }"#,
        )
        .unwrap();
        let summary = session.into_summary();
        assert_eq!(summary.tokens_in, 545);
        assert_eq!(summary.tokens_cached, 400);
        assert_eq!(summary.tokens_out, 30);

        let diff: WireSnapshotFileDiff = serde_json::from_str(
            r#"{"file":"src/lib.rs","patch":"","before":"a\nb\nc\n","after":"a\nB\nc\n","additions":1,"deletions":1}"#,
        )
        .unwrap();
        let domain_diff = diff.into_domain();
        assert!(domain_diff.patch.contains("--- a/src/lib.rs"));
        assert!(domain_diff.patch.contains("-b\n+B\n"));

        let err: WireApiError =
            serde_json::from_str(r#"{"name":"ProviderAuthError","data":{"message":null}}"#)
                .unwrap();
        assert_eq!(err.data.message, "");

        let perm: WirePermissionRequest = serde_json::from_str(
            r#"{"id":"per_1","sessionID":"ses_1","permission":"bash","metadata":null}"#,
        )
        .unwrap();
        assert_eq!(perm.metadata.command, None);
    }

    #[test]
    fn maps_v2_permission_form_reasoning_and_tool_events() {
        let perm = WireEvent::from_slice(
            br#"{"type":"permission.asked","data":{"id":"per_1","sessionID":"ses_1","action":"edit","resources":["src/lib.rs"],"save":["src/*"],"metadata":{"filepath":"src/lib.rs"},"source":{"type":"tool","messageID":"msg_1","id":"call_1"}}}"#,
        )
        .unwrap();
        let WireEvent::PermissionAsked(req) = perm else {
            panic!("expected permission");
        };
        let domain = req.into_domain();
        assert_eq!(domain.permission, "edit");
        assert_eq!(domain.patterns, vec!["src/lib.rs".to_string()]);
        assert_eq!(domain.always, vec!["src/*".to_string()]);
        assert_eq!(domain.filepath.as_deref(), Some("src/lib.rs"));
        assert_eq!(domain.call_id.as_deref(), Some("call_1"));

        let form = WireEvent::from_slice(
            br#"{"type":"form.created","data":{"form":{"id":"frm_1","sessionID":"ses_1","title":"Questions","metadata":{"tool":{"messageID":"msg_1","id":"call_q"}},"fields":[{"key":"q0","title":"Target","description":"Which target?","type":"string","options":[{"value":"a","label":"Proxy","description":"local"}],"custom":true},{"key":"q1","title":"Modes","type":"multiselect","options":[{"value":"b","label":"Build"}]}]}}}"#,
        )
        .unwrap();
        let WireEvent::QuestionAsked(req) = form else {
            panic!("expected form");
        };
        let domain = req.into_domain();
        assert_eq!(domain.id, "frm_1");
        assert_eq!(domain.questions.len(), 2);
        assert_eq!(domain.questions[0].header, "Target");
        assert_eq!(domain.questions[0].options[0].label, "Proxy");
        assert!(!domain.questions[0].multiple);
        assert!(domain.questions[1].multiple);
        assert_eq!(domain.call_id.as_deref(), Some("call_q"));

        let replied = WireEvent::from_slice(
            br#"{"type":"form.replied","data":{"id":"frm_1","sessionID":"ses_1","answer":{"q0":"Proxy"}}}"#,
        )
        .unwrap();
        let WireEvent::QuestionReplied(ev) = replied else {
            panic!("expected form reply");
        };
        assert_eq!(ev.request_id, "frm_1");

        let delta = WireEvent::from_slice(
            br#"{"type":"session.reasoning.delta","data":{"sessionID":"ses_1","assistantMessageID":"msg_1","ordinal":0,"delta":"think"}}"#,
        )
        .unwrap();
        let WireEvent::MessagePartDelta(ev) = delta else {
            panic!("expected reasoning delta");
        };
        assert_eq!(ev.field, "reasoning");
        assert_eq!(ev.part_id, "reasoning-0");
        assert_eq!(ev.delta, "think");

        let tool = WireEvent::from_slice(
            br#"{"type":"session.tool.success","data":{"sessionID":"ses_1","assistantMessageID":"msg_1","id":"call_1","content":[{"type":"text","text":"ok"},{"type":"file","uri":"file://x","mime":"text/plain"}],"executed":true}}"#,
        )
        .unwrap();
        let WireEvent::MessagePartUpdated(ev) = tool else {
            panic!("expected tool success");
        };
        let item = ev.part.to_tool_call().expect("tool");
        assert_eq!(item.output.as_deref(), Some("ok"));
        assert_eq!(item.id, "call_1");
        assert!(item.tool.is_empty());
    }
}
