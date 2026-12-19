// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::cell::RefCell;
use std::rc::Rc;

use crate::ast::*;
use crate::autograd::TapeOp;
use crate::diagnostic::RuntimeError;
use crate::span::Span;
use crate::tensor::{MatmulOut, Tensor};
use crate::types::Type;
use crate::value::{
    ChanHandle, ChanInner, MutexHandle, RwLockHandle, TcpListenerHandle, TcpStreamHandle,
    UnixListenerHandle, UnixStreamHandle, Value, WsConnHandle, WsListenerHandle,
};

use super::eval::{collect_lvalue_path, eval_expr, map_key_to_value, navigate_mut, value_to_map_key};
use super::namespaces::{call_namespace_eval, eval_llm_stream_args, run_llm_stream};
use super::server::serve_http;
use super::{call_user_fn, call_user_fn_inner, Env, SharedState};

pub(super) async fn eval_spawn_expr(
    shared: Rc<SharedState>,
    expr: &Expr,
    env: &mut Env,
    span: Span,
) -> Result<Value, RuntimeError> {
    if let ExprKind::EnumCtor {
        enum_name,
        variant,
        args,
        ..
    } = &expr.kind
    {
        let target_name = if enum_name == "Self" {
            env.impl_target.clone().ok_or_else(|| {
                RuntimeError::new("runtime", "'Self' hanya valid di dalam blok 'impl'")
                    .with_span(span)
            })?
        } else {
            enum_name.clone()
        };
        let method_key = impl_method_key(&target_name, variant);
        if shared.fn_decls.contains_key(&method_key) {
            let mut evaluated_args = Vec::with_capacity(args.len());
            for arg in args {
                evaluated_args.push(eval_expr(shared.clone(), arg, env).await?);
            }
            let handle = tokio::task::spawn_local(async move {
                call_user_fn(shared, &method_key, evaluated_args, span).await
            });
            return Ok(Value::Task(Rc::new(RefCell::new(Some(handle)))));
        }
    }
    Err(RuntimeError::new(
        "runtime",
        "spawn hanya mendukung pemanggilan fungsi, method, atau namespace (llm/http)",
    )
    .with_span(span))
}

pub(super) fn expr_is_lvalue(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Ident(_) => true,
        ExprKind::Index { object, .. } | ExprKind::Field { object, .. } => expr_is_lvalue(object),
        _ => false,
    }
}

pub(super) async fn eval_spawn_call(
    shared: Rc<SharedState>,
    callee: &Expr,
    args: &[Expr],
    env: &mut Env,
    span: Span,
) -> Result<Value, RuntimeError> {
    // Evaluate arguments eagerly in caller before spawning on LocalSet
    if let ExprKind::Field { object, field, .. } = &callee.kind {
        if let ExprKind::Ident(ns) = &object.kind {
            if env.get(ns).is_none() {
                if ns == "llm" && field == "stream" {
                    let (prompt, handler_name) =
                        eval_llm_stream_args(shared.clone(), args, env, span).await?;
                    let sh = shared.clone();
                    let handle = tokio::task::spawn_local(async move {
                        run_llm_stream(sh, prompt, handler_name, span).await
                    });
                    return Ok(Value::Task(Rc::new(RefCell::new(Some(handle)))));
                }
                let ns_s = ns.clone();
                let method_s = field.clone();
                let mut evaluated = Vec::with_capacity(args.len());
                let mut type_arg = None;
                for (i, a) in args.iter().enumerate() {
                    let is_type_arg = (i == 1
                        && ((ns_s == "llm" && (method_s == "ask" || method_s == "decide"))
                            || (ns_s == "json" && (method_s == "parse" || method_s == "try_parse"))
                            || (ns_s == "toml" && method_s == "parse")
                            || (ns_s == "yaml" && method_s == "parse")
                            || (ns_s == "http" && method_s == "get_json")))
                        || (ns_s == "llm" && method_s == "decide_many" && i == 2)
                        || (ns_s == "db" && method_s == "query" && i == 2)
                        || (ns_s == "db" && method_s == "query_params" && i == 3)
                        || (ns_s == "py" && method_s == "eval" && i == 1)
                        || (ns_s == "py" && method_s == "call" && i + 1 == args.len())
                        || (ns_s == "chan" && method_s == "new" && i == 0);
                    if is_type_arg {
                        type_arg = shared
                            .resolved_type_args
                            .get(&(a.span.start, a.span.end))
                            .cloned()
                            .or_else(|| match &a.kind {
                                ExprKind::Ident(sname) => Some(Type::Schema(sname.clone())),
                                _ => None,
                            });
                        continue;
                    }
                    evaluated.push(eval_expr(shared.clone(), a, env).await?);
                }
                let sh = shared.clone();
                let rdims_snapshot = env.runtime_dims.clone();
                let sdims_snapshot = env.sig_dims.clone();
                let handle = tokio::task::spawn_local(async move {
                    let mut tmp_rdims = rdims_snapshot;
                    call_namespace_eval(
                        sh,
                        &ns_s,
                        &method_s,
                        evaluated,
                        type_arg,
                        &mut tmp_rdims,
                        &sdims_snapshot,
                        span,
                    )
                    .await
                });
                return Ok(Value::Task(Rc::new(RefCell::new(Some(handle)))));
            }
        }
    }

    if let ExprKind::Field { object, field, .. } = &callee.kind {
        let obj = eval_expr(shared.clone(), object, env).await?;
        let type_name = match &obj {
            Value::Schema { name, .. } => Some(name.clone()),
            Value::Enum { enum_name, .. } => Some(enum_name.clone()),
            _ => None,
        };
        if let Some(tname) = type_name {
            let method_key = impl_method_key(&tname, field);
            if shared.fn_decls.contains_key(&method_key) {
                if shared.method_receivers.get(&method_key).copied() == Some(SelfKind::MutValue) {
                    return Err(RuntimeError::new(
                        "runtime",
                        "spawn tidak mendukung method 'var self'",
                    )
                    .with_span(span));
                }
                let mut evaluated_args = Vec::with_capacity(args.len() + 1);
                evaluated_args.push(obj);
                for arg in args {
                    evaluated_args.push(eval_expr(shared.clone(), arg, env).await?);
                }
                let handle = tokio::task::spawn_local(async move {
                    call_user_fn(shared, &method_key, evaluated_args, span).await
                });
                return Ok(Value::Task(Rc::new(RefCell::new(Some(handle)))));
            }
        }
        return Err(RuntimeError::new(
            "runtime",
            "spawn hanya mendukung pemanggilan fungsi, method, atau namespace (llm/http)",
        )
        .with_span(span));
    }

    let ExprKind::Ident(fn_name) = &callee.kind else {
        return Err(RuntimeError::new(
            "runtime",
            "spawn hanya mendukung pemanggilan fungsi atau namespace (llm/http)",
        )
        .with_span(span));
    };

    let mut evaluated_args = Vec::with_capacity(args.len());
    for arg in args {
        evaluated_args.push(eval_expr(shared.clone(), arg, env).await?);
    }

    let fn_name_owned = fn_name.clone();
    let handle = tokio::task::spawn_local(async move {
        call_user_fn(shared, &fn_name_owned, evaluated_args, span).await
    });
    Ok(Value::Task(Rc::new(RefCell::new(Some(handle)))))
}

