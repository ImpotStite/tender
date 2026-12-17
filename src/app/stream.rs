use super::*;
use std::time::{Duration, Instant};

use crate::harness::types::HarnessClient;

const QUIT_CONFIRM: Duration = Duration::from_secs(2);
const COPY_FLASH: Duration = Duration::from_millis(1500);

impl App {
    pub(super) fn send(&mut self, text: String) {
        if self.streaming {
            return;
        }
        if self.agent.mode.is_agent() {
            self.send_agent_prompt(text);
            return;
        }
        if self.history.last().map(String::as_str) != Some(text.as_str()) {
            self.history.push(text.clone());
        }
        self.push_turn_before_queued(Message::user(text.clone()), None);
        self.persist_user_turn(&text);
        self.conv.effort = self.effort.clone();
        self.persist_view();
        if let Err(error) = self.save_conv() {
            self.push(Message::error(error));
        }
        self.begin_stream(text);
    }

    pub(super) fn persist_user_turn(&mut self, text: &str) {
        let already_has_user = self
            .conv
            .messages
            .last()
            .is_some_and(|entry| entry.role == history::Role::User && entry.content == text);
        if !already_has_user {
            self.conv
                .messages
                .push(history::Entry::user(text.to_string()));
        }
    }

    fn abort_chat(&mut self) {
        if let Some(job) = self.chat_job.take() {
            job.abort();
        }
        self.chat_rx = None;
        self.streaming = false;
        self.interrupt_pending = false;
        self.stream_truncated = false;
        self.think.reset();
    }

    pub(super) fn regenerate(&mut self) {
        if self.agent.mode.is_agent() {
            if self.streaming {
                self.abort_agent();
            }
            self.discard_queue();
            let Some(prompt) = self
                .messages
                .iter()
                .rev()
                .find(|m| m.kind == Kind::User)
                .map(|m| super::agent::strip_chat_handoff_wrapper(&m.body).to_string())
            else {
                self.push(Message::error("There is no response to regenerate."));
                return;
            };
            let sid = self.agent.session_id.clone();
            let endpoints = self
                .agent_rt
                .as_ref()
                .map(|rt| (rt.client.clone(), rt.op_tx.clone()));
            if let (Some(sid), Some((client, op_tx))) = (sid, endpoints) {
                let gen = self.agent_op_gen;
                let task_prompt = prompt.clone();
                let job = self.rt.spawn(async move {
                    let msgs = match client.get_messages(&sid).await {
                        Ok(msgs) => msgs,
                        Err(err) => {
                            let _ = op_tx.send(super::agent::AgentOp::OperationFailed(err));
                            return;
                        }
                    };
                    let Some(last_user) = msgs
                        .iter()
                        .rev()
                        .find(|m| m.role == crate::harness::types::AgentRole::User)
                    else {
                        let _ = op_tx.send(super::agent::AgentOp::OperationFailed(
                            "There is no turn to undo in this Agent session.".to_string(),
                        ));
                        return;
                    };
                    let user_id = last_user.id.clone();
                    if let Err(err) = client.revert(&sid, &user_id).await {
                        let _ = op_tx.send(super::agent::AgentOp::OperationFailed(err));
                        return;
                    }
                    let remaining = match client.get_messages(&sid).await {
                        Ok(msgs) => msgs,
                        Err(err) => {
                            let _ = op_tx.send(super::agent::AgentOp::OperationFailed(err));
                            return;
                        }
                    };
                    let diffs = match client.get_diff(&sid, None).await {
                        Ok(diffs) => diffs,
                        Err(err) => {
                            let _ = op_tx.send(super::agent::AgentOp::OperationFailed(err));
                            return;
                        }
                    };
                    let _ = op_tx.send(super::agent::AgentOp::RegenReady {
                        gen,
                        prompt: task_prompt,
                        remaining,
                        diffs,
                    });
                });
                if let Some(rt) = self.agent_rt.as_mut() {
                    rt.pending_ops.push(job);
                }
                return;
            }
            self.cache_width = 0;
            self.send_agent_prompt(prompt);
            return;
        }
        if self.streaming {
            self.abort_chat();
            self.pending_user = None;
        }
        self.discard_queue();
        if self
            .messages
            .last()
            .is_some_and(|message| message.kind == Kind::Note && message.body == "Interrupted.")
        {
            self.messages.pop();
        }
        if self
            .messages
            .last()
            .is_some_and(|message| message.kind == Kind::Assistant)
        {
            self.messages.pop();
        }
        let Some(text) = self
            .messages
            .iter()
            .rev()
            .find(|message| message.kind == Kind::User)
            .map(|message| message.body.clone())
        else {
            self.push(Message::error("There is no response to regenerate."));
            return;
        };
        if let Some(last_user) = self
            .messages
            .iter_mut()
            .rev()
            .find(|message| message.kind == Kind::User)
        {
            last_user.api_content = None;
        }
        if self
            .conv
            .messages
            .last()
            .is_some_and(|entry| entry.role == history::Role::Assistant)
        {
            self.conv.messages.pop();
            let _ = self.save_conv();
        }
        self.cache_width = 0;
        self.begin_stream(text);
    }

