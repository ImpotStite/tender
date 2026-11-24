use super::*;
use crate::text::one_line;

fn one_based_index(arg: &str, len: usize) -> Option<usize> {
    let index = arg.parse::<usize>().ok()?.checked_sub(1)?;
    (index < len).then_some(index)
}

impl Repl {
    fn fresh_conversation(&self) -> Conversation {
        let mut conv =
            Conversation::new_with_system_prompt(&self.model, &self.default_system_prompt);
        conv.effort = self.effort.clone();
        conv.workspace = self.workspace_launch.to_string_lossy().into_owned();
        conv
    }

    pub(super) fn command(&mut self, text: &str) -> bool {
        let mut parts = text.splitn(2, char::is_whitespace);
        let command = parts.next().unwrap_or("").to_lowercase();
        let arg = parts.next().unwrap_or("").trim();
        match command.as_str() {
            "/quit" | "/q" | "/exit" => return false,
            "/help" | "/aide" => print_help(),
            "/clear" | "/new" | "/nouveau" => {
                self.workspace = self.workspace_launch.clone();
                self.conv = self.fresh_conversation();
                println!(
                    "{DIM}Started a new conversation. The previous one is still in history.{RESET}\n"
                );
            }
            "/history" | "/hist" | "/historique" | "/sessions" => self.list_conversations(),
            "/open" | "/ouvrir" | "/o" => self.open_conversation(arg),
            "/delete" | "/supprimer" | "/suppr" | "/del" => self.delete_conversation(arg),
            "/export" | "/exp" => self.export_conversation(arg),
            "/system" => {
                if arg.is_empty() {
                    let current = self.conv.system_prompt();
                    println!("{DIM}Current system prompt:{RESET}\n{current}\n");
                } else if arg == "reset" {
                    self.conv.set_system_prompt(SYSTEM);
                    self.default_system_prompt = SYSTEM.to_string();
                    self.save_settings();
                    if let Err(err) = history::save(&mut self.conv) {
                        println!("{RED}{err}{RESET}\n");
                    } else {
                        println!("{DIM}System prompt reset to the default.{RESET}\n");
                    }
                } else {
                    self.conv.set_system_prompt(arg);
                    self.default_system_prompt = arg.to_string();
                    self.save_settings();
                    if let Err(err) = history::save(&mut self.conv) {
                        println!("{RED}{err}{RESET}\n");
                    } else {
                        println!("{DIM}System prompt updated:{RESET}\n{arg}\n");
                    }
                }
            }
            "/reasoning" | "/think" | "/pensee" => {
                self.show_reasoning = !self.show_reasoning;
                self.save_settings();
                let state = if self.show_reasoning {
                    "visible"
                } else {
                    "hidden"
                };
                println!("{DIM}Reasoning is {state}.{RESET}\n");
            }
            "/effort" => {
                if !EFFORTS.contains(&arg) {
                    println!("{YELLOW}Available levels: {}{RESET}\n", EFFORTS.join(", "));
                } else {
                    self.effort = arg.to_string();
                    self.conv.effort = self.effort.clone();
                    self.save_settings();
                    if self
                        .conv
                        .messages
                        .iter()
                        .any(|entry| entry.role == history::Role::User)
                    {
                        if let Err(err) = history::save(&mut self.conv) {
                            println!("{RED}{err}{RESET}\n");
                        }
                    }
                    println!("{DIM}Effort: {}.{RESET}\n", self.effort);
                }
            }
            "/max-tokens" | "/taille" => {
                let value = arg.parse::<u32>().unwrap_or(0);
                if !(1..=api::MAX_OUTPUT_TOKENS).contains(&value) {
                    println!(
                        "{YELLOW}Choose a value between 1 and {}.{RESET}\n",
                        api::MAX_OUTPUT_TOKENS
                    );
                } else {
                    self.max_tokens = value;
                    self.save_settings();
                    println!("{DIM}Max output: {} tokens.{RESET}\n", self.max_tokens);
                }
            }
            "/model" | "/models" | "/modele" | "/modeles" | "/modèle" | "/modèles" => {
                if arg.is_empty() {
                    self.show_models();
                } else {
                    self.change_model(arg);
                }
            }
            "/theme" | "/themes" => self.change_theme(arg),
            "/undo" | "/rewind" => self.undo(),
            "/regen" | "/retry" | "/regenerate" => self.regen(),
            "/copy" | "/copier" => self.copy_last(arg == "code"),
            "/fork" => self.fork(),
            "/title" | "/titre" | "/rename" => self.rename(arg),
            "/cost" | "/stats" => self.print_stats(),
            "/search" | "/recherche" | "/cherche" => self.search(arg),
            "/workspace" | "/ws" | "/cwd" => self.set_workspace(arg),
            "/palette" => println!(
                "{DIM}The action palette is available in the full-screen interface with Ctrl+P.{RESET}\n"
            ),
            "/setup" | "/config" | "/endpoint" => println!(
                "{DIM}The API key and endpoint are set in the full-screen interface, on the first launch or with /setup. FORTYTWO_API_KEY and FORTYTWO_BASE_URL override the saved values.{RESET}\n"
            ),
            _ => println!("{YELLOW}Unknown command. Use /help for the list.{RESET}\n"),
        }
        true
    }

