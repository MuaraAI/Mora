// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::cmp::Ordering;
use std::io::{BufRead, BufReader, Write};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Deserialize)]
struct SaveNoteInput {
    id: String,
    title: String,
    body: String,
    tags: String,
}

#[derive(Serialize)]
struct SaveNoteResult {
    saved_id: String,
    total_notes: usize,
}

#[derive(Deserialize)]
struct SearchInput {
    query: String,
    k: usize,
}

#[derive(Serialize)]
struct SearchHit {
    id: String,
    title: String,
    tags: String,
    score: f32,
}

#[derive(Serialize)]
struct SearchResult {
    hits: Vec<SearchHit>,
    top_title: String,
}

fn db_path() -> String {
    std::env::var("MORA_BRAIN_DB")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "./second_brain.db".to_string())
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn bit(lower: &str, word: &str) -> f32 {
    if lower.contains(word) {
        1.0
    } else {
        0.0
    }
}

fn embed_local(text: &str) -> [f32; 8] {
    let lo = text.to_lowercase();
    [
        bit(&lo, "mora") + bit(&lo, "rust") + bit(&lo, "compiler"),
        bit(&lo, "sqlite") + bit(&lo, "database") + bit(&lo, "db") + bit(&lo, "vector"),
        bit(&lo, "mcp") + bit(&lo, "server") + bit(&lo, "stdio") + bit(&lo, "http"),
        bit(&lo, "agent") + bit(&lo, "llm") + bit(&lo, "rag"),
        bit(&lo, "tensor") + bit(&lo, "simd") + bit(&lo, "matmul"),
        bit(&lo, "deploy") + bit(&lo, "linux") + bit(&lo, "binary"),
        bit(&lo, "note") + bit(&lo, "brain") + bit(&lo, "memory") + bit(&lo, "search"),
        0.05,
    ]
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let mut dot = 0.0f32;
    let mut na = 0.0f32;
    let mut nb = 0.0f32;
    for (x, y) in a.iter().zip(b.iter()) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    let denom = na.sqrt() * nb.sqrt();
    if denom == 0.0 {
        0.0
    } else {
        dot / denom
    }
}

fn encode_f32s(vec: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vec.len() * 4);
    for &f in vec {
        bytes.extend_from_slice(&f.to_le_bytes());
    }
    bytes
}

