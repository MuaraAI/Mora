# AI Agents, Concurrency, HTTP & Stdlib

> Language: **English** | [Bahasa Indonesia](agents-and-stdlib_ID.md)

Mora's interpreter and standalone bundler (`mora run` / `mora build`) provide built-in primitives for structured LLM generation, embeddings, cooperative task fan-out, HTTP servers and clients, JSON parsing, filesystem operations, environment configuration, and isolated Python interop without external dependencies.

*(Note: agent/I/O primitives described here run in the Interpreter and Bundler; calling them under `--vm` or `--native` is rejected statically with `E0501`.)*

---

## 1. Environment Configuration & Secret Safety

Never hardcode API tokens or credentials inside `.mr` source files. Configure endpoints and keys through environment variables:

| Environment Variable | Default | Purpose |
| --- | --- | --- |
| `MORA_LLM_API_KEY` | *(required for `llm.*`)* | Bearer token sent to the OpenAI-compatible API |
| `MORA_LLM_BASE_URL` | `https://api.openai.com/v1` | Base URL for chat completions and embeddings |
| `MORA_LLM_MODEL` | `gpt-4o-mini` | Chat model identifier used by `llm.ask` |
| `MORA_EMBED_MODEL` | `text-embedding-3-small` | Embedding model identifier used by `llm.embed*` |
| `MORA_LLM_MAX_RETRIES` | `2` (max `5`) | Automatic retries when strict `Schema` validation fails |
| `MORA_HTTP_WORKERS` | `1` (max `32`) | Default OS worker threads for `http.serve` / `mcp.serve_http` when no explicit worker arg is passed |
| `MORA_PYTHON_BIN` | `python3` | Python executable path used by `py.eval` / `py.call` |

- **`.env` auto-loading:** `mora run` and `mora test` automatically load `<file_dir>/.env` and `./.env` without overwriting any variable already set in your shell environment.
- **Safe tracing (`--trace`):** Passing `--trace` prints HTTP and LLM requests/responses to `stderr` while automatically redacting `MORA_LLM_API_KEY` as `***` (including inside `fast_http_request` error messages via `RuntimeClient::redact_secret`).

---

## 2. Structured LLM & Embeddings (`llm.*`)

### `llm.ask`

- **Unstructured:** `llm.ask(prompt: str) -> str`
- **Schema-validated:** `llm.ask(prompt: str, SchemaName) -> SchemaName`
  - Sends the target `schema` structure to the model, parses the JSON response, validates all field names and primitive/nested field types strictly, and retries up to `MORA_LLM_MAX_RETRIES` times on failure before raising `E0405` (`e.kind == "llm"`).

### `llm.stream` (SSE Token Streaming)

- **Stream directly to `stdout`:** `llm.stream(prompt: str) -> str`
- **Per-token callback:** `llm.stream(prompt: str, on_chunk_fn) -> str` (`on_chunk_fn` must have signature `fn on_chunk(chunk: str)`)
- Sends `POST {base_url}/chat/completions` with `"stream": true`, parses OpenAI/Anthropic-style SSE frames incrementally (including chunked transfer encoding on the fast HTTP path and `reqwest::Response::chunk` on HTTPS), and returns the full concatenated string. Works inside both `try/catch` and `spawn`/`join`.

### `llm.embed` & `llm.embed_one`

- `llm.embed(texts: list[str])` returns a 2D tensor whose batch size equals `len(texts)` and embedding dimension matches the model (`?N, 1536` or `?N, ?D`).
- `llm.embed_one(text: str)` returns a 1D vector tensor.
- Both calls **must** be bound to an explicit shape annotation on `let`/`var` (`E0304`), and embedding arrays are deserialized directly into `Vec<f32>` on the fast path.

```text
schema Answer {
    text: str
    confidence: f32
}

fn top_doc(docs: list[str], vecs: f32[N, D], q: f32[D]) -> str {
    return docs[argmax(vecs @ q)]
}

fn main() {
    let docs = ["Open 08:00-17:00", "7-day return policy"]
    let vecs: f32[?N, ?D] = llm.embed(docs)
    let q: f32[?D] = llm.embed_one("returns?")
    let ctx = top_doc(docs, vecs, q)
    let ans: Answer = llm.ask("Answer strictly from context: " + ctx, Answer)
    print(ans.text)
}
```