    pub(super) fn list_conversations(&self) {
        let items = history::list();
        if items.is_empty() {
            println!("{DIM}No saved conversations.{RESET}\n");
            return;
        }
        for (index, item) in items.iter().enumerate() {
            let mark = if item.id == self.conv.id {
                "  (current)"
            } else {
                ""
            };
            println!(
                "  {:>2}. {:<19} {:>3} msg  {}{}",
                index + 1,
                item.created,
                item.count,
                item.title,
                mark
            );
        }
        println!();
    }

    pub(super) fn open_conversation(&mut self, arg: &str) {
        let items = history::list();
        let Some(index) = one_based_index(arg, items.len()) else {
            println!("{YELLOW}Invalid number. Use /sessions to list conversations.{RESET}\n");
            return;
        };
        let Some(mut conv) = history::load(&items[index].path) else {
            println!(
                "{RED}Could not read: {}{RESET}\n",
                items[index].path.display()
            );
            return;
        };
        apply_opened_conversation(
            &mut self.model,
            &mut self.effort,
            &mut self.workspace,
            &self.workspace_launch,
            &mut conv,
        );
        let count = conv.messages.len().saturating_sub(1);
        println!(
            "{DIM}Resumed “{}” ({} messages, {}).{RESET}\n",
            items[index].title, count, self.model
        );
        self.conv = conv;
        self.print_transcript();
    }

    fn set_workspace(&mut self, arg: &str) {
        if arg.is_empty() {
            println!("{DIM}Workspace: {}{RESET}\n", self.workspace.display());
            return;
        }
        match crate::files::resolve_workspace_dir(&self.workspace_launch, arg) {
            Ok(path) => {
                self.workspace = path.clone();
                self.conv.workspace = path.to_string_lossy().into_owned();
                if self
                    .conv
                    .messages
                    .iter()
                    .any(|entry| entry.role == history::Role::User)
                {
                    if let Err(err) = history::save(&mut self.conv) {
                        println!("{RED}{err}{RESET}\n");
                        return;
                    }
                }
                println!("{DIM}Workspace: {}{RESET}\n", path.display());
            }
            Err(err) => println!("{YELLOW}{err}{RESET}\n"),
        }
    }

    pub(super) fn print_transcript(&self) {
        for entry in &self.conv.messages {
            match entry.role {
                history::Role::System => {}
                history::Role::User => println!("{GREEN}you >{RESET} {}\n", entry.content),
                history::Role::Assistant => {
                    if self.show_reasoning && !entry.reasoning.trim().is_empty() {
                        println!("{DIM}{}{RESET}\n", entry.reasoning.trim());
                    }
                    if entry.content.trim().is_empty() && !entry.reasoning.trim().is_empty() {
                        if !self.show_reasoning {
                            println!(
                                "{CYAN}{} >{RESET} {DIM}(reasoning only — use /reasoning to view it){RESET}\n",
                                crate::APP_NAME
                            );
                        }
                    } else {
                        println!("{CYAN}{} >{RESET} {}\n", crate::APP_NAME, entry.content);
                    }
                }
            }
        }
    }

