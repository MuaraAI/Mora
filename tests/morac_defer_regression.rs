// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

mod common;
use common::*;

#[test]
fn morac_runs_defers_at_every_scope_exit() {
    let dir = TempDirGuard::new("morac_defer_regression");
    let morac = dir.file("morac");
    let build = Command::new(mora_bin())
        .args(["build", "--native", "-o"])
        .arg(&morac)
        .arg(repo_path("compiler/src/main.mr"))
        .output()
        .expect("build morac");
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let source = dir.file("defer.mr");
    let executable = dir.file("defer");
    fs::write(
        &source,
        r#"
fn propagate(v: Option[i64]) -> Option[i64] {
    let message = "try-lexical"
    defer print(message)
    defer print("outer")
    if true {
        defer print("inner")
        let message = "try-shadow"
        let n = v?
        print(str(n))
    }
    return Some(7)
}
fn propagate_result(v: Result[i64, str]) -> Result[i64, str] {
    defer print("result-outer")
    if true {
        defer print("result-inner")
        let n = v?
        return Ok(n)
    }
    return Ok(0)
}
fn returning() -> i64 {
    let message = "return-lexical"
    defer print(message)
    defer print("return-outer")
    if true {
        defer print("return-inner")
        let message = "return-shadow"
        return 3
    }
    return 4
}
fn main() {
    defer print("main-end")
    if true {
        defer print("if-first")
        defer print("if-last")
        print("if-body")
    }
    var normal = 0
    while normal < 2 {
        defer print("normal-while")
        normal = normal + 1
    }
    for outer in 0..1 {
        defer print("nested-outer")
        for inner in 0..1 {
            defer print("nested-inner")
            break
        }
        print("after-inner")
    }
    var i = 0
    while i < 3 {
        i = i + 1
        defer print("while-end")
        let message = "loop-lexical"
        defer print(message)
        if i == 1 {
            defer print("continue-inner")
            let message = "continue-shadow"
            continue
        }
        if i == 2 {
            defer print("break-inner")
            let message = "break-shadow"
            break
        }
    }
    for j in 0..2 {
        defer print("for-end")
        if j == 0 { continue }
        break
    }
    print(str(returning()))
    let a = propagate(None)
    let b = propagate(Some(9))
    print(str(a.is_none()))
    print(str(b.is_some()))
    let failed = propagate_result(Err("bad"))
    let success = propagate_result(Ok(5))
    print(str(failed.is_err()))
    print(str(success.is_ok()))
}
"#,
    )
    .expect("write source");
    let build = Command::new(&morac)
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(&executable)
        .output()
        .expect("compile defer program");
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(&executable)
        .output()
        .expect("run defer program");
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "if-body\nif-last\nif-first\n",
            "normal-while\nnormal-while\nnested-inner\nafter-inner\nnested-outer\n",
            "continue-inner\nloop-lexical\nwhile-end\nbreak-inner\nloop-lexical\nwhile-end\n",
            "for-end\nfor-end\nreturn-inner\nreturn-outer\nreturn-lexical\n3\n",
            "inner\nouter\ntry-lexical\n9\ninner\nouter\ntry-lexical\ntrue\ntrue\n",
            "result-inner\nresult-outer\nresult-inner\nresult-outer\ntrue\ntrue\nmain-end\n"
        )
    );
}
