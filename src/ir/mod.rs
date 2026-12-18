// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

mod display;
#[cfg(not(feature = "pure_std"))]
mod hybrid;
mod lower_call;
mod lower_expr;
mod lower_stmt;
#[cfg(all(test, not(feature = "pure_std")))]
mod tests;
mod types;

use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::checker::CheckedProgram;
use crate::diagnostic::{codes, Diagnostic};
use crate::span::{SourceFile, Span};
use crate::types::{Dim, Type};

#[cfg(not(feature = "pure_std"))]
pub use hybrid::lower_hybrid_subset;
pub use types::*;

use lower_stmt::FnLowerer;

pub fn lower_program(
    source: &SourceFile,
    checked: &CheckedProgram,
) -> Result<IrProgram, Vec<Diagnostic>> {
    let mut lowerer = Lowerer {
        source,
        checked,
        errors: Vec::new(),
        extra_fns: Vec::new(),
        thunk_counter: 0,
    };
    let prog = lowerer.lower();
    if lowerer.errors.is_empty() {
        Ok(prog)
    } else {
        Err(lowerer.errors)
    }
}

pub(super) struct Lowerer<'a> {
    pub(super) source: &'a SourceFile,
    pub(super) checked: &'a CheckedProgram,
    pub(super) errors: Vec<Diagnostic>,
    pub(super) extra_fns: Vec<IrFn>,
    pub(super) thunk_counter: usize,
}

impl<'a> Lowerer<'a> {
    pub(super) fn unsupported(&mut self, span: Span, what: &str) {
        self.errors.push(Diagnostic::from_source(
            codes::E0501_NATIVE_UNSUPPORTED,
            "native",
            format!("fitur '{}' belum didukung oleh backend native AOT (--native)", what),
            self.source,
            span,
            Some(
                "fitur ini memakai runtime penuh; gunakan 'mora run' atau 'mora build' (tanpa --native)"
                    .to_string(),
            ),
        ));
    }

    fn has_direct_value_cycle(&self, ty: &Type, visiting: &mut HashSet<String>) -> bool {
        match ty {
            Type::List(_) | Type::Map(_, _) => false,
            Type::Option(inner) => self.has_direct_value_cycle(inner, visiting),
            Type::Result(ok, err) => {
                self.has_direct_value_cycle(ok, visiting)
                    || self.has_direct_value_cycle(err, visiting)
            }
            Type::Schema(name) => {
                let key = format!("S:{}", name);
                if !visiting.insert(key.clone()) {
                    return true;
                }
                let cyclic = self.checked.schemas.get(name).is_some_and(|d| {
                    d.fields
                        .iter()
                        .any(|(_, ft)| self.has_direct_value_cycle(ft, visiting))
                });
                visiting.remove(&key);
                cyclic
            }
            Type::Enum(name) => {
                let key = format!("E:{}", name);
                if !visiting.insert(key.clone()) {
                    return true;
                }
                let cyclic = self.checked.enums.get(name).is_some_and(|d| {
                    d.variants.iter().any(|(_, fts)| {
                        fts.iter()
                            .any(|ft| self.has_direct_value_cycle(ft, visiting))
                    })
                });
                visiting.remove(&key);
                cyclic
            }
            _ => false,
        }
    }

    pub(super) fn type_to_ir(&mut self, ty: &Type, span: Span) -> IrType {
        match ty {
            Type::I64 => IrType::I64,
            Type::F32 => IrType::F32,
            Type::F64 => IrType::F64,
            Type::Bool => IrType::Bool,
            Type::Str => IrType::Str,
            Type::Bytes => IrType::Bytes,
            Type::Void => IrType::Void,
            Type::Ptr => IrType::Ptr,
            Type::Tensor(dims) => IrType::Tensor { rank: dims.len() },
            Type::UncheckedTensor { rank, .. } => IrType::Tensor {
                rank: rank.unwrap_or(1),
            },
            Type::List(inner) => IrType::List(Box::new(self.type_to_ir(inner, span))),
            Type::Map(k, v) => IrType::Map(
                Box::new(self.type_to_ir(k, span)),
                Box::new(self.type_to_ir(v, span)),
            ),
            Type::Option(inner) => IrType::Option(Box::new(self.type_to_ir(inner, span))),
            Type::Result(ok, err) => IrType::Result(
                Box::new(self.type_to_ir(ok, span)),
                Box::new(self.type_to_ir(err, span)),
            ),
            Type::Schema(name) => {
                if self.has_direct_value_cycle(ty, &mut HashSet::new()) {
                    self.unsupported(
                        span,
                        &format!(
                            "schema rekursif langsung by-value '{}' (bungkus dengan list[{}])",
                            name, name
                        ),
                    );
                    return IrType::Void;
                }
                IrType::Schema(name.clone())
            }
            Type::Enum(name) => {
                if self.has_direct_value_cycle(ty, &mut HashSet::new()) {
                    self.unsupported(
                        span,
                        &format!(
                            "enum rekursif langsung by-value '{}' (bungkus dengan list[{}])",
                            name, name
                        ),
                    );
                    return IrType::Void;
                }
                IrType::Enum(name.clone())
            }
            Type::ProcResult => IrType::ProcResult,
            Type::Request => IrType::Request,
            Type::Response => IrType::Response,
            Type::Task(inner) => IrType::Task(Box::new(self.type_to_ir(inner, span))),
            Type::Chan(inner) => IrType::Chan(Box::new(self.type_to_ir(inner, span))),
            Type::Mutex(inner) => IrType::Mutex(Box::new(self.type_to_ir(inner, span))),
            Type::RwLock(inner) => IrType::RwLock(Box::new(self.type_to_ir(inner, span))),
            Type::AtomicI64 => IrType::AtomicI64,
            Type::AtomicBool => IrType::AtomicBool,
            Type::AtomicF64 => IrType::AtomicF64,
            Type::UnixListener => IrType::UnixListener,
            Type::UnixStream => IrType::UnixStream,
            Type::TcpListener => IrType::TcpListener,
            Type::TcpStream => IrType::TcpStream,
            Type::UdpSocket => IrType::UdpSocket,
            Type::WsListener => IrType::WsListener,
            Type::WsConn => IrType::WsConn,
            Type::ChildProc => IrType::ChildProc,
            Type::Fn(params, ret) => {
                let ps = params.iter().map(|p| self.type_to_ir(p, span)).collect();
                let r = self.type_to_ir(ret, span);
                IrType::Fn(ps, Box::new(r))
            }
            other => {
                self.unsupported(span, &format!("tipe {}", other));
                IrType::Void
            }
        }
    }

