// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

mod common;
use common::*;

#[test]
fn vm_reports_closure_as_unsupported() {
    let dir = TempDirGuard::new("vm_closure_diagnostic");
    let file = dir.file("closure.mr");
    fs::write(
        &file,
        "fn main() {\n    let f = |x: i64| x + 1\n    print(f(2))\n}\n",
    )
    .unwrap();
    let out = Command::new(mora_bin())
        .arg("run")
        .arg(&file)
        .arg("--vm")
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(
        err.contains("E0501") && err.to_lowercase().contains("closure"),
        "{err}"
    );
    assert!(!err.contains("konkurensi/IPC"), "{err}");
}

#[test]
fn vm_runtime_error_points_to_failing_expression_inside_callee() {
    let dir = TempDirGuard::new("vm_runtime_location");
    let file = dir.file("location.mr");
    fs::write(&file, "fn divide(x: i64) -> i64 {\n    let allocation = zeros(2)\n    return 10 / x\n}\nfn main() {\n    print(divide(0))\n}\n").unwrap();
    let out = Command::new(mora_bin())
        .arg("run")
        .arg(&file)
        .arg("--vm")
        .arg("--json")
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{err}");
    let diag: Value = serde_json::from_str(err.trim()).expect("JSON diagnostic");
    assert_eq!(diag["code"], "E0401");
    assert_eq!(diag["line"], 3);
    assert!(diag["snippet"].as_str().unwrap().contains("10 / x"));
}
