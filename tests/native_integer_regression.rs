// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

mod common;
use common::*;

fn run_case(expr: &str, expected: Result<&str, &str>) {
    let dir = TempDirGuard::new("native_integer");
    let source = dir.file("case.mr");
    let executable = dir.file(&format!("case{}", std::env::consts::EXE_SUFFIX));
    fs::write(&source, format!("fn main() {{\n    print({expr})\n}}\n")).unwrap();
    let build = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&source)
        .arg("-o")
        .arg(&executable)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let result = Command::new(&executable).output().unwrap();
    match expected {
        Ok(value) => {
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            assert_eq!(String::from_utf8_lossy(&result.stdout).trim(), value);
        }
        Err(message) => {
            assert!(!result.status.success(), "{expr} unexpectedly succeeded");
            assert!(
                String::from_utf8_lossy(&result.stderr).contains(message),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
        }
    }
}

#[test]
fn integer_arithmetic_checks_overflow_and_zero() {
    for (expr, message) in [
        ("9223372036854775807 + 1", "integer overflow pada '+'"),
        (
            "(0 - 9223372036854775807 - 1) - 1",
            "integer overflow pada '-'",
        ),
        (
            "(0 - 9223372036854775807 - 1) * -1",
            "integer overflow pada '*'",
        ),
        ("9223372036854775807 * 2", "integer overflow pada '*'"),
        (
            "(0 - 9223372036854775807 - 1) / -1",
            "integer overflow pada '/'",
        ),
        (
            "(0 - 9223372036854775807 - 1) % -1",
            "integer overflow pada '%'",
        ),
        ("1 / 0", "pembagian integer dengan 0"),
        ("1 % 0", "modulo integer dengan 0"),
    ] {
        run_case(expr, Err(message));
    }
    for (expr, value) in [
        ("9223372036854775807 + 0", "9223372036854775807"),
        ("(0 - 9223372036854775807 - 1) * 1", "-9223372036854775808"),
        ("-7 / 3", "-2"),
        ("-2 * -3", "6"),
        ("0 * (0 - 9223372036854775807 - 1)", "0"),
        ("-7 % 3", "-1"),
    ] {
        run_case(expr, Ok(value));
    }
}

#[test]
fn string_to_integer_rejects_out_of_range_values() {
    for value in ["9223372036854775808", "-9223372036854775809"] {
        run_case(
            &format!("int(\"{value}\")"),
            Err("gagal mengonversi string"),
        );
    }
    run_case("int(\"9223372036854775807\")", Ok("9223372036854775807"));
    run_case("int(\"-9223372036854775808\")", Ok("-9223372036854775808"));
}

#[test]
fn checked_integer_arithmetic_compiles_freestanding() {
    let dir = TempDirGuard::new("freestanding_integer");
    let source = dir.file("kernel.mr");
    let object = dir.file("kernel.o");
    fs::write(&source, "fn compute(a: i64, b: i64) -> i64 {\n    return (a + b) * (a - b) / b % a\n}\n\nfn main() {\n    let _value = compute(8, 3)\n}\n").unwrap();
    let build = Command::new(mora_bin())
        .args(["build", "--native", "--freestanding"])
        .arg(&source)
        .arg("-o")
        .arg(&object)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert!(object.is_file());
}
