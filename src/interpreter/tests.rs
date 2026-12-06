// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

    use super::*;
    use crate::checker::check;
    use crate::lexer::lex;
    use crate::parser::parse;
    use crate::span::SourceFile;

    fn eval_code(code: &str) -> Result<Vec<String>, RuntimeError> {
        let src = SourceFile::new("test.mr", code);
        let tokens = lex(&src).expect("lex ok");
        let prog = parse(&src, &tokens).expect("parse ok");
        let checked = check(&src, prog).expect("check ok");
        run_program_capturing(
            &checked,
            RuntimeConfig {
                trace: false,
                ..Default::default()
            },
        )
    }

    #[test]
    fn interpret_linear_relu_and_cow_semantics() {
        let code = r#"
schema Boxed {
    items: list[str]
}

fn linear_relu(x: f32[Batch, 512], w: f32[512, 256], b: f32[256]) -> f32[Batch, 256] {
    let hidden = x @ w + b
    return relu(hidden)
}

fn mutate_copy(xs: list[str]) -> list[str] {
    var copy = xs
    copy[0] = "changed"
    return copy
}

fn main() {
    let x = zeros(4, 512)
    let w = rand(512, 256)
    let b = zeros(256)
    let features = linear_relu(x, w, b)
    print(features.shape)

    let orig = ["keep", "second"]
    let modified = mutate_copy(orig)
    print(orig[0] + " -> " + modified[0])

    var box_val = Boxed { items: ["one"] }
    box_val.items.push("two")
    print(len(box_val.items))
}
"#;
        let out = eval_code(code).expect("execution ok");
        assert_eq!(out, vec!["[4, 256]", "keep -> changed", "2"]);
    }

    #[test]
    fn interpret_runtime_errors_and_try_catch() {
        let code = r#"
fn main() {
    let items = ["a", "b"]
    try {
        print(items[5])
    } catch e {
        print(e.kind + "|" + e.message)
    }

    try {
        let empty = zeros(0)
        print(argmax(empty))
    } catch e2 {
        print(e2.kind)
    }

    try {
        let t1: f32[?N, 2] = json.parse("[[1,2],[3,4]]", f32[?N, 2])
        let t2: f32[?N, 2] = json.parse("[[1,2]]", f32[?N, 2])
        print(t1.shape)
        print(t2.shape)
    } catch e3 {
        print(e3.kind)
    }
}
"#;
        let out = eval_code(code).expect("try/catch catches cleanly");
        assert!(out[0].starts_with("runtime|"));
        assert!(out[0].contains("5") && out[0].contains("2"));
        assert_eq!(out[1], "runtime");
        assert_eq!(out[2], "shape");
    }

    #[test]
    fn interpret_spawn_join_and_error_isolation() {
        let code = r#"
fn worker(id: i64) -> i64 {
    if id == 1 {
        let xs = [10]
        return xs[99]
    }
    return id * 10
}

fn main() {
    let t0 = spawn worker(0)
    let t1 = spawn worker(1)
    let t2 = spawn worker(2)
    print(join(t0))
    try {
        print(join(t1))
    } catch e {
        print("caught:" + e.kind)
    }
    print(join(t2))
}
"#;
        let out = eval_code(code).expect("spawn/join ok");
        assert_eq!(out, vec!["0", "caught:runtime", "20"]);
    }

    #[test]
    fn interpret_while_break_continue_and_return() {
        let code = r#"
fn find_first_even_over_four() -> i64 {
    var i = 0
    while i < 10 {
        i = i + 1
        if i <= 4 {
            continue
        }
        if i % 2 == 0 {
            return i
        }
    }
    return -1
}

fn main() {
    var sum = 0
    var n = 0
    while n < 10 {
        n = n + 1
        if n == 3 {
            continue
        }
        if n > 5 {
            break
        }
        sum = sum + n
    }
    print(sum)
    print(find_first_even_over_four())
}
"#;
        let out = eval_code(code).expect("while execution ok");
        assert_eq!(out, vec!["12", "6"]);
    }

    #[test]
    fn interpret_autograd_gradient_descent() {
        let code = r#"
fn main() {
    let x: f32[4, 2] = json.parse("[[0,0],[0,1],[1,0],[1,1]]", f32[4, 2])
    let y: f32[4, 1] = json.parse("[[0],[1],[1],[0]]", f32[4, 1])
    var w1: f32[2, 4] = json.parse("[[1.5,-1.5,1.2,-0.8],[1.5,-1.5,-1.2,0.8]]", f32[2, 4])
    var b1: f32[4] = json.parse("[-0.5,1.5,-0.5,-0.5]", f32[4])
    var w2: f32[4, 1] = json.parse("[[1.2],[1.2],[-1.0],[-1.0]]", f32[4, 1])
    var b2: f32[1] = json.parse("[-0.4]", f32[1])

    var first_loss = 0.0
    var last_loss = 0.0
    for step in 0..400 {
        autograd.reset()
        w1 = autograd.track(w1)
        b1 = autograd.track(b1)
        w2 = autograd.track(w2)
        b2 = autograd.track(b2)

        let h = tanh(x @ w1 + b1)
        let pred = sigmoid(h @ w2 + b2)
        let loss = mse_loss(pred, y)
        if step == 0 {
            first_loss = loss
        }
        last_loss = loss

        autograd.backward(loss)
        let gw1 = autograd.grad(w1)
        let gb1 = autograd.grad(b1)
        let gw2 = autograd.grad(w2)
        let gb2 = autograd.grad(b2)

        w1 = autograd.detach(w1) - 1.0 * gw1
        b1 = autograd.detach(b1) - 1.0 * gb1
        w2 = autograd.detach(w2) - 1.0 * gw2
        b2 = autograd.detach(b2) - 1.0 * gb2
    }
    print(first_loss)
    print(last_loss)
}
"#;
        let out = eval_code(code).expect("autograd training ok");
        let first: f32 = out[0].parse().unwrap();
        let last: f32 = out[1].parse().unwrap();
        assert!(first > 0.15, "first loss too low: {}", first);
        assert!(last < 0.03, "XOR did not converge: {}", last);
    }

    #[test]
    fn interpret_python_bridge_eval_and_call() {
        let code = r#"
schema PyRes {
    n: i64
    norm: f32
}

fn main() {
    let r = py.call("math", "sqrt", 81.0, f32)
    let info: PyRes = py.eval("{'n': 4, 'norm': math.hypot(3.0, 4.0)}", PyRes)
    let mat: f32[?R, 2] = py.eval("[[1.0, 2.0], [3.0, 4.0]]", f32[?R, 2])
    let ones_v = ones(2)
    let out = mat @ ones_v
    print(r)
    print(str(info.n) + ":" + str(info.norm))
    print(out)
}
"#;
        let out = eval_code(code).expect("py bridge execution ok");
        assert_eq!(out[0], "9");
        assert_eq!(out[1], "4:5");
        assert!(out[2].starts_with("f32[2]([3.0000, 7.0000])"));
    }

    #[test]
    fn interpret_test_blocks_and_assertions() {
        let code = r#"
fn add(a: i64, b: i64) -> i64 {
    return a + b
}

test "math and tensor assertions pass" {
    assert(add(2, 3) == 5)
    assert(true, "custom pass message")
    assert_eq(add(10, 20), 30)
    assert_eq(zeros(2, 2), zeros(2, 2))
    assert_near(0.30001, 0.3, 0.001)
}

test "assert fails with E0408" {
    assert(false, "expected failure")
}

test "assert_eq fails with E0408" {
    assert_eq(1, 2)
}

test "assert_near fails with E0408" {
    assert_near(1.0, 2.0, 0.01)
}
"#;
        let src = SourceFile::new("tests_unit.mr", code);
        let tokens = lex(&src).expect("lex ok");
        let prog = parse(&src, &tokens).expect("parse ok");
        let checked = check(&src, prog).expect("check ok");

        let results = run_tests_for_file(
            &src,
            &checked,
            "tests_unit.mr",
            None,
            RuntimeConfig {
                trace: false,
                ..Default::default()
            },
        )
        .expect("runner ok");
        assert_eq!(results.len(), 4);
        assert!(results[0].passed, "expected test 0 to pass: {:?}", results[0].error);
        for result in results.iter().skip(1).take(3) {
            assert!(!result.passed);
            let err = result.error.as_ref().expect("error present");
            let diag = err.to_diagnostic(Some(&src));
            assert_eq!(diag.code, crate::diagnostic::codes::E0408_ASSERTION);
        }

        let filtered = run_tests_for_file(
            &src,
            &checked,
            "tests_unit.mr",
            Some("math"),
            RuntimeConfig {
                trace: false,
                ..Default::default()
            },
        )
        .expect("filtered runner ok");
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].name, "math and tensor assertions pass");
        assert!(filtered[0].passed);
    }

    #[test]
    fn interpret_tahap0_1_map_cow_str_bytes_os_and_proc() {
        let code = r#"
fn main() {
    var m: map[str, i64] = { "b": 2, "a": 1 }
    let snapshot: map[str, i64] = m
    m["c"] = 3
    let had_a: bool = m.remove("a")
    assert(had_a)
    assert(!m.remove("missing"))
    assert_eq(snapshot.len(), 2)
    assert_eq(len(m), 2)
    assert_eq(m.keys(), ["b", "c"])
    assert_eq(m.values(), [2, 3])
    assert_eq(m.get("missing", 99), 99)
    assert(m.has("b"))

    var nested: map[str, list[i64]] = { "nums": [10] }
    let nested_snap: map[str, list[i64]] = nested
    nested["nums"].push(20)
    assert_eq(nested_snap["nums"], [10])
    assert_eq(nested["nums"], [10, 20])

    let raw_json: str = json.stringify(m)
    let decoded: map[str, i64] = json.parse(raw_json, map[str, i64])
    assert_eq(decoded["c"], 3)

    let imap: map[i64, bool] = { 7: true }
    assert(imap[7])

    assert_eq(str.byte_at("AZ\n", 0), 65)
    assert_eq(str.byte_at("AZ\n", 2), 10)
    assert_eq(str.from_byte(34), "\"")
    assert_eq(str.from_byte(65), "A")

    var byte_err: bool = false
    try {
        let _x: str = str.from_byte(200)
    } catch err {
        byte_err = str.contains(err.message, "0..=127")
    }
    assert(byte_err)

    let cli: list[str] = os.args()
    assert_eq(cli, ["one", "--flag"])

    let env_map: map[str, str] = { "MORA_TEST_VAR": "ok_val" }
    let res: ProcResult = proc.run("sh", ["-c", "printf %s \"$MORA_TEST_VAR\"; printf err_msg >&2; exit 3"], env_map)
    assert_eq(res.status, 3)
    assert_eq(res.stdout, "ok_val")
    assert_eq(res.stderr, "err_msg")
    print("done")
}
"#;
        let src = SourceFile::new("tahap0_1.mr", code);
        let tokens = lex(&src).expect("lex ok");
        let prog = parse(&src, &tokens).expect("parse ok");
        let checked = check(&src, prog).expect("check ok");
        let out = run_program_capturing(
            &checked,
            RuntimeConfig {
                trace: false,
                args: vec!["one".to_string(), "--flag".to_string()],
                ..Default::default()
            },
        )
        .expect("tahap0_1 run ok");
        assert_eq!(out, vec!["done".to_string()]);

        let exit_code_src = r#"
fn main() {
    try {
        os.exit(42)
    } catch err {
        print("should not catch exit: " + err.message)
    }
    print("unreachable")
}
"#;
        let src_exit = SourceFile::new("exit_test.mr", exit_code_src);
        let tokens_exit = lex(&src_exit).expect("lex ok");
        let prog_exit = parse(&src_exit, &tokens_exit).expect("parse ok");
        let checked_exit = check(&src_exit, prog_exit).expect("check ok");
        let err = run_program_capturing(
            &checked_exit,
            RuntimeConfig {
                trace: false,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert_eq!(err.exit_code, Some(42));
    }

    #[test]
    fn eval_enums_option_result_and_match() {
        let code = r#"
enum AgentAction {
    Reply(str)
    CallTool(str, i64)
    Stop
}

fn parse_pos(x: i64) -> Result[Option[AgentAction], str] {
    if x < 0 {
        return Err("negatif")
    }
    if x == 0 {
        return Ok(None)
    }
    if x == 1 {
        return Ok(Some(AgentAction::Stop))
    }
    if x == 2 {
        return Ok(Some(AgentAction::Reply("halo")))
    }
    return Ok(Some(AgentAction::CallTool("search", x)))
}

fn run_case(x: i64) -> str {
    let r = parse_pos(x)
    let opt = match r {
        Ok(o) => o
        Err(msg) => {
            return "ERR:" + msg
        }
    }
    let act = match opt {
        Some(a) => a
        None => {
            return "NONE"
        }
    }
    return match act {
        AgentAction::Reply(txt) => "TEXT:" + txt
        AgentAction::CallTool(name, n) => "TOOL:" + name + ":" + str(n)
        AgentAction::Stop => "STOP"
    }
}

fn main() {
    print(run_case(-3))
    print(run_case(0))
    print(run_case(1))
    print(run_case(2))
    print(run_case(7))

    let a: Option[i64] = Some(10)
    let b: Option[i64] = None
    assert(a.is_some() && !a.is_none())
    assert(b.is_none() && b != a)
    assert_eq(b.unwrap_or(99), 99)

    let r1: Result[i64, str] = Ok(5)
    let r2: Result[i64, str] = Err("fail")
    assert(r1.is_ok() && r2.is_err())
    assert_eq(r2.unwrap_or(12), 12)
    assert_eq(r1.ok().unwrap_or(0), 5)
    assert_eq(r2.err().unwrap_or(""), "fail")
    assert_eq(json.stringify(AgentAction::CallTool("q", 3)), "{\"enum\":\"AgentAction\",\"fields\":[\"q\",3],\"variant\":\"CallTool\"}")
    print(str(AgentAction::Stop))
}
"#;
        let src = SourceFile::new("enum_rt.mr", code);
        let tokens = lex(&src).expect("lex ok");
        let prog = parse(&src, &tokens).expect("parse ok");
        let checked = check(&src, prog).expect("check ok");
        let out = run_program_capturing(&checked, RuntimeConfig::default()).expect("run ok");
        assert_eq!(
            out,
            vec![
                "ERR:negatif",
                "NONE",
                "STOP",
                "TEXT:halo",
                "TOOL:search:7",
                "AgentAction::Stop",
            ]
        );
    }

    #[test]
    fn try_op_propagation_short_circuit_and_try_catch() {
        let code = r#"
fn step_res(tag: str, fail: bool) -> Result[i64, str] {
    print("run:" + tag)
    if fail {
        return Err("boom:" + tag)
    }
    return Ok(10)
}

fn pipeline_res(fail_first: bool) -> Result[i64, str] {
    var total = 0
    try {
        total = step_res("a", fail_first)? + step_res("b", false)?
    } catch e {
        print("CAUGHT:" + e.message)
    }
    return Ok(total)
}

fn step_opt(tag: str, none: bool) -> Option[i64] {
    print("opt:" + tag)
    if none {
        return None
    }
    return Some(7)
}

fn pipeline_opt(none_first: bool) -> Option[i64] {
    let v = step_opt("x", none_first)? + step_opt("y", false)?
    return Some(v)
}

fn main() {
    print(str(pipeline_res(false)))
    print(str(pipeline_res(true)))
    print(str(pipeline_opt(false)))
    print(str(pipeline_opt(true)))
}
"#;
        let src = SourceFile::new("try_op_rt.mr", code);
        let tokens = lex(&src).expect("lex ok");
        let prog = parse(&src, &tokens).expect("parse ok");
        let checked = check(&src, prog).expect("check ok");
        let out = run_program_capturing(&checked, RuntimeConfig::default()).expect("run ok");
        assert_eq!(
            out,
            vec![
                "run:a",
                "run:b",
                "Ok(20)",
                "run:a",
                "Err(\"boom:a\")",
                "opt:x",
                "opt:y",
                "Some(14)",
                "opt:x",
                "None",
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn proc_spawn_bidirectional_pipes_unit() {
        let code = r#"
fn main() {
    let p: ChildProc = proc.spawn("sh", ["-c", "read l; echo out:$l; echo err:$l >&2; exit 4"])
    assert(p.pid() > 0)
    p.write("ping")
    p.write("\n")
    p.close_stdin()
    match p.read_line(2000) {
        Some(s) => print(s)
        None => print("NONE_OUT")
    }
    match p.read_stderr_line(2000) {
        Some(s) => print(s)
        None => print("NONE_ERR")
    }
    match p.read_line(500) {
        Some(s) => print("EXTRA:" + s)
        None => print("EOF")
    }
    let code = p.wait(2000)
    print("code=" + str(code))
    assert(!p.is_alive())
}
"#;
        let out = eval_code(code).expect("proc_spawn unit ok");
        assert_eq!(out, vec!["out:ping", "err:ping", "EOF", "code=4"]);
    }

    #[test]
    fn chan_unbounded_and_bounded_backpressure() {
        let code = r#"
fn producer(ch: chan[i64]) {
    assert(ch.try_send(1))
    assert(ch.try_send(2))
    assert(!ch.try_send(3))
    assert_eq(ch.len(), 2)
    assert(ch.send(3))
    ch.close()
    assert(ch.is_closed())
    assert(!ch.send(4))
    assert(!ch.try_send(4))
}

fn main() {
    let u = chan.new(str)
    assert(u.try_recv().is_none())
    assert(u.send("hello"))
    assert_eq(len(u), 1)
    assert_eq(u.recv().unwrap_or(""), "hello")
    u.close()
    assert(u.recv().is_none())

    let b: chan[i64] = chan(2)
    let t = spawn producer(b)
    // Yield slightly so producer fills capacity=2 and blocks on send(3)
    time.sleep_ms(10)
    assert_eq(b.len(), 2)
    assert_eq(b.recv().unwrap_or(-1), 1)
    assert_eq(b.recv().unwrap_or(-1), 2)
    assert_eq(b.recv().unwrap_or(-1), 3)
    assert(b.recv().is_none())
    join(t)

    let empty_ch = chan.new(i64)
    try {
        let _x = empty_ch.recv(15)
        assert(false, "expected recv timeout")
    } catch e {
        assert_eq(e.kind, "chan")
        print("RECV_TIMEOUT_OK")
    }
}
"#;
        let out = eval_code(code).expect("chan unit ok");
        assert_eq!(out, vec!["RECV_TIMEOUT_OK"]);
    }

    #[test]
    fn select_multiplexing_fairness_timeout_and_default() {
        let code = r#"
fn delayed_send(ch: chan[str], msg: str) {
    time.sleep_ms(15)
    ch.send(msg)
}

fn loop_break_select(ch: chan[i64]) -> i64 {
    var acc = 0
    while true {
        select {
            ch.recv() => v {
                match v {
                    Some(n) => { acc = acc + n }
                    None => { break }
                }
            }
            timeout(500) => { break }
        }
    }
    return acc
}

fn main() {
    let c1 = chan.new(i64)
    let c2 = chan.new(i64)

    let d = select {
        c1.recv() => _ "c1"
        default => "def"
    }
    assert_eq(d, "def")

    let to = select {
        let m = c1.recv() => str(m.unwrap_or(-1))
        timeout(15) => "timed_out"
    }
    assert_eq(to, "timed_out")

    // Fairness when both c1 and c2 are simultaneously ready
    for i in 0..4 {
        c1.send(1)
        c2.send(10)
    }
    var sum1 = 0
    var sum2 = 0
    var first_picks: list[str] = []
    for k in 0..8 {
        select {
            c1.recv() => v {
                sum1 = sum1 + v.unwrap_or(0)
                first_picks = append(first_picks, "c1")
            }
            c2.recv() => v {
                sum2 = sum2 + v.unwrap_or(0)
                first_picks = append(first_picks, "c2")
            }
        }
    }
    assert_eq(sum1, 4)
    assert_eq(sum2, 40)
    // Round-robin rotation ensures c2 gets picked before c1 drains all 4
    assert(first_picks[0] != first_picks[1] || first_picks[1] != first_picks[2])

    // Wakeup select on async send
    let async_ch = chan.new(str)
    let t = spawn delayed_send(async_ch, "pong")
    let got = select {
        let msg = async_ch.recv() => msg.unwrap_or("none")
        timeout(1000) => "timeout"
    }
    assert_eq(got, "pong")
    join(t)

    // Control flow (break) from select inside loop
    c1.send(5)
    c1.send(7)
    c1.close()
    assert_eq(loop_break_select(c1), 12)
    print("SELECT_OK")
}
"#;
        let out = eval_code(code).expect("select unit ok");
        assert_eq!(out, vec!["SELECT_OK"]);
    }

    #[cfg(unix)]
    #[test]
    fn select_with_child_proc_and_channel() {
        let code = r#"
fn main() {
    let p: ChildProc = proc.spawn("sh", ["-c", "echo out1; echo err1 >&2"])
    let ch = chan.new(str)
    ch.send("ch_msg")
    var saw_out = false
    var saw_err = false
    var saw_ch = false
    while !saw_out || !saw_err || !saw_ch {
        select {
            p.read_line() => l {
                match l {
                    Some(s) => {
                        if s == "out1" {
                            saw_out = true
                        }
                    }
                    None => {}
                }
            }
            p.read_stderr_line() => e {
                match e {
                    Some(s) => {
                        if s == "err1" {
                            saw_err = true
                        }
                    }
                    None => {}
                }
            }
            ch.recv() => m {
                match m {
                    Some(s) => {
                        if s == "ch_msg" {
                            saw_ch = true
                        }
                    }
                    None => {}
                }
            }
            timeout(2000) => {
                assert(false, "unexpected timeout")
            }
        }
    }
    let st = p.wait(2000)
    assert_eq(st, 0)
    print("SELECT_PROC_OK")
}
"#;
        let out = eval_code(code).expect("select_proc unit ok");
        assert_eq!(out, vec!["SELECT_PROC_OK"]);
    }

    #[cfg(unix)]
    #[test]
    fn os_chmod_and_pid_unit() {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!("mora_unit_chmod_{}.txt", std::process::id()));
        std::fs::write(&path, "secret").unwrap();
        let path_str = path.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
        let code = format!(
            r#"
fn main() {{
    let pid = os.pid()
    assert(pid > 0)
    os.chmod("{p}", 0o600)
    print("OK600")
    try {{
        os.chmod("{p}", 0o10000)
        assert(false, "expected chmod error")
    }} catch e {{
        assert_eq(e.kind, "os")
        print("CHMOD_RANGE_ERR")
    }}
}}
"#,
            p = path_str
        );
        let out = eval_code(&code).expect("os_chmod unit ok");
        assert_eq!(out, vec!["OK600", "CHMOD_RANGE_ERR"]);
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let _ = std::fs::remove_file(&path);
    }

    #[cfg(unix)]
    #[test]
    fn unix_socket_echo_select_and_close_wakeup() {
        let sock_path = std::env::temp_dir().join(format!(
            "mora_unit_sock_{}.sock",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&sock_path);
        let sock_str = sock_path
            .to_string_lossy()
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        let code = format!(
            r#"
fn client_task(path: str) -> str {{
    let c: UnixStream = unix.connect(path)
    assert_eq(c.path(), path)
    c.write_line("hello")
    c.write("world\n")
    let r1 = c.read_line(2000).unwrap_or("missing")
    let r2 = c.read_line(2000).unwrap_or("missing")
    c.close()
    return r1 + "|" + r2
}}

fn close_soon(srv: UnixListener) {{
    time.sleep_ms(20)
    srv.close()
}}

fn main() {{
    let srv: UnixListener = unix.listen("{s}", 0o600)
    assert_eq(srv.path(), "{s}")
    let cli_t = spawn client_task("{s}")

    var accepted_stream: Option[UnixStream] = None
    select {{
        let acc = srv.accept() => {{ accepted_stream = acc }}
        timeout(2000) => {{ assert(false, "accept timeout") }}
    }}
    match accepted_stream {{
        Some(conn) => {{
            while true {{
                select {{
                    conn.read_line() => line_opt {{
                        match line_opt {{
                            Some(l) => {{ conn.write_line("echo:" + l) }}
                            None => {{ break }}
                        }}
                    }}
                    timeout(2000) => {{ assert(false, "read timeout") }}
                }}
            }}
            conn.close()
        }}
        None => {{ assert(false, "expected accepted connection") }}
    }}
    assert_eq(join(cli_t), "echo:hello|echo:world")

    // Blocking accept wakes up with None when srv.close() is called concurrently
    let closer = spawn close_soon(srv)
    let woken = srv.accept(2000)
    assert(woken.is_none())
    join(closer)
    print("UNIX_SOCK_OK")
}}
"#,
            s = sock_str
        );
        let out = eval_code(&code).expect("unix socket unit ok");
        assert_eq!(out, vec!["UNIX_SOCK_OK"]);
        assert!(!sock_path.exists(), "socket should be unlinked on close");
    }

    #[cfg(unix)]
    #[test]
    fn os_signal_chan_validation_and_sigusr1() {
        let code = r#"
fn send_usr1(pid: i64) {
    time.sleep_ms(15)
    let _r = proc.run("kill", ["-USR1", str(pid)])
}

fn main() {
    try {
        let _bad = os.signal_chan([])
        assert(false, "expected empty signal error")
    } catch e {
        assert_eq(e.kind, "os")
    }
    try {
        let _bad2 = os.signal_chan(["SIGNOPE"])
        assert(false, "expected unknown signal error")
    } catch e {
        assert_eq(e.kind, "os")
    }

    let sigs: chan[str] = os.signal_chan(["SIGUSR1"])
    let sender = spawn send_usr1(os.pid())
    let got: str = select {
        let s = sigs.recv() => s.unwrap_or("NONE")
        timeout(2000) => "TIMEOUT"
    }
    join(sender)
    sigs.close()
    print(got)
}
"#;
        let out = eval_code(code).expect("os_signal_chan unit ok");
        assert_eq!(out, vec!["SIGUSR1"]);
    }

    #[test]
    fn http_request_custom_headers_timeout_and_sse_unit() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
        let addr = listener.local_addr().unwrap();

        let srv = std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).unwrap_or(0) == 0 {
                    continue;
                }
                let mut content_len = 0usize;
                let mut auth = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    let trimmed = line.trim();
                    if let Some((k, v)) = trimmed.split_once(':') {
                        if k.eq_ignore_ascii_case("content-length") {
                            content_len = v.trim().parse().unwrap_or(0);
                        } else if k.eq_ignore_ascii_case("authorization") {
                            auth = v.trim().to_string();
                        }
                    }
                }
                let mut body = vec![0u8; content_len];
                if content_len > 0 {
                    let _ = reader.read_exact(&mut body);
                }
                let body_str = String::from_utf8_lossy(&body).into_owned();
                let mut s = stream;

                if req_line.starts_with("PATCH /echo ") {
                    let resp = format!(
                        "HTTP/1.1 201 Created\r\nContent-Type: text/plain\r\nX-Auth-Seen: {}\r\nX-Multi: a\r\nX-Multi: b\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        auth,
                        body_str.len(),
                        body_str
                    );
                    let _ = s.write_all(resp.as_bytes());
                } else if req_line.starts_with("GET /notfound ") {
                    let _ = s.write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Type: text/plain\r\nX-Err: nope\r\nContent-Length: 7\r\nConnection: close\r\n\r\nmissing",
                    );
                } else if req_line.starts_with("GET /redirect ") {
                    let _ = s.write_all(
                        b"HTTP/1.1 302 Found\r\nLocation: /next\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                } else if req_line.starts_with("GET /slow ") {
                    std::thread::sleep(std::time::Duration::from_millis(250));
                    let _ = s.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    );
                } else if req_line.starts_with("POST /sse ") {
                    let _ = s.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
                    );
                    let chunk1 = format!(
                        ": keep-alive\n\nid: 10\nevent: tok\ndata: {}\ndata: two\nretry: 500\n\n",
                        body_str
                    );
                    let chunk2 = "data: done\n\n";
                    for ch in [chunk1.as_bytes(), chunk2.as_bytes()] {
                        let _ = write!(s, "{:X}\r\n", ch.len());
                        let _ = s.write_all(ch);
                        let _ = s.write_all(b"\r\n");
                        let _ = s.flush();
                    }
                    let _ = s.write_all(b"0\r\n\r\n");
                } else if req_line.starts_with("GET /sse-bad ") {
                    let _ = s.write_all(
                        b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\nConnection: close\r\n\r\nbusy",
                    );
                } else if req_line.starts_with("GET /sse-long ") {
                    let _ = s.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: first\n\n",
                    );
                    let _ = s.flush();
                    std::thread::sleep(std::time::Duration::from_millis(300));
                    let _ = s.write_all(b"data: second\n\n");
                } else if req_line.starts_with("POST /quit ") {
                    let _ = s.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nbye",
                    );
                    break;
                }
                let _ = s.flush();
            }
        });

        let code = format!(
            r#"
fn main() {{
    let base = "http://{addr}"

    let built = http.response(202, "text/plain", "hi", {{"X-Built": "yes"}})
    assert_eq(built.status, 202)
    assert_eq(built.header("x-built"), "yes")
    assert_eq(built.headers["x-built"], "yes")

    let r1 = http.request("PATCH", base + "/echo", {{"Authorization": "Bearer secret1"}}, "hello", 2000)
    assert_eq(r1.status, 201)
    assert_eq(r1.body, "hello")
    assert_eq(r1.header("x-auth-seen"), "Bearer secret1")
    assert_eq(r1.header("X-Multi"), "a, b")
    assert_eq(r1.headers["x-multi"], "a, b")

    let r404 = http.request("GET", base + "/notfound")
    assert_eq(r404.status, 404)
    assert_eq(r404.body, "missing")
    assert_eq(r404.header("X-Err"), "nope")

    let r302 = http.request("GET", base + "/redirect")
    assert_eq(r302.status, 302)
    assert_eq(r302.header("Location"), "/next")

    try {{
        let _to = http.request("GET", base + "/slow", {{}}, "", 40)
        assert(false, "expected timeout")
    }} catch e {{
        assert_eq(e.kind, "http")
    }}

    try {{
        let _crlf = http.request("GET", base + "/echo", {{"X-Bad": "a\r\nb"}})
        assert(false, "expected CRLF error")
    }} catch e {{
        assert_eq(e.kind, "http")
    }}

    let evs: chan[map[str, str]] = http.sse(base + "/sse", {{"X-Key": "k"}}, "ping", "POST")
    let e1 = evs.recv().unwrap_or({{}})
    assert_eq(e1["event"], "tok")
    assert_eq(e1["data"], "ping\ntwo")
    assert_eq(e1["id"], "10")
    assert_eq(e1["retry"], "500")
    let e2 = evs.recv().unwrap_or({{}})
    assert_eq(e2["event"], "message")
    assert_eq(e2["data"], "done")
    assert_eq(e2["id"], "10")
    assert(evs.recv().is_none())

    try {{
        let _bad_sse = http.sse(base + "/sse-bad")
        assert(false, "expected 503 SSE error")
    }} catch e {{
        assert_eq(e.kind, "http")
    }}

    let long_evs = http.sse(base + "/sse-long")
    let first = long_evs.recv().unwrap_or({{}})
    assert_eq(first["data"], "first")
    long_evs.close()
    assert(long_evs.recv().is_none())

    let _q = http.request("POST", base + "/quit")
    print("HTTP_REQ_SSE_OK")
}}
"#,
            addr = addr
        );

        let out = eval_code(&code).expect("http request + sse unit ok");
        assert_eq!(out, vec!["HTTP_REQ_SSE_OK"]);
        srv.join().expect("server thread ok");
    }

    #[test]
    fn toml_parse_and_llm_chat_roundtrip() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock llm server");
        let addr = listener.local_addr().unwrap();

        let srv = std::thread::spawn(move || {
            for turn in 0..2 {
                let (mut s, _) = listener.accept().expect("accept client");
                let mut reader = BufReader::new(s.try_clone().unwrap());
                let mut req_line = String::new();
                reader.read_line(&mut req_line).unwrap();
                let mut cl = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some((k, v)) = line.trim().split_once(':') {
                        if k.eq_ignore_ascii_case("content-length") {
                            cl = v.trim().parse().unwrap_or(0);
                        }
                    }
                }
                let mut buf = vec![0u8; cl];
                reader.read_exact(&mut buf).unwrap();
                let body_str = if turn == 0 {
                    r#"{"model":"mock-chat","choices":[{"index":0,"finish_reason":"tool_calls","message":{"role":"assistant","content":null,"tool_calls":[{"id":"tc_1","type":"function","function":{"name":"add","arguments":"{\"a\":2,\"b\":3}"}}]}}],"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15}}"#
                } else {
                    r#"{"model":"mock-chat","choices":[{"index":0,"finish_reason":"stop","message":{"role":"assistant","content":"Total is 5"}}],"usage":{"prompt_tokens":20,"completion_tokens":4,"total_tokens":24}}"#
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body_str.len(),
                    body_str
                );
                let _ = s.write_all(resp.as_bytes());
                let _ = s.flush();
            }
        });

        let _env_guard = crate::runtime::LLM_ENV_TEST_LOCK.blocking_lock();
        let prev_key = std::env::var("MORA_LLM_API_KEY").ok();
        let prev_base = std::env::var("MORA_LLM_BASE_URL").ok();
        std::env::set_var("MORA_LLM_API_KEY", "sk-unit-chat");
        std::env::set_var("MORA_LLM_BASE_URL", format!("http://{}/v1", addr));

        let code = r#"
