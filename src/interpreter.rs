// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::io::Write;
use std::pin::Pin;
use std::rc::Rc;

use tokio::task::LocalSet;

use crate::ast::*;
use crate::autograd::{AutogradTape, TapeOp};
use crate::checker::{CheckedProgram, FnSig, SchemaDef};
use crate::diagnostic::RuntimeError;
use crate::py_bridge::PythonBridge;
use crate::runtime::{
    enforce_tensor_dims, json_value_to_mora_value, mora_value_to_json_value,
    read_http_request_buffered, write_http_response_with_keep_alive, RuntimeClient, RuntimeConfig,
};
use crate::span::Span;
use crate::tensor::{ElementwiseOp, MatmulOut, Tensor};
use crate::types::{Dim, Type};
use crate::value::{HttpResponse, MapKey, ProcOutput, Value};

type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

#[derive(Debug, Clone)]
enum Flow {
    Normal,
    Return(Value),
    Break,
    Continue,
}

pub trait OutputSink {
    fn write_line(&mut self, line: &str);
    fn write_chunk(&mut self, chunk: &str);
}

pub struct StdoutSink;

impl OutputSink for StdoutSink {
    fn write_line(&mut self, line: &str) {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{}", line);
    }

    fn write_chunk(&mut self, chunk: &str) {
        let mut out = std::io::stdout().lock();
        let _ = write!(out, "{}", chunk);
        let _ = out.flush();
    }
}

pub struct VecSink(pub Vec<String>);

impl OutputSink for VecSink {
    fn write_line(&mut self, line: &str) {
        self.0.push(line.to_string());
    }

    fn write_chunk(&mut self, chunk: &str) {
        self.0.push(chunk.to_string());
    }
}

#[derive(Clone)]
pub(crate) struct WorkerTemplate {
    pub(crate) fn_decls: HashMap<String, FnDecl>,
    pub(crate) extern_fns: HashSet<String>,
    pub(crate) fn_sigs: HashMap<String, FnSig>,
    pub(crate) schemas: HashMap<String, SchemaDef>,
    pub(crate) resolved_type_args: HashMap<(usize, usize), Type>,
    pub(crate) mcp_tools: Vec<crate::mcp::McpToolDef>,
    pub(crate) trace: bool,
    pub(crate) cli_args: Vec<String>,
}

impl SharedState {
    pub(crate) fn to_worker_template(&self) -> WorkerTemplate {
        WorkerTemplate {
            fn_decls: self.fn_decls.clone(),
            extern_fns: self.extern_fns.clone(),
            fn_sigs: self.fn_sigs.clone(),
            schemas: self.schemas.clone(),
            resolved_type_args: self.resolved_type_args.clone(),
            mcp_tools: self.mcp_tools.borrow().clone(),
            trace: self.client.trace,
            cli_args: self.cli_args.clone(),
        }
    }

    pub(crate) fn from_worker_template(tpl: &WorkerTemplate) -> Result<Rc<SharedState>, RuntimeError> {
        let client = RuntimeClient::new(&RuntimeConfig {
            trace: tpl.trace,
            args: tpl.cli_args.clone(),
        })?;
        Ok(Rc::new(SharedState {
            fn_decls: tpl.fn_decls.clone(),
            extern_fns: tpl.extern_fns.clone(),
            fn_sigs: tpl.fn_sigs.clone(),
            schemas: tpl.schemas.clone(),
            resolved_type_args: tpl.resolved_type_args.clone(),
            client,
            output: RefCell::new(Box::new(StdoutSink)),
            tape: RefCell::new(AutogradTape::new()),
            py_bridge: RefCell::new(None),
            db_pool: RefCell::new(crate::db::DbPool::new()),
            mcp_tools: RefCell::new(tpl.mcp_tools.clone()),
            cli_args: tpl.cli_args.clone(),
        }))
    }
}

pub(crate) struct SharedState {
    pub(crate) fn_decls: HashMap<String, FnDecl>,
    pub(crate) extern_fns: HashSet<String>,
    pub(crate) fn_sigs: HashMap<String, FnSig>,
    pub(crate) schemas: HashMap<String, SchemaDef>,
    pub(crate) resolved_type_args: HashMap<(usize, usize), Type>,
    pub(crate) client: RuntimeClient,
    pub(crate) output: RefCell<Box<dyn OutputSink>>,
    pub(crate) tape: RefCell<AutogradTape>,
    pub(crate) py_bridge: RefCell<Option<PythonBridge>>,
    pub(crate) db_pool: RefCell<crate::db::DbPool>,
    pub(crate) mcp_tools: RefCell<Vec<crate::mcp::McpToolDef>>,
    pub(crate) cli_args: Vec<String>,
}

struct Env {
    scopes: Vec<HashMap<String, Value>>,
    runtime_dims: HashMap<String, usize>,
    sig_dims: HashMap<String, usize>,
}

impl Env {
    fn new() -> Self {
        Self {
            scopes: vec![HashMap::new()],
            runtime_dims: HashMap::new(),
            sig_dims: HashMap::new(),
        }
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn define(&mut self, name: &str, val: Value) {
        if let Some(top) = self.scopes.last_mut() {
            top.insert(name.to_string(), val);
        }
    }

    fn get(&self, name: &str) -> Option<&Value> {
        for scope in self.scopes.iter().rev() {
            if let Some(v) = scope.get(name) {
                return Some(v);
            }
        }
        None
    }

    fn get_mut(&mut self, name: &str) -> Option<&mut Value> {
        for scope in self.scopes.iter_mut().rev() {
            if let Some(v) = scope.get_mut(name) {
                return Some(v);
            }
        }
        None
    }
}

pub fn run_program(checked: &CheckedProgram, config: RuntimeConfig) -> Result<(), RuntimeError> {
    run_program_with_sink(checked, config, Box::new(StdoutSink))
}

pub fn run_program_capturing(
    checked: &CheckedProgram,
    config: RuntimeConfig,
) -> Result<Vec<String>, RuntimeError> {
    let shared_lines = Rc::new(RefCell::new(Vec::<String>::new()));
    struct SharedVecSink(Rc<RefCell<Vec<String>>>);
    impl OutputSink for SharedVecSink {
        fn write_line(&mut self, line: &str) {
            self.0.borrow_mut().push(line.to_string());
        }

        fn write_chunk(&mut self, chunk: &str) {
            self.0.borrow_mut().push(chunk.to_string());
        }
    }
    run_program_with_sink(checked, config, Box::new(SharedVecSink(shared_lines.clone())))?;
    let out = shared_lines.borrow().clone();
    Ok(out)
}

pub fn run_program_with_sink(
    checked: &CheckedProgram,
    config: RuntimeConfig,
    sink: Box<dyn OutputSink>,
) -> Result<(), RuntimeError> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| RuntimeError::new("runtime", format!("gagal membuat Tokio runtime: {}", e)))?;
    let local = LocalSet::new();
    local.block_on(&rt, run_program_async(checked, config, sink))
}

pub async fn run_program_async(
    checked: &CheckedProgram,
    config: RuntimeConfig,
    sink: Box<dyn OutputSink>,
) -> Result<(), RuntimeError> {
    let shared = build_shared_state(checked, &config, sink)?;
    if !shared.fn_decls.contains_key("main") {
        return Err(RuntimeError::new(
            "runtime",
            "fungsi 'main()' tidak ditemukan di program",
        )
        .with_help("tambahkan `fn main() { ... }` sebagai titik masuk program"));
    }

    call_user_fn(shared, "main", Vec::new(), Span::dummy()).await?;
    Ok(())
}

pub(crate) fn build_shared_state(
    checked: &CheckedProgram,
    config: &RuntimeConfig,
    sink: Box<dyn OutputSink>,
) -> Result<Rc<SharedState>, RuntimeError> {
    let mut fn_decls = HashMap::new();
    let mut extern_fns = HashSet::new();
    for item in &checked.program.items {
        match item {
            Item::Fn(f) => {
                fn_decls.insert(f.name.clone(), f.clone());
            }
            Item::ExternFn(ef) => {
                extern_fns.insert(ef.name.clone());
            }
            Item::Schema(_) | Item::Import(_) | Item::Test(_) => {}
        }
    }

    let client = RuntimeClient::new(config)?;
    Ok(Rc::new(SharedState {
        fn_decls,
        extern_fns,
        fn_sigs: checked.functions.clone(),
        schemas: checked.schemas.clone(),
        resolved_type_args: checked.resolved_type_args.clone(),
        client,
        output: RefCell::new(sink),
        tape: RefCell::new(AutogradTape::new()),
        py_bridge: RefCell::new(None),
        db_pool: RefCell::new(crate::db::DbPool::new()),
        mcp_tools: RefCell::new(Vec::new()),
        cli_args: config.args.clone(),
    }))
}

pub(crate) fn call_user_fn(
    shared: Rc<SharedState>,
    name: &str,
    args: Vec<Value>,
    call_span: Span,
) -> BoxFut<'static, Result<Value, RuntimeError>> {
    let fn_name = name.to_string();
    Box::pin(async move {
        if shared.extern_fns.contains(&fn_name) {
            return Err(RuntimeError::new(
                "runtime",
                format!(
                    "fungsi extern '{}' hanya tersedia pada kompilasi native (`mora build --native` atau `--shared`)",
                    fn_name
                ),
            )
            .with_span(call_span));
        }
        let decl = shared.fn_decls.get(&fn_name).cloned().ok_or_else(|| {
            RuntimeError::new("runtime", format!("fungsi '{}' tidak ditemukan", fn_name))
                .with_span(call_span)
        })?;
        let sig = shared.fn_sigs.get(&fn_name).cloned();

        let mut env = Env::new();
        for (idx, (param, arg_val)) in decl.params.iter().zip(args).enumerate() {
            if let Some(s) = &sig {
                if let Some((_, pty)) = s.params.get(idx) {
                    bind_sig_dims(pty, &arg_val, &mut env.sig_dims)?;
                }
            }
            env.define(&param.name, arg_val);
        }

        match eval_block(shared, &decl.body, &mut env).await? {
            Flow::Return(v) => Ok(v),
            Flow::Normal => Ok(Value::Void),
            Flow::Break | Flow::Continue => Err(RuntimeError::new(
                "runtime",
                "break/continue keluar dari batas fungsi",
            )),
        }
    })
}

