// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::span::Span;
use crate::types::{Dim, Type};

use super::lower_expr::dim_ann_to_dim;
use super::types::*;
use super::Lowerer;

pub(super) struct LoopTargets {
    cont: LabelId,
    exit: LabelId,
    defer_depth: usize,
}

#[derive(Clone)]
pub(super) struct VarInfo {
    pub(super) id: VarId,
    pub(super) ir_ty: IrType,
    pub(super) semantic_ty: Type,
}
pub(super) struct PendingHandler {
    pub(super) label: LabelId,
    pub(super) instrs: Vec<IrInstr>,
    pub(super) spans: Vec<Option<Span>>,
}

pub(super) struct FnLowerer<'a, 'b> {
    pub(super) parent: &'a mut Lowerer<'b>,
    pub(super) next_reg: usize,
    pub(super) next_var: usize,
    pub(super) next_label: usize,
    pub(super) next_loop: usize,
    pub(super) locals: Vec<IrVar>,
    pub(super) scopes: Vec<HashMap<String, VarInfo>>,
    pub(super) defer_scopes: Vec<Vec<Block>>,
    pub(super) pending_handlers: Vec<PendingHandler>,
    pub(super) loop_stack: Vec<LoopTargets>,
    pub(super) instrs: Vec<IrInstr>,
    pub(super) instr_spans: Vec<Option<Span>>,
    pub(super) sig_syms: HashMap<String, Dim>,
    pub(super) ret_sem_ty: Type,
    pub(super) reg_is_shape_list: HashSet<Reg>,
    pub(super) impl_target: Option<String>,
}

impl<'a, 'b> FnLowerer<'a, 'b> {
    pub(super) fn resolve_target_name<'t>(&'t self, raw: &'t str) -> &'t str {
        if raw == "Self" {
            self.impl_target.as_deref().unwrap_or(raw)
        } else {
            raw
        }
    }

    pub(super) fn infer_lvalue_type(&self, expr: &Expr) -> Option<Type> {
        match &expr.kind {
            ExprKind::Ident(name) => self.lookup_var(name).map(|v| v.semantic_ty),
            ExprKind::Field { object, field, .. } => match self.infer_lvalue_type(object)? {
                Type::Schema(sname) => self
                    .parent
                    .checked
                    .schemas
                    .get(&sname)
                    .and_then(|d| d.field_map.get(field))
                    .cloned(),
                _ => None,
            },
            ExprKind::Index { object, .. } => match self.infer_lvalue_type(object)? {
                Type::List(inner) => Some(*inner),
                Type::Map(_, val) => Some(*val),
                Type::Tensor(_) => Some(Type::F32),
                _ => None,
            },
            _ => None,
        }
    }
    pub(super) fn coerce_shape_to_list(&mut self, reg: Reg) -> Reg {
        if !self.reg_is_shape_list.contains(&reg) {
            return reg;
        }
        let dst = self.alloc_reg();
        self.instrs.push(IrInstr::ShapeToList { dst, src: reg });
        dst
    }

