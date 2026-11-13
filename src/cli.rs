use std::io::{self, IsTerminal, Read, Write};

use crossterm::{execute, terminal::SetTitle};
use serde_json::{json, Value};
use tokio::runtime::Runtime;

use crate::api::{self, DEFAULT_MODEL, SYSTEM};
use crate::history::{self, Conversation, Entry};
use crate::runtime;
use crate::theme::ThemeId;

mod answer;
mod commands;

use answer::ask;
const EFFORTS: [&str; 7] = ["none", "minimal", "low", "medium", "high", "xhigh", "max"];
const DIM: &str = "\x1b[2m";
const RESET: &str = "\x1b[0m";
const CYAN: &str = "\x1b[36m";
const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";
const RED: &str = "\x1b[31m";

pub fn dispatch(args: &[String]) -> Option<i32> {
    if matches!(
        args.first().map(String::as_str),
        Some("--cli")
            | Some("--check")
            | Some("--once")
            | Some("--help")
            | Some("-h")
            | Some("--version")
            | Some("-V")
            | Some("--snapshot")
            | Some("--preview")
    ) {
        #[cfg(windows)]
        let _ = crossterm::ansi_support::supports_ansi();
    }
    match args.first().map(String::as_str) {
        Some("--cli") => Some(repl()),
        Some("--check") => Some(check()),
        Some("--once") => {
            let user_arg = args.get(1).map(String::as_str);
            let piped = read_piped_stdin();
            match (user_arg, piped) {
                (Some(prompt), Some(pipe_content)) => {
                    let full_prompt =
                        format!("```\n{}\n```\n\n{}", pipe_content.trim(), prompt.trim());
                    Some(once(&full_prompt))
                }
                (Some(prompt), None) => Some(once(prompt)),
                (None, Some(pipe_content)) if !pipe_content.trim().is_empty() => {
                    Some(once(pipe_content.trim()))
                }
                _ => {
                    eprintln!(
                        "Usage: {} --once <message> (or pipe text into {} --once)",
                        crate::APP_BIN,
                        crate::APP_BIN
                    );
                    Some(2)
                }
            }
        }
        Some("--help") | Some("-h") => {
            print_usage();
            Some(0)
        }
        Some("--version") | Some("-V") => {
            println!("{} {}", crate::APP_NAME, env!("CARGO_PKG_VERSION"));
            Some(0)
        }
        Some("--snapshot") => Some(crate::snapshot::export()),
        Some("--preview") => {
            let scene = args.get(1).map(String::as_str).unwrap_or("welcome");
            Some(crate::snapshot::preview(scene))
        }
        _ => None,
    }
}

fn read_piped_stdin() -> Option<String> {
    let stdin = io::stdin();
    if stdin.is_terminal() {
        return None;
    }
    let mut buffer = String::new();
    if stdin.lock().read_to_string(&mut buffer).is_ok() && !buffer.trim().is_empty() {
        Some(buffer)
    } else {
        None
    }
}

fn print_usage() {
    let bin = crate::APP_BIN;
    println!("{}", crate::APP_NAME);
    println!("  {bin}             open the terminal interface");
    println!("  {bin} --cli       start the command-line chat");
    println!("  {bin} --check     check the connection and list models");
    println!("  {bin} --once MSG  send a prompt and exit (supports stdin piping)");
    println!("  {bin} --version   show the version");
    println!("  {bin} --help      show this help");
    println!("  API key: first-launch TUI menu, or FORTYTWO_API_KEY");
    println!("  Endpoint: first-launch TUI menu, or FORTYTWO_BASE_URL");
}

struct Connection {
    rt: Runtime,
    client: reqwest::Client,
    key: String,
    models: Vec<String>,
}

fn connect() -> Result<Connection, String> {
    let rt = runtime::build()?;
    let client = api::client()?;
    let key = api::require_api_key()?;
    let models = rt.block_on(api::fetch_models(&client, &key, &api::endpoint()))?;
    Ok(Connection {
        rt,
        client,
        key,
        models,
    })
}