pub(super) async fn eval_call(
    shared: Rc<SharedState>,
    callee: &Expr,
    args: &[Expr],
    env: &mut Env,
    span: Span,
) -> Result<Value, RuntimeError> {
    if let ExprKind::Field { object, field, .. } = &callee.kind {
        if let ExprKind::Ident(ns) = &object.kind {
            if env.get(ns).is_none() {
                if ns == "http" && field == "serve" {
                    let Value::Str(addr) = eval_expr(shared.clone(), &args[0], env).await? else {
                        return Err(
                            RuntimeError::new("http", "alamat http.serve harus str")
                                .with_span(span),
                        );
                    };
                    let ExprKind::Ident(handler_name) = &args[1].kind else {
                        return Err(RuntimeError::new(
                            "http",
                            "handler http.serve harus berupa nama fungsi",
                        )
                        .with_span(span));
                    };
                    let workers = if args.len() == 3 {
                        let Value::Int(w) = eval_expr(shared.clone(), &args[2], env).await? else {
                            return Err(RuntimeError::new(
                                "http",
                                "workers http.serve harus i64",
                            )
                            .with_span(span));
                        };
                        Some(w)
                    } else {
                        None
                    };
                    return serve_http(shared, addr.as_str(), handler_name, workers, span).await;
                }
                if ns == "llm" && field == "stream" {
                    let (prompt, handler_name) =
                        eval_llm_stream_args(shared.clone(), args, env, span).await?;
                    return run_llm_stream(shared, prompt, handler_name, span).await;
                }
                if ns == "mcp" {
                    match field.as_str() {
                        "tool" => {
                            let Value::Str(tool_name) =
                                eval_expr(shared.clone(), &args[0], env).await?
                            else {
                                return Err(
                                    RuntimeError::new("mcp", "nama mcp.tool harus str").with_span(span),
                                );
                            };
                            let Value::Str(description) =
                                eval_expr(shared.clone(), &args[1], env).await?
                            else {
                                return Err(RuntimeError::new(
                                    "mcp",
                                    "deskripsi mcp.tool harus str",
                                )
                                .with_span(span));
                            };
                            let ExprKind::Ident(handler_name) = &args[2].kind else {
                                return Err(RuntimeError::new(
                                    "mcp",
                                    "handler mcp.tool harus berupa nama fungsi",
                                )
                                .with_span(span));
                            };
                            let input_schema_name = shared
                                .fn_sigs
                                .get(handler_name)
                                .and_then(|sig| sig.params.first())
                                .and_then(|(_, pty)| match pty {
                                    Type::Schema(sname) => Some(sname.clone()),
                                    _ => None,
                                });
                            let def = crate::mcp::McpToolDef {
                                name: tool_name.as_str().to_string(),
                                description: description.as_str().to_string(),
                                handler_name: handler_name.clone(),
                                input_schema_name,
                            };
                            let mut tools = shared.mcp_tools.borrow_mut();
                            if let Some(existing) = tools.iter_mut().find(|t| t.name == def.name) {
                                *existing = def;
                            } else {
                                tools.push(def);
                            }
                            return Ok(Value::Void);
                        }
                        "serve_stdio" => {
                            let Value::Str(name) = eval_expr(shared.clone(), &args[0], env).await?
                            else {
                                return Err(RuntimeError::new(
                                    "mcp",
                                    "server_name mcp.serve_stdio harus str",
                                )
                                .with_span(span));
                            };
                            let Value::Str(version) =
                                eval_expr(shared.clone(), &args[1], env).await?
                            else {
                                return Err(RuntimeError::new(
                                    "mcp",
                                    "version mcp.serve_stdio harus str",
                                )
                                .with_span(span));
                            };
                            return crate::mcp::serve_mcp_stdio(
                                shared,
                                name.as_str(),
                                version.as_str(),
                                span,
                            )
                            .await;
                        }
                        "serve_http" => {
                            let Value::Str(addr) = eval_expr(shared.clone(), &args[0], env).await?
                            else {
                                return Err(RuntimeError::new(
                                    "mcp",
                                    "addr mcp.serve_http harus str",
                                )
                                .with_span(span));
                            };
                            let Value::Str(name) = eval_expr(shared.clone(), &args[1], env).await?
                            else {
                                return Err(RuntimeError::new(
                                    "mcp",
                                    "server_name mcp.serve_http harus str",
                                )
                                .with_span(span));
                            };
                            let Value::Str(version) =
                                eval_expr(shared.clone(), &args[2], env).await?
                            else {
                                return Err(RuntimeError::new(
                                    "mcp",
                                    "version mcp.serve_http harus str",
                                )
                                .with_span(span));
                            };
                            let workers = if args.len() == 4 {
                                let Value::Int(w) = eval_expr(shared.clone(), &args[3], env).await?
                                else {
                                    return Err(RuntimeError::new(
                                        "mcp",
                                        "workers mcp.serve_http harus i64",
                                    )
                                    .with_span(span));
                                };
                                Some(w)
                            } else {
                                None
                            };
                            return crate::mcp::serve_mcp_http(
                                shared,
                                addr.as_str(),
                                name.as_str(),
                                version.as_str(),
                                workers,
                                span,
                            )
                            .await;
                        }
                        "dispatch_jsonrpc" => {
                            let Value::Str(body) = eval_expr(shared.clone(), &args[0], env).await?
                            else {
                                return Err(RuntimeError::new(
                                    "mcp",
                                    "body mcp.dispatch_jsonrpc harus str",
                                )
                                .with_span(span));
                            };
                            let Value::Str(name) = eval_expr(shared.clone(), &args[1], env).await?
                            else {
                                return Err(RuntimeError::new(
                                    "mcp",
                                    "server_name mcp.dispatch_jsonrpc harus str",
                                )
                                .with_span(span));
                            };
                            let Value::Str(version) =
                                eval_expr(shared.clone(), &args[2], env).await?
                            else {
                                return Err(RuntimeError::new(
                                    "mcp",
                                    "version mcp.dispatch_jsonrpc harus str",
                                )
                                .with_span(span));
                            };
                            return crate::mcp::dispatch_mcp_jsonrpc(
                                shared,
                                body.as_str(),
                                name.as_str(),
                                version.as_str(),
                                span,
                            )
                            .await;
                        }
                        _ => {}
                    }
                }

                let mut evaluated = Vec::with_capacity(args.len());
                let mut type_arg = None;
                for (i, a) in args.iter().enumerate() {
                    let is_type_arg = (i == 1
                        && ((ns == "llm" && (field == "ask" || field == "decide"))
                            || (ns == "json" && (field == "parse" || field == "try_parse"))
                            || (ns == "toml" && field == "parse")
                            || (ns == "yaml" && field == "parse")
                            || (ns == "http" && field == "get_json")))
                        || (ns == "llm" && field == "decide_many" && i == 2)
                        || (ns == "db" && field == "query" && i == 2)
                        || (ns == "db" && field == "query_params" && i == 3)
                        || (ns == "py" && field == "eval" && i == 1)
                        || (ns == "py" && field == "call" && i + 1 == args.len())
                        || (ns == "chan" && field == "new" && i == 0);
                    if is_type_arg {
                        type_arg = shared
                            .resolved_type_args
                            .get(&(a.span.start, a.span.end))
                            .cloned()
                            .or_else(|| match &a.kind {
                                ExprKind::Ident(sname) => Some(Type::Schema(sname.clone())),
                                _ => None,
                            });
                        continue;
                    }
                    evaluated.push(eval_expr(shared.clone(), a, env).await?);
                }
                return call_namespace_eval(
                    shared,
                    ns,
                    field,
                    evaluated,
                    type_arg,
                    &mut env.runtime_dims,
                    &env.sig_dims,
                    span,
                )
                .await;
            }
        }

        // User impl method dispatch (Schema / Enum) takes precedence over built-ins.
        let mut lvalue_cached: Option<(String, Vec<super::eval::LValueStep>)> = None;
        let obj_val = if expr_is_lvalue(object)
            && (field == "push"
                || field == "remove"
                || field == "append"
                || field == "set"
                || field == "clear"
                || shared
                    .method_receivers
                    .iter()
                    .any(|(k, rk)| *rk == SelfKind::MutValue && k.ends_with(&format!("::{}", field))))
        {
            let mut steps = Vec::new();
            let root_name = collect_lvalue_path(shared.clone(), object, env, &mut steps).await?;
            let slot_val = {
                let root_slot = env.get_mut(&root_name).ok_or_else(|| {
                    RuntimeError::new("runtime", format!("variabel '{}' tidak ditemukan", root_name))
                        .with_span(span)
                })?;
                navigate_mut(root_slot, &steps, span)?.clone()
            };
            lvalue_cached = Some((root_name, steps));
            slot_val
        } else {
            eval_expr(shared.clone(), object, env).await?
        };

        if let Value::Schema { name: ref tname, .. } | Value::Enum { enum_name: ref tname, .. } =
            obj_val
        {
            let method_key = impl_method_key(tname, field);
            if shared.fn_decls.contains_key(&method_key) {
                let mut arg_vals = Vec::with_capacity(args.len() + 1);
                arg_vals.push(obj_val);
                for arg in args {
                    arg_vals.push(eval_expr(shared.clone(), arg, env).await?);
                }
                let (res, updated_self) =
                    call_user_fn_inner(shared.clone(), &method_key, arg_vals, span).await?;
                if shared.method_receivers.get(&method_key).copied() == Some(SelfKind::MutValue) {
                    if let (Some((root_name, steps)), Some(new_self)) =
                        (lvalue_cached, updated_self)
                    {
                        let root_slot = env.get_mut(&root_name).ok_or_else(|| {
                            RuntimeError::new(
                                "runtime",
                                format!("variabel '{}' tidak ditemukan", root_name),
                            )
                            .with_span(span)
                        })?;
                        let slot = navigate_mut(root_slot, &steps, span)?;
                        *slot = new_self;
                    }
                }
                return Ok(res);
            }
        }

        // Method call on a value
        match field.as_str() {
            "len" | "keys" | "values" | "is_some" | "is_none" | "is_ok" | "is_err" | "ok"
            | "err" | "pid" | "is_alive" | "close_stdin" | "path" | "try_read_line" | "kill"
            | "try_recv" | "is_closed" | "to_str" | "to_hex" | "to_base64" | "to_base64url"
            | "to_list" => {
                if let Some(res) = eval_zero_arg_value_method(obj_val, field, span) {
                    return res;
                }
                unreachable!()
            }
            "push" => {
                let item_val = eval_expr(shared.clone(), &args[0], env).await?;
                let (root_name, steps) = if let Some(cached) = lvalue_cached.take() {
                    cached
                } else {
                    let mut steps = Vec::new();
                    let root_name = collect_lvalue_path(shared, object, env, &mut steps).await?;
                    (root_name, steps)
                };
                return apply_push_method(env, &root_name, &steps, item_val, span);
            }
            "get" => {
                if let Value::RwLock(rw) = obj_val {
                    let cur_tid = tokio::task::try_id();
                    if rw.writer.get() == Some(cur_tid) {
                        return Ok(rw.value.borrow().clone());
                    }
                    rwlock_read_lock_wait(&rw).await;
                    let val = rw.value.borrow().clone();
                    rwlock_read_unlock(&rw);
                    return Ok(val);
                }
                if let Value::Mutex(mu) = obj_val {
                    mutex_lock_wait(&mu).await;
                    let val = mu.value.borrow().clone();
                    mutex_unlock(&mu);
                    return Ok(val);
                }
                if args.len() == 1 {
                    let idx_val = eval_expr(shared, &args[0], env).await?;
                    return eval_bytes_get_method(obj_val, idx_val, span);
                }
                let key_val = eval_expr(shared.clone(), &args[0], env).await?;
                let default_val = eval_expr(shared, &args[1], env).await?;
                return eval_get_method(obj_val, key_val, default_val, span);
            }
            "slice" => {
                let s = eval_expr(shared.clone(), &args[0], env).await?;
                let e = eval_expr(shared, &args[1], env).await?;
                return eval_bytes_slice_method(obj_val, s, e, span);
            }
            "concat" => {
                let other = eval_expr(shared, &args[0], env).await?;
                return eval_bytes_concat_method(obj_val, other, span);
            }
            "append" => {
                let other = eval_expr(shared.clone(), &args[0], env).await?;
                let (root_name, steps) = if let Some(cached) = lvalue_cached.take() {
                    cached
                } else {
                    let mut steps = Vec::new();
                    let root_name = collect_lvalue_path(shared, object, env, &mut steps).await?;
                    (root_name, steps)
                };
                return apply_bytes_append_method(env, &root_name, &steps, other, span);
            }
            "set" => {
                if let Value::RwLock(rw) = obj_val {
                    let val = eval_expr(shared, &args[0], env).await?;
                    let cur_tid = tokio::task::try_id();
                    if rw.writer.get() == Some(cur_tid) {
                        *rw.value.borrow_mut() = val;
                        return Ok(Value::Void);
                    }
                    rwlock_write_lock_wait(&rw).await;
                    *rw.value.borrow_mut() = val;
                    rwlock_write_unlock(&rw);
                    return Ok(Value::Void);
                }
                if let Value::Mutex(mu) = obj_val {
                    let val = eval_expr(shared, &args[0], env).await?;
                    mutex_lock_wait(&mu).await;
                    *mu.value.borrow_mut() = val;
                    mutex_unlock(&mu);
                    return Ok(Value::Void);
                }
                if args.len() != 2 {
                    return Err(RuntimeError::new("runtime", "Bytes.set membutuhkan 2 argumen (idx, val)").with_span(span));
                }
                let idx_val = eval_expr(shared.clone(), &args[0], env).await?;
                let byte_val = eval_expr(shared.clone(), &args[1], env).await?;
                let (root_name, steps) = if let Some(cached) = lvalue_cached.take() {
                    cached
                } else {
                    let mut steps = Vec::new();
                    let root_name = collect_lvalue_path(shared, object, env, &mut steps).await?;
                    (root_name, steps)
                };
                return apply_bytes_set_method(env, &root_name, &steps, idx_val, byte_val, span);
            }
            "clear" => {
                let (root_name, steps) = if let Some(cached) = lvalue_cached.take() {
                    cached
                } else {
                    let mut steps = Vec::new();
                    let root_name = collect_lvalue_path(shared, object, env, &mut steps).await?;
                    (root_name, steps)
                };
                return apply_bytes_clear_method(env, &root_name, &steps, span);
            }
            "swap" => {
                let val = eval_expr(shared, &args[0], env).await?;
                if let Value::RwLock(rw) = obj_val {
                    let cur_tid = tokio::task::try_id();
                    if rw.writer.get() == Some(cur_tid) {
                        return Ok(std::mem::replace(&mut *rw.value.borrow_mut(), val));
                    }
                    rwlock_write_lock_wait(&rw).await;
                    let prev = std::mem::replace(&mut *rw.value.borrow_mut(), val);
                    rwlock_write_unlock(&rw);
                    return Ok(prev);
                }
                {
                    use std::sync::atomic::Ordering;
                    if let Value::AtomicI64(a) = obj_val {
                        let Value::Int(n) = val else { return Err(RuntimeError::new("sync", "argumen '.swap()' harus i64").with_span(span)); };
                        return Ok(Value::Int(a.value.swap(n, Ordering::SeqCst)));
                    }
                    if let Value::AtomicBool(a) = obj_val {
                        let Value::Bool(b) = val else { return Err(RuntimeError::new("sync", "argumen '.swap()' harus bool").with_span(span)); };
                        return Ok(Value::Bool(a.value.swap(b, Ordering::SeqCst)));
                    }
                    if let Value::AtomicF64(a) = obj_val {
                        let Value::F64(f) = val else { return Err(RuntimeError::new("sync", "argumen '.swap()' harus f64").with_span(span)); };
                        return Ok(Value::F64(a.swap(f)));
                    }
                }
                let Value::Mutex(mu) = obj_val else {
                    return Err(RuntimeError::new("sync", "method '.swap()' hanya untuk Mutex[T] / RwLock[T]").with_span(span));
                };
                mutex_lock_wait(&mu).await;
                let prev = std::mem::replace(&mut *mu.value.borrow_mut(), val);
                mutex_unlock(&mu);
                return Ok(prev);
            }
            "read_lock" => {
                let Value::RwLock(rw) = obj_val else {
                    return Err(RuntimeError::new("sync", "method '.read_lock()' hanya untuk RwLock[T]").with_span(span));
                };
                rwlock_read_lock_wait(&rw).await;
                return Ok(Value::Void);
            }
            "read_unlock" => {
                let Value::RwLock(rw) = obj_val else {
                    return Err(RuntimeError::new("sync", "method '.read_unlock()' hanya untuk RwLock[T]").with_span(span));
                };
                rwlock_read_unlock(&rw);
                return Ok(Value::Void);
            }
            "write_lock" => {
                let Value::RwLock(rw) = obj_val else {
                    return Err(RuntimeError::new("sync", "method '.write_lock()' hanya untuk RwLock[T]").with_span(span));
                };
                rwlock_write_lock_wait(&rw).await;
                return Ok(Value::Void);
            }
            "write_unlock" => {
                let Value::RwLock(rw) = obj_val else {
                    return Err(RuntimeError::new("sync", "method '.write_unlock()' hanya untuk RwLock[T]").with_span(span));
                };
                rwlock_write_unlock(&rw);
                return Ok(Value::Void);
            }
            "try_read_lock" => {
                let Value::RwLock(rw) = obj_val else {
                    return Err(RuntimeError::new("sync", "method '.try_read_lock()' hanya untuk RwLock[T]").with_span(span));
                };
                return Ok(Value::Bool(rwlock_try_read_lock(&rw)));
            }
            "try_write_lock" => {
                let Value::RwLock(rw) = obj_val else {
                    return Err(RuntimeError::new("sync", "method '.try_write_lock()' hanya untuk RwLock[T]").with_span(span));
                };
                return Ok(Value::Bool(rwlock_try_write_lock(&rw)));
            }
            "load" => {
                use std::sync::atomic::Ordering;
                if let Value::AtomicI64(a) = obj_val {
                    return Ok(Value::Int(a.value.load(Ordering::SeqCst)));
                }
                if let Value::AtomicBool(a) = obj_val {
                    return Ok(Value::Bool(a.value.load(Ordering::SeqCst)));
                }
                if let Value::AtomicF64(a) = obj_val {
                    return Ok(Value::F64(a.load()));
                }
                return Err(RuntimeError::new("sync", "method '.load()' hanya untuk AtomicI64/AtomicBool/AtomicF64").with_span(span));
            }
            "store" => {
                use std::sync::atomic::Ordering;
                let val = eval_expr(shared.clone(), &args[0], env).await?;
                if let Value::AtomicI64(a) = obj_val {
                    let Value::Int(n) = val else { return Err(RuntimeError::new("sync", "argumen '.store()' harus i64").with_span(span)); };
                    a.value.store(n, Ordering::SeqCst);
                    return Ok(Value::Void);
                }
                if let Value::AtomicBool(a) = obj_val {
                    let Value::Bool(b) = val else { return Err(RuntimeError::new("sync", "argumen '.store()' harus bool").with_span(span)); };
                    a.value.store(b, Ordering::SeqCst);
                    return Ok(Value::Void);
                }
                if let Value::AtomicF64(a) = obj_val {
                    let Value::F64(f) = val else { return Err(RuntimeError::new("sync", "argumen '.store()' harus f64").with_span(span)); };
                    a.store(f);
                    return Ok(Value::Void);
                }
                return Err(RuntimeError::new("sync", "method '.store()' hanya untuk Atomic*").with_span(span));
            }
            "fetch_add" | "fetch_sub" | "fetch_and" | "fetch_or" | "fetch_xor" => {
                use std::sync::atomic::Ordering;
                let val = eval_expr(shared.clone(), &args[0], env).await?;
                let Value::Int(n) = val else { return Err(RuntimeError::new("sync", "argumen '.fetch_*()' harus i64").with_span(span)); };
                let Value::AtomicI64(a) = obj_val else {
                    return Err(RuntimeError::new("sync", "method '.fetch_*()' hanya untuk AtomicI64").with_span(span));
                };
                let prev = match field.as_str() {
                    "fetch_add" => a.value.fetch_add(n, Ordering::SeqCst),
                    "fetch_sub" => a.value.fetch_sub(n, Ordering::SeqCst),
                    "fetch_and" => a.value.fetch_and(n, Ordering::SeqCst),
                    "fetch_or" => a.value.fetch_or(n, Ordering::SeqCst),
                    _ => a.value.fetch_xor(n, Ordering::SeqCst),
                };
                return Ok(Value::Int(prev));
            }
            "compare_exchange" => {
                use std::sync::atomic::Ordering;
                let cur = eval_expr(shared.clone(), &args[0], env).await?;
                let newv = eval_expr(shared.clone(), &args[1], env).await?;
                if let Value::AtomicI64(a) = obj_val {
                    let (Value::Int(c), Value::Int(n)) = (&cur, &newv) else { return Err(RuntimeError::new("sync", "argumen '.compare_exchange()' harus i64").with_span(span)); };
                    return Ok(Value::Bool(a.value.compare_exchange(*c, *n, Ordering::SeqCst, Ordering::SeqCst).is_ok()));
                }
                if let Value::AtomicBool(a) = obj_val {
                    let (Value::Bool(c), Value::Bool(n)) = (&cur, &newv) else { return Err(RuntimeError::new("sync", "argumen '.compare_exchange()' harus bool").with_span(span)); };
                    return Ok(Value::Bool(a.value.compare_exchange(*c, *n, Ordering::SeqCst, Ordering::SeqCst).is_ok()));
                }
                if let Value::AtomicF64(a) = obj_val {
                    let (Value::F64(c), Value::F64(n)) = (&cur, &newv) else { return Err(RuntimeError::new("sync", "argumen '.compare_exchange()' harus f64").with_span(span)); };
                    return Ok(Value::Bool(a.compare_exchange(*c, *n).is_ok()));
                }
                return Err(RuntimeError::new("sync", "method '.compare_exchange()' hanya untuk Atomic*").with_span(span));
            }
            "lock" => {
                let Value::Mutex(mu) = obj_val else {
                    return Err(RuntimeError::new("sync", "method '.lock()' hanya untuk Mutex[T]").with_span(span));
                };
                mutex_lock_wait(&mu).await;
                return Ok(Value::Void);
            }
            "unlock" => {
                let Value::Mutex(mu) = obj_val else {
                    return Err(RuntimeError::new("sync", "method '.unlock()' hanya untuk Mutex[T]").with_span(span));
                };
                mutex_unlock(&mu);
                return Ok(Value::Void);
            }
            "try_lock" => {
                let Value::Mutex(mu) = obj_val else {
                    return Err(RuntimeError::new("sync", "method '.try_lock()' hanya untuk Mutex[T]").with_span(span));
                };
                return Ok(Value::Bool(mutex_try_lock(&mu)));
            }
            "is_confident" => {
                let Value::Calibrated(c) = obj_val else {
                    return Err(RuntimeError::new("calibrate", "method '.is_confident()' hanya untuk Calibrated[T]").with_span(span));
                };
                let thresh_val = eval_expr(shared, &args[0], env).await?;
                let thresh = match thresh_val {
                    Value::F64(v) => v,
                    Value::Float(v, _) => v as f64,
                    Value::Int(v) => v as f64,
                    _ => return Err(RuntimeError::new("calibrate", "threshold .is_confident() harus f64").with_span(span)),
                };
                return Ok(Value::Bool(c.confidence >= thresh));
            }
            "entropy" => {
                let Value::Calibrated(c) = obj_val else {
                    return Err(RuntimeError::new("calibrate", "method '.entropy()' hanya untuk Calibrated[T]").with_span(span));
                };
                let ps: Vec<f64> = c.probs.iter().map(|(_, p)| *p).collect();
                return Ok(Value::F64(crate::calibrate::shannon_entropy(&ps)));
            }
            "with_temperature" => {
                let Value::Calibrated(c) = obj_val else {
                    return Err(RuntimeError::new("calibrate", "method '.with_temperature()' hanya untuk Calibrated[T]").with_span(span));
                };
                let temp_val = eval_expr(shared, &args[0], env).await?;
                let temp = match temp_val {
                    Value::F64(v) => v,
                    Value::Float(v, _) => v as f64,
                    Value::Int(v) => v as f64,
                    _ => return Err(RuntimeError::new("calibrate", "temperature harus f64").with_span(span)),
                };
                if c.logits.is_empty() {
                    return Err(RuntimeError::new("calibrate", "Calibrated tidak memiliki logits untuk re-kalibrasi").with_span(span));
                }
                let scaled = crate::calibrate::softmax(&c.logits, temp)
                    .map_err(|e| RuntimeError::new("calibrate", e).with_span(span))?;
                let mut new_probs = Vec::with_capacity(c.probs.len());
                for (i, (lbl, _)) in c.probs.iter().enumerate() {
                    let p = scaled.get(i).copied().unwrap_or(0.0);
                    new_probs.push((lbl.clone(), p));
                }
                let best_conf = new_probs
                    .iter()
                    .map(|(_, p)| *p)
                    .fold(0.0_f64, f64::max);
                return Ok(Value::Calibrated(Rc::new(crate::value::CalibratedValue {
                    value: c.value.clone(),
                    confidence: best_conf,
                    probs: new_probs,
                    logits: c.logits.clone(),
                    temperature: temp,
                })));
            }
            "top_k" => {
                let Value::Calibrated(c) = obj_val else {
                    return Err(RuntimeError::new("calibrate", "method '.top_k()' hanya untuk Calibrated[T]").with_span(span));
                };
                let k_val = eval_expr(shared, &args[0], env).await?;
                let k = match k_val {
                    Value::Int(n) => n.max(0) as usize,
                    _ => return Err(RuntimeError::new("calibrate", "argumen .top_k() harus i64").with_span(span)),
                };
                let mut sorted = c.probs.clone();
                sorted.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
                let out: Vec<Value> = sorted
                    .into_iter()
                    .take(k)
                    .map(|(lbl, _)| Value::Str(Rc::new(lbl)))
                    .collect();
                return Ok(Value::List(Rc::new(out)));
            }
            "has" => {
                let key_val = eval_expr(shared, &args[0], env).await?;
                return eval_has_method(obj_val, key_val, span);
            }
            "remove" => {
                let key_val = eval_expr(shared.clone(), &args[0], env).await?;
                let (root_name, steps) = if let Some(cached) = lvalue_cached.take() {
                    cached
                } else {
                    let mut steps = Vec::new();
                    let root_name = collect_lvalue_path(shared, object, env, &mut steps).await?;
                    (root_name, steps)
                };
                return apply_remove_method(env, &root_name, &steps, key_val, span);
            }
            "header" => {
                let hname = eval_expr(shared, &args[0], env).await?;
                return eval_header_method(obj_val, hname, span);
            }
            "header_all" => {
                let hname = eval_expr(shared, &args[0], env).await?;
                return eval_header_all_method(obj_val, hname, span);
            }
            "unwrap_or" => {
                let default_val = eval_expr(shared, &args[0], env).await?;
                return eval_unwrap_or_method(obj_val, default_val, span);
            }
            "write" | "write_line" => {
                let val = eval_expr(shared, &args[0], env).await?;
                let Value::Str(data) = val else {
                    return Err(RuntimeError::new(
                        "runtime",
                        format!("argumen '.{}()' harus str", field),
                    )
                    .with_span(span));
                };
                match obj_val {
                    Value::ChildProc(cp) => {
                        write_child_stdin(&cp, data.as_str(), field == "write_line", span)?;
                        return Ok(Value::Void);
                    }
                    Value::UnixStream(us) => {
                        write_unix_stream(&us, data.as_str(), field == "write_line", span).await?;
                        return Ok(Value::Void);
                    }
                    Value::TcpStream(ts) => {
                        let written = write_tcp_stream(&ts, data.as_bytes(), span).await?;
                        return Ok(Value::Int(written as i64));
                    }
                    _ => {
                        return Err(RuntimeError::new(
                            "runtime",
                            format!("method '.{}()' hanya untuk ChildProc, UnixStream, atau TcpStream", field),
                        )
                        .with_span(span));
                    }
                }
            }
            "write_bytes" => {
                let val = eval_expr(shared, &args[0], env).await?;
                let Value::Bytes(data) = val else {
                    return Err(RuntimeError::new("net", "argumen '.write_bytes()' harus Bytes").with_span(span));
                };
                let Value::TcpStream(ts) = obj_val else {
                    return Err(RuntimeError::new("net", "method '.write_bytes()' hanya untuk TcpStream").with_span(span));
                };
                let written = write_tcp_stream(&ts, data.as_slice(), span).await?;
                return Ok(Value::Int(written as i64));
            }
            "read" => {
                let val = eval_expr(shared, &args[0], env).await?;
                let Value::Int(max_bytes) = val else {
                    return Err(RuntimeError::new("net", "argumen '.read()' harus i64").with_span(span));
                };
                if max_bytes < 0 {
                    return Err(RuntimeError::new("net", "max_bytes '.read()' harus >= 0").with_span(span));
                }
                let Value::TcpStream(ts) = obj_val else {
                    return Err(RuntimeError::new("net", "method '.read()' hanya untuk TcpStream").with_span(span));
                };
                let out = tcp_read_some(&ts, max_bytes as usize, span).await?;
                return Ok(Value::Option(out.map(|b| Box::new(Value::Bytes(Rc::new(b))))));
            }
            "read_exact" => {
                let val = eval_expr(shared, &args[0], env).await?;
                let Value::Int(n) = val else {
                    return Err(RuntimeError::new("net", "argumen '.read_exact()' harus i64").with_span(span));
                };
                if n < 0 {
                    return Err(RuntimeError::new("net", "n '.read_exact()' harus >= 0").with_span(span));
                }
                let Value::TcpStream(ts) = obj_val else {
                    return Err(RuntimeError::new("net", "method '.read_exact()' hanya untuk TcpStream").with_span(span));
                };
                let out = tcp_read_exact(&ts, n as usize, span).await?;
                return Ok(Value::Option(out.map(|b| Box::new(Value::Bytes(Rc::new(b))))));
            }
            "send_to" => {
                let data_v = eval_expr(shared.clone(), &args[0], env).await?;
                let addr_v = eval_expr(shared, &args[1], env).await?;
                let (Value::Bytes(data), Value::Str(addr)) = (data_v, addr_v) else {
                    return Err(RuntimeError::new("net", "argumen '.send_to()' harus (Bytes, str)").with_span(span));
                };
                let Value::UdpSocket(us) = obj_val else {
                    return Err(RuntimeError::new("net", "method '.send_to()' hanya untuk UdpSocket").with_span(span));
                };
                let sock = us.socket.borrow().clone().ok_or_else(|| {
                    RuntimeError::new("net", "UdpSocket sudah ditutup").with_span(span)
                })?;
                let sent = sock.send_to(data.as_slice(), addr.as_str()).await.map_err(|e| {
                    RuntimeError::new("net", format!("gagal send_to '{}': {}", addr, e)).with_span(span)
                })?;
                return Ok(Value::Int(sent as i64));
            }
            "local_addr" => match obj_val {
                Value::TcpListener(tl) => return Ok(Value::Str(Rc::new(tl.local_addr.clone()))),
                Value::TcpStream(ts) => return Ok(Value::Str(Rc::new(ts.local_addr.clone()))),
                Value::UdpSocket(us) => return Ok(Value::Str(Rc::new(us.local_addr.clone()))),
                Value::WsListener(wl) => return Ok(Value::Str(Rc::new(wl.local_addr.clone()))),
                _ => {
                    return Err(RuntimeError::new("net", "method '.local_addr()' tidak didukung untuk tipe ini").with_span(span));
                }
            },
            "peer_addr" => match obj_val {
                Value::TcpStream(ts) => return Ok(Value::Str(Rc::new(ts.peer_addr.clone()))),
                _ => {
                    return Err(RuntimeError::new("net", "method '.peer_addr()' hanya untuk TcpStream").with_span(span));
                }
            },
            "last_peer" => match obj_val {
                Value::UdpSocket(us) => return Ok(Value::Str(Rc::new(us.last_peer.borrow().clone()))),
                _ => {
                    return Err(RuntimeError::new("net", "method '.last_peer()' hanya untuk UdpSocket").with_span(span));
                }
            },
            "read_line" => {
                match obj_val {
                    Value::ChildProc(cp) => {
                        let timeout_ms =
                            eval_optional_timeout_ms(shared, args, "read_line", "proc", span, env)
                                .await?;
                        return read_child_pipe_line(&cp.stdout_rx, timeout_ms, "read_line", span)
                            .await;
                    }
                    Value::UnixStream(us) => {
                        let timeout_ms =
                            eval_optional_timeout_ms(shared, args, "read_line", "unix", span, env)
                                .await?;
                        return match timeout_ms {
                            Some(ms) => match tokio::time::timeout(
                                std::time::Duration::from_millis(ms as u64),
                                unix_read_line_wait(&us, span),
                            )
                            .await
                            {
                                Ok(res) => Ok(Value::Option(res?.map(Box::new))),
                                Err(_) => Err(RuntimeError::new(
                                    "unix",
                                    format!("timeout pada '.read_line()' setelah {} ms", ms),
                                )
                                .with_span(span)),
                            },
                            None => Ok(Value::Option(unix_read_line_wait(&us, span).await?.map(Box::new))),
                        };
                    }
                    Value::TcpStream(ts) => {
                        let timeout_ms =
                            eval_optional_timeout_ms(shared, args, "read_line", "net", span, env)
                                .await?;
                        return match timeout_ms {
                            Some(ms) => match tokio::time::timeout(
                                std::time::Duration::from_millis(ms as u64),
                                tcp_read_line_wait(&ts, span),
                            )
                            .await
                            {
                                Ok(res) => Ok(Value::Option(res?.map(Box::new))),
                                Err(_) => Err(RuntimeError::new(
                                    "net",
                                    format!("timeout pada '.read_line()' setelah {} ms", ms),
                                )
                                .with_span(span)),
                            },
                            None => Ok(Value::Option(tcp_read_line_wait(&ts, span).await?.map(Box::new))),
                        };
                    }
                    _ => {
                        return Err(RuntimeError::new(
                            "runtime",
                            "method '.read_line()' hanya untuk ChildProc, UnixStream, atau TcpStream",
                        )
                        .with_span(span));
                    }
                }
            }
            "read_stderr_line" => {
                let timeout_ms =
                    eval_optional_timeout_ms(shared, args, field, "proc", span, env).await?;
                let Value::ChildProc(cp) = obj_val else {
                    return Err(RuntimeError::new("proc", format!("method '.{}()' hanya untuk ChildProc", field)).with_span(span));
                };
                return read_child_pipe_line(&cp.stderr_rx, timeout_ms, field, span).await;
            }
            "accept" => match obj_val {
                Value::UnixListener(ul) => {
                    let timeout_ms =
                        eval_optional_timeout_ms(shared, args, "accept", "unix", span, env).await?;
                    let acc_opt = match timeout_ms {
                        Some(ms) => match tokio::time::timeout(
                            std::time::Duration::from_millis(ms as u64),
                            unix_accept_wait(&ul, span),
                        )
                        .await
                        {
                            Ok(res) => res?,
                            Err(_) => {
                                return Err(RuntimeError::new(
                                    "unix",
                                    format!("timeout pada '.accept()' setelah {} ms", ms),
                                )
                                .with_span(span));
                            }
                        },
                        None => unix_accept_wait(&ul, span).await?,
                    };
                    return Ok(Value::Option(acc_opt.map(Box::new)));
                }
                Value::TcpListener(tl) => {
                    let timeout_ms =
                        eval_optional_timeout_ms(shared, args, "accept", "net", span, env).await?;
                    let acc_opt = match timeout_ms {
                        Some(ms) => match tokio::time::timeout(
                            std::time::Duration::from_millis(ms as u64),
                            tcp_accept_wait(&tl, span),
                        )
                        .await
                        {
                            Ok(res) => res?,
                            Err(_) => {
                                return Err(RuntimeError::new(
                                    "net",
                                    format!("timeout pada '.accept()' setelah {} ms", ms),
                                )
                                .with_span(span));
                            }
                        },
                        None => tcp_accept_wait(&tl, span).await?,
                    };
                    return Ok(Value::Option(acc_opt.map(Box::new)));
                }
                Value::WsListener(wl) => {
                    let timeout_ms =
                        eval_optional_timeout_ms(shared, args, "accept", "ws", span, env).await?;
                    let acc_opt = match timeout_ms {
                        Some(ms) => match tokio::time::timeout(
                            std::time::Duration::from_millis(ms as u64),
                            ws_accept_wait(&wl, span),
                        )
                        .await
                        {
                            Ok(res) => res?,
                            Err(_) => {
                                return Err(RuntimeError::new(
                                    "ws",
                                    format!("timeout pada '.accept()' setelah {} ms", ms),
                                )
                                .with_span(span));
                            }
                        },
                        None => ws_accept_wait(&wl, span).await?,
                    };
                    return Ok(Value::Option(acc_opt.map(Box::new)));
                }
                _ => {
                    return Err(RuntimeError::new(
                        "runtime",
                        "method '.accept()' hanya untuk UnixListener atau TcpListener",
                    )
                    .with_span(span));
                }
            }
            "try_send" => {
                let val = eval_expr(shared, &args[0], env).await?;
                return eval_try_send_method(obj_val, val, span);
            }
            "wait" => {
                let timeout_ms =
                    eval_optional_timeout_ms(shared, args, "wait", "proc", span, env).await?;
                let Value::ChildProc(cp) = obj_val else {
                    return Err(RuntimeError::new("proc", "method '.wait()' hanya untuk ChildProc").with_span(span));
                };
                return Ok(Value::Int(wait_child_proc(&cp, timeout_ms, span).await?));
            }
            "send" => {
                let val = eval_expr(shared, &args[0], env).await?;
                let Value::Chan(ch) = obj_val else {
                    return Err(RuntimeError::new("chan", "method '.send()' hanya untuk chan[T]").with_span(span));
                };
                return Ok(Value::Bool(chan_send_wait(&ch, val).await));
            }
            "send_text" => {
                let val = eval_expr(shared, &args[0], env).await?;
                let Value::Str(msg) = val else {
                    return Err(RuntimeError::new("ws", "argumen '.send_text()' harus str").with_span(span));
                };
                let Value::WsConn(wc) = obj_val else {
                    return Err(RuntimeError::new("ws", "method '.send_text()' hanya untuk WsConn").with_span(span));
                };
                ws_send_frame(&wc, crate::ws::WsOpcode::Text, msg.as_bytes(), span).await?;
                return Ok(Value::Void);
            }
            "send_bytes" => {
                let val = eval_expr(shared, &args[0], env).await?;
                let Value::Bytes(data) = val else {
                    return Err(RuntimeError::new("ws", "argumen '.send_bytes()' harus Bytes").with_span(span));
                };
                let Value::WsConn(wc) = obj_val else {
                    return Err(RuntimeError::new("ws", "method '.send_bytes()' hanya untuk WsConn").with_span(span));
                };
                ws_send_frame(&wc, crate::ws::WsOpcode::Binary, data.as_slice(), span).await?;
                return Ok(Value::Void);
            }
            "ping" => {
                let payload = if args.len() == 1 {
                    let val = eval_expr(shared, &args[0], env).await?;
                    let Value::Bytes(b) = val else {
                        return Err(RuntimeError::new("ws", "argumen '.ping()' harus Bytes").with_span(span));
                    };
                    b.as_ref().clone()
                } else {
                    Vec::new()
                };
                let Value::WsConn(wc) = obj_val else {
                    return Err(RuntimeError::new("ws", "method '.ping()' hanya untuk WsConn").with_span(span));
                };
                ws_send_frame(&wc, crate::ws::WsOpcode::Ping, &payload, span).await?;
                return Ok(Value::Void);
            }
            "recv_text" => {
                let timeout_ms =
                    eval_optional_timeout_ms(shared, args, "recv_text", "ws", span, env).await?;
                let Value::WsConn(wc) = obj_val else {
                    return Err(RuntimeError::new("ws", "method '.recv_text()' hanya untuk WsConn").with_span(span));
                };
                let got = match timeout_ms {
                    Some(ms) => match tokio::time::timeout(
                        std::time::Duration::from_millis(ms as u64),
                        ws_recv_wait(&wc, span),
                    )
                    .await
                    {
                        Ok(res) => res?,
                        Err(_) => {
                            return Err(RuntimeError::new(
                                "ws",
                                format!("timeout pada '.recv_text()' setelah {} ms", ms),
                            )
                            .with_span(span));
                        }
                    },
                    None => ws_recv_wait(&wc, span).await?,
                };
                return Ok(Value::Option(got.map(|b| {
                    Box::new(Value::Str(Rc::new(String::from_utf8_lossy(&b).to_string())))
                })));
            }
            "recv" => {
                if let Value::WsConn(wc) = obj_val {
                    let timeout_ms =
                        eval_optional_timeout_ms(shared, args, "recv", "ws", span, env).await?;
                    let got = match timeout_ms {
                        Some(ms) => match tokio::time::timeout(
                            std::time::Duration::from_millis(ms as u64),
                            ws_recv_wait(&wc, span),
                        )
                        .await
                        {
                            Ok(res) => res?,
                            Err(_) => {
                                return Err(RuntimeError::new(
                                    "ws",
                                    format!("timeout pada '.recv()' setelah {} ms", ms),
                                )
                                .with_span(span));
                            }
                        },
                        None => ws_recv_wait(&wc, span).await?,
                    };
                    return Ok(Value::Option(got.map(|b| Box::new(Value::Bytes(Rc::new(b))))));
                }
                if let Value::UdpSocket(us) = obj_val {
                    let val = eval_expr(shared, &args[0], env).await?;
                    let Value::Int(max_bytes) = val else {
                        return Err(RuntimeError::new("net", "argumen '.recv()' harus i64").with_span(span));
                    };
                    if max_bytes < 0 {
                        return Err(RuntimeError::new("net", "max_bytes '.recv()' harus >= 0").with_span(span));
                    }
                    let sock_opt = us.socket.borrow().clone();
                    let Some(sock) = sock_opt else {
                        return Ok(Value::Option(None));
                    };
                    let mut buf = vec![0u8; max_bytes as usize];
                    let (n, peer) = sock.recv_from(&mut buf).await.map_err(|e| {
                        RuntimeError::new("net", format!("gagal recv UDP: {}", e)).with_span(span)
                    })?;
                    buf.truncate(n);
                    *us.last_peer.borrow_mut() = peer.to_string();
                    return Ok(Value::Option(Some(Box::new(Value::Bytes(Rc::new(buf))))));
                }
                let timeout_ms =
                    eval_optional_timeout_ms(shared, args, "recv", "chan", span, env).await?;
                let Value::Chan(ch) = obj_val else {
                    return Err(RuntimeError::new("chan", "method '.recv()' hanya untuk chan[T] atau UdpSocket").with_span(span));
                };
                let recv_opt = match timeout_ms {
                    Some(ms) => match tokio::time::timeout(
                        std::time::Duration::from_millis(ms as u64),
                        chan_recv_wait(&ch),
                    )
                    .await
                    {
                        Ok(v) => v,
                        Err(_) => {
                            return Err(RuntimeError::new(
                                "chan",
                                format!("timeout pada '.recv()' setelah {} ms", ms),
                            )
                            .with_span(span));
                        }
                    },
                    None => chan_recv_wait(&ch).await,
                };
                return Ok(Value::Option(recv_opt.map(Box::new)));
            }
            "close" => {
                match obj_val {
                    Value::Chan(ch) => {
                        ch.state.borrow_mut().closed = true;
                        ch.recv_notify.notify_waiters();
                        ch.send_notify.notify_waiters();
                        return Ok(Value::Void);
                    }
                    Value::UnixListener(ul) => {
                        ul.close();
                        return Ok(Value::Void);
                    }
                    Value::UnixStream(us) => {
                        #[cfg(unix)]
                        {
                            *us.reader.lock().await = None;
                            *us.writer.lock().await = None;
                        }
                        #[cfg(not(unix))]
                        let _ = us;
                        return Ok(Value::Void);
                    }
                    Value::TcpListener(tl) => {
                        tl.close();
                        return Ok(Value::Void);
                    }
                    Value::TcpStream(ts) => {
                        *ts.reader.lock().await = None;
                        *ts.writer.lock().await = None;
                        return Ok(Value::Void);
                    }
                    Value::UdpSocket(us) => {
                        let _ = us.socket.borrow_mut().take();
                        return Ok(Value::Void);
                    }
                    Value::WsListener(wl) => {
                        wl.close();
                        return Ok(Value::Void);
                    }
                    Value::WsConn(wc) => {
                        if !wc.closed.get() {
                            let _ = ws_send_frame(&wc, crate::ws::WsOpcode::Close, &[], span).await;
                            wc.closed.set(true);
                        }
                        *wc.reader.lock().await = None;
                        *wc.writer.lock().await = None;
                        return Ok(Value::Void);
                    }
                    _ => {
                        return Err(RuntimeError::new(
                            "runtime",
                            "method '.close()' hanya untuk chan[T], UnixListener, UnixStream, TcpListener, TcpStream, atau UdpSocket",
                        )
                        .with_span(span));
                    }
                }
            }
            _ => {
                return Err(RuntimeError::new(
                    "runtime",
                    format!("method '.{}' tidak dikenal", field),
                )
                .with_span(span));
            }
        }
    }

    if let ExprKind::Ident(fn_name) = &callee.kind {
        if let Some(callable) = env.get(fn_name).cloned() {
            let mut arg_vals = Vec::with_capacity(args.len());
            for arg in args {
                arg_vals.push(eval_expr(shared.clone(), arg, env).await?);
            }
            return call_value_async(shared, callable, arg_vals, span).await;
        }
    }

    let ExprKind::Ident(fn_name) = &callee.kind else {
        let callable = eval_expr(shared.clone(), callee, env).await?;
        let mut arg_vals = Vec::with_capacity(args.len());
        for arg in args {
            arg_vals.push(eval_expr(shared.clone(), arg, env).await?);
        }
        return call_value_async(shared, callable, arg_vals, span).await;
    };

    let mut arg_vals = Vec::with_capacity(args.len());
    for arg in args {
        arg_vals.push(eval_expr(shared.clone(), arg, env).await?);
    }

    if is_sync_builtin(fn_name) {
        return eval_builtin_sync(&shared, fn_name, arg_vals, span);
    }

    match fn_name.as_str() {
        "join" => {
            let Value::Task(handle_rc) = &arg_vals[0] else {
                return Err(RuntimeError::new("runtime", "join mengharapkan Task").with_span(span));
            };
            let handle = handle_rc.borrow_mut().take().ok_or_else(|| {
                RuntimeError::new("runtime", "task sudah pernah di-join sebelumnya")
                    .with_span(span)
            })?;
            let joined = handle.await.map_err(|e| {
                RuntimeError::new("runtime", format!("task gagal diselesaikan: {}", e))
                    .with_span(span)
            })?;
            joined.map_err(|e| e.with_span(span))
        }
        _ => call_user_fn(shared, fn_name, arg_vals, span).await,
    }
}

