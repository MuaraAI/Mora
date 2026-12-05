// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

mod common;
#[allow(unused_imports)]
use common::*;

#[test]
fn demo2_linear_relu_check_run_build_and_shape_error_demo() {
    let dir = TempDirGuard::new("demo2");
    let ok_file = repo_path("examples/linear_relu.mr");
    let bad_file = repo_path("examples/shape_error_demo.mr");

    // 1. Check linear_relu.mr passes
    let chk_ok = Command::new(mora_bin())
        .arg("check")
        .arg(&ok_file)
        .output()
        .unwrap();
    assert!(chk_ok.status.success(), "linear_relu check should pass");

    // 2. Run linear_relu.mr prints [4, 256]
    let run_ok = Command::new(mora_bin())
        .arg("run")
        .arg(&ok_file)
        .output()
        .unwrap();
    assert!(run_ok.status.success());
    assert_eq!(String::from_utf8_lossy(&run_ok.stdout).trim(), "[4, 256]");

    // 3. Build standalone binary and run it directly
    let out_bin = dir.file("linear_relu_app");
    let bld = Command::new(mora_bin())
        .arg("build")
        .arg(&ok_file)
        .arg("-o")
        .arg(&out_bin)
        .output()
        .unwrap();
    assert!(bld.status.success(), "mora build should succeed");

    let standalone = Command::new(&out_bin).output().unwrap();
    assert!(standalone.status.success());
    assert_eq!(
        String::from_utf8_lossy(&standalone.stdout).trim(),
        "[4, 256]"
    );

    // 4. shape_error_demo.mr fails check with clear human + json output
    let chk_bad = Command::new(mora_bin())
        .arg("check")
        .arg(&bad_file)
        .output()
        .unwrap();
    assert!(!chk_bad.status.success());
    let stderr_h = String::from_utf8_lossy(&chk_bad.stderr);
    assert!(stderr_h.contains("E0301"));
    assert!(stderr_h.contains(":15:39"));
    assert!(stderr_h.contains("help:"));

    let chk_bad_json = Command::new(mora_bin())
        .arg("check")
        .arg(&bad_file)
        .arg("--json")
        .output()
        .unwrap();
    assert!(!chk_bad_json.status.success());
    let json_line = String::from_utf8_lossy(&chk_bad_json.stderr);
    let parsed: Value = serde_json::from_str(json_line.trim()).expect("valid diagnostic json");
    assert_eq!(parsed["code"], "E0301");
    assert_eq!(parsed["line"], 15);
    assert_eq!(parsed["col"], 39);
    assert!(parsed["help"].as_str().is_some());
}

#[test]
fn demo1_mini_rag_run_trace_redaction_and_standalone_binary() {
    let secret_key = "sk-super-secret-do-not-leak-999";
    let srv = MockServer::start(MockMode::Normal, secret_key);
    let dir = TempDirGuard::new("demo1");
    let rag_file = repo_path("examples/mini_rag.mr");

    // 1. Run with --trace and verify answer + redacted secret
    let run_out = Command::new(mora_bin())
        .arg("run")
        .arg(&rag_file)
        .arg("--trace")
        .env("MORA_LLM_BASE_URL", &srv.base_url)
        .env("MORA_LLM_API_KEY", secret_key)
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "mini_rag failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    let stdout = String::from_utf8_lossy(&run_out.stdout);
    let stderr = String::from_utf8_lossy(&run_out.stderr);
    assert!(
        stdout.contains("retur maksimal 7 hari"),
        "expected answer from matched doc, got stdout: {}",
        stdout
    );
    assert!(stderr.contains("[trace]"), "expected --trace logs on stderr");
    assert!(
        stderr.contains("Authorization: Bearer ***"),
        "expected redacted Bearer header"
    );
    assert!(
        !stderr.contains(secret_key) && !stdout.contains(secret_key),
        "secret API key must NEVER appear in trace or stdout!"
    );

    // 2. Build standalone binary and execute it directly
    let rag_bin = dir.file("mini_rag_app");
    let bld = Command::new(mora_bin())
        .arg("build")
        .arg(&rag_file)
        .arg("-o")
        .arg(&rag_bin)
        .output()
        .unwrap();
    assert!(bld.status.success());

    let bin_out = Command::new(&rag_bin)
        .env("MORA_LLM_BASE_URL", &srv.base_url)
        .env("MORA_LLM_API_KEY", secret_key)
        .output()
        .unwrap();
    assert!(bin_out.status.success());
    assert!(String::from_utf8_lossy(&bin_out.stdout).contains("retur maksimal 7 hari"));
}

#[test]
fn demo3_parallel_agents_50_spawn_concurrency_and_build() {
    let secret_key = "sk-parallel-test";
    let srv = MockServer::start(MockMode::DelayedParallel, secret_key);
    let dir = TempDirGuard::new("demo3");
    let par_file = repo_path("examples/parallel_agents.mr");

    let start = Instant::now();
    let run_out = Command::new(mora_bin())
        .arg("run")
        .arg(&par_file)
        .env("MORA_LLM_BASE_URL", &srv.base_url)
        .env("MORA_LLM_API_KEY", secret_key)
        .output()
        .unwrap();
    let elapsed = start.elapsed();

    assert!(
        run_out.status.success(),
        "parallel_agents failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run_out.stdout).trim(),
        "completed=50"
    );
    assert_eq!(srv.chat_calls.load(Ordering::SeqCst), 50);
    // 50 requests each sleeping 50ms would take >= 2500ms sequentially; concurrent LocalSet must finish far faster.
    assert!(
        elapsed < Duration::from_millis(1800),
        "50 spawned requests took {:?}, expected concurrent execution < 1.8s",
        elapsed
    );

    let par_bin = dir.file("parallel_agents_app");
    let bld = Command::new(mora_bin())
        .arg("build")
        .arg(&par_file)
        .arg("-o")
        .arg(&par_bin)
        .output()
        .unwrap();
    assert!(bld.status.success());

    let bin_out = Command::new(&par_bin)
        .env("MORA_LLM_BASE_URL", &srv.base_url)
        .env("MORA_LLM_API_KEY", secret_key)
        .output()
        .unwrap();
    assert!(bin_out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&bin_out.stdout).trim(),
        "completed=50"
    );
}

