// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::BTreeMap;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::ast::*;
use crate::autograd::TapeOp;
use crate::diagnostic::RuntimeError;
use crate::runtime::enforce_tensor_dims;
use crate::span::Span;
use crate::tensor::{ElementwiseOp, MatmulOut};
use crate::types::Dim;
use crate::value::{
    ChanHandle, ChildProcHandle, MapKey, TcpListenerHandle, TcpStreamHandle, UnixListenerHandle,
    UnixStreamHandle, Value, WsConnHandle, WsListenerHandle,
};

use super::calls::{
    chan_recv_wait, eval_call, eval_spawn_call, tcp_accept_wait, tcp_read_line_wait,
    unix_accept_wait, unix_read_line_wait, ws_accept_wait, ws_recv_wait,
};
use super::{call_user_fn, BoxFut, Env, Flow, SharedState};

pub(super) fn eval_block<'a>(
    shared: Rc<SharedState>,
    block: &'a Block,
    env: &'a mut Env,
) -> BoxFut<'a, Result<Flow, RuntimeError>> {
    Box::pin(async move {
        let mut defers: Vec<&'a Block> = Vec::new();
        let mut outcome: Result<Flow, RuntimeError> = Ok(Flow::Normal);
        for stmt in &block.stmts {
            if let Stmt::Defer { body, .. } = stmt {
                defers.push(body);
                continue;
            }
            let flow = if super::sync_eval::stmt_is_sync(stmt, &shared) {
                super::sync_eval::eval_stmt_sync(&shared, stmt, env)
            } else {
                eval_stmt(shared.clone(), stmt, env).await
            };
            match flow {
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
                let dres = eval_block(shared.clone(), d, env).await;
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
    })
}

fn eval_stmt<'a>(
    shared: Rc<SharedState>,
    stmt: &'a Stmt,
    env: &'a mut Env,
) -> BoxFut<'a, Result<Flow, RuntimeError>> {
    Box::pin(async move {
        match stmt {
            Stmt::Let {
                name, ty, value, span, ..
            } => {
                let val = match &value.kind {
                    ExprKind::Match { scrutinee, arms } => {
                        match eval_match_outcome(shared.clone(), scrutinee, arms, env, value.span)
                            .await?
                        {
                            MatchOutcome::Value(v) => v,
                            MatchOutcome::Flow(sig) => return Ok(sig),
                        }
                    }
                    ExprKind::Select { arms } => {
                        match eval_select_outcome(shared.clone(), arms, env, value.span).await? {
                            MatchOutcome::Value(v) => v,
                            MatchOutcome::Flow(sig) => return Ok(sig),
                        }
                    }
                    _ => {
                        if super::sync_eval::expr_is_sync(value, &shared) {
                            super::sync_eval::eval_expr_sync(&shared, value, env)?
                        } else {
                            eval_expr(shared.clone(), value, env).await?
                        }
                    }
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
                        match eval_match_outcome(shared.clone(), scrutinee, arms, env, value.span)
                            .await?
                        {
                            MatchOutcome::Value(v) => v,
                            MatchOutcome::Flow(sig) => return Ok(sig),
                        }
                    }
                    ExprKind::Select { arms } => {
                        match eval_select_outcome(shared.clone(), arms, env, value.span).await? {
                            MatchOutcome::Value(v) => v,
                            MatchOutcome::Flow(sig) => return Ok(sig),
                        }
                    }
                    _ => {
                        if super::sync_eval::expr_is_sync(value, &shared) {
                            super::sync_eval::eval_expr_sync(&shared, value, env)?
                        } else {
                            eval_expr(shared.clone(), value, env).await?
                        }
                    }
                };
                assign_to_target(shared, target, new_val, env, *span).await?;
                Ok(Flow::Normal)
            }
            Stmt::If {
                cond,
                then_block,
                else_branch,
                span,
            } => {
                let cond_val = if super::sync_eval::expr_is_sync(cond, &shared) {
                    super::sync_eval::eval_expr_sync(&shared, cond, env)?
                } else {
                    eval_expr(shared.clone(), cond, env).await?
                };
                let Value::Bool(b) = cond_val else {
                    return Err(RuntimeError::new(
                        "runtime",
                        "kondisi 'if' bukan boolean",
                    )
                    .with_span(*span));
                };
                if b {
                    env.push_scope();
                    let res = eval_block(shared, then_block, env).await;
                    env.pop_scope();
                    res
                } else if let Some(eb) = else_branch {
                    match eb {
                        ElseBranch::Block(blk) => {
                            env.push_scope();
                            let res = eval_block(shared, blk, env).await;
                            env.pop_scope();
                            res
                        }
                        ElseBranch::If(nested) => eval_stmt(shared, nested, env).await,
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
                let iter_val = eval_expr(shared.clone(), iter, env).await?;
                let Value::List(items) = iter_val else {
                    return Err(RuntimeError::new("runtime", "objek loop bukan list").with_span(*span));
                };
                for item in items.iter() {
                    env.push_scope();
                    env.define(var, item.clone());
                    let flow = eval_block(shared.clone(), body, env).await;
                    env.pop_scope();
                    match flow? {
                        Flow::Normal | Flow::Continue => {}
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                    }
                }
                Ok(Flow::Normal)
            }
            Stmt::ForRange {
                var,
                start,
                end,
                body,
                span,
                ..
            } => {
                let Value::Int(s) = eval_expr(shared.clone(), start, env).await? else {
                    return Err(RuntimeError::new("runtime", "awal range bukan i64").with_span(*span));
                };
                let Value::Int(e) = eval_expr(shared.clone(), end, env).await? else {
                    return Err(RuntimeError::new("runtime", "akhir range bukan i64").with_span(*span));
                };
                for i in s..e {
                    env.push_scope();
                    env.define(var, Value::Int(i));
                    let flow = eval_block(shared.clone(), body, env).await;
                    env.pop_scope();
                    match flow? {
                        Flow::Normal | Flow::Continue => {}
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                    }
                }
                Ok(Flow::Normal)
            }
            Stmt::While { cond, body, span } => {
                loop {
                    let cond_raw = if super::sync_eval::expr_is_sync(cond, &shared) {
                        super::sync_eval::eval_expr_sync(&shared, cond, env)?
                    } else {
                        eval_expr(shared.clone(), cond, env).await?
                    };
                    let Value::Bool(keep_going) = cond_raw
                    else {
                        return Err(
                            RuntimeError::new("runtime", "kondisi 'while' bukan boolean")
                                .with_span(*span),
                        );
                    };
                    if !keep_going {
                        break;
                    }
                    env.push_scope();
                    let flow = eval_block(shared.clone(), body, env).await;
                    env.pop_scope();
                    match flow? {
                        Flow::Normal | Flow::Continue => {}
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                    }
                }
                Ok(Flow::Normal)
            }
            Stmt::Return(expr_opt, _) => {
                let val = match expr_opt {
                    Some(e) => match &e.kind {
                        ExprKind::Match { scrutinee, arms } => {
                            match eval_match_outcome(shared, scrutinee, arms, env, e.span).await? {
                                MatchOutcome::Value(v) => v,
                                MatchOutcome::Flow(sig) => return Ok(sig),
                            }
                        }
                        ExprKind::Select { arms } => {
                            match eval_select_outcome(shared, arms, env, e.span).await? {
                                MatchOutcome::Value(v) => v,
                                MatchOutcome::Flow(sig) => return Ok(sig),
                            }
                        }
                        _ => {
                            if super::sync_eval::expr_is_sync(e, &shared) {
                                super::sync_eval::eval_expr_sync(&shared, e, env)?
                            } else {
                                eval_expr(shared, e, env).await?
                            }
                        }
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
                let try_res = eval_block(shared.clone(), try_block, env).await;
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
                        let catch_res = eval_block(shared, catch_block, env).await;
                        env.pop_scope();
                        catch_res
                    }
                }
            }
            Stmt::Defer { .. } => Ok(Flow::Normal),
            Stmt::ExprStmt(expr, _) => match &expr.kind {
                ExprKind::Match { scrutinee, arms } => {
                    match eval_match_outcome(shared, scrutinee, arms, env, expr.span).await? {
                        MatchOutcome::Value(_) => Ok(Flow::Normal),
                        MatchOutcome::Flow(sig) => Ok(sig),
                    }
                }
                ExprKind::Select { arms } => {
                    match eval_select_outcome(shared, arms, env, expr.span).await? {
                        MatchOutcome::Value(_) => Ok(Flow::Normal),
                        MatchOutcome::Flow(sig) => Ok(sig),
                    }
                }
                _ => {
                    if super::sync_eval::expr_is_sync(expr, &shared) {
                        super::sync_eval::eval_expr_sync(&shared, expr, env)?;
                    } else {
                        eval_expr(shared, expr, env).await?;
                    }
                    Ok(Flow::Normal)
                }
            },
        }
    })
}

