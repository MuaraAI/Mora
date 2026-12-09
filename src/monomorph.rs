// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{HashMap, HashSet, VecDeque};

use crate::ast::*;
use crate::diagnostic::{codes, Diagnostic};
use crate::span::{SourceFile, Span};

const MAX_MONOMORPH_INSTANTIATIONS: usize = 512;

#[derive(Debug, Clone)]
pub struct TraitBoundCheck {
    pub concrete_ty: TypeAnn,
    pub trait_name: String,
    pub span: Span,
}

pub fn monomorphize_program(
    source: &SourceFile,
    program: Program,
) -> Result<(Program, Vec<TraitBoundCheck>), Vec<Diagnostic>> {
    let mut mono = Monomorphizer::new(source);
    mono.run(program);
    if mono.errors.is_empty() {
        Ok((
            Program {
                items: mono.output_items,
            },
            mono.bound_checks,
        ))
    } else {
        Err(mono.errors)
    }
}

struct PendingSchema {
    name: String,
    args: Vec<TypeAnn>,
    span: Span,
}

struct PendingFn {
    name: String,
    args: Vec<TypeAnn>,
    span: Span,
}

struct Monomorphizer<'a> {
    source: &'a SourceFile,
    generic_schemas: HashMap<String, SchemaDecl>,
    generic_fns: HashMap<String, FnDecl>,
    generic_impls: Vec<ImplDecl>,
    pending_schemas: VecDeque<PendingSchema>,
    pending_fns: VecDeque<PendingFn>,
    instantiated_schemas: HashSet<String>,
    instantiated_fns: HashSet<String>,
    known_trait_impls: HashSet<(String, String)>,
    total_instantiations: usize,
    output_items: Vec<Item>,
    bound_checks: Vec<TraitBoundCheck>,
    errors: Vec<Diagnostic>,
}

impl<'a> Monomorphizer<'a> {
    fn new(source: &'a SourceFile) -> Self {
        Self {
            source,
            generic_schemas: HashMap::new(),
            generic_fns: HashMap::new(),
            generic_impls: Vec::new(),
            pending_schemas: VecDeque::new(),
            pending_fns: VecDeque::new(),
            instantiated_schemas: HashSet::new(),
            instantiated_fns: HashSet::new(),
            known_trait_impls: HashSet::new(),
            total_instantiations: 0,
            output_items: Vec::new(),
            bound_checks: Vec::new(),
            errors: Vec::new(),
        }
    }

    fn error(&mut self, code: &str, span: Span, msg: impl Into<String>, help: Option<String>) {
        self.errors.push(Diagnostic::from_source(
            code,
            "type",
            msg,
            self.source,
            span,
            help,
        ));
    }

    fn run(&mut self, program: Program) {
        let mut concrete_items = Vec::new();
        for item in program.items {
            match item {
                Item::Schema(s) if !s.type_params.is_empty() => {
                    self.generic_schemas.insert(s.name.clone(), s);
                }
                Item::Fn(f) if !f.type_params.is_empty() => {
                    self.generic_fns.insert(f.name.clone(), f);
                }
                Item::Impl(imp) if !imp.type_params.is_empty() => {
                    self.generic_impls.push(imp);
                }
                Item::Impl(imp) => {
                    if let Some(ref tr) = imp.trait_name {
                        self.known_trait_impls.insert((imp.target.clone(), tr.clone()));
                    }
                    concrete_items.push(Item::Impl(imp));
                }
                other => concrete_items.push(other),
            }
        }

        let empty_subst = HashMap::new();
        for item in concrete_items {
            let rewritten = self.rewrite_item(item, &empty_subst);
            self.output_items.push(rewritten);
        }

        while !self.pending_schemas.is_empty() || !self.pending_fns.is_empty() {
            if self.total_instantiations >= MAX_MONOMORPH_INSTANTIATIONS {
                let sp = self
                    .pending_schemas
                    .front()
                    .map(|p| p.span)
                    .or_else(|| self.pending_fns.front().map(|p| p.span))
                    .unwrap_or_else(|| Span::new(0, 0, 1, 1));
                self.error(
                    codes::E0306_TYPE_MISMATCH,
                    sp,
                    "batas maksimum instansiasi generik terlampaui (kemungkinan rekursi tipe tak terbatas)",
                    None,
                );
                break;
            }

            if let Some(req) = self.pending_schemas.pop_front() {
                self.instantiate_schema(req);
            } else if let Some(req) = self.pending_fns.pop_front() {
                self.instantiate_fn(req);
            }
        }
    }

