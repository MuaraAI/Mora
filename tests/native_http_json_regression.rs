// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
// A json.parse failure inside a native http.serve handler answers 400 and keeps the server alive.

mod common;
use common::*;

struct KillChild(Child);
impl Drop for KillChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn post(port: u16, body: &str) -> (String, String) {
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let request = format!(
        "POST /m HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    stream.write_all(request.as_bytes()).unwrap();
    let mut raw = String::new();
    let _ = stream.read_to_string(&mut raw);
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((raw.as_str(), ""));
    (head.lines().next().unwrap_or("").to_string(), body.to_string())
}

#[test]
fn native_http_serve_survives_wrongly_typed_json_body() {
    let dir = TempDirGuard::new("native_http_json");
    let source = dir.file("srv.mr");
    let binary = dir.file(&format!("srv{}", std::env::consts::EXE_SUFFIX));
    let port = free_port();
    fs::write(
        &source,
        format!(
            r#"
schema Msg {{
    messages: list[str],
}}

fn handle(req: Request) -> Response {{
    let m = json.parse(req.body, Msg)
    return http.text(200, "ok:" + str(len(m.messages)))
}}

fn main() {{
    http.serve("127.0.0.1:{port}", handle, 1)
}}
"#
        ),
    )
    .unwrap();
    let build = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&source)
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));

    let mut server = KillChild(
        Command::new(&binary)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    wait_for_port(port);

    assert_eq!(post(port, r#"{"messages":["a","b"]}"#).1, "ok:2");
    let (status, body) = post(port, r#"{"messages":"not a list"}"#);
    assert!(status.starts_with("HTTP/1.1 400"), "status: {status:?}");
    let parsed: Value = serde_json::from_str(&body).expect("error body is JSON");
    assert!(parsed["error"].as_str().is_some_and(|e| !e.is_empty()));

    // The same process keeps serving, including after a second bad body.
    assert!(post(port, "{").0.starts_with("HTTP/1.1 400"));
    assert_eq!(post(port, r#"{"messages":[]}"#).1, "ok:0");
    assert!(server.0.try_wait().unwrap().is_none(), "server exited");
}

#[test]
fn native_http_serve_drops_idle_connections() {
    let dir = TempDirGuard::new("native_http_idle");
    let source = dir.file("srv.mr");
    let binary = dir.file(&format!("srv{}", std::env::consts::EXE_SUFFIX));
    let port = free_port();
    fs::write(
        &source,
        format!(
            "fn handle(req: Request) -> Response {{\n    return http.text(200, \"ok\")\n}}\n\nfn main() {{\n    http.serve(\"127.0.0.1:{port}\", handle, 1)\n}}\n"
        ),
    )
    .unwrap();
    let build = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&source)
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
    let _server = KillChild(
        Command::new(&binary).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap(),
    );
    wait_for_port(port);

    // A half-sent request must be closed by the server (slow-loris guard).
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(40))).unwrap();
    stream.write_all(b"GET / HTT").unwrap();
    let started = Instant::now();
    let mut buf = [0u8; 16];
    assert_eq!(stream.read(&mut buf).unwrap(), 0, "server should close the idle socket");
    assert!(started.elapsed() < Duration::from_secs(38));
    assert!(post(port, "x").0.starts_with("HTTP/1.1 200"));
}

#[test]
fn native_http_serve_workers_handle_slow_requests_in_parallel() {
    let dir = TempDirGuard::new("native_http_workers");
    let source = dir.file("srv.mr");
    let binary = dir.file(&format!("srv{}", std::env::consts::EXE_SUFFIX));
    let port = free_port();
    fs::write(
        &source,
        format!(
            "fn handle(req: Request) -> Response {{\n    time.sleep_ms(500)\n    return http.text(200, \"ok\")\n}}\n\nfn main() {{\n    http.serve(\"127.0.0.1:{port}\", handle, 4)\n}}\n"
        ),
    )
    .unwrap();
    let build = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&source)
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
    let _server = KillChild(
        Command::new(&binary).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap(),
    );
    wait_for_port(port);

    let started = Instant::now();
    let clients: Vec<_> = (0..4)
        .map(|_| std::thread::spawn(move || post(port, "x").0))
        .collect();
    for c in clients {
        assert!(c.join().unwrap().starts_with("HTTP/1.1 200"));
    }
    // One loop would need at least 4 x 500 ms = 2000 ms; four loops overlap. The margin absorbs a busy CI runner.
    assert!(started.elapsed() < Duration::from_millis(1900), "took {:?}", started.elapsed());
}
