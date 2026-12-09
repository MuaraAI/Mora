// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

    use super::*;
    use crate::check_source;

    #[test]
    fn lower_tensor_mlp_and_shape_list_coercion() {
        let code = r#"
fn step(x: f32[2, 4], w: f32[4, 3]) -> list[i64] {
    let h = relu(x @ w)
    let shp = h.shape
    let first: i64 = shp[0]
    print(first)
    return shp
}
fn main() {
    let out = step(zeros(2, 4), ones(4, 3))
    print(out.len())
}
"#;
        let src = SourceFile::new("ir_tensor.mr", code);
        let checked = check_source("ir_tensor.mr", code).unwrap();
        let ir = lower_program(&src, &checked).unwrap();
        let rendered = format!("{}", ir);
        assert!(rendered.contains("TENSOR_ZEROS"));
        assert!(rendered.contains("BIN MatMul"));
        assert!(rendered.contains("TENSOR_RELU"));
        assert!(rendered.contains("TENSOR_SHAPE"));
        assert!(rendered.contains("SHAPE_INDEX"));
        assert!(rendered.contains("SHAPE_TO_LIST"));
        assert!(rendered.contains("LIST_LEN"));
    }

    #[test]
    fn lower_sys_map_fs_os_proc_io_and_for_in() {
        let code = r#"
schema Node {
    name: str
    tags: list[str]
}
fn main() {
    var xs: list[Node] = [Node { name: "a", tags: [] }]
    xs.push(Node { name: "b", tags: ["t"] })
    for n in xs {
        print(n)
    }
    var m: map[str, i64] = { "x": 1 }
    m["y"] = 2
    let v: i64 = m["x"]
    let vd: i64 = m.get("z", 0)
    let has_y: bool = m.has("y")
    let rm: bool = m.remove("x")
    let ks: list[str] = m.keys()
    let vs: list[i64] = m.values()
    let joined: str = str.join(ks, ",")
    let args: list[str] = os.args()
    if !fs.exists("tmp_ir_check") {
        fs.mkdir("tmp_ir_check")
    }
    let line: str = io.read_line()
    let res: ProcResult = proc.run("echo", args, { "K": joined })
    io.eprint(res.status + v + vd + vs.len() + str(has_y).len() + str(rm).len() + line.len())
    if false {
        os.exit(1)
    }
}
"#;
        let src = SourceFile::new("ir_sys.mr", code);
        let checked = check_source("ir_sys.mr", code).unwrap();
        let ir = lower_program(&src, &checked).unwrap();
        let rendered = format!("{}", ir);
        for needle in [
            "schema Node",
            "LIST_NEW<",
            "LIST_PUSH<",
            "MAP_NEW<str, i64>",
            "MAP_SET<str, i64>",
            "MAP_GET<str, i64>",
            "MAP_GET_OR<str, i64>",
            "MAP_HAS<str>",
            "MAP_REMOVE<str, i64>",
            "MAP_KEYS<str>",
            "MAP_VALUES<i64>",
            "STR_JOIN(",
            "OS_ARGS()",
            "FS_EXISTS(",
            "FS_MKDIR(",
            "IO_READ_LINE()",
            "PROC_RUN(",
            "FIELD_GET",
            "EPRINT ",
            "OS_EXIT ",
            "LOOP_START",
        ] {
            assert!(rendered.contains(needle), "missing {} in:\n{}", needle, rendered);
        }
    }

    #[test]
    fn lower_rejects_interpreter_only_features_with_e0501() {
        let cases = [
            ("try_catch", "fn main() {\n    try {\n        print(1)\n    } catch e {\n        print(e.message)\n    }\n}\n"),
            ("py_eval", "fn main() {\n    let _v = py.eval(\"1 + 1\", i64)\n}\n"),
            ("llm_ask", "fn main() {\n    print(llm.ask(\"hi\"))\n}\n"),
        ];
        for (name, code) in cases {
            let src = SourceFile::new(format!("{}.mr", name), code);
            let checked = check_source(&format!("{}.mr", name), code).unwrap();
            let err = lower_program(&src, &checked).unwrap_err();
            assert!(
                err.iter().any(|d| d.code == codes::E0501_NATIVE_UNSUPPORTED),
                "{} expected E0501, got {:?}",
                name,
                err
            );
        }
    }

    #[test]
    fn lower_hybrid_subset_isolates_pure_tensor_kernels_from_agent_code() {
        let code = r#"
fn act_fn(x: f32[B, D]) -> f32[B, D] {
    return relu(x)
}

fn mlp_block(x: f32[B, D], w1: f32[D, D * 2], w2: f32[D * 2, D]) -> f32[B, D] {
    let h = act_fn(x @ w1)
    return h @ w2
}

fn log_tensor(x: f32[B, D]) -> f32 {
    print(x.shape)
    return sum(x)
}

fn pure_scalar(a: i64, b: i64) -> i64 {
    return a + b
}

fn main() {
    let h = db.exec(":memory:", "SELECT 1")
    try {
        let y = mlp_block(ones(2, 4), ones(4, 8), ones(8, 4))
        print(log_tensor(y))
        print(pure_scalar(1, 2))
    } catch e {
        print(e.message)
    }
    print(h)
}
"#;
        let src = SourceFile::new("hybrid_subset.mr", code);
        let checked = check_source("hybrid_subset.mr", code).unwrap();
        let (ir_prog, exports) = lower_hybrid_subset(&src, &checked).expect("expected subset");
        let export_names: Vec<&str> = exports.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(export_names, vec!["act_fn", "mlp_block"]);
        let fn_names: Vec<&str> = ir_prog.functions.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(fn_names, vec!["act_fn", "mlp_block"]);
    }

    #[test]
    fn lower_enums_option_result_match_and_try_op() {
        let code = r#"
enum Expr {
    Num(i64)
    Add(list[Expr])
}

fn safe_div(a: i64, b: i64) -> Result[i64, str] {
    if b == 0 {
        return Err("zero")
    }
    return Ok(a / b)
}

fn pipeline(a: i64, b: i64) -> Result[i64, str] {
    let q = safe_div(a, b)?
    return Ok(q + 1)
}

fn opt_chain(x: Option[i64]) -> Option[i64] {
    let v = x?
    return Some(v * 2)
}

fn eval(e: Expr) -> i64 {
    return match e {
        Expr::Num(n) => n
        Expr::Add(kids) => {
            var acc = 0
            for k in kids {
                acc = acc + eval(k)
            }
            return acc
        }
    }
}

fn main() {
    let e = Expr::Add([Expr::Num(3), Expr::Num(4)])
    print(eval(e))
    let o: Option[i64] = None
    print(opt_chain(o).is_none())
    print(pipeline(10, 2).unwrap_or(-1))
}
"#;
        let src = SourceFile::new("ir_sum.mr", code);
        let checked = check_source("ir_sum.mr", code).unwrap();
        let ir = lower_program(&src, &checked).unwrap();
        let rendered = format!("{}", ir);
        for needle in [
            "enum Expr",
            "ENUM_INIT Expr#",
            "OPTION_SOME<i64>",
            "OPTION_NONE<i64>",
            "RESULT_OK<i64, str>",
            "RESULT_ERR<i64, str>",
            "SUM_TAG<",
            "SUM_FIELD<",
        ] {
            assert!(
                rendered.contains(needle),
                "missing {} in:\n{}",
                needle,
                rendered
            );
        }

        // Direct by-value recursive enum must fail lowering with E0501
        let bad = r#"
enum BadCycle {
    Leaf
    Wrap(BadCycle)
}
fn main() {
    let x = BadCycle::Leaf
    print(x)
}
"#;
        let bad_src = SourceFile::new("bad_cycle.mr", bad);
        let bad_checked = check_source("bad_cycle.mr", bad).unwrap();
        let err = lower_program(&bad_src, &bad_checked).unwrap_err();
        assert!(
            err.iter().any(|d| d.code == codes::E0501_NATIVE_UNSUPPORTED),
            "expected E0501 for direct by-value cycle, got {:?}",
            err
        );
    }

    #[test]
    fn proc_spawn_and_child_proc_lower_cleanly() {
        let code = r#"
fn main() {
    let p: ChildProc = proc.spawn("echo", ["hi"])
    print(p.pid())
}
"#;
        let src = SourceFile::new("ir_child.mr", code);
        let checked = check_source("ir_child.mr", code).unwrap();
        let prog = lower_program(&src, &checked).expect("proc.spawn / ChildProc should lower");
        let main_fn = prog.functions.iter().find(|f| f.name == "main").unwrap();
        let rendered = format!("{}", prog);
        assert!(rendered.contains("PROC_SPAWN("), "missing PROC_SPAWN: {}", rendered);
        assert!(
            main_fn
                .instrs
                .iter()
                .any(|i| matches!(i, IrInstr::ChildProcOp { op: ChildProcOpKind::Pid, .. })),
            "missing ChildProcOp::Pid"
        );
    }

    #[test]
    fn chan_select_spawn_mutex_and_unix_lower_cleanly() {
        let code = r#"
fn worker(ch: chan[i64], m: Mutex[i64]) -> i64 {
    m.lock()
    let prev = m.swap(42)
    m.unlock()
    ch.send(prev)
    return prev + 1
}

fn main() {
    let ch: chan[i64] = chan.new(i64, 4)
    let m: Mutex[i64] = sync.mutex(10)
    let h: Task[i64] = spawn worker(ch, m)
    select {
        ch.recv() => v { print(v) }
        timeout(100) => { print("to") }
        default => {}
    }
    print(join(h))
    ch.close()
}
"#;
        let src = SourceFile::new("ir_conc.mr", code);
        let checked = check_source("ir_conc.mr", code).unwrap();
        let ir = lower_program(&src, &checked).expect("concurrency primitives lower cleanly");
        let rendered = format!("{}", ir);
        for needle in [
            "CHAN_NEW<i64>",
            "MUTEX_NEW<i64>",
            "SPAWN worker",
            "JOIN(",
            "SELECT_WAIT(",
            "MUTEX_LOCK(",
            "MUTEX_SWAP(",
            "MUTEX_UNLOCK(",
            "CHAN_CLOSE(",
        ] {
            assert!(
                rendered.contains(needle),
                "missing {} in:\n{}",
                needle,
                rendered
            );
        }
    }

    #[test]
    fn os_chmod_pid_and_unix_lower_while_signal_chan_rejected_with_e0501() {
        let ok_code = r#"
fn main() {
    let p: i64 = os.pid()
    os.chmod("/tmp/mora_ir_dummy", 0o600)
    print(p)
}
"#;
        let ok_src = SourceFile::new("ir_os_ok.mr", ok_code);
        let ok_checked = check_source("ir_os_ok.mr", ok_code).unwrap();
        let ir = lower_program(&ok_src, &ok_checked).expect("os.pid / os.chmod lower cleanly");
        assert!(
            ir.functions
                .iter()
                .flat_map(|f| &f.instrs)
                .any(|i| matches!(i, IrInstr::OsPid { .. })),
            "expected OsPid IR instr"
        );
        assert!(
            ir.functions
                .iter()
                .flat_map(|f| &f.instrs)
                .any(|i| matches!(i, IrInstr::OsChmod { .. })),
            "expected OsChmod IR instr"
        );

        let unix_code = r#"
fn main() {
    let s = unix.listen("/tmp/no.sock", 0o600)
    let _c = s.accept(1)
    s.close()
}
"#;
        let unix_src = SourceFile::new("ir_unix.mr", unix_code);
        let unix_checked = check_source("ir_unix.mr", unix_code).unwrap();
        let unix_ir = lower_program(&unix_src, &unix_checked).expect("unix.listen lowers cleanly");
        let rendered = format!("{}", unix_ir);
        assert!(rendered.contains("UNIX_LISTEN("));
        assert!(rendered.contains("UNIX_ACCEPT("));
        assert!(rendered.contains("UNIX_CLOSE_LISTENER("));

        let sig_code = r#"
fn main() {
    let sigs = os.signal_chan(["SIGTERM"])
    sigs.close()
}
"#;
        let sig_src = SourceFile::new("ir_sig.mr", sig_code);
        let sig_checked = check_source("ir_sig.mr", sig_code).unwrap();
        let sig_prog = lower_program(&sig_src, &sig_checked).expect("os.signal_chan should lower");
        let sig_rendered = format!("{}", sig_prog);
        assert!(
            sig_rendered.contains("OS_SIGNAL_CHAN("),
            "missing OS_SIGNAL_CHAN: {}",
            sig_rendered
        );
    }

    #[test]
    fn http_client_lowers_while_sse_rejected_with_e0501() {
        let req_code = r#"
fn main() {
    let r = http.request("GET", "http://127.0.0.1:8080/x")
    let t = http.get("http://127.0.0.1:8080/x")
    print(r.status)
    print(t)
}
"#;
        let req_src = SourceFile::new("ir_http_req.mr", req_code);
        let req_checked = check_source("ir_http_req.mr", req_code).unwrap();
        let req_ir = lower_program(&req_src, &req_checked).expect("http.request lowers cleanly");
        let rendered = format!("{}", req_ir);
        assert!(rendered.contains("HTTP_REQUEST("));
        assert!(rendered.contains("HTTP_TEXT("));

        let sse_code = r#"
fn main() {
    let c = http.sse("http://127.0.0.1:8080/events")
    c.close()
}
"#;
        let sse_src = SourceFile::new("ir_http_sse.mr", sse_code);
        let sse_checked = check_source("ir_http_sse.mr", sse_code).unwrap();
        let sse_ir = lower_program(&sse_src, &sse_checked).expect("http.sse lowers cleanly");
        let sse_rendered = format!("{}", sse_ir);
        assert!(sse_rendered.contains("HTTP_SSE("));
    }

    #[test]
    fn llm_chat_and_toml_parse_rejected_with_e0501() {
        let chat_code = r#"
fn main() {
    let r = llm.chat([{"role": "user", "content": "hi"}])
    print(r["content"])
}
"#;
        let chat_src = SourceFile::new("ir_llm_chat.mr", chat_code);
        let chat_checked = check_source("ir_llm_chat.mr", chat_code).unwrap();
        let chat_err = lower_program(&chat_src, &chat_checked).unwrap_err();
        assert!(
            chat_err
                .iter()
                .any(|d| d.code == codes::E0501_NATIVE_UNSUPPORTED),
            "expected E0501 for llm.chat, got {:?}",
            chat_err
        );

        let toml_code = r#"
schema Small {
    k: str,
}

fn main() {
    let s = toml.parse("k = \"v\"\n", Small)
    let y = yaml.parse("k: v\n", Small)
    print(s.k + y.k)
}
"#;
        let toml_src = SourceFile::new("ir_toml_yaml_parse.mr", toml_code);
        let toml_checked = check_source("ir_toml_yaml_parse.mr", toml_code).unwrap();
        let prog = lower_program(&toml_src, &toml_checked).expect("toml.parse and yaml.parse should lower");
        let main_fn = prog.functions.iter().find(|f| f.name == "main").unwrap();
        let cfg_count = main_fn
            .instrs
            .iter()
            .filter(|i| matches!(i, IrInstr::ConfigToJson { .. }))
            .count();
        assert_eq!(cfg_count, 2);
    }

    #[test]
    fn llm_decide_and_calibrate_rejected_with_e0501() {
        let decide_code = r#"
enum Sentiment {
    Positive
    Negative
}

fn main() {
    let d = llm.decide("bagus sekali", Sentiment)
    print(str(d.confidence))
}
"#;
        let decide_src = SourceFile::new("ir_llm_decide.mr", decide_code);
        let decide_checked = check_source("ir_llm_decide.mr", decide_code).unwrap();
        let decide_err = lower_program(&decide_src, &decide_checked).unwrap_err();
        assert!(
            decide_err
                .iter()
                .any(|d| d.code == codes::E0501_NATIVE_UNSUPPORTED),
            "expected E0501 for llm.decide, got {:?}",
            decide_err
        );

        let calibrate_code = r#"
fn main() {
    let p = calibrate.softmax([2.0, 1.0, 0.0])
    print(str(p[0]))
}
"#;
        let calibrate_src = SourceFile::new("ir_calibrate.mr", calibrate_code);
        let calibrate_checked = check_source("ir_calibrate.mr", calibrate_code).unwrap();
        let calibrate_err = lower_program(&calibrate_src, &calibrate_checked).unwrap_err();
        assert!(
            calibrate_err
                .iter()
                .any(|d| d.code == codes::E0501_NATIVE_UNSUPPORTED),
            "expected E0501 for calibrate.softmax, got {:?}",
            calibrate_err
        );
    }
