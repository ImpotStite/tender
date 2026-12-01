use std::collections::HashMap;
use std::time::Duration;

use futures_util::StreamExt;
use serde_json::{json, Value};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::oneshot;

use crate::api::{
    normalize_chat_request_body, parse_reasoning_delta, parse_sse_data, parse_usage_value,
};
pub use crate::harness::types::{ProxyConfig, ProxyHandle, ProxyUsageEvent};

const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;
const MAX_HEADER_LINES: usize = 128;
const UPSTREAM_CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(300);

struct HttpRequest {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

/// Spawns the local loopback normalizing HTTP proxy between OpenCode and FortyTwo.
pub async fn spawn(
    config: ProxyConfig,
    usage_tx: UnboundedSender<ProxyUsageEvent>,
) -> Result<ProxyHandle, String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|err| format!("Could not bind local proxy: {err}"))?;
    let port = listener
        .local_addr()
        .map_err(|err| format!("Could not read local proxy port: {err}"))?
        .port();
    let http = reqwest::Client::builder()
        .connect_timeout(UPSTREAM_CONNECT_TIMEOUT)
        .build()
        .map_err(|err| format!("Could not create proxy HTTP client: {err}"))?;

    let (shutdown_tx, mut shutdown_rx) = oneshot::channel();
    let local_token = config.local_token.clone();

    let task = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut shutdown_rx => break,
                accepted = listener.accept() => {
                    let Ok((stream, _)) = accepted else {
                        break;
                    };
                    let cfg = config.clone();
                    let client = http.clone();
                    let tx = usage_tx.clone();
                    tokio::spawn(async move {
                        let _ = handle_connection(stream, cfg, client, tx).await;
                    });
                }
            }
        }
    });

    Ok(ProxyHandle::new(port, local_token, shutdown_tx, task))
}

async fn handle_connection(
    stream: TcpStream,
    config: ProxyConfig,
    client: reqwest::Client,
    usage_tx: UnboundedSender<ProxyUsageEvent>,
) -> std::io::Result<()> {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let req = match read_request(&mut reader).await {
        Ok(Some(req)) => req,
        Ok(None) => return Ok(()),
        Err((code, msg)) => {
            return write_json_error(&mut write_half, code, &msg).await;
        }
    };

    let expected_auth = format!("Bearer {}", config.local_token);
    let provided_auth = req
        .headers
        .get("authorization")
        .map(String::as_str)
        .unwrap_or("");
    if provided_auth != expected_auth {
        return write_json_error(&mut write_half, 401, "Unauthorized").await;
    }

    let path = req.path.split('?').next().unwrap_or(&req.path);
    match (req.method.as_str(), path) {
        ("GET", "/v1/models" | "/models") => {
            forward_models(&mut write_half, &config, &client).await
        }
        ("POST", "/v1/chat/completions" | "/chat/completions") => {
            forward_chat(&mut write_half, &config, &client, &req.body, &usage_tx).await
        }
        _ => write_json_error(&mut write_half, 404, "Not found").await,
    }
}

async fn read_request<R: AsyncBufRead + Unpin>(
    reader: &mut R,
) -> Result<Option<HttpRequest>, (u16, String)> {
    let mut request_line = String::new();
    let bytes = reader
        .read_line(&mut request_line)
        .await
        .map_err(|err| (400, format!("Failed to read request line: {err}")))?;
    if bytes == 0 {
        return Ok(None);
    }
    let parts: Vec<&str> = request_line
        .trim_end_matches(['\r', '\n'])
        .split_whitespace()
        .collect();
    if parts.len() < 2 {
        return Err((400, "Malformed HTTP request line".to_string()));
    }
    let method = parts[0].to_ascii_uppercase();
    let path = parts[1].to_string();

    let mut headers = HashMap::new();
    for _ in 0..MAX_HEADER_LINES {
        let mut line = String::new();
        let n = reader
            .read_line(&mut line)
            .await
            .map_err(|err| (400, format!("Failed to read header: {err}")))?;
        if n == 0 {
            break;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, value)) = trimmed.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }

    let is_chunked = headers
        .get("transfer-encoding")
        .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
    let body = if is_chunked {
        read_chunked_body(reader).await?
    } else if let Some(len_str) = headers.get("content-length") {
        let len = len_str
            .parse::<usize>()
            .map_err(|_| (400, "Invalid Content-Length".to_string()))?;
        if len > MAX_BODY_BYTES {
            return Err((413, "Request body too large".to_string()));
        }
        let mut buf = vec![0u8; len];
        reader
            .read_exact(&mut buf)
            .await
            .map_err(|err| (400, format!("Incomplete body: {err}")))?;
        buf
    } else {
        Vec::new()
    };

    Ok(Some(HttpRequest {
        method,
        path,
        headers,
        body,
    }))
}

