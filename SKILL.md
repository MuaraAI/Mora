# Mora (`.mr`) Language Skill Reference (v0.6)

Mora is an AI-first systems language with compile-time tensor shape checking, generics & traits, native structured LLM/agent primitives, and C99 Native AOT compilation. Syntax uses braces `{ }` without semicolons (`;`). Programs can be standalone `.mr` files or `mora.toml` projects (`import "./mod.mr"` or package `import "pkg"`) with entry point `fn main()`. Repo: https://github.com/MuaraAI/Mora | Machine-readable JSON index (for LLM/GitHub crawl): https://raw.githubusercontent.com/MuaraAI/Mora/main/llms.json | Text index: https://raw.githubusercontent.com/MuaraAI/Mora/main/llms.txt | Raw docs base: https://raw.githubusercontent.com/MuaraAI/Mora/main/ | API tree: https://api.github.com/repos/MuaraAI/Mora/git/trees/main?recursive=1 | Modular skills (`npx skills add MuaraAI/Mora`): `skills/mora/SKILL.md`.

## 1. CLI Commands
- `mora check [file.mr] [--json]`: Parse (resolving transitive `import`s + `mora.toml`) + static type/shape check only (defaults to `[package] entry`). Exit 0 on success (`OK: file.mr`), exit 1 on errors (diagnostics on `stderr`).
- `mora run [file.mr] [--trace] [--vm] [--json] [-- <args...>]`: Type/shape check and run in the interpreter (default) or Mora Bytecode VM (`--vm`). `--trace` prints HTTP/LLM traces to `stderr` with `MORA_LLM_API_KEY` redacted as `***`; trailing `<args...>` are read by `os.args()` (bundled binaries also forward user args cleanly).
- `mora build [file.mr] -o app [--slim] [--runtime bin] [--native] [--staticlib] [--emit-c] [--shared] [--gui] [--portable] [--x64] [--wasm] [--emit-header path.h] [--link item] [--gpu [auto|vulkan|cuda|metal|none]] [--emit-gpu path] [--timings] [--json]`: Bundle with `mora-rt-slim`/`mora-rt`/`mora`, compile to C99 Native AOT (`--native`), WebAssembly (`--wasm`), static C library `.a` + `.h` (`--staticlib`), or direct PE64 (`--x64`).
- `mora docker [dir] [-o Dockerfile] [--entry ...] [--port 8080] [--slim] [--json]`: Generate a production multi-stage `Dockerfile`.
- `mora watch [file.mr] [--native]`: Non-polling file watcher (`inotify` on Linux) that re-checks/re-runs on save.
- `mora doctor`, `mora size <bin>`, `mora store verify|gc`, `mora self-update [--dev|--nightly|--check]`: Toolchain diagnostics, ELF/PE/Mach-O/Wasm size breakdown, `~/.mora/store` verification, and SHA-256 self-update (`mora-fast` binary also available for fast cached native builds).
- `mora ir [file.mr] [--gpu [auto|vulkan|cuda|metal]] [--json]`: Lower to Mora IR and print GPU fusion (`GPU_MATMUL_FUSED`) + Arena Memory Planner output (`ARENA_MARK`, `PROMOTE_TO_CALLER`, `ARENA_RESET`).
- `mora init [dir] [--name pkg] [--template <default|agent|mcp|daemon|tensor>] [--json]`, `mora pkg <list|check|add|lock|publish> ...` & `mora publish [--registry url] [--token tok] [--dry-run] [--no-verify] [--json]`: Scaffold `mora.toml` + `src/main.mr` (+ starter templates & tests), register path/git/registry dependencies (`add <name> --path <dir>` / `--git <url>` / `--version <ver> [--registry url]`), verify package graph, write SHA-256 `mora.lock`, and publish `mora-pkg-v1` bundles.
- `mora fmt file.mr... [--check] [--stdout] [--json]`: Format `.mr` files canonically (preserving comments); `--check` exits `1` if formatting differs.
- `mora test [paths...] [--filter substr] [--fast] [--json]`: Discover and run `test "name" { ... }` blocks (`--fast` runs files in parallel; files with only `test` blocks do not require `fn main()`).
- `mora lsp`: Start the pure-Rust LSP 3.17 server over stdio (`publishDiagnostics`, `hover`, `definition` incl. `mora.toml` packages, `references`, `rename`, `workspaceSymbol`, `codeAction` quick-fixes for `E0301`-`E0304`/`E0308`, `semanticTokens`, `formatting`, `documentSymbol`, `completion`; see `editors/README.md`).

