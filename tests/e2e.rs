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
                    ("GET", "/api/info") => {
                        common::write_json(&mut w, 200, br#"{"healthy":true,"version":"1.19.5"}"#)
                            .await;
                    }
                    ("POST", "/api/session") => {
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
                    ("GET", p) if p.split('?').next() == Some("/api/session") => {
                        let body = serde_json::to_vec(&json!([{
                            "id": "ses_e2e_1",
                            "title": "E2E Session",
                            "directory": ".",
                            "time": { "created": 1, "updated": 1 }
                        }]))
                        .unwrap();
                        common::write_json(&mut w, 200, &body).await;
                    }
                    ("POST", p)
                        if p.split('?')
                            .next()
                            .is_some_and(|path| path.ends_with("/prompt")) =>
                    {
                        common::write_json(&mut w, 204, &[]).await;
                    }
                    ("POST", p) if p.contains("/permission/") && p.ends_with("/reply") => {
                        common::write_json(&mut w, 200, b"true").await;
                    }
                    ("POST", p) if p.contains("/form/") && p.ends_with("/reply") => {
                        common::write_json(&mut w, 200, b"true").await;
                    }
                    ("GET", "/api/event") => {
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
        "data: {\"usage\":{\"prompt_tokens\":800000,\"completion_tokens\":1000,\"prompt_tokens_details\":{\"cached_tokens\":40000}}}\n\n".to_string(),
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
            extra_models: Vec::new(),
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
    // Session creation is asynchronous so the canvas stays put until the reply is drained.
    app.run_handoff("Verify everything");
    let handoff_deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < handoff_deadline && app.agent.session_id.as_deref() == Some("ses_e2e_1")
    {
        app.drain();
        std::thread::sleep(Duration::from_millis(15));
    }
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
            m == "POST" && p.ends_with("/permission/per_e2e_1/reply") && b["decision"] == "once"
        });
        saw_question_reply = captured
            .iter()
            .any(|(m, p, _)| m == "POST" && p.ends_with("/form/que_e2e_1/reply"));
        prompt_posts = captured
            .iter()
            .filter(|(m, p, _)| {
                m == "POST"
                    && p.split('?')
                        .next()
                        .is_some_and(|path| path.ends_with("/prompt"))
            })
            .count();
        if saw_perm_reply && saw_question_reply && prompt_posts >= 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(saw_perm_reply, "expected permission reply POST");
    assert!(saw_question_reply, "expected question reply POST");
    assert!(prompt_posts >= 2, "expected initial + handoff prompt POSTs");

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
            extra_models: Vec::new(),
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
            xdg_config_override: None,
            ephemeral_run_dir: None,
        }))
        .expect("spawn opencode serve");

    let client = OpenCodeClient::new(proc.base_url(), reqwest::Client::new());
    let version = rt.block_on(client.health()).expect("opencode /api/info");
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

