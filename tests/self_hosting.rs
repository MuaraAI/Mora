// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

mod common;
#[allow(unused_imports)]
use common::*;

#[test]
fn p20_stage1_self_hosting_morac_fixed_point_bootstrap() {
    let dir = TempDirGuard::new("stage1_self_host");
    let entry_mr = repo_path("compiler/src/main.mr");
    let compiler_files = [
        "compiler/src/token.mr",
        "compiler/src/lexer.mr",
        "compiler/src/ast.mr",
        "compiler/src/parser.mr",
        "compiler/src/manifest.mr",
        "compiler/src/loader.mr",
        "compiler/src/shapes.mr",
        "compiler/src/checker.mr",
        "compiler/src/runtime_c.mr",
        "compiler/src/runtime_tensor_c.mr",
        "compiler/src/codegen_c.mr",
        "compiler/src/fmt.mr",
        "compiler/src/main.mr",
    ];

    // 1. Canonical format check across all compiler modules
    let mut fmt_cmd = Command::new(mora_bin());
    fmt_cmd.args(["fmt", "--check"]);
    for rel in compiler_files {
        fmt_cmd.arg(repo_path(rel));
    }
    let fmt_out = fmt_cmd.output().expect("mora fmt --check compiler");
    assert!(
        fmt_out.status.success(),
        "compiler fmt --check failed: {}",
        String::from_utf8_lossy(&fmt_out.stderr)
    );

    // 2. Stage 0 -> Stage 1: compile compiler/src/main.mr with Rust `mora --native`
    let stage1_bin = dir.file("morac_stage1");
    let bld_s1 = Command::new(mora_bin())
        .args(["build", "--native", "-o"])
        .arg(&stage1_bin)
        .arg(&entry_mr)
        .output()
        .expect("build morac stage1");
    assert!(
        bld_s1.status.success(),
        "stage 1 build failed: {}",
        String::from_utf8_lossy(&bld_s1.stderr)
    );

    // 3. Stage 1 -> Stage 2: emit stage2.c and build morac_stage2
    let stage2_c_path = dir.file("stage2.c");
    let stage2_bin = dir.file("morac_stage2");
    let emit_s2 = Command::new(&stage1_bin)
        .arg("emit-c")
        .arg(&entry_mr)
        .arg("-o")
        .arg(&stage2_c_path)
        .output()
        .expect("emit stage2.c");
    assert!(
        emit_s2.status.success(),
        "stage1 emit-c failed: {}",
        String::from_utf8_lossy(&emit_s2.stderr)
    );
    let bld_s2 = Command::new(&stage1_bin)
        .arg("build")
        .arg(&entry_mr)
        .arg("-o")
        .arg(&stage2_bin)
        .output()
        .expect("build morac stage2");
    assert!(
        bld_s2.status.success(),
        "stage1 build failed: {}",
        String::from_utf8_lossy(&bld_s2.stderr)
    );

    // 4. Stage 2 -> Stage 3: emit stage3.c and build morac_stage3
    let stage3_c_path = dir.file("stage3.c");
    let stage3_bin = dir.file("morac_stage3");
    let emit_s3 = Command::new(&stage2_bin)
        .arg("emit-c")
        .arg(&entry_mr)
        .arg("-o")
        .arg(&stage3_c_path)
        .output()
        .expect("emit stage3.c");
    assert!(
        emit_s3.status.success(),
        "stage2 emit-c failed: {}",
        String::from_utf8_lossy(&emit_s3.stderr)
    );
    let bld_s3 = Command::new(&stage2_bin)
        .arg("build")
        .arg(&entry_mr)
        .arg("-o")
        .arg(&stage3_bin)
        .output()
        .expect("build morac stage3");
    assert!(
        bld_s3.status.success(),
        "stage2 build failed: {}",
        String::from_utf8_lossy(&bld_s3.stderr)
    );

    // 5. Fixed-point guarantee: stage2.c and stage3.c are byte-for-byte identical
    let stage2_c = fs::read_to_string(&stage2_c_path).expect("read stage2.c");
    let stage3_c = fs::read_to_string(&stage3_c_path).expect("read stage3.c");
    assert!(!stage2_c.is_empty());
    assert_eq!(
        stage2_c, stage3_c,
        "fixed-point mismatch: stage2.c ({} B) != stage3.c ({} B)",
        stage2_c.len(),
        stage3_c.len()
    );

    // 6. Independent program parity: morac_stage3 compiled binary matches `mora run`
    let app_mr = dir.file("self_host_probe.mr");
    let app_bin = dir.file("self_host_probe_bin");
    let work_txt = dir.file("probe_io.txt");
    let probe_src = format!(
        r#"enum Expr {{
    Num(i64)
    Add(list[Expr])
    Neg(list[Expr])
}}

schema Cfg {{
    label: str
    items: list[i64]
    tag: Option[Expr]
}}

fn eval_expr(e: Expr) -> i64 {{
    return match e {{
        Expr::Num(n) => n
        Expr::Neg(xs) => -eval_expr(xs[0])
        Expr::Add(kids) => {{
            var acc = 0
            for k in kids {{
                acc = acc + eval_expr(k)
            }}
            return acc
        }}
    }}
}}

fn div_checked(a: i64, b: i64) -> Result[i64, str] {{
    if b == 0 {{
        return Err("div-by-zero")
    }}
    return Ok(a / b)
}}

fn chain_q(a: i64, b: i64) -> Result[i64, str] {{
    let q = div_checked(a, b)?
    return Ok(q + 5)
}}

