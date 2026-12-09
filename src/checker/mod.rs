// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::diagnostic::{codes, Diagnostic};
use crate::span::{SourceFile, Span};
use crate::types::{format_shape, Dim, Type};


mod calls;
mod exprs;
mod namespaces;
mod stmts;
#[cfg(test)]
mod tests;
#[derive(Debug, Clone)]
pub struct SchemaDef {
    pub name: String,
    pub fields: Vec<(String, Type)>,
    pub field_map: HashMap<String, Type>,
}

#[derive(Debug, Clone)]
pub struct EnumDef {
    pub name: String,
    pub variants: Vec<(String, Vec<Type>)>,
    pub variant_map: HashMap<String, Vec<Type>>,
}

#[derive(Debug, Clone)]
pub struct FnSig {
    pub name: String,
    pub params: Vec<(String, Type)>,
    pub return_type: Type,
    pub is_extern: bool,
}

#[derive(Debug, Clone)]
pub struct CheckedProgram {
    pub program: Program,
    pub schemas: HashMap<String, SchemaDef>,
    pub enums: HashMap<String, EnumDef>,
    pub functions: HashMap<String, FnSig>,
    pub method_receivers: HashMap<String, SelfKind>,
    pub resolved_type_args: HashMap<(usize, usize), Type>,
    pub ident_types: HashMap<(usize, usize), Type>,
    pub ident_defs: HashMap<(usize, usize), Span>,
}

#[derive(Debug, Clone)]
struct Binding {
    ty: Type,
    mutable: bool,
    def_span: Span,
}

pub fn check(source: &SourceFile, program: Program) -> Result<CheckedProgram, Vec<Diagnostic>> {
    check_with_options(source, program, true)
}

/// Fast checker path skipping LSP-only `ident_types`/`ident_defs` SipHash tables (Amdahl #49).
pub fn check_fast(source: &SourceFile, program: Program) -> Result<CheckedProgram, Vec<Diagnostic>> {
    check_with_options(source, program, false)
}

fn check_with_options(
    source: &SourceFile,
    program: Program,
    record_lsp_info: bool,
) -> Result<CheckedProgram, Vec<Diagnostic>> {
    let (program, bound_checks) = crate::monomorph::monomorphize_program(source, program)?;
    let mut checker = Checker::new(source, record_lsp_info);
    checker.check_program(&program, &bound_checks);
    if checker.errors.is_empty() {
        Ok(CheckedProgram {
            program,
            schemas: checker.schemas,
            enums: checker.enums,
            functions: checker.functions,
            method_receivers: checker.method_receivers,
            resolved_type_args: checker.resolved_type_args,
            ident_types: checker.ident_types,
            ident_defs: checker.ident_defs,
        })
    } else {
        Err(checker.errors)
    }
}

struct Checker<'a> {
    source: &'a SourceFile,
    record_lsp_info: bool,
    schemas: HashMap<String, SchemaDef>,
    enums: HashMap<String, EnumDef>,
    traits: HashMap<String, TraitDecl>,
    trait_impls: HashSet<(String, String)>,
    functions: HashMap<String, FnSig>,
    method_receivers: HashMap<String, SelfKind>,
    fn_sig_syms: HashMap<String, HashSet<String>>,
    current_impl_target: Option<String>,
    in_defer: bool,
    resolved_type_args: HashMap<(usize, usize), Type>,
    ident_types: HashMap<(usize, usize), Type>,
    ident_defs: HashMap<(usize, usize), Span>,
    errors: Vec<Diagnostic>,
}

impl<'a> Checker<'a> {
    fn new(source: &'a SourceFile, record_lsp_info: bool) -> Self {
        Self {
            source,
            record_lsp_info,
            schemas: HashMap::new(),
            enums: HashMap::new(),
            traits: HashMap::new(),
            trait_impls: HashSet::new(),
            functions: HashMap::new(),
            method_receivers: HashMap::new(),
            fn_sig_syms: HashMap::new(),
            current_impl_target: None,
            in_defer: false,
            resolved_type_args: HashMap::new(),
            ident_types: HashMap::new(),
            ident_defs: HashMap::new(),
            errors: Vec::new(),
        }
    }

    #[inline(always)]
    pub(super) fn record_ident(&mut self, span: Span, ty: &Type, def_span: Span) {
        if self.record_lsp_info {
            self.ident_types.insert((span.line, span.col), ty.clone());
            self.ident_defs.insert((span.line, span.col), def_span);
        }
    }

    fn error(&mut self, code: &str, span: Span, msg: impl Into<String>, help: Option<String>) {
        self.errors.push(Diagnostic::from_source(
            code,
            "type",
            msg,
            self.source,
            span,
            help,
        ));
    }

    fn shape_error(&mut self, code: &str, span: Span, msg: impl Into<String>, help: Option<String>) {
        self.errors.push(Diagnostic::from_source(
            code,
            "shape",
            msg,
            self.source,
            span,
            help,
        ));
    }

    fn check_dim_eq(&mut self, span: Span, op_name: &str, a: &Dim, b: &Dim) -> bool {
        if a == b {
            return true;
        }
        if a.is_symbolic() || b.is_symbolic() {
            self.shape_error(
                codes::E0303_SYMBOLIC_DIM_CONFLICT,
                span,
                format!(
                    "dimensi simbolik '{}' tidak terbukti sama ('{}' vs '{}')",
                    op_name, a, b
                ),
                None,
            );
        } else {
            self.shape_error(
                codes::E0302_BROADCAST_SHAPE,
                span,
                format!("dimensi '{}' tidak cocok ('{}' vs '{}')", op_name, a, b),
                None,
            );
        }
        false
    }

    fn is_reserved_builtin(name: &str) -> bool {
        matches!(
            name,
            "print"
                | "len"
                | "str"
                | "int"
                | "float"
                | "append"
                | "join"
                | "assert"
                | "assert_eq"
                | "assert_near"
                | "zeros"
                | "ones"
                | "rand"
                | "relu"
                | "transpose"
                | "reshape"
                | "permute"
                | "concat"
                | "split"
                | "exp"
                | "log"
                | "sigmoid"
                | "silu"
                | "tanh"
                | "softmax"
                | "rmsnorm"
                | "embed"
                | "rope"
                | "cache_write"
                | "kv_attention"
                | "causal_attention"
                | "argmax"
                | "sum"
                | "mean"
                | "mse_loss"
                | "cross_entropy"
                | "topk"
                | "l2_norm"
                | "cosine_sim"
                | "autograd"
                | "py"
                | "llm"
                | "calibrate"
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
                | "math"
                | "crypto"
                | "regex"
                | "url"
                | "gzip"
                | "zip"
                | "os"
                | "proc"
                | "chan"
                | "unix"
                | "ffi"
                | "bytes"
                | "i64"
                | "f32"
                | "f64"
                | "bool"
                | "Bytes"
                | "list"
                | "map"
                | "Option"
                | "Result"
                | "Some"
                | "None"
                | "Ok"
                | "Err"
                | "Task"
                | "RwLock"
                | "AtomicI64"
                | "AtomicBool"
                | "AtomicF64"
                | "Calibrated"
                | "error"
                | "Request"
                | "Response"
                | "ProcResult"
                | "ChildProc"
                | "UnixListener"
                | "UnixStream"
                | "TcpListener"
                | "TcpStream"
                | "UdpSocket"
                | "WsListener"
                | "WsConn"
                | "Ptr"
                | "Self"
        )
    }