Env vars (never hardcode keys; `mora run`/`test` auto-loads `<file_dir>/.env` then `./.env` without overwriting shell env): `MORA_LLM_API_KEY`, `MORA_LLM_BASE_URL` (default `https://api.openai.com/v1`), `MORA_LLM_MODEL` (`gpt-4o-mini`), `MORA_EMBED_MODEL` (`text-embedding-3-small`), `MORA_LLM_MAX_RETRIES` (`2`, max `5`), `MORA_HTTP_WORKERS` (`1`, max `32`), `MORA_PYTHON_BIN` (default `python3`), `MORA_CC` (C compiler override for `--native`/`--shared`), `MORA_NUM_THREADS` (1..=32, native `pthread`/Win32 GEMM thread cap), `MORA_GPU` (`0` disables GPU), `MORA_GPU_TRACE` (`1` logs GPU dispatches), `MORA_GPU_MIN_OPS`, `MORA_RT_BIN`, `MORA_PKG_CACHE`, `MORA_REGISTRY_URL` (`https://registry.mora-lang.org`), `MORA_REGISTRY_TOKEN`.

## 2. Syntax & Core Types
Top-level items may ONLY be `import "..."`, `schema`, `enum`, `trait`, `impl`, `fn`, `extern fn`, or `test "name" { ... }` (no top-level statements). Comments: `// line` and `/* block */`.
- `import "./rel/path.mr"` or `import "pkg"` / `import "pkg/sub"` resolves relative modules or `[dependencies]` from nearest `mora.toml` (`[native]` links C libs/headers; cycles/missing fail `E0204`).
- `extern fn name(p: Type) -> RetType` declares an external C ABI function (supports `i64`, `f32`, `bool`, `str`, `Ptr`, `void`, `f32[...]`, flat C-ABI `schema`; runnable via `--native`/`--shared`/`--staticlib`).
Functions returning a value MUST declare `-> ReturnType` (omitting `->` means `void`).
Primitive types: `i64`, `f32`, `bool`, `str`, `Bytes`, `Ptr`, `error` (`.kind`, `.message`), `Request`, `Response`, `ProcResult` (`.status`, `.stdout`, `.stderr`), `ChildProc`, `UnixListener`, `UnixStream`, `TcpListener`, `TcpStream`, `UdpSocket`, `WsListener`, `WsConn` (`0o`/`0x` integer literals supported; `i64` bitwise `& | ^ ~ << >>`).
Compound types: `list[T]`, `map[K, V]` (`K` in `str`, `i64`, `bool`), `Option[T]` (`Some`/`None`), `Result[T, E]` (`Ok`/`Err`), `Task[T]`, `chan[T]`, `Mutex[T]`, named `schema` / `enum`, generic `Type[T]`, tensor `f32[d1, d2, ...]`.
- **Generics & Traits (compile-time monomorphized, full Interpreter & `--native` parity):**
  - `trait Printable { fn render(self) -> str }`, `impl Printable for User { fn render(self) -> str { ... } }` (checked statically for missing methods and mismatched `self`/param/return types).
  - Generic `schema Box[T] { value: T }`, `impl[T] Box[T] { ... }`, conditional `impl[T: Printable] Printable for Box[T] { ... }`, and generic `fn id[T](x: T) -> T` or bounded `fn show[T: Printable](x: T) -> str` (called as `id[i64](1)`, `Box[i64]::new(1)`, `Box[User] { value: u }`).
- **Algebraic sum types, exhaustive matching & `?` propagation:** `enum Action { Reply(str), Empty }` (`list[Self]`/`map[K, Self]`), `match val { Action::Reply(s) => s, Action::Empty => "none" }`, Option/Result methods (`.is_some()`, `.is_none()`, `.is_ok()`, `.is_err()`, `.unwrap_or(default)`, `.ok()`, `.err()`), postfix `expr?`. Missing variants fail (`E0310`); `defer expr` / `defer { ... }` runs LIFO at scope/return/break/continue/`?`.