    fn instantiate_schema(&mut self, req: PendingSchema) {
        let mangled = mangle_generic(&req.name, &req.args);
        if !self.instantiated_schemas.insert(mangled.clone()) {
            return;
        }
        let Some(decl) = self.generic_schemas.get(&req.name).cloned() else {
            self.error(
                codes::E0307_UNDEFINED_SYMBOL,
                req.span,
                format!("schema generik '{}' tidak ditemukan", req.name),
                None,
            );
            return;
        };
        if req.args.len() != decl.type_params.len() {
            self.error(
                codes::E0306_TYPE_MISMATCH,
                req.span,
                format!(
                    "schema generik '{}' mengharapkan {} argumen tipe, diberikan {}",
                    req.name,
                    decl.type_params.len(),
                    req.args.len()
                ),
                None,
            );
            return;
        }

        self.total_instantiations += 1;
        let mut subst = HashMap::new();
        for (tp, arg) in decl.type_params.iter().zip(req.args.iter()) {
            for (bound_name, _) in &tp.bounds {
                self.bound_checks.push(TraitBoundCheck {
                    concrete_ty: arg.clone(),
                    trait_name: bound_name.clone(),
                    span: req.span,
                });
            }
            subst.insert(tp.name.clone(), arg.clone());
        }

        let concrete_fields = decl
            .fields
            .into_iter()
            .map(|f| SchemaField {
                name: f.name,
                name_span: f.name_span,
                ty: self.rewrite_type_ann(f.ty, &subst),
                span: f.span,
            })
            .collect();

        self.output_items.push(Item::Schema(SchemaDecl {
            name: mangled.clone(),
            name_span: decl.name_span,
            type_params: Vec::new(),
            fields: concrete_fields,
            span: decl.span,
        }));

        let matching_impls: Vec<ImplDecl> = self
            .generic_impls
            .iter()
            .filter(|imp| {
                imp.target == req.name
                    && (imp.target_type_args.is_empty()
                        || imp.target_type_args.len() == req.args.len())
            })
            .cloned()
            .collect();

        for imp in matching_impls {
            let mut imp_subst = HashMap::new();
            let mut bounds_satisfied = true;
            if imp.target_type_args.is_empty() {
                if imp.type_params.len() != req.args.len() {
                    continue;
                }
                for (tp, arg) in imp.type_params.iter().zip(req.args.iter()) {
                    let key = mangle_type_ann(arg);
                    for (bound_name, _) in &tp.bounds {
                        if !self.known_trait_impls.contains(&(key.clone(), bound_name.clone())) {
                            bounds_satisfied = false;
                            break;
                        }
                    }
                    if !bounds_satisfied {
                        break;
                    }
                    imp_subst.insert(tp.name.clone(), arg.clone());
                }
            } else {
                let mut bound_by_name: HashMap<String, TypeAnn> = HashMap::new();
                for (pat, concrete) in imp.target_type_args.iter().zip(req.args.iter()) {
                    if let TypeAnn::Named(tp_name, _) = pat {
                        bound_by_name.insert(tp_name.clone(), concrete.clone());
                    }
                }
                let mut all_bound = true;
                for tp in &imp.type_params {
                    if let Some(arg) = bound_by_name.get(&tp.name) {
                        let key = mangle_type_ann(arg);
                        for (bound_name, _) in &tp.bounds {
                            if !self.known_trait_impls.contains(&(key.clone(), bound_name.clone())) {
                                bounds_satisfied = false;
                                break;
                            }
                        }
                        if !bounds_satisfied {
                            break;
                        }
                        imp_subst.insert(tp.name.clone(), arg.clone());
                    } else {
                        all_bound = false;
                        break;
                    }
                }
                if !all_bound {
                    continue;
                }
            }
            if !bounds_satisfied {
                continue;
            }
            if let Some(ref tr) = imp.trait_name {
                self.known_trait_impls.insert((mangled.clone(), tr.clone()));
            }

            let methods = imp
                .methods
                .into_iter()
                .map(|m| ImplMethod {
                    self_kind: m.self_kind,
                    func: self.rewrite_fn_decl(m.func, &imp_subst),
                })
                .collect();

            self.output_items.push(Item::Impl(ImplDecl {
                trait_name: imp.trait_name,
                trait_span: imp.trait_span,
                type_params: Vec::new(),
                target: mangled.clone(),
                target_span: imp.target_span,
                target_type_args: Vec::new(),
                methods,
                span: imp.span,
            }));
        }
    }

