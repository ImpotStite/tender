mod common;

use std::collections::BTreeMap;
use std::time::Duration;

use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::text::Text;
use ratatui::widgets::Paragraph;
use ratatui::Terminal;
use serde_json::{json, Value};
use tender::api::{parse_model_overrides, rates_for_with_overrides};
use tender::harness::config::{config_file_path, write_isolated_config, OpenCodeConfigInput};
use tender::harness::opencode::OpenCodeClient;
use tender::harness::types::{
    AgentEvent, HarnessClient, PermissionPolicy, PermissionRequest, QuestionPromptState,
    QuestionRequest, ToolCallItem,
};
use tender::proxy::{self, ProxyConfig};
use tender::theme::{Theme, ThemeId};
use tender::ui::agent::render_tool_card;
use tender::ui::agent_overlays::{draw_permission_modal, draw_question_modal};
use tokio::sync::mpsc::unbounded_channel;

#[tokio::test]
async fn seam_1b_config_routes_through_1a_proxy_to_mock_fortytwo_without_key_leak() {
    let real_api_key = "ft-super-secret-fortytwo-key";
    let local_token = "tender-local-ephemeral-token";
    let sse_chunks = vec![
        "data: {\"choices\":[{\"delta\":{\"reasoning\":\"checking\"}}]}\n\n".to_string(),
        "data: {\"choices\":[{\"delta\":{\"content\":\"ready\"}}]}\n\n".to_string(),
        "data: {\"usage\":{\"prompt_tokens\":1000,\"completion_tokens\":200,\"prompt_tokens_details\":{\"cached_tokens\":400}}}\n\n".to_string(),
        "data: [DONE]\n\n".to_string(),
    ];
    let (upstream, captured) = common::spawn_mock_fortytwo(sse_chunks).await;
    let (usage_tx, mut usage_rx) = unbounded_channel();
    let mut proxy = proxy::spawn(
        ProxyConfig {
            upstream_endpoint: upstream,
            upstream_api_key: real_api_key.to_string(),
            local_token: local_token.to_string(),
            mirror_reasoning_content: true,
        },
        usage_tx,
    )
    .await
    .unwrap();

    let base_dir = common::unique_temp_dir("tender-seam-1b-1a");
    let _ = std::fs::remove_dir_all(&base_dir);
    let root = write_isolated_config(
        &base_dir,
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
    .unwrap();

    let cfg_raw = std::fs::read_to_string(config_file_path(&root)).unwrap();
    assert!(!cfg_raw.contains(real_api_key));
    let cfg: Value = serde_json::from_str(&cfg_raw).unwrap();
    let base_url = cfg["provider"]["fortytwo"]["options"]["baseURL"]
        .as_str()
        .unwrap()
        .to_string();
    let cfg_token = cfg["provider"]["fortytwo"]["options"]["apiKey"]
        .as_str()
        .unwrap()
        .to_string();

    let client = reqwest::Client::new();
    let unauthorized = client
        .post(format!("{base_url}/chat/completions"))
        .bearer_auth("wrong-token")
        .json(&json!({ "model": "qwen/qwen3.8-27b", "messages": [] }))
        .send()
        .await
        .unwrap();
    assert_eq!(unauthorized.status(), 401);

    let ok_resp = client
        .post(format!("{base_url}/chat/completions"))
        .bearer_auth(&cfg_token)
        .json(&json!({
            "model": "qwen/qwen3.8-27b",
            "reasoning": { "effort": "medium" },
            "stream": true,
            "messages": [{ "role": "user", "content": "hi" }]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), 200);
    let _ = ok_resp.text().await.unwrap();

    let usage = usage_rx.recv().await.expect("ProxyUsageEvent emitted");
    assert_eq!(usage.prompt_tokens, 1000);
    assert_eq!(usage.completion_tokens, 200);
    assert_eq!(usage.cached_tokens, Some(400));

    let upstream_reqs = captured.lock().await;
    assert_eq!(upstream_reqs.len(), 1);
    assert_eq!(
        upstream_reqs[0].auth.as_deref(),
        Some("Bearer ft-super-secret-fortytwo-key")
    );
    assert_eq!(
        upstream_reqs[0].body.get("reasoning_effort"),
        Some(&json!("medium"))
    );

    proxy.stop();
    let _ = std::fs::remove_dir_all(&base_dir);
}

#[tokio::test]
async fn seam_1c_fixture_events_render_through_1e_widgets_on_test_backend() {
    let (base, _) = common::spawn_fixture_opencode().await;
    let client = OpenCodeClient::new(base, reqwest::Client::new());
    let (tx, mut rx) = unbounded_channel();
    let sub_task = tokio::spawn(async move {
        let _ = client.subscribe_events(tx).await;
    });

    let mut edit_tool: Option<ToolCallItem> = None;
    let mut perm_req: Option<PermissionRequest> = None;
    let mut question_req: Option<QuestionRequest> = None;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(500), rx.recv()).await {
            Ok(Some(ev)) => match ev {
                AgentEvent::ToolUpdated { tool, .. } if tool.tool == "edit" => {
                    edit_tool = Some(tool);
                }
                AgentEvent::PermissionAsked(req) => {
                    perm_req = Some(req);
                }
                AgentEvent::QuestionAsked(req) => {
                    question_req = Some(req);
                }
                AgentEvent::SessionIdle { .. }
                    if edit_tool.is_some() && perm_req.is_some() && question_req.is_some() =>
                {
                    break;
                }
                _ => {}
            },
            _ => break,
        }
    }
    sub_task.abort();

    let tool = edit_tool.expect("edit tool from sse_stream");
    let perm = perm_req.expect("permission from sse_stream");
    let question = question_req.expect("question from sse_stream");
    let theme = Theme::get(ThemeId::DEFAULT);

    for (w, h) in [(60u16, 20u16), (120, 36)] {
        let card_lines = render_tool_card(&tool, true, w as usize, &theme);
        let backend = TestBackend::new(w, h);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| {
                frame.render_widget(
                    Paragraph::new(Text::from(card_lines)),
                    Rect::new(0, 0, w, h),
                );
            })
            .unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("edit"));
        assert!(text.contains("+hello tender harness v2"));

        let mut perm_term = Terminal::new(TestBackend::new(w, h)).unwrap();
        perm_term
            .draw(|frame| {
                let rect = draw_permission_modal(frame, frame.area(), &perm, 0, 1, &theme);
                assert!(rect.width > 0);
            })
            .unwrap();
        let perm_text: String = perm_term
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(perm_text.contains("Permission (1/1)"));
        assert!(perm_text.contains("sample.txt"));

        let mut q_term = Terminal::new(TestBackend::new(w, h)).unwrap();
        let q_state = QuestionPromptState::default();
        q_term
            .draw(|frame| {
                let rect = draw_question_modal(frame, frame.area(), &question, &q_state, &theme);
                assert!(rect.width > 0);
            })
            .unwrap();
        let q_text: String = q_term
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(q_text.contains("Target"));
        assert!(q_text.contains("Proxy"));
    }
}

