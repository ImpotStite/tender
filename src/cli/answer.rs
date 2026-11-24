use std::io::{self, Write};
use tokio::runtime::Runtime;
use tokio::sync::mpsc::unbounded_channel;

use crate::api::{self, Delta};
use crate::text::ThinkFilter;

use super::{CYAN, DIM, RESET, YELLOW};

struct AnswerDisplay {
    status: bool,
    started: bool,
    reasoning_open: bool,
    visible: String,
    pub(super) reasoning: String,
    hidden: String,
    pub(super) truncated: bool,
    pub(super) usage: Option<api::UsageStats>,
    think: ThinkFilter,
}

impl AnswerDisplay {
    fn new() -> AnswerDisplay {
        print!("{DIM}{} is thinking...{RESET}", crate::APP_NAME);
        let _ = io::stdout().flush();
        AnswerDisplay {
            status: true,
            started: false,
            reasoning_open: false,
            visible: String::new(),
            reasoning: String::new(),
            hidden: String::new(),
            truncated: false,
            usage: None,
            think: ThinkFilter::new(),
        }
    }

    fn clear_status(&mut self) {
        if self.status {
            print!("\r\x1b[K");
            let _ = io::stdout().flush();
            self.status = false;
        }
    }

    fn begin(&mut self) {
        if !self.started {
            self.clear_status();
            println!("{CYAN}{} >{RESET}", crate::APP_NAME);
            self.started = true;
        }
    }

    fn push_visible(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if self.reasoning_open {
            println!("{RESET}");
            self.reasoning_open = false;
        }
        self.begin();
        self.visible.push_str(text);
        print!("{text}");
        let _ = io::stdout().flush();
    }

    fn push_content(&mut self, text: &str) {
        let (visible, hidden) = self.think.feed(text);
        self.hidden.push_str(&hidden);
        self.push_visible(&visible);
    }

    fn push_reasoning(&mut self, text: &str, show_reasoning: bool) {
        if text.is_empty() {
            return;
        }
        self.reasoning.push_str(text);
        if show_reasoning {
            self.begin();
            if !self.reasoning_open {
                print!("{DIM}");
                self.reasoning_open = true;
            }
            print!("{text}");
            let _ = io::stdout().flush();
        }
    }

    fn finish(&mut self, show_reasoning: bool) -> String {
        let (tail, hidden) = self.think.finish();
        self.hidden.push_str(&hidden);
        self.push_visible(&tail);
        if self.reasoning_open {
            print!("{RESET}");
            self.reasoning_open = false;
        }
        if show_reasoning && !self.hidden.trim().is_empty() && self.reasoning.is_empty() {
            self.begin();
            println!("{DIM}{}{RESET}", self.hidden.trim());
        }
        self.clear_status();
        if self.started {
            println!();
        }
        let answer = self.visible.trim().to_string();
        let has_reasoning = !self.reasoning.trim().is_empty() || !self.hidden.trim().is_empty();
        if self.truncated {
            if answer.is_empty() && has_reasoning {
                println!(
                    "{YELLOW}Response hit max_tokens during reasoning before producing a final answer. Use /max-tokens to raise the limit (or /reasoning to view it).{RESET}"
                );
            } else {
                println!(
                    "{YELLOW}Response reached max_tokens and may be truncated. Use /max-tokens to raise the limit.{RESET}"
                );
            }
        } else if answer.is_empty() && has_reasoning {
            println!(
                "{YELLOW}The model returned reasoning without a final answer. Use /reasoning to view it.{RESET}"
            );
        }
        if let Some(stats) = self.usage {
            let prompt = stats.prompt;
            let completion = stats.completion;
            if let Some(cached) = stats.cached {
                if cached > 0 {
                    println!("{DIM}{prompt} tokens sent ({cached} cached ⚡), {completion} received{RESET}");
                } else {
                    println!("{DIM}{prompt} tokens sent, {completion} received{RESET}");
                }
            } else {
                println!("{DIM}{prompt} tokens sent, {completion} received{RESET}");
            }
        }
        println!();
        answer
    }

    fn interrupt(&mut self) -> String {
        let (tail, hidden) = self.think.finish();
        self.hidden.push_str(&hidden);
        self.push_visible(&tail);
        self.clear_status();
        if self.reasoning_open {
            println!("{RESET}");
            self.reasoning_open = false;
        }
        if self.started {
            println!();
        }
        self.visible.trim().to_string()
    }

    fn reset_after_error(&mut self) {
        self.clear_status();
        if self.reasoning_open {
            println!("{RESET}");
            self.reasoning_open = false;
        }
        if self.started {
            println!();
        }
        let _ = io::stdout().flush();
    }
}

pub(super) struct Turn {
    pub(super) answer: String,
    pub(super) reasoning: String,
    pub(super) interrupted: bool,
    pub(super) truncated: bool,
    pub(super) usage: Option<api::UsageStats>,
}

fn stored_reasoning(output: &AnswerDisplay, answer: &str) -> String {
    let answer = answer.trim();
    let mut parts = Vec::new();
    for part in [output.reasoning.trim(), output.hidden.trim()] {
        if part.is_empty() || part == answer || parts.iter().any(|seen: &String| seen == part) {
            continue;
        }
        parts.push(part.to_string());
    }
    parts.join("\n\n")
}

pub(super) fn ask(
    rt: &Runtime,
    client: &reqwest::Client,
    request: api::ChatRequest,
    show_reasoning: bool,
) -> Result<Turn, String> {
    let mut output = AnswerDisplay::new();
    let result = rt.block_on(async {
        let (tx, mut rx) = unbounded_channel();
        let task = tokio::spawn(api::stream_chat(client.clone(), request, tx));
        let interrupt = tokio::signal::ctrl_c();
        tokio::pin!(interrupt);
        loop {
            tokio::select! {
                delta = rx.recv() => {
                    match delta {
                        Some(Delta::Content(text)) => output.push_content(&text),
                        Some(Delta::Reasoning(text)) => output.push_reasoning(&text, show_reasoning),
                        Some(Delta::Usage(stats)) => output.usage = Some(stats),
                        Some(Delta::Truncated) => output.truncated = true,
                        Some(Delta::Done) => {
                            let answer = output.finish(show_reasoning);
                            let reasoning = stored_reasoning(&output, &answer);
                            return Ok(Turn {
                                answer,
                                reasoning,
                                interrupted: false,
                                truncated: output.truncated,
                                usage: output.usage,
                            });
                        }
                        Some(Delta::Failed(message)) => return Err(message),
                        Some(Delta::Models(_)) | Some(Delta::ModelsFailed(_)) => {},
                        None => return Err("The stream was interrupted.".to_string()),
                    }
                }
                signal = &mut interrupt => {
                    match signal {
                        Ok(()) => {
                            task.abort();
                            let answer = output.interrupt();
                            let reasoning = stored_reasoning(&output, &answer);
                            return Ok(Turn {
                                answer,
                                reasoning,
                                interrupted: true,
                                truncated: output.truncated,
                                usage: output.usage,
                            });
                        }
                        Err(err) => return Err(format!("Could not capture Ctrl+C: {err}")),
                    }
                }
            }
        }
    });
    if result.is_err() {
        output.reset_after_error();
    }
    result
}