fn dim_ann_to_dim(ann: &DimAnn) -> Dim {
    match ann {
        DimAnn::Lit(n, _) => Dim::Lit(*n),
        DimAnn::Sym(s, _) => Dim::Sym(s.clone()),
        DimAnn::Runtime(s, _) => Dim::Runtime(s.clone()),
        DimAnn::BinOp { op, lhs, rhs, .. } => {
            Dim::bin_op(*op, dim_ann_to_dim(lhs), dim_ann_to_dim(rhs))
        }
    }
}

pub(super) fn resolve_ann_dims(ann: &TypeAnn, _env: &Env) -> Vec<Dim> {
    match ann {
        TypeAnn::Tensor(dims, _) => dims.iter().map(dim_ann_to_dim).collect(),
        _ => Vec::new(),
    }
}

pub(super) fn value_to_map_key(val: Value, span: Span) -> Result<MapKey, RuntimeError> {
    match val {
        Value::Str(s) => Ok(MapKey::Str((*s).clone())),
        Value::Int(n) => Ok(MapKey::Int(n)),
        Value::Bool(b) => Ok(MapKey::Bool(b)),
        _ => Err(
            RuntimeError::new("runtime", "kunci map harus bertipe str, i64, atau bool")
                .with_span(span),
        ),
    }
}

pub(super) fn map_key_to_value(key: &MapKey) -> Value {
    match key {
        MapKey::Str(s) => Value::Str(Rc::new(s.clone())),
        MapKey::Int(n) => Value::Int(*n),
        MapKey::Bool(b) => Value::Bool(*b),
    }
}

pub(super) fn assign_index_value(
    container: &mut Value,
    idx_val: Value,
    new_val: Value,
    span: Span,
) -> Result<(), RuntimeError> {
    match container {
        Value::List(list_rc) => {
            let Value::Int(idx) = idx_val else {
                return Err(
                    RuntimeError::new("runtime", "indeks list bukan integer").with_span(span),
                );
            };
            let list = Rc::make_mut(list_rc);
            if idx < 0 || (idx as usize) >= list.len() {
                return Err(RuntimeError::new(
                    "runtime",
                    format!(
                        "indeks list {} di luar batas untuk panjang {}",
                        idx,
                        list.len()
                    ),
                )
                .with_span(span));
            }
            list[idx as usize] = new_val;
            Ok(())
        }
        Value::Bytes(bytes_rc) => {
            let Value::Int(idx) = idx_val else {
                return Err(RuntimeError::new("runtime", "indeks Bytes bukan integer").with_span(span));
            };
            let Value::Int(bval) = new_val else {
                return Err(RuntimeError::new("runtime", "nilai byte harus integer").with_span(span));
            };
            if !(0..=255).contains(&bval) {
                return Err(RuntimeError::new(
                    "runtime",
                    format!("nilai byte {} di luar rentang 0..=255", bval),
                )
                .with_span(span));
            }
            let buf = Rc::make_mut(bytes_rc);
            if idx < 0 || (idx as usize) >= buf.len() {
                return Err(RuntimeError::new(
                    "runtime",
                    format!("indeks Bytes {} di luar batas untuk panjang {}", idx, buf.len()),
                )
                .with_span(span));
            }
            buf[idx as usize] = bval as u8;
            Ok(())
        }
        Value::Map(map_rc) => {
            let key = value_to_map_key(idx_val, span)?;
            Rc::make_mut(map_rc).insert(key, new_val);
            Ok(())
        }
        _ => Err(
            RuntimeError::new("runtime", "target assignment bukan list atau map").with_span(span),
        ),
    }
}

pub(super) fn assign_field_value(
    container: &mut Value,
    field: &str,
    new_val: Value,
    span: Span,
) -> Result<(), RuntimeError> {
    let Value::Schema { name, fields } = container else {
        return Err(
            RuntimeError::new("runtime", "target assignment bukan schema").with_span(span),
        );
    };
    let map = Rc::make_mut(fields);
    if !map.contains_key(field) {
        return Err(RuntimeError::new(
            "runtime",
            format!("schema '{}' tidak memiliki field '{}'", name, field),
        )
        .with_span(span));
    }
    map.insert(field.to_string(), new_val);
    Ok(())
}

async fn assign_to_target(
    shared: Rc<SharedState>,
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
            let idx_val = eval_expr(shared.clone(), index, env).await?;
            let mut steps = Vec::new();
            let root_name = collect_lvalue_path(shared, object, env, &mut steps).await?;
            let root_slot = env.get_mut(&root_name).ok_or_else(|| {
                RuntimeError::new("runtime", format!("variabel '{}' tidak ditemukan", root_name))
                    .with_span(span)
            })?;
            let container = navigate_mut(root_slot, &steps, span)?;
            assign_index_value(container, idx_val, new_val, span)
        }
        AssignTarget::Field {
            object,
            field,
            ..
        } => {
            let mut steps = Vec::new();
            let root_name = collect_lvalue_path(shared, object, env, &mut steps).await?;
            let root_slot = env.get_mut(&root_name).ok_or_else(|| {
                RuntimeError::new("runtime", format!("variabel '{}' tidak ditemukan", root_name))
                    .with_span(span)
            })?;
            let container = navigate_mut(root_slot, &steps, span)?;
            assign_field_value(container, field, new_val, span)
        }
    }
}

pub(super) enum LValueStep {
    Index(Value),
    Field(String),
}