fn main() {{
    let tree = Expr::Add([Expr::Num(10), Expr::Neg([Expr::Num(3)]), Expr::Add([Expr::Num(4), Expr::Num(5)])])
    print(eval_expr(tree))
    var cfg = Cfg {{ label: "v1", items: [1, 2], tag: Some(Expr::Num(7)) }}
    let snap = cfg
    cfg.items.push(99)
    print(str(snap.items) + "|" + str(cfg.items))
    print(cfg.tag.is_some())
    print(str(chain_q(20, 4)) + "|" + str(chain_q(20, 0)))
    var m: map[str, i64] = {{ "b": 2, "a": 1 }}
    m["c"] = 3
    print(str(m.keys()) + "|" + str(m.get("z", -1)))
    fs.write({io_lit}, "stage3-fs")
    print(fs.read({io_lit}))
    print(os.args())
    let p = proc.run("echo", ["hello-morac"])
    print(str(p.status) + ":" + str.trim(p.stdout))
}}
"#,
        io_lit = serde_json::to_string(&work_txt.to_string_lossy().as_ref()).unwrap()
    );
    fs::write(&app_mr, probe_src).unwrap();

    let ref_run = Command::new(mora_bin())
        .arg("run")
        .arg(&app_mr)
        .args(["--", "arg1", "arg2"])
        .output()
        .expect("mora run probe");
    assert!(
        ref_run.status.success(),
        "mora run probe failed: {}",
        String::from_utf8_lossy(&ref_run.stderr)
    );

    let m3_chk = Command::new(&stage3_bin)
        .arg("check")
        .arg(&app_mr)
        .output()
        .expect("stage3 check probe");
    assert!(
        m3_chk.status.success(),
        "stage3 check failed: {}",
        String::from_utf8_lossy(&m3_chk.stderr)
    );

    let m3_bld = Command::new(&stage3_bin)
        .arg("build")
        .arg(&app_mr)
        .arg("-o")
        .arg(&app_bin)
        .output()
        .expect("stage3 build probe");
    assert!(
        m3_bld.status.success(),
        "stage3 build failed: {}",
        String::from_utf8_lossy(&m3_bld.stderr)
    );

    let m3_run = Command::new(&app_bin)
        .args(["arg1", "arg2"])
        .output()
        .expect("run stage3 compiled probe");
    assert!(m3_run.status.success());
    assert_eq!(
        String::from_utf8_lossy(&m3_run.stdout),
        String::from_utf8_lossy(&ref_run.stdout),
        "stage3 binary output differed from mora run"
    );

    // 7. Negative test: morac_stage3 check rejects non-exhaustive match with non-zero exit
    let bad_mr = dir.file("bad_non_exhaustive.mr");
    fs::write(
        &bad_mr,
        "fn main() {\n    let x: Option[i64] = Some(1)\n    print(match x {\n        Some(n) => n\n    })\n}\n",
    )
    .unwrap();
    let bad_chk = Command::new(&stage3_bin)
        .arg("check")
        .arg(&bad_mr)
        .output()
        .expect("stage3 check invalid");
    assert!(!bad_chk.status.success());
    assert!(String::from_utf8_lossy(&bad_chk.stderr).contains("non-exhaustive"));
}

