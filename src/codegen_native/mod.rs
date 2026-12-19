// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

pub(crate) mod driver;
mod android;
mod emit_fn;
mod emit_ops;
#[cfg(not(feature = "pure_std"))]
mod hybrid;
mod serde_helpers;
mod sys_types;
#[cfg(all(test, not(feature = "pure_std")))]
mod tests;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::atomic::AtomicUsize;

use crate::gpu::{
    emit_c99_vulkan_runtime, emit_cuda_gpu_runtime, emit_metal_gpu_runtime, GpuTarget,
};
use crate::ir::{IrEnum, IrInstr, IrProgram, IrSchema, IrType};

pub use driver::{compile_native, compile_native_with_report};
#[cfg(not(feature = "pure_std"))]
pub use hybrid::{compile_hybrid_worker, emit_c99_hybrid_worker};

use emit_fn::emit_fn;
use serde_helpers::{emit_server_adapters, emit_sys_type_helpers};
use sys_types::{
    c_type, c_type_mode, emit_c_header_schema_typedefs, emit_composite_typedefs, ir_type_mangle,
    is_c_abi_type, program_uses_conc, program_uses_db, program_uses_dl, program_uses_http,
    program_uses_mcp, program_uses_net, program_uses_os, program_uses_prod, program_uses_sys,
    program_uses_unix, type_contains_cow,
};

pub(super) static TMP_C_COUNTER: AtomicUsize = AtomicUsize::new(0);

const C99_RUNTIME_PREAMBLE_DECL: &str = include_str!("runtime/preamble_decl.h");
const C99_CHECKED_INT: &str = include_str!("runtime/checked_int.h");
const C99_RUNTIME_PREAMBLE: &str = include_str!("runtime/preamble.c");
const C99_GGUF_RUNTIME: &str = include_str!("runtime/gguf.c");
const C99_AUTOGRAD_RUNTIME: &str = include_str!("runtime/autograd.c");
const C99_SYS_RUNTIME: &str = include_str!("runtime/sys.c");
const C99_OS_RUNTIME: &str = include_str!("runtime/os.c");
const C99_PROD_RUNTIME: &str = include_str!("runtime/prod.c");
const C99_DB_RUNTIME: &str = include_str!("runtime/db.c");
const C99_HTTP_RUNTIME: &str = include_str!("runtime/http.c");
const C99_CURL_IMP_RUNTIME: &str = include_str!("runtime/curl_imp.c");
const C99_MCP_RUNTIME: &str = include_str!("runtime/mcp.c");
const C99_UNIX_RUNTIME: &str = include_str!("runtime/unix.c");
const C99_TLS_RUNTIME: &str = include_str!("runtime/tls.c");
const C99_NET_RUNTIME: &str = include_str!("runtime/net.c");
const C99_CONC_RUNTIME: &str = include_str!("runtime/conc.c");

#[derive(Debug, Clone, Default)]
pub struct NativeBuildOptions {
    pub emit_c_only: bool,
    pub shared: bool,
    pub target: Option<String>,
    pub staticlib: bool,
    pub portable: bool,
    pub fast: bool,
    pub lto: bool,
    pub freestanding: bool,
    pub pure_imports: bool,
    pub no_cache: bool,
    pub direct_x64: bool,
    pub gui: bool,
    pub timings: bool,
    pub emit_header: Option<PathBuf>,
    pub links: Vec<String>,
    pub gpu: GpuTarget,
    pub emit_gpu: Option<PathBuf>,
}

pub(super) fn c_fn_ident(ir_name: &str) -> String {
    if let Some((ty, method)) = ir_name.split_once("::") {
        format!("mora_m{}_{}_{}", ty.len(), ty, method)
    } else {
        format!("mora_fn_{}", ir_name)
    }
}

pub fn emit_c99(program: &IrProgram) -> String {
    emit_c99_with_options(program, false, GpuTarget::None)
}

pub fn emit_c99_with_mode(program: &IrProgram, shared: bool) -> String {
    emit_c99_with_options(program, shared, GpuTarget::None)
}

