use super::*;

impl App {
    pub(super) fn send(&mut self, text: String) {
        if self.streaming {
            return;
        }
        let Some(key) = api::api_key() else {
            self.push(Message::error(api::MISSING_API_KEY.to_string()));
            self.open_setup();
            return;
        };

        if self.history.last().map(String::as_str) != Some(text.as_str()) {
            self.history.push(text.clone());
        }

        let mut payload = self.transcript();
        payload.push(serde_json::json!({"role": "user", "content": text}));
        let removed = api::trim_chat_messages(&mut payload, api::prompt_budget(self.max_tokens));
        if removed > 0 {
            self.push(Message::note(format!(
                "{removed} older message(s) omitted to fit within the {}-token context window.",
                api::CONTEXT_TOKENS
            )));
        }

        self.messages.push(Message::user(text.clone()));
        self.messages.push(Message::assistant());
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
        self.think.reset();
        let client = self.client.clone();
        let model = self.model.clone();
        let effort = self.effort.clone();
        let max_tokens = self.max_tokens;
        let tx = self.tx.clone();
        let endpoint = api::endpoint();
        self.spawn_chat(async move {
            api::stream_chat(
                client, key, model, effort, max_tokens, payload, endpoint, tx,
            )
            .await;
        });
    }

    pub(super) fn transcript(&self) -> Vec<serde_json::Value> {
        let system_text = self.conv.system_prompt();
        let mut out = vec![serde_json::json!({ "role": "system", "content": system_text })];
        for message in &self.messages {
            match message.kind {
                Kind::User => {
                    out.push(serde_json::json!({ "role": "user", "content": message.body }))
                }
                Kind::Assistant if !message.body.is_empty() && !message.pending => {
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
                    if self.models.iter().any(|id| id == DEFAULT_MODEL) {
                        self.model = DEFAULT_MODEL.to_string();
                    } else {
                        self.model = self.models[0].clone();
                    }
                    self.save_config();
                }
                self.booting = false;
                if self.announce_models {
                    self.announce_models = false;
                    if self.models.is_empty() {
                        self.push(Message::note("No models returned."));
                    } else {
                        let list = self.models.join("\n");
                        self.push(Message::note(format!("Models\n{list}")));
                    }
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
                if let Some(cached) = stats.cached {
                    self.session_cached = self.session_cached.saturating_add(cached);
                }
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
            Delta::Done => self.finish_stream(),
            Delta::Failed(message) => {
                self.streaming = false;
                self.interrupt_pending = false;
                self.think.reset();
                self.record(true);
                if let Some(message_slot) = self.pending_assistant() {
                    message_slot.pending = false;
                    if message_slot.body.trim().is_empty() {
                        message_slot.kind = Kind::Error;
                        message_slot.body = message;
                    } else {
                        self.push(Message::error(message));
                    }
                } else {
                    self.push(Message::error(message));
                }
                self.discard_queue();
            }
        }
    }

    pub(super) fn finish_stream(&mut self) {
        self.streaming = false;
        self.interrupt_pending = false;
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
        if let Some(message) = self.pending_assistant() {
            message.pending = false;
            message.body.push_str(&visible);
            message.reasoning.push_str(&hidden);
            if message.body.trim().is_empty() {
                if !message.reasoning.trim().is_empty() {
                    message.body = message.reasoning.clone();
                } else {
                    message.kind = Kind::Note;
                    message.body = "The model returned no response.".into();
                }
            }
        }
        self.record(false);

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
        if !self.streaming {
            return;
        }
        if let Some(job) = self.chat_job.take() {
            job.abort();
        }
        self.streaming = false;
        self.interrupt_pending = false;
        self.think.reset();
        if let Some(message) = self.pending_assistant() {
            message.pending = false;
            if message.body.trim().is_empty() {
                message.kind = Kind::Note;
                message.body = "Interrupted.".into();
            }
        }
        self.record(true);
        self.discard_queue();
    }

    pub fn quit(&mut self) {
        self.stop();
        self.should_quit = true;
    }

    pub(super) fn push(&mut self, message: Message) {
        let at = match self.messages.last() {
            Some(last) if last.kind == Kind::Assistant && last.pending => {
                self.messages.len().saturating_sub(1)
            }
            _ => self.messages.len(),
        };
        self.messages.insert(at, message);
        self.stick = true;
    }
}