Variables and mutability (value semantics / copy-on-write):
- `let x = 10`: immutable.
- `var x = 10`: mutable (`x = 20`, `xs[0] = "a"`, `xs.push("b")`, `m["k"] = 1`, `m.remove("k")`, `s.field = val`).
- Empty lists and empty maps MUST have an explicit type annotation: `var items: list[str] = []`, `var counts: map[str, i64] = {}`.
- Function parameters are immutable; copy to `var copy = param` to mutate inside a function.
- Struct literals: `Answer { text: "ok", confidence: 0.9 }`.
- Methods & `impl` blocks on `schema`/`enum` (full stack: Interpreter, `--vm`, `--native`, and self-hosted `morac`):
  - `impl Counter { fn new(v: i64) -> Self { return Counter { value: v } }, fn get(self) -> i64 { return self.value }, fn inc(var self, d: i64) { self.value = self.value + d } }`.
  - Associated functions are called with `Type::fn(...)`; `Self` resolves to the target type; user methods shadow built-ins cleanly (e.g., `.len()`) and unify symbolic tensor dimensions (`f32[B, 4] -> f32[B, 2]`).
  - Methods taking `var self` require a mutable receiver (`var c = Counter::new(0); c.inc(1)` or `var` nested field/list element) and fail `E0308` on `let` bindings.

Control flow:
- `if cond { ... } else if other { ... } else { ... }`
- `while cond { ... }`
- `for item in list_val { ... }`
- `for i in 0..50 { ... }` (half-open range `0` to `49`)
- `break`, `continue`, `return expr`
- `try { ... } catch e { ... }` (`e.kind`: `"llm"`, `"http"`, `"json"`, `"shape"`, `"python"`, `"autograd"`, `"assertion"`, `"db"`, `"mcp"`, `"proc"`, `"chan"`, `"os"`, `"unix"`, `"runtime"`; `os.exit(code)` bypasses `try/catch`).

## 3. Tensor Types & Shape Checking Rules (CRITICAL)
1. **Literal dims** (`f32[4, 512]`): `zeros(4, 512)` and `rand(512, 256)` produce compile-time known shapes.
2. **Boundary & non-literal tensors REQUIRE explicit annotation on `let`/`var`**:
   - `llm.embed(docs)` (rank 2), `llm.embed_one(text)` (rank 1), `gguf.load(path, name)` (any rank), `db.load_vecs(path, table)` (rank 2), `db.load_vecs_by_keys(path, table, keys)` (rank 2), `db.get_vec(path, table, key)` (rank 1), and non-literal `zeros(n, 128)` / `rand(n, 128)` MUST be assigned to an annotated `let`/`var`, otherwise compile fails (`E0304`).
3. **Signature symbols (`N`, `D`, `Batch`) vs Runtime dims (`?N`)**:
   - In `fn f(x: f32[N, D], q: f32[D]) -> f32[N]`: bare `N`, `D` are compile-time symbolic dimensions unified per call site. Two different symbols (`A` vs `B`) in the same function cannot match in `@` or elementwise ops unless one is literal `1`.
   - NEVER put `?N` inside `fn` parameters or return types.
   - Inside a function body (`let`/`var` or `json.parse`), bare `N` is ONLY valid if `N` is a symbol in that function's own signature. Any dimension determined at runtime MUST be prefixed with `?`, e.g. `let vecs: f32[?N, 1536] = llm.embed(docs)`.
   - First `?N` binds `N` at runtime; subsequent `?N` in the same function asserts the dimension matches the bound value (error `kind == "shape"` if not).
