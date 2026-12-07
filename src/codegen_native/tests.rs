// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use super::*;
use crate::arena_planner::plan_arenas;
use crate::check_source;
use crate::ir::lower_program;
use crate::span::SourceFile;

    #[test]
    fn emit_c99_for_linear_relu_and_loop_mlp() {
        let code = r#"
fn linear_relu(x: f32[Batch, 512], w: f32[512, 256], b: f32[256]) -> f32[Batch, 256] {
    let hidden = x @ w + b
    return relu(hidden)
}

fn main() {
    let x = zeros(4, 512)
    let w = rand(512, 256)
    let b = zeros(256)
    for step in 0..5 {
        let out = linear_relu(x, w, b)
        print(out.shape)
    }
}
"#;
        let src = SourceFile::new("test.mr", code);
        let checked = check_source("test.mr", code).unwrap();
        let mut ir = lower_program(&src, &checked).unwrap();
        let _stats = plan_arenas(&mut ir);
        let c = emit_c99(&ir);

        assert!(c.contains("MoraArenaPool"));
        assert!(c.contains("mora_arena_mark("));
        assert!(c.contains("mora_arena_reset("));
        assert!(c.contains("mora_tensor_promote("));
        assert!(c.contains("mora_matmul_tensor("));
        assert!(c.contains("mora_broadcast_op("));
        assert!(c.contains("mora_fn_linear_relu("));
        assert!(c.contains("int main(void)"));
        assert!(c.contains("__AVX2__"));
    }

    #[test]
    fn emit_shared_header_extern_c_and_simd_ops() {
        let code = r#"
extern fn c_helper(a: f32, b: f32) -> f32

fn dense_ops(x: f32[Batch, 8], w: f32[8, 4], b: f32[4]) -> f32[Batch, 4] {
    let wt = transpose(w)
    let _wt_check = x @ transpose(wt)
    let act = tanh(sigmoid(x @ w + b))
    return softmax(act)
}

fn calc(a: f32, b: f32) -> f32 {
    return c_helper(a, b) + mean(ones(2, 2))
}
"#;
        let src = SourceFile::new("lib.mr", code);
        let checked = check_source("lib.mr", code).unwrap();
        let mut ir = lower_program(&src, &checked).unwrap();
        let _ = plan_arenas(&mut ir);

        let c_shared = emit_c99_with_mode(&ir, true);
        assert!(!c_shared.contains("int main(void)"));
        assert!(c_shared.contains("extern float c_helper(float arg_0, float arg_1);"));
        assert!(c_shared.contains("MORA_EXPORT MoraTensor mora_dense_ops("));
        assert!(c_shared.contains("MORA_EXPORT float mora_calc("));
        assert!(c_shared.contains("MORA_EXPORT MoraTensor mora_tensor_view("));
        assert!(c_shared.contains("MORA_EXPORT void mora_free_tensor("));
        assert!(c_shared.contains("mora_tensor_transpose("));
        assert!(c_shared.contains("mora_tensor_softmax("));

        let hdr = emit_c_header(&ir);
        assert!(hdr.contains("#ifndef MORA_EXPORTS_H"));
        assert!(hdr.contains("MoraTensor mora_dense_ops("));
        assert!(hdr.contains("float mora_calc(float p_0, float p_1);"));
    }

    #[test]
    fn emit_gguf_and_transformer_and_multicore_c99() {
        let no_gguf = r#"
fn step(x: f32[4], w: f32[4], tbl: f32[2, 4], kc: f32[4, 4], vc: f32[4, 4]) -> f32[4] {
    let e = embed(tbl, 0)
    let n = rmsnorm(x + e, w, 0.00001)
    let r = rope(silu(n), 0, 10000.0)
    let kc2 = cache_write(kc, 0, r)
    let vc2 = cache_write(vc, 0, n)
    return kv_attention(r, kc2, vc2, 1)
}
fn main() {
    let a = ones(32, 32)
    let c = a @ a
    let q = ones(2, 4)
    let ca = causal_attention(q, q, q)
    print(c.shape)
    print(ca.shape)
}
"#;
        let src0 = SourceFile::new("no_gguf.mr", no_gguf);
        let chk0 = check_source("no_gguf.mr", no_gguf).unwrap();
        let mut ir0 = lower_program(&src0, &chk0).unwrap();
        let _ = plan_arenas(&mut ir0);
        let c0 = emit_c99(&ir0);
        assert!(c0.contains("pthread_create"));
        assert!(c0.contains("MORA_NUM_THREADS"));
        assert!(c0.contains("mora_tensor_rmsnorm("));
        assert!(c0.contains("mora_tensor_rope("));
        assert!(c0.contains("mora_tensor_kv_attention("));
        assert!(c0.contains("mora_tensor_causal_attention("));
        assert!(!c0.contains("mora_gguf_load("));

        let with_gguf = r#"
fn main() {
    let p = env.get_or("MORA_TEST_GGUF", "missing.gguf")
    let arch = gguf.meta(p, "general.architecture")
    let w: f32[4, 8] = gguf.load(p, "w")
    print(arch)
    print(w.shape)
}
"#;
        let src1 = SourceFile::new("with_gguf.mr", with_gguf);
        let chk1 = check_source("with_gguf.mr", with_gguf).unwrap();
        let mut ir1 = lower_program(&src1, &chk1).unwrap();
        let _ = plan_arenas(&mut ir1);
        let c1 = emit_c99(&ir1);
        assert!(c1.contains("mora_env_get_or("));
        assert!(c1.contains("mora_gguf_meta("));
        assert!(c1.contains("mora_gguf_load("));
        assert!(c1.contains("mora_assert_tensor_shape("));
        assert!(!c1.contains("mora_ag_"));
        assert!(!c0.contains("mora_ag_"));
    }

    #[test]
    fn emit_autograd_c99_for_xor_training() {
        let code = include_str!("../../examples/train_xor.mr");
        let src = SourceFile::new("examples/train_xor.mr", code);
        let chk = check_source("examples/train_xor.mr", code).unwrap();
        let mut ir = lower_program(&src, &chk).unwrap();
        let _ = plan_arenas(&mut ir);
        let c = emit_c99(&ir);
        assert!(c.contains("mora_ag_reset("));
        assert!(c.contains("mora_ag_track("));
        assert!(c.contains("mora_ag_backward("));
        assert!(c.contains("mora_ag_grad("));
        assert!(c.contains("mora_ag_detach("));
        assert!(c.contains("mora_tensor_from_const("));
    }

    #[test]
    fn emit_sys_c99_for_str_list_for_in_and_topo_schemas() {
        let pure_num = include_str!("../../examples/linear_relu.mr");
        let src_num = SourceFile::new("examples/linear_relu.mr", pure_num);
        let chk_num = check_source("examples/linear_relu.mr", pure_num).unwrap();
        let mut ir_num = lower_program(&src_num, &chk_num).unwrap();
        let _ = plan_arenas(&mut ir_num);
        let c_num = emit_c99(&ir_num);
        assert!(!c_num.contains("MoraListBuf"));
        assert!(!c_num.contains("g_mora_sys_arena"));

        let sys_code = r#"
schema Program {
    tokens: list[Token]
    meta: Meta
}
schema Meta {
    label: str
    count: i64
}
schema Token {
    kind: str
    lexeme: str
}
fn main() {
    var prog = Program { tokens: [], meta: Meta { label: "v1", count: 0 } }
    prog.tokens.push(Token { kind: "KW", lexeme: "fn" })
    prog.tokens[0].lexeme = "let"
    let parts: list[str] = str.split("a,b", ",")
    let joined: str = str.join(parts, "-")
    let ch: str = str.from_byte(str.byte_at(joined, 0))
    for tok in prog.tokens {
        print(tok)
    }
    print(ch)
}
"#;
        let src = SourceFile::new("sys_test.mr", sys_code);
        let chk = check_source("sys_test.mr", sys_code).unwrap();
        let mut ir = lower_program(&src, &chk).unwrap();
        let _ = plan_arenas(&mut ir);
        let c = emit_c99(&ir);
        let pos_meta = c.find("typedef struct MoraSchema_Meta").unwrap();
        let pos_tok = c.find("typedef struct MoraSchema_Token").unwrap();
        let pos_prog = c.find("typedef struct MoraSchema_Program").unwrap();
        assert!(pos_meta < pos_prog && pos_tok < pos_prog);
        assert!(c.contains("mora_str_split("));
        assert!(c.contains("mora_str_join("));
        assert!(c.contains("mora_list_push_raw("));
        assert!(c.contains("mora_sys_free();"));
        assert!(!c.contains(" = mora_map_new("));
        assert!(!c.contains("mora_proc_run("));
        assert!(c.contains("int main(void)"));
    }

    #[test]
    fn emit_os_and_map_c99_conditional_and_clean() {
        let pure_num = include_str!("../../examples/linear_relu.mr");
        let src_num = SourceFile::new("examples/linear_relu.mr", pure_num);
        let chk_num = check_source("examples/linear_relu.mr", pure_num).unwrap();
        let mut ir_num = lower_program(&src_num, &chk_num).unwrap();
        let _ = plan_arenas(&mut ir_num);
        let c_num = emit_c99(&ir_num);
        assert!(!c_num.contains("MoraMapBuf"));
        assert!(!c_num.contains("mora_proc_run"));
        assert!(c_num.contains("int main(void)"));

        let os_code = r#"
fn main() {
    var m: map[str, i64] = { "b": 2, "a": 1 }
    m["c"] = 3
    let args: list[str] = os.args()
    if fs.exists(".") {
        io.eprint("ok")
    }
    let res: ProcResult = proc.run("echo", ["hi"])
    print(m)
    print(args.len())
    print(res.status)
    if false {
        os.exit(1)
    }
}
"#;
        let src = SourceFile::new("os_map_test.mr", os_code);
        let chk = check_source("os_map_test.mr", os_code).unwrap();
        let mut ir = lower_program(&src, &chk).unwrap();
        let _ = plan_arenas(&mut ir);
        let c = emit_c99(&ir);
        assert!(c.contains("MoraMapBuf"));
        assert!(c.contains("mora_proc_run("));
        assert!(c.contains("int main(int argc, char **argv)"));
        assert!(c.contains("mora_fs_exists("));
        assert!(c.contains("mora_sys_free();"));
    }

    #[test]
    fn emit_c99_hybrid_worker_dispatches_pure_kernels_without_main() {
        let code = r#"
fn act_scale(x: f32[B, D]) -> f32[B, D] {
    return relu(x) * 2.0
}

fn mlp_block(x: f32[B, D], w1: f32[D, D * 2], w2: f32[D * 2, D]) -> f32[B, D] {
    let h = act_scale(x @ w1)
    return h @ w2
}

fn main() {
    let h = db.exec(":memory:", "SELECT 1")
    let y = mlp_block(ones(2, 4), ones(4, 8), ones(8, 4))
    print(h)
    print(sum(y))
}
"#;
        let src = SourceFile::new("hybrid_c_test.mr", code);
        let chk = check_source("hybrid_c_test.mr", code).unwrap();
        let (mut ir, exports) =
            crate::ir::lower_hybrid_subset(&src, &chk).expect("expected hybrid exports");
        let _ = plan_arenas(&mut ir);
        let c = emit_c99_hybrid_worker(&ir, &exports, GpuTarget::None);
        assert!(c.contains("0x4D524831u"));
        assert!(c.contains("switch (fn_id)"));
        assert!(c.contains("mora_fn_mlp_block("));
        assert!(!c.contains("mora_fn_main("));
    }

    #[test]
    fn emit_c99_enums_recursive_ast_option_result_match_and_try_op() {
        let code = r#"
enum Expr {
    Num(i64)
    Call(str, list[Expr])
}

schema Node {
    label: str
    expr: Option[Expr]
}

fn eval_opt(x: Option[i64]) -> Option[i64] {
    let v = x?
    return Some(v + 1)
}

fn eval_res(r: Result[i64, str]) -> Result[i64, str] {
    let v = r?
    return Ok(v * 2)
}

fn main() {
    let e = Expr::Call("add", [Expr::Num(1), Expr::Num(2)])
    let n = Node { label: "root", expr: Some(e) }
    match n.expr {
        Some(inner) => {
            match inner {
                Expr::Num(v) => { print(v) }
                Expr::Call(name, args) => { print(name + ":" + str(args.len())) }
            }
        }
        None => { print("none") }
    }
    print(eval_opt(Some(5)))
    let r: Result[i64, str] = Ok(3)
    print(eval_res(r))
}
"#;
        let src = SourceFile::new("sum_c_test.mr", code);
        let chk = check_source("sum_c_test.mr", code).unwrap();
        let mut ir = lower_program(&src, &chk).unwrap();
        let _ = plan_arenas(&mut ir);
        let c = emit_c99(&ir);
        assert!(c.contains("typedef struct MoraEnum_Expr"));
        assert!(c.contains("typedef struct MoraOpt_E4_Expr"));
        assert!(c.contains("typedef struct MoraOpt_i64"));
        assert!(c.contains("typedef struct MoraRes_i64_V_str"));
        let pos_enum = c.find("typedef struct MoraEnum_Expr").unwrap();
        let pos_opt = c.find("typedef struct MoraOpt_E4_Expr").unwrap();
        let pos_node = c.find("typedef struct MoraSchema_Node").unwrap();
        assert!(pos_enum < pos_opt && pos_opt < pos_node);
        assert!(c.contains("mora_fmt_E4_Expr"));
        assert!(c.contains("mora_eq_O_i64_E"));
        assert!(c.contains("mora_mark_shared_E4_Expr"));
    }

    #[test]
    fn emit_c99_includes_win32_and_posix_threading_guards() {
        let code = r#"
fn main() {
    let a = zeros(4, 4)
    let b = ones(4, 4)
    print(sum(a @ b))
}
"#;
        let src = SourceFile::new("win32_threads_test.mr", code);
        let chk = check_source("win32_threads_test.mr", code).unwrap();
        let mut ir = lower_program(&src, &chk).unwrap();
        let _ = plan_arenas(&mut ir);
        let c = emit_c99(&ir);
        assert!(c.contains("#if defined(_WIN32)"));
        assert!(c.contains("InitOnceExecuteOnce"));
        assert!(c.contains("_beginthreadex"));
        assert!(c.contains("WaitForSingleObject"));
        assert!(c.contains("__declspec(dllexport)"));
        assert!(c.contains("pthread_once"));
        assert!(c.contains("pthread_create"));
        assert!(c.contains("pthread_join"));
    }

    #[test]
    fn driver_formats_msvc_and_posix_c_compiler_args() {
        use std::ffi::OsStr;
        use std::path::Path;
        use std::process::Command;

        let (ov_msvc, is_msvc) = super::driver::select_c_compiler(Some("C:\\MSVC\\cl.exe"), true);
        assert_eq!(ov_msvc, "C:\\MSVC\\cl.exe");
        assert!(is_msvc);

        let (ov_posix, is_msvc_posix) = super::driver::select_c_compiler(Some("clang"), false);
        assert_eq!(ov_posix, "clang");
        assert!(!is_msvc_posix);

        let mut msvc_cmd = Command::new("cl.exe");
        super::driver::configure_c_compiler_args(
            &mut msvc_cmd,
            true,
            true,
            Path::new("tmp.c"),
            Path::new("out.dll"),
            true,
            false,
            false,
            false,
            false,
            &["user32".to_string()],
            crate::gpu::GpuTarget::None,
        );
        let msvc_args: Vec<String> = msvc_cmd
            .get_args()
            .map(|a: &OsStr| a.to_string_lossy().into_owned())
            .collect();
        assert!(msvc_args.contains(&"/nologo".to_string()));
        assert!(msvc_args.contains(&"/O2".to_string()));
        assert!(msvc_args.contains(&"/LD".to_string()));
        assert!(msvc_args.contains(&"/Fe:out.dll".to_string()));
        assert!(msvc_args.contains(&"user32.lib".to_string()));
        assert!(!msvc_args.iter().any(|a| a.contains("pthread") || a == "-lm"));

        let mut posix_cmd = Command::new("cc");
        super::driver::configure_c_compiler_args(
            &mut posix_cmd,
            false,
            false,
            Path::new("tmp.c"),
            Path::new("out"),
            false,
            true,
            false,
            false,
            false,
            &[],
            crate::gpu::GpuTarget::None,
        );
        let posix_args: Vec<String> = posix_cmd
            .get_args()
            .map(|a: &OsStr| a.to_string_lossy().into_owned())
            .collect();
        assert!(posix_args.contains(&"-std=c99".to_string()));
        assert!(posix_args.contains(&"-O3".to_string()));
        assert!(posix_args.contains(&"-pthread".to_string()));
        assert!(posix_args.contains(&"-lm".to_string()));
        assert!(!posix_args.contains(&"-march=native".to_string()));

        let mut fast_posix_cmd = Command::new("cc");
        super::driver::configure_c_compiler_args(
            &mut fast_posix_cmd,
            false,
            false,
            Path::new("tmp.c"),
            Path::new("out"),
            false,
            false,
            true,
            false,
            false,
            &[],
            crate::gpu::GpuTarget::None,
        );
        let fast_args: Vec<String> = fast_posix_cmd
            .get_args()
            .map(|a: &OsStr| a.to_string_lossy().into_owned())
            .collect();
        assert!(fast_args.contains(&"-O1".to_string()));
        assert!(!fast_args.contains(&"-O3".to_string()));

        let mut fast_msvc_cmd = Command::new("cl.exe");
        super::driver::configure_c_compiler_args(
            &mut fast_msvc_cmd,
            true,
            true,
            Path::new("tmp.c"),
            Path::new("out.exe"),
            false,
            false,
            true,
            false,
            false,
            &[],
            crate::gpu::GpuTarget::None,
        );
        let fast_msvc_args: Vec<String> = fast_msvc_cmd
            .get_args()
            .map(|a: &OsStr| a.to_string_lossy().into_owned())
            .collect();
        assert!(fast_msvc_args.contains(&"/O1".to_string()));
        assert!(!fast_msvc_args.contains(&"/O2".to_string()));
    }

    #[test]
    fn emit_c99_impl_methods_pointer_mut_self_and_assoc() {
        let code = r#"
schema Acc {
    total: i64
}

impl Acc {
    fn zero() -> Self {
        return Self { total: 0 }
    }

    fn add(var self, d: i64) -> i64 {
        self.total = self.total + d
        return self.total
    }
}

fn main() {
    var a = Acc::zero()
    print(a.add(9))
}
"#;
        let src = SourceFile::new("impl_aot.mr", code);
        let checked = check_source("impl_aot.mr", code).unwrap();
        let mut ir = lower_program(&src, &checked).unwrap();
        let _ = plan_arenas(&mut ir);
        let c = emit_c99(&ir);
        assert!(c.contains("mora_m3_Acc_zero("));
        assert!(c.contains("mora_m3_Acc_add("));
        assert!(c.contains("*p_0 = v0;"));
        assert!(c.contains("_mora_mut_self"));
    }

    #[test]
    fn emit_c99_split_unit_vs_standalone() {
        let code = r#"
fn main() {
    let a = ones(2, 3)
    let b = ones(3, 2)
    print(sum(a @ b))
}
"#;
        let src = SourceFile::new("split_unit.mr", code);
        let checked = check_source("split_unit.mr", code).unwrap();
        let mut ir = lower_program(&src, &checked).unwrap();
        let _ = plan_arenas(&mut ir);

        let standalone = emit_c99(&ir);
        assert!(!standalone.contains("#define MORA_RT_DECL_ONLY"));
        assert!(!standalone.contains("#define MORA_RT_IMPL"));
        assert!(standalone.contains("mora_arena_add_slab"));

        let rt_unit = super::emit_c99_runtime_unit();
        assert!(rt_unit.contains("#define MORA_RT_IMPL"));
        assert!(rt_unit.contains("MORA_INITIAL_SLAB_BYTES"));
        assert!(rt_unit.contains("MORA_MAX_SLAB_BYTES"));
        assert!(rt_unit.contains("mora_arena_add_slab"));

        let user_unit = super::emit_c99_split_user(&ir, false, crate::gpu::GpuTarget::None);
        assert!(user_unit.contains("#define MORA_RT_DECL_ONLY"));
        assert!(!user_unit.contains("mora_arena_add_slab"));
        assert!(user_unit.contains("mora_fn_main("));
    }

    #[test]
    fn emit_windows_native_runtime_guards_and_driver_links() {
        let code = r#"
fn handle(req: Request) -> Response {
    return http.text(200, "ok")
}

fn main() {
    let entries = fs.list_dir(".")
    let p = proc.run("echo", ["hi"])
    print(len(entries))
    print(p.status)
    http.serve("127.0.0.1:0", handle, 1)
}
"#;
        let src = SourceFile::new("win_parity.mr", code);
        let checked = check_source("win_parity.mr", code).unwrap();
        let mut ir = lower_program(&src, &checked).unwrap();
        let _ = plan_arenas(&mut ir);
        let c = emit_c99(&ir);

        assert!(c.contains("_O_BINARY"));
        assert!(c.contains("CreateProcessA"));
        assert!(c.contains("FindFirstFileA"));
        assert!(c.contains("WSAStartup"));
        assert!(c.contains("WSAPoll"));

        let mut msvc_cmd = std::process::Command::new("cl.exe");
        super::driver::configure_c_compiler_args(
            &mut msvc_cmd,
            true,
            true,
            std::path::Path::new("tmp.c"),
            std::path::Path::new("out.exe"),
            false,
            false,
            false,
            false,
            false,
            &[
                "/I/inc/sqlite".to_string(),
                "rt.obj".to_string(),
                "ws2_32".to_string(),
                "bcrypt".to_string(),
            ],
            crate::gpu::GpuTarget::None,
        );
        let msvc_args: Vec<String> = msvc_cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(msvc_args.contains(&"/I/inc/sqlite".to_string()));
        assert!(msvc_args.contains(&"rt.obj".to_string()));
        assert!(msvc_args.contains(&"ws2_32.lib".to_string()));
        assert!(msvc_args.contains(&"bcrypt.lib".to_string()));
    }

    #[test]
    fn emit_c99_ptr_struct_callback_header_and_compiler_flags() {
        let code = r#"
schema Rect {
    w: i64
    h: i64
}

extern fn c_area(r: Rect, cb: Ptr) -> i64

fn mul_cb(a: i64, b: i64, ctx: Ptr) -> i64 {
    if ffi.is_null(ctx) {
        return a * b
    }
    return a * b + ffi.to_int(ctx)
}

fn export_rect(w: i64, h: i64) -> Rect {
    return Rect { w: w, h: h }
}

fn main() {
    let cb = ffi.callback(mul_cb)
    let p = ffi.from_int(5)
    let r = Rect { w: 3, h: 4 }
    print(c_area(r, cb))
    print(str(p))
}
"#;
        let src = SourceFile::new("ffi_rich.mr", code);
        let checked = check_source("ffi_rich.mr", code).unwrap();
        let mut ir = lower_program(&src, &checked).unwrap();
        let _ = plan_arenas(&mut ir);
        let c = emit_c99(&ir);

        assert!(c.contains("MORA_SCHEMA_Rect_DEFINED"));
        assert!(c.contains("extern int64_t c_area(MoraSchema_Rect arg_0, void * arg_1);"));
        assert!(c.contains("static int64_t mora_cb_mul_cb(int64_t p_0, int64_t p_1, void * p_2);"));
        assert!(c.contains("static int64_t mora_cb_mul_cb(int64_t p_0, int64_t p_1, void * p_2) {"));
        assert!(c.contains("_cb.f = mora_cb_mul_cb;"));

        let hdr = emit_c_header(&ir);
        assert!(hdr.contains("MORA_SCHEMA_Rect_DEFINED"));
        assert!(hdr.contains("MoraSchema_Rect mora_export_rect(int64_t p_0, int64_t p_1);"));

        let mut msvc_cmd = std::process::Command::new("cl.exe");
        super::driver::configure_c_compiler_args(
            &mut msvc_cmd,
            true,
            true,
            std::path::Path::new("tmp.c"),
            std::path::Path::new("out.exe"),
            false,
            false,
            false,
            false,
            false,
            &[
                "-I/inc/a".to_string(),
                "-DFOO=2".to_string(),
                "-L/lib/a".to_string(),
                "widget".to_string(),
            ],
            crate::gpu::GpuTarget::None,
        );
        let msvc_args: Vec<String> = msvc_cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(msvc_args.contains(&"/I/inc/a".to_string()));
        assert!(msvc_args.contains(&"/DFOO=2".to_string()));
        assert!(msvc_args.contains(&"widget.lib".to_string()));
        let link_pos = msvc_args.iter().position(|a| a == "/link").unwrap();
        let libpath_pos = msvc_args.iter().position(|a| a == "/LIBPATH:/lib/a").unwrap();
        assert!(libpath_pos > link_pos);

        let mut mac_cmd = std::process::Command::new("cc");
        super::driver::configure_c_compiler_args(
            &mut mac_cmd,
            false,
            false,
            std::path::Path::new("tmp.c"),
            std::path::Path::new("out"),
            false,
            true,
            false,
            false,
            false,
            &["-framework".to_string(), "Foundation".to_string()],
            crate::gpu::GpuTarget::None,
        );
        let mac_args: Vec<String> = mac_cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(mac_args.contains(&"-framework".to_string()));
        assert!(mac_args.contains(&"Foundation".to_string()));
        assert!(!mac_args.contains(&"-lFoundation".to_string()));
    }

    #[test]
    fn emit_c99_concurrency_mutex_unix_and_http_client() {
        let code = r#"
schema PingResp {
    ok: bool
}

fn worker(ch: chan[i64], m: Mutex[i64], step: i64) -> i64 {
    m.lock()
    m.set(m.get() + step)
    m.unlock()
    ch.send(step)
    return step
}

fn main() {
    let ch: chan[i64] = chan.new(i64, 4)
    let m: Mutex[i64] = sync.mutex(0)
    let t = spawn worker(ch, m, 7)
    let srv = unix.listen("/tmp/mora_ut_dummy.sock", 0o600)
    select {
        ch.recv() => v { print(v) }
        srv.accept() => c {
            match c {
                Some(s) => { s.close() }
                None => {}
            }
        }
        timeout(10) => { print("to") }
    }
    srv.close()
    print(join(t))
    let _txt = http.get("http://127.0.0.1:9999/hi")
    let _res = http.request("POST", "http://127.0.0.1:9999/p", {"X-A": "1"}, "{\"ok\":true}", 500)
}
"#;
        let src = SourceFile::new("conc_c99.mr", code);
        let checked = check_source("conc_c99.mr", code).unwrap();
        let mut ir = lower_program(&src, &checked).unwrap();
        let _ = plan_arenas(&mut ir);
        let c = emit_c99(&ir);

        for needle in [
            "MoraTask",
            "MoraSpawnCtx_",
            "mora_spawn_entry_",
            "MoraChan",
            "MoraMutex",
            "mora_select_wait(",
            "MoraUnixListener",
            "MORA_HAS_UNIX",
            "mora_http_client_request(",
            "mora_http_client_text(",
            "mora_conc_free();",
            "mora_unix_free();",
            "use_lock",
            "kept_spares",
        ] {
            assert!(c.contains(needle), "missing {} in emitted C99", needle);
        }
    }

    #[test]
    fn emit_c99_bitwise_bytes_and_defer() {
        let code = r#"
fn calc(input: Bytes) -> Result[i64, str] {
    var b = input
    defer print("cleanup")
    let sub = b.slice(0, 1)
    b.append(sub)
    let x = (~0 & 0xFF) << 2 >> 1
    let raw = fs.read_bytes("dummy.bin")
    return Ok(x + raw.len())
}

fn main() {
    var b = bytes.from_str("hi")
    let _r = calc(b)
}
"#;
        let src = SourceFile::new("p4a_c99.mr", code);
        let checked = check_source("p4a_c99.mr", code).unwrap();
        let mut ir = lower_program(&src, &checked).unwrap();
        let _ = plan_arenas(&mut ir);
        let c = emit_c99(&ir);

        for needle in [
            "MoraBytes",
            "mora_shl_i64(",
            "mora_shr_i64(",
            "mora_bytes_slice(",
            "mora_bytes_append(",
            "mora_fs_read_bytes(",
            "\"cleanup\"",
        ] {
            assert!(c.contains(needle), "missing {} in emitted C99", needle);
        }
    }

    #[test]
    fn driver_configures_windows_gui_subsystem_flags_and_fs_meta() {
        let mut msvc_gui = std::process::Command::new("cl.exe");
        super::driver::configure_c_compiler_args(
            &mut msvc_gui,
            true,
            true,
            std::path::Path::new("tmp.c"),
            std::path::Path::new("app.exe"),
            false,
            false,
            false,
            false,
            true,
            &[],
            crate::gpu::GpuTarget::None,
        );
        let msvc_args: Vec<String> = msvc_gui
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(msvc_args.contains(&"/link".to_string()));
        assert!(msvc_args.contains(&"/SUBSYSTEM:WINDOWS".to_string()));
        assert!(msvc_args.contains(&"/ENTRY:mainCRTStartup".to_string()));

        let mut mingw_gui = std::process::Command::new("gcc.exe");
        super::driver::configure_c_compiler_args(
            &mut mingw_gui,
            false,
            true,
            std::path::Path::new("tmp.c"),
            std::path::Path::new("app.exe"),
            false,
            false,
            false,
            false,
            true,
            &[],
            crate::gpu::GpuTarget::None,
        );
        let mingw_args: Vec<String> = mingw_gui
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(mingw_args.contains(&"-mwindows".to_string()));

        let mut linux_gui = std::process::Command::new("cc");
        super::driver::configure_c_compiler_args(
            &mut linux_gui,
            false,
            false,
            std::path::Path::new("tmp.c"),
            std::path::Path::new("app"),
            false,
            false,
            false,
            false,
            true,
            &[],
            crate::gpu::GpuTarget::None,
        );
        let linux_args: Vec<String> = linux_gui
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(!linux_args.contains(&"-mwindows".to_string()));

        let mut lto_posix = std::process::Command::new("cc");
        super::driver::configure_c_compiler_args(
            &mut lto_posix,
            false,
            false,
            std::path::Path::new("tmp.c"),
            std::path::Path::new("app"),
            false,
            false,
            false,
            true,
            false,
            &[],
            crate::gpu::GpuTarget::None,
        );
        let lto_posix_args: Vec<String> = lto_posix
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(lto_posix_args.contains(&"-flto".to_string()));
        if !cfg!(target_os = "macos") {
            assert!(lto_posix_args.contains(&"-Wl,-s".to_string()));
        }

        let mut lto_msvc = std::process::Command::new("cl.exe");
        super::driver::configure_c_compiler_args(
            &mut lto_msvc,
            true,
            true,
            std::path::Path::new("tmp.c"),
            std::path::Path::new("app.exe"),
            false,
            false,
            false,
            true,
            false,
            &[],
            crate::gpu::GpuTarget::None,
        );
        let lto_msvc_args: Vec<String> = lto_msvc
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(lto_msvc_args.contains(&"/GL".to_string()));
        assert!(lto_msvc_args.contains(&"/LTCG".to_string()));

        let code = r#"
fn main() {
    let sz = fs.file_size("a.bin")
    fs.rename("a.bin", "b.bin")
    print(sz)
}
"#;
        let src = SourceFile::new("fs_meta.mr", code);
        let checked = check_source("fs_meta.mr", code).unwrap();
        let mut ir = lower_program(&src, &checked).unwrap();
        let _ = plan_arenas(&mut ir);
        let c = emit_c99(&ir);
        assert!(c.contains("mora_fs_file_size("));
        assert!(c.contains("mora_fs_rename("));
    }
