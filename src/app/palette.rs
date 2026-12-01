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
            label: "Choose Agent permissions…".to_string(),
            description: format!("Current policy: {}", self.agent.policy.as_str()),
            action: PaletteAction::OpenPermissionsMenu,
        });
        items.push(PaletteItem {
            label: "Choose theme…".to_string(),
            description: format!("Current theme: {}", self.theme_id.display_name()),
            action: PaletteAction::OpenThemeMenu,
        });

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

        for (idx, hist_item) in self.sessions().iter().take(8).enumerate() {
            items.push(PaletteItem {
                label: format!("Open conversation: {}", hist_item.title),
                description: format!(
                    "Created {} · {}",
                    hist_item.created,
                    crate::ui::plural(hist_item.count, "message", "messages")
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
            label: "Agent mode: Build (/build)".to_string(),
            description: "Run autonomous OpenCode Build agent in workspace".to_string(),
            action: PaletteAction::EnterAgentBuild,
        });
        items.push(PaletteItem {
            label: "Agent mode: Plan (/plan)".to_string(),
            description: "Run read-only OpenCode Plan agent".to_string(),
            action: PaletteAction::EnterAgentPlan,
        });
        items.push(PaletteItem {
            label: "Direct Chat mode (/chat)".to_string(),
            description: "Return to fast standalone FortyTwo chat".to_string(),
            action: PaletteAction::EnterChatMode,
        });
        items.push(PaletteItem {
            label: "Harness status (/harness)".to_string(),
            description: "Check OpenCode status, policy, and active session".to_string(),
            action: PaletteAction::ShowHarnessStatus,
        });
        items.push(PaletteItem {
            label: "Handoff Agent session (/handoff)".to_string(),
            description: "Summarize current context into a fresh Agent session".to_string(),
            action: PaletteAction::HandoffSession,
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
            ChoiceMenu::Model => {
                let filter = self.choice_filter.trim().to_lowercase();
                self.models
                    .iter()
                    .filter(|model| filter.is_empty() || model.to_lowercase().contains(&filter))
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
                    .collect()
            }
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
            ChoiceMenu::Permissions => [
                (
                    crate::harness::types::PermissionPolicy::Auto,
                    "auto — full trust: allow all actions automatically",
                ),
                (
                    crate::harness::types::PermissionPolicy::Ask,
                    "ask — prompt before edits, shell & web commands",
                ),
                (
                    crate::harness::types::PermissionPolicy::Strict,
                    "strict — read-only: allow read, deny edits & shell",
                ),
            ]
            .into_iter()
            .map(|(policy, desc)| {
                let active = if policy == self.agent.policy {
                    " (active)"
                } else {
                    ""
                };
                (
                    format!("{desc}{active}"),
                    PaletteAction::SetPermissions(policy),
                )
            })
            .collect(),
        }
    }

    pub fn open_model_menu(&mut self) {
        self.choice_filter.clear();
        self.spawn_models(false);
        self.open_choice_menu(ChoiceMenu::Model);
    }

    pub fn open_choice_menu(&mut self, menu: ChoiceMenu) {
        self.close_all_overlays();
        if menu != ChoiceMenu::Model {
            self.choice_filter.clear();
        }
        let options = self.choice_options(menu);
        self.choice_selected = options
            .iter()
            .position(|(_, action)| match action {
                PaletteAction::SetModel(model) => model == &self.model,
                PaletteAction::SetEffort(effort) => effort == &self.effort,
                PaletteAction::SetTheme(theme) => *theme == self.theme_id,
                PaletteAction::SetPermissions(policy) => *policy == self.agent.policy,
                _ => false,
            })
            .unwrap_or(0);
        self.choice_menu = Some(menu);
    }

    pub fn execute_palette_action(&mut self, action: PaletteAction) {
        match action {
            PaletteAction::OpenModelMenu => self.open_model_menu(),
            PaletteAction::OpenEffortMenu => self.open_choice_menu(ChoiceMenu::Effort),
            PaletteAction::OpenThemeMenu => self.open_choice_menu(ChoiceMenu::Theme),
            PaletteAction::OpenPermissionsMenu => self.open_choice_menu(ChoiceMenu::Permissions),
            PaletteAction::SetModel(model) => {
                self.set_active_model(model.clone());
                self.push(Message::note(format!("Model: {model}.")));
            }
            PaletteAction::SetTheme(theme) => {
                self.theme_id = theme;
                self.cache_width = 0;
                self.save_config();
                self.push(Message::note(format!("Theme: {}.", theme.display_name())));
            }
            PaletteAction::SetPermissions(policy) => self.set_permission_policy(policy),
            PaletteAction::OpenConversation(idx) => {
                if let Some(item) = self.sessions().get(idx).cloned() {
                    if self.agent.mode.is_agent() {
                        self.enter_chat_mode();
                    }
                    if self.load_listed(&item) {
                        self.push(Message::note(format!(
                            "Loaded conversation: {}.",
                            item.title
                        )));
                    }
                }
            }
            PaletteAction::OpenSessionPicker => {
                self.open_session_picker();
            }
            PaletteAction::OpenStats => {
                self.open_stats();
            }
            PaletteAction::ForkSession => {
                self.command("/fork");
            }
            PaletteAction::NewConversation => {
                if self.agent.mode.is_agent() {
                    self.new_agent_session();
                } else {
                    self.start_new_conversation();
                    self.push(Message::note("New conversation started."));
                }
            }
            PaletteAction::ToggleReasoning => self.toggle_reasoning(),
            PaletteAction::SetEffort(eff) => {
                self.effort = eff.clone();
                self.persist_effort();
                self.push(Message::note(format!("Effort: {eff}.")));
            }
            PaletteAction::ExportMarkdown => {
                if self.agent.mode.is_agent() {
                    self.command("/export");
                    return;
                }
                match history::export(&self.conv) {
                    Ok(path) => {
                        self.push(Message::note(format!("Exported to: {}", path.display())))
                    }
                    Err(err) => self.push(Message::error(err)),
                }
            }
            PaletteAction::CopyLastResponse => self.copy_last_response(false),
            PaletteAction::CopyLastCode => self.copy_last_response(true),
            PaletteAction::UndoLastTurn => self.command("/undo"),
            PaletteAction::RegenerateLast => self.regenerate(),
            PaletteAction::OpenHelp => self.open_help(),
            PaletteAction::EnterAgentBuild => self.command("/build"),
            PaletteAction::EnterAgentPlan => self.command("/plan"),
            PaletteAction::EnterChatMode => self.command("/chat"),
            PaletteAction::ShowHarnessStatus => self.command("/harness status"),
            PaletteAction::HandoffSession => self.command("/handoff"),
            PaletteAction::Quit => self.quit(),
        }
    }

    pub fn scroll_to_search_match(&mut self, direction: isize) {
        let query = self.search_query.trim().to_string();
        if query.is_empty() {
            return;
        }
        self.expand_matching_search_folds(&query);
        let match_lines = crate::ui::search_match_lines(self, &query);

        self.search_matches = match_lines.len();
        if match_lines.is_empty() {
            self.search_hit = None;
            return;
        }
        self.stick = false;
        let target = if direction < 0 {
            match self.search_hit {
                Some(current) => match_lines
                    .iter()
                    .rev()
                    .find(|&&line| line < current)
                    .or(match_lines.last()),
                None => match_lines
                    .iter()
                    .rev()
                    .find(|&&line| line <= self.scroll)
                    .or(match_lines.last()),
            }
        } else {
            match self.search_hit {
                Some(current) => match_lines
                    .iter()
                    .find(|&&line| line > current)
                    .or(match_lines.first()),
                None => match_lines
                    .iter()
                    .find(|&&line| line >= self.scroll)
                    .or(match_lines.first()),
            }
        };
        if let Some(&line) = target {
            self.search_hit = Some(line);
            self.scroll = line.saturating_sub(2);
        }
    }
}
