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
            "/help" | "/aide" => {
                self.help = true;
                self.help_scroll = 0;
            }
            "/quit" | "/q" | "/exit" => self.quit(),
            "/clear" | "/new" | "/nouveau" => {
                self.stop();
                self.messages.clear();
                self.scroll = 0;
                self.stick = true;
                self.conv = self.new_conversation();
                self.push(Message::note(
                    "Started a new conversation. The previous one is still in history.",
                ));
            }
            "/history" | "/hist" | "/historique" => {
                let items = history::list();
                if items.is_empty() {
                    self.push(Message::note(format!(
                        "No saved conversations. Folder: {}",
                        history::dir().display()
                    )));
                    return;
                }
                let mut text = format!("History — {}", history::dir().display());
                for (index, item) in items.iter().enumerate() {
                    text.push_str(&format!(
                        "\n{} {}  {} msg  {}",
                        format!("{:>3}", index + 1),
                        item.created,
                        format!("{:>3}", item.count),
                        item.title
                    ));
                }
                self.push(Message::note(text));
            }
            "/open" | "/ouvrir" => {
                let items = history::list();
                let Some(index) = pick_index(arg, items.len()) else {
                    self.push(Message::error(
                        "Invalid number. Use /history to list conversations.",
                    ));
                    return;
                };
                if self.streaming {
                    self.stop();
                }
                let Some(conv) = history::load(&items[index].path) else {
                    self.push(Message::error(format!(
                        "Could not read: {}",
                        items[index].path.display()
                    )));
                    return;
                };
                let count = conv.messages.len().saturating_sub(1);
                self.pending_user = None;
                self.messages.clear();
                for entry in &conv.messages {
                    match entry.role {
                        history::Role::System => {}
                        history::Role::User => {
                            self.messages.push(Message::user(entry.content.clone()));
                        }
                        history::Role::Assistant => {
                            let mut assistant = Message::assistant();
                            assistant.body = entry.content.clone();
                            assistant.reasoning = entry.reasoning.clone();
                            assistant.pending = false;
                            self.messages.push(assistant);
                        }
                    }
                }
                self.conv = conv;
                self.scroll = 0;
                self.stick = true;
                self.push(Message::note(format!(
                    "Resumed “{}” ({} messages).",
                    self.conv.title, count
                )));
            }
            "/delete" | "/supprimer" | "/suppr" | "/del" => {
                let items = history::list();
                let Some(index) = pick_index(arg, items.len()) else {
                    self.push(Message::error(
                        "Invalid number. Use /history to list conversations.",
                    ));
                    return;
                };
                let current = items[index].id == self.conv.id;
                if current && self.streaming {
                    self.stop();
                }
                if history::remove(&items[index].path) {
                    self.push(Message::note(format!("Deleted: {}.", items[index].title)));
                    if current {
                        self.conv = self.new_conversation();
                    }
                } else {
                    self.push(Message::error("Could not delete the conversation."));
                }
            }
            "/export" => {
                let picked = if arg.is_empty() {
                    self.conv.clone()
                } else {
                    let items = history::list();
                    let Some(index) = pick_index(arg, items.len()) else {
                        self.push(Message::error(
                            "Invalid number. Use /history to list conversations.",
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
                    self.push(Message::note(format!(
                        "Current system prompt:
{current}"
                    )));
                } else if arg == "reset" {
                    self.conv.set_system_prompt(SYSTEM);
                    self.default_system_prompt = SYSTEM.to_string();
                    self.save_config();
                    if let Err(err) = history::save(&mut self.conv) {
                        self.push(Message::error(err));
                    } else {
                        self.push(Message::note("System prompt reset to the default."));
                    }
                } else {
                    self.conv.set_system_prompt(arg);
                    self.default_system_prompt = arg.to_string();
                    self.save_config();
                    if let Err(err) = history::save(&mut self.conv) {
                        self.push(Message::error(err));
                    } else {
                        self.push(Message::note(format!(
                            "System prompt updated:
{arg}"
                        )));
                    }
                }
            }
            "/reasoning" | "/think" | "/pensee" => {
                self.show_reasoning = !self.show_reasoning;
                self.save_config();
                let state = if self.show_reasoning {
                    "visible"
                } else {
                    "hidden"
                };
                self.push(Message::note(format!("Reasoning is {state}.")));
            }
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
                self.save_config();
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
            "/models" | "/modeles" => {
                if self.streaming {
                    self.push(Message::note(
                        "A response is already in progress. Press Esc to stop it.",
                    ));
                    return;
                }
                self.announce_models = true;
                self.spawn_models(true);
            }
            "/model" | "/modele" => {
                if arg.is_empty() {
                    self.open_choice_menu(ChoiceMenu::Model);
                    return;
                }
                if !self.models.is_empty() && !self.models.iter().any(|id| id == arg) {
                    self.push(Message::error(
                        "Unknown model. Use /models to list available models.",
                    ));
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
            "/palette" => {
                self.palette_open = true;
                self.palette_input.clear();
                self.palette_selected = 0;
            }
            "/search" | "/recherche" | "/cherche" => {
                self.search_open = true;
                self.search_query = arg.to_string();
                self.cache_width = 0;
            }
            "/regen" | "/retry" | "/regenerate" => {
                self.regenerate();
            }
            "/undo" | "/rewind" => {
                if self.streaming {
                    self.stop();
                }
                let mut last_user_text = None;
                while let Some(msg) = self.messages.pop() {
                    if msg.kind == Kind::Assistant {
                        continue;
                    }
                    if msg.kind == Kind::User {
                        let clean = if let Some(idx) = msg.body.find(" [joint: ") {
                            msg.body[..idx].to_string()
                        } else {
                            msg.body
                        };
                        last_user_text = Some(clean);
                        break;
                    }
                }
                if let Some(user_text) = last_user_text {
                    while let Some(entry) = self.conv.messages.pop() {
                        if entry.role == history::Role::User {
                            break;
                        }
                    }
                    let _ = history::save(&mut self.conv);
                    self.input = user_text;
                    self.cursor = self.input.chars().count();
                    self.cache_width = 0;
                    self.stick = true;
                    self.push(Message::note(
                        "Last turn undone. The prompt was restored to the input.",
                    ));
                } else {
                    self.push(Message::error("There is no message to undo."));
                }
            }
            "/copy" | "/copier" => {
                let copy_code = arg == "code";
                let last_assistant = self
                    .messages
                    .iter()
                    .rev()
                    .find(|m| m.kind == Kind::Assistant && !m.pending);
                if let Some(msg) = last_assistant {
                    let to_copy = if copy_code {
                        extract_last_code_block(&msg.body).unwrap_or_else(|| msg.body.clone())
                    } else {
                        msg.body.clone()
                    };
                    copy_to_clipboard(&to_copy);
                    let len = to_copy.chars().count();
                    self.push(Message::note(format!(
                        "Copied {len} characters to the clipboard."
                    )));
                } else {
                    self.push(Message::error("No assistant response to copy."));
                }
            }
            "/sessions" => {
                self.session_picker_open = true;
                self.session_picker_selected = 0;
                self.update_session_preview();
            }
            "/cost" | "/stats" => {
                self.stats_open = true;
            }
            "/fork" => {
                let mut forked =
                    Conversation::new_with_system_prompt(&self.model, self.conv.system_prompt());
                forked.messages = self.conv.messages.clone();
                let base = if self.conv.title_custom {
                    self.conv.title.clone()
                } else {
                    history::title_of(&self.conv)
                };
                forked.title = format!("{base} (branch)");
                forked.title_custom = true;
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
                    let _ = history::save(&mut self.conv);
                    self.push(Message::note(format!("Title updated to “{arg}”.")));
                }
            }
            _ => self.push(Message::error("Unknown command. Use /help for the list.")),
        }
    }
}
