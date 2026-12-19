// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::HashMap;

use crate::ast::*;
#[cfg(not(feature = "pure_std"))]
use crate::diagnostic::{codes, Diagnostic};
use crate::span::Span;
use crate::types::{Dim, Type};

#[cfg(not(feature = "pure_std"))]
use super::lower_expr::{dim_ann_to_dim, substitute_dims};
#[cfg(feature = "pure_std")]
use super::lower_expr::substitute_dims;
use super::lower_stmt::FnLowerer;
use super::types::*;

impl<'a, 'b> FnLowerer<'a, 'b> {
    pub(super) fn lower_call(
        &mut self,
        callee: &Expr,
        args: &[Expr],
        span: Span,
        expected: Option<&Type>,
    ) -> (Reg, Type) {
        if let ExprKind::Field { object, field, .. } = &callee.kind {
            if let ExprKind::Ident(ns) = &object.kind {
                if self.lookup_var(ns).is_none() {
                    match (ns.as_str(), field.as_str()) {
                        ("env", "get") => {
                            let (key, _) = self.lower_expr(&args[0]);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::EnvGet {
                                dst,
                                key,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Str);
                        }
                        ("env", "get_or") => {
                            let (key, _) = self.lower_expr(&args[0]);
                            let (default, _) = self.lower_expr(&args[1]);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::EnvGetOr {
                                dst,
                                key,
                                default,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Str);
                        }
                        ("gguf", "meta") => {
                            let (path, _) = self.lower_expr(&args[0]);
                            let (key, _) = self.lower_expr(&args[1]);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::GgufMeta {
                                dst,
                                path,
                                key,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Str);
                        }
                        ("gguf", "load") => {
                            let (path, _) = self.lower_expr(&args[0]);
                            let (name, _) = self.lower_expr(&args[1]);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::GgufLoad {
                                dst,
                                path,
                                name,
                                region: ArenaRegion::Frame,
                            });
                            return (
                                dst,
                                Type::UncheckedTensor {
                                    rank: None,
                                    source: "gguf.load".to_string(),
                                },
                            );
                        }
                        ("gguf", "save") => {
                            let (path, _) = self.lower_expr(&args[0]);
                            let (name, _) = self.lower_expr(&args[1]);
                            let (tensor, _) = self.lower_expr(&args[2]);
                            let quant = args.get(3).map(|a| self.lower_expr(a).0);
                            self.instrs.push(IrInstr::GgufSave {
                                path,
                                name,
                                tensor,
                                quant,
                            });
                            return (self.alloc_reg(), Type::Void);
                        }
                        ("gguf", "set_meta") => {
                            let (path, _) = self.lower_expr(&args[0]);
                            let (key, _) = self.lower_expr(&args[1]);
                            let (value, _) = self.lower_expr(&args[2]);
                            self.instrs.push(IrInstr::GgufSetMeta { path, key, value });
                            return (self.alloc_reg(), Type::Void);
                        }
                        ("autograd", "reset") => {
                            self.instrs.push(IrInstr::AutogradReset);
                            return (self.alloc_reg(), Type::Void);
                        }
                        ("autograd", "track") => {
                            let (src, ty) = self.lower_expr(&args[0]);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::AutogradTrack {
                                dst,
                                src,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, ty);
                        }
                        ("autograd", "detach") => {
                            let (src, ty) = self.lower_expr(&args[0]);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::AutogradDetach {
                                dst,
                                src,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, ty);
                        }
                        ("autograd", "backward") => {
                            let (loss, _) = self.lower_expr(&args[0]);
                            self.instrs.push(IrInstr::AutogradBackward { loss });
                            return (self.alloc_reg(), Type::Void);
                        }
                        ("autograd", "grad") => {
                            let (src, ty) = self.lower_expr(&args[0]);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::AutogradGrad {
                                dst,
                                src,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, ty);
                        }
                        ("json", "parse" | "try_parse") => {
                            let try_mode = field.as_str() == "try_parse";
                            if args.len() == 2 {
                                if let (
                                    false,
                                    ExprKind::StrLit(raw),
                                    ExprKind::TypeArg(TypeAnn::Tensor(dim_anns, _)),
                                ) = (try_mode, &args[0].kind, &args[1].kind)
                                {
                                    #[cfg(feature = "pure_std")]
                                    {
                                        let _ = (raw, dim_anns);
                                        self.parent.unsupported(span, "json.parse(str, f32[...]) in mora-fast (use full mora)");
                                        return (self.alloc_reg(), Type::Void);
                                    }
                                    #[cfg(not(feature = "pure_std"))]
                                    match crate::runtime::parse_json_tensor_literal(
                                        raw,
                                        dim_anns.len(),
                                    ) {
                                        Ok(tensor) => {
                                            let mut shape_ok = true;
                                            for (axis, (ann, &actual)) in
                                                dim_anns.iter().zip(tensor.shape.iter()).enumerate()
                                            {
                                                if let Dim::Lit(expected) = dim_ann_to_dim(ann) {
                                                    if actual != expected {
                                                        self.parent.errors.push(
                                                            Diagnostic::from_source(
                                                                codes::E0402_SHAPE_RUNTIME,
                                                                "shape",
                                                                format!(
                                                                    "dimensi tensor literal json.parse pada axis {} tidak cocok: mengharapkan {}, ditemukan {}",
                                                                    axis, expected, actual
                                                                ),
                                                                self.parent.source,
                                                                args[0].span,
                                                                None,
                                                            ),
                                                        );
                                                        shape_ok = false;
                                                        break;
                                                    }
                                                }
                                            }
                                            if !shape_ok {
                                                return (self.alloc_reg(), Type::Void);
                                            }
                                            let out_ty = Type::Tensor(
                                                tensor
                                                    .shape
                                                    .iter()
                                                    .map(|&d| Dim::Lit(d))
                                                    .collect(),
                                            );
                                            let dst = self.alloc_reg();
                                            self.instrs.push(IrInstr::TensorConst {
                                                dst,
                                                shape: tensor.shape,
                                                data: tensor.data,
                                                region: ArenaRegion::Frame,
                                            });
                                            return (dst, out_ty);
                                        }
                                        Err(e) => {
                                            let code = if e.kind == "shape" {
                                                codes::E0402_SHAPE_RUNTIME
                                            } else {
                                                codes::E0403_JSON
                                            };
                                            self.parent.errors.push(Diagnostic::from_source(
                                                code,
                                                &e.kind,
                                                e.message,
                                                self.parent.source,
                                                args[0].span,
                                                None,
                                            ));
                                            return (self.alloc_reg(), Type::Void);
                                        }
                                    }
                                }
                                if let Some(target_sem_ty) = self.resolve_ir_type_arg(&args[1]) {
                                    let expected_dims = match &target_sem_ty {
                                        Type::Tensor(dims) => dims
                                            .iter()
                                            .map(|d| match d {
                                                Dim::Lit(n) => *n as i64,
                                                _ => -1,
                                            })
                                            .collect(),
                                        _ => Vec::new(),
                                    };
                                    if expected_dims.len() > 2 {
                                        self.parent.unsupported(span, "json.parse() tensor rank > 2");
                                        return (self.alloc_reg(), Type::Void);
                                    }
                                    if try_mode && matches!(target_sem_ty, Type::Tensor(_)) {
                                        self.parent.unsupported(span, "json.try_parse() into a tensor (use json.parse)");
                                        return (self.alloc_reg(), Type::Void);
                                    }
                                    let (raw, _) =
                                        self.lower_expr_expected(&args[0], Some(&Type::Str));
                                    let target_ty =
                                        self.parent.type_to_ir(&target_sem_ty, args[1].span);
                                    let dst = self.alloc_reg();
                                    self.instrs.push(IrInstr::JsonParse {
                                        dst,
                                        raw,
                                        target_ty,
                                        expected_dims,
                                        try_mode,
                                        region: ArenaRegion::Frame,
                                    });
                                    if try_mode {
                                        return (
                                            dst,
                                            Type::Result(Box::new(target_sem_ty), Box::new(Type::Str)),
                                        );
                                    }
                                    return (dst, target_sem_ty);
                                }
                            }
                            self.parent.unsupported(span, "json.parse()");
                            return (self.alloc_reg(), Type::Void);
                        }
                        ("toml" | "yaml", "parse") => {
                            let fmt = if ns == "toml" {
                                ConfigFormat::Toml
                            } else {
                                ConfigFormat::Yaml
                            };
                            if args.len() == 2 {
                                if let Some(target_sem_ty) = self.resolve_ir_type_arg(&args[1]) {
                                    let expected_dims = match &target_sem_ty {
                                        Type::Tensor(dims) => dims
                                            .iter()
                                            .map(|d| match d {
                                                Dim::Lit(n) => *n as i64,
                                                _ => -1,
                                            })
                                            .collect(),
                                        _ => Vec::new(),
                                    };
                                    if expected_dims.len() > 2 {
                                        self.parent
                                            .unsupported(span, &format!("{}.parse() tensor rank > 2", ns));
                                        return (self.alloc_reg(), Type::Void);
                                    }
                                    let (raw, _) =
                                        self.lower_expr_expected(&args[0], Some(&Type::Str));
                                    let json_reg = self.alloc_reg();
                                    self.instrs.push(IrInstr::ConfigToJson {
                                        dst: json_reg,
                                        format: fmt,
                                        raw,
                                        region: ArenaRegion::Frame,
                                    });
                                    let target_ty =
                                        self.parent.type_to_ir(&target_sem_ty, args[1].span);
                                    let dst = self.alloc_reg();
                                    self.instrs.push(IrInstr::JsonParse {
                                        dst,
                                        raw: json_reg,
                                        target_ty,
                                        expected_dims,
                                        try_mode: false,
                                        region: ArenaRegion::Frame,
                                    });
                                    return (dst, target_sem_ty);
                                }
                            }
                            self.parent.unsupported(span, &format!("{}.parse()", ns));
                            return (self.alloc_reg(), Type::Void);
                        }
                        ("json", "stringify") => {
                            let (mut src, src_sem_ty) = self.lower_expr(&args[0]);
                            src = self.coerce_shape_to_list(src);
                            let src_ty = self.parent.type_to_ir(&src_sem_ty, args[0].span);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::JsonStringify {
                                dst,
                                src,
                                src_ty,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Str);
                        }
                        ("str", member) => {
                            let str_list_ty = Type::List(Box::new(Type::Str));
                            let (op, out_sem, arg_expected): (StrOpKind, Type, Vec<Option<Type>>) =
                                match member {
                                    "split" => (StrOpKind::Split, str_list_ty.clone(), vec![None, None]),
                                    "contains" => (StrOpKind::Contains, Type::Bool, vec![None, None]),
                                    "starts_with" => (StrOpKind::StartsWith, Type::Bool, vec![None, None]),
                                    "ends_with" => (StrOpKind::EndsWith, Type::Bool, vec![None, None]),
                                    "lower" => (StrOpKind::Lower, Type::Str, vec![None]),
                                    "upper" => (StrOpKind::Upper, Type::Str, vec![None]),
                                    "trim" => (StrOpKind::Trim, Type::Str, vec![None]),
                                    "replace" => (StrOpKind::Replace, Type::Str, vec![None, None, None]),
                                    "slice" => (StrOpKind::Slice, Type::Str, vec![None, None, None]),
                                    "join" => (StrOpKind::Join, Type::Str, vec![Some(str_list_ty), None]),
                                    "byte_at" => (StrOpKind::ByteAt, Type::I64, vec![None, None]),
                                    "from_byte" => (StrOpKind::FromByte, Type::Str, vec![None]),
                                    "to_utf16_bytes" => (StrOpKind::ToUtf16Bytes, Type::Bytes, vec![None]),
                                    "from_utf16_bytes" => (StrOpKind::FromUtf16Bytes, Type::Str, vec![Some(Type::Bytes)]),
                                    _ => {
                                        self.parent.unsupported(span, &format!("str.{}()", member));
                                        return (self.alloc_reg(), Type::Void);
                                    }
                                };
                            let mut lowered_args = Vec::with_capacity(args.len());
                            for (idx, a) in args.iter().enumerate() {
                                let exp = arg_expected.get(idx).and_then(|o| o.as_ref());
                                let (ar, _) = self.lower_expr_expected(a, exp);
                                lowered_args.push(ar);
                            }
                            let out_ir = self.parent.type_to_ir(&out_sem, span);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::StrOp {
                                dst,
                                op,
                                args: lowered_args,
                                out_ty: out_ir,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, out_sem);
                        }
                        ("fs", member) => {
                            let str_list_ty = Type::List(Box::new(Type::Str));
                            let watch_chan_ty = Type::Chan(Box::new(Type::Map(
                                Box::new(Type::Str),
                                Box::new(Type::Str),
                            )));
                            let (op, out_sem) = match member {
                                "read" => (FsOpKind::Read, Type::Str),
                                "write" => (FsOpKind::Write, Type::Void),
                                "read_bytes" => (FsOpKind::ReadBytes, Type::Bytes),
                                "write_bytes" => (FsOpKind::WriteBytes, Type::Void),
                                "exists" => (FsOpKind::Exists, Type::Bool),
                                "list_dir" => (FsOpKind::ListDir, str_list_ty.clone()),
                                "mkdir" => (FsOpKind::Mkdir, Type::Void),
                                "remove" => (FsOpKind::Remove, Type::Void),
                                "is_dir" => (FsOpKind::IsDir, Type::Bool),
                                "file_size" => (FsOpKind::FileSize, Type::I64),
                                "rename" => (FsOpKind::Rename, Type::Void),
                                "atomic_write" => (FsOpKind::AtomicWrite, Type::Void),
                                "watch" => (FsOpKind::Watch, watch_chan_ty),
                                "walk_parallel" => (FsOpKind::WalkParallel, str_list_ty),
                                "mmap" => (FsOpKind::Mmap, Type::Bytes),
                                _ => {
                                    self.parent.unsupported(span, &format!("fs.{}()", member));
                                    return (self.alloc_reg(), Type::Void);
                                }
                            };
                            let mut lowered_args = Vec::with_capacity(args.len());
                            for a in args {
                                let (ar, _) = self.lower_expr(a);
                                lowered_args.push(ar);
                            }
                            let out_ir = self.parent.type_to_ir(&out_sem, span);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::FsOp {
                                dst,
                                op,
                                args: lowered_args,
                                out_ty: out_ir,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, out_sem);
                        }
                        ("term", member) => {
                            let ev_opt_ty = Type::Option(Box::new(Type::Map(
                                Box::new(Type::Str),
                                Box::new(Type::Str),
                            )));
                            let i64_list_ty = Type::List(Box::new(Type::I64));
                            let (op, out_sem) = match member {
                                "is_tty" => (crate::ir::TermOpKind::IsTty, Type::Bool),
                                "size" => (crate::ir::TermOpKind::Size, i64_list_ty),
                                "enable_raw" => (crate::ir::TermOpKind::EnableRaw, Type::Bool),
                                "disable_raw" => (crate::ir::TermOpKind::DisableRaw, Type::Void),
                                "enter_alt_screen" => {
                                    (crate::ir::TermOpKind::EnterAltScreen, Type::Void)
                                }
                                "leave_alt_screen" => {
                                    (crate::ir::TermOpKind::LeaveAltScreen, Type::Void)
                                }
                                "read_event" => (crate::ir::TermOpKind::ReadEvent, ev_opt_ty),
                                _ => {
                                    self.parent.unsupported(span, &format!("term.{}()", member));
                                    return (self.alloc_reg(), Type::Void);
                                }
                            };
                            let mut lowered_args = Vec::with_capacity(args.len());
                            for a in args {
                                let (ar, _) = self.lower_expr(a);
                                lowered_args.push(ar);
                            }
                            let out_ir = self.parent.type_to_ir(&out_sem, span);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::TermOp {
                                dst,
                                op,
                                args: lowered_args,
                                out_ty: out_ir,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, out_sem);
                        }
                        ("pty", member) => {
                            let bytes_opt_ty = Type::Option(Box::new(Type::Bytes));
                            let bytes_chan_ty = Type::Chan(Box::new(Type::Bytes));
                            let i64_list_ty = Type::List(Box::new(Type::I64));
                            let (op, out_sem) = match member {
                                "spawn" => (crate::ir::PtyOpKind::Spawn, Type::I64),
                                "read" => (crate::ir::PtyOpKind::Read, bytes_opt_ty),
                                "write" => (crate::ir::PtyOpKind::Write, Type::I64),
                                "write_str" => (crate::ir::PtyOpKind::WriteStr, Type::I64),
                                "output" => (crate::ir::PtyOpKind::Output, bytes_chan_ty),
                                "resize" => (crate::ir::PtyOpKind::Resize, Type::Bool),
                                "pid" => (crate::ir::PtyOpKind::Pid, Type::I64),
                                "is_alive" => (crate::ir::PtyOpKind::IsAlive, Type::Bool),
                                "child_pids" => (crate::ir::PtyOpKind::ChildPids, i64_list_ty),
                                "wait" => (crate::ir::PtyOpKind::Wait, Type::I64),
                                "kill" => (crate::ir::PtyOpKind::Kill, Type::Void),
                                "close" => (crate::ir::PtyOpKind::Close, Type::Void),
                                _ => {
                                    self.parent.unsupported(span, &format!("pty.{}()", member));
                                    return (self.alloc_reg(), Type::Void);
                                }
                            };
                            let mut lowered_args = Vec::with_capacity(args.len());
                            for a in args {
                                let (ar, _) = self.lower_expr(a);
                                lowered_args.push(ar);
                            }
                            let out_ir = self.parent.type_to_ir(&out_sem, span);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::PtyOp {
                                dst,
                                op,
                                args: lowered_args,
                                out_ty: out_ir,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, out_sem);
                        }
                        ("sys", "hardware") => {
                            let out_sem = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                            let out_ir = self.parent.type_to_ir(&out_sem, span);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::SysAiOp {
                                dst,
                                op: crate::ir::SysAiOpKind::Hardware,
                                args: vec![],
                                out_ty: out_ir,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, out_sem);
                        }
                        ("safetensors", member) => {
                            let (op, out_sem) = match member {
                                "read_header" => (crate::ir::SysAiOpKind::SafetensorsReadHeader, Type::Str),
                                "load_bytes" => (crate::ir::SysAiOpKind::SafetensorsLoadBytes, Type::Bytes),
                                "save" => (crate::ir::SysAiOpKind::SafetensorsSave, Type::Void),
                                _ => {
                                    self.parent.unsupported(span, &format!("safetensors.{}()", member));
                                    return (self.alloc_reg(), Type::Void);
                                }
                            };
                            let mut lowered_args = Vec::with_capacity(args.len());
                            for a in args {
                                let (ar, _) = self.lower_expr(a);
                                lowered_args.push(ar);
                            }
                            let out_ir = self.parent.type_to_ir(&out_sem, span);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::SysAiOp {
                                dst,
                                op,
                                args: lowered_args,
                                out_ty: out_ir,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, out_sem);
                        }
                        ("tok", member) => {
                            let i64_list_ty = Type::List(Box::new(Type::I64));
                            let (op, out_sem) = match member {
                                "encode" => (crate::ir::SysAiOpKind::TokEncode, i64_list_ty),
                                "decode" => (crate::ir::SysAiOpKind::TokDecode, Type::Str),
                                _ => {
                                    self.parent.unsupported(span, &format!("tok.{}()", member));
                                    return (self.alloc_reg(), Type::Void);
                                }
                            };
                            let mut lowered_args = Vec::with_capacity(args.len());
                            for a in args {
                                let (ar, _) = self.lower_expr(a);
                                lowered_args.push(ar);
                            }
                            let out_ir = self.parent.type_to_ir(&out_sem, span);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::SysAiOp {
                                dst,
                                op,
                                args: lowered_args,
                                out_ty: out_ir,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, out_sem);
                        }
                        ("bytes", m @ ("read_u8" | "read_u16_le" | "read_u16_be" | "read_u32_le" | "read_u32_be" | "read_u64_le" | "read_u64_be" | "read_varint" | "read_varlong")) => {
                            let op = match m {
                                "read_u8" => BytesOpKind::ReadU8,
                                "read_u16_le" => BytesOpKind::ReadU16Le,
                                "read_u16_be" => BytesOpKind::ReadU16Be,
                                "read_u32_le" => BytesOpKind::ReadU32Le,
                                "read_u32_be" => BytesOpKind::ReadU32Be,
                                "read_u64_le" => BytesOpKind::ReadU64Le,
                                "read_u64_be" => BytesOpKind::ReadU64Be,
                                "read_varlong" => BytesOpKind::ReadVarlong,
                                _ => BytesOpKind::ReadVarint,
                            };
                            let (b_r, _) = self.lower_expr_expected(&args[0], Some(&Type::Bytes));
                            let (off_r, _) = self.lower_expr_expected(&args[1], Some(&Type::I64));
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::BytesOp {
                                dst,
                                op,
                                args: vec![b_r, off_r],
                                out_ty: IrType::I64,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::I64);
                        }
                        ("bytes", member) => {
                            let i64_list_ty = Type::List(Box::new(Type::I64));
                            let (op, exp_arg_ty) = match member {
                                "alloc" => (BytesOpKind::Alloc, Type::I64),
                                "from_str" => (BytesOpKind::FromStr, Type::Str),
                                "from_list" => (BytesOpKind::FromList, i64_list_ty),
                                "from_hex" => (BytesOpKind::FromHex, Type::Str),
                                "from_base64" => (BytesOpKind::FromBase64, Type::Str),
                                "from_base64url" => (BytesOpKind::FromBase64Url, Type::Str),
                                "write_varint" => (BytesOpKind::WriteVarint, Type::I64),
                                "write_varlong" => (BytesOpKind::WriteVarlong, Type::I64),
                                "write_u16_le" => (BytesOpKind::WriteU16Le, Type::I64),
                                "write_u16_be" => (BytesOpKind::WriteU16Be, Type::I64),
                                "write_u32_le" => (BytesOpKind::WriteU32Le, Type::I64),
                                "write_u32_be" => (BytesOpKind::WriteU32Be, Type::I64),
                                "write_u64_le" => (BytesOpKind::WriteU64Le, Type::I64),
                                "write_u64_be" => (BytesOpKind::WriteU64Be, Type::I64),
                                _ => {
                                    self.parent.unsupported(span, &format!("bytes.{}()", member));
                                    return (self.alloc_reg(), Type::Void);
                                }
                            };
                            let mut lowered_args = Vec::with_capacity(args.len());
                            for a in args {
                                let (mut ar, _) = self.lower_expr_expected(a, Some(&exp_arg_ty));
                                ar = self.coerce_shape_to_list(ar);
                                lowered_args.push(ar);
                            }
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::BytesOp {
                                dst,
                                op,
                                args: lowered_args,
                                out_ty: IrType::Bytes,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Bytes);
                        }
                        ("os", "args") => {
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::OsArgs { dst });
                            return (dst, Type::List(Box::new(Type::Str)));
                        }
                        ("os", "exit") => {
                            let (code, _) = self.lower_expr(&args[0]);
                            self.instrs.push(IrInstr::OsExit { code });
                            return (self.alloc_reg(), Type::Void);
                        }
                        ("os", "pid") => {
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::OsPid { dst });
                            return (dst, Type::I64);
                        }
                        ("os", "chmod") => {
                            let (path, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let (mode, _) = self.lower_expr_expected(&args[1], Some(&Type::I64));
                            self.instrs.push(IrInstr::OsChmod { path, mode });
                            return (self.alloc_reg(), Type::Void);
                        }
                        ("os", "signal_chan") => {
                            let sig_ty = Type::List(Box::new(Type::Str));
                            let (mut signals, _) =
                                self.lower_expr_expected(&args[0], Some(&sig_ty));
                            signals = self.coerce_shape_to_list(signals);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::OsSignalChan {
                                dst,
                                signals,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Chan(Box::new(Type::Str)));
                        }
                        ("proc", "run" | "spawn") => {
                            let is_spawn = field == "spawn";
                            let (cmd, _) = self.lower_expr(&args[0]);
                            let str_list_ty = Type::List(Box::new(Type::Str));
                            let (mut raw_args, _) =
                                self.lower_expr_expected(&args[1], Some(&str_list_ty));
                            raw_args = self.coerce_shape_to_list(raw_args);
                            let env = if args.len() == 3 {
                                let env_ty = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                                let (er, _) = self.lower_expr_expected(&args[2], Some(&env_ty));
                                Some(er)
                            } else {
                                None
                            };
                            let dst = self.alloc_reg();
                            if is_spawn {
                                self.instrs.push(IrInstr::ProcSpawn {
                                    dst,
                                    cmd,
                                    args: raw_args,
                                    env,
                                    region: ArenaRegion::Frame,
                                });
                                return (dst, Type::ChildProc);
                            } else {
                                self.instrs.push(IrInstr::ProcRun {
                                    dst,
                                    cmd,
                                    args: raw_args,
                                    env,
                                    region: ArenaRegion::Frame,
                                });
                                return (dst, Type::ProcResult);
                            }
                        }
                        ("io", "eprint") => {
                            let (src, ty) = self.lower_expr(&args[0]);
                            let ir_ty = if self.reg_is_shape_list.contains(&src) {
                                IrType::ShapeList
                            } else {
                                self.parent.type_to_ir(&ty, args[0].span)
                            };
                            self.instrs.push(IrInstr::Eprint { src, ty: ir_ty });
                            return (self.alloc_reg(), Type::Void);
                        }
                        ("io", "read_line") => {
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::IoReadLine {
                                dst,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Str);
                        }
                        ("io", "read_exact") => {
                            let (len, _) = self.lower_expr_expected(&args[0], Some(&Type::I64));
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::IoReadExact {
                                dst,
                                len,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Option(Box::new(Type::Bytes)));
                        }
                        ("io", "write_bytes") => {
                            let (data, _) = self.lower_expr_expected(&args[0], Some(&Type::Bytes));
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::IoWriteBytes { dst, data });
                            return (dst, Type::I64);
                        }
                        ("math", member) => {
                            let (op, arg_expected): (MathOpKind, Vec<Option<Type>>) = match member {
                                "pi" => (MathOpKind::Pi, vec![]),
                                "e" => (MathOpKind::E, vec![]),
                                "sin" => (MathOpKind::Sin, vec![Some(Type::F32)]),
                                "cos" => (MathOpKind::Cos, vec![Some(Type::F32)]),
                                "tan" => (MathOpKind::Tan, vec![Some(Type::F32)]),
                                "asin" => (MathOpKind::Asin, vec![Some(Type::F32)]),
                                "acos" => (MathOpKind::Acos, vec![Some(Type::F32)]),
                                "atan" => (MathOpKind::Atan, vec![Some(Type::F32)]),
                                "atan2" => (MathOpKind::Atan2, vec![Some(Type::F32), Some(Type::F32)]),
                                "sqrt" => (MathOpKind::Sqrt, vec![Some(Type::F32)]),
                                "pow" => (MathOpKind::Pow, vec![Some(Type::F32), Some(Type::F32)]),
                                "floor" => (MathOpKind::Floor, vec![Some(Type::F32)]),
                                "ceil" => (MathOpKind::Ceil, vec![Some(Type::F32)]),
                                "round" => (MathOpKind::Round, vec![Some(Type::F32)]),
                                "abs" => (MathOpKind::Abs, vec![Some(Type::F32)]),
                                "exp" => (MathOpKind::Exp, vec![Some(Type::F32)]),
                                "ln" => (MathOpKind::Ln, vec![Some(Type::F32)]),
                                "min" => (MathOpKind::Min, vec![Some(Type::F32), Some(Type::F32)]),
                                "max" => (MathOpKind::Max, vec![Some(Type::F32), Some(Type::F32)]),
                                "clamp" => (MathOpKind::Clamp, vec![Some(Type::F32), Some(Type::F32), Some(Type::F32)]),
                                _ => {
                                    self.parent
                                        .unsupported(span, &format!("math.{}()", member));
                                    return (self.alloc_reg(), Type::Void);
                                }
                            };
                            let mut arg_regs = Vec::with_capacity(args.len());
                            for (i, a) in args.iter().enumerate() {
                                let exp = arg_expected.get(i).and_then(|e| e.as_ref());
                                let (r, _) = self.lower_expr_expected(a, exp);
                                arg_regs.push(r);
                            }
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::MathOp {
                                dst,
                                op,
                                args: arg_regs,
                                out_ty: IrType::F32,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::F32);
                        }
                        ("time", member) => {
                            let (op, out_sem, arg_expected): (TimeOpKind, Type, Vec<Option<Type>>) =
                                match member {
                                    "now_ms" => (TimeOpKind::NowMs, Type::I64, vec![]),
                                    "now_iso" => (TimeOpKind::NowIso, Type::Str, vec![]),
                                    "sleep_ms" => (TimeOpKind::SleepMs, Type::Void, vec![Some(Type::I64)]),
                                    _ => {
                                        self.parent
                                            .unsupported(span, &format!("time.{}()", member));
                                        return (self.alloc_reg(), Type::Void);
                                    }
                                };
                            let mut arg_regs = Vec::with_capacity(args.len());
                            for (i, a) in args.iter().enumerate() {
                                let exp = arg_expected.get(i).and_then(|e| e.as_ref());
                                let (r, _) = self.lower_expr_expected(a, exp);
                                arg_regs.push(r);
                            }
                            let dst = self.alloc_reg();
                            let out_ty = self.parent.type_to_ir(&out_sem, span);
                            self.instrs.push(IrInstr::TimeOp {
                                dst,
                                op,
                                args: arg_regs,
                                out_ty,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, out_sem);
                        }
                        ("crypto", member) => {
                            let (op, out_sem, arg_expected): (CryptoOpKind, Type, Vec<Option<Type>>) =
                                match member {
                                    "sha256" => (CryptoOpKind::Sha256, Type::Str, vec![Some(Type::Str)]),
                                    "keccak256" => (CryptoOpKind::Keccak256, Type::Str, vec![Some(Type::Bytes)]),
                                    "sha1" => (CryptoOpKind::Sha1, Type::Str, vec![Some(Type::Str)]),
                                    "hmac_sha256" => (
                                        CryptoOpKind::HmacSha256,
                                        Type::Str,
                                        vec![Some(Type::Str), Some(Type::Str)],
                                    ),
                                    "jwt_sign" => (
                                        CryptoOpKind::JwtSign,
                                        Type::Str,
                                        vec![Some(Type::Str), Some(Type::Str)],
                                    ),
                                    "jwt_verify" => (
                                        CryptoOpKind::JwtVerify,
                                        Type::Option(Box::new(Type::Str)),
                                        vec![Some(Type::Str), Some(Type::Str)],
                                    ),
                                    "aes_gcm_encrypt" => (
                                        CryptoOpKind::AesGcmEncrypt,
                                        Type::Bytes,
                                        vec![
                                            Some(Type::Bytes),
                                            Some(Type::Bytes),
                                            Some(Type::Bytes),
                                            Some(Type::Bytes),
                                        ],
                                    ),
                                    "aes_gcm_decrypt" => (
                                        CryptoOpKind::AesGcmDecrypt,
                                        Type::Option(Box::new(Type::Bytes)),
                                        vec![
                                            Some(Type::Bytes),
                                            Some(Type::Bytes),
                                            Some(Type::Bytes),
                                            Some(Type::Bytes),
                                        ],
                                    ),
                                    "hkdf_sha256" => (
                                        CryptoOpKind::HkdfSha256,
                                        Type::Bytes,
                                        vec![
                                            Some(Type::Bytes),
                                            Some(Type::Bytes),
                                            Some(Type::Bytes),
                                            Some(Type::I64),
                                        ],
                                    ),
                                    "sha256_bytes" => (
                                        CryptoOpKind::Sha256Bytes,
                                        Type::Bytes,
                                        vec![Some(Type::Bytes)],
                                    ),
                                    "hmac_sha256_bytes" => (
                                        CryptoOpKind::HmacSha256Bytes,
                                        Type::Bytes,
                                        vec![Some(Type::Bytes), Some(Type::Bytes)],
                                    ),
                                    "blake2b" => (
                                        CryptoOpKind::Blake2b,
                                        Type::Bytes,
                                        vec![
                                            Some(Type::Bytes),
                                            Some(Type::Bytes),
                                            Some(Type::Bytes),
                                            Some(Type::I64),
                                        ],
                                    ),
                                    "pbkdf2_sha256" => (
                                        CryptoOpKind::Pbkdf2Sha256,
                                        Type::Bytes,
                                        vec![
                                            Some(Type::Bytes),
                                            Some(Type::Bytes),
                                            Some(Type::I64),
                                            Some(Type::I64),
                                        ],
                                    ),
                                    "scrypt" => (
                                        CryptoOpKind::Scrypt,
                                        Type::Bytes,
                                        vec![
                                            Some(Type::Bytes),
                                            Some(Type::Bytes),
                                            Some(Type::I64),
                                            Some(Type::I64),
                                            Some(Type::I64),
                                            Some(Type::I64),
                                        ],
                                    ),
                                    "argon2id" => (
                                        CryptoOpKind::Argon2id,
                                        Type::Bytes,
                                        vec![
                                            Some(Type::Bytes),
                                            Some(Type::Bytes),
                                            Some(Type::I64),
                                            Some(Type::I64),
                                            Some(Type::I64),
                                            Some(Type::I64),
                                        ],
                                    ),
                                    "p256_keypair" => (
                                        CryptoOpKind::P256Keypair,
                                        Type::Map(Box::new(Type::Str), Box::new(Type::Str)),
                                        vec![],
                                    ),
                                    "p256_sign" => (
                                        CryptoOpKind::P256Sign,
                                        Type::Bytes,
                                        vec![Some(Type::Str), Some(Type::Bytes)],
                                    ),
                                    "p256_verify" => (
                                        CryptoOpKind::P256Verify,
                                        Type::Bool,
                                        vec![Some(Type::Str), Some(Type::Bytes), Some(Type::Bytes)],
                                    ),
                                    "p256_ecdh" => (
                                        CryptoOpKind::P256Ecdh,
                                        Type::Bytes,
                                        vec![Some(Type::Str), Some(Type::Str)],
                                    ),
                                    "p256_pub_valid" => (
                                        CryptoOpKind::P256PubValid,
                                        Type::Bool,
                                        vec![Some(Type::Str)],
                                    ),
                                    "x25519_keypair" => (
                                        CryptoOpKind::X25519Keypair,
                                        Type::Map(Box::new(Type::Str), Box::new(Type::Str)),
                                        vec![],
                                    ),
                                    "x25519_dh" => (
                                        CryptoOpKind::X25519Dh,
                                        Type::Bytes,
                                        vec![Some(Type::Str), Some(Type::Str)],
                                    ),
                                    "aes_cbc_encrypt" => (
                                        CryptoOpKind::AesCbcEncrypt,
                                        Type::Bytes,
                                        vec![
                                            Some(Type::Bytes),
                                            Some(Type::Bytes),
                                            Some(Type::Bytes),
                                        ],
                                    ),
                                    "aes_cfb8_encrypt" => (
                                        CryptoOpKind::AesCfb8Encrypt,
                                        Type::Bytes,
                                        vec![
                                            Some(Type::Bytes),
                                            Some(Type::Bytes),
                                            Some(Type::Bytes),
                                        ],
                                    ),
                                    "aes_cfb8_decrypt" => (
                                        CryptoOpKind::AesCfb8Decrypt,
                                        Type::Bytes,
                                        vec![
                                            Some(Type::Bytes),
                                            Some(Type::Bytes),
                                            Some(Type::Bytes),
                                        ],
                                    ),
                                    "aes_cbc_decrypt" => (
                                        CryptoOpKind::AesCbcDecrypt,
                                        Type::Option(Box::new(Type::Bytes)),
                                        vec![
                                            Some(Type::Bytes),
                                            Some(Type::Bytes),
                                            Some(Type::Bytes),
                                        ],
                                    ),
                                    "ct_eq" => (
                                        CryptoOpKind::CtEq,
                                        Type::Bool,
                                        vec![Some(Type::Str), Some(Type::Str)],
                                    ),
                                    "random_hex" => {
                                        (CryptoOpKind::RandomHex, Type::Str, vec![Some(Type::I64)])
                                    }
                                    "uuid4" => (CryptoOpKind::Uuid4, Type::Str, vec![]),
                                    _ => {
                                        self.parent
                                            .unsupported(span, &format!("crypto.{}()", member));
                                        return (self.alloc_reg(), Type::Void);
                                    }
                                };
                            let mut arg_regs = Vec::with_capacity(args.len());
                            for (i, a) in args.iter().enumerate() {
                                let exp = arg_expected.get(i).and_then(|e| e.as_ref());
                                let (r, _) = self.lower_expr_expected(a, exp);
                                arg_regs.push(r);
                            }
                            let dst = self.alloc_reg();
                            let out_ty = self.parent.type_to_ir(&out_sem, span);
                            self.instrs.push(IrInstr::CryptoOp {
                                dst,
                                op,
                                args: arg_regs,
                                out_ty,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, out_sem);
                        }
                        ("gzip" | "zip", member) => {
                            let (op, out_sem, arg_exp) = match (ns.as_str(), member) {
                                ("gzip", "compress") => {
                                    (ArchiveOpKind::GzipCompress, Type::Bytes, Type::Bytes)
                                }
                                ("gzip", "decompress") => {
                                    (ArchiveOpKind::GzipDecompress, Type::Bytes, Type::Bytes)
                                }
                                ("zip", "create") => (
                                    ArchiveOpKind::ZipCreate,
                                    Type::Bytes,
                                    Type::Map(Box::new(Type::Str), Box::new(Type::Bytes)),
                                ),
                                ("zip", "extract") => (
                                    ArchiveOpKind::ZipExtract,
                                    Type::Map(Box::new(Type::Str), Box::new(Type::Bytes)),
                                    Type::Bytes,
                                ),
                                ("zip", "list") => (
                                    ArchiveOpKind::ZipList,
                                    Type::List(Box::new(Type::Str)),
                                    Type::Bytes,
                                ),
                                _ => {
                                    self.parent
                                        .unsupported(span, &format!("{}.{}()", ns, member));
                                    return (self.alloc_reg(), Type::Void);
                                }
                            };
                            let (arg, _) = self.lower_expr_expected(&args[0], Some(&arg_exp));
                            let dst = self.alloc_reg();
                            let out_ty = self.parent.type_to_ir(&out_sem, span);
                            self.instrs.push(IrInstr::ArchiveOp {
                                dst,
                                op,
                                arg,
                                out_ty,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, out_sem);
                        }
                        ("regex", member) => {
                            let (op, out_sem, arg_expected): (RegexOpKind, Type, Vec<Option<Type>>) =
                                match member {
                                    "is_match" | "match" => (
                                        RegexOpKind::IsMatch,
                                        Type::Bool,
                                        vec![Some(Type::Str), Some(Type::Str)],
                                    ),
                                    "find" => (
                                        RegexOpKind::Find,
                                        Type::Option(Box::new(Type::Str)),
                                        vec![Some(Type::Str), Some(Type::Str)],
                                    ),
                                    "find_all" => (
                                        RegexOpKind::FindAll,
                                        Type::List(Box::new(Type::Str)),
                                        vec![Some(Type::Str), Some(Type::Str)],
                                    ),
                                    "replace" => (
                                        RegexOpKind::Replace,
                                        Type::Str,
                                        vec![Some(Type::Str), Some(Type::Str), Some(Type::Str)],
                                    ),
                                    "captures" => (
                                        RegexOpKind::Captures,
                                        Type::Option(Box::new(Type::List(Box::new(Type::Str)))),
                                        vec![Some(Type::Str), Some(Type::Str)],
                                    ),
                                    _ => {
                                        self.parent
                                            .unsupported(span, &format!("regex.{}()", member));
                                        return (self.alloc_reg(), Type::Void);
                                    }
                                };
                            let mut arg_regs = Vec::with_capacity(args.len());
                            for (i, a) in args.iter().enumerate() {
                                let exp = arg_expected.get(i).and_then(|e| e.as_ref());
                                let (r, _) = self.lower_expr_expected(a, exp);
                                arg_regs.push(r);
                            }
                            let dst = self.alloc_reg();
                            let out_ty = self.parent.type_to_ir(&out_sem, span);
                            self.instrs.push(IrInstr::RegexOp {
                                dst,
                                op,
                                args: arg_regs,
                                out_ty,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, out_sem);
                        }
                        ("ffi", "callback") => {
                            let ExprKind::Ident(fn_name) = &args[0].kind else {
                                self.parent.unsupported(span, "ffi.callback()");
                                return (self.alloc_reg(), Type::Void);
                            };
                            let Some(sig) = self.parent.checked.functions.get(fn_name).cloned()
                            else {
                                self.parent.unsupported(span, "ffi.callback()");
                                return (self.alloc_reg(), Type::Void);
                            };
                            let params = sig
                                .params
                                .iter()
                                .map(|(_, pty)| self.parent.type_to_ir(pty, span))
                                .collect();
                            let ret_ty = self.parent.type_to_ir(&sig.return_type, span);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::FfiCallback {
                                dst,
                                func: fn_name.clone(),
                                params,
                                ret_ty,
                            });
                            return (dst, Type::Ptr);
                        }
                        ("ffi", member) => {
                            let (op, out_sem, exp1, exp2, exp3): (FfiOpKind, Type, Option<Type>, Option<Type>, Option<Type>) =
                                match member {
                                    "null" => (FfiOpKind::Null, Type::Ptr, None, None, None),
                                    "is_null" => (FfiOpKind::IsNull, Type::Bool, Some(Type::Ptr), None, None),
                                    "to_int" => (FfiOpKind::ToInt, Type::I64, Some(Type::Ptr), None, None),
                                    "from_int" => (FfiOpKind::FromInt, Type::Ptr, Some(Type::I64), None, None),
                                    "dlopen" => (FfiOpKind::DlOpen, Type::Ptr, Some(Type::Str), None, None),
                                    "dlsym" => (FfiOpKind::DlSym, Type::Ptr, Some(Type::Ptr), Some(Type::Str), None),
                                    "dlclose" => (FfiOpKind::DlClose, Type::Void, Some(Type::Ptr), None, None),
                                    "bytes_ptr" => (FfiOpKind::BytesPtr, Type::Ptr, Some(Type::Bytes), None, None),
                                    "bytes_from_ptr" => (FfiOpKind::BytesFromPtr, Type::Bytes, Some(Type::Ptr), Some(Type::I64), None),
                                    "alloc" => (FfiOpKind::Alloc, Type::Ptr, Some(Type::I64), None, None),
                                    "free" => (FfiOpKind::Free, Type::Void, Some(Type::Ptr), None, None),
                                    "read_i64" => (FfiOpKind::ReadI64, Type::I64, Some(Type::Ptr), Some(Type::I64), None),
                                    "write_i64" => (FfiOpKind::WriteI64, Type::Void, Some(Type::Ptr), Some(Type::I64), Some(Type::I64)),
                                    "read_f32" => (FfiOpKind::ReadF32, Type::F32, Some(Type::Ptr), Some(Type::I64), None),
                                    "write_f32" => (FfiOpKind::WriteF32, Type::Void, Some(Type::Ptr), Some(Type::I64), Some(Type::F32)),
                                    "read_u32" => (FfiOpKind::ReadU32, Type::I64, Some(Type::Ptr), Some(Type::I64), None),
                                    "write_u32" => (FfiOpKind::WriteU32, Type::Void, Some(Type::Ptr), Some(Type::I64), Some(Type::I64)),
                                    "read_u8" => (FfiOpKind::ReadU8, Type::I64, Some(Type::Ptr), Some(Type::I64), None),
                                    "write_u8" => (FfiOpKind::WriteU8, Type::Void, Some(Type::Ptr), Some(Type::I64), Some(Type::I64)),
                                    "read_ptr" => (FfiOpKind::ReadPtr, Type::Ptr, Some(Type::Ptr), Some(Type::I64), None),
                                    "write_ptr" => (FfiOpKind::WritePtr, Type::Void, Some(Type::Ptr), Some(Type::I64), Some(Type::Ptr)),
                                    _ => {
                                        self.parent
                                            .unsupported(span, &format!("ffi.{}()", member));
                                        return (self.alloc_reg(), Type::Void);
                                    }
                                };
                            let arg = exp1.map(|e| self.lower_expr_expected(&args[0], Some(&e)).0);
                            let arg2 = exp2.map(|e| self.lower_expr_expected(&args[1], Some(&e)).0);
                            let arg3 = exp3.map(|e| self.lower_expr_expected(&args[2], Some(&e)).0);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::FfiOp { dst, op, arg, arg2, arg3 });
                            return (dst, out_sem);
                        }
                        ("http", "query_param") => {
                            let (query, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let (key, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::HttpQueryParam {
                                dst,
                                query,
                                key,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Option(Box::new(Type::Str)));
                        }
                        ("http", "download") => {
                            let hdr_ty = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                            let (url, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let (dest, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                            let headers = if args.len() >= 3 {
                                self.lower_expr_expected(&args[2], Some(&hdr_ty)).0
                            } else {
                                let r = self.alloc_reg();
                                self.instrs.push(IrInstr::MapNew {
                                    dst: r,
                                    key_ty: IrType::Str,
                                    val_ty: IrType::Str,
                                    entries: Vec::new(),
                                });
                                r
                            };
                            let resume = if args.len() >= 4 {
                                self.lower_expr_expected(&args[3], Some(&Type::Bool)).0
                            } else {
                                let r = self.alloc_reg();
                                self.instrs.push(IrInstr::ConstBool { dst: r, val: false });
                                r
                            };
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::HttpBinaryOp {
                                dst,
                                op: HttpBinaryOpKind::Download,
                                args: vec![url, dest, headers, resume],
                                out_ty: IrType::I64,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::I64);
                        }
                        ("http", "get_bytes") => {
                            let hdr_ty = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                            let (url, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let headers = if args.len() >= 2 {
                                self.lower_expr_expected(&args[1], Some(&hdr_ty)).0
                            } else {
                                let r = self.alloc_reg();
                                self.instrs.push(IrInstr::MapNew {
                                    dst: r,
                                    key_ty: IrType::Str,
                                    val_ty: IrType::Str,
                                    entries: Vec::new(),
                                });
                                r
                            };
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::HttpBinaryOp {
                                dst,
                                op: HttpBinaryOpKind::GetBytes,
                                args: vec![url, headers],
                                out_ty: IrType::Bytes,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Bytes);
                        }
                        ("http", "post_bytes") => {
                            let hdr_ty = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                            let (url, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let (body, _) = self.lower_expr_expected(&args[1], Some(&Type::Bytes));
                            let ct = if args.len() >= 3 {
                                self.lower_expr_expected(&args[2], Some(&Type::Str)).0
                            } else {
                                let r = self.alloc_reg();
                                self.instrs.push(IrInstr::ConstStr {
                                    dst: r,
                                    val: String::new(),
                                });
                                r
                            };
                            let headers = if args.len() >= 4 {
                                self.lower_expr_expected(&args[3], Some(&hdr_ty)).0
                            } else {
                                let r = self.alloc_reg();
                                self.instrs.push(IrInstr::MapNew {
                                    dst: r,
                                    key_ty: IrType::Str,
                                    val_ty: IrType::Str,
                                    entries: Vec::new(),
                                });
                                r
                            };
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::HttpBinaryOp {
                                dst,
                                op: HttpBinaryOpKind::PostBytes,
                                args: vec![url, body, ct, headers],
                                out_ty: IrType::Bytes,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Bytes);
                        }
                        ("http", "multipart_encode") => {
                            let fields_ty = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                            let files_ty = Type::Map(Box::new(Type::Str), Box::new(Type::Bytes));
                            let (boundary, _) =
                                self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let (fields, _) =
                                self.lower_expr_expected(&args[1], Some(&fields_ty));
                            let (files, _) =
                                self.lower_expr_expected(&args[2], Some(&files_ty));
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::HttpBinaryOp {
                                dst,
                                op: HttpBinaryOpKind::MultipartEncode,
                                args: vec![boundary, fields, files],
                                out_ty: IrType::Bytes,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Bytes);
                        }
                        ("http", "multipart_parse") => {
                            let out_sem = Type::Map(Box::new(Type::Str), Box::new(Type::Bytes));
                            let (boundary, _) =
                                self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let (body, _) = self.lower_expr_expected(&args[1], Some(&Type::Bytes));
                            let dst = self.alloc_reg();
                            let out_ty = self.parent.type_to_ir(&out_sem, span);
                            self.instrs.push(IrInstr::HttpBinaryOp {
                                dst,
                                op: HttpBinaryOpKind::MultipartParse,
                                args: vec![boundary, body],
                                out_ty,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, out_sem);
                        }
                        ("http", "request_ex") => {
                            let mty = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                            let (method, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let (url, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                            let (headers, _) = self.lower_expr_expected(&args[2], Some(&mty));
                            let (body, _) = self.lower_expr_expected(&args[3], Some(&Type::Str));
                            let (opts, _) = self.lower_expr_expected(&args[4], Some(&mty));
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::HttpBinaryOp {
                                dst,
                                op: HttpBinaryOpKind::RequestEx,
                                args: vec![method, url, headers, body, opts],
                                out_ty: IrType::Response,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Response);
                        }
                        ("http", "parse_cookies") => {
                            let out_sem = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                            let (raw, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let dst = self.alloc_reg();
                            let out_ty = self.parent.type_to_ir(&out_sem, span);
                            self.instrs.push(IrInstr::HttpBinaryOp {
                                dst,
                                op: HttpBinaryOpKind::ParseCookies,
                                args: vec![raw],
                                out_ty,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, out_sem);
                        }
                        ("http", "cookie_header") => {
                            let mty = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                            let (cookies, _) = self.lower_expr_expected(&args[0], Some(&mty));
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::HttpBinaryOp {
                                dst,
                                op: HttpBinaryOpKind::CookieHeader,
                                args: vec![cookies],
                                out_ty: IrType::Str,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Str);
                        }
                        ("http", "sse") => {
                            let hdr_ty = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                            let out_sem = Type::Chan(Box::new(hdr_ty.clone()));
                            let (url, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let headers = if args.len() >= 2 {
                                self.lower_expr_expected(&args[1], Some(&hdr_ty)).0
                            } else {
                                let r = self.alloc_reg();
                                self.instrs.push(IrInstr::MapNew {
                                    dst: r,
                                    key_ty: IrType::Str,
                                    val_ty: IrType::Str,
                                    entries: Vec::new(),
                                });
                                r
                            };
                            let (body, has_body_val) = if args.len() >= 3 {
                                (self.lower_expr_expected(&args[2], Some(&Type::Str)).0, true)
                            } else {
                                let r = self.alloc_reg();
                                self.instrs.push(IrInstr::ConstStr {
                                    dst: r,
                                    val: String::new(),
                                });
                                (r, false)
                            };
                            let has_body = self.alloc_reg();
                            self.instrs.push(IrInstr::ConstBool {
                                dst: has_body,
                                val: has_body_val,
                            });
                            let method = if args.len() >= 4 {
                                self.lower_expr_expected(&args[3], Some(&Type::Str)).0
                            } else {
                                let r = self.alloc_reg();
                                self.instrs.push(IrInstr::ConstStr {
                                    dst: r,
                                    val: "GET".to_string(),
                                });
                                r
                            };
                            let dst = self.alloc_reg();
                            let out_ty = self.parent.type_to_ir(&out_sem, span);
                            self.instrs.push(IrInstr::HttpBinaryOp {
                                dst,
                                op: HttpBinaryOpKind::Sse,
                                args: vec![url, headers, body, has_body, method],
                                out_ty,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, out_sem);
                        }
                        ("http", "text") => {
                            let (status, _) = self.lower_expr_expected(&args[0], Some(&Type::I64));
                            let (body, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::HttpMakeResponse {
                                dst,
                                status,
                                content_type: None,
                                body,
                                body_json_ty: None,
                                headers: None,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Response);
                        }
                        ("http", "json") => {
                            let (status, _) = self.lower_expr_expected(&args[0], Some(&Type::I64));
                            let (mut body, val_sem) = self.lower_expr(&args[1]);
                            body = self.coerce_shape_to_list(body);
                            let val_ir = self.parent.type_to_ir(&val_sem, args[1].span);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::HttpMakeResponse {
                                dst,
                                status,
                                content_type: None,
                                body,
                                body_json_ty: Some(val_ir),
                                headers: None,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Response);
                        }
                        ("http", "sse_response") => {
                            let ev_ty = Type::Chan(Box::new(Type::Map(
                                Box::new(Type::Str),
                                Box::new(Type::Str),
                            )));
                            let (events, _) = self.lower_expr_expected(&args[0], Some(&ev_ty));
                            let status = if args.len() >= 2 {
                                let (sr, _) = self.lower_expr_expected(&args[1], Some(&Type::I64));
                                Some(sr)
                            } else {
                                None
                            };
                            let headers = if args.len() == 3 {
                                let hdr_map_ty =
                                    Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                                let (hr, _) = self.lower_expr_expected(&args[2], Some(&hdr_map_ty));
                                Some(hr)
                            } else {
                                None
                            };
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::HttpSseResponse {
                                dst,
                                events,
                                status,
                                headers,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Response);
                        }
                        ("http", "response") => {
                            let (status, _) = self.lower_expr_expected(&args[0], Some(&Type::I64));
                            let (ct, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                            let (body, _) = self.lower_expr_expected(&args[2], Some(&Type::Str));
                            let hdr_map_ty = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                            let headers = if args.len() == 4 {
                                let (hr, _) = self.lower_expr_expected(&args[3], Some(&hdr_map_ty));
                                Some(hr)
                            } else {
                                None
                            };
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::HttpMakeResponse {
                                dst,
                                status,
                                content_type: Some(ct),
                                body,
                                body_json_ty: None,
                                headers,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Response);
                        }
                        ("http", "serve") => {
                            let ExprKind::Ident(handler_fn) = &args[1].kind else {
                                self.parent.unsupported(span, "http.serve()");
                                return (self.alloc_reg(), Type::Void);
                            };
                            let (addr, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let workers = if args.len() == 3 {
                                let (wr, _) = self.lower_expr_expected(&args[2], Some(&Type::I64));
                                Some(wr)
                            } else {
                                None
                            };
                            self.instrs.push(IrInstr::HttpServe {
                                addr,
                                handler_fn: handler_fn.clone(),
                                workers,
                            });
                            return (self.alloc_reg(), Type::Void);
                        }
                        ("http", "get") => {
                            let method = self.alloc_reg();
                            self.instrs.push(IrInstr::ConstStr {
                                dst: method,
                                val: "GET".to_string(),
                            });
                            let (url, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::HttpClientRequest {
                                dst,
                                method,
                                url,
                                headers: None,
                                body: None,
                                timeout_ms: None,
                                check_status: true,
                                return_response: false,
                                auto_json_ct: false,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Str);
                        }
                        ("http", "post") => {
                            let method = self.alloc_reg();
                            self.instrs.push(IrInstr::ConstStr {
                                dst: method,
                                val: "POST".to_string(),
                            });
                            let (url, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let (body, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::HttpClientRequest {
                                dst,
                                method,
                                url,
                                headers: None,
                                body: Some(body),
                                timeout_ms: None,
                                check_status: true,
                                return_response: false,
                                auto_json_ct: true,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Str);
                        }
                        ("http", "get_json") => {
                            let Some(target_sem_ty) = self.resolve_ir_type_arg(&args[1]) else {
                                self.parent.unsupported(span, "http.get_json()");
                                return (self.alloc_reg(), Type::Void);
                            };
                            let expected_dims = match &target_sem_ty {
                                Type::Tensor(dims) => dims
                                    .iter()
                                    .map(|d| match d {
                                        Dim::Lit(n) => *n as i64,
                                        _ => -1,
                                    })
                                    .collect(),
                                _ => Vec::new(),
                            };
                            if expected_dims.len() > 2 {
                                self.parent
                                    .unsupported(span, "http.get_json() tensor rank > 2");
                                return (self.alloc_reg(), Type::Void);
                            }
                            let method = self.alloc_reg();
                            self.instrs.push(IrInstr::ConstStr {
                                dst: method,
                                val: "GET".to_string(),
                            });
                            let (url, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let raw = self.alloc_reg();
                            self.instrs.push(IrInstr::HttpClientRequest {
                                dst: raw,
                                method,
                                url,
                                headers: None,
                                body: None,
                                timeout_ms: None,
                                check_status: true,
                                return_response: false,
                                auto_json_ct: false,
                                region: ArenaRegion::Frame,
                            });
                            let target_ty = self.parent.type_to_ir(&target_sem_ty, args[1].span);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::JsonParse {
                                dst,
                                raw,
                                target_ty,
                                expected_dims,
                                try_mode: false,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, target_sem_ty);
                        }
                        ("http", "request") => {
                            let (method, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let (url, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                            let hdr_map_ty = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                            let headers = if args.len() >= 3 {
                                Some(self.lower_expr_expected(&args[2], Some(&hdr_map_ty)).0)
                            } else {
                                None
                            };
                            let body = if args.len() >= 4 {
                                Some(self.lower_expr_expected(&args[3], Some(&Type::Str)).0)
                            } else {
                                None
                            };
                            let timeout_ms = if args.len() == 5 {
                                Some(self.lower_expr_expected(&args[4], Some(&Type::I64)).0)
                            } else {
                                None
                            };
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::HttpClientRequest {
                                dst,
                                method,
                                url,
                                headers,
                                body,
                                timeout_ms,
                                check_status: false,
                                return_response: true,
                                auto_json_ct: false,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Response);
                        }
                        ("chan", "new") => {
                            let Some(elem_sem) = self.resolve_ir_type_arg(&args[0]) else {
                                self.parent.unsupported(span, "chan.new()");
                                return (self.alloc_reg(), Type::Void);
                            };
                            let elem_ty = self.parent.type_to_ir(&elem_sem, args[0].span);
                            let cap = if args.len() == 2 {
                                Some(self.lower_expr_expected(&args[1], Some(&Type::I64)).0)
                            } else {
                                None
                            };
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::ChanNew { dst, elem_ty, cap });
                            return (dst, Type::Chan(Box::new(elem_sem)));
                        }
                        ("sync", "mutex") => {
                            let (mut init_r, init_sem) = self.lower_expr(&args[0]);
                            init_r = self.coerce_shape_to_list(init_r);
                            let elem_ty = self.parent.type_to_ir(&init_sem, args[0].span);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::MutexNew {
                                dst,
                                init: init_r,
                                elem_ty,
                            });
                            return (dst, Type::Mutex(Box::new(init_sem)));
                        }
                        ("sync", "rwlock") => {
                            let (mut init_r, init_sem) = self.lower_expr(&args[0]);
                            init_r = self.coerce_shape_to_list(init_r);
                            let elem_ty = self.parent.type_to_ir(&init_sem, args[0].span);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::RwLockNew {
                                dst,
                                init: init_r,
                                elem_ty,
                            });
                            return (dst, Type::RwLock(Box::new(init_sem)));
                        }
                        ("sync", "atomic_i64") => {
                            let (init_r, _) = self.lower_expr_expected(&args[0], Some(&Type::I64));
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::AtomicNew {
                                dst,
                                init: init_r,
                                kind: AtomicKind::I64,
                            });
                            return (dst, Type::AtomicI64);
                        }
                        ("sync", "atomic_bool") => {
                            let (init_r, _) = self.lower_expr_expected(&args[0], Some(&Type::Bool));
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::AtomicNew {
                                dst,
                                init: init_r,
                                kind: AtomicKind::Bool,
                            });
                            return (dst, Type::AtomicBool);
                        }
                        ("sync", "atomic_f64") => {
                            let (init_r, _) = self.lower_expr_expected(&args[0], Some(&Type::F64));
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::AtomicNew {
                                dst,
                                init: init_r,
                                kind: AtomicKind::F64,
                            });
                            return (dst, Type::AtomicF64);
                        }
                        ("unix", "listen") => {
                            let (path, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let mode = if args.len() == 2 {
                                Some(self.lower_expr_expected(&args[1], Some(&Type::I64)).0)
                            } else {
                                None
                            };
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::UnixListen { dst, path, mode });
                            return (dst, Type::UnixListener);
                        }
                        ("unix", "connect") => {
                            let (path, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::UnixConnect { dst, path });
                            return (dst, Type::UnixStream);
                        }
                        ("net", "tcp_listen") => {
                            let (addr, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::NetOp {
                                dst,
                                op: NetOpKind::TcpListen,
                                args: vec![addr],
                                out_ty: IrType::TcpListener,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::TcpListener);
                        }
                        ("net", "tcp_connect") => {
                            let (addr, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::NetOp {
                                dst,
                                op: NetOpKind::TcpConnect,
                                args: vec![addr],
                                out_ty: IrType::TcpStream,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::TcpStream);
                        }
                        ("net", "tcp_connect_timeout") => {
                            let (addr, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let (ms, _) = self.lower_expr_expected(&args[1], Some(&Type::I64));
                            let out_sem = Type::Option(Box::new(Type::TcpStream));
                            let out_ty = self.parent.type_to_ir(&out_sem, span);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::NetOp {
                                dst,
                                op: NetOpKind::TcpConnectTimeout,
                                args: vec![addr, ms],
                                out_ty,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, out_sem);
                        }
                        ("net", "tls_upgrade") => {
                            let (stream, _) = self.lower_expr_expected(&args[0], Some(&Type::TcpStream));
                            let (host, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                            let (ca, _) = self.lower_expr_expected(&args[2], Some(&Type::Str));
                            let out_sem = Type::Result(Box::new(Type::Bool), Box::new(Type::Str));
                            let out_ty = self.parent.type_to_ir(&out_sem, span);
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::NetOp {
                                dst,
                                op: NetOpKind::TcpTlsUpgrade,
                                args: vec![stream, host, ca],
                                out_ty,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, out_sem);
                        }
                        ("net", "udp_bind") => {
                            let (addr, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::NetOp {
                                dst,
                                op: NetOpKind::UdpBind,
                                args: vec![addr],
                                out_ty: IrType::UdpSocket,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::UdpSocket);
                        }
                        ("ws", "listen") => {
                            let (addr, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::NetOp {
                                dst,
                                op: NetOpKind::WsListen,
                                args: vec![addr],
                                out_ty: IrType::WsListener,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::WsListener);
                        }
                        ("ws", "connect") => {
                            let hdr_ty = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                            let (url, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let headers = if args.len() == 2 {
                                self.lower_expr_expected(&args[1], Some(&hdr_ty)).0
                            } else {
                                let r = self.alloc_reg();
                                self.instrs.push(IrInstr::MapNew {
                                    dst: r,
                                    key_ty: IrType::Str,
                                    val_ty: IrType::Str,
                                    entries: Vec::new(),
                                });
                                r
                            };
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::NetOp {
                                dst,
                                op: NetOpKind::WsConnect,
                                args: vec![url, headers],
                                out_ty: IrType::WsConn,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::WsConn);
                        }
                        ("mcp", "tool") => {
                            let ExprKind::Ident(handler_fn) = &args[2].kind else {
                                self.parent.unsupported(span, "mcp.tool()");
                                return (self.alloc_reg(), Type::Void);
                            };
                            let Some(sig) = self.parent.checked.functions.get(handler_fn).cloned() else {
                                self.parent.unsupported(span, "mcp.tool()");
                                return (self.alloc_reg(), Type::Void);
                            };
                            let input_schema = sig.params.first().and_then(|(_, pt)| match pt {
                                Type::Schema(s) => Some(s.clone()),
                                _ => None,
                            });
                            let input_json_schema = if let Some(ref sname) = input_schema {
                                #[cfg(feature = "pure_std")]
                                {
                                    self.parent.unsupported(
                                        span,
                                        &format!("mcp.tool({}) in mora-fast (use full mora)", sname),
                                    );
                                    return (self.alloc_reg(), Type::Void);
                                }
                                #[cfg(not(feature = "pure_std"))]
                                match crate::runtime::schema_to_json_schema(
                                    sname,
                                    &self.parent.checked.schemas,
                                ) {
                                    Ok(v) => {
                                        serde_json::to_string(&v).unwrap_or_else(|_| "{}".to_string())
                                    }
                                    Err(_) => {
                                        self.parent
                                            .unsupported(span, &format!("mcp.tool({})", sname));
                                        return (self.alloc_reg(), Type::Void);
                                    }
                                }
                            } else {
                                "{\"type\":\"object\",\"properties\":{},\"additionalProperties\":false}".to_string()
                            };
                            let ret_ty = self.parent.type_to_ir(&sig.return_type, span);
                            let (name, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let (description, _) =
                                self.lower_expr_expected(&args[1], Some(&Type::Str));
                            self.instrs.push(IrInstr::McpRegisterTool {
                                name,
                                description,
                                handler_fn: handler_fn.clone(),
                                input_schema,
                                input_json_schema,
                                ret_ty,
                            });
                            return (self.alloc_reg(), Type::Void);
                        }
                        ("mcp", "dispatch_jsonrpc") => {
                            let (body, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let (server_name, _) =
                                self.lower_expr_expected(&args[1], Some(&Type::Str));
                            let (server_version, _) =
                                self.lower_expr_expected(&args[2], Some(&Type::Str));
                            let dst = self.alloc_reg();
                            self.instrs.push(IrInstr::McpDispatchJsonrpc {
                                dst,
                                body,
                                server_name,
                                server_version,
                                region: ArenaRegion::Frame,
                            });
                            return (dst, Type::Str);
                        }
                        ("mcp", "serve_stdio") => {
                            let (server_name, _) =
                                self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let (server_version, _) =
                                self.lower_expr_expected(&args[1], Some(&Type::Str));
                            self.instrs.push(IrInstr::McpServeStdio {
                                server_name,
                                server_version,
                            });
                            return (self.alloc_reg(), Type::Void);
                        }
                        ("mcp", "serve_http") => {
                            let (addr, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                            let (server_name, _) =
                                self.lower_expr_expected(&args[1], Some(&Type::Str));
                            let (server_version, _) =
                                self.lower_expr_expected(&args[2], Some(&Type::Str));
                            let workers = if args.len() == 4 {
                                let (wr, _) = self.lower_expr_expected(&args[3], Some(&Type::I64));
                                Some(wr)
                            } else {
                                None
                            };
                            self.instrs.push(IrInstr::McpServeHttp {
                                addr,
                                server_name,
                                server_version,
                                workers,
                            });
                            return (self.alloc_reg(), Type::Void);
                        }
                        ("db", member) => {
                            let str_list_ty = Type::List(Box::new(Type::Str));
                            match member {
                                "exec" => {
                                    let (path, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                                    let (sql, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                                    let dst = self.alloc_reg();
                                    self.instrs.push(IrInstr::DbOp {
                                        dst,
                                        op: DbOpKind::Exec,
                                        args: vec![path, sql],
                                        schema: None,
                                        out_ty: IrType::I64,
                                        region: ArenaRegion::Frame,
                                    });
                                    return (dst, Type::I64);
                                }
                                "exec_params" => {
                                    let (path, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                                    let (sql, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                                    let (mut params, _) =
                                        self.lower_expr_expected(&args[2], Some(&str_list_ty));
                                    params = self.coerce_shape_to_list(params);
                                    let dst = self.alloc_reg();
                                    self.instrs.push(IrInstr::DbOp {
                                        dst,
                                        op: DbOpKind::ExecParams,
                                        args: vec![path, sql, params],
                                        schema: None,
                                        out_ty: IrType::I64,
                                        region: ArenaRegion::Frame,
                                    });
                                    return (dst, Type::I64);
                                }
                                "try_exec" | "try_exec_params" => {
                                    let with_params = member == "try_exec_params";
                                    let (path, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                                    let (sql, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                                    let mut op_args = vec![path, sql];
                                    if with_params {
                                        let (params, _) =
                                            self.lower_expr_expected(&args[2], Some(&str_list_ty));
                                        op_args.push(self.coerce_shape_to_list(params));
                                    }
                                    let res_ty = Type::Result(Box::new(Type::I64), Box::new(Type::Str));
                                    let out_ty = self.parent.type_to_ir(&res_ty, span);
                                    let dst = self.alloc_reg();
                                    self.instrs.push(IrInstr::DbOp {
                                        dst,
                                        op: if with_params { DbOpKind::TryExecParams } else { DbOpKind::TryExec },
                                        args: op_args,
                                        schema: None,
                                        out_ty,
                                        region: ArenaRegion::Frame,
                                    });
                                    return (dst, res_ty);
                                }
                                "query" => {
                                    let Some(Type::Schema(sname)) = self.resolve_ir_type_arg(&args[2]) else {
                                        self.parent.unsupported(span, "db.query()");
                                        return (self.alloc_reg(), Type::Void);
                                    };
                                    let (path, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                                    let (sql, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                                    let out_sem = Type::List(Box::new(Type::Schema(sname.clone())));
                                    let out_ty = self.parent.type_to_ir(&out_sem, span);
                                    let dst = self.alloc_reg();
                                    self.instrs.push(IrInstr::DbOp {
                                        dst,
                                        op: DbOpKind::Query,
                                        args: vec![path, sql],
                                        schema: Some(sname),
                                        out_ty,
                                        region: ArenaRegion::Frame,
                                    });
                                    return (dst, out_sem);
                                }
                                "query_params" => {
                                    let Some(Type::Schema(sname)) = self.resolve_ir_type_arg(&args[3]) else {
                                        self.parent.unsupported(span, "db.query_params()");
                                        return (self.alloc_reg(), Type::Void);
                                    };
                                    let (path, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                                    let (sql, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                                    let (mut params, _) =
                                        self.lower_expr_expected(&args[2], Some(&str_list_ty));
                                    params = self.coerce_shape_to_list(params);
                                    let out_sem = Type::List(Box::new(Type::Schema(sname.clone())));
                                    let out_ty = self.parent.type_to_ir(&out_sem, span);
                                    let dst = self.alloc_reg();
                                    self.instrs.push(IrInstr::DbOp {
                                        dst,
                                        op: DbOpKind::QueryParams,
                                        args: vec![path, sql, params],
                                        schema: Some(sname),
                                        out_ty,
                                        region: ArenaRegion::Frame,
                                    });
                                    return (dst, out_sem);
                                }
                                "put_vec" => {
                                    let (path, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                                    let (table, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                                    let (key, _) = self.lower_expr_expected(&args[2], Some(&Type::Str));
                                    let (vec_r, _) = self.lower_expr(&args[3]);
                                    let dst = self.alloc_reg();
                                    self.instrs.push(IrInstr::DbOp {
                                        dst,
                                        op: DbOpKind::PutVec,
                                        args: vec![path, table, key, vec_r],
                                        schema: None,
                                        out_ty: IrType::Void,
                                        region: ArenaRegion::Frame,
                                    });
                                    return (dst, Type::Void);
                                }
                                "get_vec" => {
                                    let (path, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                                    let (table, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                                    let (key, _) = self.lower_expr_expected(&args[2], Some(&Type::Str));
                                    let dst = self.alloc_reg();
                                    let out_ty = IrType::Tensor { rank: 1 };
                                    self.instrs.push(IrInstr::DbOp {
                                        dst,
                                        op: DbOpKind::GetVec,
                                        args: vec![path, table, key],
                                        schema: None,
                                        out_ty,
                                        region: ArenaRegion::Frame,
                                    });
                                    return (
                                        dst,
                                        Type::UncheckedTensor {
                                            rank: Some(1),
                                            source: "db.get_vec".to_string(),
                                        },
                                    );
                                }
                                "load_vecs" => {
                                    let (path, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                                    let (table, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                                    let dst = self.alloc_reg();
                                    let out_ty = IrType::Tensor { rank: 2 };
                                    self.instrs.push(IrInstr::DbOp {
                                        dst,
                                        op: DbOpKind::LoadVecs,
                                        args: vec![path, table],
                                        schema: None,
                                        out_ty,
                                        region: ArenaRegion::Frame,
                                    });
                                    return (
                                        dst,
                                        Type::UncheckedTensor {
                                            rank: Some(2),
                                            source: "db.load_vecs".to_string(),
                                        },
                                    );
                                }
                                "load_vecs_by_keys" => {
                                    let (path, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                                    let (table, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                                    let (mut keys, _) =
                                        self.lower_expr_expected(&args[2], Some(&str_list_ty));
                                    keys = self.coerce_shape_to_list(keys);
                                    let dst = self.alloc_reg();
                                    let out_ty = IrType::Tensor { rank: 2 };
                                    self.instrs.push(IrInstr::DbOp {
                                        dst,
                                        op: DbOpKind::LoadVecsByKeys,
                                        args: vec![path, table, keys],
                                        schema: None,
                                        out_ty,
                                        region: ArenaRegion::Frame,
                                    });
                                    return (
                                        dst,
                                        Type::UncheckedTensor {
                                            rank: Some(2),
                                            source: "db.load_vecs_by_keys".to_string(),
                                        },
                                    );
                                }
                                "vec_keys" => {
                                    let (path, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                                    let (table, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                                    let out_sem = str_list_ty;
                                    let out_ty = self.parent.type_to_ir(&out_sem, span);
                                    let dst = self.alloc_reg();
                                    self.instrs.push(IrInstr::DbOp {
                                        dst,
                                        op: DbOpKind::VecKeys,
                                        args: vec![path, table],
                                        schema: None,
                                        out_ty,
                                        region: ArenaRegion::Frame,
                                    });
                                    return (dst, out_sem);
                                }
                                "delete_vec" => {
                                    let (path, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                                    let (table, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                                    let (key, _) = self.lower_expr_expected(&args[2], Some(&Type::Str));
                                    let dst = self.alloc_reg();
                                    self.instrs.push(IrInstr::DbOp {
                                        dst,
                                        op: DbOpKind::DeleteVec,
                                        args: vec![path, table, key],
                                        schema: None,
                                        out_ty: IrType::Bool,
                                        region: ArenaRegion::Frame,
                                    });
                                    return (dst, Type::Bool);
                                }
                                _ => {
                                    self.parent
                                        .unsupported(span, &format!("db.{}()", member));
                                    return (self.alloc_reg(), Type::Void);
                                }
                            }
                        }
                        _ if matches!(
                            ns.as_str(),
                            "llm"
                                | "calibrate"
                                | "http"
                                | "toml"
                                | "yaml"
                                | "gzip"
                                | "zip"
                                | "env"
                                | "fs"
                                | "gguf"
                                | "py"
                                | "io"
                                | "os"
                                | "proc"
                                | "sync"
                        ) =>
                        {
                            self.parent
                                .unsupported(span, &format!("{}.{}()", ns, field));
                            return (self.alloc_reg(), Type::Void);
                        }
                        _ => {}
                    }
                }
            }
            if let Some(Type::Schema(tname) | Type::Enum(tname)) = self.infer_lvalue_type(object) {
                let mkey = impl_method_key(&tname, field);
                if let Some(sig) = self.parent.checked.functions.get(&mkey).cloned() {
                    if self.parent.checked.method_receivers.get(&mkey).copied()
                        == Some(SelfKind::MutValue)
                    {
                        if let Some((var_id, target_sem_ty, steps, _)) =
                            self.lower_lvalue_path(object)
                        {
                            let target_ir = self.parent.type_to_ir(&target_sem_ty, span);
                            return self.lower_fn_sig_call(
                                &mkey,
                                &sig,
                                Some(target_sem_ty),
                                None,
                                args,
                                span,
                                Some((var_id, steps, target_ir)),
                            );
                        }
                        return (self.alloc_reg(), Type::Void);
                    }
                    let (obj_reg, obj_ty) = self.lower_expr(object);
                    return self.lower_fn_sig_call(
                        &mkey,
                        &sig,
                        Some(obj_ty),
                        Some(obj_reg),
                        args,
                        span,
                        None,
                    );
                }
            }
            if field == "push" && matches!(self.infer_lvalue_type(object), Some(Type::List(_))) {
                if let Some((var_id, Type::List(elem_sem), steps, _)) =
                    self.lower_lvalue_path(object)
                {
                    let (mut val_reg, _) = self.lower_expr_expected(&args[0], Some(&elem_sem));
                    val_reg = self.coerce_shape_to_list(val_reg);
                    let elem_ir = self.parent.type_to_ir(&elem_sem, span);
                    self.instrs.push(IrInstr::ListPush {
                        var: var_id,
                        path: steps,
                        val: val_reg,
                        elem_ty: elem_ir,
                    });
                    return (self.alloc_reg(), Type::Void);
                }
            }
            if field == "remove" && matches!(self.infer_lvalue_type(object), Some(Type::Map(_, _))) {
                if let Some((var_id, Type::Map(k_sem, v_sem), steps, _)) =
                    self.lower_lvalue_path(object)
                {
                    let (key_r, _) = self.lower_expr_expected(&args[0], Some(&k_sem));
                    let key_ir = self.parent.type_to_ir(&k_sem, span);
                    let val_ir = self.parent.type_to_ir(&v_sem, span);
                    let dst = self.alloc_reg();
                    self.instrs.push(IrInstr::MapRemove {
                        dst,
                        var: var_id,
                        path: steps,
                        key: key_r,
                        key_ty: key_ir,
                        val_ty: val_ir,
                    });
                    return (dst, Type::Bool);
                }
            }
            if matches!(field.as_str(), "push" | "append" | "clear")
                && matches!(self.infer_lvalue_type(object), Some(Type::Bytes))
            {
                if let Some((var_id, Type::Bytes, steps, _)) = self.lower_lvalue_path(object) {
                    let (op, arg) = match field.as_str() {
                        "push" => {
                            let (v, _) = self.lower_expr_expected(&args[0], Some(&Type::I64));
                            (BytesMutOpKind::Push, Some(v))
                        }
                        "append" => {
                            let (v, _) = self.lower_expr_expected(&args[0], Some(&Type::Bytes));
                            (BytesMutOpKind::Append, Some(v))
                        }
                        "clear" => (BytesMutOpKind::Clear, None),
                        _ => unreachable!(),
                    };
                    self.instrs.push(IrInstr::BytesMutOp {
                        var: var_id,
                        path: steps,
                        op,
                        arg,
                    });
                    return (self.alloc_reg(), Type::Void);
                }
            }
            if matches!(
                field.as_str(),
                "len"
                    | "get"
                    | "has"
                    | "keys"
                    | "values"
                    | "slice"
                    | "concat"
                    | "to_str"
                    | "to_hex"
                    | "to_base64"
                    | "to_base64url"
                    | "to_list"
                    | "is_some"
                    | "is_none"
                    | "is_ok"
                    | "is_err"
                    | "unwrap_or"
                    | "ok"
                    | "err"
                    | "header"
                    | "header_all"
                    | "send"
                    | "try_send"
                    | "recv"
                    | "try_recv"
                    | "close"
                    | "is_closed"
                    | "set"
                    | "swap"
                    | "lock"
                    | "unlock"
                    | "try_lock"
                    | "read_lock"
                    | "read_unlock"
                    | "write_lock"
                    | "write_unlock"
                    | "try_read_lock"
                    | "try_write_lock"
                    | "load"
                    | "store"
                    | "compare_exchange"
                    | "fetch_add"
                    | "fetch_sub"
                    | "fetch_and"
                    | "fetch_or"
                    | "fetch_xor"
                    | "accept"
                    | "path"
                    | "read_line"
                    | "write"
                    | "write_line"
                    | "write_bytes"
                    | "read"
                    | "read_exact"
                    | "local_addr"
                    | "peer_addr"
                    | "send_to"
                    | "last_peer"
                    | "send_text"
                    | "send_bytes"
                    | "recv_text"
                    | "ping"
                    | "pid"
                    | "is_alive"
                    | "close_stdin"
                    | "read_stderr_line"
                    | "try_read_line"
                    | "wait"
                    | "kill"
            ) {
                let (obj_reg, obj_ty) = self.lower_expr(object);
                if let Type::Schema(ref tname) | Type::Enum(ref tname) = obj_ty {
                    let mkey = impl_method_key(tname, field);
                    if let Some(sig) = self.parent.checked.functions.get(&mkey).cloned() {
                        return self.lower_fn_sig_call(
                            &mkey,
                            &sig,
                            Some(obj_ty),
                            Some(obj_reg),
                            args,
                            span,
                            None,
                        );
                    }
                }
                match (field.as_str(), obj_ty) {
                    ("len", Type::Str) => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::StrLen { dst, src: obj_reg });
                        return (dst, Type::I64);
                    }
                    ("len", Type::List(_)) if self.reg_is_shape_list.contains(&obj_reg) => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::ShapeLen { dst, src: obj_reg });
                        return (dst, Type::I64);
                    }
                    ("len", Type::List(_)) => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::ListLen { dst, src: obj_reg });
                        return (dst, Type::I64);
                    }
                    ("len", Type::Map(_, _)) => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::MapLen { dst, src: obj_reg });
                        return (dst, Type::I64);
                    }
                    ("len", Type::Chan(_)) => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::ChanLen { dst, chan: obj_reg });
                        return (dst, Type::I64);
                    }
                    ("len", Type::Bytes) => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::BytesOp {
                            dst,
                            op: BytesOpKind::Len,
                            args: vec![obj_reg],
                            out_ty: IrType::I64,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::I64);
                    }
                    ("get", Type::Bytes) => {
                        let (idx_r, _) = self.lower_expr_expected(&args[0], Some(&Type::I64));
                        let out_sem = Type::Option(Box::new(Type::I64));
                        let out_ir = self.parent.type_to_ir(&out_sem, span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::BytesOp {
                            dst,
                            op: BytesOpKind::Get,
                            args: vec![obj_reg, idx_r],
                            out_ty: out_ir,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, out_sem);
                    }
                    ("slice", Type::Bytes) => {
                        let (start_r, _) = self.lower_expr_expected(&args[0], Some(&Type::I64));
                        let (end_r, _) = self.lower_expr_expected(&args[1], Some(&Type::I64));
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::BytesOp {
                            dst,
                            op: BytesOpKind::Slice,
                            args: vec![obj_reg, start_r, end_r],
                            out_ty: IrType::Bytes,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Bytes);
                    }
                    ("concat", Type::Bytes) => {
                        let (other_r, _) = self.lower_expr_expected(&args[0], Some(&Type::Bytes));
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::BytesOp {
                            dst,
                            op: BytesOpKind::Concat,
                            args: vec![obj_reg, other_r],
                            out_ty: IrType::Bytes,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Bytes);
                    }
                    ("to_str" | "to_hex" | "to_base64" | "to_base64url", Type::Bytes) => {
                        let op = match field.as_str() {
                            "to_str" => BytesOpKind::ToStr,
                            "to_hex" => BytesOpKind::ToHex,
                            "to_base64" => BytesOpKind::ToBase64,
                            "to_base64url" => BytesOpKind::ToBase64Url,
                            _ => unreachable!(),
                        };
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::BytesOp {
                            dst,
                            op,
                            args: vec![obj_reg],
                            out_ty: IrType::Str,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Str);
                    }
                    ("to_list", Type::Bytes) => {
                        let out_sem = Type::List(Box::new(Type::I64));
                        let out_ir = self.parent.type_to_ir(&out_sem, span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::BytesOp {
                            dst,
                            op: BytesOpKind::ToList,
                            args: vec![obj_reg],
                            out_ty: out_ir,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, out_sem);
                    }
                    ("send" | "try_send", Type::Chan(elem_sem)) => {
                        let (mut val_r, _) = self.lower_expr_expected(&args[0], Some(&elem_sem));
                        val_r = self.coerce_shape_to_list(val_r);
                        let elem_ty = self.parent.type_to_ir(&elem_sem, span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::ChanSend {
                            dst,
                            chan: obj_reg,
                            val: val_r,
                            elem_ty,
                            try_only: field == "try_send",
                        });
                        return (dst, Type::Bool);
                    }
                    ("recv" | "try_recv", Type::Chan(elem_sem)) => {
                        let timeout_ms = if field == "recv" && args.len() == 1 {
                            Some(self.lower_expr_expected(&args[0], Some(&Type::I64)).0)
                        } else {
                            None
                        };
                        let elem_ty = self.parent.type_to_ir(&elem_sem, span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::ChanRecv {
                            dst,
                            chan: obj_reg,
                            elem_ty,
                            timeout_ms,
                            try_only: field == "try_recv",
                        });
                        return (dst, Type::Option(elem_sem));
                    }
                    ("close", Type::Chan(_)) => {
                        self.instrs.push(IrInstr::ChanClose { chan: obj_reg });
                        return (self.alloc_reg(), Type::Void);
                    }
                    ("is_closed", Type::Chan(_)) => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::ChanIsClosed { dst, chan: obj_reg });
                        return (dst, Type::Bool);
                    }
                    ("get", Type::Mutex(elem_sem)) => {
                        let elem_ty = self.parent.type_to_ir(&elem_sem, span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::MutexOp {
                            dst,
                            mutex: obj_reg,
                            op: MutexOpKind::Get,
                            arg: None,
                            elem_ty,
                        });
                        return (dst, *elem_sem);
                    }
                    ("set" | "swap", Type::Mutex(elem_sem)) => {
                        let (mut val_r, _) = self.lower_expr_expected(&args[0], Some(&elem_sem));
                        val_r = self.coerce_shape_to_list(val_r);
                        let elem_ty = self.parent.type_to_ir(&elem_sem, span);
                        let dst = self.alloc_reg();
                        let op = if field == "set" {
                            MutexOpKind::Set
                        } else {
                            MutexOpKind::Swap
                        };
                        self.instrs.push(IrInstr::MutexOp {
                            dst,
                            mutex: obj_reg,
                            op,
                            arg: Some(val_r),
                            elem_ty,
                        });
                        return (dst, if field == "set" { Type::Void } else { *elem_sem });
                    }
                    ("lock" | "unlock" | "try_lock", Type::Mutex(elem_sem)) => {
                        let elem_ty = self.parent.type_to_ir(&elem_sem, span);
                        let dst = self.alloc_reg();
                        let op = match field.as_str() {
                            "lock" => MutexOpKind::Lock,
                            "unlock" => MutexOpKind::Unlock,
                            _ => MutexOpKind::TryLock,
                        };
                        self.instrs.push(IrInstr::MutexOp {
                            dst,
                            mutex: obj_reg,
                            op,
                            arg: None,
                            elem_ty,
                        });
                        return (
                            dst,
                            if field == "try_lock" {
                                Type::Bool
                            } else {
                                Type::Void
                            },
                        );
                    }
                    ("get", Type::RwLock(elem_sem)) => {
                        let elem_ty = self.parent.type_to_ir(&elem_sem, span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::RwLockOp {
                            dst,
                            rwlock: obj_reg,
                            op: RwLockOpKind::Get,
                            arg: None,
                            elem_ty,
                        });
                        return (dst, *elem_sem);
                    }
                    ("set" | "swap", Type::RwLock(elem_sem)) => {
                        let (mut val_r, _) = self.lower_expr_expected(&args[0], Some(&elem_sem));
                        val_r = self.coerce_shape_to_list(val_r);
                        let elem_ty = self.parent.type_to_ir(&elem_sem, span);
                        let dst = self.alloc_reg();
                        let op = if field == "set" {
                            RwLockOpKind::Set
                        } else {
                            RwLockOpKind::Swap
                        };
                        self.instrs.push(IrInstr::RwLockOp {
                            dst,
                            rwlock: obj_reg,
                            op,
                            arg: Some(val_r),
                            elem_ty,
                        });
                        return (dst, if field == "set" { Type::Void } else { *elem_sem });
                    }
                    (m @ ("read_lock" | "read_unlock" | "write_lock" | "write_unlock" | "try_read_lock" | "try_write_lock"), Type::RwLock(elem_sem)) => {
                        let elem_ty = self.parent.type_to_ir(&elem_sem, span);
                        let dst = self.alloc_reg();
                        let op = match m {
                            "read_lock" => RwLockOpKind::ReadLock,
                            "read_unlock" => RwLockOpKind::ReadUnlock,
                            "write_lock" => RwLockOpKind::WriteLock,
                            "write_unlock" => RwLockOpKind::WriteUnlock,
                            "try_read_lock" => RwLockOpKind::ReadTryLock,
                            _ => RwLockOpKind::WriteTryLock,
                        };
                        self.instrs.push(IrInstr::RwLockOp {
                            dst,
                            rwlock: obj_reg,
                            op,
                            arg: None,
                            elem_ty,
                        });
                        let is_try = m.starts_with("try_");
                        return (
                            dst,
                            if is_try { Type::Bool } else { Type::Void },
                        );
                    }
                    (m @ ("load" | "store" | "swap" | "compare_exchange" | "fetch_add" | "fetch_sub" | "fetch_and" | "fetch_or" | "fetch_xor"), ty @ (Type::AtomicI64 | Type::AtomicBool | Type::AtomicF64)) => {
                        let (kind, val_ty) = match ty {
                            Type::AtomicI64 => (AtomicKind::I64, Type::I64),
                            Type::AtomicBool => (AtomicKind::Bool, Type::Bool),
                            _ => (AtomicKind::F64, Type::F64),
                        };
                        let op = match m {
                            "load" => AtomicOpKind::Load,
                            "store" => AtomicOpKind::Store,
                            "swap" => AtomicOpKind::Swap,
                            "compare_exchange" => AtomicOpKind::CompareExchange,
                            "fetch_add" => AtomicOpKind::FetchAdd,
                            "fetch_sub" => AtomicOpKind::FetchSub,
                            "fetch_and" => AtomicOpKind::FetchAnd,
                            "fetch_or" => AtomicOpKind::FetchOr,
                            _ => AtomicOpKind::FetchXor,
                        };
                        let arg = if args.is_empty() {
                            None
                        } else {
                            Some(self.lower_expr_expected(&args[0], Some(&val_ty)).0)
                        };
                        let arg2 = if args.len() > 1 {
                            Some(self.lower_expr_expected(&args[1], Some(&val_ty)).0)
                        } else {
                            None
                        };
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::AtomicOp {
                            dst,
                            atomic: obj_reg,
                            op,
                            arg,
                            arg2,
                            kind,
                        });
                        let ret = match m {
                            "load" | "swap" | "fetch_add" | "fetch_sub" | "fetch_and"
                            | "fetch_or" | "fetch_xor" => val_ty,
                            "compare_exchange" => Type::Bool,
                            _ => Type::Void,
                        };
                        return (dst, ret);
                    }
                    ("accept", Type::UnixListener) => {
                        let timeout_ms = if args.len() == 1 {
                            Some(self.lower_expr_expected(&args[0], Some(&Type::I64)).0)
                        } else {
                            None
                        };
                        let out_sem = Type::Option(Box::new(Type::UnixStream));
                        let out_ty = self.parent.type_to_ir(&out_sem, span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::UnixOp {
                            dst,
                            target: obj_reg,
                            op: UnixOpKind::Accept,
                            arg: timeout_ms,
                            out_ty,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, out_sem);
                    }
                    ("accept", Type::TcpListener) => {
                        let timeout_ms = if args.len() == 1 {
                            self.lower_expr_expected(&args[0], Some(&Type::I64)).0
                        } else {
                            let r = self.alloc_reg();
                            self.instrs.push(IrInstr::ConstInt { dst: r, val: -1 });
                            r
                        };
                        let out_sem = Type::Option(Box::new(Type::TcpStream));
                        let out_ty = self.parent.type_to_ir(&out_sem, span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::NetOp {
                            dst,
                            op: NetOpKind::TcpAccept,
                            args: vec![obj_reg, timeout_ms],
                            out_ty,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, out_sem);
                    }
                    ("close", Type::TcpListener) => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::NetOp {
                            dst,
                            op: NetOpKind::TcpCloseListener,
                            args: vec![obj_reg],
                            out_ty: IrType::Void,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Void);
                    }
                    ("local_addr", Type::TcpListener) => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::NetOp {
                            dst,
                            op: NetOpKind::TcpListenerLocalAddr,
                            args: vec![obj_reg],
                            out_ty: IrType::Str,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Str);
                    }
                    ("read", Type::TcpStream) => {
                        let (max_b, _) = self.lower_expr_expected(&args[0], Some(&Type::I64));
                        let out_sem = Type::Option(Box::new(Type::Bytes));
                        let out_ty = self.parent.type_to_ir(&out_sem, span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::NetOp {
                            dst,
                            op: NetOpKind::TcpRead,
                            args: vec![obj_reg, max_b],
                            out_ty,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, out_sem);
                    }
                    ("read_exact", Type::TcpStream) => {
                        let (n_r, _) = self.lower_expr_expected(&args[0], Some(&Type::I64));
                        let out_sem = Type::Option(Box::new(Type::Bytes));
                        let out_ty = self.parent.type_to_ir(&out_sem, span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::NetOp {
                            dst,
                            op: NetOpKind::TcpReadExact,
                            args: vec![obj_reg, n_r],
                            out_ty,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, out_sem);
                    }
                    ("read_line", Type::TcpStream) => {
                        let timeout_ms = if args.len() == 1 {
                            self.lower_expr_expected(&args[0], Some(&Type::I64)).0
                        } else {
                            let r = self.alloc_reg();
                            self.instrs.push(IrInstr::ConstInt { dst: r, val: -1 });
                            r
                        };
                        let out_sem = Type::Option(Box::new(Type::Str));
                        let out_ty = self.parent.type_to_ir(&out_sem, span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::NetOp {
                            dst,
                            op: NetOpKind::TcpReadLine,
                            args: vec![obj_reg, timeout_ms],
                            out_ty,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, out_sem);
                    }
                    ("write", Type::TcpStream) => {
                        let (data_r, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::NetOp {
                            dst,
                            op: NetOpKind::TcpWriteStr,
                            args: vec![obj_reg, data_r],
                            out_ty: IrType::I64,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::I64);
                    }
                    ("write_bytes", Type::TcpStream) => {
                        let (data_r, _) = self.lower_expr_expected(&args[0], Some(&Type::Bytes));
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::NetOp {
                            dst,
                            op: NetOpKind::TcpWriteBytes,
                            args: vec![obj_reg, data_r],
                            out_ty: IrType::I64,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::I64);
                    }
                    ("local_addr", Type::TcpStream) => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::NetOp {
                            dst,
                            op: NetOpKind::TcpStreamLocalAddr,
                            args: vec![obj_reg],
                            out_ty: IrType::Str,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Str);
                    }
                    ("peer_addr", Type::TcpStream) => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::NetOp {
                            dst,
                            op: NetOpKind::TcpStreamPeerAddr,
                            args: vec![obj_reg],
                            out_ty: IrType::Str,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Str);
                    }
                    ("close", Type::TcpStream) => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::NetOp {
                            dst,
                            op: NetOpKind::TcpCloseStream,
                            args: vec![obj_reg],
                            out_ty: IrType::Void,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Void);
                    }
                    ("send_to", Type::UdpSocket) => {
                        let (data_r, _) = self.lower_expr_expected(&args[0], Some(&Type::Bytes));
                        let (addr_r, _) = self.lower_expr_expected(&args[1], Some(&Type::Str));
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::NetOp {
                            dst,
                            op: NetOpKind::UdpSendTo,
                            args: vec![obj_reg, data_r, addr_r],
                            out_ty: IrType::I64,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::I64);
                    }
                    ("recv", Type::UdpSocket) => {
                        let (max_b, _) = self.lower_expr_expected(&args[0], Some(&Type::I64));
                        let out_sem = Type::Option(Box::new(Type::Bytes));
                        let out_ty = self.parent.type_to_ir(&out_sem, span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::NetOp {
                            dst,
                            op: NetOpKind::UdpRecv,
                            args: vec![obj_reg, max_b],
                            out_ty,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, out_sem);
                    }
                    ("last_peer", Type::UdpSocket) => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::NetOp {
                            dst,
                            op: NetOpKind::UdpLastPeer,
                            args: vec![obj_reg],
                            out_ty: IrType::Str,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Str);
                    }
                    ("local_addr", Type::UdpSocket) => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::NetOp {
                            dst,
                            op: NetOpKind::UdpLocalAddr,
                            args: vec![obj_reg],
                            out_ty: IrType::Str,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Str);
                    }
                    ("close", Type::UdpSocket) => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::NetOp {
                            dst,
                            op: NetOpKind::UdpClose,
                            args: vec![obj_reg],
                            out_ty: IrType::Void,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Void);
                    }
                    ("accept", Type::WsListener) => {
                        let timeout_ms = if args.len() == 1 {
                            self.lower_expr_expected(&args[0], Some(&Type::I64)).0
                        } else {
                            let r = self.alloc_reg();
                            self.instrs.push(IrInstr::ConstInt { dst: r, val: -1 });
                            r
                        };
                        let out_sem = Type::Option(Box::new(Type::WsConn));
                        let out_ty = self.parent.type_to_ir(&out_sem, span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::NetOp {
                            dst,
                            op: NetOpKind::WsAccept,
                            args: vec![obj_reg, timeout_ms],
                            out_ty,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, out_sem);
                    }
                    ("local_addr", Type::WsListener) => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::NetOp {
                            dst,
                            op: NetOpKind::WsListenerLocalAddr,
                            args: vec![obj_reg],
                            out_ty: IrType::Str,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Str);
                    }
                    ("close", Type::WsListener) => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::NetOp {
                            dst,
                            op: NetOpKind::WsCloseListener,
                            args: vec![obj_reg],
                            out_ty: IrType::Void,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Void);
                    }
                    ("send_text", Type::WsConn) => {
                        let (msg_r, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::NetOp {
                            dst,
                            op: NetOpKind::WsSendText,
                            args: vec![obj_reg, msg_r],
                            out_ty: IrType::Void,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Void);
                    }
                    ("send_bytes", Type::WsConn) => {
                        let (data_r, _) = self.lower_expr_expected(&args[0], Some(&Type::Bytes));
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::NetOp {
                            dst,
                            op: NetOpKind::WsSendBytes,
                            args: vec![obj_reg, data_r],
                            out_ty: IrType::Void,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Void);
                    }
                    ("recv", Type::WsConn) => {
                        let timeout_ms = if args.len() == 1 {
                            self.lower_expr_expected(&args[0], Some(&Type::I64)).0
                        } else {
                            let r = self.alloc_reg();
                            self.instrs.push(IrInstr::ConstInt { dst: r, val: -1 });
                            r
                        };
                        let out_sem = Type::Option(Box::new(Type::Bytes));
                        let out_ty = self.parent.type_to_ir(&out_sem, span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::NetOp {
                            dst,
                            op: NetOpKind::WsRecv,
                            args: vec![obj_reg, timeout_ms],
                            out_ty,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, out_sem);
                    }
                    ("recv_text", Type::WsConn) => {
                        let timeout_ms = if args.len() == 1 {
                            self.lower_expr_expected(&args[0], Some(&Type::I64)).0
                        } else {
                            let r = self.alloc_reg();
                            self.instrs.push(IrInstr::ConstInt { dst: r, val: -1 });
                            r
                        };
                        let out_sem = Type::Option(Box::new(Type::Str));
                        let out_ty = self.parent.type_to_ir(&out_sem, span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::NetOp {
                            dst,
                            op: NetOpKind::WsRecvText,
                            args: vec![obj_reg, timeout_ms],
                            out_ty,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, out_sem);
                    }
                    ("ping", Type::WsConn) => {
                        let payload_r = if args.len() == 1 {
                            self.lower_expr_expected(&args[0], Some(&Type::Bytes)).0
                        } else {
                            let r = self.alloc_reg();
                            let empty = self.alloc_reg();
                            self.instrs.push(IrInstr::ConstInt { dst: empty, val: 0 });
                            self.instrs.push(IrInstr::BytesOp {
                                dst: r,
                                op: crate::ir::BytesOpKind::Alloc,
                                args: vec![empty],
                                out_ty: IrType::Bytes,
                                region: ArenaRegion::Frame,
                            });
                            r
                        };
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::NetOp {
                            dst,
                            op: NetOpKind::WsPing,
                            args: vec![obj_reg, payload_r],
                            out_ty: IrType::Void,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Void);
                    }
                    ("close", Type::WsConn) => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::NetOp {
                            dst,
                            op: NetOpKind::WsCloseConn,
                            args: vec![obj_reg],
                            out_ty: IrType::Void,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Void);
                    }
                    ("close", Type::UnixListener) => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::UnixOp {
                            dst,
                            target: obj_reg,
                            op: UnixOpKind::CloseListener,
                            arg: None,
                            out_ty: IrType::Void,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Void);
                    }
                    ("path", Type::UnixListener) => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::UnixOp {
                            dst,
                            target: obj_reg,
                            op: UnixOpKind::PathListener,
                            arg: None,
                            out_ty: IrType::Str,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Str);
                    }
                    ("read_line", Type::UnixStream) => {
                        let timeout_ms = if args.len() == 1 {
                            Some(self.lower_expr_expected(&args[0], Some(&Type::I64)).0)
                        } else {
                            None
                        };
                        let out_sem = Type::Option(Box::new(Type::Str));
                        let out_ty = self.parent.type_to_ir(&out_sem, span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::UnixOp {
                            dst,
                            target: obj_reg,
                            op: UnixOpKind::ReadLine,
                            arg: timeout_ms,
                            out_ty,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, out_sem);
                    }
                    ("write" | "write_line", Type::UnixStream) => {
                        let (data_r, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::UnixOp {
                            dst,
                            target: obj_reg,
                            op: if field == "write_line" {
                                UnixOpKind::WriteLine
                            } else {
                                UnixOpKind::Write
                            },
                            arg: Some(data_r),
                            out_ty: IrType::Void,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Void);
                    }
                    ("close", Type::UnixStream) => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::UnixOp {
                            dst,
                            target: obj_reg,
                            op: UnixOpKind::CloseStream,
                            arg: None,
                            out_ty: IrType::Void,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Void);
                    }
                    ("path", Type::UnixStream) => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::UnixOp {
                            dst,
                            target: obj_reg,
                            op: UnixOpKind::PathStream,
                            arg: None,
                            out_ty: IrType::Str,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Str);
                    }
                    ("pid" | "is_alive" | "write" | "write_line" | "close_stdin" | "read_line"
                    | "read_stderr_line" | "try_read_line" | "wait" | "kill", Type::ChildProc) => {
                        let (op, out_sem, arg) = match field.as_str() {
                            "pid" => (ChildProcOpKind::Pid, Type::I64, None),
                            "is_alive" => (ChildProcOpKind::IsAlive, Type::Bool, None),
                            "write" => {
                                let (r, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                                (ChildProcOpKind::Write, Type::Void, Some(r))
                            }
                            "write_line" => {
                                let (r, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                                (ChildProcOpKind::WriteLine, Type::Void, Some(r))
                            }
                            "close_stdin" => (ChildProcOpKind::CloseStdin, Type::Void, None),
                            "read_line" => {
                                let a = if args.len() == 1 {
                                    Some(self.lower_expr_expected(&args[0], Some(&Type::I64)).0)
                                } else {
                                    None
                                };
                                (ChildProcOpKind::ReadLine, Type::Option(Box::new(Type::Str)), a)
                            }
                            "read_stderr_line" => {
                                let a = if args.len() == 1 {
                                    Some(self.lower_expr_expected(&args[0], Some(&Type::I64)).0)
                                } else {
                                    None
                                };
                                (
                                    ChildProcOpKind::ReadStderrLine,
                                    Type::Option(Box::new(Type::Str)),
                                    a,
                                )
                            }
                            "try_read_line" => (
                                ChildProcOpKind::TryReadLine,
                                Type::Option(Box::new(Type::Str)),
                                None,
                            ),
                            "wait" => {
                                let a = if args.len() == 1 {
                                    Some(self.lower_expr_expected(&args[0], Some(&Type::I64)).0)
                                } else {
                                    None
                                };
                                (ChildProcOpKind::Wait, Type::I64, a)
                            }
                            "kill" => (ChildProcOpKind::Kill, Type::Void, None),
                            _ => unreachable!(),
                        };
                        let out_ty = self.parent.type_to_ir(&out_sem, span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::ChildProcOp {
                            dst,
                            proc: obj_reg,
                            op,
                            arg,
                            out_ty,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, out_sem);
                    }
                    (
                        "header" | "header_all",
                        ref hdr_ty @ (Type::Request | Type::Response),
                    ) => {
                        let all = field == "header_all";
                        let is_response = matches!(hdr_ty, Type::Response);
                        let (name_r, _) = self.lower_expr_expected(&args[0], Some(&Type::Str));
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::HttpHeaderGet {
                            dst,
                            src: obj_reg,
                            is_response,
                            all,
                            name: name_r,
                            region: ArenaRegion::Frame,
                        });
                        return (
                            dst,
                            if all { Type::List(Box::new(Type::Str)) } else { Type::Str },
                        );
                    }
                    ("get", Type::Map(k_sem, v_sem)) => {
                        let (key_r, _) = self.lower_expr_expected(&args[0], Some(&k_sem));
                        let (mut def_r, _) = self.lower_expr_expected(&args[1], Some(&v_sem));
                        def_r = self.coerce_shape_to_list(def_r);
                        let key_ir = self.parent.type_to_ir(&k_sem, span);
                        let val_ir = self.parent.type_to_ir(&v_sem, span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::MapGetOr {
                            dst,
                            map: obj_reg,
                            key: key_r,
                            default: def_r,
                            key_ty: key_ir,
                            val_ty: val_ir,
                        });
                        return (dst, *v_sem);
                    }
                    ("has", Type::Map(k_sem, _)) => {
                        let (key_r, _) = self.lower_expr_expected(&args[0], Some(&k_sem));
                        let key_ir = self.parent.type_to_ir(&k_sem, span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::MapHas {
                            dst,
                            map: obj_reg,
                            key: key_r,
                            key_ty: key_ir,
                        });
                        return (dst, Type::Bool);
                    }
                    ("keys", Type::Map(k_sem, _)) => {
                        let key_ir = self.parent.type_to_ir(&k_sem, span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::MapKeys {
                            dst,
                            map: obj_reg,
                            key_ty: key_ir,
                        });
                        return (dst, Type::List(k_sem));
                    }
                    ("values", Type::Map(_, v_sem)) => {
                        let val_ir = self.parent.type_to_ir(&v_sem, span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::MapValues {
                            dst,
                            map: obj_reg,
                            val_ty: val_ir,
                        });
                        return (dst, Type::List(v_sem));
                    }
                    ("is_some" | "is_none", obj_ty @ Type::Option(_)) => {
                        let target_tag = if field == "is_some" { 1i64 } else { 0i64 };
                        let sum_ir = self.parent.type_to_ir(&obj_ty, span);
                        let tag_r = self.alloc_reg();
                        self.instrs.push(IrInstr::SumTag {
                            dst: tag_r,
                            src: obj_reg,
                            sum_ty: sum_ir,
                        });
                        let lit_r = self.alloc_reg();
                        self.instrs.push(IrInstr::ConstInt {
                            dst: lit_r,
                            val: target_tag,
                        });
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::Binary {
                            dst,
                            op: BinaryOp::Eq,
                            lhs: tag_r,
                            rhs: lit_r,
                            lhs_ty: IrType::I64,
                            rhs_ty: IrType::I64,
                            out_ty: IrType::Bool,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Bool);
                    }
                    ("is_ok" | "is_err", obj_ty @ Type::Result(_, _)) => {
                        let target_tag = if field == "is_ok" { 0i64 } else { 1i64 };
                        let sum_ir = self.parent.type_to_ir(&obj_ty, span);
                        let tag_r = self.alloc_reg();
                        self.instrs.push(IrInstr::SumTag {
                            dst: tag_r,
                            src: obj_reg,
                            sum_ty: sum_ir,
                        });
                        let lit_r = self.alloc_reg();
                        self.instrs.push(IrInstr::ConstInt {
                            dst: lit_r,
                            val: target_tag,
                        });
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::Binary {
                            dst,
                            op: BinaryOp::Eq,
                            lhs: tag_r,
                            rhs: lit_r,
                            lhs_ty: IrType::I64,
                            rhs_ty: IrType::I64,
                            out_ty: IrType::Bool,
                            region: ArenaRegion::Frame,
                        });
                        return (dst, Type::Bool);
                    }
                    ("unwrap_or", obj_ty @ (Type::Option(_) | Type::Result(_, _))) => {
                        let (ok_sem, ok_tag) = match &obj_ty {
                            Type::Option(inner) => (inner.as_ref().clone(), 1usize),
                            Type::Result(ok, _) => (ok.as_ref().clone(), 0usize),
                            _ => unreachable!(),
                        };
                        let (mut def_r, _) = self.lower_expr_expected(&args[0], Some(&ok_sem));
                        def_r = self.coerce_shape_to_list(def_r);
                        let sum_ir = self.parent.type_to_ir(&obj_ty, span);
                        let ok_ir = self.parent.type_to_ir(&ok_sem, span);
                        let res_var = self.alloc_temp_var("__unwrap_or", ok_ir.clone());
                        self.instrs.push(IrInstr::StoreVar {
                            var: res_var,
                            src: def_r,
                            ty: ok_ir.clone(),
                        });
                        let tag_r = self.alloc_reg();
                        self.instrs.push(IrInstr::SumTag {
                            dst: tag_r,
                            src: obj_reg,
                            sum_ty: sum_ir.clone(),
                        });
                        let lit_r = self.alloc_reg();
                        self.instrs.push(IrInstr::ConstInt {
                            dst: lit_r,
                            val: ok_tag as i64,
                        });
                        let cmp_r = self.alloc_reg();
                        self.instrs.push(IrInstr::Binary {
                            dst: cmp_r,
                            op: BinaryOp::Eq,
                            lhs: tag_r,
                            rhs: lit_r,
                            lhs_ty: IrType::I64,
                            rhs_ty: IrType::I64,
                            out_ty: IrType::Bool,
                            region: ArenaRegion::Frame,
                        });
                        let done_lbl = self.alloc_label();
                        self.instrs.push(IrInstr::JumpIfFalse {
                            cond: cmp_r,
                            target: done_lbl,
                        });
                        let val_r = self.alloc_reg();
                        self.instrs.push(IrInstr::SumField {
                            dst: val_r,
                            src: obj_reg,
                            sum_ty: sum_ir,
                            tag: ok_tag,
                            field_idx: 0,
                            field_ty: ok_ir.clone(),
                        });
                        self.instrs.push(IrInstr::StoreVar {
                            var: res_var,
                            src: val_r,
                            ty: ok_ir.clone(),
                        });
                        self.instrs.push(IrInstr::Label(done_lbl));
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::LoadVar {
                            dst,
                            var: res_var,
                            ty: ok_ir,
                        });
                        return (dst, ok_sem);
                    }
                    ("ok" | "err", obj_ty @ Type::Result(_, _)) => {
                        let (target_tag, out_sem) = match &obj_ty {
                            Type::Result(ok_sem, err_sem) if field == "ok" => {
                                (0usize, ok_sem.as_ref().clone())
                            }
                            Type::Result(_, err_sem) => (1usize, err_sem.as_ref().clone()),
                            _ => unreachable!(),
                        };
                        let sum_ir = self.parent.type_to_ir(&obj_ty, span);
                        let out_ir = self.parent.type_to_ir(&out_sem, span);
                        let opt_ir = IrType::Option(Box::new(out_ir.clone()));
                        let res_var = self.alloc_temp_var("__res_opt", opt_ir.clone());
                        let tag_r = self.alloc_reg();
                        self.instrs.push(IrInstr::SumTag {
                            dst: tag_r,
                            src: obj_reg,
                            sum_ty: sum_ir.clone(),
                        });
                        let lit_r = self.alloc_reg();
                        self.instrs.push(IrInstr::ConstInt {
                            dst: lit_r,
                            val: target_tag as i64,
                        });
                        let cmp_r = self.alloc_reg();
                        self.instrs.push(IrInstr::Binary {
                            dst: cmp_r,
                            op: BinaryOp::Eq,
                            lhs: tag_r,
                            rhs: lit_r,
                            lhs_ty: IrType::I64,
                            rhs_ty: IrType::I64,
                            out_ty: IrType::Bool,
                            region: ArenaRegion::Frame,
                        });
                        let none_lbl = self.alloc_label();
                        let done_lbl = self.alloc_label();
                        self.instrs.push(IrInstr::JumpIfFalse {
                            cond: cmp_r,
                            target: none_lbl,
                        });
                        let val_r = self.alloc_reg();
                        self.instrs.push(IrInstr::SumField {
                            dst: val_r,
                            src: obj_reg,
                            sum_ty: sum_ir,
                            tag: target_tag,
                            field_idx: 0,
                            field_ty: out_ir.clone(),
                        });
                        let some_r = self.alloc_reg();
                        self.instrs.push(IrInstr::OptionSome {
                            dst: some_r,
                            val: val_r,
                            inner_ty: out_ir.clone(),
                        });
                        self.instrs.push(IrInstr::StoreVar {
                            var: res_var,
                            src: some_r,
                            ty: opt_ir.clone(),
                        });
                        self.instrs.push(IrInstr::Jump(done_lbl));
                        self.instrs.push(IrInstr::Label(none_lbl));
                        let none_r = self.alloc_reg();
                        self.instrs.push(IrInstr::OptionNone {
                            dst: none_r,
                            inner_ty: out_ir,
                        });
                        self.instrs.push(IrInstr::StoreVar {
                            var: res_var,
                            src: none_r,
                            ty: opt_ir.clone(),
                        });
                        self.instrs.push(IrInstr::Label(done_lbl));
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::LoadVar {
                            dst,
                            var: res_var,
                            ty: opt_ir,
                        });
                        return (dst, Type::Option(Box::new(out_sem)));
                    }
                    _ => {}
                }
                self.parent.unsupported(span, &format!("method .{}()", field));
                return (self.alloc_reg(), Type::Void);
            }
            let (obj_reg, obj_ty) = self.lower_expr(object);
            if let Type::Schema(ref tname) | Type::Enum(ref tname) = obj_ty {
                let mkey = impl_method_key(tname, field);
                if let Some(sig) = self.parent.checked.functions.get(&mkey).cloned() {
                    return self.lower_fn_sig_call(
                        &mkey,
                        &sig,
                        Some(obj_ty),
                        Some(obj_reg),
                        args,
                        span,
                        None,
                    );
                }
            }
            self.parent.unsupported(span, &format!("method .{}()", field));
            return (self.alloc_reg(), Type::Void);
        }

        if let ExprKind::Ident(fn_name) = &callee.kind {
            if let Some(info) = self.lookup_var(fn_name) {
                if let Type::Fn(param_tys, ret_ty) = info.semantic_ty.clone() {
                    let callee_r = self.alloc_reg();
                    self.instrs.push(IrInstr::LoadVar {
                        dst: callee_r,
                        var: info.id,
                        ty: info.ir_ty,
                    });
                    let mut arg_regs = Vec::with_capacity(args.len());
                    for (arg, pty) in args.iter().zip(param_tys.iter()) {
                        let (ar, aty) = self.lower_expr_expected(arg, Some(pty));
                        let air = self.parent.type_to_ir(&aty, arg.span);
                        arg_regs.push((ar, air));
                    }
                    let ret_ir = self.parent.type_to_ir(&ret_ty, span);
                    let dst = self.alloc_reg();
                    self.instrs.push(IrInstr::CallClosure {
                        dst,
                        callee: callee_r,
                        args: arg_regs,
                        ret_ty: ret_ir,
                    });
                    return (dst, *ret_ty);
                }
            }
        }

        let ExprKind::Ident(fn_name) = &callee.kind else {
            let (callee_r, callee_ty) = self.lower_expr(callee);
            if let Type::Fn(param_tys, ret_ty) = callee_ty {
                let mut arg_regs = Vec::with_capacity(args.len());
                for (arg, pty) in args.iter().zip(param_tys.iter()) {
                    let (ar, aty) = self.lower_expr_expected(arg, Some(pty));
                    let air = self.parent.type_to_ir(&aty, arg.span);
                    arg_regs.push((ar, air));
                }
                let ret_ir = self.parent.type_to_ir(&ret_ty, span);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::CallClosure {
                    dst,
                    callee: callee_r,
                    args: arg_regs,
                    ret_ty: ret_ir,
                });
                return (dst, *ret_ty);
            }
            self.parent.unsupported(span, "pemanggilan ekspresi dinamis");
            return (self.alloc_reg(), Type::Void);
        };

        match fn_name.as_str() {
            "Some" => self.lower_option_some(&args[0], span, expected),
            "Ok" => self.lower_result_ok(&args[0], span, expected),
            "Err" => self.lower_result_err(&args[0], span, expected),
            "print" => {
                let (src, ty) = self.lower_expr(&args[0]);
                let ir_ty = if self.reg_is_shape_list.contains(&src) {
                    IrType::ShapeList
                } else {
                    self.parent.type_to_ir(&ty, args[0].span)
                };
                self.instrs.push(IrInstr::Print { src, ty: ir_ty });
                (self.alloc_reg(), Type::Void)
            }
            "len" => {
                let (src, ty) = self.lower_expr(&args[0]);
                let dst = self.alloc_reg();
                match ty {
                    Type::Str => {
                        self.instrs.push(IrInstr::StrLen { dst, src });
                        (dst, Type::I64)
                    }
                    Type::List(_) if self.reg_is_shape_list.contains(&src) => {
                        self.instrs.push(IrInstr::ShapeLen { dst, src });
                        (dst, Type::I64)
                    }
                    Type::List(_) => {
                        self.instrs.push(IrInstr::ListLen { dst, src });
                        (dst, Type::I64)
                    }
                    Type::Map(_, _) => {
                        self.instrs.push(IrInstr::MapLen { dst, src });
                        (dst, Type::I64)
                    }
                    Type::Chan(_) => {
                        self.instrs.push(IrInstr::ChanLen { dst, chan: src });
                        (dst, Type::I64)
                    }
                    Type::Bytes => {
                        self.instrs.push(IrInstr::BytesOp {
                            dst,
                            op: BytesOpKind::Len,
                            args: vec![src],
                            out_ty: IrType::I64,
                            region: ArenaRegion::Frame,
                        });
                        (dst, Type::I64)
                    }
                    _ => {
                        self.instrs.push(IrInstr::ShapeLen { dst, src });
                        (dst, Type::I64)
                    }
                }
            }
            "str" => {
                let (src, ty) = self.lower_expr(&args[0]);
                let ir_ty = if self.reg_is_shape_list.contains(&src) {
                    IrType::ShapeList
                } else {
                    self.parent.type_to_ir(&ty, args[0].span)
                };
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::ToStr {
                    dst,
                    src,
                    src_ty: ir_ty,
                    region: ArenaRegion::Frame,
                });
                (dst, Type::Str)
            }
            "int" => {
                let (src, ty) = self.lower_expr(&args[0]);
                let ir_ty = self.parent.type_to_ir(&ty, args[0].span);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::CastInt {
                    dst,
                    src,
                    src_ty: ir_ty,
                });
                (dst, Type::I64)
            }
            "float" => {
                let (src, ty) = self.lower_expr(&args[0]);
                let ir_ty = self.parent.type_to_ir(&ty, args[0].span);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::CastFloat {
                    dst,
                    src,
                    src_ty: ir_ty,
                });
                (dst, Type::F32)
            }
            "f64" => {
                let (src, ty) = self.lower_expr_expected(&args[0], Some(&Type::F64));
                let ir_ty = self.parent.type_to_ir(&ty, args[0].span);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::CastF64 {
                    dst,
                    src,
                    src_ty: ir_ty,
                });
                (dst, Type::F64)
            }
            "zeros" | "ones" | "rand" => {
                let mut dim_regs = Vec::with_capacity(args.len());
                let mut dims = Vec::with_capacity(args.len());
                for (idx, a) in args.iter().enumerate() {
                    let (dr, _) = self.lower_expr(a);
                    dim_regs.push(dr);
                    if let ExprKind::IntLit(n) = a.kind {
                        dims.push(Dim::Lit(n as usize));
                    } else {
                        dims.push(Dim::Runtime(format!("d{}", idx)));
                    }
                }
                let dst = self.alloc_reg();
                let instr = match fn_name.as_str() {
                    "zeros" => IrInstr::TensorZeros {
                        dst,
                        dims: dim_regs,
                        region: ArenaRegion::Frame,
                    },
                    "ones" => IrInstr::TensorOnes {
                        dst,
                        dims: dim_regs,
                        region: ArenaRegion::Frame,
                    },
                    _ => IrInstr::TensorRand {
                        dst,
                        dims: dim_regs,
                        region: ArenaRegion::Frame,
                    },
                };
                self.instrs.push(instr);
                (dst, Type::Tensor(dims))
            }
            "relu" | "exp" | "log" | "sigmoid" | "silu" | "tanh" | "softmax" => {
                let (src, ty) = self.lower_expr(&args[0]);
                let dst = self.alloc_reg();
                let instr = match fn_name.as_str() {
                    "relu" => IrInstr::TensorRelu {
                        dst,
                        src,
                        region: ArenaRegion::Frame,
                    },
                    "exp" => IrInstr::TensorExp {
                        dst,
                        src,
                        region: ArenaRegion::Frame,
                    },
                    "log" => IrInstr::TensorLog {
                        dst,
                        src,
                        region: ArenaRegion::Frame,
                    },
                    "sigmoid" => IrInstr::TensorSigmoid {
                        dst,
                        src,
                        region: ArenaRegion::Frame,
                    },
                    "silu" => IrInstr::TensorSilu {
                        dst,
                        src,
                        region: ArenaRegion::Frame,
                    },
                    "tanh" => IrInstr::TensorTanh {
                        dst,
                        src,
                        region: ArenaRegion::Frame,
                    },
                    _ => IrInstr::TensorSoftmax {
                        dst,
                        src,
                        region: ArenaRegion::Frame,
                    },
                };
                self.instrs.push(instr);
                (dst, ty)
            }
            "rmsnorm" => {
                let (x, ty) = self.lower_expr(&args[0]);
                let (weight, _) = self.lower_expr(&args[1]);
                let (eps, _) = self.lower_expr(&args[2]);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorRmsNorm {
                    dst,
                    x,
                    weight,
                    eps,
                    region: ArenaRegion::Frame,
                });
                (dst, ty)
            }
            "embed" => {
                let (table, tbl_ty) = self.lower_expr(&args[0]);
                let (id, _) = self.lower_expr(&args[1]);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorEmbed {
                    dst,
                    table,
                    id,
                    region: ArenaRegion::Frame,
                });
                let out_ty = match tbl_ty {
                    Type::Tensor(d) if d.len() == 2 => Type::Tensor(vec![d[1].clone()]),
                    other => other,
                };
                (dst, out_ty)
            }
            "rope" => {
                let (x, ty) = self.lower_expr(&args[0]);
                let (pos, _) = self.lower_expr(&args[1]);
                let (theta, _) = self.lower_expr(&args[2]);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorRope {
                    dst,
                    x,
                    pos,
                    theta,
                    region: ArenaRegion::Frame,
                });
                (dst, ty)
            }
            "cache_write" => {
                let (cache, ty) = self.lower_expr(&args[0]);
                let (pos, _) = self.lower_expr(&args[1]);
                let (row, _) = self.lower_expr(&args[2]);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorCacheWrite {
                    dst,
                    cache,
                    pos,
                    row,
                    region: ArenaRegion::Frame,
                });
                (dst, ty)
            }
            "kv_attention" => {
                let (q, ty) = self.lower_expr(&args[0]);
                let (k_cache, _) = self.lower_expr(&args[1]);
                let (v_cache, _) = self.lower_expr(&args[2]);
                let (kv_len, _) = self.lower_expr(&args[3]);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorKvAttention {
                    dst,
                    q,
                    k_cache,
                    v_cache,
                    kv_len,
                    region: ArenaRegion::Frame,
                });
                (dst, ty)
            }
            "causal_attention" => {
                let (q, ty) = self.lower_expr(&args[0]);
                let (k, _) = self.lower_expr(&args[1]);
                let (v, _) = self.lower_expr(&args[2]);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorCausalAttention {
                    dst,
                    q,
                    k,
                    v,
                    region: ArenaRegion::Frame,
                });
                (dst, ty)
            }
            "transpose" => {
                let (src, ty) = self.lower_expr(&args[0]);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorTranspose {
                    dst,
                    src,
                    region: ArenaRegion::Frame,
                });
                let out_ty = match ty {
                    Type::Tensor(d) if d.len() == 2 => {
                        Type::Tensor(vec![d[1].clone(), d[0].clone()])
                    }
                    other => other,
                };
                (dst, out_ty)
            }
            "reshape" => {
                let (src, _) = self.lower_expr(&args[0]);
                let mut dims = Vec::with_capacity(args.len() - 1);
                let mut dim_anns = Vec::with_capacity(args.len() - 1);
                for arg in &args[1..] {
                    let (r, _) = self.lower_expr(arg);
                    dims.push(r);
                    if let ExprKind::IntLit(n) = arg.kind {
                        dim_anns.push(Dim::Lit(n as usize));
                    } else {
                        dim_anns.push(Dim::Runtime("_reshape".to_string()));
                    }
                }
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorReshape {
                    dst,
                    src,
                    dims,
                    region: ArenaRegion::Frame,
                });
                (dst, Type::Tensor(dim_anns))
            }
            "permute" => {
                let (src, ty) = self.lower_expr(&args[0]);
                let mut axes = Vec::with_capacity(args.len() - 1);
                let mut axis_lits = Vec::with_capacity(args.len() - 1);
                for arg in &args[1..] {
                    let (r, _) = self.lower_expr(arg);
                    axes.push(r);
                    if let ExprKind::IntLit(ax) = arg.kind {
                        axis_lits.push(ax as usize);
                    }
                }
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorPermute {
                    dst,
                    src,
                    axes,
                    region: ArenaRegion::Frame,
                });
                let out_ty = match ty {
                    Type::Tensor(d) if axis_lits.len() == d.len() => {
                        Type::Tensor(axis_lits.iter().map(|&ax| d[ax].clone()).collect())
                    }
                    other => other,
                };
                (dst, out_ty)
            }
            "concat" => {
                let (a, ta) = self.lower_expr(&args[0]);
                let (b, _) = self.lower_expr(&args[1]);
                let (axis, _) = self.lower_expr(&args[2]);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorConcat {
                    dst,
                    a,
                    b,
                    axis,
                    region: ArenaRegion::Frame,
                });
                (dst, ta)
            }
            "split" => {
                let (src, ty) = self.lower_expr(&args[0]);
                let (axis, _) = self.lower_expr(&args[1]);
                let (chunks, _) = self.lower_expr(&args[2]);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorSplit {
                    dst,
                    src,
                    axis,
                    chunks,
                    region: ArenaRegion::Frame,
                });
                (dst, Type::List(Box::new(ty)))
            }
            "argmax" => {
                let (src, _) = self.lower_expr(&args[0]);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorArgmax { dst, src });
                (dst, Type::I64)
            }
            "sum" => {
                let (src, _) = self.lower_expr(&args[0]);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorSum { dst, src });
                (dst, Type::F32)
            }
            "mean" => {
                let (src, _) = self.lower_expr(&args[0]);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorMean { dst, src });
                (dst, Type::F32)
            }
            "mse_loss" => {
                let (pred, _) = self.lower_expr(&args[0]);
                let (target, _) = self.lower_expr(&args[1]);
                let dst = self.alloc_reg();
                self.instrs
                    .push(IrInstr::TensorMseLoss { dst, pred, target });
                (dst, Type::F32)
            }
            "cross_entropy" => {
                let (logits, _) = self.lower_expr(&args[0]);
                let (targets, _) = self.lower_expr(&args[1]);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorCrossEntropy {
                    dst,
                    logits,
                    targets,
                });
                (dst, Type::F32)
            }
            "env" => {
                let (key, _) = self.lower_expr(&args[0]);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::EnvGet {
                    dst,
                    key,
                    region: ArenaRegion::Frame,
                });
                (dst, Type::Str)
            }
            "append" => {
                let (raw_list, list_ty) = self.lower_expr(&args[0]);
                let list_reg = self.coerce_shape_to_list(raw_list);
                let Type::List(elem_sem) = list_ty else {
                    self.parent.unsupported(span, "append()");
                    return (self.alloc_reg(), Type::Void);
                };
                let (mut val_reg, _) = self.lower_expr_expected(&args[1], Some(&elem_sem));
                val_reg = self.coerce_shape_to_list(val_reg);
                let elem_ir = self.parent.type_to_ir(&elem_sem, span);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::ListAppend {
                    dst,
                    list: list_reg,
                    val: val_reg,
                    elem_ty: elem_ir,
                });
                (dst, Type::List(elem_sem))
            }
            "l2_norm" => {
                let (src, src_ty) = self.lower_expr(&args[0]);
                let out_sem = match &src_ty {
                    Type::Tensor(dims) if dims.len() == 2 => Type::Tensor(vec![dims[0].clone()]),
                    Type::UncheckedTensor { rank: Some(2), .. } => Type::UncheckedTensor {
                        rank: Some(1),
                        source: "l2_norm".to_string(),
                    },
                    _ => Type::F32,
                };
                let out_ty = self.parent.type_to_ir(&out_sem, span);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorL2Norm {
                    dst,
                    src,
                    out_ty,
                    region: ArenaRegion::Frame,
                });
                (dst, out_sem)
            }
            "cosine_sim" => {
                let (a, a_ty) = self.lower_expr(&args[0]);
                let (b, b_ty) = self.lower_expr(&args[1]);
                let ra = match &a_ty {
                    Type::Tensor(d) => Some(d.len()),
                    Type::UncheckedTensor { rank, .. } => *rank,
                    _ => None,
                };
                let rb = match &b_ty {
                    Type::Tensor(d) => Some(d.len()),
                    Type::UncheckedTensor { rank, .. } => *rank,
                    _ => None,
                };
                let out_sem = match (ra, rb) {
                    (Some(2), Some(2)) => match (&a_ty, &b_ty) {
                        (Type::Tensor(ad), Type::Tensor(bd)) => {
                            Type::Tensor(vec![ad[0].clone(), bd[0].clone()])
                        }
                        _ => Type::UncheckedTensor {
                            rank: Some(2),
                            source: "cosine_sim".to_string(),
                        },
                    },
                    (Some(2), Some(1)) => match &a_ty {
                        Type::Tensor(ad) => Type::Tensor(vec![ad[0].clone()]),
                        _ => Type::UncheckedTensor {
                            rank: Some(1),
                            source: "cosine_sim".to_string(),
                        },
                    },
                    _ => Type::F32,
                };
                let out_ty = self.parent.type_to_ir(&out_sem, span);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorCosineSim {
                    dst,
                    a,
                    b,
                    out_ty,
                    region: ArenaRegion::Frame,
                });
                (dst, out_sem)
            }
            "topk" => {
                let (scores, _) = self.lower_expr(&args[0]);
                let (k, _) = self.lower_expr_expected(&args[1], Some(&Type::I64));
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::TensorTopk {
                    dst,
                    scores,
                    k,
                    region: ArenaRegion::Frame,
                });
                (dst, Type::List(Box::new(Type::I64)))
            }
            "join" => {
                let (task_r, task_ty) = self.lower_expr(&args[0]);
                let Type::Task(ret_sem) = task_ty else {
                    self.parent.unsupported(span, "join() non-Task");
                    return (self.alloc_reg(), Type::Void);
                };
                let ret_ty = self.parent.type_to_ir(&ret_sem, span);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::Join {
                    dst,
                    task: task_r,
                    ret_ty,
                });
                (dst, *ret_sem)
            }
            "chan" => {
                let Some(Type::Chan(elem_sem)) = expected else {
                    self.parent
                        .unsupported(span, "chan() tanpa anotasi tipe chan[T]");
                    return (self.alloc_reg(), Type::Void);
                };
                let cap = if args.len() == 1 {
                    Some(self.lower_expr_expected(&args[0], Some(&Type::I64)).0)
                } else {
                    None
                };
                let elem_ty = self.parent.type_to_ir(elem_sem, span);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::ChanNew { dst, elem_ty, cap });
                (dst, Type::Chan(elem_sem.clone()))
            }
            "assert" => {
                let (cond, _) = self.lower_expr_expected(&args[0], Some(&Type::Bool));
                let message = if args.len() == 2 {
                    Some(self.lower_expr_expected(&args[1], Some(&Type::Str)).0)
                } else {
                    None
                };
                self.instrs.push(IrInstr::Assert { cond, message });
                (self.alloc_reg(), Type::Void)
            }
            "assert_eq" => {
                let (lhs, lt) = self.lower_expr(&args[0]);
                let (rhs, rt) = self.lower_expr_expected(&args[1], Some(&lt));
                let lhs_ty = self.parent.type_to_ir(&lt, span);
                let rhs_ty = self.parent.type_to_ir(&rt, span);
                if !matches!(
                    lhs_ty,
                    IrType::I64
                        | IrType::F32
                        | IrType::F64
                        | IrType::Bool
                        | IrType::Str
                        | IrType::Bytes
                        | IrType::Tensor { .. }
                ) {
                    self.parent
                        .unsupported(span, &format!("assert_eq() untuk tipe {}", lt));
                    return (self.alloc_reg(), Type::Void);
                }
                self.instrs.push(IrInstr::AssertEq {
                    lhs,
                    rhs,
                    lhs_ty,
                    rhs_ty,
                });
                (self.alloc_reg(), Type::Void)
            }
            "assert_near" => {
                let (lhs, _) = self.lower_expr_expected(&args[0], Some(&Type::F32));
                let (rhs, _) = self.lower_expr_expected(&args[1], Some(&Type::F32));
                let (tol, _) = self.lower_expr_expected(&args[2], Some(&Type::F32));
                self.instrs.push(IrInstr::AssertNear { lhs, rhs, tol });
                (self.alloc_reg(), Type::Void)
            }
            _ => {
                let sig = self.parent.checked.functions.get(fn_name).cloned();
                let Some(sig) = sig else {
                    self.parent.unsupported(span, fn_name);
                    return (self.alloc_reg(), Type::Void);
                };
                self.lower_fn_sig_call(fn_name, &sig, None, None, args, span, None)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn lower_fn_sig_call(
        &mut self,
        fn_key: &str,
        sig: &crate::checker::FnSig,
        receiver_sem_ty: Option<Type>,
        receiver_reg: Option<Reg>,
        args: &[Expr],
        span: Span,
        mut_receiver: Option<(VarId, Vec<IrLValueStep>, IrType)>,
    ) -> (Reg, Type) {
        let mut sym_map: HashMap<String, Dim> = HashMap::new();
        let has_receiver = receiver_sem_ty.is_some();
        let mut lowered_args = Vec::with_capacity(args.len() + usize::from(receiver_reg.is_some()));
        let mut arg_types = Vec::with_capacity(args.len() + usize::from(has_receiver));
        let mut param_iter = sig.params.iter();
        if let Some(recv_ty) = receiver_sem_ty {
            if let Some((_, pty)) = param_iter.next() {
                if let Some(r_reg) = receiver_reg {
                    let ir_ty = self.parent.type_to_ir(&recv_ty, span);
                    lowered_args.push((r_reg, ir_ty));
                }
                arg_types.push((pty.clone(), recv_ty));
            }
        }
        for ((_, pty), a) in param_iter.zip(args.iter()) {
            let (mut ar, aty) = self.lower_expr_expected(a, Some(pty));
            if matches!(pty, Type::List(_)) {
                ar = self.coerce_shape_to_list(ar);
            }
            let ir_ty = self.parent.type_to_ir(&aty, a.span);
            lowered_args.push((ar, ir_ty));
            arg_types.push((pty.clone(), aty));
        }
        for (pty, aty) in &arg_types {
            if let (Type::Tensor(pd), Type::Tensor(ad)) = (pty, aty) {
                for (p_dim, a_dim) in pd.iter().zip(ad.iter()) {
                    if let Dim::Sym(s) = p_dim {
                        sym_map.entry(s.clone()).or_insert_with(|| a_dim.clone());
                    }
                }
            }
        }
        for (pty, aty) in &arg_types {
            if let (Type::Tensor(pd), Type::Tensor(ad)) = (pty, aty) {
                for (p_dim, a_dim) in pd.iter().zip(ad.iter()) {
                    if matches!(p_dim, Dim::BinOp { .. }) {
                        if let Dim::Lit(target) = a_dim {
                            let sub = p_dim.substitute(&sym_map);
                            if let Some((sym, val)) = sub.solve_linear_eq(*target) {
                                sym_map.entry(sym).or_insert(Dim::Lit(val));
                            }
                        }
                    }
                }
            }
        }
        let ret_sem = substitute_dims(&sig.return_type, &sym_map);
        let ret_ir = self.parent.type_to_ir(&ret_sem, span);
        let dst = self.alloc_reg();
        if let Some((target_var, target_path, target_ty)) = mut_receiver {
            self.instrs.push(IrInstr::CallMutSelf {
                dst,
                func: fn_key.to_string(),
                target_var,
                target_path,
                target_ty,
                args: lowered_args,
                ret_ty: ret_ir,
                region: ArenaRegion::Frame,
            });
        } else if sig.is_extern {
            self.instrs.push(IrInstr::ExternCall {
                dst,
                func: fn_key.to_string(),
                args: lowered_args,
                ret_ty: ret_ir,
            });
        } else {
            self.instrs.push(IrInstr::Call {
                dst,
                func: fn_key.to_string(),
                args: lowered_args,
                ret_ty: ret_ir,
                region: ArenaRegion::Frame,
            });
        }
        (dst, ret_sem)
    }
}
