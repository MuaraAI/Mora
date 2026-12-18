// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::BTreeMap;
use std::io::Write as _;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::diagnostic::RuntimeError;
use crate::value::{HttpRequest, HttpResponse};

use super::RuntimeClient;

pub(super) const MAX_FAST_HTTP_HEADER_BYTES: usize = 64 * 1024;
pub(super) const MAX_FAST_HTTP_BODY_BYTES: usize = 64 * 1024 * 1024;
pub(super) const MAX_IDLE_PER_HOST: usize = 8;
pub(super) const IDLE_POOL_TTL: Duration = Duration::from_secs(30);

pub(super) fn has_proxy_env() -> bool {
    ["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"]
        .iter()
        .any(|var| {
            std::env::var(var)
                .map(|val| !val.trim().is_empty())
                .unwrap_or(false)
        })
}

pub(super) fn parse_plain_http_url(url: &str) -> Option<(String, u16, String, String)> {
    if has_proxy_env() {
        return None;
    }
    if !url.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("http://")) {
        return None;
    }
    let rest = &url[7..];
    let without_frag = rest.split_once('#').map(|(before, _)| before).unwrap_or(rest);
    if without_frag
        .bytes()
        .any(|b| b < 0x20 || b == 0x7f || b == b' ' || b == b'\t')
    {
        return None;
    }

    let split_idx = without_frag.find(['/', '?']);
    let (authority, path_and_query) = match split_idx {
        Some(idx) => {
            let auth = &without_frag[..idx];
            let tail = &without_frag[idx..];
            let pq = if tail.starts_with('/') {
                tail.to_string()
            } else {
                format!("/{}", tail)
            };
            (auth, pq)
        }
        None => (without_frag, "/".to_string()),
    };

    if authority.is_empty() || authority.contains('@') {
        return None;
    }

    if authority.starts_with('[') {
        let close_idx = authority.find(']')?;
        let host = &authority[1..close_idx];
        if host.is_empty() {
            return None;
        }
        let suffix = &authority[close_idx + 1..];
        let port = if suffix.is_empty() {
            80
        } else {
            let p_str = suffix.strip_prefix(':')?;
            p_str.parse::<u16>().ok().filter(|p| *p != 0)?
        };
        let host_header = if port == 80 {
            format!("[{}]", host)
        } else {
            format!("[{}]:{}", host, port)
        };
        Some((host.to_string(), port, host_header, path_and_query))
    } else {
        if authority.contains(']') || authority.bytes().filter(|&b| b == b':').count() > 1 {
            return None;
        }
        if let Some((host, p_str)) = authority.split_once(':') {
            if host.is_empty() || p_str.is_empty() {
                return None;
            }
            let port = p_str.parse::<u16>().ok().filter(|p| *p != 0)?;
            let host_header = if port == 80 {
                host.to_string()
            } else {
                format!("{}:{}", host, port)
            };
            Some((host.to_string(), port, host_header, path_and_query))
        } else {
            Some((authority.to_string(), 80, authority.to_string(), path_and_query))
        }
    }
}

pub(super) fn decode_chunked_body_with_consumed(raw: &[u8]) -> Result<Option<(Vec<u8>, usize)>, String> {
    let mut pos = 0usize;
    let mut out = Vec::new();
    loop {
        let Some(rel_crlf) = raw[pos..].windows(2).position(|w| w == b"\r\n") else {
            return Ok(None);
        };
        let line_end = pos + rel_crlf;
        let size_line = std::str::from_utf8(&raw[pos..line_end])
            .map_err(|_| "header ukuran chunk HTTP bukan UTF-8 valid".to_string())?;
        let hex_part = size_line.split(';').next().unwrap_or("").trim();
        if hex_part.is_empty() {
            return Err("ukuran chunk HTTP kosong".to_string());
        }
        let chunk_size = usize::from_str_radix(hex_part, 16)
            .map_err(|_| format!("ukuran chunk HTTP tidak valid: '{}'", hex_part))?;
        pos = line_end + 2;

        if chunk_size == 0 {
            if raw[pos..].starts_with(b"\r\n") {
                return Ok(Some((out, pos + 2)));
            }
            if let Some(rel_end) = raw[pos..].windows(4).position(|w| w == b"\r\n\r\n") {
                return Ok(Some((out, pos + rel_end + 4)));
            }
            return Ok(None);
        }

        if out.len().saturating_add(chunk_size) > MAX_FAST_HTTP_BODY_BYTES {
            return Err("ukuran body response HTTP melebihi batas 64 MiB".to_string());
        }
        let data_end = pos
            .checked_add(chunk_size)
            .ok_or_else(|| "ukuran chunk HTTP overflow".to_string())?;
        let after_crlf = data_end
            .checked_add(2)
            .ok_or_else(|| "ukuran chunk HTTP overflow".to_string())?;
        if after_crlf > raw.len() {
            return Ok(None);
        }
        if &raw[data_end..after_crlf] != b"\r\n" {
            return Err("chunk HTTP tidak diakhiri CRLF".to_string());
        }
        out.extend_from_slice(&raw[pos..data_end]);
        pos = after_crlf;
    }
}