schema ServerCfg {
    host: str,
    port: Option[i64],
}

schema AppCfg {
    name: str,
    debug: bool,
    servers: list[ServerCfg],
}

schema AddArgs {
    a: i64,
    b: i64,
}

schema FnSpec {
    name: str,
    arguments: str,
}

schema ToolCallItem {
    id: str,
    function: FnSpec,
}

fn main() {
    let raw_toml = "name = \"mora-agent\"\ndebug = false\n\n[[servers]]\nhost = \"127.0.0.1\"\nport = 9000\n\n[[servers]]\nhost = \"0.0.0.0\"\n"
    let cfg = toml.parse(raw_toml, AppCfg)
    assert_eq(cfg.name, "mora-agent")
    assert_eq(cfg.debug, false)
    assert_eq(cfg.servers.len(), 2)
    assert_eq(cfg.servers[0].port.unwrap_or(0), 9000)
    assert(cfg.servers[1].port.is_none())

    try {
        let _bad = toml.parse("bad = [1, 2", AppCfg)
        assert(false, "expected toml error")
    } catch e {
        assert_eq(e.kind, "toml")
    }

    var msgs = [{"role": "user", "content": "Add 2 and 3"}]
    let tools = [{"name": "add", "description": "Add two ints", "schema": "AddArgs"}]
    let r1 = llm.chat(msgs, tools, {"model": "mock-chat", "temperature": "0.0"})
    assert_eq(r1["finish_reason"], "tool_calls")
    let calls = json.parse(r1["tool_calls"], list[ToolCallItem])
    assert_eq(calls[0].function.name, "add")

    msgs.push(r1)
    msgs.push({"role": "tool", "tool_call_id": calls[0].id, "content": "5"})
    let r2 = llm.chat(msgs, tools)
    assert_eq(r2["finish_reason"], "stop")
    assert_eq(r2["content"], "Total is 5")
    print("TOML_LLM_CHAT_OK")
}
"#;
        let out = eval_code(code);
        match prev_key {
            Some(v) => std::env::set_var("MORA_LLM_API_KEY", v),
            None => std::env::remove_var("MORA_LLM_API_KEY"),
        }
        match prev_base {
            Some(v) => std::env::set_var("MORA_LLM_BASE_URL", v),
            None => std::env::remove_var("MORA_LLM_BASE_URL"),
        }
        assert_eq!(out.expect("toml_parse and llm_chat unit ok"), vec!["TOML_LLM_CHAT_OK"]);
        srv.join().expect("mock llm server thread ok");
    }

    #[test]
    fn impl_methods_schema_enum_mut_self_and_spawn() {
        let code = r#"
schema Counter {
    n: i64
}

impl Counter {
    fn new(n: i64) -> Self {
        return Self { n: n }
    }

    fn len(self) -> i64 {
        return self.n
    }

    fn inc(var self, d: i64) -> i64 {
        self.n = self.n + d
        return self.n
    }
}

enum BoxState {
    Empty,
    Full(i64),
}

impl BoxState {
    fn with_val(v: i64) -> Self {
        return Self::Full(v)
    }

    fn value(self) -> i64 {
        return match self {
            Self::Empty => 0
            Self::Full(v) => v
        }
    }

    fn fill(var self, v: i64) {
        self = Self::Full(v)
    }
}

fn main() {
    var xs: list[Counter] = [Counter::new(10)]
    let a = xs[0].inc(5)
    var b: BoxState = BoxState::Empty
    b.fill(42)
    let t1 = spawn Counter::new(7)
    let c2 = join(t1)
    let t2 = spawn c2.len()
    print(str(a) + ":" + str(xs[0].len()) + ":" + str(b.value()) + ":" + str(join(t2)))
}
"#;
        let out = eval_code(code).expect("impl eval ok");
        assert_eq!(out, vec!["15:15:42:7"]);
    }

    #[test]
    fn sync_fast_path_loop_recursion_and_shadowing() {
        let code = r#"
schema BoxVal {
    v: i64
}

impl BoxVal {
    fn add_to(var self, d: i64) -> i64 {
        self.v = self.v + d
        return self.v
    }
}

fn fib(n: i64) -> i64 {
    if n <= 1 {
        return n
    }
    return fib(n - 1) + fib(n - 2)
}

fn try_opt(flag: bool) -> Option[i64] {
    var base: Option[i64] = None
    if flag {
        base = Some(10)
    }
    let v = base?
    return Some(v + 5)
}

fn try_res(flag: bool) -> Result[i64, str] {
    var base: Result[i64, str] = Err("boom")
    if flag {
        base = Ok(20)
    }
    let v = base?
    return Ok(v + 2)
}

fn test_match_flow(items: list[i64]) -> i64 {
    var sum = 0
    for x in items {
        let step = match x {
            0 => { continue }
            99 => { break }
            _ => x * 2
        }
        sum = sum + step
    }
    return sum
}

fn main() {
    var x = 100
    if true {
        let x = 7
        assert_eq(x, 7)
    }
    assert_eq(x, 100)

    for i in 0..5 {
        let shadow = i * 10
        x = x + shadow
    }
    assert_eq(x, 200)

    var b = BoxVal { v: 3 }
    assert_eq(b.add_to(4), 7)
    assert_eq(b.v, 7)

    assert_eq(fib(8), 21)
    assert_eq(try_opt(true).unwrap_or(-1), 15)
    assert(try_opt(false).is_none())
    assert_eq(try_res(true).unwrap_or(-1), 22)
    assert(try_res(false).is_err())
    assert_eq(test_match_flow([1, 0, 2, 99, 10]), 6)

    var caught = ""
    try {
        let _r = fs.read("/nonexistent_mora_sync_fastpath_check_xyz.txt")
        assert(false, "expected fs error")
    } catch e {
        caught = e.kind
    }
    assert_eq(caught, "runtime")
    print("SYNC_FASTPATH_OK")
}
"#;
        let out = eval_code(code).expect("sync_fast_path_loop_recursion_and_shadowing ok");
        assert_eq!(out, vec!["SYNC_FASTPATH_OK"]);
    }

    #[test]
    fn sync_called_from_async_and_async_called_from_sync() {
        let code = r#"
fn sync_helper(a: i64, b: i64) -> i64 {
    var acc = 0
    for i in 0..a {
        acc = acc + b + i
    }
    return acc
}

fn async_wrapper(ms: i64) -> i64 {
    time.sleep_ms(ms)
    return sync_helper(4, 10)
}

fn calls_async(ms: i64) -> i64 {
    return async_wrapper(ms) + 1
}

fn main() {
    let t1 = spawn calls_async(1)
    let t2 = spawn sync_helper(3, 5)
    let r1 = join(t1)
    let r2 = join(t2)
    print(str(r1) + ":" + str(r2))
}
"#;
        let out = eval_code(code).expect("sync/async interoperability ok");
        assert_eq!(out, vec!["47:18"]);
    }

    #[test]
    fn sync_mutex_concurrent_and_reentrant() {
        let code = r#"
fn bump(m: Mutex[i64], rounds: i64) -> i64 {
    var i = 0
    while i < rounds {
        m.lock()
        m.lock()
        let cur = m.get()
        m.set(cur + 1)
        m.unlock()
        m.unlock()
        i = i + 1
    }
    return rounds
}

fn main() {
    let m: Mutex[i64] = sync.mutex(0)
    assert(m.try_lock())
    assert(m.try_lock())
    let prev = m.swap(5)
    assert_eq(prev, 0)
    assert_eq(m.get(), 5)
    m.unlock()
    m.unlock()

    var tasks: list[Task[i64]] = []
    for _w in 0..4 {
        tasks.push(spawn bump(m, 25))
    }
    for t in tasks {
        let _r = join(t)
    }
    print(m.get())
}
"#;
        let out = eval_code(code).expect("sync_mutex_concurrent_and_reentrant ok");
        assert_eq!(out, vec!["105"]);
    }

    #[test]
    fn eval_bitwise_precedence_and_shift_bounds() {
        let code = r#"
fn main() {
    print(1 | 2 ^ 3 & 6)
    print(~0)
    print(~1 << 2)
    print(-8 >> 1)
    print((-1 >> 63))
    print(1 + 2 << 3)
}
"#;
        let out = eval_code(code).expect("bitwise ok");
        assert_eq!(out, vec!["1", "-1", "-8", "-4", "-1", "24"]);

        let neg_shift = "fn main() { print(1 << -1) }\n";
        assert!(eval_code(neg_shift).is_err());

        let big_shift = "fn main() { print(1 >> 64) }\n";
        assert!(eval_code(big_shift).is_err());
    }

    #[test]
    fn eval_bytes_cow_slicing_encodings_and_fs() {
        let bin_path = std::env::temp_dir().join(format!(
            "mora_interp_bytes_{}.bin",
            std::process::id()
        ));
        let path_str = bin_path.to_string_lossy().replace('\\', "\\\\");
        let code = format!(
            r#"
fn main() {{
    var a = bytes.alloc(3)
    a[0] = 0
    a[1] = 65
    a[2] = 255
    let alias = a
    let sub = a.slice(1, 3)
    a.push(90)
    print(str(a.len()) + "|" + str(alias.len()) + "|" + sub.to_hex())
    var dup = bytes.from_str("ab")
    dup.append(dup)
    print(dup.to_str() + "|" + str(dup) + "|" + str(len(dup)))
    let joined = bytes.from_hex("00ff") + bytes.from_base64("SGk=")
    let url = bytes.from_base64url("SGVsbG8td29ybGQ_").to_base64url()
    print(joined.to_hex() + "|" + url + "|" + str(joined == bytes.from_list([0, 255, 72, 105])))
    match joined.get(1) {{
        Some(v) => print(str(v) + "|" + str(joined.to_list()))
        None => print("none")
    }}
    print(str(joined.get(99).is_none()))
    dup.clear()
    print(len(dup))
    fs.write_bytes("{}", alias)
    let readback = fs.read_bytes("{}")
    print(str(readback == alias) + "|" + readback.to_hex())
}}
"#,
            path_str, path_str
        );
        let out = eval_code(&code).expect("bytes eval ok");
        let _ = std::fs::remove_file(&bin_path);
        assert_eq!(
            out,
            vec![
                "4|3|41ff",
                "abab|Bytes(4)|4",
                "00ff4869|SGVsbG8td29ybGQ_|true",
                "255|[0, 255, 72, 105]",
                "true",
                "0",
                "true|0041ff",
            ]
        );
    }

    #[test]
    fn eval_defer_lifo_return_break_continue_try_and_var_self() {
        let code = r#"
schema Accum {
    log: list[str]
}

impl Accum {
    fn run_self(var self) -> str {
        defer self.log.push("self_d2")
        defer self.log.push("self_d1")
        self.log.push("self_body")
        return "done"
    }

    fn ret_evals_before_defer(var self) -> i64 {
        var x = 10
        defer {
            self.log.push("d2:" + str(x))
        }
        defer {
            x = 99
            self.log.push("d1:" + str(x))
        }
        x = 20
        return x + 1
    }

    fn try_helper(var self, fail: bool) -> Result[i64, str] {
        defer self.log.push("outer_d")
        let res: Result[i64, str] = match fail {
            true => Err("boom")
            false => Ok(7)
        }
        let v = res?
        return Ok(v)
    }
}

fn main() {
    var trace = Accum { log: [] }
    if true {
        defer trace.log.push("b2")
        defer trace.log.push("b1")
        trace.log.push("body")
    }
    let rv = trace.ret_evals_before_defer()
    print(str(rv) + "|" + str(trace.log))

    var loop_trace: list[str] = []
    defer loop_trace.push("fn_end")
    var i = 0
    while i < 4 {
        i = i + 1
        defer loop_trace.push("iter:" + str(i))
        if i == 2 {
            continue
        }
        if i == 3 {
            break
        }
        loop_trace.push("body:" + str(i))
    }
    print(loop_trace)

    var ttrace = Accum { log: [] }
    let r_err = ttrace.try_helper(true)
    let r_ok = ttrace.try_helper(false)
    print(str(r_err) + "|" + str(r_ok) + "|" + str(ttrace.log))

    var acc = Accum { log: [] }
    let sr = acc.run_self()
    print(sr + "|" + str(acc.log))
}
"#;
        let out = eval_code(code).expect("defer eval ok");
        assert_eq!(
            out,
            vec![
                "21|[\"body\", \"b1\", \"b2\", \"d1:99\", \"d2:99\"]",
                "[\"body:1\", \"iter:1\", \"iter:2\", \"iter:3\"]",
                "Err(\"boom\")|Ok(7)|[\"outer_d\", \"outer_d\"]",
                "done|[\"self_body\", \"self_d1\", \"self_d2\"]",
            ]
        );
    }

    #[test]
    fn eval_fs_file_size_and_rename() {
        let dir = std::env::temp_dir().join(format!("mora_fs_meta_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let src_p = dir.join("part.bin");
        let dst_p = dir.join("final.bin");
        let dir_s = dir.to_string_lossy().replace('\\', "\\\\");
        let src_s = src_p.to_string_lossy().replace('\\', "\\\\");
        let dst_s = dst_p.to_string_lossy().replace('\\', "\\\\");

        let code = format!(
            r#"
fn main() {{
    fs.write_bytes("{}", bytes.from_list([0, 1, 2, 3, 4]))
    fs.write("{}", "old")
    let sz1 = fs.file_size("{}")
    fs.rename("{}", "{}")
    let sz2 = fs.file_size("{}")
    print(str(sz1) + "|" + str(fs.exists("{}")) + "|" + str(sz2))
}}
"#,
            src_s, dst_s, src_s, src_s, dst_s, dst_s, src_s
        );
        let out = eval_code(&code).expect("fs_file_size_and_rename ok");
        assert_eq!(out, vec!["5|false|5"]);

        let err_dir = format!("fn main() {{ print(fs.file_size(\"{}\")) }}\n", dir_s);
        assert!(eval_code(&err_dir).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn eval_crypto_sha1_hmac_and_jwt() {
        let code = r#"
fn main() {
    print(crypto.sha1("abc"))
    print(crypto.hmac_sha256("key", "The quick brown fox jumps over the lazy dog"))
    let tok = crypto.jwt_sign("{\"sub\":\"42\"}", "mysecret")
    let ok = crypto.jwt_verify(tok, "mysecret")
    let bad_sec = crypto.jwt_verify(tok, "wrong")
    let alg_none = "eyJhbGciOiJub25lIiwidHlwIjoiSldUIn0.eyJzdWIiOiI0MiJ9."
    let bad_alg = crypto.jwt_verify(alg_none, "mysecret")
    print(ok.unwrap_or("none") + "|" + bad_sec.unwrap_or("none") + "|" + bad_alg.unwrap_or("none"))
}
"#;
        let out = eval_code(code).expect("crypto ok");
        assert_eq!(
            out,
            vec![
                "a9993e364706816aba3e25717850c26c9cd0d89d",
                "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8",
                "{\"sub\":\"42\"}|none|none",
            ]
        );
    }

    #[test]
    fn eval_regex_full_api() {
        let src = r#"
fn main() {
    let m1 = regex.is_match("^\\d{2,4}-[a-z]+$", "123-abc")
    let m2 = regex.match("^\\d+$", "12a")
    let f1 = match regex.find("<.*?>", "<a><b>") {
        Some(v) => v,
        None => "none",
    }
    let f2 = match regex.find("xyz", "abc") {
        Some(v) => v,
        None => "none",
    }
    let all = regex.find_all("\\d+", "a1 b22 c333")
    let rep = regex.replace("(\\w+)=(\\d+)", "x=1 y=2", "$2->$1($$)")
    let caps = match regex.captures("(\\d+)-(\\w+)", "item 42-ok!") {
        Some(cs) => cs[0] + "|" + cs[1] + "|" + cs[2],
        None => "none",
    }
    print(str(m1) + "|" + str(m2) + "|" + f1 + "|" + f2 + "|" + str(all.len()) + "|" + all[1] + "|" + rep + "|" + caps)
}
"#;
        let out = eval_code(src).expect("eval_regex_full_api");
        assert_eq!(
            out,
            vec!["true|false|<a>|none|3|22|1->x($) 2->y($)|42-ok|42|ok"]
        );

        let err = eval_code("fn main() { let _x = regex.is_match(\"[unclosed\", \"a\") }\n");
        assert!(err.is_err());
    }

    #[test]
    fn eval_crypto_aes_gcm_nist_and_tamper() {
        let src = r#"
fn main() {
    let k256 = bytes.from_hex("0000000000000000000000000000000000000000000000000000000000000000")
    let nonce = bytes.from_hex("000000000000000000000000")
    let pt16 = bytes.alloc(16)
    let aad0 = bytes.alloc(0)
    let c14 = crypto.aes_gcm_encrypt(k256, nonce, pt16, aad0)

    let key = bytes.from_str("0123456789abcdef0123456789abcdef")
    let iv = bytes.from_str("unique-iv-12")
    let msg = bytes.from_str("Hello AES-GCM!")
    let aad = bytes.from_str("hdr:v1")
    let sealed = crypto.aes_gcm_encrypt(key, iv, msg, aad)
    let ok = match crypto.aes_gcm_decrypt(key, iv, sealed, aad) {
        Some(v) => v.to_str(),
        None => "none",
    }
    let bad_aad = match crypto.aes_gcm_decrypt(key, iv, sealed, bytes.from_str("wrong")) {
        Some(v) => v.to_str(),
        None => "none",
    }
    var tampered = sealed
    tampered[0] = tampered[0] ^ 1
    let bad_ct = match crypto.aes_gcm_decrypt(key, iv, tampered, aad) {
        Some(v) => v.to_str(),
        None => "none",
    }
    print(c14.to_hex() + "|" + ok + "|" + bad_aad + "|" + bad_ct)
}
"#;
        let out = eval_code(src).expect("eval_crypto_aes_gcm_nist_and_tamper");
        assert_eq!(
            out,
            vec!["cea7403d4d606b6e074ec5d3baf39d18d0d1c8a799996bf0265b98b5d48ab919|Hello AES-GCM!|none|none"]
        );
    }

    #[test]
    fn eval_yaml_parse_full() {
        let src = r#"
schema Service {
    name: str,
    port: i64,
}
schema AppYaml {
    title: str,
    tags: list[str],
    services: list[Service],
    note: Option[str],
    script: str,
}
fn main() {
    let raw = "title: mora-yaml\ntags: [fast, safe]\nservices:\n  - name: api\n    port: 8080\n  - name: worker\n    port: 8081\nscript: |-\n  line1\n  line2\n"
    let cfg = yaml.parse(raw, AppYaml)
    let n = cfg.note.unwrap_or("none")
    print(cfg.title + "|" + cfg.tags[1] + "|" + cfg.services[0].name + ":" + str(cfg.services[1].port) + "|" + n + "|" + cfg.script)
}
"#;
        let out = eval_code(src).expect("eval_yaml_parse_full");
        assert_eq!(
            out,
            vec!["mora-yaml|safe|api:8081|none|line1\nline2"]
        );

        let err = eval_code("schema S { a: i64 }\nfn main() { let _x = yaml.parse(\"a: [1, 2\", S) }\n");
        assert!(err.is_err());
    }

    #[test]
    fn eval_gzip_and_zip_full() {
        let src = r#"
fn main() {
    let raw = bytes.from_str("Mora fast systems + AI language! Mora fast systems + AI language! Mora fast systems + AI language!")
    let gz = gzip.compress(raw)
    let back = gzip.decompress(gz)
    let ratio_ok = gz.len() < raw.len()

    var entries: map[str, Bytes] = {
        "hello.txt": bytes.from_str("hello zip world hello zip world hello zip world"),
        "bin/data.bin": bytes.from_hex("000102feff"),
    }
    let z = zip.create(entries)
    let names = zip.list(z)
    let ext = zip.extract(z)
    print(str(ratio_ok) + "|" + str(back == raw) + "|" + str(names.len()) + "|" + names[0] + "|" + ext["hello.txt"].to_str() + "|" + ext["bin/data.bin"].to_hex())
}
"#;
        let out = eval_code(src).expect("eval_gzip_and_zip_full");
        assert_eq!(
            out,
            vec!["true|true|2|bin/data.bin|hello zip world hello zip world hello zip world|000102feff"]
        );

        let err = eval_code("fn main() { let _x = gzip.decompress(bytes.from_hex(\"00112233\")) }\n");
        assert!(err.is_err());
    }
