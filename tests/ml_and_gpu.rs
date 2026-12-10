// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

mod common;
#[allow(unused_imports)]
use common::*;

#[test]
fn p2_gguf_quantized_local_inference() {
    use mora::gguf::{
        f32_to_bf16, f32_to_f16, quantize_q4_0, quantize_q8_0, write_gguf_v3, GgmlType,
        GgufMetaValue, GgufWriteTensor,
    };

    let dir = TempDirGuard::new("p2_gguf");
    let gguf_path = dir.file("tiny_model.gguf");

    // 32 x 16 = 512 elements (divisible by 32), bias 16 elements (f16)
    let mut w_data = vec![0.05f32; 32 * 16];
    // Make column 7 strongly positive so sum of column 7 dominates argmax
    for r in 0..32 {
        w_data[r * 16 + 7] = 1.5;
    }
    let b_data: Vec<f32> = (0..16).map(|i| if i == 7 { 2.0 } else { -5.0 }).collect();
    let aux_q4_data = vec![0.25f32; 32];
    let aux_bf16_data = [0.5f32; 32];

    let bytes = write_gguf_v3(
        &[(
            "general.architecture",
            GgufMetaValue::Str("mora-mlp".into()),
        )],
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
                raw_bytes: b_data
                    .iter()
                    .flat_map(|v| f32_to_f16(*v).to_le_bytes())
                    .collect(),
            },
            GgufWriteTensor {
                name: "aux.q4",
                shape: vec![32],
                ggml_type: GgmlType::Q4_0,
                raw_bytes: quantize_q4_0(&aux_q4_data).unwrap(),
            },
            GgufWriteTensor {
                name: "aux.bf16",
                shape: vec![32],
                ggml_type: GgmlType::BF16,
                raw_bytes: aux_bf16_data
                    .iter()
                    .flat_map(|v| f32_to_bf16(*v).to_le_bytes())
                    .collect(),
            },
        ],
    )
    .unwrap();
    fs::write(&gguf_path, bytes).unwrap();

    // 1. Run examples/local_gguf_inference.mr with zero API key
    let gguf_mr = repo_path("examples/local_gguf_inference.mr");
    let run_out = Command::new(mora_bin())
        .arg("run")
        .arg(&gguf_mr)
        .env("MORA_GGUF_PATH", &gguf_path)
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "local_gguf_inference failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    let stdout = String::from_utf8_lossy(&run_out.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(
        lines,
        vec!["arch=mora-mlp", "tensors=4", "[2, 16]", "argmax=7"]
    );

    // 2. Build standalone bundle binary and run it directly
    let gguf_bin = dir.file("local_gguf_app");
    let bld = Command::new(mora_bin())
        .arg("build")
        .arg(&gguf_mr)
        .arg("-o")
        .arg(&gguf_bin)
        .output()
        .unwrap();
    assert!(bld.status.success());
    let bin_out = Command::new(&gguf_bin)
        .env("MORA_GGUF_PATH", &gguf_path)
        .output()
        .unwrap();
    assert!(bin_out.status.success());
    assert_eq!(String::from_utf8_lossy(&bin_out.stdout), stdout);

    // 3. Unannotated gguf.load fails check with E0304, and mismatched runtime shape raises "shape"
    let bad_unannotated = dir.file("bad_gguf.mr");
    fs::write(
        &bad_unannotated,
        "fn main() {\n    let w = gguf.load(\"x.gguf\", \"w\")\n    print(w.shape)\n}\n",
    )
    .unwrap();
    let chk_bad = Command::new(mora_bin())
        .arg("check")
        .arg(&bad_unannotated)
        .output()
        .unwrap();
    assert!(!chk_bad.status.success());
    assert!(String::from_utf8_lossy(&chk_bad.stderr).contains("E0304"));

    let mismatch_mr = dir.file("mismatch_gguf.mr");
    fs::write(
        &mismatch_mr,
        "fn main() {\n    let p = env.get(\"MORA_GGUF_PATH\")\n    try {\n        let bad: f32[8, 8] = gguf.load(p, \"layer0.weight\")\n        print(bad.shape)\n    } catch e {\n        print(e.kind)\n    }\n}\n",
    )
    .unwrap();
    let mis_out = Command::new(mora_bin())
        .arg("run")
        .arg(&mismatch_mr)
        .env("MORA_GGUF_PATH", &gguf_path)
        .output()
        .unwrap();
    assert!(mis_out.status.success());
    assert_eq!(String::from_utf8_lossy(&mis_out.stdout).trim(), "shape");
}

#[test]
fn p2_2_autograd_xor_training_converges() {
    let xor_file = repo_path("examples/train_xor.mr");
    let run_out = Command::new(mora_bin())
        .arg("run")
        .arg(&xor_file)
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "train_xor failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    let stdout = String::from_utf8_lossy(&run_out.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 3, "unexpected output: {}", stdout);
    let init_loss: f32 = lines[0]
        .strip_prefix("initial_loss=")
        .unwrap()
        .parse()
        .unwrap();
    let final_loss: f32 = lines[1]
        .strip_prefix("final_loss=")
        .unwrap()
        .parse()
        .unwrap();
    assert!(init_loss > 0.15, "initial loss too small: {}", init_loss);
    assert!(
        final_loss < 0.05,
        "final loss did not converge: {}",
        final_loss
    );
    assert!(lines[2].starts_with("f32[4, 1]("));

    // Compile-time loss shape check rejects mismatched mse_loss
    let dir = TempDirGuard::new("p2_2_autograd_bad");
    let bad_mr = dir.file("bad_loss.mr");
    fs::write(
        &bad_mr,
        "fn main() {\n    print(mse_loss(ones(2, 3), zeros(2, 4)))\n}\n",
    )
    .unwrap();
    let chk = Command::new(mora_bin())
        .arg("check")
        .arg(&bad_mr)
        .output()
        .unwrap();
    assert!(!chk.status.success());
    assert!(String::from_utf8_lossy(&chk.stderr).contains("E0302"));
}