pub(super) fn emit_c99_runtime_unit() -> String {
    let mut out =
        String::with_capacity(32 + C99_RUNTIME_PREAMBLE_DECL.len() + C99_RUNTIME_PREAMBLE.len());
    out.push_str("#define MORA_RT_IMPL\n");
    out.push_str(C99_RUNTIME_PREAMBLE_DECL);
    out.push('\n');
    out.push_str(C99_RUNTIME_PREAMBLE);
    out.push('\n');
    out
}

pub(super) fn emit_c99_definitions(
    out: &mut String,
    program: &IrProgram,
    gpu: GpuTarget,
) -> (bool, bool, bool) {
    let (uses_ag, uses_sys, uses_os, _) = emit_c99_definitions_mode(out, program, gpu, false);
    (uses_ag, uses_sys, uses_os)
}

pub(super) fn emit_c99_definitions_mode(
    out: &mut String,
    program: &IrProgram,
    gpu: GpuTarget,
    split_runtime: bool,
) -> (bool, bool, bool, bool) {
    if split_runtime {
        out.push_str("#define MORA_RT_DECL_ONLY\n");
        out.push_str(C99_RUNTIME_PREAMBLE_DECL);
        out.push('\n');
    } else {
        out.push_str(C99_RUNTIME_PREAMBLE_DECL);
        out.push('\n');
        out.push_str(C99_RUNTIME_PREAMBLE);
        out.push('\n');
    }
    out.push_str(C99_CHECKED_INT);
    out.push('\n');
    if program_uses_dl(program) {
        out.push_str(
            r#"
#if defined(_WIN32)
static void *mora_ffi_dlopen(const char *path) {
    if (!path || path[0] == '\0') return (void *)GetModuleHandleA(NULL);
    return (void *)LoadLibraryA(path);
}
static void *mora_ffi_dlsym(void *handle, const char *sym) {
    HMODULE h = handle ? (HMODULE)handle : GetModuleHandleA(NULL);
    return sym ? (void *)GetProcAddress(h, sym) : NULL;
}
static void mora_ffi_dlclose(void *handle) {
    if (handle) (void)FreeLibrary((HMODULE)handle);
}
#else
#include <dlfcn.h>
static void *mora_ffi_dlopen(const char *path) {
    return dlopen((path && path[0] != '\0') ? path : NULL, RTLD_LAZY | RTLD_LOCAL);
}
static void *mora_ffi_dlsym(void *handle, const char *sym) {
    return sym ? dlsym(handle, sym) : NULL;
}
static void mora_ffi_dlclose(void *handle) {
    if (handle) (void)dlclose(handle);
}
#endif
"#,
        );
    }
    let uses_gguf = program.functions.iter().any(|f| {
        f.instrs.iter().any(|i| {
                matches!(
                    i,
                    IrInstr::GgufMeta { .. }
                        | IrInstr::GgufLoad { .. }
                        | IrInstr::GgufSave { .. }
                        | IrInstr::GgufSetMeta { .. }
                )
            })
    });
    if uses_gguf {
        out.push_str(C99_GGUF_RUNTIME);
        out.push('\n');
    }
    if gpu.is_enabled() {
        match gpu {
            GpuTarget::Cuda => out.push_str(&emit_cuda_gpu_runtime()),
            GpuTarget::Metal => out.push_str(&emit_metal_gpu_runtime()),
            GpuTarget::Auto | GpuTarget::Vulkan | GpuTarget::None => {
                out.push_str(&emit_c99_vulkan_runtime());
            }
        }
        out.push('\n');
    }
    let uses_autograd = program.functions.iter().any(|f| {
        f.instrs.iter().any(|i| {
            matches!(
                i,
                IrInstr::AutogradReset
                    | IrInstr::AutogradTrack { .. }
                    | IrInstr::AutogradDetach { .. }
                    | IrInstr::AutogradBackward { .. }
                    | IrInstr::AutogradGrad { .. }
            )
        })
    });
    if uses_autograd {
        if gpu.is_enabled() {
            out.push_str(
                &C99_AUTOGRAD_RUNTIME
                    .replace("mora_matmul_tensor(", "mora_gpu_matmul_tensor(")
                    .replace("mora_broadcast_op(", "mora_gpu_broadcast_op("),
            );
        } else {
            out.push_str(C99_AUTOGRAD_RUNTIME);
        }
        out.push('\n');
    }

    let uses_os = program_uses_os(program);
    let uses_prod = program_uses_prod(program);
    let uses_db = program_uses_db(program);
    let uses_http = program_uses_http(program);
    let uses_mcp = program_uses_mcp(program);
    let uses_unix = program_uses_unix(program);
    let uses_net = program_uses_net(program);
    let uses_conc = program_uses_conc(program);
    let uses_sys = program_uses_sys(program);
    if uses_sys {
        out.push_str(C99_SYS_RUNTIME);
        out.push('\n');
    }
    if uses_os {
        out.push_str(C99_OS_RUNTIME);
        out.push('\n');
    }
    if uses_prod {
        out.push_str(C99_PROD_RUNTIME);
        out.push('\n');
    }
    if uses_db {
        out.push_str(C99_DB_RUNTIME);
        out.push('\n');
    }
    if uses_unix {
        out.push_str(C99_UNIX_RUNTIME);
        out.push('\n');
    }
    if uses_net || uses_http {
        out.push_str(C99_TLS_RUNTIME);
        out.push('\n');
    }
    if uses_net {
        out.push_str(C99_NET_RUNTIME);
        out.push('\n');
    }
    if uses_conc {
        if uses_os {
            out.push_str("#define MORA_HAS_OS 1\n");
        }
        if uses_unix {
            out.push_str("#define MORA_HAS_UNIX 1\n");
        }
        if uses_net {
            out.push_str("#define MORA_HAS_NET 1\n");
        }
        out.push_str(C99_CONC_RUNTIME);
        out.push('\n');
    }
    if uses_http {
        if uses_conc {
            out.push_str("#define MORA_HAS_CONC 1\n");
        }
        if uses_prod {
            out.push_str("#define MORA_HAS_JSON_CATCH 1\n");
        }
        out.push_str(C99_HTTP_RUNTIME);
        out.push('\n');
        out.push_str(C99_CURL_IMP_RUNTIME);
        out.push('\n');
    }
    if uses_mcp {
        if uses_http {
            out.push_str("#define MORA_HAS_HTTP\n");
        }
        out.push_str(C99_MCP_RUNTIME);
        out.push('\n');
    }

    let mut schema_map = BTreeMap::new();
    for s in &program.schemas {
        schema_map.insert(s.name.clone(), s);
    }
    let mut enum_map = BTreeMap::new();
    for e in &program.enums {
        enum_map.insert(e.name.clone(), e);
    }

    out.push_str("typedef struct { void *fn; void *env; } MoraClosure;\n");

    // Unified post-order composite typedefs (Schema, Enum, Option, Result)
    emit_composite_typedefs(out, program, &schema_map, &enum_map, uses_autograd);

    if uses_sys {
        emit_sys_type_helpers(out, program, &schema_map, &enum_map, uses_autograd);
    }

    // Extern C FFI declarations always use plain C ABI types
    for ef in &program.extern_fns {
        let param_list = if ef.params.is_empty() {
            "void".to_string()
        } else {
            ef.params
                .iter()
                .enumerate()
                .map(|(i, pty)| format!("{} arg_{}", c_type(pty), i))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let is_msvc_std_math = matches!(
            ef.name.as_str(),
            "hypotf"
                | "sinf"
                | "cosf"
                | "tanf"
                | "sqrtf"
                | "expf"
                | "logf"
                | "powf"
                | "fabsf"
                | "floorf"
                | "ceilf"
                | "atan2f"
        );
        if is_msvc_std_math {
            let _ = writeln!(out, "#if !defined(_MSC_VER)");
            let _ = writeln!(
                out,
                "extern {} {}({});",
                c_type(&ef.ret_ty),
                ef.name,
                param_list
            );
            let _ = writeln!(out, "#endif");
        } else {
            let _ = writeln!(
                out,
                "extern {} {}({});",
                c_type(&ef.ret_ty),
                ef.name,
                param_list
            );
        }
    }
    if !program.extern_fns.is_empty() {
        out.push('\n');
    }

    // Closure runtime & capture env structs
    for func in &program.functions {
        if func.is_closure && !func.closure_captures.is_empty() {
            let env_name = format!("MoraEnv_{}", c_fn_ident(&func.name));
            let _ = write!(out, "typedef struct {{ ");
            for (idx, (_, cty)) in func.closure_captures.iter().enumerate() {
                let _ = write!(out, "{} c{}; ", c_type_mode(cty, uses_autograd), idx);
            }
            let _ = writeln!(out, "}} {};", env_name);
        }
    }
    out.push('\n');

    // Function forward declarations
    for func in &program.functions {
        let mut sig = format!(
            "static {} {}(MoraArenaPool *pool, size_t depth",
            c_type_mode(&func.ret_ty, uses_autograd),
            c_fn_ident(&func.name)
        );
        if func.is_closure {
            sig.push_str(", void *_mora_env");
        }
        for (idx, (vid, pty)) in func.params.iter().enumerate() {
            if idx == 0 && func.mut_self {
                let _ = write!(sig, ", {} *p_{}", c_type_mode(pty, uses_autograd), vid.0);
            } else {
                let _ = write!(sig, ", {} p_{}", c_type_mode(pty, uses_autograd), vid.0);
            }
        }
        sig.push_str(");");
        let _ = writeln!(out, "{}", sig);
    }
    out.push('\n');

    emit_server_adapters(out, program, uses_autograd, true);
    emit_spawn_trampolines(
        out,
        program,
        uses_autograd,
        uses_sys,
        &schema_map,
        &enum_map,
    );

    // Function definitions
    for (fn_idx, func) in program.functions.iter().enumerate() {
        emit_fn(
            out,
            func,
            fn_idx,
            uses_autograd,
            uses_sys,
            &schema_map,
            &enum_map,
            gpu,
        );
    }

    emit_server_adapters(out, program, uses_autograd, false);

    (uses_autograd, uses_sys, uses_os, uses_db)
}

pub fn emit_c99_with_options(program: &IrProgram, shared: bool, gpu: GpuTarget) -> String {
    emit_c99_program_with_mode(program, shared, gpu, false)
}

pub fn emit_c99_freestanding(program: &IrProgram) -> String {
    let mut out = String::with_capacity(4096);
    out.push_str(
        r#"/* Generated by Mora Native C99 Compiler (--freestanding) */
#define MORA_INTEGER_FREESTANDING 1
#include <stdint.h>
#include <stddef.h>
#include <stdbool.h>

#ifndef MORA_FREESTANDING_HEAP_BYTES
#define MORA_FREESTANDING_HEAP_BYTES 65536
#endif

typedef struct {
    size_t offset;
} MoraArena;

typedef struct {
    MoraArena frames[16];
    MoraArena persist;
} MoraArenaPool;

static uint8_t mora_fs_heap[MORA_FREESTANDING_HEAP_BYTES];
static size_t mora_fs_heap_top = 0;

static void *mora_arena_alloc(MoraArena *a, size_t sz) {
    (void)a;
    size_t aligned = (sz + 7u) & ~(size_t)7u;
    if (mora_fs_heap_top + aligned > MORA_FREESTANDING_HEAP_BYTES) {
        return NULL;
    }
    void *ptr = &mora_fs_heap[mora_fs_heap_top];
    mora_fs_heap_top += aligned;
    return ptr;
}

static size_t mora_arena_mark(MoraArena *a) {
    (void)a;
    return mora_fs_heap_top;
}

static void mora_arena_reset(MoraArena *a, size_t mark) {
    (void)a;
    if (mark <= mora_fs_heap_top) {
        mora_fs_heap_top = mark;
    }
}

static void mora_arena_frame_reset(MoraArenaPool *pool, size_t depth) {
    (void)pool;
    (void)depth;
}

static size_t mora_fs_strlen(const char *s) {
    size_t n = 0;
    if (!s) return 0;
    while (s[n] != '\0') n++;
    return n;
}

static const char *mora_str_concat(MoraArena *a, const char *x, const char *y) {
    size_t lx = mora_fs_strlen(x);
    size_t ly = mora_fs_strlen(y);
    char *buf = (char *)mora_arena_alloc(a, lx + ly + 1u);
    if (!buf) return "";
    for (size_t i = 0; i < lx; i++) buf[i] = x[i];
    for (size_t j = 0; j < ly; j++) buf[lx + j] = y[j];
    buf[lx + ly] = '\0';
    return buf;
}

typedef struct { void *data; size_t rank; int64_t dims[8]; size_t len; } MoraTensor;
typedef struct { size_t len; int64_t dims[8]; } MoraShape;
typedef struct { void *data; size_t len; size_t cap; } MoraList;
typedef struct { void *entries; size_t len; size_t cap; } MoraMap;
typedef struct { uint8_t *data; size_t len; } MoraBytes;
typedef struct { void *fn; void *env; } MoraClosure;

"#,
    );
    out.push_str(C99_CHECKED_INT);

    let mut schema_map = BTreeMap::new();
    for s in &program.schemas {
        schema_map.insert(s.name.clone(), s);
    }
    let mut enum_map = BTreeMap::new();
    for e in &program.enums {
        enum_map.insert(e.name.clone(), e);
    }

    emit_composite_typedefs(&mut out, program, &schema_map, &enum_map, false);

    for ef in &program.extern_fns {
        let param_list = if ef.params.is_empty() {
            "void".to_string()
        } else {
            ef.params
                .iter()
                .enumerate()
                .map(|(i, pty)| format!("{} arg_{}", c_type(pty), i))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let _ = writeln!(
            out,
            "extern {} {}({});",
            c_type(&ef.ret_ty),
            ef.name,
            param_list
        );
    }
    if !program.extern_fns.is_empty() {
        out.push('\n');
    }

    for func in &program.functions {
        let mut sig = format!(
            "static {} {}(MoraArenaPool *pool, size_t depth",
            c_type(&func.ret_ty),
            c_fn_ident(&func.name)
        );
        for (idx, (vid, pty)) in func.params.iter().enumerate() {
            if idx == 0 && func.mut_self {
                let _ = write!(sig, ", {} *p_{}", c_type(pty), vid.0);
            } else {
                let _ = write!(sig, ", {} p_{}", c_type(pty), vid.0);
            }
        }
        sig.push_str(");");
        let _ = writeln!(out, "{}", sig);
    }
    out.push('\n');

    for (fn_idx, func) in program.functions.iter().enumerate() {
        emit_fn(
            &mut out,
            func,
            fn_idx,
            false,
            false,
            &schema_map,
            &enum_map,
            GpuTarget::None,
        );
    }

    if let Some(main_fn) = program.functions.iter().find(|f| f.name == "main") {
        let ret_c = c_type(&main_fn.ret_ty);
        if main_fn.ret_ty == IrType::Void {
            out.push_str(
                "void mora_kernel_main(void) {\n    MoraArenaPool pool = {0};\n    mora_fn_main(&pool, 0);\n}\n",
            );
        } else {
            let _ = writeln!(
                out,
                "{} mora_kernel_main(void) {{\n    MoraArenaPool pool = {{0}};\n    return mora_fn_main(&pool, 0);\n}}",
                ret_c
            );
        }
    }

    out
}

pub fn emit_c99_split_user(program: &IrProgram, shared: bool, gpu: GpuTarget) -> String {
    emit_c99_program_with_mode(program, shared, gpu, true)
}

fn emit_c99_program_with_mode(
    program: &IrProgram,
    shared: bool,
    gpu: GpuTarget,
    split_runtime: bool,
) -> String {
    let mut out = String::with_capacity(8192);
    let (uses_autograd, uses_sys, uses_os, uses_db) =
        emit_c99_definitions_mode(&mut out, program, gpu, split_runtime);

    if shared {
        out.push_str(
            r#"MORA_EXPORT MoraTensor mora_tensor_view(float *data, size_t rank, const int64_t *dims) {
    MoraTensor t = {0};
    if (rank > 8) {
        fprintf(stderr, "error[E0402]: rank tensor melebihi batas 8\n");
        exit(1);
    }
    t.rank = rank;
    size_t total = 1;
    for (size_t i = 0; i < rank; i++) {
        t.dims[i] = dims[i];
        total *= (size_t)dims[i];
    }
    t.len = total;
    t.data = data;
    return t;
}

MORA_EXPORT void mora_free_tensor(MoraTensor t) {
    free(t.data);
}

MORA_EXPORT void mora_free_str(char *s) {
    free(s);
}

"#,
        );
        let mut schema_map = BTreeMap::new();
        for s in &program.schemas {
            schema_map.insert(s.name.clone(), s);
        }
        for func in &program.functions {
            if func.name == "main" || func.name.contains("::") {
                continue;
            }
            if !func
                .params
                .iter()
                .all(|(_, ty)| is_c_abi_type(ty, &schema_map, false))
                || !is_c_abi_type(&func.ret_ty, &schema_map, true)
            {
                continue;
            }
            let c_params = if func.params.is_empty() {
                "void".to_string()
            } else {
                func.params
                    .iter()
                    .map(|(vid, pty)| format!("{} p_{}", c_type(pty), vid.0))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let _ = writeln!(
                out,
                "MORA_EXPORT {} mora_{}({}) {{",
                c_type(&func.ret_ty),
                func.name,
                c_params
            );
            let _ = writeln!(out, "    MoraArenaPool pool = {{NULL, 0}};");
            let mut call_args = vec!["&pool".to_string(), "1".to_string()];
            for (vid, pty) in &func.params {
                if uses_autograd {
                    match pty {
                        IrType::F32 => call_args.push(format!("mora_ag_float(p_{})", vid.0)),
                        IrType::Tensor { .. } => {
                            call_args.push(format!("mora_ag_wrap(p_{})", vid.0))
                        }
                        _ => call_args.push(format!("p_{}", vid.0)),
                    }
                } else {
                    call_args.push(format!("p_{}", vid.0));
                }
            }
            match &func.ret_ty {
                IrType::Void => {
                    // Only void exports: other results could point into the scope.
                    if uses_sys {
                        out.push_str("#ifdef MORA_SCOPED_EXPORTS\n    MoraReqScope *scope = mora_export_scope_begin();\n#endif\n");
                    }
                    let _ = writeln!(out, "    mora_fn_{}({});", func.name, call_args.join(", "));
                    if uses_autograd {
                        let _ = writeln!(out, "    mora_ag_free();");
                    }
                    let _ = writeln!(out, "    mora_pool_free(&pool);");
                    if uses_sys {
                        out.push_str("#ifdef MORA_SCOPED_EXPORTS\n    mora_export_scope_end(scope);\n#endif\n");
                    }
                }
                IrType::Tensor { .. } => {
                    if uses_autograd {
                        let _ = writeln!(
                            out,
                            "    MoraTensor res = mora_fn_{}({}).t;",
                            func.name,
                            call_args.join(", ")
                        );
                    } else {
                        let _ = writeln!(
                            out,
                            "    MoraTensor res = mora_fn_{}({});",
                            func.name,
                            call_args.join(", ")
                        );
                    }
                    let _ = writeln!(
                        out,
                        "    float *heap_buf = NULL;\n    if (res.len > 0) {{\n        heap_buf = (float *)malloc(res.len * sizeof(float));\n        if (!heap_buf) {{ fprintf(stderr, \"mora native OOM (export tensor)\\n\"); exit(1); }}\n        memcpy(heap_buf, res.data, res.len * sizeof(float));\n    }}\n    res.data = heap_buf;"
                    );
                    if uses_autograd {
                        let _ = writeln!(out, "    mora_ag_free();");
                    }
                    let _ = writeln!(out, "    mora_pool_free(&pool);\n    return res;");
                }
                IrType::F32 => {
                    if uses_autograd {
                        let _ = writeln!(
                            out,
                            "    float res = mora_fn_{}({}).val;",
                            func.name,
                            call_args.join(", ")
                        );
                        let _ = writeln!(out, "    mora_ag_free();");
                    } else {
                        let _ = writeln!(
                            out,
                            "    float res = mora_fn_{}({});",
                            func.name,
                            call_args.join(", ")
                        );
                    }
                    let _ = writeln!(out, "    mora_pool_free(&pool);");
                    let _ = writeln!(out, "    return res;");
                }
                IrType::Str => {
                    let _ = writeln!(
                        out,
                        "    const char *res = mora_fn_{}({});",
                        func.name,
                        call_args.join(", ")
                    );
                    let _ = writeln!(
                        out,
                        "    size_t slen = res ? strlen(res) + 1 : 1;\n    char *heap_str = (char *)malloc(slen);\n    if (!heap_str) {{ fprintf(stderr, \"mora native OOM (export str)\\n\"); exit(1); }}\n    if (res) memcpy(heap_str, res, slen); else heap_str[0] = '\\0';"
                    );
                    if uses_autograd {
                        let _ = writeln!(out, "    mora_ag_free();");
                    }
                    let _ = writeln!(out, "    mora_pool_free(&pool);\n    return heap_str;");
                }
                _ => {
                    let _ = writeln!(
                        out,
                        "    {} res = mora_fn_{}({});",
                        c_type(&func.ret_ty),
                        func.name,
                        call_args.join(", ")
                    );
                    if uses_autograd {
                        let _ = writeln!(out, "    mora_ag_free();");
                    }
                    let _ = writeln!(out, "    mora_pool_free(&pool);");
                    let _ = writeln!(out, "    return res;");
                }
            }
            let _ = writeln!(out, "}}\n");
        }
    } else {
        // C main entry point
        let gpu_cleanup = if gpu.is_enabled() {
            "\n    mora_gpu_free();"
        } else {
            ""
        };
        let ag_cleanup = if uses_autograd {
            "\n    mora_ag_free();"
        } else {
            ""
        };
        let db_cleanup = if uses_db { "\n    mora_db_free();" } else { "" };
        let conc_cleanup = if program_uses_conc(program) {
            "\n    mora_conc_free();"
        } else {
            ""
        };
        let unix_cleanup = if program_uses_unix(program) {
            "\n    mora_unix_free();"
        } else {
            ""
        };
        let sys_cleanup = if uses_sys {
            "\n    mora_sys_free();"
        } else {
            ""
        };
        let win_bin_stdio = "\n#if defined(_WIN32)\n    _setmode(_fileno(stdout), _O_BINARY);\n    _setmode(_fileno(stderr), _O_BINARY);\n#endif";
        if uses_os {
            let _ = writeln!(
                out,
                "int main(int argc, char **argv) {{{}\n    g_mora_argc = argc;\n    g_mora_argv = argv;\n    MoraArenaPool pool = {{NULL, 0}};\n    mora_fn_main(&pool, 0);{}{}{}{}{}{}\n    mora_pool_free(&pool);\n    return 0;\n}}",
                win_bin_stdio,
                ag_cleanup,
                gpu_cleanup,
                db_cleanup,
                conc_cleanup,
                unix_cleanup,
                sys_cleanup
            );
        } else {
            let _ = writeln!(
                out,
                "int main(void) {{{}\n    MoraArenaPool pool = {{NULL, 0}};\n    mora_fn_main(&pool, 0);{}{}{}{}{}{}\n    mora_pool_free(&pool);\n    return 0;\n}}",
                win_bin_stdio,
                ag_cleanup,
                gpu_cleanup,
                db_cleanup,
                conc_cleanup,
                unix_cleanup,
                sys_cleanup
            );
        }
    }
    out
}

pub fn emit_c_header(program: &IrProgram) -> String {
    let mut out = String::new();
    out.push_str(
        r#"#ifndef MORA_EXPORTS_H
#define MORA_EXPORTS_H

#include <stddef.h>
#include <stdint.h>
#include <stdbool.h>

#ifdef __cplusplus
extern "C" {
#endif

#ifndef MORA_TENSOR_DEFINED
#define MORA_TENSOR_DEFINED
typedef struct {
    int64_t dims[8];
    size_t rank;
    size_t len;
    float *data;
} MoraTensor;
#endif

MoraTensor mora_tensor_view(float *data, size_t rank, const int64_t *dims);
void mora_free_tensor(MoraTensor t);
void mora_free_str(char *s);

"#,
    );

    let mut schema_map = BTreeMap::new();
    for s in &program.schemas {
        schema_map.insert(s.name.clone(), s);
    }
    emit_c_header_schema_typedefs(&mut out, program, &schema_map);

    for func in &program.functions {
        if func.name == "main" || func.name.contains("::") {
            continue;
        }
        if !func
            .params
            .iter()
            .all(|(_, ty)| is_c_abi_type(ty, &schema_map, false))
            || !is_c_abi_type(&func.ret_ty, &schema_map, true)
        {
            continue;
        }
        let c_params = if func.params.is_empty() {
            "void".to_string()
        } else {
            func.params
                .iter()
                .map(|(vid, pty)| format!("{} p_{}", c_type(pty), vid.0))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let _ = writeln!(
            out,
            "{} mora_{}({});",
            c_type(&func.ret_ty),
            func.name,
            c_params
        );
    }

    out.push_str(
        r#"
#ifdef __cplusplus
}
#endif

#endif /* MORA_EXPORTS_H */
"#,
    );
    out
}

fn emit_spawn_trampolines(
    out: &mut String,
    program: &IrProgram,
    uses_autograd: bool,
    uses_sys: bool,
    schema_map: &BTreeMap<String, &IrSchema>,
    enum_map: &BTreeMap<String, &IrEnum>,
) {
    for (fn_idx, func) in program.functions.iter().enumerate() {
        for (instr_idx, instr) in func.instrs.iter().enumerate() {
            if let IrInstr::Spawn {
                func_name,
                arg_tys,
                ret_ty,
                ..
            } = instr
            {
                let ctx_name = format!("MoraSpawnCtx_{}_{}", fn_idx, instr_idx);
                let entry_name = format!("mora_spawn_entry_{}_{}", fn_idx, instr_idx);
                let _ = writeln!(out, "typedef struct {{");
                let _ = writeln!(out, "    MoraTask base;");
                if *ret_ty != IrType::Void {
                    let _ = writeln!(out, "    {} result;", c_type_mode(ret_ty, uses_autograd));
                }
                for (ai, aty) in arg_tys.iter().enumerate() {
                    let _ = writeln!(out, "    {} a{};", c_type_mode(aty, uses_autograd), ai);
                }
                let _ = writeln!(out, "}} {};", ctx_name);
                let _ = writeln!(out, "static void {}(MoraTask *_t) {{", entry_name);
                let _ = writeln!(out, "    {} *ctx = ({} *)_t;", ctx_name, ctx_name);
                let _ = writeln!(out, "    MoraArenaPool pool = {{NULL, 0}};");
                let mut call_args = vec!["&pool".to_string(), "0".to_string()];
                for ai in 0..arg_tys.len() {
                    call_args.push(format!("ctx->a{}", ai));
                }
                let call_expr = format!("{}({})", c_fn_ident(func_name), call_args.join(", "));
                if *ret_ty == IrType::Void {
                    let _ = writeln!(out, "    {};", call_expr);
                } else {
                    let rct = c_type_mode(ret_ty, uses_autograd);
                    let _ = writeln!(out, "    {} res = {};", rct, call_expr);
                    if uses_sys && matches!(ret_ty, IrType::Tensor { .. }) {
                        if uses_autograd {
                            let _ = writeln!(
                                out,
                                "    res.t = mora_tensor_promote(&g_mora_sys_arena, res.t);"
                            );
                        } else {
                            let _ = writeln!(
                                out,
                                "    res = mora_tensor_promote(&g_mora_sys_arena, res);"
                            );
                        }
                    }
                    if uses_sys && type_contains_cow(ret_ty, schema_map, enum_map) {
                        let _ = writeln!(
                            out,
                            "    mora_mark_shared_{}(&res);",
                            ir_type_mangle(ret_ty)
                        );
                    }
                    let _ = writeln!(out, "    ctx->result = res;");
                }
                let _ = writeln!(out, "    mora_pool_free(&pool);");
                let _ = writeln!(out, "}}\n");
            }
        }
    }
}