fn bind_sig_dims(
    ty: &Type,
    val: &Value,
    sig_dims: &mut HashMap<String, usize>,
) -> Result<(), RuntimeError> {
    match (ty, val) {
        (Type::Tensor(dims), Value::Tensor(t)) => {
            for (d, &actual) in dims.iter().zip(t.shape.iter()) {
                if let Dim::Sym(sym) = d {
                    if let Some(&prev) = sig_dims.get(sym) {
                        if prev != actual {
                            return Err(RuntimeError::new(
                                "shape",
                                format!(
                                    "dimensi simbolik '{}' tidak konsisten saat runtime: {} vs {}",
                                    sym, prev, actual
                                ),
                            ));
                        }
                    } else {
                        sig_dims.insert(sym.clone(), actual);
                    }
                }
            }
            Ok(())
        }
        (Type::List(inner), Value::List(items)) => {
            for item in items.iter() {
                bind_sig_dims(inner, item, sig_dims)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn eval_block<'a>(
    shared: Rc<SharedState>,
    block: &'a Block,
    env: &'a mut Env,
) -> BoxFut<'a, Result<Flow, RuntimeError>> {
    Box::pin(async move {
        for stmt in &block.stmts {
            match eval_stmt(shared.clone(), stmt, env).await? {
                Flow::Normal => {}
                signal => return Ok(signal),
            }
        }
        Ok(Flow::Normal)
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
                let val = eval_expr(shared.clone(), value, env).await?;
                if let (Some(ann), Value::Tensor(t)) = (ty, &val) {
                    let expected_dims = resolve_ann_dims(ann, env);
                    enforce_tensor_dims(t, &expected_dims, &mut env.runtime_dims, &env.sig_dims)
                        .map_err(|e| e.with_span(*span))?;
                }
                env.define(name, val);
                Ok(Flow::Normal)
            }
            Stmt::Assign { target, value, span } => {
                let new_val = eval_expr(shared.clone(), value, env).await?;
                assign_to_target(shared, target, new_val, env, *span).await?;
                Ok(Flow::Normal)
            }
            Stmt::If {
                cond,
                then_block,
                else_branch,
                span,
            } => {
                let cond_val = eval_expr(shared.clone(), cond, env).await?;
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
                    let Value::Bool(keep_going) = eval_expr(shared.clone(), cond, env).await?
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
                    Some(e) => eval_expr(shared, e, env).await?,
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
                        if err.exit_code.is_some() {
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
            Stmt::ExprStmt(expr, _) => {
                eval_expr(shared, expr, env).await?;
                Ok(Flow::Normal)
            }
        }
    })
}

fn resolve_ann_dims(ann: &TypeAnn, _env: &Env) -> Vec<Dim> {
    match ann {
        TypeAnn::Tensor(dims, _) => dims
            .iter()
            .map(|d| match d {
                DimAnn::Lit(n, _) => Dim::Lit(*n),
                DimAnn::Sym(s, _) => Dim::Sym(s.clone()),
                DimAnn::Runtime(s, _) => Dim::Runtime(s.clone()),
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn value_to_map_key(val: Value, span: Span) -> Result<MapKey, RuntimeError> {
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

fn map_key_to_value(key: &MapKey) -> Value {
    match key {
        MapKey::Str(s) => Value::Str(Rc::new(s.clone())),
        MapKey::Int(n) => Value::Int(*n),
        MapKey::Bool(b) => Value::Bool(*b),
    }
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
                Value::Map(map_rc) => {
                    let key = value_to_map_key(idx_val, span)?;
                    Rc::make_mut(map_rc).insert(key, new_val);
                    Ok(())
                }
                _ => Err(
                    RuntimeError::new("runtime", "target assignment bukan list atau map")
                        .with_span(span),
                ),
            }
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
            let Value::Schema { name, fields } = container else {
                return Err(RuntimeError::new("runtime", "target assignment bukan schema").with_span(span));
            };
            let map = Rc::make_mut(fields);
            if !map.contains_key(field) {
                return Err(RuntimeError::new(
                    "runtime",
                    format!("schema '{}' tidak memiliki field '{}'", name, field),
                )
                .with_span(span));
            }
            map.insert(field.clone(), new_val);
            Ok(())
        }
    }
}

enum LValueStep {
    Index(Value),
    Field(String),
}

fn collect_lvalue_path<'a>(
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

fn navigate_mut<'a>(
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

fn eval_expr<'a>(
    shared: Rc<SharedState>,
    expr: &'a Expr,
    env: &'a mut Env,
) -> BoxFut<'a, Result<Value, RuntimeError>> {
    Box::pin(async move {
        match &expr.kind {
            ExprKind::IntLit(v) => Ok(Value::Int(*v)),
            ExprKind::FloatLit(v) => Ok(Value::Float(*v, None)),
            ExprKind::BoolLit(v) => Ok(Value::Bool(*v)),
            ExprKind::StrLit(s) => Ok(Value::Str(Rc::new(s.clone()))),
            ExprKind::Ident(name) => env.get(name).cloned().ok_or_else(|| {
                RuntimeError::new("runtime", format!("variabel '{}' tidak ditemukan", name))
                    .with_span(expr.span)
            }),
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
                let mut map = BTreeMap::new();
                for (fname, _, fexpr) in fields {
                    let fval = eval_expr(shared.clone(), fexpr, env).await?;
                    map.insert(fname.clone(), fval);
                }
                Ok(Value::Schema {
                    name: name.clone(),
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
                match (op, val) {
                    (UnaryOp::Neg, Value::Int(n)) => Ok(Value::Int(-n)),
                    (UnaryOp::Neg, Value::Float(f, gf)) => {
                        let mut tape = shared.tape.borrow_mut();
                        let out_g = tape.active_node(gf).map(|na| {
                            tape.record_scalar(TapeOp::ScalarNeg { a: Some(na) })
                        });
                        Ok(Value::Float(-f, out_g))
                    }
                    (UnaryOp::Neg, Value::Tensor(t)) => {
                        let mut out = t.neg();
                        let mut tape = shared.tape.borrow_mut();
                        if let Some(na) = tape.active_node(t.grad) {
                            let gref =
                                tape.record_tensor(out.shape.clone(), TapeOp::Neg { a: Some(na) });
                            out.grad = Some(gref);
                        }
                        Ok(Value::Tensor(Rc::new(out)))
                    }
                    (UnaryOp::Not, Value::Bool(b)) => Ok(Value::Bool(!b)),
                    _ => Err(RuntimeError::new("runtime", "operasi unary tidak valid")
                        .with_span(expr.span)),
                }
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
                match obj {
                    Value::Schema { name, fields } => fields.get(field).cloned().ok_or_else(|| {
                        RuntimeError::new(
                            "runtime",
                            format!("schema '{}' tidak memiliki field '{}'", name, field),
                        )
                        .with_span(expr.span)
                    }),
                    Value::Error { kind, message } => match field.as_str() {
                        "kind" => Ok(Value::Str(Rc::new(kind))),
                        "message" => Ok(Value::Str(Rc::new(message))),
                        _ => Err(RuntimeError::new(
                            "runtime",
                            format!("field error '{}' tidak dikenal", field),
                        )
                        .with_span(expr.span)),
                    },
                    Value::Request(req) => match field.as_str() {
                        "method" => Ok(Value::Str(Rc::new(req.method.clone()))),
                        "path" => Ok(Value::Str(Rc::new(req.path.clone()))),
                        "query" => Ok(Value::Str(Rc::new(req.query.clone()))),
                        "body" => Ok(Value::Str(Rc::new(req.body.clone()))),
                        _ => Err(RuntimeError::new(
                            "runtime",
                            format!("field Request '{}' tidak dikenal", field),
                        )
                        .with_span(expr.span)),
                    },
                    Value::Response(resp) => match field.as_str() {
                        "status" => Ok(Value::Int(resp.status)),
                        "body" => Ok(Value::Str(Rc::new(resp.body.clone()))),
                        "content_type" => Ok(Value::Str(Rc::new(resp.content_type.clone()))),
                        _ => Err(RuntimeError::new(
                            "runtime",
                            format!("field Response '{}' tidak dikenal", field),
                        )
                        .with_span(expr.span)),
                    },
                    Value::ProcResult(res) => match field.as_str() {
                        "status" => Ok(Value::Int(res.status)),
                        "stdout" => Ok(Value::Str(Rc::new(res.stdout.clone()))),
                        "stderr" => Ok(Value::Str(Rc::new(res.stderr.clone()))),
                        _ => Err(RuntimeError::new(
                            "runtime",
                            format!("field ProcResult '{}' tidak dikenal", field),
                        )
                        .with_span(expr.span)),
                    },
                    Value::Tensor(t) => {
                        if field == "shape" {
                            let dims = t.shape.iter().map(|&d| Value::Int(d as i64)).collect();
                            Ok(Value::List(Rc::new(dims)))
                        } else {
                            Err(RuntimeError::new(
                                "runtime",
                                format!("field tensor '{}' tidak dikenal", field),
                            )
                            .with_span(expr.span))
                        }
                    }
                    _ => Err(
                        RuntimeError::new("runtime", "akses field pada nilai tidak valid")
                            .with_span(expr.span),
                    ),
                }
            }
            ExprKind::Index { object, index } => {
                let obj = eval_expr(shared.clone(), object, env).await?;
                let idx_val = eval_expr(shared, index, env).await?;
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
                            .with_span(expr.span));
                        }
                        Ok(items[idx as usize].clone())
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
                            .with_span(expr.span));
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
                            .with_span(expr.span));
                        }
                        Ok(Value::float(t.data[idx as usize]))
                    }
                    (Value::Map(map), key_val) => {
                        let key = value_to_map_key(key_val, expr.span)?;
                        map.get(&key).cloned().ok_or_else(|| {
                            RuntimeError::new(
                                "runtime",
                                format!("kunci '{}' tidak ditemukan dalam map", key),
                            )
                            .with_span(expr.span)
                        })
                    }
                    _ => Err(RuntimeError::new("runtime", "indexing tidak valid").with_span(expr.span)),
                }
            }
            ExprKind::Spawn(inner) => {
                let ExprKind::Call { callee, args } = &inner.kind else {
                    return Err(RuntimeError::new("runtime", "spawn membutuhkan call")
                        .with_span(expr.span));
                };
                eval_spawn_call(shared, callee, args, env, inner.span).await
            }
            ExprKind::Call { callee, args } => {
                eval_call(shared, callee, args, env, expr.span).await
            }
        }
    })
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

