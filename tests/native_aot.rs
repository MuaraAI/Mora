// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

mod common;
#[allow(unused_imports)]
use common::*;

fn exe_file(dir: &TempDirGuard, name: &str) -> PathBuf {
    dir.file(&format!("{}{}", name, std::env::consts::EXE_SUFFIX))
}

#[test]
fn native_atomic_checkpoint_replaces_existing_file_and_cleans_failed_write() {
    let dir = TempDirGuard::new("native_checkpoint");
    let source = dir.file("checkpoint.mr");
    let executable = exe_file(&dir, "checkpoint");
    fs::write(
        &source,
        r#"fn main() {
    let args = os.args()
    let occupied = "nested" + args[1] + ".mora-checkpoint-" + str(os.pid()) + "-0"
    fs.write(occupied, "untouched")
    fs.atomic_write(args[0], "updated")
}
"#,
    )
    .unwrap();
    let build = Command::new(mora_bin())
        .arg("build")
        .arg(&source)
        .args(["--native", "-o"])
        .arg(&executable)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));

    for (name, blocked) in [("replace", false), ("blocked", true)] {
        let workspace = dir.file(name);
        fs::create_dir(&workspace).unwrap();
        let nested = workspace.join("nested");
        fs::create_dir(&nested).unwrap();
        let checkpoint = nested.join("state.json");
        if blocked {
            fs::create_dir(&checkpoint).unwrap();
        } else {
            fs::write(&checkpoint, "old").unwrap();
        }
        let output = Command::new(&executable)
            .arg(PathBuf::from("nested").join("state.json"))
            .arg(std::path::MAIN_SEPARATOR.to_string())
            .current_dir(&workspace)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        if blocked {
            assert!(!output.status.success() && stderr.contains("failed to replace destination"), "{stderr}");
            assert!(checkpoint.is_dir());
        } else {
            assert!(output.status.success(), "{stderr}");
            assert_eq!(fs::read_to_string(checkpoint).unwrap(), "updated");
        }
        let temporaries: Vec<_> = fs::read_dir(nested)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.file_name().unwrap().to_string_lossy().starts_with(".mora-checkpoint-"))
            .collect();
        assert_eq!(temporaries.len(), 1, "{temporaries:?}");
        assert_eq!(fs::read_to_string(&temporaries[0]).unwrap(), "untouched");
        assert_eq!(fs::read_dir(workspace).unwrap().count(), 1);
    }
}

#[test]
fn p2_ir_arena_and_native_aot_compile_and_run() {
    let dir = TempDirGuard::new("p2_native");
    let lin_file = repo_path("examples/linear_relu.mr");
    let mlp_file = repo_path("examples/mlp_bench.mr");
    let rag_file = repo_path("examples/mini_rag.mr");

    // 1. `mora ir` shows arena lifecycle + return promotion
    let ir_out = Command::new(mora_bin())
        .arg("ir")
        .arg(&mlp_file)
        .output()
        .unwrap();
    assert!(ir_out.status.success());
    let ir_txt = String::from_utf8_lossy(&ir_out.stdout);
    assert!(ir_txt.contains("ARENA_MARK #0 [frame]"));
    assert!(ir_txt.contains("ARENA_MARK #1 [frame]"));
    assert!(ir_txt.contains("PROMOTE_TO_CALLER"));
    assert!(ir_txt.contains("ARENA_RESET #1 [frame]"));
    assert!(ir_txt.contains("ARENA_RESET #0 [frame]"));

    // 2. `--emit-c` generates standalone C99 containing MoraArenaPool
    let c_out_path = dir.file("linear_relu.c");
    let emit_c = Command::new(mora_bin())
        .arg("build")
        .arg(&lin_file)
        .arg("-o")
        .arg(&c_out_path)
        .arg("--emit-c")
        .output()
        .unwrap();
    assert!(emit_c.status.success());
    let c_src = fs::read_to_string(&c_out_path).unwrap();
    assert!(c_src.contains("MoraArenaPool"));
    assert!(c_src.contains("mora_fn_linear_relu"));

    // 3. `--native` compiles `linear_relu.mr` and runs identically to interpreter
    let lin_native = exe_file(&dir, "linear_relu_native");
    let bld_lin = Command::new(mora_bin())
        .arg("build")
        .arg(&lin_file)
        .arg("-o")
        .arg(&lin_native)
        .arg("--native")
        .output()
        .unwrap();
    assert!(
        bld_lin.status.success(),
        "native build linear_relu failed: {}",
        String::from_utf8_lossy(&bld_lin.stderr)
    );
    let lin_out = Command::new(&lin_native).output().unwrap();
    assert!(lin_out.status.success());
    assert_eq!(String::from_utf8_lossy(&lin_out.stdout).trim(), "[4, 256]");

    // 4. `--native` compiles `mlp_bench.mr` and matches interpreter stdout
    let mlp_interp = Command::new(mora_bin())
        .arg("run")
        .arg(&mlp_file)
        .output()
        .unwrap();
    assert!(mlp_interp.status.success());

    let mlp_native = exe_file(&dir, "mlp_bench_native");
    let bld_mlp = Command::new(mora_bin())
        .arg("build")
        .arg(&mlp_file)
        .arg("-o")
        .arg(&mlp_native)
        .arg("--native")
        .output()
        .unwrap();
    assert!(
        bld_mlp.status.success(),
        "native build mlp_bench failed: {}",
        String::from_utf8_lossy(&bld_mlp.stderr)
    );
    let mlp_nat_out = Command::new(&mlp_native).output().unwrap();
    assert!(mlp_nat_out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&mlp_nat_out.stdout),
        String::from_utf8_lossy(&mlp_interp.stdout)
    );

    // 5. Unsupported runtime-only program (`mini_rag.mr`) fails `--native` cleanly with E0501
    let rag_native = exe_file(&dir, "mini_rag_native");
    let bld_rag = Command::new(mora_bin())
        .arg("build")
        .arg(&rag_file)
        .arg("-o")
        .arg(&rag_native)
        .arg("--native")
        .arg("--json")
        .output()
        .unwrap();
    assert!(!bld_rag.status.success());
    let err_txt = String::from_utf8_lossy(&bld_rag.stderr);
    assert!(err_txt.contains("E0501"));
}

#[test]
fn p2_2_native_extern_c_ffi_and_simd() {
    let dir = TempDirGuard::new("p2_2_extern_simd");

    let c_helper = dir.file("helper.c");
    fs::write(
        &c_helper,
        r#"#include <stdint.h>
#include <stddef.h>

typedef struct {
    int64_t dims[8];
    size_t rank;
    size_t len;
    float *data;
} MoraTensor;

float c_weighted_sum(float a, float b) {
    return a * 2.0f + b * 3.0f;
}

float c_tensor_total(MoraTensor t) {
    float acc = 0.0f;
    for (size_t i = 0; i < t.len; i++) acc += t.data[i];
    return acc;
}
"#,
    )
    .unwrap();

    let ffi_mr = dir.file("ffi_test.mr");
    fs::write(
        &ffi_mr,
        r#"extern fn c_weighted_sum(a: f32, b: f32) -> f32
extern fn c_tensor_total(t: f32[N, M]) -> f32
extern fn hypotf(a: f32, b: f32) -> f32

fn main() {
    let t = ones(3, 4) * 2.0
    let wsum = c_weighted_sum(1.5, 2.0)
    let tot = c_tensor_total(t)
    let h = hypotf(3.0, 4.0)
    print(wsum)
    print(tot)
    print(h)
}
"#,
    )
    .unwrap();

    // Interpreter rejects extern fn with explicit message
    let interp_fail = Command::new(mora_bin())
        .arg("run")
        .arg(&ffi_mr)
        .output()
        .unwrap();
    assert!(!interp_fail.status.success());
    assert!(String::from_utf8_lossy(&interp_fail.stderr).contains("extern"));

    // Compile and link with helper.c cleanly
    let ffi_bin = exe_file(&dir, "ffi_app");
    let bld = Command::new(mora_bin())
        .arg("build")
        .arg(&ffi_mr)
        .arg("-o")
        .arg(&ffi_bin)
        .arg("--native")
        .arg("--link")
        .arg(&c_helper)
        .output()
        .unwrap();
    assert!(
        bld.status.success(),
        "extern fn native build failed: {}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let ffi_out = Command::new(&ffi_bin).output().unwrap();
    assert!(ffi_out.status.success());
    assert_eq!(String::from_utf8_lossy(&ffi_out.stdout), "9\n24\n5\n");

    // Verify native AVX2/FMA (-march=native default) vs --portable produce identical output on mlp_bench
    let mlp_file = repo_path("examples/mlp_bench.mr");
    let nat_bin = exe_file(&dir, "mlp_nat");
    let port_bin = exe_file(&dir, "mlp_port");
    assert!(Command::new(mora_bin())
        .args(["build", mlp_file.to_str().unwrap(), "-o", nat_bin.to_str().unwrap(), "--native"])
        .output()
        .unwrap()
        .status
        .success());
    assert!(Command::new(mora_bin())
        .args([
            "build",
            mlp_file.to_str().unwrap(),
            "-o",
            port_bin.to_str().unwrap(),
            "--native",
            "--portable",
        ])
        .output()
        .unwrap()
        .status
        .success());
    let o_nat = Command::new(&nat_bin).output().unwrap();
    let o_port = Command::new(&port_bin).output().unwrap();
    assert!(o_nat.status.success() && o_port.status.success());
    assert_eq!(o_nat.stdout, o_port.stdout);
}

#[test]
fn p2_2_bytecode_vm_matches_interpreter_and_native() {
    let dir = TempDirGuard::new("p2_2_vm");
    for (idx, ex) in [
        "examples/linear_relu.mr",
        "examples/mlp_bench.mr",
        "examples/native_kernel.mr",
    ]
    .iter()
    .enumerate()
    {
        let mr = repo_path(ex);
        let interp = Command::new(mora_bin()).arg("run").arg(&mr).output().unwrap();
        let vm = Command::new(mora_bin())
            .args(["run", mr.to_str().unwrap(), "--vm"])
            .output()
            .unwrap();
        let nat_bin = exe_file(&dir, &format!("nat_{}", idx));
        let bld = Command::new(mora_bin())
            .args([
                "build",
                mr.to_str().unwrap(),
                "-o",
                nat_bin.to_str().unwrap(),
                "--native",
            ])
            .output()
            .unwrap();
        assert!(bld.status.success());
        let nat = Command::new(&nat_bin).output().unwrap();

        assert!(interp.status.success(), "interp failed on {}", ex);
        assert!(
            vm.status.success(),
            "vm failed on {}: {}",
            ex,
            String::from_utf8_lossy(&vm.stderr)
        );
        assert!(nat.status.success(), "native failed on {}", ex);
        assert_eq!(
            String::from_utf8_lossy(&vm.stdout),
            String::from_utf8_lossy(&interp.stdout),
            "VM vs Interpreter mismatch on {}",
            ex
        );
        assert_eq!(
            String::from_utf8_lossy(&nat.stdout),
            String::from_utf8_lossy(&interp.stdout),
            "Native vs Interpreter mismatch on {}",
            ex
        );
    }

    // Unsupported runtime-only program fails `--vm` with E0501
    let rag_vm = Command::new(mora_bin())
        .args(["run", repo_path("examples/mini_rag.mr").to_str().unwrap(), "--vm"])
        .output()
        .unwrap();
    assert!(!rag_vm.status.success());
    assert!(String::from_utf8_lossy(&rag_vm.stderr).contains("E0501"));
}

#[test]
fn p2_3_native_assert_and_fixed_width_bytes_match_interpreter() {
    let dir = TempDirGuard::new("p2_3_assert_bytes");
    let prog = dir.file("assert_bytes.mr");
    fs::write(
        &prog,
        r#"fn main() {
    let data = bytes.from_list([1, 0, 2, 0, 3, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0])
    assert(bytes.read_u16_le(data, 0) == 1, "little-endian u16")
    assert(bytes.read_u16_be(data, 0) == 256, "big-endian u16")
    assert(bytes.read_u32_le(data, 4) == 3, "little-endian u32")
    assert(bytes.read_u32_be(data, 4) == 50331648, "big-endian u32")
    assert(bytes.read_u64_le(data, 8) == 4, "little-endian u64")
    assert(bytes.read_u64_be(data, 8) == 288230376151711744, "big-endian u64")
    let encoded = bytes.write_u16_le(513)
    assert(bytes.read_u16_le(encoded, 0) == 513, "write/read u16")
    assert_eq(bytes.write_u32_be(513), bytes.from_list([0, 0, 2, 1]))
    assert_eq(bytes.write_u64_le(4), bytes.from_list([4, 0, 0, 0, 0, 0, 0, 0]))
    assert_eq(bytes.read_u8(data, 2), 2)
    assert_eq("mora", "mora")
    assert_eq(true, true)
    assert_eq(1.5, 1.5)
    assert_eq(f64(2.5), f64(2.5))
    assert_eq(ones(2, 2), ones(2, 2))
    assert_eq(zeros(3), zeros(3))
    assert_near(1.0001, 1.0, 0.001)
    print("native_path_ok")
}
"#,
    )
    .unwrap();

    let interp = Command::new(mora_bin()).arg("run").arg(&prog).output().unwrap();
    assert!(
        interp.status.success(),
        "interp failed: {}",
        String::from_utf8_lossy(&interp.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&interp.stdout), "native_path_ok\n");

    // bytes.from_list/to_list/get still need list/Option values the VM lacks (E0501);
    // the BytesOp subset without them runs on the VM (see bytes_vm program below).
    let vm = Command::new(mora_bin())
        .args(["run", prog.to_str().unwrap(), "--vm"])
        .output()
        .unwrap();
    assert!(!vm.status.success());
    assert!(String::from_utf8_lossy(&vm.stderr).contains("E0501"));

    let nat_bin = exe_file(&dir, "assert_bytes_bin");
    let bld = Command::new(mora_bin())
        .args([
            "build",
            prog.to_str().unwrap(),
            "-o",
            nat_bin.to_str().unwrap(),
            "--native",
        ])
        .output()
        .unwrap();
    assert!(
        bld.status.success(),
        "native build failed: {}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let nat = Command::new(&nat_bin).output().unwrap();
    assert!(
        nat.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&nat.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&nat.stdout),
        String::from_utf8_lossy(&interp.stdout),
        "Native vs Interpreter mismatch"
    );

    // Assert-only program (no BytesOp) must also match on the VM.
    let assert_prog = dir.file("assert_only.mr");
    fs::write(
        &assert_prog,
        r#"fn main() {
    assert(1 == 1, "satu sama dengan satu")
    assert_eq(42, 42)
    assert_eq("mora", "mora")
    assert_eq(f64(2.5), f64(2.5))
    assert_eq(ones(2, 2), ones(2, 2))
    assert_eq(zeros(3), zeros(3))
    assert_near(2.0001, 2.0, 0.001)
    print("assert_vm_ok")
}
"#,
    )
    .unwrap();
    let vm_ok = Command::new(mora_bin())
        .args(["run", assert_prog.to_str().unwrap(), "--vm"])
        .output()
        .unwrap();
    assert!(
        vm_ok.status.success(),
        "vm assert run failed: {}",
        String::from_utf8_lossy(&vm_ok.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&vm_ok.stdout), "assert_vm_ok\n");

    // BytesOp subset (no list/Option operands) runs on the VM with interpreter parity.
    let bytes_prog = dir.file("bytes_vm.mr");
    fs::write(
        &bytes_prog,
        r#"fn main() {
    let data = bytes.from_str("mora")
    assert(data.len() == 4)
    assert(data[0] == 109)
    assert(data[1] == 111)
    assert_eq(data.slice(1, 3).to_str(), "or")
    assert_eq((data + bytes.from_str("!")).to_str(), "mora!")
    assert_eq(data.concat(bytes.from_str("?")).to_str(), "mora?")
    assert_eq(bytes.from_str("hi").to_hex(), "6869")
    assert_eq(bytes.from_hex("6869").to_str(), "hi")
    assert_eq(bytes.from_str("hi").to_base64(), "aGk=")
    assert_eq(bytes.from_str("h").to_base64(), "aA==")
    assert_eq(bytes.from_str(">>>").to_base64url(), "Pj4-")
    assert_eq(bytes.from_base64("aGk=").to_str(), "hi")
    assert_eq(bytes.from_base64url("aGk").to_str(), "hi")
    assert_eq(bytes.alloc(3).len(), 3)
    assert_eq(bytes.read_u16_le(bytes.write_u16_le(513), 0), 513)
    assert_eq(bytes.read_u32_be(bytes.write_u32_be(513), 0), 513)
    assert_eq(bytes.read_u64_le(bytes.write_u64_le(4), 0), 4)
    assert_eq(bytes.read_u64_be(bytes.write_u64_be(-1), 0), -1)
    assert_eq(bytes.read_varint(bytes.write_varint(-12345), 0), -12345)
    assert_eq(bytes.read_varlong(bytes.write_varlong(9876543210), 0), 9876543210)
    assert_eq(data.slice(0, 2), bytes.from_str("mo"))
    print("bytes_vm_ok")
}
"#,
    )
    .unwrap();
    let bytes_interp = Command::new(mora_bin()).arg("run").arg(&bytes_prog).output().unwrap();
    assert!(
        bytes_interp.status.success(),
        "interp bytes_vm failed: {}",
        String::from_utf8_lossy(&bytes_interp.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&bytes_interp.stdout), "bytes_vm_ok\n");
    let bytes_vm = Command::new(mora_bin())
        .args(["run", bytes_prog.to_str().unwrap(), "--vm"])
        .output()
        .unwrap();
    assert!(
        bytes_vm.status.success(),
        "vm bytes_vm failed: {}",
        String::from_utf8_lossy(&bytes_vm.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&bytes_vm.stdout), "bytes_vm_ok\n");
    let bytes_nat_bin = exe_file(&dir, "bytes_vm_bin");
    let bytes_bld = Command::new(mora_bin())
        .args([
            "build",
            bytes_prog.to_str().unwrap(),
            "-o",
            bytes_nat_bin.to_str().unwrap(),
            "--native",
        ])
        .output()
        .unwrap();
    assert!(
        bytes_bld.status.success(),
        "native bytes_vm build failed: {}",
        String::from_utf8_lossy(&bytes_bld.stderr)
    );
    let bytes_nat = Command::new(&bytes_nat_bin).output().unwrap();
    assert!(
        bytes_nat.status.success(),
        "native bytes_vm run failed: {}",
        String::from_utf8_lossy(&bytes_nat.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&bytes_nat.stdout), "bytes_vm_ok\n");

    // A failing assert must exit nonzero with E0408 in native code.
    let fail_prog = dir.file("assert_fail.mr");
    fs::write(
        &fail_prog,
        r#"fn main() {
    assert(1 == 2, "boom gagal")
}
"#,
    )
    .unwrap();
    let fail_bin = exe_file(&dir, "assert_fail_bin");
    let bld = Command::new(mora_bin())
        .args([
            "build",
            fail_prog.to_str().unwrap(),
            "-o",
            fail_bin.to_str().unwrap(),
            "--native",
        ])
        .output()
        .unwrap();
    assert!(bld.status.success());
    let failed = Command::new(&fail_bin).output().unwrap();
    let stderr = String::from_utf8_lossy(&failed.stderr);
    assert!(!failed.status.success(), "expected failing assert to exit nonzero");
    assert!(stderr.contains("E0408"), "expected E0408, got: {}", stderr);
    assert!(stderr.contains("boom gagal"), "expected assert message, got: {}", stderr);

    // Unequal tensors must fail assert_eq with E0408 in native code.
    let tensor_fail_prog = dir.file("assert_tensor_fail.mr");
    fs::write(
        &tensor_fail_prog,
        r#"fn main() {
    assert_eq(ones(2, 2), zeros(2, 2))
}
"#,
    )
    .unwrap();
    let tensor_fail_bin = exe_file(&dir, "assert_tensor_fail_bin");
    let bld = Command::new(mora_bin())
        .args([
            "build",
            tensor_fail_prog.to_str().unwrap(),
            "-o",
            tensor_fail_bin.to_str().unwrap(),
            "--native",
        ])
        .output()
        .unwrap();
    assert!(bld.status.success());
    let failed = Command::new(&tensor_fail_bin).output().unwrap();
    let stderr = String::from_utf8_lossy(&failed.stderr);
    assert!(!failed.status.success(), "expected failing tensor assert_eq to exit nonzero");
    assert!(stderr.contains("E0408"), "expected E0408, got: {}", stderr);
    assert!(stderr.contains("assert_eq gagal untuk Tensor"), "expected tensor message, got: {}", stderr);
}

#[test]
fn p6_phase1_interpreter_only_rejected_with_e0501() {
    let dir = TempDirGuard::new("p6_e0501");
    let prog = dir.file("bad_native_phase1.mr");
    fs::write(
        &prog,
        r#"
fn main() {
    let _n = llm.ask("ping")
}
"#,
    )
    .unwrap();

    let out = Command::new(mora_bin())
        .arg("build")
        .arg(&prog)
        .arg("-o")
        .arg(dir.file("out_bin"))
        .arg("--native")
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("E0501"), "expected E0501, got: {}", stderr);
}

#[test]
fn p9_slim_mora_rt_bundle_build_and_run() {
    let dir = TempDirGuard::new("p9_mora_rt");
    let mr = dir.file("app.mr");
    let out_bin = exe_file(&dir, "app_bundled");

    fs::write(
        &mr,
        r#"
fn main() {
    let tag = env.get_or("MORA_RT_TEST_TAG", "mora-rt-ok")
    let x = ones(2, 4) * 3.0
    print("tag=" + tag + " sum=" + str(sum(x)))
}
"#,
    )
    .unwrap();

    // Standalone unbundled mora-rt reports stub notice and exits non-zero.
    let unbundled = Command::new(mora_rt_bin()).output().unwrap();
    assert!(!unbundled.status.success());
    assert!(String::from_utf8_lossy(&unbundled.stderr).contains("mora-rt:"));

    let bld = Command::new(mora_bin())
        .arg("build")
        .arg(&mr)
        .arg("-o")
        .arg(&out_bin)
        .arg("--runtime")
        .arg(mora_rt_bin())
        .output()
        .unwrap();
    assert!(
        bld.status.success(),
        "bundle build with mora-rt failed: {}",
        String::from_utf8_lossy(&bld.stderr)
    );

    let mora_size = fs::metadata(mora_bin()).unwrap().len();
    let rt_bundle_size = fs::metadata(&out_bin).unwrap().len();
    assert!(
        rt_bundle_size < mora_size,
        "expected mora-rt bundle ({} B) to be smaller than mora CLI binary ({} B)",
        rt_bundle_size,
        mora_size
    );

    let run_res = Command::new(&out_bin)
        .env("MORA_RT_TEST_TAG", "custom-tag")
        .output()
        .unwrap();
    assert!(
        run_res.status.success(),
        "bundled mora-rt app failed: {}",
        String::from_utf8_lossy(&run_res.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run_res.stdout).trim(),
        "tag=custom-tag sum=24"
    );

    // --slim rejects db.* usage statically at bundle time.
    let db_mr = dir.file("db_app.mr");
    let db_out = dir.file("db_slim_app");
    fs::write(
        &db_mr,
        "fn main() {\n    print(db.exec(\":memory:\", \"CREATE TABLE t (x INT)\"))\n}\n",
    )
    .unwrap();
    let bad_slim = Command::new(mora_bin())
        .arg("build")
        .arg(&db_mr)
        .arg("-o")
        .arg(&db_out)
        .arg("--slim")
        .output()
        .unwrap();
    assert!(!bad_slim.status.success());
    let err_slim = String::from_utf8_lossy(&bad_slim.stderr);
    assert!(
        err_slim.contains("db.*") || err_slim.contains("SQLite"),
        "unexpected stderr: {}",
        err_slim
    );
}

#[test]
fn p12_native_tahap0_2a_str_list_for_in_and_schema() {
    let dir = TempDirGuard::new("tahap0_2a_native");
    let script = dir.file("mini_compiler_subset.mr");
    let native_bin = exe_file(&dir, "mini_compiler_subset_bin");

    let code = r#"
schema Program {
    tokens: list[Token]
    meta: Meta
}

schema Meta {
    name: str
    count: i64
}

schema Token {
    kind: str
    lexeme: str
    line: i64
}

fn tokenize_line(line_no: i64, raw: str) -> list[Token] {
    let cleaned: str = str.trim(raw)
    if cleaned == "" || str.starts_with(cleaned, "//") {
        return []
    }
    let words: list[str] = str.split(cleaned, " ")
    var out: list[Token] = []
    for w in words {
        if w == "" {
            continue
        }
        var kind: str = "IDENT"
        if w == "fn" || w == "let" || w == "return" {
            kind = "KW"
        }
        out.push(Token { kind: kind, lexeme: w, line: line_no })
    }
    return out
}

fn main() {
    let sample: str = "  fn main  let  x  \n// skip\nreturn x"
    let lines: list[str] = str.split(sample, "\n")
    var prog: Program = Program { tokens: [], meta: Meta { name: "demo", count: 0 } }
    var line_idx: i64 = 1
    for ln in lines {
        let toks: list[Token] = tokenize_line(line_idx, ln)
        for t in toks {
            prog.tokens.push(t)
        }
        line_idx = line_idx + 1
    }
    prog.meta.count = len(prog.tokens)
    prog.tokens[0].lexeme = str.upper(prog.tokens[0].lexeme)

    // CoW snapshot isolation (list, nested list, schema.list, for-in mutation)
    var xs: list[str] = ["a", "b"]
    let snap: list[str] = xs
    xs.push("c")
    xs[0] = "z"
    assert_eq_check(snap, ["a", "b"])
    assert_eq_check(xs, ["z", "b", "c"])
    let appended: list[str] = append(xs, "d")
    assert_eq_check(xs, ["z", "b", "c"])
    assert_eq_check(appended, ["z", "b", "c", "d"])

    var iter_src: list[i64] = [1, 2, 3]
    var sum_iter: i64 = 0
    for item in iter_src {
        if item == 1 {
            iter_src.push(99)
        }
        if item == 2 {
            continue
        }
        if item == 99 {
            break
        }
        sum_iter = sum_iter + item
    }
    print("ITER_SUM=" + str(sum_iter) + " SRC=" + str(iter_src))

    var nested: list[list[i64]] = [[1, 2]]
    let nsnap: list[list[i64]] = nested
    nested[0].push(3)
    nested[0][0] = 77
    print("NSNAP=" + str(nsnap) + " NESTED=" + str(nested))

    let bsnap: Program = prog
    prog.tokens.push(Token { kind: "EOF", lexeme: "", line: 4 })
    print("BSNAP_LEN=" + str(bsnap.tokens.len()) + " PROG_LEN=" + str(prog.tokens.len()))

    // All 12 str.* primitives + UTF-8 + int/str conversions
    let joined: str = str.join(["Alpha", "Beta", "Gamma"], "::")
    let sub: str = str.slice(joined, 0, 11)
    let rep: str = str.replace(sub, "::", "-")
    let rep_empty: str = str.replace("ab", "", ".")
    let split_empty: list[str] = str.split("xy", "")
    let b0: i64 = str.byte_at("AZ", 0)
    let fb: str = str.from_byte(34) + str.from_byte(b0) + str.from_byte(34)
    print(
        str.lower(rep) +
            "|" +
            str(str.contains(joined, "Beta")) +
            "|" +
            str(str.starts_with(joined, "Alpha")) +
            "|" +
            str(str.ends_with(joined, "Gamma")) +
            "|" +
            rep_empty +
            "|" +
            str(split_empty) +
            "|" +
            fb +
            "|" +
            str(int(" 42 ")) +
            "|" +
            str(len("halo"))
    )

    // Tensor shape iteration & list[i64] conversion
    let mat = zeros(2, 3)
    var shape_sum: i64 = 0
    for d in mat.shape {
        shape_sum = shape_sum + d
    }
    let shape_list: list[i64] = mat.shape
    print("SHAPE=" + str(shape_sum) + " LIST=" + str(shape_list) + " EQ=" + str(str(shape_list) == "[2, 3]"))
    print(prog)
}

fn assert_eq_check(a: list[str], b: list[str]) {
    if str(a) != str(b) {
        print("MISMATCH: " + str(a) + " vs " + str(b))
    }
}
"#;
    fs::write(&script, code).expect("write mini compiler subset script");

    let interp_out = Command::new(mora_bin())
        .arg("run")
        .arg(&script)
        .output()
        .expect("run interpreter");
    assert!(
        interp_out.status.success(),
        "interpreter failed: {}",
        String::from_utf8_lossy(&interp_out.stderr)
    );

    let bld_out = Command::new(mora_bin())
        .arg("build")
        .arg(&script)
        .arg("-o")
        .arg(&native_bin)
        .arg("--native")
        .output()
        .expect("build native");
    assert!(
        bld_out.status.success(),
        "native build failed: {}",
        String::from_utf8_lossy(&bld_out.stderr)
    );

    let nat_out = Command::new(&native_bin)
        .output()
        .expect("run native binary");
    assert!(
        nat_out.status.success(),
        "native execution failed: {}",
        String::from_utf8_lossy(&nat_out.stderr)
    );

    assert_eq!(
        String::from_utf8_lossy(&nat_out.stdout),
        String::from_utf8_lossy(&interp_out.stdout),
        "native output differed from interpreter"
    );
    let out_txt = String::from_utf8_lossy(&nat_out.stdout);
    assert!(!out_txt.contains("MISMATCH:"), "stdout={}", out_txt);
    assert!(out_txt.contains("ITER_SUM=4 SRC=[1, 2, 3, 99]"));
    assert!(out_txt.contains("NSNAP=[[1, 2]] NESTED=[[77, 2, 3]]"));
    assert!(out_txt.contains("BSNAP_LEN=6 PROG_LEN=7"));
    assert!(out_txt.contains("alpha-beta|true|true|true|.a.b.|[\"x\", \"y\"]|\"A\"|42|4"));
    assert!(out_txt.contains("SHAPE=5 LIST=[2, 3] EQ=true"));
    assert!(out_txt.contains("Program { meta: Meta { count: 6, name: \"demo\" }, tokens: [Token { kind: \"KW\", lexeme: \"FN\", line: 1 }"));

    // Verify interpreter-only llm.* still emits E0501 under --native
    let e0501_llm = dir.file("e0501_llm.mr");
    fs::write(&e0501_llm, "fn main() {\n    print(llm.ask(\"ping\"))\n}\n").unwrap();
    let e0501_out = Command::new(mora_bin())
        .arg("build")
        .arg(&e0501_llm)
        .arg("-o")
        .arg(dir.file("e0501_llm_bin"))
        .arg("--native")
        .output()
        .unwrap();
    assert!(!e0501_out.status.success());
    assert!(String::from_utf8_lossy(&e0501_out.stderr).contains("E0501"));
}

