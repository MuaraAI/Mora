// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::HashSet;

use crate::ast::*;
use crate::diagnostic::codes;
use crate::span::Span;
use crate::types::{broadcast_shape, format_shape, matmul_shape, MatmulResult, Type};

use super::{Binding, Checker, FnCtx};

impl<'a> Checker<'a> {
    pub(super) fn check_expr(
        &mut self,
        expr: &Expr,
        expected: Option<&Type>,
        ctx: &mut FnCtx,
    ) -> Option<Type> {
        let ty = self.check_expr_raw(expr, expected, ctx)?;
        if let Type::UncheckedTensor { rank, source } = ty {
            let rank_desc = rank
                .map(|r| format!(" (rank {})", r))
                .unwrap_or_default();
            self.shape_error(
                codes::E0304_UNANNOTATED_BOUNDARY,
                expr.span,
                format!(
                    "nilai tensor dari '{}'{} butuh anotasi shape eksplisit",
                    source, rank_desc
                ),
                Some("simpan ke variabel `let` dengan anotasi shape eksplisit, misalnya `let t: f32[?N, 1536] = ...`".to_string()),
            );
            return None;
        }
        Some(ty)
    }

    pub(super) fn check_expr_raw(
        &mut self,
        expr: &Expr,
        expected: Option<&Type>,
        ctx: &mut FnCtx,
    ) -> Option<Type> {
        match &expr.kind {
            ExprKind::IntLit(_) => Some(Type::I64),
            ExprKind::FloatLit(_) => {
                if matches!(expected, Some(Type::F64)) {
                    Some(Type::F64)
                } else {
                    Some(Type::F32)
                }
            }
            ExprKind::BoolLit(_) => Some(Type::Bool),
            ExprKind::StrLit(_) => Some(Type::Str),
            ExprKind::Ident(name) => {
                if let Some(b) = ctx.lookup(name) {
                    let ty = b.ty.clone();
                    let def_span = b.def_span;
                    self.record_ident(expr.span, &ty, def_span);
                    Some(ty)
                } else if name == "None" {
                    self.resolve_none_ctor(expr.span, expected)
                } else if let Some(sig) = self.functions.get(name).cloned() {
                    let ptys: Vec<Type> = sig.params.into_iter().map(|(_, t)| t).collect();
                    Some(Type::Fn(ptys, Box::new(sig.return_type)))
                } else {
                    self.error(
                        codes::E0307_UNDEFINED_SYMBOL,
                        expr.span,
                        format!("simbol '{}' tidak ditemukan", name),
                        None,
                    );
                    None
                }
            }
            ExprKind::ListLit(items) => {
                let expected_elem = match expected {
                    Some(Type::List(elem)) => Some(elem.as_ref()),
                    _ => None,
                };
                if items.is_empty() {
                    if let Some(elem) = expected_elem {
                        return Some(Type::List(Box::new(elem.clone())));
                    } else {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            expr.span,
                            "list kosong '[]' butuh anotasi tipe elemen",
                            Some("contoh: `let items: list[str] = []`".to_string()),
                        );
                        return None;
                    }
                }
                let first_ty = self.check_expr(&items[0], expected_elem, ctx)?;
                for item in &items[1..] {
                    if let Some(t) = self.check_expr(item, Some(&first_ty), ctx) {
                        if t != first_ty {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                item.span,
                                format!(
                                    "elemen list harus bertipe seragam: mengharapkan {}, ditemukan {}",
                                    first_ty, t
                                ),
                                None,
                            );
                        }
                    }
                }
                Some(Type::List(Box::new(first_ty)))
            }
            ExprKind::MapLit(entries) => {
                let (expected_k, expected_v) = match expected {
                    Some(Type::Map(k, v)) => (Some(k.as_ref()), Some(v.as_ref())),
                    _ => (None, None),
                };
                if entries.is_empty() {
                    if let (Some(k), Some(v)) = (expected_k, expected_v) {
                        return Some(Type::Map(Box::new(k.clone()), Box::new(v.clone())));
                    } else {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            expr.span,
                            "map kosong '{}' butuh anotasi tipe key dan value",
                            Some("contoh: `let counts: map[str, i64] = {}`".to_string()),
                        );
                        return None;
                    }
                }
                let first_k = self.check_expr(&entries[0].0, expected_k, ctx)?;
                if !self.check_map_key_type(entries[0].0.span, &first_k) {
                    return None;
                }
                let first_v = self.check_expr(&entries[0].1, expected_v, ctx)?;
                for (k_expr, v_expr) in &entries[1..] {
                    if let Some(kt) = self.check_expr(k_expr, Some(&first_k), ctx) {
                        if kt != first_k {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                k_expr.span,
                                format!(
                                    "key map harus bertipe seragam: mengharapkan {}, ditemukan {}",
                                    first_k, kt
                                ),
                                None,
                            );
                        }
                    }
                    if let Some(vt) = self.check_expr(v_expr, Some(&first_v), ctx) {
                        if vt != first_v {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                v_expr.span,
                                format!(
                                    "value map harus bertipe seragam: mengharapkan {}, ditemukan {}",
                                    first_v, vt
                                ),
                                None,
                            );
                        }
                    }
                }
                Some(Type::Map(Box::new(first_k), Box::new(first_v)))
            }
            ExprKind::StructLit {
                name,
                name_span,
                fields,
                ..
            } => {
                let target_name = if name == "Self" {
                    if let Some(ref target) = self.current_impl_target {
                        target.clone()
                    } else {
                        self.error(
                            codes::E0307_UNDEFINED_SYMBOL,
                            *name_span,
                            "'Self' hanya dapat digunakan di dalam blok 'impl'",
                            None,
                        );
                        return None;
                    }
                } else {
                    name.clone()
                };
                let Some(def) = self.schemas.get(&target_name).cloned() else {
                    self.error(
                        codes::E0307_UNDEFINED_SYMBOL,
                        *name_span,
                        format!("schema '{}' tidak ditemukan", target_name),
                        None,
                    );
                    return None;
                };
                let mut seen = HashSet::new();
                for (fname, fspan, fval) in fields {
                    if !seen.insert(fname.clone()) {
                        self.error(
                            codes::E0309_DUPLICATE_DECL,
                            *fspan,
                            format!("field '{}' duplikat pada literal '{}'", fname, target_name),
                            None,
                        );
                        continue;
                    }
                    if let Some(expected_fty) = def.field_map.get(fname) {
                        if let Some(actual_fty) = self.check_expr(fval, Some(expected_fty), ctx) {
                            if &actual_fty != expected_fty {
                                self.error(
                                    codes::E0306_TYPE_MISMATCH,
                                    fval.span,
                                    format!(
                                        "tipe field '{}.{}' tidak cocok: mengharapkan {}, ditemukan {}",
                                        target_name, fname, expected_fty, actual_fty
                                    ),
                                    None,
                                );
                            }
                        }
                    } else {
                        self.error(
                            codes::E0307_UNDEFINED_SYMBOL,
                            *fspan,
                            format!("schema '{}' tidak memiliki field '{}'", target_name, fname),
                            None,
                        );
                    }
                }
                for (req_name, _) in &def.fields {
                    if !seen.contains(req_name) {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            expr.span,
                            format!("field '{}.{}' belum diisi", target_name, req_name),
                            None,
                        );
                    }
                }
                Some(Type::Schema(target_name))
            }
            ExprKind::TypeArg(_) => {
                self.error(
                    codes::E0306_TYPE_MISMATCH,
                    expr.span,
                    "anotasi tipe hanya bisa dipakai sebagai argumen `json.parse` / `http.get_json`",
                    None,
                );
                None
            }
            ExprKind::Unary { op, expr: inner } => {
                let ty = self.check_expr(inner, expected, ctx)?;
                match op {
                    UnaryOp::Neg => match ty {
                        Type::I64 | Type::F32 | Type::F64 | Type::Tensor(_) => Some(ty),
                        _ => {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                expr.span,
                                format!("operator unary '-' tidak mendukung tipe {}", ty),
                                None,
                            );
                            None
                        }
                    },
                    UnaryOp::Not => match ty {
                        Type::Bool => Some(Type::Bool),
                        _ => {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                expr.span,
                                format!("operator '!' mengharapkan 'bool', ditemukan {}", ty),
                                None,
                            );
                            None
                        }
                    },
                    UnaryOp::BitNot => match ty {
                        Type::I64 => Some(Type::I64),
                        _ => {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                expr.span,
                                format!("operator '~' mengharapkan 'i64', ditemukan {}", ty),
                                None,
                            );
                            None
                        }
                    },
                }
            }
            ExprKind::Binary { op, left, right } => {
                let (lt, rt) = if matches!(op, BinaryOp::Eq | BinaryOp::NotEq)
                    && Self::is_untyped_variant_ctor(left)
                {
                    let rt = self.check_expr(right, None, ctx);
                    let lt = self.check_expr(left, rt.as_ref(), ctx);
                    (lt, rt)
                } else if matches!(op, BinaryOp::Eq | BinaryOp::NotEq) {
                    let lt = self.check_expr(left, None, ctx);
                    let rt = self.check_expr(right, lt.as_ref(), ctx);
                    (lt, rt)
                } else if matches!(expected, Some(Type::F64)) {
                    (
                        self.check_expr(left, expected, ctx),
                        self.check_expr(right, expected, ctx),
                    )
                } else if matches!(left.kind, ExprKind::FloatLit(_)) {
                    let rt = self.check_expr(right, None, ctx);
                    let exp = if matches!(rt, Some(Type::F64)) { rt.as_ref() } else { None };
                    let lt = self.check_expr(left, exp, ctx);
                    (lt, rt)
                } else if matches!(right.kind, ExprKind::FloatLit(_)) {
                    let lt = self.check_expr(left, None, ctx);
                    let exp = if matches!(lt, Some(Type::F64)) { lt.as_ref() } else { None };
                    let rt = self.check_expr(right, exp, ctx);
                    (lt, rt)
                } else {
                    (
                        self.check_expr(left, None, ctx),
                        self.check_expr(right, None, ctx),
                    )
                };
                let (Some(lt), Some(rt)) = (lt, rt) else {
                    return None;
                };
                self.check_binary(*op, &lt, &rt, expr.span)
            }
            ExprKind::Field {
                object,
                field,
                field_span,
            } => {
                let ot = self.check_expr(object, None, ctx)?;
                match ot {
                    Type::Schema(sname) => {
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
                    Type::Error => match field.as_str() {
                        "message" | "kind" => Some(Type::Str),
                        _ => {
                            self.error(
                                codes::E0307_UNDEFINED_SYMBOL,
                                *field_span,
                                format!("tipe 'error' hanya memiliki field 'message' dan 'kind', bukan '{}'", field),
                                None,
                            );
                            None
                        }
                    },
                    Type::Request => match field.as_str() {
                        "method" | "path" | "query" | "body" => Some(Type::Str),
                        "headers" => Some(Type::Map(Box::new(Type::Str), Box::new(Type::Str))),
                        _ => {
                            self.error(
                                codes::E0307_UNDEFINED_SYMBOL,
                                *field_span,
                                format!(
                                    "tipe 'Request' hanya memiliki field 'method', 'path', 'query', 'body', 'headers', bukan '{}'",
                                    field
                                ),
                                Some("untuk membaca satu header HTTP gunakan `req.header(\"Nama-Header\")`".to_string()),
                            );
                            None
                        }
                    },
                    Type::Response => match field.as_str() {
                        "status" => Some(Type::I64),
                        "body" | "content_type" => Some(Type::Str),
                        "headers" => Some(Type::Map(Box::new(Type::Str), Box::new(Type::Str))),
                        _ => {
                            self.error(
                                codes::E0307_UNDEFINED_SYMBOL,
                                *field_span,
                                format!(
                                    "tipe 'Response' hanya memiliki field 'status', 'body', 'content_type', 'headers', bukan '{}'",
                                    field
                                ),
                                Some("untuk membaca satu header HTTP gunakan `resp.header(\"Nama-Header\")`".to_string()),
                            );
                            None
                        }
                    },
                    Type::ProcResult => match field.as_str() {
                        "status" => Some(Type::I64),
                        "stdout" | "stderr" => Some(Type::Str),
                        _ => {
                            self.error(
                                codes::E0307_UNDEFINED_SYMBOL,
                                *field_span,
                                format!(
                                    "tipe 'ProcResult' hanya memiliki field 'status', 'stdout', 'stderr', bukan '{}'",
                                    field
                                ),
                                None,
                            );
                            None
                        }
                    },
                    Type::Calibrated(inner) => match field.as_str() {
                        "value" => Some(*inner),
                        "confidence" | "temperature" => Some(Type::F64),
                        "probs" => Some(Type::Map(Box::new(Type::Str), Box::new(Type::F64))),
                        "logits" => Some(Type::List(Box::new(Type::F64))),
                        _ => {
                            self.error(
                                codes::E0307_UNDEFINED_SYMBOL,
                                *field_span,
                                format!(
                                    "tipe 'Calibrated' hanya memiliki field 'value', 'confidence', 'probs', 'logits', 'temperature', bukan '{}'",
                                    field
                                ),
                                None,
                            );
                            None
                        }
                    },
                    Type::Tensor(_) => {
                        if field == "shape" {
                            Some(Type::List(Box::new(Type::I64)))
                        } else {
                            self.error(
                                codes::E0307_UNDEFINED_SYMBOL,
                                *field_span,
                                format!("tensor hanya memiliki field '.shape', bukan '.{}'", field),
                                None,
                            );
                            None
                        }
                    }
                    other => {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            *field_span,
                            format!("tipe {} tidak memiliki field '{}'", other, field),
                            None,
                        );
                        None
                    }
                }
            }
            ExprKind::Index { object, index } => {
                let ot = self.check_expr(object, None, ctx)?;
                let expected_idx = match &ot {
                    Type::Map(k, _) => k.as_ref().clone(),
                    _ => Type::I64,
                };
                let it = self.check_expr(index, Some(&expected_idx), ctx)?;
                match ot {
                    Type::List(elem) => {
                        if it != Type::I64 {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                index.span,
                                format!("indeks harus bertipe 'i64', ditemukan {}", it),
                                None,
                            );
                        }
                        Some(*elem)
                    }
                    Type::Bytes => {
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
                    Type::Map(k, v) => {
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
                    Type::Tensor(dims) if dims.len() == 1 => {
                        if it != Type::I64 {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                index.span,
                                format!("indeks harus bertipe 'i64', ditemukan {}", it),
                                None,
                            );
                        }
                        Some(Type::F32)
                    }
                    Type::Tensor(dims) => {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            object.span,
                            format!(
                                "operator indeks '[]' pada tensor hanya mendukung rank 1 f32[N], ditemukan rank {} ({})",
                                dims.len(),
                                format_shape(&dims)
                            ),
                            None,
                        );
                        None
                    }
                    other => {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            object.span,
                            format!(
                                "operator indeks '[]' hanya berlaku pada 'list[T]', 'map[K, V]', 'Bytes', atau 'f32[N]', ditemukan {}",
                                other
                            ),
                            None,
                        );
                        None
                    }
                }
            }
            ExprKind::Spawn(inner) => {
                match &inner.kind {
                    ExprKind::Call { .. } => {}
                    ExprKind::EnumCtor {
                        enum_name,
                        enum_span,
                        variant,
                        has_parens: true,
                        ..
                    } => {
                        let target = if enum_name == "Self" {
                            if let Some(ref t) = self.current_impl_target {
                                t.as_str()
                            } else {
                                self.error(
                                    codes::E0307_UNDEFINED_SYMBOL,
                                    *enum_span,
                                    "'Self' hanya dapat digunakan di dalam blok 'impl'",
                                    None,
                                );
                                return None;
                            }
                        } else {
                            enum_name.as_str()
                        };
                        let mkey = impl_method_key(target, variant);
                        if !self.functions.contains_key(&mkey) {
                            self.error(
                                codes::E0311_INVALID_CALL,
                                inner.span,
                                "'spawn' hanya mendukung pemanggilan fungsi atau method, bukan konstruktor enum",
                                None,
                            );
                            return None;
                        }
                        if self.method_receivers.get(&mkey).copied() == Some(SelfKind::MutValue) {
                            self.error(
                                codes::E0311_INVALID_CALL,
                                inner.span,
                                "'spawn' tidak mendukung method yang memutasi 'var self'",
                                None,
                            );
                            return None;
                        }
                    }
                    _ => {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            inner.span,
                            "'spawn' harus diikuti pemanggilan fungsi, misalnya `spawn worker(i)`",
                            None,
                        );
                        return None;
                    }
                }
                let inner_ty = self.check_expr(inner, None, ctx)?;
                if let ExprKind::Call { callee, .. } = &inner.kind {
                    if let ExprKind::Field { object, field, .. } = &callee.kind {
                        let is_ns =
                            matches!(&object.kind, ExprKind::Ident(ns) if ctx.lookup(ns).is_none());
                        if !is_ns {
                            let err_count = self.errors.len();
                            let obj_ty = self.check_expr(object, None, ctx);
                            self.errors.truncate(err_count);
                            if let Some(Type::Schema(ref tname) | Type::Enum(ref tname)) = obj_ty {
                                let mkey = impl_method_key(tname, field);
                                if self.method_receivers.get(&mkey).copied()
                                    == Some(SelfKind::MutValue)
                                {
                                    self.error(
                                        codes::E0311_INVALID_CALL,
                                        inner.span,
                                        "'spawn' tidak mendukung method yang memutasi 'var self'",
                                        None,
                                    );
                                    return None;
                                }
                            }
                        }
                    }
                }
                Some(Type::Task(Box::new(inner_ty)))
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
                let target_name = if enum_name == "Self" {
                    if let Some(ref target) = self.current_impl_target {
                        target.clone()
                    } else {
                        self.error(
                            codes::E0307_UNDEFINED_SYMBOL,
                            *enum_span,
                            "'Self' hanya dapat digunakan di dalam blok 'impl'",
                            None,
                        );
                        return None;
                    }
                } else {
                    enum_name.clone()
                };
                let method_key = impl_method_key(&target_name, variant);
                if let Some(sig) = self.functions.get(&method_key).cloned() {
                    if !*has_parens {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            expr.span,
                            format!(
                                "pemanggilan '{}::{}' membutuhkan tanda kurung '()'",
                                target_name, variant
                            ),
                            Some(format!("tulis `{}::{}()`", target_name, variant)),
                        );
                        return None;
                    }
                    let recv_kind = self
                        .method_receivers
                        .get(&method_key)
                        .copied()
                        .unwrap_or(SelfKind::None);
                    if recv_kind == SelfKind::MutValue {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            expr.span,
                            format!(
                                "method '{}::{}' menerima 'var self' dan harus dipanggil pada variabel mutable (mis. `obj.{}()`)",
                                target_name, variant, variant
                            ),
                            None,
                        );
                        return None;
                    }
                    return self.check_user_fn_sig_call(
                        &method_key,
                        &sig,
                        None,
                        args,
                        expr.span,
                        ctx,
                    );
                }
                self.check_enum_ctor(
                    &target_name,
                    *enum_span,
                    variant,
                    *variant_span,
                    args,
                    expr.span,
                    expected,
                    ctx,
                )
            }
            ExprKind::Match { scrutinee, arms } => {
                self.check_match_expr(scrutinee, arms, expr.span, expected, ctx)
            }
            ExprKind::Select { arms } => {
                self.check_select_expr(arms, expr.span, expected, ctx)
            }
            ExprKind::TryOp(inner) => {
                if self.in_defer {
                    self.error(
                        codes::E0310_CONTROL_FLOW,
                        expr.span,
                        "operator '?' tidak boleh digunakan di dalam 'defer'",
                        None,
                    );
                    let _ = self.check_expr(inner, None, ctx);
                    return None;
                }
                let inner_expected = match (expected, &ctx.sig.return_type) {
                    (Some(t), Type::Option(_)) => Some(Type::Option(Box::new(t.clone()))),
                    (Some(t), Type::Result(_, e)) => {
                        Some(Type::Result(Box::new(t.clone()), e.clone()))
                    }
                    _ => None,
                };
                let inner_ty = self.check_expr(inner, inner_expected.as_ref(), ctx)?;
                match (&inner_ty, &ctx.sig.return_type) {
                    (Type::Option(ok_t), Type::Option(_)) => Some(ok_t.as_ref().clone()),
                    (Type::Result(ok_t, err_t), Type::Result(_, ret_err_t)) => {
                        if err_t == ret_err_t {
                            Some(ok_t.as_ref().clone())
                        } else {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                expr.span,
                                format!(
                                    "operator '?' tidak dapat mempropagasi error bertipe {} ke fungsi bertipe return {}",
                                    err_t, ctx.sig.return_type
                                ),
                                Some("pastikan tipe error E pada Result[T, E] cocok dengan tipe return fungsi".to_string()),
                            );
                            None
                        }
                    }
                    (Type::Option(_), ret_ty) => {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            expr.span,
                            format!(
                                "operator '?' pada {} hanya boleh digunakan di dalam fungsi yang mengembalikan Option[...], bukan {}",
                                inner_ty, ret_ty
                            ),
                            None,
                        );
                        None
                    }
                    (Type::Result(_, _), ret_ty) => {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            expr.span,
                            format!(
                                "operator '?' pada {} hanya boleh digunakan di dalam fungsi yang mengembalikan Result[..., E], bukan {}",
                                inner_ty, ret_ty
                            ),
                            None,
                        );
                        None
                    }
                    (other, _) => {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            expr.span,
                            format!(
                                "operator '?' hanya berlaku pada tipe Option[T] atau Result[T, E], ditemukan {}",
                                other
                            ),
                            None,
                        );
                        None
                    }
                }
            }
            ExprKind::Call { callee, args, .. } => {
                self.check_call(callee, args, expr.span, expected, ctx)
            }
            ExprKind::Lambda {
                params,
                ret_ty,
                body,
            } => {
                let (exp_params, exp_ret) = match expected {
                    Some(Type::Fn(ps, r)) => (Some(ps.as_slice()), Some(r.as_ref())),
                    _ => (None, None),
                };
                if let Some(ep) = exp_params {
                    if ep.len() != params.len() {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            expr.span,
                            format!(
                                "closure mengharapkan {} parameter, tetapi menerima {}",
                                ep.len(),
                                params.len()
                            ),
                            None,
                        );
                        return None;
                    }
                }
                let mut param_tys = Vec::with_capacity(params.len());
                for (i, p) in params.iter().enumerate() {
                    let pty = if let Some(ann) = &p.ty {
                        self.resolve_body_type_ann(ann, &ctx.sig_syms, &mut ctx.runtime_syms)?
                    } else if let Some(ep) = exp_params {
                        ep[i].clone()
                    } else {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            p.name_span,
                            format!("tipe parameter closure '{}' harus ditulis atau disimpulkan dari konteks", p.name),
                            None,
                        );
                        return None;
                    };
                    param_tys.push(pty);
                }

                let explicit_ret = match ret_ty {
                    Some(ann) => Some(self.resolve_body_type_ann(ann, &ctx.sig_syms, &mut ctx.runtime_syms)?),
                    None => exp_ret.cloned(),
                };

                ctx.scopes.push_scope();
                for (p, pty) in params.iter().zip(param_tys.iter()) {
                    self.record_ident(p.name_span, pty, p.name_span);
                    ctx.scopes.insert(
                        p.name.clone(),
                        super::Binding {
                            ty: pty.clone(),
                            mutable: false,
                            def_span: p.name_span,
                        },
                    );
                }
                let saved_ret = std::mem::replace(
                    &mut ctx.sig.return_type,
                    explicit_ret.clone().unwrap_or(Type::Void),
                );
                let actual_ret = match body {
                    LambdaBody::Expr(e) => {
                        let t = self.check_expr(e, explicit_ret.as_ref(), ctx);
                        t?
                    }
                    LambdaBody::Block(block) => {
                        self.check_block(block, ctx, false);
                        explicit_ret.unwrap_or(Type::Void)
                    }
                };
                ctx.sig.return_type = saved_ret;
                ctx.scopes.pop_scope();
                Some(Type::Fn(param_tys, Box::new(actual_ret)))
            }
        }
    }

    pub(super) fn check_binary(
        &mut self,
        op: BinaryOp,
        lt: &Type,
        rt: &Type,
        span: Span,
    ) -> Option<Type> {
        match op {
            BinaryOp::MatMul => match (lt, rt) {
                (Type::Tensor(l), Type::Tensor(r)) => match matmul_shape(l, r) {
                    Ok(MatmulResult::Tensor(dims)) => Some(Type::Tensor(dims)),
                    Ok(MatmulResult::Scalar) => Some(Type::F32),
                    Err(e) => {
                        self.shape_error(e.code, span, e.message, e.help);
                        None
                    }
                },
                _ => {
                    self.shape_error(
                        codes::E0301_MATMUL_SHAPE,
                        span,
                        format!(
                            "operator '@' hanya berlaku antara dua tensor f32[...], ditemukan {} @ {}",
                            lt, rt
                        ),
                        None,
                    );
                    None
                }
            },
            BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div => match (lt, rt) {
                (Type::I64, Type::I64) => Some(Type::I64),
                (Type::F32, Type::F32) => Some(Type::F32),
                (Type::F64, Type::F64) => Some(Type::F64),
                (Type::Str, Type::Str) if op == BinaryOp::Add => Some(Type::Str),
                (Type::Bytes, Type::Bytes) if op == BinaryOp::Add => Some(Type::Bytes),
                (Type::Tensor(l), Type::Tensor(r)) => match broadcast_shape(l, r) {
                    Ok(out) => Some(Type::Tensor(out)),
                    Err(e) => {
                        self.shape_error(e.code, span, e.message, e.help);
                        None
                    }
                },
                (Type::Tensor(_), Type::F32) => Some(lt.clone()),
                (Type::F32, Type::Tensor(_)) => Some(rt.clone()),
                _ => {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        span,
                        format!("operator biner tidak mendukung tipe {} dan {}", lt, rt),
                        None,
                    );
                    None
                }
            },
            BinaryOp::Mod => {
                if lt == &Type::I64 && rt == &Type::I64 {
                    Some(Type::I64)
                } else {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        span,
                        format!("operator '%' hanya mendukung 'i64', ditemukan {} dan {}", lt, rt),
                        None,
                    );
                    None
                }
            }
            BinaryOp::Eq | BinaryOp::NotEq => {
                let valid = matches!(
                    (lt, rt),
                    (Type::I64, Type::I64)
                        | (Type::F32, Type::F32)
                        | (Type::F64, Type::F64)
                        | (Type::Bool, Type::Bool)
                        | (Type::Str, Type::Str)
                        | (Type::Bytes, Type::Bytes)
                        | (Type::Ptr, Type::Ptr)
                ) || (lt == rt
                    && matches!(lt, Type::Option(_) | Type::Result(_, _) | Type::Enum(_)));
                if valid {
                    Some(Type::Bool)
                } else {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        span,
                        format!("tidak dapat membandingkan {} dengan {}", lt, rt),
                        None,
                    );
                    None
                }
            }
            BinaryOp::Lt | BinaryOp::LtEq | BinaryOp::Gt | BinaryOp::GtEq => {
                let valid = matches!(
                    (lt, rt),
                    (Type::I64, Type::I64)
                    | (Type::F32, Type::F32)
                    | (Type::F64, Type::F64)
                    | (Type::Str, Type::Str)
                );
                if valid {
                    Some(Type::Bool)
                } else {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        span,
                        format!("operator perbandingan tidak mendukung {} dan {}", lt, rt),
                        None,
                    );
                    None
                }
            }
            BinaryOp::BitAnd | BinaryOp::BitOr | BinaryOp::BitXor | BinaryOp::Shl | BinaryOp::Shr => {
                if lt == &Type::I64 && rt == &Type::I64 {
                    Some(Type::I64)
                } else {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        span,
                        format!("operator bitwise mengharapkan 'i64', ditemukan {} dan {}", lt, rt),
                        None,
                    );
                    None
                }
            }
            BinaryOp::And | BinaryOp::Or => {
                if lt == &Type::Bool && rt == &Type::Bool {
                    Some(Type::Bool)
                } else {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        span,
                        format!("operator logika mengharapkan 'bool', ditemukan {} dan {}", lt, rt),
                        None,
                    );
                    None
                }
            }
        }
    }

    fn is_untyped_variant_ctor(expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Ident(s) if s == "None" => true,
            ExprKind::EnumCtor {
                enum_name,
                variant,
                ..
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

    pub(super) fn resolve_none_ctor(
        &mut self,
        span: Span,
        expected: Option<&Type>,
    ) -> Option<Type> {
        match expected {
            Some(Type::Option(inner)) => Some(Type::Option(inner.clone())),
            _ => {
                self.error(
                    codes::E0306_TYPE_MISMATCH,
                    span,
                    "nilai 'None' membutuhkan konteks tipe 'Option[T]'".to_string(),
                    Some("contoh: `let x: Option[i64] = None`".to_string()),
                );
                None
            }
        }
    }

    pub(super) fn resolve_some_ctor(
        &mut self,
        args: &[Expr],
        span: Span,
        expected: Option<&Type>,
        ctx: &mut FnCtx,
    ) -> Option<Type> {
        if args.len() != 1 {
            self.error(
                codes::E0311_INVALID_CALL,
                span,
                format!("konstruktor 'Some' membutuhkan 1 argumen, ditemukan {}", args.len()),
                None,
            );
            return None;
        }
        let expected_inner = match expected {
            Some(Type::Option(inner)) => Some(inner.as_ref()),
            _ => None,
        };
        let vt = self.check_expr(&args[0], expected_inner, ctx)?;
        if let Some(exp_in) = expected_inner {
            if !self.types_compatible_for_let(exp_in, &vt) {
                self.error(
                    codes::E0306_TYPE_MISMATCH,
                    args[0].span,
                    format!("tipe nilai untuk 'Some' tidak cocok: mengharapkan {}, ditemukan {}", exp_in, vt),
                    None,
                );
                return None;
            }
            return Some(Type::Option(Box::new(exp_in.clone())));
        }
        Some(Type::Option(Box::new(vt)))
    }

    pub(super) fn resolve_result_ctor(
        &mut self,
        is_ok: bool,
        args: &[Expr],
        span: Span,
        expected: Option<&Type>,
        ctx: &mut FnCtx,
    ) -> Option<Type> {
        let ctor_name = if is_ok { "Ok" } else { "Err" };
        if args.len() != 1 {
            self.error(
                codes::E0311_INVALID_CALL,
                span,
                format!(
                    "konstruktor '{}' membutuhkan 1 argumen, ditemukan {}",
                    ctor_name,
                    args.len()
                ),
                None,
            );
            return None;
        }
        let Some(Type::Result(ok_ty, err_ty)) = expected else {
            self.check_expr(&args[0], None, ctx);
            self.error(
                codes::E0306_TYPE_MISMATCH,
                span,
                format!(
                    "konstruktor '{}' membutuhkan konteks tipe 'Result[T, E]'",
                    ctor_name
                ),
                Some(format!(
                    "contoh: `let r: Result[i64, str] = {}({})`",
                    ctor_name,
                    if is_ok { "42" } else { "\"gagal\"" }
                )),
            );
            return None;
        };
        let target_ty = if is_ok { ok_ty.as_ref() } else { err_ty.as_ref() };
        let val_ty = self.check_expr(&args[0], Some(target_ty), ctx)?;
        if !self.types_compatible_for_let(target_ty, &val_ty) {
            self.error(
                codes::E0306_TYPE_MISMATCH,
                args[0].span,
                format!(
                    "tipe nilai untuk '{}' tidak cocok: mengharapkan {}, ditemukan {}",
                    ctor_name, target_ty, val_ty
                ),
                None,
            );
            return None;
        }
        Some(Type::Result(ok_ty.clone(), err_ty.clone()))
    }

    #[allow(clippy::too_many_arguments)]
    fn check_enum_ctor(
        &mut self,
        enum_name: &str,
        enum_span: Span,
        variant: &str,
        variant_span: Span,
        args: &[Expr],
        span: Span,
        expected: Option<&Type>,
        ctx: &mut FnCtx,
    ) -> Option<Type> {
        if enum_name == "Option" {
            return match variant {
                "Some" => self.resolve_some_ctor(args, span, expected, ctx),
                "None" => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "konstruktor 'Option::None' tidak menerima argumen, ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    self.resolve_none_ctor(span, expected)
                }
                _ => {
                    self.error(
                        codes::E0307_UNDEFINED_SYMBOL,
                        variant_span,
                        format!("Option tidak memiliki varian '{}'", variant),
                        Some("gunakan `Option::Some(nilai)` atau `Option::None`".to_string()),
                    );
                    None
                }
            };
        }
        if enum_name == "Result" {
            return match variant {
                "Ok" => self.resolve_result_ctor(true, args, span, expected, ctx),
                "Err" => self.resolve_result_ctor(false, args, span, expected, ctx),
                _ => {
                    self.error(
                        codes::E0307_UNDEFINED_SYMBOL,
                        variant_span,
                        format!("Result tidak memiliki varian '{}'", variant),
                        Some("gunakan `Result::Ok(nilai)` atau `Result::Err(err)`".to_string()),
                    );
                    None
                }
            };
        }

        let Some(enum_def) = self.enums.get(enum_name).cloned() else {
            self.error(
                codes::E0307_UNDEFINED_SYMBOL,
                enum_span,
                format!("enum '{}' tidak ditemukan", enum_name),
                None,
            );
            return None;
        };
        let Some(field_tys) = enum_def.variant_map.get(variant) else {
            self.error(
                codes::E0307_UNDEFINED_SYMBOL,
                variant_span,
                format!("enum '{}' tidak memiliki varian '{}'", enum_name, variant),
                None,
            );
            return None;
        };
        if args.len() != field_tys.len() {
            self.error(
                codes::E0306_TYPE_MISMATCH,
                span,
                format!(
                    "varian '{}::{}' membutuhkan {} argumen payload, ditemukan {}",
                    enum_name,
                    variant,
                    field_tys.len(),
                    args.len()
                ),
                None,
            );
            return None;
        }
        for (arg, expected_ft) in args.iter().zip(field_tys.iter()) {
            if let Some(at) = self.check_expr(arg, Some(expected_ft), ctx) {
                if !self.types_compatible_for_let(expected_ft, &at) {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        arg.span,
                        format!(
                            "tipe argumen pada '{}::{}' tidak cocok: mengharapkan {}, ditemukan {}",
                            enum_name, variant, expected_ft, at
                        ),
                        None,
                    );
                }
            }
        }
        Some(Type::Enum(enum_name.to_string()))
    }

    fn bind_match_pattern(
        &mut self,
        pattern: &MatchPattern,
        scrutinee_ty: &Type,
        cov: &mut MatchCoverage,
    ) -> (bool, Vec<(String, Type, Span)>) {
        let mut bindings_out = Vec::new();
        match pattern {
            MatchPattern::Wildcard(_) => {
                cov.has_wildcard = true;
                (true, bindings_out)
            }
            MatchPattern::IntLit(v, sp) => {
                if scrutinee_ty != &Type::I64 {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        *sp,
                        format!("pola integer tidak cocok dengan tipe {}", scrutinee_ty),
                        None,
                    );
                    return (false, bindings_out);
                }
                if !cov.seen_ints.insert(*v) {
                    self.error(
                        codes::E0309_DUPLICATE_DECL,
                        *sp,
                        format!("pola match '{}' duplikat", v),
                        None,
                    );
                }
                (true, bindings_out)
            }
            MatchPattern::BoolLit(b, sp) => {
                if scrutinee_ty != &Type::Bool {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        *sp,
                        format!("pola boolean tidak cocok dengan tipe {}", scrutinee_ty),
                        None,
                    );
                    return (false, bindings_out);
                }
                let idx = usize::from(*b);
                if cov.seen_bools[idx] {
                    self.error(
                        codes::E0309_DUPLICATE_DECL,
                        *sp,
                        format!("pola match '{}' duplikat", b),
                        None,
                    );
                }
                cov.seen_bools[idx] = true;
                (true, bindings_out)
            }
            MatchPattern::StrLit(s, sp) => {
                if scrutinee_ty != &Type::Str {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        *sp,
                        format!("pola string tidak cocok dengan tipe {}", scrutinee_ty),
                        None,
                    );
                    return (false, bindings_out);
                }
                if !cov.seen_strs.insert(s.clone()) {
                    self.error(
                        codes::E0309_DUPLICATE_DECL,
                        *sp,
                        format!("pola match {:?} duplikat", s),
                        None,
                    );
                }
                (true, bindings_out)
            }
            MatchPattern::Variant {
                enum_name,
                variant,
                variant_span,
                bindings,
                span,
            } => {
                let expected_payloads: Vec<Type> = match scrutinee_ty {
                    Type::Enum(ename) => {
                        let Some((pat_en, pat_en_sp)) = enum_name else {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                *span,
                                format!(
                                    "pola varian enum '{}' harus ditulis qualified `{}::{}`",
                                    variant, ename, variant
                                ),
                                None,
                            );
                            return (false, bindings_out);
                        };
                        let resolved_pat_en = if pat_en == "Self" {
                            if let Some(ref target) = self.current_impl_target {
                                target.as_str()
                            } else {
                                self.error(
                                    codes::E0307_UNDEFINED_SYMBOL,
                                    *pat_en_sp,
                                    "'Self' hanya dapat digunakan di dalam blok 'impl'",
                                    None,
                                );
                                return (false, bindings_out);
                            }
                        } else {
                            pat_en.as_str()
                        };
                        if resolved_pat_en != ename {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                *pat_en_sp,
                                format!(
                                    "pola bertipe enum '{}' tetapi scrutinee bertipe '{}'",
                                    resolved_pat_en, ename
                                ),
                                None,
                            );
                            return (false, bindings_out);
                        }
                        let Some(edef) = self.enums.get(ename) else {
                            return (false, bindings_out);
                        };
                        let Some(ftys) = edef.variant_map.get(variant) else {
                            self.error(
                                codes::E0307_UNDEFINED_SYMBOL,
                                *variant_span,
                                format!("enum '{}' tidak memiliki varian '{}'", ename, variant),
                                None,
                            );
                            return (false, bindings_out);
                        };
                        ftys.clone()
                    }
                    Type::Option(inner) => {
                        if let Some((pat_en, pat_en_sp)) = enum_name {
                            if pat_en != "Option" {
                                self.error(
                                    codes::E0306_TYPE_MISMATCH,
                                    *pat_en_sp,
                                    format!(
                                        "pola '{}' tidak cocok dengan tipe {}",
                                        pat_en, scrutinee_ty
                                    ),
                                    None,
                                );
                                return (false, bindings_out);
                            }
                        }
                        match variant.as_str() {
                            "Some" => vec![inner.as_ref().clone()],
                            "None" => vec![],
                            _ => {
                                self.error(
                                    codes::E0307_UNDEFINED_SYMBOL,
                                    *variant_span,
                                    format!("Option tidak memiliki varian '{}'", variant),
                                    None,
                                );
                                return (false, bindings_out);
                            }
                        }
                    }
                    Type::Result(ok_t, err_t) => {
                        if let Some((pat_en, pat_en_sp)) = enum_name {
                            if pat_en != "Result" {
                                self.error(
                                    codes::E0306_TYPE_MISMATCH,
                                    *pat_en_sp,
                                    format!(
                                        "pola '{}' tidak cocok dengan tipe {}",
                                        pat_en, scrutinee_ty
                                    ),
                                    None,
                                );
                                return (false, bindings_out);
                            }
                        }
                        match variant.as_str() {
                            "Ok" => vec![ok_t.as_ref().clone()],
                            "Err" => vec![err_t.as_ref().clone()],
                            _ => {
                                self.error(
                                    codes::E0307_UNDEFINED_SYMBOL,
                                    *variant_span,
                                    format!("Result tidak memiliki varian '{}'", variant),
                                    None,
                                );
                                return (false, bindings_out);
                            }
                        }
                    }
                    other => {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            *span,
                            format!("pola varian '{}' tidak cocok dengan tipe {}", variant, other),
                            None,
                        );
                        return (false, bindings_out);
                    }
                };

                if !cov.seen_variants.insert(variant.clone()) {
                    self.error(
                        codes::E0309_DUPLICATE_DECL,
                        *variant_span,
                        format!("varian '{}' duplikat pada cabang match", variant),
                        None,
                    );
                }
                if bindings.len() != expected_payloads.len() {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        *span,
                        format!(
                            "pola '{}' mengharapkan {} binding payload, ditemukan {}",
                            variant,
                            expected_payloads.len(),
                            bindings.len()
                        ),
                        None,
                    );
                    return (false, bindings_out);
                }
                let mut seen_names = HashSet::new();
                for ((bname, bspan), bty) in bindings.iter().zip(expected_payloads) {
                    if bname != "_" && !seen_names.insert(bname.clone()) {
                        self.error(
                            codes::E0309_DUPLICATE_DECL,
                            *bspan,
                            format!("nama binding '{}' duplikat di dalam pola '{}'", bname, variant),
                            None,
                        );
                        continue;
                    }
                    bindings_out.push((bname.clone(), bty, *bspan));
                }
                (true, bindings_out)
            }
        }
    }

    fn check_match_expr(
        &mut self,
        scrutinee: &Expr,
        arms: &[MatchArm],
        span: Span,
        expected: Option<&Type>,
        ctx: &mut FnCtx,
    ) -> Option<Type> {
        let scrutinee_ty = self.check_expr(scrutinee, None, ctx)?;
        if arms.is_empty() {
            self.error(
                codes::E0310_CONTROL_FLOW,
                span,
                "ekspresi 'match' harus memiliki minimal 1 cabang",
                None,
            );
            return None;
        }
        if !matches!(
            scrutinee_ty,
            Type::Enum(_) | Type::Option(_) | Type::Result(_, _) | Type::Bool | Type::I64 | Type::Str
        ) {
            self.error(
                codes::E0306_TYPE_MISMATCH,
                scrutinee.span,
                format!(
                    "'match' tidak mendukung scrutinee bertipe {} (dukung enum, Option, Result, bool, i64, str)",
                    scrutinee_ty
                ),
                None,
            );
            return None;
        }

        let mut cov = MatchCoverage::default();
        let mut all_patterns_ok = true;
        let mut unified_ty: Option<Type> = None;

        for arm in arms {
            let (pat_ok, bound) = self.bind_match_pattern(&arm.pattern, &scrutinee_ty, &mut cov);
            if !pat_ok {
                all_patterns_ok = false;
            }
            ctx.scopes.push_scope();
            for (bname, bty, bspan) in bound {
                if bname != "_" {
                    self.record_ident(bspan, &bty, bspan);
                    ctx.scopes.insert(
                        bname,
                        Binding {
                            ty: bty,
                            mutable: false,
                            def_span: bspan,
                        },
                    );
                }
            }
            self.check_arm_body(&arm.body, arm.span, expected, &mut unified_ty, "match", ctx);
            ctx.scopes.pop_scope();
        }

        if all_patterns_ok && !cov.has_wildcard {
            match &scrutinee_ty {
                Type::Enum(ename) => {
                    if let Some(edef) = self.enums.get(ename) {
                        let missing: Vec<String> = edef
                            .variants
                            .iter()
                            .filter(|(v, _)| !cov.seen_variants.contains(v))
                            .map(|(v, _)| format!("{}::{}", ename, v))
                            .collect();
                        if !missing.is_empty() {
                            self.error(
                                codes::E0310_CONTROL_FLOW,
                                span,
                                format!(
                                    "ekspresi 'match' pada '{}' tidak lengkap (non-exhaustive); varian belum ditangani: {}",
                                    ename,
                                    missing.join(", ")
                                ),
                                Some("tangani semua varian atau tambahkan cabang `_ => ...`".to_string()),
                            );
                        }
                    }
                }
                Type::Option(_) => {
                    let mut missing = Vec::new();
                    if !cov.seen_variants.contains("Some") {
                        missing.push("Some(...)");
                    }
                    if !cov.seen_variants.contains("None") {
                        missing.push("None");
                    }
                    if !missing.is_empty() {
                        self.error(
                            codes::E0310_CONTROL_FLOW,
                            span,
                            format!(
                                "ekspresi 'match' pada 'Option' tidak lengkap; cabang belum ditangani: {}",
                                missing.join(", ")
                            ),
                            Some("tangani `Some(...)` dan `None`, atau tambahkan `_ => ...`".to_string()),
                        );
                    }
                }
                Type::Result(_, _) => {
                    let mut missing = Vec::new();
                    if !cov.seen_variants.contains("Ok") {
                        missing.push("Ok(...)");
                    }
                    if !cov.seen_variants.contains("Err") {
                        missing.push("Err(...)");
                    }
                    if !missing.is_empty() {
                        self.error(
                            codes::E0310_CONTROL_FLOW,
                            span,
                            format!(
                                "ekspresi 'match' pada 'Result' tidak lengkap; cabang belum ditangani: {}",
                                missing.join(", ")
                            ),
                            Some("tangani `Ok(...)` dan `Err(...)`, atau tambahkan `_ => ...`".to_string()),
                        );
                    }
                }
                Type::Bool => {
                    let mut missing = Vec::new();
                    if !cov.seen_bools[0] {
                        missing.push("false");
                    }
                    if !cov.seen_bools[1] {
                        missing.push("true");
                    }
                    if !missing.is_empty() {
                        self.error(
                            codes::E0310_CONTROL_FLOW,
                            span,
                            format!(
                                "ekspresi 'match' pada 'bool' tidak lengkap; nilai belum ditangani: {}",
                                missing.join(", ")
                            ),
                            None,
                        );
                    }
                }
                Type::I64 | Type::Str => {
                    self.error(
                        codes::E0310_CONTROL_FLOW,
                        span,
                        format!(
                            "ekspresi 'match' pada tipe '{}' membutuhkan cabang wildcard `_ => ...` agar lengkap",
                            scrutinee_ty
                        ),
                        Some("tambahkan `_ => ...` sebagai cabang default".to_string()),
                    );
                }
                _ => {}
            }
        }

        Some(unified_ty.unwrap_or_else(|| expected.cloned().unwrap_or(Type::Void)))
    }

    fn check_arm_body(
        &mut self,
        body: &MatchArmBody,
        arm_span: Span,
        expected: Option<&Type>,
        unified_ty: &mut Option<Type>,
        kw_name: &str,
        ctx: &mut FnCtx,
    ) {
        let (diverges, arm_ty_opt) = match body {
            MatchArmBody::Expr(e) => {
                let hint = expected.cloned().or_else(|| unified_ty.clone());
                let ty = self.check_expr(e, hint.as_ref(), ctx);
                (super::Checker::expr_definitely_diverges(e), ty)
            }
            MatchArmBody::Block(blk) => {
                self.check_block(blk, ctx, false);
                if super::Checker::block_definitely_diverges(blk) {
                    (true, None)
                } else {
                    (false, Some(Type::Void))
                }
            }
        };
        if !diverges {
            if let Some(arm_ty) = arm_ty_opt {
                match unified_ty {
                    None => *unified_ty = Some(arm_ty),
                    Some(prev) if prev != &arm_ty => {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            arm_span,
                            format!(
                                "tipe hasil cabang '{}' tidak cocok: mengharapkan {}, ditemukan {}",
                                kw_name, prev, arm_ty
                            ),
                            None,
                        );
                    }
                    Some(_) => {}
                }
            }
        }
    }

    fn check_select_expr(
        &mut self,
        arms: &[SelectArm],
        span: Span,
        expected: Option<&Type>,
        ctx: &mut FnCtx,
    ) -> Option<Type> {
        if arms.is_empty() {
            self.error(
                codes::E0310_CONTROL_FLOW,
                span,
                "ekspresi 'select' harus memiliki minimal 1 cabang",
                None,
            );
            return None;
        }

        let mut seen_default = false;
        let mut unified_ty: Option<Type> = None;

        for arm in arms {
            let bound_ty: Option<Type> = match &arm.source {
                SelectSource::ChanRecv(ch_expr) => {
                    match self.check_expr(ch_expr, None, ctx) {
                        Some(Type::Chan(elem_ty)) => Some(Type::Option(elem_ty)),
                        Some(Type::WsConn) => Some(Type::Option(Box::new(Type::Bytes))),
                        Some(other) => {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                ch_expr.span,
                                format!(
                                    "'.recv()' pada select mengharapkan tipe 'chan[T]' atau 'WsConn', ditemukan {}",
                                    other
                                ),
                                None,
                            );
                            None
                        }
                        None => None,
                    }
                }
                SelectSource::ReadLine(src_expr) => {
                    match self.check_expr(src_expr, None, ctx) {
                        Some(Type::ChildProc) | Some(Type::UnixStream) | Some(Type::TcpStream) => {
                            Some(Type::Option(Box::new(Type::Str)))
                        }
                        Some(other) => {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                src_expr.span,
                                format!(
                                    "'.read_line()' pada select mengharapkan tipe 'ChildProc', 'UnixStream', atau 'TcpStream', ditemukan {}",
                                    other
                                ),
                                None,
                            );
                            None
                        }
                        None => None,
                    }
                }
                SelectSource::ChildStderr(proc_expr) => {
                    match self.check_expr(proc_expr, None, ctx) {
                        Some(Type::ChildProc) => Some(Type::Option(Box::new(Type::Str))),
                        Some(other) => {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                proc_expr.span,
                                format!(
                                    "'.read_stderr_line()' pada select mengharapkan tipe 'ChildProc', ditemukan {}",
                                    other
                                ),
                                None,
                            );
                            None
                        }
                        None => None,
                    }
                }
                SelectSource::UnixAccept(srv_expr) => {
                    match self.check_expr(srv_expr, None, ctx) {
                        Some(Type::UnixListener) => {
                            Some(Type::Option(Box::new(Type::UnixStream)))
                        }
                        Some(Type::TcpListener) => {
                            Some(Type::Option(Box::new(Type::TcpStream)))
                        }
                        Some(Type::WsListener) => {
                            Some(Type::Option(Box::new(Type::WsConn)))
                        }
                        Some(other) => {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                srv_expr.span,
                                format!(
                                    "'.accept()' pada select mengharapkan tipe 'UnixListener' atau 'TcpListener', ditemukan {}",
                                    other
                                ),
                                None,
                            );
                            None
                        }
                        None => None,
                    }
                }
                SelectSource::Timeout(ms_expr) => {
                    self.expect_arg_type(ms_expr, &Type::I64, "durasi 'timeout' di select", ctx);
                    None
                }
                SelectSource::Default(dspan) => {
                    if seen_default {
                        self.error(
                            codes::E0310_CONTROL_FLOW,
                            *dspan,
                            "ekspresi 'select' hanya boleh memiliki paling banyak 1 cabang 'default'",
                            None,
                        );
                    }
                    seen_default = true;
                    None
                }
            };

            ctx.scopes.push_scope();
            if let (Some((bname, bspan)), Some(bty)) = (&arm.binding, bound_ty) {
                if bname != "_" {
                    self.record_ident(*bspan, &bty, *bspan);
                    ctx.scopes.insert(
                        bname.clone(),
                        Binding {
                            ty: bty,
                            mutable: false,
                            def_span: *bspan,
                        },
                    );
                }
            }
            self.check_arm_body(&arm.body, arm.span, expected, &mut unified_ty, "select", ctx);
            ctx.scopes.pop_scope();
        }

        Some(unified_ty.unwrap_or_else(|| expected.cloned().unwrap_or(Type::Void)))
    }
}

#[derive(Default)]
struct MatchCoverage {
    has_wildcard: bool,
    seen_variants: HashSet<String>,
    seen_bools: [bool; 2],
    seen_ints: HashSet<i64>,
    seen_strs: HashSet<String>,
}
