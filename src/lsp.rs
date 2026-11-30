// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::ast::{Item, Program};
use crate::checker::CheckedProgram;
use crate::diagnostic::{Diagnostic, Severity};
use crate::fmt::format_source;
use crate::lexer::lex;
use crate::module_loader::load_source_from_path_with_overrides;
use crate::parser::parse;
use crate::span::{SourceFile, Span};
use crate::types::Type;

const MAX_CONTENT_LENGTH: usize = 16 * 1024 * 1024;

pub fn read_lsp_message<R: BufRead>(reader: &mut R) -> io::Result<Option<Value>> {
    let mut content_length: Option<usize> = None;
    let mut saw_any_header = false;
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            if !saw_any_header {
                return Ok(None);
            }
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "EOF saat membaca header LSP",
            ));
        }
        let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
        if trimmed.is_empty() {
            break;
        }
        saw_any_header = true;
        if let Some((name, val)) = trimmed.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                let len = val.trim().parse::<usize>().map_err(|e| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("Content-Length LSP tidak valid: {}", e),
                    )
                })?;
                if len > MAX_CONTENT_LENGTH {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("Content-Length LSP terlalu besar: {}", len),
                    ));
                }
                content_length = Some(len);
            }
        }
    }
    let len = content_length.ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, "Header Content-Length tidak ada")
    })?;
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf)?;
    let val: Value = serde_json::from_slice(&buf).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Payload JSON LSP tidak valid: {}", e),
        )
    })?;
    Ok(Some(val))
}

pub fn write_lsp_message<W: Write>(writer: &mut W, msg: &Value) -> io::Result<()> {
    let body = serde_json::to_string(msg).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Gagal serialisasi JSON LSP: {}", e),
        )
    })?;
    write!(writer, "Content-Length: {}\r\n\r\n{}", body.len(), body)?;
    writer.flush()
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

pub fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let stripped = rest.strip_prefix("localhost/").map_or(rest, |p| p);
    let path_str = if rest.starts_with("localhost/") {
        format!("/{}", percent_decode(stripped))
    } else {
        percent_decode(stripped)
    };
    Some(PathBuf::from(path_str))
}

pub fn path_to_uri(path: &Path) -> String {
    let abs = std::fs::canonicalize(path).unwrap_or_else(|_| {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(path)
        }
    });
    let raw = abs.to_string_lossy();
    let mut encoded = String::with_capacity(raw.len() + 8);
    encoded.push_str("file://");
    for &b in raw.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~' | b':') {
            encoded.push(b as char);
        } else {
            encoded.push_str(&format!("%{:02X}", b));
        }
    }
    encoded
}

fn same_path_or_file(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    if let (Ok(ca), Ok(cb)) = (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        return ca == cb;
    }
    false
}

fn diag_matches_uri(diag_file: &str, uri: &str, uri_path: Option<&Path>) -> bool {
    if diag_file == uri {
        return true;
    }
    if let Some(p) = uri_path {
        return same_path_or_file(Path::new(diag_file), p);
    }
    false
}

fn ident_at_col(line_text: &str, one_based_col: usize) -> Option<(String, usize)> {
    fn is_ident(c: char) -> bool {
        c.is_ascii_alphanumeric() || c == '_'
    }
    let chars: Vec<char> = line_text.chars().collect();
    if one_based_col == 0 || chars.is_empty() {
        return None;
    }
    let mut idx = one_based_col - 1;
    if idx >= chars.len() {
        if chars.last().copied().is_some_and(is_ident) {
            idx = chars.len() - 1;
        } else {
            return None;
        }
    }
    if !is_ident(chars[idx]) {
        if idx > 0 && is_ident(chars[idx - 1]) {
            idx -= 1;
        } else {
            return None;
        }
    }
    let mut start = idx;
    while start > 0 && is_ident(chars[start - 1]) {
        start -= 1;
    }
    let mut end = idx + 1;
    while end < chars.len() && is_ident(chars[end]) {
        end += 1;
    }
    let word: String = chars[start..end].iter().collect();
    if word.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        return None;
    }
    Some((word, start + 1))
}

