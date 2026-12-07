// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

mod actions;
mod docs;
mod index;
mod protocol;
mod semantic_tokens;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::ast::{Item, Program};
use crate::checker::CheckedProgram;
use crate::diagnostic::Diagnostic;
use crate::fmt::format_source;
use crate::lexer::lex;
use crate::module_loader::load_source_from_path_with_overrides;
use crate::parser::parse;
use crate::span::SourceFile;
use crate::types::Type;

pub use protocol::{path_to_uri, read_lsp_message, uri_to_path, write_lsp_message};

use docs::{
    builtin_hover_doc, is_builtin_fn_name, is_builtin_namespace, is_keyword_or_primitive,
    is_valid_mora_ident, namespace_completions, namespace_member_doc,
};
use index::{index_program, RenameTarget, TopSymbolKind};
use protocol::{
    diag_matches_uri, diagnostic_to_lsp, ident_at_col, location_for_span, merged_line_for_uri,
    namespace_prefix_before, same_or_open_uri, scan_mr_dir_recursive, span_to_exact_lsp_range,
    span_to_lsp_range,
};
use semantic_tokens::{SEMANTIC_TOKEN_MODIFIERS, SEMANTIC_TOKEN_TYPES};

fn symbol_belonging_to_doc(
    program: &Program,
    source: &SourceFile,
    uri: &str,
) -> Vec<Value> {
    let uri_path = uri_to_path(uri);
    let mut syms = Vec::new();
    for item in &program.items {
        let item_span = match item {
            Item::Fn(f) => f.name_span,
            Item::ExternFn(ef) => ef.name_span,
            Item::Schema(s) => s.name_span,
            Item::Enum(e) => e.name_span,
            Item::Trait(tr) => tr.name_span,
            Item::Impl(imp) => imp.target_span,
            Item::Test(t) => t.name_span,
            Item::Import(_) => continue,
        };
        let (decl_file, local_line) = source.locate_line(item_span.line);
        if !source.segments.is_empty() && !diag_matches_uri(decl_file, uri, uri_path.as_deref()) {
            continue;
        }
        match item {
            Item::Fn(f) => {
                let (_, full_line) = source.locate_line(f.span.line);
                syms.push(json!({
                    "name": f.name,
                    "kind": 12,
                    "range": span_to_lsp_range(source, f.span, full_line),
                    "selectionRange": span_to_lsp_range(source, f.name_span, local_line),
                }));
            }
            Item::ExternFn(ef) => {
                syms.push(json!({
                    "name": ef.name,
                    "detail": "extern fn",
                    "kind": 12,
                    "range": span_to_lsp_range(source, ef.span, local_line),
                    "selectionRange": span_to_lsp_range(source, ef.name_span, local_line),
                }));
            }
            Item::Schema(s) => {
                let children: Vec<Value> = s
                    .fields
                    .iter()
                    .map(|fld| {
                        let (_, fline) = source.locate_line(fld.span.line);
                        json!({
                            "name": fld.name,
                            "kind": 8,
                            "range": span_to_lsp_range(source, fld.span, fline),
                            "selectionRange": span_to_lsp_range(source, fld.name_span, fline),
                        })
                    })
                    .collect();
                syms.push(json!({
                    "name": s.name,
                    "kind": 23,
                    "range": span_to_lsp_range(source, s.span, local_line),
                    "selectionRange": span_to_lsp_range(source, s.name_span, local_line),
                    "children": children,
                }));
            }
            Item::Enum(e) => {
                let children: Vec<Value> = e
                    .variants
                    .iter()
                    .map(|var| {
                        let (_, vline) = source.locate_line(var.span.line);
                        json!({
                            "name": var.name,
                            "kind": 22,
                            "range": span_to_lsp_range(source, var.span, vline),
                            "selectionRange": span_to_lsp_range(source, var.name_span, vline),
                        })
                    })
                    .collect();
                syms.push(json!({
                    "name": e.name,
                    "kind": 10,
                    "range": span_to_lsp_range(source, e.span, local_line),
                    "selectionRange": span_to_lsp_range(source, e.name_span, local_line),
                    "children": children,
                }));
            }
            Item::Trait(tr) => {
                let children: Vec<Value> = tr
                    .methods
                    .iter()
                    .map(|m| {
                        let (_, mline) = source.locate_line(m.span.line);
                        json!({
                            "name": m.name,
                            "kind": 6,
                            "range": span_to_lsp_range(source, m.span, mline),
                            "selectionRange": span_to_lsp_range(source, m.name_span, mline),
                        })
                    })
                    .collect();
                syms.push(json!({
                    "name": tr.name,
                    "kind": 11,
                    "range": span_to_lsp_range(source, tr.span, local_line),
                    "selectionRange": span_to_lsp_range(source, tr.name_span, local_line),
                    "children": children,
                }));
            }
            Item::Impl(imp) => {
                let children: Vec<Value> = imp
                    .methods
                    .iter()
                    .map(|m| {
                        let (_, mline) = source.locate_line(m.func.span.line);
                        let detail = match m.self_kind {
                            crate::ast::SelfKind::None => "associated fn",
                            crate::ast::SelfKind::Value => "method (self)",
                            crate::ast::SelfKind::MutValue => "method (var self)",
                        };
                        json!({
                            "name": m.func.name,
                            "detail": detail,
                            "kind": 6,
                            "range": span_to_lsp_range(source, m.func.span, mline),
                            "selectionRange": span_to_lsp_range(source, m.func.name_span, mline),
                        })
                    })
                    .collect();
                syms.push(json!({
                    "name": format!("impl {}", imp.target),
                    "kind": 23,
                    "range": span_to_lsp_range(source, imp.span, local_line),
                    "selectionRange": span_to_lsp_range(source, imp.target_span, local_line),
                    "children": children,
                }));
            }
            Item::Test(t) => {
                syms.push(json!({
                    "name": format!("test \"{}\"", t.name),
                    "kind": 12,
                    "range": span_to_lsp_range(source, t.span, local_line),
                    "selectionRange": span_to_lsp_range(source, t.name_span, local_line),
                }));
            }
            Item::Import(_) => {}
        }
    }
    syms
}

struct LspServer {
    docs: HashMap<String, String>,
    workspace_roots: Vec<PathBuf>,
    shutdown_requested: bool,
}

impl LspServer {
    fn new() -> Self {
        Self {
            docs: HashMap::new(),
            workspace_roots: Vec::new(),
            shutdown_requested: false,
        }
    }