#[cfg(test)]
pub(super) fn decode_chunked_body(raw: &[u8]) -> Result<Option<Vec<u8>>, String> {
    Ok(decode_chunked_body_with_consumed(raw)?.map(|(body, _)| body))
}

fn is_http_tchar(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'!' | b'#'
                | b'$'
                | b'%'
                | b'&'
                | b'\''
                | b'*'
                | b'+'
                | b'-'
                | b'.'
                | b'^'
                | b'_'
                | b'`'
                | b'|'
                | b'~'
        )
}

pub fn validate_http_method(method: &str) -> Result<String, RuntimeError> {
    if method.is_empty() || !method.bytes().all(is_http_tchar) {
        return Err(RuntimeError::new(
            "http",
            format!("method HTTP tidak valid: '{}'", method),
        ));
    }
    Ok(method.to_ascii_uppercase())
}

pub fn validate_http_header_pair(name: &str, value: &str) -> Result<(String, String), RuntimeError> {
    if name.is_empty() || !name.bytes().all(is_http_tchar) {
        return Err(RuntimeError::new(
            "http",
            format!("nama header HTTP tidak valid: '{}'", name),
        ));
    }
    if value
        .bytes()
        .any(|b| b == b'\r' || b == b'\n' || b == 0 || (b < 0x20 && b != b'\t') || b == 0x7f)
    {
        return Err(RuntimeError::new(
            "http",
            format!("nilai header HTTP '{}' mengandung karakter kontrol ilegal", name),
        ));
    }
    Ok((name.to_string(), value.to_string()))
}

/// Joins a repeated header value. Set-Cookie cannot be comma-joined (Expires
/// contains a comma), so repeats are newline-separated; the server side splits them back.
pub fn fold_header_value(name: &str, existing: &mut String, val: &str) {
    if name.eq_ignore_ascii_case("set-cookie") {
        existing.push('\n');
    } else if !existing.is_empty() && !val.is_empty() {
        existing.push_str(", ");
    }
    existing.push_str(val);
}

pub(super) fn is_sensitive_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "authorization" | "proxy-authorization" | "x-api-key" | "cookie" | "set-cookie"
    )
}

pub(super) struct ParsedHttpHead {
    pub(super) status: u16,
    pub(super) is_chunked: bool,
    pub(super) content_length: Option<usize>,
    pub(super) content_type: String,
    pub(super) headers: BTreeMap<String, String>,
    pub(super) server_wants_close: bool,
    pub(super) header_end_pos: usize,
}

pub(super) fn build_http1_request(
    method: &str,
    path_and_query: &str,
    host_header: &str,
    accept: Option<&str>,
    content_type: Option<&str>,
    bearer: Option<&str>,
    body: Option<&str>,
) -> Vec<u8> {
    let mut headers = Vec::new();
    if let Some(acc) = accept {
        headers.push(("Accept".to_string(), acc.to_string()));
    }
    if let Some(token) = bearer {
        headers.push(("Authorization".to_string(), format!("Bearer {}", token)));
    }
    if let Some(ct) = content_type {
        headers.push(("Content-Type".to_string(), ct.to_string()));
    }
    build_http1_request_custom(method, path_and_query, host_header, &headers, body)
}

pub(super) fn build_http1_request_custom(
    method: &str,
    path_and_query: &str,
    host_header: &str,
    headers: &[(String, String)],
    body: Option<&str>,
) -> Vec<u8> {
    build_http1_request_bytes(
        method,
        path_and_query,
        host_header,
        headers,
        body.map(str::as_bytes),
    )
}