    fn begin_stream(&mut self, text: String) {
        if self.streaming {
            return;
        }
        let Some(key) = api::api_key() else {
            self.push(Message::error(api::MISSING_API_KEY.to_string()));
            self.open_setup();
            return;
        };
        let missing = crate::files::unresolved_mentions(&text, &self.workspace);
        if !missing.is_empty() {
            self.push(Message::note(format!(
                "Could not attach: {}.",
                missing.join(", ")
            )));
        }

        let fresh_content = crate::files::user_content(&text, &self.workspace);
        if let Some(last_user) = self
            .messages
            .iter_mut()
            .rev()
            .find(|message| message.kind == Kind::User && message.body == text)
        {
            if last_user.api_content.is_none() {
                last_user.api_content = Some(fresh_content.clone());
            }
        }
        let mut payload = self.transcript();
        let last_is_user = payload
            .last()
            .is_some_and(|item| item.get("role").and_then(|role| role.as_str()) == Some("user"));
        if !last_is_user {
            payload.push(serde_json::json!({
                "role": "user",
                "content": fresh_content
            }));
        }
        let max_tokens = api::clamped_max_output(&self.model, self.max_tokens);
        let removed = api::trim_chat_messages(
            &mut payload,
            api::prompt_budget_with_overrides(&self.model, max_tokens, &self.model_overrides),
        );
        if removed > 0 {
            self.push(Message::note(format!(
                "{} omitted to fit within the {}-token context window.",
                crate::ui::plural(removed, "older message", "older messages"),
                crate::ui::format_int(api::context_window_for_with_overrides(
                    &self.model,
                    &self.model_overrides,
                )),
            )));
        }

        self.push_turn_before_queued(Message::assistant(), None);
        self.pending_user = Some(text);
        self.streaming = true;
        self.stick = true;
        self.stream_start = Some(std::time::Instant::now());
        self.stream_first_token = None;
        self.stream_tokens_seen = 0;
        self.stream_tok_per_sec = None;
        self.stream_rate_estimated = false;
        self.stream_ttft_ms = None;
        self.reasoning_start = None;
        self.reasoning_elapsed_secs = None;
        self.stream_truncated = false;
        self.think.reset();
        let request = api::ChatRequest {
            key,
            endpoint: api::endpoint(),
            model: self.model.clone(),
            effort: self.effort.clone(),
            max_tokens,
            messages: payload,
        };
        let (tx, rx) = unbounded_channel();
        self.chat_rx = Some(rx);
        self.spawn_chat(api::stream_chat(self.client.clone(), request, tx));
    }