async fn read_chunked_body<R: AsyncBufRead + Unpin>(
    reader: &mut R,
) -> Result<Vec<u8>, (u16, String)> {
    let mut out = Vec::new();
    loop {
        let mut size_line = String::new();
        let n = reader
            .read_line(&mut size_line)
            .await
            .map_err(|err| (400, format!("Chunked read error: {err}")))?;
        if n == 0 {
            return Err((400, "Unexpected EOF in chunked body".to_string()));
        }
        let hex_part = size_line.trim().split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(hex_part, 16)
            .map_err(|_| (400, "Invalid chunk size".to_string()))?;
        if size == 0 {
            let mut trailer = String::new();
            let _ = reader.read_line(&mut trailer).await;
            break;
        }
        if out.len().saturating_add(size) > MAX_BODY_BYTES {
            return Err((413, "Chunked request body too large".to_string()));
        }
        let mut chunk = vec![0u8; size];
        reader
            .read_exact(&mut chunk)
            .await
            .map_err(|err| (400, format!("Truncated chunk: {err}")))?;
        out.extend_from_slice(&chunk);
        let mut crlf = [0u8; 2];
        reader
            .read_exact(&mut crlf)
            .await
            .map_err(|err| (400, format!("Missing chunk CRLF: {err}")))?;
    }
    Ok(out)
}

async fn forward_models<W: AsyncWriteExt + Unpin>(
    writer: &mut W,
    config: &ProxyConfig,
    client: &reqwest::Client,
) -> std::io::Result<()> {
    let endpoint = config.upstream_endpoint.trim_end_matches('/');
    let url = format!("{endpoint}/models");
    let resp = match tokio::time::timeout(
        UPSTREAM_TIMEOUT,
        client
            .get(&url)
            .bearer_auth(&config.upstream_api_key)
            .send(),
    )
    .await
    {
        Ok(Ok(resp)) => resp,
        Ok(Err(err)) => {
            return write_json_error(writer, 502, &format!("Upstream connection error: {err}"))
                .await;
        }
        Err(_) => return write_json_error(writer, 504, "Upstream timed out").await,
    };
    let status = resp.status().as_u16();
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/json")
        .to_string();
    let body = resp.bytes().await.unwrap_or_default();
    write_raw_response(writer, status, &content_type, &body).await
}