    pub(super) fn change_theme(&mut self, arg: &str) {
        if arg.is_empty() {
            let list = ThemeId::all()
                .iter()
                .map(|theme| format!("{} ({})", theme.display_name(), theme.as_str()))
                .collect::<Vec<_>>()
                .join(", ");
            println!(
                "{DIM}Current theme: {}. Options: {list}.{RESET}\n",
                self.theme_id.display_name()
            );
            return;
        }
        let Some(theme) = ThemeId::parse(arg) else {
            println!(
                "{YELLOW}Unknown theme. Options: engine, monad, tokyo, catppuccin, nord, gruvbox.{RESET}\n"
            );
            return;
        };
        self.theme_id = theme;
        self.save_settings();
        println!(
            "{DIM}Theme: {}. It applies to the full-screen interface.{RESET}\n",
            theme.display_name()
        );
    }

    pub(super) fn undo(&mut self) {
        let mut removed_user = None;
        if self
            .conv
            .messages
            .last()
            .is_some_and(|entry| entry.role == history::Role::Assistant)
        {
            self.conv.messages.pop();
        }
        if self
            .conv
            .messages
            .last()
            .is_some_and(|entry| entry.role == history::Role::User)
        {
            removed_user = self.conv.messages.pop().map(|entry| entry.content);
        }
        let Some(text) = removed_user else {
            println!("{YELLOW}There is no message to undo.{RESET}\n");
            return;
        };
        if let Err(err) = history::save(&mut self.conv) {
            println!("{RED}{err}{RESET}\n");
            return;
        }
        println!("{DIM}Last turn undone.{RESET}");
        println!("{GREEN}you >{RESET} {text}\n");
    }

    pub(super) fn regen(&mut self) {
        if self
            .conv
            .messages
            .last()
            .is_some_and(|entry| entry.role == history::Role::Assistant)
        {
            self.conv.messages.pop();
        }
        let Some(text) = self.conv.messages.iter().rev().find_map(|entry| {
            if entry.role == history::Role::User {
                Some(entry.content.clone())
            } else {
                None
            }
        }) else {
            println!("{YELLOW}There is no response to regenerate.{RESET}\n");
            return;
        };
        if let Err(err) = history::save(&mut self.conv) {
            println!("{RED}{err}{RESET}\n");
            return;
        }
        println!("{DIM}Regenerating.{RESET}");
        self.send(text);
    }

    pub(super) fn copy_last(&self, code_only: bool) {
        let Some(entry) = self.conv.messages.iter().rev().find(|entry| {
            entry.role == history::Role::Assistant && !entry.content.trim().is_empty()
        }) else {
            println!("{YELLOW}No response to copy.{RESET}\n");
            return;
        };
        let text = if code_only {
            crate::app::extract_last_code_block(&entry.content)
                .unwrap_or_else(|| entry.content.clone())
        } else {
            entry.content.clone()
        };
        if crate::app::copy_to_clipboard(&text) {
            println!(
                "{DIM}Copied to the clipboard ({} characters).{RESET}\n",
                text.chars().count()
            );
        } else {
            println!("{YELLOW}Could not copy to the clipboard.{RESET}\n");
        }
    }

    pub(super) fn fork(&mut self) {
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
        match history::save(&mut forked) {
            Ok(()) => {
                println!(
                    "{DIM}Conversation branch created (ID: {}).{RESET}\n",
                    forked.id
                );
                self.conv = forked;
            }
            Err(err) => println!("{RED}{err}{RESET}\n"),
        }
    }

    pub(super) fn rename(&mut self, arg: &str) {
        if arg.is_empty() {
            println!("{DIM}Current title: “{}”.{RESET}\n", self.conv.title);
            return;
        }
        self.conv.title = arg.to_string();
        self.conv.title_custom = true;
        match history::save(&mut self.conv) {
            Ok(()) => println!("{DIM}Title updated to “{arg}”.{RESET}\n"),
            Err(err) => println!("{RED}{err}{RESET}\n"),
        }
    }

