// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
// ASCII hex escape sequences (\x00-\x7f) work consistently in run, --vm, and --native.

mod common;
use common::*;

const SRC: &str = r#"fn main() {
    let esc = "\x1b[31mhi\x1B[0m"
    print(str(len(esc)) + ":" + esc)
    print("\x41\x42\x43")
    print(str(str.byte_at("\x1b", 0)) + "," + str(str.byte_at("\x7f", 0)))
}
"#;

const EXPECTED: &str = "11:\x1b[31mhi\x1b[0m\nABC\n27,127\n";

#[test]
fn hex_escape_parity_across_backends() {
    let dir = TempDirGuard::new("hex_escape_parity");
    let source = dir.file("p.mr");
    fs::write(&source, SRC).unwrap();

    let interp = Command::new(mora_bin())
        .arg("run")
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        interp.status.success(),
        "run: {}",
        String::from_utf8_lossy(&interp.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&interp.stdout), EXPECTED, "run");

    let vm = Command::new(mora_bin())
        .args(["run", "--vm"])
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        vm.status.success(),
        "vm: {}",
        String::from_utf8_lossy(&vm.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&vm.stdout), EXPECTED, "vm");

    let binary = dir.file(&format!("p{}", std::env::consts::EXE_SUFFIX));
    let build = Command::new(mora_bin())
        .env("MORA_NATIVE_COMPILER", "rust")
        .args(["build", "--native"])
        .arg(&source)
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "native build: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let native = Command::new(&binary).output().unwrap();
    assert!(native.status.success(), "native run");
    assert_eq!(String::from_utf8_lossy(&native.stdout), EXPECTED, "native");
}