    fn instantiate_fn(&mut self, req: PendingFn) {
        let mangled = mangle_generic(&req.name, &req.args);
        if !self.instantiated_fns.insert(mangled.clone()) {
            return;
        }
        let Some(decl) = self.generic_fns.get(&req.name).cloned() else {
            self.error(
                codes::E0307_UNDEFINED_SYMBOL,
                req.span,
                format!("fungsi generik '{}' tidak ditemukan", req.name),
                None,
            );
            return;
        };
        if req.args.len() != decl.type_params.len() {
            self.error(
                codes::E0306_TYPE_MISMATCH,
                req.span,
                format!(
                    "fungsi generik '{}' mengharapkan {} argumen tipe, diberikan {}",
                    req.name,
                    decl.type_params.len(),
                    req.args.len()
                ),
                None,
            );
            return;
        }

        self.total_instantiations += 1;
        let mut subst = HashMap::new();
        for (tp, arg) in decl.type_params.iter().zip(req.args.iter()) {
            for (bound_name, _) in &tp.bounds {
                self.bound_checks.push(TraitBoundCheck {
                    concrete_ty: arg.clone(),
                    trait_name: bound_name.clone(),
                    span: req.span,
                });
            }
            subst.insert(tp.name.clone(), arg.clone());
        }

        let mut rewritten = self.rewrite_fn_decl(decl, &subst);
        rewritten.name = mangled;
        rewritten.type_params = Vec::new();
        self.output_items.push(Item::Fn(rewritten));
    }

    fn rewrite_item(&mut self, item: Item, subst: &HashMap<String, TypeAnn>) -> Item {
        match item {
            Item::Schema(s) => Item::Schema(SchemaDecl {
                name: s.name,
                name_span: s.name_span,
                type_params: Vec::new(),
                fields: s
                    .fields
                    .into_iter()
                    .map(|f| SchemaField {
                        name: f.name,
                        name_span: f.name_span,
                        ty: self.rewrite_type_ann(f.ty, subst),
                        span: f.span,
                    })
                    .collect(),
                span: s.span,
            }),
            Item::Enum(e) => Item::Enum(EnumDecl {
                name: e.name,
                name_span: e.name_span,
                variants: e
                    .variants
                    .into_iter()
                    .map(|v| EnumVariant {
                        name: v.name,
                        name_span: v.name_span,
                        fields: v
                            .fields
                            .into_iter()
                            .map(|t| self.rewrite_type_ann(t, subst))
                            .collect(),
                        span: v.span,
                    })
                    .collect(),
                span: e.span,
            }),
            Item::Impl(imp) => Item::Impl(ImplDecl {
                trait_name: imp.trait_name,
                trait_span: imp.trait_span,
                type_params: Vec::new(),
                target: imp.target,
                target_span: imp.target_span,
                target_type_args: Vec::new(),
                methods: imp
                    .methods
                    .into_iter()
                    .map(|m| ImplMethod {
                        self_kind: m.self_kind,
                        func: self.rewrite_fn_decl(m.func, subst),
                    })
                    .collect(),
                span: imp.span,
            }),
            Item::Fn(f) => Item::Fn(self.rewrite_fn_decl(f, subst)),
            Item::Test(t) => Item::Test(TestDecl {
                name: t.name,
                name_span: t.name_span,
                body: self.rewrite_block(t.body, subst),
                span: t.span,
            }),
            other => other,
        }
    }

    fn rewrite_fn_decl(&mut self, f: FnDecl, subst: &HashMap<String, TypeAnn>) -> FnDecl {
        FnDecl {
            name: f.name,
            name_span: f.name_span,
            type_params: f.type_params,
            params: f
                .params
                .into_iter()
                .map(|p| Param {
                    name: p.name,
                    name_span: p.name_span,
                    ty: self.rewrite_type_ann(p.ty, subst),
                    span: p.span,
                })
                .collect(),
            return_type: f.return_type.map(|rt| self.rewrite_type_ann(rt, subst)),
            body: self.rewrite_block(f.body, subst),
            span: f.span,
        }
    }

