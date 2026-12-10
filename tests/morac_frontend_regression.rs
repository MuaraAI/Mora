// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

mod common;
use common::*;

#[test]
fn morac_rejects_overflow_and_duplicate_schema_fields() {
    let dir = TempDirGuard::new("morac_frontend_regression");
    let compiler = dir.file("morac");
    let build = Command::new(mora_bin())
        .args(["build", "--native", "-o"])
        .arg(&compiler)
        .arg(repo_path("compiler/src/main.mr"))
        .output()
        .expect("build morac");
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let cases = [
        ("fn main() { let x = 9223372036854775807 }", true, ""),
        (
            "fn main() { let x = 0009_223_372_036_854_775_807 }",
            true,
            "",
        ),
        (
            "fn main() { let x = 9223372036854775808 }",
            false,
            "melebihi i64",
        ),
        (
            "fn main() { let x = -9223372036854775808 }",
            false,
            "melebihi i64",
        ),
        (
            "fn main() { let x = 9_999_999_999_999_999_999_999_999 }",
            false,
            "melebihi i64",
        ),
        ("fn main() { let x = 9223372036854775808.0 }", true, ""),
        (
            "schema S { x: i64, x: i64 }\nfn main() {}",
            false,
            "duplicate field",
        ),
        ("schema S { x: i64, y: i64 }\nfn main() {}", true, ""),
    ];
    for (index, (source, expected, message)) in cases.iter().enumerate() {
        let input = dir.file(&format!("case_{index}.mr"));
        std::fs::write(&input, source).unwrap();
        let output = Command::new(&compiler)
            .arg("check")
            .arg(&input)
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.status.success(), *expected, "case {index}: {text}");
        assert!(text.contains(message), "case {index}: {text}");
    }
}
