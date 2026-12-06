// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use tokio::io::AsyncWriteExt;
use tokio::task::LocalSet;

use crate::diagnostic::RuntimeError;
use crate::runtime::{
    http_status_reason, read_http_request_buffered, write_http_response_with_keep_alive,
};
use crate::span::Span;
use crate::value::{ChanHandle, HttpResponse, Value};

thread_local! {
    static SSE_RESP_STREAMS: RefCell<(u64, HashMap<u64, ChanHandle>)> =
        RefCell::new((1, HashMap::new()));
}

pub(crate) fn register_sse_response_stream(ch: ChanHandle) -> u64 {
    SSE_RESP_STREAMS.with(|cell| {
        let mut guard = cell.borrow_mut();
        let id = guard.0;
        guard.0 = guard.0.wrapping_add(1).max(1);
        guard.1.insert(id, ch);
        id
    })
}

fn take_sse_response_stream(id: u64) -> Option<ChanHandle> {
    SSE_RESP_STREAMS.with(|cell| cell.borrow_mut().1.remove(&id))
}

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
                let mut resp = match call_user_fn(shared.clone(), &handler_name, vec![req_val], span)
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
                if let Some(sid_str) = resp.headers.remove("__mora_sse_stream_id") {
                    if let Some(ch) = sid_str
                        .parse::<u64>()
                        .ok()
                        .and_then(take_sse_response_stream)
                    {
                        let mut head = format!(
                            "HTTP/1.1 {} {}\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\nTransfer-Encoding: chunked\r\n",
                            resp.status,
                            http_status_reason(resp.status)
                        );
                        for (k, v) in &resp.headers {
                            let kl = k.to_ascii_lowercase();
                            if matches!(
                                kl.as_str(),
                                "content-length"
                                    | "transfer-encoding"
                                    | "connection"
                                    | "content-type"
                                    | "cache-control"
                            ) {
                                continue;
                            }
                            if !k.bytes().any(|b| matches!(b, b'\r' | b'\n'))
                                && !v.bytes().any(|b| matches!(b, b'\r' | b'\n'))
                            {
                                head.push_str(k);
                                head.push_str(": ");
                                head.push_str(v);
                                head.push_str("\r\n");
                            }
                        }
                        head.push_str("\r\n");
                        if stream.write_all(head.as_bytes()).await.is_err()
                            || stream.flush().await.is_err()
                        {
                            ch.state.borrow_mut().closed = true;
                            ch.recv_notify.notify_waiters();
                            ch.send_notify.notify_waiters();
                            break;
                        }
                        while let Some(ev_val) = super::calls::chan_recv_wait(&ch).await {
                            let Value::Map(ev_map) = ev_val else {
                                continue;
                            };
                            let mut frame = String::new();
                            if let Some(Value::Str(ev)) = ev_map.get(&crate::value::MapKey::Str("event".to_string())) {
                                if !ev.is_empty() {
                                    frame.push_str("event: ");
                                    frame.push_str(&ev.replace(['\r', '\n'], ""));
                                    frame.push('\n');
                                }
                            }
                            if let Some(Value::Str(idv)) = ev_map.get(&crate::value::MapKey::Str("id".to_string())) {
                                if !idv.is_empty() {
                                    frame.push_str("id: ");
                                    frame.push_str(&idv.replace(['\r', '\n'], ""));
                                    frame.push('\n');
                                }
                            }
                            let data_str = match ev_map.get(&crate::value::MapKey::Str("data".to_string())) {
                                Some(Value::Str(d)) => d.as_str(),
                                _ => "",
                            };
                            for line in data_str.split('\n') {
                                frame.push_str("data: ");
                                frame.push_str(line.strip_suffix('\r').unwrap_or(line));
                                frame.push('\n');
                            }
                            frame.push('\n');
                            let chunk = format!("{:x}\r\n{}\r\n", frame.len(), frame);
                            if stream.write_all(chunk.as_bytes()).await.is_err()
                                || stream.flush().await.is_err()
                            {
                                ch.state.borrow_mut().closed = true;
                                ch.recv_notify.notify_waiters();
                                ch.send_notify.notify_waiters();
                                break;
                            }
                        }
                        let _ = stream.write_all(b"0\r\n\r\n").await;
                        let _ = stream.flush().await;
                        break;
                    }
                }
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

