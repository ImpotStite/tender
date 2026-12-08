use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use serde_json::{json, Value};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::oneshot;

use crate::api::{
    normalize_chat_request_body, parse_reasoning_delta, parse_sse_data, parse_usage_value,
    UsageStats,
};
pub use crate::harness::types::{ProxyConfig, ProxyHandle, ProxyUsageEvent};

const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;
const MAX_HEADER_LINES: usize = 128;
const UPSTREAM_CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(300);

#[cfg(test)]
struct HttpRequest {
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

/// Spawns the local loopback normalizing HTTP proxy between OpenCode and Fortytwo.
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
    let connections: Arc<Mutex<Vec<tokio::task::JoinHandle<()>>>> =
        Arc::new(Mutex::new(Vec::new()));
    let connections_bg = Arc::clone(&connections);

    let task = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut shutdown_rx => break,
                accepted = listener.accept() => {
                    let (stream, _) = match accepted {
                        Ok(pair) => pair,
                        Err(_) => {
                            tokio::time::sleep(Duration::from_millis(25)).await;
                            continue;
                        }
                    };
                    let cfg = config.clone();
                    let client = http.clone();
                    let tx = usage_tx.clone();
                    let handle = tokio::spawn(async move {
                        let _ = handle_connection(stream, cfg, client, tx).await;
                    });
                    let mut guard = connections_bg
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner());
                    guard.retain(|task| !task.is_finished());
                    guard.push(handle);
                }
            }
        }
    });

    Ok(ProxyHandle::new(
        port,
        local_token,
        shutdown_tx,
        task,
        connections,
    ))
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let max = a.len().max(b.len());
    let mut diff = a.len() ^ b.len();
    for i in 0..max {
        let x = *a.get(i).unwrap_or(&0);
        let y = *b.get(i).unwrap_or(&0);
        diff |= usize::from(x ^ y);
    }
    diff == 0
}

fn authorized_bearer(headers: &HashMap<String, String>, expected_token: &str) -> bool {
    let Some(header) = headers.get("authorization") else {
        return false;
    };
    let Some((scheme, token)) = header.split_once(' ') else {
        return false;
    };
    scheme.eq_ignore_ascii_case("bearer")
        && constant_time_eq(token.as_bytes(), expected_token.as_bytes())
}

async fn handle_connection(
    stream: TcpStream,
    config: ProxyConfig,
    client: reqwest::Client,
    usage_tx: UnboundedSender<ProxyUsageEvent>,
) -> std::io::Result<()> {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let Some((method, path, headers)) = (match read_request_head(&mut reader).await {
        Ok(val) => val,
        Err((code, msg)) => return write_json_error(&mut write_half, code, &msg).await,
    }) else {
        return Ok(());
    };

    if !authorized_bearer(&headers, &config.local_token) {
        return write_json_error(&mut write_half, 401, "Unauthorized").await;
    }

    if headers
        .get("expect")
        .is_some_and(|v| v.to_ascii_lowercase().contains("100-continue"))
    {
        write_half
            .write_all(b"HTTP/1.1 100 Continue\r\n\r\n")
            .await?;
        write_half.flush().await?;
    }

    let body = match read_request_body(&mut reader, &headers).await {
        Ok(b) => b,
        Err((code, msg)) => return write_json_error(&mut write_half, code, &msg).await,
    };

    let clean_path = path.split('?').next().unwrap_or(&path);
    match (method.as_str(), clean_path) {
        ("GET", "/v1/models" | "/models") => {
            forward_models(&mut write_half, &config, &client).await
        }
        ("POST", "/v1/chat/completions" | "/chat/completions") => {
            forward_chat(&mut write_half, &config, &client, &body, &usage_tx).await
        }
        _ => write_json_error(&mut write_half, 404, "Not found").await,
    }
}

async fn read_request_head<R: AsyncBufRead + Unpin>(
    reader: &mut R,
) -> Result<Option<(String, String, HashMap<String, String>)>, (u16, String)> {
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
    let mut finished_headers = false;
    for _ in 0..MAX_HEADER_LINES {
        let mut line = String::new();
        let n = reader
            .read_line(&mut line)
            .await
            .map_err(|err| (400, format!("Failed to read header: {err}")))?;
        if n == 0 {
            finished_headers = true;
            break;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            finished_headers = true;
            break;
        }
        if let Some((name, value)) = trimmed.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    if !finished_headers {
        return Err((431, "Too many request headers".to_string()));
    }

    Ok(Some((method, path, headers)))
}

async fn read_request_body<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    headers: &HashMap<String, String>,
) -> Result<Vec<u8>, (u16, String)> {
    let is_chunked = headers
        .get("transfer-encoding")
        .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
    if is_chunked {
        read_chunked_body(reader).await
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
        Ok(buf)
    } else {
        Ok(Vec::new())
    }
}

