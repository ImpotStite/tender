use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};

use crossterm::{execute, terminal::SetTitle};
use serde_json::{json, Value};
use tokio::runtime::Runtime;

use crate::api::{self, DEFAULT_MODEL, EFFORTS, SYSTEM};
use crate::history::{self, Conversation, Entry, Prefs};
use crate::runtime;
use crate::theme::ThemeId;

mod agent;
mod answer;
mod commands;

use answer::ask;
const DIM: &str = "\x1b[2m";
const RESET: &str = "\x1b[0m";
const CYAN: &str = "\x1b[36m";
const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";
const RED: &str = "\x1b[31m";

/// Handles command-line flags. Returns `None` when there are no arguments and the TUI should start.
pub fn dispatch(args: &[String]) -> Option<i32> {
    let command = args.first()?.as_str();
    #[cfg(windows)]
    let _ = crossterm::ansi_support::supports_ansi();
    let code = match command {
        "--cli" => {
            if args.len() > 1 {
                eprintln!("Unknown option: {}\n", args[1]);
                print_usage();
                2
            } else {
                repl()
            }
        }
        "--check" => {
            if args.len() > 1 {
                eprintln!("Unknown option: {}\n", args[1]);
                print_usage();
                2
            } else {
                check()
            }
        }
        "--agent" => match agent::parse_agent_once_args(args) {
            Ok(parsed) => {
                let piped = piped_stdin_for(parsed.prompt.as_deref());
                match compose_once_prompt(parsed.prompt.as_deref(), piped.as_deref()) {
                    Some(prompt) => agent::run(&parsed, &prompt),
                    None => {
                        let bin = crate::APP_BIN;
                        eprintln!("Usage: {bin} --agent --once [--allow-edits | --yolo] <message>");
                        2
                    }
                }
            }
            Err(err) => {
                eprintln!("{err}");
                2
            }
        },
        "--once" => {
            let user_arg = once_user_text(args);
            let piped = piped_stdin_for(user_arg.as_deref());
            match compose_once_prompt(user_arg.as_deref(), piped.as_deref()) {
                Some(prompt) => once(&prompt),
                None => {
                    let bin = crate::APP_BIN;
                    eprintln!("Usage: {bin} --once <message> (or pipe text into {bin} --once)");
                    2
                }
            }
        }
        "--help" | "-h" => {
            print_usage();
            0
        }
        "--version" | "-V" => {
            println!("{} {}", crate::APP_NAME, env!("CARGO_PKG_VERSION"));
            0
        }
        "--snapshot" => crate::snapshot::export(),
        "--preview" => crate::snapshot::preview(args.get(1).map_or("welcome", String::as_str)),
        _ => {
            eprintln!("Unknown option: {command}\n");
            print_usage();
            2
        }
    };
    Some(code)
}