#[test]
fn p13_native_tahap0_2b_map_fs_os_proc_io() {
    use std::io::Write as _;
    use std::process::Stdio;

    let dir = TempDirGuard::new("tahap0_2b_native");
    let script = dir.file("sys_parity.mr");
    let native_bin = exe_file(&dir, "sys_parity_bin");

    #[cfg(windows)]
    let proc_block = {
        let ok_ps1 = dir.file("proc_ok.ps1");
        let fail_ps1 = dir.file("proc_fail.ps1");
        fs::write(
            &ok_ps1,
            "[Console]::Out.Write(('out:{0}:{1}' -f $args[0], $env:MORA_ENV_VAL))\n[Console]::Error.Write(('err:{0}' -f $env:MORA_ENV_VAL))\n",
        )
        .unwrap();
        fs::write(
            &fail_ps1,
            "[Console]::Out.WriteLine('fail-out')\n[Console]::Error.WriteLine('fail-err')\nexit 7\n",
        )
        .unwrap();
        let ok_p = ok_ps1.to_string_lossy().replace('\\', "/");
        let fail_p = fail_ps1.to_string_lossy().replace('\\', "/");
        format!(
            "    let p_ok: ProcResult = proc.run(\"powershell\", [\"-NoProfile\", \"-ExecutionPolicy\", \"Bypass\", \"-File\", \"{}\", \"argX\"], {{ \"MORA_ENV_VAL\": \"mora123\" }})\n    let p_same: ProcResult = proc.run(\"powershell\", [\"-NoProfile\", \"-ExecutionPolicy\", \"Bypass\", \"-File\", \"{}\", \"argX\"], {{ \"MORA_ENV_VAL\": \"mora123\" }})\n    let p_fail: ProcResult = proc.run(\"powershell\", [\"-NoProfile\", \"-ExecutionPolicy\", \"Bypass\", \"-File\", \"{}\"], {{}})\n",
            ok_p, ok_p, fail_p
        )
    };
    #[cfg(not(windows))]
    let proc_block = r#"    let p_ok: ProcResult = proc.run("/bin/sh", ["-c", "printf 'out:%s:%s' \"$1\" \"$MORA_ENV_VAL\"; printf 'err:%s' \"$MORA_ENV_VAL\" >&2", "sh", "argX"], { "MORA_ENV_VAL": "mora123" })
    let p_same: ProcResult = proc.run("/bin/sh", ["-c", "printf 'out:%s:%s' \"$1\" \"$MORA_ENV_VAL\"; printf 'err:%s' \"$MORA_ENV_VAL\" >&2", "sh", "argX"], { "MORA_ENV_VAL": "mora123" })
    let p_fail: ProcResult = proc.run("/bin/sh", ["-c", "echo fail-out; echo fail-err >&2; exit 7"], {})
"#.to_string();

    let code = format!(r#"
schema Entry {{
    tag: str
    count: i64
}}

fn run_all() {{
    let args: list[str] = os.args()
    let work: str = args[0]
    let line1: str = io.read_line()
    let line2: str = io.read_line()
    print("ARGS=" + str(args.len()) + "|" + args[1] + "|" + args[2])
    print("STDIN=" + line1 + "|" + line2)
    io.eprint("ERR_MSG:" + line1)
    io.eprint(123)

    // 1. Maps: str/i64/bool keys, duplicate keys, empty {{}}, CoW isolation, nested schema/list mutation
    var scores: map[str, i64] = {{ "beta": 20, "alpha": 10, "alpha": 15 }}
    let snap_scores: map[str, i64] = scores
    scores["gamma"] = 30
    scores["beta"] = 25
    let rem_hit: bool = scores.remove("alpha")
    let rem_miss: bool = scores.remove("none")
    print("SCORES=" + str(scores) + " SNAP=" + str(snap_scores))
    print("MAP_OPS=" + str(scores.len()) + "|" + str(len(scores)) + "|" + str(scores.has("beta")) + "|" + str(scores.has("alpha")) + "|" + str(scores.get("beta", -1)) + "|" + str(scores.get("missing", -1)) + "|" + str(rem_hit) + "|" + str(rem_miss))
    print("KEYS=" + str(scores.keys()) + " VALS=" + str(scores.values()))

    let empty_m: map[str, i64] = {{}}
    print("EMPTY_EQ=" + str(str(empty_m) == "{{}}") + "|" + str(empty_m.len() == 0) + "|" + str(str(scores) == str(snap_scores)) + "|" + str(str(scores) != str(snap_scores)))

    let imap: map[i64, str] = {{ 10: "ten", -2: "neg", 0: "zero" }}
    print("IMAP=" + str(imap) + " K=" + str(imap.keys()) + " V=" + str(imap[-2]))

    var bmap: map[bool, list[i64]] = {{ true: [1, 2], false: [9] }}
    let bsnap: map[bool, list[i64]] = bmap
    bmap[true].push(3)
    var vals_view: list[list[i64]] = bmap.values()
    vals_view[0].push(99)
    print("BMAP=" + str(bmap) + " BSNAP=" + str(bsnap) + " VALVIEW=" + str(vals_view))

    var smap: map[str, Entry] = {{ "k": Entry {{ tag: "init", count: 1 }} }}
    let ssnap: map[str, Entry] = smap
    smap["k"].count = 42
    print("SMAP=" + str(smap) + " SSNAP=" + str(ssnap))

    // 2. Filesystem operations
    let nested_dir: str = work + "/sub/inner"
    fs.mkdir(nested_dir)
    let file_b: str = nested_dir + "/b.txt"
    let file_a: str = nested_dir + "/a.txt"
    fs.write(file_a, "hello-a")
    fs.write(file_b, "hello-b\nline2")
    fs.write(work + "/sub/auto_dir/c.txt", "nested-auto")
    let dir_entries: list[str] = fs.list_dir(nested_dir)
    print("FS_EXISTS=" + str(fs.exists(file_a)) + "|" + str(fs.is_dir(nested_dir)) + "|" + str(fs.is_dir(file_a)) + "|" + str(fs.exists(work + "/nope")))
    print("FS_LIST=" + str(dir_entries) + " READ=" + fs.read(file_b))
    fs.remove(file_a)
    print("FS_AFTER_RM_FILE=" + str(fs.exists(file_a)) + "|" + str(fs.list_dir(nested_dir)))
    fs.remove(work + "/sub")
    print("FS_AFTER_RM_DIR=" + str(fs.exists(work + "/sub")))

    // 3. Process execution
{proc_block}    print("PROC_OK=" + str(p_ok) + "|" + str(p_ok.status) + "|" + p_ok.stdout + "|" + p_ok.stderr)
    print("PROC_FAIL=" + str(p_fail.status) + "|" + str.trim(p_fail.stdout) + "|" + str.trim(p_fail.stderr))
    print("PROC_EQ=" + str(str(p_ok) == str(p_same)) + "|" + str(p_ok.status != p_fail.status))
}}

fn main() {{
    run_all()
}}
"#, proc_block = proc_block);
    fs::write(&script, code).unwrap();

    let interp_work = dir.file("work_interp");
    let native_work = dir.file("work_native");
    fs::create_dir_all(&interp_work).unwrap();
    fs::create_dir_all(&native_work).unwrap();

    let stdin_payload = b"hello stdin\r\nsecond line\n";

    let mut interp_cmd = Command::new(mora_bin())
        .arg("run")
        .arg(&script)
        .arg("--")
        .arg(&interp_work)
        .arg("argA")
        .arg("argB")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn interpreter");
    interp_cmd
        .stdin
        .as_mut()
        .unwrap()
        .write_all(stdin_payload)
        .unwrap();
    let interp_out = interp_cmd.wait_with_output().expect("wait interpreter");
    assert!(
        interp_out.status.success(),
        "interpreter failed: {}",
        String::from_utf8_lossy(&interp_out.stderr)
    );

    let bld_out = Command::new(mora_bin())
        .arg("build")
        .arg(&script)
        .arg("-o")
        .arg(&native_bin)
        .arg("--native")
        .output()
        .expect("build native");
    assert!(
        bld_out.status.success(),
        "native build failed: {}",
        String::from_utf8_lossy(&bld_out.stderr)
    );

    let mut nat_cmd = Command::new(&native_bin)
        .arg(&native_work)
        .arg("argA")
        .arg("argB")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn native");
    nat_cmd
        .stdin
        .as_mut()
        .unwrap()
        .write_all(stdin_payload)
        .unwrap();
    let nat_out = nat_cmd.wait_with_output().expect("wait native");
    assert!(
        nat_out.status.success(),
        "native failed: {}",
        String::from_utf8_lossy(&nat_out.stderr)
    );

    let interp_stdout = String::from_utf8_lossy(&interp_out.stdout);
    let nat_stdout = String::from_utf8_lossy(&nat_out.stdout);
    assert_eq!(nat_stdout, interp_stdout, "stdout mismatch");
    assert_eq!(
        String::from_utf8_lossy(&nat_out.stderr),
        String::from_utf8_lossy(&interp_out.stderr),
        "stderr mismatch"
    );
    assert!(nat_stdout.contains("ARGS=3|argA|argB"));
    assert!(nat_stdout.contains("STDIN=hello stdin|second line"));
    assert!(nat_stdout.contains("SCORES={\"beta\": 25, \"gamma\": 30} SNAP={\"alpha\": 15, \"beta\": 20}"));
    assert!(nat_stdout.contains("EMPTY_EQ=true|true|false|true"));
    assert!(nat_stdout.contains("BMAP={false: [9], true: [1, 2, 3]} BSNAP={false: [9], true: [1, 2]}"));
    assert!(nat_stdout.contains("PROC_OK=ProcResult(status=0)|0|out:argX:mora123|err:mora123"));
    assert!(nat_stdout.contains("PROC_FAIL=7|fail-out|fail-err"));
    assert!(nat_stdout.contains("PROC_EQ=true|true"));

    // 4. os.exit(42) flushes stdout/stderr and returns exact code
    let exit_mr = dir.file("exit_code.mr");
    let exit_bin = exe_file(&dir, "exit_code_bin");
    fs::write(
        &exit_mr,
        "fn main() {\n    print(\"before_exit\")\n    io.eprint(\"err_before_exit\")\n    os.exit(42)\n    print(\"after_exit\")\n}\n",
    )
    .unwrap();
    let bld_exit = Command::new(mora_bin())
        .arg("build")
        .arg(&exit_mr)
        .arg("-o")
        .arg(&exit_bin)
        .arg("--native")
        .output()
        .unwrap();
    assert!(bld_exit.status.success(), "{}", String::from_utf8_lossy(&bld_exit.stderr));
    let run_exit = Command::new(&exit_bin).output().unwrap();
    assert_eq!(run_exit.status.code(), Some(42));
    assert_eq!(String::from_utf8_lossy(&run_exit.stdout), "before_exit\n");
    assert_eq!(String::from_utf8_lossy(&run_exit.stderr), "err_before_exit\n");

    // 5. proc.run on nonexistent binary fails at runtime with E0401
    let bad_proc_mr = dir.file("bad_proc.mr");
    let bad_proc_bin = exe_file(&dir, "bad_proc_bin");
    fs::write(
        &bad_proc_mr,
        "fn main() {\n    let r = proc.run(\"__mora_nonexistent_cmd_xyz__\", [])\n    print(r.status)\n}\n",
    )
    .unwrap();
    let bld_bad_proc = Command::new(mora_bin())
        .arg("build")
        .arg(&bad_proc_mr)
        .arg("-o")
        .arg(&bad_proc_bin)
        .arg("--native")
        .output()
        .unwrap();
    assert!(bld_bad_proc.status.success());
    let run_bad_proc = Command::new(&bad_proc_bin).output().unwrap();
    assert!(!run_bad_proc.status.success());
    assert!(String::from_utf8_lossy(&run_bad_proc.stderr).contains("E0401"));

    // 6. Missing map key indexing fails at runtime with E0401
    let bad_key_mr = dir.file("bad_key.mr");
    let bad_key_bin = dir.file("bad_key_bin");
    fs::write(
        &bad_key_mr,
        "fn main() {\n    let m: map[str, i64] = { \"a\": 1 }\n    print(m[\"missing\"])\n}\n",
    )
    .unwrap();
    let bld_bad_key = Command::new(mora_bin())
        .arg("build")
        .arg(&bad_key_mr)
        .arg("-o")
        .arg(&bad_key_bin)
        .arg("--native")
        .output()
        .unwrap();
    assert!(bld_bad_key.status.success());
    let run_bad_key = Command::new(&bad_key_bin).output().unwrap();
    assert!(!run_bad_key.status.success());
    assert!(String::from_utf8_lossy(&run_bad_key.stderr).contains("E0401"));

    // 7. try/catch still fails --native with E0501, and fs.read fails --vm with E0501
    let try_mr = dir.file("e0501_try.mr");
    fs::write(
        &try_mr,
        "fn main() {\n    try {\n        print(1)\n    } catch e {\n        print(e.message)\n    }\n}\n",
    )
    .unwrap();
    let nat_try = Command::new(mora_bin())
        .arg("build")
        .arg(&try_mr)
        .arg("-o")
        .arg(dir.file("e0501_try_bin"))
        .arg("--native")
        .output()
        .unwrap();
    assert!(!nat_try.status.success());
    assert!(String::from_utf8_lossy(&nat_try.stderr).contains("E0501"));

    let vm_fs_mr = dir.file("e0501_vm_fs.mr");
    fs::write(
        &vm_fs_mr,
        "fn main() {\n    print(fs.exists(\".\"))\n}\n",
    )
    .unwrap();
    let vm_fs = Command::new(mora_bin())
        .arg("run")
        .arg("--vm")
        .arg(&vm_fs_mr)
        .output()
        .unwrap();
    assert!(!vm_fs.status.success());
    assert!(String::from_utf8_lossy(&vm_fs.stderr).contains("E0501"));
}

#[test]
fn p14_v2_binary_ast_bundle_no_plaintext_and_parity() {
    let dir = TempDirGuard::new("p14_v2_bundle");
    let lib_mr = dir.file("lib_secret.mr");
    let app_mr = dir.file("app.mr");
    let out_bin = exe_file(&dir, "app_v2_bin");
    let sentinel = "MORA_V2_PROMPT_SENTINEL_77412";

    fs::write(
        &lib_mr,
        "schema Note {\n    tag: str\n}\n\nfn helper_fmt(prefix: str, val: str) -> str {\n    return prefix + \":\" + val\n}\n",
    )
    .unwrap();
    fs::write(
        &app_mr,
        format!(
            "import \"./lib_secret.mr\"\n\nfn main() {{\n    let args = os.args()\n    let note = Note {{ tag: \"{}\" }}\n    print(helper_fmt(\"secret\", note.tag))\n    if args.len() > 0 && args[0] == \"boom\" {{\n        let m: map[str, i64] = {{ \"a\": 1 }}\n        print(m[\"missing\"])\n    }}\n}}\n",
            sentinel
        ),
    )
    .unwrap();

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

    let bld_out = Command::new(mora_bin())
        .arg("build")
        .arg(&app_mr)
        .arg("-o")
        .arg(&out_bin)
        .output()
        .unwrap();
    assert!(
        bld_out.status.success(),
        "mora build failed: {}",
        String::from_utf8_lossy(&bld_out.stderr)
    );

    let bin_bytes = fs::read(&out_bin).unwrap();
    assert!(
        bin_bytes.ends_with(b"MORA_BUNDLE_V02!"),
        "expected MORA_BUNDLE_V02! trailer"
    );
    assert!(
        !bin_bytes
            .windows(b"fn helper_fmt".len())
            .any(|w| w == b"fn helper_fmt"),
        "compiled bundle must not contain plaintext source function"
    );
    assert!(
        !bin_bytes
            .windows(sentinel.len())
            .any(|w| w == sentinel.as_bytes()),
        "compiled bundle must not contain plaintext secret sentinel"
    );

    let bin_run = Command::new(&out_bin).output().unwrap();
    assert!(
        bin_run.status.success(),
        "v2 bundled executable failed: {}",
        String::from_utf8_lossy(&bin_run.stderr)
    );
    assert_eq!(bin_run.stdout, run_out.stdout);

    // Check `--trace` + error reporting with segments (`app.mr:line:col`) on missing map key
    let err_run = Command::new(&out_bin)
        .arg("--json")
        .arg("--")
        .arg("boom")
        .output()
        .unwrap();
    assert!(!err_run.status.success());
    let err_txt = String::from_utf8_lossy(&err_run.stderr);
    assert!(
        err_txt.contains("E0401") && err_txt.contains("app.mr"),
        "expected JSON diagnostic with E0401 & app.mr location, got: {}",
        err_txt
    );
}

#[test]
fn p17_hybrid_native_offload_agent_plus_tensor_kernels() {
    let dir = TempDirGuard::new("p17_hybrid_offload");
    let app_mr = dir.file("agent_hybrid.mr");
    let native_bin = exe_file(&dir, "agent_native_fail");
    let hybrid_bin = exe_file(&dir, "agent_hybrid_bin");

    fs::write(
        &app_mr,
        r#"
schema DbRow {
    id: i64
    tag: str
}

fn act_scale(x: f32[B, D]) -> f32[B, D] {
    return relu(x) * 0.5
}

fn mlp_block(x: f32[B, D], w1: f32[D, D * 4], w2: f32[D * 4, D]) -> f32[B, D] {
    let h = act_scale(x @ w1)
    return h @ w2
}

fn score_sum(x: f32[B, D]) -> f32 {
    return sum(x)
}

fn agent_task(n: i64) -> str {
    return "task=" + str(n)
}

fn main() {
    let dbp = ":memory:"
    let _ddl = db.exec(dbp, "CREATE TABLE items (id INTEGER PRIMARY KEY, tag TEXT NOT NULL); INSERT INTO items (id, tag) VALUES (7, 'hybrid');")
    let rows = db.query(dbp, "SELECT id, tag FROM items ORDER BY id", DbRow)
    let x = ones(2, 4)
    let w1 = ones(4, 16)
    let w2 = ones(16, 4)
    let y1 = mlp_block(x, w1, w2)
    let y2 = mlp_block(y1, w1, w2)
    let total = score_sum(y2)
    try {
        let j = json.parse("invalid_json", DbRow)
        print(j.tag)
    } catch e {
        print("caught=" + e.kind)
    }
    let handle = spawn agent_task(rows[0].id)
    print(rows[0].tag)
    print(y2.shape)
    print(total)
    print(join(handle))
}
"#,
    )
    .unwrap();

    // 1. `--native` still rejects agent features (db.*, try/catch, spawn/join) with E0501
    let nat_out = Command::new(mora_bin())
        .args(["build", "--native", "-o"])
        .arg(&native_bin)
        .arg(&app_mr)
        .output()
        .unwrap();
    assert!(!nat_out.status.success());
    assert!(
        String::from_utf8_lossy(&nat_out.stderr).contains("E0501"),
        "expected E0501 on --native, got: {}",
        String::from_utf8_lossy(&nat_out.stderr)
    );

    // 2. Baseline interpreter `mora run`
    let interp_out = Command::new(mora_bin())
        .arg("run")
        .arg(&app_mr)
        .output()
        .unwrap();
    assert!(
        interp_out.status.success(),
        "baseline mora run failed: {}",
        String::from_utf8_lossy(&interp_out.stderr)
    );

    // 3. `mora run --hybrid` with MORA_HYBRID_TRACE=1
    let run_hybrid = Command::new(mora_bin())
        .args(["run", "--hybrid"])
        .arg(&app_mr)
        .env("MORA_HYBRID_TRACE", "1")
        .output()
        .unwrap();
    assert!(
        run_hybrid.status.success(),
        "mora run --hybrid failed: {}",
        String::from_utf8_lossy(&run_hybrid.stderr)
    );
    assert_eq!(run_hybrid.stdout, interp_out.stdout);
    let run_hyb_err = String::from_utf8_lossy(&run_hybrid.stderr);
    assert!(
        run_hyb_err.contains("[mora-hybrid] offload mlp_block -> native"),
        "expected mlp_block offload trace in stderr, got:\n{}",
        run_hyb_err
    );
    assert!(
        run_hyb_err.contains("[mora-hybrid] offload score_sum -> native"),
        "expected score_sum offload trace in stderr, got:\n{}",
        run_hyb_err
    );

    // 4. `mora build --hybrid` -> V3 bundle with embedded native worker
    let bld_hybrid = Command::new(mora_bin())
        .args(["build", "--hybrid", "-o"])
        .arg(&hybrid_bin)
        .arg(&app_mr)
        .output()
        .unwrap();
    assert!(
        bld_hybrid.status.success(),
        "mora build --hybrid failed: {}",
        String::from_utf8_lossy(&bld_hybrid.stderr)
    );
    let bld_stdout = String::from_utf8_lossy(&bld_hybrid.stdout);
    assert!(
        bld_stdout.contains("Built hybrid bundle"),
        "expected Built hybrid bundle message, got: {}",
        bld_stdout
    );
    let bytes = fs::read(&hybrid_bin).unwrap();
    assert!(bytes.ends_with(b"MORA_BUNDLE_V02!"));

    let bin_on = Command::new(&hybrid_bin)
        .env("MORA_HYBRID_TRACE", "1")
        .output()
        .unwrap();
    assert!(
        bin_on.status.success(),
        "hybrid bundle failed: {}",
        String::from_utf8_lossy(&bin_on.stderr)
    );
    assert_eq!(bin_on.stdout, interp_out.stdout);
    let bin_on_err = String::from_utf8_lossy(&bin_on.stderr);
    assert!(bin_on_err.contains("[mora-hybrid] offload mlp_block -> native"));
    assert!(bin_on_err.contains("[mora-hybrid] offload score_sum -> native"));

    // 5. Runtime opt-out via MORA_HYBRID=0 falls back cleanly to interpreter
    let bin_off = Command::new(&hybrid_bin)
        .env("MORA_HYBRID", "0")
        .env("MORA_HYBRID_TRACE", "1")
        .output()
        .unwrap();
    assert!(bin_off.status.success());
    assert_eq!(bin_off.stdout, interp_out.stdout);
    assert!(
        !String::from_utf8_lossy(&bin_off.stderr).contains("[mora-hybrid] offload"),
        "MORA_HYBRID=0 must bypass offload"
    );
}

#[test]
fn p19_native_enums_option_result_match_and_try_op() {
    let dir = TempDirGuard::new("p19_native_sum_try");
    let app_mr = dir.file("compiler_ast.mr");
    let try_catch_mr = dir.file("try_catch_q.mr");
    let cycle_mr = dir.file("cycle_enum.mr");
    let bundle_bin = exe_file(&dir, "compiler_ast_v2");
    let hybrid_bin = exe_file(&dir, "compiler_ast_hybrid");
    let native_bin = exe_file(&dir, "compiler_ast_native");

    let app_src = r#"enum Expr {
    Num(i64)
    Add(list[Expr])
    Named(str, i64)
    Unit
}

enum Payload {
    TensorBox(f32[2, 2])
    Empty
}

schema AstNode {
    label: str
    expr: Option[Expr]
    status: Result[i64, str]
}

fn scale_t(x: f32[2, 2]) -> f32[2, 2] {
    return relu(x) * 2.0
}

fn make_tensor_opt(flag: bool) -> Option[f32[2, 2]] {
    if flag {
        let t = ones(2, 2)
        return Some(t * 3.0)
    }
    return None
}

fn make_tensor_payload(flag: bool) -> Payload {
    if flag {
        let t = ones(2, 2)
        return Payload::TensorBox(t * 2.0)
    }
    return Payload::Empty
}

fn eval_expr(e: Expr) -> i64 {
    return match e {
        Expr::Num(n) => n
        Expr::Add(kids) => {
            var total: i64 = 0
            for k in kids {
                total = total + eval_expr(k)
            }
            return total
        }
        Expr::Named(_, v) => v * 10
        Expr::Unit => 0
    }
}

fn get_opt(flag: bool, val: i64) -> Option[i64] {
    if flag {
        return Some(val)
    }
    return None
}

fn side_opt(tag: str) -> Option[i64] {
    print("SIDE:" + tag)
    return Some(5)
}

fn add_opts(a_ok: bool, b_ok: bool) -> Option[i64] {
    let x = get_opt(a_ok, 10)?
    let y = side_opt("opt")?
    let z = get_opt(b_ok, 20)?
    return Some(x + y + z)
}

fn div_res(a: i64, b: i64) -> Result[i64, str] {
    if b == 0 {
        return Err("div0")
    }
    return Ok(a / b)
}

fn side_res(tag: str) -> Result[i64, str] {
    print("SIDE:" + tag)
    return Ok(1)
}

fn chain_res(a: i64, b: i64) -> Result[i64, str] {
    let x = div_res(a, b)?
    let y = side_res("res")?
    return Ok(x + y)
}

fn loop_try(n: i64) -> Result[i64, str] {
    var acc: i64 = 0
    for i in 0..n {
        let v = div_res(10, i + 1)?
        acc = acc + v
        if i == 2 {
            let _ = div_res(1, 0)?
        }
    }
    return Ok(acc)
}

fn classify_int(x: i64) -> str {
    return match x {
        -1 => "neg1"
        0 => "zero"
        _ => "other"
    }
}

fn classify_str(s: str) -> i64 {
    return match s {
        "ok" => 1
        "err" => 2
        _ => 9
    }
}

fn diverge_first_arm(opt: Option[i64]) -> i64 {
    let v = match opt {
        None => {
            return -99
        }
        Some(n) => n + 1
    }
    return v
}

fn main() {
    let tree = Expr::Add([Expr::Num(3), Expr::Named("k", 4), Expr::Add([Expr::Num(5), Expr::Unit])])
    print("EVAL=" + str(eval_expr(tree)))
    print(Expr::Named("tok", 7))
    print(Expr::Unit)

    let node = AstNode { label: "n0", expr: Some(Expr::Num(42)), status: Ok(7) }
    print(node)

    let o_none: Option[i64] = None
    let o_some: Option[i64] = Some(12)
    print(o_none)
    print(o_some)
    print(Some("hi"))
    print(o_none == None)
    print(None == o_none)
    print(o_some == Some(12))
    print(o_some != Some(13))
    print(o_some.is_some())
    print(o_none.is_none())
    print(o_none.unwrap_or(99))
    print(o_some.unwrap_or(99))

    let r_ok: Result[str, str] = Ok("good")
    let r_err: Result[str, str] = Err("bad")
    print(r_ok)
    print(r_err)
    print(Ok("good") == r_ok)
    print(r_err == Err("bad"))
    print(r_ok.is_ok())
    print(r_err.is_err())
    print(r_err.unwrap_or("fb"))
    print(r_ok.ok())
    print(r_ok.err())
    print(r_err.ok())
    print(r_err.err())

    var xs: list[i64] = [1, 2]
    let opt_xs: Option[list[i64]] = Some(xs)
    xs.push(3)
    print("COW_OPT=" + str(opt_xs) + " XS=" + str(xs))

    let t_opt = make_tensor_opt(true)
    match t_opt {
        Some(t) => {
            print("TOPT=" + str(sum(scale_t(t))))
        }
        None => {
            print("TOPT=none")
        }
    }
    let p_t = make_tensor_payload(true)
    match p_t {
        Payload::TensorBox(t) => {
            print("TBOX=" + str(sum(t)))
        }
        Payload::Empty => {
            print("TBOX=empty")
        }
    }

    print(add_opts(true, true))
    print(add_opts(false, true))
    print(add_opts(true, false))
    print(chain_res(20, 4))
    print(chain_res(20, 0))
    print(loop_try(2))
    print(loop_try(5))
    print(classify_int(-1) + ":" + classify_int(0) + ":" + classify_int(5))
    print(str(classify_str("ok")) + ":" + str(classify_str("other")))
    print(diverge_first_arm(None))
    print(diverge_first_arm(Some(10)))
    let b_str = match true {
        true => "T"
        false => "F"
    }
    print(b_str)
}
"#;
    fs::write(&app_mr, app_src).unwrap();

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

    // 2. Interpreter `mora run`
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
    let interp_stdout = String::from_utf8_lossy(&run_out.stdout).to_string();
    assert!(interp_stdout.contains("EVAL=48\n"), "stdout:\n{}", interp_stdout);
    assert!(
        interp_stdout.contains("COW_OPT=Some([1, 2]) XS=[1, 2, 3]\n"),
        "stdout:\n{}",
        interp_stdout
    );
    assert!(interp_stdout.contains("TOPT=24\n"), "stdout:\n{}", interp_stdout);
    assert!(interp_stdout.contains("TBOX=8\n"), "stdout:\n{}", interp_stdout);
    assert!(
        interp_stdout.contains("Err(\"div0\")\n"),
        "stdout:\n{}",
        interp_stdout
    );

    // 3. V2 bundle `mora build`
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
    assert_eq!(String::from_utf8_lossy(&run_v2.stdout), interp_stdout);

    // 4. Hybrid bundle `mora build --hybrid`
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
    assert_eq!(String::from_utf8_lossy(&run_hyb.stdout), interp_stdout);
    assert!(
        String::from_utf8_lossy(&run_hyb.stderr).contains("[mora-hybrid] offload scale_t -> native"),
        "expected scale_t offload trace, got: {}",
        String::from_utf8_lossy(&run_hyb.stderr)
    );

    // 5. Native C99 AOT `mora build --native` (100% stdout parity with interpreter!)
    let bld_nat = Command::new(mora_bin())
        .args(["build", "--native", "-o"])
        .arg(&native_bin)
        .arg(&app_mr)
        .output()
        .unwrap();
    assert!(
        bld_nat.status.success(),
        "mora build --native failed: {}",
        String::from_utf8_lossy(&bld_nat.stderr)
    );
    let run_nat = Command::new(&native_bin).output().unwrap();
    assert!(
        run_nat.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&run_nat.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run_nat.stdout),
        interp_stdout,
        "native vs interpreter stdout mismatch"
    );

    // 6. `--vm` rejects sum types with E0501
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

    // 7. `--native` rejects direct by-value cyclic enum with E0501
    fs::write(
        &cycle_mr,
        "enum Bad {\n    Wrap(Bad)\n    End\n}\nfn main() {\n    let x = Bad::End\n    print(x)\n}\n",
    )
    .unwrap();
    let cyc_nat = Command::new(mora_bin())
        .args(["build", "--native", "-o"])
        .arg(dir.file("cycle_bin"))
        .arg(&cycle_mr)
        .output()
        .unwrap();
    assert!(!cyc_nat.status.success());
    assert!(
        String::from_utf8_lossy(&cyc_nat.stderr).contains("E0501"),
        "expected E0501 for direct by-value cyclic enum, got: {}",
        String::from_utf8_lossy(&cyc_nat.stderr)
    );

    // 8. Interpreter & V2: `?` early return is NOT swallowed by try/catch
    let tc_src = r#"fn fail() -> Result[i64, str] {
    return Err("propagated")
}