    pub(super) fn type_is_native(&self, ty: &Type, visiting: &mut HashSet<String>) -> bool {
        match ty {
            Type::I64
            | Type::F32
            | Type::F64
            | Type::Bool
            | Type::Str
            | Type::Bytes
            | Type::Ptr
            | Type::Tensor(_)
            | Type::UncheckedTensor { .. }
            | Type::ProcResult
            | Type::Request
            | Type::Response
            | Type::UnixListener
            | Type::UnixStream
            | Type::TcpListener
            | Type::TcpStream
            | Type::UdpSocket
            | Type::WsListener
            | Type::WsConn
            | Type::ChildProc
            | Type::AtomicI64
            | Type::AtomicBool
            | Type::AtomicF64 => true,
            Type::Fn(params, ret) => {
                params.iter().all(|p| self.type_is_native(p, visiting))
                    && self.type_is_native(ret, visiting)
            }
            Type::List(inner)
            | Type::Option(inner)
            | Type::Task(inner)
            | Type::Chan(inner)
            | Type::Mutex(inner)
            | Type::RwLock(inner) => self.type_is_native(inner, visiting),
            Type::Map(k, v) | Type::Result(k, v) => {
                self.type_is_native(k, visiting) && self.type_is_native(v, visiting)
            }
            Type::Schema(name) => {
                let key = format!("S:{}", name);
                if !visiting.insert(key.clone()) {
                    return true;
                }
                let ok = self.checked.schemas.get(name).is_some_and(|d| {
                    d.fields
                        .iter()
                        .all(|(_, ft)| self.type_is_native(ft, visiting))
                });
                visiting.remove(&key);
                ok
            }
            Type::Enum(name) => {
                let key = format!("E:{}", name);
                if !visiting.insert(key.clone()) {
                    return true;
                }
                let ok = self.checked.enums.get(name).is_some_and(|d| {
                    d.variants
                        .iter()
                        .all(|(_, fts)| fts.iter().all(|ft| self.type_is_native(ft, visiting)))
                });
                visiting.remove(&key);
                ok
            }
            _ => false,
        }
    }

    pub(super) fn collect_native_schemas(&mut self) -> Vec<IrSchema> {
        let mut schemas = Vec::new();
        for item in &self.checked.program.items {
            if let Item::Schema(sd) = item {
                if self.has_direct_value_cycle(&Type::Schema(sd.name.clone()), &mut HashSet::new())
                {
                    continue;
                }
                if let Some(def) = self.checked.schemas.get(&sd.name) {
                    let mut fields = Vec::with_capacity(def.fields.len());
                    let mut supported = true;
                    let mut visiting = HashSet::new();
                    for (fname, fty) in &def.fields {
                        if !self.type_is_native(fty, &mut visiting) {
                            supported = false;
                            break;
                        }
                        fields.push((fname.clone(), self.type_to_ir(fty, sd.span)));
                    }
                    if supported {
                        schemas.push(IrSchema {
                            name: sd.name.clone(),
                            fields,
                        });
                    }
                }
            }
        }
        schemas
    }