fn eval_binary(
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
        (BinaryOp::Lt, Value::Str(a), Value::Str(b)) => Ok(Value::Bool(a < b)),
        (BinaryOp::LtEq, Value::Str(a), Value::Str(b)) => Ok(Value::Bool(a <= b)),
        (BinaryOp::Gt, Value::Str(a), Value::Str(b)) => Ok(Value::Bool(a > b)),
        (BinaryOp::GtEq, Value::Str(a), Value::Str(b)) => Ok(Value::Bool(a >= b)),
        _ => Err(RuntimeError::new("runtime", "operasi biner tidak valid")),
    }
}

async fn eval_spawn_call(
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
                        && ((ns_s == "llm" && method_s == "ask")
                            || (ns_s == "json" && method_s == "parse")
                            || (ns_s == "http" && method_s == "get_json")))
                        || (ns_s == "db" && method_s == "query" && i == 2)
                        || (ns_s == "db" && method_s == "query_params" && i == 3)
                        || (ns_s == "py" && method_s == "eval" && i == 1)
                        || (ns_s == "py" && method_s == "call" && i + 1 == args.len());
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

async fn eval_call(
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
                        _ => {}
                    }
                }

                let mut evaluated = Vec::with_capacity(args.len());
                let mut type_arg = None;
                for (i, a) in args.iter().enumerate() {
                    let is_type_arg = (i == 1
                        && ((ns == "llm" && field == "ask")
                            || (ns == "json" && field == "parse")
                            || (ns == "http" && field == "get_json")))
                        || (ns == "db" && field == "query" && i == 2)
                        || (ns == "db" && field == "query_params" && i == 3)
                        || (ns == "py" && field == "eval" && i == 1)
                        || (ns == "py" && field == "call" && i + 1 == args.len());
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

        // Method call on a value
        match field.as_str() {
            "push" => {
                let item_val = eval_expr(shared.clone(), &args[0], env).await?;
                let mut steps = Vec::new();
                let root_name = collect_lvalue_path(shared, object, env, &mut steps).await?;
                let root_slot = env.get_mut(&root_name).ok_or_else(|| {
                    RuntimeError::new("runtime", format!("variabel '{}' tidak ditemukan", root_name))
                        .with_span(span)
                })?;
                let container = navigate_mut(root_slot, &steps, span)?;
                let Value::List(list_rc) = container else {
                    return Err(RuntimeError::new("runtime", "target '.push' bukan list")
                        .with_span(span));
                };
                Rc::make_mut(list_rc).push(item_val);
                return Ok(Value::Void);
            }
            "len" => {
                let obj = eval_expr(shared, object, env).await?;
                return match obj {
                    Value::List(xs) => Ok(Value::Int(xs.len() as i64)),
                    Value::Map(m) => Ok(Value::Int(m.len() as i64)),
                    Value::Str(s) => Ok(Value::Int(s.chars().count() as i64)),
                    _ => Err(RuntimeError::new("runtime", "method '.len()' tidak valid")
                        .with_span(span)),
                };
            }
            "get" => {
                let obj = eval_expr(shared.clone(), object, env).await?;
                let key_val = eval_expr(shared.clone(), &args[0], env).await?;
                let default_val = eval_expr(shared, &args[1], env).await?;
                let Value::Map(m) = obj else {
                    return Err(RuntimeError::new("runtime", "method '.get()' hanya untuk map")
                        .with_span(span));
                };
                let key = value_to_map_key(key_val, span)?;
                return Ok(m.get(&key).cloned().unwrap_or(default_val));
            }
            "has" => {
                let obj = eval_expr(shared.clone(), object, env).await?;
                let key_val = eval_expr(shared, &args[0], env).await?;
                let Value::Map(m) = obj else {
                    return Err(RuntimeError::new("runtime", "method '.has()' hanya untuk map")
                        .with_span(span));
                };
                let key = value_to_map_key(key_val, span)?;
                return Ok(Value::Bool(m.contains_key(&key)));
            }
            "remove" => {
                let key_val = eval_expr(shared.clone(), &args[0], env).await?;
                let key = value_to_map_key(key_val, span)?;
                let mut steps = Vec::new();
                let root_name = collect_lvalue_path(shared, object, env, &mut steps).await?;
                let root_slot = env.get_mut(&root_name).ok_or_else(|| {
                    RuntimeError::new("runtime", format!("variabel '{}' tidak ditemukan", root_name))
                        .with_span(span)
                })?;
                let container = navigate_mut(root_slot, &steps, span)?;
                let Value::Map(map_rc) = container else {
                    return Err(
                        RuntimeError::new("runtime", "target '.remove()' bukan map")
                            .with_span(span),
                    );
                };
                let removed = Rc::make_mut(map_rc).remove(&key).is_some();
                return Ok(Value::Bool(removed));
            }
            "keys" => {
                let obj = eval_expr(shared, object, env).await?;
                let Value::Map(m) = obj else {
                    return Err(RuntimeError::new("runtime", "method '.keys()' hanya untuk map")
                        .with_span(span));
                };
                return Ok(Value::List(Rc::new(
                    m.keys().map(map_key_to_value).collect(),
                )));
            }
            "values" => {
                let obj = eval_expr(shared, object, env).await?;
                let Value::Map(m) = obj else {
                    return Err(RuntimeError::new("runtime", "method '.values()' hanya untuk map")
                        .with_span(span));
                };
                return Ok(Value::List(Rc::new(m.values().cloned().collect())));
            }
            "header" => {
                let obj = eval_expr(shared.clone(), object, env).await?;
                let hname = eval_expr(shared, &args[0], env).await?;
                return match (obj, hname) {
                    (Value::Request(req), Value::Str(name)) => {
                        let key = name.to_ascii_lowercase();
                        let val = req.headers.get(&key).cloned().unwrap_or_default();
                        Ok(Value::Str(Rc::new(val)))
                    }
                    _ => Err(
                        RuntimeError::new("runtime", "method '.header()' hanya untuk Request")
                            .with_span(span),
                    ),
                };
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

    let ExprKind::Ident(fn_name) = &callee.kind else {
        return Err(RuntimeError::new("runtime", "target pemanggilan tidak valid").with_span(span));
    };

    let mut arg_vals = Vec::with_capacity(args.len());
    for arg in args {
        arg_vals.push(eval_expr(shared.clone(), arg, env).await?);
    }

    match fn_name.as_str() {
        "print" => {
            shared.output.borrow_mut().write_line(&format!("{}", arg_vals[0]));
            Ok(Value::Void)
        }
        "len" => match &arg_vals[0] {
            Value::List(xs) => Ok(Value::Int(xs.len() as i64)),
            Value::Map(m) => Ok(Value::Int(m.len() as i64)),
            Value::Str(s) => Ok(Value::Int(s.chars().count() as i64)),
            _ => Err(
                RuntimeError::new("runtime", "len mengharapkan list, map, atau str")
                    .with_span(span),
            ),
        },
        "str" => Ok(Value::Str(Rc::new(format!("{}", arg_vals[0])))),
        "int" => match &arg_vals[0] {
            Value::Int(n) => Ok(Value::Int(*n)),
            Value::Float(f, _) => Ok(Value::Int(*f as i64)),
            Value::Bool(b) => Ok(Value::Int(if *b { 1 } else { 0 })),
            Value::Str(s) => s.trim().parse::<i64>().map(Value::Int).map_err(|_| {
                RuntimeError::new("runtime", format!("gagal mengonversi string '{}' ke i64", s))
                    .with_span(span)
            }),
            _ => Err(RuntimeError::new("runtime", "konversi int gagal").with_span(span)),
        },
        "float" => match &arg_vals[0] {
            Value::Float(f, _) => Ok(Value::Float(*f, None)),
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
        "append" => {
            let mut it = arg_vals.into_iter();
            let (Some(Value::List(mut list_rc)), Some(item)) = (it.next(), it.next()) else {
                return Err(RuntimeError::new("runtime", "argumen append tidak valid").with_span(span));
            };
            Rc::make_mut(&mut list_rc).push(item);
            Ok(Value::List(list_rc))
        }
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
            let tensor = match fn_name.as_str() {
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
            let mut out = match fn_name.as_str() {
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
                let op = match fn_name.as_str() {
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
                Ok(Value::float(n))
            } else {
                let out = t.l2_norm_rows().map_err(|e| e.with_span(span))?;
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
            let out = x.rmsnorm(w, *eps).map_err(|e| e.with_span(span))?;
            Ok(Value::Tensor(Rc::new(out)))
        }
        "embed" => {
            let (Value::Tensor(tbl), Value::Int(id)) = (&arg_vals[0], &arg_vals[1]) else {
                return Err(
                    RuntimeError::new("runtime", "embed mengharapkan (tensor, i64)")
                        .with_span(span),
                );
            };
            let out = tbl.embed(*id).map_err(|e| e.with_span(span))?;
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
            let out = q.causal_attention(k, v).map_err(|e| e.with_span(span))?;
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
        _ => call_user_fn(shared, fn_name, arg_vals, span).await,
    }
}

#[allow(clippy::too_many_arguments)]
async fn call_namespace_eval(
    shared: Rc<SharedState>,
    ns: &str,
    method: &str,
    args: Vec<Value>,
    type_arg: Option<Type>,
    runtime_dims: &mut HashMap<String, usize>,
    sig_dims: &HashMap<String, usize>,
    span: Span,
) -> Result<Value, RuntimeError> {
    match (ns, method) {
        ("llm", "ask") => {
            let Value::Str(prompt) = &args[0] else {
                return Err(RuntimeError::new("llm", "prompt harus string").with_span(span));
            };
            match type_arg {
                None => {
                    let txt = shared
                        .client
                        .llm_ask_text(prompt)
                        .await
                        .map_err(|e| e.with_span(span))?;
                    Ok(Value::Str(Rc::new(txt)))
                }
                Some(Type::Schema(sname)) => shared
                    .client
                    .llm_ask_schema(prompt, &sname, &shared.schemas)
                    .await
                    .map_err(|e| e.with_span(span)),
                _ => Err(RuntimeError::new("llm", "target schema llm.ask tidak valid")
                    .with_span(span)),
            }
        }
        ("llm", "embed") => {
            let Value::List(items) = &args[0] else {
                return Err(RuntimeError::new("llm", "argumen llm.embed harus list[str]")
                    .with_span(span));
            };
            let mut texts = Vec::with_capacity(items.len());
            for item in items.iter() {
                let Value::Str(s) = item else {
                    return Err(RuntimeError::new("llm", "elemen llm.embed harus str")
                        .with_span(span));
                };
                texts.push(s.as_str().to_string());
            }
            let tensor = shared
                .client
                .llm_embed(&texts)
                .await
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Tensor(Rc::new(tensor)))
        }
        ("llm", "embed_one") => {
            let Value::Str(text) = &args[0] else {
                return Err(RuntimeError::new("llm", "argumen llm.embed_one harus str")
                    .with_span(span));
            };
            let tensor = shared
                .client
                .llm_embed_one(text)
                .await
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Tensor(Rc::new(tensor)))
        }
        ("json", "parse") => {
            let Value::Str(raw) = &args[0] else {
                return Err(RuntimeError::new("json", "argumen json.parse harus str")
                    .with_span(span));
            };
            let target_ty = type_arg.ok_or_else(|| {
                RuntimeError::new("json", "target tipe json.parse tidak ditemukan").with_span(span)
            })?;
            let parsed: serde_json::Value = serde_json::from_str(raw).map_err(|e| {
                RuntimeError::new("json", format!("gagal parse JSON: {}", e)).with_span(span)
            })?;
            json_value_to_mora_value(&parsed, &target_ty, &shared.schemas, runtime_dims, sig_dims)
                .map_err(|e| e.with_span(span))
        }
        ("json", "stringify") => {
            let json_val = mora_value_to_json_value(&args[0]).map_err(|e| e.with_span(span))?;
            let text = serde_json::to_string(&json_val).map_err(|e| {
                RuntimeError::new("json", format!("gagal serialisasi JSON: {}", e)).with_span(span)
            })?;
            Ok(Value::Str(Rc::new(text)))
        }
        ("http", "get") => {
            let Value::Str(url) = &args[0] else {
                return Err(RuntimeError::new("http", "URL http.get harus str").with_span(span));
            };
            let text = shared
                .client
                .http_get(url)
                .await
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Str(Rc::new(text)))
        }
        ("http", "post") => {
            let (Value::Str(url), Value::Str(body)) = (&args[0], &args[1]) else {
                return Err(
                    RuntimeError::new("http", "URL dan body http.post harus str").with_span(span),
                );
            };
            let text = shared
                .client
                .http_post(url, body)
                .await
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Str(Rc::new(text)))
        }
        ("http", "get_json") => {
            let Value::Str(url) = &args[0] else {
                return Err(
                    RuntimeError::new("http", "URL http.get_json harus str").with_span(span)
                );
            };
            let target_ty = type_arg.ok_or_else(|| {
                RuntimeError::new("json", "target tipe http.get_json tidak ditemukan")
                    .with_span(span)
            })?;
            let text = shared
                .client
                .http_get(url)
                .await
                .map_err(|e| e.with_span(span))?;
            let parsed: serde_json::Value = serde_json::from_str(&text).map_err(|e| {
                RuntimeError::new("json", format!("gagal parse JSON dari {}: {}", url, e))
                    .with_span(span)
            })?;
            json_value_to_mora_value(&parsed, &target_ty, &shared.schemas, runtime_dims, sig_dims)
                .map_err(|e| e.with_span(span))
        }
        ("http", "text") => {
            let (Value::Int(status), Value::Str(body)) = (&args[0], &args[1]) else {
                return Err(
                    RuntimeError::new("http", "argumen http.text harus (i64, str)")
                        .with_span(span),
                );
            };
            Ok(Value::Response(Rc::new(HttpResponse {
                status: *status,
                content_type: "text/plain; charset=utf-8".to_string(),
                body: body.as_str().to_string(),
            })))
        }
        ("http", "json") => {
            let Value::Int(status) = &args[0] else {
                return Err(RuntimeError::new("http", "status http.json harus i64").with_span(span));
            };
            let jval = mora_value_to_json_value(&args[1]).map_err(|e| e.with_span(span))?;
            let body = serde_json::to_string(&jval).map_err(|e| {
                RuntimeError::new("json", format!("gagal serialisasi JSON http.json: {}", e))
                    .with_span(span)
            })?;
            Ok(Value::Response(Rc::new(HttpResponse {
                status: *status,
                content_type: "application/json".to_string(),
                body,
            })))
        }
        ("http", "response") => {
            let (Value::Int(status), Value::Str(content_type), Value::Str(body)) =
                (&args[0], &args[1], &args[2])
            else {
                return Err(RuntimeError::new(
                    "http",
                    "argumen http.response harus (i64, str, str)",
                )
                .with_span(span));
            };
            Ok(Value::Response(Rc::new(HttpResponse {
                status: *status,
                content_type: content_type.as_str().to_string(),
                body: body.as_str().to_string(),
            })))
        }
        ("env", "get") => {
            let Value::Str(key) = &args[0] else {
                return Err(RuntimeError::new("runtime", "nama env var harus str").with_span(span));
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
        ("env", "get_or") => {
            let (Value::Str(key), Value::Str(default)) = (&args[0], &args[1]) else {
                return Err(
                    RuntimeError::new("runtime", "argumen env.get_or harus str").with_span(span)
                );
            };
            let val = std::env::var(key.as_str()).unwrap_or_else(|_| default.as_str().to_string());
            Ok(Value::Str(Rc::new(val)))
        }
        ("gguf", "meta") => {
            let (Value::Str(path), Value::Str(key)) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new("runtime", "argumen gguf.meta harus (str, str)")
                    .with_span(span));
            };
            let file = crate::gguf::GgufFile::open(path.as_str()).map_err(|e| e.with_span(span))?;
            let val = file.meta_string(key.as_str()).map_err(|e| e.with_span(span))?;
            Ok(Value::Str(Rc::new(val)))
        }
        ("gguf", "tensors") => {
            let Value::Str(path) = &args[0] else {
                return Err(RuntimeError::new("runtime", "path gguf.tensors harus str")
                    .with_span(span));
            };
            let file = crate::gguf::GgufFile::open(path.as_str()).map_err(|e| e.with_span(span))?;
            let names = file
                .tensor_names()
                .into_iter()
                .map(|n| Value::Str(Rc::new(n)))
                .collect();
            Ok(Value::List(Rc::new(names)))
        }
        ("gguf", "load") => {
            let (Value::Str(path), Value::Str(name)) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new("runtime", "argumen gguf.load harus (str, str)")
                    .with_span(span));
            };
            let file = crate::gguf::GgufFile::open(path.as_str()).map_err(|e| e.with_span(span))?;
            let tensor = file.load_tensor(name.as_str()).map_err(|e| e.with_span(span))?;
            Ok(Value::Tensor(Rc::new(tensor)))
        }
        ("gguf", "set_meta") => {
            let (Value::Str(path), Value::Str(key), Value::Str(value)) =
                (&args[0], &args[1], &args[2])
            else {
                return Err(
                    RuntimeError::new("runtime", "argumen gguf.set_meta harus (str, str, str)")
                        .with_span(span),
                );
            };
            crate::gguf::set_meta_upsert(
                std::path::Path::new(path.as_str()),
                key.as_str(),
                value.as_str(),
            )
            .map_err(|e| e.with_span(span))?;
            Ok(Value::Void)
        }
        ("gguf", "save") => {
            let (Value::Str(path), Value::Str(name), Value::Tensor(t)) =
                (&args[0], &args[1], &args[2])
            else {
                return Err(RuntimeError::new(
                    "runtime",
                    "argumen gguf.save harus (str, str, tensor, [quant])",
                )
                .with_span(span));
            };
            let quant = if let Some(qval) = args.get(3) {
                let Value::Str(qs) = qval else {
                    return Err(RuntimeError::new("runtime", "quant gguf.save harus str")
                        .with_span(span));
                };
                crate::gguf::GgmlType::from_str_name(qs.as_str()).map_err(|e| e.with_span(span))?
            } else {
                crate::gguf::GgmlType::F32
            };
            crate::gguf::save_tensor_upsert(
                std::path::Path::new(path.as_str()),
                name.as_str(),
                t.as_ref(),
                quant,
            )
            .map_err(|e| e.with_span(span))?;
            Ok(Value::Void)
        }
        ("fs", "read") => {
            let Value::Str(path) = &args[0] else {
                return Err(RuntimeError::new("runtime", "path fs.read harus str").with_span(span));
            };
            std::fs::read_to_string(path.as_str())
                .map(|s| Value::Str(Rc::new(s)))
                .map_err(|e| {
                    RuntimeError::new(
                        "runtime",
                        format!("gagal membaca file '{}': {}", path, e),
                    )
                    .with_span(span)
                })
        }
        ("fs", "write") => {
            let (Value::Str(path), Value::Str(content)) = (&args[0], &args[1]) else {
                return Err(
                    RuntimeError::new("runtime", "argumen fs.write harus (str, str)")
                        .with_span(span),
                );
            };
            let p = std::path::Path::new(path.as_str());
            if let Some(parent) = p.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent).map_err(|e| {
                        RuntimeError::new(
                            "runtime",
                            format!("gagal membuat direktori '{}': {}", parent.display(), e),
                        )
                        .with_span(span)
                    })?;
                }
            }
            std::fs::write(p, content.as_str()).map_err(|e| {
                RuntimeError::new("runtime", format!("gagal menulis file '{}': {}", path, e))
                    .with_span(span)
            })?;
            Ok(Value::Void)
        }
        ("fs", "exists") => {
            let Value::Str(path) = &args[0] else {
                return Err(RuntimeError::new("runtime", "path fs.exists harus str").with_span(span));
            };
            Ok(Value::Bool(std::path::Path::new(path.as_str()).exists()))
        }
        ("fs", "list_dir") => {
            let Value::Str(path) = &args[0] else {
                return Err(RuntimeError::new("runtime", "path fs.list_dir harus str").with_span(span));
            };
            let entries = std::fs::read_dir(path.as_str()).map_err(|e| {
                RuntimeError::new(
                    "runtime",
                    format!("gagal membaca direktori '{}': {}", path, e),
                )
                .with_span(span)
            })?;
            let mut names = Vec::new();
            for entry in entries {
                let entry = entry.map_err(|e| {
                    RuntimeError::new(
                        "runtime",
                        format!("gagal membaca entri direktori '{}': {}", path, e),
                    )
                    .with_span(span)
                })?;
                names.push(entry.file_name().to_string_lossy().into_owned());
            }
            names.sort();
            Ok(Value::List(Rc::new(
                names.into_iter().map(|s| Value::Str(Rc::new(s))).collect(),
            )))
        }
        ("fs", "mkdir") => {
            let Value::Str(path) = &args[0] else {
                return Err(RuntimeError::new("runtime", "path fs.mkdir harus str").with_span(span));
            };
            std::fs::create_dir_all(path.as_str()).map_err(|e| {
                RuntimeError::new(
                    "runtime",
                    format!("gagal membuat direktori '{}': {}", path, e),
                )
                .with_span(span)
            })?;
            Ok(Value::Void)
        }
        ("fs", "remove") => {
            let Value::Str(path) = &args[0] else {
                return Err(RuntimeError::new("runtime", "path fs.remove harus str").with_span(span));
            };
            let p = std::path::Path::new(path.as_str());
            let res = if p.is_dir() {
                std::fs::remove_dir_all(p)
            } else {
                std::fs::remove_file(p)
            };
            res.map_err(|e| {
                RuntimeError::new("runtime", format!("gagal menghapus '{}': {}", path, e))
                    .with_span(span)
            })?;
            Ok(Value::Void)
        }
        ("fs", "is_dir") => {
            let Value::Str(path) = &args[0] else {
                return Err(RuntimeError::new("runtime", "path fs.is_dir harus str").with_span(span));
            };
            Ok(Value::Bool(std::path::Path::new(path.as_str()).is_dir()))
        }
        ("str", "split") => {
            let (Value::Str(text), Value::Str(sep)) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new("runtime", "argumen str.split harus (str, str)").with_span(span));
            };
            let parts: Vec<Value> = if sep.is_empty() {
                text.chars()
                    .map(|c| Value::Str(Rc::new(c.to_string())))
                    .collect()
            } else {
                text.split(sep.as_str())
                    .map(|p| Value::Str(Rc::new(p.to_string())))
                    .collect()
            };
            Ok(Value::List(Rc::new(parts)))
        }
        ("str", "contains") => {
            let (Value::Str(text), Value::Str(pat)) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new("runtime", "argumen str.contains harus (str, str)").with_span(span));
            };
            Ok(Value::Bool(text.contains(pat.as_str())))
        }
        ("str", "starts_with") => {
            let (Value::Str(text), Value::Str(pat)) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new("runtime", "argumen str.starts_with harus (str, str)").with_span(span));
            };
            Ok(Value::Bool(text.starts_with(pat.as_str())))
        }
        ("str", "ends_with") => {
            let (Value::Str(text), Value::Str(pat)) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new("runtime", "argumen str.ends_with harus (str, str)").with_span(span));
            };
            Ok(Value::Bool(text.ends_with(pat.as_str())))
        }
        ("str", "lower") => {
            let Value::Str(text) = &args[0] else {
                return Err(RuntimeError::new("runtime", "argumen str.lower harus str").with_span(span));
            };
            Ok(Value::Str(Rc::new(text.to_lowercase())))
        }
        ("str", "upper") => {
            let Value::Str(text) = &args[0] else {
                return Err(RuntimeError::new("runtime", "argumen str.upper harus str").with_span(span));
            };
            Ok(Value::Str(Rc::new(text.to_uppercase())))
        }
        ("str", "trim") => {
            let Value::Str(text) = &args[0] else {
                return Err(RuntimeError::new("runtime", "argumen str.trim harus str").with_span(span));
            };
            Ok(Value::Str(Rc::new(text.trim().to_string())))
        }
        ("str", "replace") => {
            let (Value::Str(text), Value::Str(from), Value::Str(to)) =
                (&args[0], &args[1], &args[2])
            else {
                return Err(RuntimeError::new("runtime", "argumen str.replace harus (str, str, str)").with_span(span));
            };
            Ok(Value::Str(Rc::new(text.replace(from.as_str(), to.as_str()))))
        }
        ("str", "slice") => {
            let (Value::Str(text), Value::Int(start), Value::Int(end)) =
                (&args[0], &args[1], &args[2])
            else {
                return Err(RuntimeError::new("runtime", "argumen str.slice harus (str, i64, i64)").with_span(span));
            };
            if *start < 0 || *end < *start {
                return Err(RuntimeError::new(
                    "runtime",
                    format!("rentang str.slice tidak valid: start={}, end={}", start, end),
                )
                .with_span(span));
            }
            let chars: Vec<char> = text.chars().collect();
            let st = (*start as usize).min(chars.len());
            let en = (*end as usize).min(chars.len());
            let sliced: String = chars[st..en].iter().collect();
            Ok(Value::Str(Rc::new(sliced)))
        }
        ("str", "join") => {
            let (items, Value::Str(sep)) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new("runtime", "argumen str.join harus (list[str], str)").with_span(span));
            };
            let parts = extract_str_list(items, "str.join", span)?;
            Ok(Value::Str(Rc::new(parts.join(sep.as_str()))))
        }
        ("str", "byte_at") => {
            let (Value::Str(text), Value::Int(idx)) = (&args[0], &args[1]) else {
                return Err(
                    RuntimeError::new("runtime", "argumen str.byte_at harus (str, i64)")
                        .with_span(span),
                );
            };
            let bytes = text.as_bytes();
            if *idx < 0 || (*idx as usize) >= bytes.len() {
                return Err(RuntimeError::new(
                    "runtime",
                    format!(
                        "indeks byte {} di luar batas untuk panjang byte {}",
                        idx,
                        bytes.len()
                    ),
                )
                .with_span(span));
            }
            Ok(Value::Int(bytes[*idx as usize] as i64))
        }
        ("str", "from_byte") => {
            let Value::Int(b) = &args[0] else {
                return Err(
                    RuntimeError::new("runtime", "argumen str.from_byte harus i64")
                        .with_span(span),
                );
            };
            if *b < 0 || *b > 127 {
                return Err(RuntimeError::new(
                    "runtime",
                    format!(
                        "argumen str.from_byte {} harus byte UTF-8 tunggal 0..=127",
                        b
                    ),
                )
                .with_span(span));
            }
            Ok(Value::Str(Rc::new(String::from((*b as u8) as char))))
        }
        ("os", "args") => {
            let items = shared
                .cli_args
                .iter()
                .map(|s| Value::Str(Rc::new(s.clone())))
                .collect();
            Ok(Value::List(Rc::new(items)))
        }
        ("os", "exit") => {
            let Value::Int(code) = &args[0] else {
                return Err(
                    RuntimeError::new("runtime", "argumen os.exit harus i64").with_span(span),
                );
            };
            Err(RuntimeError::exit(*code as i32))
        }
        ("proc", "run") => {
            let (Value::Str(cmd), args_val) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new(
                    "proc",
                    "argumen proc.run harus (str, list[str], [map[str, str]])",
                )
                .with_span(span));
            };
            let cmd_args = extract_str_list(args_val, "proc.run", span)?;
            let mut command = std::process::Command::new(cmd.as_str());
            command.args(&cmd_args);
            if args.len() == 3 {
                let Value::Map(env_map) = &args[2] else {
                    return Err(RuntimeError::new(
                        "proc",
                        "argumen env proc.run harus map[str, str]",
                    )
                    .with_span(span));
                };
                for (k, v) in env_map.iter() {
                    let (MapKey::Str(k_str), Value::Str(v_str)) = (k, v) else {
                        return Err(RuntimeError::new(
                            "proc",
                            "env proc.run harus map[str, str]",
                        )
                        .with_span(span));
                    };
                    command.env(k_str, v_str.as_str());
                }
            }
            let out = command.output().map_err(|e| {
                RuntimeError::new("proc", format!("gagal menjalankan '{}': {}", cmd, e))
                    .with_span(span)
            })?;
            Ok(Value::ProcResult(Rc::new(ProcOutput {
                status: out.status.code().unwrap_or(-1) as i64,
                stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
            })))
        }
        ("time", "now_ms") => {
            let ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            Ok(Value::Int(ms))
        }
        ("time", "sleep_ms") => {
            let Value::Int(ms) = &args[0] else {
                return Err(RuntimeError::new("runtime", "argumen time.sleep_ms harus i64").with_span(span));
            };
            if *ms < 0 {
                return Err(
                    RuntimeError::new("runtime", format!("durasi time.sleep_ms negatif: {}", ms))
                        .with_span(span),
                );
            }
            tokio::time::sleep(std::time::Duration::from_millis(*ms as u64)).await;
            Ok(Value::Void)
        }
        ("io", "eprint") => {
            eprintln!("{}", args[0]);
            Ok(Value::Void)
        }
        ("io", "read_line") => {
            let mut line = String::new();
            let stdin = std::io::stdin();
            let mut lock = stdin.lock();
            std::io::BufRead::read_line(&mut lock, &mut line).map_err(|e| {
                RuntimeError::new("runtime", format!("gagal membaca stdin io.read_line: {}", e))
                    .with_span(span)
            })?;
            while line.ends_with('\n') || line.ends_with('\r') {
                line.pop();
            }
            Ok(Value::Str(Rc::new(line)))
        }
        ("db", "exec") => {
            let (Value::Str(path), Value::Str(sql)) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new("db", "argumen db.exec harus (str, str)").with_span(span));
            };
            let n = shared
                .db_pool
                .borrow_mut()
                .exec(path.as_str(), sql.as_str())
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Int(n))
        }
        ("db", "exec_params") => {
            let (Value::Str(path), Value::Str(sql), pval) = (&args[0], &args[1], &args[2]) else {
                return Err(
                    RuntimeError::new("db", "argumen db.exec_params harus (str, str, list[str])")
                        .with_span(span),
                );
            };
            let params = extract_str_list(pval, "db.exec_params", span)?;
            let n = shared
                .db_pool
                .borrow_mut()
                .exec_params(path.as_str(), sql.as_str(), &params)
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Int(n))
        }
        ("db", "query") => {
            let (Value::Str(path), Value::Str(sql)) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new("db", "argumen db.query harus (str, str, Schema)").with_span(span));
            };
            let Some(Type::Schema(schema_name)) = type_arg else {
                return Err(RuntimeError::new("db", "target schema db.query tidak ditemukan").with_span(span));
            };
            shared
                .db_pool
                .borrow_mut()
                .query_schema(path.as_str(), sql.as_str(), &[], &schema_name, &shared.schemas)
                .map_err(|e| e.with_span(span))
        }
        ("db", "query_params") => {
            let (Value::Str(path), Value::Str(sql), pval) = (&args[0], &args[1], &args[2]) else {
                return Err(RuntimeError::new(
                    "db",
                    "argumen db.query_params harus (str, str, list[str], Schema)",
                )
                .with_span(span));
            };
            let params = extract_str_list(pval, "db.query_params", span)?;
            let Some(Type::Schema(schema_name)) = type_arg else {
                return Err(
                    RuntimeError::new("db", "target schema db.query_params tidak ditemukan")
                        .with_span(span),
                );
            };
            shared
                .db_pool
                .borrow_mut()
                .query_schema(path.as_str(), sql.as_str(), &params, &schema_name, &shared.schemas)
                .map_err(|e| e.with_span(span))
        }
        ("db", "put_vec") => {
            let (Value::Str(path), Value::Str(table), Value::Str(key), Value::Tensor(vec)) =
                (&args[0], &args[1], &args[2], &args[3])
            else {
                return Err(RuntimeError::new(
                    "db",
                    "argumen db.put_vec harus (str, str, str, tensor)",
                )
                .with_span(span));
            };
            shared
                .db_pool
                .borrow_mut()
                .put_vec(path.as_str(), table.as_str(), key.as_str(), vec)
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Void)
        }
        ("db", "get_vec") => {
            let (Value::Str(path), Value::Str(table), Value::Str(key)) =
                (&args[0], &args[1], &args[2])
            else {
                return Err(
                    RuntimeError::new("db", "argumen db.get_vec harus (str, str, str)")
                        .with_span(span),
                );
            };
            let t = shared
                .db_pool
                .borrow_mut()
                .get_vec(path.as_str(), table.as_str(), key.as_str())
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Tensor(Rc::new(t)))
        }
        ("db", "load_vecs") => {
            let (Value::Str(path), Value::Str(table)) = (&args[0], &args[1]) else {
                return Err(
                    RuntimeError::new("db", "argumen db.load_vecs harus (str, str)")
                        .with_span(span),
                );
            };
            let mat = shared
                .db_pool
                .borrow_mut()
                .load_vecs(path.as_str(), table.as_str())
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Tensor(Rc::new(mat)))
        }
        ("db", "vec_keys") => {
            let (Value::Str(path), Value::Str(table)) = (&args[0], &args[1]) else {
                return Err(
                    RuntimeError::new("db", "argumen db.vec_keys harus (str, str)")
                        .with_span(span),
                );
            };
            let keys = shared
                .db_pool
                .borrow_mut()
                .vec_keys(path.as_str(), table.as_str())
                .map_err(|e| e.with_span(span))?;
            Ok(Value::List(Rc::new(
                keys.into_iter().map(|s| Value::Str(Rc::new(s))).collect(),
            )))
        }
        ("db", "delete_vec") => {
            let (Value::Str(path), Value::Str(table), Value::Str(key)) =
                (&args[0], &args[1], &args[2])
            else {
                return Err(RuntimeError::new(
                    "db",
                    "argumen db.delete_vec harus (str, str, str)",
                )
                .with_span(span));
            };
            let deleted = shared
                .db_pool
                .borrow_mut()
                .delete_vec(path.as_str(), table.as_str(), key.as_str())
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Bool(deleted))
        }
        ("autograd", "reset") => {
            shared.tape.borrow_mut().reset();
            Ok(Value::Void)
        }
        ("autograd", "track") => {
            let Value::Tensor(t) = &args[0] else {
                return Err(RuntimeError::new("autograd", "autograd.track mengharapkan tensor")
                    .with_span(span));
            };
            let tracked = shared.tape.borrow_mut().track_tensor(t);
            Ok(Value::Tensor(Rc::new(tracked)))
        }
        ("autograd", "detach") => {
            let Value::Tensor(t) = &args[0] else {
                return Err(RuntimeError::new("autograd", "autograd.detach mengharapkan tensor")
                    .with_span(span));
            };
            Ok(Value::Tensor(Rc::new(t.detached())))
        }
        ("autograd", "backward") => {
            let Value::Float(_, gopt) = &args[0] else {
                return Err(RuntimeError::new("autograd", "autograd.backward mengharapkan f32")
                    .with_span(span));
            };
            let Some(gref) = *gopt else {
                return Err(RuntimeError::new(
                    "autograd",
                    "nilai loss tidak terhubung ke graf autograd (gunakan autograd.track pada parameter)",
                )
                .with_span(span));
            };
            shared
                .tape
                .borrow_mut()
                .backward_scalar(gref)
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Void)
        }
        ("autograd", "grad") => {
            let Value::Tensor(t) = &args[0] else {
                return Err(RuntimeError::new("autograd", "autograd.grad mengharapkan tensor")
                    .with_span(span));
            };
            let g = shared
                .tape
                .borrow()
                .get_tensor_grad(t)
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Tensor(Rc::new(g)))
        }
        ("py", "eval") => {
            let Value::Str(expr) = &args[0] else {
                return Err(RuntimeError::new("python", "ekspresi py.eval harus str").with_span(span));
            };
            let target_ty = type_arg.ok_or_else(|| {
                RuntimeError::new("python", "target tipe py.eval tidak ditemukan").with_span(span)
            })?;
            let jval = {
                let mut slot = shared.py_bridge.borrow_mut();
                let bridge = match slot.as_mut() {
                    Some(b) => b,
                    None => slot.insert(PythonBridge::spawn().map_err(|e| e.with_span(span))?),
                };
                bridge.eval_json(expr.as_str()).map_err(|e| e.with_span(span))?
            };
            json_value_to_mora_value(&jval, &target_ty, &shared.schemas, runtime_dims, sig_dims)
                .map_err(|e| e.with_span(span))
        }
        ("py", "call") => {
            let (Value::Str(module), Value::Str(func)) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new("python", "module dan func py.call harus str")
                    .with_span(span));
            };
            let target_ty = type_arg.ok_or_else(|| {
                RuntimeError::new("python", "target tipe py.call tidak ditemukan").with_span(span)
            })?;
            let py_arg = if args.len() >= 3 {
                Some(mora_value_to_json_value(&args[2]).map_err(|e| e.with_span(span))?)
            } else {
                None
            };
            let jval = {
                let mut slot = shared.py_bridge.borrow_mut();
                let bridge = match slot.as_mut() {
                    Some(b) => b,
                    None => slot.insert(PythonBridge::spawn().map_err(|e| e.with_span(span))?),
                };
                bridge
                    .call_json(module.as_str(), func.as_str(), py_arg.as_ref())
                    .map_err(|e| e.with_span(span))?
            };
            json_value_to_mora_value(&jval, &target_ty, &shared.schemas, runtime_dims, sig_dims)
                .map_err(|e| e.with_span(span))
        }
        _ => Err(
            RuntimeError::new("runtime", format!("fungsi '{}.{}' tidak dikenal", ns, method))
                .with_span(span),
        ),
    }
}