pub(super) fn build_http1_request_bytes(
    method: &str,
    path_and_query: &str,
    host_header: &str,
    headers: &[(String, String)],
    body: Option<&[u8]>,
) -> Vec<u8> {
    let body_bytes = body.unwrap_or(&[]);
    let mut req_buf =
        Vec::with_capacity(280 + path_and_query.len() + headers.len() * 32 + body_bytes.len());
    let _ = write!(
        &mut req_buf,
        "{} {} HTTP/1.1\r\nHost: {}\r\nAccept-Encoding: identity\r\nConnection: keep-alive\r\n",
        method, path_and_query, host_header
    );
    for (k, v) in headers {
        if k.eq_ignore_ascii_case("host")
            || k.eq_ignore_ascii_case("content-length")
            || k.eq_ignore_ascii_case("transfer-encoding")
            || k.eq_ignore_ascii_case("connection")
            || k.eq_ignore_ascii_case("accept-encoding")
        {
            continue;
        }
        let _ = write!(&mut req_buf, "{}: {}\r\n", k, v);
    }
    if body.is_some() || matches!(method, "POST" | "PUT" | "PATCH") {
        let _ = write!(&mut req_buf, "Content-Length: {}\r\n", body_bytes.len());
    }
    req_buf.extend_from_slice(b"\r\n");
    if !body_bytes.is_empty() {
        req_buf.extend_from_slice(body_bytes);
    }
    req_buf
}

pub(super) fn parse_http1_head(
    buf: &[u8],
    header_end_pos: usize,
    err_kind: &'static str,
    safe_url: &str,
    secret: &str,
    fallback_redirects: bool,
) -> Result<Option<ParsedHttpHead>, RuntimeError> {
    let redact = |msg: String| RuntimeClient::redact_secret(&msg, secret);
    let header_str = std::str::from_utf8(&buf[..header_end_pos]).map_err(|_| {
        RuntimeError::new(
            err_kind,
            redact(format!("header HTTP {} bukan UTF-8 valid", safe_url)),
        )
    })?;
    let mut lines = header_str.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let mut status_parts = status_line.split_whitespace();
    let proto = status_parts.next().unwrap_or("");
    let code_str = status_parts.next().unwrap_or("");
    if !proto.starts_with("HTTP/1.") {
        return Ok(None);
    }
    let status = code_str.parse::<u16>().map_err(|_| {
        RuntimeError::new(
            err_kind,
            redact(format!(
                "status HTTP tidak valid dari {}: '{}'",
                safe_url, status_line
            )),
        )
    })?;

    if fallback_redirects && matches!(status, 301 | 302 | 303 | 307 | 308) {
        return Ok(None);
    }

    let is_http10 = proto == "HTTP/1.0";
    let mut has_conn_close = false;
    let mut has_conn_keep_alive = false;
    let mut is_chunked = false;
    let mut content_length: Option<usize> = None;
    let mut content_type = String::new();
    let mut headers = BTreeMap::new();

    for line in lines {
        if let Some((name, val)) = line.split_once(':') {
            let key = name.trim();
            let val_trim = val.trim();
            let lower = key.to_ascii_lowercase();
            headers
                .entry(lower.clone())
                .and_modify(|existing: &mut String| fold_header_value(&lower, existing, val_trim))
                .or_insert_with(|| val_trim.to_string());

            if key.eq_ignore_ascii_case("content-encoding") {
                let ce = val_trim.to_ascii_lowercase();
                if !ce.is_empty() && ce != "identity" {
                    return Ok(None);
                }
            } else if key.eq_ignore_ascii_case("transfer-encoding") {
                if val_trim.to_ascii_lowercase().contains("chunked") {
                    is_chunked = true;
                }
            } else if key.eq_ignore_ascii_case("content-length") {
                let parsed_cl = val_trim.parse::<usize>().map_err(|_| {
                    RuntimeError::new(
                        err_kind,
                        redact(format!(
                            "Content-Length response tidak valid: '{}'",
                            val_trim
                        )),
                    )
                })?;
                if parsed_cl > MAX_FAST_HTTP_BODY_BYTES {
                    return Err(RuntimeError::new(
                        err_kind,
                        "ukuran body response HTTP melebihi batas 64 MiB",
                    ));
                }
                content_length = Some(parsed_cl);
            } else if key.eq_ignore_ascii_case("content-type") {
                content_type = val_trim.to_string();
            } else if key.eq_ignore_ascii_case("connection") {
                for tok in val_trim.split(',') {
                    let t = tok.trim();
                    if t.eq_ignore_ascii_case("close") {
                        has_conn_close = true;
                    } else if t.eq_ignore_ascii_case("keep-alive") {
                        has_conn_keep_alive = true;
                    }
                }
            }
        }
    }

    let server_wants_close = has_conn_close || (is_http10 && !has_conn_keep_alive);
    Ok(Some(ParsedHttpHead {
        status,
        is_chunked,
        content_length,
        content_type,
        headers,
        server_wants_close,
        header_end_pos,
    }))
}

