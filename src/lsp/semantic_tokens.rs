// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::HashSet;

use serde_json::{json, Value};

use crate::ast::Item;
use crate::lexer::lex;
use crate::parser::parse;
use crate::span::SourceFile;
use crate::token::TokenKind;

use super::docs::{is_builtin_fn_name, is_builtin_namespace};
use super::index::{index_program, TopSymbolKind};
use super::protocol::{byte_offset_to_lsp_pos, compute_line_starts};
use super::LspServer;

pub(super) const SEMANTIC_TOKEN_TYPES: &[&str] = &[
    "keyword",
    "type",
    "typeParameter",
    "operator",
    "comment",
    "string",
    "number",
    "function",
    "struct",
    "namespace",
    "parameter",
    "variable",
    "property",
];

pub(super) const SEMANTIC_TOKEN_MODIFIERS: &[&str] = &[
    "declaration",
    "definition",
    "readonly",
    "static",
    "defaultLibrary",
    "modification",
];

pub(super) const ST_KEYWORD: u32 = 0;
pub(super) const ST_TYPE: u32 = 1;
pub(super) const ST_TYPE_PARAM: u32 = 2;
pub(super) const ST_OPERATOR: u32 = 3;
pub(super) const ST_COMMENT: u32 = 4;
pub(super) const ST_STRING: u32 = 5;
pub(super) const ST_NUMBER: u32 = 6;
pub(super) const ST_FUNCTION: u32 = 7;
pub(super) const ST_STRUCT: u32 = 8;
pub(super) const ST_NAMESPACE: u32 = 9;
pub(super) const ST_PARAMETER: u32 = 10;
pub(super) const ST_VARIABLE: u32 = 11;
pub(super) const ST_PROPERTY: u32 = 12;

pub(super) const MOD_DECLARATION: u32 = 1 << 0;
pub(super) const MOD_DEFINITION: u32 = 1 << 1;
pub(super) const MOD_READONLY: u32 = 1 << 2;
pub(super) const MOD_STATIC: u32 = 1 << 3;
pub(super) const MOD_DEFAULT_LIB: u32 = 1 << 4;
pub(super) const MOD_MODIFICATION: u32 = 1 << 5;


pub(super) fn scan_comment_byte_ranges(text: &str) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut ranges = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i = (i + 2).min(bytes.len());
                    } else if bytes[i] == b'"' {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'/' => {
                let start = i;
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                if i > start {
                    let end = if i > start && bytes[i - 1] == b'\r' {
                        i - 1
                    } else {
                        i
                    };
                    if end > start {
                        ranges.push((start, end));
                    }
                }
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' => {
                let start = i;
                i += 2;
                let mut depth = 1usize;
                while i < bytes.len() && depth > 0 {
                    if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                        depth += 1;
                        i += 2;
                    } else if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                        depth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                ranges.push((start, i));
            }
            _ => i += 1,
        }
    }
    ranges
}

#[allow(clippy::too_many_arguments)]
pub(super) fn push_multiline_semantic_token(
    text: &str,
    starts: &[usize],
    start: usize,
    end: usize,
    token_type: u32,
    mods: u32,
    priority: u8,
    out: &mut Vec<(u32, u32, u32, u32, u32, u8)>,
) {
    let clamped_start = start.min(text.len());
    let clamped_end = end.min(text.len());
    if clamped_end <= clamped_start {
        return;
    }
    let (sl0, _) = byte_offset_to_lsp_pos(text, starts, clamped_start);
    let (el0, _) = byte_offset_to_lsp_pos(text, starts, clamped_end);
    for l0 in sl0..=el0 {
        let lstart = starts[l0 as usize];
        let lend_raw = starts
            .get(l0 as usize + 1)
            .map_or(text.len(), |&next| next.saturating_sub(1));
        let lend = if lend_raw > lstart && text.as_bytes().get(lend_raw - 1) == Some(&b'\r') {
            lend_raw - 1
        } else {
            lend_raw
        };
        let seg_start = clamped_start.max(lstart);
        let seg_end = clamped_end.min(lend);
        if seg_end <= seg_start {
            continue;
        }
        let col_utf16 = text[lstart..seg_start].encode_utf16().count() as u32;
        let len_utf16 = text[seg_start..seg_end].encode_utf16().count() as u32;
        if len_utf16 > 0 {
            out.push((l0, col_utf16, len_utf16, token_type, mods, priority));
        }
    }
}


