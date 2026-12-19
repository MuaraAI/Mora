// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

//! A peer that resets the connection is just a closed stream: `read`/`read_exact` return `None` in both backends.
#![cfg(unix)]

mod common;
use common::*;

#[test]
fn tcp_read_after_peer_reset_is_none_in_both_backends() {
    let dir = TempDirGuard::new("net_reset");
    let source = dir.file("reset.mr");
    let executable = dir.file("reset");
    for native in [false, true] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let server = std::thread::spawn(move || {
            let (sock, _) = listener.accept().unwrap();
            // Closing with unread client data makes the OS send RST instead of FIN.
            std::thread::sleep(Duration::from_millis(300));
            drop(sock);
        });
        fs::write(
            &source,
            format!(
                r#"fn main() {{
    let c = match net.tcp_connect_timeout("{addr}", 3000) {{
        Some(x) => x,
        None => {{
            print("connect failed")
            return
        }},
    }}
    let _ = c.write_bytes(bytes.from_str("unread data"))
    let a = match c.read_exact(1) {{
        Some(_) => "some",
        None => "none",
    }}
    let b = match c.read(10) {{
        Some(_) => "some",
        None => "none",
    }}
    print(a + " " + b)
}}
"#
            ),
        )
        .unwrap();
        let out = if native {
            let build = Command::new(mora_bin())
                .env("MORA_NATIVE_COMPILER", "rust")
                .args(["build", "--native"])
                .arg(&source)
                .arg("-o")
                .arg(&executable)
                .output()
                .unwrap();
            assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
            Command::new(&executable).output().unwrap()
        } else {
            Command::new(mora_bin()).arg("run").arg(&source).output().unwrap()
        };
        server.join().unwrap();
        assert!(out.status.success(), "native={native}: {}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "none none", "native={native}");
    }
}