fn decode_f32s(blob: &[u8]) -> Vec<f32> {
    let mut out = Vec::with_capacity(blob.len() / 4);
    for chunk in blob.chunks_exact(4) {
        out.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    out
}

fn save_note(conn: &Connection, input: SaveNoteInput) -> Result<SaveNoteResult, String> {
    conn.execute(
        "INSERT OR REPLACE INTO notes (id, title, body, tags, created_ms) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![input.id, input.title, input.body, input.tags, now_ms()],
    )
    .map_err(|e| e.to_string())?;
    let vec = embed_local(&format!("{} {} {}", input.title, input.body, input.tags));
    let blob = encode_f32s(&vec);
    conn.execute(
        "INSERT OR REPLACE INTO note_vecs (key, dim, vec) VALUES (?1, ?2, ?3)",
        params![input.id, 8i64, blob],
    )
    .map_err(|e| e.to_string())?;
    let total_notes: i64 = conn
        .query_row("SELECT COUNT(*) FROM note_vecs", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    Ok(SaveNoteResult {
        saved_id: input.id,
        total_notes: total_notes as usize,
    })
}

fn search_notes(conn: &Connection, input: SearchInput) -> Result<SearchResult, String> {
    let mut stmt = conn
        .prepare("SELECT key, vec FROM note_vecs ORDER BY rowid ASC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            let key: String = r.get(0)?;
            let blob: Vec<u8> = r.get(1)?;
            Ok((key, blob))
        })
        .map_err(|e| e.to_string())?;
    let q = embed_local(&input.query);
    let mut scored: Vec<(usize, String, f32)> = Vec::new();
    for (idx, row) in rows.enumerate() {
        let (key, blob) = row.map_err(|e| e.to_string())?;
        let v = decode_f32s(&blob);
        scored.push((idx, key, cosine(&v, &q)));
    }
    if scored.is_empty() || input.k == 0 {
        return Ok(SearchResult {
            hits: Vec::new(),
            top_title: String::new(),
        });
    }
    scored.sort_by(|a, b| {
        let cmp = b.2.total_cmp(&a.2);
        if cmp == Ordering::Equal {
            a.0.cmp(&b.0)
        } else {
            cmp
        }
    });
    let mut hits = Vec::new();
    let mut qstmt = conn
        .prepare("SELECT id, title, tags FROM notes WHERE id = ?1")
        .map_err(|e| e.to_string())?;
    for (_, key, score) in scored.into_iter().take(input.k) {
        let mut found = qstmt
            .query_map(params![key], |r| {
                Ok(SearchHit {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    tags: r.get(2)?,
                    score,
                })
            })
            .map_err(|e| e.to_string())?;
        if let Some(hit) = found.next() {
            hits.push(hit.map_err(|e| e.to_string())?);
        }
    }
    let top_title = hits.first().map(|h| h.title.clone()).unwrap_or_default();
    Ok(SearchResult { hits, top_title })
}

fn schema_save_note() -> Value {
    json!({
        "type": "object",
        "properties": {
            "id": { "type": "string" },
            "title": { "type": "string" },
            "body": { "type": "string" },
            "tags": { "type": "string" }
        },
        "required": ["id", "title", "body", "tags"],
        "additionalProperties": false
    })
}

fn schema_search_notes() -> Value {
    json!({
        "type": "object",
        "properties": {
            "query": { "type": "string" },
            "k": { "type": "integer" }
        },
        "required": ["query", "k"],
        "additionalProperties": false
    })
}

fn main() {
    let conn = Connection::open(db_path()).expect("open sqlite");
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA synchronous=NORMAL;
         CREATE TABLE IF NOT EXISTS notes (id TEXT PRIMARY KEY, title TEXT NOT NULL, body TEXT NOT NULL, tags TEXT NOT NULL, created_ms INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS note_vecs (key TEXT PRIMARY KEY, dim INTEGER NOT NULL, vec BLOB NOT NULL);",
    )
    .expect("init schema");

    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut out = stdout.lock();
    let mut line = String::new();

    loop {
        line.clear();
        let n = reader.read_line(&mut line).expect("read stdin");
        if n == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err = json!({ "jsonrpc": "2.0", "id": Value::Null, "error": { "code": -32700, "message": e.to_string() } });
                writeln!(out, "{}", err).unwrap();
                out.flush().unwrap();
                continue;
            }
        };
        let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
        let Some(id_val) = msg.get("id").cloned() else {
            continue;
        };
        if id_val.is_null() && method.starts_with("notifications/") {
            continue;
        }
        let resp = match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id_val,
                "result": {
                    "protocolVersion": "2025-03-26",
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": { "name": "mora-second-brain", "version": "0.1.0" }
                }
            }),
            "ping" => json!({ "jsonrpc": "2.0", "id": id_val, "result": {} }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id_val,
                "result": {
                    "tools": [
                        {
                            "name": "save_note",
                            "description": "Save or update a note and its vector embedding in SQLite",
                            "inputSchema": schema_save_note()
                        },
                        {
                            "name": "search_notes",
                            "description": "Rank stored notes using cosine similarity and Top-K retrieval",
                            "inputSchema": schema_search_notes()
                        }
                    ]
                }
            }),
            "tools/call" => {
                let params = msg.get("params").and_then(|p| p.as_object());
                let name = params
                    .and_then(|p| p.get("name"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let args = params
                    .and_then(|p| p.get("arguments"))
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                match name {
                    "save_note" => match serde_json::from_value::<SaveNoteInput>(args)
                        .map_err(|e| e.to_string())
                        .and_then(|inp| save_note(&conn, inp))
                    {
                        Ok(res) => {
                            let j = serde_json::to_value(&res).unwrap();
                            json!({
                                "jsonrpc": "2.0",
                                "id": id_val,
                                "result": {
                                    "content": [{ "type": "text", "text": j.to_string() }],
                                    "structuredContent": j,
                                    "isError": false
                                }
                            })
                        }
                        Err(e) => json!({
                            "jsonrpc": "2.0",
                            "id": id_val,
                            "result": {
                                "content": [{ "type": "text", "text": e }],
                                "isError": true
                            }
                        }),
                    },
                    "search_notes" => match serde_json::from_value::<SearchInput>(args)
                        .map_err(|e| e.to_string())
                        .and_then(|inp| search_notes(&conn, inp))
                    {
                        Ok(res) => {
                            let j = serde_json::to_value(&res).unwrap();
                            json!({
                                "jsonrpc": "2.0",
                                "id": id_val,
                                "result": {
                                    "content": [{ "type": "text", "text": j.to_string() }],
                                    "structuredContent": j,
                                    "isError": false
                                }
                            })
                        }
                        Err(e) => json!({
                            "jsonrpc": "2.0",
                            "id": id_val,
                            "result": {
                                "content": [{ "type": "text", "text": e }],
                                "isError": true
                            }
                        }),
                    },
                    other => json!({
                        "jsonrpc": "2.0",
                        "id": id_val,
                        "error": { "code": -32602, "message": format!("Unknown tool '{}'", other) }
                    }),
                }
            }
            other => json!({
                "jsonrpc": "2.0",
                "id": id_val,
                "error": { "code": -32601, "message": format!("Method not found: {}", other) }
            }),
        };
        writeln!(out, "{}", resp).unwrap();
        out.flush().unwrap();
    }
}
