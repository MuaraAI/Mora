// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::Write as _;
use std::rc::Rc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value as JsonValue};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::checker::SchemaDef;
use crate::diagnostic::RuntimeError;
use crate::hybrid::HybridNativeArtifact;
use crate::tensor::Tensor;
use crate::types::{Dim, Type};
use crate::value::{HttpRequest, HttpResponse, MapKey, Value};

const MAX_FAST_HTTP_HEADER_BYTES: usize = 64 * 1024;
const MAX_FAST_HTTP_BODY_BYTES: usize = 64 * 1024 * 1024;
const MAX_IDLE_PER_HOST: usize = 8;
const IDLE_POOL_TTL: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Default)]
pub struct RuntimeConfig {
    pub trace: bool,
    pub args: Vec<String>,
    pub hybrid: Option<HybridNativeArtifact>,
}

type HttpPoolMap = HashMap<(String, u16), Vec<(TcpStream, Instant)>>;
type BoxedHttpResponseFuture<'a> =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<(u16, String), RuntimeError>> + 'a>>;

type BoxedFullHttpResponseFuture<'a> = std::pin::Pin<
    Box<dyn std::future::Future<Output = Result<HttpResponse, RuntimeError>> + 'a>,
>;

fn redact_secrets(input: &str, secrets: &[String]) -> String {
    let mut out = input.to_string();
    for s in secrets {
        if !s.is_empty() {
            out = out.replace(s, "***");
        }
    }
    out
}

pub struct SseStreamHandle {
    inner: SseStreamInner,
}

enum SseStreamInner {
    Tcp {
        stream: TcpStream,
        initial_tail: Vec<u8>,
        initial_fed: bool,
        is_chunked: bool,
        has_content_length: bool,
        remaining_cl: usize,
        chunk_dec: Option<ChunkedStreamDecoder>,
        parser: GenericSseParser,
        pending: VecDeque<SseEvent>,
        eof: bool,
        safe_url: String,
        secrets: Vec<String>,
    },
    #[cfg(feature = "tls")]
    Reqwest {
        resp: reqwest::Response,
        parser: GenericSseParser,
        pending: VecDeque<SseEvent>,
        eof: bool,
        safe_url: String,
        secrets: Vec<String>,
    },
}

impl SseStreamHandle {
    fn from_tcp(
        stream: TcpStream,
        mut buf: Vec<u8>,
        head: &ParsedHttpHead,
        safe_url: String,
        secrets: Vec<String>,
    ) -> Self {
        let body_start = head.header_end_pos + 4;
        if body_start <= buf.len() {
            buf.drain(..body_start);
        } else {
            buf.clear();
        }
        let chunk_dec = if head.is_chunked {
            Some(ChunkedStreamDecoder::new(&buf))
        } else {
            None
        };
        let initial_tail = if head.is_chunked { Vec::new() } else { buf };
        Self {
            inner: SseStreamInner::Tcp {
                stream,
                initial_tail,
                initial_fed: false,
                is_chunked: head.is_chunked,
                has_content_length: head.content_length.is_some(),
                remaining_cl: head.content_length.unwrap_or(0),
                chunk_dec,
                parser: GenericSseParser::new(),
                pending: VecDeque::new(),
                eof: false,
                safe_url,
                secrets,
            },
        }
    }

    pub async fn next_event(&mut self) -> Result<Option<SseEvent>, RuntimeError> {
        loop {
            match &mut self.inner {
                SseStreamInner::Tcp {
                    stream,
                    initial_tail,
                    initial_fed,
                    is_chunked,
                    has_content_length,
                    remaining_cl,
                    chunk_dec,
                    parser,
                    pending,
                    eof,
                    safe_url,
                    secrets,
                } => {
                    if let Some(ev) = pending.pop_front() {
                        return Ok(Some(ev));
                    }
                    if *eof {
                        return Ok(None);
                    }
                    if !*initial_fed {
                        *initial_fed = true;
                        if *is_chunked {
                            if let Some(dec) = chunk_dec.as_mut() {
                                let decoded = dec.push(&[]).map_err(|e| {
                                    RuntimeError::new(
                                        "http",
                                        redact_secrets(
                                            &format!("stream SSE {} tidak valid: {}", safe_url, e),
                                            secrets,
                                        ),
                                    )
                                })?;
                                if !decoded.is_empty() {
                                    pending.extend(parser.push_bytes(&decoded));
                                }
                                if dec.is_done() {
                                    pending.extend(parser.finish());
                                    *eof = true;
                                }
                            }
                        } else {
                            let tail = std::mem::take(initial_tail);
                            if *has_content_length {
                                let take = tail.len().min(*remaining_cl);
                                if take > 0 {
                                    pending.extend(parser.push_bytes(&tail[..take]));
                                    *remaining_cl -= take;
                                }
                                if *remaining_cl == 0 {
                                    pending.extend(parser.finish());
                                    *eof = true;
                                }
                            } else if !tail.is_empty() {
                                pending.extend(parser.push_bytes(&tail));
                            }
                        }
                        continue;
                    }

                    let mut tmp = [0u8; 4096];
                    let read_slice = if *has_content_length {
                        let want = (*remaining_cl).min(tmp.len());
                        if want == 0 {
                            pending.extend(parser.finish());
                            *eof = true;
                            continue;
                        }
                        &mut tmp[..want]
                    } else {
                        &mut tmp[..]
                    };
                    let n = stream.read(read_slice).await.map_err(|e| {
                        RuntimeError::new(
                            "http",
                            redact_secrets(
                                &format!("gagal membaca stream SSE {}: {}", safe_url, e),
                                secrets,
                            ),
                        )
                    })?;
                    if n == 0 {
                        pending.extend(parser.finish());
                        *eof = true;
                        continue;
                    }
                    if *is_chunked {
                        if let Some(dec) = chunk_dec.as_mut() {
                            let decoded = dec.push(&tmp[..n]).map_err(|e| {
                                RuntimeError::new(
                                    "http",
                                    redact_secrets(
                                        &format!("stream SSE {} tidak valid: {}", safe_url, e),
                                        secrets,
                                    ),
                                )
                            })?;
                            if !decoded.is_empty() {
                                pending.extend(parser.push_bytes(&decoded));
                            }
                            if dec.is_done() {
                                pending.extend(parser.finish());
                                *eof = true;
                            }
                        }
                    } else if *has_content_length {
                        pending.extend(parser.push_bytes(&tmp[..n]));
                        *remaining_cl -= n;
                        if *remaining_cl == 0 {
                            pending.extend(parser.finish());
                            *eof = true;
                        }
                    } else {
                        pending.extend(parser.push_bytes(&tmp[..n]));
                    }
                }
                #[cfg(feature = "tls")]
                SseStreamInner::Reqwest {
                    resp,
                    parser,
                    pending,
                    eof,
                    safe_url,
                    secrets,
                } => {
                    if let Some(ev) = pending.pop_front() {
                        return Ok(Some(ev));
                    }
                    if *eof {
                        return Ok(None);
                    }
                    match resp.chunk().await.map_err(|e| {
                        RuntimeError::new(
                            "http",
                            redact_secrets(
                                &format!("gagal membaca chunk SSE {}: {}", safe_url, e),
                                secrets,
                            ),
                        )
                    })? {
                        Some(chunk) => {
                            pending.extend(parser.push_bytes(&chunk));
                        }
                        None => {
                            pending.extend(parser.finish());
                            *eof = true;
                        }
                    }
                }
            }
        }
    }
}

pub struct RuntimeClient {
    #[cfg(feature = "tls")]
    http: RefCell<Option<reqwest::Client>>,
    pool: RefCell<HttpPoolMap>,
    reused_conns: Cell<usize>,
    pub trace: bool,
}

pub fn parse_dotenv_lines(content: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for raw_line in content.lines() {
        let mut line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("export ") {
            line = rest.trim_start();
        }
        let Some((raw_key, raw_val)) = line.split_once('=') else {
            continue;
        };
        let key = raw_key.trim();
        if key.is_empty()
            || key.as_bytes()[0].is_ascii_digit()
            || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            continue;
        }
        let v = raw_val.trim();
        let val = if let Some(inner) = v.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
            let mut decoded = String::with_capacity(inner.len());
            let mut chars = inner.chars();
            while let Some(ch) = chars.next() {
                if ch == '\\' {
                    match chars.next() {
                        Some('n') => decoded.push('\n'),
                        Some('r') => decoded.push('\r'),
                        Some('t') => decoded.push('\t'),
                        Some('"') => decoded.push('"'),
                        Some('\\') => decoded.push('\\'),
                        Some(other) => {
                            decoded.push('\\');
                            decoded.push(other);
                        }
                        None => decoded.push('\\'),
                    }
                } else {
                    decoded.push(ch);
                }
            }
            decoded
        } else if let Some(inner) = v.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
            inner.to_string()
        } else {
            let mut cutoff = v.len();
            let bytes = v.as_bytes();
            for i in 0..bytes.len() {
                if bytes[i] == b'#' && i > 0 && bytes[i - 1].is_ascii_whitespace() {
                    cutoff = i;
                    break;
                }
            }
            v[..cutoff].trim().to_string()
        };
        out.push((key.to_string(), val));
    }
    out
}

pub fn load_dotenv_file(path: &std::path::Path) {
    let Ok(content) = std::fs::read_to_string(path) else {
        return;
    };
    for (key, val) in parse_dotenv_lines(&content) {
        if val.is_empty() || std::env::var_os(&key).is_some() {
            continue;
        }
        std::env::set_var(&key, &val);
    }
}

pub fn load_dotenv_for_target(target_path: Option<&std::path::Path>) {
    if let Some(p) = target_path {
        let dir = if p.is_dir() {
            Some(p)
        } else {
            p.parent().filter(|parent| !parent.as_os_str().is_empty())
        };
        if let Some(d) = dir {
            load_dotenv_file(&d.join(".env"));
        }
    }
    load_dotenv_file(std::path::Path::new(".env"));
}

fn has_proxy_env() -> bool {
    ["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"]
        .iter()
        .any(|var| {
            std::env::var(var)
                .map(|val| !val.trim().is_empty())
                .unwrap_or(false)
        })
}

