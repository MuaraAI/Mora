// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use crate::ast::{BinaryOp, UnaryOp};
use crate::gpu::GpuTarget;
use crate::ir::{ArenaRegion, FsOpKind, IrEnum, IrFn, IrInstr, IrSchema, IrType, StrOpKind};

use super::sys_types::{
    c_type_mode, c_zero_init_mode, collect_reg_types, escape_c_str, ir_type_mangle,
    lvalue_target_c_expr, map_key_kind_c, type_contains_cow,
};

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_fn(
    out: &mut String,
    func: &IrFn,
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
            let deref = if mut_self_vid == Some(var.id.0) { "*" } else { "" };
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

    let arena_expr = |region: ArenaRegion| -> &'static str {
        match region {
            ArenaRegion::Frame => "mora_pool_get(pool, depth)",
            ArenaRegion::Caller => "mora_pool_get(pool, depth == 0 ? 0 : depth - 1)",
        }
    };
    let str_arena_expr = |region: ArenaRegion| -> &'static str {
        if uses_sys {
            "&g_mora_sys_arena"
        } else {
            arena_expr(region)
        }
    };
    let t_arg = |r: crate::ir::Reg| -> String {
        if uses_autograd { format!("r{}.t", r.0) } else { format!("r{}", r.0) }
    };
    let f_arg = |r: crate::ir::Reg| -> String {
        if uses_autograd { format!("r{}.val", r.0) } else { format!("r{}", r.0) }
    };
    let wrap_t = |expr: &str| -> String {
        if uses_autograd { format!("mora_ag_wrap({})", expr) } else { expr.to_string() }
    };
    let ag_prefix = if uses_autograd { "mora_ag_" } else { "mora_tensor_" };

    for instr in &func.instrs {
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
                (UnaryOp::Neg, IrType::Tensor { .. }) => {
                    let fn_name = if uses_autograd { "mora_ag_neg" } else { "mora_tensor_neg" };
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
            IrInstr::TensorZeros { dst, dims, region } => {
                let d_list: Vec<String> = dims.iter().map(|r| format!("r{}", r.0)).collect();
                let call = format!("mora_zeros({}, {}, d)", arena_expr(*region), dims.len());
                let _ = writeln!(
                    out,
                    "    {{ int64_t d[] = {{{}}}; r{} = {}; }}",
                    d_list.join(", "),
                    dst.0,
                    wrap_t(&call)
                );
            }
            IrInstr::TensorOnes { dst, dims, region } => {
                let d_list: Vec<String> = dims.iter().map(|r| format!("r{}", r.0)).collect();
                let call = format!("mora_ones({}, {}, d)", arena_expr(*region), dims.len());
                let _ = writeln!(
                    out,
                    "    {{ int64_t d[] = {{{}}}; r{} = {}; }}",
                    d_list.join(", "),
                    dst.0,
                    wrap_t(&call)
                );
            }
            IrInstr::TensorRand { dst, dims, region } => {
                let d_list: Vec<String> = dims.iter().map(|r| format!("r{}", r.0)).collect();
                let call = format!("mora_rand({}, {}, d)", arena_expr(*region), dims.len());
                let _ = writeln!(
                    out,
                    "    {{ int64_t d[] = {{{}}}; r{} = {}; }}",
                    d_list.join(", "),
                    dst.0,
                    wrap_t(&call)
                );
            }
            IrInstr::TensorConst {
                dst,
                shape,
                data,
                region,
            } => {
                let dims_str: Vec<String> = shape.iter().map(|d| format!("{}LL", d)).collect();
                let a = arena_expr(*region);
                if data.is_empty() {
                    let call = format!("mora_tensor_from_const({}, {}u, _cd, 0u, NULL)", a, shape.len());
                    let _ = writeln!(
                        out,
                        "    {{ const int64_t _cd[] = {{{}}}; r{} = {}; }}",
                        if dims_str.is_empty() { "0LL".to_string() } else { dims_str.join(", ") },
                        dst.0,
                        wrap_t(&call)
                    );
                } else {
                    let vals_str: Vec<String> =
                        data.iter().map(|v| format!("(float)({:.9e})", v)).collect();
                    let call = format!(
                        "mora_tensor_from_const({}, {}u, _cd, {}u, _cv)",
                        a,
                        shape.len(),
                        data.len()
                    );
                    let _ = writeln!(
                        out,
                        "    {{ const int64_t _cd[] = {{{}}}; static const float _cv[] = {{{}}}; r{} = {}; }}",
                        dims_str.join(", "),
                        vals_str.join(", "),
                        dst.0,
                        wrap_t(&call)
                    );
                }
            }
            IrInstr::TensorRelu { dst, src, region } => {
                let _ = writeln!(
                    out,
                    "    r{} = {}relu({}, r{});",
                    dst.0,
                    ag_prefix,
                    arena_expr(*region),
                    src.0
                );
            }
            IrInstr::TensorTranspose { dst, src, region } => {
                let _ = writeln!(
                    out,
                    "    r{} = {}transpose({}, r{});",
                    dst.0,
                    ag_prefix,
                    arena_expr(*region),
                    src.0
                );
            }
            IrInstr::TensorExp { dst, src, region } => {
                let _ = writeln!(
                    out,
                    "    r{} = {}exp({}, r{});",
                    dst.0,
                    ag_prefix,
                    arena_expr(*region),
                    src.0
                );
            }
            IrInstr::TensorLog { dst, src, region } => {
                let _ = writeln!(
                    out,
                    "    r{} = {}log({}, r{});",
                    dst.0,
                    ag_prefix,
                    arena_expr(*region),
                    src.0
                );
            }
            IrInstr::TensorSigmoid { dst, src, region } => {
                let _ = writeln!(
                    out,
                    "    r{} = {}sigmoid({}, r{});",
                    dst.0,
                    ag_prefix,
                    arena_expr(*region),
                    src.0
                );
            }
            IrInstr::TensorTanh { dst, src, region } => {
                let _ = writeln!(
                    out,
                    "    r{} = {}tanh({}, r{});",
                    dst.0,
                    ag_prefix,
                    arena_expr(*region),
                    src.0
                );
            }
            IrInstr::TensorSoftmax { dst, src, region } => {
                let _ = writeln!(
                    out,
                    "    r{} = {}softmax({}, r{});",
                    dst.0,
                    ag_prefix,
                    arena_expr(*region),
                    src.0
                );
            }
            IrInstr::TensorSilu { dst, src, region } => {
                let _ = writeln!(
                    out,
                    "    r{} = {}silu({}, r{});",
                    dst.0,
                    ag_prefix,
                    arena_expr(*region),
                    src.0
                );
            }
            IrInstr::GpuMatmulFused {
                dst,
                lhs,
                rhs,
                bias,
                act,
                region,
            } => {
                let bias_expr = match bias {
                    Some(b) => format!("&{}", t_arg(*b)),
                    None => "NULL".to_string(),
                };
                let call = format!(
                    "mora_gpu_matmul_fused({}, {}, {}, {}, {}u)",
                    arena_expr(*region),
                    t_arg(*lhs),
                    t_arg(*rhs),
                    bias_expr,
                    act.code()
                );
                let _ = writeln!(out, "    r{} = {};", dst.0, wrap_t(&call));
            }
            IrInstr::TensorRmsNorm {
                dst,
                x,
                weight,
                eps,
                region,
            } => {
                let call = format!(
                    "mora_tensor_rmsnorm({}, {}, {}, {})",
                    arena_expr(*region),
                    t_arg(*x),
                    t_arg(*weight),
                    f_arg(*eps)
                );
                let _ = writeln!(out, "    r{} = {};", dst.0, wrap_t(&call));
            }
            IrInstr::TensorEmbed {
                dst,
                table,
                id,
                region,
            } => {
                let call = format!(
                    "mora_tensor_embed({}, {}, r{})",
                    arena_expr(*region),
                    t_arg(*table),
                    id.0
                );
                let _ = writeln!(out, "    r{} = {};", dst.0, wrap_t(&call));
            }
            IrInstr::TensorRope {
                dst,
                x,
                pos,
                theta,
                region,
            } => {
                let call = format!(
                    "mora_tensor_rope({}, {}, r{}, {})",
                    arena_expr(*region),
                    t_arg(*x),
                    pos.0,
                    f_arg(*theta)
                );
                let _ = writeln!(out, "    r{} = {};", dst.0, wrap_t(&call));
            }
            IrInstr::TensorCacheWrite {
                dst,
                cache,
                pos,
                row,
                region,
            } => {
                let call = format!(
                    "mora_tensor_cache_write({}, {}, r{}, {})",
                    arena_expr(*region),
                    t_arg(*cache),
                    pos.0,
                    t_arg(*row)
                );
                let _ = writeln!(out, "    r{} = {};", dst.0, wrap_t(&call));
            }
            IrInstr::TensorKvAttention {
                dst,
                q,
                k_cache,
                v_cache,
                kv_len,
                region,
            } => {
                let call = format!(
                    "mora_tensor_kv_attention({}, {}, {}, {}, r{})",
                    arena_expr(*region),
                    t_arg(*q),
                    t_arg(*k_cache),
                    t_arg(*v_cache),
                    kv_len.0
                );
                let _ = writeln!(out, "    r{} = {};", dst.0, wrap_t(&call));
            }
            IrInstr::TensorCausalAttention {
                dst,
                q,
                k,
                v,
                region,
            } => {
                let call = format!(
                    "mora_tensor_causal_attention({}, {}, {}, {})",
                    arena_expr(*region),
                    t_arg(*q),
                    t_arg(*k),
                    t_arg(*v)
                );
                let _ = writeln!(out, "    r{} = {};", dst.0, wrap_t(&call));
            }
            IrInstr::TensorArgmax { dst, src } => {
                let _ = writeln!(out, "    r{} = mora_tensor_argmax({});", dst.0, t_arg(*src));
            }
            IrInstr::TensorSum { dst, src } => {
                let _ = writeln!(out, "    r{} = {}sum(r{});", dst.0, ag_prefix, src.0);
            }
            IrInstr::TensorMean { dst, src } => {
                let _ = writeln!(out, "    r{} = {}mean(r{});", dst.0, ag_prefix, src.0);
            }
            IrInstr::TensorMseLoss { dst, pred, target } => {
                let _ = writeln!(
                    out,
                    "    r{} = {}mse_loss(r{}, r{});",
                    dst.0, ag_prefix, pred.0, target.0
                );
            }
            IrInstr::TensorCrossEntropy {
                dst,
                logits,
                targets,
            } => {
                let _ = writeln!(
                    out,
                    "    r{} = {}cross_entropy(r{}, r{});",
                    dst.0, ag_prefix, logits.0, targets.0
                );
            }
            IrInstr::AutogradReset => {
                let _ = writeln!(out, "    mora_ag_reset();");
            }
            IrInstr::AutogradTrack { dst, src, .. } => {
                let _ = writeln!(out, "    r{} = mora_ag_track(r{});", dst.0, src.0);
            }
            IrInstr::AutogradDetach { dst, src, .. } => {
                let _ = writeln!(out, "    r{} = mora_ag_detach(r{});", dst.0, src.0);
            }
            IrInstr::AutogradBackward { loss } => {
                let _ = writeln!(out, "    mora_ag_backward(r{});", loss.0);
            }
            IrInstr::AutogradGrad { dst, src, region } => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_ag_grad({}, r{});",
                    dst.0,
                    arena_expr(*region),
                    src.0
                );
            }
            IrInstr::TensorShape { dst, src } => {
                let _ = writeln!(out, "    r{} = mora_tensor_shape({});", dst.0, t_arg(*src));
            }
            IrInstr::ShapeLen { dst, src } => {
                let _ = writeln!(out, "    r{} = (int64_t)(r{}.len);", dst.0, src.0);
            }
            IrInstr::ShapeIndex { dst, src, idx } => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_shape_index(r{}, r{});",
                    dst.0, src.0, idx.0
                );
            }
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
            IrInstr::CastInt { dst, src, src_ty } => match src_ty {
                IrType::I64 => {
                    let _ = writeln!(out, "    r{} = r{};", dst.0, src.0);
                }
                IrType::F32 => {
                    let _ = writeln!(out, "    r{} = (int64_t){};", dst.0, f_arg(*src));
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
                        let _ = writeln!(out, "    r{} = mora_i64_to_str({}, r{});", dst.0, a, src.0);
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
                    IrType::Bool => {
                        let _ = writeln!(
                            out,
                            "    r{} = r{} ? \"true\" : \"false\";",
                            dst.0, src.0
                        );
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
                    IrType::List(_)
                    | IrType::Map(_, _)
                    | IrType::Schema(_)
                    | IrType::ProcResult
                    | IrType::Request
                    | IrType::Response
                    | IrType::Option(_)
                    | IrType::Result(_, _)
                    | IrType::Enum(_) => {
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
                let (ptr_expr, _) = lvalue_target_c_expr(
                    *var,
                    &root_ty,
                    path,
                    schema_map,
                    enum_map,
                    uses_autograd,
                );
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
                        let _ = writeln!(
                            out,
                            "    r{} = {}(&g_mora_sys_arena, r{});",
                            r.0, pfn, r.0
                        );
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
                    let _ = writeln!(
                        out,
                        "    {{ {} *_lp = ({} *)r{}.buf->data;",
                        ce, ce, dst.0
                    );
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
                let (list_ptr, _) = lvalue_target_c_expr(
                    *var,
                    &root_ty,
                    path,
                    schema_map,
                    enum_map,
                    uses_autograd,
                );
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
                let (list_ptr, _) = lvalue_target_c_expr(
                    *var,
                    &root_ty,
                    path,
                    schema_map,
                    enum_map,
                    uses_autograd,
                );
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
                let (map_ptr, _) = lvalue_target_c_expr(
                    *var,
                    &root_ty,
                    path,
                    schema_map,
                    enum_map,
                    uses_autograd,
                );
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
                let (map_ptr, _) = lvalue_target_c_expr(
                    *var,
                    &root_ty,
                    path,
                    schema_map,
                    enum_map,
                    uses_autograd,
                );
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
            IrInstr::FsOp { dst, op, args, .. } => match op {
                FsOpKind::Read => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_fs_read(&g_mora_sys_arena, r{});",
                        dst.0, args[0].0
                    );
                }
                FsOpKind::Write => {
                    let _ = writeln!(
                        out,
                        "    mora_fs_write(r{}, r{});",
                        args[0].0, args[1].0
                    );
                }
                FsOpKind::Exists => {
                    let _ = writeln!(out, "    r{} = mora_fs_exists(r{});", dst.0, args[0].0);
                }
                FsOpKind::ListDir => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_fs_list_dir(&g_mora_sys_arena, r{});",
                        dst.0, args[0].0
                    );
                }
                FsOpKind::Mkdir => {
                    let _ = writeln!(out, "    mora_fs_mkdir(r{});", args[0].0);
                }
                FsOpKind::Remove => {
                    let _ = writeln!(out, "    mora_fs_remove(r{});", args[0].0);
                }
                FsOpKind::IsDir => {
                    let _ = writeln!(out, "    r{} = mora_fs_is_dir(r{});", dst.0, args[0].0);
                }
            },
            IrInstr::OsArgs { dst } => {
                let _ = writeln!(out, "    r{} = mora_os_args();", dst.0);
            }
            IrInstr::OsExit { code } => {
                let _ = writeln!(out, "    mora_os_exit(r{});", code.0);
            }
            IrInstr::OsPid { dst } => {
                let _ = writeln!(out, "    r{} = mora_os_pid();", dst.0);
            }
            IrInstr::OsChmod { path, mode } => {
                let _ = writeln!(out, "    mora_os_chmod(r{}, r{});", path.0, mode.0);
            }
            IrInstr::ProcRun { dst, cmd, args, env, .. } => {
                if let Some(er) = env {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_proc_run(&g_mora_sys_arena, r{}, r{}, true, r{});",
                        dst.0, cmd.0, args.0, er.0
                    );
                } else {
                    let _ = writeln!(
                        out,
                        "    {{ MoraMap _empty_env = {{NULL}}; r{} = mora_proc_run(&g_mora_sys_arena, r{}, r{}, false, _empty_env); }}",
                        dst.0, cmd.0, args.0
                    );
                }
            }
            IrInstr::Eprint { src, ty } => match ty {
                IrType::I64 => {
                    let _ = writeln!(
                        out,
                        "    fprintf(stderr, \"%lld\\n\", (long long)r{});",
                        src.0
                    );
                }
                IrType::F32 => {
                    let _ = writeln!(
                        out,
                        "    fprintf(stderr, \"%.7g\\n\", (double){});",
                        f_arg(*src)
                    );
                }
                IrType::Bool => {
                    let _ = writeln!(
                        out,
                        "    fprintf(stderr, \"%s\\n\", r{} ? \"true\" : \"false\");",
                        src.0
                    );
                }
                IrType::Str => {
                    let _ = writeln!(out, "    fprintf(stderr, \"%s\\n\", r{});", src.0);
                }
                IrType::ShapeList => {
                    let _ = writeln!(
                        out,
                        "    fprintf(stderr, \"%s\\n\", mora_shape_to_str(&g_mora_sys_arena, r{}));",
                        src.0
                    );
                }
                IrType::Void => {
                    let _ = writeln!(out, "    fprintf(stderr, \"()\\n\");");
                }
                IrType::Tensor { .. } => {
                    let _ = writeln!(
                        out,
                        "    {{ MoraStrBuf _sb; mora_sb_init(&_sb); mora_fmt_{}(&_sb, r{}, false); fprintf(stderr, \"%s\\n\", mora_sb_finish(&g_mora_sys_arena, &_sb)); }}",
                        ir_type_mangle(ty), src.0
                    );
                }
                IrType::List(_)
                | IrType::Map(_, _)
                | IrType::Schema(_)
                | IrType::ProcResult
                | IrType::Request
                | IrType::Response
                | IrType::Option(_)
                | IrType::Result(_, _)
                | IrType::Enum(_) => {
                    let m = ir_type_mangle(ty);
                    let _ = writeln!(
                        out,
                        "    {{ MoraStrBuf _sb; mora_sb_init(&_sb); mora_fmt_{}(&_sb, r{}, false); fprintf(stderr, \"%s\\n\", mora_sb_finish(&g_mora_sys_arena, &_sb)); }}",
                        m, src.0
                    );
                }
            },
            IrInstr::IoReadLine { dst, .. } => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_io_read_line(&g_mora_sys_arena);",
                    dst.0
                );
            }
            IrInstr::TimeOp { dst, op, args, .. } => match op {
                crate::ir::TimeOpKind::NowMs => {
                    let _ = writeln!(out, "    r{} = mora_time_now_ms();", dst.0);
                }
                crate::ir::TimeOpKind::NowIso => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_time_now_iso(&g_mora_sys_arena);",
                        dst.0
                    );
                }
                crate::ir::TimeOpKind::SleepMs => {
                    let _ = writeln!(out, "    mora_time_sleep_ms(r{});", args[0].0);
                }
            },
            IrInstr::CryptoOp { dst, op, args, .. } => match op {
                crate::ir::CryptoOpKind::Sha256 => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_sha256(&g_mora_sys_arena, r{});",
                        dst.0, args[0].0
                    );
                }
                crate::ir::CryptoOpKind::CtEq => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_ct_eq(r{}, r{});",
                        dst.0, args[0].0, args[1].0
                    );
                }
                crate::ir::CryptoOpKind::RandomHex => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_random_hex(&g_mora_sys_arena, r{});",
                        dst.0, args[0].0
                    );
                }
                crate::ir::CryptoOpKind::Uuid4 => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_uuid4(&g_mora_sys_arena);",
                        dst.0
                    );
                }
            },
            IrInstr::HttpQueryParam { dst, query, key, .. } => {
                let opt_ct =
                    c_type_mode(&IrType::Option(Box::new(IrType::Str)), uses_autograd);
                let _ = writeln!(
                    out,
                    "    {{ bool _found = false; const char *_v = mora_http_query_param_raw(&g_mora_sys_arena, r{}, r{}, &_found); r{} = _found ? ({}){{ .tag = 1u, .val = _v }} : ({}){{ .tag = 0u }}; }}",
                    query.0, key.0, dst.0, opt_ct, opt_ct
                );
            }
            IrInstr::TensorL2Norm {
                dst, src, out_ty, ..
            } => {
                let ts = if uses_autograd {
                    format!("r{}.t", src.0)
                } else {
                    format!("r{}", src.0)
                };
                if *out_ty == IrType::F32 {
                    if uses_autograd {
                        let _ = writeln!(
                            out,
                            "    r{} = (MoraAgF32){{ mora_tensor_l2_norm_scalar({}), 0.0f, -1, false }};",
                            dst.0, ts
                        );
                    } else {
                        let _ = writeln!(
                            out,
                            "    r{} = mora_tensor_l2_norm_scalar({});",
                            dst.0, ts
                        );
                    }
                } else if uses_autograd {
                    let _ = writeln!(
                        out,
                        "    r{} = (MoraAgTensor){{ mora_tensor_l2_norm_rows(&g_mora_sys_arena, {}), -1, false }};",
                        dst.0, ts
                    );
                } else {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_tensor_l2_norm_rows(&g_mora_sys_arena, {});",
                        dst.0, ts
                    );
                }
            }
            IrInstr::TensorCosineSim {
                dst, a, b, out_ty, ..
            } => {
                let ta = if uses_autograd {
                    format!("r{}.t", a.0)
                } else {
                    format!("r{}", a.0)
                };
                let tb = if uses_autograd {
                    format!("r{}.t", b.0)
                } else {
                    format!("r{}", b.0)
                };
                match out_ty {
                    IrType::F32 => {
                        if uses_autograd {
                            let _ = writeln!(
                                out,
                                "    r{} = (MoraAgF32){{ mora_tensor_cosine_sim_scalar({}, {}), 0.0f, -1, false }};",
                                dst.0, ta, tb
                            );
                        } else {
                            let _ = writeln!(
                                out,
                                "    r{} = mora_tensor_cosine_sim_scalar({}, {});",
                                dst.0, ta, tb
                            );
                        }
                    }
                    IrType::Tensor { rank: 1 } => {
                        if uses_autograd {
                            let _ = writeln!(
                                out,
                                "    r{} = (MoraAgTensor){{ mora_tensor_cosine_sim_2d(&g_mora_sys_arena, {}, {}), -1, false }};",
                                dst.0, ta, tb
                            );
                        } else {
                            let _ = writeln!(
                                out,
                                "    r{} = mora_tensor_cosine_sim_2d(&g_mora_sys_arena, {}, {});",
                                dst.0, ta, tb
                            );
                        }
                    }
                    _ => {
                        if uses_autograd {
                            let _ = writeln!(
                                out,
                                "    r{} = (MoraAgTensor){{ mora_tensor_cosine_sim_mat(&g_mora_sys_arena, {}, {}), -1, false }};",
                                dst.0, ta, tb
                            );
                        } else {
                            let _ = writeln!(
                                out,
                                "    r{} = mora_tensor_cosine_sim_mat(&g_mora_sys_arena, {}, {});",
                                dst.0, ta, tb
                            );
                        }
                    }
                }
            }
            IrInstr::TensorTopk { dst, scores, k, .. } => {
                let ts = if uses_autograd {
                    format!("r{}.t", scores.0)
                } else {
                    format!("r{}", scores.0)
                };
                let _ = writeln!(out, "    r{} = mora_tensor_topk({}, r{});", dst.0, ts, k.0);
            }
            IrInstr::JsonStringify {
                dst, src, src_ty, ..
            } => {
                let m = ir_type_mangle(src_ty);
                let _ = writeln!(
                    out,
                    "    {{ MoraStrBuf _sb; mora_sb_init(&_sb); mora_json_write_{}(&_sb, r{}); r{} = mora_sb_finish(&g_mora_sys_arena, &_sb); }}",
                    m, src.0, dst.0
                );
            }
            IrInstr::JsonParse {
                dst,
                raw,
                target_ty,
                expected_dims,
                ..
            } => {
                match target_ty {
                    IrType::Tensor { rank: 1 } => {
                        let exp0 = expected_dims.first().copied().unwrap_or(-1);
                        let assign = if uses_autograd {
                            format!("r{} = (MoraAgTensor){{ _t, -1, false }};", dst.0)
                        } else {
                            format!("r{} = _t;", dst.0)
                        };
                        let _ = writeln!(
                            out,
                            "    {{ MoraJsonCur _cur = {{ r{} ? r{} : \"\" }}; MoraTensor _t = mora_json_parse_tensor_1d(&_cur, &g_mora_sys_arena, {}LL); mora_json_ws(&_cur); if (*_cur.p != '\\0') mora_json_fail(\"json: karakter sisa tidak valid\"); {} }}",
                            raw.0, raw.0, exp0, assign
                        );
                    }
                    IrType::Tensor { rank: 2 } => {
                        let exp0 = expected_dims.first().copied().unwrap_or(-1);
                        let exp1 = expected_dims.get(1).copied().unwrap_or(-1);
                        let assign = if uses_autograd {
                            format!("r{} = (MoraAgTensor){{ _t, -1, false }};", dst.0)
                        } else {
                            format!("r{} = _t;", dst.0)
                        };
                        let _ = writeln!(
                            out,
                            "    {{ MoraJsonCur _cur = {{ r{} ? r{} : \"\" }}; MoraTensor _t = mora_json_parse_tensor_2d(&_cur, &g_mora_sys_arena, {}LL, {}LL); mora_json_ws(&_cur); if (*_cur.p != '\\0') mora_json_fail(\"json: karakter sisa tidak valid\"); {} }}",
                            raw.0, raw.0, exp0, exp1, assign
                        );
                    }
                    IrType::Void => {
                        let _ = writeln!(
                            out,
                            "    {{ MoraJsonCur _cur = {{ r{} ? r{} : \"\" }}; mora_json_read_void(&_cur, &g_mora_sys_arena); mora_json_ws(&_cur); if (*_cur.p != '\\0') mora_json_fail(\"json: karakter sisa tidak valid\"); }}",
                            raw.0, raw.0
                        );
                    }
                    other => {
                        let m = ir_type_mangle(other);
                        let _ = writeln!(
                            out,
                            "    {{ MoraJsonCur _cur = {{ r{} ? r{} : \"\" }}; r{} = mora_json_read_{}(&_cur, &g_mora_sys_arena); mora_json_ws(&_cur); if (*_cur.p != '\\0') mora_json_fail(\"json: karakter sisa tidak valid\"); }}",
                            raw.0, raw.0, dst.0, m
                        );
                    }
                }
            }
            IrInstr::DbOp {
                dst,
                op,
                args,
                schema,
                ..
            } => match op {
                crate::ir::DbOpKind::Exec => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_db_exec(r{}, r{});",
                        dst.0, args[0].0, args[1].0
                    );
                }
                crate::ir::DbOpKind::ExecParams => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_db_exec_params(r{}, r{}, r{});",
                        dst.0, args[0].0, args[1].0, args[2].0
                    );
                }
                crate::ir::DbOpKind::Query => {
                    let sname = schema.as_deref().unwrap_or("");
                    let _ = writeln!(
                        out,
                        "    r{} = mora_db_query_{}(&g_mora_sys_arena, r{}, r{}, (MoraList){{NULL}}, false);",
                        dst.0, sname, args[0].0, args[1].0
                    );
                }
                crate::ir::DbOpKind::QueryParams => {
                    let sname = schema.as_deref().unwrap_or("");
                    let _ = writeln!(
                        out,
                        "    r{} = mora_db_query_{}(&g_mora_sys_arena, r{}, r{}, r{}, true);",
                        dst.0, sname, args[0].0, args[1].0, args[2].0
                    );
                }
                crate::ir::DbOpKind::PutVec => {
                    let tv = if uses_autograd {
                        format!("r{}.t", args[3].0)
                    } else {
                        format!("r{}", args[3].0)
                    };
                    let _ = writeln!(
                        out,
                        "    mora_db_put_vec(r{}, r{}, r{}, {});",
                        args[0].0, args[1].0, args[2].0, tv
                    );
                }
                crate::ir::DbOpKind::GetVec => {
                    let call = format!(
                        "mora_db_get_vec(&g_mora_sys_arena, r{}, r{}, r{})",
                        args[0].0, args[1].0, args[2].0
                    );
                    if uses_autograd {
                        let _ = writeln!(
                            out,
                            "    r{} = (MoraAgTensor){{ {}, -1, false }};",
                            dst.0, call
                        );
                    } else {
                        let _ = writeln!(out, "    r{} = {};", dst.0, call);
                    }
                }
                crate::ir::DbOpKind::LoadVecs => {
                    let call = format!(
                        "mora_db_load_vecs(&g_mora_sys_arena, r{}, r{})",
                        args[0].0, args[1].0
                    );
                    if uses_autograd {
                        let _ = writeln!(
                            out,
                            "    r{} = (MoraAgTensor){{ {}, -1, false }};",
                            dst.0, call
                        );
                    } else {
                        let _ = writeln!(out, "    r{} = {};", dst.0, call);
                    }
                }
                crate::ir::DbOpKind::LoadVecsByKeys => {
                    let call = format!(
                        "mora_db_load_vecs_by_keys(&g_mora_sys_arena, r{}, r{}, r{})",
                        args[0].0, args[1].0, args[2].0
                    );
                    if uses_autograd {
                        let _ = writeln!(
                            out,
                            "    r{} = (MoraAgTensor){{ {}, -1, false }};",
                            dst.0, call
                        );
                    } else {
                        let _ = writeln!(out, "    r{} = {};", dst.0, call);
                    }
                }
                crate::ir::DbOpKind::VecKeys => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_db_vec_keys(&g_mora_sys_arena, r{}, r{});",
                        dst.0, args[0].0, args[1].0
                    );
                }
                crate::ir::DbOpKind::DeleteVec => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_db_delete_vec(r{}, r{}, r{});",
                        dst.0, args[0].0, args[1].0, args[2].0
                    );
                }
            },
            IrInstr::TensorIndex { dst, src, idx } => {
                let ts = if uses_autograd {
                    format!("r{}.t", src.0)
                } else {
                    format!("r{}", src.0)
                };
                let assign = if uses_autograd {
                    format!("r{} = (MoraAgFloat){{ _ti.data[_ix], -1, 0u }};", dst.0)
                } else {
                    format!("r{} = _ti.data[_ix];", dst.0)
                };
                let _ = writeln!(
                    out,
                    "    {{ MoraTensor _ti = {}; int64_t _ix = r{}; if (_ix < 0 || (size_t)_ix >= _ti.len) {{ fprintf(stderr, \"error[E0401]: indeks tensor %lld di luar batas (%zu)\\n\", (long long)_ix, _ti.len); exit(1); }} {} }}",
                    ts, idx.0, assign
                );
            }
            IrInstr::HttpHeaderGet { dst, src, name, .. } => {
                let _ = writeln!(
                    out,
                    "    {{ bool _hf = false; r{} = mora_http_header_get(&g_mora_sys_arena, r{}.f_headers, r{}, &_hf); (void)_hf; }}",
                    dst.0, src.0, name.0
                );
            }
            IrInstr::HttpMakeResponse {
                dst,
                status,
                content_type,
                body,
                body_json_ty,
                headers,
                ..
            } => {
                if let Some(bt) = body_json_ty {
                    let m = ir_type_mangle(bt);
                    let _ = writeln!(
                        out,
                        "    {{ MoraStrBuf _sb; mora_sb_init(&_sb); mora_json_write_{}(&_sb, r{}); const char *_jb = mora_sb_finish(&g_mora_sys_arena, &_sb); r{} = mora_http_make_response(r{}, \"application/json\", _jb, (MoraMap){{NULL}}, false); }}",
                        m, body.0, dst.0, status.0
                    );
                } else {
                    let ct_expr = content_type
                        .map(|r| format!("r{}", r.0))
                        .unwrap_or_else(|| "\"text/plain; charset=utf-8\"".to_string());
                    let (hdr_expr, has_hdr) = if let Some(hr) = headers {
                        (format!("r{}", hr.0), "true")
                    } else {
                        ("(MoraMap){NULL}".to_string(), "false")
                    };
                    let _ = writeln!(
                        out,
                        "    r{} = mora_http_make_response(r{}, {}, r{}, {}, {});",
                        dst.0, status.0, ct_expr, body.0, hdr_expr, has_hdr
                    );
                }
            }
            IrInstr::HttpServe {
                addr,
                handler_fn,
                workers,
            } => {
                let w = workers
                    .map(|r| format!("r{}", r.0))
                    .unwrap_or_else(|| "0LL".to_string());
                let _ = writeln!(
                    out,
                    "    mora_http_serve_raw(pool, r{}, mora_http_adapter_{}, {});",
                    addr.0, handler_fn, w
                );
            }
            IrInstr::McpRegisterTool {
                name,
                description,
                handler_fn,
                input_json_schema,
                ..
            } => {
                let esc = escape_c_str(input_json_schema);
                let _ = writeln!(
                    out,
                    "    mora_mcp_register_tool(r{}, r{}, {}, mora_mcp_adapter_{});",
                    name.0, description.0, esc, handler_fn
                );
            }
            IrInstr::McpDispatchJsonrpc {
                dst,
                body,
                server_name,
                server_version,
                ..
            } => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_mcp_dispatch_jsonrpc(&g_mora_sys_arena, pool, r{}, r{}, r{});",
                    dst.0, body.0, server_name.0, server_version.0
                );
            }
            IrInstr::McpServeStdio {
                server_name,
                server_version,
            } => {
                let _ = writeln!(
                    out,
                    "    mora_mcp_serve_stdio(pool, r{}, r{});",
                    server_name.0, server_version.0
                );
            }
            IrInstr::McpServeHttp {
                addr,
                server_name,
                server_version,
                workers,
            } => {
                let w = workers
                    .map(|r| format!("r{}", r.0))
                    .unwrap_or_else(|| "0LL".to_string());
                let _ = writeln!(
                    out,
                    "    mora_mcp_serve_http(pool, r{}, r{}, r{}, {});",
                    addr.0, server_name.0, server_version.0, w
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
                let root_ty = local_tys.get(&target_var.0).cloned().unwrap_or(IrType::Void);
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
                let _ = writeln!(out, "        {} _mora_mut_self = *({});", c_target_ty, ptr_expr);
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
            IrInstr::Print { src, ty } => match ty {
                IrType::I64 => {
                    let _ = writeln!(out, "    printf(\"%lld\\n\", (long long)r{});", src.0);
                }
                IrType::F32 => {
                    let _ = writeln!(
                        out,
                        "    printf(\"%.7g\\n\", (double){});",
                        f_arg(*src)
                    );
                }
                IrType::Bool => {
                    let _ = writeln!(
                        out,
                        "    puts(r{} ? \"true\" : \"false\");",
                        src.0
                    );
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
                IrType::List(_)
                | IrType::Map(_, _)
                | IrType::Schema(_)
                | IrType::ProcResult
                | IrType::Request
                | IrType::Response
                | IrType::Option(_)
                | IrType::Result(_, _)
                | IrType::Enum(_) => {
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

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_binary_c(
    out: &mut String,
    dst: crate::ir::Reg,
    op: BinaryOp,
    lhs: crate::ir::Reg,
    rhs: crate::ir::Reg,
    lhs_ty: &IrType,
    rhs_ty: &IrType,
    out_ty: &IrType,
    arena: &str,
    str_arena: &str,
    uses_autograd: bool,
    uses_sys: bool,
    gpu: GpuTarget,
) {
    let ag = if uses_autograd { "mora_ag_" } else { "mora_" };
    match (op, lhs_ty, rhs_ty, out_ty) {
        (BinaryOp::MatMul, IrType::Tensor { .. }, IrType::Tensor { .. }, IrType::Tensor { .. }) => {
            if gpu.is_enabled() && !uses_autograd {
                let _ = writeln!(
                    out,
                    "    r{} = mora_gpu_matmul_tensor({}, r{}, r{});",
                    dst.0, arena, lhs.0, rhs.0
                );
            } else {
                let _ = writeln!(
                    out,
                    "    r{} = {}matmul_tensor({}, r{}, r{});",
                    dst.0, ag, arena, lhs.0, rhs.0
                );
            }
        }
        (BinaryOp::MatMul, IrType::Tensor { .. }, IrType::Tensor { .. }, IrType::F32) => {
            let _ = writeln!(
                out,
                "    r{} = {}matmul_scalar(r{}, r{});",
                dst.0, ag, lhs.0, rhs.0
            );
        }
        (op @ (BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div), IrType::Tensor { .. }, IrType::Tensor { .. }, _) => {
            let op_id = match op {
                BinaryOp::Add => 0,
                BinaryOp::Sub => 1,
                BinaryOp::Mul => 2,
                _ => 3,
            };
            if gpu.is_enabled() && !uses_autograd {
                let _ = writeln!(
                    out,
                    "    r{} = mora_gpu_broadcast_op({}, r{}, r{}, {});",
                    dst.0, arena, lhs.0, rhs.0, op_id
                );
            } else {
                let _ = writeln!(
                    out,
                    "    r{} = {}broadcast_op({}, r{}, r{}, {});",
                    dst.0, ag, arena, lhs.0, rhs.0, op_id
                );
            }
        }
        (op @ (BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div), IrType::Tensor { .. }, IrType::F32, _) => {
            let op_id = match op {
                BinaryOp::Add => 0,
                BinaryOp::Sub => 1,
                BinaryOp::Mul => 2,
                _ => 3,
            };
            let _ = writeln!(
                out,
                "    r{} = {}scalar_op({}, r{}, r{}, false, {});",
                dst.0, ag, arena, lhs.0, rhs.0, op_id
            );
        }
        (op @ (BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div), IrType::F32, IrType::Tensor { .. }, _) => {
            let op_id = match op {
                BinaryOp::Add => 0,
                BinaryOp::Sub => 1,
                BinaryOp::Mul => 2,
                _ => 3,
            };
            let _ = writeln!(
                out,
                "    r{} = {}scalar_op({}, r{}, r{}, true, {});",
                dst.0, ag, arena, rhs.0, lhs.0, op_id
            );
        }
        (op @ (BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div), IrType::F32, IrType::F32, _)
            if uses_autograd =>
        {
            let op_id = match op {
                BinaryOp::Add => 0,
                BinaryOp::Sub => 1,
                BinaryOp::Mul => 2,
                _ => 3,
            };
            let _ = writeln!(
                out,
                "    r{} = mora_ag_scalar_scalar_op(r{}, r{}, {});",
                dst.0, lhs.0, rhs.0, op_id
            );
        }
        (
            op @ (BinaryOp::Eq | BinaryOp::NotEq | BinaryOp::Lt | BinaryOp::LtEq | BinaryOp::Gt | BinaryOp::GtEq),
            IrType::F32,
            IrType::F32,
            _,
        ) if uses_autograd => {
            let c_op = match op {
                BinaryOp::Eq => "==",
                BinaryOp::NotEq => "!=",
                BinaryOp::Lt => "<",
                BinaryOp::LtEq => "<=",
                BinaryOp::Gt => ">",
                _ => ">=",
            };
            let _ = writeln!(out, "    r{} = (r{}.val {} r{}.val);", dst.0, lhs.0, c_op, rhs.0);
        }
        (BinaryOp::Add, IrType::Str, IrType::Str, _) => {
            let _ = writeln!(
                out,
                "    r{} = mora_str_concat({}, r{}, r{});",
                dst.0, str_arena, lhs.0, rhs.0
            );
        }
        (BinaryOp::Eq, IrType::Str, IrType::Str, _) => {
            let _ = writeln!(out, "    r{} = strcmp(r{}, r{}) == 0;", dst.0, lhs.0, rhs.0);
        }
        (BinaryOp::NotEq, IrType::Str, IrType::Str, _) => {
            let _ = writeln!(out, "    r{} = strcmp(r{}, r{}) != 0;", dst.0, lhs.0, rhs.0);
        }
        (BinaryOp::Eq, IrType::List(_), IrType::List(_), _)
        | (BinaryOp::Eq, IrType::Map(_, _), IrType::Map(_, _), _)
        | (BinaryOp::Eq, IrType::Schema(_), IrType::Schema(_), _)
        | (BinaryOp::Eq, IrType::ProcResult, IrType::ProcResult, _)
        | (BinaryOp::Eq, IrType::Request, IrType::Request, _)
        | (BinaryOp::Eq, IrType::Response, IrType::Response, _)
        | (BinaryOp::Eq, IrType::Option(_), IrType::Option(_), _)
        | (BinaryOp::Eq, IrType::Result(_, _), IrType::Result(_, _), _)
        | (BinaryOp::Eq, IrType::Enum(_), IrType::Enum(_), _)
            if uses_sys =>
        {
            let m = ir_type_mangle(lhs_ty);
            let _ = writeln!(out, "    r{} = mora_eq_{}(r{}, r{});", dst.0, m, lhs.0, rhs.0);
        }
        (BinaryOp::NotEq, IrType::List(_), IrType::List(_), _)
        | (BinaryOp::NotEq, IrType::Map(_, _), IrType::Map(_, _), _)
        | (BinaryOp::NotEq, IrType::Schema(_), IrType::Schema(_), _)
        | (BinaryOp::NotEq, IrType::ProcResult, IrType::ProcResult, _)
        | (BinaryOp::NotEq, IrType::Request, IrType::Request, _)
        | (BinaryOp::NotEq, IrType::Response, IrType::Response, _)
        | (BinaryOp::NotEq, IrType::Option(_), IrType::Option(_), _)
        | (BinaryOp::NotEq, IrType::Result(_, _), IrType::Result(_, _), _)
        | (BinaryOp::NotEq, IrType::Enum(_), IrType::Enum(_), _)
            if uses_sys =>
        {
            let m = ir_type_mangle(lhs_ty);
            let _ = writeln!(out, "    r{} = !mora_eq_{}(r{}, r{});", dst.0, m, lhs.0, rhs.0);
        }
        (BinaryOp::Lt, IrType::Str, IrType::Str, _) => {
            let _ = writeln!(out, "    r{} = strcmp(r{}, r{}) < 0;", dst.0, lhs.0, rhs.0);
        }
        (BinaryOp::LtEq, IrType::Str, IrType::Str, _) => {
            let _ = writeln!(out, "    r{} = strcmp(r{}, r{}) <= 0;", dst.0, lhs.0, rhs.0);
        }
        (BinaryOp::Gt, IrType::Str, IrType::Str, _) => {
            let _ = writeln!(out, "    r{} = strcmp(r{}, r{}) > 0;", dst.0, lhs.0, rhs.0);
        }
        (BinaryOp::GtEq, IrType::Str, IrType::Str, _) => {
            let _ = writeln!(out, "    r{} = strcmp(r{}, r{}) >= 0;", dst.0, lhs.0, rhs.0);
        }
        _ => {
            let c_op = match op {
                BinaryOp::Add => "+",
                BinaryOp::Sub => "-",
                BinaryOp::Mul => "*",
                BinaryOp::Div => "/",
                BinaryOp::Mod => "%",
                BinaryOp::Eq => "==",
                BinaryOp::NotEq => "!=",
                BinaryOp::Lt => "<",
                BinaryOp::LtEq => "<=",
                BinaryOp::Gt => ">",
                BinaryOp::GtEq => ">=",
                BinaryOp::And => "&&",
                BinaryOp::Or => "||",
                BinaryOp::MatMul => "*",
            };
            let _ = writeln!(out, "    r{} = (r{} {} r{});", dst.0, lhs.0, c_op, rhs.0);
        }
    }
}