fn namespace_prefix_before(line_text: &str, one_based_start_col: usize) -> Option<String> {
    if one_based_start_col <= 2 {
        return None;
    }
    let chars: Vec<char> = line_text.chars().collect();
    let dot_idx = one_based_start_col - 2;
    if chars.get(dot_idx) != Some(&'.') {
        return None;
    }
    let mut end = dot_idx;
    let mut start = end;
    while start > 0 && (chars[start - 1].is_ascii_alphanumeric() || chars[start - 1] == '_') {
        start -= 1;
    }
    if start == end {
        return None;
    }
    let ns: String = chars[start..end].iter().collect();
    end = start;
    let _ = end;
    Some(ns)
}

fn span_to_lsp_range(source: &SourceFile, span: Span, local_line: usize) -> Value {
    let start_line = local_line.saturating_sub(1);
    let start_char = span.col.saturating_sub(1);
    let end_col = source.end_col_for_span(span);
    let end_char = end_col.saturating_sub(1).max(start_char + 1);
    json!({
        "start": { "line": start_line, "character": start_char },
        "end": { "line": start_line, "character": end_char },
    })
}

fn merged_line_for_uri(source: &SourceFile, uri: &str, zero_based_line: usize) -> usize {
    if source.segments.is_empty() {
        return zero_based_line + 1;
    }
    let target_path = uri_to_path(uri);
    for seg in &source.segments {
        if diag_matches_uri(&seg.file, uri, target_path.as_deref()) {
            return seg.merged_start_line + zero_based_line;
        }
    }
    source
        .segments
        .last()
        .map_or(zero_based_line + 1, |s| s.merged_start_line + zero_based_line)
}

fn location_for_span(source: &SourceFile, default_uri: &str, span: Span) -> Value {
    let (file_str, local_line) = source.locate_line(span.line);
    let target_uri = if file_str == default_uri {
        default_uri.to_string()
    } else if diag_matches_uri(file_str, default_uri, uri_to_path(default_uri).as_deref()) {
        default_uri.to_string()
    } else {
        path_to_uri(Path::new(file_str))
    };
    json!({
        "uri": target_uri,
        "range": span_to_lsp_range(source, span, local_line),
    })
}

fn diagnostic_to_lsp(d: &Diagnostic, uri_path: Option<&Path>, uri: &str) -> Value {
    let is_local = diag_matches_uri(&d.file, uri, uri_path);
    let line0 = if is_local {
        d.line.saturating_sub(1)
    } else {
        0
    };
    let start_char = if is_local { d.col.saturating_sub(1) } else { 0 };
    let end_char = if is_local {
        d.end_col.saturating_sub(1).max(start_char + 1)
    } else {
        1
    };
    let mut msg = d.message.clone();
    if let Some(ref help) = d.help {
        msg.push_str(&format!("\nhelp: {}", help));
    }
    if !is_local {
        msg = format!("[{}:{}] {}", d.file, d.line, msg);
    }
    let severity = match d.severity {
        Severity::Error => 1,
        Severity::Warning => 2,
    };
    json!({
        "range": {
            "start": { "line": line0, "character": start_char },
            "end": { "line": line0, "character": end_char },
        },
        "severity": severity,
        "code": d.code,
        "source": "mora",
        "message": msg,
    })
}