    fn check_program(
        &mut self,
        program: &Program,
        bound_checks: &[crate::monomorph::TraitBoundCheck],
    ) {
        // Register schema and enum names first so mutual and forward references can resolve.
        let mut schema_decls = Vec::new();
        let mut enum_decls = Vec::new();
        let mut impl_decls = Vec::new();
        let mut fn_decls = Vec::new();
        let mut extern_decls = Vec::new();
        let mut test_decls = Vec::new();
        for item in &program.items {
            match item {
                Item::Import(imp) => {
                    self.error(
                        codes::E0204_MODULE_ERROR,
                        imp.span,
                        "deklarasi import hanya dapat diselesaikan melalui file path (gunakan CLI atau check_file)",
                        None,
                    );
                }
                Item::Schema(s) => {
                    if Self::is_reserved_builtin(&s.name) {
                        self.error(
                            codes::E0309_DUPLICATE_DECL,
                            s.name_span,
                            format!("nama schema '{}' bentrok dengan nama bawaan bahasa", s.name),
                            None,
                        );
                        continue;
                    }
                    if self.schemas.contains_key(&s.name) || self.enums.contains_key(&s.name) {
                        self.error(
                            codes::E0309_DUPLICATE_DECL,
                            s.name_span,
                            format!("schema '{}' sudah dideklarasikan sebelumnya", s.name),
                            None,
                        );
                        continue;
                    }
                    self.schemas.insert(
                        s.name.clone(),
                        SchemaDef {
                            name: s.name.clone(),
                            fields: Vec::new(),
                            field_map: HashMap::new(),
                        },
                    );
                    schema_decls.push(s);
                }
                Item::Enum(e) => {
                    if Self::is_reserved_builtin(&e.name) {
                        self.error(
                            codes::E0309_DUPLICATE_DECL,
                            e.name_span,
                            format!("nama enum '{}' bentrok dengan nama bawaan bahasa", e.name),
                            None,
                        );
                        continue;
                    }
                    if self.schemas.contains_key(&e.name) || self.enums.contains_key(&e.name) {
                        self.error(
                            codes::E0309_DUPLICATE_DECL,
                            e.name_span,
                            format!("enum '{}' sudah dideklarasikan sebelumnya", e.name),
                            None,
                        );
                        continue;
                    }
                    if e.variants.is_empty() {
                        self.error(
                            codes::E0202_EXPECTED_ELEMENT,
                            e.span,
                            format!("enum '{}' harus memiliki minimal 1 varian", e.name),
                            None,
                        );
                        continue;
                    }
                    self.enums.insert(
                        e.name.clone(),
                        EnumDef {
                            name: e.name.clone(),
                            variants: Vec::new(),
                            variant_map: HashMap::new(),
                        },
                    );
                    enum_decls.push(e);
                }
                Item::Trait(tr) => {
                    if Self::is_reserved_builtin(&tr.name) {
                        self.error(
                            codes::E0309_DUPLICATE_DECL,
                            tr.name_span,
                            format!("nama trait '{}' bentrok dengan nama bawaan bahasa", tr.name),
                            None,
                        );
                        continue;
                    }
                    if self.schemas.contains_key(&tr.name)
                        || self.enums.contains_key(&tr.name)
                        || self.traits.contains_key(&tr.name)
                    {
                        self.error(
                            codes::E0309_DUPLICATE_DECL,
                            tr.name_span,
                            format!("nama '{}' sudah dideklarasikan sebelumnya", tr.name),
                            None,
                        );
                        continue;
                    }
                    self.traits.insert(tr.name.clone(), tr.clone());
                }
                Item::Impl(imp) => impl_decls.push(imp),
                Item::Fn(f) => fn_decls.push(f),
                Item::ExternFn(ef) => extern_decls.push(ef),
                Item::Test(t) => test_decls.push(t),
            }
        }

        for s in schema_decls {
            let mut fields = Vec::new();
            let mut field_map = HashMap::new();
            for field in &s.fields {
                if field_map.contains_key(&field.name) {
                    self.error(
                        codes::E0309_DUPLICATE_DECL,
                        field.name_span,
                        format!(
                            "field '{}' duplikat di schema '{}'",
                            field.name, s.name
                        ),
                        None,
                    );
                    continue;
                }
                if let Some(ty) = self.resolve_schema_type(&field.ty) {
                    field_map.insert(field.name.clone(), ty.clone());
                    fields.push((field.name.clone(), ty));
                }
            }
            if let Some(def) = self.schemas.get_mut(&s.name) {
                def.fields = fields;
                def.field_map = field_map;
            }
        }

        for e in enum_decls {
            let mut variants = Vec::new();
            let mut variant_map = HashMap::new();
            for var in &e.variants {
                if variant_map.contains_key(&var.name) {
                    self.error(
                        codes::E0309_DUPLICATE_DECL,
                        var.name_span,
                        format!("varian '{}' duplikat di enum '{}'", var.name, e.name),
                        None,
                    );
                    continue;
                }
                let mut ftypes = Vec::with_capacity(var.fields.len());
                let mut ok = true;
                for ann in &var.fields {
                    if let Some(ty) = self.resolve_schema_type(ann) {
                        ftypes.push(ty);
                    } else {
                        ok = false;
                    }
                }
                if ok {
                    variant_map.insert(var.name.clone(), ftypes.clone());
                    variants.push((var.name.clone(), ftypes));
                }
            }
            if let Some(def) = self.enums.get_mut(&e.name) {
                def.variants = variants;
                def.variant_map = variant_map;
            }
        }

        // Detect schema reference cycles (direct or via list) so JSON schema generation is always acyclic
        let schema_names: Vec<String> = self.schemas.keys().cloned().collect();
        for name in schema_names {
            let mut visiting = HashSet::new();
            let mut visited = HashSet::new();
            if self.has_schema_cycle(&name, &mut visiting, &mut visited) {
                if let Some(decl) = program.items.iter().find_map(|it| match it {
                    Item::Schema(sd) if sd.name == name => Some(sd),
                    _ => None,
                }) {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        decl.name_span,
                        format!("schema '{}' memiliki siklus referensi field rekursif", name),
                        Some("hindari referensi siklik antar schema pada MVP".to_string()),
                    );
                }
            }
        }