fn parse_plain_http_url(url: &str) -> Option<(String, u16, String, String)> {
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

fn decode_chunked_body_with_consumed(raw: &[u8]) -> Result<Option<(Vec<u8>, usize)>, String> {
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
fn decode_chunked_body(raw: &[u8]) -> Result<Option<Vec<u8>>, String> {
    Ok(decode_chunked_body_with_consumed(raw)?.map(|(body, _)| body))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChunkParseState {
    SizeLine,
    Data(usize),
    DataCrlf,
    Trailers,
    Done,
}

struct ChunkedStreamDecoder {
    buf: Vec<u8>,
    state: ChunkParseState,
    total_decoded: usize,
}

impl ChunkedStreamDecoder {
    fn new(initial: &[u8]) -> Self {
        let mut buf = Vec::with_capacity(initial.len().max(1024));
        buf.extend_from_slice(initial);
        Self {
            buf,
            state: ChunkParseState::SizeLine,
            total_decoded: 0,
        }
    }

    fn is_done(&self) -> bool {
        self.state == ChunkParseState::Done
    }

    fn has_leftover(&self) -> bool {
        !self.buf.is_empty()
    }

    fn push(&mut self, incoming: &[u8]) -> Result<Vec<u8>, String> {
        if !incoming.is_empty() {
            self.buf.extend_from_slice(incoming);
        }
        let mut out = Vec::new();
        let mut pos = 0usize;
        loop {
            match self.state {
                ChunkParseState::SizeLine => {
                    let Some(rel_crlf) = self.buf[pos..].windows(2).position(|w| w == b"\r\n")
                    else {
                        if self.buf.len().saturating_sub(pos) > MAX_FAST_HTTP_HEADER_BYTES {
                            return Err("header chunk HTTP terlalu panjang".to_string());
                        }
                        break;
                    };
                    let size_line = std::str::from_utf8(&self.buf[pos..pos + rel_crlf])
                        .map_err(|_| "header ukuran chunk HTTP bukan UTF-8 valid".to_string())?;
                    let hex_part = size_line.split(';').next().unwrap_or("").trim();
                    if hex_part.is_empty() {
                        return Err("ukuran chunk HTTP kosong".to_string());
                    }
                    let chunk_size = usize::from_str_radix(hex_part, 16)
                        .map_err(|_| format!("ukuran chunk HTTP tidak valid: '{}'", hex_part))?;
                    pos += rel_crlf + 2;
                    if chunk_size == 0 {
                        self.state = ChunkParseState::Trailers;
                    } else {
                        if self.total_decoded.saturating_add(chunk_size) > MAX_FAST_HTTP_BODY_BYTES {
                            return Err(
                                "ukuran body response HTTP melebihi batas 64 MiB".to_string()
                            );
                        }
                        self.state = ChunkParseState::Data(chunk_size);
                    }
                }
                ChunkParseState::Data(rem) => {
                    let avail = self.buf.len().saturating_sub(pos);
                    if avail == 0 {
                        break;
                    }
                    let take = rem.min(avail);
                    out.extend_from_slice(&self.buf[pos..pos + take]);
                    self.total_decoded += take;
                    pos += take;
                    if take == rem {
                        self.state = ChunkParseState::DataCrlf;
                    } else {
                        self.state = ChunkParseState::Data(rem - take);
                        break;
                    }
                }
                ChunkParseState::DataCrlf => {
                    if self.buf.len().saturating_sub(pos) < 2 {
                        break;
                    }
                    if &self.buf[pos..pos + 2] != b"\r\n" {
                        return Err("chunk HTTP tidak diakhiri CRLF".to_string());
                    }
                    pos += 2;
                    self.state = ChunkParseState::SizeLine;
                }
                ChunkParseState::Trailers => {
                    let Some(rel_crlf) = self.buf[pos..].windows(2).position(|w| w == b"\r\n")
                    else {
                        if self.buf.len().saturating_sub(pos) > MAX_FAST_HTTP_HEADER_BYTES {
                            return Err("trailer chunk HTTP melebihi batas 64 KiB".to_string());
                        }
                        break;
                    };
                    pos += rel_crlf + 2;
                    if rel_crlf == 0 {
                        self.state = ChunkParseState::Done;
                        break;
                    }
                }
                ChunkParseState::Done => break,
            }
        }
        if pos > 0 {
            self.buf.drain(..pos);
        }
        Ok(out)
    }
}

struct SseLineParser {
    line_buf: Vec<u8>,
    data_lines: Vec<String>,
    done: bool,
}

impl SseLineParser {
    fn new() -> Self {
        Self {
            line_buf: Vec::new(),
            data_lines: Vec::new(),
            done: false,
        }
    }

    fn is_done(&self) -> bool {
        self.done
    }

    fn push_bytes(&mut self, bytes: &[u8]) -> Result<Vec<String>, RuntimeError> {
        if self.done || bytes.is_empty() {
            return Ok(Vec::new());
        }
        self.line_buf.extend_from_slice(bytes);
        let mut deltas = Vec::new();
        while !self.done {
            let Some(nl_pos) = self.line_buf.iter().position(|&b| b == b'\n') else {
                break;
            };
            let raw_line: Vec<u8> = self.line_buf.drain(..=nl_pos).collect();
            let line = String::from_utf8_lossy(&raw_line);
            let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
            self.process_line(trimmed, &mut deltas)?;
        }
        Ok(deltas)
    }

    fn finish(&mut self) -> Result<Vec<String>, RuntimeError> {
        let mut deltas = Vec::new();
        if !self.done && !self.line_buf.is_empty() {
            let raw_line = std::mem::take(&mut self.line_buf);
            let line = String::from_utf8_lossy(&raw_line);
            let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
            self.process_line(trimmed, &mut deltas)?;
        }
        if !self.done && !self.data_lines.is_empty() {
            self.flush_event(&mut deltas)?;
        }
        Ok(deltas)
    }

    fn process_line(&mut self, line: &str, deltas: &mut Vec<String>) -> Result<(), RuntimeError> {
        if line.is_empty() {
            self.flush_event(deltas)?;
            return Ok(());
        }
        if line.starts_with(':') {
            return Ok(());
        }
        if let Some(rest) = line.strip_prefix("data:") {
            let val = rest.strip_prefix(' ').unwrap_or(rest);
            self.data_lines.push(val.to_string());
        }
        Ok(())
    }

    fn flush_event(&mut self, deltas: &mut Vec<String>) -> Result<(), RuntimeError> {
        if self.data_lines.is_empty() {
            return Ok(());
        }
        let payload = self.data_lines.join("\n");
        self.data_lines.clear();
        let trimmed = payload.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        if trimmed == "[DONE]" {
            self.done = true;
            return Ok(());
        }
        let val: JsonValue = serde_json::from_str(trimmed).map_err(|e| {
            RuntimeError::new("llm", format!("event SSE LLM bukan JSON valid: {}", e))
        })?;
        if let Some(delta) = extract_sse_delta(&val)? {
            if !delta.is_empty() {
                deltas.push(delta);
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    pub event: String,
    pub data: String,
    pub id: String,
    pub retry: Option<String>,
}

pub struct GenericSseParser {
    raw_buf: Vec<u8>,
    bom_checked: bool,
    current_event: Option<String>,
    data_lines: Vec<String>,
    last_event_id: String,
    current_retry: Option<String>,
}

impl GenericSseParser {
    pub fn new() -> Self {
        Self {
            raw_buf: Vec::new(),
            bom_checked: false,
            current_event: None,
            data_lines: Vec::new(),
            last_event_id: String::new(),
            current_retry: None,
        }
    }

    pub fn push_bytes(&mut self, bytes: &[u8]) -> Vec<SseEvent> {
        if !bytes.is_empty() {
            self.raw_buf.extend_from_slice(bytes);
        }
        self.drain_lines(false)
    }

    pub fn finish(&mut self) -> Vec<SseEvent> {
        let mut events = self.drain_lines(true);
        if !self.raw_buf.is_empty() {
            let tail = std::mem::take(&mut self.raw_buf);
            let line = String::from_utf8_lossy(&tail);
            self.process_line(line.as_ref(), &mut events);
        }
        if !self.data_lines.is_empty() {
            self.flush_event(&mut events);
        }
        events
    }

    fn drain_lines(&mut self, eof: bool) -> Vec<SseEvent> {
        let mut events = Vec::new();
        if !self.bom_checked && (self.raw_buf.len() >= 3 || eof) {
            if self.raw_buf.starts_with(b"\xEF\xBB\xBF") {
                self.raw_buf.drain(..3);
            }
            self.bom_checked = true;
        }
        while let Some(pos) = self.raw_buf.iter().position(|&b| b == b'\n' || b == b'\r') {
            let sep = self.raw_buf[pos];
            let consume_end = if sep == b'\r' {
                if pos + 1 < self.raw_buf.len() {
                    if self.raw_buf[pos + 1] == b'\n' {
                        pos + 2
                    } else {
                        pos + 1
                    }
                } else if eof {
                    pos + 1
                } else {
                    break;
                }
            } else {
                pos + 1
            };
            let raw_line: Vec<u8> = self.raw_buf.drain(..consume_end).collect();
            let line = String::from_utf8_lossy(&raw_line[..pos]);
            self.process_line(line.as_ref(), &mut events);
        }
        events
    }

    fn process_line(&mut self, line: &str, events: &mut Vec<SseEvent>) {
        if line.is_empty() {
            self.flush_event(events);
            return;
        }
        if line.starts_with(':') {
            return;
        }
        let (field, val) = match line.split_once(':') {
            Some((f, rest)) => (f, rest.strip_prefix(' ').unwrap_or(rest)),
            None => (line, ""),
        };
        match field {
            "event" => {
                self.current_event = Some(val.to_string());
            }
            "data" => {
                self.data_lines.push(val.to_string());
            }
            "id" if !val.contains('\0') => {
                self.last_event_id = val.to_string();
            }
            "retry" if !val.is_empty() && val.bytes().all(|b| b.is_ascii_digit()) => {
                self.current_retry = Some(val.to_string());
            }
            _ => {}
        }
    }

    fn flush_event(&mut self, events: &mut Vec<SseEvent>) {
        let ev_name = self.current_event.take();
        let retry = self.current_retry.take();
        if self.data_lines.is_empty() {
            return;
        }
        let data = self.data_lines.join("\n");
        self.data_lines.clear();
        events.push(SseEvent {
            event: ev_name.unwrap_or_else(|| "message".to_string()),
            data,
            id: self.last_event_id.clone(),
            retry,
        });
    }
}

impl Default for GenericSseParser {
    fn default() -> Self {
        Self::new()
    }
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

fn is_sensitive_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "authorization" | "proxy-authorization" | "x-api-key" | "cookie" | "set-cookie"
    )
}

fn extract_sse_delta(v: &JsonValue) -> Result<Option<String>, RuntimeError> {
    if let Some(err) = v.get("error") {
        let msg = err
            .get("message")
            .and_then(|m| m.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| err.to_string());
        return Err(RuntimeError::new(
            "llm",
            format!("stream LLM mengembalikan error: {}", msg),
        ));
    }
    if let Some(choice0) = v
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
    {
        if let Some(s) = choice0
            .get("delta")
            .and_then(|d| d.get("content"))
            .and_then(|c| c.as_str())
        {
            return Ok(Some(s.to_string()));
        }
        if let Some(s) = choice0.get("text").and_then(|t| t.as_str()) {
            return Ok(Some(s.to_string()));
        }
    }
    if let Some(s) = v
        .get("delta")
        .and_then(|d| d.get("text"))
        .and_then(|t| t.as_str())
    {
        return Ok(Some(s.to_string()));
    }
    Ok(None)
}

struct ParsedHttpHead {
    status: u16,
    is_chunked: bool,
    content_length: Option<usize>,
    content_type: String,
    headers: BTreeMap<String, String>,
    server_wants_close: bool,
    header_end_pos: usize,
}

fn build_http1_request(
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

fn build_http1_request_custom(
    method: &str,
    path_and_query: &str,
    host_header: &str,
    headers: &[(String, String)],
    body: Option<&str>,
) -> Vec<u8> {
    let body_bytes = body.map(str::as_bytes).unwrap_or(&[]);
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

fn parse_http1_head(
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
                .entry(lower)
                .and_modify(|existing: &mut String| {
                    if !existing.is_empty() && !val_trim.is_empty() {
                        existing.push_str(", ");
                    }
                    existing.push_str(val_trim);
                })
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

async fn read_fast_http_body(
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

impl RuntimeClient {
    pub fn new(config: &RuntimeConfig) -> Result<Self, RuntimeError> {
        Ok(Self {
            #[cfg(feature = "tls")]
            http: RefCell::new(None),
            pool: RefCell::new(HashMap::new()),
            reused_conns: Cell::new(0),
            trace: config.trace,
        })
    }

    pub fn pool_idle_count(&self) -> usize {
        self.pool
            .borrow()
            .values()
            .map(|conns| {
                conns
                    .iter()
                    .filter(|(_, ts)| ts.elapsed() < IDLE_POOL_TTL)
                    .count()
            })
            .sum()
    }

    pub fn reused_connections(&self) -> usize {
        self.reused_conns.get()
    }

    fn take_pooled_stream(&self, host: &str, port: u16) -> Option<TcpStream> {
        let mut pool = self.pool.borrow_mut();
        let key = (host.to_string(), port);
        let entries = pool.get_mut(&key)?;
        while let Some((stream, inserted)) = entries.pop() {
            if inserted.elapsed() < IDLE_POOL_TTL {
                if entries.is_empty() {
                    pool.remove(&key);
                }
                return Some(stream);
            }
        }
        pool.remove(&key);
        None
    }

    fn return_pooled_stream(&self, host: String, port: u16, stream: TcpStream) {
        let mut pool = self.pool.borrow_mut();
        let entries = pool.entry((host, port)).or_default();
        entries.retain(|(_, ts)| ts.elapsed() < IDLE_POOL_TTL);
        while entries.len() >= MAX_IDLE_PER_HOST {
            entries.remove(0);
        }
        entries.push((stream, Instant::now()));
    }

    #[cfg(feature = "tls")]
    #[cold]
    #[inline(never)]
    fn reqwest_client(&self) -> Result<reqwest::Client, RuntimeError> {
        if let Some(client) = self.http.borrow().as_ref() {
            return Ok(client.clone());
        }
        let client = reqwest::Client::builder()
            .pool_max_idle_per_host(MAX_IDLE_PER_HOST)
            .pool_idle_timeout(IDLE_POOL_TTL)
            .build()
            .map_err(|e| RuntimeError::new("http", format!("gagal membuat HTTP client: {}", e)))?;
        *self.http.borrow_mut() = Some(client.clone());
        Ok(client)
    }

    #[cfg(feature = "tls")]
    #[cold]
    #[inline(never)]
    fn reqwest_send_boxed<'a>(
        &'a self,
        method: &'static str,
        url: &'a str,
        content_type: Option<&'a str>,
        bearer: Option<&'a str>,
        body: Option<&'a str>,
        err_kind: &'static str,
    ) -> BoxedHttpResponseFuture<'a> {
        Box::pin(async move {
            let client = self.reqwest_client()?;
            let mut req = if method == "POST" {
                client.post(url)
            } else {
                client.get(url)
            };
            if let Some(token) = bearer {
                req = req.bearer_auth(token);
            }
            if let Some(ct) = content_type {
                req = req.header("Content-Type", ct);
            }
            if let Some(b) = body {
                req = req.body(b.to_string());
            }
            let secret = bearer.unwrap_or("");
            let resp = req.send().await.map_err(|e| {
                let msg = if err_kind == "llm" {
                    format!("request ke {} gagal: {}", url, e)
                } else {
                    format!("{} {} gagal: {}", method, url, e)
                };
                RuntimeError::new(err_kind, Self::redact_secret(&msg, secret))
            })?;
            let status = resp.status().as_u16();
            let text = resp.text().await.map_err(|e| {
                let msg = if err_kind == "llm" {
                    format!("gagal membaca response LLM: {}", e)
                } else {
                    format!("gagal membaca body response {}: {}", url, e)
                };
                RuntimeError::new(err_kind, Self::redact_secret(&msg, secret))
            })?;
            Ok((status, text))
        })
    }

    #[cfg(not(feature = "tls"))]
    fn reqwest_send_boxed<'a>(
        &'a self,
        _method: &'static str,
        url: &'a str,
        _content_type: Option<&'a str>,
        _bearer: Option<&'a str>,
        _body: Option<&'a str>,
        err_kind: &'static str,
    ) -> BoxedHttpResponseFuture<'a> {
        Box::pin(async move {
            Err(RuntimeError::new(
                err_kind,
                format!(
                    "HTTPS/TLS ('{}') tidak tersedia pada runtime slim mora-rt; gunakan http:// atau build ulang tanpa --slim",
                    url
                ),
            ))
        })
    }

    #[cfg(feature = "tls")]
    fn build_reqwest_request(
        &self,
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: Option<&str>,
    ) -> Result<reqwest::RequestBuilder, RuntimeError> {
        let client = self.reqwest_client()?;
        let req_method = reqwest::Method::from_bytes(method.as_bytes())
            .map_err(|_| RuntimeError::new("http", format!("method HTTP tidak valid: '{}'", method)))?;
        let mut req = client.request(req_method, url);
        for (k, v) in headers {
            if k.eq_ignore_ascii_case("host")
                || k.eq_ignore_ascii_case("content-length")
                || k.eq_ignore_ascii_case("transfer-encoding")
            {
                continue;
            }
            req = req.header(k.as_str(), v.as_str());
        }
        if let Some(b) = body {
            req = req.body(b.to_string());
        }
        Ok(req)
    }

    #[cfg(feature = "tls")]
    fn reqwest_request_boxed<'a>(
        &'a self,
        method: &'a str,
        url: &'a str,
        headers: &'a [(String, String)],
        body: Option<&'a str>,
        secrets: &'a [String],
    ) -> BoxedFullHttpResponseFuture<'a> {
        Box::pin(async move {
            let safe_url = redact_secrets(url, secrets);
            let req = self.build_reqwest_request(method, url, headers, body)?;
            let resp = req.send().await.map_err(|e| {
                let msg = format!("{} {} gagal: {}", method, safe_url, e);
                RuntimeError::new("http", redact_secrets(&msg, secrets))
            })?;
            let status = resp.status().as_u16() as i64;
            let mut resp_headers = BTreeMap::new();
            for (k, v) in resp.headers() {
                let lower = k.as_str().to_ascii_lowercase();
                let val_str = String::from_utf8_lossy(v.as_bytes()).into_owned();
                resp_headers
                    .entry(lower)
                    .and_modify(|existing: &mut String| {
                        if !existing.is_empty() && !val_str.is_empty() {
                            existing.push_str(", ");
                        }
                        existing.push_str(&val_str);
                    })
                    .or_insert(val_str);
            }
            let content_type = resp_headers.get("content-type").cloned().unwrap_or_default();
            let raw = resp.bytes().await.map_err(|e| {
                let msg = format!("gagal membaca body response {}: {}", safe_url, e);
                RuntimeError::new("http", redact_secrets(&msg, secrets))
            })?;
            if raw.len() > MAX_FAST_HTTP_BODY_BYTES {
                return Err(RuntimeError::new(
                    "http",
                    "ukuran body response HTTP melebihi batas 64 MiB",
                ));
            }
            let text = String::from_utf8(raw.to_vec())
                .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
            Ok(HttpResponse {
                status,
                content_type,
                body: text,
                headers: resp_headers,
            })
        })
    }

    #[cfg(not(feature = "tls"))]
    fn reqwest_request_boxed<'a>(
        &'a self,
        _method: &'a str,
        url: &'a str,
        _headers: &'a [(String, String)],
        _body: Option<&'a str>,
        secrets: &'a [String],
    ) -> BoxedFullHttpResponseFuture<'a> {
        Box::pin(async move {
            let safe_url = redact_secrets(url, secrets);
            Err(RuntimeError::new(
                "http",
                format!(
                    "HTTPS/TLS ('{}') tidak tersedia pada runtime slim mora-rt; gunakan http:// atau build ulang tanpa --slim",
                    safe_url
                ),
            ))
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn send_and_read_head(
        &self,
        host: &str,
        port: u16,
        method: &str,
        safe_url: &str,
        req_buf: &[u8],
        err_kind: &'static str,
        secret: &str,
    ) -> Result<(TcpStream, bool, Vec<u8>, usize), RuntimeError> {
        let redact = |msg: String| Self::redact_secret(&msg, secret);
        for attempt in 0..2 {
            let (mut stream, reused) = if attempt == 0 {
                if let Some(pooled) = self.take_pooled_stream(host, port) {
                    (pooled, true)
                } else {
                    let fresh = TcpStream::connect((host, port)).await.map_err(|e| {
                        RuntimeError::new(
                            err_kind,
                            redact(format!("{} {} gagal: {}", method, safe_url, e)),
                        )
                    })?;
                    (fresh, false)
                }
            } else {
                let fresh = TcpStream::connect((host, port)).await.map_err(|e| {
                    RuntimeError::new(
                        err_kind,
                        redact(format!("{} {} gagal: {}", method, safe_url, e)),
                    )
                })?;
                (fresh, false)
            };
            let _ = stream.set_nodelay(true);

            if let Err(e) = stream.write_all(req_buf).await {
                if reused {
                    continue;
                }
                return Err(RuntimeError::new(
                    err_kind,
                    redact(format!("request ke {} gagal: {}", safe_url, e)),
                ));
            }

            let mut buf = Vec::with_capacity(4096);
            let mut retry_stale = false;
            let header_end_pos = loop {
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos;
                }
                if buf.len() > MAX_FAST_HTTP_HEADER_BYTES {
                    return Err(RuntimeError::new(
                        err_kind,
                        redact(format!("header response {} melebihi batas 64 KiB", safe_url)),
                    ));
                }
                if buf.capacity() - buf.len() < 4096 {
                    buf.reserve(4096);
                }
                match stream.read_buf(&mut buf).await {
                    Ok(0) => {
                        if reused && buf.is_empty() {
                            retry_stale = true;
                            break 0;
                        }
                        return Err(RuntimeError::new(
                            err_kind,
                            redact(format!(
                                "response {} terpotong sebelum header selesai",
                                safe_url
                            )),
                        ));
                    }
                    Ok(_) => {}
                    Err(e) => {
                        if reused && buf.is_empty() {
                            retry_stale = true;
                            break 0;
                        }
                        return Err(RuntimeError::new(
                            err_kind,
                            redact(format!("gagal membaca response {}: {}", safe_url, e)),
                        ));
                    }
                }
            };
            if retry_stale {
                continue;
            }
            return Ok((stream, reused, buf, header_end_pos));
        }

        Err(RuntimeError::new(
            err_kind,
            redact(format!("{} {} gagal setelah retry koneksi", method, safe_url)),
        ))
    }

    async fn fast_http_request(
        &self,
        method: &str,
        url: &str,
        content_type: Option<&str>,
        bearer: Option<&str>,
        body: Option<&str>,
        err_kind: &'static str,
    ) -> Result<Option<(u16, String)>, RuntimeError> {
        let Some((host, port, host_header, path_and_query)) = parse_plain_http_url(url) else {
            return Ok(None);
        };
        if bearer
            .is_some_and(|tok| tok.bytes().any(|b| matches!(b, b'\r' | b'\n')))
        {
            return Ok(None);
        }

        let secret = bearer.unwrap_or("");
        let safe_url = Self::redact_secret(url, secret);
        let req_buf = build_http1_request(
            method,
            &path_and_query,
            &host_header,
            None,
            content_type,
            bearer,
            body,
        );
        let (mut stream, reused, mut buf, header_end_pos) = self
            .send_and_read_head(&host, port, method, &safe_url, &req_buf, err_kind, secret)
            .await?;

        let Some(head) =
            parse_http1_head(&buf, header_end_pos, err_kind, &safe_url, secret, true)?
        else {
            return Ok(None);
        };
        if reused {
            self.reused_conns.set(self.reused_conns.get() + 1);
        }

        let (body_bytes, clean_boundary) =
            read_fast_http_body(&mut stream, &mut buf, &head, method, err_kind, &safe_url, secret)
                .await?;
        if !head.server_wants_close && clean_boundary {
            self.return_pooled_stream(host, port, stream);
        }

        let text = String::from_utf8(body_bytes)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
        Ok(Some((head.status, text)))
    }

    pub fn redact_secret(input: &str, secret: &str) -> String {
        if secret.is_empty() {
            return input.to_string();
        }
        input.replace(secret, "***")
    }

    fn trace_req(&self, method: &str, url: &str, body: Option<&str>, api_key: Option<&str>) {
        if !self.trace {
            return;
        }
        let key = api_key.unwrap_or("");
        eprintln!("[trace] --> {} {}", method, Self::redact_secret(url, key));
        if api_key.is_some() {
            eprintln!("[trace]     Authorization: Bearer ***");
        }
        if let Some(b) = body {
            eprintln!("[trace]     body: {}", Self::redact_secret(b, key));
        }
    }

    fn trace_resp(&self, status: u16, body: &str, api_key: Option<&str>) {
        if !self.trace {
            return;
        }
        let key = api_key.unwrap_or("");
        eprintln!("[trace] <-- HTTP {}", status);
        eprintln!("[trace]     body: {}", Self::redact_secret(body, key));
    }

    pub async fn http_get(&self, url: &str) -> Result<String, RuntimeError> {
        self.trace_req("GET", url, None, None);
        let (status_u16, text) = if let Some((status, text)) = self
            .fast_http_request("GET", url, None, None, None, "http")
            .await?
        {
            (status, text)
        } else {
            self.reqwest_send_boxed("GET", url, None, None, None, "http")
                .await?
        };
        let is_success = (200..300).contains(&status_u16);
        self.trace_resp(status_u16, &text, None);
        if !is_success {
            return Err(RuntimeError::new(
                "http",
                format!(
                    "HTTP GET {} mengembalikan status {}: {}",
                    url, status_u16, text
                ),
            ));
        }
        Ok(text)
    }

    pub async fn http_post(&self, url: &str, body: &str) -> Result<String, RuntimeError> {
        self.trace_req("POST", url, Some(body), None);
        let content_type = if serde_json::from_str::<JsonValue>(body).is_ok() {
            Some("application/json")
        } else {
            None
        };
        let (status_u16, text) = if let Some((status, text)) = self
            .fast_http_request("POST", url, content_type, None, Some(body), "http")
            .await?
        {
            (status, text)
        } else {
            self.reqwest_send_boxed("POST", url, content_type, None, Some(body), "http")
                .await?
        };
        let is_success = (200..300).contains(&status_u16);
        self.trace_resp(status_u16, &text, None);
        if !is_success {
            return Err(RuntimeError::new(
                "http",
                format!(
                    "HTTP POST {} mengembalikan status {}: {}",
                    url, status_u16, text
                ),
            ));
        }
        Ok(text)
    }

    fn trace_req_custom(
        &self,
        method: &str,
        safe_url: &str,
        headers: &[(String, String)],
        body: Option<&str>,
        secrets: &[String],
    ) {
        if !self.trace {
            return;
        }
        eprintln!("[trace] --> {} {}", method, safe_url);
        for (k, v) in headers {
            if is_sensitive_header(k) {
                eprintln!("[trace]     {}: ***", k);
            } else {
                eprintln!("[trace]     {}: {}", k, v);
            }
        }
        if let Some(b) = body {
            eprintln!("[trace]     body: {}", redact_secrets(b, secrets));
        }
    }

    async fn fast_http_request_full(
        &self,
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: Option<&str>,
        secrets: &[String],
    ) -> Result<Option<HttpResponse>, RuntimeError> {
        let Some((host, port, host_header, path_and_query)) = parse_plain_http_url(url) else {
            return Ok(None);
        };
        let safe_url = redact_secrets(url, secrets);
        let req_buf =
            build_http1_request_custom(method, &path_and_query, &host_header, headers, body);
        let secret0 = secrets.first().map(String::as_str).unwrap_or("");
        let (mut stream, reused, mut buf, header_end_pos) = self
            .send_and_read_head(&host, port, method, &safe_url, &req_buf, "http", secret0)
            .await
            .map_err(|e| RuntimeError::new("http", redact_secrets(&e.message, secrets)))?;

        let Some(head) =
            parse_http1_head(&buf, header_end_pos, "http", &safe_url, secret0, false)?
        else {
            return Ok(None);
        };
        if reused {
            self.reused_conns.set(self.reused_conns.get() + 1);
        }

        let (body_bytes, clean_boundary) =
            read_fast_http_body(&mut stream, &mut buf, &head, method, "http", &safe_url, secret0)
                .await
                .map_err(|e| RuntimeError::new("http", redact_secrets(&e.message, secrets)))?;
        if !head.server_wants_close && clean_boundary {
            self.return_pooled_stream(host, port, stream);
        }

        let text = String::from_utf8(body_bytes)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
        Ok(Some(HttpResponse {
            status: head.status as i64,
            content_type: head.content_type,
            body: text,
            headers: head.headers,
        }))
    }

    pub async fn http_request(
        &self,
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: Option<&str>,
        timeout_ms: Option<u64>,
    ) -> Result<HttpResponse, RuntimeError> {
        let norm_method = validate_http_method(method)?;
        let mut validated_headers = Vec::with_capacity(headers.len());
        let mut secrets = Vec::new();
        for (k, v) in headers {
            let (vk, vv) = validate_http_header_pair(k, v)?;
            if is_sensitive_header(&vk) && !vv.is_empty() {
                secrets.push(vv.clone());
            }
            validated_headers.push((vk, vv));
        }
        let safe_url = redact_secrets(url, &secrets);
        self.trace_req_custom(&norm_method, &safe_url, &validated_headers, body, &secrets);

        let fut = async {
            let resp = if let Some(fast_resp) = self
                .fast_http_request_full(&norm_method, url, &validated_headers, body, &secrets)
                .await?
            {
                fast_resp
            } else {
                self.reqwest_request_boxed(&norm_method, url, &validated_headers, body, &secrets)
                    .await?
            };
            if self.trace {
                eprintln!("[trace] <-- HTTP {}", resp.status);
                eprintln!("[trace]     body: {}", redact_secrets(&resp.body, &secrets));
            }
            Ok(resp)
        };

        if let Some(ms) = timeout_ms {
            tokio::time::timeout(Duration::from_millis(ms), fut)
                .await
                .map_err(|_| {
                    RuntimeError::new(
                        "http",
                        format!("request {} {} timeout setelah {} ms", norm_method, safe_url, ms),
                    )
                })?
        } else {
            fut.await
        }
    }

    pub async fn http_sse_connect(
        &self,
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: Option<&str>,
    ) -> Result<SseStreamHandle, RuntimeError> {
        let norm_method = validate_http_method(method)?;
        let mut validated_headers = Vec::with_capacity(headers.len() + 1);
        let mut has_accept = false;
        let mut secrets = Vec::new();
        for (k, v) in headers {
            let (vk, vv) = validate_http_header_pair(k, v)?;
            if vk.eq_ignore_ascii_case("accept") {
                has_accept = true;
            }
            if is_sensitive_header(&vk) && !vv.is_empty() {
                secrets.push(vv.clone());
            }
            validated_headers.push((vk, vv));
        }
        if !has_accept {
            validated_headers.push(("Accept".to_string(), "text/event-stream".to_string()));
        }
        let safe_url = redact_secrets(url, &secrets);
        self.trace_req_custom(&norm_method, &safe_url, &validated_headers, body, &secrets);

        if let Some((host, port, host_header, path_and_query)) = parse_plain_http_url(url) {
            let req_buf = build_http1_request_custom(
                &norm_method,
                &path_and_query,
                &host_header,
                &validated_headers,
                body,
            );
            let secret0 = secrets.first().map(String::as_str).unwrap_or("");
            let (mut stream, reused, mut buf, header_end_pos) = self
                .send_and_read_head(&host, port, &norm_method, &safe_url, &req_buf, "http", secret0)
                .await
                .map_err(|e| RuntimeError::new("http", redact_secrets(&e.message, &secrets)))?;

            if let Some(head) = parse_http1_head(
                &buf,
                header_end_pos,
                "http",
                &safe_url,
                secret0,
                cfg!(feature = "tls"),
            )? {
                if reused {
                    self.reused_conns.set(self.reused_conns.get() + 1);
                }
                if !(200..300).contains(&head.status) {
                    let (err_bytes, clean) = read_fast_http_body(
                        &mut stream,
                        &mut buf,
                        &head,
                        &norm_method,
                        "http",
                        &safe_url,
                        secret0,
                    )
                    .await
                    .map_err(|e| RuntimeError::new("http", redact_secrets(&e.message, &secrets)))?;
                    if !head.server_wants_close && clean {
                        self.return_pooled_stream(host, port, stream);
                    }
                    let err_text = String::from_utf8_lossy(&err_bytes).into_owned();
                    return Err(RuntimeError::new(
                        "http",
                        redact_secrets(
                            &format!(
                                "SSE {} {} mengembalikan status {}: {}",
                                norm_method, safe_url, head.status, err_text
                            ),
                            &secrets,
                        ),
                    ));
                }
                return Ok(SseStreamHandle::from_tcp(stream, buf, &head, safe_url, secrets));
            }
        }

        self.reqwest_sse_connect(&norm_method, url, &validated_headers, body, &safe_url, &secrets)
            .await
    }

    #[cfg(feature = "tls")]
    async fn reqwest_sse_connect(
        &self,
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: Option<&str>,
        safe_url: &str,
        secrets: &[String],
    ) -> Result<SseStreamHandle, RuntimeError> {
        let req = self.build_reqwest_request(method, url, headers, body)?;
        let resp = req.send().await.map_err(|e| {
            let msg = format!("SSE {} {} gagal: {}", method, safe_url, e);
            RuntimeError::new("http", redact_secrets(&msg, secrets))
        })?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            let err_text = resp.text().await.unwrap_or_default();
            return Err(RuntimeError::new(
                "http",
                redact_secrets(
                    &format!(
                        "SSE {} {} mengembalikan status {}: {}",
                        method, safe_url, status, err_text
                    ),
                    secrets,
                ),
            ));
        }
        Ok(SseStreamHandle {
            inner: SseStreamInner::Reqwest {
                resp,
                parser: GenericSseParser::new(),
                pending: VecDeque::new(),
                eof: false,
                safe_url: safe_url.to_string(),
                secrets: secrets.to_vec(),
            },
        })
    }

    #[cfg(not(feature = "tls"))]
    async fn reqwest_sse_connect(
        &self,
        _method: &str,
        _url: &str,
        _headers: &[(String, String)],
        _body: Option<&str>,
        safe_url: &str,
        _secrets: &[String],
    ) -> Result<SseStreamHandle, RuntimeError> {
        Err(RuntimeError::new(
            "http",
            format!(
                "HTTPS/TLS ('{}') tidak tersedia pada runtime slim mora-rt; gunakan http:// atau build ulang tanpa --slim",
                safe_url
            ),
        ))
    }

    fn llm_env(&self) -> Result<(String, String, String, String, usize), RuntimeError> {
        let api_key = std::env::var("MORA_LLM_API_KEY")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| {
                RuntimeError::new(
                    "llm",
                    "environment variable MORA_LLM_API_KEY belum diset",
                )
                .with_help("set MORA_LLM_API_KEY di environment sebelum menjalankan program")
            })?;
        let base_url = std::env::var("MORA_LLM_BASE_URL")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "https://api.openai.com/v1".to_string())
            .trim_end_matches('/')
            .to_string();
        let model = std::env::var("MORA_LLM_MODEL")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "gpt-4o-mini".to_string());
        let embed_model = std::env::var("MORA_EMBED_MODEL")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "text-embedding-3-small".to_string());
        let max_retries = std::env::var("MORA_LLM_MAX_RETRIES")
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(2)
            .min(5);
        Ok((base_url, api_key, model, embed_model, max_retries))
    }

    async fn post_llm_raw(
        &self,
        url: &str,
        api_key: &str,
        body_str: &str,
    ) -> Result<String, RuntimeError> {
        self.trace_req("POST", url, Some(body_str), Some(api_key));

        let (status_u16, resp_text) = if let Some((status, text)) = self
            .fast_http_request(
                "POST",
                url,
                Some("application/json"),
                Some(api_key),
                Some(body_str),
                "llm",
            )
            .await?
        {
            (status, text)
        } else {
            self.reqwest_send_boxed(
                "POST",
                url,
                Some("application/json"),
                Some(api_key),
                Some(body_str),
                "llm",
            )
            .await?
        };
        let is_success = (200..300).contains(&status_u16);

        self.trace_resp(status_u16, &resp_text, Some(api_key));

        if !is_success {
            return Err(RuntimeError::new(
                "llm",
                format!(
                    "endpoint LLM mengembalikan status {}: {}",
                    status_u16,
                    Self::redact_secret(&resp_text, api_key)
                ),
            ));
        }

        Ok(resp_text)
    }

    async fn post_llm_json(
        &self,
        url: &str,
        api_key: &str,
        payload: &JsonValue,
    ) -> Result<JsonValue, RuntimeError> {
        let body_str = serde_json::to_string(payload)
            .map_err(|e| RuntimeError::new("llm", format!("gagal serialisasi request JSON: {}", e)))?;
        let resp_text = self.post_llm_raw(url, api_key, &body_str).await?;

        serde_json::from_str::<JsonValue>(&resp_text).map_err(|e| {
            RuntimeError::new(
                "llm",
                format!("response LLM bukan JSON valid: {}", e),
            )
        })
    }

    pub async fn llm_ask_text(&self, prompt: &str) -> Result<String, RuntimeError> {
        let (base_url, api_key, model, _, _) = self.llm_env()?;
        let url = format!("{}/chat/completions", base_url);
        let payload = json!({
            "model": model,
            "messages": [
                { "role": "user", "content": prompt }
            ]
        });
        let resp_json = self.post_llm_json(&url, &api_key, &payload).await?;
        extract_chat_content(&resp_json)
    }

    pub async fn llm_stream<F, Fut>(
        &self,
        prompt: &str,
        mut on_delta: F,
    ) -> Result<String, RuntimeError>
    where
        F: FnMut(String) -> Fut,
        Fut: std::future::Future<Output = Result<(), RuntimeError>>,
    {
        let (base_url, api_key, model, _, _) = self.llm_env()?;
        let url = format!("{}/chat/completions", base_url);
        let payload = json!({
            "model": model,
            "stream": true,
            "messages": [
                { "role": "user", "content": prompt }
            ]
        });
        let body_str = serde_json::to_string(&payload).map_err(|e| {
            RuntimeError::new("llm", format!("gagal serialisasi request JSON: {}", e))
        })?;
        self.trace_req("POST", &url, Some(&body_str), Some(&api_key));

        let result = if let Some(full) = self
            .fast_http_sse_stream(&url, &api_key, &body_str, &mut on_delta)
            .await?
        {
            full
        } else {
            self.reqwest_sse_stream(&url, &api_key, &body_str, &mut on_delta)
                .await?
        };
        self.trace_resp(200, &result, Some(&api_key));
        Ok(result)
    }

    async fn fast_http_sse_stream<F, Fut>(
        &self,
        url: &str,
        api_key: &str,
        body_str: &str,
        on_delta: &mut F,
    ) -> Result<Option<String>, RuntimeError>
    where
        F: FnMut(String) -> Fut,
        Fut: std::future::Future<Output = Result<(), RuntimeError>>,
    {
        let Some((host, port, host_header, path_and_query)) = parse_plain_http_url(url) else {
            return Ok(None);
        };
        if api_key
            .bytes()
            .any(|b| matches!(b, b'\r' | b'\n'))
        {
            return Ok(None);
        }

        let safe_url = Self::redact_secret(url, api_key);
        let redact = |msg: String| Self::redact_secret(&msg, api_key);
        let req_buf = build_http1_request(
            "POST",
            &path_and_query,
            &host_header,
            Some("text/event-stream"),
            Some("application/json"),
            Some(api_key),
            Some(body_str),
        );
        let (mut stream, reused, mut buf, header_end_pos) = self
            .send_and_read_head(&host, port, "POST", &safe_url, &req_buf, "llm", api_key)
            .await?;

        let Some(head) =
            parse_http1_head(&buf, header_end_pos, "llm", &safe_url, api_key, true)?
        else {
            return Ok(None);
        };
        if reused {
            self.reused_conns.set(self.reused_conns.get() + 1);
        }

        if !(200..300).contains(&head.status) {
            let (err_bytes, clean) = read_fast_http_body(
                &mut stream,
                &mut buf,
                &head,
                "POST",
                "llm",
                &safe_url,
                api_key,
            )
            .await?;
            if !head.server_wants_close && clean {
                self.return_pooled_stream(host, port, stream);
            }
            let err_text = String::from_utf8_lossy(&err_bytes).into_owned();
            self.trace_resp(head.status, &err_text, Some(api_key));
            return Err(RuntimeError::new(
                "llm",
                format!(
                    "endpoint LLM mengembalikan status {}: {}",
                    head.status,
                    Self::redact_secret(&err_text, api_key)
                ),
            ));
        }

        if head.content_type.to_ascii_lowercase().contains("application/json") {
            let (body_bytes, clean) = read_fast_http_body(
                &mut stream,
                &mut buf,
                &head,
                "POST",
                "llm",
                &safe_url,
                api_key,
            )
            .await?;
            if !head.server_wants_close && clean {
                self.return_pooled_stream(host, port, stream);
            }
            let resp_text = String::from_utf8_lossy(&body_bytes).into_owned();
            let parsed: JsonValue = serde_json::from_str(&resp_text).map_err(|e| {
                RuntimeError::new("llm", format!("response LLM bukan JSON valid: {}", e))
            })?;
            let content = extract_chat_content(&parsed)?;
            if !content.is_empty() {
                on_delta(content.clone()).await?;
            }
            return Ok(Some(content));
        }

        let body_start = head.header_end_pos + 4;
        let mut sse = SseLineParser::new();
        let mut full_text = String::new();
        let clean_boundary;

        if head.is_chunked {
            let mut dec = ChunkedStreamDecoder::new(&buf[body_start..]);
            let initial = dec.push(&[]).map_err(|e| {
                RuntimeError::new(
                    "llm",
                    redact(format!("stream chunked {} tidak valid: {}", safe_url, e)),
                )
            })?;
            for d in sse.push_bytes(&initial)? {
                full_text.push_str(&d);
                on_delta(d).await?;
            }
            let mut tmp = [0u8; 4096];
            while !dec.is_done() {
                let n = if sse.is_done() {
                    // Drain terminating 0\r\n\r\n chunk briefly so the socket stays pool-safe.
                    match tokio::time::timeout(
                        Duration::from_millis(200),
                        stream.read(&mut tmp),
                    )
                    .await
                    {
                        Ok(Ok(n)) => n,
                        Ok(Err(_)) | Err(_) => break,
                    }
                } else {
                    stream.read(&mut tmp).await.map_err(|e| {
                        RuntimeError::new(
                            "llm",
                            redact(format!("gagal membaca stream LLM {}: {}", safe_url, e)),
                        )
                    })?
                };
                if n == 0 {
                    if !dec.is_done() && !sse.is_done() {
                        return Err(RuntimeError::new(
                            "llm",
                            redact(format!(
                                "stream chunked {} terpotong sebelum akhir stream",
                                safe_url
                            )),
                        ));
                    }
                    break;
                }
                let decoded = dec.push(&tmp[..n]).map_err(|e| {
                    RuntimeError::new(
                        "llm",
                        redact(format!("stream chunked {} tidak valid: {}", safe_url, e)),
                    )
                })?;
                if !sse.is_done() {
                    for d in sse.push_bytes(&decoded)? {
                        full_text.push_str(&d);
                        on_delta(d).await?;
                    }
                }
            }
            clean_boundary = dec.is_done() && !dec.has_leftover();
        } else if let Some(cl) = head.content_length {
            let avail_total = buf.len().saturating_sub(body_start);
            let no_trailing = avail_total <= cl;
            let take0 = avail_total.min(cl);
            for d in sse.push_bytes(&buf[body_start..body_start + take0])? {
                full_text.push_str(&d);
                on_delta(d).await?;
            }
            let mut remaining = cl.saturating_sub(take0);
            let mut tmp = [0u8; 4096];
            while remaining > 0 && !sse.is_done() {
                let want = remaining.min(tmp.len());
                let n = stream.read(&mut tmp[..want]).await.map_err(|e| {
                    RuntimeError::new(
                        "llm",
                        redact(format!("gagal membaca stream LLM {}: {}", safe_url, e)),
                    )
                })?;
                if n == 0 {
                    return Err(RuntimeError::new(
                        "llm",
                        redact(format!(
                            "stream LLM {} terpotong sebelum Content-Length terpenuhi",
                            safe_url
                        )),
                    ));
                }
                remaining -= n;
                for d in sse.push_bytes(&tmp[..n])? {
                    full_text.push_str(&d);
                    on_delta(d).await?;
                }
            }
            clean_boundary = remaining == 0 && no_trailing;
        } else {
            for d in sse.push_bytes(&buf[body_start..])? {
                full_text.push_str(&d);
                on_delta(d).await?;
            }
            let mut tmp = [0u8; 4096];
            while !sse.is_done() {
                let n = stream.read(&mut tmp).await.map_err(|e| {
                    RuntimeError::new(
                        "llm",
                        redact(format!("gagal membaca stream LLM {}: {}", safe_url, e)),
                    )
                })?;
                if n == 0 {
                    break;
                }
                for d in sse.push_bytes(&tmp[..n])? {
                    full_text.push_str(&d);
                    on_delta(d).await?;
                }
            }
            clean_boundary = false;
        }

        for d in sse.finish()? {
            full_text.push_str(&d);
            on_delta(d).await?;
        }
        if !head.server_wants_close && clean_boundary {
            self.return_pooled_stream(host, port, stream);
        }
        Ok(Some(full_text))
    }

    #[cfg(feature = "tls")]
    #[cold]
    #[inline(never)]
    async fn reqwest_sse_stream<F, Fut>(
        &self,
        url: &str,
        api_key: &str,
        body_str: &str,
        on_delta: &mut F,
    ) -> Result<String, RuntimeError>
    where
        F: FnMut(String) -> Fut,
        Fut: std::future::Future<Output = Result<(), RuntimeError>>,
    {
        let client = self.reqwest_client()?;
        let mut resp = client
            .post(url)
            .bearer_auth(api_key)
            .header("Accept", "text/event-stream")
            .header("Content-Type", "application/json")
            .body(body_str.to_string())
            .send()
            .await
            .map_err(|e| {
                let msg = format!("request stream ke {} gagal: {}", url, e);
                RuntimeError::new("llm", Self::redact_secret(&msg, api_key))
            })?;

        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            let err_text = resp.text().await.unwrap_or_default();
            self.trace_resp(status, &err_text, Some(api_key));
            return Err(RuntimeError::new(
                "llm",
                format!(
                    "endpoint LLM mengembalikan status {}: {}",
                    status,
                    Self::redact_secret(&err_text, api_key)
                ),
            ));
        }

        let is_json = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| ct.to_ascii_lowercase().contains("application/json"));
        if is_json {
            let resp_text = resp.text().await.map_err(|e| {
                let msg = format!("gagal membaca response LLM: {}", e);
                RuntimeError::new("llm", Self::redact_secret(&msg, api_key))
            })?;
            let parsed: JsonValue = serde_json::from_str(&resp_text).map_err(|e| {
                RuntimeError::new("llm", format!("response LLM bukan JSON valid: {}", e))
            })?;
            let content = extract_chat_content(&parsed)?;
            if !content.is_empty() {
                on_delta(content.clone()).await?;
            }
            return Ok(content);
        }

        let mut sse = SseLineParser::new();
        let mut full_text = String::new();
        while let Some(chunk) = resp.chunk().await.map_err(|e| {
            let msg = format!("gagal membaca chunk stream LLM: {}", e);
            RuntimeError::new("llm", Self::redact_secret(&msg, api_key))
        })? {
            for d in sse.push_bytes(&chunk)? {
                full_text.push_str(&d);
                on_delta(d).await?;
            }
            if sse.is_done() {
                break;
            }
        }
        for d in sse.finish()? {
            full_text.push_str(&d);
            on_delta(d).await?;
        }
        Ok(full_text)
    }

    #[cfg(not(feature = "tls"))]
    async fn reqwest_sse_stream<F, Fut>(
        &self,
        url: &str,
        _api_key: &str,
        _body_str: &str,
        _on_delta: &mut F,
    ) -> Result<String, RuntimeError>
    where
        F: FnMut(String) -> Fut,
        Fut: std::future::Future<Output = Result<(), RuntimeError>>,
    {
        Err(RuntimeError::new(
            "llm",
            format!(
                "HTTPS/TLS streaming ('{}') tidak tersedia pada runtime slim mora-rt; gunakan http:// atau build ulang tanpa --slim",
                url
            ),
        ))
    }

    pub async fn llm_ask_schema(
        &self,
        prompt: &str,
        schema_name: &str,
        schemas: &HashMap<String, SchemaDef>,
    ) -> Result<Value, RuntimeError> {
        let (base_url, api_key, model, _, max_retries) = self.llm_env()?;
        let url = format!("{}/chat/completions", base_url);
        let json_schema = schema_to_json_schema(schema_name, schemas)?;
        let json_schema_str = serde_json::to_string(&json_schema)
            .map_err(|e| RuntimeError::new("json", format!("gagal serialisasi schema: {}", e)))?;

        let mut messages = vec![json!({
            "role": "user",
            "content": prompt
        })];

        let mut last_err = String::new();
        for attempt in 0..=max_retries {
            let payload = json!({
                "model": model,
                "messages": messages,
                "response_format": {
                    "type": "json_schema",
                    "json_schema": {
                        "name": schema_name,
                        "strict": true,
                        "schema": json_schema
                    }
                }
            });

            let resp_json = self.post_llm_json(&url, &api_key, &payload).await?;
            let content = extract_chat_content(&resp_json)?;
            let candidate = strip_json_code_fence(&content);

            match serde_json::from_str::<JsonValue>(candidate) {
                Ok(parsed) => {
                    let mut dummy_dims = HashMap::new();
                    let target_ty = Type::Schema(schema_name.to_string());
                    match json_value_to_mora_value(
                        &parsed,
                        &target_ty,
                        schemas,
                        &mut dummy_dims,
                        &HashMap::new(),
                    ) {
                        Ok(val) => return Ok(val),
                        Err(e) => {
                            last_err = e.message;
                        }
                    }
                }
                Err(e) => {
                    last_err = format!("output bukan JSON valid: {}", e);
                }
            }

            if attempt < max_retries {
                messages.push(json!({
                    "role": "assistant",
                    "content": content
                }));
                messages.push(json!({
                    "role": "user",
                    "content": format!(
                        "Validasi gagal terhadap schema '{}': {}. Kembalikan HANYA 1 objek JSON mentah (tanpa teks tambahan/markdown) sesuai JSON Schema ini: {}",
                        schema_name, last_err, json_schema_str
                    )
                }));
            }
        }

        Err(RuntimeError::new(
            "llm",
            format!(
                "validasi output LLM terhadap schema '{}' gagal setelah {} percobaan: {}",
                schema_name,
                max_retries + 1,
                last_err
            ),
        ))
    }

    pub async fn llm_chat(
        &self,
        messages: &[BTreeMap<String, String>],
        tools: Option<&[BTreeMap<String, String>]>,
        options: Option<&BTreeMap<String, String>>,
        schemas: &HashMap<String, SchemaDef>,
    ) -> Result<BTreeMap<String, String>, RuntimeError> {
        if messages.is_empty() {
            return Err(RuntimeError::new(
                "llm",
                "llm.chat membutuhkan minimal 1 pesan dalam messages",
            ));
        }

        let mut outgoing_msgs = Vec::with_capacity(messages.len());
        for (idx, msg) in messages.iter().enumerate() {
            let role = msg.get("role").map(String::as_str).unwrap_or("").trim();
            if role.is_empty() {
                return Err(RuntimeError::new(
                    "llm",
                    format!("pesan llm.chat ke-{} wajib memiliki 'role' non-kosong", idx),
                ));
            }
            let mut obj = Map::new();
            obj.insert("role".to_string(), JsonValue::String(role.to_string()));

            let content = msg.get("content").map(String::as_str).unwrap_or("");
            let tc_raw = msg.get("tool_calls").map(String::as_str).unwrap_or("").trim();
            if !tc_raw.is_empty() && tc_raw != "[]" {
                let tc_val: JsonValue = serde_json::from_str(tc_raw).map_err(|e| {
                    RuntimeError::new(
                        "llm",
                        format!("field 'tool_calls' pesan ke-{} bukan JSON valid: {}", idx, e),
                    )
                })?;
                if !tc_val.is_array() {
                    return Err(RuntimeError::new(
                        "llm",
                        format!("field 'tool_calls' pesan ke-{} harus array JSON", idx),
                    ));
                }
                obj.insert("tool_calls".to_string(), tc_val);
                if content.is_empty() {
                    obj.insert("content".to_string(), JsonValue::Null);
                } else {
                    obj.insert("content".to_string(), JsonValue::String(content.to_string()));
                }
            } else {
                obj.insert("content".to_string(), JsonValue::String(content.to_string()));
            }

            if let Some(name) = msg.get("name").filter(|s| !s.is_empty()) {
                obj.insert("name".to_string(), JsonValue::String(name.clone()));
            }
            if let Some(tc_id) = msg.get("tool_call_id").filter(|s| !s.is_empty()) {
                obj.insert("tool_call_id".to_string(), JsonValue::String(tc_id.clone()));
            }
            outgoing_msgs.push(JsonValue::Object(obj));
        }

        let mut outgoing_tools: Option<Vec<JsonValue>> = None;
        if let Some(tool_list) = tools.filter(|t| !t.is_empty()) {
            let mut arr = Vec::with_capacity(tool_list.len());
            for (idx, tool) in tool_list.iter().enumerate() {
                let name = tool.get("name").map(String::as_str).unwrap_or("").trim();
                if name.is_empty() {
                    return Err(RuntimeError::new(
                        "llm",
                        format!("tool llm.chat ke-{} wajib memiliki 'name' non-kosong", idx),
                    ));
                }
                let params = if let Some(raw_p) =
                    tool.get("parameters").map(String::as_str).filter(|s| !s.trim().is_empty())
                {
                    let parsed: JsonValue = serde_json::from_str(raw_p).map_err(|e| {
                        RuntimeError::new(
                            "llm",
                            format!("parameters tool '{}' bukan JSON valid: {}", name, e),
                        )
                    })?;
                    if !parsed.is_object() {
                        return Err(RuntimeError::new(
                            "llm",
                            format!("parameters tool '{}' harus JSON object", name),
                        ));
                    }
                    parsed
                } else if let Some(schema_name) =
                    tool.get("schema").map(String::as_str).filter(|s| !s.trim().is_empty())
                {
                    schema_to_json_schema(schema_name.trim(), schemas)?
                } else {
                    json!({ "type": "object", "properties": {} })
                };

                let mut fn_obj = Map::new();
                fn_obj.insert("name".to_string(), JsonValue::String(name.to_string()));
                if let Some(desc) = tool.get("description").filter(|s| !s.is_empty()) {
                    fn_obj.insert("description".to_string(), JsonValue::String(desc.clone()));
                }
                fn_obj.insert("parameters".to_string(), params);
                arr.push(json!({
                    "type": "function",
                    "function": JsonValue::Object(fn_obj)
                }));
            }
            outgoing_tools = Some(arr);
        }

        let (base_url, api_key, default_model, _, _) = self.llm_env()?;
        let model = options
            .and_then(|o| o.get("model"))
            .map(String::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().to_string())
            .unwrap_or(default_model);

        let mut payload_obj = Map::new();
        payload_obj.insert("model".to_string(), JsonValue::String(model));
        payload_obj.insert("messages".to_string(), JsonValue::Array(outgoing_msgs));
        if let Some(tools_arr) = outgoing_tools {
            payload_obj.insert("tools".to_string(), JsonValue::Array(tools_arr));
        }

        if let Some(opts) = options {
            if let Some(temp_s) = opts.get("temperature").filter(|s| !s.trim().is_empty()) {
                let temp: f64 = temp_s.trim().parse().map_err(|_| {
                    RuntimeError::new(
                        "llm",
                        format!("opsi 'temperature' llm.chat tidak valid: '{}'", temp_s),
                    )
                })?;
                if !temp.is_finite() {
                    return Err(RuntimeError::new(
                        "llm",
                        "opsi 'temperature' llm.chat harus finite",
                    ));
                }
                let num = serde_json::Number::from_f64(temp).ok_or_else(|| {
                    RuntimeError::new("llm", "opsi 'temperature' llm.chat tidak valid")
                })?;
                payload_obj.insert("temperature".to_string(), JsonValue::Number(num));
            }
            if let Some(max_s) = opts.get("max_tokens").filter(|s| !s.trim().is_empty()) {
                let max_tok: i64 = max_s.trim().parse().map_err(|_| {
                    RuntimeError::new(
                        "llm",
                        format!("opsi 'max_tokens' llm.chat tidak valid: '{}'", max_s),
                    )
                })?;
                if max_tok <= 0 {
                    return Err(RuntimeError::new(
                        "llm",
                        "opsi 'max_tokens' llm.chat harus > 0",
                    ));
                }
                payload_obj.insert(
                    "max_tokens".to_string(),
                    JsonValue::Number(serde_json::Number::from(max_tok)),
                );
            }
            if let Some(tc) = opts.get("tool_choice").map(String::as_str).filter(|s| !s.trim().is_empty()) {
                let t = tc.trim();
                let val = if t.starts_with('{') {
                    let parsed: JsonValue = serde_json::from_str(t).map_err(|e| {
                        RuntimeError::new("llm", format!("opsi 'tool_choice' bukan JSON valid: {}", e))
                    })?;
                    if !parsed.is_object() {
                        return Err(RuntimeError::new(
                            "llm",
                            "opsi 'tool_choice' JSON harus object",
                        ));
                    }
                    parsed
                } else if matches!(t, "auto" | "none" | "required") {
                    JsonValue::String(t.to_string())
                } else {
                    return Err(RuntimeError::new(
                        "llm",
                        format!("opsi 'tool_choice' llm.chat tidak dikenal: '{}'", t),
                    ));
                };
                payload_obj.insert("tool_choice".to_string(), val);
            }
            if let Some(rf) =
                opts.get("response_format").map(String::as_str).filter(|s| !s.trim().is_empty())
            {
                let t = rf.trim();
                let val = if t == "json_object" {
                    json!({ "type": "json_object" })
                } else if t.starts_with('{') {
                    let parsed: JsonValue = serde_json::from_str(t).map_err(|e| {
                        RuntimeError::new(
                            "llm",
                            format!("opsi 'response_format' bukan JSON valid: {}", e),
                        )
                    })?;
                    if !parsed.is_object() {
                        return Err(RuntimeError::new(
                            "llm",
                            "opsi 'response_format' JSON harus object",
                        ));
                    }
                    parsed
                } else {
                    return Err(RuntimeError::new(
                        "llm",
                        format!("opsi 'response_format' llm.chat tidak dikenal: '{}'", t),
                    ));
                };
                payload_obj.insert("response_format".to_string(), val);
            }
        }

        let url = format!("{}/chat/completions", base_url);
        let resp_json = self
            .post_llm_json(&url, &api_key, &JsonValue::Object(payload_obj))
            .await?;

        if let Some(err) = resp_json.get("error") {
            let msg = err
                .get("message")
                .and_then(|m| m.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| err.to_string());
            return Err(RuntimeError::new(
                "llm",
                format!("endpoint LLM mengembalikan error: {}", msg),
            ));
        }

        let choice0 = resp_json
            .get("choices")
            .and_then(|c| c.as_array())
            .and_then(|a| a.first())
            .ok_or_else(|| {
                RuntimeError::new("llm", "response llm.chat tidak memiliki array 'choices[0]'")
            })?;
        let message = choice0.get("message").ok_or_else(|| {
            RuntimeError::new("llm", "response llm.chat tidak memiliki objek 'message'")
        })?;

        let role = message
            .get("role")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("assistant")
            .to_string();
        let content = message
            .get("content")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let finish_reason = choice0
            .get("finish_reason")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let tool_calls = match message.get("tool_calls") {
            Some(tc) if tc.is_array() => serde_json::to_string(tc).unwrap_or_else(|_| "[]".to_string()),
            _ => "[]".to_string(),
        };
        let resp_model = resp_json
            .get("model")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        let usage = resp_json.get("usage");
        let usage_num = |field: &str| -> String {
            usage
                .and_then(|u| u.get(field))
                .and_then(|v| {
                    v.as_i64()
                        .map(|n| n.to_string())
                        .or_else(|| v.as_u64().map(|n| n.to_string()))
                })
                .unwrap_or_else(|| "0".to_string())
        };

        let mut out = BTreeMap::new();
        out.insert("role".to_string(), role);
        out.insert("content".to_string(), content);
        out.insert("finish_reason".to_string(), finish_reason);
        out.insert("tool_calls".to_string(), tool_calls);
        out.insert("model".to_string(), resp_model);
        out.insert("prompt_tokens".to_string(), usage_num("prompt_tokens"));
        out.insert("completion_tokens".to_string(), usage_num("completion_tokens"));
        out.insert("total_tokens".to_string(), usage_num("total_tokens"));
        Ok(out)
    }

    pub async fn llm_embed(&self, texts: &[String]) -> Result<Tensor, RuntimeError> {
        #[derive(Serialize)]
        struct EmbeddingRequest<'a> {
            model: &'a str,
            input: &'a [String],
        }

        #[derive(Deserialize)]
        struct EmbeddingResponse {
            data: Option<Vec<EmbeddingItem>>,
        }

        #[derive(Deserialize)]
        struct EmbeddingItem {
            index: Option<usize>,
            embedding: Option<Vec<f32>>,
        }

        if texts.is_empty() {
            return Err(RuntimeError::new(
                "llm",
                "llm.embed membutuhkan minimal 1 string input",
            ));
        }
        let (base_url, api_key, _, embed_model, _) = self.llm_env()?;
        let url = format!("{}/embeddings", base_url);
        let body_str = serde_json::to_string(&EmbeddingRequest {
            model: &embed_model,
            input: texts,
        })
        .map_err(|e| RuntimeError::new("llm", format!("gagal serialisasi request JSON: {}", e)))?;

        let resp_text = self.post_llm_raw(&url, &api_key, &body_str).await?;
        let parsed: EmbeddingResponse = serde_json::from_str(&resp_text).map_err(|e| {
            RuntimeError::new("llm", format!("response embeddings tidak valid: {}", e))
        })?;
        let data_arr = parsed.data.ok_or_else(|| {
            RuntimeError::new("llm", "response embeddings tidak memiliki array 'data'")
        })?;

        if data_arr.len() != texts.len() {
            return Err(RuntimeError::new(
                "llm",
                format!(
                    "jumlah vektor embedding ({}) tidak sama dengan jumlah input ({})",
                    data_arr.len(),
                    texts.len()
                ),
            ));
        }

        let mut indexed: Vec<(usize, Vec<f32>)> = Vec::with_capacity(data_arr.len());
        for (fallback_idx, entry) in data_arr.into_iter().enumerate() {
            let idx = entry.index.unwrap_or(fallback_idx);
            let vec_f32 = entry.embedding.ok_or_else(|| {
                RuntimeError::new("llm", "entri embedding tidak memiliki array 'embedding'")
            })?;
            if vec_f32.iter().any(|f| !f.is_finite()) {
                return Err(RuntimeError::new("llm", "elemen embedding tidak finite"));
            }
            indexed.push((idx, vec_f32));
        }

        indexed.sort_by_key(|(idx, _)| *idx);
        for (expected_idx, (idx, _)) in indexed.iter().enumerate() {
            if *idx != expected_idx {
                return Err(RuntimeError::new(
                    "llm",
                    format!(
                        "indeks embedding tidak lengkap atau duplikat (mengharapkan {}, ditemukan {})",
                        expected_idx, idx
                    ),
                ));
            }
        }

        if indexed.len() == 1 {
            let (_, row) = indexed.into_iter().next().expect("checked non-empty");
            return Tensor::from_vec(vec![1, row.len()], row);
        }

        let dim = indexed[0].1.len();
        let mut flat = Vec::with_capacity(texts.len() * dim);
        for (_, row) in indexed {
            if row.len() != dim {
                return Err(RuntimeError::new(
                    "llm",
                    format!(
                        "dimensi embedding tidak konsisten: mengharapkan {}, ditemukan {}",
                        dim,
                        row.len()
                    ),
                ));
            }
            flat.extend(row);
        }

        Tensor::from_vec(vec![texts.len(), dim], flat)
    }

    pub async fn llm_embed_one(&self, text: &str) -> Result<Tensor, RuntimeError> {
        let mat = self.llm_embed(&[text.to_string()]).await?;
        let dim = mat.shape.get(1).copied().unwrap_or(0);
        Tensor::from_vec(vec![dim], mat.data)
    }
}

