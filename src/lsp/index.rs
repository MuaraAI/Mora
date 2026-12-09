// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::HashMap;

use crate::ast::{
    AssignTarget, Block, DimAnn, ElseBranch, Expr, ExprKind, Item, LambdaBody, MatchArmBody,
    MatchPattern, Program, SelectSource, SelfKind, Stmt, TypeAnn,
};
use crate::span::Span;

use super::docs::is_builtin_namespace;
use super::semantic_tokens::{MOD_READONLY, MOD_STATIC, ST_NUMBER, ST_TYPE_PARAM};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TopSymbolKind {
    Fn,
    Schema,
    Enum,
}

#[derive(Debug, Clone)]
pub(super) enum RenameTarget {
    Local {
        uri: String,
        name: String,
        def_span: Span,
        occurrences: Vec<Span>,
    },
    TopLevel {
        name: String,
        kind: TopSymbolKind,
    },
}

#[derive(Debug, Clone, Copy)]
pub(super) struct LocalBindingInfo {
    pub(super) def_span: Span,
    pub(super) is_param: bool,
    pub(super) mutable: bool,
}

#[derive(Debug, Default)]
pub(super) struct DocAstIndex {
    pub(super) top_decls: Vec<(String, TopSymbolKind, Span)>,
    pub(super) local_defs: Vec<(Span, String, LocalBindingInfo)>,
    pub(super) local_refs: Vec<(Span, String, LocalBindingInfo)>,
    pub(super) unshadowed_idents: Vec<(String, Span)>,
    pub(super) named_type_refs: Vec<(String, Span)>,
    pub(super) field_refs: Vec<(Span, bool)>,
    pub(super) dim_anns: Vec<(Span, u32, u32)>,
}

fn collect_dim_ann_info(d: &DimAnn, out: &mut DocAstIndex) {
    match d {
        DimAnn::Lit(_, sp) => out.dim_anns.push((*sp, ST_NUMBER, MOD_STATIC)),
        DimAnn::Sym(_, sp) => out.dim_anns.push((*sp, ST_TYPE_PARAM, MOD_STATIC)),
        DimAnn::Runtime(_, sp) => {
            out.dim_anns
                .push((*sp, ST_TYPE_PARAM, MOD_READONLY | MOD_STATIC));
        }
        DimAnn::BinOp { lhs, rhs, .. } => {
            collect_dim_ann_info(lhs, out);
            collect_dim_ann_info(rhs, out);
        }
    }
}

fn collect_type_ann_info(ty: &TypeAnn, out: &mut DocAstIndex) {
    match ty {
        TypeAnn::List(inner, _)
        | TypeAnn::Task(inner, _)
        | TypeAnn::Chan(inner, _)
        | TypeAnn::Mutex(inner, _)
        | TypeAnn::RwLock(inner, _)
        | TypeAnn::Calibrated(inner, _)
        | TypeAnn::Option(inner, _) => {
            collect_type_ann_info(inner, out)
        }
        TypeAnn::Map(k, v, _) | TypeAnn::Result(k, v, _) => {
            collect_type_ann_info(k, out);
            collect_type_ann_info(v, out);
        }
        TypeAnn::Generic(name, args, sp) => {
            out.named_type_refs.push((name.clone(), *sp));
            for a in args {
                collect_type_ann_info(a, out);
            }
        }
        TypeAnn::Named(name, sp) => out.named_type_refs.push((name.clone(), *sp)),
        TypeAnn::Tensor(dims, _) => {
            for d in dims {
                collect_dim_ann_info(d, out);
            }
        }
        _ => {}
    }
}

fn lookup_local(scopes: &[HashMap<String, LocalBindingInfo>], name: &str) -> Option<LocalBindingInfo> {
    for scope in scopes.iter().rev() {
        if let Some(&info) = scope.get(name) {
            return Some(info);
        }
    }
    None
}