    fn rewrite_type_ann(&mut self, ty: TypeAnn, subst: &HashMap<String, TypeAnn>) -> TypeAnn {
        match ty {
            TypeAnn::Named(name, sp) => {
                if let Some(rep) = subst.get(&name) {
                    rep.clone()
                } else {
                    TypeAnn::Named(name, sp)
                }
            }
            TypeAnn::List(inner, sp) => {
                TypeAnn::List(Box::new(self.rewrite_type_ann(*inner, subst)), sp)
            }
            TypeAnn::Map(k, v, sp) => TypeAnn::Map(
                Box::new(self.rewrite_type_ann(*k, subst)),
                Box::new(self.rewrite_type_ann(*v, subst)),
                sp,
            ),
            TypeAnn::Option(inner, sp) => {
                TypeAnn::Option(Box::new(self.rewrite_type_ann(*inner, subst)), sp)
            }
            TypeAnn::Result(ok, err, sp) => TypeAnn::Result(
                Box::new(self.rewrite_type_ann(*ok, subst)),
                Box::new(self.rewrite_type_ann(*err, subst)),
                sp,
            ),
            TypeAnn::Task(inner, sp) => {
                TypeAnn::Task(Box::new(self.rewrite_type_ann(*inner, subst)), sp)
            }
            TypeAnn::Chan(inner, sp) => {
                TypeAnn::Chan(Box::new(self.rewrite_type_ann(*inner, subst)), sp)
            }
            TypeAnn::Mutex(inner, sp) => {
                TypeAnn::Mutex(Box::new(self.rewrite_type_ann(*inner, subst)), sp)
            }
            TypeAnn::RwLock(inner, sp) => {
                TypeAnn::RwLock(Box::new(self.rewrite_type_ann(*inner, subst)), sp)
            }
            TypeAnn::AtomicI64(sp) => TypeAnn::AtomicI64(sp),
            TypeAnn::AtomicBool(sp) => TypeAnn::AtomicBool(sp),
            TypeAnn::AtomicF64(sp) => TypeAnn::AtomicF64(sp),
            TypeAnn::Calibrated(inner, sp) => {
                TypeAnn::Calibrated(Box::new(self.rewrite_type_ann(*inner, subst)), sp)
            }
            TypeAnn::Generic(name, args, sp) => {
                let concrete_args: Vec<TypeAnn> = args
                    .into_iter()
                    .map(|a| self.rewrite_type_ann(a, subst))
                    .collect();
                let mangled = mangle_generic(&name, &concrete_args);
                self.pending_schemas.push_back(PendingSchema {
                    name,
                    args: concrete_args,
                    span: sp,
                });
                TypeAnn::Named(mangled, sp)
            }
            other => other,
        }
    }

    fn rewrite_block(&mut self, block: Block, subst: &HashMap<String, TypeAnn>) -> Block {
        Block {
            stmts: block
                .stmts
                .into_iter()
                .map(|s| self.rewrite_stmt(s, subst))
                .collect(),
            span: block.span,
        }
    }

