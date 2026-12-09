// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

#![allow(dead_code, unused_imports)]

pub use std::fs;
pub use std::io::{BufRead, BufReader, Read, Write};
pub use std::path::{Path, PathBuf};
pub use std::process::{Child, Command, Stdio};
pub use std::sync::atomic::{AtomicUsize, Ordering};
pub use std::sync::Arc;
pub use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub use serde_json::{json, Value};
pub use tokio::io::{AsyncReadExt, AsyncWriteExt};
pub use tokio::net::{TcpListener, TcpStream};

pub struct TempDirGuard {
    pub path: PathBuf,
}

impl TempDirGuard {
    pub fn new(prefix: &str) -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("mora_test_{}_{}_{}", prefix, ts, id));
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    pub fn file(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[derive(Clone, Copy)]
pub enum MockMode {
    Normal,
    DelayedParallel,
    RetryThenSucceed,
    AlwaysInvalidSchema,
    AgentApi,
    Decide,
}

pub struct MockServer {
    pub base_url: String,
    pub origin: String,
    pub chat_calls: Arc<AtomicUsize>,
    _thread: Option<std::thread::JoinHandle<()>>,
    shutdown_tx: Option<tokio::sync::oneshot::Sender<()>>,
}

impl Drop for MockServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

impl MockServer {
    pub fn start(mode: MockMode, expected_key: &str) -> Self {
        let (addr_tx, addr_rx) = std::sync::mpsc::channel();
        let (shutdown_tx, mut shutdown_rx) = tokio::sync::oneshot::channel();
        let chat_calls = Arc::new(AtomicUsize::new(0));
        let chat_calls_srv = chat_calls.clone();
        let expected_key = expected_key.to_string();

        let handle = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("mock server runtime");

            rt.block_on(async move {
                let listener = TcpListener::bind("127.0.0.1:0")
                    .await
                    .expect("bind mock listener");
                let addr = listener.local_addr().unwrap();
                addr_tx.send(addr).unwrap();

                loop {
                    tokio::select! {
                        _ = &mut shutdown_rx => {
                            break;
                        }
                        accepted = listener.accept() => {
                            if let Ok((stream, _)) = accepted {
                                let calls = chat_calls_srv.clone();
                                let key = expected_key.clone();
                                tokio::spawn(async move {
                                    handle_conn(stream, mode, calls, key).await;
                                });
                            }
                        }
                    }
                }
            });
        });

        let addr = addr_rx.recv().expect("receive mock addr");
        Self {
            base_url: format!("http://{}/v1", addr),
            origin: format!("http://{}", addr),
            chat_calls,
            _thread: Some(handle),
            shutdown_tx: Some(shutdown_tx),
        }
    }
}

pub async fn read_http_request(stream: &mut TcpStream) -> Option<(String, String, String, String)> {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 2048];
    let header_end;
    loop {
        let n = stream.read(&mut tmp).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
    }

    let headers_raw = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = headers_raw.lines();
    let req_line = lines.next()?;
    let mut parts = req_line.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();

    let mut content_length = 0usize;
    let mut auth_header = String::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().unwrap_or(0);
            } else if k.eq_ignore_ascii_case("authorization") {
                auth_header = v.trim().to_string();
            }
        }
    }

    while buf.len() < header_end + content_length {
        let n = stream.read(&mut tmp).await.ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }

    let body = String::from_utf8_lossy(
        &buf[header_end..(header_end + content_length).min(buf.len())],
    )
    .to_string();
    Some((method, path, auth_header, body))
}

pub async fn send_http_response(stream: &mut TcpStream, status: &str, content_type: &str, body: &str) {
    let resp = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        status,
        content_type,
        body.len(),
        body
    );
    let _ = stream.write_all(resp.as_bytes()).await;
    let _ = stream.shutdown().await;
}

