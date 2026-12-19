// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

//! `http.request_ex` with `{"impersonate": ...}` (interpreter). The plumbing is tested against a local server
//! with a stand-in library: a tiny shared object that exports `curl_easy_impersonate` and pulls everything else
//! from the system libcurl. The real browser fingerprint needs libcurl-impersonate and is not checked here.
#![cfg(target_os = "linux")]

mod common;
use common::*;

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

const SHIM_C: &str = r#"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
int curl_easy_impersonate(void *h, const char *target, int default_headers) {
    (void)h;
    const char *log = getenv("SHIM_LOG");
    if (log) {
        FILE *f = fopen(log, "a");
        if (f) { fprintf(f, "%s %d\n", target, default_headers); fclose(f); }
    }
    return strcmp(target, "nope") == 0 ? 1 : 0;
}
"#;

fn build_shim(dir: &TempDirGuard) -> std::path::PathBuf {
    let c = dir.file("shim.c");
    let so = dir.file("shim.so");
    fs::write(&c, SHIM_C).unwrap();
    let out = Command::new("cc")
        // The shim uses no libcurl symbol; --as-needed (the Ubuntu default) would drop the dependency dlsym relies on.
        .args(["-shared", "-fPIC", "-Wl,--no-as-needed"])
        .arg(&c)
        .arg("-o")
        .arg(&so)
        .arg("-l:libcurl.so.4")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    so
}

fn handle(mut s: TcpStream, seen: Arc<Mutex<Vec<String>>>) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    let head_end = loop {
        let n = s.read(&mut chunk).unwrap_or(0);
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let want = head
        .lines()
        .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap()))
        .unwrap_or(0);
    while buf.len() < head_end + want {
        let n = s.read(&mut chunk).unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let body = String::from_utf8_lossy(&buf[head_end..]).to_string();
    seen.lock().unwrap().push(format!("{}BODY:{}", head, body));
    let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
    let reply = match path.as_str() {
        "/redir" => "HTTP/1.1 302 Found\r\nLocation: /ok\r\nConnection: close\r\nContent-Length: 0\r\n\r\n".to_string(),
        "/slow" => {
            std::thread::sleep(Duration::from_secs(2));
            "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 0\r\n\r\n".to_string()
        }
        _ => {
            let b = format!("got:{}", body);
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nSet-Cookie: a=1; Path=/\r\nSet-Cookie: b=2\r\nX-Dup: x\r\nX-Dup: y\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
                b.len(),
                b
            )
        }
    };
    let _ = s.write_all(reply.as_bytes());
}

fn serve() -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s2 = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let seen = s2.clone();
            std::thread::spawn(move || handle(stream, seen));
        }
    });
    (port, seen)
}

fn run(dir: &TempDirGuard, src: &str, lib: &std::path::Path, log: &std::path::Path) -> std::process::Output {
    let file = dir.file("p.mr");
    fs::write(&file, src).unwrap();
    Command::new(mora_bin())
        .arg("run")
        .arg(&file)
        .env("MORA_CURL_IMPERSONATE_LIB", lib)
        .env("SHIM_LOG", log)
        .output()
        .unwrap()
}

#[test]
fn impersonated_request_carries_method_headers_body_cookies_and_redirects() {
    let dir = TempDirGuard::new("http_imp");
    let shim = build_shim(&dir);
    let log = dir.file("shim.log");
    let (port, seen) = serve();
    let src = format!(
        r#"fn main() {{
    let a = http.request_ex("POST", "http://127.0.0.1:{port}/ok", {{"X-Test": "v1"}}, "payload", {{"impersonate": "chrome"}})
    let sc = a.header_all("set-cookie")
    print(str(a.status) + "|" + a.body + "|" + str(sc.len()) + "|" + sc[1] + "|" + a.header("x-dup") + "|" + a.header("content-type"))
    let b = http.request_ex("GET", "http://127.0.0.1:{port}/redir", {{}}, "", {{"impersonate": "chrome131"}})
    print(str(b.status))
    let c = http.request_ex("GET", "http://127.0.0.1:{port}/redir", {{}}, "", {{"impersonate": "chrome131", "follow_redirects": "false"}})
    print(str(c.status) + "|" + c.header("location"))
}}
"#
    );
    let out = run(&dir, &src, &shim, &log);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "200|got:payload|2|b=2|x, y|text/plain\n200\n302|/ok"
    );

    let seen = seen.lock().unwrap();
    let first = seen.iter().find(|r| r.starts_with("POST /ok ")).expect("POST /ok reached the server");
    assert!(first.to_ascii_lowercase().contains("x-test: v1"), "{first}");
    assert!(first.ends_with("BODY:payload"), "{first}");

    // "chrome" is an alias for a pinned target; any other name goes through unchanged, with the browser default headers on.
    let log = fs::read_to_string(&log).unwrap();
    assert!(log.contains("chrome152 1\n"), "{log}");
    assert!(log.contains("chrome131 1\n"), "{log}");
}

#[test]
fn native_binary_rejects_impersonate_instead_of_sending_a_plain_request() {
    let dir = TempDirGuard::new("http_imp_native");
    let (port, seen) = serve();
    let src = dir.file("n.mr");
    fs::write(
        &src,
        format!(
            r#"fn main() {{
    let r = http.request_ex("GET", "http://127.0.0.1:{port}/ok", {{}}, "", {{"impersonate": "chrome"}})
    print(str(r.status))
}}
"#
        ),
    )
    .unwrap();
    let exe = dir.file("n");
    let build = Command::new(mora_bin())
        .env("MORA_NATIVE_COMPILER", "rust")
        .args(["build", "--native"])
        .arg(&src)
        .arg("-o")
        .arg(&exe)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
    let out = Command::new(&exe).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("impersonate"), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(seen.lock().unwrap().is_empty(), "a plain request reached the server");
}

#[test]
fn impersonation_failures_are_errors_not_silent_plain_requests() {
    let dir = TempDirGuard::new("http_imp_err");
    let shim = build_shim(&dir);
    let log = dir.file("shim.log");
    let (port, seen) = serve();

    let unknown = format!(
        r#"fn main() {{
    let r = http.request_ex("GET", "http://127.0.0.1:{port}/ok", {{}}, "", {{"impersonate": "nope"}})
    print(str(r.status))
}}
"#
    );
    let out = run(&dir, &unknown, &shim, &log);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("nope"), "{}", String::from_utf8_lossy(&out.stderr));

    let missing = dir.file("no-such-lib.so");
    let plain = format!(
        r#"fn main() {{
    let r = http.request_ex("GET", "http://127.0.0.1:{port}/ok", {{}}, "", {{"impersonate": "chrome"}})
    print(str(r.status))
}}
"#
    );
    let out = run(&dir, &plain, &missing, &log);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("MORA_CURL_IMPERSONATE_LIB"), "{err}");

    let slow = format!(
        r#"fn main() {{
    let r = http.request_ex("GET", "http://127.0.0.1:{port}/slow", {{}}, "", {{"impersonate": "chrome", "timeout_ms": "300"}})
    print(str(r.status))
}}
"#
    );
    let out = run(&dir, &slow, &shim, &log);
    assert!(!out.status.success());

    // The unknown-target and missing-library runs never fell back to a plain request.
    let seen = seen.lock().unwrap();
    assert!(seen.iter().all(|r| !r.starts_with("GET /ok ")), "a plain request reached the server: {seen:?}");
}
