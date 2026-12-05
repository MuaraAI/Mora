// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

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
    ChanInner, ChildProcInner, HttpResponse, MapKey, ProcOutput, UnixListenerInner,
    UnixStreamInner, Value,
};

use super::eval::eval_expr;
use super::{call_user_fn, Env, SharedState};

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
        ("toml", "parse") => {
            let Value::Str(raw) = &args[0] else {
                return Err(RuntimeError::new("toml", "argumen toml.parse harus str")
                    .with_span(span));
            };
            let target_ty = type_arg.ok_or_else(|| {
                RuntimeError::new("toml", "target tipe toml.parse tidak ditemukan").with_span(span)
            })?;
            let parsed = crate::manifest::parse_toml_to_json(raw)
                .map_err(|e| RuntimeError::new("toml", e).with_span(span))?;
            json_value_to_mora_value(&parsed, &target_ty, &shared.schemas, runtime_dims, sig_dims)
                .map_err(|e| {
                    RuntimeError::new(
                        if e.kind == "json" { "toml" } else { e.kind.as_str() },
                        e.message,
                    )
                    .with_span(span)
                })
        }
        ("json", "parse") => {
            let Value::Str(raw) = &args[0] else {
                return Err(RuntimeError::new("json", "argumen json.parse harus str")
                    .with_span(span));
            };
            let target_ty = type_arg.ok_or_else(|| {
                RuntimeError::new("json", "target tipe json.parse tidak ditemukan").with_span(span)
            })?;
            let parsed: serde_json::Value = serde_json::from_str(raw).map_err(|e| {
                RuntimeError::new("json", format!("gagal parse JSON: {}", e)).with_span(span)
            })?;
            json_value_to_mora_value(&parsed, &target_ty, &shared.schemas, runtime_dims, sig_dims)
                .map_err(|e| e.with_span(span))
        }
        ("json", "stringify") => {
            let json_val = mora_value_to_json_value(&args[0]).map_err(|e| e.with_span(span))?;
            let text = serde_json::to_string(&json_val).map_err(|e| {
                RuntimeError::new("json", format!("gagal serialisasi JSON: {}", e)).with_span(span)
            })?;
            Ok(Value::Str(Rc::new(text)))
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
        ("http", "text") => {
            let (Value::Int(status), Value::Str(body)) = (&args[0], &args[1]) else {
                return Err(
                    RuntimeError::new("http", "argumen http.text harus (i64, str)")
                        .with_span(span),
                );
            };
            Ok(Value::Response(Rc::new(HttpResponse {
                status: *status,
                content_type: "text/plain; charset=utf-8".to_string(),
                body: body.as_str().to_string(),
                headers: BTreeMap::new(),
            })))
        }
        ("http", "json") => {
            let Value::Int(status) = &args[0] else {
                return Err(RuntimeError::new("http", "status http.json harus i64").with_span(span));
            };
            let jval = mora_value_to_json_value(&args[1]).map_err(|e| e.with_span(span))?;
            let body = serde_json::to_string(&jval).map_err(|e| {
                RuntimeError::new("json", format!("gagal serialisasi JSON http.json: {}", e))
                    .with_span(span)
            })?;
            Ok(Value::Response(Rc::new(HttpResponse {
                status: *status,
                content_type: "application/json".to_string(),
                body,
                headers: BTreeMap::new(),
            })))
        }
        ("http", "response") => {
            let (Value::Int(status), Value::Str(content_type), Value::Str(body)) =
                (&args[0], &args[1], &args[2])
            else {
                return Err(RuntimeError::new(
                    "http",
                    "argumen http.response harus (i64, str, str, [map[str, str]])",
                )
                .with_span(span));
            };
            let mut headers = BTreeMap::new();
            if args.len() == 4 {
                for (k, v) in parse_http_headers_arg(&args[3], "http.response", span)? {
                    let lower = k.to_ascii_lowercase();
                    headers
                        .entry(lower)
                        .and_modify(|existing: &mut String| {
                            if !existing.is_empty() && !v.is_empty() {
                                existing.push_str(", ");
                            }
                            existing.push_str(&v);
                        })
                        .or_insert(v);
                }
            }
            Ok(Value::Response(Rc::new(HttpResponse {
                status: *status,
                content_type: content_type.as_str().to_string(),
                body: body.as_str().to_string(),
                headers,
            })))
        }
        ("http", "query_param") => {
            let (Value::Str(query), Value::Str(key)) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new(
                    "http",
                    "argumen http.query_param harus (str, str)",
                )
                .with_span(span));
            };
            match extract_query_param(query.as_str(), key.as_str()) {
                Some(v) => Ok(Value::Option(Some(Box::new(Value::Str(Rc::new(v)))))),
                None => Ok(Value::Option(None)),
            }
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
        ("env", "get") => {
            let Value::Str(key) = &args[0] else {
                return Err(RuntimeError::new("runtime", "nama env var harus str").with_span(span));
            };
            std::env::var(key.as_str())
                .map(|v| Value::Str(Rc::new(v)))
                .map_err(|_| {
                    RuntimeError::new(
                        "runtime",
                        format!("environment variable '{}' tidak ditemukan", key),
                    )
                    .with_span(span)
                })
        }
        ("env", "get_or") => {
            let (Value::Str(key), Value::Str(default)) = (&args[0], &args[1]) else {
                return Err(
                    RuntimeError::new("runtime", "argumen env.get_or harus str").with_span(span)
                );
            };
            let val = std::env::var(key.as_str()).unwrap_or_else(|_| default.as_str().to_string());
            Ok(Value::Str(Rc::new(val)))
        }
        ("gguf", "meta") => {
            let (Value::Str(path), Value::Str(key)) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new("runtime", "argumen gguf.meta harus (str, str)")
                    .with_span(span));
            };
            let file = crate::gguf::GgufFile::open(path.as_str()).map_err(|e| e.with_span(span))?;
            let val = file.meta_string(key.as_str()).map_err(|e| e.with_span(span))?;
            Ok(Value::Str(Rc::new(val)))
        }
        ("gguf", "tensors") => {
            let Value::Str(path) = &args[0] else {
                return Err(RuntimeError::new("runtime", "path gguf.tensors harus str")
                    .with_span(span));
            };
            let file = crate::gguf::GgufFile::open(path.as_str()).map_err(|e| e.with_span(span))?;
            let names = file
                .tensor_names()
                .into_iter()
                .map(|n| Value::Str(Rc::new(n)))
                .collect();
            Ok(Value::List(Rc::new(names)))
        }
        ("gguf", "load") => {
            let (Value::Str(path), Value::Str(name)) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new("runtime", "argumen gguf.load harus (str, str)")
                    .with_span(span));
            };
            let file = crate::gguf::GgufFile::open(path.as_str()).map_err(|e| e.with_span(span))?;
            let tensor = file.load_tensor(name.as_str()).map_err(|e| e.with_span(span))?;
            Ok(Value::Tensor(Rc::new(tensor)))
        }
        ("gguf", "set_meta") => {
            let (Value::Str(path), Value::Str(key), Value::Str(value)) =
                (&args[0], &args[1], &args[2])
            else {
                return Err(
                    RuntimeError::new("runtime", "argumen gguf.set_meta harus (str, str, str)")
                        .with_span(span),
                );
            };
            crate::gguf::set_meta_upsert(
                std::path::Path::new(path.as_str()),
                key.as_str(),
                value.as_str(),
            )
            .map_err(|e| e.with_span(span))?;
            Ok(Value::Void)
        }
        ("gguf", "save") => {
            let (Value::Str(path), Value::Str(name), Value::Tensor(t)) =
                (&args[0], &args[1], &args[2])
            else {
                return Err(RuntimeError::new(
                    "runtime",
                    "argumen gguf.save harus (str, str, tensor, [quant])",
                )
                .with_span(span));
            };
            let quant = if let Some(qval) = args.get(3) {
                let Value::Str(qs) = qval else {
                    return Err(RuntimeError::new("runtime", "quant gguf.save harus str")
                        .with_span(span));
                };
                crate::gguf::GgmlType::from_str_name(qs.as_str()).map_err(|e| e.with_span(span))?
            } else {
                crate::gguf::GgmlType::F32
            };
            crate::gguf::save_tensor_upsert(
                std::path::Path::new(path.as_str()),
                name.as_str(),
                t.as_ref(),
                quant,
            )
            .map_err(|e| e.with_span(span))?;
            Ok(Value::Void)
        }
        ("fs", "read") => {
            let Value::Str(path) = &args[0] else {
                return Err(RuntimeError::new("runtime", "path fs.read harus str").with_span(span));
            };
            std::fs::read_to_string(path.as_str())
                .map(|s| Value::Str(Rc::new(s)))
                .map_err(|e| {
                    RuntimeError::new(
                        "runtime",
                        format!("gagal membaca file '{}': {}", path, e),
                    )
                    .with_span(span)
                })
        }
        ("fs", "write") => {
            let (Value::Str(path), Value::Str(content)) = (&args[0], &args[1]) else {
                return Err(
                    RuntimeError::new("runtime", "argumen fs.write harus (str, str)")
                        .with_span(span),
                );
            };
            let p = std::path::Path::new(path.as_str());
            if let Some(parent) = p.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent).map_err(|e| {
                        RuntimeError::new(
                            "runtime",
                            format!("gagal membuat direktori '{}': {}", parent.display(), e),
                        )
                        .with_span(span)
                    })?;
                }
            }
            std::fs::write(p, content.as_str()).map_err(|e| {
                RuntimeError::new("runtime", format!("gagal menulis file '{}': {}", path, e))
                    .with_span(span)
            })?;
            Ok(Value::Void)
        }
        ("fs", "exists") => {
            let Value::Str(path) = &args[0] else {
                return Err(RuntimeError::new("runtime", "path fs.exists harus str").with_span(span));
            };
            Ok(Value::Bool(std::path::Path::new(path.as_str()).exists()))
        }
        ("fs", "list_dir") => {
            let Value::Str(path) = &args[0] else {
                return Err(RuntimeError::new("runtime", "path fs.list_dir harus str").with_span(span));
            };
            let entries = std::fs::read_dir(path.as_str()).map_err(|e| {
                RuntimeError::new(
                    "runtime",
                    format!("gagal membaca direktori '{}': {}", path, e),
                )
                .with_span(span)
            })?;
            let mut names = Vec::new();
            for entry in entries {
                let entry = entry.map_err(|e| {
                    RuntimeError::new(
                        "runtime",
                        format!("gagal membaca entri direktori '{}': {}", path, e),
                    )
                    .with_span(span)
                })?;
                names.push(entry.file_name().to_string_lossy().into_owned());
            }
            names.sort();
            Ok(Value::List(Rc::new(
                names.into_iter().map(|s| Value::Str(Rc::new(s))).collect(),
            )))
        }
        ("fs", "mkdir") => {
            let Value::Str(path) = &args[0] else {
                return Err(RuntimeError::new("runtime", "path fs.mkdir harus str").with_span(span));
            };
            std::fs::create_dir_all(path.as_str()).map_err(|e| {
                RuntimeError::new(
                    "runtime",
                    format!("gagal membuat direktori '{}': {}", path, e),
                )
                .with_span(span)
            })?;
            Ok(Value::Void)
        }
        ("fs", "remove") => {
            let Value::Str(path) = &args[0] else {
                return Err(RuntimeError::new("runtime", "path fs.remove harus str").with_span(span));
            };
            let p = std::path::Path::new(path.as_str());
            let res = if p.is_dir() {
                std::fs::remove_dir_all(p)
            } else {
                std::fs::remove_file(p)
            };
            res.map_err(|e| {
                RuntimeError::new("runtime", format!("gagal menghapus '{}': {}", path, e))
                    .with_span(span)
            })?;
            Ok(Value::Void)
        }
        ("fs", "is_dir") => {
            let Value::Str(path) = &args[0] else {
                return Err(RuntimeError::new("runtime", "path fs.is_dir harus str").with_span(span));
            };
            Ok(Value::Bool(std::path::Path::new(path.as_str()).is_dir()))
        }
        ("str", "split") => {
            let (Value::Str(text), Value::Str(sep)) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new("runtime", "argumen str.split harus (str, str)").with_span(span));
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
            Ok(Value::List(Rc::new(parts)))
        }
        ("str", "contains") => {
            let (Value::Str(text), Value::Str(pat)) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new("runtime", "argumen str.contains harus (str, str)").with_span(span));
            };
            Ok(Value::Bool(text.contains(pat.as_str())))
        }
        ("str", "starts_with") => {
            let (Value::Str(text), Value::Str(pat)) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new("runtime", "argumen str.starts_with harus (str, str)").with_span(span));
            };
            Ok(Value::Bool(text.starts_with(pat.as_str())))
        }
        ("str", "ends_with") => {
            let (Value::Str(text), Value::Str(pat)) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new("runtime", "argumen str.ends_with harus (str, str)").with_span(span));
            };
            Ok(Value::Bool(text.ends_with(pat.as_str())))
        }
        ("str", "lower") => {
            let Value::Str(text) = &args[0] else {
                return Err(RuntimeError::new("runtime", "argumen str.lower harus str").with_span(span));
            };
            Ok(Value::Str(Rc::new(text.to_lowercase())))
        }
        ("str", "upper") => {
            let Value::Str(text) = &args[0] else {
                return Err(RuntimeError::new("runtime", "argumen str.upper harus str").with_span(span));
            };
            Ok(Value::Str(Rc::new(text.to_uppercase())))
        }
        ("str", "trim") => {
            let Value::Str(text) = &args[0] else {
                return Err(RuntimeError::new("runtime", "argumen str.trim harus str").with_span(span));
            };
            Ok(Value::Str(Rc::new(text.trim().to_string())))
        }
        ("str", "replace") => {
            let (Value::Str(text), Value::Str(from), Value::Str(to)) =
                (&args[0], &args[1], &args[2])
            else {
                return Err(RuntimeError::new("runtime", "argumen str.replace harus (str, str, str)").with_span(span));
            };
            Ok(Value::Str(Rc::new(text.replace(from.as_str(), to.as_str()))))
        }
        ("str", "slice") => {
            let (Value::Str(text), Value::Int(start), Value::Int(end)) =
                (&args[0], &args[1], &args[2])
            else {
                return Err(RuntimeError::new("runtime", "argumen str.slice harus (str, i64, i64)").with_span(span));
            };
            if *start < 0 || *end < *start {
                return Err(RuntimeError::new(
                    "runtime",
                    format!("rentang str.slice tidak valid: start={}, end={}", start, end),
                )
                .with_span(span));
            }
            let chars: Vec<char> = text.chars().collect();
            let st = (*start as usize).min(chars.len());
            let en = (*end as usize).min(chars.len());
            let sliced: String = chars[st..en].iter().collect();
            Ok(Value::Str(Rc::new(sliced)))
        }
        ("str", "join") => {
            let (items, Value::Str(sep)) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new("runtime", "argumen str.join harus (list[str], str)").with_span(span));
            };
            let parts = extract_str_list(items, "str.join", span)?;
            Ok(Value::Str(Rc::new(parts.join(sep.as_str()))))
        }
        ("str", "byte_at") => {
            let (Value::Str(text), Value::Int(idx)) = (&args[0], &args[1]) else {
                return Err(
                    RuntimeError::new("runtime", "argumen str.byte_at harus (str, i64)")
                        .with_span(span),
                );
            };
            let bytes = text.as_bytes();
            if *idx < 0 || (*idx as usize) >= bytes.len() {
                return Err(RuntimeError::new(
                    "runtime",
                    format!(
                        "indeks byte {} di luar batas untuk panjang byte {}",
                        idx,
                        bytes.len()
                    ),
                )
                .with_span(span));
            }
            Ok(Value::Int(bytes[*idx as usize] as i64))
        }
        ("str", "from_byte") => {
            let Value::Int(b) = &args[0] else {
                return Err(
                    RuntimeError::new("runtime", "argumen str.from_byte harus i64")
                        .with_span(span),
                );
            };
            if *b < 0 || *b > 127 {
                return Err(RuntimeError::new(
                    "runtime",
                    format!(
                        "argumen str.from_byte {} harus byte UTF-8 tunggal 0..=127",
                        b
                    ),
                )
                .with_span(span));
            }
            Ok(Value::Str(Rc::new(String::from((*b as u8) as char))))
        }
        ("os", "args") => {
            let items = shared
                .cli_args
                .iter()
                .map(|s| Value::Str(Rc::new(s.clone())))
                .collect();
            Ok(Value::List(Rc::new(items)))
        }
        ("os", "exit") => {
            let Value::Int(code) = &args[0] else {
                return Err(
                    RuntimeError::new("runtime", "argumen os.exit harus i64").with_span(span),
                );
            };
            Err(RuntimeError::exit(*code as i32))
        }
        ("os", "pid") => Ok(Value::Int(std::process::id() as i64)),
        ("os", "chmod") => {
            let Value::Str(path) = &args[0] else {
                return Err(RuntimeError::new("os", "argumen path 'os.chmod' harus str").with_span(span));
            };
            let Value::Int(mode) = &args[1] else {
                return Err(RuntimeError::new("os", "argumen mode 'os.chmod' harus i64").with_span(span));
            };
            if !(0..=0o7777).contains(mode) {
                return Err(RuntimeError::new(
                    "os",
                    format!(
                        "mode 'os.chmod' harus dalam rentang 0..=0o7777, ditemukan {}",
                        mode
                    ),
                )
                .with_span(span));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(
                    path.as_str(),
                    std::fs::Permissions::from_mode(*mode as u32),
                )
                .map_err(|e| {
                    RuntimeError::new(
                        "os",
                        format!("gagal mengubah permission '{}' ke 0o{:o}: {}", path, mode, e),
                    )
                    .with_span(span)
                })?;
                Ok(Value::Void)
            }
            #[cfg(not(unix))]
            {
                let _ = (path, mode);
                Err(
                    RuntimeError::new("os", "'os.chmod' hanya didukung di platform Unix/POSIX")
                        .with_span(span),
                )
            }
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
                        other => {
                            return Err(RuntimeError::new(
                                "os",
                                format!(
                                    "sinyal '{}' tidak dikenal (dukung SIGINT, SIGTERM, SIGHUP, SIGUSR1, SIGUSR2)",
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
        ("chan", "new") => {
            let cap = if args.is_empty() {
                None
            } else {
                let Value::Int(c) = args[0] else {
                    return Err(
                        RuntimeError::new("chan", "kapasitas 'chan.new' harus i64").with_span(span)
                    );
                };
                if c <= 0 {
                    return Err(RuntimeError::new(
                        "chan",
                        format!("kapasitas 'chan.new' harus > 0, ditemukan {}", c),
                    )
                    .with_span(span));
                }
                Some(c as usize)
            };
            Ok(Value::Chan(crate::value::ChanInner::new(cap)))
        }
        ("proc", "run") => {
            let mut command = build_proc_command(&args, "proc.run", span)?;
            let cmd = command.get_program().to_string_lossy().into_owned();
            let out = command.output().map_err(|e| {
                RuntimeError::new("proc", format!("gagal menjalankan '{}': {}", cmd, e))
                    .with_span(span)
            })?;
            Ok(Value::ProcResult(Rc::new(ProcOutput {
                status: out.status.code().unwrap_or(-1) as i64,
                stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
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
        ("time", "now_ms") => {
            let ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            Ok(Value::Int(ms))
        }
        ("time", "now_iso") => {
            let dur = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default();
            Ok(Value::Str(Rc::new(format_unix_iso8601_utc(
                dur.as_secs(),
                dur.subsec_millis(),
            ))))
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
        ("io", "eprint") => {
            eprintln!("{}", args[0]);
            Ok(Value::Void)
        }
        ("io", "read_line") => {
            let mut line = String::new();
            let stdin = std::io::stdin();
            let mut lock = stdin.lock();
            std::io::BufRead::read_line(&mut lock, &mut line).map_err(|e| {
                RuntimeError::new("runtime", format!("gagal membaca stdin io.read_line: {}", e))
                    .with_span(span)
            })?;
            while line.ends_with('\n') || line.ends_with('\r') {
                line.pop();
            }
            Ok(Value::Str(Rc::new(line)))
        }
        ("db", "exec") => {
            let (Value::Str(path), Value::Str(sql)) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new("db", "argumen db.exec harus (str, str)").with_span(span));
            };
            let n = shared
                .db_pool
                .borrow_mut()
                .exec(path.as_str(), sql.as_str())
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Int(n))
        }
        ("db", "exec_params") => {
            let (Value::Str(path), Value::Str(sql), pval) = (&args[0], &args[1], &args[2]) else {
                return Err(
                    RuntimeError::new("db", "argumen db.exec_params harus (str, str, list[str])")
                        .with_span(span),
                );
            };
            let params = extract_str_list(pval, "db.exec_params", span)?;
            let n = shared
                .db_pool
                .borrow_mut()
                .exec_params(path.as_str(), sql.as_str(), &params)
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Int(n))
        }
        ("db", "query") => {
            let (Value::Str(path), Value::Str(sql)) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new("db", "argumen db.query harus (str, str, Schema)").with_span(span));
            };
            let Some(Type::Schema(schema_name)) = type_arg else {
                return Err(RuntimeError::new("db", "target schema db.query tidak ditemukan").with_span(span));
            };
            shared
                .db_pool
                .borrow_mut()
                .query_schema(path.as_str(), sql.as_str(), &[], &schema_name, &shared.schemas)
                .map_err(|e| e.with_span(span))
        }
        ("db", "query_params") => {
            let (Value::Str(path), Value::Str(sql), pval) = (&args[0], &args[1], &args[2]) else {
                return Err(RuntimeError::new(
                    "db",
                    "argumen db.query_params harus (str, str, list[str], Schema)",
                )
                .with_span(span));
            };
            let params = extract_str_list(pval, "db.query_params", span)?;
            let Some(Type::Schema(schema_name)) = type_arg else {
                return Err(
                    RuntimeError::new("db", "target schema db.query_params tidak ditemukan")
                        .with_span(span),
                );
            };
            shared
                .db_pool
                .borrow_mut()
                .query_schema(path.as_str(), sql.as_str(), &params, &schema_name, &shared.schemas)
                .map_err(|e| e.with_span(span))
        }
        ("db", "put_vec") => {
            let (Value::Str(path), Value::Str(table), Value::Str(key), Value::Tensor(vec)) =
                (&args[0], &args[1], &args[2], &args[3])
            else {
                return Err(RuntimeError::new(
                    "db",
                    "argumen db.put_vec harus (str, str, str, tensor)",
                )
                .with_span(span));
            };
            shared
                .db_pool
                .borrow_mut()
                .put_vec(path.as_str(), table.as_str(), key.as_str(), vec)
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Void)
        }
        ("db", "get_vec") => {
            let (Value::Str(path), Value::Str(table), Value::Str(key)) =
                (&args[0], &args[1], &args[2])
            else {
                return Err(
                    RuntimeError::new("db", "argumen db.get_vec harus (str, str, str)")
                        .with_span(span),
                );
            };
            let t = shared
                .db_pool
                .borrow_mut()
                .get_vec(path.as_str(), table.as_str(), key.as_str())
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Tensor(Rc::new(t)))
        }
        ("db", "load_vecs") => {
            let (Value::Str(path), Value::Str(table)) = (&args[0], &args[1]) else {
                return Err(
                    RuntimeError::new("db", "argumen db.load_vecs harus (str, str)")
                        .with_span(span),
                );
            };
            let mat = shared
                .db_pool
                .borrow_mut()
                .load_vecs(path.as_str(), table.as_str())
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Tensor(Rc::new(mat)))
        }
        ("db", "load_vecs_by_keys") => {
            let (Value::Str(path), Value::Str(table), Value::List(key_vals)) =
                (&args[0], &args[1], &args[2])
            else {
                return Err(RuntimeError::new(
                    "db",
                    "argumen db.load_vecs_by_keys harus (str, str, list[str])",
                )
                .with_span(span));
            };
            let mut keys = Vec::with_capacity(key_vals.len());
            for item in key_vals.iter() {
                let Value::Str(ks) = item else {
                    return Err(RuntimeError::new(
                        "db",
                        "elemen keys 'db.load_vecs_by_keys' harus bertipe str",
                    )
                    .with_span(span));
                };
                keys.push(ks.as_str().to_string());
            }
            let mat = shared
                .db_pool
                .borrow_mut()
                .load_vecs_by_keys(path.as_str(), table.as_str(), &keys)
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Tensor(Rc::new(mat)))
        }
        ("crypto", "sha256") => {
            let Value::Str(input) = &args[0] else {
                return Err(
                    RuntimeError::new("crypto", "argumen crypto.sha256 harus str")
                        .with_span(span),
                );
            };
            let hex = crate::manifest::sha256_hex(input.as_str().as_bytes());
            Ok(Value::Str(Rc::new(hex)))
        }
        ("crypto", "ct_eq") => {
            let (Value::Str(a), Value::Str(b)) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.ct_eq harus (str, str)",
                )
                .with_span(span));
            };
            Ok(Value::Bool(ct_eq_bytes(
                a.as_str().as_bytes(),
                b.as_str().as_bytes(),
            )))
        }
        ("crypto", "random_hex") => {
            let Value::Int(n_bytes) = &args[0] else {
                return Err(RuntimeError::new(
                    "crypto",
                    "argumen crypto.random_hex harus i64",
                )
                .with_span(span));
            };
            if *n_bytes < 1 || *n_bytes > 1024 {
                return Err(RuntimeError::new(
                    "crypto",
                    format!(
                        "n_bytes crypto.random_hex harus antara 1 dan 1024, ditemukan {}",
                        n_bytes
                    ),
                )
                .with_span(span));
            }
            let mut buf = vec![0u8; *n_bytes as usize];
            getrandom::getrandom(&mut buf).map_err(|e| {
                RuntimeError::new("crypto", format!("gagal mengambil entropy acak: {}", e))
                    .with_span(span)
            })?;
            Ok(Value::Str(Rc::new(encode_hex_lower(&buf))))
        }
        ("crypto", "uuid4") => {
            let mut buf = [0u8; 16];
            getrandom::getrandom(&mut buf).map_err(|e| {
                RuntimeError::new("crypto", format!("gagal membuat UUID v4: {}", e))
                    .with_span(span)
            })?;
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
            Ok(Value::Str(Rc::new(uuid)))
        }
        ("db", "vec_keys") => {
            let (Value::Str(path), Value::Str(table)) = (&args[0], &args[1]) else {
                return Err(
                    RuntimeError::new("db", "argumen db.vec_keys harus (str, str)")
                        .with_span(span),
                );
            };
            let keys = shared
                .db_pool
                .borrow_mut()
                .vec_keys(path.as_str(), table.as_str())
                .map_err(|e| e.with_span(span))?;
            Ok(Value::List(Rc::new(
                keys.into_iter().map(|s| Value::Str(Rc::new(s))).collect(),
            )))
        }
        ("db", "delete_vec") => {
            let (Value::Str(path), Value::Str(table), Value::Str(key)) =
                (&args[0], &args[1], &args[2])
            else {
                return Err(RuntimeError::new(
                    "db",
                    "argumen db.delete_vec harus (str, str, str)",
                )
                .with_span(span));
            };
            let deleted = shared
                .db_pool
                .borrow_mut()
                .delete_vec(path.as_str(), table.as_str(), key.as_str())
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Bool(deleted))
        }
        ("autograd", "reset") => {
            shared.tape.borrow_mut().reset();
            Ok(Value::Void)
        }
        ("autograd", "track") => {
            let Value::Tensor(t) = &args[0] else {
                return Err(RuntimeError::new("autograd", "autograd.track mengharapkan tensor")
                    .with_span(span));
            };
            let tracked = shared.tape.borrow_mut().track_tensor(t);
            Ok(Value::Tensor(Rc::new(tracked)))
        }
        ("autograd", "detach") => {
            let Value::Tensor(t) = &args[0] else {
                return Err(RuntimeError::new("autograd", "autograd.detach mengharapkan tensor")
                    .with_span(span));
            };
            Ok(Value::Tensor(Rc::new(t.detached())))
        }
        ("autograd", "backward") => {
            let Value::Float(_, gopt) = &args[0] else {
                return Err(RuntimeError::new("autograd", "autograd.backward mengharapkan f32")
                    .with_span(span));
            };
            let Some(gref) = *gopt else {
                return Err(RuntimeError::new(
                    "autograd",
                    "nilai loss tidak terhubung ke graf autograd (gunakan autograd.track pada parameter)",
                )
                .with_span(span));
            };
            shared
                .tape
                .borrow_mut()
                .backward_scalar(gref)
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Void)
        }
        ("autograd", "grad") => {
            let Value::Tensor(t) = &args[0] else {
                return Err(RuntimeError::new("autograd", "autograd.grad mengharapkan tensor")
                    .with_span(span));
            };
            let g = shared
                .tape
                .borrow()
                .get_tensor_grad(t)
                .map_err(|e| e.with_span(span))?;
            Ok(Value::Tensor(Rc::new(g)))
        }
        ("py", "eval") => {
            let Value::Str(expr) = &args[0] else {
                return Err(RuntimeError::new("python", "ekspresi py.eval harus str").with_span(span));
            };
            let target_ty = type_arg.ok_or_else(|| {
                RuntimeError::new("python", "target tipe py.eval tidak ditemukan").with_span(span)
            })?;
            let jval = {
                let mut slot = shared.py_bridge.borrow_mut();
                let bridge = match slot.as_mut() {
                    Some(b) => b,
                    None => slot.insert(PythonBridge::spawn().map_err(|e| e.with_span(span))?),
                };
                bridge.eval_json(expr.as_str()).map_err(|e| e.with_span(span))?
            };
            json_value_to_mora_value(&jval, &target_ty, &shared.schemas, runtime_dims, sig_dims)
                .map_err(|e| e.with_span(span))
        }
        ("py", "call") => {
            let (Value::Str(module), Value::Str(func)) = (&args[0], &args[1]) else {
                return Err(RuntimeError::new("python", "module dan func py.call harus str")
                    .with_span(span));
            };
            let target_ty = type_arg.ok_or_else(|| {
                RuntimeError::new("python", "target tipe py.call tidak ditemukan").with_span(span)
            })?;
            let py_arg = if args.len() >= 3 {
                Some(mora_value_to_json_value(&args[2]).map_err(|e| e.with_span(span))?)
            } else {
                None
            };
            let jval = {
                let mut slot = shared.py_bridge.borrow_mut();
                let bridge = match slot.as_mut() {
                    Some(b) => b,
                    None => slot.insert(PythonBridge::spawn().map_err(|e| e.with_span(span))?),
                };
                bridge
                    .call_json(module.as_str(), func.as_str(), py_arg.as_ref())
                    .map_err(|e| e.with_span(span))?
            };
            json_value_to_mora_value(&jval, &target_ty, &shared.schemas, runtime_dims, sig_dims)
                .map_err(|e| e.with_span(span))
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
        let validated =
            crate::runtime::validate_http_header_pair(ks, vs.as_str()).map_err(|e| e.with_span(span))?;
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

