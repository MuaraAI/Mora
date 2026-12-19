// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

//! `net.tls_upgrade` must behave the same in the interpreter (rustls) and the native runtime (OpenSSL):
//! start-TLS on a live socket, verify the chain and the host name, never fall back to plaintext.
#![cfg(all(unix, feature = "tls"))]

mod common;
use common::*;

use tokio_rustls::rustls::pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer};
use tokio_rustls::rustls::{self, ServerConfig, ServerConnection, StreamOwned};

fn tls_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/tls")
}

/// Plain socket that answers a start-TLS request with `S`, then speaks TLS and echoes `pong:<line>`.
fn start_tls_server(connections: usize) -> (String, std::thread::JoinHandle<()>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_slice_iter(&fs::read(tls_dir().join("server.pem")).unwrap())
        .map(|c| c.unwrap())
        .collect();
    let key = PrivateKeyDer::from_pem_slice(&fs::read(tls_dir().join("server.key")).unwrap()).unwrap();
    let config = Arc::new(
        ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .unwrap(),
    );
    let handle = std::thread::spawn(move || {
        for _ in 0..connections {
            let (mut sock, _) = listener.accept().unwrap();
            sock.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut request = [0u8; 8];
            if sock.read_exact(&mut request).is_err() {
                continue;
            }
            sock.write_all(b"S").unwrap();
            let mut tls = StreamOwned::new(ServerConnection::new(config.clone()).unwrap(), sock);
            let mut line = Vec::new();
            let mut byte = [0u8; 1];
            while tls.read(&mut byte).map(|n| n == 1).unwrap_or(false) {
                line.push(byte[0]);
                if byte[0] == b'\n' {
                    break;
                }
            }
            if line.ends_with(b"\n") {
                let mut reply = b"pong:".to_vec();
                reply.extend_from_slice(&line);
                let _ = tls.write_all(&reply);
                let _ = tls.flush();
            }
        }
    });
    (addr, handle)
}

fn program(addr: &str, ca: &str) -> String {
    format!(
        r#"fn attempt(label: str, host: str, ca: str) {{
    let c = match net.tcp_connect_timeout("{addr}", 5000) {{
        Some(x) => x,
        None => {{
            print(label + " connect failed")
            return
        }},
    }}
    let _ = c.write_bytes(bytes.from_str("SSLREQ!!"))
    let first = match c.read_exact(1) {{
        Some(b) => bytes.read_u8(b, 0),
        None => -1,
    }}
    match net.tls_upgrade(c, host, ca) {{
        Ok(_) => {{
            let _ = c.write_bytes(bytes.from_str("ping\n"))
            let got = match c.read_exact(10) {{
                Some(b) => b.len(),
                None => -1,
            }}
            print(label + " first=" + str(first) + " tls ok reply=" + str(got))
        }},
        Err(_) => print(label + " first=" + str(first) + " tls err"),
    }}
}}

fn main() {{
    attempt("A", "localhost", "{ca}")
    attempt("B", "localhost", "")
    attempt("C", "wrong.example", "{ca}")
    attempt("D", "127.0.0.1", "{ca}")
}}
"#
    )
}

#[test]
fn tls_upgrade_verifies_chain_and_host_the_same_in_both_backends() {
    let dir = TempDirGuard::new("net_tls_upgrade");
    let source = dir.file("tls.mr");
    let executable = dir.file("tls");
    let ca = tls_dir().join("ca.pem");
    let want = "A first=83 tls ok reply=10\nB first=83 tls err\nC first=83 tls err\nD first=83 tls err\n";
    for native in [false, true] {
        let (addr, server) = start_tls_server(4);
        fs::write(&source, program(&addr, ca.to_str().unwrap())).unwrap();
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
            Command::new(&executable).env_remove("SSL_CERT_FILE").env_remove("SSL_CERT_DIR").output().unwrap()
        } else {
            Command::new(mora_bin()).arg("run").arg(&source).output().unwrap()
        };
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        server.join().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), want, "native={native}");
    }
}