    pub(super) fn transcript(&self) -> Vec<serde_json::Value> {
        let mut system_text = self.conv.system_prompt().to_string();
        if !self.agent.diffs.is_empty() || !self.agent.tools.is_empty() {
            let mut notes = Vec::new();
            if !self.agent.diffs.is_empty() {
                let files: Vec<String> = self
                    .agent
                    .diffs
                    .iter()
                    .take(12)
                    .map(|d| format!("{} (+{}/-{})", d.file, d.additions, d.deletions))
                    .collect();
                notes.push(format!(
                    "Workspace files modified by Agent: {}",
                    files.join(", ")
                ));
            }
            if !self.agent.tools.is_empty() {
                let recent: Vec<String> = self
                    .agent
                    .tools
                    .iter()
                    .rev()
                    .take(6)
                    .rev()
                    .map(|t| format!("{} ({:?})", t.tool, t.status).to_lowercase())
                    .collect();
                notes.push(format!("Recent Agent tool runs: {}", recent.join(", ")));
            }
            system_text.push_str("\n\n[Agent workspace state]\n");
            system_text.push_str(&notes.join("\n"));
        }
        let mut out = vec![serde_json::json!({ "role": "system", "content": system_text })];
        for message in &self.messages {
            match message.kind {
                Kind::User => {
                    let content = message.api_content.clone().unwrap_or_else(|| {
                        crate::files::user_content(&message.body, &self.workspace)
                    });
                    out.push(serde_json::json!({
                        "role": "user",
                        "content": content
                    }));
                }
                Kind::Assistant if !message.body.trim().is_empty() && !message.pending => {
                    out.push(serde_json::json!({ "role": "assistant", "content": message.body }));
                }
                _ => {}
            }
        }
        out
    }

    pub(super) fn spawn_models(&mut self, announce: bool) {
        self.announce_models = announce;
        let Some(key) = api::api_key() else {
            if announce {
                self.push(Message::error(api::MISSING_API_KEY.to_string()));
            }
            return;
        };
        let endpoint = api::endpoint();
        let client = self.client.clone();
        let tx = self.tx.clone();
        self.spawn_models_task(async move {
            api::list_models(client, key, endpoint, tx).await;
        });
    }

    pub(super) fn spawn_chat<F>(&mut self, future: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        if let Some(job) = self.chat_job.take() {
            job.abort();
        }
        self.chat_job = Some(self.rt.spawn(future));
    }

    pub(super) fn spawn_models_task<F>(&mut self, future: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        if let Some(job) = self.models_job.take() {
            job.abort();
        }
        self.models_job = Some(self.rt.spawn(future));
    }