    pub(super) fn lower_lvalue_path(
        &mut self,
        expr: &Expr,
    ) -> Option<(VarId, Type, Vec<IrLValueStep>, String)> {
        match &expr.kind {
            ExprKind::Ident(name) => {
                let info = self.lookup_var(name)?;
                let root_schema = match &info.semantic_ty {
                    Type::Schema(s) => s.clone(),
                    _ => String::new(),
                };
                Some((info.id, info.semantic_ty, Vec::new(), root_schema))
            }
            ExprKind::Field {
                object,
                field,
                field_span,
                ..
            } => {
                let (var, obj_ty, mut steps, root_schema) = self.lower_lvalue_path(object)?;
                let Type::Schema(sname) = obj_ty else {
                    self.parent
                        .unsupported(*field_span, "target assignment bukan schema");
                    return None;
                };
                let fty = self
                    .parent
                    .checked
                    .schemas
                    .get(&sname)
                    .and_then(|d| d.field_map.get(field))
                    .cloned()
                    .unwrap_or(Type::Void);
                steps.push(IrLValueStep::Field {
                    owner_schema: sname,
                    field: field.clone(),
                });
                Some((var, fty, steps, root_schema))
            }
            ExprKind::Index { object, index } => {
                let (var, obj_ty, mut steps, root_schema) = self.lower_lvalue_path(object)?;
                match obj_ty {
                    Type::List(elem_ty) => {
                        let elem_ir = self.parent.type_to_ir(&elem_ty, expr.span);
                        let (idx_r, _) = self.lower_expr(index);
                        steps.push(IrLValueStep::Index {
                            idx: idx_r,
                            elem_ty: elem_ir,
                        });
                        Some((var, *elem_ty, steps, root_schema))
                    }
                    Type::Map(k_ty, v_ty) => {
                        let k_ir = self.parent.type_to_ir(&k_ty, expr.span);
                        let v_ir = self.parent.type_to_ir(&v_ty, expr.span);
                        let (key_r, _) = self.lower_expr_expected(index, Some(&k_ty));
                        steps.push(IrLValueStep::MapIndex {
                            key: key_r,
                            key_ty: k_ir,
                            val_ty: v_ir,
                        });
                        Some((var, *v_ty, steps, root_schema))
                    }
                    _ => {
                        self.parent.unsupported(
                            expr.span,
                            "target assignment bukan list[T] atau map[K, V]",
                        );
                        None
                    }
                }
            }
            _ => {
                self.parent
                    .unsupported(expr.span, "target assignment kompleks");
                None
            }
        }
    }
    pub(super) fn alloc_reg(&mut self) -> Reg {
        let r = Reg(self.next_reg);
        self.next_reg += 1;
        r
    }

    pub(super) fn alloc_label(&mut self) -> LabelId {
        let l = LabelId(self.next_label);
        self.next_label += 1;
        l
    }

