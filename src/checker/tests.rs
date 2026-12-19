// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

    use super::*;
    use crate::lexer::lex;
    use crate::parser::parse;

    fn check_code(code: &str) -> Result<CheckedProgram, Vec<Diagnostic>> {
        let src = SourceFile::new("test.mr", code);
        let tokens = lex(&src).expect("lex ok");
        let prog = parse(&src, &tokens).expect("parse ok");
        check(&src, prog)
    }

    #[test]
    fn linear_relu_passes_and_shape_error_fails() {
        let ok_code = r#"
fn linear_relu(x: f32[Batch, 512], w: f32[512, 256], b: f32[256]) -> f32[Batch, 256] {
    let hidden = x @ w + b
    return relu(hidden)
}

fn main() {
    let x = zeros(4, 512)
    let w = rand(512, 256)
    let b = zeros(256)
    let out = linear_relu(x, w, b)
    print(out.shape)
}
"#;
        assert!(check_code(ok_code).is_ok());

        let bad_code = r#"
fn linear_relu(x: f32[Batch, 512], w: f32[512, 256], b: f32[256]) -> f32[Batch, 256] {
    let hidden = x @ w + b
    return relu(hidden)
}

fn main() {
    let x = zeros(4, 512)
    let w = rand(256, 128)
    let b = zeros(256)
    let out = linear_relu(x, w, b)
    print(out.shape)
}
"#;
        let errs = check_code(bad_code).unwrap_err();
        assert!(!errs.is_empty());
        assert_eq!(errs[0].code, codes::E0301_MATMUL_SHAPE);
        assert!(errs[0].help.is_some());
    }

    #[test]
    fn symbolic_dim_mismatch_and_call_site_conflict() {
        let body_mismatch = r#"
fn bad(x: f32[N, A], y: f32[B, 64]) -> f32[N, 64] {
    return x @ y
}
"#;
        let errs = check_code(body_mismatch).unwrap_err();
        assert_eq!(errs[0].code, codes::E0303_SYMBOLIC_DIM_CONFLICT);
        assert!(errs[0].help.as_ref().unwrap().contains("pakai nama dim yang sama"));

        let call_conflict = r#"
fn dot(a: f32[D], b: f32[D]) -> f32 {
    return a @ b
}
fn main() {
    let r = dot(zeros(128), zeros(64))
    print(r)
}
"#;
        let errs = check_code(call_conflict).unwrap_err();
        assert_eq!(errs[0].code, codes::E0303_SYMBOLIC_DIM_CONFLICT);
    }

    #[test]
    fn runtime_dim_question_mark_and_boundary_annotation_rules() {
        let missing_ann = r#"
fn main() {
    let vecs = llm.embed(["hi"])
    print(vecs.shape)
}
"#;
        let errs = check_code(missing_ann).unwrap_err();
        assert_eq!(errs[0].code, codes::E0304_UNANNOTATED_BOUNDARY);

        let missing_question = r#"
fn main() {
    let vecs: f32[N, 1536] = llm.embed(["hi"])
    print(vecs.shape)
}
"#;
        let errs = check_code(missing_question).unwrap_err();
        assert_eq!(errs[0].code, codes::E0305_UNBOUND_DIM);
        assert!(errs[0].help.as_ref().unwrap().contains("?N"));

        let non_literal_rand = r#"
fn make(n: i64) -> f32[4, 128] {
    let t = rand(n, 128)
    return zeros(4, 128)
}
"#;
        let errs = check_code(non_literal_rand).unwrap_err();
        assert_eq!(errs[0].code, codes::E0304_UNANNOTATED_BOUNDARY);

        let valid_rag = r#"
schema Answer {
    text: str
    confidence: f32
}

fn top_doc(docs: list[str], vecs: f32[N, D], q: f32[D]) -> str {
    let scores = vecs @ q
    return docs[argmax(scores)]
}

fn main() {
    let docs = ["a", "b"]
    let vecs: f32[?N, 1536] = llm.embed(docs)
    let q: f32[1536] = llm.embed_one("q")
    let ctx = top_doc(docs, vecs, q)
    let ans: Answer = llm.ask(ctx, Answer)
    print(ans.text)
}
"#;
        assert!(check_code(valid_rag).is_ok());
    }

    #[test]
    fn immutability_and_spawn_join_checks() {
        let immut = r#"
fn main() {
    let x = 1
    x = 2
}
"#;
        let errs = check_code(immut).unwrap_err();
        assert_eq!(errs[0].code, codes::E0308_IMMUTABILITY);

        let spawn_ok = r#"
fn ask_one(i: i64) -> str {
    return llm.ask("item " + str(i))
}
fn main() {
    var tasks: list[Task[str]] = []
    for i in 0..5 {
        tasks.push(spawn ask_one(i))
    }
    for t in tasks {
        let out: str = join(t)
        print(out)
    }
}
"#;
        assert!(check_code(spawn_ok).is_ok());
    }

    #[test]
    fn while_loop_checks_bool_condition() {
        let ok = r#"
fn main() {
    var i = 0
    while i < 5 {
        if i == 2 {
            break
        }
        i = i + 1
    }
}
"#;
        assert!(check_code(ok).is_ok());

        let bad = r#"
fn main() {
    while 123 {
        break
    }
}
"#;
        let errs = check_code(bad).unwrap_err();
        assert_eq!(errs[0].code, codes::E0306_TYPE_MISMATCH);
    }

    #[test]
    fn http_serve_validates_handler_signature() {
        let ok = r#"
schema Ping {
    ok: bool
}
fn handle(req: Request) -> Response {
    let h = req.header("X-Test")
    if req.path == "/ping" {
        return http.json(200, Ping { ok: true })
    }
    return http.text(404, "missing:" + h)
}
fn main() {
    http.serve("127.0.0.1:8080", handle)
}
"#;
        assert!(check_code(ok).is_ok());

        let bad_sig = r#"
fn wrong(x: i64) -> str {
    return str(x)
}
fn main() {
    http.serve("127.0.0.1:8080", wrong)
}
"#;
        let errs = check_code(bad_sig).unwrap_err();
        assert_eq!(errs[0].code, codes::E0306_TYPE_MISMATCH);
        assert!(errs[0].help.as_ref().unwrap().contains("fn handle(req: Request) -> Response"));
    }

    #[test]
    fn gguf_load_requires_shape_annotation() {
        let missing = r#"
fn main() {
    let w = gguf.load("model.gguf", "blk.0.w")
    print(w.shape)
}
"#;
        let errs = check_code(missing).unwrap_err();
        assert_eq!(errs[0].code, codes::E0304_UNANNOTATED_BOUNDARY);

        let ok = r#"
fn main() {
    let names = gguf.tensors("model.gguf")
    let arch = gguf.meta("model.gguf", "general.architecture")
    let w: f32[32, 16] = gguf.load("model.gguf", "blk.0.w")
    let b: f32[?D] = gguf.load("model.gguf", "blk.0.b")
    print(arch + str(len(names)))
    print(w.shape)
    print(b.shape)
}
"#;
        assert!(check_code(ok).is_ok());
    }

    #[test]
    fn autograd_and_diff_tensor_ops_shape_checked() {
        let ok = r#"
fn main() {
    autograd.reset()
    let x: f32[2, 3] = json.parse("[[1,2,3],[4,5,6]]", f32[2, 3])
    let w: f32[3, 2] = autograd.track(rand(3, 2))
    let b = ones(2)
    let wt = transpose(w)
    let h = sigmoid(tanh(x @ w + b))
    let sm = softmax(h)
    let l1 = mse_loss(sm, zeros(2, 2))
    let l2 = cross_entropy(h, zeros(2, 2))
    let loss = l1 + l2 + mean(exp(h)) + mean(log(sm + 0.01))
    autograd.backward(loss)
    let gw = autograd.grad(w)
    let wd = autograd.detach(w) - 0.1 * gw
    print(wt.shape)
    print(wd.shape)
}
"#;
        assert!(check_code(ok).is_ok());

        let bad_mse = r#"
fn main() {
    let a = zeros(2, 3)
    let b = zeros(2, 4)
    print(mse_loss(a, b))
}
"#;
        let errs = check_code(bad_mse).unwrap_err();
        assert_eq!(errs[0].code, codes::E0302_BROADCAST_SHAPE);
    }

    #[test]
    fn python_bridge_types_and_boundary_checks() {
        let ok = r#"
schema PyStat {
    root: f32
    label: str
}
fn main() {
    let s: f32 = py.call("math", "sqrt", 9.0, f32)
    let p: PyStat = py.eval("{'root': 3.0, 'label': 'ok'}", PyStat)
    let t: f32[?N, 2] = py.eval("[[1, 2], [3, 4]]", f32[?N, 2])
    print(str(s) + ":" + p.label)
    print(t.shape)
}
"#;
        assert!(check_code(ok).is_ok());

        let bad_mismatch = r#"
schema PyStat {
    root: f32
    label: str
}
fn main() {
    let t: f32[2, 2] = py.eval("{'root': 1.0, 'label': 'x'}", PyStat)
    print(t.shape)
}
"#;
        let errs = check_code(bad_mismatch).unwrap_err();
        assert_eq!(errs[0].code, codes::E0306_TYPE_MISMATCH);

        let bad_arg = r#"
fn main() {
    let x = zeros(2)
    let r = py.call("math", "sqrt", x + x, f32)
    let u = zeros(0)
    let r2: f32 = py.call("bad", "fn", zeros(2), f32)
    print(str(r) + str(r2) + str(argmax(u)))
}
"#;
        assert!(check_code(bad_arg).is_ok());

        let bad_void_arg = r#"
fn helper() {
    print("hi")
}
fn main() {
    let s: str = py.call("os", "getcwd", helper(), str)
    print(s)
}
"#;
        let err_void = check_code(bad_void_arg).unwrap_err();
        assert_eq!(err_void[0].code, codes::E0306_TYPE_MISMATCH);
    }

    #[test]
    fn extern_fn_ffi_validation() {
        let ok = r#"
extern fn c_weighted_sum(a: f32, b: f32) -> f32
extern fn c_scale(x: f32[N, M], k: f32) -> f32[N, M]

fn main() {
    let x = ones(2, 3)
    let y = c_scale(x, 2.0)
    print(c_weighted_sum(1.0, 2.0))
    print(y.shape)
}
"#;
        assert!(check_code(ok).is_ok());

        let bad_list = r#"
extern fn bad_take(xs: list[str]) -> i64
fn main() {
    print(bad_take(["a"]))
}
"#;
        let errs = check_code(bad_list).unwrap_err();
        assert_eq!(errs[0].code, codes::E0306_TYPE_MISMATCH);
    }

    #[test]
    fn transformer_primitives_shape_checked() {
        let ok = r#"
fn step_block(x: f32[D], w: f32[D], table: f32[V, D], kc: f32[MaxS, D], vc: f32[MaxS, D], id: i64, pos: i64) -> f32[D] {
    let e = embed(table, id)
    let n = rmsnorm(x + e, w, 0.00001)
    let r = rope(silu(n), pos, 10000.0)
    let kc2 = cache_write(kc, pos, r)
    let vc2 = cache_write(vc, pos, n)
    return kv_attention(r, kc2, vc2, pos + 1)
}
fn main() {
    let x = ones(4)
    let w = ones(4)
    let tbl = ones(8, 4)
    let kc = zeros(16, 4)
    let vc = zeros(16, 4)
    let y = step_block(x, w, tbl, kc, vc, 1, 0)
    let q = ones(3, 4)
    let ca = causal_attention(q, q, q)
    print(y.shape)
    print(ca.shape)
}
"#;
        assert!(check_code(ok).is_ok());

        let bad_rms = r#"
fn main() {
    let x = ones(2, 4)
    let w = ones(8)
    print(rmsnorm(x, w, 0.00001))
}
"#;
        assert_eq!(check_code(bad_rms).unwrap_err()[0].code, codes::E0302_BROADCAST_SHAPE);

        let bad_rope_odd = r#"
fn main() {
    let x = ones(3)
    print(rope(x, 0, 10000.0))
}
"#;
        assert_eq!(check_code(bad_rope_odd).unwrap_err()[0].code, codes::E0302_BROADCAST_SHAPE);

        let bad_causal = r#"
fn main() {
    let q = ones(2, 4)
    let k = ones(3, 4)
    print(causal_attention(q, k, q))
}
"#;
        assert_eq!(check_code(bad_causal).unwrap_err()[0].code, codes::E0302_BROADCAST_SHAPE);
    }

    #[test]
    fn phase1_second_brain_and_mcp_checks() {
        let ok = r#"
schema NoteRow {
    id: i64
    title: str
}
schema AskIn {
    query: str
    k: i64
}
schema AskOut {
    hits: list[NoteRow]
    top_score: f32
}
fn handle_ask(inp: AskIn) -> AskOut {
    let docs: f32[?N, ?D] = db.load_vecs(":memory:", "vecs")
    let one: f32[?D] = db.get_vec(":memory:", "vecs", "k1")
    let nrm = l2_norm(one)
    let scores = cosine_sim(docs, one)
    let idxs = topk(scores, inp.k)
    let best = scores[idxs[0]]
    let _parts = str.split(str.lower(inp.query), " ")
    let _joined = str.join(_parts, "-")
    let _now = time.now_ms()
    io.eprint(nrm)
    let rows = db.query_params(":memory:", "SELECT id, title FROM notes WHERE title = ?1", [str.trim(inp.query)], NoteRow)
    return AskOut { hits: rows, top_score: best }
}
fn main() {
    mcp.tool("ask", "Search notes", handle_ask)
}
"#;
        assert!(check_code(ok).is_ok());

        let bad_unannotated = r#"
fn main() {
    let m = db.load_vecs(":memory:", "vecs")
    print(m)
}
"#;
        assert_eq!(
            check_code(bad_unannotated).unwrap_err()[0].code,
            codes::E0304_UNANNOTATED_BOUNDARY
        );

        let bad_vec = r#"
fn main() {
    let v = db.get_vec(":memory:", "vecs", "k1")
    print(v)
}
"#;
        assert_eq!(
            check_code(bad_vec).unwrap_err()[0].code,
            codes::E0304_UNANNOTATED_BOUNDARY
        );

        let bad_mcp_sig = r#"
fn wrong(a: str, b: str) -> str {
    return a + b
}
fn main() {
    mcp.tool("wrong", "Bad handler", wrong)
}
"#;
        assert_eq!(
            check_code(bad_mcp_sig).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );
    }

    #[test]
    fn phase1_sprint2_stream_and_multi_worker_checks() {
        let ok = r#"
fn on_tok(chunk: str) {
    io.eprint(chunk)
}
fn handle(req: Request) -> Response {
    return http.text(200, req.path)
}
fn main() {
    let a: str = llm.stream("hi")
    let b: str = llm.stream("hi", on_tok)
    print(a + b)
    if false {
        http.serve("127.0.0.1:0", handle, 4)
        mcp.serve_http("127.0.0.1:0", "srv", "0.1.0", 2)
    }
}
"#;
        assert!(check_code(ok).is_ok());

        let bad_cb = r#"
fn bad_tok(chunk: str) -> i64 {
    return len(chunk)
}
fn main() {
    let _s = llm.stream("hi", bad_tok)
}
"#;
        assert_eq!(
            check_code(bad_cb).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        let bad_workers = r#"
fn handle(req: Request) -> Response {
    return http.text(200, "ok")
}
fn main() {
    http.serve("127.0.0.1:0", handle, "four")
}
"#;
        assert_eq!(
            check_code(bad_workers).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        let bad_mcp_workers = r#"
fn main() {
    mcp.serve_http("127.0.0.1:0", "srv", "0.1.0", true)
}
"#;
        assert_eq!(
            check_code(bad_mcp_workers).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );
    }

    #[test]
    fn tahap0_1_map_os_proc_and_str_byte_checks() {
        let ok = r#"
fn use_map(m: map[str, i64]) -> i64 {
    if m.has("k") {
        return m["k"] + len(m)
    }
    return m.get("missing", 42)
}

fn main() {
    let empty: map[str, i64] = {}
    var counts: map[str, i64] = { "a": 1, "b": 2 }
    counts["c"] = 3
    let removed: bool = counts.remove("a")
    let ks: list[str] = counts.keys()
    let vs: list[i64] = counts.values()
    let n: i64 = counts.len()

    let ints: map[i64, str] = { 1: "one" }
    let flags: map[bool, i64] = { true: 1, false: 0 }

    let args: list[str] = os.args()
    let b: i64 = str.byte_at("AZ", 0)
    let ch: str = str.from_byte(b)
    let env_map: map[str, str] = { "MORA_ENV": "1" }
    let res: ProcResult = proc.run("echo", ["hello"], env_map)
    let res2: ProcResult = proc.run("echo", args)
    print(str(empty.len()) + str(removed) + str(len(ks)) + str(len(vs)) + str(n))
    print(ints[1] + str(flags[true]) + ch + res.stdout + res.stderr + str(res2.status))
    if false {
        os.exit(0)
    }
}
"#;
        assert!(check_code(ok).is_ok(), "expected ok: {:?}", check_code(ok).err());

        let unannotated_empty = r#"
fn main() {
    let m = {}
    print(m)
}
"#;
        assert!(check_code(unannotated_empty).is_err());

        let bad_key = r#"
fn main() {
    let m: map[f32, i64] = {}
    print(m)
}
"#;
        assert_eq!(check_code(bad_key).unwrap_err()[0].code, codes::E0306_TYPE_MISMATCH);

        let immut_assign = r#"
fn main() {
    let m: map[str, i64] = { "a": 1 }
    m["b"] = 2
}
"#;
        assert_eq!(
            check_code(immut_assign).unwrap_err()[0].code,
            codes::E0308_IMMUTABILITY
        );

        let immut_remove = r#"
fn main() {
    let m: map[str, i64] = { "a": 1 }
    m.remove("a")
}
"#;
        assert_eq!(
            check_code(immut_remove).unwrap_err()[0].code,
            codes::E0308_IMMUTABILITY
        );

        let bad_exit = r#"
fn main() {
    os.exit("1")
}
"#;
        assert_eq!(check_code(bad_exit).unwrap_err()[0].code, codes::E0306_TYPE_MISMATCH);

        let bad_proc_env = r#"
fn main() {
    let _r: ProcResult = proc.run("echo", ["hi"], { "K": 1 })
}
"#;
        assert!(check_code(bad_proc_env).is_err());
    }

    #[test]
    fn symbolic_dim_arithmetic_unification_and_errors() {
        let valid_code = r#"
fn ffn(x: f32[Batch, D], w1: f32[D, D * 4], w2: f32[D * 4, D]) -> f32[Batch, D] {
    let h = relu(x @ w1)
    return h @ w2
}

fn concat_equiv(a: f32[Batch, A + B], b: f32[B + A, D]) -> f32[Batch, D] {
    return a @ b
}

fn split_head(x: f32[Batch, (H * Dh) / H], w: f32[Dh, 2]) -> f32[Batch, 2] {
    return x @ w
}

fn reverse_order(w: f32[D * 4, D], x: f32[Batch, D * 4]) -> f32[Batch, D] {
    return x @ w
}

fn half_out(x: f32[Batch, D * 2]) -> f32[Batch, D * 2] {
    return x
}

fn runtime_arith() -> f32[6] {
    let v: f32[?N * 2] = ones(6)
    return ones(6)
}

fn main() {
    let x = zeros(2, 16)
    let w1 = ones(16, 64)
    let w2 = ones(64, 16)
    let y = ffn(x, w1, w2)
    let y2 = reverse_order(w2, ones(2, 64))
    let z = concat_equiv(ones(2, 10), ones(10, 4))
    let s = split_head(ones(2, 8), ones(8, 2))
    let inv = half_out(ones(4, 10))
    let r = runtime_arith()
    print(y.shape)
    print(y2.shape)
    print(z.shape)
    print(s.shape)
    print(inv.shape)
    print(r.shape)
}
"#;
        assert!(
            check_code(valid_code).is_ok(),
            "errs={:?}",
            check_code(valid_code).unwrap_err()
        );

        let bad_ffn = r#"
fn ffn(x: f32[Batch, D], w1: f32[D, D * 4], w2: f32[D * 4, D]) -> f32[Batch, D] {
    return relu(x @ w1) @ w2
}
fn main() {
    let _y = ffn(zeros(2, 16), ones(16, 32), ones(32, 16))
}
"#;
        let errs = check_code(bad_ffn).unwrap_err();
        assert_eq!(errs[0].code, codes::E0303_SYMBOLIC_DIM_CONFLICT);

        let bad_odd_inv = r#"
fn half_out(x: f32[Batch, D * 2]) -> f32[Batch, D * 2] {
    return x
}
fn main() {
    let _y = half_out(ones(4, 9))
}
"#;
        assert_eq!(
            check_code(bad_odd_inv).unwrap_err()[0].code,
            codes::E0303_SYMBOLIC_DIM_CONFLICT
        );

        let bad_div_zero = r#"
fn f(x: f32[D / 0]) -> f32[D] {
    return x
}
"#;
        assert_eq!(
            check_code(bad_div_zero).unwrap_err()[0].code,
            codes::E0301_MATMUL_SHAPE
        );

        let bad_non_int_div = r#"
fn f(x: f32[5 / 2]) -> f32[2] {
    return x
}
"#;
        assert_eq!(
            check_code(bad_non_int_div).unwrap_err()[0].code,
            codes::E0301_MATMUL_SHAPE
        );

        let bad_concat_equiv = r#"
fn concat_equiv(a: f32[Batch, A + B], b: f32[B + A, D]) -> f32[Batch, D] {
    return a @ b
}
fn main() {
    let _z = concat_equiv(ones(2, 10), ones(9, 4))
}
"#;
        assert_eq!(
            check_code(bad_concat_equiv).unwrap_err()[0].code,
            codes::E0303_SYMBOLIC_DIM_CONFLICT
        );
    }

    #[test]
    fn enum_option_result_and_exhaustive_match_checker() {
        let ok_code = r#"
enum Reply {
    Text(str)
    Tool(str, i64)
    Empty
}

fn wrap_tensor(x: f32[Batch, D]) -> Option[f32[Batch, D]] {
    return Some(x)
}

fn fetch(ok_flag: bool) -> Result[Reply, str] {
    if ok_flag {
        return Ok(Reply::Tool("search", 2))
    }
    return Err("timeout")
}

fn describe(res: Result[Reply, str], opt: Option[i64], code: i64) -> i64 {
    let head = match code {
        0 => 10
        -1 => {
            return -1
        }
        _ => 1
    }
    let val = opt.unwrap_or(head)
    let _b = opt.is_some() && !opt.is_none() && res.is_ok() && !res.is_err()
    let _o1: Option[Reply] = res.ok()
    let _o2: Option[str] = res.err()
    let rep = match res {
        Ok(r) => r
        Err(_) => {
            return val
        }
    }
    let extra = match rep {
        Reply::Text(s) => len(s)
        Reply::Tool(name, n) => len(name) + n
        Reply::Empty => 0
    }
    return val + extra
}

fn main() {
    let ot: Option[f32[2, 4]] = wrap_tensor(ones(2, 4))
    assert(ot != None)
    let n: Option[i64] = None
    print(describe(fetch(true), n, 0))
}
"#;
        check_code(ok_code).expect("enum/option/result program should typecheck");

        // Non-exhaustive enum match -> E0310
        let non_exh_enum = r#"
enum Color {
    Red
    Green
    Blue
}
fn code(c: Color) -> i64 {
    return match c {
        Color::Red => 1
        Color::Green => 2
    }
}
"#;
        let errs = check_code(non_exh_enum).unwrap_err();
        assert_eq!(errs[0].code, codes::E0310_CONTROL_FLOW);
        assert!(errs[0].message.contains("Color::Blue"));

        // Non-exhaustive Option -> E0310
        let non_exh_opt = r#"
fn get(o: Option[i64]) -> i64 {
    return match o {
        Some(v) => v
    }
}
"#;
        assert_eq!(
            check_code(non_exh_opt).unwrap_err()[0].code,
            codes::E0310_CONTROL_FLOW
        );

        // Non-exhaustive Result -> E0310
        let non_exh_res = r#"
fn get(r: Result[i64, str]) -> i64 {
    return match r {
        Ok(v) => v
    }
}
"#;
        assert_eq!(
            check_code(non_exh_res).unwrap_err()[0].code,
            codes::E0310_CONTROL_FLOW
        );

        // Non-exhaustive bool / i64 without '_' -> E0310
        let non_exh_bool = r#"
fn f(b: bool) -> i64 {
    return match b {
        true => 1
    }
}
"#;
        assert_eq!(
            check_code(non_exh_bool).unwrap_err()[0].code,
            codes::E0310_CONTROL_FLOW
        );

        let non_exh_i64 = r#"
fn f(x: i64) -> i64 {
    return match x {
        1 => 10
    }
}
"#;
        assert_eq!(
            check_code(non_exh_i64).unwrap_err()[0].code,
            codes::E0310_CONTROL_FLOW
        );

        // Wrong variant payload arity -> E0306
        let bad_arity = r#"
enum Msg {
    Pair(i64, str)
}
fn f(m: Msg) -> i64 {
    return match m {
        Msg::Pair(a) => a
    }
}
"#;
        assert_eq!(
            check_code(bad_arity).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        // Duplicate variant arm -> E0309
        let dup_arm = r#"
fn f(o: Option[i64]) -> i64 {
    return match o {
        Some(a) => a
        Some(b) => b
        None => 0
    }
}
"#;
        assert_eq!(
            check_code(dup_arm).unwrap_err()[0].code,
            codes::E0309_DUPLICATE_DECL
        );

        // Arm return type mismatch -> E0306
        let bad_arm_ty = r#"
fn f(o: Option[i64]) -> i64 {
    let x = match o {
        Some(a) => a
        None => "bad"
    }
    return x
}
"#;
        assert_eq!(
            check_code(bad_arm_ty).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );
    }

    #[test]
    fn try_op_type_checking_and_errors() {
        let valid = r#"
fn get_opt(flag: bool) -> Option[i64] {
    if flag {
        return Some(10)
    }
    return None
}

fn add_opts(a: bool, b: bool) -> Option[str] {
    let sum = get_opt(a)? + get_opt(b)?
    return Some(str(sum))
}

fn parse_pos(n: i64) -> Result[i64, str] {
    if n < 0 {
        return Err("neg")
    }
    return Ok(n)
}

fn combine_res(a: i64, b: i64) -> Result[str, str] {
    let total = parse_pos(a)? + parse_pos(b)?
    return Ok(str(total))
}

fn main() {
    print(add_opts(true, true))
    print(combine_res(3, 4))
}
"#;
        check_code(valid).expect("valid try op program should typecheck");

        // Using ? on Option inside Result function -> E0306
        let opt_in_res = r#"
fn f(o: Option[i64]) -> Result[i64, str] {
    let x = o?
    return Ok(x)
}
"#;
        assert_eq!(
            check_code(opt_in_res).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        // Using ? with mismatched Result error type -> E0306
        let mismatched_err = r#"
fn f(r: Result[i64, i64]) -> Result[i64, str] {
    let x = r?
    return Ok(x)
}
"#;
        assert_eq!(
            check_code(mismatched_err).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        // Using ? in void fn -> E0306
        let in_void = r#"
fn main() {
    let o: Option[i64] = Some(1)
    let _x = o?
}
"#;
        assert_eq!(
            check_code(in_void).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        // Using ? on non-Option/Result -> E0306
        let on_int = r#"
fn f(x: i64) -> Option[i64] {
    return Some(x?)
}
"#;
        assert_eq!(
            check_code(on_int).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );
    }

    #[test]
    fn proc_spawn_and_child_proc_methods_type_checked() {
        let ok = r#"
fn talk(env_map: map[str, str]) -> i64 {
    let p: ChildProc = proc.spawn("sh", ["-c", "cat"], env_map)
    let pid: i64 = p.pid()
    let alive: bool = p.is_alive()
    p.write("hi")
    p.write_line(" there")
    let out1: Option[str] = p.read_line()
    let out2: Option[str] = p.read_line(100)
    let err1: Option[str] = p.read_stderr_line()
    let err2: Option[str] = p.read_stderr_line(50)
    let nonblk: Option[str] = p.try_read_line()
    p.close_stdin()
    p.kill()
    let _code: i64 = p.wait(500)
    if pid > 0 && alive && out1.is_some() && out2.is_some() && err1.is_some() && err2.is_some() && nonblk.is_some() {
        return p.wait()
    }
    return 0
}
fn main() {
    print(talk({}))
}
"#;
        assert!(check_code(ok).is_ok());

        // ChildProc disallowed inside schema field -> E0306
        let bad_schema = r#"
schema Bad {
    child: ChildProc
}
fn main() {}
"#;
        assert_eq!(
            check_code(bad_schema).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        // Wrong arg type to proc.spawn and ChildProc.read_line -> E0306 / E0311
        let bad_call = r#"
fn main() {
    let p = proc.spawn("sh", ["-c", "cat"])
    let _o = p.read_line("not_i64")
}
"#;
        assert_eq!(
            check_code(bad_call).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        let bad_arity = r#"
fn main() {
    let p = proc.spawn("sh", ["-c", "cat"])
    p.kill(1)
}
"#;
        assert_eq!(
            check_code(bad_arity).unwrap_err()[0].code,
            codes::E0311_INVALID_CALL
        );
    }

    #[test]
    fn chan_and_select_typechecking() {
        let ok = r#"
fn worker(c: chan[i64]) {
    let sent: bool = c.send(42)
    let tried: bool = c.try_send(43)
    if sent && tried {
        c.close()
    }
}

fn diverge_via_select(c: chan[i64]) -> i64 {
    select {
        c.recv() => msg {
            return msg.unwrap_or(0)
        }
        timeout(25) => {
            return -1
        }
    }
}

fn main() {
    let c1: chan[i64] = chan.new(i64)
    let c2: chan[str] = chan(4)
    let _c3: chan[chan[i64]] = chan.new(chan[i64], 2)
    let p: ChildProc = proc.spawn("sh", ["-c", "cat"])
    worker(c1)
    let closed: bool = c1.is_closed()
    let qlen: i64 = c1.len() + len(c1)
    let r1: Option[i64] = c1.try_recv()
    let r2: Option[i64] = c1.recv(50)
    let _picked: str = select {
        let s = c2.recv() => s.unwrap_or("closed")
        let line = p.read_line() => line.unwrap_or("eof")
        let _err = p.read_stderr_line() => "err"
        timeout(10) => "timeout"
    }
    select {
        c2.recv() => s {
            print(s.unwrap_or("closed"))
        }
        p.read_line() => line {
            print(line.unwrap_or("eof"))
            p.close_stdin()
        }
        p.read_stderr_line() => _ { }
        default => { }
    }
    if closed && qlen >= 0 && r1.is_none() && r2.is_none() {
        print(diverge_via_select(c1))
    }
}
"#;
        assert!(check_code(ok).is_ok());

        // chan() without chan[T] expectation -> E0306
        let bad_unannotated = r#"
fn main() {
    let _c = chan()
}
"#;
        assert_eq!(
            check_code(bad_unannotated).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        // chan[T] disallowed inside schema field -> E0306
        let bad_schema = r#"
schema BadChan {
    ch: chan[i64]
}
fn main() {}
"#;
        assert_eq!(
            check_code(bad_schema).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        // Wrong element type passed to .send() -> E0306
        let bad_send = r#"
fn main() {
    let c = chan.new(i64)
    c.send("wrong")
}
"#;
        assert_eq!(
            check_code(bad_send).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        // Mismatched select arm expression types -> E0306
        let bad_arm_ty = r#"
fn main() {
    let c = chan.new(i64)
    let _x: i64 = select {
        c.recv() => _ 10
        default => "bad"
    }
}
"#;
        assert_eq!(
            check_code(bad_arm_ty).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        // Duplicate default arm in select -> E0310
        let dup_default = r#"
fn main() {
    select {
        default => 1
        default => 2
    }
}
"#;
        assert_eq!(
            check_code(dup_default).unwrap_err()[0].code,
            codes::E0310_CONTROL_FLOW
        );

        // Empty select -> E0310
        let empty_select = r#"
fn main() {
    select {}
}
"#;
        assert_eq!(
            check_code(empty_select).unwrap_err()[0].code,
            codes::E0310_CONTROL_FLOW
        );
    }

    #[test]
    fn os_signals_unix_and_radix_literals_typechecking() {
        let ok = r#"
fn handle_conn(c: UnixStream) -> str {
    c.write_line("hi")
    let r: Option[str] = c.read_line(100)
    let p: str = c.path()
    c.close()
    return "accepted:" + p + ":" + r.unwrap_or("eof")
}

fn accept_once(srv: UnixListener, sigs: chan[str]) -> str {
    let conn_ch: chan[UnixStream] = chan.new(UnixStream)
    assert(conn_ch.is_closed() == false)
    return select {
        let acc = srv.accept() => match acc {
            Some(c) => handle_conn(c)
            None => "closed"
        }
        let s = sigs.recv() => "sig:" + s.unwrap_or("eof")
        timeout(50) => "timeout"
    }
}

fn main() {
    let mode_oct: i64 = 0o600
    let mask_hex: i64 = 0x1_FF
    let _combined: i64 = mode_oct + mask_hex
    let p: i64 = os.pid()
    os.chmod("/tmp/mora_chk_dummy", 0o600)
    let sigs: chan[str] = os.signal_chan(["SIGTERM", "SIGINT"])
    let srv: UnixListener = unix.listen("/tmp/mora_chk.sock", 0o600)
    let cli: UnixStream = unix.connect(srv.path())
    select {
        srv.accept() => _ {}
        cli.read_line() => line {
            print(line.unwrap_or(""))
        }
        default => {}
    }
    cli.write("x")
    cli.close()
    print(str(p) + ":" + accept_once(srv, sigs))
    srv.close()
}
"#;
        let res = check_code(ok);
        assert!(res.is_ok(), "unexpected errors: {:?}", res);

        // UnixListener disallowed inside schema -> E0306
        let bad_schema = r#"
schema BadUnix {
    srv: UnixListener
}
fn main() {}
"#;
        assert_eq!(
            check_code(bad_schema).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        // Wrong type for os.chmod mode -> E0306
        let bad_chmod = r#"
fn main() {
    os.chmod("/tmp/x", "0600")
}
"#;
        assert_eq!(
            check_code(bad_chmod).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        // Wrong element type for os.signal_chan -> E0306
        let bad_sig = r#"
fn main() {
    let _c = os.signal_chan([15])
}
"#;
        assert_eq!(
            check_code(bad_sig).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        // Invalid octal literal -> E0103
        let src = SourceFile::new("bad_oct.mr", "fn main() { let x = 0o89 }");
        let lex_err = crate::lexer::lex(&src).unwrap_err();
        assert_eq!(lex_err[0].code, codes::E0103_INVALID_NUMBER);
    }

    #[test]
    fn http_request_sse_and_headers_type_check() {
        let ok = r#"
fn handle(req: Request) -> Response {
    let hdrs: map[str, str] = req.headers
    let ua: str = req.header("User-Agent")
    return http.response(201, "text/plain", ua + str(hdrs.len()), {"X-Out": "ok"})
}

fn main() {
    let r1: Response = http.request("GET", "http://127.0.0.1:8080/a")
    let r2: Response = http.request("PUT", "http://127.0.0.1:8080/b", {"Authorization": "Bearer t"}, "body", 1000)
    let _st: i64 = r1.status
    let _hdrs: map[str, str] = r2.headers
    let _h: str = r2.header("X-Echo")
    let ch1: chan[map[str, str]] = http.sse("http://127.0.0.1:8080/ev")
    let ch2: chan[map[str, str]] = http.sse("http://127.0.0.1:8080/ev", {"Accept": "text/event-stream"}, "{}", "POST")
    ch1.close()
    ch2.close()
    if false {
        http.serve("127.0.0.1:0", handle)
    }
}
"#;
        let res = check_code(ok);
        assert!(res.is_ok(), "unexpected checker errors: {:?}", res);

        // Wrong headers type for http.request -> E0306
        let bad_req = r#"
fn main() {
    let _r = http.request("GET", "http://127.0.0.1:8080", 123)
}
"#;
        assert_eq!(
            check_code(bad_req).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        // Wrong arity for http.sse -> E0311
        let bad_sse = r#"
fn main() {
    let _c = http.sse()
}
"#;
        assert_eq!(
            check_code(bad_sse).unwrap_err()[0].code,
            codes::E0311_INVALID_CALL
        );

        // Wrong arg for resp.header -> E0306
        let bad_resp_hdr = r#"
fn main() {
    let r = http.response(200, "text/plain", "hi", {})
    let _v = r.header(42)
}
"#;
        assert_eq!(
            check_code(bad_resp_hdr).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );
    }

    #[test]
    fn llm_chat_and_toml_parse_type_checking() {
        let ok = r#"
schema ServerItem {
    host: str,
    port: i64,
}

schema AppCfg {
    name: str,
    note: Option[str],
    servers: list[ServerItem],
}

fn main() {
    let cfg: AppCfg = toml.parse("name = \"demo\"\n[[servers]]\nhost = \"127.0.0.1\"\nport = 8080\n", AppCfg)
    let _n: Option[str] = cfg.note

    let msgs = [{"role": "user", "content": "hi"}]
    let r1: map[str, str] = llm.chat(msgs)
    let tools = [{"name": "ping", "schema": "ServerItem"}]
    let r2: map[str, str] = llm.chat(msgs, tools, {"model": "m", "temperature": "0.1"})
    let _s: str = r1["content"] + r2["finish_reason"]
}
"#;
        let res = check_code(ok);
        assert!(res.is_ok(), "unexpected checker errors: {:?}", res);

        // Wrong options type for llm.chat -> E0306
        let bad_opts = r#"
fn main() {
    let _r = llm.chat([{"role": "user", "content": "hi"}], [], 42)
}
"#;
        assert_eq!(
            check_code(bad_opts).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        // Wrong arity for toml.parse -> E0311
        let bad_toml = r#"
fn main() {
    let _x = toml.parse("a = 1")
}
"#;
        assert_eq!(
            check_code(bad_toml).unwrap_err()[0].code,
            codes::E0311_INVALID_CALL
        );
    }

    #[test]
    fn impl_methods_on_schema_and_enum_type_checks_and_errors() {
        let ok = r#"
schema Counter {
    n: i64
}

impl Counter {
    fn new(v: i64) -> Self {
        return Self { n: v }
    }

    fn get(self) -> i64 {
        return self.n
    }

    fn inc(var self, d: i64) -> i64 {
        self.n = self.n + d
        return self.n
    }

    fn len(self) -> i64 {
        return self.n
    }
}

enum Mode {
    Idle,
    Active(i64),
}

impl Mode {
    fn active_one() -> Self {
        return Self::Active(1)
    }

    fn val(self) -> i64 {
        return match self {
            Self::Idle => 0
            Self::Active(v) => v
        }
    }

    fn activate(var self, v: i64) {
        self = Self::Active(v)
    }
}

fn main() {
    var c = Counter::new(1)
    let _g = c.get()
    let _n = c.inc(2)
    let _l = c.len()
    var m = Mode::active_one()
    let _mv = m.val()
    m.activate(9)
}
"#;
        let res = check_code(ok);
        assert!(res.is_ok(), "unexpected checker error: {:?}", res);

        // Immutable variable calling var self -> E0308
        let mut_on_let = r#"
schema Counter { n: i64 }
impl Counter {
    fn inc(var self) { self.n = self.n + 1 }
}
fn main() {
    let c = Counter { n: 0 }
    c.inc()
}
"#;
        assert_eq!(
            check_code(mut_on_let).unwrap_err()[0].code,
            codes::E0308_IMMUTABILITY
        );

        // Calling associated function with dot syntax -> E0311
        let dot_assoc = r#"
schema Point { x: i64 }
impl Point {
    fn zero() -> Self { return Self { x: 0 } }
}
fn main() {
    let p = Point::zero()
    let _q = p.zero()
}
"#;
        assert_eq!(
            check_code(dot_assoc).unwrap_err()[0].code,
            codes::E0311_INVALID_CALL
        );

        // Enum method colliding with variant name -> E0309
        let enum_collision = r#"
enum State {
    Ready,
}
impl State {
    fn Ready(self) -> i64 { return 1 }
}
fn main() {}
"#;
        assert_eq!(
            check_code(enum_collision).unwrap_err()[0].code,
            codes::E0309_DUPLICATE_DECL
        );

        // Unknown impl target -> E0307
        let bad_target = r#"
impl Missing {
    fn ok() -> i64 { return 1 }
}
fn main() {}
"#;
        assert_eq!(
            check_code(bad_target).unwrap_err()[0].code,
            codes::E0307_UNDEFINED_SYMBOL
        );

        // Namespace spawn call (llm.stream) must keep working while `spawn c.inc(1)` fails E0311
        let ok_spawn_ns = r#"
fn main() {
    let t = spawn llm.stream("hi")
    let _res = join(t)
}
"#;
        assert!(check_code(ok_spawn_ns).is_ok());

        let bad_spawn_mut = r#"
schema C { n: i64 }
impl C {
    fn inc(var self, by: i64) -> i64 {
        self.n = self.n + by
        return self.n
    }
}
fn main() {
    var c = C { n: 0 }
    let _t = spawn c.inc(1)
}
"#;
        assert_eq!(
            check_code(bad_spawn_mut).unwrap_err()[0].code,
            codes::E0311_INVALID_CALL
        );
    }

    #[test]
    fn ffi_ptr_c_abi_schema_and_callback_validation() {
        let ok = r#"
schema Point {
    x: i64
    y: i64
}

schema BoxedPoint {
    origin: Point
    handle: Ptr
}

extern fn c_create_box(p: BoxedPoint) -> Ptr
extern fn c_invoke(cb: Ptr, a: i64) -> i64

fn on_event(x: i64, ctx: Ptr) -> i64 {
    if ffi.is_null(ctx) {
        return x + 1
    }
    return x + ffi.to_int(ctx)
}

fn main() {
    let n = ffi.null()
    let p = ffi.from_int(42)
    let raw = ffi.to_int(p)
    let cb = ffi.callback(on_event)
    let bp = BoxedPoint { origin: Point { x: 1, y: 2 }, handle: n }
    let h = c_create_box(bp)
    let r = c_invoke(cb, raw)
    print(ffi.is_null(h))
    print(h == n)
    print(r)
}
"#;
        assert!(check_code(ok).is_ok());

        let bad_schema_extern = r#"
schema NonCAbi {
    items: list[i64]
}
extern fn take_bad(x: NonCAbi) -> i64
fn main() {
    print(1)
}
"#;
        assert_eq!(
            check_code(bad_schema_extern).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        let bad_cb = r#"
fn bad_sig(xs: list[i64]) -> i64 {
    return len(xs)
}
fn main() {
    let _p = ffi.callback(bad_sig)
}
"#;
        assert_eq!(
            check_code(bad_cb).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );
    }

    #[test]
    fn mutex_typechecking_and_errors() {
        let ok = r#"
fn worker(m: Mutex[i64]) -> i64 {
    m.lock()
    let prev: i64 = m.swap(42)
    m.set(prev + 1)
    let cur: i64 = m.get()
    m.unlock()
    if m.try_lock() {
        m.unlock()
    }
    return cur
}

fn main() {
    let m: Mutex[i64] = sync.mutex(10)
    let t: Task[i64] = spawn worker(m)
    print(join(t))
}
"#;
        assert!(check_code(ok).is_ok());

        let bad_schema = r#"
schema BadMu {
    m: Mutex[i64]
}
fn main() {}
"#;
        assert_eq!(
            check_code(bad_schema).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        let bad_set = r#"
fn main() {
    let m = sync.mutex(10)
    m.set("wrong")
}
"#;
        assert_eq!(
            check_code(bad_set).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        let bad_arity = r#"
fn main() {
    let _m = sync.mutex()
}
"#;
        assert_eq!(
            check_code(bad_arity).unwrap_err()[0].code,
            codes::E0311_INVALID_CALL
        );
    }

    #[test]
    fn bitwise_bytes_and_defer_typecheck() {
        let ok = r#"
schema Packet {
    payload: Bytes
}

fn pipe(path: str, input: Bytes) -> Result[Bytes, str] {
    var buf: Bytes = bytes.alloc(4)
    defer buf.clear()
    defer {
        let _x = buf.len()
    }
    let ch: chan[Bytes] = chan.new(Bytes, 2)
    ch.send(input)
    let got = ch.recv().unwrap_or(buf)
    buf[0] = (0xA5 & 0x0F) | (1 << 4) ^ 2
    buf.push(0x7F)
    buf.append(got.slice(0, 1))
    let _inv: i64 = ~buf[0] >> 1
    let _p = Packet { payload: bytes.from_base64url("SGVsbG8") }
    fs.write_bytes(path, buf + bytes.from_hex("deadbeef"))
    return Ok(fs.read_bytes(path))
}

fn main() {}
"#;
        assert!(check_code(ok).is_ok());

        let bad_bit = "fn main() { let _x = 1.5 & 2.0 }\n";
        assert_eq!(
            check_code(bad_bit).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        let bad_bytes_mut = r#"
fn main() {
    let b = bytes.from_str("ab")
    b.push(65)
}
"#;
        assert_eq!(
            check_code(bad_bytes_mut).unwrap_err()[0].code,
            codes::E0308_IMMUTABILITY
        );

        let bad_bytes_idx_mut = r#"
fn main() {
    let b = bytes.from_str("ab")
    b[0] = 65
}
"#;
        assert_eq!(
            check_code(bad_bytes_idx_mut).unwrap_err()[0].code,
            codes::E0308_IMMUTABILITY
        );

        let bad_bytes_extern = "extern fn c_take(b: Bytes) -> i64\nfn main() {}\n";
        assert_eq!(
            check_code(bad_bytes_extern).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        let bad_defer_ret = "fn f() -> i64 { defer { return 1 }\n return 0 }\nfn main() {}\n";
        assert_eq!(
            check_code(bad_defer_ret).unwrap_err()[0].code,
            codes::E0310_CONTROL_FLOW
        );

        let bad_defer_brk = "fn main() { while true { defer { break }\n break } }\n";
        assert_eq!(
            check_code(bad_defer_brk).unwrap_err()[0].code,
            codes::E0310_CONTROL_FLOW
        );

        let bad_defer_cont = "fn main() { while false { defer { continue } } }\n";
        assert_eq!(
            check_code(bad_defer_cont).unwrap_err()[0].code,
            codes::E0310_CONTROL_FLOW
        );

        let bad_defer_try = r#"
fn helper() -> Result[i64, str] {
    let r: Result[i64, str] = Err("e")
    defer {
        let _x = r?
    }
    return Ok(1)
}
fn main() {}
"#;
        assert_eq!(
            check_code(bad_defer_try).unwrap_err()[0].code,
            codes::E0310_CONTROL_FLOW
        );
    }

    #[test]
    fn fs_file_size_and_rename_typecheck() {
        let ok = r#"
fn main() {
    let sz: i64 = fs.file_size("a.bin")
    fs.rename("a.bin", "b.bin")
    print(sz)
}
"#;
        assert!(check_code(ok).is_ok());

        let bad_sz_arity = "fn main() { let _x = fs.file_size() }\n";
        assert_eq!(
            check_code(bad_sz_arity).unwrap_err()[0].code,
            codes::E0311_INVALID_CALL
        );

        let bad_rn_type = "fn main() { fs.rename(\"a\", 123) }\n";
        assert_eq!(
            check_code(bad_rn_type).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );
    }

    #[test]
    fn crypto_sha1_hmac_and_jwt_typecheck() {
        let ok = r#"
fn main() {
    let s1: str = crypto.sha1("abc")
    let mac: str = crypto.hmac_sha256("key", "msg")
    let tok: str = crypto.jwt_sign("{\"sub\":\"1\"}", "sec")
    let dec: Option[str] = crypto.jwt_verify(tok, "sec")
    print(s1 + mac + dec.unwrap_or("bad"))
}
"#;
        assert!(check_code(ok).is_ok());

        let bad_sha1 = "fn main() { let _x = crypto.sha1(123) }\n";
        assert_eq!(
            check_code(bad_sha1).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        let bad_jwt = "fn main() { let _x = crypto.jwt_verify(\"t\") }\n";
        assert_eq!(
            check_code(bad_jwt).unwrap_err()[0].code,
            codes::E0311_INVALID_CALL
        );
    }

    #[test]
    fn regex_namespace_typecheck() {
        let src = r#"
fn main() {
    let a: bool = regex.is_match("[a-z]+\\d+", "abc123")
    let b: bool = regex.match("^hello$", "hello")
    let c: Option[str] = regex.find("\\d+", "id=42")
    let d: list[str] = regex.find_all("\\d+", "10 and 20")
    let e: str = regex.replace("(\\w+)=(\\d+)", "k=7", "$2:$1 $$")
    let f: Option[list[str]] = regex.captures("(\\d+)-(\\w+)", "42-ok")
    if a && b {
        print(e)
    }
    match c {
        Some(v) => print(v),
        None => print("none"),
    }
    print(str(d.len()))
    match f {
        Some(cs) => print(cs[0]),
        None => print("none"),
    }
}
"#;
        assert!(check_code(src).is_ok(), "unexpected errors: {:?}", check_code(src));

        let bad_arity = "fn main() { let _x = regex.is_match(\"a\") }\n";
        assert_eq!(
            check_code(bad_arity).unwrap_err()[0].code,
            codes::E0311_INVALID_CALL
        );

        let bad_type = "fn main() { let _x = regex.find(123, \"abc\") }\n";
        assert_eq!(
            check_code(bad_type).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        let bad_replace = "fn main() { let _x = regex.replace(\"a\", \"b\", 1) }\n";
        assert_eq!(
            check_code(bad_replace).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );
    }

    #[test]
    fn crypto_aes_gcm_typecheck() {
        let src = r#"
fn main() {
    let key = bytes.from_hex("00000000000000000000000000000000")
    let nonce = bytes.from_hex("000000000000000000000000")
    let pt = bytes.from_str("hello")
    let aad = bytes.from_str("meta")
    let ct: Bytes = crypto.aes_gcm_encrypt(key, nonce, pt, aad)
    let dec: Option[Bytes] = crypto.aes_gcm_decrypt(key, nonce, ct, aad)
    match dec {
        Some(v) => print(v.to_str()),
        None => print("none"),
    }
}
"#;
        assert!(check_code(src).is_ok(), "unexpected errors: {:?}", check_code(src));

        let bad_arity = "fn main() { let b = bytes.alloc(16); let _x = crypto.aes_gcm_encrypt(b, b, b) }\n";
        assert_eq!(
            check_code(bad_arity).unwrap_err()[0].code,
            codes::E0311_INVALID_CALL
        );

        let bad_type = "fn main() { let b = bytes.alloc(16); let _x = crypto.aes_gcm_decrypt(\"bad\", b, b, b) }\n";
        assert_eq!(
            check_code(bad_type).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );
    }

    #[test]
    fn yaml_parse_typecheck() {
        let src = r#"
schema Service {
    name: str,
    port: i64,
}
schema YamlCfg {
    app: str,
    services: list[Service],
    note: Option[str],
}
fn main() {
    let cfg: YamlCfg = yaml.parse("app: mora\nservices: []", YamlCfg)
    print(cfg.app)
}
"#;
        assert!(check_code(src).is_ok(), "unexpected errors: {:?}", check_code(src));

        let bad_arity = "fn main() { let _x = yaml.parse(\"a: 1\") }\n";
        assert_eq!(
            check_code(bad_arity).unwrap_err()[0].code,
            codes::E0311_INVALID_CALL
        );

        let bad_type = "schema S { a: i64 }\nfn main() { let _x = yaml.parse(123, S) }\n";
        assert_eq!(
            check_code(bad_type).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );
    }

    #[test]
    fn gzip_and_zip_typecheck() {
        let src = r#"
fn main() {
    let raw = bytes.from_str("hello mora")
    let gz: Bytes = gzip.compress(raw)
    let back: Bytes = gzip.decompress(gz)
    var entries: map[str, Bytes] = {"a.txt": raw, "b.bin": back}
    let z: Bytes = zip.create(entries)
    let names: list[str] = zip.list(z)
    let out: map[str, Bytes] = zip.extract(z)
    print(str(names.len()) + out["a.txt"].to_str())
}
"#;
        assert!(check_code(src).is_ok(), "unexpected errors: {:?}", check_code(src));

        let bad_arity = "fn main() { let _x = gzip.compress() }\n";
        assert_eq!(
            check_code(bad_arity).unwrap_err()[0].code,
            codes::E0311_INVALID_CALL
        );

        let bad_type = "fn main() { let _x = zip.list(\"not-bytes\") }\n";
        assert_eq!(
            check_code(bad_type).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );
    }

    #[test]
    fn http_download_bytes_and_multipart_typecheck() {
        let src = r#"
fn main() {
    let hdrs: map[str, str] = {"X-Token": "abc"}
    let n1: i64 = http.download("http://127.0.0.1:9000/f", "/tmp/out.bin")
    let n2: i64 = http.download("http://127.0.0.1:9000/f", "/tmp/out.bin", hdrs, true)
    let b1: Bytes = http.get_bytes("http://127.0.0.1:9000/bin", hdrs)
    let b2: Bytes = http.post_bytes("http://127.0.0.1:9000/up", b1, "application/octet-stream", hdrs)
    let fields: map[str, str] = {"meta": "ok"}
    let files: map[str, Bytes] = {"f": b2}
    let mp: Bytes = http.multipart_encode("b123", fields, files)
    let parsed: map[str, Bytes] = http.multipart_parse("b123", mp)
    print(str(n1 + n2) + str(parsed.len()))
}
"#;
        assert!(check_code(src).is_ok(), "unexpected errors: {:?}", check_code(src));

        let bad_arity = "fn main() { let _x = http.download(\"http://127.0.0.1\") }\n";
        assert_eq!(
            check_code(bad_arity).unwrap_err()[0].code,
            codes::E0311_INVALID_CALL
        );

        let bad_type = "fn main() { let _x = http.post_bytes(\"http://127.0.0.1\", \"not-bytes\") }\n";
        assert_eq!(
            check_code(bad_type).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );
    }

    #[test]
    fn kdf_and_binary_stdio_typecheck() {
        let src = r#"
fn main() {
    let ikm = bytes.from_str("secret")
    let salt = bytes.from_str("salt")
    let info = bytes.from_str("info")
    let k1: Bytes = crypto.hkdf_sha256(ikm, salt, info, 32)
    let k2: Bytes = crypto.pbkdf2_sha256(ikm, salt, 1000, 32)
    let k3: Bytes = crypto.scrypt(ikm, salt, 16, 1, 1, 32)
    let pkt: Option[Bytes] = io.read_exact(5)
    let _nw: i64 = io.write_bytes(k1)
    print(str(k2.len() + k3.len()) + str(pkt.is_some()))
}
"#;
        assert!(check_code(src).is_ok(), "unexpected errors: {:?}", check_code(src));

        let bad_arity = "fn main() { let _x = crypto.scrypt(bytes.alloc(1), bytes.alloc(1), 16, 1, 1) }\n";
        assert_eq!(
            check_code(bad_arity).unwrap_err()[0].code,
            codes::E0311_INVALID_CALL
        );

        let bad_type = "fn main() { let _x = io.write_bytes(\"not-bytes\") }\n";
        assert_eq!(
            check_code(bad_type).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );
    }

    #[test]
    fn net_tcp_and_udp_typecheck() {
        let src = r#"
fn main() {
    let srv: TcpListener = net.tcp_listen("127.0.0.1:0")
    let cli: TcpStream = net.tcp_connect(srv.local_addr())
    let _nw: i64 = cli.write("ping\n")
    let _nb: i64 = cli.write_bytes(bytes.from_str("raw"))
    let _r1: Option[Bytes] = cli.read(16)
    let _r2: Option[Bytes] = cli.read_exact(4)
    let _la: str = cli.local_addr()
    let _pa: str = cli.peer_addr()
    select {
        srv.accept() => c {
            match c {
                Some(conn) => {
                    select {
                        conn.read_line() => ln {
                            print(ln.unwrap_or("eof"))
                        }
                    }
                    conn.close()
                },
                None => {},
            }
        }
    }
    cli.close()
    srv.close()

    let u: UdpSocket = net.udp_bind("127.0.0.1:0")
    let _sn: i64 = u.send_to(bytes.from_str("hi"), u.local_addr())
    let _rv: Option[Bytes] = u.recv(64)
    let _lp: str = u.last_peer()
    u.close()
}
"#;
        assert!(check_code(src).is_ok(), "unexpected errors: {:?}", check_code(src));

        let bad_arity = "fn main() { let _x = net.tcp_listen() }\n";
        assert_eq!(
            check_code(bad_arity).unwrap_err()[0].code,
            codes::E0311_INVALID_CALL
        );

        let bad_type = "fn main() { let _x = net.udp_bind(123) }\n";
        assert_eq!(
            check_code(bad_type).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        let ok_timeout = "fn main() { let _s: Option[TcpStream] = net.tcp_connect_timeout(\"127.0.0.1:1\", 100) }\n";
        assert!(check_code(ok_timeout).is_ok(), "{:?}", check_code(ok_timeout));
        let bad_timeout = "fn main() { let _x = net.tcp_connect_timeout(\"127.0.0.1:1\") }\n";
        assert_eq!(
            check_code(bad_timeout).unwrap_err()[0].code,
            codes::E0311_INVALID_CALL
        );

        let ok_tls = "fn main() { let c = net.tcp_connect(\"127.0.0.1:1\"); let _r: Result[bool, str] = net.tls_upgrade(c, \"localhost\", \"\") }\n";
        assert!(check_code(ok_tls).is_ok(), "{:?}", check_code(ok_tls));
        let bad_tls = "fn main() { let _r = net.tls_upgrade(1, \"localhost\", \"\") }\n";
        assert!(check_code(bad_tls).is_err());
    }

    #[test]
    fn crypto_hmac_sha256_bytes_typechecks_as_bytes() {
        let ok = "fn f(b: Bytes) -> Bytes { return crypto.hmac_sha256_bytes(b, b) }\nfn main() {}\n";
        assert!(check_code(ok).is_ok(), "{:?}", check_code(ok));
        let bad = "fn f(b: Bytes) -> Bytes { return crypto.hmac_sha256_bytes(b) }\nfn main() {}\n";
        assert_eq!(check_code(bad).unwrap_err()[0].code, codes::E0311_INVALID_CALL);
    }

    #[test]
    fn crypto_sha256_bytes_typechecks_as_bytes() {
        let ok = "fn f(b: Bytes) -> Bytes { return crypto.sha256_bytes(b) }\nfn main() {}\n";
        assert!(check_code(ok).is_ok(), "{:?}", check_code(ok));
        let bad = "fn f(s: str) -> Bytes { return crypto.sha256_bytes(s) }\nfn main() {}\n";
        assert!(check_code(bad).is_err());
    }

    #[test]
    fn crypto_p256_pub_valid_typechecks_as_bool() {
        let ok = "fn f(k: str) -> bool { return crypto.p256_pub_valid(k) }\nfn main() {}\n";
        assert!(check_code(ok).is_ok(), "{:?}", check_code(ok));
        let bad = "fn f(b: Bytes) -> bool { return crypto.p256_pub_valid(b) }\nfn main() {}\n";
        assert!(check_code(bad).is_err());
    }

    #[test]
    fn crypto_blake2b_typechecks_as_bytes() {
        let ok = "fn f(b: Bytes) -> Bytes { return crypto.blake2b(b, b, b, 32) }\nfn main() {}\n";
        assert!(check_code(ok).is_ok(), "{:?}", check_code(ok));
        let bad = "fn f(b: Bytes) -> Bytes { return crypto.blake2b(b, b, 32) }\nfn main() {}\n";
        assert_eq!(check_code(bad).unwrap_err()[0].code, codes::E0311_INVALID_CALL);
    }

    #[test]
    fn db_try_exec_typechecks_as_result() {
        let ok = "fn f() -> Result[i64, str] { return db.try_exec_params(\"a.db\", \"x\", [\"1\"]) }\nfn main() {}\n";
        assert!(check_code(ok).is_ok(), "{:?}", check_code(ok));
        let bad = "fn main() { let _x = db.try_exec(\"a.db\") }\n";
        assert_eq!(check_code(bad).unwrap_err()[0].code, codes::E0311_INVALID_CALL);
    }

    #[test]
    fn header_all_returns_list_of_str() {
        let ok = "fn f(r: Response) -> list[str] { return r.header_all(\"set-cookie\") }\nfn main() {}\n";
        assert!(check_code(ok).is_ok(), "{:?}", check_code(ok));
        let bad = "fn f(r: Response) -> str { return r.header_all(\"x\") }\nfn main() {}\n";
        assert_eq!(check_code(bad).unwrap_err()[0].code, codes::E0306_TYPE_MISMATCH);
    }

    #[test]
    fn ws_client_server_and_select_typecheck() {
        let src = r#"
fn main() {
    let srv: WsListener = ws.listen("127.0.0.1:0")
    let cli: WsConn = ws.connect("ws://" + srv.local_addr() + "/chat", {"X-Auth": "1"})
    cli.send_text("hello")
    cli.send_bytes(bytes.from_str("bin"))
    cli.ping()
    select {
        srv.accept() => c_opt {
            match c_opt {
                Some(conn) => {
                    select {
                        conn.recv() => msg {
                            match msg {
                                Some(b) => print(b.to_str()),
                                None => {},
                            }
                        }
                    }
                    conn.close()
                },
                None => {},
            }
        }
    }
    let _rt: Option[str] = cli.recv_text(100)
    cli.close()
    srv.close()
}
"#;
        assert!(check_code(src).is_ok(), "unexpected errors: {:?}", check_code(src));

        let bad_arity = "fn main() { let _x = ws.listen() }\n";
        assert_eq!(
            check_code(bad_arity).unwrap_err()[0].code,
            codes::E0311_INVALID_CALL
        );

        let bad_type = "fn main() { let _x = ws.connect(123) }\n";
        assert_eq!(
            check_code(bad_type).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );
    }

    #[test]
    fn aes_cbc_and_stateful_http_typecheck() {
        let src = r#"
fn main() {
    let key = bytes.from_str("0123456789abcdef")
    let iv = bytes.from_str("abcdef0123456789")
    let ct = crypto.aes_cbc_encrypt(key, iv, bytes.from_str("hello"))
    let pt = crypto.aes_cbc_decrypt(key, iv, ct)
    match pt {
        Some(b) => { print(b.to_str()) },
        None => {},
    }
    let resp = http.request_ex("GET", "http://127.0.0.1:8080/", {"X-Test": "1"}, "", {"follow_redirects": "false"})
    let ck = http.parse_cookies("a=1; b=2")
    let hdr = http.cookie_header(ck)
    print(str(resp.status) + hdr)
}
"#;
        assert!(check_code(src).is_ok(), "aes_cbc and stateful http should typecheck");

        let bad_key = r#"
fn main() {
    let _x = crypto.aes_cbc_encrypt("not_bytes", bytes.from_str("abcdef0123456789"), bytes.from_str("hi"))
}
"#;
        assert_eq!(
            check_code(bad_key).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        let bad_opts = r#"
fn main() {
    let _x = http.request_ex("GET", "http://127.0.0.1/", {"X-Test": "1"}, "", 123)
}
"#;
        assert_eq!(
            check_code(bad_opts).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );
    }

    #[test]
    fn http_sse_response_typecheck() {
        let src = r#"
fn handler(req: Request) -> Response {
    let ch: chan[map[str, str]] = chan(4)
    if req.path == "/a" {
        return http.sse_response(ch)
    }
    if req.path == "/b" {
        return http.sse_response(ch, 200)
    }
    return http.sse_response(ch, 200, {"X-Stream": "1"})
}

fn main() {
    http.serve("127.0.0.1:0", handler)
}
"#;
        assert!(check_code(src).is_ok(), "http.sse_response should typecheck");

        let bad_arity = "fn main() { let _x = http.sse_response() }\n";
        assert_eq!(
            check_code(bad_arity).unwrap_err()[0].code,
            codes::E0311_INVALID_CALL
        );

        let bad_chan = "fn main() { let _x = http.sse_response(\"not-chan\") }\n";
        assert_eq!(
            check_code(bad_chan).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );
    }

    #[test]
    fn argon2id_and_p256_typecheck() {
        let src = r#"
fn main() {
    let dk: Bytes = crypto.argon2id(bytes.from_str("pw"), bytes.from_str("salt"), 32, 2, 1, 32)
    let kp: map[str, str] = crypto.p256_keypair()
    let sig: Bytes = crypto.p256_sign(kp["private"], dk)
    let ok: bool = crypto.p256_verify(kp["public"], dk, sig)
    let sec: Bytes = crypto.p256_ecdh(kp["private"], kp["public"])
    print(str(ok) + ":" + str(len(sec)))
}
"#;
        assert!(check_code(src).is_ok(), "argon2id and p256 should typecheck");

        let bad_arity = "fn main() { let _x = crypto.p256_keypair(1) }\n";
        assert_eq!(
            check_code(bad_arity).unwrap_err()[0].code,
            codes::E0311_INVALID_CALL
        );

        let bad_type = "fn main() { let _x = crypto.p256_sign(123, bytes.from_str(\"hi\")) }\n";
        assert_eq!(
            check_code(bad_type).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );
    }

    #[test]
    fn term_and_fs_watch_walk_typecheck() {
        let src = r#"
fn main() {
    let tty: bool = term.is_tty()
    let sz: list[i64] = term.size()
    let raw_ok: bool = term.enable_raw()
    term.disable_raw()
    term.enter_alt_screen()
    term.leave_alt_screen()
    let ev: Option[map[str, str]] = term.read_event(5)
    let files1: list[str] = fs.walk_parallel(".")
    let files2: list[str] = fs.walk_parallel(".", 2)
    let w: chan[map[str, str]] = fs.watch(".")
    w.close()
    print(str(tty) + str(len(sz)) + str(raw_ok) + str(ev.is_none()) + str(len(files1)) + str(len(files2)))
}
"#;
        assert!(check_code(src).is_ok(), "term and fs.watch/walk_parallel should typecheck");

        let bad_arity = "fn main() { let _x = fs.watch() }\n";
        assert_eq!(
            check_code(bad_arity).unwrap_err()[0].code,
            codes::E0311_INVALID_CALL
        );

        let bad_type = "fn main() { let _x = term.read_event(\"5\") }\n";
        assert_eq!(
            check_code(bad_type).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );
    }

    #[test]
    fn pty_namespace_typecheck() {
        let src = r#"
fn main() {
    let p: i64 = pty.spawn("sh", ["-c", "echo hi"], 80, 24)
    let _pid: i64 = pty.pid(p)
    let _alive: bool = pty.is_alive(p)
    let _kids: list[i64] = pty.child_pids(p)
    let _ok: bool = pty.resize(p, 100, 30)
    let _n1: i64 = pty.write(p, bytes.from_str("a"))
    let _n2: i64 = pty.write_str(p, "b\n")
    let _r: Option[Bytes] = pty.read(p, 64, 10)
    let _ch: chan[Bytes] = pty.output(p)
    let _ec: i64 = pty.wait(p, 1000)
    pty.kill(p)
    pty.close(p)
}
"#;
        assert!(check_code(src).is_ok(), "pty namespace should typecheck");

        let bad_arity = "fn main() { let _x = pty.spawn(\"sh\") }\n";
        assert_eq!(
            check_code(bad_arity).unwrap_err()[0].code,
            codes::E0311_INVALID_CALL
        );

        let bad_type = "fn main() { let _x = pty.pid(\"bad\") }\n";
        assert_eq!(
            check_code(bad_type).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );
    }

    #[test]
    fn sys_ai_mmap_safetensors_tok_typecheck() {
        let src = r#"
fn main() {
    let hw: map[str, str] = sys.hardware()
    let raw: Bytes = fs.mmap("model.safetensors")
    safetensors.save("m.safetensors", {"w": "U8"}, {"w": [2]}, {"w": bytes.from_list([1, 2])})
    let hdr: str = safetensors.read_header("m.safetensors")
    let wb: Bytes = safetensors.load_bytes("m.safetensors", "w")
    let vocab: map[str, i64] = {"h": 0, "i": 1, "hi": 2}
    let ids: list[i64] = tok.encode("hi", vocab, ["h i"])
    let dec: str = tok.decode(ids, vocab)
    print(hw["os"] + hdr + dec + str(len(raw)) + str(len(wb)))
}
"#;
        assert!(check_code(src).is_ok(), "sys, mmap, safetensors, tok should typecheck");

        let bad_arity = "fn main() { let _x = sys.hardware(1) }\n";
        assert_eq!(
            check_code(bad_arity).unwrap_err()[0].code,
            codes::E0311_INVALID_CALL
        );

        let bad_type = "fn main() { let _x = fs.mmap(123) }\n";
        assert_eq!(
            check_code(bad_type).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );
    }

    #[test]
    fn ffi_dlopen_and_bytes_ptr_typecheck() {
        let src = r#"
fn main() {
    let h: Ptr = ffi.dlopen("")
    let s: Ptr = ffi.dlsym(h, "strlen")
    let b: Bytes = bytes.from_str("hello")
    let p: Ptr = ffi.bytes_ptr(b)
    let b2: Bytes = ffi.bytes_from_ptr(p, len(b))
    ffi.dlclose(h)
    print(str(!ffi.is_null(s)) + "|" + b2.to_str())
}
"#;
        assert!(check_code(src).is_ok(), "ffi.dlopen and bytes_ptr should typecheck");

        let bad_arity = "fn main() { let _x = ffi.dlopen() }\n";
        assert_eq!(
            check_code(bad_arity).unwrap_err()[0].code,
            codes::E0311_INVALID_CALL
        );

        let bad_type = "fn main() { let _x = ffi.bytes_ptr(\"not-bytes\") }\n";
        assert_eq!(
            check_code(bad_type).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );
    }

    #[test]
    fn traits_and_generics_typecheck() {
        let valid_src = r#"
trait Printable {
    fn render(self) -> str
}

schema User {
    name: str,
}

impl Printable for User {
    fn render(self) -> str {
        return "User(" + self.name + ")"
    }
}

schema Box[T] {
    value: T,
}

impl[T] Box[T] {
    fn new(v: T) -> Box[T] {
        return Box[T] { value: v }
    }
    fn get(self) -> T {
        return self.value
    }
}

impl[T: Printable] Printable for Box[T] {
    fn render(self) -> str {
        return "Box[" + self.value.render() + "]"
    }
}

fn identity[T](x: T) -> T {
    return x
}

fn render_twice[T: Printable](x: T) -> str {
    return x.render() + "|" + x.render()
}

fn main() {
    let u = User { name: "Ada" }
    let b1: Box[i64] = Box[i64]::new(42)
    let b2: Box[User] = Box[User] { value: u }
    let n: i64 = identity[i64](b1.get())
    print(str(n) + "|" + b2.render() + "|" + render_twice[User](u))
}
"#;
        assert!(check_code(valid_src).is_ok(), "traits and generics should typecheck");

        let missing_method = r#"
trait Printable {
    fn render(self) -> str
    fn tag(self) -> str
}
schema S { x: i64 }
impl Printable for S {
    fn render(self) -> str { return "s" }
}
fn main() {}
"#;
        assert_eq!(
            check_code(missing_method).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        let mismatch_sig = r#"
trait Printable {
    fn render(self) -> str
}
schema S { x: i64 }
impl Printable for S {
    fn render(self) -> i64 { return self.x }
}
fn main() {}
"#;
        assert_eq!(
            check_code(mismatch_sig).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        let unsatisfied_bound = r#"
trait Printable {
    fn render(self) -> str
}
schema Plain { x: i64 }
fn show[T: Printable](v: T) -> str {
    return v.render()
}
fn main() {
    let p = Plain { x: 1 }
    print(show[Plain](p))
}
"#;
        assert_eq!(
            check_code(unsatisfied_bound).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        let bad_arity = r#"
schema Box[T] { value: T }
fn main() {
    let _b = Box[i64, str] { value: 1 }
}
"#;
        assert_eq!(
            check_code(bad_arity).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );
    }