pub(super) fn eval_zero_arg_value_method(
    obj_val: Value,
    field: &str,
    span: Span,
) -> Option<Result<Value, RuntimeError>> {
    Some(match field {
        "len" => match obj_val {
            Value::List(xs) => Ok(Value::Int(xs.len() as i64)),
            Value::Map(m) => Ok(Value::Int(m.len() as i64)),
            Value::Str(s) => Ok(Value::Int(s.chars().count() as i64)),
            Value::Bytes(b) => Ok(Value::Int(b.len() as i64)),
            Value::Chan(ch) => Ok(Value::Int(ch.state.borrow().buf.len() as i64)),
            _ => Err(RuntimeError::new("runtime", "method '.len()' tidak valid").with_span(span)),
        },
        "to_str" => {
            let Value::Bytes(b) = obj_val else {
                return Some(Err(RuntimeError::new("runtime", "method '.to_str()' hanya untuk Bytes").with_span(span)));
            };
            Ok(Value::Str(Rc::new(String::from_utf8_lossy(&b).into_owned())))
        }
        "to_hex" => {
            let Value::Bytes(b) = obj_val else {
                return Some(Err(RuntimeError::new("runtime", "method '.to_hex()' hanya untuk Bytes").with_span(span)));
            };
            Ok(Value::Str(Rc::new(bytes_encode_hex(&b))))
        }
        "to_base64" => {
            let Value::Bytes(b) = obj_val else {
                return Some(Err(RuntimeError::new("runtime", "method '.to_base64()' hanya untuk Bytes").with_span(span)));
            };
            Ok(Value::Str(Rc::new(bytes_encode_base64(&b, false))))
        }
        "to_base64url" => {
            let Value::Bytes(b) = obj_val else {
                return Some(Err(RuntimeError::new("runtime", "method '.to_base64url()' hanya untuk Bytes").with_span(span)));
            };
            Ok(Value::Str(Rc::new(bytes_encode_base64(&b, true))))
        }
        "to_list" => {
            let Value::Bytes(b) = obj_val else {
                return Some(Err(RuntimeError::new("runtime", "method '.to_list()' hanya untuk Bytes").with_span(span)));
            };
            let list: Vec<Value> = b.iter().map(|&x| Value::Int(x as i64)).collect();
            Ok(Value::List(Rc::new(list)))
        }
        "keys" => {
            let Value::Map(m) = obj_val else {
                return Some(Err(RuntimeError::new(
                    "runtime",
                    "method '.keys()' hanya untuk map",
                )
                .with_span(span)));
            };
            Ok(Value::List(Rc::new(m.keys().map(map_key_to_value).collect())))
        }
        "values" => {
            let Value::Map(m) = obj_val else {
                return Some(Err(RuntimeError::new(
                    "runtime",
                    "method '.values()' hanya untuk map",
                )
                .with_span(span)));
            };
            Ok(Value::List(Rc::new(m.values().cloned().collect())))
        }
        "is_some" => match obj_val {
            Value::Option(opt) => Ok(Value::Bool(opt.is_some())),
            _ => Err(
                RuntimeError::new("runtime", "method '.is_some()' hanya untuk Option")
                    .with_span(span),
            ),
        },
        "is_none" => match obj_val {
            Value::Option(opt) => Ok(Value::Bool(opt.is_none())),
            _ => Err(
                RuntimeError::new("runtime", "method '.is_none()' hanya untuk Option")
                    .with_span(span),
            ),
        },
        "is_ok" => match obj_val {
            Value::Result(res) => Ok(Value::Bool(res.is_ok())),
            _ => Err(
                RuntimeError::new("runtime", "method '.is_ok()' hanya untuk Result")
                    .with_span(span),
            ),
        },
        "is_err" => match obj_val {
            Value::Result(res) => Ok(Value::Bool(res.is_err())),
            _ => Err(
                RuntimeError::new("runtime", "method '.is_err()' hanya untuk Result")
                    .with_span(span),
            ),
        },
        "ok" => match obj_val {
            Value::Result(Ok(v)) => Ok(Value::Option(Some(v))),
            Value::Result(Err(_)) => Ok(Value::Option(None)),
            _ => Err(
                RuntimeError::new("runtime", "method '.ok()' hanya untuk Result").with_span(span),
            ),
        },
        "err" => match obj_val {
            Value::Result(Ok(_)) => Ok(Value::Option(None)),
            Value::Result(Err(e)) => Ok(Value::Option(Some(e))),
            _ => Err(
                RuntimeError::new("runtime", "method '.err()' hanya untuk Result").with_span(span),
            ),
        },
        "pid" => {
            let Value::ChildProc(cp) = obj_val else {
                return Some(Err(RuntimeError::new(
                    "proc",
                    "method '.pid()' hanya untuk ChildProc",
                )
                .with_span(span)));
            };
            Ok(Value::Int(cp.pid))
        }
        "is_alive" => {
            let Value::ChildProc(cp) = obj_val else {
                return Some(Err(RuntimeError::new(
                    "proc",
                    "method '.is_alive()' hanya untuk ChildProc",
                )
                .with_span(span)));
            };
            check_child_alive(&cp, span).map(Value::Bool)
        }
        "close_stdin" => {
            let Value::ChildProc(cp) = obj_val else {
                return Some(Err(RuntimeError::new(
                    "proc",
                    "method '.close_stdin()' hanya untuk ChildProc",
                )
                .with_span(span)));
            };
            let _ = cp.stdin.borrow_mut().take();
            Ok(Value::Void)
        }
        "path" => match obj_val {
            Value::UnixListener(ul) => Ok(Value::Str(Rc::new(ul.path.clone()))),
            Value::UnixStream(us) => Ok(Value::Str(Rc::new(us.path.clone()))),
            _ => Err(RuntimeError::new(
                "unix",
                "method '.path()' hanya untuk UnixListener atau UnixStream",
            )
            .with_span(span)),
        },
        "try_read_line" => {
            let Value::ChildProc(cp) = obj_val else {
                return Some(Err(RuntimeError::new(
                    "proc",
                    "method '.try_read_line()' hanya untuk ChildProc",
                )
                .with_span(span)));
            };
            let Ok(mut rx) = cp.stdout_rx.try_lock() else {
                return Some(Ok(Value::Option(None)));
            };
            match rx.try_recv() {
                Ok(line) => Ok(Value::Option(Some(Box::new(Value::Str(Rc::new(line)))))),
                Err(_) => Ok(Value::Option(None)),
            }
        }
        "kill" => {
            let Value::ChildProc(cp) = obj_val else {
                return Some(Err(RuntimeError::new(
                    "proc",
                    "method '.kill()' hanya untuk ChildProc",
                )
                .with_span(span)));
            };
            kill_child_proc(&cp, span).map(|()| Value::Void)
        }
        "try_recv" => {
            let Value::Chan(ch) = obj_val else {
                return Some(Err(RuntimeError::new(
                    "chan",
                    "method '.try_recv()' hanya untuk chan[T]",
                )
                .with_span(span)));
            };
            let popped = {
                let mut st = ch.state.borrow_mut();
                st.buf.pop_front()
            };
            if popped.is_some() {
                ch.send_notify.notify_one();
            }
            Ok(Value::Option(popped.map(Box::new)))
        }
        "is_closed" => {
            let Value::Chan(ch) = obj_val else {
                return Some(Err(RuntimeError::new(
                    "chan",
                    "method '.is_closed()' hanya untuk chan[T]",
                )
                .with_span(span)));
            };
            let closed = ch.state.borrow().closed;
            Ok(Value::Bool(closed))
        }
        _ => return None,
    })
}

