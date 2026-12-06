// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::rc::Rc;

use serde_json::{json, Value as JsonValue};

use crate::diagnostic::RuntimeError;
use crate::interpreter::{
    call_user_fn, dispatch_http_workers, resolve_http_workers, SharedState,
};
use crate::runtime::{
    json_value_to_mora_value, mora_value_to_json_value, read_http_request_buffered,
    schema_to_json_schema, write_http_response_with_keep_alive,
};
use crate::span::Span;
use crate::types::Type;
use crate::value::{HttpResponse, Value};

#[derive(Debug, Clone)]
pub struct McpToolDef {
    pub name: String,
    pub description: String,
    pub handler_name: String,
    pub input_schema_name: Option<String>,
}

fn jsonrpc_result(id: JsonValue, result: JsonValue) -> JsonValue {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn jsonrpc_error(id: JsonValue, code: i64, message: impl Into<String>) -> JsonValue {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into(),
        }
    })
}

pub(crate) async fn handle_mcp_jsonrpc(
    shared: Rc<SharedState>,
    server_name: &str,
    server_version: &str,
    msg: &JsonValue,
    span: Span,
) -> Option<JsonValue> {
    let Some(obj) = msg.as_object() else {
        return Some(jsonrpc_error(
            JsonValue::Null,
            -32600,
            "Invalid Request: JSON-RPC message must be an object",
        ));
    };

    let Some(method) = obj.get("method").and_then(|v| v.as_str()) else {
        let id = obj.get("id").cloned().unwrap_or(JsonValue::Null);
        return Some(jsonrpc_error(id, -32600, "Invalid Request: missing 'method'"));
    };

    // Notifications carry no request id and must not emit a response per JSON-RPC 2.0 / MCP.
    let id_val = obj.get("id").cloned()?;
    if id_val.is_null() && method.starts_with("notifications/") {
        return None;
    }

    if obj.get("jsonrpc").and_then(|v| v.as_str()) != Some("2.0") {
        return Some(jsonrpc_error(
            id_val,
            -32600,
            "Invalid Request: 'jsonrpc' must be '2.0'",
        ));
    }

    match method {
        "initialize" => {
            let requested_proto = obj
                .get("params")
                .and_then(|p| p.get("protocolVersion"))
                .and_then(|v| v.as_str())
                .unwrap_or("2025-03-26");
            let protocol_version = match requested_proto {
                "2024-11-05" => "2024-11-05",
                _ => "2025-03-26",
            };
            Some(jsonrpc_result(
                id_val,
                json!({
                    "protocolVersion": protocol_version,
                    "capabilities": {
                        "tools": {
                            "listChanged": false
                        }
                    },
                    "serverInfo": {
                        "name": server_name,
                        "version": server_version
                    }
                }),
            ))
        }
        "ping" => Some(jsonrpc_result(id_val, json!({}))),
        "tools/list" => {
            let tools = shared.mcp_tools.borrow().clone();
            let mut entries = Vec::with_capacity(tools.len());
            for tool in tools {
                let input_schema = match tool.input_schema_name {
                    Some(ref schema_name) => {
                        match schema_to_json_schema(schema_name, &shared.schemas) {
                            Ok(s) => s,
                            Err(err) => return Some(jsonrpc_error(id_val, -32603, err.message)),
                        }
                    }
                    None => json!({
                        "type": "object",
                        "properties": {},
                        "additionalProperties": false
                    }),
                };
                entries.push(json!({
                    "name": tool.name,
                    "description": tool.description,
                    "inputSchema": input_schema,
                }));
            }
            Some(jsonrpc_result(id_val, json!({ "tools": entries })))
        }
        "tools/call" => {
            let Some(params) = obj.get("params").and_then(|p| p.as_object()) else {
                return Some(jsonrpc_error(
                    id_val,
                    -32602,
                    "Invalid params: missing 'params' object for tools/call",
                ));
            };
            let Some(tool_name) = params.get("name").and_then(|v| v.as_str()) else {
                return Some(jsonrpc_error(
                    id_val,
                    -32602,
                    "Invalid params: missing tool 'name'",
                ));
            };

            let tool_opt = shared
                .mcp_tools
                .borrow()
                .iter()
                .find(|t| t.name == tool_name)
                .cloned();
            let Some(tool) = tool_opt else {
                return Some(jsonrpc_error(
                    id_val,
                    -32602,
                    format!("Unknown tool '{}'", tool_name),
                ));
            };

            let raw_args = params
                .get("arguments")
                .filter(|v| !v.is_null())
                .cloned()
                .unwrap_or_else(|| json!({}));

            let call_args = match tool.input_schema_name {
                Some(ref schema_name) => {
                    let mut rdims = HashMap::new();
                    let sdims = HashMap::new();
                    match json_value_to_mora_value(
                        &raw_args,
                        &Type::Schema(schema_name.clone()),
                        &shared.schemas,
                        &mut rdims,
                        &sdims,
                    ) {
                        Ok(val) => vec![val],
                        Err(err) => {
                            return Some(jsonrpc_error(
                                id_val,
                                -32602,
                                format!("Invalid tool arguments for '{}': {}", tool_name, err.message),
                            ));
                        }
                    }
                }
                None => Vec::new(),
            };

            match call_user_fn(shared.clone(), &tool.handler_name, call_args, span).await {
                Ok(Value::Str(s)) => Some(jsonrpc_result(
                    id_val,
                    json!({
                        "content": [{ "type": "text", "text": s.as_str() }],
                        "isError": false
                    }),
                )),
                Ok(Value::Void) => Some(jsonrpc_result(
                    id_val,
                    json!({
                        "content": [{ "type": "text", "text": "ok" }],
                        "isError": false
                    }),
                )),
                Ok(val) => match mora_value_to_json_value(&val) {
                    Ok(jval) => {
                        let text = serde_json::to_string(&jval).unwrap_or_else(|_| "{}".to_string());
                        let mut result_obj = serde_json::Map::new();
                        result_obj.insert(
                            "content".to_string(),
                            json!([{ "type": "text", "text": text }]),
                        );
                        if jval.is_object() {
                            result_obj.insert("structuredContent".to_string(), jval);
                        }
                        result_obj.insert("isError".to_string(), json!(false));
                        Some(jsonrpc_result(id_val, JsonValue::Object(result_obj)))
                    }
                    Err(err) => Some(jsonrpc_error(id_val, -32603, err.message)),
                },
                Err(err) => Some(jsonrpc_result(
                    id_val,
                    json!({
                        "content": [{ "type": "text", "text": err.message }],
                        "isError": true
                    }),
                )),
            }
        }
        _ => Some(jsonrpc_error(
            id_val,
            -32601,
            format!("Method not found: {}", method),
        )),
    }
}