    fn set_workspace_roots_from_init(&mut self, params: &Value) {
        let mut roots = Vec::new();
        if let Some(folders) = params.get("workspaceFolders").and_then(|v| v.as_array()) {
            for f in folders {
                if let Some(uri) = f.get("uri").and_then(|v| v.as_str()) {
                    if let Some(p) = uri_to_path(uri) {
                        if !roots.contains(&p) {
                            roots.push(p);
                        }
                    }
                }
            }
        }
        if roots.is_empty() {
            if let Some(root_uri) = params.get("rootUri").and_then(|v| v.as_str()) {
                if let Some(p) = uri_to_path(root_uri) {
                    roots.push(p);
                }
            } else if let Some(root_path) = params.get("rootPath").and_then(|v| v.as_str()) {
                roots.push(PathBuf::from(root_path));
            }
        }
        self.workspace_roots = roots;
    }

    fn discover_workspace_files(&self, origin_uri: &str) -> Vec<(String, String)> {
        const MAX_WORKSPACE_FILES: usize = 512;
        let mut out = Vec::new();
        let mut seen_canon = HashSet::new();
        let mut seen_uris = HashSet::new();

        let mut open_entries: Vec<(&String, &String)> = self.docs.iter().collect();
        open_entries.sort_by(|a, b| a.0.cmp(b.0));
        for (uri, text) in open_entries {
            if let Some(p) = uri_to_path(uri) {
                let canon = std::fs::canonicalize(&p).unwrap_or(p);
                seen_canon.insert(canon);
            }
            if seen_uris.insert(uri.clone()) {
                out.push((uri.clone(), text.clone()));
            }
        }

        let mut scan_roots = self.workspace_roots.clone();
        if scan_roots.is_empty() {
            if let Some(origin_path) = uri_to_path(origin_uri) {
                if let Some(parent) = origin_path.parent() {
                    scan_roots.push(parent.to_path_buf());
                }
            }
        }
        for root in &scan_roots {
            scan_mr_dir_recursive(
                root,
                &mut seen_canon,
                &mut seen_uris,
                &self.docs,
                &mut out,
                MAX_WORKSPACE_FILES,
            );
        }

        // Also include files reached transitively via imports / mora.toml packages.
        if !origin_uri.is_empty() {
            if let Some(origin_path) = uri_to_path(origin_uri) {
                let overrides = self.build_overrides();
                if let Ok(src) = load_source_from_path_with_overrides(&origin_path, &overrides) {
                    for seg in &src.segments {
                        if out.len() >= MAX_WORKSPACE_FILES {
                            break;
                        }
                        let seg_path = Path::new(&seg.file);
                        let canon = std::fs::canonicalize(seg_path)
                            .unwrap_or_else(|_| seg_path.to_path_buf());
                        if !seen_canon.insert(canon) {
                            continue;
                        }
                        if let Some((open_uri, open_text)) = same_or_open_uri(seg_path, &self.docs) {
                            if seen_uris.insert(open_uri.clone()) {
                                out.push((open_uri, open_text));
                            }
                        } else if let Ok(text) = std::fs::read_to_string(seg_path) {
                            let uri = path_to_uri(seg_path);
                            if seen_uris.insert(uri.clone()) {
                                out.push((uri, text));
                            }
                        }
                    }
                }
            }
        }

        out
    }

    fn build_overrides(&self) -> HashMap<PathBuf, String> {
        let mut overrides = HashMap::new();
        for (uri, text) in &self.docs {
            if let Some(p) = uri_to_path(uri) {
                if let Ok(c) = std::fs::canonicalize(&p) {
                    overrides.insert(c, text.clone());
                }
                overrides.insert(p, text.clone());
            }
        }
        overrides
    }

    fn analyze_uri(&self, uri: &str) -> (Option<SourceFile>, Result<CheckedProgram, Vec<Diagnostic>>) {
        let overrides = self.build_overrides();
        if let Some(path) = uri_to_path(uri) {
            match load_source_from_path_with_overrides(&path, &overrides) {
                Ok(src) => {
                    let res = crate::check_loaded(&src);
                    (Some(src), res)
                }
                Err(diags) => (None, Err(diags)),
            }
        } else {
            let text = self.docs.get(uri).cloned().unwrap_or_default();
            let src = SourceFile::new(uri, text);
            let res = crate::check_loaded(&src);
            (Some(src), res)
        }
    }

    fn text_for_uri(&self, uri: &str) -> Option<String> {
        if let Some(t) = self.docs.get(uri) {
            return Some(t.clone());
        }
        uri_to_path(uri).and_then(|p| std::fs::read_to_string(p).ok())
    }

    fn publish_diagnostics<W: Write>(
        &self,
        writer: &mut W,
        uri: &str,
        diags: &[Diagnostic],
    ) -> io::Result<()> {
        let uri_path = uri_to_path(uri);
        let items: Vec<Value> = diags
            .iter()
            .map(|d| diagnostic_to_lsp(d, uri_path.as_deref(), uri))
            .collect();
        write_lsp_message(
            writer,
            &json!({
                "jsonrpc": "2.0",
                "method": "textDocument/publishDiagnostics",
                "params": {
                    "uri": uri,
                    "diagnostics": items,
                }
            }),
        )
    }