async fn handle_conn(
    mut stream: TcpStream,
    mode: MockMode,
    chat_calls: Arc<AtomicUsize>,
    expected_key: String,
) {
    let Some((method, path, auth, body)) = read_http_request(&mut stream).await else {
        return;
    };

    if path.starts_with("/v1/") && auth != format!("Bearer {}", expected_key) {
        send_http_response(
            &mut stream,
            "401 Unauthorized",
            "application/json",
            &json!({ "error": { "message": "invalid api key" } }).to_string(),
        )
        .await;
        return;
    }

    match (method.as_str(), path.as_str()) {
        ("POST", "/v1/embeddings") => {
            let parsed: Value = serde_json::from_str(&body).unwrap_or(json!({}));
            let inputs = parsed["input"].as_array().cloned().unwrap_or_default();
            let mut data = Vec::with_capacity(inputs.len());
            for (idx, item) in inputs.iter().enumerate() {
                let text = item.as_str().unwrap_or("");
                let mut vec = vec![0.0f32; 1536];
                if text.contains("retur") || text.contains("Retur") {
                    vec[1] = 1.0;
                } else if text.contains("Toko") {
                    vec[0] = 1.0;
                } else {
                    vec[2] = 1.0;
                }
                data.push(json!({
                    "object": "embedding",
                    "index": idx,
                    "embedding": vec
                }));
            }
            let out = json!({
                "object": "list",
                "data": data,
                "model": "text-embedding-3-small"
            });
            send_http_response(&mut stream, "200 OK", "application/json", &out.to_string()).await;
        }
        ("POST", "/v1/chat/completions") => {
            let call_idx = chat_calls.fetch_add(1, Ordering::SeqCst);
            let parsed: Value = serde_json::from_str(&body).unwrap_or(json!({}));
            let content = match mode {
                MockMode::Normal => {
                    let user_msg = parsed["messages"][0]["content"].as_str().unwrap_or("");
                    if parsed.get("response_format").is_some() {
                        if user_msg.contains("Retur maksimal 7 hari") {
                            json!({
                                "text": "Ya, retur maksimal 7 hari sesuai kebijakan toko.",
                                "confidence": 0.96
                            })
                            .to_string()
                        } else {
                            json!({
                                "text": "Informasi tidak ditemukan di konteks.",
                                "confidence": 0.2
                            })
                            .to_string()
                        }
                    } else {
                        format!("echo: {}", user_msg)
                    }
                }
                MockMode::DelayedParallel => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    json!({
                        "id": call_idx as i64,
                        "summary": format!("Ringkasan selesai #{}", call_idx)
                    })
                    .to_string()
                }
                MockMode::RetryThenSucceed => match call_idx {
                    0 => "bukan json".to_string(),
                    1 => json!({ "text": "kurang field confidence" }).to_string(),
                    _ => {
                        let last_msg = parsed["messages"]
                            .as_array()
                            .and_then(|a| a.last())
                            .and_then(|m| m["content"].as_str())
                            .unwrap_or("");
                        assert!(
                            last_msg.contains("Validasi gagal"),
                            "expected validation retry feedback in messages, got: {}",
                            last_msg
                        );
                        json!({
                            "text": "Berhasil setelah retry!",
                            "confidence": 0.91
                        })
                        .to_string()
                    }
                },
                MockMode::AlwaysInvalidSchema => json!({ "salah_field": 123 }).to_string(),
                MockMode::AgentApi => {
                    let user_msg = parsed["messages"][0]["content"].as_str().unwrap_or("");
                    if user_msg.contains("Klasifikasikan") {
                        json!({ "label": "Tech" }).to_string()
                    } else if user_msg.contains("SLEEP_TEST") {
                        tokio::time::sleep(Duration::from_millis(180)).await;
                        json!({ "text": "Selesai lambat", "confidence": 0.9 }).to_string()
                    } else {
                        json!({ "text": "Pontianak", "confidence": 0.99 }).to_string()
                    }
                }
                MockMode::Decide => {
                    let schema_name = parsed["response_format"]["json_schema"]["name"]
                        .as_str()
                        .unwrap_or("");
                    let user_msg = parsed["messages"]
                        .as_array()
                        .and_then(|m| m.first())
                        .and_then(|m| m["content"].as_str())
                        .unwrap_or("");
                    if schema_name.ends_with("_batch") {
                        json!({
                            "decisions": [
                                { "choice": "Positive", "confidence": 0.8 },
                                { "choice": "Negative", "confidence": 0.7 }
                            ]
                        })
                        .to_string()
                    } else if schema_name == "BoolDecision" {
                        json!({ "value": true, "confidence": 0.75 }).to_string()
                    } else if user_msg.contains("bagus") {
                        json!({ "choice": "Positive", "confidence": 0.8 }).to_string()
                    } else {
                        json!({ "choice": "Neutral", "confidence": 0.5 }).to_string()
                    }
                }
            };

            let out = json!({
                "id": "chatcmpl-mock",
                "object": "chat.completion",
                "choices": [{
                    "index": 0,
                    "message": { "role": "assistant", "content": content },
                    "finish_reason": "stop"
                }]
            });
            send_http_response(&mut stream, "200 OK", "application/json", &out.to_string()).await;
        }
        ("GET", "/api/text") => {
            send_http_response(&mut stream, "200 OK", "text/plain", "halo dari mora mock").await;
        }
        ("POST", "/api/echo") => {
            send_http_response(
                &mut stream,
                "200 OK",
                "text/plain",
                &format!("posted:{}", body),
            )
            .await;
        }
        ("GET", "/api/schema") => {
            send_http_response(
                &mut stream,
                "200 OK",
                "application/json",
                &json!({ "text": "dari http", "confidence": 0.75 }).to_string(),
            )
            .await;
        }
        ("GET", "/api/fail") => {
            send_http_response(&mut stream, "500 Internal Server Error", "text/plain", "boom").await;
        }
        _ => {
            send_http_response(&mut stream, "404 Not Found", "text/plain", "not found").await;
        }
    }
}