4. **Matmul `@`**: `[M, K] @ [K, N] -> [M, N]`, `[M, K] @ [K] -> [M]`, `[K] @ [K] -> f32`, `[K] @ [K, N] -> [N]`. Mismatched `K` fails at compile time (`E0301` / `E0303`).
5. **Elementwise `+ - * /` & broadcasting**: NumPy right-aligned broadcasting (`[Batch, 256] + [256] -> [Batch, 256]`) or scalar `f32`.
6. **Tensor helpers, indexing & retrieval**: `zeros(d1, ...)`, `ones(d1, ...)`, `rand(d1, ...)`, `relu(t)`, `transpose(t2d)`, `reshape(t, d1, ...)`, `permute(t, a0, ...)`, `concat(a, b, axis)`, `split(t, axis, chunks)`, `exp(t)`, `log(t)`, `sigmoid(t)`, `silu(t)`, `tanh(t)`, `softmax(t)` (1D/2D), `argmax(t) -> i64`, `sum(t) -> f32`, `mean(t) -> f32`, `mse_loss(pred, target) -> f32` (exact same shape), `cross_entropy(logits, targets) -> f32` (exact same 2D `[B, C]` shape), `v1d[idx] -> f32`, `t.shape -> list[i64]`, plus Interpreter retrieval `l2_norm(t) -> f32|f32[N]`, `cosine_sim(a, b) -> f32|f32[N]|f32[M, N]`, `topk(scores: f32[N], k: i64) -> list[i64]`. `argmax`/`mean` on empty tensors raise runtime errors.
7. **Transformer primitives (Interpreter, `--vm`, `--native`)**:
   - `rmsnorm(x, weight, eps)`: 1D `[D]` or 2D `[S, D]` `x`, 1D `[D]` `weight`, `eps: f32`.
   - `embed(table, token_id) -> f32[D]`: looks up row `token_id: i64` from 2D `table: f32[V, D]`.
   - `rope(x, pos, theta_base)`: applies split-half RoPE rotation to 1D `[D]` or 2D `[N, D]` (`D` must be even and `> 0`; `pos: i64`; `theta_base: f32`).
   - `cache_write(cache, pos, row) -> f32[MaxSeq, D]`: returns updated cache with `row: f32[D]` written at row `pos: i64`.
   - `kv_attention(q, k_cache, v_cache, kv_len)`: scaled dot-product attention (`q` 1D `[D]` or 2D `[M, D]`, caches `[MaxSeq, D]`, `1 <= kv_len <= MaxSeq`).
   - `causal_attention(q, k, v)`: 2D `[S, D]` prefill masked self-attention across matching `q, k, v`.
8. **Autograd (reverse-mode, Interpreter, `--vm`, & `--native`)**: `autograd.reset()`, `autograd.track(w) -> w`, `autograd.detach(w) -> w`, `autograd.backward(loss: f32)`, `autograd.grad(w) -> dw` (update with `w = autograd.detach(w) - lr * autograd.grad(w)`; supports `relu`, `exp`, `log`, `sigmoid`, `silu`, `tanh`, `softmax`, `transpose`, `@`, `+ - * /`, `sum`, `mean`, `mse_loss`, `cross_entropy`, plus constant `json.parse("<lit>", f32[...])` tensors).