fn walk_expr_for_index(
    expr: &Expr,
    scopes: &mut Vec<HashMap<String, LocalBindingInfo>>,
    out: &mut DocAstIndex,
) {
    match &expr.kind {
        ExprKind::IntLit(_)
        | ExprKind::FloatLit(_)
        | ExprKind::BoolLit(_)
        | ExprKind::StrLit(_) => {}
        ExprKind::Ident(name) => {
            if let Some(info) = lookup_local(scopes, name) {
                out.local_refs.push((expr.span, name.clone(), info));
            } else {
                out.unshadowed_idents.push((name.clone(), expr.span));
            }
        }
        ExprKind::ListLit(items) => {
            for it in items {
                walk_expr_for_index(it, scopes, out);
            }
        }
        ExprKind::MapLit(entries) => {
            for (k, v) in entries {
                walk_expr_for_index(k, scopes, out);
                walk_expr_for_index(v, scopes, out);
            }
        }
        ExprKind::StructLit {
            name,
            name_span,
            fields,
            ..
        } => {
            out.named_type_refs.push((name.clone(), *name_span));
            for (_, fspan, fexpr) in fields {
                out.field_refs.push((*fspan, false));
                walk_expr_for_index(fexpr, scopes, out);
            }
        }
        ExprKind::TypeArg(ty) => collect_type_ann_info(ty, out),
        ExprKind::Unary { expr: inner, .. }
        | ExprKind::Spawn(inner)
        | ExprKind::TryOp(inner) => {
            walk_expr_for_index(inner, scopes, out);
        }
        ExprKind::Binary { left, right, .. } => {
            walk_expr_for_index(left, scopes, out);
            walk_expr_for_index(right, scopes, out);
        }
        ExprKind::Call { callee, args, .. } => {
            walk_expr_for_index(callee, scopes, out);
            for a in args {
                walk_expr_for_index(a, scopes, out);
            }
        }
        ExprKind::Field {
            object,
            field_span,
            ..
        } => {
            let is_ns_call = matches!(&object.kind, ExprKind::Ident(ns) if is_builtin_namespace(ns))
                && lookup_local(scopes, match &object.kind {
                    ExprKind::Ident(ns) => ns,
                    _ => "",
                })
                .is_none();
            out.field_refs.push((*field_span, is_ns_call));
            walk_expr_for_index(object, scopes, out);
        }
        ExprKind::Index { object, index } => {
            walk_expr_for_index(object, scopes, out);
            walk_expr_for_index(index, scopes, out);
        }
        ExprKind::EnumCtor {
            enum_name,
            enum_span,
            args,
            ..
        } => {
            if enum_name != "Option" && enum_name != "Result" && enum_name != "Self" {
                out.named_type_refs.push((enum_name.clone(), *enum_span));
            }
            for a in args {
                walk_expr_for_index(a, scopes, out);
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            walk_expr_for_index(scrutinee, scopes, out);
            for arm in arms {
                scopes.push(HashMap::new());
                if let MatchPattern::Variant {
                    enum_name,
                    bindings,
                    ..
                } = &arm.pattern
                {
                    if let Some((en, en_sp)) = enum_name {
                        if en != "Option" && en != "Result" {
                            out.named_type_refs.push((en.clone(), *en_sp));
                        }
                    }
                    for (bname, bsp) in bindings {
                        if bname != "_" {
                            let info = LocalBindingInfo {
                                def_span: *bsp,
                                is_param: false,
                                mutable: false,
                            };
                            out.local_defs.push((*bsp, bname.clone(), info));
                            if let Some(cur) = scopes.last_mut() {
                                cur.insert(bname.clone(), info);
                            }
                        }
                    }
                }
                match &arm.body {
                    MatchArmBody::Expr(e) => walk_expr_for_index(e, scopes, out),
                    MatchArmBody::Block(b) => walk_block_for_index(b, scopes, out),
                }
                scopes.pop();
            }
        }
        ExprKind::Select { arms } => {
            for arm in arms {
                match &arm.source {
                    SelectSource::ChanRecv(e)
                    | SelectSource::ReadLine(e)
                    | SelectSource::ChildStderr(e)
                    | SelectSource::UnixAccept(e)
                    | SelectSource::Timeout(e) => walk_expr_for_index(e, scopes, out),
                    SelectSource::Default(_) => {}
                }
                scopes.push(HashMap::new());
                if let Some((bname, bsp)) = &arm.binding {
                    if bname != "_" {
                        let info = LocalBindingInfo {
                            def_span: *bsp,
                            is_param: false,
                            mutable: false,
                        };
                        out.local_defs.push((*bsp, bname.clone(), info));
                        if let Some(cur) = scopes.last_mut() {
                            cur.insert(bname.clone(), info);
                        }
                    }
                }
                match &arm.body {
                    MatchArmBody::Expr(e) => walk_expr_for_index(e, scopes, out),
                    MatchArmBody::Block(b) => walk_block_for_index(b, scopes, out),
                }
                scopes.pop();
            }
        }
        ExprKind::Lambda { body, .. } => match body {
            LambdaBody::Expr(e) => walk_expr_for_index(e, scopes, out),
            LambdaBody::Block(b) => walk_block_for_index(b, scopes, out),
        },
    }
}

fn walk_block_for_index(
    block: &Block,
    scopes: &mut Vec<HashMap<String, LocalBindingInfo>>,
    out: &mut DocAstIndex,
) {
    scopes.push(HashMap::new());
    for stmt in &block.stmts {
        match stmt {
            Stmt::Let {
                name,
                name_span,
                mutable,
                ty,
                value,
                ..
            } => {
                if let Some(t) = ty {
                    collect_type_ann_info(t, out);
                }
                walk_expr_for_index(value, scopes, out);
                let info = LocalBindingInfo {
                    def_span: *name_span,
                    is_param: false,
                    mutable: *mutable,
                };
                out.local_defs.push((*name_span, name.clone(), info));
                if let Some(cur) = scopes.last_mut() {
                    cur.insert(name.clone(), info);
                }
            }
            Stmt::Assign { target, value, .. } => {
                match target {
                    AssignTarget::Var { name, span } => {
                        if let Some(info) = lookup_local(scopes, name) {
                            out.local_refs.push((*span, name.clone(), info));
                        } else {
                            out.unshadowed_idents.push((name.clone(), *span));
                        }
                    }
                    AssignTarget::Index { object, index, .. } => {
                        walk_expr_for_index(object, scopes, out);
                        walk_expr_for_index(index, scopes, out);
                    }
                    AssignTarget::Field {
                        object, field_span, ..
                    } => {
                        out.field_refs.push((*field_span, false));
                        walk_expr_for_index(object, scopes, out);
                    }
                }
                walk_expr_for_index(value, scopes, out);
            }
            Stmt::If {
                cond,
                then_block,
                else_branch,
                ..
            } => {
                walk_expr_for_index(cond, scopes, out);
                walk_block_for_index(then_block, scopes, out);
                if let Some(eb) = else_branch {
                    match eb {
                        ElseBranch::Block(b) => walk_block_for_index(b, scopes, out),
                        ElseBranch::If(nested) => {
                            let temp = Block {
                                stmts: vec![(**nested).clone()],
                                span: nested_span(nested),
                            };
                            walk_block_for_index(&temp, scopes, out);
                        }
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
                walk_expr_for_index(iter, scopes, out);
                scopes.push(HashMap::new());
                let info = LocalBindingInfo {
                    def_span: *var_span,
                    is_param: false,
                    mutable: false,
                };
                out.local_defs.push((*var_span, var.clone(), info));
                if let Some(scope) = scopes.last_mut() {
                    scope.insert(var.clone(), info);
                }
                walk_block_for_index(body, scopes, out);
                scopes.pop();
            }
            Stmt::ForRange {
                var,
                var_span,
                start,
                end,
                body,
                ..
            } => {
                walk_expr_for_index(start, scopes, out);
                walk_expr_for_index(end, scopes, out);
                scopes.push(HashMap::new());
                let info = LocalBindingInfo {
                    def_span: *var_span,
                    is_param: false,
                    mutable: false,
                };
                out.local_defs.push((*var_span, var.clone(), info));
                if let Some(scope) = scopes.last_mut() {
                    scope.insert(var.clone(), info);
                }
                walk_block_for_index(body, scopes, out);
                scopes.pop();
            }
            Stmt::While { cond, body, .. } => {
                walk_expr_for_index(cond, scopes, out);
                walk_block_for_index(body, scopes, out);
            }
            Stmt::Return(Some(e), _) | Stmt::ExprStmt(e, _) => {
                walk_expr_for_index(e, scopes, out);
            }
            Stmt::Return(None, _) | Stmt::Break(_) | Stmt::Continue(_) => {}
            Stmt::TryCatch {
                try_block,
                catch_var,
                catch_var_span,
                catch_block,
                ..
            } => {
                walk_block_for_index(try_block, scopes, out);
                scopes.push(HashMap::new());
                let info = LocalBindingInfo {
                    def_span: *catch_var_span,
                    is_param: false,
                    mutable: false,
                };
                out.local_defs
                    .push((*catch_var_span, catch_var.clone(), info));
                if let Some(scope) = scopes.last_mut() {
                    scope.insert(catch_var.clone(), info);
                }
                walk_block_for_index(catch_block, scopes, out);
                scopes.pop();
            }
            Stmt::Defer { body, .. } => {
                walk_block_for_index(body, scopes, out);
            }
        }
    }
    scopes.pop();
}

fn nested_span(stmt: &Stmt) -> Span {
    match stmt {
        Stmt::If { span, .. }
        | Stmt::Let { span, .. }
        | Stmt::Assign { span, .. }
        | Stmt::ForIn { span, .. }
        | Stmt::ForRange { span, .. }
        | Stmt::While { span, .. }
        | Stmt::Return(_, span)
        | Stmt::Break(span)
        | Stmt::Continue(span)
        | Stmt::TryCatch { span, .. }
        | Stmt::Defer { span, .. }
        | Stmt::ExprStmt(_, span) => *span,
    }
}

pub(super) fn index_program(prog: &Program) -> DocAstIndex {
    let mut out = DocAstIndex::default();
    for item in &prog.items {
        match item {
            Item::Import(_) => {}
            Item::Schema(s) => {
                out.top_decls
                    .push((s.name.clone(), TopSymbolKind::Schema, s.name_span));
                for fld in &s.fields {
                    out.field_refs.push((fld.name_span, false));
                    collect_type_ann_info(&fld.ty, &mut out);
                }
            }
            Item::Enum(e) => {
                out.top_decls
                    .push((e.name.clone(), TopSymbolKind::Enum, e.name_span));
                for var in &e.variants {
                    out.field_refs.push((var.name_span, false));
                    for ft in &var.fields {
                        collect_type_ann_info(ft, &mut out);
                    }
                }
            }
            Item::Trait(tr) => {
                out.top_decls
                    .push((tr.name.clone(), TopSymbolKind::Schema, tr.name_span));
            }
            Item::Impl(imp) => {
                out.named_type_refs.push((imp.target.clone(), imp.target_span));
                for m in &imp.methods {
                    let f = &m.func;
                    let mut scopes = vec![HashMap::new()];
                    for (idx, p) in f.params.iter().enumerate() {
                        let info = LocalBindingInfo {
                            def_span: p.name_span,
                            is_param: true,
                            mutable: idx == 0 && m.self_kind == SelfKind::MutValue,
                        };
                        out.local_defs.push((p.name_span, p.name.clone(), info));
                        scopes[0].insert(p.name.clone(), info);
                        if !(idx == 0 && m.self_kind != SelfKind::None) {
                            collect_type_ann_info(&p.ty, &mut out);
                        }
                    }
                    if let Some(rt) = &f.return_type {
                        collect_type_ann_info(rt, &mut out);
                    }
                    walk_block_for_index(&f.body, &mut scopes, &mut out);
                }
            }
            Item::ExternFn(ef) => {
                out.top_decls
                    .push((ef.name.clone(), TopSymbolKind::Fn, ef.name_span));
                for p in &ef.params {
                    let info = LocalBindingInfo {
                        def_span: p.name_span,
                        is_param: true,
                        mutable: false,
                    };
                    out.local_defs.push((p.name_span, p.name.clone(), info));
                    collect_type_ann_info(&p.ty, &mut out);
                }
                if let Some(rt) = &ef.return_type {
                    collect_type_ann_info(rt, &mut out);
                }
            }
            Item::Fn(f) => {
                out.top_decls
                    .push((f.name.clone(), TopSymbolKind::Fn, f.name_span));
                let mut scopes = vec![HashMap::new()];
                for p in &f.params {
                    let info = LocalBindingInfo {
                        def_span: p.name_span,
                        is_param: true,
                        mutable: false,
                    };
                    out.local_defs.push((p.name_span, p.name.clone(), info));
                    scopes[0].insert(p.name.clone(), info);
                    collect_type_ann_info(&p.ty, &mut out);
                }
                if let Some(rt) = &f.return_type {
                    collect_type_ann_info(rt, &mut out);
                }
                walk_block_for_index(&f.body, &mut scopes, &mut out);
            }
            Item::Test(t) => {
                let mut scopes = vec![HashMap::new()];
                walk_block_for_index(&t.body, &mut scopes, &mut out);
            }
        }
    }
    out
}

