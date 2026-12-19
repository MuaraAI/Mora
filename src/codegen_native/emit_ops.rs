// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::fmt::Write as _;

use crate::ast::BinaryOp;
use crate::gpu::GpuTarget;
use crate::ir::{ArenaRegion, FsOpKind, IrInstr, IrType};

use super::sys_types::{c_type, c_type_mode, escape_c_str, ir_type_mangle};

pub(super) fn arena_expr(region: ArenaRegion) -> &'static str {
    match region {
        ArenaRegion::Frame => "mora_pool_get(pool, depth)",
        ArenaRegion::Caller => "mora_pool_get(pool, depth == 0 ? 0 : depth - 1)",
    }
}

pub(super) fn str_arena_expr(region: ArenaRegion, uses_sys: bool) -> &'static str {
    if uses_sys {
        "&g_mora_sys_arena"
    } else {
        arena_expr(region)
    }
}

pub(super) fn t_arg_val(r: crate::ir::Reg, uses_autograd: bool) -> String {
    if uses_autograd {
        format!("r{}.t", r.0)
    } else {
        format!("r{}", r.0)
    }
}

pub(super) fn f_arg_val(r: crate::ir::Reg, uses_autograd: bool) -> String {
    if uses_autograd {
        format!("r{}.val", r.0)
    } else {
        format!("r{}", r.0)
    }
}

pub(super) fn wrap_t_val(expr: &str, uses_autograd: bool) -> String {
    if uses_autograd {
        format!("mora_ag_wrap({})", expr)
    } else {
        expr.to_string()
    }
}

pub(super) fn emit_tensor_and_autograd_op(
    out: &mut String,
    instr: &IrInstr,
    uses_autograd: bool,
) -> bool {
    let t_arg = |r: crate::ir::Reg| t_arg_val(r, uses_autograd);
    let f_arg = |r: crate::ir::Reg| f_arg_val(r, uses_autograd);
    let wrap_t = |expr: &str| wrap_t_val(expr, uses_autograd);
    let ag_prefix = if uses_autograd {
        "mora_ag_"
    } else {
        "mora_tensor_"
    };

    match instr {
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
                let call = format!(
                    "mora_tensor_from_const({}, {}u, _cd, 0u, NULL)",
                    a,
                    shape.len()
                );
                    let _ = writeln!(
                        out,
                        "    {{ const int64_t _cd[] = {{{}}}; r{} = {}; }}",
                    if dims_str.is_empty() {
                        "0LL".to_string()
                    } else {
                        dims_str.join(", ")
                    },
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
        IrInstr::TensorReshape {
            dst,
            src,
            dims,
            region,
        } => {
                let args: Vec<String> = dims.iter().map(|r| format!("r{}", r.0)).collect();
            let fn_name = if uses_autograd {
                "mora_ag_reshape"
            } else {
                "mora_tensor_reshape"
            };
                let _ = writeln!(
                    out,
                    "    {{ int64_t _rd{}[] = {{ {} }}; r{} = {}({}, r{}, {}, _rd{}); }}",
                    dst.0,
                    args.join(", "),
                    dst.0,
                    fn_name,
                    arena_expr(*region),
                    src.0,
                    dims.len(),
                    dst.0
                );
            }
        IrInstr::TensorPermute {
            dst,
            src,
            axes,
            region,
        } => {
                let args: Vec<String> = axes.iter().map(|r| format!("r{}", r.0)).collect();
                let _ = writeln!(
                    out,
                    "    {{ int64_t _pa{}[] = {{ {} }}; r{} = mora_tensor_permute({}, r{}, {}, _pa{}); }}",
                    dst.0,
                    args.join(", "),
                    dst.0,
                    arena_expr(*region),
                    src.0,
                    axes.len(),
                    dst.0
                );
            }
        IrInstr::TensorConcat {
            dst,
            a,
            b,
            axis,
            region,
        } => {
                if uses_autograd {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_ag_concat({}, r{}, r{}, r{});",
                        dst.0,
                        arena_expr(*region),
                        a.0,
                        b.0,
                        axis.0
                    );
                } else {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_tensor_concat({}, r{}, r{}, r{});",
                        dst.0,
                        arena_expr(*region),
                        a.0,
                        b.0,
                        axis.0
                    );
                }
            }
        IrInstr::TensorSplit {
            dst,
            src,
            axis,
            chunks,
            region,
        } => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_tensor_split({}, r{}, r{}, r{});",
                    dst.0,
                    arena_expr(*region),
                    src.0,
                    axis.0,
                    chunks.0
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
                if uses_autograd {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_ag_rmsnorm({}, r{}, r{}, {});",
                        dst.0,
                        arena_expr(*region),
                        x.0,
                        weight.0,
                        f_arg(*eps)
                    );
                } else {
                    let call = format!(
                        "mora_tensor_rmsnorm({}, {}, {}, {})",
                        arena_expr(*region),
                        t_arg(*x),
                        t_arg(*weight),
                        f_arg(*eps)
                    );
                    let _ = writeln!(out, "    r{} = {};", dst.0, wrap_t(&call));
                }
            }
            IrInstr::TensorEmbed {
                dst,
                table,
                id,
                region,
            } => {
                if uses_autograd {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_ag_embed({}, r{}, r{});",
                        dst.0,
                        arena_expr(*region),
                        table.0,
                        id.0
                    );
                } else {
                    let call = format!(
                        "mora_tensor_embed({}, {}, r{})",
                        arena_expr(*region),
                        t_arg(*table),
                        id.0
                    );
                    let _ = writeln!(out, "    r{} = {};", dst.0, wrap_t(&call));
                }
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
                if uses_autograd {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_ag_causal_attention({}, r{}, r{}, r{});",
                        dst.0,
                        arena_expr(*region),
                        q.0,
                        k.0,
                        v.0
                    );
                } else {
                    let call = format!(
                        "mora_tensor_causal_attention({}, {}, {}, {})",
                        arena_expr(*region),
                        t_arg(*q),
                        t_arg(*k),
                        t_arg(*v)
                    );
                    let _ = writeln!(out, "    r{} = {};", dst.0, wrap_t(&call));
                }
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
            IrInstr::TensorL2Norm {
                dst, src, out_ty, ..
            } => {
                if *out_ty == IrType::F32 {
                    if uses_autograd {
                    let _ = writeln!(out, "    r{} = mora_ag_l2_norm_scalar(r{});", dst.0, src.0);
                    } else {
                        let _ = writeln!(
                            out,
                            "    r{} = mora_tensor_l2_norm_scalar(r{});",
                            dst.0, src.0
                        );
                    }
                } else if uses_autograd {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_ag_l2_norm_rows(&g_mora_sys_arena, r{});",
                        dst.0, src.0
                    );
                } else {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_tensor_l2_norm_rows(&g_mora_sys_arena, r{});",
                        dst.0, src.0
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
        _ => return false,
    }
    true
}