pub fn strip_json_code_fence(raw: &str) -> &str {
    let trimmed = raw.trim();
    let Some(after_open) = trimmed.strip_prefix("```") else {
        return trimmed;
    };
    let Some(inner) = after_open.strip_suffix("```") else {
        return trimmed;
    };
    if let Some((first_line, rest)) = inner.split_once('\n') {
        let tag = first_line.trim();
        if tag.is_empty() || (!tag.starts_with('{') && !tag.starts_with('[')) {
            return rest.trim();
        }
    } else if let Some(rest) = inner.strip_prefix("json") {
        return rest.trim();
    }
    inner.trim()
}

fn extract_chat_content(resp_json: &JsonValue) -> Result<String, RuntimeError> {
    let content = resp_json
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|first| first.get("message"))
        .and_then(|msg| msg.get("content"))
        .and_then(|c| c.as_str())
        .ok_or_else(|| {
            RuntimeError::new(
                "llm",
                "response chat completion tidak memiliki 'choices[0].message.content'",
            )
        })?;
    Ok(content.to_string())
}

pub fn schema_to_json_schema(
    schema_name: &str,
    schemas: &HashMap<String, SchemaDef>,
) -> Result<JsonValue, RuntimeError> {
    let def = schemas.get(schema_name).ok_or_else(|| {
        RuntimeError::new("json", format!("schema '{}' tidak ditemukan", schema_name))
    })?;
    let mut properties = Map::new();
    let mut required = Vec::with_capacity(def.fields.len());
    for (fname, fty) in &def.fields {
        properties.insert(fname.clone(), type_to_json_schema(fty, schemas)?);
        if !matches!(fty, Type::Option(_)) {
            required.push(JsonValue::String(fname.clone()));
        }
    }
    Ok(json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false
    }))
}

