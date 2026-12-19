// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

//! `json.try_parse` returns `Err` for a bad document instead of aborting, with the same result in both backends.

mod common;
use common::*;

const PROGRAM: &str = r#"schema Inner {
    n: i64
}

schema Doc {
    name: str
    inner: Inner
    tags: list[str]
}

fn check(raw: str) -> str {
    match json.try_parse(raw, Doc) {
        Ok(d) => {
            return "ok " + d.name + " " + str(d.inner.n) + " " + str(len(d.tags))
        },
        Err(_) => {
            return "err"
        },
    }
}

fn main() {
    print(check("{\"name\": \"a\", \"inner\": {\"n\": 7}, \"tags\": [\"x\", \"y\"]}"))
    print(check("{\"name\": \"a\", \"inner\": {\"n\": 7}"))
    print(check("{\"name\": \"a\", \"inner\": {\"n\": 7}, \"tags\": []} junk"))
    print(check("{\"name\": \"a\", \"inner\": {\"n\": \"seven\"}, \"tags\": []}"))
    print(check("{\"name\": \"a\", \"tags\": []}"))
    print(check(""))
    print(check("{\"name\": \"b\", \"inner\": {\"n\": 1}, \"tags\": []}"))
    match json.try_parse("[1, 2, 3]", list[i64]) {
        Ok(l) => print("list " + str(len(l))),
        Err(_) => print("list err"),
    }
    match json.try_parse("[1, \"x\"]", list[i64]) {
        Ok(l) => print("list " + str(len(l))),
        Err(_) => print("list err"),
    }
}
"#;

const EXPECTED: &str = "ok a 7 2\nerr\nerr\nerr\nerr\nerr\nok b 1 0\nlist 3\nlist err";

#[test]
fn json_try_parse_returns_err_instead_of_aborting_in_both_backends() {
    let dir = TempDirGuard::new("json_try_parse");
    let source = dir.file("tp.mr");
    fs::write(&source, PROGRAM).unwrap();

    let interp = Command::new(mora_bin()).arg("run").arg(&source).output().unwrap();
    assert!(interp.status.success(), "{}", String::from_utf8_lossy(&interp.stderr));
    assert_eq!(String::from_utf8_lossy(&interp.stdout).trim(), EXPECTED, "interpreter");

    let executable = dir.file(&format!("tp{}", std::env::consts::EXE_SUFFIX));
    let build = Command::new(mora_bin())
        .env("MORA_NATIVE_COMPILER", "rust")
        .args(["build", "--native"])
        .arg(&source)
        .arg("-o")
        .arg(&executable)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
    let native = Command::new(&executable).output().unwrap();
    assert!(native.status.success(), "{}", String::from_utf8_lossy(&native.stderr));
    assert_eq!(String::from_utf8_lossy(&native.stdout).trim(), EXPECTED, "native");
}