fn inside_try() -> Result[i64, str] {
    try {
        let v = fail()?
        return Ok(v)
    } catch e {
        return Ok(-1)
    }
}

fn main() {
    print(inside_try())
}
"#;
    fs::write(&try_catch_mr, tc_src).unwrap();
    let tc_run = Command::new(mora_bin())
        .arg("run")
        .arg(&try_catch_mr)
        .output()
        .unwrap();
    assert!(tc_run.status.success());
    assert_eq!(String::from_utf8_lossy(&tc_run.stdout), "Err(\"propagated\")\n");
}

#[test]
fn p34_native_cached_runtime_and_fast_flag() {
    let dir = TempDirGuard::new("p34_native_cache");
    let mr = dir.file("app.mr");
    let bin1 = exe_file(&dir, "app1");
    let bin2 = exe_file(&dir, "app2");
    let bin_fast = exe_file(&dir, "app_fast");

    fs::write(
        &mr,
        r#"
fn main() {
    let a = ones(2, 4)
    let b = ones(4, 3) * 2.0
    let c = relu(a @ b)
    var xs: list[str] = ["alpha", "beta"]
    xs.push(str(sum(c)))
    print(str.join(xs, ":"))
}
"#,
    )
    .unwrap();

    for (args, out_bin) in [
        (vec!["build", "--native"], &bin1),
        (vec!["build", "--native"], &bin2),
        (vec!["build", "--native", "--fast"], &bin_fast),
    ] {
        let mut cmd = Command::new(mora_bin());
        for a in args {
            cmd.arg(a);
        }
        let bld = cmd.arg(&mr).arg("-o").arg(out_bin).output().unwrap();
        assert!(
            bld.status.success(),
            "native build failed: {}",
            String::from_utf8_lossy(&bld.stderr)
        );
        let run_out = Command::new(out_bin).output().unwrap();
        assert!(run_out.status.success());
        assert_eq!(
            String::from_utf8_lossy(&run_out.stdout).trim(),
            "alpha:beta:48"
        );
    }
}

#[test]
fn p35_native_aot_time_crypto_json_db_vec() {
    let dir = TempDirGuard::new("p35_native_prod");
    let mr = dir.file("prod_test.mr");
    let bin = exe_file(&dir, "prod_test_bin");
    let db_path = dir.file("test.sqlite");
    let db_path_str = db_path.to_string_lossy().replace('\\', "/");

    let src = format!(
        r#"
schema NoteRow {{
    id: i64,
    key: str,
    score: f32,
    active: bool,
}}

schema Payload {{
    title: str,
    tags: list[str],
    note: Option[str],
    vec: f32[3],
}}

fn main() {{
    let t0 = time.now_ms()
    time.sleep_ms(2)
    let t1 = time.now_ms()
    let iso = time.now_iso()
    let time_ok = t1 >= t0 && len(iso) >= 20

    let h = crypto.sha256("abc")
    let eq1 = crypto.ct_eq(h, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
    let eq2 = crypto.ct_eq("a", "b")
    let rh = crypto.random_hex(8)
    let uid = crypto.uuid4()
    let crypto_ok = eq1 && !eq2 && len(rh) == 16 && len(uid) == 36

    let qp = match http.query_param("q=hello%20mora&limit=5", "q") {{
        Some(v) => v,
        None => "none",
    }}
    let qp_miss = match http.query_param("q=hello%20mora", "absent") {{
        Some(v) => v,
        None => "missing",
    }}

    let p = Payload {{
        title: "hello \"mora\"",
        tags: ["ai", "native"],
        note: None,
        vec: json.parse("[1.0, 0.0, 0.0]", f32[3]),
    }}
    let pj = json.stringify(p)
    let p2 = json.parse(pj, Payload)
    let dyn_vec_raw = "[3.0, " + "4.0, 0.0]"
    let dv: f32[3] = json.parse(dyn_vec_raw, f32[3])
    let n1 = l2_norm(dv)
    let json_ok = p2.title == "hello \"mora\"" && len(p2.tags) == 2 && n1 > 4.99 && n1 < 5.01

    let dbp = "{db_path}"
    let _c = db.exec(dbp, "CREATE TABLE notes (id INTEGER PRIMARY KEY, key TEXT, score REAL, active INTEGER);")
    let _i1 = db.exec_params(dbp, "INSERT INTO notes (id, key, score, active) VALUES (?1, ?2, ?3, ?4);", ["1", "k1", "1.5", "1"])
    let _i2 = db.exec_params(dbp, "INSERT INTO notes (id, key, score, active) VALUES (?1, ?2, ?3, ?4);", ["2", "k2", "2.5", "0"])

    let all_rows = db.query(dbp, "SELECT key, id, active, score FROM notes ORDER BY id ASC;", NoteRow)
    let filt_rows = db.query_params(dbp, "SELECT id, key, score, active FROM notes WHERE key = ?1;", ["k2"], NoteRow)

    let v1: f32[3] = json.parse("[1.0, 0.0, 0.0]", f32[3])
    let v2: f32[3] = json.parse("[0.0, 1.0, 0.0]", f32[3])
    let v3: f32[3] = json.parse("[0.8, 0.6, 0.0]", f32[3])
    db.put_vec(dbp, "vecs", "k1", v1)
    db.put_vec(dbp, "vecs", "k2", v2)
    db.put_vec(dbp, "vecs", "k3", v3)

    let got_k1: f32[3] = db.get_vec(dbp, "vecs", "k1")
    let keys = db.vec_keys(dbp, "vecs")
    let mat: f32[3, 3] = db.load_vecs(dbp, "vecs")
    let sub: f32[2, 3] = db.load_vecs_by_keys(dbp, "vecs", ["k3", "k1"])
    let norms2d = l2_norm(mat)
    let sims2d1d = cosine_sim(mat, v1)
    let sim1d = cosine_sim(got_k1, v3)
    let sim2d2d = cosine_sim(mat, sub)
    let top = topk(sims2d1d, 2)
    let del_ok = db.delete_vec(dbp, "vecs", "k2")
    let keys_after = db.vec_keys(dbp, "vecs")

    print(time_ok)
    print(crypto_ok)
    print(qp)
    print(qp_miss)
    print(json_ok)
    print(len(all_rows))
    print(filt_rows[0].key)
    print(filt_rows[0].active)
    print(str.join(keys, ","))
    print(top[0])
    print(top[1])
    print(sim1d > 0.79 && sim1d < 0.81)
    print(sum(norms2d) > 2.99 && sum(norms2d) < 3.01)
    print(sum(sim2d2d) > 4.19 && sum(sim2d2d) < 4.21)
    print(del_ok)
    print(len(keys_after))
}}
"#,
        db_path = db_path_str
    );

    fs::write(&mr, src).unwrap();
    let bld = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&mr)
        .arg("-o")
        .arg(&bin)
        .output()
        .unwrap();
    assert!(
        bld.status.success(),
        "native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&bld.stdout),
        String::from_utf8_lossy(&bld.stderr)
    );

    let run_out = Command::new(&bin).output().unwrap();
    assert!(
        run_out.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    let lines: Vec<&str> = std::str::from_utf8(&run_out.stdout)
        .unwrap()
        .lines()
        .collect();
    assert_eq!(
        lines,
        vec![
            "true",
            "true",
            "hello mora",
            "missing",
            "true",
            "2",
            "k2",
            "false",
            "k1,k2,k3",
            "0",
            "2",
            "true",
            "true",
            "true",
            "true",
            "2",
        ]
    );
}

#[test]
fn p36_native_aot_mcp_and_http_serve() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::Stdio;

    let dir = TempDirGuard::new("p36_native_mcp_http");

    // --- Subtest A: Native AOT compile + stdio execution of examples/compare/mcp/mora/second_brain.mr ---
    let brain_mr = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join("compare")
        .join("mcp")
        .join("mora")
        .join("second_brain.mr");
    let brain_bin = exe_file(&dir, "second_brain_native");
    let brain_db = dir.file("second_brain.db");

    let bld_brain = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&brain_mr)
        .arg("-o")
        .arg(&brain_bin)
        .output()
        .unwrap();
    assert!(
        bld_brain.status.success(),
        "second_brain native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&bld_brain.stdout),
        String::from_utf8_lossy(&bld_brain.stderr)
    );

    let mut child = Command::new(&brain_bin)
        .env("MORA_BRAIN_DB", &brain_db)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    {
        let mut stdin = child.stdin.take().unwrap();
        let messages = [
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"test","version":"1.0"}}}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"save_note","arguments":{"id":"n1","title":"SQLite Vector Store","body":"Store f32 blobs in SQLite database with vector search","tags":"sqlite,database,vector"}}}"#,
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"save_note","arguments":{"id":"n2","title":"Mora Native Compiler","body":"Compile Mora to fast C99 native binary","tags":"mora,compiler,binary"}}}"#,
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"search_notes","arguments":{"query":"sqlite database vector","k":1}}}"#,
        ];
        for m in messages {
            writeln!(stdin, "{}", m).unwrap();
        }
        stdin.flush().unwrap();
    }

    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "second_brain native exited {:?}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout_str = String::from_utf8(out.stdout).unwrap();
    let resp_lines: Vec<serde_json::Value> = stdout_str
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("bad JSON '{}': {}", l, e)))
        .collect();
    assert_eq!(resp_lines.len(), 5, "expected 5 JSON-RPC responses, got: {}", stdout_str);
    assert_eq!(resp_lines[0]["id"], 1);
    assert_eq!(resp_lines[0]["result"]["serverInfo"]["name"], "mora-second-brain");
    assert_eq!(resp_lines[1]["id"], 2);
    assert_eq!(resp_lines[1]["result"]["tools"].as_array().unwrap().len(), 2);
    assert_eq!(resp_lines[2]["id"], 3);
    assert_eq!(resp_lines[2]["result"]["structuredContent"]["saved_id"], "n1");
    assert_eq!(resp_lines[2]["result"]["structuredContent"]["total_notes"], 1);
    assert_eq!(resp_lines[3]["id"], 4);
    assert_eq!(resp_lines[3]["result"]["structuredContent"]["total_notes"], 2);
    assert_eq!(resp_lines[4]["id"], 5);
    assert_eq!(resp_lines[4]["result"]["structuredContent"]["top_title"], "SQLite Vector Store");

    // --- Subtest B: Native AOT http.serve with http.text, http.json, http.response, req.header, keep-alive ---
    let http_mr = dir.file("http_srv.mr");
    let http_bin = exe_file(&dir, "http_srv_bin");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);

    let http_src = format!(
        r#"
schema Health {{
    ok: bool,
    path: str,
}}

fn handle(req: Request) -> Response {{
    if req.path == "/health" {{
        return http.json(200, Health {{ ok: true, path: req.path }})
    }}
    if req.path == "/echo" {{
        let tok = req.header("x-token")
        let msg = match http.query_param(req.query, "msg") {{
            Some(v) => v,
            None => "none",
        }}
        var hdrs: map[str, str] = {{ "X-Custom": "mora-native" }}
        return http.response(200, "text/plain; charset=utf-8", tok + ":" + msg, hdrs)
    }}
    return http.text(404, "not found")
}}

fn main() {{
    http.serve("{addr}", handle, 1)
}}
"#,
        addr = addr
    );
    fs::write(&http_mr, http_src).unwrap();

    let bld_http = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&http_mr)
        .arg("-o")
        .arg(&http_bin)
        .output()
        .unwrap();
    assert!(
        bld_http.status.success(),
        "http.serve native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&bld_http.stdout),
        String::from_utf8_lossy(&bld_http.stderr)
    );

    struct KillChild(std::process::Child);
    impl Drop for KillChild {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let srv = KillChild(
        Command::new(&http_bin)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    wait_for_port(port);

    let read_http_resp = |reader: &mut BufReader<std::net::TcpStream>| -> (String, std::collections::HashMap<String, String>, String) {
        let mut status_line = String::new();
        reader.read_line(&mut status_line).unwrap();
        let mut headers = std::collections::HashMap::new();
        let mut content_len = 0usize;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let t = line.trim();
            if t.is_empty() {
                break;
            }
            if let Some((k, v)) = t.split_once(':') {
                let kl = k.trim().to_ascii_lowercase();
                let vl = v.trim().to_string();
                if kl == "content-length" {
                    content_len = vl.parse::<usize>().unwrap();
                }
                headers.insert(kl, vl);
            }
        }
        let mut body_buf = vec![0u8; content_len];
        reader.read_exact(&mut body_buf).unwrap();
        (status_line, headers, String::from_utf8(body_buf).unwrap())
    };

    // Reuse a single TCP keep-alive socket across two requests!
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let req1 = format!(
        "GET /health HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: keep-alive\r\n\r\n",
        port
    );
    stream.write_all(req1.as_bytes()).unwrap();
    stream.flush().unwrap();

    let mut reader = BufReader::new(stream);
    let (st1, h1, b1) = read_http_resp(&mut reader);
    assert!(st1.starts_with("HTTP/1.1 200"), "unexpected status 1: {}", st1);
    assert_eq!(h1.get("content-type").map(String::as_str), Some("application/json"));
    let j1: serde_json::Value = serde_json::from_str(&b1).unwrap();
    assert_eq!(j1["ok"], true);
    assert_eq!(j1["path"], "/health");

    let req2 = format!(
        "GET /echo?msg=halo%20mora HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Token: secret\r\nConnection: close\r\n\r\n",
        port
    );
    reader.get_mut().write_all(req2.as_bytes()).unwrap();
    reader.get_mut().flush().unwrap();

    let (st2, h2, b2) = read_http_resp(&mut reader);
    assert!(st2.starts_with("HTTP/1.1 200"), "unexpected status 2: {}", st2);
    assert_eq!(h2.get("x-custom").map(String::as_str), Some("mora-native"));
    assert_eq!(b2, "secret:halo mora");
    drop(srv);
}

#[test]
fn p37_native_c_abi_ffi_ptr_struct_callback_and_manifest() {
    let dir = TempDirGuard::new("p37_c_abi_ffi");
    let proj = dir.file("ffi_proj");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::create_dir_all(proj.join("csrc").join("include")).unwrap();

    fs::write(
        proj.join("csrc").join("include").join("bridge.h"),
        r#"#ifndef MORA_BRIDGE_TEST_H
#define MORA_BRIDGE_TEST_H
#include <stdint.h>
#ifndef MORA_SCHEMA_Rect_DEFINED
#define MORA_SCHEMA_Rect_DEFINED
typedef struct MoraSchema_Rect {
    int64_t f_x;
    int64_t f_y;
    int64_t f_w;
    int64_t f_h;
} MoraSchema_Rect;
#endif
#endif
"#,
    )
    .unwrap();

    fs::write(
        proj.join("csrc").join("bridge.c"),
        r#"#include <stdlib.h>
#include <stdint.h>
#include "bridge.h"

#ifndef MORA_FFI_SCALE
#define MORA_FFI_SCALE 1
#endif

typedef struct {
    int64_t val;
} OpaqueHandle;

void *c_handle_new(int64_t v) {
    OpaqueHandle *h = (OpaqueHandle *)malloc(sizeof(OpaqueHandle));
    h->val = v * (int64_t)MORA_FFI_SCALE;
    return (void *)h;
}

int64_t c_handle_get(void *ptr) {
    if (!ptr) return -1;
    return ((OpaqueHandle *)ptr)->val;
}

void c_handle_free(void *ptr) {
    free(ptr);
}

MoraSchema_Rect c_rect_grow(MoraSchema_Rect r, int64_t delta) {
    MoraSchema_Rect out;
    out.f_x = r.f_x;
    out.f_y = r.f_y;
    out.f_w = r.f_w + delta;
    out.f_h = r.f_h + delta;
    return out;
}

typedef int64_t (*mora_cb_fn_t)(int64_t, int64_t, void *);

int64_t c_apply_cb(void *cb_ptr, int64_t a, int64_t b, void *ctx) {
    union {
        void *p;
        mora_cb_fn_t fn;
    } conv;
    conv.p = cb_ptr;
    return conv.fn(a, b, ctx);
}
"#,
    )
    .unwrap();

    fs::write(
        proj.join("mora.toml"),
        r#"[package]
name = "ffi_proj"
version = "0.1.0"
entry = "src/main.mr"

[dependencies]

[native]
sources = ["csrc/bridge.c"]
include_dirs = ["csrc/include"]
cflags = ["-DMORA_FFI_SCALE=3"]
"#,
    )
    .unwrap();

    let main_mr = proj.join("src").join("main.mr");
    fs::write(
        &main_mr,
        r#"schema Rect {
    x: i64
    y: i64
    w: i64
    h: i64
}

extern fn c_handle_new(v: i64) -> Ptr
extern fn c_handle_get(p: Ptr) -> i64
extern fn c_handle_free(p: Ptr)
extern fn c_rect_grow(r: Rect, delta: i64) -> Rect
extern fn c_apply_cb(cb: Ptr, a: i64, b: i64, ctx: Ptr) -> i64

fn scale_rect_area(r: Rect) -> i64 {
    return r.w * r.h
}

fn on_combine(a: i64, b: i64, ctx: Ptr) -> i64 {
    return (a + b) * c_handle_get(ctx)
}

fn main() {
    let n = ffi.null()
    print("NULL=" + str(ffi.is_null(n)) + "|" + str(n))

    let h = c_handle_new(10)
    print("HANDLE=" + str(ffi.is_null(h)) + "|" + str(c_handle_get(h)))

    let r1 = Rect { x: 1, y: 2, w: 5, h: 6 }
    let r2 = c_rect_grow(r1, 4)
    print("RECT=" + str(r2.x) + "," + str(r2.y) + "," + str(r2.w) + "," + str(r2.h))

    let cb = ffi.callback(on_combine)
    let res = c_apply_cb(cb, 3, 4, h)
    print("CB=" + str(res))

    let raw_addr = ffi.to_int(h)
    let round_ptr = ffi.from_int(raw_addr)
    print("ROUND=" + str(h == round_ptr) + "|" + str(c_handle_get(round_ptr)))

    c_handle_free(h)
}
"#,
    )
    .unwrap();

    let out_bin = exe_file(&dir, "ffi_proj_bin");
    let hdr_out = dir.file("ffi_proj_exports.h");
    let bld = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&main_mr)
        .arg("--emit-header")
        .arg(&hdr_out)
        .arg("-o")
        .arg(&out_bin)
        .output()
        .unwrap();
    assert!(
        bld.status.success(),
        "C-ABI FFI build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&bld.stdout),
        String::from_utf8_lossy(&bld.stderr)
    );

    let hdr_txt = fs::read_to_string(&hdr_out).unwrap();
    assert!(hdr_txt.contains("MORA_SCHEMA_Rect_DEFINED"));
    assert!(hdr_txt.contains("typedef struct MoraSchema_Rect {"));
    assert!(hdr_txt.contains("int64_t mora_scale_rect_area(MoraSchema_Rect p_0);"));

    let run_out = Command::new(&out_bin).output().unwrap();
    assert!(
        run_out.status.success(),
        "ffi_proj_bin failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    let stdout = String::from_utf8_lossy(&run_out.stdout);
    assert_eq!(
        stdout,
        "NULL=true|null\nHANDLE=false|30\nRECT=1,2,9,10\nCB=210\nROUND=true|30\n"
    );
}

#[test]
fn p38_native_aot_concurrency_mutex_unix_ipc_and_http_client() {
    use std::collections::HashMap;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop);

    let srv_thread = std::thread::spawn(move || {
        while !stop_srv.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 2048];
                    let hdr_end;
                    loop {
                        match stream.read(&mut tmp) {
                            Ok(0) => {
                                hdr_end = None;
                                break;
                            }
                            Ok(n) => {
                                buf.extend_from_slice(&tmp[..n]);
                                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                    hdr_end = Some(pos + 4);
                                    break;
                                }
                            }
                            Err(_) => {
                                hdr_end = None;
                                break;
                            }
                        }
                    }
                    let Some(hend) = hdr_end else {
                        continue;
                    };
                    let hdr_str = String::from_utf8_lossy(&buf[..hend - 4]).into_owned();
                    let mut lines = hdr_str.lines();
                    let req_line = lines.next().unwrap_or("");
                    let mut parts = req_line.split_whitespace();
                    let method = parts.next().unwrap_or("GET");
                    let path = parts.next().unwrap_or("/");
                    let mut hdrs = HashMap::new();
                    for line in lines {
                        if let Some((k, v)) = line.split_once(':') {
                            hdrs.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                        }
                    }
                    let cl: usize = hdrs
                        .get("content-length")
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(0);
                    while buf.len() < hend + cl {
                        match stream.read(&mut tmp) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => buf.extend_from_slice(&tmp[..n]),
                        }
                    }
                    let body = String::from_utf8_lossy(&buf[hend..buf.len().min(hend + cl)]).into_owned();

                    match (method, path) {
                        ("GET", "/hello") => {
                            let resp = "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 12\r\nConnection: close\r\n\r\nhello-native";
                            let _ = stream.write_all(resp.as_bytes());
                        }
                        ("POST", "/echo") => {
                            let ct = hdrs.get("content-type").cloned().unwrap_or_default();
                            let j = format!("{{\"echo\":{},\"ct\":\"{}\"}}", body.len(), ct);
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                j.len(),
                                j
                            );
                            let _ = stream.write_all(resp.as_bytes());
                        }
                        ("GET", "/item") => {
                            let j = r#"{"name":"herdr","count":7}"#;
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                j.len(),
                                j
                            );
                            let _ = stream.write_all(resp.as_bytes());
                        }
                        ("GET", "/chunked") => {
                            let resp = "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n3\r\nchu\r\n7\r\nnked-ok\r\n0\r\n\r\n";
                            let _ = stream.write_all(resp.as_bytes());
                        }
                        ("PUT", "/custom") => {
                            let xr = hdrs.get("x-req").cloned().unwrap_or_default();
                            let out_body = format!("put:{}:{}", xr, body);
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nX-Reply: pong\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                out_body.len(),
                                out_body
                            );
                            let _ = stream.write_all(resp.as_bytes());
                        }
                        ("GET", "/missing") => {
                            let resp = "HTTP/1.1 404 Not Found\r\nContent-Type: text/plain\r\nContent-Length: 4\r\nConnection: close\r\n\r\nnope";
                            let _ = stream.write_all(resp.as_bytes());
                        }
                        _ => {
                            let resp = "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                            let _ = stream.write_all(resp.as_bytes());
                        }
                    }
                    let _ = stream.flush();
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    let dir = TempDirGuard::new("p38_native_conc_ipc_http");
    let parity_mr = dir.file("p38_parity.mr");
    let parity_src = format!(
        r#"schema Item {{
    name: str
    count: i64
}}

schema EchoRes {{
    echo: i64
    ct: str
}}

fn inc_worker(m: Mutex[i64], base: list[i64], rounds: i64, out_ch: chan[i64]) -> i64 {{
    var local_list = base
    local_list.push(rounds)
    var i = 0
    while i < rounds {{
        m.lock()
        let cur = m.get()
        m.set(cur + 1)
        m.unlock()
        i = i + 1
    }}
    out_ch.send(len(local_list))
    return rounds
}}

fn tensor_worker() -> f32[2] {{
    let t = ones(2)
    return t + t
}}

