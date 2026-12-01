use super::*;

fn pick_index(arg: &str, len: usize) -> Option<usize> {
    let value = arg.parse::<usize>().ok()?;
    let index = value.checked_sub(1)?;
    if index < len {
        Some(index)
    } else {
        None
    }
}

impl App {
    pub(super) fn command(&mut self, text: &str) {
        let mut parts = text.splitn(2, char::is_whitespace);
        let name = parts.next().unwrap_or("").to_lowercase();
        let arg = parts.next().unwrap_or("").trim();
        match name.as_str() {
            "/help" | "/aide" => self.open_help(),
            "/quit" | "/q" | "/exit" => self.quit(),
            "/agent" => {
                let lower = arg.to_ascii_lowercase();
                if lower == "plan" {
                    self.enter_agent_mode(crate::harness::types::AgentMode::Plan);
                } else if lower.is_empty() || lower == "build" {
                    self.enter_agent_mode(crate::harness::types::AgentMode::Build);
                } else {
                    self.enter_agent_mode(crate::harness::types::AgentMode::Build);
                    if self.agent.mode.is_agent() {
                        self.send(arg.to_string());
                    }
                }
            }
            "/chat" => self.enter_chat_mode(),
            "/build" => self.enter_agent_mode(crate::harness::types::AgentMode::Build),
            "/plan" => self.enter_agent_mode(crate::harness::types::AgentMode::Plan),
            "/permissions" => {
                if arg.is_empty() {
                    self.push(Message::note(format!(
                        "Permission policy: {} (options: strict, ask, auto).",
                        self.agent.policy.as_str()
                    )));
                    return;
                }
                let Some(policy) = crate::harness::types::PermissionPolicy::parse(arg) else {
                    self.push(Message::error("Usage: /permissions [strict|ask|auto]"));
                    return;
                };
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
                            "Permission policy set to {}. Run /harness restart once the turn finishes.",
                            policy.as_str()
                        )));
                    } else {
                        self.restart_agent_harness();
                    }
                } else {
                    self.push(Message::note(format!(
                        "Permission policy set to {}.",
                        policy.as_str()
                    )));
                }
            }
            "/harness" => {
                let sub = arg.to_ascii_lowercase();
                match sub.as_str() {
                    "" | "status" => {
                        let status = match &self.agent.status {
                            crate::harness::types::HarnessStatus::Stopped => "stopped".to_string(),
                            crate::harness::types::HarnessStatus::Starting => {
                                "starting".to_string()
                            }
                            crate::harness::types::HarnessStatus::Ready { version } => {
                                format!("ready ({version})")
                            }
                            crate::harness::types::HarnessStatus::Busy => "busy".to_string(),
                            crate::harness::types::HarnessStatus::Compacting => {
                                "compacting".to_string()
                            }
                            crate::harness::types::HarnessStatus::Error(err) => {
                                format!("error: {err}")
                            }
                        };
                        let sid = self.agent.session_id.as_deref().unwrap_or("(none)");
                        self.push(Message::note(format!(
                            "Mode: {} · Status: {status} · Policy: {} · Session: {sid}",
                            self.agent.mode.badge(),
                            self.agent.policy.as_str()
                        )));
                    }
                    "logs" => {
                        let logs = self.agent_logs_snapshot();
                        if logs.is_empty() {
                            self.push(Message::note("No OpenCode harness logs yet."));
                        } else {
                            let start = logs.len().saturating_sub(20);
                            self.push(Message::note(format!(
                                "OpenCode logs (last {}):\n{}",
                                logs.len() - start,
                                logs[start..].join("\n")
                            )));
                        }
                    }
                    "restart" => self.restart_agent_harness(),
                    _ => self.push(Message::error("Usage: /harness [status|logs|restart]")),
                }
            }
            "/handoff" => self.run_handoff(arg),
            "/clear" | "/new" | "/nouveau" => {
                if self.agent.mode.is_agent() {
                    self.new_agent_session();
                } else {
                    self.start_new_conversation();
                    self.push(Message::note(
                        "Started a new conversation. The previous one is still in history.",
                    ));
                }
            }
            "/history" | "/hist" | "/historique" | "/sessions" => {
                self.open_session_picker();
            }
            "/open" | "/ouvrir" => {
                if self.agent.mode.is_agent() {
                    let Some(index) = pick_index(arg, self.agent.sessions.len()) else {
                        self.push(Message::error(
                            "Invalid number. Use /sessions to list Agent sessions.",
                        ));
                        return;
                    };
                    let id = self.agent.sessions[index].id.clone();
                    self.open_agent_session(id);
                    return;
                }
                let items = self.sessions();
                let Some(index) = pick_index(arg, items.len()) else {
                    self.push(Message::error(
                        "Invalid number. Use /sessions to list conversations.",
                    ));
                    return;
                };
                let item = items[index].clone();
                let count = item.count;
                if self.load_listed(&item) {
                    self.push(Message::note(format!(
                        "Resumed “{}” ({}).",
                        self.conv.title,
                        crate::ui::plural(count, "message", "messages")
                    )));
                } else {
                    self.push(Message::error(format!(
                        "Could not read: {}",
                        item.path.display()
                    )));
                }
            }
            "/delete" | "/supprimer" | "/suppr" | "/del" => {
                if self.agent.mode.is_agent() {
                    let Some(index) = pick_index(arg, self.agent.sessions.len()) else {
                        self.push(Message::error(
                            "Invalid number. Use /sessions to list Agent sessions.",
                        ));
                        return;
                    };
                    let id = self.agent.sessions[index].id.clone();
                    self.delete_agent_session(id);
                    return;
                }
                let items = self.sessions();
                let Some(index) = pick_index(arg, items.len()) else {
                    self.push(Message::error(
                        "Invalid number. Use /sessions to list conversations.",
                    ));
                    return;
                };
                if self.delete_session(&items[index]) {
                    self.push(Message::note(format!("Deleted: {}.", items[index].title)));
                } else {
                    self.push(Message::error("Could not delete the conversation."));
                }
            }
            "/export" => {
                if self.agent.mode.is_agent() && arg.is_empty() {
                    let sid = self.agent.session_id.as_deref().unwrap_or("agent");
                    let title = self
                        .agent
                        .sessions
                        .iter()
                        .find(|s| s.id == sid)
                        .map(|s| s.title.as_str())
                        .filter(|t| !t.trim().is_empty())
                        .unwrap_or("Agent Session");
                    match history::export_agent_session(
                        title,
                        sid,
                        &self.model,
                        &self.messages,
                        &self.agent.tools,
                        &self.agent.diffs,
                    ) {
                        Ok(path) => {
                            self.push(Message::note(format!("Exported: {}.", path.display())))
                        }
                        Err(err) => self.push(Message::error(err)),
                    }
                    return;
                }
                let picked = if arg.is_empty() {
                    self.conv.clone()
                } else {
                    let items = self.sessions();
                    let Some(index) = pick_index(arg, items.len()) else {
                        self.push(Message::error(
                            "Invalid number. Use /sessions to list conversations.",
                        ));
                        return;
                    };
                    match history::load(&items[index].path) {
                        Some(conv) => conv,
                        None => {
                            self.push(Message::error(format!(
                                "Could not read: {}",
                                items[index].path.display()
                            )));
                            return;
                        }
                    }
                };
                match history::export(&picked) {
                    Ok(path) => self.push(Message::note(format!("Exported: {}.", path.display()))),
                    Err(err) => self.push(Message::error(err)),
                }
            }
            "/system" => {
                if arg.is_empty() {
                    let current = self.conv.system_prompt();
                    self.push(Message::note(format!("Current system prompt:\n{current}")));
                    return;
                }
                let reset = arg == "reset";
                let prompt = if reset { SYSTEM } else { arg };
                self.conv.set_system_prompt(prompt);
                self.default_system_prompt = prompt.to_string();
                self.save_config();
                self.save_conv_if_started();
                self.push(Message::note(if reset {
                    "System prompt reset to the default.".to_string()
                } else {
                    format!("System prompt updated:\n{arg}")
                }));
            }
            "/reasoning" | "/think" | "/pensee" => self.toggle_reasoning(),
            "/effort" => {
                if arg.is_empty() {
                    self.open_choice_menu(ChoiceMenu::Effort);
                    return;
                }
                if !EFFORTS.contains(&arg) {
                    self.push(Message::error(format!(
                        "Available levels: {}.",
                        EFFORTS.join(", ")
                    )));
                    return;
                }
                self.effort = arg.to_string();
                self.persist_effort();
                self.push(Message::note(format!("Effort: {}.", self.effort)));
            }
            "/max-tokens" | "/taille" => match arg.parse::<u32>() {
                Ok(value) if (1..=api::MAX_OUTPUT_TOKENS).contains(&value) => {
                    self.max_tokens = value;
                    self.save_config();
                    self.push(Message::note(format!("Max output: {value} tokens.")));
                }
                _ => self.push(Message::error(format!(
                    "Choose a value between 1 and {}.",
                    api::MAX_OUTPUT_TOKENS
                ))),
            },
            "/model" | "/models" | "/modele" | "/modeles" | "/modèle" | "/modèles" => {
                if arg.is_empty() {
                    self.open_model_menu();
                    return;
                }
                if !self.models.is_empty() && !self.models.iter().any(|id| id == arg) {
                    self.push(Message::error("Unknown model. Use /model to choose one."));
                    return;
                }
                self.model = arg.to_string();
                self.save_config();
                self.push(Message::note(format!("Model: {}.", self.model)));
            }
            "/theme" | "/themes" => {
                if arg.is_empty() {
                    self.open_choice_menu(ChoiceMenu::Theme);
                    return;
                }
                if let Some(id) = crate::theme::ThemeId::parse(arg) {
                    self.theme_id = id;
                    self.cache_width = 0;
                    self.save_config();
                    self.push(Message::note(format!(
                        "Theme set to {}.",
                        id.display_name()
                    )));
                } else {
                    self.push(Message::error(
                        "Unknown theme. Options: engine, monad, tokyo, catppuccin, nord, gruvbox.",
                    ));
                }
            }
            "/setup" | "/config" | "/endpoint" => {
                self.open_setup();
            }
            "/palette" => self.open_palette(),
            "/search" | "/recherche" | "/cherche" => self.open_search(arg),
            "/regen" | "/retry" | "/regenerate" => self.regenerate(),
            "/undo" | "/rewind" => {
                if self.agent.mode.is_agent() {
                    self.revert_agent_turn();
                    return;
                }
                self.stop();
                let Some(pos) = self.messages.iter().rposition(|msg| msg.kind == Kind::User) else {
                    self.push(Message::error("There is no message to undo."));
                    return;
                };
                let user_text = self.messages[pos].body.clone();
                self.messages.truncate(pos);
                if let Some(pos) = self
                    .conv
                    .messages
                    .iter()
                    .rposition(|entry| entry.role == history::Role::User)
                {
                    self.conv.messages.truncate(pos);
                    let _ = self.save_conv();
                }
                self.input = user_text;
                self.cursor = self.input.chars().count();
                if self.search_open {
                    self.close_search();
                }
                self.cache_width = 0;
                self.stick = true;
                self.expanded_code.clear();
                self.push(Message::note(
                    "Last turn undone. The prompt was restored to the input.",
                ));
            }
            "/copy" | "/copier" => self.copy_last_response(arg == "code"),
            "/cost" | "/stats" => self.open_stats(),
            "/workspace" | "/ws" | "/cwd" => {
                if arg.is_empty() {
                    self.push(Message::note(format!(
                        "Workspace: {}.",
                        self.workspace.display()
                    )));
                    return;
                }
                match self.set_workspace_path(arg) {
                    Ok(path) => self.push(Message::note(format!("Workspace: {}.", path.display()))),
                    Err(err) => self.push(Message::error(err)),
                }
            }
            "/fork" => {
                if self.agent.mode.is_agent() {
                    self.fork_agent_session();
                    return;
                }
                let mut forked =
                    Conversation::new_with_system_prompt(&self.model, self.conv.system_prompt());
                forked.messages = self.conv.messages.clone();
                forked.effort = self.effort.clone();
                forked.workspace = self.workspace.to_string_lossy().into_owned();
                let base = if self.conv.title_custom {
                    self.conv.title.clone()
                } else {
                    history::title_of(&self.conv)
                };
                forked.title = format!("{base} (branch)");
                forked.title_custom = true;
                self.invalidate_sessions();
                if let Err(e) = history::save(&mut forked) {
                    self.push(Message::error(e));
                } else {
                    self.conv = forked;
                    self.push(Message::note(format!(
                        "Created a new conversation branch (ID: {}).",
                        self.conv.id
                    )));
                }
            }
            "/title" | "/titre" | "/rename" => {
                if arg.is_empty() {
                    self.push(Message::note(format!(
                        "Current title: “{}”.",
                        self.conv.title
                    )));
                } else {
                    self.conv.title = arg.to_string();
                    self.conv.title_custom = true;
                    let _ = self.save_conv();
                    self.push(Message::note(format!("Title updated to “{arg}”.")));
                }
            }
            _ => self.push(Message::error("Unknown command. Use /help for the list.")),
        }
    }
}
