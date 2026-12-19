// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
fn atomic_write(path: &str, content: &[u8]) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind, Write};
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let pid = std::process::id();
    let destination = std::path::Path::new(path);
    let parent = destination.parent().unwrap_or_else(|| std::path::Path::new(""));
    for attempt in 0..128 {
        let candidate = format!(".mora-checkpoint-{pid}-{attempt}");
        if destination.file_name().is_some_and(|name| name.eq_ignore_ascii_case(candidate.as_str())) {
            continue;
        }
        let temporary = parent.join(candidate);
        let mut file = match options.open(&temporary) {
            Ok(file) => file,
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        };
        let written = file.write_all(content);
        drop(file);
        let result = written.and_then(|()| std::fs::rename(&temporary, path));
        if result.is_err() {
            std::fs::remove_file(&temporary)?;
        }
        return result;
    }
    Err(Error::new(ErrorKind::AlreadyExists, "checkpoint temporary paths exhausted"))
}


use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use crate::ast::*;
use crate::diagnostic::RuntimeError;
use crate::py_bridge::PythonBridge;
use crate::runtime::{json_value_to_mora_value, mora_value_to_json_value};
use crate::span::Span;
use crate::types::Type;
use crate::value::{
    AtomicBoolInner, AtomicF64Inner, AtomicI64Inner, ChanInner, ChildProcInner, HttpResponse, MapKey,
    MutexInner, ProcOutput, RwLockInner, UnixListenerInner,
    UnixStreamInner, Value,
};

use super::eval::eval_expr;
use super::{call_user_fn, Env, SharedState};