fn builtin_hover_doc(name: &str) -> Option<&'static str> {
    match name {
        "rmsnorm" => Some("```mora\nfn rmsnorm(x: f32[.., D], weight: f32[D], eps: f32) -> f32[.., D]\n```\nRoot Mean Square normalization across the trailing dimension `D`."),
        "silu" => Some("```mora\nfn silu(x: f32[..]) -> f32[..]\n```\nSigmoid Linear Unit activation `x * sigmoid(x)`. Differentiable via `autograd`."),
        "rope" => Some("```mora\nfn rope(x: f32[.., D], pos: i64, theta_base: f32) -> f32[.., D]\n```\nSplit-half Rotary Position Embedding rotation (`D` must be even and > 0)."),
        "embed" => Some("```mora\nfn embed(table: f32[Vocab, D], token_id: i64) -> f32[D]\n```\nLooks up embedding row `token_id` from weight table `[Vocab, D]`."),
        "cache_write" => Some("```mora\nfn cache_write(cache: f32[MaxSeq, D], pos: i64, row: f32[D]) -> f32[MaxSeq, D]\n```\nReturns updated KV cache with `row` written at `pos`."),
        "kv_attention" => Some("```mora\nfn kv_attention(q: f32[.., D], k_cache: f32[MaxSeq, D], v_cache: f32[MaxSeq, D], kv_len: i64) -> f32[.., D]\n```\nScaled dot-product attention over `0..kv_len` entries of the KV cache."),
        "causal_attention" => Some("```mora\nfn causal_attention(q: f32[S, D], k: f32[S, D], v: f32[S, D]) -> f32[S, D]\n```\nLower-triangular causally masked self-attention for sequence length `S`."),
        "zeros" | "ones" | "rand" => Some("```mora\nfn zeros|ones|rand(d1, ...) -> f32[d1, ...]\n```\nCreate an `f32` tensor. Non-literal dimensions require explicit `let/var` type annotation (`E0304`)."),
        "relu" | "exp" | "log" | "sigmoid" | "tanh" | "softmax" | "transpose" => Some("```mora\nBuilt-in differentiable tensor transform\n```\nPreserves shape compile-time checks (1D/2D for `softmax`, 2D for `transpose`)."),
        "argmax" => Some("```mora\nfn argmax(t: f32[..]) -> i64\n```\nReturns flat index of maximum tensor element."),
        "l2_norm" => Some("```mora\nfn l2_norm(t: f32[D] | f32[N, D]) -> f32 | f32[N]\n```\nComputes L2 norm of a 1D vector or per-row L2 norms of a 2D matrix."),
        "cosine_sim" => Some("```mora\nfn cosine_sim(a: f32[..], b: f32[..]) -> f32 | f32[N] | f32[M, N]\n```\nCosine similarity across 1D/1D, [N, D]/[D], or [M, D]/[N, D] tensors (0.0 for zero vectors)."),
        "topk" => Some("```mora\nfn topk(scores: f32[N], k: i64) -> list[i64]\n```\nReturns top min(k, N) indices sorted descending by score."),
        "sum" | "mean" => Some("```mora\nfn sum|mean(t: f32[..]) -> f32\n```\nReduces tensor elements to scalar `f32`."),
        "mse_loss" | "cross_entropy" => Some("```mora\nfn mse_loss|cross_entropy(pred: f32[..], target: f32[..]) -> f32\n```\nScalar training loss requiring identical shapes (`2D` for `cross_entropy`)."),
        "assert" => Some("```mora\nfn assert(cond: bool, [msg: str]) -> void\n```\nFails the active test or execution with `E0408` if `cond` is `false`."),
        "assert_eq" => Some("```mora\nfn assert_eq(left: T, right: T) -> void\n```\nFails with `E0408` if two values of identical type `T` are not equal."),
        "assert_near" => Some("```mora\nfn assert_near(a: f32, b: f32, tol: f32) -> void\n```\nFails with `E0408` if `|a - b| > tol` or values are non-finite."),
        "print" => Some("```mora\nfn print(value: any) -> void\n```\nPrints a formatted value line to stdout."),
        "len" => Some("```mora\nfn len(value: str | list[T] | f32[..]) -> i64\n```\nReturns string byte length, list length, or leading tensor dimension."),
        "spawn" | "join" => Some("```mora\nspawn call(..) -> Task[T]  |  join(task: Task[T]) -> T\n```\nStructured single-threaded async concurrency over Tokio `LocalSet`."),
        "llm" => Some("`llm` namespace: `llm.ask`, `llm.stream`, `llm.embed`, `llm.embed_one`."),
        "http" => Some("`http` namespace: `http.get`, `http.post`, `http.get_json`, `http.serve`, `http.text`, `http.json`, `http.response`."),
        "json" => Some("`json` namespace: `json.parse(raw, Type)`, `json.stringify(val)`."),
        "fs" => Some("`fs` namespace: `fs.read`, `fs.write`, `fs.exists`, `fs.list_dir`, `fs.mkdir`, `fs.remove`, `fs.is_dir`."),
        "env" => Some("`env` namespace: `env.get`, `env.get_or`."),
        "gguf" => Some("`gguf` namespace: `gguf.load`, `gguf.meta`, `gguf.tensors`, `gguf.save`, `gguf.set_meta`."),
        "autograd" => Some("`autograd` namespace: `autograd.reset`, `autograd.track`, `autograd.detach`, `autograd.backward`, `autograd.grad`."),
        "py" => Some("`py` namespace: `py.eval(expr, Type)`, `py.call(module, func, [arg], Type)`."),
        "mcp" => Some("`mcp` namespace: `mcp.tool`, `mcp.serve_stdio`, `mcp.serve_http`."),
        "db" => Some("`db` namespace: `db.exec`, `db.exec_params`, `db.query`, `db.query_params`, `db.put_vec`, `db.get_vec`, `db.load_vecs`, `db.vec_keys`, `db.delete_vec`."),
        "str" => Some("`str` namespace: `str.split`, `str.contains`, `str.starts_with`, `str.ends_with`, `str.lower`, `str.upper`, `str.trim`, `str.replace`, `str.slice`, `str.join`."),
        "time" => Some("`time` namespace: `time.now_ms`, `time.sleep_ms`."),
        "io" => Some("`io` namespace: `io.eprint`, `io.read_line`."),
        _ => None,
    }
}