fn once_user_text(args: &[String]) -> Option<String> {
    if args.len() < 2 {
        return None;
    }
    let joined = args[1..].join(" ");
    let trimmed = joined.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn compose_once_prompt(user: Option<&str>, piped: Option<&str>) -> Option<String> {
    match (
        user.filter(|text| !text.is_empty()),
        piped.filter(|text| !text.trim().is_empty()),
    ) {
        (Some(prompt), Some(piped)) => {
            Some(format!("```\n{}\n```\n\n{}", piped.trim(), prompt.trim()))
        }
        (Some(prompt), None) => Some(prompt.to_string()),
        (None, Some(piped)) => Some(piped.trim().to_string()),
        (None, None) => None,
    }
}

fn apply_opened_conversation(
    model: &mut String,
    effort: &mut String,
    workspace: &mut PathBuf,
    workspace_launch: &Path,
    conv: &mut Conversation,
) {
    if !conv.model.is_empty() {
        *model = conv.model.clone();
    }
    if EFFORTS.contains(&conv.effort.as_str()) {
        *effort = conv.effort.clone();
    } else {
        conv.effort = effort.clone();
    }
    let saved_ws = PathBuf::from(&conv.workspace);
    *workspace = if !conv.workspace.is_empty() && saved_ws.is_dir() {
        saved_ws
    } else {
        workspace_launch.to_path_buf()
    };
    conv.workspace = workspace.to_string_lossy().into_owned();
}

fn needs_piped_stdin(message: Option<&str>) -> bool {
    !message.is_some_and(|text| !text.is_empty())
}

fn piped_stdin_for(message: Option<&str>) -> Option<String> {
    if needs_piped_stdin(message) {
        read_piped_stdin()
    } else {
        None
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
    println!(
        "  {bin} --agent --once [--allow-edits | --yolo] MSG\n                    run OpenCode agent one-shot in strict/ask/auto mode"
    );
    println!("  {bin} --version   show the version");
    println!("  {bin} --help      show this help");
    println!("  {bin} --snapshot  export TUI screenshots (docs)");
    println!("  {bin} --preview   render a snapshot screen in the terminal");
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
        return 1;
    }
    println!("{}", models.join("\n"));
    println!("selected: {}", preferred_model(&load_prefs(), models));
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
    if models.is_empty() {
        eprintln!("{RED}No models returned.{RESET}");
        return 1;
    }
    let model = preferred_model(&prefs, &models);
    let root = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let mut messages = vec![
        json!({"role": "system", "content": prefs.system_prompt}),
        json!({"role": "user", "content": crate::files::user_content(prompt, &root)}),
    ];
    let max_tokens = api::clamped_max_output(&model, prefs.max_tokens);
    let _ = api::trim_chat_messages(&mut messages, cli_prompt_budget(&model, max_tokens));
    let request = api::ChatRequest {
        key,
        endpoint: api::endpoint(),
        model,
        effort: prefs.effort,
        max_tokens,
        messages,
    };
    match ask(&rt, &client, request, prefs.show_reasoning) {
        Ok(turn) if turn.interrupted => 130,
        Ok(turn) if !turn.answer.is_empty() => 0,
        Ok(_) => 1,
        Err(err) => {
            eprintln!("{RED}{err}{RESET}");
            1
        }
    }
}

fn load_prefs() -> Prefs {
    Prefs::from_settings(&history::load_settings())
}

/// The saved model when the server still offers it, then the default model, then the first one listed.
fn preferred_model(prefs: &Prefs, models: &[String]) -> String {
    let offered = |id: &str| models.iter().any(|model| model == id);
    match prefs.model.as_deref() {
        Some(model) if offered(model) => model.to_string(),
        _ if offered(DEFAULT_MODEL) => DEFAULT_MODEL.to_string(),
        _ if !models.is_empty() => models[0].clone(),
        _ => DEFAULT_MODEL.to_string(),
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
    session_cost: f64,
    conv: Conversation,
    workspace: PathBuf,
    workspace_launch: PathBuf,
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
        let model = preferred_model(&prefs, &models);
        let default_system_prompt = prefs.system_prompt.clone();
        let workspace_launch = crate::files::workspace_root();
        let workspace = workspace_launch.clone();

        Ok(Repl {
            rt,
            client,
            key,
            conv: {
                let mut conv = Conversation::new_with_system_prompt(&model, &default_system_prompt);
                conv.effort = prefs.effort.clone();
                conv.workspace = workspace.to_string_lossy().into_owned();
                conv
            },
            model,
            effort: prefs.effort,
            max_tokens: prefs.max_tokens,
            show_reasoning: prefs.show_reasoning,
            theme_id: prefs.theme,
            default_system_prompt,
            session_in: 0,
            session_out: 0,
            session_cached: 0,
            session_cost: 0.0,
            workspace,
            workspace_launch,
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
                Ok(PromptRead::Line(line)) => line,
                Ok(PromptRead::Eof) => {
                    println!("\nSee you soon.");
                    return 0;
                }
                Ok(PromptRead::Interrupted) => {
                    println!();
                    return 130;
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
        let root = self.workspace.clone();
        let mut messages: Vec<Value> = self
            .conv
            .messages
            .iter()
            .filter(|entry| {
                entry.role != history::Role::Assistant || !entry.content.trim().is_empty()
            })
            .map(|entry| {
                let content = if entry.role == history::Role::User {
                    crate::files::user_content(&entry.content, &root)
                } else {
                    json!(entry.content)
                };
                json!({"role": entry.role.as_str(), "content": content})
            })
            .collect();
        let missing = crate::files::unresolved_mentions(&text, &root);
        if !missing.is_empty() {
            println!("{YELLOW}Could not attach: {}.{RESET}\n", missing.join(", "));
        }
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
        let max_tokens = api::clamped_max_output(&self.model, self.max_tokens);
        let removed =
            api::trim_chat_messages(&mut messages, cli_prompt_budget(&self.model, max_tokens));
        if removed > 0 {
            println!("{DIM}{removed} older message(s) omitted to fit the context window.{RESET}");
        }

        let request = api::ChatRequest {
            key: self.key.clone(),
            endpoint: api::endpoint(),
            model: self.model.clone(),
            effort: self.effort.clone(),
            max_tokens,
            messages,
        };
        match ask(&self.rt, &self.client, request, self.show_reasoning) {
            Ok(turn) if turn.interrupted => {
                if !turn.answer.is_empty() || !turn.reasoning.is_empty() {
                    self.note_usage(turn.usage);
                    self.record(text, turn.answer, turn.reasoning, true);
                    println!("{DIM}The partial response was saved. You can continue the conversation at any time.{RESET}\n");
                } else {
                    println!("{DIM}No response received; nothing to save.{RESET}\n");
                }
            }
            Ok(turn) if turn.answer.is_empty() && turn.reasoning.is_empty() => {
                println!("{YELLOW}The model returned no response.{RESET}\n");
            }
            Ok(turn) => {
                self.note_usage(turn.usage);
                self.record(text, turn.answer, turn.reasoning, turn.truncated);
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
        let cached = stats.cached.unwrap_or(0);
        if cached > 0 {
            self.session_cached = self.session_cached.saturating_add(cached);
        }
        self.session_cost +=
            api::rates_for(&self.model).cost(stats.prompt, stats.completion, cached);
    }

    fn record(&mut self, user: String, answer: String, reasoning: String, partial: bool) {
        self.conv.model = self.model.clone();
        self.conv.workspace = self.workspace.to_string_lossy().into_owned();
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

enum PromptRead {
    Line(String),
    Eof,
    Interrupted,
}

fn cli_prompt_budget(model: &str, max_output: u32) -> u32 {
    let settings = history::load_settings();
    let overrides = api::parse_model_overrides(&settings);
    api::prompt_budget_with_overrides(model, max_output, &overrides)
}

fn read_prompt(rt: &Runtime) -> Result<PromptRead, String> {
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
                Ok(Ok((0, _))) => Ok(PromptRead::Eof),
                Ok(Ok((_, line))) => Ok(PromptRead::Line(line)),
                Ok(Err(err)) if err.kind() == io::ErrorKind::Interrupted => {
                    Ok(PromptRead::Interrupted)
                }
                Ok(Err(err)) => Err(format!("Input error: {err}")),
                Err(_) => Err("Input reading was interrupted.".to_string()),
            },
            signal = &mut interrupt => match signal {
                Ok(()) => Ok(PromptRead::Interrupted),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn once_joins_all_prompt_words() {
        let args = vec!["--once".into(), "hello".into(), "world".into()];
        assert_eq!(once_user_text(&args).as_deref(), Some("hello world"));
    }

    #[test]
    fn provided_message_skips_stdin_pipe() {
        assert!(!needs_piped_stdin(Some("hello")));
        assert!(needs_piped_stdin(None));
        assert!(needs_piped_stdin(Some("")));
    }

    #[test]
    fn once_without_prompt_is_none() {
        let args = vec!["--once".into()];
        assert!(once_user_text(&args).is_none());
    }

    #[test]
    fn compose_once_combines_stdin_and_prompt() {
        let out = compose_once_prompt(Some("summarize"), Some("diff here"));
        assert_eq!(out.as_deref(), Some("```\ndiff here\n```\n\nsummarize"));
    }

    #[test]
    fn apply_open_restores_model_effort_and_workspace() {
        let dir = std::env::temp_dir().join(format!("tender-cli-ws-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let mut conv =
            Conversation::new_with_system_prompt("deepseek/deepseek-v4.1-flash-1017", "sys");
        conv.effort = "high".into();
        conv.workspace = dir.to_string_lossy().into_owned();
        let mut model = "qwen/qwen3.8-27b".into();
        let mut effort = "low".into();
        let launch = PathBuf::from(".");
        let mut workspace = launch.clone();
        apply_opened_conversation(&mut model, &mut effort, &mut workspace, &launch, &mut conv);
        assert_eq!(model, "deepseek/deepseek-v4.1-flash-1017");
        assert_eq!(effort, "high");
        assert_eq!(workspace, dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_agent_once_args_across_policies_and_errors() {
        let s = |v: &[&str]| v.iter().map(|item| (*item).to_string()).collect::<Vec<_>>();

        let strict = agent::parse_agent_once_args(&s(&["--agent", "--once", "check", "tests"]))
            .expect("strict parse");
        assert!(!strict.allow_edits);
        assert!(!strict.yolo);
        assert_eq!(strict.prompt.as_deref(), Some("check tests"));

        let edits =
            agent::parse_agent_once_args(&s(&["--agent", "--once", "--allow-edits", "fix lint"]))
                .expect("allow-edits parse");
        assert!(edits.allow_edits);
        assert!(!edits.yolo);
        assert_eq!(edits.prompt.as_deref(), Some("fix lint"));

        let yolo = agent::parse_agent_once_args(&s(&["--agent", "--once", "--yolo"]))
            .expect("yolo with stdin");
        assert!(!yolo.allow_edits);
        assert!(yolo.yolo);
        assert!(yolo.prompt.is_none());
        assert_eq!(
            compose_once_prompt(yolo.prompt.as_deref(), Some("diff patch")).as_deref(),
            Some("diff patch")
        );

        assert!(agent::parse_agent_once_args(&s(&["--agent", "fix"])).is_err());
        assert!(agent::parse_agent_once_args(&s(&[
            "--agent",
            "--once",
            "--allow-edits",
            "--yolo",
            "fix"
        ]))
        .is_err());
        assert!(
            agent::parse_agent_once_args(&s(&["--agent", "--once", "--bogus", "fix"])).is_err()
        );
    }
}