pub(super) fn is_sync_namespace_call(ns: &str, method: &str) -> bool {
    matches!(
        (ns, method),
        ("toml" | "yaml", "parse")
            | ("json", "parse" | "try_parse" | "stringify")
            | ("http", "text" | "json" | "response" | "sse_response" | "query_param" | "multipart_encode" | "multipart_parse" | "parse_cookies" | "cookie_header")
            | ("env", "get" | "get_or")
            | ("gguf", "meta" | "tensors" | "load" | "set_meta" | "save")
            | (
                "fs",
                "read"
                    | "write"
                    | "read_bytes"
                    | "write_bytes"
                    | "exists"
                    | "list_dir"
                    | "mkdir"
                    | "remove"
                    | "is_dir"
                    | "file_size"
                    | "rename"
                    | "atomic_write"
                    | "walk_parallel"
                    | "mmap"
            )
            | ("sys", "hardware")
            | ("path", "join" | "dirname" | "basename" | "extension" | "normalize" | "is_abs")
            | (
                "bytes",
                "alloc"
                    | "from_str"
                    | "from_list"
                    | "from_hex"
                    | "from_base64"
                    | "from_base64url"
                    | "read_u8"
                    | "read_u16_le"
                    | "read_u16_be"
                    | "read_u32_le"
                    | "read_u32_be"
                    | "read_u64_le"
                    | "read_u64_be"
                    | "write_u16_le"
                    | "write_u16_be"
                    | "write_u32_le"
                    | "write_u32_be"
                    | "write_u64_le"
                    | "write_u64_be"
                    | "patch"
                    | "write_varint"
                    | "write_varlong"
                    | "read_varint"
                    | "read_varlong"
            )
            | ("safetensors", "read_header" | "load_bytes" | "save")
            | ("tok", "encode" | "decode")
            | (
                "term",
                "is_tty"
                    | "size"
                    | "enable_raw"
                    | "disable_raw"
                    | "enter_alt_screen"
                    | "leave_alt_screen"
                    | "read_event"
            )
            | (
                "pty",
                "spawn"
                    | "read"
                    | "write"
                    | "write_str"
                    | "resize"
                    | "pid"
                    | "is_alive"
                    | "child_pids"
                    | "wait"
                    | "kill"
                    | "close"
            )
            | (
                "str",
                "split"
                    | "contains"
                    | "starts_with"
                    | "ends_with"
                    | "lower"
                    | "upper"
                    | "trim"
                    | "replace"
                    | "slice"
                    | "join"
                    | "byte_at"
                    | "from_byte"
                    | "to_utf16_bytes"
                    | "from_utf16_bytes"
            )
            | ("os", "args" | "exit" | "pid" | "chmod")
            | ("chan", "new")
            | ("sync", "mutex" | "rwlock" | "atomic_i64" | "atomic_bool" | "atomic_f64")
            | ("proc", "run")
            | ("time", "now_ms" | "now_iso")
            | ("math", "pi" | "e" | "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "atan2" | "sqrt" | "pow" | "floor" | "ceil" | "round" | "abs" | "exp" | "ln" | "min" | "max" | "clamp")
            | ("io", "eprint" | "read_line" | "read_exact" | "write_bytes")
            | (
                "db",
                "exec"
                    | "exec_params"
                    | "query"
                    | "query_params"
                    | "put_vec"
                    | "get_vec"
                    | "load_vecs"
                    | "load_vecs_by_keys"
                    | "vec_keys"
                    | "delete_vec"
            )
            | ("crypto", "sha256" | "keccak256" | "sha1" | "hmac_sha256" | "hmac_sha256_bytes" | "sha256_bytes" | "jwt_sign" | "jwt_verify" | "aes_gcm_encrypt" | "aes_gcm_decrypt" | "aes_cbc_encrypt" | "aes_cbc_decrypt" | "aes_cfb8_encrypt" | "aes_cfb8_decrypt" | "hkdf_sha256" | "blake2b" | "pbkdf2_sha256" | "scrypt" | "argon2id" | "p256_keypair" | "p256_sign" | "p256_verify" | "p256_ecdh" | "p256_pub_valid" | "x25519_keypair" | "x25519_dh" | "ct_eq" | "random_hex" | "uuid4")
            | ("regex", "is_match" | "match" | "find" | "find_all" | "replace" | "captures")
            | ("url", "parse" | "encode" | "decode" | "build_query")
            | ("gzip", "compress" | "decompress")
            | ("zip", "create" | "extract" | "list")
            | ("ffi", "null" | "is_null" | "to_int" | "from_int" | "dlopen" | "dlsym" | "dlclose" | "bytes_ptr" | "bytes_from_ptr" | "alloc" | "free" | "read_i64" | "write_i64" | "read_f32" | "write_f32" | "read_u32" | "write_u32" | "read_u8" | "write_u8" | "read_ptr" | "write_ptr" | "callback")
            | ("autograd", "reset" | "track" | "detach" | "backward" | "grad")
            | ("py", "eval" | "call")
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn call_namespace_sync(
    shared: &Rc<SharedState>,
    ns: &str,
    method: &str,
    args: &[Value],
    type_arg: Option<&Type>,
    runtime_dims: &mut HashMap<String, usize>,
    sig_dims: &HashMap<String, usize>,
    span: Span,
) -> Option<Result<Value, RuntimeError>> {
    match (ns, method) {
        ("toml" | "yaml", "parse") => {
            let Value::Str(raw) = &args[0] else {
                return Some(Err(RuntimeError::new(
                    ns,
                    format!("argumen {}.parse harus str", ns),
                )
                .with_span(span)));
            };
            let Some(target_ty) = type_arg else {
                return Some(Err(RuntimeError::new(
                    ns,
                    format!("target tipe {}.parse tidak ditemukan", ns),
                )
                .with_span(span)));
            };
            let parsed = match ns {
                "toml" => crate::manifest::parse_toml_to_json(raw),
                _ => crate::yaml::parse_yaml_to_json(raw),
            };
            let parsed = match parsed {
                Ok(v) => v,
                Err(e) => return Some(Err(RuntimeError::new(ns, e).with_span(span))),
            };
            Some(
                json_value_to_mora_value(&parsed, target_ty, &shared.schemas, runtime_dims, sig_dims)
                    .map_err(|e| {
                        RuntimeError::new(
                            if e.kind == "json" { ns } else { e.kind.as_str() },
                            e.message,
                        )
                        .with_span(span)
                    }),
            )
        }
        ("json", "parse" | "try_parse") => {
            let try_mode = method == "try_parse";
            let Value::Str(raw) = &args[0] else {
                return Some(Err(RuntimeError::new("json", format!("argumen json.{method} harus str"))
                    .with_span(span)));
            };
            let Some(target_ty) = type_arg else {
                return Some(Err(
                    RuntimeError::new("json", format!("target tipe json.{method} tidak ditemukan"))
                        .with_span(span),
                ));
            };
            let parsed: serde_json::Value = match serde_json::from_str(raw) {
                Ok(v) => v,
                Err(e) => {
                    let msg = format!("gagal parse JSON: {}", e);
                    if try_mode {
                        return Some(Ok(Value::Result(Err(Box::new(Value::Str(Rc::new(msg)))))));
                    }
                    return Some(Err(RuntimeError::new("json", msg).with_span(span)));
                }
            };
            if try_mode {
                return Some(Ok(Value::Result(
                    match json_value_to_mora_value(&parsed, target_ty, &shared.schemas, runtime_dims, sig_dims) {
                        Ok(v) => Ok(Box::new(v)),
                        Err(e) => Err(Box::new(Value::Str(Rc::new(e.message)))),
                    },
                )));
            }
            Some(
                json_value_to_mora_value(&parsed, target_ty, &shared.schemas, runtime_dims, sig_dims)
                    .map_err(|e| e.with_span(span)),
            )
        }
        ("json", "stringify") => {
            let json_val = match mora_value_to_json_value(&args[0]) {
                Ok(v) => v,
                Err(e) => return Some(Err(e.with_span(span))),
            };
            let text = match serde_json::to_string(&json_val) {
                Ok(t) => t,
                Err(e) => {
                    return Some(Err(
                        RuntimeError::new("json", format!("gagal serialisasi JSON: {}", e))
                            .with_span(span),
                    ))
                }
            };
            Some(Ok(Value::Str(Rc::new(text))))
        }
        ("http", "text") => {
            let (Value::Int(status), Value::Str(body)) = (&args[0], &args[1]) else {
                return Some(Err(
                    RuntimeError::new("http", "argumen http.text harus (i64, str)")
                        .with_span(span),
                ));
            };
            Some(Ok(Value::Response(Rc::new(HttpResponse {
                status: *status,
                content_type: "text/plain; charset=utf-8".to_string(),
                body: body.as_str().to_string(),
                headers: BTreeMap::new(),
            }))))
        }
        ("http", "json") => {
            let Value::Int(status) = &args[0] else {
                return Some(Err(
                    RuntimeError::new("http", "status http.json harus i64").with_span(span),
                ));
            };
            let jval = match mora_value_to_json_value(&args[1]) {
                Ok(v) => v,
                Err(e) => return Some(Err(e.with_span(span))),
            };
            let body = match serde_json::to_string(&jval) {
                Ok(b) => b,
                Err(e) => {
                    return Some(Err(RuntimeError::new(
                        "json",
                        format!("gagal serialisasi JSON http.json: {}", e),
                    )
                    .with_span(span)))
                }
            };
            Some(Ok(Value::Response(Rc::new(HttpResponse {
                status: *status,
                content_type: "application/json".to_string(),
                body,
                headers: BTreeMap::new(),
            }))))
        }
        ("http", "response") => {
            let (Value::Int(status), Value::Str(content_type), Value::Str(body)) =
                (&args[0], &args[1], &args[2])
            else {
                return Some(Err(RuntimeError::new(
                    "http",
                    "argumen http.response harus (i64, str, str, [map[str, str]])",
                )
                .with_span(span)));
            };
            let mut headers = BTreeMap::new();
            if args.len() == 4 {
                let hdrs = match parse_http_headers_arg(&args[3], "http.response", span) {
                    Ok(h) => h,
                    Err(e) => return Some(Err(e)),
                };
                for (k, v) in hdrs {
                    let lower = k.to_ascii_lowercase();
                    headers
                        .entry(lower.clone())
                        .and_modify(|existing: &mut String| {
                            crate::runtime::fold_header_value(&lower, existing, &v)
                        })
                        .or_insert(v);
                }
            }
            let safe_ct = match crate::runtime::validate_http_header_pair(
                "content-type",
                content_type.as_str(),
            ) {
                Ok((_, v)) => v,
                Err(e) => return Some(Err(e.with_span(span))),
            };
            Some(Ok(Value::Response(Rc::new(HttpResponse {
                status: *status,
                content_type: safe_ct,
                body: body.as_str().to_string(),
                headers,
            }))))
        }
        ("http", "sse_response") => {
            let Value::Chan(ch) = &args[0] else {
                return Some(Err(RuntimeError::new(
                    "http",
                    "argumen events 'http.sse_response' harus chan[map[str, str]]",
                )
                .with_span(span)));
            };
            let status = if args.len() >= 2 {
                let Value::Int(st) = &args[1] else {
                    return Some(Err(RuntimeError::new(
                        "http",
                        "status 'http.sse_response' harus i64",
                    )
                    .with_span(span)));
                };
                *st
            } else {
                200
            };
            let mut headers = BTreeMap::new();
            if args.len() == 3 {
                let hdrs = match parse_http_headers_arg(&args[2], "http.sse_response", span) {
                    Ok(h) => h,
                    Err(e) => return Some(Err(e)),
                };
                for (k, v) in hdrs {
                    headers.insert(k.to_ascii_lowercase(), v);
                }
            }
            let sid = super::server::register_sse_response_stream(ch.clone());
            headers.insert("__mora_sse_stream_id".to_string(), sid.to_string());
            Some(Ok(Value::Response(Rc::new(HttpResponse {
                status,
                content_type: "text/event-stream".to_string(),
                body: String::new(),
                headers,
            }))))
        }
        ("http", "query_param") => {
            let (Value::Str(query), Value::Str(key)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new(
                    "http",
                    "argumen http.query_param harus (str, str)",
                )
                .with_span(span)));
            };
            Some(Ok(match extract_query_param(query.as_str(), key.as_str()) {
                Some(v) => Value::Option(Some(Box::new(Value::Str(Rc::new(v))))),
                None => Value::Option(None),
            }))
        }
        ("http", "multipart_encode") => {
            let (Value::Str(boundary), Value::Map(fields_m), Value::Map(files_m)) =
                (&args[0], &args[1], &args[2])
            else {
                return Some(Err(RuntimeError::new(
                    "http",
                    "argumen http.multipart_encode harus (str, map[str, str], map[str, Bytes])",
                )
                .with_span(span)));
            };
            let mut fields = Vec::with_capacity(fields_m.len());
            for (k, v) in fields_m.iter() {
                let (MapKey::Str(ks), Value::Str(vs)) = (k, v) else {
                    return Some(Err(RuntimeError::new("http", "fields http.multipart_encode harus map[str, str]").with_span(span)));
                };
                fields.push((ks.clone(), vs.as_str().to_string()));
            }
            let mut files = Vec::with_capacity(files_m.len());
            for (k, v) in files_m.iter() {
                let (MapKey::Str(ks), Value::Bytes(vb)) = (k, v) else {
                    return Some(Err(RuntimeError::new("http", "files http.multipart_encode harus map[str, Bytes]").with_span(span)));
                };
                files.push((ks.clone(), vb.as_ref().clone()));
            }
            let encoded = crate::runtime::multipart_encode(boundary.as_str(), &fields, &files);
            Some(Ok(Value::Bytes(Rc::new(encoded))))
        }
        ("http", "multipart_parse") => {
            let (Value::Str(boundary), Value::Bytes(body)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new(
                    "http",
                    "argumen http.multipart_parse harus (str, Bytes)",
                )
                .with_span(span)));
            };
            Some(
                crate::runtime::multipart_parse(boundary.as_str(), body.as_slice())
                    .map(|parts| {
                        let mut m = BTreeMap::new();
                        for (k, v) in parts {
                            m.insert(MapKey::Str(k), Value::Bytes(Rc::new(v)));
                        }
                        Value::Map(Rc::new(m))
                    })
                    .map_err(|e| RuntimeError::new("http", e).with_span(span)),
            )
        }
        ("http", "parse_cookies") => {
            let Value::Str(raw) = &args[0] else {
                return Some(Err(RuntimeError::new("http", "argumen http.parse_cookies harus str").with_span(span)));
            };
            let parsed = crate::runtime::parse_cookies(raw.as_str());
            let mut m = BTreeMap::new();
            for (k, v) in parsed {
                m.insert(MapKey::Str(k), Value::Str(Rc::new(v)));
            }
            Some(Ok(Value::Map(Rc::new(m))))
        }
        ("http", "cookie_header") => {
            let Value::Map(m) = &args[0] else {
                return Some(Err(RuntimeError::new("http", "argumen http.cookie_header harus map[str, str]").with_span(span)));
            };
            let mut cookies = BTreeMap::new();
            for (k, v) in m.iter() {
                let (MapKey::Str(ks), Value::Str(vs)) = (k, v) else {
                    return Some(Err(RuntimeError::new("http", "entri http.cookie_header harus (str, str)").with_span(span)));
                };
                cookies.insert(ks.clone(), vs.as_ref().clone());
            }
            Some(Ok(Value::Str(Rc::new(crate::runtime::format_cookie_header(&cookies)))))
        }
        ("env", "get") => {
            let Value::Str(key) = &args[0] else {
                return Some(Err(
                    RuntimeError::new("runtime", "nama env var harus str").with_span(span),
                ));
            };
            Some(
                std::env::var(key.as_str())
                    .map(|v| Value::Str(Rc::new(v)))
                    .map_err(|_| {
                        RuntimeError::new(
                            "runtime",
                            format!("environment variable '{}' tidak ditemukan", key),
                        )
                        .with_span(span)
                    }),
            )
        }
        ("env", "get_or") => {
            let (Value::Str(key), Value::Str(default)) = (&args[0], &args[1]) else {
                return Some(Err(
                    RuntimeError::new("runtime", "argumen env.get_or harus str").with_span(span),
                ));
            };
            let val = std::env::var(key.as_str()).unwrap_or_else(|_| default.as_str().to_string());
            Some(Ok(Value::Str(Rc::new(val))))
        }
        ("gguf", "meta") => {
            let (Value::Str(path), Value::Str(key)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new(
                    "runtime",
                    "argumen gguf.meta harus (str, str)",
                )
                .with_span(span)));
            };
            Some(
                crate::gguf::GgufFile::open(path.as_str())
                    .and_then(|file| file.meta_string(key.as_str()))
                    .map(|val| Value::Str(Rc::new(val)))
                    .map_err(|e| e.with_span(span)),
            )
        }
        ("gguf", "tensors") => {
            let Value::Str(path) = &args[0] else {
                return Some(Err(
                    RuntimeError::new("runtime", "path gguf.tensors harus str").with_span(span),
                ));
            };
            Some(
                crate::gguf::GgufFile::open(path.as_str())
                    .map(|file| {
                        let names = file
                            .tensor_names()
                            .into_iter()
                            .map(|n| Value::Str(Rc::new(n)))
                            .collect();
                        Value::List(Rc::new(names))
                    })
                    .map_err(|e| e.with_span(span)),
            )
        }
        ("gguf", "load") => {
            let (Value::Str(path), Value::Str(name)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new(
                    "runtime",
                    "argumen gguf.load harus (str, str)",
                )
                .with_span(span)));
            };
            Some(
                crate::gguf::GgufFile::open(path.as_str())
                    .and_then(|file| file.load_tensor(name.as_str()))
                    .map(|tensor| Value::Tensor(Rc::new(tensor)))
                    .map_err(|e| e.with_span(span)),
            )
        }
        ("gguf", "set_meta") => {
            let (Value::Str(path), Value::Str(key), Value::Str(value)) =
                (&args[0], &args[1], &args[2])
            else {
                return Some(Err(RuntimeError::new(
                    "runtime",
                    "argumen gguf.set_meta harus (str, str, str)",
                )
                .with_span(span)));
            };
            Some(
                crate::gguf::set_meta_upsert(
                    std::path::Path::new(path.as_str()),
                    key.as_str(),
                    value.as_str(),
                )
                .map(|()| Value::Void)
                .map_err(|e| e.with_span(span)),
            )
        }
        ("gguf", "save") => {
            let (Value::Str(path), Value::Str(name), Value::Tensor(t)) =
                (&args[0], &args[1], &args[2])
            else {
                return Some(Err(RuntimeError::new(
                    "runtime",
                    "argumen gguf.save harus (str, str, tensor, [quant])",
                )
                .with_span(span)));
            };
            let quant = if let Some(qval) = args.get(3) {
                let Value::Str(qs) = qval else {
                    return Some(Err(
                        RuntimeError::new("runtime", "quant gguf.save harus str").with_span(span),
                    ));
                };
                match crate::gguf::GgmlType::from_str_name(qs.as_str()) {
                    Ok(q) => q,
                    Err(e) => return Some(Err(e.with_span(span))),
                }
            } else {
                crate::gguf::GgmlType::F32
            };
            Some(
                crate::gguf::save_tensor_upsert(
                    std::path::Path::new(path.as_str()),
                    name.as_str(),
                    t.as_ref(),
                    quant,
                )
                .map(|()| Value::Void)
                .map_err(|e| e.with_span(span)),
            )
        }
        ("fs", "read") => {
            let Value::Str(path) = &args[0] else {
                return Some(Err(
                    RuntimeError::new("runtime", "path fs.read harus str").with_span(span),
                ));
            };
            Some(
                std::fs::read_to_string(path.as_str())
                    .map(|s| Value::Str(Rc::new(s)))
                    .map_err(|e| {
                        RuntimeError::new(
                            "runtime",
                            format!("gagal membaca file '{}': {}", path, e),
                        )
                        .with_span(span)
                    }),
            )
        }
        ("fs", "write") => {
            let (Value::Str(path), Value::Str(content)) = (&args[0], &args[1]) else {
                return Some(Err(
                    RuntimeError::new("runtime", "argumen fs.write harus (str, str)")
                        .with_span(span),
                ));
            };
            let p = std::path::Path::new(path.as_str());
            if let Some(parent) = p.parent() {
                if !parent.as_os_str().is_empty() {
                    if let Err(e) = std::fs::create_dir_all(parent) {
                        return Some(Err(RuntimeError::new(
                            "runtime",
                            format!("gagal membuat direktori '{}': {}", parent.display(), e),
                        )
                        .with_span(span)));
                    }
                }
            }
            Some(
                std::fs::write(p, content.as_str())
                    .map(|()| Value::Void)
                    .map_err(|e| {
                        RuntimeError::new(
                            "runtime",
                            format!("gagal menulis file '{}': {}", path, e),
                        )
                        .with_span(span)
                    }),
            )
        }
        ("fs", "read_bytes") => {
            let Value::Str(path) = &args[0] else {
                return Some(Err(
                    RuntimeError::new("runtime", "path fs.read_bytes harus str").with_span(span),
                ));
            };
            Some(
                std::fs::read(path.as_str())
                    .map(|b| Value::Bytes(Rc::new(b)))
                    .map_err(|e| {
                        RuntimeError::new(
                            "runtime",
                            format!("gagal membaca file biner '{}': {}", path, e),
                        )
                        .with_span(span)
                    }),
            )
        }
        ("fs", "write_bytes") => {
            let (Value::Str(path), Value::Bytes(data)) = (&args[0], &args[1]) else {
                return Some(Err(
                    RuntimeError::new("runtime", "argumen fs.write_bytes harus (str, Bytes)")
                        .with_span(span),
                ));
            };
            let p = std::path::Path::new(path.as_str());
            if let Some(parent) = p.parent() {
                if !parent.as_os_str().is_empty() {
                    if let Err(e) = std::fs::create_dir_all(parent) {
                        return Some(Err(RuntimeError::new(
                            "runtime",
                            format!("gagal membuat direktori '{}': {}", parent.display(), e),
                        )
                        .with_span(span)));
                    }
                }
            }
            Some(
                std::fs::write(p, data.as_slice())
                    .map(|()| Value::Void)
                    .map_err(|e| {
                        RuntimeError::new(
                            "runtime",
                            format!("gagal menulis file biner '{}': {}", path, e),
                        )
                        .with_span(span)
                    }),
            )
        }
        ("bytes", "alloc") => {
            let Value::Int(n) = args[0] else {
                return Some(Err(
                    RuntimeError::new("runtime", "ukuran bytes.alloc harus i64").with_span(span),
                ));
            };
            if n < 0 {
                return Some(Err(RuntimeError::new(
                    "runtime",
                    format!("ukuran bytes.alloc tidak boleh negatif: {}", n),
                )
                .with_span(span)));
            }
            Some(Ok(Value::Bytes(Rc::new(vec![0u8; n as usize]))))
        }
        ("bytes", "from_str") => {
            let Value::Str(s) = &args[0] else {
                return Some(Err(
                    RuntimeError::new("runtime", "argumen bytes.from_str harus str").with_span(span),
                ));
            };
            Some(Ok(Value::Bytes(Rc::new(s.as_bytes().to_vec()))))
        }
        ("bytes", "from_list") => {
            let Value::List(items) = &args[0] else {
                return Some(Err(
                    RuntimeError::new("runtime", "argumen bytes.from_list harus list[i64]").with_span(span),
                ));
            };
            let mut out = Vec::with_capacity(items.len());
            for it in items.iter() {
                let Value::Int(v) = *it else {
                    return Some(Err(
                        RuntimeError::new("runtime", "elemen bytes.from_list harus i64").with_span(span),
                    ));
                };
                if !(0..=255).contains(&v) {
                    return Some(Err(RuntimeError::new(
                        "runtime",
                        format!("elemen byte {} di luar rentang 0..=255", v),
                    )
                    .with_span(span)));
                }
                out.push(v as u8);
            }
            Some(Ok(Value::Bytes(Rc::new(out))))
        }
        ("bytes", "from_hex") => {
            let Value::Str(s) = &args[0] else {
                return Some(Err(
                    RuntimeError::new("runtime", "argumen bytes.from_hex harus str").with_span(span),
                ));
            };
            Some(bytes_decode_hex(s.as_str(), span).map(|v| Value::Bytes(Rc::new(v))))
        }
        ("bytes", "from_base64") => {
            let Value::Str(s) = &args[0] else {
                return Some(Err(
                    RuntimeError::new("runtime", "argumen bytes.from_base64 harus str").with_span(span),
                ));
            };
            Some(bytes_decode_base64(s.as_str(), false, span).map(|v| Value::Bytes(Rc::new(v))))
        }
        ("bytes", "from_base64url") => {
            let Value::Str(s) = &args[0] else {
                return Some(Err(
                    RuntimeError::new("runtime", "argumen bytes.from_base64url harus str").with_span(span),
                ));
            };
            Some(bytes_decode_base64(s.as_str(), true, span).map(|v| Value::Bytes(Rc::new(v))))
        }
        ("bytes", "read_u8") => {
            let (Value::Bytes(b), Value::Int(off)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new("runtime", "argumen bytes.read_u8 harus (Bytes, i64)").with_span(span)));
            };
            if *off < 0 || (*off as usize) >= b.len() {
                return Some(Err(RuntimeError::new("runtime", format!("bytes.read_u8 offset {} di luar batas {}", off, b.len())).with_span(span)));
            }
            Some(Ok(Value::Int(b[*off as usize] as i64)))
        }
        ("bytes", "read_u16_le" | "read_u16_be" | "read_u32_le" | "read_u32_be" | "read_u64_le" | "read_u64_be") => {
            let (Value::Bytes(b), Value::Int(off)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new("runtime", format!("argumen bytes.{} harus (Bytes, i64)", method)).with_span(span)));
            };
            let width = if method.contains("16") { 2 } else if method.contains("32") { 4 } else { 8 };
            if *off < 0 || (*off as usize).saturating_add(width) > b.len() {
                return Some(Err(RuntimeError::new("runtime", format!("bytes.{} offset {} di luar batas {}", method, off, b.len())).with_span(span)));
            }
            let s = &b[*off as usize..*off as usize + width];
            let val = match method {
                "read_u16_le" => u16::from_le_bytes([s[0], s[1]]) as i64,
                "read_u16_be" => u16::from_be_bytes([s[0], s[1]]) as i64,
                "read_u32_le" => u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as i64,
                "read_u32_be" => u32::from_be_bytes([s[0], s[1], s[2], s[3]]) as i64,
                "read_u64_le" => u64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]) as i64,
                "read_u64_be" => u64::from_be_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]) as i64,
                _ => unreachable!(),
            };
            Some(Ok(Value::Int(val)))
        }
        ("bytes", "write_u16_le" | "write_u16_be" | "write_u32_le" | "write_u32_be" | "write_u64_le" | "write_u64_be") => {
            let Value::Int(v) = &args[0] else {
                return Some(Err(RuntimeError::new("runtime", format!("argumen bytes.{} harus i64", method)).with_span(span)));
            };
            let buf = match method {
                "write_u16_le" => (*v as u16).to_le_bytes().to_vec(),
                "write_u16_be" => (*v as u16).to_be_bytes().to_vec(),
                "write_u32_le" => (*v as u32).to_le_bytes().to_vec(),
                "write_u32_be" => (*v as u32).to_be_bytes().to_vec(),
                "write_u64_le" => (*v as u64).to_le_bytes().to_vec(),
                "write_u64_be" => (*v as u64).to_be_bytes().to_vec(),
                _ => unreachable!(),
            };
            Some(Ok(Value::Bytes(Rc::new(buf))))
        }
        ("bytes", "write_varint" | "write_varlong") => {
            let Value::Int(v) = &args[0] else {
                return Some(Err(RuntimeError::new("runtime", format!("argumen bytes.{} harus i64", method)).with_span(span)));
            };
            let max_bytes = if method == "write_varint" { 5 } else { 10 };
            let mut out = Vec::new();
            let zz = ((*v) << 1) ^ ((*v) >> 63);
            let mut u = zz as u64;
            loop {
                let mut byte = (u & 0x7f) as u8;
                u >>= 7;
                if u != 0 {
                    byte |= 0x80;
                }
                out.push(byte);
                if u == 0 {
                    break;
                }
            }
            debug_assert!(out.len() <= max_bytes);
            Some(Ok(Value::Bytes(Rc::new(out))))
        }
        ("bytes", "read_varint" | "read_varlong") => {
            let (Value::Bytes(b), Value::Int(off)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new("runtime", format!("argumen bytes.{} harus (Bytes, i64)", method)).with_span(span)));
            };
            let max_bytes: usize = if method == "read_varint" { 5 } else { 10 };
            if *off < 0 || (*off as usize) >= b.len() {
                return Some(Err(RuntimeError::new("runtime", format!("bytes.{} offset {} di luar batas {}", method, off, b.len())).with_span(span)));
            }
            let start = *off as usize;
            let mut result: u64 = 0;
            let mut shift = 0u32;
            let mut consumed = 0usize;
            loop {
                if start + consumed >= b.len() {
                    return Some(Err(RuntimeError::new("runtime", format!("bytes.{} terpotong pada offset {}", method, off)).with_span(span)));
                }
                if consumed >= max_bytes {
                    return Some(Err(RuntimeError::new("runtime", format!("bytes.{} melebihi {} byte pada offset {}", method, max_bytes, off)).with_span(span)));
                }
                let byte = b[start + consumed];
                consumed += 1;
                result |= ((byte & 0x7f) as u64) << shift;
                shift += 7;
                if byte & 0x80 == 0 {
                    break;
                }
                if consumed >= max_bytes {
                    return Some(Err(RuntimeError::new("runtime", format!("bytes.{} continuation melebihi {} byte pada offset {}", method, max_bytes, off)).with_span(span)));
                }
            }
            let val = ((result >> 1) as i64) ^ -((result & 1) as i64);
            Some(Ok(Value::Int(val)))
        }
        ("bytes", "patch") => {
            let (Value::Bytes(b), Value::Int(off), Value::Bytes(patch)) = (&args[0], &args[1], &args[2]) else {
                return Some(Err(RuntimeError::new("runtime", "argumen bytes.patch harus (Bytes, i64, Bytes)").with_span(span)));
            };
            if *off < 0 || (*off as usize).saturating_add(patch.len()) > b.len() {
                return Some(Err(RuntimeError::new("runtime", format!("bytes.patch offset {} + {} di luar batas {}", off, patch.len(), b.len())).with_span(span)));
            }
            let mut out = b.as_ref().clone();
            out[*off as usize..*off as usize + patch.len()].copy_from_slice(patch.as_slice());
            Some(Ok(Value::Bytes(Rc::new(out))))
        }
        ("path", "join") => {
            let (Value::Str(a), Value::Str(b)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new("runtime", "argumen path.join harus (str, str)").with_span(span)));
            };
            let joined = std::path::Path::new(a.as_str()).join(b.as_str());
            Some(Ok(Value::Str(Rc::new(joined.to_string_lossy().into_owned()))))
        }
        ("path", "dirname") => {
            let Value::Str(p) = &args[0] else {
                return Some(Err(RuntimeError::new("runtime", "argumen path.dirname harus str").with_span(span)));
            };
            let d = std::path::Path::new(p.as_str())
                .parent()
                .map(|x| x.to_string_lossy().into_owned())
                .unwrap_or_default();
            Some(Ok(Value::Str(Rc::new(d))))
        }
        ("path", "basename") => {
            let Value::Str(p) = &args[0] else {
                return Some(Err(RuntimeError::new("runtime", "argumen path.basename harus str").with_span(span)));
            };
            let b = std::path::Path::new(p.as_str())
                .file_name()
                .map(|x| x.to_string_lossy().into_owned())
                .unwrap_or_default();
            Some(Ok(Value::Str(Rc::new(b))))
        }
        ("path", "extension") => {
            let Value::Str(p) = &args[0] else {
                return Some(Err(RuntimeError::new("runtime", "argumen path.extension harus str").with_span(span)));
            };
            let ext = std::path::Path::new(p.as_str())
                .extension()
                .map(|x| x.to_string_lossy().into_owned())
                .unwrap_or_default();
            Some(Ok(Value::Str(Rc::new(ext))))
        }
        ("path", "normalize") => {
            let Value::Str(p) = &args[0] else {
                return Some(Err(RuntimeError::new("runtime", "argumen path.normalize harus str").with_span(span)));
            };
            let mut comps: Vec<String> = Vec::new();
            let mut is_root = false;
            for c in std::path::Path::new(p.as_str()).components() {
                match c {
                    std::path::Component::RootDir => is_root = true,
                    std::path::Component::CurDir => {}
                    std::path::Component::ParentDir => {
                        if let Some(last) = comps.last() {
                            if last != ".." {
                                comps.pop();
                                continue;
                            }
                        }
                        if !is_root {
                            comps.push("..".to_string());
                        }
                    }
                    std::path::Component::Normal(s) => comps.push(s.to_string_lossy().into_owned()),
                    std::path::Component::Prefix(pre) => comps.push(pre.as_os_str().to_string_lossy().into_owned()),
                }
            }
            let out = if is_root {
                format!("/{}", comps.join("/"))
            } else if comps.is_empty() {
                ".".to_string()
            } else {
                comps.join("/")
            };
            Some(Ok(Value::Str(Rc::new(out))))
        }
        ("path", "is_abs") => {
            let Value::Str(p) = &args[0] else {
                return Some(Err(RuntimeError::new("runtime", "argumen path.is_abs harus str").with_span(span)));
            };
            Some(Ok(Value::Bool(std::path::Path::new(p.as_str()).is_absolute())))
        }
        ("fs", "exists") => {
            let Value::Str(path) = &args[0] else {
                return Some(Err(
                    RuntimeError::new("runtime", "path fs.exists harus str").with_span(span),
                ));
            };
            Some(Ok(Value::Bool(std::path::Path::new(path.as_str()).exists())))
        }
        ("fs", "list_dir") => {
            let Value::Str(path) = &args[0] else {
                return Some(Err(
                    RuntimeError::new("runtime", "path fs.list_dir harus str").with_span(span),
                ));
            };
            let entries = match std::fs::read_dir(path.as_str()) {
                Ok(e) => e,
                Err(e) => {
                    return Some(Err(RuntimeError::new(
                        "runtime",
                        format!("gagal membaca direktori '{}': {}", path, e),
                    )
                    .with_span(span)))
                }
            };
            let mut names = Vec::new();
            for entry in entries {
                match entry {
                    Ok(ent) => names.push(ent.file_name().to_string_lossy().into_owned()),
                    Err(e) => {
                        return Some(Err(RuntimeError::new(
                            "runtime",
                            format!("gagal membaca entri direktori '{}': {}", path, e),
                        )
                        .with_span(span)))
                    }
                }
            }
            names.sort();
            Some(Ok(Value::List(Rc::new(
                names.into_iter().map(|s| Value::Str(Rc::new(s))).collect(),
            ))))
        }
        ("fs", "mkdir") => {
            let Value::Str(path) = &args[0] else {
                return Some(Err(
                    RuntimeError::new("runtime", "path fs.mkdir harus str").with_span(span),
                ));
            };
            Some(
                std::fs::create_dir_all(path.as_str())
                    .map(|()| Value::Void)
                    .map_err(|e| {
                        RuntimeError::new(
                            "runtime",
                            format!("gagal membuat direktori '{}': {}", path, e),
                        )
                        .with_span(span)
                    }),
            )
        }
        ("fs", "remove") => {
            let Value::Str(path) = &args[0] else {
                return Some(Err(
                    RuntimeError::new("runtime", "path fs.remove harus str").with_span(span),
                ));
            };
            let p = std::path::Path::new(path.as_str());
            let res = if p.is_dir() {
                std::fs::remove_dir_all(p)
            } else {
                std::fs::remove_file(p)
            };
            Some(res.map(|()| Value::Void).map_err(|e| {
                RuntimeError::new("runtime", format!("gagal menghapus '{}': {}", path, e))
                    .with_span(span)
            }))
        }
        ("fs", "is_dir") => {
            let Value::Str(path) = &args[0] else {
                return Some(Err(
                    RuntimeError::new("runtime", "path fs.is_dir harus str").with_span(span),
                ));
            };
            Some(Ok(Value::Bool(std::path::Path::new(path.as_str()).is_dir())))
        }
        ("fs", "file_size") => {
            let Value::Str(path) = &args[0] else {
                return Some(Err(
                    RuntimeError::new("runtime", "path fs.file_size harus str").with_span(span),
                ));
            };
            let meta = match std::fs::metadata(path.as_str()) {
                Ok(m) => m,
                Err(e) => {
                    return Some(Err(
                        RuntimeError::new("runtime", format!("gagal membaca ukuran '{}': {}", path, e))
                            .with_span(span),
                    ));
                }
            };
            if meta.is_dir() {
                return Some(Err(
                    RuntimeError::new("runtime", format!("'{}' adalah direktori", path)).with_span(span),
                ));
            }
            Some(Ok(Value::Int(meta.len() as i64)))
        }
        ("fs", "atomic_write") => {
            let (Value::Str(path), Value::Str(content)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new("runtime", "fs.atomic_write expects two strings").with_span(span)));
            };
            Some(atomic_write(path.as_str(), content.as_bytes())
                .map(|()| Value::Void)
                .map_err(|err| RuntimeError::new("runtime", format!("fs.atomic_write '{path}': {err}")).with_span(span)))
        }
        ("fs", "rename") => {
            let (Value::Str(src), Value::Str(dst)) = (&args[0], &args[1]) else {
                return Some(Err(
                    RuntimeError::new("runtime", "argumen fs.rename harus (str, str)")
                        .with_span(span),
                ));
            };
            Some(
                std::fs::rename(src.as_str(), dst.as_str())
                    .map(|()| Value::Void)
                    .map_err(|e| {
                        RuntimeError::new(
                            "runtime",
                            format!("gagal memindahkan '{}' ke '{}': {}", src, dst, e),
                        )
                        .with_span(span)
                    }),
            )
        }
        ("fs", "walk_parallel") => {
            let Value::Str(root) = &args[0] else {
                return Some(Err(
                    RuntimeError::new("runtime", "argumen root fs.walk_parallel harus str")
                        .with_span(span),
                ));
            };
            let threads = if args.len() == 2 {
                let Value::Int(t) = &args[1] else {
                    return Some(Err(
                        RuntimeError::new("runtime", "argumen threads fs.walk_parallel harus i64")
                            .with_span(span),
                    ));
                };
                (*t).clamp(1, 16) as usize
            } else {
                4usize
            };
            Some(
                crate::fs_ops::walk_parallel(root.as_str(), threads)
                    .map(|xs| Value::List(Rc::new(xs.into_iter().map(|s| Value::Str(Rc::new(s))).collect())))
                    .map_err(|e| RuntimeError::new("runtime", e).with_span(span)),
            )
        }
        ("fs", "mmap") => {
            let Value::Str(path) = &args[0] else {
                return Some(Err(RuntimeError::new("runtime", "argumen fs.mmap harus str").with_span(span)));
            };
            Some(
                crate::fs_ops::mmap_read(path.as_str())
                    .map(|b| Value::Bytes(Rc::new(b)))
                    .map_err(|e| RuntimeError::new("runtime", e).with_span(span)),
            )
        }
        ("sys", "hardware") => {
            let hw = crate::sys_ai::hardware_info();
            let btm: BTreeMap<MapKey, Value> = hw
                .into_iter()
                .map(|(k, v)| (MapKey::Str(k), Value::Str(Rc::new(v))))
                .collect();
            Some(Ok(Value::Map(Rc::new(btm))))
        }
        ("safetensors", "read_header") => {
            let Value::Str(path) = &args[0] else {
                return Some(Err(RuntimeError::new("safetensors", "argumen path harus str").with_span(span)));
            };
            Some(
                crate::sys_ai::safetensors_read_header(path.as_str())
                    .map(|s| Value::Str(Rc::new(s)))
                    .map_err(|e| RuntimeError::new("safetensors", e).with_span(span)),
            )
        }
        ("safetensors", "load_bytes") => {
            let (Value::Str(path), Value::Str(name)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new("safetensors", "argumen load_bytes harus (str, str)").with_span(span)));
            };
            Some(
                crate::sys_ai::safetensors_load_bytes(path.as_str(), name.as_str())
                    .map(|b| Value::Bytes(Rc::new(b)))
                    .map_err(|e| RuntimeError::new("safetensors", e).with_span(span)),
            )
        }
        ("safetensors", "save") => {
            let (Value::Str(path), Value::Map(dt_m), Value::Map(sh_m), Value::Map(t_m)) =
                (&args[0], &args[1], &args[2], &args[3])
            else {
                return Some(Err(RuntimeError::new("safetensors", "argumen save tidak valid").with_span(span)));
            };
            let mut dtypes = BTreeMap::new();
            for (k, v) in dt_m.iter() {
                if let (MapKey::Str(ks), Value::Str(vs)) = (k, v) {
                    dtypes.insert(ks.clone(), vs.as_str().to_string());
                }
            }
            let mut shapes = BTreeMap::new();
            for (k, v) in sh_m.iter() {
                if let (MapKey::Str(ks), Value::List(lst)) = (k, v) {
                    let mut dims = Vec::with_capacity(lst.len());
                    for d in lst.iter() {
                        if let Value::Int(iv) = d {
                            dims.push(*iv);
                        }
                    }
                    shapes.insert(ks.clone(), dims);
                }
            }
            let mut tensors = BTreeMap::new();
            for (k, v) in t_m.iter() {
                if let (MapKey::Str(ks), Value::Bytes(bs)) = (k, v) {
                    tensors.insert(ks.clone(), bs.as_ref().clone());
                }
            }
            Some(
                crate::sys_ai::safetensors_save(path.as_str(), &dtypes, &shapes, &tensors)
                    .map(|()| Value::Void)
                    .map_err(|e| RuntimeError::new("safetensors", e).with_span(span)),
            )
        }
        ("tok", "encode") => {
            let (Value::Str(text), Value::Map(v_m), Value::List(m_l)) = (&args[0], &args[1], &args[2]) else {
                return Some(Err(RuntimeError::new("tok", "argumen tok.encode tidak valid").with_span(span)));
            };
            let mut vocab = BTreeMap::new();
            for (k, v) in v_m.iter() {
                if let (MapKey::Str(ks), Value::Int(iv)) = (k, v) {
                    vocab.insert(ks.clone(), *iv);
                }
            }
            let mut merges = Vec::with_capacity(m_l.len());
            for item in m_l.iter() {
                if let Value::Str(ms) = item {
                    merges.push(ms.as_str().to_string());
                }
            }
            let ids = crate::sys_ai::tok_encode(text.as_str(), &vocab, &merges);
            Some(Ok(Value::List(Rc::new(ids.into_iter().map(Value::Int).collect()))))
        }
        ("tok", "decode") => {
            let (Value::List(id_l), Value::Map(v_m)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new("tok", "argumen tok.decode tidak valid").with_span(span)));
            };
            let mut ids = Vec::with_capacity(id_l.len());
            for item in id_l.iter() {
                if let Value::Int(iv) = item {
                    ids.push(*iv);
                }
            }
            let mut vocab = BTreeMap::new();
            for (k, v) in v_m.iter() {
                if let (MapKey::Str(ks), Value::Int(iv)) = (k, v) {
                    vocab.insert(ks.clone(), *iv);
                }
            }
            Some(Ok(Value::Str(Rc::new(crate::sys_ai::tok_decode(&ids, &vocab)))))
        }
        ("term", "is_tty") => Some(Ok(Value::Bool(crate::term::is_tty()))),
        ("term", "size") => {
            let (cols, rows) = crate::term::term_size();
            Some(Ok(Value::List(Rc::new(vec![
                Value::Int(cols),
                Value::Int(rows),
            ]))))
        }
        ("term", "enable_raw") => Some(Ok(Value::Bool(crate::term::enable_raw()))),
        ("term", "disable_raw") => {
            crate::term::disable_raw();
            Some(Ok(Value::Void))
        }
        ("term", "enter_alt_screen") => {
            crate::term::enter_alt_screen();
            Some(Ok(Value::Void))
        }
        ("term", "leave_alt_screen") => {
            crate::term::leave_alt_screen();
            Some(Ok(Value::Void))
        }
        ("term", "read_event") => {
            let Value::Int(timeout_ms) = &args[0] else {
                return Some(Err(
                    RuntimeError::new("term", "timeout_ms 'term.read_event' harus i64")
                        .with_span(span),
                ));
            };
            let ev_opt = crate::term::read_event(*timeout_ms).map(|m| {
                let btm: BTreeMap<MapKey, Value> = m
                    .into_iter()
                    .map(|(k, v)| (MapKey::Str(k), Value::Str(Rc::new(v))))
                    .collect();
                Box::new(Value::Map(Rc::new(btm)))
            });
            Some(Ok(Value::Option(ev_opt)))
        }
        ("pty", "spawn") => {
            let (Value::Str(cmd), Value::List(raw_args)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new("pty", "argumen pty.spawn harus (str, list[str], ...)").with_span(span)));
            };
            let mut argv = Vec::with_capacity(raw_args.len());
            for item in raw_args.iter() {
                let Value::Str(s) = item else {
                    return Some(Err(RuntimeError::new("pty", "elemen args pty.spawn harus str").with_span(span)));
                };
                argv.push(s.as_str().to_string());
            }
            let cols = if args.len() >= 3 {
                let Value::Int(c) = &args[2] else {
                    return Some(Err(RuntimeError::new("pty", "cols pty.spawn harus i64").with_span(span)));
                };
                *c
            } else {
                80
            };
            let rows = if args.len() == 4 {
                let Value::Int(r) = &args[3] else {
                    return Some(Err(RuntimeError::new("pty", "rows pty.spawn harus i64").with_span(span)));
                };
                *r
            } else {
                24
            };
            Some(
                crate::pty::pty_spawn(cmd.as_str(), &argv, cols, rows)
                    .map(Value::Int)
                    .map_err(|e| RuntimeError::new("pty", e).with_span(span)),
            )
        }
        ("pty", "read") => {
            let (Value::Int(id), Value::Int(max_bytes)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new("pty", "argumen pty.read harus (i64, i64, [i64])").with_span(span)));
            };
            let timeout_ms = if args.len() == 3 {
                let Value::Int(t) = &args[2] else {
                    return Some(Err(RuntimeError::new("pty", "timeout_ms pty.read harus i64").with_span(span)));
                };
                *t
            } else {
                0
            };
            Some(
                crate::pty::pty_read(*id, (*max_bytes).max(1) as usize, timeout_ms)
                    .map(|opt| Value::Option(opt.map(|b| Box::new(Value::Bytes(Rc::new(b))))))
                    .map_err(|e| RuntimeError::new("pty", e).with_span(span)),
            )
        }
        ("pty", "write") => {
            let (Value::Int(id), Value::Bytes(data)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new("pty", "argumen pty.write harus (i64, Bytes)").with_span(span)));
            };
            Some(
                crate::pty::pty_write(*id, data)
                    .map(Value::Int)
                    .map_err(|e| RuntimeError::new("pty", e).with_span(span)),
            )
        }
        ("pty", "write_str") => {
            let (Value::Int(id), Value::Str(text)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new("pty", "argumen pty.write_str harus (i64, str)").with_span(span)));
            };
            Some(
                crate::pty::pty_write(*id, text.as_bytes())
                    .map(Value::Int)
                    .map_err(|e| RuntimeError::new("pty", e).with_span(span)),
            )
        }
        ("pty", "resize") => {
            let (Value::Int(id), Value::Int(cols), Value::Int(rows)) = (&args[0], &args[1], &args[2]) else {
                return Some(Err(RuntimeError::new("pty", "argumen pty.resize harus (i64, i64, i64)").with_span(span)));
            };
            Some(
                crate::pty::pty_resize(*id, *cols, *rows)
                    .map(Value::Bool)
                    .map_err(|e| RuntimeError::new("pty", e).with_span(span)),
            )
        }
        ("pty", "pid") => {
            let Value::Int(id) = &args[0] else {
                return Some(Err(RuntimeError::new("pty", "argumen pty.pid harus i64").with_span(span)));
            };
            Some(
                crate::pty::pty_pid(*id)
                    .map(Value::Int)
                    .map_err(|e| RuntimeError::new("pty", e).with_span(span)),
            )
        }
        ("pty", "is_alive") => {
            let Value::Int(id) = &args[0] else {
                return Some(Err(RuntimeError::new("pty", "argumen pty.is_alive harus i64").with_span(span)));
            };
            Some(
                crate::pty::pty_is_alive(*id)
                    .map(Value::Bool)
                    .map_err(|e| RuntimeError::new("pty", e).with_span(span)),
            )
        }
        ("pty", "child_pids") => {
            let Value::Int(id) = &args[0] else {
                return Some(Err(RuntimeError::new("pty", "argumen pty.child_pids harus i64").with_span(span)));
            };
            Some(
                crate::pty::pty_child_pids(*id)
                    .map(|pids| Value::List(Rc::new(pids.into_iter().map(Value::Int).collect())))
                    .map_err(|e| RuntimeError::new("pty", e).with_span(span)),
            )
        }
        ("pty", "wait") => {
            let Value::Int(id) = &args[0] else {
                return Some(Err(RuntimeError::new("pty", "argumen pty.wait harus i64").with_span(span)));
            };
            let to = if args.len() == 2 {
                let Value::Int(ms) = &args[1] else {
                    return Some(Err(RuntimeError::new("pty", "timeout_ms pty.wait harus i64").with_span(span)));
                };
                Some(*ms)
            } else {
                None
            };
            Some(
                crate::pty::pty_wait(*id, to)
                    .map(Value::Int)
                    .map_err(|e| RuntimeError::new("pty", e).with_span(span)),
            )
        }
        ("pty", "kill") => {
            let Value::Int(id) = &args[0] else {
                return Some(Err(RuntimeError::new("pty", "argumen pty.kill harus i64").with_span(span)));
            };
            Some(
                crate::pty::pty_kill(*id)
                    .map(|()| Value::Void)
                    .map_err(|e| RuntimeError::new("pty", e).with_span(span)),
            )
        }
        ("pty", "close") => {
            let Value::Int(id) = &args[0] else {
                return Some(Err(RuntimeError::new("pty", "argumen pty.close harus i64").with_span(span)));
            };
            Some(
                crate::pty::pty_close(*id)
                    .map(|()| Value::Void)
                    .map_err(|e| RuntimeError::new("pty", e).with_span(span)),
            )
        }
        ("str", "split") => {
            let (Value::Str(text), Value::Str(sep)) = (&args[0], &args[1]) else {
                return Some(Err(
                    RuntimeError::new("runtime", "argumen str.split harus (str, str)")
                        .with_span(span),
                ));
            };
            let parts: Vec<Value> = if sep.is_empty() {
                text.chars()
                    .map(|c| Value::Str(Rc::new(c.to_string())))
                    .collect()
            } else {
                text.split(sep.as_str())
                    .map(|p| Value::Str(Rc::new(p.to_string())))
                    .collect()
            };
            Some(Ok(Value::List(Rc::new(parts))))
        }
        ("str", "contains") => {
            let (Value::Str(text), Value::Str(pat)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new(
                    "runtime",
                    "argumen str.contains harus (str, str)",
                )
                .with_span(span)));
            };
            Some(Ok(Value::Bool(text.contains(pat.as_str()))))
        }
        ("str", "starts_with") => {
            let (Value::Str(text), Value::Str(pat)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new(
                    "runtime",
                    "argumen str.starts_with harus (str, str)",
                )
                .with_span(span)));
            };
            Some(Ok(Value::Bool(text.starts_with(pat.as_str()))))
        }
        ("str", "ends_with") => {
            let (Value::Str(text), Value::Str(pat)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new(
                    "runtime",
                    "argumen str.ends_with harus (str, str)",
                )
                .with_span(span)));
            };
            Some(Ok(Value::Bool(text.ends_with(pat.as_str()))))
        }
        ("str", "lower") => {
            let Value::Str(text) = &args[0] else {
                return Some(Err(
                    RuntimeError::new("runtime", "argumen str.lower harus str").with_span(span),
                ));
            };
            Some(Ok(Value::Str(Rc::new(text.to_lowercase()))))
        }
        ("str", "upper") => {
            let Value::Str(text) = &args[0] else {
                return Some(Err(
                    RuntimeError::new("runtime", "argumen str.upper harus str").with_span(span),
                ));
            };
            Some(Ok(Value::Str(Rc::new(text.to_uppercase()))))
        }
        ("str", "trim") => {
            let Value::Str(text) = &args[0] else {
                return Some(Err(
                    RuntimeError::new("runtime", "argumen str.trim harus str").with_span(span),
                ));
            };
            Some(Ok(Value::Str(Rc::new(text.trim().to_string()))))
        }
        ("str", "to_utf16_bytes") => {
            let Value::Str(text) = &args[0] else {
                return Some(Err(RuntimeError::new("runtime", "argumen str.to_utf16_bytes harus str").with_span(span)));
            };
            let mut out = Vec::with_capacity((text.len() + 1) * 2);
            for u in text.encode_utf16() {
                out.extend_from_slice(&u.to_le_bytes());
            }
            out.extend_from_slice(&0u16.to_le_bytes());
            Some(Ok(Value::Bytes(Rc::new(out))))
        }
        ("str", "from_utf16_bytes") => {
            let Value::Bytes(b) = &args[0] else {
                return Some(Err(RuntimeError::new("runtime", "argumen str.from_utf16_bytes harus Bytes").with_span(span)));
            };
            let mut units = Vec::with_capacity(b.len() / 2);
            let mut i = 0;
            while i + 1 < b.len() {
                let u = u16::from_le_bytes([b[i], b[i + 1]]);
                if u == 0 {
                    break;
                }
                units.push(u);
                i += 2;
            }
            Some(Ok(Value::Str(Rc::new(String::from_utf16_lossy(&units)))))
        }
        ("str", "replace") => {
            let (Value::Str(text), Value::Str(from), Value::Str(to)) =
                (&args[0], &args[1], &args[2])
            else {
                return Some(Err(RuntimeError::new(
                    "runtime",
                    "argumen str.replace harus (str, str, str)",
                )
                .with_span(span)));
            };
            Some(Ok(Value::Str(Rc::new(text.replace(from.as_str(), to.as_str())))))
        }
        ("str", "slice") => {
            let (Value::Str(text), Value::Int(start), Value::Int(end)) =
                (&args[0], &args[1], &args[2])
            else {
                return Some(Err(RuntimeError::new(
                    "runtime",
                    "argumen str.slice harus (str, i64, i64)",
                )
                .with_span(span)));
            };
            if *start < 0 || *end < *start {
                return Some(Err(RuntimeError::new(
                    "runtime",
                    format!("rentang str.slice tidak valid: start={}, end={}", start, end),
                )
                .with_span(span)));
            }
            let chars: Vec<char> = text.chars().collect();
            let st = (*start as usize).min(chars.len());
            let en = (*end as usize).min(chars.len());
            let sliced: String = chars[st..en].iter().collect();
            Some(Ok(Value::Str(Rc::new(sliced))))
        }
        ("str", "join") => {
            let (items, Value::Str(sep)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new(
                    "runtime",
                    "argumen str.join harus (list[str], str)",
                )
                .with_span(span)));
            };
            Some(
                extract_str_list(items, "str.join", span)
                    .map(|parts| Value::Str(Rc::new(parts.join(sep.as_str())))),
            )
        }
        ("str", "byte_at") => {
            let (Value::Str(text), Value::Int(idx)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new(
                    "runtime",
                    "argumen str.byte_at harus (str, i64)",
                )
                .with_span(span)));
            };
            let bytes = text.as_bytes();
            if *idx < 0 || (*idx as usize) >= bytes.len() {
                return Some(Err(RuntimeError::new(
                    "runtime",
                    format!(
                        "indeks byte {} di luar batas untuk panjang byte {}",
                        idx,
                        bytes.len()
                    ),
                )
                .with_span(span)));
            }
            Some(Ok(Value::Int(bytes[*idx as usize] as i64)))
        }
        ("str", "from_byte") => {
            let Value::Int(b) = &args[0] else {
                return Some(Err(RuntimeError::new(
                    "runtime",
                    "argumen str.from_byte harus i64",
                )
                .with_span(span)));
            };
            if *b < 0 || *b > 127 {
                return Some(Err(RuntimeError::new(
                    "runtime",
                    format!(
                        "argumen str.from_byte {} harus byte UTF-8 tunggal 0..=127",
                        b
                    ),
                )
                .with_span(span)));
            }
            Some(Ok(Value::Str(Rc::new(String::from((*b as u8) as char)))))
        }
        ("os", "args") => {
            let items = shared
                .cli_args
                .iter()
                .map(|s| Value::Str(Rc::new(s.clone())))
                .collect();
            Some(Ok(Value::List(Rc::new(items))))
        }
        ("os", "exit") => {
            let Value::Int(code) = &args[0] else {
                return Some(Err(
                    RuntimeError::new("runtime", "argumen os.exit harus i64").with_span(span),
                ));
            };
            Some(Err(RuntimeError::exit(*code as i32)))
        }
        ("os", "pid") => Some(Ok(Value::Int(std::process::id() as i64))),
        ("os", "chmod") => {
            let Value::Str(path) = &args[0] else {
                return Some(Err(
                    RuntimeError::new("os", "argumen path 'os.chmod' harus str").with_span(span),
                ));
            };
            let Value::Int(mode) = &args[1] else {
                return Some(Err(
                    RuntimeError::new("os", "argumen mode 'os.chmod' harus i64").with_span(span),
                ));
            };
            if !(0..=0o7777).contains(mode) {
                return Some(Err(RuntimeError::new(
                    "os",
                    format!(
                        "mode 'os.chmod' harus dalam rentang 0..=0o7777, ditemukan {}",
                        mode
                    ),
                )
                .with_span(span)));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                Some(
                    std::fs::set_permissions(
                        path.as_str(),
                        std::fs::Permissions::from_mode(*mode as u32),
                    )
                    .map(|()| Value::Void)
                    .map_err(|e| {
                        RuntimeError::new(
                            "os",
                            format!("gagal mengubah permission '{}' ke 0o{:o}: {}", path, mode, e),
                        )
                        .with_span(span)
                    }),
                )
            }
            #[cfg(not(unix))]
            {
                let _ = (path, mode);
                Some(Err(RuntimeError::new(
                    "os",
                    "'os.chmod' hanya didukung di platform Unix/POSIX",
                )
                .with_span(span)))
            }
        }
        ("chan", "new") => {
            let cap = if args.is_empty() {
                None
            } else {
                let Value::Int(c) = args[0] else {
                    return Some(Err(
                        RuntimeError::new("chan", "kapasitas 'chan.new' harus i64")
                            .with_span(span),
                    ));
                };
                if c <= 0 {
                    return Some(Err(RuntimeError::new(
                        "chan",
                        format!("kapasitas 'chan.new' harus > 0, ditemukan {}", c),
                    )
                    .with_span(span)));
                }
                Some(c as usize)
            };
            Some(Ok(Value::Chan(crate::value::ChanInner::new(cap))))
        }
        ("sync", "mutex") => {
            let init_val = args.first().ok_or_else(|| {
                RuntimeError::new("sync", "'sync.mutex' membutuhkan 1 argumen")
                    .with_span(span)
            });
            match init_val {
                Ok(v) => Some(Ok(Value::Mutex(MutexInner::new(v.clone())))),
                Err(e) => Some(Err(e)),
            }
        }
        ("sync", "rwlock") => {
            let init_val = args.first().ok_or_else(|| {
                RuntimeError::new("sync", "'sync.rwlock' membutuhkan 1 argumen")
                    .with_span(span)
            });
            match init_val {
                Ok(v) => Some(Ok(Value::RwLock(RwLockInner::new(v.clone())))),
                Err(e) => Some(Err(e)),
            }
        }
        ("sync", "atomic_i64") => {
            let init_val = args.first().ok_or_else(|| {
                RuntimeError::new("sync", "'sync.atomic_i64' membutuhkan 1 argumen")
                    .with_span(span)
            });
            match init_val {
                Ok(Value::Int(n)) => Some(Ok(Value::AtomicI64(Rc::new(AtomicI64Inner {
                    value: std::sync::atomic::AtomicI64::new(*n),
                })))),
                Ok(_) => Some(Err(RuntimeError::new("sync", "argumen 'sync.atomic_i64' harus i64").with_span(span))),
                Err(e) => Some(Err(e)),
            }
        }
        ("sync", "atomic_bool") => {
            let init_val = args.first().ok_or_else(|| {
                RuntimeError::new("sync", "'sync.atomic_bool' membutuhkan 1 argumen")
                    .with_span(span)
            });
            match init_val {
                Ok(Value::Bool(b)) => Some(Ok(Value::AtomicBool(Rc::new(AtomicBoolInner {
                    value: std::sync::atomic::AtomicBool::new(*b),
                })))),
                Ok(_) => Some(Err(RuntimeError::new("sync", "argumen 'sync.atomic_bool' harus bool").with_span(span))),
                Err(e) => Some(Err(e)),
            }
        }
        ("sync", "atomic_f64") => {
            let init_val = args.first().ok_or_else(|| {
                RuntimeError::new("sync", "'sync.atomic_f64' membutuhkan 1 argumen")
                    .with_span(span)
            });
            match init_val {
                Ok(Value::F64(f)) => Some(Ok(Value::AtomicF64(Rc::new(AtomicF64Inner {
                    value: std::sync::atomic::AtomicU64::new(f.to_bits()),
                })))),
                Ok(_) => Some(Err(RuntimeError::new("sync", "argumen 'sync.atomic_f64' harus f64").with_span(span))),
                Err(e) => Some(Err(e)),
            }
        }
        ("proc", "run") => {
            let mut command = match build_proc_command(args, "proc.run", span) {
                Ok(c) => c,
                Err(e) => return Some(Err(e)),
            };
            let cmd = command.get_program().to_string_lossy().into_owned();
            Some(
                command
                    .output()
                    .map(|out| {
                        Value::ProcResult(Rc::new(ProcOutput {
                            status: out.status.code().unwrap_or(-1) as i64,
                            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
                            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
                        }))
                    })
                    .map_err(|e| {
                        RuntimeError::new("proc", format!("gagal menjalankan '{}': {}", cmd, e))
                            .with_span(span)
                    }),
            )
        }
        ("math", "pi") => Some(Ok(Value::Float(std::f32::consts::PI, None))),
        ("math", "e") => Some(Ok(Value::Float(std::f32::consts::E, None))),
        ("math", "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "sqrt" | "floor" | "ceil" | "round" | "abs" | "exp" | "ln") => {
            let Value::Float(x, xg) = &args[0] else {
                return Some(Err(RuntimeError::new("math", format!("argumen math.{} harus f32", method)).with_span(span)));
            };
            let v = match method {
                "sin" => x.sin(),
                "cos" => x.cos(),
                "tan" => x.tan(),
                "asin" => x.asin(),
                "acos" => x.acos(),
                "atan" => x.atan(),
                "sqrt" => x.sqrt(),
                "floor" => x.floor(),
                "ceil" => x.ceil(),
                "round" => x.round(),
                "abs" => x.abs(),
                "exp" => x.exp(),
                "ln" => x.ln(),
                _ => unreachable!(),
            };
            let out_g = if method == "sqrt" {
                let mut tape = shared.tape.borrow_mut();
                tape.active_node(*xg).map(|na| {
                    tape.record_scalar(crate::autograd::TapeOp::ScalarSqrt {
                        a: Some(na),
                        out_val: v,
                    })
                })
            } else {
                None
            };
            Some(Ok(Value::Float(v, out_g)))
        }
        ("math", "atan2" | "pow" | "min" | "max") => {
            let (Value::Float(a, _), Value::Float(b, _)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new("math", format!("argumen math.{} harus (f32, f32)", method)).with_span(span)));
            };
            let v = match method {
                "atan2" => a.atan2(*b),
                "pow" => a.powf(*b),
                "min" => a.min(*b),
                "max" => a.max(*b),
                _ => unreachable!(),
            };
            Some(Ok(Value::Float(v, None)))
        }
        ("math", "clamp") => {
            let (Value::Float(x, _), Value::Float(lo, _), Value::Float(hi, _)) = (&args[0], &args[1], &args[2]) else {
                return Some(Err(RuntimeError::new("math", "argumen math.clamp harus (f32, f32, f32)").with_span(span)));
            };
            let (min_v, max_v) = if lo <= hi { (*lo, *hi) } else { (*hi, *lo) };
            Some(Ok(Value::Float(x.clamp(min_v, max_v), None)))
        }
        ("time", "now_ms") => {
            let ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            Some(Ok(Value::Int(ms)))
        }
        ("time", "now_iso") => {
            let dur = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default();
            Some(Ok(Value::Str(Rc::new(format_unix_iso8601_utc(
                dur.as_secs(),
                dur.subsec_millis(),
            )))))
        }
        ("io", "eprint") => {
            eprintln!("{}", args[0]);
            Some(Ok(Value::Void))
        }
        ("io", "read_line") => {
            let mut line = String::new();
            let stdin = std::io::stdin();
            let mut lock = stdin.lock();
            if let Err(e) = std::io::BufRead::read_line(&mut lock, &mut line) {
                return Some(Err(RuntimeError::new(
                    "runtime",
                    format!("gagal membaca stdin io.read_line: {}", e),
                )
                .with_span(span)));
            }
            while line.ends_with('\n') || line.ends_with('\r') {
                line.pop();
            }
            Some(Ok(Value::Str(Rc::new(line))))
        }
        ("io", "read_exact") => {
            let Value::Int(n) = &args[0] else {
                return Some(Err(RuntimeError::new("io", "argumen io.read_exact harus i64").with_span(span)));
            };
            if *n < 0 {
                return Some(Err(RuntimeError::new("io", format!("io.read_exact: n harus >= 0, ditemukan {}", n)).with_span(span)));
            }
            let len = *n as usize;
            let mut buf = vec![0u8; len];
            let stdin = std::io::stdin();
            let mut lock = stdin.lock();
            match std::io::Read::read_exact(&mut lock, &mut buf) {
                Ok(()) => Some(Ok(Value::Option(Some(Box::new(Value::Bytes(Rc::new(buf))))))),
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                    Some(Ok(Value::Option(None)))
                }
                Err(e) => Some(Err(RuntimeError::new(
                    "io",
                    format!("gagal membaca stdin io.read_exact: {}", e),
                )
                .with_span(span))),
            }
        }
        ("io", "write_bytes") => {
            let Value::Bytes(b) = &args[0] else {
                return Some(Err(RuntimeError::new("io", "argumen io.write_bytes harus Bytes").with_span(span)));
            };
            let stdout = std::io::stdout();
            let mut lock = stdout.lock();
            if let Err(e) = std::io::Write::write_all(&mut lock, b.as_slice())
                .and_then(|()| std::io::Write::flush(&mut lock))
            {
                return Some(Err(RuntimeError::new(
                    "io",
                    format!("gagal menulis stdout io.write_bytes: {}", e),
                )
                .with_span(span)));
            }
            Some(Ok(Value::Int(b.len() as i64)))
        }
        ("db", "exec") => {
            let (Value::Str(path), Value::Str(sql)) = (&args[0], &args[1]) else {
                return Some(Err(
                    RuntimeError::new("db", "argumen db.exec harus (str, str)").with_span(span),
                ));
            };
            Some(
                shared
                    .db_pool
                    .borrow_mut()
                    .exec(path.as_str(), sql.as_str())
                    .map(Value::Int)
                    .map_err(|e| e.with_span(span)),
            )
        }
        ("db", "exec_params") => {
            let (Value::Str(path), Value::Str(sql), pval) = (&args[0], &args[1], &args[2]) else {
                return Some(Err(RuntimeError::new(
                    "db",
                    "argumen db.exec_params harus (str, str, list[str])",
                )
                .with_span(span)));
            };
            let params = match extract_str_list(pval, "db.exec_params", span) {
                Ok(p) => p,
                Err(e) => return Some(Err(e)),
            };
            Some(
                shared
                    .db_pool
                    .borrow_mut()
                    .exec_params(path.as_str(), sql.as_str(), &params)
                    .map(Value::Int)
                    .map_err(|e| e.with_span(span)),
            )
        }
        ("db", "try_exec") | ("db", "try_exec_params") => {
            let (Value::Str(path), Value::Str(sql)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new("db", "argumen db.try_exec harus (str, str[, list[str]])").with_span(span)));
            };
            let res = if method == "try_exec" {
                shared.db_pool.borrow_mut().exec(path.as_str(), sql.as_str())
            } else {
                let params = match extract_str_list(&args[2], "db.try_exec_params", span) {
                    Ok(p) => p,
                    Err(e) => return Some(Err(e)),
                };
                shared.db_pool.borrow_mut().exec_params(path.as_str(), sql.as_str(), &params)
            };
            Some(Ok(Value::Result(match res {
                Ok(n) => Ok(Box::new(Value::Int(n))),
                Err(e) => Err(Box::new(Value::Str(Rc::new(e.message)))),
            })))
        }
        ("db", "query") => {
            let (Value::Str(path), Value::Str(sql)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new(
                    "db",
                    "argumen db.query harus (str, str, Schema)",
                )
                .with_span(span)));
            };
            let Some(Type::Schema(schema_name)) = type_arg else {
                return Some(Err(
                    RuntimeError::new("db", "target schema db.query tidak ditemukan")
                        .with_span(span),
                ));
            };
            Some(
                shared
                    .db_pool
                    .borrow_mut()
                    .query_schema(path.as_str(), sql.as_str(), &[], schema_name, &shared.schemas)
                    .map_err(|e| e.with_span(span)),
            )
        }
        ("db", "query_params") => {
            let (Value::Str(path), Value::Str(sql), pval) = (&args[0], &args[1], &args[2]) else {
                return Some(Err(RuntimeError::new(
                    "db",
                    "argumen db.query_params harus (str, str, list[str], Schema)",
                )
                .with_span(span)));
            };
            let params = match extract_str_list(pval, "db.query_params", span) {
                Ok(p) => p,
                Err(e) => return Some(Err(e)),
            };
            let Some(Type::Schema(schema_name)) = type_arg else {
                return Some(Err(RuntimeError::new(
                    "db",
                    "target schema db.query_params tidak ditemukan",
                )
                .with_span(span)));
            };
            Some(
                shared
                    .db_pool
                    .borrow_mut()
                    .query_schema(
                        path.as_str(),
                        sql.as_str(),
                        &params,
                        schema_name,
                        &shared.schemas,
                    )
                    .map_err(|e| e.with_span(span)),
            )
        }
        ("db", "put_vec") => {
            let (Value::Str(path), Value::Str(table), Value::Str(key), Value::Tensor(vec)) =
                (&args[0], &args[1], &args[2], &args[3])
            else {
                return Some(Err(RuntimeError::new(
                    "db",
                    "argumen db.put_vec harus (str, str, str, tensor)",
                )
                .with_span(span)));
            };
            Some(
                shared
                    .db_pool
                    .borrow_mut()
                    .put_vec(path.as_str(), table.as_str(), key.as_str(), vec)
                    .map(|()| Value::Void)
                    .map_err(|e| e.with_span(span)),
            )
        }
        ("db", "get_vec") => {
            let (Value::Str(path), Value::Str(table), Value::Str(key)) =
                (&args[0], &args[1], &args[2])
            else {
                return Some(Err(RuntimeError::new(
                    "db",
                    "argumen db.get_vec harus (str, str, str)",
                )
                .with_span(span)));
            };
            Some(
                shared
                    .db_pool
                    .borrow_mut()
                    .get_vec(path.as_str(), table.as_str(), key.as_str())
                    .map(|t| Value::Tensor(Rc::new(t)))
                    .map_err(|e| e.with_span(span)),
            )
        }
        ("db", "load_vecs") => {
            let (Value::Str(path), Value::Str(table)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new(
                    "db",
                    "argumen db.load_vecs harus (str, str)",
                )
                .with_span(span)));
            };
            Some(
                shared
                    .db_pool
                    .borrow_mut()
                    .load_vecs(path.as_str(), table.as_str())
                    .map(|mat| Value::Tensor(Rc::new(mat)))
                    .map_err(|e| e.with_span(span)),
            )
        }
        ("db", "load_vecs_by_keys") => {
            let (Value::Str(path), Value::Str(table), Value::List(key_vals)) =
                (&args[0], &args[1], &args[2])
            else {
                return Some(Err(RuntimeError::new(
                    "db",
                    "argumen db.load_vecs_by_keys harus (str, str, list[str])",
                )
                .with_span(span)));
            };
            let mut keys = Vec::with_capacity(key_vals.len());
            for item in key_vals.iter() {
                let Value::Str(ks) = item else {
                    return Some(Err(RuntimeError::new(
                        "db",
                        "elemen keys 'db.load_vecs_by_keys' harus bertipe str",
                    )
                    .with_span(span)));
                };
                keys.push(ks.as_str().to_string());
            }
            Some(
                shared
                    .db_pool
                    .borrow_mut()
                    .load_vecs_by_keys(path.as_str(), table.as_str(), &keys)
                    .map(|mat| Value::Tensor(Rc::new(mat)))
                    .map_err(|e| e.with_span(span)),
            )
        }
        ("db", "vec_keys") => {
            let (Value::Str(path), Value::Str(table)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new(
                    "db",
                    "argumen db.vec_keys harus (str, str)",
                )
                .with_span(span)));
            };
            Some(
                shared
                    .db_pool
                    .borrow_mut()
                    .vec_keys(path.as_str(), table.as_str())
                    .map(|keys| {
                        Value::List(Rc::new(
                            keys.into_iter().map(|s| Value::Str(Rc::new(s))).collect(),
                        ))
                    })
                    .map_err(|e| e.with_span(span)),
            )
        }
        ("db", "delete_vec") => {
            let (Value::Str(path), Value::Str(table), Value::Str(key)) =
                (&args[0], &args[1], &args[2])
            else {
                return Some(Err(RuntimeError::new(
                    "db",
                    "argumen db.delete_vec harus (str, str, str)",
                )
                .with_span(span)));
            };
            Some(
                shared
                    .db_pool
                    .borrow_mut()
                    .delete_vec(path.as_str(), table.as_str(), key.as_str())
                    .map(Value::Bool)
                    .map_err(|e| e.with_span(span)),
            )
        }
        ("crypto", "sha256") => {
            let Value::Str(input) = &args[0] else {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.sha256 harus str",
                )
                .with_span(span)));
            };
            let hex = crate::manifest::sha256_hex(input.as_str().as_bytes());
            Some(Ok(Value::Str(Rc::new(hex))))
        }
        ("crypto", "keccak256") => {
            let Value::Bytes(data) = &args[0] else {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.keccak256 harus Bytes",
                )
                .with_span(span)));
            };
            let hex = crate::keccak::keccak256_hex(data.as_slice());
            Some(Ok(Value::Str(Rc::new(hex))))
        }
        ("crypto", "ct_eq") => {
            let (Value::Str(a), Value::Str(b)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.ct_eq harus (str, str)",
                )
                .with_span(span)));
            };
            Some(Ok(Value::Bool(ct_eq_bytes(
                a.as_str().as_bytes(),
                b.as_str().as_bytes(),
            ))))
        }
        ("crypto", "random_hex") => {
            let Value::Int(n_bytes) = &args[0] else {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.random_hex harus i64",
                )
                .with_span(span)));
            };
            if *n_bytes < 1 || *n_bytes > 1024 {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    format!(
                        "n_bytes crypto.random_hex harus antara 1 dan 1024, ditemukan {}",
                        n_bytes
                    ),
                )
                .with_span(span)));
            }
            let mut buf = vec![0u8; *n_bytes as usize];
            if let Err(e) = getrandom::getrandom(&mut buf) {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    format!("gagal mengambil entropy acak: {}", e),
                )
                .with_span(span)));
            }
            Some(Ok(Value::Str(Rc::new(encode_hex_lower(&buf)))))
        }
        ("crypto", "uuid4") => {
            let mut buf = [0u8; 16];
            if let Err(e) = getrandom::getrandom(&mut buf) {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    format!("gagal membuat UUID v4: {}", e),
                )
                .with_span(span)));
            }
            buf[6] = (buf[6] & 0x0f) | 0x40;
            buf[8] = (buf[8] & 0x3f) | 0x80;
            let uuid = format!(
                "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
                u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]),
                u16::from_be_bytes([buf[4], buf[5]]),
                u16::from_be_bytes([buf[6], buf[7]]),
                u16::from_be_bytes([buf[8], buf[9]]),
                u64::from_be_bytes([0, 0, buf[10], buf[11], buf[12], buf[13], buf[14], buf[15]])
            );
            Some(Ok(Value::Str(Rc::new(uuid))))
        }
        ("crypto", "sha1") => {
            let Value::Str(input) = &args[0] else {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.sha1 harus str",
                )
                .with_span(span)));
            };
            let digest = sha1_raw(input.as_str().as_bytes());
            Some(Ok(Value::Str(Rc::new(encode_hex_lower(&digest)))))
        }
        ("crypto", "hmac_sha256") => {
            let (Value::Str(key), Value::Str(msg)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.hmac_sha256 harus (str, str)",
                )
                .with_span(span)));
            };
            let mac = hmac_sha256_raw(key.as_str().as_bytes(), msg.as_str().as_bytes());
            Some(Ok(Value::Str(Rc::new(encode_hex_lower(&mac)))))
        }
        ("crypto", "jwt_sign") => {
            let (Value::Str(payload), Value::Str(secret)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.jwt_sign harus (str, str)",
                )
                .with_span(span)));
            };
            let hdr_b64 = b64url_encode_no_pad(br#"{"alg":"HS256","typ":"JWT"}"#);
            let pay_b64 = b64url_encode_no_pad(payload.as_str().as_bytes());
            let signing_input = format!("{}.{}", hdr_b64, pay_b64);
            let mac = hmac_sha256_raw(secret.as_str().as_bytes(), signing_input.as_bytes());
            let sig_b64 = b64url_encode_no_pad(&mac);
            Some(Ok(Value::Str(Rc::new(format!("{}.{}", signing_input, sig_b64)))))
        }
        ("crypto", "jwt_verify") => {
            let (Value::Str(token), Value::Str(secret)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.jwt_verify harus (str, str)",
                )
                .with_span(span)));
            };
            Some(Ok(verify_jwt_hs256(token.as_str(), secret.as_str())))
        }
        ("crypto", "aes_gcm_encrypt") => {
            let (Value::Bytes(key), Value::Bytes(nonce), Value::Bytes(pt), Value::Bytes(aad)) =
                (&args[0], &args[1], &args[2], &args[3])
            else {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.aes_gcm_encrypt harus (Bytes, Bytes, Bytes, Bytes)",
                )
                .with_span(span)));
            };
            Some(
                crate::aes_gcm::encrypt(key, nonce, pt, aad)
                    .map(|out| Value::Bytes(Rc::new(out)))
                    .map_err(|msg| RuntimeError::new("crypto", msg).with_span(span)),
            )
        }
        ("crypto", "aes_cbc_encrypt") => {
            let (Value::Bytes(key), Value::Bytes(iv), Value::Bytes(pt)) =
                (&args[0], &args[1], &args[2])
            else {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.aes_cbc_encrypt harus (Bytes, Bytes, Bytes)",
                )
                .with_span(span)));
            };
            Some(
                crate::aes_gcm::cbc_encrypt(key, iv, pt)
                    .map(|out| Value::Bytes(Rc::new(out)))
                    .map_err(|msg| RuntimeError::new("crypto", msg).with_span(span)),
            )
        }
        ("crypto", "aes_cbc_decrypt") => {
            let (Value::Bytes(key), Value::Bytes(iv), Value::Bytes(ct)) =
                (&args[0], &args[1], &args[2])
            else {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.aes_cbc_decrypt harus (Bytes, Bytes, Bytes)",
                )
                .with_span(span)));
            };
            let res = match crate::aes_gcm::cbc_decrypt(key, iv, ct) {
                Some(pt) => Value::Option(Some(Box::new(Value::Bytes(Rc::new(pt))))),
                None => Value::Option(None),
            };
            Some(Ok(res))
        }
        ("crypto", "aes_cfb8_encrypt") => {
            let (Value::Bytes(key), Value::Bytes(iv), Value::Bytes(pt)) =
                (&args[0], &args[1], &args[2])
            else {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.aes_cfb8_encrypt harus (Bytes, Bytes, Bytes)",
                )
                .with_span(span)));
            };
            Some(
                crate::aes_gcm::cfb8_encrypt(key, iv, pt)
                    .map(|out| Value::Bytes(Rc::new(out)))
                    .map_err(|msg| RuntimeError::new("crypto", msg).with_span(span)),
            )
        }
        ("crypto", "aes_cfb8_decrypt") => {
            let (Value::Bytes(key), Value::Bytes(iv), Value::Bytes(ct)) =
                (&args[0], &args[1], &args[2])
            else {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.aes_cfb8_decrypt harus (Bytes, Bytes, Bytes)",
                )
                .with_span(span)));
            };
            Some(
                crate::aes_gcm::cfb8_decrypt(key, iv, ct)
                    .map(|out| Value::Bytes(Rc::new(out)))
                    .map_err(|msg| RuntimeError::new("crypto", msg).with_span(span)),
            )
        }
        ("crypto", "aes_gcm_decrypt") => {
            let (Value::Bytes(key), Value::Bytes(nonce), Value::Bytes(ct), Value::Bytes(aad)) =
                (&args[0], &args[1], &args[2], &args[3])
            else {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.aes_gcm_decrypt harus (Bytes, Bytes, Bytes, Bytes)",
                )
                .with_span(span)));
            };
            let res = match crate::aes_gcm::decrypt(key, nonce, ct, aad) {
                Some(pt) => Value::Option(Some(Box::new(Value::Bytes(Rc::new(pt))))),
                None => Value::Option(None),
            };
            Some(Ok(res))
        }
        ("crypto", "hkdf_sha256") => {
            let (Value::Bytes(ikm), Value::Bytes(salt), Value::Bytes(info), Value::Int(out_len)) =
                (&args[0], &args[1], &args[2], &args[3])
            else {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.hkdf_sha256 harus (Bytes, Bytes, Bytes, i64)",
                )
                .with_span(span)));
            };
            if *out_len < 0 {
                return Some(Err(RuntimeError::new("crypto", "length crypto.hkdf_sha256 harus >= 0").with_span(span)));
            }
            Some(
                crate::kdf::hkdf_sha256(ikm, salt, info, *out_len as usize)
                    .map(|out| Value::Bytes(Rc::new(out)))
                    .map_err(|msg| RuntimeError::new("crypto", msg).with_span(span)),
            )
        }
        ("crypto", "sha256_bytes") => {
            let Value::Bytes(data) = &args[0] else {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.sha256_bytes harus (Bytes)",
                )
                .with_span(span)));
            };
            Some(Ok(Value::Bytes(Rc::new(
                crate::kdf::sha256_raw(data).to_vec(),
            ))))
        }
        ("crypto", "hmac_sha256_bytes") => {
            let (Value::Bytes(key), Value::Bytes(data)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.hmac_sha256_bytes harus (Bytes, Bytes)",
                )
                .with_span(span)));
            };
            Some(Ok(Value::Bytes(Rc::new(
                crate::kdf::hmac_sha256_raw(key, data).to_vec(),
            ))))
        }
        ("crypto", "blake2b") => {
            let (Value::Bytes(data), Value::Bytes(key), Value::Bytes(person), Value::Int(out_len)) =
                (&args[0], &args[1], &args[2], &args[3])
            else {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.blake2b harus (Bytes, Bytes, Bytes, i64)",
                )
                .with_span(span)));
            };
            Some(
                crate::kdf::blake2b_keyed(data, key, person, (*out_len).max(0) as usize)
                    .map(|out| Value::Bytes(Rc::new(out)))
                    .map_err(|msg| RuntimeError::new("crypto", msg).with_span(span)),
            )
        }
        ("crypto", "pbkdf2_sha256") => {
            let (Value::Bytes(pw), Value::Bytes(salt), Value::Int(iters), Value::Int(out_len)) =
                (&args[0], &args[1], &args[2], &args[3])
            else {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.pbkdf2_sha256 harus (Bytes, Bytes, i64, i64)",
                )
                .with_span(span)));
            };
            if *iters <= 0 || *iters > u32::MAX as i64 || *out_len < 0 {
                return Some(Err(RuntimeError::new("crypto", "parameter crypto.pbkdf2_sha256 tidak valid").with_span(span)));
            }
            Some(
                crate::kdf::pbkdf2_sha256(pw, salt, *iters as u32, *out_len as usize)
                    .map(|out| Value::Bytes(Rc::new(out)))
                    .map_err(|msg| RuntimeError::new("crypto", msg).with_span(span)),
            )
        }
        ("crypto", "scrypt") => {
            let (Value::Bytes(pw), Value::Bytes(salt), Value::Int(n), Value::Int(r), Value::Int(p), Value::Int(out_len)) =
                (&args[0], &args[1], &args[2], &args[3], &args[4], &args[5])
            else {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.scrypt harus (Bytes, Bytes, i64, i64, i64, i64)",
                )
                .with_span(span)));
            };
            if *n <= 0 || *r <= 0 || *p <= 0 || *out_len < 0 {
                return Some(Err(RuntimeError::new("crypto", "parameter crypto.scrypt tidak valid").with_span(span)));
            }
            Some(
                crate::kdf::scrypt(pw, salt, *n as usize, *r as usize, *p as usize, *out_len as usize)
                    .map(|out| Value::Bytes(Rc::new(out)))
                    .map_err(|msg| RuntimeError::new("crypto", msg).with_span(span)),
            )
        }
        ("crypto", "argon2id") => {
            let (Value::Bytes(pw), Value::Bytes(salt), Value::Int(mem_kib), Value::Int(iters), Value::Int(par), Value::Int(out_len)) =
                (&args[0], &args[1], &args[2], &args[3], &args[4], &args[5])
            else {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.argon2id harus (Bytes, Bytes, i64, i64, i64, i64)",
                )
                .with_span(span)));
            };
            if *mem_kib <= 0 || *iters <= 0 || *par <= 0 || *out_len < 0 {
                return Some(Err(RuntimeError::new("crypto", "parameter crypto.argon2id tidak valid").with_span(span)));
            }
            Some(
                crate::kdf::argon2id(pw, salt, *mem_kib as usize, *iters as usize, *par as usize, *out_len as usize)
                    .map(|out| Value::Bytes(Rc::new(out)))
                    .map_err(|msg| RuntimeError::new("crypto", msg).with_span(span)),
            )
        }
        ("crypto", "p256_keypair") => {
            match crate::p256::p256_keypair() {
                Ok((priv_hex, pub_hex)) => {
                    let mut m = std::collections::BTreeMap::new();
                    m.insert(
                        crate::value::MapKey::Str("private".to_string()),
                        Value::Str(Rc::new(priv_hex)),
                    );
                    m.insert(
                        crate::value::MapKey::Str("public".to_string()),
                        Value::Str(Rc::new(pub_hex)),
                    );
                    Some(Ok(Value::Map(Rc::new(m))))
                }
                Err(msg) => Some(Err(RuntimeError::new("crypto", msg).with_span(span))),
            }
        }
        ("crypto", "p256_sign") => {
            let (Value::Str(priv_hex), Value::Bytes(msg)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.p256_sign harus (str, Bytes)",
                )
                .with_span(span)));
            };
            Some(
                crate::p256::p256_sign(priv_hex.as_str(), msg)
                    .map(|sig| Value::Bytes(Rc::new(sig)))
                    .map_err(|e| RuntimeError::new("crypto", e).with_span(span)),
            )
        }
        ("crypto", "p256_verify") => {
            let (Value::Str(pub_hex), Value::Bytes(msg), Value::Bytes(sig)) = (&args[0], &args[1], &args[2]) else {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.p256_verify harus (str, Bytes, Bytes)",
                )
                .with_span(span)));
            };
            Some(
                crate::p256::p256_verify(pub_hex.as_str(), msg, sig)
                    .map(Value::Bool)
                    .map_err(|e| RuntimeError::new("crypto", e).with_span(span)),
            )
        }
        ("crypto", "p256_ecdh") => {
            let (Value::Str(priv_hex), Value::Str(peer_pub_hex)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.p256_ecdh harus (str, str)",
                )
                .with_span(span)));
            };
            Some(
                crate::p256::p256_ecdh(priv_hex.as_str(), peer_pub_hex.as_str())
                    .map(|sec| Value::Bytes(Rc::new(sec)))
                    .map_err(|e| RuntimeError::new("crypto", e).with_span(span)),
            )
        }
        ("crypto", "p256_pub_valid") => {
            let Value::Str(pub_hex) = &args[0] else {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.p256_pub_valid harus (str)",
                )
                .with_span(span)));
            };
            Some(Ok(Value::Bool(crate::p256::p256_pub_valid(pub_hex.as_str()))))
        }
        ("crypto", "x25519_keypair") => Some(match crate::x25519::x25519_keypair() {
            Ok((priv_hex, pub_hex)) => {
                let mut m = std::collections::BTreeMap::new();
                m.insert(MapKey::Str("private".to_string()), Value::Str(Rc::new(priv_hex)));
                m.insert(MapKey::Str("public".to_string()), Value::Str(Rc::new(pub_hex)));
                Ok(Value::Map(Rc::new(m)))
            }
            Err(e) => Err(RuntimeError::new("crypto", e).with_span(span)),
        }),
        ("crypto", "x25519_dh") => {
            let (Value::Str(priv_hex), Value::Str(peer_pub_hex)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.x25519_dh harus (str, str)",
                )
                .with_span(span)));
            };
            Some(
                crate::x25519::x25519_dh(priv_hex.as_str(), peer_pub_hex.as_str())
                    .map(|sec| Value::Bytes(Rc::new(sec)))
                    .map_err(|e| RuntimeError::new("crypto", e).with_span(span)),
            )
        }
        ("regex", "is_match" | "match") => {
            let (Value::Str(pat), Value::Str(text)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new(
                    "regex",
                    "argumen regex.is_match harus (str, str)",
                )
                .with_span(span)));
            };
            Some(
                crate::regex_engine::is_match(pat.as_str(), text.as_str())
                    .map(Value::Bool)
                    .map_err(|e| RuntimeError::new("regex", e).with_span(span)),
            )
        }
        ("regex", "find") => {
            let (Value::Str(pat), Value::Str(text)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new(
                    "regex",
                    "argumen regex.find harus (str, str)",
                )
                .with_span(span)));
            };
            Some(
                crate::regex_engine::find(pat.as_str(), text.as_str())
                    .map(|opt| Value::Option(opt.map(|s| Box::new(Value::Str(Rc::new(s))))))
                    .map_err(|e| RuntimeError::new("regex", e).with_span(span)),
            )
        }
        ("regex", "find_all") => {
            let (Value::Str(pat), Value::Str(text)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new(
                    "regex",
                    "argumen regex.find_all harus (str, str)",
                )
                .with_span(span)));
            };
            Some(
                crate::regex_engine::find_all(pat.as_str(), text.as_str())
                    .map(|xs| {
                        Value::List(Rc::new(
                            xs.into_iter().map(|s| Value::Str(Rc::new(s))).collect(),
                        ))
                    })
                    .map_err(|e| RuntimeError::new("regex", e).with_span(span)),
            )
        }
        ("regex", "replace") => {
            let (Value::Str(pat), Value::Str(text), Value::Str(repl)) =
                (&args[0], &args[1], &args[2])
            else {
                return Some(Err(RuntimeError::new(
                    "regex",
                    "argumen regex.replace harus (str, str, str)",
                )
                .with_span(span)));
            };
            Some(
                crate::regex_engine::replace(pat.as_str(), text.as_str(), repl.as_str())
                    .map(|s| Value::Str(Rc::new(s)))
                    .map_err(|e| RuntimeError::new("regex", e).with_span(span)),
            )
        }
        ("regex", "captures") => {
            let (Value::Str(pat), Value::Str(text)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new(
                    "regex",
                    "argumen regex.captures harus (str, str)",
                )
                .with_span(span)));
            };
            Some(
                crate::regex_engine::captures(pat.as_str(), text.as_str())
                    .map(|opt| {
                        Value::Option(opt.map(|xs| {
                            Box::new(Value::List(Rc::new(
                                xs.into_iter().map(|s| Value::Str(Rc::new(s))).collect(),
                            )))
                        }))
                    })
                    .map_err(|e| RuntimeError::new("regex", e).with_span(span)),
            )
        }
        ("url", "parse") => {
            let Value::Str(raw) = &args[0] else {
                return Some(Err(RuntimeError::new("url", "argumen url.parse harus str").with_span(span)));
            };
            Some(
                crate::net_recon::url_parse(raw.as_str())
                    .map(|parsed| {
                        let mut m = BTreeMap::new();
                        for (k, v) in parsed {
                            m.insert(MapKey::Str(k), Value::Str(Rc::new(v)));
                        }
                        Value::Map(Rc::new(m))
                    })
                    .map_err(|e| RuntimeError::new("url", e).with_span(span)),
            )
        }
        ("url", "encode") => {
            let Value::Str(raw) = &args[0] else {
                return Some(Err(RuntimeError::new("url", "argumen url.encode harus str").with_span(span)));
            };
            Some(Ok(Value::Str(Rc::new(crate::net_recon::url_encode(raw.as_str())))))
        }
        ("url", "decode") => {
            let Value::Str(raw) = &args[0] else {
                return Some(Err(RuntimeError::new("url", "argumen url.decode harus str").with_span(span)));
            };
            Some(
                crate::net_recon::url_decode(raw.as_str())
                    .map(|s| Value::Str(Rc::new(s)))
                    .map_err(|e| RuntimeError::new("url", e).with_span(span)),
            )
        }
        ("url", "build_query") => {
            let Value::Map(m) = &args[0] else {
                return Some(Err(RuntimeError::new(
                    "url",
                    "argumen url.build_query harus map[str, str]",
                )
                .with_span(span)));
            };
            let mut params = BTreeMap::new();
            for (k, v) in m.iter() {
                let (MapKey::Str(ks), Value::Str(vs)) = (k, v) else {
                    return Some(Err(RuntimeError::new(
                        "url",
                        "entri url.build_query harus (str, str)",
                    )
                    .with_span(span)));
                };
                params.insert(ks.clone(), vs.as_ref().clone());
            }
            Some(Ok(Value::Str(Rc::new(crate::net_recon::url_build_query(&params)))))
        }
        ("gzip", "compress") => {
            let Value::Bytes(data) = &args[0] else {
                return Some(Err(RuntimeError::new("gzip", "argumen gzip.compress harus Bytes").with_span(span)));
            };
            Some(Ok(Value::Bytes(Rc::new(crate::archive::gzip_compress(data)))))
        }
        ("gzip", "decompress") => {
            let Value::Bytes(data) = &args[0] else {
                return Some(Err(RuntimeError::new("gzip", "argumen gzip.decompress harus Bytes").with_span(span)));
            };
            Some(
                crate::archive::gzip_decompress(data)
                    .map(|v| Value::Bytes(Rc::new(v)))
                    .map_err(|e| RuntimeError::new("gzip", e).with_span(span)),
            )
        }
        ("zip", "create") => {
            let Value::Map(entries_map) = &args[0] else {
                return Some(Err(RuntimeError::new("zip", "argumen zip.create harus map[str, Bytes]").with_span(span)));
            };
            let mut entries = Vec::with_capacity(entries_map.len());
            for (k, v) in entries_map.iter() {
                let (MapKey::Str(name), Value::Bytes(data)) = (k, v) else {
                    return Some(Err(RuntimeError::new("zip", "entri zip.create harus (str, Bytes)").with_span(span)));
                };
                entries.push((name.clone(), data.as_ref().clone()));
            }
            Some(Ok(Value::Bytes(Rc::new(crate::archive::zip_create(&entries)))))
        }
        ("zip", "extract") => {
            let Value::Bytes(data) = &args[0] else {
                return Some(Err(RuntimeError::new("zip", "argumen zip.extract harus Bytes").with_span(span)));
            };
            Some(
                crate::archive::zip_extract(data)
                    .map(|items| {
                        let mut m = BTreeMap::new();
                        for (k, v) in items {
                            m.insert(MapKey::Str(k), Value::Bytes(Rc::new(v)));
                        }
                        Value::Map(Rc::new(m))
                    })
                    .map_err(|e| RuntimeError::new("zip", e).with_span(span)),
            )
        }
        ("zip", "list") => {
            let Value::Bytes(data) = &args[0] else {
                return Some(Err(RuntimeError::new("zip", "argumen zip.list harus Bytes").with_span(span)));
            };
            Some(
                crate::archive::zip_list(data)
                    .map(|names| {
                        Value::List(Rc::new(
                            names.into_iter().map(|s| Value::Str(Rc::new(s))).collect(),
                        ))
                    })
                    .map_err(|e| RuntimeError::new("zip", e).with_span(span)),
            )
        }
        ("ffi", "null") => Some(Ok(Value::Ptr(0))),
        ("ffi", "is_null") => match args.first() {
            Some(Value::Ptr(addr)) => Some(Ok(Value::Bool(*addr == 0))),
            _ => Some(Err(
                RuntimeError::new("ffi", "'ffi.is_null' membutuhkan argumen bertipe Ptr")
                    .with_span(span),
            )),
        },
        ("ffi", "to_int") => match args.first() {
            Some(Value::Ptr(addr)) => Some(Ok(Value::Int(*addr as i64))),
            _ => Some(Err(
                RuntimeError::new("ffi", "'ffi.to_int' membutuhkan argumen bertipe Ptr")
                    .with_span(span),
            )),
        },
        ("ffi", "from_int") => match args.first() {
            Some(Value::Int(n)) => Some(Ok(Value::Ptr(*n as usize))),
            _ => Some(Err(
                RuntimeError::new("ffi", "'ffi.from_int' membutuhkan argumen bertipe i64")
                    .with_span(span),
            )),
        },
        ("ffi", "dlopen") => {
            let Value::Str(path) = &args[0] else {
                return Some(Err(RuntimeError::new("ffi", "argumen ffi.dlopen harus str").with_span(span)));
            };
            #[cfg(unix)]
            {
                extern "C" {
                    fn dlopen(filename: *const std::ffi::c_char, flags: i32) -> *mut std::ffi::c_void;
                }
                const RTLD_LAZY: i32 = 1;
                let p_str = path.as_str();
                let ptr = if p_str.is_empty() {
                    unsafe { dlopen(std::ptr::null(), RTLD_LAZY) }
                } else {
                    let Ok(cpath) = std::ffi::CString::new(p_str) else {
                        return Some(Err(RuntimeError::new("ffi", "path ffi.dlopen mengandung NUL").with_span(span)));
                    };
                    unsafe { dlopen(cpath.as_ptr(), RTLD_LAZY) }
                };
                Some(Ok(Value::Ptr(ptr as usize)))
            }
            #[cfg(windows)]
            {
                extern "system" {
                    fn LoadLibraryA(lpLibFileName: *const std::ffi::c_char) -> *mut std::ffi::c_void;
                    fn GetModuleHandleA(lpModuleName: *const std::ffi::c_char) -> *mut std::ffi::c_void;
                }
                let p_str = path.as_str();
                let ptr = if p_str.is_empty() {
                    unsafe { GetModuleHandleA(std::ptr::null()) }
                } else {
                    let Ok(cpath) = std::ffi::CString::new(p_str) else {
                        return Some(Err(RuntimeError::new("ffi", "path ffi.dlopen mengandung NUL").with_span(span)));
                    };
                    unsafe { LoadLibraryA(cpath.as_ptr()) }
                };
                Some(Ok(Value::Ptr(ptr as usize)))
            }
            #[cfg(all(not(unix), not(windows)))]
            {
                let _ = path;
                Some(Ok(Value::Ptr(0)))
            }
        }
        ("ffi", "dlsym") => {
            let (Value::Ptr(handle), Value::Str(sym)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new("ffi", "argumen ffi.dlsym harus (Ptr, str)").with_span(span)));
            };
            #[cfg(unix)]
            {
                extern "C" {
                    fn dlsym(handle: *mut std::ffi::c_void, symbol: *const std::ffi::c_char) -> *mut std::ffi::c_void;
                }
                let Ok(csym) = std::ffi::CString::new(sym.as_str()) else {
                    return Some(Err(RuntimeError::new("ffi", "simbol ffi.dlsym mengandung NUL").with_span(span)));
                };
                let h = if *handle == 0 {
                    std::ptr::null_mut()
                } else {
                    *handle as *mut std::ffi::c_void
                };
                let ptr = unsafe { dlsym(h, csym.as_ptr()) };
                Some(Ok(Value::Ptr(ptr as usize)))
            }
            #[cfg(windows)]
            {
                extern "system" {
                    fn GetProcAddress(hModule: *mut std::ffi::c_void, lpProcName: *const std::ffi::c_char) -> *mut std::ffi::c_void;
                }
                let Ok(csym) = std::ffi::CString::new(sym.as_str()) else {
                    return Some(Err(RuntimeError::new("ffi", "simbol ffi.dlsym mengandung NUL").with_span(span)));
                };
                let ptr = if *handle == 0 {
                    std::ptr::null_mut()
                } else {
                    unsafe { GetProcAddress(*handle as *mut std::ffi::c_void, csym.as_ptr()) }
                };
                Some(Ok(Value::Ptr(ptr as usize)))
            }
            #[cfg(all(not(unix), not(windows)))]
            {
                let _ = (handle, sym);
                Some(Ok(Value::Ptr(0)))
            }
        }
        ("ffi", "dlclose") => {
            let Value::Ptr(handle) = &args[0] else {
                return Some(Err(RuntimeError::new("ffi", "argumen ffi.dlclose harus Ptr").with_span(span)));
            };
            #[cfg(unix)]
            if *handle != 0 {
                extern "C" {
                    fn dlclose(handle: *mut std::ffi::c_void) -> i32;
                }
                unsafe {
                    let _ = dlclose(*handle as *mut std::ffi::c_void);
                }
            }
            #[cfg(windows)]
            if *handle != 0 {
                extern "system" {
                    fn FreeLibrary(hLibModule: *mut std::ffi::c_void) -> i32;
                }
                unsafe {
                    let _ = FreeLibrary(*handle as *mut std::ffi::c_void);
                }
            }
            #[cfg(all(not(unix), not(windows)))]
            let _ = handle;
            Some(Ok(Value::Void))
        }
        ("ffi", "bytes_ptr") => {
            let Value::Bytes(b) = &args[0] else {
                return Some(Err(RuntimeError::new("ffi", "argumen ffi.bytes_ptr harus Bytes").with_span(span)));
            };
            let addr = if b.is_empty() { 0 } else { b.as_ptr() as usize };
            Some(Ok(Value::Ptr(addr)))
        }
        ("ffi", "bytes_from_ptr") => {
            let (Value::Ptr(ptr), Value::Int(len)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new("ffi", "argumen ffi.bytes_from_ptr harus (Ptr, i64)").with_span(span)));
            };
            if *ptr == 0 || *len <= 0 {
                Some(Ok(Value::Bytes(Rc::new(Vec::new()))))
            } else {
                let slice = unsafe { std::slice::from_raw_parts(*ptr as *const u8, *len as usize) };
                Some(Ok(Value::Bytes(Rc::new(slice.to_vec()))))
            }
        }
        ("ffi", "alloc") => {
            let Value::Int(sz) = &args[0] else {
                return Some(Err(RuntimeError::new("ffi", "argumen ffi.alloc harus i64").with_span(span)));
            };
            if *sz <= 0 {
                return Some(Ok(Value::Ptr(0)));
            }
            let total = (*sz as usize).saturating_add(8);
            let Ok(layout) = std::alloc::Layout::from_size_align(total, 8) else {
                return Some(Ok(Value::Ptr(0)));
            };
            let base = unsafe { std::alloc::alloc_zeroed(layout) };
            if base.is_null() {
                return Some(Ok(Value::Ptr(0)));
            }
            unsafe {
                std::ptr::write_unaligned(base as *mut usize, total);
                Some(Ok(Value::Ptr(base.add(8) as usize)))
            }
        }
        ("ffi", "free") => {
            let Value::Ptr(ptr) = &args[0] else {
                return Some(Err(RuntimeError::new("ffi", "argumen ffi.free harus Ptr").with_span(span)));
            };
            if *ptr != 0 {
                unsafe {
                    let base = (*ptr as *mut u8).sub(8);
                    let total = std::ptr::read_unaligned(base as *const usize);
                    if let Ok(layout) = std::alloc::Layout::from_size_align(total, 8) {
                        std::alloc::dealloc(base, layout);
                    }
                }
            }
            Some(Ok(Value::Void))
        }
        ("ffi", "read_i64") => {
            let (Value::Ptr(ptr), Value::Int(off)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new("ffi", "argumen ffi.read_i64 harus (Ptr, i64)").with_span(span)));
            };
            if *ptr == 0 || *off < 0 {
                return Some(Err(RuntimeError::new("ffi", "pointer null atau offset negatif pada ffi.read_i64").with_span(span)));
            }
            let v = unsafe { std::ptr::read_unaligned((*ptr + *off as usize) as *const i64) };
            Some(Ok(Value::Int(v)))
        }
        ("ffi", "write_i64") => {
            let (Value::Ptr(ptr), Value::Int(off), Value::Int(val)) = (&args[0], &args[1], &args[2]) else {
                return Some(Err(RuntimeError::new("ffi", "argumen ffi.write_i64 harus (Ptr, i64, i64)").with_span(span)));
            };
            if *ptr == 0 || *off < 0 {
                return Some(Err(RuntimeError::new("ffi", "pointer null atau offset negatif pada ffi.write_i64").with_span(span)));
            }
            unsafe {
                std::ptr::write_unaligned((*ptr + *off as usize) as *mut i64, *val);
            }
            Some(Ok(Value::Void))
        }
        ("ffi", "read_f32") => {
            let (Value::Ptr(ptr), Value::Int(off)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new("ffi", "argumen ffi.read_f32 harus (Ptr, i64)").with_span(span)));
            };
            if *ptr == 0 || *off < 0 {
                return Some(Err(RuntimeError::new("ffi", "pointer null atau offset negatif pada ffi.read_f32").with_span(span)));
            }
            let v = unsafe { std::ptr::read_unaligned((*ptr + *off as usize) as *const f32) };
            Some(Ok(Value::Float(v, None)))
        }
        ("ffi", "write_f32") => {
            let (Value::Ptr(ptr), Value::Int(off), Value::Float(val, _)) = (&args[0], &args[1], &args[2]) else {
                return Some(Err(RuntimeError::new("ffi", "argumen ffi.write_f32 harus (Ptr, i64, f32)").with_span(span)));
            };
            if *ptr == 0 || *off < 0 {
                return Some(Err(RuntimeError::new("ffi", "pointer null atau offset negatif pada ffi.write_f32").with_span(span)));
            }
            unsafe {
                std::ptr::write_unaligned((*ptr + *off as usize) as *mut f32, *val);
            }
            Some(Ok(Value::Void))
        }
        ("ffi", "read_u32") => {
            let (Value::Ptr(ptr), Value::Int(off)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new("ffi", "argumen ffi.read_u32 harus (Ptr, i64)").with_span(span)));
            };
            if *ptr == 0 || *off < 0 {
                return Some(Err(RuntimeError::new("ffi", "pointer null atau offset negatif pada ffi.read_u32").with_span(span)));
            }
            let v = unsafe { std::ptr::read_unaligned((*ptr + *off as usize) as *const u32) };
            Some(Ok(Value::Int(v as i64)))
        }
        ("ffi", "write_u32") => {
            let (Value::Ptr(ptr), Value::Int(off), Value::Int(val)) = (&args[0], &args[1], &args[2]) else {
                return Some(Err(RuntimeError::new("ffi", "argumen ffi.write_u32 harus (Ptr, i64, i64)").with_span(span)));
            };
            if *ptr == 0 || *off < 0 {
                return Some(Err(RuntimeError::new("ffi", "pointer null atau offset negatif pada ffi.write_u32").with_span(span)));
            }
            unsafe {
                std::ptr::write_unaligned((*ptr + *off as usize) as *mut u32, *val as u32);
            }
            Some(Ok(Value::Void))
        }
        ("ffi", "read_u8") => {
            let (Value::Ptr(ptr), Value::Int(off)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new("ffi", "argumen ffi.read_u8 harus (Ptr, i64)").with_span(span)));
            };
            if *ptr == 0 || *off < 0 {
                return Some(Err(RuntimeError::new("ffi", "pointer null atau offset negatif pada ffi.read_u8").with_span(span)));
            }
            let v = unsafe { std::ptr::read_unaligned((*ptr + *off as usize) as *const u8) };
            Some(Ok(Value::Int(v as i64)))
        }
        ("ffi", "write_u8") => {
            let (Value::Ptr(ptr), Value::Int(off), Value::Int(val)) = (&args[0], &args[1], &args[2]) else {
                return Some(Err(RuntimeError::new("ffi", "argumen ffi.write_u8 harus (Ptr, i64, i64)").with_span(span)));
            };
            if *ptr == 0 || *off < 0 {
                return Some(Err(RuntimeError::new("ffi", "pointer null atau offset negatif pada ffi.write_u8").with_span(span)));
            }
            unsafe {
                std::ptr::write_unaligned((*ptr + *off as usize) as *mut u8, *val as u8);
            }
            Some(Ok(Value::Void))
        }
        ("ffi", "read_ptr") => {
            let (Value::Ptr(ptr), Value::Int(off)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new("ffi", "argumen ffi.read_ptr harus (Ptr, i64)").with_span(span)));
            };
            if *ptr == 0 || *off < 0 {
                return Some(Err(RuntimeError::new("ffi", "pointer null atau offset negatif pada ffi.read_ptr").with_span(span)));
            }
            let v = unsafe { std::ptr::read_unaligned((*ptr + *off as usize) as *const usize) };
            Some(Ok(Value::Ptr(v)))
        }
        ("ffi", "write_ptr") => {
            let (Value::Ptr(ptr), Value::Int(off), Value::Ptr(val)) = (&args[0], &args[1], &args[2]) else {
                return Some(Err(RuntimeError::new("ffi", "argumen ffi.write_ptr harus (Ptr, i64, Ptr)").with_span(span)));
            };
            if *ptr == 0 || *off < 0 {
                return Some(Err(RuntimeError::new("ffi", "pointer null atau offset negatif pada ffi.write_ptr").with_span(span)));
            }
            unsafe {
                std::ptr::write_unaligned((*ptr + *off as usize) as *mut usize, *val);
            }
            Some(Ok(Value::Void))
        }
        ("ffi", "callback") => Some(Err(RuntimeError::new(
            "native_only",
            "'ffi.callback' hanya didukung oleh `mora build --native`",
        )
        .with_span(span))),
        ("autograd", "reset") => {
            shared.tape.borrow_mut().reset();
            Some(Ok(Value::Void))
        }
        ("autograd", "track") => {
            let Value::Tensor(t) = &args[0] else {
                return Some(Err(RuntimeError::new(
                    "autograd",
                    "autograd.track mengharapkan tensor",
                )
                .with_span(span)));
            };
            let tracked = shared.tape.borrow_mut().track_tensor(t);
            Some(Ok(Value::Tensor(Rc::new(tracked))))
        }
        ("autograd", "detach") => {
            let Value::Tensor(t) = &args[0] else {
                return Some(Err(RuntimeError::new(
                    "autograd",
                    "autograd.detach mengharapkan tensor",
                )
                .with_span(span)));
            };
            Some(Ok(Value::Tensor(Rc::new(t.detached()))))
        }
        ("autograd", "backward") => {
            let Value::Float(_, gopt) = &args[0] else {
                return Some(Err(RuntimeError::new(
                    "autograd",
                    "autograd.backward mengharapkan f32",
                )
                .with_span(span)));
            };
            let Some(gref) = *gopt else {
                return Some(Err(RuntimeError::new(
                    "autograd",
                    "nilai loss tidak terhubung ke graf autograd (gunakan autograd.track pada parameter)",
                )
                .with_span(span)));
            };
            Some(
                shared
                    .tape
                    .borrow_mut()
                    .backward_scalar(gref)
                    .map(|()| Value::Void)
                    .map_err(|e| e.with_span(span)),
            )
        }
        ("autograd", "grad") => {
            let Value::Tensor(t) = &args[0] else {
                return Some(Err(RuntimeError::new(
                    "autograd",
                    "autograd.grad mengharapkan tensor",
                )
                .with_span(span)));
            };
            Some(
                shared
                    .tape
                    .borrow()
                    .get_tensor_grad(t)
                    .map(|g| Value::Tensor(Rc::new(g)))
                    .map_err(|e| e.with_span(span)),
            )
        }
        ("py", "eval") => {
            let Value::Str(expr) = &args[0] else {
                return Some(Err(
                    RuntimeError::new("python", "ekspresi py.eval harus str").with_span(span),
                ));
            };
            let Some(target_ty) = type_arg else {
                return Some(Err(
                    RuntimeError::new("python", "target tipe py.eval tidak ditemukan")
                        .with_span(span),
                ));
            };
            let jval = {
                let mut slot = shared.py_bridge.borrow_mut();
                let bridge = match slot.as_mut() {
                    Some(b) => b,
                    None => match PythonBridge::spawn() {
                        Ok(b) => slot.insert(b),
                        Err(e) => return Some(Err(e.with_span(span))),
                    },
                };
                match bridge.eval_json(expr.as_str()) {
                    Ok(j) => j,
                    Err(e) => return Some(Err(e.with_span(span))),
                }
            };
            Some(
                json_value_to_mora_value(&jval, target_ty, &shared.schemas, runtime_dims, sig_dims)
                    .map_err(|e| e.with_span(span)),
            )
        }
        ("py", "call") => {
            let (Value::Str(module), Value::Str(func)) = (&args[0], &args[1]) else {
                return Some(Err(RuntimeError::new(
                    "python",
                    "module dan func py.call harus str",
                )
                .with_span(span)));
            };
            let Some(target_ty) = type_arg else {
                return Some(Err(
                    RuntimeError::new("python", "target tipe py.call tidak ditemukan")
                        .with_span(span),
                ));
            };
            let py_arg = if args.len() >= 3 {
                match mora_value_to_json_value(&args[2]) {
                    Ok(j) => Some(j),
                    Err(e) => return Some(Err(e.with_span(span))),
                }
            } else {
                None
            };
            let jval = {
                let mut slot = shared.py_bridge.borrow_mut();
                let bridge = match slot.as_mut() {
                    Some(b) => b,
                    None => match PythonBridge::spawn() {
                        Ok(b) => slot.insert(b),
                        Err(e) => return Some(Err(e.with_span(span))),
                    },
                };
                match bridge.call_json(module.as_str(), func.as_str(), py_arg.as_ref()) {
                    Ok(j) => j,
                    Err(e) => return Some(Err(e.with_span(span))),
                }
            };
            Some(
                json_value_to_mora_value(&jval, target_ty, &shared.schemas, runtime_dims, sig_dims)
                    .map_err(|e| e.with_span(span)),
            )
        }
        ("calibrate", method) => Some(call_calibrate_sync(method, args, span)),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn call_namespace_eval(
    shared: Rc<SharedState>,
    ns: &str,
    method: &str,
    args: Vec<Value>,
    type_arg: Option<Type>,
    runtime_dims: &mut HashMap<String, usize>,
    sig_dims: &HashMap<String, usize>,
    span: Span,
) -> Result<Value, RuntimeError> {
    if let Some(res) = call_namespace_sync(
        &shared,
        ns,
        method,
        &args,
        type_arg.as_ref(),
        runtime_dims,
        sig_dims,
        span,
    ) {
        return res;
    }
    match (ns, method) {
        ("llm", "ask") => {
            let Value::Str(prompt) = &args[0] else {
                return Err(RuntimeError::new("llm", "prompt harus string").with_span(span));
            };
            match type_arg {
                None => {
                    let txt = shared
                        .client
                        .llm_ask_text(prompt)
                        .await
                        .map_err(|e| e.with_span(span))?;
                    Ok(Value::Str(Rc::new(txt)))
                }
                Some(Type::Schema(sname)) => shared
                    .client
                    .llm_ask_schema(prompt, &sname, &shared.schemas)
                    .await
                    .map_err(|e| e.with_span(span)),
                _ => Err(RuntimeError::new("llm", "target schema llm.ask tidak valid")
                    .with_span(span)),
            }
        }
        ("llm", "embed") => {
            let Value::List(items) = &args[0] else {
                return Err(RuntimeError::new("llm", "argumen llm.embed harus list[str]")
                    .with_span(span));
            };
            let mut texts = Vec::with_capacity(items.len());
            for item in items.iter() {
                let Value::Str(s) = item else {
                    return Err(RuntimeError::new("llm", "elemen llm.embed harus str")
                        .with_span(span));
                };
                texts.push(s.as_str().to_string());
            }
            let tensor = shared
                .client
                .llm_embed(&texts)
                .await
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Tensor(Rc::new(tensor)))
        }
        ("llm", "embed_one") => {
            let Value::Str(text) = &args[0] else {
                return Err(RuntimeError::new("llm", "argumen llm.embed_one harus str")
                    .with_span(span));
            };
            let tensor = shared
                .client
                .llm_embed_one(text)
                .await
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Tensor(Rc::new(tensor)))
        }
        ("llm", "chat") => {
            let messages = parse_str_map_list(&args[0], "messages", span)?;
            let tools = if args.len() >= 2 {
                Some(parse_str_map_list(&args[1], "tools", span)?)
            } else {
                None
            };
            let options = if args.len() == 3 {
                Some(parse_str_map_arg(&args[2], "options", span)?)
            } else {
                None
            };
            let reply = shared
                .client
                .llm_chat(&messages, tools.as_deref(), options.as_ref(), &shared.schemas)
                .await
                .map_err(|e| e.with_span(span))?;
            let out = reply
                .into_iter()
                .map(|(k, v)| (MapKey::Str(k), Value::Str(Rc::new(v))))
                .collect();
            Ok(Value::Map(Rc::new(out)))
        }
        ("llm", "decide") => {
            let Value::Str(prompt) = &args[0] else {
                return Err(RuntimeError::new("llm", "prompt llm.decide harus str").with_span(span));
            };
            let Some(target_ty) = type_arg.as_ref() else {
                return Err(
                    RuntimeError::new("llm", "target tipe llm.decide tidak ditemukan").with_span(span),
                );
            };
            let options = if args.len() >= 2 {
                Some(parse_str_map_arg(&args[1], "options", span)?)
            } else {
                None
            };
            shared
                .client
                .llm_decide(
                    prompt,
                    target_ty,
                    options.as_ref(),
                    &shared.schemas,
                    &shared.enums,
                )
                .await
                .map_err(|e| e.with_span(span))
        }
        ("llm", "decide_many") => {
            let Value::Str(context) = &args[0] else {
                return Err(
                    RuntimeError::new("llm", "context llm.decide_many harus str").with_span(span),
                );
            };
            let Value::List(q_vals) = &args[1] else {
                return Err(
                    RuntimeError::new("llm", "questions llm.decide_many harus list[str]")
                        .with_span(span),
                );
            };
            let mut questions = Vec::with_capacity(q_vals.len());
            for q in q_vals.iter() {
                let Value::Str(s) = q else {
                    return Err(
                        RuntimeError::new("llm", "elemen questions llm.decide_many harus str")
                            .with_span(span),
                    );
                };
                questions.push(s.as_str().to_string());
            }
            let Some(target_ty) = type_arg.as_ref() else {
                return Err(RuntimeError::new(
                    "llm",
                    "target tipe llm.decide_many tidak ditemukan",
                )
                .with_span(span));
            };
            let options = if args.len() >= 3 {
                Some(parse_str_map_arg(&args[2], "options", span)?)
            } else {
                None
            };
            shared
                .client
                .llm_decide_many(
                    context,
                    &questions,
                    target_ty,
                    options.as_ref(),
                    &shared.schemas,
                    &shared.enums,
                )
                .await
                .map_err(|e| e.with_span(span))
        }
        ("http", "get") => {
            let Value::Str(url) = &args[0] else {
                return Err(RuntimeError::new("http", "URL http.get harus str").with_span(span));
            };
            let text = shared
                .client
                .http_get(url)
                .await
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Str(Rc::new(text)))
        }
        ("http", "post") => {
            let (Value::Str(url), Value::Str(body)) = (&args[0], &args[1]) else {
                return Err(
                    RuntimeError::new("http", "URL dan body http.post harus str").with_span(span),
                );
            };
            let text = shared
                .client
                .http_post(url, body)
                .await
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Str(Rc::new(text)))
        }
        ("http", "get_json") => {
            let Value::Str(url) = &args[0] else {
                return Err(
                    RuntimeError::new("http", "URL http.get_json harus str").with_span(span)
                );
            };
            let target_ty = type_arg.ok_or_else(|| {
                RuntimeError::new("json", "target tipe http.get_json tidak ditemukan")
                    .with_span(span)
            })?;
            let text = shared
                .client
                .http_get(url)
                .await
                .map_err(|e| e.with_span(span))?;
            let parsed: serde_json::Value = serde_json::from_str(&text).map_err(|e| {
                RuntimeError::new("json", format!("gagal parse JSON dari {}: {}", url, e))
                    .with_span(span)
            })?;
            json_value_to_mora_value(&parsed, &target_ty, &shared.schemas, runtime_dims, sig_dims)
                .map_err(|e| e.with_span(span))
        }
        ("http", "request") => {
            let (Value::Str(method), Value::Str(url)) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new(
                    "http",
                    "argumen http.request minimal (method: str, url: str)",
                )
                .with_span(span));
            };
            let headers = if args.len() >= 3 {
                parse_http_headers_arg(&args[2], "http.request", span)?
            } else {
                Vec::new()
            };
            let body = if args.len() >= 4 {
                let Value::Str(b) = &args[3] else {
                    return Err(RuntimeError::new(
                        "http",
                        "body 'http.request' harus bertipe str",
                    )
                    .with_span(span));
                };
                Some(b.as_str())
            } else {
                None
            };
            let timeout_ms = if args.len() == 5 {
                let Value::Int(ms) = &args[4] else {
                    return Err(RuntimeError::new(
                        "http",
                        "timeout_ms 'http.request' harus bertipe i64",
                    )
                    .with_span(span));
                };
                if *ms < 0 {
                    return Err(RuntimeError::new(
                        "http",
                        "timeout_ms 'http.request' harus >= 0",
                    )
                    .with_span(span));
                }
                Some(*ms as u64)
            } else {
                None
            };
            let resp = shared
                .client
                .http_request(method.as_str(), url.as_str(), &headers, body, timeout_ms)
                .await
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Response(Rc::new(resp)))
        }
        ("http", "download") => {
            let (Value::Str(url), Value::Str(dest)) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new("http", "argumen http.download minimal (url: str, dest_path: str)").with_span(span));
            };
            let mut headers = if args.len() >= 3 {
                parse_http_headers_arg(&args[2], "http.download", span)?
            } else {
                Vec::new()
            };
            let resume = if args.len() == 4 {
                let Value::Bool(r) = &args[3] else {
                    return Err(RuntimeError::new("http", "resume 'http.download' harus bool").with_span(span));
                };
                *r
            } else {
                false
            };
            let dest_path = std::path::Path::new(dest.as_str());
            if let Some(parent) = dest_path.parent() {
                if !parent.as_os_str().is_empty() {
                    let _ = std::fs::create_dir_all(parent);
                }
            }
            let existing = if resume && dest_path.exists() {
                std::fs::metadata(dest_path).map(|m| m.len()).unwrap_or(0)
            } else {
                0
            };
            if existing > 0 {
                headers.push(("Range".to_string(), format!("bytes={}-", existing)));
            }
            let (status, bytes) = shared
                .client
                .http_request_bytes("GET", url.as_str(), &headers, None)
                .await
                .map_err(|e| e.with_span(span))?;
            if status == 416 && existing > 0 {
                return Ok(Value::Int(existing as i64));
            }
            if status == 206 && existing > 0 {
                use std::io::Write;
                let mut f = std::fs::OpenOptions::new()
                    .append(true)
                    .open(dest_path)
                    .map_err(|e| RuntimeError::new("http", format!("gagal membuka '{}': {}", dest, e)).with_span(span))?;
                f.write_all(&bytes)
                    .map_err(|e| RuntimeError::new("http", format!("gagal menulis '{}': {}", dest, e)).with_span(span))?;
                return Ok(Value::Int((existing + bytes.len() as u64) as i64));
            }
            if !(200..300).contains(&status) {
                return Err(RuntimeError::new("http", format!("http.download {} status {}", url, status)).with_span(span));
            }
            std::fs::write(dest_path, &bytes)
                .map_err(|e| RuntimeError::new("http", format!("gagal menulis '{}': {}", dest, e)).with_span(span))?;
            Ok(Value::Int(bytes.len() as i64))
        }
        ("http", "get_bytes") => {
            let Value::Str(url) = &args[0] else {
                return Err(RuntimeError::new("http", "URL 'http.get_bytes' harus str").with_span(span));
            };
            let headers = if args.len() == 2 {
                parse_http_headers_arg(&args[1], "http.get_bytes", span)?
            } else {
                Vec::new()
            };
            let (status, bytes) = shared
                .client
                .http_request_bytes("GET", url.as_str(), &headers, None)
                .await
                .map_err(|e| e.with_span(span))?;
            if !(200..300).contains(&status) {
                return Err(RuntimeError::new("http", format!("http.get_bytes {} status {}", url, status)).with_span(span));
            }
            Ok(Value::Bytes(Rc::new(bytes)))
        }
        ("http", "request_ex") => {
            let (Value::Str(method), Value::Str(url), Value::Str(body)) = (&args[0], &args[1], &args[3]) else {
                return Err(RuntimeError::new("http", "argumen http.request_ex tidak valid").with_span(span));
            };
            let headers = parse_http_headers_arg(&args[2], "http.request_ex", span)?;
            let opts = parse_http_headers_arg(&args[4], "http.request_ex", span)?;
            let mut follow_redirects = true;
            let mut proxy: Option<String> = None;
            let mut timeout_ms: Option<u64> = None;
            let mut ca_bundle: Option<String> = None;
            let mut impersonate: Option<String> = None;
            for (k, v) in opts {
                if k.eq_ignore_ascii_case("impersonate") {
                    if !v.is_empty() {
                        impersonate = Some(v);
                    }
                } else if k.eq_ignore_ascii_case("follow_redirects") {
                    follow_redirects = v != "false" && v != "0";
                } else if k.eq_ignore_ascii_case("proxy") && !v.is_empty() {
                    proxy = Some(v);
                } else if k.eq_ignore_ascii_case("timeout_ms") {
                    if let Ok(ms) = v.parse::<u64>() {
                        timeout_ms = Some(ms);
                    }
                } else if k.eq_ignore_ascii_case("ca_bundle") && !v.is_empty() {
                    ca_bundle = Some(v);
                }
            }
            let body_opt = if body.is_empty() { None } else { Some(body.as_str()) };
            if let Some(target) = impersonate {
                let resp = crate::runtime::http_request_impersonate(
                    method.as_str(),
                    url.as_str(),
                    &headers,
                    body_opt,
                    crate::runtime::ImpersonateRequest {
                        target,
                        follow_redirects,
                        proxy,
                        timeout_ms,
                        ca_bundle,
                    },
                )
                .await
                .map_err(|e| e.with_span(span))?;
                return Ok(Value::Response(Rc::new(resp)));
            }
            let resp = shared
                .client
                .http_request_ex(
                    method.as_str(),
                    url.as_str(),
                    &headers,
                    body_opt,
                    follow_redirects,
                    proxy.as_deref(),
                    timeout_ms,
                    ca_bundle.as_deref(),
                )
                .await
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Response(Rc::new(resp)))
        }
        ("http", "post_bytes") => {
            let (Value::Str(url), Value::Bytes(body)) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new("http", "argumen http.post_bytes minimal (url: str, body: Bytes)").with_span(span));
            };
            let mut headers = if args.len() == 4 {
                parse_http_headers_arg(&args[3], "http.post_bytes", span)?
            } else {
                Vec::new()
            };
            if args.len() >= 3 {
                let Value::Str(ct) = &args[2] else {
                    return Err(RuntimeError::new("http", "content_type 'http.post_bytes' harus str").with_span(span));
                };
                if !ct.is_empty() && !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("content-type")) {
                    headers.push(("Content-Type".to_string(), ct.as_str().to_string()));
                }
            }
            let (status, bytes) = shared
                .client
                .http_request_bytes("POST", url.as_str(), &headers, Some(body.as_slice()))
                .await
                .map_err(|e| e.with_span(span))?;
            if !(200..300).contains(&status) {
                return Err(RuntimeError::new("http", format!("http.post_bytes {} status {}", url, status)).with_span(span));
            }
            Ok(Value::Bytes(Rc::new(bytes)))
        }
        ("http", "sse") => {
            let Value::Str(url) = &args[0] else {
                return Err(
                    RuntimeError::new("http", "URL 'http.sse' harus bertipe str").with_span(span),
                );
            };
            let headers = if args.len() >= 2 {
                parse_http_headers_arg(&args[1], "http.sse", span)?
            } else {
                Vec::new()
            };
            let body = if args.len() >= 3 {
                let Value::Str(b) = &args[2] else {
                    return Err(RuntimeError::new(
                        "http",
                        "body 'http.sse' harus bertipe str",
                    )
                    .with_span(span));
                };
                Some(b.as_str())
            } else {
                None
            };
            let method = if args.len() == 4 {
                let Value::Str(m) = &args[3] else {
                    return Err(RuntimeError::new(
                        "http",
                        "method 'http.sse' harus bertipe str",
                    )
                    .with_span(span));
                };
                m.as_str()
            } else {
                "GET"
            };

            let mut sse_handle = shared
                .client
                .http_sse_connect(method, url.as_str(), &headers, body)
                .await
                .map_err(|e| e.with_span(span))?;

            let ch = ChanInner::new(Some(64));
            let weak_ch = Rc::downgrade(&ch);
            tokio::task::spawn_local(async move {
                loop {
                    let next_res = {
                        let Some(strong) = weak_ch.upgrade() else {
                            break;
                        };
                        if strong.state.borrow().closed {
                            break;
                        }
                        tokio::select! {
                            res = sse_handle.next_event() => res,
                            _ = wait_chan_closed(&strong) => break,
                        }
                    };
                    let Ok(Some(ev)) = next_res else {
                        break;
                    };
                    let mut map = BTreeMap::new();
                    map.insert(
                        MapKey::Str("event".to_string()),
                        Value::Str(Rc::new(ev.event)),
                    );
                    map.insert(
                        MapKey::Str("data".to_string()),
                        Value::Str(Rc::new(ev.data)),
                    );
                    map.insert(
                        MapKey::Str("id".to_string()),
                        Value::Str(Rc::new(ev.id)),
                    );
                    if let Some(retry) = ev.retry {
                        map.insert(MapKey::Str("retry".to_string()), Value::Str(Rc::new(retry)));
                    }
                    let ev_val = Value::Map(Rc::new(map));
                    let Some(strong) = weak_ch.upgrade() else {
                        break;
                    };
                    if !super::calls::chan_send_wait(&strong, ev_val).await {
                        break;
                    }
                }
                if let Some(strong) = weak_ch.upgrade() {
                    strong.state.borrow_mut().closed = true;
                    strong.recv_notify.notify_waiters();
                    strong.send_notify.notify_waiters();
                }
            });

            Ok(Value::Chan(ch))
        }
        ("pty", "output") => {
            let Value::Int(id) = &args[0] else {
                return Err(RuntimeError::new("pty", "argumen 'pty.output' harus i64").with_span(span));
            };
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            crate::pty::pty_spawn_reader(*id, tx, stop.clone())
                .map_err(|e| RuntimeError::new("pty", e).with_span(span))?;

            let ch = ChanInner::new(Some(64));
            let weak_ch = Rc::downgrade(&ch);
            tokio::task::spawn_local(async move {
                while let Some(chunk) = rx.recv().await {
                    let Some(strong) = weak_ch.upgrade() else {
                        break;
                    };
                    if strong.state.borrow().closed {
                        break;
                    }
                    if !super::calls::chan_send_wait(&strong, Value::Bytes(Rc::new(chunk))).await {
                        break;
                    }
                }
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
                if let Some(strong) = weak_ch.upgrade() {
                    strong.state.borrow_mut().closed = true;
                    strong.recv_notify.notify_waiters();
                    strong.send_notify.notify_waiters();
                }
            });
            Ok(Value::Chan(ch))
        }
        ("fs", "watch") => {
            let Value::Str(path) = &args[0] else {
                return Err(RuntimeError::new("runtime", "argumen 'fs.watch' harus str").with_span(span));
            };
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            crate::fs_ops::spawn_fs_watch(path.as_str(), tx, stop.clone())
                .map_err(|e| RuntimeError::new("runtime", e).with_span(span))?;

            let ch = ChanInner::new(Some(64));
            let weak_ch = Rc::downgrade(&ch);
            tokio::task::spawn_local(async move {
                while let Some((kind, ev_path)) = rx.recv().await {
                    let Some(strong) = weak_ch.upgrade() else {
                        break;
                    };
                    if strong.state.borrow().closed {
                        break;
                    }
                    let mut m = BTreeMap::new();
                    m.insert(MapKey::Str("kind".to_string()), Value::Str(Rc::new(kind)));
                    m.insert(MapKey::Str("path".to_string()), Value::Str(Rc::new(ev_path)));
                    if !super::calls::chan_send_wait(&strong, Value::Map(Rc::new(m))).await {
                        break;
                    }
                }
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
                if let Some(strong) = weak_ch.upgrade() {
                    strong.state.borrow_mut().closed = true;
                    strong.recv_notify.notify_waiters();
                    strong.send_notify.notify_waiters();
                }
            });
            Ok(Value::Chan(ch))
        }
        ("os", "signal_chan") => {
            let Value::List(raw_sigs) = &args[0] else {
                return Err(
                    RuntimeError::new("os", "argumen 'os.signal_chan' harus list[str]")
                        .with_span(span),
                );
            };
            if raw_sigs.is_empty() {
                return Err(
                    RuntimeError::new("os", "daftar sinyal 'os.signal_chan' tidak boleh kosong")
                        .with_span(span),
                );
            }
            let mut sig_names = Vec::with_capacity(raw_sigs.len());
            for item in raw_sigs.iter() {
                let Value::Str(s) = item else {
                    return Err(
                        RuntimeError::new("os", "elemen sinyal 'os.signal_chan' harus str")
                            .with_span(span),
                    );
                };
                let norm = s.trim().to_ascii_uppercase();
                if !sig_names.contains(&norm) {
                    sig_names.push(norm);
                }
            }
            let ch = ChanInner::new(None);
            #[cfg(unix)]
            {
                use tokio::signal::unix::{signal, SignalKind};
                for sig_name in sig_names {
                    let kind = match sig_name.as_str() {
                        "SIGINT" => SignalKind::interrupt(),
                        "SIGTERM" => SignalKind::terminate(),
                        "SIGHUP" => SignalKind::hangup(),
                        "SIGUSR1" => SignalKind::user_defined1(),
                        "SIGUSR2" => SignalKind::user_defined2(),
                        "SIGWINCH" => SignalKind::window_change(),
                        "SIGCHLD" => SignalKind::child(),
                        other => {
                            return Err(RuntimeError::new(
                                "os",
                                format!(
                                    "sinyal '{}' tidak dikenal (dukung SIGINT, SIGTERM, SIGHUP, SIGUSR1, SIGUSR2, SIGWINCH, SIGCHLD)",
                                    other
                                ),
                            )
                            .with_span(span));
                        }
                    };
                    let mut rx = signal(kind).map_err(|e| {
                        RuntimeError::new(
                            "os",
                            format!("gagal mendaftarkan sinyal {}: {}", sig_name, e),
                        )
                        .with_span(span)
                    })?;
                    let weak_ch = Rc::downgrade(&ch);
                    tokio::task::spawn_local(async move {
                        while rx.recv().await.is_some() {
                            let Some(strong) = weak_ch.upgrade() else {
                                break;
                            };
                            let pushed = {
                                let mut st = strong.state.borrow_mut();
                                if st.closed {
                                    false
                                } else {
                                    st.buf.push_back(Value::Str(Rc::new(sig_name.clone())));
                                    true
                                }
                            };
                            if !pushed {
                                break;
                            }
                            strong.recv_notify.notify_one();
                        }
                    });
                }
            }
            #[cfg(not(unix))]
            {
                for sig_name in &sig_names {
                    if sig_name != "SIGINT" {
                        return Err(RuntimeError::new(
                            "os",
                            format!(
                                "sinyal '{}' hanya didukung di Unix/POSIX (non-Unix mendukung SIGINT)",
                                sig_name
                            ),
                        )
                        .with_span(span));
                    }
                }
                let weak_ch = Rc::downgrade(&ch);
                tokio::task::spawn_local(async move {
                    while tokio::signal::ctrl_c().await.is_ok() {
                        let Some(strong) = weak_ch.upgrade() else {
                            break;
                        };
                        let pushed = {
                            let mut st = strong.state.borrow_mut();
                            if st.closed {
                                false
                            } else {
                                st.buf.push_back(Value::Str(Rc::new("SIGINT".to_string())));
                                true
                            }
                        };
                        if !pushed {
                            break;
                        }
                        strong.recv_notify.notify_one();
                    }
                });
            }
            Ok(Value::Chan(ch))
        }
        ("unix", "listen") => {
            let Value::Str(path) = &args[0] else {
                return Err(
                    RuntimeError::new("unix", "argumen path 'unix.listen' harus str")
                        .with_span(span),
                );
            };
            let mode = if args.len() == 2 {
                let Value::Int(m) = &args[1] else {
                    return Err(
                        RuntimeError::new("unix", "argumen mode 'unix.listen' harus i64")
                            .with_span(span),
                    );
                };
                if !(0..=0o7777).contains(m) {
                    return Err(RuntimeError::new(
                        "unix",
                        format!(
                            "mode 'unix.listen' harus dalam rentang 0..=0o7777, ditemukan {}",
                            m
                        ),
                    )
                    .with_span(span));
                }
                *m
            } else {
                0o600
            };
            #[cfg(unix)]
            {
                use std::os::unix::fs::{FileTypeExt, PermissionsExt};
                if let Ok(meta) = std::fs::symlink_metadata(path.as_str()) {
                    if !meta.file_type().is_socket() {
                        return Err(RuntimeError::new(
                            "unix",
                            format!("path '{}' sudah ada dan bukan Unix domain socket", path),
                        )
                        .with_span(span));
                    }
                    match std::os::unix::net::UnixStream::connect(path.as_str()) {
                        Ok(_) => {
                            return Err(RuntimeError::new(
                                "unix",
                                format!("Unix socket '{}' sedang aktif dipakai listener lain", path),
                            )
                            .with_span(span));
                        }
                        Err(e)
                            if matches!(
                                e.kind(),
                                std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound
                            ) =>
                        {
                            let _ = std::fs::remove_file(path.as_str());
                        }
                        Err(e) => {
                            return Err(RuntimeError::new(
                                "unix",
                                format!("gagal memeriksa Unix socket '{}': {}", path, e),
                            )
                            .with_span(span));
                        }
                    }
                }
                let listener = tokio::net::UnixListener::bind(path.as_str()).map_err(|e| {
                    RuntimeError::new(
                        "unix",
                        format!("gagal bind Unix socket '{}': {}", path, e),
                    )
                    .with_span(span)
                })?;
                std::fs::set_permissions(
                    path.as_str(),
                    std::fs::Permissions::from_mode(mode as u32),
                )
                .map_err(|e| {
                    let _ = std::fs::remove_file(path.as_str());
                    RuntimeError::new(
                        "unix",
                        format!("gagal mengatur mode 0o{:o} pada '{}': {}", mode, path, e),
                    )
                    .with_span(span)
                })?;
                Ok(Value::UnixListener(Rc::new(UnixListenerInner {
                    path: path.as_ref().clone(),
                    closed: Cell::new(false),
                    closed_notify: tokio::sync::Notify::new(),
                    listener: RefCell::new(Some(Rc::new(listener))),
                })))
            }
            #[cfg(not(unix))]
            {
                let _ = (path, mode);
                Err(RuntimeError::new(
                    "unix",
                    "'unix.listen' hanya didukung di platform Unix/POSIX",
                )
                .with_span(span))
            }
        }
        ("unix", "connect") => {
            let Value::Str(path) = &args[0] else {
                return Err(
                    RuntimeError::new("unix", "argumen path 'unix.connect' harus str")
                        .with_span(span),
                );
            };
            #[cfg(unix)]
            {
                let stream = tokio::net::UnixStream::connect(path.as_str())
                    .await
                    .map_err(|e| {
                        RuntimeError::new(
                            "unix",
                            format!("gagal terhubung ke Unix socket '{}': {}", path, e),
                        )
                        .with_span(span)
                    })?;
                let (rd, wr) = stream.into_split();
                Ok(Value::UnixStream(Rc::new(UnixStreamInner {
                    path: path.as_ref().clone(),
                    reader: tokio::sync::Mutex::new(Some(crate::value::UnixReaderState {
                        reader: tokio::io::BufReader::new(rd),
                        buf: String::new(),
                    })),
                    writer: tokio::sync::Mutex::new(Some(wr)),
                })))
            }
            #[cfg(not(unix))]
            {
                let _ = path;
                Err(RuntimeError::new(
                    "unix",
                    "'unix.connect' hanya didukung di platform Unix/POSIX",
                )
                .with_span(span))
            }
        }
        ("net", "tcp_listen") => {
            let Value::Str(addr) = &args[0] else {
                return Err(RuntimeError::new("net", "argumen addr 'net.tcp_listen' harus str").with_span(span));
            };
            let listener = tokio::net::TcpListener::bind(addr.as_str())
                .await
                .map_err(|e| {
                    RuntimeError::new("net", format!("gagal bind TCP '{}': {}", addr, e))
                        .with_span(span)
                })?;
            let local_addr = listener
                .local_addr()
                .map(|a| a.to_string())
                .unwrap_or_else(|_| addr.as_ref().clone());
            Ok(Value::TcpListener(Rc::new(crate::value::TcpListenerInner {
                local_addr,
                closed: Cell::new(false),
                closed_notify: tokio::sync::Notify::new(),
                listener: RefCell::new(Some(Rc::new(listener))),
            })))
        }
        ("net", "tcp_connect") => {
            let Value::Str(addr) = &args[0] else {
                return Err(RuntimeError::new("net", "argumen addr 'net.tcp_connect' harus str").with_span(span));
            };
            let stream = tokio::net::TcpStream::connect(addr.as_str())
                .await
                .map_err(|e| {
                    RuntimeError::new("net", format!("gagal terhubung TCP '{}': {}", addr, e))
                        .with_span(span)
                })?;
            let local_addr = stream.local_addr().map(|a| a.to_string()).unwrap_or_default();
            let peer_addr = stream
                .peer_addr()
                .map(|a| a.to_string())
                .unwrap_or_else(|_| addr.as_ref().clone());
            let (rd, wr) = stream.into_split();
            Ok(Value::TcpStream(Rc::new(crate::value::TcpStreamInner {
                local_addr,
                peer_addr,
                timeout_ms: 0,
                reader: tokio::sync::Mutex::new(Some(crate::value::TcpReaderState {
                    reader: tokio::io::BufReader::new(Box::new(rd)),
                    buf: String::new(),
                })),
                writer: tokio::sync::Mutex::new(Some(Box::new(wr))),
            })))
        }
        ("net", "tcp_connect_timeout") => {
            let (Value::Str(addr), Value::Int(ms)) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new("net", "argumen 'net.tcp_connect_timeout' harus (str, i64)").with_span(span));
            };
            let connect = tokio::net::TcpStream::connect(addr.as_str());
            let stream = if *ms > 0 {
                match tokio::time::timeout(std::time::Duration::from_millis(*ms as u64), connect).await {
                    Ok(Ok(s)) => s,
                    _ => return Ok(Value::Option(None)),
                }
            } else {
                match connect.await {
                    Ok(s) => s,
                    Err(_) => return Ok(Value::Option(None)),
                }
            };
            let local_addr = stream.local_addr().map(|a| a.to_string()).unwrap_or_default();
            let peer_addr = stream
                .peer_addr()
                .map(|a| a.to_string())
                .unwrap_or_else(|_| addr.as_ref().clone());
            let (rd, wr) = stream.into_split();
            Ok(Value::Option(Some(Box::new(Value::TcpStream(Rc::new(
                crate::value::TcpStreamInner {
                    local_addr,
                    peer_addr,
                    timeout_ms: (*ms).max(0),
                    reader: tokio::sync::Mutex::new(Some(crate::value::TcpReaderState {
                        reader: tokio::io::BufReader::new(Box::new(rd)),
                        buf: String::new(),
                    })),
                    writer: tokio::sync::Mutex::new(Some(Box::new(wr))),
                },
            ))))))
        }
        ("net", "tls_upgrade") => {
            let (Value::TcpStream(ts), Value::Str(host), Value::Str(ca)) = (&args[0], &args[1], &args[2]) else {
                return Err(RuntimeError::new("net", "argumen 'net.tls_upgrade' harus (TcpStream, str, str)").with_span(span));
            };
            Ok(Value::Result(match crate::net_tls::upgrade(ts, host, ca).await {
                Ok(()) => Ok(Box::new(Value::Bool(true))),
                Err(e) => Err(Box::new(Value::Str(Rc::new(e)))),
            }))
        }
        ("net", "udp_bind") => {
            let Value::Str(addr) = &args[0] else {
                return Err(RuntimeError::new("net", "argumen addr 'net.udp_bind' harus str").with_span(span));
            };
            let sock = tokio::net::UdpSocket::bind(addr.as_str())
                .await
                .map_err(|e| {
                    RuntimeError::new("net", format!("gagal bind UDP '{}': {}", addr, e))
                        .with_span(span)
                })?;
            let local_addr = sock
                .local_addr()
                .map(|a| a.to_string())
                .unwrap_or_else(|_| addr.as_ref().clone());
            Ok(Value::UdpSocket(Rc::new(crate::value::UdpSocketInner {
                local_addr,
                last_peer: RefCell::new(String::new()),
                socket: RefCell::new(Some(Rc::new(sock))),
            })))
        }
        ("net", "dns_lookup") => {
            let Value::Str(host) = &args[0] else {
                return Err(RuntimeError::new("net", "argumen host 'net.dns_lookup' harus str").with_span(span));
            };
            let rtype = if args.len() == 2 {
                let Value::Str(rt) = &args[1] else {
                    return Err(RuntimeError::new("net", "argumen rtype 'net.dns_lookup' harus str").with_span(span));
                };
                rt.as_str().to_string()
            } else {
                "A".to_string()
            };
            let records = crate::net_recon::dns_lookup(host.as_str(), &rtype)
                .await
                .map_err(|e| RuntimeError::new("net", e).with_span(span))?;
            Ok(Value::List(Rc::new(
                records.into_iter().map(|s| Value::Str(Rc::new(s))).collect(),
            )))
        }
        ("net", "tls_connect") => {
            let Value::Str(host) = &args[0] else {
                return Err(RuntimeError::new("net", "argumen host 'net.tls_connect' harus str").with_span(span));
            };
            let Value::Int(port) = args[1] else {
                return Err(RuntimeError::new("net", "argumen port 'net.tls_connect' harus i64").with_span(span));
            };
            let sni = if args.len() >= 3 {
                let Value::Str(s) = &args[2] else {
                    return Err(RuntimeError::new("net", "argumen sni 'net.tls_connect' harus str").with_span(span));
                };
                Some(s.as_str())
            } else {
                None
            };
            let mut alpn = Vec::new();
            if args.len() == 4 {
                let Value::List(xs) = &args[3] else {
                    return Err(RuntimeError::new("net", "argumen alpn 'net.tls_connect' harus list[str]").with_span(span));
                };
                for item in xs.iter() {
                    let Value::Str(s) = item else {
                        return Err(RuntimeError::new("net", "elemen alpn 'net.tls_connect' harus str").with_span(span));
                    };
                    alpn.push(s.as_ref().clone());
                }
            }
            let info = crate::net_recon::tls_connect_inspect(host.as_str(), port, sni, &alpn)
                .await
                .map_err(|e| RuntimeError::new("net", e).with_span(span))?;
            let mut m = BTreeMap::new();
            for (k, v) in info {
                m.insert(MapKey::Str(k), Value::Str(Rc::new(v)));
            }
            Ok(Value::Map(Rc::new(m)))
        }
        ("ws", "listen") => {
            let Value::Str(addr) = &args[0] else {
                return Err(RuntimeError::new("ws", "argumen addr 'ws.listen' harus str").with_span(span));
            };
            let listener = tokio::net::TcpListener::bind(addr.as_str())
                .await
                .map_err(|e| {
                    RuntimeError::new("ws", format!("gagal bind WebSocket '{}': {}", addr, e))
                        .with_span(span)
                })?;
            let local_addr = listener
                .local_addr()
                .map(|a| a.to_string())
                .unwrap_or_else(|_| addr.as_ref().clone());
            Ok(Value::WsListener(Rc::new(crate::value::WsListenerInner {
                local_addr,
                closed: Cell::new(false),
                closed_notify: tokio::sync::Notify::new(),
                listener: RefCell::new(Some(Rc::new(listener))),
            })))
        }
        ("ws", "connect") => {
            let Value::Str(url) = &args[0] else {
                return Err(RuntimeError::new("ws", "argumen url 'ws.connect' harus str").with_span(span));
            };
            let headers = if args.len() == 2 {
                parse_http_headers_arg(&args[1], "ws.connect", span)?
            } else {
                Vec::new()
            };
            let (addr, path) = crate::ws::parse_ws_url(url.as_str())
                .map_err(|msg| RuntimeError::new("ws", msg).with_span(span))?;
            let mut stream = tokio::net::TcpStream::connect(&addr)
                .await
                .map_err(|e| {
                    RuntimeError::new("ws", format!("gagal terhubung WS '{}': {}", url, e))
                        .with_span(span)
                })?;
            crate::ws::client_handshake(&mut stream, &addr, &path, &headers)
                .await
                .map_err(|msg| RuntimeError::new("ws", msg).with_span(span))?;
            let peer_addr = stream
                .peer_addr()
                .map(|a| a.to_string())
                .unwrap_or(addr);
            let (rd, wr) = stream.into_split();
            Ok(Value::WsConn(Rc::new(crate::value::WsConnInner {
                peer_addr,
                is_client: true,
                closed: Cell::new(false),
                reader: tokio::sync::Mutex::new(Some(tokio::io::BufReader::new(rd))),
                writer: tokio::sync::Mutex::new(Some(wr)),
            })))
        }
        ("proc", "spawn") => {
            let mut command = build_proc_command(&args, "proc.spawn", span)?;
            command
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped());
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                command.process_group(0);
            }
            let cmd = command.get_program().to_string_lossy().into_owned();
            let mut child = command.spawn().map_err(|e| {
                RuntimeError::new("proc", format!("gagal menjalankan '{}': {}", cmd, e))
                    .with_span(span)
            })?;
            let pid = child.id() as i64;
            let stdin = child.stdin.take();
            let stdout = child.stdout.take();
            let stderr = child.stderr.take();
            let (tx_out, rx_out) = tokio::sync::mpsc::unbounded_channel::<String>();
            let (tx_err, rx_err) = tokio::sync::mpsc::unbounded_channel::<String>();
            if let Some(out) = stdout {
                spawn_pipe_reader(out, tx_out);
            }
            if let Some(err) = stderr {
                spawn_pipe_reader(err, tx_err);
            }
            Ok(Value::ChildProc(Rc::new(ChildProcInner {
                pid,
                child: RefCell::new(Some(child)),
                stdin: RefCell::new(stdin),
                stdout_rx: tokio::sync::Mutex::new(rx_out),
                stderr_rx: tokio::sync::Mutex::new(rx_err),
                exit_status: RefCell::new(None),
            })))
        }
        ("time", "sleep_ms") => {
            let Value::Int(ms) = &args[0] else {
                return Err(RuntimeError::new("runtime", "argumen time.sleep_ms harus i64").with_span(span));
            };
            if *ms < 0 {
                return Err(
                    RuntimeError::new("runtime", format!("durasi time.sleep_ms negatif: {}", ms))
                        .with_span(span),
                );
            }
            tokio::time::sleep(std::time::Duration::from_millis(*ms as u64)).await;
            Ok(Value::Void)
        }
        _ => Err(
            RuntimeError::new("runtime", format!("fungsi '{}.{}' tidak dikenal", ns, method))
                .with_span(span),
        ),
    }
}

