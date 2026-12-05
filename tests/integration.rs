// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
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

    fn file(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[derive(Clone, Copy)]
enum MockMode {
    Normal,
    DelayedParallel,
    RetryThenSucceed,
    AlwaysInvalidSchema,
    AgentApi,
}

struct MockServer {
    base_url: String,
    origin: String,
    chat_calls: Arc<AtomicUsize>,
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
    fn start(mode: MockMode, expected_key: &str) -> Self {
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

async fn read_http_request(stream: &mut TcpStream) -> Option<(String, String, String, String)> {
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

async fn send_http_response(stream: &mut TcpStream, status: &str, content_type: &str, body: &str) {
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

fn mora_bin() -> &'static str {
    env!("CARGO_BIN_EXE_mora")
}

fn mora_rt_bin() -> &'static str {
    env!("CARGO_BIN_EXE_mora-rt")
}

fn repo_path(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)
}

#[test]
fn demo2_linear_relu_check_run_build_and_shape_error_demo() {
    let dir = TempDirGuard::new("demo2");
    let ok_file = repo_path("examples/linear_relu.mr");
    let bad_file = repo_path("examples/shape_error_demo.mr");

    // 1. Check linear_relu.mr passes
    let chk_ok = Command::new(mora_bin())
        .arg("check")
        .arg(&ok_file)
        .output()
        .unwrap();
    assert!(chk_ok.status.success(), "linear_relu check should pass");

    // 2. Run linear_relu.mr prints [4, 256]
    let run_ok = Command::new(mora_bin())
        .arg("run")
        .arg(&ok_file)
        .output()
        .unwrap();
    assert!(run_ok.status.success());
    assert_eq!(String::from_utf8_lossy(&run_ok.stdout).trim(), "[4, 256]");

    // 3. Build standalone binary and run it directly
    let out_bin = dir.file("linear_relu_app");
    let bld = Command::new(mora_bin())
        .arg("build")
        .arg(&ok_file)
        .arg("-o")
        .arg(&out_bin)
        .output()
        .unwrap();
    assert!(bld.status.success(), "mora build should succeed");

    let standalone = Command::new(&out_bin).output().unwrap();
    assert!(standalone.status.success());
    assert_eq!(
        String::from_utf8_lossy(&standalone.stdout).trim(),
        "[4, 256]"
    );

    // 4. shape_error_demo.mr fails check with clear human + json output
    let chk_bad = Command::new(mora_bin())
        .arg("check")
        .arg(&bad_file)
        .output()
        .unwrap();
    assert!(!chk_bad.status.success());
    let stderr_h = String::from_utf8_lossy(&chk_bad.stderr);
    assert!(stderr_h.contains("E0301"));
    assert!(stderr_h.contains(":15:39"));
    assert!(stderr_h.contains("help:"));

    let chk_bad_json = Command::new(mora_bin())
        .arg("check")
        .arg(&bad_file)
        .arg("--json")
        .output()
        .unwrap();
    assert!(!chk_bad_json.status.success());
    let json_line = String::from_utf8_lossy(&chk_bad_json.stderr);
    let parsed: Value = serde_json::from_str(json_line.trim()).expect("valid diagnostic json");
    assert_eq!(parsed["code"], "E0301");
    assert_eq!(parsed["line"], 15);
    assert_eq!(parsed["col"], 39);
    assert!(parsed["help"].as_str().is_some());
}

#[test]
fn demo1_mini_rag_run_trace_redaction_and_standalone_binary() {
    let secret_key = "sk-super-secret-do-not-leak-999";
    let srv = MockServer::start(MockMode::Normal, secret_key);
    let dir = TempDirGuard::new("demo1");
    let rag_file = repo_path("examples/mini_rag.mr");

    // 1. Run with --trace and verify answer + redacted secret
    let run_out = Command::new(mora_bin())
        .arg("run")
        .arg(&rag_file)
        .arg("--trace")
        .env("MORA_LLM_BASE_URL", &srv.base_url)
        .env("MORA_LLM_API_KEY", secret_key)
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "mini_rag failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    let stdout = String::from_utf8_lossy(&run_out.stdout);
    let stderr = String::from_utf8_lossy(&run_out.stderr);
    assert!(
        stdout.contains("retur maksimal 7 hari"),
        "expected answer from matched doc, got stdout: {}",
        stdout
    );
    assert!(stderr.contains("[trace]"), "expected --trace logs on stderr");
    assert!(
        stderr.contains("Authorization: Bearer ***"),
        "expected redacted Bearer header"
    );
    assert!(
        !stderr.contains(secret_key) && !stdout.contains(secret_key),
        "secret API key must NEVER appear in trace or stdout!"
    );

    // 2. Build standalone binary and execute it directly
    let rag_bin = dir.file("mini_rag_app");
    let bld = Command::new(mora_bin())
        .arg("build")
        .arg(&rag_file)
        .arg("-o")
        .arg(&rag_bin)
        .output()
        .unwrap();
    assert!(bld.status.success());

    let bin_out = Command::new(&rag_bin)
        .env("MORA_LLM_BASE_URL", &srv.base_url)
        .env("MORA_LLM_API_KEY", secret_key)
        .output()
        .unwrap();
    assert!(bin_out.status.success());
    assert!(String::from_utf8_lossy(&bin_out.stdout).contains("retur maksimal 7 hari"));
}

#[test]
fn demo3_parallel_agents_50_spawn_concurrency_and_build() {
    let secret_key = "sk-parallel-test";
    let srv = MockServer::start(MockMode::DelayedParallel, secret_key);
    let dir = TempDirGuard::new("demo3");
    let par_file = repo_path("examples/parallel_agents.mr");

    let start = Instant::now();
    let run_out = Command::new(mora_bin())
        .arg("run")
        .arg(&par_file)
        .env("MORA_LLM_BASE_URL", &srv.base_url)
        .env("MORA_LLM_API_KEY", secret_key)
        .output()
        .unwrap();
    let elapsed = start.elapsed();

    assert!(
        run_out.status.success(),
        "parallel_agents failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run_out.stdout).trim(),
        "completed=50"
    );
    assert_eq!(srv.chat_calls.load(Ordering::SeqCst), 50);
    // 50 requests each sleeping 50ms would take >= 2500ms sequentially; concurrent LocalSet must finish far faster.
    assert!(
        elapsed < Duration::from_millis(1800),
        "50 spawned requests took {:?}, expected concurrent execution < 1.8s",
        elapsed
    );

    let par_bin = dir.file("parallel_agents_app");
    let bld = Command::new(mora_bin())
        .arg("build")
        .arg(&par_file)
        .arg("-o")
        .arg(&par_bin)
        .output()
        .unwrap();
    assert!(bld.status.success());

    let bin_out = Command::new(&par_bin)
        .env("MORA_LLM_BASE_URL", &srv.base_url)
        .env("MORA_LLM_API_KEY", secret_key)
        .output()
        .unwrap();
    assert!(bin_out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&bin_out.stdout).trim(),
        "completed=50"
    );
}

#[test]
fn llm_retry_and_exhaustion_plus_http_and_json_boundaries() {
    let secret_key = "sk-retry-test";
    let dir = TempDirGuard::new("retry_http");

    // 1. Retry twice then succeed
    let srv_retry = MockServer::start(MockMode::RetryThenSucceed, secret_key);
    let retry_mr = dir.file("retry_ok.mr");
    fs::write(
        &retry_mr,
        r#"
schema Answer {
    text: str
    confidence: f32
}
fn main() {
    let a: Answer = llm.ask("jawab", Answer)
    print(a.text + "|" + str(a.confidence))
}
"#,
    )
    .unwrap();
    let out = Command::new(mora_bin())
        .arg("run")
        .arg(&retry_mr)
        .env("MORA_LLM_BASE_URL", &srv_retry.base_url)
        .env("MORA_LLM_API_KEY", secret_key)
        .output()
        .unwrap();
    assert!(out.status.success(), "retry should succeed on 3rd attempt");
    assert_eq!(srv_retry.chat_calls.load(Ordering::SeqCst), 3);
    assert!(String::from_utf8_lossy(&out.stdout).contains("Berhasil setelah retry!"));

    // 2. Retry exhausted -> caught as kind == "llm" + http.get/post/get_json + json.stringify
    let srv_fail = MockServer::start(MockMode::AlwaysInvalidSchema, secret_key);
    let combo_mr = dir.file("combo.mr");
    fs::write(
        &combo_mr,
        format!(
            r#"
schema Answer {{
    text: str
    confidence: f32
}}

fn main() {{
    try {{
        let bad: Answer = llm.ask("jawab", Answer)
        print(bad.text)
    }} catch e {{
        print("llm_err:" + e.kind)
    }}

    let txt = http.get("{origin}/api/text")
    print(txt)

    let echoed = http.post("{origin}/api/echo", "hello")
    print(echoed)

    let ans = http.get_json("{origin}/api/schema", Answer)
    print(ans.text + "|" + json.stringify(ans))

    try {{
        let _ = http.get("{origin}/api/fail")
        print("unreachable")
    }} catch he {{
        print("http_err:" + he.kind)
    }}
}}
"#,
            origin = srv_fail.origin
        ),
    )
    .unwrap();

    let out2 = Command::new(mora_bin())
        .arg("run")
        .arg(&combo_mr)
        .env("MORA_LLM_BASE_URL", &srv_fail.base_url)
        .env("MORA_LLM_API_KEY", secret_key)
        .output()
        .unwrap();
    assert!(
        out2.status.success(),
        "combo failed: {}",
        String::from_utf8_lossy(&out2.stderr)
    );
    assert_eq!(srv_fail.chat_calls.load(Ordering::SeqCst), 3); // 1 initial + 2 retries
    let lines: Vec<String> = String::from_utf8_lossy(&out2.stdout)
        .lines()
        .map(ToString::to_string)
        .collect();
    assert_eq!(lines[0], "llm_err:llm");
    assert_eq!(lines[1], "halo dari mora mock");
    assert_eq!(lines[2], "posted:hello");
    assert!(lines[3].starts_with("dari http|{"));
    assert_eq!(lines[4], "http_err:http");
}

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

fn wait_for_port(port: u16) {
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("server did not listen on port {} in time", port);
}

fn send_sync_http(port: u16, method: &str, path: &str, body: Option<&str>) -> (u16, String) {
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

#[test]
fn p1_while_loop_and_mora_fmt_cli() {
    let dir = TempDirGuard::new("p1_fmt_while");
    let file = dir.file("messy_while.mr");
    fs::write(
        &file,
        "// header comment\nfn main(){\nvar i=0;var total=0\nwhile i<6{\ni=i+1\nif i==2{continue}\nif i==5{break}\ntotal=total+i\n}\nprint(total)\n}\n",
    )
    .unwrap();

    // Verify while/break/continue runs properly: 1 + 3 + 4 = 8
    let run_out = Command::new(mora_bin())
        .arg("run")
        .arg(&file)
        .output()
        .unwrap();
    assert!(run_out.status.success());
    assert_eq!(String::from_utf8_lossy(&run_out.stdout).trim(), "8");

    // Verify fmt --check fails before formatting
    let chk_before = Command::new(mora_bin())
        .arg("fmt")
        .arg("--check")
        .arg(&file)
        .output()
        .unwrap();
    assert!(!chk_before.status.success());

    // Verify fmt --stdout preserves comments and produces canonical output
    let stdout_fmt = Command::new(mora_bin())
        .arg("fmt")
        .arg("--stdout")
        .arg(&file)
        .output()
        .unwrap();
    assert!(stdout_fmt.status.success());
    let formatted = String::from_utf8_lossy(&stdout_fmt.stdout);
    assert!(formatted.starts_with("// header comment\nfn main() {\n"));

    // Format in-place then check passes
    let fmt_inplace = Command::new(mora_bin()).arg("fmt").arg(&file).output().unwrap();
    assert!(fmt_inplace.status.success());
    let chk_after = Command::new(mora_bin())
        .arg("fmt")
        .arg("--check")
        .arg(&file)
        .output()
        .unwrap();
    assert!(chk_after.status.success());

    // Verify all repo examples pass `mora fmt --check`
    for ex in [
        "examples/linear_relu.mr",
        "examples/shape_error_demo.mr",
        "examples/mini_rag.mr",
        "examples/parallel_agents.mr",
        "examples/agent_api.mr",
        "examples/mlp_bench.mr",
        "examples/local_gguf_inference.mr",
        "examples/train_xor.mr",
        "examples/interop_python.mr",
        "examples/native_kernel.mr",
        "examples/checkpoint_gguf.mr",
        "examples/tiny_llm/layers.mr",
        "examples/tiny_llm/main.mr",
        "examples/tests_demo.mr",
        "examples/second_brain_mcp.mr",
        "examples/streaming_agent.mr",
    ] {
        let out = Command::new(mora_bin())
            .arg("fmt")
            .arg("--check")
            .arg(repo_path(ex))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "example {} should pass `mora fmt --check`, stderr: {}",
            ex,
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn p1_http_serve_agent_api_concurrency_and_build() {
    let secret_key = "sk-agent-api-test";
    let srv = MockServer::start(MockMode::AgentApi, secret_key);
    let dir = TempDirGuard::new("p1_agent_api");
    let api_file = repo_path("examples/agent_api.mr");

    let port1 = free_port();
    let _child1 = ChildGuard(
        Command::new(mora_bin())
            .arg("run")
            .arg(&api_file)
            .env("MORA_ADDR", format!("127.0.0.1:{}", port1))
            .env("MORA_LLM_BASE_URL", &srv.base_url)
            .env("MORA_LLM_API_KEY", secret_key)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn mora agent_api"),
    );
    wait_for_port(port1);

    let (st_health, body_health) = send_sync_http(port1, "GET", "/health", None);
    assert_eq!(st_health, 200);
    let j_health: Value = serde_json::from_str(&body_health).unwrap();
    assert_eq!(j_health["status"], "ok");
    assert_eq!(j_health["service"], "mora-agent-api");

    let (st_ask, body_ask) = send_sync_http(
        port1,
        "POST",
        "/ask",
        Some(r#"{"question":"Ibu kota Kalbar?"}"#),
    );
    assert_eq!(st_ask, 200);
    let j_ask: Value = serde_json::from_str(&body_ask).unwrap();
    assert_eq!(j_ask["text"], "Pontianak");

    let (st_bad, body_bad) = send_sync_http(port1, "POST", "/ask", Some("{broken"));
    assert_eq!(st_bad, 400);
    let j_bad: Value = serde_json::from_str(&body_bad).unwrap();
    assert_eq!(j_bad["kind"], "json");

    let (st_batch, body_batch) = send_sync_http(
        port1,
        "POST",
        "/batch",
        Some(r#"{"topics":["AI","Rust","Mora"]}"#),
    );
    assert_eq!(st_batch, 200);
    let j_batch: Value = serde_json::from_str(&body_batch).unwrap();
    assert_eq!(j_batch["tags"], json!(["Tech", "Tech", "Tech"]));

    // Non-blocking concurrency check: while /ask sleeps 180ms, /health responds < 80ms
    let slow_handle = std::thread::spawn(move || {
        send_sync_http(port1, "POST", "/ask", Some(r#"{"question":"SLEEP_TEST"}"#))
    });
    std::thread::sleep(Duration::from_millis(20));
    let t_health = Instant::now();
    let (st_fast, _) = send_sync_http(port1, "GET", "/health", None);
    let health_elapsed = t_health.elapsed();
    assert_eq!(st_fast, 200);
    assert!(
        health_elapsed < Duration::from_millis(80),
        "GET /health took {:?} while slow /ask was in-flight; expected non-blocking < 80ms",
        health_elapsed
    );
    let (st_slow, body_slow) = slow_handle.join().unwrap();
    assert_eq!(st_slow, 200);
    assert!(body_slow.contains("Selesai lambat"));

    let (st_404, body_404) = send_sync_http(port1, "GET", "/missing", None);
    assert_eq!(st_404, 404);
    assert_eq!(body_404, "not found");

    drop(_child1);

    // Build standalone binary and verify GET /health + POST /ask
    let api_bin = dir.file("agent_api_app");
    let bld = Command::new(mora_bin())
        .arg("build")
        .arg(&api_file)
        .arg("-o")
        .arg(&api_bin)
        .output()
        .unwrap();
    assert!(bld.status.success());

    let port2 = free_port();
    let _child2 = ChildGuard(
        Command::new(&api_bin)
            .env("MORA_ADDR", format!("127.0.0.1:{}", port2))
            .env("MORA_LLM_BASE_URL", &srv.base_url)
            .env("MORA_LLM_API_KEY", secret_key)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn bundled agent_api"),
    );
    wait_for_port(port2);

    let (st_h2, _) = send_sync_http(port2, "GET", "/health", None);
    assert_eq!(st_h2, 200);
    let (st_a2, body_a2) =
        send_sync_http(port2, "POST", "/ask", Some(r#"{"question":"halo"}"#));
    assert_eq!(st_a2, 200);
    assert!(body_a2.contains("Pontianak"));
}

#[test]
fn p2_ir_arena_and_native_aot_compile_and_run() {
    let dir = TempDirGuard::new("p2_native");
    let lin_file = repo_path("examples/linear_relu.mr");
    let mlp_file = repo_path("examples/mlp_bench.mr");
    let rag_file = repo_path("examples/mini_rag.mr");

    // 1. `mora ir` shows arena lifecycle + return promotion
    let ir_out = Command::new(mora_bin())
        .arg("ir")
        .arg(&mlp_file)
        .output()
        .unwrap();
    assert!(ir_out.status.success());
    let ir_txt = String::from_utf8_lossy(&ir_out.stdout);
    assert!(ir_txt.contains("ARENA_MARK #0 [frame]"));
    assert!(ir_txt.contains("ARENA_MARK #1 [frame]"));
    assert!(ir_txt.contains("PROMOTE_TO_CALLER"));
    assert!(ir_txt.contains("ARENA_RESET #1 [frame]"));
    assert!(ir_txt.contains("ARENA_RESET #0 [frame]"));

    // 2. `--emit-c` generates standalone C99 containing MoraArenaPool
    let c_out_path = dir.file("linear_relu.c");
    let emit_c = Command::new(mora_bin())
        .arg("build")
        .arg(&lin_file)
        .arg("-o")
        .arg(&c_out_path)
        .arg("--emit-c")
        .output()
        .unwrap();
    assert!(emit_c.status.success());
    let c_src = fs::read_to_string(&c_out_path).unwrap();
    assert!(c_src.contains("MoraArenaPool"));
    assert!(c_src.contains("mora_fn_linear_relu"));

    // 3. `--native` compiles `linear_relu.mr` and runs identically to interpreter
    let lin_native = dir.file("linear_relu_native");
    let bld_lin = Command::new(mora_bin())
        .arg("build")
        .arg(&lin_file)
        .arg("-o")
        .arg(&lin_native)
        .arg("--native")
        .output()
        .unwrap();
    assert!(
        bld_lin.status.success(),
        "native build linear_relu failed: {}",
        String::from_utf8_lossy(&bld_lin.stderr)
    );
    let lin_out = Command::new(&lin_native).output().unwrap();
    assert!(lin_out.status.success());
    assert_eq!(String::from_utf8_lossy(&lin_out.stdout).trim(), "[4, 256]");

    // 4. `--native` compiles `mlp_bench.mr` and matches interpreter stdout
    let mlp_interp = Command::new(mora_bin())
        .arg("run")
        .arg(&mlp_file)
        .output()
        .unwrap();
    assert!(mlp_interp.status.success());

    let mlp_native = dir.file("mlp_bench_native");
    let bld_mlp = Command::new(mora_bin())
        .arg("build")
        .arg(&mlp_file)
        .arg("-o")
        .arg(&mlp_native)
        .arg("--native")
        .output()
        .unwrap();
    assert!(
        bld_mlp.status.success(),
        "native build mlp_bench failed: {}",
        String::from_utf8_lossy(&bld_mlp.stderr)
    );
    let mlp_nat_out = Command::new(&mlp_native).output().unwrap();
    assert!(mlp_nat_out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&mlp_nat_out.stdout),
        String::from_utf8_lossy(&mlp_interp.stdout)
    );

    // 5. Unsupported runtime-only program (`mini_rag.mr`) fails `--native` cleanly with E0501
    let rag_native = dir.file("mini_rag_native");
    let bld_rag = Command::new(mora_bin())
        .arg("build")
        .arg(&rag_file)
        .arg("-o")
        .arg(&rag_native)
        .arg("--native")
        .arg("--json")
        .output()
        .unwrap();
    assert!(!bld_rag.status.success());
    let err_txt = String::from_utf8_lossy(&bld_rag.stderr);
    assert!(err_txt.contains("E0501"));
}

#[test]
fn p2_gguf_quantized_local_inference() {
    use mora::gguf::{
        f32_to_bf16, f32_to_f16, quantize_q4_0, quantize_q8_0, write_gguf_v3, GgufMetaValue,
        GgufWriteTensor, GgmlType,
    };

    let dir = TempDirGuard::new("p2_gguf");
    let gguf_path = dir.file("tiny_model.gguf");

    // 32 x 16 = 512 elements (divisible by 32), bias 16 elements (f16)
    let mut w_data = vec![0.05f32; 32 * 16];
    // Make column 7 strongly positive so sum of column 7 dominates argmax
    for r in 0..32 {
        w_data[r * 16 + 7] = 1.5;
    }
    let b_data: Vec<f32> = (0..16).map(|i| if i == 7 { 2.0 } else { -5.0 }).collect();
    let aux_q4_data = vec![0.25f32; 32];
    let aux_bf16_data = [0.5f32; 32];

    let bytes = write_gguf_v3(
        &[("general.architecture", GgufMetaValue::Str("mora-mlp".into()))],
        &[
            GgufWriteTensor {
                name: "layer0.weight",
                shape: vec![32, 16],
                ggml_type: GgmlType::Q8_0,
                raw_bytes: quantize_q8_0(&w_data).unwrap(),
            },
            GgufWriteTensor {
                name: "layer0.bias",
                shape: vec![16],
                ggml_type: GgmlType::F16,
                raw_bytes: b_data.iter().flat_map(|v| f32_to_f16(*v).to_le_bytes()).collect(),
            },
            GgufWriteTensor {
                name: "aux.q4",
                shape: vec![32],
                ggml_type: GgmlType::Q4_0,
                raw_bytes: quantize_q4_0(&aux_q4_data).unwrap(),
            },
            GgufWriteTensor {
                name: "aux.bf16",
                shape: vec![32],
                ggml_type: GgmlType::BF16,
                raw_bytes: aux_bf16_data
                    .iter()
                    .flat_map(|v| f32_to_bf16(*v).to_le_bytes())
                    .collect(),
            },
        ],
    )
    .unwrap();
    fs::write(&gguf_path, bytes).unwrap();

    // 1. Run examples/local_gguf_inference.mr with zero API key
    let gguf_mr = repo_path("examples/local_gguf_inference.mr");
    let run_out = Command::new(mora_bin())
        .arg("run")
        .arg(&gguf_mr)
        .env("MORA_GGUF_PATH", &gguf_path)
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "local_gguf_inference failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    let stdout = String::from_utf8_lossy(&run_out.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines, vec!["arch=mora-mlp", "tensors=4", "[2, 16]", "argmax=7"]);

    // 2. Build standalone bundle binary and run it directly
    let gguf_bin = dir.file("local_gguf_app");
    let bld = Command::new(mora_bin())
        .arg("build")
        .arg(&gguf_mr)
        .arg("-o")
        .arg(&gguf_bin)
        .output()
        .unwrap();
    assert!(bld.status.success());
    let bin_out = Command::new(&gguf_bin)
        .env("MORA_GGUF_PATH", &gguf_path)
        .output()
        .unwrap();
    assert!(bin_out.status.success());
    assert_eq!(String::from_utf8_lossy(&bin_out.stdout), stdout);

    // 3. Unannotated gguf.load fails check with E0304, and mismatched runtime shape raises "shape"
    let bad_unannotated = dir.file("bad_gguf.mr");
    fs::write(
        &bad_unannotated,
        "fn main() {\n    let w = gguf.load(\"x.gguf\", \"w\")\n    print(w.shape)\n}\n",
    )
    .unwrap();
    let chk_bad = Command::new(mora_bin())
        .arg("check")
        .arg(&bad_unannotated)
        .output()
        .unwrap();
    assert!(!chk_bad.status.success());
    assert!(String::from_utf8_lossy(&chk_bad.stderr).contains("E0304"));

    let mismatch_mr = dir.file("mismatch_gguf.mr");
    fs::write(
        &mismatch_mr,
        "fn main() {\n    let p = env.get(\"MORA_GGUF_PATH\")\n    try {\n        let bad: f32[8, 8] = gguf.load(p, \"layer0.weight\")\n        print(bad.shape)\n    } catch e {\n        print(e.kind)\n    }\n}\n",
    )
    .unwrap();
    let mis_out = Command::new(mora_bin())
        .arg("run")
        .arg(&mismatch_mr)
        .env("MORA_GGUF_PATH", &gguf_path)
        .output()
        .unwrap();
    assert!(mis_out.status.success());
    assert_eq!(String::from_utf8_lossy(&mis_out.stdout).trim(), "shape");
}

#[test]
fn p2_2_autograd_xor_training_converges() {
    let xor_file = repo_path("examples/train_xor.mr");
    let run_out = Command::new(mora_bin())
        .arg("run")
        .arg(&xor_file)
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "train_xor failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    let stdout = String::from_utf8_lossy(&run_out.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 3, "unexpected output: {}", stdout);
    let init_loss: f32 = lines[0]
        .strip_prefix("initial_loss=")
        .unwrap()
        .parse()
        .unwrap();
    let final_loss: f32 = lines[1]
        .strip_prefix("final_loss=")
        .unwrap()
        .parse()
        .unwrap();
    assert!(init_loss > 0.15, "initial loss too small: {}", init_loss);
    assert!(final_loss < 0.05, "final loss did not converge: {}", final_loss);
    assert!(lines[2].starts_with("f32[4, 1]("));

    // Compile-time loss shape check rejects mismatched mse_loss
    let dir = TempDirGuard::new("p2_2_autograd_bad");
    let bad_mr = dir.file("bad_loss.mr");
    fs::write(
        &bad_mr,
        "fn main() {\n    print(mse_loss(ones(2, 3), zeros(2, 4)))\n}\n",
    )
    .unwrap();
    let chk = Command::new(mora_bin())
        .arg("check")
        .arg(&bad_mr)
        .output()
        .unwrap();
    assert!(!chk.status.success());
    assert!(String::from_utf8_lossy(&chk.stderr).contains("E0302"));
}

#[test]
fn p2_2_python_bridge_and_shared_lib_ctypes_interop() {
    let dir = TempDirGuard::new("p2_2_py_shared");

    // 1. Mora -> Python bridge
    let py_mr = repo_path("examples/interop_python.mr");
    let py_out = Command::new(mora_bin())
        .arg("run")
        .arg(&py_mr)
        .output()
        .unwrap();
    assert!(
        py_out.status.success(),
        "interop_python failed: {}",
        String::from_utf8_lossy(&py_out.stderr)
    );
    let py_stdout = String::from_utf8_lossy(&py_out.stdout);
    let lines: Vec<&str> = py_stdout.lines().collect();
    assert_eq!(lines[0], "sqrt=12 hyp=5 rows=2");
    assert_eq!(lines[1], "f32[2]([3.0000, 7.0000])");

    // 2. Mora -> C shared library (.so) + header (.h) called back from Python ctypes
    let kernel_mr = repo_path("examples/native_kernel.mr");
    let so_path = dir.file("libkernel.so");
    let hdr_path = dir.file("kernel.h");
    let bld = Command::new(mora_bin())
        .arg("build")
        .arg(&kernel_mr)
        .arg("-o")
        .arg(&so_path)
        .arg("--shared")
        .arg("--emit-header")
        .arg(&hdr_path)
        .output()
        .unwrap();
    assert!(
        bld.status.success(),
        "shared build failed: {}",
        String::from_utf8_lossy(&bld.stderr)
    );

    let hdr = fs::read_to_string(&hdr_path).unwrap();
    assert!(hdr.contains("typedef struct"));
    assert!(hdr.contains("MoraTensor;"));
    assert!(hdr.contains("MoraTensor mora_tensor_view("));
    assert!(hdr.contains("void mora_free_tensor("));
    assert!(hdr.contains("MoraTensor mora_dense_relu("));
    assert!(hdr.contains("float mora_dot4("));

    let py_check = format!(
        r#"import ctypes

class MoraTensor(ctypes.Structure):
    _fields_ = [
        ("dims", ctypes.c_int64 * 8),
        ("rank", ctypes.c_size_t),
        ("len", ctypes.c_size_t),
        ("data", ctypes.POINTER(ctypes.c_float)),
    ]

lib = ctypes.CDLL({so_path:?})
lib.mora_dense_relu.argtypes = [MoraTensor, MoraTensor, MoraTensor]
lib.mora_dense_relu.restype = MoraTensor
lib.mora_dot4.argtypes = [MoraTensor, MoraTensor]
lib.mora_dot4.restype = ctypes.c_float
lib.mora_free_tensor.argtypes = [MoraTensor]
lib.mora_free_tensor.restype = None

def make_tensor(vals, shape):
    arr = (ctypes.c_float * len(vals))(*vals)
    t = MoraTensor()
    t.rank = len(shape)
    t.len = len(vals)
    for i, d in enumerate(shape):
        t.dims[i] = d
    t.data = arr
    return t, arr

x, _ax = make_tensor([1.0] * 32, [2, 16])
w, _aw = make_tensor([0.25] * 128, [16, 8])
b, _ab = make_tensor([0.5] * 8, [8])
out = lib.mora_dense_relu(x, w, b)
assert out.rank == 2 and out.dims[0] == 2 and out.dims[1] == 8 and out.len == 16
vals = [out.data[i] for i in range(out.len)]
lib.mora_free_tensor(out)
assert all(abs(v - 4.5) < 1e-5 for v in vals), vals

a, _aa = make_tensor([2.0, 2.0, 2.0, 2.0], [4])
v, _av = make_tensor([3.0, 3.0, 3.0, 3.0], [4])
dot = lib.mora_dot4(a, v)
assert abs(dot - 24.0) < 1e-5, dot
print("CTYPES_OK")
"#,
        so_path = so_path.to_string_lossy().as_ref()
    );
    let ctypes_out = Command::new("python3")
        .arg("-c")
        .arg(&py_check)
        .output()
        .unwrap();
    assert!(
        ctypes_out.status.success(),
        "python ctypes call into libkernel.so failed: {}",
        String::from_utf8_lossy(&ctypes_out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&ctypes_out.stdout).trim(), "CTYPES_OK");
}

#[test]
fn p2_2_native_extern_c_ffi_and_simd() {
    let dir = TempDirGuard::new("p2_2_extern_simd");

    let c_helper = dir.file("helper.c");
    fs::write(
        &c_helper,
        r#"#include <stdint.h>
#include <stddef.h>

typedef struct {
    int64_t dims[8];
    size_t rank;
    size_t len;
    float *data;
} MoraTensor;

float c_weighted_sum(float a, float b) {
    return a * 2.0f + b * 3.0f;
}

float c_tensor_total(MoraTensor t) {
    float acc = 0.0f;
    for (size_t i = 0; i < t.len; i++) acc += t.data[i];
    return acc;
}
"#,
    )
    .unwrap();

    let ffi_mr = dir.file("ffi_test.mr");
    fs::write(
        &ffi_mr,
        r#"extern fn c_weighted_sum(a: f32, b: f32) -> f32
extern fn c_tensor_total(t: f32[N, M]) -> f32
extern fn hypotf(a: f32, b: f32) -> f32

fn main() {
    let t = ones(3, 4) * 2.0
    let wsum = c_weighted_sum(1.5, 2.0)
    let tot = c_tensor_total(t)
    let h = hypotf(3.0, 4.0)
    print(wsum)
    print(tot)
    print(h)
}
"#,
    )
    .unwrap();

    // Interpreter rejects extern fn with explicit message
    let interp_fail = Command::new(mora_bin())
        .arg("run")
        .arg(&ffi_mr)
        .output()
        .unwrap();
    assert!(!interp_fail.status.success());
    assert!(String::from_utf8_lossy(&interp_fail.stderr).contains("extern"));

    // Compile and link with helper.c cleanly
    let ffi_bin = dir.file("ffi_app");
    let bld = Command::new(mora_bin())
        .arg("build")
        .arg(&ffi_mr)
        .arg("-o")
        .arg(&ffi_bin)
        .arg("--native")
        .arg("--link")
        .arg(&c_helper)
        .output()
        .unwrap();
    assert!(
        bld.status.success(),
        "extern fn native build failed: {}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let ffi_out = Command::new(&ffi_bin).output().unwrap();
    assert!(ffi_out.status.success());
    assert_eq!(String::from_utf8_lossy(&ffi_out.stdout), "9\n24\n5\n");

    // Verify native AVX2/FMA (-march=native default) vs --portable produce identical output on mlp_bench
    let mlp_file = repo_path("examples/mlp_bench.mr");
    let nat_bin = dir.file("mlp_nat");
    let port_bin = dir.file("mlp_port");
    assert!(Command::new(mora_bin())
        .args(["build", mlp_file.to_str().unwrap(), "-o", nat_bin.to_str().unwrap(), "--native"])
        .output()
        .unwrap()
        .status
        .success());
    assert!(Command::new(mora_bin())
        .args([
            "build",
            mlp_file.to_str().unwrap(),
            "-o",
            port_bin.to_str().unwrap(),
            "--native",
            "--portable",
        ])
        .output()
        .unwrap()
        .status
        .success());
    let o_nat = Command::new(&nat_bin).output().unwrap();
    let o_port = Command::new(&port_bin).output().unwrap();
    assert!(o_nat.status.success() && o_port.status.success());
    assert_eq!(o_nat.stdout, o_port.stdout);
}

#[test]
fn p2_2_bytecode_vm_matches_interpreter_and_native() {
    let dir = TempDirGuard::new("p2_2_vm");
    for (idx, ex) in [
        "examples/linear_relu.mr",
        "examples/mlp_bench.mr",
        "examples/native_kernel.mr",
    ]
    .iter()
    .enumerate()
    {
        let mr = repo_path(ex);
        let interp = Command::new(mora_bin()).arg("run").arg(&mr).output().unwrap();
        let vm = Command::new(mora_bin())
            .args(["run", mr.to_str().unwrap(), "--vm"])
            .output()
            .unwrap();
        let nat_bin = dir.file(&format!("nat_{}", idx));
        let bld = Command::new(mora_bin())
            .args([
                "build",
                mr.to_str().unwrap(),
                "-o",
                nat_bin.to_str().unwrap(),
                "--native",
            ])
            .output()
            .unwrap();
        assert!(bld.status.success());
        let nat = Command::new(&nat_bin).output().unwrap();

        assert!(interp.status.success(), "interp failed on {}", ex);
        assert!(
            vm.status.success(),
            "vm failed on {}: {}",
            ex,
            String::from_utf8_lossy(&vm.stderr)
        );
        assert!(nat.status.success(), "native failed on {}", ex);
        assert_eq!(
            String::from_utf8_lossy(&vm.stdout),
            String::from_utf8_lossy(&interp.stdout),
            "VM vs Interpreter mismatch on {}",
            ex
        );
        assert_eq!(
            String::from_utf8_lossy(&nat.stdout),
            String::from_utf8_lossy(&interp.stdout),
            "Native vs Interpreter mismatch on {}",
            ex
        );
    }

    // Unsupported runtime-only program fails `--vm` with E0501
    let rag_vm = Command::new(mora_bin())
        .args(["run", repo_path("examples/mini_rag.mr").to_str().unwrap(), "--vm"])
        .output()
        .unwrap();
    assert!(!rag_vm.status.success());
    assert!(String::from_utf8_lossy(&rag_vm.stderr).contains("E0501"));
}

#[test]
fn p3_multifile_import_bundle_and_cycle_diagnostics() {
    let dir = TempDirGuard::new("p3_import");
    let shared_mr = dir.file("shared.mr");
    let a_mr = dir.file("mod_a.mr");
    let b_mr = dir.file("mod_b.mr");
    let main_mr = dir.file("main.mr");

    fs::write(
        &shared_mr,
        "fn base_bias() -> f32[4] {\n    return ones(4) * 2.0\n}\n",
    )
    .unwrap();
    fs::write(
        &a_mr,
        "import \"./shared.mr\"\nfn add_bias(x: f32[N, 4]) -> f32[N, 4] {\n    return x + base_bias()\n}\n",
    )
    .unwrap();
    fs::write(
        &b_mr,
        "import \"./shared.mr\"\nfn scale_vec(x: f32[N, 4]) -> f32[N, 4] {\n    return relu(x * base_bias())\n}\n",
    )
    .unwrap();
    fs::write(
        &main_mr,
        "import \"./mod_a.mr\"\nimport \"./mod_b.mr\"\nfn main() {\n    let x = ones(2, 4)\n    let y = scale_vec(add_bias(x))\n    print(sum(y))\n}\n",
    )
    .unwrap();

    // Diamond imports work identically across interpreter, --vm, bundle, and --native
    let interp = Command::new(mora_bin()).args(["run", main_mr.to_str().unwrap()]).output().unwrap();
    assert!(interp.status.success(), "interp err: {}", String::from_utf8_lossy(&interp.stderr));
    let vm = Command::new(mora_bin()).args(["run", main_mr.to_str().unwrap(), "--vm"]).output().unwrap();
    assert!(vm.status.success(), "vm err: {}", String::from_utf8_lossy(&vm.stderr));
    assert_eq!(vm.stdout, interp.stdout);

    let bundle = dir.file("bundle_app");
    let b_bundle = Command::new(mora_bin())
        .args(["build", main_mr.to_str().unwrap(), "-o", bundle.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(b_bundle.status.success());
    let run_bundle = Command::new(&bundle).output().unwrap();
    assert!(run_bundle.status.success());
    assert_eq!(run_bundle.stdout, interp.stdout);

    let nat = dir.file("nat_app");
    let b_nat = Command::new(mora_bin())
        .args(["build", main_mr.to_str().unwrap(), "-o", nat.to_str().unwrap(), "--native"])
        .output()
        .unwrap();
    assert!(b_nat.status.success(), "native build err: {}", String::from_utf8_lossy(&b_nat.stderr));
    let run_nat = Command::new(&nat).output().unwrap();
    assert!(run_nat.status.success());
    assert_eq!(run_nat.stdout, interp.stdout);

    // Type error on line 2 of an imported module reports exact imported filename & local line 2
    let bad_mod = dir.file("bad_shape.mr");
    let caller_mr = dir.file("caller.mr");
    fs::write(
        &bad_mod,
        "// ok header\nfn oops() -> f32[2, 2] {\n    return ones(2, 3) @ ones(4, 2)\n}\n",
    )
    .unwrap();
    fs::write(
        &caller_mr,
        "import \"./bad_shape.mr\"\nfn main() {\n    print(oops().shape)\n}\n",
    )
    .unwrap();
    let chk_bad = Command::new(mora_bin())
        .args(["check", caller_mr.to_str().unwrap(), "--json"])
        .output()
        .unwrap();
    assert!(!chk_bad.status.success());
    let err_json: Value = serde_json::from_str(
        String::from_utf8_lossy(&chk_bad.stderr).lines().next().unwrap(),
    )
    .unwrap();
    assert_eq!(err_json["code"], "E0301");
    assert!(err_json["file"].as_str().unwrap().ends_with("bad_shape.mr"));
    assert_eq!(err_json["line"], 3);

    // Missing import & cycle detection return E0204
    let miss_mr = dir.file("miss.mr");
    fs::write(&miss_mr, "import \"./no_such.mr\"\nfn main() {\n}\n").unwrap();
    let miss_out = Command::new(mora_bin()).args(["check", miss_mr.to_str().unwrap()]).output().unwrap();
    assert!(!miss_out.status.success());
    assert!(String::from_utf8_lossy(&miss_out.stderr).contains("E0204"));

    let cyc_a = dir.file("cyc_a.mr");
    let cyc_b = dir.file("cyc_b.mr");
    fs::write(&cyc_a, "import \"./cyc_b.mr\"\nfn main() {\n}\n").unwrap();
    fs::write(&cyc_b, "import \"./cyc_a.mr\"\n").unwrap();
    let cyc_out = Command::new(mora_bin()).args(["check", cyc_a.to_str().unwrap()]).output().unwrap();
    assert!(!cyc_out.status.success());
    assert!(String::from_utf8_lossy(&cyc_out.stderr).contains("E0204"));
}

#[test]
fn p3_fs_and_gguf_save_checkpoint_roundtrip() {
    let dir = TempDirGuard::new("p3_ckpt");
    let ckpt_path = dir.file("ckpt.gguf");
    let report_path = dir.file("report.txt");
    let ckpt_mr = repo_path("examples/checkpoint_gguf.mr");

    let run = Command::new(mora_bin())
        .args(["run", ckpt_mr.to_str().unwrap()])
        .env("MORA_CKPT_PATH", &ckpt_path)
        .env("MORA_CKPT_REPORT", &report_path)
        .output()
        .unwrap();
    assert!(run.status.success(), "checkpoint_gguf failed: {}", String::from_utf8_lossy(&run.stderr));
    let out = String::from_utf8_lossy(&run.stdout);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], "arch=mora-transformer step=42 count=3");
    assert_eq!(lines[1], "mean_f32=1");
    assert!(lines[2].starts_with("mean_q8="));
    assert!(lines[3].starts_with("mean_q4="));

    // Upsert metadata and replace one tensor while preserving previously saved tensors
    let upsert_mr = dir.file("upsert.mr");
    fs::write(
        &upsert_mr,
        r#"
fn main() {
    let p = env.get("MORA_CKPT_PATH")
    gguf.set_meta(p, "checkpoint.step", "99")
    gguf.save(p, "w_f32", ones(2, 16) * 4.0, "f16")
    let step = gguf.meta(p, "checkpoint.step")
    let kept: f32[2, 16] = gguf.load(p, "w_q8")
    let updated: f32[2, 16] = gguf.load(p, "w_f32")
    print(step + " " + str(mean(kept)) + " " + str(mean(updated)))
}
"#,
    )
    .unwrap();
    let run2 = Command::new(mora_bin())
        .args(["run", upsert_mr.to_str().unwrap()])
        .env("MORA_CKPT_PATH", &ckpt_path)
        .output()
        .unwrap();
    assert!(run2.status.success(), "upsert failed: {}", String::from_utf8_lossy(&run2.stderr));
    let out2 = String::from_utf8_lossy(&run2.stdout);
    assert!(out2.trim().starts_with("99 2."));
    assert!(out2.trim().ends_with(" 4"));
}

#[test]
fn p3_transformer_primitives_and_native_gguf_llm_parity() {
    use mora::gguf::{
        f32_to_bf16, f32_to_f16, quantize_q4_0, quantize_q8_0, write_gguf_v3, GgufMetaValue,
        GgufWriteTensor, GgmlType,
    };

    let dir = TempDirGuard::new("p3_tiny_llm");
    let gguf_path = dir.file("tiny_llm.gguf");
    let llm_mr = repo_path("examples/tiny_llm/main.mr");

    // 1. Verify synthetic fallback parity across interpreter, --vm, and --native
    let nat_bin = dir.file("tiny_llm_native");
    let bld = Command::new(mora_bin())
        .args(["build", llm_mr.to_str().unwrap(), "-o", nat_bin.to_str().unwrap(), "--native"])
        .output()
        .unwrap();
    assert!(bld.status.success(), "tiny_llm native build failed: {}", String::from_utf8_lossy(&bld.stderr));

    let interp_syn = Command::new(mora_bin())
        .args(["run", llm_mr.to_str().unwrap()])
        .env("MORA_TINY_LLM_GGUF", "")
        .output()
        .unwrap();
    let vm_syn = Command::new(mora_bin())
        .args(["run", llm_mr.to_str().unwrap(), "--vm"])
        .env("MORA_TINY_LLM_GGUF", "")
        .output()
        .unwrap();
    let nat_syn = Command::new(&nat_bin)
        .env("MORA_TINY_LLM_GGUF", "")
        .output()
        .unwrap();
    assert!(interp_syn.status.success() && vm_syn.status.success() && nat_syn.status.success());
    assert_eq!(vm_syn.stdout, interp_syn.stdout);
    assert_eq!(nat_syn.stdout, interp_syn.stdout);

    // 2. Build multi-quant GGUF covering F32, F16, BF16, Q8_0, and Q4_0 and assert parity
    let mut tok_emb = vec![0.1f32; 16 * 32];
    for r in 0..16 {
        for c in 0..32 {
            tok_emb[r * 32 + c] = ((r + c) % 5) as f32 * 0.25 - 0.3;
        }
    }
    let rms_w = [1.0f32; 32];
    let wq: Vec<f32> = (0..32 * 32).map(|i| ((i % 7) as f32 - 3.0) * 0.05).collect();
    let wk: Vec<f32> = (0..32 * 32).map(|i| ((i % 5) as f32 - 2.0) * 0.05).collect();
    let wv: Vec<f32> = (0..32 * 32).map(|i| ((i % 9) as f32 - 4.0) * 0.04).collect();
    let w_gate = vec![0.05f32; 32 * 64];
    let w_up = vec![0.05f32; 32 * 64];
    let w_down = vec![0.05f32; 64 * 32];
    let mut lm_head = vec![-0.1f32; 32 * 16];
    for r in 0..32 {
        lm_head[r * 16 + 11] = 0.8;
    }

    let bytes = write_gguf_v3(
        &[("general.architecture", GgufMetaValue::Str("tiny-mora-llm".into()))],
        &[
            GgufWriteTensor {
                name: "tok_emb",
                shape: vec![16, 32],
                ggml_type: GgmlType::Q8_0,
                raw_bytes: quantize_q8_0(&tok_emb).unwrap(),
            },
            GgufWriteTensor {
                name: "rms_w",
                shape: vec![32],
                ggml_type: GgmlType::F32,
                raw_bytes: rms_w.iter().flat_map(|v| v.to_le_bytes()).collect(),
            },
            GgufWriteTensor {
                name: "wq",
                shape: vec![32, 32],
                ggml_type: GgmlType::F16,
                raw_bytes: wq.iter().flat_map(|v| f32_to_f16(*v).to_le_bytes()).collect(),
            },
            GgufWriteTensor {
                name: "wk",
                shape: vec![32, 32],
                ggml_type: GgmlType::BF16,
                raw_bytes: wk.iter().flat_map(|v| f32_to_bf16(*v).to_le_bytes()).collect(),
            },
            GgufWriteTensor {
                name: "wv",
                shape: vec![32, 32],
                ggml_type: GgmlType::Q4_0,
                raw_bytes: quantize_q4_0(&wv).unwrap(),
            },
            GgufWriteTensor {
                name: "w_gate",
                shape: vec![32, 64],
                ggml_type: GgmlType::Q8_0,
                raw_bytes: quantize_q8_0(&w_gate).unwrap(),
            },
            GgufWriteTensor {
                name: "w_up",
                shape: vec![32, 64],
                ggml_type: GgmlType::Q8_0,
                raw_bytes: quantize_q8_0(&w_up).unwrap(),
            },
            GgufWriteTensor {
                name: "w_down",
                shape: vec![64, 32],
                ggml_type: GgmlType::F16,
                raw_bytes: w_down.iter().flat_map(|v| f32_to_f16(*v).to_le_bytes()).collect(),
            },
            GgufWriteTensor {
                name: "lm_head",
                shape: vec![32, 16],
                ggml_type: GgmlType::Q4_0,
                raw_bytes: quantize_q4_0(&lm_head).unwrap(),
            },
        ],
    )
    .unwrap();
    fs::write(&gguf_path, bytes).unwrap();

    let interp_g = Command::new(mora_bin())
        .args(["run", llm_mr.to_str().unwrap()])
        .env("MORA_TINY_LLM_GGUF", &gguf_path)
        .output()
        .unwrap();
    let vm_g = Command::new(mora_bin())
        .args(["run", llm_mr.to_str().unwrap(), "--vm"])
        .env("MORA_TINY_LLM_GGUF", &gguf_path)
        .output()
        .unwrap();
    let nat_g = Command::new(&nat_bin)
        .env("MORA_TINY_LLM_GGUF", &gguf_path)
        .output()
        .unwrap();
    assert!(interp_g.status.success(), "interp gguf err: {}", String::from_utf8_lossy(&interp_g.stderr));
    assert!(vm_g.status.success(), "vm gguf err: {}", String::from_utf8_lossy(&vm_g.stderr));
    assert!(nat_g.status.success(), "native gguf err: {}", String::from_utf8_lossy(&nat_g.stderr));

    let s_interp = String::from_utf8_lossy(&interp_g.stdout);
    let s_vm = String::from_utf8_lossy(&vm_g.stdout);
    let s_nat = String::from_utf8_lossy(&nat_g.stdout);
    assert!(s_interp.contains("arch=tiny-mora-llm"));
    assert_eq!(s_vm, s_interp, "VM GGUF output differs from Interpreter");
    assert_eq!(s_nat, s_interp, "Native GGUF output differs from Interpreter");

    // 3. Verify native AssertTensorShape rejects wrong GGUF shape at runtime with E0402
    let bad_shape_mr = dir.file("bad_gguf_shape.mr");
    let bad_shape_bin = dir.file("bad_gguf_shape_bin");
    fs::write(
        &bad_shape_mr,
        "fn main() {\n    let p = env.get(\"MORA_TINY_LLM_GGUF\")\n    let w: f32[4, 4] = gguf.load(p, \"wq\")\n    print(w.shape)\n}\n",
    )
    .unwrap();
    let bld_bad = Command::new(mora_bin())
        .args([
            "build",
            bad_shape_mr.to_str().unwrap(),
            "-o",
            bad_shape_bin.to_str().unwrap(),
            "--native",
        ])
        .output()
        .unwrap();
    assert!(bld_bad.status.success());
    let run_bad = Command::new(&bad_shape_bin)
        .env("MORA_TINY_LLM_GGUF", &gguf_path)
        .output()
        .unwrap();
    assert!(!run_bad.status.success());
    assert!(String::from_utf8_lossy(&run_bad.stderr).contains("E0402"));
}

#[test]
fn p3_multicore_native_matmul_parity() {
    let dir = TempDirGuard::new("p3_mt_gemm");
    let mm_mr = dir.file("matmul_256.mr");
    let mm_bin = dir.file("matmul_256_bin");
    fs::write(
        &mm_mr,
        r#"
fn main() {
    let a = ones(256, 256) * 0.25
    let b = ones(256, 256) * 0.5
    var acc = zeros(256, 256)
    var i = 0
    while i < 4 {
        acc = a @ b
        i = i + 1
    }
    print(sum(acc))
}
"#,
    )
    .unwrap();

    let vm_out = Command::new(mora_bin())
        .args(["run", mm_mr.to_str().unwrap(), "--vm"])
        .output()
        .unwrap();
    assert!(vm_out.status.success(), "vm matmul failed: {}", String::from_utf8_lossy(&vm_out.stderr));

    let bld = Command::new(mora_bin())
        .args(["build", mm_mr.to_str().unwrap(), "-o", mm_bin.to_str().unwrap(), "--native"])
        .output()
        .unwrap();
    assert!(bld.status.success(), "native matmul build failed: {}", String::from_utf8_lossy(&bld.stderr));

    let t1 = Command::new(&mm_bin).env("MORA_NUM_THREADS", "1").output().unwrap();
    let t4 = Command::new(&mm_bin).env("MORA_NUM_THREADS", "4").output().unwrap();
    assert!(t1.status.success() && t4.status.success());
    assert_eq!(t1.stdout, t4.stdout);
    assert_eq!(t4.stdout, vm_out.stdout);
}

#[test]
fn p5_mora_test_runner_and_assertions() {
    // 1. Run example test suite via `mora test`
    let demo = repo_path("examples/tests_demo.mr");
    let pass_out = Command::new(mora_bin())
        .arg("test")
        .arg(&demo)
        .output()
        .unwrap();
    assert!(
        pass_out.status.success(),
        "mora test failed: {}",
        String::from_utf8_lossy(&pass_out.stderr)
    );
    let pass_stdout = String::from_utf8_lossy(&pass_out.stdout);
    assert!(pass_stdout.contains("3 passed; 0 failed"), "got: {}", pass_stdout);

    // 2. Verify `--filter` runs only matching tests
    let filt_out = Command::new(mora_bin())
        .args(["test", demo.to_str().unwrap(), "--filter", "prefill"])
        .output()
        .unwrap();
    assert!(filt_out.status.success());
    let filt_stdout = String::from_utf8_lossy(&filt_out.stdout);
    assert!(filt_stdout.contains("1 passed; 0 failed"), "got: {}", filt_stdout);
    assert!(filt_stdout.contains("prefill causal_attention"));

    // 3. Verify `--json` summary payload on passing run
    let json_pass = Command::new(mora_bin())
        .args(["test", demo.to_str().unwrap(), "--json"])
        .output()
        .unwrap();
    assert!(json_pass.status.success());
    let parsed_pass: Value = serde_json::from_slice(&json_pass.stdout).expect("valid json");
    assert_eq!(parsed_pass["ok"], json!(true));
    assert_eq!(parsed_pass["passed"], json!(3));
    assert_eq!(parsed_pass["failed"], json!(0));

    // 4. Verify failing assertions exit non-zero and surface E0408
    let dir = TempDirGuard::new("p5_test_runner");
    let mixed = dir.file("mixed_tests.mr");
    fs::write(
        &mixed,
        r#"
fn main() {
    print("main_executed")
}

test "passing_check" {
    assert_eq(2 + 2, 4)
}

test "failing_assert" {
    assert(false, "boom_msg")
}

test "failing_near" {
    assert_near(1.0, 2.5, 0.05)
}
"#,
    )
    .unwrap();

    // Regular `mora run` runs `main()` and ignores `test` blocks
    let run_out = Command::new(mora_bin())
        .args(["run", mixed.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(run_out.status.success());
    assert_eq!(String::from_utf8_lossy(&run_out.stdout).trim(), "main_executed");

    let fail_out = Command::new(mora_bin())
        .args(["test", mixed.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!fail_out.status.success());
    let fail_stdout = String::from_utf8_lossy(&fail_out.stdout);
    let fail_stderr = String::from_utf8_lossy(&fail_out.stderr);
    assert!(fail_stdout.contains("1 passed; 2 failed"), "got: {}", fail_stdout);
    assert!(fail_stderr.contains("E0408"), "stderr: {}", fail_stderr);
    assert!(fail_stderr.contains("boom_msg"), "stderr: {}", fail_stderr);

    let fail_json = Command::new(mora_bin())
        .args(["test", mixed.to_str().unwrap(), "--json"])
        .output()
        .unwrap();
    assert!(!fail_json.status.success());
    let parsed_fail: Value = serde_json::from_slice(&fail_json.stdout).expect("valid fail json");
    assert_eq!(parsed_fail["ok"], json!(false));
    assert_eq!(parsed_fail["passed"], json!(1));
    assert_eq!(parsed_fail["failed"], json!(2));
    assert_eq!(parsed_fail["tests"][1]["error"]["code"], json!("E0408"));
}

#[test]
fn p5_mora_lsp_stdio_diagnostics_hover_definition_and_format() {
    use mora::lsp::{path_to_uri, read_lsp_message, write_lsp_message};

    let dir = TempDirGuard::new("p5_lsp_e2e");
    let helper_path = dir.file("helper.mr");
    let app_path = dir.file("app.mr");
    fs::write(
        &helper_path,
        "fn normalize_vec(x: f32[2, 4]) -> f32[2, 4] {\n    return rmsnorm(x, ones(4), 0.00001)\n}\n",
    )
    .unwrap();
    let valid_app = "import \"./helper.mr\"\n\nfn run_step(x: f32[2, 4]) -> f32[2, 4] {\n    let y = normalize_vec(x)\n    return y\n}\n";
    fs::write(&app_path, valid_app).unwrap();

    let helper_uri = path_to_uri(&helper_path);
    let app_uri = path_to_uri(&app_path);

    let mut child = Command::new(mora_bin())
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mora lsp");
    let mut stdin = child.stdin.take().unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());

    let read_response = |id: i64, rdr: &mut BufReader<std::process::ChildStdout>, diags_out: &mut Vec<Value>| -> Value {
        loop {
            let msg = read_lsp_message(rdr)
                .expect("read lsp frame")
                .expect("unexpected EOF from mora lsp");
            if msg.get("id").and_then(|v| v.as_i64()) == Some(id) {
                return msg;
            }
            if msg.get("method").and_then(|v| v.as_str()) == Some("textDocument/publishDiagnostics") {
                diags_out.push(msg);
            }
        }
    };
    let read_next_diags = |rdr: &mut BufReader<std::process::ChildStdout>, target_uri: &str| -> Vec<Value> {
        loop {
            let msg = read_lsp_message(rdr)
                .expect("read diag frame")
                .expect("unexpected EOF waiting for publishDiagnostics");
            if msg.get("method").and_then(|v| v.as_str()) == Some("textDocument/publishDiagnostics")
                && msg["params"]["uri"].as_str() == Some(target_uri)
            {
                return msg["params"]["diagnostics"].as_array().cloned().unwrap_or_default();
            }
        }
    };

    let mut diags_log = Vec::new();

    write_lsp_message(
        &mut stdin,
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
    )
    .unwrap();
    let init_resp = read_response(1, &mut reader, &mut diags_log);
    assert!(init_resp["result"]["capabilities"]["hoverProvider"].as_bool().unwrap());
    assert!(init_resp["result"]["capabilities"]["definitionProvider"].as_bool().unwrap());

    write_lsp_message(
        &mut stdin,
        &json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
    )
    .unwrap();

    // didOpen valid file -> empty diagnostics
    write_lsp_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": app_uri,
                    "languageId": "mora",
                    "version": 1,
                    "text": valid_app
                }
            }
        }),
    )
    .unwrap();
    let open_diags = read_next_diags(&mut reader, &app_uri);
    assert!(open_diags.is_empty(), "expected clean diagnostics, got {:?}", open_diags);

    // hover on `y` in `return y` (line 4, char 11)
    write_lsp_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/hover",
            "params": {
                "textDocument": { "uri": app_uri },
                "position": { "line": 4, "character": 11 }
            }
        }),
    )
    .unwrap();
    let hover_resp = read_response(2, &mut reader, &mut diags_log);
    let hover_text = hover_resp["result"]["contents"]["value"].as_str().unwrap();
    assert!(hover_text.contains("y: f32[2, 4]"), "got hover: {}", hover_text);

    // go-to-definition on `normalize_vec` (line 3, char 15) -> helper.mr
    write_lsp_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/definition",
            "params": {
                "textDocument": { "uri": app_uri },
                "position": { "line": 3, "character": 15 }
            }
        }),
    )
    .unwrap();
    let def_resp = read_response(3, &mut reader, &mut diags_log);
    assert_eq!(def_resp["result"]["uri"].as_str().unwrap(), helper_uri);
    assert_eq!(def_resp["result"]["range"]["start"]["line"].as_u64().unwrap(), 0);

    // documentSymbol on app.mr
    write_lsp_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "textDocument/documentSymbol",
            "params": { "textDocument": { "uri": app_uri } }
        }),
    )
    .unwrap();
    let sym_resp = read_response(4, &mut reader, &mut diags_log);
    assert_eq!(sym_resp["result"][0]["name"].as_str().unwrap(), "run_step");

    // didChange introducing messy formatting + E0301 matmul error
    let messy_broken = "import \"./helper.mr\"\nfn run_step(){\nlet bad=zeros(2,3)@zeros(5,2)\nreturn\n}\n";
    write_lsp_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": { "uri": app_uri, "version": 2 },
                "contentChanges": [{ "text": messy_broken }]
            }
        }),
    )
    .unwrap();
    let err_diags = read_next_diags(&mut reader, &app_uri);
    assert!(
        err_diags.iter().any(|d| d["code"].as_str() == Some("E0301")),
        "expected E0301 diagnostic, got {:?}",
        err_diags
    );

    // formatting messy document
    write_lsp_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "textDocument/formatting",
            "params": { "textDocument": { "uri": app_uri } }
        }),
    )
    .unwrap();
    let fmt_resp = read_response(5, &mut reader, &mut diags_log);
    let edits = fmt_resp["result"].as_array().unwrap();
    assert_eq!(edits.len(), 1);
    assert!(edits[0]["newText"].as_str().unwrap().contains("fn run_step() {"));

    // completion
    write_lsp_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "textDocument/completion",
            "params": {
                "textDocument": { "uri": app_uri },
                "position": { "line": 0, "character": 0 }
            }
        }),
    )
    .unwrap();
    let comp_resp = read_response(6, &mut reader, &mut diags_log);
    assert!(!comp_resp["result"].as_array().unwrap().is_empty());

    // shutdown + exit cleanly
    write_lsp_message(
        &mut stdin,
        &json!({ "jsonrpc": "2.0", "id": 7, "method": "shutdown", "params": null }),
    )
    .unwrap();
    let shut_resp = read_response(7, &mut reader, &mut diags_log);
    assert!(shut_resp["result"].is_null());

    write_lsp_message(
        &mut stdin,
        &json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    )
    .unwrap();
    drop(stdin);

    let status = child.wait().expect("wait mora lsp");
    assert!(status.success(), "mora lsp exited with {:?}", status.code());
}

#[test]
fn p6_vector_retrieval_and_vault_stdlib() {
    let dir = TempDirGuard::new("p6_vault");
    let vault_dir = dir.path.join("vault");
    let vault_str = vault_dir.to_str().unwrap().replace('\\', "/");
    let prog = dir.file("vault_ops.mr");

    let code = format!(
        r#"
fn main() {{
    let v: f32[2] = json.parse("[3.0, 4.0]", f32[2])
    let n = l2_norm(v)
    let docs: f32[3, 2] = json.parse("[[1.0, 0.0], [0.0, 1.0], [0.6, 0.8]]", f32[3, 2])
    let q: f32[2] = json.parse("[0.6, 0.8]", f32[2])
    let sims = cosine_sim(docs, q)
    let idxs = topk(sims, 2)
    print(n)
    print(str(idxs[0]) + ":" + str(idxs[1]))
    assert_near(sims[idxs[0]], 1.0, 0.001)

    let sub = "{vault}/sub"
    fs.mkdir(sub)
    assert(fs.is_dir(sub))
    fs.write(sub + "/b.md", "  Mora MCP SQLite  ")
    fs.write(sub + "/a.md", "alpha,beta,gamma")
    let listed = fs.list_dir(sub)
    assert_eq(str.join(listed, "|"), "a.md|b.md")

    let trimmed = str.trim(str.lower(fs.read(sub + "/b.md")))
    assert_eq(trimmed, "mora mcp sqlite")
    assert(str.contains(trimmed, "sqlite"))
    assert(str.starts_with(trimmed, "mora"))
    assert(str.ends_with(trimmed, "sqlite"))
    assert_eq(str.replace(trimmed, "sqlite", "db"), "mora mcp db")
    assert_eq(str.slice(trimmed, 0, 4), "mora")
    assert_eq(str.upper(str.slice(trimmed, 5, 8)), "MCP")
    let parts = str.split(fs.read(sub + "/a.md"), ",")
    assert_eq(parts.len(), 3)
    assert(time.now_ms() > 0)
    io.eprint("[vault] stderr ok")
    fs.remove(sub + "/a.md")
    assert(!fs.exists(sub + "/a.md"))
    print("OK")
}}
"#,
        vault = vault_str
    );
    fs::write(&prog, code).unwrap();

    let out = Command::new(mora_bin())
        .arg("run")
        .arg(&prog)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "vault_ops failed: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stdout.contains("5\n"), "stdout={}", stdout);
    assert!(stdout.contains("2:1\n"), "stdout={}", stdout);
    assert!(stdout.ends_with("OK\n"), "stdout={}", stdout);
    assert!(stderr.contains("[vault] stderr ok"), "stderr={}", stderr);
}

#[test]
fn p6_embedded_sqlite_and_vector_store() {
    let dir = TempDirGuard::new("p6_sqlite");
    let db_path = dir.path.join("second_brain.db");
    let db_str = db_path.to_str().unwrap().replace('\\', "/");

    let writer = dir.file("write_db.mr");
    let reader = dir.file("read_db.mr");

    let write_code = format!(
        r#"
fn main() {{
    let p = "{db}"
    let _ddl = db.exec(p, "CREATE TABLE IF NOT EXISTS notes (id TEXT PRIMARY KEY, title TEXT NOT NULL, score_hint REAL NOT NULL, active INTEGER NOT NULL);")
    let n1 = db.exec_params(p, "INSERT OR REPLACE INTO notes (id, title, score_hint, active) VALUES (?1, ?2, ?3, ?4)", ["n1", "Mora MCP Notes", "1.0", "1"])
    let n2 = db.exec_params(p, "INSERT OR REPLACE INTO notes (id, title, score_hint, active) VALUES (?1, ?2, ?3, ?4)", ["n2", "GPU Roadmap", "0.5", "1"])
    assert_eq(n1 + n2, 2)
    let v1: f32[4] = json.parse("[1.0, 0.0, 0.0, 0.0]", f32[4])
    let v2: f32[4] = json.parse("[0.0, 1.0, 0.0, 0.0]", f32[4])
    db.put_vec(p, "vecs", "n1", v1)
    db.put_vec(p, "vecs", "n2", v2)
    print("WRITTEN")
}}
"#,
        db = db_str
    );
    fs::write(&writer, write_code).unwrap();

    let wout = Command::new(mora_bin())
        .arg("run")
        .arg(&writer)
        .output()
        .unwrap();
    assert!(
        wout.status.success(),
        "writer failed: {}",
        String::from_utf8_lossy(&wout.stderr)
    );

    let read_code = format!(
        r#"
schema NoteMeta {{
    id: str
    title: str
    score_hint: f32
    active: bool
}}
fn main() {{
    let p = "{db}"
    let keys = db.vec_keys(p, "vecs")
    let mat: f32[?N, 4] = db.load_vecs(p, "vecs")
    let q: f32[4] = json.parse("[0.0, 1.0, 0.0, 0.0]", f32[4])
    let sims = cosine_sim(mat, q)
    let top = topk(sims, 1)
    let best_id = keys[top[0]]
    let rows = db.query_params(p, "SELECT id, title, score_hint, active FROM notes WHERE id = ?1", [best_id], NoteMeta)
    assert_eq(rows.len(), 1)
    assert(rows[0].active)
    print(rows[0].id + ":" + rows[0].title)
    let del_ok = db.delete_vec(p, "vecs", "n1")
    assert(del_ok)
    assert_eq(db.vec_keys(p, "vecs").len(), 1)
}}
"#,
        db = db_str
    );
    fs::write(&reader, read_code).unwrap();

    let rout = Command::new(mora_bin())
        .arg("run")
        .arg(&reader)
        .output()
        .unwrap();
    assert!(
        rout.status.success(),
        "reader failed: {}",
        String::from_utf8_lossy(&rout.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&rout.stdout).trim(), "n2:GPU Roadmap");
}

#[test]
fn p6_mcp_stdio_and_http_second_brain_e2e() {
    let dir = TempDirGuard::new("p6_mcp_e2e");
    let db_path = dir.path.join("brain.db");
    let example = repo_path("examples/second_brain_mcp.mr");

    let chk = Command::new(mora_bin())
        .arg("check")
        .arg(&example)
        .output()
        .unwrap();
    assert!(
        chk.status.success(),
        "check second_brain_mcp failed: {}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 1. stdio MCP transport: initialize -> notification -> tools/list -> save_note x2 -> search_notes
    let mut stdio_child = Command::new(mora_bin())
        .arg("run")
        .arg(&example)
        .env("MORA_BRAIN_DB", &db_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mora second_brain_mcp stdio");

    let mut stdin = stdio_child.stdin.take().unwrap();
    let mut reader = BufReader::new(stdio_child.stdout.take().unwrap());

    let mut send_line = |v: &Value| {
        writeln!(stdin, "{}", v).unwrap();
        stdin.flush().unwrap();
    };
    let mut recv_line = || -> Value {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert!(!line.is_empty(), "unexpected EOF on MCP stdio");
        serde_json::from_str(&line).expect("valid MCP JSON-RPC line")
    };

    send_line(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": { "protocolVersion": "2025-03-26", "clientInfo": { "name": "test", "version": "1.0" } }
    }));
    let r1 = recv_line();
    assert_eq!(r1["id"], 1);
    assert_eq!(r1["result"]["serverInfo"]["name"], "mora-second-brain");

    send_line(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));

    send_line(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }));
    let r2 = recv_line();
    let tools = r2["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[0]["name"], "save_note");
    assert_eq!(tools[1]["name"], "search_notes");
    assert_eq!(tools[1]["inputSchema"]["properties"]["query"]["type"], "string");

    send_line(&json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": {
            "name": "save_note",
            "arguments": {
                "id": "note-tensor",
                "title": "SIMD Matrix Multiplication",
                "body": "Tensor matmul kernel compiles to C99 SIMD",
                "tags": "tensor,simd"
            }
        }
    }));
    let r3 = recv_line();
    assert_eq!(r3["result"]["isError"], false);
    assert_eq!(r3["result"]["structuredContent"]["total_notes"], 1);

    send_line(&json!({
        "jsonrpc": "2.0",
        "id": 4,
        "method": "tools/call",
        "params": {
            "name": "save_note",
            "arguments": {
                "id": "note-brain",
                "title": "Embedded SQLite Vector MCP",
                "body": "SQLite database and MCP stdio server run in one binary",
                "tags": "sqlite,mcp,db"
            }
        }
    }));
    let r4 = recv_line();
    assert_eq!(r4["result"]["structuredContent"]["total_notes"], 2);

    send_line(&json!({
        "jsonrpc": "2.0",
        "id": 5,
        "method": "tools/call",
        "params": {
            "name": "search_notes",
            "arguments": { "query": "sqlite mcp vector database", "k": 2 }
        }
    }));
    let r5 = recv_line();
    assert_eq!(r5["result"]["isError"], false);
    assert_eq!(
        r5["result"]["structuredContent"]["top_title"],
        "Embedded SQLite Vector MCP"
    );
    assert_eq!(
        r5["result"]["structuredContent"]["hits"].as_array().unwrap().len(),
        2
    );

    drop(stdin);
    let st = stdio_child.wait().unwrap();
    assert!(st.success(), "mcp stdio exited cleanly: {:?}", st.code());

    // 2. Streamable HTTP MCP transport reading the persisted SQLite DB from run #1
    let port = free_port();
    let _http_child = ChildGuard(
        Command::new(mora_bin())
            .arg("run")
            .arg(&example)
            .env("MORA_BRAIN_DB", &db_path)
            .env("MORA_MCP_HTTP_ADDR", format!("127.0.0.1:{}", port))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn mora second_brain_mcp http"),
    );
    wait_for_port(port);

    let (st_health, body_health) = send_sync_http(port, "GET", "/health", None);
    assert_eq!(st_health, 200);
    let j_health: Value = serde_json::from_str(&body_health).unwrap();
    assert_eq!(j_health["server"], "mora-second-brain");
    assert_eq!(j_health["tools"], 2);

    let search_req = json!({
        "jsonrpc": "2.0",
        "id": 10,
        "method": "tools/call",
        "params": {
            "name": "search_notes",
            "arguments": { "query": "tensor simd matmul", "k": 1 }
        }
    })
    .to_string();
    let (st_mcp, body_mcp) = send_sync_http(port, "POST", "/mcp", Some(&search_req));
    assert_eq!(st_mcp, 200);
    let j_mcp: Value = serde_json::from_str(&body_mcp).unwrap();
    assert_eq!(
        j_mcp["result"]["structuredContent"]["top_title"],
        "SIMD Matrix Multiplication"
    );
}

#[test]
fn p6_phase1_interpreter_only_rejected_with_e0501() {
    let dir = TempDirGuard::new("p6_e0501");
    let prog = dir.file("bad_native_phase1.mr");
    fs::write(
        &prog,
        r#"
fn main() {
    let _n = llm.ask("ping")
}
"#,
    )
    .unwrap();

    let out = Command::new(mora_bin())
        .arg("build")
        .arg(&prog)
        .arg("-o")
        .arg(dir.file("out_bin"))
        .arg("--native")
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("E0501"), "expected E0501, got: {}", stderr);
}

#[test]
fn p6_llm_stream_sse_callback_spawn_and_error_redaction() {
    let secret = "sk-stream-e2e-secret";
    let srv_port = free_port();
    let (tx_stop, mut rx_stop) = tokio::sync::oneshot::channel::<()>();
    let srv_thread = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = TcpListener::bind(("127.0.0.1", srv_port)).await.unwrap();
            loop {
                tokio::select! {
                    _ = &mut rx_stop => break,
                    acc = listener.accept() => {
                        let Ok((mut stream, _)) = acc else { break; };
                        tokio::spawn(async move {
                            while let Some((method, path, auth, body)) = read_http_request(&mut stream).await {
                                if method != "POST" || path != "/v1/chat/completions" || !auth.contains("sk-stream-e2e-secret") {
                                    send_http_response(&mut stream, "401 Unauthorized", "text/plain", "unauthorized").await;
                                    break;
                                }
                                if body.contains("TRIGGER_ERR") {
                                    let err_body = format!("upstream failed for {}", secret);
                                    send_http_response(&mut stream, "500 Internal Server Error", "text/plain", &err_body).await;
                                    break;
                                }
                                let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: keep-alive\r\n\r\n";
                                let _ = stream.write_all(head.as_bytes()).await;
                                for frame in [
                                    "data: {\"choices\":[{\"delta\":{\"content\":\"Hello \"}}]}\n\n",
                                    "data: {\"choices\":[{\"delta\":{\"content\":\"Mora \"}}]}\n\n",
                                    "data: {\"choices\":[{\"delta\":{\"content\":\"SSE\"}}]}\n\ndata: [DONE]\n\n",
                                ] {
                                    let pkt = format!("{:x}\r\n{}\r\n", frame.len(), frame);
                                    let _ = stream.write_all(pkt.as_bytes()).await;
                                    let _ = stream.flush().await;
                                }
                                let _ = stream.write_all(b"0\r\n\r\n").await;
                                let _ = stream.flush().await;
                            }
                        });
                    }
                }
            }
        });
    });

    let dir = TempDirGuard::new("p6_stream");
    let prog = dir.file("stream_test.mr");
    fs::write(
        &prog,
        r#"
fn on_tok(chunk: str) {
    print("CB:" + chunk)
}

fn main() {
    let s1 = llm.stream("test1")
    print("")
    print("OUT1:" + s1)

    let s2 = llm.stream("test2", on_tok)
    print("OUT2:" + s2)

    let t1 = spawn llm.stream("test3a")
    let t2 = spawn llm.stream("test3b", on_tok)
    let j1 = join(t1)
    let j2 = join(t2)
    print("")
    print("JOIN:" + j1 + "|" + j2)

    try {
        let _bad = llm.stream("TRIGGER_ERR")
    } catch e {
        print("ERR:" + e.kind + ":" + e.message)
    }
}
"#,
    )
    .unwrap();

    let out = Command::new(mora_bin())
        .arg("run")
        .arg(&prog)
        .env("MORA_LLM_API_KEY", secret)
        .env("MORA_LLM_BASE_URL", format!("http://127.0.0.1:{}/v1", srv_port))
        .output()
        .unwrap();
    let _ = tx_stop.send(());
    let _ = srv_thread.join();

    assert!(
        out.status.success(),
        "stream test failed: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("Hello Mora SSE"), "stdout={}", stdout);
    assert!(stdout.contains("OUT1:Hello Mora SSE"), "stdout={}", stdout);
    assert!(stdout.contains("CB:Hello "), "stdout={}", stdout);
    assert!(stdout.contains("CB:Mora "), "stdout={}", stdout);
    assert!(stdout.contains("CB:SSE"), "stdout={}", stdout);
    assert!(stdout.contains("OUT2:Hello Mora SSE"), "stdout={}", stdout);
    assert!(
        stdout.contains("JOIN:Hello Mora SSE|Hello Mora SSE"),
        "stdout={}",
        stdout
    );
    assert!(stdout.contains("ERR:llm:"), "stdout={}", stdout);
    assert!(!stdout.contains(secret), "secret leaked in stdout={}", stdout);
    assert!(stdout.contains("***"), "expected redacted ***, got stdout={}", stdout);

    let bad_nat = Command::new(mora_bin())
        .arg("build")
        .arg(&prog)
        .arg("-o")
        .arg(dir.file("bad_native"))
        .arg("--native")
        .output()
        .unwrap();
    assert!(!bad_nat.status.success());
    let nat_err = String::from_utf8_lossy(&bad_nat.stderr);
    assert!(nat_err.contains("E0501"), "expected E0501, got: {}", nat_err);
}

#[test]
fn p6_http_client_keep_alive_pool_reuses_connection() {
    let port = free_port();
    let accepts = Arc::new(AtomicUsize::new(0));
    let accepts_srv = accepts.clone();
    let (tx_stop, mut rx_stop) = tokio::sync::oneshot::channel::<()>();

    let srv_thread = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
            loop {
                tokio::select! {
                    _ = &mut rx_stop => break,
                    acc = listener.accept() => {
                        let Ok((mut stream, _)) = acc else { break; };
                        accepts_srv.fetch_add(1, Ordering::SeqCst);
                        tokio::spawn(async move {
                            while let Some((_m, path, _a, _b)) = read_http_request(&mut stream).await {
                                let body = format!("hit:{}", path);
                                let resp = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{}",
                                    body.len(),
                                    body
                                );
                                if stream.write_all(resp.as_bytes()).await.is_err() {
                                    break;
                                }
                                let _ = stream.flush().await;
                            }
                        });
                    }
                }
            }
        });
    });

    let dir = TempDirGuard::new("p6_keep_alive");
    let prog = dir.file("keep_alive.mr");
    fs::write(
        &prog,
        format!(
            r#"
fn main() {{
    for i in 0..6 {{
        let r = http.get("http://127.0.0.1:{}/item/" + str(i))
        print(r)
    }}
}}
"#,
            port
        ),
    )
    .unwrap();

    let out = Command::new(mora_bin())
        .arg("run")
        .arg(&prog)
        .output()
        .unwrap();
    let _ = tx_stop.send(());
    let _ = srv_thread.join();

    assert!(
        out.status.success(),
        "keep_alive client failed: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    for i in 0..6 {
        assert!(stdout.contains(&format!("hit:/item/{}", i)), "stdout={}", stdout);
    }
    let total_accepts = accepts.load(Ordering::SeqCst);
    assert!(
        total_accepts <= 2,
        "expected keep-alive connection reuse (<= 2 accepts for 6 requests), got {}",
        total_accepts
    );
}

#[test]
fn p6_http_serve_multi_worker_and_keep_alive() {
    let dir = TempDirGuard::new("p6_multi_worker");
    let prog = dir.file("srv_workers.mr");
    let port = free_port();
    fs::write(
        &prog,
        format!(
            r#"
fn handle(req: Request) -> Response {{
    if req.path == "/slow" {{
        time.sleep_ms(60)
        return http.text(200, "slow-ok")
    }}
    return http.text(200, "fast:" + req.path)
}}

fn main() {{
    http.serve("127.0.0.1:{}", handle, 4)
}}
"#,
            port
        ),
    )
    .unwrap();

    let _child = ChildGuard(
        Command::new(mora_bin())
            .arg("run")
            .arg(&prog)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn multi-worker http.serve"),
    );
    wait_for_port(port);

    // Part (a): 5 sequential HTTP/1.1 requests over ONE TCP socket verify server keep-alive
    let mut sock = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    sock.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
    for idx in 0..5 {
        let conn_hdr = if idx == 4 { "close" } else { "keep-alive" };
        let req = format!(
            "GET /a{} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: {}\r\n\r\n",
            idx, port, conn_hdr
        );
        sock.write_all(req.as_bytes()).unwrap();
        let header_end = loop {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
            let n = sock.read(&mut tmp).unwrap();
            assert!(n > 0, "unexpected EOF while waiting for response #{}", idx);
            buf.extend_from_slice(&tmp[..n]);
        };
        let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
        let cl: usize = head
            .lines()
            .find_map(|l| {
                let (k, v) = l.split_once(':')?;
                if k.trim().eq_ignore_ascii_case("content-length") {
                    v.trim().parse().ok()
                } else {
                    None
                }
            })
            .expect("content-length header");
        while buf.len() < header_end + cl {
            let n = sock.read(&mut tmp).unwrap();
            assert!(n > 0);
            buf.extend_from_slice(&tmp[..n]);
        }
        let body = String::from_utf8_lossy(&buf[header_end..header_end + cl]).into_owned();
        buf.drain(..header_end + cl);
        if idx < 4 {
            assert!(
                head.to_ascii_lowercase().contains("connection: keep-alive"),
                "expected keep-alive header on req #{}: {}",
                idx,
                head
            );
        }
        assert_eq!(body, format!("fast:/a{}", idx));
    }

    // Part (b): 4 concurrent /slow (60ms) requests must execute concurrently across workers (< 220ms)
    let start = Instant::now();
    let handles: Vec<_> = (0..4)
        .map(|_| {
            std::thread::spawn(move || {
                let (st, body) = send_sync_http(port, "GET", "/slow", None);
                assert_eq!(st, 200);
                assert_eq!(body, "slow-ok");
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_millis(220),
        "4 concurrent 60ms requests took too long ({:?}); workers not running concurrently?",
        elapsed
    );
}

fn parse_prefixed_f32(stdout: &str, prefix: &str) -> f32 {
    let line = stdout
        .lines()
        .find(|l| l.starts_with(prefix))
        .unwrap_or_else(|| panic!("missing prefix '{}' in stdout:\n{}", prefix, stdout));
    line[prefix.len()..]
        .trim()
        .parse::<f32>()
        .unwrap_or_else(|e| panic!("failed parsing float for '{}': {:?} ({})", prefix, e, line))
}

fn parse_tensor_preview_vals(stdout: &str) -> Vec<f32> {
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

#[test]
fn p7_gguf_k_quants_q4_k_and_q6_k_parity_across_interp_vm_and_native() {
    let dir = TempDirGuard::new("p7_kquant");
    let gguf_path = dir.file("kquant_model.gguf");
    let save_mr = dir.file("save_kq.mr");
    let infer_mr = dir.file("infer_kq.mr");
    let native_bin = dir.file("infer_kq_native");

    // 1. Create a GGUF file containing Q4_K_M (256 elems) and Q6_K (512 elems) via gguf.save
    fs::write(
        &save_mr,
        r#"
fn main() {
    let p = env.get("MORA_TEST_KQ_GGUF")
    gguf.set_meta(p, "general.architecture", "mora-kquant-e2e")
    let base_q4 = (ones(8, 32) * 0.5) + (rand(8, 32) - 0.5) * 0.4
    let base_q6 = (ones(16, 32) * -0.25) + (rand(16, 32) - 0.5) * 0.6
    gguf.save(p, "w_q4k", base_q4, "q4_k_m")
    gguf.save(p, "w_q6k", base_q6, "q6_k")
    gguf.save(p, "w_q4_ref", base_q4, "f32")
    gguf.save(p, "w_q6_ref", base_q6, "f32")
    print("saved")
}
"#,
    )
    .unwrap();

    let save_out = Command::new(mora_bin())
        .arg("run")
        .arg(&save_mr)
        .env("MORA_TEST_KQ_GGUF", &gguf_path)
        .output()
        .unwrap();
    assert!(
        save_out.status.success(),
        "save_kq failed: {}",
        String::from_utf8_lossy(&save_out.stderr)
    );

    // Inspect binary GGUF header directly: type 12 (Q4_K) and type 14 (Q6_K)
    let gf = mora::gguf::GgufFile::open(&gguf_path).unwrap();
    let t4 = gf.tensors.iter().find(|t| t.name == "w_q4k").unwrap();
    let t6 = gf.tensors.iter().find(|t| t.name == "w_q6k").unwrap();
    assert_eq!(t4.ggml_type, 12);
    assert_eq!(t6.ggml_type, 14);

    fs::write(
        &infer_mr,
        r#"
fn main() {
    let p = env.get("MORA_TEST_KQ_GGUF")
    let arch = gguf.meta(p, "general.architecture")
    let w1: f32[8, 32] = gguf.load(p, "w_q4k")
    let w2: f32[16, 32] = gguf.load(p, "w_q6k")
    let ref1: f32[8, 32] = gguf.load(p, "w_q4_ref")
    let ref2: f32[16, 32] = gguf.load(p, "w_q6_ref")
    let x = ones(2, 8) * 0.5
    let h = relu(x @ w1)
    let out = h @ transpose(w2)
    print("arch=" + arch)
    print("out_mean=" + str(mean(out)))
    print("q4_mse=" + str(mean((w1 - ref1) * (w1 - ref1))))
    print("q6_mse=" + str(mean((w2 - ref2) * (w2 - ref2))))
    print("sum=" + str(sum(out)))
}
"#,
    )
    .unwrap();

    let build_out = Command::new(mora_bin())
        .arg("build")
        .arg(&infer_mr)
        .arg("-o")
        .arg(&native_bin)
        .arg("--native")
        .output()
        .unwrap();
    assert!(
        build_out.status.success(),
        "native build for kquant failed: {}",
        String::from_utf8_lossy(&build_out.stderr)
    );

    let out_interp = Command::new(mora_bin())
        .arg("run")
        .arg(&infer_mr)
        .env("MORA_TEST_KQ_GGUF", &gguf_path)
        .output()
        .unwrap();
    let out_vm = Command::new(mora_bin())
        .arg("run")
        .arg("--vm")
        .arg(&infer_mr)
        .env("MORA_TEST_KQ_GGUF", &gguf_path)
        .output()
        .unwrap();
    let out_native = Command::new(&native_bin)
        .env("MORA_TEST_KQ_GGUF", &gguf_path)
        .output()
        .unwrap();

    for (name, res) in [("interp", &out_interp), ("vm", &out_vm), ("native", &out_native)] {
        assert!(
            res.status.success(),
            "{} kquant run failed: stderr={}",
            name,
            String::from_utf8_lossy(&res.stderr)
        );
    }

    let s_interp = String::from_utf8_lossy(&out_interp.stdout);
    let s_vm = String::from_utf8_lossy(&out_vm.stdout);
    let s_nat = String::from_utf8_lossy(&out_native.stdout);

    assert!(s_nat.contains("arch=mora-kquant-e2e"), "stdout={}", s_nat);
    assert_eq!(s_interp, s_vm, "interp vs vm mismatch");

    let q4_mse = parse_prefixed_f32(&s_nat, "q4_mse=");
    let q6_mse = parse_prefixed_f32(&s_nat, "q6_mse=");
    assert!(q4_mse < 0.005, "q4_mse too high: {}", q4_mse);
    assert!(q6_mse < 0.0005, "q6_mse too high: {}", q6_mse);

    for key in ["out_mean=", "q4_mse=", "q6_mse=", "sum="] {
        let vi = parse_prefixed_f32(&s_interp, key);
        let vv = parse_prefixed_f32(&s_vm, key);
        let vn = parse_prefixed_f32(&s_nat, key);
        let tol = 1e-4_f32.max(1e-5 * vi.abs());
        assert!((vi - vv).abs() <= tol, "vm drift on {}: {} vs {}", key, vi, vv);
        assert!((vi - vn).abs() <= tol, "native drift on {}: {} vs {}", key, vi, vn);
    }
}

#[test]
fn p7_native_and_vm_autograd_train_xor_parity() {
    let dir = TempDirGuard::new("p7_xor_native");
    let xor_mr = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/train_xor.mr");
    let native_bin = dir.file("train_xor_native");

    let build_out = Command::new(mora_bin())
        .arg("build")
        .arg(&xor_mr)
        .arg("-o")
        .arg(&native_bin)
        .arg("--native")
        .output()
        .unwrap();
    assert!(
        build_out.status.success(),
        "native build for train_xor.mr failed: {}",
        String::from_utf8_lossy(&build_out.stderr)
    );

    let out_interp = Command::new(mora_bin()).arg("run").arg(&xor_mr).output().unwrap();
    let out_vm = Command::new(mora_bin())
        .arg("run")
        .arg("--vm")
        .arg(&xor_mr)
        .output()
        .unwrap();
    let out_native = Command::new(&native_bin).output().unwrap();

    for (name, res) in [("interp", &out_interp), ("vm", &out_vm), ("native", &out_native)] {
        assert!(
            res.status.success(),
            "{} train_xor failed: stderr={}",
            name,
            String::from_utf8_lossy(&res.stderr)
        );
    }

    let s_interp = String::from_utf8_lossy(&out_interp.stdout);
    let s_vm = String::from_utf8_lossy(&out_vm.stdout);
    let s_nat = String::from_utf8_lossy(&out_native.stdout);

    assert_eq!(s_interp, s_vm, "interp vs vm stdout mismatch");

    let init_i = parse_prefixed_f32(&s_interp, "initial_loss=");
    let final_i = parse_prefixed_f32(&s_interp, "final_loss=");
    let init_n = parse_prefixed_f32(&s_nat, "initial_loss=");
    let final_n = parse_prefixed_f32(&s_nat, "final_loss=");
    assert!(init_i > 0.20 && init_n > 0.20);
    assert!(final_i < 0.01 && final_n < 0.01);
    assert!((init_i - init_n).abs() < 1e-4, "{} vs {}", init_i, init_n);
    assert!((final_i - final_n).abs() < 1e-4, "{} vs {}", final_i, final_n);

    let preds_i = parse_tensor_preview_vals(&s_interp);
    let preds_n = parse_tensor_preview_vals(&s_nat);
    assert_eq!(preds_i.len(), 4);
    assert_eq!(preds_n.len(), 4);
    assert!(preds_n[0] < 0.12 && preds_n[1] > 0.88 && preds_n[2] > 0.88 && preds_n[3] < 0.12);
    for (a, b) in preds_i.iter().zip(preds_n.iter()) {
        assert!((a - b).abs() < 1e-4, "pred drift: {} vs {}", a, b);
    }
}

#[test]
fn p7_native_and_vm_autograd_all_ops_and_helper_fn_parity() {
    let dir = TempDirGuard::new("p7_ag_all_ops");
    let prog = dir.file("ag_all_ops.mr");
    let native_bin = dir.file("ag_all_ops_native");

    fs::write(
        &prog,
        r#"
fn forward_hidden(x: f32[2, 3], w1: f32[3, 4], b1: f32[4]) -> f32[2, 4] {
    let pre = x @ w1 + b1
    let act = silu(relu(-(-pre))) + 0.05
    return softmax(exp(log(act * 1.0)))
}

fn main() {
    let x: f32[2, 3] = json.parse("[[0.4,-0.2,0.7],[0.1,0.8,-0.5]]", f32[2, 3])
    let targets: f32[2, 2] = json.parse("[[1,0],[0,1]]", f32[2, 2])
    var w1: f32[3, 4] = json.parse("[[0.2,-0.1,0.3,0.4],[-0.3,0.5,0.1,-0.2],[0.1,0.2,-0.4,0.3]]", f32[3, 4])
    var b1: f32[4] = json.parse("[0.1,0.2,-0.1,0.0]", f32[4])
    var w2: f32[2, 4] = json.parse("[[0.3,-0.2,0.4,0.1],[-0.1,0.5,-0.2,0.3]]", f32[2, 4])

    autograd.reset()
    w1 = autograd.track(w1)
    b1 = autograd.track(b1)
    w2 = autograd.track(w2)

    let h = forward_hidden(x, w1, b1)
    let logits = h @ transpose(w2)
    let loss = cross_entropy(logits, targets) + (-(-mean(logits) * 0.01)) + 0.02 * sum(w2 * w2)
    autograd.backward(loss)

    let gw1 = autograd.grad(w1)
    let gb1 = autograd.grad(b1)
    let gw2 = autograd.grad(w2)

    w1 = autograd.detach(w1) - 0.5 * gw1
    b1 = autograd.detach(b1) - (gb1 / 2.0)
    w2 = autograd.detach(w2) - 0.5 * gw2

    print("loss=" + str(loss))
    print("gw1_mean=" + str(mean(gw1)))
    print("gb1_sum=" + str(sum(gb1)))
    print("gw2_mean=" + str(mean(gw2)))
    print("w1_after_sum=" + str(sum(w1)))
}
"#,
    )
    .unwrap();

    let build_out = Command::new(mora_bin())
        .arg("build")
        .arg(&prog)
        .arg("-o")
        .arg(&native_bin)
        .arg("--native")
        .output()
        .unwrap();
    assert!(
        build_out.status.success(),
        "native build for ag_all_ops failed: {}",
        String::from_utf8_lossy(&build_out.stderr)
    );

    let out_interp = Command::new(mora_bin()).arg("run").arg(&prog).output().unwrap();
    let out_vm = Command::new(mora_bin())
        .arg("run")
        .arg("--vm")
        .arg(&prog)
        .output()
        .unwrap();
    let out_native = Command::new(&native_bin).output().unwrap();

    for (name, res) in [("interp", &out_interp), ("vm", &out_vm), ("native", &out_native)] {
        assert!(
            res.status.success(),
            "{} ag_all_ops failed: stderr={}",
            name,
            String::from_utf8_lossy(&res.stderr)
        );
    }

    let s_interp = String::from_utf8_lossy(&out_interp.stdout);
    let s_vm = String::from_utf8_lossy(&out_vm.stdout);
    let s_nat = String::from_utf8_lossy(&out_native.stdout);

    assert_eq!(s_interp, s_vm, "interp vs vm mismatch");
    for key in ["loss=", "gw1_mean=", "gb1_sum=", "gw2_mean=", "w1_after_sum="] {
        let vi = parse_prefixed_f32(&s_interp, key);
        let vv = parse_prefixed_f32(&s_vm, key);
        let vn = parse_prefixed_f32(&s_nat, key);
        assert!(vi.is_finite() && vn.is_finite());
        assert!((vi - vv).abs() < 1e-4, "vm drift on {}: {} vs {}", key, vi, vv);
        assert!((vi - vn).abs() < 1e-4, "native drift on {}: {} vs {}", key, vi, vn);
    }
}

#[test]
fn p8_gpu_vulkan_live_compute_and_cpu_fallback_parity() {
    let dir = TempDirGuard::new("p8_gpu_vulkan");
    let mr = dir.file("gpu_parity.mr");
    let cpu_bin = dir.file("gpu_parity_cpu");
    let gpu_bin = dir.file("gpu_parity_vk");

    fs::write(
        &mr,
        r#"
fn mlp_fused(
    x: f32[Batch, 128],
    w1: f32[128, 128],
    b1: f32[128],
    w2: f32[128, 64],
    b2: f32[64]
) -> f32[Batch, 64] {
    let h = silu(x @ w1 + b1)
    return relu(h @ w2 + b2)
}

fn main() {
    let x = ones(64, 128) * 0.02
    let w1 = ones(128, 128) * 0.015
    let b1 = ones(128) * 0.03
    let w2 = ones(128, 64) * -0.01
    let b2 = ones(64) * 0.25

    let y = mlp_fused(x, w1, b1, w2, b2)

    let sb = ones(1) * 0.5
    let ys = sigmoid(y @ transpose(ones(16, 64)) + sb)

    let big_a = ones(256, 256) * 0.25
    let big_b = ones(256, 256) * 0.75
    let big_sum = big_a + big_b

    print("mlp_mean=" + str(mean(y)))
    print("sigmoid_mean=" + str(mean(ys)))
    print("elem_mean=" + str(mean(big_sum)))
}
"#,
    )
    .unwrap();

    let b_cpu = Command::new(mora_bin())
        .arg("build")
        .arg(&mr)
        .arg("-o")
        .arg(&cpu_bin)
        .arg("--native")
        .output()
        .unwrap();
    assert!(
        b_cpu.status.success(),
        "cpu build failed: {}",
        String::from_utf8_lossy(&b_cpu.stderr)
    );

    let b_gpu = Command::new(mora_bin())
        .arg("build")
        .arg(&mr)
        .arg("-o")
        .arg(&gpu_bin)
        .arg("--native")
        .arg("--gpu=vulkan")
        .output()
        .unwrap();
    assert!(
        b_gpu.status.success(),
        "vulkan gpu build failed: {}",
        String::from_utf8_lossy(&b_gpu.stderr)
    );

    let out_cpu = Command::new(&cpu_bin).output().unwrap();
    let out_gpu = Command::new(&gpu_bin)
        .env("MORA_GPU_TRACE", "1")
        .env("MORA_GPU_MIN_OPS", "1")
        .output()
        .unwrap();
    let out_fallback = Command::new(&gpu_bin)
        .env("MORA_GPU", "0")
        .env("MORA_GPU_TRACE", "1")
        .output()
        .unwrap();

    for (name, res) in [("cpu", &out_cpu), ("vulkan_gpu", &out_gpu), ("cpu_fallback", &out_fallback)] {
        assert!(
            res.status.success(),
            "{} run failed: stderr={}",
            name,
            String::from_utf8_lossy(&res.stderr)
        );
    }

    let s_cpu = String::from_utf8_lossy(&out_cpu.stdout);
    let s_gpu = String::from_utf8_lossy(&out_gpu.stdout);
    let s_fb = String::from_utf8_lossy(&out_fallback.stdout);
    let err_gpu = String::from_utf8_lossy(&out_gpu.stderr);
    let err_fb = String::from_utf8_lossy(&out_fallback.stderr);

    assert_eq!(s_cpu, s_fb, "MORA_GPU=0 fallback mismatch vs native CPU");
    assert!(err_fb.contains("disabled via MORA_GPU=0"));
    assert!(err_gpu.contains("[mora-gpu] summary backend=vulkan"));

    for key in ["mlp_mean=", "sigmoid_mean=", "elem_mean="] {
        let vc = parse_prefixed_f32(&s_cpu, key);
        let vg = parse_prefixed_f32(&s_gpu, key);
        assert!(
            (vc - vg).abs() < 1e-3,
            "gpu parity drift on {}: cpu={} vs gpu={}",
            key,
            vc,
            vg
        );
    }

    if err_gpu.contains("available=1") {
        assert!(
            !err_gpu.contains("matmul_dispatches=0 "),
            "expected live Vulkan matmul dispatch on host GPU: {}",
            err_gpu
        );
        assert!(
            !err_gpu.contains("elem_dispatches=0 "),
            "expected live Vulkan elemwise dispatch on host GPU: {}",
            err_gpu
        );
    }
}

#[test]
fn p8_gpu_cuda_metal_shader_emission_and_ir_fusion() {
    let dir = TempDirGuard::new("p8_gpu_emit");
    let mr = dir.file("gpu_emit_test.mr");
    fs::write(
        &mr,
        r#"
fn step(x: f32[8, 16], w: f32[16, 8], b: f32[8]) -> f32[8, 8] {
    return tanh(x @ w + b)
}
fn main() {
    let y = step(ones(8, 16), ones(16, 8), ones(8))
    print(mean(y))
}
"#,
    )
    .unwrap();

    let ir_out = Command::new(mora_bin())
        .arg("ir")
        .arg(&mr)
        .arg("--gpu=vulkan")
        .output()
        .unwrap();
    assert!(
        ir_out.status.success(),
        "mora ir --gpu failed: {}",
        String::from_utf8_lossy(&ir_out.stderr)
    );
    let ir_stdout = String::from_utf8_lossy(&ir_out.stdout);
    let ir_stderr = String::from_utf8_lossy(&ir_out.stderr);
    assert!(ir_stdout.contains("GPU_MATMUL_FUSED("));
    assert!(ir_stdout.contains("act=tanh"));
    assert!(ir_stderr.contains("GpuPlanStats: target=vulkan, fused_matmuls=1"));

    let cu_host = dir.file("host_cuda.cu");
    let cu_kern = dir.file("kernels.cu");
    let b_cu = Command::new(mora_bin())
        .arg("build")
        .arg(&mr)
        .arg("-o")
        .arg(&cu_host)
        .arg("--emit-c")
        .arg("--gpu=cuda")
        .arg("--emit-gpu")
        .arg(&cu_kern)
        .output()
        .unwrap();
    assert!(
        b_cu.status.success(),
        "cuda emit failed: {}",
        String::from_utf8_lossy(&b_cu.stderr)
    );
    let cu_host_src = fs::read_to_string(&cu_host).unwrap();
    let cu_kern_src = fs::read_to_string(&cu_kern).unwrap();
    assert!(cu_host_src.contains("cudaMalloc"));
    assert!(cu_host_src.contains("mora_gpu_matmul_fused"));
    assert!(cu_kern_src.contains("__global__ void mora_cuda_matmul_fused_kernel"));
    assert!(cu_kern_src.contains("__shared__ float tileA"));

    let mtl_host = dir.file("host_metal.mm");
    let mtl_kern = dir.file("kernels.metal");
    let b_mtl = Command::new(mora_bin())
        .arg("build")
        .arg(&mr)
        .arg("-o")
        .arg(&mtl_host)
        .arg("--emit-c")
        .arg("--gpu=metal")
        .arg("--emit-gpu")
        .arg(&mtl_kern)
        .output()
        .unwrap();
    assert!(
        b_mtl.status.success(),
        "metal emit failed: {}",
        String::from_utf8_lossy(&b_mtl.stderr)
    );
    let mtl_host_src = fs::read_to_string(&mtl_host).unwrap();
    let mtl_kern_src = fs::read_to_string(&mtl_kern).unwrap();
    assert!(mtl_host_src.contains("MTLCreateSystemDefaultDevice"));
    assert!(mtl_host_src.contains("mora_gpu_matmul_fused"));
    assert!(mtl_kern_src.contains("#include <metal_stdlib>"));
    assert!(mtl_kern_src.contains("kernel void mora_metal_matmul_fused"));
}

#[test]
fn p9_slim_mora_rt_bundle_build_and_run() {
    let dir = TempDirGuard::new("p9_mora_rt");
    let mr = dir.file("app.mr");
    let out_bin = dir.file("app_bundled");

    fs::write(
        &mr,
        r#"
fn main() {
    let tag = env.get_or("MORA_RT_TEST_TAG", "mora-rt-ok")
    let x = ones(2, 4) * 3.0
    print("tag=" + tag + " sum=" + str(sum(x)))
}
"#,
    )
    .unwrap();

    // Standalone unbundled mora-rt reports stub notice and exits non-zero.
    let unbundled = Command::new(mora_rt_bin()).output().unwrap();
    assert!(!unbundled.status.success());
    assert!(String::from_utf8_lossy(&unbundled.stderr).contains("mora-rt:"));

    let bld = Command::new(mora_bin())
        .arg("build")
        .arg(&mr)
        .arg("-o")
        .arg(&out_bin)
        .arg("--runtime")
        .arg(mora_rt_bin())
        .output()
        .unwrap();
    assert!(
        bld.status.success(),
        "bundle build with mora-rt failed: {}",
        String::from_utf8_lossy(&bld.stderr)
    );

    let mora_size = fs::metadata(mora_bin()).unwrap().len();
    let rt_bundle_size = fs::metadata(&out_bin).unwrap().len();
    assert!(
        rt_bundle_size < mora_size,
        "expected mora-rt bundle ({} B) to be smaller than mora CLI binary ({} B)",
        rt_bundle_size,
        mora_size
    );

    let run_res = Command::new(&out_bin)
        .env("MORA_RT_TEST_TAG", "custom-tag")
        .output()
        .unwrap();
    assert!(
        run_res.status.success(),
        "bundled mora-rt app failed: {}",
        String::from_utf8_lossy(&run_res.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run_res.stdout).trim(),
        "tag=custom-tag sum=24"
    );

    // --slim rejects db.* usage statically at bundle time.
    let db_mr = dir.file("db_app.mr");
    let db_out = dir.file("db_slim_app");
    fs::write(
        &db_mr,
        "fn main() {\n    print(db.exec(\":memory:\", \"CREATE TABLE t (x INT)\"))\n}\n",
    )
    .unwrap();
    let bad_slim = Command::new(mora_bin())
        .arg("build")
        .arg(&db_mr)
        .arg("-o")
        .arg(&db_out)
        .arg("--slim")
        .output()
        .unwrap();
    assert!(!bad_slim.status.success());
    let err_slim = String::from_utf8_lossy(&bad_slim.stderr);
    assert!(
        err_slim.contains("db.*") || err_slim.contains("SQLite"),
        "unexpected stderr: {}",
        err_slim
    );
}

#[test]
fn p9_package_manifest_mora_toml_init_pkg_and_imports() {
    let dir = TempDirGuard::new("p9_pkg");
    let app_dir = dir.file("demo_pkg_app");

    // 1. Scaffold new project with `mora init`
    let init_out = Command::new(mora_bin())
        .arg("init")
        .arg(&app_dir)
        .arg("--name")
        .arg("demo_pkg_app")
        .output()
        .unwrap();
    assert!(
        init_out.status.success(),
        "mora init failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );
    assert!(app_dir.join("mora.toml").is_file());
    assert!(app_dir.join("src/main.mr").is_file());

    // 2. Create a local library package with its own mora.toml + submodules
    let lib_dir = app_dir.join("libs/math_pkg");
    fs::create_dir_all(lib_dir.join("src")).unwrap();
    fs::write(
        lib_dir.join("mora.toml"),
        "[package]\nname = \"math_pkg\"\nversion = \"0.1.0\"\nentry = \"src/lib.mr\"\n",
    )
    .unwrap();
    fs::write(
        lib_dir.join("src/lib.mr"),
        "fn scale_sum(x: f32[N], s: f32) -> f32 {\n    return sum(x * s)\n}\n",
    )
    .unwrap();
    fs::write(
        lib_dir.join("src/extra.mr"),
        "fn bonus_bias(v: f32) -> f32 {\n    return v + 10.0\n}\n",
    )
    .unwrap();

    // 3. Register dependency via `mora pkg add`
    let add_out = Command::new(mora_bin())
        .current_dir(&app_dir)
        .args(["pkg", "add", "math_pkg", "--path", "./libs/math_pkg"])
        .output()
        .unwrap();
    assert!(
        add_out.status.success(),
        "mora pkg add failed: {}",
        String::from_utf8_lossy(&add_out.stderr)
    );

    // 4. Write src/helper.mr and src/main.mr mixing package + relative imports
    fs::write(
        app_dir.join("src/helper.mr"),
        "fn half_val(v: f32) -> f32 {\n    return v * 0.5\n}\n",
    )
    .unwrap();
    fs::write(
        app_dir.join("src/main.mr"),
        r#"
import "math_pkg"
import "math_pkg/extra"
import "./helper.mr"

fn main() {
    let v = ones(4)
    let a = scale_sum(v, 3.0)
    let b = bonus_bias(a)
    print("result=" + str(half_val(b)))
}
"#,
    )
    .unwrap();

    // 5. Inspect, verify, and lock dependencies
    let list_out = Command::new(mora_bin())
        .current_dir(&app_dir)
        .args(["pkg", "list", "--json"])
        .output()
        .unwrap();
    assert!(list_out.status.success());
    let list_json: Value = serde_json::from_slice(&list_out.stdout).unwrap();
    assert_eq!(list_json["name"], "demo_pkg_app");
    assert_eq!(list_json["dependencies"][0]["name"], "math_pkg");

    let chk_out = Command::new(mora_bin())
        .current_dir(&app_dir)
        .args(["pkg", "check"])
        .output()
        .unwrap();
    assert!(
        chk_out.status.success(),
        "mora pkg check failed: {}",
        String::from_utf8_lossy(&chk_out.stderr)
    );

    let lock_out = Command::new(mora_bin())
        .current_dir(&app_dir)
        .args(["pkg", "lock", "--json"])
        .output()
        .unwrap();
    assert!(
        lock_out.status.success(),
        "mora pkg lock failed: {}",
        String::from_utf8_lossy(&lock_out.stderr)
    );
    let lock_json: Value = serde_json::from_slice(&lock_out.stdout).unwrap();
    assert_eq!(lock_json["packages"][0]["sha256"].as_str().unwrap().len(), 64);
    assert!(app_dir.join("mora.lock").is_file());

    // 6. Run & compile native without explicit file argument (uses mora.toml entry)
    let run_out = Command::new(mora_bin())
        .current_dir(&app_dir)
        .arg("run")
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "mora run (manifest entry) failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run_out.stdout).trim(), "result=11");

    let native_out_path = dir.file("pkg_native_bin");
    let build_out = Command::new(mora_bin())
        .current_dir(&app_dir)
        .arg("build")
        .arg("-o")
        .arg(&native_out_path)
        .arg("--native")
        .output()
        .unwrap();
    assert!(
        build_out.status.success(),
        "mora build -o <out> --native failed: {}",
        String::from_utf8_lossy(&build_out.stderr)
    );
    let exec_native = Command::new(&native_out_path).output().unwrap();
    assert!(exec_native.status.success());
    assert_eq!(String::from_utf8_lossy(&exec_native.stdout).trim(), "result=11");

    // 7. Unknown package import reports E0204 cleanly
    let bad_mr = app_dir.join("src/bad_imp.mr");
    fs::write(&bad_mr, "import \"unknown_pkg\"\nfn main() {}\n").unwrap();
    let bad_chk = Command::new(mora_bin())
        .current_dir(&app_dir)
        .arg("check")
        .arg(&bad_mr)
        .output()
        .unwrap();
    assert!(!bad_chk.status.success());
    assert!(String::from_utf8_lossy(&bad_chk.stderr).contains("E0204"));
}

#[test]
fn p10_lsp_phase3_rename_code_actions_and_semantic_tokens() {
    use mora::lsp::{path_to_uri, read_lsp_message, write_lsp_message};

    let dir = TempDirGuard::new("p10_lsp_phase3");
    let pkg_dir = dir.path.join("pkgs/mathpkg");
    fs::create_dir_all(&pkg_dir).unwrap();
    let pkg_lib = pkg_dir.join("lib.mr");
    fs::write(&pkg_lib, "fn pkg_double(v: i64) -> i64 {\n    return v * 2\n}\n").unwrap();
    fs::write(
        dir.file("mora.toml"),
        "[package]\nname = \"ws\"\nversion = \"0.1.0\"\nentry = \"main.mr\"\n\n[dependencies]\nmathpkg = \"pkgs/mathpkg/lib.mr\"\n",
    )
    .unwrap();

    let helper_path = dir.file("helper.mr");
    fs::write(
        &helper_path,
        "fn proj(x: f32[2, 3]) -> f32[2, 3] {\n    return relu(x)\n}\n",
    )
    .unwrap();
    let main_path = dir.file("main.mr");
    let main_src = "import \"./helper.mr\"\nimport \"mathpkg\"\nfn run(a: f32[2, 3], w: f32[5, 3]) -> f32[2, 5] {\n    let n = pkg_double(2)\n    let p = proj(a)\n    return p @ w\n}\n";
    fs::write(&main_path, main_src).unwrap();

    let root_uri = path_to_uri(&dir.path);
    let helper_uri = path_to_uri(&helper_path);
    let main_uri = path_to_uri(&main_path);
    let pkg_uri = path_to_uri(&pkg_lib);

    let mut child = Command::new(mora_bin())
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mora lsp");
    let mut stdin = child.stdin.take().unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());

    let read_response = |id: i64, rdr: &mut BufReader<std::process::ChildStdout>| -> Value {
        loop {
            let msg = read_lsp_message(rdr)
                .expect("read lsp frame")
                .expect("unexpected EOF from mora lsp");
            if msg.get("id").and_then(|v| v.as_i64()) == Some(id) {
                return msg;
            }
        }
    };

    write_lsp_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "rootUri": root_uri }
        }),
    )
    .unwrap();
    let init = read_response(1, &mut reader);
    let caps = &init["result"]["capabilities"];
    assert!(caps["referencesProvider"].as_bool().unwrap());
    assert!(caps["workspaceSymbolProvider"].as_bool().unwrap());
    assert!(caps["codeActionProvider"].is_object());
    assert!(caps["semanticTokensProvider"]["full"].as_bool().unwrap());

    write_lsp_message(
        &mut stdin,
        &json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
    )
    .unwrap();
    write_lsp_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": main_uri,
                    "languageId": "mora",
                    "version": 1,
                    "text": main_src
                }
            }
        }),
    )
    .unwrap();

    // Go to definition into package import `"mathpkg"`
    write_lsp_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0", "id": 2, "method": "textDocument/definition",
            "params": { "textDocument": { "uri": main_uri }, "position": { "line": 1, "character": 10 } }
        }),
    )
    .unwrap();
    assert_eq!(read_response(2, &mut reader)["result"]["uri"].as_str(), Some(pkg_uri.as_str()));

    // Cross-file rename `proj` -> `project_layer`
    write_lsp_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0", "id": 3, "method": "textDocument/rename",
            "params": {
                "textDocument": { "uri": main_uri },
                "position": { "line": 4, "character": 14 },
                "newName": "project_layer"
            }
        }),
    )
    .unwrap();
    let rename_resp = read_response(3, &mut reader);
    let changes = rename_resp["result"]["changes"].as_object().unwrap();
    assert!(changes.contains_key(&main_uri));
    assert!(changes.contains_key(&helper_uri));

    // CodeAction quick-fix for `p @ w` (`E0301`) on line 5
    write_lsp_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0", "id": 4, "method": "textDocument/codeAction",
            "params": {
                "textDocument": { "uri": main_uri },
                "range": { "start": { "line": 5, "character": 0 }, "end": { "line": 5, "character": 20 } },
                "context": { "diagnostics": [] }
            }
        }),
    )
    .unwrap();
    let actions = read_response(4, &mut reader)["result"].as_array().unwrap().clone();
    assert!(!actions.is_empty());
    assert!(actions[0]["title"].as_str().unwrap().contains("transpose"));

    // Semantic tokens
    write_lsp_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0", "id": 5, "method": "textDocument/semanticTokens/full",
            "params": { "textDocument": { "uri": main_uri } }
        }),
    )
    .unwrap();
    let st_data = read_response(5, &mut reader)["result"]["data"]
        .as_array()
        .unwrap()
        .clone();
    assert!(!st_data.is_empty());
    assert_eq!(st_data.len() % 5, 0);

    write_lsp_message(
        &mut stdin,
        &json!({ "jsonrpc": "2.0", "id": 6, "method": "shutdown", "params": null }),
    )
    .unwrap();
    let _ = read_response(6, &mut reader);
    write_lsp_message(
        &mut stdin,
        &json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    )
    .unwrap();
    let status = child.wait().unwrap();
    assert!(status.success());
}

#[test]
fn p11_bootstrap_tahap0_1_map_os_proc_and_str_bytes() {
    let dir = TempDirGuard::new("tahap0_1");
    let script = dir.file("boot_probe.mr");
    let c_src = dir.file("probe.c");
    let c_exe = dir.file("probe_bin");
    let bundle_bin = dir.file("boot_probe_bundle");

    let mr_code = format!(
        r##"fn main() {{
    let args: list[str] = os.args()
    var counts: map[str, i64] = {{}}
    for a in args {{
        counts[a] = counts.get(a, 0) + 1
    }}
    let first_byte: i64 = str.byte_at(args[0], 0)
    let first_ch: str = str.from_byte(first_byte)
    print("ARGS=" + str(len(args)) + " CH=" + first_ch + " CNT=" + str(counts["alpha"]))

    let sh_res: ProcResult = proc.run("sh", ["-c", "printf '%s' \"$MORA_TAG\""], {{ "MORA_TAG": "boot01" }})
    assert_eq(sh_res.status, 0)
    assert_eq(sh_res.stdout, "boot01")

    let c_code: str = "#include <stdio.h>\nint main(void) {{ printf(\"C_OK\"); return 0; }}\n"
    fs.write({c_src_lit}, c_code)
    let cc_res: ProcResult = proc.run("cc", [{c_src_lit}, "-o", {c_exe_lit}])
    if cc_res.status == 0 {{
        let run_c: ProcResult = proc.run({c_exe_lit}, [])
        assert_eq(run_c.status, 0)
        assert_eq(run_c.stdout, "C_OK")
        print("CC=OK")
    }}

    try {{
        os.exit(7)
    }} catch err {{
        print("UNEXPECTED_CATCH=" + err.message)
    }}
}}
"##,
        c_src_lit = serde_json::to_string(&c_src.to_string_lossy().as_ref()).unwrap(),
        c_exe_lit = serde_json::to_string(&c_exe.to_string_lossy().as_ref()).unwrap(),
    );
    fs::write(&script, mr_code).expect("write script");

    // 1. `mora run script.mr -- alpha --custom`
    let run_out = Command::new(mora_bin())
        .arg("run")
        .arg(&script)
        .arg("--")
        .arg("alpha")
        .arg("--custom")
        .output()
        .expect("run mora");
    assert_eq!(
        run_out.status.code(),
        Some(7),
        "expected exit code 7, stderr={}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    assert!(
        run_out.stderr.is_empty(),
        "expected silent os.exit, got stderr={}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    let stdout_str = String::from_utf8_lossy(&run_out.stdout);
    assert!(stdout_str.contains("ARGS=2 CH=a CNT=1"), "stdout={}", stdout_str);
    assert!(!stdout_str.contains("UNEXPECTED_CATCH"), "stdout={}", stdout_str);

    // 2. Standalone bundled executable via `mora-rt` forwards args & exits 7 silently
    let bld = Command::new(mora_bin())
        .arg("build")
        .arg(&script)
        .arg("-o")
        .arg(&bundle_bin)
        .arg("--runtime")
        .arg(mora_rt_bin())
        .output()
        .expect("build bundle");
    assert!(
        bld.status.success(),
        "bundle build failed: {}",
        String::from_utf8_lossy(&bld.stderr)
    );

    let bundle_run = Command::new(&bundle_bin)
        .arg("alpha")
        .arg("--extra")
        .output()
        .expect("run bundled binary");
    assert_eq!(bundle_run.status.code(), Some(7));
    assert!(
        bundle_run.stderr.is_empty(),
        "expected silent bundled os.exit, got stderr={}",
        String::from_utf8_lossy(&bundle_run.stderr)
    );
    let bundle_stdout = String::from_utf8_lossy(&bundle_run.stdout);
    assert!(
        bundle_stdout.contains("ARGS=2 CH=a CNT=1"),
        "bundle_stdout={}",
        bundle_stdout
    );

    // 3. VM backend rejects map literal with E0501
    let vm_script = dir.file("vm_map.mr");
    fs::write(
        &vm_script,
        "fn main() {\n    let m: map[str, i64] = { \"a\": 1 }\n    print(m.len())\n}\n",
    )
    .unwrap();
    let vm_out = Command::new(mora_bin())
        .arg("run")
        .arg("--vm")
        .arg(&vm_script)
        .output()
        .expect("run vm");
    assert!(!vm_out.status.success());
    let vm_err = String::from_utf8_lossy(&vm_out.stderr);
    assert!(vm_err.contains("E0501"), "expected E0501, stderr={}", vm_err);
}

#[test]
fn p12_native_tahap0_2a_str_list_for_in_and_schema() {
    let dir = TempDirGuard::new("tahap0_2a_native");
    let script = dir.file("mini_compiler_subset.mr");
    let native_bin = dir.file("mini_compiler_subset_bin");

    let code = r#"
schema Program {
    tokens: list[Token]
    meta: Meta
}

schema Meta {
    name: str
    count: i64
}

schema Token {
    kind: str
    lexeme: str
    line: i64
}

fn tokenize_line(line_no: i64, raw: str) -> list[Token] {
    let cleaned: str = str.trim(raw)
    if cleaned == "" || str.starts_with(cleaned, "//") {
        return []
    }
    let words: list[str] = str.split(cleaned, " ")
    var out: list[Token] = []
    for w in words {
        if w == "" {
            continue
        }
        var kind: str = "IDENT"
        if w == "fn" || w == "let" || w == "return" {
            kind = "KW"
        }
        out.push(Token { kind: kind, lexeme: w, line: line_no })
    }
    return out
}

fn main() {
    let sample: str = "  fn main  let  x  \n// skip\nreturn x"
    let lines: list[str] = str.split(sample, "\n")
    var prog: Program = Program { tokens: [], meta: Meta { name: "demo", count: 0 } }
    var line_idx: i64 = 1
    for ln in lines {
        let toks: list[Token] = tokenize_line(line_idx, ln)
        for t in toks {
            prog.tokens.push(t)
        }
        line_idx = line_idx + 1
    }
    prog.meta.count = len(prog.tokens)
    prog.tokens[0].lexeme = str.upper(prog.tokens[0].lexeme)

    // CoW snapshot isolation (list, nested list, schema.list, for-in mutation)
    var xs: list[str] = ["a", "b"]
    let snap: list[str] = xs
    xs.push("c")
    xs[0] = "z"
    assert_eq_check(snap, ["a", "b"])
    assert_eq_check(xs, ["z", "b", "c"])
    let appended: list[str] = append(xs, "d")
    assert_eq_check(xs, ["z", "b", "c"])
    assert_eq_check(appended, ["z", "b", "c", "d"])

    var iter_src: list[i64] = [1, 2, 3]
    var sum_iter: i64 = 0
    for item in iter_src {
        if item == 1 {
            iter_src.push(99)
        }
        if item == 2 {
            continue
        }
        if item == 99 {
            break
        }
        sum_iter = sum_iter + item
    }
    print("ITER_SUM=" + str(sum_iter) + " SRC=" + str(iter_src))

    var nested: list[list[i64]] = [[1, 2]]
    let nsnap: list[list[i64]] = nested
    nested[0].push(3)
    nested[0][0] = 77
    print("NSNAP=" + str(nsnap) + " NESTED=" + str(nested))

    let bsnap: Program = prog
    prog.tokens.push(Token { kind: "EOF", lexeme: "", line: 4 })
    print("BSNAP_LEN=" + str(bsnap.tokens.len()) + " PROG_LEN=" + str(prog.tokens.len()))

    // All 12 str.* primitives + UTF-8 + int/str conversions
    let joined: str = str.join(["Alpha", "Beta", "Gamma"], "::")
    let sub: str = str.slice(joined, 0, 11)
    let rep: str = str.replace(sub, "::", "-")
    let rep_empty: str = str.replace("ab", "", ".")
    let split_empty: list[str] = str.split("xy", "")
    let b0: i64 = str.byte_at("AZ", 0)
    let fb: str = str.from_byte(34) + str.from_byte(b0) + str.from_byte(34)
    print(
        str.lower(rep) +
            "|" +
            str(str.contains(joined, "Beta")) +
            "|" +
            str(str.starts_with(joined, "Alpha")) +
            "|" +
            str(str.ends_with(joined, "Gamma")) +
            "|" +
            rep_empty +
            "|" +
            str(split_empty) +
            "|" +
            fb +
            "|" +
            str(int(" 42 ")) +
            "|" +
            str(len("halo"))
    )

    // Tensor shape iteration & list[i64] conversion
    let mat = zeros(2, 3)
    var shape_sum: i64 = 0
    for d in mat.shape {
        shape_sum = shape_sum + d
    }
    let shape_list: list[i64] = mat.shape
    print("SHAPE=" + str(shape_sum) + " LIST=" + str(shape_list) + " EQ=" + str(str(shape_list) == "[2, 3]"))
    print(prog)
}

fn assert_eq_check(a: list[str], b: list[str]) {
    if str(a) != str(b) {
        print("MISMATCH: " + str(a) + " vs " + str(b))
    }
}
"#;
    fs::write(&script, code).expect("write mini compiler subset script");

    let interp_out = Command::new(mora_bin())
        .arg("run")
        .arg(&script)
        .output()
        .expect("run interpreter");
    assert!(
        interp_out.status.success(),
        "interpreter failed: {}",
        String::from_utf8_lossy(&interp_out.stderr)
    );

    let bld_out = Command::new(mora_bin())
        .arg("build")
        .arg(&script)
        .arg("-o")
        .arg(&native_bin)
        .arg("--native")
        .output()
        .expect("build native");
    assert!(
        bld_out.status.success(),
        "native build failed: {}",
        String::from_utf8_lossy(&bld_out.stderr)
    );

    let nat_out = Command::new(&native_bin)
        .output()
        .expect("run native binary");
    assert!(
        nat_out.status.success(),
        "native execution failed: {}",
        String::from_utf8_lossy(&nat_out.stderr)
    );

    assert_eq!(
        String::from_utf8_lossy(&nat_out.stdout),
        String::from_utf8_lossy(&interp_out.stdout),
        "native output differed from interpreter"
    );
    let out_txt = String::from_utf8_lossy(&nat_out.stdout);
    assert!(!out_txt.contains("MISMATCH:"), "stdout={}", out_txt);
    assert!(out_txt.contains("ITER_SUM=4 SRC=[1, 2, 3, 99]"));
    assert!(out_txt.contains("NSNAP=[[1, 2]] NESTED=[[77, 2, 3]]"));
    assert!(out_txt.contains("BSNAP_LEN=6 PROG_LEN=7"));
    assert!(out_txt.contains("alpha-beta|true|true|true|.a.b.|[\"x\", \"y\"]|\"A\"|42|4"));
    assert!(out_txt.contains("SHAPE=5 LIST=[2, 3] EQ=true"));
    assert!(out_txt.contains("Program { meta: Meta { count: 6, name: \"demo\" }, tokens: [Token { kind: \"KW\", lexeme: \"FN\", line: 1 }"));

    // Verify interpreter-only llm.* still emits E0501 under --native
    let e0501_llm = dir.file("e0501_llm.mr");
    fs::write(&e0501_llm, "fn main() {\n    print(llm.ask(\"ping\"))\n}\n").unwrap();
    let e0501_out = Command::new(mora_bin())
        .arg("build")
        .arg(&e0501_llm)
        .arg("-o")
        .arg(dir.file("e0501_llm_bin"))
        .arg("--native")
        .output()
        .unwrap();
    assert!(!e0501_out.status.success());
    assert!(String::from_utf8_lossy(&e0501_out.stderr).contains("E0501"));
}

#[test]
fn p13_native_tahap0_2b_map_fs_os_proc_io() {
    use std::io::Write as _;
    use std::process::Stdio;

    let dir = TempDirGuard::new("tahap0_2b_native");
    let script = dir.file("sys_parity.mr");
    let native_bin = dir.file("sys_parity_bin");

    let code = r#"
schema Entry {
    tag: str
    count: i64
}

fn run_all() {
    let args: list[str] = os.args()
    let work: str = args[0]
    let line1: str = io.read_line()
    let line2: str = io.read_line()
    print("ARGS=" + str(args.len()) + "|" + args[1] + "|" + args[2])
    print("STDIN=" + line1 + "|" + line2)
    io.eprint("ERR_MSG:" + line1)
    io.eprint(123)

    // 1. Maps: str/i64/bool keys, duplicate keys, empty {}, CoW isolation, nested schema/list mutation
    var scores: map[str, i64] = { "beta": 20, "alpha": 10, "alpha": 15 }
    let snap_scores: map[str, i64] = scores
    scores["gamma"] = 30
    scores["beta"] = 25
    let rem_hit: bool = scores.remove("alpha")
    let rem_miss: bool = scores.remove("none")
    print("SCORES=" + str(scores) + " SNAP=" + str(snap_scores))
    print("MAP_OPS=" + str(scores.len()) + "|" + str(len(scores)) + "|" + str(scores.has("beta")) + "|" + str(scores.has("alpha")) + "|" + str(scores.get("beta", -1)) + "|" + str(scores.get("missing", -1)) + "|" + str(rem_hit) + "|" + str(rem_miss))
    print("KEYS=" + str(scores.keys()) + " VALS=" + str(scores.values()))

    let empty_m: map[str, i64] = {}
    print("EMPTY_EQ=" + str(str(empty_m) == "{}") + "|" + str(empty_m.len() == 0) + "|" + str(str(scores) == str(snap_scores)) + "|" + str(str(scores) != str(snap_scores)))

    let imap: map[i64, str] = { 10: "ten", -2: "neg", 0: "zero" }
    print("IMAP=" + str(imap) + " K=" + str(imap.keys()) + " V=" + str(imap[-2]))

    var bmap: map[bool, list[i64]] = { true: [1, 2], false: [9] }
    let bsnap: map[bool, list[i64]] = bmap
    bmap[true].push(3)
    var vals_view: list[list[i64]] = bmap.values()
    vals_view[0].push(99)
    print("BMAP=" + str(bmap) + " BSNAP=" + str(bsnap) + " VALVIEW=" + str(vals_view))

    var smap: map[str, Entry] = { "k": Entry { tag: "init", count: 1 } }
    let ssnap: map[str, Entry] = smap
    smap["k"].count = 42
    print("SMAP=" + str(smap) + " SSNAP=" + str(ssnap))

    // 2. Filesystem operations
    let nested_dir: str = work + "/sub/inner"
    fs.mkdir(nested_dir)
    let file_b: str = nested_dir + "/b.txt"
    let file_a: str = nested_dir + "/a.txt"
    fs.write(file_a, "hello-a")
    fs.write(file_b, "hello-b\nline2")
    fs.write(work + "/sub/auto_dir/c.txt", "nested-auto")
    let dir_entries: list[str] = fs.list_dir(nested_dir)
    print("FS_EXISTS=" + str(fs.exists(file_a)) + "|" + str(fs.is_dir(nested_dir)) + "|" + str(fs.is_dir(file_a)) + "|" + str(fs.exists(work + "/nope")))
    print("FS_LIST=" + str(dir_entries) + " READ=" + fs.read(file_b))
    fs.remove(file_a)
    print("FS_AFTER_RM_FILE=" + str(fs.exists(file_a)) + "|" + str(fs.list_dir(nested_dir)))
    fs.remove(work + "/sub")
    print("FS_AFTER_RM_DIR=" + str(fs.exists(work + "/sub")))

    // 3. Process execution
    let p_ok: ProcResult = proc.run("/bin/sh", ["-c", "printf 'out:%s:%s' \"$1\" \"$MORA_ENV_VAL\"; printf 'err:%s' \"$MORA_ENV_VAL\" >&2", "sh", "argX"], { "MORA_ENV_VAL": "mora123" })
    let p_same: ProcResult = proc.run("/bin/sh", ["-c", "printf 'out:%s:%s' \"$1\" \"$MORA_ENV_VAL\"; printf 'err:%s' \"$MORA_ENV_VAL\" >&2", "sh", "argX"], { "MORA_ENV_VAL": "mora123" })
    let p_fail: ProcResult = proc.run("/bin/sh", ["-c", "echo fail-out; echo fail-err >&2; exit 7"], {})
    print("PROC_OK=" + str(p_ok) + "|" + str(p_ok.status) + "|" + p_ok.stdout + "|" + p_ok.stderr)
    print("PROC_FAIL=" + str(p_fail.status) + "|" + str.trim(p_fail.stdout) + "|" + str.trim(p_fail.stderr))
    print("PROC_EQ=" + str(str(p_ok) == str(p_same)) + "|" + str(p_ok.status != p_fail.status))
}

fn main() {
    run_all()
}
"#;
    fs::write(&script, code).unwrap();

    let interp_work = dir.file("work_interp");
    let native_work = dir.file("work_native");
    fs::create_dir_all(&interp_work).unwrap();
    fs::create_dir_all(&native_work).unwrap();

    let stdin_payload = b"hello stdin\r\nsecond line\n";

    let mut interp_cmd = Command::new(mora_bin())
        .arg("run")
        .arg(&script)
        .arg("--")
        .arg(&interp_work)
        .arg("argA")
        .arg("argB")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn interpreter");
    interp_cmd
        .stdin
        .as_mut()
        .unwrap()
        .write_all(stdin_payload)
        .unwrap();
    let interp_out = interp_cmd.wait_with_output().expect("wait interpreter");
    assert!(
        interp_out.status.success(),
        "interpreter failed: {}",
        String::from_utf8_lossy(&interp_out.stderr)
    );

    let bld_out = Command::new(mora_bin())
        .arg("build")
        .arg(&script)
        .arg("-o")
        .arg(&native_bin)
        .arg("--native")
        .output()
        .expect("build native");
    assert!(
        bld_out.status.success(),
        "native build failed: {}",
        String::from_utf8_lossy(&bld_out.stderr)
    );

    let mut nat_cmd = Command::new(&native_bin)
        .arg(&native_work)
        .arg("argA")
        .arg("argB")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn native");
    nat_cmd
        .stdin
        .as_mut()
        .unwrap()
        .write_all(stdin_payload)
        .unwrap();
    let nat_out = nat_cmd.wait_with_output().expect("wait native");
    assert!(
        nat_out.status.success(),
        "native failed: {}",
        String::from_utf8_lossy(&nat_out.stderr)
    );

    let interp_stdout = String::from_utf8_lossy(&interp_out.stdout);
    let nat_stdout = String::from_utf8_lossy(&nat_out.stdout);
    assert_eq!(nat_stdout, interp_stdout, "stdout mismatch");
    assert_eq!(
        String::from_utf8_lossy(&nat_out.stderr),
        String::from_utf8_lossy(&interp_out.stderr),
        "stderr mismatch"
    );
    assert!(nat_stdout.contains("ARGS=3|argA|argB"));
    assert!(nat_stdout.contains("STDIN=hello stdin|second line"));
    assert!(nat_stdout.contains("SCORES={\"beta\": 25, \"gamma\": 30} SNAP={\"alpha\": 15, \"beta\": 20}"));
    assert!(nat_stdout.contains("EMPTY_EQ=true|true|false|true"));
    assert!(nat_stdout.contains("BMAP={false: [9], true: [1, 2, 3]} BSNAP={false: [9], true: [1, 2]}"));
    assert!(nat_stdout.contains("PROC_OK=ProcResult(status=0)|0|out:argX:mora123|err:mora123"));
    assert!(nat_stdout.contains("PROC_FAIL=7|fail-out|fail-err"));
    assert!(nat_stdout.contains("PROC_EQ=true|true"));

    // 4. os.exit(42) flushes stdout/stderr and returns exact code
    let exit_mr = dir.file("exit_code.mr");
    let exit_bin = dir.file("exit_code_bin");
    fs::write(
        &exit_mr,
        "fn main() {\n    print(\"before_exit\")\n    io.eprint(\"err_before_exit\")\n    os.exit(42)\n    print(\"after_exit\")\n}\n",
    )
    .unwrap();
    let bld_exit = Command::new(mora_bin())
        .arg("build")
        .arg(&exit_mr)
        .arg("-o")
        .arg(&exit_bin)
        .arg("--native")
        .output()
        .unwrap();
    assert!(bld_exit.status.success(), "{}", String::from_utf8_lossy(&bld_exit.stderr));
    let run_exit = Command::new(&exit_bin).output().unwrap();
    assert_eq!(run_exit.status.code(), Some(42));
    assert_eq!(String::from_utf8_lossy(&run_exit.stdout), "before_exit\n");
    assert_eq!(String::from_utf8_lossy(&run_exit.stderr), "err_before_exit\n");

    // 5. proc.run on nonexistent binary fails at runtime with E0401
    let bad_proc_mr = dir.file("bad_proc.mr");
    let bad_proc_bin = dir.file("bad_proc_bin");
    fs::write(
        &bad_proc_mr,
        "fn main() {\n    let r = proc.run(\"__mora_nonexistent_cmd_xyz__\", [])\n    print(r.status)\n}\n",
    )
    .unwrap();
    let bld_bad_proc = Command::new(mora_bin())
        .arg("build")
        .arg(&bad_proc_mr)
        .arg("-o")
        .arg(&bad_proc_bin)
        .arg("--native")
        .output()
        .unwrap();
    assert!(bld_bad_proc.status.success());
    let run_bad_proc = Command::new(&bad_proc_bin).output().unwrap();
    assert!(!run_bad_proc.status.success());
    assert!(String::from_utf8_lossy(&run_bad_proc.stderr).contains("E0401"));

    // 6. Missing map key indexing fails at runtime with E0401
    let bad_key_mr = dir.file("bad_key.mr");
    let bad_key_bin = dir.file("bad_key_bin");
    fs::write(
        &bad_key_mr,
        "fn main() {\n    let m: map[str, i64] = { \"a\": 1 }\n    print(m[\"missing\"])\n}\n",
    )
    .unwrap();
    let bld_bad_key = Command::new(mora_bin())
        .arg("build")
        .arg(&bad_key_mr)
        .arg("-o")
        .arg(&bad_key_bin)
        .arg("--native")
        .output()
        .unwrap();
    assert!(bld_bad_key.status.success());
    let run_bad_key = Command::new(&bad_key_bin).output().unwrap();
    assert!(!run_bad_key.status.success());
    assert!(String::from_utf8_lossy(&run_bad_key.stderr).contains("E0401"));

    // 7. try/catch still fails --native with E0501, and fs.read fails --vm with E0501
    let try_mr = dir.file("e0501_try.mr");
    fs::write(
        &try_mr,
        "fn main() {\n    try {\n        print(1)\n    } catch e {\n        print(e.message)\n    }\n}\n",
    )
    .unwrap();
    let nat_try = Command::new(mora_bin())
        .arg("build")
        .arg(&try_mr)
        .arg("-o")
        .arg(dir.file("e0501_try_bin"))
        .arg("--native")
        .output()
        .unwrap();
    assert!(!nat_try.status.success());
    assert!(String::from_utf8_lossy(&nat_try.stderr).contains("E0501"));

    let vm_fs_mr = dir.file("e0501_vm_fs.mr");
    fs::write(
        &vm_fs_mr,
        "fn main() {\n    print(fs.exists(\".\"))\n}\n",
    )
    .unwrap();
    let vm_fs = Command::new(mora_bin())
        .arg("run")
        .arg("--vm")
        .arg(&vm_fs_mr)
        .output()
        .unwrap();
    assert!(!vm_fs.status.success());
    assert!(String::from_utf8_lossy(&vm_fs.stderr).contains("E0501"));
}

#[test]
fn p14_v2_binary_ast_bundle_no_plaintext_and_parity() {
    let dir = TempDirGuard::new("p14_v2_bundle");
    let lib_mr = dir.file("lib_secret.mr");
    let app_mr = dir.file("app.mr");
    let out_bin = dir.file("app_v2_bin");
    let sentinel = "MORA_V2_PROMPT_SENTINEL_77412";

    fs::write(
        &lib_mr,
        "schema Note {\n    tag: str\n}\n\nfn helper_fmt(prefix: str, val: str) -> str {\n    return prefix + \":\" + val\n}\n",
    )
    .unwrap();
    fs::write(
        &app_mr,
        format!(
            "import \"./lib_secret.mr\"\n\nfn main() {{\n    let args = os.args()\n    let note = Note {{ tag: \"{}\" }}\n    print(helper_fmt(\"secret\", note.tag))\n    if args.len() > 0 && args[0] == \"boom\" {{\n        let m: map[str, i64] = {{ \"a\": 1 }}\n        print(m[\"missing\"])\n    }}\n}}\n",
            sentinel
        ),
    )
    .unwrap();

    let run_out = Command::new(mora_bin())
        .arg("run")
        .arg(&app_mr)
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "mora run failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );

    let bld_out = Command::new(mora_bin())
        .arg("build")
        .arg(&app_mr)
        .arg("-o")
        .arg(&out_bin)
        .output()
        .unwrap();
    assert!(
        bld_out.status.success(),
        "mora build failed: {}",
        String::from_utf8_lossy(&bld_out.stderr)
    );

    let bin_bytes = fs::read(&out_bin).unwrap();
    assert!(
        bin_bytes.ends_with(b"MORA_BUNDLE_V02!"),
        "expected MORA_BUNDLE_V02! trailer"
    );
    assert!(
        !bin_bytes
            .windows(b"fn helper_fmt".len())
            .any(|w| w == b"fn helper_fmt"),
        "compiled bundle must not contain plaintext source function"
    );
    assert!(
        !bin_bytes
            .windows(sentinel.len())
            .any(|w| w == sentinel.as_bytes()),
        "compiled bundle must not contain plaintext secret sentinel"
    );

    let bin_run = Command::new(&out_bin).output().unwrap();
    assert!(
        bin_run.status.success(),
        "v2 bundled executable failed: {}",
        String::from_utf8_lossy(&bin_run.stderr)
    );
    assert_eq!(bin_run.stdout, run_out.stdout);

    // Check `--trace` + error reporting with segments (`app.mr:line:col`) on missing map key
    let err_run = Command::new(&out_bin)
        .arg("--json")
        .arg("--")
        .arg("boom")
        .output()
        .unwrap();
    assert!(!err_run.status.success());
    let err_txt = String::from_utf8_lossy(&err_run.stderr);
    assert!(
        err_txt.contains("E0401") && err_txt.contains("app.mr"),
        "expected JSON diagnostic with E0401 & app.mr location, got: {}",
        err_txt
    );
}

#[test]
fn p15_symbolic_dim_arithmetic_interp_vm_native_and_bundle() {
    let dir = TempDirGuard::new("p15_sym_dim_arith");
    let valid_mr = dir.file("valid_arith.mr");
    let bad_mr = dir.file("bad_arith.mr");
    let bundle_bin = dir.file("valid_arith_bundle");
    let native_bin = dir.file("valid_arith_native");

    fs::write(
        &valid_mr,
        r#"
fn ffn(x: f32[Batch, D], w1: f32[D, D * 4], w2: f32[D * 4, D]) -> f32[Batch, D] {
    return relu(x @ w1) @ w2
}

fn split_head(x: f32[Batch, (H * Dh) / H], w: f32[Dh, 2]) -> f32[Batch, 2] {
    return x @ w
}

fn add_comm(a: f32[A + B, 2], b: f32[B + A, 2]) -> f32[A + B, 2] {
    return a + b
}

fn main() {
    let x = ones(2, 4)
    let w1 = ones(4, 16)
    let w2 = ones(16, 4)
    let y = ffn(x, w1, w2)
    let h = split_head(ones(2, 4), ones(4, 2))
    let c = add_comm(ones(3, 2), ones(3, 2))
    print(y.shape)
    print(sum(y))
    print(h.shape)
    print(sum(h))
    print(c.shape)
    print(sum(c))
}
"#,
    )
    .unwrap();

    fs::write(
        &bad_mr,
        r#"
fn ffn(x: f32[Batch, D], w1: f32[D, D * 4], w2: f32[D * 4, D]) -> f32[Batch, D] {
    return relu(x @ w1) @ w2
}

fn main() {
    let y = ffn(ones(2, 4), ones(4, 8), ones(16, 4))
    print(y.shape)
}
"#,
    )
    .unwrap();

    let chk_ok = Command::new(mora_bin())
        .arg("check")
        .arg(&valid_mr)
        .output()
        .unwrap();
    assert!(
        chk_ok.status.success(),
        "valid symbolic dim arith check failed: {}",
        String::from_utf8_lossy(&chk_ok.stderr)
    );

    let chk_bad = Command::new(mora_bin())
        .arg("check")
        .arg(&bad_mr)
        .output()
        .unwrap();
    assert!(!chk_bad.status.success());
    let bad_err = String::from_utf8_lossy(&chk_bad.stderr);
    assert!(
        bad_err.contains("E0303") || bad_err.contains("E0301"),
        "expected E0303 or E0301, got: {}",
        bad_err
    );

    let run_interp = Command::new(mora_bin())
        .arg("run")
        .arg(&valid_mr)
        .output()
        .unwrap();
    assert!(
        run_interp.status.success(),
        "interp failed: {}",
        String::from_utf8_lossy(&run_interp.stderr)
    );

    let run_vm = Command::new(mora_bin())
        .arg("run")
        .arg("--vm")
        .arg(&valid_mr)
        .output()
        .unwrap();
    assert!(
        run_vm.status.success(),
        "vm failed: {}",
        String::from_utf8_lossy(&run_vm.stderr)
    );
    assert_eq!(run_vm.stdout, run_interp.stdout, "vm stdout mismatch");

    let bld_bundle = Command::new(mora_bin())
        .arg("build")
        .arg(&valid_mr)
        .arg("-o")
        .arg(&bundle_bin)
        .output()
        .unwrap();
    assert!(
        bld_bundle.status.success(),
        "bundle build failed: {}",
        String::from_utf8_lossy(&bld_bundle.stderr)
    );
    let bundle_bytes = fs::read(&bundle_bin).unwrap();
    assert!(
        bundle_bytes.ends_with(b"MORA_BUNDLE_V02!"),
        "expected MORA_BUNDLE_V02! trailer"
    );
    let run_bundle = Command::new(&bundle_bin).output().unwrap();
    assert!(
        run_bundle.status.success(),
        "bundle run failed: {}",
        String::from_utf8_lossy(&run_bundle.stderr)
    );
    assert_eq!(
        run_bundle.stdout, run_interp.stdout,
        "bundle stdout mismatch"
    );

    let bld_native = Command::new(mora_bin())
        .arg("build")
        .arg(&valid_mr)
        .arg("--native")
        .arg("-o")
        .arg(&native_bin)
        .output()
        .unwrap();
    assert!(
        bld_native.status.success(),
        "native build failed: {}",
        String::from_utf8_lossy(&bld_native.stderr)
    );
    let run_native = Command::new(&native_bin).output().unwrap();
    assert!(
        run_native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&run_native.stderr)
    );
    assert_eq!(
        run_native.stdout, run_interp.stdout,
        "native stdout mismatch"
    );
}

#[test]
fn p16_git_dependency_pkg_add_lock_check_run_and_bundle() {
    let dir = TempDirGuard::new("p16_git_dep");
    let cache_dir = dir.file("pkg_cache");
    let repo_dir = dir.file("mathgit_upstream");
    let app_dir = dir.file("consumer_app");
    let bundle_bin = dir.file("consumer_bundle");
    let native_bin = dir.file("consumer_native");

    let run_git_repo = |args: &[&str]| -> String {
        let out = Command::new("git")
            .current_dir(&repo_dir)
            .args([
                "-c",
                "user.name=MoraTest",
                "-c",
                "user.email=test@mora.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };

    fs::create_dir_all(repo_dir.join("src")).unwrap();
    let init_git = Command::new("git")
        .current_dir(&repo_dir)
        .args(["-c", "init.defaultBranch=main", "init"])
        .output()
        .unwrap();
    assert!(
        init_git.status.success(),
        "git init failed: {}",
        String::from_utf8_lossy(&init_git.stderr)
    );
    fs::write(
        repo_dir.join("mora.toml"),
        "[package]\nname = \"mathgit\"\nversion = \"0.1.0\"\nentry = \"src/lib.mr\"\n",
    )
    .unwrap();
    fs::write(
        repo_dir.join("src/lib.mr"),
        "fn pkg_scale(x: f32[N]) -> f32 {\n    return sum(x * 2.0)\n}\n",
    )
    .unwrap();
    fs::write(
        repo_dir.join("src/extra.mr"),
        "fn pkg_tag() -> i64 {\n    return 101\n}\n",
    )
    .unwrap();
    run_git_repo(&["add", "."]);
    run_git_repo(&["commit", "-m", "release v0.1.0"]);
    run_git_repo(&["tag", "v0.1.0"]);
    let sha1 = run_git_repo(&["rev-parse", "HEAD"]);

    fs::write(
        repo_dir.join("src/lib.mr"),
        "fn pkg_scale(x: f32[N]) -> f32 {\n    return sum(x * 3.0)\n}\n",
    )
    .unwrap();
    fs::write(
        repo_dir.join("src/extra.mr"),
        "fn pkg_tag() -> i64 {\n    return 202\n}\n",
    )
    .unwrap();
    run_git_repo(&["add", "src/lib.mr", "src/extra.mr"]);
    run_git_repo(&["commit", "-m", "main v0.2.0"]);
    let sha2 = run_git_repo(&["rev-parse", "HEAD"]);
    assert_ne!(sha1, sha2);

    let repo_url = {
        let s = repo_dir.to_string_lossy().replace('\\', "/");
        if s.starts_with('/') {
            format!("file://{}", s)
        } else {
            format!("file:///{}", s)
        }
    };

    let init_app = Command::new(mora_bin())
        .arg("init")
        .arg(&app_dir)
        .arg("--name")
        .arg("consumer_app")
        .output()
        .unwrap();
    assert!(
        init_app.status.success(),
        "mora init failed: {}",
        String::from_utf8_lossy(&init_app.stderr)
    );

    let add_tag = Command::new(mora_bin())
        .current_dir(&app_dir)
        .env("MORA_PKG_CACHE", &cache_dir)
        .args([
            "pkg", "add", "mathgit", "--git", &repo_url, "--tag", "v0.1.0", "--json",
        ])
        .output()
        .unwrap();
    assert!(
        add_tag.status.success(),
        "mora pkg add --git failed: {}",
        String::from_utf8_lossy(&add_tag.stderr)
    );
    let add_json: Value = serde_json::from_slice(&add_tag.stdout).unwrap();
    assert_eq!(add_json["source"], "git");
    assert_eq!(add_json["tag"], "v0.1.0");

    let list_out = Command::new(mora_bin())
        .current_dir(&app_dir)
        .args(["pkg", "list", "--json"])
        .output()
        .unwrap();
    assert!(list_out.status.success());
    let list_json: Value = serde_json::from_slice(&list_out.stdout).unwrap();
    assert_eq!(list_json["dependencies"][0]["source"], "git");
    assert_eq!(list_json["dependencies"][0]["tag"], "v0.1.0");

    let lock_out = Command::new(mora_bin())
        .current_dir(&app_dir)
        .env("MORA_PKG_CACHE", &cache_dir)
        .args(["pkg", "lock", "--json"])
        .output()
        .unwrap();
    assert!(
        lock_out.status.success(),
        "mora pkg lock failed: {}",
        String::from_utf8_lossy(&lock_out.stderr)
    );
    let lock_json: Value = serde_json::from_slice(&lock_out.stdout).unwrap();
    assert_eq!(lock_json["packages"][0]["source"], "git");
    assert_eq!(lock_json["packages"][0]["rev"], sha1);
    assert_eq!(
        lock_json["packages"][0]["sha256"].as_str().unwrap().len(),
        64
    );
    let lock_text = fs::read_to_string(app_dir.join("mora.lock")).unwrap();
    assert!(
        lock_text.contains("source = \"git\"") && !lock_text.contains(cache_dir.to_string_lossy().as_ref()),
        "unexpected mora.lock contents: {}",
        lock_text
    );

    fs::write(
        app_dir.join("src/main.mr"),
        r#"
import "mathgit"
import "mathgit/extra"

fn main() {
    let x = ones(4)
    print(pkg_scale(x))
    print(pkg_tag())
}
"#,
    )
    .unwrap();

    let pkg_chk = Command::new(mora_bin())
        .current_dir(&app_dir)
        .env("MORA_PKG_CACHE", &cache_dir)
        .args(["pkg", "check"])
        .output()
        .unwrap();
    assert!(
        pkg_chk.status.success(),
        "mora pkg check failed: {}",
        String::from_utf8_lossy(&pkg_chk.stderr)
    );

    let run_v1 = Command::new(mora_bin())
        .current_dir(&app_dir)
        .env("MORA_PKG_CACHE", &cache_dir)
        .arg("run")
        .output()
        .unwrap();
    assert!(
        run_v1.status.success(),
        "mora run v1 failed: {}",
        String::from_utf8_lossy(&run_v1.stderr)
    );
    let out_v1 = String::from_utf8_lossy(&run_v1.stdout).replace("\r\n", "\n");
    assert_eq!(out_v1.trim(), "8\n101");

    let bld_bundle = Command::new(mora_bin())
        .current_dir(&app_dir)
        .env("MORA_PKG_CACHE", &cache_dir)
        .args(["build", "-o"])
        .arg(&bundle_bin)
        .output()
        .unwrap();
    assert!(
        bld_bundle.status.success(),
        "mora build failed: {}",
        String::from_utf8_lossy(&bld_bundle.stderr)
    );
    let bbytes = fs::read(&bundle_bin).unwrap();
    assert!(bbytes.ends_with(b"MORA_BUNDLE_V02!"));

    // Bundled executable runs cleanly even without any git cache directory
    let run_bundle = Command::new(&bundle_bin)
        .env("MORA_PKG_CACHE", dir.file("nonexistent_cache"))
        .output()
        .unwrap();
    assert!(run_bundle.status.success());
    assert_eq!(
        String::from_utf8_lossy(&run_bundle.stdout).replace("\r\n", "\n"),
        out_v1
    );

    let bld_native = Command::new(mora_bin())
        .current_dir(&app_dir)
        .env("MORA_PKG_CACHE", &cache_dir)
        .args(["build", "--native", "-o"])
        .arg(&native_bin)
        .output()
        .unwrap();
    assert!(
        bld_native.status.success(),
        "mora build --native failed: {}",
        String::from_utf8_lossy(&bld_native.stderr)
    );
    let run_native = Command::new(&native_bin).output().unwrap();
    assert!(run_native.status.success());
    assert_eq!(
        String::from_utf8_lossy(&run_native.stdout).replace("\r\n", "\n"),
        out_v1
    );

    // Switch dependency to `--branch main` and re-lock -> resolves commit 2
    let add_branch = Command::new(mora_bin())
        .current_dir(&app_dir)
        .env("MORA_PKG_CACHE", &cache_dir)
        .args(["pkg", "add", "mathgit", "--git", &repo_url, "--branch", "main"])
        .output()
        .unwrap();
    assert!(
        add_branch.status.success(),
        "mora pkg add --branch failed: {}",
        String::from_utf8_lossy(&add_branch.stderr)
    );
    let lock_v2 = Command::new(mora_bin())
        .current_dir(&app_dir)
        .env("MORA_PKG_CACHE", &cache_dir)
        .args(["pkg", "lock", "--json"])
        .output()
        .unwrap();
    assert!(lock_v2.status.success());
    let lock_v2_json: Value = serde_json::from_slice(&lock_v2.stdout).unwrap();
    assert_eq!(lock_v2_json["packages"][0]["rev"], sha2);

    let run_v2 = Command::new(mora_bin())
        .current_dir(&app_dir)
        .env("MORA_PKG_CACHE", &cache_dir)
        .arg("run")
        .output()
        .unwrap();
    assert!(run_v2.status.success());
    assert_eq!(
        String::from_utf8_lossy(&run_v2.stdout)
            .replace("\r\n", "\n")
            .trim(),
        "12\n202"
    );
}

#[test]
fn p17_hybrid_native_offload_agent_plus_tensor_kernels() {
    let dir = TempDirGuard::new("p17_hybrid_offload");
    let app_mr = dir.file("agent_hybrid.mr");
    let native_bin = dir.file("agent_native_fail");
    let hybrid_bin = dir.file("agent_hybrid_bin");

    fs::write(
        &app_mr,
        r#"
schema DbRow {
    id: i64
    tag: str
}

fn act_scale(x: f32[B, D]) -> f32[B, D] {
    return relu(x) * 0.5
}

fn mlp_block(x: f32[B, D], w1: f32[D, D * 4], w2: f32[D * 4, D]) -> f32[B, D] {
    let h = act_scale(x @ w1)
    return h @ w2
}

fn score_sum(x: f32[B, D]) -> f32 {
    return sum(x)
}

fn agent_task(n: i64) -> str {
    return "task=" + str(n)
}

fn main() {
    let dbp = ":memory:"
    let _ddl = db.exec(dbp, "CREATE TABLE items (id INTEGER PRIMARY KEY, tag TEXT NOT NULL); INSERT INTO items (id, tag) VALUES (7, 'hybrid');")
    let rows = db.query(dbp, "SELECT id, tag FROM items ORDER BY id", DbRow)
    let x = ones(2, 4)
    let w1 = ones(4, 16)
    let w2 = ones(16, 4)
    let y1 = mlp_block(x, w1, w2)
    let y2 = mlp_block(y1, w1, w2)
    let total = score_sum(y2)
    try {
        let j = json.parse("invalid_json", DbRow)
        print(j.tag)
    } catch e {
        print("caught=" + e.kind)
    }
    let handle = spawn agent_task(rows[0].id)
    print(rows[0].tag)
    print(y2.shape)
    print(total)
    print(join(handle))
}
"#,
    )
    .unwrap();

    // 1. `--native` still rejects agent features (db.*, try/catch, spawn/join) with E0501
    let nat_out = Command::new(mora_bin())
        .args(["build", "--native", "-o"])
        .arg(&native_bin)
        .arg(&app_mr)
        .output()
        .unwrap();
    assert!(!nat_out.status.success());
    assert!(
        String::from_utf8_lossy(&nat_out.stderr).contains("E0501"),
        "expected E0501 on --native, got: {}",
        String::from_utf8_lossy(&nat_out.stderr)
    );

    // 2. Baseline interpreter `mora run`
    let interp_out = Command::new(mora_bin())
        .arg("run")
        .arg(&app_mr)
        .output()
        .unwrap();
    assert!(
        interp_out.status.success(),
        "baseline mora run failed: {}",
        String::from_utf8_lossy(&interp_out.stderr)
    );

    // 3. `mora run --hybrid` with MORA_HYBRID_TRACE=1
    let run_hybrid = Command::new(mora_bin())
        .args(["run", "--hybrid"])
        .arg(&app_mr)
        .env("MORA_HYBRID_TRACE", "1")
        .output()
        .unwrap();
    assert!(
        run_hybrid.status.success(),
        "mora run --hybrid failed: {}",
        String::from_utf8_lossy(&run_hybrid.stderr)
    );
    assert_eq!(run_hybrid.stdout, interp_out.stdout);
    let run_hyb_err = String::from_utf8_lossy(&run_hybrid.stderr);
    assert!(
        run_hyb_err.contains("[mora-hybrid] offload mlp_block -> native"),
        "expected mlp_block offload trace in stderr, got:\n{}",
        run_hyb_err
    );
    assert!(
        run_hyb_err.contains("[mora-hybrid] offload score_sum -> native"),
        "expected score_sum offload trace in stderr, got:\n{}",
        run_hyb_err
    );

    // 4. `mora build --hybrid` -> V3 bundle with embedded native worker
    let bld_hybrid = Command::new(mora_bin())
        .args(["build", "--hybrid", "-o"])
        .arg(&hybrid_bin)
        .arg(&app_mr)
        .output()
        .unwrap();
    assert!(
        bld_hybrid.status.success(),
        "mora build --hybrid failed: {}",
        String::from_utf8_lossy(&bld_hybrid.stderr)
    );
    let bld_stdout = String::from_utf8_lossy(&bld_hybrid.stdout);
    assert!(
        bld_stdout.contains("Built hybrid bundle"),
        "expected Built hybrid bundle message, got: {}",
        bld_stdout
    );
    let bytes = fs::read(&hybrid_bin).unwrap();
    assert!(bytes.ends_with(b"MORA_BUNDLE_V02!"));

    let bin_on = Command::new(&hybrid_bin)
        .env("MORA_HYBRID_TRACE", "1")
        .output()
        .unwrap();
    assert!(
        bin_on.status.success(),
        "hybrid bundle failed: {}",
        String::from_utf8_lossy(&bin_on.stderr)
    );
    assert_eq!(bin_on.stdout, interp_out.stdout);
    let bin_on_err = String::from_utf8_lossy(&bin_on.stderr);
    assert!(bin_on_err.contains("[mora-hybrid] offload mlp_block -> native"));
    assert!(bin_on_err.contains("[mora-hybrid] offload score_sum -> native"));

    // 5. Runtime opt-out via MORA_HYBRID=0 falls back cleanly to interpreter
    let bin_off = Command::new(&hybrid_bin)
        .env("MORA_HYBRID", "0")
        .env("MORA_HYBRID_TRACE", "1")
        .output()
        .unwrap();
    assert!(bin_off.status.success());
    assert_eq!(bin_off.stdout, interp_out.stdout);
    assert!(
        !String::from_utf8_lossy(&bin_off.stderr).contains("[mora-hybrid] offload"),
        "MORA_HYBRID=0 must bypass offload"
    );
}

#[test]
fn p18_enums_option_result_and_exhaustive_match_e2e() {
    let dir = TempDirGuard::new("p18_enums");
    let app_mr = dir.file("agent_enum.mr");
    let bad_mr = dir.file("bad_match.mr");
    let bundle_bin = dir.file("agent_enum_bundle");
    let hybrid_bin = dir.file("agent_enum_hybrid");
    let native_bin = dir.file("agent_enum_native");

    let valid_src = r#"enum AgentAction {
    Answer(str)
    Tool(str, i64)
    Empty
}

fn score(a: f32[2, 2], b: f32[2, 2]) -> f32[2, 2] {
    return relu(a @ b)
}

fn decide(code: i64) -> Result[Option[AgentAction], str] {
    if code < 0 {
        return Err("neg")
    }
    if code == 0 {
        return Ok(None)
    }
    if code == 1 {
        return Ok(Some(AgentAction::Empty))
    }
    return Ok(Some(AgentAction::Tool("rank", code)))
}

fn format_step(r: Result[Option[AgentAction], str]) -> str {
    let opt = match r {
        Ok(o) => o
        Err(msg) => {
            return "ERR:" + msg
        }
    }
    let act = match opt {
        Some(a) => a
        None => {
            return "NONE"
        }
    }
    return match act {
        AgentAction::Answer(s) => s
        AgentAction::Tool(name, k) => name + ":" + str(k)
        AgentAction::Empty => "EMPTY"
    }
}

fn main() {
    let s = score(ones(2, 2), ones(2, 2))
    print("SCORE=" + str(sum(s)))
    print(format_step(decide(-1)))
    print(format_step(decide(0)))
    print(format_step(decide(1)))
    print(format_step(decide(4)))
    let fallback: Option[i64] = None
    assert(fallback.is_none())
    assert_eq(fallback.unwrap_or(77), 77)
    let r_ok: Result[i64, str] = Ok(9)
    assert(r_ok.is_ok())
    assert_eq(r_ok.ok().unwrap_or(0), 9)
}
"#;
    fs::write(&app_mr, valid_src).unwrap();

    // 1. Format check passes cleanly
    let fmt_out = Command::new(mora_bin())
        .args(["fmt", "--check"])
        .arg(&app_mr)
        .output()
        .unwrap();
    assert!(
        fmt_out.status.success(),
        "fmt --check failed: {}",
        String::from_utf8_lossy(&fmt_out.stderr)
    );

    // 2. Non-exhaustive match fails check with E0310 naming missing variant
    fs::write(
        &bad_mr,
        "enum Mode {\n    Fast\n    Accurate\n}\nfn f(m: Mode) -> i64 {\n    return match m {\n        Mode::Fast => 1\n    }\n}\n",
    )
    .unwrap();
    let bad_chk = Command::new(mora_bin())
        .arg("check")
        .arg(&bad_mr)
        .output()
        .unwrap();
    assert!(!bad_chk.status.success());
    let bad_err = String::from_utf8_lossy(&bad_chk.stderr);
    assert!(bad_err.contains("E0310"), "expected E0310, got: {}", bad_err);
    assert!(
        bad_err.contains("Mode::Accurate"),
        "expected missing Mode::Accurate in error, got: {}",
        bad_err
    );

    // 3. Interpreter `mora run`
    let run_out = Command::new(mora_bin())
        .arg("run")
        .arg(&app_mr)
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "mora run failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    let expected = "SCORE=8\nERR:neg\nNONE\nEMPTY\nrank:4\n";
    assert_eq!(String::from_utf8_lossy(&run_out.stdout), expected);

    // 4. V2 bundle `mora build`
    let bld_v2 = Command::new(mora_bin())
        .args(["build", "-o"])
        .arg(&bundle_bin)
        .arg(&app_mr)
        .output()
        .unwrap();
    assert!(
        bld_v2.status.success(),
        "mora build failed: {}",
        String::from_utf8_lossy(&bld_v2.stderr)
    );
    let run_v2 = Command::new(&bundle_bin).output().unwrap();
    assert!(run_v2.status.success());
    assert_eq!(String::from_utf8_lossy(&run_v2.stdout), expected);

    // 5. `mora build --hybrid` offloads `score` while main uses enum/Option/Result/match
    let bld_hyb = Command::new(mora_bin())
        .args(["build", "--hybrid", "-o"])
        .arg(&hybrid_bin)
        .arg(&app_mr)
        .output()
        .unwrap();
    assert!(
        bld_hyb.status.success(),
        "mora build --hybrid failed: {}",
        String::from_utf8_lossy(&bld_hyb.stderr)
    );
    let run_hyb = Command::new(&hybrid_bin)
        .env("MORA_HYBRID_TRACE", "1")
        .output()
        .unwrap();
    assert!(run_hyb.status.success());
    assert_eq!(String::from_utf8_lossy(&run_hyb.stdout), expected);
    assert!(
        String::from_utf8_lossy(&run_hyb.stderr).contains("[mora-hybrid] offload score -> native"),
        "expected score offload trace, got: {}",
        String::from_utf8_lossy(&run_hyb.stderr)
    );

    // 6. `--vm` cleanly rejects enum/match with E0501
    let run_vm = Command::new(mora_bin())
        .args(["run", "--vm"])
        .arg(&app_mr)
        .output()
        .unwrap();
    assert!(!run_vm.status.success());
    assert!(
        String::from_utf8_lossy(&run_vm.stderr).contains("E0501"),
        "expected E0501 from --vm, got: {}",
        String::from_utf8_lossy(&run_vm.stderr)
    );
    let _ = &native_bin;
}

#[test]
fn p19_native_enums_option_result_match_and_try_op() {
    let dir = TempDirGuard::new("p19_native_sum_try");
    let app_mr = dir.file("compiler_ast.mr");
    let try_catch_mr = dir.file("try_catch_q.mr");
    let cycle_mr = dir.file("cycle_enum.mr");
    let bundle_bin = dir.file("compiler_ast_v2");
    let hybrid_bin = dir.file("compiler_ast_hybrid");
    let native_bin = dir.file("compiler_ast_native");

    let app_src = r#"enum Expr {
    Num(i64)
    Add(list[Expr])
    Named(str, i64)
    Unit
}

enum Payload {
    TensorBox(f32[2, 2])
    Empty
}

schema AstNode {
    label: str
    expr: Option[Expr]
    status: Result[i64, str]
}

fn scale_t(x: f32[2, 2]) -> f32[2, 2] {
    return relu(x) * 2.0
}

fn make_tensor_opt(flag: bool) -> Option[f32[2, 2]] {
    if flag {
        let t = ones(2, 2)
        return Some(t * 3.0)
    }
    return None
}

fn make_tensor_payload(flag: bool) -> Payload {
    if flag {
        let t = ones(2, 2)
        return Payload::TensorBox(t * 2.0)
    }
    return Payload::Empty
}

fn eval_expr(e: Expr) -> i64 {
    return match e {
        Expr::Num(n) => n
        Expr::Add(kids) => {
            var total: i64 = 0
            for k in kids {
                total = total + eval_expr(k)
            }
            return total
        }
        Expr::Named(_, v) => v * 10
        Expr::Unit => 0
    }
}

fn get_opt(flag: bool, val: i64) -> Option[i64] {
    if flag {
        return Some(val)
    }
    return None
}

fn side_opt(tag: str) -> Option[i64] {
    print("SIDE:" + tag)
    return Some(5)
}

fn add_opts(a_ok: bool, b_ok: bool) -> Option[i64] {
    let x = get_opt(a_ok, 10)?
    let y = side_opt("opt")?
    let z = get_opt(b_ok, 20)?
    return Some(x + y + z)
}

fn div_res(a: i64, b: i64) -> Result[i64, str] {
    if b == 0 {
        return Err("div0")
    }
    return Ok(a / b)
}

fn side_res(tag: str) -> Result[i64, str] {
    print("SIDE:" + tag)
    return Ok(1)
}

fn chain_res(a: i64, b: i64) -> Result[i64, str] {
    let x = div_res(a, b)?
    let y = side_res("res")?
    return Ok(x + y)
}

fn loop_try(n: i64) -> Result[i64, str] {
    var acc: i64 = 0
    for i in 0..n {
        let v = div_res(10, i + 1)?
        acc = acc + v
        if i == 2 {
            let _ = div_res(1, 0)?
        }
    }
    return Ok(acc)
}

fn classify_int(x: i64) -> str {
    return match x {
        -1 => "neg1"
        0 => "zero"
        _ => "other"
    }
}

fn classify_str(s: str) -> i64 {
    return match s {
        "ok" => 1
        "err" => 2
        _ => 9
    }
}

fn diverge_first_arm(opt: Option[i64]) -> i64 {
    let v = match opt {
        None => {
            return -99
        }
        Some(n) => n + 1
    }
    return v
}

fn main() {
    let tree = Expr::Add([Expr::Num(3), Expr::Named("k", 4), Expr::Add([Expr::Num(5), Expr::Unit])])
    print("EVAL=" + str(eval_expr(tree)))
    print(Expr::Named("tok", 7))
    print(Expr::Unit)

    let node = AstNode { label: "n0", expr: Some(Expr::Num(42)), status: Ok(7) }
    print(node)

    let o_none: Option[i64] = None
    let o_some: Option[i64] = Some(12)
    print(o_none)
    print(o_some)
    print(Some("hi"))
    print(o_none == None)
    print(None == o_none)
    print(o_some == Some(12))
    print(o_some != Some(13))
    print(o_some.is_some())
    print(o_none.is_none())
    print(o_none.unwrap_or(99))
    print(o_some.unwrap_or(99))

    let r_ok: Result[str, str] = Ok("good")
    let r_err: Result[str, str] = Err("bad")
    print(r_ok)
    print(r_err)
    print(Ok("good") == r_ok)
    print(r_err == Err("bad"))
    print(r_ok.is_ok())
    print(r_err.is_err())
    print(r_err.unwrap_or("fb"))
    print(r_ok.ok())
    print(r_ok.err())
    print(r_err.ok())
    print(r_err.err())

    var xs: list[i64] = [1, 2]
    let opt_xs: Option[list[i64]] = Some(xs)
    xs.push(3)
    print("COW_OPT=" + str(opt_xs) + " XS=" + str(xs))

    let t_opt = make_tensor_opt(true)
    match t_opt {
        Some(t) => {
            print("TOPT=" + str(sum(scale_t(t))))
        }
        None => {
            print("TOPT=none")
        }
    }
    let p_t = make_tensor_payload(true)
    match p_t {
        Payload::TensorBox(t) => {
            print("TBOX=" + str(sum(t)))
        }
        Payload::Empty => {
            print("TBOX=empty")
        }
    }

    print(add_opts(true, true))
    print(add_opts(false, true))
    print(add_opts(true, false))
    print(chain_res(20, 4))
    print(chain_res(20, 0))
    print(loop_try(2))
    print(loop_try(5))
    print(classify_int(-1) + ":" + classify_int(0) + ":" + classify_int(5))
    print(str(classify_str("ok")) + ":" + str(classify_str("other")))
    print(diverge_first_arm(None))
    print(diverge_first_arm(Some(10)))
    let b_str = match true {
        true => "T"
        false => "F"
    }
    print(b_str)
}
"#;
    fs::write(&app_mr, app_src).unwrap();

    // 1. Format check passes cleanly
    let fmt_out = Command::new(mora_bin())
        .args(["fmt", "--check"])
        .arg(&app_mr)
        .output()
        .unwrap();
    assert!(
        fmt_out.status.success(),
        "fmt --check failed: {}",
        String::from_utf8_lossy(&fmt_out.stderr)
    );

    // 2. Interpreter `mora run`
    let run_out = Command::new(mora_bin())
        .arg("run")
        .arg(&app_mr)
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "mora run failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    let interp_stdout = String::from_utf8_lossy(&run_out.stdout).to_string();
    assert!(interp_stdout.contains("EVAL=48\n"), "stdout:\n{}", interp_stdout);
    assert!(
        interp_stdout.contains("COW_OPT=Some([1, 2]) XS=[1, 2, 3]\n"),
        "stdout:\n{}",
        interp_stdout
    );
    assert!(interp_stdout.contains("TOPT=24\n"), "stdout:\n{}", interp_stdout);
    assert!(interp_stdout.contains("TBOX=8\n"), "stdout:\n{}", interp_stdout);
    assert!(
        interp_stdout.contains("Err(\"div0\")\n"),
        "stdout:\n{}",
        interp_stdout
    );

    // 3. V2 bundle `mora build`
    let bld_v2 = Command::new(mora_bin())
        .args(["build", "-o"])
        .arg(&bundle_bin)
        .arg(&app_mr)
        .output()
        .unwrap();
    assert!(
        bld_v2.status.success(),
        "mora build failed: {}",
        String::from_utf8_lossy(&bld_v2.stderr)
    );
    let run_v2 = Command::new(&bundle_bin).output().unwrap();
    assert!(run_v2.status.success());
    assert_eq!(String::from_utf8_lossy(&run_v2.stdout), interp_stdout);

    // 4. Hybrid bundle `mora build --hybrid`
    let bld_hyb = Command::new(mora_bin())
        .args(["build", "--hybrid", "-o"])
        .arg(&hybrid_bin)
        .arg(&app_mr)
        .output()
        .unwrap();
    assert!(
        bld_hyb.status.success(),
        "mora build --hybrid failed: {}",
        String::from_utf8_lossy(&bld_hyb.stderr)
    );
    let run_hyb = Command::new(&hybrid_bin)
        .env("MORA_HYBRID_TRACE", "1")
        .output()
        .unwrap();
    assert!(run_hyb.status.success());
    assert_eq!(String::from_utf8_lossy(&run_hyb.stdout), interp_stdout);
    assert!(
        String::from_utf8_lossy(&run_hyb.stderr).contains("[mora-hybrid] offload scale_t -> native"),
        "expected scale_t offload trace, got: {}",
        String::from_utf8_lossy(&run_hyb.stderr)
    );

    // 5. Native C99 AOT `mora build --native` (100% stdout parity with interpreter!)
    let bld_nat = Command::new(mora_bin())
        .args(["build", "--native", "-o"])
        .arg(&native_bin)
        .arg(&app_mr)
        .output()
        .unwrap();
    assert!(
        bld_nat.status.success(),
        "mora build --native failed: {}",
        String::from_utf8_lossy(&bld_nat.stderr)
    );
    let run_nat = Command::new(&native_bin).output().unwrap();
    assert!(
        run_nat.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&run_nat.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run_nat.stdout),
        interp_stdout,
        "native vs interpreter stdout mismatch"
    );

    // 6. `--vm` rejects sum types with E0501
    let run_vm = Command::new(mora_bin())
        .args(["run", "--vm"])
        .arg(&app_mr)
        .output()
        .unwrap();
    assert!(!run_vm.status.success());
    assert!(
        String::from_utf8_lossy(&run_vm.stderr).contains("E0501"),
        "expected E0501 from --vm, got: {}",
        String::from_utf8_lossy(&run_vm.stderr)
    );

    // 7. `--native` rejects direct by-value cyclic enum with E0501
    fs::write(
        &cycle_mr,
        "enum Bad {\n    Wrap(Bad)\n    End\n}\nfn main() {\n    let x = Bad::End\n    print(x)\n}\n",
    )
    .unwrap();
    let cyc_nat = Command::new(mora_bin())
        .args(["build", "--native", "-o"])
        .arg(dir.file("cycle_bin"))
        .arg(&cycle_mr)
        .output()
        .unwrap();
    assert!(!cyc_nat.status.success());
    assert!(
        String::from_utf8_lossy(&cyc_nat.stderr).contains("E0501"),
        "expected E0501 for direct by-value cyclic enum, got: {}",
        String::from_utf8_lossy(&cyc_nat.stderr)
    );

    // 8. Interpreter & V2: `?` early return is NOT swallowed by try/catch
    let tc_src = r#"fn fail() -> Result[i64, str] {
    return Err("propagated")
}

fn inside_try() -> Result[i64, str] {
    try {
        let v = fail()?
        return Ok(v)
    } catch e {
        return Ok(-1)
    }
}

fn main() {
    print(inside_try())
}
"#;
    fs::write(&try_catch_mr, tc_src).unwrap();
    let tc_run = Command::new(mora_bin())
        .arg("run")
        .arg(&try_catch_mr)
        .output()
        .unwrap();
    assert!(tc_run.status.success());
    assert_eq!(String::from_utf8_lossy(&tc_run.stdout), "Err(\"propagated\")\n");
}

#[test]
fn p20_stage1_self_hosting_morac_fixed_point_bootstrap() {
    let dir = TempDirGuard::new("stage1_self_host");
    let entry_mr = repo_path("compiler/src/main.mr");
    let compiler_files = [
        "compiler/src/token.mr",
        "compiler/src/lexer.mr",
        "compiler/src/ast.mr",
        "compiler/src/parser.mr",
        "compiler/src/manifest.mr",
        "compiler/src/loader.mr",
        "compiler/src/shapes.mr",
        "compiler/src/checker.mr",
        "compiler/src/runtime_c.mr",
        "compiler/src/runtime_tensor_c.mr",
        "compiler/src/codegen_c.mr",
        "compiler/src/fmt.mr",
        "compiler/src/main.mr",
    ];

    // 1. Canonical format check across all compiler modules
    let mut fmt_cmd = Command::new(mora_bin());
    fmt_cmd.args(["fmt", "--check"]);
    for rel in compiler_files {
        fmt_cmd.arg(repo_path(rel));
    }
    let fmt_out = fmt_cmd.output().expect("mora fmt --check compiler");
    assert!(
        fmt_out.status.success(),
        "compiler fmt --check failed: {}",
        String::from_utf8_lossy(&fmt_out.stderr)
    );

    // 2. Stage 0 -> Stage 1: compile compiler/src/main.mr with Rust `mora --native`
    let stage1_bin = dir.file("morac_stage1");
    let bld_s1 = Command::new(mora_bin())
        .args(["build", "--native", "-o"])
        .arg(&stage1_bin)
        .arg(&entry_mr)
        .output()
        .expect("build morac stage1");
    assert!(
        bld_s1.status.success(),
        "stage 1 build failed: {}",
        String::from_utf8_lossy(&bld_s1.stderr)
    );

    // 3. Stage 1 -> Stage 2: emit stage2.c and build morac_stage2
    let stage2_c_path = dir.file("stage2.c");
    let stage2_bin = dir.file("morac_stage2");
    let emit_s2 = Command::new(&stage1_bin)
        .arg("emit-c")
        .arg(&entry_mr)
        .arg("-o")
        .arg(&stage2_c_path)
        .output()
        .expect("emit stage2.c");
    assert!(
        emit_s2.status.success(),
        "stage1 emit-c failed: {}",
        String::from_utf8_lossy(&emit_s2.stderr)
    );
    let bld_s2 = Command::new(&stage1_bin)
        .arg("build")
        .arg(&entry_mr)
        .arg("-o")
        .arg(&stage2_bin)
        .output()
        .expect("build morac stage2");
    assert!(
        bld_s2.status.success(),
        "stage1 build failed: {}",
        String::from_utf8_lossy(&bld_s2.stderr)
    );

    // 4. Stage 2 -> Stage 3: emit stage3.c and build morac_stage3
    let stage3_c_path = dir.file("stage3.c");
    let stage3_bin = dir.file("morac_stage3");
    let emit_s3 = Command::new(&stage2_bin)
        .arg("emit-c")
        .arg(&entry_mr)
        .arg("-o")
        .arg(&stage3_c_path)
        .output()
        .expect("emit stage3.c");
    assert!(
        emit_s3.status.success(),
        "stage2 emit-c failed: {}",
        String::from_utf8_lossy(&emit_s3.stderr)
    );
    let bld_s3 = Command::new(&stage2_bin)
        .arg("build")
        .arg(&entry_mr)
        .arg("-o")
        .arg(&stage3_bin)
        .output()
        .expect("build morac stage3");
    assert!(
        bld_s3.status.success(),
        "stage2 build failed: {}",
        String::from_utf8_lossy(&bld_s3.stderr)
    );

    // 5. Fixed-point guarantee: stage2.c and stage3.c are byte-for-byte identical
    let stage2_c = fs::read_to_string(&stage2_c_path).expect("read stage2.c");
    let stage3_c = fs::read_to_string(&stage3_c_path).expect("read stage3.c");
    assert!(!stage2_c.is_empty());
    assert_eq!(
        stage2_c, stage3_c,
        "fixed-point mismatch: stage2.c ({} B) != stage3.c ({} B)",
        stage2_c.len(),
        stage3_c.len()
    );

    // 6. Independent program parity: morac_stage3 compiled binary matches `mora run`
    let app_mr = dir.file("self_host_probe.mr");
    let app_bin = dir.file("self_host_probe_bin");
    let work_txt = dir.file("probe_io.txt");
    let probe_src = format!(
        r#"enum Expr {{
    Num(i64)
    Add(list[Expr])
    Neg(list[Expr])
}}

schema Cfg {{
    label: str
    items: list[i64]
    tag: Option[Expr]
}}

fn eval_expr(e: Expr) -> i64 {{
    return match e {{
        Expr::Num(n) => n
        Expr::Neg(xs) => -eval_expr(xs[0])
        Expr::Add(kids) => {{
            var acc = 0
            for k in kids {{
                acc = acc + eval_expr(k)
            }}
            return acc
        }}
    }}
}}

fn div_checked(a: i64, b: i64) -> Result[i64, str] {{
    if b == 0 {{
        return Err("div-by-zero")
    }}
    return Ok(a / b)
}}

fn chain_q(a: i64, b: i64) -> Result[i64, str] {{
    let q = div_checked(a, b)?
    return Ok(q + 5)
}}

fn main() {{
    let tree = Expr::Add([Expr::Num(10), Expr::Neg([Expr::Num(3)]), Expr::Add([Expr::Num(4), Expr::Num(5)])])
    print(eval_expr(tree))
    var cfg = Cfg {{ label: "v1", items: [1, 2], tag: Some(Expr::Num(7)) }}
    let snap = cfg
    cfg.items.push(99)
    print(str(snap.items) + "|" + str(cfg.items))
    print(cfg.tag.is_some())
    print(str(chain_q(20, 4)) + "|" + str(chain_q(20, 0)))
    var m: map[str, i64] = {{ "b": 2, "a": 1 }}
    m["c"] = 3
    print(str(m.keys()) + "|" + str(m.get("z", -1)))
    fs.write({io_lit}, "stage3-fs")
    print(fs.read({io_lit}))
    print(os.args())
    let p = proc.run("echo", ["hello-morac"])
    print(str(p.status) + ":" + str.trim(p.stdout))
}}
"#,
        io_lit = serde_json::to_string(&work_txt.to_string_lossy().as_ref()).unwrap()
    );
    fs::write(&app_mr, probe_src).unwrap();

    let ref_run = Command::new(mora_bin())
        .arg("run")
        .arg(&app_mr)
        .args(["--", "arg1", "arg2"])
        .output()
        .expect("mora run probe");
    assert!(
        ref_run.status.success(),
        "mora run probe failed: {}",
        String::from_utf8_lossy(&ref_run.stderr)
    );

    let m3_chk = Command::new(&stage3_bin)
        .arg("check")
        .arg(&app_mr)
        .output()
        .expect("stage3 check probe");
    assert!(
        m3_chk.status.success(),
        "stage3 check failed: {}",
        String::from_utf8_lossy(&m3_chk.stderr)
    );

    let m3_bld = Command::new(&stage3_bin)
        .arg("build")
        .arg(&app_mr)
        .arg("-o")
        .arg(&app_bin)
        .output()
        .expect("stage3 build probe");
    assert!(
        m3_bld.status.success(),
        "stage3 build failed: {}",
        String::from_utf8_lossy(&m3_bld.stderr)
    );

    let m3_run = Command::new(&app_bin)
        .args(["arg1", "arg2"])
        .output()
        .expect("run stage3 compiled probe");
    assert!(m3_run.status.success());
    assert_eq!(
        String::from_utf8_lossy(&m3_run.stdout),
        String::from_utf8_lossy(&ref_run.stdout),
        "stage3 binary output differed from mora run"
    );

    // 7. Negative test: morac_stage3 check rejects non-exhaustive match with non-zero exit
    let bad_mr = dir.file("bad_non_exhaustive.mr");
    fs::write(
        &bad_mr,
        "fn main() {\n    let x: Option[i64] = Some(1)\n    print(match x {\n        Some(n) => n\n    })\n}\n",
    )
    .unwrap();
    let bad_chk = Command::new(&stage3_bin)
        .arg("check")
        .arg(&bad_mr)
        .output()
        .expect("stage3 check invalid");
    assert!(!bad_chk.status.success());
    assert!(String::from_utf8_lossy(&bad_chk.stderr).contains("non-exhaustive"));
}

#[test]
fn p21_stage2a_morac_tensor_shape_autograd_gguf() {
    use mora::gguf::{
        f32_to_bf16, f32_to_f16, quantize_q4_0, quantize_q4_k, quantize_q6_k, quantize_q8_0,
        write_gguf_v3, GgmlType, GgufMetaValue, GgufWriteTensor,
    };

    let dir = TempDirGuard::new("stage2a_tensor_autograd");
    let entry_mr = repo_path("compiler/src/main.mr");

    // 1. Build Stage 1 -> Stage 2 self-hosted morac
    let stage1_bin = dir.file("morac_s1");
    let b1 = Command::new(mora_bin())
        .args(["build", "--native", "-o"])
        .arg(&stage1_bin)
        .arg(&entry_mr)
        .output()
        .expect("build morac s1");
    assert!(b1.status.success(), "s1 build failed: {}", String::from_utf8_lossy(&b1.stderr));

    let stage2_bin = dir.file("morac_s2");
    let b2 = Command::new(&stage1_bin)
        .arg("build")
        .arg(&entry_mr)
        .arg("-o")
        .arg(&stage2_bin)
        .output()
        .expect("build morac s2");
    assert!(b2.status.success(), "s2 build failed: {}", String::from_utf8_lossy(&b2.stderr));

    // 2. Compile-time shape errors (E0301-E0305) + arithmetic dim algebra pass
    let err_cases: [(&str, &str, &str); 4] = [
        (
            "e0302.mr",
            "fn main() {\n    let a = ones(4, 256)\n    let b = ones(128)\n    print(a + b)\n}\n",
            "E0302",
        ),
        (
            "e0303.mr",
            "fn f(x: f32[N, A], w: f32[B, 4]) -> f32[N, 4] {\n    return x @ w\n}\nfn main() {\n    print(f(ones(2, 3), ones(3, 4)))\n}\n",
            "E0303",
        ),
        (
            "e0304.mr",
            "fn main() {\n    let w = gguf.load(\"x.gguf\", \"w\")\n    print(w.shape)\n}\n",
            "E0304",
        ),
        (
            "e0305.mr",
            "fn f(x: f32[A, 4]) -> f32[B, 4] {\n    return x\n}\nfn main() {\n    print(f(ones(2, 4)))\n}\n",
            "E0305",
        ),
    ];
    let e0301_chk = Command::new(&stage2_bin)
        .arg("check")
        .arg(repo_path("examples/shape_error_demo.mr"))
        .output()
        .unwrap();
    assert!(!e0301_chk.status.success());
    assert!(
        String::from_utf8_lossy(&e0301_chk.stderr).contains("E0301"),
        "expected E0301, got: {}",
        String::from_utf8_lossy(&e0301_chk.stderr)
    );
    for (fname, src, code) in err_cases {
        let p = dir.file(fname);
        fs::write(&p, src).unwrap();
        let chk = Command::new(&stage2_bin).arg("check").arg(&p).output().unwrap();
        assert!(!chk.status.success(), "{} unexpectedly passed", fname);
        let err = String::from_utf8_lossy(&chk.stderr);
        assert!(err.contains(code), "{}: expected {}, got:\n{}", fname, code, err);
    }

    let alg_mr = dir.file("sym_alg.mr");
    let alg_bin = dir.file("sym_alg_bin");
    fs::write(
        &alg_mr,
        "fn proj(x: f32[Batch, D * 4], w: f32[4 * D, (H * Dh) / H]) -> f32[Batch, Dh] {\n    return x @ w\n}\nfn main() {\n    let y = proj(ones(2, 12), ones(12, 5))\n    print(y.shape)\n}\n",
    )
    .unwrap();
    let alg_b = Command::new(&stage2_bin)
        .arg("build")
        .arg(&alg_mr)
        .arg("-o")
        .arg(&alg_bin)
        .output()
        .unwrap();
    assert!(alg_b.status.success(), "sym_alg failed: {}", String::from_utf8_lossy(&alg_b.stderr));
    let alg_r = Command::new(&alg_bin).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&alg_r.stdout), "[2, 5]\n");

    // 3. Stdout parity across core ML examples built with morac_stage2
    for (tag, rel) in [
        ("linear_relu", "examples/linear_relu.mr"),
        ("mlp_bench", "examples/mlp_bench.mr"),
        ("native_kernel", "examples/native_kernel.mr"),
        ("tiny_llm_syn", "examples/tiny_llm/main.mr"),
    ] {
        let src_p = repo_path(rel);
        let out_b = dir.file(&format!("{}_s2", tag));
        let bld = Command::new(&stage2_bin)
            .arg("build")
            .arg(&src_p)
            .arg("-o")
            .arg(&out_b)
            .output()
            .unwrap();
        assert!(
            bld.status.success(),
            "morac_s2 build {} failed: {}",
            rel,
            String::from_utf8_lossy(&bld.stderr)
        );
        let s2_run = Command::new(&out_b)
            .env("MORA_TINY_LLM_GGUF", "")
            .output()
            .unwrap();
        let ref_run = Command::new(mora_bin())
            .arg("run")
            .arg(&src_p)
            .env("MORA_TINY_LLM_GGUF", "")
            .output()
            .unwrap();
        assert!(s2_run.status.success());
        assert!(ref_run.status.success());
        assert_eq!(
            String::from_utf8_lossy(&s2_run.stdout),
            String::from_utf8_lossy(&ref_run.stdout),
            "{} stdout mismatch between morac_s2 and mora run",
            rel
        );
    }

    // 4. Autograd training parity: examples/train_xor.mr
    let xor_mr = repo_path("examples/train_xor.mr");
    let xor_bin = dir.file("train_xor_s2");
    let xor_bld = Command::new(&stage2_bin)
        .arg("build")
        .arg(&xor_mr)
        .arg("-o")
        .arg(&xor_bin)
        .output()
        .unwrap();
    assert!(
        xor_bld.status.success(),
        "train_xor morac_s2 build failed: {}",
        String::from_utf8_lossy(&xor_bld.stderr)
    );
    let xor_nat_bin = dir.file("train_xor_nat");
    let xor_nat_bld = Command::new(mora_bin())
        .arg("build")
        .arg(&xor_mr)
        .arg("-o")
        .arg(&xor_nat_bin)
        .arg("--native")
        .output()
        .unwrap();
    assert!(xor_nat_bld.status.success());
    let xor_run = Command::new(&xor_bin).output().unwrap();
    let xor_nat_run = Command::new(&xor_nat_bin).output().unwrap();
    let xor_ref = Command::new(mora_bin()).arg("run").arg(&xor_mr).output().unwrap();
    assert!(xor_run.status.success());
    assert!(xor_nat_run.status.success());
    let xor_s = String::from_utf8_lossy(&xor_run.stdout);
    let xor_nat_s = String::from_utf8_lossy(&xor_nat_run.stdout);
    let xor_ref_s = String::from_utf8_lossy(&xor_ref.stdout);
    assert_eq!(xor_s, xor_nat_s, "train_xor morac_s2 vs rust --native mismatch");
    let init_s2 = parse_prefixed_f32(&xor_s, "initial_loss=");
    let init_ref = parse_prefixed_f32(&xor_ref_s, "initial_loss=");
    let final_loss = parse_prefixed_f32(&xor_s, "final_loss=");
    let final_ref = parse_prefixed_f32(&xor_ref_s, "final_loss=");
    assert!(final_loss < 0.05, "train_xor did not converge: {}", xor_s);
    assert!((init_s2 - init_ref).abs() < 1e-5, "{} vs {}", init_s2, init_ref);
    assert!((final_loss - final_ref).abs() < 1e-5, "{} vs {}", final_loss, final_ref);
    assert_eq!(xor_s.lines().last(), xor_ref_s.lines().last());

    // 5. Quantized GGUF inference (local_gguf_inference + tiny_llm + Q4_K / Q6_K)
    let mut w_data = vec![0.0f32; 32 * 16];
    for r in 0..32 {
        w_data[r * 16 + 7] = 1.0;
    }
    let b_data: Vec<f32> = (0..16).map(|i| if i == 7 { 2.0 } else { -5.0 }).collect();
    let q4k_data: Vec<f32> = (0..256).map(|i| (i as f32) * 0.01 - 1.2).collect();
    let q6k_data: Vec<f32> = (0..256).map(|i| ((i % 17) as f32 - 8.0) * 0.1).collect();

    let gguf1_path = dir.file("mlp_quant.gguf");
    let gguf1_bytes = write_gguf_v3(
        &[("general.architecture", GgufMetaValue::Str("mora-mlp".into()))],
        &[
            GgufWriteTensor {
                name: "layer0.weight",
                shape: vec![32, 16],
                ggml_type: GgmlType::Q8_0,
                raw_bytes: quantize_q8_0(&w_data).unwrap(),
            },
            GgufWriteTensor {
                name: "layer0.bias",
                shape: vec![16],
                ggml_type: GgmlType::F16,
                raw_bytes: b_data.iter().flat_map(|v| f32_to_f16(*v).to_le_bytes()).collect(),
            },
            GgufWriteTensor {
                name: "aux.q4k",
                shape: vec![256],
                ggml_type: GgmlType::Q4K,
                raw_bytes: quantize_q4_k(&q4k_data).unwrap(),
            },
            GgufWriteTensor {
                name: "aux.q6k",
                shape: vec![256],
                ggml_type: GgmlType::Q6K,
                raw_bytes: quantize_q6_k(&q6k_data).unwrap(),
            },
        ],
    )
    .unwrap();
    fs::write(&gguf1_path, gguf1_bytes).unwrap();

    let gguf_mr = repo_path("examples/local_gguf_inference.mr");
    let gguf_bin = dir.file("local_gguf_s2");
    let gb = Command::new(&stage2_bin)
        .arg("build")
        .arg(&gguf_mr)
        .arg("-o")
        .arg(&gguf_bin)
        .output()
        .unwrap();
    assert!(gb.status.success(), "local_gguf morac_s2 failed: {}", String::from_utf8_lossy(&gb.stderr));
    let gr = Command::new(&gguf_bin).env("MORA_GGUF_PATH", &gguf1_path).output().unwrap();
    let gref = Command::new(mora_bin())
        .arg("run")
        .arg(&gguf_mr)
        .env("MORA_GGUF_PATH", &gguf1_path)
        .output()
        .unwrap();
    assert!(gr.status.success());
    assert_eq!(String::from_utf8_lossy(&gr.stdout), String::from_utf8_lossy(&gref.stdout));

    // Verify tiny_llm with live quantized GGUF + Q4_K / Q6_K direct load parity
    let mut tok_emb = vec![0.1f32; 16 * 32];
    for r in 0..16 {
        for c in 0..32 {
            tok_emb[r * 32 + c] = ((r + c) % 5) as f32 * 0.25 - 0.3;
        }
    }
    let rms_w = [1.0f32; 32];
    let wq: Vec<f32> = (0..32 * 32).map(|i| ((i % 7) as f32 - 3.0) * 0.05).collect();
    let wk: Vec<f32> = (0..32 * 32).map(|i| ((i % 5) as f32 - 2.0) * 0.05).collect();
    let wv: Vec<f32> = (0..32 * 32).map(|i| ((i % 9) as f32 - 4.0) * 0.04).collect();
    let w_gate = vec![0.05f32; 32 * 64];
    let w_up = vec![0.05f32; 32 * 64];
    let w_down = vec![0.05f32; 64 * 32];
    let mut lm_head = vec![-0.1f32; 32 * 16];
    for r in 0..32 {
        lm_head[r * 16 + 11] = 0.8;
    }
    let gguf2_path = dir.file("tiny_s2.gguf");
    let gguf2_bytes = write_gguf_v3(
        &[("general.architecture", GgufMetaValue::Str("tiny-mora-llm".into()))],
        &[
            GgufWriteTensor {
                name: "tok_emb",
                shape: vec![16, 32],
                ggml_type: GgmlType::Q8_0,
                raw_bytes: quantize_q8_0(&tok_emb).unwrap(),
            },
            GgufWriteTensor {
                name: "rms_w",
                shape: vec![32],
                ggml_type: GgmlType::F32,
                raw_bytes: rms_w.iter().flat_map(|v| v.to_le_bytes()).collect(),
            },
            GgufWriteTensor {
                name: "wq",
                shape: vec![32, 32],
                ggml_type: GgmlType::F16,
                raw_bytes: wq.iter().flat_map(|v| f32_to_f16(*v).to_le_bytes()).collect(),
            },
            GgufWriteTensor {
                name: "wk",
                shape: vec![32, 32],
                ggml_type: GgmlType::BF16,
                raw_bytes: wk.iter().flat_map(|v| f32_to_bf16(*v).to_le_bytes()).collect(),
            },
            GgufWriteTensor {
                name: "wv",
                shape: vec![32, 32],
                ggml_type: GgmlType::Q4_0,
                raw_bytes: quantize_q4_0(&wv).unwrap(),
            },
            GgufWriteTensor {
                name: "w_gate",
                shape: vec![32, 64],
                ggml_type: GgmlType::Q8_0,
                raw_bytes: quantize_q8_0(&w_gate).unwrap(),
            },
            GgufWriteTensor {
                name: "w_up",
                shape: vec![32, 64],
                ggml_type: GgmlType::Q8_0,
                raw_bytes: quantize_q8_0(&w_up).unwrap(),
            },
            GgufWriteTensor {
                name: "w_down",
                shape: vec![64, 32],
                ggml_type: GgmlType::F16,
                raw_bytes: w_down.iter().flat_map(|v| f32_to_f16(*v).to_le_bytes()).collect(),
            },
            GgufWriteTensor {
                name: "lm_head",
                shape: vec![32, 16],
                ggml_type: GgmlType::Q4_0,
                raw_bytes: quantize_q4_0(&lm_head).unwrap(),
            },
        ],
    )
    .unwrap();
    fs::write(&gguf2_path, gguf2_bytes).unwrap();

    let llm_s2_bin = dir.file("tiny_llm_syn_s2");
    let llm_g_run = Command::new(&llm_s2_bin).env("MORA_TINY_LLM_GGUF", &gguf2_path).output().unwrap();
    let llm_g_ref = Command::new(mora_bin())
        .arg("run")
        .arg(repo_path("examples/tiny_llm/main.mr"))
        .env("MORA_TINY_LLM_GGUF", &gguf2_path)
        .output()
        .unwrap();
    assert!(llm_g_run.status.success());
    assert_eq!(String::from_utf8_lossy(&llm_g_run.stdout), String::from_utf8_lossy(&llm_g_ref.stdout));

    // 6. Comprehensive tensor + autograd + K-quant + retrieval + Option[Tensor] probe
    let probe_mr = dir.file("stage2a_probe.mr");
    let probe_bin = dir.file("stage2a_probe_bin");
    let probe_src = r#"fn maybe_vec(ok: bool) -> Option[f32[3]] {
    if ok {
        return Some(json.parse("[3,4,0]", f32[3]))
    }
    return None
}

fn main() {
    let m: f32[2, 2] = json.parse("[[1,2],[3,4]]", f32[2, 2])
    let mt = transpose(m)
    print(mt)
    print(softmax(json.parse("[1,2,3]", f32[3])))
    print(sum(exp(json.parse("[0,1]", f32[2]))))
    print(mean(log(json.parse("[1,1]", f32[2]))))

    let v = json.parse("[3,4]", f32[2])
    assert_near(l2_norm(v), 5.0, 1e-4)
    print(v[0])
    print(v[1])

    let docs: list[str] = ["a", "b", "c"]
    let vecs: f32[3, 2] = json.parse("[[1,0],[0,1],[0.6,0.8]]", f32[3, 2])
    let q: f32[2] = json.parse("[0.6,0.8]", f32[2])
    let sims = cosine_sim(vecs, q)
    let top = topk(sims, 2)
    assert_eq(top, [2, 1])
    print(docs[top[0]])

    match maybe_vec(true) {
        Some(t) => assert_near(l2_norm(t), 5.0, 1e-4)
        None => assert(false)
    }

    let p = env.get("MORA_GGUF_PATH")
    let q4k: f32[256] = gguf.load(p, "aux.q4k")
    let q6k: f32[256] = gguf.load(p, "aux.q6k")
    print(q4k.shape)
    print(q6k.shape)

    autograd.reset()
    let logits: f32[2, 2] = autograd.track(json.parse("[[2,0],[0,2]]", f32[2, 2]))
    let targs: f32[2, 2] = json.parse("[[1,0],[0,1]]", f32[2, 2])
    let ce = cross_entropy(logits, targs)
    autograd.backward(ce)
    let g = autograd.grad(logits)
    assert_near(sum(g), 0.0, 1e-4)
    assert(ce > 0.0)
    print("CE_OK")
}
"#;
    fs::write(&probe_mr, probe_src).unwrap();
    let pb = Command::new(&stage2_bin)
        .arg("build")
        .arg(&probe_mr)
        .arg("-o")
        .arg(&probe_bin)
        .output()
        .unwrap();
    assert!(pb.status.success(), "probe morac_s2 build failed: {}", String::from_utf8_lossy(&pb.stderr));
    let pr = Command::new(&probe_bin).env("MORA_GGUF_PATH", &gguf1_path).output().unwrap();
    let pref = Command::new(mora_bin())
        .arg("run")
        .arg(&probe_mr)
        .env("MORA_GGUF_PATH", &gguf1_path)
        .output()
        .unwrap();
    assert!(pr.status.success(), "probe runtime err: {}", String::from_utf8_lossy(&pr.stderr));
    assert!(pref.status.success());
    let pr_lines: Vec<&str> = std::str::from_utf8(&pr.stdout).unwrap().lines().collect();
    let pref_lines: Vec<&str> = std::str::from_utf8(&pref.stdout).unwrap().lines().collect();
    assert_eq!(pr_lines.len(), pref_lines.len());
    for (i, (a, b)) in pr_lines.iter().zip(pref_lines.iter()).enumerate() {
        if i == 2 {
            let fa: f32 = a.parse().unwrap();
            let fb: f32 = b.parse().unwrap();
            assert!((fa - fb).abs() < 1e-5, "{} vs {}", fa, fb);
        } else {
            assert_eq!(a, b);
        }
    }
}

#[test]
fn p22_stage2b_morac_fmt_test_run_and_manifest() {
    let dir = TempDirGuard::new("stage2b_tools_manifest");
    let entry_mr = repo_path("compiler/src/main.mr");
    let stage1_bin = dir.file("morac_s1");
    let stage2_bin = dir.file("morac_s2");

    let b1 = Command::new(mora_bin())
        .args(["build", "--native", "-o"])
        .arg(&stage1_bin)
        .arg(&entry_mr)
        .output()
        .unwrap();
    assert!(b1.status.success(), "stage1 failed: {}", String::from_utf8_lossy(&b1.stderr));
    let b2 = Command::new(&stage1_bin)
        .arg("build")
        .arg(&entry_mr)
        .arg("-o")
        .arg(&stage2_bin)
        .output()
        .unwrap();
    assert!(b2.status.success(), "stage2 failed: {}", String::from_utf8_lossy(&b2.stderr));

    // 1. morac fmt: byte-for-byte parity with `mora fmt` across compiler + examples + messy input
    let mut chk_cmd = Command::new(&stage2_bin);
    chk_cmd.args(["fmt", "--check"]);
    for rel in [
        "compiler/src/token.mr",
        "compiler/src/lexer.mr",
        "compiler/src/ast.mr",
        "compiler/src/parser.mr",
        "compiler/src/manifest.mr",
        "compiler/src/loader.mr",
        "compiler/src/shapes.mr",
        "compiler/src/checker.mr",
        "compiler/src/runtime_c.mr",
        "compiler/src/runtime_tensor_c.mr",
        "compiler/src/codegen_c.mr",
        "compiler/src/fmt.mr",
        "compiler/src/main.mr",
        "examples/linear_relu.mr",
        "examples/tests_demo.mr",
        "examples/tiny_llm/layers.mr",
        "examples/tiny_llm/main.mr",
    ] {
        chk_cmd.arg(repo_path(rel));
    }
    let chk_out = chk_cmd.output().unwrap();
    assert!(
        chk_out.status.success(),
        "morac_s2 fmt --check failed: {}",
        String::from_utf8_lossy(&chk_out.stderr)
    );

    let messy_src = "// header comment\nschema  Pair{a:i64,b:str}\nenum Msg{OkMsg(i64),Empty}\nfn   calc(x:f32[Batch,D],w:f32[D,D*4])->f32[Batch,D*4]{let m={k:1,x:2};let z=Pair{a:1,b:\"hi\"};\nif(1==1){return x@w}else{return x@w}}\nfn main(){print(1);}\n";
    let messy_mr = dir.file("messy.mr");
    fs::write(&messy_mr, messy_src).unwrap();

    let mc_chk1 = Command::new(&stage2_bin).arg("fmt").arg("--check").arg(&messy_mr).output().unwrap();
    assert!(!mc_chk1.status.success());
    let mc_chk1_err = String::from_utf8_lossy(&mc_chk1.stderr);
    assert!(mc_chk1_err.contains("Needs formatting:"), "unexpected fmt --check stderr: {}", mc_chk1_err);

    let mc_stdout = Command::new(&stage2_bin).arg("fmt").arg("--stdout").arg(&messy_mr).output().unwrap();
    let rs_stdout = Command::new(mora_bin()).arg("fmt").arg("--stdout").arg(&messy_mr).output().unwrap();
    assert!(mc_stdout.status.success());
    assert!(rs_stdout.status.success());
    assert_eq!(
        String::from_utf8_lossy(&mc_stdout.stdout),
        String::from_utf8_lossy(&rs_stdout.stdout),
        "morac fmt vs mora fmt output mismatch"
    );

    let mc_fix = Command::new(&stage2_bin).arg("fmt").arg(&messy_mr).output().unwrap();
    assert!(mc_fix.status.success());
    let mc_chk2 = Command::new(&stage2_bin).arg("fmt").arg("--check").arg(&messy_mr).output().unwrap();
    assert!(mc_chk2.status.success());

    // 2. morac test: examples/tests_demo.mr, --filter, and isolated multi-test directory discovery
    let tdemo = repo_path("examples/tests_demo.mr");
    let tr = Command::new(&stage2_bin).arg("test").arg(&tdemo).output().unwrap();
    assert!(tr.status.success(), "morac_s2 test tests_demo failed: {}", String::from_utf8_lossy(&tr.stderr));
    let tr_s = String::from_utf8_lossy(&tr.stdout);
    assert!(tr_s.contains("3 passed; 0 failed"), "unexpected test output: {}", tr_s);

    let tr_f = Command::new(&stage2_bin).args(["test"]).arg(&tdemo).args(["--filter", "rms_block"]).output().unwrap();
    assert!(tr_f.status.success());
    assert!(String::from_utf8_lossy(&tr_f.stdout).contains("1 passed; 0 failed"));

    let tdir = dir.file("tproj");
    fs::create_dir_all(&tdir).unwrap();
    fs::write(tdir.join("helper.mr"), "fn double_x(x: i64) -> i64 {\n    return x * 2\n}\n").unwrap();
    fs::write(
        tdir.join("suite_test.mr"),
        "import \"./helper.mr\"\ntest \"fails first\" {\n    assert(false, \"boom\")\n}\ntest \"still runs second\" {\n    assert_eq(double_x(21), 42)\n}\n",
    )
    .unwrap();
    let tr_iso = Command::new(&stage2_bin).arg("test").arg(&tdir).output().unwrap();
    assert!(!tr_iso.status.success());
    let tr_iso_s = String::from_utf8_lossy(&tr_iso.stdout);
    assert!(tr_iso_s.contains("FAIL") && tr_iso_s.contains("PASS"), "{}", tr_iso_s);
    assert!(tr_iso_s.contains("1 passed; 1 failed"), "{}", tr_iso_s);

    // 3. morac run: direct run + CLI arg forwarding + exit code preservation
    let run_lr = Command::new(&stage2_bin).arg("run").arg(repo_path("examples/linear_relu.mr")).output().unwrap();
    let ref_lr = Command::new(mora_bin()).arg("run").arg(repo_path("examples/linear_relu.mr")).output().unwrap();
    assert!(run_lr.status.success(), "morac run stderr: {}", String::from_utf8_lossy(&run_lr.stderr));
    assert_eq!(String::from_utf8_lossy(&run_lr.stdout), String::from_utf8_lossy(&ref_lr.stdout));

    let args_mr = dir.file("cli_args.mr");
    fs::write(
        &args_mr,
        "fn main() {\n    let xs = os.args()\n    print(str.join(xs, \",\"))\n    if xs.len() == 2 && xs[1] == \"exit7\" {\n        os.exit(7)\n    }\n}\n",
    )
    .unwrap();
    let ra = Command::new(&stage2_bin).arg("run").arg(&args_mr).args(["--", "alpha", "exit7"]).output().unwrap();
    assert_eq!(ra.status.code(), Some(7));
    assert_eq!(String::from_utf8_lossy(&ra.stdout), "alpha,exit7\n");

    // 4. mora.toml + path & git dependency resolution in morac (including omitted <file.mr> entry)
    let ws = dir.file("pkg_ws");
    let lib_a = ws.join("lib_a");
    let lib_b = ws.join("lib_b");
    let app = ws.join("app");
    fs::create_dir_all(lib_a.join("src")).unwrap();
    fs::create_dir_all(&lib_b).unwrap();
    fs::create_dir_all(app.join("src")).unwrap();

    fs::write(lib_a.join("mora.toml"), "[package]\nname = \"lib_a\"\nversion = \"0.1.0\"\nentry = \"src/lib.mr\"\n").unwrap();
    fs::write(lib_a.join("src/lib.mr"), "fn greet_a() -> str {\n    return \"A\"\n}\n").unwrap();
    fs::write(lib_a.join("src/sub.mr"), "fn sub_msg() -> str {\n    return \"SUB\"\n}\n").unwrap();
    fs::write(lib_b.join("custom.mr"), "fn bias_v() -> i64 {\n    return 41\n}\n").unwrap();

    // Local bare/commit git repo tested via mora pkg add --git + lock + offline cache in morac_stage2
    let git_src = ws.join("git_dep_repo");
    fs::create_dir_all(git_src.join("src")).unwrap();
    fs::write(git_src.join("mora.toml"), "[package]\nname = \"gdep\"\nversion = \"0.1.0\"\nentry = \"src/lib.mr\"\n").unwrap();
    fs::write(git_src.join("src/lib.mr"), "fn git_magic() -> i64 {\n    return 1\n}\n").unwrap();
    for gargs in [
        vec!["init"],
        vec!["config", "user.email", "test@muara.ai"],
        vec!["config", "user.name", "Tester"],
        vec!["add", "."],
        vec!["commit", "-m", "init"],
    ] {
        let g = Command::new("git").args(&gargs).current_dir(&git_src).output().unwrap();
        assert!(g.status.success(), "git {:?} failed: {}", gargs, String::from_utf8_lossy(&g.stderr));
    }

    let pkg_cache = dir.file("git_cache");
    let app_toml = format!(
        "[package]\nname = \"my_app\"\nversion = \"0.1.0\"\nentry = \"src/app.mr\"\n\n[dependencies]\nlib_a = \"../lib_a\"\nlib_b = {{ path = \"../lib_b\", entry = \"custom.mr\" }}\ngdep = {{ git = \"{}\" }}\n",
        git_src.to_string_lossy()
    );
    fs::write(app.join("mora.toml"), app_toml).unwrap();
    fs::write(
        app.join("src/app.mr"),
        "import \"lib_a\"\nimport \"lib_a/sub\"\nimport \"lib_b\"\nimport \"gdep\"\nfn main() {\n    print(greet_a() + \"-\" + sub_msg() + \":\" + str(bias_v() + git_magic()))\n}\n",
    )
    .unwrap();

    let lock_out = Command::new(mora_bin())
        .args(["pkg", "lock", "--manifest"])
        .arg(app.join("mora.toml"))
        .env("MORA_PKG_CACHE", &pkg_cache)
        .output()
        .unwrap();
    assert!(lock_out.status.success(), "mora pkg lock failed: {}", String::from_utf8_lossy(&lock_out.stderr));

    // Invoke morac check / run / build from inside app dir omitting <file.mr>
    let mc_pchk = Command::new(&stage2_bin)
        .arg("check")
        .current_dir(&app)
        .env("MORA_PKG_CACHE", &pkg_cache)
        .output()
        .unwrap();
    assert!(mc_pchk.status.success(), "morac check pkg failed: {}", String::from_utf8_lossy(&mc_pchk.stderr));

    let mc_prun = Command::new(&stage2_bin)
        .arg("run")
        .current_dir(&app)
        .env("MORA_PKG_CACHE", &pkg_cache)
        .output()
        .unwrap();
    assert!(mc_prun.status.success(), "morac run pkg failed: {}", String::from_utf8_lossy(&mc_prun.stderr));
    assert_eq!(String::from_utf8_lossy(&mc_prun.stdout), "A-SUB:42\n");

    let app_bin = dir.file("app_pkg_bin");
    let mc_pbld = Command::new(&stage2_bin)
        .arg("build")
        .arg("-o")
        .arg(&app_bin)
        .current_dir(&app)
        .env("MORA_PKG_CACHE", &pkg_cache)
        .output()
        .unwrap();
    assert!(mc_pbld.status.success(), "morac build pkg failed: {}", String::from_utf8_lossy(&mc_pbld.stderr));
    let app_run = Command::new(&app_bin).output().unwrap();
    assert!(app_run.status.success());
    assert_eq!(String::from_utf8_lossy(&app_run.stdout), "A-SUB:42\n");
}

#[cfg(unix)]
#[test]
fn p23_phase4_proc_spawn_bidirectional_pipes_timeout_and_kill() {
    let dir = TempDirGuard::new("phase4_proc_spawn");
    let mr_path = dir.file("proc_spawn_e2e.mr");
    let bin_path = dir.file("proc_spawn_app");

    let code = r#"
fn ping_worker(tag: str) -> str {
    let p: ChildProc = proc.spawn("sh", ["-c", "IFS= read -r m; echo worker:" + tag + ":$m"])
    p.write_line("hello")
    p.close_stdin()
    let rep = p.read_line(2000).unwrap_or("missing")
    let st = p.wait(2000)
    return rep + ":" + str(st)
}

fn main() {
    // 1. Bidirectional line-by-line JSON-RPC style dialogue + stderr + try_read_line
    let env_map: map[str, str] = { "MORA_WORKER_TAG": "rpc" }
    let p: ChildProc = proc.spawn(
        "sh",
        ["-c", "while IFS= read -r l; do echo err:$l >&2; echo \"$MORA_WORKER_TAG:$l\"; if [ \"$l\" = \"quit\" ]; then break; fi; done; exit 9"],
        env_map
    )
    assert(p.pid() > 0)
    assert(p.is_alive())
    assert(p.try_read_line().is_none())

    p.write_line("{\"id\":1}")
    assert_eq(p.read_line(2000).unwrap_or(""), "rpc:{\"id\":1}")
    assert_eq(p.read_stderr_line(2000).unwrap_or(""), "err:{\"id\":1}")

    p.write_line("quit")
    assert_eq(p.read_line(2000).unwrap_or(""), "rpc:quit")
    assert_eq(p.read_stderr_line(2000).unwrap_or(""), "err:quit")
    assert(p.read_line(2000).is_none())
    let code = p.wait(2000)
    assert_eq(code, 9)
    assert(!p.is_alive())
    print("RPC_OK:" + str(code))

    // 2. Non-blocking read_line timeout & wait timeout caught cleanly via try/catch
    let sleeper: ChildProc = proc.spawn("sh", ["-c", "sleep 10"])
    try {
        let _x = sleeper.read_line(80)
        assert(false, "expected read timeout")
    } catch e {
        assert_eq(e.kind, "proc")
        print("READ_TIMEOUT_OK")
    }
    try {
        let _w = sleeper.wait(80)
        assert(false, "expected wait timeout")
    } catch e {
        assert_eq(e.kind, "proc")
        assert(!sleeper.is_alive())
        print("WAIT_TIMEOUT_OK")
    }

    // 3. Process-group kill() terminates a spawned child cleanly
    let killer: ChildProc = proc.spawn("sh", ["-c", "sleep 10"])
    assert(killer.is_alive())
    killer.kill()
    killer.kill() // idempotent
    assert(!killer.is_alive())
    print("KILL_OK")

    // 4. Concurrent spawn/join talking to two workers in parallel
    let t1: Task[str] = spawn ping_worker("w1")
    let t2: Task[str] = spawn ping_worker("w2")
    let r1 = join(t1)
    let r2 = join(t2)
    print(r1 + "|" + r2)
}
"#;
    fs::write(&mr_path, code).unwrap();

    // Interpreter check & run
    let chk = Command::new(mora_bin()).arg("check").arg(&mr_path).output().unwrap();
    assert!(chk.status.success(), "check failed: {}", String::from_utf8_lossy(&chk.stderr));

    let run_out = Command::new(mora_bin()).arg("run").arg(&mr_path).output().unwrap();
    assert!(run_out.status.success(), "run failed: {}", String::from_utf8_lossy(&run_out.stderr));
    let expected_stdout = "RPC_OK:9\nREAD_TIMEOUT_OK\nWAIT_TIMEOUT_OK\nKILL_OK\nworker:w1:hello:0|worker:w2:hello:0\n";
    assert_eq!(String::from_utf8_lossy(&run_out.stdout), expected_stdout);

    // Bundled binary parity
    let bld = Command::new(mora_bin())
        .arg("build")
        .arg(&mr_path)
        .arg("-o")
        .arg(&bin_path)
        .output()
        .unwrap();
    assert!(bld.status.success(), "build failed: {}", String::from_utf8_lossy(&bld.stderr));
    let bin_run = Command::new(&bin_path).output().unwrap();
    assert!(bin_run.status.success(), "bundled run failed: {}", String::from_utf8_lossy(&bin_run.stderr));
    assert_eq!(String::from_utf8_lossy(&bin_run.stdout), expected_stdout);

    // Clean E0501 gating on --vm and --native
    let vm_out = Command::new(mora_bin()).args(["run", "--vm"]).arg(&mr_path).output().unwrap();
    assert!(!vm_out.status.success());
    assert!(
        String::from_utf8_lossy(&vm_out.stderr).contains("E0501"),
        "expected E0501 on --vm, got: {}",
        String::from_utf8_lossy(&vm_out.stderr)
    );

    let nat_bin = dir.file("proc_spawn_native");
    let nat_out = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&mr_path)
        .arg("-o")
        .arg(&nat_bin)
        .output()
        .unwrap();
    assert!(!nat_out.status.success());
    assert!(
        String::from_utf8_lossy(&nat_out.stderr).contains("E0501"),
        "expected E0501 on --native, got: {}",
        String::from_utf8_lossy(&nat_out.stderr)
    );
}

#[cfg(unix)]
#[test]
fn p24_phase4_chan_and_select_concurrency() {
    let dir = TempDirGuard::new("mora_p24_chan_select");
    let mr_path = dir.file("chan_select_demo.mr");
    let bin_path = dir.file("chan_select_bin");

    let code = r#"
fn producer(ch: chan[i64], count: i64) {
    for i in 0..count {
        assert(ch.send(i + 10))
    }
    ch.close()
}

fn delayed_echo(ch: chan[str], msg: str, ms: i64) {
    time.sleep_ms(ms)
    ch.send(msg)
}

fn main() {
    // 1. Bounded channel backpressure + drain on close
    let b: chan[i64] = chan(2)
    let prod = spawn producer(b, 5)
    var sum = 0
    while true {
        match b.recv() {
            Some(v) => { sum = sum + v }
            None => { break }
        }
    }
    join(prod)
    assert(b.is_closed())
    assert_eq(sum, 60)

    // 2. Non-blocking default + timeout + async wakeup select
    let c1 = chan.new(str)
    let c2 = chan.new(str)
    let def_res: str = select {
        c1.recv() => _ "c1"
        default => "IDLE"
    }
    assert_eq(def_res, "IDLE")

    let t1 = spawn delayed_echo(c1, "FAST", 10)
    let t2 = spawn delayed_echo(c2, "SLOW", 120)
    let fast_res: str = select {
        let v = c1.recv() => v.unwrap_or("closed")
        let v = c2.recv() => v.unwrap_or("closed")
        timeout(1000) => "TIMEOUT"
    }
    assert_eq(fast_res, "FAST")
    join(t1)
    join(t2)
    assert_eq(c2.recv().unwrap_or(""), "SLOW")

    // 3. Round-robin fairness across simultaneously ready channels
    let fa: chan[i64] = chan.new(i64, 4)
    let fb: chan[i64] = chan.new(i64, 4)
    for k in 0..4 {
        assert(fa.try_send(1))
        assert(fb.try_send(10))
    }
    var from_a = 0
    var from_b = 0
    var trace: list[str] = []
    for k in 0..8 {
        select {
            fa.recv() => v {
                from_a = from_a + v.unwrap_or(0)
                trace = append(trace, "a")
            }
            fb.recv() => v {
                from_b = from_b + v.unwrap_or(0)
                trace = append(trace, "b")
            }
        }
    }
    assert_eq(from_a, 4)
    assert_eq(from_b, 40)
    assert(trace[0] != trace[1] || trace[1] != trace[2])

    // 4. Combine ChildProc pipes and channel inside one select loop
    let child: ChildProc = proc.spawn("sh", ["-c", "echo out_line; echo err_line >&2"])
    let done_ch = chan.new(str)
    done_ch.send("CHAN_OK")
    var got_out = false
    var got_err = false
    var got_ch = false
    while !got_out || !got_err || !got_ch {
        select {
            child.read_line() => l {
                match l {
                    Some(s) => {
                        if s == "out_line" { got_out = true }
                    }
                    None => {}
                }
            }
            child.read_stderr_line() => e {
                match e {
                    Some(s) => {
                        if s == "err_line" { got_err = true }
                    }
                    None => {}
                }
            }
            done_ch.recv() => m {
                match m {
                    Some(s) => {
                        if s == "CHAN_OK" { got_ch = true }
                    }
                    None => {}
                }
            }
            timeout(2000) => {
                assert(false, "select ChildProc timeout")
            }
        }
    }
    assert_eq(child.wait(2000), 0)
    print("PHASE4_CHAN_SELECT_OK")
}
"#;
    fs::write(&mr_path, code).unwrap();

    let chk = Command::new(mora_bin()).arg("check").arg(&mr_path).output().unwrap();
    assert!(chk.status.success(), "check failed: {}", String::from_utf8_lossy(&chk.stderr));

    let run_out = Command::new(mora_bin()).arg("run").arg(&mr_path).output().unwrap();
    assert!(run_out.status.success(), "run failed: {}", String::from_utf8_lossy(&run_out.stderr));
    assert_eq!(String::from_utf8_lossy(&run_out.stdout), "PHASE4_CHAN_SELECT_OK\n");

    let bld = Command::new(mora_bin())
        .arg("build")
        .arg(&mr_path)
        .arg("-o")
        .arg(&bin_path)
        .output()
        .unwrap();
    assert!(bld.status.success(), "build failed: {}", String::from_utf8_lossy(&bld.stderr));
    let bin_run = Command::new(&bin_path).output().unwrap();
    assert!(bin_run.status.success(), "bundled run failed: {}", String::from_utf8_lossy(&bin_run.stderr));
    assert_eq!(String::from_utf8_lossy(&bin_run.stdout), "PHASE4_CHAN_SELECT_OK\n");

    let vm_out = Command::new(mora_bin()).args(["run", "--vm"]).arg(&mr_path).output().unwrap();
    assert!(!vm_out.status.success());
    assert!(
        String::from_utf8_lossy(&vm_out.stderr).contains("E0501"),
        "expected E0501 on --vm, got: {}",
        String::from_utf8_lossy(&vm_out.stderr)
    );

    let nat_bin = dir.file("chan_select_native");
    let nat_out = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&mr_path)
        .arg("-o")
        .arg(&nat_bin)
        .output()
        .unwrap();
    assert!(!nat_out.status.success());
    assert!(
        String::from_utf8_lossy(&nat_out.stderr).contains("E0501"),
        "expected E0501 on --native, got: {}",
        String::from_utf8_lossy(&nat_out.stderr)
    );
}

#[cfg(unix)]
#[test]
fn p25_phase4_os_chmod_signals_and_unix_sockets() {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixStream as StdUnixStream;

    let dir = TempDirGuard::new("mora_p25_os_unix");

    // 1. os.pid() + os.chmod() parity across Interpreter, Bundler, and --native C99
    let chmod_target = dir.file("secret_key.txt");
    fs::write(&chmod_target, "key-material").unwrap();
    let chmod_mr = dir.file("os_native.mr");
    let chmod_nat = dir.file("os_native_bin");
    let chmod_str = chmod_target
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    let chmod_code = format!(
        r#"
fn main() {{
    let pid: i64 = os.pid()
    if pid <= 0 {{
        os.exit(1)
    }}
    os.chmod("{p}", 0o600)
    print("CHMOD_OK")
}}
"#,
        p = chmod_str
    );
    fs::write(&chmod_mr, chmod_code).unwrap();

    let interp_chmod = Command::new(mora_bin())
        .arg("run")
        .arg(&chmod_mr)
        .output()
        .unwrap();
    assert!(interp_chmod.status.success());
    assert_eq!(
        fs::metadata(&chmod_target).unwrap().permissions().mode() & 0o777,
        0o600
    );

    fs::set_permissions(&chmod_target, fs::Permissions::from_mode(0o644)).unwrap();
    let bld_nat = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&chmod_mr)
        .arg("-o")
        .arg(&chmod_nat)
        .output()
        .unwrap();
    assert!(
        bld_nat.status.success(),
        "native build failed: {}",
        String::from_utf8_lossy(&bld_nat.stderr)
    );
    let nat_run = Command::new(&chmod_nat).output().unwrap();
    assert!(nat_run.status.success());
    assert_eq!(String::from_utf8_lossy(&nat_run.stdout), "CHMOD_OK\n");
    assert_eq!(
        fs::metadata(&chmod_target).unwrap().permissions().mode() & 0o777,
        0o600
    );

    // 2. Live Unix socket daemon + 0o600 perms + SIGTERM shutdown via select (mora run & mora build)
    let daemon_mr = dir.file("unix_daemon.mr");
    let daemon_bin = dir.file("unix_daemon_bin");
    let sock_path = dir.file("daemon.sock");
    let sock_str = sock_path
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    let daemon_code = format!(
        r#"
fn serve_client(conn: UnixStream) {{
    while true {{
        select {{
            conn.read_line() => line_opt {{
                match line_opt {{
                    Some(line) => {{
                        conn.write_line("UPPER:" + str.upper(line))
                    }}
                    None => {{ break }}
                }}
            }}
            timeout(2000) => {{ break }}
        }}
    }}
    conn.close()
}}

fn main() {{
    let sigs: chan[str] = os.signal_chan(["SIGTERM", "SIGINT"])
    let srv: UnixListener = unix.listen("{s}", 0o600)
    print("READY:" + str(os.pid()))
    var stop_sig = ""
    while stop_sig == "" {{
        select {{
            srv.accept() => acc {{
                match acc {{
                    Some(conn) => {{ serve_client(conn) }}
                    None => {{ break }}
                }}
            }}
            sigs.recv() => sig_opt {{
                match sig_opt {{
                    Some(sig) => {{ stop_sig = sig }}
                    None => {{ break }}
                }}
            }}
        }}
    }}
    srv.close()
    sigs.close()
    print("SHUTDOWN:" + stop_sig)
}}
"#,
        s = sock_str
    );
    fs::write(&daemon_mr, daemon_code).unwrap();

    let bld_daemon = Command::new(mora_bin())
        .arg("build")
        .arg(&daemon_mr)
        .arg("-o")
        .arg(&daemon_bin)
        .output()
        .unwrap();
    assert!(
        bld_daemon.status.success(),
        "daemon build failed: {}",
        String::from_utf8_lossy(&bld_daemon.stderr)
    );

    for (label, use_bundled) in [("mora_run", false), ("bundled_bin", true)] {
        let _ = fs::remove_file(&sock_path);
        let mut child = if use_bundled {
            Command::new(&daemon_bin)
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap()
        } else {
            Command::new(mora_bin())
                .arg("run")
                .arg(&daemon_mr)
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap()
        };

        let mut stdout_reader = BufReader::new(child.stdout.take().unwrap());
        let mut ready_line = String::new();
        stdout_reader.read_line(&mut ready_line).unwrap();
        assert!(
            ready_line.starts_with("READY:"),
            "{}: expected READY line, got {:?}",
            label,
            ready_line
        );
        let pid_str = ready_line.trim().trim_start_matches("READY:").to_string();

        // Socket permissions must be 0o600
        let sock_mode = fs::metadata(&sock_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(sock_mode, 0o600, "{}: expected socket mode 0o600", label);

        // Talk to the Mora daemon over a real OS Unix socket
        {
            let mut client = StdUnixStream::connect(&sock_path).unwrap();
            client.write_all(b"hello\nmora\n").unwrap();
            client.flush().unwrap();
            let mut reader = BufReader::new(client.try_clone().unwrap());
            let mut l1 = String::new();
            let mut l2 = String::new();
            reader.read_line(&mut l1).unwrap();
            reader.read_line(&mut l2).unwrap();
            assert_eq!(l1, "UPPER:HELLO\n");
            assert_eq!(l2, "UPPER:MORA\n");
        }

        // Send SIGTERM and verify graceful shutdown + socket unlink
        let kill_st = Command::new("kill")
            .args(["-TERM", &pid_str])
            .status()
            .unwrap();
        assert!(kill_st.success());

        let mut shutdown_line = String::new();
        stdout_reader.read_line(&mut shutdown_line).unwrap();
        assert_eq!(shutdown_line, "SHUTDOWN:SIGTERM\n", "{}: bad shutdown", label);

        let exit_st = child.wait().unwrap();
        assert!(exit_st.success(), "{}: daemon exited non-zero", label);
        assert!(
            !sock_path.exists(),
            "{}: socket file should be unlinked on close",
            label
        );
    }

    // 3. E0501 gating on --vm and --native for unix.listen / os.signal_chan
    let vm_out = Command::new(mora_bin())
        .args(["run", "--vm"])
        .arg(&daemon_mr)
        .output()
        .unwrap();
    assert!(!vm_out.status.success());
    assert!(
        String::from_utf8_lossy(&vm_out.stderr).contains("E0501"),
        "expected E0501 on --vm, got: {}",
        String::from_utf8_lossy(&vm_out.stderr)
    );

    let nat_daemon = dir.file("unix_daemon_native");
    let nat_out = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&daemon_mr)
        .arg("-o")
        .arg(&nat_daemon)
        .output()
        .unwrap();
    assert!(!nat_out.status.success());
    assert!(
        String::from_utf8_lossy(&nat_out.stderr).contains("E0501"),
        "expected E0501 on --native, got: {}",
        String::from_utf8_lossy(&nat_out.stderr)
    );
}

#[test]
fn p26_phase4_http_request_and_generic_sse() {
    let dir = TempDirGuard::new("p26_http_req_sse");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio test rt");

    // 1. E2E client + SSE mock TCP server (127.0.0.1:0)
    let std_listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind mock http server");
    let srv_addr = std_listener.local_addr().unwrap();
    let stop_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop_flag);

    let srv_thread = std::thread::spawn(move || {
        rt.block_on(async move {
            std_listener.set_nonblocking(true).unwrap();
            let listener = TcpListener::from_std(std_listener).unwrap();
            while !stop_srv.load(Ordering::Relaxed) {
                let accepted = tokio::select! {
                    res = listener.accept() => res,
                    _ = tokio::time::sleep(Duration::from_millis(20)) => continue,
                };
                let Ok((mut s, _)) = accepted else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 2048];
                    let header_end = loop {
                        let n = s.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break pos;
                        }
                    };
                    let head_str = String::from_utf8_lossy(&buf[..header_end]).into_owned();
                    let mut lines = head_str.split("\r\n");
                    let req_line = lines.next().unwrap_or("");
                    let mut parts = req_line.split_whitespace();
                    let method = parts.next().unwrap_or("");
                    let path = parts.next().unwrap_or("");
                    let mut content_len = 0usize;
                    let mut got_auth = String::new();
                    let mut got_stream_key = String::new();
                    for line in lines {
                        if let Some((k, v)) = line.split_once(':') {
                            let kt = k.trim();
                            let vt = v.trim();
                            if kt.eq_ignore_ascii_case("content-length") {
                                content_len = vt.parse().unwrap_or(0);
                            } else if kt.eq_ignore_ascii_case("authorization") {
                                got_auth = vt.to_string();
                            } else if kt.eq_ignore_ascii_case("x-stream-key") {
                                got_stream_key = vt.to_string();
                            }
                        }
                    }
                    let body_start = header_end + 4;
                    while buf.len() < body_start + content_len {
                        let n = s.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                    }
                    let req_body =
                        String::from_utf8_lossy(&buf[body_start..body_start + content_len])
                            .into_owned();

                    match (method, path) {
                        (_, "/echo") => {
                            let resp = format!(
                                "HTTP/1.1 201 Created\r\nContent-Type: text/plain\r\nX-Echo-Method: {}\r\nX-Got-Auth: {}\r\nX-Multi: first\r\nX-Multi: second\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                method,
                                got_auth,
                                req_body.len(),
                                req_body
                            );
                            let _ = s.write_all(resp.as_bytes()).await;
                        }
                        ("GET", "/status404") => {
                            let _ = s.write_all(
                                b"HTTP/1.1 404 Not Found\r\nContent-Type: text/plain\r\nX-Err: missing\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found",
                            ).await;
                        }
                        ("GET", "/redirect") => {
                            let _ = s.write_all(
                                b"HTTP/1.1 302 Found\r\nLocation: /target\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            ).await;
                        }
                        ("GET", "/slow") => {
                            tokio::time::sleep(Duration::from_millis(300)).await;
                            let _ = s.write_all(
                                b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                            ).await;
                        }
                        ("POST", "/sse") => {
                            assert_eq!(got_stream_key, "stream-secret");
                            assert_eq!(req_body, "{\"stream\":true}");
                            let _ = s.write_all(
                                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
                            ).await;
                            let c1 = b": ping comment\n\nid: 1\nevent: token\ndata: lineA\ndata: lineB\n\n";
                            let c2 = b"retry: 1500\ndata: final\n\n";
                            for c in [c1.as_slice(), c2.as_slice()] {
                                let hdr = format!("{:X}\r\n", c.len());
                                let _ = s.write_all(hdr.as_bytes()).await;
                                let _ = s.write_all(c).await;
                                let _ = s.write_all(b"\r\n").await;
                                let _ = s.flush().await;
                                tokio::time::sleep(Duration::from_millis(10)).await;
                            }
                            let _ = s.write_all(b"0\r\n\r\n").await;
                        }
                        ("GET", "/sse-infinite") => {
                            let _ = s.write_all(
                                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: tick0\n\n",
                            ).await;
                            let _ = s.flush().await;
                            for i in 1..10 {
                                tokio::time::sleep(Duration::from_millis(120)).await;
                                let msg = format!("data: tick{}\n\n", i);
                                if s.write_all(msg.as_bytes()).await.is_err() {
                                    break;
                                }
                                let _ = s.flush().await;
                            }
                        }
                        _ => {
                            let _ = s.write_all(
                                b"HTTP/1.1 400 Bad Request\r\nContent-Length: 3\r\nConnection: close\r\n\r\nbad",
                            ).await;
                        }
                    }
                    let _ = s.flush().await;
                });
            }
        });
    });

    // 2. Test Mora client script covering http.request, Response headers, http.sse, and timeout/close
    let client_mr = dir.file("http_client_sse.mr");
    let client_src = format!(
        r#"
fn main() {{
    let base = "http://{addr}"

    let r1 = http.request("PUT", base + "/echo", {{"Authorization": "Bearer tok-42"}}, "payload-1", 2000)
    assert_eq(r1.status, 201)
    assert_eq(r1.body, "payload-1")
    assert_eq(r1.header("x-echo-method"), "PUT")
    assert_eq(r1.header("X-Got-Auth"), "Bearer tok-42")
    assert_eq(r1.headers["x-multi"], "first, second")

    let r404 = http.request("GET", base + "/status404")
    assert_eq(r404.status, 404)
    assert_eq(r404.body, "not found")
    assert_eq(r404.header("X-Err"), "missing")

    let r302 = http.request("GET", base + "/redirect")
    assert_eq(r302.status, 302)
    assert_eq(r302.header("location"), "/target")

    try {{
        let _slow = http.request("GET", base + "/slow", {{}}, "", 50)
        assert(false, "expected timeout")
    }} catch e {{
        assert_eq(e.kind, "http")
    }}

    let evs = http.sse(base + "/sse", {{"X-Stream-Key": "stream-secret"}}, "{{\"stream\":true}}", "POST")
    let e1 = evs.recv().unwrap_or({{}})
    assert_eq(e1["id"], "1")
    assert_eq(e1["event"], "token")
    assert_eq(e1["data"], "lineA\nlineB")
    let e2 = evs.recv().unwrap_or({{}})
    assert_eq(e2["id"], "1")
    assert_eq(e2["event"], "message")
    assert_eq(e2["data"], "final")
    assert_eq(e2["retry"], "1500")
    assert(evs.recv().is_none())

    let inf = http.sse(base + "/sse-infinite")
    let first_tick = select {{
        let msg = inf.recv() => msg.unwrap_or({{"data": "NONE"}})["data"]
        timeout(1500) => "TIMEOUT"
    }}
    assert_eq(first_tick, "tick0")
    inf.close()
    assert(inf.recv().is_none())

    let local_resp = http.response(202, "text/plain", "ok", {{"X-From-Server": "mora"}})
    assert_eq(local_resp.header("x-from-server"), "mora")
    print("P26_CLIENT_SSE_OK")
}}
"#,
        addr = srv_addr
    );
    fs::write(&client_mr, &client_src).unwrap();

    // Run under mora run AND built standalone V2 binary
    let run_out = Command::new(mora_bin())
        .args(["run"])
        .arg(&client_mr)
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "mora run failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run_out.stdout).trim(),
        "P26_CLIENT_SSE_OK"
    );

    let bin_path = dir.file("p26_client_bin");
    let build_out = Command::new(mora_bin())
        .args(["build"])
        .arg(&client_mr)
        .arg("-o")
        .arg(&bin_path)
        .output()
        .unwrap();
    assert!(
        build_out.status.success(),
        "mora build failed: {}",
        String::from_utf8_lossy(&build_out.stderr)
    );
    let exec_out = Command::new(&bin_path).output().unwrap();
    assert!(
        exec_out.status.success(),
        "built binary failed: {}",
        String::from_utf8_lossy(&exec_out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&exec_out.stdout).trim(),
        "P26_CLIENT_SSE_OK"
    );

    stop_flag.store(true, Ordering::Relaxed);
    srv_thread.join().unwrap();

    // 3. E2E http.serve custom headers (4th arg of http.response + req.headers)
    let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let serve_addr = probe.local_addr().unwrap();
    drop(probe);

    let srv_mr = dir.file("http_srv_headers.mr");
    let ready_file = dir.file("srv_ready.txt");
    fs::write(
        &srv_mr,
        format!(
            r#"
fn handle(req: Request) -> Response {{
    let hdrs = req.headers
    let client_hdr = hdrs["x-client"]
    return http.response(202, "text/plain", client_hdr, {{"X-From-Server": "mora"}})
}}

fn main() {{
    fs.write("{ready}", "READY")
    http.serve("{addr}", handle)
}}
"#,
            ready = ready_file.display(),
            addr = serve_addr
        ),
    )
    .unwrap();

    let mut srv_child = Command::new(mora_bin())
        .args(["run"])
        .arg(&srv_mr)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready_file.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(ready_file.exists(), "http.serve ready file missing");

    // Wait briefly until TCP listener accepts
    let mut tcp = None;
    while Instant::now() < deadline {
        if let Ok(conn) = std::net::TcpStream::connect(serve_addr) {
            tcp = Some(conn);
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut tcp = tcp.expect("connect to mora http.serve");
    tcp.write_all(
        b"GET /check HTTP/1.1\r\nHost: localhost\r\nX-Client: header-roundtrip\r\nConnection: close\r\n\r\n",
    )
    .unwrap();
    tcp.flush().unwrap();
    let mut raw_resp = String::new();
    tcp.read_to_string(&mut raw_resp).unwrap();
    let _ = srv_child.kill();
    let _ = srv_child.wait();

    assert!(raw_resp.starts_with("HTTP/1.1 202 Status\r\n"), "{}", raw_resp);
    assert!(raw_resp.contains("x-from-server: mora\r\n"), "{}", raw_resp);
    assert!(raw_resp.ends_with("header-roundtrip"), "{}", raw_resp);

    // 4. E0501 gating on --vm and --native
    let vm_out = Command::new(mora_bin())
        .args(["run", "--vm"])
        .arg(&client_mr)
        .output()
        .unwrap();
    assert!(!vm_out.status.success());
    assert!(
        String::from_utf8_lossy(&vm_out.stderr).contains("E0501"),
        "expected E0501 on --vm, got: {}",
        String::from_utf8_lossy(&vm_out.stderr)
    );

    let nat_bin = dir.file("p26_native");
    let nat_out = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&client_mr)
        .arg("-o")
        .arg(&nat_bin)
        .output()
        .unwrap();
    assert!(!nat_out.status.success());
    assert!(
        String::from_utf8_lossy(&nat_out.stderr).contains("E0501"),
        "expected E0501 on --native, got: {}",
        String::from_utf8_lossy(&nat_out.stderr)
    );
}

#[test]
fn p27_phase4_llm_chat_tools_and_toml_parse() {
    let dir = TempDirGuard::new("p27_llm_chat_toml");
    let std_listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind mock openai chat");
    let srv_addr = std_listener.local_addr().unwrap();
    let stop_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop_flag);

    let srv_thread = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio rt");
        rt.block_on(async move {
            std_listener.set_nonblocking(true).unwrap();
            let listener = TcpListener::from_std(std_listener).unwrap();
            let turn_ctr = Arc::new(AtomicUsize::new(0));
            while !stop_srv.load(Ordering::Relaxed) {
                let accepted = tokio::select! {
                    res = listener.accept() => res,
                    _ = tokio::time::sleep(Duration::from_millis(20)) => continue,
                };
                let Ok((mut s, _)) = accepted else {
                    break;
                };
                let turn = turn_ctr.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let header_end = loop {
                        let n = s.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break pos;
                        }
                    };
                    let head_str = String::from_utf8_lossy(&buf[..header_end]).into_owned();
                    let mut cl = 0usize;
                    let mut auth_seen = String::new();
                    for line in head_str.split("\r\n") {
                        if let Some((k, v)) = line.split_once(':') {
                            if k.trim().eq_ignore_ascii_case("content-length") {
                                cl = v.trim().parse().unwrap_or(0);
                            } else if k.trim().eq_ignore_ascii_case("authorization") {
                                auth_seen = v.trim().to_string();
                            }
                        }
                    }
                    let body_start = header_end + 4;
                    while buf.len() < body_start + cl {
                        let n = s.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                    }
                    assert_eq!(auth_seen, "Bearer sk-p27-chat-secret");
                    let req_body: Value =
                        serde_json::from_slice(&buf[body_start..body_start + cl]).unwrap();
                    assert_eq!(req_body["model"], "mora-reasoner");
                    assert!((req_body["temperature"].as_f64().unwrap() - 0.1).abs() < 1e-6);
                    assert_eq!(req_body["max_tokens"], 512);
                    assert_eq!(req_body["tools"][0]["function"]["name"], "calc_sum");
                    assert_eq!(
                        req_body["tools"][0]["function"]["parameters"]["required"],
                        json!(["x", "y"])
                    );

                    // Even turn = turn 0 for (run, build); odd turn = turn 1
                    let resp_body = if turn.is_multiple_of(2) {
                        assert_eq!(req_body["messages"].as_array().unwrap().len(), 2);
                        json!({
                            "model": "mora-reasoner",
                            "choices": [{
                                "index": 0,
                                "finish_reason": "tool_calls",
                                "message": {
                                    "role": "assistant",
                                    "content": null,
                                    "tool_calls": [{
                                        "id": "call_sum_1",
                                        "type": "function",
                                        "function": {
                                            "name": "calc_sum",
                                            "arguments": "{\"x\":12,\"y\":30}"
                                        }
                                    }]
                                }
                            }],
                            "usage": { "prompt_tokens": 25, "completion_tokens": 11, "total_tokens": 36 }
                        })
                    } else {
                        let msgs = req_body["messages"].as_array().unwrap();
                        assert_eq!(msgs.len(), 4);
                        assert!(msgs[2]["finish_reason"].is_null());
                        assert_eq!(msgs[2]["tool_calls"][0]["id"], "call_sum_1");
                        assert_eq!(msgs[3]["role"], "tool");
                        assert_eq!(msgs[3]["tool_call_id"], "call_sum_1");
                        assert_eq!(msgs[3]["content"], "42");
                        json!({
                            "model": "mora-reasoner",
                            "choices": [{
                                "index": 0,
                                "finish_reason": "stop",
                                "message": {
                                    "role": "assistant",
                                    "content": "Hasilnya adalah 42."
                                }
                            }],
                            "usage": { "prompt_tokens": 45, "completion_tokens": 7, "total_tokens": 52 }
                        })
                    };
                    let body_s = serde_json::to_string(&resp_body).unwrap();
                    let wire = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body_s.len(),
                        body_s
                    );
                    let _ = s.write_all(wire.as_bytes()).await;
                    let _ = s.flush().await;
                });
            }
        });
    });

    let toml_path = dir.file("app.toml");
    let toml_content = r#"title = "agent-daemon"
notes = '''
baris satu
baris dua'''

[meta]
env = "staging"
retries = 3

[[servers]]
host = "127.0.0.1"
port = 7070

[[servers]]
host = "localhost"
"#;
    fs::write(&toml_path, toml_content).unwrap();
    let toml_path_escaped = toml_path
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");

    let mr_path = dir.file("chat_toml_e2e.mr");
    let mr_src = format!(
        r#"
schema ServerSpec {{
    host: str,
    port: Option[i64],
}}

schema InlineMeta {{
    env: str,
    retries: i64,
}}

schema AppConfig {{
    title: str,
    notes: str,
    meta: InlineMeta,
    servers: list[ServerSpec],
}}

schema SumArgs {{
    x: i64,
    y: i64,
}}

schema ToolFn {{
    name: str,
    arguments: str,
}}

schema ToolCall {{
    id: str,
    function: ToolFn,
}}

fn main() {{
    let raw_toml = fs.read("{toml_path}")
    let cfg = toml.parse(raw_toml, AppConfig)
    assert_eq(cfg.title, "agent-daemon")
    assert(str.contains(cfg.notes, "baris satu"))
    assert_eq(cfg.meta.env, "staging")
    assert_eq(cfg.meta.retries, 3)
    assert_eq(cfg.servers.len(), 2)
    assert_eq(cfg.servers[0].port.unwrap_or(0), 7070)
    assert(cfg.servers[1].port.is_none())

    try {{
        let _bad = toml.parse("key = \"unclosed", AppConfig)
        assert(false, "expected toml syntax error")
    }} catch e {{
        assert_eq(e.kind, "toml")
    }}

    var msgs = [
        {{"role": "system", "content": "Hitung dengan tool calc_sum."}},
        {{"role": "user", "content": "Berapa 12 + 30?"}}
    ]
    let tools = [
        {{"name": "calc_sum", "description": "Menjumlahkan x dan y", "schema": "SumArgs"}}
    ]
    let opts = {{"model": "mora-reasoner", "temperature": "0.1", "max_tokens": "512", "tool_choice": "auto"}}

    let r1 = llm.chat(msgs, tools, opts)
    assert_eq(r1["finish_reason"], "tool_calls")
    assert_eq(r1["total_tokens"], "36")
    let calls = json.parse(r1["tool_calls"], list[ToolCall])
    assert_eq(calls.len(), 1)
    assert_eq(calls[0].function.name, "calc_sum")
    let parsed_args = json.parse(calls[0].function.arguments, SumArgs)
    let sum_val = parsed_args.x + parsed_args.y

    msgs.push(r1)
    msgs.push({{"role": "tool", "tool_call_id": calls[0].id, "content": str(sum_val)}})

    let r2 = llm.chat(msgs, tools, opts)
    assert_eq(r2["finish_reason"], "stop")
    assert_eq(r2["content"], "Hasilnya adalah 42.")
    assert_eq(r2["total_tokens"], "52")
    assert_eq(r2["model"], "mora-reasoner")
    print("P27_CHAT_TOML_OK")
}}
"#,
        toml_path = toml_path_escaped
    );
    fs::write(&mr_path, mr_src).unwrap();

    let base_url = format!("http://{}/v1", srv_addr);
    let run_out = Command::new(mora_bin())
        .args(["run"])
        .arg(&mr_path)
        .env("MORA_LLM_BASE_URL", &base_url)
        .env("MORA_LLM_API_KEY", "sk-p27-chat-secret")
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "mora run p27 failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run_out.stdout).trim(),
        "P27_CHAT_TOML_OK"
    );

    let bin_path = dir.file("p27_bin");
    let build_out = Command::new(mora_bin())
        .args(["build"])
        .arg(&mr_path)
        .arg("-o")
        .arg(&bin_path)
        .output()
        .unwrap();
    assert!(
        build_out.status.success(),
        "mora build p27 failed: {}",
        String::from_utf8_lossy(&build_out.stderr)
    );
    let exec_out = Command::new(&bin_path)
        .env("MORA_LLM_BASE_URL", &base_url)
        .env("MORA_LLM_API_KEY", "sk-p27-chat-secret")
        .output()
        .unwrap();
    assert!(
        exec_out.status.success(),
        "p27 built binary failed: {}",
        String::from_utf8_lossy(&exec_out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&exec_out.stdout).trim(),
        "P27_CHAT_TOML_OK"
    );

    stop_flag.store(true, Ordering::Relaxed);
    srv_thread.join().unwrap();

    // E0501 gating on --vm and --native
    let vm_out = Command::new(mora_bin())
        .args(["run", "--vm"])
        .arg(&mr_path)
        .output()
        .unwrap();
    assert!(!vm_out.status.success());
    assert!(
        String::from_utf8_lossy(&vm_out.stderr).contains("E0501"),
        "expected E0501 on --vm, got: {}",
        String::from_utf8_lossy(&vm_out.stderr)
    );

    let nat_bin = dir.file("p27_native");
    let nat_out = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&mr_path)
        .arg("-o")
        .arg(&nat_bin)
        .output()
        .unwrap();
    assert!(!nat_out.status.success());
    assert!(
        String::from_utf8_lossy(&nat_out.stderr).contains("E0501"),
        "expected E0501 on --native, got: {}",
        String::from_utf8_lossy(&nat_out.stderr)
    );
}

#[test]
fn p28_phase4_pkg_registry_publish_and_install() {
    use std::collections::HashMap;
    use std::sync::Mutex;

    let dir = TempDirGuard::new("p28_pkg_registry");
    let std_listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind mock pkg registry");
    let reg_addr = std_listener.local_addr().unwrap();
    let reg_url = format!("http://{}", reg_addr);
    let stop_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop_flag);
    let store: Arc<Mutex<HashMap<(String, String), String>>> = Arc::new(Mutex::new(HashMap::new()));
    let store_srv = Arc::clone(&store);

    let srv_thread = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio rt");
        rt.block_on(async move {
            std_listener.set_nonblocking(true).unwrap();
            let listener = TcpListener::from_std(std_listener).unwrap();
            while !stop_srv.load(Ordering::Relaxed) {
                let accepted = tokio::select! {
                    res = listener.accept() => res,
                    _ = tokio::time::sleep(Duration::from_millis(15)) => continue,
                };
                let Ok((mut s, _)) = accepted else {
                    break;
                };
                let store_conn = Arc::clone(&store_srv);
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let header_end = loop {
                        let n = s.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break pos;
                        }
                    };
                    let head_str = String::from_utf8_lossy(&buf[..header_end]).into_owned();
                    let mut lines = head_str.split("\r\n");
                    let req_line = lines.next().unwrap_or("");
                    let mut parts = req_line.split_whitespace();
                    let method = parts.next().unwrap_or("");
                    let path = parts.next().unwrap_or("");
                    let mut cl = 0usize;
                    let mut auth = String::new();
                    for line in lines {
                        if let Some((k, v)) = line.split_once(':') {
                            if k.trim().eq_ignore_ascii_case("content-length") {
                                cl = v.trim().parse().unwrap_or(0);
                            } else if k.trim().eq_ignore_ascii_case("authorization") {
                                auth = v.trim().to_string();
                            }
                        }
                    }
                    let body_start = header_end + 4;
                    while buf.len() < body_start + cl {
                        let n = s.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                    }
                    let body_str =
                        String::from_utf8_lossy(&buf[body_start..body_start + cl]).into_owned();

                    let segs: Vec<&str> = path.trim_start_matches('/').split('/').collect();
                    if segs.len() == 4 && segs[0] == "v1" && segs[1] == "packages" {
                        let key = (segs[2].to_string(), segs[3].to_string());
                        if method == "PUT" {
                            if auth != "Bearer tok-pub-1" {
                                let _ = s
                                    .write_all(
                                        b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 12\r\nConnection: close\r\n\r\nunauthorized",
                                    )
                                    .await;
                            } else {
                                store_conn.lock().unwrap().insert(key, body_str);
                                let _ = s
                                    .write_all(
                                        b"HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: 15\r\nConnection: close\r\n\r\n{\"status\":\"ok\"}",
                                    )
                                    .await;
                            }
                        } else if method == "GET" {
                            let found = store_conn.lock().unwrap().get(&key).cloned();
                            if let Some(payload) = found {
                                let hdr = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    payload.len()
                                );
                                let _ = s.write_all(hdr.as_bytes()).await;
                                let _ = s.write_all(payload.as_bytes()).await;
                            } else {
                                let _ = s
                                    .write_all(
                                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found",
                                    )
                                    .await;
                            }
                        }
                    }
                    let _ = s.flush().await;
                });
            }
        });
    });

    // 1. Create publishable library package `vecmath`
    let lib_dir = dir.file("vecmath");
    fs::create_dir_all(lib_dir.join("src")).unwrap();
    fs::write(
        lib_dir.join("mora.toml"),
        "[package]\nname = \"vecmath\"\nversion = \"0.1.0\"\nentry = \"src/lib.mr\"\ndescription = \"Vector math\"\n\n[dependencies]\n",
    )
    .unwrap();
    fs::write(
        lib_dir.join("src/lib.mr"),
        "fn dot2(a: i64, b: i64, c: i64, d: i64) -> i64 {\n    return a * c + b * d\n}\n",
    )
    .unwrap();
    fs::write(
        lib_dir.join("src/extra.mr"),
        "fn sq(x: i64) -> i64 {\n    return x * x\n}\n",
    )
    .unwrap();

    let lib_manifest = lib_dir.join("mora.toml");
    let dry_out = Command::new(mora_bin())
        .args(["publish", "--dry-run", "--json", "--manifest"])
        .arg(&lib_manifest)
        .output()
        .unwrap();
    assert!(
        dry_out.status.success(),
        "dry-run publish failed: {}",
        String::from_utf8_lossy(&dry_out.stderr)
    );
    let dry_json: Value = serde_json::from_slice(&dry_out.stdout).unwrap();
    assert_eq!(dry_json["dry_run"], true);
    assert_eq!(dry_json["name"], "vecmath");
    assert_eq!(dry_json["version"], "0.1.0");
    assert_eq!(dry_json["files"], 3);
    let expected_sha = dry_json["sha256"].as_str().unwrap().to_string();

    let pub_out = Command::new(mora_bin())
        .args(["pkg", "publish", "--json", "--registry"])
        .arg(&reg_url)
        .args(["--token", "tok-pub-1", "--manifest"])
        .arg(&lib_manifest)
        .output()
        .unwrap();
    assert!(
        pub_out.status.success(),
        "publish failed: {}",
        String::from_utf8_lossy(&pub_out.stderr)
    );
    let pub_json: Value = serde_json::from_slice(&pub_out.stdout).unwrap();
    assert_eq!(pub_json["dry_run"], false);
    assert_eq!(pub_json["sha256"], expected_sha);

    // 2. Consumer project adds registry dep, locks, checks, runs, bundles, and compiles native C99
    let app_dir = dir.file("consumer");
    let cache_dir = dir.file("pkg_cache");
    fs::create_dir_all(app_dir.join("src")).unwrap();
    let app_manifest = app_dir.join("mora.toml");
    fs::write(
        &app_manifest,
        "[package]\nname = \"consumer\"\nversion = \"0.1.0\"\nentry = \"src/main.mr\"\n\n[dependencies]\n",
    )
    .unwrap();
    let app_main = app_dir.join("src/main.mr");
    fs::write(
        &app_main,
        r#"
import "vecmath"
import "vecmath/extra"

fn main() {
    let d = dot2(3, 4, 5, 6)
    let s = sq(7)
    if d != 39 || s != 49 {
        print("BAD")
    } else {
        print("REG_PKG_OK:" + str(d + s))
    }
}
"#,
    )
    .unwrap();

    let add_out = Command::new(mora_bin())
        .args(["pkg", "add", "vecmath", "--version", "0.1.0", "--registry"])
        .arg(&reg_url)
        .args(["--manifest"])
        .arg(&app_manifest)
        .arg("--json")
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(
        add_out.status.success(),
        "pkg add failed: {}",
        String::from_utf8_lossy(&add_out.stderr)
    );

    let lock_out = Command::new(mora_bin())
        .args(["pkg", "lock", "--manifest"])
        .arg(&app_manifest)
        .arg("--json")
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(
        lock_out.status.success(),
        "pkg lock failed: {}",
        String::from_utf8_lossy(&lock_out.stderr)
    );
    let lock_json: Value = serde_json::from_slice(&lock_out.stdout).unwrap();
    assert_eq!(lock_json["packages"][0]["source"], "registry");
    assert_eq!(lock_json["packages"][0]["version"], "0.1.0");
    assert_eq!(lock_json["packages"][0]["sha256"], expected_sha);

    let list_out = Command::new(mora_bin())
        .args(["pkg", "list", "--manifest"])
        .arg(&app_manifest)
        .arg("--json")
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(list_out.status.success());
    let list_json: Value = serde_json::from_slice(&list_out.stdout).unwrap();
    assert_eq!(list_json["dependencies"][0]["source"], "registry");

    let chk_out = Command::new(mora_bin())
        .args(["pkg", "check", "--manifest"])
        .arg(&app_manifest)
        .arg("--json")
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(
        chk_out.status.success(),
        "pkg check failed: {}",
        String::from_utf8_lossy(&chk_out.stderr)
    );

    // Stop mock registry server to prove offline cache execution works cleanly across run, build, and --native
    stop_flag.store(true, Ordering::Relaxed);
    srv_thread.join().unwrap();

    let run_out = Command::new(mora_bin())
        .args(["run"])
        .arg(&app_main)
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "offline mora run failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run_out.stdout).trim(), "REG_PKG_OK:88");

    let bundle_bin = dir.file("p28_bundle_bin");
    let build_out = Command::new(mora_bin())
        .args(["build"])
        .arg(&app_main)
        .arg("-o")
        .arg(&bundle_bin)
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(
        build_out.status.success(),
        "mora build failed: {}",
        String::from_utf8_lossy(&build_out.stderr)
    );
    let exec_bundle = Command::new(&bundle_bin).output().unwrap();
    assert!(exec_bundle.status.success());
    assert_eq!(
        String::from_utf8_lossy(&exec_bundle.stdout).trim(),
        "REG_PKG_OK:88"
    );

    let nat_bin = dir.file("p28_native_bin");
    let nat_out = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&app_main)
        .arg("-o")
        .arg(&nat_bin)
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(
        nat_out.status.success(),
        "mora build --native failed: {}",
        String::from_utf8_lossy(&nat_out.stderr)
    );
    let exec_nat = Command::new(&nat_bin).output().unwrap();
    assert!(exec_nat.status.success());
    assert_eq!(
        String::from_utf8_lossy(&exec_nat.stdout).trim(),
        "REG_PKG_OK:88"
    );
}

#[test]
fn p29_mora_registry_server_e2e() {
    struct ChildGuard(Child);
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn http_get_sync_with_accept(addr: &str, path: &str, accept: &str) -> Result<(u16, String), String> {
        let mut stream = std::net::TcpStream::connect(addr).map_err(|e| e.to_string())?;
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .map_err(|e| e.to_string())?;
        let req = format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\nAccept: {}\r\nConnection: close\r\n\r\n",
            path, addr, accept
        );
        stream.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
        let mut raw = String::new();
        stream.read_to_string(&mut raw).map_err(|e| e.to_string())?;
        let Some((head, body)) = raw.split_once("\r\n\r\n") else {
            return Err(format!("malformed HTTP response: {}", raw));
        };
        let status = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse::<u16>().ok())
            .ok_or_else(|| format!("missing HTTP status line: {}", head))?;
        Ok((status, body.to_string()))
    }

    fn http_get_sync(addr: &str, path: &str) -> Result<(u16, String), String> {
        http_get_sync_with_accept(addr, path, "application/json")
    }

    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let reg_entry = root.join("registry/src/main.mr");
    let reg_test = root.join("registry/tests/registry_test.mr");

    // 1. Check & run registry's own Mora unit test suite
    let chk_reg = Command::new(mora_bin())
        .args(["check"])
        .arg(&reg_entry)
        .output()
        .unwrap();
    assert!(
        chk_reg.status.success(),
        "mora check registry/src/main.mr failed: {}",
        String::from_utf8_lossy(&chk_reg.stderr)
    );

    let test_reg = Command::new(mora_bin())
        .args(["test"])
        .arg(&reg_test)
        .output()
        .unwrap();
    assert!(
        test_reg.status.success(),
        "mora test registry/tests/registry_test.mr failed: {}",
        String::from_utf8_lossy(&test_reg.stderr)
    );

    // 2. Bundle registry server into standalone binary & launch on ephemeral loopback port
    let dir = TempDirGuard::new("p29_mora_registry_e2e");
    let reg_bin = dir.file("mora-registry");
    let build_reg = Command::new(mora_bin())
        .args(["build"])
        .arg(&reg_entry)
        .arg("-o")
        .arg(&reg_bin)
        .output()
        .unwrap();
    assert!(
        build_reg.status.success(),
        "mora build registry/src/main.mr failed: {}",
        String::from_utf8_lossy(&build_reg.stderr)
    );

    let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let bind_addr = probe.local_addr().unwrap().to_string();
    drop(probe);

    let db_path = dir.file("registry.db");
    let token = "e2e-reg-secret";
    let child = Command::new(&reg_bin)
        .env("MORA_REGISTRY_ADDR", &bind_addr)
        .env("MORA_REGISTRY_DB", &db_path)
        .env("MORA_REGISTRY_TOKEN", token)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mora-registry");
    let _srv = ChildGuard(child);

    let mut healthy = false;
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if let Ok((200, body)) = http_get_sync(&bind_addr, "/health") {
            let v: Value = serde_json::from_str(&body).unwrap();
            assert_eq!(v["ok"], true);
            assert_eq!(v["service"], "mora-registry");
            assert_eq!(v["protocol"], "mora-pkg-v1");
            healthy = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(healthy, "mora-registry failed to pass /health within timeout");

    let reg_url = format!("http://{}", bind_addr);

    // 3. Create sample library package containing multi-byte UTF-8 comment to prove SHA-256 parity
    let lib_dir = dir.file("reg_math");
    fs::create_dir_all(lib_dir.join("src")).unwrap();
    let lib_manifest = lib_dir.join("mora.toml");
    fs::write(
        &lib_manifest,
        "[package]\nname = \"reg_math\"\nversion = \"0.1.0\"\nentry = \"src/lib.mr\"\ndescription = \"Registry E2E math helper\"\n",
    )
    .unwrap();
    fs::write(
        lib_dir.join("src/lib.mr"),
        "// Halo dunia: μ = 3.14\nfn triple(x: i64) -> i64 {\n    return x * 3\n}\n",
    )
    .unwrap();

    // 4. Unauthorized publish must fail (401)
    let bad_pub = Command::new(mora_bin())
        .args(["publish", "--manifest"])
        .arg(&lib_manifest)
        .args(["--registry", &reg_url, "--token", "wrong-token"])
        .output()
        .unwrap();
    assert!(!bad_pub.status.success(), "wrong token should be rejected");
    let bad_err = String::from_utf8_lossy(&bad_pub.stderr);
    assert!(bad_err.contains("401"), "expected HTTP 401, got: {}", bad_err);

    // 5. Authorized publish succeeds (201) and re-publish returns 409 Conflict
    let ok_pub = Command::new(mora_bin())
        .args(["publish", "--manifest"])
        .arg(&lib_manifest)
        .args(["--registry", &reg_url, "--token", token, "--json"])
        .output()
        .unwrap();
    assert!(
        ok_pub.status.success(),
        "publish failed: stderr={} stdout={}",
        String::from_utf8_lossy(&ok_pub.stderr),
        String::from_utf8_lossy(&ok_pub.stdout)
    );
    let pub_json: Value = serde_json::from_slice(&ok_pub.stdout).unwrap();
    let expected_sha = pub_json["sha256"].as_str().unwrap().to_string();

    let dup_pub = Command::new(mora_bin())
        .args(["publish", "--manifest"])
        .arg(&lib_manifest)
        .args(["--registry", &reg_url, "--token", token])
        .output()
        .unwrap();
    assert!(!dup_pub.status.success(), "duplicate publish should fail");
    let dup_err = String::from_utf8_lossy(&dup_pub.stderr);
    assert!(dup_err.contains("409"), "expected HTTP 409, got: {}", dup_err);

    // 6. Query GET /v1/packages and GET /v1/packages/reg_math
    let (list_st, list_body) = http_get_sync(&bind_addr, "/v1/packages").unwrap();
    assert_eq!(list_st, 200);
    let list_val: Value = serde_json::from_str(&list_body).unwrap();
    assert_eq!(list_val["count"], 1);
    assert_eq!(list_val["packages"][0]["name"], "reg_math");
    assert_eq!(list_val["packages"][0]["latest_version"], "0.1.0");

    let (det_st, det_body) = http_get_sync(&bind_addr, "/v1/packages/reg_math").unwrap();
    assert_eq!(det_st, 200);
    let det_val: Value = serde_json::from_str(&det_body).unwrap();
    assert_eq!(det_val["name"], "reg_math");
    assert_eq!(det_val["versions"][0]["sha256"], expected_sha);

    // 6b. Web/JSON index at GET /
    let (idx_html_st, idx_html) = http_get_sync_with_accept(&bind_addr, "/", "text/html").unwrap();
    assert_eq!(idx_html_st, 200);
    assert!(idx_html.contains("<!doctype html>"));
    assert!(idx_html.contains("mora-registry"));
    assert!(idx_html.contains("reg_math"));

    let (idx_json_st, idx_json_body) =
        http_get_sync_with_accept(&bind_addr, "/", "application/json").unwrap();
    assert_eq!(idx_json_st, 200);
    let idx_val: Value = serde_json::from_str(&idx_json_body).unwrap();
    assert_eq!(idx_val["service"], "mora-registry");
    assert_eq!(idx_val["packages"], 1);

    // 6c. Guarded server validates max_body_bytes (413) and rolling publish rate limit (429)
    let probe2 = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let guard_addr = probe2.local_addr().unwrap().to_string();
    drop(probe2);
    let guard_db = dir.file("registry_guard.db");
    let guard_child = Command::new(&reg_bin)
        .env("MORA_REGISTRY_ADDR", &guard_addr)
        .env("MORA_REGISTRY_DB", &guard_db)
        .env("MORA_REGISTRY_TOKEN", token)
        .env("MORA_REGISTRY_MAX_BODY_BYTES", "1024")
        .env("MORA_REGISTRY_PUBLISH_RATE_LIMIT", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn guarded mora-registry");
    let _guard_srv = ChildGuard(guard_child);

    let mut guard_healthy = false;
    let g_deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < g_deadline {
        if let Ok((200, _)) = http_get_sync(&guard_addr, "/health") {
            guard_healthy = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(guard_healthy, "guarded mora-registry failed to pass /health");
    let guard_url = format!("http://{}", guard_addr);

    let big_dir = dir.file("big_pkg");
    fs::create_dir_all(big_dir.join("src")).unwrap();
    let big_manifest = big_dir.join("mora.toml");
    fs::write(
        &big_manifest,
        "[package]\nname = \"big_pkg\"\nversion = \"0.1.0\"\nentry = \"src/lib.mr\"\n",
    )
    .unwrap();
    fs::write(
        big_dir.join("src/lib.mr"),
        format!("// {}\nfn big() -> i64 {{\n    return 1\n}}\n", "x".repeat(1200)),
    )
    .unwrap();
    let big_pub = Command::new(mora_bin())
        .args(["publish", "--manifest"])
        .arg(&big_manifest)
        .args(["--registry", &guard_url, "--token", token])
        .output()
        .unwrap();
    assert!(!big_pub.status.success(), "oversized publish should fail with 413");
    assert!(
        String::from_utf8_lossy(&big_pub.stderr).contains("413"),
        "expected HTTP 413, got: {}",
        String::from_utf8_lossy(&big_pub.stderr)
    );

    let small1_dir = dir.file("sm1");
    fs::create_dir_all(small1_dir.join("src")).unwrap();
    let small1_manifest = small1_dir.join("mora.toml");
    fs::write(
        &small1_manifest,
        "[package]\nname = \"sm1\"\nversion = \"0.1.0\"\nentry = \"src/lib.mr\"\n",
    )
    .unwrap();
    fs::write(small1_dir.join("src/lib.mr"), "fn a() -> i64 {\n    return 1\n}\n").unwrap();
    let sm1_pub = Command::new(mora_bin())
        .args(["publish", "--manifest"])
        .arg(&small1_manifest)
        .args(["--registry", &guard_url, "--token", token])
        .output()
        .unwrap();
    assert!(
        sm1_pub.status.success(),
        "first small publish failed: {}",
        String::from_utf8_lossy(&sm1_pub.stderr)
    );

    let small2_dir = dir.file("sm2");
    fs::create_dir_all(small2_dir.join("src")).unwrap();
    let small2_manifest = small2_dir.join("mora.toml");
    fs::write(
        &small2_manifest,
        "[package]\nname = \"sm2\"\nversion = \"0.1.0\"\nentry = \"src/lib.mr\"\n",
    )
    .unwrap();
    fs::write(small2_dir.join("src/lib.mr"), "fn b() -> i64 {\n    return 2\n}\n").unwrap();
    let sm2_pub = Command::new(mora_bin())
        .args(["publish", "--manifest"])
        .arg(&small2_manifest)
        .args(["--registry", &guard_url, "--token", token])
        .output()
        .unwrap();
    assert!(!sm2_pub.status.success(), "second rapid publish should fail with 429");
    assert!(
        String::from_utf8_lossy(&sm2_pub.stderr).contains("429"),
        "expected HTTP 429, got: {}",
        String::from_utf8_lossy(&sm2_pub.stderr)
    );

    // 7. Consumer project installs, locks, checks, and executes from mora-registry
    let app_dir = dir.file("consumer");
    let cache_dir = dir.file("pkg_cache");
    fs::create_dir_all(app_dir.join("src")).unwrap();
    let app_manifest = app_dir.join("mora.toml");
    fs::write(
        &app_manifest,
        "[package]\nname = \"consumer\"\nversion = \"0.1.0\"\nentry = \"src/main.mr\"\n\n[dependencies]\n",
    )
    .unwrap();
    let app_main = app_dir.join("src/main.mr");
    fs::write(
        &app_main,
        "import \"reg_math\"\n\nfn main() {\n    print(\"SELF_HOST_REG:\" + str(triple(14)))\n}\n",
    )
    .unwrap();

    let add_out = Command::new(mora_bin())
        .args(["pkg", "add", "reg_math", "--version", "0.1.0", "--registry", &reg_url, "--manifest"])
        .arg(&app_manifest)
        .arg("--json")
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(
        add_out.status.success(),
        "pkg add failed: {}",
        String::from_utf8_lossy(&add_out.stderr)
    );

    let lock_out = Command::new(mora_bin())
        .args(["pkg", "lock", "--manifest"])
        .arg(&app_manifest)
        .arg("--json")
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(
        lock_out.status.success(),
        "pkg lock failed: {}",
        String::from_utf8_lossy(&lock_out.stderr)
    );
    let lock_val: Value = serde_json::from_slice(&lock_out.stdout).unwrap();
    assert_eq!(lock_val["packages"][0]["sha256"], expected_sha);

    let run_out = Command::new(mora_bin())
        .args(["run"])
        .arg(&app_main)
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "consumer run failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run_out.stdout).trim(), "SELF_HOST_REG:42");
}

#[test]
fn p30_stage2c_morac_radix_os_and_registry_deps() {
    use std::sync::atomic::AtomicBool;

    let dir = TempDirGuard::new("stage2c_radix_os_registry");
    let entry_mr = repo_path("compiler/src/main.mr");
    let stage1_bin = dir.file("morac_s1");
    let stage2_bin = dir.file("morac_s2");

    let b1 = Command::new(mora_bin())
        .args(["build", "--native", "-o"])
        .arg(&stage1_bin)
        .arg(&entry_mr)
        .output()
        .unwrap();
    assert!(
        b1.status.success(),
        "stage1 failed: {}",
        String::from_utf8_lossy(&b1.stderr)
    );
    let b2 = Command::new(&stage1_bin)
        .arg("build")
        .arg(&entry_mr)
        .arg("-o")
        .arg(&stage2_bin)
        .output()
        .unwrap();
    assert!(
        b2.status.success(),
        "stage2 failed: {}",
        String::from_utf8_lossy(&b2.stderr)
    );

    // 1. morac_s2 fmt parity on 0o/0x radix literals + multi-byte UTF-8 comments & strings
    let messy_radix_src = "// header café 🚀\n/* blok café */\nfn   mask_sum()->i64{let a=0o600;let b=0O755;let c=0x1a_2b;let d=0XFF;return a+b+c+d}\nfn main(){print(\"café-🚀-ok:\"+str(mask_sum()))}\n";
    let messy_radix_mr = dir.file("messy_radix.mr");
    fs::write(&messy_radix_mr, messy_radix_src).unwrap();
    let mc_fmt = Command::new(&stage2_bin)
        .args(["fmt", "--stdout"])
        .arg(&messy_radix_mr)
        .output()
        .unwrap();
    let rs_fmt = Command::new(mora_bin())
        .args(["fmt", "--stdout"])
        .arg(&messy_radix_mr)
        .output()
        .unwrap();
    assert!(mc_fmt.status.success(), "morac fmt failed: {}", String::from_utf8_lossy(&mc_fmt.stderr));
    assert!(rs_fmt.status.success(), "mora fmt failed: {}", String::from_utf8_lossy(&rs_fmt.stderr));
    assert_eq!(
        String::from_utf8_lossy(&mc_fmt.stdout),
        String::from_utf8_lossy(&rs_fmt.stdout),
        "morac_s2 fmt vs mora fmt radix parity mismatch"
    );

    // 2. Build & run 0o/0x literals + os.pid() + os.chmod() via morac_s2
    let chmod_target = dir.file("chmod_target.txt");
    fs::write(&chmod_target, "secret\n").unwrap();
    let os_prog_mr = dir.file("os_radix_prog.mr");
    let os_prog_src = format!(
        r#"fn main() {{
    let oct1 = 0o600
    let oct2 = 0O755
    let hex1 = 0x1a_2b
    let hex2 = 0Xff
    let dec1 = 1_000_000
    let p = os.pid()
    if p <= 0 {{
        os.exit(2)
    }}
    os.chmod("{}", 0o600)
    print(str(oct1) + ":" + str(oct2) + ":" + str(hex1) + ":" + str(hex2) + ":" + str(dec1))
}}
"#,
        chmod_target.display()
    );
    fs::write(&os_prog_mr, os_prog_src).unwrap();
    let os_prog_bin = dir.file("os_radix_prog");
    let os_build = Command::new(&stage2_bin)
        .arg("build")
        .arg(&os_prog_mr)
        .arg("-o")
        .arg(&os_prog_bin)
        .output()
        .unwrap();
    assert!(
        os_build.status.success(),
        "morac_s2 build os_radix_prog failed: {}",
        String::from_utf8_lossy(&os_build.stderr)
    );
    let os_run = Command::new(&os_prog_bin).output().unwrap();
    assert!(
        os_run.status.success(),
        "os_radix_prog run failed: {}",
        String::from_utf8_lossy(&os_run.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&os_run.stdout).trim(),
        "384:493:6699:255:1000000"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&chmod_target).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "expected os.chmod 0o600, got {:o}", mode);
    }

    // 3. Invalid radix literals must be rejected by morac_s2
    for (name, bad_src) in [
        ("bad_oct.mr", "fn main() {\n    let x = 0o89\n    print(x)\n}\n"),
        ("bad_hex.mr", "fn main() {\n    let x = 0x1g\n    print(x)\n}\n"),
    ] {
        let bad_mr = dir.file(name);
        fs::write(&bad_mr, bad_src).unwrap();
        let bad_chk = Command::new(&stage2_bin)
            .arg("check")
            .arg(&bad_mr)
            .output()
            .unwrap();
        assert!(
            !bad_chk.status.success(),
            "expected morac_s2 check to reject invalid radix literal in {}",
            name
        );
    }

    // 4. Registry dependency resolution: UTF-8 bundle SHA-256 + live HTTP fetch + offline cache + tamper rejection
    let lib_dir = dir.file("regutil");
    fs::create_dir_all(lib_dir.join("src")).unwrap();
    let lib_manifest = lib_dir.join("mora.toml");
    fs::write(
        &lib_manifest,
        "[package]\nname = \"regutil\"\nversion = \"0.2.0\"\nentry = \"src/lib.mr\"\ndescription = \"Stage 2c registry package (café 🚀)\"\n\n[dependencies]\n",
    )
    .unwrap();
    fs::write(
        lib_dir.join("README.md"),
        "# regutil café\n\nMulti-byte UTF-8 check: café 🚀\n",
    )
    .unwrap();
    fs::write(
        lib_dir.join("src/lib.mr"),
        "// café 🚀\n/* blok café */\nfn label() -> str {\n    return \"café-🚀-ok\"\n}\n",
    )
    .unwrap();
    fs::write(
        lib_dir.join("src/extra.mr"),
        "fn triple(x: i64) -> i64 {\n    return x * 3\n}\n",
    )
    .unwrap();

    let bundle = mora::manifest::pack_package_bundle(&lib_manifest).unwrap();
    let expected_sha = bundle.sha256.clone();
    let bundle_json = serde_json::to_string(&bundle).unwrap();
    let tampered_bundle_json = serde_json::json!({
        "format": "mora-pkg-v1",
        "name": "badpkg",
        "version": "0.1.0",
        "description": "Tampered",
        "entry": "src/lib.mr",
        "sha256": "f".repeat(64),
        "files": [
            { "path": "src/lib.mr", "content": "fn boom() -> i64 { return 1 }\n" }
        ]
    })
    .to_string();

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let reg_url = format!("http://127.0.0.1:{}", addr.port());
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop_flag);

    let srv_handle = std::thread::spawn(move || {
        while !stop_srv.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    let path = first_line.split_whitespace().nth(1).unwrap_or("");
                    let (status, body) = if path == "/v1/packages/regutil/0.2.0" {
                        ("200 OK", bundle_json.as_str())
                    } else if path == "/v1/packages/badpkg/0.1.0" {
                        ("200 OK", tampered_bundle_json.as_str())
                    } else {
                        ("404 Not Found", "not found")
                    };
                    let hdr = format!(
                        "HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        status,
                        body.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(body.as_bytes());
                    let _ = stream.flush();
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    let cache_dir = dir.file("pkg_cache");
    let app_dir = dir.file("app");
    fs::create_dir_all(app_dir.join("src")).unwrap();
    let app_manifest = app_dir.join("mora.toml");
    fs::write(
        &app_manifest,
        format!(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nentry = \"src/main.mr\"\n\n[dependencies]\nregutil = {{ version = \"0.2.0\", registry = \"{}\" }}\n",
            reg_url
        ),
    )
    .unwrap();
    fs::write(
        app_dir.join("mora.lock"),
        format!(
            "version = 1\n\n[[package]]\nname = \"regutil\"\nsource = \"registry\"\nversion = \"0.2.0\"\nregistry = \"{}\"\nentry = \"src/lib.mr\"\nsha256 = \"{}\"\n",
            reg_url, expected_sha
        ),
    )
    .unwrap();
    let app_main = app_dir.join("src/main.mr");
    fs::write(
        &app_main,
        "import \"regutil\"\nimport \"regutil/extra\"\n\nfn main() {\n    print(\"REGUTIL_OK:\" + label() + \":\" + str(triple(14)))\n}\n",
    )
    .unwrap();

    // Cold cache fetch via curl inside morac_s2
    let app_bin = dir.file("app_bin");
    let app_build1 = Command::new(&stage2_bin)
        .arg("build")
        .arg(&app_main)
        .arg("-o")
        .arg(&app_bin)
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(
        app_build1.status.success(),
        "morac_s2 cold registry build failed: {}",
        String::from_utf8_lossy(&app_build1.stderr)
    );
    let app_run1 = Command::new(&app_bin).output().unwrap();
    assert!(app_run1.status.success());
    assert_eq!(
        String::from_utf8_lossy(&app_run1.stdout).trim(),
        "REGUTIL_OK:café-🚀-ok:42"
    );

    // Tampered bundle returned by server must be rejected
    let bad_app_dir = dir.file("bad_app");
    fs::create_dir_all(bad_app_dir.join("src")).unwrap();
    fs::write(
        bad_app_dir.join("mora.toml"),
        format!(
            "[package]\nname = \"badapp\"\nversion = \"0.1.0\"\nentry = \"src/main.mr\"\n\n[dependencies]\nbadpkg = {{ version = \"0.1.0\", registry = \"{}\" }}\n",
            reg_url
        ),
    )
    .unwrap();
    let bad_app_main = bad_app_dir.join("src/main.mr");
    fs::write(
        &bad_app_main,
        "import \"badpkg\"\n\nfn main() {\n    print(boom())\n}\n",
    )
    .unwrap();
    let bad_chk = Command::new(&stage2_bin)
        .arg("check")
        .arg(&bad_app_main)
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(
        !bad_chk.status.success(),
        "expected morac_s2 to reject bundle with mismatched sha256"
    );

    // Stop HTTP server -> offline cache hit must succeed cleanly
    stop_flag.store(true, Ordering::Relaxed);
    srv_handle.join().unwrap();

    let _ = fs::remove_file(&app_bin);
    let app_build2 = Command::new(&stage2_bin)
        .arg("build")
        .arg(&app_main)
        .arg("-o")
        .arg(&app_bin)
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(
        app_build2.status.success(),
        "morac_s2 offline cache registry build failed: {}",
        String::from_utf8_lossy(&app_build2.stderr)
    );
    let app_run2 = Command::new(&app_bin).output().unwrap();
    assert!(app_run2.status.success());
    assert_eq!(
        String::from_utf8_lossy(&app_run2.stdout).trim(),
        "REGUTIL_OK:café-🚀-ok:42"
    );

    // Tampered .mora-pkg-sha256 in cache must be rejected against mora.lock
    let url_hash = mora::manifest::sha256_hex(reg_url.as_bytes());
    let marker_path = cache_dir
        .join("registry")
        .join(format!("regutil-0.2.0-{}", &url_hash[..12]))
        .join(".mora-pkg-sha256");
    assert!(marker_path.exists(), "expected marker at {}", marker_path.display());
    fs::write(&marker_path, format!("{}\n", "0".repeat(64))).unwrap();

    let tamper_chk = Command::new(&stage2_bin)
        .arg("check")
        .arg(&app_main)
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(
        !tamper_chk.status.success(),
        "expected morac_s2 check to reject tampered .mora-pkg-sha256"
    );
    let tamper_err = String::from_utf8_lossy(&tamper_chk.stderr);
    assert!(
        tamper_err.contains("sha256") || tamper_err.contains("mismatch"),
        "expected sha256 mismatch diagnostic, got: {}",
        tamper_err
    );
}

#[test]
fn p31_init_templates_check_fmt_test_and_run() {
    let dir = TempDirGuard::new("init_templates_e2e");

    // 1. Unknown template must fail cleanly
    let bad_dir = dir.file("bogus_tpl");
    let bad_init = Command::new(mora_bin())
        .arg("init")
        .arg(&bad_dir)
        .args(["--template", "bogus"])
        .output()
        .unwrap();
    assert!(!bad_init.status.success(), "expected unknown template to fail");

    // 2. All 5 templates scaffold, check, fmt --check, and run/test/build-native
    for tpl in ["default", "agent", "mcp", "daemon", "tensor"] {
        let proj = dir.file(&format!("proj_{}", tpl));
        let pkg_name = format!("demo_{}", tpl);
        let init_out = Command::new(mora_bin())
            .arg("init")
            .arg(&proj)
            .args(["--name", &pkg_name, "--template", tpl, "--json"])
            .output()
            .unwrap();
        assert!(
            init_out.status.success(),
            "mora init --template {} failed: {}",
            tpl,
            String::from_utf8_lossy(&init_out.stderr)
        );
        let init_val: Value = serde_json::from_slice(&init_out.stdout).unwrap();
        assert_eq!(init_val["status"], "ok");
        assert_eq!(init_val["template"], tpl);

        let main_mr = proj.join("src/main.mr");
        assert!(main_mr.exists());

        let chk_out = Command::new(mora_bin())
            .arg("check")
            .arg(&main_mr)
            .output()
            .unwrap();
        assert!(
            chk_out.status.success(),
            "mora check template '{}' failed: {}",
            tpl,
            String::from_utf8_lossy(&chk_out.stderr)
        );

        let fmt_out = Command::new(mora_bin())
            .args(["fmt", "--check"])
            .arg(&main_mr)
            .output()
            .unwrap();
        assert!(
            fmt_out.status.success(),
            "mora fmt --check template '{}' failed: {}",
            tpl,
            String::from_utf8_lossy(&fmt_out.stderr)
        );

        if tpl != "default" {
            let test_out = Command::new(mora_bin())
                .arg("test")
                .arg(&main_mr)
                .output()
                .unwrap();
            assert!(
                test_out.status.success(),
                "mora test template '{}' failed: {}",
                tpl,
                String::from_utf8_lossy(&test_out.stderr)
            );
        }

        if tpl != "mcp" {
            let run_out = Command::new(mora_bin())
                .arg("run")
                .arg(&main_mr)
                .env_remove("OPENAI_API_KEY")
                .output()
                .unwrap();
            assert!(
                run_out.status.success(),
                "mora run template '{}' failed: {}",
                tpl,
                String::from_utf8_lossy(&run_out.stderr)
            );
            let stdout = String::from_utf8_lossy(&run_out.stdout);
            match tpl {
                "default" => assert!(stdout.contains(&format!("Hello from {}!", pkg_name))),
                "agent" => assert!(stdout.contains("OPENAI_API_KEY")),
                "daemon" => assert!(stdout.contains(&format!("daemon={} ", pkg_name)) && stdout.contains("status=ready")),
                "tensor" => assert_eq!(stdout.trim(), "sum=2.5"),
                _ => {}
            }
        }

        if tpl == "tensor" {
            let nat_bin = dir.file("tensor_native_bin");
            let nat_build = Command::new(mora_bin())
                .args(["build", "--native"])
                .arg(&main_mr)
                .arg("-o")
                .arg(&nat_bin)
                .output()
                .unwrap();
            assert!(
                nat_build.status.success(),
                "mora build --native tensor template failed: {}",
                String::from_utf8_lossy(&nat_build.stderr)
            );
            let nat_run = Command::new(&nat_bin).output().unwrap();
            assert!(nat_run.status.success());
            assert_eq!(String::from_utf8_lossy(&nat_run.stdout).trim(), "sum=2.5");
        }
    }
}

#[test]
fn p32_v04_impl_methods_full_stack() {
    let dir = TempDirGuard::new("p32_v04_impl");

    // 1. Full-stack program covering schema impl, enum impl, associated fns,
    //    immutable & var self methods, nested/indexed lvalue mutation, early return,
    //    postfix ? mutation write-back, user method name `len`, and symbolic tensors.
    let impl_mr = dir.file("impl_full.mr");
    let impl_src = r#"schema Point {
    x: i64
    y: i64
}

impl Point {
    fn new(x: i64, y: i64) -> Self {
        return Self { x: x, y: y }
    }

    fn origin() -> Self {
        return Self::new(0, 0)
    }

    fn dist_sq(self) -> i64 {
        return self.x * self.x + self.y * self.y
    }

    fn translated(self, dx: i64, dy: i64) -> Self {
        return Self::new(self.x + dx, self.y + dy)
    }
}

schema Counter {
    n: i64
}

impl Counter {
    fn new(v: i64) -> Self {
        return Self { n: v }
    }

    fn get(self) -> i64 {
        return self.n
    }

    fn len(self) -> i64 {
        return self.n * 2
    }

    fn inc(var self, by: i64) -> i64 {
        self.n = self.n + by
        return self.n
    }

    fn bump_or_cap(var self, cap: i64) -> i64 {
        self.n = self.n + 1
        if self.n >= cap {
            return cap
        }
        self.n = self.n + 10
        return self.n
    }

    fn inc_checked(var self, opt: Option[i64]) -> Option[i64] {
        self.n = self.n + 1
        let v = opt?
        self.n = self.n + v
        return Some(self.n)
    }
}

schema Wrapper {
    counter: Counter
}

enum Shape {
    Circle(i64)
    Rect(i64, i64)
}

impl Shape {
    fn unit_circle() -> Self {
        return Self::Circle(1)
    }

    fn area_approx(self) -> i64 {
        return match self {
            Self::Circle(r) => r * r * 3
            Self::Rect(w, h) => w * h
        }
    }

    fn scale(var self, factor: i64) {
        self = match self {
            Self::Circle(r) => Self::Circle(r * factor)
            Self::Rect(w, h) => Self::Rect(w * factor, h * factor)
        }
    }
}

schema Linear {
    w: f32[4, 2]
}

impl Linear {
    fn forward(self, x: f32[B, 4]) -> f32[B, 2] {
        return x @ self.w
    }
}

fn main() {
    let d1 = Point::origin().dist_sq()
    let d2 = Point::new(1, 2).translated(2, 2).dist_sq()

    var c = Counter::new(10)
    let r_inc = c.inc(5)
    let r_len = c.len()
    let r_cap1 = c.bump_or_cap(16)
    let r_cap2 = c.bump_or_cap(100)
    let r_some = match c.inc_checked(Some(4)) {
        Some(v) => v
        None => -1
    }
    let r_none = match c.inc_checked(None) {
        Some(v) => v
        None => -1
    }
    let c_final = c.get()

    var w = Wrapper { counter: Counter::new(3) }
    let w_after = w.counter.inc(2)

    var cs: list[Counter] = [Counter::new(10), Counter::new(20)]
    let cs_after = cs[1].inc(5)

    var sh = Shape::unit_circle()
    let sh_a0 = sh.area_approx()
    sh.scale(3)
    let sh_a1 = sh.area_approx()
    var rect = Shape::Rect(2, 3)
    rect.scale(2)
    let rect_a = rect.area_approx()

    let lin = Linear { w: ones(4, 2) * 0.5 }
    let y = lin.forward(ones(3, 4))
    let y_sum = sum(y)

    let p1 = str(d1) + ":" + str(d2) + ":" + str(r_inc) + ":" + str(r_len) + ":" + str(r_cap1)
    let p2 = str(r_cap2) + ":" + str(r_some) + ":" + str(r_none) + ":" + str(c_final)
    let p3 = str(w_after) + "/" + str(w.counter.get()) + ":" + str(cs_after) + "/" + str(cs[1].get())
    let p4 = str(sh_a0) + "/" + str(sh_a1) + "/" + str(rect_a) + ":" + str(y_sum)
    print(p1 + ":" + p2 + ":" + p3 + ":" + p4)
}
"#;
    fs::write(&impl_mr, impl_src).unwrap();

    // Formatter --check and idempotence on impl_full.mr
    let fmt_chk = Command::new(mora_bin())
        .args(["fmt", "--check"])
        .arg(&impl_mr)
        .output()
        .unwrap();
    assert!(
        fmt_chk.status.success(),
        "mora fmt --check failed on impl_full.mr: {}",
        String::from_utf8_lossy(&fmt_chk.stderr)
    );

    // 2. Interpreter (`mora run`)
    let interp_out = Command::new(mora_bin())
        .args(["run"])
        .arg(&impl_mr)
        .output()
        .unwrap();
    assert!(
        interp_out.status.success(),
        "mora run impl_full.mr failed: {}",
        String::from_utf8_lossy(&interp_out.stderr)
    );
    let expected_stdout = String::from_utf8_lossy(&interp_out.stdout).trim().to_string();
    assert_eq!(
        expected_stdout,
        "0:25:15:30:16:27:32:-1:33:5/5:25/25:3/27/24:12",
        "unexpected impl_full.mr output"
    );

    // 3. V2 Bundle (`mora build`)
    let bundle_bin = dir.file("impl_bundle_bin");
    let bld_bundle = Command::new(mora_bin())
        .arg("build")
        .arg(&impl_mr)
        .arg("-o")
        .arg(&bundle_bin)
        .output()
        .unwrap();
    assert!(
        bld_bundle.status.success(),
        "mora build impl_full.mr failed: {}",
        String::from_utf8_lossy(&bld_bundle.stderr)
    );
    let run_bundle = Command::new(&bundle_bin).output().unwrap();
    assert!(
        run_bundle.status.success(),
        "bundled impl binary failed: {}",
        String::from_utf8_lossy(&run_bundle.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run_bundle.stdout).trim(),
        expected_stdout,
        "V2 bundle stdout mismatch"
    );

    // 4. Rust Native C99 AOT (`mora build --native`)
    let native_bin = dir.file("impl_native_bin");
    let bld_native = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&impl_mr)
        .arg("-o")
        .arg(&native_bin)
        .output()
        .unwrap();
    assert!(
        bld_native.status.success(),
        "mora build --native impl_full.mr failed: {}",
        String::from_utf8_lossy(&bld_native.stderr)
    );
    let run_native = Command::new(&native_bin).output().unwrap();
    assert!(
        run_native.status.success(),
        "native impl binary failed: {}",
        String::from_utf8_lossy(&run_native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run_native.stdout).trim(),
        expected_stdout,
        "native C99 stdout mismatch"
    );

    // 5. Bytecode VM (`mora run --vm`) parity on VM-supported subset
    let vm_mr = dir.file("impl_vm.mr");
    fs::write(
        &vm_mr,
        r#"schema Point {
    x: i64
    y: i64
}
impl Point {
    fn new(x: i64, y: i64) -> Self {
        return Self { x: x, y: y }
    }
    fn translated(self, dx: i64, dy: i64) -> Self {
        return Self::new(self.x + dx, self.y + dy)
    }
    fn dist_sq(self) -> i64 {
        return self.x * self.x + self.y * self.y
    }
}
schema Counter {
    n: i64
}
impl Counter {
    fn new(v: i64) -> Self {
        return Self { n: v }
    }
    fn get(self) -> i64 {
        return self.n
    }
    fn inc(var self, by: i64) -> i64 {
        self.n = self.n + by
        return self.n
    }
}
schema Linear {
    w: f32[4, 2]
}
impl Linear {
    fn forward(self, x: f32[B, 4]) -> f32[B, 2] {
        return x @ self.w
    }
}
fn main() {
    let d = Point::new(1, 2).translated(2, 2).dist_sq()
    var c = Counter::new(4)
    let r = c.inc(6)
    let lin = Linear { w: ones(4, 2) * 0.5 }
    let s = sum(lin.forward(ones(3, 4)))
    print(str(d) + ":" + str(r) + ":" + str(c.get()) + ":" + str(s))
}
"#,
    )
    .unwrap();
    let vm_ref = Command::new(mora_bin()).args(["run"]).arg(&vm_mr).output().unwrap();
    assert!(vm_ref.status.success(), "mora run impl_vm failed");
    let vm_out = Command::new(mora_bin())
        .args(["run", "--vm"])
        .arg(&vm_mr)
        .output()
        .unwrap();
    assert!(
        vm_out.status.success(),
        "mora run --vm impl_vm failed: {}",
        String::from_utf8_lossy(&vm_out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&vm_out.stdout).trim(),
        String::from_utf8_lossy(&vm_ref.stdout).trim(),
        "Bytecode VM stdout mismatch"
    );

    // 6. Compile-time diagnostic checks via `mora check --json`
    let bad_cases: &[(&str, &str, &str)] = &[
        (
            "bad_let_mut_self.mr",
            "E0308",
            "schema C { n: i64 }\nimpl C {\n    fn inc(var self) { self.n = self.n + 1 }\n}\nfn main() {\n    let c = C { n: 1 }\n    c.inc()\n}\n",
        ),
        (
            "bad_temp_mut_self.mr",
            "E0308",
            "schema C { n: i64 }\nimpl C {\n    fn new(v: i64) -> Self { return Self { n: v } }\n    fn inc(var self) { self.n = self.n + 1 }\n}\nfn main() {\n    C::new(1).inc()\n}\n",
        ),
        (
            "bad_dot_assoc.mr",
            "E0311",
            "schema C { n: i64 }\nimpl C {\n    fn new(v: i64) -> Self { return Self { n: v } }\n}\nfn main() {\n    let c = C { n: 1 }\n    let x = c.new(2)\n}\n",
        ),
        (
            "bad_assoc_no_parens.mr",
            "E0311",
            "schema C { n: i64 }\nimpl C {\n    fn new(v: i64) -> Self { return Self { n: v } }\n}\nfn main() {\n    let f = C::new\n}\n",
        ),
        (
            "bad_enum_collide.mr",
            "E0309",
            "enum E {\n    A\n    B(i64)\n}\nimpl E {\n    fn A(self) -> i64 { return 1 }\n}\nfn main() {}\n",
        ),
        (
            "bad_self_outside.mr",
            "E0307",
            "fn bad(x: Self) -> i64 {\n    return 1\n}\nfn main() {}\n",
        ),
        (
            "bad_unknown_target.mr",
            "E0307",
            "impl UnknownType {\n    fn f() -> i64 { return 1 }\n}\nfn main() {}\n",
        ),
    ];
    for (fname, expected_code, code) in bad_cases {
        let p = dir.file(fname);
        fs::write(&p, code).unwrap();
        let out = Command::new(mora_bin())
            .args(["check", "--json"])
            .arg(&p)
            .output()
            .unwrap();
        assert!(
            !out.status.success(),
            "expected mora check --json to fail with {} for {}",
            expected_code,
            fname
        );
        let text = format!(
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            text.contains(expected_code),
            "expected diagnostic {} for {}, got:\n{}",
            expected_code,
            fname,
            text
        );
    }

    // 7. Self-hosted morac 3-stage bootstrap fixed-point + impl compile/run + fmt parity
    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let entry_mr = manifest_dir.join("compiler/src/main.mr");

    let stage1_bin = dir.file("morac_stage1");
    let b1 = Command::new(mora_bin())
        .args(["build", "--native", "-o"])
        .arg(&stage1_bin)
        .arg(&entry_mr)
        .output()
        .unwrap();
    assert!(
        b1.status.success(),
        "stage1 build failed: {}",
        String::from_utf8_lossy(&b1.stderr)
    );

    let stage2_bin = dir.file("morac_stage2");
    let b2 = Command::new(&stage1_bin)
        .arg("build")
        .arg(&entry_mr)
        .arg("-o")
        .arg(&stage2_bin)
        .output()
        .unwrap();
    assert!(
        b2.status.success(),
        "stage2 build failed: {}",
        String::from_utf8_lossy(&b2.stderr)
    );

    let stage2_c_path = dir.file("stage2.c");
    let emit_s2 = Command::new(&stage1_bin)
        .arg("emit-c")
        .arg(&entry_mr)
        .arg("-o")
        .arg(&stage2_c_path)
        .output()
        .unwrap();
    assert!(
        emit_s2.status.success(),
        "stage1 emit-c failed: {}",
        String::from_utf8_lossy(&emit_s2.stderr)
    );

    let stage3_c_path = dir.file("stage3.c");
    let emit_s3 = Command::new(&stage2_bin)
        .arg("emit-c")
        .arg(&entry_mr)
        .arg("-o")
        .arg(&stage3_c_path)
        .output()
        .unwrap();
    assert!(
        emit_s3.status.success(),
        "stage2 emit-c failed: {}",
        String::from_utf8_lossy(&emit_s3.stderr)
    );

    let stage2_c = fs::read_to_string(&stage2_c_path).unwrap();
    let stage3_c = fs::read_to_string(&stage3_c_path).unwrap();
    assert!(!stage2_c.is_empty());
    assert_eq!(
        stage2_c,
        stage3_c,
        "fixed-point mismatch: stage2.c ({} B) != stage3.c ({} B)",
        stage2_c.len(),
        stage3_c.len()
    );

    // Compile and run impl_full.mr via morac_stage2
    let morac_prog_bin = dir.file("impl_morac_bin");
    let mc_bld = Command::new(&stage2_bin)
        .arg("build")
        .arg(&impl_mr)
        .arg("-o")
        .arg(&morac_prog_bin)
        .output()
        .unwrap();
    assert!(
        mc_bld.status.success(),
        "morac_stage2 build impl_full.mr failed: {}",
        String::from_utf8_lossy(&mc_bld.stderr)
    );
    let mc_run = Command::new(&morac_prog_bin).output().unwrap();
    assert!(
        mc_run.status.success(),
        "morac_stage2 impl_full binary failed: {}",
        String::from_utf8_lossy(&mc_run.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&mc_run.stdout).trim(),
        expected_stdout,
        "morac_stage2 stdout mismatch vs Rust mora run"
    );

    // morac_stage2 fmt vs mora fmt parity on messy impl snippet
    let messy_impl = dir.file("messy_impl.mr");
    fs::write(
        &messy_impl,
        "schema Counter{n:i64}\nimpl   Counter{fn   new(v:i64)->Self{return Self{n:v}}fn inc(var self,by:i64)->i64{self.n=self.n+by;return self.n}}\nfn main(){var c=Counter::new(1);print(c.inc(2))}\n",
    )
    .unwrap();
    let mc_fmt = Command::new(&stage2_bin)
        .args(["fmt", "--stdout"])
        .arg(&messy_impl)
        .output()
        .unwrap();
    let rs_fmt = Command::new(mora_bin())
        .args(["fmt", "--stdout"])
        .arg(&messy_impl)
        .output()
        .unwrap();
    assert!(
        mc_fmt.status.success(),
        "morac_stage2 fmt failed: {}",
        String::from_utf8_lossy(&mc_fmt.stderr)
    );
    assert!(
        rs_fmt.status.success(),
        "mora fmt failed: {}",
        String::from_utf8_lossy(&rs_fmt.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&mc_fmt.stdout),
        String::from_utf8_lossy(&rs_fmt.stdout),
        "morac_stage2 fmt vs mora fmt parity mismatch on impl block"
    );
}

#[test]
fn p33_second_brain_stdlib_primitives() {
    let dir = TempDirGuard::new("p33_second_brain_stdlib");

    // 1. Unit & E2E check for crypto.*, time.now_iso, http.query_param, db.load_vecs_by_keys, mcp.dispatch_jsonrpc
    let db_path = dir.file("vecs.db");
    let prog_mr = dir.file("second_brain_ops.mr");
    let prog_src = format!(
        r#"schema EchoIn {{
    msg: str
}}

schema EchoOut {{
    reply: str
}}

fn echo_tool(input: EchoIn) -> EchoOut {{
    return EchoOut {{ reply: "echo:" + input.msg }}
}}

fn unwrap_opt(v: Option[str]) -> str {{
    return match v {{
        Some(s) => s
        None => "<none>"
    }}
}}

fn is_hex(s: str) -> bool {{
    for i in 0..len(s) {{
        let b = str.byte_at(s, i)
        let digit = b >= 48 && b <= 57
        let lower_hex = b >= 97 && b <= 102
        if !digit && !lower_hex {{
            return false
        }}
    }}
    return true
}}

fn main() {{
    // crypto.sha256
    assert_eq(crypto.sha256(""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
    assert_eq(crypto.sha256("abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")

    // crypto.ct_eq
    assert_eq(crypto.ct_eq("secret-token-1", "secret-token-1"), true)
    assert_eq(crypto.ct_eq("secret-token-1", "secret-token-2"), false)
    assert_eq(crypto.ct_eq("short", "longer-key"), false)

    // crypto.random_hex
    let r1 = crypto.random_hex(16)
    let r2 = crypto.random_hex(16)
    assert_eq(len(r1), 32)
    assert_eq(len(r2), 32)
    assert_eq(is_hex(r1), true)
    assert_eq(r1 != r2, true)

    var err0 = ""
    try {{
        let _bad = crypto.random_hex(0)
    }} catch e {{
        err0 = e.kind
    }}
    assert_eq(err0, "crypto")

    var err_big = ""
    try {{
        let _bad2 = crypto.random_hex(1025)
    }} catch e {{
        err_big = e.kind
    }}
    assert_eq(err_big, "crypto")

    // crypto.uuid4
    let u1 = crypto.uuid4()
    let u2 = crypto.uuid4()
    assert_eq(len(u1), 36)
    assert_eq(u1 != u2, true)
    assert_eq(str.slice(u1, 8, 9), "-")
    assert_eq(str.slice(u1, 13, 14), "-")
    assert_eq(str.slice(u1, 14, 15), "4")
    assert_eq(str.slice(u1, 18, 19), "-")
    let variant_ch = str.slice(u1, 19, 20)
    assert_eq(str.contains("89ab", variant_ch), true)
    assert_eq(str.slice(u1, 23, 24), "-")

    // time.now_iso()
    let iso = time.now_iso()
    assert_eq(len(iso), 24)
    assert_eq(str.slice(iso, 0, 2), "20")
    assert_eq(str.slice(iso, 10, 11), "T")
    assert_eq(str.slice(iso, 19, 20), ".")
    assert_eq(str.slice(iso, 23, 24), "Z")

    // http.query_param()
    let q1 = "user_id=yuken&q=hello%20world+ok&empty="
    assert_eq(unwrap_opt(http.query_param(q1, "user_id")), "yuken")
    assert_eq(unwrap_opt(http.query_param(q1, "q")), "hello world ok")
    assert_eq(unwrap_opt(http.query_param(q1, "empty")), "")
    assert_eq(unwrap_opt(http.query_param(q1, "missing")), "<none>")
    assert_eq(unwrap_opt(http.query_param("?token=a%3Db%26c&x=1", "token")), "a=b&c")

    // db.load_vecs_by_keys()
    let v1: f32[3] = json.parse("[1.0, 0.0, 0.0]", f32[3])
    let v2: f32[3] = json.parse("[0.0, 1.0, 0.0]", f32[3])
    let v3: f32[3] = json.parse("[0.0, 0.0, 1.0]", f32[3])
    let v4: f32[3] = json.parse("[0.6, 0.8, 0.0]", f32[3])
    db.put_vec("{db}", "emb", "k1", v1)
    db.put_vec("{db}", "emb", "k2", v2)
    db.put_vec("{db}", "emb", "k3", v3)
    db.put_vec("{db}", "emb", "k4", v4)

    let sub: f32[?N, 3] = db.load_vecs_by_keys("{db}", "emb", ["k4", "k2"])
    let qvec: f32[3] = json.parse("[0.0, 1.0, 0.0]", f32[3])
    let sims = cosine_sim(sub, qvec)
    assert_eq(sims[0] > 0.79 && sims[0] < 0.81, true)
    assert_eq(sims[1] > 0.99 && sims[1] < 1.01, true)

    var db_err = ""
    try {{
        let _miss: f32[?N, 3] = db.load_vecs_by_keys("{db}", "emb", ["k4", "missing_key"])
    }} catch e {{
        db_err = e.kind
    }}
    assert_eq(db_err, "db")

    // mcp.dispatch_jsonrpc()
    mcp.tool("echo", "Echo payload", echo_tool)
    let r_init = mcp.dispatch_jsonrpc("{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{{}}}}", "brain", "0.1.0")
    assert_eq(str.contains(r_init, "\"protocolVersion\""), true)
    let r_list = mcp.dispatch_jsonrpc("{{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}}", "brain", "0.1.0")
    assert_eq(str.contains(r_list, "\"echo\""), true)
    let r_call = mcp.dispatch_jsonrpc("{{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{{\"name\":\"echo\",\"arguments\":{{\"msg\":\"mora\"}}}}}}", "brain", "0.1.0")
    assert_eq(str.contains(r_call, "echo:mora"), true)
    let r_notif = mcp.dispatch_jsonrpc("{{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}}", "brain", "0.1.0")
    assert_eq(r_notif, "")
    let r_bad = mcp.dispatch_jsonrpc("{{not-json", "brain", "0.1.0")
    assert_eq(str.contains(r_bad, "-32700"), true)

    print("P33_OPS_OK")
}}
"#,
        db = db_path.display()
    );
    fs::write(&prog_mr, prog_src).unwrap();

    let run_ops = Command::new(mora_bin())
        .arg("run")
        .arg(&prog_mr)
        .output()
        .unwrap();
    assert!(
        run_ops.status.success(),
        "second_brain_ops.mr failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&run_ops.stdout),
        String::from_utf8_lossy(&run_ops.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run_ops.stdout).trim(), "P33_OPS_OK");

    // 2. Unannotated db.load_vecs_by_keys must trigger E0304
    let unannot_mr = dir.file("unannotated_load_vecs_by_keys.mr");
    fs::write(
        &unannot_mr,
        format!(
            "fn main() {{\n    let _m = db.load_vecs_by_keys(\"{}\", \"emb\", [\"k1\"])\n}}\n",
            db_path.display()
        ),
    )
    .unwrap();
    let chk_unannot = Command::new(mora_bin())
        .args(["check", "--json"])
        .arg(&unannot_mr)
        .output()
        .unwrap();
    assert!(!chk_unannot.status.success());
    let unannot_out = format!(
        "{}{}",
        String::from_utf8_lossy(&chk_unannot.stdout),
        String::from_utf8_lossy(&chk_unannot.stderr)
    );
    assert!(
        unannot_out.contains("E0304"),
        "expected E0304 for unannotated db.load_vecs_by_keys, got: {}",
        unannot_out
    );

    // 3. E0501 gate on --vm and --native for interpreter-only llm.ask
    let vm_mr = dir.file("llm_vm_gate.mr");
    fs::write(
        &vm_mr,
        "fn main() {\n    print(llm.ask(\"abc\"))\n}\n",
    )
    .unwrap();
    let out_vm = Command::new(mora_bin())
        .args(["run", "--vm"])
        .arg(&vm_mr)
        .output()
        .unwrap();
    assert!(!out_vm.status.success(), "expected failure for run --vm");
    let msg_vm = format!(
        "{}{}",
        String::from_utf8_lossy(&out_vm.stdout),
        String::from_utf8_lossy(&out_vm.stderr)
    );
    assert!(
        msg_vm.contains("E0501"),
        "expected E0501 under run --vm for llm.ask, got: {}",
        msg_vm
    );

    let out_nat = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&vm_mr)
        .arg("-o")
        .arg(dir.file("llm_nat_bin"))
        .output()
        .unwrap();
    assert!(!out_nat.status.success(), "expected failure for build --native");
    let msg_nat = format!(
        "{}{}",
        String::from_utf8_lossy(&out_nat.stdout),
        String::from_utf8_lossy(&out_nat.stderr)
    );
    assert!(
        msg_nat.contains("E0501"),
        "expected E0501 under build --native for llm.ask, got: {}",
        msg_nat
    );

    // 4. Unified http.serve (REST + X-API-Key via crypto.ct_eq + /mcp via mcp.dispatch_jsonrpc)
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let ready_file = dir.file("unified_ready");
    let srv_mr = dir.file("unified_server.mr");
    fs::write(
        &srv_mr,
        format!(
            r#"schema PingIn {{
    tag: str
}}

fn ping_tool(input: PingIn) -> str {{
    return "pong:" + input.tag
}}

fn unwrap_or(v: Option[str], fallback: str) -> str {{
    return match v {{
        Some(s) => s
        None => fallback
    }}
}}

fn handle(req: Request) -> Response {{
    if req.path == "/health" {{
        return http.text(200, "ok")
    }}
    let key = req.header("x-api-key")
    if !crypto.ct_eq(key, "top-secret-key") {{
        return http.text(401, "unauthorized")
    }}
    if req.path == "/memories" && req.method == "GET" {{
        let uid = unwrap_or(http.query_param(req.query, "user_id"), "anon")
        return http.text(200, "mem:" + uid)
    }}
    if req.path == "/mcp" && req.method == "POST" {{
        let rpc = mcp.dispatch_jsonrpc(req.body, "curzy-brain", "0.1.0")
        if rpc == "" {{
            return http.text(202, "")
        }}
        return http.response(200, "application/json", rpc)
    }}
    return http.text(404, "not found")
}}

fn main() {{
    mcp.tool("ping", "Ping server", ping_tool)
    fs.write("{ready}", "READY")
    http.serve("{addr}", handle)
}}
"#,
            ready = ready_file.display(),
            addr = addr
        ),
    )
    .unwrap();

    let _srv_child = ChildGuard(
        Command::new(mora_bin())
            .arg("run")
            .arg(&srv_mr)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn unified server"),
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready_file.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    wait_for_port(port);

    let req_with_key = |method: &str, path: &str, api_key: Option<&str>, body: Option<&str>| -> (u16, String) {
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let payload = body.unwrap_or("");
        let key_hdr = api_key
            .map(|k| format!("X-API-Key: {}\r\n", k))
            .unwrap_or_default();
        let raw = if body.is_some() {
            format!(
                "{} {} HTTP/1.1\r\nHost: {}\r\n{}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                method, path, addr, key_hdr, payload.len(), payload
            )
        } else {
            format!(
                "{} {} HTTP/1.1\r\nHost: {}\r\n{}Connection: close\r\n\r\n",
                method, path, addr, key_hdr
            )
        };
        s.write_all(raw.as_bytes()).unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        let (head, body_part) = resp.split_once("\r\n\r\n").unwrap();
        let status: u16 = head
            .lines()
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        (status, body_part.to_string())
    };

    let (st_h, body_h) = req_with_key("GET", "/health", None, None);
    assert_eq!(st_h, 200);
    assert_eq!(body_h, "ok");

    let (st_unauth, _) = req_with_key("GET", "/memories?user_id=yuken", None, None);
    assert_eq!(st_unauth, 401);

    let (st_mem, body_mem) = req_with_key(
        "GET",
        "/memories?user_id=yuken%20dev",
        Some("top-secret-key"),
        None,
    );
    assert_eq!(st_mem, 200);
    assert_eq!(body_mem, "mem:yuken dev");

    let (st_mcp, body_mcp) = req_with_key(
        "POST",
        "/mcp",
        Some("top-secret-key"),
        Some(r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"ping","arguments":{"tag":"v5"}}}"#),
    );
    assert_eq!(st_mcp, 200);
    let mcp_json: Value = serde_json::from_str(&body_mcp).unwrap();
    assert_eq!(mcp_json["id"], json!(7));
    assert_eq!(mcp_json["result"]["content"][0]["text"], json!("pong:v5"));
}

#[test]
fn p34_native_cached_runtime_and_fast_flag() {
    let dir = TempDirGuard::new("p34_native_cache");
    let mr = dir.file("app.mr");
    let bin1 = dir.file("app1");
    let bin2 = dir.file("app2");
    let bin_fast = dir.file("app_fast");

    fs::write(
        &mr,
        r#"
fn main() {
    let a = ones(2, 4)
    let b = ones(4, 3) * 2.0
    let c = relu(a @ b)
    var xs: list[str] = ["alpha", "beta"]
    xs.push(str(sum(c)))
    print(str.join(xs, ":"))
}
"#,
    )
    .unwrap();

    for (args, out_bin) in [
        (vec!["build", "--native"], &bin1),
        (vec!["build", "--native"], &bin2),
        (vec!["build", "--native", "--fast"], &bin_fast),
    ] {
        let mut cmd = Command::new(mora_bin());
        for a in args {
            cmd.arg(a);
        }
        let bld = cmd.arg(&mr).arg("-o").arg(out_bin).output().unwrap();
        assert!(
            bld.status.success(),
            "native build failed: {}",
            String::from_utf8_lossy(&bld.stderr)
        );
        let run_out = Command::new(out_bin).output().unwrap();
        assert!(run_out.status.success());
        assert_eq!(
            String::from_utf8_lossy(&run_out.stdout).trim(),
            "alpha:beta:48"
        );
    }
}

#[test]
fn p35_native_aot_time_crypto_json_db_vec() {
    let dir = TempDirGuard::new("p35_native_prod");
    let mr = dir.file("prod_test.mr");
    let bin = dir.file("prod_test_bin");
    let db_path = dir.file("test.sqlite");
    let db_path_str = db_path.to_string_lossy().replace('\\', "/");

    let src = format!(
        r#"
schema NoteRow {{
    id: i64,
    key: str,
    score: f32,
    active: bool,
}}

schema Payload {{
    title: str,
    tags: list[str],
    note: Option[str],
    vec: f32[3],
}}

fn main() {{
    let t0 = time.now_ms()
    time.sleep_ms(2)
    let t1 = time.now_ms()
    let iso = time.now_iso()
    let time_ok = t1 >= t0 && len(iso) >= 20

    let h = crypto.sha256("abc")
    let eq1 = crypto.ct_eq(h, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
    let eq2 = crypto.ct_eq("a", "b")
    let rh = crypto.random_hex(8)
    let uid = crypto.uuid4()
    let crypto_ok = eq1 && !eq2 && len(rh) == 16 && len(uid) == 36

    let qp = match http.query_param("q=hello%20mora&limit=5", "q") {{
        Some(v) => v,
        None => "none",
    }}
    let qp_miss = match http.query_param("q=hello%20mora", "absent") {{
        Some(v) => v,
        None => "missing",
    }}

    let p = Payload {{
        title: "hello \"mora\"",
        tags: ["ai", "native"],
        note: None,
        vec: json.parse("[1.0, 0.0, 0.0]", f32[3]),
    }}
    let pj = json.stringify(p)
    let p2 = json.parse(pj, Payload)
    let dyn_vec_raw = "[3.0, " + "4.0, 0.0]"
    let dv: f32[3] = json.parse(dyn_vec_raw, f32[3])
    let n1 = l2_norm(dv)
    let json_ok = p2.title == "hello \"mora\"" && len(p2.tags) == 2 && n1 > 4.99 && n1 < 5.01

    let dbp = "{db_path}"
    let _c = db.exec(dbp, "CREATE TABLE notes (id INTEGER PRIMARY KEY, key TEXT, score REAL, active INTEGER);")
    let _i1 = db.exec_params(dbp, "INSERT INTO notes (id, key, score, active) VALUES (?1, ?2, ?3, ?4);", ["1", "k1", "1.5", "1"])
    let _i2 = db.exec_params(dbp, "INSERT INTO notes (id, key, score, active) VALUES (?1, ?2, ?3, ?4);", ["2", "k2", "2.5", "0"])

    let all_rows = db.query(dbp, "SELECT key, id, active, score FROM notes ORDER BY id ASC;", NoteRow)
    let filt_rows = db.query_params(dbp, "SELECT id, key, score, active FROM notes WHERE key = ?1;", ["k2"], NoteRow)

    let v1: f32[3] = json.parse("[1.0, 0.0, 0.0]", f32[3])
    let v2: f32[3] = json.parse("[0.0, 1.0, 0.0]", f32[3])
    let v3: f32[3] = json.parse("[0.8, 0.6, 0.0]", f32[3])
    db.put_vec(dbp, "vecs", "k1", v1)
    db.put_vec(dbp, "vecs", "k2", v2)
    db.put_vec(dbp, "vecs", "k3", v3)

    let got_k1: f32[3] = db.get_vec(dbp, "vecs", "k1")
    let keys = db.vec_keys(dbp, "vecs")
    let mat: f32[3, 3] = db.load_vecs(dbp, "vecs")
    let sub: f32[2, 3] = db.load_vecs_by_keys(dbp, "vecs", ["k3", "k1"])
    let norms2d = l2_norm(mat)
    let sims2d1d = cosine_sim(mat, v1)
    let sim1d = cosine_sim(got_k1, v3)
    let sim2d2d = cosine_sim(mat, sub)
    let top = topk(sims2d1d, 2)
    let del_ok = db.delete_vec(dbp, "vecs", "k2")
    let keys_after = db.vec_keys(dbp, "vecs")

    print(time_ok)
    print(crypto_ok)
    print(qp)
    print(qp_miss)
    print(json_ok)
    print(len(all_rows))
    print(filt_rows[0].key)
    print(filt_rows[0].active)
    print(str.join(keys, ","))
    print(top[0])
    print(top[1])
    print(sim1d > 0.79 && sim1d < 0.81)
    print(sum(norms2d) > 2.99 && sum(norms2d) < 3.01)
    print(sum(sim2d2d) > 4.19 && sum(sim2d2d) < 4.21)
    print(del_ok)
    print(len(keys_after))
}}
"#,
        db_path = db_path_str
    );

    fs::write(&mr, src).unwrap();
    let bld = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&mr)
        .arg("-o")
        .arg(&bin)
        .output()
        .unwrap();
    assert!(
        bld.status.success(),
        "native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&bld.stdout),
        String::from_utf8_lossy(&bld.stderr)
    );

    let run_out = Command::new(&bin).output().unwrap();
    assert!(
        run_out.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    let lines: Vec<&str> = std::str::from_utf8(&run_out.stdout)
        .unwrap()
        .lines()
        .collect();
    assert_eq!(
        lines,
        vec![
            "true",
            "true",
            "hello mora",
            "missing",
            "true",
            "2",
            "k2",
            "false",
            "k1,k2,k3",
            "0",
            "2",
            "true",
            "true",
            "true",
            "true",
            "2",
        ]
    );
}

#[test]
fn p36_native_aot_mcp_and_http_serve() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::Stdio;

    let dir = TempDirGuard::new("p36_native_mcp_http");

    // --- Subtest A: Native AOT compile + stdio execution of examples/compare/mcp/mora/second_brain.mr ---
    let brain_mr = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join("compare")
        .join("mcp")
        .join("mora")
        .join("second_brain.mr");
    let brain_bin = dir.file("second_brain_native");
    let brain_db = dir.file("second_brain.db");

    let bld_brain = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&brain_mr)
        .arg("-o")
        .arg(&brain_bin)
        .output()
        .unwrap();
    assert!(
        bld_brain.status.success(),
        "second_brain native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&bld_brain.stdout),
        String::from_utf8_lossy(&bld_brain.stderr)
    );

    let mut child = Command::new(&brain_bin)
        .env("MORA_BRAIN_DB", &brain_db)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    {
        let mut stdin = child.stdin.take().unwrap();
        let messages = [
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"test","version":"1.0"}}}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"save_note","arguments":{"id":"n1","title":"SQLite Vector Store","body":"Store f32 blobs in SQLite database with vector search","tags":"sqlite,database,vector"}}}"#,
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"save_note","arguments":{"id":"n2","title":"Mora Native Compiler","body":"Compile Mora to fast C99 native binary","tags":"mora,compiler,binary"}}}"#,
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"search_notes","arguments":{"query":"sqlite database vector","k":1}}}"#,
        ];
        for m in messages {
            writeln!(stdin, "{}", m).unwrap();
        }
        stdin.flush().unwrap();
    }

    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "second_brain native exited {:?}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout_str = String::from_utf8(out.stdout).unwrap();
    let resp_lines: Vec<serde_json::Value> = stdout_str
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("bad JSON '{}': {}", l, e)))
        .collect();
    assert_eq!(resp_lines.len(), 5, "expected 5 JSON-RPC responses, got: {}", stdout_str);
    assert_eq!(resp_lines[0]["id"], 1);
    assert_eq!(resp_lines[0]["result"]["serverInfo"]["name"], "mora-second-brain");
    assert_eq!(resp_lines[1]["id"], 2);
    assert_eq!(resp_lines[1]["result"]["tools"].as_array().unwrap().len(), 2);
    assert_eq!(resp_lines[2]["id"], 3);
    assert_eq!(resp_lines[2]["result"]["structuredContent"]["saved_id"], "n1");
    assert_eq!(resp_lines[2]["result"]["structuredContent"]["total_notes"], 1);
    assert_eq!(resp_lines[3]["id"], 4);
    assert_eq!(resp_lines[3]["result"]["structuredContent"]["total_notes"], 2);
    assert_eq!(resp_lines[4]["id"], 5);
    assert_eq!(resp_lines[4]["result"]["structuredContent"]["top_title"], "SQLite Vector Store");

    // --- Subtest B: Native AOT http.serve with http.text, http.json, http.response, req.header, keep-alive ---
    let http_mr = dir.file("http_srv.mr");
    let http_bin = dir.file("http_srv_bin");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);

    let http_src = format!(
        r#"
schema Health {{
    ok: bool,
    path: str,
}}

fn handle(req: Request) -> Response {{
    if req.path == "/health" {{
        return http.json(200, Health {{ ok: true, path: req.path }})
    }}
    if req.path == "/echo" {{
        let tok = req.header("x-token")
        let msg = match http.query_param(req.query, "msg") {{
            Some(v) => v,
            None => "none",
        }}
        var hdrs: map[str, str] = {{ "X-Custom": "mora-native" }}
        return http.response(200, "text/plain; charset=utf-8", tok + ":" + msg, hdrs)
    }}
    return http.text(404, "not found")
}}

fn main() {{
    http.serve("{addr}", handle, 1)
}}
"#,
        addr = addr
    );
    fs::write(&http_mr, http_src).unwrap();

    let bld_http = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&http_mr)
        .arg("-o")
        .arg(&http_bin)
        .output()
        .unwrap();
    assert!(
        bld_http.status.success(),
        "http.serve native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&bld_http.stdout),
        String::from_utf8_lossy(&bld_http.stderr)
    );

    struct KillChild(std::process::Child);
    impl Drop for KillChild {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let srv = KillChild(
        Command::new(&http_bin)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    wait_for_port(port);

    let read_http_resp = |reader: &mut BufReader<std::net::TcpStream>| -> (String, std::collections::HashMap<String, String>, String) {
        let mut status_line = String::new();
        reader.read_line(&mut status_line).unwrap();
        let mut headers = std::collections::HashMap::new();
        let mut content_len = 0usize;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let t = line.trim();
            if t.is_empty() {
                break;
            }
            if let Some((k, v)) = t.split_once(':') {
                let kl = k.trim().to_ascii_lowercase();
                let vl = v.trim().to_string();
                if kl == "content-length" {
                    content_len = vl.parse::<usize>().unwrap();
                }
                headers.insert(kl, vl);
            }
        }
        let mut body_buf = vec![0u8; content_len];
        reader.read_exact(&mut body_buf).unwrap();
        (status_line, headers, String::from_utf8(body_buf).unwrap())
    };

    // Reuse a single TCP keep-alive socket across two requests!
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let req1 = format!(
        "GET /health HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: keep-alive\r\n\r\n",
        port
    );
    stream.write_all(req1.as_bytes()).unwrap();
    stream.flush().unwrap();

    let mut reader = BufReader::new(stream);
    let (st1, h1, b1) = read_http_resp(&mut reader);
    assert!(st1.starts_with("HTTP/1.1 200"), "unexpected status 1: {}", st1);
    assert_eq!(h1.get("content-type").map(String::as_str), Some("application/json"));
    let j1: serde_json::Value = serde_json::from_str(&b1).unwrap();
    assert_eq!(j1["ok"], true);
    assert_eq!(j1["path"], "/health");

    let req2 = format!(
        "GET /echo?msg=halo%20mora HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Token: secret\r\nConnection: close\r\n\r\n",
        port
    );
    reader.get_mut().write_all(req2.as_bytes()).unwrap();
    reader.get_mut().flush().unwrap();

    let (st2, h2, b2) = read_http_resp(&mut reader);
    assert!(st2.starts_with("HTTP/1.1 200"), "unexpected status 2: {}", st2);
    assert_eq!(h2.get("x-custom").map(String::as_str), Some("mora-native"));
    assert_eq!(b2, "secret:halo mora");
    drop(srv);
}
