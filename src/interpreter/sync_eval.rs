// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;

use crate::ast::*;
use crate::diagnostic::RuntimeError;
use crate::runtime::enforce_tensor_dims;
use crate::span::Span;
use crate::types::Type;
use crate::value::Value;

use super::calls::{
    apply_bytes_append_method, apply_bytes_clear_method, apply_push_method, apply_remove_method,
    eval_builtin_sync, eval_bytes_concat_method, eval_bytes_get_method, eval_bytes_slice_method,
    eval_get_method, eval_has_method, eval_header_all_method, eval_header_method, eval_try_send_method,
    eval_unwrap_or_method, eval_zero_arg_value_method, expr_is_lvalue, is_sync_builtin,
};
use super::eval::{
    apply_try_op, assign_field_value, assign_index_value, eval_binary, eval_field_access,
    eval_index_access, eval_unary, finish_enum_ctor, match_pattern, navigate_mut,
    resolve_ann_dims, value_to_map_key, LValueStep, MatchOutcome,
};
use super::namespaces::{call_namespace_sync, is_sync_namespace_call};
use super::{bind_sig_binop_dims, bind_sig_syms_only, Env, Flow, SharedState};

pub(super) fn analyze_sync_fns(fn_decls: &HashMap<String, Arc<FnDecl>>) -> HashMap<String, bool> {
    let mut sync_map: HashMap<String, bool> =
        fn_decls.keys().map(|k| (k.clone(), true)).collect();
    let mut method_to_impl_keys: HashMap<String, Vec<String>> = HashMap::new();
    for key in fn_decls.keys() {
        if let Some((_, mname)) = key.split_once("::") {
            method_to_impl_keys
                .entry(mname.to_string())
                .or_default()
                .push(key.clone());
        }
    }

    loop {
        let mut changed = false;
        for (fname, decl) in fn_decls {
            if !sync_map[fname] {
                continue;
            }
            let ok = block_is_sync_with(&decl.body, &sync_map, &method_to_impl_keys);
            if !ok {
                sync_map.insert(fname.clone(), false);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    sync_map
}

pub(super) fn stmt_is_sync(stmt: &Stmt, shared: &SharedState) -> bool {
    stmt_is_sync_with(stmt, &shared.fn_is_sync, &HashMap::new(), Some(shared))
}

pub(super) fn expr_is_sync(expr: &Expr, shared: &SharedState) -> bool {
    expr_is_sync_with(expr, &shared.fn_is_sync, &HashMap::new(), Some(shared))
}

fn block_is_sync_with(
    block: &Block,
    fn_is_sync: &HashMap<String, bool>,
    method_to_impl_keys: &HashMap<String, Vec<String>>,
) -> bool {
    block
        .stmts
        .iter()
        .all(|s| stmt_is_sync_with(s, fn_is_sync, method_to_impl_keys, None))
}

fn stmt_is_sync_with(
    stmt: &Stmt,
    fn_is_sync: &HashMap<String, bool>,
    method_to_impl_keys: &HashMap<String, Vec<String>>,
    shared: Option<&SharedState>,
) -> bool {
    match stmt {
        Stmt::Let { value, .. } => expr_is_sync_with(value, fn_is_sync, method_to_impl_keys, shared),
        Stmt::Assign { target, value, .. } => {
            let target_ok = match target {
                AssignTarget::Var { .. } => true,
                AssignTarget::Index { object, index, .. } => {
                    expr_is_sync_with(object, fn_is_sync, method_to_impl_keys, shared)
                        && expr_is_sync_with(index, fn_is_sync, method_to_impl_keys, shared)
                }
                AssignTarget::Field { object, .. } => {
                    expr_is_sync_with(object, fn_is_sync, method_to_impl_keys, shared)
                }
            };
            target_ok && expr_is_sync_with(value, fn_is_sync, method_to_impl_keys, shared)
        }
        Stmt::If {
            cond,
            then_block,
            else_branch,
            ..
        } => {
            expr_is_sync_with(cond, fn_is_sync, method_to_impl_keys, shared)
                && then_block
                    .stmts
                    .iter()
                    .all(|s| stmt_is_sync_with(s, fn_is_sync, method_to_impl_keys, shared))
                && match else_branch {
                    None => true,
                    Some(ElseBranch::Block(blk)) => blk
                        .stmts
                        .iter()
                        .all(|s| stmt_is_sync_with(s, fn_is_sync, method_to_impl_keys, shared)),
                    Some(ElseBranch::If(nested)) => {
                        stmt_is_sync_with(nested, fn_is_sync, method_to_impl_keys, shared)
                    }
                }
        }
        Stmt::ForIn { iter, body, .. } => {
            expr_is_sync_with(iter, fn_is_sync, method_to_impl_keys, shared)
                && body
                    .stmts
                    .iter()
                    .all(|s| stmt_is_sync_with(s, fn_is_sync, method_to_impl_keys, shared))
        }
        Stmt::ForRange {
            start, end, body, ..
        } => {
            expr_is_sync_with(start, fn_is_sync, method_to_impl_keys, shared)
                && expr_is_sync_with(end, fn_is_sync, method_to_impl_keys, shared)
                && body
                    .stmts
                    .iter()
                    .all(|s| stmt_is_sync_with(s, fn_is_sync, method_to_impl_keys, shared))
        }
        Stmt::While { cond, body, .. } => {
            expr_is_sync_with(cond, fn_is_sync, method_to_impl_keys, shared)
                && body
                    .stmts
                    .iter()
                    .all(|s| stmt_is_sync_with(s, fn_is_sync, method_to_impl_keys, shared))
        }
        Stmt::Return(expr_opt, _) => expr_opt
            .as_ref()
            .is_none_or(|e| expr_is_sync_with(e, fn_is_sync, method_to_impl_keys, shared)),
        Stmt::Break(_) | Stmt::Continue(_) => true,
        Stmt::TryCatch {
            try_block,
            catch_block,
            ..
        } => {
            try_block
                .stmts
                .iter()
                .all(|s| stmt_is_sync_with(s, fn_is_sync, method_to_impl_keys, shared))
                && catch_block
                    .stmts
                    .iter()
                    .all(|s| stmt_is_sync_with(s, fn_is_sync, method_to_impl_keys, shared))
        }
        Stmt::Defer { body, .. } => body
            .stmts
            .iter()
            .all(|s| stmt_is_sync_with(s, fn_is_sync, method_to_impl_keys, shared)),
        Stmt::ExprStmt(expr, _) => expr_is_sync_with(expr, fn_is_sync, method_to_impl_keys, shared),
    }
}

fn impl_methods_all_sync(
    field: &str,
    fn_is_sync: &HashMap<String, bool>,
    method_to_impl_keys: &HashMap<String, Vec<String>>,
    shared: Option<&SharedState>,
) -> bool {
    if let Some(sh) = shared {
        let suffix = format!("::{}", field);
        return sh
            .fn_is_sync
            .iter()
            .filter(|(k, _)| k.ends_with(&suffix))
            .all(|(_, &is_s)| is_s);
    }
    match method_to_impl_keys.get(field) {
        Some(keys) => keys
            .iter()
            .all(|k| fn_is_sync.get(k).copied().unwrap_or(false)),
        None => true,
    }
}

fn has_any_impl_method(
    field: &str,
    method_to_impl_keys: &HashMap<String, Vec<String>>,
    shared: Option<&SharedState>,
) -> bool {
    if let Some(sh) = shared {
        let suffix = format!("::{}", field);
        return sh.fn_decls.keys().any(|k| k.ends_with(&suffix));
    }
    method_to_impl_keys.contains_key(field)
}

fn is_builtin_namespace(ns: &str) -> bool {
    matches!(
        ns,
        "str"
            | "autograd"
            | "py"
            | "llm"
            | "http"
            | "json"
            | "toml"
            | "yaml"
            | "env"
            | "fs"
            | "gguf"
            | "mcp"
            | "io"
            | "db"
            | "time"
            | "crypto"
            | "regex"
            | "gzip"
            | "zip"
            | "os"
            | "proc"
            | "chan"
            | "sync"
            | "unix"
            | "ffi"
            | "bytes"
    )
}

fn is_sync_receiver_method(field: &str) -> bool {
    matches!(
        field,
        "push"
            | "len"
            | "get"
            | "has"
            | "remove"
            | "keys"
            | "values"
            | "header"
            | "header_all"
            | "is_some"
            | "is_none"
            | "is_ok"
            | "is_err"
            | "unwrap_or"
            | "ok"
            | "err"
            | "pid"
            | "is_alive"
            | "close_stdin"
            | "path"
            | "try_read_line"
            | "kill"
            | "try_send"
            | "try_recv"
            | "is_closed"
            | "slice"
            | "concat"
            | "append"
            | "clear"
            | "to_str"
            | "to_hex"
            | "to_base64"
            | "to_base64url"
            | "to_list"
    )
}

fn expr_is_sync_with(
    expr: &Expr,
    fn_is_sync: &HashMap<String, bool>,
    method_to_impl_keys: &HashMap<String, Vec<String>>,
    shared: Option<&SharedState>,
) -> bool {
    match &expr.kind {
        ExprKind::IntLit(_)
        | ExprKind::FloatLit(_)
        | ExprKind::BoolLit(_)
        | ExprKind::StrLit(_)
        | ExprKind::Ident(_)
        | ExprKind::TypeArg(_) => true,
        ExprKind::Lambda { .. } => false,
        ExprKind::ListLit(items) => items
            .iter()
            .all(|e| expr_is_sync_with(e, fn_is_sync, method_to_impl_keys, shared)),
        ExprKind::MapLit(entries) => entries.iter().all(|(k, v)| {
            expr_is_sync_with(k, fn_is_sync, method_to_impl_keys, shared)
                && expr_is_sync_with(v, fn_is_sync, method_to_impl_keys, shared)
        }),
        ExprKind::StructLit { fields, .. } => fields
            .iter()
            .all(|(_, _, e)| expr_is_sync_with(e, fn_is_sync, method_to_impl_keys, shared)),
        ExprKind::Unary { expr: inner, .. }
        | ExprKind::Field { object: inner, .. }
        | ExprKind::TryOp(inner) => expr_is_sync_with(inner, fn_is_sync, method_to_impl_keys, shared),
        ExprKind::Index { object, index } => {
            expr_is_sync_with(object, fn_is_sync, method_to_impl_keys, shared)
                && expr_is_sync_with(index, fn_is_sync, method_to_impl_keys, shared)
        }
        ExprKind::Binary { left, right, .. } => {
            expr_is_sync_with(left, fn_is_sync, method_to_impl_keys, shared)
                && expr_is_sync_with(right, fn_is_sync, method_to_impl_keys, shared)
        }
        ExprKind::Match { scrutinee, arms } => {
            expr_is_sync_with(scrutinee, fn_is_sync, method_to_impl_keys, shared)
                && arms.iter().all(|arm| match &arm.body {
                    MatchArmBody::Block(blk) => blk
                        .stmts
                        .iter()
                        .all(|s| stmt_is_sync_with(s, fn_is_sync, method_to_impl_keys, shared)),
                    MatchArmBody::Expr(e) => {
                        expr_is_sync_with(e, fn_is_sync, method_to_impl_keys, shared)
                    }
                })
        }
        ExprKind::Spawn(_) | ExprKind::Select { .. } => false,
        ExprKind::EnumCtor {
            enum_name,
            variant,
            args,
            ..
        } => {
            if !args
                .iter()
                .all(|a| expr_is_sync_with(a, fn_is_sync, method_to_impl_keys, shared))
            {
                return false;
            }
            if enum_name == "Self" {
                impl_methods_all_sync(variant, fn_is_sync, method_to_impl_keys, shared)
            } else {
                let key = impl_method_key(enum_name, variant);
                fn_is_sync.get(&key).copied().unwrap_or(true)
            }
        }
        ExprKind::Call { callee, args, .. } => {
            if !args
                .iter()
                .all(|a| expr_is_sync_with(a, fn_is_sync, method_to_impl_keys, shared))
            {
                return false;
            }
            match &callee.kind {
                ExprKind::Ident(fn_name) => {
                    if fn_name == "join" {
                        false
                    } else if is_sync_builtin(fn_name) {
                        true
                    } else {
                        fn_is_sync.get(fn_name).copied().unwrap_or(false)
                    }
                }
                ExprKind::Field { object, field, .. } => {
                    if !expr_is_sync_with(object, fn_is_sync, method_to_impl_keys, shared) {
                        return false;
                    }
                    if !impl_methods_all_sync(field, fn_is_sync, method_to_impl_keys, shared) {
                        return false;
                    }
                    if let ExprKind::Ident(ns) = &object.kind {
                        if is_sync_namespace_call(ns, field) && field != "read_line" {
                            return true;
                        }
                        if is_builtin_namespace(ns) {
                            return false;
                        }
                    }
                    if field == "get" && args.is_empty() {
                        return false;
                    }
                    is_sync_receiver_method(field)
                        || has_any_impl_method(field, method_to_impl_keys, shared)
                }
                _ => false,
            }
        }
    }
}

pub(super) fn call_user_fn_sync(
    shared: &Rc<SharedState>,
    name: &str,
    args: Vec<Value>,
    call_span: Span,
) -> Result<Value, RuntimeError> {
    let (ret, _) = call_user_fn_inner_sync(shared, name, args, call_span)?;
    Ok(ret)
}

pub(super) fn call_user_fn_inner_sync(
    shared: &Rc<SharedState>,
    name: &str,
    args: Vec<Value>,
    call_span: Span,
) -> Result<(Value, Option<Value>), RuntimeError> {
    if shared.extern_fns.contains(name) {
        return Err(RuntimeError::new(
            "runtime",
            format!(
                "fungsi extern '{}' hanya tersedia pada kompilasi native (`mora build --native` atau `--shared`)",
                name
            ),
        )
        .with_span(call_span));
    }
    let decl = shared.fn_decls.get(name).ok_or_else(|| {
        RuntimeError::new("runtime", format!("fungsi '{}' tidak ditemukan", name))
            .with_span(call_span)
    })?;

    let mut env = Env::new();
    env.impl_target = shared.fn_impl_targets.get(name).cloned();
    if shared.fn_has_sym_dims.get(name).copied().unwrap_or(false) {
        if let Some(s) = shared.fn_sigs.get(name) {
            for ((_, pty), arg_val) in s.params.iter().zip(args.iter()) {
                bind_sig_syms_only(pty, arg_val, &mut env.sig_dims)?;
            }
            for ((_, pty), arg_val) in s.params.iter().zip(args.iter()) {
                bind_sig_binop_dims(pty, arg_val, &mut env.sig_dims)?;
            }
        }
    }
    let can_offload = shared
        .hybrid_worker
        .borrow()
        .as_ref()
        .is_some_and(|w| w.can_offload(name, &args));
    if can_offload {
        let mut guard = shared.hybrid_worker.borrow_mut();
        if let Some(worker) = guard.as_mut() {
            let res = worker.call(name, &args)?;
            return Ok((res, None));
        }
    }
    for (param, arg_val) in decl.params.iter().zip(args) {
        env.define(&param.name, arg_val);
    }

    let ret = match eval_block_sync(shared, &decl.body, &mut env) {
        Ok(Flow::Return(v)) => Ok(v),
        Ok(Flow::Normal) => Ok(Value::Void),
        Ok(Flow::Break | Flow::Continue) => Err(RuntimeError::new(
            "runtime",
            "break/continue keluar dari batas fungsi",
        )),
        Err(err) => {
            if let Some(early) = env.early_return.take() {
                Ok(early)
            } else {
                Err(err)
            }
        }
    }?;
    let final_self = env.get("self").cloned();
    Ok((ret, final_self))
}

pub(super) fn eval_block_sync(
    shared: &Rc<SharedState>,
    block: &Block,
    env: &mut Env,
) -> Result<Flow, RuntimeError> {
    let mut defers: Vec<&Block> = Vec::new();
    let mut outcome: Result<Flow, RuntimeError> = Ok(Flow::Normal);
    for stmt in &block.stmts {
        if let Stmt::Defer { body, .. } = stmt {
            defers.push(body);
            continue;
        }
        match eval_stmt_sync(shared, stmt, env) {
            Ok(Flow::Normal) => {}
            Ok(signal) => {
                outcome = Ok(signal);
                break;
            }
            Err(err) => {
                outcome = Err(err);
                break;
            }
        }
    }
    let skip_defers = matches!(&outcome, Err(e) if e.exit_code.is_some());
    if !skip_defers && !defers.is_empty() {
        for d in defers.into_iter().rev() {
            env.push_scope();
            let dres = eval_block_sync(shared, d, env);
            env.pop_scope();
            match dres {
                Ok(Flow::Normal) => {}
                Ok(_) => {}
                Err(derr) => {
                    if derr.exit_code.is_some() {
                        return Err(derr);
                    }
                    if outcome.is_ok() {
                        outcome = Err(derr);
                    }
                }
            }
        }
    }
    outcome
}

pub(super) fn eval_stmt_sync(
    shared: &Rc<SharedState>,
    stmt: &Stmt,
    env: &mut Env,
) -> Result<Flow, RuntimeError> {
    match stmt {
        Stmt::Let {
            name, ty, value, span, ..
        } => {
            let val = match &value.kind {
                ExprKind::Match { scrutinee, arms } => {
                    match eval_match_outcome_sync(shared, scrutinee, arms, env, value.span)? {
                        MatchOutcome::Value(v) => v,
                        MatchOutcome::Flow(sig) => return Ok(sig),
                    }
                }
                _ => eval_expr_sync(shared, value, env)?,
            };
            if let (Some(ann), Value::Tensor(t)) = (ty, &val) {
                let expected_dims = resolve_ann_dims(ann, env);
                enforce_tensor_dims(t, &expected_dims, &mut env.runtime_dims, &env.sig_dims)
                    .map_err(|e| e.with_span(*span))?;
            }
            let val = if matches!(ty, Some(TypeAnn::F64(_))) {
                match (&value.kind, val) {
                    (ExprKind::FloatLit(v), _) => Value::F64(*v),
                    (ExprKind::Unary { op: UnaryOp::Neg, expr }, _)
                        if matches!(expr.kind, ExprKind::FloatLit(_)) =>
                    {
                        if let ExprKind::FloatLit(v) = expr.kind {
                            Value::F64(-v)
                        } else {
                            unreachable!()
                        }
                    }
                    (_, Value::Float(f, _)) => Value::F64(f as f64),
                    (_, other) => other,
                }
            } else {
                val
            };
            env.define(name, val);
            Ok(Flow::Normal)
        }
        Stmt::Assign { target, value, span } => {
            let new_val = match &value.kind {
                ExprKind::Match { scrutinee, arms } => {
                    match eval_match_outcome_sync(shared, scrutinee, arms, env, value.span)? {
                        MatchOutcome::Value(v) => v,
                        MatchOutcome::Flow(sig) => return Ok(sig),
                    }
                }
                _ => eval_expr_sync(shared, value, env)?,
            };
            assign_to_target_sync(shared, target, new_val, env, *span)?;
            Ok(Flow::Normal)
        }
        Stmt::If {
            cond,
            then_block,
            else_branch,
            span,
        } => {
            let cond_val = eval_expr_sync(shared, cond, env)?;
            let Value::Bool(b) = cond_val else {
                return Err(
                    RuntimeError::new("runtime", "kondisi 'if' bukan boolean").with_span(*span),
                );
            };
            if b {
                env.push_scope();
                let res = eval_block_sync(shared, then_block, env);
                env.pop_scope();
                res
            } else if let Some(eb) = else_branch {
                match eb {
                    ElseBranch::Block(blk) => {
                        env.push_scope();
                        let res = eval_block_sync(shared, blk, env);
                        env.pop_scope();
                        res
                    }
                    ElseBranch::If(nested) => eval_stmt_sync(shared, nested, env),
                }
            } else {
                Ok(Flow::Normal)
            }
        }
        Stmt::ForIn {
            var,
            iter,
            body,
            span,
            ..
        } => {
            let iter_val = eval_expr_sync(shared, iter, env)?;
            let Value::List(items) = iter_val else {
                return Err(RuntimeError::new("runtime", "objek loop bukan list").with_span(*span));
            };
            env.push_scope();
            env.vars.push((var.clone(), Value::Void));
            let var_slot = env.vars.len() - 1;
            let body_mark = env.vars.len();
            let mut result = Ok(Flow::Normal);
            for item in items.iter() {
                env.vars[var_slot].1 = item.clone();
                let flow = eval_block_sync(shared, body, env);
                env.vars.truncate(body_mark);
                match flow {
                    Ok(Flow::Normal | Flow::Continue) => {}
                    Ok(Flow::Break) => break,
                    Ok(Flow::Return(v)) => {
                        result = Ok(Flow::Return(v));
                        break;
                    }
                    Err(e) => {
                        result = Err(e);
                        break;
                    }
                }
            }
            env.pop_scope();
            result
        }
        Stmt::ForRange {
            var,
            start,
            end,
            body,
            span,
            ..
        } => {
            let Value::Int(s) = eval_expr_sync(shared, start, env)? else {
                return Err(RuntimeError::new("runtime", "awal range bukan i64").with_span(*span));
            };
            let Value::Int(e) = eval_expr_sync(shared, end, env)? else {
                return Err(
                    RuntimeError::new("runtime", "akhir range bukan i64").with_span(*span),
                );
            };
            env.push_scope();
            env.vars.push((var.clone(), Value::Int(0)));
            let var_slot = env.vars.len() - 1;
            let body_mark = env.vars.len();
            let mut result = Ok(Flow::Normal);
            for i in s..e {
                env.vars[var_slot].1 = Value::Int(i);
                let flow = eval_block_sync(shared, body, env);
                env.vars.truncate(body_mark);
                match flow {
                    Ok(Flow::Normal | Flow::Continue) => {}
                    Ok(Flow::Break) => break,
                    Ok(Flow::Return(v)) => {
                        result = Ok(Flow::Return(v));
                        break;
                    }
                    Err(err) => {
                        result = Err(err);
                        break;
                    }
                }
            }
            env.pop_scope();
            result
        }
        Stmt::While { cond, body, span } => {
            env.push_scope();
            let body_mark = env.vars.len();
            let mut result = Ok(Flow::Normal);
            loop {
                let keep_going = match eval_expr_sync(shared, cond, env) {
                    Ok(Value::Bool(b)) => b,
                    Ok(_) => {
                        result = Err(
                            RuntimeError::new("runtime", "kondisi 'while' bukan boolean")
                                .with_span(*span),
                        );
                        break;
                    }
                    Err(e) => {
                        result = Err(e);
                        break;
                    }
                };
                if !keep_going {
                    break;
                }
                let flow = eval_block_sync(shared, body, env);
                env.vars.truncate(body_mark);
                match flow {
                    Ok(Flow::Normal | Flow::Continue) => {}
                    Ok(Flow::Break) => break,
                    Ok(Flow::Return(v)) => {
                        result = Ok(Flow::Return(v));
                        break;
                    }
                    Err(e) => {
                        result = Err(e);
                        break;
                    }
                }
            }
            env.pop_scope();
            result
        }
        Stmt::Return(expr_opt, _) => {
            let val = match expr_opt {
                Some(e) => match &e.kind {
                    ExprKind::Match { scrutinee, arms } => {
                        match eval_match_outcome_sync(shared, scrutinee, arms, env, e.span)? {
                            MatchOutcome::Value(v) => v,
                            MatchOutcome::Flow(sig) => return Ok(sig),
                        }
                    }
                    _ => eval_expr_sync(shared, e, env)?,
                },
                None => Value::Void,
            };
            Ok(Flow::Return(val))
        }
        Stmt::Break(_) => Ok(Flow::Break),
        Stmt::Continue(_) => Ok(Flow::Continue),
        Stmt::TryCatch {
            try_block,
            catch_var,
            catch_block,
            ..
        } => {
            env.push_scope();
            let try_res = eval_block_sync(shared, try_block, env);
            env.pop_scope();
            match try_res {
                Ok(flow) => Ok(flow),
                Err(err) => {
                    if err.exit_code.is_some() || env.early_return.is_some() {
                        return Err(err);
                    }
                    env.push_scope();
                    env.define(
                        catch_var,
                        Value::Error {
                            kind: err.kind,
                            message: err.message,
                        },
                    );
                    let catch_res = eval_block_sync(shared, catch_block, env);
                    env.pop_scope();
                    catch_res
                }
            }
        }
        Stmt::Defer { .. } => Ok(Flow::Normal),
        Stmt::ExprStmt(expr, _) => match &expr.kind {
            ExprKind::Match { scrutinee, arms } => {
                match eval_match_outcome_sync(shared, scrutinee, arms, env, expr.span)? {
                    MatchOutcome::Value(_) => Ok(Flow::Normal),
                    MatchOutcome::Flow(sig) => Ok(sig),
                }
            }
            _ => {
                eval_expr_sync(shared, expr, env)?;
                Ok(Flow::Normal)
            }
        },
    }
}

fn assign_to_target_sync(
    shared: &Rc<SharedState>,
    target: &AssignTarget,
    new_val: Value,
    env: &mut Env,
    span: Span,
) -> Result<(), RuntimeError> {
    match target {
        AssignTarget::Var { name, .. } => {
            let slot = env.get_mut(name).ok_or_else(|| {
                RuntimeError::new("runtime", format!("variabel '{}' tidak ditemukan", name))
                    .with_span(span)
            })?;
            *slot = new_val;
            Ok(())
        }
        AssignTarget::Index { object, index, .. } => {
            let idx_val = eval_expr_sync(shared, index, env)?;
            let mut steps = Vec::new();
            let root_name = collect_lvalue_path_sync(shared, object, env, &mut steps)?;
            let root_slot = env.get_mut(&root_name).ok_or_else(|| {
                RuntimeError::new("runtime", format!("variabel '{}' tidak ditemukan", root_name))
                    .with_span(span)
            })?;
            let container = navigate_mut(root_slot, &steps, span)?;
            assign_index_value(container, idx_val, new_val, span)
        }
        AssignTarget::Field { object, field, .. } => {
            let mut steps = Vec::new();
            let root_name = collect_lvalue_path_sync(shared, object, env, &mut steps)?;
            let root_slot = env.get_mut(&root_name).ok_or_else(|| {
                RuntimeError::new("runtime", format!("variabel '{}' tidak ditemukan", root_name))
                    .with_span(span)
            })?;
            let container = navigate_mut(root_slot, &steps, span)?;
            assign_field_value(container, field, new_val, span)
        }
    }
}

fn collect_lvalue_path_sync(
    shared: &Rc<SharedState>,
    expr: &Expr,
    env: &mut Env,
    steps: &mut Vec<LValueStep>,
) -> Result<String, RuntimeError> {
    match &expr.kind {
        ExprKind::Ident(name) => Ok(name.clone()),
        ExprKind::Index { object, index } => {
            let root = collect_lvalue_path_sync(shared, object, env, steps)?;
            let idx_val = eval_expr_sync(shared, index, env)?;
            steps.push(LValueStep::Index(idx_val));
            Ok(root)
        }
        ExprKind::Field { object, field, .. } => {
            let root = collect_lvalue_path_sync(shared, object, env, steps)?;
            steps.push(LValueStep::Field(field.clone()));
            Ok(root)
        }
        _ => Err(
            RuntimeError::new("runtime", "target mutasi harus berupa variabel").with_span(expr.span),
        ),
    }
}

pub(super) fn eval_expr_sync(
    shared: &Rc<SharedState>,
    expr: &Expr,
    env: &mut Env,
) -> Result<Value, RuntimeError> {
    match &expr.kind {
        ExprKind::IntLit(v) => Ok(Value::Int(*v)),
        ExprKind::FloatLit(v) => Ok(Value::Float(*v as f32, None)),
        ExprKind::BoolLit(v) => Ok(Value::Bool(*v)),
        ExprKind::StrLit(s) => Ok(Value::Str(Rc::new(s.clone()))),
        ExprKind::Ident(name) => {
            if let Some(v) = env.get(name) {
                Ok(v.clone())
            } else if name == "None" {
                Ok(Value::Option(None))
            } else if shared.fn_decls.contains_key(name) {
                Ok(Value::FnRef(name.clone()))
            } else {
                Err(
                    RuntimeError::new("runtime", format!("variabel '{}' tidak ditemukan", name))
                        .with_span(expr.span),
                )
            }
        }
        ExprKind::ListLit(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(eval_expr_sync(shared, item, env)?);
            }
            Ok(Value::List(Rc::new(out)))
        }
        ExprKind::MapLit(entries) => {
            let mut out = BTreeMap::new();
            for (kexpr, vexpr) in entries {
                let kval = eval_expr_sync(shared, kexpr, env)?;
                let key = value_to_map_key(kval, kexpr.span)?;
                let vval = eval_expr_sync(shared, vexpr, env)?;
                out.insert(key, vval);
            }
            Ok(Value::Map(Rc::new(out)))
        }
        ExprKind::StructLit { name, fields, .. } => {
            let target_name = if name == "Self" {
                env.impl_target.clone().ok_or_else(|| {
                    RuntimeError::new("runtime", "'Self' hanya valid di dalam blok 'impl'")
                        .with_span(expr.span)
                })?
            } else {
                name.clone()
            };
            let mut map = BTreeMap::new();
            for (fname, _, fexpr) in fields {
                let fval = eval_expr_sync(shared, fexpr, env)?;
                map.insert(fname.clone(), fval);
            }
            Ok(Value::Schema {
                name: target_name,
                fields: Rc::new(map),
            })
        }
        ExprKind::TypeArg(_) => Err(RuntimeError::new(
            "runtime",
            "type arg tidak dapat dievaluasi langsung",
        )
        .with_span(expr.span)),
        ExprKind::Unary { op, expr: inner } => {
            let val = eval_expr_sync(shared, inner, env)?;
            eval_unary(shared, *op, val, expr.span)
        }
        ExprKind::Binary { op, left, right } => {
            if *op == BinaryOp::And {
                let lv = eval_expr_sync(shared, left, env)?;
                let Value::Bool(lb) = lv else {
                    return Err(RuntimeError::new("runtime", "operand && bukan bool"));
                };
                if !lb {
                    return Ok(Value::Bool(false));
                }
                return eval_expr_sync(shared, right, env);
            }
            if *op == BinaryOp::Or {
                let lv = eval_expr_sync(shared, left, env)?;
                let Value::Bool(lb) = lv else {
                    return Err(RuntimeError::new("runtime", "operand || bukan bool"));
                };
                if lb {
                    return Ok(Value::Bool(true));
                }
                return eval_expr_sync(shared, right, env);
            }
            let lv = eval_expr_sync(shared, left, env)?;
            let rv = eval_expr_sync(shared, right, env)?;
            eval_binary(shared, *op, lv, rv).map_err(|e| e.with_span(expr.span))
        }
        ExprKind::Field { object, field, .. } => {
            let obj = eval_expr_sync(shared, object, env)?;
            eval_field_access(obj, field, expr.span)
        }
        ExprKind::Index { object, index } => {
            let obj = eval_expr_sync(shared, object, env)?;
            let idx_val = eval_expr_sync(shared, index, env)?;
            eval_index_access(obj, idx_val, expr.span)
        }
        ExprKind::EnumCtor {
            enum_name,
            variant,
            args,
            ..
        } => {
            let target_name = if enum_name == "Self" {
                env.impl_target.clone().ok_or_else(|| {
                    RuntimeError::new("runtime", "'Self' hanya valid di dalam blok 'impl'")
                        .with_span(expr.span)
                })?
            } else {
                enum_name.clone()
            };
            let mut vals = Vec::with_capacity(args.len());
            for arg in args {
                vals.push(eval_expr_sync(shared, arg, env)?);
            }
            let method_key = impl_method_key(&target_name, variant);
            if shared.fn_decls.contains_key(&method_key) {
                return call_user_fn_sync(shared, &method_key, vals, expr.span);
            }
            finish_enum_ctor(target_name, variant, vals, expr.span)
        }
        ExprKind::Match { scrutinee, arms } => {
            match eval_match_outcome_sync(shared, scrutinee, arms, env, expr.span)? {
                MatchOutcome::Value(v) => Ok(v),
                MatchOutcome::Flow(_) => Err(RuntimeError::new(
                    "runtime",
                    "return/break/continue keluar dari ekspresi 'match' bersarang",
                )
                .with_span(expr.span)),
            }
        }
        ExprKind::TryOp(inner) => {
            let val = eval_expr_sync(shared, inner, env)?;
            apply_try_op(val, env, expr.span)
        }
        ExprKind::Call { callee, args, .. } => eval_call_sync(shared, callee, args, env, expr.span),
        ExprKind::Lambda { params, body, .. } => Ok(Value::Closure {
            params: params.iter().map(|p| p.name.clone()).collect(),
            body: body.clone(),
            env: Rc::new(env.vars.clone()),
        }),
        ExprKind::Spawn(_) | ExprKind::Select { .. } => unreachable!("async expr in sync_eval"),
    }
}

fn eval_call_sync(
    shared: &Rc<SharedState>,
    callee: &Expr,
    args: &[Expr],
    env: &mut Env,
    span: Span,
) -> Result<Value, RuntimeError> {
    if let ExprKind::Field { object, field, .. } = &callee.kind {
        if let ExprKind::Ident(ns) = &object.kind {
            if env.get(ns).is_none() && is_sync_namespace_call(ns, field) {
                let mut evaluated = Vec::with_capacity(args.len());
                let mut type_arg = None;
                for (i, a) in args.iter().enumerate() {
                    let is_type_arg = (i == 1
                        && ((ns == "llm" && field == "ask")
                            || (ns == "json" && (field == "parse" || field == "try_parse"))
                            || (ns == "toml" && field == "parse")
                            || (ns == "yaml" && field == "parse")
                            || (ns == "http" && field == "get_json")))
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
                    evaluated.push(eval_expr_sync(shared, a, env)?);
                }
                if let Some(res) = call_namespace_sync(
                    shared,
                    ns,
                    field,
                    &evaluated,
                    type_arg.as_ref(),
                    &mut env.runtime_dims,
                    &env.sig_dims,
                    span,
                ) {
                    return res;
                }
            }
        }

        let mut lvalue_cached: Option<(String, Vec<LValueStep>)> = None;
        let obj_val = if expr_is_lvalue(object)
            && (field == "push"
                || field == "remove"
                || field == "append"
                || field == "clear"
                || shared
                    .method_receivers
                    .iter()
                    .any(|(k, rk)| *rk == SelfKind::MutValue && k.ends_with(&format!("::{}", field))))
        {
            let mut steps = Vec::new();
            let root_name = collect_lvalue_path_sync(shared, object, env, &mut steps)?;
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
            eval_expr_sync(shared, object, env)?
        };

        if let Value::Schema { name: ref tname, .. } | Value::Enum { enum_name: ref tname, .. } =
            obj_val
        {
            let method_key = impl_method_key(tname, field);
            if shared.fn_decls.contains_key(&method_key) {
                let mut arg_vals = Vec::with_capacity(args.len() + 1);
                arg_vals.push(obj_val);
                for arg in args {
                    arg_vals.push(eval_expr_sync(shared, arg, env)?);
                }
                let (res, updated_self) =
                    call_user_fn_inner_sync(shared, &method_key, arg_vals, span)?;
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

        if let Some(res) = eval_zero_arg_value_method(obj_val.clone(), field, span) {
            return res;
        }
        return match field.as_str() {
            "push" => {
                let item_val = eval_expr_sync(shared, &args[0], env)?;
                let (root_name, steps) = if let Some(cached) = lvalue_cached.take() {
                    cached
                } else {
                    let mut steps = Vec::new();
                    let root_name = collect_lvalue_path_sync(shared, object, env, &mut steps)?;
                    (root_name, steps)
                };
                apply_push_method(env, &root_name, &steps, item_val, span)
            }
            "get" => {
                if args.len() == 1 {
                    let idx_val = eval_expr_sync(shared, &args[0], env)?;
                    eval_bytes_get_method(obj_val, idx_val, span)
                } else {
                    let key_val = eval_expr_sync(shared, &args[0], env)?;
                    let default_val = eval_expr_sync(shared, &args[1], env)?;
                    eval_get_method(obj_val, key_val, default_val, span)
                }
            }
            "slice" => {
                let s = eval_expr_sync(shared, &args[0], env)?;
                let e = eval_expr_sync(shared, &args[1], env)?;
                eval_bytes_slice_method(obj_val, s, e, span)
            }
            "concat" => {
                let other = eval_expr_sync(shared, &args[0], env)?;
                eval_bytes_concat_method(obj_val, other, span)
            }
            "append" => {
                let other = eval_expr_sync(shared, &args[0], env)?;
                let (root_name, steps) = if let Some(cached) = lvalue_cached.take() {
                    cached
                } else {
                    let mut steps = Vec::new();
                    let root_name = collect_lvalue_path_sync(shared, object, env, &mut steps)?;
                    (root_name, steps)
                };
                apply_bytes_append_method(env, &root_name, &steps, other, span)
            }
            "clear" => {
                let (root_name, steps) = if let Some(cached) = lvalue_cached.take() {
                    cached
                } else {
                    let mut steps = Vec::new();
                    let root_name = collect_lvalue_path_sync(shared, object, env, &mut steps)?;
                    (root_name, steps)
                };
                apply_bytes_clear_method(env, &root_name, &steps, span)
            }
            "has" => {
                let key_val = eval_expr_sync(shared, &args[0], env)?;
                eval_has_method(obj_val, key_val, span)
            }
            "remove" => {
                let key_val = eval_expr_sync(shared, &args[0], env)?;
                let (root_name, steps) = if let Some(cached) = lvalue_cached.take() {
                    cached
                } else {
                    let mut steps = Vec::new();
                    let root_name = collect_lvalue_path_sync(shared, object, env, &mut steps)?;
                    (root_name, steps)
                };
                apply_remove_method(env, &root_name, &steps, key_val, span)
            }
            "header" => {
                let hname = eval_expr_sync(shared, &args[0], env)?;
                eval_header_method(obj_val, hname, span)
            }
            "header_all" => {
                let hname = eval_expr_sync(shared, &args[0], env)?;
                eval_header_all_method(obj_val, hname, span)
            }
            "unwrap_or" => {
                let default_val = eval_expr_sync(shared, &args[0], env)?;
                eval_unwrap_or_method(obj_val, default_val, span)
            }
            "try_send" => {
                let val = eval_expr_sync(shared, &args[0], env)?;
                eval_try_send_method(obj_val, val, span)
            }
            _ => Err(
                RuntimeError::new("runtime", format!("method '.{}' tidak dikenal", field))
                    .with_span(span),
            ),
        };
    }

    if let ExprKind::Ident(fn_name) = &callee.kind {
        if let Some(callable) = env.get(fn_name).cloned() {
            let mut arg_vals = Vec::with_capacity(args.len());
            for arg in args {
                arg_vals.push(eval_expr_sync(shared, arg, env)?);
            }
            return call_value_sync(shared, callable, arg_vals, span);
        }
    }

    let ExprKind::Ident(fn_name) = &callee.kind else {
        let callable = eval_expr_sync(shared, callee, env)?;
        let mut arg_vals = Vec::with_capacity(args.len());
        for arg in args {
            arg_vals.push(eval_expr_sync(shared, arg, env)?);
        }
        return call_value_sync(shared, callable, arg_vals, span);
    };

    let mut arg_vals = Vec::with_capacity(args.len());
    for arg in args {
        arg_vals.push(eval_expr_sync(shared, arg, env)?);
    }

    if is_sync_builtin(fn_name) {
        return eval_builtin_sync(shared, fn_name, arg_vals, span);
    }
    call_user_fn_sync(shared, fn_name, arg_vals, span)
}

pub(super) fn call_value_sync(
    shared: &Rc<SharedState>,
    callable: Value,
    args: Vec<Value>,
    span: Span,
) -> Result<Value, RuntimeError> {
    match callable {
        Value::FnRef(name) => call_user_fn_sync(shared, &name, args, span),
        Value::Closure { params, body, env: captured } => {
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
                LambdaBody::Expr(e) => eval_expr_sync(shared, e, &mut cenv),
                LambdaBody::Block(blk) => match eval_block_sync(shared, blk, &mut cenv)? {
                    Flow::Return(v) => Ok(v),
                    Flow::Normal => Ok(Value::Void),
                    Flow::Break | Flow::Continue => Err(RuntimeError::new(
                        "runtime",
                        "break/continue tidak valid di luar loop",
                    )
                    .with_span(span)),
                },
            }
        }
        _ => Err(RuntimeError::new("runtime", "nilai bukan fungsi/closure").with_span(span)),
    }
}

fn eval_match_outcome_sync(
    shared: &Rc<SharedState>,
    scrutinee: &Expr,
    arms: &[MatchArm],
    env: &mut Env,
    span: Span,
) -> Result<MatchOutcome, RuntimeError> {
    let scrut_val = eval_expr_sync(shared, scrutinee, env)?;
    for arm in arms {
        if let Some(bound) = match_pattern(&arm.pattern, &scrut_val, env.impl_target.as_deref()) {
            env.push_scope();
            for (bname, bval) in bound {
                env.define(&bname, bval);
            }
            let res = match &arm.body {
                MatchArmBody::Block(blk) => match eval_block_sync(shared, blk, env) {
                    Ok(Flow::Normal) => Ok(MatchOutcome::Value(Value::Void)),
                    Ok(sig) => Ok(MatchOutcome::Flow(sig)),
                    Err(e) => Err(e),
                },
                MatchArmBody::Expr(e) => match &e.kind {
                    ExprKind::Match {
                        scrutinee: inner_s,
                        arms: inner_arms,
                    } => eval_match_outcome_sync(shared, inner_s, inner_arms, env, e.span),
                    _ => eval_expr_sync(shared, e, env).map(MatchOutcome::Value),
                },
            };
            env.pop_scope();
            return res;
        }
    }
    Err(RuntimeError::new(
        "runtime",
        format!("tidak ada cabang match yang cocok untuk nilai {}", scrut_val),
    )
    .with_span(span))
}