    fn handle_hover(&self, params: &Value) -> Value {
        let Some(uri) = params.pointer("/textDocument/uri").and_then(|v| v.as_str()) else {
            return Value::Null;
        };
        let Some(line0) = params.pointer("/position/line").and_then(|v| v.as_u64()) else {
            return Value::Null;
        };
        let Some(char0) = params.pointer("/position/character").and_then(|v| v.as_u64()) else {
            return Value::Null;
        };
        let Some(doc_text) = self.text_for_uri(uri) else {
            return Value::Null;
        };
        let doc_src = SourceFile::new(uri, &doc_text);
        let Some(line_str) = doc_src.line_text(line0 as usize + 1) else {
            return Value::Null;
        };
        let Some((ident, start_col)) = ident_at_col(line_str, char0 as usize + 1) else {
            return Value::Null;
        };

        if let Some(ns) = namespace_prefix_before(line_str, start_col) {
            if let Some(doc) = namespace_member_doc(&ns, &ident) {
                return json!({
                    "contents": { "kind": "markdown", "value": doc }
                });
            }
        }

        if let (Some(src), Ok(checked)) = self.analyze_uri(uri) {
            let mline = merged_line_for_uri(&src, uri, line0 as usize);
            if let Some(ty) = checked.ident_types.get(&(mline, start_col)) {
                let mut md = format!("```mora\n{}: {}\n```", ident, ty);
                if let Type::Tensor(dims) = ty {
                    let dim_strs: Vec<String> = dims.iter().map(|d| d.to_string()).collect();
                    md.push_str(&format!(
                        "\n\n**Tensor Shape:** `[{}]` (rank {}, dtype `f32`, status: `Shape Valid`)",
                        dim_strs.join(", "),
                        dims.len()
                    ));
                }
                return json!({
                    "contents": {
                        "kind": "markdown",
                        "value": md,
                    }
                });
            }
            if let Some(sig) = checked.functions.get(&ident) {
                let prefix = if sig.is_extern { "extern fn" } else { "fn" };
                let ps: Vec<String> = sig
                    .params
                    .iter()
                    .map(|(n, t)| format!("{}: {}", n, t))
                    .collect();
                let ret = if sig.return_type == Type::Void {
                    String::new()
                } else {
                    format!(" -> {}", sig.return_type)
                };
                return json!({
                    "contents": {
                        "kind": "markdown",
                        "value": format!("```mora\n{} {}({}){}\n```", prefix, sig.name, ps.join(", "), ret),
                    }
                });
            }
            if let Some(schema) = checked.schemas.get(&ident) {
                let flds: Vec<String> = schema
                    .fields
                    .iter()
                    .map(|(n, t)| format!("    {}: {}", n, t))
                    .collect();
                return json!({
                    "contents": {
                        "kind": "markdown",
                        "value": format!("```mora\nschema {} {{\n{}\n}}\n```", schema.name, flds.join("\n")),
                    }
                });
            }
            if let Some(en) = checked.enums.get(&ident) {
                let vars: Vec<String> = en
                    .variants
                    .iter()
                    .map(|(v, ftys)| {
                        if ftys.is_empty() {
                            format!("    {}", v)
                        } else {
                            let ps: Vec<String> = ftys.iter().map(ToString::to_string).collect();
                            format!("    {}({})", v, ps.join(", "))
                        }
                    })
                    .collect();
                return json!({
                    "contents": {
                        "kind": "markdown",
                        "value": format!("```mora\nenum {} {{\n{}\n}}\n```", en.name, vars.join("\n")),
                    }
                });
            }
        }

        if let Some(doc) = builtin_hover_doc(&ident) {
            return json!({
                "contents": { "kind": "markdown", "value": doc }
            });
        }
        Value::Null
    }

    fn handle_definition(&self, params: &Value) -> Value {
        let Some(uri) = params.pointer("/textDocument/uri").and_then(|v| v.as_str()) else {
            return Value::Null;
        };
        let Some(line0) = params.pointer("/position/line").and_then(|v| v.as_u64()) else {
            return Value::Null;
        };
        let Some(char0) = params.pointer("/position/character").and_then(|v| v.as_u64()) else {
            return Value::Null;
        };
        let Some(doc_text) = self.text_for_uri(uri) else {
            return Value::Null;
        };
        let doc_src = SourceFile::new(uri, &doc_text);
        let Some(line_str) = doc_src.line_text(line0 as usize + 1) else {
            return Value::Null;
        };

        let trimmed = line_str.trim();
        if let Some(after_imp) = trimmed.strip_prefix("import") {
            if let Some(q1) = after_imp.find('"') {
                if let Some(q2) = after_imp[q1 + 1..].find('"') {
                    let spec = &after_imp[q1 + 1..q1 + 1 + q2];
                    if let Some(cur_path) = uri_to_path(uri) {
                        let base = cur_path.parent().unwrap_or_else(|| Path::new("."));
                        if !crate::manifest::is_path_import(spec) {
                            if let Ok(Some(pkg_target)) =
                                crate::manifest::resolve_package_import(base, spec)
                            {
                                let target_uri = path_to_uri(&pkg_target);
                                if pkg_target.exists() || self.docs.contains_key(&target_uri) {
                                    return json!({
                                        "uri": target_uri,
                                        "range": {
                                            "start": { "line": 0, "character": 0 },
                                            "end": { "line": 0, "character": 0 },
                                        }
                                    });
                                }
                            }
                        }
                        let exact = base.join(spec);
                        let target = if exact.exists() || spec.ends_with(".mr") {
                            exact
                        } else {
                            base.join(format!("{}.mr", spec))
                        };
                        let target_uri = path_to_uri(&target);
                        if target.exists() || self.docs.contains_key(&target_uri) {
                            return json!({
                                "uri": target_uri,
                                "range": {
                                    "start": { "line": 0, "character": 0 },
                                    "end": { "line": 0, "character": 0 },
                                }
                            });
                        }
                    }
                }
            }
        }

        let Some((ident, start_col)) = ident_at_col(line_str, char0 as usize + 1) else {
            return Value::Null;
        };

        if let (Some(src), Ok(checked)) = self.analyze_uri(uri) {
            let mline = merged_line_for_uri(&src, uri, line0 as usize);
            if let Some(&def_span) = checked.ident_defs.get(&(mline, start_col)) {
                return location_for_span(&src, uri, def_span);
            }
            for item in &checked.program.items {
                match item {
                    Item::Fn(f) if f.name == ident => {
                        return location_for_span(&src, uri, f.name_span);
                    }
                    Item::ExternFn(ef) if ef.name == ident => {
                        return location_for_span(&src, uri, ef.name_span);
                    }
                    Item::Schema(s) if s.name == ident => {
                        return location_for_span(&src, uri, s.name_span);
                    }
                    Item::Enum(e) if e.name == ident => {
                        return location_for_span(&src, uri, e.name_span);
                    }
                    _ => {}
                }
            }
        }

        Value::Null
    }