fn check() -> i32 {
    let connection = match connect() {
        Ok(connection) => connection,
        Err(err) => {
            eprintln!("{err}");
            return 1;
        }
    };
    let models = &connection.models;
    if models.is_empty() {
        println!("(no models)");
    } else {
        println!("{}", models.join("\n"));
    }
    println!("selected: {}", preferred_model(models));
    0
}

fn once(prompt: &str) -> i32 {
    let Connection {
        rt,
        client,
        key,
        models,
    } = match connect() {
        Ok(connection) => connection,
        Err(err) => {
            eprintln!("{RED}{err}{RESET}");
            return 1;
        }
    };
    let prefs = load_prefs();
    let model = preferred_model(&models);
    let root = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let mut messages = vec![
        json!({"role": "system", "content": prefs.system_prompt}),
        json!({"role": "user", "content": crate::files::user_content(prompt, &root)}),
    ];
    let _ = api::trim_chat_messages(&mut messages, api::prompt_budget(prefs.max_tokens));
    match ask(
        &rt,
        &client,
        &key,
        &model,
        &prefs.effort,
        prefs.max_tokens,
        prefs.show_reasoning,
        messages,
    ) {
        Ok(turn) if !turn.answer.is_empty() => 0,
        Ok(_) => 1,
        Err(err) => {
            eprintln!("{RED}{err}{RESET}");
            1
        }
    }
}

struct Prefs {
    effort: String,
    max_tokens: u32,
    show_reasoning: bool,
    theme_id: ThemeId,
    system_prompt: String,
}

fn load_prefs() -> Prefs {
    let settings = history::load_settings();
    let effort = settings
        .get("effort")
        .and_then(Value::as_str)
        .filter(|effort| EFFORTS.contains(effort))
        .unwrap_or("low")
        .to_string();
    let max_tokens = settings
        .get("max_tokens")
        .and_then(Value::as_u64)
        .filter(|value| (1..=u64::from(api::MAX_OUTPUT_TOKENS)).contains(value))
        .unwrap_or(2048) as u32;
    let show_reasoning = settings
        .get("show_reasoning")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let theme_id = settings
        .get("theme")
        .and_then(Value::as_str)
        .and_then(ThemeId::parse)
        .unwrap_or(ThemeId::DEFAULT);
    let system_prompt = settings
        .get("system_prompt")
        .and_then(Value::as_str)
        .filter(|prompt| !prompt.trim().is_empty())
        .unwrap_or(SYSTEM)
        .to_string();
    Prefs {
        effort,
        max_tokens,
        show_reasoning,
        theme_id,
        system_prompt,
    }
}

fn preferred_model(models: &[String]) -> String {
    let settings = history::load_settings();
    match settings.get("model").and_then(Value::as_str) {
        Some(model) if models.iter().any(|available| available == model) => model.to_string(),
        _ => pick_model(models),
    }
}

fn pick_model(models: &[String]) -> String {
    if models.iter().any(|model| model == DEFAULT_MODEL) {
        DEFAULT_MODEL.to_string()
    } else {
        models
            .first()
            .cloned()
            .unwrap_or_else(|| DEFAULT_MODEL.to_string())
    }
}

struct Repl {
    rt: Runtime,
    client: reqwest::Client,
    key: String,
    model: String,
    effort: String,
    max_tokens: u32,
    show_reasoning: bool,
    theme_id: ThemeId,
    default_system_prompt: String,
    session_in: u32,
    session_out: u32,
    session_cached: u32,
    conv: Conversation,
    saved_note: bool,
}