fn main() {{
    let base_url = "http://127.0.0.1:{port}"
    let shared_list = [10, 20]
    let m: Mutex[i64] = sync.mutex(0)
    if !m.try_lock() {{ os.exit(1) }}
    let prev = m.swap(5)
    if prev != 0 {{ os.exit(1) }}
    m.unlock()

    let ch: chan[i64] = chan.new(i64, 8)
    var tasks: list[Task[i64]] = []
    for _i in 0..4 {{
        tasks.push(spawn inc_worker(m, shared_list, 50, ch))
    }}
    var task_sum = 0
    for t in tasks {{
        task_sum = task_sum + join(t)
    }}
    if len(shared_list) != 2 {{ os.exit(1) }}
    if m.get() != 205 {{ os.exit(1) }}
    if ch.len() != 4 {{ os.exit(1) }}
    ch.close()
    if !ch.is_closed() {{ os.exit(1) }}

    var ch_sum = 0
    var draining = true
    while draining {{
        select {{
            ch.recv() => opt {{
                match opt {{
                    Some(v) => {{ ch_sum = ch_sum + v }}
                    None => {{ draining = false }}
                }}
            }}
            timeout(2000) => {{ draining = false }}
        }}
    }}
    if ch_sum != 12 {{ os.exit(1) }}

    let empty_ch: chan[i64] = chan()
    let picked = select {{
        empty_ch.recv() => _ -1
        default => 99
    }}
    let timed = select {{
        empty_ch.recv() => _ -1
        timeout(15) => 77
    }}
    empty_ch.close()

    let tw = spawn tensor_worker()
    let t_res = join(tw)

    let fetch_task = spawn http.get(base_url + "/hello")
    let post_txt = http.post(base_url + "/echo", "{{\"k\":1}}")
    let post_obj = json.parse(post_txt, EchoRes)
    let item = http.get_json(base_url + "/item", Item)
    let chunked = http.get(base_url + "/chunked")
    let put_resp = http.request("PUT", base_url + "/custom", {{"X-Req": "abc"}}, "payload", 5000)
    let miss_resp = http.request("GET", base_url + "/missing")

    print("TASK_SUM=" + str(task_sum) + "|MU=" + str(m.get()))
    print("SEL=" + str(picked) + "|" + str(timed) + "|T=" + str(int(sum(t_res))))
    print("HTTP=" + join(fetch_task) + "|" + str(post_obj.echo) + "|" + post_obj.ct)
    print("ITEM=" + item.name + ":" + str(item.count) + "|" + chunked)
    print("REQ=" + str(put_resp.status) + "|" + put_resp.header("X-Reply") + "|" + put_resp.body + "|" + str(miss_resp.status) + "|" + miss_resp.body)
}}
"#,
        port = port
    );
    fs::write(&parity_mr, &parity_src).unwrap();

    let interp_out = Command::new(mora_bin())
        .arg("run")
        .arg(&parity_mr)
        .output()
        .unwrap();
    assert!(
        interp_out.status.success(),
        "interpreter run failed: {}",
        String::from_utf8_lossy(&interp_out.stderr)
    );
    let interp_stdout = String::from_utf8_lossy(&interp_out.stdout).into_owned();

    let parity_bin = exe_file(&dir, "p38_parity_native");
    let bld_parity = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&parity_mr)
        .arg("-o")
        .arg(&parity_bin)
        .output()
        .unwrap();
    assert!(
        bld_parity.status.success(),
        "native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&bld_parity.stdout),
        String::from_utf8_lossy(&bld_parity.stderr)
    );
    let nat_out = Command::new(&parity_bin).output().unwrap();
    assert!(
        nat_out.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&nat_out.stderr)
    );
    let nat_stdout = String::from_utf8_lossy(&nat_out.stdout).into_owned();
    assert_eq!(nat_stdout, interp_stdout);
    assert_eq!(
        nat_stdout,
        "TASK_SUM=200|MU=205\nSEL=99|77|T=4\nHTTP=hello-native|7|application/json\nITEM=herdr:7|chunked-ok\nREQ=200|pong|put:abc:payload|404|nope\n"
    );

    // Native AOT Unix Domain Socket + multiplexed select (listener.accept + stream.read_line + chan.recv)
    let sock_path = std::env::temp_dir().join(format!(
        "mora_p38_{}_{}.sock",
        std::process::id(),
        port
    ));
    let _ = fs::remove_file(&sock_path);
    let unix_mr = dir.file("p38_unix_select.mr");
    fs::write(
        &unix_mr,
        r#"fn unix_client(sock_path: str, done: chan[str]) {
    time.sleep_ms(20)
    let cli: UnixStream = unix.connect(sock_path)
    cli.write_line("ping-1")
    match cli.read_line(2000) {
        Some(line) => { done.send(line) }
        None => { done.send("ERR_EOF") }
    }
    cli.close()
}

fn main() {
    let sp = env.get("MORA_P38_SOCK")
    let srv: UnixListener = unix.listen(sp, 0o600)
    if srv.path() != sp { os.exit(1) }
    let done: chan[str] = chan.new(str, 2)
    let t = spawn unix_client(sp, done)

    var got_accept = false
    var peer_line = ""
    var client_reply = ""
    var steps = 0
    while steps < 5 {
        select {
            srv.accept() => copt {
                match copt {
                    Some(conn) => {
                        got_accept = true
                        match conn.read_line(2000) {
                            Some(msg) => {
                                peer_line = msg
                                conn.write_line("pong:" + msg)
                            }
                            None => {}
                        }
                        conn.close()
                    }
                    None => {}
                }
            }
            done.recv() => ropt {
                match ropt {
                    Some(rep) => {
                        client_reply = rep
                        steps = 10
                    }
                    None => {}
                }
            }
            timeout(2000) => { steps = 10 }
        }
        steps = steps + 1
    }

    join(t)
    srv.close()
    done.close()
    print("UNIX=" + str(got_accept) + "|" + peer_line + "|" + client_reply)
}
"#,
    )
    .unwrap();

    let unix_bin = exe_file(&dir, "p38_unix_native");
    let bld_unix = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&unix_mr)
        .arg("-o")
        .arg(&unix_bin)
        .output()
        .unwrap();
    assert!(
        bld_unix.status.success(),
        "unix native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&bld_unix.stdout),
        String::from_utf8_lossy(&bld_unix.stderr)
    );
    let unix_out = Command::new(&unix_bin)
        .env("MORA_P38_SOCK", &sock_path)
        .output()
        .unwrap();
    let _ = fs::remove_file(&sock_path);
    assert!(
        unix_out.status.success(),
        "unix native run failed: {}",
        String::from_utf8_lossy(&unix_out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&unix_out.stdout),
        "UNIX=true|ping-1|pong:ping-1\n"
    );

    stop.store(true, Ordering::Relaxed);
    let _ = srv_thread.join();
}

#[test]
fn p39_native_aot_bitwise_bytes_and_defer() {
    let dir = TempDirGuard::new("p39_bitwise_bytes_defer");
    let mr_file = dir.file("p39_all.mr");
    let bin_path = dir.file("payload.bin");
    let aot_bin = exe_file(&dir, "p39_native");

    let bin_lit = bin_path.to_string_lossy().replace('\\', "\\\\");
    let src = format!(
        r#"
schema Tracker {{
    events: list[str]
}}

impl Tracker {{
    fn work(var self) -> i64 {{
        defer self.events.push("t_d2")
        defer self.events.push("t_d1")
        self.events.push("t_body")
        return 77
    }}

    fn ret_before_defer(var self) -> i64 {{
        var x = 10
        defer {{
            self.events.push("after:" + str(x))
        }}
        defer {{
            x = 50
            self.events.push("mut:" + str(x))
        }}
        x = 30
        return x + 12
    }}

    fn try_res(var self, fail: bool) -> Result[i64, str] {{
        defer self.events.push("res_d")
        let r: Result[i64, str] = match fail {{
            true => Err("no")
            false => Ok(5)
        }}
        let v = r?
        return Ok(v + 1)
    }}

    fn try_opt(var self, none: bool) -> Option[i64] {{
        defer self.events.push("opt_d")
        let o: Option[i64] = match none {{
            true => None
            false => Some(9)
        }}
        let v = o?
        return Some(v + 1)
    }}
}}

fn main() {{
    print("BIT=" + str(1 | 2 ^ 3 & 6) + "|" + str(~0) + "|" + str(~1 << 2) + "|" + str(-8 >> 1) + "|" + str(-1 >> 63))

    var a = bytes.alloc(3)
    a[0] = 0
    a[1] = 65
    a[2] = 255
    let alias = a
    let sl = a.slice(1, 3)
    a.push(90)
    print("COW=" + str(len(a)) + "|" + str(alias.len()) + "|" + sl.to_hex() + "|" + str(a))

    var dup = bytes.from_str("xy")
    dup.append(dup)
    let plus = bytes.from_hex("00a1") + bytes.from_base64("SGk=")
    let url = bytes.from_base64url("SGVsbG8td29ybGQ_").to_base64url()
    print("ENC=" + dup.to_str() + "|" + plus.to_hex() + "|" + url + "|" + str(plus == bytes.from_list([0, 161, 72, 105])))

    let g1 = match plus.get(2) {{
        Some(v) => str(v)
        None => "none"
    }}
    let g2 = str(plus.get(99).is_none())
    dup.clear()
    print("GET=" + g1 + "|" + g2 + "|" + str(plus.to_list()) + "|" + str(len(dup)))

    fs.write_bytes("{}", alias)
    let rb = fs.read_bytes("{}")
    print("FS=" + str(rb == alias) + "|" + rb.to_hex())

    var log = Tracker {{ events: [] }}
    if true {{
        defer log.events.push("blk_2")
        defer log.events.push("blk_1")
        log.events.push("blk_body")
    }}
    let r1 = log.ret_before_defer()
    var i = 0
    while i < 4 {{
        i = i + 1
        defer log.events.push("lp:" + str(i))
        if i == 2 {{ continue }}
        if i == 3 {{ break }}
        log.events.push("lb:" + str(i))
    }}
    let re = log.try_res(true)
    let ro = log.try_res(false)
    let on = log.try_opt(true)
    let os = log.try_opt(false)
    var tr = Tracker {{ events: [] }}
    let tv = tr.work()
    print("DEF=" + str(r1) + "|" + str(re) + "|" + str(ro) + "|" + str(on) + "|" + str(os) + "|" + str(tv))
    print("LOG=" + str(log.events) + "|" + str(tr.events))
}}
"#,
        bin_lit, bin_lit
    );
    fs::write(&mr_file, src).unwrap();

    let interp = Command::new(mora_bin())
        .args(["run"])
        .arg(&mr_file)
        .output()
        .unwrap();
    assert!(
        interp.status.success(),
        "interpreter run failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&interp.stdout),
        String::from_utf8_lossy(&interp.stderr)
    );

    let bld = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&mr_file)
        .arg("-o")
        .arg(&aot_bin)
        .output()
        .unwrap();
    assert!(
        bld.status.success(),
        "native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&bld.stdout),
        String::from_utf8_lossy(&bld.stderr)
    );

    let native = Command::new(&aot_bin).output().unwrap();
    assert!(
        native.status.success(),
        "native run failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&native.stdout),
        String::from_utf8_lossy(&native.stderr)
    );

    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        String::from_utf8_lossy(&interp.stdout)
    );

    let vm_file = dir.file("p39_vm.mr");
    fs::write(
        &vm_file,
        r#"
fn ret_defer() -> i64 {
    var x = 5
    defer print("d_ret:" + str(x))
    x = 12
    return x + 3
}

fn main() {
    print(str(1 | 2 ^ 3 & 6) + "|" + str(~0) + "|" + str(-8 >> 1))
    print(ret_defer())
    var i = 0
    while i < 3 {
        i = i + 1
        defer print("lp:" + str(i))
        if i == 1 { continue }
        if i == 2 { break }
    }
}
"#,
    )
    .unwrap();
    let vm_ref = Command::new(mora_bin())
        .args(["run"])
        .arg(&vm_file)
        .output()
        .unwrap();
    let vm_run = Command::new(mora_bin())
        .args(["run", "--vm"])
        .arg(&vm_file)
        .output()
        .unwrap();
    assert!(vm_ref.status.success());
    assert!(
        vm_run.status.success(),
        "vm run failed: {}",
        String::from_utf8_lossy(&vm_run.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&vm_run.stdout),
        String::from_utf8_lossy(&vm_ref.stdout)
    );
}

#[test]
fn p40_native_aot_fs_meta_doctor_and_timings() {
    let dir = TempDirGuard::new("p40_fs_meta_doctor");
    let mr_file = dir.file("p40.mr");
    let part_path = dir.file("model.part");
    let final_path = dir.file("model.bin");
    let aot_bin = exe_file(&dir, "p40_native");

    let part_lit = part_path.to_string_lossy().replace('\\', "\\\\");
    let final_lit = final_path.to_string_lossy().replace('\\', "\\\\");

    let src = format!(
        r#"
fn main() {{
    fs.write_bytes("{}", bytes.from_list([0, 77, 111, 114, 97, 255]))
    fs.write("{}", "stale")
    let s1 = fs.file_size("{}")
    fs.rename("{}", "{}")
    let s2 = fs.file_size("{}")
    let back = fs.read_bytes("{}")
    print("META=" + str(s1) + "|" + str(fs.exists("{}")) + "|" + str(s2) + "|" + back.to_hex())
}}
"#,
        part_lit, final_lit, part_lit, part_lit, final_lit, final_lit, final_lit, part_lit
    );
    fs::write(&mr_file, src).unwrap();

    let interp = Command::new(mora_bin())
        .args(["run"])
        .arg(&mr_file)
        .output()
        .unwrap();
    assert!(
        interp.status.success(),
        "interpreter run failed: {}",
        String::from_utf8_lossy(&interp.stderr)
    );
    let _ = fs::remove_file(&final_path);
    let _ = fs::remove_file(&part_path);

    let bld = Command::new(mora_bin())
        .args(["build", "--native", "--timings", "--no-cache"])
        .arg(&mr_file)
        .arg("-o")
        .arg(&aot_bin)
        .output()
        .unwrap();
    assert!(
        bld.status.success(),
        "native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&bld.stdout),
        String::from_utf8_lossy(&bld.stderr)
    );
    let bld_stderr = String::from_utf8_lossy(&bld.stderr);
    assert!(
        bld_stderr.contains("timings:"),
        "expected timings line on stderr, got: {}",
        bld_stderr
    );

    let native = Command::new(&aot_bin).output().unwrap();
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        String::from_utf8_lossy(&interp.stdout)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        "META=6|false|6|004d6f7261ff\n"
    );

    let doc = Command::new(mora_bin())
        .args(["doctor", "--json"])
        .output()
        .unwrap();
    assert!(
        doc.status.success(),
        "mora doctor --json failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&doc.stdout),
        String::from_utf8_lossy(&doc.stderr)
    );
    let doc_json: serde_json::Value = serde_json::from_slice(&doc.stdout).unwrap();
    assert_eq!(doc_json["ok"], true);
    assert!(doc_json["checks"].as_array().is_some_and(|a| a.len() >= 4));

    let sz_out = Command::new(mora_bin())
        .args(["size"])
        .arg(&aot_bin)
        .args(["--baseline"])
        .arg(&aot_bin)
        .args(["--json"])
        .output()
        .unwrap();
    assert!(
        sz_out.status.success(),
        "mora size --json failed: {}",
        String::from_utf8_lossy(&sz_out.stderr)
    );
    let sz_json: serde_json::Value = serde_json::from_slice(&sz_out.stdout).unwrap();
    assert!(sz_json["total_bytes"].as_u64().is_some_and(|n| n > 0));
    assert_eq!(sz_json["delta_bytes"], 0);
    assert!(sz_json["sections"].as_array().is_some_and(|s| !s.is_empty()));
}

#[test]
fn p41_native_aot_crypto_sha1_hmac_and_jwt() {
    let dir = TempDirGuard::new("p41_crypto");
    let mr_file = dir.file("p41.mr");
    let aot_bin = exe_file(&dir, "p41_native");

    fs::write(
        &mr_file,
        r#"
fn main() {
    print(crypto.sha1("abc"))
    print(crypto.hmac_sha256("key", "The quick brown fox jumps over the lazy dog"))
    let tok = crypto.jwt_sign("{\"sub\":\"42\",\"role\":\"admin\"}", "secret123")
    let ok = crypto.jwt_verify(tok, "secret123")
    let wrong = crypto.jwt_verify(tok, "badsecret")
    let alg_none = "eyJhbGciOiJub25lIiwidHlwIjoiSldUIn0.eyJzdWIiOiI0MiJ9.abc"
    let none_res = crypto.jwt_verify(alg_none, "secret123")
    print(ok.unwrap_or("none") + "|" + wrong.unwrap_or("none") + "|" + none_res.unwrap_or("none"))
}
"#,
    )
    .unwrap();

    let interp = Command::new(mora_bin())
        .args(["run"])
        .arg(&mr_file)
        .output()
        .unwrap();
    assert!(
        interp.status.success(),
        "interp failed: {}",
        String::from_utf8_lossy(&interp.stderr)
    );

    let bld = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&mr_file)
        .arg("-o")
        .arg(&aot_bin)
        .output()
        .unwrap();
    assert!(
        bld.status.success(),
        "build failed: {}",
        String::from_utf8_lossy(&bld.stderr)
    );

    let native = Command::new(&aot_bin).output().unwrap();
    assert!(
        native.status.success(),
        "native failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        String::from_utf8_lossy(&interp.stdout)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        "a9993e364706816aba3e25717850c26c9cd0d89d\nf7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8\n{\"sub\":\"42\",\"role\":\"admin\"}|none|none\n"
    );
}

#[test]
fn p42_native_aot_regex_full_parity() {
    let dir = TempDirGuard::new("p42_regex_parity");
    let src_path = dir.file("regex_parity.mr");
    let bin_path = exe_file(&dir, "regex_parity_bin");

    let src = r#"fn main() {
    let m1 = regex.is_match("^\\d{2,4}-[a-z]+$", "123-abc")
    let m2 = regex.match("^\\d+$", "12a")
    print(str(m1) + " " + str(m2))

    let f1 = match regex.find("<.*?>", "<a><b>") {
        Some(v) => v,
        None => "none",
    }
    let f2 = match regex.find("xyz", "abc") {
        Some(v) => v,
        None => "none",
    }
    print(f1 + "|" + f2)

    let all = regex.find_all("\\d+", "a1 b22 c333")
    print(str(all.len()) + " " + all[0] + " " + all[1] + " " + all[2])

    let rep = regex.replace("(\\w+)=(\\d+)", "x=1 y=2", "$2->$1($$)")
    print(rep)

    let c1 = match regex.captures("(\\d+)-(\\w+)", "item 42-ok!") {
        Some(cs) => cs[0] + "|" + cs[1] + "|" + cs[2],
        None => "none",
    }
    let c2 = match regex.captures("(\\d+)-(\\w+)", "no-match") {
        Some(cs) => cs[0],
        None => "none",
    }
    print(c1 + "|" + c2)
}
"#;
    fs::write(&src_path, src).expect("write regex_parity.mr");

    let interp = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .expect("run mora interpreter");
    assert!(
        interp.status.success(),
        "interpreter failed: {}",
        String::from_utf8_lossy(&interp.stderr)
    );

    let build = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args([
            "build",
            "--native",
            "-o",
            bin_path.to_str().unwrap(),
            src_path.to_str().unwrap(),
        ])
        .output()
        .expect("build native binary");
    assert!(
        build.status.success(),
        "native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );

    let native = Command::new(&bin_path)
        .output()
        .expect("run native binary");
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        String::from_utf8_lossy(&interp.stdout)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        "true false\n<a>|none\n3 1 22 333\n1->x($) 2->y($)\n42-ok|42|ok|none\n"
    );
}

#[test]
fn p43_native_aot_crypto_aes_gcm_parity() {
    let dir = TempDirGuard::new("p43_aes_gcm_parity");
    let src_path = dir.file("aes_gcm_parity.mr");
    let bin_path = exe_file(&dir, "aes_gcm_parity_bin");

    let src = r#"fn main() {
    let k128 = bytes.from_hex("00000000000000000000000000000000")
    let nonce = bytes.from_hex("000000000000000000000000")
    let empty = bytes.alloc(0)
    let c1 = crypto.aes_gcm_encrypt(k128, nonce, empty, empty)
    print(c1.to_hex())

    let k256 = bytes.from_hex("0000000000000000000000000000000000000000000000000000000000000000")
    let pt16 = bytes.alloc(16)
    let c14 = crypto.aes_gcm_encrypt(k256, nonce, pt16, empty)
    print(c14.to_hex())

    let key = bytes.from_str("0123456789abcdef0123456789abcdef")
    let iv = bytes.from_str("unique-iv-12")
    let msg = bytes.from_str("Hello Mora AES-256-GCM!")
    let aad = bytes.from_str("header:v1")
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
    print(ok + "|" + bad_aad + "|" + bad_ct)
}
"#;
    fs::write(&src_path, src).expect("write aes_gcm_parity.mr");

    let interp = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .expect("run mora interpreter");
    assert!(
        interp.status.success(),
        "interpreter failed: {}",
        String::from_utf8_lossy(&interp.stderr)
    );

    let build = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args([
            "build",
            "--native",
            "-o",
            bin_path.to_str().unwrap(),
            src_path.to_str().unwrap(),
        ])
        .output()
        .expect("build native binary");
    assert!(
        build.status.success(),
        "native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );

    let native = Command::new(&bin_path)
        .output()
        .expect("run native binary");
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        String::from_utf8_lossy(&interp.stdout)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        "58e2fccefa7e3061367f1d57a4e7455a\ncea7403d4d606b6e074ec5d3baf39d18d0d1c8a799996bf0265b98b5d48ab919\nHello Mora AES-256-GCM!|none|none\n"
    );
}

#[test]
fn p44_native_aot_toml_and_yaml_parse_parity() {
    let dir = TempDirGuard::new("p44_toml_yaml_parity");
    let src_path = dir.file("toml_yaml_parity.mr");
    let bin_path = exe_file(&dir, "toml_yaml_parity_bin");

    let src = r#"schema Service {
    name: str,
    port: i64,
}
schema Cfg {
    title: str,
    enabled: bool,
    tags: list[str],
    services: list[Service],
    note: Option[str],
    extra: Option[str],
}
fn main() {
    let toml_raw = "title = \"mora-toml\"\nenabled = true\ntags = [\"a\", \"b\"]\nnote = \"present\"\n\n[[services]]\nname = \"web\"\nport = 8080\n\n[[services]]\nname = \"rpc\"\nport = 9090\n"
    let t = toml.parse(toml_raw, Cfg)
    print(t.title + "|" + str(t.enabled) + "|" + t.tags[1] + "|" + t.services[0].name + ":" + str(t.services[1].port) + "|" + t.note.unwrap_or("none") + "|" + t.extra.unwrap_or("none"))

    let yaml_raw = "---\n# sample config\ntitle: mora-yaml\nenabled: false\ntags: [x, y]\nextra: ok\nservices:\n  - name: api\n    port: 3000\n  - name: worker\n    port: 3001\n"
    let y = yaml.parse(yaml_raw, Cfg)
    print(y.title + "|" + str(y.enabled) + "|" + y.tags[0] + "|" + y.services[0].name + ":" + str(y.services[1].port) + "|" + y.note.unwrap_or("none") + "|" + y.extra.unwrap_or("none"))
}
"#;
    fs::write(&src_path, src).expect("write toml_yaml_parity.mr");

    let interp = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .expect("run mora interpreter");
    assert!(
        interp.status.success(),
        "interpreter failed: {}",
        String::from_utf8_lossy(&interp.stderr)
    );

    let build = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args([
            "build",
            "--native",
            "-o",
            bin_path.to_str().unwrap(),
            src_path.to_str().unwrap(),
        ])
        .output()
        .expect("build native binary");
    assert!(
        build.status.success(),
        "native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );

    let native = Command::new(&bin_path)
        .output()
        .expect("run native binary");
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        String::from_utf8_lossy(&interp.stdout)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        "mora-toml|true|b|web:9090|present|none\nmora-yaml|false|x|api:3001|none|ok\n"
    );
}

#[test]
fn p45_native_aot_gzip_and_zip_parity() {
    let dir = TempDirGuard::new("p45_gzip_zip_parity");
    let src_path = dir.file("gzip_zip_parity.mr");
    let bin_path = exe_file(&dir, "gzip_zip_parity_bin");

    let src = r#"fn main() {
    let raw = bytes.from_str("Mora fast systems + AI language! Mora fast systems + AI language! Mora fast systems + AI language!")
    let gz = gzip.compress(raw)
    let back = gzip.decompress(gz)
    print(str(gz.len() < raw.len()) + "|" + str(back == raw))

    // Standard RFC 1952 gzip of "hello" (stored/fixed/dynamic interop check)
    let std_gz = bytes.from_hex("1f8b0800000000000203cb48cdc9c9070086a6103605000000")
    print(gzip.decompress(std_gz).to_str())

    var entries: map[str, Bytes] = {
        "a.txt": bytes.from_str("hello zip world hello zip world hello zip world"),
        "sub/b.bin": bytes.from_hex("000102feff"),
    }
    let z = zip.create(entries)
    let names = zip.list(z)
    let ext = zip.extract(z)
    print(str(names.len()) + "|" + names[0] + "|" + names[1] + "|" + ext["a.txt"].to_str() + "|" + ext["sub/b.bin"].to_hex())
}
"#;
    fs::write(&src_path, src).expect("write gzip_zip_parity.mr");

    let interp = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .expect("run mora interpreter");
    assert!(
        interp.status.success(),
        "interpreter failed: {}",
        String::from_utf8_lossy(&interp.stderr)
    );

    let build = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args([
            "build",
            "--native",
            "-o",
            bin_path.to_str().unwrap(),
            src_path.to_str().unwrap(),
        ])
        .output()
        .expect("build native binary");
    assert!(
        build.status.success(),
        "native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );

    let native = Command::new(&bin_path)
        .output()
        .expect("run native binary");
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        String::from_utf8_lossy(&interp.stdout)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        "true|true\nhello\n2|a.txt|sub/b.bin|hello zip world hello zip world hello zip world|000102feff\n"
    );
}

#[cfg(unix)]
#[test]
fn p46_native_aot_signal_chan_and_proc_spawn_parity() {
    let dir = TempDirGuard::new("p46_sig_child_parity");
    let src_path = dir.file("sig_child_parity.mr");
    let bin_path = exe_file(&dir, "sig_child_parity_bin");

    let src = r#"fn main() {
    let child: ChildProc = proc.spawn("sh", ["-c", "read line; echo out:$line; echo err:$line 1>&2"])
    let has_pid = child.pid() > 0
    child.write_line("hello")
    child.close_stdin()

    var got_sel = "none"
    select {
        child.read_line() => msg { got_sel = msg.unwrap_or("eof") }
        timeout(1000) => { got_sel = "timeout" }
    }
    let got_err = child.read_stderr_line(1000).unwrap_or("none")
    let res = child.wait(1000)

    let sleeper: ChildProc = proc.spawn("sh", ["-c", "sleep 10"])
    sleeper.kill()

    let sigs = os.signal_chan(["SIGUSR1"])
    let _k = proc.run("sh", ["-c", "kill -USR1 " + str(os.pid())])
    let sig = sigs.recv(1000).unwrap_or("none")
    sigs.close()

    print(str(has_pid) + "|" + got_sel + "|" + got_err + "|" + str(res) + "|" + sig)
}
"#;
    fs::write(&src_path, src).expect("write sig_child_parity.mr");

    let interp = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .expect("run mora interpreter");
    assert!(
        interp.status.success(),
        "interpreter failed: {}",
        String::from_utf8_lossy(&interp.stderr)
    );

    let build = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args([
            "build",
            "--native",
            "-o",
            bin_path.to_str().unwrap(),
            src_path.to_str().unwrap(),
        ])
        .output()
        .expect("build native binary");
    assert!(
        build.status.success(),
        "native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );

    let native = Command::new(&bin_path)
        .output()
        .expect("run native binary");
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        String::from_utf8_lossy(&interp.stdout)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        "true|out:hello|err:hello|0|SIGUSR1\n"
    );
}

