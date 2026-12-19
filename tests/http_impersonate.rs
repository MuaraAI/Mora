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

fn run(dir: &TempDirGuard, src: &str, lib: &std::path::Path, log: &std::path::Path, native: bool) -> std::process::Output {
    let file = dir.file("p.mr");
    fs::write(&file, src).unwrap();
    let mut cmd = if native {
        let exe = dir.file("p_bin");
        let build = Command::new(mora_bin())
            .env("MORA_NATIVE_COMPILER", "rust")
            .args(["build", "--native"])
            .arg(&file)
            .arg("-o")
            .arg(&exe)
            .output()
            .unwrap();
        assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
        Command::new(exe)
    } else {
        let mut c = Command::new(mora_bin());
        c.arg("run").arg(&file);
        c
    };
    cmd.env("MORA_CURL_IMPERSONATE_LIB", lib).env("SHIM_LOG", log).output().unwrap()
}

#[test]
fn impersonated_request_carries_method_headers_body_cookies_and_redirects_in_both_backends() {
    let dir = TempDirGuard::new("http_imp");
    let shim = build_shim(&dir);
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
    for native in [false, true] {
        let label = if native { "native" } else { "interpreter" };
        let log = dir.file(&format!("shim_{label}.log"));
        seen.lock().unwrap().clear();
        let out = run(&dir, &src, &shim, &log, native);
        assert!(out.status.success(), "{label}: {}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "200|got:payload|2|b=2|x, y|text/plain\n200\n302|/ok",
            "{label}"
        );

        let seen = seen.lock().unwrap();
        let first = seen.iter().find(|r| r.starts_with("POST /ok ")).expect("POST /ok reached the server");
        assert!(first.to_ascii_lowercase().contains("x-test: v1"), "{label}: {first}");
        assert!(first.ends_with("BODY:payload"), "{label}: {first}");

        // "chrome" is an alias for a pinned target; any other name goes through unchanged, with the browser default headers on.
        let log = fs::read_to_string(&log).unwrap();
        assert!(log.contains("chrome152 1\n"), "{label}: {log}");
        assert!(log.contains("chrome131 1\n"), "{label}: {log}");
    }
}

#[test]
fn impersonation_failures_are_errors_not_silent_plain_requests_in_both_backends() {
    let dir = TempDirGuard::new("http_imp_err");
    let shim = build_shim(&dir);
    let log = dir.file("shim.log");
    let (port, seen) = serve();
    let missing = dir.file("no-such-lib.so");

    let program = |target: &str, extra: &str, path: &str| {
        format!(
            r#"fn main() {{
    let r = http.request_ex("GET", "http://127.0.0.1:{port}/{path}", {{}}, "", {{"impersonate": "{target}"{extra}}})
    print(str(r.status))
}}
"#
        )
    };
    for native in [false, true] {
        let label = if native { "native" } else { "interpreter" };

        let out = run(&dir, &program("nope", "", "ok"), &shim, &log, native);
        assert!(!out.status.success(), "{label}: unknown target");
        assert!(String::from_utf8_lossy(&out.stderr).contains("nope"), "{label}: {}", String::from_utf8_lossy(&out.stderr));

        let out = run(&dir, &program("chrome", "", "ok"), &missing, &log, native);
        assert!(!out.status.success(), "{label}: missing library");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("MORA_CURL_IMPERSONATE_LIB"), "{label}: {err}");

        let out = run(&dir, &program("chrome", r#", "timeout_ms": "300""#, "slow"), &shim, &log, native);
        assert!(!out.status.success(), "{label}: timeout");
    }

    // The unknown-target and missing-library runs never fell back to a plain request.
    let seen = seen.lock().unwrap();
    assert!(seen.iter().all(|r| !r.starts_with("GET /ok ")), "a plain request reached the server: {seen:?}");
}
