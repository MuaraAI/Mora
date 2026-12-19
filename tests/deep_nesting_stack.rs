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

#[test]
fn bundled_binary_recurses_deeply_with_a_one_megabyte_main_stack() {
    let dir = TempDirGuard::new("deep_stack_rt");
    let src = dir.file("rec.mr");
    fs::write(
        &src,
        "fn depth(n: i64) -> i64 {\n    if n == 0 {\n        return 0\n    }\n    return 1 + depth(n - 1)\n}\n\nfn main() {\n    print(str(depth(1000)))\n}\n",
    )
    .unwrap();
    let bin = dir.file("rec_bin");
    let build = Command::new(mora_bin()).arg("build").arg(&src).arg("-o").arg(&bin).output().unwrap();
    assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));

    let out = Command::new("sh")
        .arg("-c")
        .arg(r#"ulimit -s 1024 && exec "$0""#)
        .arg(&bin)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "bundled binary: {stderr}");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "1000");
}
