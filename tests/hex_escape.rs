// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
// ASCII hex escape sequences (\x00-\x7f) work consistently in run, --vm, and --native.

mod common;
use common::*;

const SRC_COMMON: &str = r#"fn main() {
    let esc = "\x1b[31mhi\x1B[0m"
    print(str(len(esc)) + ":" + esc)
    print("\x41\x42\x43")
}
"#;

const EXPECTED_COMMON: &str = "11:\x1b[31mhi\x1b[0m\nABC\n";

const SRC_BYTES: &str = r#"fn main() {
    print(str(str.byte_at("\x1b", 0)) + "," + str(str.byte_at("\x7f", 0)))
}
"#;

const EXPECTED_BYTES: &str = "27,127\n";

#[test]
fn hex_escape_parity_across_backends() {
    let dir = TempDirGuard::new("hex_escape_parity");
    let common_src = dir.file("common.mr");
    fs::write(&common_src, SRC_COMMON).unwrap();

    let interp = Command::new(mora_bin())
        .arg("run")
        .arg(&common_src)
        .output()
        .unwrap();
    assert!(
        interp.status.success(),
        "run: {}",
        String::from_utf8_lossy(&interp.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&interp.stdout), EXPECTED_COMMON, "run");

    let vm = Command::new(mora_bin())
        .args(["run", "--vm"])
        .arg(&common_src)
        .output()
        .unwrap();
    assert!(
        vm.status.success(),
        "vm: {}",
        String::from_utf8_lossy(&vm.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&vm.stdout), EXPECTED_COMMON, "vm");

    let common_bin = dir.file(&format!("common{}", std::env::consts::EXE_SUFFIX));
    let build = Command::new(mora_bin())
        .env("MORA_NATIVE_COMPILER", "rust")
        .args(["build", "--native"])
        .arg(&common_src)
        .arg("-o")
        .arg(&common_bin)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "native build: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let native = Command::new(&common_bin).output().unwrap();
    assert!(native.status.success(), "native run");
    assert_eq!(String::from_utf8_lossy(&native.stdout), EXPECTED_COMMON, "native");

    // str.byte_at is not implemented in --vm, so check exact byte values in run and --native.
    let bytes_src = dir.file("bytes.mr");
    fs::write(&bytes_src, SRC_BYTES).unwrap();

    let interp_b = Command::new(mora_bin())
        .arg("run")
        .arg(&bytes_src)
        .output()
        .unwrap();
    assert!(
        interp_b.status.success(),
        "run bytes: {}",
        String::from_utf8_lossy(&interp_b.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&interp_b.stdout), EXPECTED_BYTES, "run bytes");

    let bytes_bin = dir.file(&format!("bytes{}", std::env::consts::EXE_SUFFIX));
    let build_b = Command::new(mora_bin())
        .env("MORA_NATIVE_COMPILER", "rust")
        .args(["build", "--native"])
        .arg(&bytes_src)
        .arg("-o")
        .arg(&bytes_bin)
        .output()
        .unwrap();
    assert!(
        build_b.status.success(),
        "native bytes build: {}",
        String::from_utf8_lossy(&build_b.stderr)
    );
    let native_b = Command::new(&bytes_bin).output().unwrap();
    assert!(native_b.status.success(), "native bytes run");
    assert_eq!(String::from_utf8_lossy(&native_b.stdout), EXPECTED_BYTES, "native bytes");
}