fn read_mcp_stdin_frame<R: BufRead>(reader: &mut R) -> Result<Option<String>, String> {
    loop {
        let mut line = String::new();
        let n = reader
            .read_line(&mut line)
            .map_err(|e| format!("gagal membaca stdin MCP: {}", e))?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Support optional Content-Length framing cleanly alongside official NDJSON MCP stdio.
        if let Some((hdr, val)) = trimmed.split_once(':') {
            if hdr.trim().eq_ignore_ascii_case("content-length") {
                let len = val
                    .trim()
                    .parse::<usize>()
                    .map_err(|e| format!("header Content-Length MCP tidak valid: {}", e))?;
                if len > 16 * 1024 * 1024 {
                    return Err("ukuran payload stdin MCP melebihi 16 MiB".to_string());
                }
                loop {
                    let mut blank = String::new();
                    let bn = reader
                        .read_line(&mut blank)
                        .map_err(|e| format!("gagal membaca header MCP: {}", e))?;
                    if bn == 0 {
                        return Err("EOF sebelum header Content-Length MCP selesai".to_string());
                    }
                    if blank.trim().is_empty() {
                        break;
                    }
                }
                let mut buf = vec![0u8; len];
                reader
                    .read_exact(&mut buf)
                    .map_err(|e| format!("gagal membaca body payload MCP: {}", e))?;
                let payload = String::from_utf8(buf)
                    .map_err(|_| "payload stdin MCP bukan UTF-8 valid".to_string())?;
                return Ok(Some(payload));
            }
        }
        return Ok(Some(trimmed.to_string()));
    }
}

pub(crate) async fn dispatch_mcp_jsonrpc(
    shared: Rc<SharedState>,
    body: &str,
    server_name: &str,
    server_version: &str,
    span: Span,
) -> Result<Value, RuntimeError> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Ok(Value::Str(Rc::new(
            jsonrpc_error(JsonValue::Null, -32700, "Parse error: empty JSON-RPC body").to_string(),
        )));
    }
    match serde_json::from_str::<JsonValue>(trimmed) {
        Ok(msg) => {
            let text = match handle_mcp_jsonrpc(shared, server_name, server_version, &msg, span).await {
                Some(resp) => resp.to_string(),
                None => String::new(),
            };
            Ok(Value::Str(Rc::new(text)))
        }
        Err(err) => Ok(Value::Str(Rc::new(
            jsonrpc_error(JsonValue::Null, -32700, format!("Parse error: {}", err)).to_string(),
        ))),
    }
}