    pub(super) fn on_delta(&mut self, delta: Delta) {
        match delta {
            Delta::Models(ids) => {
                self.models = ids;
                if !self.models.is_empty() && !self.models.iter().any(|id| id == &self.model) {
                    let next = if self.models.iter().any(|id| id == DEFAULT_MODEL) {
                        DEFAULT_MODEL.to_string()
                    } else {
                        self.models[0].clone()
                    };
                    self.set_active_model(next);
                }
                self.booting = false;
                self.announce_models = false;
                if self.choice_menu == Some(ChoiceMenu::Model) {
                    self.open_choice_menu(ChoiceMenu::Model);
                }
            }
            Delta::ModelsFailed(message) => {
                self.booting = false;
                self.announce_models = false;
                self.push(Message::error(message));
            }
            Delta::Content(chunk) => {
                let now = std::time::Instant::now();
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
                self.stream_tokens_seen += (chunk.chars().count() / 4).max(1);
                if self.stream_rate_estimated || self.stream_tok_per_sec.is_none() {
                    self.stream_rate_estimated = true;
                    if let Some(ft) = self.stream_first_token {
                        let el = now.duration_since(ft).as_secs_f32();
                        if el > 0.1 {
                            self.stream_tok_per_sec = Some(self.stream_tokens_seen as f32 / el);
                        }
                    }
                }
                let (visible, hidden) = self.think.feed(&chunk);
                if let Some(message) = self.pending_assistant() {
                    message.body.push_str(&visible);
                    message.reasoning.push_str(&hidden);
                }
                self.stick_if_needed();
            }
            Delta::Reasoning(chunk) => {
                if self.reasoning_start.is_none() {
                    self.reasoning_start = Some(std::time::Instant::now());
                }
                if let Some(r_start) = self.reasoning_start {
                    self.reasoning_elapsed_secs = Some(r_start.elapsed().as_secs_f32());
                }
                if let Some(message) = self.pending_assistant() {
                    message.reasoning.push_str(&chunk);
                }
            }
            Delta::Usage(stats) => {
                self.session_in = self.session_in.saturating_add(stats.prompt);
                self.session_out = self.session_out.saturating_add(stats.completion);
                let cached = stats.cached.unwrap_or(0);
                if cached > 0 {
                    self.session_cached = self.session_cached.saturating_add(cached);
                }
                self.session_cost +=
                    crate::api::rates_for(&self.model).cost(stats.prompt, stats.completion, cached);
                self.session_cost_tracked = true;
                if let Some(message) = self
                    .messages
                    .iter_mut()
                    .rev()
                    .find(|message| message.kind == Kind::Assistant)
                {
                    message.tokens_in = Some(stats.prompt);
                    message.tokens_out = Some(stats.completion);
                    message.tokens_cached = stats.cached;
                }
                if let Some(ft) = self.stream_first_token {
                    let el = ft.elapsed().as_secs_f32();
                    if el > 0.05 && stats.completion > 0 {
                        self.stream_tok_per_sec = Some(stats.completion as f32 / el);
                        self.stream_rate_estimated = false;
                    }
                }
                self.cache_stable = usize::MAX;
            }
            Delta::Truncated => {
                self.stream_truncated = true;
            }
            Delta::Done => self.finish_stream(),
            Delta::Failed(message) => {
                self.streaming = false;
                self.interrupt_pending = false;
                self.stream_truncated = false;
                self.think.reset();
                let followup = if let Some(message_slot) = self.pending_assistant() {
                    message_slot.pending = false;
                    if message_slot.body.trim().is_empty()
                        && message_slot.reasoning.trim().is_empty()
                    {
                        message_slot.kind = Kind::Error;
                        message_slot.body = message;
                        None
                    } else {
                        message_slot.partial = true;
                        Some(message)
                    }
                } else {
                    self.push(Message::error(message));
                    None
                };
                self.record(true);
                if let Some(message) = followup {
                    self.push(Message::error(message));
                }
                self.discard_queue();
            }
        }
    }