impl Repl {
    fn new() -> Result<Repl, String> {
        let Connection {
            rt,
            client,
            key,
            models,
        } = connect()?;
        let prefs = load_prefs();
        let model = preferred_model(&models);
        let default_system_prompt = prefs.system_prompt.clone();

        Ok(Repl {
            rt,
            client,
            key,
            conv: {
                let mut conv =
                    Conversation::new_with_system_prompt(&model, &default_system_prompt);
                conv.effort = prefs.effort.clone();
                conv
            },
            model,
            effort: prefs.effort,
            max_tokens: prefs.max_tokens,
            show_reasoning: prefs.show_reasoning,
            theme_id: prefs.theme_id,
            default_system_prompt,
            session_in: 0,
            session_out: 0,
            session_cached: 0,
            saved_note: false,
        })
    }

    fn run(mut self) -> i32 {
        set_title(crate::APP_NAME);
        println!(
            "{CYAN}{}{RESET}  {DIM}{}{RESET}",
            crate::APP_NAME,
            self.model
        );
        println!("Type a message and press Enter. Use /help for commands or /quit to exit.");
        println!(
            "{DIM}Auto-saved history: {}{RESET}\n",
            history::dir().display()
        );

        loop {
            print!("{GREEN}you >{RESET} ");
            let _ = io::stdout().flush();
            let line = match read_prompt(&self.rt) {
                Ok(Some(line)) => line,
                Ok(None) => {
                    println!("\nSee you soon.");
                    return 0;
                }
                Err(err) => {
                    eprintln!("{RED}{err}{RESET}");
                    return 1;
                }
            };
            let text = line.trim();
            if text.is_empty() {
                continue;
            }
            if text.starts_with('/') {
                if !self.command(text) {
                    println!("See you soon.");
                    return 0;
                }
                continue;
            }
            self.send(text.to_string());
        }
    }

    fn save_settings(&self) {
        if let Err(error) = history::save_settings(&json!({
            "model": self.model,
            "effort": self.effort,
            "max_tokens": self.max_tokens,
            "show_reasoning": self.show_reasoning,
            "theme": self.theme_id.as_str(),
            "system_prompt": self.default_system_prompt,
        })) {
            eprintln!("Could not save settings: {error}");
        }
    }

    pub(super) fn send(&mut self, text: String) {
        let root = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
        let mut messages: Vec<Value> = self
            .conv
            .messages
            .iter()
            .map(|entry| {
                let content = if entry.role == history::Role::User {
                    crate::files::user_content(&entry.content, &root)
                } else {
                    json!(entry.content)
                };
                json!({"role": entry.role.as_str(), "content": content})
            })
            .collect();
        let already_has_user = self
            .conv
            .messages
            .last()
            .is_some_and(|entry| entry.role == history::Role::User && entry.content == text);
        if !already_has_user {
            messages.push(json!({
                "role": "user",
                "content": crate::files::user_content(&text, &root)
            }));
        }
        let removed = api::trim_chat_messages(&mut messages, api::prompt_budget(self.max_tokens));
        if removed > 0 {
            println!("{DIM}{removed} older message(s) omitted to fit the context window.{RESET}");
        }

        match ask(
            &self.rt,
            &self.client,
            &self.key,
            &self.model,
            &self.effort,
            self.max_tokens,
            self.show_reasoning,
            messages,
        ) {
            Ok(turn) if turn.interrupted => {
                if !turn.answer.is_empty() {
                    self.note_usage(turn.usage);
                    self.record(text, turn.answer, turn.reasoning, true);
                    println!("{DIM}The partial response was saved. You can continue the conversation at any time.{RESET}\n");
                } else {
                    println!("{DIM}No response received; nothing to save.{RESET}\n");
                }
            }
            Ok(turn) if turn.answer.is_empty() => {
                println!("{YELLOW}The model returned no response.{RESET}\n");
            }
            Ok(turn) => {
                self.note_usage(turn.usage);
                self.record(text, turn.answer, turn.reasoning, false);
            }
            Err(err) => println!("{RED}{err}{RESET}\n"),
        }
    }