pub(super) fn extract_str_list(val: &Value, fn_label: &str, span: Span) -> Result<Vec<String>, RuntimeError> {
    let Value::List(items) = val else {
        return Err(
            RuntimeError::new("runtime", format!("argumen '{}' harus list[str]", fn_label))
                .with_span(span),
        );
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items.iter() {
        let Value::Str(s) = item else {
            return Err(RuntimeError::new(
                "runtime",
                format!("elemen list pada '{}' harus str", fn_label),
            )
            .with_span(span));
        };
        out.push(s.as_str().to_string());
    }
    Ok(out)
}

pub(super) async fn eval_llm_stream_args(
    shared: Rc<SharedState>,
    args: &[Expr],
    env: &mut Env,
    span: Span,
) -> Result<(String, Option<String>), RuntimeError> {
    let Value::Str(prompt) = eval_expr(shared, &args[0], env).await? else {
        return Err(RuntimeError::new("llm", "prompt llm.stream harus str").with_span(span));
    };
    let handler_name = if args.len() == 2 {
        let ExprKind::Ident(cb_name) = &args[1].kind else {
            return Err(RuntimeError::new(
                "llm",
                "argumen kedua llm.stream harus berupa nama fungsi callback",
            )
            .with_span(span));
        };
        Some(cb_name.clone())
    } else {
        None
    };
    Ok((prompt.as_str().to_string(), handler_name))
}

pub(super) async fn run_llm_stream(
    shared: Rc<SharedState>,
    prompt: String,
    handler_name: Option<String>,
    span: Span,
) -> Result<Value, RuntimeError> {
    let sh_cb = shared.clone();
    let full = shared
        .client
        .llm_stream(&prompt, move |delta| {
            let sh = sh_cb.clone();
            let cb_opt = handler_name.clone();
            async move {
                match cb_opt {
                    Some(cb_name) => {
                        call_user_fn(sh, &cb_name, vec![Value::Str(Rc::new(delta))], span).await?;
                    }
                    None => {
                        sh.output.borrow_mut().write_chunk(&delta);
                    }
                }
                Ok(())
            }
        })
        .await
        .map_err(|e| e.with_span(span))?;
    Ok(Value::Str(Rc::new(full)))
}

fn build_proc_command(
    args: &[Value],
    ctx_name: &str,
    span: Span,
) -> Result<std::process::Command, RuntimeError> {
    let (Value::Str(cmd), args_val) = (&args[0], &args[1]) else {
        return Err(RuntimeError::new(
            "proc",
            format!("argumen {} harus (str, list[str], [map[str, str]])", ctx_name),
        )
        .with_span(span));
    };
    let cmd_args = extract_str_list(args_val, ctx_name, span)?;
    let mut command = std::process::Command::new(cmd.as_str());
    command.args(&cmd_args);
    if args.len() == 3 {
        let Value::Map(env_map) = &args[2] else {
            return Err(
                RuntimeError::new("proc", format!("argumen env {} harus map[str, str]", ctx_name))
                    .with_span(span),
            );
        };
        for (k, v) in env_map.iter() {
            let (MapKey::Str(k_str), Value::Str(v_str)) = (k, v) else {
                return Err(
                    RuntimeError::new("proc", format!("env {} harus map[str, str]", ctx_name))
                        .with_span(span),
                );
            };
            command.env(k_str, v_str.as_str());
        }
    }
    Ok(command)
}

async fn wait_chan_closed(ch: &ChanInner) {
    loop {
        let notified = ch.send_notify.notified();
        let mut notified = std::pin::pin!(notified);
        notified.as_mut().enable();
        if ch.state.borrow().closed {
            return;
        }
        notified.await;
    }
}

fn parse_str_map_arg(
    val: &Value,
    arg_name: &str,
    span: Span,
) -> Result<BTreeMap<String, String>, RuntimeError> {
    let Value::Map(m) = val else {
        return Err(RuntimeError::new(
            "llm",
            format!("argumen '{}' llm.chat harus bertipe map[str, str]", arg_name),
        )
        .with_span(span));
    };
    let mut out = BTreeMap::new();
    for (k, v) in m.iter() {
        let (MapKey::Str(ks), Value::Str(vs)) = (k, v) else {
            return Err(RuntimeError::new(
                "llm",
                format!("argumen '{}' llm.chat harus bertipe map[str, str]", arg_name),
            )
            .with_span(span));
        };
        out.insert(ks.clone(), vs.as_str().to_string());
    }
    Ok(out)
}

fn parse_str_map_list(
    val: &Value,
    arg_name: &str,
    span: Span,
) -> Result<Vec<BTreeMap<String, String>>, RuntimeError> {
    let Value::List(items) = val else {
        return Err(RuntimeError::new(
            "llm",
            format!(
                "argumen '{}' llm.chat harus bertipe list[map[str, str]]",
                arg_name
            ),
        )
        .with_span(span));
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items.iter() {
        out.push(parse_str_map_arg(item, arg_name, span)?);
    }
    Ok(out)
}

fn parse_http_headers_arg(
    val: &Value,
    ctx_name: &str,
    span: Span,
) -> Result<Vec<(String, String)>, RuntimeError> {
    let Value::Map(hdr_map) = val else {
        return Err(
            RuntimeError::new("http", format!("headers '{}' harus bertipe map[str, str]", ctx_name))
                .with_span(span),
        );
    };
    let mut out = Vec::with_capacity(hdr_map.len());
    for (k, v) in hdr_map.iter() {
        let (MapKey::Str(ks), Value::Str(vs)) = (k, v) else {
            return Err(RuntimeError::new(
                "http",
                format!("headers '{}' harus bertipe map[str, str]", ctx_name),
            )
            .with_span(span));
        };
        let validated = if ctx_name == "http.response" && vs.contains('\n') {
            for line in vs.split('\n').filter(|l| !l.is_empty()) {
                crate::runtime::validate_http_header_pair(ks, line).map_err(|e| e.with_span(span))?;
            }
            (ks.to_string(), vs.to_string())
        } else {
            crate::runtime::validate_http_header_pair(ks, vs.as_str()).map_err(|e| e.with_span(span))?
        };
        out.push(validated);
    }
    Ok(out)
}

fn spawn_pipe_reader<R: std::io::Read + Send + 'static>(
    pipe: R,
    tx: tokio::sync::mpsc::UnboundedSender<String>,
) {
    std::thread::spawn(move || {
        let mut reader = std::io::BufReader::new(pipe);
        let mut line = String::new();
        loop {
            line.clear();
            match std::io::BufRead::read_line(&mut reader, &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    while line.ends_with('\n') || line.ends_with('\r') {
                        line.pop();
                    }
                    if tx.send(std::mem::take(&mut line)).is_err() {
                        break;
                    }
                }
            }
        }
    });
}