fn extract_str_list(val: &Value, fn_label: &str, span: Span) -> Result<Vec<String>, RuntimeError> {
    let Value::List(items) = val else {
        return Err(
            RuntimeError::new("runtime", format!("argumen '{}' harus list[str]", fn_label))
                .with_span(span),
        );
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items.iter() {
        let Value::Str(s) = item else {
            return Err(RuntimeError::new(
                "runtime",
                format!("elemen list pada '{}' harus str", fn_label),
            )
            .with_span(span));
        };
        out.push(s.as_str().to_string());
    }
    Ok(out)
}

async fn eval_llm_stream_args(
    shared: Rc<SharedState>,
    args: &[Expr],
    env: &mut Env,
    span: Span,
) -> Result<(String, Option<String>), RuntimeError> {
    let Value::Str(prompt) = eval_expr(shared, &args[0], env).await? else {
        return Err(RuntimeError::new("llm", "prompt llm.stream harus str").with_span(span));
    };
    let handler_name = if args.len() == 2 {
        let ExprKind::Ident(cb_name) = &args[1].kind else {
            return Err(RuntimeError::new(
                "llm",
                "argumen kedua llm.stream harus berupa nama fungsi callback",
            )
            .with_span(span));
        };
        Some(cb_name.clone())
    } else {
        None
    };
    Ok((prompt.as_str().to_string(), handler_name))
}

async fn run_llm_stream(
    shared: Rc<SharedState>,
    prompt: String,
    handler_name: Option<String>,
    span: Span,
) -> Result<Value, RuntimeError> {
    let sh_cb = shared.clone();
    let full = shared
        .client
        .llm_stream(&prompt, move |delta| {
            let sh = sh_cb.clone();
            let cb_opt = handler_name.clone();
            async move {
                match cb_opt {
                    Some(cb_name) => {
                        call_user_fn(sh, &cb_name, vec![Value::Str(Rc::new(delta))], span).await?;
                    }
                    None => {
                        sh.output.borrow_mut().write_chunk(&delta);
                    }
                }
                Ok(())
            }
        })
        .await
        .map_err(|e| e.with_span(span))?;
    Ok(Value::Str(Rc::new(full)))
}

pub(crate) fn resolve_http_workers(
    explicit: Option<i64>,
    err_kind: &'static str,
    span: Span,
) -> Result<usize, RuntimeError> {
    let raw = match explicit {
        Some(w) => w,
        None => match std::env::var("MORA_HTTP_WORKERS") {
            Ok(s) if !s.trim().is_empty() => s.trim().parse::<i64>().map_err(|_| {
                RuntimeError::new(
                    err_kind,
                    format!("MORA_HTTP_WORKERS tidak valid: '{}'", s.trim()),
                )
                .with_span(span)
            })?,
            _ => 1,
        },
    };
    if raw <= 0 {
        return Err(RuntimeError::new(
            err_kind,
            format!("jumlah HTTP worker harus >= 1, ditemukan {}", raw),
        )
        .with_span(span));
    }
    Ok((raw as usize).min(32))
}

pub(crate) async fn dispatch_http_workers<F>(
    listener: tokio::net::TcpListener,
    workers: usize,
    tpl: WorkerTemplate,
    thread_prefix: &'static str,
    err_kind: &'static str,
    span: Span,
    handle_conn: F,
) -> Result<(), RuntimeError>
where
    F: Fn(Rc<SharedState>, tokio::net::TcpStream) -> BoxFut<'static, ()> + Clone + Send + 'static,
{
    let mut txs = Vec::with_capacity(workers);
    for idx in 0..workers {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<std::net::TcpStream>();
        let worker_tpl = tpl.clone();
        let handler_fn = handle_conn.clone();
        std::thread::Builder::new()
            .name(format!("{}{}", thread_prefix, idx))
            .spawn(move || {
                let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                let local = LocalSet::new();
                local.block_on(&rt, async move {
                    let Ok(worker_shared) = SharedState::from_worker_template(&worker_tpl) else {
                        return;
                    };
                    while let Some(std_stream) = rx.recv().await {
                        let _ = std_stream.set_nonblocking(true);
                        if let Ok(stream) = tokio::net::TcpStream::from_std(std_stream) {
                            let sh = worker_shared.clone();
                            tokio::task::spawn_local(handler_fn(sh, stream));
                        }
                    }
                });
            })
            .map_err(|e| {
                RuntimeError::new(err_kind, format!("gagal membuat worker thread HTTP: {}", e))
                    .with_span(span)
            })?;
        txs.push(tx);
    }

    let mut next_worker = 0usize;
    loop {
        let (stream, _) = listener.accept().await.map_err(|e| {
            RuntimeError::new(err_kind, format!("gagal menerima koneksi HTTP: {}", e))
                .with_span(span)
        })?;
        let std_stream = stream.into_std().map_err(|e| {
            RuntimeError::new(err_kind, format!("gagal mengonversi socket HTTP: {}", e))
                .with_span(span)
        })?;
        let _ = txs[next_worker].send(std_stream);
        next_worker = (next_worker + 1) % workers;
    }
}

async fn serve_http_connection(
    shared: Rc<SharedState>,
    mut stream: tokio::net::TcpStream,
    handler_name: String,
    span: Span,
) {
    let mut pending = Vec::with_capacity(2048);
    for _ in 0..1000usize {
        let req_res = match tokio::time::timeout(
            std::time::Duration::from_secs(30),
            read_http_request_buffered(&mut stream, &mut pending),
        )
        .await
        {
            Ok(res) => res,
            Err(_) => break,
        };
        match req_res {
            Ok(Some((req, keep_alive))) => {
                if shared.client.trace {
                    eprintln!(
                        "[trace] <== {} {} (query={:?})",
                        req.method, req.path, req.query
                    );
                }
                let req_val = Value::Request(Rc::new(req));
                let resp = match call_user_fn(shared.clone(), &handler_name, vec![req_val], span)
                    .await
                {
                    Ok(Value::Response(resp)) => {
                        if shared.client.trace {
                            eprintln!("[trace] ==> HTTP {}", resp.status);
                        }
                        (*resp).clone()
                    }
                    Ok(other) => HttpResponse {
                        status: 500,
                        content_type: "text/plain; charset=utf-8".to_string(),
                        body: format!("handler mengembalikan nilai non-Response: {}", other),
                    },
                    Err(err) => {
                        eprintln!("[http.serve error] {}", err.message);
                        HttpResponse {
                            status: 500,
                            content_type: "text/plain; charset=utf-8".to_string(),
                            body: format!("Internal Server Error: {}", err.message),
                        }
                    }
                };
                if write_http_response_with_keep_alive(&mut stream, &resp, keep_alive)
                    .await
                    .is_err()
                {
                    break;
                }
                if !keep_alive {
                    break;
                }
            }
            Ok(None) => break,
            Err(msg) => {
                let resp = HttpResponse {
                    status: 400,
                    content_type: "text/plain; charset=utf-8".to_string(),
                    body: format!("Bad Request: {}", msg),
                };
                let _ = write_http_response_with_keep_alive(&mut stream, &resp, false).await;
                break;
            }
        }
    }
}

async fn serve_http(
    shared: Rc<SharedState>,
    addr: &str,
    handler_name: &str,
    workers: Option<i64>,
    span: Span,
) -> Result<Value, RuntimeError> {
    let worker_count = resolve_http_workers(workers, "http", span)?;
    let bind_addr = if addr.starts_with(':') {
        format!("0.0.0.0{}", addr)
    } else {
        addr.to_string()
    };
    let listener = tokio::net::TcpListener::bind(&bind_addr)
        .await
        .map_err(|e| {
            RuntimeError::new(
                "http",
                format!("gagal bind HTTP server ke '{}': {}", bind_addr, e),
            )
            .with_span(span)
        })?;

    if worker_count > 1 {
        let h_name = handler_name.to_string();
        let tpl = shared.to_worker_template();
        dispatch_http_workers(
            listener,
            worker_count,
            tpl,
            "mora-http-w",
            "http",
            span,
            move |sh, stream| {
                let h = h_name.clone();
                Box::pin(serve_http_connection(sh, stream, h, span))
            },
        )
        .await?;
        return Ok(Value::Void);
    }

    loop {
        let (stream, _) = listener.accept().await.map_err(|e| {
            RuntimeError::new("http", format!("gagal menerima koneksi HTTP: {}", e))
                .with_span(span)
        })?;
        let sh = shared.clone();
        let h_name = handler_name.to_string();
        tokio::task::spawn_local(serve_http_connection(sh, stream, h_name, span));
    }
}

#[derive(Debug, Clone)]
pub struct TestCaseResult {
    pub name: String,
    pub passed: bool,
    pub duration_ms: u64,
    pub error: Option<RuntimeError>,
}

pub fn run_tests_for_file(
    source: &crate::span::SourceFile,
    checked: &CheckedProgram,
    target_file: &str,
    filter: Option<&str>,
    config: RuntimeConfig,
) -> Result<Vec<TestCaseResult>, RuntimeError> {
    let target_norm = std::path::Path::new(target_file);
    let mut tests = Vec::new();
    for item in &checked.program.items {
        if let Item::Test(t) = item {
            let (decl_file, _) = source.locate_line(t.span.line);
            if decl_file != target_file && std::path::Path::new(decl_file) != target_norm {
                continue;
            }
            if let Some(pat) = filter {
                if !t.name.contains(pat) {
                    continue;
                }
            }
            tests.push(t.clone());
        }
    }

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| RuntimeError::new("runtime", format!("gagal membuat Tokio runtime: {}", e)))?;
    let local = LocalSet::new();
    local.block_on(&rt, async move {
        let mut results = Vec::with_capacity(tests.len());
        for t in tests {
            let start = std::time::Instant::now();
            let outcome = match build_shared_state(checked, &config, Box::new(VecSink(Vec::new()))) {
                Ok(shared) => {
                    let mut env = Env::new();
                    eval_block(shared, &t.body, &mut env).await.map(|_| ())
                }
                Err(e) => Err(e),
            };
            let duration_ms = start.elapsed().as_millis() as u64;
            match outcome {
                Ok(()) => results.push(TestCaseResult {
                    name: t.name,
                    passed: true,
                    duration_ms,
                    error: None,
                }),
                Err(err) => results.push(TestCaseResult {
                    name: t.name,
                    passed: false,
                    duration_ms,
                    error: Some(err),
                }),
            }
        }
        Ok(results)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checker::check;
    use crate::lexer::lex;
    use crate::parser::parse;
    use crate::span::SourceFile;

    fn eval_code(code: &str) -> Result<Vec<String>, RuntimeError> {
        let src = SourceFile::new("test.mr", code);
        let tokens = lex(&src).expect("lex ok");
        let prog = parse(&src, &tokens).expect("parse ok");
        let checked = check(&src, prog).expect("check ok");
        run_program_capturing(
            &checked,
            RuntimeConfig {
                trace: false,
                ..Default::default()
            },
        )
    }

    #[test]
    fn interpret_linear_relu_and_cow_semantics() {
        let code = r#"
schema Boxed {
    items: list[str]
}

fn linear_relu(x: f32[Batch, 512], w: f32[512, 256], b: f32[256]) -> f32[Batch, 256] {
    let hidden = x @ w + b
    return relu(hidden)
}

fn mutate_copy(xs: list[str]) -> list[str] {
    var copy = xs
    copy[0] = "changed"
    return copy
}

fn main() {
    let x = zeros(4, 512)
    let w = rand(512, 256)
    let b = zeros(256)
    let features = linear_relu(x, w, b)
    print(features.shape)

    let orig = ["keep", "second"]
    let modified = mutate_copy(orig)
    print(orig[0] + " -> " + modified[0])

    var box_val = Boxed { items: ["one"] }
    box_val.items.push("two")
    print(len(box_val.items))
}
"#;
        let out = eval_code(code).expect("execution ok");
        assert_eq!(out, vec!["[4, 256]", "keep -> changed", "2"]);
    }

    #[test]
    fn interpret_runtime_errors_and_try_catch() {
        let code = r#"
fn main() {
    let items = ["a", "b"]
    try {
        print(items[5])
    } catch e {
        print(e.kind + "|" + e.message)
    }

    try {
        let empty = zeros(0)
        print(argmax(empty))
    } catch e2 {
        print(e2.kind)
    }

    try {
        let t1: f32[?N, 2] = json.parse("[[1,2],[3,4]]", f32[?N, 2])
        let t2: f32[?N, 2] = json.parse("[[1,2]]", f32[?N, 2])
        print(t1.shape)
        print(t2.shape)
    } catch e3 {
        print(e3.kind)
    }
}
"#;
        let out = eval_code(code).expect("try/catch catches cleanly");
        assert!(out[0].starts_with("runtime|"));
        assert!(out[0].contains("5") && out[0].contains("2"));
        assert_eq!(out[1], "runtime");
        assert_eq!(out[2], "shape");
    }

    #[test]
    fn interpret_spawn_join_and_error_isolation() {
        let code = r#"
fn worker(id: i64) -> i64 {
    if id == 1 {
        let xs = [10]
        return xs[99]
    }
    return id * 10
}

fn main() {
    let t0 = spawn worker(0)
    let t1 = spawn worker(1)
    let t2 = spawn worker(2)
    print(join(t0))
    try {
        print(join(t1))
    } catch e {
        print("caught:" + e.kind)
    }
    print(join(t2))
}
"#;
        let out = eval_code(code).expect("spawn/join ok");
        assert_eq!(out, vec!["0", "caught:runtime", "20"]);
    }

    #[test]
    fn interpret_while_break_continue_and_return() {
        let code = r#"
fn find_first_even_over_four() -> i64 {
    var i = 0
    while i < 10 {
        i = i + 1
        if i <= 4 {
            continue
        }
        if i % 2 == 0 {
            return i
        }
    }
    return -1
}

fn main() {
    var sum = 0
    var n = 0
    while n < 10 {
        n = n + 1
        if n == 3 {
            continue
        }
        if n > 5 {
            break
        }
        sum = sum + n
    }
    print(sum)
    print(find_first_even_over_four())
}
"#;
        let out = eval_code(code).expect("while execution ok");
        assert_eq!(out, vec!["12", "6"]);
    }

    #[test]
    fn interpret_autograd_gradient_descent() {
        let code = r#"
fn main() {
    let x: f32[4, 2] = json.parse("[[0,0],[0,1],[1,0],[1,1]]", f32[4, 2])
    let y: f32[4, 1] = json.parse("[[0],[1],[1],[0]]", f32[4, 1])
    var w1: f32[2, 4] = json.parse("[[1.5,-1.5,1.2,-0.8],[1.5,-1.5,-1.2,0.8]]", f32[2, 4])
    var b1: f32[4] = json.parse("[-0.5,1.5,-0.5,-0.5]", f32[4])
    var w2: f32[4, 1] = json.parse("[[1.2],[1.2],[-1.0],[-1.0]]", f32[4, 1])
    var b2: f32[1] = json.parse("[-0.4]", f32[1])

    var first_loss = 0.0
    var last_loss = 0.0
    for step in 0..400 {
        autograd.reset()
        w1 = autograd.track(w1)
        b1 = autograd.track(b1)
        w2 = autograd.track(w2)
        b2 = autograd.track(b2)

        let h = tanh(x @ w1 + b1)
        let pred = sigmoid(h @ w2 + b2)
        let loss = mse_loss(pred, y)
        if step == 0 {
            first_loss = loss
        }
        last_loss = loss

        autograd.backward(loss)
        let gw1 = autograd.grad(w1)
        let gb1 = autograd.grad(b1)
        let gw2 = autograd.grad(w2)
        let gb2 = autograd.grad(b2)

        w1 = autograd.detach(w1) - 1.0 * gw1
        b1 = autograd.detach(b1) - 1.0 * gb1
        w2 = autograd.detach(w2) - 1.0 * gw2
        b2 = autograd.detach(b2) - 1.0 * gb2
    }
    print(first_loss)
    print(last_loss)
}
"#;
        let out = eval_code(code).expect("autograd training ok");
        let first: f32 = out[0].parse().unwrap();
        let last: f32 = out[1].parse().unwrap();
        assert!(first > 0.15, "first loss too low: {}", first);
        assert!(last < 0.03, "XOR did not converge: {}", last);
    }

    #[test]
    fn interpret_python_bridge_eval_and_call() {
        let code = r#"
schema PyRes {
    n: i64
    norm: f32
}

fn main() {
    let r = py.call("math", "sqrt", 81.0, f32)
    let info: PyRes = py.eval("{'n': 4, 'norm': math.hypot(3.0, 4.0)}", PyRes)
    let mat: f32[?R, 2] = py.eval("[[1.0, 2.0], [3.0, 4.0]]", f32[?R, 2])
    let ones_v = ones(2)
    let out = mat @ ones_v
    print(r)
    print(str(info.n) + ":" + str(info.norm))
    print(out)
}
"#;
        let out = eval_code(code).expect("py bridge execution ok");
        assert_eq!(out[0], "9");
        assert_eq!(out[1], "4:5");
        assert!(out[2].starts_with("f32[2]([3.0000, 7.0000])"));
    }

    #[test]
    fn interpret_test_blocks_and_assertions() {
        let code = r#"
fn add(a: i64, b: i64) -> i64 {
    return a + b
}

test "math and tensor assertions pass" {
    assert(add(2, 3) == 5)
    assert(true, "custom pass message")
    assert_eq(add(10, 20), 30)
    assert_eq(zeros(2, 2), zeros(2, 2))
    assert_near(0.30001, 0.3, 0.001)
}

test "assert fails with E0408" {
    assert(false, "expected failure")
}

test "assert_eq fails with E0408" {
    assert_eq(1, 2)
}

test "assert_near fails with E0408" {
    assert_near(1.0, 2.0, 0.01)
}
"#;
        let src = SourceFile::new("tests_unit.mr", code);
        let tokens = lex(&src).expect("lex ok");
        let prog = parse(&src, &tokens).expect("parse ok");
        let checked = check(&src, prog).expect("check ok");

        let results = run_tests_for_file(
            &src,
            &checked,
            "tests_unit.mr",
            None,
            RuntimeConfig {
                trace: false,
                ..Default::default()
            },
        )
        .expect("runner ok");
        assert_eq!(results.len(), 4);
        assert!(results[0].passed, "expected test 0 to pass: {:?}", results[0].error);
        for result in results.iter().skip(1).take(3) {
            assert!(!result.passed);
            let err = result.error.as_ref().expect("error present");
            let diag = err.to_diagnostic(Some(&src));
            assert_eq!(diag.code, crate::diagnostic::codes::E0408_ASSERTION);
        }

        let filtered = run_tests_for_file(
            &src,
            &checked,
            "tests_unit.mr",
            Some("math"),
            RuntimeConfig {
                trace: false,
                ..Default::default()
            },
        )
        .expect("filtered runner ok");
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].name, "math and tensor assertions pass");
        assert!(filtered[0].passed);
    }

    #[test]
    fn interpret_tahap0_1_map_cow_str_bytes_os_and_proc() {
        let code = r#"
fn main() {
    var m: map[str, i64] = { "b": 2, "a": 1 }
    let snapshot: map[str, i64] = m
    m["c"] = 3
    let had_a: bool = m.remove("a")
    assert(had_a)
    assert(!m.remove("missing"))
    assert_eq(snapshot.len(), 2)
    assert_eq(len(m), 2)
    assert_eq(m.keys(), ["b", "c"])
    assert_eq(m.values(), [2, 3])
    assert_eq(m.get("missing", 99), 99)
    assert(m.has("b"))

    var nested: map[str, list[i64]] = { "nums": [10] }
    let nested_snap: map[str, list[i64]] = nested
    nested["nums"].push(20)
    assert_eq(nested_snap["nums"], [10])
    assert_eq(nested["nums"], [10, 20])

    let raw_json: str = json.stringify(m)
    let decoded: map[str, i64] = json.parse(raw_json, map[str, i64])
    assert_eq(decoded["c"], 3)

    let imap: map[i64, bool] = { 7: true }
    assert(imap[7])

    assert_eq(str.byte_at("AZ\n", 0), 65)
    assert_eq(str.byte_at("AZ\n", 2), 10)
    assert_eq(str.from_byte(34), "\"")
    assert_eq(str.from_byte(65), "A")

    var byte_err: bool = false
    try {
        let _x: str = str.from_byte(200)
    } catch err {
        byte_err = str.contains(err.message, "0..=127")
    }
    assert(byte_err)

    let cli: list[str] = os.args()
    assert_eq(cli, ["one", "--flag"])

    let env_map: map[str, str] = { "MORA_TEST_VAR": "ok_val" }
    let res: ProcResult = proc.run("sh", ["-c", "printf %s \"$MORA_TEST_VAR\"; printf err_msg >&2; exit 3"], env_map)
    assert_eq(res.status, 3)
    assert_eq(res.stdout, "ok_val")
    assert_eq(res.stderr, "err_msg")
    print("done")
}
"#;
        let src = SourceFile::new("tahap0_1.mr", code);
        let tokens = lex(&src).expect("lex ok");
        let prog = parse(&src, &tokens).expect("parse ok");
        let checked = check(&src, prog).expect("check ok");
        let out = run_program_capturing(
            &checked,
            RuntimeConfig {
                trace: false,
                args: vec!["one".to_string(), "--flag".to_string()],
            },
        )
        .expect("tahap0_1 run ok");
        assert_eq!(out, vec!["done".to_string()]);

        let exit_code_src = r#"
fn main() {
    try {
        os.exit(42)
    } catch err {
        print("should not catch exit: " + err.message)
    }
    print("unreachable")
}
"#;
        let src_exit = SourceFile::new("exit_test.mr", exit_code_src);
        let tokens_exit = lex(&src_exit).expect("lex ok");
        let prog_exit = parse(&src_exit, &tokens_exit).expect("parse ok");
        let checked_exit = check(&src_exit, prog_exit).expect("check ok");
        let err = run_program_capturing(
            &checked_exit,
            RuntimeConfig {
                trace: false,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert_eq!(err.exit_code, Some(42));
    }
}