pub fn mora_bin() -> &'static str {
    env!("CARGO_BIN_EXE_mora")
}

pub fn mora_rt_bin() -> &'static str {
    env!("CARGO_BIN_EXE_mora-rt")
}

pub fn repo_path(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)
}


pub struct ChildGuard(pub Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

pub fn wait_for_port(port: u16) {
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("server did not listen on port {} in time", port);
}

pub fn send_sync_http(port: u16, method: &str, path: &str, body: Option<&str>) -> (u16, String) {
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let payload = body.unwrap_or("");
    let req = if body.is_some() {
        format!(
            "{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            method,
            path,
            port,
            payload.len(),
            payload
        )
    } else {
        format!(
            "{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
            method, path, port
        )
    };
    stream.write_all(req.as_bytes()).unwrap();
    let mut raw = String::new();
    stream.read_to_string(&mut raw).unwrap();
    let (head, resp_body) = raw.split_once("\r\n\r\n").expect("valid http response");
    let status_line = head.lines().next().unwrap();
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    (status, resp_body.to_string())
}


pub fn parse_prefixed_f32(stdout: &str, prefix: &str) -> f32 {
    let line = stdout
        .lines()
        .find(|l| l.starts_with(prefix))
        .unwrap_or_else(|| panic!("missing prefix '{}' in stdout:\n{}", prefix, stdout));
    line[prefix.len()..]
        .trim()
        .parse::<f32>()
        .unwrap_or_else(|e| panic!("failed parsing float for '{}': {:?} ({})", prefix, e, line))
}

pub fn parse_tensor_preview_vals(stdout: &str) -> Vec<f32> {
    let line = stdout
        .lines()
        .find(|l| l.starts_with("f32["))
        .unwrap_or_else(|| panic!("missing f32 tensor line in stdout:\n{}", stdout));
    let start = line.find("([").expect("tensor preview start") + 2;
    let end = line[start..].find("])").expect("tensor preview end") + start;
    line[start..end]
        .split(',')
        .map(|s| s.trim().parse::<f32>().expect("tensor elem float"))
        .collect()
}