fn ct_eq_bytes(a: &[u8], b: &[u8]) -> bool {
    let mut diff: usize = a.len() ^ b.len();
    let max_len = a.len().max(b.len());
    for i in 0..max_len {
        let ab = *a.get(i).unwrap_or(&0);
        let bb = *b.get(i).unwrap_or(&0);
        diff |= (ab ^ bb) as usize;
    }
    diff == 0
}

fn encode_hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn decode_url_component(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let h1 = (bytes[i + 1] as char).to_digit(16);
                let h2 = (bytes[i + 2] as char).to_digit(16);
                if let (Some(d1), Some(d2)) = (h1, h2) {
                    out.push(((d1 << 4) | d2) as u8);
                    i += 3;
                    continue;
                }
                out.push(b'%');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn extract_query_param(query: &str, key: &str) -> Option<String> {
    let stripped = query.strip_prefix('?').unwrap_or(query);
    if stripped.is_empty() {
        return None;
    }
    for pair in stripped.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (raw_k, raw_v) = pair.split_once('=').unwrap_or((pair, ""));
        if decode_url_component(raw_k) == key {
            return Some(decode_url_component(raw_v));
        }
    }
    None
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year, m as u32, d as u32)
}

fn format_unix_iso8601_utc(secs: u64, millis: u32) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        year, month, day, hour, minute, second, millis
    )
}

