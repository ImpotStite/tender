mod common;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use ratatui::backend::TestBackend;
use ratatui::Terminal;
use serde_json::{json, Value};
use tender::app::App;
use tender::harness::config::{
    config_file_path, parse_opencode_path, write_isolated_config, OpenCodeConfigInput,
};
use tender::harness::opencode::OpenCodeClient;
use tender::harness::process::{HarnessProcess, SpawnOptions};
use tender::harness::types::{AgentEvent, AgentMode, HarnessClient, PermissionPolicy, ProxyConfig};
use tender::history::{self, export_agent_session_to_dir};
use tender::proxy;
use tender::ui;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::mpsc::unbounded_channel;
use tokio::sync::Mutex;

async fn spawn_interactive_mock_opencode() -> (String, Arc<Mutex<Vec<(String, String, Value)>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let calls_bg = Arc::clone(&calls);

    let sse_events = [
        json!({ "type": "server.connected", "properties": {} }),
        json!({
            "type": "session.status",
            "properties": { "sessionID": "ses_e2e_1", "status": { "type": "busy" } }
        }),
        json!({
            "type": "message.updated",
            "properties": {
                "sessionID": "ses_e2e_1",
                "info": {
                    "id": "msg_asst_1",
                    "sessionID": "ses_e2e_1",
                    "parentID": "msg_user_1",
                    "role": "assistant",
                    "modelID": "qwen/qwen3.8-27b",
                    "providerID": "fortytwo",
                    "time": { "created": 100 }
                }
            }
        }),
        json!({
            "type": "message.part.updated",
            "properties": {
                "sessionID": "ses_e2e_1",
                "part": {
                    "id": "prt_reason_1",
                    "sessionID": "ses_e2e_1",
                    "messageID": "msg_asst_1",
                    "type": "reasoning",
                    "text": "Inspecting src/lib.rs before editing."
                }
            }
        }),
        json!({
            "type": "message.part.updated",
            "properties": {
                "sessionID": "ses_e2e_1",
                "part": {
                    "id": "prt_sub_1",
                    "sessionID": "ses_e2e_1",
                    "messageID": "msg_asst_1",
                    "type": "subtask",
                    "agent": "explore",
                    "description": "Find proxy modules",
                    "prompt": "Find proxy modules"
                }
            }
        }),
        json!({
            "type": "message.part.updated",
            "properties": {
                "sessionID": "ses_e2e_1",
                "part": {
                    "id": "prt_tool_1",
                    "sessionID": "ses_e2e_1",
                    "messageID": "msg_asst_1",
                    "callID": "call_e2e_1",
                    "type": "tool",
                    "tool": "edit",
                    "state": {
                        "status": "completed",
                        "title": "src/lib.rs",
                        "input": { "filePath": "src/lib.rs" },
                        "output": "Updated successfully",
                        "metadata": { "diff": "@@ -1 +1 @@\n-old\n+new" },
                        "time": { "start": 10, "end": 42 }
                    }
                }
            }
        }),
        json!({
            "type": "session.diff",
            "properties": {
                "sessionID": "ses_e2e_1",
                "diff": [{
                    "file": "src/lib.rs",
                    "before": "old",
                    "after": "new",
                    "additions": 1,
                    "deletions": 1,
                    "status": "modified"
                }]
            }
        }),
        json!({
            "type": "message.part.updated",
            "properties": {
                "sessionID": "ses_e2e_1",
                "part": {
                    "id": "prt_text_1",
                    "sessionID": "ses_e2e_1",
                    "messageID": "msg_asst_1",
                    "type": "text",
                    "text": "Edit complete and verified."
                }
            }
        }),
        json!({
            "type": "permission.asked",
            "properties": {
                "id": "per_e2e_1",
                "sessionID": "ses_e2e_1",
                "permission": "bash",
                "patterns": ["cargo test"],
                "always": ["cargo test *"],
                "metadata": { "command": "cargo test" },
                "tool": { "messageID": "msg_asst_1", "callID": "call_e2e_2" }
            }
        }),
        json!({
            "type": "question.asked",
            "properties": {
                "id": "que_e2e_1",
                "sessionID": "ses_e2e_1",
                "questions": [{
                    "header": "Target",
                    "question": "Run full suite or targeted check?",
                    "options": [
                        { "label": "Full suite", "description": "Run cargo test --locked" },
                        { "label": "Targeted", "description": "Run unit tests only" }
                    ],
                    "multiple": false,
                    "custom": true
                }],
                "tool": { "messageID": "msg_asst_1", "callID": "call_e2e_3" }
            }
        }),
        json!({
            "type": "session.idle",
            "properties": { "sessionID": "ses_e2e_1" }
        }),
    ];

    let sse_payload: String = sse_events
        .into_iter()
        .map(|ev| format!("data: {ev}\n\n"))
        .collect();
    let sse_bytes = Arc::new(sse_payload);
    let session_seq = Arc::new(std::sync::atomic::AtomicU32::new(2));

    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let calls_conn = Arc::clone(&calls_bg);
            let sse_conn = Arc::clone(&sse_bytes);
            let seq = Arc::clone(&session_seq);
            tokio::spawn(async move {
                let (r, mut w) = stream.into_split();
                let mut reader = BufReader::new(r);
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).await.unwrap_or(0) == 0 {
                    return;
                }
                let mut parts = req_line.split_whitespace();
                let method = parts.next().unwrap_or("").to_string();
                let target = parts.next().unwrap_or("").to_string();
                let mut content_len = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                        break;
                    }
                    let trimmed = line.trim_end_matches(['\r', '\n']);
                    if trimmed.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = trimmed.split_once(':') {
                        if k.eq_ignore_ascii_case("content-length") {
                            content_len = v.trim().parse().unwrap_or(0);
                        }
                    }
                }
                let mut body = vec![0u8; content_len];
                if content_len > 0 {
                    let _ = reader.read_exact(&mut body).await;
                }
                let parsed: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                calls_conn
                    .lock()
                    .await
                    .push((method.clone(), target.clone(), parsed));

                match (method.as_str(), target.as_str()) {
                    ("GET", "/global/health") => {
                        common::write_json(&mut w, 200, br#"{"healthy":true,"version":"1.19.5"}"#)
                            .await;
                    }
                    ("POST", "/session") => {
                        let n = seq.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let id = format!("ses_e2e_{n}");
                        let body = serde_json::to_vec(&json!({
                            "id": id,
                            "title": "E2E Session",
                            "directory": ".",
                            "time": { "created": 1, "updated": 1 }
                        }))
                        .unwrap();
                        common::write_json(&mut w, 200, &body).await;
                    }
                    ("GET", "/session") => {
                        let body = serde_json::to_vec(&json!([{
                            "id": "ses_e2e_1",
                            "title": "E2E Session",
                            "directory": ".",
                            "time": { "created": 1, "updated": 1 }
                        }]))
                        .unwrap();
                        common::write_json(&mut w, 200, &body).await;
                    }
                    ("POST", p) if p.ends_with("/prompt_async") => {
                        common::write_json(&mut w, 204, &[]).await;
                    }
                    ("POST", p) if p.starts_with("/permission/") && p.ends_with("/reply") => {
                        common::write_json(&mut w, 200, b"true").await;
                    }
                    ("POST", p) if p.starts_with("/question/") && p.ends_with("/reply") => {
                        common::write_json(&mut w, 200, b"true").await;
                    }
                    ("GET", "/event") => {
                        let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
                        let _ = w.write_all(head.as_bytes()).await;
                        let _ = w.write_all(sse_conn.as_bytes()).await;
                        let _ = w.flush().await;
                    }
                    _ => {
                        common::write_json(&mut w, 404, br#"{"error":"not found"}"#).await;
                    }
                }
            });
        }
    });

    (format!("http://127.0.0.1:{port}"), calls)
}