        // Collect function signatures before checking bodies so mutual calls resolve.
        for f in &fn_decls {
            if Self::is_reserved_builtin(&f.name) {
                self.error(
                    codes::E0309_DUPLICATE_DECL,
                    f.name_span,
                    format!("nama fungsi '{}' bentrok dengan nama bawaan bahasa", f.name),
                    None,
                );
                continue;
            }
            if self.schemas.contains_key(&f.name)
                || self.enums.contains_key(&f.name)
                || self.functions.contains_key(&f.name)
            {
                self.error(
                    codes::E0309_DUPLICATE_DECL,
                    f.name_span,
                    format!("fungsi '{}' sudah dideklarasikan sebelumnya", f.name),
                    None,
                );
                continue;
            }

            let mut sig_syms = HashSet::new();
            let mut params = Vec::new();
            let mut seen_params = HashSet::new();
            for p in &f.params {
                if !seen_params.insert(p.name.clone()) {
                    self.error(
                        codes::E0309_DUPLICATE_DECL,
                        p.name_span,
                        format!("parameter '{}' duplikat di fungsi '{}'", p.name, f.name),
                        None,
                    );
                    continue;
                }
                if let Some(ty) = self.resolve_sig_param_type(&p.ty, &mut sig_syms) {
                    params.push((p.name.clone(), ty));
                }
            }

            let return_type = match &f.return_type {
                Some(rt) => self
                    .resolve_sig_return_type(rt, &sig_syms)
                    .unwrap_or(Type::Void),
                None => Type::Void,
            };

            if f.name == "main" {
                if !params.is_empty() {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        f.name_span,
                        "fungsi 'main' tidak boleh memiliki parameter",
                        None,
                    );
                }
                if return_type != Type::Void {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        f.name_span,
                        "fungsi 'main' tidak boleh mengembalikan nilai",
                        None,
                    );
                }
            }

            self.fn_sig_syms.insert(f.name.clone(), sig_syms);
            self.functions.insert(
                f.name.clone(),
                FnSig {
                    name: f.name.clone(),
                    params,
                    return_type,
                    is_extern: false,
                },
            );
        }

        for ef in &extern_decls {
            if Self::is_reserved_builtin(&ef.name) {
                self.error(
                    codes::E0309_DUPLICATE_DECL,
                    ef.name_span,
                    format!("nama extern fn '{}' bentrok dengan nama bawaan bahasa", ef.name),
                    None,
                );
                continue;
            }
            if ef.name == "main" {
                self.error(
                    codes::E0309_DUPLICATE_DECL,
                    ef.name_span,
                    "fungsi 'main' tidak boleh dideklarasikan sebagai 'extern fn'",
                    None,
                );
                continue;
            }
            if self.schemas.contains_key(&ef.name)
                || self.enums.contains_key(&ef.name)
                || self.functions.contains_key(&ef.name)
            {
                self.error(
                    codes::E0309_DUPLICATE_DECL,
                    ef.name_span,
                    format!("fungsi '{}' sudah dideklarasikan sebelumnya", ef.name),
                    None,
                );
                continue;
            }

            let mut sig_syms = HashSet::new();
            let mut params = Vec::new();
            let mut seen_params = HashSet::new();
            for p in &ef.params {
                if !seen_params.insert(p.name.clone()) {
                    self.error(
                        codes::E0309_DUPLICATE_DECL,
                        p.name_span,
                        format!("parameter '{}' duplikat di extern fn '{}'", p.name, ef.name),
                        None,
                    );
                    continue;
                }
                if let Some(ty) = self.resolve_sig_param_type(&p.ty, &mut sig_syms) {
                    if !self.is_c_ffi_type(&ty, false) {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            p.ty.span(),
                            format!(
                                "tipe parameter '{}' ({}) tidak didukung di 'extern fn'",
                                p.name, ty
                            ),
                            Some(
                                "extern fn hanya mendukung tipe ABI C: i64, f32, bool, str, Ptr, void, f32[...], dan schema C-ABI datar"
                                    .to_string(),
                            ),
                        );
                    } else {
                        params.push((p.name.clone(), ty));
                    }
                }
            }

            let return_type = match &ef.return_type {
                Some(rt) => {
                    let t = self
                        .resolve_sig_return_type(rt, &sig_syms)
                        .unwrap_or(Type::Void);
                    if !self.is_c_ffi_type(&t, true) {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            rt.span(),
                            format!(
                                "tipe kembalian extern fn '{}' ({}) tidak didukung di ABI C",
                                ef.name, t
                            ),
                            Some(
                                "extern fn hanya mendukung tipe ABI C: i64, f32, bool, str, Ptr, void, f32[...], dan schema C-ABI datar"
                                    .to_string(),
                            ),
                        );
                    }
                    t
                }
                None => Type::Void,
            };

            self.fn_sig_syms.insert(ef.name.clone(), sig_syms);
            self.functions.insert(
                ef.name.clone(),
                FnSig {
                    name: ef.name.clone(),
                    params,
                    return_type,
                    is_extern: true,
                },
            );
        }

        for imp in &impl_decls {
            let is_schema = self.schemas.contains_key(&imp.target);
            let is_enum = self.enums.contains_key(&imp.target);
            if !is_schema && !is_enum {
                self.error(
                    codes::E0307_UNDEFINED_SYMBOL,
                    imp.target_span,
                    format!("target impl '{}' bukan schema atau enum yang terdefinisi", imp.target),
                    None,
                );
                continue;
            }
            self.current_impl_target = Some(imp.target.clone());
            for method in &imp.methods {
                let f = &method.func;
                if is_enum
                    && self
                        .enums
                        .get(&imp.target)
                        .is_some_and(|e| e.variant_map.contains_key(&f.name))
                {
                    self.error(
                        codes::E0309_DUPLICATE_DECL,
                        f.name_span,
                        format!(
                            "nama method '{}::{}' bentrok dengan varian enum '{}'",
                            imp.target, f.name, imp.target
                        ),
                        None,
                    );
                    continue;
                }
                let key = impl_method_key(&imp.target, &f.name);
                if self.functions.contains_key(&key) {
                    self.error(
                        codes::E0309_DUPLICATE_DECL,
                        f.name_span,
                        format!("method '{}' sudah dideklarasikan sebelumnya", key),
                        None,
                    );
                    continue;
                }

                let mut sig_syms = HashSet::new();
                let mut params = Vec::new();
                let mut seen_params = HashSet::new();
                for p in &f.params {
                    if !seen_params.insert(p.name.clone()) {
                        self.error(
                            codes::E0309_DUPLICATE_DECL,
                            p.name_span,
                            format!("parameter '{}' duplikat di method '{}'", p.name, key),
                            None,
                        );
                        continue;
                    }
                    if let Some(ty) = self.resolve_sig_param_type(&p.ty, &mut sig_syms) {
                        params.push((p.name.clone(), ty));
                    }
                }
                let return_type = match &f.return_type {
                    Some(rt) => self
                        .resolve_sig_return_type(rt, &sig_syms)
                        .unwrap_or(Type::Void),
                    None => Type::Void,
                };
                self.fn_sig_syms.insert(key.clone(), sig_syms);
                self.method_receivers.insert(key.clone(), method.self_kind);
                self.functions.insert(
                    key.clone(),
                    FnSig {
                        name: key,
                        params,
                        return_type,
                        is_extern: false,
                    },
                );
            }
            if let Some(ref trait_name) = imp.trait_name {
                let trait_span = imp.trait_span.unwrap_or(imp.span);
                if let Some(tr) = self.traits.get(trait_name).cloned() {
                    let mut all_ok = true;
                    for req_m in &tr.methods {
                        let mkey = impl_method_key(&imp.target, &req_m.name);
                        let Some(impl_sig) = self.functions.get(&mkey).cloned() else {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                imp.span,
                                format!(
                                    "impl '{}' untuk '{}' tidak mengimplementasikan method '{}' dari trait '{}'",
                                    trait_name, imp.target, req_m.name, trait_name
                                ),
                                None,
                            );
                            all_ok = false;
                            continue;
                        };
                        let impl_self = self
                            .method_receivers
                            .get(&mkey)
                            .copied()
                            .unwrap_or(SelfKind::None);
                        if impl_self != req_m.self_kind {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                imp.span,
                                format!(
                                    "method '{}::{}' memiliki modifier 'self' yang tidak cocok dengan trait '{}'",
                                    imp.target, req_m.name, trait_name
                                ),
                                None,
                            );
                            all_ok = false;
                        }
                        let mut req_sig_syms = HashSet::new();
                        let mut req_params = Vec::new();
                        for p in &req_m.params {
                            if let Some(ty) = self.resolve_sig_param_type(&p.ty, &mut req_sig_syms) {
                                req_params.push(ty);
                            }
                        }
                        let req_ret = match &req_m.return_type {
                            Some(rt) => self
                                .resolve_sig_return_type(rt, &req_sig_syms)
                                .unwrap_or(Type::Void),
                            None => Type::Void,
                        };
                        if impl_sig.params.len() != req_params.len()
                            || impl_sig
                                .params
                                .iter()
                                .zip(req_params.iter())
                                .any(|((_, a), b)| a != b)
                            || impl_sig.return_type != req_ret
                        {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                imp.span,
                                format!(
                                    "signature method '{}::{}' tidak sesuai dengan deklarasi di trait '{}'",
                                    imp.target, req_m.name, trait_name
                                ),
                                None,
                            );
                            all_ok = false;
                        }
                    }
                    if all_ok {
                        self.trait_impls
                            .insert((imp.target.clone(), trait_name.clone()));
                    }
                } else {
                    self.error(
                        codes::E0307_UNDEFINED_SYMBOL,
                        trait_span,
                        format!("trait '{}' tidak ditemukan", trait_name),
                        None,
                    );
                }
            }
            self.current_impl_target = None;
        }

        self.check_trait_bounds(bound_checks);

        for f in fn_decls {
            if let (Some(sig), Some(sig_syms)) = (
                self.functions.get(&f.name).cloned(),
                self.fn_sig_syms.get(&f.name).cloned(),
            ) {
                self.check_fn_body(f, &sig, &sig_syms);
            }
        }

        for imp in impl_decls {
            self.current_impl_target = Some(imp.target.clone());
            for method in &imp.methods {
                let key = impl_method_key(&imp.target, &method.func.name);
                if let (Some(sig), Some(sig_syms)) = (
                    self.functions.get(&key).cloned(),
                    self.fn_sig_syms.get(&key).cloned(),
                ) {
                    self.check_fn_body_with_self(&method.func, &sig, &sig_syms, method.self_kind);
                }
            }
            self.current_impl_target = None;
        }

        let mut seen_tests = HashSet::new();
        for t in test_decls {
            let (orig_file, _) = self.source.locate_line(t.span.line);
            if !seen_tests.insert((orig_file, t.name.clone())) {
                self.error(
                    codes::E0309_DUPLICATE_DECL,
                    t.name_span,
                    format!("test '{}' sudah dideklarasikan sebelumnya", t.name),
                    None,
                );
                continue;
            }
            let mut ctx = FnCtx {
                sig: FnSig {
                    name: format!("test \"{}\"", t.name),
                    params: Vec::new(),
                    return_type: Type::Void,
                    is_extern: false,
                },
                sig_syms: HashSet::new(),
                runtime_syms: HashSet::new(),
                scopes: ScopeStack::new(),
                loop_depth: 0,
            };
            self.check_block(&t.body, &mut ctx, false);
        }
    }

    fn check_trait_bounds(&mut self, bound_checks: &[crate::monomorph::TraitBoundCheck]) {
        for bc in bound_checks {
            if !self.traits.contains_key(&bc.trait_name) {
                self.error(
                    codes::E0307_UNDEFINED_SYMBOL,
                    bc.span,
                    format!("trait '{}' pada trait bound tidak ditemukan", bc.trait_name),
                    None,
                );
                continue;
            }
            if let Some(ty) = self.resolve_schema_type(&bc.concrete_ty) {
                let type_name = match &ty {
                    Type::Schema(n) | Type::Enum(n) => n.clone(),
                    other => other.to_string(),
                };
                if !self
                    .trait_impls
                    .contains(&(type_name.clone(), bc.trait_name.clone()))
                {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        bc.span,
                        format!(
                            "tipe '{}' tidak mengimplementasikan trait '{}'",
                            type_name, bc.trait_name
                        ),
                        None,
                    );
                }
            }
        }
    }

    pub(super) fn is_c_ffi_type(&self, ty: &Type, allow_void: bool) -> bool {
        let mut visiting = HashSet::new();
        self.is_c_ffi_type_rec(ty, allow_void, &mut visiting)
    }

    fn is_c_ffi_type_rec(
        &self,
        ty: &Type,
        allow_void: bool,
        visiting: &mut HashSet<String>,
    ) -> bool {
        match ty {
            Type::I64 | Type::F32 | Type::F64 | Type::Bool | Type::Str | Type::Ptr | Type::Tensor(_) => true,
            Type::Void => allow_void,
            Type::Schema(name) => {
                if !visiting.insert(name.clone()) {
                    return false;
                }
                let ok = self.schemas.get(name).is_some_and(|def| {
                    def.fields
                        .iter()
                        .all(|(_, fty)| self.is_c_ffi_type_rec(fty, false, visiting))
                });
                visiting.remove(name);
                ok
            }
            _ => false,
        }
    }

    fn has_schema_cycle(
        &self,
        name: &str,
        visiting: &mut HashSet<String>,
        visited: &mut HashSet<String>,
    ) -> bool {
        if visited.contains(name) {
            return false;
        }
        if !visiting.insert(name.to_string()) {
            return true;
        }
        let mut visiting_enums = HashSet::new();
        if let Some(def) = self.schemas.get(name) {
            for (_, ty) in &def.fields {
                if self.type_has_schema_cycle(ty, visiting, visited, &mut visiting_enums) {
                    return true;
                }
            }
        }
        visiting.remove(name);
        visited.insert(name.to_string());
        false
    }

    fn check_map_key_type(&mut self, span: Span, key_ty: &Type) -> bool {
        if matches!(key_ty, Type::Str | Type::I64 | Type::Bool) {
            true
        } else {
            self.error(
                codes::E0306_TYPE_MISMATCH,
                span,
                format!(
                    "key pada 'map[K, V]' hanya mendukung 'str', 'i64', atau 'bool', ditemukan {}",
                    key_ty
                ),
                Some("gunakan key bertipe str, i64, atau bool pada map".to_string()),
            );
            false
        }
    }

    fn type_has_schema_cycle(
        &self,
        ty: &Type,
        visiting: &mut HashSet<String>,
        visited: &mut HashSet<String>,
        visiting_enums: &mut HashSet<String>,
    ) -> bool {
        match ty {
            Type::Schema(other) => self.has_schema_cycle(other, visiting, visited),
            Type::Enum(ename) => {
                if !visiting_enums.insert(ename.clone()) {
                    return false;
                }
                let cyc = self.enums.get(ename).is_some_and(|ed| {
                    ed.variants.iter().any(|(_, ftys)| {
                        ftys.iter().any(|ft| {
                            self.type_has_schema_cycle(ft, visiting, visited, visiting_enums)
                        })
                    })
                });
                visiting_enums.remove(ename);
                cyc
            }
            Type::List(inner)
            | Type::Task(inner)
            | Type::Chan(inner)
            | Type::Mutex(inner)
            | Type::RwLock(inner)
            | Type::Calibrated(inner)
            | Type::Option(inner) => {
                self.type_has_schema_cycle(inner, visiting, visited, visiting_enums)
            }
            Type::Map(k, v) | Type::Result(k, v) => {
                self.type_has_schema_cycle(k, visiting, visited, visiting_enums)
                    || self.type_has_schema_cycle(v, visiting, visited, visiting_enums)
            }
            _ => false,
        }
    }

    fn resolve_named_type(&mut self, name: &str, sp: Span) -> Option<Type> {
        let resolved_name = if name == "Self" {
            if let Some(ref target) = self.current_impl_target {
                target.as_str()
            } else {
                self.error(
                    codes::E0307_UNDEFINED_SYMBOL,
                    sp,
                    "'Self' hanya dapat digunakan di dalam blok 'impl'",
                    None,
                );
                return None;
            }
        } else {
            name
        };
        if self.schemas.contains_key(resolved_name) {
            Some(Type::Schema(resolved_name.to_string()))
        } else if self.enums.contains_key(resolved_name) {
            Some(Type::Enum(resolved_name.to_string()))
        } else {
            self.error(
                codes::E0307_UNDEFINED_SYMBOL,
                sp,
                format!("tipe, schema, atau enum '{}' tidak ditemukan", resolved_name),
                None,
            );
            None
        }
    }

    fn resolve_schema_type(&mut self, ann: &TypeAnn) -> Option<Type> {
        match ann {
            TypeAnn::I64(_) => Some(Type::I64),
            TypeAnn::F32(_) => Some(Type::F32),
            TypeAnn::F64(_) => Some(Type::F64),
            TypeAnn::Bool(_) => Some(Type::Bool),
            TypeAnn::Str(_) => Some(Type::Str),
            TypeAnn::Bytes(_) => Some(Type::Bytes),
            TypeAnn::Ptr(_) => Some(Type::Ptr),
            TypeAnn::Request(sp)
            | TypeAnn::Response(sp)
            | TypeAnn::ProcResult(sp)
            | TypeAnn::ChildProc(sp)
            | TypeAnn::UnixListener(sp)
            | TypeAnn::UnixStream(sp)
            | TypeAnn::TcpListener(sp)
            | TypeAnn::TcpStream(sp)
            | TypeAnn::UdpSocket(sp)
            | TypeAnn::WsListener(sp)
            | TypeAnn::WsConn(sp) => {
                self.error(
                    codes::E0306_TYPE_MISMATCH,
                    *sp,
                    "field schema tidak boleh bertipe Request, Response, ProcResult, ChildProc, socket, atau WebSocket",
                    None,
                );
                None
            }
            TypeAnn::List(inner, _) => Some(Type::List(Box::new(self.resolve_schema_type(inner)?))),
            TypeAnn::Map(k, v, sp) => {
                let kt = self.resolve_schema_type(k)?;
                if !self.check_map_key_type(*sp, &kt) {
                    return None;
                }
                let vt = self.resolve_schema_type(v)?;
                Some(Type::Map(Box::new(kt), Box::new(vt)))
            }
            TypeAnn::Option(inner, _) => Some(Type::Option(Box::new(
                self.resolve_schema_type(inner)?,
            ))),
            TypeAnn::Result(ok, err, _) => Some(Type::Result(
                Box::new(self.resolve_schema_type(ok)?),
                Box::new(self.resolve_schema_type(err)?),
            )),
            TypeAnn::Task(sp_inner, sp)
            | TypeAnn::Chan(sp_inner, sp)
            | TypeAnn::Mutex(sp_inner, sp)
            | TypeAnn::RwLock(sp_inner, sp)
            | TypeAnn::Calibrated(sp_inner, sp) => {
                let _ = sp_inner;
                self.error(
                    codes::E0306_TYPE_MISMATCH,
                    *sp,
                    "field schema tidak boleh bertipe Task, chan, Mutex, RwLock, Atomic, atau Calibrated",
                    None,
                );
                None
            }
            TypeAnn::AtomicI64(sp) | TypeAnn::AtomicBool(sp) | TypeAnn::AtomicF64(sp) => {
                self.error(
                    codes::E0306_TYPE_MISMATCH,
                    *sp,
                    "field schema tidak boleh bertipe AtomicI64, AtomicBool, atau AtomicF64",
                    None,
                );
                None
            }
            TypeAnn::Tensor(dims, _) => {
                let mut out = Vec::with_capacity(dims.len());
                for d in dims {
                    let dim = self.resolve_schema_dim(d)?;
                    out.push(dim);
                }
                Some(Type::Tensor(out))
            }
            TypeAnn::Fn { params, ret, .. } => {
                let mut ptys = Vec::with_capacity(params.len());
                for p in params {
                    ptys.push(self.resolve_schema_type(p)?);
                }
                let rty = match ret {
                    Some(r) => self.resolve_schema_type(r)?,
                    None => Type::Void,
                };
                Some(Type::Fn(ptys, Box::new(rty)))
            }
            TypeAnn::Generic(name, _, sp) => {
                self.error(
                    codes::E0307_UNDEFINED_SYMBOL,
                    *sp,
                    format!("tipe generik '{}' belum terspesialisasi", name),
                    None,
                );
                None
            }
            TypeAnn::Named(name, sp) => self.resolve_named_type(name, *sp),
        }
    }

    fn resolve_sig_param_type(
        &mut self,
        ann: &TypeAnn,
        sig_syms: &mut HashSet<String>,
    ) -> Option<Type> {
        match ann {
            TypeAnn::I64(_) => Some(Type::I64),
            TypeAnn::F32(_) => Some(Type::F32),
            TypeAnn::F64(_) => Some(Type::F64),
            TypeAnn::Bool(_) => Some(Type::Bool),
            TypeAnn::Str(_) => Some(Type::Str),
            TypeAnn::Bytes(_) => Some(Type::Bytes),
            TypeAnn::Request(_) => Some(Type::Request),
            TypeAnn::Response(_) => Some(Type::Response),
            TypeAnn::ProcResult(_) => Some(Type::ProcResult),
            TypeAnn::ChildProc(_) => Some(Type::ChildProc),
            TypeAnn::UnixListener(_) => Some(Type::UnixListener),
            TypeAnn::UnixStream(_) => Some(Type::UnixStream),
            TypeAnn::TcpListener(_) => Some(Type::TcpListener),
            TypeAnn::TcpStream(_) => Some(Type::TcpStream),
            TypeAnn::UdpSocket(_) => Some(Type::UdpSocket),
            TypeAnn::WsListener(_) => Some(Type::WsListener),
            TypeAnn::WsConn(_) => Some(Type::WsConn),
            TypeAnn::Ptr(_) => Some(Type::Ptr),
            TypeAnn::List(inner, _) => Some(Type::List(Box::new(
                self.resolve_sig_param_type(inner, sig_syms)?,
            ))),
            TypeAnn::Map(k, v, sp) => {
                let kt = self.resolve_sig_param_type(k, sig_syms)?;
                if !self.check_map_key_type(*sp, &kt) {
                    return None;
                }
                let vt = self.resolve_sig_param_type(v, sig_syms)?;
                Some(Type::Map(Box::new(kt), Box::new(vt)))
            }
            TypeAnn::Option(inner, _) => Some(Type::Option(Box::new(
                self.resolve_sig_param_type(inner, sig_syms)?,
            ))),
            TypeAnn::Result(ok, err, _) => Some(Type::Result(
                Box::new(self.resolve_sig_param_type(ok, sig_syms)?),
                Box::new(self.resolve_sig_param_type(err, sig_syms)?),
            )),
            TypeAnn::Task(inner, _) => Some(Type::Task(Box::new(
                self.resolve_sig_param_type(inner, sig_syms)?,
            ))),
            TypeAnn::Chan(inner, _) => Some(Type::Chan(Box::new(
                self.resolve_sig_param_type(inner, sig_syms)?,
            ))),
            TypeAnn::Mutex(inner, _) => Some(Type::Mutex(Box::new(
                self.resolve_sig_param_type(inner, sig_syms)?,
            ))),
            TypeAnn::RwLock(inner, _) => Some(Type::RwLock(Box::new(
                self.resolve_sig_param_type(inner, sig_syms)?,
            ))),
            TypeAnn::AtomicI64(_) => Some(Type::AtomicI64),
            TypeAnn::AtomicBool(_) => Some(Type::AtomicBool),
            TypeAnn::AtomicF64(_) => Some(Type::AtomicF64),
            TypeAnn::Calibrated(inner, _) => Some(Type::Calibrated(Box::new(
                self.resolve_sig_param_type(inner, sig_syms)?,
            ))),
            TypeAnn::Tensor(dims, _) => {
                let mut out = Vec::with_capacity(dims.len());
                for d in dims {
                    out.push(self.resolve_sig_param_dim(d, sig_syms)?);
                }
                Some(Type::Tensor(out))
            }
            TypeAnn::Fn { params, ret, .. } => {
                let mut ptys = Vec::with_capacity(params.len());
                for p in params {
                    ptys.push(self.resolve_sig_param_type(p, sig_syms)?);
                }
                let rty = match ret {
                    Some(r) => self.resolve_sig_param_type(r, sig_syms)?,
                    None => Type::Void,
                };
                Some(Type::Fn(ptys, Box::new(rty)))
            }
            TypeAnn::Generic(name, _, sp) => {
                self.error(
                    codes::E0307_UNDEFINED_SYMBOL,
                    *sp,
                    format!("tipe generik '{}' belum terspesialisasi", name),
                    None,
                );
                None
            }
            TypeAnn::Named(name, sp) => self.resolve_named_type(name, *sp),
        }
    }

    fn resolve_sig_return_type(
        &mut self,
        ann: &TypeAnn,
        sig_syms: &HashSet<String>,
    ) -> Option<Type> {
        match ann {
            TypeAnn::I64(_) => Some(Type::I64),
            TypeAnn::F32(_) => Some(Type::F32),
            TypeAnn::F64(_) => Some(Type::F64),
            TypeAnn::Bool(_) => Some(Type::Bool),
            TypeAnn::Str(_) => Some(Type::Str),
            TypeAnn::Bytes(_) => Some(Type::Bytes),
            TypeAnn::Request(_) => Some(Type::Request),
            TypeAnn::Response(_) => Some(Type::Response),
            TypeAnn::ProcResult(_) => Some(Type::ProcResult),
            TypeAnn::ChildProc(_) => Some(Type::ChildProc),
            TypeAnn::UnixListener(_) => Some(Type::UnixListener),
            TypeAnn::UnixStream(_) => Some(Type::UnixStream),
            TypeAnn::TcpListener(_) => Some(Type::TcpListener),
            TypeAnn::TcpStream(_) => Some(Type::TcpStream),
            TypeAnn::UdpSocket(_) => Some(Type::UdpSocket),
            TypeAnn::WsListener(_) => Some(Type::WsListener),
            TypeAnn::WsConn(_) => Some(Type::WsConn),
            TypeAnn::Ptr(_) => Some(Type::Ptr),
            TypeAnn::List(inner, _) => Some(Type::List(Box::new(
                self.resolve_sig_return_type(inner, sig_syms)?,
            ))),
            TypeAnn::Map(k, v, sp) => {
                let kt = self.resolve_sig_return_type(k, sig_syms)?;
                if !self.check_map_key_type(*sp, &kt) {
                    return None;
                }
                let vt = self.resolve_sig_return_type(v, sig_syms)?;
                Some(Type::Map(Box::new(kt), Box::new(vt)))
            }
            TypeAnn::Option(inner, _) => Some(Type::Option(Box::new(
                self.resolve_sig_return_type(inner, sig_syms)?,
            ))),
            TypeAnn::Result(ok, err, _) => Some(Type::Result(
                Box::new(self.resolve_sig_return_type(ok, sig_syms)?),
                Box::new(self.resolve_sig_return_type(err, sig_syms)?),
            )),
            TypeAnn::Task(inner, _) => Some(Type::Task(Box::new(
                self.resolve_sig_return_type(inner, sig_syms)?,
            ))),
            TypeAnn::Chan(inner, _) => Some(Type::Chan(Box::new(
                self.resolve_sig_return_type(inner, sig_syms)?,
            ))),
            TypeAnn::Mutex(inner, _) => Some(Type::Mutex(Box::new(
                self.resolve_sig_return_type(inner, sig_syms)?,
            ))),
            TypeAnn::RwLock(inner, _) => Some(Type::RwLock(Box::new(
                self.resolve_sig_return_type(inner, sig_syms)?,
            ))),
            TypeAnn::AtomicI64(_) => Some(Type::AtomicI64),
            TypeAnn::AtomicBool(_) => Some(Type::AtomicBool),
            TypeAnn::AtomicF64(_) => Some(Type::AtomicF64),
            TypeAnn::Calibrated(inner, _) => Some(Type::Calibrated(Box::new(
                self.resolve_sig_return_type(inner, sig_syms)?,
            ))),
            TypeAnn::Tensor(dims, _) => {
                let mut out = Vec::with_capacity(dims.len());
                for d in dims {
                    out.push(self.resolve_sig_return_dim(d, sig_syms)?);
                }
                Some(Type::Tensor(out))
            }
            TypeAnn::Fn { params, ret, .. } => {
                let mut ptys = Vec::with_capacity(params.len());
                for p in params {
                    ptys.push(self.resolve_sig_return_type(p, sig_syms)?);
                }
                let rty = match ret {
                    Some(r) => self.resolve_sig_return_type(r, sig_syms)?,
                    None => Type::Void,
                };
                Some(Type::Fn(ptys, Box::new(rty)))
            }
            TypeAnn::Generic(name, _, sp) => {
                self.error(
                    codes::E0307_UNDEFINED_SYMBOL,
                    *sp,
                    format!("tipe generik '{}' belum terspesialisasi", name),
                    None,
                );
                None
            }
            TypeAnn::Named(name, sp) => self.resolve_named_type(name, *sp),
        }
    }

    fn resolve_body_type_ann(
        &mut self,
        ann: &TypeAnn,
        sig_syms: &HashSet<String>,
        runtime_syms: &mut HashSet<String>,
    ) -> Option<Type> {
        match ann {
            TypeAnn::I64(_) => Some(Type::I64),
            TypeAnn::F32(_) => Some(Type::F32),
            TypeAnn::F64(_) => Some(Type::F64),
            TypeAnn::Bool(_) => Some(Type::Bool),
            TypeAnn::Str(_) => Some(Type::Str),
            TypeAnn::Bytes(_) => Some(Type::Bytes),
            TypeAnn::Request(_) => Some(Type::Request),
            TypeAnn::Response(_) => Some(Type::Response),
            TypeAnn::ProcResult(_) => Some(Type::ProcResult),
            TypeAnn::ChildProc(_) => Some(Type::ChildProc),
            TypeAnn::UnixListener(_) => Some(Type::UnixListener),
            TypeAnn::UnixStream(_) => Some(Type::UnixStream),
            TypeAnn::TcpListener(_) => Some(Type::TcpListener),
            TypeAnn::TcpStream(_) => Some(Type::TcpStream),
            TypeAnn::UdpSocket(_) => Some(Type::UdpSocket),
            TypeAnn::WsListener(_) => Some(Type::WsListener),
            TypeAnn::WsConn(_) => Some(Type::WsConn),
            TypeAnn::Ptr(_) => Some(Type::Ptr),
            TypeAnn::List(inner, _) => Some(Type::List(Box::new(
                self.resolve_body_type_ann(inner, sig_syms, runtime_syms)?,
            ))),
            TypeAnn::Map(k, v, sp) => {
                let kt = self.resolve_body_type_ann(k, sig_syms, runtime_syms)?;
                if !self.check_map_key_type(*sp, &kt) {
                    return None;
                }
                let vt = self.resolve_body_type_ann(v, sig_syms, runtime_syms)?;
                Some(Type::Map(Box::new(kt), Box::new(vt)))
            }
            TypeAnn::Option(inner, _) => Some(Type::Option(Box::new(
                self.resolve_body_type_ann(inner, sig_syms, runtime_syms)?,
            ))),
            TypeAnn::Result(ok, err, _) => Some(Type::Result(
                Box::new(self.resolve_body_type_ann(ok, sig_syms, runtime_syms)?),
                Box::new(self.resolve_body_type_ann(err, sig_syms, runtime_syms)?),
            )),
            TypeAnn::Task(inner, _) => Some(Type::Task(Box::new(
                self.resolve_body_type_ann(inner, sig_syms, runtime_syms)?,
            ))),
            TypeAnn::Chan(inner, _) => Some(Type::Chan(Box::new(
                self.resolve_body_type_ann(inner, sig_syms, runtime_syms)?,
            ))),
            TypeAnn::Mutex(inner, _) => Some(Type::Mutex(Box::new(
                self.resolve_body_type_ann(inner, sig_syms, runtime_syms)?,
            ))),
            TypeAnn::RwLock(inner, _) => Some(Type::RwLock(Box::new(
                self.resolve_body_type_ann(inner, sig_syms, runtime_syms)?,
            ))),
            TypeAnn::AtomicI64(_) => Some(Type::AtomicI64),
            TypeAnn::AtomicBool(_) => Some(Type::AtomicBool),
            TypeAnn::AtomicF64(_) => Some(Type::AtomicF64),
            TypeAnn::Calibrated(inner, _) => Some(Type::Calibrated(Box::new(
                self.resolve_body_type_ann(inner, sig_syms, runtime_syms)?,
            ))),
            TypeAnn::Tensor(dims, _) => {
                let mut out = Vec::with_capacity(dims.len());
                for d in dims {
                    out.push(self.resolve_body_dim(d, sig_syms, runtime_syms)?);
                }
                Some(Type::Tensor(out))
            }
            TypeAnn::Fn { params, ret, .. } => {
                let mut ptys = Vec::with_capacity(params.len());
                for p in params {
                    ptys.push(self.resolve_body_type_ann(p, sig_syms, runtime_syms)?);
                }
                let rty = match ret {
                    Some(r) => self.resolve_body_type_ann(r, sig_syms, runtime_syms)?,
                    None => Type::Void,
                };
                Some(Type::Fn(ptys, Box::new(rty)))
            }
            TypeAnn::Generic(name, _, sp) => {
                self.error(
                    codes::E0307_UNDEFINED_SYMBOL,
                    *sp,
                    format!("tipe generik '{}' belum terspesialisasi", name),
                    None,
                );
                None
            }
            TypeAnn::Named(name, sp) => self.resolve_named_type(name, *sp),
        }
    }

    fn resolve_dim_expr(
        &mut self,
        ann: &DimAnn,
        kind: DimCtxKind<'_>,
    ) -> Option<Dim> {
        match ann {
            DimAnn::Lit(n, _) => Some(Dim::Lit(*n)),
            DimAnn::Sym(s, sp) => match kind {
                DimCtxKind::Schema => {
                    self.error(
                        codes::E0305_UNBOUND_DIM,
                        *sp,
                        format!("dimensi '{}' pada field schema harus berupa angka literal", s),
                        None,
                    );
                    None
                }
                DimCtxKind::SigParam(sig_syms) => {
                    sig_syms.insert(s.clone());
                    Some(Dim::Sym(s.clone()))
                }
                DimCtxKind::SigReturn(sig_syms) => {
                    if !sig_syms.contains(s) {
                        self.shape_error(
                            codes::E0305_UNBOUND_DIM,
                            *sp,
                            format!(
                                "dimensi simbolik '{}' pada return type tidak ada di parameter fungsi",
                                s
                            ),
                            Some(format!(
                                "tambahkan '{}' pada parameter tensor fungsi atau ganti dengan angka literal",
                                s
                            )),
                        );
                        return None;
                    }
                    Some(Dim::Sym(s.clone()))
                }
                DimCtxKind::Body { sig_syms, .. } => {
                    if !sig_syms.contains(s) {
                        self.shape_error(
                            codes::E0305_UNBOUND_DIM,
                            *sp,
                            format!(
                                "simbol dimensi '{}' tidak ada di signature fungsi ini",
                                s
                            ),
                            Some(format!(
                                "pakai '?{}' untuk dim yang baru diketahui saat runtime, atau angka literal",
                                s
                            )),
                        );
                        return None;
                    }
                    Some(Dim::Sym(s.clone()))
                }
            },
            DimAnn::Runtime(s, sp) => match kind {
                DimCtxKind::Schema => {
                    self.error(
                        codes::E0305_UNBOUND_DIM,
                        *sp,
                        format!("dimensi '{}' pada field schema harus berupa angka literal", s),
                        None,
                    );
                    None
                }
                DimCtxKind::SigParam(_) => {
                    self.shape_error(
                        codes::E0305_UNBOUND_DIM,
                        *sp,
                        format!("dimensi runtime '?{}' tidak boleh dipakai di parameter fungsi", s),
                        Some(format!(
                            "di signature fungsi, pakai simbol biasa '{}' (tanpa '?'); '?{}' hanya untuk 'let'/'var'",
                            s, s
                        )),
                    );
                    None
                }
                DimCtxKind::SigReturn(_) => {
                    self.shape_error(
                        codes::E0305_UNBOUND_DIM,
                        *sp,
                        format!("dimensi runtime '?{}' tidak boleh dipakai di return type fungsi", s),
                        Some("kembalikan dimensi simbolik yang terikat di parameter atau angka literal".to_string()),
                    );
                    None
                }
                DimCtxKind::Body {
                    sig_syms,
                    runtime_syms,
                } => {
                    if sig_syms.contains(s) {
                        self.shape_error(
                            codes::E0305_UNBOUND_DIM,
                            *sp,
                            format!("simbol '?{}' bentrok dengan simbol signature '{}'", s, s),
                            Some(format!(
                                "pakai '{}' tanpa '?' untuk mengacu ke simbol signature, atau gunakan nama lain seperti '?R_{}'",
                                s, s
                            )),
                        );
                        return None;
                    }
                    runtime_syms.insert(s.clone());
                    Some(Dim::Runtime(s.clone()))
                }
            },
            DimAnn::BinOp { op, lhs, rhs, span } => {
                let mut kind = kind;
                let l = self.resolve_dim_expr(lhs, kind.reborrow())?;
                let r = self.resolve_dim_expr(rhs, kind)?;
                if matches!(op, DimOp::Div) && r == Dim::Lit(0) {
                    self.shape_error(
                        codes::E0301_MATMUL_SHAPE,
                        *span,
                        "pembagian dimensi dengan 0 tidak diizinkan".to_string(),
                        None,
                    );
                    return None;
                }
                if let (Dim::Lit(a), Dim::Lit(b)) = (&l, &r) {
                    match op {
                        DimOp::Add if a.checked_add(*b).is_none() => {
                            self.shape_error(
                                codes::E0301_MATMUL_SHAPE,
                                *span,
                                "overflow pada penjumlahan dimensi literal".to_string(),
                                None,
                            );
                            return None;
                        }
                        DimOp::Sub if a < b => {
                            self.shape_error(
                                codes::E0301_MATMUL_SHAPE,
                                *span,
                                format!("hasil dimensi tidak boleh negatif: {} - {}", a, b),
                                None,
                            );
                            return None;
                        }
                        DimOp::Mul if a.checked_mul(*b).is_none() => {
                            self.shape_error(
                                codes::E0301_MATMUL_SHAPE,
                                *span,
                                "overflow pada perkalian dimensi literal".to_string(),
                                None,
                            );
                            return None;
                        }
                        DimOp::Div if !a.is_multiple_of(*b) => {
                            self.shape_error(
                                codes::E0301_MATMUL_SHAPE,
                                *span,
                                format!("pembagian dimensi tidak bulat: {} / {}", a, b),
                                None,
                            );
                            return None;
                        }
                        _ => {}
                    }
                }
                Some(Dim::bin_op(*op, l, r))
            }
        }
    }

    fn resolve_schema_dim(&mut self, ann: &DimAnn) -> Option<Dim> {
        let dim = self.resolve_dim_expr(ann, DimCtxKind::Schema)?;
        if !matches!(dim, Dim::Lit(_)) {
            self.error(
                codes::E0305_UNBOUND_DIM,
                ann.span(),
                format!("dimensi '{}' pada field schema harus berupa angka literal", dim),
                None,
            );
            return None;
        }
        Some(dim)
    }

    fn resolve_sig_param_dim(
        &mut self,
        ann: &DimAnn,
        sig_syms: &mut HashSet<String>,
    ) -> Option<Dim> {
        self.resolve_dim_expr(ann, DimCtxKind::SigParam(sig_syms))
    }

    fn resolve_sig_return_dim(
        &mut self,
        ann: &DimAnn,
        sig_syms: &HashSet<String>,
    ) -> Option<Dim> {
        self.resolve_dim_expr(ann, DimCtxKind::SigReturn(sig_syms))
    }

    fn resolve_body_dim(
        &mut self,
        ann: &DimAnn,
        sig_syms: &HashSet<String>,
        runtime_syms: &mut HashSet<String>,
    ) -> Option<Dim> {
        self.resolve_dim_expr(
            ann,
            DimCtxKind::Body {
                sig_syms,
                runtime_syms,
            },
        )
    }

    fn resolve_type_arg_expr(&mut self, expr: &Expr, ctx: &mut FnCtx) -> Option<Type> {
        let resolved = match &expr.kind {
            ExprKind::TypeArg(ann) => {
                self.resolve_body_type_ann(ann, &ctx.sig_syms, &mut ctx.runtime_syms)?
            }
            ExprKind::Ident(name) => {
                let effective = if name == "Self" {
                    if let Some(ref target) = self.current_impl_target {
                        target.as_str()
                    } else {
                        self.error(
                            codes::E0307_UNDEFINED_SYMBOL,
                            expr.span,
                            "'Self' hanya dapat digunakan di dalam blok 'impl'",
                            None,
                        );
                        return None;
                    }
                } else {
                    name.as_str()
                };
                match effective {
                "i64" => Type::I64,
                "f32" => Type::F32,
                "f64" => Type::F64,
                "bool" => Type::Bool,
                "str" => Type::Str,
                "Bytes" => Type::Bytes,
                "Request" => Type::Request,
                "Response" => Type::Response,
                "ProcResult" => Type::ProcResult,
                "ChildProc" => Type::ChildProc,
                "UnixListener" => Type::UnixListener,
                "UnixStream" => Type::UnixStream,
                "TcpListener" => Type::TcpListener,
                "TcpStream" => Type::TcpStream,
                "UdpSocket" => Type::UdpSocket,
                "WsListener" => Type::WsListener,
                "WsConn" => Type::WsConn,
                "Ptr" => Type::Ptr,
                other if self.schemas.contains_key(other) => Type::Schema(other.to_string()),
                other if self.enums.contains_key(other) => Type::Enum(other.to_string()),
                other => {
                    self.error(
                        codes::E0307_UNDEFINED_SYMBOL,
                        expr.span,
                        format!("tipe atau schema '{}' tidak ditemukan", other),
                        Some("contoh target tipe: Answer, f32[?N, 1536], list[str], str, i64".to_string()),
                    );
                    return None;
                }
                }
            }
            _ => {
                self.error(
                    codes::E0306_TYPE_MISMATCH,
                    expr.span,
                    "argumen tipe harus berupa nama schema atau tipe seperti f32[?N, 1536] / list[str]",
                    None,
                );
                return None;
            }
        };
        self.resolved_type_args
            .insert((expr.span.start, expr.span.end), resolved.clone());
        Some(resolved)
    }

    fn expect_arg_type(
        &mut self,
        expr: &Expr,
        expected: &Type,
        label: &str,
        ctx: &mut FnCtx,
    ) {
        if let Some(actual) = self.check_expr(expr, Some(expected), ctx) {
            if &actual != expected {
                self.error(
                    codes::E0306_TYPE_MISMATCH,
                    expr.span,
                    format!("{} harus bertipe '{}', ditemukan {}", label, expected, actual),
                    None,
                );
            }
        }
    }

    fn check_db_query_schema_arg(&mut self, expr: &Expr, ctx: &mut FnCtx) -> Option<Type> {
        let resolved = self.resolve_type_arg_expr(expr, ctx)?;
        let Type::Schema(schema_name) = resolved else {
            self.error(
                codes::E0306_TYPE_MISMATCH,
                expr.span,
                format!("argumen schema 'db.query' harus berupa nama schema, ditemukan {}", resolved),
                None,
            );
            return None;
        };
        if let Some(def) = self.schemas.get(&schema_name) {
            for (fname, fty) in &def.fields {
                if !matches!(fty, Type::I64 | Type::F32 | Type::F64 | Type::Bool | Type::Str) {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        expr.span,
                        format!(
                            "field '{}.{}' bertipe {} belum didukung untuk hasil query SQLite (gunakan i64, f32, bool, atau str)",
                            schema_name, fname, fty
                        ),
                        None,
                    );
                    return None;
                }
            }
        }
        Some(Type::Schema(schema_name))
    }

    fn is_mcp_serializable_type(ty: &Type) -> bool {
        match ty {
            Type::Void | Type::I64 | Type::F32 | Type::F64 | Type::Bool | Type::Str | Type::Schema(_) => true,
            Type::Tensor(_) => true,
            Type::List(inner) => Self::is_mcp_serializable_type(inner),
            Type::Map(k, v) => matches!(**k, Type::Str) && Self::is_mcp_serializable_type(v),
            _ => false,
        }
    }

    pub(super) fn unify_call_args_two_pass(
        &mut self,
        fn_name: &str,
        entries: &[(&str, &Type, Option<Type>, Span)],
        sym_bindings: &mut HashMap<String, Dim>,
    ) {
        for (_, param_ty, arg_opt, _) in entries {
            if let Some(arg_ty) = arg_opt {
                Self::collect_direct_dim_bindings(param_ty, arg_ty, sym_bindings);
            }
        }
        for (_, param_ty, arg_opt, _) in entries {
            if let Some(arg_ty) = arg_opt {
                Self::solve_linear_dim_bindings(param_ty, arg_ty, sym_bindings);
            }
        }
        let mut expr_bindings: HashMap<Dim, Dim> = HashMap::new();
        for (pname, param_ty, arg_opt, span) in entries {
            if let Some(arg_ty) = arg_opt {
                self.unify_call_arg(
                    fn_name,
                    pname,
                    param_ty,
                    arg_ty,
                    sym_bindings,
                    &mut expr_bindings,
                    *span,
                );
            }
        }
    }

    fn collect_direct_dim_bindings(
        param_ty: &Type,
        arg_ty: &Type,
        sym_bindings: &mut HashMap<String, Dim>,
    ) {
        match (param_ty, arg_ty) {
            (Type::Tensor(p_dims), Type::Tensor(a_dims)) if p_dims.len() == a_dims.len() => {
                for (pd, ad) in p_dims.iter().zip(a_dims.iter()) {
                    if let Dim::Sym(sym) = pd {
                        sym_bindings.entry(sym.clone()).or_insert_with(|| ad.clone());
                    }
                }
            }
            (Type::List(p_in), Type::List(a_in))
            | (Type::Task(p_in), Type::Task(a_in))
            | (Type::Chan(p_in), Type::Chan(a_in))
            | (Type::Mutex(p_in), Type::Mutex(a_in))
            | (Type::RwLock(p_in), Type::RwLock(a_in))
            | (Type::Calibrated(p_in), Type::Calibrated(a_in))
            | (Type::Option(p_in), Type::Option(a_in)) => {
                Self::collect_direct_dim_bindings(p_in, a_in, sym_bindings);
            }
            (Type::Map(pk, pv), Type::Map(ak, av))
            | (Type::Result(pk, pv), Type::Result(ak, av)) => {
                Self::collect_direct_dim_bindings(pk, ak, sym_bindings);
                Self::collect_direct_dim_bindings(pv, av, sym_bindings);
            }
            _ => {}
        }
    }

    fn solve_linear_dim_bindings(
        param_ty: &Type,
        arg_ty: &Type,
        sym_bindings: &mut HashMap<String, Dim>,
    ) {
        match (param_ty, arg_ty) {
            (Type::Tensor(p_dims), Type::Tensor(a_dims)) if p_dims.len() == a_dims.len() => {
                for (pd, ad) in p_dims.iter().zip(a_dims.iter()) {
                    if let Dim::Lit(target) = ad {
                        let sub = pd.substitute(sym_bindings);
                        if matches!(sub, Dim::BinOp { .. }) {
                            if let Some((sym, val)) = sub.solve_linear_eq(*target) {
                                sym_bindings.entry(sym).or_insert(Dim::Lit(val));
                            }
                        }
                    }
                }
            }
            (Type::List(p_in), Type::List(a_in))
            | (Type::Task(p_in), Type::Task(a_in))
            | (Type::Chan(p_in), Type::Chan(a_in))
            | (Type::Mutex(p_in), Type::Mutex(a_in))
            | (Type::RwLock(p_in), Type::RwLock(a_in))
            | (Type::Calibrated(p_in), Type::Calibrated(a_in))
            | (Type::Option(p_in), Type::Option(a_in)) => {
                Self::solve_linear_dim_bindings(p_in, a_in, sym_bindings);
            }
            (Type::Map(pk, pv), Type::Map(ak, av))
            | (Type::Result(pk, pv), Type::Result(ak, av)) => {
                Self::solve_linear_dim_bindings(pk, ak, sym_bindings);
                Self::solve_linear_dim_bindings(pv, av, sym_bindings);
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn unify_call_arg(
        &mut self,
        fn_name: &str,
        param_name: &str,
        param_ty: &Type,
        arg_ty: &Type,
        sym_bindings: &mut HashMap<String, Dim>,
        expr_bindings: &mut HashMap<Dim, Dim>,
        span: Span,
    ) {
        match (param_ty, arg_ty) {
            (Type::Tensor(p_dims), Type::Tensor(a_dims)) => {
                if p_dims.len() != a_dims.len() {
                    self.shape_error(
                        codes::E0306_TYPE_MISMATCH,
                        span,
                        format!(
                            "rank tensor tidak cocok untuk parameter '{}' di '{}': mengharapkan {}, ditemukan {}",
                            param_name, fn_name, param_ty, arg_ty
                        ),
                        None,
                    );
                    return;
                }
                for (pd, ad) in p_dims.iter().zip(a_dims.iter()) {
                    if pd.has_runtime() {
                        continue;
                    }
                    let mut expected = pd.substitute(sym_bindings);
                    if let Dim::Sym(sym) = pd {
                        if !sym_bindings.contains_key(sym) {
                            sym_bindings.insert(sym.clone(), ad.clone());
                            continue;
                        }
                    }
                    if &expected != ad {
                        if matches!(pd, Dim::BinOp { .. }) && expected.has_sym() {
                            let mut rem_syms = HashSet::new();
                            expected.collect_syms(&mut rem_syms);
                            if rem_syms.len() >= 2 {
                                let bound_expr = expr_bindings
                                    .entry(expected.clone())
                                    .or_insert_with(|| ad.clone());
                                if bound_expr == ad {
                                    continue;
                                }
                                expected = bound_expr.clone();
                            }
                        }
                        if matches!(pd, Dim::Lit(_))
                            || (!expected.is_symbolic() && !ad.is_symbolic() && !pd.has_sym())
                        {
                            self.shape_error(
                                codes::E0301_MATMUL_SHAPE,
                                span,
                                format!(
                                    "dimensi tensor tidak cocok pada parameter '{}' di '{}': mengharapkan {}, ditemukan {}",
                                    param_name,
                                    fn_name,
                                    format_shape(p_dims),
                                    format_shape(a_dims)
                                ),
                                Some(format!(
                                    "pastikan dimensi bernilai {} (saat ini '{}')",
                                    expected, ad
                                )),
                            );
                        } else if let Dim::Sym(sym) = pd {
                            self.shape_error(
                                codes::E0303_SYMBOLIC_DIM_CONFLICT,
                                span,
                                format!(
                                    "konflik dimensi simbolik '{}' saat memanggil '{}': sebelumnya terikat ke '{}', argumen '{}' memberi '{}'",
                                    sym, fn_name, expected, param_name, ad
                                ),
                                Some(format!(
                                    "pastikan semua argumen yang berbagi simbol '{}' memiliki dimensi yang sama",
                                    sym
                                )),
                            );
                        } else {
                            self.shape_error(
                                codes::E0303_SYMBOLIC_DIM_CONFLICT,
                                span,
                                format!(
                                    "dimensi simbolik tidak cocok pada parameter '{}' di '{}': mengharapkan '{}', ditemukan '{}'",
                                    param_name, fn_name, expected, ad
                                ),
                                Some(format!(
                                    "pastikan ekspresi dimensi '{}' menghasilkan '{}'",
                                    pd, expected
                                )),
                            );
                        }
                        return;
                    }
                }
            }
            (Type::List(p_in), Type::List(a_in)) => {
                self.unify_call_arg(
                    fn_name,
                    param_name,
                    p_in,
                    a_in,
                    sym_bindings,
                    expr_bindings,
                    span,
                );
            }
            (Type::Map(pk, pv), Type::Map(ak, av)) => {
                self.unify_call_arg(
                    fn_name,
                    param_name,
                    pk,
                    ak,
                    sym_bindings,
                    expr_bindings,
                    span,
                );
                self.unify_call_arg(
                    fn_name,
                    param_name,
                    pv,
                    av,
                    sym_bindings,
                    expr_bindings,
                    span,
                );
            }
            (Type::Task(p_in), Type::Task(a_in))
            | (Type::Chan(p_in), Type::Chan(a_in))
            | (Type::Mutex(p_in), Type::Mutex(a_in))
            | (Type::RwLock(p_in), Type::RwLock(a_in))
            | (Type::Calibrated(p_in), Type::Calibrated(a_in))
            | (Type::Option(p_in), Type::Option(a_in)) => {
                self.unify_call_arg(
                    fn_name,
                    param_name,
                    p_in,
                    a_in,
                    sym_bindings,
                    expr_bindings,
                    span,
                );
            }
            (Type::Result(pk, pv), Type::Result(ak, av)) => {
                self.unify_call_arg(
                    fn_name,
                    param_name,
                    pk,
                    ak,
                    sym_bindings,
                    expr_bindings,
                    span,
                );
                self.unify_call_arg(
                    fn_name,
                    param_name,
                    pv,
                    av,
                    sym_bindings,
                    expr_bindings,
                    span,
                );
            }
            _ => {
                if param_ty != arg_ty {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        span,
                        format!(
                            "tipe argumen untuk parameter '{}' di '{}' tidak cocok: mengharapkan {}, ditemukan {}",
                            param_name, fn_name, param_ty, arg_ty
                        ),
                        None,
                    );
                }
            }
        }
    }

    fn substitute_type(ty: &Type, sym_bindings: &HashMap<String, Dim>) -> Type {
        match ty {
            Type::Tensor(dims) => {
                Type::Tensor(dims.iter().map(|d| d.substitute(sym_bindings)).collect())
            }
            Type::List(inner) => Type::List(Box::new(Self::substitute_type(inner, sym_bindings))),
            Type::Map(k, v) => Type::Map(
                Box::new(Self::substitute_type(k, sym_bindings)),
                Box::new(Self::substitute_type(v, sym_bindings)),
            ),
            Type::Option(inner) => {
                Type::Option(Box::new(Self::substitute_type(inner, sym_bindings)))
            }
            Type::Result(ok, err) => Type::Result(
                Box::new(Self::substitute_type(ok, sym_bindings)),
                Box::new(Self::substitute_type(err, sym_bindings)),
            ),
            Type::Task(inner) => Type::Task(Box::new(Self::substitute_type(inner, sym_bindings))),
            Type::Chan(inner) => Type::Chan(Box::new(Self::substitute_type(inner, sym_bindings))),
            Type::Mutex(inner) => Type::Mutex(Box::new(Self::substitute_type(inner, sym_bindings))),
            Type::RwLock(inner) => Type::RwLock(Box::new(Self::substitute_type(inner, sym_bindings))),
            Type::Calibrated(inner) => {
                Type::Calibrated(Box::new(Self::substitute_type(inner, sym_bindings)))
            }
            other => other.clone(),
        }
    }
}

enum DimCtxKind<'a> {
    Schema,
    SigParam(&'a mut HashSet<String>),
    SigReturn(&'a HashSet<String>),
    Body {
        sig_syms: &'a HashSet<String>,
        runtime_syms: &'a mut HashSet<String>,
    },
}

impl<'a> DimCtxKind<'a> {
    fn reborrow(&mut self) -> DimCtxKind<'_> {
        match self {
            DimCtxKind::Schema => DimCtxKind::Schema,
            DimCtxKind::SigParam(s) => DimCtxKind::SigParam(s),
            DimCtxKind::SigReturn(s) => DimCtxKind::SigReturn(s),
            DimCtxKind::Body {
                sig_syms,
                runtime_syms,
            } => DimCtxKind::Body {
                sig_syms,
                runtime_syms,
            },
        }
    }
}

/// Contiguous O(1) bump scope stack (Models #17, #22): avoids per-block HashMap + CSPRNG overhead.
struct ScopeStack {
    entries: Vec<(String, Binding)>,
    marks: Vec<usize>,
}

impl ScopeStack {
    fn new() -> Self {
        Self {
            entries: Vec::with_capacity(16),
            marks: Vec::with_capacity(8),
        }
    }

    #[inline(always)]
    fn push_scope(&mut self) {
        self.marks.push(self.entries.len());
    }

    #[inline(always)]
    fn pop_scope(&mut self) {
        if let Some(mark) = self.marks.pop() {
            self.entries.truncate(mark);
        }
    }

    #[inline]
    fn insert(&mut self, name: String, binding: Binding) {
        let start = self.marks.last().copied().unwrap_or(0);
        for (k, v) in &mut self.entries[start..] {
            if k == &name {
                *v = binding;
                return;
            }
        }
        self.entries.push((name, binding));
    }

    #[inline]
    fn lookup(&self, name: &str) -> Option<&Binding> {
        for (k, v) in self.entries.iter().rev() {
            if k == name {
                return Some(v);
            }
        }
        None
    }
}

struct FnCtx {
    sig: FnSig,
    sig_syms: HashSet<String>,
    runtime_syms: HashSet<String>,
    scopes: ScopeStack,
    loop_depth: usize,
}

impl FnCtx {
    #[inline]
    fn lookup(&self, name: &str) -> Option<&Binding> {
        self.scopes.lookup(name)
    }
}
