// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::VecDeque;

use serde_json::Value as JsonValue;
use tokio::io::AsyncReadExt;
use tokio::net::TcpStream;

use crate::diagnostic::RuntimeError;

use super::http_wire::{
    ParsedHttpHead, MAX_FAST_HTTP_BODY_BYTES, MAX_FAST_HTTP_HEADER_BYTES,
};
use super::redact_secrets;

pub struct SseStreamHandle {
    pub(super) inner: SseStreamInner,
}

pub(super) enum SseStreamInner {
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
    pub(super) fn from_tcp(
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChunkParseState {
    SizeLine,
    Data(usize),
    DataCrlf,
    Trailers,
    Done,
}

pub(super) struct ChunkedStreamDecoder {
    buf: Vec<u8>,
    state: ChunkParseState,
    total_decoded: usize,
}

impl ChunkedStreamDecoder {
    pub(super) fn new(initial: &[u8]) -> Self {
        let mut buf = Vec::with_capacity(initial.len().max(1024));
        buf.extend_from_slice(initial);
        Self {
            buf,
            state: ChunkParseState::SizeLine,
            total_decoded: 0,
        }
    }

    pub(super) fn is_done(&self) -> bool {
        self.state == ChunkParseState::Done
    }

    pub(super) fn has_leftover(&self) -> bool {
        !self.buf.is_empty()
    }

    pub(super) fn push(&mut self, incoming: &[u8]) -> Result<Vec<u8>, String> {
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

pub(super) struct SseLineParser {
    line_buf: Vec<u8>,
    data_lines: Vec<String>,
    done: bool,
}

impl SseLineParser {
    pub(super) fn new() -> Self {
        Self {
            line_buf: Vec::new(),
            data_lines: Vec::new(),
            done: false,
        }
    }

    pub(super) fn is_done(&self) -> bool {
        self.done
    }

    pub(super) fn push_bytes(&mut self, bytes: &[u8]) -> Result<Vec<String>, RuntimeError> {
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

    pub(super) fn finish(&mut self) -> Result<Vec<String>, RuntimeError> {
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

pub(super) fn extract_sse_delta(v: &JsonValue) -> Result<Option<String>, RuntimeError> {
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