pub(super) fn collect_lvalue_path<'a>(
    shared: Rc<SharedState>,
    expr: &'a Expr,
    env: &'a mut Env,
    steps: &'a mut Vec<LValueStep>,
) -> BoxFut<'a, Result<String, RuntimeError>> {
    Box::pin(async move {
        match &expr.kind {
            ExprKind::Ident(name) => Ok(name.clone()),
            ExprKind::Index { object, index } => {
                let root = collect_lvalue_path(shared.clone(), object, env, steps).await?;
                let idx_val = eval_expr(shared, index, env).await?;
                steps.push(LValueStep::Index(idx_val));
                Ok(root)
            }
            ExprKind::Field { object, field, .. } => {
                let root = collect_lvalue_path(shared, object, env, steps).await?;
                steps.push(LValueStep::Field(field.clone()));
                Ok(root)
            }
            _ => Err(
                RuntimeError::new("runtime", "target mutasi harus berupa variabel")
                    .with_span(expr.span),
            ),
        }
    })
}

pub(super) fn navigate_mut<'a>(
    mut cur: &'a mut Value,
    steps: &[LValueStep],
    span: Span,
) -> Result<&'a mut Value, RuntimeError> {
    for step in steps {
        match step {
            LValueStep::Index(idx_val) => match cur {
                Value::List(list_rc) => {
                    let Value::Int(idx) = idx_val else {
                        return Err(
                            RuntimeError::new("runtime", "indeks list bukan integer").with_span(span),
                        );
                    };
                    let list = Rc::make_mut(list_rc);
                    if *idx < 0 || (*idx as usize) >= list.len() {
                        return Err(RuntimeError::new(
                            "runtime",
                            format!(
                                "indeks list {} di luar batas untuk panjang {}",
                                idx,
                                list.len()
                            ),
                        )
                        .with_span(span));
                    }
                    cur = &mut list[*idx as usize];
                }
                Value::Map(map_rc) => {
                    let key = value_to_map_key(idx_val.clone(), span)?;
                    let display_key = key.to_string();
                    let map = Rc::make_mut(map_rc);
                    cur = map.get_mut(&key).ok_or_else(|| {
                        RuntimeError::new(
                            "runtime",
                            format!("kunci '{}' tidak ditemukan pada map saat mutasi", display_key),
                        )
                        .with_span(span)
                    })?;
                }
                _ => {
                    return Err(
                        RuntimeError::new("runtime", "objek bukan list atau map saat mutasi")
                            .with_span(span),
                    );
                }
            },
            LValueStep::Field(fname) => {
                let Value::Schema { name, fields } = cur else {
                    return Err(
                        RuntimeError::new("runtime", "objek bukan schema saat mutasi")
                            .with_span(span),
                    );
                };
                let sname = name.clone();
                let map = Rc::make_mut(fields);
                cur = map.get_mut(fname).ok_or_else(|| {
                    RuntimeError::new(
                        "runtime",
                        format!("schema '{}' tidak memiliki field '{}'", sname, fname),
                    )
                    .with_span(span)
                })?;
            }
        }
    }
    Ok(cur)
}

pub(super) fn eval_expr<'a>(
    shared: Rc<SharedState>,
    expr: &'a Expr,
    env: &'a mut Env,
) -> BoxFut<'a, Result<Value, RuntimeError>> {
    Box::pin(async move {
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
                    out.push(eval_expr(shared.clone(), item, env).await?);
                }
                Ok(Value::List(Rc::new(out)))
            }
            ExprKind::MapLit(entries) => {
                let mut out = BTreeMap::new();
                for (kexpr, vexpr) in entries {
                    let kval = eval_expr(shared.clone(), kexpr, env).await?;
                    let key = value_to_map_key(kval, kexpr.span)?;
                    let vval = eval_expr(shared.clone(), vexpr, env).await?;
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
                    let fval = eval_expr(shared.clone(), fexpr, env).await?;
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
                let val = eval_expr(shared.clone(), inner, env).await?;
                eval_unary(&shared, *op, val, expr.span)
            }
            ExprKind::Binary { op, left, right } => {
                if *op == BinaryOp::And {
                    let lv = eval_expr(shared.clone(), left, env).await?;
                    let Value::Bool(lb) = lv else {
                        return Err(RuntimeError::new("runtime", "operand && bukan bool"));
                    };
                    if !lb {
                        return Ok(Value::Bool(false));
                    }
                    return eval_expr(shared, right, env).await;
                }
                if *op == BinaryOp::Or {
                    let lv = eval_expr(shared.clone(), left, env).await?;
                    let Value::Bool(lb) = lv else {
                        return Err(RuntimeError::new("runtime", "operand || bukan bool"));
                    };
                    if lb {
                        return Ok(Value::Bool(true));
                    }
                    return eval_expr(shared, right, env).await;
                }

                let lv = eval_expr(shared.clone(), left, env).await?;
                let rv = eval_expr(shared.clone(), right, env).await?;
                eval_binary(&shared, *op, lv, rv).map_err(|e| e.with_span(expr.span))
            }
            ExprKind::Field { object, field, .. } => {
                let obj = eval_expr(shared, object, env).await?;
                eval_field_access(obj, field, expr.span)
            }
            ExprKind::Index { object, index } => {
                let obj = eval_expr(shared.clone(), object, env).await?;
                let idx_val = eval_expr(shared, index, env).await?;
                eval_index_access(obj, idx_val, expr.span)
            }
            ExprKind::Spawn(inner) => match &inner.kind {
                ExprKind::Call { callee, args, .. } => {
                    eval_spawn_call(shared, callee, args, env, inner.span).await
                }
                ExprKind::EnumCtor { .. } => {
                    super::calls::eval_spawn_expr(shared, inner, env, inner.span).await
                }
                _ => Err(RuntimeError::new("runtime", "spawn membutuhkan call").with_span(expr.span)),
            },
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
                    vals.push(eval_expr(shared.clone(), arg, env).await?);
                }
                let method_key = impl_method_key(&target_name, variant);
                if shared.fn_decls.contains_key(&method_key) {
                    return call_user_fn(shared, &method_key, vals, expr.span).await;
                }
                finish_enum_ctor(target_name, variant, vals, expr.span)
            }
            ExprKind::Match { scrutinee, arms } => {
                match eval_match_outcome(shared, scrutinee, arms, env, expr.span).await? {
                    MatchOutcome::Value(v) => Ok(v),
                    MatchOutcome::Flow(_) => Err(RuntimeError::new(
                        "runtime",
                        "return/break/continue keluar dari ekspresi 'match' bersarang",
                    )
                    .with_span(expr.span)),
                }
            }
            ExprKind::Select { arms } => {
                match eval_select_outcome(shared, arms, env, expr.span).await? {
                    MatchOutcome::Value(v) => Ok(v),
                    MatchOutcome::Flow(_) => Err(RuntimeError::new(
                        "runtime",
                        "return/break/continue keluar dari ekspresi 'select' bersarang",
                    )
                    .with_span(expr.span)),
                }
            }
            ExprKind::TryOp(inner) => {
                let val = eval_expr(shared, inner, env).await?;
                apply_try_op(val, env, expr.span)
            }
            ExprKind::Call { callee, args, .. } => {
                eval_call(shared, callee, args, env, expr.span).await
            }
            ExprKind::Lambda { params, body, .. } => {
                Ok(Value::Closure {
                    params: params.iter().map(|p| p.name.clone()).collect(),
                    body: body.clone(),
                    env: Rc::new(env.vars.clone()),
                })
            }
        }
    })
}

