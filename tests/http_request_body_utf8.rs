// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
// Request.body is a str: bytes that are not valid UTF-8 become U+FFFD in the interpreter and in native binaries alike.

mod common;
use common::*;

struct KillChild(Child);
impl Drop for KillChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Every shape the decoder has to agree on: lone continuation, truncated 3-byte sequence, overlong, surrogate, above U+10FFFF, valid.
const BODY: &[u8] = b"a\xff\xfeb\xe2\x82z\xc0\x80\xed\xa0\x80\xf4\x90\x80\x80\xc3\xa9\xf0\x9f\x98\x80\xf0\x9f";

fn post_bytes(port: u16, body: &[u8]) -> Vec<u8> {
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut request = format!(
        "POST /m HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    request.extend_from_slice(body);
    stream.write_all(&request).unwrap();
    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw);
    let at = raw.windows(4).position(|w| w == b"\r\n\r\n").expect("response head");
    raw[at + 4..].to_vec()
}

fn serve_and_post(native: bool) -> Vec<u8> {
    let dir = TempDirGuard::new("http_body_utf8");
    let source = dir.file("srv.mr");
    let port = free_port();
    fs::write(
        &source,
        format!(
            "fn handle(req: Request) -> Response {{\n    return http.text(200, req.body)\n}}\n\nfn main() {{\n    http.serve(\"127.0.0.1:{port}\", handle, 1)\n}}\n"
        ),
    )
    .unwrap();
    let child = if native {
        let binary = dir.file(&format!("srv{}", std::env::consts::EXE_SUFFIX));
        let build = Command::new(mora_bin())
            .env("MORA_NATIVE_COMPILER", "rust")
            .args(["build", "--native"])
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .output()
            .unwrap();
        assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
        Command::new(&binary).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap()
    } else {
        Command::new(mora_bin())
            .arg("run")
            .arg(&source)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    };
    let _server = KillChild(child);
    wait_for_port(port);
    post_bytes(port, BODY)
}

#[test]
fn invalid_utf8_request_body_becomes_replacement_characters_in_both_backends() {
    let expected = String::from_utf8_lossy(BODY).into_owned().into_bytes();
    assert_eq!(serve_and_post(false), expected, "interpreter");
    assert_eq!(serve_and_post(true), expected, "native");
}