pub(super) fn apply_push_method(
    env: &mut Env,
    root_name: &str,
    steps: &[super::eval::LValueStep],
    item_val: Value,
    span: Span,
) -> Result<Value, RuntimeError> {
    let root_slot = env.get_mut(root_name).ok_or_else(|| {
        RuntimeError::new("runtime", format!("variabel '{}' tidak ditemukan", root_name))
            .with_span(span)
    })?;
    let container = navigate_mut(root_slot, steps, span)?;
    match container {
        Value::List(list_rc) => {
            Rc::make_mut(list_rc).push(item_val);
            Ok(Value::Void)
        }
        Value::Bytes(bytes_rc) => {
            let Value::Int(v) = item_val else {
                return Err(RuntimeError::new("runtime", "argumen Bytes.push harus i64").with_span(span));
            };
            if !(0..=255).contains(&v) {
                return Err(RuntimeError::new(
                    "runtime",
                    format!("nilai byte {} di luar rentang 0..=255", v),
                )
                .with_span(span));
            }
            Rc::make_mut(bytes_rc).push(v as u8);
            Ok(Value::Void)
        }
        _ => Err(RuntimeError::new("runtime", "target '.push' bukan list atau Bytes").with_span(span)),
    }
}

pub(super) fn apply_bytes_set_method(
    env: &mut Env,
    root_name: &str,
    steps: &[super::eval::LValueStep],
    idx_val: Value,
    byte_val: Value,
    span: Span,
) -> Result<Value, RuntimeError> {
    let (Value::Int(idx), Value::Int(val)) = (idx_val, byte_val) else {
        return Err(RuntimeError::new("runtime", "argumen Bytes.set harus (i64, i64)").with_span(span));
    };
    let root_slot = env.get_mut(root_name).ok_or_else(|| {
        RuntimeError::new("runtime", format!("variabel '{}' tidak ditemukan", root_name))
            .with_span(span)
    })?;
    let container = navigate_mut(root_slot, steps, span)?;
    let Value::Bytes(bytes_rc) = container else {
        return Err(RuntimeError::new("runtime", "target '.set' bukan Bytes").with_span(span));
    };
    let buf = Rc::make_mut(bytes_rc);
    if idx < 0 || (idx as usize) >= buf.len() {
        return Err(RuntimeError::new("runtime", format!("Bytes.set indeks {} di luar batas {}", idx, buf.len())).with_span(span));
    }
    buf[idx as usize] = (val & 0xFF) as u8;
    Ok(Value::Void)
}