#[cfg(test)]
async fn read_request<R: AsyncBufRead + Unpin>(
    reader: &mut R,
) -> Result<Option<HttpRequest>, (u16, String)> {
    let Some((_method, path, headers)) = read_request_head(reader).await? else {
        return Ok(None);
    };
    let body = read_request_body(reader, &headers).await?;
    Ok(Some(HttpRequest {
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
    let retry_after = resp
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let body = match tokio::time::timeout(UPSTREAM_TIMEOUT, resp.bytes()).await {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(err)) => {
            return write_json_error(writer, 502, &format!("Upstream response read error: {err}"))
                .await;
        }
        Err(_) => return write_json_error(writer, 504, "Upstream timed out reading models").await,
    };
    write_raw_response_with_headers(writer, status, &content_type, &body, retry_after.as_deref())
        .await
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
    let is_stream = body.get("stream").and_then(Value::as_bool) == Some(true);
    normalize_chat_request_body(&mut body);

    let endpoint = config.upstream_endpoint.trim_end_matches('/');
    let url = format!("{endpoint}/chat/completions");
    let mut req_builder = client.post(&url).bearer_auth(&config.upstream_api_key);
    if is_stream {
        req_builder = req_builder.header("Accept", "text/event-stream");
    }
    let resp = match tokio::time::timeout(UPSTREAM_TIMEOUT, req_builder.json(&body).send()).await {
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
    let retry_after = resp
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    if !status.is_success()
        || !content_type
            .to_ascii_lowercase()
            .contains("text/event-stream")
    {
        let bytes = match tokio::time::timeout(UPSTREAM_TIMEOUT, resp.bytes()).await {
            Ok(Ok(bytes)) => bytes,
            Ok(Err(err)) => {
                return write_json_error(
                    writer,
                    502,
                    &format!("Upstream response read error: {err}"),
                )
                .await;
            }
            Err(_) => {
                return write_json_error(writer, 504, "Upstream timed out reading response").await;
            }
        };
        if status.is_success() {
            if let Ok(val) = serde_json::from_slice::<Value>(&bytes) {
                if let Some(stats) = val.get("usage").and_then(parse_usage_value) {
                    let _ = usage_tx.send(ProxyUsageEvent {
                        model,
                        prompt_tokens: stats.prompt,
                        completion_tokens: stats.completion,
                        cached_tokens: stats.cached,
                        request_id: None,
                    });
                }
            }
        }
        return write_raw_response_with_headers(
            writer,
            status.as_u16(),
            &content_type,
            &bytes,
            retry_after.as_deref(),
        )
        .await;
    }

    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
    writer.write_all(head.as_bytes()).await?;
    writer.flush().await?;

    let mut last_usage: Option<UsageStats> = None;
    let mut stream = resp.bytes_stream();
    let mut line_buf = Vec::new();
    loop {
        match tokio::time::timeout(UPSTREAM_TIMEOUT, stream.next()).await {
            Ok(Some(Ok(bytes))) => {
                line_buf.extend_from_slice(&bytes);
                while let Some(pos) = line_buf.iter().position(|b| *b == b'\n') {
                    let line: Vec<u8> = line_buf.drain(..=pos).collect();
                    let out_bytes =
                        process_sse_line(&line, config.mirror_reasoning_content, &mut last_usage);
                    write_chunk(writer, &out_bytes).await?;
                }
                writer.flush().await?;
            }
            Ok(Some(Err(err))) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    format!("Upstream SSE read error: {err}"),
                ));
            }
            Err(_) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "Upstream SSE stream timed out",
                ));
            }
            Ok(None) => break,
        }
    }
    if !line_buf.is_empty() {
        let out_bytes =
            process_sse_line(&line_buf, config.mirror_reasoning_content, &mut last_usage);
        write_chunk(writer, &out_bytes).await?;
    }
    if let Some(stats) = last_usage {
        let _ = usage_tx.send(ProxyUsageEvent {
            model,
            prompt_tokens: stats.prompt,
            completion_tokens: stats.completion,
            cached_tokens: stats.cached,
            request_id: None,
        });
    }
    writer.write_all(b"0\r\n\r\n").await?;
    writer.flush().await
}

