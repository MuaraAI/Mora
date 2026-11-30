---
name: mora-agents
description: Use when building Mora LLM agents, structured schema extraction, RAG pipelines, spawn/join concurrency, HTTP clients or servers, JSON parsing, filesystem automation, or Python interop scripts.
license: Apache-2.0
---

# Mora Agents, HTTP, Filesystem & Python Bridge

Use this skill when building AI agents, HTTP API servers, concurrent workflows, file automation, and Python interop scripts on Mora's Interpreter and Bundler (`mora run` / `mora build`). Agent and I/O primitives here do **not** run under `--vm` or `--native` (rejected with `E0501`).

- For core `.mr` syntax & tensor/Transformer rules: use `mora-lang`.

## Environment Variables & Secret Hygiene

**Never** hardcode API keys or tokens in `.mr` source files or commit them (`E0405` / repository policy). Read credentials solely from environment variables (or gitignored `.env`):

- **OpenAI-compatible LLM:** `MORA_LLM_API_KEY`, `MORA_LLM_BASE_URL` (default `https://api.openai.com/v1`), `MORA_LLM_MODEL` (`gpt-4o-mini`), `MORA_EMBED_MODEL` (`text-embedding-3-small`), `MORA_LLM_MAX_RETRIES` (`2`, max `5`).
- **HTTP & MCP Workers:** `MORA_HTTP_WORKERS` (`1`, max `32`) sets OS worker threads for `http.serve` / `mcp.serve_http` when no explicit worker arg is given.
- **Python worker:** `MORA_PYTHON_BIN` (default `python3`).
- **Safe debugging:** run `mora run app.mr --trace` to print HTTP & LLM requests/responses to `stderr` with `MORA_LLM_API_KEY` automatically redacted as `***`.

## Agent & Stdlib Builtin Reference

| Domain | Core API | Notes & Error Boundary |
| --- | --- | --- |
| **LLM** | `llm.ask(prompt) -> str`, `llm.ask(prompt, Schema) -> Schema`, `llm.stream(prompt, [fn(str)]) -> str`, `llm.embed(texts)`, `llm.embed_one(text)` | `llm.ask(..., Schema)` retries up to `MORA_LLM_MAX_RETRIES` then raises `e.kind == "llm"` (`E0405`). `llm.stream` streams SSE chunks incrementally (stdout or callback). `llm.embed*` require shape annotations (`E0304`). |
| **Concurrency** | `let t = spawn fn_call(...)`, `let res = join(t)` | Executes over single-threaded Tokio `LocalSet` (no `async/await` keywords). Errors inside `Task[T]` surface at `join(t)` and are catchable via `try { ... } catch e { ... }`. |
| **HTTP Server** | `http.serve(addr, handler, [workers: i64])` | `handler` MUST have signature `fn handle(req: Request) -> Response`. Persistent HTTP/1.1 keep-alive loop + optional `1..=32` worker threads. |
| **Request / Response** | `req.method`, `req.path`, `req.query`, `req.body`, `req.header(name) -> str`; `http.text(status, body)`, `http.json(status, val)`, `http.response(status, ctype, body)` | `Response` fields: `.status: i64`, `.body: str`, `.content_type: str`. |
| **HTTP Client** | `http.get(url) -> str`, `http.post(url, body) -> str`, `http.get_json(url, TargetType) -> TargetType` | Reuses persistent HTTP/1.1 keep-alive connections (`MAX_IDLE_PER_HOST = 8`, `30s` TTL). Failures raise `e.kind == "http"` (`E0404`). |
| **MCP Server** | `mcp.tool(name, desc, handler_fn)`, `mcp.serve_stdio(name, ver)`, `mcp.serve_http(addr, name, ver, [workers])` | Auto-generates JSON `inputSchema` from `schema` arg; supports stdio NDJSON/`Content-Length` & Streamable HTTP (`GET /health`, `POST /mcp`). Raises `e.kind == "mcp"` (`E0410`). |
| **SQLite & Vectors** | `db.exec`, `db.exec_params`, `db.query(p, sql, Row)`, `db.query_params`, `db.put_vec`, `db.get_vec`, `db.load_vecs`, `db.vec_keys`, `db.delete_vec` | Bundled WAL SQLite + `f32` vector BLOB store. `db.get_vec`/`load_vecs` require annotation (`E0304`). Retrieval: `l2_norm`, `cosine_sim`, `topk`, `v[idx]`. Errors raise `E0409`. |
| **Text, Time & IO** | `str.{split, contains, starts_with, ends_with, lower, upper, trim, replace, slice, join}`, `time.{now_ms, sleep_ms}`, `io.{eprint, read_line}` | Safe `io.eprint` logging for stdio MCP servers; `time.sleep_ms` yields cleanly on `LocalSet`. |
| **JSON** | `json.parse(raw, TargetType) -> TargetType`, `json.stringify(val) -> str` | `TargetType` = `Schema`, `list[Schema]`, `f32[?N, D]`, `i64`, `f32`, `bool`, `str`. Parse/schema mismatch raises `e.kind == "json"` (`E0403`). |
| **Filesystem** | `fs.{read, write, exists, list_dir, mkdir, remove, is_dir}` | Interpreter-only; OS I/O errors raise `e.kind == "runtime"` (`E0401`). |
| **Env** | `env.get(key) -> str`, `env(key) -> str`, `env.get_or(key, default) -> str` | `env.get` / `env` raise `E0401` if missing; `env.*` also work in `--vm` & `--native`. |
| **Python Bridge** | `py.eval(expr, TargetType) -> TargetType`, `py.call(mod, func, arg_or_list, TargetType) -> TargetType` | Runs isolated `python3` worker; returned JSON is strictly validated against `Schema` / `f32[...]` (`E0406`). |

## Ready-to-Use Pattern (Fan-Out `spawn`/`join` + `http.serve` + `fs`)

```text
schema Answer {
    text: str
    confidence: f32
}

fn classify(item: str) -> Answer {
    return llm.ask("Summarize topic: " + item, Answer)
}

fn handle(req: Request) -> Response {
    if req.method == "GET" && req.path == "/health" {
        return http.json(200, Answer { text: "ok", confidence: 1.0 })
    }
    return http.text(404, "not found")
}

fn main() {
    let inputs = ["parser", "arena"]
    var tasks: list[Task[Answer]] = []
    for item in inputs {
        tasks.push(spawn classify(item))
    }
    var report = ""
    for t in tasks {
        try {
            let ans = join(t)
            report = report + ans.text + "\n"
        } catch e {
            report = report + e.kind + ":" + e.message + "\n"
        }
    }
    let port = env.get_or("MORA_PORT", "")
    if len(port) > 0 {
        http.serve("127.0.0.1:" + port, handle)
    } else {
        fs.write("/tmp/mora_agent_check.txt", report)
        print(fs.exists("/tmp/mora_agent_check.txt"))
    }
}
```

## Common Agent Workflow Pitfalls

- Calling `llm.embed(docs)` or `py.eval(..., f32[2, 2])` without a `let`/`var` type annotation, or using non-`?N` dims on boundary variables.
- Passing a handler to `http.serve` that does not take `(req: Request)` and return `Response`.
- Omitting `try { ... } catch e { ... }` around `join(t)` in parallel fan-out tasks where one upstream LLM call may fail or exhaust JSON retries.
- Running files containing `llm.*`/`http.*`/`fs.*`/`py.*` under `--vm` or `--native` (rejected with `E0501`; use `mora run` or standard `mora build`).
