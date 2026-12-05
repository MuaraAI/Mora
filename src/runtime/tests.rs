// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use serde_json::{json, Value as JsonValue};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::checker::SchemaDef;
use crate::types::{Dim, Type};
use crate::value::{HttpResponse, Value};

use super::http_wire::{
    decode_chunked_body, has_proxy_env, is_sensitive_header, parse_plain_http_url,
};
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