    fn rewrite_stmt(&mut self, stmt: Stmt, subst: &HashMap<String, TypeAnn>) -> Stmt {
        match stmt {
            Stmt::Let {
                name,
                name_span,
                mutable,
                ty,
                value,
                span,
            } => Stmt::Let {
                name,
                name_span,
                mutable,
                ty: ty.map(|t| self.rewrite_type_ann(t, subst)),
                value: self.rewrite_expr(value, subst),
                span,
            },
            Stmt::Assign {
                target,
                value,
                span,
            } => {
                let target = match target {
                    AssignTarget::Var { name, span } => AssignTarget::Var { name, span },
                    AssignTarget::Index {
                        object,
                        index,
                        span,
                    } => AssignTarget::Index {
                        object: self.rewrite_expr(object, subst),
                        index: self.rewrite_expr(index, subst),
                        span,
                    },
                    AssignTarget::Field {
                        object,
                        field,
                        field_span,
                        span,
                    } => AssignTarget::Field {
                        object: self.rewrite_expr(object, subst),
                        field,
                        field_span,
                        span,
                    },
                };
                Stmt::Assign {
                    target,
                    value: self.rewrite_expr(value, subst),
                    span,
                }
            }
            Stmt::If {
                cond,
                then_block,
                else_branch,
                span,
            } => Stmt::If {
                cond: self.rewrite_expr(cond, subst),
                then_block: self.rewrite_block(then_block, subst),
                else_branch: else_branch.map(|eb| match eb {
                    ElseBranch::Block(b) => ElseBranch::Block(self.rewrite_block(b, subst)),
                    ElseBranch::If(s) => ElseBranch::If(Box::new(self.rewrite_stmt(*s, subst))),
                }),
                span,
            },
            Stmt::ForIn {
                var,
                var_span,
                iter,
                body,
                span,
            } => Stmt::ForIn {
                var,
                var_span,
                iter: self.rewrite_expr(iter, subst),
                body: self.rewrite_block(body, subst),
                span,
            },
            Stmt::ForRange {
                var,
                var_span,
                start,
                end,
                body,
                span,
            } => Stmt::ForRange {
                var,
                var_span,
                start: self.rewrite_expr(start, subst),
                end: self.rewrite_expr(end, subst),
                body: self.rewrite_block(body, subst),
                span,
            },
            Stmt::While { cond, body, span } => Stmt::While {
                cond: self.rewrite_expr(cond, subst),
                body: self.rewrite_block(body, subst),
                span,
            },
            Stmt::Return(expr, span) => {
                Stmt::Return(expr.map(|e| self.rewrite_expr(e, subst)), span)
            }
            Stmt::TryCatch {
                try_block,
                catch_var,
                catch_var_span,
                catch_block,
                span,
            } => Stmt::TryCatch {
                try_block: self.rewrite_block(try_block, subst),
                catch_var,
                catch_var_span,
                catch_block: self.rewrite_block(catch_block, subst),
                span,
            },
            Stmt::Defer {
                body,
                is_block,
                span,
            } => Stmt::Defer {
                body: self.rewrite_block(body, subst),
                is_block,
                span,
            },
            Stmt::ExprStmt(e, span) => Stmt::ExprStmt(self.rewrite_expr(e, subst), span),
            other => other,
        }
    }