pub(super) async fn read_fast_http_body(
    stream: &mut TcpStream,
    buf: &mut Vec<u8>,
    head: &ParsedHttpHead,
    method: &str,
    err_kind: &'static str,
    safe_url: &str,
    secret: &str,
) -> Result<(Vec<u8>, bool), RuntimeError> {
    let redact = |msg: String| RuntimeClient::redact_secret(&msg, secret);
    let body_start = head.header_end_pos + 4;
    if matches!(head.status, 204 | 304) || method == "HEAD" {
        let clean = buf.len() == body_start;
        return Ok((Vec::new(), clean));
    }
    if head.is_chunked {
        loop {
            if let Some((decoded, consumed)) =
                decode_chunked_body_with_consumed(&buf[body_start..]).map_err(|e| {
                    RuntimeError::new(
                        err_kind,
                        redact(format!("response chunked {} tidak valid: {}", safe_url, e)),
                    )
                })?
            {
                let clean = body_start + consumed == buf.len();
                return Ok((decoded, clean));
            }
            if buf.len().saturating_sub(body_start) > MAX_FAST_HTTP_BODY_BYTES {
                return Err(RuntimeError::new(
                    err_kind,
                    "ukuran body response HTTP melebihi batas 64 MiB",
                ));
            }
            if buf.capacity() - buf.len() < 4096 {
                buf.reserve(4096);
            }
            let n = stream.read_buf(buf).await.map_err(|e| {
                RuntimeError::new(
                    err_kind,
                    redact(format!("gagal membaca body response {}: {}", safe_url, e)),
                )
            })?;
            if n == 0 {
                return Err(RuntimeError::new(
                    err_kind,
                    redact(format!(
                        "response chunked {} terpotong sebelum akhir stream",
                        safe_url
                    )),
                ));
            }
        }
    }
    if let Some(cl) = head.content_length {
        let needed = body_start
            .checked_add(cl)
            .ok_or_else(|| RuntimeError::new(err_kind, "ukuran body response HTTP overflow"))?;
        if buf.len() < needed {
            buf.reserve(needed - buf.len());
        }
        while buf.len() < needed {
            let n = stream.read_buf(buf).await.map_err(|e| {
                RuntimeError::new(
                    err_kind,
                    redact(format!("gagal membaca body response {}: {}", safe_url, e)),
                )
            })?;
            if n == 0 {
                return Err(RuntimeError::new(
                    err_kind,
                    redact(format!(
                        "body response {} terpotong sebelum Content-Length terpenuhi",
                        safe_url
                    )),
                ));
            }
        }
        let clean = buf.len() == needed;
        buf.truncate(needed);
        buf.drain(..body_start);
        return Ok((std::mem::take(buf), clean));
    }
    loop {
        if buf.len().saturating_sub(body_start) > MAX_FAST_HTTP_BODY_BYTES {
            return Err(RuntimeError::new(
                err_kind,
                "ukuran body response HTTP melebihi batas 64 MiB",
            ));
        }
        if buf.capacity() - buf.len() < 4096 {
            buf.reserve(4096);
        }
        let n = stream.read_buf(buf).await.map_err(|e| {
            RuntimeError::new(
                err_kind,
                redact(format!("gagal membaca body response {}: {}", safe_url, e)),
            )
        })?;
        if n == 0 {
            break;
        }
    }
    buf.drain(..body_start);
    Ok((std::mem::take(buf), false))
}

const MAX_HTTP_HEADER_BYTES: usize = 64 * 1024;
const MAX_HTTP_BODY_BYTES: usize = 10 * 1024 * 1024;