pub(super) fn eval_unary(
    shared: &SharedState,
    op: UnaryOp,
    val: Value,
    span: Span,
) -> Result<Value, RuntimeError> {
    match (op, val) {
        (UnaryOp::Neg, Value::Int(n)) => Ok(Value::Int(-n)),
        (UnaryOp::Neg, Value::Float(f, gf)) => {
            let mut tape = shared.tape.borrow_mut();
            let out_g = tape.active_node(gf).map(|na| {
                tape.record_scalar(TapeOp::ScalarNeg { a: Some(na) })
            });
            Ok(Value::Float(-f, out_g))
        }
        (UnaryOp::Neg, Value::F64(f)) => Ok(Value::F64(-f)),
        (UnaryOp::Neg, Value::Tensor(t)) => {
            let mut out = t.neg();
            let mut tape = shared.tape.borrow_mut();
            if let Some(na) = tape.active_node(t.grad) {
                let gref = tape.record_tensor(out.shape.clone(), TapeOp::Neg { a: Some(na) });
                out.grad = Some(gref);
            }
            Ok(Value::Tensor(Rc::new(out)))
        }
        (UnaryOp::Not, Value::Bool(b)) => Ok(Value::Bool(!b)),
        (UnaryOp::BitNot, Value::Int(n)) => Ok(Value::Int(!n)),
        _ => Err(RuntimeError::new("runtime", "operasi unary tidak valid").with_span(span)),
    }
}

pub(super) fn eval_field_access(
    obj: Value,
    field: &str,
    span: Span,
) -> Result<Value, RuntimeError> {
    match obj {
        Value::Schema { name, fields } => fields.get(field).cloned().ok_or_else(|| {
            RuntimeError::new(
                "runtime",
                format!("schema '{}' tidak memiliki field '{}'", name, field),
            )
            .with_span(span)
        }),
        Value::Error { kind, message } => match field {
            "kind" => Ok(Value::Str(Rc::new(kind))),
            "message" => Ok(Value::Str(Rc::new(message))),
            _ => Err(
                RuntimeError::new("runtime", format!("field error '{}' tidak dikenal", field))
                    .with_span(span),
            ),
        },
        Value::Request(req) => match field {
            "method" => Ok(Value::Str(Rc::new(req.method.clone()))),
            "path" => Ok(Value::Str(Rc::new(req.path.clone()))),
            "query" => Ok(Value::Str(Rc::new(req.query.clone()))),
            "body" => Ok(Value::Str(Rc::new(req.body.clone()))),
            "headers" => {
                let map = req
                    .headers
                    .iter()
                    .map(|(k, v)| (crate::value::MapKey::Str(k.clone()), Value::Str(Rc::new(v.clone()))))
                    .collect();
                Ok(Value::Map(Rc::new(map)))
            }
            _ => Err(
                RuntimeError::new("runtime", format!("field Request '{}' tidak dikenal", field))
                    .with_span(span),
            ),
        },
        Value::Response(resp) => match field {
            "status" => Ok(Value::Int(resp.status)),
            "body" => Ok(Value::Str(Rc::new(resp.body.clone()))),
            "content_type" => Ok(Value::Str(Rc::new(resp.content_type.clone()))),
            "headers" => {
                let map = resp
                    .headers
                    .iter()
                    .map(|(k, v)| (crate::value::MapKey::Str(k.clone()), Value::Str(Rc::new(v.clone()))))
                    .collect();
                Ok(Value::Map(Rc::new(map)))
            }
            _ => Err(
                RuntimeError::new("runtime", format!("field Response '{}' tidak dikenal", field))
                    .with_span(span),
            ),
        },
        Value::ProcResult(res) => match field {
            "status" => Ok(Value::Int(res.status)),
            "stdout" => Ok(Value::Str(Rc::new(res.stdout.clone()))),
            "stderr" => Ok(Value::Str(Rc::new(res.stderr.clone()))),
            _ => Err(RuntimeError::new(
                "runtime",
                format!("field ProcResult '{}' tidak dikenal", field),
            )
            .with_span(span)),
        },
        Value::Calibrated(c) => match field {
            "value" => Ok(c.value.clone()),
            "confidence" => Ok(Value::F64(c.confidence)),
            "temperature" => Ok(Value::F64(c.temperature)),
            "probs" => {
                let mut map = BTreeMap::new();
                for (k, v) in &c.probs {
                    map.insert(MapKey::Str(k.clone()), Value::F64(*v));
                }
                Ok(Value::Map(Rc::new(map)))
            }
            "logits" => {
                let list = c.logits.iter().map(|&l| Value::F64(l)).collect();
                Ok(Value::List(Rc::new(list)))
            }
            _ => Err(RuntimeError::new(
                "runtime",
                format!("field Calibrated '{}' tidak dikenal", field),
            )
            .with_span(span)),
        },
        Value::Tensor(t) => {
            if field == "shape" {
                let dims = t.shape.iter().map(|&d| Value::Int(d as i64)).collect();
                Ok(Value::List(Rc::new(dims)))
            } else {
                Err(
                    RuntimeError::new("runtime", format!("field tensor '{}' tidak dikenal", field))
                        .with_span(span),
                )
            }
        }
        _ => Err(
            RuntimeError::new("runtime", "akses field pada nilai tidak valid").with_span(span),
        ),
    }
}

pub(super) fn eval_index_access(
    obj: Value,
    idx_val: Value,
    span: Span,
) -> Result<Value, RuntimeError> {
    match (obj, idx_val) {
        (Value::List(items), Value::Int(idx)) => {
            if idx < 0 || (idx as usize) >= items.len() {
                return Err(RuntimeError::new(
                    "runtime",
                    format!(
                        "indeks list {} di luar batas untuk panjang {}",
                        idx,
                        items.len()
                    ),
                )
                .with_span(span));
            }
            Ok(items[idx as usize].clone())
        }
        (Value::Bytes(buf), Value::Int(idx)) => {
            if idx < 0 || (idx as usize) >= buf.len() {
                return Err(RuntimeError::new(
                    "runtime",
                    format!("indeks Bytes {} di luar batas untuk panjang {}", idx, buf.len()),
                )
                .with_span(span));
            }
            Ok(Value::Int(buf[idx as usize] as i64))
        }
        (Value::Tensor(t), Value::Int(idx)) => {
            if t.shape.len() != 1 {
                return Err(RuntimeError::new(
                    "shape",
                    format!(
                        "indexing tensor '[]' hanya mendukung tensor 1D, ditemukan shape {:?}",
                        t.shape
                    ),
                )
                .with_span(span));
            }
            if idx < 0 || (idx as usize) >= t.data.len() {
                return Err(RuntimeError::new(
                    "shape",
                    format!(
                        "indeks tensor {} di luar batas untuk panjang {}",
                        idx,
                        t.data.len()
                    ),
                )
                .with_span(span));
            }
            Ok(Value::float(t.data[idx as usize]))
        }
        (Value::Map(map), key_val) => {
            let key = value_to_map_key(key_val, span)?;
            map.get(&key).cloned().ok_or_else(|| {
                RuntimeError::new(
                    "runtime",
                    format!("kunci '{}' tidak ditemukan dalam map", key),
                )
                .with_span(span)
            })
        }
        _ => Err(RuntimeError::new("runtime", "indexing tidak valid").with_span(span)),
    }
}

