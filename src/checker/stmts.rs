// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::HashSet;

use crate::ast::*;
use crate::diagnostic::codes;
use crate::span::Span;
use crate::types::Type;

use super::{Binding, Checker, FnCtx, FnSig, ScopeStack};

impl<'a> Checker<'a> {
    pub(super) fn check_fn_body(&mut self, f: &FnDecl, sig: &FnSig, sig_syms: &HashSet<String>) {
        self.check_fn_body_with_self(f, sig, sig_syms, SelfKind::None);
    }

    pub(super) fn check_fn_body_with_self(
        &mut self,
        f: &FnDecl,
        sig: &FnSig,
        sig_syms: &HashSet<String>,
        self_kind: SelfKind,
    ) {
        let mut ctx = FnCtx {
            sig: sig.clone(),
            sig_syms: sig_syms.clone(),
            runtime_syms: HashSet::new(),
            scopes: ScopeStack::new(),
            loop_depth: 0,
        };
        for (idx, ((pname, pty), p_ast)) in sig.params.iter().zip(f.params.iter()).enumerate() {
            self.record_ident(p_ast.name_span, pty, p_ast.name_span);
            ctx.scopes.insert(
                pname.clone(),
                Binding {
                    ty: pty.clone(),
                    mutable: idx == 0 && self_kind == SelfKind::MutValue,
                    def_span: p_ast.name_span,
                },
            );
        }

        self.check_block(&f.body, &mut ctx, false);

        if sig.return_type != Type::Void && !Self::block_definitely_returns(&f.body) {
            self.error(
                codes::E0310_CONTROL_FLOW,
                f.name_span,
                format!(
                    "fungsi '{}' bertipe return '{}' tetapi tidak semua jalur mengembalikan nilai",
                    f.name, sig.return_type
                ),
                Some("tambahkan `return ...` pada semua cabang eksekusi".to_string()),
            );
        }
    }

