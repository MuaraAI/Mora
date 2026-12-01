// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::HashSet;

use crate::ast::*;
use crate::diagnostic::codes;
use crate::span::Span;
use crate::types::{broadcast_shape, format_shape, matmul_shape, MatmulResult, Type};

use super::{Checker, FnCtx};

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
            ExprKind::FloatLit(_) => Some(Type::F32),
            ExprKind::BoolLit(_) => Some(Type::Bool),
            ExprKind::StrLit(_) => Some(Type::Str),
            ExprKind::Ident(name) => {
                if let Some(b) = ctx.lookup(name) {
                    self.ident_types
                        .insert((expr.span.line, expr.span.col), b.ty.clone());
                    self.ident_defs
                        .insert((expr.span.line, expr.span.col), b.def_span);
                    Some(b.ty.clone())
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
            } => {
                let Some(def) = self.schemas.get(name).cloned() else {
                    self.error(
                        codes::E0307_UNDEFINED_SYMBOL,
                        *name_span,
                        format!("schema '{}' tidak ditemukan", name),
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
                            format!("field '{}' duplikat pada literal '{}'", fname, name),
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
                                        name, fname, expected_fty, actual_fty
                                    ),
                                    None,
                                );
                            }
                        }
                    } else {
                        self.error(
                            codes::E0307_UNDEFINED_SYMBOL,
                            *fspan,
                            format!("schema '{}' tidak memiliki field '{}'", name, fname),
                            None,
                        );
                    }
                }
                for (req_name, _) in &def.fields {
                    if !seen.contains(req_name) {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            expr.span,
                            format!("field '{}.{}' belum diisi", name, req_name),
                            None,
                        );
                    }
                }
                Some(Type::Schema(name.clone()))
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
                        Type::I64 | Type::F32 | Type::Tensor(_) => Some(ty),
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
                }
            }
            ExprKind::Binary { op, left, right } => {
                let lt = self.check_expr(left, None, ctx);
                let rt = self.check_expr(right, None, ctx);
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
                        _ => {
                            self.error(
                                codes::E0307_UNDEFINED_SYMBOL,
                                *field_span,
                                format!(
                                    "tipe 'Request' hanya memiliki field 'method', 'path', 'query', 'body', bukan '{}'",
                                    field
                                ),
                                Some("untuk membaca header HTTP gunakan `req.header(\"Nama-Header\")`".to_string()),
                            );
                            None
                        }
                    },
                    Type::Response => match field.as_str() {
                        "status" => Some(Type::I64),
                        "body" | "content_type" => Some(Type::Str),
                        _ => {
                            self.error(
                                codes::E0307_UNDEFINED_SYMBOL,
                                *field_span,
                                format!(
                                    "tipe 'Response' hanya memiliki field 'status', 'body', 'content_type', bukan '{}'",
                                    field
                                ),
                                None,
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
                                "operator indeks '[]' hanya berlaku pada 'list[T]', 'map[K, V]', atau 'f32[N]', ditemukan {}",
                                other
                            ),
                            None,
                        );
                        None
                    }
                }
            }
            ExprKind::Spawn(inner) => {
                let ExprKind::Call { .. } = &inner.kind else {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        inner.span,
                        "'spawn' harus diikuti pemanggilan fungsi, misalnya `spawn worker(i)`",
                        None,
                    );
                    return None;
                };
                let inner_ty = self.check_expr(inner, None, ctx)?;
                Some(Type::Task(Box::new(inner_ty)))
            }
            ExprKind::Call { callee, args } => self.check_call(callee, args, expr.span, ctx),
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
                (Type::Str, Type::Str) if op == BinaryOp::Add => Some(Type::Str),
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
                        | (Type::Bool, Type::Bool)
                        | (Type::Str, Type::Str)
                );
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
                    (Type::I64, Type::I64) | (Type::F32, Type::F32) | (Type::Str, Type::Str)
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

}