pub(super) fn apply_try_op(val: Value, env: &mut Env, span: Span) -> Result<Value, RuntimeError> {
    match val {
        Value::Option(Some(v)) => Ok(*v),
        Value::Option(None) => {
            env.early_return = Some(Value::Option(None));
            Err(RuntimeError::new("__early_return", ""))
        }
        Value::Result(Ok(v)) => Ok(*v),
        Value::Result(Err(e)) => {
            env.early_return = Some(Value::Result(Err(e)));
            Err(RuntimeError::new("__early_return", ""))
        }
        _ => Err(RuntimeError::new(
            "runtime",
            "operator '?' membutuhkan nilai Option atau Result",
        )
        .with_span(span)),
    }
}

pub(super) fn finish_enum_ctor(
    target_name: String,
    variant: &str,
    vals: Vec<Value>,
    span: Span,
) -> Result<Value, RuntimeError> {
    if target_name == "Option" {
        match variant {
            "Some" => {
                let val = vals.into_iter().next().ok_or_else(|| {
                    RuntimeError::new("runtime", "Option::Some membutuhkan 1 argumen")
                        .with_span(span)
                })?;
                Ok(Value::Option(Some(Box::new(val))))
            }
            "None" => Ok(Value::Option(None)),
            _ => Err(
                RuntimeError::new("runtime", format!("Option tidak memiliki varian '{}'", variant))
                    .with_span(span),
            ),
        }
    } else if target_name == "Result" {
        match variant {
            "Ok" => {
                let val = vals.into_iter().next().ok_or_else(|| {
                    RuntimeError::new("runtime", "Result::Ok membutuhkan 1 argumen").with_span(span)
                })?;
                Ok(Value::Result(Ok(Box::new(val))))
            }
            "Err" => {
                let val = vals.into_iter().next().ok_or_else(|| {
                    RuntimeError::new("runtime", "Result::Err membutuhkan 1 argumen")
                        .with_span(span)
                })?;
                Ok(Value::Result(Err(Box::new(val))))
            }
            _ => Err(
                RuntimeError::new("runtime", format!("Result tidak memiliki varian '{}'", variant))
                    .with_span(span),
            ),
        }
    } else {
        Ok(Value::Enum {
            enum_name: target_name,
            variant: variant.to_string(),
            fields: Rc::new(vals),
        })
    }
}

fn to_ew_op(op: BinaryOp) -> Option<ElementwiseOp> {
    match op {
        BinaryOp::Add => Some(ElementwiseOp::Add),
        BinaryOp::Sub => Some(ElementwiseOp::Sub),
        BinaryOp::Mul => Some(ElementwiseOp::Mul),
        BinaryOp::Div => Some(ElementwiseOp::Div),
        _ => None,
    }
}

