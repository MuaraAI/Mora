// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
#![cfg(all(feature = "cli", not(windows)))]

mod common;

use common::TempDirGuard;
use std::fs;
use std::process::Command;

#[test]
fn cuda_allocation_failure_preserves_bias_and_activation() {
    let emitted = mora::gpu::emit_cuda_gpu_runtime();
    let start = emitted.find("static MoraTensor mora_tensor_relu").unwrap();
    let end = emitted
        .find("static MoraTensor mora_gpu_matmul_tensor")
        .unwrap();
    let runtime = emitted[start..end].replace(
        "mora_cuda_matmul_fused_kernel<<<grid, block>>>",
        "mora_cuda_matmul_fused_kernel",
    );
    let source = format!(
        "{}\n{}\n{}",
        r#"
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <cmath>
struct MoraArena {};
struct MoraTensor { float *data; int rank; int64_t dims[2]; size_t len; };
struct dim3 { dim3(unsigned, unsigned, unsigned) {} };
const int cudaSuccess = 0, cudaMemcpyHostToDevice = 0, cudaMemcpyDeviceToHost = 1;
static int allocation, fail_at;
static int cudaMalloc(void **p, size_t n) {
    if (++allocation == fail_at) return 1;
    *p = malloc(n); return *p ? 0 : 1;
}
static int cudaFree(void *p) { free(p); return 0; }
static int cudaMemcpy(void *d, const void *s, size_t n, int) { memcpy(d, s, n); return 0; }
static void mora_cuda_matmul_fused_kernel(float *, float *, float *, float *, unsigned, unsigned, unsigned, unsigned, unsigned) { abort(); }
static MoraTensor mora_tensor_alloc(MoraArena *, int rank, const int64_t *dims) {
    MoraTensor t = {}; t.rank = rank; t.dims[0] = dims[0]; t.dims[1] = dims[1];
    t.len = dims[0] * dims[1]; t.data = (float *)malloc(t.len * sizeof(float)); return t;
}
"#,
        runtime,
        r#"
static MoraTensor mora_matmul_tensor(MoraArena *a, MoraTensor x, MoraTensor y) {
    int64_t dims[2] = { x.dims[0], y.dims[1] };
    MoraTensor out = mora_tensor_alloc(a, 2, dims);
    for (size_t i = 0; i < out.len; ++i) out.data[i] = x.data[i] * y.data[0];
    return out;
}
static MoraTensor mora_broadcast_op(MoraArena *, MoraTensor x, MoraTensor b, int) {
    for (size_t i = 0; i < x.len; ++i) x.data[i] += b.data[i % b.len]; return x;
}
static MoraTensor activate(MoraTensor x, unsigned act) {
    for (size_t i = 0; i < x.len; ++i) {
        float v = x.data[i];
        if (act == 1) x.data[i] = v > 0 ? v : 0;
        if (act == 2) x.data[i] = v / (1 + expf(-v));
        if (act == 3) x.data[i] = tanhf(v);
        if (act == 4) x.data[i] = 1 / (1 + expf(-v));
    }
    return x;
}
static MoraTensor mora_tensor_relu(MoraArena *, MoraTensor x) { return activate(x, 1); }
static MoraTensor mora_tensor_silu(MoraArena *, MoraTensor x) { return activate(x, 2); }
static MoraTensor mora_tensor_tanh(MoraArena *, MoraTensor x) { return activate(x, 3); }
static MoraTensor mora_tensor_sigmoid(MoraArena *, MoraTensor x) { return activate(x, 4); }
int main() {
    MoraArena arena;
    float xdata[] = { -2, 1 }, ydata[] = { 1 }, bdata[] = { 0.5f };
    MoraTensor x = { xdata, 2, { 2, 1 }, 2 }, y = { ydata, 2, { 1, 1 }, 1 };
    MoraTensor bias = { bdata, 1, { 1, 0 }, 1 };
    const float expected[2][5][2] = {
        {{-2, 1}, {0, 1}, {-0.23840584f, 0.7310586f}, {-0.9640276f, 0.7615942f}, {0.11920292f, 0.7310586f}},
        {{-1.5f, 1.5f}, {0, 1.5f}, {-0.2736383f, 1.2263618f}, {-0.9051483f, 0.9051483f}, {0.1824255f, 0.8175745f}}
    };
    for (int with_bias = 0; with_bias < 2; ++with_bias) {
        for (unsigned act = 0; act < 5; ++act) {
            for (int failure = 1; failure <= 4; ++failure) {
                mora_gpu_free(); allocation = 0; fail_at = failure;
                MoraTensor out = mora_gpu_matmul_fused(&arena, x, y, with_bias ? &bias : NULL, act);
                for (int i = 0; i < 2; ++i)
                    if (!(fabsf(out.data[i] - expected[with_bias][act][i]) <= 0.00001f)) return 1;
                free(out.data);
            }
        }
    }
    mora_gpu_free(); return 0;
}
"#
    );
    let dir = TempDirGuard::new("cuda_fallback");
    let input = dir.file("fallback.cpp");
    let executable = dir.file("fallback");
    fs::write(&input, source).unwrap();
    let compile = Command::new("c++")
        .arg(&input)
        .arg("-o")
        .arg(&executable)
        .output()
        .expect("C++ compiler required for CUDA fallback test");
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let result = Command::new(executable)
        .env_remove("MORA_GPU")
        .status()
        .unwrap();
    assert!(result.success());
}