fn bytes_decode_hex(raw: &str, span: Span) -> Result<Vec<u8>, RuntimeError> {
    let b = raw.as_bytes();
    if !b.len().is_multiple_of(2) {
        return Err(
            RuntimeError::new("runtime", "panjang string hex harus genap").with_span(span),
        );
    }
    let mut out = Vec::with_capacity(b.len() / 2);
    for chunk in b.as_chunks::<2>().0 {
        let hi = (chunk[0] as char).to_digit(16);
        let lo = (chunk[1] as char).to_digit(16);
        match (hi, lo) {
            (Some(h), Some(l)) => out.push(((h << 4) | l) as u8),
            _ => {
                return Err(RuntimeError::new(
                    "runtime",
                    format!(
                        "karakter hex tidak valid pada '{}'",
                        std::str::from_utf8(chunk).unwrap_or("?")
                    ),
                )
                .with_span(span));
            }
        }
    }
    Ok(out)
}

fn b64_val(b: u8, url_safe: bool) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' if !url_safe => Some(62),
        b'/' if !url_safe => Some(63),
        b'-' if url_safe => Some(62),
        b'_' if url_safe => Some(63),
        _ => None,
    }
}

fn bytes_decode_base64(raw: &str, url_safe: bool, span: Span) -> Result<Vec<u8>, RuntimeError> {
    let clean: Vec<u8> = raw
        .bytes()
        .filter(|&b| b != b'\r' && b != b'\n')
        .collect();
    if clean.is_empty() {
        return Ok(Vec::new());
    }
    let pad = clean.iter().rev().take_while(|&&b| b == b'=').count();
    if pad > 2 || (url_safe && pad > 0 && !clean.len().is_multiple_of(4)) {
        return Err(
            RuntimeError::new("runtime", "padding base64 tidak valid").with_span(span),
        );
    }
    let data = &clean[..clean.len() - pad];
    if data.contains(&b'=') {
        return Err(
            RuntimeError::new("runtime", "karakter '=' base64 tidak pada posisi akhir").with_span(span),
        );
    }
    if !url_safe && !clean.len().is_multiple_of(4) {
        return Err(
            RuntimeError::new("runtime", "panjang string base64 harus kelipatan 4").with_span(span),
        );
    }
    let rem = data.len() % 4;
    if rem == 1 {
        return Err(
            RuntimeError::new("runtime", "panjang string base64 tidak valid").with_span(span),
        );
    }
    let mut vals = Vec::with_capacity(data.len());
    for &b in data {
        let Some(v) = b64_val(b, url_safe) else {
            return Err(RuntimeError::new(
                "runtime",
                format!("karakter base64 tidak valid: '{}'", b as char),
            )
            .with_span(span));
        };
        vals.push(v);
    }
    let mut out = Vec::with_capacity((vals.len() * 3) / 4);
    let mut i = 0;
    while i + 4 <= vals.len() {
        let n = ((vals[i] as u32) << 18)
            | ((vals[i + 1] as u32) << 12)
            | ((vals[i + 2] as u32) << 6)
            | (vals[i + 3] as u32);
        out.push(((n >> 16) & 0xff) as u8);
        out.push(((n >> 8) & 0xff) as u8);
        out.push((n & 0xff) as u8);
        i += 4;
    }
    match vals.len() - i {
        2 => {
            let n = ((vals[i] as u32) << 18) | ((vals[i + 1] as u32) << 12);
            out.push(((n >> 16) & 0xff) as u8);
        }
        3 => {
            let n = ((vals[i] as u32) << 18)
                | ((vals[i + 1] as u32) << 12)
                | ((vals[i + 2] as u32) << 6);
            out.push(((n >> 16) & 0xff) as u8);
            out.push(((n >> 8) & 0xff) as u8);
        }
        _ => {}
    }
    Ok(out)
}