#[test]
fn p47_native_aot_http_download_range_bytes_and_multipart_parity() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind http test server");
    let addr = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();

    let stop = Arc::new(AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop);
    let srv_handle = std::thread::spawn(move || {
        let payload = b"0123456789ABCDEF";
        let bin_payload: &[u8] = b"\x00MORA\x00\xff\x7fBIN\x00";

        while !stop_srv.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    stream
                        .set_read_timeout(Some(std::time::Duration::from_secs(2)))
                        .ok();
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let mut hdr_end = None;
                    while let Ok(n) = stream.read(&mut tmp) {
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            hdr_end = Some(pos + 4);
                            break;
                        }
                    }
                    let Some(hend) = hdr_end else {
                        continue;
                    };
                    let hdr_str = String::from_utf8_lossy(&buf[..hend]).to_string();
                    let mut lines = hdr_str.lines();
                    let req_line = lines.next().unwrap_or("");
                    let mut parts = req_line.split_whitespace();
                    let method = parts.next().unwrap_or("GET");
                    let path = parts.next().unwrap_or("/");
                    let mut cl: usize = 0;
                    let mut range_start: Option<usize> = None;
                    for line in lines {
                        if let Some((k, v)) = line.split_once(':') {
                            if k.eq_ignore_ascii_case("content-length") {
                                cl = v.trim().parse().unwrap_or(0);
                            } else if k.eq_ignore_ascii_case("range") {
                                if let Some(rest) = v.trim().strip_prefix("bytes=") {
                                    if let Some(s) = rest.split('-').next() {
                                        range_start = s.parse().ok();
                                    }
                                }
                            }
                        }
                    }
                    while buf.len() - hend < cl {
                        match stream.read(&mut tmp) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => buf.extend_from_slice(&tmp[..n]),
                        }
                    }
                    let req_body = &buf[hend..hend + cl.min(buf.len() - hend)];

                    match (method, path) {
                        ("GET", "/file") => {
                            if let Some(start) = range_start {
                                if start >= payload.len() {
                                    let resp = format!(
                                        "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                                        payload.len()
                                    );
                                    let _ = stream.write_all(resp.as_bytes());
                                } else {
                                    let slice = &payload[start..];
                                    let resp = format!(
                                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                        start,
                                        payload.len() - 1,
                                        payload.len(),
                                        slice.len()
                                    );
                                    let _ = stream.write_all(resp.as_bytes());
                                    let _ = stream.write_all(slice);
                                }
                            } else {
                                let resp = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    payload.len()
                                );
                                let _ = stream.write_all(resp.as_bytes());
                                let _ = stream.write_all(payload);
                            }
                        }
                        ("GET", "/bin") => {
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                bin_payload.len()
                            );
                            let _ = stream.write_all(resp.as_bytes());
                            let _ = stream.write_all(bin_payload);
                        }
                        ("POST", "/echo") => {
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                req_body.len()
                            );
                            let _ = stream.write_all(resp.as_bytes());
                            let _ = stream.write_all(req_body);
                        }
                        _ => {
                            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });

    let dir = TempDirGuard::new("p47_http_bin");
    let src_path = dir.file("http_bin_parity.mr");
    let bin_path = exe_file(&dir, "http_bin_parity_bin");
    let dl_interp = dir.file("dl_interp.bin");
    let dl_native = dir.file("dl_native.bin");

    let make_src = |dl_path: &std::path::Path| {
        format!(
            r#"fn main() {{
    let base = "http://{addr}"
    let dl_path = "{dl}"

    // 1. Seed partial file (6 bytes), then resume -> 206 appends remaining 10 bytes = 16
    fs.write(dl_path, "012345")
    let sz1 = http.download(base + "/file", dl_path, {{"X-Test": "1"}}, true)
    // 2. Resume again at 16 bytes -> 416 returns existing 16
    let sz2 = http.download(base + "/file", dl_path, {{"X-Test": "1"}}, true)
    let dl_content = fs.read(dl_path)

    // 3. Binary GET containing NUL bytes
    let bin = http.get_bytes(base + "/bin")

    // 4. Multipart encode -> POST /echo -> multipart parse
    let fields: map[str, str] = {{"alpha": "hello", "beta": "world"}}
    let files: map[str, Bytes] = {{"payload": bin}}
    let mp = http.multipart_encode("MORA-BOUNDARY", fields, files)
    let echoed = http.post_bytes(base + "/echo", mp, "multipart/form-data; boundary=MORA-BOUNDARY")
    let parsed = http.multipart_parse("MORA-BOUNDARY", echoed)

    print(
        str(sz1) + "|" + str(sz2) + "|" + dl_content + "|" +
        str(bin.len()) + "|" +
        parsed["alpha"].to_str() + "|" + parsed["beta"].to_str() + "|" +
        str(parsed["payload"].len()) + "|" + str(parsed["payload"] == bin)
    )
}}"#,
            addr = addr,
            dl = dl_path.to_string_lossy().replace('\\', "/")
        )
    };

    fs::write(&src_path, make_src(&dl_interp)).expect("write interp src");
    let interp = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .expect("run mora interpreter");
    assert!(
        interp.status.success(),
        "interpreter failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&interp.stdout),
        String::from_utf8_lossy(&interp.stderr)
    );

    fs::write(&src_path, make_src(&dl_native)).expect("write native src");
    let build = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args([
            "build",
            "--native",
            "-o",
            bin_path.to_str().unwrap(),
            src_path.to_str().unwrap(),
        ])
        .output()
        .expect("build native binary");
    assert!(
        build.status.success(),
        "native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );

    let native = Command::new(&bin_path)
        .output()
        .expect("run native binary");
    stop.store(true, Ordering::Relaxed);
    let _ = srv_handle.join();

    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        String::from_utf8_lossy(&interp.stdout)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        "16|16|0123456789ABCDEF|12|hello|world|12|true\n"
    );
}

#[test]
fn p48_native_aot_http_sse_streaming_parity() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind sse test server");
    let addr = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();

    let stop = Arc::new(AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop);
    let srv_handle = std::thread::spawn(move || {
        let send_chunk = |stream: &mut std::net::TcpStream, data: &[u8]| {
            let hdr = format!("{:x}\r\n", data.len());
            let _ = stream.write_all(hdr.as_bytes());
            let _ = stream.write_all(data);
            let _ = stream.write_all(b"\r\n");
            let _ = stream.flush();
        };
        while !stop_srv.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    stream
                        .set_read_timeout(Some(std::time::Duration::from_secs(2)))
                        .ok();
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 2048];
                    while let Ok(n) = stream.read(&mut tmp) {
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                            break;
                        }
                    }
                    let resp_hdr = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
                    let _ = stream.write_all(resp_hdr.as_bytes());
                    let _ = stream.flush();

                    send_chunk(
                        &mut stream,
                        b"\xEF\xBB\xBF: comment ignored\r\nid: 42\r\nretry: 1500\r\nevent: token\r\ndata: hello\r\ndata: world\r\n\r\n",
                    );
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    send_chunk(&mut stream, b"data: second\n\n");
                    let _ = stream.write_all(b"0\r\n\r\n");
                    let _ = stream.flush();
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });

    let dir = TempDirGuard::new("p48_http_sse");
    let src_path = dir.file("http_sse_parity.mr");
    let bin_path = exe_file(&dir, "http_sse_parity_bin");

    let src = format!(
        r#"fn main() {{
    let ch = http.sse("http://{addr}/stream", {{"Authorization": "Bearer test"}}, "{{\"q\":1}}", "POST")
    var out = ""
    var count = 0
    while count < 3 {{
        select {{
            ch.recv() => ev {{
                match ev {{
                    Some(m) => {{
                        var r = "-"
                        if m.has("retry") {{ r = m["retry"] }}
                        out = out + m["event"] + ":" + m["data"] + ":" + m["id"] + ":" + r + ";"
                        count = count + 1
                    }},
                    None => {{
                        out = out + "EOF"
                        count = 3
                    }}
                }}
            }}
        }}
    }}
    ch.close()
    print(out)
}}"#,
        addr = addr
    );
    fs::write(&src_path, &src).expect("write http_sse_parity.mr");

    let interp = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .expect("run mora interpreter");
    assert!(
        interp.status.success(),
        "interpreter failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&interp.stdout),
        String::from_utf8_lossy(&interp.stderr)
    );

    let build = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args([
            "build",
            "--native",
            "-o",
            bin_path.to_str().unwrap(),
            src_path.to_str().unwrap(),
        ])
        .output()
        .expect("build native binary");
    assert!(
        build.status.success(),
        "native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );

    let native = Command::new(&bin_path)
        .output()
        .expect("run native binary");
    stop.store(true, Ordering::Relaxed);
    let _ = srv_handle.join();

    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        String::from_utf8_lossy(&interp.stdout)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        "token:hello\nworld:42:1500;message:second:42:-;EOF\n"
    );
}

#[test]
fn p49_native_aot_kdf_and_binary_stdio_parity() {
    use std::io::Write;
    use std::process::Stdio;

    let dir = TempDirGuard::new("p49_kdf_stdio");
    let src_path = dir.file("kdf_stdio_parity.mr");
    let bin_path = exe_file(&dir, "kdf_stdio_parity_bin");

    let src = r#"fn main() {
    let frame1 = io.read_exact(6)
    let frame2 = io.read_exact(4)
    let eof_frame = io.read_exact(4)
    match frame1 {
        Some(b) => { let _ = io.write_bytes(b) },
        None => {},
    }
    match frame2 {
        Some(b) => { let _ = io.write_bytes(b) },
        None => {},
    }
    let eof_ok = eof_frame.is_none()

    let ikm = bytes.from_hex("0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b")
    let salt = bytes.from_hex("000102030405060708090a0b0c")
    let info = bytes.from_hex("f0f1f2f3f4f5f6f7f8f9")
    let hk = crypto.hkdf_sha256(ikm, salt, info, 42)
    let pb = crypto.pbkdf2_sha256(bytes.from_str("password"), bytes.from_str("salt"), 2, 32)
    let sc = crypto.scrypt(bytes.from_str(""), bytes.from_str(""), 16, 1, 1, 64)

    let meta = bytes.from_str("|" + str(eof_ok) + "|" + hk.to_hex() + "|" + pb.to_hex() + "|" + sc.to_hex() + "\n")
    let _ = io.write_bytes(meta)
}
"#;
    fs::write(&src_path, src).expect("write kdf_stdio_parity.mr");

    let stdin_payload: &[u8] = b"\x01\x00\x02\x00\x03\xffABCD";

    let mut interp_child = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args(["run", src_path.to_str().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mora interpreter");
    interp_child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin_payload)
        .unwrap();
    let interp = interp_child.wait_with_output().unwrap();
    assert!(
        interp.status.success(),
        "interpreter failed: {}",
        String::from_utf8_lossy(&interp.stderr)
    );

    let build = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args([
            "build",
            "--native",
            "-o",
            bin_path.to_str().unwrap(),
            src_path.to_str().unwrap(),
        ])
        .output()
        .expect("build native binary");
    assert!(
        build.status.success(),
        "native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );

    let mut native_child = Command::new(&bin_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn native binary");
    native_child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin_payload)
        .unwrap();
    let native = native_child.wait_with_output().unwrap();
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    assert_eq!(native.stdout, interp.stdout);
    let expected_tail = b"|true|3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865|ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43|77d6576238657b203b19ca42c18a0497f16b4844e3074ae8dfdffa3fede21442fcd0069ded0948f8326a753a0fc81f17e8d3e0fb2e0d3628cf35e20c38d18906\n";
    let mut expected = Vec::from(stdin_payload);
    expected.extend_from_slice(expected_tail);
    assert_eq!(native.stdout, expected);
}

#[test]
fn p50_native_aot_net_tcp_udp_and_select_parity() {
    let dir = TempDirGuard::new("p50_net_parity");
    let src_path = dir.file("net_parity.mr");
    let bin_path = exe_file(&dir, "net_parity_bin");

    let src = r#"fn tcp_client(addr: str) -> i64 {
    let cli = net.tcp_connect(addr)
    let _ = cli.write("hello tcp\n")
    let reply = cli.read_line().unwrap_or("none")
    let _ = cli.write_bytes(bytes.from_hex("00aabb"))
    let echo = cli.read_exact(3)
    let ok_bin = match echo {
        Some(b) => b.to_hex(),
        None => "none",
    }
    let has_addrs = (cli.local_addr().len() > 0) && (cli.peer_addr().len() > 0)
    cli.close()
    if reply == "ack:hello tcp" && ok_bin == "00aabb" && has_addrs {
        return 1
    }
    return 0
}

fn main() {
    let srv = net.tcp_listen("127.0.0.1:0")
    let addr = srv.local_addr()
    let t = spawn tcp_client(addr)

    var srv_line = ""
    var srv_bin = ""
    select {
        srv.accept() => c_opt {
            match c_opt {
                Some(conn) => {
                    select {
                        conn.read_line() => ln {
                            srv_line = ln.unwrap_or("eof")
                        }
                    }
                    let _ = conn.write("ack:" + srv_line + "\n")
                    let b = conn.read_exact(3)
                    match b {
                        Some(raw) => {
                            srv_bin = raw.to_hex()
                            let _ = conn.write_bytes(raw)
                        },
                        None => { srv_bin = "none" },
                    }
                    conn.close()
                },
                None => {},
            }
        }
    }
    let cli_ok = join(t)
    srv.close()

    let u1 = net.udp_bind("127.0.0.1:0")
    let u2 = net.udp_bind("127.0.0.1:0")
    let sent = u1.send_to(bytes.from_str("udp-ping"), u2.local_addr())
    let r = u2.recv(64)
    let udp_msg = match r {
        Some(b) => b.to_str(),
        None => "none",
    }
    let peer_ok = u2.last_peer() == u1.local_addr()
    u1.close()
    u2.close()

    print(str(cli_ok) + "|" + srv_line + "|" + srv_bin + "|" + str(sent) + "|" + udp_msg + "|" + str(peer_ok))
}
"#;
    fs::write(&src_path, src).expect("write net_parity.mr");

    let interp = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .expect("run mora interpreter");
    assert!(
        interp.status.success(),
        "interpreter failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&interp.stdout),
        String::from_utf8_lossy(&interp.stderr)
    );

    let build = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args([
            "build",
            "--native",
            "-o",
            bin_path.to_str().unwrap(),
            src_path.to_str().unwrap(),
        ])
        .output()
        .expect("build native binary");
    assert!(
        build.status.success(),
        "native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );

    let native = Command::new(&bin_path)
        .output()
        .expect("run native binary");
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        String::from_utf8_lossy(&interp.stdout)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        "1|hello tcp|00aabb|8|udp-ping|true\n"
    );
}

#[test]
fn p51_native_aot_ws_client_server_and_select_parity() {
    let dir = TempDirGuard::new("p51_ws_parity");
    let src_path = dir.file("ws_parity.mr");
    let bin_path = exe_file(&dir, "ws_parity_bin");

    let src = r#"fn ws_client(addr: str) -> i64 {
    let cli = ws.connect("ws://" + addr + "/ws", {"X-Test": "mora"})
    cli.ping(bytes.from_str("p"))
    cli.send_text("hello ws")
    let r1 = cli.recv_text().unwrap_or("none")
    cli.send_bytes(bytes.from_hex("00ff10"))
    let r2 = match cli.recv() {
        Some(b) => b.to_hex(),
        None => "none",
    }
    cli.close()
    if r1 == "echo:hello ws" && r2 == "00ff10" {
        return 1
    }
    return 0
}

fn main() {
    let srv = ws.listen("127.0.0.1:0")
    let t = spawn ws_client(srv.local_addr())

    var msg1 = ""
    var msg2 = ""
    select {
        srv.accept() => c_opt {
            match c_opt {
                Some(conn) => {
                    select {
                        conn.recv() => f1 {
                            match f1 {
                                Some(b) => { msg1 = b.to_str() },
                                None => { msg1 = "eof" },
                            }
                        }
                    }
                    conn.send_text("echo:" + msg1)
                    let f2 = conn.recv()
                    match f2 {
                        Some(b) => {
                            msg2 = b.to_hex()
                            conn.send_bytes(b)
                        },
                        None => { msg2 = "eof" },
                    }
                    conn.close()
                },
                None => {},
            }
        }
    }
    let ok = join(t)
    srv.close()
    print(str(ok) + "|" + msg1 + "|" + msg2)
}
"#;
    fs::write(&src_path, src).expect("write ws_parity.mr");

    let interp = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .expect("run mora interpreter");
    assert!(
        interp.status.success(),
        "interpreter failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&interp.stdout),
        String::from_utf8_lossy(&interp.stderr)
    );

    let build = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args([
            "build",
            "--native",
            "-o",
            bin_path.to_str().unwrap(),
            src_path.to_str().unwrap(),
        ])
        .output()
        .expect("build native binary");
    assert!(
        build.status.success(),
        "native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );

    let native = Command::new(&bin_path)
        .output()
        .expect("run native binary");
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        String::from_utf8_lossy(&interp.stdout)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        "1|hello ws|00ff10\n"
    );
}

#[test]
fn p52_native_aot_aes_cbc_and_stateful_http_parity() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let tmp = TempDirGuard::new("mora_aes_cbc_http_ex");
    let src_path = tmp.file("aes_cbc_http_ex.mr");
    let bin_path = tmp.file("aes_cbc_http_ex_bin");

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind test http server");
    let port = listener.local_addr().unwrap().port();

    let server_handle = std::thread::spawn(move || {
        for _ in 0..4 {
            let (mut stream, _) = listener.accept().expect("accept client");
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let first_line = req.lines().next().unwrap_or("");
            if first_line.starts_with("GET http://example.local/via-proxy ") {
                let resp = "HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\nproxied!";
                let _ = stream.write_all(resp.as_bytes());
            } else {
                let resp = "HTTP/1.1 302 Found\r\nLocation: /next\r\nSet-Cookie: sid=abc123; Path=/; HttpOnly\r\nContent-Length: 4\r\nConnection: close\r\n\r\n302!";
                let _ = stream.write_all(resp.as_bytes());
            }
        }
    });

    let src = format!(
        r#"
fn main() {{
    let k128 = bytes.from_str("0123456789abcdef")
    let k256 = bytes.from_str("0123456789abcdef0123456789abcdef")
    let iv = bytes.from_str("abcdef0123456789")
    let msg = "hello aes-cbc-1234567890!"
    let ct1 = crypto.aes_cbc_encrypt(k128, iv, bytes.from_str(msg))
    let pt1_opt = crypto.aes_cbc_decrypt(k128, iv, ct1)
    var pt1 = ""
    match pt1_opt {{
        Some(b) => {{ pt1 = b.to_str() }},
        None => {{ pt1 = "err1" }},
    }}
    let ct2 = crypto.aes_cbc_encrypt(k256, iv, bytes.from_str("aes256"))
    let pt2_opt = crypto.aes_cbc_decrypt(k256, iv, ct2)
    var pt2 = ""
    match pt2_opt {{
        Some(b) => {{ pt2 = b.to_str() }},
        None => {{ pt2 = "err2" }},
    }}
    var bad_tag = "ok"
    match crypto.aes_cbc_decrypt(k128, iv, bytes.from_str("short")) {{
        Some(_b) => {{ bad_tag = "unexpected" }},
        None => {{ bad_tag = "bad_pad" }},
    }}
    let r1 = http.request_ex("GET", "http://127.0.0.1:{port}/login", {{"X-Test": "1"}}, "", {{"follow_redirects": "false", "timeout_ms": "5000"}})
    let raw_sc = r1.headers["set-cookie"]
    let ck1 = http.parse_cookies(raw_sc)
    let sid = ck1["sid"]
    let chdr = http.cookie_header({{"a": "1", "b": "2"}})
    let ck2 = http.parse_cookies(chdr)
    let r2 = http.request_ex("GET", "http://example.local/via-proxy", {{"X-Test": "2"}}, "", {{"proxy": "http://127.0.0.1:{port}", "timeout_ms": "5000"}})
    print(pt1 + "|" + pt2 + "|" + bad_tag + "|" + str(r1.status) + "|" + r1.body + "|" + sid + "|" + ck2["a"] + "|" + ck2["b"] + "|" + str(r2.status) + "|" + r2.body)
}}
"#,
        port = port
    );
    fs::write(&src_path, src).expect("write aes_cbc_http_ex.mr");

    let interp = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .expect("run mora interpreter");
    assert!(
        interp.status.success(),
        "interpreter failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&interp.stdout),
        String::from_utf8_lossy(&interp.stderr)
    );

    let build = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args([
            "build",
            "--native",
            "-o",
            bin_path.to_str().unwrap(),
            src_path.to_str().unwrap(),
        ])
        .output()
        .expect("build native binary");
    assert!(
        build.status.success(),
        "native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );

    let native = Command::new(&bin_path)
        .output()
        .expect("run native binary");
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    server_handle.join().expect("server thread");

    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        String::from_utf8_lossy(&interp.stdout)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        "hello aes-cbc-1234567890!|aes256|bad_pad|302|302!|abc123|1|2|200|proxied!\n"
    );
}