fn namespace_member_doc(ns: &str, member: &str) -> Option<&'static str> {
    match (ns, member) {
        ("llm", "ask") => Some("```mora\nllm.ask(prompt: str, [Schema]) -> str | Schema\n```"),
        ("llm", "stream") => Some("```mora\nllm.stream(prompt: str, [fn(str) -> void]) -> str\n```"),
        ("llm", "embed") => Some("```mora\nllm.embed(texts: list[str]) -> f32[?N, D]  (requires let/var annotation)\n```"),
        ("llm", "embed_one") => Some("```mora\nllm.embed_one(text: str) -> f32[D]  (requires let/var annotation)\n```"),
        ("gguf", "load") => Some("```mora\ngguf.load(path: str, name: str) -> f32[..]  (requires annotation; F32/F16/BF16/Q8_0/Q4_0/Q4_K/Q4_K_M/Q6_K)\n```"),
        ("gguf", "meta") => Some("```mora\ngguf.meta(path: str, key: str) -> str\n```"),
        ("gguf", "tensors") => Some("```mora\ngguf.tensors(path: str) -> list[str]\n```"),
        ("gguf", "save") => Some("```mora\ngguf.save(path: str, name: str, tensor: f32[..], [quant: str]) -> void  (f32/f16/bf16/q8_0/q4_0/q4_k/q4_k_m/q6_k)\n```"),
        ("gguf", "set_meta") => Some("```mora\ngguf.set_meta(path: str, key: str, value: str) -> void\n```"),
        ("fs", "read") => Some("```mora\nfs.read(path: str) -> str\n```"),
        ("fs", "write") => Some("```mora\nfs.write(path: str, content: str) -> void\n```"),
        ("fs", "exists") => Some("```mora\nfs.exists(path: str) -> bool\n```"),
        ("fs", "list_dir") => Some("```mora\nfs.list_dir(path: str) -> list[str]\n```"),
        ("fs", "mkdir") => Some("```mora\nfs.mkdir(path: str) -> void\n```"),
        ("fs", "remove") => Some("```mora\nfs.remove(path: str) -> void\n```"),
        ("fs", "is_dir") => Some("```mora\nfs.is_dir(path: str) -> bool\n```"),
        ("str", "split") => Some("```mora\nstr.split(text: str, sep: str) -> list[str]\n```"),
        ("str", "contains") => Some("```mora\nstr.contains(text: str, pat: str) -> bool\n```"),
        ("str", "starts_with") => Some("```mora\nstr.starts_with(text: str, prefix: str) -> bool\n```"),
        ("str", "ends_with") => Some("```mora\nstr.ends_with(text: str, suffix: str) -> bool\n```"),
        ("str", "lower") => Some("```mora\nstr.lower(text: str) -> str\n```"),
        ("str", "upper") => Some("```mora\nstr.upper(text: str) -> str\n```"),
        ("str", "trim") => Some("```mora\nstr.trim(text: str) -> str\n```"),
        ("str", "replace") => Some("```mora\nstr.replace(text: str, from: str, to: str) -> str\n```"),
        ("str", "slice") => Some("```mora\nstr.slice(text: str, start: i64, end: i64) -> str\n```"),
        ("str", "join") => Some("```mora\nstr.join(items: list[str], sep: str) -> str\n```"),
        ("time", "now_ms") => Some("```mora\ntime.now_ms() -> i64\n```"),
        ("time", "sleep_ms") => Some("```mora\ntime.sleep_ms(ms: i64) -> void\n```"),
        ("io", "eprint") => Some("```mora\nio.eprint(value: any) -> void\n```"),
        ("io", "read_line") => Some("```mora\nio.read_line() -> str\n```"),
        ("db", "exec") => Some("```mora\ndb.exec(path: str, sql: str) -> i64\n```"),
        ("db", "exec_params") => Some("```mora\ndb.exec_params(path: str, sql: str, params: list[str]) -> i64\n```"),
        ("db", "query") => Some("```mora\ndb.query(path: str, sql: str, RowSchema) -> list[RowSchema]\n```"),
        ("db", "query_params") => Some("```mora\ndb.query_params(path: str, sql: str, params: list[str], RowSchema) -> list[RowSchema]\n```"),
        ("db", "put_vec") => Some("```mora\ndb.put_vec(path: str, table: str, key: str, vec: f32[D]) -> void\n```"),
        ("db", "get_vec") => Some("```mora\ndb.get_vec(path: str, table: str, key: str) -> f32[?D]\n```"),
        ("db", "load_vecs") => Some("```mora\ndb.load_vecs(path: str, table: str) -> f32[?N, ?D]\n```"),
        ("db", "vec_keys") => Some("```mora\ndb.vec_keys(path: str, table: str) -> list[str]\n```"),
        ("db", "delete_vec") => Some("```mora\ndb.delete_vec(path: str, table: str, key: str) -> bool\n```"),
        ("mcp", "tool") => Some("```mora\nmcp.tool(name: str, description: str, handler_fn) -> void\n```"),
        ("mcp", "serve_stdio") => Some("```mora\nmcp.serve_stdio(name: str, version: str) -> void\n```"),
        ("mcp", "serve_http") => Some("```mora\nmcp.serve_http(addr: str, name: str, version: str, [workers: i64]) -> void\n```"),
        ("env", "get") => Some("```mora\nenv.get(key: str) -> str\n```"),
        ("env", "get_or") => Some("```mora\nenv.get_or(key: str, default: str) -> str\n```"),
        ("json", "parse") => Some("```mora\njson.parse(raw: str, TargetType) -> TargetType\n```"),
        ("json", "stringify") => Some("```mora\njson.stringify(val: any) -> str\n```"),
        ("http", "get") => Some("```mora\nhttp.get(url: str) -> str\n```"),
        ("http", "post") => Some("```mora\nhttp.post(url: str, body: str) -> str\n```"),
        ("http", "get_json") => Some("```mora\nhttp.get_json(url: str, TargetType) -> TargetType\n```"),
        ("http", "serve") => Some("```mora\nhttp.serve(addr: str, fn(Request) -> Response, [workers: i64]) -> void\n```"),
        ("http", "text") => Some("```mora\nhttp.text(status: i64, body: str) -> Response\n```"),
        ("http", "json") => Some("```mora\nhttp.json(status: i64, value: any) -> Response\n```"),
        ("http", "response") => Some("```mora\nhttp.response(status: i64, content_type: str, body: str) -> Response\n```"),
        ("autograd", "reset") => Some("```mora\nautograd.reset() -> void\n```"),
        ("autograd", "track") => Some("```mora\nautograd.track(t: f32[..]) -> f32[..]\n```"),
        ("autograd", "detach") => Some("```mora\nautograd.detach(t: f32[..]) -> f32[..]\n```"),
        ("autograd", "backward") => Some("```mora\nautograd.backward(loss: f32) -> void\n```"),
        ("autograd", "grad") => Some("```mora\nautograd.grad(t: f32[..]) -> f32[..]\n```"),
        ("py", "eval") => Some("```mora\npy.eval(expr: str, TargetType) -> TargetType\n```"),
        ("py", "call") => Some("```mora\npy.call(module: str, func: str, [arg], TargetType) -> TargetType\n```"),
        _ => None,
    }
}