#[test]
fn e2e_agent_full_loop_ui_modals_handoff_and_export() {
    let server_rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("server runtime");

    let real_api_key = "ft-e2e-secret-fortytwo-key";
    let local_token = "tender-e2e-local-token";
    let sse_lines = vec![
        "data: {\"choices\":[{\"delta\":{\"reasoning\":\"planning\"}}]}\n\n".to_string(),
        "data: {\"choices\":[{\"delta\":{\"content\":\"done\"}}]}\n\n".to_string(),
        "data: {\"usage\":{\"prompt_tokens\":200000,\"completion_tokens\":1000,\"prompt_tokens_details\":{\"cached_tokens\":40000}}}\n\n".to_string(),
        "data: [DONE]\n\n".to_string(),
    ];
    let (upstream, upstream_calls) = server_rt.block_on(common::spawn_mock_fortytwo(sse_lines));
    let (usage_tx, usage_rx) = unbounded_channel();
    let proxy = server_rt
        .block_on(proxy::spawn(
            ProxyConfig {
                upstream_endpoint: upstream,
                upstream_api_key: real_api_key.to_string(),
                local_token: local_token.to_string(),
                mirror_reasoning_content: true,
            },
            usage_tx,
        ))
        .expect("proxy spawn");

    let cfg_dir = common::unique_temp_dir("tender-e2e-cfg");
    let _ = std::fs::remove_dir_all(&cfg_dir);
    let root = write_isolated_config(
        &cfg_dir,
        &OpenCodeConfigInput {
            proxy_base_url: proxy.base_url(),
            local_token: local_token.to_string(),
            policy: PermissionPolicy::Ask,
            default_model: "qwen/qwen3.8-27b".to_string(),
            model_overrides: BTreeMap::new(),
            mcp: BTreeMap::new(),
        },
    )
    .expect("isolated config");
    let cfg_raw = std::fs::read_to_string(config_file_path(&root)).expect("read opencode.json");
    assert!(!cfg_raw.contains(real_api_key));

    // Hit the proxy like OpenCode does to produce a live ProxyUsageEvent and check key injection.
    let proxy_base = proxy.base_url();
    let resp = server_rt
        .block_on(
            reqwest::Client::new()
                .post(format!("{proxy_base}/chat/completions"))
                .bearer_auth(local_token)
                .json(&json!({
                    "model": "qwen/qwen3.8-27b",
                    "reasoning": { "effort": "high" },
                    "stream": true,
                    "messages": [{ "role": "user", "content": "patch lib.rs" }]
                }))
                .send(),
        )
        .expect("proxy request");
    let proxy_body = server_rt.block_on(resp.text()).expect("proxy text");
    assert!(proxy_body.contains("reasoning_content"));

    let (oc_url, oc_calls) = server_rt.block_on(spawn_interactive_mock_opencode());
    let oc_client = OpenCodeClient::new(oc_url, reqwest::Client::new());

    let mut app = App::demo().expect("demo");
    app.agent.mode = AgentMode::Build;
    app.attach_agent_client(oc_client, Some(proxy), usage_rx, "1.19.5", BTreeMap::new());
    app.agent.session_id = Some("ses_e2e_1".to_string());

    // Submit prompt via normal TUI input flow.
    app.input = "Patch src/lib.rs safely".to_string();
    app.cursor = app.input.chars().count();
    app.handle(Event::Key(KeyEvent::new(
        KeyCode::Enter,
        KeyModifiers::NONE,
    )));

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        app.drain();
        if !app.agent.pending_permissions.is_empty()
            && app.agent.active_question.is_some()
            && !app.streaming
            && app.agent.gauge.percent() >= 75
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }

    assert!(!app.agent.pending_permissions.is_empty());
    assert!(app.agent.active_question.is_some());
    assert_eq!(app.agent.tools.len(), 1);
    assert_eq!(app.agent.subagents.len(), 1);
    assert_eq!(app.agent.diffs.len(), 1);
    assert!(app.agent.gauge.percent() >= 75);
    assert!(app.session_cost > 0.0);

    // Draw TUI across edge and standard sizes while modals + agent cards are active.
    for (w, h) in [(40u16, 14u16), (70, 20), (104, 36)] {
        let mut term = Terminal::new(TestBackend::new(w, h)).expect("term");
        term.draw(|frame| ui::draw(frame, &mut app)).expect("draw");
    }

    // Approve permission modal ('y') and submit Question modal (Enter).
    app.handle(Event::Key(KeyEvent::new(
        KeyCode::Char('y'),
        KeyModifiers::NONE,
    )));
    assert!(app.agent.pending_permissions.is_empty());

    app.handle(Event::Key(KeyEvent::new(
        KeyCode::Enter,
        KeyModifiers::NONE,
    )));
    assert!(app.agent.active_question.is_none());

    // Export current Agent session Markdown into a temp folder before handoff resets it.
    let export_dir = common::unique_temp_dir("tender-e2e-export");
    let _ = std::fs::remove_dir_all(&export_dir);
    let md_path = export_agent_session_to_dir(
        &export_dir,
        "E2E Session",
        "ses_e2e_1",
        &app.model,
        &app.messages,
        &app.agent.tools,
        &app.agent.diffs,
    )
    .expect("export agent session");
    let md = std::fs::read_to_string(&md_path).expect("read exported md");
    assert!(md.contains("<details>\n<summary>Reasoning</summary>"));
    assert!(md.contains("<summary>edit (completed) — src/lib.rs</summary>"));
    assert!(md.contains("<summary>src/lib.rs (+1/-1)</summary>"));

    // Run /handoff -> resets session/diffs/tools, creates new OpenCode session, sends prompt_async.
    app.run_handoff("Verify everything");
    assert_ne!(app.agent.session_id.as_deref(), Some("ses_e2e_1"));
    assert!(app.agent.tools.is_empty());
    assert!(app.agent.diffs.is_empty());

    // Give background HTTP replies & handoff prompt a brief moment to land on mock OpenCode.
    let reply_deadline = Instant::now() + Duration::from_secs(3);
    let mut saw_perm_reply = false;
    let mut saw_question_reply = false;
    let mut prompt_posts = 0usize;
    while Instant::now() < reply_deadline {
        app.drain();
        let captured = server_rt.block_on(oc_calls.lock()).clone();
        saw_perm_reply = captured.iter().any(|(m, p, b)| {
            m == "POST" && p == "/permission/per_e2e_1/reply" && b["reply"] == "once"
        });
        saw_question_reply = captured
            .iter()
            .any(|(m, p, _)| m == "POST" && p == "/question/que_e2e_1/reply");
        prompt_posts = captured
            .iter()
            .filter(|(m, p, _)| m == "POST" && p.ends_with("/prompt_async"))
            .count();
        if saw_perm_reply && saw_question_reply && prompt_posts >= 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(saw_perm_reply, "expected permission reply POST");
    assert!(saw_question_reply, "expected question reply POST");
    assert!(
        prompt_posts >= 2,
        "expected initial + handoff prompt_async POSTs"
    );

    let recorded_upstream = server_rt.block_on(upstream_calls.lock()).clone();
    assert_eq!(recorded_upstream.len(), 1);
    assert_eq!(
        recorded_upstream[0].auth.as_deref(),
        Some("Bearer ft-e2e-secret-fortytwo-key")
    );
    assert_eq!(recorded_upstream[0].body["reasoning_effort"], "high");

    app.shutdown_agent();
    let _ = std::fs::remove_dir_all(&cfg_dir);
    let _ = std::fs::remove_dir_all(&export_dir);
}

