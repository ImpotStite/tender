use std::collections::HashMap;
use std::io::{self, Write};

use tokio::sync::mpsc::unbounded_channel;

use crate::api::{self, DEFAULT_MODEL};
use crate::harness::config::{
    generate_local_token, parse_mcp_servers, parse_opencode_path, write_isolated_config,
    OpenCodeConfigInput,
};
use crate::harness::opencode::OpenCodeClient;
use crate::harness::process::{HarnessProcess, SpawnOptions};
use crate::harness::types::{
    AgentEvent, HarnessClient, PermissionDecision, PermissionPolicy, PromptRequest, ProxyConfig,
    ToolCallStatus,
};
use crate::history::{self, Prefs};
use crate::{proxy, runtime};

use super::{DIM, RED, RESET};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AgentOnceArgs {
    pub allow_edits: bool,
    pub yolo: bool,
    pub prompt: Option<String>,
}

pub(crate) fn parse_agent_once_args(args: &[String]) -> Result<AgentOnceArgs, String> {
    if args.first().map(String::as_str) != Some("--agent") {
        return Err("Expected --agent flag.".to_string());
    }
    let mut saw_once = false;
    let mut allow_edits = false;
    let mut yolo = false;
    let mut words = Vec::new();
    let mut after_sep = false;

    for raw in &args[1..] {
        if !after_sep {
            match raw.as_str() {
                "--" => {
                    after_sep = true;
                    continue;
                }
                "--once" => {
                    saw_once = true;
                    continue;
                }
                "--allow-edits" => {
                    allow_edits = true;
                    continue;
                }
                "--yolo" => {
                    yolo = true;
                    continue;
                }
                _ if raw.starts_with('-') => {
                    return Err(format!("Unknown option for --agent: {raw}"));
                }
                _ => {}
            }
        }
        words.push(raw.as_str());
    }

    if !saw_once {
        return Err(format!(
            "Usage: {} --agent --once [--allow-edits | --yolo] <message>",
            crate::APP_BIN
        ));
    }
    if allow_edits && yolo {
        return Err("Cannot combine --allow-edits and --yolo.".to_string());
    }
    let joined = words.join(" ");
    let prompt = if joined.trim().is_empty() {
        None
    } else {
        Some(joined.trim().to_string())
    };
    Ok(AgentOnceArgs {
        allow_edits,
        yolo,
        prompt,
    })
}

fn cli_permission_decision(
    permission: &str,
    allow_edits: bool,
    yolo: bool,
) -> (PermissionDecision, Option<&'static str>) {
    if yolo {
        return (PermissionDecision::Always, None);
    }
    if allow_edits && matches!(permission, "edit" | "write" | "patch" | "multiedit") {
        return (PermissionDecision::Once, None);
    }
    (
        PermissionDecision::Reject,
        Some("Denied by CLI permission policy"),
    )
}

