use std::collections::HashMap;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use tokio::sync::mpsc::unbounded_channel;

use crate::api::{self, DEFAULT_MODEL};
use crate::harness::config::{
    generate_local_token, parse_mcp_servers, parse_opencode_path, write_process_config,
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
    paths: &[String],
    workspace: &Path,
    allow_edits: bool,
    yolo: bool,
) -> (PermissionDecision, Option<&'static str>) {
    if yolo {
        return (PermissionDecision::Always, None);
    }
    if allow_edits
        && matches!(permission, "edit" | "write" | "patch" | "multiedit")
        && edit_paths_confined(paths, workspace)
    {
        return (PermissionDecision::Once, None);
    }
    (
        PermissionDecision::Reject,
        Some("Denied by CLI permission policy"),
    )
}

fn edit_paths_confined(paths: &[String], workspace: &Path) -> bool {
    let root = resolve_for_confinement(workspace);
    let mut saw_path = false;
    for raw in paths {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        saw_path = true;
        let resolved = resolve_for_confinement(&workspace.join(trimmed));
        if !resolved.starts_with(&root) {
            return false;
        }
    }
    saw_path
}

fn resolve_for_confinement(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                }
            }
            Component::Normal(part) => {
                out.push(part);
                if let Ok(canon) = out.canonicalize() {
                    out = canon;
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

pub(crate) fn run(args: &AgentOnceArgs, prompt: &str) -> i32 {
    let rt = match runtime::build() {
        Ok(rt) => rt,
        Err(err) => {
            eprintln!("{RED}{err}{RESET}");
            return 1;
        }
    };
    let http = match api::loopback_client() {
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

    let (config_root, run_dir) = match write_process_config(
        &history::base_dir(),
        &OpenCodeConfigInput {
            proxy_base_url: proxy_handle.base_url(),
            local_token,
            policy,
            default_model: model.clone(),
            extra_models: Vec::new(),
            model_overrides,
            mcp,
        },
    ) {
        Ok(paths) => paths,
        Err(err) => {
            proxy_handle.stop();
            eprintln!("{RED}{err}{RESET}");
            return 1;
        }
    };

    let xdg_config_override = Some(run_dir.join("xdg_config"));
    let spawn_opts = SpawnOptions {
        binary_override,
        workspace: workspace.clone(),
        config_root,
        xdg_config_override,
        ephemeral_run_dir: Some(run_dir),
    };

    let code = rt.block_on(async {
        let ctrl_c = tokio::signal::ctrl_c();
        tokio::pin!(ctrl_c);

        let mut process = tokio::select! {
            _ = &mut ctrl_c => return 130,
            res = HarnessProcess::spawn(spawn_opts) => match res {
                Ok(proc) => proc,
                Err(err) => {
                    eprintln!("{RED}{err}{RESET}");
                    return 1;
                }
            }
        };

        let client = OpenCodeClient::with_server_auth(
            process.base_url(),
            http,
            "opencode",
            &process.server_password,
        );
        let (event_tx, mut event_rx) = unbounded_channel();
        let sse_client = client.clone();
        let sse_job = tokio::spawn(async move {
            let _ = sse_client.subscribe_events(event_tx).await;
        });

        let connect_deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < connect_deadline {
            let rem = connect_deadline.saturating_duration_since(Instant::now());
            tokio::select! {
                _ = &mut ctrl_c => {
                    sse_job.abort();
                    process.stop();
                    return 130;
                }
                recv = tokio::time::timeout(rem, event_rx.recv()) => match recv {
                    Ok(Some(AgentEvent::Connected)) => break,
                    Ok(Some(_)) => {}
                    Ok(None) | Err(_) => break,
                }
            }
        }

        let session = tokio::select! {
            _ = &mut ctrl_c => {
                sse_job.abort();
                process.stop();
                return 130;
            }
            res = client.create_session(None) => match res {
                Ok(s) => s,
                Err(err) => {
                    sse_job.abort();
                    process.stop();
                    eprintln!("{RED}{err}{RESET}");
                    return 1;
                }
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
        if let Err(err) = tokio::select! {
            _ = &mut ctrl_c => {
                sse_job.abort();
                process.stop();
                return 130;
            }
            res = client.send_prompt(&sid, req) => res,
        } {
            sse_job.abort();
            process.stop();
            eprintln!("{RED}{err}{RESET}");
            return 1;
        }

        let mut saw_text = false;
        let mut ends_nl = true;
        let mut last_part_id: Option<String> = None;
        let mut tool_states: HashMap<String, ToolCallStatus> = HashMap::new();
        let mut disconnect_count = 0u32;

        let exit_code = loop {
            tokio::select! {
                _ = &mut ctrl_c => {
                    let _ = tokio::time::timeout(Duration::from_secs(2), client.abort(&sid)).await;
                    if saw_text && !ends_nl {
                        println!();
                    }
                    break 130;
                }
                maybe_ev = event_rx.recv() => {
                    let Some(ev) = maybe_ev else {
                        eprintln!("{RED}Agent event stream closed unexpectedly.{RESET}");
                        break 1;
                    };
                    match ev {
                        AgentEvent::Connected => {
                            disconnect_count = 0;
                        }
                        AgentEvent::TextDelta { session_id, part_id, delta, .. } if session_id == sid => {
                            if saw_text && !ends_nl && last_part_id.as_deref() != Some(&part_id) {
                                println!();
                            }
                            last_part_id = Some(part_id);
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
                            let mut paths = req.patterns.clone();
                            if let Some(path) = req.filepath.clone() {
                                paths.push(path);
                            }
                            let (decision, msg) = cli_permission_decision(
                                &req.permission,
                                &paths,
                                &workspace,
                                args.allow_edits,
                                args.yolo,
                            );
                            let replied = tokio::select! {
                                _ = &mut ctrl_c => {
                                    if saw_text && !ends_nl {
                                        println!();
                                    }
                                    break 130;
                                }
                                res = client.reply_permission(&req.session_id, &req.id, decision, msg) => res,
                            };
                            if let Err(err) = replied {
                                eprintln!("{RED}Permission reply failed: {err}{RESET}");
                                break 1;
                            }
                        }
                        AgentEvent::QuestionAsked(req) if req.session_id == sid => {
                            let rejected = tokio::select! {
                                _ = &mut ctrl_c => {
                                    if saw_text && !ends_nl {
                                        println!();
                                    }
                                    break 130;
                                }
                                res = client.reject_question(&req.session_id, &req.id) => res,
                            };
                            if let Err(err) = rejected {
                                eprintln!("{RED}Question reject failed: {err}{RESET}");
                                break 1;
                            }
                        }
                        AgentEvent::SessionIdle { session_id } if session_id == sid => {
                            if saw_text && !ends_nl {
                                println!();
                            }
                            if tool_states.values().any(|status| *status == ToolCallStatus::Error)
                            {
                                break 1;
                            }
                            if !saw_text && tool_states.is_empty() {
                                eprintln!("{RED}Agent finished without output.{RESET}");
                                break 1;
                            }
                            break 0;
                        }
                        AgentEvent::Error { session_id: None, message } => {
                            if message.starts_with("Retrying (attempt ") {
                                eprintln!("{DIM}{message}{RESET}");
                                continue;
                            }
                            eprintln!("{RED}{message}{RESET}");
                            break 1;
                        }
                        AgentEvent::Error { session_id: Some(ref s), message } if s == &sid => {
                            if message.starts_with("Retrying (attempt ") {
                                eprintln!("{DIM}{message}{RESET}");
                                continue;
                            }
                            eprintln!("{RED}{message}{RESET}");
                            break 1;
                        }
                        AgentEvent::Disconnected { reason } => {
                            disconnect_count += 1;
                            if disconnect_count <= 2 {
                                eprintln!("{DIM}Agent SSE reconnecting ({disconnect_count}/2): {reason}{RESET}");
                                continue;
                            }
                            eprintln!("{RED}Disconnected: {reason}{RESET}");
                            break 1;
                        }
                        _ => {}
                    }
                }
            }
        };

        sse_job.abort();
        process.stop();
        exit_code
    });

    proxy_handle.stop();
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allow_edits_once_only_when_paths_stay_in_workspace() {
        let dir = std::env::temp_dir().join(format!("tender-perm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("perm dir");
        let inside = dir.join("note.txt");
        std::fs::write(&inside, b"x").expect("note");

        let (decision, _) = cli_permission_decision(
            "edit",
            &[inside.display().to_string(), "src/new.rs".into()],
            &dir,
            true,
            false,
        );
        assert_eq!(decision, PermissionDecision::Once);

        let (decision, _) =
            cli_permission_decision("write", &["../outside.txt".into()], &dir, true, false);
        assert_eq!(decision, PermissionDecision::Reject);

        let (decision, _) = cli_permission_decision(
            "patch",
            &[std::env::temp_dir().display().to_string()],
            &dir,
            true,
            false,
        );
        assert_eq!(decision, PermissionDecision::Reject);

        let (decision, _) = cli_permission_decision("multiedit", &[], &dir, true, false);
        assert_eq!(decision, PermissionDecision::Reject);

        let (decision, _) = cli_permission_decision("edit", &[String::new()], &dir, true, false);
        assert_eq!(decision, PermissionDecision::Reject);

        let (decision, _) = cli_permission_decision(
            "external_directory",
            &[inside.display().to_string()],
            &dir,
            true,
            false,
        );
        assert_eq!(decision, PermissionDecision::Reject);

        let (decision, _) = cli_permission_decision("bash", &["echo hi".into()], &dir, true, false);
        assert_eq!(decision, PermissionDecision::Reject);

        let (decision, _) = cli_permission_decision("edit", &[], &dir, false, true);
        assert_eq!(decision, PermissionDecision::Always);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