    fn rewrite_expr(&mut self, expr: Expr, subst: &HashMap<String, TypeAnn>) -> Expr {
        let span = expr.span;
        let kind = match expr.kind {
            ExprKind::ListLit(items) => ExprKind::ListLit(
                items
                    .into_iter()
                    .map(|e| self.rewrite_expr(e, subst))
                    .collect(),
            ),
            ExprKind::MapLit(entries) => ExprKind::MapLit(
                entries
                    .into_iter()
                    .map(|(k, v)| (self.rewrite_expr(k, subst), self.rewrite_expr(v, subst)))
                    .collect(),
            ),
            ExprKind::StructLit {
                name,
                name_span,
                type_args,
                fields,
            } => {
                let concrete_name = if !type_args.is_empty() {
                    let concrete_args: Vec<TypeAnn> = type_args
                        .into_iter()
                        .map(|a| self.rewrite_type_ann(a, subst))
                        .collect();
                    let mangled = mangle_generic(&name, &concrete_args);
                    self.pending_schemas.push_back(PendingSchema {
                        name,
                        args: concrete_args,
                        span: name_span,
                    });
                    mangled
                } else if let Some(TypeAnn::Named(rep, _)) = subst.get(&name) {
                    rep.clone()
                } else {
                    name
                };
                ExprKind::StructLit {
                    name: concrete_name,
                    name_span,
                    type_args: Vec::new(),
                    fields: fields
                        .into_iter()
                        .map(|(fnm, fsp, val)| (fnm, fsp, self.rewrite_expr(val, subst)))
                        .collect(),
                }
            }
            ExprKind::TypeArg(ty) => ExprKind::TypeArg(self.rewrite_type_ann(ty, subst)),
            ExprKind::Unary { op, expr } => ExprKind::Unary {
                op,
                expr: Box::new(self.rewrite_expr(*expr, subst)),
            },
            ExprKind::Binary { op, left, right } => ExprKind::Binary {
                op,
                left: Box::new(self.rewrite_expr(*left, subst)),
                right: Box::new(self.rewrite_expr(*right, subst)),
            },
            ExprKind::Call {
                callee,
                type_args,
                args,
            } => {
                let rewritten_args: Vec<Expr> = args
                    .into_iter()
                    .map(|a| self.rewrite_expr(a, subst))
                    .collect();
                if !type_args.is_empty() {
                    let concrete_args: Vec<TypeAnn> = type_args
                        .into_iter()
                        .map(|a| self.rewrite_type_ann(a, subst))
                        .collect();
                    if let ExprKind::Ident(fn_name) = callee.kind {
                        let mangled = mangle_generic(&fn_name, &concrete_args);
                        self.pending_fns.push_back(PendingFn {
                            name: fn_name,
                            args: concrete_args,
                            span: callee.span,
                        });
                        ExprKind::Call {
                            callee: Box::new(Expr::new(ExprKind::Ident(mangled), callee.span)),
                            type_args: Vec::new(),
                            args: rewritten_args,
                        }
                    } else {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            callee.span,
                            "argumen tipe generik hanya didukung untuk pemanggilan fungsi langsung",
                            None,
                        );
                        ExprKind::Call {
                            callee: Box::new(self.rewrite_expr(*callee, subst)),
                            type_args: Vec::new(),
                            args: rewritten_args,
                        }
                    }
                } else {
                    ExprKind::Call {
                        callee: Box::new(self.rewrite_expr(*callee, subst)),
                        type_args: Vec::new(),
                        args: rewritten_args,
                    }
                }
            }
            ExprKind::Field {
                object,
                field,
                field_span,
            } => ExprKind::Field {
                object: Box::new(self.rewrite_expr(*object, subst)),
                field,
                field_span,
            },
            ExprKind::Index { object, index } => ExprKind::Index {
                object: Box::new(self.rewrite_expr(*object, subst)),
                index: Box::new(self.rewrite_expr(*index, subst)),
            },
            ExprKind::EnumCtor {
                enum_name,
                enum_span,
                type_args,
                variant,
                variant_span,
                args,
                has_parens,
            } => {
                let concrete_name = if !type_args.is_empty() {
                    let concrete_args: Vec<TypeAnn> = type_args
                        .into_iter()
                        .map(|a| self.rewrite_type_ann(a, subst))
                        .collect();
                    let mangled = mangle_generic(&enum_name, &concrete_args);
                    self.pending_schemas.push_back(PendingSchema {
                        name: enum_name,
                        args: concrete_args,
                        span: enum_span,
                    });
                    mangled
                } else if let Some(TypeAnn::Named(rep, _)) = subst.get(&enum_name) {
                    rep.clone()
                } else {
                    enum_name
                };
                ExprKind::EnumCtor {
                    enum_name: concrete_name,
                    enum_span,
                    type_args: Vec::new(),
                    variant,
                    variant_span,
                    args: args
                        .into_iter()
                        .map(|a| self.rewrite_expr(a, subst))
                        .collect(),
                    has_parens,
                }
            }
            ExprKind::Match { scrutinee, arms } => ExprKind::Match {
                scrutinee: Box::new(self.rewrite_expr(*scrutinee, subst)),
                arms: arms
                    .into_iter()
                    .map(|arm| MatchArm {
                        pattern: arm.pattern,
                        body: match arm.body {
                            MatchArmBody::Expr(e) => {
                                MatchArmBody::Expr(Box::new(self.rewrite_expr(*e, subst)))
                            }
                            MatchArmBody::Block(b) => {
                                MatchArmBody::Block(self.rewrite_block(b, subst))
                            }
                        },
                        span: arm.span,
                    })
                    .collect(),
            },
            ExprKind::TryOp(inner) => {
                ExprKind::TryOp(Box::new(self.rewrite_expr(*inner, subst)))
            }
            ExprKind::Spawn(inner) => {
                ExprKind::Spawn(Box::new(self.rewrite_expr(*inner, subst)))
            }
            ExprKind::Select { arms } => ExprKind::Select {
                arms: arms
                    .into_iter()
                    .map(|arm| SelectArm {
                        source: match arm.source {
                            SelectSource::ChanRecv(e) => {
                                SelectSource::ChanRecv(Box::new(self.rewrite_expr(*e, subst)))
                            }
                            SelectSource::ReadLine(e) => {
                                SelectSource::ReadLine(Box::new(self.rewrite_expr(*e, subst)))
                            }
                            SelectSource::ChildStderr(e) => {
                                SelectSource::ChildStderr(Box::new(self.rewrite_expr(*e, subst)))
                            }
                            SelectSource::UnixAccept(e) => {
                                SelectSource::UnixAccept(Box::new(self.rewrite_expr(*e, subst)))
                            }
                            SelectSource::Timeout(e) => {
                                SelectSource::Timeout(Box::new(self.rewrite_expr(*e, subst)))
                            }
                            SelectSource::Default(sp) => SelectSource::Default(sp),
                        },
                        binding: arm.binding,
                        body: match arm.body {
                            MatchArmBody::Expr(e) => {
                                MatchArmBody::Expr(Box::new(self.rewrite_expr(*e, subst)))
                            }
                            MatchArmBody::Block(b) => {
                                MatchArmBody::Block(self.rewrite_block(b, subst))
                            }
                        },
                        span: arm.span,
                    })
                    .collect(),
            },
            other => other,
        };
        Expr::new(kind, span)
    }
}