#[test]
fn p53_native_aot_http_sse_server_and_socks5_parity() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    let target_listener = TcpListener::bind("127.0.0.1:0").expect("bind target");
    let target_port = target_listener.local_addr().unwrap().port();
    target_listener.set_nonblocking(true).unwrap();

    let socks_listener = TcpListener::bind("127.0.0.1:0").expect("bind socks");
    let socks_port = socks_listener.local_addr().unwrap().port();
    socks_listener.set_nonblocking(true).unwrap();

    let stop = Arc::new(AtomicBool::new(false));
    let stop_t = stop.clone();
    let t_handle = std::thread::spawn(move || {
        while !stop_t.load(Ordering::Relaxed) {
            match target_listener.accept() {
                Ok((mut s, _)) => {
                    let _ = s.set_nonblocking(false);
                    let mut buf = [0u8; 2048];
                    let n = s.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    if req.starts_with("GET /upstream-sse ") {
                        let body = "event: up\ndata: u1\n\ndata: u2\n\n";
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = s.write_all(resp.as_bytes());
                    } else {
                        let body = "socks5-ok";
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = s.write_all(resp.as_bytes());
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });

    let stop_s = stop.clone();
    let s_handle = std::thread::spawn(move || {
        while !stop_s.load(Ordering::Relaxed) {
            match socks_listener.accept() {
                Ok((mut c, _)) => {
                    let _ = c.set_nonblocking(false);
                    let mut g = [0u8; 3];
                    if c.read_exact(&mut g).is_err() || g[0] != 0x05 {
                        continue;
                    }
                    let _ = c.write_all(&[0x05, 0x00]);
                    let mut hdr = [0u8; 4];
                    if c.read_exact(&mut hdr).is_err() {
                        continue;
                    }
                    let host = match hdr[3] {
                        0x03 => {
                            let mut lb = [0u8; 1];
                            if c.read_exact(&mut lb).is_err() {
                                continue;
                            }
                            let mut hb = vec![0u8; lb[0] as usize];
                            if c.read_exact(&mut hb).is_err() {
                                continue;
                            }
                            String::from_utf8_lossy(&hb).into_owned()
                        }
                        0x01 => {
                            let mut ip = [0u8; 4];
                            if c.read_exact(&mut ip).is_err() {
                                continue;
                            }
                            format!("{}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3])
                        }
                        _ => continue,
                    };
                    let mut pb = [0u8; 2];
                    if c.read_exact(&mut pb).is_err() {
                        continue;
                    }
                    let port = u16::from_be_bytes(pb);
                    if let Ok(mut up) = std::net::TcpStream::connect((host.as_str(), port)) {
                        let _ = c.write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0, 0]);
                        let mut c2 = c.try_clone().unwrap();
                        let mut u2 = up.try_clone().unwrap();
                        let t1 = std::thread::spawn(move || {
                            let _ = std::io::copy(&mut c2, &mut up);
                            let _ = up.shutdown(std::net::Shutdown::Write);
                        });
                        let _ = std::io::copy(&mut u2, &mut c);
                        let _ = c.shutdown(std::net::Shutdown::Write);
                        let _ = t1.join();
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });

    let srv_port = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };

    let dir = TempDirGuard::new("p53_native_aot");
    let src_path = dir.file("p53_sse_socks5.mr");
    let bin_path = exe_file(&dir, "p53_sse_socks5");

    let src = format!(
        r#"
fn produce_direct(ch: chan[map[str, str]]) -> i64 {{
    ch.send({{"event": "tick", "id": "1", "data": "d1"}})
    ch.send({{"data": "d2"}})
    ch.close()
    return 0
}}

fn forward_sse(up: chan[map[str, str]], out_ch: chan[map[str, str]]) -> i64 {{
    while true {{
        match up.recv() {{
            Some(ev) => {{ out_ch.send(ev) }},
            None => {{ break }},
        }}
    }}
    out_ch.close()
    return 0
}}

fn handler(req: Request) -> Response {{
    if req.path == "/stream" {{
        let ch: chan[map[str, str]] = chan(8)
        let _t = spawn produce_direct(ch)
        return http.sse_response(ch, 200, {{"X-Stream": "live"}})
    }}
    if req.path == "/proxy-sse" {{
        let up = http.sse("http://127.0.0.1:{target_port}/upstream-sse", {{"X-Test": "1"}})
        let out_ch: chan[map[str, str]] = chan(8)
        let _t = spawn forward_sse(up, out_ch)
        return http.sse_response(out_ch)
    }}
    return http.response(200, "text/plain", "healthy")
}}

fn serve_bg(addr: str) -> i64 {{
    http.serve(addr, handler)
    return 0
}}

fn main() {{
    let rx = http.request_ex("GET", "http://127.0.0.1:{target_port}/target", {{"X-Test": "1"}}, "", {{"proxy": "socks5://127.0.0.1:{socks_port}", "timeout_ms": "5000"}})
    let _srv = spawn serve_bg("127.0.0.1:{srv_port}")
    time.sleep_ms(120)

    let ev1 = http.sse("http://127.0.0.1:{srv_port}/stream", {{"X-Test": "1"}})
    var s1 = ""
    while true {{
        match ev1.recv() {{
            Some(m) => {{ s1 = s1 + m.get("event", "message") + ":" + m.get("data", "") + ";" }},
            None => {{ break }},
        }}
    }}

    let ev2 = http.sse("http://127.0.0.1:{srv_port}/proxy-sse", {{"X-Test": "1"}})
    var s2 = ""
    while true {{
        match ev2.recv() {{
            Some(m) => {{ s2 = s2 + m.get("event", "message") + ":" + m.get("data", "") + ";" }},
            None => {{ break }},
        }}
    }}

    let h = http.request("GET", "http://127.0.0.1:{srv_port}/health")
    print(str(rx.status) + "|" + rx.body + "|" + s1 + "|" + s2 + "|" + str(h.status) + "|" + h.body)
    os.exit(0)
}}
"#,
        target_port = target_port,
        socks_port = socks_port,
        srv_port = srv_port
    );
    fs::write(&src_path, src).expect("write p53_sse_socks5.mr");

    let interp = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .expect("run mora interpreter");
    assert!(
        interp.status.success(),
        "interpreter failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&interp.stdout),
        String::from_utf8_lossy(&interp.stderr)
    );

    let build = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args([
            "build",
            "--native",
            "-o",
            bin_path.to_str().unwrap(),
            src_path.to_str().unwrap(),
        ])
        .output()
        .expect("build native binary");
    assert!(
        build.status.success(),
        "native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );

    let native = Command::new(&bin_path)
        .output()
        .expect("run native binary");
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    stop.store(true, Ordering::Relaxed);
    let _ = t_handle.join();
    let _ = s_handle.join();

    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        String::from_utf8_lossy(&interp.stdout)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        "200|socks5-ok|tick:d1;message:d2;|up:u1;message:u2;|200|healthy\n"
    );
}

#[test]
fn p54_native_aot_argon2id_and_p256_parity() {
    let dir = TempDirGuard::new("p54_argon2_p256");
    let src_path = dir.file("p54_crypto.mr");
    let bin_path = exe_file(&dir, "p54_crypto");

    let src = r#"
fn main() {
    let dk = crypto.argon2id(bytes.from_str("password"), bytes.from_str("somesalt"), 32, 2, 1, 32)
    let priv_vec = "c9afa9d845ba75166b5c215767b1d6934e50c3db36e89b127b8a622b120f6721"
    let pub_vec = "0460fed4ba255a9d31c961eb74c6356d68c049b8923b61fa6ce669622e60f29fb67903fe1008b8bc99a41ae9e95628bc64f2f1b20c2d7e9f5177a3c294d4462299"
    let sig = crypto.p256_sign(priv_vec, bytes.from_str("sample"))
    let ok1 = crypto.p256_verify(pub_vec, bytes.from_str("sample"), sig)
    let ok2 = crypto.p256_verify(pub_vec, bytes.from_str("tamper"), sig)

    let k1 = crypto.p256_keypair()
    let k2 = crypto.p256_keypair()
    let s1 = crypto.p256_sign(k1["private"], bytes.from_str("mora"))
    let ok3 = crypto.p256_verify(k1["public"], bytes.from_str("mora"), s1)
    let e1 = crypto.p256_ecdh(k1["private"], k2["public"])
    let e2 = crypto.p256_ecdh(k2["private"], k1["public"])

    print(dk.to_hex() + "|" + sig.to_hex() + "|" + str(ok1) + "|" + str(ok2) + "|" + str(ok3) + "|" + str(e1 == e2) + "|" + str(len(e1)))
}
"#;
    fs::write(&src_path, src).expect("write p54_crypto.mr");

    let interp = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .expect("run mora interpreter");
    assert!(
        interp.status.success(),
        "interpreter failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&interp.stdout),
        String::from_utf8_lossy(&interp.stderr)
    );

    let build = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args([
            "build",
            "--native",
            "-o",
            bin_path.to_str().unwrap(),
            src_path.to_str().unwrap(),
        ])
        .output()
        .expect("build native binary");
    assert!(
        build.status.success(),
        "native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );

    let native = Command::new(&bin_path)
        .output()
        .expect("run native binary");
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    let n_out = String::from_utf8_lossy(&native.stdout);
    let i_out = String::from_utf8_lossy(&interp.stdout);
    assert_eq!(n_out, i_out);
    assert!(
        n_out.ends_with("|efd48b2aacb6a8fd1140dd9cd45e81d69d2c877b56aaf991c34d0ea84eaf3716f7cb1c942d657c41d436c7a1b6e29f65f3e900dbb9aff4064dc4ab2f843acda8|true|false|true|true|32\n"),
        "unexpected output: {}",
        n_out
    );
}

#[test]
fn p55_native_aot_term_fs_watch_and_walk_parallel_parity() {
    let dir = TempDirGuard::new("p55_term_fs");
    let walk_dir = dir.file("walk_root");
    let sub_dir = walk_dir.join("sub");
    fs::create_dir_all(&sub_dir).unwrap();
    fs::write(walk_dir.join("a.txt"), "a").unwrap();
    fs::write(sub_dir.join("b.txt"), "b").unwrap();

    let watch_dir = dir.file("watch_root");
    fs::create_dir_all(&watch_dir).unwrap();

    let src_path = dir.file("p55.mr");
    let bin_path = exe_file(&dir, "p55_native");

    let walk_lit = walk_dir.to_string_lossy().replace('\\', "/");
    let watch_lit = watch_dir.to_string_lossy().replace('\\', "/");

    let src = format!(
        r#"
fn trigger_create(dir: str) -> i64 {{
    time.sleep_ms(60)
    fs.write(dir + "/created.txt", "hello")
    return 0
}}

fn main() {{
    let _tty = term.is_tty()
    let sz = term.size()
    let ev_none = term.read_event(5)
    let walked = fs.walk_parallel("{walk_lit}", 4)

    let events = fs.watch("{watch_lit}")
    let t = spawn trigger_create("{watch_lit}")
    var got_kind = "none"
    select {{
        events.recv() => ev {{
            match ev {{
                Some(m) => {{ got_kind = m["kind"] }},
                None => {{ got_kind = "closed" }},
            }}
        }},
        timeout(2000) => {{
            got_kind = "timeout"
        }},
    }}
    let _ = join(t)
    events.close()

    print(str(len(sz)) + "|" + str(sz[0] > 0) + "|" + str(sz[1] > 0) + "|" + str(ev_none.is_none()) + "|" + str(len(walked)) + "|" + got_kind)
}}
"#,
        walk_lit = walk_lit,
        watch_lit = watch_lit
    );
    fs::write(&src_path, src).expect("write p55.mr");

    let interp = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .expect("run mora interpreter");
    assert!(
        interp.status.success(),
        "interpreter failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&interp.stdout),
        String::from_utf8_lossy(&interp.stderr)
    );

    let _ = fs::remove_file(watch_dir.join("created.txt"));

    let build = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args([
            "build",
            "--native",
            "-o",
            bin_path.to_str().unwrap(),
            src_path.to_str().unwrap(),
        ])
        .output()
        .expect("build native binary");
    assert!(
        build.status.success(),
        "native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );

    let native = Command::new(&bin_path)
        .output()
        .expect("run native binary");
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        String::from_utf8_lossy(&interp.stdout)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        "2|true|true|true|2|create\n"
    );
}

#[cfg(unix)]
#[test]
fn p56_native_aot_pty_and_select_parity() {
    let dir = TempDirGuard::new("p56_pty_select");
    let src_path = dir.file("p56.mr");
    let bin_path = exe_file(&dir, "p56_native");

    let src = r#"
fn main() {
    let p = pty.spawn("sh", ["-c", "echo pty_ready; read line; echo got:$line; exit 0"], 80, 24)
    let pid_ok = pty.pid(p) > 0
    var res_ok = false
    let out = pty.output(p)

    var saw_ready = false
    var saw_got = false
    var sent = false
    var steps = 0
    while steps < 20 {
        steps = steps + 1
        select {
            out.recv() => chunk {
                match chunk {
                    Some(b) => {
                        let s = b.to_str()
                        if str.contains(s, "pty_ready") {
                            saw_ready = true
                            if !sent {
                                res_ok = pty.resize(p, 100, 30)
                                let _ = pty.write_str(p, "mora\n")
                                sent = true
                            }
                        }
                        if str.contains(s, "got:mora") {
                            saw_got = true
                            steps = 20
                        }
                    },
                    None => { steps = 20 },
                }
            },
            timeout(1500) => {
                steps = 20
            },
        }
    }
    let ec = pty.wait(p, 2000)
    out.close()
    pty.close(p)
    print(str(pid_ok) + "|" + str(res_ok) + "|" + str(saw_ready) + "|" + str(saw_got) + "|" + str(ec))
}
"#;
    fs::write(&src_path, src).expect("write p56.mr");

    let interp = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .expect("run mora interpreter");
    assert!(
        interp.status.success(),
        "interpreter failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&interp.stdout),
        String::from_utf8_lossy(&interp.stderr)
    );

    let build = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args([
            "build",
            "--native",
            "-o",
            bin_path.to_str().unwrap(),
            src_path.to_str().unwrap(),
        ])
        .output()
        .expect("build native binary");
    assert!(
        build.status.success(),
        "native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );

    let native = Command::new(&bin_path)
        .output()
        .expect("run native binary");
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        String::from_utf8_lossy(&interp.stdout)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        "true|true|true|true|0\n"
    );
}

#[test]
fn p57_native_aot_sys_hardware_mmap_safetensors_and_bpe_parity() {
    let dir = TempDirGuard::new("p57_sys_ai");
    let st_path = dir.file("weights.safetensors");
    let src_path = dir.file("p57.mr");
    let bin_path = exe_file(&dir, "p57_native");

    let st_lit = st_path.to_string_lossy().replace('\\', "/");

    let src = format!(
        r#"
fn main() {{
    let hw = sys.hardware()
    let dtypes = {{"w": "U8"}}
    let shapes = {{"w": [4]}}
    let tensors = {{"w": bytes.from_list([10, 20, 30, 40])}}
    safetensors.save("{st_lit}", dtypes, shapes, tensors)
    let hdr = safetensors.read_header("{st_lit}")
    let mapped = fs.mmap("{st_lit}")
    let wb = safetensors.load_bytes("{st_lit}", "w")

    let vocab = {{"h": 0, "e": 1, "l": 2, "o": 3, "he": 4, "hel": 5, "lo": 6, "hello": 7}}
    let merges = ["h e", "he l", "l o", "hel lo"]
    let ids = tok.encode("hello", vocab, merges)
    let dec = tok.decode(ids, vocab)

    print(hw["os"] + "|" + hw["arch"] + "|" + hw["cpu_cores"] + "|" + hw["ram_mb"] + "|" + str(str.contains(hdr, "data_offsets")) + "|" + str(len(mapped) > 8) + "|" + wb.to_hex() + "|" + str(ids) + "|" + dec)
}}
"#,
        st_lit = st_lit
    );
    fs::write(&src_path, src).expect("write p57.mr");

    let interp = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .expect("run mora interpreter");
    assert!(
        interp.status.success(),
        "interpreter failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&interp.stdout),
        String::from_utf8_lossy(&interp.stderr)
    );

    let build = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args([
            "build",
            "--native",
            "-o",
            bin_path.to_str().unwrap(),
            src_path.to_str().unwrap(),
        ])
        .output()
        .expect("build native binary");
    assert!(
        build.status.success(),
        "native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );

    let native = Command::new(&bin_path)
        .output()
        .expect("run native binary");
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    let n_out = String::from_utf8_lossy(&native.stdout);
    let i_out = String::from_utf8_lossy(&interp.stdout);
    assert_eq!(n_out, i_out);
    assert!(
        n_out.ends_with("|true|true|0a141e28|[7]|hello\n"),
        "unexpected output: {}",
        n_out
    );
}

#[test]
fn p58_native_aot_staticlib_dlopen_bytes_ptr_and_starters() {
    let dir = TempDirGuard::new("p58_staticlib_dlopen");
    let lib_mr = dir.file("mora_math_lib.mr");
    let lib_a = dir.file("libmora_math.a");
    let lib_h = dir.file("mora_math.h");
    let host_c = dir.file("host.c");
    let host_bin = exe_file(&dir, "host_app");

    fs::write(
        &lib_mr,
        r#"
fn add_mul(a: i64, b: i64) -> i64 {
    return (a + b) * 3
}
"#,
    )
    .unwrap();

    let bld_lib = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args([
            "build",
            "--staticlib",
            "--emit-header",
            lib_h.to_str().unwrap(),
            "-o",
            lib_a.to_str().unwrap(),
            lib_mr.to_str().unwrap(),
        ])
        .output()
        .expect("build staticlib");
    assert!(
        bld_lib.status.success(),
        "staticlib build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&bld_lib.stdout),
        String::from_utf8_lossy(&bld_lib.stderr)
    );
    assert!(lib_a.exists() && lib_h.exists());

    fs::write(
        &host_c,
        format!(
            r#"
#include <stdio.h>
#include "{}"
int main(void) {{
    printf("staticlib=%lld\n", (long long)mora_add_mul(4, 6));
    return 0;
}}
"#,
            lib_h.to_string_lossy().replace('\\', "/")
        ),
    )
    .unwrap();

    let link_host = if cfg!(windows) && std::env::var("MORA_CC").is_err() {
        if Command::new("cl").arg("/?").output().is_ok_and(|o| o.status.success()) {
            Command::new("cl")
                .arg("/nologo")
                .arg(&host_c)
                .arg(&lib_a)
                .arg(format!("/Fe:{}", host_bin.display()))
                .output()
                .expect("link host with cl")
        } else {
            let cc = std::env::var("MORA_CC").unwrap_or_else(|_| "cc".to_string());
            Command::new(&cc)
                .arg(&host_c)
                .arg(&lib_a)
                .arg("-lm")
                .arg("-lpthread")
                .arg("-o")
                .arg(&host_bin)
                .output()
                .expect("link host against staticlib")
        }
    } else {
        let cc = std::env::var("MORA_CC").unwrap_or_else(|_| "cc".to_string());
        Command::new(&cc)
            .arg(&host_c)
            .arg(&lib_a)
            .arg("-lm")
            .arg("-lpthread")
            .arg("-o")
            .arg(&host_bin)
            .output()
            .expect("link host against staticlib")
    };
    assert!(
        link_host.status.success(),
        "C host link failed: {}",
        String::from_utf8_lossy(&link_host.stderr)
    );
    let host_out = Command::new(&host_bin).output().expect("run host_app");
    assert!(host_out.status.success());
    assert_eq!(String::from_utf8_lossy(&host_out.stdout).trim(), "staticlib=30");

    // 2. ffi.dlopen / dlsym / dlclose + ffi.bytes_ptr / bytes_from_ptr parity
    let dl_mr = dir.file("p58_dl.mr");
    let dl_bin = exe_file(&dir, "p58_dl_native");
    let dl_lib = if cfg!(windows) { "ucrtbase.dll" } else { "" };
    fs::write(
        &dl_mr,
        format!(
            r#"
fn main() {{
    let b = bytes.from_str("mora-ffi")
    let p = ffi.bytes_ptr(b)
    let b2 = ffi.bytes_from_ptr(p, len(b))
    let h = ffi.dlopen("{}")
    let sym = ffi.dlsym(h, "strlen")
    let ok_sym = !ffi.is_null(sym)
    ffi.dlclose(h)
    print(str(!ffi.is_null(p)) + "|" + b2.to_str() + "|" + str(ok_sym))
}}
"#,
            dl_lib
        ),
    )
    .unwrap();

    let interp = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args(["run", dl_mr.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(interp.status.success(), "interp failed: {}", String::from_utf8_lossy(&interp.stderr));

    let bld_dl = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args(["build", "--native", "-o", dl_bin.to_str().unwrap(), dl_mr.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(bld_dl.status.success(), "native build failed: {}", String::from_utf8_lossy(&bld_dl.stderr));

    let native = Command::new(&dl_bin).output().unwrap();
    assert!(native.status.success());
    assert_eq!(String::from_utf8_lossy(&native.stdout), String::from_utf8_lossy(&interp.stdout));
    assert_eq!(String::from_utf8_lossy(&native.stdout), "true|mora-ffi|true\n");

    // 3. Verify all 6 official starter packages pass `mora check`
    for pkg in ["redis", "postgres", "treesitter", "ghostty_vt", "whisper", "ffmpeg"] {
        let pkg_path = format!("examples/packages/{}/main.mr", pkg);
        let chk = Command::new(env!("CARGO_BIN_EXE_mora"))
            .args(["check", &pkg_path])
            .output()
            .unwrap();
        assert!(
            chk.status.success(),
            "starter package {} failed check: {}",
            pkg,
            String::from_utf8_lossy(&chk.stderr)
        );
    }
}

#[test]
fn p59_native_aot_generics_and_traits_parity() {
    let dir = TempDirGuard::new("p59_generics_traits");
    let src_path = dir.file("generics_traits.mr");
    let bin_path = exe_file(&dir, "generics_traits_bin");

    fs::write(
        &src_path,
        r#"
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

fn render_pair[T: Printable](a: T, b: T) -> str {
    return a.render() + "&" + b.render()
}

fn main() {
    let u = User { name: "Mora" }
    let bi: Box[i64] = Box[i64]::new(42)
    let bu: Box[User] = Box[User] { value: u }
    let n: i64 = identity[i64](bi.get())
    let s: str = identity[str]("ok")
    let out = str(n) + "|" + s + "|" + bu.render() + "|" + render_pair[User](u, u)
    print(out)
}
"#,
    )
    .unwrap();

    let interp = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .expect("run mora interpreter");
    assert!(
        interp.status.success(),
        "interpreter failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&interp.stdout),
        String::from_utf8_lossy(&interp.stderr)
    );

    let build = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args([
            "build",
            "--native",
            "-o",
            bin_path.to_str().unwrap(),
            src_path.to_str().unwrap(),
        ])
        .output()
        .expect("build native binary");
    assert!(
        build.status.success(),
        "native build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );

    let native = Command::new(&bin_path)
        .output()
        .expect("run native binary");
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    let n_out = String::from_utf8_lossy(&native.stdout);
    let i_out = String::from_utf8_lossy(&interp.stdout);
    assert_eq!(n_out, i_out);
    assert_eq!(
        n_out,
        "42|ok|Box[User(Mora)]|User(Mora)&User(Mora)\n"
    );
}

#[test]
fn p61_tensor_reshape_permute_concat_split_parity() {
    let dir = std::env::temp_dir().join("mora_p61_tensor_ops");
    let _ = fs::create_dir_all(&dir);
    let mr_vm = dir.join("ops_vm.mr");
    let code_vm = r#"
fn main() {
    let t = json.parse("[[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]", f32[2, 3])
    let r = reshape(t, 3, 2)
    let p = permute(t, 1, 0)
    let c = concat(t, t, 0)
    print(str(r.shape) + "|" + str(p.shape) + "|" + str(c.shape) + "|" + str(sum(p)) + "|" + str(sum(c)))
}
"#;
    fs::write(&mr_vm, code_vm).unwrap();

    let interp = Command::new(mora_bin())
        .args(["run"])
        .arg(&mr_vm)
        .output()
        .unwrap();
    assert!(interp.status.success(), "interp failed: {}", String::from_utf8_lossy(&interp.stderr));

    let vm = Command::new(mora_bin())
        .args(["run", "--vm"])
        .arg(&mr_vm)
        .output()
        .unwrap();
    assert!(vm.status.success(), "vm failed: {}", String::from_utf8_lossy(&vm.stderr));

    let bin_vm = dir.join(format!("ops_vm{}", std::env::consts::EXE_SUFFIX));
    let build = Command::new(mora_bin())
        .args(["build"])
        .arg(&mr_vm)
        .arg("-o")
        .arg(&bin_vm)
        .arg("--native")
        .output()
        .unwrap();
    assert!(build.status.success(), "native build failed: {}", String::from_utf8_lossy(&build.stderr));

    let nat = Command::new(&bin_vm).output().unwrap();
    assert!(nat.status.success(), "native run failed: {}", String::from_utf8_lossy(&nat.stderr));

    let expected = "[3, 2]|[3, 2]|[4, 3]|21|42\n";
    assert_eq!(String::from_utf8_lossy(&interp.stdout), expected);
    assert_eq!(String::from_utf8_lossy(&vm.stdout), expected);
    assert_eq!(String::from_utf8_lossy(&nat.stdout), expected);

    let mr_split = dir.join("ops_split.mr");
    let code_split = r#"
fn main() {
    let t = json.parse("[[1.0, 2.0, 3.0, 4.0], [5.0, 6.0, 7.0, 8.0]]", f32[2, 4])
    let parts = split(t, 1, 2)
    print(str(len(parts)) + "|" + str(parts[0].shape) + "|" + str(sum(parts[0])) + "|" + str(sum(parts[1])))
}
"#;
    fs::write(&mr_split, code_split).unwrap();

    let sp_interp = Command::new(mora_bin())
        .args(["run"])
        .arg(&mr_split)
        .output()
        .unwrap();
    assert!(sp_interp.status.success(), "split interp failed: {}", String::from_utf8_lossy(&sp_interp.stderr));

    let bin_split = dir.join(format!("ops_split{}", std::env::consts::EXE_SUFFIX));
    let sp_build = Command::new(mora_bin())
        .args(["build"])
        .arg(&mr_split)
        .arg("-o")
        .arg(&bin_split)
        .arg("--native")
        .output()
        .unwrap();
    assert!(sp_build.status.success(), "split native build failed: {}", String::from_utf8_lossy(&sp_build.stderr));

    let sp_nat = Command::new(&bin_split).output().unwrap();
    assert!(sp_nat.status.success(), "split native run failed: {}", String::from_utf8_lossy(&sp_nat.stderr));

    let sp_expected = "2|[2, 2]|14|22\n";
    assert_eq!(String::from_utf8_lossy(&sp_interp.stdout), sp_expected);
    assert_eq!(String::from_utf8_lossy(&sp_nat.stdout), sp_expected);
}

#[test]
fn p64_win32_gui_ffi_and_utf16_parity() {
    let dir = std::env::temp_dir().join("mora_p64_win32_ffi");
    let _ = fs::create_dir_all(&dir);
    let mr = dir.join("win32_ffi.mr");
    let code = r#"
fn main() {
    let buf = ffi.alloc(24)
    let non_null = !ffi.is_null(buf)
    ffi.write_i64(buf, 0, 123456789)
    ffi.write_i64(buf, 8, -42)
    let p_in = ffi.from_int(4096)
    ffi.write_ptr(buf, 16, p_in)
    let v0 = ffi.read_i64(buf, 0)
    let v1 = ffi.read_i64(buf, 8)
    let p_out = ffi.read_ptr(buf, 16)
    ffi.free(buf)

    let u16 = str.to_utf16_bytes("Hello Weave! 🚀")
    let rt = str.from_utf16_bytes(u16)
    print(str(non_null) + "|" + str(v0) + "|" + str(v1) + "|" + str(ffi.to_int(p_out)) + "|" + rt + "|" + str(u16.len()))
}
"#;
    fs::write(&mr, code).unwrap();

    let interp = Command::new(mora_bin())
        .args(["run"])
        .arg(&mr)
        .output()
        .unwrap();
    assert!(
        interp.status.success(),
        "p64 interp failed: {}",
        String::from_utf8_lossy(&interp.stderr)
    );

    let bin = dir.join(format!("win32_ffi{}", std::env::consts::EXE_SUFFIX));
    let build = Command::new(mora_bin())
        .args(["build"])
        .arg(&mr)
        .arg("-o")
        .arg(&bin)
        .arg("--native")
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "p64 native build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );

    let nat = Command::new(&bin).output().unwrap();
    assert!(
        nat.status.success(),
        "p64 native run failed: {}",
        String::from_utf8_lossy(&nat.stderr)
    );

    let expected = "true|123456789|-42|4096|Hello Weave! 🚀|32\n";
    assert_eq!(String::from_utf8_lossy(&interp.stdout), expected);
    assert_eq!(String::from_utf8_lossy(&nat.stdout), expected);
}

#[test]
fn p67_ffi_f32_u32_u8_parity() {
    let dir = std::env::temp_dir().join("mora_p67_ffi_f32_u32_u8");
    let _ = fs::create_dir_all(&dir);
    let mr = dir.join("ffi_game_struct.mr");
    let bin = dir.join(if cfg!(windows) { "ffi_game_struct.exe" } else { "ffi_game_struct" });

    fs::write(
        &mr,
        r#"
fn main() {
    let p = ffi.alloc(32)
    ffi.write_f32(p, 0, 12.5)
    ffi.write_f32(p, 4, -3.25)
    ffi.write_u32(p, 8, 4294967295)
    ffi.write_u8(p, 12, 255)
    ffi.write_u8(p, 13, 128)
    ffi.write_u8(p, 14, 64)
    ffi.write_u8(p, 15, 255)
    let x = ffi.read_f32(p, 0)
    let y = ffi.read_f32(p, 4)
    let flags = ffi.read_u32(p, 8)
    let r = ffi.read_u8(p, 12)
    let g = ffi.read_u8(p, 13)
    let b = ffi.read_u8(p, 14)
    let a = ffi.read_u8(p, 15)
    ffi.free(p)
    print(str(x) + "|" + str(y) + "|" + str(flags) + "|" + str(r) + "," + str(g) + "," + str(b) + "," + str(a))
}
"#,
    )
    .unwrap();

    let interp = Command::new(mora_bin())
        .args(["run"])
        .arg(&mr)
        .output()
        .unwrap();
    assert!(
        interp.status.success(),
        "p67 interpreter failed: {}",
        String::from_utf8_lossy(&interp.stderr)
    );

    let build = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&mr)
        .arg("-o")
        .arg(&bin)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "p67 native build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );

    let nat = Command::new(&bin).output().unwrap();
    assert!(
        nat.status.success(),
        "p67 native run failed: {}",
        String::from_utf8_lossy(&nat.stderr)
    );

    let expected = "12.5|-3.25|4294967295|255,128,64,255\n";
    assert_eq!(String::from_utf8_lossy(&interp.stdout), expected);
    assert_eq!(String::from_utf8_lossy(&nat.stdout), expected);
}

#[test]
fn p68_x25519_rfc7748_parity() {
    let dir = std::env::temp_dir().join("mora_p68_x25519");
    let _ = fs::create_dir_all(&dir);
    let mr = dir.join("x25519_check.mr");
    let bin = dir.join(if cfg!(windows) { "x25519_check.exe" } else { "x25519_check" });

    fs::write(
        &mr,
        r#"
fn main() {
    let a_priv = "77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a"
    let b_pub  = "de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f"
    let rfc_sec = crypto.x25519_dh(a_priv, b_pub)

    let kp1 = crypto.x25519_keypair()
    let kp2 = crypto.x25519_keypair()
    let s12 = crypto.x25519_dh(kp1["private"], kp2["public"])
    let s21 = crypto.x25519_dh(kp2["private"], kp1["public"])
    let eq = crypto.ct_eq(s12.to_hex(), s21.to_hex())
    print(rfc_sec.to_hex() + "|" + str(eq) + "|" + str(len(kp1["public"])))
}
"#,
    )
    .unwrap();

    let interp = Command::new(mora_bin())
        .args(["run"])
        .arg(&mr)
        .output()
        .unwrap();
    assert!(
        interp.status.success(),
        "p68 interpreter failed: {}",
        String::from_utf8_lossy(&interp.stderr)
    );

    let build = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&mr)
        .arg("-o")
        .arg(&bin)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "p68 native build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );

    let nat = Command::new(&bin).output().unwrap();
    assert!(
        nat.status.success(),
        "p68 native run failed: {}",
        String::from_utf8_lossy(&nat.stderr)
    );

    let expected = "4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742|true|64\n";
    assert_eq!(String::from_utf8_lossy(&interp.stdout), expected);
    assert_eq!(String::from_utf8_lossy(&nat.stdout), expected);
}

#[test]
fn p69_keccak256_and_web3_parity() {
    let dir = std::env::temp_dir().join("mora_p69_keccak");
    let _ = fs::create_dir_all(&dir);
    let mr = dir.join("keccak_check.mr");
    let bin = dir.join(if cfg!(windows) { "keccak_check.exe" } else { "keccak_check" });

    fs::write(
        &mr,
        r#"
fn main() {
    let empty_h = crypto.keccak256(bytes.from_str(""))
    let tx_h = crypto.keccak256(bytes.from_str("transfer(address,uint256)"))
    print(empty_h + "|" + str.slice(tx_h, 0, 8))
}
"#,
    )
    .unwrap();

    let interp = Command::new(mora_bin())
        .args(["run"])
        .arg(&mr)
        .output()
        .unwrap();
    assert!(
        interp.status.success(),
        "p69 interpreter failed: {}",
        String::from_utf8_lossy(&interp.stderr)
    );

    let build = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&mr)
        .arg("-o")
        .arg(&bin)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "p69 native build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );

    let nat = Command::new(&bin).output().unwrap();
    assert!(
        nat.status.success(),
        "p69 native run failed: {}",
        String::from_utf8_lossy(&nat.stderr)
    );

    let expected = "c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470|a9059cbb\n";
    assert_eq!(String::from_utf8_lossy(&interp.stdout), expected);
    assert_eq!(String::from_utf8_lossy(&nat.stdout), expected);
}

#[test]
fn p70_math_stdlib_parity() {
    let dir = std::env::temp_dir().join("mora_p70_math");
    let _ = fs::create_dir_all(&dir);
    let mr = dir.join("math_check.mr");
    let bin = dir.join(if cfg!(windows) { "math_check.exe" } else { "math_check" });

    fs::write(
        &mr,
        r#"
fn main() {
    let s = math.sqrt(81.0)
    let p = math.pow(2.0, 5.0)
    let fl = math.floor(3.9)
    let ce = math.ceil(3.1)
    let ab = math.abs(-7.5)
    let mn = math.min(4.0, 9.0)
    let mx = math.max(4.0, 9.0)
    let cl = math.clamp(15.0, 0.0, 10.0)
    let trig = math.round(math.sin(0.0) + math.cos(0.0) + math.atan2(0.0, 1.0))
    let pi_ok = math.pi() > 3.14 && math.pi() < 3.15
    print(str(s) + "|" + str(p) + "|" + str(fl) + "|" + str(ce) + "|" + str(ab) + "|" + str(mn) + "|" + str(mx) + "|" + str(cl) + "|" + str(trig) + "|" + str(pi_ok))
}
"#,
    )
    .unwrap();

    let interp = Command::new(mora_bin())
        .args(["run"])
        .arg(&mr)
        .output()
        .unwrap();
    assert!(
        interp.status.success(),
        "p70 interpreter failed: {}",
        String::from_utf8_lossy(&interp.stderr)
    );

    let build = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&mr)
        .arg("-o")
        .arg(&bin)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "p70 native build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );

    let nat = Command::new(&bin).output().unwrap();
    assert!(
        nat.status.success(),
        "p70 native run failed: {}",
        String::from_utf8_lossy(&nat.stderr)
    );

    let expected = "9|32|3|4|7.5|4|9|10|1|true\n";
    assert_eq!(String::from_utf8_lossy(&interp.stdout), expected);
    assert_eq!(String::from_utf8_lossy(&nat.stdout), expected);
}

#[test]
fn p72_f64_precision_parity() {
    let dir = std::env::temp_dir().join("mora_p72_f64");
    let _ = fs::create_dir_all(&dir);
    let mr = dir.join("p72.mr");
    let bin = dir.join(if cfg!(windows) { "p72_bin.exe" } else { "p72_bin" });

    fs::write(
        &mr,
        r#"fn add_f64(a: f64, b: f64) -> f64 {
    return a + b
}

fn main() {
    let a: f64 = 1.000000000000001
    let b: f64 = 0.000000000000002
    let c: f64 = add_f64(a, b)
    let neg: f64 = -a
    let from_int = f64(42)
    let from_str = f64("3.14159265358979")
    let to_i = int(from_str)
    let cmp_ok = c > a && neg < 0.0
    print(str(c) + "|" + str(from_int) + "|" + str(from_str) + "|" + str(to_i) + "|" + str(cmp_ok))
}
"#,
    )
    .unwrap();

    let interp = Command::new(mora_bin())
        .args(["run"])
        .arg(&mr)
        .output()
        .unwrap();
    assert!(
        interp.status.success(),
        "p72 interpreter failed: {}",
        String::from_utf8_lossy(&interp.stderr)
    );

    let build = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&mr)
        .arg("-o")
        .arg(&bin)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "p72 native build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );

    let nat = Command::new(&bin).output().unwrap();
    assert!(
        nat.status.success(),
        "p72 native run failed: {}",
        String::from_utf8_lossy(&nat.stderr)
    );

    let interp_out = String::from_utf8_lossy(&interp.stdout);
    let nat_out = String::from_utf8_lossy(&nat.stdout);
    assert_eq!(interp_out, nat_out);
    assert!(
        nat_out.contains("1.000000000000003|42|3.14159265358979|3|true"),
        "unexpected f64 output: {}",
        nat_out
    );
}

#[test]
fn p73_closures_parity() {
    let dir = std::env::temp_dir().join("mora_p73_closures");
    let _ = fs::create_dir_all(&dir);
    let mr = dir.join("p73.mr");
    let bin = dir.join(if cfg!(windows) { "p73_bin.exe" } else { "p73_bin" });

    fs::write(
        &mr,
        r#"fn square(n: i64) -> i64 {
    return n * n
}

fn apply(f: fn(i64) -> i64, x: i64) -> i64 {
    return f(x)
}

fn main() {
    let add = |a: i64, b: i64| -> i64 { return a + b }
    let r1 = add(10, 5)
    let r2 = apply(|x| x * 2, 21)
    let factor = 10
    let mul = |x: i64| x * factor
    let r3 = apply(mul, 4)
    let zero = || 7
    let r4 = zero()
    let r5 = apply(square, 5)
    let r6 = (|x: i64| x + 3)(4)
    print(str(r1) + "|" + str(r2) + "|" + str(r3) + "|" + str(r4) + "|" + str(r5) + "|" + str(r6))
}
"#,
    )
    .unwrap();

    let interp = Command::new(mora_bin())
        .args(["run"])
        .arg(&mr)
        .output()
        .unwrap();
    assert!(
        interp.status.success(),
        "p73 interpreter failed: {}",
        String::from_utf8_lossy(&interp.stderr)
    );

    let build = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&mr)
        .arg("-o")
        .arg(&bin)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "p73 native build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );

    let nat = Command::new(&bin).output().unwrap();
    assert!(
        nat.status.success(),
        "p73 native run failed: {}",
        String::from_utf8_lossy(&nat.stderr)
    );

    let expected = "15|42|40|7|25|7\n";
    assert_eq!(String::from_utf8_lossy(&interp.stdout), expected);
    assert_eq!(String::from_utf8_lossy(&nat.stdout), expected);
}

#[test]
fn p74_freestanding_emit_c_and_compile() {
    let dir = std::env::temp_dir().join("mora_p74_freestanding");
    let _ = fs::create_dir_all(&dir);
    let mr = dir.join("kernel.mr");
    let c_out = dir.join("kernel.c");
    let obj_out = dir.join(if cfg!(windows) { "kernel.obj" } else { "kernel.o" });

    fs::write(
        &mr,
        r#"schema RegState {
    pc: i64
    flags: i64
}

fn step(s: RegState, delta: i64) -> RegState {
    return RegState { pc: s.pc + delta, flags: s.flags }
}

fn main() {
    let s0 = RegState { pc: 4096, flags: 1 }
    let s1 = step(s0, 16)
    let _total = s1.pc + s1.flags
}
"#,
    )
    .unwrap();

    let emit = Command::new(mora_bin())
        .args(["build", "--native", "--freestanding", "--emit-c"])
        .arg(&mr)
        .arg("-o")
        .arg(&c_out)
        .output()
        .unwrap();
    assert!(
        emit.status.success(),
        "p74 --freestanding --emit-c failed: {}",
        String::from_utf8_lossy(&emit.stderr)
    );

    let c_src = fs::read_to_string(&c_out).unwrap();
    assert!(c_src.contains("#include <stdint.h>"));
    assert!(c_src.contains("mora_kernel_main"));
    assert!(!c_src.contains("<stdio.h>"));
    assert!(!c_src.contains("<stdlib.h>"));
    assert!(!c_src.contains("malloc("));
    assert!(!c_src.contains("pthread"));

    let compile = Command::new(mora_bin())
        .args(["build", "--native", "--freestanding"])
        .arg(&mr)
        .arg("-o")
        .arg(&obj_out)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "p74 --freestanding compile failed: {}",
        String::from_utf8_lossy(&compile.stderr)
    );
    assert!(obj_out.is_file(), "expected freestanding object file");
}

#[test]
fn p77_rwlock_atomic_cfb8_varint_parity() {
    let dir = std::env::temp_dir().join(format!("mora_p77_parity_{}", std::process::id()));
    let _ = fs::create_dir_all(&dir);
    let mr = dir.join("p77.mr");
    let bundle_bin = dir.join(if cfg!(windows) { "p77_bundle.exe" } else { "p77_bundle" });
    let nat_bin = dir.join(if cfg!(windows) { "p77_nat.exe" } else { "p77_nat" });

    fs::write(
        &mr,
        r#"fn reader(rw: RwLock[i64], out: chan[i64]) {
    rw.read_lock()
    let v = rw.get()
    rw.read_unlock()
    out.send(v)
}

fn writer(rw: RwLock[i64], out: chan[i64], base: i64) {
    rw.write_lock()
    let prev = rw.swap(base)
    rw.set(prev + base)
    rw.write_unlock()
    out.send(rw.get())
}

fn inc(c: AtomicI64, ch: chan[i64]) {
    var i = 0
    while i < 250 {
        c.fetch_add(1)
        i = i + 1
    }
    ch.send(c.load())
}

fn main() {
    let rw = sync.rwlock(7)
    rw.read_lock()
    let try_r_while_r = rw.try_read_lock()
    if try_r_while_r {
        rw.read_unlock()
    }
    let try_w_while_r = rw.try_write_lock()
    rw.read_unlock()

    rw.write_lock()
    let try_w_while_w = rw.try_write_lock()
    let try_r_while_w = rw.try_read_lock()
    rw.write_unlock()

    let ch = chan.new(i64, 4)
    spawn reader(rw, ch)
    let r1 = ch.recv().unwrap_or(-1)
    spawn writer(rw, ch, 42)
    let w1 = ch.recv().unwrap_or(-1)

    let c = sync.atomic_i64(0)
    let ich = chan.new(i64, 4)
    spawn inc(c, ich)
    spawn inc(c, ich)
    let _s1 = ich.recv().unwrap_or(-1)
    let _s2 = ich.recv().unwrap_or(-1)
    let c_after_spawn = c.load()

    let a = sync.atomic_i64(10)
    let p_add = a.fetch_add(5)
    let p_sub = a.fetch_sub(3)
    let p_or = a.fetch_or(1)
    let p_and = a.fetch_and(7)
    let p_xor = a.fetch_xor(2)
    let cas_ok = a.compare_exchange(7, 99)
    let cas_fail = a.compare_exchange(7, 100)
    let sw = a.swap(42)

    let ab = sync.atomic_bool(false)
    let ab_cas = ab.compare_exchange(false, true)
    let ab_sw = ab.swap(false)

    let af = sync.atomic_f64(f64("1.5"))
    let af_cas = af.compare_exchange(f64("1.5"), f64("2.25"))
    let af_val = af.load()

    let vi = bytes.write_varint(-300)
    let vi_dec = bytes.read_varint(vi, 0)
    let vl = bytes.write_varlong(-9223372036854775807)
    let vl_dec = bytes.read_varlong(vl, 0)

    let key = bytes.from_hex("2b7e151628aed2a6abf7158809cf4f3c")
    let iv = bytes.from_hex("000102030405060708090a0b0c0d0e0f")
    let ct = crypto.aes_cfb8_encrypt(key, iv, bytes.from_str("hello"))
    let pt = crypto.aes_cfb8_decrypt(key, iv, ct)

    let p1 = str(try_r_while_r) + "|" + str(try_w_while_r) + "|" + str(try_w_while_w) + "|" + str(try_r_while_w)
    let p2 = str(r1) + "|" + str(w1) + "|" + str(c_after_spawn) + "|" + str(p_add) + "|" + str(p_sub) + "|" + str(p_or)
    let p3 = str(p_and) + "|" + str(p_xor) + "|" + str(cas_ok) + "|" + str(cas_fail) + "|" + str(sw) + "|" + str(a.load())
    let p4 = str(ab_cas) + "|" + str(ab_sw) + "|" + str(ab.load()) + "|" + str(af_cas) + "|" + str(af_val)
    let p5 = str(vi_dec) + "|" + str(vl_dec) + "|" + pt.to_str() + "|" + ct.to_hex()
    print(p1 + "|" + p2 + "|" + p3 + "|" + p4 + "|" + p5)
}
"#,
    )
    .unwrap();

    let interp = Command::new(mora_bin())
        .args(["run"])
        .arg(&mr)
        .output()
        .unwrap();
    assert!(
        interp.status.success(),
        "p77 interpreter failed: {}",
        String::from_utf8_lossy(&interp.stderr)
    );

    let bundle_build = Command::new(mora_bin())
        .args(["build"])
        .arg(&mr)
        .arg("-o")
        .arg(&bundle_bin)
        .output()
        .unwrap();
    assert!(
        bundle_build.status.success(),
        "p77 bundle build failed: {}",
        String::from_utf8_lossy(&bundle_build.stderr)
    );
    let bundle_run = Command::new(&bundle_bin).output().unwrap();
    assert!(
        bundle_run.status.success(),
        "p77 bundle run failed: {}",
        String::from_utf8_lossy(&bundle_run.stderr)
    );

    let nat_build = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&mr)
        .arg("-o")
        .arg(&nat_bin)
        .output()
        .unwrap();
    assert!(
        nat_build.status.success(),
        "p77 native build failed: {}",
        String::from_utf8_lossy(&nat_build.stderr)
    );
    let nat_run = Command::new(&nat_bin).output().unwrap();
    assert!(
        nat_run.status.success(),
        "p77 native run failed: {}",
        String::from_utf8_lossy(&nat_run.stderr)
    );

    let _ = fs::remove_dir_all(&dir);

    let expected = "true|false|false|false|7|49|500|10|15|12|13|5|true|false|99|42|true|true|false|true|2.25|-300|-9223372036854775807|hello|384f1f37e7\n";
    assert_eq!(String::from_utf8_lossy(&interp.stdout), expected);
    assert_eq!(String::from_utf8_lossy(&bundle_run.stdout), expected);
    assert_eq!(String::from_utf8_lossy(&nat_run.stdout), expected);
}

