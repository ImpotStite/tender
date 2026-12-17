#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::Mutex;

static TMP_COUNTER: AtomicU32 = AtomicU32::new(1);

pub fn unique_temp_dir(prefix: &str) -> PathBuf {
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("{prefix}-{}-{seq}", std::process::id()))
}

pub fn fixture_bytes(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("opencode")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|err| panic!("missing fixture {}: {err}", path.display()))
}

#[derive(Clone, Debug)]
pub struct CapturedUpstream {
    pub path: String,
    pub auth: Option<String>,
    pub body: Value,
}

pub async fn spawn_mock_fortytwo(
    sse_lines: Vec<String>,
) -> (String, Arc<Mutex<Vec<CapturedUpstream>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let captured = Arc::new(Mutex::new(Vec::new()));
    let captured_bg = Arc::clone(&captured);

    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let captured_conn = Arc::clone(&captured_bg);
            let lines = sse_lines.clone();
            tokio::spawn(async move {
                let (r, mut w) = stream.into_split();
                let mut reader = BufReader::new(r);
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).await.unwrap_or(0) == 0 {
                    return;
                }
                let path = req_line.split_whitespace().nth(1).unwrap_or("").to_string();
                let mut auth = None;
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
                        if k.eq_ignore_ascii_case("authorization") {
                            auth = Some(v.trim().to_string());
                        } else if k.eq_ignore_ascii_case("content-length") {
                            content_len = v.trim().parse().unwrap_or(0);
                        }
                    }
                }
                let mut body = vec![0u8; content_len];
                if content_len > 0 {
                    let _ = reader.read_exact(&mut body).await;
                }
                let parsed = serde_json::from_slice(&body).unwrap_or(Value::Null);
                captured_conn.lock().await.push(CapturedUpstream {
                    path: path.clone(),
                    auth,
                    body: parsed,
                });

                if path == "/v1/models" {
                    let payload = br#"{"data":[{"id":"qwen/qwen3.8-27b"}]}"#;
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        payload.len()
                    );
                    let _ = w.write_all(head.as_bytes()).await;
                    let _ = w.write_all(payload).await;
                    let _ = w.flush().await;
                    return;
                }

                let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
                let _ = w.write_all(head.as_bytes()).await;
                for line in lines {
                    let _ = w.write_all(line.as_bytes()).await;
                    let _ = w.flush().await;
                }
            });
        }
    });

    (format!("http://127.0.0.1:{port}/v1"), captured)
}

pub async fn spawn_fixture_opencode() -> (String, Arc<Mutex<Vec<(String, String, Value)>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let calls_bg = Arc::clone(&calls);

    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let calls_conn = Arc::clone(&calls_bg);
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
                let json_body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                calls_conn
                    .lock()
                    .await
                    .push((method.clone(), target.clone(), json_body));

                match (method.as_str(), target.as_str()) {
                    ("GET", p) if p.split('?').next() == Some("/api/info") => {
                        write_json(&mut w, 200, &fixture_bytes("health.json")).await;
                    }
                    ("GET", p) if p.split('?').next() == Some("/api/session") => {
                        write_json(&mut w, 200, &fixture_bytes("session_list.json")).await;
                    }
                    ("POST", "/api/session") => {
                        write_json(&mut w, 200, &fixture_bytes("session_create.json")).await;
                    }
                    ("GET", p)
                        if p.split('?')
                            .next()
                            .is_some_and(|path| path.ends_with("/message")) =>
                    {
                        write_json(&mut w, 200, &fixture_bytes("messages_after_tool.json")).await;
                    }
                    ("POST", p)
                        if p.split('?')
                            .next()
                            .is_some_and(|path| path.ends_with("/prompt")) =>
                    {
                        write_json(&mut w, 204, &[]).await;
                    }
                    ("POST", p) if p.ends_with("/interrupt") => {
                        write_json(&mut w, 200, &fixture_bytes("session_abort.json")).await;
                    }
                    ("POST", p) if p.ends_with("/revert/stage") => {
                        write_json(&mut w, 200, &fixture_bytes("session_revert.json")).await;
                    }
                    ("POST", p) if p.ends_with("/revert/commit") => {
                        write_json(&mut w, 204, &[]).await;
                    }
                    ("POST", p) if p.ends_with("/fork") => {
                        write_json(&mut w, 200, &fixture_bytes("session_fork.json")).await;
                    }
                    ("DELETE", p) if p.starts_with("/api/session/") => {
                        write_json(&mut w, 200, b"true").await;
                    }
                    ("GET", p) if p.contains("/diff") => {
                        write_json(&mut w, 200, &fixture_bytes("session_diff.json")).await;
                    }
                    ("POST", p) if p.contains("/permission/") && p.ends_with("/reply") => {
                        write_json(&mut w, 200, &fixture_bytes("permission_reply.json")).await;
                    }
                    ("POST", p) if p.contains("/form/") && p.ends_with("/reply") => {
                        write_json(&mut w, 200, &fixture_bytes("question_reply.json")).await;
                    }
                    ("GET", p) if p.split('?').next() == Some("/api/event") => {
                        let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
                        let _ = w.write_all(head.as_bytes()).await;
                        let _ = w.write_all(&fixture_bytes("sse_stream.txt")).await;
                        let _ = w.flush().await;
                    }
                    _ => {
                        write_json(&mut w, 404, &fixture_bytes("error_404.json")).await;
                    }
                }
            });
        }
    });

    (format!("http://127.0.0.1:{port}"), calls)
}

pub async fn write_json<W: AsyncWriteExt + Unpin>(w: &mut W, status: u16, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = w.write_all(head.as_bytes()).await;
    let _ = w.write_all(body).await;
    let _ = w.flush().await;
}