    fn handle_formatting(&self, params: &Value) -> Value {
        let Some(uri) = params.pointer("/textDocument/uri").and_then(|v| v.as_str()) else {
            return json!([]);
        };
        let Some(text) = self.text_for_uri(uri) else {
            return json!([]);
        };
        let fname = uri_to_path(uri)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| uri.to_string());
        let Ok(formatted) = format_source(&fname, &text) else {
            return json!([]);
        };
        if formatted == text {
            return json!([]);
        }
        let lines: Vec<&str> = text.split('\n').collect();
        let last_line = lines.len().saturating_sub(1);
        let last_char = lines
            .last()
            .map_or(0, |s| s.strip_suffix('\r').unwrap_or(s).chars().count());
        json!([{
            "range": {
                "start": { "line": 0, "character": 0 },
                "end": { "line": last_line, "character": last_char },
            },
            "newText": formatted,
        }])
    }

    fn handle_document_symbol(&self, params: &Value) -> Value {
        let Some(uri) = params.pointer("/textDocument/uri").and_then(|v| v.as_str()) else {
            return json!([]);
        };
        if let (Some(src), Ok(checked)) = self.analyze_uri(uri) {
            return Value::Array(symbol_belonging_to_doc(&checked.program, &src, uri));
        }
        let Some(text) = self.text_for_uri(uri) else {
            return json!([]);
        };
        let doc_src = SourceFile::new(uri, text);
        let Ok(tokens) = lex(&doc_src) else {
            return json!([]);
        };
        let Ok(prog) = parse(&doc_src, &tokens) else {
            return json!([]);
        };
        Value::Array(symbol_belonging_to_doc(&prog, &doc_src, uri))
    }

    fn handle_completion(&self, params: &Value) -> Value {
        let Some(uri) = params.pointer("/textDocument/uri").and_then(|v| v.as_str()) else {
            return json!([]);
        };
        let line0 = params
            .pointer("/position/line")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize;
        let char0 = params
            .pointer("/position/character")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize;
            if let Some(doc_text) = self.text_for_uri(uri) {
            let doc_src = SourceFile::new(uri, &doc_text);
            if let Some(line_str) = doc_src.line_text(line0 + 1) {
                let prefix: String = line_str.chars().take(char0).collect();
                let before_ident = prefix.trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c == '_');
                if let Some(type_part) = before_ident.strip_suffix("::") {
                    let tname: String = type_part
                        .chars()
                        .rev()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect::<String>()
                        .chars()
                        .rev()
                        .collect();
                    if let (Some(_), Ok(checked)) = self.analyze_uri(uri) {
                        let mut type_items = Vec::new();
                        if let Some(edef) = checked.enums.get(&tname) {
                            for (vname, ftys) in &edef.variants {
                                let detail = if ftys.is_empty() {
                                    format!("enum variant {}::{}", tname, vname)
                                } else {
                                    let ps: Vec<String> = ftys.iter().map(|t| t.to_string()).collect();
                                    format!("{}::{}({})", tname, vname, ps.join(", "))
                                };
                                type_items.push(json!({ "label": vname, "kind": 20, "detail": detail }));
                            }
                        }
                        let prefix_key = format!("{}::", tname);
                        let mut method_keys: Vec<&String> = checked
                            .functions
                            .keys()
                            .filter(|k| k.starts_with(&prefix_key))
                            .collect();
                        method_keys.sort();
                        for mkey in method_keys {
                            if checked.method_receivers.get(mkey).copied()
                                == Some(crate::ast::SelfKind::MutValue)
                            {
                                continue;
                            }
                            if let Some(sig) = checked.functions.get(mkey) {
                                let mname = &mkey[prefix_key.len()..];
                                let detail = format!(
                                    "fn({}) -> {}",
                                    sig.params.iter().map(|(n, t)| format!("{}: {}", n, t)).collect::<Vec<_>>().join(", "),
                                    sig.return_type
                                );
                                type_items.push(json!({ "label": mname, "kind": 3, "detail": detail }));
                            }
                        }
                        if !type_items.is_empty() {
                            return Value::Array(type_items);
                        }
                    }
                }
                if let Some(ns_part) = before_ident.strip_suffix('.') {
                    let ns: String = ns_part
                        .chars()
                        .rev()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect::<String>()
                        .chars()
                        .rev()
                        .collect();
                    if let Some(ns_items) = namespace_completions(&ns) {
                        return Value::Array(ns_items);
                    }
                    if let (Some(src), Ok(checked)) = self.analyze_uri(uri) {
                        let mline = merged_line_for_uri(&src, uri, line0);
                        let ident_start_col = ns_part.chars().count().saturating_sub(ns.chars().count()) + 1;
                        let obj_ty = checked
                            .ident_types
                            .get(&(mline, ident_start_col))
                            .or_else(|| {
                                checked
                                    .ident_types
                                    .iter()
                                    .filter(|((l, _), _)| *l <= mline)
                                    .max_by_key(|((l, c), _)| (*l, *c))
                                    .and_then(|(_, t)| match t {
                                        crate::types::Type::Schema(_) | crate::types::Type::Enum(_) => Some(t),
                                        _ => None,
                                    })
                            })
                            .cloned();
                        if let Some(crate::types::Type::Schema(ref tname) | crate::types::Type::Enum(ref tname)) = obj_ty {
                            let mut dot_items = Vec::new();
                            if let Some(sdef) = checked.schemas.get(tname) {
                                for (fname, fty) in &sdef.fields {
                                    dot_items.push(json!({
                                        "label": fname,
                                        "kind": 5,
                                        "detail": format!("field: {}", fty),
                                    }));
                                }
                            }
                            let prefix_key = format!("{}::", tname);
                            let mut method_keys: Vec<&String> = checked
                                .functions
                                .keys()
                                .filter(|k| k.starts_with(&prefix_key))
                                .collect();
                            method_keys.sort();
                            for mkey in method_keys {
                                let rk = checked.method_receivers.get(mkey).copied().unwrap_or(crate::ast::SelfKind::None);
                                if rk == crate::ast::SelfKind::None {
                                    continue;
                                }
                                if let Some(sig) = checked.functions.get(mkey) {
                                    let mname = &mkey[prefix_key.len()..];
                                    dot_items.push(json!({
                                        "label": mname,
                                        "kind": 2,
                                        "detail": format!("method -> {}", sig.return_type),
                                    }));
                                }
                            }
                            if !dot_items.is_empty() {
                                return Value::Array(dot_items);
                            }
                        }
                    }
                }
            }
        }

        let mut items = Vec::new();
        let mut seen = HashSet::new();
        for (kw, kind, detail) in [
            ("fn", 14, "function declaration"),
            ("extern", 14, "external C ABI function"),
            ("schema", 14, "structured data type"),
            ("enum", 14, "tagged union type"),
            ("impl", 14, "methods & associated functions block"),
            ("self", 6, "method receiver"),
            ("Self", 25, "enclosing impl target type"),
            ("match", 14, "exhaustive pattern matching"),
            ("import", 14, "module import"),
            ("test", 14, "test block"),
            ("let", 14, "immutable binding"),
            ("var", 14, "mutable binding"),
            ("if", 14, "conditional"),
            ("else", 14, "alternative branch"),
            ("while", 14, "while loop"),
            ("for", 14, "for loop"),
            ("break", 14, "break loop"),
            ("continue", 14, "continue loop"),
            ("return", 14, "return from function"),
            ("try", 14, "error handling block"),
            ("catch", 14, "catch runtime error"),
            ("defer", 14, "schedule cleanup at block exit"),
            ("spawn", 14, "spawn async task"),
            ("f32", 25, "32-bit float / tensor element type"),
            ("i64", 25, "64-bit signed integer"),
            ("bool", 25, "boolean"),
            ("str", 25, "UTF-8 string"),
            ("Bytes", 25, "Zero-copy CoW byte buffer/slice"),
            ("list", 25, "growable typed list"),
            ("map", 25, "ordered key-value map[K, V]"),
            ("Option", 25, "optional value Option[T]"),
            ("Result", 25, "result sum type Result[T, E]"),
            ("Some", 4, "Option::Some(val)"),
            ("None", 21, "Option::None"),
            ("Ok", 4, "Result::Ok(val)"),
            ("Err", 4, "Result::Err(err)"),
            ("Task", 25, "spawned async task handle"),
            ("Request", 25, "HTTP request"),
            ("Response", 25, "HTTP response"),
            ("ProcResult", 25, "process execution result"),
            ("ChildProc", 25, "bidirectional child process pipe handle"),
            ("UnixListener", 25, "Unix domain socket server listener"),
            ("UnixStream", 25, "Unix domain socket stream connection"),
            ("Ptr", 25, "Opaque C FFI pointer (void *)"),
            ("chan", 25, "typed FIFO channel chan[T] / chan.new(T, [cap])"),
            ("select", 14, "multiplexed channel / child pipe / timeout wait"),
            ("error", 25, "caught runtime error"),
            ("rmsnorm", 3, "rmsnorm(x, weight, eps)"),
            ("silu", 3, "silu(x)"),
            ("rope", 3, "rope(x, pos, theta_base)"),
            ("embed", 3, "embed(table, token_id)"),
            ("cache_write", 3, "cache_write(cache, pos, row)"),
            ("kv_attention", 3, "kv_attention(q, k_cache, v_cache, kv_len)"),
            ("causal_attention", 3, "causal_attention(q, k, v)"),
            ("zeros", 3, "zeros(d1, ...)"),
            ("ones", 3, "ones(d1, ...)"),
            ("rand", 3, "rand(d1, ...)"),
            ("relu", 3, "relu(t)"),
            ("softmax", 3, "softmax(t)"),
            ("transpose", 3, "transpose(t2d)"),
            ("argmax", 3, "argmax(t)"),
            ("l2_norm", 3, "l2_norm(t)"),
            ("cosine_sim", 3, "cosine_sim(a, b)"),
            ("topk", 3, "topk(scores, k)"),
            ("sum", 3, "sum(t)"),
            ("mean", 3, "mean(t)"),
            ("mse_loss", 3, "mse_loss(pred, target)"),
            ("cross_entropy", 3, "cross_entropy(logits, targets)"),
            ("assert", 3, "assert(cond, [msg])"),
            ("assert_eq", 3, "assert_eq(left, right)"),
            ("assert_near", 3, "assert_near(a, b, tol)"),
            ("print", 3, "print(val)"),
            ("len", 3, "len(value)"),
            ("join", 3, "join(task)"),
            ("llm", 9, "LLM ask/stream/embed/chat namespace"),
            ("http", 9, "HTTP client/server namespace"),
            ("json", 9, "JSON parse/stringify namespace"),
            ("toml", 9, "TOML parser namespace"),
            ("fs", 9, "Filesystem namespace"),
            ("env", 9, "Environment variables namespace"),
            ("gguf", 9, "GGUF model weights namespace"),
            ("autograd", 9, "Reverse-mode autograd namespace"),
            ("py", 9, "Python bridge namespace"),
            ("mcp", 9, "MCP stdio/HTTP server namespace"),
            ("db", 9, "SQLite + vector BLOB store namespace"),
            ("str", 9, "String utilities namespace"),
            ("time", 9, "Clock, UTC ISO timestamp & sleep namespace"),
            ("crypto", 9, "SHA-256, constant-time equality, RNG hex & UUID v4 namespace"),
            ("io", 9, "Stderr & stdin namespace"),
            ("os", 9, "Process args, exit, pid, chmod & signals namespace"),
            ("proc", 9, "Subprocess execution namespace"),
            ("unix", 9, "Unix domain sockets namespace"),
            ("ffi", 9, "C-ABI FFI pointer and callback namespace"),
        ] {
            if seen.insert(kw.to_string()) {
                items.push(json!({ "label": kw, "kind": kind, "detail": detail }));
            }
        }

        if let (_, Ok(checked)) = self.analyze_uri(uri) {
            for sig in checked.functions.values() {
                if !sig.name.contains("::") && seen.insert(sig.name.clone()) {
                    items.push(json!({ "label": sig.name, "kind": 3, "detail": "user function" }));
                }
            }
            for sch in checked.schemas.values() {
                if seen.insert(sch.name.clone()) {
                    items.push(json!({ "label": sch.name, "kind": 22, "detail": "user schema" }));
                }
            }
            for en in checked.enums.values() {
                if seen.insert(en.name.clone()) {
                    items.push(json!({ "label": en.name, "kind": 13, "detail": "user enum" }));
                }
            }
        }
        Value::Array(items)
    }

    fn parse_doc_ast(&self, uri: &str, text: &str) -> Option<(SourceFile, Program)> {
        let doc_src = SourceFile::new(uri, text);
        let tokens = lex(&doc_src).ok()?;
        let prog = parse(&doc_src, &tokens).ok()?;
        Some((doc_src, prog))
    }

    fn resolve_top_level_kind(&self, origin_uri: &str, name: &str) -> Option<TopSymbolKind> {
        for (uri, text) in self.discover_workspace_files(origin_uri) {
            let Some((_, prog)) = self.parse_doc_ast(&uri, &text) else {
                continue;
            };
            let idx = index_program(&prog);
            if let Some((_, kind, _)) = idx.top_decls.iter().find(|(n, _, _)| n == name) {
                return Some(*kind);
            }
        }
        None
    }

    fn find_target_in_doc(
        &self,
        uri: &str,
        line0: usize,
        char0: usize,
    ) -> Option<(SourceFile, Value, RenameTarget)> {
        let doc_text = self.text_for_uri(uri)?;
        let (doc_src, prog) = self.parse_doc_ast(uri, &doc_text)?;
        let line1 = line0 + 1;
        let line_str = doc_src.line_text(line1)?;
        let (ident, start_col) = ident_at_col(line_str, char0 + 1)?;
        if is_keyword_or_primitive(&ident)
            || is_builtin_namespace(&ident)
            || is_builtin_fn_name(&ident)
        {
            return None;
        }
        if namespace_prefix_before(line_str, start_col).is_some() {
            return None;
        }

        let idx = index_program(&prog);

        // Local declaration or reference takes precedence (handles shadowing).
        let local_match = idx
            .local_defs
            .iter()
            .find(|(sp, _, _)| sp.line == line1 && sp.col == start_col)
            .map(|(sp, name, info)| (*sp, name.clone(), *info))
            .or_else(|| {
                idx.local_refs
                    .iter()
                    .find(|(sp, _, _)| sp.line == line1 && sp.col == start_col)
                    .map(|(sp, name, info)| (*sp, name.clone(), *info))
            });

        if let Some((cursor_span, name, info)) = local_match {
            let mut occs = Vec::new();
            for (sp, _, dinfo) in &idx.local_defs {
                if dinfo.def_span == info.def_span {
                    occs.push(*sp);
                }
            }
            for (sp, _, rinfo) in &idx.local_refs {
                if rinfo.def_span == info.def_span && !occs.contains(sp) {
                    occs.push(*sp);
                }
            }
            let cursor_range = span_to_exact_lsp_range(&doc_src, cursor_span);
            return Some((
                doc_src,
                cursor_range,
                RenameTarget::Local {
                    uri: uri.to_string(),
                    name,
                    def_span: info.def_span,
                    occurrences: occs,
                },
            ));
        }

        // Top-level declaration or unshadowed reference across workspace/imports.
        if let Some((_, kind, decl_span)) = idx
            .top_decls
            .iter()
            .find(|(_, _, sp)| sp.line == line1 && sp.col == start_col)
        {
            let cursor_range = span_to_exact_lsp_range(&doc_src, *decl_span);
            return Some((
                doc_src,
                cursor_range,
                RenameTarget::TopLevel {
                    name: ident,
                    kind: *kind,
                },
            ));
        }

        if let Some((_, ref_span)) = idx
            .named_type_refs
            .iter()
            .find(|(_, sp)| sp.line == line1 && sp.col == start_col)
        {
            if let Some(kind) = self.resolve_top_level_kind(uri, &ident) {
                let cursor_range = span_to_exact_lsp_range(&doc_src, *ref_span);
                return Some((
                    doc_src,
                    cursor_range,
                    RenameTarget::TopLevel { name: ident, kind },
                ));
            }
        }

        if let Some((_, ref_span)) = idx
            .unshadowed_idents
            .iter()
            .find(|(_, sp)| sp.line == line1 && sp.col == start_col)
        {
            if let Some(kind) = self.resolve_top_level_kind(uri, &ident) {
                let cursor_range = span_to_exact_lsp_range(&doc_src, *ref_span);
                return Some((
                    doc_src,
                    cursor_range,
                    RenameTarget::TopLevel { name: ident, kind },
                ));
            }
        }

        None
    }

    fn collect_top_level_occurrences(
        &self,
        origin_uri: &str,
        name: &str,
        kind: TopSymbolKind,
    ) -> Vec<(String, Value, bool)> {
        let mut results = Vec::new();
        let mut seen = HashSet::new();

        for (uri, text) in self.discover_workspace_files(origin_uri) {
            let Some((doc_src, prog)) = self.parse_doc_ast(&uri, &text) else {
                continue;
            };
            let idx = index_program(&prog);
            for (n, k, sp) in &idx.top_decls {
                if n == name && *k == kind {
                    let range = span_to_exact_lsp_range(&doc_src, *sp);
                    if seen.insert((uri.clone(), sp.line, sp.col, true)) {
                        results.push((uri.clone(), range, true));
                    }
                }
            }
            if kind == TopSymbolKind::Schema || kind == TopSymbolKind::Enum {
                for (n, sp) in &idx.named_type_refs {
                    if n == name && seen.insert((uri.clone(), sp.line, sp.col, false)) {
                        let range = span_to_exact_lsp_range(&doc_src, *sp);
                        results.push((uri.clone(), range, false));
                    }
                }
            }
            for (n, sp) in &idx.unshadowed_idents {
                if n == name && seen.insert((uri.clone(), sp.line, sp.col, false)) {
                    let range = span_to_exact_lsp_range(&doc_src, *sp);
                    results.push((uri.clone(), range, false));
                }
            }
        }
        results
    }

    fn handle_references(&self, params: &Value) -> Value {
        let Some(uri) = params.pointer("/textDocument/uri").and_then(|v| v.as_str()) else {
            return json!([]);
        };
        let Some(line0) = params.pointer("/position/line").and_then(|v| v.as_u64()) else {
            return json!([]);
        };
        let Some(char0) = params.pointer("/position/character").and_then(|v| v.as_u64()) else {
            return json!([]);
        };
        let include_decl = params
            .pointer("/context/includeDeclaration")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);

        let Some((doc_src, _, target)) =
            self.find_target_in_doc(uri, line0 as usize, char0 as usize)
        else {
            return json!([]);
        };

        let locs: Vec<Value> = match target {
            RenameTarget::Local {
                uri,
                def_span,
                occurrences,
                ..
            } => occurrences
                .into_iter()
                .filter(|sp| include_decl || *sp != def_span)
                .map(|sp| {
                    json!({
                        "uri": uri,
                        "range": span_to_exact_lsp_range(&doc_src, sp),
                    })
                })
                .collect(),
            RenameTarget::TopLevel { name, kind } => self
                .collect_top_level_occurrences(uri, &name, kind)
                .into_iter()
                .filter(|(_, _, is_decl)| include_decl || !*is_decl)
                .map(|(u, range, _)| json!({ "uri": u, "range": range }))
                .collect(),
        };
        Value::Array(locs)
    }

    fn handle_prepare_rename(&self, params: &Value) -> Value {
        let Some(uri) = params.pointer("/textDocument/uri").and_then(|v| v.as_str()) else {
            return Value::Null;
        };
        let Some(line0) = params.pointer("/position/line").and_then(|v| v.as_u64()) else {
            return Value::Null;
        };
        let Some(char0) = params.pointer("/position/character").and_then(|v| v.as_u64()) else {
            return Value::Null;
        };
        let Some((_, range, target)) =
            self.find_target_in_doc(uri, line0 as usize, char0 as usize)
        else {
            return Value::Null;
        };
        let name = match target {
            RenameTarget::Local { name, .. } | RenameTarget::TopLevel { name, .. } => name,
        };
        json!({
            "range": range,
            "placeholder": name,
        })
    }

    fn handle_rename(&self, params: &Value) -> Result<Value, (i64, String)> {
        let Some(new_name) = params.get("newName").and_then(|v| v.as_str()) else {
            return Err((-32602, "missing newName parameter".to_string()));
        };
        if !is_valid_mora_ident(new_name) {
            return Err((
                -32602,
                format!("invalid or reserved Mora identifier '{}'", new_name),
            ));
        }
        let Some(uri) = params.pointer("/textDocument/uri").and_then(|v| v.as_str()) else {
            return Ok(Value::Null);
        };
        let Some(line0) = params.pointer("/position/line").and_then(|v| v.as_u64()) else {
            return Ok(Value::Null);
        };
        let Some(char0) = params.pointer("/position/character").and_then(|v| v.as_u64()) else {
            return Ok(Value::Null);
        };
        let Some((doc_src, _, target)) =
            self.find_target_in_doc(uri, line0 as usize, char0 as usize)
        else {
            return Ok(Value::Null);
        };

        let mut changes: HashMap<String, Vec<Value>> = HashMap::new();
        match target {
            RenameTarget::Local {
                uri, occurrences, ..
            } => {
                let edits: Vec<Value> = occurrences
                    .into_iter()
                    .map(|sp| {
                        json!({
                            "range": span_to_exact_lsp_range(&doc_src, sp),
                            "newText": new_name,
                        })
                    })
                    .collect();
                changes.insert(uri, edits);
            }
            RenameTarget::TopLevel { name, kind } => {
                for (u, range, _) in self.collect_top_level_occurrences(uri, &name, kind) {
                    changes.entry(u).or_default().push(json!({
                        "range": range,
                        "newText": new_name,
                    }));
                }
            }
        }

        for edits in changes.values_mut() {
            edits.sort_by(|a, b| {
                let al = a["range"]["start"]["line"].as_u64().unwrap_or(0);
                let ac = a["range"]["start"]["character"].as_u64().unwrap_or(0);
                let bl = b["range"]["start"]["line"].as_u64().unwrap_or(0);
                let bc = b["range"]["start"]["character"].as_u64().unwrap_or(0);
                al.cmp(&bl).then(ac.cmp(&bc))
            });
        }

        let mut map = serde_json::Map::new();
        let mut keys: Vec<String> = changes.keys().cloned().collect();
        keys.sort();
        for k in keys {
            if let Some(edits) = changes.remove(&k) {
                map.insert(k, Value::Array(edits));
            }
        }
        Ok(json!({ "changes": Value::Object(map) }))
    }

    fn handle_workspace_symbol(&self, params: &Value) -> Value {
        let query = params
            .get("query")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_lowercase();
        let origin_uri = self.docs.keys().next().map(String::as_str).unwrap_or("");
        let mut symbols = Vec::new();
        for (uri, text) in self.discover_workspace_files(origin_uri) {
            let Some((doc_src, prog)) = self.parse_doc_ast(&uri, &text) else {
                continue;
            };
            for item in &prog.items {
                let (name, kind, span) = match item {
                    Item::Fn(f) => (f.name.clone(), 12, f.name_span),
                    Item::ExternFn(ef) => (ef.name.clone(), 12, ef.name_span),
                    Item::Schema(s) => (s.name.clone(), 23, s.name_span),
                    Item::Enum(e) => (e.name.clone(), 10, e.name_span),
                    Item::Trait(tr) => (tr.name.clone(), 11, tr.name_span),
                    Item::Test(t) => (format!("test \"{}\"", t.name), 12, t.name_span),
                    Item::Impl(imp) => (format!("impl {}", imp.target), 23, imp.target_span),
                    Item::Import(_) => continue,
                };
                if !query.is_empty() && !name.to_lowercase().contains(&query) {
                    continue;
                }
                symbols.push(json!({
                    "name": name,
                    "kind": kind,
                    "location": {
                        "uri": uri,
                        "range": span_to_exact_lsp_range(&doc_src, span),
                    }
                }));
            }
        }
        Value::Array(symbols)
    }

}

