// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

mod client;
mod curl_impersonate;
mod http_wire;
mod json;
mod llm;
mod sse;
#[cfg(test)]
mod tests;

use crate::hybrid::HybridNativeArtifact;

pub use client::RuntimeClient;
pub use curl_impersonate::{http_request_impersonate, ImpersonateRequest};
pub use http_wire::{
    fold_header_value, format_cookie_header, http_status_reason, multipart_encode, multipart_parse, parse_cookies,
    read_http_request, read_http_request_buffered, validate_http_header_pair, validate_http_method,
    write_http_response, write_http_response_with_keep_alive,
};
pub use json::{
    enforce_tensor_dims, json_value_to_mora_value, mora_value_to_json_value,
    parse_json_tensor_literal, schema_to_json_schema, strip_json_code_fence,
};
pub use sse::{GenericSseParser, SseEvent, SseStreamHandle};

#[cfg(test)]
pub(crate) static LLM_ENV_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Debug, Clone, Default)]
pub struct RuntimeConfig {
    pub trace: bool,
    pub args: Vec<String>,
    pub hybrid: Option<HybridNativeArtifact>,
}

pub(super) fn redact_secrets(input: &str, secrets: &[String]) -> String {
    let mut out = input.to_string();
    for s in secrets {
        if !s.is_empty() {
            out = out.replace(s, "***");
        }
    }
    out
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

/// The interpreter and the checker recurse per call and per nesting level, and a Windows main
/// thread has only 1 MB. The stack is reserved, not committed, so it costs nothing until used.
const BIG_STACK_BYTES: usize = 256 * 1024 * 1024;

/// Runs `f` on a 256 MiB thread. Falls back to the calling thread if the OS refuses the stack
/// (for example a tight virtual memory limit). A panic in `f` exits with code 101.
pub fn run_on_big_stack(f: fn() -> std::process::ExitCode) -> std::process::ExitCode {
    match std::thread::Builder::new()
        .name("mora-main".to_string())
        .stack_size(BIG_STACK_BYTES)
        .spawn(f)
    {
        Ok(handle) => handle.join().unwrap_or(std::process::ExitCode::from(101)),
        Err(_) => f(),
    }
}