#[test]
fn p2_2_python_bridge_and_shared_lib_ctypes_interop() {
    let dir = TempDirGuard::new("p2_2_py_shared");

    // 1. Mora -> Python bridge
    let py_mr = repo_path("examples/interop_python.mr");
    let py_out = Command::new(mora_bin())
        .arg("run")
        .arg(&py_mr)
        .output()
        .unwrap();
    assert!(
        py_out.status.success(),
        "interop_python failed: {}",
        String::from_utf8_lossy(&py_out.stderr)
    );
    let py_stdout = String::from_utf8_lossy(&py_out.stdout);
    let lines: Vec<&str> = py_stdout.lines().collect();
    assert_eq!(lines[0], "sqrt=12 hyp=5 rows=2");
    assert_eq!(lines[1], "f32[2]([3.0000, 7.0000])");

    // 2. Mora -> C shared library (.so) + header (.h) called back from Python ctypes
    let kernel_mr = repo_path("examples/native_kernel.mr");
    let so_path = dir.file("libkernel.so");
    let hdr_path = dir.file("kernel.h");
    let bld = Command::new(mora_bin())
        .arg("build")
        .arg(&kernel_mr)
        .arg("-o")
        .arg(&so_path)
        .arg("--shared")
        .arg("--emit-header")
        .arg(&hdr_path)
        .output()
        .unwrap();
    assert!(
        bld.status.success(),
        "shared build failed: {}",
        String::from_utf8_lossy(&bld.stderr)
    );

    let hdr = fs::read_to_string(&hdr_path).unwrap();
    assert!(hdr.contains("typedef struct"));
    assert!(hdr.contains("MoraTensor;"));
    assert!(hdr.contains("MoraTensor mora_tensor_view("));
    assert!(hdr.contains("void mora_free_tensor("));
    assert!(hdr.contains("MoraTensor mora_dense_relu("));
    assert!(hdr.contains("float mora_dot4("));

    let py_check = format!(
        r#"import ctypes

class MoraTensor(ctypes.Structure):
    _fields_ = [
        ("dims", ctypes.c_int64 * 8),
        ("rank", ctypes.c_size_t),
        ("len", ctypes.c_size_t),
        ("data", ctypes.POINTER(ctypes.c_float)),
    ]

lib = ctypes.CDLL({so_path:?})
lib.mora_dense_relu.argtypes = [MoraTensor, MoraTensor, MoraTensor]
lib.mora_dense_relu.restype = MoraTensor
lib.mora_dot4.argtypes = [MoraTensor, MoraTensor]
lib.mora_dot4.restype = ctypes.c_float
lib.mora_free_tensor.argtypes = [MoraTensor]
lib.mora_free_tensor.restype = None

def make_tensor(vals, shape):
    arr = (ctypes.c_float * len(vals))(*vals)
    t = MoraTensor()
    t.rank = len(shape)
    t.len = len(vals)
    for i, d in enumerate(shape):
        t.dims[i] = d
    t.data = arr
    return t, arr

x, _ax = make_tensor([1.0] * 32, [2, 16])
w, _aw = make_tensor([0.25] * 128, [16, 8])
b, _ab = make_tensor([0.5] * 8, [8])
out = lib.mora_dense_relu(x, w, b)
assert out.rank == 2 and out.dims[0] == 2 and out.dims[1] == 8 and out.len == 16
vals = [out.data[i] for i in range(out.len)]
lib.mora_free_tensor(out)
assert all(abs(v - 4.5) < 1e-5 for v in vals), vals

a, _aa = make_tensor([2.0, 2.0, 2.0, 2.0], [4])
v, _av = make_tensor([3.0, 3.0, 3.0, 3.0], [4])
dot = lib.mora_dot4(a, v)
assert abs(dot - 24.0) < 1e-5, dot
print("CTYPES_OK")
"#,
        so_path = so_path.to_string_lossy().as_ref()
    );
    let ctypes_out = Command::new("python3")
        .arg("-c")
        .arg(&py_check)
        .output()
        .unwrap();
    assert!(
        ctypes_out.status.success(),
        "python ctypes call into libkernel.so failed: {}",
        String::from_utf8_lossy(&ctypes_out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&ctypes_out.stdout).trim(),
        "CTYPES_OK"
    );
}

#[test]
fn p3_fs_and_gguf_save_checkpoint_roundtrip() {
    let dir = TempDirGuard::new("p3_ckpt");
    let ckpt_path = dir.file("ckpt.gguf");
    let report_path = dir.file("report.txt");
    let ckpt_mr = repo_path("examples/checkpoint_gguf.mr");

    let run = Command::new(mora_bin())
        .args(["run", ckpt_mr.to_str().unwrap()])
        .env("MORA_CKPT_PATH", &ckpt_path)
        .env("MORA_CKPT_REPORT", &report_path)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "checkpoint_gguf failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let out = String::from_utf8_lossy(&run.stdout);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], "arch=mora-transformer step=42 count=3");
    assert_eq!(lines[1], "mean_f32=1");
    assert!(lines[2].starts_with("mean_q8="));
    assert!(lines[3].starts_with("mean_q4="));

    // Upsert metadata and replace one tensor while preserving previously saved tensors
    let upsert_mr = dir.file("upsert.mr");
    fs::write(
        &upsert_mr,
        r#"
fn main() {
    let p = env.get("MORA_CKPT_PATH")
    gguf.set_meta(p, "checkpoint.step", "99")
    gguf.save(p, "w_f32", ones(2, 16) * 4.0, "f16")
    let step = gguf.meta(p, "checkpoint.step")
    let kept: f32[2, 16] = gguf.load(p, "w_q8")
    let updated: f32[2, 16] = gguf.load(p, "w_f32")
    print(step + " " + str(mean(kept)) + " " + str(mean(updated)))
}
"#,
    )
    .unwrap();
    let run2 = Command::new(mora_bin())
        .args(["run", upsert_mr.to_str().unwrap()])
        .env("MORA_CKPT_PATH", &ckpt_path)
        .output()
        .unwrap();
    assert!(
        run2.status.success(),
        "upsert failed: {}",
        String::from_utf8_lossy(&run2.stderr)
    );
    let out2 = String::from_utf8_lossy(&run2.stdout);
    assert!(out2.trim().starts_with("99 2."));
    assert!(out2.trim().ends_with(" 4"));
}

