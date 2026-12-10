// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::span::Span;
use crate::types::{broadcast_shape, matmul_shape, Dim, MatmulResult, Type};

use super::lower_stmt::FnLowerer;
use super::types::*;

impl<'a, 'b> FnLowerer<'a, 'b> {
    pub(super) fn lower_expr(&mut self, expr: &Expr) -> (Reg, Type) {
        self.lower_expr_expected(expr, None)
    }

    pub(super) fn lower_expr_expected(
        &mut self,
        expr: &Expr,
        expected: Option<&Type>,
    ) -> (Reg, Type) {
        let start = self.instrs.len();
        let result = self.lower_expr_expected_inner(expr, expected);
        self.instr_spans.resize(self.instrs.len(), None);
        for span in &mut self.instr_spans[start..] {
            if span.is_none() {
                *span = Some(expr.span);
            }
        }
        result
    }

    fn lower_expr_expected_inner(&mut self, expr: &Expr, expected: Option<&Type>) -> (Reg, Type) {
        match &expr.kind {
            ExprKind::IntLit(v) => {
                let r = self.alloc_reg();
                self.instrs.push(IrInstr::ConstInt { dst: r, val: *v });
                (r, Type::I64)
            }
            ExprKind::FloatLit(v) => {
                let r = self.alloc_reg();
                if matches!(expected, Some(Type::F64)) {
                    self.instrs.push(IrInstr::ConstF64 { dst: r, val: *v });
                    (r, Type::F64)
                } else {
                    self.instrs.push(IrInstr::ConstFloat {
                        dst: r,
                        val: *v as f32,
                    });
                    (r, Type::F32)
                }
            }
            ExprKind::BoolLit(v) => {
                let r = self.alloc_reg();
                self.instrs.push(IrInstr::ConstBool { dst: r, val: *v });
                (r, Type::Bool)
            }
            ExprKind::StrLit(s) => {
                let r = self.alloc_reg();
                self.instrs.push(IrInstr::ConstStr {
                    dst: r,
                    val: s.clone(),
                });
                (r, Type::Str)
            }
            ExprKind::Ident(name) => {
                if let Some(info) = self.lookup_var(name) {
                    let r = self.alloc_reg();
                    if info.ir_ty == IrType::ShapeList {
                        self.reg_is_shape_list.insert(r);
                    }
                    self.instrs.push(IrInstr::LoadVar {
                        dst: r,
                        var: info.id,
                        ty: info.ir_ty,
                    });
                    (r, info.semantic_ty)
                } else if name == "None" {
                    self.lower_option_none(expr.span, expected)
                } else if let Some(sig) = self.parent.checked.functions.get(name).cloned() {
                    let wrap_id = self.parent.thunk_counter;
                    self.parent.thunk_counter += 1;
                    let wrap_name = format!("__mora_fn_wrap_{}_{}", name, wrap_id);
                    let fn_sem_ty = Type::Fn(
                        sig.params.iter().map(|(_, t)| t.clone()).collect(),
                        Box::new(sig.return_type.clone()),
                    );
                    let fn_ir_ty = self.parent.type_to_ir(&fn_sem_ty, expr.span);
                    let mut w_low = FnLowerer {
                        parent: self.parent,
                        next_reg: 0,
                        next_var: 0,
                        next_label: 0,
                        next_loop: 0,
                        locals: Vec::new(),
                        scopes: vec![HashMap::new()],
                        defer_scopes: Vec::new(),
                        pending_handlers: Vec::new(),
                        loop_stack: Vec::new(),
                        instrs: Vec::new(),
                        instr_spans: Vec::new(),
                        sig_syms: HashMap::new(),
                        ret_sem_ty: sig.return_type.clone(),
                        reg_is_shape_list: HashSet::new(),
                        impl_target: self.impl_target.clone(),
                    };
                    let mut w_params = Vec::with_capacity(sig.params.len());
                    let mut call_args = Vec::with_capacity(sig.params.len());
                    for (idx, (_, pty)) in sig.params.iter().enumerate() {
                        let pir = w_low.parent.type_to_ir(pty, expr.span);
                        let pvid = w_low.alloc_var(&format!("_p{}", idx), pir.clone(), pty.clone());
                        w_params.push((pvid, pir.clone()));
                        let pr = w_low.alloc_reg();
                        w_low.instrs.push(IrInstr::LoadVar {
                            dst: pr,
                            var: pvid,
                            ty: pir.clone(),
                        });
                        call_args.push((pr, pir));
                    }
                    let ret_ir = w_low.parent.type_to_ir(&sig.return_type, expr.span);
                    let call_dst = w_low.alloc_reg();
                    w_low.instrs.push(IrInstr::Call {
                        dst: call_dst,
                        func: name.clone(),
                        args: call_args,
                        ret_ty: ret_ir.clone(),
                        region: ArenaRegion::Frame,
                    });
                    if ret_ir == IrType::Void {
                        w_low.instrs.push(IrInstr::Return(None));
                    } else {
                        w_low
                            .instrs
                            .push(IrInstr::Return(Some((call_dst, ret_ir.clone()))));
                    }
                    w_low.finish_defer_handlers(None);
                    let wrap_fn = IrFn {
                        name: wrap_name.clone(),
                        mut_self: false,
                        params: w_params,
                        locals: w_low.locals,
                        ret_ty: ret_ir,
                        instrs: w_low.instrs,
                        instr_spans: w_low.instr_spans,
                        num_regs: w_low.next_reg,
                        is_closure: true,
                        closure_captures: Vec::new(),
                    };
                    self.parent.extra_fns.push(wrap_fn);
                    let dst = self.alloc_reg();
                    self.instrs.push(IrInstr::MakeClosure {
                        dst,
                        fn_name: wrap_name,
                        captures: Vec::new(),
                        fn_ty: fn_ir_ty,
                    });
                    (dst, fn_sem_ty)
                } else {
                    (self.alloc_reg(), Type::Void)
                }
            }
            ExprKind::ListLit(items) => {
                let expected_elem = match expected {
                    Some(Type::List(inner)) => Some((**inner).clone()),
                    _ => None,
                };
                if items.is_empty() {
                    let Some(elem_sem) = expected_elem else {
                        self.parent.unsupported(expr.span, "list kosong tanpa tipe");
                        return (self.alloc_reg(), Type::Void);
                    };
                    let elem_ir = self.parent.type_to_ir(&elem_sem, expr.span);
                    let dst = self.alloc_reg();
                    self.instrs.push(IrInstr::ListNew {
                        dst,
                        elem_ty: elem_ir,
                        items: Vec::new(),
                    });
                    return (dst, Type::List(Box::new(elem_sem)));
                }
                let mut item_regs = Vec::with_capacity(items.len());
                let mut elem_sem_opt = expected_elem.clone();
                for it in items {
                    let (mut r, it_ty) = self.lower_expr_expected(it, elem_sem_opt.as_ref());
                    r = self.coerce_shape_to_list(r);
                    if elem_sem_opt.is_none() {
                        elem_sem_opt = Some(it_ty);
                    }
                    item_regs.push(r);
                }
                let elem_sem = elem_sem_opt.unwrap_or(Type::Void);
                let elem_ir = self.parent.type_to_ir(&elem_sem, expr.span);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::ListNew {
                    dst,
                    elem_ty: elem_ir,
                    items: item_regs,
                });
                (dst, Type::List(Box::new(elem_sem)))
            }
            ExprKind::MapLit(entries) => {
                let (expected_k, expected_v) = match expected {
                    Some(Type::Map(k, v)) => (Some((**k).clone()), Some((**v).clone())),
                    _ => (None, None),
                };
                if entries.is_empty() {
                    let (Some(k_sem), Some(v_sem)) = (expected_k, expected_v) else {
                        self.parent.unsupported(expr.span, "map kosong tanpa tipe");
                        return (self.alloc_reg(), Type::Void);
                    };
                    let k_ir = self.parent.type_to_ir(&k_sem, expr.span);
                    let v_ir = self.parent.type_to_ir(&v_sem, expr.span);
                    let dst = self.alloc_reg();
                    self.instrs.push(IrInstr::MapNew {
                        dst,
                        key_ty: k_ir,
                        val_ty: v_ir,
                        entries: Vec::new(),
                    });
                    return (dst, Type::Map(Box::new(k_sem), Box::new(v_sem)));
                }
                let mut lowered_entries = Vec::with_capacity(entries.len());
                let mut k_sem_opt = expected_k;
                let mut v_sem_opt = expected_v;
                for (kexpr, vexpr) in entries {
                    let (kr, kty) = self.lower_expr_expected(kexpr, k_sem_opt.as_ref());
                    let (mut vr, vty) = self.lower_expr_expected(vexpr, v_sem_opt.as_ref());
                    vr = self.coerce_shape_to_list(vr);
                    if k_sem_opt.is_none() {
                        k_sem_opt = Some(kty);
                    }
                    if v_sem_opt.is_none() {
                        v_sem_opt = Some(vty);
                    }
                    lowered_entries.push((kr, vr));
                }
                let k_sem = k_sem_opt.unwrap_or(Type::Void);
                let v_sem = v_sem_opt.unwrap_or(Type::Void);
                let k_ir = self.parent.type_to_ir(&k_sem, expr.span);
                let v_ir = self.parent.type_to_ir(&v_sem, expr.span);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::MapNew {
                    dst,
                    key_ty: k_ir,
                    val_ty: v_ir,
                    entries: lowered_entries,
                });
                (dst, Type::Map(Box::new(k_sem), Box::new(v_sem)))
            }
            ExprKind::TypeArg(_) => {
                self.parent.unsupported(expr.span, "type argument");
                (self.alloc_reg(), Type::Void)
            }
            ExprKind::Spawn(inner) => self.lower_spawn(inner, expr.span),
            ExprKind::EnumCtor {
                enum_name,
                variant,
                args,
                ..
            } => self.lower_enum_ctor(enum_name, variant, args, expr.span, expected),
            ExprKind::Match { scrutinee, arms } => {
                self.lower_match(scrutinee, arms, expr.span, expected)
            }
            ExprKind::Select { arms } => self.lower_select(arms, expr.span, expected),
            ExprKind::Lambda {
                params,
                ret_ty,
                body,
            } => self.lower_lambda(params, ret_ty.as_ref(), body, expr.span, expected),
            ExprKind::TryOp(inner) => self.lower_try_op(inner, expr.span, expected),
            ExprKind::StructLit { name, fields, .. } => {
                let target_name = self.resolve_target_name(name).to_string();
                let schema_fields = self
                    .parent
                    .checked
                    .schemas
                    .get(&target_name)
                    .map(|d| d.field_map.clone());
                let mut lowered_fields = Vec::with_capacity(fields.len());
                for (fname, _, fexpr) in fields {
                    let f_exp = schema_fields.as_ref().and_then(|fm| fm.get(fname));
                    let (mut fr, fty) = self.lower_expr_expected(fexpr, f_exp);
                    fr = self.coerce_shape_to_list(fr);
                    let f_ir_ty = self.parent.type_to_ir(&fty, fexpr.span);
                    lowered_fields.push((fname.clone(), fr, f_ir_ty));
                }
                let r = self.alloc_reg();
                self.instrs.push(IrInstr::StructInit {
                    dst: r,
                    schema: target_name.clone(),
                    fields: lowered_fields,
                });
                (r, Type::Schema(target_name))
            }
            ExprKind::Unary { op, expr: inner } => {
                let (src, ty) = self.lower_expr(inner);
                let ir_ty = self.parent.type_to_ir(&ty, expr.span);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::Unary {
                    dst,
                    op: *op,
                    src,
                    ty: ir_ty,
                    region: ArenaRegion::Frame,
                });
                (dst, ty)
            }
            ExprKind::Binary { op, left, right } => {
                if *op == BinaryOp::And || *op == BinaryOp::Or {
                    let res_var = self.alloc_var("__sc", IrType::Bool, Type::Bool);
                    let (lr, _) = self.lower_expr(left);
                    self.instrs.push(IrInstr::StoreVar {
                        var: res_var,
                        src: lr,
                        ty: IrType::Bool,
                    });
                    let rhs_lbl = self.alloc_label();
                    let end_lbl = self.alloc_label();
                    if *op == BinaryOp::And {
                        self.instrs.push(IrInstr::JumpIfFalse {
                            cond: lr,
                            target: end_lbl,
                        });
                    } else {
                        self.instrs.push(IrInstr::JumpIfFalse {
                            cond: lr,
                            target: rhs_lbl,
                        });
                        self.instrs.push(IrInstr::Jump(end_lbl));
                        self.instrs.push(IrInstr::Label(rhs_lbl));
                    }
                    let (rr, _) = self.lower_expr(right);
                    self.instrs.push(IrInstr::StoreVar {
                        var: res_var,
                        src: rr,
                        ty: IrType::Bool,
                    });
                    self.instrs.push(IrInstr::Label(end_lbl));
                    let out = self.alloc_reg();
                    self.instrs.push(IrInstr::LoadVar {
                        dst: out,
                        var: res_var,
                        ty: IrType::Bool,
                    });
                    return (out, Type::Bool);
                }

                let (mut lhs, lt, mut rhs, rt) = if matches!(*op, BinaryOp::Eq | BinaryOp::NotEq) {
                    let left_needs_ctx = matches!(&left.kind, ExprKind::ListLit(items) if items.is_empty())
                            || matches!(&left.kind, ExprKind::MapLit(entries) if entries.is_empty())
                            || is_untyped_variant_ctor(left);
                    if left_needs_ctx {
                        let (rr, rt) = self.lower_expr(right);
                        let (lr, lt) = self.lower_expr_expected(left, Some(&rt));
                        (lr, lt, rr, rt)
                    } else {
                        let (lr, lt) = self.lower_expr(left);
                        let (rr, rt) = self.lower_expr_expected(right, Some(&lt));
                        (lr, lt, rr, rt)
                    }
                } else if matches!(expected, Some(Type::F64)) {
                    let (lr, lt) = self.lower_expr_expected(left, expected);
                    let (rr, rt) = self.lower_expr_expected(right, expected);
                    (lr, lt, rr, rt)
                } else if matches!(left.kind, ExprKind::FloatLit(_)) {
                    let (rr, rt) = self.lower_expr(right);
                    let exp = if matches!(rt, Type::F64) {
                        Some(&rt)
                    } else {
                        None
                    };
                    let (lr, lt) = self.lower_expr_expected(left, exp);
                    (lr, lt, rr, rt)
                } else if matches!(right.kind, ExprKind::FloatLit(_)) {
                    let (lr, lt) = self.lower_expr(left);
                    let exp = if matches!(lt, Type::F64) {
                        Some(&lt)
                    } else {
                        None
                    };
                    let (rr, rt) = self.lower_expr_expected(right, exp);
                    (lr, lt, rr, rt)
                } else {
                    let (lr, lt) = self.lower_expr(left);
                    let (rr, rt) = self.lower_expr(right);
                    (lr, lt, rr, rt)
                };
                if self.reg_is_shape_list.contains(&lhs) || self.reg_is_shape_list.contains(&rhs) {
                    lhs = self.coerce_shape_to_list(lhs);
                    rhs = self.coerce_shape_to_list(rhs);
                }
                let out_ty = match (*op, &lt, &rt) {
                    (BinaryOp::MatMul, Type::Tensor(l), Type::Tensor(r)) => {
                        match matmul_shape(l, r) {
                            Ok(MatmulResult::Tensor(dims)) => Type::Tensor(dims),
                            Ok(MatmulResult::Scalar) => Type::F32,
                            Err(_) => Type::F32,
                        }
                    }
                    (
                        BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div,
                        Type::Tensor(l),
                        Type::Tensor(r),
                    ) => Type::Tensor(broadcast_shape(l, r).unwrap_or_default()),
                    (
                        BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div,
                        Type::Tensor(_),
                        Type::F32,
                    ) => lt.clone(),
                    (
                        BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div,
                        Type::F32,
                        Type::Tensor(_),
                    ) => rt.clone(),
                    (
                        BinaryOp::Eq
                        | BinaryOp::NotEq
                        | BinaryOp::Lt
                        | BinaryOp::LtEq
                        | BinaryOp::Gt
                        | BinaryOp::GtEq,
                        _,
                        _,
                    ) => Type::Bool,
                    _ => lt.clone(),
                };

                let lhs_ir = self.parent.type_to_ir(&lt, left.span);
                let rhs_ir = self.parent.type_to_ir(&rt, right.span);
                let out_ir = self.parent.type_to_ir(&out_ty, expr.span);
                let dst = self.alloc_reg();
                self.instrs.push(IrInstr::Binary {
                    dst,
                    op: *op,
                    lhs,
                    rhs,
                    lhs_ty: lhs_ir,
                    rhs_ty: rhs_ir,
                    out_ty: out_ir,
                    region: ArenaRegion::Frame,
                });
                (dst, out_ty)
            }
            ExprKind::Field { object, field, .. } => {
                let (obj_reg, obj_ty) = self.lower_expr(object);
                match obj_ty {
                    Type::Tensor(_) if field == "shape" => {
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::TensorShape { dst, src: obj_reg });
                        self.reg_is_shape_list.insert(dst);
                        (dst, Type::List(Box::new(Type::I64)))
                    }
                    Type::ProcResult => {
                        let fty = match field.as_str() {
                            "status" => Type::I64,
                            "stdout" | "stderr" => Type::Str,
                            _ => {
                                self.parent
                                    .unsupported(expr.span, &format!("ProcResult.{}", field));
                                return (self.alloc_reg(), Type::Void);
                            }
                        };
                        let f_ir_ty = self.parent.type_to_ir(&fty, expr.span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::FieldGet {
                            dst,
                            obj: obj_reg,
                            schema: "ProcResult".to_string(),
                            field: field.clone(),
                            ty: f_ir_ty,
                        });
                        (dst, fty)
                    }
                    Type::Request => {
                        let fty = match field.as_str() {
                            "method" | "path" | "query" | "body" => Type::Str,
                            "headers" => Type::Map(Box::new(Type::Str), Box::new(Type::Str)),
                            _ => {
                                self.parent
                                    .unsupported(expr.span, &format!("Request.{}", field));
                                return (self.alloc_reg(), Type::Void);
                            }
                        };
                        let f_ir_ty = self.parent.type_to_ir(&fty, expr.span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::FieldGet {
                            dst,
                            obj: obj_reg,
                            schema: "Request".to_string(),
                            field: field.clone(),
                            ty: f_ir_ty,
                        });
                        (dst, fty)
                    }
                    Type::Response => {
                        let fty = match field.as_str() {
                            "status" => Type::I64,
                            "body" | "content_type" => Type::Str,
                            "headers" => Type::Map(Box::new(Type::Str), Box::new(Type::Str)),
                            _ => {
                                self.parent
                                    .unsupported(expr.span, &format!("Response.{}", field));
                                return (self.alloc_reg(), Type::Void);
                            }
                        };
                        let f_ir_ty = self.parent.type_to_ir(&fty, expr.span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::FieldGet {
                            dst,
                            obj: obj_reg,
                            schema: "Response".to_string(),
                            field: field.clone(),
                            ty: f_ir_ty,
                        });
                        (dst, fty)
                    }
                    Type::Schema(sname) => {
                        let fty = self
                            .parent
                            .checked
                            .schemas
                            .get(&sname)
                            .and_then(|d| d.field_map.get(field))
                            .cloned()
                            .unwrap_or(Type::Void);
                        let f_ir_ty = self.parent.type_to_ir(&fty, expr.span);
                        let dst = self.alloc_reg();
                        self.instrs.push(IrInstr::FieldGet {
                            dst,
                            obj: obj_reg,
                            schema: sname,
                            field: field.clone(),
                            ty: f_ir_ty,
                        });
                        (dst, fty)
                    }
                    _ => {
                        self.parent
                            .unsupported(expr.span, &format!("field .{}", field));
                        (self.alloc_reg(), Type::Void)
                    }
                }
            }
            ExprKind::Index { object, index } => {
                let (obj_reg, obj_ty) = self.lower_expr(object);
                if let Type::Map(k_ty, v_ty) = obj_ty {
                    let (key_reg, _) = self.lower_expr_expected(index, Some(&k_ty));
                    let k_ir = self.parent.type_to_ir(&k_ty, expr.span);
                    let v_ir = self.parent.type_to_ir(&v_ty, expr.span);
                    let dst = self.alloc_reg();
                    self.instrs.push(IrInstr::MapGet {
                        dst,
                        map: obj_reg,
                        key: key_reg,
                        key_ty: k_ir,
                        val_ty: v_ir,
                    });
                    return (dst, *v_ty);
                }
                let (idx_reg, _) = self.lower_expr(index);
                if self.reg_is_shape_list.contains(&obj_reg) {
                    let dst = self.alloc_reg();
                    self.instrs.push(IrInstr::ShapeIndex {
                        dst,
                        src: obj_reg,
                        idx: idx_reg,
                    });
                    return (dst, Type::I64);
                }
                if matches!(obj_ty, Type::Bytes) {
                    let dst = self.alloc_reg();
                    self.instrs.push(IrInstr::BytesOp {
                        dst,
                        op: BytesOpKind::Index,
                        args: vec![obj_reg, idx_reg],
                        out_ty: IrType::I64,
                        region: ArenaRegion::Frame,
                    });
                    return (dst, Type::I64);
                }
                if let Type::List(elem_ty) = obj_ty {
                    let elem_ir = self.parent.type_to_ir(&elem_ty, expr.span);
                    let dst = self.alloc_reg();
                    self.instrs.push(IrInstr::ListGet {
                        dst,
                        list: obj_reg,
                        idx: idx_reg,
                        elem_ty: elem_ir,
                    });
                    return (dst, *elem_ty);
                }
                if matches!(obj_ty, Type::Tensor(ref d) if d.len() == 1)
                    || matches!(obj_ty, Type::UncheckedTensor { rank: Some(1), .. })
                {
                    let dst = self.alloc_reg();
                    self.instrs.push(IrInstr::TensorIndex {
                        dst,
                        src: obj_reg,
                        idx: idx_reg,
                    });
                    return (dst, Type::F32);
                }
                self.parent
                    .unsupported(expr.span, "indexing non-list/non-map");
                (self.alloc_reg(), Type::Void)
            }
            ExprKind::Call { callee, args, .. } => {
                self.lower_call(callee, args, expr.span, expected)
            }
        }
    }

    pub(super) fn alloc_temp_var(&mut self, name: &str, ir_ty: IrType) -> VarId {
        let id = VarId(self.next_var);
        self.next_var += 1;
        self.locals.push(IrVar {
            id,
            name: name.to_string(),
            ty: ir_ty,
        });
        id
    }

    pub(super) fn lower_option_some(
        &mut self,
        arg: &Expr,
        span: Span,
        expected: Option<&Type>,
    ) -> (Reg, Type) {
        let expected_inner = match expected {
            Some(Type::Option(inner)) => Some(inner.as_ref()),
            _ => None,
        };
        let (mut val_r, val_ty) = self.lower_expr_expected(arg, expected_inner);
        val_r = self.coerce_shape_to_list(val_r);
        let inner_sem = expected_inner.cloned().unwrap_or(val_ty);
        let inner_ir = self.parent.type_to_ir(&inner_sem, span);
        let dst = self.alloc_reg();
        self.instrs.push(IrInstr::OptionSome {
            dst,
            val: val_r,
            inner_ty: inner_ir,
        });
        (dst, Type::Option(Box::new(inner_sem)))
    }

    fn lower_option_none(&mut self, span: Span, expected: Option<&Type>) -> (Reg, Type) {
        let Some(Type::Option(inner_sem)) = expected else {
            self.parent
                .unsupported(span, "None tanpa konteks tipe Option[T]");
            return (self.alloc_reg(), Type::Void);
        };
        let inner_ir = self.parent.type_to_ir(inner_sem, span);
        let dst = self.alloc_reg();
        self.instrs.push(IrInstr::OptionNone {
            dst,
            inner_ty: inner_ir,
        });
        (dst, Type::Option(inner_sem.clone()))
    }

    pub(super) fn lower_result_ok(
        &mut self,
        arg: &Expr,
        span: Span,
        expected: Option<&Type>,
    ) -> (Reg, Type) {
        let Some(Type::Result(ok_sem, err_sem)) = expected else {
            self.parent
                .unsupported(span, "Ok tanpa konteks tipe Result[T, E]");
            return (self.alloc_reg(), Type::Void);
        };
        let (mut val_r, _) = self.lower_expr_expected(arg, Some(ok_sem));
        val_r = self.coerce_shape_to_list(val_r);
        let ok_ir = self.parent.type_to_ir(ok_sem, span);
        let err_ir = self.parent.type_to_ir(err_sem, span);
        let dst = self.alloc_reg();
        self.instrs.push(IrInstr::ResultOk {
            dst,
            val: val_r,
            ok_ty: ok_ir,
            err_ty: err_ir,
        });
        (dst, Type::Result(ok_sem.clone(), err_sem.clone()))
    }

    pub(super) fn lower_result_err(
        &mut self,
        arg: &Expr,
        span: Span,
        expected: Option<&Type>,
    ) -> (Reg, Type) {
        let Some(Type::Result(ok_sem, err_sem)) = expected else {
            self.parent
                .unsupported(span, "Err tanpa konteks tipe Result[T, E]");
            return (self.alloc_reg(), Type::Void);
        };
        let (mut val_r, _) = self.lower_expr_expected(arg, Some(err_sem));
        val_r = self.coerce_shape_to_list(val_r);
        let ok_ir = self.parent.type_to_ir(ok_sem, span);
        let err_ir = self.parent.type_to_ir(err_sem, span);
        let dst = self.alloc_reg();
        self.instrs.push(IrInstr::ResultErr {
            dst,
            val: val_r,
            ok_ty: ok_ir,
            err_ty: err_ir,
        });
        (dst, Type::Result(ok_sem.clone(), err_sem.clone()))
    }

    fn lower_enum_ctor(
        &mut self,
        enum_name: &str,
        variant: &str,
        args: &[Expr],
        span: Span,
        expected: Option<&Type>,
    ) -> (Reg, Type) {
        let target_name = self.resolve_target_name(enum_name).to_string();
        let method_key = impl_method_key(&target_name, variant);
        if let Some(sig) = self.parent.checked.functions.get(&method_key).cloned() {
            return self.lower_fn_sig_call(&method_key, &sig, None, None, args, span, None);
        }
        if target_name == "Option" {
            return match variant {
                "Some" => self.lower_option_some(&args[0], span, expected),
                "None" => self.lower_option_none(span, expected),
                _ => {
                    self.parent
                        .unsupported(span, &format!("Option::{}", variant));
                    (self.alloc_reg(), Type::Void)
                }
            };
        }
        if target_name == "Result" {
            return match variant {
                "Ok" => self.lower_result_ok(&args[0], span, expected),
                "Err" => self.lower_result_err(&args[0], span, expected),
                _ => {
                    self.parent
                        .unsupported(span, &format!("Result::{}", variant));
                    (self.alloc_reg(), Type::Void)
                }
            };
        }
        let enum_sem = Type::Enum(target_name.clone());
        let _ = self.parent.type_to_ir(&enum_sem, span);
        let Some(enum_def) = self.parent.checked.enums.get(&target_name).cloned() else {
            self.parent.unsupported(span, &target_name);
            return (self.alloc_reg(), Type::Void);
        };
        let Some((tag, (_, field_tys))) = enum_def
            .variants
            .iter()
            .enumerate()
            .find(|(_, (vn, _))| vn == variant)
        else {
            self.parent
                .unsupported(span, &format!("{}::{}", target_name, variant));
            return (self.alloc_reg(), Type::Void);
        };
        let mut lowered_fields = Vec::with_capacity(args.len());
        for (arg, expected_ft) in args.iter().zip(field_tys.iter()) {
            let (mut r, _) = self.lower_expr_expected(arg, Some(expected_ft));
            r = self.coerce_shape_to_list(r);
            let f_ir_ty = self.parent.type_to_ir(expected_ft, arg.span);
            lowered_fields.push((r, f_ir_ty));
        }
        let dst = self.alloc_reg();
        self.instrs.push(IrInstr::EnumInit {
            dst,
            enum_name: target_name,
            tag,
            fields: lowered_fields,
        });
        (dst, enum_sem)
    }

    fn lower_try_op(&mut self, inner: &Expr, span: Span, expected: Option<&Type>) -> (Reg, Type) {
        let ret_sem_ty = self.ret_sem_ty.clone();
        let inner_expected = match (expected, &ret_sem_ty) {
            (Some(t), Type::Option(_)) => Some(Type::Option(Box::new(t.clone()))),
            (Some(t), Type::Result(_, e)) => Some(Type::Result(Box::new(t.clone()), e.clone())),
            _ => None,
        };
        let (src_r, src_ty) = self.lower_expr_expected(inner, inner_expected.as_ref());
        match (&src_ty, &ret_sem_ty) {
            (Type::Option(ok_sem), Type::Option(ret_inner_sem)) => {
                let sum_ir = self.parent.type_to_ir(&src_ty, span);
                let ok_ir = self.parent.type_to_ir(ok_sem, span);
                let ret_inner_ir = self.parent.type_to_ir(ret_inner_sem, span);
                let ret_opt_ir = IrType::Option(Box::new(ret_inner_ir.clone()));
                let tag_r = self.alloc_reg();
                self.instrs.push(IrInstr::SumTag {
                    dst: tag_r,
                    src: src_r,
                    sum_ty: sum_ir.clone(),
                });
                let zero_r = self.alloc_reg();
                self.instrs.push(IrInstr::ConstInt {
                    dst: zero_r,
                    val: 0,
                });
                let is_none_r = self.alloc_reg();
                self.instrs.push(IrInstr::Binary {
                    dst: is_none_r,
                    op: BinaryOp::Eq,
                    lhs: tag_r,
                    rhs: zero_r,
                    lhs_ty: IrType::I64,
                    rhs_ty: IrType::I64,
                    out_ty: IrType::Bool,
                    region: ArenaRegion::Frame,
                });
                let ok_lbl = self.alloc_label();
                self.instrs.push(IrInstr::JumpIfFalse {
                    cond: is_none_r,
                    target: ok_lbl,
                });
                let none_r = self.alloc_reg();
                self.instrs.push(IrInstr::OptionNone {
                    dst: none_r,
                    inner_ty: ret_inner_ir,
                });
                self.emit_defers_down_to(0);
                self.instrs
                    .push(IrInstr::Return(Some((none_r, ret_opt_ir))));
                self.instrs.push(IrInstr::Label(ok_lbl));
                let val_r = self.alloc_reg();
                self.instrs.push(IrInstr::SumField {
                    dst: val_r,
                    src: src_r,
                    sum_ty: sum_ir,
                    tag: 1,
                    field_idx: 0,
                    field_ty: ok_ir,
                });
                (val_r, ok_sem.as_ref().clone())
            }
            (Type::Result(ok_sem, err_sem), Type::Result(ret_ok_sem, ret_err_sem)) => {
                let sum_ir = self.parent.type_to_ir(&src_ty, span);
                let ok_ir = self.parent.type_to_ir(ok_sem, span);
                let err_ir = self.parent.type_to_ir(err_sem, span);
                let ret_ok_ir = self.parent.type_to_ir(ret_ok_sem, span);
                let ret_err_ir = self.parent.type_to_ir(ret_err_sem, span);
                let ret_res_ir =
                    IrType::Result(Box::new(ret_ok_ir.clone()), Box::new(ret_err_ir.clone()));
                let tag_r = self.alloc_reg();
                self.instrs.push(IrInstr::SumTag {
                    dst: tag_r,
                    src: src_r,
                    sum_ty: sum_ir.clone(),
                });
                let one_r = self.alloc_reg();
                self.instrs.push(IrInstr::ConstInt { dst: one_r, val: 1 });
                let is_err_r = self.alloc_reg();
                self.instrs.push(IrInstr::Binary {
                    dst: is_err_r,
                    op: BinaryOp::Eq,
                    lhs: tag_r,
                    rhs: one_r,
                    lhs_ty: IrType::I64,
                    rhs_ty: IrType::I64,
                    out_ty: IrType::Bool,
                    region: ArenaRegion::Frame,
                });
                let ok_lbl = self.alloc_label();
                self.instrs.push(IrInstr::JumpIfFalse {
                    cond: is_err_r,
                    target: ok_lbl,
                });
                let err_val_r = self.alloc_reg();
                self.instrs.push(IrInstr::SumField {
                    dst: err_val_r,
                    src: src_r,
                    sum_ty: sum_ir.clone(),
                    tag: 1,
                    field_idx: 0,
                    field_ty: err_ir,
                });
                let ret_err_r = self.alloc_reg();
                self.instrs.push(IrInstr::ResultErr {
                    dst: ret_err_r,
                    val: err_val_r,
                    ok_ty: ret_ok_ir,
                    err_ty: ret_err_ir,
                });
                self.emit_defers_down_to(0);
                self.instrs
                    .push(IrInstr::Return(Some((ret_err_r, ret_res_ir))));
                self.instrs.push(IrInstr::Label(ok_lbl));
                let val_r = self.alloc_reg();
                self.instrs.push(IrInstr::SumField {
                    dst: val_r,
                    src: src_r,
                    sum_ty: sum_ir,
                    tag: 0,
                    field_idx: 0,
                    field_ty: ok_ir,
                });
                (val_r, ok_sem.as_ref().clone())
            }
            _ => {
                self.parent.unsupported(span, "operator '?'");
                (self.alloc_reg(), Type::Void)
            }
        }
    }

    fn lower_match(
        &mut self,
        scrutinee: &Expr,
        arms: &[MatchArm],
        span: Span,
        expected: Option<&Type>,
    ) -> (Reg, Type) {
        let (scrut_r, scrut_ty) = self.lower_expr(scrutinee);
        let scrut_ir = self.parent.type_to_ir(&scrut_ty, scrutinee.span);
        let scrut_tag_r = if matches!(
            scrut_ty,
            Type::Option(_) | Type::Result(_, _) | Type::Enum(_)
        ) {
            let tr = self.alloc_reg();
            self.instrs.push(IrInstr::SumTag {
                dst: tr,
                src: scrut_r,
                sum_ty: scrut_ir.clone(),
            });
            Some(tr)
        } else {
            None
        };

        let end_lbl = self.alloc_label();
        let mut res_slot: Option<(VarId, IrType, Type)> =
            expected.filter(|t| **t != Type::Void).map(|t| {
                let ir_ty = self.parent.type_to_ir(t, span);
                let vid = self.alloc_temp_var("__match_res", ir_ty.clone());
                (vid, ir_ty, t.clone())
            });

        for arm in arms {
            let next_lbl = if matches!(arm.pattern, MatchPattern::Wildcard(_)) {
                None
            } else {
                Some(self.alloc_label())
            };
            let mut variant_bindings: Option<(usize, Vec<VariantFieldBinding>)> = None;

            match &arm.pattern {
                MatchPattern::Wildcard(_) => {}
                MatchPattern::IntLit(v, _) => {
                    if let Some(nl) = next_lbl {
                        let lit_r = self.alloc_reg();
                        self.instrs.push(IrInstr::ConstInt {
                            dst: lit_r,
                            val: *v,
                        });
                        let cmp_r = self.alloc_reg();
                        self.instrs.push(IrInstr::Binary {
                            dst: cmp_r,
                            op: BinaryOp::Eq,
                            lhs: scrut_r,
                            rhs: lit_r,
                            lhs_ty: IrType::I64,
                            rhs_ty: IrType::I64,
                            out_ty: IrType::Bool,
                            region: ArenaRegion::Frame,
                        });
                        self.instrs.push(IrInstr::JumpIfFalse {
                            cond: cmp_r,
                            target: nl,
                        });
                    }
                }
                MatchPattern::BoolLit(b, _) => {
                    if let Some(nl) = next_lbl {
                        let lit_r = self.alloc_reg();
                        self.instrs.push(IrInstr::ConstBool {
                            dst: lit_r,
                            val: *b,
                        });
                        let cmp_r = self.alloc_reg();
                        self.instrs.push(IrInstr::Binary {
                            dst: cmp_r,
                            op: BinaryOp::Eq,
                            lhs: scrut_r,
                            rhs: lit_r,
                            lhs_ty: IrType::Bool,
                            rhs_ty: IrType::Bool,
                            out_ty: IrType::Bool,
                            region: ArenaRegion::Frame,
                        });
                        self.instrs.push(IrInstr::JumpIfFalse {
                            cond: cmp_r,
                            target: nl,
                        });
                    }
                }
                MatchPattern::StrLit(s, _) => {
                    if let Some(nl) = next_lbl {
                        let lit_r = self.alloc_reg();
                        self.instrs.push(IrInstr::ConstStr {
                            dst: lit_r,
                            val: s.clone(),
                        });
                        let cmp_r = self.alloc_reg();
                        self.instrs.push(IrInstr::Binary {
                            dst: cmp_r,
                            op: BinaryOp::Eq,
                            lhs: scrut_r,
                            rhs: lit_r,
                            lhs_ty: IrType::Str,
                            rhs_ty: IrType::Str,
                            out_ty: IrType::Bool,
                            region: ArenaRegion::Frame,
                        });
                        self.instrs.push(IrInstr::JumpIfFalse {
                            cond: cmp_r,
                            target: nl,
                        });
                    }
                }
                MatchPattern::Variant {
                    variant, bindings, ..
                } => {
                    let resolved: Option<(usize, Vec<Type>)> = match &scrut_ty {
                        Type::Option(inner) => match variant.as_str() {
                            "None" => Some((0, Vec::new())),
                            "Some" => Some((1, vec![inner.as_ref().clone()])),
                            _ => None,
                        },
                        Type::Result(ok, err) => match variant.as_str() {
                            "Ok" => Some((0, vec![ok.as_ref().clone()])),
                            "Err" => Some((1, vec![err.as_ref().clone()])),
                            _ => None,
                        },
                        Type::Enum(ename) => self.parent.checked.enums.get(ename).and_then(|ed| {
                            ed.variants
                                .iter()
                                .enumerate()
                                .find(|(_, (vn, _))| vn == variant)
                                .map(|(idx, (_, fts))| (idx, fts.clone()))
                        }),
                        _ => None,
                    };
                    if let (Some((tag, field_tys)), Some(tag_r), Some(nl)) =
                        (resolved, scrut_tag_r, next_lbl)
                    {
                        let lit_r = self.alloc_reg();
                        self.instrs.push(IrInstr::ConstInt {
                            dst: lit_r,
                            val: tag as i64,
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
                        self.instrs.push(IrInstr::JumpIfFalse {
                            cond: cmp_r,
                            target: nl,
                        });
                        let mut binds = Vec::new();
                        for (f_idx, ((bname, _), fty)) in bindings.iter().zip(field_tys).enumerate()
                        {
                            if bname != "_" {
                                binds.push(VariantFieldBinding {
                                    name: bname.clone(),
                                    field_idx: f_idx,
                                    ty: fty,
                                });
                            }
                        }
                        variant_bindings = Some((tag, binds));
                    }
                }
            }

            self.scopes.push(HashMap::new());
            if let Some((tag, binds)) = variant_bindings {
                for bind in binds {
                    let f_ir_ty = self.parent.type_to_ir(&bind.ty, arm.span);
                    let fr = self.alloc_reg();
                    self.instrs.push(IrInstr::SumField {
                        dst: fr,
                        src: scrut_r,
                        sum_ty: scrut_ir.clone(),
                        tag,
                        field_idx: bind.field_idx,
                        field_ty: f_ir_ty.clone(),
                    });
                    let vid = self.alloc_var(&bind.name, f_ir_ty.clone(), bind.ty);
                    self.instrs.push(IrInstr::StoreVar {
                        var: vid,
                        src: fr,
                        ty: f_ir_ty,
                    });
                }
            }

            match &arm.body {
                MatchArmBody::Block(block) => {
                    self.lower_block(block, false);
                }
                MatchArmBody::Expr(expr) => {
                    let hint_ty = res_slot.as_ref().map(|(_, _, st)| st.clone());
                    let (mut arm_r, arm_ty) =
                        self.lower_expr_expected(expr, hint_ty.as_ref().or(expected));
                    arm_r = self.coerce_shape_to_list(arm_r);
                    if arm_ty != Type::Void {
                        let (vid, ir_ty) = match &res_slot {
                            Some((vid, ir_ty, _)) => (*vid, ir_ty.clone()),
                            None => {
                                let ir_ty = self.parent.type_to_ir(&arm_ty, expr.span);
                                let vid = self.alloc_temp_var("__match_res", ir_ty.clone());
                                res_slot = Some((vid, ir_ty.clone(), arm_ty));
                                (vid, ir_ty)
                            }
                        };
                        self.instrs.push(IrInstr::StoreVar {
                            var: vid,
                            src: arm_r,
                            ty: ir_ty,
                        });
                    }
                }
            }

            self.scopes.pop();
            self.instrs.push(IrInstr::Jump(end_lbl));
            if let Some(nl) = next_lbl {
                self.instrs.push(IrInstr::Label(nl));
            }
        }

        self.instrs.push(IrInstr::Label(end_lbl));
        if let Some((vid, ir_ty, sem_ty)) = res_slot {
            let dst = self.alloc_reg();
            self.instrs.push(IrInstr::LoadVar {
                dst,
                var: vid,
                ty: ir_ty,
            });
            (dst, sem_ty)
        } else {
            (self.alloc_reg(), Type::Void)
        }
    }

    fn lower_spawn(&mut self, inner: &Expr, span: Span) -> (Reg, Type) {
        if let ExprKind::Call { callee, args, .. } = &inner.kind {
            if let ExprKind::Ident(fn_name) = &callee.kind {
                if let Some(sig) = self
                    .parent
                    .checked
                    .functions
                    .get(fn_name)
                    .filter(|s| !s.is_extern)
                    .cloned()
                {
                    let mut sym_map: HashMap<String, Dim> = HashMap::new();
                    let mut arg_regs = Vec::with_capacity(args.len());
                    let mut arg_ir_tys = Vec::with_capacity(args.len());
                    let mut arg_types = Vec::with_capacity(args.len());
                    for ((_, pty), a) in sig.params.iter().zip(args.iter()) {
                        let (mut ar, aty) = self.lower_expr_expected(a, Some(pty));
                        if matches!(pty, Type::List(_)) {
                            ar = self.coerce_shape_to_list(ar);
                        }
                        let ir_ty = self.parent.type_to_ir(&aty, a.span);
                        arg_regs.push(ar);
                        arg_ir_tys.push(ir_ty);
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
                    self.instrs.push(IrInstr::Spawn {
                        dst,
                        func_name: fn_name.clone(),
                        args: arg_regs,
                        arg_tys: arg_ir_tys,
                        ret_ty: ret_ir,
                    });
                    return (dst, Type::Task(Box::new(ret_sem)));
                }
            }
        }

        // General spawn thunk synthesis (for methods, enum-style calls, or namespace/extern/builtin calls)
        let mut captured_regs: Vec<Reg> = Vec::new();
        let mut captured_params: Vec<(String, IrType, Type)> = Vec::new();
        let synthetic_expr = match &inner.kind {
            ExprKind::Call { callee, args, .. } => {
                let mut idx_counter = 0usize;
                let new_callee = match &callee.kind {
                    ExprKind::Field {
                        object,
                        field,
                        field_span,
                    } => {
                        let is_ns_or_type = if let ExprKind::Ident(id) = &object.kind {
                            self.lookup_var(id).is_none()
                        } else {
                            false
                        };
                        if is_ns_or_type {
                            let resolved_obj = match &object.kind {
                                ExprKind::Ident(id) if id == "Self" => Expr {
                                    kind: ExprKind::Ident(self.resolve_target_name(id).to_string()),
                                    span: object.span,
                                },
                                _ => (**object).clone(),
                            };
                            Expr {
                                kind: ExprKind::Field {
                                    object: Box::new(resolved_obj),
                                    field: field.clone(),
                                    field_span: *field_span,
                                },
                                span: callee.span,
                            }
                        } else {
                            let (mut r, ty) = self.lower_expr(object);
                            r = self.coerce_shape_to_list(r);
                            let ir_ty = self.parent.type_to_ir(&ty, object.span);
                            let pname = format!("__sp_arg_{}", idx_counter);
                            idx_counter += 1;
                            captured_regs.push(r);
                            captured_params.push((pname.clone(), ir_ty, ty));
                            Expr {
                                kind: ExprKind::Field {
                                    object: Box::new(Expr {
                                        kind: ExprKind::Ident(pname),
                                        span: object.span,
                                    }),
                                    field: field.clone(),
                                    field_span: *field_span,
                                },
                                span: callee.span,
                            }
                        }
                    }
                    _ => (**callee).clone(),
                };

                let mut new_args = Vec::with_capacity(args.len());
                for a in args {
                    if self.is_spawn_type_arg(a) {
                        new_args.push(a.clone());
                    } else {
                        let (mut r, ty) = self.lower_expr(a);
                        r = self.coerce_shape_to_list(r);
                        let ir_ty = self.parent.type_to_ir(&ty, a.span);
                        let pname = format!("__sp_arg_{}", idx_counter);
                        idx_counter += 1;
                        captured_regs.push(r);
                        captured_params.push((pname.clone(), ir_ty, ty));
                        new_args.push(Expr {
                            kind: ExprKind::Ident(pname),
                            span: a.span,
                        });
                    }
                }
                Expr {
                    kind: ExprKind::Call {
                        callee: Box::new(new_callee),
                        type_args: Vec::new(),
                        args: new_args,
                    },
                    span: inner.span,
                }
            }
            ExprKind::EnumCtor {
                enum_name,
                enum_span,
                variant,
                variant_span,
                args,
                has_parens,
                ..
            } => {
                let target_name = self.resolve_target_name(enum_name).to_string();
                let mut new_args = Vec::with_capacity(args.len());
                for (i, a) in args.iter().enumerate() {
                    let (mut r, ty) = self.lower_expr(a);
                    r = self.coerce_shape_to_list(r);
                    let ir_ty = self.parent.type_to_ir(&ty, a.span);
                    let pname = format!("__sp_arg_{}", i);
                    captured_regs.push(r);
                    captured_params.push((pname.clone(), ir_ty, ty));
                    new_args.push(Expr {
                        kind: ExprKind::Ident(pname),
                        span: a.span,
                    });
                }
                Expr {
                    kind: ExprKind::EnumCtor {
                        enum_name: target_name,
                        enum_span: *enum_span,
                        type_args: Vec::new(),
                        variant: variant.clone(),
                        variant_span: *variant_span,
                        args: new_args,
                        has_parens: *has_parens,
                    },
                    span: inner.span,
                }
            }
            _ => {
                self.parent.unsupported(span, "spawn ekspresi ini");
                return (self.alloc_reg(), Type::Void);
            }
        };

        let thunk_id = self.parent.thunk_counter;
        self.parent.thunk_counter += 1;
        let thunk_name = format!("__mora_spawn_thunk_{}", thunk_id);

        let mut thunk_low = FnLowerer {
            parent: self.parent,
            next_reg: 0,
            next_var: 0,
            next_label: 0,
            next_loop: 0,
            locals: Vec::new(),
            scopes: vec![HashMap::new()],
            defer_scopes: Vec::new(),
            pending_handlers: Vec::new(),
            loop_stack: Vec::new(),
            instrs: Vec::new(),
            instr_spans: Vec::new(),
            sig_syms: HashMap::new(),
            ret_sem_ty: Type::Void,
            reg_is_shape_list: HashSet::new(),
            impl_target: self.impl_target.clone(),
        };
        let mut params = Vec::with_capacity(captured_params.len());
        let mut arg_ir_tys = Vec::with_capacity(captured_params.len());
        for (pname, ir_ty, sem_ty) in &captured_params {
            let vid = thunk_low.alloc_var(pname, ir_ty.clone(), sem_ty.clone());
            params.push((vid, ir_ty.clone()));
            arg_ir_tys.push(ir_ty.clone());
        }
        let (res_r, ret_sem) = thunk_low.lower_expr(&synthetic_expr);
        let ret_ir = thunk_low.parent.type_to_ir(&ret_sem, span);
        thunk_low.ret_sem_ty = ret_sem.clone();
        if ret_ir == IrType::Void {
            thunk_low.instrs.push(IrInstr::Return(None));
        } else {
            let coerced = thunk_low.coerce_shape_to_list(res_r);
            thunk_low
                .instrs
                .push(IrInstr::Return(Some((coerced, ret_ir.clone()))));
        }
        thunk_low.finish_defer_handlers(None);
        let thunk_fn = IrFn {
            name: thunk_name.clone(),
            mut_self: false,
            params,
            locals: thunk_low.locals,
            ret_ty: ret_ir.clone(),
            instrs: thunk_low.instrs,
            instr_spans: thunk_low.instr_spans,
            num_regs: thunk_low.next_reg,
            is_closure: false,
            closure_captures: Vec::new(),
        };
        self.parent.extra_fns.push(thunk_fn);

        let dst = self.alloc_reg();
        self.instrs.push(IrInstr::Spawn {
            dst,
            func_name: thunk_name,
            args: captured_regs,
            arg_tys: arg_ir_tys,
            ret_ty: ret_ir,
        });
        (dst, Type::Task(Box::new(ret_sem)))
    }

    fn is_spawn_type_arg(&self, arg: &Expr) -> bool {
        if self
            .parent
            .checked
            .resolved_type_args
            .contains_key(&(arg.span.start, arg.span.end))
        {
            return true;
        }
        match &arg.kind {
            ExprKind::TypeArg(_) => true,
            ExprKind::Ident(name) => {
                self.lookup_var(name).is_none()
                    && (self.parent.checked.schemas.contains_key(name)
                        || self.parent.checked.enums.contains_key(name))
            }
            _ => false,
        }
    }

    fn lower_select(
        &mut self,
        arms: &[SelectArm],
        span: Span,
        expected: Option<&Type>,
    ) -> (Reg, Type) {
        let mut ir_arms = Vec::with_capacity(arms.len());
        let mut bound_regs: Vec<Option<(Reg, Type)>> = Vec::with_capacity(arms.len());

        for arm in arms {
            match &arm.source {
                SelectSource::ChanRecv(ch_expr) => {
                    let (ch_r, ch_ty) = self.lower_expr(ch_expr);
                    if ch_ty == Type::WsConn {
                        let out_dst = self.alloc_reg();
                        ir_arms.push(IrSelectArm::WsRecv {
                            conn: ch_r,
                            out_dst,
                        });
                        bound_regs.push(Some((out_dst, Type::Option(Box::new(Type::Bytes)))));
                    } else {
                        let Type::Chan(elem_sem) = ch_ty else {
                            self.parent
                                .unsupported(ch_expr.span, "select .recv() non-chan");
                            return (self.alloc_reg(), Type::Void);
                        };
                        let elem_ir = self.parent.type_to_ir(&elem_sem, ch_expr.span);
                        let out_dst = self.alloc_reg();
                        ir_arms.push(IrSelectArm::ChanRecv {
                            chan: ch_r,
                            out_dst,
                            elem_ty: elem_ir,
                        });
                        bound_regs.push(Some((out_dst, Type::Option(elem_sem))));
                    }
                }
                SelectSource::UnixAccept(srv_expr) => {
                    let (srv_r, srv_ty) = self.lower_expr(srv_expr);
                    let out_dst = self.alloc_reg();
                    if srv_ty == Type::TcpListener {
                        ir_arms.push(IrSelectArm::TcpAccept {
                            listener: srv_r,
                            out_dst,
                        });
                        bound_regs.push(Some((out_dst, Type::Option(Box::new(Type::TcpStream)))));
                    } else if srv_ty == Type::WsListener {
                        ir_arms.push(IrSelectArm::WsAccept {
                            listener: srv_r,
                            out_dst,
                        });
                        bound_regs.push(Some((out_dst, Type::Option(Box::new(Type::WsConn)))));
                    } else {
                        ir_arms.push(IrSelectArm::UnixAccept {
                            listener: srv_r,
                            out_dst,
                        });
                        bound_regs.push(Some((out_dst, Type::Option(Box::new(Type::UnixStream)))));
                    }
                }
                SelectSource::ReadLine(src_expr) => {
                    let (src_r, src_ty) = self.lower_expr(src_expr);
                    let out_dst = self.alloc_reg();
                    if src_ty == Type::ChildProc {
                        ir_arms.push(IrSelectArm::ChildReadLine {
                            proc: src_r,
                            is_stderr: false,
                            out_dst,
                        });
                    } else if src_ty == Type::UnixStream {
                        ir_arms.push(IrSelectArm::UnixReadLine {
                            stream: src_r,
                            out_dst,
                        });
                    } else if src_ty == Type::TcpStream {
                        ir_arms.push(IrSelectArm::TcpReadLine {
                            stream: src_r,
                            out_dst,
                        });
                    } else {
                        self.parent
                            .unsupported(src_expr.span, "select .read_line()");
                        return (self.alloc_reg(), Type::Void);
                    }
                    bound_regs.push(Some((out_dst, Type::Option(Box::new(Type::Str)))));
                }
                SelectSource::ChildStderr(proc_expr) => {
                    let (proc_r, _) = self.lower_expr(proc_expr);
                    let out_dst = self.alloc_reg();
                    ir_arms.push(IrSelectArm::ChildReadLine {
                        proc: proc_r,
                        is_stderr: true,
                        out_dst,
                    });
                    bound_regs.push(Some((out_dst, Type::Option(Box::new(Type::Str)))));
                }
                SelectSource::Timeout(ms_expr) => {
                    let (ms_r, _) = self.lower_expr_expected(ms_expr, Some(&Type::I64));
                    ir_arms.push(IrSelectArm::Timeout { ms: ms_r });
                    bound_regs.push(None);
                }
                SelectSource::Default(_) => {
                    ir_arms.push(IrSelectArm::Default);
                    bound_regs.push(None);
                }
            }
        }

        let winner_dst = self.alloc_reg();
        self.instrs.push(IrInstr::SelectWait {
            winner_dst,
            arms: ir_arms,
        });

        let end_lbl = self.alloc_label();
        let mut res_slot: Option<(VarId, IrType, Type)> =
            expected.filter(|t| **t != Type::Void).map(|t| {
                let ir_ty = self.parent.type_to_ir(t, span);
                let vid = self.alloc_temp_var("__select_res", ir_ty.clone());
                (vid, ir_ty, t.clone())
            });

        for (idx, (arm, bound)) in arms.iter().zip(bound_regs).enumerate() {
            let is_last = idx + 1 == arms.len();
            let next_lbl = if is_last {
                None
            } else {
                Some(self.alloc_label())
            };
            if let Some(nl) = next_lbl {
                let lit_r = self.alloc_reg();
                self.instrs.push(IrInstr::ConstInt {
                    dst: lit_r,
                    val: idx as i64,
                });
                let cmp_r = self.alloc_reg();
                self.instrs.push(IrInstr::Binary {
                    dst: cmp_r,
                    op: BinaryOp::Eq,
                    lhs: winner_dst,
                    rhs: lit_r,
                    lhs_ty: IrType::I64,
                    rhs_ty: IrType::I64,
                    out_ty: IrType::Bool,
                    region: ArenaRegion::Frame,
                });
                self.instrs.push(IrInstr::JumpIfFalse {
                    cond: cmp_r,
                    target: nl,
                });
            }

            self.scopes.push(HashMap::new());
            if let (Some((bname, _)), Some((out_r, b_sem_ty))) = (&arm.binding, bound) {
                if bname != "_" {
                    let b_ir_ty = self.parent.type_to_ir(&b_sem_ty, arm.span);
                    let vid = self.alloc_var(bname, b_ir_ty.clone(), b_sem_ty);
                    self.instrs.push(IrInstr::StoreVar {
                        var: vid,
                        src: out_r,
                        ty: b_ir_ty,
                    });
                }
            }

            match &arm.body {
                MatchArmBody::Block(block) => {
                    self.lower_block(block, false);
                }
                MatchArmBody::Expr(expr) => {
                    let hint_ty = res_slot.as_ref().map(|(_, _, st)| st.clone());
                    let (mut arm_r, arm_ty) =
                        self.lower_expr_expected(expr, hint_ty.as_ref().or(expected));
                    arm_r = self.coerce_shape_to_list(arm_r);
                    if arm_ty != Type::Void {
                        let (vid, ir_ty) = match &res_slot {
                            Some((vid, ir_ty, _)) => (*vid, ir_ty.clone()),
                            None => {
                                let ir_ty = self.parent.type_to_ir(&arm_ty, expr.span);
                                let vid = self.alloc_temp_var("__select_res", ir_ty.clone());
                                res_slot = Some((vid, ir_ty.clone(), arm_ty));
                                (vid, ir_ty)
                            }
                        };
                        self.instrs.push(IrInstr::StoreVar {
                            var: vid,
                            src: arm_r,
                            ty: ir_ty,
                        });
                    }
                }
            }

            self.scopes.pop();
            self.instrs.push(IrInstr::Jump(end_lbl));
            if let Some(nl) = next_lbl {
                self.instrs.push(IrInstr::Label(nl));
            }
        }

        self.instrs.push(IrInstr::Label(end_lbl));
        if let Some((vid, ir_ty, sem_ty)) = res_slot {
            let dst = self.alloc_reg();
            self.instrs.push(IrInstr::LoadVar {
                dst,
                var: vid,
                ty: ir_ty,
            });
            (dst, sem_ty)
        } else {
            (self.alloc_reg(), Type::Void)
        }
    }

    fn lower_lambda(
        &mut self,
        params: &[LambdaParam],
        ret_ty_ann: Option<&TypeAnn>,
        body: &LambdaBody,
        span: Span,
        expected: Option<&Type>,
    ) -> (Reg, Type) {
        let (exp_params, exp_ret) = match expected {
            Some(Type::Fn(ps, r)) => (Some(ps.as_slice()), Some(r.as_ref())),
            _ => (None, None),
        };
        let mut param_sem_tys = Vec::with_capacity(params.len());
        for (i, p) in params.iter().enumerate() {
            let pty = if let Some(ann) = &p.ty {
                self.resolve_type_ann(ann)
            } else if let Some(ep) = exp_params {
                ep.get(i).cloned().unwrap_or(Type::Void)
            } else {
                Type::Void
            };
            param_sem_tys.push(pty);
        }
        let explicit_ret = ret_ty_ann
            .map(|a| self.resolve_type_ann(a))
            .or_else(|| exp_ret.cloned());

        let mut bound: HashSet<String> = params.iter().map(|p| p.name.clone()).collect();
        let mut free_names: Vec<String> = Vec::new();
        let mut seen_free: HashSet<String> = HashSet::new();
        match body {
            LambdaBody::Expr(e) => {
                collect_free_vars_expr(e, &mut bound, &mut seen_free, &mut free_names);
            }
            LambdaBody::Block(b) => {
                collect_free_vars_block(b, &mut bound, &mut seen_free, &mut free_names);
            }
        }

        let mut cap_regs = Vec::new();
        let mut cap_infos = Vec::new();
        for fname in free_names {
            if let Some(info) = self.lookup_var(&fname) {
                let r = self.alloc_reg();
                self.instrs.push(IrInstr::LoadVar {
                    dst: r,
                    var: info.id,
                    ty: info.ir_ty.clone(),
                });
                cap_regs.push((r, info.ir_ty.clone()));
                cap_infos.push((fname, info.ir_ty, info.semantic_ty));
            }
        }

        let lam_id = self.parent.thunk_counter;
        self.parent.thunk_counter += 1;
        let lam_name = format!("__mora_lambda_{}", lam_id);

        let mut lam_low = FnLowerer {
            parent: self.parent,
            next_reg: 0,
            next_var: 0,
            next_label: 0,
            next_loop: 0,
            locals: Vec::new(),
            scopes: vec![HashMap::new()],
            defer_scopes: Vec::new(),
            pending_handlers: Vec::new(),
            loop_stack: Vec::new(),
            instrs: Vec::new(),
            instr_spans: Vec::new(),
            sig_syms: HashMap::new(),
            ret_sem_ty: explicit_ret.clone().unwrap_or(Type::Void),
            reg_is_shape_list: HashSet::new(),
            impl_target: self.impl_target.clone(),
        };

        let mut closure_captures = Vec::with_capacity(cap_infos.len());
        for (cname, cir_ty, csem_ty) in cap_infos {
            let vid = lam_low.alloc_var(&cname, cir_ty.clone(), csem_ty);
            closure_captures.push((vid, cir_ty));
        }

        let mut ir_params = Vec::with_capacity(params.len());
        let mut param_ir_tys = Vec::with_capacity(params.len());
        for (p, psem) in params.iter().zip(param_sem_tys.iter()) {
            let pir = lam_low.parent.type_to_ir(psem, p.name_span);
            let vid = lam_low.alloc_var(&p.name, pir.clone(), psem.clone());
            ir_params.push((vid, pir.clone()));
            param_ir_tys.push(pir);
        }

        let actual_ret_sem = match body {
            LambdaBody::Expr(e) => {
                let (res_r, r_sem) = lam_low.lower_expr_expected(e, explicit_ret.as_ref());
                let r_ir = lam_low.parent.type_to_ir(&r_sem, e.span);
                if r_ir == IrType::Void {
                    lam_low.instrs.push(IrInstr::Return(None));
                } else {
                    lam_low.instrs.push(IrInstr::Return(Some((res_r, r_ir))));
                }
                r_sem
            }
            LambdaBody::Block(b) => {
                let r_sem = explicit_ret.unwrap_or(Type::Void);
                lam_low.ret_sem_ty = r_sem.clone();
                lam_low.lower_block(b, false);
                r_sem
            }
        };

        let ret_ir = lam_low.parent.type_to_ir(&actual_ret_sem, span);
        lam_low.finish_defer_handlers(None);
        let lam_fn = IrFn {
            name: lam_name.clone(),
            mut_self: false,
            params: ir_params,
            locals: lam_low.locals,
            ret_ty: ret_ir.clone(),
            instrs: lam_low.instrs,
            instr_spans: lam_low.instr_spans,
            num_regs: lam_low.next_reg,
            is_closure: true,
            closure_captures,
        };
        self.parent.extra_fns.push(lam_fn);

        let fn_sem_ty = Type::Fn(param_sem_tys, Box::new(actual_ret_sem));
        let fn_ir_ty = IrType::Fn(param_ir_tys, Box::new(ret_ir));
        let dst = self.alloc_reg();
        self.instrs.push(IrInstr::MakeClosure {
            dst,
            fn_name: lam_name,
            captures: cap_regs,
            fn_ty: fn_ir_ty,
        });
        (dst, fn_sem_ty)
    }
}

fn collect_free_vars_block(
    block: &Block,
    bound: &mut HashSet<String>,
    seen: &mut HashSet<String>,
    out: &mut Vec<String>,
) {
    let mut local_added = Vec::new();
    for stmt in &block.stmts {
        match stmt {
            Stmt::Let { name, value, .. } => {
                collect_free_vars_expr(value, bound, seen, out);
                if bound.insert(name.clone()) {
                    local_added.push(name.clone());
                }
            }
            Stmt::Assign { target, value, .. } => {
                match target {
                    AssignTarget::Var { .. } => {}
                    AssignTarget::Index { object, index, .. } => {
                        collect_free_vars_expr(object, bound, seen, out);
                        collect_free_vars_expr(index, bound, seen, out);
                    }
                    AssignTarget::Field { object, .. } => {
                        collect_free_vars_expr(object, bound, seen, out);
                    }
                }
                collect_free_vars_expr(value, bound, seen, out);
            }
            Stmt::ExprStmt(e, _) => collect_free_vars_expr(e, bound, seen, out),
            Stmt::Return(Some(e), _) => collect_free_vars_expr(e, bound, seen, out),
            Stmt::Return(None, _) | Stmt::Break(_) | Stmt::Continue(_) => {}
            Stmt::If {
                cond,
                then_block,
                else_branch,
                ..
            } => {
                collect_free_vars_expr(cond, bound, seen, out);
                collect_free_vars_block(then_block, bound, seen, out);
                if let Some(eb) = else_branch {
                    match eb {
                        ElseBranch::Block(b) => collect_free_vars_block(b, bound, seen, out),
                        ElseBranch::If(s) => {
                            let tmp = Block {
                                stmts: vec![(**s).clone()],
                                span: Span::new(0, 0, 1, 1),
                            };
                            collect_free_vars_block(&tmp, bound, seen, out);
                        }
                    }
                }
            }
            Stmt::While { cond, body, .. } => {
                collect_free_vars_expr(cond, bound, seen, out);
                collect_free_vars_block(body, bound, seen, out);
            }
            Stmt::ForIn {
                var, iter, body, ..
            } => {
                collect_free_vars_expr(iter, bound, seen, out);
                let inserted = bound.insert(var.clone());
                collect_free_vars_block(body, bound, seen, out);
                if inserted {
                    bound.remove(var);
                }
            }
            Stmt::ForRange {
                var,
                start,
                end,
                body,
                ..
            } => {
                collect_free_vars_expr(start, bound, seen, out);
                collect_free_vars_expr(end, bound, seen, out);
                let inserted = bound.insert(var.clone());
                collect_free_vars_block(body, bound, seen, out);
                if inserted {
                    bound.remove(var);
                }
            }
            Stmt::Defer { body, .. } => collect_free_vars_block(body, bound, seen, out),
            Stmt::TryCatch {
                try_block,
                catch_var,
                catch_block,
                ..
            } => {
                collect_free_vars_block(try_block, bound, seen, out);
                let inserted = bound.insert(catch_var.clone());
                collect_free_vars_block(catch_block, bound, seen, out);
                if inserted {
                    bound.remove(catch_var);
                }
            }
        }
    }
    for name in local_added {
        bound.remove(&name);
    }
}

fn collect_free_vars_expr(
    expr: &Expr,
    bound: &mut HashSet<String>,
    seen: &mut HashSet<String>,
    out: &mut Vec<String>,
) {
    match &expr.kind {
        ExprKind::IntLit(_)
        | ExprKind::FloatLit(_)
        | ExprKind::BoolLit(_)
        | ExprKind::StrLit(_)
        | ExprKind::TypeArg(_) => {}
        ExprKind::Ident(name) => {
            if !bound.contains(name) && seen.insert(name.clone()) {
                out.push(name.clone());
            }
        }
        ExprKind::ListLit(items) => {
            for i in items {
                collect_free_vars_expr(i, bound, seen, out);
            }
        }
        ExprKind::MapLit(entries) => {
            for (k, v) in entries {
                collect_free_vars_expr(k, bound, seen, out);
                collect_free_vars_expr(v, bound, seen, out);
            }
        }
        ExprKind::StructLit { fields, .. } => {
            for (_, _, e) in fields {
                collect_free_vars_expr(e, bound, seen, out);
            }
        }
        ExprKind::Unary { expr: e, .. }
        | ExprKind::Field { object: e, .. }
        | ExprKind::TryOp(e)
        | ExprKind::Spawn(e) => collect_free_vars_expr(e, bound, seen, out),
        ExprKind::Binary { left, right, .. }
        | ExprKind::Index {
            object: left,
            index: right,
        } => {
            collect_free_vars_expr(left, bound, seen, out);
            collect_free_vars_expr(right, bound, seen, out);
        }
        ExprKind::Call { callee, args, .. } => {
            collect_free_vars_expr(callee, bound, seen, out);
            for a in args {
                collect_free_vars_expr(a, bound, seen, out);
            }
        }
        ExprKind::EnumCtor { args, .. } => {
            for a in args {
                collect_free_vars_expr(a, bound, seen, out);
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            collect_free_vars_expr(scrutinee, bound, seen, out);
            for arm in arms {
                match &arm.body {
                    MatchArmBody::Expr(e) => collect_free_vars_expr(e, bound, seen, out),
                    MatchArmBody::Block(b) => collect_free_vars_block(b, bound, seen, out),
                }
            }
        }
        ExprKind::Select { .. } => {}
        ExprKind::Lambda { params, body, .. } => {
            let mut added = Vec::new();
            for p in params {
                if bound.insert(p.name.clone()) {
                    added.push(p.name.clone());
                }
            }
            match body {
                LambdaBody::Expr(e) => collect_free_vars_expr(e, bound, seen, out),
                LambdaBody::Block(b) => collect_free_vars_block(b, bound, seen, out),
            }
            for n in added {
                bound.remove(&n);
            }
        }
    }
}

struct VariantFieldBinding {
    name: String,
    field_idx: usize,
    ty: Type,
}

fn is_untyped_variant_ctor(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Ident(s) if s == "None" => true,
        ExprKind::EnumCtor {
            enum_name, variant, ..
        } if (enum_name == "Option" && variant == "None")
            || (enum_name == "Result" && (variant == "Ok" || variant == "Err")) =>
        {
            true
        }
        ExprKind::Call { callee, .. } => matches!(
            &callee.kind,
            ExprKind::Ident(name) if name == "Ok" || name == "Err"
        ),
        _ => false,
    }
}

pub(super) fn dim_ann_to_dim(ann: &DimAnn) -> Dim {
    match ann {
        DimAnn::Lit(n, _) => Dim::Lit(*n),
        DimAnn::Sym(s, _) => Dim::Sym(s.clone()),
        DimAnn::Runtime(s, _) => Dim::Runtime(s.clone()),
        DimAnn::BinOp { op, lhs, rhs, .. } => {
            Dim::bin_op(*op, dim_ann_to_dim(lhs), dim_ann_to_dim(rhs))
        }
    }
}

pub(super) fn substitute_dims(ty: &Type, map: &HashMap<String, Dim>) -> Type {
    match ty {
        Type::Tensor(dims) => Type::Tensor(dims.iter().map(|d| d.substitute(map)).collect()),
        Type::List(inner) => Type::List(Box::new(substitute_dims(inner, map))),
        Type::Map(k, v) => Type::Map(
            Box::new(substitute_dims(k, map)),
            Box::new(substitute_dims(v, map)),
        ),
        Type::Option(inner) => Type::Option(Box::new(substitute_dims(inner, map))),
        Type::Result(ok, err) => Type::Result(
            Box::new(substitute_dims(ok, map)),
            Box::new(substitute_dims(err, map)),
        ),
        other => other.clone(),
    }
}
