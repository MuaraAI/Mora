// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

mod common;
use common::*;

#[test]
fn tensor_string_matches_all_backends_and_survives_return() {
    let dir = TempDirGuard::new("tensor_str_parity");
    let source = dir.file("tensor_str.mr");
    let binary = dir.file(&format!("tensor_str{}", std::env::consts::EXE_SUFFIX));
    fs::write(
        &source,
        r#"
fn describe() -> str {
    let t = ones(2, 4) * 2.5
    return str(t)
}
fn main() {
    let saved = describe()
    let other = str(zeros(3))
    print(saved)
    print(other)
    print(str(ones(2, 2) * -1.25))
    print(str(zeros(1) / 0.0))
    print(str(ones(1) / 0.0))
    print(str((ones(1) * -1.0) / 0.0))
}
"#,
    )
    .unwrap();
    let run = |vm: bool| {
        let mut cmd = Command::new(mora_bin());
        cmd.arg("run").arg(&source);
        if vm {
            cmd.arg("--vm");
        }
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    let expected = run(false);
    assert_eq!(run(true), expected);
    let build = Command::new(mora_bin())
        .arg("build")
        .arg(&source)
        .arg("--native")
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let native = Command::new(binary).output().unwrap();
    assert!(
        native.status.success(),
        "{}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(native.stdout, expected);
}