pub(super) fn apply_bytes_append_method(
    env: &mut Env,
    root_name: &str,
    steps: &[super::eval::LValueStep],
    other: Value,
    span: Span,
) -> Result<Value, RuntimeError> {
    let Value::Bytes(other_bytes) = other else {
        return Err(RuntimeError::new("runtime", "argumen Bytes.append harus Bytes").with_span(span));
    };
    let root_slot = env.get_mut(root_name).ok_or_else(|| {
        RuntimeError::new("runtime", format!("variabel '{}' tidak ditemukan", root_name))
            .with_span(span)
    })?;
    let container = navigate_mut(root_slot, steps, span)?;
    let Value::Bytes(bytes_rc) = container else {
        return Err(RuntimeError::new("runtime", "target '.append' bukan Bytes").with_span(span));
    };
    let append_slice = other_bytes.as_slice().to_vec();
    Rc::make_mut(bytes_rc).extend_from_slice(&append_slice);
    Ok(Value::Void)
}

pub(super) fn apply_bytes_clear_method(
    env: &mut Env,
    root_name: &str,
    steps: &[super::eval::LValueStep],
    span: Span,
) -> Result<Value, RuntimeError> {
    let root_slot = env.get_mut(root_name).ok_or_else(|| {
        RuntimeError::new("runtime", format!("variabel '{}' tidak ditemukan", root_name))
            .with_span(span)
    })?;
    let container = navigate_mut(root_slot, steps, span)?;
    let Value::Bytes(bytes_rc) = container else {
        return Err(RuntimeError::new("runtime", "target '.clear' bukan Bytes").with_span(span));
    };
    Rc::make_mut(bytes_rc).clear();
    Ok(Value::Void)
}

pub(super) fn eval_bytes_get_method(
    obj_val: Value,
    idx_val: Value,
    span: Span,
) -> Result<Value, RuntimeError> {
    let (Value::Bytes(b), Value::Int(idx)) = (obj_val, idx_val) else {
        return Err(RuntimeError::new("runtime", "method Bytes.get mengharapkan (Bytes, i64)").with_span(span));
    };
    if idx < 0 || (idx as usize) >= b.len() {
        Ok(Value::Option(None))
    } else {
        Ok(Value::Option(Some(Box::new(Value::Int(b[idx as usize] as i64)))))
    }
}

pub(super) fn eval_bytes_slice_method(
    obj_val: Value,
    start_val: Value,
    end_val: Value,
    span: Span,
) -> Result<Value, RuntimeError> {
    let (Value::Bytes(b), Value::Int(start), Value::Int(end)) = (obj_val, start_val, end_val) else {
        return Err(RuntimeError::new("runtime", "method Bytes.slice mengharapkan (i64, i64)").with_span(span));
    };
    if start < 0 || end < start || (end as usize) > b.len() {
        return Err(RuntimeError::new(
            "runtime",
            format!(
                "rentang slice {}..{} tidak valid untuk Bytes panjang {}",
                start,
                end,
                b.len()
            ),
        )
        .with_span(span));
    }
    Ok(Value::Bytes(Rc::new(b[start as usize..end as usize].to_vec())))
}

pub(super) fn eval_bytes_concat_method(
    obj_val: Value,
    other_val: Value,
    span: Span,
) -> Result<Value, RuntimeError> {
    let (Value::Bytes(a), Value::Bytes(b)) = (obj_val, other_val) else {
        return Err(RuntimeError::new("runtime", "method Bytes.concat mengharapkan Bytes").with_span(span));
    };
    let mut out = Vec::with_capacity(a.len() + b.len());
    out.extend_from_slice(&a);
    out.extend_from_slice(&b);
    Ok(Value::Bytes(Rc::new(out)))
}

fn bytes_encode_hex(data: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(data.len() * 2);
    for &b in data {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

fn bytes_encode_base64(data: &[u8], url_safe: bool) -> String {
    const STD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    const URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let alpha = if url_safe { URL } else { STD };
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    let mut i = 0;
    while i + 3 <= data.len() {
        let n = ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8) | (data[i + 2] as u32);
        out.push(alpha[((n >> 18) & 63) as usize] as char);
        out.push(alpha[((n >> 12) & 63) as usize] as char);
        out.push(alpha[((n >> 6) & 63) as usize] as char);
        out.push(alpha[(n & 63) as usize] as char);
        i += 3;
    }
    let rem = data.len() - i;
    if rem == 1 {
        let n = (data[i] as u32) << 16;
        out.push(alpha[((n >> 18) & 63) as usize] as char);
        out.push(alpha[((n >> 12) & 63) as usize] as char);
        if !url_safe {
            out.push('=');
            out.push('=');
        }
    } else if rem == 2 {
        let n = ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8);
        out.push(alpha[((n >> 18) & 63) as usize] as char);
        out.push(alpha[((n >> 12) & 63) as usize] as char);
        out.push(alpha[((n >> 6) & 63) as usize] as char);
        if !url_safe {
            out.push('=');
        }
    }
    out
}

pub(super) fn apply_remove_method(
    env: &mut Env,
    root_name: &str,
    steps: &[super::eval::LValueStep],
    key_val: Value,
    span: Span,
) -> Result<Value, RuntimeError> {
    let key = value_to_map_key(key_val, span)?;
    let root_slot = env.get_mut(root_name).ok_or_else(|| {
        RuntimeError::new("runtime", format!("variabel '{}' tidak ditemukan", root_name))
            .with_span(span)
    })?;
    let container = navigate_mut(root_slot, steps, span)?;
    let Value::Map(map_rc) = container else {
        return Err(RuntimeError::new("runtime", "target '.remove()' bukan map").with_span(span));
    };
    Ok(Value::Bool(Rc::make_mut(map_rc).remove(&key).is_some()))
}

pub(super) fn eval_get_method(
    obj_val: Value,
    key_val: Value,
    default_val: Value,
    span: Span,
) -> Result<Value, RuntimeError> {
    let Value::Map(m) = obj_val else {
        return Err(RuntimeError::new("runtime", "method '.get()' hanya untuk map").with_span(span));
    };
    let key = value_to_map_key(key_val, span)?;
    Ok(m.get(&key).cloned().unwrap_or(default_val))
}

pub(super) fn eval_has_method(
    obj_val: Value,
    key_val: Value,
    span: Span,
) -> Result<Value, RuntimeError> {
    let Value::Map(m) = obj_val else {
        return Err(RuntimeError::new("runtime", "method '.has()' hanya untuk map").with_span(span));
    };
    let key = value_to_map_key(key_val, span)?;
    Ok(Value::Bool(m.contains_key(&key)))
}

pub(super) fn eval_header_method(
    obj_val: Value,
    hname: Value,
    span: Span,
) -> Result<Value, RuntimeError> {
    match (obj_val, hname) {
        (Value::Request(req), Value::Str(name)) => {
            let key = name.to_ascii_lowercase();
            let val = req.headers.get(&key).cloned().unwrap_or_default();
            Ok(Value::Str(Rc::new(val)))
        }
        (Value::Response(resp), Value::Str(name)) => {
            let key = name.to_ascii_lowercase();
            let val = resp.headers.get(&key).cloned().unwrap_or_default();
            Ok(Value::Str(Rc::new(val)))
        }
        _ => Err(RuntimeError::new(
            "runtime",
            "method '.header()' hanya untuk Request atau Response",
        )
        .with_span(span)),
    }
}

pub(super) fn eval_header_all_method(
    obj_val: Value,
    hname: Value,
    span: Span,
) -> Result<Value, RuntimeError> {
    let Value::Str(name) = hname else {
        return Err(RuntimeError::new("runtime", "nama header harus str").with_span(span));
    };
    let key = name.to_ascii_lowercase();
    let raw = match &obj_val {
        Value::Request(req) => req.headers.get(&key),
        Value::Response(resp) => resp.headers.get(&key),
        _ => {
            return Err(RuntimeError::new(
                "runtime",
                "method '.header_all()' hanya untuk Request atau Response",
            )
            .with_span(span))
        }
    };
    let items = raw
        .map(|v| v.split('\n').map(|s| Value::Str(Rc::new(s.to_string()))).collect())
        .unwrap_or_default();
    Ok(Value::List(Rc::new(items)))
}

pub(super) fn eval_unwrap_or_method(
    obj_val: Value,
    default_val: Value,
    span: Span,
) -> Result<Value, RuntimeError> {
    match obj_val {
        Value::Option(Some(v)) => Ok(*v),
        Value::Option(None) => Ok(default_val),
        Value::Result(Ok(v)) => Ok(*v),
        Value::Result(Err(_)) => Ok(default_val),
        _ => Err(RuntimeError::new(
            "runtime",
            "method '.unwrap_or()' hanya untuk Option atau Result",
        )
        .with_span(span)),
    }
}

pub(super) fn eval_try_send_method(
    obj_val: Value,
    val: Value,
    span: Span,
) -> Result<Value, RuntimeError> {
    let Value::Chan(ch) = obj_val else {
        return Err(
            RuntimeError::new("chan", "method '.try_send()' hanya untuk chan[T]").with_span(span),
        );
    };
    let sent = {
        let mut st = ch.state.borrow_mut();
        let has_room = !st.closed
            && match st.capacity {
                None => true,
                Some(cap) => st.buf.len() < cap,
            };
        if has_room {
            st.buf.push_back(val);
            true
        } else {
            false
        }
    };
    if sent {
        ch.recv_notify.notify_one();
    }
    Ok(Value::Bool(sent))
}

pub(super) fn is_sync_builtin(name: &str) -> bool {
    matches!(
        name,
        "Some"
            | "Ok"
            | "Err"
            | "print"
            | "len"
            | "str"
            | "int"
            | "float"
            | "f64"
            | "append"
            | "chan"
            | "zeros"
            | "ones"
            | "rand"
            | "relu"
            | "exp"
            | "log"
            | "sigmoid"
            | "silu"
            | "tanh"
            | "transpose"
            | "reshape"
            | "permute"
            | "concat"
            | "split"
            | "softmax"
            | "argmax"
            | "sum"
            | "mean"
            | "mse_loss"
            | "cross_entropy"
            | "l2_norm"
            | "cosine_sim"
            | "topk"
            | "rmsnorm"
            | "embed"
            | "rope"
            | "cache_write"
            | "kv_attention"
            | "causal_attention"
            | "env"
            | "assert"
            | "assert_eq"
            | "assert_near"
    )
}