fn sha1_raw(msg: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x67452301;
    let mut h1: u32 = 0xEFCDAB89;
    let mut h2: u32 = 0x98BADCFE;
    let mut h3: u32 = 0x10325476;
    let mut h4: u32 = 0xC3D2E1F0;
    let mut buf = msg.to_vec();
    let bit_len = (msg.len() as u64).wrapping_mul(8);
    buf.push(0x80);
    while (buf.len() % 64) != 56 {
        buf.push(0);
    }
    buf.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in buf.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDCu32),
                _ => (b ^ c ^ d, 0xCA62C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }
    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

fn sha256_raw(data: &[u8]) -> [u8; 32] {
    let hex = crate::manifest::sha256_hex(data);
    let b = hex.as_bytes();
    let mut out = [0u8; 32];
    for (i, chunk) in b.as_chunks::<2>().0.iter().enumerate().take(32) {
        let hi = (chunk[0] as char).to_digit(16).unwrap_or(0) as u8;
        let lo = (chunk[1] as char).to_digit(16).unwrap_or(0) as u8;
        out[i] = (hi << 4) | lo;
    }
    out
}

fn hmac_sha256_raw(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k0 = [0u8; 64];
    if key.len() > 64 {
        let kh = sha256_raw(key);
        k0[..32].copy_from_slice(&kh);
    } else {
        k0[..key.len()].copy_from_slice(key);
    }
    let mut inner = Vec::with_capacity(64 + msg.len());
    for &b in &k0 {
        inner.push(b ^ 0x36);
    }
    inner.extend_from_slice(msg);
    let ihash = sha256_raw(&inner);

    let mut outer = [0u8; 96];
    for i in 0..64 {
        outer[i] = k0[i] ^ 0x5c;
    }
    outer[64..96].copy_from_slice(&ihash);
    sha256_raw(&outer)
}

