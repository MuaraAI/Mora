// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::HashMap;

use crate::ast::*;
use crate::diagnostic::codes;
use crate::span::Span;
use crate::types::{format_shape, Dim, Type};

use super::{Checker, FnCtx, FnSig};

impl<'a> Checker<'a> {
    pub(super) fn check_call(
        &mut self,
        callee: &Expr,
        args: &[Expr],
        span: Span,
        expected: Option<&Type>,
        ctx: &mut FnCtx,
    ) -> Option<Type> {
        if let ExprKind::Field {
            object,
            field,
            field_span,
        } = &callee.kind
        {
            if let ExprKind::Ident(ns) = &object.kind {
                if ctx.lookup(ns).is_none() {
                    return self.check_namespace_call(ns, field, args, span, *field_span, ctx);
                }
            }
            let obj_ty = self.check_expr(object, None, ctx)?;
            if let Type::Schema(ref tname) | Type::Enum(ref tname) = obj_ty {
                let method_key = impl_method_key(tname, field);
                if let Some(sig) = self.functions.get(&method_key).cloned() {
                    let recv_kind = self
                        .method_receivers
                        .get(&method_key)
                        .copied()
                        .unwrap_or(SelfKind::None);
                    match recv_kind {
                        SelfKind::None => {
                            self.error(
                                codes::E0311_INVALID_CALL,
                                *field_span,
                                format!(
                                    "'{}::{}' adalah fungsi asosiasi tanpa receiver 'self'; panggil sebagai `{}::{}()`",
                                    tname, field, tname, field
                                ),
                                None,
                            );
                            return None;
                        }
                        SelfKind::MutValue => {
                            self.check_root_mutable(object, object.span, ctx);
                            return self.check_user_fn_sig_call(
                                &method_key,
                                &sig,
                                Some((&obj_ty, object.span)),
                                args,
                                span,
                                ctx,
                            );
                        }
                        SelfKind::Value => {
                            return self.check_user_fn_sig_call(
                                &method_key,
                                &sig,
                                Some((&obj_ty, object.span)),
                                args,
                                span,
                                ctx,
                            );
                        }
                    }
                }
            }
            match (obj_ty, field.as_str()) {
                (Type::List(elem), "push") => {
                    self.check_root_mutable(object, object.span, ctx);
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.push' membutuhkan 1 argumen, ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    if let Some(at) = self.check_expr(&args[0], Some(&elem), ctx) {
                        if at != *elem {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                args[0].span,
                                format!("tipe elemen untuk '.push' tidak cocok: mengharapkan {}, ditemukan {}", elem, at),
                                None,
                            );
                        }
                    }
                    return Some(Type::Void);
                }
                (Type::List(_) | Type::Str | Type::Map(_, _) | Type::Bytes, "len") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.len()' tidak menerima argumen, ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::I64);
                }
                (Type::Bytes, "get") => {
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.get()' membutuhkan 1 argumen indeks (i64), ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(&args[0], &Type::I64, "indeks '.get'", ctx);
                    return Some(Type::Option(Box::new(Type::I64)));
                }
                (Type::Bytes, "slice") => {
                    if args.len() != 2 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.slice()' membutuhkan 2 argumen (start: i64, end: i64), ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(&args[0], &Type::I64, "start '.slice'", ctx);
                    self.expect_arg_type(&args[1], &Type::I64, "end '.slice'", ctx);
                    return Some(Type::Bytes);
                }
                (Type::Bytes, "concat") => {
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.concat()' membutuhkan 1 argumen (Bytes), ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(&args[0], &Type::Bytes, "argumen '.concat'", ctx);
                    return Some(Type::Bytes);
                }
                (Type::Bytes, "push") => {
                    self.check_root_mutable(object, object.span, ctx);
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.push()' membutuhkan 1 argumen (i64), ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(&args[0], &Type::I64, "byte '.push'", ctx);
                    return Some(Type::Void);
                }
                (Type::Bytes, "append") => {
                    self.check_root_mutable(object, object.span, ctx);
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.append()' membutuhkan 1 argumen (Bytes), ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(&args[0], &Type::Bytes, "argumen '.append'", ctx);
                    return Some(Type::Void);
                }
                (Type::Bytes, "set") => {
                    self.check_root_mutable(object, object.span, ctx);
                    if args.len() != 2 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.set()' membutuhkan 2 argumen (idx: i64, val: i64), ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(&args[0], &Type::I64, "idx '.set'", ctx);
                    self.expect_arg_type(&args[1], &Type::I64, "val '.set'", ctx);
                    return Some(Type::Void);
                }
                (Type::Bytes, "clear") => {
                    self.check_root_mutable(object, object.span, ctx);
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.clear()' tidak menerima argumen, ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::Void);
                }
                (Type::Bytes, "to_str" | "to_hex" | "to_base64" | "to_base64url") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.{}()' tidak menerima argumen, ditemukan {}", field, args.len()),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::Str);
                }
                (Type::Bytes, "to_list") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.to_list()' tidak menerima argumen, ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::List(Box::new(Type::I64)));
                }
                (Type::Map(k, v), "get") => {
                    if args.len() != 2 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.get' membutuhkan 2 argumen (key, default), ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(&args[0], &k, "key '.get'", ctx);
                    self.expect_arg_type(&args[1], &v, "default '.get'", ctx);
                    return Some(*v);
                }
                (Type::Map(k, _), "has") => {
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.has' membutuhkan 1 argumen (key), ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(&args[0], &k, "key '.has'", ctx);
                    return Some(Type::Bool);
                }
                (Type::Map(k, _), "remove") => {
                    self.check_root_mutable(object, object.span, ctx);
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.remove' membutuhkan 1 argumen (key), ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(&args[0], &k, "key '.remove'", ctx);
                    return Some(Type::Bool);
                }
                (Type::Map(k, _), "keys") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.keys()' tidak menerima argumen, ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::List(k));
                }
                (Type::Map(_, v), "values") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.values()' tidak menerima argumen, ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::List(v));
                }
                (Type::Request | Type::Response, "header" | "header_all") => {
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.header()' membutuhkan 1 argumen (str), ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    if let Some(at) = self.check_expr(&args[0], Some(&Type::Str), ctx) {
                        if at != Type::Str {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                args[0].span,
                                format!("nama header harus bertipe 'str', ditemukan {}", at),
                                None,
                            );
                        }
                    }
                    if field == "header_all" {
                        return Some(Type::List(Box::new(Type::Str)));
                    }
                    return Some(Type::Str);
                }
                (Type::ChildProc, "pid") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.pid()' tidak menerima argumen, ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::I64);
                }
                (Type::ChildProc, "is_alive") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.is_alive()' tidak menerima argumen, ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::Bool);
                }
                (Type::ChildProc, "write") | (Type::ChildProc, "write_line") => {
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.{}()' membutuhkan 1 argumen (str), ditemukan {}",
                                field,
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(&args[0], &Type::Str, &format!("data '.{}'", field), ctx);
                    return Some(Type::Void);
                }
                (Type::ChildProc, "close_stdin") | (Type::ChildProc, "kill") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.{}()' tidak menerima argumen, ditemukan {}",
                                field,
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::Void);
                }
                (Type::ChildProc, "read_line") | (Type::ChildProc, "read_stderr_line") => {
                    if args.len() > 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.{}()' menerima 0 atau 1 argumen ([timeout_ms: i64]), ditemukan {}",
                                field,
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    if args.len() == 1 {
                        self.expect_arg_type(
                            &args[0],
                            &Type::I64,
                            &format!("timeout_ms '.{}'", field),
                            ctx,
                        );
                    }
                    return Some(Type::Option(Box::new(Type::Str)));
                }
                (Type::ChildProc, "try_read_line") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.try_read_line()' tidak menerima argumen, ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::Option(Box::new(Type::Str)));
                }
                (Type::ChildProc, "wait") => {
                    if args.len() > 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.wait()' menerima 0 atau 1 argumen ([timeout_ms: i64]), ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    if args.len() == 1 {
                        self.expect_arg_type(&args[0], &Type::I64, "timeout_ms '.wait'", ctx);
                    }
                    return Some(Type::I64);
                }
                (Type::Chan(inner), "send") | (Type::Chan(inner), "try_send") => {
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.{}()' membutuhkan 1 argumen bertipe {}, ditemukan {}",
                                field,
                                inner,
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(&args[0], &inner, &format!("nilai '.{}'", field), ctx);
                    return Some(Type::Bool);
                }
                (Type::Chan(inner), "recv") => {
                    if args.len() > 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.recv()' menerima 0 atau 1 argumen ([timeout_ms: i64]), ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    if args.len() == 1 {
                        self.expect_arg_type(&args[0], &Type::I64, "timeout_ms '.recv'", ctx);
                    }
                    return Some(Type::Option(inner));
                }
                (Type::Chan(inner), "try_recv") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.try_recv()' tidak menerima argumen, ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::Option(inner));
                }
                (Type::Chan(_), "close") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.close()' tidak menerima argumen, ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::Void);
                }
                (Type::Chan(_), "is_closed") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.is_closed()' tidak menerima argumen, ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::Bool);
                }
                (Type::Chan(_), "len") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.len()' tidak menerima argumen, ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::I64);
                }
                (Type::Mutex(inner), "get") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.get()' pada Mutex tidak menerima argumen, ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    return Some(*inner);
                }
                (Type::Mutex(inner), "set") => {
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.set()' membutuhkan 1 argumen bertipe {}, ditemukan {}",
                                inner,
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(&args[0], &inner, "nilai '.set'", ctx);
                    return Some(Type::Void);
                }
                (Type::Mutex(inner), "swap") => {
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.swap()' membutuhkan 1 argumen bertipe {}, ditemukan {}",
                                inner,
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(&args[0], &inner, "nilai '.swap'", ctx);
                    return Some(*inner);
                }
                (Type::Mutex(_), "lock") | (Type::Mutex(_), "unlock") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.{}()' tidak menerima argumen, ditemukan {}",
                                field,
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::Void);
                }
                (Type::RwLock(inner), "get") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.get()' pada RwLock tidak menerima argumen, ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    return Some(*inner);
                }
                (Type::RwLock(inner), "set") => {
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.set()' membutuhkan 1 argumen bertipe {}, ditemukan {}",
                                inner,
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(&args[0], &inner, "nilai '.set'", ctx);
                    return Some(Type::Void);
                }
                (Type::RwLock(inner), "swap") => {
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.swap()' membutuhkan 1 argumen bertipe {}, ditemukan {}",
                                inner,
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(&args[0], &inner, "nilai '.swap'", ctx);
                    return Some(*inner);
                }
                (Type::RwLock(_), "read_lock" | "read_unlock" | "write_lock" | "write_unlock") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.{}()' tidak menerima argumen, ditemukan {}",
                                field,
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::Void);
                }
                (Type::RwLock(_), "try_read_lock" | "try_write_lock") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.{}()' tidak menerima argumen, ditemukan {}",
                                field,
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::Bool);
                }
                (Type::AtomicI64, "load") => {
                    if !args.is_empty() {
                        self.error(codes::E0311_INVALID_CALL, span, format!("method '.load()' tidak menerima argumen, ditemukan {}", args.len()), None);
                        return None;
                    }
                    return Some(Type::I64);
                }
                (Type::AtomicI64, "store" | "fetch_add" | "fetch_sub" | "fetch_and" | "fetch_or" | "fetch_xor") => {
                    if args.len() != 1 {
                        self.error(codes::E0311_INVALID_CALL, span, format!("method '.{}()' membutuhkan 1 argumen i64, ditemukan {}", field, args.len()), None);
                        return None;
                    }
                    self.expect_arg_type(&args[0], &Type::I64, "argumen '.fetch'", ctx);
                    return Some(if field == "store" { Type::Void } else { Type::I64 });
                }
                (Type::AtomicI64, "swap") => {
                    if args.len() != 1 {
                        self.error(codes::E0311_INVALID_CALL, span, format!("method '.swap()' membutuhkan 1 argumen i64, ditemukan {}", args.len()), None);
                        return None;
                    }
                    self.expect_arg_type(&args[0], &Type::I64, "argumen '.swap'", ctx);
                    return Some(Type::I64);
                }
                (Type::AtomicI64, "compare_exchange") => {
                    if args.len() != 2 {
                        self.error(codes::E0311_INVALID_CALL, span, format!("method '.compare_exchange()' membutuhkan 2 argumen i64, ditemukan {}", args.len()), None);
                        return None;
                    }
                    self.expect_arg_type(&args[0], &Type::I64, "argumen '.compare_exchange'", ctx);
                    self.expect_arg_type(&args[1], &Type::I64, "argumen '.compare_exchange'", ctx);
                    return Some(Type::Bool);
                }
                (Type::AtomicBool, "load") => {
                    if !args.is_empty() {
                        self.error(codes::E0311_INVALID_CALL, span, format!("method '.load()' tidak menerima argumen, ditemukan {}", args.len()), None);
                        return None;
                    }
                    return Some(Type::Bool);
                }
                (Type::AtomicBool, "store" | "swap") => {
                    if args.len() != 1 {
                        self.error(codes::E0311_INVALID_CALL, span, format!("method '.{}()' membutuhkan 1 argumen bool, ditemukan {}", field, args.len()), None);
                        return None;
                    }
                    self.expect_arg_type(&args[0], &Type::Bool, "argumen '.bool'", ctx);
                    return Some(if field == "store" { Type::Void } else { Type::Bool });
                }
                (Type::AtomicBool, "compare_exchange") => {
                    if args.len() != 2 {
                        self.error(codes::E0311_INVALID_CALL, span, format!("method '.compare_exchange()' membutuhkan 2 argumen bool, ditemukan {}", args.len()), None);
                        return None;
                    }
                    self.expect_arg_type(&args[0], &Type::Bool, "argumen '.compare_exchange'", ctx);
                    self.expect_arg_type(&args[1], &Type::Bool, "argumen '.compare_exchange'", ctx);
                    return Some(Type::Bool);
                }
                (Type::AtomicF64, "load") => {
                    if !args.is_empty() {
                        self.error(codes::E0311_INVALID_CALL, span, format!("method '.load()' tidak menerima argumen, ditemukan {}", args.len()), None);
                        return None;
                    }
                    return Some(Type::F64);
                }
                (Type::AtomicF64, "store" | "swap") => {
                    if args.len() != 1 {
                        self.error(codes::E0311_INVALID_CALL, span, format!("method '.{}()' membutuhkan 1 argumen f64, ditemukan {}", field, args.len()), None);
                        return None;
                    }
                    self.expect_arg_type(&args[0], &Type::F64, "argumen '.f64'", ctx);
                    return Some(if field == "store" { Type::Void } else { Type::F64 });
                }
                (Type::AtomicF64, "compare_exchange") => {
                    if args.len() != 2 {
                        self.error(codes::E0311_INVALID_CALL, span, format!("method '.compare_exchange()' membutuhkan 2 argumen f64, ditemukan {}", args.len()), None);
                        return None;
                    }
                    self.expect_arg_type(&args[0], &Type::F64, "argumen '.compare_exchange'", ctx);
                    self.expect_arg_type(&args[1], &Type::F64, "argumen '.compare_exchange'", ctx);
                    return Some(Type::Bool);
                }
                (Type::Mutex(_), "try_lock") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.try_lock()' tidak menerima argumen, ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::Bool);
                }
                (Type::Calibrated(_), "is_confident") => {
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.is_confident(threshold)' membutuhkan 1 argumen, ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(
                        &args[0],
                        &Type::F64,
                        "argumen '.is_confident()'",
                        ctx,
                    );
                    return Some(Type::Bool);
                }
                (Type::Calibrated(_), "entropy") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.entropy()' tidak menerima argumen, ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::F64);
                }
                (Type::Calibrated(inner), "with_temperature") => {
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.with_temperature(T)' membutuhkan 1 argumen f64, ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(
                        &args[0],
                        &Type::F64,
                        "argumen '.with_temperature()'",
                        ctx,
                    );
                    return Some(Type::Calibrated(inner));
                }
                (Type::Calibrated(_), "top_k") => {
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.top_k(k)' membutuhkan 1 argumen i64, ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(&args[0], &Type::I64, "argumen '.top_k()'", ctx);
                    return Some(Type::List(Box::new(Type::Str)));
                }
                (Type::UnixListener, "accept") => {
                    if args.len() > 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.accept()' menerima 0 atau 1 argumen ([timeout_ms: i64]), ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    if args.len() == 1 {
                        self.expect_arg_type(&args[0], &Type::I64, "timeout_ms '.accept'", ctx);
                    }
                    return Some(Type::Option(Box::new(Type::UnixStream)));
                }
                (Type::UnixListener, "close") | (Type::UnixStream, "close") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.close()' tidak menerima argumen, ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::Void);
                }
                (Type::UnixListener, "path") | (Type::UnixStream, "path") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.path()' tidak menerima argumen, ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::Str);
                }
                (Type::UnixStream, "read_line") => {
                    if args.len() > 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.read_line()' menerima 0 atau 1 argumen ([timeout_ms: i64]), ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    if args.len() == 1 {
                        self.expect_arg_type(&args[0], &Type::I64, "timeout_ms '.read_line'", ctx);
                    }
                    return Some(Type::Option(Box::new(Type::Str)));
                }
                (Type::UnixStream, "write") | (Type::UnixStream, "write_line") => {
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.{}()' membutuhkan 1 argumen (str), ditemukan {}",
                                field,
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(&args[0], &Type::Str, &format!("data '.{}'", field), ctx);
                    return Some(Type::Void);
                }
                (Type::TcpListener, "accept") => {
                    if args.len() > 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.accept()' menerima 0 atau 1 argumen ([timeout_ms: i64]), ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    if args.len() == 1 {
                        self.expect_arg_type(&args[0], &Type::I64, "timeout_ms '.accept'", ctx);
                    }
                    return Some(Type::Option(Box::new(Type::TcpStream)));
                }
                (Type::TcpListener | Type::TcpStream | Type::UdpSocket, "close") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.close()' tidak menerima argumen, ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::Void);
                }
                (Type::TcpListener | Type::TcpStream | Type::UdpSocket, "local_addr") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.local_addr()' tidak menerima argumen, ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::Str);
                }
                (Type::TcpStream, "peer_addr") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.peer_addr()' tidak menerima argumen, ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::Str);
                }
                (Type::UdpSocket, "last_peer") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.last_peer()' tidak menerima argumen, ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::Str);
                }
                (Type::TcpStream, "read_line") => {
                    if args.len() > 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.read_line()' menerima 0 atau 1 argumen ([timeout_ms: i64]), ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    if args.len() == 1 {
                        self.expect_arg_type(&args[0], &Type::I64, "timeout_ms '.read_line'", ctx);
                    }
                    return Some(Type::Option(Box::new(Type::Str)));
                }
                (Type::TcpStream, "read" | "read_exact") => {
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.{}()' membutuhkan 1 argumen (i64), ditemukan {}", field, args.len()),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(&args[0], &Type::I64, &format!("n '.{}'", field), ctx);
                    return Some(Type::Option(Box::new(Type::Bytes)));
                }
                (Type::TcpStream, "write") => {
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.write()' membutuhkan 1 argumen (str), ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(&args[0], &Type::Str, "data '.write'", ctx);
                    return Some(Type::I64);
                }
                (Type::TcpStream, "write_bytes") => {
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.write_bytes()' membutuhkan 1 argumen (Bytes), ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(&args[0], &Type::Bytes, "data '.write_bytes'", ctx);
                    return Some(Type::I64);
                }
                (Type::UdpSocket, "send_to") => {
                    if args.len() != 2 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.send_to()' membutuhkan 2 argumen (data: Bytes, addr: str), ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(&args[0], &Type::Bytes, "data '.send_to'", ctx);
                    self.expect_arg_type(&args[1], &Type::Str, "addr '.send_to'", ctx);
                    return Some(Type::I64);
                }
                (Type::UdpSocket, "recv") => {
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.recv()' membutuhkan 1 argumen (max_bytes: i64), ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(&args[0], &Type::I64, "max_bytes '.recv'", ctx);
                    return Some(Type::Option(Box::new(Type::Bytes)));
                }
                (Type::WsListener, "accept") => {
                    if args.len() > 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.accept()' menerima 0 atau 1 argumen ([timeout_ms: i64]), ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    if args.len() == 1 {
                        self.expect_arg_type(&args[0], &Type::I64, "timeout_ms '.accept'", ctx);
                    }
                    return Some(Type::Option(Box::new(Type::WsConn)));
                }
                (Type::WsListener, "local_addr") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.local_addr()' tidak menerima argumen, ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::Str);
                }
                (Type::WsListener | Type::WsConn, "close") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.close()' tidak menerima argumen, ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::Void);
                }
                (Type::WsConn, "send_text") => {
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.send_text()' membutuhkan 1 argumen (str), ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(&args[0], &Type::Str, "msg '.send_text'", ctx);
                    return Some(Type::Void);
                }
                (Type::WsConn, "send_bytes") => {
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.send_bytes()' membutuhkan 1 argumen (Bytes), ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(&args[0], &Type::Bytes, "data '.send_bytes'", ctx);
                    return Some(Type::Void);
                }
                (Type::WsConn, "recv") => {
                    if args.len() > 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.recv()' menerima 0 atau 1 argumen ([timeout_ms: i64]), ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    if args.len() == 1 {
                        self.expect_arg_type(&args[0], &Type::I64, "timeout_ms '.recv'", ctx);
                    }
                    return Some(Type::Option(Box::new(Type::Bytes)));
                }
                (Type::WsConn, "recv_text") => {
                    if args.len() > 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.recv_text()' menerima 0 atau 1 argumen ([timeout_ms: i64]), ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    if args.len() == 1 {
                        self.expect_arg_type(&args[0], &Type::I64, "timeout_ms '.recv_text'", ctx);
                    }
                    return Some(Type::Option(Box::new(Type::Str)));
                }
                (Type::WsConn, "ping") => {
                    if args.len() > 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method '.ping()' menerima 0 atau 1 argumen ([payload: Bytes]), ditemukan {}", args.len()),
                            None,
                        );
                        return None;
                    }
                    if args.len() == 1 {
                        self.expect_arg_type(&args[0], &Type::Bytes, "payload '.ping'", ctx);
                    }
                    return Some(Type::Void);
                }
                (Type::Option(_), "is_some") | (Type::Option(_), "is_none") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.{}()' tidak menerima argumen, ditemukan {}",
                                field,
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::Bool);
                }
                (Type::Option(inner), "unwrap_or") => {
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.unwrap_or()' membutuhkan 1 argumen default, ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(&args[0], &inner, "argumen default '.unwrap_or'", ctx);
                    return Some(*inner);
                }
                (Type::Result(_, _), "is_ok") | (Type::Result(_, _), "is_err") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.{}()' tidak menerima argumen, ditemukan {}",
                                field,
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::Bool);
                }
                (Type::Result(ok_t, _), "unwrap_or") => {
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.unwrap_or()' membutuhkan 1 argumen default, ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    self.expect_arg_type(&args[0], &ok_t, "argumen default '.unwrap_or'", ctx);
                    return Some(*ok_t);
                }
                (Type::Result(ok_t, _), "ok") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.ok()' tidak menerima argumen, ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::Option(ok_t));
                }
                (Type::Result(_, err_t), "err") => {
                    if !args.is_empty() {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!(
                                "method '.err()' tidak menerima argumen, ditemukan {}",
                                args.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    return Some(Type::Option(err_t));
                }
                (other, m) => {
                    self.error(
                        codes::E0307_UNDEFINED_SYMBOL,
                        *field_span,
                        format!("tipe {} tidak memiliki method '.{}()'", other, m),
                        None,
                    );
                    return None;
                }
            }
        }

        if let ExprKind::Ident(fn_name) = &callee.kind {
            if let Some(Type::Fn(param_tys, ret_ty)) = ctx.lookup(fn_name).map(|b| b.ty.clone()) {
                if args.len() != param_tys.len() {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "closure '{}' mengharapkan {} argumen, ditemukan {}",
                            fn_name,
                            param_tys.len(),
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                for (arg, pty) in args.iter().zip(param_tys.iter()) {
                    self.expect_arg_type(arg, pty, fn_name, ctx);
                }
                return Some(*ret_ty);
            }
        }

        let ExprKind::Ident(fn_name) = &callee.kind else {
            let callee_ty = self.check_expr(callee, None, ctx)?;
            if let Type::Fn(param_tys, ret_ty) = callee_ty {
                if args.len() != param_tys.len() {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "closure mengharapkan {} argumen, ditemukan {}",
                            param_tys.len(),
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                for (arg, pty) in args.iter().zip(param_tys.iter()) {
                    self.expect_arg_type(arg, pty, "closure", ctx);
                }
                return Some(*ret_ty);
            }
            self.error(
                codes::E0311_INVALID_CALL,
                callee.span,
                "pemanggilan fungsi hanya mendukung nama fungsi langsung, closure, atau method/namespace",
                None,
            );
            return None;
        };

        match fn_name.as_str() {
            "Some" => return self.resolve_some_ctor(args, span, expected, ctx),
            "Ok" => return self.resolve_result_ctor(true, args, span, expected, ctx),
            "Err" => return self.resolve_result_ctor(false, args, span, expected, ctx),
            "print" => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'print' membutuhkan 1 argumen, ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.check_expr(&args[0], None, ctx)?;
                return Some(Type::Void);
            }
            "len" => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'len' membutuhkan 1 argumen, ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let t = self.check_expr(&args[0], None, ctx)?;
                if matches!(
                    t,
                    Type::List(_) | Type::Str | Type::Map(_, _) | Type::Chan(_) | Type::Bytes
                ) {
                    return Some(Type::I64);
                }
                self.error(
                    codes::E0306_TYPE_MISMATCH,
                    args[0].span,
                    format!(
                        "'len' mengharapkan 'list[...]', 'map[...]', 'chan[...]', 'Bytes', atau 'str', ditemukan {}",
                        t
                    ),
                    None,
                );
                return None;
            }
            "str" => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'str' membutuhkan 1 argumen, ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.check_expr(&args[0], None, ctx)?;
                return Some(Type::Str);
            }
            "int" => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'int' membutuhkan 1 argumen, ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let t = self.check_expr(&args[0], None, ctx)?;
                if matches!(t, Type::I64 | Type::F32 | Type::F64 | Type::Str | Type::Bool) {
                    return Some(Type::I64);
                }
                self.error(
                    codes::E0306_TYPE_MISMATCH,
                    args[0].span,
                    format!("'int' tidak mendukung konversi dari {}", t),
                    None,
                );
                return None;
            }
            "float" => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'float' membutuhkan 1 argumen, ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let t = self.check_expr(&args[0], None, ctx)?;
                if matches!(t, Type::I64 | Type::F32 | Type::F64 | Type::Str) {
                    return Some(Type::F32);
                }
                self.error(
                    codes::E0306_TYPE_MISMATCH,
                    args[0].span,
                    format!("'float' tidak mendukung konversi dari {}", t),
                    None,
                );
                return None;
            }
            "f64" => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'f64' membutuhkan 1 argumen, ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let t = self.check_expr(&args[0], None, ctx)?;
                if matches!(t, Type::I64 | Type::F32 | Type::F64 | Type::Str) {
                    return Some(Type::F64);
                }
                self.error(
                    codes::E0306_TYPE_MISMATCH,
                    args[0].span,
                    format!("'f64' tidak mendukung konversi dari {}", t),
                    None,
                );
                return None;
            }
            "assert" => {
                if args.len() != 1 && args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'assert' membutuhkan 1 atau 2 argumen (cond, [msg]), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                let ct = self.check_expr(&args[0], Some(&Type::Bool), ctx)?;
                if ct != Type::Bool {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[0].span,
                        format!("'assert' mengharapkan kondisi bertipe 'bool', ditemukan {}", ct),
                        None,
                    );
                    return None;
                }
                if args.len() == 2 {
                    let mt = self.check_expr(&args[1], Some(&Type::Str), ctx)?;
                    if mt != Type::Str {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[1].span,
                            format!("pesan 'assert' harus bertipe 'str', ditemukan {}", mt),
                            None,
                        );
                        return None;
                    }
                }
                return Some(Type::Void);
            }
            "assert_eq" => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'assert_eq' membutuhkan 2 argumen (left, right), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                let lt = self.check_expr(&args[0], None, ctx)?;
                let rt = self.check_expr(&args[1], Some(&lt), ctx)?;
                if matches!(
                    lt,
                    Type::Void | Type::Task(_) | Type::Request | Type::Response | Type::Error
                ) {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[0].span,
                        format!("'assert_eq' tidak mendukung perbandingan tipe {}", lt),
                        None,
                    );
                    return None;
                }
                if lt != rt {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        span,
                        format!(
                            "'assert_eq' membutuhkan dua nilai bertipe identik, ditemukan {} dan {}",
                            lt, rt
                        ),
                        None,
                    );
                    return None;
                }
                return Some(Type::Void);
            }
            "assert_near" => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'assert_near' membutuhkan 3 argumen (a, b, tol), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                let at = self.check_expr(&args[0], Some(&Type::F32), ctx)?;
                let bt = self.check_expr(&args[1], Some(&Type::F32), ctx)?;
                let tt = self.check_expr(&args[2], Some(&Type::F32), ctx)?;
                for (t, sp, label) in [
                    (at, args[0].span, "argumen ke-1"),
                    (bt, args[1].span, "argumen ke-2"),
                    (tt, args[2].span, "toleransi"),
                ] {
                    if t != Type::F32 {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            sp,
                            format!("{} 'assert_near' harus bertipe 'f32', ditemukan {}", label, t),
                            None,
                        );
                        return None;
                    }
                }
                return Some(Type::Void);
            }
            "append" => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'append' membutuhkan 2 argumen (list, item), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let list_ty = self.check_expr(&args[0], None, ctx)?;
                if let Type::List(elem) = &list_ty {
                    if let Some(item_ty) = self.check_expr(&args[1], Some(elem), ctx) {
                        if item_ty != **elem {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                args[1].span,
                                format!("tipe elemen 'append' tidak cocok: mengharapkan {}, ditemukan {}", elem, item_ty),
                                None,
                            );
                        }
                    }
                    return Some(list_ty);
                }
                self.error(
                    codes::E0306_TYPE_MISMATCH,
                    args[0].span,
                    format!("argumen pertama 'append' harus bertipe list, ditemukan {}", list_ty),
                    None,
                );
                return None;
            }
            "join" => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'join' membutuhkan 1 argumen Task[T], ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let t = self.check_expr(&args[0], None, ctx)?;
                if let Type::Task(inner) = t {
                    return Some(*inner);
                }
                self.error(
                    codes::E0306_TYPE_MISMATCH,
                    args[0].span,
                    format!("'join' mengharapkan 'Task[T]', ditemukan {}", t),
                    None,
                );
                return None;
            }
            "chan" => {
                if args.len() > 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'chan' menerima 0 atau 1 argumen ([cap: i64]), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                if args.len() == 1 {
                    self.expect_arg_type(&args[0], &Type::I64, "kapasitas 'chan'", ctx);
                }
                if let Some(Type::Chan(inner)) = expected {
                    return Some(Type::Chan(inner.clone()));
                }
                self.error(
                    codes::E0306_TYPE_MISMATCH,
                    span,
                    "tidak dapat menyimpulkan tipe elemen 'chan(...)'; tambahkan anotasi 'chan[T]' (mis. 'let ch: chan[i64] = chan()') atau gunakan 'chan.new(T)'",
                    None,
                );
                return None;
            }
            "zeros" | "ones" | "rand" => {
                if args.is_empty() {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'{}' membutuhkan minimal 1 dimensi", fn_name),
                        None,
                    );
                    return None;
                }
                let mut lit_dims = Vec::with_capacity(args.len());
                let mut all_literal = true;
                for arg in args {
                    if let ExprKind::Unary {
                        op: UnaryOp::Neg,
                        expr: inner,
                    } = &arg.kind
                    {
                        if matches!(inner.kind, ExprKind::IntLit(_)) {
                            self.error(
                                codes::E0311_INVALID_CALL,
                                arg.span,
                                "dimensi tensor tidak boleh negatif",
                                None,
                            );
                            return None;
                        }
                    }
                    let at = self.check_expr(arg, Some(&Type::I64), ctx)?;
                    if at != Type::I64 {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            arg.span,
                            format!("argumen dimensi '{}' harus bertipe 'i64', ditemukan {}", fn_name, at),
                            None,
                        );
                        return None;
                    }
                    if let ExprKind::IntLit(n) = arg.kind {
                        if n < 0 {
                            self.error(
                                codes::E0311_INVALID_CALL,
                                arg.span,
                                "dimensi tensor tidak boleh negatif",
                                None,
                            );
                            return None;
                        }
                        lit_dims.push(Dim::Lit(n as usize));
                    } else {
                        all_literal = false;
                    }
                }
                if all_literal {
                    return Some(Type::Tensor(lit_dims));
                } else {
                    return Some(Type::UncheckedTensor {
                        rank: Some(args.len()),
                        source: fn_name.clone(),
                    });
                }
            }
            "relu" | "exp" | "log" | "sigmoid" | "silu" | "tanh" => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'{}' membutuhkan 1 argumen tensor, ditemukan {}",
                            fn_name,
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                let t = self.check_expr(&args[0], None, ctx)?;
                if matches!(t, Type::Tensor(_)) {
                    return Some(t);
                }
                self.error(
                    codes::E0306_TYPE_MISMATCH,
                    args[0].span,
                    format!("'{}' mengharapkan tensor f32[...], ditemukan {}", fn_name, t),
                    None,
                );
                return None;
            }
            "rmsnorm" => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'rmsnorm' membutuhkan 3 argumen (x, weight, eps), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                let xt = self.check_expr(&args[0], None, ctx)?;
                let wt = self.check_expr(&args[1], None, ctx)?;
                let et = self.check_expr(&args[2], Some(&Type::F32), ctx)?;
                let x_dims = match &xt {
                    Type::Tensor(d) if d.len() == 1 || d.len() == 2 => d,
                    Type::Tensor(d) => {
                        self.shape_error(
                            codes::E0302_BROADCAST_SHAPE,
                            args[0].span,
                            format!(
                                "'rmsnorm' hanya mendukung tensor 1D atau 2D, ditemukan rank {}",
                                d.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    other => {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[0].span,
                            format!("'rmsnorm' mengharapkan tensor x 1D/2D, ditemukan {}", other),
                            None,
                        );
                        return None;
                    }
                };
                let w_dims = match &wt {
                    Type::Tensor(d) if d.len() == 1 => d,
                    Type::Tensor(d) => {
                        self.shape_error(
                            codes::E0302_BROADCAST_SHAPE,
                            args[1].span,
                            format!(
                                "'rmsnorm' mengharapkan weight 1D f32[D], ditemukan rank {}",
                                d.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    other => {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[1].span,
                            format!("'rmsnorm' mengharapkan weight 1D f32[D], ditemukan {}", other),
                            None,
                        );
                        return None;
                    }
                };
                let d_last = x_dims.last()?;
                if !self.check_dim_eq(span, "rmsnorm", d_last, &w_dims[0]) {
                    return None;
                }
                if et != Type::F32 {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[2].span,
                        format!("'rmsnorm' mengharapkan eps bertipe f32, ditemukan {}", et),
                        None,
                    );
                    return None;
                }
                return Some(xt);
            }
            "embed" => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'embed' membutuhkan 2 argumen (table, token_id), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                let tt = self.check_expr(&args[0], None, ctx)?;
                let it = self.check_expr(&args[1], Some(&Type::I64), ctx)?;
                let t_dims = match &tt {
                    Type::Tensor(d) if d.len() == 2 => d,
                    Type::Tensor(d) => {
                        self.shape_error(
                            codes::E0302_BROADCAST_SHAPE,
                            args[0].span,
                            format!(
                                "'embed' mengharapkan tabel 2D f32[Vocab, D], ditemukan rank {}",
                                d.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    other => {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[0].span,
                            format!("'embed' mengharapkan tabel f32[Vocab, D], ditemukan {}", other),
                            None,
                        );
                        return None;
                    }
                };
                if it != Type::I64 {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[1].span,
                        format!("'embed' mengharapkan token_id bertipe i64, ditemukan {}", it),
                        None,
                    );
                    return None;
                }
                return Some(Type::Tensor(vec![t_dims[1].clone()]));
            }
            "rope" => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'rope' membutuhkan 3 argumen (x, pos, theta_base), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                let xt = self.check_expr(&args[0], None, ctx)?;
                let pt = self.check_expr(&args[1], Some(&Type::I64), ctx)?;
                let th = self.check_expr(&args[2], Some(&Type::F32), ctx)?;
                let x_dims = match &xt {
                    Type::Tensor(d) if d.len() == 1 || d.len() == 2 => d,
                    Type::Tensor(d) => {
                        self.shape_error(
                            codes::E0302_BROADCAST_SHAPE,
                            args[0].span,
                            format!(
                                "'rope' hanya mendukung tensor 1D atau 2D, ditemukan rank {}",
                                d.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    other => {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[0].span,
                            format!("'rope' mengharapkan tensor x 1D/2D, ditemukan {}", other),
                            None,
                        );
                        return None;
                    }
                };
                if let Some(Dim::Lit(d)) = x_dims.last() {
                    if *d == 0 || *d % 2 != 0 {
                        self.shape_error(
                            codes::E0302_BROADCAST_SHAPE,
                            args[0].span,
                            format!("'rope' membutuhkan dimensi fitur terakhir D genap (> 0), ditemukan {}", d),
                            None,
                        );
                        return None;
                    }
                }
                if pt != Type::I64 {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[1].span,
                        format!("'rope' mengharapkan pos bertipe i64, ditemukan {}", pt),
                        None,
                    );
                    return None;
                }
                if th != Type::F32 {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[2].span,
                        format!("'rope' mengharapkan theta_base bertipe f32, ditemukan {}", th),
                        None,
                    );
                    return None;
                }
                return Some(xt);
            }
            "cache_write" => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'cache_write' membutuhkan 3 argumen (cache, pos, row), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                let ct = self.check_expr(&args[0], None, ctx)?;
                let pt = self.check_expr(&args[1], Some(&Type::I64), ctx)?;
                let rt = self.check_expr(&args[2], None, ctx)?;
                let c_dims = match &ct {
                    Type::Tensor(d) if d.len() == 2 => d,
                    Type::Tensor(d) => {
                        self.shape_error(
                            codes::E0302_BROADCAST_SHAPE,
                            args[0].span,
                            format!(
                                "'cache_write' mengharapkan cache 2D f32[MaxSeq, D], ditemukan rank {}",
                                d.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    other => {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[0].span,
                            format!("'cache_write' mengharapkan cache 2D, ditemukan {}", other),
                            None,
                        );
                        return None;
                    }
                };
                if pt != Type::I64 {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[1].span,
                        format!("'cache_write' mengharapkan pos bertipe i64, ditemukan {}", pt),
                        None,
                    );
                    return None;
                }
                let r_dims = match &rt {
                    Type::Tensor(d) if d.len() == 1 => d,
                    Type::Tensor(d) => {
                        self.shape_error(
                            codes::E0302_BROADCAST_SHAPE,
                            args[2].span,
                            format!(
                                "'cache_write' mengharapkan row 1D f32[D], ditemukan rank {}",
                                d.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    other => {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[2].span,
                            format!("'cache_write' mengharapkan row 1D f32[D], ditemukan {}", other),
                            None,
                        );
                        return None;
                    }
                };
                if !self.check_dim_eq(span, "cache_write", &c_dims[1], &r_dims[0]) {
                    return None;
                }
                return Some(ct);
            }
            "kv_attention" => {
                if args.len() != 4 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'kv_attention' membutuhkan 4 argumen (q, k_cache, v_cache, kv_len), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                let qt = self.check_expr(&args[0], None, ctx)?;
                let kt = self.check_expr(&args[1], None, ctx)?;
                let vt = self.check_expr(&args[2], None, ctx)?;
                let lt = self.check_expr(&args[3], Some(&Type::I64), ctx)?;
                let q_dims = match &qt {
                    Type::Tensor(d) if d.len() == 1 || d.len() == 2 => d,
                    Type::Tensor(d) => {
                        self.shape_error(
                            codes::E0302_BROADCAST_SHAPE,
                            args[0].span,
                            format!(
                                "'kv_attention' mengharapkan q 1D atau 2D, ditemukan rank {}",
                                d.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    other => {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[0].span,
                            format!("'kv_attention' mengharapkan tensor q, ditemukan {}", other),
                            None,
                        );
                        return None;
                    }
                };
                let (k_dims, v_dims) = match (&kt, &vt) {
                    (Type::Tensor(kd), Type::Tensor(vd)) if kd.len() == 2 && vd.len() == 2 => (kd, vd),
                    _ => {
                        self.shape_error(
                            codes::E0302_BROADCAST_SHAPE,
                            span,
                            format!(
                                "'kv_attention' mengharapkan k_cache dan v_cache 2D [MaxSeq, D], ditemukan {} dan {}",
                                kt, vt
                            ),
                            None,
                        );
                        return None;
                    }
                };
                let q_last = q_dims.last()?;
                if !self.check_dim_eq(span, "kv_attention", &k_dims[0], &v_dims[0])
                    || !self.check_dim_eq(span, "kv_attention", &k_dims[1], &v_dims[1])
                    || !self.check_dim_eq(span, "kv_attention", q_last, &k_dims[1])
                {
                    return None;
                }
                if lt != Type::I64 {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[3].span,
                        format!("'kv_attention' mengharapkan kv_len bertipe i64, ditemukan {}", lt),
                        None,
                    );
                    return None;
                }
                return Some(qt);
            }
            "causal_attention" => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'causal_attention' membutuhkan 3 argumen (q, k, v), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                let qt = self.check_expr(&args[0], None, ctx)?;
                let kt = self.check_expr(&args[1], None, ctx)?;
                let vt = self.check_expr(&args[2], None, ctx)?;
                let (q_dims, k_dims, v_dims) = match (&qt, &kt, &vt) {
                    (Type::Tensor(qd), Type::Tensor(kd), Type::Tensor(vd))
                        if qd.len() == 2 && kd.len() == 2 && vd.len() == 2 =>
                    {
                        (qd, kd, vd)
                    }
                    _ => {
                        self.shape_error(
                            codes::E0302_BROADCAST_SHAPE,
                            span,
                            format!(
                                "'causal_attention' mengharapkan q, k, v tensor 2D [S, D], ditemukan {}, {}, {}",
                                qt, kt, vt
                            ),
                            None,
                        );
                        return None;
                    }
                };
                if !self.check_dim_eq(span, "causal_attention", &q_dims[0], &k_dims[0])
                    || !self.check_dim_eq(span, "causal_attention", &q_dims[1], &k_dims[1])
                    || !self.check_dim_eq(span, "causal_attention", &q_dims[0], &v_dims[0])
                    || !self.check_dim_eq(span, "causal_attention", &q_dims[1], &v_dims[1])
                {
                    return None;
                }
                return Some(qt);
            }
            "transpose" => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'transpose' membutuhkan 1 argumen tensor 2D, ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let t = self.check_expr(&args[0], None, ctx)?;
                match t {
                    Type::Tensor(dims) if dims.len() == 2 => {
                        return Some(Type::Tensor(vec![dims[1].clone(), dims[0].clone()]));
                    }
                    Type::Tensor(dims) => {
                        self.shape_error(
                            codes::E0301_MATMUL_SHAPE,
                            args[0].span,
                            format!(
                                "'transpose' hanya mendukung tensor 2D [M, N], ditemukan {} (rank {})",
                                format_shape(&dims),
                                dims.len()
                            ),
                            Some("berikan tensor 2D seperti f32[M, N] ke 'transpose'".to_string()),
                        );
                        return None;
                    }
                    other => {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[0].span,
                            format!("'transpose' mengharapkan tensor f32[M, N], ditemukan {}", other),
                            None,
                        );
                        return None;
                    }
                }
            }
            "reshape" => {
                if args.len() < 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'reshape' membutuhkan minimal 2 argumen (tensor, d1, ...), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let t = self.check_expr(&args[0], None, ctx)?;
                let Type::Tensor(src_dims) = t else {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[0].span,
                        format!("'reshape' mengharapkan tensor, ditemukan {}", t),
                        None,
                    );
                    return None;
                };
                let mut dst_dims = Vec::with_capacity(args.len() - 1);
                let mut dst_lits = Vec::with_capacity(args.len() - 1);
                let mut all_dst_lit = true;
                for (idx, arg) in args[1..].iter().enumerate() {
                    let dt = self.check_expr(arg, Some(&Type::I64), ctx)?;
                    if dt != Type::I64 {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            arg.span,
                            format!("dimensi reshape harus bertipe i64, ditemukan {}", dt),
                            None,
                        );
                        return None;
                    }
                    if let ExprKind::IntLit(n) = arg.kind {
                        if n <= 0 {
                            self.shape_error(
                                codes::E0302_BROADCAST_SHAPE,
                                arg.span,
                                format!("dimensi reshape harus > 0, ditemukan {}", n),
                                None,
                            );
                            return None;
                        }
                        dst_dims.push(Dim::Lit(n as usize));
                        dst_lits.push(n as usize);
                    } else {
                        all_dst_lit = false;
                        dst_dims.push(Dim::Runtime(format!("_reshape_{}", idx)));
                    }
                }
                if all_dst_lit && src_dims.iter().all(|d| matches!(d, Dim::Lit(_))) {
                    let src_prod: usize = src_dims
                        .iter()
                        .map(|d| match d {
                            Dim::Lit(n) => *n,
                            _ => 1,
                        })
                        .product();
                    let dst_prod: usize = dst_lits.iter().product();
                    if src_prod != dst_prod {
                        self.shape_error(
                            codes::E0302_BROADCAST_SHAPE,
                            span,
                            format!(
                                "'reshape' jumlah elemen tidak cocok: {} ({}) != {} ({})",
                                format_shape(&src_dims),
                                src_prod,
                                format_shape(&dst_dims),
                                dst_prod
                            ),
                            None,
                        );
                        return None;
                    }
                }
                return Some(Type::Tensor(dst_dims));
            }
            "permute" => {
                if args.len() < 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'permute' membutuhkan tensor dan daftar sumbu, ditemukan {} argumen", args.len()),
                        None,
                    );
                    return None;
                }
                let t = self.check_expr(&args[0], None, ctx)?;
                let Type::Tensor(src_dims) = t else {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[0].span,
                        format!("'permute' mengharapkan tensor, ditemukan {}", t),
                        None,
                    );
                    return None;
                };
                let rank = src_dims.len();
                if args.len() != 1 + rank {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'permute' untuk tensor rank {} membutuhkan {} argumen, ditemukan {}", rank, 1 + rank, args.len()),
                        None,
                    );
                    return None;
                }
                let mut axes = Vec::with_capacity(rank);
                let mut seen = vec![false; rank];
                for arg in &args[1..] {
                    let dt = self.check_expr(arg, Some(&Type::I64), ctx)?;
                    if dt != Type::I64 {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            arg.span,
                            format!("sumbu permute harus i64, ditemukan {}", dt),
                            None,
                        );
                        return None;
                    }
                    let ExprKind::IntLit(ax) = arg.kind else {
                        self.shape_error(
                            codes::E0302_BROADCAST_SHAPE,
                            arg.span,
                            "sumbu 'permute' harus berupa literal integer agar shape output dapat diverifikasi compile-time".to_string(),
                            None,
                        );
                        return None;
                    };
                    if ax < 0 || (ax as usize) >= rank || seen[ax as usize] {
                        self.shape_error(
                            codes::E0302_BROADCAST_SHAPE,
                            arg.span,
                            format!("sumbu 'permute' {} tidak valid atau duplikat untuk rank {}", ax, rank),
                            None,
                        );
                        return None;
                    }
                    seen[ax as usize] = true;
                    axes.push(ax as usize);
                }
                let out_dims = axes.iter().map(|&ax| src_dims[ax].clone()).collect();
                return Some(Type::Tensor(out_dims));
            }
            "concat" => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'concat' membutuhkan 3 argumen (a, b, axis), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let ta = self.check_expr(&args[0], None, ctx)?;
                let tb = self.check_expr(&args[1], None, ctx)?;
                let tax = self.check_expr(&args[2], Some(&Type::I64), ctx)?;
                if tax != Type::I64 {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[2].span,
                        format!("axis 'concat' harus i64, ditemukan {}", tax),
                        None,
                    );
                    return None;
                }
                let (Type::Tensor(da), Type::Tensor(db)) = (ta, tb) else {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        span,
                        "'concat' mengharapkan dua argumen tensor".to_string(),
                        None,
                    );
                    return None;
                };
                if da.len() != db.len() {
                    self.shape_error(
                        codes::E0302_BROADCAST_SHAPE,
                        span,
                        format!("'concat' membutuhkan rank yang sama: {} vs {}", format_shape(&da), format_shape(&db)),
                        None,
                    );
                    return None;
                }
                let ExprKind::IntLit(ax) = args[2].kind else {
                    self.shape_error(
                        codes::E0302_BROADCAST_SHAPE,
                        args[2].span,
                        "axis 'concat' harus literal integer untuk verifikasi shape compile-time".to_string(),
                        None,
                    );
                    return None;
                };
                if ax < 0 || (ax as usize) >= da.len() {
                    self.shape_error(
                        codes::E0302_BROADCAST_SHAPE,
                        args[2].span,
                        format!("axis 'concat' {} di luar rank {}", ax, da.len()),
                        None,
                    );
                    return None;
                }
                let ax = ax as usize;
                let mut out_dims = Vec::with_capacity(da.len());
                for d in 0..da.len() {
                    if d == ax {
                        let sum_dim = match (&da[d], &db[d]) {
                            (Dim::Lit(x), Dim::Lit(y)) => Dim::Lit(x + y),
                            _ => Dim::bin_op(crate::ast::DimOp::Add, da[d].clone(), db[d].clone()),
                        };
                        out_dims.push(sum_dim);
                    } else {
                        if da[d] != db[d] {
                            self.shape_error(
                                codes::E0302_BROADCAST_SHAPE,
                                span,
                                format!("dimensi sumbu {} 'concat' tidak cocok: {} vs {}", d, da[d], db[d]),
                                None,
                            );
                            return None;
                        }
                        out_dims.push(da[d].clone());
                    }
                }
                return Some(Type::Tensor(out_dims));
            }
            "split" => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'split' membutuhkan 3 argumen (tensor, axis, chunks), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let t = self.check_expr(&args[0], None, ctx)?;
                let tax = self.check_expr(&args[1], Some(&Type::I64), ctx)?;
                let tch = self.check_expr(&args[2], Some(&Type::I64), ctx)?;
                if tax != Type::I64 || tch != Type::I64 {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        span,
                        "'split' mengharapkan axis dan chunks bertipe i64".to_string(),
                        None,
                    );
                    return None;
                }
                let Type::Tensor(dims) = t else {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[0].span,
                        format!("'split' mengharapkan tensor, ditemukan {}", t),
                        None,
                    );
                    return None;
                };
                let (ExprKind::IntLit(ax), ExprKind::IntLit(ch)) = (&args[1].kind, &args[2].kind) else {
                    self.shape_error(
                        codes::E0302_BROADCAST_SHAPE,
                        span,
                        "'split' axis dan chunks harus literal integer".to_string(),
                        None,
                    );
                    return None;
                };
                if *ax < 0 || (*ax as usize) >= dims.len() || *ch <= 0 {
                    self.shape_error(
                        codes::E0302_BROADCAST_SHAPE,
                        span,
                        format!("argumen 'split' tidak valid: axis={}, chunks={} untuk rank {}", ax, ch, dims.len()),
                        None,
                    );
                    return None;
                }
                let ax = *ax as usize;
                let ch = *ch as usize;
                let mut out_dims = dims.clone();
                out_dims[ax] = match &dims[ax] {
                    Dim::Lit(d) => {
                        if d % ch != 0 {
                            self.shape_error(
                                codes::E0302_BROADCAST_SHAPE,
                                span,
                                format!("dimensi sumbu {} ({}) tidak habis dibagi {}", ax, d, ch),
                                None,
                            );
                            return None;
                        }
                        Dim::Lit(d / ch)
                    }
                    other => Dim::bin_op(crate::ast::DimOp::Div, other.clone(), Dim::Lit(ch)),
                };
                return Some(Type::List(Box::new(Type::Tensor(out_dims))));
            }
            "softmax" => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'softmax' membutuhkan 1 argumen tensor, ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let t = self.check_expr(&args[0], None, ctx)?;
                match &t {
                    Type::Tensor(dims) if dims.len() == 1 || dims.len() == 2 => return Some(t),
                    Type::Tensor(dims) => {
                        self.shape_error(
                            codes::E0302_BROADCAST_SHAPE,
                            args[0].span,
                            format!(
                                "'softmax' hanya mendukung tensor 1D atau 2D, ditemukan rank {}",
                                dims.len()
                            ),
                            None,
                        );
                        return None;
                    }
                    other => {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[0].span,
                            format!("'softmax' mengharapkan tensor f32[...], ditemukan {}", other),
                            None,
                        );
                        return None;
                    }
                }
            }
            "argmax" => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'argmax' membutuhkan 1 argumen tensor, ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let t = self.check_expr(&args[0], None, ctx)?;
                if matches!(t, Type::Tensor(_)) {
                    return Some(Type::I64);
                }
                self.error(
                    codes::E0306_TYPE_MISMATCH,
                    args[0].span,
                    format!("'argmax' mengharapkan tensor f32[...], ditemukan {}", t),
                    None,
                );
                return None;
            }
            "l2_norm" => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'l2_norm' membutuhkan 1 argumen tensor, ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let t = self.check_expr(&args[0], None, ctx)?;
                match t {
                    Type::Tensor(dims) if dims.len() == 1 => return Some(Type::F32),
                    Type::Tensor(dims) if dims.len() == 2 => {
                        return Some(Type::Tensor(vec![dims[0].clone()]))
                    }
                    other => {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[0].span,
                            format!("'l2_norm' mengharapkan tensor 1D atau 2D f32[...], ditemukan {}", other),
                            None,
                        );
                        return None;
                    }
                }
            }
            "cosine_sim" => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'cosine_sim' membutuhkan 2 argumen tensor, ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                let lt = self.check_expr(&args[0], None, ctx)?;
                let rt = self.check_expr(&args[1], None, ctx)?;
                match (lt, rt) {
                    (Type::Tensor(ld), Type::Tensor(rd)) => match (ld.as_slice(), rd.as_slice()) {
                        ([d1], [d2]) => {
                            self.check_dim_eq(span, "cosine_sim", d1, d2);
                            return Some(Type::F32);
                        }
                        ([n, d1], [d2]) => {
                            self.check_dim_eq(span, "cosine_sim", d1, d2);
                            return Some(Type::Tensor(vec![n.clone()]));
                        }
                        ([m, d1], [n, d2]) => {
                            self.check_dim_eq(span, "cosine_sim", d1, d2);
                            return Some(Type::Tensor(vec![m.clone(), n.clone()]));
                        }
                        _ => {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                span,
                                format!(
                                    "'cosine_sim' hanya mendukung pasangan 1D/1D, 2D/1D, atau 2D/2D, ditemukan {} dan {}",
                                    format_shape(&ld),
                                    format_shape(&rd)
                                ),
                                None,
                            );
                            return None;
                        }
                    },
                    (l, r) => {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            span,
                            format!("'cosine_sim' mengharapkan dua tensor f32[...], ditemukan {} dan {}", l, r),
                            None,
                        );
                        return None;
                    }
                }
            }
            "topk" => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'topk' membutuhkan 2 argumen (scores: f32[N], k: i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let st = self.check_expr(&args[0], None, ctx)?;
                let kt = self.check_expr(&args[1], Some(&Type::I64), ctx)?;
                match st {
                    Type::Tensor(dims) if dims.len() == 1 => {}
                    other => {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[0].span,
                            format!("argumen pertama 'topk' harus tensor 1D f32[N], ditemukan {}", other),
                            None,
                        );
                        return None;
                    }
                }
                if kt != Type::I64 {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[1].span,
                        format!("argumen 'k' pada 'topk' harus 'i64', ditemukan {}", kt),
                        None,
                    );
                    return None;
                }
                return Some(Type::List(Box::new(Type::I64)));
            }
            "sum" | "mean" => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'{}' membutuhkan 1 argumen tensor, ditemukan {}", fn_name, args.len()),
                        None,
                    );
                    return None;
                }
                let t = self.check_expr(&args[0], None, ctx)?;
                if matches!(t, Type::Tensor(_)) {
                    return Some(Type::F32);
                }
                self.error(
                    codes::E0306_TYPE_MISMATCH,
                    args[0].span,
                    format!("'{}' mengharapkan tensor f32[...], ditemukan {}", fn_name, t),
                    None,
                );
                return None;
            }
            "mse_loss" | "cross_entropy" => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'{}' membutuhkan 2 argumen tensor, ditemukan {}",
                            fn_name,
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                let lt = self.check_expr(&args[0], None, ctx)?;
                let rt = self.check_expr(&args[1], Some(&lt), ctx)?;
                match (&lt, &rt) {
                    (Type::Tensor(ld), Type::Tensor(rd)) => {
                        if fn_name == "cross_entropy" && (ld.len() != 2 || rd.len() != 2) {
                            self.shape_error(
                                codes::E0302_BROADCAST_SHAPE,
                                span,
                                format!(
                                    "'cross_entropy' mengharapkan tensor 2D [Batch, Classes], ditemukan {} dan {}",
                                    lt, rt
                                ),
                                None,
                            );
                            return None;
                        }
                        if ld != rd {
                            self.shape_error(
                                codes::E0302_BROADCAST_SHAPE,
                                span,
                                format!(
                                    "'{}' membutuhkan shape yang persis sama, ditemukan {} dan {}",
                                    fn_name, lt, rt
                                ),
                                Some("pastikan shape prediksi dan target identik".to_string()),
                            );
                            return None;
                        }
                        return Some(Type::F32);
                    }
                    _ => {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            span,
                            format!(
                                "'{}' mengharapkan dua tensor f32[...], ditemukan {} dan {}",
                                fn_name, lt, rt
                            ),
                            None,
                        );
                        return None;
                    }
                }
            }
            "env" => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'env' membutuhkan 1 argumen nama variabel (str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let t = self.check_expr(&args[0], Some(&Type::Str), ctx)?;
                if t != Type::Str {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[0].span,
                        format!("nama env var harus bertipe 'str', ditemukan {}", t),
                        None,
                    );
                    return None;
                }
                return Some(Type::Str);
            }
            _ => {}
        }

        let Some(sig) = self.functions.get(fn_name).cloned() else {
            self.error(
                codes::E0307_UNDEFINED_SYMBOL,
                callee.span,
                format!("fungsi '{}' tidak ditemukan", fn_name),
                None,
            );
            return None;
        };

        self.check_user_fn_sig_call(fn_name, &sig, None, args, span, ctx)
    }

    pub(super) fn check_user_fn_sig_call(
        &mut self,
        fn_label: &str,
        sig: &FnSig,
        receiver: Option<(&Type, Span)>,
        args: &[Expr],
        span: Span,
        ctx: &mut FnCtx,
    ) -> Option<Type> {
        let receiver_count = usize::from(receiver.is_some());
        let expected_user_args = sig.params.len().saturating_sub(receiver_count);
        if args.len() != expected_user_args {
            self.error(
                codes::E0311_INVALID_CALL,
                span,
                format!(
                    "'{}' membutuhkan {} argumen, tetapi diberi {}",
                    fn_label, expected_user_args, args.len()
                ),
                None,
            );
            return None;
        }

        let mut arg_entries: Vec<(&str, &Type, Option<Type>, Span)> =
            Vec::with_capacity(sig.params.len());
        let mut param_iter = sig.params.iter();
        if let Some((recv_ty, recv_span)) = receiver {
            if let Some((pname, pty)) = param_iter.next() {
                arg_entries.push((pname.as_str(), pty, Some(recv_ty.clone()), recv_span));
            }
        }
        for ((pname, pty), arg_expr) in param_iter.zip(args.iter()) {
            let arg_ty = self.check_expr(arg_expr, Some(pty), ctx);
            arg_entries.push((pname.as_str(), pty, arg_ty, arg_expr.span));
        }
        let mut sym_bindings: HashMap<String, Dim> = HashMap::new();
        self.unify_call_args_two_pass(fn_label, &arg_entries, &mut sym_bindings);

        Some(Self::substitute_type(&sig.return_type, &sym_bindings))
    }

}
