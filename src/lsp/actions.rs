// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::HashSet;

use serde_json::{json, Value};

use crate::ast::{
    AssignTarget, BinaryOp, Block, DimAnn, ElseBranch, Expr, ExprKind, Item, MatchArmBody,
    SelectSource, Stmt, TypeAnn,
};
use crate::span::Span;

use super::protocol::{
    byte_offset_to_lsp_pos, byte_range_to_lsp_range, compute_line_starts, diag_matches_uri,
    diagnostic_to_lsp, uri_to_path,
};
use super::LspServer;

pub(super) fn extract_f32_shapes(msg: &str) -> Vec<Vec<String>> {
    let mut shapes = Vec::new();
    let mut rest = msg;
    while let Some(pos) = rest.find("f32[") {
        let after = &rest[pos + 4..];
        let Some(end) = after.find(']') else {
            break;
        };
        let dims: Vec<String> = after[..end]
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        shapes.push(dims);
        rest = &after[end + 1..];
    }
    shapes
}

pub(super) fn extract_vs_pair(msg: &str) -> Option<(String, String)> {
    let vs_pos = msg.find(" vs ")?;
    let before = &msg[..vs_pos];
    let after = &msg[vs_pos + 4..];
    let a_end = before.rfind('\'')?;
    let a_start = before[..a_end].rfind('\'')? + 1;
    let b_start = after.find('\'')? + 1;
    let b_end = after[b_start..].find('\'')? + b_start;
    Some((before[a_start..a_end].to_string(), after[b_start..b_end].to_string()))
}

pub(super) fn extract_immutable_var_name(msg: &str) -> Option<String> {
    let start = msg.find('\'')? + 1;
    let end = msg[start..].find('\'')? + start;
    Some(msg[start..end].to_string())
}

pub(super) fn span_contains_line(span: Span, line1: usize) -> bool {
    span.line == line1
}

pub(super) fn is_transpose_call(expr: &Expr) -> bool {
    matches!(
        &expr.kind,
        ExprKind::Call { callee, .. }
            if matches!(&callee.kind, ExprKind::Ident(n) if n == "transpose")
    )
}

pub(super) fn tensor_ctor_parts(expr: &Expr) -> Option<(&str, &[Expr])> {
    if let ExprKind::Call { callee, args, .. } = &expr.kind {
        if let ExprKind::Ident(n) = &callee.kind {
            if matches!(n.as_str(), "zeros" | "ones" | "rand") {
                return Some((n.as_str(), args.as_slice()));
            }
        }
    }
    None
}

pub(super) fn walk_stmts_collect<'a>(block: &'a Block, out: &mut Vec<&'a Stmt>) {
    for stmt in &block.stmts {
        out.push(stmt);
        match stmt {
            Stmt::If {
                then_block,
                else_branch,
                ..
            } => {
                walk_stmts_collect(then_block, out);
                if let Some(eb) = else_branch {
                    match eb {
                        ElseBranch::Block(b) => walk_stmts_collect(b, out),
                        ElseBranch::If(nested) => walk_stmt_collect(nested, out),
                    }
                }
            }
            Stmt::ForIn { body, .. } | Stmt::ForRange { body, .. } | Stmt::While { body, .. } => {
                walk_stmts_collect(body, out);
            }
            Stmt::TryCatch {
                try_block,
                catch_block,
                ..
            } => {
                walk_stmts_collect(try_block, out);
                walk_stmts_collect(catch_block, out);
            }
            Stmt::Defer { body, .. } => {
                walk_stmts_collect(body, out);
            }
            _ => {}
        }
    }
}

pub(super) fn walk_stmt_collect<'a>(stmt: &'a Stmt, out: &mut Vec<&'a Stmt>) {
    out.push(stmt);
    if let Stmt::If {
        then_block,
        else_branch,
        ..
    } = stmt
    {
        walk_stmts_collect(then_block, out);
        if let Some(eb) = else_branch {
            match eb {
                ElseBranch::Block(b) => walk_stmts_collect(b, out),
                ElseBranch::If(nested) => walk_stmt_collect(nested, out),
            }
        }
    }
}