pub(crate) fn run(args: &AgentOnceArgs, prompt: &str) -> i32 {
    let rt = match runtime::build() {
        Ok(rt) => rt,
        Err(err) => {
            eprintln!("{RED}{err}{RESET}");
            return 1;
        }
    };
    let http = match api::client() {
        Ok(c) => c,
        Err(err) => {
            eprintln!("{RED}{err}{RESET}");
            return 1;
        }
    };
    let key = match api::require_api_key() {
        Ok(k) => k,
        Err(err) => {
            eprintln!("{RED}{err}{RESET}");
            return 1;
        }
    };
    let settings = history::load_settings();
    let prefs = Prefs::from_settings(&settings);
    let model = prefs.model.unwrap_or_else(|| DEFAULT_MODEL.to_string());
    let model_overrides = api::parse_model_overrides(&settings);
    let mcp = parse_mcp_servers(&settings);
    let binary_override = parse_opencode_path(&settings);
    let workspace = crate::files::workspace_root();
    let policy = if args.yolo {
        PermissionPolicy::Auto
    } else if args.allow_edits {
        PermissionPolicy::Ask
    } else {
        PermissionPolicy::Strict
    };
    let local_token = generate_local_token();
    let (usage_tx, _usage_rx) = unbounded_channel();

    let mut proxy_handle = match rt.block_on(proxy::spawn(
        ProxyConfig {
            upstream_endpoint: api::endpoint(),
            upstream_api_key: key,
            local_token: local_token.clone(),
            mirror_reasoning_content: true,
        },
        usage_tx,
    )) {
        Ok(handle) => handle,
        Err(err) => {
            eprintln!("{RED}{err}{RESET}");
            return 1;
        }
    };

    let config_root = match write_isolated_config(
        &history::base_dir(),
        &OpenCodeConfigInput {
            proxy_base_url: proxy_handle.base_url(),
            local_token,
            policy,
            default_model: model.clone(),
            model_overrides,
            mcp,
        },
    ) {
        Ok(root) => root,
        Err(err) => {
            proxy_handle.stop();
            eprintln!("{RED}{err}{RESET}");
            return 1;
        }
    };

    let mut process = match rt.block_on(HarnessProcess::spawn(SpawnOptions {
        binary_override,
        workspace,
        config_root,
    })) {
        Ok(proc) => proc,
        Err(err) => {
            proxy_handle.stop();
            eprintln!("{RED}{err}{RESET}");
            return 1;
        }
    };

    let client = OpenCodeClient::new(process.base_url(), http);
    let (event_tx, mut event_rx) = unbounded_channel();
    let sse_client = client.clone();
    let sse_job = rt.spawn(async move {
        let _ = sse_client.subscribe_events(event_tx).await;
    });

    let code = rt.block_on(async {
        let session = match client.create_session(None).await {
            Ok(s) => s,
            Err(err) => {
                eprintln!("{RED}{err}{RESET}");
                return 1;
            }
        };
        let sid = session.id;
        let req = PromptRequest {
            text: prompt.to_string(),
            provider_id: "fortytwo".to_string(),
            model_id: model,
            agent: Some("build".to_string()),
            variant: Some(prefs.effort),
            system: None,
        };
        if let Err(err) = client.send_prompt(&sid, req).await {
            eprintln!("{RED}{err}{RESET}");
            return 1;
        }

        let ctrl_c = tokio::signal::ctrl_c();
        tokio::pin!(ctrl_c);

        let mut saw_text = false;
        let mut ends_nl = true;
        let mut tool_states: HashMap<String, ToolCallStatus> = HashMap::new();

        loop {
            tokio::select! {
                _ = &mut ctrl_c => {
                    let _ = client.abort(&sid).await;
                    if saw_text && !ends_nl {
                        println!();
                    }
                    return 130;
                }
                maybe_ev = event_rx.recv() => {
                    let Some(ev) = maybe_ev else {
                        eprintln!("{RED}Agent event stream closed unexpectedly.{RESET}");
                        return 1;
                    };
                    match ev {
                        AgentEvent::TextDelta { session_id, delta, .. } if session_id == sid => {
                            saw_text = true;
                            ends_nl = delta.ends_with('\n');
                            print!("{delta}");
                            let _ = io::stdout().flush();
                        }
                        AgentEvent::ToolUpdated { session_id, tool } if session_id == sid => {
                            let changed = tool_states.get(&tool.id) != Some(&tool.status);
                            if changed {
                                tool_states.insert(tool.id.clone(), tool.status);
                                eprintln!("{DIM}[tool] {} ({:?}){RESET}", tool.tool, tool.status);
                            }
                        }
                        AgentEvent::PermissionAsked(req) if req.session_id == sid => {
                            let (decision, msg) = cli_permission_decision(
                                &req.permission,
                                args.allow_edits,
                                args.yolo,
                            );
                            let _ = client.reply_permission(&req.id, decision, msg).await;
                        }
                        AgentEvent::QuestionAsked(req) if req.session_id == sid => {
                            let _ = client.reject_question(&req.id).await;
                        }
                        AgentEvent::SessionIdle { session_id } if session_id == sid => {
                            if saw_text && !ends_nl {
                                println!();
                            }
                            return 0;
                        }
                        AgentEvent::Error { session_id: None, message } => {
                            eprintln!("{RED}{message}{RESET}");
                            return 1;
                        }
                        AgentEvent::Error { session_id: Some(ref s), message } if s == &sid => {
                            eprintln!("{RED}{message}{RESET}");
                            return 1;
                        }
                        AgentEvent::Disconnected { reason } => {
                            eprintln!("{RED}Disconnected: {reason}{RESET}");
                            return 1;
                        }
                        _ => {}
                    }
                }
            }
        }
    });

    sse_job.abort();
    process.stop();
    proxy_handle.stop();
    code
}