#[test]
fn p78_transformer_autograd_and_native_gguf_save_parity() {
    let dir = std::env::temp_dir().join(format!("mora_p78_train_gguf_{}", std::process::id()));
    let _ = fs::create_dir_all(&dir);
    let mr = dir.join("p78.mr");
    let bundle_bin = dir.join(if cfg!(windows) { "p78_bundle.exe" } else { "p78_bundle" });
    let nat_bin = dir.join(if cfg!(windows) { "p78_nat.exe" } else { "p78_nat" });
    let gguf_interp = dir.join("out_interp.gguf");
    let gguf_bundle = dir.join("out_bundle.gguf");
    let gguf_nat = dir.join("out_nat.gguf");

    let mr_code = r#"fn main() {
    let out_path = env.get("MORA_P78_GGUF")
    autograd.reset()

    var tbl: f32[4, 4] = json.parse("[[0.1, 0.2, 0.3, 0.4], [0.5, -0.2, 0.1, 0.3], [-0.3, 0.4, 0.2, -0.1], [0.2, 0.1, -0.4, 0.5]]", f32[4, 4])
    var rms_w: f32[4] = json.parse("[1.0, 1.0, 1.0, 1.0]", f32[4])
    var wq: f32[4, 4] = json.parse("[[0.2, 0.1, 0.0, -0.1], [0.0, 0.3, 0.1, 0.2], [-0.1, 0.0, 0.2, 0.1], [0.1, -0.2, 0.1, 0.3]]", f32[4, 4])
    var wk: f32[4, 4] = json.parse("[[0.3, 0.0, 0.1, 0.2], [-0.1, 0.2, 0.0, 0.1], [0.1, 0.1, 0.3, -0.1], [0.0, 0.2, -0.1, 0.2]]", f32[4, 4])
    var wv: f32[4, 4] = json.parse("[[0.1, 0.2, 0.3, 0.0], [0.2, -0.1, 0.1, 0.2], [0.0, 0.3, 0.2, -0.1], [-0.1, 0.1, 0.0, 0.3]]", f32[4, 4])

    tbl = autograd.track(tbl)
    rms_w = autograd.track(rms_w)
    wq = autograd.track(wq)
    wk = autograd.track(wk)
    wv = autograd.track(wv)

    let e0 = reshape(embed(tbl, 1), 1, 4)
    let e1 = reshape(embed(tbl, 2), 1, 4)
    let seq = concat(e0, e1, 0)
    let norm = rmsnorm(seq, rms_w, 0.00001)

    let q = norm @ wq
    let k = norm @ wk
    let v = norm @ wv
    let attn = causal_attention(q, k, v)

    let row_norms = l2_norm(attn)
    let s_norm = l2_norm(rms_w)
    let loss = mean(attn) + mean(row_norms) + math.sqrt(s_norm)

    autograd.backward(loss)

    let g_tbl = autograd.grad(tbl)
    let g_rms = autograd.grad(rms_w)
    let g_wq = autograd.grad(wq)
    let g_wk = autograd.grad(wk)
    let g_wv = autograd.grad(wv)

    let tbl_new = autograd.detach(tbl) - 0.1 * g_tbl
    let rms_new = autograd.detach(rms_w) - 0.1 * g_rms

    var q_blk: f32[2, 16] = zeros(2, 16)
    let q_blk_up = q_blk + 0.25

    gguf.set_meta(out_path, "general.architecture", "mora-embed")
    gguf.save(out_path, "tok_table", tbl_new, "f32")
    gguf.save(out_path, "rms_w", rms_new)
    gguf.save(out_path, "proj_q8", q_blk_up, "q8_0")

    let meta_arch = gguf.meta(out_path, "general.architecture")
    let loaded_tbl: f32[4, 4] = gguf.load(out_path, "tok_table")
    let loaded_q8: f32[2, 16] = gguf.load(out_path, "proj_q8")

    let gn_tbl = l2_norm(reshape(g_tbl, 16))
    let gn_rms = l2_norm(g_rms)
    let gn_wq = l2_norm(reshape(g_wq, 16))
    let gn_wk = l2_norm(reshape(g_wk, 16))
    let gn_wv = l2_norm(reshape(g_wv, 16))

    let s_tbl = sum(loaded_tbl)
    let s_q8 = sum(loaded_q8)
    print(meta_arch + "|" + str(gn_tbl > 0.001) + "|" + str(gn_rms > 0.001) + "|" + str(gn_wq > 0.001) + "|" + str(gn_wk > 0.001) + "|" + str(gn_wv > 0.001) + "|" + str(s_tbl != 0.0) + "|" + str(s_q8 > 7.9 && s_q8 < 8.1))
}
"#;
    fs::write(&mr, mr_code).unwrap();

    let interp = Command::new(mora_bin())
        .args(["run"])
        .arg(&mr)
        .env("MORA_P78_GGUF", &gguf_interp)
        .output()
        .unwrap();
    assert!(
        interp.status.success(),
        "p78 interpreter failed: {}",
        String::from_utf8_lossy(&interp.stderr)
    );

    let bundle_build = Command::new(mora_bin())
        .args(["build"])
        .arg(&mr)
        .arg("-o")
        .arg(&bundle_bin)
        .output()
        .unwrap();
    assert!(
        bundle_build.status.success(),
        "p78 bundle build failed: {}",
        String::from_utf8_lossy(&bundle_build.stderr)
    );
    let bundle_run = Command::new(&bundle_bin)
        .env("MORA_P78_GGUF", &gguf_bundle)
        .output()
        .unwrap();
    assert!(
        bundle_run.status.success(),
        "p78 bundle run failed: {}",
        String::from_utf8_lossy(&bundle_run.stderr)
    );

    let nat_build = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&mr)
        .arg("-o")
        .arg(&nat_bin)
        .output()
        .unwrap();
    assert!(
        nat_build.status.success(),
        "p78 native build failed: {}",
        String::from_utf8_lossy(&nat_build.stderr)
    );
    let nat_run = Command::new(&nat_bin)
        .env("MORA_P78_GGUF", &gguf_nat)
        .output()
        .unwrap();
    assert!(
        nat_run.status.success(),
        "p78 native run failed: {}",
        String::from_utf8_lossy(&nat_run.stderr)
    );

    let _ = fs::remove_dir_all(&dir);

    let expected = "mora-embed|true|true|true|true|true|true|true\n";
    assert_eq!(String::from_utf8_lossy(&interp.stdout), expected);
    assert_eq!(String::from_utf8_lossy(&bundle_run.stdout), expected);
    assert_eq!(String::from_utf8_lossy(&nat_run.stdout), expected);
}

#[cfg(target_os = "linux")]
#[test]
fn native_http_reclaims_request_memory_while_sse_stream_is_live() {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::time::{Duration, Instant};

    fn anonymous_kib(pid: u32) -> u64 {
        let smaps = fs::read_to_string(format!("/proc/{pid}/smaps_rollup")).unwrap();
        for line in smaps.lines() {
            if let Some(rest) = line.strip_prefix("Anonymous:") {
                return rest.trim().trim_end_matches("kB").trim().parse().unwrap();
            }
        }
        panic!("no Anonymous line in smaps_rollup for pid {pid}");
    }

    fn health(port: u16) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let pad = "x".repeat(4096);
        write!(s, "GET /health HTTP/1.1\r\nHost: x\r\nConnection: close\r\nX-Pad: {pad}\r\n\r\n").unwrap();
        let mut buf = String::new();
        s.read_to_string(&mut buf).unwrap();
        assert!(buf.contains("200") && buf.contains("healthy"), "health failed: {buf}");
    }

    let dir = TempDirGuard::new("http_sse_reclaim");
    let src_path = dir.file("sse_reclaim.mr");
    let bin = exe_file(&dir, "sse_reclaim_bin");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    fs::write(
        &src_path,
        format!(
            r#"
fn tick(ch: chan[map[str, str]]) -> i64 {{
    var n = 0
    while ch.send({{"id": json.stringify(n), "data": "tick"}}) {{
        n = n + 1
        time.sleep_ms(100)
    }}
    return 0
}}

fn handle(req: Request) -> Response {{
    if req.path == "/health" {{ return http.text(200, "healthy") }}
    if req.path == "/events" {{
        let ch: chan[map[str, str]] = chan(8)
        let _p = spawn tick(ch)
        return http.sse_response(ch, 200, {{"X-Probe": "reclaim"}})
    }}
    return http.text(404, "not found")
}}

fn main() {{
    http.serve("{addr}", handle, 1)
}}
"#,
            addr = addr
        ),
    )
    .unwrap();
    let build = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&src_path)
        .arg("-o")
        .arg(&bin)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "sse reclaim fixture build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );

    struct KillChild(std::process::Child);
    impl Drop for KillChild {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let srv = KillChild(
        Command::new(&bin)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            break;
        }
        assert!(Instant::now() < deadline, "server did not start");
        std::thread::sleep(Duration::from_millis(50));
    }

    for _ in 0..8 {
        health(port);
    }
    let base_kib = anonymous_kib(srv.0.id());

    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    write!(stream, "GET /events HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
    let mut received = String::new();
    let deadline = Instant::now() + Duration::from_secs(5);
    while received.matches("tick").count() < 2 {
        let mut chunk = [0u8; 1024];
        let n = stream.read(&mut chunk).unwrap();
        assert!(n > 0, "stream ended before first event");
        received.push_str(&String::from_utf8_lossy(&chunk[..n]));
        assert!(Instant::now() < deadline, "no SSE event received: {received}");
    }

    for _ in 0..1024 {
        health(port);
    }
    let grown_kib = anonymous_kib(srv.0.id()) as i64 - base_kib as i64;
    assert!(
        grown_kib <= 512,
        "anonymous RSS grew {grown_kib} KiB across 1024 requests while an SSE stream stayed live (base {base_kib} KiB)"
    );

    let ticks_before = received.matches("tick").count();
    let deadline = Instant::now() + Duration::from_secs(5);
    while received.matches("tick").count() <= ticks_before {
        let mut chunk = [0u8; 1024];
        let n = stream.read(&mut chunk).unwrap();
        assert!(n > 0, "stream ended during churn");
        received.push_str(&String::from_utf8_lossy(&chunk[..n]));
        assert!(Instant::now() < deadline, "stream stopped delivering after churn");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn scoped_void_exports_release_memory_and_keep_spawn_arguments_alive() {
    let dir = TempDirGuard::new("scoped_exports");
    let lib_mr = dir.file("lib.mr");
    let lib_c = dir.file("lib.c");
    let host_c = dir.file("host.c");
    let host_bin = exe_file(&dir, "host");
    fs::write(
        &lib_mr,
        r#"
fn build(n: i64) -> list[str] {
    var xs: list[str] = []
    var i = 0
    while i < n {
        xs.push("0123456789012345678901234567890123456789012345678901234567890123" + str(i))
        i = i + 1
    }
    return xs
}

fn check(text: str) -> i64 {
    time.sleep_ms(1)
    if !str.contains(text, "tail-199") {
        print("BAD " + text)
    }
    return len(build(10000))
}

fn linger(n: i64) -> i64 {
    time.sleep_ms(30000)
    return n
}

fn tick(n: i64) {
    if n == 0 {
        let _server = spawn linger(n)
    }
    let _frame = build(10000)
    let _worker = spawn check("x" + str(n) + " tail-199")
}
"#,
    )
    .unwrap();
    let built = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args(["build", "--shared", "--emit-c", "-o"])
        .arg(&lib_c)
        .arg(&lib_mr)
        .output()
        .expect("emit shared C");
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    fs::write(
        &host_c,
        r#"
#include "lib.c"
static long rss_kb(void) {
    long pages = 0, resident = 0;
    FILE *f = fopen("/proc/self/statm", "r");
    if (!f || fscanf(f, "%ld %ld", &pages, &resident) != 2) exit(2);
    fclose(f);
    return resident * (sysconf(_SC_PAGESIZE) / 1024);
}
int main(void) {
    for (int i = 0; i < 200; i++) { mora_tick(i); usleep(20000); }
    usleep(200000);
    mora_tick(1);
    printf("%ld\n", rss_kb());
    fflush(stdout);
    return 0;
}
"#,
    )
    .unwrap();
    let cc = std::env::var("MORA_CC").unwrap_or_else(|_| "cc".to_string());
    let linked = Command::new(cc)
        .args(["-O1", "-DMORA_SCOPED_EXPORTS"])
        .arg(&host_c)
        .args(["-lm", "-lpthread", "-o"])
        .arg(&host_bin)
        .output()
        .expect("compile host");
    assert!(
        linked.status.success(),
        "{}",
        String::from_utf8_lossy(&linked.stderr)
    );
    let run = Command::new(&host_bin).output().expect("run host");
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert!(run.status.success() && !stdout.contains("BAD"), "{stdout}");
    // The lingering thread must only keep its own tick; leaking the rest is hundreds of MB.
    println!("rss after 200 ticks: {stdout}");
    let rss: i64 = stdout.trim().parse().expect("rss");
    assert!(rss < 80_000, "rss {rss} kB");
}

#[test]
fn native_schema_with_bytes_field_works_inside_result() {
    let dir = TempDirGuard::new("native_schema_bytes");
    let source = dir.file("schema_bytes.mr");
    let executable = exe_file(&dir, "schema_bytes");
    fs::write(
        &source,
        r#"schema Frame {
    n: i64
    rest: Bytes
}

fn make(n: i64) -> Result[Frame, str] {
    if n < 0 {
        return Err("negative")
    }
    return Ok(Frame { n: n, rest: bytes.from_str("tail") })
}

fn main() {
    let a = match make(7) {
        Ok(f) => str(f.n) + ":" + f.rest.to_str(),
        Err(e) => e,
    }
    let b = match make(-1) {
        Ok(_) => "ok",
        Err(e) => e,
    }
    print(a + " " + b)
}
"#,
    )
    .unwrap();
    let build = Command::new(mora_bin())
        .env("MORA_NATIVE_COMPILER", "rust")
        .arg("build")
        .arg(&source)
        .args(["--native", "-o"])
        .arg(&executable)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
    let run = Command::new(&executable).output().unwrap();
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "7:tail negative");
}

#[test]
fn native_tcp_connect_timeout_matches_interpreter() {
    let dir = TempDirGuard::new("native_connect_timeout");
    let source = dir.file("ct.mr");
    let executable = exe_file(&dir, "ct");
    fs::write(
        &source,
        r#"fn main() {
    let refused = match net.tcp_connect_timeout("127.0.0.1:1", 500) {
        Some(_) => "some",
        None => "none",
    }
    let srv = net.tcp_listen("127.0.0.1:0")
    let s = match net.tcp_connect_timeout(srv.local_addr(), 150) {
        Some(x) => x,
        None => { print("connect failed"); return },
    }
    let t0 = time.now_ms()
    let got = match s.read(8) {
        Some(_) => "some",
        None => "none",
    }
    let dt = time.now_ms() - t0
    print(refused + " " + got + " " + str(dt >= 100 && dt < 2000))
}
"#,
    )
    .unwrap();
    let interp = Command::new(mora_bin()).arg("run").arg(&source).output().unwrap();
    assert!(interp.status.success(), "{}", String::from_utf8_lossy(&interp.stderr));
    let build = Command::new(mora_bin())
        .env("MORA_NATIVE_COMPILER", "rust")
        .arg("build")
        .arg(&source)
        .args(["--native", "-o"])
        .arg(&executable)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
    let native = Command::new(&executable).output().unwrap();
    assert!(native.status.success(), "{}", String::from_utf8_lossy(&native.stderr));
    let want = "none none true";
    assert_eq!(String::from_utf8_lossy(&interp.stdout).trim(), want);
    assert_eq!(String::from_utf8_lossy(&native.stdout).trim(), want);
}

#[test]
fn http_multi_set_cookie_roundtrip_matches_interpreter() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let tmp = TempDirGuard::new("mora_multi_set_cookie");
    let src_path = tmp.file("sc.mr");
    let bin_path = exe_file(&tmp, "sc_bin");

    // Client side: the server sends two Set-Cookie lines, one with a comma in Expires.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut s, _) = listener.accept().expect("accept");
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            let resp = "HTTP/1.1 200 OK\r\nSet-Cookie: a=1; Expires=Wed, 01 Jan 2031 00:00:00 GMT\r\nSet-Cookie: b=2; Path=/\r\nX-Dup: x\r\nX-Dup: y\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";
            let _ = s.write_all(resp.as_bytes());
        }
    });
    let src = format!(
        r#"fn main() {{
    let r = http.request_ex("GET", "http://127.0.0.1:{port}/", {{"X-T": "1"}}, "", {{"timeout_ms": "5000"}})
    let sc = r.header_all("Set-Cookie")
    let none = r.header_all("x-missing")
    print(str(sc.len()) + "|" + sc[0] + "|" + sc[1] + "|" + str(none.len()) + "|" + r.header("x-dup"))
}}
"#
    );
    fs::write(&src_path, src).unwrap();
    let want = "2|a=1; Expires=Wed, 01 Jan 2031 00:00:00 GMT|b=2; Path=/|0|x, y";
    let interp = Command::new(mora_bin()).arg("run").arg(&src_path).output().unwrap();
    assert!(interp.status.success(), "{}", String::from_utf8_lossy(&interp.stderr));
    assert_eq!(String::from_utf8_lossy(&interp.stdout).trim(), want);
    let build = Command::new(mora_bin())
        .env("MORA_NATIVE_COMPILER", "rust")
        .args(["build", "--native"])
        .arg(&src_path)
        .arg("-o")
        .arg(&bin_path)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
    let native = Command::new(&bin_path).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&native.stdout).trim(), want);
    server.join().unwrap();

    // Server side: a newline-joined header value becomes one wire line per entry.
    let srv_src = tmp.file("srv.mr");
    let srv_bin = exe_file(&tmp, "srv_bin");
    let sport = free_port();
    fs::write(
        &srv_src,
        format!(
            r#"fn handle(req: Request) -> Response {{
    var h: map[str, str] = {{ "Set-Cookie": "a=1; Path=/\nb=2; Path=/" }}
    return http.response(200, "text/plain", "hi", h)
}}
fn main() {{
    http.serve("127.0.0.1:{sport}", handle, 1)
}}
"#
        ),
    )
    .unwrap();
    let b = Command::new(mora_bin())
        .env("MORA_NATIVE_COMPILER", "rust")
        .args(["build", "--native"])
        .arg(&srv_src)
        .arg("-o")
        .arg(&srv_bin)
        .output()
        .unwrap();
    assert!(b.status.success(), "{}", String::from_utf8_lossy(&b.stderr));
    struct Kill(std::process::Child);
    impl Drop for Kill {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let _srv = Kill(Command::new(&srv_bin).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap());
    wait_for_port(sport);
    let mut c = std::net::TcpStream::connect(("127.0.0.1", sport)).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    c.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").unwrap();
    let mut raw = String::new();
    let _ = c.read_to_string(&mut raw);
    let lines: Vec<&str> = raw.lines().filter(|l| l.starts_with("Set-Cookie:")).collect();
    assert_eq!(lines, vec!["Set-Cookie: a=1; Path=/", "Set-Cookie: b=2; Path=/"], "{raw}");
}