fn type_to_json_schema(
    ty: &Type,
    schemas: &HashMap<String, SchemaDef>,
) -> Result<JsonValue, RuntimeError> {
    match ty {
        Type::I64 => Ok(json!({ "type": "integer" })),
        Type::F32 => Ok(json!({ "type": "number" })),
        Type::Bool => Ok(json!({ "type": "boolean" })),
        Type::Str => Ok(json!({ "type": "string" })),
        Type::List(inner) => Ok(json!({
            "type": "array",
            "items": type_to_json_schema(inner, schemas)?
        })),
        Type::Map(k, v) if matches!(**k, Type::Str) => Ok(json!({
            "type": "object",
            "additionalProperties": type_to_json_schema(v, schemas)?
        })),
        Type::Option(inner) => type_to_json_schema(inner, schemas),
        Type::Schema(name) => schema_to_json_schema(name, schemas),
        Type::Tensor(dims) => {
            let mut item_schema = json!({ "type": "number" });
            for _ in dims {
                item_schema = json!({ "type": "array", "items": item_schema });
            }
            Ok(item_schema)
        }
        other => Err(RuntimeError::new(
            "json",
            format!("tipe '{}' tidak didukung di JSON schema", other),
        )),
    }
}

pub fn json_value_to_mora_value(
    val: &JsonValue,
    expected: &Type,
    schemas: &HashMap<String, SchemaDef>,
    runtime_dims: &mut HashMap<String, usize>,
    sig_dims: &HashMap<String, usize>,
) -> Result<Value, RuntimeError> {
    match expected {
        Type::I64 => {
            let n = val.as_i64().ok_or_else(|| {
                RuntimeError::new("json", format!("mengharapkan integer i64, ditemukan {}", val))
            })?;
            Ok(Value::Int(n))
        }
        Type::F32 => {
            let f = val.as_f64().ok_or_else(|| {
                RuntimeError::new("json", format!("mengharapkan angka f32, ditemukan {}", val))
            })?;
            if !f.is_finite() {
                return Err(RuntimeError::new("json", "angka f32 tidak finite"));
            }
            Ok(Value::Float(f as f32, None))
        }
        Type::Bool => {
            let b = val.as_bool().ok_or_else(|| {
                RuntimeError::new("json", format!("mengharapkan boolean, ditemukan {}", val))
            })?;
            Ok(Value::Bool(b))
        }
        Type::Str => {
            let s = val.as_str().ok_or_else(|| {
                RuntimeError::new("json", format!("mengharapkan string, ditemukan {}", val))
            })?;
            Ok(Value::Str(Rc::new(s.to_string())))
        }
        Type::List(inner) => {
            let arr = val.as_array().ok_or_else(|| {
                RuntimeError::new("json", format!("mengharapkan array JSON, ditemukan {}", val))
            })?;
            let mut items = Vec::with_capacity(arr.len());
            for item in arr {
                items.push(json_value_to_mora_value(
                    item,
                    inner,
                    schemas,
                    runtime_dims,
                    sig_dims,
                )?);
            }
            Ok(Value::List(Rc::new(items)))
        }
        Type::Map(k, v) => {
            if !matches!(**k, Type::Str) {
                return Err(RuntimeError::new(
                    "json",
                    format!("JSON hanya mendukung map[str, V], bukan {}", expected),
                ));
            }
            let obj = val.as_object().ok_or_else(|| {
                RuntimeError::new("json", format!("mengharapkan JSON object, ditemukan {}", val))
            })?;
            let mut map = BTreeMap::new();
            for (raw_k, raw_v) in obj {
                let parsed_v = json_value_to_mora_value(
                    raw_v,
                    v,
                    schemas,
                    runtime_dims,
                    sig_dims,
                )?;
                map.insert(MapKey::Str(raw_k.clone()), parsed_v);
            }
            Ok(Value::Map(Rc::new(map)))
        }
        Type::Option(inner) => {
            if val.is_null() {
                Ok(Value::Option(None))
            } else {
                let parsed =
                    json_value_to_mora_value(val, inner, schemas, runtime_dims, sig_dims)?;
                Ok(Value::Option(Some(Box::new(parsed))))
            }
        }
        Type::Schema(name) => {
            let def = schemas.get(name).ok_or_else(|| {
                RuntimeError::new("json", format!("schema '{}' tidak ditemukan", name))
            })?;
            let obj = val.as_object().ok_or_else(|| {
                RuntimeError::new(
                    "json",
                    format!("mengharapkan JSON object untuk schema '{}', ditemukan {}", name, val),
                )
            })?;
            let mut fields = BTreeMap::new();
            for (fname, fty) in &def.fields {
                let Some(raw_field) = obj.get(fname) else {
                    if matches!(fty, Type::Option(_)) {
                        fields.insert(fname.clone(), Value::Option(None));
                        continue;
                    }
                    return Err(RuntimeError::new(
                        "json",
                        format!("field wajib '{}.{}' tidak ditemukan di JSON", name, fname),
                    ));
                };
                let parsed_field = json_value_to_mora_value(
                    raw_field,
                    fty,
                    schemas,
                    runtime_dims,
                    sig_dims,
                )
                .map_err(|e| {
                    RuntimeError::new(
                        e.kind,
                        format!("pada field '{}.{}': {}", name, fname, e.message),
                    )
                })?;
                fields.insert(fname.clone(), parsed_field);
            }
            Ok(Value::Schema {
                name: name.clone(),
                fields: Rc::new(fields),
            })
        }
        Type::Tensor(dims) => {
            let mut actual_shape = vec![None; dims.len()];
            let mut flat = Vec::new();
            parse_json_tensor_rec(val, dims.len(), 0, &mut actual_shape, &mut flat)?;
            let resolved_shape: Vec<usize> = actual_shape
                .into_iter()
                .map(|opt| opt.unwrap_or(0))
                .collect();
            let tensor = Tensor::from_vec(resolved_shape, flat)?;
            enforce_tensor_dims(&tensor, dims, runtime_dims, sig_dims)?;
            Ok(Value::Tensor(Rc::new(tensor)))
        }
        other => Err(RuntimeError::new(
            "json",
            format!("tidak dapat decode JSON ke tipe '{}'", other),
        )),
    }
}