pub(super) fn eval_binary(
    shared: &SharedState,
    op: BinaryOp,
    lv: Value,
    rv: Value,
) -> Result<Value, RuntimeError> {
    match (op, lv, rv) {
        (BinaryOp::Add, Value::Int(a), Value::Int(b)) => a
            .checked_add(b)
            .map(Value::Int)
            .ok_or_else(|| RuntimeError::new("runtime", "integer overflow pada '+'")),
        (BinaryOp::Sub, Value::Int(a), Value::Int(b)) => a
            .checked_sub(b)
            .map(Value::Int)
            .ok_or_else(|| RuntimeError::new("runtime", "integer overflow pada '-'")),
        (BinaryOp::Mul, Value::Int(a), Value::Int(b)) => a
            .checked_mul(b)
            .map(Value::Int)
            .ok_or_else(|| RuntimeError::new("runtime", "integer overflow pada '*'")),
        (BinaryOp::Div, Value::Int(a), Value::Int(b)) => {
            if b == 0 {
                Err(RuntimeError::new("runtime", "pembagian integer dengan 0"))
            } else {
                a.checked_div(b)
                    .map(Value::Int)
                    .ok_or_else(|| RuntimeError::new("runtime", "integer overflow pada '/'"))
            }
        }
        (BinaryOp::Mod, Value::Int(a), Value::Int(b)) => {
            if b == 0 {
                Err(RuntimeError::new("runtime", "modulo integer dengan 0"))
            } else {
                a.checked_rem(b)
                    .map(Value::Int)
                    .ok_or_else(|| RuntimeError::new("runtime", "integer overflow pada '%'"))
            }
        }
        (BinaryOp::BitAnd, Value::Int(a), Value::Int(b)) => Ok(Value::Int(a & b)),
        (BinaryOp::BitOr, Value::Int(a), Value::Int(b)) => Ok(Value::Int(a | b)),
        (BinaryOp::BitXor, Value::Int(a), Value::Int(b)) => Ok(Value::Int(a ^ b)),
        (BinaryOp::Shl, Value::Int(a), Value::Int(b)) => {
            if !(0..64).contains(&b) {
                Err(RuntimeError::new(
                    "runtime",
                    format!("shift count {} di luar rentang 0..63", b),
                ))
            } else {
                Ok(Value::Int(a.wrapping_shl(b as u32)))
            }
        }
        (BinaryOp::Shr, Value::Int(a), Value::Int(b)) => {
            if !(0..64).contains(&b) {
                Err(RuntimeError::new(
                    "runtime",
                    format!("shift count {} di luar rentang 0..63", b),
                ))
            } else {
                Ok(Value::Int(a >> b))
            }
        }
        (BinaryOp::Add, Value::Bytes(a), Value::Bytes(b)) => {
            let mut out = Vec::with_capacity(a.len() + b.len());
            out.extend_from_slice(&a);
            out.extend_from_slice(&b);
            Ok(Value::Bytes(Rc::new(out)))
        }
        (
            op @ (BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div),
            Value::Float(a, ga),
            Value::Float(b, gb),
        ) => {
            let ew = to_ew_op(op)
                .ok_or_else(|| RuntimeError::new("runtime", "operator elementwise tidak didukung"))?;
            let res = match ew {
                ElementwiseOp::Add => a + b,
                ElementwiseOp::Sub => a - b,
                ElementwiseOp::Mul => a * b,
                ElementwiseOp::Div => a / b,
            };
            let mut tape = shared.tape.borrow_mut();
            let na = tape.active_node(ga);
            let nb = tape.active_node(gb);
            let out_g = if na.is_some() || nb.is_some() {
                Some(tape.record_scalar(TapeOp::ScalarScalarBin {
                    op: ew,
                    a: na,
                    b: nb,
                    a_val: a,
                    b_val: b,
                }))
            } else {
                None
            };
            Ok(Value::Float(res, out_g))
        }
        (BinaryOp::Add, Value::F64(a), Value::F64(b)) => Ok(Value::F64(a + b)),
        (BinaryOp::Sub, Value::F64(a), Value::F64(b)) => Ok(Value::F64(a - b)),
        (BinaryOp::Mul, Value::F64(a), Value::F64(b)) => Ok(Value::F64(a * b)),
        (BinaryOp::Div, Value::F64(a), Value::F64(b)) => Ok(Value::F64(a / b)),
        (BinaryOp::Add, Value::F64(a), Value::Float(b, _)) => Ok(Value::F64(a + (b as f64))),
        (BinaryOp::Sub, Value::F64(a), Value::Float(b, _)) => Ok(Value::F64(a - (b as f64))),
        (BinaryOp::Mul, Value::F64(a), Value::Float(b, _)) => Ok(Value::F64(a * (b as f64))),
        (BinaryOp::Div, Value::F64(a), Value::Float(b, _)) => Ok(Value::F64(a / (b as f64))),
        (BinaryOp::Add, Value::Float(a, _), Value::F64(b)) => Ok(Value::F64((a as f64) + b)),
        (BinaryOp::Sub, Value::Float(a, _), Value::F64(b)) => Ok(Value::F64((a as f64) - b)),
        (BinaryOp::Mul, Value::Float(a, _), Value::F64(b)) => Ok(Value::F64((a as f64) * b)),
        (BinaryOp::Div, Value::Float(a, _), Value::F64(b)) => Ok(Value::F64((a as f64) / b)),
        (BinaryOp::Add, Value::Str(a), Value::Str(b)) => {
            Ok(Value::Str(Rc::new(format!("{}{}", a, b))))
        }
        (
            op @ (BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div),
            Value::Tensor(a),
            Value::Tensor(b),
        ) => {
            let ew = to_ew_op(op)
                .ok_or_else(|| RuntimeError::new("runtime", "operator elementwise tidak didukung"))?;
            let mut out = a.broadcast_op(&b, ew)?;
            let mut tape = shared.tape.borrow_mut();
            let na = tape.active_node(a.grad);
            let nb = tape.active_node(b.grad);
            if na.is_some() || nb.is_some() {
                let gref = tape.record_tensor(
                    out.shape.clone(),
                    TapeOp::ElemBin {
                        op: ew,
                        a: na,
                        b: nb,
                        a_val: (*a).clone(),
                        b_val: (*b).clone(),
                    },
                );
                out.grad = Some(gref);
            }
            Ok(Value::Tensor(Rc::new(out)))
        }
        (
            op @ (BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div),
            Value::Tensor(a),
            Value::Float(s, gs),
        ) => {
            let ew = to_ew_op(op)
                .ok_or_else(|| RuntimeError::new("runtime", "operator elementwise tidak didukung"))?;
            let mut out = a.scalar_op(s, false, ew);
            let mut tape = shared.tape.borrow_mut();
            let nt = tape.active_node(a.grad);
            let ns = tape.active_node(gs);
            if nt.is_some() || ns.is_some() {
                let gref = tape.record_tensor(
                    out.shape.clone(),
                    TapeOp::ScalarBin {
                        op: ew,
                        t: nt,
                        s: ns,
                        t_val: (*a).clone(),
                        s_val: s,
                        scalar_left: false,
                    },
                );
                out.grad = Some(gref);
            }
            Ok(Value::Tensor(Rc::new(out)))
        }
        (
            op @ (BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div),
            Value::Float(s, gs),
            Value::Tensor(b),
        ) => {
            let ew = to_ew_op(op)
                .ok_or_else(|| RuntimeError::new("runtime", "operator elementwise tidak didukung"))?;
            let mut out = b.scalar_op(s, true, ew);
            let mut tape = shared.tape.borrow_mut();
            let nt = tape.active_node(b.grad);
            let ns = tape.active_node(gs);
            if nt.is_some() || ns.is_some() {
                let gref = tape.record_tensor(
                    out.shape.clone(),
                    TapeOp::ScalarBin {
                        op: ew,
                        t: nt,
                        s: ns,
                        t_val: (*b).clone(),
                        s_val: s,
                        scalar_left: true,
                    },
                );
                out.grad = Some(gref);
            }
            Ok(Value::Tensor(Rc::new(out)))
        }
        (BinaryOp::MatMul, Value::Tensor(a), Value::Tensor(b)) => match a.matmul(&b)? {
            MatmulOut::Tensor(mut t) => {
                let mut tape = shared.tape.borrow_mut();
                let na = tape.active_node(a.grad);
                let nb = tape.active_node(b.grad);
                if na.is_some() || nb.is_some() {
                    let gref = tape.record_tensor(
                        t.shape.clone(),
                        TapeOp::MatMul {
                            a: na,
                            b: nb,
                            a_val: (*a).clone(),
                            b_val: (*b).clone(),
                        },
                    );
                    t.grad = Some(gref);
                }
                Ok(Value::Tensor(Rc::new(t)))
            }
            MatmulOut::Scalar(f) => {
                let mut tape = shared.tape.borrow_mut();
                let na = tape.active_node(a.grad);
                let nb = tape.active_node(b.grad);
                let out_g = if na.is_some() || nb.is_some() {
                    Some(tape.record_scalar(TapeOp::MatMul {
                        a: na,
                        b: nb,
                        a_val: (*a).clone(),
                        b_val: (*b).clone(),
                    }))
                } else {
                    None
                };
                Ok(Value::Float(f, out_g))
            }
        },
        (BinaryOp::Eq, a, b) => Ok(Value::Bool(a == b)),
        (BinaryOp::NotEq, a, b) => Ok(Value::Bool(a != b)),
        (BinaryOp::Lt, Value::Int(a), Value::Int(b)) => Ok(Value::Bool(a < b)),
        (BinaryOp::LtEq, Value::Int(a), Value::Int(b)) => Ok(Value::Bool(a <= b)),
        (BinaryOp::Gt, Value::Int(a), Value::Int(b)) => Ok(Value::Bool(a > b)),
        (BinaryOp::GtEq, Value::Int(a), Value::Int(b)) => Ok(Value::Bool(a >= b)),
        (BinaryOp::Lt, Value::Float(a, _), Value::Float(b, _)) => Ok(Value::Bool(a < b)),
        (BinaryOp::LtEq, Value::Float(a, _), Value::Float(b, _)) => Ok(Value::Bool(a <= b)),
        (BinaryOp::Gt, Value::Float(a, _), Value::Float(b, _)) => Ok(Value::Bool(a > b)),
        (BinaryOp::GtEq, Value::Float(a, _), Value::Float(b, _)) => Ok(Value::Bool(a >= b)),
        (BinaryOp::Lt, Value::F64(a), Value::F64(b)) => Ok(Value::Bool(a < b)),
        (BinaryOp::LtEq, Value::F64(a), Value::F64(b)) => Ok(Value::Bool(a <= b)),
        (BinaryOp::Gt, Value::F64(a), Value::F64(b)) => Ok(Value::Bool(a > b)),
        (BinaryOp::GtEq, Value::F64(a), Value::F64(b)) => Ok(Value::Bool(a >= b)),
        (BinaryOp::Lt, Value::F64(a), Value::Float(b, _)) => Ok(Value::Bool(a < (b as f64))),
        (BinaryOp::LtEq, Value::F64(a), Value::Float(b, _)) => Ok(Value::Bool(a <= (b as f64))),
        (BinaryOp::Gt, Value::F64(a), Value::Float(b, _)) => Ok(Value::Bool(a > (b as f64))),
        (BinaryOp::GtEq, Value::F64(a), Value::Float(b, _)) => Ok(Value::Bool(a >= (b as f64))),
        (BinaryOp::Lt, Value::Float(a, _), Value::F64(b)) => Ok(Value::Bool((a as f64) < b)),
        (BinaryOp::LtEq, Value::Float(a, _), Value::F64(b)) => Ok(Value::Bool((a as f64) <= b)),
        (BinaryOp::Gt, Value::Float(a, _), Value::F64(b)) => Ok(Value::Bool((a as f64) > b)),
        (BinaryOp::GtEq, Value::Float(a, _), Value::F64(b)) => Ok(Value::Bool((a as f64) >= b)),
        (BinaryOp::Lt, Value::Str(a), Value::Str(b)) => Ok(Value::Bool(a < b)),
        (BinaryOp::LtEq, Value::Str(a), Value::Str(b)) => Ok(Value::Bool(a <= b)),
        (BinaryOp::Gt, Value::Str(a), Value::Str(b)) => Ok(Value::Bool(a > b)),
        (BinaryOp::GtEq, Value::Str(a), Value::Str(b)) => Ok(Value::Bool(a >= b)),
        _ => Err(RuntimeError::new("runtime", "operasi biner tidak valid")),
    }
}

