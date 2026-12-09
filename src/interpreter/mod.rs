// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

mod calls;
mod eval;
mod namespaces;
mod server;
mod sync_eval;
#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::io::Write;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;

use tokio::task::LocalSet;

use crate::ast::*;
use crate::autograd::AutogradTape;
use crate::checker::{CheckedProgram, EnumDef, FnSig, SchemaDef};
use crate::diagnostic::RuntimeError;
use crate::hybrid::{HybridNativeArtifact, HybridWorkerClient};
use crate::py_bridge::PythonBridge;
use crate::runtime::{RuntimeClient, RuntimeConfig};
use crate::span::Span;
use crate::types::{Dim, Type};
use crate::value::Value;

pub(crate) use server::{dispatch_http_workers, resolve_http_workers};

use eval::eval_block;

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
    pub(crate) fn_decls: HashMap<String, Arc<FnDecl>>,
    pub(crate) fn_impl_targets: HashMap<String, String>,
    pub(crate) method_receivers: HashMap<String, SelfKind>,
    pub(crate) extern_fns: HashSet<String>,
    pub(crate) fn_sigs: HashMap<String, Arc<FnSig>>,
    pub(crate) fn_has_sym_dims: HashMap<String, bool>,
    pub(crate) fn_is_sync: HashMap<String, bool>,
    pub(crate) schemas: HashMap<String, SchemaDef>,
    pub(crate) enums: HashMap<String, EnumDef>,
    pub(crate) resolved_type_args: HashMap<(usize, usize), Type>,
    pub(crate) mcp_tools: Vec<crate::mcp::McpToolDef>,
    pub(crate) trace: bool,
    pub(crate) cli_args: Vec<String>,
    pub(crate) hybrid_artifact: Option<HybridNativeArtifact>,
}

impl SharedState {
    pub(crate) fn to_worker_template(&self) -> WorkerTemplate {
        WorkerTemplate {
            fn_decls: self.fn_decls.clone(),
            fn_impl_targets: self.fn_impl_targets.clone(),
            method_receivers: self.method_receivers.clone(),
            extern_fns: self.extern_fns.clone(),
            fn_sigs: self.fn_sigs.clone(),
            fn_has_sym_dims: self.fn_has_sym_dims.clone(),
            fn_is_sync: self.fn_is_sync.clone(),
            schemas: self.schemas.clone(),
            enums: self.enums.clone(),
            resolved_type_args: self.resolved_type_args.clone(),
            mcp_tools: self.mcp_tools.borrow().clone(),
            trace: self.client.trace,
            cli_args: self.cli_args.clone(),
            hybrid_artifact: self.hybrid_artifact.clone(),
        }
    }

    pub(crate) fn from_worker_template(tpl: &WorkerTemplate) -> Result<Rc<SharedState>, RuntimeError> {
        let client = RuntimeClient::new(&RuntimeConfig {
            trace: tpl.trace,
            args: tpl.cli_args.clone(),
            hybrid: None,
        })?;
        let hybrid_worker = tpl.hybrid_artifact.clone().map(HybridWorkerClient::new);
        Ok(Rc::new(SharedState {
            fn_decls: tpl.fn_decls.clone(),
            fn_impl_targets: tpl.fn_impl_targets.clone(),
            method_receivers: tpl.method_receivers.clone(),
            extern_fns: tpl.extern_fns.clone(),
            fn_sigs: tpl.fn_sigs.clone(),
            fn_has_sym_dims: tpl.fn_has_sym_dims.clone(),
            fn_is_sync: tpl.fn_is_sync.clone(),
            schemas: tpl.schemas.clone(),
            enums: tpl.enums.clone(),
            resolved_type_args: tpl.resolved_type_args.clone(),
            client,
            output: RefCell::new(Box::new(StdoutSink)),
            tape: RefCell::new(AutogradTape::new()),
            py_bridge: RefCell::new(None),
            db_pool: RefCell::new(crate::db::DbPool::new()),
            mcp_tools: RefCell::new(tpl.mcp_tools.clone()),
            cli_args: tpl.cli_args.clone(),
            hybrid_artifact: tpl.hybrid_artifact.clone(),
            hybrid_worker: RefCell::new(hybrid_worker),
        }))
    }
}