async fn forward_chat<W: AsyncWriteExt + Unpin>(
    writer: &mut W,
    config: &ProxyConfig,
    client: &reqwest::Client,
    raw_body: &[u8],
    usage_tx: &UnboundedSender<ProxyUsageEvent>,
) -> std::io::Result<()> {
    let mut body: Value = match serde_json::from_slice(raw_body) {
        Ok(val) => val,
        Err(err) => {
            return write_json_error(writer, 400, &format!("Invalid JSON payload: {err}")).await;
        }
    };
    let model = body
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    normalize_chat_request_body(&mut body);

    let endpoint = config.upstream_endpoint.trim_end_matches('/');
    let url = format!("{endpoint}/chat/completions");
    let resp = match tokio::time::timeout(
        UPSTREAM_TIMEOUT,
        client
            .post(&url)
            .bearer_auth(&config.upstream_api_key)
            .header("Accept", "text/event-stream")
            .json(&body)
            .send(),
    )
    .await
    {
        Ok(Ok(resp)) => resp,
        Ok(Err(err)) => {
            return write_json_error(writer, 502, &format!("Upstream connection error: {err}"))
                .await;
        }
        Err(_) => return write_json_error(writer, 504, "Upstream timed out").await,
    };

    let status = resp.status();
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/json")
        .to_string();

    if !status.is_success()
        || !content_type
            .to_ascii_lowercase()
            .contains("text/event-stream")
    {
        let bytes = resp.bytes().await.unwrap_or_default();
        if status.is_success() {
            if let Ok(val) = serde_json::from_slice::<Value>(&bytes) {
                if let Some(stats) = val.get("usage").and_then(parse_usage_value) {
                    let _ = usage_tx.send(ProxyUsageEvent {
                        model,
                        prompt_tokens: stats.prompt,
                        completion_tokens: stats.completion,
                        cached_tokens: stats.cached,
                    });
                }
            }
        }
        return write_raw_response(writer, status.as_u16(), &content_type, &bytes).await;
    }

    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
    writer.write_all(head.as_bytes()).await?;
    writer.flush().await?;

    let mut stream = resp.bytes_stream();
    let mut line_buf = Vec::new();
    while let Some(item) = tokio::time::timeout(UPSTREAM_TIMEOUT, stream.next())
        .await
        .ok()
        .flatten()
    {
        let chunk = match item {
            Ok(bytes) => bytes,
            Err(_) => break,
        };
        line_buf.extend_from_slice(&chunk);
        while let Some(pos) = line_buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = line_buf.drain(..=pos).collect();
            let out_bytes =
                process_sse_line(&line, &model, config.mirror_reasoning_content, usage_tx);
            write_chunk(writer, &out_bytes).await?;
        }
        writer.flush().await?;
    }
    if !line_buf.is_empty() {
        let out_bytes =
            process_sse_line(&line_buf, &model, config.mirror_reasoning_content, usage_tx);
        write_chunk(writer, &out_bytes).await?;
    }
    writer.write_all(b"0\r\n\r\n").await?;
    writer.flush().await
}

fn process_sse_line(
    raw_line: &[u8],
    model: &str,
    mirror_reasoning: bool,
    usage_tx: &UnboundedSender<ProxyUsageEvent>,
) -> Vec<u8> {
    let text = String::from_utf8_lossy(raw_line);
    let Some(data) = parse_sse_data(&text) else {
        return raw_line.to_vec();
    };
    let Ok(mut val) = serde_json::from_str::<Value>(data) else {
        return raw_line.to_vec();
    };
    if let Some(stats) = val.get("usage").and_then(parse_usage_value) {
        let _ = usage_tx.send(ProxyUsageEvent {
            model: model.to_string(),
            prompt_tokens: stats.prompt,
            completion_tokens: stats.completion,
            cached_tokens: stats.cached,
        });
    }
    if mirror_reasoning && mirror_reasoning_field(&mut val) {
        if let Ok(encoded) = serde_json::to_string(&val) {
            let suffix = if raw_line.ends_with(b"\r\n") {
                "\r\n"
            } else if raw_line.ends_with(b"\n") {
                "\n"
            } else {
                ""
            };
            return format!("data: {encoded}{suffix}").into_bytes();
        }
    }
    raw_line.to_vec()
}

fn mirror_reasoning_field(val: &mut Value) -> bool {
    let Some(choices) = val.get_mut("choices").and_then(Value::as_array_mut) else {
        return false;
    };
    let mut changed = false;
    for choice in choices {
        let Some(delta) = choice.get_mut("delta") else {
            continue;
        };
        let reasoning = parse_reasoning_delta(delta).map(str::to_string);
        if let (Some(text), Some(obj)) = (reasoning, delta.as_object_mut()) {
            if !obj.contains_key("reasoning_content") {
                obj.insert("reasoning_content".to_string(), Value::String(text));
                changed = true;
            }
        }
    }
    changed
}

async fn write_chunk<W: AsyncWriteExt + Unpin>(
    writer: &mut W,
    bytes: &[u8],
) -> std::io::Result<()> {
    if bytes.is_empty() {
        return Ok(());
    }
    let header = format!("{:x}\r\n", bytes.len());
    writer.write_all(header.as_bytes()).await?;
    writer.write_all(bytes).await?;
    writer.write_all(b"\r\n").await
}

fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        413 => "Payload Too Large",
        502 => "Bad Gateway",
        504 => "Gateway Timeout",
        _ => "Error",
    }
}

async fn write_raw_response<W: AsyncWriteExt + Unpin>(
    writer: &mut W,
    status: u16,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        reason_phrase(status),
        body.len()
    );
    writer.write_all(head.as_bytes()).await?;
    writer.write_all(body).await?;
    writer.flush().await
}

