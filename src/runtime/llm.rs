// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value as JsonValue};
use tokio::io::AsyncReadExt;

use crate::calibrate;
use crate::checker::{EnumDef, SchemaDef};
use crate::diagnostic::RuntimeError;
use crate::tensor::Tensor;
use crate::types::Type;
use crate::value::{CalibratedValue, Value};

use super::http_wire::*;
use super::json::{
    extract_chat_content, json_value_to_mora_value, schema_to_json_schema, strip_json_code_fence,
};
use super::sse::{ChunkedStreamDecoder, SseLineParser};
use super::RuntimeClient;

impl RuntimeClient {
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

    pub(super) async fn post_llm_json(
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

    pub async fn llm_decide(
        &self,
        prompt: &str,
        target_ty: &Type,
        options: Option<&BTreeMap<String, String>>,
        schemas: &HashMap<String, SchemaDef>,
        enums: &HashMap<String, EnumDef>,
    ) -> Result<Value, RuntimeError> {
        let (base_url, api_key, default_model, _, max_retries) = self.llm_env()?;
        let url = format!("{}/chat/completions", base_url);
        let model = options
            .and_then(|o| o.get("model"))
            .filter(|s| !s.trim().is_empty())
            .cloned()
            .unwrap_or(default_model);
        let temperature = parse_decide_temperature(options)?;
        let spec = build_decide_spec(target_ty, options, schemas, enums)?;

        let mut messages = vec![json!({
            "role": "user",
            "content": prompt
        })];

        let mut last_err = String::new();
        for attempt in 0..=max_retries {
            let mut payload = json!({
                "model": model,
                "messages": messages,
                "temperature": 0.0,
                "logprobs": true,
                "top_logprobs": spec.labels.len().clamp(2, 20),
                "response_format": {
                    "type": "json_schema",
                    "json_schema": {
                        "name": spec.schema_name,
                        "strict": true,
                        "schema": spec.json_schema
                    }
                }
            });
            if let Some(max_tok) = options.and_then(|o| o.get("max_tokens")).and_then(|s| s.parse::<u64>().ok()) {
                payload["max_tokens"] = json!(max_tok);
            }

            let resp_json = self.post_llm_json(&url, &api_key, &payload).await?;
            let content = extract_chat_content(&resp_json)?;
            let candidate = strip_json_code_fence(&content);
            let logprobs_opt = extract_choice_logprobs(&resp_json, &spec.labels);

            match serde_json::from_str::<JsonValue>(candidate) {
                Ok(parsed) => {
                    match parse_calibrated_decision(
                        &parsed,
                        target_ty,
                        &spec,
                        logprobs_opt.as_deref(),
                        temperature,
                        schemas,
                    ) {
                        Ok(val) => return Ok(val),
                        Err(e) => last_err = e.message,
                    }
                }
                Err(e) => {
                    last_err = format!("output bukan JSON valid: {}", e);
                }
            }

            if attempt < max_retries {
                messages.push(json!({ "role": "assistant", "content": content }));
                messages.push(json!({
                    "role": "user",
                    "content": format!("Validasi llm.decide gagal: {}. Kembalikan HANYA JSON valid.", last_err)
                }));
            }
        }

        Err(RuntimeError::new(
            "llm",
            format!(
                "llm.decide gagal setelah {} percobaan: {}",
                max_retries + 1,
                last_err
            ),
        ))
    }

    pub async fn llm_decide_many(
        &self,
        context: &str,
        questions: &[String],
        target_ty: &Type,
        options: Option<&BTreeMap<String, String>>,
        schemas: &HashMap<String, SchemaDef>,
        enums: &HashMap<String, EnumDef>,
    ) -> Result<Value, RuntimeError> {
        if questions.is_empty() {
            return Ok(Value::List(Rc::new(Vec::new())));
        }
        let (base_url, api_key, default_model, _, max_retries) = self.llm_env()?;
        let url = format!("{}/chat/completions", base_url);
        let model = options
            .and_then(|o| o.get("model"))
            .filter(|s| !s.trim().is_empty())
            .cloned()
            .unwrap_or(default_model);
        let temperature = parse_decide_temperature(options)?;
        let spec = build_decide_spec(target_ty, options, schemas, enums)?;

        let mut prompt_buf = String::from(context);
        prompt_buf.push_str("\n\nJawab seluruh pertanyaan berikut dalam 1 pass secara berurutan (array 'decisions' berjumlah ");
        prompt_buf.push_str(&questions.len().to_string());
        prompt_buf.push_str("):\n");
        for (i, q) in questions.iter().enumerate() {
            prompt_buf.push_str(&format!("{}. {}\n", i + 1, q));
        }

        let batch_schema = json!({
            "type": "object",
            "properties": {
                "decisions": {
                    "type": "array",
                    "items": spec.json_schema
                }
            },
            "required": ["decisions"],
            "additionalProperties": false
        });

        let mut messages = vec![json!({
            "role": "user",
            "content": prompt_buf
        })];

        let mut last_err = String::new();
        for attempt in 0..=max_retries {
            let payload = json!({
                "model": model,
                "messages": messages,
                "temperature": 0.0,
                "response_format": {
                    "type": "json_schema",
                    "json_schema": {
                        "name": format!("{}_batch", spec.schema_name),
                        "strict": true,
                        "schema": batch_schema
                    }
                }
            });

            let resp_json = self.post_llm_json(&url, &api_key, &payload).await?;
            let content = extract_chat_content(&resp_json)?;
            let candidate = strip_json_code_fence(&content);

            match serde_json::from_str::<JsonValue>(candidate) {
                Ok(parsed) => {
                    if let Some(arr) = parsed.get("decisions").and_then(|v| v.as_array()) {
                        if arr.len() != questions.len() {
                            last_err = format!(
                                "jumlah decisions ({}) != jumlah pertanyaan ({})",
                                arr.len(),
                                questions.len()
                            );
                        } else {
                            let mut out = Vec::with_capacity(arr.len());
                            let mut ok = true;
                            for item in arr {
                                match parse_calibrated_decision(
                                    item,
                                    target_ty,
                                    &spec,
                                    None,
                                    temperature,
                                    schemas,
                                ) {
                                    Ok(v) => out.push(v),
                                    Err(e) => {
                                        last_err = e.message;
                                        ok = false;
                                        break;
                                    }
                                }
                            }
                            if ok {
                                return Ok(Value::List(Rc::new(out)));
                            }
                        }
                    } else {
                        last_err = "response tidak memiliki array 'decisions'".to_string();
                    }
                }
                Err(e) => last_err = format!("output bukan JSON valid: {}", e),
            }

            if attempt < max_retries {
                messages.push(json!({ "role": "assistant", "content": content }));
                messages.push(json!({
                    "role": "user",
                    "content": format!("Validasi llm.decide_many gagal: {}. Kembalikan HANYA JSON valid dengan {} item.", last_err, questions.len())
                }));
            }
        }

        Err(RuntimeError::new(
            "llm",
            format!(
                "llm.decide_many gagal setelah {} percobaan: {}",
                max_retries + 1,
                last_err
            ),
        ))
    }
}

struct DecideSpec {
    schema_name: String,
    json_schema: JsonValue,
    labels: Vec<String>,
    score_min: Option<f64>,
    score_max: Option<f64>,
}

fn parse_decide_temperature(
    options: Option<&BTreeMap<String, String>>,
) -> Result<f64, RuntimeError> {
    let Some(raw) = options.and_then(|o| o.get("temperature")) else {
        return Ok(1.0);
    };
    let t = raw.trim().parse::<f64>().map_err(|_| {
        RuntimeError::new("llm", format!("opsi 'temperature' tidak valid: '{}'", raw))
    })?;
    if !t.is_finite() || t <= 0.0 {
        return Err(RuntimeError::new(
            "llm",
            "opsi 'temperature' pada llm.decide harus finite dan > 0",
        ));
    }
    Ok(t)
}

fn parse_opt_f64(
    options: Option<&BTreeMap<String, String>>,
    key: &str,
) -> Result<Option<f64>, RuntimeError> {
    let Some(raw) = options.and_then(|o| o.get(key)) else {
        return Ok(None);
    };
    let v = raw.trim().parse::<f64>().map_err(|_| {
        RuntimeError::new("llm", format!("opsi '{}' tidak valid: '{}'", key, raw))
    })?;
    if !v.is_finite() {
        return Err(RuntimeError::new(
            "llm",
            format!("opsi '{}' harus finite", key),
        ));
    }
    Ok(Some(v))
}

fn build_decide_spec(
    target_ty: &Type,
    options: Option<&BTreeMap<String, String>>,
    schemas: &HashMap<String, SchemaDef>,
    enums: &HashMap<String, EnumDef>,
) -> Result<DecideSpec, RuntimeError> {
    match target_ty {
        Type::Enum(enum_name) => {
            let def = enums.get(enum_name).ok_or_else(|| {
                RuntimeError::new("llm", format!("enum '{}' tidak ditemukan", enum_name))
            })?;
            if def.variants.is_empty() {
                return Err(RuntimeError::new(
                    "llm",
                    format!("enum '{}' tidak memiliki varian", enum_name),
                ));
            }
            let mut labels = Vec::with_capacity(def.variants.len());
            for (vname, fields) in &def.variants {
                if !fields.is_empty() {
                    return Err(RuntimeError::new(
                        "llm",
                        format!(
                            "llm.decide hanya mendukung unit-variant enum; '{}' memiliki field",
                            vname
                        ),
                    ));
                }
                labels.push(vname.clone());
            }
            let json_schema = json!({
                "type": "object",
                "properties": {
                    "choice": { "type": "string", "enum": labels },
                    "confidence": { "type": "number", "minimum": 0.0, "maximum": 1.0 }
                },
                "required": ["choice", "confidence"],
                "additionalProperties": false
            });
            Ok(DecideSpec {
                schema_name: enum_name.clone(),
                json_schema,
                labels,
                score_min: None,
                score_max: None,
            })
        }
        Type::Bool => {
            let json_schema = json!({
                "type": "object",
                "properties": {
                    "value": { "type": "boolean" },
                    "confidence": { "type": "number", "minimum": 0.0, "maximum": 1.0 }
                },
                "required": ["value", "confidence"],
                "additionalProperties": false
            });
            Ok(DecideSpec {
                schema_name: "BoolDecision".to_string(),
                json_schema,
                labels: vec!["true".to_string(), "false".to_string()],
                score_min: None,
                score_max: None,
            })
        }
        Type::F64 | Type::F32 | Type::I64 => {
            let score_min = parse_opt_f64(options, "min")?;
            let score_max = parse_opt_f64(options, "max")?;
            let mut score_prop = json!({ "type": "number" });
            if let Some(mn) = score_min {
                score_prop["minimum"] = json!(mn);
            }
            if let Some(mx) = score_max {
                score_prop["maximum"] = json!(mx);
            }
            let json_schema = json!({
                "type": "object",
                "properties": {
                    "score": score_prop,
                    "confidence": { "type": "number", "minimum": 0.0, "maximum": 1.0 }
                },
                "required": ["score", "confidence"],
                "additionalProperties": false
            });
            Ok(DecideSpec {
                schema_name: "ScoreDecision".to_string(),
                json_schema,
                labels: vec!["score".to_string(), "residual".to_string()],
                score_min,
                score_max,
            })
        }
        Type::Schema(schema_name) => {
            let inner_schema = schema_to_json_schema(schema_name, schemas)?;
            Ok(DecideSpec {
                schema_name: schema_name.clone(),
                json_schema: inner_schema,
                labels: vec![schema_name.clone()],
                score_min: None,
                score_max: None,
            })
        }
        other => Err(RuntimeError::new(
            "llm",
            format!("target tipe llm.decide tidak didukung: {}", other),
        )),
    }
}

fn extract_choice_logprobs(resp_json: &JsonValue, labels: &[String]) -> Option<Vec<f64>> {
    let content = resp_json
        .get("choices")?
        .get(0)?
        .get("logprobs")?
        .get("content")?
        .as_array()?;

    for tok_entry in content {
        let Some(top) = tok_entry.get("top_logprobs").and_then(|v| v.as_array()) else {
            continue;
        };
        let mut matched: Vec<Option<f64>> = vec![None; labels.len()];
        let mut hits = 0usize;
        for cand in top {
            let Some(tok) = cand.get("token").and_then(|v| v.as_str()) else {
                continue;
            };
            let Some(lp) = cand.get("logprob").and_then(|v| v.as_f64()) else {
                continue;
            };
            let norm = tok.trim().trim_matches('"').to_ascii_lowercase();
            if norm.is_empty() {
                continue;
            }
            for (idx, lbl) in labels.iter().enumerate() {
                let lbl_low = lbl.to_ascii_lowercase();
                if (norm == lbl_low || lbl_low.starts_with(&norm)) && matched[idx].is_none() {
                    matched[idx] = Some(lp);
                    hits += 1;
                }
            }
        }
        if hits >= 1 && matched.iter().filter(|m| m.is_some()).count() >= 1 && hits == labels.len().min(hits) && (labels.len() <= 1 || hits >= 2) {
            let min_lp = matched
                .iter()
                .flatten()
                .copied()
                .fold(f64::INFINITY, f64::min);
            let fallback = if min_lp.is_finite() { min_lp - 4.0 } else { -10.0 };
            return Some(matched.into_iter().map(|m| m.unwrap_or(fallback)).collect());
        }
    }
    None
}

type CalibratedDistribution = (Vec<(String, f64)>, Vec<f64>, f64);

fn build_calibrated_distribution(
    labels: &[String],
    chosen_idx: usize,
    parsed: &JsonValue,
    logprobs_opt: Option<&[f64]>,
    temperature: f64,
) -> Result<CalibratedDistribution, RuntimeError> {
    let (logits, probs) = if let Some(lps) = logprobs_opt {
        let logits = lps.to_vec();
        let probs = calibrate::softmax(&logits, temperature)
            .map_err(|e| RuntimeError::new("llm", e))?;
        (logits, probs)
    } else if let Some(prob_obj) = parsed.get("probs").and_then(|v| v.as_object()) {
        let mut raw_p = Vec::with_capacity(labels.len());
        let mut sum = 0.0_f64;
        for lbl in labels {
            let p = prob_obj
                .get(lbl)
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0)
                .clamp(0.0, 1.0);
            sum += p;
            raw_p.push(p);
        }
        if sum > 0.0 {
            for p in &mut raw_p {
                *p /= sum;
            }
        } else {
            let u = 1.0 / (labels.len().max(1) as f64);
            raw_p.fill(u);
        }
        let logits: Vec<f64> = raw_p.iter().map(|&p| p.max(1e-9).ln()).collect();
        let probs = if (temperature - 1.0).abs() > 1e-9 {
            calibrate::softmax(&logits, temperature).map_err(|e| RuntimeError::new("llm", e))?
        } else {
            raw_p
        };
        (logits, probs)
    } else {
        let conf = parsed
            .get("confidence")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.9)
            .clamp(0.0, 1.0);
        let k = labels.len().max(1);
        let mut raw_p = vec![0.0_f64; k];
        if k == 1 {
            raw_p[0] = conf;
        } else {
            let rem = (1.0 - conf) / ((k - 1) as f64);
            for (i, slot) in raw_p.iter_mut().enumerate() {
                *slot = if i == chosen_idx { conf } else { rem };
            }
        }
        let logits: Vec<f64> = raw_p.iter().map(|&p| p.max(1e-9).ln()).collect();
        let probs = if (temperature - 1.0).abs() > 1e-9 {
            calibrate::softmax(&logits, temperature).map_err(|e| RuntimeError::new("llm", e))?
        } else {
            raw_p
        };
        (logits, probs)
    };

    let mut pairs = Vec::with_capacity(labels.len());
    for (i, lbl) in labels.iter().enumerate() {
        pairs.push((lbl.clone(), probs.get(i).copied().unwrap_or(0.0)));
    }
    let confidence = pairs
        .get(chosen_idx)
        .map(|(_, p)| *p)
        .unwrap_or_else(|| probs.iter().copied().fold(0.0_f64, f64::max));

    Ok((pairs, logits, confidence))
}