fn namespace_completions(ns: &str) -> Option<Vec<Value>> {
    let items: Vec<(&str, &str)> = match ns {
        "llm" => vec![
            ("ask", "llm.ask(prompt, [Schema]) -> str | Schema"),
            ("stream", "llm.stream(prompt, [on_chunk]) -> str"),
            ("embed", "llm.embed(texts: list[str]) -> f32[?N, D]"),
            ("embed_one", "llm.embed_one(text: str) -> f32[D]"),
        ],
        "http" => vec![
            ("get", "http.get(url) -> str"),
            ("post", "http.post(url, body) -> str"),
            ("get_json", "http.get_json(url, TargetType) -> TargetType"),
            ("serve", "http.serve(addr, handler, [workers]) -> void"),
            ("text", "http.text(status, body) -> Response"),
            ("json", "http.json(status, value) -> Response"),
            ("response", "http.response(status, content_type, body) -> Response"),
        ],
        "json" => vec![
            ("parse", "json.parse(raw, TargetType) -> TargetType"),
            ("stringify", "json.stringify(val) -> str"),
        ],
        "fs" => vec![
            ("read", "fs.read(path) -> str"),
            ("write", "fs.write(path, content) -> void"),
            ("exists", "fs.exists(path) -> bool"),
            ("list_dir", "fs.list_dir(path) -> list[str]"),
            ("mkdir", "fs.mkdir(path) -> void"),
            ("remove", "fs.remove(path) -> void"),
            ("is_dir", "fs.is_dir(path) -> bool"),
        ],
        "str" => vec![
            ("split", "str.split(text, sep) -> list[str]"),
            ("contains", "str.contains(text, pat) -> bool"),
            ("starts_with", "str.starts_with(text, prefix) -> bool"),
            ("ends_with", "str.ends_with(text, suffix) -> bool"),
            ("lower", "str.lower(text) -> str"),
            ("upper", "str.upper(text) -> str"),
            ("trim", "str.trim(text) -> str"),
            ("replace", "str.replace(text, from, to) -> str"),
            ("slice", "str.slice(text, start, end) -> str"),
            ("join", "str.join(items, sep) -> str"),
        ],
        "time" => vec![
            ("now_ms", "time.now_ms() -> i64"),
            ("sleep_ms", "time.sleep_ms(ms) -> void"),
        ],
        "io" => vec![
            ("eprint", "io.eprint(value) -> void"),
            ("read_line", "io.read_line() -> str"),
        ],
        "db" => vec![
            ("exec", "db.exec(path, sql) -> i64"),
            ("exec_params", "db.exec_params(path, sql, params) -> i64"),
            ("query", "db.query(path, sql, RowSchema) -> list[RowSchema]"),
            ("query_params", "db.query_params(path, sql, params, RowSchema) -> list[RowSchema]"),
            ("put_vec", "db.put_vec(path, table, key, vec) -> void"),
            ("get_vec", "db.get_vec(path, table, key) -> f32[?D]"),
            ("load_vecs", "db.load_vecs(path, table) -> f32[?N, ?D]"),
            ("vec_keys", "db.vec_keys(path, table) -> list[str]"),
            ("delete_vec", "db.delete_vec(path, table, key) -> bool"),
        ],
        "mcp" => vec![
            ("tool", "mcp.tool(name, description, handler_fn) -> void"),
            ("serve_stdio", "mcp.serve_stdio(name, version) -> void"),
            ("serve_http", "mcp.serve_http(addr, name, version, [workers]) -> void"),
        ],
        "env" => vec![
            ("get", "env.get(key) -> str"),
            ("get_or", "env.get_or(key, default) -> str"),
        ],
        "gguf" => vec![
            ("load", "gguf.load(path, name) -> f32[..]"),
            ("meta", "gguf.meta(path, key) -> str"),
            ("tensors", "gguf.tensors(path) -> list[str]"),
            ("save", "gguf.save(path, name, tensor, [quant]) -> void"),
            ("set_meta", "gguf.set_meta(path, key, value) -> void"),
        ],
        "autograd" => vec![
            ("reset", "autograd.reset() -> void"),
            ("track", "autograd.track(t) -> f32[..]"),
            ("detach", "autograd.detach(t) -> f32[..]"),
            ("backward", "autograd.backward(loss: f32) -> void"),
            ("grad", "autograd.grad(t) -> f32[..]"),
        ],
        "py" => vec![
            ("eval", "py.eval(expr, TargetType) -> TargetType"),
            ("call", "py.call(module, func, [arg], TargetType) -> TargetType"),
        ],
        _ => return None,
    };
    Some(
        items
            .into_iter()
            .map(|(label, detail)| {
                json!({
                    "label": label,
                    "kind": 2,
                    "detail": detail,
                })
            })
            .collect(),
    )
}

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
    shutdown_requested: bool,
}

