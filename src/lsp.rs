// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::ast::{
    AssignTarget, BinaryOp, Block, DimAnn, ElseBranch, Expr, ExprKind, Item, Program, Stmt,
    TypeAnn,
};
use crate::checker::CheckedProgram;
use crate::diagnostic::{Diagnostic, Severity};
use crate::fmt::format_source;
use crate::lexer::lex;
use crate::module_loader::load_source_from_path_with_overrides;
use crate::parser::parse;
use crate::span::{SourceFile, Span};
use crate::token::TokenKind;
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
    let decoded = if rest.starts_with("localhost/") {
        format!("/{}", percent_decode(stripped))
    } else {
        percent_decode(stripped)
    };
    let clean = if let [b'/', drive, b':', ..] = decoded.as_bytes() {
        if drive.is_ascii_alphabetic() {
            &decoded[1..]
        } else {
            &decoded
        }
    } else {
        &decoded
    };
    Some(PathBuf::from(clean))
}

fn encode_path_str_to_uri(raw: &str) -> String {
    let normalized = if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!("//{}", unc.replace('\\', "/"))
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.replace('\\', "/")
    } else {
        raw.replace('\\', "/")
    };
    let mut encoded = String::with_capacity(normalized.len() + 8);
    encoded.push_str("file://");
    if !normalized.starts_with('/') {
        encoded.push('/');
    }
    for &b in normalized.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~' | b':') {
            encoded.push(b as char);
        } else {
            encoded.push_str(&format!("%{:02X}", b));
        }
    }
    encoded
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
    encode_path_str_to_uri(&abs.to_string_lossy())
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
    let target_uri = if file_str == default_uri
        || diag_matches_uri(file_str, default_uri, uri_to_path(default_uri).as_deref())
    {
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
        "len" => Some("```mora\nfn len(value: str | list[T] | map[K, V] | f32[..]) -> i64\n```\nReturns string byte length, list/map entry count, or leading tensor dimension."),
        "spawn" | "join" => Some("```mora\nspawn call(..) -> Task[T]  |  join(task: Task[T]) -> T\n```\nStructured single-threaded async concurrency over Tokio `LocalSet`."),
        "map" => Some("```mora\nmap[K, V]\n```\nOrdered hash/tree map with `str`, `i64`, or `bool` keys and CoW value semantics."),
        "ProcResult" => Some("```mora\nschema ProcResult { status: i64, stdout: str, stderr: str }\n```\nCaptured exit status, stdout, and stderr returned by `proc.run(...)`."),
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
        "str" => Some("`str` namespace: `str.split`, `str.contains`, `str.starts_with`, `str.ends_with`, `str.lower`, `str.upper`, `str.trim`, `str.replace`, `str.slice`, `str.join`, `str.byte_at`, `str.from_byte`."),
        "time" => Some("`time` namespace: `time.now_ms`, `time.sleep_ms`."),
        "io" => Some("`io` namespace: `io.eprint`, `io.read_line`."),
        "os" => Some("`os` namespace: `os.args`, `os.exit`."),
        "proc" => Some("`proc` namespace: `proc.run`."),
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
        ("str", "byte_at") => Some("```mora\nstr.byte_at(text: str, idx: i64) -> i64\n```"),
        ("str", "from_byte") => Some("```mora\nstr.from_byte(byte: i64) -> str  (0..=127)\n```"),
        ("os", "args") => Some("```mora\nos.args() -> list[str]\n```"),
        ("os", "exit") => Some("```mora\nos.exit(code: i64) -> void\n```"),
        ("proc", "run") => Some("```mora\nproc.run(cmd: str, args: list[str], [env: map[str, str]]) -> ProcResult\n```"),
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
            ("byte_at", "str.byte_at(text, idx) -> i64"),
            ("from_byte", "str.from_byte(byte) -> str"),
        ],
        "os" => vec![
            ("args", "os.args() -> list[str]"),
            ("exit", "os.exit(code) -> void"),
        ],
        "proc" => vec![
            ("run", "proc.run(cmd, args, [env]) -> ProcResult"),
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

const SEMANTIC_TOKEN_TYPES: &[&str] = &[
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

const SEMANTIC_TOKEN_MODIFIERS: &[&str] = &[
    "declaration",
    "definition",
    "readonly",
    "static",
    "defaultLibrary",
    "modification",
];

const ST_KEYWORD: u32 = 0;
const ST_TYPE: u32 = 1;
const ST_TYPE_PARAM: u32 = 2;
const ST_OPERATOR: u32 = 3;
const ST_COMMENT: u32 = 4;
const ST_STRING: u32 = 5;
const ST_NUMBER: u32 = 6;
const ST_FUNCTION: u32 = 7;
const ST_STRUCT: u32 = 8;
const ST_NAMESPACE: u32 = 9;
const ST_PARAMETER: u32 = 10;
const ST_VARIABLE: u32 = 11;
const ST_PROPERTY: u32 = 12;

const MOD_DECLARATION: u32 = 1 << 0;
const MOD_DEFINITION: u32 = 1 << 1;
const MOD_READONLY: u32 = 1 << 2;
const MOD_STATIC: u32 = 1 << 3;
const MOD_DEFAULT_LIB: u32 = 1 << 4;
const MOD_MODIFICATION: u32 = 1 << 5;

fn compute_line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (i, b) in text.bytes().enumerate() {
        if b == b'\n' {
            starts.push(i + 1);
        }
    }
    starts
}

fn byte_offset_to_lsp_pos(text: &str, starts: &[usize], offset: usize) -> (u32, u32) {
    let clamped = offset.min(text.len());
    let line_idx = starts
        .partition_point(|&s| s <= clamped)
        .saturating_sub(1);
    let line_start = starts[line_idx];
    let prefix = text.get(line_start..clamped).unwrap_or("");
    let char_utf16 = prefix.encode_utf16().count() as u32;
    (line_idx as u32, char_utf16)
}

fn byte_range_to_lsp_range(text: &str, starts: &[usize], start: usize, end: usize) -> Value {
    let (sl, sc) = byte_offset_to_lsp_pos(text, starts, start);
    let clamped_end = end.max(start);
    let (el, ec) = byte_offset_to_lsp_pos(text, starts, clamped_end);
    json!({
        "start": { "line": sl, "character": sc },
        "end": { "line": el, "character": ec },
    })
}

fn span_to_exact_lsp_range(doc_src: &SourceFile, span: Span) -> Value {
    if span.end > span.start && span.end <= doc_src.content.len() {
        let starts = compute_line_starts(&doc_src.content);
        return byte_range_to_lsp_range(&doc_src.content, &starts, span.start, span.end);
    }
    span_to_lsp_range(doc_src, span, span.line)
}

fn is_keyword_or_primitive(name: &str) -> bool {
    matches!(
        name,
        "fn" | "extern"
            | "import"
            | "let"
            | "var"
            | "if"
            | "else"
            | "for"
            | "in"
            | "while"
            | "return"
            | "break"
            | "continue"
            | "schema"
            | "try"
            | "catch"
            | "spawn"
            | "true"
            | "false"
            | "test"
            | "f32"
            | "i64"
            | "bool"
            | "str"
            | "list"
            | "map"
            | "Task"
            | "Request"
            | "Response"
            | "ProcResult"
            | "error"
            | "void"
    )
}

fn is_builtin_namespace(name: &str) -> bool {
    matches!(
        name,
        "llm"
            | "http"
            | "json"
            | "fs"
            | "env"
            | "gguf"
            | "autograd"
            | "py"
            | "mcp"
            | "db"
            | "str"
            | "time"
            | "io"
            | "os"
            | "proc"
    )
}

fn is_builtin_fn_name(name: &str) -> bool {
    matches!(
        name,
        "rmsnorm"
            | "silu"
            | "rope"
            | "embed"
            | "cache_write"
            | "kv_attention"
            | "causal_attention"
            | "zeros"
            | "ones"
            | "rand"
            | "relu"
            | "exp"
            | "log"
            | "sigmoid"
            | "tanh"
            | "softmax"
            | "transpose"
            | "argmax"
            | "l2_norm"
            | "cosine_sim"
            | "topk"
            | "sum"
            | "mean"
            | "mse_loss"
            | "cross_entropy"
            | "assert"
            | "assert_eq"
            | "assert_near"
            | "print"
            | "len"
            | "join"
    )
}

fn is_valid_mora_ident(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return false;
    }
    !is_keyword_or_primitive(name) && !is_builtin_namespace(name) && !is_builtin_fn_name(name)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TopSymbolKind {
    Fn,
    Schema,
}

#[derive(Debug, Clone)]
enum RenameTarget {
    Local {
        uri: String,
        name: String,
        def_span: Span,
        occurrences: Vec<Span>,
    },
    TopLevel {
        name: String,
        kind: TopSymbolKind,
    },
}

#[derive(Debug, Clone, Copy)]
struct LocalBindingInfo {
    def_span: Span,
    is_param: bool,
    mutable: bool,
}

#[derive(Debug, Default)]
struct DocAstIndex {
    top_decls: Vec<(String, TopSymbolKind, Span)>,
    local_defs: Vec<(Span, String, LocalBindingInfo)>,
    local_refs: Vec<(Span, String, LocalBindingInfo)>,
    unshadowed_idents: Vec<(String, Span)>,
    named_type_refs: Vec<(String, Span)>,
    field_refs: Vec<(Span, bool)>,
    dim_anns: Vec<(Span, u32, u32)>,
}

fn collect_type_ann_info(ty: &TypeAnn, out: &mut DocAstIndex) {
    match ty {
        TypeAnn::List(inner, _) | TypeAnn::Task(inner, _) => collect_type_ann_info(inner, out),
        TypeAnn::Map(k, v, _) => {
            collect_type_ann_info(k, out);
            collect_type_ann_info(v, out);
        }
        TypeAnn::Named(name, sp) => out.named_type_refs.push((name.clone(), *sp)),
        TypeAnn::Tensor(dims, _) => {
            for d in dims {
                match d {
                    DimAnn::Lit(_, sp) => out.dim_anns.push((*sp, ST_NUMBER, MOD_STATIC)),
                    DimAnn::Sym(_, sp) => out.dim_anns.push((*sp, ST_TYPE_PARAM, MOD_STATIC)),
                    DimAnn::Runtime(_, sp) => {
                        out.dim_anns
                            .push((*sp, ST_TYPE_PARAM, MOD_READONLY | MOD_STATIC));
                    }
                }
            }
        }
        _ => {}
    }
}

fn lookup_local(scopes: &[HashMap<String, LocalBindingInfo>], name: &str) -> Option<LocalBindingInfo> {
    for scope in scopes.iter().rev() {
        if let Some(&info) = scope.get(name) {
            return Some(info);
        }
    }
    None
}

fn walk_expr_for_index(
    expr: &Expr,
    scopes: &mut Vec<HashMap<String, LocalBindingInfo>>,
    out: &mut DocAstIndex,
) {
    match &expr.kind {
        ExprKind::IntLit(_)
        | ExprKind::FloatLit(_)
        | ExprKind::BoolLit(_)
        | ExprKind::StrLit(_) => {}
        ExprKind::Ident(name) => {
            if let Some(info) = lookup_local(scopes, name) {
                out.local_refs.push((expr.span, name.clone(), info));
            } else {
                out.unshadowed_idents.push((name.clone(), expr.span));
            }
        }
        ExprKind::ListLit(items) => {
            for it in items {
                walk_expr_for_index(it, scopes, out);
            }
        }
        ExprKind::MapLit(entries) => {
            for (k, v) in entries {
                walk_expr_for_index(k, scopes, out);
                walk_expr_for_index(v, scopes, out);
            }
        }
        ExprKind::StructLit {
            name,
            name_span,
            fields,
        } => {
            out.named_type_refs.push((name.clone(), *name_span));
            for (_, fspan, fexpr) in fields {
                out.field_refs.push((*fspan, false));
                walk_expr_for_index(fexpr, scopes, out);
            }
        }
        ExprKind::TypeArg(ty) => collect_type_ann_info(ty, out),
        ExprKind::Unary { expr: inner, .. } | ExprKind::Spawn(inner) => {
            walk_expr_for_index(inner, scopes, out);
        }
        ExprKind::Binary { left, right, .. } => {
            walk_expr_for_index(left, scopes, out);
            walk_expr_for_index(right, scopes, out);
        }
        ExprKind::Call { callee, args } => {
            walk_expr_for_index(callee, scopes, out);
            for a in args {
                walk_expr_for_index(a, scopes, out);
            }
        }
        ExprKind::Field {
            object,
            field_span,
            ..
        } => {
            let is_ns_call = matches!(&object.kind, ExprKind::Ident(ns) if is_builtin_namespace(ns))
                && lookup_local(scopes, match &object.kind {
                    ExprKind::Ident(ns) => ns,
                    _ => "",
                })
                .is_none();
            out.field_refs.push((*field_span, is_ns_call));
            walk_expr_for_index(object, scopes, out);
        }
        ExprKind::Index { object, index } => {
            walk_expr_for_index(object, scopes, out);
            walk_expr_for_index(index, scopes, out);
        }
    }
}

fn walk_block_for_index(
    block: &Block,
    scopes: &mut Vec<HashMap<String, LocalBindingInfo>>,
    out: &mut DocAstIndex,
) {
    scopes.push(HashMap::new());
    for stmt in &block.stmts {
        match stmt {
            Stmt::Let {
                name,
                name_span,
                mutable,
                ty,
                value,
                ..
            } => {
                if let Some(t) = ty {
                    collect_type_ann_info(t, out);
                }
                walk_expr_for_index(value, scopes, out);
                let info = LocalBindingInfo {
                    def_span: *name_span,
                    is_param: false,
                    mutable: *mutable,
                };
                out.local_defs.push((*name_span, name.clone(), info));
                if let Some(cur) = scopes.last_mut() {
                    cur.insert(name.clone(), info);
                }
            }
            Stmt::Assign { target, value, .. } => {
                match target {
                    AssignTarget::Var { name, span } => {
                        if let Some(info) = lookup_local(scopes, name) {
                            out.local_refs.push((*span, name.clone(), info));
                        } else {
                            out.unshadowed_idents.push((name.clone(), *span));
                        }
                    }
                    AssignTarget::Index { object, index, .. } => {
                        walk_expr_for_index(object, scopes, out);
                        walk_expr_for_index(index, scopes, out);
                    }
                    AssignTarget::Field {
                        object, field_span, ..
                    } => {
                        out.field_refs.push((*field_span, false));
                        walk_expr_for_index(object, scopes, out);
                    }
                }
                walk_expr_for_index(value, scopes, out);
            }
            Stmt::If {
                cond,
                then_block,
                else_branch,
                ..
            } => {
                walk_expr_for_index(cond, scopes, out);
                walk_block_for_index(then_block, scopes, out);
                if let Some(eb) = else_branch {
                    match eb {
                        ElseBranch::Block(b) => walk_block_for_index(b, scopes, out),
                        ElseBranch::If(nested) => {
                            let temp = Block {
                                stmts: vec![(**nested).clone()],
                                span: nested_span(nested),
                            };
                            walk_block_for_index(&temp, scopes, out);
                        }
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
                walk_expr_for_index(iter, scopes, out);
                scopes.push(HashMap::new());
                let info = LocalBindingInfo {
                    def_span: *var_span,
                    is_param: false,
                    mutable: false,
                };
                out.local_defs.push((*var_span, var.clone(), info));
                if let Some(scope) = scopes.last_mut() {
                    scope.insert(var.clone(), info);
                }
                walk_block_for_index(body, scopes, out);
                scopes.pop();
            }
            Stmt::ForRange {
                var,
                var_span,
                start,
                end,
                body,
                ..
            } => {
                walk_expr_for_index(start, scopes, out);
                walk_expr_for_index(end, scopes, out);
                scopes.push(HashMap::new());
                let info = LocalBindingInfo {
                    def_span: *var_span,
                    is_param: false,
                    mutable: false,
                };
                out.local_defs.push((*var_span, var.clone(), info));
                if let Some(scope) = scopes.last_mut() {
                    scope.insert(var.clone(), info);
                }
                walk_block_for_index(body, scopes, out);
                scopes.pop();
            }
            Stmt::While { cond, body, .. } => {
                walk_expr_for_index(cond, scopes, out);
                walk_block_for_index(body, scopes, out);
            }
            Stmt::Return(Some(e), _) | Stmt::ExprStmt(e, _) => {
                walk_expr_for_index(e, scopes, out);
            }
            Stmt::Return(None, _) | Stmt::Break(_) | Stmt::Continue(_) => {}
            Stmt::TryCatch {
                try_block,
                catch_var,
                catch_var_span,
                catch_block,
                ..
            } => {
                walk_block_for_index(try_block, scopes, out);
                scopes.push(HashMap::new());
                let info = LocalBindingInfo {
                    def_span: *catch_var_span,
                    is_param: false,
                    mutable: false,
                };
                out.local_defs
                    .push((*catch_var_span, catch_var.clone(), info));
                if let Some(scope) = scopes.last_mut() {
                    scope.insert(catch_var.clone(), info);
                }
                walk_block_for_index(catch_block, scopes, out);
                scopes.pop();
            }
        }
    }
    scopes.pop();
}

fn nested_span(stmt: &Stmt) -> Span {
    match stmt {
        Stmt::If { span, .. }
        | Stmt::Let { span, .. }
        | Stmt::Assign { span, .. }
        | Stmt::ForIn { span, .. }
        | Stmt::ForRange { span, .. }
        | Stmt::While { span, .. }
        | Stmt::Return(_, span)
        | Stmt::Break(span)
        | Stmt::Continue(span)
        | Stmt::TryCatch { span, .. }
        | Stmt::ExprStmt(_, span) => *span,
    }
}

fn index_program(prog: &Program) -> DocAstIndex {
    let mut out = DocAstIndex::default();
    for item in &prog.items {
        match item {
            Item::Import(_) => {}
            Item::Schema(s) => {
                out.top_decls
                    .push((s.name.clone(), TopSymbolKind::Schema, s.name_span));
                for fld in &s.fields {
                    out.field_refs.push((fld.name_span, false));
                    collect_type_ann_info(&fld.ty, &mut out);
                }
            }
            Item::ExternFn(ef) => {
                out.top_decls
                    .push((ef.name.clone(), TopSymbolKind::Fn, ef.name_span));
                for p in &ef.params {
                    let info = LocalBindingInfo {
                        def_span: p.name_span,
                        is_param: true,
                        mutable: false,
                    };
                    out.local_defs.push((p.name_span, p.name.clone(), info));
                    collect_type_ann_info(&p.ty, &mut out);
                }
                if let Some(rt) = &ef.return_type {
                    collect_type_ann_info(rt, &mut out);
                }
            }
            Item::Fn(f) => {
                out.top_decls
                    .push((f.name.clone(), TopSymbolKind::Fn, f.name_span));
                let mut scopes = vec![HashMap::new()];
                for p in &f.params {
                    let info = LocalBindingInfo {
                        def_span: p.name_span,
                        is_param: true,
                        mutable: false,
                    };
                    out.local_defs.push((p.name_span, p.name.clone(), info));
                    scopes[0].insert(p.name.clone(), info);
                    collect_type_ann_info(&p.ty, &mut out);
                }
                if let Some(rt) = &f.return_type {
                    collect_type_ann_info(rt, &mut out);
                }
                walk_block_for_index(&f.body, &mut scopes, &mut out);
            }
            Item::Test(t) => {
                let mut scopes = vec![HashMap::new()];
                walk_block_for_index(&t.body, &mut scopes, &mut out);
            }
        }
    }
    out
}

fn extract_f32_shapes(msg: &str) -> Vec<Vec<String>> {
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

fn extract_vs_pair(msg: &str) -> Option<(String, String)> {
    let vs_pos = msg.find(" vs ")?;
    let before = &msg[..vs_pos];
    let after = &msg[vs_pos + 4..];
    let a_end = before.rfind('\'')?;
    let a_start = before[..a_end].rfind('\'')? + 1;
    let b_start = after.find('\'')? + 1;
    let b_end = after[b_start..].find('\'')? + b_start;
    Some((before[a_start..a_end].to_string(), after[b_start..b_end].to_string()))
}

fn extract_immutable_var_name(msg: &str) -> Option<String> {
    let start = msg.find('\'')? + 1;
    let end = msg[start..].find('\'')? + start;
    Some(msg[start..end].to_string())
}

fn span_contains_line(span: Span, line1: usize) -> bool {
    span.line == line1
}

fn is_transpose_call(expr: &Expr) -> bool {
    matches!(
        &expr.kind,
        ExprKind::Call { callee, .. }
            if matches!(&callee.kind, ExprKind::Ident(n) if n == "transpose")
    )
}

fn tensor_ctor_parts(expr: &Expr) -> Option<(&str, &[Expr])> {
    if let ExprKind::Call { callee, args } = &expr.kind {
        if let ExprKind::Ident(n) = &callee.kind {
            if matches!(n.as_str(), "zeros" | "ones" | "rand") {
                return Some((n.as_str(), args.as_slice()));
            }
        }
    }
    None
}

fn walk_stmts_collect<'a>(block: &'a Block, out: &mut Vec<&'a Stmt>) {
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
            _ => {}
        }
    }
}

fn walk_stmt_collect<'a>(stmt: &'a Stmt, out: &mut Vec<&'a Stmt>) {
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

fn walk_exprs_collect<'a>(expr: &'a Expr, out: &mut Vec<&'a Expr>) {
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
        ExprKind::Unary { expr: inner, .. } | ExprKind::Spawn(inner) => {
            walk_exprs_collect(inner, out);
        }
        ExprKind::Binary { left, right, .. } => {
            walk_exprs_collect(left, out);
            walk_exprs_collect(right, out);
        }
        ExprKind::Call { callee, args } => {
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
        _ => {}
    }
}