#[test]
fn p1_while_loop_and_mora_fmt_cli() {
    let dir = TempDirGuard::new("p1_fmt_while");
    let file = dir.file("messy_while.mr");
    fs::write(
        &file,
        "// header comment\nfn main(){\nvar i=0;var total=0\nwhile i<6{\ni=i+1\nif i==2{continue}\nif i==5{break}\ntotal=total+i\n}\nprint(total)\n}\n",
    )
    .unwrap();

    // Verify while/break/continue runs properly: 1 + 3 + 4 = 8
    let run_out = Command::new(mora_bin())
        .arg("run")
        .arg(&file)
        .output()
        .unwrap();
    assert!(run_out.status.success());
    assert_eq!(String::from_utf8_lossy(&run_out.stdout).trim(), "8");

    // Verify fmt --check fails before formatting
    let chk_before = Command::new(mora_bin())
        .arg("fmt")
        .arg("--check")
        .arg(&file)
        .output()
        .unwrap();
    assert!(!chk_before.status.success());

    // Verify fmt --stdout preserves comments and produces canonical output
    let stdout_fmt = Command::new(mora_bin())
        .arg("fmt")
        .arg("--stdout")
        .arg(&file)
        .output()
        .unwrap();
    assert!(stdout_fmt.status.success());
    let formatted = String::from_utf8_lossy(&stdout_fmt.stdout);
    assert!(formatted.starts_with("// header comment\nfn main() {\n"));

    // Format in-place then check passes
    let fmt_inplace = Command::new(mora_bin()).arg("fmt").arg(&file).output().unwrap();
    assert!(fmt_inplace.status.success());
    let chk_after = Command::new(mora_bin())
        .arg("fmt")
        .arg("--check")
        .arg(&file)
        .output()
        .unwrap();
    assert!(chk_after.status.success());

    // Verify all repo examples pass `mora fmt --check`
    for ex in [
        "examples/linear_relu.mr",
        "examples/shape_error_demo.mr",
        "examples/mini_rag.mr",
        "examples/parallel_agents.mr",
        "examples/agent_api.mr",
        "examples/mlp_bench.mr",
        "examples/local_gguf_inference.mr",
        "examples/train_xor.mr",
        "examples/interop_python.mr",
        "examples/native_kernel.mr",
        "examples/checkpoint_gguf.mr",
        "examples/tiny_llm/layers.mr",
        "examples/tiny_llm/main.mr",
        "examples/tests_demo.mr",
        "examples/second_brain_mcp.mr",
        "examples/streaming_agent.mr",
    ] {
        let out = Command::new(mora_bin())
            .arg("fmt")
            .arg("--check")
            .arg(repo_path(ex))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "example {} should pass `mora fmt --check`, stderr: {}",
            ex,
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn p3_multifile_import_bundle_and_cycle_diagnostics() {
    let dir = TempDirGuard::new("p3_import");
    let shared_mr = dir.file("shared.mr");
    let a_mr = dir.file("mod_a.mr");
    let b_mr = dir.file("mod_b.mr");
    let main_mr = dir.file("main.mr");

    fs::write(
        &shared_mr,
        "fn base_bias() -> f32[4] {\n    return ones(4) * 2.0\n}\n",
    )
    .unwrap();
    fs::write(
        &a_mr,
        "import \"./shared.mr\"\nfn add_bias(x: f32[N, 4]) -> f32[N, 4] {\n    return x + base_bias()\n}\n",
    )
    .unwrap();
    fs::write(
        &b_mr,
        "import \"./shared.mr\"\nfn scale_vec(x: f32[N, 4]) -> f32[N, 4] {\n    return relu(x * base_bias())\n}\n",
    )
    .unwrap();
    fs::write(
        &main_mr,
        "import \"./mod_a.mr\"\nimport \"./mod_b.mr\"\nfn main() {\n    let x = ones(2, 4)\n    let y = scale_vec(add_bias(x))\n    print(sum(y))\n}\n",
    )
    .unwrap();

    // Diamond imports work identically across interpreter, --vm, bundle, and --native
    let interp = Command::new(mora_bin()).args(["run", main_mr.to_str().unwrap()]).output().unwrap();
    assert!(interp.status.success(), "interp err: {}", String::from_utf8_lossy(&interp.stderr));
    let vm = Command::new(mora_bin()).args(["run", main_mr.to_str().unwrap(), "--vm"]).output().unwrap();
    assert!(vm.status.success(), "vm err: {}", String::from_utf8_lossy(&vm.stderr));
    assert_eq!(vm.stdout, interp.stdout);

    let bundle = dir.file("bundle_app");
    let b_bundle = Command::new(mora_bin())
        .args(["build", main_mr.to_str().unwrap(), "-o", bundle.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(b_bundle.status.success());
    let run_bundle = Command::new(&bundle).output().unwrap();
    assert!(run_bundle.status.success());
    assert_eq!(run_bundle.stdout, interp.stdout);

    let nat = dir.file("nat_app");
    let b_nat = Command::new(mora_bin())
        .args(["build", main_mr.to_str().unwrap(), "-o", nat.to_str().unwrap(), "--native"])
        .output()
        .unwrap();
    assert!(b_nat.status.success(), "native build err: {}", String::from_utf8_lossy(&b_nat.stderr));
    let run_nat = Command::new(&nat).output().unwrap();
    assert!(run_nat.status.success());
    assert_eq!(run_nat.stdout, interp.stdout);

    // Type error on line 2 of an imported module reports exact imported filename & local line 2
    let bad_mod = dir.file("bad_shape.mr");
    let caller_mr = dir.file("caller.mr");
    fs::write(
        &bad_mod,
        "// ok header\nfn oops() -> f32[2, 2] {\n    return ones(2, 3) @ ones(4, 2)\n}\n",
    )
    .unwrap();
    fs::write(
        &caller_mr,
        "import \"./bad_shape.mr\"\nfn main() {\n    print(oops().shape)\n}\n",
    )
    .unwrap();
    let chk_bad = Command::new(mora_bin())
        .args(["check", caller_mr.to_str().unwrap(), "--json"])
        .output()
        .unwrap();
    assert!(!chk_bad.status.success());
    let err_json: Value = serde_json::from_str(
        String::from_utf8_lossy(&chk_bad.stderr).lines().next().unwrap(),
    )
    .unwrap();
    assert_eq!(err_json["code"], "E0301");
    assert!(err_json["file"].as_str().unwrap().ends_with("bad_shape.mr"));
    assert_eq!(err_json["line"], 3);

    // Missing import & cycle detection return E0204
    let miss_mr = dir.file("miss.mr");
    fs::write(&miss_mr, "import \"./no_such.mr\"\nfn main() {\n}\n").unwrap();
    let miss_out = Command::new(mora_bin()).args(["check", miss_mr.to_str().unwrap()]).output().unwrap();
    assert!(!miss_out.status.success());
    assert!(String::from_utf8_lossy(&miss_out.stderr).contains("E0204"));

    let cyc_a = dir.file("cyc_a.mr");
    let cyc_b = dir.file("cyc_b.mr");
    fs::write(&cyc_a, "import \"./cyc_b.mr\"\nfn main() {\n}\n").unwrap();
    fs::write(&cyc_b, "import \"./cyc_a.mr\"\n").unwrap();
    let cyc_out = Command::new(mora_bin()).args(["check", cyc_a.to_str().unwrap()]).output().unwrap();
    assert!(!cyc_out.status.success());
    assert!(String::from_utf8_lossy(&cyc_out.stderr).contains("E0204"));
}

#[test]
fn p5_mora_test_runner_and_assertions() {
    // 1. Run example test suite via `mora test`
    let demo = repo_path("examples/tests_demo.mr");
    let pass_out = Command::new(mora_bin())
        .arg("test")
        .arg(&demo)
        .output()
        .unwrap();
    assert!(
        pass_out.status.success(),
        "mora test failed: {}",
        String::from_utf8_lossy(&pass_out.stderr)
    );
    let pass_stdout = String::from_utf8_lossy(&pass_out.stdout);
    assert!(pass_stdout.contains("3 passed; 0 failed"), "got: {}", pass_stdout);

    // 2. Verify `--filter` runs only matching tests
    let filt_out = Command::new(mora_bin())
        .args(["test", demo.to_str().unwrap(), "--filter", "prefill"])
        .output()
        .unwrap();
    assert!(filt_out.status.success());
    let filt_stdout = String::from_utf8_lossy(&filt_out.stdout);
    assert!(filt_stdout.contains("1 passed; 0 failed"), "got: {}", filt_stdout);
    assert!(filt_stdout.contains("prefill causal_attention"));

    // 3. Verify `--json` summary payload on passing run
    let json_pass = Command::new(mora_bin())
        .args(["test", demo.to_str().unwrap(), "--json"])
        .output()
        .unwrap();
    assert!(json_pass.status.success());
    let parsed_pass: Value = serde_json::from_slice(&json_pass.stdout).expect("valid json");
    assert_eq!(parsed_pass["ok"], json!(true));
    assert_eq!(parsed_pass["passed"], json!(3));
    assert_eq!(parsed_pass["failed"], json!(0));

    // 4. Verify failing assertions exit non-zero and surface E0408
    let dir = TempDirGuard::new("p5_test_runner");
    let mixed = dir.file("mixed_tests.mr");
    fs::write(
        &mixed,
        r#"
fn main() {
    print("main_executed")
}

test "passing_check" {
    assert_eq(2 + 2, 4)
}

test "failing_assert" {
    assert(false, "boom_msg")
}

test "failing_near" {
    assert_near(1.0, 2.5, 0.05)
}
"#,
    )
    .unwrap();

    // Regular `mora run` runs `main()` and ignores `test` blocks
    let run_out = Command::new(mora_bin())
        .args(["run", mixed.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(run_out.status.success());
    assert_eq!(String::from_utf8_lossy(&run_out.stdout).trim(), "main_executed");

    let fail_out = Command::new(mora_bin())
        .args(["test", mixed.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!fail_out.status.success());
    let fail_stdout = String::from_utf8_lossy(&fail_out.stdout);
    let fail_stderr = String::from_utf8_lossy(&fail_out.stderr);
    assert!(fail_stdout.contains("1 passed; 2 failed"), "got: {}", fail_stdout);
    assert!(fail_stderr.contains("E0408"), "stderr: {}", fail_stderr);
    assert!(fail_stderr.contains("boom_msg"), "stderr: {}", fail_stderr);

    let fail_json = Command::new(mora_bin())
        .args(["test", mixed.to_str().unwrap(), "--json"])
        .output()
        .unwrap();
    assert!(!fail_json.status.success());
    let parsed_fail: Value = serde_json::from_slice(&fail_json.stdout).expect("valid fail json");
    assert_eq!(parsed_fail["ok"], json!(false));
    assert_eq!(parsed_fail["passed"], json!(1));
    assert_eq!(parsed_fail["failed"], json!(2));
    assert_eq!(parsed_fail["tests"][1]["error"]["code"], json!("E0408"));
}

#[test]
fn p11_bootstrap_tahap0_1_map_os_proc_and_str_bytes() {
    let dir = TempDirGuard::new("tahap0_1");
    let script = dir.file("boot_probe.mr");
    let c_src = dir.file("probe.c");
    let c_exe = dir.file("probe_bin");
    let bundle_bin = dir.file("boot_probe_bundle");

    let mr_code = format!(
        r##"fn main() {{
    let args: list[str] = os.args()
    var counts: map[str, i64] = {{}}
    for a in args {{
        counts[a] = counts.get(a, 0) + 1
    }}
    let first_byte: i64 = str.byte_at(args[0], 0)
    let first_ch: str = str.from_byte(first_byte)
    print("ARGS=" + str(len(args)) + " CH=" + first_ch + " CNT=" + str(counts["alpha"]))

    let sh_res: ProcResult = proc.run("sh", ["-c", "printf '%s' \"$MORA_TAG\""], {{ "MORA_TAG": "boot01" }})
    assert_eq(sh_res.status, 0)
    assert_eq(sh_res.stdout, "boot01")

    let c_code: str = "#include <stdio.h>\nint main(void) {{ printf(\"C_OK\"); return 0; }}\n"
    fs.write({c_src_lit}, c_code)
    let cc_res: ProcResult = proc.run("cc", [{c_src_lit}, "-o", {c_exe_lit}])
    if cc_res.status == 0 {{
        let run_c: ProcResult = proc.run({c_exe_lit}, [])
        assert_eq(run_c.status, 0)
        assert_eq(run_c.stdout, "C_OK")
        print("CC=OK")
    }}

    try {{
        os.exit(7)
    }} catch err {{
        print("UNEXPECTED_CATCH=" + err.message)
    }}
}}
"##,
        c_src_lit = serde_json::to_string(&c_src.to_string_lossy().as_ref()).unwrap(),
        c_exe_lit = serde_json::to_string(&c_exe.to_string_lossy().as_ref()).unwrap(),
    );
    fs::write(&script, mr_code).expect("write script");

    // 1. `mora run script.mr -- alpha --custom`
    let run_out = Command::new(mora_bin())
        .arg("run")
        .arg(&script)
        .arg("--")
        .arg("alpha")
        .arg("--custom")
        .output()
        .expect("run mora");
    assert_eq!(
        run_out.status.code(),
        Some(7),
        "expected exit code 7, stderr={}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    assert!(
        run_out.stderr.is_empty(),
        "expected silent os.exit, got stderr={}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    let stdout_str = String::from_utf8_lossy(&run_out.stdout);
    assert!(stdout_str.contains("ARGS=2 CH=a CNT=1"), "stdout={}", stdout_str);
    assert!(!stdout_str.contains("UNEXPECTED_CATCH"), "stdout={}", stdout_str);

    // 2. Standalone bundled executable via `mora-rt` forwards args & exits 7 silently
    let bld = Command::new(mora_bin())
        .arg("build")
        .arg(&script)
        .arg("-o")
        .arg(&bundle_bin)
        .arg("--runtime")
        .arg(mora_rt_bin())
        .output()
        .expect("build bundle");
    assert!(
        bld.status.success(),
        "bundle build failed: {}",
        String::from_utf8_lossy(&bld.stderr)
    );

    let bundle_run = Command::new(&bundle_bin)
        .arg("alpha")
        .arg("--extra")
        .output()
        .expect("run bundled binary");
    assert_eq!(bundle_run.status.code(), Some(7));
    assert!(
        bundle_run.stderr.is_empty(),
        "expected silent bundled os.exit, got stderr={}",
        String::from_utf8_lossy(&bundle_run.stderr)
    );
    let bundle_stdout = String::from_utf8_lossy(&bundle_run.stdout);
    assert!(
        bundle_stdout.contains("ARGS=2 CH=a CNT=1"),
        "bundle_stdout={}",
        bundle_stdout
    );

    // 3. VM backend rejects map literal with E0501
    let vm_script = dir.file("vm_map.mr");
    fs::write(
        &vm_script,
        "fn main() {\n    let m: map[str, i64] = { \"a\": 1 }\n    print(m.len())\n}\n",
    )
    .unwrap();
    let vm_out = Command::new(mora_bin())
        .arg("run")
        .arg("--vm")
        .arg(&vm_script)
        .output()
        .expect("run vm");
    assert!(!vm_out.status.success());
    let vm_err = String::from_utf8_lossy(&vm_out.stderr);
    assert!(vm_err.contains("E0501"), "expected E0501, stderr={}", vm_err);
}

#[test]
fn p15_symbolic_dim_arithmetic_interp_vm_native_and_bundle() {
    let dir = TempDirGuard::new("p15_sym_dim_arith");
    let valid_mr = dir.file("valid_arith.mr");
    let bad_mr = dir.file("bad_arith.mr");
    let bundle_bin = dir.file("valid_arith_bundle");
    let native_bin = dir.file("valid_arith_native");

    fs::write(
        &valid_mr,
        r#"
fn ffn(x: f32[Batch, D], w1: f32[D, D * 4], w2: f32[D * 4, D]) -> f32[Batch, D] {
    return relu(x @ w1) @ w2
}

fn split_head(x: f32[Batch, (H * Dh) / H], w: f32[Dh, 2]) -> f32[Batch, 2] {
    return x @ w
}

fn add_comm(a: f32[A + B, 2], b: f32[B + A, 2]) -> f32[A + B, 2] {
    return a + b
}

fn main() {
    let x = ones(2, 4)
    let w1 = ones(4, 16)
    let w2 = ones(16, 4)
    let y = ffn(x, w1, w2)
    let h = split_head(ones(2, 4), ones(4, 2))
    let c = add_comm(ones(3, 2), ones(3, 2))
    print(y.shape)
    print(sum(y))
    print(h.shape)
    print(sum(h))
    print(c.shape)
    print(sum(c))
}
"#,
    )
    .unwrap();

    fs::write(
        &bad_mr,
        r#"
fn ffn(x: f32[Batch, D], w1: f32[D, D * 4], w2: f32[D * 4, D]) -> f32[Batch, D] {
    return relu(x @ w1) @ w2
}

fn main() {
    let y = ffn(ones(2, 4), ones(4, 8), ones(16, 4))
    print(y.shape)
}
"#,
    )
    .unwrap();

    let chk_ok = Command::new(mora_bin())
        .arg("check")
        .arg(&valid_mr)
        .output()
        .unwrap();
    assert!(
        chk_ok.status.success(),
        "valid symbolic dim arith check failed: {}",
        String::from_utf8_lossy(&chk_ok.stderr)
    );

    let chk_bad = Command::new(mora_bin())
        .arg("check")
        .arg(&bad_mr)
        .output()
        .unwrap();
    assert!(!chk_bad.status.success());
    let bad_err = String::from_utf8_lossy(&chk_bad.stderr);
    assert!(
        bad_err.contains("E0303") || bad_err.contains("E0301"),
        "expected E0303 or E0301, got: {}",
        bad_err
    );

    let run_interp = Command::new(mora_bin())
        .arg("run")
        .arg(&valid_mr)
        .output()
        .unwrap();
    assert!(
        run_interp.status.success(),
        "interp failed: {}",
        String::from_utf8_lossy(&run_interp.stderr)
    );

    let run_vm = Command::new(mora_bin())
        .arg("run")
        .arg("--vm")
        .arg(&valid_mr)
        .output()
        .unwrap();
    assert!(
        run_vm.status.success(),
        "vm failed: {}",
        String::from_utf8_lossy(&run_vm.stderr)
    );
    assert_eq!(run_vm.stdout, run_interp.stdout, "vm stdout mismatch");

    let bld_bundle = Command::new(mora_bin())
        .arg("build")
        .arg(&valid_mr)
        .arg("-o")
        .arg(&bundle_bin)
        .output()
        .unwrap();
    assert!(
        bld_bundle.status.success(),
        "bundle build failed: {}",
        String::from_utf8_lossy(&bld_bundle.stderr)
    );
    let bundle_bytes = fs::read(&bundle_bin).unwrap();
    assert!(
        bundle_bytes.ends_with(b"MORA_BUNDLE_V02!"),
        "expected MORA_BUNDLE_V02! trailer"
    );
    let run_bundle = Command::new(&bundle_bin).output().unwrap();
    assert!(
        run_bundle.status.success(),
        "bundle run failed: {}",
        String::from_utf8_lossy(&run_bundle.stderr)
    );
    assert_eq!(
        run_bundle.stdout, run_interp.stdout,
        "bundle stdout mismatch"
    );

    let bld_native = Command::new(mora_bin())
        .arg("build")
        .arg(&valid_mr)
        .arg("--native")
        .arg("-o")
        .arg(&native_bin)
        .output()
        .unwrap();
    assert!(
        bld_native.status.success(),
        "native build failed: {}",
        String::from_utf8_lossy(&bld_native.stderr)
    );
    let run_native = Command::new(&native_bin).output().unwrap();
    assert!(
        run_native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&run_native.stderr)
    );
    assert_eq!(
        run_native.stdout, run_interp.stdout,
        "native stdout mismatch"
    );
}

#[test]
fn p18_enums_option_result_and_exhaustive_match_e2e() {
    let dir = TempDirGuard::new("p18_enums");
    let app_mr = dir.file("agent_enum.mr");
    let bad_mr = dir.file("bad_match.mr");
    let bundle_bin = dir.file("agent_enum_bundle");
    let hybrid_bin = dir.file("agent_enum_hybrid");
    let native_bin = dir.file("agent_enum_native");

    let valid_src = r#"enum AgentAction {
    Answer(str)
    Tool(str, i64)
    Empty
}

fn score(a: f32[2, 2], b: f32[2, 2]) -> f32[2, 2] {
    return relu(a @ b)
}

fn decide(code: i64) -> Result[Option[AgentAction], str] {
    if code < 0 {
        return Err("neg")
    }
    if code == 0 {
        return Ok(None)
    }
    if code == 1 {
        return Ok(Some(AgentAction::Empty))
    }
    return Ok(Some(AgentAction::Tool("rank", code)))
}

fn format_step(r: Result[Option[AgentAction], str]) -> str {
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
        AgentAction::Answer(s) => s
        AgentAction::Tool(name, k) => name + ":" + str(k)
        AgentAction::Empty => "EMPTY"
    }
}

fn main() {
    let s = score(ones(2, 2), ones(2, 2))
    print("SCORE=" + str(sum(s)))
    print(format_step(decide(-1)))
    print(format_step(decide(0)))
    print(format_step(decide(1)))
    print(format_step(decide(4)))
    let fallback: Option[i64] = None
    assert(fallback.is_none())
    assert_eq(fallback.unwrap_or(77), 77)
    let r_ok: Result[i64, str] = Ok(9)
    assert(r_ok.is_ok())
    assert_eq(r_ok.ok().unwrap_or(0), 9)
}
"#;
    fs::write(&app_mr, valid_src).unwrap();

    // 1. Format check passes cleanly
    let fmt_out = Command::new(mora_bin())
        .args(["fmt", "--check"])
        .arg(&app_mr)
        .output()
        .unwrap();
    assert!(
        fmt_out.status.success(),
        "fmt --check failed: {}",
        String::from_utf8_lossy(&fmt_out.stderr)
    );

    // 2. Non-exhaustive match fails check with E0310 naming missing variant
    fs::write(
        &bad_mr,
        "enum Mode {\n    Fast\n    Accurate\n}\nfn f(m: Mode) -> i64 {\n    return match m {\n        Mode::Fast => 1\n    }\n}\n",
    )
    .unwrap();
    let bad_chk = Command::new(mora_bin())
        .arg("check")
        .arg(&bad_mr)
        .output()
        .unwrap();
    assert!(!bad_chk.status.success());
    let bad_err = String::from_utf8_lossy(&bad_chk.stderr);
    assert!(bad_err.contains("E0310"), "expected E0310, got: {}", bad_err);
    assert!(
        bad_err.contains("Mode::Accurate"),
        "expected missing Mode::Accurate in error, got: {}",
        bad_err
    );

    // 3. Interpreter `mora run`
    let run_out = Command::new(mora_bin())
        .arg("run")
        .arg(&app_mr)
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "mora run failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    let expected = "SCORE=8\nERR:neg\nNONE\nEMPTY\nrank:4\n";
    assert_eq!(String::from_utf8_lossy(&run_out.stdout), expected);

    // 4. V2 bundle `mora build`
    let bld_v2 = Command::new(mora_bin())
        .args(["build", "-o"])
        .arg(&bundle_bin)
        .arg(&app_mr)
        .output()
        .unwrap();
    assert!(
        bld_v2.status.success(),
        "mora build failed: {}",
        String::from_utf8_lossy(&bld_v2.stderr)
    );
    let run_v2 = Command::new(&bundle_bin).output().unwrap();
    assert!(run_v2.status.success());
    assert_eq!(String::from_utf8_lossy(&run_v2.stdout), expected);

    // 5. `mora build --hybrid` offloads `score` while main uses enum/Option/Result/match
    let bld_hyb = Command::new(mora_bin())
        .args(["build", "--hybrid", "-o"])
        .arg(&hybrid_bin)
        .arg(&app_mr)
        .output()
        .unwrap();
    assert!(
        bld_hyb.status.success(),
        "mora build --hybrid failed: {}",
        String::from_utf8_lossy(&bld_hyb.stderr)
    );
    let run_hyb = Command::new(&hybrid_bin)
        .env("MORA_HYBRID_TRACE", "1")
        .output()
        .unwrap();
    assert!(run_hyb.status.success());
    assert_eq!(String::from_utf8_lossy(&run_hyb.stdout), expected);
    assert!(
        String::from_utf8_lossy(&run_hyb.stderr).contains("[mora-hybrid] offload score -> native"),
        "expected score offload trace, got: {}",
        String::from_utf8_lossy(&run_hyb.stderr)
    );

    // 6. `--vm` cleanly rejects enum/match with E0501
    let run_vm = Command::new(mora_bin())
        .args(["run", "--vm"])
        .arg(&app_mr)
        .output()
        .unwrap();
    assert!(!run_vm.status.success());
    assert!(
        String::from_utf8_lossy(&run_vm.stderr).contains("E0501"),
        "expected E0501 from --vm, got: {}",
        String::from_utf8_lossy(&run_vm.stderr)
    );
    let _ = &native_bin;
}

#[test]
fn p31_init_templates_check_fmt_test_and_run() {
    let dir = TempDirGuard::new("init_templates_e2e");

    // 1. Unknown template must fail cleanly
    let bad_dir = dir.file("bogus_tpl");
    let bad_init = Command::new(mora_bin())
        .arg("init")
        .arg(&bad_dir)
        .args(["--template", "bogus"])
        .output()
        .unwrap();
    assert!(!bad_init.status.success(), "expected unknown template to fail");

    // 2. All 5 templates scaffold, check, fmt --check, and run/test/build-native
    for tpl in ["default", "agent", "mcp", "daemon", "tensor"] {
        let proj = dir.file(&format!("proj_{}", tpl));
        let pkg_name = format!("demo_{}", tpl);
        let init_out = Command::new(mora_bin())
            .arg("init")
            .arg(&proj)
            .args(["--name", &pkg_name, "--template", tpl, "--json"])
            .output()
            .unwrap();
        assert!(
            init_out.status.success(),
            "mora init --template {} failed: {}",
            tpl,
            String::from_utf8_lossy(&init_out.stderr)
        );
        let init_val: Value = serde_json::from_slice(&init_out.stdout).unwrap();
        assert_eq!(init_val["status"], "ok");
        assert_eq!(init_val["template"], tpl);

        let main_mr = proj.join("src/main.mr");
        assert!(main_mr.exists());

        let chk_out = Command::new(mora_bin())
            .arg("check")
            .arg(&main_mr)
            .output()
            .unwrap();
        assert!(
            chk_out.status.success(),
            "mora check template '{}' failed: {}",
            tpl,
            String::from_utf8_lossy(&chk_out.stderr)
        );

        let fmt_out = Command::new(mora_bin())
            .args(["fmt", "--check"])
            .arg(&main_mr)
            .output()
            .unwrap();
        assert!(
            fmt_out.status.success(),
            "mora fmt --check template '{}' failed: {}",
            tpl,
            String::from_utf8_lossy(&fmt_out.stderr)
        );

        if tpl != "default" {
            let test_out = Command::new(mora_bin())
                .arg("test")
                .arg(&main_mr)
                .output()
                .unwrap();
            assert!(
                test_out.status.success(),
                "mora test template '{}' failed: {}",
                tpl,
                String::from_utf8_lossy(&test_out.stderr)
            );
        }

        if tpl != "mcp" {
            let run_out = Command::new(mora_bin())
                .arg("run")
                .arg(&main_mr)
                .env_remove("OPENAI_API_KEY")
                .output()
                .unwrap();
            assert!(
                run_out.status.success(),
                "mora run template '{}' failed: {}",
                tpl,
                String::from_utf8_lossy(&run_out.stderr)
            );
            let stdout = String::from_utf8_lossy(&run_out.stdout);
            match tpl {
                "default" => assert!(stdout.contains(&format!("Hello from {}!", pkg_name))),
                "agent" => assert!(stdout.contains("OPENAI_API_KEY")),
                "daemon" => assert!(stdout.contains(&format!("daemon={} ", pkg_name)) && stdout.contains("status=ready")),
                "tensor" => assert_eq!(stdout.trim(), "sum=2.5"),
                _ => {}
            }
        }

        if tpl == "tensor" {
            let nat_bin = dir.file("tensor_native_bin");
            let nat_build = Command::new(mora_bin())
                .args(["build", "--native"])
                .arg(&main_mr)
                .arg("-o")
                .arg(&nat_bin)
                .output()
                .unwrap();
            assert!(
                nat_build.status.success(),
                "mora build --native tensor template failed: {}",
                String::from_utf8_lossy(&nat_build.stderr)
            );
            let nat_run = Command::new(&nat_bin).output().unwrap();
            assert!(nat_run.status.success());
            assert_eq!(String::from_utf8_lossy(&nat_run.stdout).trim(), "sum=2.5");
        }
    }
}

#[test]
fn p32_v04_impl_methods_full_stack() {
    let dir = TempDirGuard::new("p32_v04_impl");

    // 1. Full-stack program covering schema impl, enum impl, associated fns,
    //    immutable & var self methods, nested/indexed lvalue mutation, early return,
    //    postfix ? mutation write-back, user method name `len`, and symbolic tensors.
    let impl_mr = dir.file("impl_full.mr");
    let impl_src = r#"schema Point {
    x: i64
    y: i64
}

impl Point {
    fn new(x: i64, y: i64) -> Self {
        return Self { x: x, y: y }
    }

    fn origin() -> Self {
        return Self::new(0, 0)
    }

    fn dist_sq(self) -> i64 {
        return self.x * self.x + self.y * self.y
    }

    fn translated(self, dx: i64, dy: i64) -> Self {
        return Self::new(self.x + dx, self.y + dy)
    }
}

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

    fn len(self) -> i64 {
        return self.n * 2
    }

    fn inc(var self, by: i64) -> i64 {
        self.n = self.n + by
        return self.n
    }

    fn bump_or_cap(var self, cap: i64) -> i64 {
        self.n = self.n + 1
        if self.n >= cap {
            return cap
        }
        self.n = self.n + 10
        return self.n
    }

    fn inc_checked(var self, opt: Option[i64]) -> Option[i64] {
        self.n = self.n + 1
        let v = opt?
        self.n = self.n + v
        return Some(self.n)
    }
}

schema Wrapper {
    counter: Counter
}

enum Shape {
    Circle(i64)
    Rect(i64, i64)
}

impl Shape {
    fn unit_circle() -> Self {
        return Self::Circle(1)
    }

    fn area_approx(self) -> i64 {
        return match self {
            Self::Circle(r) => r * r * 3
            Self::Rect(w, h) => w * h
        }
    }

    fn scale(var self, factor: i64) {
        self = match self {
            Self::Circle(r) => Self::Circle(r * factor)
            Self::Rect(w, h) => Self::Rect(w * factor, h * factor)
        }
    }
}

schema Linear {
    w: f32[4, 2]
}

impl Linear {
    fn forward(self, x: f32[B, 4]) -> f32[B, 2] {
        return x @ self.w
    }
}

fn main() {
    let d1 = Point::origin().dist_sq()
    let d2 = Point::new(1, 2).translated(2, 2).dist_sq()

    var c = Counter::new(10)
    let r_inc = c.inc(5)
    let r_len = c.len()
    let r_cap1 = c.bump_or_cap(16)
    let r_cap2 = c.bump_or_cap(100)
    let r_some = match c.inc_checked(Some(4)) {
        Some(v) => v
        None => -1
    }
    let r_none = match c.inc_checked(None) {
        Some(v) => v
        None => -1
    }
    let c_final = c.get()

    var w = Wrapper { counter: Counter::new(3) }
    let w_after = w.counter.inc(2)

    var cs: list[Counter] = [Counter::new(10), Counter::new(20)]
    let cs_after = cs[1].inc(5)

    var sh = Shape::unit_circle()
    let sh_a0 = sh.area_approx()
    sh.scale(3)
    let sh_a1 = sh.area_approx()
    var rect = Shape::Rect(2, 3)
    rect.scale(2)
    let rect_a = rect.area_approx()

    let lin = Linear { w: ones(4, 2) * 0.5 }
    let y = lin.forward(ones(3, 4))
    let y_sum = sum(y)

    let p1 = str(d1) + ":" + str(d2) + ":" + str(r_inc) + ":" + str(r_len) + ":" + str(r_cap1)
    let p2 = str(r_cap2) + ":" + str(r_some) + ":" + str(r_none) + ":" + str(c_final)
    let p3 = str(w_after) + "/" + str(w.counter.get()) + ":" + str(cs_after) + "/" + str(cs[1].get())
    let p4 = str(sh_a0) + "/" + str(sh_a1) + "/" + str(rect_a) + ":" + str(y_sum)
    print(p1 + ":" + p2 + ":" + p3 + ":" + p4)
}
"#;
    fs::write(&impl_mr, impl_src).unwrap();

    // Formatter --check and idempotence on impl_full.mr
    let fmt_chk = Command::new(mora_bin())
        .args(["fmt", "--check"])
        .arg(&impl_mr)
        .output()
        .unwrap();
    assert!(
        fmt_chk.status.success(),
        "mora fmt --check failed on impl_full.mr: {}",
        String::from_utf8_lossy(&fmt_chk.stderr)
    );

    // 2. Interpreter (`mora run`)
    let interp_out = Command::new(mora_bin())
        .args(["run"])
        .arg(&impl_mr)
        .output()
        .unwrap();
    assert!(
        interp_out.status.success(),
        "mora run impl_full.mr failed: {}",
        String::from_utf8_lossy(&interp_out.stderr)
    );
    let expected_stdout = String::from_utf8_lossy(&interp_out.stdout).trim().to_string();
    assert_eq!(
        expected_stdout,
        "0:25:15:30:16:27:32:-1:33:5/5:25/25:3/27/24:12",
        "unexpected impl_full.mr output"
    );

    // 3. V2 Bundle (`mora build`)
    let bundle_bin = dir.file("impl_bundle_bin");
    let bld_bundle = Command::new(mora_bin())
        .arg("build")
        .arg(&impl_mr)
        .arg("-o")
        .arg(&bundle_bin)
        .output()
        .unwrap();
    assert!(
        bld_bundle.status.success(),
        "mora build impl_full.mr failed: {}",
        String::from_utf8_lossy(&bld_bundle.stderr)
    );
    let run_bundle = Command::new(&bundle_bin).output().unwrap();
    assert!(
        run_bundle.status.success(),
        "bundled impl binary failed: {}",
        String::from_utf8_lossy(&run_bundle.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run_bundle.stdout).trim(),
        expected_stdout,
        "V2 bundle stdout mismatch"
    );

    // 4. Rust Native C99 AOT (`mora build --native`)
    let native_bin = dir.file("impl_native_bin");
    let bld_native = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&impl_mr)
        .arg("-o")
        .arg(&native_bin)
        .output()
        .unwrap();
    assert!(
        bld_native.status.success(),
        "mora build --native impl_full.mr failed: {}",
        String::from_utf8_lossy(&bld_native.stderr)
    );
    let run_native = Command::new(&native_bin).output().unwrap();
    assert!(
        run_native.status.success(),
        "native impl binary failed: {}",
        String::from_utf8_lossy(&run_native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run_native.stdout).trim(),
        expected_stdout,
        "native C99 stdout mismatch"
    );

    // 5. Bytecode VM (`mora run --vm`) parity on VM-supported subset
    let vm_mr = dir.file("impl_vm.mr");
    fs::write(
        &vm_mr,
        r#"schema Point {
    x: i64
    y: i64
}
impl Point {
    fn new(x: i64, y: i64) -> Self {
        return Self { x: x, y: y }
    }
    fn translated(self, dx: i64, dy: i64) -> Self {
        return Self::new(self.x + dx, self.y + dy)
    }
    fn dist_sq(self) -> i64 {
        return self.x * self.x + self.y * self.y
    }
}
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
    fn inc(var self, by: i64) -> i64 {
        self.n = self.n + by
        return self.n
    }
}
schema Linear {
    w: f32[4, 2]
}
impl Linear {
    fn forward(self, x: f32[B, 4]) -> f32[B, 2] {
        return x @ self.w
    }
}
fn main() {
    let d = Point::new(1, 2).translated(2, 2).dist_sq()
    var c = Counter::new(4)
    let r = c.inc(6)
    let lin = Linear { w: ones(4, 2) * 0.5 }
    let s = sum(lin.forward(ones(3, 4)))
    print(str(d) + ":" + str(r) + ":" + str(c.get()) + ":" + str(s))
}
"#,
    )
    .unwrap();
    let vm_ref = Command::new(mora_bin()).args(["run"]).arg(&vm_mr).output().unwrap();
    assert!(vm_ref.status.success(), "mora run impl_vm failed");
    let vm_out = Command::new(mora_bin())
        .args(["run", "--vm"])
        .arg(&vm_mr)
        .output()
        .unwrap();
    assert!(
        vm_out.status.success(),
        "mora run --vm impl_vm failed: {}",
        String::from_utf8_lossy(&vm_out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&vm_out.stdout).trim(),
        String::from_utf8_lossy(&vm_ref.stdout).trim(),
        "Bytecode VM stdout mismatch"
    );

    // 6. Compile-time diagnostic checks via `mora check --json`
    let bad_cases: &[(&str, &str, &str)] = &[
        (
            "bad_let_mut_self.mr",
            "E0308",
            "schema C { n: i64 }\nimpl C {\n    fn inc(var self) { self.n = self.n + 1 }\n}\nfn main() {\n    let c = C { n: 1 }\n    c.inc()\n}\n",
        ),
        (
            "bad_temp_mut_self.mr",
            "E0308",
            "schema C { n: i64 }\nimpl C {\n    fn new(v: i64) -> Self { return Self { n: v } }\n    fn inc(var self) { self.n = self.n + 1 }\n}\nfn main() {\n    C::new(1).inc()\n}\n",
        ),
        (
            "bad_dot_assoc.mr",
            "E0311",
            "schema C { n: i64 }\nimpl C {\n    fn new(v: i64) -> Self { return Self { n: v } }\n}\nfn main() {\n    let c = C { n: 1 }\n    let x = c.new(2)\n}\n",
        ),
        (
            "bad_assoc_no_parens.mr",
            "E0311",
            "schema C { n: i64 }\nimpl C {\n    fn new(v: i64) -> Self { return Self { n: v } }\n}\nfn main() {\n    let f = C::new\n}\n",
        ),
        (
            "bad_enum_collide.mr",
            "E0309",
            "enum E {\n    A\n    B(i64)\n}\nimpl E {\n    fn A(self) -> i64 { return 1 }\n}\nfn main() {}\n",
        ),
        (
            "bad_self_outside.mr",
            "E0307",
            "fn bad(x: Self) -> i64 {\n    return 1\n}\nfn main() {}\n",
        ),
        (
            "bad_unknown_target.mr",
            "E0307",
            "impl UnknownType {\n    fn f() -> i64 { return 1 }\n}\nfn main() {}\n",
        ),
    ];
    for (fname, expected_code, code) in bad_cases {
        let p = dir.file(fname);
        fs::write(&p, code).unwrap();
        let out = Command::new(mora_bin())
            .args(["check", "--json"])
            .arg(&p)
            .output()
            .unwrap();
        assert!(
            !out.status.success(),
            "expected mora check --json to fail with {} for {}",
            expected_code,
            fname
        );
        let text = format!(
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            text.contains(expected_code),
            "expected diagnostic {} for {}, got:\n{}",
            expected_code,
            fname,
            text
        );
    }

    // 7. Self-hosted morac 3-stage bootstrap fixed-point + impl compile/run + fmt parity
    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let entry_mr = manifest_dir.join("compiler/src/main.mr");

    let stage1_bin = dir.file("morac_stage1");
    let b1 = Command::new(mora_bin())
        .args(["build", "--native", "-o"])
        .arg(&stage1_bin)
        .arg(&entry_mr)
        .output()
        .unwrap();
    assert!(
        b1.status.success(),
        "stage1 build failed: {}",
        String::from_utf8_lossy(&b1.stderr)
    );

    let stage2_bin = dir.file("morac_stage2");
    let b2 = Command::new(&stage1_bin)
        .arg("build")
        .arg(&entry_mr)
        .arg("-o")
        .arg(&stage2_bin)
        .output()
        .unwrap();
    assert!(
        b2.status.success(),
        "stage2 build failed: {}",
        String::from_utf8_lossy(&b2.stderr)
    );

    let stage2_c_path = dir.file("stage2.c");
    let emit_s2 = Command::new(&stage1_bin)
        .arg("emit-c")
        .arg(&entry_mr)
        .arg("-o")
        .arg(&stage2_c_path)
        .output()
        .unwrap();
    assert!(
        emit_s2.status.success(),
        "stage1 emit-c failed: {}",
        String::from_utf8_lossy(&emit_s2.stderr)
    );

    let stage3_c_path = dir.file("stage3.c");
    let emit_s3 = Command::new(&stage2_bin)
        .arg("emit-c")
        .arg(&entry_mr)
        .arg("-o")
        .arg(&stage3_c_path)
        .output()
        .unwrap();
    assert!(
        emit_s3.status.success(),
        "stage2 emit-c failed: {}",
        String::from_utf8_lossy(&emit_s3.stderr)
    );

    let stage2_c = fs::read_to_string(&stage2_c_path).unwrap();
    let stage3_c = fs::read_to_string(&stage3_c_path).unwrap();
    assert!(!stage2_c.is_empty());
    assert_eq!(
        stage2_c,
        stage3_c,
        "fixed-point mismatch: stage2.c ({} B) != stage3.c ({} B)",
        stage2_c.len(),
        stage3_c.len()
    );

    // Compile and run impl_full.mr via morac_stage2
    let morac_prog_bin = dir.file("impl_morac_bin");
    let mc_bld = Command::new(&stage2_bin)
        .arg("build")
        .arg(&impl_mr)
        .arg("-o")
        .arg(&morac_prog_bin)
        .output()
        .unwrap();
    assert!(
        mc_bld.status.success(),
        "morac_stage2 build impl_full.mr failed: {}",
        String::from_utf8_lossy(&mc_bld.stderr)
    );
    let mc_run = Command::new(&morac_prog_bin).output().unwrap();
    assert!(
        mc_run.status.success(),
        "morac_stage2 impl_full binary failed: {}",
        String::from_utf8_lossy(&mc_run.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&mc_run.stdout).trim(),
        expected_stdout,
        "morac_stage2 stdout mismatch vs Rust mora run"
    );

    // morac_stage2 fmt vs mora fmt parity on messy impl snippet
    let messy_impl = dir.file("messy_impl.mr");
    fs::write(
        &messy_impl,
        "schema Counter{n:i64}\nimpl   Counter{fn   new(v:i64)->Self{return Self{n:v}}fn inc(var self,by:i64)->i64{self.n=self.n+by;return self.n}}\nfn main(){var c=Counter::new(1);print(c.inc(2))}\n",
    )
    .unwrap();
    let mc_fmt = Command::new(&stage2_bin)
        .args(["fmt", "--stdout"])
        .arg(&messy_impl)
        .output()
        .unwrap();
    let rs_fmt = Command::new(mora_bin())
        .args(["fmt", "--stdout"])
        .arg(&messy_impl)
        .output()
        .unwrap();
    assert!(
        mc_fmt.status.success(),
        "morac_stage2 fmt failed: {}",
        String::from_utf8_lossy(&mc_fmt.stderr)
    );
    assert!(
        rs_fmt.status.success(),
        "mora fmt failed: {}",
        String::from_utf8_lossy(&rs_fmt.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&mc_fmt.stdout),
        String::from_utf8_lossy(&rs_fmt.stdout),
        "morac_stage2 fmt vs mora fmt parity mismatch on impl block"
    );
}