    fn note_usage(&mut self, usage: Option<api::UsageStats>) {
        let Some(stats) = usage else {
            return;
        };
        self.session_in = self.session_in.saturating_add(stats.prompt);
        self.session_out = self.session_out.saturating_add(stats.completion);
        if let Some(cached) = stats.cached {
            self.session_cached = self.session_cached.saturating_add(cached);
        }
    }

    fn record(&mut self, user: String, answer: String, reasoning: String, partial: bool) {
        self.conv.model = self.model.clone();
        let same_user = self
            .conv
            .messages
            .last()
            .is_some_and(|entry| entry.role == history::Role::User && entry.content == user);
        if !same_user {
            self.conv.messages.push(Entry::user(user));
        }
        let mut assistant = Entry::assistant(answer, partial);
        assistant.reasoning = reasoning;
        self.conv.messages.push(assistant);
        if let Err(error) = history::save(&mut self.conv) {
            println!("{RED}{error}{RESET}");
            return;
        }
        if !self.saved_note {
            self.saved_note = true;
            println!(
                "{DIM}Auto-save: {}  (/sessions to list conversations){RESET}",
                history::dir().display()
            );
        }
    }
}

fn read_prompt(rt: &Runtime) -> Result<Option<String>, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let result = io::stdin().read_line(&mut line).map(|count| (count, line));
        let _ = tx.send(result);
    });
    rt.block_on(async move {
        let interrupt = tokio::signal::ctrl_c();
        tokio::pin!(interrupt);
        tokio::select! {
            result = rx => match result {
                Ok(Ok((0, _))) => Ok(None),
                Ok(Ok((_, line))) => Ok(Some(line)),
                Ok(Err(err)) if err.kind() == io::ErrorKind::Interrupted => Ok(None),
                Ok(Err(err)) => Err(format!("Input error: {err}")),
                Err(_) => Err("Input reading was interrupted.".to_string()),
            },
            signal = &mut interrupt => match signal {
                Ok(()) => Ok(None),
                Err(err) => Err(format!("Could not capture Ctrl+C: {err}")),
            }
        }
    })
}

fn repl() -> i32 {
    match Repl::new() {
        Ok(repl) => repl.run(),
        Err(err) => {
            eprintln!("{RED}{err}{RESET}");
            1
        }
    }
}

fn print_help() {
    let max_out = api::MAX_OUTPUT_TOKENS;
    println!(
        "{YELLOW}Commands{RESET}
  /help                 show this help
  /quit                 quit
  /new                  start a new conversation (the current one remains saved)
  /sessions             list saved conversations
  /open <n>             resume conversation n from history
  /delete <n>           delete a saved conversation
  /export [n]           export a conversation as Markdown (.md)
  /system [prompt]      view or edit the system prompt (/system reset restores it)
  /reasoning            show or hide reasoning
  /effort <level>       none, minimal, low, medium, high, xhigh, max
  /max-tokens <number>  set the output limit from 1 to {max_out}
  /model [id]           switch models (omit the id to list them)
  /theme <name>         engine, monad, tokyo, catppuccin, nord, gruvbox
  /undo                 undo the last turn
  /regen                regenerate the last response
  /copy [code]          copy the last response (or its last code block)
  /fork                 create a branch from this conversation
  /title <text>         rename the conversation
  /cost                 show this session's token usage and estimated cost
  /search <text>        search the conversation
  /workspace [path]     show or set the folder used by @file mentions
  /setup                the API key and endpoint are set in the full-screen interface

Conversations are automatically saved in {}.
Model, effort, response size, theme, system prompt, API key, and endpoint are stored in config.json.
FORTYTWO_API_KEY and FORTYTWO_BASE_URL override the saved values.
",
        history::dir().display()
    );
}

fn set_title(title: &str) {
    let _ = execute!(io::stdout(), SetTitle(title));
}
