---
name: mora-agents
description: Use when building Mora LLM agents, structured schema extraction, RAG pipelines, spawn/join concurrency, HTTP clients or servers, JSON parsing, filesystem automation, or Python interop scripts.
license: Apache-2.0
---

# Mora Agents, Daemons, HTTP/SSE, Channels, OS & Python Bridge

Use this skill when building AI agents, multi-turn tool callers, long-lived daemons, HTTP/SSE services, Unix domain socket IPC, subprocess pipelines, file automation, and Python interop scripts on Mora's Interpreter, Bundler (`mora run` / `mora build`), and `--hybrid` tensor offload. `str.*`, `fs.*`, `io.{eprint, read_line}`, `os.{args, exit, pid, chmod}`, and `proc.run` also compile under `--native`, while agent/async/network primitives run on Interpreter/Bundler (rejected with `E0501` under `--vm`/`--native`).

- For core `.mr` syntax & tensor/Transformer rules: use `mora-lang`.

## Environment Variables & Secret Hygiene

**Never** hardcode API keys or tokens in `.mr` source files or commit them (`E0405` / repository policy). Read credentials solely from environment variables (or gitignored `.env`):

- **OpenAI-compatible LLM:** `MORA_LLM_API_KEY`, `MORA_LLM_BASE_URL` (default `https://api.openai.com/v1`), `MORA_LLM_MODEL` (`gpt-4o-mini`), `MORA_EMBED_MODEL` (`text-embedding-3-small`), `MORA_LLM_MAX_RETRIES` (`2`, max `5`).
- **HTTP & MCP Workers:** `MORA_HTTP_WORKERS` (`1`, max `32`) sets OS worker threads for `http.serve` / `mcp.serve_http` when no explicit worker arg is given.
- **Hybrid Offload & Registry:** `MORA_HYBRID` (`0` opts out at runtime), `MORA_HYBRID_TRACE` (`1` logs IPC calls), `MORA_PKG_CACHE`, `MORA_REGISTRY_URL` (`https://registry.mora-lang.org`), `MORA_REGISTRY_TOKEN`.
- **Python worker:** `MORA_PYTHON_BIN` (default `python3`).
- **Safe debugging:** run `mora run app.mr --trace` to print HTTP & LLM requests/responses to `stderr` with `MORA_LLM_API_KEY` and sensitive auth headers automatically redacted as `***`.

## Agent & Stdlib Builtin Reference