#[ignore = "requires local opencode binary"]
#[test]
fn live_opencode_smoke() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("runtime");

    let real_api_key = "ft-live-smoke-secret-never-leaks";
    let local_token = "tender-live-smoke-token";
    let (upstream, _captured) = rt.block_on(common::spawn_mock_fortytwo(vec![
        "data: {\"choices\":[{\"delta\":{\"content\":\"smoke-ok\"}}]}\n\n".to_string(),
        "data: {\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":2}}\n\n".to_string(),
        "data: [DONE]\n\n".to_string(),
    ]));
    let (usage_tx, _usage_rx) = unbounded_channel();
    let mut proxy = rt
        .block_on(proxy::spawn(
            ProxyConfig {
                upstream_endpoint: upstream,
                upstream_api_key: real_api_key.to_string(),
                local_token: local_token.to_string(),
                mirror_reasoning_content: true,
            },
            usage_tx,
        ))
        .expect("proxy spawn");

    let base_dir = common::unique_temp_dir("tender-live-smoke-cfg");
    let ws_dir = common::unique_temp_dir("tender-live-smoke-ws");
    let _ = std::fs::remove_dir_all(&base_dir);
    let _ = std::fs::remove_dir_all(&ws_dir);
    std::fs::create_dir_all(&ws_dir).expect("ws dir");

    let config_root = write_isolated_config(
        &base_dir,
        &OpenCodeConfigInput {
            proxy_base_url: proxy.base_url(),
            local_token: local_token.to_string(),
            policy: PermissionPolicy::Strict,
            default_model: "qwen/qwen3.8-27b".to_string(),
            model_overrides: BTreeMap::new(),
            mcp: BTreeMap::new(),
        },
    )
    .expect("isolated config");
    let cfg_raw = std::fs::read_to_string(config_file_path(&config_root)).expect("read config");
    assert!(!cfg_raw.contains(real_api_key));

    let settings = history::load_settings();
    let mut proc = rt
        .block_on(HarnessProcess::spawn(SpawnOptions {
            binary_override: parse_opencode_path(&settings),
            workspace: ws_dir.clone(),
            config_root,
        }))
        .expect("spawn opencode serve");

    let client = OpenCodeClient::new(proc.base_url(), reqwest::Client::new());
    let version = rt
        .block_on(client.health())
        .expect("opencode /global/health");
    assert!(!version.is_empty());

    let (ev_tx, mut ev_rx) = unbounded_channel();
    let sse_client = client.clone();
    let sse_task = rt.spawn(async move {
        let _ = sse_client.subscribe_events(ev_tx).await;
    });

    let created = rt
        .block_on(client.create_session(Some("Tender Live Smoke")))
        .expect("create_session");
    let listed = rt.block_on(client.list_sessions()).expect("list_sessions");
    assert!(listed.iter().any(|s| s.id == created.id));
    rt.block_on(client.delete_session(&created.id))
        .expect("delete_session");

    let connected = rt.block_on(async {
        tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(ev) = ev_rx.recv().await {
                if matches!(ev, AgentEvent::Connected) {
                    return true;
                }
            }
            false
        })
        .await
    });
    assert!(
        matches!(connected, Ok(true)),
        "expected SSE ServerConnected"
    );

    sse_task.abort();
    proc.stop();
    proxy.stop();
    let _ = std::fs::remove_dir_all(&base_dir);
    let _ = std::fs::remove_dir_all(&ws_dir);
}
