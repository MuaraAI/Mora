// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::fmt::Write as _;
use std::fs;
use std::sync::atomic::Ordering;

use crate::arena_planner::plan_arenas;
use crate::bundler::BuildError;
use crate::checker::CheckedProgram;
use crate::gpu::{plan_gpu_offload, GpuTarget};
use crate::hybrid::{HybridExportDesc, HybridNativeArtifact, HybridValKind};
use crate::ir::{lower_hybrid_subset, IrProgram};
use crate::span::SourceFile;

use super::driver::invoke_c_compiler;
use super::{emit_c99_definitions, TMP_C_COUNTER};

pub fn emit_c99_hybrid_worker(
    program: &IrProgram,
    exports: &[HybridExportDesc],
    gpu: GpuTarget,
) -> String {
    let mut out = String::with_capacity(8192);
    let (_uses_autograd, uses_sys, _uses_os) = emit_c99_definitions(&mut out, program, gpu);

    out.push_str(
        r#"#ifdef _WIN32
#include <io.h>
#include <fcntl.h>
#endif

static bool mora_ipc_read_exact(void *buf, size_t n) {
    if (n == 0) return true;
    return fread(buf, 1, n, stdin) == n;
}

static bool mora_ipc_write_exact(const void *buf, size_t n) {
    if (n == 0) return true;
    return fwrite(buf, 1, n, stdout) == n;
}

static bool mora_ipc_read_tensor(MoraArena *a, MoraTensor *out_t) {
    uint32_t rank = 0;
    if (!mora_ipc_read_exact(&rank, sizeof(rank)) || rank > 8u) return false;
    out_t->rank = (size_t)rank;
    size_t total = 1;
    for (uint32_t i = 0; i < rank; i++) {
        uint64_t d = 0;
        if (!mora_ipc_read_exact(&d, sizeof(d))) return false;
        if (d > 67108864ull || (total > 0 && d > (uint64_t)(67108864u / total))) return false;
        out_t->dims[i] = (int64_t)d;
        total *= (size_t)d;
    }
    out_t->len = total;
    if (total == 0) {
        out_t->data = NULL;
        return true;
    }
    out_t->data = (float *)mora_arena_alloc(a, total * sizeof(float));
    return mora_ipc_read_exact(out_t->data, total * sizeof(float));
}

static bool mora_ipc_write_tensor(const MoraTensor *t) {
    if (t->rank > 8u || t->len > 67108864u) return false;
    uint32_t rank = (uint32_t)t->rank;
    if (!mora_ipc_write_exact(&rank, sizeof(rank))) return false;
    for (size_t i = 0; i < t->rank; i++) {
        uint64_t d = (uint64_t)t->dims[i];
        if (!mora_ipc_write_exact(&d, sizeof(d))) return false;
    }
    if (t->len > 0) {
        if (!mora_ipc_write_exact(t->data, t->len * sizeof(float))) return false;
    }
    return true;
}

int main(void) {
#ifdef _WIN32
    _setmode(_fileno(stdin), _O_BINARY);
    _setmode(_fileno(stdout), _O_BINARY);
#endif
    MoraArenaPool pool = {NULL, 0};
    uint32_t magic = 0;
    uint32_t fn_id = 0;
    while (mora_ipc_read_exact(&magic, sizeof(magic))) {
        if (magic != 0x4D524831u) {
            mora_pool_free(&pool);
            return 1;
        }
        if (!mora_ipc_read_exact(&fn_id, sizeof(fn_id))) {
            mora_pool_free(&pool);
            return 1;
        }
        if (fn_id == 0xFFFFFFFFu) {
            break;
        }
        MoraArena *req_arena = mora_pool_get(&pool, 0);
        uint8_t status = 0;
        switch (fn_id) {
"#,
    );

    for desc in exports {
        let _ = writeln!(out, "            case {}u: {{", desc.id);
        let mut call_args = vec!["&pool".to_string(), "1".to_string()];
        for (idx, kind) in desc.params.iter().enumerate() {
            match kind {
                HybridValKind::I64 => {
                    let _ = writeln!(
                        out,
                        "                int64_t a_{} = 0;\n                if (!mora_ipc_read_exact(&a_{}, sizeof(a_{}))) {{ status = 1; break; }}",
                        idx, idx, idx
                    );
                }
                HybridValKind::F32 => {
                    let _ = writeln!(
                        out,
                        "                float a_{} = 0.0f;\n                if (!mora_ipc_read_exact(&a_{}, sizeof(a_{}))) {{ status = 1; break; }}",
                        idx, idx, idx
                    );
                }
                HybridValKind::Bool => {
                    let _ = writeln!(
                        out,
                        "                uint8_t b_{} = 0;\n                if (!mora_ipc_read_exact(&b_{}, sizeof(b_{}))) {{ status = 1; break; }}\n                bool a_{} = (b_{} != 0);",
                        idx, idx, idx, idx, idx
                    );
                }
                HybridValKind::Tensor => {
                    let _ = writeln!(
                        out,
                        "                MoraTensor a_{} = {{0}};\n                if (!mora_ipc_read_tensor(req_arena, &a_{})) {{ status = 1; break; }}",
                        idx, idx
                    );
                }
            }
            call_args.push(format!("a_{}", idx));
        }
        let call_expr = format!("{}({})", super::c_fn_ident(&desc.name), call_args.join(", "));
        match desc.ret {
            HybridValKind::I64 => {
                let _ = writeln!(
                    out,
                    "                int64_t res = {};\n                if (!mora_ipc_write_exact(&status, 1) || !mora_ipc_write_exact(&res, sizeof(res))) return 1;\n                break;",
                    call_expr
                );
            }
            HybridValKind::F32 => {
                let _ = writeln!(
                    out,
                    "                float res = {};\n                if (!mora_ipc_write_exact(&status, 1) || !mora_ipc_write_exact(&res, sizeof(res))) return 1;\n                break;",
                    call_expr
                );
            }
            HybridValKind::Bool => {
                let _ = writeln!(
                    out,
                    "                uint8_t res = {} ? 1u : 0u;\n                if (!mora_ipc_write_exact(&status, 1) || !mora_ipc_write_exact(&res, sizeof(res))) return 1;\n                break;",
                    call_expr
                );
            }
            HybridValKind::Tensor => {
                let _ = writeln!(
                    out,
                    "                MoraTensor res = {};\n                if (!mora_ipc_write_exact(&status, 1) || !mora_ipc_write_tensor(&res)) return 1;\n                break;",
                    call_expr
                );
            }
        }
        let _ = writeln!(out, "            }}");
    }

    let gpu_cleanup = if gpu.is_enabled() {
        "\n    mora_gpu_free();"
    } else {
        ""
    };
    let sys_cleanup = if uses_sys { "\n    mora_sys_free();" } else { "" };

    let _ = writeln!(
        out,
        r#"            default: {{
                status = 2;
                (void)mora_ipc_write_exact(&status, 1);
                break;
            }}
        }}
        if (status != 0) {{
            uint8_t err_status = status;
            if (err_status == 1) (void)mora_ipc_write_exact(&err_status, 1);
            fflush(stdout);
            mora_pool_free(&pool);
            return 1;
        }}
        fflush(stdout);
        MoraMark zero_mark = {{0, 0}};
        for (size_t i = 0; i < pool.cap; i++) {{
            mora_arena_reset(&pool.arenas[i], zero_mark);
        }}
    }}{}{}
    mora_pool_free(&pool);
    return 0;
}}"#,
        gpu_cleanup, sys_cleanup
    );
    out
}