pub(super) enum MatchOutcome {
    Value(Value),
    Flow(Flow),
}

pub(super) fn match_pattern(
    pattern: &MatchPattern,
    val: &Value,
    impl_target: Option<&str>,
) -> Option<Vec<(String, Value)>> {
    match pattern {
        MatchPattern::Wildcard(_) => Some(Vec::new()),
        MatchPattern::IntLit(v, _) => matches!(val, Value::Int(x) if x == v).then(Vec::new),
        MatchPattern::BoolLit(b, _) => matches!(val, Value::Bool(x) if x == b).then(Vec::new),
        MatchPattern::StrLit(s, _) => {
            matches!(val, Value::Str(x) if x.as_str() == s.as_str()).then(Vec::new)
        }
        MatchPattern::Variant {
            enum_name,
            variant,
            bindings,
            ..
        } => match val {
            Value::Option(opt) => {
                if let Some((en, _)) = enum_name {
                    if en != "Option" {
                        return None;
                    }
                }
                match (variant.as_str(), opt) {
                    ("Some", Some(inner)) if bindings.len() == 1 => {
                        let mut out = Vec::new();
                        if bindings[0].0 != "_" {
                            out.push((bindings[0].0.clone(), (**inner).clone()));
                        }
                        Some(out)
                    }
                    ("None", None) if bindings.is_empty() => Some(Vec::new()),
                    _ => None,
                }
            }
            Value::Result(res) => {
                if let Some((en, _)) = enum_name {
                    if en != "Result" {
                        return None;
                    }
                }
                match (variant.as_str(), res) {
                    ("Ok", Ok(inner)) if bindings.len() == 1 => {
                        let mut out = Vec::new();
                        if bindings[0].0 != "_" {
                            out.push((bindings[0].0.clone(), (**inner).clone()));
                        }
                        Some(out)
                    }
                    ("Err", Err(inner)) if bindings.len() == 1 => {
                        let mut out = Vec::new();
                        if bindings[0].0 != "_" {
                            out.push((bindings[0].0.clone(), (**inner).clone()));
                        }
                        Some(out)
                    }
                    _ => None,
                }
            }
            Value::Enum {
                enum_name: val_enum,
                variant: val_var,
                fields,
            } => {
                if let Some((en, _)) = enum_name {
                    let effective = if en == "Self" {
                        impl_target.unwrap_or(en)
                    } else {
                        en.as_str()
                    };
                    if effective != val_enum {
                        return None;
                    }
                }
                if val_var != variant || bindings.len() != fields.len() {
                    return None;
                }
                let mut out = Vec::with_capacity(bindings.len());
                for ((bname, _), fval) in bindings.iter().zip(fields.iter()) {
                    if bname != "_" {
                        out.push((bname.clone(), fval.clone()));
                    }
                }
                Some(out)
            }
            _ => None,
        },
    }
}