#[test]
fn p21_stage2a_morac_tensor_shape_autograd_gguf() {
    use mora::gguf::{
        f32_to_bf16, f32_to_f16, quantize_q4_0, quantize_q4_k, quantize_q6_k, quantize_q8_0,
        write_gguf_v3, GgmlType, GgufMetaValue, GgufWriteTensor,
    };

    let dir = TempDirGuard::new("stage2a_tensor_autograd");
    let entry_mr = repo_path("compiler/src/main.mr");

    // 1. Build Stage 1 -> Stage 2 self-hosted morac
    let stage1_bin = dir.file("morac_s1");
    let b1 = Command::new(mora_bin())
        .args(["build", "--native", "-o"])
        .arg(&stage1_bin)
        .arg(&entry_mr)
        .output()
        .expect("build morac s1");
    assert!(b1.status.success(), "s1 build failed: {}", String::from_utf8_lossy(&b1.stderr));

    let stage2_bin = dir.file("morac_s2");
    let b2 = Command::new(&stage1_bin)
        .arg("build")
        .arg(&entry_mr)
        .arg("-o")
        .arg(&stage2_bin)
        .output()
        .expect("build morac s2");
    assert!(b2.status.success(), "s2 build failed: {}", String::from_utf8_lossy(&b2.stderr));

    // 2. Compile-time shape errors (E0301-E0305) + arithmetic dim algebra pass
    let err_cases: [(&str, &str, &str); 4] = [
        (
            "e0302.mr",
            "fn main() {\n    let a = ones(4, 256)\n    let b = ones(128)\n    print(a + b)\n}\n",
            "E0302",
        ),
        (
            "e0303.mr",
            "fn f(x: f32[N, A], w: f32[B, 4]) -> f32[N, 4] {\n    return x @ w\n}\nfn main() {\n    print(f(ones(2, 3), ones(3, 4)))\n}\n",
            "E0303",
        ),
        (
            "e0304.mr",
            "fn main() {\n    let w = gguf.load(\"x.gguf\", \"w\")\n    print(w.shape)\n}\n",
            "E0304",
        ),
        (
            "e0305.mr",
            "fn f(x: f32[A, 4]) -> f32[B, 4] {\n    return x\n}\nfn main() {\n    print(f(ones(2, 4)))\n}\n",
            "E0305",
        ),
    ];
    let e0301_chk = Command::new(&stage2_bin)
        .arg("check")
        .arg(repo_path("examples/shape_error_demo.mr"))
        .output()
        .unwrap();
    assert!(!e0301_chk.status.success());
    assert!(
        String::from_utf8_lossy(&e0301_chk.stderr).contains("E0301"),
        "expected E0301, got: {}",
        String::from_utf8_lossy(&e0301_chk.stderr)
    );
    for (fname, src, code) in err_cases {
        let p = dir.file(fname);
        fs::write(&p, src).unwrap();
        let chk = Command::new(&stage2_bin).arg("check").arg(&p).output().unwrap();
        assert!(!chk.status.success(), "{} unexpectedly passed", fname);
        let err = String::from_utf8_lossy(&chk.stderr);
        assert!(err.contains(code), "{}: expected {}, got:\n{}", fname, code, err);
    }

    let alg_mr = dir.file("sym_alg.mr");
    let alg_bin = dir.file("sym_alg_bin");
    fs::write(
        &alg_mr,
        "fn proj(x: f32[Batch, D * 4], w: f32[4 * D, (H * Dh) / H]) -> f32[Batch, Dh] {\n    return x @ w\n}\nfn main() {\n    let y = proj(ones(2, 12), ones(12, 5))\n    print(y.shape)\n}\n",
    )
    .unwrap();
    let alg_b = Command::new(&stage2_bin)
        .arg("build")
        .arg(&alg_mr)
        .arg("-o")
        .arg(&alg_bin)
        .output()
        .unwrap();
    assert!(alg_b.status.success(), "sym_alg failed: {}", String::from_utf8_lossy(&alg_b.stderr));
    let alg_r = Command::new(&alg_bin).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&alg_r.stdout), "[2, 5]\n");

    // 3. Stdout parity across core ML examples built with morac_stage2
    for (tag, rel) in [
        ("linear_relu", "examples/linear_relu.mr"),
        ("mlp_bench", "examples/mlp_bench.mr"),
        ("native_kernel", "examples/native_kernel.mr"),
        ("tiny_llm_syn", "examples/tiny_llm/main.mr"),
    ] {
        let src_p = repo_path(rel);
        let out_b = dir.file(&format!("{}_s2", tag));
        let bld = Command::new(&stage2_bin)
            .arg("build")
            .arg(&src_p)
            .arg("-o")
            .arg(&out_b)
            .output()
            .unwrap();
        assert!(
            bld.status.success(),
            "morac_s2 build {} failed: {}",
            rel,
            String::from_utf8_lossy(&bld.stderr)
        );
        let s2_run = Command::new(&out_b)
            .env("MORA_TINY_LLM_GGUF", "")
            .output()
            .unwrap();
        let ref_run = Command::new(mora_bin())
            .arg("run")
            .arg(&src_p)
            .env("MORA_TINY_LLM_GGUF", "")
            .output()
            .unwrap();
        assert!(s2_run.status.success());
        assert!(ref_run.status.success());
        assert_eq!(
            String::from_utf8_lossy(&s2_run.stdout),
            String::from_utf8_lossy(&ref_run.stdout),
            "{} stdout mismatch between morac_s2 and mora run",
            rel
        );
    }

    // 4. Autograd training parity: examples/train_xor.mr
    let xor_mr = repo_path("examples/train_xor.mr");
    let xor_bin = dir.file("train_xor_s2");
    let xor_bld = Command::new(&stage2_bin)
        .arg("build")
        .arg(&xor_mr)
        .arg("-o")
        .arg(&xor_bin)
        .output()
        .unwrap();
    assert!(
        xor_bld.status.success(),
        "train_xor morac_s2 build failed: {}",
        String::from_utf8_lossy(&xor_bld.stderr)
    );
    let xor_nat_bin = dir.file("train_xor_nat");
    let xor_nat_bld = Command::new(mora_bin())
        .arg("build")
        .arg(&xor_mr)
        .arg("-o")
        .arg(&xor_nat_bin)
        .arg("--native")
        .output()
        .unwrap();
    assert!(xor_nat_bld.status.success());
    let xor_run = Command::new(&xor_bin).output().unwrap();
    let xor_nat_run = Command::new(&xor_nat_bin).output().unwrap();
    let xor_ref = Command::new(mora_bin()).arg("run").arg(&xor_mr).output().unwrap();
    assert!(xor_run.status.success());
    assert!(xor_nat_run.status.success());
    let xor_s = String::from_utf8_lossy(&xor_run.stdout);
    let xor_nat_s = String::from_utf8_lossy(&xor_nat_run.stdout);
    let xor_ref_s = String::from_utf8_lossy(&xor_ref.stdout);
    assert_eq!(xor_s, xor_nat_s, "train_xor morac_s2 vs rust --native mismatch");
    let init_s2 = parse_prefixed_f32(&xor_s, "initial_loss=");
    let init_ref = parse_prefixed_f32(&xor_ref_s, "initial_loss=");
    let final_loss = parse_prefixed_f32(&xor_s, "final_loss=");
    let final_ref = parse_prefixed_f32(&xor_ref_s, "final_loss=");
    assert!(final_loss < 0.05, "train_xor did not converge: {}", xor_s);
    assert!((init_s2 - init_ref).abs() < 1e-5, "{} vs {}", init_s2, init_ref);
    assert!((final_loss - final_ref).abs() < 1e-5, "{} vs {}", final_loss, final_ref);
    assert_eq!(xor_s.lines().last(), xor_ref_s.lines().last());

    // 5. Quantized GGUF inference (local_gguf_inference + tiny_llm + Q4_K / Q6_K)
    let mut w_data = vec![0.0f32; 32 * 16];
    for r in 0..32 {
        w_data[r * 16 + 7] = 1.0;
    }
    let b_data: Vec<f32> = (0..16).map(|i| if i == 7 { 2.0 } else { -5.0 }).collect();
    let q4k_data: Vec<f32> = (0..256).map(|i| (i as f32) * 0.01 - 1.2).collect();
    let q6k_data: Vec<f32> = (0..256).map(|i| ((i % 17) as f32 - 8.0) * 0.1).collect();

    let gguf1_path = dir.file("mlp_quant.gguf");
    let gguf1_bytes = write_gguf_v3(
        &[("general.architecture", GgufMetaValue::Str("mora-mlp".into()))],
        &[
            GgufWriteTensor {
                name: "layer0.weight",
                shape: vec![32, 16],
                ggml_type: GgmlType::Q8_0,
                raw_bytes: quantize_q8_0(&w_data).unwrap(),
            },
            GgufWriteTensor {
                name: "layer0.bias",
                shape: vec![16],
                ggml_type: GgmlType::F16,
                raw_bytes: b_data.iter().flat_map(|v| f32_to_f16(*v).to_le_bytes()).collect(),
            },
            GgufWriteTensor {
                name: "aux.q4k",
                shape: vec![256],
                ggml_type: GgmlType::Q4K,
                raw_bytes: quantize_q4_k(&q4k_data).unwrap(),
            },
            GgufWriteTensor {
                name: "aux.q6k",
                shape: vec![256],
                ggml_type: GgmlType::Q6K,
                raw_bytes: quantize_q6_k(&q6k_data).unwrap(),
            },
        ],
    )
    .unwrap();
    fs::write(&gguf1_path, gguf1_bytes).unwrap();

    let gguf_mr = repo_path("examples/local_gguf_inference.mr");
    let gguf_bin = dir.file("local_gguf_s2");
    let gb = Command::new(&stage2_bin)
        .arg("build")
        .arg(&gguf_mr)
        .arg("-o")
        .arg(&gguf_bin)
        .output()
        .unwrap();
    assert!(gb.status.success(), "local_gguf morac_s2 failed: {}", String::from_utf8_lossy(&gb.stderr));
    let gr = Command::new(&gguf_bin).env("MORA_GGUF_PATH", &gguf1_path).output().unwrap();
    let gref = Command::new(mora_bin())
        .arg("run")
        .arg(&gguf_mr)
        .env("MORA_GGUF_PATH", &gguf1_path)
        .output()
        .unwrap();
    assert!(gr.status.success());
    assert_eq!(String::from_utf8_lossy(&gr.stdout), String::from_utf8_lossy(&gref.stdout));

    // Verify tiny_llm with live quantized GGUF + Q4_K / Q6_K direct load parity
    let mut tok_emb = vec![0.1f32; 16 * 32];
    for r in 0..16 {
        for c in 0..32 {
            tok_emb[r * 32 + c] = ((r + c) % 5) as f32 * 0.25 - 0.3;
        }
    }
    let rms_w = [1.0f32; 32];
    let wq: Vec<f32> = (0..32 * 32).map(|i| ((i % 7) as f32 - 3.0) * 0.05).collect();
    let wk: Vec<f32> = (0..32 * 32).map(|i| ((i % 5) as f32 - 2.0) * 0.05).collect();
    let wv: Vec<f32> = (0..32 * 32).map(|i| ((i % 9) as f32 - 4.0) * 0.04).collect();
    let w_gate = vec![0.05f32; 32 * 64];
    let w_up = vec![0.05f32; 32 * 64];
    let w_down = vec![0.05f32; 64 * 32];
    let mut lm_head = vec![-0.1f32; 32 * 16];
    for r in 0..32 {
        lm_head[r * 16 + 11] = 0.8;
    }
    let gguf2_path = dir.file("tiny_s2.gguf");
    let gguf2_bytes = write_gguf_v3(
        &[("general.architecture", GgufMetaValue::Str("tiny-mora-llm".into()))],
        &[
            GgufWriteTensor {
                name: "tok_emb",
                shape: vec![16, 32],
                ggml_type: GgmlType::Q8_0,
                raw_bytes: quantize_q8_0(&tok_emb).unwrap(),
            },
            GgufWriteTensor {
                name: "rms_w",
                shape: vec![32],
                ggml_type: GgmlType::F32,
                raw_bytes: rms_w.iter().flat_map(|v| v.to_le_bytes()).collect(),
            },
            GgufWriteTensor {
                name: "wq",
                shape: vec![32, 32],
                ggml_type: GgmlType::F16,
                raw_bytes: wq.iter().flat_map(|v| f32_to_f16(*v).to_le_bytes()).collect(),
            },
            GgufWriteTensor {
                name: "wk",
                shape: vec![32, 32],
                ggml_type: GgmlType::BF16,
                raw_bytes: wk.iter().flat_map(|v| f32_to_bf16(*v).to_le_bytes()).collect(),
            },
            GgufWriteTensor {
                name: "wv",
                shape: vec![32, 32],
                ggml_type: GgmlType::Q4_0,
                raw_bytes: quantize_q4_0(&wv).unwrap(),
            },
            GgufWriteTensor {
                name: "w_gate",
                shape: vec![32, 64],
                ggml_type: GgmlType::Q8_0,
                raw_bytes: quantize_q8_0(&w_gate).unwrap(),
            },
            GgufWriteTensor {
                name: "w_up",
                shape: vec![32, 64],
                ggml_type: GgmlType::Q8_0,
                raw_bytes: quantize_q8_0(&w_up).unwrap(),
            },
            GgufWriteTensor {
                name: "w_down",
                shape: vec![64, 32],
                ggml_type: GgmlType::F16,
                raw_bytes: w_down.iter().flat_map(|v| f32_to_f16(*v).to_le_bytes()).collect(),
            },
            GgufWriteTensor {
                name: "lm_head",
                shape: vec![32, 16],
                ggml_type: GgmlType::Q4_0,
                raw_bytes: quantize_q4_0(&lm_head).unwrap(),
            },
        ],
    )
    .unwrap();
    fs::write(&gguf2_path, gguf2_bytes).unwrap();

    let llm_s2_bin = dir.file("tiny_llm_syn_s2");
    let llm_g_run = Command::new(&llm_s2_bin).env("MORA_TINY_LLM_GGUF", &gguf2_path).output().unwrap();
    let llm_g_ref = Command::new(mora_bin())
        .arg("run")
        .arg(repo_path("examples/tiny_llm/main.mr"))
        .env("MORA_TINY_LLM_GGUF", &gguf2_path)
        .output()
        .unwrap();
    assert!(llm_g_run.status.success());
    assert_eq!(String::from_utf8_lossy(&llm_g_run.stdout), String::from_utf8_lossy(&llm_g_ref.stdout));

    // 6. Comprehensive tensor + autograd + K-quant + retrieval + Option[Tensor] probe
    let probe_mr = dir.file("stage2a_probe.mr");
    let probe_bin = dir.file("stage2a_probe_bin");
    let probe_src = r#"fn maybe_vec(ok: bool) -> Option[f32[3]] {
    if ok {
        return Some(json.parse("[3,4,0]", f32[3]))
    }
    return None
}