*(Notice `?D` on `vecs` binds the embedding dimension dynamically at runtime, and the second `?D` on `q` verifies at runtime that query embedding dim equals document embedding dim!)*

---

## 3. Cooperative Concurrency (`spawn` / `join`)

Mora runs on a single-threaded Tokio `LocalSet`, giving concurrent I/O across `llm.*`, `http.*`, and user functions without `async`/`await` syntax coloring:

- `let handle = spawn worker(arg)` spawns a `Task[T]` handle immediately.
- `let result = join(handle)` awaits completion and returns `T`.
- Errors raised inside a spawned task surface at `join(handle)` and can be isolated per task with `try { ... } catch e { ... }`:

```text
var tasks: list[Task[Tag]] = []
for item in inputs {
    tasks.push(spawn classify(item))
}

for t in tasks {
    try {
        let tag = join(t)
        print(tag.label)
    } catch e {
        print(e.kind + ": " + e.message)
    }
}
```

---

## 4. HTTP Client, HTTP Server & Runtime Performance Architecture

### HTTP Server (`http.serve`)

`http.serve(addr, handler, [workers])` binds a TCP listener on `addr` (`"127.0.0.1:8080"`) and dispatches each request to `handler(req: Request) -> Response` with persistent HTTP/1.1 keep-alive connections (`timeout=30, max=1000` requests/connection; see [`examples/agent_api.mr`](../examples/agent_api.mr) and [`examples/streaming_agent.mr`](../examples/streaming_agent.mr)). Passing optional `workers: i64` (`1..=32`, or setting `MORA_HTTP_WORKERS`) fans accepted connections round-robin across `N` OS worker threads, each running its own Tokio `LocalSet` and DB pool.

- **`Request` members:** `.method: str`, `.path: str`, `.query: str`, `.body: str`, `.header(name: str) -> str`
- **`Response` constructors & fields:**
  - `http.text(status: i64, body: str) -> Response`
  - `http.json(status: i64, val: SchemaOrPrimitive) -> Response`
  - `http.response(status: i64, content_type: str, body: str) -> Response`
  - Fields: `.status: i64`, `.body: str`, `.content_type: str`

### HTTP Client (`http.*`)

- `http.get(url: str) -> str`
- `http.post(url: str, body_str: str) -> str`
- `http.get_json(url: str, TargetType) -> TargetType`

Network, DNS, TLS, and HTTP status failures raise `E0404` (`e.kind == "http"`).

### Why Mora Agents Start & Run Fast (`src/runtime.rs` & `src/cli.rs`)

Mora avoids heavy HTTP stack initialization when unnecessary:
1. **Lazy TLS / `reqwest` initialization:** `RuntimeClient` stores `http: RefCell<Option<reqwest::Client>>` and isolates `reqwest_client` / `reqwest_send_boxed` / `reqwest_sse_stream` as `#[cold] #[inline(never)]`. Offline programs and plain HTTP endpoints never pay TLS client construction cost.
2. **Direct HTTP/1.1 keep-alive pool (`fast_http_request` / `fast_http_sse_stream`):** Plain `http://` requests reuse up to `8` idle `TcpStream` connections per `(host, port)` (`30s` TTL, automatic 1-time stale socket retry), use `set_nodelay(true)`, write requests in a single `write_all`, and read chunked/`Content-Length` bodies and SSE token frames with zero-copy `read_buf`.
3. **Coalesced HTTP server responses:** `http.serve` writes response status, headers, and body in a coalesced write buffer with persistent keep-alive connections.
4. **Unified bundled argument dispatch (`src/bundler.rs` & `src/cli.rs`):** `split_bundled_runtime_args` parses leading `--trace` / `--json` flags cleanly and forwards trailing arguments straight to `os.args()`, while `try_parse_fast_run_args` handles common `mora run <file.mr>` calls without initializing `clap`.

---

## 5. MCP Server (`mcp.*`), Embedded SQLite (`db.*`), JSON, Process/OS, Strings, Filesystem & Python Bridge

