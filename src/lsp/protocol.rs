// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::diagnostic::{Diagnostic, Severity};
use crate::span::{SourceFile, Span};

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

pub(super) fn encode_path_str_to_uri(raw: &str) -> String {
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

pub(super) fn diag_matches_uri(diag_file: &str, uri: &str, uri_path: Option<&Path>) -> bool {
    if diag_file == uri {
        return true;
    }
    if let Some(p) = uri_path {
        return same_path_or_file(Path::new(diag_file), p);
    }
    false
}

pub(super) fn ident_at_col(line_text: &str, one_based_col: usize) -> Option<(String, usize)> {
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

pub(super) fn namespace_prefix_before(line_text: &str, one_based_start_col: usize) -> Option<String> {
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

pub(super) fn span_to_lsp_range(source: &SourceFile, span: Span, local_line: usize) -> Value {
    let start_line = local_line.saturating_sub(1);
    let start_char = span.col.saturating_sub(1);
    let end_col = source.end_col_for_span(span);
    let end_char = end_col.saturating_sub(1).max(start_char + 1);
    json!({
        "start": { "line": start_line, "character": start_char },
        "end": { "line": start_line, "character": end_char },
    })
}

pub(super) fn merged_line_for_uri(source: &SourceFile, uri: &str, zero_based_line: usize) -> usize {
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

pub(super) fn location_for_span(source: &SourceFile, default_uri: &str, span: Span) -> Value {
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

pub(super) fn diagnostic_to_lsp(d: &Diagnostic, uri_path: Option<&Path>, uri: &str) -> Value {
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


pub(super) fn compute_line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (i, b) in text.bytes().enumerate() {
        if b == b'\n' {
            starts.push(i + 1);
        }
    }
    starts
}

pub(super) fn byte_offset_to_lsp_pos(text: &str, starts: &[usize], offset: usize) -> (u32, u32) {
    let clamped = offset.min(text.len());
    let line_idx = starts
        .partition_point(|&s| s <= clamped)
        .saturating_sub(1);
    let line_start = starts[line_idx];
    let prefix = text.get(line_start..clamped).unwrap_or("");
    let char_utf16 = prefix.encode_utf16().count() as u32;
    (line_idx as u32, char_utf16)
}

pub(super) fn byte_range_to_lsp_range(text: &str, starts: &[usize], start: usize, end: usize) -> Value {
    let (sl, sc) = byte_offset_to_lsp_pos(text, starts, start);
    let clamped_end = end.max(start);
    let (el, ec) = byte_offset_to_lsp_pos(text, starts, clamped_end);
    json!({
        "start": { "line": sl, "character": sc },
        "end": { "line": el, "character": ec },
    })
}

pub(super) fn span_to_exact_lsp_range(doc_src: &SourceFile, span: Span) -> Value {
    if span.end > span.start && span.end <= doc_src.content.len() {
        let starts = compute_line_starts(&doc_src.content);
        return byte_range_to_lsp_range(&doc_src.content, &starts, span.start, span.end);
    }
    span_to_lsp_range(doc_src, span, span.line)
}


pub(super) fn same_or_open_uri(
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

pub(super) fn scan_mr_dir_recursive(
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