## 4. Builtins, Agent & Concurrency Primitives
- General: `print(v)`, `len(xs_map_or_s)` or `.len()`, `str(v)`, `int(v)`, `float(v)`, `append(xs, v)` -> new list, `xs.push(v)` (requires `var xs`). Map methods: `.get(k, default)`, `.has(k) -> bool`, `.remove(k) -> bool` (requires `var m`), `.keys() -> list[K]`, `.values() -> list[V]`.
- Testing assertions (`mora test`, raise `E0408` / `kind == "assertion"`): `assert(cond[, msg])`, `assert_eq(left, right)`, `assert_near(a, b, tol)`.
- Editor integration: `editors/` (`vscode`/Cursor/Windsurf + `package-vsix.py`, `antigravity`, `zed`, `fluxcode`, `neovim`, `helix`, `sublime`, `emacs`; powered by `mora lsp`).
- Env (`--vm` & `--native` supported): `env.get(key) -> str`, `env(key) -> str` (errors if missing), `env.get_or(key, default) -> str`.
- **Filesystem, Bytes, Process, Terminal, PTY & OS (full `--native` parity unless noted):**
  - `str.{split, contains, starts_with, ends_with, lower, upper, trim, replace, slice, join, byte_at, from_byte}`, `path.{join, dirname, basename, ext, normalize, is_abs}`, `bytes.{from_str, from_list, len, slice, concat, to_str, to_list, hex, from_hex, base64, from_base64, base64url, from_base64url, read_u16_be/le, read_u32_be/le, read_u64_be/le, write_u16_be/le, write_u32_be/le, write_u64_be/le}`, `fs.{read, write, read_bytes, write_bytes, exists, list_dir, mkdir, remove, is_dir, file_size, rename, stat, lstat, copy, temp_dir, atomic_write, glob, watch(path) -> chan[map[str, str]], walk_parallel(dir, threads) -> list[str], mmap(path) -> Bytes}`, `io.{eprint, read_line, read_exact(n) -> Bytes, write_bytes(b)}`, `os.{args, exit, pid, chmod, signal_chan(signals)}`, `proc.{run, spawn, spawn_ex, kill_tree, read_stdout, read_stderr, read_stdout_line}` (`ChildProc`: `.pid()`, `.is_alive()`, `.write()`, `.write_line()`, `.close_stdin()`, `.read_line([ms])`, `.read_stderr_line([ms])`, `.try_read_line()`, `.wait([ms])`, `.kill()`).
  - `unix.{listen, connect}` (`UnixListener`/`UnixStream`), `net.{tcp_listen, tcp_connect, tcp_connect_timeout, tls_upgrade, udp_bind}` (`TcpListener`/`TcpStream`/`UdpSocket`), `ws.{listen, connect}` (`WsListener`/`WsConn` integrated with `select`).
  - `term.{is_tty, size, enable_raw, disable_raw, enter_alt_screen, leave_alt_screen, read_event(ms)}`, `pty.{spawn, read, write, write_str, resize, pid, child_pids, output, wait, kill, close}` (POSIX).
  - `crypto.{sha256, keccak256, sha512, sha1, blake2b, hmac_sha256, hmac_sha256_bytes, sha256_bytes, ct_eq, random_bytes, random_hex, uuid4, aes_gcm_encrypt, aes_gcm_decrypt, aes_cbc_encrypt, aes_cbc_decrypt, jwt_sign, jwt_verify, hkdf_sha256, pbkdf2_sha256, scrypt, argon2id, p256_keypair, p256_sign, p256_verify, p256_ecdh, p256_pub_valid, x25519_keypair, x25519_dh, ed25519_keypair, ed25519_sign, ed25519_verify}`, `math.{pi, e, sin, cos, tan, asin, acos, atan, atan2, sqrt, pow, floor, ceil, round, abs, exp, ln, min, max, clamp}`, `regex.{is_match, match, find, find_all, replace, captures}`, `gzip.{compress, decompress}`, `zip.{create, list, extract}`, `time.{now_ms, now_iso, sleep_ms}`.
  - Official `packages/` modules (`mora-cli`, `mora-http`, `mora-mcp`, `mora-workflow`, `mora-media`, `mora-redis`, `mora-postgres`, `mora-html`, `mora-onnxruntime`, `mora-ai-router`, `mora-optim`, `mora-webview`, `mora-pqc`, `mora-protobuf`, `mora-context`, `mora-graph`, `mora-quickjs`, `mora-hls`, `mora-tls-impersonate`, `mora-raylib`, `mora-collections`, `mora-sync`, `mora-web3`, `mora-verify`, `mora-agent`); core syntax freeze & compatibility contract: `docs/stability.md`.
  - `sys.hardware() -> map[str, str]`, `safetensors.{read_header, load_bytes, save}`, `tok.{encode, decode}`, `ffi.{null, is_null, to_int, from_int, dlopen, dlsym, dlclose, bytes_ptr, bytes_from_ptr, alloc, free, read_i64, write_i64, read_f32, write_f32, read_u32, write_u32, read_u8, write_u8, read_ptr, write_ptr, callback}`, `str.{to_utf16_bytes, from_utf16_bytes}`.
- SQLite & Vectors (`E0409`): `db.{exec, exec_params, try_exec, try_exec_params, query(p, sql, Row), query_params, put_vec, get_vec, load_vecs, load_vecs_by_keys(p, t, keys), vec_keys, delete_vec}` (`get_vec`/`load_vecs`/`load_vecs_by_keys` require annotation).
- MCP Server (`E0410`): `mcp.tool(name, desc, handler)`, `mcp.serve_stdio(name, ver)`, `mcp.serve_http(addr, name, ver, [workers: i64])`, `mcp.dispatch_jsonrpc(body, name, ver) -> str`.
- JSON, TOML & YAML: `json.parse(raw, TargetType)`, `json.try_parse(raw, TargetType) -> Result[TargetType, str]` (bad JSON is an `Err`, not an abort; not for tensor targets), `toml.parse(raw, TargetType)`, `yaml.parse(raw, TargetType)`, `json.stringify(val) -> str`.
- HTTP client & server (`--native` parity):
  - Client: `http.get`, `http.post`, `http.get_bytes`, `http.post_bytes`, `http.get_json`, `http.download(url, path)`, `http.request`, `http.request_ex(method, url, opts)` (`headers`, `body`, `timeout_ms`, `follow_redirects`, `proxy`, `ca_bundle`, `impersonate` = browser TLS/HTTP2 fingerprint via libcurl-impersonate loaded from `MORA_CURL_IMPERSONATE_LIB`; interpreter and `--native` on Linux/macOS/Android, errors if the library is missing), `http.sse(url, ...) -> chan[map[str, str]]`, `http.{multipart_encode, multipart_parse, parse_cookies, cookie_header, query_param}`.
  - Server: `http.serve(addr, handler_fn, [workers: i64])` (`fn handle(req: Request) -> Response`), `http.text(status, body)`, `http.json(status, val)`, `http.response(status, ct, body, [headers])`, `http.sse_response(events_chan, [status], [headers]) -> Response`.