| Namespace | Functions | Behavior & Errors |
| --- | --- | --- |
| **`mcp`** | `mcp.tool(name, desc, handler_fn)`, `mcp.serve_stdio(name, ver)`, `mcp.serve_http(addr, name, ver, [workers])` | First-class Model Context Protocol server (`JSON-RPC 2.0` stdio NDJSON/`Content-Length` and Streamable HTTP `GET /health` + `POST /mcp` with keep-alive + optional multi-worker threads). Auto-generates strict `inputSchema` from Mora `schema` params; errors raise `E0410` (`e.kind == "mcp"`). |
| **`db`** | `db.exec`, `db.exec_params`, `db.query(p, sql, RowSchema)`, `db.query_params`, `db.put_vec`, `db.get_vec`, `db.load_vecs`, `db.vec_keys`, `db.delete_vec` | Bundled `rusqlite` SQLite WAL + raw `f32` vector BLOB store (`db.get_vec` / `db.load_vecs` require annotation `E0304`). SQL/DB failures raise `E0409` (`e.kind == "db"`). |
| **`str`** | `str.split`, `str.contains`, `str.starts_with`, `str.ends_with`, `str.lower`, `str.upper`, `str.trim`, `str.replace`, `str.slice`, `str.join`, `str.byte_at(s, idx) -> i64`, `str.from_byte(b: 0..=127) -> str` | Text manipulation, chunking, and byte-level inspection/emission helpers (`str(val)` converts values to string; `str.from_byte` validates ASCII/1-byte UTF-8 `0..=127`). Runs in Interpreter and `--native`. |
| **`os` & `proc`** | `os.args() -> list[str]`, `os.exit(code: i64)`, `proc.run(cmd, args, [env: map[str, str]]) -> ProcResult` | CLI/bundled/native argument inspection, uncatchable immediate process exit (`os.exit` bypasses `try/catch`), and synchronous subprocess execution capturing `.status: i64`, `.stdout: str`, `.stderr: str` (`e.kind == "proc"` on Interpreter spawn error; `E0401` on `--native`). |
| **`fs`** | `fs.read`, `fs.write`, `fs.exists`, `fs.list_dir`, `fs.mkdir`, `fs.remove`, `fs.is_dir` | File and directory I/O in Interpreter and `--native`; OS failures raise `E0401`. |
| **`time` & `io`** | `time.now_ms() -> i64`, `time.sleep_ms(ms: i64)`, `io.eprint(val)`, `io.read_line() -> str` | Epoch milliseconds & async sleep (`time.*` Interpreter-only), stderr logging & stdin line reading (`io.*` in Interpreter and `--native`). |
| **`json`** | `json.parse(raw: str, TargetType) -> TargetType`, `json.stringify(val) -> str` | `TargetType` supports `Schema`, `list[Schema]`, `map[str, V]`, `f32[?N, D]`, `i64`, `f32`, `bool`, `str`. Invalid JSON or schema mismatches raise `E0403` (`e.kind == "json"`). |
| **`env`** | `env.get(key) -> str`, `env(key) -> str`, `env.get_or(key, default) -> str` | `env.get` / `env` raise `E0401` if unset. Also supported on `--vm` and `--native`. |
| **`py`** | `py.eval(expr: str, TargetType) -> TargetType`, `py.call(mod: str, func: str, arg_or_list, TargetType) -> TargetType` | Executes via `MORA_PYTHON_BIN` (`python3`) worker and validates returned JSON (`E0406` / `e.kind == "python"`). |

> [!WARNING]
> **Security Notice (`py.eval`):** The Python bridge runs `eval()` inside the `python3` worker (`_NS` limits globals to `math`, which is **not** a security sandbox). NEVER pass untrusted user, network, or LLM-generated strings into `py.eval(...)` (RCE risk). Prefer `py.call(module, func, arg, TargetType)` with fixed module/function names and typed arguments.

See [`examples/second_brain_mcp.mr`](../examples/second_brain_mcp.mr) for a complete SQLite + cosine Top-K + `mcp.*` server, [`examples/streaming_agent.mr`](../examples/streaming_agent.mr) for SSE streaming + multi-worker HTTP, [`examples/interop_python.mr`](../examples/interop_python.mr) for Python bridge usage, and [`examples/agent_api.mr`](../examples/agent_api.mr) for `/health` + `/ask` + `/batch`.