    pub(super) fn print_stats(&self) {
        let cost = if self.session_cost > 0.0 {
            self.session_cost
        } else {
            crate::app::estimate_cost(
                &self.model,
                self.session_in,
                self.session_out,
                self.session_cached,
            )
        };
        let rates = api::rates_for(&self.model);
        let promo = api::rates_note(&self.model)
            .map(|note| format!("  {note}"))
            .unwrap_or_default();
        println!(
            "{DIM}Model: {}
Context window: {} tokens
Input: {} (cache : {})
Output: {}
Estimated cost: ${:.4}  ({} /M input, {} /M cached input, {} /M output){}{RESET}\n",
            self.model,
            api::context_window_for(&self.model),
            self.session_in,
            self.session_cached,
            self.session_out,
            cost,
            api::format_per_million(rates.input),
            api::format_per_million(rates.cached),
            api::format_per_million(rates.output),
            promo
        );
    }

    pub(super) fn search(&self, arg: &str) {
        if arg.trim().is_empty() {
            println!("{YELLOW}Usage: /search <text>{RESET}\n");
            return;
        }
        let needle = arg.to_lowercase();
        let mut hits = 0usize;
        for entry in &self.conv.messages {
            if entry.role == history::Role::System {
                continue;
            }
            let in_body = entry.content.to_lowercase().contains(&needle);
            let in_reasoning = entry.reasoning.to_lowercase().contains(&needle);
            if !in_body && !in_reasoning {
                continue;
            }
            hits += 1;
            let who = if entry.role == history::Role::User {
                "you"
            } else {
                crate::APP_NAME
            };
            let source = if in_body {
                &entry.content
            } else {
                &entry.reasoning
            };
            println!("  {who} : {}", one_line(source, 90));
        }
        if hits == 0 {
            println!("{DIM}No results.{RESET}\n");
        } else {
            println!("{DIM}{hits} message(s).{RESET}\n");
        }
    }

    pub(super) fn delete_conversation(&mut self, arg: &str) {
        let items = history::list();
        let Some(index) = one_based_index(arg, items.len()) else {
            println!("{YELLOW}Invalid number. Use /sessions to list conversations.{RESET}\n");
            return;
        };
        if history::remove(&items[index].path) {
            if items[index].id == self.conv.id {
                self.workspace = self.workspace_launch.clone();
                self.conv = self.fresh_conversation();
            }
            println!("{DIM}Deleted: {}.{RESET}\n", items[index].title);
        } else {
            println!(
                "{RED}Could not delete: {}{RESET}\n",
                items[index].path.display()
            );
        }
    }

    pub(super) fn export_conversation(&self, arg: &str) {
        let selected = if arg.is_empty() {
            self.conv.clone()
        } else {
            let items = history::list();
            let Some(index) = one_based_index(arg, items.len()) else {
                println!("{YELLOW}Invalid number. Use /sessions to list conversations.{RESET}\n");
                return;
            };
            match history::load(&items[index].path) {
                Some(conv) => conv,
                None => {
                    println!(
                        "{RED}Could not read: {}{RESET}\n",
                        items[index].path.display()
                    );
                    return;
                }
            }
        };
        match history::export(&selected) {
            Ok(path) => println!("{DIM}Exported: {}{RESET}\n", path.display()),
            Err(err) => println!("{YELLOW}{err}{RESET}\n"),
        }
    }

    pub(super) fn show_models(&self) {
        match self
            .rt
            .block_on(api::fetch_models(&self.client, &self.key, &api::endpoint()))
        {
            Ok(models) if models.is_empty() => println!("{DIM}No models returned.{RESET}\n"),
            Ok(models) => {
                for model in models {
                    let mark = if model == self.model {
                        " (current)"
                    } else {
                        ""
                    };
                    println!("  {model}{mark}");
                }
                println!();
            }
            Err(err) => println!("{RED}{err}{RESET}\n"),
        }
    }

    pub(super) fn change_model(&mut self, arg: &str) {
        if arg.is_empty() {
            println!("{DIM}Current model: {}{RESET}\n", self.model);
            return;
        }
        let models =
            match self
                .rt
                .block_on(api::fetch_models(&self.client, &self.key, &api::endpoint()))
            {
                Ok(models) => models,
                Err(err) => {
                    println!("{RED}{err}{RESET}\n");
                    return;
                }
            };
        if !models.iter().any(|model| model == arg) {
            println!("{YELLOW}Unknown model. Use /model to list available models.{RESET}\n");
            return;
        }
        self.model = arg.to_string();
        self.save_settings();
        set_title(&format!("{} {}", crate::APP_NAME, self.model));
        println!("{DIM}Model: {}.{RESET}\n", self.model);
    }
}
