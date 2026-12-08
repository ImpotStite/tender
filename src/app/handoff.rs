use std::time::Instant;

use super::{Kind, Message};
use crate::app::App;
use crate::harness::types::{
    AgentSessionSummary, FileDiff, HarnessClient, ToolCallItem, ToolCallStatus,
};
use crate::text::one_line;

fn status_label(status: ToolCallStatus) -> &'static str {
    match status {
        ToolCallStatus::Pending => "pending",
        ToolCallStatus::Running => "running",
        ToolCallStatus::Completed => "completed",
        ToolCallStatus::Error => "error",
    }
}

/// Formats a compact structured handoff prompt summarizing the current Agent session.
pub fn build_handoff_summary(
    messages: &[Message],
    diffs: &[FileDiff],
    tools: &[ToolCallItem],
    extra_goal: &str,
) -> String {
    let initial_goal = messages
        .iter()
        .find(|m| m.kind == Kind::User && !m.body.trim().is_empty())
        .map(|m| one_line(m.body.trim(), 320))
        .unwrap_or_else(|| "Continue the active workspace task.".to_string());

    let latest_context = messages
        .iter()
        .rev()
        .find(|m| m.kind == Kind::Assistant && !m.body.trim().is_empty())
        .map(|m| one_line(m.body.trim(), 600))
        .unwrap_or_else(|| "(No assistant response recorded yet.)".to_string());

    let mut out = String::new();
    out.push_str("## Handoff Context\n\n");
    out.push_str("### Initial Goal\n");
    out.push_str(&initial_goal);
    out.push_str("\n\n### Modified Files\n");
    if diffs.is_empty() {
        out.push_str("- (none yet)\n");
    } else {
        for diff in diffs {
            out.push_str(&format!(
                "- `{}` (+{}/-{})\n",
                diff.file, diff.additions, diff.deletions
            ));
        }
    }

    out.push_str("\n### Recent Tool Activity\n");
    if tools.is_empty() {
        out.push_str("- (none)\n");
    } else {
        let start = tools.len().saturating_sub(8);
        for tool in &tools[start..] {
            let detail = one_line(
                tool.title
                    .as_deref()
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or(&tool.input_summary),
                120,
            );
            out.push_str(&format!(
                "- `{}` ({}): {}\n",
                tool.tool,
                status_label(tool.status),
                detail
            ));
        }
    }

    out.push_str("\n### Latest Summary\n");
    out.push_str(&latest_context);
    out.push_str("\n\n### Next Steps\n");
    let goal = extra_goal.trim();
    if goal.is_empty() {
        out.push_str(
            "Continue from the handoff context above, verify remaining changes, and report clearly.",
        );
    } else {
        out.push_str(goal);
    }
    out.push('\n');
    out
}

impl App {
    pub fn run_handoff(&mut self, extra_goal: &str) {
        if self.streaming {
            if self.agent.mode.is_agent() {
                self.abort_agent();
            } else {
                self.stop();
            }
        }
        let summary = build_handoff_summary(
            &self.messages,
            &self.agent.diffs,
            &self.agent.tools,
            extra_goal,
        );
        if self
            .agent_startup_job
            .as_ref()
            .is_some_and(|job| !job.is_finished())
            || self.agent_rt.is_none()
        {
            self.push(Message::error("The agent harness is not started."));
            return;
        }
        let (client, op_tx) = {
            let Some(rt) = self.agent_rt.as_ref() else {
                self.push(Message::error("The agent harness is not started."));
                return;
            };
            (rt.client.clone(), rt.op_tx.clone())
        };
        let job = self.rt.spawn(async move {
            match client.create_session(Some("Handoff")).await {
                Ok(session) => {
                    let _ = op_tx.send(super::agent::AgentOp::HandoffReady { summary, session });
                }
                Err(err) => {
                    let _ = op_tx.send(super::agent::AgentOp::OperationFailed(format!(
                        "Handoff failed: {err}"
                    )));
                }
            }
        });
        if let Some(rt) = self.agent_rt.as_mut() {
            rt.pending_ops.push(job);
        }
    }

