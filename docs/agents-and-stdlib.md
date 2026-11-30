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
| `MORA_PYTHON_BIN` | `python3` | Python executable path used by `py.eval` / `py.call` |

- **`.env` auto-loading:** `mora run` and `mora test` automatically load `<file_dir>/.env` and `./.env` without overwriting any variable already set in your shell environment.
- **Safe tracing (`--trace`):** Passing `--trace` prints HTTP and LLM requests/responses to `stderr` while automatically redacting `MORA_LLM_API_KEY` as `***` (including inside `fast_http_request` error messages via `RuntimeClient::redact_secret`).

---

## 2. Structured LLM & Embeddings (`llm.*`)

### `llm.ask`

- **Unstructured:** `llm.ask(prompt: str) -> str`
- **Schema-validated:** `llm.ask(prompt: str, SchemaName) -> SchemaName`
  - Sends the target `schema` structure to the model, parses the JSON response, validates all field names and primitive/nested field types strictly, and retries up to `MORA_LLM_MAX_RETRIES` times on failure before raising `E0405` (`e.kind == "llm"`).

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

`http.serve(addr, handler)` binds a TCP listener on `addr` (`"127.0.0.1:8080"`) and dispatches each request to `handler(req: Request) -> Response` (see [`examples/agent_api.mr`](../examples/agent_api.mr)).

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
1. **Lazy TLS / `reqwest` initialization:** `RuntimeClient` stores `http: RefCell<Option<reqwest::Client>>` and isolates `reqwest_client` / `reqwest_send_boxed` as `#[cold] #[inline(never)]`. Offline programs and plain HTTP endpoints never pay TLS client construction cost.
2. **Direct HTTP/1.1 fast path (`fast_http_request`):** Plain `http://` requests connect over `tokio::net::TcpStream` with `set_nodelay(true)`, write the full request buffer in a single `write_all`, and read responses with zero-copy `read_buf` (supporting `Content-Length`, chunked transfer encoding, and EOF termination).
3. **Coalesced HTTP server responses:** `http.serve` writes response status, headers, and body in a coalesced write buffer.
4. **Zero-`clap` hot dispatch (`src/cli.rs`):** `try_parse_fast_bundled_args` and `try_parse_fast_run_args` parse common `mora run` and bundled invocations before initializing full `clap` parser metadata.

---

## 5. JSON, Environment, Filesystem & Python Bridge

| Namespace | Functions | Behavior & Errors |
| --- | --- | --- |
| **`json`** | `json.parse(raw: str, TargetType) -> TargetType`, `json.stringify(val) -> str` | `TargetType` supports `Schema`, `list[Schema]`, `f32[?N, D]`, `i64`, `f32`, `bool`, `str`. Invalid JSON or schema mismatches raise `E0403` (`e.kind == "json"`). |
| **`env`** | `env.get(key) -> str`, `env(key) -> str`, `env.get_or(key, default) -> str` | `env.get` / `env` raise `E0401` if unset. Also supported on `--vm` and `--native`. |
| **`fs`** | `fs.read(path) -> str`, `fs.write(path, content)` (`void`), `fs.exists(path) -> bool` | File I/O in Interpreter; raises `E0401` (`e.kind == "runtime"`) on OS failures. |
| **`py`** | `py.eval(expr: str, TargetType) -> TargetType`, `py.call(mod: str, func: str, arg_or_list, TargetType) -> TargetType` | Executes via isolated `MORA_PYTHON_BIN` (`python3`) worker and strictly validates the returned JSON payload against Mora `Schema` or `f32[...]` types (`E0406` / `e.kind == "python"`). |

See [`examples/interop_python.mr`](../examples/interop_python.mr) for Python bridge usage and [`examples/agent_api.mr`](../examples/agent_api.mr) for a complete `/health` + `/ask` + `/batch` microservice.
