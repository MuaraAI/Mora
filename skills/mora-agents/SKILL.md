---
name: mora-agents
description: Use when building Mora LLM agents, structured schema extraction, RAG pipelines, spawn/join concurrency, HTTP clients or servers, JSON parsing, filesystem automation, or Python interop scripts.
license: Apache-2.0
---

# Mora Agents, Daemons, HTTP/SSE, Channels, OS & Python Bridge

Use this skill when building AI agents, multi-turn tool callers, long-lived daemons, HTTP/SSE services, raw TCP/UDP or WebSocket clients/servers, TUI/PTY apps, crypto pipelines, AI telemetry/tokenizers, and Python interop scripts on Mora's Interpreter, Bundler (`mora run` / `mora build`), `--hybrid`, and `--native` (in `v0.5`, `chan[T]`/`Mutex[T]`/`select`, `http.*`, `net.*`, `ws.*`, `term.*`, `pty.*`, `fs.*`, `crypto.*`, `regex.*`, `yaml.parse`, `gzip`/`zip`, `proc.spawn`, `unix.*`, `os.signal_chan`, `sys.hardware`, `safetensors.*`, and `tok.*` all support `--native` parity; only `llm.*`, `py.*`, `gguf.save` remain Interpreter-only with `E0501`).

- For core `.mr` syntax & tensor/Transformer rules: use `mora-lang`.

## Repository & Machine-Readable Docs

