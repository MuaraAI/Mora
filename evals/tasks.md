# Mora v0.5 AI Agent Evaluation Tasks

> Language: **English** | [Bahasa Indonesia](tasks_ID.md)

Write valid Mora (`.mr`) programs for the 12 tasks below using ONLY [`SKILL.md`](../SKILL.md) (or the modular skills installed via `npx skills add muaraai/mora` in [`skills/`](../skills/mora/SKILL.md)) as reference.
Verify each solution with `mora check <file.mr>`, `mora run <file.mr>`, and (for non-LLM/non-async-only tasks) `mora build --native -o <bin> <file.mr>`.

## Task 1: Two-Layer MLP Forward Pass (Compile-Time Shape Check)
Write a program defining `fn mlp(x: f32[Batch, 128], w1: f32[128, 64], b1: f32[64], w2: f32[64, 10], b2: f32[10]) -> f32[Batch, 10]` that computes `relu(x @ w1 + b1) @ w2 + b2`. In `main()`, allocate `x = zeros(3, 128)`, `w1 = rand(128, 64)`, `b1 = zeros(64)`, `w2 = rand(64, 10)`, `b2 = zeros(10)`, call `mlp`, and print the resulting `.shape`.

## Task 2: Runtime Tensor Boundary & `?N` Consistency Check
Write a program that parses two JSON matrices using `json.parse`:
- Matrix `a` from `[[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]` annotated as `f32[?Rows, 3]`
- Matrix `b` from `[[1.0, 1.0, 1.0], [2.0, 2.0, 2.0]]` annotated as `f32[?Rows, 3]`
Compute `let c = a + b` and print `c.shape` and `sum(c)`. Then inside a `try { ... } catch e { ... }`, parse `[[9.0, 9.0, 9.0]]` as `f32[?Rows, 3]` and print `e.kind`.

## Task 3: Structured LLM Classification with Retry-Safe `try/catch`
Define a `schema Ticket { category: str, priority: i64 }`. Write `fn triage(msg: str) -> Ticket` that calls `llm.ask("Triage support ticket: " + msg, Ticket)`. In `main()`, call `triage("Cannot log in")` inside `try { ... } catch e { ... }`, printing `ticket.category` on success or `"fallback:" + e.kind` on failure.

## Task 4: Mini-RAG Helper with Symbolic Shapes
Define `schema Reply { answer: str }`. Write `fn best_match(docs: list[str], embs: f32[N, D], query: f32[D]) -> str` that computes `embs @ query` and returns `docs[argmax(scores)]`. In `main()`, create a 2-item `docs` list, embed `docs` with `llm.embed` (`f32[?N, 4]`), embed `"hello"` with `llm.embed_one` (`f32[4]`), find `best_match`, call `llm.ask("Context: " + ctx, Reply)`, and print `reply.answer`.

## Task 5: Concurrent Fan-Out with `spawn` and `join`
Define `schema Summary { id: i64, text: str }`. Write `fn fetch_summary(id: i64) -> Summary` that calls `llm.ask("Summarize #" + str(id), Summary)`. In `main()`, spawn 5 calls (`0..5`) into a mutable `list[Task[Summary]]`, join all tasks inside a loop (catching errors per task with `try/catch`), and print the count of succeeded tasks.

## Task 6: Algebraic `enum`, Exhaustive `match`, Postfix `?` & `impl` Methods
Define `enum ParseErr { Empty, BadInput(str) }` and `schema Counter { value: i64 }`. Implement `impl Counter` with `fn new(v: i64) -> Self`, `fn inc(var self, d: i64)`, and `fn get(self) -> i64`. Write `fn parse_nonempty(s: str) -> Result[str, ParseErr]` returning `Result::Err(ParseErr::Empty)` when `s == ""` and `Result::Ok(s)` otherwise, plus `fn process(s: str) -> Result[str, ParseErr]` using postfix `?`. In `main()`, mutate a `var c = Counter::new(1)`, call `c.inc(4)`, match `process("ok")` and `process("")`, and verify both `mora run` and `mora build --native`.

