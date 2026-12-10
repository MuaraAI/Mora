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
        (
            "fn f(x: i64, x: i64) -> i64 { return x }\nfn main() {}",
            false,
            "duplicate parameter",
        ),
        (
            "schema S { v: i64 }\nimpl S { fn m(self, x: i64, x: i64) -> i64 { return x } }\nfn main() {}",
            false,
            "duplicate parameter",
        ),
        ("enum E { A, A }\nfn main() {}", false, "duplicate variant"),
        ("extern fn main()", false, "extern fn main"),
        (
            "fn main() { defer { return } }",
            false,
            "tidak diizinkan di dalam defer",
        ),
        (
            "fn f(v: Option[i64]) -> Option[i64] { defer { let x = v? } return Some(1) }\nfn main() {}",
            false,
            "tidak diizinkan di dalam defer",
        ),
        (
            "enum Wrap[T] { W(T) }\nfn main() {}",
            false,
            "expected",
        ),
        (
            "trait Printable { fn render(self) -> str }\nschema User { name: str }\nimpl Printable for User { fn render(self) -> str { return self.name } }\nschema Box[T] { value: T }\nimpl[T: Printable] Box[T] { fn show(self) -> str { return self.value.render() } }\nfn main() { let a: Box[i64] = Box[i64] { value: 1 } }",
            true,
            "",
        ),
        (
            "fn main() {\n    let x = 1\n    let y = match x { 1 => 0, 1 => 1 }\n}",
            false,
            "duplicate integer match arm",
        ),
        (
            "fn main() {\n    let x = \"a\"\n    let y = match x { \"a\" => 0, \"a\" => 1 }\n}",
            false,
            "duplicate string match arm",
        ),
        (
            "fn f(v: Option[list[i64]]) -> Option[i64] {\n defer { let n = (v?)[0] }\n return Some(1)\n}\nfn main() {}",
            false,
            "tidak diizinkan di dalam defer",
        ),
        (
            "fn f(v: Option[list[i64]]) -> Option[i64] {\n defer { let n = (v?).len() }\n return Some(1)\n}\nfn main() {}",
            false,
            "tidak diizinkan di dalam defer",
        ),
        (
            "fn f[T](x: T, x: T) -> T { return x }\nfn main() {}",
            false,
            "duplicate parameter",
        ),
        (
            "schema Box[T] { value: T }\nimpl[T: Missing] Box[T] { fn get(self) -> T { return self.value } }\nfn main() { let b: Box[i64] = Box[i64] { value: 1 } }",
            false,
            "Missing",
        ),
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