pub(crate) struct SharedState {
    pub(crate) fn_decls: HashMap<String, Arc<FnDecl>>,
    pub(crate) fn_impl_targets: HashMap<String, String>,
    pub(crate) method_receivers: HashMap<String, SelfKind>,
    pub(crate) extern_fns: HashSet<String>,
    pub(crate) fn_sigs: HashMap<String, Arc<FnSig>>,
    pub(crate) fn_has_sym_dims: HashMap<String, bool>,
    pub(crate) fn_is_sync: HashMap<String, bool>,
    pub(crate) schemas: HashMap<String, SchemaDef>,
    pub(crate) enums: HashMap<String, EnumDef>,
    pub(crate) resolved_type_args: HashMap<(usize, usize), Type>,
    pub(crate) client: RuntimeClient,
    pub(crate) output: RefCell<Box<dyn OutputSink>>,
    pub(crate) tape: RefCell<AutogradTape>,
    pub(crate) py_bridge: RefCell<Option<PythonBridge>>,
    pub(crate) db_pool: RefCell<crate::db::DbPool>,
    pub(crate) mcp_tools: RefCell<Vec<crate::mcp::McpToolDef>>,
    pub(crate) cli_args: Vec<String>,
    pub(crate) hybrid_artifact: Option<HybridNativeArtifact>,
    pub(crate) hybrid_worker: RefCell<Option<HybridWorkerClient>>,
}

pub(super) struct Env {
    pub(super) vars: Vec<(String, Value)>,
    pub(super) scope_marks: Vec<usize>,
    pub(super) runtime_dims: HashMap<String, usize>,
    pub(super) sig_dims: HashMap<String, usize>,
    pub(super) impl_target: Option<String>,
    pub(super) early_return: Option<Value>,
}

impl Env {
    pub(super) fn new() -> Self {
        Self {
            vars: Vec::with_capacity(8),
            scope_marks: vec![0],
            runtime_dims: HashMap::new(),
            sig_dims: HashMap::new(),
            impl_target: None,
            early_return: None,
        }
    }

    pub(super) fn push_scope(&mut self) {
        self.scope_marks.push(self.vars.len());
    }

    pub(super) fn pop_scope(&mut self) {
        if let Some(mark) = self.scope_marks.pop() {
            self.vars.truncate(mark);
        }
    }

    pub(super) fn define(&mut self, name: &str, val: Value) {
        let base = self.scope_marks.last().copied().unwrap_or(0);
        for (k, v) in self.vars[base..].iter_mut().rev() {
            if k == name {
                *v = val;
                return;
            }
        }
        self.vars.push((name.to_string(), val));
    }

    pub(super) fn get(&self, name: &str) -> Option<&Value> {
        self.vars
            .iter()
            .rev()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v)
    }

    pub(super) fn get_mut(&mut self, name: &str) -> Option<&mut Value> {
        self.vars
            .iter_mut()
            .rev()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v)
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
    let shared = build_shared_state(checked, &config, sink)?;
    if !shared.fn_decls.contains_key("main") {
        return Err(RuntimeError::new(
            "runtime",
            "fungsi 'main()' tidak ditemukan di program",
        )
        .with_help("tambahkan `fn main() { ... }` sebagai titik masuk program"));
    }
    if shared.fn_is_sync.get("main").copied().unwrap_or(false) {
        sync_eval::call_user_fn_sync(&shared, "main", Vec::new(), Span::dummy())?;
        return Ok(());
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| RuntimeError::new("runtime", format!("gagal membuat Tokio runtime: {}", e)))?;
    let local = LocalSet::new();
    local.block_on(&rt, async move {
        call_user_fn(shared, "main", Vec::new(), Span::dummy()).await?;
        Ok(())
    })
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

fn type_has_sym_dims(ty: &Type) -> bool {
    match ty {
        Type::Tensor(dims) => dims
            .iter()
            .any(|d| matches!(d, Dim::Sym(_) | Dim::BinOp { .. })),
        Type::List(inner) | Type::Option(inner) => type_has_sym_dims(inner),
        Type::Map(k, v) => type_has_sym_dims(k) || type_has_sym_dims(v),
        Type::Result(ok, err) => type_has_sym_dims(ok) || type_has_sym_dims(err),
        _ => false,
    }
}