fn parse_calibrated_decision(
    parsed: &JsonValue,
    target_ty: &Type,
    spec: &DecideSpec,
    logprobs_opt: Option<&[f64]>,
    temperature: f64,
    schemas: &HashMap<String, SchemaDef>,
) -> Result<Value, RuntimeError> {
    match target_ty {
        Type::Enum(enum_name) => {
            let choice_str = parsed
                .get("choice")
                .and_then(|v| v.as_str())
                .ok_or_else(|| RuntimeError::new("llm", "field 'choice' harus string"))?;
            let chosen_idx = spec
                .labels
                .iter()
                .position(|l| l == choice_str)
                .ok_or_else(|| {
                    RuntimeError::new(
                        "llm",
                        format!(
                            "pilihan '{}' bukan varian dari enum '{}'",
                            choice_str, enum_name
                        ),
                    )
                })?;
            let (probs, logits, confidence) = build_calibrated_distribution(
                &spec.labels,
                chosen_idx,
                parsed,
                logprobs_opt,
                temperature,
            )?;
            let best_idx = if logprobs_opt.is_some() {
                probs
                    .iter()
                    .enumerate()
                    .max_by(|a, b| a.1 .1.partial_cmp(&b.1 .1).unwrap_or(std::cmp::Ordering::Equal))
                    .map(|(i, _)| i)
                    .unwrap_or(chosen_idx)
            } else {
                chosen_idx
            };
            let best_variant = spec.labels[best_idx].clone();
            let best_conf = probs[best_idx].1;
            Ok(Value::Calibrated(Rc::new(CalibratedValue {
                value: Value::Enum {
                    enum_name: enum_name.clone(),
                    variant: best_variant,
                    fields: Rc::new(Vec::new()),
                },
                confidence: best_conf.max(confidence.min(1.0)),
                probs,
                logits,
                temperature,
            })))
        }
        Type::Bool => {
            let val = parsed
                .get("value")
                .and_then(|v| v.as_bool())
                .ok_or_else(|| RuntimeError::new("llm", "field 'value' harus boolean"))?;
            let chosen_idx = if val { 0 } else { 1 };
            let (probs, logits, confidence) = build_calibrated_distribution(
                &spec.labels,
                chosen_idx,
                parsed,
                logprobs_opt,
                temperature,
            )?;
            Ok(Value::Calibrated(Rc::new(CalibratedValue {
                value: Value::Bool(val),
                confidence,
                probs,
                logits,
                temperature,
            })))
        }
        Type::F64 | Type::F32 | Type::I64 => {
            let mut score = parsed
                .get("score")
                .and_then(|v| v.as_f64())
                .ok_or_else(|| RuntimeError::new("llm", "field 'score' harus number"))?;
            if let Some(mn) = spec.score_min {
                score = score.max(mn);
            }
            if let Some(mx) = spec.score_max {
                score = score.min(mx);
            }
            let (probs, logits, confidence) = build_calibrated_distribution(
                &spec.labels,
                0,
                parsed,
                logprobs_opt,
                temperature,
            )?;
            let val = match target_ty {
                Type::F64 => Value::F64(score),
                Type::F32 => Value::float(score as f32),
                Type::I64 => Value::Int(score.round() as i64),
                _ => unreachable!(),
            };
            Ok(Value::Calibrated(Rc::new(CalibratedValue {
                value: val,
                confidence,
                probs,
                logits,
                temperature,
            })))
        }
        Type::Schema(schema_name) => {
            let mut dummy_dims = HashMap::new();
            let val = json_value_to_mora_value(
                parsed,
                &Type::Schema(schema_name.clone()),
                schemas,
                &mut dummy_dims,
                &HashMap::new(),
            )?;
            let conf = parsed
                .get("confidence")
                .and_then(|v| v.as_f64())
                .unwrap_or(1.0)
                .clamp(0.0, 1.0);
            Ok(Value::Calibrated(Rc::new(CalibratedValue {
                value: val,
                confidence: conf,
                probs: vec![(schema_name.clone(), conf)],
                logits: vec![conf.max(1e-9).ln()],
                temperature,
            })))
        }
        _ => Err(RuntimeError::new("llm", "target llm.decide tidak valid")),
    }
}
