// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use crate::ast::*;
use crate::diagnostic::{codes, Diagnostic};
use crate::span::{SourceFile, Span};
use crate::token::{Token, TokenKind};

pub fn parse(source: &SourceFile, tokens: &[Token]) -> Result<Program, Vec<Diagnostic>> {
    let mut parser = Parser::new(source, tokens);
    let program = parser.parse_program();
    if parser.errors.is_empty() {
        Ok(program)
    } else {
        Err(parser.errors)
    }
}

struct Parser<'a> {
    source: &'a SourceFile,
    tokens: &'a [Token],
    pos: usize,
    errors: Vec<Diagnostic>,
}

type ParsedSignature = (String, Span, Vec<Param>, Option<TypeAnn>, Span);

impl<'a> Parser<'a> {
    fn new(source: &'a SourceFile, tokens: &'a [Token]) -> Self {
        Self {
            source,
            tokens,
            pos: 0,
            errors: Vec::new(),
        }
    }

    #[inline(always)]
    fn current(&self) -> &'a Token {
        self.tokens
            .get(self.pos)
            .unwrap_or_else(|| self.tokens.last().expect("tokens always ends with Eof"))
    }

    #[inline(always)]
    fn peek_raw(&self, offset: usize) -> &'a Token {
        self.tokens
            .get(self.pos + offset)
            .unwrap_or_else(|| self.tokens.last().expect("tokens always ends with Eof"))
    }

    #[inline(always)]
    fn peek_skip_nl(&self) -> &'a Token {
        let mut idx = self.pos;
        while let Some(tok) = self.tokens.get(idx) {
            if tok.kind == TokenKind::Newline {
                idx += 1;
            } else {
                return tok;
            }
        }
        self.tokens.last().expect("tokens always ends with Eof")
    }

    #[inline(always)]
    fn skip_newlines(&mut self) {
        while matches!(self.current().kind, TokenKind::Newline) {
            self.pos += 1;
        }
    }

    #[inline(always)]
    fn skip_separators(&mut self) {
        while matches!(
            self.current().kind,
            TokenKind::Newline | TokenKind::Semicolon
        ) {
            self.pos += 1;
        }
    }

    #[inline(always)]
    fn at_eof(&self) -> bool {
        self.current().kind == TokenKind::Eof
    }

    /// Zero-clone cursor advance returning &'a Token (decoupled from &mut self via lifetime 'a).
    #[inline(always)]
    fn bump(&mut self) -> &'a Token {
        let tok = self.current();
        if tok.kind != TokenKind::Eof {
            self.pos += 1;
        }
        tok
    }

    fn error(&mut self, code: &str, span: Span, msg: impl Into<String>, help: Option<&str>) {
        self.errors.push(Diagnostic::from_source(
            code,
            "syntax",
            msg,
            self.source,
            span,
            help.map(ToString::to_string),
        ));
    }

    fn synchronize_top_level(&mut self) {
        while !self.at_eof() {
            if matches!(
                self.current().kind,
                TokenKind::Fn
                    | TokenKind::Schema
                    | TokenKind::Enum
                    | TokenKind::Trait
                    | TokenKind::Impl
                    | TokenKind::Extern
                    | TokenKind::Import
            ) || matches!(&self.current().kind, TokenKind::Ident(s) if s == "test")
            {
                return;
            }
            self.bump();
        }
    }

    fn synchronize_stmt(&mut self) {
        while !self.at_eof() {
            match self.current().kind {
                TokenKind::Newline | TokenKind::Semicolon => {
                    self.bump();
                    return;
                }
                TokenKind::RBrace => return,
                _ => {
                    self.bump();
                }
            }
        }
    }

    fn expect_ident(&mut self, what: &str) -> Option<(String, Span)> {
        self.skip_newlines();
        let tok = self.current();
        match &tok.kind {
            TokenKind::Ident(name) => {
                let res = (name.clone(), tok.span);
                self.bump();
                Some(res)
            }
            _ => {
                self.error(
                    codes::E0202_EXPECTED_ELEMENT,
                    tok.span,
                    format!("mengharapkan {}, ditemukan {}", what, tok.kind.describe()),
                    None,
                );
                None
            }
        }
    }

    fn expect_kind(&mut self, expected: TokenKind, what: &str, skip_nl: bool) -> Option<Token> {
        if skip_nl {
            self.skip_newlines();
        }
        let tok = self.current().clone();
        if std::mem::discriminant(&tok.kind) == std::mem::discriminant(&expected) {
            self.bump();
            Some(tok)
        } else {
            self.error(
                codes::E0201_SYNTAX_ERROR,
                tok.span,
                format!("mengharapkan {}, ditemukan {}", what, tok.kind.describe()),
                None,
            );
            None
        }
    }

    fn parse_program(&mut self) -> Program {
        let mut items = Vec::new();
        loop {
            self.skip_separators();
            if self.at_eof() {
                break;
            }
            match self.current().kind {
                TokenKind::Import => {
                    if let Some(imp) = self.parse_import() {
                        items.push(Item::Import(imp));
                    } else {
                        self.synchronize_top_level();
                    }
                }
                TokenKind::Schema => {
                    if let Some(s) = self.parse_schema() {
                        items.push(Item::Schema(s));
                    } else {
                        self.synchronize_top_level();
                    }
                }
                TokenKind::Enum => {
                    if let Some(e) = self.parse_enum() {
                        items.push(Item::Enum(e));
                    } else {
                        self.synchronize_top_level();
                    }
                }
                TokenKind::Trait => {
                    if let Some(tr) = self.parse_trait() {
                        items.push(Item::Trait(tr));
                    } else {
                        self.synchronize_top_level();
                    }
                }
                TokenKind::Impl => {
                    if let Some(imp) = self.parse_impl() {
                        items.push(Item::Impl(imp));
                    } else {
                        self.synchronize_top_level();
                    }
                }
                TokenKind::Fn => {
                    if let Some(f) = self.parse_fn() {
                        items.push(Item::Fn(f));
                    } else {
                        self.synchronize_top_level();
                    }
                }
                TokenKind::Extern => {
                    if let Some(ef) = self.parse_extern_fn() {
                        items.push(Item::ExternFn(ef));
                    } else {
                        self.synchronize_top_level();
                    }
                }
                TokenKind::Ident(ref s) if s == "test" => {
                    if let Some(t) = self.parse_test_decl() {
                        items.push(Item::Test(t));
                    } else {
                        self.synchronize_top_level();
                    }
                }
                _ => {
                    let tok = self.current().clone();
                    self.error(
                        codes::E0201_SYNTAX_ERROR,
                        tok.span,
                        format!(
                            "di level top-level hanya boleh 'import', 'fn', 'extern fn', 'schema', 'enum', 'trait', 'impl', atau 'test', ditemukan {}",
                            tok.kind.describe()
                        ),
                        Some("bungkus kode eksekusi di dalam `fn main() { ... }` atau `test \"nama\" { ... }`"),
                    );
                    self.bump();
                    self.synchronize_top_level();
                }
            }
        }
        Program { items }
    }

    fn parse_import(&mut self) -> Option<ImportDecl> {
        let kw = self.bump(); // 'import'
        let tok = self.current().clone();
        match tok.kind {
            TokenKind::Str(path) => {
                self.bump();
                Some(ImportDecl {
                    path,
                    span: kw.span.merge(tok.span),
                })
            }
            _ => {
                self.error(
                    codes::E0201_SYNTAX_ERROR,
                    tok.span,
                    format!(
                        "mengharapkan string path modul setelah 'import', ditemukan {}",
                        tok.kind.describe()
                    ),
                    Some("contoh: `import \"./layers.mr\"`"),
                );
                None
            }
        }
    }

    fn parse_type_params(&mut self) -> Option<Vec<TypeParam>> {
        if self.current().kind != TokenKind::LBracket {
            return Some(Vec::new());
        }
        let open = self.bump(); // '['
        let mut params = Vec::new();
        loop {
            self.skip_newlines();
            if self.current().kind == TokenKind::RBracket {
                let close = self.bump();
                if params.is_empty() {
                    self.error(
                        codes::E0202_EXPECTED_ELEMENT,
                        open.span.merge(close.span),
                        "daftar parameter tipe generik '[...]' tidak boleh kosong",
                        None,
                    );
                    return None;
                }
                return Some(params);
            }
            let (name, name_span) = self.expect_ident("nama parameter tipe generik")?;
            let mut bounds = Vec::new();
            let mut end_span = name_span;
            if self.current().kind == TokenKind::Colon {
                self.bump(); // ':'
                loop {
                    let (bname, bspan) = self.expect_ident("nama trait bound")?;
                    bounds.push((bname, bspan));
                    end_span = bspan;
                    if self.current().kind == TokenKind::Plus {
                        self.bump();
                        continue;
                    }
                    break;
                }
            }
            params.push(TypeParam {
                name,
                name_span,
                bounds,
                span: name_span.merge(end_span),
            });
            self.skip_newlines();
            if self.current().kind == TokenKind::Comma {
                self.bump();
                continue;
            } else if self.current().kind == TokenKind::RBracket {
                self.bump();
                return Some(params);
            } else {
                let tok = self.current().clone();
                self.error(
                    codes::E0201_SYNTAX_ERROR,
                    tok.span,
                    format!(
                        "mengharapkan ',' atau ']' pada parameter tipe generik, ditemukan {}",
                        tok.kind.describe()
                    ),
                    None,
                );
                return None;
            }
        }
    }

    fn parse_type_args_list(&mut self) -> Option<(Vec<TypeAnn>, Span)> {
        let open = self.expect_kind(TokenKind::LBracket, "'['", false)?;
        let mut args = Vec::new();
        loop {
            self.skip_newlines();
            if self.current().kind == TokenKind::RBracket {
                let close = self.bump();
                if args.is_empty() {
                    self.error(
                        codes::E0202_EXPECTED_ELEMENT,
                        open.span.merge(close.span),
                        "daftar argumen tipe '[...]' tidak boleh kosong",
                        None,
                    );
                    return None;
                }
                return Some((args, close.span));
            }
            args.push(self.parse_type_ann()?);
            self.skip_newlines();
            if self.current().kind == TokenKind::Comma {
                self.bump();
                continue;
            } else if self.current().kind == TokenKind::RBracket {
                let close = self.bump();
                return Some((args, close.span));
            } else {
                let tok = self.current().clone();
                self.error(
                    codes::E0201_SYNTAX_ERROR,
                    tok.span,
                    format!(
                        "mengharapkan ',' atau ']' pada argumen tipe, ditemukan {}",
                        tok.kind.describe()
                    ),
                    None,
                );
                return None;
            }
        }
    }

    fn parse_schema(&mut self) -> Option<SchemaDecl> {
        let kw = self.bump(); // 'schema'
        let (name, name_span) = self.expect_ident("nama schema")?;
        let type_params = self.parse_type_params()?;
        self.expect_kind(TokenKind::LBrace, "'{'", true)?;
        let mut fields = Vec::new();
        loop {
            while matches!(
                self.current().kind,
                TokenKind::Newline | TokenKind::Semicolon | TokenKind::Comma
            ) {
                self.bump();
            }
            if self.current().kind == TokenKind::RBrace {
                let close = self.bump();
                return Some(SchemaDecl {
                    name,
                    name_span,
                    type_params,
                    fields,
                    span: kw.span.merge(close.span),
                });
            }
            if self.at_eof() {
                let sp = self.current().span;
                self.error(
                    codes::E0201_SYNTAX_ERROR,
                    sp,
                    format!("schema '{}' tidak ditutup dengan '}}'", name),
                    None,
                );
                return None;
            }
            let (fname, fspan) = self.expect_ident("nama field schema")?;
            self.expect_kind(TokenKind::Colon, "':'", false)?;
            let fty = self.parse_type_ann()?;
            let span = fspan.merge(fty.span());
            fields.push(SchemaField {
                name: fname,
                name_span: fspan,
                ty: fty,
                span,
            });
            if !matches!(
                self.current().kind,
                TokenKind::Newline | TokenKind::Comma | TokenKind::Semicolon | TokenKind::RBrace
            ) {
                let tok = self.current().clone();
                self.error(
                    codes::E0201_SYNTAX_ERROR,
                    tok.span,
                    format!(
                        "mengharapkan baris baru, ',', atau '}}' setelah field schema, ditemukan {}",
                        tok.kind.describe()
                    ),
                    None,
                );
                return None;
            }
        }
    }

    fn parse_enum(&mut self) -> Option<EnumDecl> {
        let kw = self.bump(); // 'enum'
        let (name, name_span) = self.expect_ident("nama enum")?;
        self.expect_kind(TokenKind::LBrace, "'{'", true)?;
        let mut variants = Vec::new();
        loop {
            while matches!(
                self.current().kind,
                TokenKind::Newline | TokenKind::Semicolon | TokenKind::Comma
            ) {
                self.bump();
            }
            if self.current().kind == TokenKind::RBrace {
                let close = self.bump();
                return Some(EnumDecl {
                    name,
                    name_span,
                    variants,
                    span: kw.span.merge(close.span),
                });
            }
            if self.at_eof() {
                let sp = self.current().span;
                self.error(
                    codes::E0201_SYNTAX_ERROR,
                    sp,
                    format!("enum '{}' tidak ditutup dengan '}}'", name),
                    None,
                );
                return None;
            }
            let (vname, vspan) = self.expect_ident("nama varian enum")?;
            let mut fields = Vec::new();
            let mut end_span = vspan;
            if self.current().kind == TokenKind::LParen {
                self.bump(); // '('
                loop {
                    self.skip_newlines();
                    if self.current().kind == TokenKind::RParen {
                        end_span = self.bump().span;
                        break;
                    }
                    fields.push(self.parse_type_ann()?);
                    self.skip_newlines();
                    if self.current().kind == TokenKind::Comma {
                        self.bump();
                        continue;
                    } else if self.current().kind == TokenKind::RParen {
                        end_span = self.bump().span;
                        break;
                    } else {
                        let tok = self.current().clone();
                        self.error(
                            codes::E0201_SYNTAX_ERROR,
                            tok.span,
                            format!(
                                "mengharapkan ',' atau ')' pada payload varian enum '{}', ditemukan {}",
                                vname,
                                tok.kind.describe()
                            ),
                            None,
                        );
                        return None;
                    }
                }
            }
            variants.push(EnumVariant {
                name: vname,
                name_span: vspan,
                fields,
                span: vspan.merge(end_span),
            });
            if !matches!(
                self.current().kind,
                TokenKind::Newline | TokenKind::Comma | TokenKind::Semicolon | TokenKind::RBrace
            ) {
                let tok = self.current().clone();
                self.error(
                    codes::E0201_SYNTAX_ERROR,
                    tok.span,
                    format!(
                        "mengharapkan baris baru, ',', atau '}}' setelah varian enum, ditemukan {}",
                        tok.kind.describe()
                    ),
                    None,
                );
                return None;
            }
        }
    }

    fn parse_trait(&mut self) -> Option<TraitDecl> {
        let kw = self.bump(); // 'trait'
        let (name, name_span) = self.expect_ident("nama trait")?;
        self.expect_kind(TokenKind::LBrace, "'{'", true)?;
        let mut methods = Vec::new();
        loop {
            while matches!(
                self.current().kind,
                TokenKind::Newline | TokenKind::Semicolon
            ) {
                self.bump();
            }
            if self.current().kind == TokenKind::RBrace {
                let close = self.bump();
                return Some(TraitDecl {
                    name,
                    name_span,
                    methods,
                    span: kw.span.merge(close.span),
                });
            }
            if self.at_eof() {
                let sp = self.current().span;
                self.error(
                    codes::E0201_SYNTAX_ERROR,
                    sp,
                    format!("blok trait '{}' tidak ditutup dengan '}}'", name),
                    None,
                );
                return None;
            }
            if self.current().kind != TokenKind::Fn {
                let tok = self.current().clone();
                self.error(
                    codes::E0201_SYNTAX_ERROR,
                    tok.span,
                    format!(
                        "di dalam blok trait '{}' hanya boleh deklarasi 'fn', ditemukan {}",
                        name,
                        tok.kind.describe()
                    ),
                    None,
                );
                return None;
            }
            let fn_kw = self.bump(); // 'fn'
            let ((mname, mname_span, params, return_type, sig_end), type_params, self_kind) =
                self.parse_fn_signature(Some(("Self", &[])))?;
            if !type_params.is_empty() {
                self.error(
                    codes::E0201_SYNTAX_ERROR,
                    type_params[0].span,
                    "parameter tipe generik pada method trait belum didukung",
                    None,
                );
                return None;
            }
            methods.push(TraitMethod {
                self_kind,
                name: mname,
                name_span: mname_span,
                params,
                return_type,
                span: fn_kw.span.merge(sig_end),
            });
        }
    }

    fn parse_impl(&mut self) -> Option<ImplDecl> {
        let kw = self.bump(); // 'impl'
        let type_params = self.parse_type_params()?;
        let (first_name, first_span) = self.expect_ident("nama trait atau target impl")?;
        let (trait_name, trait_span, target, target_span) = if self.current().kind == TokenKind::For
        {
            self.bump(); // 'for'
            let (tname, tspan) = self.expect_ident("nama schema atau enum target impl")?;
            (Some(first_name), Some(first_span), tname, tspan)
        } else {
            (None, None, first_name, first_span)
        };
        let target_type_args = if self.current().kind == TokenKind::LBracket {
            self.parse_type_args_list()?.0
        } else {
            Vec::new()
        };
        self.expect_kind(TokenKind::LBrace, "'{'", true)?;
        let mut methods = Vec::new();
        loop {
            while matches!(
                self.current().kind,
                TokenKind::Newline | TokenKind::Semicolon
            ) {
                self.bump();
            }
            if self.current().kind == TokenKind::RBrace {
                let close = self.bump();
                return Some(ImplDecl {
                    trait_name,
                    trait_span,
                    type_params,
                    target,
                    target_span,
                    target_type_args,
                    methods,
                    span: kw.span.merge(close.span),
                });
            }
            if self.at_eof() {
                let sp = self.current().span;
                self.error(
                    codes::E0201_SYNTAX_ERROR,
                    sp,
                    format!("blok impl '{}' tidak ditutup dengan '}}'", target),
                    None,
                );
                return None;
            }
            if self.current().kind != TokenKind::Fn {
                let tok = self.current().clone();
                self.error(
                    codes::E0201_SYNTAX_ERROR,
                    tok.span,
                    format!(
                        "di dalam blok impl '{}' hanya boleh deklarasi 'fn', ditemukan {}",
                        target,
                        tok.kind.describe()
                    ),
                    None,
                );
                return None;
            }
            methods.push(self.parse_impl_method(&target, &target_type_args)?);
        }
    }

    fn parse_impl_method(
        &mut self,
        target: &str,
        target_type_args: &[TypeAnn],
    ) -> Option<ImplMethod> {
        let kw = self.bump(); // 'fn'
        let ((name, name_span, params, return_type, _), type_params, self_kind) =
            self.parse_fn_signature(Some((target, target_type_args)))?;
        if !type_params.is_empty() {
            self.error(
                codes::E0201_SYNTAX_ERROR,
                type_params[0].span,
                "parameter tipe generik pada method impl belum didukung (deklarasikan di 'impl[T]')",
                None,
            );
            return None;
        }
        let body = self.parse_block()?;
        let span = kw.span.merge(body.span);
        Some(ImplMethod {
            self_kind,
            func: FnDecl {
                name,
                name_span,
                type_params: Vec::new(),
                params,
                return_type,
                body,
                span,
            },
        })
    }

    fn parse_fn_signature(
        &mut self,
        impl_target: Option<(&str, &[TypeAnn])>,
    ) -> Option<(ParsedSignature, Vec<TypeParam>, SelfKind)> {
        let (name, name_span) = self.expect_ident("nama fungsi")?;
        let type_params = self.parse_type_params()?;
        self.expect_kind(TokenKind::LParen, "'('", true)?;
        let mut params = Vec::new();
        let mut self_kind = SelfKind::None;
        let rparen_span = loop {
            self.skip_newlines();
            if self.current().kind == TokenKind::RParen {
                break self.bump().span;
            }
            if self.current().kind == TokenKind::Var {
                let var_tok = self.bump();
                let (pname, pspan) = self.expect_ident("nama parameter setelah 'var'")?;
                if pname != "self" || impl_target.is_none() || !params.is_empty() {
                    self.error(
                        codes::E0201_SYNTAX_ERROR,
                        var_tok.span.merge(pspan),
                        "parameter 'var self' hanya diperbolehkan sebagai parameter pertama method di dalam blok impl",
                        None,
                    );
                    return None;
                }
                if self.current().kind == TokenKind::Colon {
                    self.error(
                        codes::E0201_SYNTAX_ERROR,
                        self.current().span,
                        "parameter 'var self' tidak boleh memiliki anotasi tipe eksplisit",
                        None,
                    );
                    return None;
                }
                self_kind = SelfKind::MutValue;
                let (target_name, target_targs) = impl_target.unwrap();
                let sp = var_tok.span.merge(pspan);
                let self_ty = if target_targs.is_empty() {
                    TypeAnn::Named(target_name.to_string(), sp)
                } else {
                    TypeAnn::Generic(target_name.to_string(), target_targs.to_vec(), sp)
                };
                params.push(Param {
                    name: "self".to_string(),
                    name_span: pspan,
                    ty: self_ty,
                    span: sp,
                });
            } else if matches!(&self.current().kind, TokenKind::Ident(s) if s == "self") {
                let self_tok = self.bump();
                if impl_target.is_none() || !params.is_empty() {
                    self.error(
                        codes::E0201_SYNTAX_ERROR,
                        self_tok.span,
                        "parameter 'self' hanya diperbolehkan sebagai parameter pertama method di dalam blok impl",
                        None,
                    );
                    return None;
                }
                if self.current().kind == TokenKind::Colon {
                    self.error(
                        codes::E0201_SYNTAX_ERROR,
                        self.current().span,
                        "parameter 'self' tidak boleh memiliki anotasi tipe eksplisit",
                        None,
                    );
                    return None;
                }
                self_kind = SelfKind::Value;
                let (target_name, target_targs) = impl_target.unwrap();
                let self_ty = if target_targs.is_empty() {
                    TypeAnn::Named(target_name.to_string(), self_tok.span)
                } else {
                    TypeAnn::Generic(
                        target_name.to_string(),
                        target_targs.to_vec(),
                        self_tok.span,
                    )
                };
                params.push(Param {
                    name: "self".to_string(),
                    name_span: self_tok.span,
                    ty: self_ty,
                    span: self_tok.span,
                });
            } else {
                let (pname, pspan) = self.expect_ident("nama parameter")?;
                self.expect_kind(TokenKind::Colon, "':'", true)?;
                let pty = self.parse_type_ann()?;
                let span = pspan.merge(pty.span());
                params.push(Param {
                    name: pname,
                    name_span: pspan,
                    ty: pty,
                    span,
                });
            }
            self.skip_newlines();
            if self.current().kind == TokenKind::Comma {
                self.bump();
                continue;
            } else if self.current().kind == TokenKind::RParen {
                break self.bump().span;
            } else {
                let tok = self.current().clone();
                self.error(
                    codes::E0201_SYNTAX_ERROR,
                    tok.span,
                    format!(
                        "mengharapkan ',' atau ')' pada parameter fungsi, ditemukan {}",
                        tok.kind.describe()
                    ),
                    None,
                );
                return None;
            }
        };

        let return_type = if self.peek_skip_nl().kind == TokenKind::Arrow {
            self.skip_newlines();
            self.bump(); // '->'
            Some(self.parse_type_ann()?)
        } else {
            None
        };
        let sig_end = return_type
            .as_ref()
            .map(|r| r.span())
            .unwrap_or(rparen_span);
        Some((
            (name, name_span, params, return_type, sig_end),
            type_params,
            self_kind,
        ))
    }

    fn parse_fn(&mut self) -> Option<FnDecl> {
        let kw = self.bump(); // 'fn'
        let ((name, name_span, params, return_type, _), type_params, _) =
            self.parse_fn_signature(None)?;
        let body = self.parse_block()?;
        let span = kw.span.merge(body.span);
        Some(FnDecl {
            name,
            name_span,
            type_params,
            params,
            return_type,
            body,
            span,
        })
    }

    fn parse_extern_fn(&mut self) -> Option<ExternFnDecl> {
        let kw = self.bump(); // 'extern'
        self.expect_kind(TokenKind::Fn, "'fn' setelah 'extern'", false)?;
        let ((name, name_span, params, return_type, sig_end), type_params, _) =
            self.parse_fn_signature(None)?;
        if !type_params.is_empty() {
            self.error(
                codes::E0201_SYNTAX_ERROR,
                type_params[0].span,
                "extern fn tidak mendukung parameter tipe generik",
                None,
            );
            return None;
        }
        Some(ExternFnDecl {
            name,
            name_span,
            params,
            return_type,
            span: kw.span.merge(sig_end),
        })
    }

    fn parse_test_decl(&mut self) -> Option<TestDecl> {
        let kw = self.bump(); // contextual 'test'
        self.skip_newlines();
        let tok = self.current().clone();
        let (name, name_span) = match tok.kind {
            TokenKind::Str(s) => {
                self.bump();
                (s, tok.span)
            }
            _ => {
                self.error(
                    codes::E0201_SYNTAX_ERROR,
                    tok.span,
                    format!(
                        "mengharapkan nama string setelah 'test', ditemukan {}",
                        tok.kind.describe()
                    ),
                    Some("contoh: `test \"matmul valid\" { ... }`"),
                );
                return None;
            }
        };
        let body = self.parse_block()?;
        let span = kw.span.merge(body.span);
        Some(TestDecl {
            name,
            name_span,
            body,
            span,
        })
    }

    fn parse_type_ann(&mut self) -> Option<TypeAnn> {
        self.skip_newlines();
        if self.current().kind == TokenKind::Fn {
            let kw = self.bump();
            self.expect_kind(TokenKind::LParen, "'(' setelah 'fn'", false)?;
            let mut params = Vec::new();
            loop {
                self.skip_newlines();
                if self.current().kind == TokenKind::RParen {
                    break;
                }
                params.push(self.parse_type_ann()?);
                self.skip_newlines();
                if self.current().kind == TokenKind::Comma {
                    self.bump();
                } else {
                    break;
                }
            }
            let close =
                self.expect_kind(TokenKind::RParen, "')' menutup parameter fn(...)", true)?;
            let mut end_span = close.span;
            let ret = if self.current().kind == TokenKind::Arrow {
                self.bump();
                let r = self.parse_type_ann()?;
                end_span = r.span();
                Some(Box::new(r))
            } else {
                None
            };
            return Some(TypeAnn::Fn {
                params,
                ret,
                span: kw.span.merge(end_span),
            });
        }
        let (name, span) = self.expect_ident("anotasi tipe")?;
        match name.as_str() {
            "i64" => Some(TypeAnn::I64(span)),
            "bool" => Some(TypeAnn::Bool(span)),
            "str" => Some(TypeAnn::Str(span)),
            "Bytes" => Some(TypeAnn::Bytes(span)),
            "Request" => Some(TypeAnn::Request(span)),
            "Response" => Some(TypeAnn::Response(span)),
            "ProcResult" => Some(TypeAnn::ProcResult(span)),
            "ChildProc" => Some(TypeAnn::ChildProc(span)),
            "UnixListener" => Some(TypeAnn::UnixListener(span)),
            "UnixStream" => Some(TypeAnn::UnixStream(span)),
            "TcpListener" => Some(TypeAnn::TcpListener(span)),
            "TcpStream" => Some(TypeAnn::TcpStream(span)),
            "UdpSocket" => Some(TypeAnn::UdpSocket(span)),
            "WsListener" => Some(TypeAnn::WsListener(span)),
            "WsConn" => Some(TypeAnn::WsConn(span)),
            "Ptr" => Some(TypeAnn::Ptr(span)),
            "AtomicI64" => Some(TypeAnn::AtomicI64(span)),
            "AtomicBool" => Some(TypeAnn::AtomicBool(span)),
            "AtomicF64" => Some(TypeAnn::AtomicF64(span)),
            "f32" => {
                if self.current().kind == TokenKind::LBracket {
                    self.bump();
                    let mut dims = Vec::new();
                    loop {
                        self.skip_newlines();
                        if self.current().kind == TokenKind::RBracket {
                            let close = self.bump();
                            if dims.is_empty() {
                                self.error(
                                    codes::E0202_EXPECTED_ELEMENT,
                                    span.merge(close.span),
                                    "tipe tensor f32[...] harus memiliki minimal 1 dimensi",
                                    Some("contoh: f32[512] atau f32[Batch, 512]"),
                                );
                                return None;
                            }
                            return Some(TypeAnn::Tensor(dims, span.merge(close.span)));
                        }
                        dims.push(self.parse_dim_ann()?);
                        self.skip_newlines();
                        if self.current().kind == TokenKind::Comma {
                            self.bump();
                            continue;
                        } else if self.current().kind == TokenKind::RBracket {
                            let close = self.bump();
                            return Some(TypeAnn::Tensor(dims, span.merge(close.span)));
                        } else {
                            let tok = self.current().clone();
                            self.error(
                                codes::E0201_SYNTAX_ERROR,
                                tok.span,
                                format!(
                                    "mengharapkan ',' atau ']' pada dimensi tensor, ditemukan {}",
                                    tok.kind.describe()
                                ),
                                None,
                            );
                            return None;
                        }
                    }
                } else {
                    Some(TypeAnn::F32(span))
                }
            }
            "f64" => Some(TypeAnn::F64(span)),
            "list" => {
                self.expect_kind(TokenKind::LBracket, "'[' setelah 'list'", false)?;
                let inner = self.parse_type_ann()?;
                self.skip_newlines();
                let close = self.expect_kind(TokenKind::RBracket, "']' menutup list[...]", true)?;
                Some(TypeAnn::List(Box::new(inner), span.merge(close.span)))
            }
            "map" => {
                self.expect_kind(TokenKind::LBracket, "'[' setelah 'map'", false)?;
                let key_ty = self.parse_type_ann()?;
                self.skip_newlines();
                self.expect_kind(TokenKind::Comma, "',' antara tipe key dan value map", true)?;
                let val_ty = self.parse_type_ann()?;
                self.skip_newlines();
                let close = self.expect_kind(TokenKind::RBracket, "']' menutup map[...]", true)?;
                Some(TypeAnn::Map(
                    Box::new(key_ty),
                    Box::new(val_ty),
                    span.merge(close.span),
                ))
            }
            "Task" => {
                self.expect_kind(TokenKind::LBracket, "'[' setelah 'Task'", false)?;
                let inner = self.parse_type_ann()?;
                self.skip_newlines();
                let close = self.expect_kind(TokenKind::RBracket, "']' menutup Task[...]", true)?;
                Some(TypeAnn::Task(Box::new(inner), span.merge(close.span)))
            }
            "chan" => {
                self.expect_kind(TokenKind::LBracket, "'[' setelah 'chan'", false)?;
                let inner = self.parse_type_ann()?;
                self.skip_newlines();
                let close = self.expect_kind(TokenKind::RBracket, "']' menutup chan[...]", true)?;
                Some(TypeAnn::Chan(Box::new(inner), span.merge(close.span)))
            }
            "Mutex" => {
                self.expect_kind(TokenKind::LBracket, "'[' setelah 'Mutex'", false)?;
                let inner = self.parse_type_ann()?;
                self.skip_newlines();
                let close =
                    self.expect_kind(TokenKind::RBracket, "']' menutup Mutex[...]", true)?;
                Some(TypeAnn::Mutex(Box::new(inner), span.merge(close.span)))
            }
            "RwLock" => {
                self.expect_kind(TokenKind::LBracket, "'[' setelah 'RwLock'", false)?;
                let inner = self.parse_type_ann()?;
                self.skip_newlines();
                let close =
                    self.expect_kind(TokenKind::RBracket, "']' menutup RwLock[...]", true)?;
                Some(TypeAnn::RwLock(Box::new(inner), span.merge(close.span)))
            }
            "Calibrated" => {
                self.expect_kind(TokenKind::LBracket, "'[' setelah 'Calibrated'", false)?;
                let inner = self.parse_type_ann()?;
                self.skip_newlines();
                let close =
                    self.expect_kind(TokenKind::RBracket, "']' menutup Calibrated[...]", true)?;
                Some(TypeAnn::Calibrated(Box::new(inner), span.merge(close.span)))
            }
            "Option" => {
                self.expect_kind(TokenKind::LBracket, "'[' setelah 'Option'", false)?;
                let inner = self.parse_type_ann()?;
                self.skip_newlines();
                let close =
                    self.expect_kind(TokenKind::RBracket, "']' menutup Option[...]", true)?;
                Some(TypeAnn::Option(Box::new(inner), span.merge(close.span)))
            }
            "Result" => {
                self.expect_kind(TokenKind::LBracket, "'[' setelah 'Result'", false)?;
                let ok_ty = self.parse_type_ann()?;
                self.skip_newlines();
                self.expect_kind(TokenKind::Comma, "',' antara tipe Ok dan Err Result", true)?;
                let err_ty = self.parse_type_ann()?;
                self.skip_newlines();
                let close =
                    self.expect_kind(TokenKind::RBracket, "']' menutup Result[...]", true)?;
                Some(TypeAnn::Result(
                    Box::new(ok_ty),
                    Box::new(err_ty),
                    span.merge(close.span),
                ))
            }
            _ => {
                if self.current().kind == TokenKind::LBracket {
                    let (args, close_sp) = self.parse_type_args_list()?;
                    Some(TypeAnn::Generic(name, args, span.merge(close_sp)))
                } else {
                    Some(TypeAnn::Named(name, span))
                }
            }
        }
    }

    fn parse_dim_ann(&mut self) -> Option<DimAnn> {
        self.parse_dim_add()
    }

    fn parse_dim_add(&mut self) -> Option<DimAnn> {
        let mut lhs = self.parse_dim_mul()?;
        loop {
            self.skip_newlines();
            let op = match self.current().kind {
                TokenKind::Plus => DimOp::Add,
                TokenKind::Minus => DimOp::Sub,
                _ => break,
            };
            self.bump();
            let rhs = self.parse_dim_mul()?;
            let span = lhs.span().merge(rhs.span());
            lhs = DimAnn::BinOp {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
                span,
            };
        }
        Some(lhs)
    }

    fn parse_dim_mul(&mut self) -> Option<DimAnn> {
        let mut lhs = self.parse_dim_primary()?;
        loop {
            self.skip_newlines();
            let op = match self.current().kind {
                TokenKind::Star => DimOp::Mul,
                TokenKind::Slash => DimOp::Div,
                _ => break,
            };
            self.bump();
            let rhs = self.parse_dim_primary()?;
            let span = lhs.span().merge(rhs.span());
            lhs = DimAnn::BinOp {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
                span,
            };
        }
        Some(lhs)
    }

    fn parse_dim_primary(&mut self) -> Option<DimAnn> {
        self.skip_newlines();
        let tok = self.current().clone();
        match tok.kind {
            TokenKind::Int(n) => {
                self.bump();
                if n < 0 {
                    self.error(
                        codes::E0202_EXPECTED_ELEMENT,
                        tok.span,
                        "dimensi tensor tidak boleh negatif",
                        None,
                    );
                    return None;
                }
                Some(DimAnn::Lit(n as usize, tok.span))
            }
            TokenKind::Ident(sym) => {
                self.bump();
                Some(DimAnn::Sym(sym, tok.span))
            }
            TokenKind::Question => {
                self.bump();
                let (sym, sym_span) = self.expect_ident("nama dimensi runtime setelah '?'")?;
                Some(DimAnn::Runtime(sym, tok.span.merge(sym_span)))
            }
            TokenKind::LParen => {
                self.bump();
                let inner = self.parse_dim_ann()?;
                self.expect_kind(TokenKind::RParen, "')'", true)?;
                Some(inner)
            }
            _ => {
                self.error(
                    codes::E0202_EXPECTED_ELEMENT,
                    tok.span,
                    format!(
                        "mengharapkan dimensi tensor (angka, simbol, ?Nama, atau ekspresi aritmetika), ditemukan {}",
                        tok.kind.describe()
                    ),
                    Some("contoh: f32[4, 512], f32[Batch, D * 4], atau f32[(H * Dh) / H]"),
                );
                None
            }
        }
    }

    fn parse_block(&mut self) -> Option<Block> {
        let open = self.expect_kind(TokenKind::LBrace, "'{'", true)?;
        let mut stmts = Vec::new();
        loop {
            self.skip_separators();
            if self.current().kind == TokenKind::RBrace {
                let close = self.bump();
                return Some(Block {
                    stmts,
                    span: open.span.merge(close.span),
                });
            }
            if self.at_eof() {
                let sp = self.current().span;
                self.error(
                    codes::E0201_SYNTAX_ERROR,
                    sp,
                    "blok '{' tidak ditutup dengan '}'",
                    None,
                );
                return None;
            }
            if let Some(stmt) = self.parse_stmt() {
                stmts.push(stmt);
            } else {
                self.synchronize_stmt();
            }
        }
    }

    fn parse_stmt(&mut self) -> Option<Stmt> {
        let tok = self.current().clone();
        match tok.kind {
            TokenKind::Let | TokenKind::Var => self.parse_let(),
            TokenKind::If => self.parse_if(),
            TokenKind::For => self.parse_for(),
            TokenKind::While => self.parse_while(),
            TokenKind::Return => self.parse_return(),
            TokenKind::Break => {
                self.bump();
                self.expect_stmt_end()?;
                Some(Stmt::Break(tok.span))
            }
            TokenKind::Continue => {
                self.bump();
                self.expect_stmt_end()?;
                Some(Stmt::Continue(tok.span))
            }
            TokenKind::Try => self.parse_try_catch(),
            TokenKind::Defer => self.parse_defer(),
            _ => self.parse_assign_or_expr_stmt(),
        }
    }

    fn expect_stmt_end(&mut self) -> Option<()> {
        match self.current().kind {
            TokenKind::Newline | TokenKind::Semicolon | TokenKind::RBrace | TokenKind::Eof => {
                Some(())
            }
            _ => {
                let tok = self.current().clone();
                self.error(
                    codes::E0201_SYNTAX_ERROR,
                    tok.span,
                    format!(
                        "token tak terduga {} setelah statement",
                        tok.kind.describe()
                    ),
                    Some("pisahkan statement di baris baru"),
                );
                None
            }
        }
    }

    fn parse_let(&mut self) -> Option<Stmt> {
        let kw = self.bump();
        let mutable = kw.kind == TokenKind::Var;
        let (name, name_span) = self.expect_ident("nama variabel")?;
        let ty = if self.current().kind == TokenKind::Colon {
            self.bump();
            Some(self.parse_type_ann()?)
        } else {
            None
        };
        self.expect_kind(TokenKind::Eq, "'='", true)?;
        self.skip_newlines();
        let value = self.parse_expr(true)?;
        let span = kw.span.merge(value.span);
        self.expect_stmt_end()?;
        Some(Stmt::Let {
            name,
            name_span,
            mutable,
            ty,
            value,
            span,
        })
    }

    fn parse_if(&mut self) -> Option<Stmt> {
        let kw = self.bump(); // 'if'
        self.skip_newlines();
        let cond = self.parse_expr(false)?;
        let then_block = self.parse_block()?;
        let mut end_span = then_block.span;

        let else_branch = if self.peek_skip_nl().kind == TokenKind::Else {
            self.skip_newlines();
            self.bump(); // 'else'
            self.skip_newlines();
            if self.current().kind == TokenKind::If {
                let nested = self.parse_if()?;
                if let Stmt::If { span, .. } = &nested {
                    end_span = *span;
                }
                Some(ElseBranch::If(Box::new(nested)))
            } else {
                let blk = self.parse_block()?;
                end_span = blk.span;
                Some(ElseBranch::Block(blk))
            }
        } else {
            None
        };

        Some(Stmt::If {
            cond,
            then_block,
            else_branch,
            span: kw.span.merge(end_span),
        })
    }

    fn parse_for(&mut self) -> Option<Stmt> {
        let kw = self.bump(); // 'for'
        let (var, var_span) = self.expect_ident("nama variabel loop")?;
        self.expect_kind(TokenKind::In, "'in'", true)?;
        self.skip_newlines();
        let first = self.parse_expr(false)?;
        if self.current().kind == TokenKind::DotDot {
            self.bump();
            self.skip_newlines();
            let end = self.parse_expr(false)?;
            let body = self.parse_block()?;
            let span = kw.span.merge(body.span);
            Some(Stmt::ForRange {
                var,
                var_span,
                start: first,
                end,
                body,
                span,
            })
        } else {
            let body = self.parse_block()?;
            let span = kw.span.merge(body.span);
            Some(Stmt::ForIn {
                var,
                var_span,
                iter: first,
                body,
                span,
            })
        }
    }

    fn parse_while(&mut self) -> Option<Stmt> {
        let kw = self.bump(); // 'while'
        self.skip_newlines();
        let cond = self.parse_expr(false)?;
        let body = self.parse_block()?;
        let span = kw.span.merge(body.span);
        Some(Stmt::While { cond, body, span })
    }

    fn parse_return(&mut self) -> Option<Stmt> {
        let kw = self.bump();
        if matches!(
            self.current().kind,
            TokenKind::Newline | TokenKind::Semicolon | TokenKind::RBrace | TokenKind::Eof
        ) {
            Some(Stmt::Return(None, kw.span))
        } else {
            let val = self.parse_expr(true)?;
            let span = kw.span.merge(val.span);
            self.expect_stmt_end()?;
            Some(Stmt::Return(Some(val), span))
        }
    }

    fn parse_try_catch(&mut self) -> Option<Stmt> {
        let kw = self.bump(); // 'try'
        let try_block = self.parse_block()?;
        self.expect_kind(TokenKind::Catch, "'catch'", true)?;
        let (catch_var, catch_var_span) = self.expect_ident("nama variabel error")?;
        let catch_block = self.parse_block()?;
        let span = kw.span.merge(catch_block.span);
        Some(Stmt::TryCatch {
            try_block,
            catch_var,
            catch_var_span,
            catch_block,
            span,
        })
    }

    fn parse_defer(&mut self) -> Option<Stmt> {
        let kw_span = self.current().span; // 'defer'
        self.bump();
        if self.current().kind == TokenKind::LBrace {
            let body = self.parse_block()?;
            let span = kw_span.merge(body.span);
            Some(Stmt::Defer {
                body,
                is_block: true,
                span,
            })
        } else {
            let expr = self.parse_expr(true)?;
            let expr_span = expr.span;
            self.expect_stmt_end()?;
            let span = kw_span.merge(expr_span);
            Some(Stmt::Defer {
                body: Block {
                    stmts: vec![Stmt::ExprStmt(expr, expr_span)],
                    span: expr_span,
                },
                is_block: false,
                span,
            })
        }
    }

    fn parse_assign_or_expr_stmt(&mut self) -> Option<Stmt> {
        let expr = self.parse_expr(true)?;
        if self.current().kind == TokenKind::Eq {
            self.bump();
            self.skip_newlines();
            let value = self.parse_expr(true)?;
            let span = expr.span.merge(value.span);
            let target = match expr.kind {
                ExprKind::Ident(name) => AssignTarget::Var {
                    name,
                    span: expr.span,
                },
                ExprKind::Index { object, index } => AssignTarget::Index {
                    object: *object,
                    index: *index,
                    span: expr.span,
                },
                ExprKind::Field {
                    object,
                    field,
                    field_span,
                } => AssignTarget::Field {
                    object: *object,
                    field,
                    field_span,
                    span: expr.span,
                },
                _ => {
                    self.error(
                        codes::E0203_INVALID_ASSIGN_TARGET,
                        expr.span,
                        "sisi kiri '=' bukan target assignment yang valid",
                        Some("hanya variabel, elemen list (`xs[i]`), atau field schema (`s.field`) yang bisa di-assign"),
                    );
                    return None;
                }
            };
            self.expect_stmt_end()?;
            Some(Stmt::Assign {
                target,
                value,
                span,
            })
        } else {
            let span = expr.span;
            self.expect_stmt_end()?;
            Some(Stmt::ExprStmt(expr, span))
        }
    }

    fn parse_expr(&mut self, allow_struct_lit: bool) -> Option<Expr> {
        self.parse_expr_bp(0, allow_struct_lit)
    }

    fn infix_bp(kind: &TokenKind) -> Option<(u8, u8, BinaryOp)> {
        let info = match kind {
            TokenKind::OrOr => (1, 2, BinaryOp::Or),
            TokenKind::AndAnd => (3, 4, BinaryOp::And),
            TokenKind::EqEq => (5, 6, BinaryOp::Eq),
            TokenKind::BangEq => (5, 6, BinaryOp::NotEq),
            TokenKind::Lt => (7, 8, BinaryOp::Lt),
            TokenKind::LtEq => (7, 8, BinaryOp::LtEq),
            TokenKind::Gt => (7, 8, BinaryOp::Gt),
            TokenKind::GtEq => (7, 8, BinaryOp::GtEq),
            TokenKind::Pipe => (9, 10, BinaryOp::BitOr),
            TokenKind::Caret => (11, 12, BinaryOp::BitXor),
            TokenKind::Amp => (13, 14, BinaryOp::BitAnd),
            TokenKind::Shl => (15, 16, BinaryOp::Shl),
            TokenKind::Shr => (15, 16, BinaryOp::Shr),
            TokenKind::Plus => (17, 18, BinaryOp::Add),
            TokenKind::Minus => (17, 18, BinaryOp::Sub),
            TokenKind::Star => (19, 20, BinaryOp::Mul),
            TokenKind::Slash => (19, 20, BinaryOp::Div),
            TokenKind::Percent => (19, 20, BinaryOp::Mod),
            TokenKind::At => (19, 20, BinaryOp::MatMul),
            _ => return None,
        };
        Some(info)
    }

    fn parse_expr_bp(&mut self, min_bp: u8, allow_struct_lit: bool) -> Option<Expr> {
        let mut lhs = self.parse_prefix(allow_struct_lit)?;

        loop {
            // Postfix operators: call, index, field access
            // Never cross a newline for '(' or '[' so next-line expressions stay separate.
            match self.current().kind {
                TokenKind::LParen => {
                    lhs = self.parse_call_postfix(lhs)?;
                    continue;
                }
                TokenKind::LBracket => {
                    lhs = self.parse_index_postfix(lhs)?;
                    continue;
                }
                TokenKind::Dot => {
                    lhs = self.parse_field_postfix(lhs)?;
                    continue;
                }
                TokenKind::Question => {
                    let q_tok = self.bump();
                    let span = lhs.span.merge(q_tok.span);
                    lhs = Expr::new(ExprKind::TryOp(Box::new(lhs)), span);
                    continue;
                }
                _ => {}
            }

            // Allow newline before binary operator ONLY if already inside parens? No, allow
            // trailing binary op across newline (handled after consuming op).
            if let Some((l_bp, r_bp, op)) = Self::infix_bp(&self.current().kind) {
                if l_bp < min_bp {
                    break;
                }
                self.bump();
                self.skip_newlines();
                let rhs = self.parse_expr_bp(r_bp, allow_struct_lit)?;
                let span = lhs.span.merge(rhs.span);
                lhs = Expr::new(
                    ExprKind::Binary {
                        op,
                        left: Box::new(lhs),
                        right: Box::new(rhs),
                    },
                    span,
                );
            } else {
                break;
            }
        }

        Some(lhs)
    }

    fn parse_prefix(&mut self, allow_struct_lit: bool) -> Option<Expr> {
        let tok = self.current().clone();
        match tok.kind {
            TokenKind::Int(v) => {
                self.bump();
                Some(Expr::new(ExprKind::IntLit(v), tok.span))
            }
            TokenKind::Float(v) => {
                self.bump();
                Some(Expr::new(ExprKind::FloatLit(v), tok.span))
            }
            TokenKind::True => {
                self.bump();
                Some(Expr::new(ExprKind::BoolLit(true), tok.span))
            }
            TokenKind::False => {
                self.bump();
                Some(Expr::new(ExprKind::BoolLit(false), tok.span))
            }
            TokenKind::Str(s) => {
                self.bump();
                Some(Expr::new(ExprKind::StrLit(s), tok.span))
            }
            TokenKind::Minus => {
                self.bump();
                let rhs = self.parse_expr_bp(21, allow_struct_lit)?;
                let span = tok.span.merge(rhs.span);
                Some(Expr::new(
                    ExprKind::Unary {
                        op: UnaryOp::Neg,
                        expr: Box::new(rhs),
                    },
                    span,
                ))
            }
            TokenKind::Pipe => {
                let start = self.bump().span;
                let mut params = Vec::new();
                loop {
                    self.skip_newlines();
                    if self.current().kind == TokenKind::Pipe {
                        self.bump();
                        break;
                    }
                    let (pname, pspan) = self.expect_ident("nama parameter closure")?;
                    let pty = if self.current().kind == TokenKind::Colon {
                        self.bump();
                        Some(self.parse_type_ann()?)
                    } else {
                        None
                    };
                    params.push(LambdaParam {
                        name: pname,
                        name_span: pspan,
                        ty: pty,
                    });
                    self.skip_newlines();
                    if self.current().kind == TokenKind::Comma {
                        self.bump();
                    } else if self.current().kind == TokenKind::Pipe {
                        self.bump();
                        break;
                    } else {
                        let tok = self.current().clone();
                        self.error(
                            codes::E0201_SYNTAX_ERROR,
                            tok.span,
                            format!(
                                "mengharapkan ',' atau '|' pada parameter closure, ditemukan {}",
                                tok.kind.describe()
                            ),
                            None,
                        );
                        return None;
                    }
                }
                let ret_ty = if self.current().kind == TokenKind::Arrow {
                    self.bump();
                    Some(self.parse_type_ann()?)
                } else {
                    None
                };
                if self.current().kind == TokenKind::LBrace {
                    let block = self.parse_block()?;
                    let span = start.merge(block.span);
                    Some(Expr::new(
                        ExprKind::Lambda {
                            params,
                            ret_ty,
                            body: LambdaBody::Block(block),
                        },
                        span,
                    ))
                } else {
                    let body = self.parse_expr_bp(1, allow_struct_lit)?;
                    let span = start.merge(body.span);
                    Some(Expr::new(
                        ExprKind::Lambda {
                            params,
                            ret_ty,
                            body: LambdaBody::Expr(Box::new(body)),
                        },
                        span,
                    ))
                }
            }
            TokenKind::OrOr => {
                let start = self.bump().span;
                let ret_ty = if self.current().kind == TokenKind::Arrow {
                    self.bump();
                    Some(self.parse_type_ann()?)
                } else {
                    None
                };
                if self.current().kind == TokenKind::LBrace {
                    let block = self.parse_block()?;
                    let span = start.merge(block.span);
                    Some(Expr::new(
                        ExprKind::Lambda {
                            params: Vec::new(),
                            ret_ty,
                            body: LambdaBody::Block(block),
                        },
                        span,
                    ))
                } else {
                    let body = self.parse_expr_bp(1, allow_struct_lit)?;
                    let span = start.merge(body.span);
                    Some(Expr::new(
                        ExprKind::Lambda {
                            params: Vec::new(),
                            ret_ty,
                            body: LambdaBody::Expr(Box::new(body)),
                        },
                        span,
                    ))
                }
            }
            TokenKind::Bang => {
                self.bump();
                let rhs = self.parse_expr_bp(21, allow_struct_lit)?;
                let span = tok.span.merge(rhs.span);
                Some(Expr::new(
                    ExprKind::Unary {
                        op: UnaryOp::Not,
                        expr: Box::new(rhs),
                    },
                    span,
                ))
            }
            TokenKind::Tilde => {
                self.bump();
                let rhs = self.parse_expr_bp(21, allow_struct_lit)?;
                let span = tok.span.merge(rhs.span);
                Some(Expr::new(
                    ExprKind::Unary {
                        op: UnaryOp::BitNot,
                        expr: Box::new(rhs),
                    },
                    span,
                ))
            }
            TokenKind::Spawn => {
                self.bump();
                self.skip_newlines();
                let inner = self.parse_expr_bp(20, allow_struct_lit)?;
                let span = tok.span.merge(inner.span);
                Some(Expr::new(ExprKind::Spawn(Box::new(inner)), span))
            }
            TokenKind::Match => self.parse_match_expr(),
            TokenKind::LParen => {
                self.bump();
                self.skip_newlines();
                let inner = self.parse_expr(true)?;
                self.skip_newlines();
                let close = self.expect_kind(TokenKind::RParen, "')'", true)?;
                Some(Expr::new(inner.kind, tok.span.merge(close.span)))
            }
            TokenKind::LBracket => self.parse_list_lit(),
            TokenKind::LBrace if allow_struct_lit => self.parse_map_lit(),
            TokenKind::Ident(name) => {
                if name == "select" && self.peek_raw(1).kind == TokenKind::LBrace {
                    return self.parse_select_expr();
                }

                // Compound type arguments other than list/map are unambiguous here.
                if matches!(name.as_str(), "f32" | "Task" | "chan" | "Option" | "Result")
                    && self.peek_raw(1).kind == TokenKind::LBracket
                {
                    let ty = self.parse_type_ann()?;
                    let span = ty.span();
                    return Some(Expr::new(ExprKind::TypeArg(ty), span));
                }

                self.bump();
                let mut type_args = Vec::new();
                if self.current().kind == TokenKind::LBracket {
                    let saved_pos = self.pos;
                    let saved_errs = self.errors.len();
                    if let Some((targs, _)) = self.parse_type_args_list() {
                        if self.errors.len() == saved_errs
                            && (self.current().kind == TokenKind::LParen
                                || self.current().kind == TokenKind::ColonColon
                                || (allow_struct_lit && self.current().kind == TokenKind::LBrace))
                        {
                            if self.current().kind == TokenKind::LParen {
                                return self.parse_call_postfix_with_type_args(
                                    Expr::new(ExprKind::Ident(name), tok.span),
                                    targs,
                                );
                            }
                            type_args = targs;
                        } else {
                            self.pos = saved_pos;
                            self.errors.truncate(saved_errs);
                        }
                    } else {
                        self.pos = saved_pos;
                        self.errors.truncate(saved_errs);
                    }
                }
                if self.current().kind == TokenKind::ColonColon {
                    self.bump(); // '::'
                    let (variant, variant_span) = self.expect_ident("nama varian enum")?;
                    let mut args = Vec::new();
                    let mut end_span = variant_span;
                    let mut has_parens = false;
                    if self.current().kind == TokenKind::LParen {
                        has_parens = true;
                        self.bump(); // '('
                        loop {
                            self.skip_newlines();
                            if self.current().kind == TokenKind::RParen {
                                end_span = self.bump().span;
                                break;
                            }
                            args.push(self.parse_expr(true)?);
                            self.skip_newlines();
                            if self.current().kind == TokenKind::Comma {
                                self.bump();
                                continue;
                            } else if self.current().kind == TokenKind::RParen {
                                end_span = self.bump().span;
                                break;
                            } else {
                                let t = self.current().clone();
                                self.error(
                                    codes::E0201_SYNTAX_ERROR,
                                    t.span,
                                    format!(
                                        "mengharapkan ',' atau ')' pada konstruktor varian '{}::{}', ditemukan {}",
                                        name,
                                        variant,
                                        t.kind.describe()
                                    ),
                                    None,
                                );
                                return None;
                            }
                        }
                    }
                    Some(Expr::new(
                        ExprKind::EnumCtor {
                            enum_name: name,
                            enum_span: tok.span,
                            type_args,
                            variant,
                            variant_span,
                            args,
                            has_parens,
                        },
                        tok.span.merge(end_span),
                    ))
                } else if allow_struct_lit && self.current().kind == TokenKind::LBrace {
                    self.parse_struct_lit(name, tok.span, type_args)
                } else {
                    Some(Expr::new(ExprKind::Ident(name), tok.span))
                }
            }
            _ => {
                self.error(
                    codes::E0202_EXPECTED_ELEMENT,
                    tok.span,
                    format!("mengharapkan ekspresi, ditemukan {}", tok.kind.describe()),
                    None,
                );
                None
            }
        }
    }

    fn parse_list_lit(&mut self) -> Option<Expr> {
        let open = self.bump(); // '['
        let mut items = Vec::new();
        loop {
            self.skip_newlines();
            if self.current().kind == TokenKind::RBracket {
                let close = self.bump();
                return Some(Expr::new(
                    ExprKind::ListLit(items),
                    open.span.merge(close.span),
                ));
            }
            items.push(self.parse_expr(true)?);
            self.skip_newlines();
            if self.current().kind == TokenKind::Comma {
                self.bump();
                continue;
            } else if self.current().kind == TokenKind::RBracket {
                let close = self.bump();
                return Some(Expr::new(
                    ExprKind::ListLit(items),
                    open.span.merge(close.span),
                ));
            } else {
                let tok = self.current().clone();
                self.error(
                    codes::E0201_SYNTAX_ERROR,
                    tok.span,
                    format!(
                        "mengharapkan ',' atau ']' pada list literal, ditemukan {}",
                        tok.kind.describe()
                    ),
                    None,
                );
                return None;
            }
        }
    }

    fn parse_map_lit(&mut self) -> Option<Expr> {
        let open = self.bump(); // '{'
        let mut entries = Vec::new();
        loop {
            self.skip_newlines();
            if self.current().kind == TokenKind::RBrace {
                let close = self.bump();
                return Some(Expr::new(
                    ExprKind::MapLit(entries),
                    open.span.merge(close.span),
                ));
            }
            let key = self.parse_expr(true)?;
            self.skip_newlines();
            self.expect_kind(TokenKind::Colon, "':' antara key dan value map", true)?;
            self.skip_newlines();
            let val = self.parse_expr(true)?;
            entries.push((key, val));
            self.skip_newlines();
            if self.current().kind == TokenKind::Comma {
                self.bump();
                continue;
            } else if self.current().kind == TokenKind::RBrace {
                let close = self.bump();
                return Some(Expr::new(
                    ExprKind::MapLit(entries),
                    open.span.merge(close.span),
                ));
            } else {
                let tok = self.current().clone();
                self.error(
                    codes::E0201_SYNTAX_ERROR,
                    tok.span,
                    format!(
                        "mengharapkan ',' atau '}}' pada map literal, ditemukan {}",
                        tok.kind.describe()
                    ),
                    None,
                );
                return None;
            }
        }
    }

    fn parse_struct_lit(
        &mut self,
        name: String,
        name_span: Span,
        type_args: Vec<TypeAnn>,
    ) -> Option<Expr> {
        self.bump(); // '{'
        let mut fields = Vec::new();
        loop {
            self.skip_newlines();
            if self.current().kind == TokenKind::RBrace {
                let close = self.bump();
                return Some(Expr::new(
                    ExprKind::StructLit {
                        name,
                        name_span,
                        type_args,
                        fields,
                    },
                    name_span.merge(close.span),
                ));
            }
            let (fname, fspan) = self.expect_ident("nama field")?;
            self.expect_kind(TokenKind::Colon, "':'", true)?;
            self.skip_newlines();
            let fval = self.parse_expr(true)?;
            fields.push((fname, fspan, fval));
            self.skip_newlines();
            if self.current().kind == TokenKind::Comma {
                self.bump();
                continue;
            } else if self.current().kind == TokenKind::RBrace {
                let close = self.bump();
                return Some(Expr::new(
                    ExprKind::StructLit {
                        name,
                        name_span,
                        type_args,
                        fields,
                    },
                    name_span.merge(close.span),
                ));
            } else {
                let tok = self.current().clone();
                self.error(
                    codes::E0201_SYNTAX_ERROR,
                    tok.span,
                    format!(
                        "mengharapkan ',' atau '}}' pada struct literal, ditemukan {}",
                        tok.kind.describe()
                    ),
                    None,
                );
                return None;
            }
        }
    }

    fn parse_call_postfix(&mut self, callee: Expr) -> Option<Expr> {
        self.parse_call_postfix_with_type_args(callee, Vec::new())
    }

    fn parse_call_postfix_with_type_args(
        &mut self,
        callee: Expr,
        type_args: Vec<TypeAnn>,
    ) -> Option<Expr> {
        self.bump(); // '('
        let mut args = Vec::new();
        loop {
            self.skip_newlines();
            if self.current().kind == TokenKind::RParen {
                let close = self.bump();
                let span = callee.span.merge(close.span);
                return Some(Expr::new(
                    ExprKind::Call {
                        callee: Box::new(callee),
                        type_args,
                        args,
                    },
                    span,
                ));
            }
            let is_type_position = match &callee.kind {
                ExprKind::Field { object, field, .. } => match &object.kind {
                    ExprKind::Ident(namespace) => match (namespace.as_str(), field.as_str()) {
                        ("json" | "toml" | "yaml", "parse")
                        | ("json", "try_parse")
                        | ("http", "get_json")
                        | ("py", "eval") => args.len() == 1,
                        ("chan", "new") => args.is_empty(),
                        ("py", "call") => args.len() >= 2,
                        _ => false,
                    },
                    _ => false,
                },
                _ => false,
            };
            let compound_type = is_type_position
                && matches!(&self.current().kind, TokenKind::Ident(name) if name == "list" || name == "map")
                && self.peek_raw(1).kind == TokenKind::LBracket;
            let parenthesized_type = is_type_position
                && self.current().kind == TokenKind::LParen
                && matches!(&self.peek_raw(1).kind, TokenKind::Ident(name) if name == "list" || name == "map")
                && self.peek_raw(2).kind == TokenKind::LBracket;
            if compound_type || parenthesized_type {
                let saved_pos = self.pos;
                let saved_errors = self.errors.len();
                let parsed = if parenthesized_type {
                    self.bump();
                    self.skip_newlines();
                    let ty = self.parse_type_ann();
                    self.skip_newlines();
                    if self.current().kind == TokenKind::RParen {
                        self.bump();
                        ty
                    } else {
                        None
                    }
                } else {
                    self.parse_type_ann()
                };
                let delimiter_ok = {
                    let probe = self.pos;
                    self.skip_newlines();
                    let ok = match self.current().kind {
                        TokenKind::RParen => true,
                        TokenKind::Comma => {
                            self.bump();
                            self.skip_newlines();
                            self.current().kind == TokenKind::RParen
                        }
                        _ => false,
                    };
                    self.pos = probe;
                    ok
                };
                if let Some(ty) =
                    parsed.filter(|_| self.errors.len() == saved_errors && delimiter_ok)
                {
                    let span = ty.span();
                    args.push(Expr::new(ExprKind::TypeArg(ty), span));
                } else {
                    self.pos = saved_pos;
                    self.errors.truncate(saved_errors);
                    args.push(self.parse_expr(true)?);
                }
            } else {
            args.push(self.parse_expr(true)?);
            }
            self.skip_newlines();
            if self.current().kind == TokenKind::Comma {
                self.bump();
                continue;
            } else if self.current().kind == TokenKind::RParen {
                let close = self.bump();
                let span = callee.span.merge(close.span);
                return Some(Expr::new(
                    ExprKind::Call {
                        callee: Box::new(callee),
                        type_args,
                        args,
                    },
                    span,
                ));
            } else {
                let tok = self.current().clone();
                self.error(
                    codes::E0201_SYNTAX_ERROR,
                    tok.span,
                    format!(
                        "mengharapkan ',' atau ')' pada argumen fungsi, ditemukan {}",
                        tok.kind.describe()
                    ),
                    None,
                );
                return None;
            }
        }
    }

    fn parse_index_postfix(&mut self, object: Expr) -> Option<Expr> {
        self.bump(); // '['
        self.skip_newlines();
        let index = self.parse_expr(true)?;
        self.skip_newlines();
        let close = self.expect_kind(TokenKind::RBracket, "']'", true)?;
        let span = object.span.merge(close.span);
        Some(Expr::new(
            ExprKind::Index {
                object: Box::new(object),
                index: Box::new(index),
            },
            span,
        ))
    }

    fn parse_field_postfix(&mut self, object: Expr) -> Option<Expr> {
        self.bump(); // '.'
        let (field, field_span) = match &self.current().kind {
            TokenKind::Spawn => {
                let tok = self.bump();
                ("spawn".to_string(), tok.span)
            }
            TokenKind::Match => {
                let tok = self.bump();
                ("match".to_string(), tok.span)
            }
            _ => self.expect_ident("nama field atau method")?,
        };
        let span = object.span.merge(field_span);
        Some(Expr::new(
            ExprKind::Field {
                object: Box::new(object),
                field,
                field_span,
            },
            span,
        ))
    }

    fn looks_like_map_lit(&self) -> bool {
        if self.current().kind != TokenKind::LBrace {
            return false;
        }
        let mut idx = self.pos + 1;
        while let Some(tok) = self.tokens.get(idx) {
            if tok.kind == TokenKind::Newline {
                idx += 1;
            } else {
                break;
            }
        }
        let Some(first) = self.tokens.get(idx) else {
            return false;
        };
        if !matches!(
            first.kind,
            TokenKind::Str(_)
                | TokenKind::Int(_)
                | TokenKind::Float(_)
                | TokenKind::True
                | TokenKind::False
                | TokenKind::Ident(_)
        ) {
            return false;
        }
        idx += 1;
        while let Some(tok) = self.tokens.get(idx) {
            if tok.kind == TokenKind::Newline {
                idx += 1;
            } else {
                return tok.kind == TokenKind::Colon;
            }
        }
        false
    }

    fn parse_match_expr(&mut self) -> Option<Expr> {
        let kw = self.bump(); // 'match'
        self.skip_newlines();
        let scrutinee = self.parse_expr(false)?;
        self.expect_kind(TokenKind::LBrace, "'{'", true)?;
        let mut arms = Vec::new();
        loop {
            while matches!(
                self.current().kind,
                TokenKind::Newline | TokenKind::Comma | TokenKind::Semicolon
            ) {
                self.bump();
            }
            if self.current().kind == TokenKind::RBrace {
                let close = self.bump();
                return Some(Expr::new(
                    ExprKind::Match {
                        scrutinee: Box::new(scrutinee),
                        arms,
                    },
                    kw.span.merge(close.span),
                ));
            }
            if self.at_eof() {
                let sp = self.current().span;
                self.error(
                    codes::E0201_SYNTAX_ERROR,
                    sp,
                    "blok 'match' tidak ditutup dengan '}'",
                    None,
                );
                return None;
            }
            let (pattern, pat_span) = self.parse_match_pattern()?;
            self.expect_kind(TokenKind::FatArrow, "'=>'", true)?;
            self.skip_newlines();
            let (body, end_span) =
                if self.current().kind == TokenKind::LBrace && !self.looks_like_map_lit() {
                let blk = self.parse_block()?;
                let sp = blk.span;
                (MatchArmBody::Block(blk), sp)
            } else {
                let e = self.parse_expr(true)?;
                let sp = e.span;
                (MatchArmBody::Expr(Box::new(e)), sp)
            };
            arms.push(MatchArm {
                pattern,
                body,
                span: pat_span.merge(end_span),
            });
            if !matches!(
                self.current().kind,
                TokenKind::Newline | TokenKind::Comma | TokenKind::Semicolon | TokenKind::RBrace
            ) {
                let tok = self.current().clone();
                self.error(
                    codes::E0201_SYNTAX_ERROR,
                    tok.span,
                    format!(
                        "mengharapkan baris baru, ',', atau '}}' setelah cabang match, ditemukan {}",
                        tok.kind.describe()
                    ),
                    None,
                );
                return None;
            }
        }
    }

    fn parse_select_expr(&mut self) -> Option<Expr> {
        let kw = self.bump(); // contextual 'select'
        self.expect_kind(TokenKind::LBrace, "'{' setelah 'select'", true)?;
        let mut arms = Vec::new();
        loop {
            while matches!(
                self.current().kind,
                TokenKind::Newline | TokenKind::Comma | TokenKind::Semicolon
            ) {
                self.bump();
            }
            if self.current().kind == TokenKind::RBrace {
                let close = self.bump();
                return Some(Expr::new(
                    ExprKind::Select { arms },
                    kw.span.merge(close.span),
                ));
            }
            if self.at_eof() {
                let sp = self.current().span;
                self.error(
                    codes::E0201_SYNTAX_ERROR,
                    sp,
                    "blok 'select' tidak ditutup dengan '}'",
                    None,
                );
                return None;
            }

            let (arm_start, pre_binding) = if self.current().kind == TokenKind::Let {
                let let_tok = self.bump();
                let (var_name, var_span) =
                    self.expect_ident("nama variabel setelah 'let' pada select")?;
                self.expect_kind(TokenKind::Eq, "'=' setelah nama variabel di select", true)?;
                self.skip_newlines();
                let binding = if var_name == "_" {
                    None
                } else {
                    Some((var_name, var_span))
                };
                (Some(let_tok.span), Some(binding))
            } else {
                (None, None)
            };

            let src_expr = self.parse_expr(false)?;
            let src_span = src_expr.span;
            let source = match src_expr.kind {
                ExprKind::Ident(ref name) if name == "default" => SelectSource::Default(src_span),
                ExprKind::Call {
                    callee, mut args, ..
                } if matches!(&callee.kind, ExprKind::Ident(name) if name == "timeout") => {
                    if args.len() != 1 {
                        self.error(
                            codes::E0201_SYNTAX_ERROR,
                            src_span,
                            "cabang 'timeout(...)' di dalam select memerlukan tepat 1 argumen durasi ms",
                            None,
                        );
                        return None;
                    }
                    SelectSource::Timeout(Box::new(args.remove(0)))
                }
                ExprKind::Call { callee, args, .. }
                    if matches!(
                        &callee.kind,
                        ExprKind::Field { field, .. }
                            if matches!(
                                field.as_str(),
                                "recv" | "read_line" | "read_stderr_line" | "accept"
                            )
                    ) =>
                {
                    let ExprKind::Field { object, field, .. } = callee.kind else {
                        unreachable!();
                    };
                    match field.as_str() {
                        "recv" => {
                            if !args.is_empty() {
                                self.error(
                                    codes::E0201_SYNTAX_ERROR,
                                    src_span,
                                    "'.recv()' di dalam select tidak menerima argumen; gunakan cabang 'timeout(ms) => ...'",
                                    None,
                                );
                                return None;
                            }
                            SelectSource::ChanRecv(object)
                        }
                        "read_line" => {
                            if !args.is_empty() {
                                self.error(
                                    codes::E0201_SYNTAX_ERROR,
                                    src_span,
                                    "'.read_line()' di dalam select tidak menerima argumen",
                                    None,
                                );
                                return None;
                            }
                            SelectSource::ReadLine(object)
                        }
                        "read_stderr_line" => {
                            if !args.is_empty() {
                                self.error(
                                    codes::E0201_SYNTAX_ERROR,
                                    src_span,
                                    "'.read_stderr_line()' di dalam select tidak menerima argumen",
                                    None,
                                );
                                return None;
                            }
                            SelectSource::ChildStderr(object)
                        }
                        "accept" => {
                            if !args.is_empty() {
                                self.error(
                                    codes::E0201_SYNTAX_ERROR,
                                    src_span,
                                    "'.accept()' di dalam select tidak menerima argumen",
                                    None,
                                );
                                return None;
                            }
                            SelectSource::UnixAccept(object)
                        }
                        _ => unreachable!(),
                    }
                }
                _ => {
                    self.error(
                        codes::E0201_SYNTAX_ERROR,
                        src_span,
                        "sumber cabang 'select' tidak valid; gunakan <chan>.recv(), <proc|stream>.read_line(), <proc>.read_stderr_line(), <listener>.accept(), timeout(ms), atau default",
                        None,
                    );
                    return None;
                }
            };

            if pre_binding.is_some()
                && !matches!(
                    source,
                    SelectSource::ChanRecv(_)
                        | SelectSource::ReadLine(_)
                        | SelectSource::ChildStderr(_)
                        | SelectSource::UnixAccept(_)
                )
            {
                self.error(
                    codes::E0201_SYNTAX_ERROR,
                    arm_start.unwrap_or(src_span),
                    "ikatan 'let <var> = ...' pada select hanya berlaku untuk .recv(), .read_line(), .read_stderr_line(), atau .accept()",
                    None,
                );
                return None;
            }

            self.expect_kind(TokenKind::FatArrow, "'=>'", true)?;
            self.skip_newlines();

            let allows_value_binding = matches!(
                source,
                SelectSource::ChanRecv(_)
                    | SelectSource::ReadLine(_)
                    | SelectSource::ChildStderr(_)
                    | SelectSource::UnixAccept(_)
            );
            let binding = if let Some(pb) = pre_binding {
                pb
            } else {
                match &self.current().kind {
                    TokenKind::Ident(var) if var == "_" => {
                        self.bump();
                        self.skip_newlines();
                        None
                    }
                    TokenKind::Ident(_)
                        if allows_value_binding && self.peek_raw(1).kind == TokenKind::LBrace =>
                    {
                        let tok = self.bump();
                        if let TokenKind::Ident(ref var) = tok.kind {
                            Some((var.clone(), tok.span))
                        } else {
                            None
                        }
                    }
                    _ => None,
                }
            };

            let (body, end_span) =
                if self.current().kind == TokenKind::LBrace && !self.looks_like_map_lit() {
                let blk = self.parse_block()?;
                let sp = blk.span;
                (MatchArmBody::Block(blk), sp)
            } else {
                let e = self.parse_expr(true)?;
                let sp = e.span;
                (MatchArmBody::Expr(Box::new(e)), sp)
            };

            arms.push(SelectArm {
                source,
                binding,
                body,
                span: arm_start.unwrap_or(src_span).merge(end_span),
            });

            if !matches!(
                self.current().kind,
                TokenKind::Newline | TokenKind::Comma | TokenKind::Semicolon | TokenKind::RBrace
            ) {
                let tok = self.current().clone();
                self.error(
                    codes::E0201_SYNTAX_ERROR,
                    tok.span,
                    format!(
                        "mengharapkan baris baru, ',', atau '}}' setelah cabang select, ditemukan {}",
                        tok.kind.describe()
                    ),
                    None,
                );
                return None;
            }
        }
    }

    fn parse_match_pattern(&mut self) -> Option<(MatchPattern, Span)> {
        self.skip_newlines();
        let tok = self.current().clone();
        match tok.kind {
            TokenKind::Int(v) => {
                self.bump();
                Some((MatchPattern::IntLit(v, tok.span), tok.span))
            }
            TokenKind::Minus => {
                self.bump();
                let next = self.current().clone();
                match next.kind {
                    TokenKind::Int(v) => {
                        self.bump();
                        let sp = tok.span.merge(next.span);
                        Some((MatchPattern::IntLit(-v, sp), sp))
                    }
                    _ => {
                        self.error(
                            codes::E0202_EXPECTED_ELEMENT,
                            next.span,
                            format!(
                                "mengharapkan integer setelah '-' pada pola match, ditemukan {}",
                                next.kind.describe()
                            ),
                            None,
                        );
                        None
                    }
                }
            }
            TokenKind::True => {
                self.bump();
                Some((MatchPattern::BoolLit(true, tok.span), tok.span))
            }
            TokenKind::False => {
                self.bump();
                Some((MatchPattern::BoolLit(false, tok.span), tok.span))
            }
            TokenKind::Str(s) => {
                self.bump();
                Some((MatchPattern::StrLit(s, tok.span), tok.span))
            }
            TokenKind::Ident(first) => {
                self.bump();
                if first == "_"
                    && self.current().kind != TokenKind::ColonColon
                    && self.current().kind != TokenKind::LParen
                {
                    return Some((MatchPattern::Wildcard(tok.span), tok.span));
                }
                let (enum_name, variant, variant_span, mut end_span) =
                    if self.current().kind == TokenKind::ColonColon {
                        self.bump(); // '::'
                        let (var, vspan) = self.expect_ident("nama varian enum")?;
                        (Some((first, tok.span)), var, vspan, vspan)
                    } else {
                        (None, first, tok.span, tok.span)
                    };
                let mut bindings = Vec::new();
                if self.current().kind == TokenKind::LParen {
                    self.bump(); // '('
                    loop {
                        self.skip_newlines();
                        if self.current().kind == TokenKind::RParen {
                            end_span = self.bump().span;
                            break;
                        }
                        let (bname, bspan) = self.expect_ident("nama binding pola match")?;
                        bindings.push((bname, bspan));
                        self.skip_newlines();
                        if self.current().kind == TokenKind::Comma {
                            self.bump();
                            continue;
                        } else if self.current().kind == TokenKind::RParen {
                            end_span = self.bump().span;
                            break;
                        } else {
                            let t = self.current().clone();
                            self.error(
                                codes::E0201_SYNTAX_ERROR,
                                t.span,
                                format!(
                                    "mengharapkan ',' atau ')' pada binding pola match, ditemukan {}",
                                    t.kind.describe()
                                ),
                                None,
                            );
                            return None;
                        }
                    }
                }
                let sp = tok.span.merge(end_span);
                Some((
                    MatchPattern::Variant {
                        enum_name,
                        variant,
                        variant_span,
                        bindings,
                        span: sp,
                    },
                    sp,
                ))
            }
            _ => {
                self.error(
                    codes::E0202_EXPECTED_ELEMENT,
                    tok.span,
                    format!(
                        "mengharapkan pola match (varian, literal, atau '_'), ditemukan {}",
                        tok.kind.describe()
                    ),
                    None,
                );
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::lex;

    #[test]
    fn parse_mini_rag_and_demos() {
        let code = r#"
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
    let q: f32[1536] = llm.embed_one("hi")
    let ctx = top_doc(docs, vecs, q)
    let ans: Answer = llm.ask("Q: " + ctx, Answer)
    print(ans.text)
}
"#;
        let src = SourceFile::new("mini_rag.mr", code);
        let tokens = lex(&src).expect("lex ok");
        let prog = parse(&src, &tokens).expect("parse ok");
        assert_eq!(prog.items.len(), 3);
    }

    #[test]
    fn parse_spawn_for_range_and_try_catch() {
        let code = r#"
fn worker(i: i64) -> str {
    return str(i)
}

fn main() {
    var tasks: list[Task[str]] = []
    for i in 0..50 {
        tasks.push(spawn worker(i))
    }
    for t in tasks {
        try {
            print(join(t))
        } catch e {
            print(e.kind + ": " + e.message)
        }
    }
}
"#;
        let src = SourceFile::new("spawn.mr", code);
        let tokens = lex(&src).expect("lex ok");
        let prog = parse(&src, &tokens).expect("parse ok");
        assert_eq!(prog.items.len(), 2);
    }

    #[test]
    fn parse_json_tensor_type_arg_and_str_call() {
        let code = r#"
fn main() {
    let t = json.parse("[[1,2]]", f32[?N, 2])
    let s = str(42)
    if s == "42" {
        print(s)
    }
}
"#;
        let src = SourceFile::new("typearg.mr", code);
        let tokens = lex(&src).expect("lex ok");
        let prog = parse(&src, &tokens).expect("parse ok");
        assert_eq!(prog.items.len(), 1);
    }

    #[test]
    fn parse_while_loop() {
        let code = r#"
fn main() {
    var i = 0
    while i < 10 {
        i = i + 1
    }
}
"#;
        let src = SourceFile::new("while.mr", code);
        let tokens = lex(&src).expect("lex ok");
        let prog = parse(&src, &tokens).expect("parse ok");
        assert_eq!(prog.items.len(), 1);
    }

    #[test]
    fn parse_dim_arithmetic_expressions() {
        let code = r#"
fn attn(x: f32[Batch, D * 4], y: f32[Batch, A + B], z: f32[Batch, (H * Dh) / H]) -> f32[Batch, D] {
    let r: f32[?N * 2] = ones(2)
    return x
}
"#;
        let src = SourceFile::new("dim_arith.mr", code);
        let tokens = lex(&src).expect("lex ok");
        let prog = parse(&src, &tokens).expect("parse ok");
        let Item::Fn(f) = &prog.items[0] else {
            panic!("expected fn");
        };
        let TypeAnn::Tensor(dims_x, _) = &f.params[0].ty else {
            panic!("expected tensor");
        };
        assert!(matches!(dims_x[1], DimAnn::BinOp { op: DimOp::Mul, .. }));
        let TypeAnn::Tensor(dims_z, _) = &f.params[2].ty else {
            panic!("expected tensor");
        };
        assert!(matches!(dims_z[1], DimAnn::BinOp { op: DimOp::Div, .. }));
    }

    #[test]
    fn parse_enum_option_result_and_match() {
        let code = r#"
enum Reply {
    Text(str)
    Tool(str, i64)
    Empty
}

fn handle(r: Result[Option[Reply], str], code: i64) -> str {
    match code {
        -1 => {
            return "neg"
        }
        _ => {}
    }
    let out = match r {
        Ok(opt) => match opt {
            Some(rep) => match rep {
                Reply::Text(s) => s
                Reply::Tool(name, n) => name + str(n)
                Reply::Empty => "empty"
            }
            None => "none"
        }
        Err(e) => {
            return "err: " + e
        }
    }
    return out
}
"#;
        let src = SourceFile::new("enum_match.mr", code);
        let tokens = lex(&src).expect("lex ok");
        let prog = parse(&src, &tokens).expect("parse ok");
        assert_eq!(prog.items.len(), 2);
        let Item::Enum(en) = &prog.items[0] else {
            panic!("expected enum");
        };
        assert_eq!(en.name, "Reply");
        assert_eq!(en.variants.len(), 3);
        assert_eq!(en.variants[1].fields.len(), 2);
    }

    #[test]
    fn parse_postfix_try_operator() {
        let code = r#"
fn calc(a: Result[i64, str], b: Result[i64, str], c: Option[Option[i64]]) -> Result[i64, str] {
    let x = a? + b?
    let y = -a?
    let _z = c?.unwrap_or(0)
    return Ok(x + y)
}
"#;
        let src = SourceFile::new("try_op.mr", code);
        let tokens = lex(&src).expect("lex ok");
        let prog = parse(&src, &tokens).expect("parse ok");
        assert_eq!(prog.items.len(), 1);
        let Item::Fn(f) = &prog.items[0] else {
            panic!("expected fn");
        };
        let Stmt::Let { value, .. } = &f.body.stmts[0] else {
            panic!("expected let");
        };
        assert!(matches!(
            &value.kind,
            ExprKind::Binary {
                op: BinaryOp::Add,
                left,
                right,
            } if matches!(left.kind, ExprKind::TryOp(_)) && matches!(right.kind, ExprKind::TryOp(_))
        ));
        let Stmt::Let { value: neg_val, .. } = &f.body.stmts[1] else {
            panic!("expected let");
        };
        assert!(matches!(
            &neg_val.kind,
            ExprKind::Unary {
                op: UnaryOp::Neg,
                expr,
            } if matches!(expr.kind, ExprKind::TryOp(_))
        ));
    }

    #[test]
    fn parse_impl_blocks_with_self_and_var_self_methods() {
        let code = r#"
schema Counter {
    n: i64
}

impl Counter {
    fn new(start: i64) -> Self {
        return Self { n: start }
    }

    fn get(self) -> i64 {
        return self.n
    }

    fn inc(var self, by: i64) {
        self.n = self.n + by
    }
}
"#;
        let src = SourceFile::new("impl_demo.mr", code);
        let tokens = lex(&src).expect("lex ok");
        let prog = parse(&src, &tokens).expect("parse ok");
        assert_eq!(prog.items.len(), 2);
        let Item::Impl(imp) = &prog.items[1] else {
            panic!("expected impl");
        };
        assert_eq!(imp.target, "Counter");
        assert_eq!(imp.methods.len(), 3);
        assert_eq!(imp.methods[0].self_kind, SelfKind::None);
        assert_eq!(imp.methods[1].self_kind, SelfKind::Value);
        assert_eq!(imp.methods[2].self_kind, SelfKind::MutValue);
    }
}