pub(super) fn eval_builtin_sync(
    shared: &Rc<SharedState>,
    fn_name: &str,
    arg_vals: Vec<Value>,
    span: Span,
) -> Result<Value, RuntimeError> {
    match fn_name {
        "Some" => {
            let v = arg_vals.into_iter().next().ok_or_else(|| {
                RuntimeError::new("runtime", "'Some' membutuhkan 1 argumen").with_span(span)
            })?;
            Ok(Value::Option(Some(Box::new(v))))
        }
        "Ok" => {
            let v = arg_vals.into_iter().next().ok_or_else(|| {
                RuntimeError::new("runtime", "'Ok' membutuhkan 1 argumen").with_span(span)
            })?;
            Ok(Value::Result(Ok(Box::new(v))))
        }
        "Err" => {
            let e = arg_vals.into_iter().next().ok_or_else(|| {
                RuntimeError::new("runtime", "'Err' membutuhkan 1 argumen").with_span(span)
            })?;
            Ok(Value::Result(Err(Box::new(e))))
        }
        "print" => {
            shared.output.borrow_mut().write_line(&format!("{}", arg_vals[0]));
            Ok(Value::Void)
        }
        "len" => match &arg_vals[0] {
            Value::List(xs) => Ok(Value::Int(xs.len() as i64)),
            Value::Map(m) => Ok(Value::Int(m.len() as i64)),
            Value::Str(s) => Ok(Value::Int(s.chars().count() as i64)),
            Value::Bytes(b) => Ok(Value::Int(b.len() as i64)),
            Value::Chan(ch) => Ok(Value::Int(ch.state.borrow().buf.len() as i64)),
            _ => Err(
                RuntimeError::new("runtime", "len mengharapkan list, map, chan, Bytes, atau str")
                    .with_span(span),
            ),
        },
        "str" => Ok(Value::Str(Rc::new(format!("{}", arg_vals[0])))),
        "int" => match &arg_vals[0] {
            Value::Int(n) => Ok(Value::Int(*n)),
            Value::Float(f, _) => Ok(Value::Int(*f as i64)),
            Value::F64(f) => Ok(Value::Int(*f as i64)),
            Value::Bool(b) => Ok(Value::Int(if *b { 1 } else { 0 })),
            Value::Str(s) => s.trim().parse::<i64>().map(Value::Int).map_err(|_| {
                RuntimeError::new("runtime", format!("gagal mengonversi string '{}' ke i64", s))
                    .with_span(span)
            }),
            _ => Err(RuntimeError::new("runtime", "konversi int gagal").with_span(span)),
        },
        "float" => match &arg_vals[0] {
            Value::Float(f, _) => Ok(Value::Float(*f, None)),
            Value::F64(f) => Ok(Value::Float(*f as f32, None)),
            Value::Int(n) => Ok(Value::Float(*n as f32, None)),
            Value::Str(s) => s
                .trim()
                .parse::<f32>()
                .map(|v| Value::Float(v, None))
                .map_err(|_| {
                    RuntimeError::new("runtime", format!("gagal mengonversi string '{}' ke f32", s))
                        .with_span(span)
                }),
            _ => Err(RuntimeError::new("runtime", "konversi float gagal").with_span(span)),
        },
        "f64" => match &arg_vals[0] {
            Value::F64(f) => Ok(Value::F64(*f)),
            Value::Float(f, _) => Ok(Value::F64(*f as f64)),
            Value::Int(n) => Ok(Value::F64(*n as f64)),
            Value::Str(s) => s
                .trim()
                .parse::<f64>()
                .map(Value::F64)
                .map_err(|_| {
                    RuntimeError::new("runtime", format!("gagal mengonversi string '{}' ke f64", s))
                        .with_span(span)
                }),
            _ => Err(RuntimeError::new("runtime", "konversi f64 gagal").with_span(span)),
        },
        "append" => {
            let mut it = arg_vals.into_iter();
            let (Some(Value::List(mut list_rc)), Some(item)) = (it.next(), it.next()) else {
                return Err(RuntimeError::new("runtime", "argumen append tidak valid").with_span(span));
            };
            Rc::make_mut(&mut list_rc).push(item);
            Ok(Value::List(list_rc))
        }
        "join" => unreachable!("join is handled in async eval_call"),
        "chan" => {
            let cap = if arg_vals.is_empty() {
                None
            } else {
                let Value::Int(c) = arg_vals[0] else {
                    return Err(RuntimeError::new("chan", "kapasitas 'chan' harus i64").with_span(span));
                };
                if c <= 0 {
                    return Err(RuntimeError::new(
                        "chan",
                        format!("kapasitas 'chan' harus > 0, ditemukan {}", c),
                    )
                    .with_span(span));
                }
                Some(c as usize)
            };
            Ok(Value::Chan(ChanInner::new(cap)))
        }
        "zeros" | "ones" | "rand" => {
            let mut shape = Vec::with_capacity(arg_vals.len());
            for v in arg_vals {
                let Value::Int(d) = v else {
                    return Err(RuntimeError::new("runtime", "dimensi tensor bukan integer").with_span(span));
                };
                if d < 0 {
                    return Err(RuntimeError::new(
                        "shape",
                        format!("dimensi tensor tidak boleh negatif: {}", d),
                    )
                    .with_span(span));
                }
                shape.push(d as usize);
            }
            let tensor = match fn_name {
                "zeros" => Tensor::zeros(shape),
                "ones" => Tensor::ones(shape),
                _ => Tensor::rand(shape),
            }
            .map_err(|e| e.with_span(span))?;
            Ok(Value::Tensor(Rc::new(tensor)))
        }
        "relu" | "exp" | "log" | "sigmoid" | "silu" | "tanh" | "transpose" | "softmax" => {
            let Value::Tensor(t) = &arg_vals[0] else {
                return Err(RuntimeError::new("runtime", format!("{} mengharapkan tensor", fn_name))
                    .with_span(span));
            };
            let mut out = match fn_name {
                "relu" => t.relu(),
                "exp" => t.exp(),
                "log" => t.log().map_err(|e| e.with_span(span))?,
                "sigmoid" => t.sigmoid(),
                "silu" => t.silu(),
                "tanh" => t.tanh(),
                "transpose" => t.transpose().map_err(|e| e.with_span(span))?,
                "softmax" => t.softmax().map_err(|e| e.with_span(span))?,
                _ => unreachable!(),
            };
            let mut tape = shared.tape.borrow_mut();
            if let Some(na) = tape.active_node(t.grad) {
                let op = match fn_name {
                    "relu" => TapeOp::Relu {
                        a: Some(na),
                        a_val: (**t).clone(),
                    },
                    "exp" => TapeOp::Exp {
                        a: Some(na),
                        out_val: out.clone(),
                    },
                    "log" => TapeOp::Log {
                        a: Some(na),
                        a_val: (**t).clone(),
                    },
                    "sigmoid" => TapeOp::Sigmoid {
                        a: Some(na),
                        out_val: out.clone(),
                    },
                    "silu" => TapeOp::Silu {
                        a: Some(na),
                        a_val: (**t).clone(),
                    },
                    "tanh" => TapeOp::Tanh {
                        a: Some(na),
                        out_val: out.clone(),
                    },
                    "transpose" => TapeOp::Transpose { a: Some(na) },
                    "softmax" => TapeOp::Softmax {
                        a: Some(na),
                        out_val: out.clone(),
                    },
                    _ => unreachable!(),
                };
                let gref = tape.record_tensor(out.shape.clone(), op);
                out.grad = Some(gref);
            }
            Ok(Value::Tensor(Rc::new(out)))
        }
        "reshape" => {
            let Value::Tensor(t) = &arg_vals[0] else {
                return Err(RuntimeError::new("runtime", "reshape mengharapkan tensor").with_span(span));
            };
            let mut dims = Vec::with_capacity(arg_vals.len() - 1);
            for v in &arg_vals[1..] {
                let Value::Int(d) = v else {
                    return Err(RuntimeError::new("runtime", "dimensi reshape harus i64").with_span(span));
                };
                if *d <= 0 {
                    return Err(RuntimeError::new("shape", format!("dimensi reshape harus > 0, ditemukan {}", d)).with_span(span));
                }
                dims.push(*d as usize);
            }
            let mut out = t.reshape(dims).map_err(|e| e.with_span(span))?;
            let mut tape = shared.tape.borrow_mut();
            if let Some(na) = tape.active_node(t.grad) {
                let gref = tape.record_tensor(out.shape.clone(), TapeOp::Reshape { a: Some(na) });
                out.grad = Some(gref);
            }
            Ok(Value::Tensor(Rc::new(out)))
        }
        "permute" => {
            let Value::Tensor(t) = &arg_vals[0] else {
                return Err(RuntimeError::new("runtime", "permute mengharapkan tensor").with_span(span));
            };
            let mut axes = Vec::with_capacity(arg_vals.len() - 1);
            for v in &arg_vals[1..] {
                let Value::Int(ax) = v else {
                    return Err(RuntimeError::new("runtime", "sumbu permute harus i64").with_span(span));
                };
                if *ax < 0 {
                    return Err(RuntimeError::new("shape", format!("sumbu permute tidak boleh negatif: {}", ax)).with_span(span));
                }
                axes.push(*ax as usize);
            }
            let out = t.permute(&axes).map_err(|e| e.with_span(span))?;
            Ok(Value::Tensor(Rc::new(out)))
        }
        "concat" => {
            let (Value::Tensor(a), Value::Tensor(b), Value::Int(ax)) = (&arg_vals[0], &arg_vals[1], &arg_vals[2]) else {
                return Err(RuntimeError::new("runtime", "concat mengharapkan (tensor, tensor, i64)").with_span(span));
            };
            if *ax < 0 {
                return Err(RuntimeError::new("shape", format!("axis concat tidak boleh negatif: {}", ax)).with_span(span));
            }
            let axis = *ax as usize;
            let mut out = Tensor::concat(a, b, axis).map_err(|e| e.with_span(span))?;
            let mut tape = shared.tape.borrow_mut();
            let na = tape.active_node(a.grad);
            let nb = tape.active_node(b.grad);
            if na.is_some() || nb.is_some() {
                let gref = tape.record_tensor(
                    out.shape.clone(),
                    TapeOp::Concat {
                        a: na,
                        b: nb,
                        a_shape: a.shape.clone(),
                        b_shape: b.shape.clone(),
                        axis,
                    },
                );
                out.grad = Some(gref);
            }
            Ok(Value::Tensor(Rc::new(out)))
        }
        "split" => {
            let (Value::Tensor(t), Value::Int(ax), Value::Int(ch)) = (&arg_vals[0], &arg_vals[1], &arg_vals[2]) else {
                return Err(RuntimeError::new("runtime", "split mengharapkan (tensor, i64, i64)").with_span(span));
            };
            if *ax < 0 || *ch <= 0 {
                return Err(RuntimeError::new("shape", "split axis >= 0 dan chunks > 0").with_span(span));
            }
            let parts = t.split(*ax as usize, *ch as usize).map_err(|e| e.with_span(span))?;
            Ok(Value::List(Rc::new(parts.into_iter().map(|p| Value::Tensor(Rc::new(p))).collect())))
        }
        "argmax" => {
            let Value::Tensor(t) = &arg_vals[0] else {
                return Err(RuntimeError::new("runtime", "argmax mengharapkan tensor").with_span(span));
            };
            let idx = t.argmax().map_err(|e| e.with_span(span))?;
            Ok(Value::Int(idx))
        }
        "sum" => {
            let Value::Tensor(t) = &arg_vals[0] else {
                return Err(RuntimeError::new("runtime", "sum mengharapkan tensor").with_span(span));
            };
            let val = t.sum();
            let mut tape = shared.tape.borrow_mut();
            let out_g = tape.active_node(t.grad).map(|na| {
                tape.record_scalar(TapeOp::Sum {
                    a: Some(na),
                    a_shape: t.shape.clone(),
                })
            });
            Ok(Value::Float(val, out_g))
        }
        "mean" => {
            let Value::Tensor(t) = &arg_vals[0] else {
                return Err(RuntimeError::new("runtime", "mean mengharapkan tensor").with_span(span));
            };
            let val = t.mean().map_err(|e| e.with_span(span))?;
            let mut tape = shared.tape.borrow_mut();
            let out_g = tape.active_node(t.grad).map(|na| {
                tape.record_scalar(TapeOp::Mean {
                    a: Some(na),
                    a_shape: t.shape.clone(),
                })
            });
            Ok(Value::Float(val, out_g))
        }
        "mse_loss" => {
            let (Value::Tensor(pred), Value::Tensor(target)) = (&arg_vals[0], &arg_vals[1]) else {
                return Err(
                    RuntimeError::new("runtime", "mse_loss mengharapkan dua tensor").with_span(span),
                );
            };
            let loss = pred.mse_loss(target).map_err(|e| e.with_span(span))?;
            let mut tape = shared.tape.borrow_mut();
            let np = tape.active_node(pred.grad);
            let nt = tape.active_node(target.grad);
            let out_g = if np.is_some() || nt.is_some() {
                Some(tape.record_scalar(TapeOp::MseLoss {
                    pred: np,
                    target: nt,
                    pred_val: (**pred).clone(),
                    target_val: (**target).clone(),
                }))
            } else {
                None
            };
            Ok(Value::Float(loss, out_g))
        }
        "cross_entropy" => {
            let (Value::Tensor(logits), Value::Tensor(targets)) = (&arg_vals[0], &arg_vals[1]) else {
                return Err(
                    RuntimeError::new("runtime", "cross_entropy mengharapkan dua tensor")
                        .with_span(span),
                );
            };
            let (loss, probs, log_probs) = logits
                .cross_entropy_with_cache(targets)
                .map_err(|e| e.with_span(span))?;
            let mut tape = shared.tape.borrow_mut();
            let nl = tape.active_node(logits.grad);
            let nt = tape.active_node(targets.grad);
            let out_g = if nl.is_some() || nt.is_some() {
                Some(tape.record_scalar(TapeOp::CrossEntropy {
                    logits: nl,
                    targets: nt,
                    probs,
                    log_probs,
                    targets_val: (**targets).clone(),
                }))
            } else {
                None
            };
            Ok(Value::Float(loss, out_g))
        }
        "l2_norm" => {
            let Value::Tensor(t) = &arg_vals[0] else {
                return Err(RuntimeError::new("runtime", "l2_norm mengharapkan tensor").with_span(span));
            };
            if t.shape.len() == 1 {
                let n = t.l2_norm_scalar().map_err(|e| e.with_span(span))?;
                let mut tape = shared.tape.borrow_mut();
                let out_g = tape.active_node(t.grad).map(|na| {
                    tape.record_scalar(TapeOp::L2NormScalar {
                        a: Some(na),
                        a_val: (**t).clone(),
                        out_val: n,
                    })
                });
                Ok(Value::Float(n, out_g))
            } else {
                let mut out = t.l2_norm_rows().map_err(|e| e.with_span(span))?;
                let mut tape = shared.tape.borrow_mut();
                if let Some(na) = tape.active_node(t.grad) {
                    let gref = tape.record_tensor(
                        out.shape.clone(),
                        TapeOp::L2NormRows {
                            a: Some(na),
                            a_val: (**t).clone(),
                            out_val: out.clone(),
                        },
                    );
                    out.grad = Some(gref);
                }
                Ok(Value::Tensor(Rc::new(out)))
            }
        }
        "cosine_sim" => {
            let (Value::Tensor(a), Value::Tensor(b)) = (&arg_vals[0], &arg_vals[1]) else {
                return Err(
                    RuntimeError::new("runtime", "cosine_sim mengharapkan dua tensor").with_span(span),
                );
            };
            match a.cosine_sim(b).map_err(|e| e.with_span(span))? {
                MatmulOut::Scalar(s) => Ok(Value::float(s)),
                MatmulOut::Tensor(t) => Ok(Value::Tensor(Rc::new(t))),
            }
        }
        "topk" => {
            let (Value::Tensor(scores), Value::Int(k)) = (&arg_vals[0], &arg_vals[1]) else {
                return Err(
                    RuntimeError::new("runtime", "topk mengharapkan (f32[N], i64)").with_span(span),
                );
            };
            let idxs = scores.topk(*k).map_err(|e| e.with_span(span))?;
            Ok(Value::List(Rc::new(idxs.into_iter().map(Value::Int).collect())))
        }
        "rmsnorm" => {
            let (Value::Tensor(x), Value::Tensor(w), Value::Float(eps, _)) =
                (&arg_vals[0], &arg_vals[1], &arg_vals[2])
            else {
                return Err(RuntimeError::new(
                    "runtime",
                    "rmsnorm mengharapkan (tensor, tensor, f32)",
                )
                .with_span(span));
            };
            let mut out = x.rmsnorm(w, *eps).map_err(|e| e.with_span(span))?;
            let mut tape = shared.tape.borrow_mut();
            let nx = tape.active_node(x.grad);
            let nw = tape.active_node(w.grad);
            if nx.is_some() || nw.is_some() {
                let gref = tape.record_tensor(
                    out.shape.clone(),
                    TapeOp::RmsNorm {
                        x: nx,
                        w: nw,
                        x_val: (**x).clone(),
                        w_val: (**w).clone(),
                        eps: *eps,
                    },
                );
                out.grad = Some(gref);
            }
            Ok(Value::Tensor(Rc::new(out)))
        }
        "embed" => {
            let (Value::Tensor(tbl), Value::Int(id)) = (&arg_vals[0], &arg_vals[1]) else {
                return Err(
                    RuntimeError::new("runtime", "embed mengharapkan (tensor, i64)")
                        .with_span(span),
                );
            };
            let mut out = tbl.embed(*id).map_err(|e| e.with_span(span))?;
            let mut tape = shared.tape.borrow_mut();
            if let Some(nt) = tape.active_node(tbl.grad) {
                let gref = tape.record_tensor(
                    out.shape.clone(),
                    TapeOp::Embed {
                        tbl: Some(nt),
                        vocab: tbl.shape[0],
                        dim: tbl.shape[1],
                        id: *id as usize,
                    },
                );
                out.grad = Some(gref);
            }
            Ok(Value::Tensor(Rc::new(out)))
        }
        "rope" => {
            let (Value::Tensor(x), Value::Int(pos), Value::Float(theta, _)) =
                (&arg_vals[0], &arg_vals[1], &arg_vals[2])
            else {
                return Err(
                    RuntimeError::new("runtime", "rope mengharapkan (tensor, i64, f32)")
                        .with_span(span),
                );
            };
            let out = x.rope(*pos, *theta).map_err(|e| e.with_span(span))?;
            Ok(Value::Tensor(Rc::new(out)))
        }
        "cache_write" => {
            let (Value::Tensor(cache), Value::Int(pos), Value::Tensor(row)) =
                (&arg_vals[0], &arg_vals[1], &arg_vals[2])
            else {
                return Err(RuntimeError::new(
                    "runtime",
                    "cache_write mengharapkan (tensor, i64, tensor)",
                )
                .with_span(span));
            };
            let out = cache.cache_write(*pos, row).map_err(|e| e.with_span(span))?;
            Ok(Value::Tensor(Rc::new(out)))
        }
        "kv_attention" => {
            let (
                Value::Tensor(q),
                Value::Tensor(kc),
                Value::Tensor(vc),
                Value::Int(kv_len),
            ) = (&arg_vals[0], &arg_vals[1], &arg_vals[2], &arg_vals[3])
            else {
                return Err(RuntimeError::new(
                    "runtime",
                    "kv_attention mengharapkan (tensor, tensor, tensor, i64)",
                )
                .with_span(span));
            };
            let out = q
                .kv_attention(kc, vc, *kv_len)
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Tensor(Rc::new(out)))
        }
        "causal_attention" => {
            let (Value::Tensor(q), Value::Tensor(k), Value::Tensor(v)) =
                (&arg_vals[0], &arg_vals[1], &arg_vals[2])
            else {
                return Err(RuntimeError::new(
                    "runtime",
                    "causal_attention mengharapkan (tensor, tensor, tensor)",
                )
                .with_span(span));
            };
            let mut out = q.causal_attention(k, v).map_err(|e| e.with_span(span))?;
            let mut tape = shared.tape.borrow_mut();
            let nq = tape.active_node(q.grad);
            let nk = tape.active_node(k.grad);
            let nv = tape.active_node(v.grad);
            if nq.is_some() || nk.is_some() || nv.is_some() {
                let gref = tape.record_tensor(
                    out.shape.clone(),
                    TapeOp::CausalAttention {
                        q: nq,
                        k: nk,
                        v: nv,
                        q_val: (**q).clone(),
                        k_val: (**k).clone(),
                        v_val: (**v).clone(),
                    },
                );
                out.grad = Some(gref);
            }
            Ok(Value::Tensor(Rc::new(out)))
        }
        "env" => {
            let Value::Str(key) = &arg_vals[0] else {
                return Err(RuntimeError::new("runtime", "nama env var bukan string").with_span(span));
            };
            std::env::var(key.as_str())
                .map(|v| Value::Str(Rc::new(v)))
                .map_err(|_| {
                    RuntimeError::new(
                        "runtime",
                        format!("environment variable '{}' tidak ditemukan", key),
                    )
                    .with_span(span)
                })
        }
        "assert" => {
            let Some(Value::Bool(cond)) = arg_vals.first() else {
                return Err(
                    RuntimeError::new("assertion", "argumen ke-1 'assert' harus bool")
                        .with_span(span),
                );
            };
            if !*cond {
                let msg = match arg_vals.get(1) {
                    Some(Value::Str(s)) => s.as_str().to_string(),
                    Some(other) => format!("assertion failed: {}", other),
                    None => "kondisi assertion bernilai false".to_string(),
                };
                return Err(RuntimeError::new("assertion", msg).with_span(span));
            }
            Ok(Value::Void)
        }
        "assert_eq" => {
            if arg_vals.len() != 2 {
                return Err(
                    RuntimeError::new("assertion", "'assert_eq' membutuhkan 2 argumen")
                        .with_span(span),
                );
            }
            if arg_vals[0] != arg_vals[1] {
                return Err(RuntimeError::new(
                    "assertion",
                    format!(
                        "assert_eq gagal: kiri = {}, kanan = {}",
                        arg_vals[0], arg_vals[1]
                    ),
                )
                .with_span(span));
            }
            Ok(Value::Void)
        }
        "assert_near" => {
            if arg_vals.len() != 3 {
                return Err(
                    RuntimeError::new("assertion", "'assert_near' membutuhkan 3 argumen")
                        .with_span(span),
                );
            }
            let (Value::Float(a, _), Value::Float(b, _), Value::Float(tol, _)) =
                (&arg_vals[0], &arg_vals[1], &arg_vals[2])
            else {
                return Err(
                    RuntimeError::new("assertion", "argumen 'assert_near' harus f32")
                        .with_span(span),
                );
            };
            let diff = (a - b).abs();
            if !a.is_finite() || !b.is_finite() || !tol.is_finite() || *tol < 0.0 || diff > *tol {
                return Err(RuntimeError::new(
                    "assertion",
                    format!(
                        "assert_near gagal: |{} - {}| = {} (toleransi {})",
                        a, b, diff, tol
                    ),
                )
                .with_span(span));
            }
            Ok(Value::Void)
        }
        _ => Err(RuntimeError::new("runtime", format!("fungsi '{}' tidak dikenal", fn_name)).with_span(span)),
    }
}