    pub(super) fn alloc_var(&mut self, name: &str, ir_ty: IrType, semantic_ty: Type) -> VarId {
        let id = VarId(self.next_var);
        self.next_var += 1;
        self.locals.push(IrVar {
            id,
            name: name.to_string(),
            ty: ir_ty.clone(),
        });
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(
                name.to_string(),
                VarInfo {
                    id,
                    ir_ty,
                    semantic_ty,
                },
            );
        }
        id
    }

    pub(super) fn lookup_var(&self, name: &str) -> Option<VarInfo> {
        for scope in self.scopes.iter().rev() {
            if let Some(v) = scope.get(name) {
                return Some(v.clone());
            }
        }
        None
    }

    pub(super) fn emit_defers_down_to(&mut self, target_depth: usize) {
        if self.defer_scopes.len() <= target_depth {
            return;
        }
        let frames: Vec<Vec<Block>> = self.defer_scopes[target_depth..].to_vec();
        for frame in frames.into_iter().rev() {
            for d in frame.into_iter().rev() {
                self.lower_block(&d, true);
                self.instrs.push(IrInstr::PopDefer);
                self.instr_spans.push(None);
            }
        }
    }

    pub(super) fn lower_block(&mut self, block: &Block, push_scope: bool) {
        if push_scope {
            self.scopes.push(HashMap::new());
        }
        self.defer_scopes.push(Vec::new());
        for stmt in &block.stmts {
            self.lower_stmt(stmt);
        }
        let my_defers = self.defer_scopes.pop().unwrap_or_default();
        if !my_defers.is_empty()
            && !matches!(
                self.instrs.last(),
                Some(IrInstr::Return(_) | IrInstr::Jump(_))
            )
        {
            for d in my_defers.into_iter().rev() {
                self.lower_block(&d, true);
                self.instrs.push(IrInstr::PopDefer);
                self.instr_spans.push(None);
            }
        }
        if push_scope {
            self.scopes.pop();
        }
    }

    pub(super) fn finish_defer_handlers(&mut self, skip_label: Option<LabelId>) {
        for handler in std::mem::take(&mut self.pending_handlers) {
            self.instrs.push(IrInstr::Label(handler.label));
            self.instr_spans.push(None);
            self.instrs.extend(handler.instrs);
            self.instr_spans.extend(handler.spans);
            self.instrs.push(IrInstr::HandlerEnd);
            self.instr_spans.push(None);
        }
        if let Some(label) = skip_label {
            self.instrs.push(IrInstr::Label(label));
            self.instr_spans.push(None);
        }
    }

    pub(super) fn resolve_type_ann(&mut self, ann: &TypeAnn) -> Type {
        match ann {
            TypeAnn::I64(_) => Type::I64,
            TypeAnn::F32(_) => Type::F32,
            TypeAnn::F64(_) => Type::F64,
            TypeAnn::Bool(_) => Type::Bool,
            TypeAnn::Str(_) => Type::Str,
            TypeAnn::Bytes(_) => Type::Bytes,
            TypeAnn::Request(_) => Type::Request,
            TypeAnn::Response(_) => Type::Response,
            TypeAnn::ProcResult(_) => Type::ProcResult,
            TypeAnn::ChildProc(_) => Type::ChildProc,
            TypeAnn::UnixListener(_) => Type::UnixListener,
            TypeAnn::UnixStream(_) => Type::UnixStream,
            TypeAnn::TcpListener(_) => Type::TcpListener,
            TypeAnn::TcpStream(_) => Type::TcpStream,
            TypeAnn::UdpSocket(_) => Type::UdpSocket,
            TypeAnn::WsListener(_) => Type::WsListener,
            TypeAnn::WsConn(_) => Type::WsConn,
            TypeAnn::Ptr(_) => Type::Ptr,
            TypeAnn::List(inner, _) => Type::List(Box::new(self.resolve_type_ann(inner))),
            TypeAnn::Map(k, v, _) => Type::Map(
                Box::new(self.resolve_type_ann(k)),
                Box::new(self.resolve_type_ann(v)),
            ),
            TypeAnn::Task(inner, _) => Type::Task(Box::new(self.resolve_type_ann(inner))),
            TypeAnn::Chan(inner, _) => Type::Chan(Box::new(self.resolve_type_ann(inner))),
            TypeAnn::Mutex(inner, _) => Type::Mutex(Box::new(self.resolve_type_ann(inner))),
            TypeAnn::RwLock(inner, _) => Type::RwLock(Box::new(self.resolve_type_ann(inner))),
            TypeAnn::AtomicI64(_) => Type::AtomicI64,
            TypeAnn::AtomicBool(_) => Type::AtomicBool,
            TypeAnn::AtomicF64(_) => Type::AtomicF64,
            TypeAnn::Calibrated(inner, _) => {
                Type::Calibrated(Box::new(self.resolve_type_ann(inner)))
            }
            TypeAnn::Option(inner, _) => Type::Option(Box::new(self.resolve_type_ann(inner))),
            TypeAnn::Result(ok, err, _) => Type::Result(
                Box::new(self.resolve_type_ann(ok)),
                Box::new(self.resolve_type_ann(err)),
            ),
            TypeAnn::Named(n, _) => {
                if self.parent.checked.enums.contains_key(n) {
                    Type::Enum(n.clone())
                } else {
                    Type::Schema(n.clone())
                }
            }
            TypeAnn::Tensor(dims, _) => {
                let d = dims.iter().map(dim_ann_to_dim).collect();
                Type::Tensor(d)
            }
            TypeAnn::Fn { params, ret, .. } => {
                let ps = params.iter().map(|p| self.resolve_type_ann(p)).collect();
                let r = ret
                    .as_ref()
                    .map(|t| self.resolve_type_ann(t))
                    .unwrap_or(Type::Void);
                Type::Fn(ps, Box::new(r))
            }
            TypeAnn::Generic(_, _, _) => Type::Void,
        }
    }

    pub(super) fn resolve_ir_type_arg(&mut self, arg: &Expr) -> Option<Type> {
        if let Some(ty) = self
            .parent
            .checked
            .resolved_type_args
            .get(&(arg.span.start, arg.span.end))
        {
            return Some(ty.clone());
        }
        match &arg.kind {
            ExprKind::TypeArg(ann) => Some(self.resolve_type_ann(ann)),
            ExprKind::Ident(name) => {
                if self.parent.checked.schemas.contains_key(name) {
                    Some(Type::Schema(name.clone()))
                } else if self.parent.checked.enums.contains_key(name) {
                    Some(Type::Enum(name.clone()))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub(super) fn lower_stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Let {
                name,
                ty,
                value,
                span,
                ..
            } => {
                let expected_ann = ty.as_ref().map(|a| self.resolve_type_ann(a));
                let (mut reg, inferred_ty) = self.lower_expr_expected(value, expected_ann.as_ref());
                if let Some(TypeAnn::Tensor(ann_dims, _)) = ty {
                    let resolved_dims: Vec<Dim> = ann_dims.iter().map(dim_ann_to_dim).collect();
                    let needs_runtime_assert = matches!(inferred_ty, Type::UncheckedTensor { .. })
                        || resolved_dims.iter().any(Dim::has_runtime)
                        || matches!(
                            &inferred_ty,
                            Type::Tensor(idims) if idims.iter().any(Dim::has_runtime)
                        );
                    if needs_runtime_assert {
                        let expected_dims: Vec<Option<usize>> = resolved_dims
                            .iter()
                            .map(|d| match d {
                                Dim::Lit(n) => Some(*n),
                                _ => None,
                            })
                            .collect();
                        self.instrs.push(IrInstr::AssertTensorShape {
                            src: reg,
                            expected_dims,
                        });
                    }
                }
                let final_sem_ty = expected_ann.unwrap_or(inferred_ty);
                let keep_shape_list = ty.is_none()
                    && self.reg_is_shape_list.contains(&reg)
                    && matches!(final_sem_ty, Type::List(ref inner) if **inner == Type::I64);
                let ir_ty = if keep_shape_list {
                    IrType::ShapeList
                } else {
                    if self.reg_is_shape_list.contains(&reg) {
                        reg = self.coerce_shape_to_list(reg);
                    }
                    self.parent.type_to_ir(&final_sem_ty, *span)
                };
                let vid = self.alloc_var(name, ir_ty.clone(), final_sem_ty);
                self.instrs.push(IrInstr::StoreVar {
                    var: vid,
                    src: reg,
                    ty: ir_ty,
                });
            }
            Stmt::Assign {
                target,
                value,
                span,
            } => match target {
                    AssignTarget::Var { name, .. } => {
                        let info = self.lookup_var(name);
                        let expected = info.as_ref().map(|i| i.semantic_ty.clone());
                        let (mut val_reg, _) = self.lower_expr_expected(value, expected.as_ref());
                        if let Some(info) = info {
                            if info.ir_ty != IrType::ShapeList {
                                val_reg = self.coerce_shape_to_list(val_reg);
                            }
                            self.instrs.push(IrInstr::StoreVar {
                                var: info.id,
                                src: val_reg,
                                ty: info.ir_ty,
                            });
                        }
                    }
                    AssignTarget::Index { object, index, .. } => {
                        let lval = self.lower_lvalue_path(object);
                        let key_sem = lval.as_ref().and_then(|(_, obj_ty, _, _)| match obj_ty {
                            Type::Map(k, _) => Some((**k).clone()),
                            _ => None,
                        });
                        let (idx_r, _) = self.lower_expr_expected(index, key_sem.as_ref());
                        let elem_sem = lval.as_ref().and_then(|(_, obj_ty, _, _)| match obj_ty {
                            Type::List(inner) | Type::Map(_, inner) => Some((**inner).clone()),
                            _ => None,
                        });
                        let (mut val_r, val_ty) = self.lower_expr_expected(value, elem_sem.as_ref());
                        val_r = self.coerce_shape_to_list(val_r);
                        if let Some((var_id, obj_ty, steps, _)) = lval {
                            match obj_ty {
                                Type::Map(k_ty, v_ty) => {
                                    let k_ir = self.parent.type_to_ir(&k_ty, *span);
                                    let v_ir = self.parent.type_to_ir(&v_ty, *span);
                                    self.instrs.push(IrInstr::MapSet {
                                        var: var_id,
                                        path: steps,
                                        key: idx_r,
                                        val: val_r,
                                        key_ty: k_ir,
                                        val_ty: v_ir,
                                    });
                                }
                                Type::List(inner) => {
                                    let elem_ir = self.parent.type_to_ir(&inner, *span);
                                    self.instrs.push(IrInstr::ListSet {
                                        var: var_id,
                                        path: steps,
                                        idx: idx_r,
                                        val: val_r,
                                        elem_ty: elem_ir,
                                    });
                                }
                                Type::Bytes => {
                                    self.instrs.push(IrInstr::BytesSet {
                                        var: var_id,
                                        path: steps,
                                        idx: idx_r,
                                        val: val_r,
                                    });
                                }
                                _ => {
                                    let elem_ir = self.parent.type_to_ir(&val_ty, *span);
                                    self.instrs.push(IrInstr::ListSet {
                                        var: var_id,
                                        path: steps,
                                        idx: idx_r,
                                        val: val_r,
                                        elem_ty: elem_ir,
                                    });
                                }
                            }
                        }
                    }
                    AssignTarget::Field {
                        object,
                        field,
                        field_span,
                        ..
                    } => {
                        let lval = self.lower_lvalue_path(object);
                        let field_sem = lval.as_ref().and_then(|(_, obj_ty, _, _)| match obj_ty {
                            Type::Schema(sname) => self
                                .parent
                                .checked
                                .schemas
                                .get(sname)
                                .and_then(|d| d.field_map.get(field))
                                .cloned(),
                            _ => None,
                        });
                        let (mut val_reg, val_sem_ty) =
                            self.lower_expr_expected(value, field_sem.as_ref());
                        val_reg = self.coerce_shape_to_list(val_reg);
                        if let Some((var_id, obj_ty, mut steps, root_schema)) = lval {
                            if let Type::Schema(sname) = obj_ty {
                                steps.push(IrLValueStep::Field {
                                    owner_schema: sname,
                                    field: field.clone(),
                                });
                                let field_ir_ty = self.parent.type_to_ir(&val_sem_ty, *span);
                                self.instrs.push(IrInstr::FieldSet {
                                    var: var_id,
                                    root_schema,
                                    path: steps,
                                    val: val_reg,
                                    ty: field_ir_ty,
                                });
                            } else {
                            self.parent
                                .unsupported(*field_span, "target assignment bukan schema");
                    }
                }
            }
            },
            Stmt::If {
                cond,
                then_block,
                else_branch,
                ..
            } => {
                let (cond_reg, _) = self.lower_expr(cond);
                let else_lbl = self.alloc_label();
                let end_lbl = self.alloc_label();
                self.instrs.push(IrInstr::JumpIfFalse {
                    cond: cond_reg,
                    target: if else_branch.is_some() {
                        else_lbl
                    } else {
                        end_lbl
                    },
                });
                self.lower_block(then_block, true);
                if let Some(eb) = else_branch {
                    self.instrs.push(IrInstr::Jump(end_lbl));
                    self.instrs.push(IrInstr::Label(else_lbl));
                    match eb {
                        ElseBranch::Block(b) => self.lower_block(b, true),
                        ElseBranch::If(nested) => self.lower_stmt(nested),
                    }
                }
                self.instrs.push(IrInstr::Label(end_lbl));
            }
            Stmt::ForRange {
                var,
                start,
                end,
                body,
                ..
            } => {
                let (start_reg, _) = self.lower_expr(start);
                let (end_reg, _) = self.lower_expr(end);
                self.scopes.push(HashMap::new());
                let loop_var = self.alloc_var(var, IrType::I64, Type::I64);
                let end_var = self.alloc_var("__loop_end", IrType::I64, Type::I64);
                self.instrs.push(IrInstr::StoreVar {
                    var: loop_var,
                    src: start_reg,
                    ty: IrType::I64,
                });
                self.instrs.push(IrInstr::StoreVar {
                    var: end_var,
                    src: end_reg,
                    ty: IrType::I64,
                });

                let loop_id = self.next_loop;
                self.next_loop += 1;
                let header = self.alloc_label();
                let cont = self.alloc_label();
                let exit = self.alloc_label();

                self.instrs.push(IrInstr::LoopStart {
                    id: loop_id,
                    header,
                    cont,
                    exit,
                });
                self.instrs.push(IrInstr::Label(header));
                let cur_r = self.alloc_reg();
                let end_r = self.alloc_reg();
                let cond_r = self.alloc_reg();
                self.instrs.push(IrInstr::LoadVar {
                    dst: cur_r,
                    var: loop_var,
                    ty: IrType::I64,
                });
                self.instrs.push(IrInstr::LoadVar {
                    dst: end_r,
                    var: end_var,
                    ty: IrType::I64,
                });
                self.instrs.push(IrInstr::Binary {
                    dst: cond_r,
                    op: BinaryOp::Lt,
                    lhs: cur_r,
                    rhs: end_r,
                    lhs_ty: IrType::I64,
                    rhs_ty: IrType::I64,
                    out_ty: IrType::Bool,
                    region: ArenaRegion::Frame,
                });
                self.instrs.push(IrInstr::JumpIfFalse {
                    cond: cond_r,
                    target: exit,
                });

                let defer_depth = self.defer_scopes.len();
                self.loop_stack.push(LoopTargets {
                    cont,
                    exit,
                    defer_depth,
                });
                self.lower_block(body, false);
                self.loop_stack.pop();

                self.instrs.push(IrInstr::Label(cont));
                let cur_inc = self.alloc_reg();
                let one_r = self.alloc_reg();
                let next_r = self.alloc_reg();
                self.instrs.push(IrInstr::LoadVar {
                    dst: cur_inc,
                    var: loop_var,
                    ty: IrType::I64,
                });
                self.instrs.push(IrInstr::ConstInt { dst: one_r, val: 1 });
                self.instrs.push(IrInstr::Binary {
                    dst: next_r,
                    op: BinaryOp::Add,
                    lhs: cur_inc,
                    rhs: one_r,
                    lhs_ty: IrType::I64,
                    rhs_ty: IrType::I64,
                    out_ty: IrType::I64,
                    region: ArenaRegion::Frame,
                });
                self.instrs.push(IrInstr::StoreVar {
                    var: loop_var,
                    src: next_r,
                    ty: IrType::I64,
                });
                self.instrs.push(IrInstr::Jump(header));
                self.instrs.push(IrInstr::Label(exit));
                self.instrs.push(IrInstr::LoopEnd { id: loop_id });
                self.scopes.pop();
            }
            Stmt::While { cond, body, .. } => {
                let loop_id = self.next_loop;
                self.next_loop += 1;
                let header = self.alloc_label();
                let exit = self.alloc_label();
                self.instrs.push(IrInstr::LoopStart {
                    id: loop_id,
                    header,
                    cont: header,
                    exit,
                });
                self.instrs.push(IrInstr::Label(header));
                let (cond_r, _) = self.lower_expr(cond);
                self.instrs.push(IrInstr::JumpIfFalse {
                    cond: cond_r,
                    target: exit,
                });

                let defer_depth = self.defer_scopes.len();
                self.loop_stack.push(LoopTargets {
                    cont: header,
                    exit,
                    defer_depth,
                });
                self.lower_block(body, true);
                self.loop_stack.pop();

                self.instrs.push(IrInstr::Jump(header));
                self.instrs.push(IrInstr::Label(exit));
                self.instrs.push(IrInstr::LoopEnd { id: loop_id });
            }
            Stmt::ForIn {
                var,
                iter,
                body,
                span,
                ..
            } => {
                let (raw_iter, iter_ty) = self.lower_expr(iter);
                let iter_reg = self.coerce_shape_to_list(raw_iter);
                let Type::List(elem_sem_ty) = iter_ty else {
                    self.parent.unsupported(*span, "for .. in non-list");
                    return;
                };
                let elem_ir_ty = self.parent.type_to_ir(&elem_sem_ty, *span);
                let list_ir_ty = IrType::List(Box::new(elem_ir_ty.clone()));

                self.scopes.push(HashMap::new());
                let list_var = self.alloc_var(
                    "__iter_list",
                    list_ir_ty.clone(),
                    Type::List(elem_sem_ty.clone()),
                );
                self.instrs.push(IrInstr::StoreVar {
                    var: list_var,
                    src: iter_reg,
                    ty: list_ir_ty.clone(),
                });

                let idx_var = self.alloc_var("__iter_idx", IrType::I64, Type::I64);
                let zero_r = self.alloc_reg();
                self.instrs.push(IrInstr::ConstInt {
                    dst: zero_r,
                    val: 0,
                });
                self.instrs.push(IrInstr::StoreVar {
                    var: idx_var,
                    src: zero_r,
                    ty: IrType::I64,
                });

                let len_var = self.alloc_var("__iter_len", IrType::I64, Type::I64);
                let len_r = self.alloc_reg();
                self.instrs.push(IrInstr::ListLen {
                    dst: len_r,
                    src: iter_reg,
                });
                self.instrs.push(IrInstr::StoreVar {
                    var: len_var,
                    src: len_r,
                    ty: IrType::I64,
                });

                let elem_var = self.alloc_var(var, elem_ir_ty.clone(), *elem_sem_ty);

                let loop_id = self.next_loop;
                self.next_loop += 1;
                let header = self.alloc_label();
                let cont = self.alloc_label();
                let exit = self.alloc_label();

                self.instrs.push(IrInstr::LoopStart {
                    id: loop_id,
                    header,
                    cont,
                    exit,
                });
                self.instrs.push(IrInstr::Label(header));
                let cur_idx_r = self.alloc_reg();
                let len_load_r = self.alloc_reg();
                let cond_r = self.alloc_reg();
                self.instrs.push(IrInstr::LoadVar {
                    dst: cur_idx_r,
                    var: idx_var,
                    ty: IrType::I64,
                });
                self.instrs.push(IrInstr::LoadVar {
                    dst: len_load_r,
                    var: len_var,
                    ty: IrType::I64,
                });
                self.instrs.push(IrInstr::Binary {
                    dst: cond_r,
                    op: BinaryOp::Lt,
                    lhs: cur_idx_r,
                    rhs: len_load_r,
                    lhs_ty: IrType::I64,
                    rhs_ty: IrType::I64,
                    out_ty: IrType::Bool,
                    region: ArenaRegion::Frame,
                });
                self.instrs.push(IrInstr::JumpIfFalse {
                    cond: cond_r,
                    target: exit,
                });

                let list_load_r = self.alloc_reg();
                let elem_idx_r = self.alloc_reg();
                let elem_r = self.alloc_reg();
                self.instrs.push(IrInstr::LoadVar {
                    dst: list_load_r,
                    var: list_var,
                    ty: list_ir_ty,
                });
                self.instrs.push(IrInstr::LoadVar {
                    dst: elem_idx_r,
                    var: idx_var,
                    ty: IrType::I64,
                });
                self.instrs.push(IrInstr::ListGet {
                    dst: elem_r,
                    list: list_load_r,
                    idx: elem_idx_r,
                    elem_ty: elem_ir_ty.clone(),
                });
                self.instrs.push(IrInstr::StoreVar {
                    var: elem_var,
                    src: elem_r,
                    ty: elem_ir_ty,
                });

                let defer_depth = self.defer_scopes.len();
                self.loop_stack.push(LoopTargets {
                    cont,
                    exit,
                    defer_depth,
                });
                self.lower_block(body, false);
                self.loop_stack.pop();

                self.instrs.push(IrInstr::Label(cont));
                let cur_inc = self.alloc_reg();
                let one_r = self.alloc_reg();
                let next_r = self.alloc_reg();
                self.instrs.push(IrInstr::LoadVar {
                    dst: cur_inc,
                    var: idx_var,
                    ty: IrType::I64,
                });
                self.instrs.push(IrInstr::ConstInt { dst: one_r, val: 1 });
                self.instrs.push(IrInstr::Binary {
                    dst: next_r,
                    op: BinaryOp::Add,
                    lhs: cur_inc,
                    rhs: one_r,
                    lhs_ty: IrType::I64,
                    rhs_ty: IrType::I64,
                    out_ty: IrType::I64,
                    region: ArenaRegion::Frame,
                });
                self.instrs.push(IrInstr::StoreVar {
                    var: idx_var,
                    src: next_r,
                    ty: IrType::I64,
                });
                self.instrs.push(IrInstr::Jump(header));
                self.instrs.push(IrInstr::Label(exit));
                self.instrs.push(IrInstr::LoopEnd { id: loop_id });
                self.scopes.pop();
            }
            Stmt::TryCatch { span, .. } => {
                self.parent.unsupported(*span, "try / catch");
            }
            Stmt::Defer { body, .. } => {
                if let Some(frame) = self.defer_scopes.last_mut() {
                    frame.push(body.clone());
                }
                let label = self.alloc_label();
                let instr_start = self.instrs.len();
                let span_start = self.instr_spans.len();
                self.lower_block(body, true);
                let instrs = self.instrs.split_off(instr_start);
                let spans = self.instr_spans.split_off(span_start);
                self.pending_handlers.push(PendingHandler {
                    label,
                    instrs,
                    spans,
                });
                self.instrs.push(IrInstr::PushDefer(label));
                self.instr_spans.push(None);
            }
            Stmt::Break(_) => {
                if let Some(t) = self.loop_stack.last().map(|t| (t.exit, t.defer_depth)) {
                    self.emit_defers_down_to(t.1);
                    self.instrs.push(IrInstr::Jump(t.0));
                }
            }
            Stmt::Continue(_) => {
                if let Some(t) = self.loop_stack.last().map(|t| (t.cont, t.defer_depth)) {
                    self.emit_defers_down_to(t.1);
                    self.instrs.push(IrInstr::Jump(t.0));
                }
            }
            Stmt::Return(expr_opt, span) => {
                if let Some(e) = expr_opt {
                    let expected_ret = self.ret_sem_ty.clone();
                    let (mut r, ty) = self.lower_expr_expected(e, Some(&expected_ret));
                    r = self.coerce_shape_to_list(r);
                    let ir_ty = self.parent.type_to_ir(&ty, *span);
                    self.emit_defers_down_to(0);
                    self.instrs.push(IrInstr::Return(Some((r, ir_ty))));
                } else {
                    self.emit_defers_down_to(0);
                    self.instrs.push(IrInstr::Return(None));
                }
            }
            Stmt::ExprStmt(e, _) => {
                let _ = self.lower_expr(e);
            }
        }
    }
}