| Domain | Core API | Notes & Error Boundary |
| --- | --- | --- |
| **LLM** | `llm.ask(prompt, [Schema]) -> str\|Schema`, `llm.chat(messages, [tools], [options]) -> map[str, str]`, `llm.stream(prompt, [fn(str)]) -> str`, `llm.embed(texts)`, `llm.embed_one(text)` | `llm.ask(..., Schema)` retries up to `MORA_LLM_MAX_RETRIES` then raises `e.kind == "llm"` (`E0405`). `llm.chat` handles multi-turn chat/tool calling (`"schema"`/`"parameters"` JSON tools; returns `"role"`, `"content"`, `"finish_reason"`, `"tool_calls"`, `"model"`, token usage). `llm.stream` streams SSE chunks incrementally. `llm.embed*` require shape annotations (`E0304`). |
| **Concurrency** | `spawn fn_call(...) -> Task[T]`, `join(t) -> T`, `chan([cap])` / `chan.new(T, [cap]) -> chan[T]`, `select { ... }` | Executes over Tokio `LocalSet` (no `async/await`). `chan[T]` supports `.send(v)`, `.try_send(v)`, `.recv([timeout_ms]) -> Option[T]` (`timeout_ms` raises `"chan"`), `.try_recv()`, `.close()`, `.is_closed()`, `.len()`/`len(ch)`. Fair round-robin `select` waits on `ch.recv()`, `proc.read_line()`/`read_stderr_line()`, `srv.accept()`, `conn.read_line()`, `timeout(ms)`, and `default`. |
| **HTTP Server** | `http.serve(addr, handler, [workers: i64])` | `handler` MUST have signature `fn handle(req: Request) -> Response`. Persistent HTTP/1.1 keep-alive loop + optional `1..=32` worker threads. |
| **Request / Response** | `req.method`, `req.path`, `req.query`, `req.body`, `req.headers` (`map[str, str]`), `req.header(name)`; `http.text(status, body)`, `http.json(status, val)`, `http.response(status, ctype, body, [headers])` | `Response` fields: `.status: i64`, `.body: str`, `.content_type: str`, `.headers: map[str, str]`, method `.header(name) -> str` (case-insensitive). |
| **HTTP Client & SSE** | `http.get(url) -> str`, `http.post(url, body) -> str`, `http.get_json(url, TargetType)`, `http.request(method, url, [headers], [body], [timeout_ms]) -> Response`, `http.sse(url, [headers], [body], [method]) -> chan[map[str, str]]` | Reuses persistent HTTP/1.1 keep-alive connections (`MAX_IDLE_PER_HOST = 8`, `30s` TTL). `http.request` returns 3xx/4xx/5xx directly in `Response`; `http.sse` yields WHATWG events (`"event"`, `"data"`, `"id"`, `"retry"`) until stream end or `.close()`. Transport errors raise `e.kind == "http"` (`E0404`). |
| **MCP Server** | `mcp.tool(name, desc, handler_fn)`, `mcp.serve_stdio(name, ver)`, `mcp.serve_http(addr, name, ver, [workers])` | Auto-generates JSON `inputSchema` from `schema` arg; supports stdio NDJSON/`Content-Length` & Streamable HTTP (`GET /health`, `POST /mcp`). Raises `e.kind == "mcp"` (`E0410`). |
| **SQLite & Vectors** | `db.exec`, `db.exec_params`, `db.query(p, sql, Row)`, `db.query_params`, `db.put_vec`, `db.get_vec`, `db.load_vecs`, `db.vec_keys`, `db.delete_vec` | Bundled WAL SQLite + `f32` vector BLOB store. `db.get_vec`/`load_vecs` require annotation (`E0304`). Retrieval: `l2_norm`, `cosine_sim`, `topk`, `v[idx]`. Errors raise `E0409`. |
| **Text, Time & IO** | `str.{split, contains, starts_with, ends_with, lower, upper, trim, replace, slice, join, byte_at, from_byte}`, `time.{now_ms, sleep_ms}`, `io.{eprint, read_line}` | Safe `io.eprint` logging for stdio MCP servers; `time.sleep_ms` yields cleanly on `LocalSet`. |
| **JSON & TOML** | `json.parse(raw, TargetType)`, `json.stringify(val) -> str`, `toml.parse(raw, TargetType)` | `TargetType` = `Schema`, `list[Schema]`, `map[str, V]`, `f32[?N, D]`, `i64`, `f32`, `bool`, `str`. `Option[T]` schema fields are optional/nullable on decode and omitted from `required`. Errors raise `"json"` (`E0403`) or `"toml"`. |
| **Process, OS & Unix IPC** | `proc.run(cmd, args, [env]) -> ProcResult`, `proc.spawn(cmd, args, [env]) -> ChildProc`, `os.{args, exit, pid, chmod, signal_chan}`, `unix.{listen(path, [mode = 0o600]), connect(path)}` | `ChildProc`: `.pid()`, `.is_alive()`, `.write()`, `.write_line()`, `.close_stdin()`, `.read_line([ms])`, `.read_stderr_line([ms])`, `.try_read_line()`, `.wait([ms])`, `.kill()`. `UnixListener`: `.accept([ms])`, `.close()`, `.path()`. `UnixStream`: `.read_line([ms])`, `.write()`, `.write_line()`, `.close()`, `.path()`. Errors raise `"proc"`, `"os"`, or `"unix"`. |
| **Filesystem & Env** | `fs.{read, write, exists, list_dir, mkdir, remove, is_dir}`, `env.{get, get_or}`, `env(key)` | `fs.*`, `env.*`, `os.{args, exit, pid, chmod}`, and `proc.run` work in both Interpreter and `--native`. |
| **Python Bridge** | `py.eval(expr, TargetType) -> TargetType`, `py.call(mod, func, arg_or_list, TargetType) -> TargetType` | Runs isolated `python3` worker; returned JSON is strictly validated against `Schema` / `f32[...]` (`E0406`). Never pass untrusted input into `py.eval`. |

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