fn main() {
    let m: f32[2, 2] = json.parse("[[1,2],[3,4]]", f32[2, 2])
    let mt = transpose(m)
    print(mt)
    print(softmax(json.parse("[1,2,3]", f32[3])))
    print(sum(exp(json.parse("[0,1]", f32[2]))))
    print(mean(log(json.parse("[1,1]", f32[2]))))

    let v = json.parse("[3,4]", f32[2])
    assert_near(l2_norm(v), 5.0, 1e-4)
    print(v[0])
    print(v[1])

    let docs: list[str] = ["a", "b", "c"]
    let vecs: f32[3, 2] = json.parse("[[1,0],[0,1],[0.6,0.8]]", f32[3, 2])
    let q: f32[2] = json.parse("[0.6,0.8]", f32[2])
    let sims = cosine_sim(vecs, q)
    let top = topk(sims, 2)
    assert_eq(top, [2, 1])
    print(docs[top[0]])

    match maybe_vec(true) {
        Some(t) => assert_near(l2_norm(t), 5.0, 1e-4)
        None => assert(false)
    }

    let p = env.get("MORA_GGUF_PATH")
    let q4k: f32[256] = gguf.load(p, "aux.q4k")
    let q6k: f32[256] = gguf.load(p, "aux.q6k")
    print(q4k.shape)
    print(q6k.shape)

    autograd.reset()
    let logits: f32[2, 2] = autograd.track(json.parse("[[2,0],[0,2]]", f32[2, 2]))
    let targs: f32[2, 2] = json.parse("[[1,0],[0,1]]", f32[2, 2])
    let ce = cross_entropy(logits, targs)
    autograd.backward(ce)
    let g = autograd.grad(logits)
    assert_near(sum(g), 0.0, 1e-4)
    assert(ce > 0.0)
    print("CE_OK")
}
"#;
    fs::write(&probe_mr, probe_src).unwrap();
    let pb = Command::new(&stage2_bin)
        .arg("build")
        .arg(&probe_mr)
        .arg("-o")
        .arg(&probe_bin)
        .output()
        .unwrap();
    assert!(pb.status.success(), "probe morac_s2 build failed: {}", String::from_utf8_lossy(&pb.stderr));
    let pr = Command::new(&probe_bin).env("MORA_GGUF_PATH", &gguf1_path).output().unwrap();
    let pref = Command::new(mora_bin())
        .arg("run")
        .arg(&probe_mr)
        .env("MORA_GGUF_PATH", &gguf1_path)
        .output()
        .unwrap();
    assert!(pr.status.success(), "probe runtime err: {}", String::from_utf8_lossy(&pr.stderr));
    assert!(pref.status.success());
    let pr_lines: Vec<&str> = std::str::from_utf8(&pr.stdout).unwrap().lines().collect();
    let pref_lines: Vec<&str> = std::str::from_utf8(&pref.stdout).unwrap().lines().collect();
    assert_eq!(pr_lines.len(), pref_lines.len());
    for (i, (a, b)) in pr_lines.iter().zip(pref_lines.iter()).enumerate() {
        if i == 2 {
            let fa: f32 = a.parse().unwrap();
            let fb: f32 = b.parse().unwrap();
            assert!((fa - fb).abs() < 1e-5, "{} vs {}", fa, fb);
        } else {
            assert_eq!(a, b);
        }
    }
}