pub(crate) async fn serve_mcp_stdio(
    shared: Rc<SharedState>,
    server_name: &str,
    server_version: &str,
    span: Span,
) -> Result<Value, RuntimeError> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Result<String, String>>();
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        let mut reader = stdin.lock();
        loop {
            match read_mcp_stdin_frame(&mut reader) {
                Ok(Some(payload)) => {
                    if tx.send(Ok(payload)).is_err() {
                        break;
                    }
                }
                Ok(None) => break,
                Err(msg) => {
                    let _ = tx.send(Err(msg));
                    break;
                }
            }
        }
    });

    while let Some(item) = rx.recv().await {
        let raw = item.map_err(|msg| RuntimeError::new("mcp", msg).with_span(span))?;
        if shared.client.trace {
            eprintln!("[mcp-trace] <== {}", raw);
        }
        let resp_opt = match serde_json::from_str::<JsonValue>(&raw) {
            Ok(msg) => {
                handle_mcp_jsonrpc(shared.clone(), server_name, server_version, &msg, span).await
            }
            Err(err) => Some(jsonrpc_error(
                JsonValue::Null,
                -32700,
                format!("Parse error: {}", err),
            )),
        };
        if let Some(resp) = resp_opt {
            let line = serde_json::to_string(&resp)
                .map_err(|e| RuntimeError::new("mcp", format!("gagal serialisasi JSON MCP: {}", e)).with_span(span))?;
            if shared.client.trace {
                eprintln!("[mcp-trace] ==> {}", line);
            }
            let stdout = std::io::stdout();
            let mut lock = stdout.lock();
            writeln!(lock, "{}", line)
                .and_then(|_| lock.flush())
                .map_err(|e| RuntimeError::new("mcp", format!("gagal menulis stdout MCP: {}", e)).with_span(span))?;
        }
    }

    Ok(Value::Void)
}

async fn serve_mcp_http_connection(
    shared: Rc<SharedState>,
    mut stream: tokio::net::TcpStream,
    server_name: String,
    server_version: String,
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
                let resp = match (req.method.as_str(), req.path.as_str()) {
                    ("GET", "/health") => HttpResponse {
                        status: 200,
                        content_type: "application/json".to_string(),
                        body: json!({
                            "status": "ok",
                            "server": server_name,
                            "version": server_version,
                            "tools": shared.mcp_tools.borrow().len(),
                        })
                        .to_string(),
                        headers: std::collections::BTreeMap::new(),
                    },
                    ("POST", "/mcp") | ("POST", "/") => {
                        let required_tok = std::env::var("MORA_MCP_TOKEN").unwrap_or_default();
                        if !required_tok.is_empty() {
                            let expected_auth = format!("Bearer {}", required_tok);
                            let got_auth = req
                                .headers
                                .get("authorization")
                                .map(String::as_str)
                                .unwrap_or("");
                            let ok = got_auth.len() == expected_auth.len()
                                && got_auth
                                    .as_bytes()
                                    .iter()
                                    .zip(expected_auth.as_bytes().iter())
                                    .fold(0u8, |acc, (a, b)| acc | (a ^ b))
                                    == 0;
                            if !ok {
                                let resp = HttpResponse {
                                    status: 401,
                                    content_type: "application/json".to_string(),
                                    body: r#"{"error":"unauthorized"}"#.to_string(),
                                    headers: std::collections::BTreeMap::new(),
                                };
                                if write_http_response_with_keep_alive(&mut stream, &resp, false)
                                    .await
                                    .is_err()
                                {
                                    break;
                                }
                                break;
                            }
                        }
                        if shared.client.trace {
                            eprintln!("[mcp-http] <== {} {}", req.method, req.path);
                        }
                        match serde_json::from_str::<JsonValue>(&req.body) {
                            Ok(msg) => match handle_mcp_jsonrpc(
                                shared.clone(),
                                &server_name,
                                &server_version,
                                &msg,
                                span,
                            )
                            .await
                            {
                                Some(rpc_resp) => HttpResponse {
                                    status: 200,
                                    content_type: "application/json".to_string(),
                                    body: rpc_resp.to_string(),
                                    headers: std::collections::BTreeMap::new(),
                                },
                                None => HttpResponse {
                                    status: 202,
                                    content_type: "application/json".to_string(),
                                    body: String::new(),
                                    headers: std::collections::BTreeMap::new(),
                                },
                            },
                            Err(err) => HttpResponse {
                                status: 400,
                                content_type: "application/json".to_string(),
                                body: jsonrpc_error(
                                    JsonValue::Null,
                                    -32700,
                                    format!("Parse error: {}", err),
                                )
                                .to_string(),
                                headers: std::collections::BTreeMap::new(),
                            },
                        }
                    }
                    ("GET", "/mcp") => HttpResponse {
                        status: 405,
                        content_type: "text/plain; charset=utf-8".to_string(),
                        body: "Method Not Allowed: POST JSON-RPC 2.0 payloads to /mcp".to_string(),
                        headers: std::collections::BTreeMap::new(),
                    },
                    _ => HttpResponse {
                        status: 404,
                        content_type: "text/plain; charset=utf-8".to_string(),
                        body: "Not Found".to_string(),
                        headers: std::collections::BTreeMap::new(),
                    },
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
                    content_type: "application/json".to_string(),
                    body: jsonrpc_error(JsonValue::Null, -32700, msg).to_string(),
                    headers: std::collections::BTreeMap::new(),
                };
                let _ = write_http_response_with_keep_alive(&mut stream, &resp, false).await;
                break;
            }
        }
    }
}