#[test]
fn p3_transformer_primitives_and_native_gguf_llm_parity() {
    use mora::gguf::{
        f32_to_bf16, f32_to_f16, quantize_q4_0, quantize_q8_0, write_gguf_v3, GgmlType,
        GgufMetaValue, GgufWriteTensor,
    };

    let dir = TempDirGuard::new("p3_tiny_llm");
    let gguf_path = dir.file("tiny_llm.gguf");
    let llm_mr = repo_path("examples/tiny_llm/main.mr");

    // 1. Verify synthetic fallback parity across interpreter, --vm, and --native
    let nat_bin = dir.file("tiny_llm_native");
    let bld = Command::new(mora_bin())
        .args([
            "build",
            llm_mr.to_str().unwrap(),
            "-o",
            nat_bin.to_str().unwrap(),
            "--native",
        ])
        .output()
        .unwrap();
    assert!(
        bld.status.success(),
        "tiny_llm native build failed: {}",
        String::from_utf8_lossy(&bld.stderr)
    );

    let interp_syn = Command::new(mora_bin())
        .args(["run", llm_mr.to_str().unwrap()])
        .env("MORA_TINY_LLM_GGUF", "")
        .output()
        .unwrap();
    let vm_syn = Command::new(mora_bin())
        .args(["run", llm_mr.to_str().unwrap(), "--vm"])
        .env("MORA_TINY_LLM_GGUF", "")
        .output()
        .unwrap();
    let nat_syn = Command::new(&nat_bin)
        .env("MORA_TINY_LLM_GGUF", "")
        .output()
        .unwrap();
    assert!(interp_syn.status.success() && vm_syn.status.success() && nat_syn.status.success());
    assert_eq!(vm_syn.stdout, interp_syn.stdout);
    assert_eq!(nat_syn.stdout, interp_syn.stdout);

    // 2. Build multi-quant GGUF covering F32, F16, BF16, Q8_0, and Q4_0 and assert parity
    let mut tok_emb = vec![0.1f32; 16 * 32];
    for r in 0..16 {
        for c in 0..32 {
            tok_emb[r * 32 + c] = ((r + c) % 5) as f32 * 0.25 - 0.3;
        }
    }
    let rms_w = [1.0f32; 32];
    let wq: Vec<f32> = (0..32 * 32)
        .map(|i| ((i % 7) as f32 - 3.0) * 0.05)
        .collect();
    let wk: Vec<f32> = (0..32 * 32)
        .map(|i| ((i % 5) as f32 - 2.0) * 0.05)
        .collect();
    let wv: Vec<f32> = (0..32 * 32)
        .map(|i| ((i % 9) as f32 - 4.0) * 0.04)
        .collect();
    let w_gate = vec![0.05f32; 32 * 64];
    let w_up = vec![0.05f32; 32 * 64];
    let w_down = vec![0.05f32; 64 * 32];
    let mut lm_head = vec![-0.1f32; 32 * 16];
    for r in 0..32 {
        lm_head[r * 16 + 11] = 0.8;
    }

    let bytes = write_gguf_v3(
        &[(
            "general.architecture",
            GgufMetaValue::Str("tiny-mora-llm".into()),
        )],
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
                raw_bytes: wq
                    .iter()
                    .flat_map(|v| f32_to_f16(*v).to_le_bytes())
                    .collect(),
            },
            GgufWriteTensor {
                name: "wk",
                shape: vec![32, 32],
                ggml_type: GgmlType::BF16,
                raw_bytes: wk
                    .iter()
                    .flat_map(|v| f32_to_bf16(*v).to_le_bytes())
                    .collect(),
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
                raw_bytes: w_down
                    .iter()
                    .flat_map(|v| f32_to_f16(*v).to_le_bytes())
                    .collect(),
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
    fs::write(&gguf_path, bytes).unwrap();

    let interp_g = Command::new(mora_bin())
        .args(["run", llm_mr.to_str().unwrap()])
        .env("MORA_TINY_LLM_GGUF", &gguf_path)
        .output()
        .unwrap();
    let vm_g = Command::new(mora_bin())
        .args(["run", llm_mr.to_str().unwrap(), "--vm"])
        .env("MORA_TINY_LLM_GGUF", &gguf_path)
        .output()
        .unwrap();
    let nat_g = Command::new(&nat_bin)
        .env("MORA_TINY_LLM_GGUF", &gguf_path)
        .output()
        .unwrap();
    assert!(
        interp_g.status.success(),
        "interp gguf err: {}",
        String::from_utf8_lossy(&interp_g.stderr)
    );
    assert!(
        vm_g.status.success(),
        "vm gguf err: {}",
        String::from_utf8_lossy(&vm_g.stderr)
    );
    assert!(
        nat_g.status.success(),
        "native gguf err: {}",
        String::from_utf8_lossy(&nat_g.stderr)
    );

    let s_interp = String::from_utf8_lossy(&interp_g.stdout);
    let s_vm = String::from_utf8_lossy(&vm_g.stdout);
    let s_nat = String::from_utf8_lossy(&nat_g.stdout);
    assert!(s_interp.contains("arch=tiny-mora-llm"));
    assert_eq!(s_vm, s_interp, "VM GGUF output differs from Interpreter");
    assert_eq!(
        s_nat, s_interp,
        "Native GGUF output differs from Interpreter"
    );

    // 3. Verify native AssertTensorShape rejects wrong GGUF shape at runtime with E0402
    let bad_shape_mr = dir.file("bad_gguf_shape.mr");
    let bad_shape_bin = dir.file("bad_gguf_shape_bin");
    fs::write(
        &bad_shape_mr,
        "fn main() {\n    let p = env.get(\"MORA_TINY_LLM_GGUF\")\n    let w: f32[4, 4] = gguf.load(p, \"wq\")\n    print(w.shape)\n}\n",
    )
    .unwrap();
    let bld_bad = Command::new(mora_bin())
        .args([
            "build",
            bad_shape_mr.to_str().unwrap(),
            "-o",
            bad_shape_bin.to_str().unwrap(),
            "--native",
        ])
        .output()
        .unwrap();
    assert!(bld_bad.status.success());
    let run_bad = Command::new(&bad_shape_bin)
        .env("MORA_TINY_LLM_GGUF", &gguf_path)
        .output()
        .unwrap();
    assert!(!run_bad.status.success());
    assert!(String::from_utf8_lossy(&run_bad.stderr).contains("E0402"));
}

#[test]
fn p3_multicore_native_matmul_parity() {
    let dir = TempDirGuard::new("p3_mt_gemm");
    let mm_mr = dir.file("matmul_256.mr");
    let mm_bin = dir.file("matmul_256_bin");
    fs::write(
        &mm_mr,
        r#"
fn main() {
    let a = ones(256, 256) * 0.25
    let b = ones(256, 256) * 0.5
    var acc = zeros(256, 256)
    var i = 0
    while i < 4 {
        acc = a @ b
        i = i + 1
    }
    print(sum(acc))
}
"#,
    )
    .unwrap();

    let vm_out = Command::new(mora_bin())
        .args(["run", mm_mr.to_str().unwrap(), "--vm"])
        .output()
        .unwrap();
    assert!(
        vm_out.status.success(),
        "vm matmul failed: {}",
        String::from_utf8_lossy(&vm_out.stderr)
    );

    let bld = Command::new(mora_bin())
        .args([
            "build",
            mm_mr.to_str().unwrap(),
            "-o",
            mm_bin.to_str().unwrap(),
            "--native",
        ])
        .output()
        .unwrap();
    assert!(
        bld.status.success(),
        "native matmul build failed: {}",
        String::from_utf8_lossy(&bld.stderr)
    );

    let t1 = Command::new(&mm_bin)
        .env("MORA_NUM_THREADS", "1")
        .output()
        .unwrap();
    let t4 = Command::new(&mm_bin)
        .env("MORA_NUM_THREADS", "4")
        .output()
        .unwrap();
    assert!(t1.status.success() && t4.status.success());
    assert_eq!(t1.stdout, t4.stdout);
    assert_eq!(t4.stdout, vm_out.stdout);
}

#[test]
fn p7_gguf_k_quants_q4_k_and_q6_k_parity_across_interp_vm_and_native() {
    let dir = TempDirGuard::new("p7_kquant");
    let gguf_path = dir.file("kquant_model.gguf");
    let save_mr = dir.file("save_kq.mr");
    let infer_mr = dir.file("infer_kq.mr");
    let native_bin = dir.file("infer_kq_native");

    // 1. Create a GGUF file containing Q4_K_M (256 elems) and Q6_K (512 elems) via gguf.save
    fs::write(
        &save_mr,
        r#"
fn main() {
    let p = env.get("MORA_TEST_KQ_GGUF")
    gguf.set_meta(p, "general.architecture", "mora-kquant-e2e")
    let base_q4 = (ones(8, 32) * 0.5) + (rand(8, 32) - 0.5) * 0.4
    let base_q6 = (ones(16, 32) * -0.25) + (rand(16, 32) - 0.5) * 0.6
    gguf.save(p, "w_q4k", base_q4, "q4_k_m")
    gguf.save(p, "w_q6k", base_q6, "q6_k")
    gguf.save(p, "w_q4_ref", base_q4, "f32")
    gguf.save(p, "w_q6_ref", base_q6, "f32")
    print("saved")
}
"#,
    )
    .unwrap();

    let save_out = Command::new(mora_bin())
        .arg("run")
        .arg(&save_mr)
        .env("MORA_TEST_KQ_GGUF", &gguf_path)
        .output()
        .unwrap();
    assert!(
        save_out.status.success(),
        "save_kq failed: {}",
        String::from_utf8_lossy(&save_out.stderr)
    );

    // Inspect binary GGUF header directly: type 12 (Q4_K) and type 14 (Q6_K)
    let gf = mora::gguf::GgufFile::open(&gguf_path).unwrap();
    let t4 = gf.tensors.iter().find(|t| t.name == "w_q4k").unwrap();
    let t6 = gf.tensors.iter().find(|t| t.name == "w_q6k").unwrap();
    assert_eq!(t4.ggml_type, 12);
    assert_eq!(t6.ggml_type, 14);

    fs::write(
        &infer_mr,
        r#"
fn main() {
    let p = env.get("MORA_TEST_KQ_GGUF")
    let arch = gguf.meta(p, "general.architecture")
    let w1: f32[8, 32] = gguf.load(p, "w_q4k")
    let w2: f32[16, 32] = gguf.load(p, "w_q6k")
    let ref1: f32[8, 32] = gguf.load(p, "w_q4_ref")
    let ref2: f32[16, 32] = gguf.load(p, "w_q6_ref")
    let x = ones(2, 8) * 0.5
    let h = relu(x @ w1)
    let out = h @ transpose(w2)
    print("arch=" + arch)
    print("out_mean=" + str(mean(out)))
    print("q4_mse=" + str(mean((w1 - ref1) * (w1 - ref1))))
    print("q6_mse=" + str(mean((w2 - ref2) * (w2 - ref2))))
    print("sum=" + str(sum(out)))
}
"#,
    )
    .unwrap();

    let build_out = Command::new(mora_bin())
        .arg("build")
        .arg(&infer_mr)
        .arg("-o")
        .arg(&native_bin)
        .arg("--native")
        .output()
        .unwrap();
    assert!(
        build_out.status.success(),
        "native build for kquant failed: {}",
        String::from_utf8_lossy(&build_out.stderr)
    );

    let out_interp = Command::new(mora_bin())
        .arg("run")
        .arg(&infer_mr)
        .env("MORA_TEST_KQ_GGUF", &gguf_path)
        .output()
        .unwrap();
    let out_vm = Command::new(mora_bin())
        .arg("run")
        .arg("--vm")
        .arg(&infer_mr)
        .env("MORA_TEST_KQ_GGUF", &gguf_path)
        .output()
        .unwrap();
    let out_native = Command::new(&native_bin)
        .env("MORA_TEST_KQ_GGUF", &gguf_path)
        .output()
        .unwrap();

    for (name, res) in [
        ("interp", &out_interp),
        ("vm", &out_vm),
        ("native", &out_native),
    ] {
        assert!(
            res.status.success(),
            "{} kquant run failed: stderr={}",
            name,
            String::from_utf8_lossy(&res.stderr)
        );
    }

    let s_interp = String::from_utf8_lossy(&out_interp.stdout);
    let s_vm = String::from_utf8_lossy(&out_vm.stdout);
    let s_nat = String::from_utf8_lossy(&out_native.stdout);

    assert!(s_nat.contains("arch=mora-kquant-e2e"), "stdout={}", s_nat);
    assert_eq!(s_interp, s_vm, "interp vs vm mismatch");

    let q4_mse = parse_prefixed_f32(&s_nat, "q4_mse=");
    let q6_mse = parse_prefixed_f32(&s_nat, "q6_mse=");
    assert!(q4_mse < 0.005, "q4_mse too high: {}", q4_mse);
    assert!(q6_mse < 0.0005, "q6_mse too high: {}", q6_mse);

    for key in ["out_mean=", "q4_mse=", "q6_mse=", "sum="] {
        let vi = parse_prefixed_f32(&s_interp, key);
        let vv = parse_prefixed_f32(&s_vm, key);
        let vn = parse_prefixed_f32(&s_nat, key);
        let tol = 1e-4_f32.max(1e-5 * vi.abs());
        assert!(
            (vi - vv).abs() <= tol,
            "vm drift on {}: {} vs {}",
            key,
            vi,
            vv
        );
        assert!(
            (vi - vn).abs() <= tol,
            "native drift on {}: {} vs {}",
            key,
            vi,
            vn
        );
    }
}

#[test]
fn p7_native_and_vm_autograd_train_xor_parity() {
    let dir = TempDirGuard::new("p7_xor_native");
    let xor_mr = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/train_xor.mr");
    let native_bin = dir.file("train_xor_native");

    let build_out = Command::new(mora_bin())
        .arg("build")
        .arg(&xor_mr)
        .arg("-o")
        .arg(&native_bin)
        .arg("--native")
        .output()
        .unwrap();
    assert!(
        build_out.status.success(),
        "native build for train_xor.mr failed: {}",
        String::from_utf8_lossy(&build_out.stderr)
    );

    let out_interp = Command::new(mora_bin())
        .arg("run")
        .arg(&xor_mr)
        .output()
        .unwrap();
    let out_vm = Command::new(mora_bin())
        .arg("run")
        .arg("--vm")
        .arg(&xor_mr)
        .output()
        .unwrap();
    let out_native = Command::new(&native_bin).output().unwrap();

    for (name, res) in [
        ("interp", &out_interp),
        ("vm", &out_vm),
        ("native", &out_native),
    ] {
        assert!(
            res.status.success(),
            "{} train_xor failed: stderr={}",
            name,
            String::from_utf8_lossy(&res.stderr)
        );
    }

    let s_interp = String::from_utf8_lossy(&out_interp.stdout);
    let s_vm = String::from_utf8_lossy(&out_vm.stdout);
    let s_nat = String::from_utf8_lossy(&out_native.stdout);

    assert_eq!(s_interp, s_vm, "interp vs vm stdout mismatch");

    let init_i = parse_prefixed_f32(&s_interp, "initial_loss=");
    let final_i = parse_prefixed_f32(&s_interp, "final_loss=");
    let init_n = parse_prefixed_f32(&s_nat, "initial_loss=");
    let final_n = parse_prefixed_f32(&s_nat, "final_loss=");
    assert!(init_i > 0.20 && init_n > 0.20);
    assert!(final_i < 0.01 && final_n < 0.01);
    assert!((init_i - init_n).abs() < 1e-4, "{} vs {}", init_i, init_n);
    assert!(
        (final_i - final_n).abs() < 1e-4,
        "{} vs {}",
        final_i,
        final_n
    );

    let preds_i = parse_tensor_preview_vals(&s_interp);
    let preds_n = parse_tensor_preview_vals(&s_nat);
    assert_eq!(preds_i.len(), 4);
    assert_eq!(preds_n.len(), 4);
    assert!(preds_n[0] < 0.12 && preds_n[1] > 0.88 && preds_n[2] > 0.88 && preds_n[3] < 0.12);
    for (a, b) in preds_i.iter().zip(preds_n.iter()) {
        assert!((a - b).abs() < 1e-4, "pred drift: {} vs {}", a, b);
    }
}

#[test]
fn p7_native_and_vm_autograd_all_ops_and_helper_fn_parity() {
    let dir = TempDirGuard::new("p7_ag_all_ops");
    let prog = dir.file("ag_all_ops.mr");
    let native_bin = dir.file("ag_all_ops_native");

    fs::write(
        &prog,
        r#"
fn forward_hidden(x: f32[2, 3], w1: f32[3, 4], b1: f32[4]) -> f32[2, 4] {
    let pre = x @ w1 + b1
    let act = silu(relu(-(-pre))) + 0.05
    return softmax(exp(log(act * 1.0)))
}

fn main() {
    let x: f32[2, 3] = json.parse("[[0.4,-0.2,0.7],[0.1,0.8,-0.5]]", f32[2, 3])
    let targets: f32[2, 2] = json.parse("[[1,0],[0,1]]", f32[2, 2])
    var w1: f32[3, 4] = json.parse("[[0.2,-0.1,0.3,0.4],[-0.3,0.5,0.1,-0.2],[0.1,0.2,-0.4,0.3]]", f32[3, 4])
    var b1: f32[4] = json.parse("[0.1,0.2,-0.1,0.0]", f32[4])
    var w2: f32[2, 4] = json.parse("[[0.3,-0.2,0.4,0.1],[-0.1,0.5,-0.2,0.3]]", f32[2, 4])

    autograd.reset()
    w1 = autograd.track(w1)
    b1 = autograd.track(b1)
    w2 = autograd.track(w2)

    let h = forward_hidden(x, w1, b1)
    let logits = h @ transpose(w2)
    let loss = cross_entropy(logits, targets) + (-(-mean(logits) * 0.01)) + 0.02 * sum(w2 * w2)
    autograd.backward(loss)

    let gw1 = autograd.grad(w1)
    let gb1 = autograd.grad(b1)
    let gw2 = autograd.grad(w2)

    w1 = autograd.detach(w1) - 0.5 * gw1
    b1 = autograd.detach(b1) - (gb1 / 2.0)
    w2 = autograd.detach(w2) - 0.5 * gw2

    print("loss=" + str(loss))
    print("gw1_mean=" + str(mean(gw1)))
    print("gb1_sum=" + str(sum(gb1)))
    print("gw2_mean=" + str(mean(gw2)))
    print("w1_after_sum=" + str(sum(w1)))
}
"#,
    )
    .unwrap();

    let build_out = Command::new(mora_bin())
        .arg("build")
        .arg(&prog)
        .arg("-o")
        .arg(&native_bin)
        .arg("--native")
        .output()
        .unwrap();
    assert!(
        build_out.status.success(),
        "native build for ag_all_ops failed: {}",
        String::from_utf8_lossy(&build_out.stderr)
    );

    let out_interp = Command::new(mora_bin())
        .arg("run")
        .arg(&prog)
        .output()
        .unwrap();
    let out_vm = Command::new(mora_bin())
        .arg("run")
        .arg("--vm")
        .arg(&prog)
        .output()
        .unwrap();
    let out_native = Command::new(&native_bin).output().unwrap();

    for (name, res) in [
        ("interp", &out_interp),
        ("vm", &out_vm),
        ("native", &out_native),
    ] {
        assert!(
            res.status.success(),
            "{} ag_all_ops failed: stderr={}",
            name,
            String::from_utf8_lossy(&res.stderr)
        );
    }

    let s_interp = String::from_utf8_lossy(&out_interp.stdout);
    let s_vm = String::from_utf8_lossy(&out_vm.stdout);
    let s_nat = String::from_utf8_lossy(&out_native.stdout);

    assert_eq!(s_interp, s_vm, "interp vs vm mismatch");
    for key in [
        "loss=",
        "gw1_mean=",
        "gb1_sum=",
        "gw2_mean=",
        "w1_after_sum=",
    ] {
        let vi = parse_prefixed_f32(&s_interp, key);
        let vv = parse_prefixed_f32(&s_vm, key);
        let vn = parse_prefixed_f32(&s_nat, key);
        assert!(vi.is_finite() && vn.is_finite());
        assert!(
            (vi - vv).abs() < 1e-4,
            "vm drift on {}: {} vs {}",
            key,
            vi,
            vv
        );
        assert!(
            (vi - vn).abs() < 1e-4,
            "native drift on {}: {} vs {}",
            key,
            vi,
            vn
        );
    }
}

#[test]
fn p8_gpu_vulkan_live_compute_and_cpu_fallback_parity() {
    let dir = TempDirGuard::new("p8_gpu_vulkan");
    let mr = dir.file("gpu_parity.mr");
    let cpu_bin = dir.file("gpu_parity_cpu");
    let gpu_bin = dir.file("gpu_parity_vk");

    fs::write(
        &mr,
        r#"
fn mlp_fused(
    x: f32[Batch, 128],
    w1: f32[128, 128],
    b1: f32[128],
    w2: f32[128, 64],
    b2: f32[64]
) -> f32[Batch, 64] {
    let h = silu(x @ w1 + b1)
    return relu(h @ w2 + b2)
}

fn main() {
    let x = ones(64, 128) * 0.02
    let w1 = ones(128, 128) * 0.015
    let b1 = ones(128) * 0.03
    let w2 = ones(128, 64) * -0.01
    let b2 = ones(64) * 0.25

    let y = mlp_fused(x, w1, b1, w2, b2)

    let sb = ones(1) * 0.5
    let ys = sigmoid(y @ transpose(ones(16, 64)) + sb)

    let big_a = ones(256, 256) * 0.25
    let big_b = ones(256, 256) * 0.75
    let big_sum = big_a + big_b

    print("mlp_mean=" + str(mean(y)))
    print("sigmoid_mean=" + str(mean(ys)))
    print("elem_mean=" + str(mean(big_sum)))
}
"#,
    )
    .unwrap();

    let b_cpu = Command::new(mora_bin())
        .arg("build")
        .arg(&mr)
        .arg("-o")
        .arg(&cpu_bin)
        .arg("--native")
        .output()
        .unwrap();
    assert!(
        b_cpu.status.success(),
        "cpu build failed: {}",
        String::from_utf8_lossy(&b_cpu.stderr)
    );

    let b_gpu = Command::new(mora_bin())
        .arg("build")
        .arg(&mr)
        .arg("-o")
        .arg(&gpu_bin)
        .arg("--native")
        .arg("--gpu=vulkan")
        .output()
        .unwrap();
    assert!(
        b_gpu.status.success(),
        "vulkan gpu build failed: {}",
        String::from_utf8_lossy(&b_gpu.stderr)
    );

    let out_cpu = Command::new(&cpu_bin).output().unwrap();
    let out_gpu = Command::new(&gpu_bin)
        .env("MORA_GPU_TRACE", "1")
        .env("MORA_GPU_MIN_OPS", "1")
        .output()
        .unwrap();
    let out_fallback = Command::new(&gpu_bin)
        .env("MORA_GPU", "0")
        .env("MORA_GPU_TRACE", "1")
        .output()
        .unwrap();

    for (name, res) in [
        ("cpu", &out_cpu),
        ("vulkan_gpu", &out_gpu),
        ("cpu_fallback", &out_fallback),
    ] {
        assert!(
            res.status.success(),
            "{} run failed: stderr={}",
            name,
            String::from_utf8_lossy(&res.stderr)
        );
    }

    let s_cpu = String::from_utf8_lossy(&out_cpu.stdout);
    let s_gpu = String::from_utf8_lossy(&out_gpu.stdout);
    let s_fb = String::from_utf8_lossy(&out_fallback.stdout);
    let err_gpu = String::from_utf8_lossy(&out_gpu.stderr);
    let err_fb = String::from_utf8_lossy(&out_fallback.stderr);

    assert_eq!(s_cpu, s_fb, "MORA_GPU=0 fallback mismatch vs native CPU");
    assert!(err_fb.contains("disabled via MORA_GPU=0"));
    assert!(err_gpu.contains("[mora-gpu] summary backend=vulkan"));

    for key in ["mlp_mean=", "sigmoid_mean=", "elem_mean="] {
        let vc = parse_prefixed_f32(&s_cpu, key);
        let vg = parse_prefixed_f32(&s_gpu, key);
        assert!(
            (vc - vg).abs() < 1e-3,
            "gpu parity drift on {}: cpu={} vs gpu={}",
            key,
            vc,
            vg
        );
    }

    if err_gpu.contains("available=1") {
        assert!(
            !err_gpu.contains("matmul_dispatches=0 "),
            "expected live Vulkan matmul dispatch on host GPU: {}",
            err_gpu
        );
        assert!(
            !err_gpu.contains("elem_dispatches=0 "),
            "expected live Vulkan elemwise dispatch on host GPU: {}",
            err_gpu
        );
    }
}

#[test]
fn p8_gpu_cuda_metal_shader_emission_and_ir_fusion() {
    let dir = TempDirGuard::new("p8_gpu_emit");
    let mr = dir.file("gpu_emit_test.mr");
    fs::write(
        &mr,
        r#"
fn step(x: f32[8, 16], w: f32[16, 8], b: f32[8]) -> f32[8, 8] {
    return tanh(x @ w + b)
}
fn main() {
    let y = step(ones(8, 16), ones(16, 8), ones(8))
    print(mean(y))
}
"#,
    )
    .unwrap();

    let ir_out = Command::new(mora_bin())
        .arg("ir")
        .arg(&mr)
        .arg("--gpu=vulkan")
        .output()
        .unwrap();
    assert!(
        ir_out.status.success(),
        "mora ir --gpu failed: {}",
        String::from_utf8_lossy(&ir_out.stderr)
    );
    let ir_stdout = String::from_utf8_lossy(&ir_out.stdout);
    let ir_stderr = String::from_utf8_lossy(&ir_out.stderr);
    assert!(ir_stdout.contains("GPU_MATMUL_FUSED("));
    assert!(ir_stdout.contains("act=tanh"));
    assert!(ir_stderr.contains("GpuPlanStats: target=vulkan, fused_matmuls=1"));

    let cu_host = dir.file("host_cuda.cu");
    let cu_kern = dir.file("kernels.cu");
    let b_cu = Command::new(mora_bin())
        .arg("build")
        .arg(&mr)
        .arg("-o")
        .arg(&cu_host)
        .arg("--emit-c")
        .arg("--gpu=cuda")
        .arg("--emit-gpu")
        .arg(&cu_kern)
        .output()
        .unwrap();
    assert!(
        b_cu.status.success(),
        "cuda emit failed: {}",
        String::from_utf8_lossy(&b_cu.stderr)
    );
    let cu_host_src = fs::read_to_string(&cu_host).unwrap();
    let cu_kern_src = fs::read_to_string(&cu_kern).unwrap();
    assert!(cu_host_src.contains("cudaMalloc"));
    assert!(cu_host_src.contains("mora_gpu_matmul_fused"));
    assert!(cu_kern_src.contains("__global__ void mora_cuda_matmul_fused_kernel"));
    assert!(cu_kern_src.contains("__shared__ float tileA"));

    let mtl_host = dir.file("host_metal.mm");
    let mtl_kern = dir.file("kernels.metal");
    let b_mtl = Command::new(mora_bin())
        .arg("build")
        .arg(&mr)
        .arg("-o")
        .arg(&mtl_host)
        .arg("--emit-c")
        .arg("--gpu=metal")
        .arg("--emit-gpu")
        .arg(&mtl_kern)
        .output()
        .unwrap();
    assert!(
        b_mtl.status.success(),
        "metal emit failed: {}",
        String::from_utf8_lossy(&b_mtl.stderr)
    );
    let mtl_host_src = fs::read_to_string(&mtl_host).unwrap();
    let mtl_kern_src = fs::read_to_string(&mtl_kern).unwrap();
    assert!(mtl_host_src.contains("MTLCreateSystemDefaultDevice"));
    assert!(mtl_host_src.contains("mora_gpu_matmul_fused"));
    assert!(mtl_kern_src.contains("#include <metal_stdlib>"));
    assert!(mtl_kern_src.contains("kernel void mora_metal_matmul_fused"));
}

#[test]
fn p79_gpu_autograd_matmul_emit_and_parity() {
    let dir = TempDirGuard::new("p79_gpu_ag");
    let mr = dir.file("ag_gpu.mr");
    fs::write(
        &mr,
        r#"fn main() {
    autograd.reset()
    var x: f32[2, 4] = json.parse("[[1.0, 2.0, -1.0, 0.5], [0.5, -1.5, 2.0, 1.0]]", f32[2, 4])
    var w: f32[4, 3] = json.parse("[[0.1, -0.2, 0.3], [0.4, 0.1, -0.1], [-0.3, 0.2, 0.5], [0.2, 0.3, -0.2]]", f32[4, 3])
    var rw: f32[3] = json.parse("[1.0, 1.0, 1.0]", f32[3])
    x = autograd.track(x)
    w = autograd.track(w)
    rw = autograd.track(rw)
    let h = rmsnorm(x @ w, rw, 0.00001)
    let loss = mean(tanh(h))
    autograd.backward(loss)
    let gx = autograd.grad(x)
    let gw = autograd.grad(w)
    print(str(sum(gx)) + "|" + str(sum(gw)))
}
"#,
    )
    .unwrap();

    for (flag, ext) in [
        ("--gpu=cuda", "cu"),
        ("--gpu=metal", "mm"),
        ("--gpu=vulkan", "c"),
    ] {
        let host = dir.file(&format!("ag_host.{ext}"));
        let out = Command::new(mora_bin())
            .args(["build", "--native", "--emit-c", flag])
            .arg(&mr)
            .arg("-o")
            .arg(&host)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "emit {flag} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let c_src = fs::read_to_string(&host).unwrap();
        assert!(
            c_src.contains("mora_gpu_matmul_tensor(&g_mora_ag.arena, gout_t, bt)"),
            "{flag} missing GPU matmul in MORA_AG_MATMUL backward"
        );
        assert!(
            c_src.contains("mora_gpu_matmul_tensor(&g_mora_ag.arena, at, gout_t)"),
            "{flag} missing GPU matmul in MORA_AG_MATMUL backward (rhs)"
        );
        assert!(
            c_src.contains("mora_gpu_broadcast_op("),
            "{flag} missing GPU broadcast op in autograd runtime"
        );
    }

    let interp = Command::new(mora_bin())
        .args(["run"])
        .arg(&mr)
        .output()
        .unwrap();
    assert!(interp.status.success());

    let nat_cpu = dir.file("ag_cpu");
    let b_cpu = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&mr)
        .arg("-o")
        .arg(&nat_cpu)
        .output()
        .unwrap();
    assert!(
        b_cpu.status.success(),
        "build cpu failed: {}",
        String::from_utf8_lossy(&b_cpu.stderr)
    );
    let r_cpu = Command::new(&nat_cpu).output().unwrap();
    assert!(r_cpu.status.success());

    let nat_vk = dir.file("ag_vk");
    let b_vk = Command::new(mora_bin())
        .args(["build", "--native", "--gpu=vulkan"])
        .arg(&mr)
        .arg("-o")
        .arg(&nat_vk)
        .output()
        .unwrap();
    assert!(
        b_vk.status.success(),
        "build --gpu=vulkan failed: {}",
        String::from_utf8_lossy(&b_vk.stderr)
    );
    let r_vk = Command::new(&nat_vk)
        .env_remove("MORA_GPU")
        .env("MORA_GPU_TRACE", "1")
        .env("MORA_GPU_MIN_OPS", "1")
        .output()
        .unwrap();
    let r_fallback = Command::new(&nat_vk)
        .env("MORA_GPU", "0")
        .env("MORA_GPU_TRACE", "1")
        .env("MORA_GPU_MIN_OPS", "1")
        .output()
        .unwrap();
    for (name, result) in [("vulkan", &r_vk), ("cpu fallback", &r_fallback)] {
    assert!(
            result.status.success(),
            "{name} run failed: {}",
            String::from_utf8_lossy(&result.stderr)
    );
    }

    if !cfg!(windows) {
        let vk_err = String::from_utf8_lossy(&r_vk.stderr);
        let summary = vk_err
            .lines()
            .find(|line| line.contains("[mora-gpu] summary backend=vulkan"))
            .expect("missing Vulkan GPU trace summary");
        let available = summary
            .split_whitespace()
            .find_map(|field| field.strip_prefix("available="))
            .expect("missing Vulkan availability in trace");
        if available == "1" {
            let matmul_dispatches: u64 = summary
                .split_whitespace()
                .find_map(|field| field.strip_prefix("matmul_dispatches="))
                .expect("missing Vulkan matmul dispatch count")
                .parse()
                .expect("invalid Vulkan matmul dispatch count");
            assert!(
                matmul_dispatches >= 3,
                "expected forward and both backward Vulkan matmul dispatches: {summary}"
            );
        } else {
            assert_eq!(available, "0", "invalid Vulkan availability: {summary}");
        }
        assert!(String::from_utf8_lossy(&r_fallback.stderr).contains("disabled via MORA_GPU=0"));
    }

    let parse_gradients = |output: &[u8]| {
        let text = String::from_utf8_lossy(output);
        let values: Vec<f32> = text.trim().split('|').map(|v| v.parse().unwrap()).collect();
        assert_eq!(values.len(), 2, "expected two gradient sums: {text}");
        values
    };
    let interp_nums = parse_gradients(&interp.stdout);
    let cpu_nums = parse_gradients(&r_cpu.stdout);
    let vk_nums = parse_gradients(&r_vk.stdout);
    let fallback_nums = parse_gradients(&r_fallback.stdout);
    for i in 0..2 {
        assert!((interp_nums[i] - cpu_nums[i]).abs() < 1e-5);
        assert!((cpu_nums[i] - fallback_nums[i]).abs() < 1e-5);
        assert!(
            (fallback_nums[i] - vk_nums[i]).abs() < 1e-3,
            "gradient {i}: CPU fallback={} Vulkan={}",
            fallback_nums[i],
            vk_nums[i]
        );
    }
}