fn parse_json_tensor_rec(
    val: &JsonValue,
    rank: usize,
    axis: usize,
    shape: &mut [Option<usize>],
    out: &mut Vec<f32>,
) -> Result<(), RuntimeError> {
    if axis == rank {
        let f = val.as_f64().ok_or_else(|| {
            RuntimeError::new("json", format!("elemen tensor harus angka, ditemukan {}", val))
        })?;
        if !f.is_finite() {
            return Err(RuntimeError::new("json", "elemen tensor tidak finite"));
        }
        out.push(f as f32);
        return Ok(());
    }
    let arr = val.as_array().ok_or_else(|| {
        RuntimeError::new(
            "json",
            format!("mengharapkan array JSON pada axis tensor ke-{}", axis),
        )
    })?;
    match shape[axis] {
        Some(prev) if prev != arr.len() => {
            return Err(RuntimeError::new(
                "shape",
                format!(
                    "panjang array tensor tidak seragam pada axis {}: sebelumnya {}, sekarang {}",
                    axis,
                    prev,
                    arr.len()
                ),
            ));
        }
        None => shape[axis] = Some(arr.len()),
        _ => {}
    }
    for item in arr {
        parse_json_tensor_rec(item, rank, axis + 1, shape, out)?;
    }
    Ok(())
}