pub(super) fn walk_exprs_collect<'a>(expr: &'a Expr, out: &mut Vec<&'a Expr>) {
    out.push(expr);
    match &expr.kind {
        ExprKind::ListLit(items) => {
            for it in items {
                walk_exprs_collect(it, out);
            }
        }
        ExprKind::MapLit(entries) => {
            for (k, v) in entries {
                walk_exprs_collect(k, out);
                walk_exprs_collect(v, out);
            }
        }
        ExprKind::StructLit { fields, .. } => {
            for (_, _, fe) in fields {
                walk_exprs_collect(fe, out);
            }
        }
        ExprKind::Unary { expr: inner, .. }
        | ExprKind::Spawn(inner)
        | ExprKind::TryOp(inner) => {
            walk_exprs_collect(inner, out);
        }
        ExprKind::Binary { left, right, .. } => {
            walk_exprs_collect(left, out);
            walk_exprs_collect(right, out);
        }
        ExprKind::Call { callee, args, .. } => {
            walk_exprs_collect(callee, out);
            for a in args {
                walk_exprs_collect(a, out);
            }
        }
        ExprKind::Field { object, .. } => walk_exprs_collect(object, out),
        ExprKind::Index { object, index } => {
            walk_exprs_collect(object, out);
            walk_exprs_collect(index, out);
        }
        ExprKind::EnumCtor { args, .. } => {
            for a in args {
                walk_exprs_collect(a, out);
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            walk_exprs_collect(scrutinee, out);
            for arm in arms {
                match &arm.body {
                    MatchArmBody::Expr(e) => walk_exprs_collect(e, out),
                    MatchArmBody::Block(b) => {
                        for st in &b.stmts {
                            collect_all_exprs_in_stmt(st, out);
                        }
                    }
                }
            }
        }
        ExprKind::Select { arms } => {
            for arm in arms {
                match &arm.source {
                    SelectSource::ChanRecv(e)
                    | SelectSource::ReadLine(e)
                    | SelectSource::ChildStderr(e)
                    | SelectSource::UnixAccept(e)
                    | SelectSource::Timeout(e) => walk_exprs_collect(e, out),
                    SelectSource::Default(_) => {}
                }
                match &arm.body {
                    MatchArmBody::Expr(e) => walk_exprs_collect(e, out),
                    MatchArmBody::Block(b) => {
                        for st in &b.stmts {
                            collect_all_exprs_in_stmt(st, out);
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

pub(super) fn collect_all_exprs_in_stmt<'a>(stmt: &'a Stmt, out: &mut Vec<&'a Expr>) {
    match stmt {
        Stmt::Let { value, .. } => walk_exprs_collect(value, out),
        Stmt::Assign { target, value, .. } => {
            match target {
                AssignTarget::Index { object, index, .. } => {
                    walk_exprs_collect(object, out);
                    walk_exprs_collect(index, out);
                }
                AssignTarget::Field { object, .. } => walk_exprs_collect(object, out),
                AssignTarget::Var { .. } => {}
            }
            walk_exprs_collect(value, out);
        }
        Stmt::If { cond, .. } | Stmt::While { cond, .. } => walk_exprs_collect(cond, out),
        Stmt::ForIn { iter, .. } => walk_exprs_collect(iter, out),
        Stmt::ForRange { start, end, .. } => {
            walk_exprs_collect(start, out);
            walk_exprs_collect(end, out);
        }
        Stmt::Return(Some(e), _) | Stmt::ExprStmt(e, _) => walk_exprs_collect(e, out),
        _ => {}
    }
}

pub(super) fn infer_e0304_shape(value: &Expr) -> String {
    if let ExprKind::Call { callee, args, .. } = &value.kind {
        match &callee.kind {
            ExprKind::Field { object, field, .. } => {
                if let ExprKind::Ident(ns) = &object.kind {
                    match (ns.as_str(), field.as_str()) {
                        ("llm", "embed") => return "f32[?N, 1536]".to_string(),
                        ("llm", "embed_one") => return "f32[1536]".to_string(),
                        ("db", "load_vecs") | ("db", "load_vecs_by_keys") => return "f32[?N, ?D]".to_string(),
                        ("db", "get_vec") => return "f32[?D]".to_string(),
                        ("gguf", "load") => return "f32[?N, ?D]".to_string(),
                        _ => {}
                    }
                }
            }
            ExprKind::Ident(name) if matches!(name.as_str(), "zeros" | "ones" | "rand") => {
                let mut dims = Vec::with_capacity(args.len());
                let mut sym_idx = 0usize;
                for arg in args {
                    if let ExprKind::IntLit(n) = arg.kind {
                        if n > 0 {
                            dims.push(n.to_string());
                            continue;
                        }
                    }
                    let placeholder = match sym_idx {
                        0 => "?N".to_string(),
                        1 => "?D".to_string(),
                        k => format!("?D{}", k),
                    };
                    sym_idx += 1;
                    dims.push(placeholder);
                }
                if !dims.is_empty() {
                    return format!("f32[{}]", dims.join(", "));
                }
            }
            _ => {}
        }
    }
    "f32[?N, 1536]".to_string()
}

fn collect_dim_ann_matches(
    d: &DimAnn,
    is_runtime: bool,
    old_name: &str,
    out: &mut Vec<Span>,
) {
    match (is_runtime, d) {
        (false, DimAnn::Sym(s, sp)) if s == old_name => out.push(*sp),
        (true, DimAnn::Runtime(s, sp)) if s == old_name => out.push(*sp),
        (_, DimAnn::BinOp { lhs, rhs, .. }) => {
            collect_dim_ann_matches(lhs, is_runtime, old_name, out);
            collect_dim_ann_matches(rhs, is_runtime, old_name, out);
        }
        _ => {}
    }
}

pub(super) fn collect_matching_dim_anns(
    ty: &TypeAnn,
    is_runtime: bool,
    old_name: &str,
    out: &mut Vec<Span>,
) {
    match ty {
        TypeAnn::List(inner, _)
        | TypeAnn::Task(inner, _)
        | TypeAnn::Chan(inner, _)
        | TypeAnn::Mutex(inner, _)
        | TypeAnn::RwLock(inner, _)
        | TypeAnn::Calibrated(inner, _)
        | TypeAnn::Option(inner, _) => {
            collect_matching_dim_anns(inner, is_runtime, old_name, out);
        }
        TypeAnn::Map(k, v, _) | TypeAnn::Result(k, v, _) => {
            collect_matching_dim_anns(k, is_runtime, old_name, out);
            collect_matching_dim_anns(v, is_runtime, old_name, out);
        }
        TypeAnn::Tensor(dims, _) => {
            for d in dims {
                collect_dim_ann_matches(d, is_runtime, old_name, out);
            }
        }
        _ => {}
    }
}

pub(super) fn span_line_range(doc_text: &str, starts: &[usize], span: Span) -> (usize, usize) {
    let sl = span.line;
    if span.end > span.start && span.end <= doc_text.len() {
        let (el0, _) = byte_offset_to_lsp_pos(doc_text, starts, span.end);
        (sl, (el0 as usize + 1).max(sl))
    } else {
        (sl, sl)
    }
}


impl LspServer {
    pub(super) fn handle_code_action(&self, params: &Value) -> Value {
        let Some(uri) = params.pointer("/textDocument/uri").and_then(|v| v.as_str()) else {
            return json!([]);
        };
        let Some(doc_text) = self.text_for_uri(uri) else {
            return json!([]);
        };
        let (_doc_src, prog) = match self.parse_doc_ast(uri, &doc_text) {
            Some(pair) => pair,
            None => return json!([]),
        };
        let starts = compute_line_starts(&doc_text);
        let req_start_line1 = params
            .pointer("/range/start/line")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize
            + 1;
        let req_end_line1 = params
            .pointer("/range/end/line")
            .and_then(|v| v.as_u64())
            .unwrap_or(req_start_line1 as u64 - 1) as usize
            + 1;

        let mut diags_in_scope: Vec<(String, String, usize, Value)> = Vec::new();
        if let Some(ctx_diags) = params.pointer("/context/diagnostics").and_then(|v| v.as_array()) {
            for d in ctx_diags {
                let code = match d.get("code") {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Object(obj)) => obj
                        .get("value")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    _ => String::new(),
                };
                let msg = d
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let d_line1 = d
                    .pointer("/range/start/line")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as usize
                    + 1;
                diags_in_scope.push((code, msg, d_line1, d.clone()));
            }
        }

        if diags_in_scope.is_empty() {
            let uri_path = uri_to_path(uri);
            if let (_, Err(errs)) = self.analyze_uri(uri) {
                for d in errs {
                    if !diag_matches_uri(&d.file, uri, uri_path.as_deref()) {
                        continue;
                    }
                    if d.line < req_start_line1 || d.line > req_end_line1 {
                        continue;
                    }
                    let lsp_diag = diagnostic_to_lsp(&d, uri_path.as_deref(), uri);
                    diags_in_scope.push((d.code, d.message, d.line, lsp_diag));
                }
            }
        }

        let mut all_stmts: Vec<&Stmt> = Vec::new();
        for item in &prog.items {
            match item {
                Item::Fn(f) => walk_stmts_collect(&f.body, &mut all_stmts),
                Item::Impl(imp) => {
                    for m in &imp.methods {
                        walk_stmts_collect(&m.func.body, &mut all_stmts);
                    }
                }
                Item::Test(t) => walk_stmts_collect(&t.body, &mut all_stmts),
                _ => {}
            }
        }
        let mut all_exprs: Vec<&Expr> = Vec::new();
        for stmt in &all_stmts {
            collect_all_exprs_in_stmt(stmt, &mut all_exprs);
        }

        let make_action = |title: String,
                           edits: Vec<Value>,
                           diag: &Value,
                           preferred: bool|
         -> Value {
            let mut obj = json!({
                "title": title,
                "kind": "quickfix",
                "diagnostics": [diag.clone()],
                "edit": {
                    "changes": {
                        uri: edits
                    }
                }
            });
            if preferred {
                obj["isPreferred"] = json!(true);
            }
            obj
        };

        let mut actions = Vec::new();
        let mut seen_titles = HashSet::new();

        for (code, msg, diag_line1, lsp_diag) in &diags_in_scope {
            match code.as_str() {
                "E0301" => {
                    let shapes = extract_f32_shapes(msg);
                    let expr = all_exprs
                        .iter()
                        .copied()
                        .filter(|e| {
                            matches!(&e.kind, ExprKind::Binary { op: BinaryOp::MatMul, .. })
                                && span_contains_line(e.span, *diag_line1)
                        })
                        .min_by_key(|e| e.span.end.saturating_sub(e.span.start));
                    if let Some(Expr {
                        kind: ExprKind::Binary { left, right, .. },
                        ..
                    }) = expr
                    {
                        if shapes.len() >= 2 && shapes[0].len() == 2 && shapes[1].len() == 2 {
                            let l0 = &shapes[0][0];
                            let l1 = &shapes[0][1];
                            let r0 = &shapes[1][0];
                            let r1 = &shapes[1][1];
                            if l1 == r1 && !is_transpose_call(right) {
                                if let Some(r_txt) = doc_text.get(right.span.start..right.span.end) {
                                    let title = "Wrap right-hand operand in transpose(...)".to_string();
                                    if seen_titles.insert((title.clone(), *diag_line1)) {
                                        let edit = json!({
                                            "range": byte_range_to_lsp_range(&doc_text, &starts, right.span.start, right.span.end),
                                            "newText": format!("transpose({})", r_txt),
                                        });
                                        actions.push(make_action(title, vec![edit], lsp_diag, true));
                                    }
                                }
                            }
                            if l0 == r0 && !is_transpose_call(left) {
                                if let Some(l_txt) = doc_text.get(left.span.start..left.span.end) {
                                    let title = "Wrap left-hand operand in transpose(...)".to_string();
                                    if seen_titles.insert((title.clone(), *diag_line1)) {
                                        let edit = json!({
                                            "range": byte_range_to_lsp_range(&doc_text, &starts, left.span.start, left.span.end),
                                            "newText": format!("transpose({})", l_txt),
                                        });
                                        actions.push(make_action(title, vec![edit], lsp_diag, l1 != r1));
                                    }
                                }
                            }
                            if let Some((_, r_args)) = tensor_ctor_parts(right) {
                                if r_args.len() == 2 && l1.parse::<usize>().is_ok() {
                                    let title = format!(
                                        "Change right-hand first dimension from {} to {}",
                                        r0, l1
                                    );
                                    if seen_titles.insert((title.clone(), *diag_line1)) {
                                        let edit = json!({
                                            "range": byte_range_to_lsp_range(&doc_text, &starts, r_args[0].span.start, r_args[0].span.end),
                                            "newText": l1,
                                        });
                                        actions.push(make_action(title, vec![edit], lsp_diag, l1 != r1));
                                    }
                                }
                            }
                            if let Some((_, l_args)) = tensor_ctor_parts(left) {
                                if l_args.len() == 2 && r0.parse::<usize>().is_ok() {
                                    let title = format!(
                                        "Change left-hand second dimension from {} to {}",
                                        l1, r0
                                    );
                                    if seen_titles.insert((title.clone(), *diag_line1)) {
                                        let edit = json!({
                                            "range": byte_range_to_lsp_range(&doc_text, &starts, l_args[1].span.start, l_args[1].span.end),
                                            "newText": r0,
                                        });
                                        actions.push(make_action(title, vec![edit], lsp_diag, false));
                                    }
                                }
                            }
                        }
                    } else if shapes.len() >= 2 && shapes[0].len() == 2 && shapes[1].len() == 2 {
                        // Call-site parameter mismatch: wrap matching transposed argument expression.
                        let p0 = &shapes[0][0];
                        let p1 = &shapes[0][1];
                        let a0 = &shapes[1][0];
                        let a1 = &shapes[1][1];
                        if p0 == a1 && p1 == a0 {
                            for e in all_exprs.iter().copied() {
                                if let ExprKind::Call { args, .. } = &e.kind {
                                    if !span_contains_line(e.span, *diag_line1) {
                                        continue;
                                    }
                                    for arg in args {
                                        if !is_transpose_call(arg) {
                                            if let Some(a_txt) =
                                                doc_text.get(arg.span.start..arg.span.end)
                                            {
                                                let title = format!(
                                                    "Wrap argument '{}' in transpose(...)",
                                                    a_txt
                                                );
                                                if seen_titles.insert((title.clone(), *diag_line1)) {
                                                    let edit = json!({
                                                        "range": byte_range_to_lsp_range(&doc_text, &starts, arg.span.start, arg.span.end),
                                                        "newText": format!("transpose({})", a_txt),
                                                    });
                                                    actions.push(make_action(title, vec![edit], lsp_diag, true));
                                                    break;
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                "E0302" => {
                    let shapes = extract_f32_shapes(msg);
                    let target_pair = all_exprs
                        .iter()
                        .copied()
                        .filter(|e| span_contains_line(e.span, *diag_line1))
                        .find_map(|e| match &e.kind {
                            ExprKind::Binary {
                                op: BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div,
                                left,
                                right,
                            } => Some((e.span, left.as_ref(), right.as_ref())),
                            ExprKind::Call { callee, args, .. }
                                if args.len() == 2
                                    && matches!(
                                        &callee.kind,
                                        ExprKind::Ident(n) if n == "mse_loss" || n == "cross_entropy"
                                    ) =>
                            {
                                Some((e.span, &args[0], &args[1]))
                            }
                            _ => None,
                        });
                    if let Some((_, _, right)) = target_pair {
                        if shapes.len() >= 2 {
                            let ls = &shapes[0];
                            let rs = &shapes[1];
                            let can_transpose = ls.len() == 2
                                && rs.len() == 2
                                && ls[0] == rs[1]
                                && ls[1] == rs[0]
                                && !is_transpose_call(right);
                            if can_transpose {
                                if let Some(r_txt) = doc_text.get(right.span.start..right.span.end) {
                                    let title = "Transpose right-hand operand: transpose(...)".to_string();
                                    if seen_titles.insert((title.clone(), *diag_line1)) {
                                        let edit = json!({
                                            "range": byte_range_to_lsp_range(&doc_text, &starts, right.span.start, right.span.end),
                                            "newText": format!("transpose({})", r_txt),
                                        });
                                        actions.push(make_action(title, vec![edit], lsp_diag, true));
                                    }
                                }
                            }
                            if let Some((callee_name, r_args)) = tensor_ctor_parts(right) {
                                if let Some(last_arg) = r_args.last() {
                                    if ls.iter().all(|d| d.parse::<usize>().is_ok()) {
                                        let new_dims = ls.join(", ");
                                        let args_start = r_args[0].span.start;
                                        let args_end = last_arg.span.end;
                                        let title = format!(
                                            "Update {}(...) dimensions to ({})",
                                            callee_name, new_dims
                                        );
                                        if seen_titles.insert((title.clone(), *diag_line1)) {
                                            let edit = json!({
                                                "range": byte_range_to_lsp_range(&doc_text, &starts, args_start, args_end),
                                                "newText": new_dims,
                                            });
                                            actions.push(make_action(
                                                title,
                                                vec![edit],
                                                lsp_diag,
                                                !can_transpose,
                                            ));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                "E0303" => {
                    if let Some((dim_a, dim_b)) = extract_vs_pair(msg) {
                        let is_runtime = dim_a.starts_with('?') && dim_b.starts_with('?');
                        let old_clean = dim_b.strip_prefix('?').unwrap_or(&dim_b);
                        for item in &prog.items {
                            if let Item::Fn(f) = item {
                                let (sl, el) = span_line_range(&doc_text, &starts, f.span);
                                if *diag_line1 < sl || *diag_line1 > el {
                                    continue;
                                }
                                let mut match_spans = Vec::new();
                                for p in &f.params {
                                    collect_matching_dim_anns(
                                        &p.ty,
                                        is_runtime,
                                        old_clean,
                                        &mut match_spans,
                                    );
                                }
                                if let Some(rt) = &f.return_type {
                                    collect_matching_dim_anns(
                                        rt,
                                        is_runtime,
                                        old_clean,
                                        &mut match_spans,
                                    );
                                }
                                if !match_spans.is_empty() {
                                    match_spans.sort_by_key(|sp| sp.start);
                                    match_spans.dedup_by_key(|sp| (sp.start, sp.end));
                                    let edits: Vec<Value> = match_spans
                                        .into_iter()
                                        .map(|sp| {
                                            json!({
                                                "range": byte_range_to_lsp_range(&doc_text, &starts, sp.start, sp.end),
                                                "newText": dim_a,
                                            })
                                        })
                                        .collect();
                                    let title = format!(
                                        "Unify symbolic dimension '{}' to '{}' in '{}'",
                                        dim_b, dim_a, f.name
                                    );
                                    if seen_titles.insert((title.clone(), *diag_line1)) {
                                        actions.push(make_action(title, edits, lsp_diag, true));
                                    }
                                }
                                break;
                            }
                        }
                    }
                }
                "E0304" => {
                    for stmt in &all_stmts {
                        if let Stmt::Let {
                            name_span,
                            ty: None,
                            value,
                            span,
                            ..
                        } = stmt
                        {
                            let (sl, el) = span_line_range(&doc_text, &starts, *span);
                            if *diag_line1 < sl || *diag_line1 > el {
                                continue;
                            }
                            let inferred = infer_e0304_shape(value);
                            let title =
                                format!("Add explicit tensor shape annotation ': {}'", inferred);
                            if seen_titles.insert((title.clone(), *diag_line1)) {
                                let edit = json!({
                                    "range": byte_range_to_lsp_range(&doc_text, &starts, name_span.end, name_span.end),
                                    "newText": format!(": {}", inferred),
                                });
                                actions.push(make_action(title, vec![edit], lsp_diag, true));
                            }
                        }
                    }
                }
                "E0308" => {
                    if let Some(var_name) = extract_immutable_var_name(msg) {
                        for item in &prog.items {
                            let mut candidate_blocks: Vec<&Block> = Vec::new();
                            match item {
                                Item::Fn(f) => {
                                    let (sl, el) = span_line_range(&doc_text, &starts, f.span);
                                    if *diag_line1 >= sl && *diag_line1 <= el {
                                        candidate_blocks.push(&f.body);
                                    }
                                }
                                Item::Impl(imp) => {
                                    for m in &imp.methods {
                                        let (sl, el) = span_line_range(&doc_text, &starts, m.func.span);
                                        if *diag_line1 >= sl && *diag_line1 <= el {
                                            candidate_blocks.push(&m.func.body);
                                        }
                                    }
                                }
                                Item::Test(t) => {
                                    let (sl, el) = span_line_range(&doc_text, &starts, t.span);
                                    if *diag_line1 >= sl && *diag_line1 <= el {
                                        candidate_blocks.push(&t.body);
                                    }
                                }
                                _ => {}
                            }
                            for blk in candidate_blocks {
                            let mut fn_stmts = Vec::new();
                            walk_stmts_collect(blk, &mut fn_stmts);
                            let matching_let = fn_stmts
                                .into_iter()
                                .filter_map(|s| match s {
                                    Stmt::Let {
                                        name,
                                        mutable: false,
                                        span,
                                        ..
                                    } if name == &var_name && span.line <= *diag_line1 => Some(*span),
                                    _ => None,
                                })
                                .next_back();
                            if let Some(let_span) = matching_let {
                                if doc_text.get(let_span.start..let_span.start + 3) == Some("let") {
                                    let title =
                                        format!("Change 'let {}' to 'var {}'", var_name, var_name);
                                    if seen_titles.insert((title.clone(), *diag_line1)) {
                                        let edit = json!({
                                            "range": byte_range_to_lsp_range(&doc_text, &starts, let_span.start, let_span.start + 3),
                                            "newText": "var",
                                        });
                                        actions.push(make_action(title, vec![edit], lsp_diag, true));
                                    }
                                }
                            }
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        Value::Array(actions)
    }
}