    pub(crate) fn start_handoff_turn(&mut self, summary: String, created: AgentSessionSummary) {
        self.reset_agent_canvas();
        if !self.agent.mode.is_agent() {
            self.agent.mode = crate::harness::types::AgentMode::Build;
        }
        let sid = created.id.clone();
        self.agent.session_id = Some(sid.clone());
        if let Some(existing) = self.agent.sessions.iter_mut().find(|s| s.id == sid) {
            *existing = created;
        } else {
            self.agent.sessions.insert(0, created);
        }

        let req = self.build_agent_prompt_request(summary.clone());
        self.last_agent_synced_before_send = Some(0);
        let after =
            self.push_turn_before_queued(Message::user(summary), Some(Message::assistant()));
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

        let Some(ref mut rt) = self.agent_rt else {
            return;
        };
        let client = rt.client.clone();
        let op_tx = rt.op_tx.clone();
        let job = self.rt.spawn(async move {
            if let Err(err) = client.send_prompt(&sid, req).await {
                let _ = op_tx.send(super::agent::AgentOp::PromptFailed(err));
            }
        });
        rt.pending_ops.push(job);
        self.toast("Handoff started in a fresh Agent session.");
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use tokio::sync::mpsc::unbounded_channel;

    use super::*;
    use crate::harness::opencode::OpenCodeClient;
    use crate::harness::types::{
        AgentMode, AgentSessionSummary, ContextGauge, FileDiff, ToolCallItem, ToolCallStatus,
    };

    #[test]
    fn builds_structured_handoff_summary_and_resets_session_state() {
        let mut app = App::demo().expect("demo");
        app.agent.mode = AgentMode::Build;
        let client = OpenCodeClient::new("http://127.0.0.1:9", reqwest::Client::new());
        let (_tx, rx) = unbounded_channel();
        app.attach_agent_client(client, None, rx, "1.19.5", BTreeMap::new());
        // Detach live client afterward so run_handoff uses the offline unit path.
        app.agent_rt = None;

        app.messages.push(Message::user("Refactor proxy auth"));
        let mut assistant = Message::assistant();
        assistant.pending = false;
        assistant.body = "Updated proxy module and added unit tests.".into();
        app.messages.push(assistant);
        app.agent.diffs.push(FileDiff {
            file: "src/proxy.rs".into(),
            patch: "+fn check_bearer() {}".into(),
            additions: 12,
            deletions: 3,
            status: Some("modified".into()),
        });
        app.agent.tools.push(ToolCallItem {
            id: "call_1".into(),
            message_id: "msg_1".into(),
            tool: "bash".into(),
            title: Some("cargo test proxy".into()),
            status: ToolCallStatus::Completed,
            input_summary: "cargo test proxy".into(),
            input_detail: "{}".into(),
            output: Some("4 passed".into()),
            diff: None,
            error: None,
            started_ms: Some(1),
            ended_ms: Some(2),
        });
        app.agent.gauge = ContextGauge {
            used_tokens: 210_000,
            window_tokens: 262_144,
        };

        let summary = build_handoff_summary(
            &app.messages,
            &app.agent.diffs,
            &app.agent.tools,
            "Run full CI parity check",
        );
        assert!(summary.contains("## Handoff Context"));
        assert!(summary.contains("Refactor proxy auth"));
        assert!(summary.contains("`src/proxy.rs` (+12/-3)"));
        assert!(summary.contains("cargo test proxy"));
        assert!(summary.contains("Run full CI parity check"));

        app.run_handoff("Run full CI parity check");
        assert_eq!(app.agent.gauge.used_tokens, 210_000);
        assert_eq!(app.agent.diffs.len(), 1);
        assert_eq!(app.agent.tools.len(), 1);
        assert!(app.messages.iter().any(|m| m.kind == Kind::Error));
        assert!(app
            .messages
            .iter()
            .any(|m| m.body.contains("Refactor proxy auth")));

        app.start_handoff_turn(
            summary.clone(),
            AgentSessionSummary {
                id: "ses_h".into(),
                title: "Handoff".into(),
                directory: ".".into(),
                parent_id: None,
                created_ms: 0,
                updated_ms: 0,
                cost: 0.0,
                tokens_in: 0,
                tokens_out: 0,
                tokens_cached: 0,
            },
        );
        assert_eq!(app.agent.gauge.used_tokens, 0);
        assert!(app.agent.diffs.is_empty());
        assert!(app.agent.tools.is_empty());
        assert_eq!(app.agent.session_id.as_deref(), Some("ses_h"));
        let text = &app
            .messages
            .iter()
            .find(|m| m.kind == Kind::User)
            .expect("handoff user")
            .body;
        assert_eq!(text, &summary);
        assert!(text.contains("## Handoff Context"));
        assert!(text.contains("Refactor proxy auth"));
        assert!(text.contains("`src/proxy.rs` (+12/-3)"));
        assert!(text.contains("cargo test proxy"));
        assert!(text.contains("Run full CI parity check"));
    }
}
