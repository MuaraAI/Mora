// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

//! The compiler recurses on nesting depth. A 1 MB main-thread stack (the Windows default) must not be enough to crash it.
#![cfg(unix)]

mod common;
use common::*;

fn run_with_small_stack(dir: &TempDirGuard, name: &str, source: &str) -> (bool, String, String) {
    let file = dir.file(name);
    fs::write(&file, source).unwrap();
    let out = Command::new("sh")
        .arg("-c")
        .arg(r#"ulimit -s 1024 && exec "$0" run "$1""#)
        .arg(mora_bin())
        .arg(&file)
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).trim().to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

#[test]
fn deeply_nested_programs_compile_with_a_one_megabyte_main_stack() {
    let dir = TempDirGuard::new("deep_stack");

    let chain = (0..3000).map(|i| i.to_string()).collect::<Vec<_>>().join(" + ");
    let (ok, stdout, stderr) = run_with_small_stack(
        &dir,
        "chain.mr",
        &format!("fn main() {{\n    let x = {chain}\n    print(str(x))\n}}\n"),
    );
    assert!(ok, "long expression chain: {stderr}");
    assert_eq!(stdout, "4498500");

    let open: String = (0..300).map(|i| format!("if x > {i} {{\n")).collect();
    let close = "}\n".repeat(300);
    let (ok, stdout, stderr) = run_with_small_stack(
        &dir,
        "nest.mr",
        &format!("fn main() {{\n    let x = 1000\n    var y = 0\n{open}y = 1\n{close}    print(str(y))\n}}\n"),
    );
    assert!(ok, "deep if nesting: {stderr}");
    assert_eq!(stdout, "1");
}