    pub(super) fn expr_definitely_diverges(expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Match { arms, .. } if !arms.is_empty() => arms.iter().all(|arm| match &arm.body {
                MatchArmBody::Block(b) => Self::block_definitely_diverges(b),
                MatchArmBody::Expr(e) => Self::expr_definitely_diverges(e),
            }),
            ExprKind::Select { arms } if !arms.is_empty() => arms.iter().all(|arm| match &arm.body {
                MatchArmBody::Block(b) => Self::block_definitely_diverges(b),
                MatchArmBody::Expr(e) => Self::expr_definitely_diverges(e),
            }),
            _ => false,
        }
    }

    pub(super) fn block_definitely_diverges(block: &Block) -> bool {
        for stmt in &block.stmts {
            match stmt {
                Stmt::Return(_, _) | Stmt::Break(_) | Stmt::Continue(_) => return true,
                Stmt::If {
                    then_block,
                    else_branch: Some(eb),
                    ..
                } => {
                    let else_div = match eb {
                        ElseBranch::Block(b) => Self::block_definitely_diverges(b),
                        ElseBranch::If(nested) => Self::block_definitely_diverges(&Block {
                            stmts: vec![(**nested).clone()],
                            span: Span::dummy(),
                        }),
                    };
                    if Self::block_definitely_diverges(then_block) && else_div {
                        return true;
                    }
                }
                Stmt::TryCatch {
                    try_block,
                    catch_block,
                    ..
                } if Self::block_definitely_diverges(try_block)
                    && Self::block_definitely_diverges(catch_block) =>
                {
                    return true;
                }
                Stmt::ExprStmt(expr, _) if Self::expr_definitely_diverges(expr) => return true,
                _ => {}
            }
        }
        false
    }

    pub(super) fn block_definitely_returns(block: &Block) -> bool {
        for stmt in &block.stmts {
            match stmt {
                Stmt::Return(_, _) => return true,
                Stmt::If {
                    then_block,
                    else_branch: Some(eb),
                    ..
                } => {
                    let else_returns = match eb {
                        ElseBranch::Block(b) => Self::block_definitely_returns(b),
                        ElseBranch::If(nested) => {
                            Self::block_definitely_returns(&Block {
                                stmts: vec![(**nested).clone()],
                                span: Span::dummy(),
                            })
                        }
                    };
                    if Self::block_definitely_returns(then_block) && else_returns {
                        return true;
                    }
                }
                Stmt::TryCatch {
                    try_block,
                    catch_block,
                    ..
                } if Self::block_definitely_returns(try_block)
                    && Self::block_definitely_returns(catch_block) =>
                {
                    return true;
                }
                Stmt::ExprStmt(Expr { kind: ExprKind::Match { arms, .. }, .. }, _)
                    if !arms.is_empty()
                        && arms.iter().all(|arm| match &arm.body {
                            MatchArmBody::Block(b) => Self::block_definitely_returns(b),
                            MatchArmBody::Expr(_) => false,
                        }) =>
                {
                    return true;
                }
                Stmt::ExprStmt(Expr { kind: ExprKind::Select { arms }, .. }, _)
                    if !arms.is_empty()
                        && arms.iter().all(|arm| match &arm.body {
                            MatchArmBody::Block(b) => Self::block_definitely_returns(b),
                            MatchArmBody::Expr(_) => false,
                        }) =>
                {
                    return true;
                }
                _ => {}
            }
        }
        false
    }

    pub(super) fn check_block(&mut self, block: &Block, ctx: &mut FnCtx, push_scope: bool) {
        if push_scope {
            ctx.scopes.push_scope();
        }
        for stmt in &block.stmts {
            self.check_stmt(stmt, ctx);
        }
        if push_scope {
            ctx.scopes.pop_scope();
        }
    }

    pub(super) fn check_stmt(&mut self, stmt: &Stmt, ctx: &mut FnCtx) {
        match stmt {
            Stmt::Let {
                name,
                name_span,
                mutable,
                ty,
                value,
                span,
            } => {
                let resolved_ann = ty.as_ref().and_then(|ann| {
                    self.resolve_body_type_ann(ann, &ctx.sig_syms, &mut ctx.runtime_syms)
                });
                let val_ty = self.check_expr_raw(value, resolved_ann.as_ref(), ctx);

                let final_ty = match (resolved_ann, val_ty) {
                    (Some(ann_t), Some(Type::UncheckedTensor { rank, source })) => {
                        match &ann_t {
                            Type::Tensor(dims) => {
                                if let Some(expected_rank) = rank {
                                    if dims.len() != expected_rank {
                                        self.shape_error(
                                            codes::E0306_TYPE_MISMATCH,
                                            *span,
                                            format!(
                                                "rank tensor tidak cocok: anotasi {} memiliki rank {}, sedangkan '{}' menghasilkan rank {}",
                                                ann_t,
                                                dims.len(),
                                                source,
                                                expected_rank
                                            ),
                                            None,
                                        );
                                    }
                                }
                                Some(ann_t)
                            }
                            _ => {
                                let rank_desc = rank
                                    .map(|r| format!(" rank {}", r))
                                    .unwrap_or_default();
                                self.error(
                                    codes::E0306_TYPE_MISMATCH,
                                    *span,
                                    format!(
                                        "tipe tidak cocok untuk '{}': mengharapkan {}, ditemukan tensor{} dari '{}'",
                                        name, ann_t, rank_desc, source
                                    ),
                                    None,
                                );
                                None
                            }
                        }
                    }
                    (None, Some(Type::UncheckedTensor { rank, source })) => {
                        let example = match rank {
                            Some(2) | None => format!("let {}: f32[?N, 1536] = ...", name),
                            Some(_) => format!("let {}: f32[1536] = ...", name),
                        };
                        let rank_desc = rank
                            .map(|r| format!(" (rank {})", r))
                            .unwrap_or_default();
                        self.shape_error(
                            codes::E0304_UNANNOTATED_BOUNDARY,
                            *span,
                            format!(
                                "nilai tensor dari '{}'{} butuh anotasi shape eksplisit",
                                source, rank_desc
                            ),
                            Some(format!("tambahkan anotasi shape pada let/var, misalnya: {}", example)),
                        );
                        None
                    }
                    (Some(ann_t), Some(vt)) => {
                        if !self.types_compatible_for_let(&ann_t, &vt) {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                *span,
                                format!(
                                    "tipe tidak cocok pada deklarasi '{}': anotasi {}, ekspresi bertipe {}",
                                    name, ann_t, vt
                                ),
                                None,
                            );
                        }
                        Some(ann_t)
                    }
                    (None, Some(vt)) => {
                        if vt == Type::Void {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                *span,
                                format!("tidak dapat mengikat nilai bertipe 'void' ke '{}'", name),
                                None,
                            );
                            None
                        } else {
                            Some(vt)
                        }
                    }
                    _ => None,
                };

                if let Some(bound_ty) = final_ty {
                    self.record_ident(*name_span, &bound_ty, *name_span);
                    ctx.scopes.insert(
                        name.clone(),
                        Binding {
                            ty: bound_ty,
                            mutable: *mutable,
                            def_span: *name_span,
                        },
                    );
                } else {
                    let _ = name_span;
                }
            }
            Stmt::Assign {
                target,
                value,
                span,
            } => {
                let target_ty = match target {
                    AssignTarget::Var { name, span: vspan } => {
                        if let Some(b) = ctx.lookup(name) {
                            if !b.mutable {
                                self.error(
                                    codes::E0308_IMMUTABILITY,
                                    *vspan,
                                    format!(
                                        "variabel '{}' bersifat immutable (dideklarasikan dengan 'let')",
                                        name
                                    ),
                                    Some(format!("ubah deklarasi menjadi 'var {} = ...' agar bisa di-assign ulang", name)),
                                );
                            }
                            Some(b.ty.clone())
                        } else {
                            self.error(
                                codes::E0307_UNDEFINED_SYMBOL,
                                *vspan,
                                format!("variabel '{}' belum dideklarasikan", name),
                                None,
                            );
                            None
                        }
                    }
                    AssignTarget::Index {
                        object,
                        index,
                        span: ispan,
                    } => {
                        self.check_root_mutable(object, *ispan, ctx);
                        let obj_ty = self.check_expr(object, None, ctx);
                        let expected_idx = match &obj_ty {
                            Some(Type::Map(k, _)) => k.as_ref().clone(),
                            _ => Type::I64,
                        };
                        let idx_ty = self.check_expr(index, Some(&expected_idx), ctx);
                        match (obj_ty, idx_ty) {
                            (Some(Type::List(elem)), Some(it)) => {
                                if it != Type::I64 {
                                    self.error(
                                        codes::E0306_TYPE_MISMATCH,
                                        index.span,
                                        format!("indeks list harus bertipe 'i64', ditemukan {}", it),
                                        None,
                                    );
                                }
                                Some(*elem)
                            }
                            (Some(Type::Bytes), Some(it)) => {
                                if it != Type::I64 {
                                    self.error(
                                        codes::E0306_TYPE_MISMATCH,
                                        index.span,
                                        format!("indeks Bytes harus bertipe 'i64', ditemukan {}", it),
                                        None,
                                    );
                                }
                                Some(Type::I64)
                            }
                            (Some(Type::Map(k, v)), Some(it)) => {
                                if it != *k {
                                    self.error(
                                        codes::E0306_TYPE_MISMATCH,
                                        index.span,
                                        format!("key map harus bertipe '{}', ditemukan {}", k, it),
                                        None,
                                    );
                                }
                                Some(*v)
                            }
                            (Some(other), _) => {
                                self.error(
                                    codes::E0306_TYPE_MISMATCH,
                                    object.span,
                                    format!(
                                        "assignment indeks hanya didukung pada 'list[T]', 'map[K, V]', atau 'Bytes', ditemukan {}",
                                        other
                                    ),
                                    None,
                                );
                                None
                            }
                            (None, _) => None,
                        }
                    }
                    AssignTarget::Field {
                        object,
                        field,
                        field_span,
                        span: fspan,
                    } => {
                        self.check_root_mutable(object, *fspan, ctx);
                        let obj_ty = self.check_expr(object, None, ctx);
                        match obj_ty {
                            Some(Type::Schema(sname)) => {
                                if let Some(def) = self.schemas.get(&sname) {
                                    if let Some(fty) = def.field_map.get(field) {
                                        Some(fty.clone())
                                    } else {
                                        self.error(
                                            codes::E0307_UNDEFINED_SYMBOL,
                                            *field_span,
                                            format!("schema '{}' tidak memiliki field '{}'", sname, field),
                                            None,
                                        );
                                        None
                                    }
                                } else {
                                    None
                                }
                            }
                            Some(other) => {
                                self.error(
                                    codes::E0306_TYPE_MISMATCH,
                                    object.span,
                                    format!("field assignment hanya didukung pada schema, ditemukan {}", other),
                                    None,
                                );
                                None
                            }
                            None => None,
                        }
                    }
                };

                let val_ty = self.check_expr(value, target_ty.as_ref(), ctx);
                if let (Some(tt), Some(vt)) = (target_ty, val_ty) {
                    if tt != vt {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            *span,
                            format!("tipe assignment tidak cocok: target {}, nilai {}", tt, vt),
                            None,
                        );
                    }
                }
            }
            Stmt::If {
                cond,
                then_block,
                else_branch,
                ..
            } => {
                if let Some(ct) = self.check_expr(cond, Some(&Type::Bool), ctx) {
                    if ct != Type::Bool {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            cond.span,
                            format!("kondisi 'if' harus bertipe 'bool', ditemukan {}", ct),
                            None,
                        );
                    }
                }
                self.check_block(then_block, ctx, true);
                if let Some(eb) = else_branch {
                    match eb {
                        ElseBranch::Block(b) => self.check_block(b, ctx, true),
                        ElseBranch::If(nested) => self.check_stmt(nested, ctx),
                    }
                }
            }
            Stmt::ForIn {
                var,
                var_span,
                iter,
                body,
                ..
            } => {
                let elem_ty = match self.check_expr(iter, None, ctx) {
                    Some(Type::List(inner)) => Some(*inner),
                    Some(other) => {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            iter.span,
                            format!("'for .. in' mengharapkan 'list[T]', ditemukan {}", other),
                            None,
                        );
                        None
                    }
                    None => None,
                };
                ctx.scopes.push_scope();
                if let Some(et) = elem_ty {
                    self.record_ident(*var_span, &et, *var_span);
                    ctx.scopes.insert(
                        var.clone(),
                        Binding {
                            ty: et,
                            mutable: false,
                            def_span: *var_span,
                        },
                    );
                }
                ctx.loop_depth += 1;
                self.check_block(body, ctx, false);
                ctx.loop_depth -= 1;
                ctx.scopes.pop_scope();
            }
            Stmt::ForRange {
                var,
                var_span,
                start,
                end,
                body,
                ..
            } => {
                if let Some(st) = self.check_expr(start, Some(&Type::I64), ctx) {
                    if st != Type::I64 {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            start.span,
                            format!("batas awal range harus bertipe 'i64', ditemukan {}", st),
                            None,
                        );
                    }
                }
                if let Some(et) = self.check_expr(end, Some(&Type::I64), ctx) {
                    if et != Type::I64 {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            end.span,
                            format!("batas akhir range harus bertipe 'i64', ditemukan {}", et),
                            None,
                        );
                    }
                }
                ctx.scopes.push_scope();
                self.record_ident(*var_span, &Type::I64, *var_span);
                ctx.scopes.insert(
                    var.clone(),
                    Binding {
                        ty: Type::I64,
                        mutable: false,
                        def_span: *var_span,
                    },
                );
                ctx.loop_depth += 1;
                self.check_block(body, ctx, false);
                ctx.loop_depth -= 1;
                ctx.scopes.pop_scope();
            }
            Stmt::While { cond, body, .. } => {
                if let Some(ct) = self.check_expr(cond, Some(&Type::Bool), ctx) {
                    if ct != Type::Bool {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            cond.span,
                            format!("kondisi 'while' harus bertipe 'bool', ditemukan {}", ct),
                            None,
                        );
                    }
                }
                ctx.loop_depth += 1;
                self.check_block(body, ctx, true);
                ctx.loop_depth -= 1;
            }
            Stmt::Return(expr_opt, span) => {
                if self.in_defer {
                    self.error(
                        codes::E0310_CONTROL_FLOW,
                        *span,
                        "'return' tidak boleh digunakan di dalam 'defer'",
                        None,
                    );
                }
                match (&ctx.sig.return_type.clone(), expr_opt) {
                (Type::Void, Some(e)) => {
                    self.check_expr(e, None, ctx);
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        *span,
                        format!(
                            "fungsi '{}' bertipe return void, tidak boleh mengembalikan nilai",
                            ctx.sig.name
                        ),
                        None,
                    );
                }
                (Type::Void, None) => {}
                (expected, None) => {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        *span,
                        format!(
                            "fungsi '{}' harus mengembalikan nilai bertipe {}",
                            ctx.sig.name, expected
                        ),
                        None,
                    );
                }
                (expected, Some(e)) => {
                    let expected_c = expected.clone();
                    if let Some(actual) = self.check_expr(e, Some(&expected_c), ctx) {
                        if actual != expected_c {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                e.span,
                                format!(
                                    "return type tidak cocok pada '{}': mengharapkan {}, ditemukan {}",
                                    ctx.sig.name, expected_c, actual
                                ),
                                None,
                            );
                        }
                    }
                }
            }
            }
            Stmt::Break(span) => {
                if self.in_defer {
                    self.error(
                        codes::E0310_CONTROL_FLOW,
                        *span,
                        "'break' tidak boleh digunakan di dalam 'defer'",
                        None,
                    );
                } else if ctx.loop_depth == 0 {
                    self.error(
                        codes::E0310_CONTROL_FLOW,
                        *span,
                        "'break' hanya boleh dipakai di dalam loop 'for'",
                        None,
                    );
                }
            }
            Stmt::Continue(span) => {
                if self.in_defer {
                    self.error(
                        codes::E0310_CONTROL_FLOW,
                        *span,
                        "'continue' tidak boleh digunakan di dalam 'defer'",
                        None,
                    );
                } else if ctx.loop_depth == 0 {
                    self.error(
                        codes::E0310_CONTROL_FLOW,
                        *span,
                        "'continue' hanya boleh dipakai di dalam loop 'for'",
                        None,
                    );
                }
            }
            Stmt::TryCatch {
                try_block,
                catch_var,
                catch_var_span,
                catch_block,
                ..
            } => {
                self.check_block(try_block, ctx, true);
                ctx.scopes.push_scope();
                self.record_ident(*catch_var_span, &Type::Error, *catch_var_span);
                ctx.scopes.insert(
                    catch_var.clone(),
                    Binding {
                        ty: Type::Error,
                        mutable: false,
                        def_span: *catch_var_span,
                    },
                );
                self.check_block(catch_block, ctx, false);
                ctx.scopes.pop_scope();
            }
            Stmt::Defer { body, .. } => {
                let prev = self.in_defer;
                self.in_defer = true;
                self.check_block(body, ctx, true);
                self.in_defer = prev;
            }
            Stmt::ExprStmt(expr, _) => {
                self.check_expr(expr, None, ctx);
            }
        }
    }

    pub(super) fn types_compatible_for_let(&self, ann: &Type, val: &Type) -> bool {
        if ann == val {
            return true;
        }
        // Allow literal tensor assigned to runtime-annotated tensor of matching rank and matching known dims
        match (ann, val) {
            (Type::Tensor(a_dims), Type::Tensor(v_dims)) if a_dims.len() == v_dims.len() => {
                a_dims
                    .iter()
                    .zip(v_dims.iter())
                    .all(|(ad, vd)| ad == vd || ad.has_runtime())
            }
            (Type::Map(ak, av), Type::Map(vk, vv)) => {
                ak == vk && self.types_compatible_for_let(av, vv)
            }
            (Type::Option(a_in), Type::Option(v_in)) => self.types_compatible_for_let(a_in, v_in),
            (Type::Result(ao, ae), Type::Result(vo, ve)) => {
                self.types_compatible_for_let(ao, vo) && self.types_compatible_for_let(ae, ve)
            }
            _ => false,
        }
    }

    pub(super) fn check_root_mutable(&mut self, expr: &Expr, span: Span, ctx: &FnCtx) {
        let mut cur = expr;
        loop {
            match &cur.kind {
                ExprKind::Ident(name) => {
                    if let Some(b) = ctx.lookup(name) {
                        if !b.mutable {
                            self.error(
                                codes::E0308_IMMUTABILITY,
                                span,
                                format!(
                                    "tidak dapat memodifikasi '{}' karena dideklarasikan immutable ('let')",
                                    name
                                ),
                                Some(format!("ubah deklarasi '{}' menjadi 'var'", name)),
                            );
                        }
                    }
                    return;
                }
                ExprKind::Index { object, .. } | ExprKind::Field { object, .. } => {
                    cur = object;
                }
                _ => {
                    self.error(
                        codes::E0308_IMMUTABILITY,
                        span,
                        "mutasi hanya dapat dilakukan pada variabel 'var'",
                        None,
                    );
                    return;
                }
            }
        }
    }

}