impl LspServer {
    pub(super) fn handle_semantic_tokens_full(&self, params: &Value) -> Value {
        let Some(uri) = params.pointer("/textDocument/uri").and_then(|v| v.as_str()) else {
            return json!({ "data": [] });
        };
        let Some(doc_text) = self.text_for_uri(uri) else {
            return json!({ "data": [] });
        };
        let doc_src = SourceFile::new(uri, &doc_text);
        let starts = compute_line_starts(&doc_text);
        let mut raw_tokens: Vec<(u32, u32, u32, u32, u32, u8)> = Vec::new();

        for (cstart, cend) in scan_comment_byte_ranges(&doc_text) {
            push_multiline_semantic_token(
                &doc_text,
                &starts,
                cstart,
                cend,
                ST_COMMENT,
                0,
                3,
                &mut raw_tokens,
            );
        }

        if let Ok(lex_tokens) = lex(&doc_src) {
            if let Ok(prog) = parse(&doc_src, &lex_tokens) {
                let idx = index_program(&prog);
                let mut fn_names: HashSet<String> = HashSet::new();
                let mut schema_names: HashSet<String> = HashSet::new();

                for (name, kind, sp) in &idx.top_decls {
                    let ttype = match kind {
                        TopSymbolKind::Fn => {
                            fn_names.insert(name.clone());
                            ST_FUNCTION
                        }
                        TopSymbolKind::Schema | TopSymbolKind::Enum => {
                            schema_names.insert(name.clone());
                            ST_STRUCT
                        }
                    };
                    push_multiline_semantic_token(
                        &doc_text,
                        &starts,
                        sp.start,
                        sp.end,
                        ttype,
                        MOD_DECLARATION | MOD_DEFINITION,
                        2,
                        &mut raw_tokens,
                    );
                }
                for item in &prog.items {
                    if let Item::Test(t) = item {
                        if doc_text.get(t.span.start..t.span.start + 4) == Some("test") {
                            push_multiline_semantic_token(
                                &doc_text,
                                &starts,
                                t.span.start,
                                t.span.start + 4,
                                ST_KEYWORD,
                                0,
                                2,
                                &mut raw_tokens,
                            );
                        }
                    }
                }
                for (sp, _, info) in &idx.local_defs {
                    let ttype = if info.is_param { ST_PARAMETER } else { ST_VARIABLE };
                    let mods = MOD_DECLARATION | if !info.mutable { MOD_READONLY } else { 0 };
                    push_multiline_semantic_token(
                        &doc_text,
                        &starts,
                        sp.start,
                        sp.end,
                        ttype,
                        mods,
                        2,
                        &mut raw_tokens,
                    );
                }
                for (sp, _, info) in &idx.local_refs {
                    let ttype = if info.is_param { ST_PARAMETER } else { ST_VARIABLE };
                    let mods = if !info.mutable { MOD_READONLY } else { 0 };
                    push_multiline_semantic_token(
                        &doc_text,
                        &starts,
                        sp.start,
                        sp.end,
                        ttype,
                        mods,
                        2,
                        &mut raw_tokens,
                    );
                }
                for (sp, is_ns_call) in &idx.field_refs {
                    let (ttype, mods) = if *is_ns_call {
                        (ST_FUNCTION, MOD_DEFAULT_LIB)
                    } else {
                        (ST_PROPERTY, 0)
                    };
                    push_multiline_semantic_token(
                        &doc_text,
                        &starts,
                        sp.start,
                        sp.end,
                        ttype,
                        mods,
                        2,
                        &mut raw_tokens,
                    );
                }
                for (sp, ttype, mods) in &idx.dim_anns {
                    push_multiline_semantic_token(
                        &doc_text,
                        &starts,
                        sp.start,
                        sp.end,
                        *ttype,
                        *mods,
                        2,
                        &mut raw_tokens,
                    );
                }
                for (_, sp) in &idx.named_type_refs {
                    push_multiline_semantic_token(
                        &doc_text,
                        &starts,
                        sp.start,
                        sp.end,
                        ST_STRUCT,
                        0,
                        2,
                        &mut raw_tokens,
                    );
                }
                for (name, sp) in &idx.unshadowed_idents {
                    let (ttype, mods) = if is_builtin_namespace(name) {
                        (ST_NAMESPACE, MOD_DEFAULT_LIB)
                    } else if is_builtin_fn_name(name) {
                        (ST_FUNCTION, MOD_DEFAULT_LIB)
                    } else if schema_names.contains(name) {
                        (ST_STRUCT, 0)
                    } else {
                        let _ = fn_names.contains(name);
                        (ST_FUNCTION, 0)
                    };
                    push_multiline_semantic_token(
                        &doc_text,
                        &starts,
                        sp.start,
                        sp.end,
                        ttype,
                        mods,
                        2,
                        &mut raw_tokens,
                    );
                }
            }

            for tok in lex_tokens {
                let (ttype, mods) = match &tok.kind {
                    TokenKind::Fn
                    | TokenKind::Extern
                    | TokenKind::Import
                    | TokenKind::Let
                    | TokenKind::Var
                    | TokenKind::If
                    | TokenKind::Else
                    | TokenKind::For
                    | TokenKind::In
                    | TokenKind::While
                    | TokenKind::Return
                    | TokenKind::Break
                    | TokenKind::Continue
                    | TokenKind::Schema
                    | TokenKind::Enum
                    | TokenKind::Impl
                    | TokenKind::Trait
                    | TokenKind::Match
                    | TokenKind::Try
                    | TokenKind::Catch
                    | TokenKind::Defer
                    | TokenKind::Spawn
                    | TokenKind::True
                    | TokenKind::False => (ST_KEYWORD, 0),
                    TokenKind::At => (ST_OPERATOR, MOD_MODIFICATION),
                    TokenKind::Str(_) => (ST_STRING, 0),
                    TokenKind::Int(_) | TokenKind::Float(_) => (ST_NUMBER, 0),
                    TokenKind::Ident(s)
                        if matches!(
                            s.as_str(),
                            "f32"
                                | "i64"
                                | "bool"
                                | "str"
                                | "Bytes"
                                | "list"
                                | "map"
                                | "Option"
                                | "Result"
                                | "Task"
                                | "Request"
                                | "Response"
                                | "ProcResult"
                                | "ChildProc"
                                | "UnixListener"
                                | "UnixStream"
                                | "Ptr"
                                | "chan"
                                | "error"
                                | "void"
                        ) =>
                    {
                        (ST_TYPE, 0)
                    }
                    TokenKind::Ident(s) if is_builtin_namespace(s) => {
                        (ST_NAMESPACE, MOD_DEFAULT_LIB)
                    }
                    TokenKind::Ident(s) if is_builtin_fn_name(s) => (ST_FUNCTION, MOD_DEFAULT_LIB),
                    _ => continue,
                };
                push_multiline_semantic_token(
                    &doc_text,
                    &starts,
                    tok.span.start,
                    tok.span.end,
                    ttype,
                    mods,
                    1,
                    &mut raw_tokens,
                );
            }
        }

        raw_tokens.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(b.5.cmp(&a.5)));
        let mut encoded: Vec<u32> = Vec::with_capacity(raw_tokens.len() * 5);
        let mut prev_line = 0u32;
        let mut prev_start = 0u32;
        let mut prev_end_line = 0u32;
        let mut prev_end_col = 0u32;
        let mut have_prev = false;

        for (line, col, len, ttype, mods, _) in raw_tokens {
            if have_prev && line == prev_end_line && col < prev_end_col {
                continue;
            }
            let d_line = line - prev_line;
            let d_start = if d_line == 0 { col - prev_start } else { col };
            encoded.push(d_line);
            encoded.push(d_start);
            encoded.push(len);
            encoded.push(ttype);
            encoded.push(mods);
            prev_line = line;
            prev_start = col;
            prev_end_line = line;
            prev_end_col = col + len;
            have_prev = true;
        }

        json!({ "data": encoded })
    }
}