pub async fn read_http_request_buffered(
    stream: &mut TcpStream,
    pending: &mut Vec<u8>,
) -> Result<Option<(HttpRequest, bool)>, String> {
    let mut tmp = [0u8; 2048];
    let header_end = loop {
        if let Some(pos) = pending.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if pending.len() > MAX_HTTP_HEADER_BYTES {
            return Err("ukuran header HTTP melebihi batas 64 KiB".to_string());
        }
        let n = stream
            .read(&mut tmp)
            .await
            .map_err(|e| format!("gagal membaca socket HTTP: {}", e))?;
        if n == 0 {
            if pending.is_empty() {
                return Ok(None);
            }
            return Err("koneksi HTTP ditutup sebelum header lengkap".to_string());
        }
        pending.extend_from_slice(&tmp[..n]);
    };

    let header_text = String::from_utf8_lossy(&pending[..header_end]);
    let mut lines = header_text.split("\r\n");
    let req_line = lines.next().unwrap_or("").trim();
    if req_line.is_empty() {
        return Err("request line HTTP kosong".to_string());
    }
    let mut parts = req_line.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| "method HTTP tidak ditemukan".to_string())?
        .to_string();
    let target = parts
        .next()
        .ok_or_else(|| "target path HTTP tidak ditemukan".to_string())?;
    let proto = parts.next().unwrap_or("HTTP/1.1");
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target.to_string(), String::new()),
    };

    let mut headers = BTreeMap::new();
    let mut content_length = 0usize;
    let mut has_content_length = false;
    let mut has_conn_close = false;
    let mut has_conn_keep_alive = false;
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key == "transfer-encoding" {
                return Err("Transfer-Encoding pada request HTTP server tidak didukung".to_string());
            } else if key == "content-length" {
                if has_content_length {
                    return Err("header Content-Length duplikat ditolak".to_string());
                }
                has_content_length = true;
                content_length = val
                    .parse::<usize>()
                    .map_err(|_| format!("Content-Length tidak valid: '{}'", val))?;
                if content_length > MAX_HTTP_BODY_BYTES {
                    return Err("ukuran body HTTP melebihi batas 10 MiB".to_string());
                }
            } else if key == "connection" {
                for tok in val.split(',') {
                    let t = tok.trim();
                    if t.eq_ignore_ascii_case("close") {
                        has_conn_close = true;
                    } else if t.eq_ignore_ascii_case("keep-alive") {
                        has_conn_keep_alive = true;
                    }
                }
            }
            headers.insert(key, val);
        }
    }

    let keep_alive = if has_conn_close {
        false
    } else if proto == "HTTP/1.0" {
        has_conn_keep_alive
    } else {
        true
    };

    let total_needed = header_end
        .checked_add(content_length)
        .ok_or_else(|| "ukuran body HTTP overflow".to_string())?;
    while pending.len() < total_needed {
        let n = stream
            .read(&mut tmp)
            .await
            .map_err(|e| format!("gagal membaca body HTTP: {}", e))?;
        if n == 0 {
            return Err("body HTTP terpotong sebelum Content-Length terpenuhi".to_string());
        }
        pending.extend_from_slice(&tmp[..n]);
        if pending.len() - header_end > MAX_HTTP_BODY_BYTES {
            return Err("ukuran body HTTP melebihi batas 10 MiB".to_string());
        }
    }

    let body = String::from_utf8_lossy(&pending[header_end..total_needed]).into_owned();
    pending.drain(..total_needed);

    Ok(Some((
        HttpRequest {
            method,
            path,
            query,
            body,
            headers,
        },
        keep_alive,
    )))
}

pub async fn read_http_request(stream: &mut TcpStream) -> Result<Option<HttpRequest>, String> {
    let mut pending = Vec::with_capacity(2048);
    Ok(read_http_request_buffered(stream, &mut pending)
        .await?
        .map(|(req, _)| req))
}

pub fn http_status_reason(status: i64) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

pub async fn write_http_response_with_keep_alive(
    stream: &mut TcpStream,
    resp: &HttpResponse,
    keep_alive: bool,
) -> std::io::Result<()> {
    let _ = stream.set_nodelay(true);
    let reason = http_status_reason(resp.status);
    let mut wire = Vec::with_capacity(
        160 + resp.content_type.len() + resp.headers.len() * 32 + resp.body.len(),
    );
    let safe_ct = validate_http_header_pair("content-type", &resp.content_type)
        .map(|(_, v)| v)
        .unwrap_or_else(|_| "text/plain; charset=utf-8".to_string());
    let _ = write!(
        &mut wire,
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n",
        resp.status,
        reason,
        safe_ct,
        resp.body.len()
    );
    for (k, v) in &resp.headers {
        let lower = k.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "content-type" | "content-length" | "connection" | "keep-alive" | "transfer-encoding"
        ) {
            continue;
        }
        for line in v.split('\n').filter(|l| !l.is_empty()) {
            if let Ok((vk, vv)) = validate_http_header_pair(k, line) {
                let _ = write!(&mut wire, "{}: {}\r\n", vk, vv);
            }
        }
    }
    if keep_alive {
        wire.extend_from_slice(b"Connection: keep-alive\r\nKeep-Alive: timeout=30, max=1000\r\n\r\n");
    } else {
        wire.extend_from_slice(b"Connection: close\r\n\r\n");
    }
    wire.extend_from_slice(resp.body.as_bytes());
    stream.write_all(&wire).await?;
    stream.flush().await?;
    if keep_alive {
        Ok(())
    } else {
        stream.shutdown().await
    }
}

