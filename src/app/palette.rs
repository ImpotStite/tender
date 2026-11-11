use super::*;

impl App {
    pub fn palette_items(&self) -> Vec<PaletteItem> {
        let mut items = Vec::new();

        items.push(PaletteItem {
            label: "Choose model…".to_string(),
            description: format!("Current model: {}", self.model),
            action: PaletteAction::OpenModelMenu,
        });
        items.push(PaletteItem {
            label: "Choose reasoning effort…".to_string(),
            description: format!("Current effort: {}", self.effort),
            action: PaletteAction::OpenEffortMenu,
        });
        items.push(PaletteItem {
            label: "Choose theme…".to_string(),
            description: format!("Current theme: {}", self.theme_id.display_name()),
            action: PaletteAction::OpenThemeMenu,
        });

        // Common actions
        items.push(PaletteItem {
            label: "Session manager (Ctrl+O / Left Arrow)".to_string(),
            description: "Browse, preview, and load conversations".to_string(),
            action: PaletteAction::OpenSessionPicker,
        });

        items.push(PaletteItem {
            label: "API usage and costs (F2 / /cost)".to_string(),
            description: "View token usage, cached tokens, and estimated costs".to_string(),
            action: PaletteAction::OpenStats,
        });

        items.push(PaletteItem {
            label: "Branch the current conversation (/fork)".to_string(),
            description: "Create a new branch from the current conversation".to_string(),
            action: PaletteAction::ForkSession,
        });

        items.push(PaletteItem {
            label: "New conversation".to_string(),
            description: "Clear the display and start a new conversation".to_string(),
            action: PaletteAction::NewConversation,
        });

        let r_label = if self.show_reasoning {
            "Hide reasoning"
        } else {
            "Show reasoning"
        };
        items.push(PaletteItem {
            label: r_label.to_string(),
            description: "Toggle reasoning display".to_string(),
            action: PaletteAction::ToggleReasoning,
        });

        // Recent conversations
        for (idx, hist_item) in history::list().iter().take(8).enumerate() {
            items.push(PaletteItem {
                label: format!("Open conversation: {}", hist_item.title),
                description: format!(
                    "Created {} · {} messages",
                    hist_item.created, hist_item.count
                ),
                action: PaletteAction::OpenConversation(idx),
            });
        }

        items.push(PaletteItem {
            label: "Export as Markdown".to_string(),
            description: "Save the conversation as a .md file".to_string(),
            action: PaletteAction::ExportMarkdown,
        });

        items.push(PaletteItem {
            label: "Copy the latest response".to_string(),
            description: "Copy the full assistant response (Ctrl+Y)".to_string(),
            action: PaletteAction::CopyLastResponse,
        });

        items.push(PaletteItem {
            label: "Copy the latest code block".to_string(),
            description: "Extract and copy only the latest code block (/copy code)".to_string(),
            action: PaletteAction::CopyLastCode,
        });

        items.push(PaletteItem {
            label: "Undo the last turn (/undo)".to_string(),
            description: "Remove the last response and restore your prompt to the input"
                .to_string(),
            action: PaletteAction::UndoLastTurn,
        });

        items.push(PaletteItem {
            label: "Regenerate the last response (/regen)".to_string(),
            description: "Keep the conversation and ask again for the last prompt".to_string(),
            action: PaletteAction::RegenerateLast,
        });

        items.push(PaletteItem {
            label: "Keyboard shortcuts".to_string(),
            description: "View available commands and keyboard shortcuts".to_string(),
            action: PaletteAction::OpenHelp,
        });

        items.push(PaletteItem {
            label: "Quit the application".to_string(),
            description: format!("Close {}", crate::APP_NAME),
            action: PaletteAction::Quit,
        });

        items
    }

    pub fn filtered_palette_items(&self) -> Vec<PaletteItem> {
        let query = self.palette_input.trim().to_lowercase();
        let all = self.palette_items();
        if query.is_empty() {
            return all;
        }
        all.into_iter()
            .filter(|it| {
                it.label.to_lowercase().contains(&query)
                    || it.description.to_lowercase().contains(&query)
            })
            .collect()
    }

    pub fn choice_options(&self, menu: ChoiceMenu) -> Vec<(String, PaletteAction)> {
        match menu {
            ChoiceMenu::Model => self
                .models
                .iter()
                .map(|model| {
                    let active = if model == &self.model {
                        " (active)"
                    } else {
                        ""
                    };
                    (
                        format!("{model}{active}"),
                        PaletteAction::SetModel(model.clone()),
                    )
                })
                .collect(),
            ChoiceMenu::Effort => EFFORTS
                .iter()
                .map(|effort| {
                    let active = if *effort == self.effort {
                        " (active)"
                    } else {
                        ""
                    };
                    (
                        format!("{effort}{active}"),
                        PaletteAction::SetEffort(effort.to_string()),
                    )
                })
                .collect(),
            ChoiceMenu::Theme => crate::theme::ThemeId::all()
                .iter()
                .map(|theme| {
                    let active = if *theme == self.theme_id {
                        " (active)"
                    } else {
                        ""
                    };
                    (
                        format!("{}{active}", theme.display_name()),
                        PaletteAction::SetTheme(*theme),
                    )
                })
                .collect(),
        }
    }