- **Repo:** https://github.com/MuaraAI/Mora
- **JSON Index (`llms.json`):** https://raw.githubusercontent.com/MuaraAI/Mora/main/llms.json
- **Agent & Stdlib Guide:** https://raw.githubusercontent.com/MuaraAI/Mora/main/docs/agents-and-stdlib.md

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
| **Concurrency** | `spawn fn_call(...) -> Task[T]`, `join(t) -> T`, `sync.mutex(init) -> Mutex[T]`, `chan([cap])` / `chan.new(T, [cap])`, `select { ... }` | OS threads under `--native`, Tokio `LocalSet` in Interpreter (no `async/await`). `Mutex[T]` supports `.lock()`, `.unlock()`, `.get()`, `.set(v)`. Fair round-robin `select` waits on `chan`, `proc`, `unix`, `net`, `ws`, `fs.watch`, `pty.output`, `http.sse`, `timeout(ms)`, and `default`. |
| **HTTP Server** | `http.serve(addr, handler, [workers: i64])`, `http.sse_response(events_chan, [status], [headers]) -> Response` | `handler` MUST take `(req: Request) -> Response`. Non-blocking streaming & SSE passthrough; persistent HTTP/1.1 keep-alive + `1..=32` workers. |
| **Request / Response** | `req.{method, path, query, body, headers}`, `req.header(name)`, `.header_all(name)`; `http.text`, `http.json`, `http.response`, `http.sse_response` | `Response` fields: `.status: i64`, `.body: str`, `.content_type: str`, `.headers: map[str, str]`, method `.header(name) -> str`. |
| **HTTP Client & SSE** | `http.{get, post, get_bytes, post_bytes, get_json, download, request, request_ex, sse, multipart_encode, multipart_parse, parse_cookies, cookie_header, query_param}` | `http.request_ex(method, url, opts)` supports `headers`, `body`, `timeout_ms`, `follow_redirects`, `proxy` (HTTP `CONNECT` & `socks5://`), `ca_bundle`. `http.sse` yields WHATWG events on `chan[map[str, str]]`. |
| **Raw Net & WebSocket** | `net.{tcp_listen, tcp_connect, tcp_connect_timeout, tls_upgrade, udp_bind}`, `ws.{listen, connect}` | `TcpListener`/`TcpStream`/`UdpSocket` and RFC 6455 `WsListener`/`WsConn` integrated with `select` (`.accept()`, `.recv_msg()`, `.send_text()`, `.send_bytes()`, `.close()`). |
| **Crypto, Regex & Formats** | `crypto.{sha256, sha512, sha1, blake2b, hmac_sha256, ct_eq, random_bytes, random_hex, uuid4, aes_gcm_*, aes_cbc_*, jwt_*, hkdf_sha256, pbkdf2_sha256, scrypt, argon2id, p256_*, ed25519_*}`, `regex.*`, `json.*`, `toml.parse`, `yaml.parse`, `gzip.*`, `zip.*` | Full Interpreter & `--native` parity. Ed25519 (`ed25519_keypair`, `ed25519_sign`, `ed25519_verify`), NIST P-256 (`p256_*`), RFC 9106 `argon2id`, Thompson NFA `regex.*`. |
| **Terminal & PTY** | `term.{is_tty, size, enable_raw, disable_raw, enter_alt_screen, leave_alt_screen, read_event}`, `pty.{spawn, read, write, write_str, resize, pid, child_pids, output, wait, kill, close}` | Raw terminal mode + ANSI/SGR mouse/key parser; POSIX `posix_openpt` PTY integrated with `select` via `pty.output(p)`. |
| **Filesystem, Path, IO & AI Bridge** | `fs.{read, write, read_bytes, write_bytes, exists, list_dir, mkdir, remove, is_dir, file_size, rename, stat, lstat, copy, temp_dir, atomic_write, glob, watch, walk_parallel, mmap}`, `path.{join, dirname, basename, ext, normalize, is_abs}`, `io.{eprint, read_line, read_exact, write_bytes}`, `sys.hardware()`, `safetensors.*`, `tok.*` | Non-polling Linux `inotify` `fs.watch` -> `chan[map[str, str]]`, multi-thread `fs.walk_parallel`, `fs.mmap -> Bytes`, `safetensors.{read_header, load_bytes, save}`, BPE `tok.{encode, decode}`. |
| **MCP Server** | `mcp.tool(name, desc, handler_fn)`, `mcp.serve_stdio(name, ver)`, `mcp.serve_http(addr, name, ver, [workers])` | Auto-generates JSON `inputSchema` from `schema` arg; supports stdio NDJSON/`Content-Length` & Streamable HTTP (`GET /health`, `POST /mcp`). Raises `e.kind == "mcp"` (`E0410`). |
| **SQLite & Vectors** | `db.exec`, `db.exec_params`, `db.try_exec`, `db.try_exec_params`, `db.query(p, sql, Row)`, `db.query_params`, `db.put_vec`, `db.get_vec`, `db.load_vecs`, `db.vec_keys`, `db.delete_vec` | Bundled WAL SQLite + `f32` vector BLOB store. `db.get_vec`/`load_vecs` require annotation (`E0304`). Retrieval: `l2_norm`, `cosine_sim`, `topk`, `v[idx]`. Errors raise `E0409`. |
| **Text, Time & IO** | `str.{split, contains, starts_with, ends_with, lower, upper, trim, replace, slice, join, byte_at, from_byte}`, `time.{now_ms, sleep_ms}`, `io.{eprint, read_line}` | Safe `io.eprint` logging for stdio MCP servers; `time.sleep_ms` yields cleanly on `LocalSet`. |
| **JSON & TOML** | `json.parse(raw, TargetType)`, `json.try_parse(raw, TargetType) -> Result[TargetType, str]`, `json.stringify(val) -> str`, `toml.parse(raw, TargetType)` | `TargetType` = `Schema`, `list[Schema]`, `map[str, V]`, `f32[?N, D]`, `i64`, `f32`, `bool`, `str`. `Option[T]` schema fields are optional/nullable on decode and omitted from `required`. Errors raise `"json"` (`E0403`) or `"toml"`. |
| **Process, OS & Unix IPC** | `proc.{run, spawn, spawn_ex, kill_tree, read_stdout, read_stderr, read_stdout_line}`, `os.{args, exit, pid, chmod, signal_chan}`, `unix.{listen(path, [mode = 0o600]), connect(path)}` | `ChildProc`: `.pid()`, `.is_alive()`, `.write()`, `.write_line()`, `.close_stdin()`, `.read_line([ms])`, `.read_stderr_line([ms])`, `.try_read_line()`, `.wait([ms])`, `.kill()`. `UnixListener`: `.accept([ms])`, `.close()`, `.path()`. `UnixStream`: `.read_line([ms])`, `.write()`, `.write_line()`, `.close()`, `.path()`. Errors raise `"proc"`, `"os"`, or `"unix"`. |
| **Official Packages (`packages/`)** | `mora-cli`, `mora-http`, `mora-mcp`, `mora-workflow`, `mora-media`, `mora-redis`, `mora-postgres`, `mora-html`, `mora-onnxruntime` | Pure-Mora & FFI modular packages under `packages/{cli, http, mcp, workflow, media, redis, postgres, html, onnxruntime}`; see `llms.json` for raw URLs. |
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
