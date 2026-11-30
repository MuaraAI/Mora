// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TriageAnswer {
    category: String,
    urgent: bool,
    reply: String,
}

#[derive(Debug, Deserialize)]
struct EmbeddingResponse {
    data: Vec<EmbeddingItem>,
}

#[derive(Debug, Deserialize)]
struct EmbeddingItem {
    index: usize,
    embedding: Vec<f32>,
}

const DOCS: &[&str] = &[
    "API rate limit is 600 requests per minute; HTTP 429 retries use exponential backoff.",
    "Refunds are approved within 14 days of purchase via billing portal ticket.",
    "Production database backups run daily at 02:00 UTC with 30-day point-in-time recovery.",
    "Mora compiler checks tensor dimensions at compile time with error codes E0301 to E0305.",
];

const QUERIES: &[&str] = &[
    "Our client hit HTTP 429 on burst traffic, what is the rate limit?",
    "Customer asked for a refund 10 days after buying.",
    "How does Mora catch matrix multiplication dimension errors?",
];

fn load_dotenv_fallback() {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = env::current_exe() {
        if let Some(p) = exe.parent() {
            candidates.push(p.join(".env"));
        }
    }
    candidates.push(PathBuf::from("examples/.env"));
    candidates.push(PathBuf::from(".env"));
    for path in candidates {
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        for raw in content.lines() {
            let mut line = raw.trim();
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
            let v = raw_val.trim();
            let val = if let Some(inner) = v.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
                inner.to_string()
            } else if let Some(inner) = v.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
                inner.to_string()
            } else if let Some(idx) = v.find(" #") {
                v[..idx].trim().to_string()
            } else {
                v.to_string()
            };
            if !key.is_empty() && !val.is_empty() && env::var_os(key).is_none() {
                env::set_var(key, val);
            }
        }
    }
    let _ = Path::new(".");
}

fn strip_json_fence(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with("```") {
        let mut lines: Vec<&str> = trimmed.lines().collect();
        if !lines.is_empty() && lines[0].starts_with("```") {
            lines.remove(0);
        }
        if !lines.is_empty() && lines.last().is_some_and(|l| l.trim() == "```") {
            lines.pop();
        }
        return lines.join("\n").trim().to_string();
    }
    trimmed.to_string()
}

fn top_doc<'a>(docs: &'a [&'a str], vecs: &[Vec<f32>], q: &[f32]) -> Result<&'a str, String> {
    if vecs.is_empty() || vecs.len() != docs.len() {
        return Err("embedding document count mismatch".to_string());
    }
    let mut best_idx = 0usize;
    let mut best_score = f32::NEG_INFINITY;
    for (i, row) in vecs.iter().enumerate() {
        if row.len() != q.len() {
            return Err(format!("embedding dimension mismatch: {} vs {}", row.len(), q.len()));
        }
        let dot: f32 = row.iter().zip(q.iter()).map(|(a, b)| a * b).sum();
        if dot > best_score {
            best_score = dot;
            best_idx = i;
        }
    }
    Ok(docs[best_idx])
}

async fn embed_texts(
    client: &reqwest::Client,
    base_url: &str,
    api_key: &str,
    model: &str,
    inputs: &[&str],
) -> Result<Vec<Vec<f32>>, String> {
    let resp = client
        .post(format!("{}/embeddings", base_url))
        .bearer_auth(api_key)
        .json(&json!({ "model": model, "input": inputs }))
        .send()
        .await
        .map_err(|e| format!("http embeddings error: {}", e))?;
    let status = resp.status();
    let text = resp.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(format!("embeddings status {}: {}", status, text));
    }
    let mut parsed: EmbeddingResponse =
        serde_json::from_str(&text).map_err(|e| format!("bad embedding json: {}", e))?;
    parsed.data.sort_by_key(|d| d.index);
    Ok(parsed.data.into_iter().map(|d| d.embedding).collect())
}