pub fn compile_hybrid_worker(
    source: &SourceFile,
    checked: &CheckedProgram,
    portable: bool,
    gpu: GpuTarget,
) -> Result<Option<HybridNativeArtifact>, BuildError> {
    let Some((mut ir, exports)) = lower_hybrid_subset(source, checked) else {
        return Ok(None);
    };
    if gpu.is_enabled() {
        let _gpu_stats = plan_gpu_offload(&mut ir, gpu);
    }
    let _arena_stats = plan_arenas(&mut ir);
    let c_code = emit_c99_hybrid_worker(&ir, &exports, gpu);

    let seq = TMP_C_COUNTER.fetch_add(1, Ordering::Relaxed);
    let ext = if cfg!(windows) { ".exe" } else { "" };
    let tmp_bin = std::env::temp_dir().join(format!(
        "mora_hybrid_bin_{}_{}{}",
        std::process::id(),
        seq,
        ext
    ));

    let compile_res = invoke_c_compiler(&c_code, &tmp_bin, false, portable, &[], gpu);
    if let Err(err) = compile_res {
        let _ = fs::remove_file(&tmp_bin);
        return Err(err);
    }

    let worker_bytes = fs::read(&tmp_bin).map_err(|e| {
        let _ = fs::remove_file(&tmp_bin);
        BuildError::Io(format!("gagal membaca binary worker hybrid: {}", e))
    })?;
    let _ = fs::remove_file(&tmp_bin);

    Ok(Some(HybridNativeArtifact {
        worker_bytes,
        exports,
    }))
}