    pub fn open_choice_menu(&mut self, menu: ChoiceMenu) {
        let options = self.choice_options(menu);
        self.choice_selected = options
            .iter()
            .position(|(_, action)| match action {
                PaletteAction::SetModel(model) => model == &self.model,
                PaletteAction::SetEffort(effort) => effort == &self.effort,
                PaletteAction::SetTheme(theme) => *theme == self.theme_id,
                _ => false,
            })
            .unwrap_or(0);
        self.choice_menu = Some(menu);
    }

    pub fn execute_palette_action(&mut self, action: PaletteAction) {
        match action {
            PaletteAction::OpenModelMenu => self.open_choice_menu(ChoiceMenu::Model),
            PaletteAction::OpenEffortMenu => self.open_choice_menu(ChoiceMenu::Effort),
            PaletteAction::OpenThemeMenu => self.open_choice_menu(ChoiceMenu::Theme),
            PaletteAction::SetModel(model) => {
                self.model = model.clone();
                self.save_config();
                self.push(Message::note(format!("Model: {model}.")));
            }
            PaletteAction::SetTheme(theme) => {
                self.theme_id = theme;
                self.cache_width = 0;
                self.save_config();
                self.push(Message::note(format!("Theme: {}.", theme.display_name())));
            }
            PaletteAction::OpenConversation(idx) => {
                let items = history::list();
                if let Some(item) = items.get(idx) {
                    if self.streaming {
                        self.stop();
                    }
                    if let Some(conv) = history::load(&item.path) {
                        self.pending_user = None;
                        self.messages.clear();
                        for entry in &conv.messages {
                            match entry.role.as_str() {
                                "user" => self.messages.push(Message::user(entry.content.clone())),
                                "assistant" => {
                                    let mut a = Message::assistant();
                                    a.body = entry.content.clone();
                                    a.reasoning = entry.reasoning.clone();
                                    a.pending = false;
                                    self.messages.push(a);
                                }
                                _ => {}
                            }
                        }
                        self.model = conv.model.clone();
                        self.conv = conv;
                        self.scroll = usize::MAX;
                        self.stick = true;
                        self.cache_width = 0;
                        self.push(Message::note(format!(
                            "Loaded conversation: {}.",
                            item.title
                        )));
                    }
                }
            }
            PaletteAction::OpenSessionPicker => {
                self.session_picker_open = true;
                self.session_picker_selected = 0;
                self.update_session_preview();
            }
            PaletteAction::OpenStats => {
                self.stats_open = true;
            }
            PaletteAction::ForkSession => {
                self.command("/fork");
            }
            PaletteAction::NewConversation => {
                self.stop();
                self.messages.clear();
                self.scroll = 0;
                self.stick = true;
                self.conv = self.new_conversation();
                self.cache_width = 0;
                self.push(Message::note("New conversation started."));
            }
            PaletteAction::ToggleReasoning => {
                self.show_reasoning = !self.show_reasoning;
                self.save_config();
                let state = if self.show_reasoning {
                    "visible"
                } else {
                    "hidden"
                };
                self.push(Message::note(format!("Reasoning is {state}.")));
            }
            PaletteAction::SetEffort(eff) => {
                self.effort = eff.clone();
                self.save_config();
                self.push(Message::note(format!("Effort: {eff}.")));
            }
            PaletteAction::ExportMarkdown => match history::export(&self.conv) {
                Ok(path) => self.push(Message::note(format!("Exported to: {}", path.display()))),
                Err(err) => self.push(Message::error(err)),
            },
            PaletteAction::CopyLastResponse => {
                if let Some(msg) = self
                    .messages
                    .iter()
                    .rev()
                    .find(|m| m.kind == Kind::Assistant && !m.pending)
                {
                    copy_to_clipboard(&msg.body);
                    let len = msg.body.chars().count();
                    self.push(Message::note(format!(
                        "Copied {len} characters to the clipboard."
                    )));
                } else {
                    self.push(Message::error("No response to copy."));
                }
            }
            PaletteAction::CopyLastCode => {
                if let Some(msg) = self
                    .messages
                    .iter()
                    .rev()
                    .find(|m| m.kind == Kind::Assistant && !m.pending)
                {
                    let to_copy =
                        extract_last_code_block(&msg.body).unwrap_or_else(|| msg.body.clone());
                    copy_to_clipboard(&to_copy);
                    let len = to_copy.chars().count();
                    self.push(Message::note(format!(
                        "Copied code block ({len} characters)."
                    )));
                } else {
                    self.push(Message::error("No response to copy."));
                }
            }
            PaletteAction::UndoLastTurn => {
                self.command("/undo");
            }
            PaletteAction::RegenerateLast => {
                self.regenerate();
            }
            PaletteAction::OpenHelp => {
                self.help = true;
                self.help_scroll = 0;
            }
            PaletteAction::Quit => {
                self.quit();
            }
        }
    }

    pub fn scroll_to_next_search_match(&mut self) {
        let query = self.search_query.trim().to_lowercase();
        if query.is_empty() {
            return;
        }
        let match_lines: Vec<usize> = self
            .cache_lines
            .iter()
            .enumerate()
            .filter(|(_, line)| {
                line.spans
                    .iter()
                    .any(|s| s.content.to_lowercase().contains(&query))
            })
            .map(|(idx, _)| idx)
            .collect();

        if match_lines.is_empty() {
            return;
        }
        self.search_matches = match_lines.len();
        self.stick = false;
        if let Some(&next_idx) = match_lines.iter().find(|&&l| l > self.scroll) {
            self.scroll = next_idx.saturating_sub(2);
        } else if let Some(&first) = match_lines.first() {
            self.scroll = first.saturating_sub(2);
        }
    }
}