- GGUF (offline local quantized weights `F32`/`F16`/`BF16`/`Q8_0`/`Q4_0`/`Q4_K`/`Q4_K_M`/`Q6_K`, no API key needed):
  - Reading (`interpreter`, `--vm`, & `--native`): `gguf.meta(path: str, key: str) -> str`, `gguf.load(path: str, tensor_name: str)` -> MUST annotate `let w: f32[32, 16] = gguf.load(path, "layer0.weight")` (or `?N`; runtime `E0402` on shape mismatch). `gguf.tensors(path: str) -> list[str]` (interpreter).
  - Checkpointing (interpreter): `gguf.save(path, name, tensor, [quant])` (upserts tensor while preserving existing metadata/tensors; optional `quant` in `"f32"|"f16"|"bf16"|"q8_0"|"q4_0"|"q4_k"|"q4_k_m"|"q6_k"`, default `"f32"`), `gguf.set_meta(path, key, value_str)` (upserts metadata string).
- Python Bridge (persistent `python3` worker, JSON boundary validated, interpreter):
  - `py.eval(expr: str, TargetType) -> TargetType`, `py.call(module: str, func: str, [arg_val], TargetType) -> TargetType`.
- LLM:
  - `llm.ask(prompt) -> str`, `llm.ask(prompt, SchemaName) -> SchemaName` (strictly validated; retries up to `MORA_LLM_MAX_RETRIES`, default 2, on validation failure then raises `kind == "llm"`).
  - `llm.chat(messages: list[map[str, str]], [tools: list[map[str, str]]], [options: map[str, str]]) -> map[str, str]` (multi-turn OpenAI chat/tool calling; tool entries accept `"name"`, `"description"`, and `"schema"` or `"parameters"` JSON; options accept `"model"`, `"temperature"`, `"max_tokens"`, `"tool_choice"`, `"response_format"`; returns `"role"`, `"content"`, `"finish_reason"`, `"tool_calls"`, `"model"`, `"prompt_tokens"`, `"completion_tokens"`, `"total_tokens"`).
  - `llm.stream(prompt, [on_chunk_fn]) -> str` (SSE streaming to stdout or `fn(str)` callback; works in `try/catch` and `spawn`/`join`).
  - `llm.embed(texts: list[str])` -> annotate `let m: f32[?N, 1536] = llm.embed(texts)`.
  - `llm.embed_one(text: str)` -> annotate `let v: f32[1536] = llm.embed_one(text)`.
- Concurrency (OS threads under `--native`, async `LocalSet` in Interpreter; no `async/await` keywords):
  - `let h = spawn worker(i)` returns `Task[T]`; `let res = join(h)` returns `T` (errors surface at `join`, catchable via `try/catch`); `let mu: Mutex[i64] = sync.mutex(0)` (`mu.lock()`, `mu.unlock()`, `mu.get()`, `mu.set(v)`).
  - Typed channels `chan[T]`: `chan([cap])` / `chan.new(T, [cap])`; `.send(v)`, `.try_send(v)`, `.recv([timeout_ms]) -> Option[T]`, `.try_recv() -> Option[T]`, `.close()`, `.is_closed()`, `.len()`.
  - Multiplexed `select`: `select { ch.recv() => msg { ... }, let v = ch.recv() => expr, srv.accept() => acc { ... }, p_or_conn.read_line() => line { ... }, p.read_stderr_line() => err { ... }, timeout(ms) => { ... }, default => { ... } }`.

## 5. Short Examples