async fn write_json_error<W: AsyncWriteExt + Unpin>(
    writer: &mut W,
    status: u16,
    message: &str,
) -> std::io::Result<()> {
    let body = serde_json::to_vec(&json!({ "error": { "message": message } })).unwrap_or_default();
    write_raw_response(writer, status, "application/json", &body).await
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::sync::{mpsc::unbounded_channel, Mutex};

    use super::*;

    struct CapturedRequest {
        path: String,
        auth: Option<String>,
        body: Value,
    }

    async fn spawn_mock_fortytwo(
        sse_chunks: Vec<String>,
        json_reply: Option<Value>,
    ) -> (String, Arc<Mutex<Vec<CapturedRequest>>>) {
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
                let chunks = sse_chunks.clone();
                let json_body = json_reply.clone();
                tokio::spawn(async move {
                    let (r, mut w) = stream.into_split();
                    let mut reader = BufReader::new(r);
                    let Ok(Some(req)) = read_request(&mut reader).await else {
                        return;
                    };
                    let auth = req.headers.get("authorization").cloned();
                    let parsed = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
                    captured_conn.lock().await.push(CapturedRequest {
                        path: req.path.clone(),
                        auth,
                        body: parsed,
                    });
                    if req.path == "/v1/models" {
                        let body = br#"{"data":[{"id":"qwen/qwen3.8-27b"}]}"#;
                        let _ = write_raw_response(&mut w, 200, "application/json", body).await;
                        return;
                    }
                    if let Some(body) = json_body {
                        let raw = serde_json::to_vec(&body).unwrap();
                        let _ = write_raw_response(&mut w, 200, "application/json", &raw).await;
                        return;
                    }
                    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
                    let _ = w.write_all(head.as_bytes()).await;
                    for chunk in chunks {
                        let _ = w.write_all(chunk.as_bytes()).await;
                        let _ = w.flush().await;
                    }
                });
            }
        });

        (format!("http://127.0.0.1:{port}/v1"), captured)
    }

    #[tokio::test]
    async fn rejects_missing_or_invalid_local_bearer_token() {
        let (upstream, captured) = spawn_mock_fortytwo(Vec::new(), None).await;
        let (tx, _rx) = unbounded_channel();
        let mut handle = spawn(
            ProxyConfig {
                upstream_endpoint: upstream,
                upstream_api_key: "secret-upstream-key".to_string(),
                local_token: "local-secret".to_string(),
                mirror_reasoning_content: true,
            },
            tx,
        )
        .await
        .unwrap();

        let client = reqwest::Client::new();
        let resp = client
            .get(format!("{}/models", handle.base_url()))
            .bearer_auth("wrong-token")
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 401);
        assert!(captured.lock().await.is_empty());
        handle.stop();
    }

    #[tokio::test]
    async fn normalizes_request_injects_key_mirrors_reasoning_and_emits_usage() {
        let chunks = vec![
            "data: {\"choices\":[{\"delta\":{\"reasoning\":\"step 1\"}}]}\n\n".to_string(),
            "data: {\"choices\":[{\"delta\":{\"content\":\"done\"}}]}\n\n".to_string(),
            "data: {\"usage\":{\"prompt_tokens\":120,\"completion_tokens\":30,\"prompt_tokens_details\":{\"cached_tokens\":80}}}\n\n".to_string(),
            "data: [DONE]\n\n".to_string(),
        ];
        let (upstream, captured) = spawn_mock_fortytwo(chunks, None).await;
        let (tx, mut rx) = unbounded_channel();
        let mut handle = spawn(
            ProxyConfig {
                upstream_endpoint: upstream,
                upstream_api_key: "ft-real-key-should-stay-hidden".to_string(),
                local_token: "local-tok".to_string(),
                mirror_reasoning_content: true,
            },
            tx,
        )
        .await
        .unwrap();

        let client = reqwest::Client::new();
        let models_resp = client
            .get(format!("{}/models", handle.base_url()))
            .bearer_auth("local-tok")
            .send()
            .await
            .unwrap();
        assert_eq!(models_resp.status(), 200);
        assert!(models_resp
            .text()
            .await
            .unwrap()
            .contains("qwen/qwen3.8-27b"));

        let prefix_msgs = json!([
            { "role": "system", "content": "sys" },
            { "role": "user", "content": "keep prefix intact" }
        ]);
        let resp = client
            .post(format!("{}/chat/completions", handle.base_url()))
            .bearer_auth("local-tok")
            .json(&json!({
                "model": "qwen/qwen3.8-27b",
                "reasoning": { "effort": "high" },
                "temperature": null,
                "stream": true,
                "messages": prefix_msgs.clone()
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let sse_text = resp.text().await.unwrap();
        assert!(sse_text.contains("\"reasoning_content\":\"step 1\""));
        assert!(sse_text.contains("\"content\":\"done\""));

        let usage = rx.recv().await.expect("usage event");
        assert_eq!(usage.model, "qwen/qwen3.8-27b");
        assert_eq!(usage.prompt_tokens, 120);
        assert_eq!(usage.completion_tokens, 30);
        assert_eq!(usage.cached_tokens, Some(80));

        let reqs = captured.lock().await;
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].path, "/v1/models");
        assert_eq!(reqs[1].path, "/v1/chat/completions");
        assert_eq!(
            reqs[1].auth.as_deref(),
            Some("Bearer ft-real-key-should-stay-hidden")
        );
        assert_eq!(reqs[1].body.get("reasoning"), None);
        assert_eq!(reqs[1].body.get("reasoning_effort"), Some(&json!("high")));
        assert_eq!(reqs[1].body.get("temperature"), None);
        assert_eq!(reqs[1].body.get("messages"), Some(&prefix_msgs));
        handle.stop();
    }

    #[tokio::test]
    async fn non_streaming_json_completion_emits_usage() {
        let json_reply = json!({
            "id": "chatcmpl-1",
            "choices": [{ "message": { "role": "assistant", "content": "ok" } }],
            "usage": { "prompt_tokens": 25, "completion_tokens": 5, "cached_tokens": 10 }
        });
        let (upstream, _) = spawn_mock_fortytwo(Vec::new(), Some(json_reply)).await;
        let (tx, mut rx) = unbounded_channel();
        let mut handle = spawn(
            ProxyConfig {
                upstream_endpoint: upstream,
                upstream_api_key: "real-key".to_string(),
                local_token: "local-tok".to_string(),
                mirror_reasoning_content: false,
            },
            tx,
        )
        .await
        .unwrap();

        let resp = reqwest::Client::new()
            .post(format!("{}/chat/completions", handle.base_url()))
            .bearer_auth("local-tok")
            .json(&json!({ "model": "deepseek/deepseek-v4.1-flash-1017", "messages": [] }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let usage = rx.recv().await.expect("usage event");
        assert_eq!(usage.prompt_tokens, 25);
        assert_eq!(usage.completion_tokens, 5);
        assert_eq!(usage.cached_tokens, Some(10));
        handle.stop();
    }

    #[tokio::test]
    async fn reads_chunked_request_body_properly() {
        let json_reply = json!({
            "choices": [{ "message": { "role": "assistant", "content": "chunked ok" } }],
            "usage": { "prompt_tokens": 5, "completion_tokens": 2 }
        });
        let (upstream, _) = spawn_mock_fortytwo(Vec::new(), Some(json_reply)).await;
        let (tx, mut rx) = unbounded_channel();
        let mut handle = spawn(
            ProxyConfig {
                upstream_endpoint: upstream,
                upstream_api_key: "real-key".to_string(),
                local_token: "tok".to_string(),
                mirror_reasoning_content: false,
            },
            tx,
        )
        .await
        .unwrap();

        let mut sock = TcpStream::connect(format!("127.0.0.1:{}", handle.port))
            .await
            .unwrap();
        let payload = br#"{"model":"qwen/qwen3.8-27b","messages":[]}"#;
        let raw_req = format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer tok\r\nTransfer-Encoding: chunked\r\nContent-Type: application/json\r\n\r\n{:x}\r\n{}\r\n0\r\n\r\n",
            payload.len(),
            std::str::from_utf8(payload).unwrap()
        );
        sock.write_all(raw_req.as_bytes()).await.unwrap();
        let mut out = String::new();
        sock.read_to_string(&mut out).await.unwrap();
        assert!(out.contains("200 OK"));
        assert!(out.contains("chunked ok"));
        assert_eq!(rx.recv().await.unwrap().prompt_tokens, 5);
        handle.stop();
    }
}