    pub(super) fn collect_native_enums(&mut self) -> Vec<IrEnum> {
        let mut enums = Vec::new();
        for item in &self.checked.program.items {
            if let Item::Enum(ed) = item {
                if self.has_direct_value_cycle(&Type::Enum(ed.name.clone()), &mut HashSet::new()) {
                    continue;
                }
                if let Some(def) = self.checked.enums.get(&ed.name) {
                    let mut variants = Vec::with_capacity(def.variants.len());
                    let mut supported = true;
                    let mut visiting = HashSet::new();
                    for (vname, fts) in &def.variants {
                        let mut ir_fts = Vec::with_capacity(fts.len());
                        for ft in fts {
                            if !self.type_is_native(ft, &mut visiting) {
                                supported = false;
                                break;
                            }
                            ir_fts.push(self.type_to_ir(ft, ed.span));
                        }
                        if !supported {
                            break;
                        }
                        variants.push((vname.clone(), ir_fts));
                    }
                    if supported {
                        enums.push(IrEnum {
                            name: ed.name.clone(),
                            variants,
                        });
                    }
                }
            }
        }
        enums
    }

    fn lower(&mut self) -> IrProgram {
        let schemas = self.collect_native_schemas();
        let enums = self.collect_native_enums();

        let mut extern_fns = Vec::new();
        for item in &self.checked.program.items {
            if let Item::ExternFn(ef) = item {
                if let Some(sig) = self.checked.functions.get(&ef.name) {
                    let params = sig
                        .params
                        .iter()
                        .map(|(_, pty)| self.type_to_ir(pty, ef.span))
                        .collect();
                    let ret_ty = self.type_to_ir(&sig.return_type, ef.span);
                    extern_fns.push(IrExternFn {
                        name: ef.name.clone(),
                        params,
                        ret_ty,
                    });
                }
            }
        }

        let mut functions = Vec::new();
        for item in &self.checked.program.items {
            match item {
                Item::Fn(f) => {
                    if let Some(sig) = self.checked.functions.get(&f.name) {
                        functions.push(self.lower_fn(f, sig));
                    }
                }
                Item::Impl(imp) => {
                    for m in &imp.methods {
                        let key = impl_method_key(&imp.target, &m.func.name);
                        if let Some(sig) = self.checked.functions.get(&key) {
                            functions.push(self.lower_impl_method(
                                &key,
                                &imp.target,
                                m.self_kind == SelfKind::MutValue,
                                &m.func,
                                sig,
                            ));
                        }
                    }
                }
                _ => {}
            }
        }

        functions.append(&mut self.extra_fns);

        IrProgram {
            schemas,
            enums,
            extern_fns,
            functions,
        }
    }

    pub(super) fn lower_fn(&mut self, decl: &FnDecl, sig: &crate::checker::FnSig) -> IrFn {
        self.lower_fn_common(decl.name.clone(), None, false, decl, sig)
    }

    pub(super) fn lower_impl_method(
        &mut self,
        ir_name: &str,
        target: &str,
        mut_self: bool,
        decl: &FnDecl,
        sig: &crate::checker::FnSig,
    ) -> IrFn {
        self.lower_fn_common(
            ir_name.to_string(),
            Some(target.to_string()),
            mut_self,
            decl,
            sig,
        )
    }

    fn lower_fn_common(
        &mut self,
        ir_name: String,
        impl_target: Option<String>,
        mut_self: bool,
        decl: &FnDecl,
        sig: &crate::checker::FnSig,
    ) -> IrFn {
        let mut fn_low = FnLowerer {
            parent: self,
            next_reg: 0,
            next_var: 0,
            next_label: 0,
            next_loop: 0,
            locals: Vec::new(),
            scopes: vec![HashMap::new()],
            defer_scopes: Vec::new(),
            pending_handlers: Vec::new(),
            loop_stack: Vec::new(),
            instrs: Vec::new(),
            instr_spans: Vec::new(),
            sig_syms: HashMap::new(),
            ret_sem_ty: sig.return_type.clone(),
            reg_is_shape_list: HashSet::new(),
            impl_target,
        };

        let mut params = Vec::with_capacity(sig.params.len());
        for (pname, pty) in &sig.params {
            if let Type::Tensor(dims) = pty {
                for d in dims {
                    if let Dim::Sym(s) = d {
                        fn_low.sig_syms.insert(s.clone(), d.clone());
                    }
                }
            }
            let ir_ty = fn_low.parent.type_to_ir(pty, decl.span);
            let var_id = fn_low.alloc_var(pname, ir_ty.clone(), pty.clone());
            params.push((var_id, ir_ty));
        }

        let ret_ty = fn_low.parent.type_to_ir(&sig.return_type, decl.span);
        fn_low.lower_block(&decl.body, false);
        let skip_label = if matches!(fn_low.instrs.last(), Some(IrInstr::Return(_))) {
            None
        } else {
            let label = fn_low.alloc_label();
            fn_low.instrs.push(IrInstr::Jump(label));
            fn_low.instr_spans.push(None);
            Some(label)
        };
        fn_low.finish_defer_handlers(skip_label);
        IrFn {
            name: ir_name,
            mut_self,
            params,
            locals: fn_low.locals,
            ret_ty,
            instrs: fn_low.instrs,
            instr_spans: fn_low.instr_spans,
            num_regs: fn_low.next_reg,
            is_closure: false,
            closure_captures: Vec::new(),
        }
    }
}
