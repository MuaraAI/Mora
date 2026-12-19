// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use crate::ast::UnaryOp;
use crate::gpu::GpuTarget;
use crate::ir::{ArenaRegion, IrEnum, IrFn, IrInstr, IrSchema, IrType, StrOpKind};

use super::emit_ops::{
    arena_expr, emit_binary_c, emit_stdlib_and_server_op, emit_tensor_and_autograd_op, f_arg_val,
    str_arena_expr as ops_str_arena_expr, t_arg_val, wrap_t_val,
};

use super::sys_types::{
    c_type_mode, c_zero_init_mode, collect_reg_types, escape_c_str, ir_type_mangle,
    lvalue_target_c_expr, map_key_kind_c, type_contains_cow,
};

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_fn(
    out: &mut String,
    func: &IrFn,
    fn_idx: usize,
    uses_autograd: bool,
    uses_sys: bool,
    schema_map: &BTreeMap<String, &IrSchema>,
    enum_map: &BTreeMap<String, &IrEnum>,
    gpu: GpuTarget,
) {
    let mut sig = format!(
        "static {} {}(MoraArenaPool *pool, size_t depth",
        c_type_mode(&func.ret_ty, uses_autograd),
        super::c_fn_ident(&func.name)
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
    sig.push_str(") {");
    let _ = writeln!(out, "{}", sig);

    // Silence unused parameter warnings if a function never allocates
    let _ = writeln!(out, "    (void)pool; (void)depth;");
    if func.is_closure {
        let _ = writeln!(out, "    (void)_mora_env;");
    }

    let mut local_tys = BTreeMap::new();
    let param_ids: BTreeSet<usize> = func.params.iter().map(|(v, _)| v.0).collect();
    let mut_self_vid = if func.mut_self {
        func.params.first().map(|(v, _)| v.0)
    } else {
        None
    };
    for var in &func.locals {
        local_tys.insert(var.id.0, var.ty.clone());
        if param_ids.contains(&var.id.0) {
            let deref = if mut_self_vid == Some(var.id.0) {
                "*"
            } else {
                ""
            };
            let _ = writeln!(
                out,
                "    {} v{} = {}p_{};",
                c_type_mode(&var.ty, uses_autograd),
                var.id.0,
                deref,
                var.id.0
            );
        } else {
            let _ = writeln!(
                out,
                "    {} v{} = {};",
                c_type_mode(&var.ty, uses_autograd),
                var.id.0,
                c_zero_init_mode(&var.ty, uses_autograd)
            );
        }
    }

    // Unpack closure captures from _mora_env
    if func.is_closure && !func.closure_captures.is_empty() {
        let env_name = format!("MoraEnv_{}", super::c_fn_ident(&func.name));
        let _ = writeln!(out, "    {} *_env = ({} *)_mora_env;", env_name, env_name);
        for (idx, (cvid, _)) in func.closure_captures.iter().enumerate() {
            let _ = writeln!(out, "    v{} = _env->c{};", cvid.0, idx);
        }
    }

    // Declare registers (only non-void ones)
    let reg_types = collect_reg_types(func);
    for (idx, rty) in reg_types.iter().enumerate() {
        if *rty != IrType::Void {
            let _ = writeln!(
                out,
                "    {} r{} = {};",
                c_type_mode(rty, uses_autograd),
                idx,
                c_zero_init_mode(rty, uses_autograd)
            );
        }
    }

    let mut mark_ids = BTreeSet::new();
    for instr in &func.instrs {
        if let IrInstr::ArenaMark { id, .. } = instr {
            mark_ids.insert(*id);
        }
    }
    for mid in mark_ids {
        let _ = writeln!(out, "    MoraMark mark_{} = {{0, 0}};", mid);
    }

    let str_arena_expr =
        |region: ArenaRegion| -> &'static str { ops_str_arena_expr(region, uses_sys) };
    let t_arg = |r: crate::ir::Reg| t_arg_val(r, uses_autograd);
    let f_arg = |r: crate::ir::Reg| f_arg_val(r, uses_autograd);
    let wrap_t = |expr: &str| wrap_t_val(expr, uses_autograd);

    for (instr_idx, instr) in func.instrs.iter().enumerate() {
        if emit_tensor_and_autograd_op(out, instr, uses_autograd)
            || emit_stdlib_and_server_op(out, instr, uses_autograd)
        {
            continue;
        }
        match instr {
            IrInstr::ArenaMark { id, region } => {
                let _ = writeln!(
                    out,
                    "    mark_{} = mora_arena_mark({});",
                    id,
                    arena_expr(*region)
                );
            }
            IrInstr::ArenaReset { id, region } => {
                let _ = writeln!(
                    out,
                    "    mora_arena_reset({}, mark_{});",
                    arena_expr(*region),
                    id
                );
            }
            IrInstr::PromoteTensor { dst, src } => {
                let fn_name = if uses_autograd {
                    "mora_ag_tensor_promote"
                } else {
                    "mora_tensor_promote"
                };
                let _ = writeln!(
                    out,
                    "    r{} = {}({}, r{});",
                    dst.0,
                    fn_name,
                    arena_expr(ArenaRegion::Caller),
                    src.0
                );
            }
            IrInstr::PromoteStr { dst, src } => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_str_promote({}, r{});",
                    dst.0,
                    str_arena_expr(ArenaRegion::Caller),
                    src.0
                );
            }
            IrInstr::ConstInt { dst, val } => {
                let _ = writeln!(out, "    r{} = (int64_t)({}LL);", dst.0, val);
            }
            IrInstr::ConstFloat { dst, val } => {
                if uses_autograd {
                    let _ = writeln!(out, "    r{} = mora_ag_float((float)({:.9e}));", dst.0, val);
                } else {
                    let _ = writeln!(out, "    r{} = (float)({:.9e});", dst.0, val);
                }
            }
            IrInstr::ConstF64 { dst, val } => {
                let _ = writeln!(out, "    r{} = (double)({:.17e});", dst.0, val);
            }
            IrInstr::ConstBool { dst, val } => {
                let _ = writeln!(out, "    r{} = {};", dst.0, val);
            }
            IrInstr::ConstStr { dst, val } => {
                let _ = writeln!(out, "    r{} = {};", dst.0, escape_c_str(val));
            }
            IrInstr::LoadVar { dst, var, .. } => {
                let _ = writeln!(out, "    r{} = v{};", dst.0, var.0);
            }
            IrInstr::StoreVar { var, src, ty } => {
                if uses_sys && type_contains_cow(ty, schema_map, enum_map) {
                    let _ = writeln!(
                        out,
                        "    mora_mark_shared_{}(&r{});",
                        ir_type_mangle(ty),
                        src.0
                    );
                }
                let _ = writeln!(out, "    v{} = r{};", var.0, src.0);
            }
            IrInstr::Unary {
                dst,
                op,
                src,
                ty,
                region,
            } => match (op, ty) {
                (UnaryOp::Neg, IrType::I64) => {
                    let _ = writeln!(out, "    r{} = -r{};", dst.0, src.0);
                }
                (UnaryOp::Neg, IrType::F32) => {
                    if uses_autograd {
                        let _ = writeln!(out, "    r{} = mora_ag_scalar_neg(r{});", dst.0, src.0);
                    } else {
                        let _ = writeln!(out, "    r{} = -r{};", dst.0, src.0);
                    }
                }
                (UnaryOp::Neg, IrType::F64) => {
                    let _ = writeln!(out, "    r{} = -r{};", dst.0, src.0);
                }
                (UnaryOp::Neg, IrType::Tensor { .. }) => {
                    let fn_name = if uses_autograd {
                        "mora_ag_neg"
                    } else {
                        "mora_tensor_neg"
                    };
                    let _ = writeln!(
                        out,
                        "    r{} = {}({}, r{});",
                        dst.0,
                        fn_name,
                        arena_expr(*region),
                        src.0
                    );
                }
                (UnaryOp::Not, IrType::Bool) => {
                    let _ = writeln!(out, "    r{} = !r{};", dst.0, src.0);
                }
                (UnaryOp::BitNot, IrType::I64) => {
                    let _ = writeln!(out, "    r{} = ~r{};", dst.0, src.0);
                }
                _ => {}
            },
            IrInstr::Binary {
                dst,
                op,
                lhs,
                rhs,
                lhs_ty,
                rhs_ty,
                out_ty,
                region,
            } => emit_binary_c(
                out,
                *dst,
                *op,
                *lhs,
                *rhs,
                lhs_ty,
                rhs_ty,
                out_ty,
                arena_expr(*region),
                str_arena_expr(*region),
                uses_autograd,
                uses_sys,
                gpu,
            ),
            IrInstr::StrLen { dst, src } => {
                if uses_sys {
                    let _ = writeln!(out, "    r{} = mora_str_char_len(r{});", dst.0, src.0);
                } else {
                    let _ = writeln!(out, "    r{} = (int64_t)strlen(r{});", dst.0, src.0);
                }
            }
            IrInstr::EnvGet { dst, key, region } => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_env_get({}, r{});",
                    dst.0,
                    str_arena_expr(*region),
                    key.0
                );
            }
            IrInstr::EnvGetOr {
                dst,
                key,
                default,
                region,
            } => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_env_get_or({}, r{}, r{});",
                    dst.0,
                    str_arena_expr(*region),
                    key.0,
                    default.0
                );
            }
            IrInstr::GgufMeta {
                dst,
                path,
                key,
                region,
            } => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_gguf_meta({}, r{}, r{});",
                    dst.0,
                    str_arena_expr(*region),
                    path.0,
                    key.0
                );
            }
            IrInstr::GgufLoad {
                dst,
                path,
                name,
                region,
            } => {
                let call = format!(
                    "mora_gguf_load({}, r{}, r{})",
                    arena_expr(*region),
                    path.0,
                    name.0
                );
                let _ = writeln!(out, "    r{} = {};", dst.0, wrap_t(&call));
            }
            IrInstr::GgufSave {
                path,
                name,
                tensor,
                quant,
            } => {
                let q_arg = match quant {
                    Some(qr) => format!("r{}", qr.0),
                    None => "\"f32\"".to_string(),
                };
                let _ = writeln!(
                    out,
                    "    mora_gguf_save(r{}, r{}, {}, {});",
                    path.0,
                    name.0,
                    t_arg(*tensor),
                    q_arg
                );
            }
            IrInstr::GgufSetMeta { path, key, value } => {
                let _ = writeln!(
                    out,
                    "    mora_gguf_set_meta(r{}, r{}, r{});",
                    path.0, key.0, value.0
                );
            }
            IrInstr::AssertTensorShape { src, expected_dims } => {
                let dim_lits: Vec<String> = expected_dims
                    .iter()
                    .map(|d| match d {
                        Some(v) => format!("{}LL", v),
                        None => "-1LL".to_string(),
                    })
                    .collect();
                let _ = writeln!(
                    out,
                    "    {{ const int64_t _exp[] = {{ {} }}; mora_assert_tensor_shape({}, {}u, _exp); }}",
                    dim_lits.join(", "),
                    t_arg(*src),
                    expected_dims.len()
                );
            }
            IrInstr::Assert { cond, message } => {
                let msg_expr = match message {
                    Some(m) => format!("r{}", m.0),
                    None => escape_c_str("kondisi assertion bernilai false"),
                };
                let _ = writeln!(
                    out,
                    "    if (!r{}) {{ fprintf(stderr, \"error[E0408]: %s\\n\", {}); exit(1); }}",
                    cond.0, msg_expr
                );
            }
            IrInstr::AssertEq {
                lhs,
                rhs,
                lhs_ty,
                ..
            } => match lhs_ty {
                IrType::I64 => {
                    let _ = writeln!(out, "    if (r{} != r{}) {{ fprintf(stderr, \"error[E0408]: assert_eq gagal: kiri = %lld, kanan = %lld\\n\", (long long)r{}, (long long)r{}); exit(1); }}", lhs.0, rhs.0, lhs.0, rhs.0);
                }
                IrType::F32 => {
                    let _ = writeln!(out, "    if ({} != {}) {{ fprintf(stderr, \"error[E0408]: assert_eq gagal: kiri = %f, kanan = %f\\n\", (double){}, (double){}); exit(1); }}", f_arg(*lhs), f_arg(*rhs), f_arg(*lhs), f_arg(*rhs));
                }
                IrType::F64 => {
                    let _ = writeln!(out, "    if (r{} != r{}) {{ fprintf(stderr, \"error[E0408]: assert_eq gagal: kiri = %f, kanan = %f\\n\", (double)r{}, (double)r{}); exit(1); }}", lhs.0, rhs.0, lhs.0, rhs.0);
                }
                IrType::Bool => {
                    let _ = writeln!(out, "    if (r{} != r{}) {{ fprintf(stderr, \"error[E0408]: assert_eq gagal: kiri = %d, kanan = %d\\n\", (int)r{}, (int)r{}); exit(1); }}", lhs.0, rhs.0, lhs.0, rhs.0);
                }
                IrType::Str => {
                    let _ = writeln!(out, "    if (!r{} || !r{} || strcmp(r{}, r{}) != 0) {{ fprintf(stderr, \"error[E0408]: assert_eq gagal: kiri = %s, kanan = %s\\n\", r{} ? r{} : \"(null)\", r{} ? r{} : \"(null)\"); exit(1); }}", lhs.0, rhs.0, lhs.0, rhs.0, lhs.0, lhs.0, rhs.0, rhs.0);
                }
                IrType::Bytes => {
                    let _ = writeln!(out, "    if (!mora_bytes_eq(r{}, r{})) {{ fprintf(stderr, \"error[E0408]: assert_eq gagal untuk Bytes: panjang kiri = %zu, kanan = %zu\\n\", r{}.len, r{}.len); exit(1); }}", lhs.0, rhs.0, lhs.0, rhs.0);
                }
                IrType::Tensor { .. } => {
                    let _ = writeln!(out, "    {{ MoraTensor _ta = {}; MoraTensor _tb = {}; bool _eq = _ta.rank == _tb.rank && _ta.len == _tb.len; for (size_t _i = 0u; _eq && _i < _ta.rank; _i++) {{ if (_ta.dims[_i] != _tb.dims[_i]) _eq = false; }} for (size_t _i = 0u; _eq && _i < _ta.len; _i++) {{ if (_ta.data[_i] != _tb.data[_i]) _eq = false; }} if (!_eq) {{ fprintf(stderr, \"error[E0408]: assert_eq gagal untuk Tensor (rank kiri = %zu, kanan = %zu; len kiri = %zu, kanan = %zu)\\n\", _ta.rank, _tb.rank, _ta.len, _tb.len); exit(1); }} }}", t_arg(*lhs), t_arg(*rhs));
                }
                _ => {
                    let _ = writeln!(out, "    {{ fprintf(stderr, \"error[E0501]: assert_eq() tidak didukung untuk tipe ini di backend native\\n\"); exit(1); }}");
                }
            },
            IrInstr::AssertNear { lhs, rhs, tol } => {
                let _ = writeln!(
                    out,
                    "    {{ float _a = {}; float _b = {}; float _t = {}; float _d = fabsf(_a - _b); if (!isfinite(_a) || !isfinite(_b) || !isfinite(_t) || _t < 0.0f || _d > _t) {{ fprintf(stderr, \"error[E0408]: assert_near gagal: |%f - %f| = %f (toleransi %f)\\n\", (double)_a, (double)_b, (double)_d, (double)_t); exit(1); }} }}",
                    f_arg(*lhs),
                    f_arg(*rhs),
                    f_arg(*tol)
                );
            }
            IrInstr::CastInt { dst, src, src_ty } => match src_ty {
                IrType::I64 => {
                    let _ = writeln!(out, "    r{} = r{};", dst.0, src.0);
                }
                IrType::F32 => {
                    let _ = writeln!(out, "    r{} = (int64_t){};", dst.0, f_arg(*src));
                }
                IrType::F64 => {
                    let _ = writeln!(out, "    r{} = (int64_t)r{};", dst.0, src.0);
                }
                IrType::Bool => {
                    let _ = writeln!(out, "    r{} = r{} ? 1 : 0;", dst.0, src.0);
                }
                IrType::Str => {
                    if uses_sys {
                        let _ = writeln!(out, "    r{} = mora_str_to_i64(r{});", dst.0, src.0);
                    } else {
                        let _ = writeln!(out, "    r{} = strtoll(r{}, NULL, 10);", dst.0, src.0);
                    }
                }
                _ => {}
            },
            IrInstr::CastF64 { dst, src, src_ty } => match src_ty {
                IrType::F64 => {
                    let _ = writeln!(out, "    r{} = r{};", dst.0, src.0);
                }
                IrType::F32 => {
                    let _ = writeln!(out, "    r{} = (double){};", dst.0, f_arg(*src));
                }
                IrType::I64 => {
                    let _ = writeln!(out, "    r{} = (double)r{};", dst.0, src.0);
                }
                IrType::Str => {
                    if uses_sys {
                        let _ = writeln!(out, "    r{} = mora_str_to_f64(r{});", dst.0, src.0);
                    } else {
                        let _ = writeln!(out, "    r{} = strtod(r{}, NULL);", dst.0, src.0);
                    }
                }
                _ => {}
            },
            IrInstr::CastFloat { dst, src, src_ty } => {
                let wrap_f = |expr: &str| -> String {
                    if uses_autograd {
                        format!("mora_ag_float({})", expr)
                    } else {
                        expr.to_string()
                    }
                };
                match src_ty {
                    IrType::F32 => {
                        let _ = writeln!(out, "    r{} = r{};", dst.0, src.0);
                    }
                    IrType::F64 => {
                        let e = format!("(float)r{}", src.0);
                        let _ = writeln!(out, "    r{} = {};", dst.0, wrap_f(&e));
                    }
                    IrType::I64 => {
                        let e = format!("(float)r{}", src.0);
                        let _ = writeln!(out, "    r{} = {};", dst.0, wrap_f(&e));
                    }
                    IrType::Str => {
                        let e = if uses_sys {
                            format!("mora_str_to_f32(r{})", src.0)
                        } else {
                            format!("strtof(r{}, NULL)", src.0)
                        };
                        let _ = writeln!(out, "    r{} = {};", dst.0, wrap_f(&e));
                    }
                    _ => {}
                }
            }
            IrInstr::ToStr {
                dst,
                src,
                src_ty,
                region,
            } => {
                let a = str_arena_expr(*region);
                match src_ty {
                    IrType::I64 => {
                        let _ =
                            writeln!(out, "    r{} = mora_i64_to_str({}, r{});", dst.0, a, src.0);
                    }
                    IrType::F32 => {
                        let _ = writeln!(
                            out,
                            "    r{} = mora_f32_to_str({}, {});",
                            dst.0,
                            a,
                            f_arg(*src)
                        );
                    }
                    IrType::F64 => {
                        let _ =
                            writeln!(out, "    r{} = mora_f64_to_str({}, r{});", dst.0, a, src.0);
                    }
                    IrType::Bool => {
                        let _ =
                            writeln!(out, "    r{} = r{} ? \"true\" : \"false\";", dst.0, src.0);
                    }
                    IrType::Str => {
                        let _ = writeln!(out, "    r{} = r{};", dst.0, src.0);
                    }
                    IrType::ShapeList => {
                        let _ = writeln!(
                            out,
                            "    r{} = mora_shape_to_str({}, r{});",
                            dst.0, a, src.0
                        );
                    }
                    IrType::Tensor { .. } => {
                        let _ = writeln!(
                            out,
                            "    {{ MoraTensor _t = {}; size_t _cap = 32u + _t.rank * 24u + 6u * 64u; char *_s = (char *)mora_arena_alloc({}, _cap); size_t _n = (size_t)snprintf(_s, _cap, \"f32[\"); for (size_t _i = 0; _i < _t.rank; _i++) _n += (size_t)snprintf(_s + _n, _cap - _n, \"%s%lld\", _i ? \", \" : \"\", (long long)_t.dims[_i]); _n += (size_t)snprintf(_s + _n, _cap - _n, \"]([\"); size_t _prev = _t.len < 6u ? _t.len : 6u; for (size_t _i = 0; _i < _prev; _i++) {{ double _v = (double)_t.data[_i]; if (isnan(_v)) _n += (size_t)snprintf(_s + _n, _cap - _n, \"%sNaN\", _i ? \", \" : \"\"); else _n += (size_t)snprintf(_s + _n, _cap - _n, \"%s%.4f\", _i ? \", \" : \"\", _v); }} if (_t.len > _prev) _n += (size_t)snprintf(_s + _n, _cap - _n, \", ...\"); snprintf(_s + _n, _cap - _n, \"])\"); r{} = _s; }}",
                            t_arg(*src), a, dst.0
                        );
                    }
                    IrType::Ptr => {
                        let _ = writeln!(
                            out,
                            "    if (!r{}) {{ r{} = \"null\"; }} else {{ char *_pb = (char *)mora_arena_alloc({}, 32u); snprintf(_pb, 32u, \"0x%llx\", (unsigned long long)(uintptr_t)r{}); r{} = _pb; }}",
                            src.0, dst.0, a, src.0, dst.0
                        );
                    }
                    IrType::List(_)
                    | IrType::Map(_, _)
                    | IrType::Bytes
                    | IrType::Schema(_)
                    | IrType::ProcResult
                    | IrType::Request
                    | IrType::Response
                    | IrType::Option(_)
                    | IrType::Result(_, _)
                    | IrType::Enum(_)
                    | IrType::Task(_)
                    | IrType::Chan(_)
                    | IrType::Mutex(_)
                    | IrType::RwLock(_)
                    | IrType::AtomicI64
                    | IrType::AtomicBool
                    | IrType::AtomicF64
                    | IrType::UnixListener
                    | IrType::UnixStream
                    | IrType::TcpListener
                    | IrType::TcpStream
                    | IrType::UdpSocket
                    | IrType::WsListener
                    | IrType::WsConn
                    | IrType::ChildProc => {
                        let m = ir_type_mangle(src_ty);
                        let _ = writeln!(
                            out,
                            "    {{ MoraStrBuf _sb; mora_sb_init(&_sb); mora_fmt_{}(&_sb, r{}, false); r{} = mora_sb_finish(&g_mora_sys_arena, &_sb); }}",
                            m, src.0, dst.0
                        );
                    }
                    _ => {}
                }
            }
            IrInstr::StructInit {
                dst,
                schema,
                fields,
            } => {
                let _ = writeln!(out, "    {{ MoraSchema_{} tmp = {{0}};", schema);
                for (fname, reg, fty) in fields {
                    if uses_sys && type_contains_cow(fty, schema_map, enum_map) {
                        let _ = writeln!(
                            out,
                            "      mora_mark_shared_{}(&r{});",
                            ir_type_mangle(fty),
                            reg.0
                        );
                    }
                    if uses_sys && matches!(fty, IrType::Tensor { .. }) {
                        let pfn = if uses_autograd {
                            "mora_ag_tensor_promote"
                        } else {
                            "mora_tensor_promote"
                        };
                        let _ = writeln!(
                            out,
                            "      r{} = {}(&g_mora_sys_arena, r{});",
                            reg.0, pfn, reg.0
                        );
                    }
                    let _ = writeln!(out, "      tmp.f_{} = r{};", fname, reg.0);
                }
                let _ = writeln!(out, "      r{} = tmp; }}", dst.0);
            }
            IrInstr::FieldGet {
                dst,
                obj,
                schema,
                field,
                ..
            } => {
                if schema == "ProcResult" && (field == "stdout" || field == "stderr") {
                    let _ = writeln!(out, "    r{} = r{}.f_{};", dst.0, obj.0, field);
                } else if schema == "ProcResult" && field == "status" {
                    let _ = writeln!(out, "    r{} = r{}.status;", dst.0, obj.0);
                } else {
                    let _ = writeln!(out, "    r{} = r{}.f_{};", dst.0, obj.0, field);
                }
            }
            IrInstr::FieldSet {
                var, path, val, ty, ..
            } => {
                if uses_sys && type_contains_cow(ty, schema_map, enum_map) {
                    let _ = writeln!(
                        out,
                        "    mora_mark_shared_{}(&r{});",
                        ir_type_mangle(ty),
                        val.0
                    );
                }
                if uses_sys && matches!(ty, IrType::Tensor { .. }) {
                    let pfn = if uses_autograd {
                        "mora_ag_tensor_promote"
                    } else {
                        "mora_tensor_promote"
                    };
                    let _ = writeln!(
                        out,
                        "    r{} = {}(&g_mora_sys_arena, r{});",
                        val.0, pfn, val.0
                    );
                }
                let root_ty = local_tys.get(&var.0).cloned().unwrap_or(IrType::Void);
                let (ptr_expr, _) =
                    lvalue_target_c_expr(*var, &root_ty, path, schema_map, enum_map, uses_autograd);
                let _ = writeln!(out, "    *{} = r{};", ptr_expr, val.0);
            }
            IrInstr::ListNew {
                dst,
                elem_ty,
                items,
            } => {
                let ce = c_type_mode(elem_ty, uses_autograd);
                for r in items {
                    if type_contains_cow(elem_ty, schema_map, enum_map) {
                        let _ = writeln!(
                            out,
                            "    mora_mark_shared_{}(&r{});",
                            ir_type_mangle(elem_ty),
                            r.0
                        );
                    }
                    if uses_sys && matches!(elem_ty, IrType::Tensor { .. }) {
                        let pfn = if uses_autograd {
                            "mora_ag_tensor_promote"
                        } else {
                            "mora_tensor_promote"
                        };
                        let _ =
                            writeln!(out, "    r{} = {}(&g_mora_sys_arena, r{});", r.0, pfn, r.0);
                    }
                }
                let _ = writeln!(
                    out,
                    "    r{} = mora_list_new(sizeof({}), {}u);",
                    dst.0,
                    ce,
                    items.len()
                );
                if !items.is_empty() {
                    let _ = writeln!(out, "    {{ {} *_lp = ({} *)r{}.buf->data;", ce, ce, dst.0);
                    for (idx, r) in items.iter().enumerate() {
                        let _ = writeln!(out, "      _lp[{}u] = r{};", idx, r.0);
                    }
                    let _ = writeln!(out, "    }}");
                }
            }
            IrInstr::ListLen { dst, src } => {
                let _ = writeln!(out, "    r{} = mora_list_len(r{});", dst.0, src.0);
            }
            IrInstr::ListGet {
                dst,
                list,
                idx,
                elem_ty,
            } => {
                let ce = c_type_mode(elem_ty, uses_autograd);
                let _ = writeln!(
                    out,
                    "    r{} = *(const {} *)mora_list_get_ptr(r{}, r{}, sizeof({}));",
                    dst.0, ce, list.0, idx.0, ce
                );
            }
            IrInstr::ListSet {
                var,
                path,
                idx,
                val,
                elem_ty,
            } => {
                let ce = c_type_mode(elem_ty, uses_autograd);
                let elem_has_cow = type_contains_cow(elem_ty, schema_map, enum_map);
                if elem_has_cow {
                    let _ = writeln!(
                        out,
                        "    mora_mark_shared_{}(&r{});",
                        ir_type_mangle(elem_ty),
                        val.0
                    );
                }
                if uses_sys && matches!(elem_ty, IrType::Tensor { .. }) {
                    let pfn = if uses_autograd {
                        "mora_ag_tensor_promote"
                    } else {
                        "mora_tensor_promote"
                    };
                    let _ = writeln!(
                        out,
                        "    r{} = {}(&g_mora_sys_arena, r{});",
                        val.0, pfn, val.0
                    );
                }
                let mark_fn = if elem_has_cow {
                    format!("mora_mark_raw_{}", ir_type_mangle(elem_ty))
                } else {
                    "NULL".to_string()
                };
                let root_ty = local_tys.get(&var.0).cloned().unwrap_or(IrType::Void);
                let (list_ptr, _) =
                    lvalue_target_c_expr(*var, &root_ty, path, schema_map, enum_map, uses_autograd);
                let _ = writeln!(
                    out,
                    "    *(({} *)mora_list_get_mut_ptr((MoraList *){}, r{}, sizeof({}), {})) = r{};",
                    ce, list_ptr, idx.0, ce, mark_fn, val.0
                );
            }
            IrInstr::ListPush {
                var,
                path,
                val,
                elem_ty,
            } => {
                let ce = c_type_mode(elem_ty, uses_autograd);
                let elem_has_cow = type_contains_cow(elem_ty, schema_map, enum_map);
                if elem_has_cow {
                    let _ = writeln!(
                        out,
                        "    mora_mark_shared_{}(&r{});",
                        ir_type_mangle(elem_ty),
                        val.0
                    );
                }
                if uses_sys && matches!(elem_ty, IrType::Tensor { .. }) {
                    let pfn = if uses_autograd {
                        "mora_ag_tensor_promote"
                    } else {
                        "mora_tensor_promote"
                    };
                    let _ = writeln!(
                        out,
                        "    r{} = {}(&g_mora_sys_arena, r{});",
                        val.0, pfn, val.0
                    );
                }
                let mark_fn = if elem_has_cow {
                    format!("mora_mark_raw_{}", ir_type_mangle(elem_ty))
                } else {
                    "NULL".to_string()
                };
                let root_ty = local_tys.get(&var.0).cloned().unwrap_or(IrType::Void);
                let (list_ptr, _) =
                    lvalue_target_c_expr(*var, &root_ty, path, schema_map, enum_map, uses_autograd);
                let _ = writeln!(
                    out,
                    "    mora_list_push_raw((MoraList *){}, &r{}, sizeof({}), {});",
                    list_ptr, val.0, ce, mark_fn
                );
            }
            IrInstr::ListAppend {
                dst,
                list,
                val,
                elem_ty,
            } => {
                let ce = c_type_mode(elem_ty, uses_autograd);
                let elem_has_cow = type_contains_cow(elem_ty, schema_map, enum_map);
                if elem_has_cow {
                    let _ = writeln!(
                        out,
                        "    mora_mark_shared_{}(&r{});",
                        ir_type_mangle(elem_ty),
                        val.0
                    );
                }
                if uses_sys && matches!(elem_ty, IrType::Tensor { .. }) {
                    let pfn = if uses_autograd {
                        "mora_ag_tensor_promote"
                    } else {
                        "mora_tensor_promote"
                    };
                    let _ = writeln!(
                        out,
                        "    r{} = {}(&g_mora_sys_arena, r{});",
                        val.0, pfn, val.0
                    );
                }
                let mark_fn = if elem_has_cow {
                    format!("mora_mark_raw_{}", ir_type_mangle(elem_ty))
                } else {
                    "NULL".to_string()
                };
                let _ = writeln!(
                    out,
                    "    r{} = mora_list_append_raw(r{}, &r{}, sizeof({}), {});",
                    dst.0, list.0, val.0, ce, mark_fn
                );
            }
            IrInstr::ShapeToList { dst, src } => {
                let _ = writeln!(out, "    r{} = mora_shape_to_list(r{});", dst.0, src.0);
            }
            IrInstr::StrOp { dst, op, args, .. } => match op {
                StrOpKind::Split => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_str_split(&g_mora_sys_arena, r{}, r{});",
                        dst.0, args[0].0, args[1].0
                    );
                }
                StrOpKind::Contains => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_str_contains(r{}, r{});",
                        dst.0, args[0].0, args[1].0
                    );
                }
                StrOpKind::StartsWith => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_str_starts_with(r{}, r{});",
                        dst.0, args[0].0, args[1].0
                    );
                }
                StrOpKind::EndsWith => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_str_ends_with(r{}, r{});",
                        dst.0, args[0].0, args[1].0
                    );
                }
                StrOpKind::Lower => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_str_lower(&g_mora_sys_arena, r{});",
                        dst.0, args[0].0
                    );
                }
                StrOpKind::Upper => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_str_upper(&g_mora_sys_arena, r{});",
                        dst.0, args[0].0
                    );
                }
                StrOpKind::Trim => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_str_trim(&g_mora_sys_arena, r{});",
                        dst.0, args[0].0
                    );
                }
                StrOpKind::Replace => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_str_replace(&g_mora_sys_arena, r{}, r{}, r{});",
                        dst.0, args[0].0, args[1].0, args[2].0
                    );
                }
                StrOpKind::Slice => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_str_slice(&g_mora_sys_arena, r{}, r{}, r{});",
                        dst.0, args[0].0, args[1].0, args[2].0
                    );
                }
                StrOpKind::Join => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_str_join(&g_mora_sys_arena, r{}, r{});",
                        dst.0, args[0].0, args[1].0
                    );
                }
                StrOpKind::ByteAt => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_str_byte_at(r{}, r{});",
                        dst.0, args[0].0, args[1].0
                    );
                }
                StrOpKind::FromByte => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_str_from_byte(&g_mora_sys_arena, r{});",
                        dst.0, args[0].0
                    );
                }
                StrOpKind::ToUtf16Bytes => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_str_to_utf16_bytes(r{});",
                        dst.0, args[0].0
                    );
                }
                StrOpKind::FromUtf16Bytes => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_str_from_utf16_bytes(&g_mora_sys_arena, r{});",
                        dst.0, args[0].0
                    );
                }
            },
            IrInstr::MapNew {
                dst,
                key_ty,
                val_ty,
                entries,
            } => {
                let ck = c_type_mode(key_ty, uses_autograd);
                let cv = c_type_mode(val_ty, uses_autograd);
                let kind = map_key_kind_c(key_ty);
                let val_has_cow = type_contains_cow(val_ty, schema_map, enum_map);
                let mark_fn = if val_has_cow {
                    format!("mora_mark_raw_{}", ir_type_mangle(val_ty))
                } else {
                    "NULL".to_string()
                };
                let _ = writeln!(
                    out,
                    "    r{} = mora_map_new({}, sizeof({}), sizeof({}));",
                    dst.0, kind, ck, cv
                );
                for (kr, vr) in entries {
                    if val_has_cow {
                        let _ = writeln!(
                            out,
                            "    mora_mark_shared_{}(&r{});",
                            ir_type_mangle(val_ty),
                            vr.0
                        );
                    }
                    if uses_sys && matches!(val_ty, IrType::Tensor { .. }) {
                        let pfn = if uses_autograd {
                            "mora_ag_tensor_promote"
                        } else {
                            "mora_tensor_promote"
                        };
                        let _ = writeln!(
                            out,
                            "    r{} = {}(&g_mora_sys_arena, r{});",
                            vr.0, pfn, vr.0
                        );
                    }
                    let _ = writeln!(
                        out,
                        "    mora_map_set_raw(&r{}, {}, sizeof({}), sizeof({}), &r{}, &r{}, {});",
                        dst.0, kind, ck, cv, kr.0, vr.0, mark_fn
                    );
                }
            }
            IrInstr::MapLen { dst, src } => {
                let _ = writeln!(out, "    r{} = mora_map_len(r{});", dst.0, src.0);
            }
            IrInstr::MapGet {
                dst,
                map,
                key,
                key_ty,
                val_ty,
            } => {
                let cv = c_type_mode(val_ty, uses_autograd);
                let kind = map_key_kind_c(key_ty);
                let _ = writeln!(
                    out,
                    "    r{} = *(const {} *)mora_map_get_ptr(r{}, &r{}, {});",
                    dst.0, cv, map.0, key.0, kind
                );
            }
            IrInstr::MapGetOr {
                dst,
                map,
                key,
                default,
                val_ty,
                ..
            } => {
                let cv = c_type_mode(val_ty, uses_autograd);
                let _ = writeln!(
                    out,
                    "    {{ const {} *_mp = (const {} *)mora_map_find_ptr(r{}, &r{}); r{} = _mp ? *_mp : r{}; }}",
                    cv, cv, map.0, key.0, dst.0, default.0
                );
            }
            IrInstr::MapHas { dst, map, key, .. } => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_map_has_raw(r{}, &r{});",
                    dst.0, map.0, key.0
                );
            }
            IrInstr::MapSet {
                var,
                path,
                key,
                val,
                key_ty,
                val_ty,
            } => {
                let ck = c_type_mode(key_ty, uses_autograd);
                let cv = c_type_mode(val_ty, uses_autograd);
                let kind = map_key_kind_c(key_ty);
                let val_has_cow = type_contains_cow(val_ty, schema_map, enum_map);
                if val_has_cow {
                    let _ = writeln!(
                        out,
                        "    mora_mark_shared_{}(&r{});",
                        ir_type_mangle(val_ty),
                        val.0
                    );
                }
                if uses_sys && matches!(val_ty, IrType::Tensor { .. }) {
                    let pfn = if uses_autograd {
                        "mora_ag_tensor_promote"
                    } else {
                        "mora_tensor_promote"
                    };
                    let _ = writeln!(
                        out,
                        "    r{} = {}(&g_mora_sys_arena, r{});",
                        val.0, pfn, val.0
                    );
                }
                let mark_fn = if val_has_cow {
                    format!("mora_mark_raw_{}", ir_type_mangle(val_ty))
                } else {
                    "NULL".to_string()
                };
                let root_ty = local_tys.get(&var.0).cloned().unwrap_or(IrType::Void);
                let (map_ptr, _) =
                    lvalue_target_c_expr(*var, &root_ty, path, schema_map, enum_map, uses_autograd);
                let _ = writeln!(
                    out,
                    "    mora_map_set_raw((MoraMap *){}, {}, sizeof({}), sizeof({}), &r{}, &r{}, {});",
                    map_ptr, kind, ck, cv, key.0, val.0, mark_fn
                );
            }
            IrInstr::MapRemove {
                dst,
                var,
                path,
                key,
                key_ty,
                val_ty,
            } => {
                let ck = c_type_mode(key_ty, uses_autograd);
                let cv = c_type_mode(val_ty, uses_autograd);
                let kind = map_key_kind_c(key_ty);
                let mark_fn = if type_contains_cow(val_ty, schema_map, enum_map) {
                    format!("mora_mark_raw_{}", ir_type_mangle(val_ty))
                } else {
                    "NULL".to_string()
                };
                let root_ty = local_tys.get(&var.0).cloned().unwrap_or(IrType::Void);
                let (map_ptr, _) =
                    lvalue_target_c_expr(*var, &root_ty, path, schema_map, enum_map, uses_autograd);
                let _ = writeln!(
                    out,
                    "    r{} = mora_map_remove_raw((MoraMap *){}, {}, sizeof({}), sizeof({}), &r{}, {});",
                    dst.0, map_ptr, kind, ck, cv, key.0, mark_fn
                );
            }
            IrInstr::MapKeys { dst, map, key_ty } => {
                let ck = c_type_mode(key_ty, uses_autograd);
                let _ = writeln!(
                    out,
                    "    r{} = mora_map_keys(r{}, sizeof({}));",
                    dst.0, map.0, ck
                );
            }
            IrInstr::MapValues { dst, map, val_ty } => {
                let cv = c_type_mode(val_ty, uses_autograd);
                let mark_fn = if type_contains_cow(val_ty, schema_map, enum_map) {
                    format!("mora_mark_raw_{}", ir_type_mangle(val_ty))
                } else {
                    "NULL".to_string()
                };
                let _ = writeln!(
                    out,
                    "    r{} = mora_map_values(r{}, sizeof({}), {});",
                    dst.0, map.0, cv, mark_fn
                );
            }
            IrInstr::OptionSome { dst, val, inner_ty } => {
                let opt_ty = IrType::Option(Box::new(inner_ty.clone()));
                let ct = c_type_mode(&opt_ty, uses_autograd);
                if uses_sys && type_contains_cow(inner_ty, schema_map, enum_map) {
                    let _ = writeln!(
                        out,
                        "    mora_mark_shared_{}(&r{});",
                        ir_type_mangle(inner_ty),
                        val.0
                    );
                }
                if uses_sys && matches!(inner_ty, IrType::Tensor { .. }) {
                    let pfn = if uses_autograd {
                        "mora_ag_tensor_promote"
                    } else {
                        "mora_tensor_promote"
                    };
                    let _ = writeln!(
                        out,
                        "    r{} = {}(&g_mora_sys_arena, r{});",
                        val.0, pfn, val.0
                    );
                }
                let _ = writeln!(
                    out,
                    "    {{ {} _opt = {{0}}; _opt.tag = 1u; _opt.val = r{}; r{} = _opt; }}",
                    ct, val.0, dst.0
                );
            }
            IrInstr::OptionNone { dst, inner_ty } => {
                let opt_ty = IrType::Option(Box::new(inner_ty.clone()));
                let ct = c_type_mode(&opt_ty, uses_autograd);
                let _ = writeln!(
                    out,
                    "    {{ {} _opt = {{0}}; _opt.tag = 0u; r{} = _opt; }}",
                    ct, dst.0
                );
            }
            IrInstr::ResultOk {
                dst,
                val,
                ok_ty,
                err_ty,
            } => {
                let res_ty = IrType::Result(Box::new(ok_ty.clone()), Box::new(err_ty.clone()));
                let ct = c_type_mode(&res_ty, uses_autograd);
                if uses_sys && type_contains_cow(ok_ty, schema_map, enum_map) {
                    let _ = writeln!(
                        out,
                        "    mora_mark_shared_{}(&r{});",
                        ir_type_mangle(ok_ty),
                        val.0
                    );
                }
                if uses_sys && matches!(ok_ty, IrType::Tensor { .. }) {
                    let pfn = if uses_autograd {
                        "mora_ag_tensor_promote"
                    } else {
                        "mora_tensor_promote"
                    };
                    let _ = writeln!(
                        out,
                        "    r{} = {}(&g_mora_sys_arena, r{});",
                        val.0, pfn, val.0
                    );
                }
                let _ = writeln!(
                    out,
                    "    {{ {} _res = {{0}}; _res.tag = 0u; _res.u.ok = r{}; r{} = _res; }}",
                    ct, val.0, dst.0
                );
            }
            IrInstr::ResultErr {
                dst,
                val,
                ok_ty,
                err_ty,
            } => {
                let res_ty = IrType::Result(Box::new(ok_ty.clone()), Box::new(err_ty.clone()));
                let ct = c_type_mode(&res_ty, uses_autograd);
                if uses_sys && type_contains_cow(err_ty, schema_map, enum_map) {
                    let _ = writeln!(
                        out,
                        "    mora_mark_shared_{}(&r{});",
                        ir_type_mangle(err_ty),
                        val.0
                    );
                }
                if uses_sys && matches!(err_ty, IrType::Tensor { .. }) {
                    let pfn = if uses_autograd {
                        "mora_ag_tensor_promote"
                    } else {
                        "mora_tensor_promote"
                    };
                    let _ = writeln!(
                        out,
                        "    r{} = {}(&g_mora_sys_arena, r{});",
                        val.0, pfn, val.0
                    );
                }
                let _ = writeln!(
                    out,
                    "    {{ {} _res = {{0}}; _res.tag = 1u; _res.u.err = r{}; r{} = _res; }}",
                    ct, val.0, dst.0
                );
            }
            IrInstr::EnumInit {
                dst,
                enum_name,
                tag,
                fields,
            } => {
                let _ = writeln!(
                    out,
                    "    {{ MoraEnum_{} _ev = {{0}}; _ev.tag = (int64_t){}LL;",
                    enum_name, tag
                );
                for (f_idx, (reg, fty)) in fields.iter().enumerate() {
                    if uses_sys && type_contains_cow(fty, schema_map, enum_map) {
                        let _ = writeln!(
                            out,
                            "      mora_mark_shared_{}(&r{});",
                            ir_type_mangle(fty),
                            reg.0
                        );
                    }
                    if uses_sys && matches!(fty, IrType::Tensor { .. }) {
                        let pfn = if uses_autograd {
                            "mora_ag_tensor_promote"
                        } else {
                            "mora_tensor_promote"
                        };
                        let _ = writeln!(
                            out,
                            "      r{} = {}(&g_mora_sys_arena, r{});",
                            reg.0, pfn, reg.0
                        );
                    }
                    let _ = writeln!(out, "      _ev.u.v{}.f{} = r{};", tag, f_idx, reg.0);
                }
                let _ = writeln!(out, "      r{} = _ev; }}", dst.0);
            }
            IrInstr::SumTag { dst, src, .. } => {
                let _ = writeln!(out, "    r{} = (int64_t)r{}.tag;", dst.0, src.0);
            }
            IrInstr::SumField {
                dst,
                src,
                sum_ty,
                tag,
                field_idx,
                ..
            } => match sum_ty {
                IrType::Option(_) => {
                    let _ = writeln!(out, "    r{} = r{}.val;", dst.0, src.0);
                }
                IrType::Result(_, _) => {
                    if *tag == 0 {
                        let _ = writeln!(out, "    r{} = r{}.u.ok;", dst.0, src.0);
                    } else {
                        let _ = writeln!(out, "    r{} = r{}.u.err;", dst.0, src.0);
                    }
                }
                IrType::Enum(_) => {
                    let _ = writeln!(
                        out,
                        "    r{} = r{}.u.v{}.f{};",
                        dst.0, src.0, tag, field_idx
                    );
                }
                _ => {}
            },
            IrInstr::Call {
                dst,
                func: callee_name,
                args,
                ret_ty,
                ..
            } => {
                let c_name = super::c_fn_ident(callee_name);
                let mut call_args = vec!["pool".to_string(), "depth + 1".to_string()];
                for (r, aty) in args {
                    if uses_sys && type_contains_cow(aty, schema_map, enum_map) {
                        let _ = writeln!(
                            out,
                            "    mora_mark_shared_{}(&r{});",
                            ir_type_mangle(aty),
                            r.0
                        );
                    }
                    call_args.push(format!("r{}", r.0));
                }
                if *ret_ty == IrType::Void {
                    let _ = writeln!(out, "    {}({});", c_name, call_args.join(", "));
                } else {
                    let _ = writeln!(
                        out,
                        "    r{} = {}({});",
                        dst.0,
                        c_name,
                        call_args.join(", ")
                    );
                }
            }
            IrInstr::CallMutSelf {
                dst,
                func: callee_name,
                target_var,
                target_path,
                target_ty,
                args,
                ret_ty,
                ..
            } => {
                let c_name = super::c_fn_ident(callee_name);
                for (r, aty) in args {
                    if uses_sys && type_contains_cow(aty, schema_map, enum_map) {
                        let _ = writeln!(
                            out,
                            "    mora_mark_shared_{}(&r{});",
                            ir_type_mangle(aty),
                            r.0
                        );
                    }
                }
                let root_ty = local_tys
                    .get(&target_var.0)
                    .cloned()
                    .unwrap_or(IrType::Void);
                let (ptr_expr, _) = lvalue_target_c_expr(
                    *target_var,
                    &root_ty,
                    target_path,
                    schema_map,
                    enum_map,
                    uses_autograd,
                );
                let c_target_ty = c_type_mode(target_ty, uses_autograd);
                let mut call_args = vec![
                    "pool".to_string(),
                    "depth + 1".to_string(),
                    "&_mora_mut_self".to_string(),
                ];
                for (r, _) in args {
                    call_args.push(format!("r{}", r.0));
                }
                let _ = writeln!(out, "    {{");
                let _ = writeln!(
                    out,
                    "        {} _mora_mut_self = *({});",
                    c_target_ty, ptr_expr
                );
                if *ret_ty == IrType::Void {
                    let _ = writeln!(out, "        {}({});", c_name, call_args.join(", "));
                } else {
                    let _ = writeln!(
                        out,
                        "        r{} = {}({});",
                        dst.0,
                        c_name,
                        call_args.join(", ")
                    );
                }
                let _ = writeln!(out, "        *({}) = _mora_mut_self;", ptr_expr);
                let _ = writeln!(out, "    }}");
            }
            IrInstr::ExternCall {
                dst,
                func: callee_name,
                args,
                ret_ty,
            } => {
                let call_args: Vec<String> = args
                    .iter()
                    .map(|(r, ty)| {
                        if uses_autograd {
                            match ty {
                                IrType::F32 => format!("r{}.val", r.0),
                                IrType::Tensor { .. } => format!("r{}.t", r.0),
                                _ => format!("r{}", r.0),
                            }
                        } else {
                            format!("r{}", r.0)
                        }
                    })
                    .collect();
                let call_expr = format!("{}({})", callee_name, call_args.join(", "));
                match ret_ty {
                    IrType::Void => {
                        let _ = writeln!(out, "    {};", call_expr);
                    }
                    IrType::F32 if uses_autograd => {
                        let _ = writeln!(out, "    r{} = mora_ag_float({});", dst.0, call_expr);
                    }
                    IrType::Tensor { .. } if uses_autograd => {
                        let _ = writeln!(out, "    r{} = mora_ag_wrap({});", dst.0, call_expr);
                    }
                    _ => {
                        let _ = writeln!(out, "    r{} = {};", dst.0, call_expr);
                    }
                }
            }
            IrInstr::MakeClosure {
                dst,
                fn_name,
                captures,
                ..
            } => {
                let c_fn = super::c_fn_ident(fn_name);
                if captures.is_empty() {
                    let _ = writeln!(
                        out,
                        "    r{} = (MoraClosure){{ (void *){}, NULL }};",
                        dst.0, c_fn
                    );
                } else {
                    let env_name = format!("MoraEnv_{}", c_fn);
                    let _ = writeln!(
                        out,
                        "    {{ {} *_cenv = ({} *)calloc(1, sizeof({}));",
                        env_name, env_name, env_name
                    );
                    for (idx, (cr, _)) in captures.iter().enumerate() {
                        let _ = writeln!(out, "    _cenv->c{} = r{};", idx, cr.0);
                    }
                    let _ = writeln!(
                        out,
                        "    r{} = (MoraClosure){{ (void *){}, (void *)_cenv }}; }}",
                        dst.0, c_fn
                    );
                }
            }
            IrInstr::CallClosure {
                dst,
                callee,
                args,
                ret_ty,
            } => {
                let mut fn_ptr_params = vec![
                    "MoraArenaPool *".to_string(),
                    "size_t".to_string(),
                    "void *".to_string(),
                ];
                let mut call_args = vec![
                    "pool".to_string(),
                    "depth + 1".to_string(),
                    format!("r{}.env", callee.0),
                ];
                for (ar, aty) in args {
                    fn_ptr_params.push(c_type_mode(aty, uses_autograd));
                    call_args.push(format!("r{}", ar.0));
                }
                let ret_c = c_type_mode(ret_ty, uses_autograd);
                let call_expr = format!(
                    "(({} (*)({}))r{}.fn)({})",
                    ret_c,
                    fn_ptr_params.join(", "),
                    callee.0,
                    call_args.join(", ")
                );
                if *ret_ty == IrType::Void {
                    let _ = writeln!(out, "    {};", call_expr);
                } else {
                    let _ = writeln!(out, "    r{} = {};", dst.0, call_expr);
                }
            }
            IrInstr::Print { src, ty } => match ty {
                IrType::I64 => {
                    let _ = writeln!(out, "    printf(\"%lld\\n\", (long long)r{});", src.0);
                }
                IrType::F32 => {
                    let _ = writeln!(out, "    printf(\"%.7g\\n\", (double){});", f_arg(*src));
                }
                IrType::F64 => {
                    let _ = writeln!(out, "    printf(\"%.16g\\n\", r{});", src.0);
                }
                IrType::Bool => {
                    let _ = writeln!(out, "    puts(r{} ? \"true\" : \"false\");", src.0);
                }
                IrType::Str => {
                    let _ = writeln!(out, "    puts(r{});", src.0);
                }
                IrType::ShapeList => {
                    let _ = writeln!(out, "    mora_print_shape(r{});", src.0);
                }
                IrType::Tensor { .. } => {
                    let _ = writeln!(out, "    mora_print_tensor({});", t_arg(*src));
                }
                IrType::Ptr => {
                    let _ = writeln!(
                        out,
                        "    if (!r{}) puts(\"null\"); else printf(\"0x%llx\\n\", (unsigned long long)(uintptr_t)r{});",
                        src.0, src.0
                    );
                }
                IrType::List(_)
                | IrType::Map(_, _)
                | IrType::Bytes
                | IrType::Schema(_)
                | IrType::ProcResult
                | IrType::Request
                | IrType::Response
                | IrType::Option(_)
                | IrType::Result(_, _)
                | IrType::Enum(_)
                | IrType::Task(_)
                | IrType::Chan(_)
                | IrType::Mutex(_)
                | IrType::RwLock(_)
                | IrType::AtomicI64
                | IrType::AtomicBool
                | IrType::AtomicF64
                | IrType::UnixListener
                | IrType::UnixStream
                | IrType::TcpListener
                | IrType::TcpStream
                | IrType::UdpSocket
                | IrType::WsListener
                | IrType::WsConn
                | IrType::ChildProc => {
                    let m = ir_type_mangle(ty);
                    let _ = writeln!(
                        out,
                        "    {{ MoraStrBuf _sb; mora_sb_init(&_sb); mora_fmt_{}(&_sb, r{}, false); puts(mora_sb_finish(&g_mora_sys_arena, &_sb)); }}",
                        m, src.0
                    );
                }
                _ => {}
            },
            IrInstr::LoopStart { .. } | IrInstr::LoopEnd { .. } => {}
            IrInstr::Label(l) => {
                let _ = writeln!(out, "L{}:;", l.0);
            }
            IrInstr::Jump(l) => {
                let _ = writeln!(out, "    goto L{};", l.0);
            }
            IrInstr::JumpIfFalse { cond, target } => {
                let _ = writeln!(out, "    if (!r{}) goto L{};", cond.0, target.0);
            }
            IrInstr::Return(Some((r, _))) => {
                if let Some(sv) = mut_self_vid {
                    let _ = writeln!(out, "    *p_{} = v{};", sv, sv);
                }
                let _ = writeln!(out, "    return r{};", r.0);
            }
            IrInstr::Return(None) => {
                if let Some(sv) = mut_self_vid {
                    let _ = writeln!(out, "    *p_{} = v{};", sv, sv);
                }
                let _ = writeln!(out, "    return;");
            }
            IrInstr::Spawn {
                dst,
                args,
                arg_tys,
                ret_ty,
                ..
            } => {
                let ctx_name = format!("MoraSpawnCtx_{}_{}", fn_idx, instr_idx);
                let entry_name = format!("mora_spawn_entry_{}_{}", fn_idx, instr_idx);
                let _ = writeln!(
                    out,
                    "    {{ {} *_sctx = ({} *)calloc(1u, sizeof({}));",
                    ctx_name, ctx_name, ctx_name
                );
                let _ = writeln!(
                    out,
                    "      if (!_sctx) {{ fprintf(stderr, \"mora native OOM (spawn)\\n\"); exit(1); }}"
                );
                if *ret_ty != IrType::Void {
                    let _ = writeln!(out, "      _sctx->base.result_ptr = &_sctx->result;");
                } else {
                    let _ = writeln!(out, "      _sctx->base.result_ptr = NULL;");
                }
                for (ai, (ar, aty)) in args.iter().zip(arg_tys.iter()).enumerate() {
                    if uses_sys && type_contains_cow(aty, schema_map, enum_map) {
                        let _ = writeln!(
                            out,
                            "      mora_mark_shared_{}(&r{});",
                            ir_type_mangle(aty),
                            ar.0
                        );
                    }
                    if uses_sys && matches!(aty, IrType::Tensor { .. }) {
                        if uses_autograd {
                            let _ = writeln!(
                                out,
                                "      {{ MoraAgTensor _tp = r{}; _tp.t = mora_tensor_promote(&g_mora_sys_arena, _tp.t); _sctx->a{} = _tp; }}",
                                ar.0, ai
                            );
                        } else {
                            let _ = writeln!(
                                out,
                                "      _sctx->a{} = mora_tensor_promote(&g_mora_sys_arena, r{});",
                                ai, ar.0
                            );
                        }
                    } else {
                        let _ = writeln!(out, "      _sctx->a{} = r{};", ai, ar.0);
                    }
                }
                let _ = writeln!(out, "      mora_task_start(&_sctx->base, {});", entry_name);
                let _ = writeln!(out, "      r{} = &_sctx->base; }}", dst.0);
            }
            IrInstr::Join { dst, task, ret_ty } => {
                let _ = writeln!(out, "    mora_task_join(r{});", task.0);
                if *ret_ty != IrType::Void {
                    let rct = c_type_mode(ret_ty, uses_autograd);
                    let _ = writeln!(
                        out,
                        "    if (r{} && r{}->result_ptr) {{ r{} = *({} *)r{}->result_ptr; }}",
                        task.0, task.0, dst.0, rct, task.0
                    );
                }
            }
            IrInstr::ChanNew { dst, elem_ty, cap } => {
                let ct = c_type_mode(elem_ty, uses_autograd);
                let (has_cap, cap_expr) = match cap {
                    Some(cr) => ("true", format!("r{}", cr.0)),
                    None => ("false", "0LL".to_string()),
                };
                let _ = writeln!(
                    out,
                    "    r{} = mora_chan_new(sizeof({}), {}, {});",
                    dst.0, ct, has_cap, cap_expr
                );
            }
            IrInstr::ChanSend {
                dst,
                chan,
                val,
                elem_ty,
                try_only,
            } => {
                let ct = c_type_mode(elem_ty, uses_autograd);
                let _ = writeln!(out, "    {{ {} _cv = r{};", ct, val.0);
                if uses_sys && type_contains_cow(elem_ty, schema_map, enum_map) {
                    let _ = writeln!(
                        out,
                        "      mora_mark_shared_{}(&_cv);",
                        ir_type_mangle(elem_ty)
                    );
                }
                if uses_sys && matches!(elem_ty, IrType::Tensor { .. }) {
                    if uses_autograd {
                        let _ = writeln!(
                            out,
                            "      _cv.t = mora_tensor_promote(&g_mora_sys_arena, _cv.t);"
                        );
                    } else {
                        let _ = writeln!(
                            out,
                            "      _cv = mora_tensor_promote(&g_mora_sys_arena, _cv);"
                        );
                    }
                }
                let _ = writeln!(
                    out,
                    "      r{} = mora_chan_send(r{}, &_cv, {}); }}",
                    dst.0, chan.0, try_only
                );
            }
            IrInstr::ChanRecv {
                dst,
                chan,
                elem_ty,
                timeout_ms,
                try_only,
            } => {
                let opt_ct = c_type_mode(&IrType::Option(Box::new(elem_ty.clone())), uses_autograd);
                let (has_to, to_expr) = match timeout_ms {
                    Some(tr) => ("true", format!("r{}", tr.0)),
                    None => ("false", "0LL".to_string()),
                };
                let _ = writeln!(
                    out,
                    "    {{ {} _opt = {{0}}; if (mora_chan_recv(r{}, &_opt.val, {}, {}, {})) {{ _opt.tag = 1u; }} else {{ _opt.tag = 0u; }} r{} = _opt; }}",
                    opt_ct, chan.0, has_to, to_expr, try_only, dst.0
                );
            }
            IrInstr::ChanClose { chan } => {
                let _ = writeln!(out, "    mora_chan_close(r{});", chan.0);
            }
            IrInstr::ChanIsClosed { dst, chan } => {
                let _ = writeln!(out, "    r{} = mora_chan_is_closed(r{});", dst.0, chan.0);
            }
            IrInstr::ChanLen { dst, chan } => {
                let _ = writeln!(out, "    r{} = mora_chan_len(r{});", dst.0, chan.0);
            }
            IrInstr::MutexNew { dst, init, elem_ty } => {
                let ct = c_type_mode(elem_ty, uses_autograd);
                let _ = writeln!(out, "    {{ {} _mv = r{};", ct, init.0);
                if uses_sys && type_contains_cow(elem_ty, schema_map, enum_map) {
                    let _ = writeln!(
                        out,
                        "      mora_mark_shared_{}(&_mv);",
                        ir_type_mangle(elem_ty)
                    );
                }
                if uses_sys && matches!(elem_ty, IrType::Tensor { .. }) {
                    if uses_autograd {
                        let _ = writeln!(
                            out,
                            "      _mv.t = mora_tensor_promote(&g_mora_sys_arena, _mv.t);"
                        );
                    } else {
                        let _ = writeln!(
                            out,
                            "      _mv = mora_tensor_promote(&g_mora_sys_arena, _mv);"
                        );
                    }
                }
                let _ = writeln!(
                    out,
                    "      r{} = mora_mutex_new(sizeof({}), &_mv); }}",
                    dst.0, ct
                );
            }
            IrInstr::MutexOp {
                dst,
                mutex,
                op,
                arg,
                elem_ty,
            } => {
                let ct = c_type_mode(elem_ty, uses_autograd);
                let z = c_zero_init_mode(elem_ty, uses_autograd);
                match op {
                    crate::ir::MutexOpKind::Get => {
                        let _ = writeln!(
                            out,
                            "    {{ {} _mv = {}; mora_mutex_get(r{}, &_mv); r{} = _mv; }}",
                            ct, z, mutex.0, dst.0
                        );
                    }
                    crate::ir::MutexOpKind::Set => {
                        let ar = arg.expect("MutexOp Set requires arg");
                        let _ = writeln!(out, "    {{ {} _mv = r{};", ct, ar.0);
                        if uses_sys && type_contains_cow(elem_ty, schema_map, enum_map) {
                            let _ = writeln!(
                                out,
                                "      mora_mark_shared_{}(&_mv);",
                                ir_type_mangle(elem_ty)
                            );
                        }
                        if uses_sys && matches!(elem_ty, IrType::Tensor { .. }) {
                            if uses_autograd {
                                let _ = writeln!(
                                    out,
                                    "      _mv.t = mora_tensor_promote(&g_mora_sys_arena, _mv.t);"
                                );
                            } else {
                                let _ = writeln!(
                                    out,
                                    "      _mv = mora_tensor_promote(&g_mora_sys_arena, _mv);"
                                );
                            }
                        }
                        let _ = writeln!(out, "      mora_mutex_set(r{}, &_mv); }}", mutex.0);
                    }
                    crate::ir::MutexOpKind::Swap => {
                        let ar = arg.expect("MutexOp Swap requires arg");
                        let _ = writeln!(out, "    {{ {} _in = r{};", ct, ar.0);
                        if uses_sys && type_contains_cow(elem_ty, schema_map, enum_map) {
                            let _ = writeln!(
                                out,
                                "      mora_mark_shared_{}(&_in);",
                                ir_type_mangle(elem_ty)
                            );
                        }
                        if uses_sys && matches!(elem_ty, IrType::Tensor { .. }) {
                            if uses_autograd {
                                let _ = writeln!(
                                    out,
                                    "      _in.t = mora_tensor_promote(&g_mora_sys_arena, _in.t);"
                                );
                            } else {
                                let _ = writeln!(
                                    out,
                                    "      _in = mora_tensor_promote(&g_mora_sys_arena, _in);"
                                );
                            }
                        }
                        let _ = writeln!(
                            out,
                            "      {} _prev = {}; mora_mutex_swap(r{}, &_in, &_prev); r{} = _prev; }}",
                            ct, z, mutex.0, dst.0
                        );
                    }
                    crate::ir::MutexOpKind::Lock => {
                        let _ = writeln!(out, "    mora_mutex_lock(r{});", mutex.0);
                    }
                    crate::ir::MutexOpKind::Unlock => {
                        let _ = writeln!(out, "    mora_mutex_unlock(r{});", mutex.0);
                    }
                    crate::ir::MutexOpKind::TryLock => {
                        let _ =
                            writeln!(out, "    r{} = mora_mutex_try_lock(r{});", dst.0, mutex.0);
                    }
                }
            }
            IrInstr::RwLockNew { dst, init, elem_ty } => {
                let ct = c_type_mode(elem_ty, uses_autograd);
                let _ = writeln!(out, "    {{ {} _mv = r{};", ct, init.0);
                if uses_sys && type_contains_cow(elem_ty, schema_map, enum_map) {
                    let _ = writeln!(
                        out,
                        "      mora_mark_shared_{}(&_mv);",
                        ir_type_mangle(elem_ty)
                    );
                }
                if uses_sys && matches!(elem_ty, IrType::Tensor { .. }) {
                    if uses_autograd {
                        let _ = writeln!(
                            out,
                            "      _mv.t = mora_tensor_promote(&g_mora_sys_arena, _mv.t);"
                        );
                    } else {
                        let _ = writeln!(
                            out,
                            "      _mv = mora_tensor_promote(&g_mora_sys_arena, _mv);"
                        );
                    }
                }
                let _ = writeln!(
                    out,
                    "      r{} = mora_rwlock_new(sizeof({}), &_mv); }}",
                    dst.0, ct
                );
            }
            IrInstr::RwLockOp {
                dst,
                rwlock,
                op,
                arg,
                elem_ty,
            } => {
                let ct = c_type_mode(elem_ty, uses_autograd);
                let z = c_zero_init_mode(elem_ty, uses_autograd);
                match op {
                    crate::ir::RwLockOpKind::Get => {
                        let _ = writeln!(
                            out,
                            "    {{ {} _mv = {}; mora_rwlock_get(r{}, &_mv); r{} = _mv; }}",
                            ct, z, rwlock.0, dst.0
                        );
                    }
                    crate::ir::RwLockOpKind::Set => {
                        let ar = arg.expect("RwLockOp Set requires arg");
                        let _ = writeln!(out, "    {{ {} _mv = r{};", ct, ar.0);
                        if uses_sys && type_contains_cow(elem_ty, schema_map, enum_map) {
                            let _ = writeln!(
                                out,
                                "      mora_mark_shared_{}(&_mv);",
                                ir_type_mangle(elem_ty)
                            );
                        }
                        if uses_sys && matches!(elem_ty, IrType::Tensor { .. }) {
                            if uses_autograd {
                                let _ = writeln!(
                                    out,
                                    "      _mv.t = mora_tensor_promote(&g_mora_sys_arena, _mv.t);"
                                );
                            } else {
                                let _ = writeln!(
                                    out,
                                    "      _mv = mora_tensor_promote(&g_mora_sys_arena, _mv);"
                                );
                            }
                        }
                        let _ = writeln!(out, "      mora_rwlock_set(r{}, &_mv); }}", rwlock.0);
                    }
                    crate::ir::RwLockOpKind::Swap => {
                        let ar = arg.expect("RwLockOp Swap requires arg");
                        let _ = writeln!(out, "    {{ {} _in = r{};", ct, ar.0);
                        if uses_sys && type_contains_cow(elem_ty, schema_map, enum_map) {
                            let _ = writeln!(
                                out,
                                "      mora_mark_shared_{}(&_in);",
                                ir_type_mangle(elem_ty)
                            );
                        }
                        if uses_sys && matches!(elem_ty, IrType::Tensor { .. }) {
                            if uses_autograd {
                                let _ = writeln!(
                                    out,
                                    "      _in.t = mora_tensor_promote(&g_mora_sys_arena, _in.t);"
                                );
                            } else {
                                let _ = writeln!(
                                    out,
                                    "      _in = mora_tensor_promote(&g_mora_sys_arena, _in);"
                                );
                            }
                        }
                        let _ = writeln!(
                            out,
                            "      {} _prev = {}; mora_rwlock_swap(r{}, &_in, &_prev); r{} = _prev; }}",
                            ct, z, rwlock.0, dst.0
                        );
                    }
                    crate::ir::RwLockOpKind::ReadLock => {
                        let _ = writeln!(out, "    mora_rwlock_read_lock(r{});", rwlock.0);
                    }
                    crate::ir::RwLockOpKind::ReadUnlock => {
                        let _ = writeln!(out, "    mora_rwlock_read_unlock(r{});", rwlock.0);
                    }
                    crate::ir::RwLockOpKind::WriteLock => {
                        let _ = writeln!(out, "    mora_rwlock_write_lock(r{});", rwlock.0);
                    }
                    crate::ir::RwLockOpKind::WriteUnlock => {
                        let _ = writeln!(out, "    mora_rwlock_write_unlock(r{});", rwlock.0);
                    }
                    crate::ir::RwLockOpKind::WriteTryLock => {
                        let _ = writeln!(
                            out,
                            "    r{} = mora_rwlock_try_write_lock(r{});",
                            dst.0, rwlock.0
                        );
                    }
                    crate::ir::RwLockOpKind::ReadTryLock => {
                        let _ = writeln!(
                            out,
                            "    r{} = mora_rwlock_try_read_lock(r{});",
                            dst.0, rwlock.0
                        );
                    }
                }
            }
            IrInstr::AtomicNew { dst, init, kind } => {
                let m = match kind {
                    crate::ir::AtomicKind::I64 => "mora_atomic_i64_new",
                    crate::ir::AtomicKind::Bool => "mora_atomic_bool_new",
                    crate::ir::AtomicKind::F64 => "mora_atomic_f64_new",
                };
                let _ = writeln!(out, "    r{} = {}(r{});", dst.0, m, init.0);
            }
            IrInstr::AtomicOp {
                dst,
                atomic,
                op,
                arg,
                arg2,
                kind,
            } => {
                let (load_m, store_m, swap_m, cas_m, add_m, sub_m, and_m, or_m, xor_m) = match kind
                {
                    crate::ir::AtomicKind::I64 => (
                        "mora_atomic_i64_load",
                        "mora_atomic_i64_store",
                        "mora_atomic_i64_swap",
                        "mora_atomic_i64_compare_exchange",
                        "mora_atomic_i64_fetch_add",
                        "mora_atomic_i64_fetch_sub",
                        "mora_atomic_i64_fetch_and",
                        "mora_atomic_i64_fetch_or",
                        "mora_atomic_i64_fetch_xor",
                    ),
                    crate::ir::AtomicKind::Bool => (
                        "mora_atomic_bool_load",
                        "mora_atomic_bool_store",
                        "mora_atomic_bool_swap",
                        "mora_atomic_bool_compare_exchange",
                        "",
                        "",
                        "",
                        "",
                        "",
                    ),
                    crate::ir::AtomicKind::F64 => (
                        "mora_atomic_f64_load",
                        "mora_atomic_f64_store",
                        "mora_atomic_f64_swap",
                        "mora_atomic_f64_compare_exchange",
                        "",
                        "",
                        "",
                        "",
                        "",
                    ),
                };
                match op {
                    crate::ir::AtomicOpKind::Load => {
                        let _ = writeln!(out, "    r{} = {}(r{});", dst.0, load_m, atomic.0);
                    }
                    crate::ir::AtomicOpKind::Store => {
                        let ar = arg.expect("AtomicOp Store requires arg");
                        let _ = writeln!(out, "    {}(r{}, r{});", store_m, atomic.0, ar.0);
                    }
                    crate::ir::AtomicOpKind::Swap => {
                        let ar = arg.expect("AtomicOp Swap requires arg");
                        let _ = writeln!(
                            out,
                            "    r{} = {}(r{}, r{});",
                            dst.0, swap_m, atomic.0, ar.0
                        );
                    }
                    crate::ir::AtomicOpKind::CompareExchange => {
                        let a1 = arg.expect("AtomicOp CAS requires arg");
                        let a2 = arg2.expect("AtomicOp CAS requires arg2");
                        let _ = writeln!(
                            out,
                            "    r{} = {}(r{}, r{}, r{});",
                            dst.0, cas_m, atomic.0, a1.0, a2.0
                        );
                    }
                    crate::ir::AtomicOpKind::FetchAdd => {
                        let ar = arg.expect("AtomicOp FetchAdd requires arg");
                        let _ =
                            writeln!(out, "    r{} = {}(r{}, r{});", dst.0, add_m, atomic.0, ar.0);
                    }
                    crate::ir::AtomicOpKind::FetchSub => {
                        let ar = arg.expect("AtomicOp FetchSub requires arg");
                        let _ =
                            writeln!(out, "    r{} = {}(r{}, r{});", dst.0, sub_m, atomic.0, ar.0);
                    }
                    crate::ir::AtomicOpKind::FetchAnd => {
                        let ar = arg.expect("AtomicOp FetchAnd requires arg");
                        let _ =
                            writeln!(out, "    r{} = {}(r{}, r{});", dst.0, and_m, atomic.0, ar.0);
                    }
                    crate::ir::AtomicOpKind::FetchOr => {
                        let ar = arg.expect("AtomicOp FetchOr requires arg");
                        let _ =
                            writeln!(out, "    r{} = {}(r{}, r{});", dst.0, or_m, atomic.0, ar.0);
                    }
                    crate::ir::AtomicOpKind::FetchXor => {
                        let ar = arg.expect("AtomicOp FetchXor requires arg");
                        let _ =
                            writeln!(out, "    r{} = {}(r{}, r{});", dst.0, xor_m, atomic.0, ar.0);
                    }
                }
            }
            IrInstr::SelectWait { winner_dst, arms } => {
                let n = arms.len();
                let _ = writeln!(out, "    {{ MoraSelectCase _sc[{}];", n);
                for (i, arm) in arms.iter().enumerate() {
                    match arm {
                        crate::ir::IrSelectArm::ChanRecv { chan, out_dst, .. } => {
                            let _ = writeln!(
                                out,
                                "      memset(&r{}, 0, sizeof(r{})); _sc[{}].kind = MORA_SEL_CHAN_RECV; _sc[{}].handle = r{}; _sc[{}].timeout_ms = 0LL; _sc[{}].tag_out = &r{}.tag; _sc[{}].val_out = &r{}.val;",
                                out_dst.0, out_dst.0, i, i, chan.0, i, i, out_dst.0, i, out_dst.0
                            );
                        }
                        crate::ir::IrSelectArm::UnixAccept { listener, out_dst } => {
                            let _ = writeln!(
                                out,
                                "      memset(&r{}, 0, sizeof(r{})); _sc[{}].kind = MORA_SEL_UNIX_ACCEPT; _sc[{}].handle = r{}; _sc[{}].timeout_ms = 0LL; _sc[{}].tag_out = &r{}.tag; _sc[{}].val_out = &r{}.val;",
                                out_dst.0, out_dst.0, i, i, listener.0, i, i, out_dst.0, i, out_dst.0
                            );
                        }
                        crate::ir::IrSelectArm::UnixReadLine { stream, out_dst } => {
                            let _ = writeln!(
                                out,
                                "      memset(&r{}, 0, sizeof(r{})); _sc[{}].kind = MORA_SEL_UNIX_READ_LINE; _sc[{}].handle = r{}; _sc[{}].timeout_ms = 0LL; _sc[{}].tag_out = &r{}.tag; _sc[{}].val_out = &r{}.val;",
                                out_dst.0, out_dst.0, i, i, stream.0, i, i, out_dst.0, i, out_dst.0
                            );
                        }
                        crate::ir::IrSelectArm::TcpAccept { listener, out_dst } => {
                            let _ = writeln!(
                                out,
                                "      memset(&r{}, 0, sizeof(r{})); _sc[{}].kind = MORA_SEL_TCP_ACCEPT; _sc[{}].handle = r{}; _sc[{}].timeout_ms = 0LL; _sc[{}].tag_out = &r{}.tag; _sc[{}].val_out = &r{}.val;",
                                out_dst.0, out_dst.0, i, i, listener.0, i, i, out_dst.0, i, out_dst.0
                            );
                        }
                        crate::ir::IrSelectArm::TcpReadLine { stream, out_dst } => {
                            let _ = writeln!(
                                out,
                                "      memset(&r{}, 0, sizeof(r{})); _sc[{}].kind = MORA_SEL_TCP_READ_LINE; _sc[{}].handle = r{}; _sc[{}].timeout_ms = 0LL; _sc[{}].tag_out = &r{}.tag; _sc[{}].val_out = &r{}.val;",
                                out_dst.0, out_dst.0, i, i, stream.0, i, i, out_dst.0, i, out_dst.0
                            );
                        }
                        crate::ir::IrSelectArm::WsAccept { listener, out_dst } => {
                            let _ = writeln!(
                                out,
                                "      memset(&r{}, 0, sizeof(r{})); _sc[{}].kind = MORA_SEL_WS_ACCEPT; _sc[{}].handle = r{}; _sc[{}].timeout_ms = 0LL; _sc[{}].tag_out = &r{}.tag; _sc[{}].val_out = &r{}.val;",
                                out_dst.0, out_dst.0, i, i, listener.0, i, i, out_dst.0, i, out_dst.0
                            );
                        }
                        crate::ir::IrSelectArm::WsRecv { conn, out_dst } => {
                            let _ = writeln!(
                                out,
                                "      memset(&r{}, 0, sizeof(r{})); _sc[{}].kind = MORA_SEL_WS_RECV; _sc[{}].handle = r{}; _sc[{}].timeout_ms = 0LL; _sc[{}].tag_out = &r{}.tag; _sc[{}].val_out = &r{}.val;",
                                out_dst.0, out_dst.0, i, i, conn.0, i, i, out_dst.0, i, out_dst.0
                            );
                        }
                        crate::ir::IrSelectArm::ChildReadLine {
                            proc,
                            is_stderr,
                            out_dst,
                        } => {
                            let kind = if *is_stderr {
                                "MORA_SEL_CHILD_READ_STDERR"
                            } else {
                                "MORA_SEL_CHILD_READ_STDOUT"
                            };
                            let _ = writeln!(
                                out,
                                "      memset(&r{}, 0, sizeof(r{})); _sc[{}].kind = {}; _sc[{}].handle = r{}; _sc[{}].timeout_ms = 0LL; _sc[{}].tag_out = &r{}.tag; _sc[{}].val_out = &r{}.val;",
                                out_dst.0, out_dst.0, i, kind, i, proc.0, i, i, out_dst.0, i, out_dst.0
                            );
                        }
                        crate::ir::IrSelectArm::Timeout { ms } => {
                            let _ = writeln!(
                                out,
                                "      _sc[{}].kind = MORA_SEL_TIMEOUT; _sc[{}].handle = NULL; _sc[{}].timeout_ms = r{}; _sc[{}].tag_out = NULL; _sc[{}].val_out = NULL;",
                                i, i, i, ms.0, i, i
                            );
                        }
                        crate::ir::IrSelectArm::Default => {
                            let _ = writeln!(
                                out,
                                "      _sc[{}].kind = MORA_SEL_DEFAULT; _sc[{}].handle = NULL; _sc[{}].timeout_ms = 0LL; _sc[{}].tag_out = NULL; _sc[{}].val_out = NULL;",
                                i, i, i, i, i
                            );
                        }
                    }
                }
                let _ = writeln!(
                    out,
                    "      r{} = mora_select_wait(_sc, {}u); }}",
                    winner_dst.0, n
                );
            }
            IrInstr::UnixListen { dst, path, mode } => {
                let (has_m, m_expr) = match mode {
                    Some(mr) => ("true", format!("r{}", mr.0)),
                    None => ("false", "0LL".to_string()),
                };
                let _ = writeln!(
                    out,
                    "    r{} = mora_unix_listen(r{}, {}, {});",
                    dst.0, path.0, has_m, m_expr
                );
            }
            IrInstr::UnixConnect { dst, path } => {
                let _ = writeln!(out, "    r{} = mora_unix_connect(r{});", dst.0, path.0);
            }
            IrInstr::NetOp {
                dst,
                op,
                args,
                out_ty,
                ..
            } => {
                use crate::ir::NetOpKind;
                match op {
                    NetOpKind::TcpListen => {
                        let _ =
                            writeln!(out, "    r{} = mora_net_tcp_listen(r{});", dst.0, args[0].0);
                    }
                    NetOpKind::TcpConnect => {
                        let _ = writeln!(
                            out,
                            "    r{} = mora_net_tcp_connect(r{});",
                            dst.0, args[0].0
                        );
                    }
                    NetOpKind::TcpTlsUpgrade => {
                        let res_ct = c_type_mode(out_ty, uses_autograd);
                        let _ = writeln!(
                            out,
                            "    {{ {} _res = {{0}}; const char *_e = mora_net_tcp_tls_upgrade(r{}, r{}, r{}); if (_e) {{ _res.tag = 1u; _res.u.err = _e; }} else {{ _res.tag = 0u; _res.u.ok = true; }} r{} = _res; }}",
                            res_ct, args[0].0, args[1].0, args[2].0, dst.0
                        );
                    }
                    NetOpKind::TcpConnectTimeout => {
                        let opt_ct = c_type_mode(out_ty, uses_autograd);
                        let _ = writeln!(
                            out,
                            "    {{ {} _opt = {{0}}; MoraTcpStream *_ts = mora_net_tcp_connect_timeout(r{}, r{}); if (_ts) {{ _opt.tag = 1u; _opt.val = _ts; }} r{} = _opt; }}",
                            opt_ct, args[0].0, args[1].0, dst.0
                        );
                    }
                    NetOpKind::UdpBind => {
                        let _ =
                            writeln!(out, "    r{} = mora_net_udp_bind(r{});", dst.0, args[0].0);
                    }
                    NetOpKind::TcpAccept => {
                        let opt_ct = c_type_mode(out_ty, uses_autograd);
                        let _ = writeln!(
                            out,
                            "    {{ {} _opt = {{0}}; bool _ok = false; MoraTcpStream *_ts = mora_net_tcp_accept_raw(r{}, r{}, &_ok); if (_ok) {{ _opt.tag = 1u; _opt.val = _ts; }} r{} = _opt; }}",
                            opt_ct, args[0].0, args[1].0, dst.0
                        );
                    }
                    NetOpKind::TcpCloseListener => {
                        let _ = writeln!(out, "    mora_net_tcp_close_listener(r{});", args[0].0);
                    }
                    NetOpKind::TcpListenerLocalAddr => {
                        let _ = writeln!(
                            out,
                            "    r{} = mora_net_tcp_listener_local_addr(&g_mora_sys_arena, r{});",
                            dst.0, args[0].0
                        );
                    }
                    NetOpKind::TcpRead => {
                        let opt_ct = c_type_mode(out_ty, uses_autograd);
                        let _ = writeln!(
                            out,
                            "    {{ {} _opt = {{0}}; bool _ok = false; MoraBytes _b = mora_net_tcp_read_raw(r{}, r{}, &_ok); if (_ok) {{ _opt.tag = 1u; _opt.val = _b; }} r{} = _opt; }}",
                            opt_ct, args[0].0, args[1].0, dst.0
                        );
                    }
                    NetOpKind::TcpReadExact => {
                        let opt_ct = c_type_mode(out_ty, uses_autograd);
                        let _ = writeln!(
                            out,
                            "    {{ {} _opt = {{0}}; bool _ok = false; MoraBytes _b = mora_net_tcp_read_exact_raw(r{}, r{}, &_ok); if (_ok) {{ _opt.tag = 1u; _opt.val = _b; }} r{} = _opt; }}",
                            opt_ct, args[0].0, args[1].0, dst.0
                        );
                    }
                    NetOpKind::TcpReadLine => {
                        let opt_ct = c_type_mode(out_ty, uses_autograd);
                        let _ = writeln!(
                            out,
                            "    {{ {} _opt = {{0}}; bool _ok = false; const char *_ln = mora_net_tcp_read_line_raw(r{}, r{}, &_ok); if (_ok) {{ _opt.tag = 1u; _opt.val = _ln; }} r{} = _opt; }}",
                            opt_ct, args[0].0, args[1].0, dst.0
                        );
                    }
                    NetOpKind::TcpWriteStr => {
                        let _ = writeln!(
                            out,
                            "    r{} = mora_net_tcp_write_str(r{}, r{});",
                            dst.0, args[0].0, args[1].0
                        );
                    }
                    NetOpKind::TcpWriteBytes => {
                        let _ = writeln!(
                            out,
                            "    r{} = mora_net_tcp_write_bytes(r{}, r{});",
                            dst.0, args[0].0, args[1].0
                        );
                    }
                    NetOpKind::TcpStreamLocalAddr => {
                        let _ = writeln!(
                            out,
                            "    r{} = mora_net_tcp_stream_local_addr(&g_mora_sys_arena, r{});",
                            dst.0, args[0].0
                        );
                    }
                    NetOpKind::TcpStreamPeerAddr => {
                        let _ = writeln!(
                            out,
                            "    r{} = mora_net_tcp_stream_peer_addr(&g_mora_sys_arena, r{});",
                            dst.0, args[0].0
                        );
                    }
                    NetOpKind::TcpCloseStream => {
                        let _ = writeln!(out, "    mora_net_tcp_close_stream(r{});", args[0].0);
                    }
                    NetOpKind::UdpSendTo => {
                        let _ = writeln!(
                            out,
                            "    r{} = mora_net_udp_send_to(r{}, r{}, r{});",
                            dst.0, args[0].0, args[1].0, args[2].0
                        );
                    }
                    NetOpKind::UdpRecv => {
                        let opt_ct = c_type_mode(out_ty, uses_autograd);
                        let _ = writeln!(
                            out,
                            "    {{ {} _opt = {{0}}; bool _ok = false; MoraBytes _b = mora_net_udp_recv_raw(r{}, r{}, &_ok); if (_ok) {{ _opt.tag = 1u; _opt.val = _b; }} r{} = _opt; }}",
                            opt_ct, args[0].0, args[1].0, dst.0
                        );
                    }
                    NetOpKind::UdpLastPeer => {
                        let _ = writeln!(
                            out,
                            "    r{} = mora_net_udp_last_peer(&g_mora_sys_arena, r{});",
                            dst.0, args[0].0
                        );
                    }
                    NetOpKind::UdpLocalAddr => {
                        let _ = writeln!(
                            out,
                            "    r{} = mora_net_udp_local_addr(&g_mora_sys_arena, r{});",
                            dst.0, args[0].0
                        );
                    }
                    NetOpKind::UdpClose => {
                        let _ = writeln!(out, "    mora_net_udp_close(r{});", args[0].0);
                    }
                    NetOpKind::WsListen => {
                        let _ = writeln!(out, "    r{} = mora_ws_listen(r{});", dst.0, args[0].0);
                    }
                    NetOpKind::WsConnect => {
                        let _ = writeln!(
                            out,
                            "    r{} = mora_ws_connect(r{}, r{});",
                            dst.0, args[0].0, args[1].0
                        );
                    }
                    NetOpKind::WsAccept => {
                        let opt_ct = c_type_mode(out_ty, uses_autograd);
                        let _ = writeln!(
                            out,
                            "    {{ {} _opt = {{0}}; bool _ok = false; MoraWsConn *_wc = mora_ws_accept_raw(r{}, r{}, &_ok); if (_ok) {{ _opt.tag = 1u; _opt.val = _wc; }} r{} = _opt; }}",
                            opt_ct, args[0].0, args[1].0, dst.0
                        );
                    }
                    NetOpKind::WsCloseListener => {
                        let _ = writeln!(out, "    mora_ws_close_listener(r{});", args[0].0);
                    }
                    NetOpKind::WsListenerLocalAddr => {
                        let _ = writeln!(
                            out,
                            "    r{} = mora_ws_listener_local_addr(&g_mora_sys_arena, r{});",
                            dst.0, args[0].0
                        );
                    }
                    NetOpKind::WsSendText => {
                        let _ = writeln!(
                            out,
                            "    mora_ws_send_text(r{}, r{});",
                            args[0].0, args[1].0
                        );
                    }
                    NetOpKind::WsSendBytes => {
                        let _ = writeln!(
                            out,
                            "    mora_ws_send_bytes(r{}, r{});",
                            args[0].0, args[1].0
                        );
                    }
                    NetOpKind::WsRecv => {
                        let opt_ct = c_type_mode(out_ty, uses_autograd);
                        let _ = writeln!(
                            out,
                            "    {{ {} _opt = {{0}}; bool _ok = false; MoraBytes _b = mora_ws_recv_raw(r{}, r{}, &_ok); if (_ok) {{ _opt.tag = 1u; _opt.val = _b; }} r{} = _opt; }}",
                            opt_ct, args[0].0, args[1].0, dst.0
                        );
                    }
                    NetOpKind::WsRecvText => {
                        let opt_ct = c_type_mode(out_ty, uses_autograd);
                        let _ = writeln!(
                            out,
                            "    {{ {} _opt = {{0}}; bool _ok = false; const char *_s = mora_ws_recv_text_raw(&g_mora_sys_arena, r{}, r{}, &_ok); if (_ok) {{ _opt.tag = 1u; _opt.val = _s; }} r{} = _opt; }}",
                            opt_ct, args[0].0, args[1].0, dst.0
                        );
                    }
                    NetOpKind::WsPing => {
                        let _ = writeln!(out, "    mora_ws_ping(r{}, r{});", args[0].0, args[1].0);
                    }
                    NetOpKind::WsCloseConn => {
                        let _ = writeln!(out, "    mora_ws_close_conn(r{});", args[0].0);
                    }
                }
            }
            IrInstr::UnixOp {
                dst,
                target,
                op,
                arg,
                out_ty,
                ..
            } => match op {
                crate::ir::UnixOpKind::Accept => {
                    let opt_ct = c_type_mode(out_ty, uses_autograd);
                    let (has_to, to_expr) = match arg {
                        Some(ar) => ("true", format!("r{}", ar.0)),
                        None => ("false", "0LL".to_string()),
                    };
                    let _ = writeln!(
                        out,
                        "    {{ {} _opt = {{0}}; MoraUnixStream *_us = NULL; if (mora_unix_accept(r{}, {}, {}, &_us)) {{ _opt.tag = 1u; _opt.val = _us; }} r{} = _opt; }}",
                        opt_ct, target.0, has_to, to_expr, dst.0
                    );
                }
                crate::ir::UnixOpKind::CloseListener => {
                    let _ = writeln!(out, "    mora_unix_listener_close(r{});", target.0);
                }
                crate::ir::UnixOpKind::PathListener => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_unix_listener_path(r{});",
                        dst.0, target.0
                    );
                }
                crate::ir::UnixOpKind::ReadLine => {
                    let opt_ct = c_type_mode(out_ty, uses_autograd);
                    let (has_to, to_expr) = match arg {
                        Some(ar) => ("true", format!("r{}", ar.0)),
                        None => ("false", "0LL".to_string()),
                    };
                    let _ = writeln!(
                        out,
                        "    {{ {} _opt = {{0}}; const char *_ln = \"\"; if (mora_unix_read_line(r{}, {}, {}, &_ln)) {{ _opt.tag = 1u; _opt.val = _ln; }} r{} = _opt; }}",
                        opt_ct, target.0, has_to, to_expr, dst.0
                    );
                }
                crate::ir::UnixOpKind::Write | crate::ir::UnixOpKind::WriteLine => {
                    let ar = arg.expect("UnixOp Write requires arg");
                    let append_nl = *op == crate::ir::UnixOpKind::WriteLine;
                    let _ = writeln!(
                        out,
                        "    mora_unix_write(r{}, r{}, {});",
                        target.0, ar.0, append_nl
                    );
                }
                crate::ir::UnixOpKind::CloseStream => {
                    let _ = writeln!(out, "    mora_unix_stream_close(r{});", target.0);
                }
                crate::ir::UnixOpKind::PathStream => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_unix_stream_path(r{});",
                        dst.0, target.0
                    );
                }
            },
            IrInstr::HttpClientRequest {
                dst,
                method,
                url,
                headers,
                body,
                timeout_ms,
                return_response,
                auto_json_ct,
                ..
            } => {
                let (b_expr, has_b) = match body {
                    Some(br) => (format!("r{}", br.0), "true"),
                    None => ("\"\"".to_string(), "false"),
                };
                if *return_response {
                    let (h_expr, has_h) = match headers {
                        Some(hr) => (format!("r{}", hr.0), "true"),
                        None => ("(MoraMap){NULL}".to_string(), "false"),
                    };
                    let (to_expr, has_to) = match timeout_ms {
                        Some(tr) => (format!("r{}", tr.0), "true"),
                        None => ("0LL".to_string(), "false"),
                    };
                    let _ = writeln!(
                        out,
                        "    r{} = mora_http_client_request(&g_mora_sys_arena, r{}, r{}, {}, {}, {}, {}, {}, {}, {});",
                        dst.0, method.0, url.0, h_expr, has_h, b_expr, has_b, has_to, to_expr, auto_json_ct
                    );
                } else {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_http_client_text(&g_mora_sys_arena, r{}, r{}, {}, {}, {});",
                        dst.0, method.0, url.0, b_expr, has_b, auto_json_ct
                    );
                }
            }
            IrInstr::BytesSet {
                var,
                    path,
                idx,
                val,
            } => {
                let root_ty = local_tys.get(&var.0).cloned().unwrap_or(IrType::Void);
                let (ptr_expr, _) =
                    lvalue_target_c_expr(*var, &root_ty, path, schema_map, enum_map, uses_autograd);
                let _ = writeln!(
                    out,
                    "    mora_bytes_set((MoraBytes *){}, r{}, r{});",
                    ptr_expr, idx.0, val.0
                );
            }
            IrInstr::BytesMutOp { var, path, op, arg } => {
                let root_ty = local_tys.get(&var.0).cloned().unwrap_or(IrType::Void);
                let (ptr_expr, _) =
                    lvalue_target_c_expr(*var, &root_ty, path, schema_map, enum_map, uses_autograd);
                match op {
                    crate::ir::BytesMutOpKind::Push => {
                        let ar = arg.expect("BytesMutOp::Push requires arg");
                        let _ = writeln!(
                            out,
                            "    mora_bytes_push((MoraBytes *){}, r{});",
                            ptr_expr, ar.0
                        );
                    }
                    crate::ir::BytesMutOpKind::Append => {
                        let ar = arg.expect("BytesMutOp::Append requires arg");
                        let _ = writeln!(
                            out,
                            "    mora_bytes_append((MoraBytes *){}, r{});",
                            ptr_expr, ar.0
                        );
                    }
                    crate::ir::BytesMutOpKind::Clear => {
                        let _ = writeln!(out, "    mora_bytes_clear((MoraBytes *){});", ptr_expr);
                    }
                }
            }
            _ => {}
        }
    }

    if !matches!(func.instrs.last(), Some(IrInstr::Return(_))) {
        if let Some(sv) = mut_self_vid {
            let _ = writeln!(out, "    *p_{} = v{};", sv, sv);
        }
        if func.ret_ty != IrType::Void {
            let _ = writeln!(
                out,
                "    {{ {} _mora_fallback_ret = {}; return _mora_fallback_ret; }}",
                c_type_mode(&func.ret_ty, uses_autograd),
                c_zero_init_mode(&func.ret_ty, uses_autograd)
            );
        }
    }

    let _ = writeln!(out, "}}\n");
}