fn process_sse_line(
    raw_line: &[u8],
    mirror_reasoning: bool,
    last_usage: &mut Option<UsageStats>,
) -> Vec<u8> {
    let text = String::from_utf8_lossy(raw_line);
    let Some(data) = parse_sse_data(&text) else {
        return raw_line.to_vec();
    };
    let Ok(mut val) = serde_json::from_str::<Value>(data) else {
        return raw_line.to_vec();
    };
    if let Some(stats) = val.get("usage").and_then(parse_usage_value) {
        *last_usage = Some(stats);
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
            if obj
                .get("reasoning_content")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
            {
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
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "Error",
    }
}

#[cfg(test)]
async fn write_raw_response<W: AsyncWriteExt + Unpin>(
    writer: &mut W,
    status: u16,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    write_raw_response_with_headers(writer, status, content_type, body, None).await
}

async fn write_raw_response_with_headers<W: AsyncWriteExt + Unpin>(
    writer: &mut W,
    status: u16,
    content_type: &str,
    body: &[u8],
    retry_after: Option<&str>,
) -> std::io::Result<()> {
    let retry_line = retry_after
        .filter(|v| !v.is_empty() && !v.contains(['\r', '\n']))
        .map(|v| format!("Retry-After: {v}\r\n"))
        .unwrap_or_default();
    let head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n{retry_line}Connection: close\r\n\r\n",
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
    write_raw_response_with_headers(writer, status, "application/json", &body, None).await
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

    #[tokio::test]
    async fn interrupted_sse_omits_terminating_chunk_and_dedups_usage() {
        let chunks = vec![
            "data: {\"choices\":[{\"delta\":{\"reasoning\":\"first\",\"reasoning_content\":null}}]}\n\n".to_string(),
            "data: {\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":2}}\n\n".to_string(),
            "data: {\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":9}}\n\n".to_string(),
            "data: [DONE]\n\n".to_string(),
        ];
        let (upstream, _) = spawn_mock_fortytwo(chunks, None).await;
        let (tx, mut rx) = unbounded_channel();
        let mut handle = spawn(
            ProxyConfig {
                upstream_endpoint: upstream,
                upstream_api_key: "real-key".to_string(),
                local_token: "tok".to_string(),
                mirror_reasoning_content: true,
            },
            tx,
        )
        .await
        .unwrap();

        let resp = reqwest::Client::new()
            .post(format!("{}/chat/completions", handle.base_url()))
            .bearer_auth("tok")
            .json(&json!({ "model": "qwen/qwen3.8-27b", "stream": true, "messages": [] }))
            .send()
            .await
            .unwrap();
        let sse = resp.text().await.unwrap();
        assert!(sse.contains("\"reasoning_content\":\"first\""));
        let usage = rx.recv().await.expect("final usage");
        assert_eq!(usage.completion_tokens, 9);
        assert!(
            rx.try_recv().is_err(),
            "expected single usage emission per stream"
        );
        handle.stop();

        let listener2 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port2 = listener2.local_addr().unwrap().port();
        tokio::spawn(async move {
            let Ok((stream, _)) = listener2.accept().await else {
                return;
            };
            let (r, mut w) = stream.into_split();
            let mut reader = BufReader::new(r);
            let _ = read_request(&mut reader).await;
            let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n";
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{}\r\n",
                sse.len(),
                sse
            );
            let _ = w.write_all(head.as_bytes()).await;
            let _ = w.flush().await;
            // Drop socket abruptly without writing `0\r\n\r\n` terminating chunk.
        });
        let (tx2, _rx2) = unbounded_channel();
        let mut handle2 = spawn(
            ProxyConfig {
                upstream_endpoint: format!("http://127.0.0.1:{port2}/v1"),
                upstream_api_key: "real-key".to_string(),
                local_token: "tok".to_string(),
                mirror_reasoning_content: false,
            },
            tx2,
        )
        .await
        .unwrap();

        let mut sock = TcpStream::connect(format!("127.0.0.1:{}", handle2.port))
            .await
            .unwrap();
        let payload = br#"{"model":"qwen/qwen3.8-27b","stream":true,"messages":[]}"#;
        let req = format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer tok\r\nExpect: 100-continue\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            payload.len(),
            std::str::from_utf8(payload).unwrap()
        );
        sock.write_all(req.as_bytes()).await.unwrap();
        let mut raw = String::new();
        let _ = sock.read_to_string(&mut raw).await;
        assert!(raw.contains("HTTP/1.1 100 Continue"));
        assert!(raw.contains("200 OK"));
        assert!(raw.contains("partial"));
        assert!(!raw.contains("\r\n0\r\n\r\n"));
        handle2.stop();
    }

    #[test]
    fn mirror_reasoning_field_overwrites_null_and_empty_string() {
        let mut v_null = json!({
            "choices": [{ "delta": { "reasoning": "abc", "reasoning_content": null } }]
        });
        assert!(mirror_reasoning_field(&mut v_null));
        assert_eq!(v_null["choices"][0]["delta"]["reasoning_content"], "abc");

        let mut v_empty = json!({
            "choices": [{ "delta": { "reasoning": "xyz", "reasoning_content": "" } }]
        });
        assert!(mirror_reasoning_field(&mut v_empty));
        assert_eq!(v_empty["choices"][0]["delta"]["reasoning_content"], "xyz");
    }
}
