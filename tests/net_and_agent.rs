// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

mod common;
#[allow(unused_imports)]
use common::*;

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
    assert!(
        nat_out.status.success(),
        "native build failed: {}",
        String::from_utf8_lossy(&nat_out.stderr)
    );
    let nat_run = Command::new(&nat_bin).output().unwrap();
    assert!(
        nat_run.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&nat_run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&nat_run.stdout), "PHASE4_CHAN_SELECT_OK\n");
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

    // 3. --vm rejects concurrency/IPC/signal_chan cleanly, while --native compiles it!
    let vm_out = Command::new(mora_bin())
        .args(["run", "--vm"])
        .arg(&daemon_mr)
        .output()
        .unwrap();
    assert!(!vm_out.status.success());
    let vm_err = String::from_utf8_lossy(&vm_out.stderr);
    assert!(
        vm_err.contains("E0401") || vm_err.contains("E0501"),
        "expected E0401/E0501 on --vm, got: {}",
        vm_err
    );

    let nat_daemon = dir.file("unix_daemon_native");
    let nat_out = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&daemon_mr)
        .arg("-o")
        .arg(&nat_daemon)
        .output()
        .unwrap();
    assert!(
        nat_out.status.success(),
        "expected unix_daemon.mr to compile with --native, got:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&nat_out.stdout),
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
fn p53_http_sse_response_and_socks5_proxy_interpreter() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    let target_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let target_port = target_listener.local_addr().unwrap().port();
    target_listener.set_nonblocking(true).unwrap();

    let socks_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let socks_port = socks_listener.local_addr().unwrap().port();
    socks_listener.set_nonblocking(true).unwrap();

    let stop = Arc::new(AtomicBool::new(false));
    let stop_t = stop.clone();
    let t_handle = std::thread::spawn(move || {
        while !stop_t.load(Ordering::Relaxed) {
            match target_listener.accept() {
                Ok((mut s, _)) => {
                    let _ = s.set_nonblocking(false);
                    let mut buf = [0u8; 2048];
                    let n = s.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    if req.starts_with("GET /upstream-sse ") {
                        let body = "event: up\ndata: u1\n\ndata: u2\n\n";
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = s.write_all(resp.as_bytes());
                    } else {
                        let body = "socks5-ok";
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = s.write_all(resp.as_bytes());
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });

    let stop_s = stop.clone();
    let s_handle = std::thread::spawn(move || {
        while !stop_s.load(Ordering::Relaxed) {
            match socks_listener.accept() {
                Ok((mut c, _)) => {
                    let _ = c.set_nonblocking(false);
                    let mut g = [0u8; 3];
                    if c.read_exact(&mut g).is_err() || g[0] != 0x05 {
                        continue;
                    }
                    let _ = c.write_all(&[0x05, 0x00]);
                    let mut hdr = [0u8; 4];
                    if c.read_exact(&mut hdr).is_err() {
                        continue;
                    }
                    let host = match hdr[3] {
                        0x03 => {
                            let mut lb = [0u8; 1];
                            if c.read_exact(&mut lb).is_err() {
                                continue;
                            }
                            let mut hb = vec![0u8; lb[0] as usize];
                            if c.read_exact(&mut hb).is_err() {
                                continue;
                            }
                            String::from_utf8_lossy(&hb).into_owned()
                        }
                        0x01 => {
                            let mut ip = [0u8; 4];
                            if c.read_exact(&mut ip).is_err() {
                                continue;
                            }
                            format!("{}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3])
                        }
                        _ => continue,
                    };
                    let mut pb = [0u8; 2];
                    if c.read_exact(&mut pb).is_err() {
                        continue;
                    }
                    let port = u16::from_be_bytes(pb);
                    if let Ok(mut up) = std::net::TcpStream::connect((host.as_str(), port)) {
                        let _ = c.write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0, 0]);
                        let mut c2 = c.try_clone().unwrap();
                        let mut u2 = up.try_clone().unwrap();
                        let t1 = std::thread::spawn(move || {
                            let _ = std::io::copy(&mut c2, &mut up);
                            let _ = up.shutdown(std::net::Shutdown::Write);
                        });
                        let _ = std::io::copy(&mut u2, &mut c);
                        let _ = c.shutdown(std::net::Shutdown::Write);
                        let _ = t1.join();
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });

    let srv_port = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };

    let dir = TempDirGuard::new("p53_interp");
    let mr_path = dir.file("p53.mr");
    let code = format!(
        r#"
fn produce_direct(ch: chan[map[str, str]]) -> i64 {{
    ch.send({{"event": "tick", "id": "1", "data": "d1"}})
    ch.send({{"data": "d2"}})
    ch.close()
    return 0
}}

fn forward_sse(up: chan[map[str, str]], out_ch: chan[map[str, str]]) -> i64 {{
    while true {{
        match up.recv() {{
            Some(ev) => {{ out_ch.send(ev) }},
            None => {{ break }},
        }}
    }}
    out_ch.close()
    return 0
}}

fn handler(req: Request) -> Response {{
    if req.path == "/stream" {{
        let ch: chan[map[str, str]] = chan(8)
        let _t = spawn produce_direct(ch)
        return http.sse_response(ch, 200, {{"X-Stream": "live"}})
    }}
    if req.path == "/proxy-sse" {{
        let up = http.sse("http://127.0.0.1:{target_port}/upstream-sse", {{"X-Test": "1"}})
        let out_ch: chan[map[str, str]] = chan(8)
        let _t = spawn forward_sse(up, out_ch)
        return http.sse_response(out_ch)
    }}
    return http.response(200, "text/plain", "healthy")
}}

fn serve_bg(addr: str) -> i64 {{
    http.serve(addr, handler)
    return 0
}}

fn main() {{
    let rx = http.request_ex("GET", "http://127.0.0.1:{target_port}/target", {{"X-Test": "1"}}, "", {{"proxy": "socks5://127.0.0.1:{socks_port}", "timeout_ms": "5000"}})
    let _srv = spawn serve_bg("127.0.0.1:{srv_port}")
    time.sleep_ms(120)

    let ev1 = http.sse("http://127.0.0.1:{srv_port}/stream", {{"X-Test": "1"}})
    var s1 = ""
    while true {{
        match ev1.recv() {{
            Some(m) => {{ s1 = s1 + m.get("event", "message") + ":" + m.get("data", "") + ";" }},
            None => {{ break }},
        }}
    }}

    let ev2 = http.sse("http://127.0.0.1:{srv_port}/proxy-sse", {{"X-Test": "1"}})
    var s2 = ""
    while true {{
        match ev2.recv() {{
            Some(m) => {{ s2 = s2 + m.get("event", "message") + ":" + m.get("data", "") + ";" }},
            None => {{ break }},
        }}
    }}

    let h = http.request("GET", "http://127.0.0.1:{srv_port}/health")
    print(str(rx.status) + "|" + rx.body + "|" + s1 + "|" + s2 + "|" + str(h.status) + "|" + h.body)
    os.exit(0)
}}
"#,
        target_port = target_port,
        socks_port = socks_port,
        srv_port = srv_port
    );
    fs::write(&mr_path, code).unwrap();

    let out = Command::new(mora_bin())
        .args(["run"])
        .arg(&mr_path)
        .output()
        .unwrap();

    stop.store(true, Ordering::Relaxed);
    let _ = t_handle.join();
    let _ = s_handle.join();

    assert!(
        out.status.success(),
        "p53 interp failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "200|socks5-ok|tick:d1;message:d2;|up:u1;message:u2;|200|healthy\n"
    );
}

#[test]
fn p60_openai_9router_gateway_compat() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop);

    let handle = std::thread::spawn(move || {
        while !stop_srv.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let resp = if req.contains("\"bad-key\"") {
                        "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: 31\r\nConnection: close\r\n\r\n{\"error\":{\"message\":\"bad key\"}}"
                    } else if req.contains("\"rate-limit\"") {
                        "HTTP/1.1 429 Too Many Requests\r\nContent-Type: application/json\r\nRetry-After: 1\r\nContent-Length: 34\r\nConnection: close\r\n\r\n{\"error\":{\"message\":\"rate limit\"}}"
                    } else if req.contains("\"server-err\"") {
                        "HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\nContent-Length: 34\r\nConnection: close\r\n\r\n{\"error\":{\"message\":\"unavailable\"}}"
                    } else if req.contains("\"stream\":true") {
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"hi \"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"9router\"}}]}\n\ndata: [DONE]\n\n"
                    } else {
                        let body = r#"{"id":"chatcmpl-9r","model":"combo-fast","choices":[{"index":0,"message":{"role":"assistant","content":"{\"ok\":true,\"note\":\"gateway-ok\"}"},"finish_reason":"stop"}],"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15}}"#;
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = stream.write_all(hdr.as_bytes());
                        let _ = stream.flush();
                        continue;
                    };
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.flush();
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });

    let dir = std::env::temp_dir().join("mora_p60_9router_compat");
    let _ = fs::create_dir_all(&dir);
    let mr_path = dir.join("compat.mr");
    let code = r#"
schema Reply {
    ok: bool
    note: str
}

fn main() {
    let ans: Reply = llm.ask("hello", Reply)
    let streamed = llm.stream("stream-me")
    var e401 = "none"
    try {
        let _x = llm.ask("bad-key")
    } catch e {
        e401 = e.kind
    }
    var e429 = "none"
    try {
        let _y = llm.ask("rate-limit")
    } catch e {
        e429 = e.kind
    }
    print(str(ans.ok) + "|" + ans.note + "|" + streamed + "|" + e401 + "|" + e429)
}
"#;
    fs::write(&mr_path, code).unwrap();

    let out = Command::new(mora_bin())
        .args(["run"])
        .arg(&mr_path)
        .env("MORA_LLM_BASE_URL", format!("http://127.0.0.1:{}/v1", port))
        .env("MORA_LLM_API_KEY", "test-9router-key")
        .env("MORA_LLM_MAX_RETRIES", "0")
        .output()
        .unwrap();

    stop.store(true, Ordering::Relaxed);
    let _ = handle.join();

    assert!(
        out.status.success(),
        "p60 failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "hi 9routertrue|gateway-ok|hi 9router|llm|llm"
    );
}

#[test]
fn p75_url_and_net_recon_e2e() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();

    let handle = std::thread::spawn(move || {
        if let Ok((mut sock, _)) = listener.accept() {
            let mut req = [0u8; 1024];
            let _ = sock.read(&mut req);

            // Synthetic TLS 1.2 ServerHello + ALPN ("h2") + 1 Certificate
            let mut sh_body = Vec::new();
            sh_body.extend_from_slice(&0x0303u16.to_be_bytes());
            sh_body.extend_from_slice(&[0x22; 32]);
            sh_body.push(0);
            sh_body.extend_from_slice(&0xc02fu16.to_be_bytes());
            sh_body.push(0);
            sh_body.extend_from_slice(&9u16.to_be_bytes());
            sh_body.extend_from_slice(&0x0010u16.to_be_bytes());
            sh_body.extend_from_slice(&5u16.to_be_bytes());
            sh_body.extend_from_slice(&3u16.to_be_bytes());
            sh_body.push(2);
            sh_body.extend_from_slice(b"h2");

            let mut hs = vec![0x02, 0, 0, sh_body.len() as u8];
            hs.extend_from_slice(&sh_body);

            hs.push(0x0b);
            hs.push(0);
            hs.push(0);
            hs.push(8);
            hs.extend_from_slice(&[0, 0, 5]);
            hs.extend_from_slice(&[0, 0, 2]);
            hs.extend_from_slice(&[0x30, 0x00]);

            let mut rec = Vec::new();
            rec.push(0x16);
            rec.extend_from_slice(&0x0303u16.to_be_bytes());
            rec.extend_from_slice(&(hs.len() as u16).to_be_bytes());
            rec.extend_from_slice(&hs);

            let _ = sock.write_all(&rec);
            let _ = sock.flush();
        }
    });

    let tmp_dir = std::env::temp_dir().join(format!("mora_p75_recon_{}", std::process::id()));
    let _ = fs::create_dir_all(&tmp_dir);
    let mr_path = tmp_dir.join("recon.mr");

    let code = format!(
        r#"fn main() {{
    let u = url.parse("https://admin:pw@api.example.com:8443/v1/items?a=1&b=hello%20world#top")
    let enc = url.encode("hi there/1")
    let dec = url.decode(enc)
    let qs = url.build_query({{ "k": "v 1", "z": "2" }})
    var url_err = "none"
    try {{
        let _bad = url.parse("no-scheme")
    }} catch e {{
        url_err = e.kind
    }}
    let ips = net.dns_lookup("localhost", "A")
    let tls = net.tls_connect("127.0.0.1", {port}, "example.com", ["h2", "http/1.1"])
    print(u["scheme"] + "|" + u["host"] + "|" + u["port"] + "|" + u["path"] + "|" + dec + "|" + qs + "|" + url_err + "|" + ips[0] + "|" + tls["version"] + "|" + tls["alpn"] + "|" + tls["cert_count"] + "|" + tls["sni"])
}}
"#,
        port = port
    );
    fs::write(&mr_path, code).unwrap();

    let out = Command::new(mora_bin())
        .args(["run"])
        .arg(&mr_path)
        .output()
        .unwrap();

    let _ = handle.join();
    let _ = fs::remove_dir_all(&tmp_dir);

    assert!(
        out.status.success(),
        "p75 failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "https|api.example.com|8443|/v1/items|hi there/1|k=v%201&z=2|url|127.0.0.1|TLSv1.2|h2|1|example.com"
    );
}

#[test]
fn p76_llm_decide_and_calibrate_e2e() {
    let dir = TempDirGuard::new("p76_decide");
    let app_mr = dir.file("decide.mr");
    let code = r#"
enum Sentiment {
    Positive
    Negative
    Neutral
}

fn main() {
    let d = llm.decide("produk ini bagus sekali", Sentiment)
    let reconf = d.with_temperature(1.0)
    let b = llm.decide("apakah ini spam?", bool)
    let many = llm.decide_many("konteks toko", ["apakah bagus?", "apakah jelek?"], Sentiment)
    let top = d.top_k(1)
    let probs = calibrate.softmax([2.0, 1.0, 0.0])
    let line = str(d.value) + "|" + str(d.confidence) + "|" + str(d.is_confident(0.5)) + "|" + str(d.entropy() > 0.0) + "|" + str(reconf.confidence) + "|" + str(b.value) + "|" + str(len(many)) + "|" + top[0] + "|" + str(probs[0])
    print(line)
}
"#;
    fs::write(&app_mr, code).unwrap();

    let srv = MockServer::start(MockMode::Decide, "sk-p76-test");
    let out = Command::new(mora_bin())
        .args(["run"])
        .arg(&app_mr)
        .env("MORA_LLM_BASE_URL", &srv.base_url)
        .env("MORA_LLM_API_KEY", "sk-p76-test")
        .env("MORA_LLM_MAX_RETRIES", "0")
        .output()
        .unwrap();

    assert!(
        out.status.success(),
        "p76 failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let parts: Vec<&str> = stdout.trim().split('|').collect();
    assert_eq!(parts.len(), 9, "unexpected p76 output: {}", stdout);
    assert_eq!(parts[0], "Sentiment::Positive");
    assert_eq!(parts[1], "0.8");
    assert_eq!(parts[2], "true");
    assert_eq!(parts[3], "true");
    assert_eq!(parts[4], "0.8");
    assert_eq!(parts[5], "true");
    assert_eq!(parts[6], "2");
    assert_eq!(parts[7], "Positive");
    let p0: f64 = parts[8].parse().unwrap();
    assert!((p0 - 0.6652409557748218).abs() < 1e-12, "softmax p0 = {}", p0);
    // decide + decide_many must each be a single pass against the mock.
    assert_eq!(srv.chat_calls.load(Ordering::SeqCst), 3);
}