pub fn serve_lsp<R: BufRead, W: Write>(mut reader: R, mut writer: W) -> io::Result<i32> {
    let mut server = LspServer::new();
    let mut exit_code = 1;

    while let Some(msg) = read_lsp_message(&mut reader)? {
        let id = msg.get("id").cloned();
        let method = msg
            .get("method")
            .and_then(|m| m.as_str())
            .unwrap_or("")
            .to_string();
        let params = msg.get("params").cloned().unwrap_or(Value::Null);

        match method.as_str() {
            "initialize" => {
                server.set_workspace_roots_from_init(&params);
                if let Some(req_id) = id {
                    let result = json!({
                        "capabilities": {
                            "textDocumentSync": 1,
                            "hoverProvider": true,
                            "definitionProvider": true,
                            "referencesProvider": true,
                            "renameProvider": {
                                "prepareProvider": true
                            },
                            "documentFormattingProvider": true,
                            "documentSymbolProvider": true,
                            "workspaceSymbolProvider": true,
                            "codeActionProvider": {
                                "codeActionKinds": ["quickfix"]
                            },
                            "semanticTokensProvider": {
                                "legend": {
                                    "tokenTypes": SEMANTIC_TOKEN_TYPES,
                                    "tokenModifiers": SEMANTIC_TOKEN_MODIFIERS
                                },
                                "full": true
                            },
                            "completionProvider": {
                                "triggerCharacters": ["."]
                            }
                        },
                        "serverInfo": {
                            "name": "mora-lsp",
                            "version": env!("CARGO_PKG_VERSION")
                        }
                    });
                    write_lsp_message(
                        &mut writer,
                        &json!({ "jsonrpc": "2.0", "id": req_id, "result": result }),
                    )?;
                }
            }
            "initialized" => {}
            "textDocument/didOpen" => {
                if let (Some(uri), Some(text)) = (
                    params.pointer("/textDocument/uri").and_then(|v| v.as_str()),
                    params.pointer("/textDocument/text").and_then(|v| v.as_str()),
                ) {
                    server.docs.insert(uri.to_string(), text.to_string());
                    let diags = match server.analyze_uri(uri).1 {
                        Ok(_) => Vec::new(),
                        Err(d) => d,
                    };
                    server.publish_diagnostics(&mut writer, uri, &diags)?;
                }
            }
            "textDocument/didChange" => {
                if let Some(uri) = params.pointer("/textDocument/uri").and_then(|v| v.as_str()) {
                    if let Some(changes) = params
                        .pointer("/contentChanges")
                        .and_then(|v| v.as_array())
                    {
                        if let Some(last) = changes.last() {
                            if let Some(text) = last.get("text").and_then(|v| v.as_str()) {
                                server.docs.insert(uri.to_string(), text.to_string());
                                let diags = match server.analyze_uri(uri).1 {
                                    Ok(_) => Vec::new(),
                                    Err(d) => d,
                                };
                                server.publish_diagnostics(&mut writer, uri, &diags)?;
                            }
                        }
                    }
                }
            }
            "textDocument/didSave" => {
                if let Some(uri) = params.pointer("/textDocument/uri").and_then(|v| v.as_str()) {
                    if let Some(text) = params.get("text").and_then(|v| v.as_str()) {
                        server.docs.insert(uri.to_string(), text.to_string());
                    }
                    let diags = match server.analyze_uri(uri).1 {
                        Ok(_) => Vec::new(),
                        Err(d) => d,
                    };
                    server.publish_diagnostics(&mut writer, uri, &diags)?;
                }
            }
            "textDocument/didClose" => {
                if let Some(uri) = params.pointer("/textDocument/uri").and_then(|v| v.as_str()) {
                    server.docs.remove(uri);
                    server.publish_diagnostics(&mut writer, uri, &[])?;
                }
            }
            "textDocument/hover" => {
                if let Some(req_id) = id {
                    let result = server.handle_hover(&params);
                    write_lsp_message(
                        &mut writer,
                        &json!({ "jsonrpc": "2.0", "id": req_id, "result": result }),
                    )?;
                }
            }
            "textDocument/definition" => {
                if let Some(req_id) = id {
                    let result = server.handle_definition(&params);
                    write_lsp_message(
                        &mut writer,
                        &json!({ "jsonrpc": "2.0", "id": req_id, "result": result }),
                    )?;
                }
            }
            "textDocument/formatting" => {
                if let Some(req_id) = id {
                    let result = server.handle_formatting(&params);
                    write_lsp_message(
                        &mut writer,
                        &json!({ "jsonrpc": "2.0", "id": req_id, "result": result }),
                    )?;
                }
            }
            "textDocument/documentSymbol" => {
                if let Some(req_id) = id {
                    let result = server.handle_document_symbol(&params);
                    write_lsp_message(
                        &mut writer,
                        &json!({ "jsonrpc": "2.0", "id": req_id, "result": result }),
                    )?;
                }
            }
            "textDocument/completion" => {
                if let Some(req_id) = id {
                    let result = server.handle_completion(&params);
                    write_lsp_message(
                        &mut writer,
                        &json!({ "jsonrpc": "2.0", "id": req_id, "result": result }),
                    )?;
                }
            }
            "textDocument/references" => {
                if let Some(req_id) = id {
                    let result = server.handle_references(&params);
                    write_lsp_message(
                        &mut writer,
                        &json!({ "jsonrpc": "2.0", "id": req_id, "result": result }),
                    )?;
                }
            }
            "textDocument/prepareRename" => {
                if let Some(req_id) = id {
                    let result = server.handle_prepare_rename(&params);
                    write_lsp_message(
                        &mut writer,
                        &json!({ "jsonrpc": "2.0", "id": req_id, "result": result }),
                    )?;
                }
            }
            "textDocument/rename" => {
                if let Some(req_id) = id {
                    let resp = match server.handle_rename(&params) {
                        Ok(result) => json!({ "jsonrpc": "2.0", "id": req_id, "result": result }),
                        Err((code, message)) => json!({
                            "jsonrpc": "2.0",
                            "id": req_id,
                            "error": { "code": code, "message": message }
                        }),
                    };
                    write_lsp_message(&mut writer, &resp)?;
                }
            }
            "workspace/symbol" => {
                if let Some(req_id) = id {
                    let result = server.handle_workspace_symbol(&params);
                    write_lsp_message(
                        &mut writer,
                        &json!({ "jsonrpc": "2.0", "id": req_id, "result": result }),
                    )?;
                }
            }
            "textDocument/codeAction" => {
                if let Some(req_id) = id {
                    let result = server.handle_code_action(&params);
                    write_lsp_message(
                        &mut writer,
                        &json!({ "jsonrpc": "2.0", "id": req_id, "result": result }),
                    )?;
                }
            }
            "textDocument/semanticTokens/full" => {
                if let Some(req_id) = id {
                    let result = server.handle_semantic_tokens_full(&params);
                    write_lsp_message(
                        &mut writer,
                        &json!({ "jsonrpc": "2.0", "id": req_id, "result": result }),
                    )?;
                }
            }
            "shutdown" => {
                server.shutdown_requested = true;
                if let Some(req_id) = id {
                    write_lsp_message(
                        &mut writer,
                        &json!({ "jsonrpc": "2.0", "id": req_id, "result": Value::Null }),
                    )?;
                }
            }
            "exit" => {
                exit_code = if server.shutdown_requested { 0 } else { 1 };
                break;
            }
            _ => {
                if let Some(req_id) = id {
                    write_lsp_message(
                        &mut writer,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": req_id,
                            "error": {
                                "code": -32601,
                                "message": format!("Method not found: {}", method)
                            }
                        }),
                    )?;
                }
            }
        }
    }

    Ok(exit_code)
}

pub fn run_lsp_stdio() -> i32 {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let reader = io::BufReader::new(stdin.lock());
    let writer = io::BufWriter::new(stdout.lock());
    match serve_lsp(reader, writer) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("mora-lsp IO error: {}", e);
            1
        }
    }
}