#[test]
fn seam_1a_proxy_usage_computes_cost_via_1d_catalog_and_overrides() {
    let usage = tender::proxy::ProxyUsageEvent {
        model: "qwen/qwen3.8-27b".to_string(),
        prompt_tokens: 1_000_000,
        completion_tokens: 1_000_000,
        cached_tokens: Some(500_000),
        request_id: None,
    };
    let no_overrides = BTreeMap::new();
    let default_cost = rates_for_with_overrides(&usage.model, &no_overrides).cost(
        usage.prompt_tokens,
        usage.completion_tokens,
        usage.cached_tokens.unwrap_or(0),
    );
    // 500k fresh * 0.012/1M + 500k cached * 0.0006/1M + 1M out * 0.072/1M = 0.0783
    assert!((default_cost - 0.0783).abs() < 1e-6);

    let settings = json!({
        "model_overrides": {
            "qwen/qwen3.8-27b": {
                "input": 2.0,
                "cached": 0.5,
                "output": 4.0
            }
        }
    });
    let overrides = parse_model_overrides(&settings);
    let custom_cost = rates_for_with_overrides(&usage.model, &overrides).cost(
        usage.prompt_tokens,
        usage.completion_tokens,
        usage.cached_tokens.unwrap_or(0),
    );
    // 500k * 2.0 + 500k * 0.5 + 1M * 4.0 = 5.25
    assert!((custom_cost - 5.25).abs() < 1e-6);
}