fn eval_match_outcome<'a>(
    shared: Rc<SharedState>,
    scrutinee: &'a Expr,
    arms: &'a [MatchArm],
    env: &'a mut Env,
    span: Span,
) -> BoxFut<'a, Result<MatchOutcome, RuntimeError>> {
    Box::pin(async move {
        let scrut_val = eval_expr(shared.clone(), scrutinee, env).await?;
        for arm in arms {
            if let Some(bound) = match_pattern(&arm.pattern, &scrut_val, env.impl_target.as_deref()) {
                env.push_scope();
                for (bname, bval) in bound {
                    env.define(&bname, bval);
                }
                let res = match &arm.body {
                    MatchArmBody::Block(blk) => match eval_block(shared, blk, env).await {
                        Ok(Flow::Normal) => Ok(MatchOutcome::Value(Value::Void)),
                        Ok(sig) => Ok(MatchOutcome::Flow(sig)),
                        Err(e) => Err(e),
                    },
                    MatchArmBody::Expr(e) => match &e.kind {
                        ExprKind::Match {
                            scrutinee: inner_s,
                            arms: inner_arms,
                        } => eval_match_outcome(shared, inner_s, inner_arms, env, e.span).await,
                        ExprKind::Select { arms: inner_arms } => {
                            eval_select_outcome(shared, inner_arms, env, e.span).await
                        }
                        _ => eval_expr(shared, e, env).await.map(MatchOutcome::Value),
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
    })
}

enum PreparedSelectSource {
    ChanRecv(ChanHandle),
    WsRecv(WsConnHandle),
    ChildStdout(ChildProcHandle),
    UnixReadLine(UnixStreamHandle),
    TcpReadLine(TcpStreamHandle),
    ChildStderr(ChildProcHandle),
    UnixAccept(UnixListenerHandle),
    TcpAccept(TcpListenerHandle),
    WsAccept(WsListenerHandle),
    Timeout(u64),
    Default,
}

fn eval_select_outcome<'a>(
    shared: Rc<SharedState>,
    arms: &'a [SelectArm],
    env: &'a mut Env,
    span: Span,
) -> BoxFut<'a, Result<MatchOutcome, RuntimeError>> {
    Box::pin(async move {
        if arms.is_empty() {
            return Err(RuntimeError::new("runtime", "blok 'select' kosong").with_span(span));
        }

        static SELECT_RR: AtomicUsize = AtomicUsize::new(0);

        let mut prepared = Vec::with_capacity(arms.len());
        let mut default_idx = None;
        for (idx, arm) in arms.iter().enumerate() {
            let src = match &arm.source {
                SelectSource::ChanRecv(ch_expr) => {
                    match eval_expr(shared.clone(), ch_expr, env).await? {
                        Value::Chan(ch) => PreparedSelectSource::ChanRecv(ch),
                        Value::WsConn(wc) => PreparedSelectSource::WsRecv(wc),
                        _ => {
                            return Err(
                                RuntimeError::new("chan", "sumber '.recv()' di select harus chan[T] atau WsConn")
                                    .with_span(ch_expr.span),
                            );
                        }
                    }
                }
                SelectSource::ReadLine(src_expr) => {
                    match eval_expr(shared.clone(), src_expr, env).await? {
                        Value::ChildProc(cp) => PreparedSelectSource::ChildStdout(cp),
                        Value::UnixStream(us) => PreparedSelectSource::UnixReadLine(us),
                        Value::TcpStream(ts) => PreparedSelectSource::TcpReadLine(ts),
                        _ => {
                            return Err(RuntimeError::new(
                                "runtime",
                                "sumber '.read_line()' di select harus ChildProc, UnixStream, atau TcpStream",
                            )
                            .with_span(src_expr.span));
                        }
                    }
                }
                SelectSource::ChildStderr(proc_expr) => {
                    let Value::ChildProc(cp) = eval_expr(shared.clone(), proc_expr, env).await?
                    else {
                        return Err(RuntimeError::new(
                            "proc",
                            "sumber '.read_stderr_line()' di select harus ChildProc",
                        )
                        .with_span(proc_expr.span));
                    };
                    PreparedSelectSource::ChildStderr(cp)
                }
                SelectSource::UnixAccept(srv_expr) => {
                    match eval_expr(shared.clone(), srv_expr, env).await? {
                        Value::UnixListener(ul) => PreparedSelectSource::UnixAccept(ul),
                        Value::TcpListener(tl) => PreparedSelectSource::TcpAccept(tl),
                        Value::WsListener(wl) => PreparedSelectSource::WsAccept(wl),
                        _ => {
                            return Err(RuntimeError::new(
                                "net",
                                "sumber '.accept()' di select harus UnixListener, TcpListener, atau WsListener",
                            )
                            .with_span(srv_expr.span));
                        }
                    }
                }
                SelectSource::Timeout(ms_expr) => {
                    let Value::Int(ms) = eval_expr(shared.clone(), ms_expr, env).await? else {
                        return Err(
                            RuntimeError::new("runtime", "durasi 'timeout' di select harus i64")
                                .with_span(ms_expr.span),
                        );
                    };
                    if ms < 0 {
                        return Err(RuntimeError::new(
                            "runtime",
                            format!("durasi 'timeout' di select tidak boleh negatif: {}", ms),
                        )
                        .with_span(ms_expr.span));
                    }
                    PreparedSelectSource::Timeout(ms as u64)
                }
                SelectSource::Default(_) => {
                    default_idx = Some(idx);
                    PreparedSelectSource::Default
                }
            };
            prepared.push(src);
        }

        let n = prepared.len();
        let start = SELECT_RR.fetch_add(1, Ordering::Relaxed) % n;

        let (winner_idx, winner_val) = {
            type SelectFut<'b> =
                Pin<Box<dyn std::future::Future<Output = Result<Option<Value>, RuntimeError>> + 'b>>;
            let mut futs: Vec<SelectFut<'_>> = Vec::with_capacity(n);
            for (idx, src) in prepared.iter().enumerate() {
                let arm_span = arms[idx].span;
                let f: SelectFut<'_> = match src {
                    PreparedSelectSource::ChanRecv(ch) => Box::pin(async move {
                        Ok(Some(Value::Option(chan_recv_wait(ch).await.map(Box::new))))
                    }),
                    PreparedSelectSource::WsRecv(wc) => Box::pin(async move {
                        Ok(Some(Value::Option(
                            ws_recv_wait(wc, arm_span).await?.map(|b| Box::new(Value::Bytes(Rc::new(b)))),
                        )))
                    }),
                    PreparedSelectSource::ChildStdout(cp) => Box::pin(async move {
                        let mut rx = cp.stdout_rx.lock().await;
                        Ok(Some(Value::Option(
                            rx.recv().await.map(|s| Box::new(Value::Str(Rc::new(s)))),
                        )))
                    }),
                    PreparedSelectSource::UnixReadLine(us) => Box::pin(async move {
                        Ok(Some(Value::Option(
                            unix_read_line_wait(us, arm_span).await?.map(Box::new),
                        )))
                    }),
                    PreparedSelectSource::TcpReadLine(ts) => Box::pin(async move {
                        Ok(Some(Value::Option(
                            tcp_read_line_wait(ts, arm_span).await?.map(Box::new),
                        )))
                    }),
                    PreparedSelectSource::ChildStderr(cp) => Box::pin(async move {
                        let mut rx = cp.stderr_rx.lock().await;
                        Ok(Some(Value::Option(
                            rx.recv().await.map(|s| Box::new(Value::Str(Rc::new(s)))),
                        )))
                    }),
                    PreparedSelectSource::UnixAccept(ul) => Box::pin(async move {
                        Ok(Some(Value::Option(
                            unix_accept_wait(ul, arm_span).await?.map(Box::new),
                        )))
                    }),
                    PreparedSelectSource::TcpAccept(tl) => Box::pin(async move {
                        Ok(Some(Value::Option(
                            tcp_accept_wait(tl, arm_span).await?.map(Box::new),
                        )))
                    }),
                    PreparedSelectSource::WsAccept(wl) => Box::pin(async move {
                        Ok(Some(Value::Option(
                            ws_accept_wait(wl, arm_span).await?.map(Box::new),
                        )))
                    }),
                    PreparedSelectSource::Timeout(ms) => Box::pin(async move {
                        tokio::time::sleep(std::time::Duration::from_millis(*ms)).await;
                        Ok(None)
                    }),
                    PreparedSelectSource::Default => Box::pin(std::future::pending()),
                };
                futs.push(f);
            }
            std::future::poll_fn(|cx| {
                for step in 0..n {
                    let i = (start + step) % n;
                    if let PreparedSelectSource::Default = prepared[i] {
                        continue;
                    }
                    if let std::task::Poll::Ready(res) = futs[i].as_mut().poll(cx) {
                        return std::task::Poll::Ready(res.map(|v| (i, v)));
                    }
                }
                if let Some(di) = default_idx {
                    return std::task::Poll::Ready(Ok((di, None)));
                }
                std::task::Poll::Pending
            })
            .await?
        };

        drop(prepared);

        let arm = &arms[winner_idx];
        env.push_scope();
        if let (Some((bname, _)), Some(val)) = (&arm.binding, winner_val) {
            env.define(bname, val);
        }
        let res = match &arm.body {
            MatchArmBody::Block(blk) => match eval_block(shared, blk, env).await {
                Ok(Flow::Normal) => Ok(MatchOutcome::Value(Value::Void)),
                Ok(sig) => Ok(MatchOutcome::Flow(sig)),
                Err(e) => Err(e),
            },
            MatchArmBody::Expr(e) => match &e.kind {
                ExprKind::Match {
                    scrutinee: inner_s,
                    arms: inner_arms,
                } => eval_match_outcome(shared, inner_s, inner_arms, env, e.span).await,
                ExprKind::Select { arms: inner_arms } => {
                    eval_select_outcome(shared, inner_arms, env, e.span).await
                }
                _ => eval_expr(shared, e, env).await.map(MatchOutcome::Value),
            },
        };
        env.pop_scope();
        res
    })
}

