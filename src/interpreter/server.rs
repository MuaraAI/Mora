// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::rc::Rc;

use tokio::task::LocalSet;

use crate::diagnostic::RuntimeError;
use crate::runtime::{read_http_request_buffered, write_http_response_with_keep_alive};
use crate::span::Span;
use crate::value::{HttpResponse, Value};

use super::{call_user_fn, BoxFut, SharedState, WorkerTemplate};

pub(crate) fn resolve_http_workers(
    explicit: Option<i64>,
    err_kind: &'static str,
    span: Span,
) -> Result<usize, RuntimeError> {
    let raw = match explicit {
        Some(w) => w,
        None => match std::env::var("MORA_HTTP_WORKERS") {
            Ok(s) if !s.trim().is_empty() => s.trim().parse::<i64>().map_err(|_| {
                RuntimeError::new(
                    err_kind,
                    format!("MORA_HTTP_WORKERS tidak valid: '{}'", s.trim()),
                )
                .with_span(span)
            })?,
            _ => 1,
        },
    };
    if raw <= 0 {
        return Err(RuntimeError::new(
            err_kind,
            format!("jumlah HTTP worker harus >= 1, ditemukan {}", raw),
        )
        .with_span(span));
    }
    Ok((raw as usize).min(32))
}

pub(crate) async fn dispatch_http_workers<F>(
    listener: tokio::net::TcpListener,
    workers: usize,
    tpl: WorkerTemplate,
    thread_prefix: &'static str,
    err_kind: &'static str,
    span: Span,
    handle_conn: F,
) -> Result<(), RuntimeError>
where
    F: Fn(Rc<SharedState>, tokio::net::TcpStream) -> BoxFut<'static, ()> + Clone + Send + 'static,
{
    let mut txs = Vec::with_capacity(workers);
    for idx in 0..workers {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<std::net::TcpStream>();
        let worker_tpl = tpl.clone();
        let handler_fn = handle_conn.clone();
        std::thread::Builder::new()
            .name(format!("{}{}", thread_prefix, idx))
            .spawn(move || {
                let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                let local = LocalSet::new();
                local.block_on(&rt, async move {
                    let Ok(worker_shared) = SharedState::from_worker_template(&worker_tpl) else {
                        return;
                    };
                    while let Some(std_stream) = rx.recv().await {
                        let _ = std_stream.set_nonblocking(true);
                        if let Ok(stream) = tokio::net::TcpStream::from_std(std_stream) {
                            let sh = worker_shared.clone();
                            tokio::task::spawn_local(handler_fn(sh, stream));
                        }
                    }
                });
            })
            .map_err(|e| {
                RuntimeError::new(err_kind, format!("gagal membuat worker thread HTTP: {}", e))
                    .with_span(span)
            })?;
        txs.push(tx);
    }

    let mut next_worker = 0usize;
    loop {
        let (stream, _) = listener.accept().await.map_err(|e| {
            RuntimeError::new(err_kind, format!("gagal menerima koneksi HTTP: {}", e))
                .with_span(span)
        })?;
        let std_stream = stream.into_std().map_err(|e| {
            RuntimeError::new(err_kind, format!("gagal mengonversi socket HTTP: {}", e))
                .with_span(span)
        })?;
        let _ = txs[next_worker].send(std_stream);
        next_worker = (next_worker + 1) % workers;
    }
}

async fn serve_http_connection(
    shared: Rc<SharedState>,
    mut stream: tokio::net::TcpStream,
    handler_name: String,
    span: Span,
) {
    let mut pending = Vec::with_capacity(2048);
    for _ in 0..1000usize {
        let req_res = match tokio::time::timeout(
            std::time::Duration::from_secs(30),
            read_http_request_buffered(&mut stream, &mut pending),
        )
        .await
        {
            Ok(res) => res,
            Err(_) => break,
        };
        match req_res {
            Ok(Some((req, keep_alive))) => {
                if shared.client.trace {
                    eprintln!(
                        "[trace] <== {} {} (query={:?})",
                        req.method, req.path, req.query
                    );
                }
                let req_val = Value::Request(Rc::new(req));
                let resp = match call_user_fn(shared.clone(), &handler_name, vec![req_val], span)
                    .await
                {
                    Ok(Value::Response(resp)) => {
                        if shared.client.trace {
                            eprintln!("[trace] ==> HTTP {}", resp.status);
                        }
                        (*resp).clone()
                    }
                    Ok(other) => HttpResponse {
                        status: 500,
                        content_type: "text/plain; charset=utf-8".to_string(),
                        body: format!("handler mengembalikan nilai non-Response: {}", other),
                        headers: std::collections::BTreeMap::new(),
                    },
                    Err(err) => {
                        eprintln!("[http.serve error] {}", err.message);
                        HttpResponse {
                            status: 500,
                            content_type: "text/plain; charset=utf-8".to_string(),
                            body: format!("Internal Server Error: {}", err.message),
                            headers: std::collections::BTreeMap::new(),
                        }
                    }
                };
                if write_http_response_with_keep_alive(&mut stream, &resp, keep_alive)
                    .await
                    .is_err()
                {
                    break;
                }
                if !keep_alive {
                    break;
                }
            }
            Ok(None) => break,
            Err(msg) => {
                let resp = HttpResponse {
                    status: 400,
                    content_type: "text/plain; charset=utf-8".to_string(),
                    body: format!("Bad Request: {}", msg),
                    headers: std::collections::BTreeMap::new(),
                };
                let _ = write_http_response_with_keep_alive(&mut stream, &resp, false).await;
                break;
            }
        }
    }
}

pub(super) async fn serve_http(
    shared: Rc<SharedState>,
    addr: &str,
    handler_name: &str,
    workers: Option<i64>,
    span: Span,
) -> Result<Value, RuntimeError> {
    let worker_count = resolve_http_workers(workers, "http", span)?;
    let bind_addr = if addr.starts_with(':') {
        format!("0.0.0.0{}", addr)
    } else {
        addr.to_string()
    };
    let listener = tokio::net::TcpListener::bind(&bind_addr)
        .await
        .map_err(|e| {
            RuntimeError::new(
                "http",
                format!("gagal bind HTTP server ke '{}': {}", bind_addr, e),
            )
            .with_span(span)
        })?;

    if worker_count > 1 {
        let h_name = handler_name.to_string();
        let tpl = shared.to_worker_template();
        dispatch_http_workers(
            listener,
            worker_count,
            tpl,
            "mora-http-w",
            "http",
            span,
            move |sh, stream| {
                let h = h_name.clone();
                Box::pin(serve_http_connection(sh, stream, h, span))
            },
        )
        .await?;
        return Ok(Value::Void);
    }

    loop {
        let (stream, _) = listener.accept().await.map_err(|e| {
            RuntimeError::new("http", format!("gagal menerima koneksi HTTP: {}", e))
                .with_span(span)
        })?;
        let sh = shared.clone();
        let h_name = handler_name.to_string();
        tokio::task::spawn_local(serve_http_connection(sh, stream, h_name, span));
    }
}