impl LspServer {
    fn new() -> Self {
        Self {
            docs: HashMap::new(),
            shutdown_requested: false,
        }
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
                return json!({
                    "contents": {
                        "kind": "markdown",
                        "value": format!("```mora\n{}: {}\n```", ident, ty),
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
                let before_dot = prefix.trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c == '_');
                if let Some(ns_part) = before_dot.strip_suffix('.') {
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
                }
            }
        }

        let mut items = Vec::new();
        let mut seen = HashSet::new();
        for (kw, kind, detail) in [
            ("fn", 14, "function declaration"),
            ("extern", 14, "external C ABI function"),
            ("schema", 14, "structured data type"),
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
            ("spawn", 14, "spawn async task"),
            ("f32", 25, "32-bit float / tensor element type"),
            ("i64", 25, "64-bit signed integer"),
            ("bool", 25, "boolean"),
            ("str", 25, "UTF-8 string"),
            ("list", 25, "growable typed list"),
            ("Task", 25, "spawned async task handle"),
            ("Request", 25, "HTTP request"),
            ("Response", 25, "HTTP response"),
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
            ("mse_loss", 3, "mse_loss(pred, target)"),
            ("cross_entropy", 3, "cross_entropy(logits, targets)"),
            ("assert", 3, "assert(cond, [msg])"),
            ("assert_eq", 3, "assert_eq(left, right)"),
            ("assert_near", 3, "assert_near(a, b, tol)"),
            ("print", 3, "print(val)"),
            ("join", 3, "join(task)"),
            ("llm", 9, "LLM ask/embed namespace"),
            ("http", 9, "HTTP client/server namespace"),
            ("json", 9, "JSON parse/stringify namespace"),
            ("fs", 9, "Filesystem namespace"),
            ("env", 9, "Environment variables namespace"),
            ("gguf", 9, "GGUF model weights namespace"),
            ("autograd", 9, "Reverse-mode autograd namespace"),
            ("py", 9, "Python bridge namespace"),
        ] {
            if seen.insert(kw.to_string()) {
                items.push(json!({ "label": kw, "kind": kind, "detail": detail }));
            }
        }

        if let (_, Ok(checked)) = self.analyze_uri(uri) {
            for sig in checked.functions.values() {
                if seen.insert(sig.name.clone()) {
                    items.push(json!({ "label": sig.name, "kind": 3, "detail": "user function" }));
                }
            }
            for sch in checked.schemas.values() {
                if seen.insert(sch.name.clone()) {
                    items.push(json!({ "label": sch.name, "kind": 22, "detail": "user schema" }));
                }
            }
        }
        Value::Array(items)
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
                if let Some(req_id) = id {
                    let result = json!({
                        "capabilities": {
                            "textDocumentSync": 1,
                            "hoverProvider": true,
                            "definitionProvider": true,
                            "documentFormattingProvider": true,
                            "documentSymbolProvider": true,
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Cursor;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static LSP_TMP_SEQ: AtomicUsize = AtomicUsize::new(0);

    struct LspTempDir(PathBuf);
    impl LspTempDir {
        fn new() -> Self {
            let n = LSP_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let p = std::env::temp_dir().join(format!("mora_lsp_{}_{}", std::process::id(), n));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for LspTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn frame(msg: &Value) -> Vec<u8> {
        let mut out = Vec::new();
        write_lsp_message(&mut out, msg).unwrap();
        out
    }

    fn read_all_messages(raw: &[u8]) -> Vec<Value> {
        let mut cur = Cursor::new(raw);
        let mut out = Vec::new();
        while let Some(v) = read_lsp_message(&mut cur).unwrap() {
            out.push(v);
        }
        out
    }

    #[test]
    fn lsp_handles_diagnostics_hover_definition_format_symbols_and_completion() {
        let dir = LspTempDir::new();
        let helper_path = dir.0.join("helper.mr");
        let main_path = dir.0.join("main.mr");
        fs::write(
            &helper_path,
            "fn layer(x: f32[2, 4]) -> f32[2, 4] {\n    return rmsnorm(x, ones(4), 0.00001)\n}\n",
        )
        .unwrap();
        let valid_main = "import \"./helper.mr\"\nfn run_me(x: f32[2, 4]) -> f32[2, 4] {\n    let y = layer(x)\n    return y\n}\n";
        fs::write(&main_path, valid_main).unwrap();

        let main_uri = path_to_uri(&main_path);
        let helper_uri = path_to_uri(&helper_path);

        let mut reqs = Vec::new();
        reqs.extend(frame(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} })));
        reqs.extend(frame(&json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} })));
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": { "textDocument": { "uri": main_uri, "languageId": "mora", "version": 1, "text": valid_main } }
        })));
        // Hover over `y` on line 3 (`return y`, line0=3, char=11)
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 2, "method": "textDocument/hover",
            "params": { "textDocument": { "uri": main_uri }, "position": { "line": 3, "character": 11 } }
        })));
        // Definition of `layer` on line 2 (`let y = layer(x)`, line0=2, char=13)
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 3, "method": "textDocument/definition",
            "params": { "textDocument": { "uri": main_uri }, "position": { "line": 2, "character": 13 } }
        })));
        // Definition of `x` on line 2 (`layer(x)`, line0=2, char=18) -> param line 1
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 4, "method": "textDocument/definition",
            "params": { "textDocument": { "uri": main_uri }, "position": { "line": 2, "character": 18 } }
        })));
        // Document symbols
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 5, "method": "textDocument/documentSymbol",
            "params": { "textDocument": { "uri": main_uri } }
        })));
        // Introduce formatting + E0301 error via didChange
        let broken_main = "import \"./helper.mr\"\nfn run_me(){\nlet bad=zeros(2,3)@zeros(5,2)\nreturn\n}\n";
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": { "uri": main_uri, "version": 2 },
                "contentChanges": [{ "text": broken_main }]
            }
        })));
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 6, "method": "textDocument/formatting",
            "params": { "textDocument": { "uri": main_uri } }
        })));
        // Completion after `gguf.`
        let comp_doc = "fn f() {\n    gguf.\n}\n";
        let comp_uri = path_to_uri(&dir.0.join("comp.mr"));
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": { "textDocument": { "uri": comp_uri, "languageId": "mora", "version": 1, "text": comp_doc } }
        })));
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 7, "method": "textDocument/completion",
            "params": { "textDocument": { "uri": comp_uri }, "position": { "line": 1, "character": 9 } }
        })));
        reqs.extend(frame(&json!({ "jsonrpc": "2.0", "id": 8, "method": "shutdown", "params": null })));
        reqs.extend(frame(&json!({ "jsonrpc": "2.0", "method": "exit", "params": null })));

        let mut resp_buf = Vec::new();
        let exit_code = serve_lsp(Cursor::new(reqs), &mut resp_buf).unwrap();
        assert_eq!(exit_code, 0);

        let msgs = read_all_messages(&resp_buf);
        let find_id = |target: i64| -> &Value {
            msgs.iter()
                .find(|m| m.get("id").and_then(|v| v.as_i64()) == Some(target))
                .expect("missing response id")
        };

        assert!(find_id(1)["result"]["capabilities"]["hoverProvider"].as_bool().unwrap());
        let hover_val = find_id(2)["result"]["contents"]["value"].as_str().unwrap();
        assert!(hover_val.contains("y: f32[2, 4]"), "got hover: {}", hover_val);

        let def_layer = &find_id(3)["result"];
        assert_eq!(def_layer["uri"].as_str().unwrap(), helper_uri);
        assert_eq!(def_layer["range"]["start"]["line"].as_u64().unwrap(), 0);

        let def_x = &find_id(4)["result"];
        assert_eq!(def_x["uri"].as_str().unwrap(), main_uri);
        assert_eq!(def_x["range"]["start"]["line"].as_u64().unwrap(), 1);

        let syms = find_id(5)["result"].as_array().unwrap();
        assert_eq!(syms[0]["name"].as_str().unwrap(), "run_me");

        // PublishDiagnostics for valid then broken
        let diags: Vec<&Value> = msgs
            .iter()
            .filter(|m| {
                m.get("method").and_then(|v| v.as_str()) == Some("textDocument/publishDiagnostics")
                    && m["params"]["uri"].as_str() == Some(main_uri.as_str())
            })
            .collect();
        assert!(diags[0]["params"]["diagnostics"].as_array().unwrap().is_empty());
        let err_codes: Vec<&str> = diags[1]["params"]["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|d| d["code"].as_str())
            .collect();
        assert!(err_codes.contains(&"E0301"), "expected E0301, got {:?}", err_codes);

        let fmt_edits = find_id(6)["result"].as_array().unwrap();
        assert_eq!(fmt_edits.len(), 1);
        assert!(fmt_edits[0]["newText"].as_str().unwrap().contains("fn run_me() {"));

        let comp_labels: Vec<&str> = find_id(7)["result"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|c| c["label"].as_str())
            .collect();
        assert!(comp_labels.contains(&"load"));
        assert!(comp_labels.contains(&"save"));
        assert!(find_id(8)["result"].is_null());
    }
}