pub(crate) fn build_shared_state(
    checked: &CheckedProgram,
    config: &RuntimeConfig,
    sink: Box<dyn OutputSink>,
) -> Result<Rc<SharedState>, RuntimeError> {
    let mut fn_decls = HashMap::new();
    let mut fn_impl_targets = HashMap::new();
    let mut extern_fns = HashSet::new();
    for item in &checked.program.items {
        match item {
            Item::Fn(f) => {
                fn_decls.insert(f.name.clone(), Arc::new(f.clone()));
            }
            Item::Impl(imp) => {
                for m in &imp.methods {
                    let key = impl_method_key(&imp.target, &m.func.name);
                    fn_decls.insert(key.clone(), Arc::new(m.func.clone()));
                    fn_impl_targets.insert(key, imp.target.clone());
                }
            }
            Item::ExternFn(ef) => {
                extern_fns.insert(ef.name.clone());
            }
            Item::Schema(_) | Item::Enum(_) | Item::Trait(_) | Item::Import(_) | Item::Test(_) => {}
        }
    }

    let mut fn_sigs = HashMap::with_capacity(checked.functions.len());
    let mut fn_has_sym_dims = HashMap::with_capacity(checked.functions.len());
    for (k, sig) in &checked.functions {
        let has_sym = sig.params.iter().any(|(_, pty)| type_has_sym_dims(pty));
        fn_has_sym_dims.insert(k.clone(), has_sym);
        fn_sigs.insert(k.clone(), Arc::new(sig.clone()));
    }
    let fn_is_sync = sync_eval::analyze_sync_fns(&fn_decls);

    let client = RuntimeClient::new(config)?;
    let hybrid_artifact = config.hybrid.clone();
    let hybrid_worker = hybrid_artifact.clone().map(HybridWorkerClient::new);
    Ok(Rc::new(SharedState {
        fn_decls,
        fn_impl_targets,
        method_receivers: checked.method_receivers.clone(),
        extern_fns,
        fn_sigs,
        fn_has_sym_dims,
        fn_is_sync,
        schemas: checked.schemas.clone(),
        enums: checked.enums.clone(),
        resolved_type_args: checked.resolved_type_args.clone(),
        client,
        output: RefCell::new(sink),
        tape: RefCell::new(AutogradTape::new()),
        py_bridge: RefCell::new(None),
        db_pool: RefCell::new(crate::db::DbPool::new()),
        mcp_tools: RefCell::new(Vec::new()),
        cli_args: config.args.clone(),
        hybrid_artifact,
        hybrid_worker: RefCell::new(hybrid_worker),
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
        let (ret, _) = call_user_fn_inner(shared, &fn_name, args, call_span).await?;
        Ok(ret)
    })
}

pub(crate) fn call_user_fn_inner(
    shared: Rc<SharedState>,
    name: &str,
    args: Vec<Value>,
    call_span: Span,
) -> BoxFut<'static, Result<(Value, Option<Value>), RuntimeError>> {
    if shared.fn_is_sync.get(name).copied().unwrap_or(false) {
        let res = sync_eval::call_user_fn_inner_sync(&shared, name, args, call_span);
        return Box::pin(std::future::ready(res));
    }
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

        let mut env = Env::new();
        env.impl_target = shared.fn_impl_targets.get(&fn_name).cloned();
        if shared.fn_has_sym_dims.get(&fn_name).copied().unwrap_or(false) {
            if let Some(s) = shared.fn_sigs.get(&fn_name) {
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
            .is_some_and(|w| w.can_offload(&fn_name, &args));
        if can_offload {
            let mut guard = shared.hybrid_worker.borrow_mut();
            if let Some(worker) = guard.as_mut() {
                let res = worker.call(&fn_name, &args)?;
                return Ok((res, None));
            }
        }
        for (param, arg_val) in decl.params.iter().zip(args) {
            env.define(&param.name, arg_val);
        }

        let ret = match eval_block(shared, &decl.body, &mut env).await {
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
    })
}

fn bind_sig_syms_only(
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
                bind_sig_syms_only(inner, item, sig_dims)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn bind_sig_binop_dims(
    ty: &Type,
    val: &Value,
    sig_dims: &mut HashMap<String, usize>,
) -> Result<(), RuntimeError> {
    match (ty, val) {
        (Type::Tensor(dims), Value::Tensor(t)) => {
            for (d, &actual) in dims.iter().zip(t.shape.iter()) {
                if matches!(d, Dim::BinOp { .. }) {
                    let resolved: HashMap<String, Dim> = sig_dims
                        .iter()
                        .map(|(k, &v)| (k.clone(), Dim::Lit(v)))
                        .collect();
                    let sub = d.substitute(&resolved);
                    if let Some((sym, val_u)) = sub.solve_linear_eq(actual) {
                        sig_dims.entry(sym).or_insert(val_u);
                    }
                    if let Some(exp) = d
                        .eval(sig_dims, &HashMap::new())
                        .map_err(|msg| RuntimeError::new("shape", msg))?
                    {
                        if exp != actual {
                            return Err(RuntimeError::new(
                                "shape",
                                format!(
                                    "ekspresi dimensi '{}' tidak cocok saat runtime: mengharapkan {}, ditemukan {}",
                                    d, exp, actual
                                ),
                            ));
                        }
                    }
                }
            }
            Ok(())
        }
        (Type::List(inner), Value::List(items)) => {
            for item in items.iter() {
                bind_sig_binop_dims(inner, item, sig_dims)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}


#[derive(Debug, Clone)]
pub struct TestCaseResult {
    pub name: String,
    pub passed: bool,
    pub duration_ms: u64,
    pub error: Option<RuntimeError>,
}

pub struct BenchResult {
    pub name: String,
    pub iters: usize,
    pub total_ns: u128,
    pub avg_ns: f64,
    pub min_ns: u128,
    pub max_ns: u128,
    pub ops_per_sec: f64,
}

pub fn run_bench_for_file(
    source: &crate::span::SourceFile,
    checked: &CheckedProgram,
    target_file: &str,
    filter: Option<&str>,
    warmup: usize,
    iters: usize,
    config: RuntimeConfig,
) -> Result<Vec<BenchResult>, RuntimeError> {
    let target_norm = std::path::Path::new(target_file);
    let mut benches = Vec::new();
    for item in &checked.program.items {
        if let Item::Fn(f) = item {
            if !f.name.starts_with("bench_") || !f.params.is_empty() {
                continue;
            }
            let (decl_file, _) = source.locate_line(f.span.line);
            if decl_file != target_file && std::path::Path::new(decl_file) != target_norm {
                continue;
            }
            if let Some(pat) = filter {
                if !f.name.contains(pat) {
                    continue;
                }
            }
            benches.push(f.clone());
        }
    }

    if benches.is_empty() {
        return Ok(Vec::new());
    }

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| RuntimeError::new("runtime", format!("gagal membuat Tokio runtime: {}", e)))?;
    let local = LocalSet::new();
    let effective_iters = iters.max(1);
    local.block_on(&rt, async move {
        let shared = build_shared_state(checked, &config, Box::new(VecSink(Vec::new())))?;
        let mut results = Vec::with_capacity(benches.len());
        for f in benches {
            for _ in 0..warmup {
                let mut env = Env::new();
                eval_block(Rc::clone(&shared), &f.body, &mut env).await?;
            }
            let mut total_ns: u128 = 0;
            let mut min_ns: u128 = u128::MAX;
            let mut max_ns: u128 = 0;
            for _ in 0..effective_iters {
                let mut env = Env::new();
                let t0 = std::time::Instant::now();
                eval_block(Rc::clone(&shared), &f.body, &mut env).await?;
                let ns = t0.elapsed().as_nanos();
                total_ns = total_ns.saturating_add(ns);
                if ns < min_ns {
                    min_ns = ns;
                }
                if ns > max_ns {
                    max_ns = ns;
                }
            }
            let avg_ns = (total_ns as f64) / (effective_iters as f64);
            let ops_per_sec = if total_ns > 0 {
                (effective_iters as f64) * 1_000_000_000.0 / (total_ns as f64)
            } else {
                0.0
            };
            results.push(BenchResult {
                name: f.name,
                iters: effective_iters,
                total_ns,
                avg_ns,
                min_ns,
                max_ns,
                ops_per_sec,
            });
        }
        Ok(results)
    })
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