async fn eval_optional_timeout_ms(
    shared: Rc<SharedState>,
    args: &[Expr],
    method: &str,
    err_kind: &str,
    span: Span,
    env: &mut Env,
) -> Result<Option<i64>, RuntimeError> {
    if args.is_empty() {
        return Ok(None);
    }
    let Value::Int(ms) = eval_expr(shared, &args[0], env).await? else {
        return Err(RuntimeError::new(
            err_kind,
            format!("argumen timeout_ms '.{}()' harus i64", method),
        )
        .with_span(span));
    };
    if ms < 0 {
        return Err(RuntimeError::new(
            err_kind,
            format!("timeout_ms '.{}()' tidak boleh negatif: {}", method, ms),
        )
        .with_span(span));
    }
    Ok(Some(ms))
}

pub(super) async fn chan_send_wait(ch: &ChanHandle, val: Value) -> bool {
    let mut pending = Some(val);
    loop {
        let notified = ch.send_notify.notified();
        let mut notified = std::pin::pin!(notified);
        notified.as_mut().enable();
        {
            let mut st = ch.state.borrow_mut();
            if st.closed {
                return false;
            }
            let has_room = match st.capacity {
                None => true,
                Some(cap) => st.buf.len() < cap,
            };
            if has_room {
                if let Some(v) = pending.take() {
                    st.buf.push_back(v);
                }
                drop(st);
                ch.recv_notify.notify_one();
                return true;
            }
        }
        notified.await;
    }
}

pub(super) async fn chan_recv_wait(ch: &ChanHandle) -> Option<Value> {
    loop {
        let notified = ch.recv_notify.notified();
        let mut notified = std::pin::pin!(notified);
        notified.as_mut().enable();
        {
            let mut st = ch.state.borrow_mut();
            if let Some(v) = st.buf.pop_front() {
                drop(st);
                ch.send_notify.notify_one();
                return Some(v);
            }
            if st.closed {
                return None;
            }
        }
        notified.await;
    }
}

async fn mutex_lock_wait(mu: &MutexHandle) {
    let cur_tid = tokio::task::try_id();
    loop {
        let notified = mu.notify.notified();
        let mut notified = std::pin::pin!(notified);
        notified.as_mut().enable();
        match mu.owner.get() {
            None => {
                mu.owner.set(Some(cur_tid));
                mu.depth.set(1);
                return;
            }
            Some(owner_tid) if owner_tid == cur_tid => {
                mu.depth.set(mu.depth.get() + 1);
                return;
            }
            Some(_) => {}
        }
        notified.await;
    }
}

fn mutex_try_lock(mu: &MutexHandle) -> bool {
    let cur_tid = tokio::task::try_id();
    match mu.owner.get() {
        None => {
            mu.owner.set(Some(cur_tid));
            mu.depth.set(1);
            true
        }
        Some(owner_tid) if owner_tid == cur_tid => {
            mu.depth.set(mu.depth.get() + 1);
            true
        }
        Some(_) => false,
    }
}

fn mutex_unlock(mu: &MutexHandle) {
    let cur_tid = tokio::task::try_id();
    if mu.owner.get() == Some(cur_tid) && mu.depth.get() > 0 {
        let next = mu.depth.get() - 1;
        mu.depth.set(next);
        if next == 0 {
            mu.owner.set(None);
            mu.notify.notify_waiters();
        }
    }
}

async fn rwlock_read_lock_wait(rw: &RwLockHandle) {
    loop {
        let notified = rw.notify.notified();
        let mut notified = std::pin::pin!(notified);
        notified.as_mut().enable();
        if rw.writer.get().is_none() {
            rw.readers.set(rw.readers.get() + 1);
            return;
        }
        notified.await;
    }
}

async fn rwlock_write_lock_wait(rw: &RwLockHandle) {
    let cur_tid = tokio::task::try_id();
    loop {
        let notified = rw.notify.notified();
        let mut notified = std::pin::pin!(notified);
        notified.as_mut().enable();
        if rw.writer.get().is_none() && rw.readers.get() == 0 {
            rw.writer.set(Some(cur_tid));
            return;
        }
        notified.await;
    }
}

fn rwlock_read_unlock(rw: &RwLockHandle) {
    let cur = rw.readers.get();
    if cur > 0 {
        let next = cur - 1;
        rw.readers.set(next);
        if next == 0 && rw.writer.get().is_none() {
            rw.notify.notify_waiters();
        }
    }
}

fn rwlock_write_unlock(rw: &RwLockHandle) {
    if rw.writer.get().is_some() {
        rw.writer.set(None);
        rw.notify.notify_waiters();
    }
}

fn rwlock_try_read_lock(rw: &RwLockHandle) -> bool {
    if rw.writer.get().is_some() {
        return false;
    }
    rw.readers.set(rw.readers.get() + 1);
    true
}

fn rwlock_try_write_lock(rw: &RwLockHandle) -> bool {
    let cur_tid = tokio::task::try_id();
    if rw.writer.get().is_none() && rw.readers.get() == 0 {
        rw.writer.set(Some(cur_tid));
        true
    } else {
        false
    }
}

#[cfg(unix)]
pub(super) async fn unix_accept_wait(
    ul: &UnixListenerHandle,
    span: Span,
) -> Result<Option<Value>, RuntimeError> {
    let notified = ul.closed_notify.notified();
    let mut notified = std::pin::pin!(notified);
    notified.as_mut().enable();
    if ul.closed.get() {
        return Ok(None);
    }
    let listener_opt = ul.listener.borrow().clone();
    let Some(listener) = listener_opt else {
        return Ok(None);
    };
    tokio::select! {
        biased;
        _ = &mut notified => Ok(None),
        res = listener.accept() => match res {
            Ok((stream, _)) => {
                let (rd, wr) = stream.into_split();
                Ok(Some(Value::UnixStream(Rc::new(crate::value::UnixStreamInner {
                    path: ul.path.clone(),
                    reader: tokio::sync::Mutex::new(Some(crate::value::UnixReaderState {
                        reader: tokio::io::BufReader::new(rd),
                        buf: String::new(),
                    })),
                    writer: tokio::sync::Mutex::new(Some(wr)),
                }))))
            }
            Err(e) => Err(RuntimeError::new(
                "unix",
                format!("gagal menerima koneksi pada '{}': {}", ul.path, e),
            )
            .with_span(span)),
        }
    }
}

#[cfg(not(unix))]
pub(super) async fn unix_accept_wait(
    ul: &UnixListenerHandle,
    span: Span,
) -> Result<Option<Value>, RuntimeError> {
    let _ = ul;
    Err(RuntimeError::new("unix", "Unix socket hanya didukung di Unix/POSIX").with_span(span))
}

#[cfg(unix)]
pub(super) async fn unix_read_line_wait(
    us: &UnixStreamHandle,
    span: Span,
) -> Result<Option<Value>, RuntimeError> {
    use tokio::io::AsyncBufReadExt;
    let mut guard = us.reader.lock().await;
    let Some(st) = guard.as_mut() else {
        return Ok(None);
    };
    let n = st.reader.read_line(&mut st.buf).await.map_err(|e| {
        RuntimeError::new(
            "unix",
            format!("gagal membaca dari '{}': {}", us.path, e),
        )
        .with_span(span)
    })?;
    if n == 0 && st.buf.is_empty() {
        return Ok(None);
    }
    let mut line = std::mem::take(&mut st.buf);
    if line.ends_with('\n') {
        line.pop();
        if line.ends_with('\r') {
            line.pop();
        }
    }
    Ok(Some(Value::Str(Rc::new(line))))
}

#[cfg(not(unix))]
pub(super) async fn unix_read_line_wait(
    us: &UnixStreamHandle,
    span: Span,
) -> Result<Option<Value>, RuntimeError> {
    let _ = us;
    Err(RuntimeError::new("unix", "Unix socket hanya didukung di Unix/POSIX").with_span(span))
}

#[cfg(unix)]
async fn write_unix_stream(
    us: &UnixStreamHandle,
    data: &str,
    append_newline: bool,
    span: Span,
) -> Result<(), RuntimeError> {
    use tokio::io::AsyncWriteExt;
    let mut guard = us.writer.lock().await;
    let Some(wr) = guard.as_mut() else {
        return Err(
            RuntimeError::new("unix", format!("UnixStream '{}' sudah ditutup", us.path))
                .with_span(span),
        );
    };
    wr.write_all(data.as_bytes()).await.map_err(|e| {
        RuntimeError::new("unix", format!("gagal menulis ke '{}': {}", us.path, e))
            .with_span(span)
    })?;
    if append_newline {
        wr.write_all(b"\n").await.map_err(|e| {
            RuntimeError::new("unix", format!("gagal menulis newline ke '{}': {}", us.path, e))
                .with_span(span)
        })?;
    }
    wr.flush().await.map_err(|e| {
        RuntimeError::new("unix", format!("gagal flush '{}': {}", us.path, e)).with_span(span)
    })
}

#[cfg(not(unix))]
async fn write_unix_stream(
    us: &UnixStreamHandle,
    data: &str,
    append_newline: bool,
    span: Span,
) -> Result<(), RuntimeError> {
    let _ = (us, data, append_newline);
    Err(RuntimeError::new("unix", "Unix socket hanya didukung di Unix/POSIX").with_span(span))
}

fn check_child_alive(cp: &crate::value::ChildProcHandle, span: Span) -> Result<bool, RuntimeError> {
    if cp.exit_status.borrow().is_some() {
        return Ok(false);
    }
    let mut guard = cp.child.borrow_mut();
    let Some(ref mut ch) = *guard else {
        return Ok(false);
    };
    match ch.try_wait() {
        Ok(Some(st)) => {
            *cp.exit_status.borrow_mut() = Some(st.code().unwrap_or(-1) as i64);
            *guard = None;
            Ok(false)
        }
        Ok(None) => Ok(true),
        Err(e) => Err(RuntimeError::new(
            "proc",
            format!("gagal memeriksa status proses anak {}: {}", cp.pid, e),
        )
        .with_span(span)),
    }
}