fn b64url_encode_no_pad(data: &[u8]) -> String {
    const URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    let mut i = 0;
    while i + 3 <= data.len() {
        let n = ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8) | (data[i + 2] as u32);
        out.push(URL[((n >> 18) & 63) as usize] as char);
        out.push(URL[((n >> 12) & 63) as usize] as char);
        out.push(URL[((n >> 6) & 63) as usize] as char);
        out.push(URL[(n & 63) as usize] as char);
        i += 3;
    }
    let rem = data.len() - i;
    if rem == 1 {
        let n = (data[i] as u32) << 16;
        out.push(URL[((n >> 18) & 63) as usize] as char);
        out.push(URL[((n >> 12) & 63) as usize] as char);
    } else if rem == 2 {
        let n = ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8);
        out.push(URL[((n >> 18) & 63) as usize] as char);
        out.push(URL[((n >> 12) & 63) as usize] as char);
        out.push(URL[((n >> 6) & 63) as usize] as char);
    }
    out
}

fn verify_jwt_hs256(token: &str, secret: &str) -> Value {
    let mut parts = token.split('.');
    let Some(h_b64) = parts.next() else {
        return Value::Option(None);
    };
    let Some(p_b64) = parts.next() else {
        return Value::Option(None);
    };
    let Some(s_b64) = parts.next() else {
        return Value::Option(None);
    };
    if parts.next().is_some() || h_b64.is_empty() || s_b64.is_empty() {
        return Value::Option(None);
    }
    let Ok(hdr_bytes) = bytes_decode_base64(h_b64, true, Span::default()) else {
        return Value::Option(None);
    };
    let Ok(hdr_val) = serde_json::from_slice::<serde_json::Value>(&hdr_bytes) else {
        return Value::Option(None);
    };
    if hdr_val.get("alg").and_then(|v| v.as_str()) != Some("HS256") {
        return Value::Option(None);
    }
    let signing_input = format!("{}.{}", h_b64, p_b64);
    let mac = hmac_sha256_raw(secret.as_bytes(), signing_input.as_bytes());
    let expected_sig = b64url_encode_no_pad(&mac);
    if !ct_eq_bytes(s_b64.as_bytes(), expected_sig.as_bytes()) {
        return Value::Option(None);
    }
    let Ok(pay_bytes) = bytes_decode_base64(p_b64, true, Span::default()) else {
        return Value::Option(None);
    };
    let Ok(pay_str) = String::from_utf8(pay_bytes) else {
        return Value::Option(None);
    };
    Value::Option(Some(Box::new(Value::Str(Rc::new(pay_str)))))
}

