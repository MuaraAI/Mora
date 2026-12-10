// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

mod common;
use common::*;

fn run(backend: &[&str], file: &Path) -> std::process::Output {
    Command::new(mora_bin())
        .args(backend)
        .arg(file)
        .output()
        .expect("run mora")
}
#[test]
fn runtime_error_runs_pending_defers_lifo_in_vm() {
    let dir = TempDirGuard::new("vm_defer_lifo");
    let file = dir.file("lifo.mr");
    fs::write(
        &file,
        "fn main() {\n    defer print(\"a\")\n    defer print(\"b\")\n    print(int(\"x\"))\n}\n",
    )
    .unwrap();
    let interp = run(&["run"], &file);
    let vm = run(&["run", "--vm"], &file);
    assert!(!interp.status.success());
    assert!(!vm.status.success());
    let expected = String::from_utf8_lossy(&interp.stdout);
    assert_eq!(expected, "b\na\n");
    assert_eq!(String::from_utf8_lossy(&vm.stdout), expected);
    assert!(String::from_utf8_lossy(&vm.stderr).contains(":4:11"));
}

#[test]
fn caller_defers_run_after_callee_error_in_vm() {
    let dir = TempDirGuard::new("vm_defer_nested");
    let file = dir.file("nested.mr");
    fs::write(
        &file,
        "fn boom() {\n    defer print(\"inner\")\n    print(int(\"x\"))\n}\nfn main() {\n    defer print(\"outer\")\n    boom()\n}\n",
    )
    .unwrap();
    let interp = run(&["run"], &file);
    let vm = run(&["run", "--vm"], &file);
    assert!(!interp.status.success());
    assert!(!vm.status.success());
    let expected = String::from_utf8_lossy(&interp.stdout);
    assert_eq!(expected, "inner\nouter\n");
    assert_eq!(String::from_utf8_lossy(&vm.stdout), expected);
}

#[test]
fn failing_cleanup_preserves_original_error_and_continues() {
    let dir = TempDirGuard::new("vm_defer_cleanup_error");
    let file = dir.file("cleanup_error.mr");
    fs::write(
        &file,
        "fn main() {\n    defer print(\"first\")\n    defer { print(int(\"bad\")) }\n    print(int(\"original\"))\n}\n",
    )
    .unwrap();
    let vm = run(&["run", "--vm"], &file);
    assert!(!vm.status.success());
    let stdout = String::from_utf8_lossy(&vm.stdout);
    assert_eq!(stdout, "first\n", "cleanup must continue after a failing cleanup");
    let stderr = String::from_utf8_lossy(&vm.stderr);
    assert!(
        stderr.contains("original"),
        "original error must be preserved: {stderr}"
    );
}

#[test]
fn normal_exit_runs_each_defer_once() {
    let dir = TempDirGuard::new("vm_defer_normal");
    let file = dir.file("normal.mr");
    fs::write(
        &file,
        "fn main() {\n    defer print(\"a\")\n    defer print(\"b\")\n    print(\"body\")\n}\n",
    )
    .unwrap();
    let vm = run(&["run", "--vm"], &file);
    assert!(vm.status.success());
    assert_eq!(String::from_utf8_lossy(&vm.stdout), "body\nb\na\n");
}
