// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::diagnostic::{codes, Diagnostic};
use crate::span::{SourceFile, Span};
use crate::types::{broadcast_shape, format_shape, matmul_shape, Dim, MatmulResult, Type};

#[derive(Debug, Clone)]
pub struct SchemaDef {
    pub name: String,
    pub fields: Vec<(String, Type)>,
    pub field_map: HashMap<String, Type>,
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
    pub functions: HashMap<String, FnSig>,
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
    let mut checker = Checker::new(source);
    checker.check_program(&program);
    if checker.errors.is_empty() {
        Ok(CheckedProgram {
            program,
            schemas: checker.schemas,
            functions: checker.functions,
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
    schemas: HashMap<String, SchemaDef>,
    functions: HashMap<String, FnSig>,
    fn_sig_syms: HashMap<String, HashSet<String>>,
    resolved_type_args: HashMap<(usize, usize), Type>,
    ident_types: HashMap<(usize, usize), Type>,
    ident_defs: HashMap<(usize, usize), Span>,
    errors: Vec<Diagnostic>,
}

impl<'a> Checker<'a> {
    fn new(source: &'a SourceFile) -> Self {
        Self {
            source,
            schemas: HashMap::new(),
            functions: HashMap::new(),
            fn_sig_syms: HashMap::new(),
            resolved_type_args: HashMap::new(),
            ident_types: HashMap::new(),
            ident_defs: HashMap::new(),
            errors: Vec::new(),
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
        match (a, b) {
            (Dim::Sym(_), Dim::Sym(_)) | (Dim::Runtime(_), Dim::Runtime(_)) => {
                self.shape_error(
                    codes::E0303_SYMBOLIC_DIM_CONFLICT,
                    span,
                    format!(
                        "dimensi simbolik '{}' tidak terbukti sama ('{}' vs '{}')",
                        op_name, a, b
                    ),
                    None,
                );
            }
            _ => {
                self.shape_error(
                    codes::E0302_BROADCAST_SHAPE,
                    span,
                    format!("dimensi '{}' tidak cocok ('{}' vs '{}')", op_name, a, b),
                    None,
                );
            }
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
                | "http"
                | "json"
                | "env"
                | "fs"
                | "gguf"
                | "mcp"
                | "io"
                | "db"
                | "time"
                | "os"
                | "proc"
                | "i64"
                | "f32"
                | "bool"
                | "list"
                | "map"
                | "Task"
                | "error"
                | "Request"
                | "Response"
                | "ProcResult"
        )
    }

    fn check_program(&mut self, program: &Program) {
        // Register schema names first so mutual and forward references can resolve.
        let mut schema_decls = Vec::new();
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
                    if self.schemas.contains_key(&s.name) {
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
            if self.schemas.contains_key(&f.name) || self.functions.contains_key(&f.name) {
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
            if self.schemas.contains_key(&ef.name) || self.functions.contains_key(&ef.name) {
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
                    if !Self::is_c_ffi_type(&ty, false) {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            p.ty.span(),
                            format!(
                                "tipe parameter '{}' ({}) tidak didukung di 'extern fn'",
                                p.name, ty
                            ),
                            Some(
                                "extern fn hanya mendukung tipe ABI C: i64, f32, bool, str, void, dan f32[...]"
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
                    if !Self::is_c_ffi_type(&t, true) {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            rt.span(),
                            format!(
                                "tipe kembalian extern fn '{}' ({}) tidak didukung di ABI C",
                                ef.name, t
                            ),
                            Some(
                                "extern fn hanya mendukung tipe ABI C: i64, f32, bool, str, void, dan f32[...]"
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

        for f in fn_decls {
            if let (Some(sig), Some(sig_syms)) = (
                self.functions.get(&f.name).cloned(),
                self.fn_sig_syms.get(&f.name).cloned(),
            ) {
                self.check_fn_body(f, &sig, &sig_syms);
            }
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
                scopes: vec![HashMap::new()],
                loop_depth: 0,
            };
            self.check_block(&t.body, &mut ctx, false);
        }
    }

    fn is_c_ffi_type(ty: &Type, allow_void: bool) -> bool {
        match ty {
            Type::I64 | Type::F32 | Type::Bool | Type::Str | Type::Tensor(_) => true,
            Type::Void => allow_void,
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
        if let Some(def) = self.schemas.get(name) {
            for (_, ty) in &def.fields {
                if self.type_has_schema_cycle(ty, visiting, visited) {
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
    ) -> bool {
        match ty {
            Type::Schema(other) => self.has_schema_cycle(other, visiting, visited),
            Type::List(inner) | Type::Task(inner) => {
                self.type_has_schema_cycle(inner, visiting, visited)
            }
            Type::Map(k, v) => {
                self.type_has_schema_cycle(k, visiting, visited)
                    || self.type_has_schema_cycle(v, visiting, visited)
            }
            _ => false,
        }
    }

    fn resolve_schema_type(&mut self, ann: &TypeAnn) -> Option<Type> {
        match ann {
            TypeAnn::I64(_) => Some(Type::I64),
            TypeAnn::F32(_) => Some(Type::F32),
            TypeAnn::Bool(_) => Some(Type::Bool),
            TypeAnn::Str(_) => Some(Type::Str),
            TypeAnn::Request(sp) | TypeAnn::Response(sp) | TypeAnn::ProcResult(sp) => {
                self.error(
                    codes::E0306_TYPE_MISMATCH,
                    *sp,
                    "field schema tidak boleh bertipe Request, Response, atau ProcResult",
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
            TypeAnn::Task(sp_inner, sp) => {
                let _ = sp_inner;
                self.error(
                    codes::E0306_TYPE_MISMATCH,
                    *sp,
                    "field schema tidak boleh bertipe Task",
                    None,
                );
                None
            }
            TypeAnn::Tensor(dims, _) => {
                let mut out = Vec::with_capacity(dims.len());
                for d in dims {
                    match d {
                        DimAnn::Lit(n, _) => out.push(Dim::Lit(*n)),
                        DimAnn::Sym(s, sp) | DimAnn::Runtime(s, sp) => {
                            self.error(
                                codes::E0305_UNBOUND_DIM,
                                *sp,
                                format!("dimensi '{}' pada field schema harus berupa angka literal", s),
                                None,
                            );
                            return None;
                        }
                    }
                }
                Some(Type::Tensor(out))
            }
            TypeAnn::Named(name, sp) => {
                if self.schemas.contains_key(name) {
                    Some(Type::Schema(name.clone()))
                } else {
                    self.error(
                        codes::E0307_UNDEFINED_SYMBOL,
                        *sp,
                        format!("tipe atau schema '{}' tidak ditemukan", name),
                        None,
                    );
                    None
                }
            }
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
            TypeAnn::Bool(_) => Some(Type::Bool),
            TypeAnn::Str(_) => Some(Type::Str),
            TypeAnn::Request(_) => Some(Type::Request),
            TypeAnn::Response(_) => Some(Type::Response),
            TypeAnn::ProcResult(_) => Some(Type::ProcResult),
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
            TypeAnn::Task(inner, _) => Some(Type::Task(Box::new(
                self.resolve_sig_param_type(inner, sig_syms)?,
            ))),
            TypeAnn::Tensor(dims, _) => {
                let mut out = Vec::with_capacity(dims.len());
                for d in dims {
                    match d {
                        DimAnn::Lit(n, _) => out.push(Dim::Lit(*n)),
                        DimAnn::Sym(s, _) => {
                            sig_syms.insert(s.clone());
                            out.push(Dim::Sym(s.clone()));
                        }
                        DimAnn::Runtime(s, sp) => {
                            self.shape_error(
                                codes::E0305_UNBOUND_DIM,
                                *sp,
                                format!("dimensi runtime '?{}' tidak boleh dipakai di parameter fungsi", s),
                                Some(format!(
                                    "di signature fungsi, pakai simbol biasa '{}' (tanpa '?'); '?{}' hanya untuk 'let'/'var'",
                                    s, s
                                )),
                            );
                            return None;
                        }
                    }
                }
                Some(Type::Tensor(out))
            }
            TypeAnn::Named(name, sp) => {
                if self.schemas.contains_key(name) {
                    Some(Type::Schema(name.clone()))
                } else {
                    self.error(
                        codes::E0307_UNDEFINED_SYMBOL,
                        *sp,
                        format!("tipe atau schema '{}' tidak ditemukan", name),
                        None,
                    );
                    None
                }
            }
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
            TypeAnn::Bool(_) => Some(Type::Bool),
            TypeAnn::Str(_) => Some(Type::Str),
            TypeAnn::Request(_) => Some(Type::Request),
            TypeAnn::Response(_) => Some(Type::Response),
            TypeAnn::ProcResult(_) => Some(Type::ProcResult),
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
            TypeAnn::Task(inner, _) => Some(Type::Task(Box::new(
                self.resolve_sig_return_type(inner, sig_syms)?,
            ))),
            TypeAnn::Tensor(dims, _) => {
                let mut out = Vec::with_capacity(dims.len());
                for d in dims {
                    match d {
                        DimAnn::Lit(n, _) => out.push(Dim::Lit(*n)),
                        DimAnn::Sym(s, sp) => {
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
                            out.push(Dim::Sym(s.clone()));
                        }
                        DimAnn::Runtime(s, sp) => {
                            self.shape_error(
                                codes::E0305_UNBOUND_DIM,
                                *sp,
                                format!(
                                    "dimensi runtime '?{}' tidak boleh dipakai di return type fungsi",
                                    s
                                ),
                                Some("kembalikan dimensi simbolik yang terikat di parameter atau angka literal".to_string()),
                            );
                            return None;
                        }
                    }
                }
                Some(Type::Tensor(out))
            }
            TypeAnn::Named(name, sp) => {
                if self.schemas.contains_key(name) {
                    Some(Type::Schema(name.clone()))
                } else {
                    self.error(
                        codes::E0307_UNDEFINED_SYMBOL,
                        *sp,
                        format!("tipe atau schema '{}' tidak ditemukan", name),
                        None,
                    );
                    None
                }
            }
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
            TypeAnn::Bool(_) => Some(Type::Bool),
            TypeAnn::Str(_) => Some(Type::Str),
            TypeAnn::Request(_) => Some(Type::Request),
            TypeAnn::Response(_) => Some(Type::Response),
            TypeAnn::ProcResult(_) => Some(Type::ProcResult),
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
            TypeAnn::Task(inner, _) => Some(Type::Task(Box::new(
                self.resolve_body_type_ann(inner, sig_syms, runtime_syms)?,
            ))),
            TypeAnn::Tensor(dims, _) => {
                let mut out = Vec::with_capacity(dims.len());
                for d in dims {
                    match d {
                        DimAnn::Lit(n, _) => out.push(Dim::Lit(*n)),
                        DimAnn::Sym(s, sp) => {
                            if sig_syms.contains(s) {
                                out.push(Dim::Sym(s.clone()));
                            } else {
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
                        }
                        DimAnn::Runtime(s, sp) => {
                            if sig_syms.contains(s) {
                                self.shape_error(
                                    codes::E0305_UNBOUND_DIM,
                                    *sp,
                                    format!(
                                        "simbol '?{}' bentrok dengan simbol signature '{}'",
                                        s, s
                                    ),
                                    Some(format!(
                                        "pakai '{}' tanpa '?' untuk mengacu ke simbol signature, atau gunakan nama lain seperti '?R_{}'",
                                        s, s
                                    )),
                                );
                                return None;
                            }
                            runtime_syms.insert(s.clone());
                            out.push(Dim::Runtime(s.clone()));
                        }
                    }
                }
                Some(Type::Tensor(out))
            }
            TypeAnn::Named(name, sp) => {
                if self.schemas.contains_key(name) {
                    Some(Type::Schema(name.clone()))
                } else {
                    self.error(
                        codes::E0307_UNDEFINED_SYMBOL,
                        *sp,
                        format!("tipe atau schema '{}' tidak ditemukan", name),
                        None,
                    );
                    None
                }
            }
        }
    }

    fn check_fn_body(&mut self, f: &FnDecl, sig: &FnSig, sig_syms: &HashSet<String>) {
        let mut ctx = FnCtx {
            sig: sig.clone(),
            sig_syms: sig_syms.clone(),
            runtime_syms: HashSet::new(),
            scopes: vec![HashMap::new()],
            loop_depth: 0,
        };
        for ((pname, pty), p_ast) in sig.params.iter().zip(f.params.iter()) {
            self.ident_types
                .insert((p_ast.name_span.line, p_ast.name_span.col), pty.clone());
            self.ident_defs
                .insert((p_ast.name_span.line, p_ast.name_span.col), p_ast.name_span);
            ctx.scopes[0].insert(
                pname.clone(),
                Binding {
                    ty: pty.clone(),
                    mutable: false,
                    def_span: p_ast.name_span,
                },
            );
        }

        self.check_block(&f.body, &mut ctx, false);

        if sig.return_type != Type::Void && !Self::block_definitely_returns(&f.body) {
            self.error(
                codes::E0310_CONTROL_FLOW,
                f.name_span,
                format!(
                    "fungsi '{}' bertipe return '{}' tetapi tidak semua jalur mengembalikan nilai",
                    f.name, sig.return_type
                ),
                Some("tambahkan `return ...` pada semua cabang eksekusi".to_string()),
            );
        }
    }

    fn block_definitely_returns(block: &Block) -> bool {
        for stmt in &block.stmts {
            match stmt {
                Stmt::Return(_, _) => return true,
                Stmt::If {
                    then_block,
                    else_branch: Some(eb),
                    ..
                } => {
                    let else_returns = match eb {
                        ElseBranch::Block(b) => Self::block_definitely_returns(b),
                        ElseBranch::If(nested) => {
                            Self::block_definitely_returns(&Block {
                                stmts: vec![(**nested).clone()],
                                span: Span::dummy(),
                            })
                        }
                    };
                    if Self::block_definitely_returns(then_block) && else_returns {
                        return true;
                    }
                }
                Stmt::TryCatch {
                    try_block,
                    catch_block,
                    ..
                } => {
                    if Self::block_definitely_returns(try_block)
                        && Self::block_definitely_returns(catch_block)
                    {
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }

    fn check_block(&mut self, block: &Block, ctx: &mut FnCtx, push_scope: bool) {
        if push_scope {
            ctx.scopes.push(HashMap::new());
        }
        for stmt in &block.stmts {
            self.check_stmt(stmt, ctx);
        }
        if push_scope {
            ctx.scopes.pop();
        }
    }

    fn check_stmt(&mut self, stmt: &Stmt, ctx: &mut FnCtx) {
        match stmt {
            Stmt::Let {
                name,
                name_span,
                mutable,
                ty,
                value,
                span,
            } => {
                let resolved_ann = ty.as_ref().and_then(|ann| {
                    self.resolve_body_type_ann(ann, &ctx.sig_syms, &mut ctx.runtime_syms)
                });
                let val_ty = self.check_expr_raw(value, resolved_ann.as_ref(), ctx);

                let final_ty = match (resolved_ann, val_ty) {
                    (Some(ann_t), Some(Type::UncheckedTensor { rank, source })) => {
                        match &ann_t {
                            Type::Tensor(dims) => {
                                if let Some(expected_rank) = rank {
                                    if dims.len() != expected_rank {
                                        self.shape_error(
                                            codes::E0306_TYPE_MISMATCH,
                                            *span,
                                            format!(
                                                "rank tensor tidak cocok: anotasi {} memiliki rank {}, sedangkan '{}' menghasilkan rank {}",
                                                ann_t,
                                                dims.len(),
                                                source,
                                                expected_rank
                                            ),
                                            None,
                                        );
                                    }
                                }
                                Some(ann_t)
                            }
                            _ => {
                                let rank_desc = rank
                                    .map(|r| format!(" rank {}", r))
                                    .unwrap_or_default();
                                self.error(
                                    codes::E0306_TYPE_MISMATCH,
                                    *span,
                                    format!(
                                        "tipe tidak cocok untuk '{}': mengharapkan {}, ditemukan tensor{} dari '{}'",
                                        name, ann_t, rank_desc, source
                                    ),
                                    None,
                                );
                                None
                            }
                        }
                    }
                    (None, Some(Type::UncheckedTensor { rank, source })) => {
                        let example = match rank {
                            Some(2) | None => format!("let {}: f32[?N, 1536] = ...", name),
                            Some(_) => format!("let {}: f32[1536] = ...", name),
                        };
                        let rank_desc = rank
                            .map(|r| format!(" (rank {})", r))
                            .unwrap_or_default();
                        self.shape_error(
                            codes::E0304_UNANNOTATED_BOUNDARY,
                            *span,
                            format!(
                                "nilai tensor dari '{}'{} butuh anotasi shape eksplisit",
                                source, rank_desc
                            ),
                            Some(format!("tambahkan anotasi shape pada let/var, misalnya: {}", example)),
                        );
                        None
                    }
                    (Some(ann_t), Some(vt)) => {
                        if !self.types_compatible_for_let(&ann_t, &vt) {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                *span,
                                format!(
                                    "tipe tidak cocok pada deklarasi '{}': anotasi {}, ekspresi bertipe {}",
                                    name, ann_t, vt
                                ),
                                None,
                            );
                        }
                        Some(ann_t)
                    }
                    (None, Some(vt)) => {
                        if vt == Type::Void {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                *span,
                                format!("tidak dapat mengikat nilai bertipe 'void' ke '{}'", name),
                                None,
                            );
                            None
                        } else {
                            Some(vt)
                        }
                    }
                    _ => None,
                };

                if let Some(bound_ty) = final_ty {
                    self.ident_types
                        .insert((name_span.line, name_span.col), bound_ty.clone());
                    self.ident_defs
                        .insert((name_span.line, name_span.col), *name_span);
                    if let Some(scope) = ctx.scopes.last_mut() {
                        scope.insert(
                            name.clone(),
                            Binding {
                                ty: bound_ty,
                                mutable: *mutable,
                                def_span: *name_span,
                            },
                        );
                    }
                } else {
                    let _ = name_span;
                }
            }
            Stmt::Assign {
                target,
                value,
                span,
            } => {
                let target_ty = match target {
                    AssignTarget::Var { name, span: vspan } => {
                        if let Some(b) = ctx.lookup(name) {
                            if !b.mutable {
                                self.error(
                                    codes::E0308_IMMUTABILITY,
                                    *vspan,
                                    format!(
                                        "variabel '{}' bersifat immutable (dideklarasikan dengan 'let')",
                                        name
                                    ),
                                    Some(format!("ubah deklarasi menjadi 'var {} = ...' agar bisa di-assign ulang", name)),
                                );
                            }
                            Some(b.ty.clone())
                        } else {
                            self.error(
                                codes::E0307_UNDEFINED_SYMBOL,
                                *vspan,
                                format!("variabel '{}' belum dideklarasikan", name),
                                None,
                            );
                            None
                        }
                    }
                    AssignTarget::Index {
                        object,
                        index,
                        span: ispan,
                    } => {
                        self.check_root_mutable(object, *ispan, ctx);
                        let obj_ty = self.check_expr(object, None, ctx);
                        let expected_idx = match &obj_ty {
                            Some(Type::Map(k, _)) => k.as_ref().clone(),
                            _ => Type::I64,
                        };
                        let idx_ty = self.check_expr(index, Some(&expected_idx), ctx);
                        match (obj_ty, idx_ty) {
                            (Some(Type::List(elem)), Some(it)) => {
                                if it != Type::I64 {
                                    self.error(
                                        codes::E0306_TYPE_MISMATCH,
                                        index.span,
                                        format!("indeks list harus bertipe 'i64', ditemukan {}", it),
                                        None,
                                    );
                                }
                                Some(*elem)
                            }
                            (Some(Type::Map(k, v)), Some(it)) => {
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
                            (Some(other), _) => {
                                self.error(
                                    codes::E0306_TYPE_MISMATCH,
                                    object.span,
                                    format!(
                                        "assignment indeks hanya didukung pada 'list[T]' atau 'map[K, V]', ditemukan {}",
                                        other
                                    ),
                                    None,
                                );
                                None
                            }
                            (None, _) => None,
                        }
                    }
                    AssignTarget::Field {
                        object,
                        field,
                        field_span,
                        span: fspan,
                    } => {
                        self.check_root_mutable(object, *fspan, ctx);
                        let obj_ty = self.check_expr(object, None, ctx);
                        match obj_ty {
                            Some(Type::Schema(sname)) => {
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
                            Some(other) => {
                                self.error(
                                    codes::E0306_TYPE_MISMATCH,
                                    object.span,
                                    format!("field assignment hanya didukung pada schema, ditemukan {}", other),
                                    None,
                                );
                                None
                            }
                            None => None,
                        }
                    }
                };

                let val_ty = self.check_expr(value, target_ty.as_ref(), ctx);
                if let (Some(tt), Some(vt)) = (target_ty, val_ty) {
                    if tt != vt {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            *span,
                            format!("tipe assignment tidak cocok: target {}, nilai {}", tt, vt),
                            None,
                        );
                    }
                }
            }
            Stmt::If {
                cond,
                then_block,
                else_branch,
                ..
            } => {
                if let Some(ct) = self.check_expr(cond, Some(&Type::Bool), ctx) {
                    if ct != Type::Bool {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            cond.span,
                            format!("kondisi 'if' harus bertipe 'bool', ditemukan {}", ct),
                            None,
                        );
                    }
                }
                self.check_block(then_block, ctx, true);
                if let Some(eb) = else_branch {
                    match eb {
                        ElseBranch::Block(b) => self.check_block(b, ctx, true),
                        ElseBranch::If(nested) => self.check_stmt(nested, ctx),
                    }
                }
            }
            Stmt::ForIn {
                var,
                var_span,
                iter,
                body,
                ..
            } => {
                let elem_ty = match self.check_expr(iter, None, ctx) {
                    Some(Type::List(inner)) => Some(*inner),
                    Some(other) => {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            iter.span,
                            format!("'for .. in' mengharapkan 'list[T]', ditemukan {}", other),
                            None,
                        );
                        None
                    }
                    None => None,
                };
                ctx.scopes.push(HashMap::new());
                if let Some(et) = elem_ty {
                    self.ident_types
                        .insert((var_span.line, var_span.col), et.clone());
                    self.ident_defs
                        .insert((var_span.line, var_span.col), *var_span);
                    if let Some(scope) = ctx.scopes.last_mut() {
                        scope.insert(
                            var.clone(),
                            Binding {
                                ty: et,
                                mutable: false,
                                def_span: *var_span,
                            },
                        );
                    }
                }
                ctx.loop_depth += 1;
                self.check_block(body, ctx, false);
                ctx.loop_depth -= 1;
                ctx.scopes.pop();
            }
            Stmt::ForRange {
                var,
                var_span,
                start,
                end,
                body,
                ..
            } => {
                if let Some(st) = self.check_expr(start, Some(&Type::I64), ctx) {
                    if st != Type::I64 {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            start.span,
                            format!("batas awal range harus bertipe 'i64', ditemukan {}", st),
                            None,
                        );
                    }
                }
                if let Some(et) = self.check_expr(end, Some(&Type::I64), ctx) {
                    if et != Type::I64 {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            end.span,
                            format!("batas akhir range harus bertipe 'i64', ditemukan {}", et),
                            None,
                        );
                    }
                }
                ctx.scopes.push(HashMap::new());
                self.ident_types
                    .insert((var_span.line, var_span.col), Type::I64);
                self.ident_defs
                    .insert((var_span.line, var_span.col), *var_span);
                if let Some(scope) = ctx.scopes.last_mut() {
                    scope.insert(
                        var.clone(),
                        Binding {
                            ty: Type::I64,
                            mutable: false,
                            def_span: *var_span,
                        },
                    );
                }
                ctx.loop_depth += 1;
                self.check_block(body, ctx, false);
                ctx.loop_depth -= 1;
                ctx.scopes.pop();
            }
            Stmt::While { cond, body, .. } => {
                if let Some(ct) = self.check_expr(cond, Some(&Type::Bool), ctx) {
                    if ct != Type::Bool {
                        self.error(
                            codes::E0306_TYPE_MISMATCH,
                            cond.span,
                            format!("kondisi 'while' harus bertipe 'bool', ditemukan {}", ct),
                            None,
                        );
                    }
                }
                ctx.loop_depth += 1;
                self.check_block(body, ctx, true);
                ctx.loop_depth -= 1;
            }
            Stmt::Return(expr_opt, span) => match (&ctx.sig.return_type.clone(), expr_opt) {
                (Type::Void, Some(e)) => {
                    self.check_expr(e, None, ctx);
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        *span,
                        format!(
                            "fungsi '{}' bertipe return void, tidak boleh mengembalikan nilai",
                            ctx.sig.name
                        ),
                        None,
                    );
                }
                (Type::Void, None) => {}
                (expected, None) => {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        *span,
                        format!(
                            "fungsi '{}' harus mengembalikan nilai bertipe {}",
                            ctx.sig.name, expected
                        ),
                        None,
                    );
                }
                (expected, Some(e)) => {
                    let expected_c = expected.clone();
                    if let Some(actual) = self.check_expr(e, Some(&expected_c), ctx) {
                        if actual != expected_c {
                            self.error(
                                codes::E0306_TYPE_MISMATCH,
                                e.span,
                                format!(
                                    "return type tidak cocok pada '{}': mengharapkan {}, ditemukan {}",
                                    ctx.sig.name, expected_c, actual
                                ),
                                None,
                            );
                        }
                    }
                }
            },
            Stmt::Break(span) => {
                if ctx.loop_depth == 0 {
                    self.error(
                        codes::E0310_CONTROL_FLOW,
                        *span,
                        "'break' hanya boleh dipakai di dalam loop 'for'",
                        None,
                    );
                }
            }
            Stmt::Continue(span) => {
                if ctx.loop_depth == 0 {
                    self.error(
                        codes::E0310_CONTROL_FLOW,
                        *span,
                        "'continue' hanya boleh dipakai di dalam loop 'for'",
                        None,
                    );
                }
            }
            Stmt::TryCatch {
                try_block,
                catch_var,
                catch_var_span,
                catch_block,
                ..
            } => {
                self.check_block(try_block, ctx, true);
                ctx.scopes.push(HashMap::new());
                self.ident_types
                    .insert((catch_var_span.line, catch_var_span.col), Type::Error);
                self.ident_defs
                    .insert((catch_var_span.line, catch_var_span.col), *catch_var_span);
                if let Some(scope) = ctx.scopes.last_mut() {
                    scope.insert(
                        catch_var.clone(),
                        Binding {
                            ty: Type::Error,
                            mutable: false,
                            def_span: *catch_var_span,
                        },
                    );
                }
                self.check_block(catch_block, ctx, false);
                ctx.scopes.pop();
            }
            Stmt::ExprStmt(expr, _) => {
                self.check_expr(expr, None, ctx);
            }
        }
    }

    fn types_compatible_for_let(&self, ann: &Type, val: &Type) -> bool {
        if ann == val {
            return true;
        }
        // Allow literal tensor assigned to runtime-annotated tensor of matching rank and matching known dims
        match (ann, val) {
            (Type::Tensor(a_dims), Type::Tensor(v_dims)) if a_dims.len() == v_dims.len() => {
                a_dims.iter().zip(v_dims.iter()).all(|(ad, vd)| match (ad, vd) {
                    (Dim::Lit(x), Dim::Lit(y)) => x == y,
                    (Dim::Runtime(_), _) => true,
                    _ => ad == vd,
                })
            }
            (Type::Map(ak, av), Type::Map(vk, vv)) => {
                ak == vk && self.types_compatible_for_let(av, vv)
            }
            _ => false,
        }
    }

    fn check_root_mutable(&mut self, expr: &Expr, span: Span, ctx: &FnCtx) {
        let mut cur = expr;
        loop {
            match &cur.kind {
                ExprKind::Ident(name) => {
                    if let Some(b) = ctx.lookup(name) {
                        if !b.mutable {
                            self.error(
                                codes::E0308_IMMUTABILITY,
                                span,
                                format!(
                                    "tidak dapat memodifikasi '{}' karena dideklarasikan immutable ('let')",
                                    name
                                ),
                                Some(format!("ubah deklarasi '{}' menjadi 'var'", name)),
                            );
                        }
                    }
                    return;
                }
                ExprKind::Index { object, .. } | ExprKind::Field { object, .. } => {
                    cur = object;
                }
                _ => {
                    self.error(
                        codes::E0308_IMMUTABILITY,
                        span,
                        "mutasi hanya dapat dilakukan pada variabel 'var'",
                        None,
                    );
                    return;
                }
            }
        }
    }

    fn check_expr(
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

    fn check_expr_raw(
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

    fn check_binary(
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

    fn check_call(
        &mut self,
        callee: &Expr,
        args: &[Expr],
        span: Span,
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
                (Type::List(_) | Type::Str | Type::Map(_, _), "len") => {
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
                (Type::Request, "header") => {
                    if args.len() != 1 {
                        self.error(
                            codes::E0311_INVALID_CALL,
                            span,
                            format!("method 'req.header()' membutuhkan 1 argumen (str), ditemukan {}", args.len()),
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
                    return Some(Type::Str);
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

        let ExprKind::Ident(fn_name) = &callee.kind else {
            self.error(
                codes::E0311_INVALID_CALL,
                callee.span,
                "pemanggilan fungsi hanya mendukung nama fungsi langsung atau method/namespace",
                None,
            );
            return None;
        };

        match fn_name.as_str() {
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
                if matches!(t, Type::List(_) | Type::Str | Type::Map(_, _)) {
                    return Some(Type::I64);
                }
                self.error(
                    codes::E0306_TYPE_MISMATCH,
                    args[0].span,
                    format!("'len' mengharapkan 'list[...]', 'map[...]', atau 'str', ditemukan {}", t),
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
                if matches!(t, Type::I64 | Type::F32 | Type::Str | Type::Bool) {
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
                if matches!(t, Type::I64 | Type::F32 | Type::Str) {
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
                let d_last = x_dims.last().unwrap();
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
                if !self.check_dim_eq(span, "kv_attention", &k_dims[0], &v_dims[0])
                    || !self.check_dim_eq(span, "kv_attention", &k_dims[1], &v_dims[1])
                    || !self.check_dim_eq(span, "kv_attention", q_dims.last().unwrap(), &k_dims[1])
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

        if args.len() != sig.params.len() {
            self.error(
                codes::E0311_INVALID_CALL,
                span,
                format!(
                    "fungsi '{}' membutuhkan {} argumen, tetapi diberi {}",
                    fn_name,
                    sig.params.len(),
                    args.len()
                ),
                None,
            );
            return None;
        }

        let mut sym_bindings: HashMap<String, Dim> = HashMap::new();
        for ((pname, pty), arg_expr) in sig.params.iter().zip(args.iter()) {
            let Some(arg_ty) = self.check_expr(arg_expr, Some(pty), ctx) else {
                continue;
            };
            self.unify_call_arg(fn_name, pname, pty, &arg_ty, &mut sym_bindings, arg_expr.span);
        }

        Some(Self::substitute_type(&sig.return_type, &sym_bindings))
    }

    fn check_namespace_call(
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
            ("json", "parse") => {
                if args.len() != 2 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!("'json.parse' membutuhkan 2 argumen (json_str, TargetType), ditemukan {}", args.len()),
                        None,
                    );
                    return None;
                }
                let st = self.check_expr(&args[0], Some(&Type::Str), ctx)?;
                if st != Type::Str {
                    self.error(
                        codes::E0306_TYPE_MISMATCH,
                        args[0].span,
                        format!("argumen pertama 'json.parse' harus 'str', ditemukan {}", st),
                        None,
                    );
                    return None;
                }
                self.resolve_type_arg_expr(&args[1], ctx)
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
            ("http", "response") => {
                if args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'http.response' membutuhkan 3 argumen (status: i64, content_type: str, body: str), ditemukan {}",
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
                Some(Type::Response)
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
            ("proc", "run") => {
                if args.len() != 2 && args.len() != 3 {
                    self.error(
                        codes::E0311_INVALID_CALL,
                        span,
                        format!(
                            "'proc.run' membutuhkan 2 atau 3 argumen (cmd: str, args: list[str], [env: map[str, str]]), ditemukan {}",
                            args.len()
                        ),
                        None,
                    );
                    return None;
                }
                self.expect_arg_type(&args[0], &Type::Str, "cmd 'proc.run'", ctx);
                self.expect_arg_type(
                    &args[1],
                    &Type::List(Box::new(Type::Str)),
                    "args 'proc.run'",
                    ctx,
                );
                if args.len() == 3 {
                    let env_ty = Type::Map(Box::new(Type::Str), Box::new(Type::Str));
                    self.expect_arg_type(&args[2], &env_ty, "env 'proc.run'", ctx);
                }
                Some(Type::ProcResult)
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

    fn resolve_type_arg_expr(&mut self, expr: &Expr, ctx: &mut FnCtx) -> Option<Type> {
        let resolved = match &expr.kind {
            ExprKind::TypeArg(ann) => {
                self.resolve_body_type_ann(ann, &ctx.sig_syms, &mut ctx.runtime_syms)?
            }
            ExprKind::Ident(name) => match name.as_str() {
                "i64" => Type::I64,
                "f32" => Type::F32,
                "bool" => Type::Bool,
                "str" => Type::Str,
                other if self.schemas.contains_key(other) => Type::Schema(other.to_string()),
                other => {
                    self.error(
                        codes::E0307_UNDEFINED_SYMBOL,
                        expr.span,
                        format!("tipe atau schema '{}' tidak ditemukan", other),
                        Some("contoh target tipe: Answer, f32[?N, 1536], list[str], str, i64".to_string()),
                    );
                    return None;
                }
            },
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
                if !matches!(fty, Type::I64 | Type::F32 | Type::Bool | Type::Str) {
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
            Type::Void | Type::I64 | Type::F32 | Type::Bool | Type::Str | Type::Schema(_) => true,
            Type::Tensor(_) => true,
            Type::List(inner) => Self::is_mcp_serializable_type(inner),
            Type::Map(k, v) => matches!(**k, Type::Str) && Self::is_mcp_serializable_type(v),
            _ => false,
        }
    }

    fn unify_call_arg(
        &mut self,
        fn_name: &str,
        param_name: &str,
        param_ty: &Type,
        arg_ty: &Type,
        sym_bindings: &mut HashMap<String, Dim>,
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
                    match pd {
                        Dim::Lit(expected_lit) => {
                            if ad != &Dim::Lit(*expected_lit) {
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
                                        expected_lit, ad
                                    )),
                                );
                                return;
                            }
                        }
                        Dim::Sym(sym) => {
                            if let Some(prev) = sym_bindings.get(sym) {
                                if prev != ad {
                                    self.shape_error(
                                        codes::E0303_SYMBOLIC_DIM_CONFLICT,
                                        span,
                                        format!(
                                            "konflik dimensi simbolik '{}' saat memanggil '{}': sebelumnya terikat ke '{}', argumen '{}' memberi '{}'",
                                            sym, fn_name, prev, param_name, ad
                                        ),
                                        Some(format!(
                                            "pastikan semua argumen yang berbagi simbol '{}' memiliki dimensi yang sama",
                                            sym
                                        )),
                                    );
                                    return;
                                }
                            } else {
                                sym_bindings.insert(sym.clone(), ad.clone());
                            }
                        }
                        Dim::Runtime(_) => {}
                    }
                }
            }
            (Type::List(p_in), Type::List(a_in)) => {
                self.unify_call_arg(fn_name, param_name, p_in, a_in, sym_bindings, span);
            }
            (Type::Map(pk, pv), Type::Map(ak, av)) => {
                self.unify_call_arg(fn_name, param_name, pk, ak, sym_bindings, span);
                self.unify_call_arg(fn_name, param_name, pv, av, sym_bindings, span);
            }
            (Type::Task(p_in), Type::Task(a_in)) => {
                self.unify_call_arg(fn_name, param_name, p_in, a_in, sym_bindings, span);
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
            Type::Tensor(dims) => Type::Tensor(
                dims.iter()
                    .map(|d| match d {
                        Dim::Sym(s) => sym_bindings.get(s).cloned().unwrap_or_else(|| d.clone()),
                        other => other.clone(),
                    })
                    .collect(),
            ),
            Type::List(inner) => Type::List(Box::new(Self::substitute_type(inner, sym_bindings))),
            Type::Map(k, v) => Type::Map(
                Box::new(Self::substitute_type(k, sym_bindings)),
                Box::new(Self::substitute_type(v, sym_bindings)),
            ),
            Type::Task(inner) => Type::Task(Box::new(Self::substitute_type(inner, sym_bindings))),
            other => other.clone(),
        }
    }
}

struct FnCtx {
    sig: FnSig,
    sig_syms: HashSet<String>,
    runtime_syms: HashSet<String>,
    scopes: Vec<HashMap<String, Binding>>,
    loop_depth: usize,
}

impl FnCtx {
    fn lookup(&self, name: &str) -> Option<&Binding> {
        for scope in self.scopes.iter().rev() {
            if let Some(b) = scope.get(name) {
                return Some(b);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::lex;
    use crate::parser::parse;

    fn check_code(code: &str) -> Result<CheckedProgram, Vec<Diagnostic>> {
        let src = SourceFile::new("test.mr", code);
        let tokens = lex(&src).expect("lex ok");
        let prog = parse(&src, &tokens).expect("parse ok");
        check(&src, prog)
    }

    #[test]
    fn linear_relu_passes_and_shape_error_fails() {
        let ok_code = r#"
fn linear_relu(x: f32[Batch, 512], w: f32[512, 256], b: f32[256]) -> f32[Batch, 256] {
    let hidden = x @ w + b
    return relu(hidden)
}

fn main() {
    let x = zeros(4, 512)
    let w = rand(512, 256)
    let b = zeros(256)
    let out = linear_relu(x, w, b)
    print(out.shape)
}
"#;
        assert!(check_code(ok_code).is_ok());

        let bad_code = r#"
fn linear_relu(x: f32[Batch, 512], w: f32[512, 256], b: f32[256]) -> f32[Batch, 256] {
    let hidden = x @ w + b
    return relu(hidden)
}

fn main() {
    let x = zeros(4, 512)
    let w = rand(256, 128)
    let b = zeros(256)
    let out = linear_relu(x, w, b)
    print(out.shape)
}
"#;
        let errs = check_code(bad_code).unwrap_err();
        assert!(!errs.is_empty());
        assert_eq!(errs[0].code, codes::E0301_MATMUL_SHAPE);
        assert!(errs[0].help.is_some());
    }

    #[test]
    fn symbolic_dim_mismatch_and_call_site_conflict() {
        let body_mismatch = r#"
fn bad(x: f32[N, A], y: f32[B, 64]) -> f32[N, 64] {
    return x @ y
}
"#;
        let errs = check_code(body_mismatch).unwrap_err();
        assert_eq!(errs[0].code, codes::E0303_SYMBOLIC_DIM_CONFLICT);
        assert!(errs[0].help.as_ref().unwrap().contains("pakai nama dim yang sama"));

        let call_conflict = r#"
fn dot(a: f32[D], b: f32[D]) -> f32 {
    return a @ b
}
fn main() {
    let r = dot(zeros(128), zeros(64))
    print(r)
}
"#;
        let errs = check_code(call_conflict).unwrap_err();
        assert_eq!(errs[0].code, codes::E0303_SYMBOLIC_DIM_CONFLICT);
    }

    #[test]
    fn runtime_dim_question_mark_and_boundary_annotation_rules() {
        let missing_ann = r#"
fn main() {
    let vecs = llm.embed(["hi"])
    print(vecs.shape)
}
"#;
        let errs = check_code(missing_ann).unwrap_err();
        assert_eq!(errs[0].code, codes::E0304_UNANNOTATED_BOUNDARY);

        let missing_question = r#"
fn main() {
    let vecs: f32[N, 1536] = llm.embed(["hi"])
    print(vecs.shape)
}
"#;
        let errs = check_code(missing_question).unwrap_err();
        assert_eq!(errs[0].code, codes::E0305_UNBOUND_DIM);
        assert!(errs[0].help.as_ref().unwrap().contains("?N"));

        let non_literal_rand = r#"
fn make(n: i64) -> f32[4, 128] {
    let t = rand(n, 128)
    return zeros(4, 128)
}
"#;
        let errs = check_code(non_literal_rand).unwrap_err();
        assert_eq!(errs[0].code, codes::E0304_UNANNOTATED_BOUNDARY);

        let valid_rag = r#"
schema Answer {
    text: str
    confidence: f32
}

fn top_doc(docs: list[str], vecs: f32[N, D], q: f32[D]) -> str {
    let scores = vecs @ q
    return docs[argmax(scores)]
}

fn main() {
    let docs = ["a", "b"]
    let vecs: f32[?N, 1536] = llm.embed(docs)
    let q: f32[1536] = llm.embed_one("q")
    let ctx = top_doc(docs, vecs, q)
    let ans: Answer = llm.ask(ctx, Answer)
    print(ans.text)
}
"#;
        assert!(check_code(valid_rag).is_ok());
    }

    #[test]
    fn immutability_and_spawn_join_checks() {
        let immut = r#"
fn main() {
    let x = 1
    x = 2
}
"#;
        let errs = check_code(immut).unwrap_err();
        assert_eq!(errs[0].code, codes::E0308_IMMUTABILITY);

        let spawn_ok = r#"
fn ask_one(i: i64) -> str {
    return llm.ask("item " + str(i))
}
fn main() {
    var tasks: list[Task[str]] = []
    for i in 0..5 {
        tasks.push(spawn ask_one(i))
    }
    for t in tasks {
        let out: str = join(t)
        print(out)
    }
}
"#;
        assert!(check_code(spawn_ok).is_ok());
    }

    #[test]
    fn while_loop_checks_bool_condition() {
        let ok = r#"
fn main() {
    var i = 0
    while i < 5 {
        if i == 2 {
            break
        }
        i = i + 1
    }
}
"#;
        assert!(check_code(ok).is_ok());

        let bad = r#"
fn main() {
    while 123 {
        break
    }
}
"#;
        let errs = check_code(bad).unwrap_err();
        assert_eq!(errs[0].code, codes::E0306_TYPE_MISMATCH);
    }

    #[test]
    fn http_serve_validates_handler_signature() {
        let ok = r#"
schema Ping {
    ok: bool
}
fn handle(req: Request) -> Response {
    let h = req.header("X-Test")
    if req.path == "/ping" {
        return http.json(200, Ping { ok: true })
    }
    return http.text(404, "missing:" + h)
}
fn main() {
    http.serve("127.0.0.1:8080", handle)
}
"#;
        assert!(check_code(ok).is_ok());

        let bad_sig = r#"
fn wrong(x: i64) -> str {
    return str(x)
}
fn main() {
    http.serve("127.0.0.1:8080", wrong)
}
"#;
        let errs = check_code(bad_sig).unwrap_err();
        assert_eq!(errs[0].code, codes::E0306_TYPE_MISMATCH);
        assert!(errs[0].help.as_ref().unwrap().contains("fn handle(req: Request) -> Response"));
    }

    #[test]
    fn gguf_load_requires_shape_annotation() {
        let missing = r#"
fn main() {
    let w = gguf.load("model.gguf", "blk.0.w")
    print(w.shape)
}
"#;
        let errs = check_code(missing).unwrap_err();
        assert_eq!(errs[0].code, codes::E0304_UNANNOTATED_BOUNDARY);

        let ok = r#"
fn main() {
    let names = gguf.tensors("model.gguf")
    let arch = gguf.meta("model.gguf", "general.architecture")
    let w: f32[32, 16] = gguf.load("model.gguf", "blk.0.w")
    let b: f32[?D] = gguf.load("model.gguf", "blk.0.b")
    print(arch + str(len(names)))
    print(w.shape)
    print(b.shape)
}
"#;
        assert!(check_code(ok).is_ok());
    }

    #[test]
    fn autograd_and_diff_tensor_ops_shape_checked() {
        let ok = r#"
fn main() {
    autograd.reset()
    let x: f32[2, 3] = json.parse("[[1,2,3],[4,5,6]]", f32[2, 3])
    let w: f32[3, 2] = autograd.track(rand(3, 2))
    let b = ones(2)
    let wt = transpose(w)
    let h = sigmoid(tanh(x @ w + b))
    let sm = softmax(h)
    let l1 = mse_loss(sm, zeros(2, 2))
    let l2 = cross_entropy(h, zeros(2, 2))
    let loss = l1 + l2 + mean(exp(h)) + mean(log(sm + 0.01))
    autograd.backward(loss)
    let gw = autograd.grad(w)
    let wd = autograd.detach(w) - 0.1 * gw
    print(wt.shape)
    print(wd.shape)
}
"#;
        assert!(check_code(ok).is_ok());

        let bad_mse = r#"
fn main() {
    let a = zeros(2, 3)
    let b = zeros(2, 4)
    print(mse_loss(a, b))
}
"#;
        let errs = check_code(bad_mse).unwrap_err();
        assert_eq!(errs[0].code, codes::E0302_BROADCAST_SHAPE);
    }

    #[test]
    fn python_bridge_types_and_boundary_checks() {
        let ok = r#"
schema PyStat {
    root: f32
    label: str
}
fn main() {
    let s: f32 = py.call("math", "sqrt", 9.0, f32)
    let p: PyStat = py.eval("{'root': 3.0, 'label': 'ok'}", PyStat)
    let t: f32[?N, 2] = py.eval("[[1, 2], [3, 4]]", f32[?N, 2])
    print(str(s) + ":" + p.label)
    print(t.shape)
}
"#;
        assert!(check_code(ok).is_ok());

        let bad_mismatch = r#"
schema PyStat {
    root: f32
    label: str
}
fn main() {
    let t: f32[2, 2] = py.eval("{'root': 1.0, 'label': 'x'}", PyStat)
    print(t.shape)
}
"#;
        let errs = check_code(bad_mismatch).unwrap_err();
        assert_eq!(errs[0].code, codes::E0306_TYPE_MISMATCH);

        let bad_arg = r#"
fn main() {
    let x = zeros(2)
    let r = py.call("math", "sqrt", x + x, f32)
    let u = zeros(0)
    let r2: f32 = py.call("bad", "fn", zeros(2), f32)
    print(str(r) + str(r2) + str(argmax(u)))
}
"#;
        assert!(check_code(bad_arg).is_ok());

        let bad_void_arg = r#"
fn helper() {
    print("hi")
}
fn main() {
    let s: str = py.call("os", "getcwd", helper(), str)
    print(s)
}
"#;
        let err_void = check_code(bad_void_arg).unwrap_err();
        assert_eq!(err_void[0].code, codes::E0306_TYPE_MISMATCH);
    }

    #[test]
    fn extern_fn_ffi_validation() {
        let ok = r#"
extern fn c_weighted_sum(a: f32, b: f32) -> f32
extern fn c_scale(x: f32[N, M], k: f32) -> f32[N, M]

fn main() {
    let x = ones(2, 3)
    let y = c_scale(x, 2.0)
    print(c_weighted_sum(1.0, 2.0))
    print(y.shape)
}
"#;
        assert!(check_code(ok).is_ok());

        let bad_list = r#"
extern fn bad_take(xs: list[str]) -> i64
fn main() {
    print(bad_take(["a"]))
}
"#;
        let errs = check_code(bad_list).unwrap_err();
        assert_eq!(errs[0].code, codes::E0306_TYPE_MISMATCH);
    }

    #[test]
    fn transformer_primitives_shape_checked() {
        let ok = r#"
fn step_block(x: f32[D], w: f32[D], table: f32[V, D], kc: f32[MaxS, D], vc: f32[MaxS, D], id: i64, pos: i64) -> f32[D] {
    let e = embed(table, id)
    let n = rmsnorm(x + e, w, 0.00001)
    let r = rope(silu(n), pos, 10000.0)
    let kc2 = cache_write(kc, pos, r)
    let vc2 = cache_write(vc, pos, n)
    return kv_attention(r, kc2, vc2, pos + 1)
}
fn main() {
    let x = ones(4)
    let w = ones(4)
    let tbl = ones(8, 4)
    let kc = zeros(16, 4)
    let vc = zeros(16, 4)
    let y = step_block(x, w, tbl, kc, vc, 1, 0)
    let q = ones(3, 4)
    let ca = causal_attention(q, q, q)
    print(y.shape)
    print(ca.shape)
}
"#;
        assert!(check_code(ok).is_ok());

        let bad_rms = r#"
fn main() {
    let x = ones(2, 4)
    let w = ones(8)
    print(rmsnorm(x, w, 0.00001))
}
"#;
        assert_eq!(check_code(bad_rms).unwrap_err()[0].code, codes::E0302_BROADCAST_SHAPE);

        let bad_rope_odd = r#"
fn main() {
    let x = ones(3)
    print(rope(x, 0, 10000.0))
}
"#;
        assert_eq!(check_code(bad_rope_odd).unwrap_err()[0].code, codes::E0302_BROADCAST_SHAPE);

        let bad_causal = r#"
fn main() {
    let q = ones(2, 4)
    let k = ones(3, 4)
    print(causal_attention(q, k, q))
}
"#;
        assert_eq!(check_code(bad_causal).unwrap_err()[0].code, codes::E0302_BROADCAST_SHAPE);
    }

    #[test]
    fn phase1_second_brain_and_mcp_checks() {
        let ok = r#"
schema NoteRow {
    id: i64
    title: str
}
schema AskIn {
    query: str
    k: i64
}
schema AskOut {
    hits: list[NoteRow]
    top_score: f32
}
fn handle_ask(inp: AskIn) -> AskOut {
    let docs: f32[?N, ?D] = db.load_vecs(":memory:", "vecs")
    let one: f32[?D] = db.get_vec(":memory:", "vecs", "k1")
    let nrm = l2_norm(one)
    let scores = cosine_sim(docs, one)
    let idxs = topk(scores, inp.k)
    let best = scores[idxs[0]]
    let _parts = str.split(str.lower(inp.query), " ")
    let _joined = str.join(_parts, "-")
    let _now = time.now_ms()
    io.eprint(nrm)
    let rows = db.query_params(":memory:", "SELECT id, title FROM notes WHERE title = ?1", [str.trim(inp.query)], NoteRow)
    return AskOut { hits: rows, top_score: best }
}
fn main() {
    mcp.tool("ask", "Search notes", handle_ask)
}
"#;
        assert!(check_code(ok).is_ok());

        let bad_unannotated = r#"
fn main() {
    let m = db.load_vecs(":memory:", "vecs")
    print(m)
}
"#;
        assert_eq!(
            check_code(bad_unannotated).unwrap_err()[0].code,
            codes::E0304_UNANNOTATED_BOUNDARY
        );

        let bad_vec = r#"
fn main() {
    let v = db.get_vec(":memory:", "vecs", "k1")
    print(v)
}
"#;
        assert_eq!(
            check_code(bad_vec).unwrap_err()[0].code,
            codes::E0304_UNANNOTATED_BOUNDARY
        );

        let bad_mcp_sig = r#"
fn wrong(a: str, b: str) -> str {
    return a + b
}
fn main() {
    mcp.tool("wrong", "Bad handler", wrong)
}
"#;
        assert_eq!(
            check_code(bad_mcp_sig).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );
    }

    #[test]
    fn phase1_sprint2_stream_and_multi_worker_checks() {
        let ok = r#"
fn on_tok(chunk: str) {
    io.eprint(chunk)
}
fn handle(req: Request) -> Response {
    return http.text(200, req.path)
}
fn main() {
    let a: str = llm.stream("hi")
    let b: str = llm.stream("hi", on_tok)
    print(a + b)
    if false {
        http.serve("127.0.0.1:0", handle, 4)
        mcp.serve_http("127.0.0.1:0", "srv", "0.1.0", 2)
    }
}
"#;
        assert!(check_code(ok).is_ok());

        let bad_cb = r#"
fn bad_tok(chunk: str) -> i64 {
    return len(chunk)
}
fn main() {
    let _s = llm.stream("hi", bad_tok)
}
"#;
        assert_eq!(
            check_code(bad_cb).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        let bad_workers = r#"
fn handle(req: Request) -> Response {
    return http.text(200, "ok")
}
fn main() {
    http.serve("127.0.0.1:0", handle, "four")
}
"#;
        assert_eq!(
            check_code(bad_workers).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );

        let bad_mcp_workers = r#"
fn main() {
    mcp.serve_http("127.0.0.1:0", "srv", "0.1.0", true)
}
"#;
        assert_eq!(
            check_code(bad_mcp_workers).unwrap_err()[0].code,
            codes::E0306_TYPE_MISMATCH
        );
    }

    #[test]
    fn tahap0_1_map_os_proc_and_str_byte_checks() {
        let ok = r#"
fn use_map(m: map[str, i64]) -> i64 {
    if m.has("k") {
        return m["k"] + len(m)
    }
    return m.get("missing", 42)
}

fn main() {
    let empty: map[str, i64] = {}
    var counts: map[str, i64] = { "a": 1, "b": 2 }
    counts["c"] = 3
    let removed: bool = counts.remove("a")
    let ks: list[str] = counts.keys()
    let vs: list[i64] = counts.values()
    let n: i64 = counts.len()

    let ints: map[i64, str] = { 1: "one" }
    let flags: map[bool, i64] = { true: 1, false: 0 }

    let args: list[str] = os.args()
    let b: i64 = str.byte_at("AZ", 0)
    let ch: str = str.from_byte(b)
    let env_map: map[str, str] = { "MORA_ENV": "1" }
    let res: ProcResult = proc.run("echo", ["hello"], env_map)
    let res2: ProcResult = proc.run("echo", args)
    print(str(empty.len()) + str(removed) + str(len(ks)) + str(len(vs)) + str(n))
    print(ints[1] + str(flags[true]) + ch + res.stdout + res.stderr + str(res2.status))
    if false {
        os.exit(0)
    }
}
"#;
        assert!(check_code(ok).is_ok(), "expected ok: {:?}", check_code(ok).err());

        let unannotated_empty = r#"
fn main() {
    let m = {}
    print(m)
}
"#;
        assert!(check_code(unannotated_empty).is_err());

        let bad_key = r#"
fn main() {
    let m: map[f32, i64] = {}
    print(m)
}
"#;
        assert_eq!(check_code(bad_key).unwrap_err()[0].code, codes::E0306_TYPE_MISMATCH);

        let immut_assign = r#"
fn main() {
    let m: map[str, i64] = { "a": 1 }
    m["b"] = 2
}
"#;
        assert_eq!(
            check_code(immut_assign).unwrap_err()[0].code,
            codes::E0308_IMMUTABILITY
        );

        let immut_remove = r#"
fn main() {
    let m: map[str, i64] = { "a": 1 }
    m.remove("a")
}
"#;
        assert_eq!(
            check_code(immut_remove).unwrap_err()[0].code,
            codes::E0308_IMMUTABILITY
        );

        let bad_exit = r#"
fn main() {
    os.exit("1")
}
"#;
        assert_eq!(check_code(bad_exit).unwrap_err()[0].code, codes::E0306_TYPE_MISMATCH);

        let bad_proc_env = r#"
fn main() {
    let _r: ProcResult = proc.run("echo", ["hi"], { "K": 1 })
}
"#;
        assert!(check_code(bad_proc_env).is_err());
    }
}