fn call_calibrate_sync(method: &str, args: &[Value], span: Span) -> Result<Value, RuntimeError> {
    match method {
        "softmax" => {
            let logits = parse_f64_list(&args[0], "logits", span)?;
            let temp = if args.len() >= 2 {
                parse_f64_val(&args[1], "temperature", span)?
            } else {
                1.0
            };
            crate::calibrate::softmax(&logits, temp)
                .map(|v| Value::List(Rc::new(v.into_iter().map(Value::F64).collect())))
                .map_err(|e| RuntimeError::new("calibrate", e).with_span(span))
        }
        "temperature_scale" => {
            let logits_mat = parse_f64_matrix(&args[0], "logits", span)?;
            let labels = parse_usize_list(&args[1], "labels", span)?;
            let lr = if args.len() >= 3 {
                parse_f64_val(&args[2], "lr", span)?
            } else {
                0.5
            };
            let steps = if args.len() >= 4 {
                match args[3] {
                    Value::Int(n) if n > 0 => n as usize,
                    _ => {
                        return Err(RuntimeError::new(
                            "calibrate",
                            "steps harus bilangan bulat > 0",
                        )
                        .with_span(span));
                    }
                }
            } else {
                80
            };
            crate::calibrate::fit_temperature(&logits_mat, &labels, lr, steps)
                .map(Value::F64)
                .map_err(|e| RuntimeError::new("calibrate", e).with_span(span))
        }
        "ece" => {
            let probs_mat = parse_f64_matrix(&args[0], "probs", span)?;
            let labels = parse_usize_list(&args[1], "labels", span)?;
            let bins = if args.len() >= 3 {
                match args[2] {
                    Value::Int(n) if n > 0 => n as usize,
                    _ => {
                        return Err(RuntimeError::new(
                            "calibrate",
                            "bins harus bilangan bulat > 0",
                        )
                        .with_span(span));
                    }
                }
            } else {
                10
            };
            crate::calibrate::expected_calibration_error(&probs_mat, &labels, bins)
                .map(Value::F64)
                .map_err(|e| RuntimeError::new("calibrate", e).with_span(span))
        }
        "brier" => {
            let probs_mat = parse_f64_matrix(&args[0], "probs", span)?;
            let labels = parse_usize_list(&args[1], "labels", span)?;
            crate::calibrate::brier_score(&probs_mat, &labels)
                .map(Value::F64)
                .map_err(|e| RuntimeError::new("calibrate", e).with_span(span))
        }
        "nll" => {
            let probs_mat = parse_f64_matrix(&args[0], "probs", span)?;
            let labels = parse_usize_list(&args[1], "labels", span)?;
            crate::calibrate::nll_loss(&probs_mat, &labels)
                .map(Value::F64)
                .map_err(|e| RuntimeError::new("calibrate", e).with_span(span))
        }
        "ordinal_probs" => {
            let logits = parse_f64_list(&args[0], "threshold_logits", span)?;
            crate::calibrate::ordinal_probs(&logits)
                .map(|v| Value::List(Rc::new(v.into_iter().map(Value::F64).collect())))
                .map_err(|e| RuntimeError::new("calibrate", e).with_span(span))
        }
        "rlcd_contrast" => {
            let pos = parse_f64_list(&args[0], "pos_logits", span)?;
            let neg = parse_f64_list(&args[1], "neg_logits", span)?;
            let alpha = if args.len() >= 3 {
                parse_f64_val(&args[2], "alpha", span)?
            } else {
                0.5
            };
            let temp = if args.len() >= 4 {
                parse_f64_val(&args[3], "temperature", span)?
            } else {
                1.0
            };
            crate::calibrate::rlcd_contrast(&pos, &neg, alpha, temp)
                .map(|v| Value::List(Rc::new(v.into_iter().map(Value::F64).collect())))
                .map_err(|e| RuntimeError::new("calibrate", e).with_span(span))
        }
        other => Err(RuntimeError::new(
            "calibrate",
            format!("fungsi calibrate.{} tidak dikenal", other),
        )
        .with_span(span)),
    }
}

fn parse_f64_val(val: &Value, name: &str, span: Span) -> Result<f64, RuntimeError> {
    match val {
        Value::F64(v) => Ok(*v),
        Value::Float(v, _) => Ok(*v as f64),
        Value::Int(v) => Ok(*v as f64),
        _ => Err(
            RuntimeError::new("calibrate", format!("argumen '{}' harus bertipe f64", name))
                .with_span(span),
        ),
    }
}

fn parse_f64_list(val: &Value, name: &str, span: Span) -> Result<Vec<f64>, RuntimeError> {
    let Value::List(items) = val else {
        return Err(RuntimeError::new(
            "calibrate",
            format!("argumen '{}' harus bertipe list[f64]", name),
        )
        .with_span(span));
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items.iter() {
        out.push(parse_f64_val(item, name, span)?);
    }
    Ok(out)
}

fn parse_f64_matrix(val: &Value, name: &str, span: Span) -> Result<Vec<Vec<f64>>, RuntimeError> {
    let Value::List(rows) = val else {
        return Err(RuntimeError::new(
            "calibrate",
            format!("argumen '{}' harus bertipe list[list[f64]]", name),
        )
        .with_span(span));
    };
    let mut out = Vec::with_capacity(rows.len());
    for row in rows.iter() {
        out.push(parse_f64_list(row, name, span)?);
    }
    Ok(out)
}

fn parse_usize_list(val: &Value, name: &str, span: Span) -> Result<Vec<usize>, RuntimeError> {
    let Value::List(items) = val else {
        return Err(RuntimeError::new(
            "calibrate",
            format!("argumen '{}' harus bertipe list[i64]", name),
        )
        .with_span(span));
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items.iter() {
        match item {
            Value::Int(n) if *n >= 0 => out.push(*n as usize),
            _ => {
                return Err(RuntimeError::new(
                    "calibrate",
                    format!("elemen '{}' harus i64 >= 0", name),
                )
                .with_span(span));
            }
        }
    }
    Ok(out)
}