pub fn parse_json_tensor_literal(raw: &str, rank: usize) -> Result<Tensor, RuntimeError> {
    let val: JsonValue = serde_json::from_str(raw)
        .map_err(|e| RuntimeError::new("json", format!("gagal parse JSON: {}", e)))?;
    let mut actual_shape = vec![None; rank];
    let mut flat = Vec::new();
    parse_json_tensor_rec(&val, rank, 0, &mut actual_shape, &mut flat)?;
    let resolved_shape: Vec<usize> = actual_shape
        .into_iter()
        .map(|opt| opt.unwrap_or(0))
        .collect();
    Tensor::from_vec(resolved_shape, flat)
}

pub fn enforce_tensor_dims(
    tensor: &Tensor,
    expected_dims: &[Dim],
    runtime_dims: &mut HashMap<String, usize>,
    sig_dims: &HashMap<String, usize>,
) -> Result<(), RuntimeError> {
    if tensor.shape.len() != expected_dims.len() {
        return Err(RuntimeError::new(
            "shape",
            format!(
                "rank tensor tidak cocok saat runtime: mengharapkan {}, ditemukan {} ({:?})",
                expected_dims.len(),
                tensor.shape.len(),
                tensor.shape
            ),
        ));
    }
    for (axis, (dim_spec, &actual)) in expected_dims.iter().zip(tensor.shape.iter()).enumerate() {
        match dim_spec {
            Dim::Lit(expected) => {
                if actual != *expected {
                    return Err(RuntimeError::new(
                        "shape",
                        format!(
                            "assertion shape runtime gagal pada axis {}: mengharapkan {}, ditemukan {}",
                            axis, expected, actual
                        ),
                    ));
                }
            }
            Dim::Runtime(sym) => {
                if let Some(&bound) = runtime_dims.get(sym) {
                    if actual != bound {
                        return Err(RuntimeError::new(
                            "shape",
                            format!(
                                "dimensi runtime '?{}' tidak cocok pada axis {}: sebelumnya {}, sekarang {}",
                                sym, axis, bound, actual
                            ),
                        ));
                    }
                } else {
                    runtime_dims.insert(sym.clone(), actual);
                }
            }
            Dim::Sym(sym) => {
                if let Some(&bound) = sig_dims.get(sym) {
                    if actual != bound {
                        return Err(RuntimeError::new(
                            "shape",
                            format!(
                                "dimensi simbolik '{}' tidak cocok pada axis {}: mengharapkan {}, ditemukan {}",
                                sym, axis, bound, actual
                            ),
                        ));
                    }
                }
            }
            Dim::BinOp { .. } => {
                let expected = dim_spec
                    .eval(sig_dims, runtime_dims)
                    .map_err(|msg| RuntimeError::new("shape", msg))?;
                if let Some(exp) = expected {
                    if actual != exp {
                        return Err(RuntimeError::new(
                            "shape",
                            format!(
                                "ekspresi dimensi '{}' tidak cocok pada axis {}: mengharapkan {}, ditemukan {}",
                                dim_spec, axis, exp, actual
                            ),
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

pub fn mora_value_to_json_value(val: &Value) -> Result<JsonValue, RuntimeError> {
    match val {
        Value::Int(n) => Ok(json!(n)),
        Value::Float(f, _) => serde_json::Number::from_f64(*f as f64)
            .map(JsonValue::Number)
            .ok_or_else(|| RuntimeError::new("json", "angka float tidak valid untuk JSON")),
        Value::Bool(b) => Ok(json!(b)),
        Value::Str(s) => Ok(JsonValue::String(s.as_str().to_string())),
        Value::List(xs) => {
            let mut arr = Vec::with_capacity(xs.len());
            for item in xs.iter() {
                arr.push(mora_value_to_json_value(item)?);
            }
            Ok(JsonValue::Array(arr))
        }
        Value::Map(m) => {
            let mut obj = Map::new();
            for (k, v) in m.iter() {
                obj.insert(k.to_string(), mora_value_to_json_value(v)?);
            }
            Ok(JsonValue::Object(obj))
        }
        Value::Schema { fields, .. } => {
            let mut obj = Map::new();
            for (k, v) in fields.iter() {
                obj.insert(k.clone(), mora_value_to_json_value(v)?);
            }
            Ok(JsonValue::Object(obj))
        }
        Value::Option(opt) => match opt {
            Some(inner) => mora_value_to_json_value(inner),
            None => Ok(JsonValue::Null),
        },
        Value::Result(res) => {
            let mut obj = Map::new();
            match res {
                Ok(v) => {
                    obj.insert("ok".to_string(), mora_value_to_json_value(v)?);
                }
                Err(e) => {
                    obj.insert("err".to_string(), mora_value_to_json_value(e)?);
                }
            }
            Ok(JsonValue::Object(obj))
        }
        Value::Enum {
            enum_name,
            variant,
            fields,
        } => {
            let mut obj = Map::new();
            obj.insert("enum".to_string(), JsonValue::String(enum_name.clone()));
            obj.insert("variant".to_string(), JsonValue::String(variant.clone()));
            let mut arr = Vec::with_capacity(fields.len());
            for item in fields.iter() {
                arr.push(mora_value_to_json_value(item)?);
            }
            obj.insert("fields".to_string(), JsonValue::Array(arr));
            Ok(JsonValue::Object(obj))
        }
        Value::Tensor(t) => tensor_to_json_rec(&t.data, &t.shape, 0),
        other => Err(RuntimeError::new(
            "json",
            format!("nilai '{}' tidak dapat diserialisasi ke JSON", other),
        )),
    }
}

fn tensor_to_json_rec(data: &[f32], shape: &[usize], axis: usize) -> Result<JsonValue, RuntimeError> {
    if shape.is_empty() {
        return Ok(json!([]));
    }
    if axis == shape.len() - 1 {
        let mut arr = Vec::with_capacity(data.len());
        for &v in data {
            let num = serde_json::Number::from_f64(v as f64)
                .ok_or_else(|| RuntimeError::new("json", "elemen tensor tidak finite"))?;
            arr.push(JsonValue::Number(num));
        }
        return Ok(JsonValue::Array(arr));
    }
    let count = shape[axis];
    let stride = data.len().checked_div(count).unwrap_or(0);
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let slice = &data[i * stride..(i + 1) * stride];
        out.push(tensor_to_json_rec(slice, shape, axis + 1)?);
    }
    Ok(JsonValue::Array(out))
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
    let mut has_conn_close = false;
    let mut has_conn_keep_alive = false;
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key == "content-length" {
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
    let _ = write!(
        &mut wire,
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n",
        resp.status,
        reason,
        resp.content_type,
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
        if let Ok((vk, vv)) = validate_http_header_pair(k, v) {
            let _ = write!(&mut wire, "{}: {}\r\n", vk, vv);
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

#[cfg(test)]
pub(crate) static LLM_ENV_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redact_secret_never_leaks_key() {
        let text = "Bearer sk-secret-12345 failed with sk-secret-12345";
        let redacted = RuntimeClient::redact_secret(text, "sk-secret-12345");
        assert!(!redacted.contains("sk-secret-12345"));
        assert!(redacted.contains("***"));
    }

    #[test]
    fn json_tensor_runtime_dim_binding_and_mismatch() {
        let schemas = HashMap::new();
        let mut rdims = HashMap::new();
        let sdims = HashMap::new();
        let ty = Type::Tensor(vec![Dim::Runtime("N".into()), Dim::Lit(2)]);
        let parsed = json_value_to_mora_value(
            &json!([[1.0, 2.0], [3.0, 4.0], [5.0, 6.0]]),
            &ty,
            &schemas,
            &mut rdims,
            &sdims,
        )
        .unwrap();
        let Value::Tensor(t) = parsed else {
            panic!("expected tensor");
        };
        assert_eq!(t.shape, vec![3, 2]);
        assert_eq!(rdims.get("N"), Some(&3));

        // Second tensor with ?N = 2 must fail with shape error
        let err = json_value_to_mora_value(
            &json!([[1.0, 2.0], [3.0, 4.0]]),
            &ty,
            &schemas,
            &mut rdims,
            &sdims,
        )
        .unwrap_err();
        assert_eq!(err.kind, "shape");
    }

    #[test]
    fn strip_json_code_fence_handles_raw_fenced_and_invalid() {
        assert_eq!(strip_json_code_fence("  {\"a\":1}  "), "{\"a\":1}");
        assert_eq!(
            strip_json_code_fence("```json\n{\"text\":\"ok\",\"confidence\":0.9}\n```"),
            "{\"text\":\"ok\",\"confidence\":0.9}"
        );
        assert_eq!(
            strip_json_code_fence("```\n{\"text\":\"ok\"}\n```"),
            "{\"text\":\"ok\"}"
        );
        assert_eq!(strip_json_code_fence("bukan json"), "bukan json");
    }

    #[tokio::test]
    async fn http_request_response_wire_roundtrip() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let client_task = tokio::spawn(async move {
            let mut cli = TcpStream::connect(addr).await.unwrap();
            let raw = b"POST /ask?lang=id HTTP/1.1\r\nHost: localhost\r\nX-Custom: abc\r\nContent-Length: 13\r\n\r\n{\"ok\":\"halo\"}";
            cli.write_all(raw).await.unwrap();
            let mut resp_buf = String::new();
            cli.read_to_string(&mut resp_buf).await.unwrap();
            resp_buf
        });

        let (mut srv, _) = listener.accept().await.unwrap();
        let req = read_http_request(&mut srv).await.unwrap().unwrap();
        assert_eq!(req.method, "POST");
        assert_eq!(req.path, "/ask");
        assert_eq!(req.query, "lang=id");
        assert_eq!(req.headers.get("x-custom").map(String::as_str), Some("abc"));
        assert_eq!(req.body, "{\"ok\":\"halo\"}");

        let resp = HttpResponse {
            status: 201,
            content_type: "application/json".to_string(),
            body: "{\"done\":true}".to_string(),
            headers: BTreeMap::new(),
        };
        write_http_response(&mut srv, &resp).await.unwrap();

        let wire = client_task.await.unwrap();
        assert!(wire.starts_with("HTTP/1.1 201 Created\r\n"));
        assert!(wire.ends_with("{\"done\":true}"));
    }

    #[test]
    fn parse_plain_http_url_and_chunked_decoder() {
        if !has_proxy_env() {
            assert_eq!(
                parse_plain_http_url("http://localhost:20128/v1/chat/completions"),
                Some((
                    "localhost".to_string(),
                    20128,
                    "localhost:20128".to_string(),
                    "/v1/chat/completions".to_string(),
                ))
            );
            assert_eq!(
                parse_plain_http_url("http://[::1]:8080/health?x=1#frag"),
                Some((
                    "::1".to_string(),
                    8080,
                    "[::1]:8080".to_string(),
                    "/health?x=1".to_string(),
                ))
            );
            assert_eq!(
                parse_plain_http_url("http://example.com"),
                Some((
                    "example.com".to_string(),
                    80,
                    "example.com".to_string(),
                    "/".to_string(),
                ))
            );
            assert_eq!(
                parse_plain_http_url("http://example.com?q=1"),
                Some((
                    "example.com".to_string(),
                    80,
                    "example.com".to_string(),
                    "/?q=1".to_string(),
                ))
            );
        }
        assert!(parse_plain_http_url("https://example.com/v1").is_none());
        assert!(parse_plain_http_url("http://user@example.com/v1").is_none());
        assert!(parse_plain_http_url("http://example.com/a\r\nb").is_none());
        assert!(parse_plain_http_url("http://example.com/bad path").is_none());

        assert_eq!(
            decode_chunked_body(b"4;ext=1\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n").unwrap(),
            Some(b"Wikipedia".to_vec())
        );
        assert_eq!(decode_chunked_body(b"4\r\nWi").unwrap(), None);
        assert_eq!(
            decode_chunked_body(b"2\r\nok\r\n0\r\nX-Checksum: 1\r\n\r\n").unwrap(),
            Some(b"ok".to_vec())
        );
        assert_eq!(
            decode_chunked_body(b"2\r\nok\r\n0\r\nX-Checksum: 1\r\n").unwrap(),
            None
        );
        assert!(decode_chunked_body(b"4\r\nWikiX\r\n0\r\n\r\n").is_err());
    }

    #[tokio::test]
    async fn fast_http_client_handles_content_length_and_chunked_without_init_reqwest() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            // Content-Length POST /v1/embeddings
            let (mut s1, _) = listener.accept().await.unwrap();
            let mut req1 = Vec::new();
            let mut tmp = [0u8; 2048];
            loop {
                let n = s1.read(&mut tmp).await.unwrap();
                if n == 0 {
                    break;
                }
                req1.extend_from_slice(&tmp[..n]);
                if req1.windows(4).any(|w| w == b"\r\n\r\n") && req1.ends_with(b"{\"ping\":1}") {
                    break;
                }
            }
            let req1_str = String::from_utf8_lossy(&req1);
            assert!(req1_str.starts_with("POST /v1/embeddings HTTP/1.1\r\n"));
            assert!(req1_str.contains("Authorization: Bearer secret-tok\r\n"));
            let body1 = "{\"ok\":1}";
            let resp1 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body1.len(),
                body1
            );
            s1.write_all(resp1.as_bytes()).await.unwrap();
            s1.shutdown().await.unwrap();

            // Chunked GET /chunked
            let (mut s2, _) = listener.accept().await.unwrap();
            let mut req2 = Vec::new();
            loop {
                let n = s2.read(&mut tmp).await.unwrap();
                if n == 0 {
                    break;
                }
                req2.extend_from_slice(&tmp[..n]);
                if req2.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let req2_str = String::from_utf8_lossy(&req2);
            assert!(req2_str.starts_with("GET /chunked HTTP/1.1\r\n"));
            let resp2 = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n5\r\n{\"a\":\r\n2\r\n2}\r\n0\r\n\r\n";
            s2.write_all(resp2.as_bytes()).await.unwrap();
            s2.shutdown().await.unwrap();
        });

        let client = RuntimeClient::new(&RuntimeConfig { trace: false, ..Default::default() }).unwrap();
        #[cfg(feature = "tls")]
        assert!(client.http.borrow().is_none());

        let post_url = format!("http://{}/v1/embeddings", addr);
        let json_resp = client
            .post_llm_json(&post_url, "secret-tok", &json!({"ping": 1}))
            .await
            .unwrap();
        assert_eq!(json_resp, json!({"ok": 1}));

        let get_url = format!("http://{}/chunked", addr);
        let chunk_resp = client.http_get(&get_url).await.unwrap();
        assert_eq!(chunk_resp, "{\"a\":2}");

        #[cfg(feature = "tls")]
        assert!(client.http.borrow().is_none());
        server.await.unwrap();
    }

    #[tokio::test]
    async fn fast_http_keep_alive_pool_reuses_and_recovers_stale_connection() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let accepts = Arc::new(AtomicUsize::new(0));
        let accepts_srv = accepts.clone();

        let server = tokio::spawn(async move {
            // Connection #1 handles 5 sequential keep-alive requests, then closes intentionally.
            let (mut s1, _) = listener.accept().await.unwrap();
            accepts_srv.fetch_add(1, Ordering::SeqCst);
            let mut pending = Vec::new();
            for idx in 0..5 {
                let (req, keep_alive) = read_http_request_buffered(&mut s1, &mut pending)
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(req.method, "GET");
                assert!(keep_alive);
                let body = format!("ok-{}", idx);
                let resp = HttpResponse {
                    status: 200,
                    content_type: "text/plain".to_string(),
                    body,
                    headers: BTreeMap::new(),
                };
                write_http_response_with_keep_alive(&mut s1, &resp, true)
                    .await
                    .unwrap();
            }
            let _ = s1.shutdown().await;
            drop(s1);

            // Connection #2 serves the 6th request after client retries stale pooled socket.
            let (mut s2, _) = listener.accept().await.unwrap();
            accepts_srv.fetch_add(1, Ordering::SeqCst);
            let mut pending2 = Vec::new();
            let (_req6, _) = read_http_request_buffered(&mut s2, &mut pending2)
                .await
                .unwrap()
                .unwrap();
            let resp6 = HttpResponse {
                status: 200,
                content_type: "text/plain".to_string(),
                body: "recovered-6".to_string(),
                headers: BTreeMap::new(),
            };
            write_http_response_with_keep_alive(&mut s2, &resp6, false)
                .await
                .unwrap();
        });

        let client = RuntimeClient::new(&RuntimeConfig { trace: false, ..Default::default() }).unwrap();
        let url = format!("http://{}/ping", addr);
        for idx in 0..5 {
            let body = client.http_get(&url).await.unwrap();
            assert_eq!(body, format!("ok-{}", idx));
        }
        assert_eq!(accepts.load(Ordering::SeqCst), 1);
        assert_eq!(client.reused_connections(), 4);
        assert_eq!(client.pool_idle_count(), 1);

        // Give server task a brief moment to close s1 so pooled socket becomes stale.
        tokio::time::sleep(Duration::from_millis(20)).await;
        let body6 = client.http_get(&url).await.unwrap();
        assert_eq!(body6, "recovered-6");
        assert_eq!(accepts.load(Ordering::SeqCst), 2);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn llm_stream_parses_chunked_sse_deltas_and_done() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut pending = Vec::new();
            let (req, keep_alive) = read_http_request_buffered(&mut s, &mut pending)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(req.method, "POST");
            assert_eq!(req.path, "/v1/chat/completions");
            assert!(keep_alive);
            assert!(req.body.contains("\"stream\":true"));

            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: keep-alive\r\n\r\n";
            s.write_all(head.as_bytes()).await.unwrap();

            let chunks = [
                "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"Halo \"}}]}\n\n: keepalive\n\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"Mora\"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"!\"}}]}\n\ndata: [DONE]\n\n",
            ];
            for ch in chunks {
                let frame = format!("{:x}\r\n{}\r\n", ch.len(), ch);
                s.write_all(frame.as_bytes()).await.unwrap();
                s.flush().await.unwrap();
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            s.write_all(b"0\r\n\r\n").await.unwrap();
            s.flush().await.unwrap();
        });

        // Scope env mutation carefully inside a lock; restore afterward.
        let _env_guard = LLM_ENV_TEST_LOCK.lock().await;
        let prev_key = std::env::var("MORA_LLM_API_KEY").ok();
        let prev_base = std::env::var("MORA_LLM_BASE_URL").ok();
        std::env::set_var("MORA_LLM_API_KEY", "sk-stream-test-secret");
        std::env::set_var("MORA_LLM_BASE_URL", format!("http://{}/v1", addr));

        let client = RuntimeClient::new(&RuntimeConfig { trace: false, ..Default::default() }).unwrap();
        let mut received = Vec::new();
        let full = client
            .llm_stream("Say hi", |delta| {
                received.push(delta);
                async { Ok(()) }
            })
            .await
            .unwrap();

        match prev_key {
            Some(v) => std::env::set_var("MORA_LLM_API_KEY", v),
            None => std::env::remove_var("MORA_LLM_API_KEY"),
        }
        match prev_base {
            Some(v) => std::env::set_var("MORA_LLM_BASE_URL", v),
            None => std::env::remove_var("MORA_LLM_BASE_URL"),
        }
        drop(_env_guard);

        assert_eq!(received, vec!["Halo ", "Mora", "!"]);
        assert_eq!(full, "Halo Mora!");
        assert_eq!(client.pool_idle_count(), 1);
        server.await.unwrap();
    }

    #[test]
    fn dotenv_parses_quotes_comments_and_respects_existing_env() {
        let parsed = parse_dotenv_lines(
            r#"
# Comment line
MORA_DOTENV_PLAIN=deepseek-chat # inline comment
export MORA_DOTENV_QUOTED="https://api.example.com/v1"
MORA_DOTENV_SINGLE='sk-single#kept'
MORA_DOTENV_EMPTY=
123_BAD_KEY=ignored
"#,
        );
        assert_eq!(
            parsed,
            vec![
                ("MORA_DOTENV_PLAIN".to_string(), "deepseek-chat".to_string()),
                (
                    "MORA_DOTENV_QUOTED".to_string(),
                    "https://api.example.com/v1".to_string()
                ),
                ("MORA_DOTENV_SINGLE".to_string(), "sk-single#kept".to_string()),
                ("MORA_DOTENV_EMPTY".to_string(), String::new()),
            ]
        );

        let dir = std::env::temp_dir().join(format!("mora_dotenv_rt_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let target_mr = dir.join("demo.mr");
        std::fs::write(&target_mr, "fn main() {}\n").unwrap();
        std::fs::write(
            dir.join(".env"),
            "MORA_DOTENV_TEST_NEW_KEY=from_dotenv\nMORA_DOTENV_TEST_EXISTING_KEY=overwritten\nMORA_DOTENV_TEST_EMPTY_KEY=\n",
        )
        .unwrap();

        std::env::set_var("MORA_DOTENV_TEST_EXISTING_KEY", "shell_value");
        std::env::remove_var("MORA_DOTENV_TEST_NEW_KEY");
        std::env::remove_var("MORA_DOTENV_TEST_EMPTY_KEY");

        load_dotenv_for_target(Some(&target_mr));

        assert_eq!(
            std::env::var("MORA_DOTENV_TEST_NEW_KEY").as_deref(),
            Ok("from_dotenv")
        );
        assert_eq!(
            std::env::var("MORA_DOTENV_TEST_EXISTING_KEY").as_deref(),
            Ok("shell_value")
        );
        assert!(std::env::var_os("MORA_DOTENV_TEST_EMPTY_KEY").is_none());

        std::env::remove_var("MORA_DOTENV_TEST_NEW_KEY");
        std::env::remove_var("MORA_DOTENV_TEST_EXISTING_KEY");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn generic_sse_parser_handles_bom_crlf_multiline_id_retry_comments_and_split_chunks() {
        let mut parser = GenericSseParser::new();
        let mut events = Vec::new();
        events.extend(parser.push_bytes(b"\xEF\xBB\xBF: keep-alive ping\r\n"));
        events.extend(parser.push_bytes(b"event: ignored_no_data\n\n"));
        // Split CRLF right between \r and \n across chunks
        events.extend(parser.push_bytes(b"id: 42\r"));
        events.extend(parser.push_bytes(b"\nevent: token\r\n"));
        events.extend(parser.push_bytes(b"data: line1\rdata:line2\r\n"));
        events.extend(parser.push_bytes(b"retry: 1500\r\n\r\n"));
        // Event with invalid NUL id (ignored, preserves id=42) and invalid retry, default event=message
        events.extend(parser.push_bytes(b"id: bad\0id\nretry: abc\ndata: final"));
        events.extend(parser.finish());

        assert_eq!(events.len(), 2);
        assert_eq!(
            events[0],
            SseEvent {
                event: "token".to_string(),
                data: "line1\nline2".to_string(),
                id: "42".to_string(),
                retry: Some("1500".to_string()),
            }
        );
        assert_eq!(
            events[1],
            SseEvent {
                event: "message".to_string(),
                data: "final".to_string(),
                id: "42".to_string(),
                retry: None,
            }
        );
    }

    #[test]
    fn http_validation_rejects_invalid_method_and_crlf_headers() {
        assert_eq!(validate_http_method("patch").unwrap(), "PATCH");
        assert!(validate_http_method("").is_err());
        assert!(validate_http_method("GET / HTTP/1.1").is_err());
        assert!(validate_http_method("POST\r\n").is_err());

        assert_eq!(
            validate_http_header_pair("X-Test", "val\t1").unwrap(),
            ("X-Test".to_string(), "val\t1".to_string())
        );
        assert!(validate_http_header_pair("", "v").is_err());
        assert!(validate_http_header_pair("Bad Header", "v").is_err());
        assert!(validate_http_header_pair("X-Test", "abc\r\nInjected: 1").is_err());
        assert!(validate_http_header_pair("X-Test", "abc\0def").is_err());

        assert!(is_sensitive_header("Authorization"));
        assert!(is_sensitive_header("x-api-key"));
        assert!(!is_sensitive_header("Content-Type"));
    }

    #[tokio::test]
    async fn http_response_writes_custom_headers_and_filters_framing_headers() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let cli = tokio::spawn(async move {
            let mut s = TcpStream::connect(addr).await.unwrap();
            let mut buf = Vec::new();
            s.read_to_end(&mut buf).await.unwrap();
            String::from_utf8(buf).unwrap()
        });
        let (mut srv, _) = listener.accept().await.unwrap();
        let mut headers = BTreeMap::new();
        headers.insert("x-custom-id".to_string(), "req-99".to_string());
        headers.insert("content-length".to_string(), "999999".to_string());
        headers.insert("connection".to_string(), "keep-alive".to_string());
        let resp = HttpResponse {
            status: 202,
            content_type: "text/plain".to_string(),
            body: "accepted".to_string(),
            headers,
        };
        write_http_response(&mut srv, &resp).await.unwrap();
        let raw = cli.await.unwrap();
        assert!(raw.starts_with("HTTP/1.1 202 Status\r\n"));
        assert!(raw.contains("Content-Length: 8\r\n"));
        assert!(!raw.contains("999999"));
        assert!(raw.contains("x-custom-id: req-99\r\n"));
        assert!(raw.ends_with("accepted"));
    }

    #[test]
    fn option_json_schema_and_deserialization() {
        let mut schemas = HashMap::new();
        let cfg_fields = vec![
            ("host".to_string(), Type::Str),
            ("port".to_string(), Type::Option(Box::new(Type::I64))),
            ("note".to_string(), Type::Option(Box::new(Type::Str))),
        ];
        schemas.insert(
            "Cfg".to_string(),
            SchemaDef {
                name: "Cfg".to_string(),
                field_map: cfg_fields.iter().cloned().collect(),
                fields: cfg_fields,
            },
        );

        let js = schema_to_json_schema("Cfg", &schemas).unwrap();
        let req = js["required"].as_array().unwrap();
        assert_eq!(req, &vec![json!("host")]);
        assert_eq!(js["properties"]["port"]["type"], "integer");

        let mut rd = HashMap::new();
        let sd = HashMap::new();
        let decoded = json_value_to_mora_value(
            &json!({ "host": "localhost", "port": 8080 }),
            &Type::Schema("Cfg".to_string()),
            &schemas,
            &mut rd,
            &sd,
        )
        .unwrap();
        let Value::Schema { fields, .. } = decoded else {
            panic!("expected Schema");
        };
        assert!(matches!(fields["port"], Value::Option(Some(_))));
        assert!(matches!(fields["note"], Value::Option(None)));

        let decoded_null = json_value_to_mora_value(
            &json!({ "host": "localhost", "port": null }),
            &Type::Schema("Cfg".to_string()),
            &schemas,
            &mut rd,
            &sd,
        )
        .unwrap();
        let Value::Schema { fields: fields2, .. } = decoded_null else {
            panic!("expected Schema");
        };
        assert!(matches!(fields2["port"], Value::Option(None)));
    }

    #[tokio::test]
    async fn llm_chat_multi_turn_tool_calling_and_options() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        tokio::spawn(async move {
            for turn in 0..2 {
                let (mut s, _) = listener.accept().await.unwrap();
                let mut pending = Vec::new();
                let (req, _) = read_http_request_buffered(&mut s, &mut pending)
                    .await
                    .unwrap()
                    .unwrap();
                let body: JsonValue = serde_json::from_str(&req.body).unwrap();
                assert_eq!(body["model"], "custom-model-v2");
                assert!((body["temperature"].as_f64().unwrap() - 0.2).abs() < 1e-6);
                assert_eq!(body["max_tokens"], 256);

                let resp_json = if turn == 0 {
                    assert_eq!(body["tools"][0]["function"]["name"], "lookup");
                    assert_eq!(
                        body["tools"][0]["function"]["parameters"]["required"],
                        json!(["city"])
                    );
                    assert_eq!(body["messages"].as_array().unwrap().len(), 2);
                    json!({
                        "model": "custom-model-v2",
                        "choices": [{
                            "index": 0,
                            "finish_reason": "tool_calls",
                            "message": {
                                "role": "assistant",
                                "content": null,
                                "tool_calls": [{
                                    "id": "call_1",
                                    "type": "function",
                                    "function": {
                                        "name": "lookup",
                                        "arguments": "{\"city\":\"Jakarta\"}"
                                    }
                                }]
                            }
                        }],
                        "usage": { "prompt_tokens": 20, "completion_tokens": 10, "total_tokens": 30 }
                    })
                } else {
                    let msgs = body["messages"].as_array().unwrap();
                    assert_eq!(msgs.len(), 4);
                    assert!(msgs[2]["finish_reason"].is_null());
                    assert_eq!(msgs[2]["tool_calls"][0]["id"], "call_1");
                    assert_eq!(msgs[3]["role"], "tool");
                    assert_eq!(msgs[3]["tool_call_id"], "call_1");
                    json!({
                        "model": "custom-model-v2",
                        "choices": [{
                            "index": 0,
                            "finish_reason": "stop",
                            "message": {
                                "role": "assistant",
                                "content": "Cerah di Jakarta (31C)."
                            }
                        }],
                        "usage": { "prompt_tokens": 40, "completion_tokens": 8, "total_tokens": 48 }
                    })
                };
                let resp = HttpResponse {
                    status: 200,
                    content_type: "application/json".to_string(),
                    body: serde_json::to_string(&resp_json).unwrap(),
                    headers: BTreeMap::new(),
                };
                write_http_response(&mut s, &resp).await.unwrap();
            }
        });

        let _env_guard = LLM_ENV_TEST_LOCK.lock().await;
        let prev_key = std::env::var("MORA_LLM_API_KEY").ok();
        let prev_base = std::env::var("MORA_LLM_BASE_URL").ok();
        std::env::set_var("MORA_LLM_API_KEY", "sk-chat-test-secret");
        std::env::set_var("MORA_LLM_BASE_URL", format!("http://{}/v1", addr));

        let mut schemas = HashMap::new();
        let wa_fields = vec![
            ("city".to_string(), Type::Str),
            ("unit".to_string(), Type::Option(Box::new(Type::Str))),
        ];
        schemas.insert(
            "WeatherArgs".to_string(),
            SchemaDef {
                name: "WeatherArgs".to_string(),
                field_map: wa_fields.iter().cloned().collect(),
                fields: wa_fields,
            },
        );

        let mut sys = BTreeMap::new();
        sys.insert("role".to_string(), "system".to_string());
        sys.insert("content".to_string(), "You use tools.".to_string());
        let mut usr = BTreeMap::new();
        usr.insert("role".to_string(), "user".to_string());
        usr.insert("content".to_string(), "Cuaca Jakarta?".to_string());

        let mut tool = BTreeMap::new();
        tool.insert("name".to_string(), "lookup".to_string());
        tool.insert("description".to_string(), "Lookup city weather".to_string());
        tool.insert("schema".to_string(), "WeatherArgs".to_string());

        let mut opts = BTreeMap::new();
        opts.insert("model".to_string(), "custom-model-v2".to_string());
        opts.insert("temperature".to_string(), "0.2".to_string());
        opts.insert("max_tokens".to_string(), "256".to_string());
        opts.insert("tool_choice".to_string(), "auto".to_string());

        let client = RuntimeClient::new(&RuntimeConfig { trace: false, ..Default::default() }).unwrap();
        let mut msgs = vec![sys, usr];
        let tools = vec![tool];
        let r1 = client
            .llm_chat(&msgs, Some(&tools), Some(&opts), &schemas)
            .await
            .unwrap();
        assert_eq!(r1["finish_reason"], "tool_calls");
        assert_eq!(r1["total_tokens"], "30");
        assert!(r1["tool_calls"].contains("call_1"));

        msgs.push(r1);
        let mut tool_msg = BTreeMap::new();
        tool_msg.insert("role".to_string(), "tool".to_string());
        tool_msg.insert("tool_call_id".to_string(), "call_1".to_string());
        tool_msg.insert("content".to_string(), "{\"temp\":31}".to_string());
        msgs.push(tool_msg);

        let r2 = client
            .llm_chat(&msgs, Some(&tools), Some(&opts), &schemas)
            .await
            .unwrap();
        assert_eq!(r2["finish_reason"], "stop");
        assert_eq!(r2["content"], "Cerah di Jakarta (31C).");
        assert_eq!(r2["total_tokens"], "48");

        match prev_key {
            Some(v) => std::env::set_var("MORA_LLM_API_KEY", v),
            None => std::env::remove_var("MORA_LLM_API_KEY"),
        }
        match prev_base {
            Some(v) => std::env::set_var("MORA_LLM_BASE_URL", v),
            None => std::env::remove_var("MORA_LLM_BASE_URL"),
        }
    }
}