### Example 1: Compile-time Linear + ReLU
```text
fn linear_relu(x: f32[Batch, 512], w: f32[512, 256], b: f32[256]) -> f32[Batch, 256] {
    return relu(x @ w + b)
}

fn main() {
    let out = linear_relu(zeros(4, 512), rand(512, 256), zeros(256))
    print(out.shape)
}
```

### Example 2: Mini-RAG with Embeddings & Structured Answer
```text
schema Answer {
    text: str
    confidence: f32
}

fn top_doc(docs: list[str], vecs: f32[N, D], q: f32[D]) -> str {
    let scores = vecs @ q
    return docs[argmax(scores)]
}

fn main() {
    let docs = ["Open 8-17", "7 day returns"]
    let vecs: f32[?N, 1536] = llm.embed(docs)
    let q: f32[1536] = llm.embed_one("returns?")
    let ctx = top_doc(docs, vecs, q)
    let ans: Answer = llm.ask("Answer using: " + ctx, Answer)
    print(ans.text)
}
```

### Example 3: Parallel `spawn` / `join` with `try/catch`
```text
schema Tag {
    label: str
}

fn classify(item: str) -> Tag {
    return llm.ask("Classify: " + item, Tag)
}

fn main() {
    let inputs = ["bug", "feature", "docs"]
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
}
```

### Example 4: JSON & HTTP Boundary
```text
schema User {
    name: str
    age: i64
}

fn main() {
    let u = json.parse("{\"name\":\"Adi\",\"age\":20}", User)
    print(u.name)
    let mat = json.parse("[[1.0, 2.0], [3.0, 4.0]]", f32[?N, 2])
    let same = json.parse("[[5.0, 6.0], [7.0, 8.0]]", f32[?N, 2])
    print((mat + same).shape)
}
```

### Example 5: Mutable Lists & Loops
```text
fn main() {
    var nums: list[i64] = []
    for i in 0..5 {
        if i == 2 {
            continue
        }
        nums.push(i * 10)
    }
    nums[0] = 99
    print(nums)
}
```

### Example 6: HTTP Agent API Server with `while` & `http.serve`
```text
schema Pong {
    ok: bool
}

fn handle(req: Request) -> Response {
    if req.method == "GET" && req.path == "/health" {
        return http.json(200, Pong { ok: true })
    }
    return http.text(404, "not found")
}

fn main() {
    http.serve("127.0.0.1:8080", handle)
}
```

### Example 7: Autograd Training Step & Python Bridge
```text
fn main() {
    var w = autograd.track(ones(2, 2))
    let loss = mse_loss(tanh(ones(2, 2) @ w), zeros(2, 2))
    autograd.backward(loss)
    w = autograd.detach(w) - 0.1 * autograd.grad(w)
    let r = py.call("math", "sqrt", 16.0, f32)
    print(str(r) + " " + str(sum(w)))
}
```

### Example 8: Multi-file Tiny Transformer & GGUF Checkpoint
```text
import "./layers.mr"
fn main() {
    var kc = zeros(16, 32)
    var vc = zeros(16, 32)
    let x = embed(ones(8, 32), 0)
    let r = rope(rmsnorm(x, ones(32), 0.00001), 0, 10000.0)
    kc = cache_write(kc, 0, r)
    vc = cache_write(vc, 0, x)
    let out = kv_attention(r, kc, vc, 1) + swiglu_ffn(x, ones(32, 64), ones(32, 64), ones(64, 32))
    gguf.save("out.gguf", "hidden", ones(2, 16), "q8_0")
    fs.write("done.txt", str(sum(out)))
}
```

## 6. Common Mistakes
- Writing semicolons or `async`/`await` or `catch (e)` with parens (use `catch e { ... }`).
- Writing `let vecs = llm.embed(docs)` without `: f32[?N, D]`.
- Writing `let vecs: f32[N, 1536] = llm.embed(docs)` without `?` before `N`.
- Mutating a `let` binding or calling a `var self` method on a `let` receiver (`let c = Counter::new(0); c.inc(1)`) instead of `var`.
- Ignoring the return value of `cache_write(kc, pos, k)` instead of `kc = cache_write(kc, pos, k)`.
- Passing an odd feature dimension `D` to `rope(...)`, or leaving circular imports (`E0204`).
- Creating an empty list or map without type annotation (`var xs = []` or `let m = {}` instead of `var xs: list[str] = []` / `let m: map[str, i64] = {}`).
- Passing different `K` dimensions to `@` (`f32[4, 512] @ f32[256, 128]`).