pub fn mangle_generic(name: &str, args: &[TypeAnn]) -> String {
    let mut out = String::from(name);
    for a in args {
        out.push_str("__");
        out.push_str(&mangle_type_ann(a));
    }
    out
}

pub fn mangle_type_ann(ty: &TypeAnn) -> String {
    match ty {
        TypeAnn::I64(_) => "i64".to_string(),
        TypeAnn::F32(_) => "f32".to_string(),
        TypeAnn::F64(_) => "f64".to_string(),
        TypeAnn::Bool(_) => "bool".to_string(),
        TypeAnn::Str(_) => "str".to_string(),
        TypeAnn::Bytes(_) => "Bytes".to_string(),
        TypeAnn::Request(_) => "Request".to_string(),
        TypeAnn::Response(_) => "Response".to_string(),
        TypeAnn::ProcResult(_) => "ProcResult".to_string(),
        TypeAnn::ChildProc(_) => "ChildProc".to_string(),
        TypeAnn::UnixListener(_) => "UnixListener".to_string(),
        TypeAnn::UnixStream(_) => "UnixStream".to_string(),
        TypeAnn::TcpListener(_) => "TcpListener".to_string(),
        TypeAnn::TcpStream(_) => "TcpStream".to_string(),
        TypeAnn::UdpSocket(_) => "UdpSocket".to_string(),
        TypeAnn::WsListener(_) => "WsListener".to_string(),
        TypeAnn::WsConn(_) => "WsConn".to_string(),
        TypeAnn::Ptr(_) => "Ptr".to_string(),
        TypeAnn::List(inner, _) => format!("list_{}", mangle_type_ann(inner)),
        TypeAnn::Map(k, v, _) => format!("map_{}_{}", mangle_type_ann(k), mangle_type_ann(v)),
        TypeAnn::Option(inner, _) => format!("Option_{}", mangle_type_ann(inner)),
        TypeAnn::Result(ok, err, _) => {
            format!("Result_{}_{}", mangle_type_ann(ok), mangle_type_ann(err))
        }
        TypeAnn::Task(inner, _) => format!("Task_{}", mangle_type_ann(inner)),
        TypeAnn::Chan(inner, _) => format!("chan_{}", mangle_type_ann(inner)),
        TypeAnn::Mutex(inner, _) => format!("Mutex_{}", mangle_type_ann(inner)),
        TypeAnn::RwLock(inner, _) => format!("RwLock_{}", mangle_type_ann(inner)),
        TypeAnn::AtomicI64(_) => "AtomicI64".to_string(),
        TypeAnn::AtomicBool(_) => "AtomicBool".to_string(),
        TypeAnn::AtomicF64(_) => "AtomicF64".to_string(),
        TypeAnn::Calibrated(inner, _) => format!("Calibrated_{}", mangle_type_ann(inner)),
        TypeAnn::Tensor(_, _) => "Tensor".to_string(),
        TypeAnn::Generic(name, args, _) => mangle_generic(name, args),
        TypeAnn::Fn { params, ret, .. } => {
            let ps: Vec<String> = params.iter().map(mangle_type_ann).collect();
            let r = ret
                .as_ref()
                .map(|t| mangle_type_ann(t))
                .unwrap_or_else(|| "void".to_string());
            format!("fn_{}_{}", ps.join("_"), r)
        }
        TypeAnn::Named(name, _) => name.clone(),
    }
}