fn write_child_stdin(
    cp: &crate::value::ChildProcHandle,
    data: &str,
    append_newline: bool,
    span: Span,
) -> Result<(), RuntimeError> {
    let mut sin_guard = cp.stdin.borrow_mut();
    let Some(ref mut stdin) = *sin_guard else {
        return Err(
            RuntimeError::new("proc", format!("stdin proses {} sudah ditutup", cp.pid))
                .with_span(span),
        );
    };
    use std::io::Write;
    stdin.write_all(data.as_bytes()).map_err(|e| {
        RuntimeError::new("proc", format!("gagal menulis ke stdin proses {}: {}", cp.pid, e))
            .with_span(span)
    })?;
    if append_newline {
        stdin.write_all(b"\n").map_err(|e| {
            RuntimeError::new("proc", format!("gagal menulis newline ke stdin proses {}: {}", cp.pid, e))
                .with_span(span)
        })?;
    }
    stdin.flush().map_err(|e| {
        RuntimeError::new("proc", format!("gagal flush stdin proses {}: {}", cp.pid, e))
            .with_span(span)
    })
}

async fn read_child_pipe_line(
    rx_mtx: &tokio::sync::Mutex<tokio::sync::mpsc::UnboundedReceiver<String>>,
    timeout_ms: Option<i64>,
    method: &str,
    span: Span,
) -> Result<Value, RuntimeError> {
    let mut rx = rx_mtx.lock().await;
    let res = match timeout_ms {
        Some(ms) => {
            match tokio::time::timeout(
                std::time::Duration::from_millis(ms as u64),
                rx.recv(),
            )
            .await
            {
                Ok(v) => v,
                Err(_) => {
                    return Err(RuntimeError::new(
                        "proc",
                        format!("timeout pada '.{}()' setelah {} ms", method, ms),
                    )
                    .with_span(span));
                }
            }
        }
        None => rx.recv().await,
    };
    match res {
        Some(line) => Ok(Value::Option(Some(Box::new(Value::Str(Rc::new(line)))))),
        None => Ok(Value::Option(None)),
    }
}

async fn wait_child_proc(
    cp: &crate::value::ChildProcHandle,
    timeout_ms: Option<i64>,
    span: Span,
) -> Result<i64, RuntimeError> {
    if let Some(code) = *cp.exit_status.borrow() {
        return Ok(code);
    }
    let deadline = timeout_ms.map(|ms| {
        std::time::Instant::now() + std::time::Duration::from_millis(ms as u64)
    });
    loop {
        {
            let mut guard = cp.child.borrow_mut();
            if let Some(ref mut ch) = *guard {
                match ch.try_wait() {
                    Ok(Some(st)) => {
                        let code = st.code().unwrap_or(-1) as i64;
                        *cp.exit_status.borrow_mut() = Some(code);
                        *guard = None;
                        return Ok(code);
                    }
                    Ok(None) => {}
                    Err(e) => {
                        return Err(RuntimeError::new(
                            "proc",
                            format!("gagal menunggu proses {}: {}", cp.pid, e),
                        )
                        .with_span(span));
                    }
                }
            } else {
                let code = cp.exit_status.borrow().unwrap_or(-1);
                return Ok(code);
            }
        }
        if let Some(dl) = deadline {
            if std::time::Instant::now() >= dl {
                let _ = cp.stdin.borrow_mut().take();
                let mut guard = cp.child.borrow_mut();
                if let Some(mut ch) = guard.take() {
                    crate::value::kill_child_process_group(cp.pid, &mut ch);
                }
                *cp.exit_status.borrow_mut() = Some(-1);
                return Err(RuntimeError::new(
                    "proc",
                    format!(
                        "timeout pada '.wait()' proses {} setelah {} ms",
                        cp.pid,
                        timeout_ms.unwrap_or(0)
                    ),
                )
                .with_span(span));
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    }
}

fn kill_child_proc(cp: &crate::value::ChildProcHandle, span: Span) -> Result<(), RuntimeError> {
    let _ = cp.stdin.borrow_mut().take();
    if cp.exit_status.borrow().is_some() {
        return Ok(());
    }
    let mut guard = cp.child.borrow_mut();
    let Some(mut ch) = guard.take() else {
        return Ok(());
    };
    match ch.try_wait() {
        Ok(Some(st)) => {
            *cp.exit_status.borrow_mut() = Some(st.code().unwrap_or(-1) as i64);
            Ok(())
        }
        Ok(None) => {
            crate::value::kill_child_process_group(cp.pid, &mut ch);
            *cp.exit_status.borrow_mut() = Some(-1);
            Ok(())
        }
        Err(e) => Err(RuntimeError::new(
            "proc",
            format!("gagal menghentikan proses {}: {}", cp.pid, e),
        )
        .with_span(span)),
    }
}

pub(super) async fn tcp_accept_wait(
    tl: &TcpListenerHandle,
    span: Span,
) -> Result<Option<Value>, RuntimeError> {
    let notified = tl.closed_notify.notified();
    let mut notified = std::pin::pin!(notified);
    notified.as_mut().enable();
    if tl.closed.get() {
        return Ok(None);
    }
    let listener_opt = tl.listener.borrow().clone();
    let Some(listener) = listener_opt else {
        return Ok(None);
    };
    tokio::select! {
        biased;
        _ = &mut notified => Ok(None),
        res = listener.accept() => match res {
            Ok((stream, peer)) => {
                let local_addr = stream.local_addr().map(|a| a.to_string()).unwrap_or_else(|_| tl.local_addr.clone());
                let (rd, wr) = stream.into_split();
                Ok(Some(Value::TcpStream(Rc::new(crate::value::TcpStreamInner {
                    local_addr,
                    peer_addr: peer.to_string(),
                    timeout_ms: 0,
                    reader: tokio::sync::Mutex::new(Some(crate::value::TcpReaderState {
                        reader: tokio::io::BufReader::new(Box::new(rd)),
                        buf: String::new(),
                    })),
                    writer: tokio::sync::Mutex::new(Some(Box::new(wr))),
                }))))
            }
            Err(e) => Err(RuntimeError::new(
                "net",
                format!("gagal menerima koneksi TCP pada '{}': {}", tl.local_addr, e),
            )
            .with_span(span)),
        }
    }
}

/// A reset peer reads as a closed stream, the same as the native runtime.
fn tcp_peer_gone(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::{BrokenPipe, ConnectionAborted, ConnectionReset, UnexpectedEof};
    matches!(e.kind(), ConnectionReset | ConnectionAborted | BrokenPipe | UnexpectedEof)
}

pub(super) async fn tcp_read_line_wait(
    ts: &TcpStreamHandle,
    span: Span,
) -> Result<Option<Value>, RuntimeError> {
    use tokio::io::AsyncBufReadExt;
    let mut guard = ts.reader.lock().await;
    let Some(st) = guard.as_mut() else {
        return Ok(None);
    };
    let n = match st.reader.read_line(&mut st.buf).await {
        Ok(n) => n,
        Err(e) if tcp_peer_gone(&e) => 0,
        Err(e) => {
            return Err(RuntimeError::new("net", format!("gagal membaca TCP '{}': {}", ts.peer_addr, e))
                .with_span(span))
        }
    };
    if n == 0 && st.buf.is_empty() {
        return Ok(None);
    }
    let mut line = std::mem::take(&mut st.buf);
    if line.ends_with('\n') {
        line.pop();
        if line.ends_with('\r') {
            line.pop();
        }
    }
    Ok(Some(Value::Str(Rc::new(line))))
}

async fn tcp_read_some(
    ts: &TcpStreamHandle,
    max_bytes: usize,
    span: Span,
) -> Result<Option<Vec<u8>>, RuntimeError> {
    use tokio::io::AsyncReadExt;
    let mut guard = ts.reader.lock().await;
    let Some(st) = guard.as_mut() else {
        return Ok(None);
    };
    if max_bytes == 0 {
        return Ok(Some(Vec::new()));
    }
    let mut buf = vec![0u8; max_bytes];
    let read = st.reader.read(&mut buf);
    let n = if ts.timeout_ms > 0 {
        match tokio::time::timeout(std::time::Duration::from_millis(ts.timeout_ms as u64), read).await {
            Ok(r) => r,
            Err(_) => return Ok(None),
        }
    } else {
        read.await
    };
    let n = match n {
        Ok(n) => n,
        Err(e) if tcp_peer_gone(&e) => return Ok(None),
        Err(e) => {
            return Err(RuntimeError::new("net", format!("gagal membaca TCP '{}': {}", ts.peer_addr, e))
                .with_span(span))
        }
    };
    if n == 0 {
        return Ok(None);
    }
    buf.truncate(n);
    Ok(Some(buf))
}

async fn tcp_read_exact(
    ts: &TcpStreamHandle,
    n: usize,
    span: Span,
) -> Result<Option<Vec<u8>>, RuntimeError> {
    use tokio::io::AsyncReadExt;
    let mut guard = ts.reader.lock().await;
    let Some(st) = guard.as_mut() else {
        return Ok(None);
    };
    if n == 0 {
        return Ok(Some(Vec::new()));
    }
    let mut buf = vec![0u8; n];
    let read = st.reader.read_exact(&mut buf);
    let res = if ts.timeout_ms > 0 {
        match tokio::time::timeout(std::time::Duration::from_millis(ts.timeout_ms as u64), read).await {
            Ok(r) => r,
            Err(_) => return Ok(None),
        }
    } else {
        read.await
    };
    match res {
        Ok(_) => Ok(Some(buf)),
        Err(e) if tcp_peer_gone(&e) => Ok(None),
        Err(e) => Err(RuntimeError::new("net", format!("gagal read_exact TCP '{}': {}", ts.peer_addr, e)).with_span(span)),
    }
}

async fn write_tcp_stream(
    ts: &TcpStreamHandle,
    data: &[u8],
    span: Span,
) -> Result<usize, RuntimeError> {
    use tokio::io::AsyncWriteExt;
    let mut guard = ts.writer.lock().await;
    let Some(wr) = guard.as_mut() else {
        return Err(RuntimeError::new("net", "TcpStream sudah ditutup").with_span(span));
    };
    wr.write_all(data).await.map_err(|e| {
        RuntimeError::new("net", format!("gagal menulis TCP '{}': {}", ts.peer_addr, e))
            .with_span(span)
    })?;
    wr.flush().await.map_err(|e| {
        RuntimeError::new("net", format!("gagal flush TCP '{}': {}", ts.peer_addr, e))
            .with_span(span)
    })?;
    Ok(data.len())
}

pub(super) async fn ws_accept_wait(
    wl: &WsListenerHandle,
    span: Span,
) -> Result<Option<Value>, RuntimeError> {
    let notified = wl.closed_notify.notified();
    let mut notified = std::pin::pin!(notified);
    notified.as_mut().enable();
    if wl.closed.get() {
        return Ok(None);
    }
    let listener_opt = wl.listener.borrow().clone();
    let Some(listener) = listener_opt else {
        return Ok(None);
    };
    tokio::select! {
        biased;
        _ = &mut notified => Ok(None),
        res = listener.accept() => match res {
            Ok((mut stream, peer)) => {
                crate::ws::server_handshake(&mut stream)
                    .await
                    .map_err(|msg| RuntimeError::new("ws", msg).with_span(span))?;
                let (rd, wr) = stream.into_split();
                Ok(Some(Value::WsConn(Rc::new(crate::value::WsConnInner {
                    peer_addr: peer.to_string(),
                    is_client: false,
                    closed: std::cell::Cell::new(false),
                    reader: tokio::sync::Mutex::new(Some(tokio::io::BufReader::new(rd))),
                    writer: tokio::sync::Mutex::new(Some(wr)),
                }))))
            }
            Err(e) => Err(RuntimeError::new(
                "ws",
                format!("gagal menerima koneksi WS '{}': {}", wl.local_addr, e),
            )
            .with_span(span)),
        }
    }
}

async fn ws_send_frame(
    wc: &WsConnHandle,
    opcode: crate::ws::WsOpcode,
    payload: &[u8],
    span: Span,
) -> Result<(), RuntimeError> {
    use tokio::io::AsyncWriteExt;
    let mask_key = [0x11u8, 0x22u8, 0x33u8, 0x44u8];
    let frame = crate::ws::encode_frame(opcode, payload, wc.is_client, mask_key);
    let mut guard = wc.writer.lock().await;
    let Some(wr) = guard.as_mut() else {
        return Err(RuntimeError::new("ws", "WsConn sudah ditutup").with_span(span));
    };
    wr.write_all(&frame).await.map_err(|e| {
        RuntimeError::new("ws", format!("gagal mengirim frame WS '{}': {}", wc.peer_addr, e))
            .with_span(span)
    })?;
    wr.flush().await.map_err(|e| {
        RuntimeError::new("ws", format!("gagal flush frame WS '{}': {}", wc.peer_addr, e))
            .with_span(span)
    })?;
    Ok(())
}

pub(super) async fn ws_recv_wait(
    wc: &WsConnHandle,
    span: Span,
) -> Result<Option<Vec<u8>>, RuntimeError> {
    loop {
        let mut guard = wc.reader.lock().await;
        let Some(rd) = guard.as_mut() else {
            return Ok(None);
        };
        let frame_opt = crate::ws::read_raw_frame(rd)
            .await
            .map_err(|msg| RuntimeError::new("ws", msg).with_span(span))?;
        drop(guard);
        let Some((_, opcode, payload)) = frame_opt else {
            wc.closed.set(true);
            return Ok(None);
        };
        match opcode {
            crate::ws::WsOpcode::Text | crate::ws::WsOpcode::Binary | crate::ws::WsOpcode::Cont => {
                return Ok(Some(payload));
            }
            crate::ws::WsOpcode::Ping => {
                let _ = ws_send_frame(wc, crate::ws::WsOpcode::Pong, &payload, span).await;
            }
            crate::ws::WsOpcode::Pong => {}
            crate::ws::WsOpcode::Close => {
                if !wc.closed.get() {
                    let _ = ws_send_frame(wc, crate::ws::WsOpcode::Close, &[], span).await;
                    wc.closed.set(true);
                }
                return Ok(None);
            }
        }
    }
}

pub(super) fn call_value_async(
    shared: Rc<SharedState>,
    callable: Value,
    args: Vec<Value>,
    span: Span,
) -> super::BoxFut<'static, Result<Value, RuntimeError>> {
    Box::pin(async move {
        match callable {
            Value::FnRef(name) => call_user_fn(shared, &name, args, span).await,
            Value::Closure {
                params,
                body,
                env: captured,
            } => {
                if params.len() != args.len() {
                    return Err(RuntimeError::new(
                        "runtime",
                        format!(
                            "closure mengharapkan {} argumen, ditemukan {}",
                            params.len(),
                            args.len()
                        ),
                    )
                    .with_span(span));
                }
                let mut cenv = Env::new();
                for (k, v) in captured.iter() {
                    cenv.define(k, v.clone());
                }
                cenv.push_scope();
                for (p, a) in params.iter().zip(args) {
                    cenv.define(p, a);
                }
                match &body {
                    LambdaBody::Expr(e) => eval_expr(shared, e, &mut cenv).await,
                    LambdaBody::Block(blk) => match super::eval::eval_block(shared, blk, &mut cenv).await? {
                        super::Flow::Return(v) => Ok(v),
                        super::Flow::Normal => Ok(Value::Void),
                        super::Flow::Break | super::Flow::Continue => Err(RuntimeError::new(
                            "runtime",
                            "break/continue tidak valid di luar loop",
                        )
                        .with_span(span)),
                    },
                }
            }
            _ => Err(RuntimeError::new("runtime", "nilai bukan fungsi/closure").with_span(span)),
        }
    })
}