pub async fn write_http_response(
    stream: &mut TcpStream,
    resp: &HttpResponse,
) -> std::io::Result<()> {
    write_http_response_with_keep_alive(stream, resp, false).await
}

pub fn multipart_encode(
    boundary: &str,
    fields: &[(String, String)],
    files: &[(String, Vec<u8>)],
) -> Vec<u8> {
    let mut out = Vec::new();
    for (k, v) in fields {
        let _ = write!(
            &mut out,
            "--{}\r\nContent-Disposition: form-data; name=\"{}\"\r\n\r\n{}\r\n",
            boundary, k, v
        );
    }
    for (k, data) in files {
        let _ = write!(
            &mut out,
            "--{}\r\nContent-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\nContent-Type: application/octet-stream\r\n\r\n",
            boundary, k, k
        );
        out.extend_from_slice(data);
        out.extend_from_slice(b"\r\n");
    }
    let _ = write!(&mut out, "--{}--\r\n", boundary);
    out
}

pub fn multipart_parse(boundary: &str, body: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    if boundary.is_empty() {
        return Err("boundary multipart tidak boleh kosong".to_string());
    }
    let delim = format!("--{}", boundary);
    let dbytes = delim.as_bytes();
    let mut out = Vec::new();

    let mut pos = 0usize;
    while let Some(rel) = body[pos..].windows(dbytes.len()).position(|w| w == dbytes) {
        let start = pos + rel + dbytes.len();
        if start + 2 <= body.len() && &body[start..start + 2] == b"--" {
            break;
        }
        let after_nl = if start + 2 <= body.len() && &body[start..start + 2] == b"\r\n" {
            start + 2
        } else if start < body.len() && body[start] == b'\n' {
            start + 1
        } else {
            pos = start;
            continue;
        };

        let Some(hdr_end_rel) = body[after_nl..].windows(4).position(|w| w == b"\r\n\r\n") else {
            return Err("header part multipart tidak lengkap".to_string());
        };
        let hdr_str = String::from_utf8_lossy(&body[after_nl..after_nl + hdr_end_rel]);
        let content_start = after_nl + hdr_end_rel + 4;
        let Some(next_rel) = body[content_start..]
            .windows(dbytes.len())
            .position(|w| w == dbytes)
        else {
            return Err("boundary penutup multipart tidak ditemukan".to_string());
        };
        let mut content_end = content_start + next_rel;
        if content_end >= 2 && &body[content_end - 2..content_end] == b"\r\n" {
            content_end -= 2;
        } else if content_end >= 1 && body[content_end - 1] == b'\n' {
            content_end -= 1;
        }

        let mut field_name = String::new();
        for line in hdr_str.lines() {
            if line.to_ascii_lowercase().starts_with("content-disposition:") {
                if let Some(np) = line.find("name=\"") {
                    let rest = &line[np + 6..];
                    if let Some(eq) = rest.find('"') {
                        field_name = rest[..eq].to_string();
                    }
                }
            }
        }
        if !field_name.is_empty() {
            out.push((field_name, body[content_start..content_end].to_vec()));
        }
        pos = content_start + next_rel;
    }
    Ok(out)
}

pub fn parse_cookies(header_val: &str) -> std::collections::BTreeMap<String, String> {
    let mut out = std::collections::BTreeMap::new();
    for seg in header_val.split(';') {
        let trimmed = seg.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let name = k.trim();
            if name.is_empty() {
                continue;
            }
            let lower = name.to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "path" | "domain" | "expires" | "max-age" | "samesite" | "secure" | "httponly"
            ) {
                continue;
            }
            out.insert(name.to_string(), v.trim().to_string());
        }
    }
    out
}

pub fn format_cookie_header(cookies: &std::collections::BTreeMap<String, String>) -> String {
    cookies
        .iter()
        .map(|(k, v)| format!("{}={}", k, v))
        .collect::<Vec<_>>()
        .join("; ")
}