#[test]
fn p22_stage2b_morac_fmt_test_run_and_manifest() {
    let dir = TempDirGuard::new("stage2b_tools_manifest");
    let entry_mr = repo_path("compiler/src/main.mr");
    let stage1_bin = dir.file("morac_s1");
    let stage2_bin = dir.file("morac_s2");

    let b1 = Command::new(mora_bin())
        .args(["build", "--native", "-o"])
        .arg(&stage1_bin)
        .arg(&entry_mr)
        .output()
        .unwrap();
    assert!(b1.status.success(), "stage1 failed: {}", String::from_utf8_lossy(&b1.stderr));
    let b2 = Command::new(&stage1_bin)
        .arg("build")
        .arg(&entry_mr)
        .arg("-o")
        .arg(&stage2_bin)
        .output()
        .unwrap();
    assert!(b2.status.success(), "stage2 failed: {}", String::from_utf8_lossy(&b2.stderr));

    // 1. morac fmt: byte-for-byte parity with `mora fmt` across compiler + examples + messy input
    let mut chk_cmd = Command::new(&stage2_bin);
    chk_cmd.args(["fmt", "--check"]);
    for rel in [
        "compiler/src/token.mr",
        "compiler/src/lexer.mr",
        "compiler/src/ast.mr",
        "compiler/src/parser.mr",
        "compiler/src/manifest.mr",
        "compiler/src/loader.mr",
        "compiler/src/shapes.mr",
        "compiler/src/checker.mr",
        "compiler/src/runtime_c.mr",
        "compiler/src/runtime_tensor_c.mr",
        "compiler/src/codegen_c.mr",
        "compiler/src/fmt.mr",
        "compiler/src/main.mr",
        "examples/linear_relu.mr",
        "examples/tests_demo.mr",
        "examples/tiny_llm/layers.mr",
        "examples/tiny_llm/main.mr",
    ] {
        chk_cmd.arg(repo_path(rel));
    }
    let chk_out = chk_cmd.output().unwrap();
    assert!(
        chk_out.status.success(),
        "morac_s2 fmt --check failed: {}",
        String::from_utf8_lossy(&chk_out.stderr)
    );

    let messy_src = "// header comment\nschema  Pair{a:i64,b:str}\nenum Msg{OkMsg(i64),Empty}\nfn   calc(x:f32[Batch,D],w:f32[D,D*4])->f32[Batch,D*4]{let m={k:1,x:2};let z=Pair{a:1,b:\"hi\"};\nif(1==1){return x@w}else{return x@w}}\nfn main(){print(1);}\n";
    let messy_mr = dir.file("messy.mr");
    fs::write(&messy_mr, messy_src).unwrap();

    let mc_chk1 = Command::new(&stage2_bin).arg("fmt").arg("--check").arg(&messy_mr).output().unwrap();
    assert!(!mc_chk1.status.success());
    let mc_chk1_err = String::from_utf8_lossy(&mc_chk1.stderr);
    assert!(mc_chk1_err.contains("Needs formatting:"), "unexpected fmt --check stderr: {}", mc_chk1_err);

    let mc_stdout = Command::new(&stage2_bin).arg("fmt").arg("--stdout").arg(&messy_mr).output().unwrap();
    let rs_stdout = Command::new(mora_bin()).arg("fmt").arg("--stdout").arg(&messy_mr).output().unwrap();
    assert!(mc_stdout.status.success());
    assert!(rs_stdout.status.success());
    assert_eq!(
        String::from_utf8_lossy(&mc_stdout.stdout),
        String::from_utf8_lossy(&rs_stdout.stdout),
        "morac fmt vs mora fmt output mismatch"
    );

    let mc_fix = Command::new(&stage2_bin).arg("fmt").arg(&messy_mr).output().unwrap();
    assert!(mc_fix.status.success());
    let mc_chk2 = Command::new(&stage2_bin).arg("fmt").arg("--check").arg(&messy_mr).output().unwrap();
    assert!(mc_chk2.status.success());

    // 2. morac test: examples/tests_demo.mr, --filter, and isolated multi-test directory discovery
    let tdemo = repo_path("examples/tests_demo.mr");
    let tr = Command::new(&stage2_bin).arg("test").arg(&tdemo).output().unwrap();
    assert!(tr.status.success(), "morac_s2 test tests_demo failed: {}", String::from_utf8_lossy(&tr.stderr));
    let tr_s = String::from_utf8_lossy(&tr.stdout);
    assert!(tr_s.contains("3 passed; 0 failed"), "unexpected test output: {}", tr_s);

    let tr_f = Command::new(&stage2_bin).args(["test"]).arg(&tdemo).args(["--filter", "rms_block"]).output().unwrap();
    assert!(tr_f.status.success());
    assert!(String::from_utf8_lossy(&tr_f.stdout).contains("1 passed; 0 failed"));

    let tdir = dir.file("tproj");
    fs::create_dir_all(&tdir).unwrap();
    fs::write(tdir.join("helper.mr"), "fn double_x(x: i64) -> i64 {\n    return x * 2\n}\n").unwrap();
    fs::write(
        tdir.join("suite_test.mr"),
        "import \"./helper.mr\"\ntest \"fails first\" {\n    assert(false, \"boom\")\n}\ntest \"still runs second\" {\n    assert_eq(double_x(21), 42)\n}\n",
    )
    .unwrap();
    let tr_iso = Command::new(&stage2_bin).arg("test").arg(&tdir).output().unwrap();
    assert!(!tr_iso.status.success());
    let tr_iso_s = String::from_utf8_lossy(&tr_iso.stdout);
    assert!(tr_iso_s.contains("FAIL") && tr_iso_s.contains("PASS"), "{}", tr_iso_s);
    assert!(tr_iso_s.contains("1 passed; 1 failed"), "{}", tr_iso_s);

    // 3. morac run: direct run + CLI arg forwarding + exit code preservation
    let run_lr = Command::new(&stage2_bin).arg("run").arg(repo_path("examples/linear_relu.mr")).output().unwrap();
    let ref_lr = Command::new(mora_bin()).arg("run").arg(repo_path("examples/linear_relu.mr")).output().unwrap();
    assert!(run_lr.status.success(), "morac run stderr: {}", String::from_utf8_lossy(&run_lr.stderr));
    assert_eq!(String::from_utf8_lossy(&run_lr.stdout), String::from_utf8_lossy(&ref_lr.stdout));

    let args_mr = dir.file("cli_args.mr");
    fs::write(
        &args_mr,
        "fn main() {\n    let xs = os.args()\n    print(str.join(xs, \",\"))\n    if xs.len() == 2 && xs[1] == \"exit7\" {\n        os.exit(7)\n    }\n}\n",
    )
    .unwrap();
    let ra = Command::new(&stage2_bin).arg("run").arg(&args_mr).args(["--", "alpha", "exit7"]).output().unwrap();
    assert_eq!(ra.status.code(), Some(7));
    assert_eq!(String::from_utf8_lossy(&ra.stdout), "alpha,exit7\n");

    // 4. mora.toml + path & git dependency resolution in morac (including omitted <file.mr> entry)
    let ws = dir.file("pkg_ws");
    let lib_a = ws.join("lib_a");
    let lib_b = ws.join("lib_b");
    let app = ws.join("app");
    fs::create_dir_all(lib_a.join("src")).unwrap();
    fs::create_dir_all(&lib_b).unwrap();
    fs::create_dir_all(app.join("src")).unwrap();

    fs::write(lib_a.join("mora.toml"), "[package]\nname = \"lib_a\"\nversion = \"0.1.0\"\nentry = \"src/lib.mr\"\n").unwrap();
    fs::write(lib_a.join("src/lib.mr"), "fn greet_a() -> str {\n    return \"A\"\n}\n").unwrap();
    fs::write(lib_a.join("src/sub.mr"), "fn sub_msg() -> str {\n    return \"SUB\"\n}\n").unwrap();
    fs::write(lib_b.join("custom.mr"), "fn bias_v() -> i64 {\n    return 41\n}\n").unwrap();

    // Local bare/commit git repo tested via mora pkg add --git + lock + offline cache in morac_stage2
    let git_src = ws.join("git_dep_repo");
    fs::create_dir_all(git_src.join("src")).unwrap();
    fs::write(git_src.join("mora.toml"), "[package]\nname = \"gdep\"\nversion = \"0.1.0\"\nentry = \"src/lib.mr\"\n").unwrap();
    fs::write(git_src.join("src/lib.mr"), "fn git_magic() -> i64 {\n    return 1\n}\n").unwrap();
    for gargs in [
        vec!["init"],
        vec!["config", "user.email", "test@muara.ai"],
        vec!["config", "user.name", "Tester"],
        vec!["add", "."],
        vec!["commit", "-m", "init"],
    ] {
        let g = Command::new("git").args(&gargs).current_dir(&git_src).output().unwrap();
        assert!(g.status.success(), "git {:?} failed: {}", gargs, String::from_utf8_lossy(&g.stderr));
    }

    let pkg_cache = dir.file("git_cache");
    let app_toml = format!(
        "[package]\nname = \"my_app\"\nversion = \"0.1.0\"\nentry = \"src/app.mr\"\n\n[dependencies]\nlib_a = \"../lib_a\"\nlib_b = {{ path = \"../lib_b\", entry = \"custom.mr\" }}\ngdep = {{ git = \"{}\" }}\n",
        git_src.to_string_lossy()
    );
    fs::write(app.join("mora.toml"), app_toml).unwrap();
    fs::write(
        app.join("src/app.mr"),
        "import \"lib_a\"\nimport \"lib_a/sub\"\nimport \"lib_b\"\nimport \"gdep\"\nfn main() {\n    print(greet_a() + \"-\" + sub_msg() + \":\" + str(bias_v() + git_magic()))\n}\n",
    )
    .unwrap();

    let lock_out = Command::new(mora_bin())
        .args(["pkg", "lock", "--manifest"])
        .arg(app.join("mora.toml"))
        .env("MORA_PKG_CACHE", &pkg_cache)
        .output()
        .unwrap();
    assert!(lock_out.status.success(), "mora pkg lock failed: {}", String::from_utf8_lossy(&lock_out.stderr));

    // Invoke morac check / run / build from inside app dir omitting <file.mr>
    let mc_pchk = Command::new(&stage2_bin)
        .arg("check")
        .current_dir(&app)
        .env("MORA_PKG_CACHE", &pkg_cache)
        .output()
        .unwrap();
    assert!(mc_pchk.status.success(), "morac check pkg failed: {}", String::from_utf8_lossy(&mc_pchk.stderr));

    let mc_prun = Command::new(&stage2_bin)
        .arg("run")
        .current_dir(&app)
        .env("MORA_PKG_CACHE", &pkg_cache)
        .output()
        .unwrap();
    assert!(mc_prun.status.success(), "morac run pkg failed: {}", String::from_utf8_lossy(&mc_prun.stderr));
    assert_eq!(String::from_utf8_lossy(&mc_prun.stdout), "A-SUB:42\n");

    let app_bin = dir.file("app_pkg_bin");
    let mc_pbld = Command::new(&stage2_bin)
        .arg("build")
        .arg("-o")
        .arg(&app_bin)
        .current_dir(&app)
        .env("MORA_PKG_CACHE", &pkg_cache)
        .output()
        .unwrap();
    assert!(mc_pbld.status.success(), "morac build pkg failed: {}", String::from_utf8_lossy(&mc_pbld.stderr));
    let app_run = Command::new(&app_bin).output().unwrap();
    assert!(app_run.status.success());
    assert_eq!(String::from_utf8_lossy(&app_run.stdout), "A-SUB:42\n");
}