#[test]
fn db_try_exec_returns_err_instead_of_exiting_and_matches_interpreter() {
    let dir = TempDirGuard::new("native_db_try_exec");
    let source = dir.file("tx.mr");
    let executable = exe_file(&dir, "tx");
    let db = dir.file("tx.db");
    fs::write(&source, format!(r#"schema Row {{
    n: i64,
}}

fn cnt(p: str) -> i64 {{
    let rows = db.query(p, "SELECT count(*) AS n FROM t", Row)
    return rows[0].n
}}

fn show(r: Result[i64, str]) -> str {{
    return match r {{
        Ok(n) => "ok:" + str(n),
        Err(e) => "err:" + str(str.contains(e, "UNIQUE constraint failed")),
    }}
}}

fn main() {{
    let p = "{db}"
    db.exec(p, "DROP TABLE IF EXISTS t")
    db.exec(p, "CREATE TABLE t (id INTEGER PRIMARY KEY, v TEXT)")
    let a = show(db.try_exec(p, "INSERT INTO t (id, v) VALUES (1, 'a')"))
    let b = show(db.try_exec(p, "INSERT INTO t (id, v) VALUES (1, 'dup')"))
    db.try_exec(p, "BEGIN")
    let c = show(db.try_exec_params(p, "INSERT INTO t (id, v) VALUES (?, ?)", ["2", "b"]))
    let d = show(db.try_exec_params(p, "INSERT INTO t (id, v) VALUES (?, ?)", ["2", "x"]))
    db.try_exec(p, "ROLLBACK")
    print(a + "|" + b + "|" + c + "|" + d + "|" + str(cnt(p)))
}}
"#, db = db.display().to_string().replace('\\', "/"))).unwrap();
    let interp = Command::new(mora_bin()).arg("run").arg(&source).output().unwrap();
    assert!(interp.status.success(), "{}", String::from_utf8_lossy(&interp.stderr));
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
    let want = "ok:1|err:true|ok:1|err:true|1";
    assert_eq!(String::from_utf8_lossy(&interp.stdout).trim(), want);
    assert_eq!(String::from_utf8_lossy(&native.stdout).trim(), want);
}

#[test]
fn crypto_blake2b_keyed_person_matches_reference_in_both_backends() {
    let dir = TempDirGuard::new("native_blake2b");
    let source = dir.file("b2.mr");
    let executable = exe_file(&dir, "b2");
    // Expected digests come from Python hashlib.blake2b(data, digest_size, key, person).
    fs::write(&source, r#"fn main() {
    print(crypto.blake2b(bytes.from_hex(""), bytes.from_hex(""), bytes.from_hex(""), 64).to_hex())
    print(crypto.blake2b(bytes.from_hex("616263"), bytes.from_hex(""), bytes.from_hex(""), 64).to_hex())
    print(crypto.blake2b(bytes.from_hex("616263"), bytes.from_hex("6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b"), bytes.from_hex("6d6972612d7631"), 32).to_hex())
    print(crypto.blake2b(bytes.from_hex("787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878787878"), bytes.from_hex("6b6579"), bytes.from_hex("706572736f6e2d31362d627974657321"), 16).to_hex())
    print(crypto.blake2b(bytes.from_hex(""), bytes.from_hex("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f"), bytes.from_hex(""), 64).to_hex())
    print(crypto.blake2b(bytes.from_hex("7979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979797979"), bytes.from_hex(""), bytes.from_hex("70"), 20).to_hex())
    print(crypto.blake2b(bytes.from_hex("7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a"), bytes.from_hex("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f"), bytes.from_hex(""), 64).to_hex())
}
"#).unwrap();
    let want = "786a02f742015903c6c6fd852552d272912f4740e15847618a86e217f71f5419d25e1031afee585313896444934eb04b903a685b1448b755d56f701afe9be2ce\nba80a53f981c4d0d6a2797b69f12f6e94c212f14685ac4b74b12bb6fdbffa2d17d87c5392aab792dc252d5de4533cc9518d38aa8dbf1925ab92386edd4009923\n4b0280aa6bc87f835459a51ce8b4ee84e49f786c19310c7713dc26b1a7a20d64\n41934542501dc0fbb404789aaf04c427\n10ebb67700b1868efb4417987acf4690ae9d972fb7a590c2f02871799aaa4786b5e996e8f0f4eb981fc214b005f42d2ff4233499391653df7aefcbc13fc51568\n6481b2f0fa1063573b8ce7f5010cda0bcb4d5fb6\nc41697abc347c43e7289e02571507aaa3cacc30c7daa16809ce9e3ce040c63fe8a08c93518f01b0f79d8a8ee916b2d84c22db9196ba1ffe9c1a4d4e3d435164f\n";
    let interp = Command::new(mora_bin()).arg("run").arg(&source).output().unwrap();
    assert!(interp.status.success(), "{}", String::from_utf8_lossy(&interp.stderr));
    assert_eq!(String::from_utf8_lossy(&interp.stdout), want);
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
    assert_eq!(String::from_utf8_lossy(&native.stdout), want);
}

#[test]
fn crypto_hmac_sha256_bytes_matches_reference_in_both_backends() {
    let dir = TempDirGuard::new("native_hmac_bytes");
    let source = dir.file("h.mr");
    let executable = exe_file(&dir, "h");
    // Expected digests come from Python hmac.new(key, data, sha256), including a key longer than the block size.
    fs::write(&source, r#"fn main() {
    print(crypto.hmac_sha256_bytes(bytes.from_hex("0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b"), bytes.from_hex("4869205468657265")).to_hex())
    print(crypto.hmac_sha256_bytes(bytes.from_hex("4a656665"), bytes.from_hex("7768617420646f2079612077616e7420666f72206e6f7468696e673f")).to_hex())
    print(crypto.hmac_sha256_bytes(bytes.from_hex(""), bytes.from_hex("")).to_hex())
    print(crypto.hmac_sha256_bytes(bytes.from_hex("6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b"), bytes.from_hex("646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464646464")).to_hex())
    print(crypto.hmac_sha256_bytes(bytes.from_hex("000102030405060708090a0b0c0d0e0f"), bytes.from_hex("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfe")).to_hex())
}
"#).unwrap();
    let want = "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7\n5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843\nb613679a0814d9ec772f95d778c35fc5ff1697c493715653c6c712144292c5ad\ne7f6aa729150b7e1e8a0fec0c396718a0ed65bde3ed1606546d026edb4bcd768\n6e36344d2e048cf4ca644ebdbcaeffd2fcfd9f7c0d17dbb02bf4090564e865f4\n";
    let interp = Command::new(mora_bin()).arg("run").arg(&source).output().unwrap();
    assert!(interp.status.success(), "{}", String::from_utf8_lossy(&interp.stderr));
    assert_eq!(String::from_utf8_lossy(&interp.stdout), want);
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
    assert_eq!(String::from_utf8_lossy(&native.stdout), want);
}

#[test]
fn crypto_sha256_bytes_matches_reference_in_both_backends() {
    let dir = TempDirGuard::new("native_sha256_bytes");
    let source = dir.file("s.mr");
    let executable = exe_file(&dir, "s");
    // Expected digests come from Python hashlib.sha256, with lengths around the 55/56/64 byte padding boundaries.
    fs::write(&source, r#"fn main() {
    print(crypto.sha256_bytes(bytes.alloc(0)).to_hex())
    print(crypto.sha256_bytes(bytes.alloc(1)).to_hex())
    print(crypto.sha256_bytes(bytes.alloc(55)).to_hex())
    print(crypto.sha256_bytes(bytes.alloc(56)).to_hex())
    print(crypto.sha256_bytes(bytes.alloc(64)).to_hex())
    print(crypto.sha256_bytes(bytes.alloc(119)).to_hex())
    print(crypto.sha256_bytes(bytes.alloc(120)).to_hex())
    print(crypto.sha256_bytes(bytes.alloc(1000)).to_hex())
    print(crypto.sha256_bytes(bytes.from_str("abc")).to_hex())
}
"#).unwrap();
    let want = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\n6e340b9cffb37a989ca544e6bb780a2c78901d3fb33738768511a30617afa01d\n02779466cdec163811d078815c633f21901413081449002f24aa3e80f0b88ef7\nd4817aa5497628e7c77e6b606107042bbba3130888c5f47a375e6179be789fbb\nf5a5fd42d16a20302798ef6ed309979b43003d2320d9f0e8ea9831a92759fb4b\nf616b0d54e78571a9611f343c9f8e022e859e920381ab0e4d3da01e193a7bd7e\n6edd9f6f9cc92cded36e6c4a580933f9c9f1b90562b46903b806f21902a1a54f\n541b3e9daa09b20bf85fa273e5cbd3e80185aa4ec298e765db87742b70138a53\nba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\n";
    let interp = Command::new(mora_bin()).arg("run").arg(&source).output().unwrap();
    assert!(interp.status.success(), "{}", String::from_utf8_lossy(&interp.stderr));
    assert_eq!(String::from_utf8_lossy(&interp.stdout), want);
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
    assert_eq!(String::from_utf8_lossy(&native.stdout), want);
}

#[test]
fn fernet_package_matches_spec_vector_and_interpreter() {
    let dir = TempDirGuard::new("native_fernet");
    let source = dir.file("fp.mr");
    let executable = exe_file(&dir, "fp");
    let package = Path::new(env!("CARGO_MANIFEST_DIR")).join("packages/crypto/fernet/src/fernet.mr");
    fs::copy(&package, dir.file("fernet.mr")).unwrap();
    fs::write(&source, r#"import "./fernet.mr"

fn show(r: Result[Bytes, str]) -> str {
    return match r {
        Ok(b) => "ok:" + b.to_str(),
        Err(e) => "err:" + e,
    }
}

fn main() {
    let key = "cw_0x689RpI-jtRR7oE8h_eQsKImvJapLeSbXpwF4e4="
    let tok = "gAAAAAAdwJ6wAAECAwQFBgcICQoLDA0ODy021cpGVWKZ_eEwCGM4BLLF_5CV9dOPmrhuVUPgJobwOz7JcbmrR64jVmpU4IwqDA=="
    let iv = bytes.from_hex("000102030405060708090a0b0c0d0e0f")
    let made = match fernet_encrypt_at(key, bytes.from_str("hello"), iv, 499162800) {
        Ok(t) => t,
        Err(e) => e,
    }
    print(str(made == tok))
    print(show(fernet_decrypt_at(key, tok, 0, 0)))
    print(show(fernet_decrypt_at(key, tok, 10, 499162830)))
    let bad = ["", "abc", "!!!!", "AAAA", "====", "AA=A", "café", "ééééééé="]
    var i = 0
    while i < bad.len() {
        print(show(fernet_decrypt_at(key, bad[i], 0, 0)))
        i = i + 1
    }
    print(str("café".len()))
}
"#).unwrap();
    let want = "true\nok:hello\nerr:fernet: token expired\n".to_string()
        + &"err:fernet: invalid token\n".repeat(8)
        + "4\n";
    let interp = Command::new(mora_bin()).arg("run").arg(&source).output().unwrap();
    assert!(interp.status.success(), "{}", String::from_utf8_lossy(&interp.stderr));
    assert_eq!(String::from_utf8_lossy(&interp.stdout), want);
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
    assert_eq!(String::from_utf8_lossy(&native.stdout), want);
}

#[test]
fn webpush_package_matches_rfc8291_vector_and_interpreter() {
    let dir = TempDirGuard::new("native_webpush");
    let source = dir.file("wp.mr");
    let executable = exe_file(&dir, "wp");
    let package = Path::new(env!("CARGO_MANIFEST_DIR")).join("packages/crypto/webpush/src/webpush.mr");
    fs::copy(&package, dir.file("webpush.mr")).unwrap();
    fs::write(&source, r#"import "./webpush.mr"

fn show(r: Result[Bytes, str]) -> str {
    return match r {
        Ok(b) => "ok:" + str(b.len()),
        Err(e) => "err:" + e,
    }
}

fn dec(s: str) -> Bytes {
    return match wp_b64u_decode(s) {
        Ok(b) => b,
        Err(e) => bytes.from_str(e),
    }
}

fn ua() -> str {
    return "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4"
}

fn au() -> str {
    return "BTBZMqHH6r4Tts7J_aSIgg"
}

fn priv_hex() -> str {
    return dec("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw").to_hex()
}

fn pub_hex() -> str {
    return dec("BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8").to_hex()
}

fn enc(ua_b64: str, auth_b64: str, payload: Bytes) -> Result[Bytes, str] {
    return webpush_encrypt_at(ua_b64, auth_b64, payload, priv_hex(), pub_hex(), dec("DGv6ra1nlYgDCS1FRnbzlw"))
}

fn spec_part() {
    let want = "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN"
    let made = match enc(ua(), au(), bytes.from_str("When I grow up, I want to be a watermelon")) {
        Ok(b) => b.to_base64url(),
        Err(e) => e,
    }
    print(str(made == want))
}

fn bad_part() {
    let msg = bytes.from_str("hi")
    let bad = ["", "!!!!", "AQID", "A", "café"]
    var i = 0
    while i < 5 {
        print(show(enc(bad[i], au(), msg)))
        i = i + 1
    }
    let off_curve = bytes.from_hex("04").concat(bytes.alloc(64)).to_base64url()
    print(show(enc(off_curve, au(), msg)))
    print(show(enc(ua(), "AQID", msg)))
    print(show(enc(ua(), au(), bytes.alloc(3994))))
    print(show(enc(ua(), au(), bytes.alloc(3993))))
}

fn valid_part() {
    let good = dec(ua()).to_hex()
    let zeros = bytes.from_hex("04").concat(bytes.alloc(64)).to_hex()
    print(str(crypto.p256_pub_valid(good)))
    print(str(crypto.p256_pub_valid("")))
    print(str(crypto.p256_pub_valid(zeros)))
    print(str(crypto.p256_pub_valid("zz" + str.slice(good, 2, 130))))
}

fn jwt_part() {
    let kp = crypto.p256_keypair()
    let jwt = match vapid_jwt("https://push.example.com", "mailto:a@b.c", 1893456000, kp["private"]) {
        Ok(t) => t,
        Err(e) => e,
    }
    let parts = str.split(jwt, ".")
    let signing = parts[0] + "." + parts[1]
    print(str(crypto.p256_verify(kp["public"], bytes.from_str(signing), dec(parts[2]))))
    print(dec(parts[1]).to_str())
}

fn main() {
    spec_part()
    bad_part()
    valid_part()
    jwt_part()
}
"#).unwrap();
    let want = "true\n".to_string()
        + "err:webpush: invalid base64url\n"
        + "err:webpush: invalid base64url\n"
        + "err:webpush: invalid p256dh key\n"
        + "err:webpush: invalid base64url\n"
        + "err:webpush: invalid base64url\n"
        + "err:webpush: invalid p256dh key\n"
        + "err:webpush: auth secret must be 16 bytes\n"
        + "err:webpush: payload too large (max 3993 bytes)\n"
        + "ok:4096\n"
        + "true\nfalse\nfalse\nfalse\ntrue\n"
        + "{\"aud\":\"https://push.example.com\",\"exp\":1893456000,\"sub\":\"mailto:a@b.c\"}\n";
    let interp = Command::new(mora_bin()).arg("run").arg(&source).output().unwrap();
    assert!(interp.status.success(), "{}", String::from_utf8_lossy(&interp.stderr));
    assert_eq!(String::from_utf8_lossy(&interp.stdout), want);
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
    assert_eq!(String::from_utf8_lossy(&native.stdout), want);
}

/// Minimal Postgres backend for one connection: trust auth, then canned replies per SQL text.
/// Replies are written one byte at a time so the client's exact-length framing is exercised.
fn fake_postgres_server() -> (String, std::thread::JoinHandle<()>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let handle = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let frame = |tag: u8, body: &[u8]| {
            let mut f = vec![tag];
            f.extend_from_slice(&((body.len() + 4) as u32).to_be_bytes());
            f.extend_from_slice(body);
            f
        };
        let send = |sock: &mut std::net::TcpStream, bytes: Vec<u8>| {
            for b in bytes {
                sock.write_all(&[b]).unwrap();
                sock.flush().unwrap();
            }
        };
        let mut len = [0u8; 4];
        sock.read_exact(&mut len).unwrap();
        let mut startup = vec![0u8; u32::from_be_bytes(len) as usize - 4];
        sock.read_exact(&mut startup).unwrap();
        assert!(String::from_utf8_lossy(&startup).contains("client_encoding"));
        let mut hello = frame(b'R', &0u32.to_be_bytes());
        hello.extend(frame(b'S', b"server_version\x0016.0\x00"));
        hello.extend(frame(b'K', &[0, 0, 0, 1, 0, 0, 0, 2]));
        hello.extend(frame(b'Z', b"I"));
        send(&mut sock, hello);
        let mut sql = String::new();
        let mut nparams = 0usize;
        loop {
            let mut head = [0u8; 5];
            if sock.read_exact(&mut head).is_err() {
                return;
            }
            let mut body = vec![0u8; u32::from_be_bytes(head[1..5].try_into().unwrap()) as usize - 4];
            sock.read_exact(&mut body).unwrap();
            match head[0] {
                b'X' => return,
                b'P' => {
                    let rest = &body[1..];
                    let end = rest.iter().position(|&c| c == 0).unwrap();
                    sql = String::from_utf8_lossy(&rest[..end]).to_string();
                    let n = &rest[end + 1..end + 3];
                    nparams = u16::from_be_bytes([n[0], n[1]]) as usize;
                }
                b'S' => {
                    let mut out = Vec::new();
                    match sql.as_str() {
                        "select 1" => {
                            out.extend(frame(b'1', b""));
                            out.extend(frame(b'2', b""));
                            let mut rd = 1u16.to_be_bytes().to_vec();
                            rd.extend_from_slice(b"n\x00");
                            rd.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 23, 0, 4, 0, 0, 0, 0, 0, 0]);
                            out.extend(frame(b'T', &rd));
                            let mut dr = 1u16.to_be_bytes().to_vec();
                            dr.extend_from_slice(&1u32.to_be_bytes());
                            dr.push(b'1');
                            out.extend(frame(b'D', &dr));
                            out.extend(frame(b'C', b"SELECT 1\x00"));
                        }
                        "insert" => {
                            out.extend(frame(b'1', b""));
                            out.extend(frame(b'2', b""));
                            out.extend(frame(b'n', b""));
                            out.extend(frame(b'N', b"SNOTICE\x00Mhello\x00\x00"));
                            out.extend(frame(b'C', format!("INSERT 0 {}\x00", nparams + 1).as_bytes()));
                        }
                        _ => {
                            out.extend(frame(b'E', b"SERROR\x00C42601\x00Msyntax error at or near \"bad\"\x00\x00"));
                        }
                    }
                    out.extend(frame(b'Z', b"I"));
                    send(&mut sock, out);
                }
                _ => {}
            }
        }
    });
    (addr, handle)
}

fn b64_encode(data: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn b64_decode(s: &str) -> Vec<u8> {
    let val = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        _ => 63,
    };
    let b: Vec<u8> = s.bytes().filter(|&c| c != b'=').collect();
    let mut out = Vec::new();
    for chunk in b.chunks(4) {
        let mut n = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            n |= (val(c) as u32) << (18 - 6 * i);
        }
        for i in 0..chunk.len() - 1 {
            out.push((n >> (16 - 8 * i)) as u8);
        }
    }
    out
}

/// Backend that demands SCRAM-SHA-256 for `password` and, when `corrupt` is set, answers with a wrong server signature.
fn fake_scram_server(password: &'static str, corrupt: bool) -> (String, std::thread::JoinHandle<()>) {
    use mora::kdf::{hmac_sha256_raw, pbkdf2_sha256, sha256_raw};
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let handle = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let frame = |tag: u8, body: &[u8]| {
            let mut f = vec![tag];
            f.extend_from_slice(&((body.len() + 4) as u32).to_be_bytes());
            f.extend_from_slice(body);
            f
        };
        let auth = |code: u32, text: &str| {
            let mut b = code.to_be_bytes().to_vec();
            b.extend_from_slice(text.as_bytes());
            frame(b'R', &b)
        };
        let mut len = [0u8; 4];
        sock.read_exact(&mut len).unwrap();
        let mut startup = vec![0u8; u32::from_be_bytes(len) as usize - 4];
        sock.read_exact(&mut startup).unwrap();
        sock.write_all(&auth(10, "SCRAM-SHA-256\0\0")).unwrap();
        let read_p = |sock: &mut std::net::TcpStream| {
            let mut head = [0u8; 5];
            sock.read_exact(&mut head).unwrap();
            assert_eq!(head[0], b'p');
            let mut body = vec![0u8; u32::from_be_bytes(head[1..5].try_into().unwrap()) as usize - 4];
            sock.read_exact(&mut body).unwrap();
            body
        };
        let first = read_p(&mut sock);
        let mech_end = first.iter().position(|&c| c == 0).unwrap();
        assert_eq!(&first[..mech_end], b"SCRAM-SHA-256");
        let msg = String::from_utf8(first[mech_end + 5..].to_vec()).unwrap();
        let bare = msg.strip_prefix("n,,").unwrap().to_string();
        let client_nonce = bare.split("r=").nth(1).unwrap().to_string();
        let nonce = format!("{client_nonce}SERVEREXT");
        let salt = b"0123456789abcdef";
        let server_first = format!("r={nonce},s={},i=4096", b64_encode(salt));
        sock.write_all(&auth(11, &server_first)).unwrap();
        let fin = String::from_utf8(read_p(&mut sock)).unwrap();
        let (without_proof, proof_b64) = fin.split_once(",p=").unwrap();
        let salted = pbkdf2_sha256(password.as_bytes(), salt, 4096, 32).unwrap();
        let client_key = hmac_sha256_raw(&salted, b"Client Key");
        let stored = sha256_raw(&client_key);
        let am = format!("{bare},{server_first},{without_proof}");
        let sig = hmac_sha256_raw(&stored, am.as_bytes());
        let proof = b64_decode(proof_b64);
        let recovered: Vec<u8> = proof.iter().zip(sig.iter()).map(|(a, b)| a ^ b).collect();
        if sha256_raw(&recovered).to_vec() != stored.to_vec() {
            sock.write_all(&frame(b'E', b"SFATAL\0C28P01\0Mpassword authentication failed\0\0")).unwrap();
            return;
        }
        let server_key = hmac_sha256_raw(&salted, b"Server Key");
        let mut server_sig = hmac_sha256_raw(&server_key, am.as_bytes());
        if corrupt {
            server_sig[0] ^= 1;
        }
        let mut out = auth(12, &format!("v={}", b64_encode(&server_sig)));
        out.extend(auth(0, ""));
        out.extend(frame(b'Z', b"I"));
        sock.write_all(&out).unwrap();
        let mut rest = [0u8; 1];
        let _ = sock.read(&mut rest);
    });
    (addr, handle)
}

#[test]
fn postgres_scram_login_checks_the_server_signature_in_both_backends() {
    let dir = TempDirGuard::new("native_pg_scram");
    let source = dir.file("pgs.mr");
    let executable = exe_file(&dir, "pgs");
    let pkg = Path::new(env!("CARGO_MANIFEST_DIR")).join("packages/net/postgres/src");
    for f in ["postgres.mr", "pg_scram.mr", "pg_client.mr"] {
        fs::copy(pkg.join(f), dir.file(f)).unwrap();
    }
    fs::write(&source, r#"import "./pg_client.mr"

fn main() {
    let t = PgTarget { addr: env.get_or("PG_ADDR", ""), user: "u", password: env.get_or("PG_PW", ""), database: "d", sslmode: "disable", sslrootcert: "", timeout_ms: 5000 }
    match pg_open(t) {
        Ok(s) => print("opened"),
        Err(e) => print("err:" + e),
    }
}
"#).unwrap();
    let build = Command::new(mora_bin())
        .env("MORA_NATIVE_COMPILER", "rust")
        .args(["build", "--native"])
        .arg(&source)
        .arg("-o")
        .arg(&executable)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
    let cases: [(&str, bool, &str, &str); 3] = [
        ("s3cret", false, "s3cret", "opened"),
        ("s3cret", true, "s3cret", "err:postgres: server SCRAM signature is wrong"),
        ("s3cret", false, "wrong", "err:28P01: password authentication failed"),
    ];
    for (server_pw, corrupt, client_pw, want) in cases {
        for native in [false, true] {
            let (addr, server) = fake_scram_server(server_pw, corrupt);
            let mut cmd = if native {
                Command::new(&executable)
            } else {
                let mut c = Command::new(mora_bin());
                c.arg("run").arg(&source);
                c
            };
            let out = cmd.env("PG_ADDR", &addr).env("PG_PW", client_pw).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), want, "native={native} corrupt={corrupt} pw={client_pw}");
            server.join().unwrap();
        }
    }
}

#[test]
fn postgres_client_talks_to_a_fake_server_same_in_both_backends() {
    let dir = TempDirGuard::new("native_pg_client");
    let source = dir.file("pg.mr");
    let executable = exe_file(&dir, "pg");
    let pkg = Path::new(env!("CARGO_MANIFEST_DIR")).join("packages/net/postgres/src");
    for f in ["postgres.mr", "pg_scram.mr", "pg_client.mr"] {
        fs::copy(pkg.join(f), dir.file(f)).unwrap();
    }
    let run = |native: bool| -> String {
        let (addr, server) = fake_postgres_server();
        let program = format!(
            r#"import "./pg_client.mr"

fn show(r: Result[PgResult, str]) -> str {{
    return match r {{
        Ok(x) => x.tag + "|" + str(x.rows.len()) + "|" + x.tx_status,
        Err(e) => "err:" + e,
    }}
}}

fn main() {{
    let t = PgTarget {{ addr: "{addr}", user: "u", password: "", database: "d", sslmode: "disable", sslrootcert: "", timeout_ms: 5000 }}
    let s = match pg_open(t) {{
        Ok(x) => x,
        Err(e) => {{
            print("open failed: " + e)
            return
        }},
    }}
    print(show(pg_query(s, "select 1", [])))
    print(show(pg_query(s, "bad", [])))
    print(show(pg_query(s, "select 1", [])))
    print(str(match pg_exec(s, "insert", [Some("a"), None]) {{ Ok(n) => n, Err(_) => -1 }}))
    pg_close(s)
}}
"#
        );
        fs::write(&source, program).unwrap();
        let out = if native {
            let build = Command::new(mora_bin())
                .env("MORA_NATIVE_COMPILER", "rust")
                .args(["build", "--native"])
                .arg(&source)
                .arg("-o")
                .arg(&executable)
                .output()
                .unwrap();
            assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
            Command::new(&executable).output().unwrap()
        } else {
            Command::new(mora_bin()).arg("run").arg(&source).output().unwrap()
        };
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        server.join().unwrap();
        String::from_utf8_lossy(&out.stdout).to_string()
    };
    let want = "SELECT 1|1|I\nerr:42601: syntax error at or near \"bad\"\nSELECT 1|1|I\n3\n";
    assert_eq!(run(false), want);
    assert_eq!(run(true), want);
}