async fn answer_query(
    client: &reqwest::Client,
    base_url: &str,
    api_key: &str,
    model: &str,
    max_retries: usize,
    ctx: &str,
    question: &str,
) -> Result<TriageAnswer, String> {
    let schema = json!({
        "type": "object",
        "properties": {
            "category": { "type": "string" },
            "urgent": { "type": "boolean" },
            "reply": { "type": "string" }
        },
        "required": ["category", "urgent", "reply"],
        "additionalProperties": false
    });
    let prompt = format!(
        "Context: {}\nQuestion: {}\nReply in strict JSON with category, urgent (bool), and one concise sentence reply.",
        ctx, question
    );
    let mut messages = vec![json!({ "role": "user", "content": prompt })];
    let mut last_err = String::new();

    for _ in 0..=max_retries {
        let resp = client
            .post(format!("{}/chat/completions", base_url))
            .bearer_auth(api_key)
            .json(&json!({
                "model": model,
                "messages": messages,
                "response_format": {
                    "type": "json_schema",
                    "json_schema": {
                        "name": "TriageAnswer",
                        "strict": true,
                        "schema": schema
                    }
                }
            }))
            .send()
            .await
            .map_err(|e| format!("http chat error: {}", e))?;
        let status = resp.status();
        let body = resp.text().await.map_err(|e| e.to_string())?;
        if !status.is_success() {
            return Err(format!("chat status {}: {}", status, body));
        }
        let val: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
        let content = val
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .ok_or_else(|| "missing message content".to_string())?;
        let cleaned = strip_json_fence(content);
        match serde_json::from_str::<TriageAnswer>(&cleaned) {
            Ok(ans) => return Ok(ans),
            Err(e) => {
                last_err = e.to_string();
                messages.push(json!({ "role": "assistant", "content": content }));
                messages.push(json!({
                    "role": "user",
                    "content": format!("Output did not match schema TriageAnswer ({}). Reply with valid JSON only.", e)
                }));
            }
        }
    }
    Err(format!("LLM schema validation failed after retries: {}", last_err))
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    load_dotenv_fallback();
    let api_key = match env::var("MORA_LLM_API_KEY") {
        Ok(k) if !k.is_empty() => k,
        _ => {
            eprintln!("error: MORA_LLM_API_KEY is not set");
            std::process::exit(1);
        }
    };
    let base_url = env::var("MORA_LLM_BASE_URL")
        .unwrap_or_else(|_| "https://api.openai.com/v1".to_string())
        .trim_end_matches('/')
        .to_string();
    let model = env::var("MORA_LLM_MODEL").unwrap_or_else(|_| "gpt-4o-mini".to_string());
    let embed_model =
        env::var("MORA_EMBED_MODEL").unwrap_or_else(|_| "text-embedding-3-small".to_string());
    let max_retries = env::var("MORA_LLM_MAX_RETRIES")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(2)
        .min(5);

    let client = reqwest::Client::new();
    let vecs = embed_texts(&client, &base_url, &api_key, &embed_model, DOCS)
        .await
        .unwrap_or_else(|e| {
            eprintln!("error: {}", e);
            std::process::exit(1);
        });
    let mut contexts = Vec::with_capacity(QUERIES.len());
    for q_text in QUERIES {
        let qv = embed_texts(&client, &base_url, &api_key, &embed_model, &[*q_text])
            .await
            .unwrap_or_else(|e| {
                eprintln!("error: {}", e);
                std::process::exit(1);
            });
        let ctx = top_doc(DOCS, &vecs, &qv[0]).unwrap_or_else(|e| {
            eprintln!("error: {}", e);
            std::process::exit(1);
        });
        contexts.push(ctx);
    }

    let local = tokio::task::LocalSet::new();
    local
        .run_until(async move {
            let mut handles = Vec::with_capacity(QUERIES.len());
            for (i, (&ctx, &question)) in contexts.iter().zip(QUERIES.iter()).enumerate() {
                let c = client.clone();
                let b = base_url.clone();
                let k = api_key.clone();
                let m = model.clone();
                handles.push(tokio::task::spawn_local(async move {
                    (i, answer_query(&c, &b, &k, &m, max_retries, ctx, question).await)
                }));
            }
            for h in handles {
                match h.await {
                    Ok((idx, Ok(ans))) => {
                        println!("[{}] {} | urgent={} | {}", idx, ans.category, ans.urgent, ans.reply);
                    }
                    Ok((idx, Err(err))) => println!("[{}] error: {}", idx, err),
                    Err(err) => eprintln!("task join error: {}", err),
                }
            }
        })
        .await;
}
