// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use crate::ast::*;
use crate::diagnostic::codes;
use crate::span::Span;
use crate::types::Type;

use super::{Checker, FnCtx};

impl<'a> Checker<'a> {
    pub(super) fn check_namespace_call(
        &mut self,
        ns: &str,
        method: &str,
        args: &[Expr],
        span: Span,
        field_span: Span,
        ctx: &mut FnCtx,
    ) -> Option<Type> {
        match (ns, method) {
            ("llm", "ask") => match args.len() {
                1 => {
                    let pt = self.check_expr(&args[0], Some(&Type::Str), ctx)?;
                    if pt != Type::Str {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[0].span,
                            format!("prompt 'llm.ask' harus bertipe 'str', ditemukan {}", pt),
                            None,
                        );
                        return None;
                    }
                    Some(Type::Str)
                }
                2 => {
                    let pt = self.check_expr(&args[0], Some(&Type::Str), ctx)?;
                    if pt != Type::Str {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[0].span,
                            format!("prompt 'llm.ask' harus bertipe 'str', ditemukan {}", pt),
                            None,
                        );
                        return None;
                    }
                    let ExprKind::Ident(schema_name) = &args[1].kind else {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[1].span,
                            "argumen kedua 'llm.ask' harus berupa nama schema",
                            Some("contoh: `llm.ask(\"prompt\", Answer)`".to_string()),
                        );
                        return None;
                    };
                    if self.schemas.contains_key(schema_name) {
                        Some(Type::Schema(schema_name.clone()))
                    } else {
                        self.error(
                            codes::E0307_UNDEFINED_SYMBOL,
                            args[1].span,
                            format!("schema '{}' tidak ditemukan", schema_name),
                            None,
                        );
                        None
                    }
                }
                n => {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'llm.ask' menerima 1 atau 2 argumen, ditemukan {}", n),
                        None,
                    );
                    None
                }
            },
            ("llm", "stream") => match args.len() {
                1 => {
                    self.expect_arg_type(&args[0], &Type::Str, "prompt 'llm.stream'", ctx);
                    Some(Type::Str)
                }
                2 => {
                    self.expect_arg_type(&args[0], &Type::Str, "prompt 'llm.stream'", ctx);
                    let ExprKind::Ident(cb_name) = &args[1].kind else {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[1].span,
                            "argumen kedua 'llm.stream' harus berupa nama fungsi callback",
                            Some("contoh callback: fn on_chunk(chunk: str) { ... }".to_string()),
                        );
                        return None;
                    };
                    let Some(sig) = self.functions.get(cb_name).cloned() else {
                        self.error(
                            codes::E0307_UNDEFINED_SYMBOL,
                            args[1].span,
                            format!("fungsi callback '{}' tidak ditemukan", cb_name),
                            None,
                        );
                        return None;
                    };
                    if sig.params.len() != 1
                        || sig.params[0].1 != Type::Str
                        || sig.return_type != Type::Void
                    {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[1].span,
                            format!(
                                "signature callback '{}' tidak cocok untuk 'llm.stream'",
                                cb_name
                            ),
                            Some("callback llm.stream harus bertanda tangan: fn on_chunk(chunk: str)".to_string()),
                        );
                        return None;
                    }
                    Some(Type::Str)
                }
                n => {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'llm.stream' menerima 1 atau 2 argumen, ditemukan {}", n),
                        None,
                    );
                    None
                }
            },
            ("llm", "embed") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'llm.embed' membutuhkan 1 argumen list[str], ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let expected = Type::List(Box::new(Type::Str));
                let at = self.check_expr(&args[0], Some(&expected), ctx)?;
                if at != expected {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[0].span,
                        format!("'llm.embed' mengharapkan 'list[str]', ditemukan {}", at),
                        None,
                    );
                    return None;
                }
                Some(Type::UncheckedTensor {
                    rank: Some(2),
                    source: "llm.embed".to_string(),
                })
            }
            ("llm", "embed_one") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'llm.embed_one' membutuhkan 1 argumen str, ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let at = self.check_expr(&args[0], Some(&Type::Str), ctx)?;
                if at != Type::Str {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[0].span,
                        format!("'llm.embed_one' mengharapkan 'str', ditemukan {}", at),
                        None,
                    );
                    return None;
                }
                Some(Type::UncheckedTensor {
                    rank: Some(1),
                    source: "llm.embed_one".to_string(),
                })
            }
            ("llm", "chat") => {
                if !(1..=3).contains(&args.len()) {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'llm.chat' membutuhkan 1 sampai 3 argumen (messages: list[map[str, str]], [tools: list[map[str, str]]], [options: map[str, str]]), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                let str_map = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                let str_map_list = Type::List(Box::new(str_map.clone()));
                if let Some(mt) = self.check_expr(&args[0], Some(&str_map_list), ctx) {
                    if mt != str_map_list {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[0].span,
                            format!(
                                "messages 'llm.chat' harus bertipe 'list[map[str, str]]', ditemukan {}",
                                mt
                            ),
                            None,
                        );
                    }
                }
                if args.len() >= 2 {
                    if let Some(tt) = self.check_expr(&args[1], Some(&str_map_list), ctx) {
                        if tt != str_map_list {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                args[1].span,
                                format!(
                                    "tools 'llm.chat' harus bertipe 'list[map[str, str]]', ditemukan {}",
                                    tt
                                ),
                                None,
                            );
                        }
                    }
                }
                if args.len() == 3 {
                    if let Some(ot) = self.check_expr(&args[2], Some(&str_map), ctx) {
                        if ot != str_map {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                args[2].span,
                                format!(
                                    "options 'llm.chat' harus bertipe 'map[str, str]', ditemukan {}",
                                    ot
                                ),
                                None,
                            );
                        }
                    }
                }
                Some(str_map)
            }
            ("llm", "decide") => {
                if !(2..=3).contains(&args.len()) {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'llm.decide' menerima 2 atau 3 argumen (prompt: str, Target, [options: map[str, str]]), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "prompt 'llm.decide'", ctx);
                let target_ty = self.resolve_decide_target_expr(&args[1])?;
                if args.len() == 3 {
                    let str_map = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                    self.expect_arg_type(&args[2], &str_map, "options 'llm.decide'", ctx);
                }
                Some(Type::Calibrated(Box::new(target_ty)))
            }
            ("llm", "decide_many") => {
                if !(3..=4).contains(&args.len()) {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'llm.decide_many' menerima 3 atau 4 argumen (context: str, questions: list[str], Target, [options: map[str, str]]), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "context 'llm.decide_many'", ctx);
                let q_list = Type::List(Box::new(Type::Str));
                self.expect_arg_type(&args[1], &q_list, "questions 'llm.decide_many'", ctx);
                let target_ty = self.resolve_decide_target_expr(&args[2])?;
                if args.len() == 4 {
                    let str_map = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                    self.expect_arg_type(&args[3], &str_map, "options 'llm.decide_many'", ctx);
                }
                Some(Type::List(Box::new(Type::Calibrated(Box::new(target_ty)))))
            }
            ("calibrate", "softmax") => {
                if !(1..=2).contains(&args.len()) {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'calibrate.softmax' menerima 1 atau 2 argumen (logits: list[f64], [temperature: f64]), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let f64_list = Type::List(Box::new(Type::F64));
                self.expect_arg_type(&args[0], &f64_list, "logits 'calibrate.softmax'", ctx);
                if args.len() == 2 {
                    self.expect_arg_type(&args[1], &Type::F64, "temperature 'calibrate.softmax'", ctx);
                }
                Some(f64_list)
            }
            ("calibrate", "temperature_scale") => {
                if !(2..=4).contains(&args.len()) {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'calibrate.temperature_scale' menerima 2..4 argumen (logits: list[list[f64]], labels: list[i64], [lr: f64, steps: i64]), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let mat_ty = Type::List(Box::new(Type::List(Box::new(Type::F64))));
                let lbl_ty = Type::List(Box::new(Type::I64));
                self.expect_arg_type(&args[0], &mat_ty, "logits 'calibrate.temperature_scale'", ctx);
                self.expect_arg_type(&args[1], &lbl_ty, "labels 'calibrate.temperature_scale'", ctx);
                if args.len() >= 3 {
                    self.expect_arg_type(&args[2], &Type::F64, "lr 'calibrate.temperature_scale'", ctx);
                }
                if args.len() == 4 {
                    self.expect_arg_type(&args[3], &Type::I64, "steps 'calibrate.temperature_scale'", ctx);
                }
                Some(Type::F64)
            }
            ("calibrate", "ece") => {
                if !(2..=3).contains(&args.len()) {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'calibrate.ece' menerima 2 atau 3 argumen (probs: list[list[f64]], labels: list[i64], [bins: i64]), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let mat_ty = Type::List(Box::new(Type::List(Box::new(Type::F64))));
                let lbl_ty = Type::List(Box::new(Type::I64));
                self.expect_arg_type(&args[0], &mat_ty, "probs 'calibrate.ece'", ctx);
                self.expect_arg_type(&args[1], &lbl_ty, "labels 'calibrate.ece'", ctx);
                if args.len() == 3 {
                    self.expect_arg_type(&args[2], &Type::I64, "bins 'calibrate.ece'", ctx);
                }
                Some(Type::F64)
            }
            ("calibrate", "brier") | ("calibrate", "nll") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'calibrate.{}' membutuhkan 2 argumen (probs: list[list[f64]], labels: list[i64]), ditemukan {}", method, args.len()),
                        None,
                    );
                    return None;
                }
                let mat_ty = Type::List(Box::new(Type::List(Box::new(Type::F64))));
                let lbl_ty = Type::List(Box::new(Type::I64));
                self.expect_arg_type(&args[0], &mat_ty, "probs", ctx);
                self.expect_arg_type(&args[1], &lbl_ty, "labels", ctx);
                Some(Type::F64)
            }
            ("calibrate", "ordinal_probs") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'calibrate.ordinal_probs' membutuhkan 1 argumen (threshold_logits: list[f64]), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let f64_list = Type::List(Box::new(Type::F64));
                self.expect_arg_type(&args[0], &f64_list, "threshold_logits 'calibrate.ordinal_probs'", ctx);
                Some(f64_list)
            }
            ("calibrate", "rlcd_contrast") => {
                if !(2..=4).contains(&args.len()) {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'calibrate.rlcd_contrast' menerima 2..4 argumen (pos_logits: list[f64], neg_logits: list[f64], [alpha: f64, temperature: f64]), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let f64_list = Type::List(Box::new(Type::F64));
                self.expect_arg_type(&args[0], &f64_list, "pos_logits 'calibrate.rlcd_contrast'", ctx);
                self.expect_arg_type(&args[1], &f64_list, "neg_logits 'calibrate.rlcd_contrast'", ctx);
                if args.len() >= 3 {
                    self.expect_arg_type(&args[2], &Type::F64, "alpha 'calibrate.rlcd_contrast'", ctx);
                }
                if args.len() == 4 {
                    self.expect_arg_type(&args[3], &Type::F64, "temperature 'calibrate.rlcd_contrast'", ctx);
                }
                Some(f64_list)
            }
            ("toml" | "yaml", "parse") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'{}.parse' membutuhkan 2 argumen ({}_str, TargetType), ditemukan {}", ns, ns, args.len()),
                        None,
                    );
                    return None;
                }
                let st = self.check_expr(&args[0], Some(&Type::Str), ctx)?;
                if st != Type::Str {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[0].span,
                        format!("argumen pertama '{}.parse' harus 'str', ditemukan {}", ns, st),
                        None,
                    );
                    return None;
                }
                self.resolve_type_arg_expr(&args[1], ctx)
            }
            ("json", "parse" | "try_parse") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'json.{}' membutuhkan 2 argumen (json_str, TargetType), ditemukan {}", method, args.len()),
                        None,
                    );
                    return None;
                }
                let st = self.check_expr(&args[0], Some(&Type::Str), ctx)?;
                if st != Type::Str {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[0].span,
                        format!("argumen pertama 'json.{}' harus 'str', ditemukan {}", method, st),
                        None,
                    );
                    return None;
                }
                let target = self.resolve_type_arg_expr(&args[1], ctx)?;
                if method == "try_parse" {
                    Some(Type::Result(Box::new(target), Box::new(Type::Str)))
                } else {
                    Some(target)
                }
            }
            ("json", "stringify") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'json.stringify' membutuhkan 1 argumen, ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.check_expr(&args[0], None, ctx)?;
                Some(Type::Str)
            }
            ("http", "get") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'http.get' membutuhkan 1 argumen url (str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let ut = self.check_expr(&args[0], Some(&Type::Str), ctx)?;
                if ut != Type::Str {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[0].span,
                        format!("URL 'http.get' harus bertipe 'str', ditemukan {}", ut),
                        None,
                    );
                    return None;
                }
                Some(Type::Str)
            }
            ("http", "post") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'http.post' membutuhkan 2 argumen (url, body), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let ut = self.check_expr(&args[0], Some(&Type::Str), ctx)?;
                if ut != Type::Str {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[0].span,
                        format!("URL 'http.post' harus bertipe 'str', ditemukan {}", ut),
                        None,
                    );
                    return None;
                }
                let bt = self.check_expr(&args[1], Some(&Type::Str), ctx)?;
                if bt != Type::Str {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[1].span,
                        format!("body 'http.post' harus bertipe 'str', ditemukan {}", bt),
                        None,
                    );
                    return None;
                }
                Some(Type::Str)
            }
            ("http", "get_json") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'http.get_json' membutuhkan 2 argumen (url, TargetType), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let ut = self.check_expr(&args[0], Some(&Type::Str), ctx)?;
                if ut != Type::Str {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[0].span,
                        format!("URL 'http.get_json' harus bertipe 'str', ditemukan {}", ut),
                        None,
                    );
                    return None;
                }
                self.resolve_type_arg_expr(&args[1], ctx)
            }
            ("http", "text") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'http.text' membutuhkan 2 argumen (status: i64, body: str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                if let Some(st) = self.check_expr(&args[0], Some(&Type::I64), ctx) {
                    if st != Type::I64 {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[0].span,
                            format!("status 'http.text' harus bertipe 'i64', ditemukan {}", st),
                            None,
                        );
                    }
                }
                if let Some(bt) = self.check_expr(&args[1], Some(&Type::Str), ctx) {
                    if bt != Type::Str {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[1].span,
                            format!("body 'http.text' harus bertipe 'str', ditemukan {}", bt),
                            None,
                        );
                    }
                }
                Some(Type::Response)
            }
            ("http", "json") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'http.json' membutuhkan 2 argumen (status: i64, val), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                if let Some(st) = self.check_expr(&args[0], Some(&Type::I64), ctx) {
                    if st != Type::I64 {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[0].span,
                            format!("status 'http.json' harus bertipe 'i64', ditemukan {}", st),
                            None,
                        );
                    }
                }
                if let Some(vt) = self.check_expr(&args[1], None, ctx) {
                    if matches!(
                        vt,
                        Type::Void
                            | Type::Error
                            | Type::Request
                            | Type::Response
                            | Type::Task(_)
                            | Type::Chan(_)
                            | Type::Mutex(_)
                            | Type::RwLock(_)
                            | Type::AtomicI64
                            | Type::AtomicBool
                            | Type::AtomicF64
                            | Type::UnixListener
                            | Type::UnixStream
                            | Type::TcpListener
                            | Type::TcpStream
                            | Type::UdpSocket
                            | Type::WsListener
                            | Type::WsConn
                            | Type::Bytes
                            | Type::UncheckedTensor { .. }
                    ) {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[1].span,
                            format!("tipe '{}' tidak dapat diserialisasi ke JSON oleh 'http.json'", vt),
                            None,
                        );
                    }
                }
                Some(Type::Response)
            }
            ("http", "sse_response") => {
                if !(1..=3).contains(&args.len()) {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'http.sse_response' membutuhkan 1 sampai 3 argumen (events: chan[map[str, str]], [status: i64], [headers: map[str, str]]), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                let ev_ty = Type::Chan(Box::new(Type::Map(
                    Box::new(Type::Str),
                    Box::new(Type::Str),
                )));
                if let Some(et) = self.check_expr(&args[0], Some(&ev_ty), ctx) {
                    if et != ev_ty {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[0].span,
                            format!(
                                "argumen events 'http.sse_response' harus bertipe 'chan[map[str, str]]', ditemukan {}",
                                et
                            ),
                            None,
                        );
                    }
                }
                if args.len() >= 2 {
                    if let Some(st) = self.check_expr(&args[1], Some(&Type::I64), ctx) {
                        if st != Type::I64 {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                args[1].span,
                                format!("status 'http.sse_response' harus bertipe 'i64', ditemukan {}", st),
                                None,
                            );
                        }
                    }
                }
                if args.len() == 3 {
                    let hmap = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                    if let Some(ht) = self.check_expr(&args[2], Some(&hmap), ctx) {
                        if ht != hmap {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                args[2].span,
                                format!(
                                    "headers 'http.sse_response' harus bertipe 'map[str, str]', ditemukan {}",
                                    ht
                                ),
                                None,
                            );
                        }
                    }
                }
                Some(Type::Response)
            }
            ("http", "response") => {
                if !(3..=4).contains(&args.len()) {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'http.response' membutuhkan 3 atau 4 argumen (status: i64, content_type: str, body: str, [headers: map[str, str]]), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                if let Some(st) = self.check_expr(&args[0], Some(&Type::I64), ctx) {
                    if st != Type::I64 {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[0].span,
                            format!("status 'http.response' harus bertipe 'i64', ditemukan {}", st),
                            None,
                        );
                    }
                }
                if let Some(ct) = self.check_expr(&args[1], Some(&Type::Str), ctx) {
                    if ct != Type::Str {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[1].span,
                            format!("content_type 'http.response' harus bertipe 'str', ditemukan {}", ct),
                            None,
                        );
                    }
                }
                if let Some(bt) = self.check_expr(&args[2], Some(&Type::Str), ctx) {
                    if bt != Type::Str {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[2].span,
                            format!("body 'http.response' harus bertipe 'str', ditemukan {}", bt),
                            None,
                        );
                    }
                }
                if args.len() == 4 {
                    let expected_headers = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                    if let Some(ht) = self.check_expr(&args[3], Some(&expected_headers), ctx) {
                        if ht != expected_headers {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                args[3].span,
                                format!(
                                    "headers 'http.response' harus bertipe 'map[str, str]', ditemukan {}",
                                    ht
                                ),
                                None,
                            );
                        }
                    }
                }
                Some(Type::Response)
            }
            ("http", "request") => {
                if !(2..=5).contains(&args.len()) {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'http.request' membutuhkan 2 sampai 5 argumen (method: str, url: str, [headers: map[str, str]], [body: str], [timeout_ms: i64]), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                if let Some(mt) = self.check_expr(&args[0], Some(&Type::Str), ctx) {
                    if mt != Type::Str {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[0].span,
                            format!("method 'http.request' harus bertipe 'str', ditemukan {}", mt),
                            None,
                        );
                    }
                }
                if let Some(ut) = self.check_expr(&args[1], Some(&Type::Str), ctx) {
                    if ut != Type::Str {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[1].span,
                            format!("URL 'http.request' harus bertipe 'str', ditemukan {}", ut),
                            None,
                        );
                    }
                }
                if args.len() >= 3 {
                    let expected_headers = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                    if let Some(ht) = self.check_expr(&args[2], Some(&expected_headers), ctx) {
                        if ht != expected_headers {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                args[2].span,
                                format!(
                                    "headers 'http.request' harus bertipe 'map[str, str]', ditemukan {}",
                                    ht
                                ),
                                None,
                            );
                        }
                    }
                }
                if args.len() >= 4 {
                    if let Some(bt) = self.check_expr(&args[3], Some(&Type::Str), ctx) {
                        if bt != Type::Str {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                args[3].span,
                                format!("body 'http.request' harus bertipe 'str', ditemukan {}", bt),
                                None,
                            );
                        }
                    }
                }
                if args.len() == 5 {
                    if let Some(tt) = self.check_expr(&args[4], Some(&Type::I64), ctx) {
                        if tt != Type::I64 {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                args[4].span,
                                format!(
                                    "timeout_ms 'http.request' harus bertipe 'i64', ditemukan {}",
                                    tt
                                ),
                                None,
                            );
                        }
                    }
                }
                Some(Type::Response)
            }
            ("http", "sse") => {
                if !(1..=4).contains(&args.len()) {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'http.sse' membutuhkan 1 sampai 4 argumen (url: str, [headers: map[str, str]], [body: str], [method: str]), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                if let Some(ut) = self.check_expr(&args[0], Some(&Type::Str), ctx) {
                    if ut != Type::Str {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[0].span,
                            format!("URL 'http.sse' harus bertipe 'str', ditemukan {}", ut),
                            None,
                        );
                    }
                }
                let header_map = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                if args.len() >= 2 {
                    if let Some(ht) = self.check_expr(&args[1], Some(&header_map), ctx) {
                        if ht != header_map {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                args[1].span,
                                format!(
                                    "headers 'http.sse' harus bertipe 'map[str, str]', ditemukan {}",
                                    ht
                                ),
                                None,
                            );
                        }
                    }
                }
                if args.len() >= 3 {
                    if let Some(bt) = self.check_expr(&args[2], Some(&Type::Str), ctx) {
                        if bt != Type::Str {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                args[2].span,
                                format!("body 'http.sse' harus bertipe 'str', ditemukan {}", bt),
                                None,
                            );
                        }
                    }
                }
                if args.len() == 4 {
                    if let Some(mt) = self.check_expr(&args[3], Some(&Type::Str), ctx) {
                        if mt != Type::Str {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                args[3].span,
                                format!("method 'http.sse' harus bertipe 'str', ditemukan {}", mt),
                                None,
                            );
                        }
                    }
                }
                Some(Type::Chan(Box::new(header_map)))
            }
            ("http", "serve") => {
                if args.len() != 2 && args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'http.serve' membutuhkan 2 atau 3 argumen (addr: str, handler_fn, [workers: i64]), ditemukan {}", args.len()),
                        Some("handler http.serve harus bertanda tangan: fn handle(req: Request) -> Response".to_string()),
                    );
                    return None;
                }
                if let Some(at) = self.check_expr(&args[0], Some(&Type::Str), ctx) {
                    if at != Type::Str {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[0].span,
                            format!("alamat 'http.serve' harus bertipe 'str', ditemukan {}", at),
                            None,
                        );
                    }
                }
                let ExprKind::Ident(handler_name) = &args[1].kind else {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[1].span,
                        "argumen kedua 'http.serve' harus berupa nama fungsi handler",
                        Some("handler http.serve harus bertanda tangan: fn handle(req: Request) -> Response".to_string()),
                    );
                    return None;
                };
                let Some(sig) = self.functions.get(handler_name).cloned() else {
                    self.error(
                        codes::E0307_UNDEFINED_SYMBOL,
                        args[1].span,
                        format!("fungsi handler '{}' tidak ditemukan", handler_name),
                        Some("handler http.serve harus bertanda tangan: fn handle(req: Request) -> Response".to_string()),
                    );
                    return None;
                };
                if sig.params.len() != 1
                    || sig.params[0].1 != Type::Request
                    || sig.return_type != Type::Response
                {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[1].span,
                        format!(
                            "signature handler '{}' tidak cocok untuk 'http.serve'",
                            handler_name
                        ),
                        Some("handler http.serve harus bertanda tangan: fn handle(req: Request) -> Response".to_string()),
                    );
                    return None;
                }
                if args.len() == 3 {
                    self.expect_arg_type(&args[2], &Type::I64, "workers 'http.serve'", ctx);
                }
                Some(Type::Void)
            }
            ("http", "query_param") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'http.query_param' membutuhkan 2 argumen (query: str, key: str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "query 'http.query_param'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "key 'http.query_param'", ctx);
                Some(Type::Option(Box::new(Type::Str)))
            }
            ("http", "download") => {
                if !(2..=4).contains(&args.len()) {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'http.download' membutuhkan 2..4 argumen (url: str, dest_path: str, [headers: map[str, str]], [resume: bool]), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "url 'http.download'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "dest_path 'http.download'", ctx);
                if args.len() >= 3 {
                    let hty = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                    self.expect_arg_type(&args[2], &hty, "headers 'http.download'", ctx);
                }
                if args.len() == 4 {
                    self.expect_arg_type(&args[3], &Type::Bool, "resume 'http.download'", ctx);
                }
                Some(Type::I64)
            }
            ("http", "get_bytes") => {
                if !(1..=2).contains(&args.len()) {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'http.get_bytes' membutuhkan 1..2 argumen (url: str, [headers: map[str, str]]), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "url 'http.get_bytes'", ctx);
                if args.len() == 2 {
                    let hty = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                    self.expect_arg_type(&args[1], &hty, "headers 'http.get_bytes'", ctx);
                }
                Some(Type::Bytes)
            }
            ("http", "post_bytes") => {
                if !(2..=4).contains(&args.len()) {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'http.post_bytes' membutuhkan 2..4 argumen (url: str, body: Bytes, [content_type: str], [headers: map[str, str]]), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "url 'http.post_bytes'", ctx);
                self.expect_arg_type(&args[1], &Type::Bytes, "body 'http.post_bytes'", ctx);
                if args.len() >= 3 {
                    self.expect_arg_type(&args[2], &Type::Str, "content_type 'http.post_bytes'", ctx);
                }
                if args.len() == 4 {
                    let hty = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                    self.expect_arg_type(&args[3], &hty, "headers 'http.post_bytes'", ctx);
                }
                Some(Type::Bytes)
            }
            ("http", "multipart_encode") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'http.multipart_encode' membutuhkan 3 argumen (boundary: str, fields: map[str, str], files: map[str, Bytes]), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "boundary 'http.multipart_encode'", ctx);
                let fty = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                self.expect_arg_type(&args[1], &fty, "fields 'http.multipart_encode'", ctx);
                let bty = Type::Map(Box::new(Type::Str), Box::new(Type::Bytes));
                self.expect_arg_type(&args[2], &bty, "files 'http.multipart_encode'", ctx);
                Some(Type::Bytes)
            }
            ("http", "multipart_parse") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'http.multipart_parse' membutuhkan 2 argumen (boundary: str, body: Bytes), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "boundary 'http.multipart_parse'", ctx);
                self.expect_arg_type(&args[1], &Type::Bytes, "body 'http.multipart_parse'", ctx);
                Some(Type::Map(Box::new(Type::Str), Box::new(Type::Bytes)))
            }
            ("http", "request_ex") => {
                if args.len() != 5 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'http.request_ex' membutuhkan 5 argumen (method: str, url: str, headers: map[str, str], body: str, opts: map[str, str]), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let mty = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                self.expect_arg_type(&args[0], &Type::Str, "method 'http.request_ex'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "url 'http.request_ex'", ctx);
                self.expect_arg_type(&args[2], &mty, "headers 'http.request_ex'", ctx);
                self.expect_arg_type(&args[3], &Type::Str, "body 'http.request_ex'", ctx);
                self.expect_arg_type(&args[4], &mty, "opts 'http.request_ex'", ctx);
                Some(Type::Response)
            }
            ("http", "parse_cookies") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'http.parse_cookies' membutuhkan 1 argumen (header_val: str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "header_val 'http.parse_cookies'", ctx);
                Some(Type::Map(Box::new(Type::Str), Box::new(Type::Str)))
            }
            ("http", "cookie_header") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'http.cookie_header' membutuhkan 1 argumen (cookies: map[str, str]), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let mty = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                self.expect_arg_type(&args[0], &mty, "cookies 'http.cookie_header'", ctx);
                Some(Type::Str)
            }
            ("env", "get") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'env.get' membutuhkan 1 argumen nama env (str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let kt = self.check_expr(&args[0], Some(&Type::Str), ctx)?;
                if kt != Type::Str {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[0].span,
                        format!("nama env var harus bertipe 'str', ditemukan {}", kt),
                        None,
                    );
                    return None;
                }
                Some(Type::Str)
            }
            ("env", "get_or") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'env.get_or' membutuhkan 2 argumen (nama, default), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let kt = self.check_expr(&args[0], Some(&Type::Str), ctx)?;
                let dt = self.check_expr(&args[1], Some(&Type::Str), ctx)?;
                if kt != Type::Str || dt != Type::Str {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        span,
                        "argumen 'env.get_or' harus bertipe 'str'".to_string(),
                        None,
                    );
                    return None;
                }
                Some(Type::Str)
            }
            ("gguf", "meta") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'gguf.meta' membutuhkan 2 argumen (path, key), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                if let Some(pt) = self.check_expr(&args[0], Some(&Type::Str), ctx) {
                    if pt != Type::Str {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[0].span,
                            format!("path 'gguf.meta' harus bertipe 'str', ditemukan {}", pt),
                            None,
                        );
                    }
                }
                if let Some(kt) = self.check_expr(&args[1], Some(&Type::Str), ctx) {
                    if kt != Type::Str {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[1].span,
                            format!("key 'gguf.meta' harus bertipe 'str', ditemukan {}", kt),
                            None,
                        );
                    }
                }
                Some(Type::Str)
            }
            ("gguf", "tensors") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'gguf.tensors' membutuhkan 1 argumen path (str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                if let Some(pt) = self.check_expr(&args[0], Some(&Type::Str), ctx) {
                    if pt != Type::Str {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[0].span,
                            format!("path 'gguf.tensors' harus bertipe 'str', ditemukan {}", pt),
                            None,
                        );
                    }
                }
                Some(Type::List(Box::new(Type::Str)))
            }
            ("gguf", "load") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'gguf.load' membutuhkan 2 argumen (path, tensor_name), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                if let Some(pt) = self.check_expr(&args[0], Some(&Type::Str), ctx) {
                    if pt != Type::Str {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[0].span,
                            format!("path 'gguf.load' harus bertipe 'str', ditemukan {}", pt),
                            None,
                        );
                    }
                }
                if let Some(nt) = self.check_expr(&args[1], Some(&Type::Str), ctx) {
                    if nt != Type::Str {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[1].span,
                            format!("nama tensor 'gguf.load' harus bertipe 'str', ditemukan {}", nt),
                            None,
                        );
                    }
                }
                Some(Type::UncheckedTensor {
                    rank: None,
                    source: "gguf.load".to_string(),
                })
            }
            ("gguf", "set_meta") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'gguf.set_meta' membutuhkan 3 argumen (path, key, value), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                for (idx, label) in [(0, "path"), (1, "key"), (2, "value")] {
                    if let Some(t) = self.check_expr(&args[idx], Some(&Type::Str), ctx) {
                        if t != Type::Str {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                args[idx].span,
                                format!("{} 'gguf.set_meta' harus bertipe 'str', ditemukan {}", label, t),
                                None,
                            );
                        }
                    }
                }
                Some(Type::Void)
            }
            ("gguf", "save") => {
                if args.len() != 3 && args.len() != 4 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'gguf.save' membutuhkan 3 atau 4 argumen (path, name, tensor, [quant]), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                for (idx, label) in [(0, "path"), (1, "name")] {
                    if let Some(t) = self.check_expr(&args[idx], Some(&Type::Str), ctx) {
                        if t != Type::Str {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                args[idx].span,
                                format!("{} 'gguf.save' harus bertipe 'str', ditemukan {}", label, t),
                                None,
                            );
                        }
                    }
                }
                if let Some(tt) = self.check_expr(&args[2], None, ctx) {
                    if !matches!(tt, Type::Tensor(_)) {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[2].span,
                            format!("argumen tensor 'gguf.save' harus f32[...], ditemukan {}", tt),
                            None,
                        );
                    }
                }
                if args.len() == 4 {
                    if let Some(qt) = self.check_expr(&args[3], Some(&Type::Str), ctx) {
                        if qt != Type::Str {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                args[3].span,
                                format!("format quant 'gguf.save' harus bertipe 'str', ditemukan {}", qt),
                                None,
                            );
                        }
                    }
                }
                Some(Type::Void)
            }
            ("fs", "read") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'fs.read' membutuhkan 1 argumen path (str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                if let Some(pt) = self.check_expr(&args[0], Some(&Type::Str), ctx) {
                    if pt != Type::Str {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[0].span,
                            format!("path 'fs.read' harus bertipe 'str', ditemukan {}", pt),
                            None,
                        );
                    }
                }
                Some(Type::Str)
            }
            ("fs", "write") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'fs.write' membutuhkan 2 argumen (path, content), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                for (idx, label) in [(0, "path"), (1, "content")] {
                    if let Some(t) = self.check_expr(&args[idx], Some(&Type::Str), ctx) {
                        if t != Type::Str {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                args[idx].span,
                                format!("{} 'fs.write' harus bertipe 'str', ditemukan {}", label, t),
                                None,
                            );
                        }
                    }
                }
                Some(Type::Void)
            }
            ("fs", "read_bytes") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'fs.read_bytes' membutuhkan 1 argumen path (str), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "path 'fs.read_bytes'", ctx);
                Some(Type::Bytes)
            }
            ("fs", "write_bytes") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'fs.write_bytes' membutuhkan 2 argumen (path: str, data: Bytes), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "path 'fs.write_bytes'", ctx);
                self.expect_arg_type(&args[1], &Type::Bytes, "data 'fs.write_bytes'", ctx);
                Some(Type::Void)
            }
            ("bytes", "alloc") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'bytes.alloc' membutuhkan 1 argumen ukuran (i64), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::I64, "ukuran 'bytes.alloc'", ctx);
                Some(Type::Bytes)
            }
            ("bytes", "from_str") | ("bytes", "from_hex") | ("bytes", "from_base64") | ("bytes", "from_base64url") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'bytes.{}' membutuhkan 1 argumen (str), ditemukan {}",
                            method,
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, &format!("argumen 'bytes.{}'", method), ctx);
                Some(Type::Bytes)
            }
            ("bytes", "from_list") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'bytes.from_list' membutuhkan 1 argumen (list[i64]), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(
                    &args[0],
                    &Type::List(Box::new(Type::I64)),
                    "argumen 'bytes.from_list'",
                    ctx,
                );
                Some(Type::Bytes)
            }
            ("bytes", "read_u8" | "read_u16_le" | "read_u16_be" | "read_u32_le" | "read_u32_be" | "read_u64_le" | "read_u64_be") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'bytes.{}' membutuhkan 2 argumen (b: Bytes, offset: i64), ditemukan {}", method, args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Bytes, &format!("bytes 'bytes.{}'", method), ctx);
                self.expect_arg_type(&args[1], &Type::I64, &format!("offset 'bytes.{}'", method), ctx);
                Some(Type::I64)
            }
            ("bytes", "write_u16_le" | "write_u16_be" | "write_u32_le" | "write_u32_be" | "write_u64_le" | "write_u64_be") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'bytes.{}' membutuhkan 1 argumen (val: i64), ditemukan {}", method, args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::I64, &format!("val 'bytes.{}'", method), ctx);
                Some(Type::Bytes)
            }
            ("bytes", "write_varint" | "write_varlong") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'bytes.{}' membutuhkan 1 argumen (val: i64), ditemukan {}", method, args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::I64, &format!("val 'bytes.{}'", method), ctx);
                Some(Type::Bytes)
            }
            ("bytes", "read_varint" | "read_varlong") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'bytes.{}' membutuhkan 2 argumen (b: Bytes, offset: i64), ditemukan {}", method, args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Bytes, &format!("bytes 'bytes.{}'", method), ctx);
                self.expect_arg_type(&args[1], &Type::I64, &format!("offset 'bytes.{}'", method), ctx);
                Some(Type::I64)
            }
            ("bytes", "patch") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'bytes.patch' membutuhkan 3 argumen (b: Bytes, offset: i64, patch: Bytes), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Bytes, "target 'bytes.patch'", ctx);
                self.expect_arg_type(&args[1], &Type::I64, "offset 'bytes.patch'", ctx);
                self.expect_arg_type(&args[2], &Type::Bytes, "patch 'bytes.patch'", ctx);
                Some(Type::Bytes)
            }
            ("path", "join") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'path.join' membutuhkan 2 argumen (a: str, b: str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "argumen 1 'path.join'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "argumen 2 'path.join'", ctx);
                Some(Type::Str)
            }
            ("path", "dirname" | "basename" | "extension" | "normalize") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'path.{}' membutuhkan 1 argumen (p: str), ditemukan {}", method, args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, &format!("argumen 'path.{}'", method), ctx);
                Some(Type::Str)
            }
            ("path", "is_abs") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'path.is_abs' membutuhkan 1 argumen (p: str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "argumen 'path.is_abs'", ctx);
                Some(Type::Bool)
            }
            ("fs", "exists") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'fs.exists' membutuhkan 1 argumen path (str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "path 'fs.exists'", ctx);
                Some(Type::Bool)
            }
            ("fs", "list_dir") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'fs.list_dir' membutuhkan 1 argumen dir_path (str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "path 'fs.list_dir'", ctx);
                Some(Type::List(Box::new(Type::Str)))
            }
            ("fs", "mkdir") | ("fs", "remove") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'fs.{}' membutuhkan 1 argumen path (str), ditemukan {}", method, args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, &format!("path 'fs.{}'", method), ctx);
                Some(Type::Void)
            }
            ("fs", "is_dir") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'fs.is_dir' membutuhkan 1 argumen path (str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "path 'fs.is_dir'", ctx);
                Some(Type::Bool)
            }
            ("fs", "file_size") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'fs.file_size' membutuhkan 1 argumen path (str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "path 'fs.file_size'", ctx);
                Some(Type::I64)
            }
            ("fs", method @ ("rename" | "atomic_write")) => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'fs.{method}' membutuhkan 2 argumen str, ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "argumen pertama fs", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "argumen kedua fs", ctx);
                Some(Type::Void)
            }
            ("fs", "watch") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'fs.watch' membutuhkan 1 argumen (path: str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "path 'fs.watch'", ctx);
                Some(Type::Chan(Box::new(Type::Map(
                    Box::new(Type::Str),
                    Box::new(Type::Str),
                ))))
            }
            ("fs", "walk_parallel") => {
                if !(1..=2).contains(&args.len()) {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'fs.walk_parallel' membutuhkan 1 atau 2 argumen (root: str, [threads: i64]), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "root 'fs.walk_parallel'", ctx);
                if args.len() == 2 {
                    self.expect_arg_type(&args[1], &Type::I64, "threads 'fs.walk_parallel'", ctx);
                }
                Some(Type::List(Box::new(Type::Str)))
            }
            ("fs", "mmap") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'fs.mmap' membutuhkan 1 argumen (path: str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "path 'fs.mmap'", ctx);
                Some(Type::Bytes)
            }
            ("sys", "hardware") => {
                if !args.is_empty() {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'sys.hardware' tidak membutuhkan argumen, ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                Some(Type::Map(Box::new(Type::Str), Box::new(Type::Str)))
            }
            ("safetensors", "read_header") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'safetensors.read_header' membutuhkan 1 argumen (path: str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "path 'safetensors.read_header'", ctx);
                Some(Type::Str)
            }
            ("safetensors", "load_bytes") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'safetensors.load_bytes' membutuhkan 2 argumen (path: str, name: str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "path 'safetensors.load_bytes'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "name 'safetensors.load_bytes'", ctx);
                Some(Type::Bytes)
            }
            ("safetensors", "save") => {
                if args.len() != 4 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'safetensors.save' membutuhkan 4 argumen (path, dtypes, shapes, tensors), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "path 'safetensors.save'", ctx);
                self.expect_arg_type(&args[1], &Type::Map(Box::new(Type::Str), Box::new(Type::Str)), "dtypes 'safetensors.save'", ctx);
                self.expect_arg_type(&args[2], &Type::Map(Box::new(Type::Str), Box::new(Type::List(Box::new(Type::I64)))), "shapes 'safetensors.save'", ctx);
                self.expect_arg_type(&args[3], &Type::Map(Box::new(Type::Str), Box::new(Type::Bytes)), "tensors 'safetensors.save'", ctx);
                Some(Type::Void)
            }
            ("tok", "encode") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'tok.encode' membutuhkan 3 argumen (text: str, vocab: map[str, i64], merges: list[str]), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "text 'tok.encode'", ctx);
                self.expect_arg_type(&args[1], &Type::Map(Box::new(Type::Str), Box::new(Type::I64)), "vocab 'tok.encode'", ctx);
                self.expect_arg_type(&args[2], &Type::List(Box::new(Type::Str)), "merges 'tok.encode'", ctx);
                Some(Type::List(Box::new(Type::I64)))
            }
            ("tok", "decode") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'tok.decode' membutuhkan 2 argumen (ids: list[i64], vocab: map[str, i64]), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::List(Box::new(Type::I64)), "ids 'tok.decode'", ctx);
                self.expect_arg_type(&args[1], &Type::Map(Box::new(Type::Str), Box::new(Type::I64)), "vocab 'tok.decode'", ctx);
                Some(Type::Str)
            }
            ("term", "is_tty" | "enable_raw") => {
                if !args.is_empty() {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'term.{}' tidak membutuhkan argumen, ditemukan {}", method, args.len()),
                        None,
                    );
                    return None;
                }
                Some(Type::Bool)
            }
            ("term", "size") => {
                if !args.is_empty() {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'term.size' tidak membutuhkan argumen, ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                Some(Type::List(Box::new(Type::I64)))
            }
            ("term", "disable_raw" | "enter_alt_screen" | "leave_alt_screen") => {
                if !args.is_empty() {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'term.{}' tidak membutuhkan argumen, ditemukan {}", method, args.len()),
                        None,
                    );
                    return None;
                }
                Some(Type::Void)
            }
            ("term", "read_event") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'term.read_event' membutuhkan 1 argumen (timeout_ms: i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::I64, "timeout_ms 'term.read_event'", ctx);
                Some(Type::Option(Box::new(Type::Map(
                    Box::new(Type::Str),
                    Box::new(Type::Str),
                ))))
            }
            ("pty", "spawn") => {
                if !(2..=4).contains(&args.len()) {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'pty.spawn' membutuhkan 2 sampai 4 argumen (cmd: str, args: list[str], [cols: i64], [rows: i64]), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "cmd 'pty.spawn'", ctx);
                self.expect_arg_type(&args[1], &Type::List(Box::new(Type::Str)), "args 'pty.spawn'", ctx);
                if args.len() >= 3 {
                    self.expect_arg_type(&args[2], &Type::I64, "cols 'pty.spawn'", ctx);
                }
                if args.len() == 4 {
                    self.expect_arg_type(&args[3], &Type::I64, "rows 'pty.spawn'", ctx);
                }
                Some(Type::I64)
            }
            ("pty", "read") => {
                if !(2..=3).contains(&args.len()) {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'pty.read' membutuhkan 2 atau 3 argumen (id: i64, max_bytes: i64, [timeout_ms: i64]), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::I64, "id 'pty.read'", ctx);
                self.expect_arg_type(&args[1], &Type::I64, "max_bytes 'pty.read'", ctx);
                if args.len() == 3 {
                    self.expect_arg_type(&args[2], &Type::I64, "timeout_ms 'pty.read'", ctx);
                }
                Some(Type::Option(Box::new(Type::Bytes)))
            }
            ("pty", "write") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'pty.write' membutuhkan 2 argumen (id: i64, data: Bytes), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::I64, "id 'pty.write'", ctx);
                self.expect_arg_type(&args[1], &Type::Bytes, "data 'pty.write'", ctx);
                Some(Type::I64)
            }
            ("pty", "write_str") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'pty.write_str' membutuhkan 2 argumen (id: i64, text: str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::I64, "id 'pty.write_str'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "text 'pty.write_str'", ctx);
                Some(Type::I64)
            }
            ("pty", "output") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'pty.output' membutuhkan 1 argumen (id: i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::I64, "id 'pty.output'", ctx);
                Some(Type::Chan(Box::new(Type::Bytes)))
            }
            ("pty", "resize") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'pty.resize' membutuhkan 3 argumen (id: i64, cols: i64, rows: i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::I64, "id 'pty.resize'", ctx);
                self.expect_arg_type(&args[1], &Type::I64, "cols 'pty.resize'", ctx);
                self.expect_arg_type(&args[2], &Type::I64, "rows 'pty.resize'", ctx);
                Some(Type::Bool)
            }
            ("pty", "pid") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'pty.pid' membutuhkan 1 argumen (id: i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::I64, "id 'pty.pid'", ctx);
                Some(Type::I64)
            }
            ("pty", "is_alive") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'pty.is_alive' membutuhkan 1 argumen (id: i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::I64, "id 'pty.is_alive'", ctx);
                Some(Type::Bool)
            }
            ("pty", "child_pids") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'pty.child_pids' membutuhkan 1 argumen (id: i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::I64, "id 'pty.child_pids'", ctx);
                Some(Type::List(Box::new(Type::I64)))
            }
            ("pty", "wait") => {
                if !(1..=2).contains(&args.len()) {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'pty.wait' membutuhkan 1 atau 2 argumen (id: i64, [timeout_ms: i64]), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::I64, "id 'pty.wait'", ctx);
                if args.len() == 2 {
                    self.expect_arg_type(&args[1], &Type::I64, "timeout_ms 'pty.wait'", ctx);
                }
                Some(Type::I64)
            }
            ("pty", "kill" | "close") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'pty.{}' membutuhkan 1 argumen (id: i64), ditemukan {}", method, args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::I64, &format!("id 'pty.{}'", method), ctx);
                Some(Type::Void)
            }
            ("str", "split") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'str.split' membutuhkan 2 argumen (text, sep), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "argumen 1 'str.split'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "separator 'str.split'", ctx);
                Some(Type::List(Box::new(Type::Str)))
            }
            ("str", "contains") | ("str", "starts_with") | ("str", "ends_with") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'str.{}' membutuhkan 2 argumen (text, pat), ditemukan {}", method, args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, &format!("argumen 1 'str.{}'", method), ctx);
                self.expect_arg_type(&args[1], &Type::Str, &format!("argumen 2 'str.{}'", method), ctx);
                Some(Type::Bool)
            }
            ("str", "lower") | ("str", "upper") | ("str", "trim") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'str.{}' membutuhkan 1 argumen text (str), ditemukan {}", method, args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, &format!("argumen 'str.{}'", method), ctx);
                Some(Type::Str)
            }
            ("str", "to_utf16_bytes") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'str.to_utf16_bytes' membutuhkan 1 argumen (s: str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "argumen 'str.to_utf16_bytes'", ctx);
                Some(Type::Bytes)
            }
            ("str", "from_utf16_bytes") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'str.from_utf16_bytes' membutuhkan 1 argumen (b: Bytes), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Bytes, "argumen 'str.from_utf16_bytes'", ctx);
                Some(Type::Str)
            }
            ("str", "replace") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'str.replace' membutuhkan 3 argumen (text, from, to), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                for idx in 0..3 {
                    self.expect_arg_type(&args[idx], &Type::Str, &format!("argumen {} 'str.replace'", idx + 1), ctx);
                }
                Some(Type::Str)
            }
            ("str", "slice") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'str.slice' membutuhkan 3 argumen (text, start, end), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "argumen 1 'str.slice'", ctx);
                self.expect_arg_type(&args[1], &Type::I64, "start 'str.slice'", ctx);
                self.expect_arg_type(&args[2], &Type::I64, "end 'str.slice'", ctx);
                Some(Type::Str)
            }
            ("str", "join") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'str.join' membutuhkan 2 argumen (items: list[str], sep: str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::List(Box::new(Type::Str)), "items 'str.join'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "sep 'str.join'", ctx);
                Some(Type::Str)
            }
            ("str", "byte_at") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'str.byte_at' membutuhkan 2 argumen (text: str, idx: i64), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "text 'str.byte_at'", ctx);
                self.expect_arg_type(&args[1], &Type::I64, "idx 'str.byte_at'", ctx);
                Some(Type::I64)
            }
            ("str", "from_byte") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'str.from_byte' membutuhkan 1 argumen (byte: i64), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::I64, "byte 'str.from_byte'", ctx);
                Some(Type::Str)
            }
            ("os", "args") => {
                if !args.is_empty() {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'os.args' tidak menerima argumen, ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                Some(Type::List(Box::new(Type::Str)))
            }
            ("os", "exit") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'os.exit' membutuhkan 1 argumen code (i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::I64, "code 'os.exit'", ctx);
                Some(Type::Void)
            }
            ("os", "pid") => {
                if !args.is_empty() {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'os.pid' tidak menerima argumen, ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                Some(Type::I64)
            }
            ("os", "chmod") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'os.chmod' membutuhkan 2 argumen (path: str, mode: i64), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "path 'os.chmod'", ctx);
                self.expect_arg_type(&args[1], &Type::I64, "mode 'os.chmod'", ctx);
                Some(Type::Void)
            }
            ("os", "signal_chan") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'os.signal_chan' membutuhkan 1 argumen (signals: list[str]), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                let sig_ty = Type::List(Box::new(Type::Str));
                self.expect_arg_type(&args[0], &sig_ty, "signals 'os.signal_chan'", ctx);
                Some(Type::Chan(Box::new(Type::Str)))
            }
            ("unix", "listen") => {
                if args.is_empty() || args.len() > 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'unix.listen' membutuhkan 1 atau 2 argumen (path: str, [mode: i64]), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "path 'unix.listen'", ctx);
                if args.len() == 2 {
                    self.expect_arg_type(&args[1], &Type::I64, "mode 'unix.listen'", ctx);
                }
                Some(Type::UnixListener)
            }
            ("unix", "connect") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'unix.connect' membutuhkan 1 argumen (path: str), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "path 'unix.connect'", ctx);
                Some(Type::UnixStream)
            }
            ("net", "tcp_listen") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'net.tcp_listen' membutuhkan 1 argumen (addr: str), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "addr 'net.tcp_listen'", ctx);
                Some(Type::TcpListener)
            }
            ("net", "tcp_connect") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'net.tcp_connect' membutuhkan 1 argumen (addr: str), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "addr 'net.tcp_connect'", ctx);
                Some(Type::TcpStream)
            }
            ("net", "tls_upgrade") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'net.tls_upgrade' membutuhkan 3 argumen (stream: TcpStream, server_name: str, ca_file: str), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::TcpStream, "stream 'net.tls_upgrade'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "server_name 'net.tls_upgrade'", ctx);
                self.expect_arg_type(&args[2], &Type::Str, "ca_file 'net.tls_upgrade'", ctx);
                Some(Type::Result(Box::new(Type::Bool), Box::new(Type::Str)))
            }
            ("net", "tcp_connect_timeout") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'net.tcp_connect_timeout' membutuhkan 2 argumen (addr: str, ms: i64), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "addr 'net.tcp_connect_timeout'", ctx);
                self.expect_arg_type(&args[1], &Type::I64, "ms 'net.tcp_connect_timeout'", ctx);
                Some(Type::Option(Box::new(Type::TcpStream)))
            }
            ("net", "udp_bind") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'net.udp_bind' membutuhkan 1 argumen (addr: str), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "addr 'net.udp_bind'", ctx);
                Some(Type::UdpSocket)
            }
            ("net", "dns_lookup") => {
                if args.is_empty() || args.len() > 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'net.dns_lookup' membutuhkan 1 atau 2 argumen (host: str, [rtype: str]), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "host 'net.dns_lookup'", ctx);
                if args.len() == 2 {
                    self.expect_arg_type(&args[1], &Type::Str, "rtype 'net.dns_lookup'", ctx);
                }
                Some(Type::List(Box::new(Type::Str)))
            }
            ("net", "tls_connect") => {
                if args.len() < 2 || args.len() > 4 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'net.tls_connect' membutuhkan 2 sampai 4 argumen (host: str, port: i64, [sni: str], [alpn: list[str]]), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "host 'net.tls_connect'", ctx);
                self.expect_arg_type(&args[1], &Type::I64, "port 'net.tls_connect'", ctx);
                if args.len() >= 3 {
                    self.expect_arg_type(&args[2], &Type::Str, "sni 'net.tls_connect'", ctx);
                }
                if args.len() == 4 {
                    self.expect_arg_type(
                        &args[3],
                        &Type::List(Box::new(Type::Str)),
                        "alpn 'net.tls_connect'",
                        ctx,
                    );
                }
                Some(Type::Map(Box::new(Type::Str), Box::new(Type::Str)))
            }
            ("ws", "listen") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'ws.listen' membutuhkan 1 argumen (addr: str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "addr 'ws.listen'", ctx);
                Some(Type::WsListener)
            }
            ("ws", "connect") => {
                if args.is_empty() || args.len() > 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'ws.connect' membutuhkan 1 atau 2 argumen (url: str, [headers: map[str, str]]), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "url 'ws.connect'", ctx);
                if args.len() == 2 {
                    let hdr_ty = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                    self.expect_arg_type(&args[1], &hdr_ty, "headers 'ws.connect'", ctx);
                }
                Some(Type::WsConn)
            }
            ("chan", "new") => {
                if args.is_empty() || args.len() > 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'chan.new' membutuhkan 1 atau 2 argumen (T, [cap: i64]), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                let elem_ty = self.resolve_type_arg_expr(&args[0], ctx)?;
                if args.len() == 2 {
                    self.expect_arg_type(&args[1], &Type::I64, "kapasitas 'chan.new'", ctx);
                }
                Some(Type::Chan(Box::new(elem_ty)))
            }
            ("sync", "mutex") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'sync.mutex' membutuhkan 1 argumen nilai awal, ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                let init_ty = self.check_expr(&args[0], None, ctx)?;
                if matches!(init_ty, Type::Void | Type::Error | Type::UncheckedTensor { .. }) {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[0].span,
                        format!("tipe '{}' tidak dapat dibungkus dengan 'sync.mutex'", init_ty),
                        None,
                    );
                    return None;
                }
                Some(Type::Mutex(Box::new(init_ty)))
            }
            ("sync", "rwlock") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'sync.rwlock' membutuhkan 1 argumen nilai awal, ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                let init_ty = self.check_expr(&args[0], None, ctx)?;
                if matches!(init_ty, Type::Void | Type::Error | Type::UncheckedTensor { .. }) {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[0].span,
                        format!("tipe '{}' tidak dapat dibungkus dengan 'sync.rwlock'", init_ty),
                        None,
                    );
                    return None;
                }
                Some(Type::RwLock(Box::new(init_ty)))
            }
            ("sync", "atomic_i64") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'sync.atomic_i64' membutuhkan 1 argumen i64, ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::I64, "nilai awal 'sync.atomic_i64'", ctx);
                Some(Type::AtomicI64)
            }
            ("sync", "atomic_bool") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'sync.atomic_bool' membutuhkan 1 argumen bool, ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Bool, "nilai awal 'sync.atomic_bool'", ctx);
                Some(Type::AtomicBool)
            }
            ("sync", "atomic_f64") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'sync.atomic_f64' membutuhkan 1 argumen f64, ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::F64, "nilai awal 'sync.atomic_f64'", ctx);
                Some(Type::AtomicF64)
            }
            ("proc", "run") | ("proc", "spawn") => {
                let is_spawn = method == "spawn";
                let ctx_name = if is_spawn { "proc.spawn" } else { "proc.run" };
                if args.len() != 2 && args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'{}' membutuhkan 2 atau 3 argumen (cmd: str, args: list[str], [env: map[str, str]]), ditemukan {}",
                            ctx_name,
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, &format!("cmd '{}'", ctx_name), ctx);
                self.expect_arg_type(
                    &args[1],
                    &Type::List(Box::new(Type::Str)),
                    &format!("args '{}'", ctx_name),
                    ctx,
                );
                if args.len() == 3 {
                    let env_ty = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                    self.expect_arg_type(&args[2], &env_ty, &format!("env '{}'", ctx_name), ctx);
                }
                Some(if is_spawn {
                    Type::ChildProc
                } else {
                    Type::ProcResult
                })
            }
            ("math", "pi" | "e") => {
                if !args.is_empty() {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'math.{}' tidak membutuhkan argumen, ditemukan {}", method, args.len()),
                        None,
                    );
                    return None;
                }
                Some(Type::F32)
            }
            ("math", "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "sqrt" | "floor" | "ceil" | "round" | "abs" | "exp" | "ln") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'math.{}' membutuhkan 1 argumen (x: f32), ditemukan {}", method, args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::F32, &format!("x 'math.{}'", method), ctx);
                Some(Type::F32)
            }
            ("math", "atan2" | "pow" | "min" | "max") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'math.{}' membutuhkan 2 argumen (a: f32, b: f32), ditemukan {}", method, args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::F32, &format!("arg1 'math.{}'", method), ctx);
                self.expect_arg_type(&args[1], &Type::F32, &format!("arg2 'math.{}'", method), ctx);
                Some(Type::F32)
            }
            ("math", "clamp") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'math.clamp' membutuhkan 3 argumen (x: f32, lo: f32, hi: f32), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::F32, "x 'math.clamp'", ctx);
                self.expect_arg_type(&args[1], &Type::F32, "lo 'math.clamp'", ctx);
                self.expect_arg_type(&args[2], &Type::F32, "hi 'math.clamp'", ctx);
                Some(Type::F32)
            }
            ("time", "now_ms") => {
                if !args.is_empty() {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'time.now_ms' tidak menerima argumen, ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                Some(Type::I64)
            }
            ("time", "now_iso") => {
                if !args.is_empty() {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'time.now_iso' tidak menerima argumen, ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                Some(Type::Str)
            }
            ("time", "sleep_ms") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'time.sleep_ms' membutuhkan 1 argumen ms (i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::I64, "durasi 'time.sleep_ms'", ctx);
                Some(Type::Void)
            }
            ("io", "eprint") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'io.eprint' membutuhkan 1 argumen, ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.check_expr(&args[0], None, ctx)?;
                Some(Type::Void)
            }
            ("io", "read_line") => {
                if !args.is_empty() {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'io.read_line' tidak menerima argumen, ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                Some(Type::Str)
            }
            ("io", "read_exact") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'io.read_exact' membutuhkan 1 argumen (n: i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::I64, "n 'io.read_exact'", ctx);
                Some(Type::Option(Box::new(Type::Bytes)))
            }
            ("io", "write_bytes") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'io.write_bytes' membutuhkan 1 argumen (data: Bytes), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Bytes, "data 'io.write_bytes'", ctx);
                Some(Type::I64)
            }
            ("db", "exec") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'db.exec' membutuhkan 2 argumen (path, sql), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "path 'db.exec'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "sql 'db.exec'", ctx);
                Some(Type::I64)
            }
            ("db", "exec_params") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'db.exec_params' membutuhkan 3 argumen (path, sql, params: list[str]), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "path 'db.exec_params'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "sql 'db.exec_params'", ctx);
                self.expect_arg_type(&args[2], &Type::List(Box::new(Type::Str)), "params 'db.exec_params'", ctx);
                Some(Type::I64)
            }
            ("db", "try_exec") | ("db", "try_exec_params") => {
                let n = if method == "try_exec" { 2 } else { 3 };
                if args.len() != n {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'db.{}' membutuhkan {} argumen, ditemukan {}", method, n, args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, &format!("path 'db.{}'", method), ctx);
                self.expect_arg_type(&args[1], &Type::Str, &format!("sql 'db.{}'", method), ctx);
                if n == 3 {
                    self.expect_arg_type(&args[2], &Type::List(Box::new(Type::Str)), &format!("params 'db.{}'", method), ctx);
                }
                Some(Type::Result(Box::new(Type::I64), Box::new(Type::Str)))
            }
            ("db", "query") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'db.query' membutuhkan 3 argumen (path, sql, RowSchema), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "path 'db.query'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "sql 'db.query'", ctx);
                self.check_db_query_schema_arg(&args[2], ctx)
                    .map(|schema_ty| Type::List(Box::new(schema_ty)))
            }
            ("db", "query_params") => {
                if args.len() != 4 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'db.query_params' membutuhkan 4 argumen (path, sql, params: list[str], RowSchema), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "path 'db.query_params'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "sql 'db.query_params'", ctx);
                self.expect_arg_type(&args[2], &Type::List(Box::new(Type::Str)), "params 'db.query_params'", ctx);
                self.check_db_query_schema_arg(&args[3], ctx)
                    .map(|schema_ty| Type::List(Box::new(schema_ty)))
            }
            ("db", "put_vec") => {
                if args.len() != 4 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'db.put_vec' membutuhkan 4 argumen (path, table, key, vec), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "path 'db.put_vec'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "table 'db.put_vec'", ctx);
                self.expect_arg_type(&args[2], &Type::Str, "key 'db.put_vec'", ctx);
                if let Some(vt) = self.check_expr(&args[3], None, ctx) {
                    match vt {
                        Type::Tensor(dims) if dims.len() == 1 => {}
                        other => {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                args[3].span,
                                format!("vektor 'db.put_vec' harus tensor 1D f32[D], ditemukan {}", other),
                                None,
                            );
                        }
                    }
                }
                Some(Type::Void)
            }
            ("db", "get_vec") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'db.get_vec' membutuhkan 3 argumen (path, table, key), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "path 'db.get_vec'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "table 'db.get_vec'", ctx);
                self.expect_arg_type(&args[2], &Type::Str, "key 'db.get_vec'", ctx);
                Some(Type::UncheckedTensor {
                    rank: Some(1),
                    source: "db.get_vec".to_string(),
                })
            }
            ("db", "load_vecs") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'db.load_vecs' membutuhkan 2 argumen (path, table), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "path 'db.load_vecs'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "table 'db.load_vecs'", ctx);
                Some(Type::UncheckedTensor {
                    rank: Some(2),
                    source: "db.load_vecs".to_string(),
                })
            }
            ("db", "load_vecs_by_keys") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'db.load_vecs_by_keys' membutuhkan 3 argumen (path, table, keys: list[str]), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "path 'db.load_vecs_by_keys'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "table 'db.load_vecs_by_keys'", ctx);
                self.expect_arg_type(
                    &args[2],
                    &Type::List(Box::new(Type::Str)),
                    "keys 'db.load_vecs_by_keys'",
                    ctx,
                );
                Some(Type::UncheckedTensor {
                    rank: Some(2),
                    source: "db.load_vecs_by_keys".to_string(),
                })
            }
            ("db", "vec_keys") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'db.vec_keys' membutuhkan 2 argumen (path, table), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "path 'db.vec_keys'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "table 'db.vec_keys'", ctx);
                Some(Type::List(Box::new(Type::Str)))
            }
            ("db", "delete_vec") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'db.delete_vec' membutuhkan 3 argumen (path, table, key), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "path 'db.delete_vec'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "table 'db.delete_vec'", ctx);
                self.expect_arg_type(&args[2], &Type::Str, "key 'db.delete_vec'", ctx);
                Some(Type::Bool)
            }
            ("mcp", "tool") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'mcp.tool' membutuhkan 3 argumen (name, description, handler_fn), ditemukan {}", args.len()),
                        Some("contoh handler: fn search_notes(input: SearchInput) -> SearchResult".to_string()),
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "nama tool 'mcp.tool'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "deskripsi 'mcp.tool'", ctx);
                let ExprKind::Ident(handler_name) = &args[2].kind else {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[2].span,
                        "argumen ketiga 'mcp.tool' harus berupa nama fungsi handler",
                        Some("handler mcp.tool menerima 0 argumen atau 1 parameter schema".to_string()),
                    );
                    return None;
                };
                let Some(sig) = self.functions.get(handler_name).cloned() else {
                    self.error(
                        codes::E0307_UNDEFINED_SYMBOL,
                        args[2].span,
                        format!("fungsi handler MCP '{}' tidak ditemukan", handler_name),
                        None,
                    );
                    return None;
                };
                let valid_params = sig.params.is_empty()
                    || (sig.params.len() == 1 && matches!(sig.params[0].1, Type::Schema(_)));
                if !valid_params {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[2].span,
                        format!(
                            "signature handler MCP '{}' tidak valid: harus 0 parameter atau 1 parameter schema",
                            handler_name
                        ),
                        None,
                    );
                    return None;
                }
                if !Self::is_mcp_serializable_type(&sig.return_type) {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[2].span,
                        format!(
                            "return type '{}' pada handler MCP '{}' tidak dapat diserialisasi ke JSON",
                            sig.return_type, handler_name
                        ),
                        None,
                    );
                    return None;
                }
                Some(Type::Void)
            }
            ("mcp", "serve_stdio") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'mcp.serve_stdio' membutuhkan 2 argumen (server_name, version), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "server_name 'mcp.serve_stdio'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "version 'mcp.serve_stdio'", ctx);
                Some(Type::Void)
            }
            ("mcp", "serve_http") => {
                if args.len() != 3 && args.len() != 4 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'mcp.serve_http' membutuhkan 3 atau 4 argumen (addr, server_name, version, [workers: i64]), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "addr 'mcp.serve_http'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "server_name 'mcp.serve_http'", ctx);
                self.expect_arg_type(&args[2], &Type::Str, "version 'mcp.serve_http'", ctx);
                if args.len() == 4 {
                    self.expect_arg_type(&args[3], &Type::I64, "workers 'mcp.serve_http'", ctx);
                }
                Some(Type::Void)
            }
            ("mcp", "dispatch_jsonrpc") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'mcp.dispatch_jsonrpc' membutuhkan 3 argumen (body, server_name, version), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "body 'mcp.dispatch_jsonrpc'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "server_name 'mcp.dispatch_jsonrpc'", ctx);
                self.expect_arg_type(&args[2], &Type::Str, "version 'mcp.dispatch_jsonrpc'", ctx);
                Some(Type::Str)
            }
            ("crypto", "sha256") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.sha256' membutuhkan 1 argumen (str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "input 'crypto.sha256'", ctx);
                Some(Type::Str)
            }
            ("crypto", "keccak256") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.keccak256' membutuhkan 1 argumen (data: Bytes), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Bytes, "data 'crypto.keccak256'", ctx);
                Some(Type::Str)
            }
            ("crypto", "ct_eq") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.ct_eq' membutuhkan 2 argumen (a: str, b: str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "arg1 'crypto.ct_eq'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "arg2 'crypto.ct_eq'", ctx);
                Some(Type::Bool)
            }
            ("crypto", "random_hex") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.random_hex' membutuhkan 1 argumen (n_bytes: i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::I64, "n_bytes 'crypto.random_hex'", ctx);
                Some(Type::Str)
            }
            ("crypto", "uuid4") => {
                if !args.is_empty() {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.uuid4' tidak menerima argumen, ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                Some(Type::Str)
            }
            ("crypto", "sha1") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.sha1' membutuhkan 1 argumen (str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "input 'crypto.sha1'", ctx);
                Some(Type::Str)
            }
            ("crypto", "hmac_sha256") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.hmac_sha256' membutuhkan 2 argumen (key: str, msg: str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "key 'crypto.hmac_sha256'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "msg 'crypto.hmac_sha256'", ctx);
                Some(Type::Str)
            }
            ("crypto", "jwt_sign") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.jwt_sign' membutuhkan 2 argumen (payload_json: str, secret: str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "payload_json 'crypto.jwt_sign'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "secret 'crypto.jwt_sign'", ctx);
                Some(Type::Str)
            }
            ("crypto", "jwt_verify") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.jwt_verify' membutuhkan 2 argumen (token: str, secret: str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "token 'crypto.jwt_verify'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "secret 'crypto.jwt_verify'", ctx);
                Some(Type::Option(Box::new(Type::Str)))
            }
            ("crypto", "aes_gcm_encrypt") => {
                if args.len() != 4 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.aes_gcm_encrypt' membutuhkan 4 argumen (key: Bytes, nonce: Bytes, plaintext: Bytes, aad: Bytes), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Bytes, "key 'crypto.aes_gcm_encrypt'", ctx);
                self.expect_arg_type(&args[1], &Type::Bytes, "nonce 'crypto.aes_gcm_encrypt'", ctx);
                self.expect_arg_type(&args[2], &Type::Bytes, "plaintext 'crypto.aes_gcm_encrypt'", ctx);
                self.expect_arg_type(&args[3], &Type::Bytes, "aad 'crypto.aes_gcm_encrypt'", ctx);
                Some(Type::Bytes)
            }
            ("crypto", "aes_gcm_decrypt") => {
                if args.len() != 4 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.aes_gcm_decrypt' membutuhkan 4 argumen (key: Bytes, nonce: Bytes, ciphertext_with_tag: Bytes, aad: Bytes), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Bytes, "key 'crypto.aes_gcm_decrypt'", ctx);
                self.expect_arg_type(&args[1], &Type::Bytes, "nonce 'crypto.aes_gcm_decrypt'", ctx);
                self.expect_arg_type(&args[2], &Type::Bytes, "ciphertext_with_tag 'crypto.aes_gcm_decrypt'", ctx);
                self.expect_arg_type(&args[3], &Type::Bytes, "aad 'crypto.aes_gcm_decrypt'", ctx);
                Some(Type::Option(Box::new(Type::Bytes)))
            }
            ("crypto", "hkdf_sha256") => {
                if args.len() != 4 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.hkdf_sha256' membutuhkan 4 argumen (ikm: Bytes, salt: Bytes, info: Bytes, length: i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Bytes, "ikm 'crypto.hkdf_sha256'", ctx);
                self.expect_arg_type(&args[1], &Type::Bytes, "salt 'crypto.hkdf_sha256'", ctx);
                self.expect_arg_type(&args[2], &Type::Bytes, "info 'crypto.hkdf_sha256'", ctx);
                self.expect_arg_type(&args[3], &Type::I64, "length 'crypto.hkdf_sha256'", ctx);
                Some(Type::Bytes)
            }
            ("crypto", "sha256_bytes") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.sha256_bytes' membutuhkan 1 argumen (data: Bytes), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Bytes, "data 'crypto.sha256_bytes'", ctx);
                Some(Type::Bytes)
            }
            ("crypto", "hmac_sha256_bytes") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.hmac_sha256_bytes' membutuhkan 2 argumen (key: Bytes, data: Bytes), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Bytes, "key 'crypto.hmac_sha256_bytes'", ctx);
                self.expect_arg_type(&args[1], &Type::Bytes, "data 'crypto.hmac_sha256_bytes'", ctx);
                Some(Type::Bytes)
            }
            ("crypto", "blake2b") => {
                if args.len() != 4 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.blake2b' membutuhkan 4 argumen (data: Bytes, key: Bytes, person: Bytes, digest_size: i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Bytes, "data 'crypto.blake2b'", ctx);
                self.expect_arg_type(&args[1], &Type::Bytes, "key 'crypto.blake2b'", ctx);
                self.expect_arg_type(&args[2], &Type::Bytes, "person 'crypto.blake2b'", ctx);
                self.expect_arg_type(&args[3], &Type::I64, "digest_size 'crypto.blake2b'", ctx);
                Some(Type::Bytes)
            }
            ("crypto", "pbkdf2_sha256") => {
                if args.len() != 4 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.pbkdf2_sha256' membutuhkan 4 argumen (password: Bytes, salt: Bytes, iterations: i64, length: i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Bytes, "password 'crypto.pbkdf2_sha256'", ctx);
                self.expect_arg_type(&args[1], &Type::Bytes, "salt 'crypto.pbkdf2_sha256'", ctx);
                self.expect_arg_type(&args[2], &Type::I64, "iterations 'crypto.pbkdf2_sha256'", ctx);
                self.expect_arg_type(&args[3], &Type::I64, "length 'crypto.pbkdf2_sha256'", ctx);
                Some(Type::Bytes)
            }
            ("crypto", "scrypt") => {
                if args.len() != 6 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.scrypt' membutuhkan 6 argumen (password: Bytes, salt: Bytes, n: i64, r: i64, p: i64, length: i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Bytes, "password 'crypto.scrypt'", ctx);
                self.expect_arg_type(&args[1], &Type::Bytes, "salt 'crypto.scrypt'", ctx);
                self.expect_arg_type(&args[2], &Type::I64, "n 'crypto.scrypt'", ctx);
                self.expect_arg_type(&args[3], &Type::I64, "r 'crypto.scrypt'", ctx);
                self.expect_arg_type(&args[4], &Type::I64, "p 'crypto.scrypt'", ctx);
                self.expect_arg_type(&args[5], &Type::I64, "length 'crypto.scrypt'", ctx);
                Some(Type::Bytes)
            }
            ("crypto", "argon2id") => {
                if args.len() != 6 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.argon2id' membutuhkan 6 argumen (password: Bytes, salt: Bytes, mem_kib: i64, iterations: i64, parallelism: i64, length: i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Bytes, "password 'crypto.argon2id'", ctx);
                self.expect_arg_type(&args[1], &Type::Bytes, "salt 'crypto.argon2id'", ctx);
                self.expect_arg_type(&args[2], &Type::I64, "mem_kib 'crypto.argon2id'", ctx);
                self.expect_arg_type(&args[3], &Type::I64, "iterations 'crypto.argon2id'", ctx);
                self.expect_arg_type(&args[4], &Type::I64, "parallelism 'crypto.argon2id'", ctx);
                self.expect_arg_type(&args[5], &Type::I64, "length 'crypto.argon2id'", ctx);
                Some(Type::Bytes)
            }
            ("crypto", "p256_keypair") => {
                if !args.is_empty() {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.p256_keypair' tidak membutuhkan argumen, ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                Some(Type::Map(Box::new(Type::Str), Box::new(Type::Str)))
            }
            ("crypto", "p256_sign") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.p256_sign' membutuhkan 2 argumen (priv_hex: str, msg: Bytes), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "priv_hex 'crypto.p256_sign'", ctx);
                self.expect_arg_type(&args[1], &Type::Bytes, "msg 'crypto.p256_sign'", ctx);
                Some(Type::Bytes)
            }
            ("crypto", "p256_verify") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.p256_verify' membutuhkan 3 argumen (pub_hex: str, msg: Bytes, sig: Bytes), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "pub_hex 'crypto.p256_verify'", ctx);
                self.expect_arg_type(&args[1], &Type::Bytes, "msg 'crypto.p256_verify'", ctx);
                self.expect_arg_type(&args[2], &Type::Bytes, "sig 'crypto.p256_verify'", ctx);
                Some(Type::Bool)
            }
            ("crypto", "p256_ecdh") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.p256_ecdh' membutuhkan 2 argumen (priv_hex: str, peer_pub_hex: str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "priv_hex 'crypto.p256_ecdh'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "peer_pub_hex 'crypto.p256_ecdh'", ctx);
                Some(Type::Bytes)
            }
            ("crypto", "p256_pub_valid") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.p256_pub_valid' membutuhkan 1 argumen (pub_hex: str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "pub_hex 'crypto.p256_pub_valid'", ctx);
                Some(Type::Bool)
            }
            ("crypto", "x25519_keypair") => {
                if !args.is_empty() {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.x25519_keypair' tidak membutuhkan argumen, ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                Some(Type::Map(Box::new(Type::Str), Box::new(Type::Str)))
            }
            ("crypto", "x25519_dh") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.x25519_dh' membutuhkan 2 argumen (priv_hex: str, peer_pub_hex: str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "priv_hex 'crypto.x25519_dh'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "peer_pub_hex 'crypto.x25519_dh'", ctx);
                Some(Type::Bytes)
            }
            ("crypto", "aes_cbc_encrypt") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.aes_cbc_encrypt' membutuhkan 3 argumen (key: Bytes, iv: Bytes, plaintext: Bytes), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Bytes, "key 'crypto.aes_cbc_encrypt'", ctx);
                self.expect_arg_type(&args[1], &Type::Bytes, "iv 'crypto.aes_cbc_encrypt'", ctx);
                self.expect_arg_type(&args[2], &Type::Bytes, "plaintext 'crypto.aes_cbc_encrypt'", ctx);
                Some(Type::Bytes)
            }
            ("crypto", "aes_cfb8_encrypt") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.aes_cfb8_encrypt' membutuhkan 3 argumen (key: Bytes, iv: Bytes, plaintext: Bytes), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Bytes, "key 'crypto.aes_cfb8_encrypt'", ctx);
                self.expect_arg_type(&args[1], &Type::Bytes, "iv 'crypto.aes_cfb8_encrypt'", ctx);
                self.expect_arg_type(&args[2], &Type::Bytes, "plaintext 'crypto.aes_cfb8_encrypt'", ctx);
                Some(Type::Bytes)
            }
            ("crypto", "aes_cfb8_decrypt") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.aes_cfb8_decrypt' membutuhkan 3 argumen (key: Bytes, iv: Bytes, ciphertext: Bytes), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Bytes, "key 'crypto.aes_cfb8_decrypt'", ctx);
                self.expect_arg_type(&args[1], &Type::Bytes, "iv 'crypto.aes_cfb8_decrypt'", ctx);
                self.expect_arg_type(&args[2], &Type::Bytes, "ciphertext 'crypto.aes_cfb8_decrypt'", ctx);
                Some(Type::Bytes)
            }
            ("crypto", "aes_cbc_decrypt") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'crypto.aes_cbc_decrypt' membutuhkan 3 argumen (key: Bytes, iv: Bytes, ciphertext: Bytes), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Bytes, "key 'crypto.aes_cbc_decrypt'", ctx);
                self.expect_arg_type(&args[1], &Type::Bytes, "iv 'crypto.aes_cbc_decrypt'", ctx);
                self.expect_arg_type(&args[2], &Type::Bytes, "ciphertext 'crypto.aes_cbc_decrypt'", ctx);
                Some(Type::Option(Box::new(Type::Bytes)))
            }
            ("regex", "is_match" | "match") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'regex.{}' membutuhkan 2 argumen (pattern: str, text: str), ditemukan {}",
                            method,
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "pattern 'regex'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "text 'regex'", ctx);
                Some(Type::Bool)
            }
            ("regex", "find") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'regex.find' membutuhkan 2 argumen (pattern: str, text: str), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "pattern 'regex.find'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "text 'regex.find'", ctx);
                Some(Type::Option(Box::new(Type::Str)))
            }
            ("regex", "find_all") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'regex.find_all' membutuhkan 2 argumen (pattern: str, text: str), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "pattern 'regex.find_all'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "text 'regex.find_all'", ctx);
                Some(Type::List(Box::new(Type::Str)))
            }
            ("regex", "replace") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'regex.replace' membutuhkan 3 argumen (pattern: str, text: str, repl: str), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "pattern 'regex.replace'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "text 'regex.replace'", ctx);
                self.expect_arg_type(&args[2], &Type::Str, "repl 'regex.replace'", ctx);
                Some(Type::Str)
            }
            ("regex", "captures") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'regex.captures' membutuhkan 2 argumen (pattern: str, text: str), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "pattern 'regex.captures'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "text 'regex.captures'", ctx);
                Some(Type::Option(Box::new(Type::List(Box::new(Type::Str)))))
            }
            ("url", "parse") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'url.parse' membutuhkan 1 argumen (raw: str), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "raw 'url.parse'", ctx);
                Some(Type::Map(Box::new(Type::Str), Box::new(Type::Str)))
            }
            ("url", "encode" | "decode") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'url.{}' membutuhkan 1 argumen (s: str), ditemukan {}",
                            method,
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "s 'url'", ctx);
                Some(Type::Str)
            }
            ("url", "build_query") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'url.build_query' membutuhkan 1 argumen (params: map[str, str]), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(
                    &args[0],
                    &Type::Map(Box::new(Type::Str), Box::new(Type::Str)),
                    "params 'url.build_query'",
                    ctx,
                );
                Some(Type::Str)
            }
            ("gzip", "compress" | "decompress") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'gzip.{}' membutuhkan 1 argumen (data: Bytes), ditemukan {}", method, args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Bytes, "data 'gzip'", ctx);
                Some(Type::Bytes)
            }
            ("zip", "create") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'zip.create' membutuhkan 1 argumen (entries: map[str, Bytes]), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let expected = Type::Map(Box::new(Type::Str), Box::new(Type::Bytes));
                self.expect_arg_type(&args[0], &expected, "entries 'zip.create'", ctx);
                Some(Type::Bytes)
            }
            ("zip", "extract") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'zip.extract' membutuhkan 1 argumen (archive: Bytes), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Bytes, "archive 'zip.extract'", ctx);
                Some(Type::Map(Box::new(Type::Str), Box::new(Type::Bytes)))
            }
            ("zip", "list") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'zip.list' membutuhkan 1 argumen (archive: Bytes), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Bytes, "archive 'zip.list'", ctx);
                Some(Type::List(Box::new(Type::Str)))
            }
            ("ffi", "null") => {
                if !args.is_empty() {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'ffi.null' tidak menerima argumen, ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                Some(Type::Ptr)
            }
            ("ffi", "is_null") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'ffi.is_null' membutuhkan 1 argumen (p: Ptr), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Ptr, "pointer 'ffi.is_null'", ctx);
                Some(Type::Bool)
            }
            ("ffi", "to_int") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'ffi.to_int' membutuhkan 1 argumen (p: Ptr), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Ptr, "pointer 'ffi.to_int'", ctx);
                Some(Type::I64)
            }
            ("ffi", "from_int") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'ffi.from_int' membutuhkan 1 argumen (addr: i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::I64, "alamat 'ffi.from_int'", ctx);
                Some(Type::Ptr)
            }
            ("ffi", "dlopen") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'ffi.dlopen' membutuhkan 1 argumen (path: str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "path 'ffi.dlopen'", ctx);
                Some(Type::Ptr)
            }
            ("ffi", "dlsym") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'ffi.dlsym' membutuhkan 2 argumen (handle: Ptr, symbol: str), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Ptr, "handle 'ffi.dlsym'", ctx);
                self.expect_arg_type(&args[1], &Type::Str, "symbol 'ffi.dlsym'", ctx);
                Some(Type::Ptr)
            }
            ("ffi", "dlclose") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'ffi.dlclose' membutuhkan 1 argumen (handle: Ptr), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Ptr, "handle 'ffi.dlclose'", ctx);
                Some(Type::Void)
            }
            ("ffi", "bytes_ptr") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'ffi.bytes_ptr' membutuhkan 1 argumen (data: Bytes), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Bytes, "data 'ffi.bytes_ptr'", ctx);
                Some(Type::Ptr)
            }
            ("ffi", "bytes_from_ptr") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'ffi.bytes_from_ptr' membutuhkan 2 argumen (ptr: Ptr, len: i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Ptr, "ptr 'ffi.bytes_from_ptr'", ctx);
                self.expect_arg_type(&args[1], &Type::I64, "len 'ffi.bytes_from_ptr'", ctx);
                Some(Type::Bytes)
            }
            ("ffi", "alloc") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'ffi.alloc' membutuhkan 1 argumen (size: i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::I64, "size 'ffi.alloc'", ctx);
                Some(Type::Ptr)
            }
            ("ffi", "free") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'ffi.free' membutuhkan 1 argumen (ptr: Ptr), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Ptr, "ptr 'ffi.free'", ctx);
                Some(Type::Void)
            }
            ("ffi", "read_i64") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'ffi.read_i64' membutuhkan 2 argumen (ptr: Ptr, offset: i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Ptr, "ptr 'ffi.read_i64'", ctx);
                self.expect_arg_type(&args[1], &Type::I64, "offset 'ffi.read_i64'", ctx);
                Some(Type::I64)
            }
            ("ffi", "write_i64") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'ffi.write_i64' membutuhkan 3 argumen (ptr: Ptr, offset: i64, val: i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Ptr, "ptr 'ffi.write_i64'", ctx);
                self.expect_arg_type(&args[1], &Type::I64, "offset 'ffi.write_i64'", ctx);
                self.expect_arg_type(&args[2], &Type::I64, "val 'ffi.write_i64'", ctx);
                Some(Type::Void)
            }
            ("ffi", "read_f32") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'ffi.read_f32' membutuhkan 2 argumen (ptr: Ptr, offset: i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Ptr, "ptr 'ffi.read_f32'", ctx);
                self.expect_arg_type(&args[1], &Type::I64, "offset 'ffi.read_f32'", ctx);
                Some(Type::F32)
            }
            ("ffi", "write_f32") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'ffi.write_f32' membutuhkan 3 argumen (ptr: Ptr, offset: i64, val: f32), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Ptr, "ptr 'ffi.write_f32'", ctx);
                self.expect_arg_type(&args[1], &Type::I64, "offset 'ffi.write_f32'", ctx);
                self.expect_arg_type(&args[2], &Type::F32, "val 'ffi.write_f32'", ctx);
                Some(Type::Void)
            }
            ("ffi", "read_u32") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'ffi.read_u32' membutuhkan 2 argumen (ptr: Ptr, offset: i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Ptr, "ptr 'ffi.read_u32'", ctx);
                self.expect_arg_type(&args[1], &Type::I64, "offset 'ffi.read_u32'", ctx);
                Some(Type::I64)
            }
            ("ffi", "write_u32") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'ffi.write_u32' membutuhkan 3 argumen (ptr: Ptr, offset: i64, val: i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Ptr, "ptr 'ffi.write_u32'", ctx);
                self.expect_arg_type(&args[1], &Type::I64, "offset 'ffi.write_u32'", ctx);
                self.expect_arg_type(&args[2], &Type::I64, "val 'ffi.write_u32'", ctx);
                Some(Type::Void)
            }
            ("ffi", "read_u8") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'ffi.read_u8' membutuhkan 2 argumen (ptr: Ptr, offset: i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Ptr, "ptr 'ffi.read_u8'", ctx);
                self.expect_arg_type(&args[1], &Type::I64, "offset 'ffi.read_u8'", ctx);
                Some(Type::I64)
            }
            ("ffi", "write_u8") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'ffi.write_u8' membutuhkan 3 argumen (ptr: Ptr, offset: i64, val: i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Ptr, "ptr 'ffi.write_u8'", ctx);
                self.expect_arg_type(&args[1], &Type::I64, "offset 'ffi.write_u8'", ctx);
                self.expect_arg_type(&args[2], &Type::I64, "val 'ffi.write_u8'", ctx);
                Some(Type::Void)
            }
            ("ffi", "read_ptr") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'ffi.read_ptr' membutuhkan 2 argumen (ptr: Ptr, offset: i64), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Ptr, "ptr 'ffi.read_ptr'", ctx);
                self.expect_arg_type(&args[1], &Type::I64, "offset 'ffi.read_ptr'", ctx);
                Some(Type::Ptr)
            }
            ("ffi", "write_ptr") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'ffi.write_ptr' membutuhkan 3 argumen (ptr: Ptr, offset: i64, val: Ptr), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Ptr, "ptr 'ffi.write_ptr'", ctx);
                self.expect_arg_type(&args[1], &Type::I64, "offset 'ffi.write_ptr'", ctx);
                self.expect_arg_type(&args[2], &Type::Ptr, "val 'ffi.write_ptr'", ctx);
                Some(Type::Void)
            }
            ("ffi", "callback") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'ffi.callback' membutuhkan 1 argumen (fn_name), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let ExprKind::Ident(fn_name) = &args[0].kind else {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        args[0].span,
                        "argumen 'ffi.callback' harus berupa nama fungsi",
                        None,
                    );
                    return None;
                };
                let Some(sig) = self.functions.get(fn_name).cloned() else {
                    self.error(
                        codes::E0307_UNDEFINED_SYMBOL,
                        args[0].span,
                        format!("fungsi callback '{}' tidak ditemukan", fn_name),
                        None,
                    );
                    return None;
                };
                if sig.is_extern || fn_name == "main" {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        args[0].span,
                        format!("'ffi.callback' hanya menerima fungsi Mora (bukan extern fn atau main), ditemukan '{}'", fn_name),
                        None,
                    );
                    return None;
                }
                for (pname, pty) in &sig.params {
                    if !self.is_c_ffi_type(pty, false) {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[0].span,
                            format!(
                                "parameter '{}' ({}) pada callback '{}' tidak didukung di ABI C",
                                pname, pty, fn_name
                            ),
                            Some("callback C hanya mendukung tipe ABI C: i64, f32, bool, str, Ptr, f32[...], dan schema C-ABI datar".to_string()),
                        );
                    }
                }
                if !self.is_c_ffi_type(&sig.return_type, true) {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[0].span,
                        format!(
                            "tipe kembalian callback '{}' ({}) tidak didukung di ABI C",
                            fn_name, sig.return_type
                        ),
                        Some("callback C hanya mendukung tipe ABI C: i64, f32, bool, str, Ptr, void, f32[...], dan schema C-ABI datar".to_string()),
                    );
                }
                Some(Type::Ptr)
            }
            ("autograd", "reset") => {
                if !args.is_empty() {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'autograd.reset' tidak menerima argumen, ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                Some(Type::Void)
            }
            ("autograd", "track") | ("autograd", "detach") | ("autograd", "grad") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'autograd.{}' membutuhkan 1 argumen tensor, ditemukan {}",
                            method,
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                let t = self.check_expr(&args[0], None, ctx)?;
                if matches!(t, Type::Tensor(_)) {
                    Some(t)
                } else {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[0].span,
                        format!("'autograd.{}' mengharapkan tensor f32[...], ditemukan {}", method, t),
                        None,
                    );
                    None
                }
            }
            ("autograd", "backward") => {
                if args.len() != 1 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'autograd.backward' membutuhkan 1 argumen skalar f32, ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                let t = self.check_expr(&args[0], Some(&Type::F32), ctx)?;
                if t != Type::F32 {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[0].span,
                        format!("'autograd.backward' mengharapkan skalar f32, ditemukan {}", t),
                        Some("kurangi tensor menjadi skalar dengan `mse_loss`, `cross_entropy`, `mean`, atau `sum`".to_string()),
                    );
                    return None;
                }
                Some(Type::Void)
            }
            ("py", "eval") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'py.eval' membutuhkan 2 argumen (expr: str, TargetType), ditemukan {}",
                            args.len()
                        ),
                        Some("contoh: `let r: Result = py.eval(\"1 + 2\", i64)`".to_string()),
                    );
                    return None;
                }
                if let Some(et) = self.check_expr(&args[0], Some(&Type::Str), ctx) {
                    if et != Type::Str {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[0].span,
                            format!("ekspresi 'py.eval' harus bertipe 'str', ditemukan {}", et),
                            None,
                        );
                    }
                }
                self.resolve_type_arg_expr(&args[1], ctx)
            }
            ("py", "call") => {
                if args.len() != 3 && args.len() != 4 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'py.call' membutuhkan 3 atau 4 argumen (module, func, [arg], TargetType), ditemukan {}",
                            args.len()
                        ),
                        Some("contoh: `py.call(\"math\", \"sqrt\", 16.0, f32)`".to_string()),
                    );
                    return None;
                }
                if let Some(mt) = self.check_expr(&args[0], Some(&Type::Str), ctx) {
                    if mt != Type::Str {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[0].span,
                            format!("nama modul 'py.call' harus bertipe 'str', ditemukan {}", mt),
                            None,
                        );
                    }
                }
                if let Some(ft) = self.check_expr(&args[1], Some(&Type::Str), ctx) {
                    if ft != Type::Str {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            args[1].span,
                            format!("nama fungsi 'py.call' harus bertipe 'str', ditemukan {}", ft),
                            None,
                        );
                    }
                }
                if args.len() == 4 {
                    if let Some(at) = self.check_expr(&args[2], None, ctx) {
                        if matches!(
                            at,
                            Type::Void
                                | Type::Error
                                | Type::Request
                                | Type::Response
                                | Type::Task(_)
                                | Type::Chan(_)
                                | Type::Mutex(_)
                                | Type::RwLock(_)
                                | Type::AtomicI64
                                | Type::AtomicBool
                                | Type::AtomicF64
                                | Type::UnixListener
                                | Type::UnixStream
                                | Type::TcpListener
                                | Type::TcpStream
                                | Type::UdpSocket
                                | Type::WsListener
                                | Type::WsConn
                                | Type::Bytes
                                | Type::UncheckedTensor { .. }
                        ) {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                args[2].span,
                                format!("argumen bertipe '{}' tidak dapat dikirim ke 'py.call'", at),
                                None,
                            );
                        }
                    }
                }
                self.resolve_type_arg_expr(&args[args.len() - 1], ctx)
            }
            _ => {
                self.error(
                    codes::E0307_UNDEFINED_SYMBOL,
                    field_span,
                    format!("fungsi '{}.{}' tidak dikenal", ns, method),
                    None,
                );
                None
            }
        }
    }

    fn resolve_decide_target_expr(&mut self, expr: &Expr) -> Option<Type> {
        let ExprKind::Ident(name) = &expr.kind else {
            self.error(
                codes::E0306_TYPE_MISMATCH,
                expr.span,
                "target 'llm.decide' harus berupa nama enum, schema, atau tipe skalar (bool, f64, f32, i64)",
                Some("contoh: `llm.decide(\"prompt\", Sentiment)` atau `llm.decide(\"prompt\", bool)`".to_string()),
            );
            return None;
        };
        let resolved = match name.as_str() {
            "bool" => Type::Bool,
            "f64" => Type::F64,
            "f32" => Type::F32,
            "i64" => Type::I64,
            _ if self.enums.contains_key(name) => {
                if let Some(def) = self.enums.get(name) {
                    if let Some((vname, _)) = def.variants.iter().find(|(_, fs)| !fs.is_empty()) {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            expr.span,
                            format!(
                                "enum '{}' untuk 'llm.decide' hanya boleh memiliki unit-variant (varian '{}' memiliki field)",
                                name, vname
                            ),
                            None,
                        );
                        return None;
                    }
                }
                Type::Enum(name.clone())
            }
            _ if self.schemas.contains_key(name) => Type::Schema(name.clone()),
            _ => {
                self.error(
                    codes::E0307_UNDEFINED_SYMBOL,
                    expr.span,
                    format!("target '{}' pada 'llm.decide' tidak ditemukan", name),
                    None,
                );
                return None;
            }
        };
        self.resolved_type_args
            .insert((expr.span.start, expr.span.end), resolved.clone());
        Some(resolved)
    }
}
