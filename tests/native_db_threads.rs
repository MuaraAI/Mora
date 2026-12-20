// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
// db.* called from several native threads: each thread has its own connection and statement cache, like one interpreter per thread.

mod common;
use common::*;

const TASKS: i64 = 8;
const TXNS: i64 = 100;

fn source(db: &str) -> String {
    format!(
        r#"schema Cnt {{
    n: i64,
}}

fn bad(r: Result[i64, str]) -> i64 {{
    return match r {{
        Ok(n) => 0,
        Err(e) => 1,
    }}
}}

fn work(path: str, w: i64) -> i64 {{
    var fails = 0
    var i = 0
    while i < {TXNS} {{
        let s = str(w * 1000 + i)
        let t = s + "x"
        fails = fails + bad(db.try_exec(path, "BEGIN IMMEDIATE"))
        fails = fails + bad(db.try_exec_params(path, "INSERT INTO t(a, b) VALUES (?, ?)", [s, s]))
        fails = fails + bad(db.try_exec_params(path, "INSERT INTO t(a, b) VALUES (?, ?)", [t, t]))
        fails = fails + bad(db.try_exec(path, "COMMIT"))
        i = i + 1
    }}
    return fails
}}

fn main() {{
    let path = "{db}"
    db.exec(path, "DROP TABLE IF EXISTS t")
    db.exec(path, "CREATE TABLE t(a TEXT, b TEXT)")
    var tasks: list[Task[i64]] = []
    var w = 0
    while w < {TASKS} {{
        tasks.push(spawn work(path, w))
        w = w + 1
    }}
    var fails = 0
    for t in tasks {{
        fails = fails + join(t)
    }}
    let total = db.query(path, "SELECT COUNT(*) AS n FROM t", Cnt)
    let mismatch = db.query(path, "SELECT COUNT(*) AS n FROM t WHERE a != b", Cnt)
    print("fails=" + str(fails) + "|total=" + str(total[0].n) + "|mismatch=" + str(mismatch[0].n))
}}
"#
    )
}

#[test]
fn native_db_calls_from_spawned_threads_do_not_share_connections_or_statements() {
    let dir = TempDirGuard::new("native_db_threads");
    let src = dir.file("t.mr");
    let db = dir.file("t.db").display().to_string().replace('\\', "/");
    fs::write(&src, source(&db)).unwrap();
    let want = format!("fails=0|total={}|mismatch=0", TASKS * TXNS * 2);

    let interp = Command::new(mora_bin()).arg("run").arg(&src).output().unwrap();
    assert!(interp.status.success(), "{}", String::from_utf8_lossy(&interp.stderr));
    assert_eq!(String::from_utf8_lossy(&interp.stdout).trim(), want, "interpreter");

    let binary = dir.file(&format!("t{}", std::env::consts::EXE_SUFFIX));
    let build = Command::new(mora_bin())
        .env("MORA_NATIVE_COMPILER", "rust")
        .args(["build", "--native"])
        .arg(&src)
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
    // The old race hit about one run in three, so one run is not enough to trust a pass.
    for round in 0..5 {
        let native = Command::new(&binary).output().unwrap();
        assert!(native.status.success(), "round {round}: {}", String::from_utf8_lossy(&native.stderr));
        assert_eq!(String::from_utf8_lossy(&native.stdout).trim(), want, "native round {round}");
    }
}
