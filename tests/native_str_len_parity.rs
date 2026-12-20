// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
// len(str) counts characters, not bytes, in the interpreter and in native binaries alike.

mod common;
use common::*;

const SRC: &str = "fn count(s: str) -> i64 { return len(s) }\n\nfn main() {\n    let e = \"é\"\n    let smile = \"😀\"\n    print(count(\"\"))\n    print(count(\"a\"))\n    print(count(e))\n    print(count(smile))\n    print(count(\"a\" + e + smile))\n    print((e + smile).len())\n}\n";

// e-acute is 2 bytes and the smiley is 4 bytes, so a byte count would print 0 1 2 4 7 6.
const EXPECTED: &str = "0\n1\n1\n1\n3\n2\n";

#[test]
fn str_len_counts_characters_in_both_backends() {
    let dir = TempDirGuard::new("str_len_parity");
    let source = dir.file("p.mr");
    fs::write(&source, SRC).unwrap();

    let interp = Command::new(mora_bin()).arg("run").arg(&source).output().unwrap();
    assert!(interp.status.success(), "{}", String::from_utf8_lossy(&interp.stderr));
    assert_eq!(String::from_utf8_lossy(&interp.stdout), EXPECTED, "interpreter");

    let binary = dir.file(&format!("p{}", std::env::consts::EXE_SUFFIX));
    let build = Command::new(mora_bin())
        .env("MORA_NATIVE_COMPILER", "rust")
        .args(["build", "--native"])
        .arg(&source)
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
    let native = Command::new(&binary).output().unwrap();
    assert!(native.status.success());
    assert_eq!(String::from_utf8_lossy(&native.stdout), EXPECTED, "native");
}