fn collect_all_exprs_in_stmt<'a>(stmt: &'a Stmt, out: &mut Vec<&'a Expr>) {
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

fn infer_e0304_shape(value: &Expr) -> String {
    if let ExprKind::Call { callee, args } = &value.kind {
        match &callee.kind {
            ExprKind::Field { object, field, .. } => {
                if let ExprKind::Ident(ns) = &object.kind {
                    match (ns.as_str(), field.as_str()) {
                        ("llm", "embed") => return "f32[?N, 1536]".to_string(),
                        ("llm", "embed_one") => return "f32[1536]".to_string(),
                        ("db", "load_vecs") => return "f32[?N, ?D]".to_string(),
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

fn collect_matching_dim_anns(
    ty: &TypeAnn,
    is_runtime: bool,
    old_name: &str,
    out: &mut Vec<Span>,
) {
    match ty {
        TypeAnn::List(inner, _) | TypeAnn::Task(inner, _) => {
            collect_matching_dim_anns(inner, is_runtime, old_name, out);
        }
        TypeAnn::Map(k, v, _) => {
            collect_matching_dim_anns(k, is_runtime, old_name, out);
            collect_matching_dim_anns(v, is_runtime, old_name, out);
        }
        TypeAnn::Tensor(dims, _) => {
            for d in dims {
                match (is_runtime, d) {
                    (false, DimAnn::Sym(s, sp)) if s == old_name => out.push(*sp),
                    (true, DimAnn::Runtime(s, sp)) if s == old_name => out.push(*sp),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

fn span_line_range(doc_text: &str, starts: &[usize], span: Span) -> (usize, usize) {
    let sl = span.line;
    if span.end > span.start && span.end <= doc_text.len() {
        let (el0, _) = byte_offset_to_lsp_pos(doc_text, starts, span.end);
        (sl, (el0 as usize + 1).max(sl))
    } else {
        (sl, sl)
    }
}

fn same_or_open_uri(
    path: &Path,
    open_docs: &HashMap<String, String>,
) -> Option<(String, String)> {
    for (uri, text) in open_docs {
        if let Some(op) = uri_to_path(uri) {
            if same_path_or_file(&op, path) {
                return Some((uri.clone(), text.clone()));
            }
        }
    }
    None
}

fn scan_mr_dir_recursive(
    dir: &Path,
    seen_canon: &mut HashSet<PathBuf>,
    seen_uris: &mut HashSet<String>,
    open_docs: &HashMap<String, String>,
    out: &mut Vec<(String, String)>,
    limit: usize,
) {
    if out.len() >= limit {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|d| d.path())).collect();
    paths.sort();
    for path in paths {
        if out.len() >= limit {
            break;
        }
        let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if path.is_dir() {
            if fname.starts_with('.') || matches!(fname, "target" | "node_modules") {
                continue;
            }
            scan_mr_dir_recursive(&path, seen_canon, seen_uris, open_docs, out, limit);
            continue;
        }
        if path.extension().and_then(|e| e.to_str()) != Some("mr") {
            continue;
        }
        let canon = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if !seen_canon.insert(canon) {
            continue;
        }
        if let Some((open_uri, open_text)) = same_or_open_uri(&path, open_docs) {
            if seen_uris.insert(open_uri.clone()) {
                out.push((open_uri, open_text));
            }
        } else if let Ok(text) = std::fs::read_to_string(&path) {
            let uri = path_to_uri(&path);
            if seen_uris.insert(uri.clone()) {
                out.push((uri, text));
            }
        }
    }
}

fn scan_comment_byte_ranges(text: &str) -> Vec<(usize, usize)> {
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
fn push_multiline_semantic_token(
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
            ("map", 25, "ordered key-value map[K, V]"),
            ("Task", 25, "spawned async task handle"),
            ("Request", 25, "HTTP request"),
            ("Response", 25, "HTTP response"),
            ("ProcResult", 25, "process execution result"),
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
            ("llm", 9, "LLM ask/stream/embed namespace"),
            ("http", 9, "HTTP client/server namespace"),
            ("json", 9, "JSON parse/stringify namespace"),
            ("fs", 9, "Filesystem namespace"),
            ("env", 9, "Environment variables namespace"),
            ("gguf", 9, "GGUF model weights namespace"),
            ("autograd", 9, "Reverse-mode autograd namespace"),
            ("py", 9, "Python bridge namespace"),
            ("mcp", 9, "MCP stdio/HTTP server namespace"),
            ("db", 9, "SQLite + vector BLOB store namespace"),
            ("str", 9, "String utilities namespace"),
            ("time", 9, "Clock & sleep namespace"),
            ("io", 9, "Stderr & stdin namespace"),
            ("os", 9, "Process args & exit namespace"),
            ("proc", 9, "Subprocess execution namespace"),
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
            if kind == TopSymbolKind::Schema {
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
                    Item::Test(t) => (format!("test \"{}\"", t.name), 12, t.name_span),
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

    fn handle_code_action(&self, params: &Value) -> Value {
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
                            ExprKind::Call { callee, args }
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
                            let block = match item {
                                Item::Fn(f) if {
                                    let (sl, el) = span_line_range(&doc_text, &starts, f.span);
                                    *diag_line1 >= sl && *diag_line1 <= el
                                } =>
                                {
                                    Some(&f.body)
                                }
                                Item::Test(t) if {
                                    let (sl, el) = span_line_range(&doc_text, &starts, t.span);
                                    *diag_line1 >= sl && *diag_line1 <= el
                                } =>
                                {
                                    Some(&t.body)
                                }
                                _ => None,
                            };
                            let Some(blk) = block else {
                                continue;
                            };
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
                _ => {}
            }
        }

        Value::Array(actions)
    }

    fn handle_semantic_tokens_full(&self, params: &Value) -> Value {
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
                        TopSymbolKind::Schema => {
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
                    | TokenKind::Try
                    | TokenKind::Catch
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
                                | "list"
                                | "map"
                                | "Task"
                                | "Request"
                                | "Response"
                                | "ProcResult"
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

    fn apply_lsp_text_edits(text: &str, edits: &[Value]) -> String {
        let starts = compute_line_starts(text);
        let pos_to_byte = |line0: usize, char_utf16: usize| -> usize {
            let line_start = starts[line0];
            let line_end = starts
                .get(line0 + 1)
                .map_or(text.len(), |&next| next.saturating_sub(1));
            let line_slice = &text[line_start..line_end];
            let mut acc_u16 = 0usize;
            for (byte_idx, ch) in line_slice.char_indices() {
                if acc_u16 >= char_utf16 {
                    return line_start + byte_idx;
                }
                acc_u16 += ch.len_utf16();
            }
            line_start + line_slice.len()
        };

        let mut byte_edits: Vec<(usize, usize, String)> = edits
            .iter()
            .map(|e| {
                let sl = e["range"]["start"]["line"].as_u64().unwrap() as usize;
                let sc = e["range"]["start"]["character"].as_u64().unwrap() as usize;
                let el = e["range"]["end"]["line"].as_u64().unwrap() as usize;
                let ec = e["range"]["end"]["character"].as_u64().unwrap() as usize;
                (
                    pos_to_byte(sl, sc),
                    pos_to_byte(el, ec),
                    e["newText"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        byte_edits.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
        let mut out = text.to_string();
        for (s, e, rep) in byte_edits {
            out.replace_range(s..e, &rep);
        }
        out
    }

    #[test]
    fn lsp_cross_file_references_rename_and_workspace_symbols() {
        let dir = LspTempDir::new();
        let pkg_dir = dir.0.join("deps/pkg_lib");
        fs::create_dir_all(&pkg_dir).unwrap();
        let pkg_lib = pkg_dir.join("lib.mr");
        fs::write(&pkg_lib, "fn pkg_fn(x: i64) -> i64 {\n    return x + 1\n}\n").unwrap();
        fs::write(
            dir.0.join("mora.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nentry = \"main.mr\"\n\n[dependencies]\npkg_lib = \"deps/pkg_lib/lib.mr\"\n",
        )
        .unwrap();

        let helper_path = dir.0.join("helper.mr");
        let helper_src = "schema Item {\n    label: str\n}\nfn helper_act(x: f32[2, 4]) -> f32[2, 4] {\n    let local_v = relu(x)\n    return rmsnorm(local_v, ones(4), 0.00001)\n}\n";
        fs::write(&helper_path, helper_src).unwrap();

        let main_path = dir.0.join("main.mr");
        let main_src = "import \"./helper.mr\"\nimport \"pkg_lib\"\nfn runner(x: f32[2, 4]) -> f32[2, 4] {\n    let local_v = 10\n    let it = Item { label: \"ok\" }\n    let _ = pkg_fn(local_v)\n    return helper_act(x)\n}\n";
        fs::write(&main_path, main_src).unwrap();

        let root_uri = path_to_uri(&dir.0);
        let main_uri = path_to_uri(&main_path);
        let helper_uri = path_to_uri(&helper_path);
        let pkg_uri = path_to_uri(&pkg_lib);

        let mut reqs = Vec::new();
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "rootUri": root_uri }
        })));
        reqs.extend(frame(&json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} })));
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": { "textDocument": { "uri": main_uri, "languageId": "mora", "version": 1, "text": main_src } }
        })));
        // id=2: Go to definition on package import `"pkg_lib"` (line 1)
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 2, "method": "textDocument/definition",
            "params": { "textDocument": { "uri": main_uri }, "position": { "line": 1, "character": 10 } }
        })));
        // id=3: workspace/symbol query "helper"
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 3, "method": "workspace/symbol",
            "params": { "query": "helper" }
        })));
        // id=4: references for `helper_act` on line 6 (`return helper_act(x)`, char=12)
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 4, "method": "textDocument/references",
            "params": { "textDocument": { "uri": main_uri }, "position": { "line": 6, "character": 12 }, "context": { "includeDeclaration": true } }
        })));
        // id=5: prepareRename on keyword `return` (line 6, char=5) -> null
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 5, "method": "textDocument/prepareRename",
            "params": { "textDocument": { "uri": main_uri }, "position": { "line": 6, "character": 5 } }
        })));
        // id=6: prepareRename on `helper_act` -> placeholder
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 6, "method": "textDocument/prepareRename",
            "params": { "textDocument": { "uri": main_uri }, "position": { "line": 6, "character": 12 } }
        })));
        // id=7: cross-file rename `helper_act` -> `forward_act`
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 7, "method": "textDocument/rename",
            "params": { "textDocument": { "uri": main_uri }, "position": { "line": 6, "character": 12 }, "newName": "forward_act" }
        })));
        // id=8: local rename `local_v` in main.mr -> must NOT touch helper.mr's `local_v`
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 8, "method": "textDocument/rename",
            "params": { "textDocument": { "uri": main_uri }, "position": { "line": 3, "character": 9 }, "newName": "n_val" }
        })));
        // id=9: rename with reserved keyword `fn` -> error -32602
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 9, "method": "textDocument/rename",
            "params": { "textDocument": { "uri": main_uri }, "position": { "line": 6, "character": 12 }, "newName": "fn" }
        })));
        // id=10: cross-file rename of schema `Item` -> `EntryItem` (line 4 `let it = Item { ... }`, char=14)
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 10, "method": "textDocument/rename",
            "params": { "textDocument": { "uri": main_uri }, "position": { "line": 4, "character": 14 }, "newName": "EntryItem" }
        })));
        reqs.extend(frame(&json!({ "jsonrpc": "2.0", "id": 11, "method": "shutdown", "params": null })));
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

        let caps = &find_id(1)["result"]["capabilities"];
        assert!(caps["referencesProvider"].as_bool().unwrap());
        assert!(caps["workspaceSymbolProvider"].as_bool().unwrap());
        assert!(caps["renameProvider"]["prepareProvider"].as_bool().unwrap());

        assert_eq!(find_id(2)["result"]["uri"].as_str().unwrap(), pkg_uri);

        let wsyms = find_id(3)["result"].as_array().unwrap();
        assert!(wsyms.iter().any(|s| s["name"].as_str() == Some("helper_act")));

        let refs = find_id(4)["result"].as_array().unwrap();
        assert_eq!(refs.len(), 2);
        assert!(refs.iter().any(|r| r["uri"].as_str() == Some(main_uri.as_str())));
        assert!(refs.iter().any(|r| r["uri"].as_str() == Some(helper_uri.as_str())));

        assert!(find_id(5)["result"].is_null());
        assert_eq!(
            find_id(6)["result"]["placeholder"].as_str().unwrap(),
            "helper_act"
        );

        let fn_changes = find_id(7)["result"]["changes"].as_object().unwrap();
        assert_eq!(fn_changes.len(), 2);
        let patched_main = apply_lsp_text_edits(main_src, fn_changes[&main_uri].as_array().unwrap());
        let patched_helper =
            apply_lsp_text_edits(helper_src, fn_changes[&helper_uri].as_array().unwrap());
        assert!(patched_main.contains("return forward_act(x)"));
        assert!(patched_helper.contains("fn forward_act("));

        let local_changes = find_id(8)["result"]["changes"].as_object().unwrap();
        assert_eq!(local_changes.len(), 1);
        assert!(local_changes.contains_key(&main_uri));
        let local_patched =
            apply_lsp_text_edits(main_src, local_changes[&main_uri].as_array().unwrap());
        assert!(local_patched.contains("let n_val = 10"));
        assert!(local_patched.contains("pkg_fn(n_val)"));

        assert_eq!(find_id(9)["error"]["code"].as_i64(), Some(-32602));

        let schema_changes = find_id(10)["result"]["changes"].as_object().unwrap();
        assert!(schema_changes.contains_key(&main_uri));
        assert!(schema_changes.contains_key(&helper_uri));
    }

    #[test]
    fn lsp_code_actions_quick_fixes_produce_valid_mora() {
        let dir = LspTempDir::new();
        let cases: &[(&str, &str, &str)] = &[
            (
                "e0301_transpose.mr",
                "E0301",
                "fn f(a: f32[2, 3], b: f32[5, 3]) -> f32[2, 5] {\n    return a @ b\n}\n",
            ),
            (
                "e0301_dim.mr",
                "E0301",
                "fn f() -> f32[2, 2] {\n    return zeros(2, 3) @ zeros(5, 2)\n}\n",
            ),
            (
                "e0302_dim.mr",
                "E0302",
                "fn f(a: f32[2, 4]) -> f32[2, 4] {\n    return a + zeros(4, 2)\n}\n",
            ),
            (
                "e0303_sym.mr",
                "E0303",
                "fn f(a: f32[2, M], b: f32[K, 4]) -> f32[2, 4] {\n    return a @ b\n}\n",
            ),
            (
                "e0304_boundary.mr",
                "E0304",
                "fn f(n: i64) -> f32 {\n    let z = zeros(n, 4)\n    return sum(z)\n}\n",
            ),
            (
                "e0304_embed.mr",
                "E0304",
                "fn f(docs: list[str]) -> f32 {\n    let emb = llm.embed(docs)\n    return sum(emb)\n}\n",
            ),
            (
                "e0308_mut.mr",
                "E0308",
                "fn f() -> i64 {\n    let count = 1\n    count = 2\n    return count\n}\n",
            ),
        ];

        for (fname, expected_code, code) in cases {
            let file_path = dir.0.join(fname);
            fs::write(&file_path, code).unwrap();
            let uri = path_to_uri(&file_path);

            let mut server = LspServer::new();
            server.docs.insert(uri.clone(), (*code).to_string());
            let errs = server.analyze_uri(&uri).1.unwrap_err();
            let target_diag = errs
                .iter()
                .find(|d| d.code == *expected_code)
                .unwrap_or_else(|| {
                    panic!(
                        "case {} expected {}, got {:?}",
                        fname,
                        expected_code,
                        errs.iter().map(|d| &d.code).collect::<Vec<_>>()
                    )
                });

            let diag_line0 = target_diag.line.saturating_sub(1);
            let req = json!({
                "textDocument": { "uri": uri },
                "range": {
                    "start": { "line": diag_line0, "character": 0 },
                    "end": { "line": diag_line0, "character": 80 }
                },
                "context": { "diagnostics": [] }
            });
            let actions = server.handle_code_action(&req);
            let arr = actions.as_array().unwrap();
            assert!(!arr.is_empty(), "expected quick-fix actions for {}", fname);

            let edits = arr[0]["edit"]["changes"][&uri].as_array().unwrap();
            let patched = apply_lsp_text_edits(code, edits);
            let check_res = crate::check_source(fname, &patched);
            assert!(
                check_res.is_ok(),
                "quick-fix for {} produced invalid mora:\n{}\nerrs: {:?}",
                fname,
                patched,
                check_res.err()
            );
        }
    }

    #[test]
    fn lsp_semantic_tokens_aligned_with_design_roles() {
        let dir = LspTempDir::new();
        let file_path = dir.0.join("tokens.mr");
        let code = "// top comment\n/* multi\n   comment */\nschema Row {\n    score: f32\n}\nfn layer(x: f32[Batch, 4], y: f32[?N, 4]) -> f32[Batch, ?N] {\n    let w = x @ transpose(y)\n    return w\n}\n";
        fs::write(&file_path, code).unwrap();
        let uri = path_to_uri(&file_path);

        let mut server = LspServer::new();
        server.docs.insert(uri.clone(), code.to_string());
        let resp = server.handle_semantic_tokens_full(&json!({ "textDocument": { "uri": uri } }));
        let data = resp["data"].as_array().unwrap();
        assert_eq!(data.len() % 5, 0);

        let mut decoded = Vec::new();
        let mut cur_line = 0u32;
        let mut cur_col = 0u32;
        for chunk in data.as_chunks::<5>().0 {
            let dl = chunk[0].as_u64().unwrap() as u32;
            let dc = chunk[1].as_u64().unwrap() as u32;
            let len = chunk[2].as_u64().unwrap() as u32;
            let ttype = chunk[3].as_u64().unwrap() as u32;
            let mods = chunk[4].as_u64().unwrap() as u32;
            if dl == 0 {
                cur_col += dc;
            } else {
                cur_line += dl;
                cur_col = dc;
            }
            decoded.push((cur_line, cur_col, len, ttype, mods));
        }

        // Comments: line 0 `// top comment`, lines 1-2 `/* multi\n   comment */`
        assert!(decoded.iter().any(|&(l, _, _, t, _)| l == 0 && t == ST_COMMENT));
        assert!(decoded.iter().any(|&(l, _, _, t, _)| l == 1 && t == ST_COMMENT));
        assert!(decoded.iter().any(|&(l, _, _, t, _)| l == 2 && t == ST_COMMENT));

        // Tensor dims `Batch` (`typeParameter`) & `?N` (`typeParameter` + `readonly` | `static`) on line 6
        assert!(decoded
            .iter()
            .any(|&(l, _, _, t, m)| l == 6 && t == ST_TYPE_PARAM && (m & MOD_STATIC) != 0));
        assert!(decoded.iter().any(|&(l, _, _, t, m)| l == 6
            && t == ST_TYPE_PARAM
            && (m & (MOD_READONLY | MOD_STATIC)) == (MOD_READONLY | MOD_STATIC)));

        // Matmul operator `@` on line 7 -> `operator` + `modification`
        assert!(decoded.iter().any(|&(l, _, len, t, m)| l == 7
            && len == 1
            && t == ST_OPERATOR
            && (m & MOD_MODIFICATION) != 0));
        // Schema field `score` -> `property` on line 4
        assert!(decoded.iter().any(|&(l, _, _, t, _)| l == 4 && t == ST_PROPERTY));
    }

    #[test]
    fn lsp_tahap0_1_hover_completion_and_semantic_tokens() {
        let dir = LspTempDir::new();
        let file_path = dir.0.join("tahap0_1.mr");
        let code = "fn run_tool(m: map[str, i64]) -> ProcResult {\n    let a = os.args()\n    let r = proc.run(\"echo\", a)\n    let b = str.byte_at(\"hi\", 0)\n    print(str.from_byte(b) + str(m.len()))\n    return r\n}\n";
        fs::write(&file_path, code).unwrap();
        let uri = path_to_uri(&file_path);

        let mut server = LspServer::new();
        server.docs.insert(uri.clone(), code.to_string());

        let hover_map = server.handle_hover(&json!({
            "textDocument": { "uri": uri },
            "position": { "line": 0, "character": 16 }
        }));
        assert!(hover_map["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("map[K, V]"));

        let hover_proc = server.handle_hover(&json!({
            "textDocument": { "uri": uri },
            "position": { "line": 2, "character": 18 }
        }));
        assert!(hover_proc["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("proc.run"));

        // Member completions after `os.`, `proc.`, `str.`
        let os_doc = dir.0.join("dot_os.mr");
        let os_uri = path_to_uri(&os_doc);
        server.docs.insert(os_uri.clone(), "fn main() { os. }".to_string());
        let os_comp = server.handle_completion(&json!({
            "textDocument": { "uri": os_uri },
            "position": { "line": 0, "character": 15 }
        }));
        let os_labels: Vec<&str> = os_comp
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v["label"].as_str())
            .collect();
        assert!(os_labels.contains(&"args") && os_labels.contains(&"exit"));

        let proc_doc = dir.0.join("dot_proc.mr");
        let proc_uri = path_to_uri(&proc_doc);
        server.docs.insert(proc_uri.clone(), "fn main() { proc. }".to_string());
        let proc_comp = server.handle_completion(&json!({
            "textDocument": { "uri": proc_uri },
            "position": { "line": 0, "character": 17 }
        }));
        assert!(proc_comp
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["label"].as_str() == Some("run")));

        let sem = server.handle_semantic_tokens_full(&json!({ "textDocument": { "uri": uri } }));
        let data = sem["data"].as_array().unwrap();
        assert_eq!(data.len() % 5, 0);
        assert!(data
            .as_chunks::<5>()
            .0
            .iter()
            .any(|c| c[3].as_u64() == Some(ST_TYPE as u64)));
        assert!(data
            .as_chunks::<5>()
            .0
            .iter()
            .any(|c| c[3].as_u64() == Some(ST_NAMESPACE as u64)));
    }

    #[test]
    fn lsp_uri_roundtrip_unix_and_windows() {
        assert_eq!(
            encode_path_str_to_uri("/tmp/a b/main.mr"),
            "file:///tmp/a%20b/main.mr"
        );
        assert_eq!(
            encode_path_str_to_uri(r"\\?\C:\Users\runneradmin\helper.mr"),
            "file:///C:/Users/runneradmin/helper.mr"
        );
        assert_eq!(
            encode_path_str_to_uri("C:/Users/runneradmin/helper.mr"),
            "file:///C:/Users/runneradmin/helper.mr"
        );
        assert_eq!(
            uri_to_path("file:///tmp/a%20b/main.mr"),
            Some(PathBuf::from("/tmp/a b/main.mr"))
        );
        assert_eq!(
            uri_to_path("file:///C:/Users/runneradmin/helper.mr"),
            Some(PathBuf::from("C:/Users/runneradmin/helper.mr"))
        );
        assert_eq!(
            uri_to_path("file:///c%3A/Users/runneradmin/helper.mr"),
            Some(PathBuf::from("c:/Users/runneradmin/helper.mr"))
        );
    }
}