#[cfg(unix)]

#[test]
fn p30_stage2c_morac_radix_os_and_registry_deps() {
    use std::sync::atomic::AtomicBool;

    let dir = TempDirGuard::new("stage2c_radix_os_registry");
    let entry_mr = repo_path("compiler/src/main.mr");
    let stage1_bin = dir.file("morac_s1");
    let stage2_bin = dir.file("morac_s2");

    let b1 = Command::new(mora_bin())
        .args(["build", "--native", "-o"])
        .arg(&stage1_bin)
        .arg(&entry_mr)
        .output()
        .unwrap();
    assert!(
        b1.status.success(),
        "stage1 failed: {}",
        String::from_utf8_lossy(&b1.stderr)
    );
    let b2 = Command::new(&stage1_bin)
        .arg("build")
        .arg(&entry_mr)
        .arg("-o")
        .arg(&stage2_bin)
        .output()
        .unwrap();
    assert!(
        b2.status.success(),
        "stage2 failed: {}",
        String::from_utf8_lossy(&b2.stderr)
    );

    // 1. morac_s2 fmt parity on 0o/0x radix literals + multi-byte UTF-8 comments & strings
    let messy_radix_src = "// header café 🚀\n/* blok café */\nfn   mask_sum()->i64{let a=0o600;let b=0O755;let c=0x1a_2b;let d=0XFF;return a+b+c+d}\nfn main(){print(\"café-🚀-ok:\"+str(mask_sum()))}\n";
    let messy_radix_mr = dir.file("messy_radix.mr");
    fs::write(&messy_radix_mr, messy_radix_src).unwrap();
    let mc_fmt = Command::new(&stage2_bin)
        .args(["fmt", "--stdout"])
        .arg(&messy_radix_mr)
        .output()
        .unwrap();
    let rs_fmt = Command::new(mora_bin())
        .args(["fmt", "--stdout"])
        .arg(&messy_radix_mr)
        .output()
        .unwrap();
    assert!(mc_fmt.status.success(), "morac fmt failed: {}", String::from_utf8_lossy(&mc_fmt.stderr));
    assert!(rs_fmt.status.success(), "mora fmt failed: {}", String::from_utf8_lossy(&rs_fmt.stderr));
    assert_eq!(
        String::from_utf8_lossy(&mc_fmt.stdout),
        String::from_utf8_lossy(&rs_fmt.stdout),
        "morac_s2 fmt vs mora fmt radix parity mismatch"
    );

    // 2. Build & run 0o/0x literals + os.pid() + os.chmod() via morac_s2
    let chmod_target = dir.file("chmod_target.txt");
    fs::write(&chmod_target, "secret\n").unwrap();
    let os_prog_mr = dir.file("os_radix_prog.mr");
    let os_prog_src = format!(
        r#"fn main() {{
    let oct1 = 0o600
    let oct2 = 0O755
    let hex1 = 0x1a_2b
    let hex2 = 0Xff
    let dec1 = 1_000_000
    let p = os.pid()
    if p <= 0 {{
        os.exit(2)
    }}
    os.chmod("{}", 0o600)
    print(str(oct1) + ":" + str(oct2) + ":" + str(hex1) + ":" + str(hex2) + ":" + str(dec1))
}}
"#,
        chmod_target.display()
    );
    fs::write(&os_prog_mr, os_prog_src).unwrap();
    let os_prog_bin = dir.file("os_radix_prog");
    let os_build = Command::new(&stage2_bin)
        .arg("build")
        .arg(&os_prog_mr)
        .arg("-o")
        .arg(&os_prog_bin)
        .output()
        .unwrap();
    assert!(
        os_build.status.success(),
        "morac_s2 build os_radix_prog failed: {}",
        String::from_utf8_lossy(&os_build.stderr)
    );
    let os_run = Command::new(&os_prog_bin).output().unwrap();
    assert!(
        os_run.status.success(),
        "os_radix_prog run failed: {}",
        String::from_utf8_lossy(&os_run.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&os_run.stdout).trim(),
        "384:493:6699:255:1000000"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&chmod_target).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "expected os.chmod 0o600, got {:o}", mode);
    }

    // 3. Invalid radix literals must be rejected by morac_s2
    for (name, bad_src) in [
        ("bad_oct.mr", "fn main() {\n    let x = 0o89\n    print(x)\n}\n"),
        ("bad_hex.mr", "fn main() {\n    let x = 0x1g\n    print(x)\n}\n"),
    ] {
        let bad_mr = dir.file(name);
        fs::write(&bad_mr, bad_src).unwrap();
        let bad_chk = Command::new(&stage2_bin)
            .arg("check")
            .arg(&bad_mr)
            .output()
            .unwrap();
        assert!(
            !bad_chk.status.success(),
            "expected morac_s2 check to reject invalid radix literal in {}",
            name
        );
    }

    // 4. Registry dependency resolution: UTF-8 bundle SHA-256 + live HTTP fetch + offline cache + tamper rejection
    let lib_dir = dir.file("regutil");
    fs::create_dir_all(lib_dir.join("src")).unwrap();
    let lib_manifest = lib_dir.join("mora.toml");
    fs::write(
        &lib_manifest,
        "[package]\nname = \"regutil\"\nversion = \"0.2.0\"\nentry = \"src/lib.mr\"\ndescription = \"Stage 2c registry package (café 🚀)\"\n\n[dependencies]\n",
    )
    .unwrap();
    fs::write(
        lib_dir.join("README.md"),
        "# regutil café\n\nMulti-byte UTF-8 check: café 🚀\n",
    )
    .unwrap();
    fs::write(
        lib_dir.join("src/lib.mr"),
        "// café 🚀\n/* blok café */\nfn label() -> str {\n    return \"café-🚀-ok\"\n}\n",
    )
    .unwrap();
    fs::write(
        lib_dir.join("src/extra.mr"),
        "fn triple(x: i64) -> i64 {\n    return x * 3\n}\n",
    )
    .unwrap();

    let bundle = mora::manifest::pack_package_bundle(&lib_manifest).unwrap();
    let expected_sha = bundle.sha256.clone();
    let bundle_json = serde_json::to_string(&bundle).unwrap();
    let tampered_bundle_json = serde_json::json!({
        "format": "mora-pkg-v1",
        "name": "badpkg",
        "version": "0.1.0",
        "description": "Tampered",
        "entry": "src/lib.mr",
        "sha256": "f".repeat(64),
        "files": [
            { "path": "src/lib.mr", "content": "fn boom() -> i64 { return 1 }\n" }
        ]
    })
    .to_string();

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let reg_url = format!("http://127.0.0.1:{}", addr.port());
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop_flag);

    let srv_handle = std::thread::spawn(move || {
        while !stop_srv.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    let path = first_line.split_whitespace().nth(1).unwrap_or("");
                    let (status, body) = if path == "/v1/packages/regutil/0.2.0" {
                        ("200 OK", bundle_json.as_str())
                    } else if path == "/v1/packages/badpkg/0.1.0" {
                        ("200 OK", tampered_bundle_json.as_str())
                    } else {
                        ("404 Not Found", "not found")
                    };
                    let hdr = format!(
                        "HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        status,
                        body.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(body.as_bytes());
                    let _ = stream.flush();
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    let cache_dir = dir.file("pkg_cache");
    let app_dir = dir.file("app");
    fs::create_dir_all(app_dir.join("src")).unwrap();
    let app_manifest = app_dir.join("mora.toml");
    fs::write(
        &app_manifest,
        format!(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nentry = \"src/main.mr\"\n\n[dependencies]\nregutil = {{ version = \"0.2.0\", registry = \"{}\" }}\n",
            reg_url
        ),
    )
    .unwrap();
    fs::write(
        app_dir.join("mora.lock"),
        format!(
            "version = 1\n\n[[package]]\nname = \"regutil\"\nsource = \"registry\"\nversion = \"0.2.0\"\nregistry = \"{}\"\nentry = \"src/lib.mr\"\nsha256 = \"{}\"\n",
            reg_url, expected_sha
        ),
    )
    .unwrap();
    let app_main = app_dir.join("src/main.mr");
    fs::write(
        &app_main,
        "import \"regutil\"\nimport \"regutil/extra\"\n\nfn main() {\n    print(\"REGUTIL_OK:\" + label() + \":\" + str(triple(14)))\n}\n",
    )
    .unwrap();

    // Cold cache fetch via curl inside morac_s2
    let app_bin = dir.file("app_bin");
    let app_build1 = Command::new(&stage2_bin)
        .arg("build")
        .arg(&app_main)
        .arg("-o")
        .arg(&app_bin)
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(
        app_build1.status.success(),
        "morac_s2 cold registry build failed: {}",
        String::from_utf8_lossy(&app_build1.stderr)
    );
    let app_run1 = Command::new(&app_bin).output().unwrap();
    assert!(app_run1.status.success());
    assert_eq!(
        String::from_utf8_lossy(&app_run1.stdout).trim(),
        "REGUTIL_OK:café-🚀-ok:42"
    );

    // Tampered bundle returned by server must be rejected
    let bad_app_dir = dir.file("bad_app");
    fs::create_dir_all(bad_app_dir.join("src")).unwrap();
    fs::write(
        bad_app_dir.join("mora.toml"),
        format!(
            "[package]\nname = \"badapp\"\nversion = \"0.1.0\"\nentry = \"src/main.mr\"\n\n[dependencies]\nbadpkg = {{ version = \"0.1.0\", registry = \"{}\" }}\n",
            reg_url
        ),
    )
    .unwrap();
    let bad_app_main = bad_app_dir.join("src/main.mr");
    fs::write(
        &bad_app_main,
        "import \"badpkg\"\n\nfn main() {\n    print(boom())\n}\n",
    )
    .unwrap();
    let bad_chk = Command::new(&stage2_bin)
        .arg("check")
        .arg(&bad_app_main)
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(
        !bad_chk.status.success(),
        "expected morac_s2 to reject bundle with mismatched sha256"
    );

    // Stop HTTP server -> offline cache hit must succeed cleanly
    stop_flag.store(true, Ordering::Relaxed);
    srv_handle.join().unwrap();

    let _ = fs::remove_file(&app_bin);
    let app_build2 = Command::new(&stage2_bin)
        .arg("build")
        .arg(&app_main)
        .arg("-o")
        .arg(&app_bin)
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(
        app_build2.status.success(),
        "morac_s2 offline cache registry build failed: {}",
        String::from_utf8_lossy(&app_build2.stderr)
    );
    let app_run2 = Command::new(&app_bin).output().unwrap();
    assert!(app_run2.status.success());
    assert_eq!(
        String::from_utf8_lossy(&app_run2.stdout).trim(),
        "REGUTIL_OK:café-🚀-ok:42"
    );

    // Tampered .mora-pkg-sha256 in cache must be rejected against mora.lock
    let url_hash = mora::manifest::sha256_hex(reg_url.as_bytes());
    let marker_path = cache_dir
        .join("registry")
        .join(format!("regutil-0.2.0-{}", &url_hash[..12]))
        .join(".mora-pkg-sha256");
    assert!(marker_path.exists(), "expected marker at {}", marker_path.display());
    fs::write(&marker_path, format!("{}\n", "0".repeat(64))).unwrap();

    let tamper_chk = Command::new(&stage2_bin)
        .arg("check")
        .arg(&app_main)
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(
        !tamper_chk.status.success(),
        "expected morac_s2 check to reject tampered .mora-pkg-sha256"
    );
    let tamper_err = String::from_utf8_lossy(&tamper_chk.stderr);
    assert!(
        tamper_err.contains("sha256") || tamper_err.contains("mismatch"),
        "expected sha256 mismatch diagnostic, got: {}",
        tamper_err
    );
}
