// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::cell::{Cell, RefCell};
#[cfg(feature = "tls")]
use std::collections::{BTreeMap, VecDeque};
use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::Value as JsonValue;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::diagnostic::RuntimeError;
use crate::value::HttpResponse;

use super::http_wire::*;
#[cfg(feature = "tls")]
use super::sse::{GenericSseParser, SseStreamInner};
use super::sse::SseStreamHandle;
use super::{redact_secrets, RuntimeConfig};

type HttpPoolMap = HashMap<(String, u16), Vec<(TcpStream, Instant)>>;
type BoxedHttpResponseFuture<'a> =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<(u16, String), RuntimeError>> + 'a>>;

type BoxedFullHttpResponseFuture<'a> = std::pin::Pin<
    Box<dyn std::future::Future<Output = Result<HttpResponse, RuntimeError>> + 'a>,
>;

pub struct RuntimeClient {
    #[cfg(feature = "tls")]
    pub(super) http: RefCell<Option<reqwest::Client>>,
    pool: RefCell<HttpPoolMap>,
    pub(super) reused_conns: Cell<usize>,
    pub trace: bool,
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

    pub(super) fn return_pooled_stream(&self, host: String, port: u16, stream: TcpStream) {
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
    pub(super) fn reqwest_client(&self) -> Result<reqwest::Client, RuntimeError> {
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
    pub(super) fn reqwest_send_boxed<'a>(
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
    pub(super) fn reqwest_send_boxed<'a>(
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
    pub(super) async fn send_and_read_head(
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

    pub(super) async fn fast_http_request(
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

    pub(super) fn trace_req(&self, method: &str, url: &str, body: Option<&str>, api_key: Option<&str>) {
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

    pub(super) fn trace_resp(&self, status: u16, body: &str, api_key: Option<&str>) {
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

    #[allow(clippy::too_many_arguments)]
    pub async fn http_request_ex(
        &self,
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: Option<&str>,
        follow_redirects: bool,
        proxy: Option<&str>,
        timeout_ms: Option<u64>,
        ca_bundle: Option<&str>,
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

        let fut = async {
            let safe_url = redact_secrets(url, &secrets);
            let secret0 = secrets.first().map(String::as_str).unwrap_or("");

            if let Some(proxy_url) = proxy.filter(|s| !s.is_empty()) {
                if let Some((phost, pport)) = parse_socks5_proxy(proxy_url) {
                    if url.starts_with("http://") {
                        let (thost, tport, target_host_header, path_and_query) =
                            parse_plain_http_url(url).ok_or_else(|| {
                                RuntimeError::new("http", format!("URL tidak valid: {}", safe_url))
                            })?;
                        let mut stream =
                            socks5_connect(&phost, pport, &thost, tport).await?;
                        let req_buf = build_http1_request_custom(
                            &norm_method,
                            &path_and_query,
                            &target_host_header,
                            &validated_headers,
                            body,
                        );
                        stream.write_all(&req_buf).await.map_err(|e| {
                            RuntimeError::new(
                                "http",
                                redact_secrets(
                                    &format!("SOCKS5 request ke {} gagal: {}", safe_url, e),
                                    &secrets,
                                ),
                            )
                        })?;
                        let mut buf = Vec::with_capacity(4096);
                        let header_end_pos = loop {
                            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                break pos;
                            }
                            if buf.len() > MAX_FAST_HTTP_HEADER_BYTES {
                                return Err(RuntimeError::new(
                                    "http",
                                    format!("header response {} melebihi batas 64 KiB", safe_url),
                                ));
                            }
                            if buf.capacity() - buf.len() < 4096 {
                                buf.reserve(4096);
                            }
                            let n = stream.read_buf(&mut buf).await.map_err(|e| {
                                RuntimeError::new(
                                    "http",
                                    redact_secrets(
                                        &format!("gagal membaca response {}: {}", safe_url, e),
                                        &secrets,
                                    ),
                                )
                            })?;
                            if n == 0 {
                                return Err(RuntimeError::new(
                                    "http",
                                    format!("response {} terpotong sebelum header selesai", safe_url),
                                ));
                            }
                        };
                        let Some(head) =
                            parse_http1_head(&buf, header_end_pos, "http", &safe_url, secret0, false)?
                        else {
                            return Err(RuntimeError::new(
                                "http",
                                format!("respons SOCKS5 tidak valid untuk '{}'", safe_url),
                            ));
                        };
                        let (body_bytes, _clean_boundary) = read_fast_http_body(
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
                        let text = String::from_utf8(body_bytes)
                            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
                        return Ok(HttpResponse {
                            status: head.status as i64,
                            content_type: head.content_type,
                            body: text,
                            headers: head.headers,
                        });
                    }
                }
                if url.starts_with("http://") {
                    if let Some((phost, pport, _, _)) = parse_plain_http_url(proxy_url) {
                        let (_, _, target_host_header, _) = parse_plain_http_url(url)
                            .ok_or_else(|| RuntimeError::new("http", format!("URL tidak valid: {}", url)))?;
                        let req_buf = build_http1_request_custom(
                            &norm_method,
                            url,
                            &target_host_header,
                            &validated_headers,
                            body,
                        );
                        let (mut stream, reused, mut buf, header_end_pos) = self
                            .send_and_read_head(&phost, pport, &norm_method, &safe_url, &req_buf, "http", secret0)
                            .await
                            .map_err(|e| RuntimeError::new("http", redact_secrets(&e.message, &secrets)))?;
                        let Some(head) = parse_http1_head(&buf, header_end_pos, "http", &safe_url, secret0, false)? else {
                            return Err(RuntimeError::new("http", format!("respons proxy tidak valid untuk '{}'", safe_url)));
                        };
                        if reused {
                            self.reused_conns.set(self.reused_conns.get() + 1);
                        }
                        let (body_bytes, clean_boundary) =
                            read_fast_http_body(&mut stream, &mut buf, &head, &norm_method, "http", &safe_url, secret0)
                                .await
                                .map_err(|e| RuntimeError::new("http", redact_secrets(&e.message, &secrets)))?;
                        if !head.server_wants_close && clean_boundary {
                            self.return_pooled_stream(phost, pport, stream);
                        }
                        let text = String::from_utf8(body_bytes)
                            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
                        return Ok(HttpResponse {
                            status: head.status as i64,
                            content_type: head.content_type,
                            body: text,
                            headers: head.headers,
                        });
                    }
                }
                #[cfg(feature = "tls")]
                {
                    let mut builder = reqwest::Client::builder().proxy(
                        reqwest::Proxy::all(proxy_url).map_err(|e| {
                            RuntimeError::new("http", format!("proxy tidak valid '{}': {}", proxy_url, e))
                        })?,
                    );
                    if let Some(ca_path) = ca_bundle.filter(|s| !s.is_empty()) {
                        let pem = std::fs::read(ca_path).map_err(|e| {
                            RuntimeError::new("http", format!("gagal membaca ca_bundle '{}': {}", ca_path, e))
                        })?;
                        let cert = reqwest::Certificate::from_pem(&pem).map_err(|e| {
                            RuntimeError::new("http", format!("ca_bundle PEM tidak valid '{}': {}", ca_path, e))
                        })?;
                        builder = builder.add_root_certificate(cert);
                    }
                    if !follow_redirects {
                        builder = builder.redirect(reqwest::redirect::Policy::none());
                    }
                    let client = builder
                        .build()
                        .map_err(|e| RuntimeError::new("http", format!("gagal membangun client proxy: {}", e)))?;
                    let req_m = reqwest::Method::from_bytes(norm_method.as_bytes())
                        .map_err(|e| RuntimeError::new("http", format!("{}", e)))?;
                    let mut rb = client.request(req_m, url);
                    for (k, v) in &validated_headers {
                        rb = rb.header(k.as_str(), v.as_str());
                    }
                    if let Some(b) = body {
                        rb = rb.body(b.to_string());
                    }
                    let resp = rb.send().await.map_err(|e| {
                        RuntimeError::new(
                            "http",
                            format!("HTTP proxy request gagal: {}", redact_secrets(&e.to_string(), &secrets)),
                        )
                    })?;
                    let status = resp.status().as_u16() as i64;
                    let mut out_hdrs = std::collections::BTreeMap::new();
                    for (k, v) in resp.headers() {
                        if let Ok(vs) = v.to_str() {
                            out_hdrs.insert(k.as_str().to_ascii_lowercase(), vs.to_string());
                        }
                    }
                    let ct = out_hdrs.get("content-type").cloned().unwrap_or_default();
                    let rbody = resp
                        .text()
                        .await
                        .map_err(|e| RuntimeError::new("http", format!("{}", e)))?;
                    return Ok(HttpResponse {
                        status,
                        content_type: ct,
                        body: rbody,
                        headers: out_hdrs,
                    });
                }
                #[cfg(not(feature = "tls"))]
                {
                    return Err(RuntimeError::new("http", "HTTPS membutuhkan fitur 'tls'"));
                }
            }

            if let Some(ca_path) = ca_bundle.filter(|s| !s.is_empty()) {
                if url.starts_with("https://") {
                    #[cfg(feature = "tls")]
                    {
                        let pem = std::fs::read(ca_path).map_err(|e| {
                            RuntimeError::new("http", format!("gagal membaca ca_bundle '{}': {}", ca_path, e))
                        })?;
                        let cert = reqwest::Certificate::from_pem(&pem).map_err(|e| {
                            RuntimeError::new("http", format!("ca_bundle PEM tidak valid '{}': {}", ca_path, e))
                        })?;
                        let mut builder = reqwest::Client::builder().add_root_certificate(cert);
                        if !follow_redirects {
                            builder = builder.redirect(reqwest::redirect::Policy::none());
                        }
                        let client = builder
                            .build()
                            .map_err(|e| RuntimeError::new("http", format!("gagal membangun client TLS: {}", e)))?;
                        let req_m = reqwest::Method::from_bytes(norm_method.as_bytes())
                            .map_err(|e| RuntimeError::new("http", format!("{}", e)))?;
                        let mut rb = client.request(req_m, url);
                        for (k, v) in &validated_headers {
                            rb = rb.header(k.as_str(), v.as_str());
                        }
                        if let Some(b) = body {
                            rb = rb.body(b.to_string());
                        }
                        let resp = rb.send().await.map_err(|e| {
                            RuntimeError::new("http", redact_secrets(&e.to_string(), &secrets))
                        })?;
                        let status = resp.status().as_u16() as i64;
                        let mut out_hdrs = std::collections::BTreeMap::new();
                        for (k, v) in resp.headers() {
                            if let Ok(vs) = v.to_str() {
                                out_hdrs.insert(k.as_str().to_ascii_lowercase(), vs.to_string());
                            }
                        }
                        let ct = out_hdrs.get("content-type").cloned().unwrap_or_default();
                        let rbody = resp
                            .text()
                            .await
                            .map_err(|e| RuntimeError::new("http", format!("{}", e)))?;
                        return Ok(HttpResponse {
                            status,
                            content_type: ct,
                            body: rbody,
                            headers: out_hdrs,
                        });
                    }
                    #[cfg(not(feature = "tls"))]
                    {
                        let _ = ca_path;
                        return Err(RuntimeError::new("http", "HTTPS membutuhkan fitur 'tls'"));
                    }
                }
            }

            if !follow_redirects {
                if let Some(parsed) = self
                    .fast_http_request_full(&norm_method, url, &validated_headers, body, &secrets)
                    .await?
                {
                    return Ok(parsed);
                }
                #[cfg(feature = "tls")]
                {
                    let client = reqwest::Client::builder()
                        .redirect(reqwest::redirect::Policy::none())
                        .build()
                        .map_err(|e| RuntimeError::new("http", format!("{}", e)))?;
                    let req_m = reqwest::Method::from_bytes(norm_method.as_bytes())
                        .map_err(|e| RuntimeError::new("http", format!("{}", e)))?;
                    let mut rb = client.request(req_m, url);
                    for (k, v) in &validated_headers {
                        rb = rb.header(k.as_str(), v.as_str());
                    }
                    if let Some(b) = body {
                        rb = rb.body(b.to_string());
                    }
                    let resp = rb.send().await.map_err(|e| {
                        RuntimeError::new("http", redact_secrets(&e.to_string(), &secrets))
                    })?;
                    let status = resp.status().as_u16() as i64;
                    let mut out_hdrs = std::collections::BTreeMap::new();
                    for (k, v) in resp.headers() {
                        if let Ok(vs) = v.to_str() {
                            out_hdrs.insert(k.as_str().to_ascii_lowercase(), vs.to_string());
                        }
                    }
                    let ct = out_hdrs.get("content-type").cloned().unwrap_or_default();
                    let rbody = resp
                        .text()
                        .await
                        .map_err(|e| RuntimeError::new("http", format!("{}", e)))?;
                    return Ok(HttpResponse {
                        status,
                        content_type: ct,
                        body: rbody,
                        headers: out_hdrs,
                    });
                }
                #[cfg(not(feature = "tls"))]
                {
                    return Err(RuntimeError::new("http", "HTTPS membutuhkan fitur 'tls'"));
                }
            }

            self.http_request(&norm_method, url, &validated_headers, body, None).await
        };

        if let Some(ms) = timeout_ms {
            tokio::time::timeout(Duration::from_millis(ms), fut)
                .await
                .map_err(|_| RuntimeError::new("http", format!("request_ex {} timeout setelah {} ms", norm_method, ms)))?
        } else {
            fut.await
        }
    }

    pub async fn http_request_bytes(
        &self,
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: Option<&[u8]>,
    ) -> Result<(u16, Vec<u8>), RuntimeError> {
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
        if let Some((host, port, host_header, path_and_query)) = parse_plain_http_url(url) {
            let req_buf = super::http_wire::build_http1_request_bytes(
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
            let Some(head) =
                parse_http1_head(&buf, header_end_pos, "http", &safe_url, secret0, false)?
            else {
                return Err(RuntimeError::new(
                    "http",
                    format!("header HTTP tidak valid dari {}", safe_url),
                ));
            };
            if reused {
                self.reused_conns.set(self.reused_conns.get() + 1);
            }
            let (body_bytes, clean_boundary) = read_fast_http_body(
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
            if !head.server_wants_close && clean_boundary {
                self.return_pooled_stream(host, port, stream);
            }
            return Ok((head.status, body_bytes));
        }

        #[cfg(feature = "tls")]
        {
            let client = self.reqwest_client()?;
            let rm = reqwest::Method::from_bytes(norm_method.as_bytes())
                .map_err(|e| RuntimeError::new("http", format!("method tidak valid: {}", e)))?;
            let mut req = client.request(rm, url);
            for (k, v) in &validated_headers {
                req = req.header(k.as_str(), v.as_str());
            }
            if let Some(b) = body {
                req = req.body(b.to_vec());
            }
            let resp = req
                .send()
                .await
                .map_err(|e| RuntimeError::new("http", redact_secrets(&e.to_string(), &secrets)))?;
            let status = resp.status().as_u16();
            let bytes = resp
                .bytes()
                .await
                .map_err(|e| RuntimeError::new("http", redact_secrets(&e.to_string(), &secrets)))?;
            Ok((status, bytes.to_vec()))
        }
        #[cfg(not(feature = "tls"))]
        Err(RuntimeError::new(
            "http",
            format!(
                "HTTPS/TLS ('{}') tidak tersedia pada runtime slim mora-rt; gunakan http:// atau build ulang tanpa --slim",
                safe_url
            ),
        ))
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

}

fn parse_socks5_proxy(proxy_url: &str) -> Option<(String, u16)> {
    let rest = proxy_url
        .strip_prefix("socks5h://")
        .or_else(|| proxy_url.strip_prefix("socks5://"))?;
    let host_port = rest.split('/').next().unwrap_or(rest);
    if host_port.is_empty() {
        return None;
    }
    if let Some(stripped) = host_port.strip_prefix('[') {
        let end = stripped.find(']')?;
        let host = &stripped[..end];
        let after = &stripped[end + 1..];
        let port = if let Some(p) = after.strip_prefix(':') {
            p.parse::<u16>().ok()?
        } else if after.is_empty() {
            1080
        } else {
            return None;
        };
        return Some((host.to_string(), port));
    }
    if let Some((host, p)) = host_port.rsplit_once(':') {
        let port = p.parse::<u16>().ok()?;
        if host.is_empty() {
            return None;
        }
        Some((host.to_string(), port))
    } else {
        Some((host_port.to_string(), 1080))
    }
}

async fn socks5_connect(
    phost: &str,
    pport: u16,
    target_host: &str,
    target_port: u16,
) -> Result<TcpStream, RuntimeError> {
    let mut stream = TcpStream::connect((phost, pport)).await.map_err(|e| {
        RuntimeError::new("http", format!("gagal konek ke proxy SOCKS5 {}:{}: {}", phost, pport, e))
    })?;
    let _ = stream.set_nodelay(true);

    stream
        .write_all(&[0x05, 0x01, 0x00])
        .await
        .map_err(|e| RuntimeError::new("http", format!("SOCKS5 greeting gagal: {}", e)))?;
    let mut method_rep = [0u8; 2];
    stream
        .read_exact(&mut method_rep)
        .await
        .map_err(|e| RuntimeError::new("http", format!("SOCKS5 greeting reply gagal: {}", e)))?;
    if method_rep != [0x05, 0x00] {
        return Err(RuntimeError::new(
            "http",
            format!("SOCKS5 auth method ditolak ({:?})", method_rep),
        ));
    }

    let hbytes = target_host.as_bytes();
    if hbytes.len() > 255 {
        return Err(RuntimeError::new(
            "http",
            "host target SOCKS5 melebihi 255 byte",
        ));
    }
    let mut req = Vec::with_capacity(7 + hbytes.len());
    req.extend_from_slice(&[0x05, 0x01, 0x00, 0x03, hbytes.len() as u8]);
    req.extend_from_slice(hbytes);
    req.push((target_port >> 8) as u8);
    req.push((target_port & 0xff) as u8);
    stream
        .write_all(&req)
        .await
        .map_err(|e| RuntimeError::new("http", format!("SOCKS5 CONNECT gagal: {}", e)))?;

    let mut hdr = [0u8; 4];
    stream
        .read_exact(&mut hdr)
        .await
        .map_err(|e| RuntimeError::new("http", format!("SOCKS5 CONNECT reply gagal: {}", e)))?;
    if hdr[0] != 0x05 || hdr[1] != 0x00 {
        return Err(RuntimeError::new(
            "http",
            format!("SOCKS5 CONNECT ditolak dengan kode {}", hdr[1]),
        ));
    }
    match hdr[3] {
        0x01 => {
            let mut rest = [0u8; 6];
            stream.read_exact(&mut rest).await.map_err(|e| {
                RuntimeError::new("http", format!("SOCKS5 bind IPv4 gagal: {}", e))
            })?;
        }
        0x03 => {
            let mut len_b = [0u8; 1];
            stream.read_exact(&mut len_b).await.map_err(|e| {
                RuntimeError::new("http", format!("SOCKS5 bind domain len gagal: {}", e))
            })?;
            let mut rest = vec![0u8; len_b[0] as usize + 2];
            stream.read_exact(&mut rest).await.map_err(|e| {
                RuntimeError::new("http", format!("SOCKS5 bind domain gagal: {}", e))
            })?;
        }
        0x04 => {
            let mut rest = [0u8; 18];
            stream.read_exact(&mut rest).await.map_err(|e| {
                RuntimeError::new("http", format!("SOCKS5 bind IPv6 gagal: {}", e))
            })?;
        }
        other => {
            return Err(RuntimeError::new(
                "http",
                format!("SOCKS5 ATYP tidak dikenal: {}", other),
            ));
        }
    }
    Ok(stream)
}