#[ignore = "requires live opencode binary + configured Fortytwo API key"]
#[test]
fn live_interactive_user_journey() {
    use std::path::PathBuf;
    use std::process::Command;

    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    use ratatui::buffer::Buffer;
    use ratatui::style::{Color, Modifier};
    use tender::app::{ChoiceMenu, Kind};
    use tender::harness::types::HarnessStatus;
    use unicode_width::UnicodeWidthStr;

    struct LiveSandboxGuard {
        prev_cwd: PathBuf,
        sandbox_dir: PathBuf,
        conv_path: Option<PathBuf>,
    }

    impl Drop for LiveSandboxGuard {
        fn drop(&mut self) {
            let _ = std::env::set_current_dir(&self.prev_cwd);
            let _ = std::fs::remove_dir_all(&self.sandbox_dir);
            if let Some(ref path) = self.conv_path {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    fn ansi256_rgb(index: u8) -> [u8; 3] {
        if index < 16 {
            return color_rgb(match index {
                0 => Color::Black,
                1 => Color::Red,
                2 => Color::Green,
                3 => Color::Yellow,
                4 => Color::Blue,
                5 => Color::Magenta,
                6 => Color::Cyan,
                7 => Color::Gray,
                8 => Color::DarkGray,
                9 => Color::LightRed,
                10 => Color::LightGreen,
                11 => Color::LightYellow,
                12 => Color::LightBlue,
                13 => Color::LightMagenta,
                14 => Color::LightCyan,
                _ => Color::White,
            });
        }
        if (16..232).contains(&index) {
            let offset = index - 16;
            let level = |s: u8| if s == 0 { 0 } else { 55 + 40 * s };
            return [
                level(offset / 36),
                level((offset % 36) / 6),
                level(offset % 6),
            ];
        }
        let g = 8 + 10 * (index - 232);
        [g, g, g]
    }

    fn color_rgb(color: Color) -> [u8; 3] {
        match color {
            Color::Rgb(r, g, b) => [r, g, b],
            Color::Black => [0, 0, 0],
            Color::Red => [205, 49, 49],
            Color::Green => [13, 188, 121],
            Color::Yellow => [229, 229, 16],
            Color::Blue => [36, 114, 200],
            Color::Magenta => [188, 63, 188],
            Color::Cyan => [17, 168, 205],
            Color::Gray => [170, 170, 170],
            Color::DarkGray => [128, 128, 128],
            Color::LightRed => [255, 102, 102],
            Color::LightGreen => [102, 255, 153],
            Color::LightYellow => [255, 255, 102],
            Color::LightBlue => [102, 153, 255],
            Color::LightMagenta => [255, 102, 255],
            Color::LightCyan => [102, 255, 255],
            Color::White => [255, 255, 255],
            Color::Indexed(idx) => ansi256_rgb(idx),
            Color::Reset => [40, 40, 40],
        }
    }

    fn buffer_text(buf: &Buffer) -> String {
        let mut out = String::new();
        for y in 0..buf.area.height {
            let mut line = String::new();
            for x in 0..buf.area.width {
                line.push_str(buf[(x, y)].symbol());
            }
            out.push_str(line.trim_end());
            out.push('\n');
        }
        out
    }

    fn pump(app: &mut App, terminal: &mut Terminal<TestBackend>, duration: Duration) {
        let end = Instant::now() + duration;
        loop {
            let mut dirty = app.drain();
            if app.poll_transients() {
                dirty = true;
            }
            if dirty || Instant::now() >= end {
                terminal.draw(|f| ui::draw(f, app)).expect("draw");
            }
            if Instant::now() >= end {
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    fn wait_until<F>(
        app: &mut App,
        terminal: &mut Terminal<TestBackend>,
        timeout: Duration,
        label: &str,
        mut pred: F,
    ) where
        F: FnMut(&App) -> bool,
    {
        let deadline = Instant::now() + timeout;
        loop {
            app.drain();
            app.poll_transients();
            terminal.draw(|f| ui::draw(f, app)).expect("draw");
            assert!(
                app.agent.pending_permissions.is_empty(),
                "{label}: unexpected blocking permission prompt in Auto mode: {:?}",
                app.agent.pending_permissions
            );
            if pred(app) {
                return;
            }
            if Instant::now() >= deadline {
                let screen = buffer_text(terminal.backend().buffer());
                panic!(
                    "Timed out after {:?} waiting for {label}.\nstatus={:?}, mode={:?}, policy={:?}, streaming={}, messages={}\nSCREEN:\n{screen}",
                    timeout,
                    app.agent.status,
                    app.agent.mode,
                    app.agent.policy,
                    app.streaming,
                    app.messages.len()
                );
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    }

    fn press_key(app: &mut App, terminal: &mut Terminal<TestBackend>, code: KeyCode) {
        app.handle(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)));
        app.drain();
        terminal.draw(|f| ui::draw(f, app)).expect("draw");
    }

    fn type_line(app: &mut App, terminal: &mut Terminal<TestBackend>, text: &str) {
        for ch in text.chars() {
            app.handle(Event::Key(KeyEvent::new(
                KeyCode::Char(ch),
                KeyModifiers::NONE,
            )));
        }
        press_key(app, terminal, KeyCode::Enter);
    }

    fn find_rendered_text(buf: &Buffer, needle: &str) -> Option<(u16, u16)> {
        for y in 0..buf.area.height {
            let mut row = String::new();
            let mut col_map = Vec::new();
            for x in 0..buf.area.width {
                let sym = buf[(x, y)].symbol();
                if sym.is_empty() {
                    continue;
                }
                for ch in sym.chars() {
                    row.push(ch);
                    col_map.push(x);
                }
            }
            if let Some(byte_idx) = row.find(needle) {
                let char_idx = row[..byte_idx].chars().count();
                if let Some(&col) = col_map.get(char_idx) {
                    return Some((col, y));
                }
            }
        }
        None
    }

    fn click_text(
        app: &mut App,
        terminal: &mut Terminal<TestBackend>,
        needle: &str,
    ) -> Option<(u16, u16)> {
        terminal.draw(|f| ui::draw(f, app)).expect("draw");
        let (col, row) = find_rendered_text(terminal.backend().buffer(), needle)?;
        app.handle(Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: col,
            row,
            modifiers: KeyModifiers::NONE,
        }));
        app.handle(Event::Mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: col,
            row,
            modifiers: KeyModifiers::NONE,
        }));
        pump(app, terminal, Duration::from_millis(80));
        Some((col, row))
    }

    fn capture(app: &mut App, terminal: &mut Terminal<TestBackend>, name: &str) {
        terminal.draw(|f| ui::draw(f, app)).expect("draw");
        let buf = terminal.backend().buffer();
        println!("=== CAPTURE {name} ===");
        println!("{}", buffer_text(buf));

        let Ok(dir) = std::env::var("TENDER_LIVE_CAPTURE_DIR") else {
            return;
        };
        let cap_dir = PathBuf::from(dir);
        std::fs::create_dir_all(&cap_dir).expect("create capture dir");
        let json_path = cap_dir.join(format!("{name}.json"));
        let png_path = cap_dir.join(format!("{name}.png"));

        let cols = buf.area.width;
        let rows: Vec<Value> = (0..buf.area.height)
            .map(|y| {
                let mut skip = 0usize;
                let cells: Vec<Value> = (0..cols)
                    .map(|x| {
                        let cell = &buf[(x, y)];
                        let symbol = if skip > 0 {
                            skip -= 1;
                            String::new()
                        } else {
                            let s = cell.symbol();
                            skip = UnicodeWidthStr::width(s).saturating_sub(1);
                            s.replace(|c: char| c.is_control(), " ")
                        };
                        json!({
                            "t": symbol,
                            "f": color_rgb(cell.fg),
                            "b": color_rgb(cell.bg),
                            "bold": cell.modifier.contains(Modifier::BOLD),
                        })
                    })
                    .collect();
                Value::Array(cells)
            })
            .collect();
        let payload = json!({ "w": cols, "h": buf.area.height, "rows": rows });
        std::fs::write(&json_path, payload.to_string()).expect("write capture json");

        if let Ok(script) = std::env::var("TENDER_RENDER_SCRIPT") {
            let status = Command::new("powershell")
                .args([
                    "-NoProfile",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                    &script,
                    &json_path.to_string_lossy(),
                    &png_path.to_string_lossy(),
                ])
                .status()
                .expect("run render-frame.ps1");
            assert!(status.success(), "render-frame.ps1 failed for {name}");
        }
    }

    let prev_cwd = std::env::current_dir().expect("cwd");
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let sandbox_dir = manifest_dir.join("target").join("live-sandbox");
    let _ = std::fs::remove_dir_all(&sandbox_dir);
    std::fs::create_dir_all(&sandbox_dir).expect("create sandbox");
    std::fs::write(
        sandbox_dir.join("README.md"),
        "# Live Sandbox\nSmall workspace for testing Tender Agent mode.\n",
    )
    .expect("write README.md");
    std::fs::write(
        sandbox_dir.join("calc.py"),
        "def add(a: int, b: int) -> int:\n    return a + b\n",
    )
    .expect("write calc.py");

    let mut guard = LiveSandboxGuard {
        prev_cwd,
        sandbox_dir: sandbox_dir.clone(),
        conv_path: None,
    };
    std::env::set_current_dir(&sandbox_dir).expect("set cwd to live-sandbox");

    let mut app = App::new().expect("App::new");
    guard.conv_path = Some(history::dir().join(format!("{}.json", app.conv.id)));
    let mut terminal = Terminal::new(TestBackend::new(112, 36)).expect("terminal");

    // Stage A — Boot in Agent mode by default
    wait_until(
        &mut app,
        &mut terminal,
        Duration::from_secs(30),
        "agent harness Ready on boot",
        |a| matches!(a.agent.status, HarnessStatus::Ready { .. }),
    );
    assert_eq!(app.agent.mode, AgentMode::Build);
    capture(&mut app, &mut terminal, "01-boot");

    // Stage B — /harness status & /permissions ChoiceMenu
    type_line(&mut app, &mut terminal, "/harness status");
    pump(&mut app, &mut terminal, Duration::from_millis(150));
    let status_toast = app
        .toasts
        .last()
        .map(|(text, _)| text.clone())
        .unwrap_or_default();
    println!("Stage B /harness status toast: {status_toast}");
    assert!(status_toast.contains("AGENT"), "toast was: {status_toast}");

    type_line(&mut app, &mut terminal, "/permissions");
    assert_eq!(app.choice_menu, Some(ChoiceMenu::Permissions));
    capture(&mut app, &mut terminal, "02-permissions-menu");

    // Switch to `ask` via menu navigation, verify harness restart to Ready, then switch to `auto`.
    match app.agent.policy {
        PermissionPolicy::Auto => {
            press_key(&mut app, &mut terminal, KeyCode::Down);
            press_key(&mut app, &mut terminal, KeyCode::Enter);
        }
        PermissionPolicy::Ask => {
            press_key(&mut app, &mut terminal, KeyCode::Down);
            press_key(&mut app, &mut terminal, KeyCode::Enter);
            wait_until(
                &mut app,
                &mut terminal,
                Duration::from_secs(30),
                "harness ready after strict",
                |a| matches!(a.agent.status, HarnessStatus::Ready { .. }),
            );
            type_line(&mut app, &mut terminal, "/permissions");
            press_key(&mut app, &mut terminal, KeyCode::Up);
            press_key(&mut app, &mut terminal, KeyCode::Enter);
        }
        PermissionPolicy::Strict => {
            press_key(&mut app, &mut terminal, KeyCode::Up);
            press_key(&mut app, &mut terminal, KeyCode::Enter);
        }
    }
    assert_eq!(app.agent.policy, PermissionPolicy::Ask);
    wait_until(
        &mut app,
        &mut terminal,
        Duration::from_secs(30),
        "harness ready after switching to ask",
        |a| matches!(a.agent.status, HarnessStatus::Ready { .. }),
    );

    type_line(&mut app, &mut terminal, "/permissions");
    assert_eq!(app.choice_menu, Some(ChoiceMenu::Permissions));
    press_key(&mut app, &mut terminal, KeyCode::Up);
    press_key(&mut app, &mut terminal, KeyCode::Enter);
    assert_eq!(app.agent.policy, PermissionPolicy::Auto);
    wait_until(
        &mut app,
        &mut terminal,
        Duration::from_secs(30),
        "harness ready after switching to auto",
        |a| matches!(a.agent.status, HarnessStatus::Ready { .. }),
    );
    capture(&mut app, &mut terminal, "03-permissions-auto");

    // Stage C — Agent Round 1: auto tools + file edit + 18-line Python code preview & click-to-expand
    type_line(
        &mut app,
        &mut terminal,
        "Lis calc.py, ajoute une fonction multiply(a, b) dans calc.py, puis affiche dans ta reponse un bloc de code python de 18 lignes avec des exemples d'appels.",
    );
    wait_until(
        &mut app,
        &mut terminal,
        Duration::from_secs(90),
        "Agent Round 1 completion",
        |a| {
            !a.streaming
                && matches!(a.agent.status, HarnessStatus::Ready { .. })
                && a.messages.iter().any(|m| {
                    m.kind == Kind::Assistant
                        && !m.pending
                        && (!m.body.is_empty() || !m.tools.is_empty())
                })
        },
    );
    capture(&mut app, &mut terminal, "04-agent-round1");

    let calc_src = std::fs::read_to_string(sandbox_dir.join("calc.py")).expect("read calc.py");
    assert!(
        calc_src.contains("def multiply"),
        "expected calc.py to contain multiply, got:\n{calc_src}"
    );

    let before_expand = buffer_text(terminal.backend().buffer());
    if before_expand.contains("more lines") {
        let hit = click_text(&mut app, &mut terminal, "more lines");
        assert!(hit.is_some(), "expected clickable 'more lines' expand bar");
        let after_expand = buffer_text(terminal.backend().buffer());
        assert!(
            !after_expand.contains("more lines") || after_expand != before_expand,
            "expected clicking code fold bar to toggle code preview"
        );
    } else if click_text(&mut app, &mut terminal, "calc.py").is_some() {
        // Fallback: toggle a tool/diff card if model formatted code shorter than fold threshold
    }
    let _ = click_text(&mut app, &mut terminal, "▸");
    capture(&mut app, &mut terminal, "05-code-expanded");

    // Stage D — Agent Round 2: per-round separation
    let round1_asst_count = app
        .messages
        .iter()
        .filter(|m| m.kind == Kind::Assistant && !m.pending)
        .count();
    type_line(
        &mut app,
        &mut terminal,
        "Execute python -c \"import calc; print(calc.multiply(6, 7))\" avec bash et donne moi le resultat en une phrase.",
    );
    wait_until(
        &mut app,
        &mut terminal,
        Duration::from_secs(90),
        "Agent Round 2 completion",
        |a| {
            !a.streaming
                && matches!(a.agent.status, HarnessStatus::Ready { .. })
                && a.messages
                    .iter()
                    .filter(|m| m.kind == Kind::Assistant && !m.pending)
                    .count()
                    > round1_asst_count
        },
    );
    capture(&mut app, &mut terminal, "06-agent-round2");

    let assts_with_tools: Vec<_> = app
        .messages
        .iter()
        .filter(|m| m.kind == Kind::Assistant && !m.tools.is_empty())
        .collect();
    assert!(
        assts_with_tools.len() >= 2,
        "expected tools attached to at least 2 distinct rounds, found {}",
        assts_with_tools.len()
    );
    assert!(
        assts_with_tools
            .last()
            .unwrap()
            .tools
            .iter()
            .any(|t| t.tool == "bash"),
        "expected Round 2 assistant message to carry bash tool"
    );

    // Stage E — /agent off + Agent -> Chat context continuity
    type_line(&mut app, &mut terminal, "/agent off");
    pump(&mut app, &mut terminal, Duration::from_millis(120));
    assert!(!app.agent.mode.is_agent());

    let pre_chat_asst_count = app
        .messages
        .iter()
        .filter(|m| m.kind == Kind::Assistant)
        .count();
    type_line(
        &mut app,
        &mut terminal,
        "Sans utiliser d'outils, quel fichier vient d'etre modifie et quel resultat a donne multiply(6, 7) ? Reponds en 1 phrase.",
    );
    wait_until(
        &mut app,
        &mut terminal,
        Duration::from_secs(60),
        "Chat continuity reply",
        |a| {
            !a.streaming
                && a.messages
                    .iter()
                    .filter(|m| m.kind == Kind::Assistant && !m.pending)
                    .count()
                    > pre_chat_asst_count
        },
    );
    capture(&mut app, &mut terminal, "07-chat-continuity");
    let chat_reply = app
        .messages
        .iter()
        .rev()
        .find(|m| m.kind == Kind::Assistant)
        .expect("chat assistant reply")
        .body
        .clone();
    assert!(
        chat_reply.contains("calc.py") && chat_reply.contains("42"),
        "expected Chat reply to reference calc.py and 42, got: {chat_reply}"
    );

    // Stage F — /agent re-enable + Chat -> Agent context continuity
    type_line(&mut app, &mut terminal, "/agent");
    pump(&mut app, &mut terminal, Duration::from_millis(120));
    assert_eq!(app.agent.mode, AgentMode::Build);

    let pre_return_asst_count = app
        .messages
        .iter()
        .filter(|m| m.kind == Kind::Assistant)
        .count();
    type_line(
        &mut app,
        &mut terminal,
        "D'apres la reponse chat juste au-dessus, ecris juste le nombre resultat dans note.txt et confirme en une phrase.",
    );
    wait_until(
        &mut app,
        &mut terminal,
        Duration::from_secs(90),
        "Agent return continuity reply",
        |a| {
            !a.streaming
                && matches!(a.agent.status, HarnessStatus::Ready { .. })
                && a.messages
                    .iter()
                    .filter(|m| m.kind == Kind::Assistant && !m.pending)
                    .count()
                    > pre_return_asst_count
        },
    );
    capture(&mut app, &mut terminal, "08-agent-return");

    let note_txt = std::fs::read_to_string(sandbox_dir.join("note.txt")).expect("read note.txt");
    assert!(
        note_txt.contains("42"),
        "expected note.txt to contain 42, got: {note_txt:?}"
    );
    assert!(
        !app.messages
            .iter()
            .filter(|m| m.kind == Kind::User)
            .any(|m| m.body.contains("[Conversation history from Chat mode")),
        "expected UI user bubbles to remain clean without internal handoff wrapper"
    );

    // Stage G — Clean shutdown
    type_line(&mut app, &mut terminal, "/quit");
    assert!(app.should_quit);
    app.shutdown_agent();
}