pub(super) fn emit_stdlib_and_server_op(
    out: &mut String,
    instr: &IrInstr,
    uses_autograd: bool,
) -> bool {
    let f_arg = |r: crate::ir::Reg| f_arg_val(r, uses_autograd);
    match instr {
            IrInstr::FsOp { dst, op, args, .. } => match op {
                FsOpKind::Read => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_fs_read(&g_mora_sys_arena, r{});",
                        dst.0, args[0].0
                    );
                }
                FsOpKind::Write => {
                let _ = writeln!(out, "    mora_fs_write(r{}, r{});", args[0].0, args[1].0);
                }
                FsOpKind::ReadBytes => {
                let _ = writeln!(out, "    r{} = mora_fs_read_bytes(r{});", dst.0, args[0].0);
                }
                FsOpKind::WriteBytes => {
                    let _ = writeln!(
                        out,
                        "    mora_fs_write_bytes(r{}, r{});",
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
                FsOpKind::FileSize => {
                    let _ = writeln!(out, "    r{} = mora_fs_file_size(r{});", dst.0, args[0].0);
                }
                FsOpKind::AtomicWrite => {
                    let _ = writeln!(out, "    mora_fs_atomic_write(r{}, r{});", args[0].0, args[1].0);
                }
                FsOpKind::Rename => {
                    let _ = writeln!(out, "    mora_fs_rename(r{}, r{});", args[0].0, args[1].0);
                }
                FsOpKind::Watch => {
                    let _ = writeln!(out, "    r{} = mora_fs_watch(r{});", dst.0, args[0].0);
                }
                FsOpKind::WalkParallel => {
                    let threads_expr = if args.len() >= 2 {
                        format!("r{}", args[1].0)
                    } else {
                        "4LL".to_string()
                    };
                    let _ = writeln!(
                        out,
                        "    r{} = mora_fs_walk_parallel(&g_mora_sys_arena, r{}, {});",
                        dst.0, args[0].0, threads_expr
                    );
                }
                FsOpKind::Mmap => {
                    let _ = writeln!(out, "    r{} = mora_fs_mmap(r{});", dst.0, args[0].0);
                }
            },
            IrInstr::TermOp {
                dst,
                op,
                args,
                out_ty,
                ..
            } => match op {
                crate::ir::TermOpKind::IsTty => {
                    let _ = writeln!(out, "    r{} = mora_term_is_tty();", dst.0);
                }
                crate::ir::TermOpKind::Size => {
                    let _ = writeln!(out, "    r{} = mora_term_size();", dst.0);
                }
                crate::ir::TermOpKind::EnableRaw => {
                    let _ = writeln!(out, "    r{} = mora_term_enable_raw();", dst.0);
                }
                crate::ir::TermOpKind::DisableRaw => {
                    let _ = writeln!(out, "    mora_term_disable_raw();");
                }
                crate::ir::TermOpKind::EnterAltScreen => {
                    let _ = writeln!(out, "    mora_term_enter_alt_screen();");
                }
                crate::ir::TermOpKind::LeaveAltScreen => {
                    let _ = writeln!(out, "    mora_term_leave_alt_screen();");
                }
                crate::ir::TermOpKind::ReadEvent => {
                    let opt_ct = c_type_mode(out_ty, uses_autograd);
                    let _ = writeln!(
                        out,
                        "    {{ {} _opt = {{0}}; MoraMap _ev = {{NULL}}; if (mora_term_read_event_raw(&g_mora_sys_arena, r{}, &_ev)) {{ _opt.tag = 1u; _opt.val = _ev; }} else {{ _opt.tag = 0u; }} r{} = _opt; }}",
                        opt_ct, args[0].0, dst.0
                    );
                }
            },
            IrInstr::PtyOp {
                dst,
                op,
                args,
                out_ty,
                ..
            } => match op {
                crate::ir::PtyOpKind::Spawn => {
                let cols_e = if args.len() >= 3 {
                    format!("r{}", args[2].0)
                } else {
                    "80LL".to_string()
                };
                let rows_e = if args.len() == 4 {
                    format!("r{}", args[3].0)
                } else {
                    "24LL".to_string()
                };
                let _ = writeln!(
                    out,
                    "    r{} = mora_pty_spawn(r{}, r{}, {}, {});",
                    dst.0, args[0].0, args[1].0, cols_e, rows_e
                );
                }
                crate::ir::PtyOpKind::Read => {
                    let opt_ct = c_type_mode(out_ty, uses_autograd);
                let to_e = if args.len() == 3 {
                    format!("r{}", args[2].0)
                } else {
                    "0LL".to_string()
                };
                    let _ = writeln!(
                        out,
                        "    {{ {} _opt = {{0}}; MoraBytes _b = {{0}}; if (mora_pty_read_raw(r{}, r{}, {}, &_b)) {{ _opt.tag = 1u; _opt.val = _b; }} else {{ _opt.tag = 0u; }} r{} = _opt; }}",
                        opt_ct, args[0].0, args[1].0, to_e, dst.0
                    );
                }
                crate::ir::PtyOpKind::Write => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_pty_write(r{}, r{});",
                    dst.0, args[0].0, args[1].0
                );
                }
                crate::ir::PtyOpKind::WriteStr => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_pty_write_str(r{}, r{});",
                    dst.0, args[0].0, args[1].0
                );
                }
                crate::ir::PtyOpKind::Output => {
                    let _ = writeln!(out, "    r{} = mora_pty_output(r{});", dst.0, args[0].0);
                }
                crate::ir::PtyOpKind::Resize => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_pty_resize(r{}, r{}, r{});",
                    dst.0, args[0].0, args[1].0, args[2].0
                );
                }
                crate::ir::PtyOpKind::Pid => {
                    let _ = writeln!(out, "    r{} = mora_pty_pid(r{});", dst.0, args[0].0);
                }
                crate::ir::PtyOpKind::IsAlive => {
                    let _ = writeln!(out, "    r{} = mora_pty_is_alive(r{});", dst.0, args[0].0);
                }
                crate::ir::PtyOpKind::ChildPids => {
                    let _ = writeln!(out, "    r{} = mora_pty_child_pids(r{});", dst.0, args[0].0);
                }
                crate::ir::PtyOpKind::Wait => {
                let (has_to, to_e) = if args.len() == 2 {
                    ("true", format!("r{}", args[1].0))
                } else {
                    ("false", "0LL".to_string())
                };
                let _ = writeln!(
                    out,
                    "    r{} = mora_pty_wait(r{}, {}, {});",
                    dst.0, args[0].0, has_to, to_e
                );
                }
                crate::ir::PtyOpKind::Kill => {
                    let _ = writeln!(out, "    mora_pty_kill(r{});", args[0].0);
                }
                crate::ir::PtyOpKind::Close => {
                    let _ = writeln!(out, "    mora_pty_close(r{});", args[0].0);
                }
            },
        IrInstr::SysAiOp { dst, op, args, .. } => match op {
                crate::ir::SysAiOpKind::Hardware => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_sys_hardware(&g_mora_sys_arena);",
                    dst.0
                );
                }
                crate::ir::SysAiOpKind::SafetensorsReadHeader => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_safetensors_read_header(&g_mora_sys_arena, r{});",
                    dst.0, args[0].0
                );
                }
                crate::ir::SysAiOpKind::SafetensorsLoadBytes => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_safetensors_load_bytes(r{}, r{});",
                    dst.0, args[0].0, args[1].0
                );
                }
                crate::ir::SysAiOpKind::SafetensorsSave => {
                let _ = writeln!(
                    out,
                    "    mora_safetensors_save(r{}, r{}, r{}, r{});",
                    args[0].0, args[1].0, args[2].0, args[3].0
                );
                }
                crate::ir::SysAiOpKind::TokEncode => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_tok_encode(r{}, r{}, r{});",
                    dst.0, args[0].0, args[1].0, args[2].0
                );
                }
                crate::ir::SysAiOpKind::TokDecode => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_tok_decode(&g_mora_sys_arena, r{}, r{});",
                    dst.0, args[0].0, args[1].0
                );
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
            IrInstr::OsSignalChan { dst, signals, .. } => {
                let _ = writeln!(out, "    r{} = mora_os_signal_chan(r{});", dst.0, signals.0);
            }
        IrInstr::ProcSpawn {
            dst,
            cmd,
            args,
            env,
            ..
        } => {
                let (has_e, e_expr) = match env {
                    Some(er) => ("true", format!("r{}", er.0)),
                    None => ("false", "((MoraMap){0})".to_string()),
                };
                let _ = writeln!(
                    out,
                    "    r{} = mora_proc_spawn(r{}, r{}, {}, {});",
                    dst.0, cmd.0, args.0, has_e, e_expr
                );
            }
        IrInstr::ChildProcOp {
            dst, proc, op, arg, ..
        } => match op {
                crate::ir::ChildProcOpKind::Pid => {
                    let _ = writeln!(out, "    r{} = mora_child_pid(r{});", dst.0, proc.0);
                }
                crate::ir::ChildProcOpKind::IsAlive => {
                    let _ = writeln!(out, "    r{} = mora_child_is_alive(r{});", dst.0, proc.0);
                }
                crate::ir::ChildProcOpKind::Write | crate::ir::ChildProcOpKind::WriteLine => {
                    let nl = matches!(op, crate::ir::ChildProcOpKind::WriteLine);
                    let _ = writeln!(
                        out,
                        "    mora_child_write(r{}, r{}, {});",
                        proc.0,
                        arg.expect("child write arg").0,
                        nl
                    );
                }
                crate::ir::ChildProcOpKind::CloseStdin => {
                    let _ = writeln!(out, "    mora_child_close_stdin(r{});", proc.0);
                }
                crate::ir::ChildProcOpKind::ReadLine
                | crate::ir::ChildProcOpKind::ReadStderrLine
                | crate::ir::ChildProcOpKind::TryReadLine => {
                    let is_err = matches!(op, crate::ir::ChildProcOpKind::ReadStderrLine);
                    let try_only = matches!(op, crate::ir::ChildProcOpKind::TryReadLine);
                    let (has_t, t_expr) = match arg {
                        Some(tr) => ("true", format!("r{}", tr.0)),
                        None => ("false", "0LL".to_string()),
                    };
                    let opt_ct = crate::codegen_native::sys_types::c_type_mode(
                        &crate::ir::IrType::Option(Box::new(crate::ir::IrType::Str)),
                        uses_autograd,
                    );
                    let _ = writeln!(
                        out,
                        "    {{ {} _cpopt = {{0}}; bool _cpok = false; const char *_cpv = mora_child_read_line_raw(&g_mora_sys_arena, r{}, {}, {}, {}, {}, &_cpok); if (_cpok) {{ _cpopt.tag = 1u; _cpopt.val = _cpv; }} r{} = _cpopt; }}",
                        opt_ct, proc.0, is_err, has_t, t_expr, try_only, dst.0
                    );
                }
                crate::ir::ChildProcOpKind::Wait => {
                    let (has_t, t_expr) = match arg {
                        Some(tr) => ("true", format!("r{}", tr.0)),
                        None => ("false", "0LL".to_string()),
                    };
                    let _ = writeln!(
                        out,
                        "    r{} = mora_child_wait(r{}, {}, {});",
                        dst.0, proc.0, has_t, t_expr
                    );
                }
                crate::ir::ChildProcOpKind::Kill => {
                    let _ = writeln!(out, "    mora_child_kill(r{});", proc.0);
                }
            },
        IrInstr::ProcRun {
            dst,
            cmd,
            args,
            env,
            ..
        } => {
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
                IrType::F64 => {
                let _ = writeln!(out, "    fprintf(stderr, \"%.16g\\n\", r{});", src.0);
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
                IrType::Ptr => {
                    let _ = writeln!(
                        out,
                        "    if (!r{}) fprintf(stderr, \"null\\n\"); else fprintf(stderr, \"0x%llx\\n\", (unsigned long long)(uintptr_t)r{});",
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
                        "    {{ MoraStrBuf _sb; mora_sb_init(&_sb); mora_fmt_{}(&_sb, r{}, false); fprintf(stderr, \"%s\\n\", mora_sb_finish(&g_mora_sys_arena, &_sb)); }}",
                        m, src.0
                    );
                }
                IrType::Fn(_, _) => {
                    let _ = writeln!(out, "    fprintf(stderr, \"<fn>\\n\");");
                }
            },
            IrInstr::IoReadLine { dst, .. } => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_io_read_line(&g_mora_sys_arena);",
                    dst.0
                );
            }
            IrInstr::IoReadExact { dst, len, .. } => {
                let opt_ct = crate::codegen_native::sys_types::c_type_mode(
                    &crate::ir::IrType::Option(Box::new(crate::ir::IrType::Bytes)),
                    uses_autograd,
                );
                let _ = writeln!(
                    out,
                    "    {{ {} _iopt = {{0}}; bool _iok = false; MoraBytes _iv = mora_io_read_exact(r{}, &_iok); if (_iok) {{ _iopt.tag = 1u; _iopt.val = _iv; }} r{} = _iopt; }}",
                    opt_ct, len.0, dst.0
                );
            }
            IrInstr::IoWriteBytes { dst, data } => {
            let _ = writeln!(out, "    r{} = mora_io_write_bytes(r{});", dst.0, data.0);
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
            IrInstr::MathOp { dst, op, args, .. } => {
                let expr = match op {
                    crate::ir::MathOpKind::Pi => "3.14159265f".to_string(),
                    crate::ir::MathOpKind::E => "2.71828183f".to_string(),
                    crate::ir::MathOpKind::Sin => format!("sinf({})", f_arg(args[0])),
                    crate::ir::MathOpKind::Cos => format!("cosf({})", f_arg(args[0])),
                    crate::ir::MathOpKind::Tan => format!("tanf({})", f_arg(args[0])),
                    crate::ir::MathOpKind::Asin => format!("asinf({})", f_arg(args[0])),
                    crate::ir::MathOpKind::Acos => format!("acosf({})", f_arg(args[0])),
                    crate::ir::MathOpKind::Atan => format!("atanf({})", f_arg(args[0])),
                crate::ir::MathOpKind::Atan2 => {
                    format!("atan2f({}, {})", f_arg(args[0]), f_arg(args[1]))
                }
                    crate::ir::MathOpKind::Sqrt => format!("sqrtf({})", f_arg(args[0])),
                crate::ir::MathOpKind::Pow => {
                    format!("powf({}, {})", f_arg(args[0]), f_arg(args[1]))
                }
                    crate::ir::MathOpKind::Floor => format!("floorf({})", f_arg(args[0])),
                    crate::ir::MathOpKind::Ceil => format!("ceilf({})", f_arg(args[0])),
                    crate::ir::MathOpKind::Round => format!("roundf({})", f_arg(args[0])),
                    crate::ir::MathOpKind::Abs => format!("fabsf({})", f_arg(args[0])),
                    crate::ir::MathOpKind::Exp => format!("expf({})", f_arg(args[0])),
                    crate::ir::MathOpKind::Ln => format!("logf({})", f_arg(args[0])),
                crate::ir::MathOpKind::Min => {
                    format!("fminf({}, {})", f_arg(args[0]), f_arg(args[1]))
                }
                crate::ir::MathOpKind::Max => {
                    format!("fmaxf({}, {})", f_arg(args[0]), f_arg(args[1]))
                }
                    crate::ir::MathOpKind::Clamp => {
                        let x = f_arg(args[0]);
                        let lo = f_arg(args[1]);
                        let hi = f_arg(args[2]);
                    format!(
                        "fminf(fmaxf({}, fminf({}, {})), fmaxf({}, {}))",
                        x, lo, hi, lo, hi
                    )
                    }
                };
                if uses_autograd {
                    if matches!(op, crate::ir::MathOpKind::Sqrt) {
                        let _ = writeln!(out, "    r{} = mora_ag_sqrt(r{});", dst.0, args[0].0);
                    } else {
                        let _ = writeln!(out, "    r{} = (MoraAgFloat){{ {}, -1, 0u }};", dst.0, expr);
                    }
                } else {
                    let _ = writeln!(out, "    r{} = {};", dst.0, expr);
                }
            }
            IrInstr::CryptoOp { dst, op, args, .. } => match op {
                crate::ir::CryptoOpKind::Sha256 => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_sha256(&g_mora_sys_arena, r{});",
                        dst.0, args[0].0
                    );
                }
                crate::ir::CryptoOpKind::Keccak256 => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_keccak256(&g_mora_sys_arena, r{});",
                        dst.0, args[0].0
                    );
                }
                crate::ir::CryptoOpKind::Sha1 => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_sha1(&g_mora_sys_arena, r{});",
                        dst.0, args[0].0
                    );
                }
                crate::ir::CryptoOpKind::HmacSha256 => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_hmac_sha256(&g_mora_sys_arena, r{}, r{});",
                        dst.0, args[0].0, args[1].0
                    );
                }
                crate::ir::CryptoOpKind::JwtSign => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_jwt_sign(&g_mora_sys_arena, r{}, r{});",
                        dst.0, args[0].0, args[1].0
                    );
                }
                crate::ir::CryptoOpKind::JwtVerify => {
                    let opt_ct = crate::codegen_native::sys_types::c_type_mode(
                        &crate::ir::IrType::Option(Box::new(crate::ir::IrType::Str)),
                        uses_autograd,
                    );
                    let _ = writeln!(
                        out,
                        "    {{ {} _jopt = {{0}}; bool _jok = false; const char *_jv = mora_crypto_jwt_verify_raw(&g_mora_sys_arena, r{}, r{}, &_jok); if (_jok) {{ _jopt.tag = 1u; _jopt.val = _jv; }} r{} = _jopt; }}",
                        opt_ct, args[0].0, args[1].0, dst.0
                    );
                }
                crate::ir::CryptoOpKind::AesGcmEncrypt => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_aes_gcm_encrypt(r{}, r{}, r{}, r{});",
                        dst.0, args[0].0, args[1].0, args[2].0, args[3].0
                    );
                }
                crate::ir::CryptoOpKind::AesGcmDecrypt => {
                    let opt_ct = crate::codegen_native::sys_types::c_type_mode(
                        &crate::ir::IrType::Option(Box::new(crate::ir::IrType::Bytes)),
                        uses_autograd,
                    );
                    let _ = writeln!(
                        out,
                        "    {{ {} _aopt = {{0}}; bool _aok = false; MoraBytes _av = mora_crypto_aes_gcm_decrypt_raw(r{}, r{}, r{}, r{}, &_aok); if (_aok) {{ _aopt.tag = 1u; _aopt.val = _av; }} r{} = _aopt; }}",
                        opt_ct, args[0].0, args[1].0, args[2].0, args[3].0, dst.0
                    );
                }
                crate::ir::CryptoOpKind::AesCbcEncrypt => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_aes_cbc_encrypt(r{}, r{}, r{});",
                        dst.0, args[0].0, args[1].0, args[2].0
                    );
                }
                crate::ir::CryptoOpKind::AesCfb8Encrypt => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_aes_cfb8_encrypt(r{}, r{}, r{});",
                        dst.0, args[0].0, args[1].0, args[2].0
                    );
                }
                crate::ir::CryptoOpKind::AesCfb8Decrypt => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_aes_cfb8_decrypt(r{}, r{}, r{});",
                        dst.0, args[0].0, args[1].0, args[2].0
                    );
                }
                crate::ir::CryptoOpKind::AesCbcDecrypt => {
                    let opt_ct = crate::codegen_native::sys_types::c_type_mode(
                        &crate::ir::IrType::Option(Box::new(crate::ir::IrType::Bytes)),
                        uses_autograd,
                    );
                    let _ = writeln!(
                        out,
                        "    {{ {} _copt = {{0}}; bool _cok = false; MoraBytes _cv = mora_crypto_aes_cbc_decrypt_raw(r{}, r{}, r{}, &_cok); if (_cok) {{ _copt.tag = 1u; _copt.val = _cv; }} r{} = _copt; }}",
                        opt_ct, args[0].0, args[1].0, args[2].0, dst.0
                    );
                }
                crate::ir::CryptoOpKind::HkdfSha256 => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_hkdf_sha256(r{}, r{}, r{}, r{});",
                        dst.0, args[0].0, args[1].0, args[2].0, args[3].0
                    );
                }
                crate::ir::CryptoOpKind::Sha256Bytes => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_sha256_bytes(r{});",
                        dst.0, args[0].0
                    );
                }
                crate::ir::CryptoOpKind::HmacSha256Bytes => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_hmac_sha256_bytes(r{}, r{});",
                        dst.0, args[0].0, args[1].0
                    );
                }
                crate::ir::CryptoOpKind::Blake2b => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_blake2b(r{}, r{}, r{}, r{});",
                        dst.0, args[0].0, args[1].0, args[2].0, args[3].0
                    );
                }
                crate::ir::CryptoOpKind::Pbkdf2Sha256 => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_pbkdf2_sha256(r{}, r{}, r{}, r{});",
                        dst.0, args[0].0, args[1].0, args[2].0, args[3].0
                    );
                }
                crate::ir::CryptoOpKind::Scrypt => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_scrypt(r{}, r{}, r{}, r{}, r{}, r{});",
                        dst.0, args[0].0, args[1].0, args[2].0, args[3].0, args[4].0, args[5].0
                    );
                }
                crate::ir::CryptoOpKind::Argon2id => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_argon2id(r{}, r{}, r{}, r{}, r{}, r{});",
                        dst.0, args[0].0, args[1].0, args[2].0, args[3].0, args[4].0, args[5].0
                    );
                }
                crate::ir::CryptoOpKind::P256Keypair => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_p256_keypair(&g_mora_sys_arena);",
                        dst.0
                    );
                }
                crate::ir::CryptoOpKind::P256Sign => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_p256_sign(r{}, r{});",
                        dst.0, args[0].0, args[1].0
                    );
                }
                crate::ir::CryptoOpKind::P256Verify => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_p256_verify(r{}, r{}, r{});",
                        dst.0, args[0].0, args[1].0, args[2].0
                    );
                }
                crate::ir::CryptoOpKind::P256Ecdh => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_p256_ecdh(r{}, r{});",
                        dst.0, args[0].0, args[1].0
                    );
                }
                crate::ir::CryptoOpKind::P256PubValid => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_p256_pub_valid(r{});",
                        dst.0, args[0].0
                    );
                }
                crate::ir::CryptoOpKind::X25519Keypair => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_x25519_keypair(&g_mora_sys_arena);",
                        dst.0
                    );
                }
                crate::ir::CryptoOpKind::X25519Dh => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_crypto_x25519_dh(r{}, r{});",
                        dst.0, args[0].0, args[1].0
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
            IrInstr::RegexOp { dst, op, args, .. } => match op {
                crate::ir::RegexOpKind::IsMatch => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_regex_is_match(r{}, r{});",
                        dst.0, args[0].0, args[1].0
                    );
                }
                crate::ir::RegexOpKind::Find => {
                    let opt_ct = crate::codegen_native::sys_types::c_type_mode(
                        &crate::ir::IrType::Option(Box::new(crate::ir::IrType::Str)),
                        uses_autograd,
                    );
                    let _ = writeln!(
                        out,
                        "    {{ {} _ropt = {{0}}; bool _rf = false; const char *_rv = mora_regex_find_raw(&g_mora_sys_arena, r{}, r{}, &_rf); if (_rf) {{ _ropt.tag = 1u; _ropt.val = _rv; }} r{} = _ropt; }}",
                        opt_ct, args[0].0, args[1].0, dst.0
                    );
                }
                crate::ir::RegexOpKind::FindAll => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_regex_find_all(&g_mora_sys_arena, r{}, r{});",
                        dst.0, args[0].0, args[1].0
                    );
                }
                crate::ir::RegexOpKind::Replace => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_regex_replace(&g_mora_sys_arena, r{}, r{}, r{});",
                        dst.0, args[0].0, args[1].0, args[2].0
                    );
                }
                crate::ir::RegexOpKind::Captures => {
                    let opt_ct = crate::codegen_native::sys_types::c_type_mode(
                        &crate::ir::IrType::Option(Box::new(crate::ir::IrType::List(Box::new(
                            crate::ir::IrType::Str,
                        )))),
                        uses_autograd,
                    );
                    let _ = writeln!(
                        out,
                        "    {{ {} _copt = {{0}}; bool _cf = false; MoraList _cv = mora_regex_captures_raw(&g_mora_sys_arena, r{}, r{}, &_cf); if (_cf) {{ _copt.tag = 1u; _copt.val = _cv; }} r{} = _copt; }}",
                        opt_ct, args[0].0, args[1].0, dst.0
                    );
                }
            },
            IrInstr::ArchiveOp { dst, op, arg, .. } => match op {
                crate::ir::ArchiveOpKind::GzipCompress => {
                    let _ = writeln!(out, "    r{} = mora_gzip_compress(r{});", dst.0, arg.0);
                }
                crate::ir::ArchiveOpKind::GzipDecompress => {
                    let _ = writeln!(out, "    r{} = mora_gzip_decompress(r{});", dst.0, arg.0);
                }
                crate::ir::ArchiveOpKind::ZipCreate => {
                    let _ = writeln!(out, "    r{} = mora_zip_create(r{});", dst.0, arg.0);
                }
                crate::ir::ArchiveOpKind::ZipExtract => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_zip_extract(&g_mora_sys_arena, r{});",
                        dst.0, arg.0
                    );
                }
                crate::ir::ArchiveOpKind::ZipList => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_zip_list(&g_mora_sys_arena, r{});",
                        dst.0, arg.0
                    );
                }
            },
        IrInstr::FfiOp {
            dst,
            op,
            arg,
            arg2,
            arg3,
        } => {
            match op {
                crate::ir::FfiOpKind::Null => {
                    let _ = writeln!(out, "    r{} = NULL;", dst.0);
                }
                crate::ir::FfiOpKind::IsNull => {
                    let r = arg.expect("ffi.is_null arg");
                    let _ = writeln!(out, "    r{} = (r{} == NULL);", dst.0, r.0);
                }
                crate::ir::FfiOpKind::ToInt => {
                    let r = arg.expect("ffi.to_int arg");
                    let _ = writeln!(out, "    r{} = (int64_t)(intptr_t)(r{});", dst.0, r.0);
                }
                crate::ir::FfiOpKind::FromInt => {
                    let r = arg.expect("ffi.from_int arg");
                    let _ = writeln!(out, "    r{} = (void *)(intptr_t)(r{});", dst.0, r.0);
                }
                crate::ir::FfiOpKind::DlOpen => {
                    let r = arg.expect("ffi.dlopen arg");
                    let _ = writeln!(out, "    r{} = mora_ffi_dlopen(r{});", dst.0, r.0);
                }
                crate::ir::FfiOpKind::DlSym => {
                    let r1 = arg.expect("ffi.dlsym arg1");
                    let r2 = arg2.expect("ffi.dlsym arg2");
                    let _ = writeln!(
                        out,
                        "    r{} = mora_ffi_dlsym(r{}, r{});",
                        dst.0, r1.0, r2.0
                    );
                }
                crate::ir::FfiOpKind::DlClose => {
                    let r = arg.expect("ffi.dlclose arg");
                    let _ = writeln!(out, "    mora_ffi_dlclose(r{});", r.0);
                }
                crate::ir::FfiOpKind::BytesPtr => {
                    let r = arg.expect("ffi.bytes_ptr arg");
                    let _ = writeln!(out, "    r{} = mora_ffi_bytes_ptr(r{});", dst.0, r.0);
                }
                crate::ir::FfiOpKind::BytesFromPtr => {
                    let r1 = arg.expect("ffi.bytes_from_ptr arg1");
                    let r2 = arg2.expect("ffi.bytes_from_ptr arg2");
                    let _ = writeln!(
                        out,
                        "    r{} = mora_ffi_bytes_from_ptr(r{}, r{});",
                        dst.0, r1.0, r2.0
                    );
                }
                crate::ir::FfiOpKind::Alloc => {
                    let r = arg.expect("ffi.alloc arg");
                    let _ = writeln!(
                        out,
                        "    r{} = (r{} > 0) ? calloc(1, (size_t)r{}) : NULL;",
                        dst.0, r.0, r.0
                    );
                }
                crate::ir::FfiOpKind::Free => {
                    let r = arg.expect("ffi.free arg");
                    let _ = writeln!(out, "    free(r{});", r.0);
                }
                crate::ir::FfiOpKind::ReadI64 => {
                    let r1 = arg.expect("ffi.read_i64 ptr");
                    let r2 = arg2.expect("ffi.read_i64 off");
                    let _ = writeln!(out, "    {{ int64_t _fv = 0; if (r{} && r{} >= 0) memcpy(&_fv, (const uint8_t *)r{} + r{}, sizeof(int64_t)); r{} = _fv; }}", r1.0, r2.0, r1.0, r2.0, dst.0);
                }
                crate::ir::FfiOpKind::WriteI64 => {
                    let r1 = arg.expect("ffi.write_i64 ptr");
                    let r2 = arg2.expect("ffi.write_i64 off");
                    let r3 = arg3.expect("ffi.write_i64 val");
                    let _ = writeln!(out, "    if (r{} && r{} >= 0) memcpy((uint8_t *)r{} + r{}, &r{}, sizeof(int64_t));", r1.0, r2.0, r1.0, r2.0, r3.0);
                }
                crate::ir::FfiOpKind::ReadF32 => {
                    let r1 = arg.expect("ffi.read_f32 ptr");
                    let r2 = arg2.expect("ffi.read_f32 off");
                    if uses_autograd {
                        let _ = writeln!(out, "    {{ float _fv = 0.0f; if (r{} && r{} >= 0) memcpy(&_fv, (const uint8_t *)r{} + r{}, sizeof(float)); r{} = (MoraAgF32){{ _fv, 0.0f, -1, false }}; }}", r1.0, r2.0, r1.0, r2.0, dst.0);
                    } else {
                        let _ = writeln!(out, "    {{ float _fv = 0.0f; if (r{} && r{} >= 0) memcpy(&_fv, (const uint8_t *)r{} + r{}, sizeof(float)); r{} = _fv; }}", r1.0, r2.0, r1.0, r2.0, dst.0);
                    }
                }
                crate::ir::FfiOpKind::WriteF32 => {
                    let r1 = arg.expect("ffi.write_f32 ptr");
                    let r2 = arg2.expect("ffi.write_f32 off");
                    let r3 = arg3.expect("ffi.write_f32 val");
                    let fv = f_arg(r3);
                    let _ = writeln!(out, "    {{ float _fv = {}; if (r{} && r{} >= 0) memcpy((uint8_t *)r{} + r{}, &_fv, sizeof(float)); }}", fv, r1.0, r2.0, r1.0, r2.0);
                }
                crate::ir::FfiOpKind::ReadU32 => {
                    let r1 = arg.expect("ffi.read_u32 ptr");
                    let r2 = arg2.expect("ffi.read_u32 off");
                    let _ = writeln!(out, "    {{ uint32_t _fv = 0u; if (r{} && r{} >= 0) memcpy(&_fv, (const uint8_t *)r{} + r{}, sizeof(uint32_t)); r{} = (int64_t)_fv; }}", r1.0, r2.0, r1.0, r2.0, dst.0);
                }
                crate::ir::FfiOpKind::WriteU32 => {
                    let r1 = arg.expect("ffi.write_u32 ptr");
                    let r2 = arg2.expect("ffi.write_u32 off");
                    let r3 = arg3.expect("ffi.write_u32 val");
                    let _ = writeln!(out, "    {{ uint32_t _fv = (uint32_t)r{}; if (r{} && r{} >= 0) memcpy((uint8_t *)r{} + r{}, &_fv, sizeof(uint32_t)); }}", r3.0, r1.0, r2.0, r1.0, r2.0);
                }
                crate::ir::FfiOpKind::ReadU8 => {
                    let r1 = arg.expect("ffi.read_u8 ptr");
                    let r2 = arg2.expect("ffi.read_u8 off");
                    let _ = writeln!(out, "    {{ uint8_t _fv = 0u; if (r{} && r{} >= 0) _fv = *((const uint8_t *)r{} + r{}); r{} = (int64_t)_fv; }}", r1.0, r2.0, r1.0, r2.0, dst.0);
                }
                crate::ir::FfiOpKind::WriteU8 => {
                    let r1 = arg.expect("ffi.write_u8 ptr");
                    let r2 = arg2.expect("ffi.write_u8 off");
                    let r3 = arg3.expect("ffi.write_u8 val");
                    let _ = writeln!(
                        out,
                        "    if (r{} && r{} >= 0) *((uint8_t *)r{} + r{}) = (uint8_t)r{};",
                        r1.0, r2.0, r1.0, r2.0, r3.0
                    );
                }
                crate::ir::FfiOpKind::ReadPtr => {
                    let r1 = arg.expect("ffi.read_ptr ptr");
                    let r2 = arg2.expect("ffi.read_ptr off");
                    let _ = writeln!(out, "    {{ void *_fp = NULL; if (r{} && r{} >= 0) memcpy(&_fp, (const uint8_t *)r{} + r{}, sizeof(void *)); r{} = _fp; }}", r1.0, r2.0, r1.0, r2.0, dst.0);
                }
                crate::ir::FfiOpKind::WritePtr => {
                    let r1 = arg.expect("ffi.write_ptr ptr");
                    let r2 = arg2.expect("ffi.write_ptr off");
                    let r3 = arg3.expect("ffi.write_ptr val");
                    let _ = writeln!(out, "    if (r{} && r{} >= 0) memcpy((uint8_t *)r{} + r{}, &r{}, sizeof(void *));", r1.0, r2.0, r1.0, r2.0, r3.0);
                }
            }
        }
            IrInstr::FfiCallback {
                dst,
                func: cb_fn,
                params,
                ret_ty,
            } => {
                let c_params = if params.is_empty() {
                    "void".to_string()
                } else {
                    params.iter().map(c_type).collect::<Vec<_>>().join(", ")
                };
                let _ = writeln!(
                    out,
                    "    {{ union {{ {} (*f)({}); void *p; }} _cb; _cb.f = mora_cb_{}; r{} = _cb.p; }}",
                    c_type(ret_ty),
                    c_params,
                    cb_fn,
                    dst.0
                );
            }
        IrInstr::HttpQueryParam {
            dst, query, key, ..
        } => {
            let opt_ct = c_type_mode(&IrType::Option(Box::new(IrType::Str)), uses_autograd);
                let _ = writeln!(
                    out,
                    "    {{ bool _found = false; const char *_v = mora_http_query_param_raw(&g_mora_sys_arena, r{}, r{}, &_found); r{} = _found ? ({}){{ .tag = 1u, .val = _v }} : ({}){{ .tag = 0u }}; }}",
                    query.0, key.0, dst.0, opt_ct, opt_ct
                );
            }
            IrInstr::HttpBinaryOp { dst, op, args, .. } => match op {
                crate::ir::HttpBinaryOpKind::Download => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_http_download(&g_mora_sys_arena, r{}, r{}, r{}, r{});",
                        dst.0, args[0].0, args[1].0, args[2].0, args[3].0
                    );
                }
                crate::ir::HttpBinaryOpKind::GetBytes => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_http_get_bytes(&g_mora_sys_arena, r{}, r{});",
                        dst.0, args[0].0, args[1].0
                    );
                }
                crate::ir::HttpBinaryOpKind::PostBytes => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_http_post_bytes(&g_mora_sys_arena, r{}, r{}, r{}, r{});",
                        dst.0, args[0].0, args[1].0, args[2].0, args[3].0
                    );
                }
                crate::ir::HttpBinaryOpKind::MultipartEncode => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_http_multipart_encode(&g_mora_sys_arena, r{}, r{}, r{});",
                        dst.0, args[0].0, args[1].0, args[2].0
                    );
                }
                crate::ir::HttpBinaryOpKind::MultipartParse => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_http_multipart_parse(&g_mora_sys_arena, r{}, r{});",
                        dst.0, args[0].0, args[1].0
                    );
                }
                crate::ir::HttpBinaryOpKind::Sse => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_http_sse(&g_mora_sys_arena, r{}, r{}, r{}, r{}, r{});",
                        dst.0, args[0].0, args[1].0, args[2].0, args[3].0, args[4].0
                    );
                }
                crate::ir::HttpBinaryOpKind::RequestEx => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_http_request_ex(&g_mora_sys_arena, r{}, r{}, r{}, r{}, r{});",
                        dst.0, args[0].0, args[1].0, args[2].0, args[3].0, args[4].0
                    );
                }
                crate::ir::HttpBinaryOpKind::ParseCookies => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_http_parse_cookies(&g_mora_sys_arena, r{});",
                        dst.0, args[0].0
                    );
                }
                crate::ir::HttpBinaryOpKind::CookieHeader => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_http_cookie_header(&g_mora_sys_arena, r{});",
                        dst.0, args[0].0
                    );
                }
            },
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
            IrInstr::ConfigToJson {
                dst, format, raw, ..
            } => {
                let fn_name = match format {
                    crate::ir::ConfigFormat::Toml => "mora_toml_to_json",
                    crate::ir::ConfigFormat::Yaml => "mora_yaml_to_json",
                };
                let _ = writeln!(
                    out,
                    "    r{} = {}(&g_mora_sys_arena, r{});",
                    dst.0, fn_name, raw.0
                );
            }
            IrInstr::JsonParse {
                dst,
                raw,
                target_ty,
                try_mode: true,
                ..
            } => {
                let res_ct = c_type_mode(
                    &IrType::Result(Box::new(target_ty.clone()), Box::new(IrType::Str)),
                    uses_autograd,
                );
                let val_ct = c_type_mode(target_ty, uses_autograd);
                let _ = writeln!(
                    out,
                    "    {{ bool _oc = g_mora_json_catch; jmp_buf _oj; memcpy(&_oj, &g_mora_json_jmp, sizeof(jmp_buf)); {rc} _res = {{0}}; {vc} _val; memset(&_val, 0, sizeof(_val)); g_mora_json_catch = true; if (setjmp(g_mora_json_jmp) == 0) {{ MoraJsonCur _cur = {{ r{raw} ? r{raw} : \"\" }}; _val = mora_json_read_{m}(&_cur, &g_mora_sys_arena); mora_json_ws(&_cur); if (*_cur.p != '\\0') mora_json_fail(\"json: karakter sisa tidak valid\"); _res.tag = 0u; _res.u.ok = _val; }} else {{ _res.tag = 1u; _res.u.err = g_mora_json_err_msg; }} g_mora_json_catch = _oc; memcpy(&g_mora_json_jmp, &_oj, sizeof(jmp_buf)); r{dst} = _res; }}",
                    rc = res_ct,
                    vc = val_ct,
                    raw = raw.0,
                    m = ir_type_mangle(target_ty),
                    dst = dst.0
                );
            }
            IrInstr::JsonParse {
                dst,
                raw,
                target_ty,
                expected_dims,
                ..
        } => match target_ty {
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
        },
            IrInstr::DbOp {
                dst,
                op,
                args,
                schema,
                out_ty,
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
                crate::ir::DbOpKind::TryExec | crate::ir::DbOpKind::TryExecParams => {
                    let ct = c_type_mode(out_ty, uses_autograd);
                    let call = if matches!(op, crate::ir::DbOpKind::TryExec) {
                        format!("mora_db_try_exec(r{}, r{}, &_n)", args[0].0, args[1].0)
                    } else {
                        format!("mora_db_try_exec_params(r{}, r{}, r{}, &_n)", args[0].0, args[1].0, args[2].0)
                    };
                    let _ = writeln!(
                        out,
                        "    {{ {} _res = {{0}}; int64_t _n = 0; const char *_e = {}; if (_e) {{ _res.tag = 1u; _res.u.err = _e; }} else {{ _res.tag = 0u; _res.u.ok = _n; }} r{} = _res; }}",
                        ct, call, dst.0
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
            IrInstr::HttpHeaderGet { dst, src, name, all, .. } => {
                if *all {
                    let _ = writeln!(
                        out,
                        "    {{ bool _hf = false; const char *_hv = mora_http_header_get(&g_mora_sys_arena, r{}.f_headers, r{}, &_hf); r{} = _hf ? mora_str_split(&g_mora_sys_arena, _hv, \"\\n\") : mora_list_new(sizeof(const char *), 0); }}",
                        src.0, name.0, dst.0
                    );
                } else {
                    let _ = writeln!(
                        out,
                        "    {{ bool _hf = false; r{} = mora_http_header_get(&g_mora_sys_arena, r{}.f_headers, r{}, &_hf); (void)_hf; }}",
                        dst.0, src.0, name.0
                    );
                }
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
            IrInstr::HttpSseResponse {
                dst,
                events,
                status,
                headers,
                ..
            } => {
                let st_expr = status
                    .map(|r| format!("r{}", r.0))
                    .unwrap_or_else(|| "200".to_string());
                let (hdr_expr, has_hdr) = if let Some(hr) = headers {
                    (format!("r{}", hr.0), "true")
                } else {
                    ("(MoraMap){NULL}".to_string(), "false")
                };
                let _ = writeln!(
                    out,
                    "    r{} = mora_http_sse_response(&g_mora_sys_arena, r{}, {}, {}, {});",
                    dst.0, events.0, st_expr, hdr_expr, has_hdr
                );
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
            IrInstr::BytesOp { dst, op, args, .. } => match op {
                crate::ir::BytesOpKind::Alloc => {
                    let _ = writeln!(out, "    r{} = mora_bytes_alloc(r{});", dst.0, args[0].0);
                }
                crate::ir::BytesOpKind::FromStr => {
                    let _ = writeln!(out, "    r{} = mora_bytes_from_str(r{});", dst.0, args[0].0);
                }
                crate::ir::BytesOpKind::FromList => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_bytes_from_list(r{});",
                    dst.0, args[0].0
                );
                }
                crate::ir::BytesOpKind::FromHex => {
                    let _ = writeln!(out, "    r{} = mora_bytes_from_hex(r{});", dst.0, args[0].0);
                }
                crate::ir::BytesOpKind::FromBase64 => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_bytes_from_base64(r{}, false);",
                        dst.0, args[0].0
                    );
                }
                crate::ir::BytesOpKind::FromBase64Url => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_bytes_from_base64(r{}, true);",
                        dst.0, args[0].0
                    );
                }
                crate::ir::BytesOpKind::Len => {
                    let _ = writeln!(out, "    r{} = mora_bytes_len(r{});", dst.0, args[0].0);
                }
                crate::ir::BytesOpKind::Index => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_bytes_index(r{}, r{});",
                        dst.0, args[0].0, args[1].0
                    );
                }
                crate::ir::BytesOpKind::Get => {
                let opt_ct = c_type_mode(&IrType::Option(Box::new(IrType::I64)), uses_autograd);
                    let _ = writeln!(
                        out,
                        "    {{ {} _bopt = {{0}}; int64_t _bv = 0; if (mora_bytes_try_get(r{}, r{}, &_bv)) {{ _bopt.tag = 1u; _bopt.val = _bv; }} r{} = _bopt; }}",
                        opt_ct, args[0].0, args[1].0, dst.0
                    );
                }
                crate::ir::BytesOpKind::Slice => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_bytes_slice(r{}, r{}, r{});",
                        dst.0, args[0].0, args[1].0, args[2].0
                    );
                }
                crate::ir::BytesOpKind::Concat => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_bytes_concat(r{}, r{});",
                        dst.0, args[0].0, args[1].0
                    );
                }
                crate::ir::BytesOpKind::ToStr => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_bytes_to_str(&g_mora_sys_arena, r{});",
                        dst.0, args[0].0
                    );
                }
                crate::ir::BytesOpKind::ToHex => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_bytes_to_hex(&g_mora_sys_arena, r{});",
                        dst.0, args[0].0
                    );
                }
                crate::ir::BytesOpKind::ToBase64 => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_bytes_to_base64(&g_mora_sys_arena, r{}, false);",
                        dst.0, args[0].0
                    );
                }
                crate::ir::BytesOpKind::ToBase64Url => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_bytes_to_base64(&g_mora_sys_arena, r{}, true);",
                        dst.0, args[0].0
                    );
                }
                crate::ir::BytesOpKind::WriteVarint => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_bytes_write_varint(r{});",
                    dst.0, args[0].0
                );
                }
                crate::ir::BytesOpKind::WriteVarlong => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_bytes_write_varlong(r{});",
                    dst.0, args[0].0
                );
                }
                crate::ir::BytesOpKind::ReadVarint => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_bytes_read_varint(r{}, r{});",
                    dst.0, args[0].0, args[1].0
                );
                }
                crate::ir::BytesOpKind::ReadVarlong => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_bytes_read_varlong(r{}, r{});",
                    dst.0, args[0].0, args[1].0
                );
                }
                crate::ir::BytesOpKind::ReadU8 => {
                    let _ = writeln!(out, "    r{} = mora_bytes_read_u8(r{}, r{});", dst.0, args[0].0, args[1].0);
                }
                crate::ir::BytesOpKind::ReadU16Le => {
                    let _ = writeln!(out, "    r{} = mora_bytes_read_u16_le(r{}, r{});", dst.0, args[0].0, args[1].0);
                }
                crate::ir::BytesOpKind::ReadU16Be => {
                    let _ = writeln!(out, "    r{} = mora_bytes_read_u16_be(r{}, r{});", dst.0, args[0].0, args[1].0);
                }
                crate::ir::BytesOpKind::ReadU32Le => {
                    let _ = writeln!(out, "    r{} = mora_bytes_read_u32_le(r{}, r{});", dst.0, args[0].0, args[1].0);
                }
                crate::ir::BytesOpKind::ReadU32Be => {
                    let _ = writeln!(out, "    r{} = mora_bytes_read_u32_be(r{}, r{});", dst.0, args[0].0, args[1].0);
                }
                crate::ir::BytesOpKind::ReadU64Le => {
                    let _ = writeln!(out, "    r{} = mora_bytes_read_u64_le(r{}, r{});", dst.0, args[0].0, args[1].0);
                }
                crate::ir::BytesOpKind::ReadU64Be => {
                    let _ = writeln!(out, "    r{} = mora_bytes_read_u64_be(r{}, r{});", dst.0, args[0].0, args[1].0);
                }
                crate::ir::BytesOpKind::WriteU16Le => {
                    let _ = writeln!(out, "    r{} = mora_bytes_write_u16_le(r{});", dst.0, args[0].0);
                }
                crate::ir::BytesOpKind::WriteU16Be => {
                    let _ = writeln!(out, "    r{} = mora_bytes_write_u16_be(r{});", dst.0, args[0].0);
                }
                crate::ir::BytesOpKind::WriteU32Le => {
                    let _ = writeln!(out, "    r{} = mora_bytes_write_u32_le(r{});", dst.0, args[0].0);
                }
                crate::ir::BytesOpKind::WriteU32Be => {
                    let _ = writeln!(out, "    r{} = mora_bytes_write_u32_be(r{});", dst.0, args[0].0);
                }
                crate::ir::BytesOpKind::WriteU64Le => {
                    let _ = writeln!(out, "    r{} = mora_bytes_write_u64_le(r{});", dst.0, args[0].0);
                }
                crate::ir::BytesOpKind::WriteU64Be => {
                    let _ = writeln!(out, "    r{} = mora_bytes_write_u64_be(r{});", dst.0, args[0].0);
                }
                crate::ir::BytesOpKind::ToList => {
                    let _ = writeln!(out, "    r{} = mora_bytes_to_list(r{});", dst.0, args[0].0);
                }
            },
        _ => return false,
    }
    true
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
        (
            op @ (BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div),
            IrType::Tensor { .. },
            IrType::Tensor { .. },
            _,
        ) => {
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
        (
            op @ (BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div),
            IrType::Tensor { .. },
            IrType::F32,
            _,
        ) => {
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
        (
            op @ (BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div),
            IrType::F32,
            IrType::Tensor { .. },
            _,
        ) => {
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
        (
            op @ (BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div),
            IrType::F32,
            IrType::F32,
            _,
        ) if uses_autograd => {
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
            op @ (BinaryOp::Eq
            | BinaryOp::NotEq
            | BinaryOp::Lt
            | BinaryOp::LtEq
            | BinaryOp::Gt
            | BinaryOp::GtEq),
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
            let _ = writeln!(
                out,
                "    r{} = (r{}.val {} r{}.val);",
                dst.0, lhs.0, c_op, rhs.0
            );
        }
        (
            op @ (BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod),
            IrType::I64,
            IrType::I64,
            _,
        ) => {
            let helper = match op {
                BinaryOp::Add => "mora_i64_add",
                BinaryOp::Sub => "mora_i64_sub",
                BinaryOp::Mul => "mora_i64_mul",
                BinaryOp::Div => "mora_i64_div",
                _ => "mora_i64_mod",
            };
            let _ = writeln!(out, "    r{} = {}(r{}, r{});", dst.0, helper, lhs.0, rhs.0);
        }
        (BinaryOp::Add, IrType::Str, IrType::Str, _) => {
            let _ = writeln!(
                out,
                "    r{} = mora_str_concat({}, r{}, r{});",
                dst.0, str_arena, lhs.0, rhs.0
            );
        }
        (BinaryOp::Add, IrType::Bytes, IrType::Bytes, _) => {
            let _ = writeln!(
                out,
                "    r{} = mora_bytes_concat(r{}, r{});",
                dst.0, lhs.0, rhs.0
            );
        }
        (BinaryOp::Shl, IrType::I64, IrType::I64, _) => {
            let _ = writeln!(
                out,
                "    r{} = mora_shl_i64(r{}, r{});",
                dst.0, lhs.0, rhs.0
            );
        }
        (BinaryOp::Shr, IrType::I64, IrType::I64, _) => {
            let _ = writeln!(
                out,
                "    r{} = mora_shr_i64(r{}, r{});",
                dst.0, lhs.0, rhs.0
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
        | (BinaryOp::Eq, IrType::Bytes, IrType::Bytes, _)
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
            let _ = writeln!(
                out,
                "    r{} = mora_eq_{}(r{}, r{});",
                dst.0, m, lhs.0, rhs.0
            );
        }
        (BinaryOp::NotEq, IrType::List(_), IrType::List(_), _)
        | (BinaryOp::NotEq, IrType::Map(_, _), IrType::Map(_, _), _)
        | (BinaryOp::NotEq, IrType::Bytes, IrType::Bytes, _)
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
            let _ = writeln!(
                out,
                "    r{} = !mora_eq_{}(r{}, r{});",
                dst.0, m, lhs.0, rhs.0
            );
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
                BinaryOp::BitAnd => "&",
                BinaryOp::BitOr => "|",
                BinaryOp::BitXor => "^",
                BinaryOp::Shl => "<<",
                BinaryOp::Shr => ">>",
                BinaryOp::MatMul => "*",
            };
            let _ = writeln!(out, "    r{} = (r{} {} r{});", dst.0, lhs.0, c_op, rhs.0);
        }
    }
}