## Task 7: Parametric Generics, `trait`, Conditional `impl` & Trait Bounds
Define `trait Printable { fn render(self) -> str }`, `schema User { name: str }` implementing `Printable`, and generic `schema Box[T] { value: T }` with `impl[T] Box[T]` (`new`, `get`) and conditional `impl[T: Printable] Printable for Box[T]`. Write generic `fn identity[T](x: T) -> T` and bounded `fn render_pair[T: Printable](a: T, b: T) -> str`. In `main()`, instantiate `Box[i64]` and `Box[User]`, call `identity[i64]` and `render_pair[User]`, and verify Interpreter vs `mora build --native` parity.

## Task 8: Binary `Bytes`, Bitwise, LIFO `defer`, Extended Crypto, `regex`, `yaml`, & `gzip`/`zip`
Write a program that:
- Uses `defer` inside a helper function to trace LIFO cleanup order.
- Computes `(0xF0 & 0x3C) | (1 << 2)`, converts `"mora-v05"` via `bytes.from_str`, encrypts/decrypts with `crypto.aes_gcm_encrypt` / `crypto.aes_gcm_decrypt`, hashes with `crypto.argon2id`, and signs/verifies with `crypto.p256_keypair` / `crypto.p256_sign` / `crypto.p256_verify`.
- Parses a YAML string with `yaml.parse`, matches a pattern with `regex.captures`, and round-trips bytes with `gzip.compress` / `gzip.decompress`.
Verify Interpreter vs `mora build --native` parity.

## Task 9: `chan[T]`, `Mutex[T]`, `select` & Non-Blocking SSE Server (`http.sse_response`)
Write a program with a `Mutex[i64]` (`sync.mutex(0)`) updated across `spawn`ed workers, a `chan[str]` multiplexed in `select` with `timeout(500)`, and an `http.serve` handler returning `http.sse_response(ch, 200)` on `/events` alongside `http.request_ex` (with `timeout_ms` / `follow_redirects`) consuming the local endpoint. Verify Interpreter vs `mora build --native` parity.

## Task 10: Raw TCP/UDP (`net.*`) & Full-Duplex WebSocket (`ws.*`) Multiplexing
Write a program that binds a TCP listener (`net.tcp_listen("127.0.0.1:0")`) or WebSocket server (`ws.listen("127.0.0.1:0")`), connects a client (`net.tcp_connect` / `ws.connect`), exchanges a message using `select` (`recv_msg()` / `accept()`), and closes cleanly. Verify Interpreter vs `mora build --native` parity.

## Task 11: Terminal, POSIX PTY & Native File Watcher (`term.*`, `pty.*`, `fs.watch`, `fs.walk_parallel`)
Write a program that queries `term.size()`, walks a temporary directory with `fs.walk_parallel(dir, 4)`, watches a directory with `fs.watch(dir)` inside `select` while creating a file in a `spawn`ed task, and (on POSIX) spawns a `pty.spawn("sh", ["-c", "echo ready; exit 0"], 80, 24)` reading `pty.output(p)` via `select` and waiting with `pty.wait(p, 2000)`. Verify Interpreter vs `mora build --native` parity.

## Task 12: AI/Systems Bridge & C-ABI FFI (`sys.hardware`, `fs.mmap`, `safetensors`, `tok`, `ffi.dlopen`)
Write a program that inspects `sys.hardware()`, saves and loads a tensor checkpoint via `safetensors.save` / `safetensors.read_header` / `safetensors.load_bytes` (plus `fs.mmap`), encodes/decodes text via `tok.encode` / `tok.decode`, and tests `ffi.bytes_ptr` / `ffi.bytes_from_ptr` alongside `ffi.dlopen` / `ffi.dlsym` / `ffi.dlclose`. Verify Interpreter vs `mora build --native` parity (and optionally export a `.a` + `.h` via `mora build --staticlib`).