    pub(super) fn finish_stream(&mut self) {
        self.streaming = false;
        self.interrupt_pending = false;
        let truncated = self.stream_truncated;
        self.stream_truncated = false;
        if let Some(start) = self.stream_start {
            if start.elapsed().as_secs() >= 3 {
                use std::io::Write;
                let _ = write!(std::io::stdout(), "\x07");
                let _ = std::io::stdout().flush();
            }
        }
        if let Some(r_start) = self.reasoning_start {
            if self.reasoning_elapsed_secs.is_none() {
                self.reasoning_elapsed_secs = Some(r_start.elapsed().as_secs_f32());
            }
        }
        let (visible, hidden) = self.think.finish();
        let mut toast_note: Option<String> = None;
        let mut record_partial = false;
        if let Some(message) = self.pending_assistant() {
            message.pending = false;
            message.body.push_str(&visible);
            message.reasoning.push_str(&hidden);
            if truncated {
                message.partial = true;
                record_partial = true;
            }
            if message.body.trim().is_empty() {
                message.body.clear();
                if !message.reasoning.trim().is_empty() {
                    toast_note = Some(if truncated {
                        format!(
                            "Response hit max_tokens ({}) during reasoning. Press Ctrl+T to inspect it or raise /max-tokens.",
                            self.max_tokens
                        )
                    } else {
                        "Model returned reasoning without a final answer. Press Ctrl+T to view it."
                            .into()
                    });
                } else {
                    message.kind = Kind::Note;
                    message.body = "The model returned no response.".into();
                }
            } else if truncated {
                toast_note = Some(format!(
                    "Response reached max_tokens ({}). Use /max-tokens to raise the limit.",
                    self.max_tokens
                ));
            }
        }
        self.record(record_partial);
        if let Some(note) = toast_note {
            self.push(Message::note(note));
        }
        if !self.stick {
            self.notify_ready = true;
        }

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

    pub(super) fn pending_assistant(&mut self) -> Option<&mut Message> {
        self.messages
            .iter_mut()
            .rev()
            .find(|message| message.kind == Kind::Assistant && message.pending)
    }

    pub(super) fn stick_if_needed(&mut self) {
        if self.stick {
            self.scroll = usize::MAX;
        }
    }

    pub(super) fn queue_outgoing(&mut self, text: String) {
        self.message_queue.push_back(text.clone());
        self.messages.push(Message::queued(text));
        self.cache_width = 0;
        self.stick = true;
    }

    pub(super) fn discard_queue(&mut self) {
        let queued: Vec<String> = self
            .messages
            .iter()
            .filter(|message| message.kind == Kind::Queued)
            .map(|message| message.body.clone())
            .collect();
        if queued.is_empty() && self.message_queue.is_empty() {
            return;
        }
        self.message_queue.clear();
        self.messages.retain(|message| message.kind != Kind::Queued);
        self.cache_width = 0;
        if queued.is_empty() {
            return;
        }
        let shown: Vec<String> = queued.iter().map(|text| clip_note(text)).collect();
        let note = if shown.len() == 1 {
            format!("Queued message cancelled: {}", shown[0])
        } else {
            format!(
                "{} queued messages cancelled: {}",
                shown.len(),
                shown.join(" · ")
            )
        };
        self.push(Message::note(note));
    }

    pub fn stop(&mut self) {
        if self.agent.mode.is_agent() {
            if self.streaming {
                self.abort_agent();
            }
            return;
        }
        if !self.streaming {
            return;
        }
        self.abort_chat();
        if let Some(message) = self.pending_assistant() {
            message.pending = false;
            if message.body.trim().is_empty() && message.reasoning.trim().is_empty() {
                message.kind = Kind::Note;
                message.body = "Interrupted.".into();
            } else {
                message.partial = true;
            }
        }
        self.record(true);
        self.discard_queue();
    }

    pub fn quit(&mut self) {
        self.stop();
        self.shutdown_agent();
        self.should_quit = true;
    }

    pub(crate) fn request_quit(&mut self) {
        let now = Instant::now();
        if self
            .quit_armed_at
            .is_some_and(|at| now.duration_since(at) <= QUIT_CONFIRM)
        {
            self.quit();
            return;
        }
        self.quit_armed_at = Some(now);
    }

    pub(crate) fn quit_confirm_active(&self) -> bool {
        self.quit_armed_at
            .is_some_and(|at| Instant::now().duration_since(at) <= QUIT_CONFIRM)
    }

    pub(crate) fn copy_flash_active(&self) -> bool {
        self.copied_code_at
            .is_some_and(|at| Instant::now().duration_since(at) <= COPY_FLASH)
    }

    pub(crate) fn copied_code(&self) -> Option<&str> {
        self.copied_code.as_deref()
    }

    pub fn poll_transients(&mut self) -> bool {
        let mut changed = false;
        if self.quit_armed_at.is_some() && !self.quit_confirm_active() {
            self.quit_armed_at = None;
            changed = true;
        }
        if self.copied_code_at.is_some() && !self.copy_flash_active() {
            self.copied_code_at = None;
            self.copied_code = None;
            changed = true;
        }
        if self.prune_toasts() {
            changed = true;
        }
        changed
    }

    pub(super) fn push(&mut self, message: Message) {
        if message.kind == Kind::Note {
            self.toast(message.body);
            return;
        }
        let at = self
            .messages
            .iter()
            .rposition(|last| last.kind == Kind::Assistant && last.pending)
            .unwrap_or(self.messages.len());
        self.messages.insert(at, message);
        self.stick = true;
    }
}