pub(crate) async fn serve_mcp_http(
    shared: Rc<SharedState>,
    addr: &str,
    server_name: &str,
    server_version: &str,
    workers: Option<i64>,
    span: Span,
) -> Result<Value, RuntimeError> {
    let worker_count = resolve_http_workers(workers, "mcp", span)?;
    let bind_addr = if addr.starts_with(':') {
        format!("127.0.0.1{}", addr)
    } else {
        addr.to_string()
    };
    let listener = tokio::net::TcpListener::bind(&bind_addr)
        .await
        .map_err(|e| {
            RuntimeError::new(
                "mcp",
                format!("gagal bind MCP HTTP server ke '{}': {}", bind_addr, e),
            )
            .with_span(span)
        })?;

    if worker_count > 1 {
        let sname = server_name.to_string();
        let sver = server_version.to_string();
        let tpl = shared.to_worker_template();
        dispatch_http_workers(
            listener,
            worker_count,
            tpl,
            "mora-mcp-w",
            "mcp",
            span,
            move |sh, stream| {
                Box::pin(serve_mcp_http_connection(
                    sh,
                    stream,
                    sname.clone(),
                    sver.clone(),
                    span,
                ))
            },
        )
        .await?;
        return Ok(Value::Void);
    }

    loop {
        let (stream, _) = listener.accept().await.map_err(|e| {
            RuntimeError::new("mcp", format!("gagal menerima koneksi MCP HTTP: {}", e))
                .with_span(span)
        })?;
        let sh = shared.clone();
        let sname = server_name.to_string();
        let sver = server_version.to_string();
        tokio::task::spawn_local(serve_mcp_http_connection(sh, stream, sname, sver, span));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check_source;
    use crate::interpreter::{build_shared_state, VecSink};
    use crate::runtime::RuntimeConfig;

    fn test_state(src: &str) -> Rc<SharedState> {
        let checked = check_source("mcp_unit.mr", src).expect("source should typecheck");
        let shared = build_shared_state(
            &checked,
            &RuntimeConfig { trace: false, ..Default::default() },
            Box::new(VecSink(Vec::new())),
        )
        .expect("shared state builds");
        shared.mcp_tools.borrow_mut().push(McpToolDef {
            name: "echo_note".to_string(),
            description: "Echo note payload".to_string(),
            handler_name: "echo_note".to_string(),
            input_schema_name: Some("NoteIn".to_string()),
        });
        shared.mcp_tools.borrow_mut().push(McpToolDef {
            name: "ping_tool".to_string(),
            description: "Zero arg status".to_string(),
            handler_name: "ping_tool".to_string(),
            input_schema_name: None,
        });
        shared
    }

    #[test]
    fn mcp_jsonrpc_dispatch_covers_init_list_call_and_errors() {
        let src = r#"
schema NoteIn {
    title: str
    count: i64
}
schema NoteOut {
    summary: str
    doubled: i64
}
fn echo_note(inp: NoteIn) -> NoteOut {
    if inp.count < 0 {
        assert(false, "count must be non-negative")
    }
    return NoteOut { summary: inp.title, doubled: inp.count * 2 }
}
fn ping_tool() -> str {
    return "pong"
}
fn main() {}
"#;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let local = tokio::task::LocalSet::new();
        local.block_on(&rt, async {
            let sh = test_state(src);
            let sp = Span::default();

            let init_resp = handle_mcp_jsonrpc(
                sh.clone(),
                "brain-mcp",
                "0.1.0",
                &json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "initialize",
                    "params": { "protocolVersion": "2024-11-05" }
                }),
                sp,
            )
            .await
            .unwrap();
            assert_eq!(init_resp["result"]["protocolVersion"], "2024-11-05");
            assert_eq!(init_resp["result"]["serverInfo"]["name"], "brain-mcp");

            let notif = handle_mcp_jsonrpc(
                sh.clone(),
                "brain-mcp",
                "0.1.0",
                &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
                sp,
            )
            .await;
            assert!(notif.is_none());

            let list_resp = handle_mcp_jsonrpc(
                sh.clone(),
                "brain-mcp",
                "0.1.0",
                &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
                sp,
            )
            .await
            .unwrap();
            let tools = list_resp["result"]["tools"].as_array().unwrap();
            assert_eq!(tools.len(), 2);
            assert_eq!(tools[0]["name"], "echo_note");
            assert_eq!(tools[0]["inputSchema"]["properties"]["title"]["type"], "string");
            assert_eq!(tools[0]["inputSchema"]["properties"]["count"]["type"], "integer");

            let call_ok = handle_mcp_jsonrpc(
                sh.clone(),
                "brain-mcp",
                "0.1.0",
                &json!({
                    "jsonrpc": "2.0",
                    "id": 3,
                    "method": "tools/call",
                    "params": {
                        "name": "echo_note",
                        "arguments": { "title": "mora", "count": 7 }
                    }
                }),
                sp,
            )
            .await
            .unwrap();
            assert_eq!(call_ok["result"]["isError"], false);
            assert_eq!(call_ok["result"]["structuredContent"]["summary"], "mora");
            assert_eq!(call_ok["result"]["structuredContent"]["doubled"], 14);

            let call_str = handle_mcp_jsonrpc(
                sh.clone(),
                "brain-mcp",
                "0.1.0",
                &json!({
                    "jsonrpc": "2.0",
                    "id": 4,
                    "method": "tools/call",
                    "params": { "name": "ping_tool" }
                }),
                sp,
            )
            .await
            .unwrap();
            assert_eq!(call_str["result"]["content"][0]["text"], "pong");

            let call_handler_err = handle_mcp_jsonrpc(
                sh.clone(),
                "brain-mcp",
                "0.1.0",
                &json!({
                    "jsonrpc": "2.0",
                    "id": 5,
                    "method": "tools/call",
                    "params": {
                        "name": "echo_note",
                        "arguments": { "title": "bad", "count": -1 }
                    }
                }),
                sp,
            )
            .await
            .unwrap();
            assert_eq!(call_handler_err["result"]["isError"], true);

            let call_bad_args = handle_mcp_jsonrpc(
                sh.clone(),
                "brain-mcp",
                "0.1.0",
                &json!({
                    "jsonrpc": "2.0",
                    "id": 6,
                    "method": "tools/call",
                    "params": { "name": "echo_note", "arguments": { "title": "only_title" } }
                }),
                sp,
            )
            .await
            .unwrap();
            assert_eq!(call_bad_args["error"]["code"], -32602);

            let unknown_tool = handle_mcp_jsonrpc(
                sh.clone(),
                "brain-mcp",
                "0.1.0",
                &json!({
                    "jsonrpc": "2.0",
                    "id": 7,
                    "method": "tools/call",
                    "params": { "name": "nope" }
                }),
                sp,
            )
            .await
            .unwrap();
            assert_eq!(unknown_tool["error"]["code"], -32602);

            let unknown_method = handle_mcp_jsonrpc(
                sh,
                "brain-mcp",
                "0.1.0",
                &json!({ "jsonrpc": "2.0", "id": 8, "method": "resources/list" }),
                sp,
            )
            .await
            .unwrap();
            assert_eq!(unknown_method["error"]["code"], -32601);
        });
    }
}
