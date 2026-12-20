// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use serde_json::{json, Value};

pub(super) fn builtin_hover_doc(name: &str) -> Option<&'static str> {
    match name {
        "rmsnorm" => Some("```mora\nfn rmsnorm(x: f32[.., D], weight: f32[D], eps: f32) -> f32[.., D]\n```\nRoot Mean Square normalization across the trailing dimension `D`."),
        "silu" => Some("```mora\nfn silu(x: f32[..]) -> f32[..]\n```\nSigmoid Linear Unit activation `x * sigmoid(x)`. Differentiable via `autograd`."),
        "rope" => Some("```mora\nfn rope(x: f32[.., D], pos: i64, theta_base: f32) -> f32[.., D]\n```\nSplit-half Rotary Position Embedding rotation (`D` must be even and > 0)."),
        "embed" => Some("```mora\nfn embed(table: f32[Vocab, D], token_id: i64) -> f32[D]\n```\nLooks up embedding row `token_id` from weight table `[Vocab, D]`."),
        "cache_write" => Some("```mora\nfn cache_write(cache: f32[MaxSeq, D], pos: i64, row: f32[D]) -> f32[MaxSeq, D]\n```\nReturns updated KV cache with `row` written at `pos`."),
        "kv_attention" => Some("```mora\nfn kv_attention(q: f32[.., D], k_cache: f32[MaxSeq, D], v_cache: f32[MaxSeq, D], kv_len: i64) -> f32[.., D]\n```\nScaled dot-product attention over `0..kv_len` entries of the KV cache."),
        "causal_attention" => Some("```mora\nfn causal_attention(q: f32[S, D], k: f32[S, D], v: f32[S, D]) -> f32[S, D]\n```\nLower-triangular causally masked self-attention for sequence length `S`."),
        "zeros" | "ones" | "rand" => Some("```mora\nfn zeros|ones|rand(d1, ...) -> f32[d1, ...]\n```\nCreate an `f32` tensor. Non-literal dimensions require explicit `let/var` type annotation (`E0304`)."),
        "relu" | "exp" | "log" | "sigmoid" | "tanh" | "softmax" | "transpose" => Some("```mora\nBuilt-in differentiable tensor transform\n```\nPreserves shape compile-time checks (1D/2D for `softmax`, 2D for `transpose`)."),
        "reshape" => Some("```mora\nreshape(t: f32[...], d1: i64, ...) -> f32[d1, ...]\n```\nReshapes a tensor while preserving total element count (Interpreter, `--vm`, `--native`)."),
        "permute" => Some("```mora\npermute(t: f32[...], a0: i64, ...) -> f32[...]\n```\nPermutes tensor axes according to literal axis indices (Interpreter, `--vm`, `--native`)."),
        "concat" => Some("```mora\nconcat(a: f32[...], b: f32[...], axis: i64) -> f32[...]\n```\nConcatenates two tensors along `axis` with compile-time shape verification (Interpreter, `--vm`, `--native`)."),
        "split" => Some("```mora\nsplit(t: f32[...], axis: i64, chunks: i64) -> list[f32[...]]\n```\nSplits a tensor into `chunks` equal slices along `axis` (Interpreter, `--vm`, `--native`)."),
        "argmax" => Some("```mora\nfn argmax(t: f32[..]) -> i64\n```\nReturns flat index of maximum tensor element."),
        "l2_norm" => Some("```mora\nfn l2_norm(t: f32[D] | f32[N, D]) -> f32 | f32[N]\n```\nComputes L2 norm of a 1D vector or per-row L2 norms of a 2D matrix."),
        "cosine_sim" => Some("```mora\nfn cosine_sim(a: f32[..], b: f32[..]) -> f32 | f32[N] | f32[M, N]\n```\nCosine similarity across 1D/1D, [N, D]/[D], or [M, D]/[N, D] tensors (0.0 for zero vectors)."),
        "topk" => Some("```mora\nfn topk(scores: f32[N], k: i64) -> list[i64]\n```\nReturns top min(k, N) indices sorted descending by score."),
        "sum" | "mean" => Some("```mora\nfn sum|mean(t: f32[..]) -> f32\n```\nReduces tensor elements to scalar `f32`."),
        "mse_loss" | "cross_entropy" => Some("```mora\nfn mse_loss|cross_entropy(pred: f32[..], target: f32[..]) -> f32\n```\nScalar training loss requiring identical shapes (`2D` for `cross_entropy`)."),
        "assert" => Some("```mora\nfn assert(cond: bool, [msg: str]) -> void\n```\nFails the active test or execution with `E0408` if `cond` is `false`."),
        "assert_eq" => Some("```mora\nfn assert_eq(left: T, right: T) -> void\n```\nFails with `E0408` if two values of identical type `T` are not equal."),
        "assert_near" => Some("```mora\nfn assert_near(a: f32, b: f32, tol: f32) -> void\n```\nFails with `E0408` if `|a - b| > tol` or values are non-finite."),
        "print" => Some("```mora\nfn print(value: any) -> void\n```\nPrints a formatted value line to stdout."),
        "len" => Some("```mora\nfn len(value: str | list[T] | map[K, V] | f32[..]) -> i64\n```\nReturns string character count, list/map entry count, or leading tensor dimension."),
        "spawn" | "join" => Some("```mora\nspawn call(..) -> Task[T]  |  join(task: Task[T]) -> T\n```\nStructured single-threaded async concurrency over Tokio `LocalSet`."),
        "map" => Some("```mora\nmap[K, V]\n```\nOrdered hash/tree map with `str`, `i64`, or `bool` keys and CoW value semantics."),
        "Option" => Some("```mora\nOption[T]\n```\nNullable sum type with variants `Some(T)` and `None`. Methods: `.is_some()`, `.is_none()`, `.unwrap_or(default)`."),
        "Result" => Some("```mora\nResult[T, E]\n```\nError-handling sum type with variants `Ok(T)` and `Err(E)`. Methods: `.is_ok()`, `.is_err()`, `.unwrap_or(default)`, `.ok()`, `.err()`."),
        "Some" | "None" => Some("```mora\nSome(val) -> Option[T]  |  None: Option[T]\n```\nConstructors for the built-in `Option[T]` sum type."),
        "Ok" | "Err" => Some("```mora\nOk(val) -> Result[T, E]  |  Err(err) -> Result[T, E]\n```\nConstructors for the built-in `Result[T, E]` sum type."),
        "enum" => Some("```mora\nenum Name { Variant, Payload(T1, T2) }\n```\nDeclares a tagged union (sum type) matched exhaustively via `match`."),
        "impl" => Some("```mora\nimpl Target {\n    fn assoc() -> Self { ... }\n    fn read(self) -> T { ... }\n    fn mutate(var self, v: U) { ... }\n}\n```\nDefines associated functions and methods (`self` / `var self`) on a `schema` or `enum`."),
        "match" => Some("```mora\nmatch expr { Pattern => body }\n```\nExhaustive pattern matching over `enum`, `Option`, `Result`, `bool`, `i64`, and `str`."),
        "ProcResult" => Some("```mora\nschema ProcResult { status: i64, stdout: str, stderr: str }\n```\nCaptured exit status, stdout, and stderr returned by `proc.run(...)`."),
        "ChildProc" => Some("```mora\nChildProc\n```\nBidirectional subprocess handle returned by `proc.spawn(...)` with `.write_line()`, `.read_line()`, `.read_stderr_line()`, `.try_read_line()`, `.close_stdin()`, `.wait()`, `.kill()`, `.pid()`, `.is_alive()`."),
        "UnixListener" => Some("```mora\nUnixListener\n```\nUnix domain socket listener returned by `unix.listen(path, [mode])` with `.accept([timeout_ms]) -> Option[UnixStream]`, `.close()`, `.path()`."),
        "UnixStream" => Some("```mora\nUnixStream\n```\nConnected Unix domain socket stream with `.read_line([timeout_ms]) -> Option[str]`, `.write(s)`, `.write_line(s)`, `.close()`, `.path()`."),
        "Ptr" => Some("```mora\nPtr\n```\nOpaque C pointer (`void *`) for `extern fn` FFI handles and `ffi.callback(...)` trampolines."),
        "Bytes" => Some("```mora\nBytes\n```\nZero-copy CoW byte buffer/slice type. Constructors: `bytes.alloc`, `bytes.from_str`, `bytes.from_list`, `bytes.from_hex`, `bytes.from_base64`, `bytes.from_base64url`. Methods: `.len()`, `.get(i)`, `.slice(s, e)`, `.concat(b)`, `.push(byte)`, `.append(b)`, `.clear()`, `.to_str()`, `.to_hex()`, `.to_base64()`, `.to_base64url()`, `.to_list()`."),
        "defer" => Some("```mora\ndefer expr  |  defer { ... }\n```\nSchedules cleanup to execute in LIFO order when the surrounding lexical block exits (normal fallthrough, `return`, `break`, `continue`, or `?`)."),
        "chan" => Some("```mora\nchan[T]\n```\nTyped FIFO channel created with `chan([cap])` or `chan.new(T, [cap])`. Methods: `.send(v)`, `.try_send(v)`, `.recv([timeout_ms])`, `.try_recv()`, `.close()`, `.is_closed()`, `.len()`."),
        "select" => Some("```mora\nselect { ch.recv() => msg { ... }, proc.read_line() => line { ... }, timeout(ms) => { ... }, default => { ... } }\n```\nFair multiplexed wait over channels, child process stdout/stderr pipes, timeouts, and optional `default`."),
        "llm" => Some("`llm` namespace: `llm.ask`, `llm.stream`, `llm.embed`, `llm.embed_one`, `llm.chat`, `llm.decide`, `llm.decide_many`."),
        "calibrate" => Some("`calibrate` namespace: `calibrate.softmax`, `calibrate.temperature_scale`, `calibrate.ece`, `calibrate.brier`, `calibrate.nll`, `calibrate.ordinal_probs`, `calibrate.rlcd_contrast`."),
        "Calibrated" => Some("```mora\nCalibrated[T] { value: T, confidence: f64, probs: map[str, f64], logits: list[f64], temperature: f64 }\n```\nCalibrated decision wrapper returned by `llm.decide` and `llm.decide_many`. Methods: `.is_confident(threshold)`, `.entropy()`, `.with_temperature(T)`, `.top_k(k)`."),
        "sync" => Some("`sync` namespace: `sync.mutex(init) -> Mutex[T]`, `sync.rwlock(init) -> RwLock[T]`, `sync.atomic_i64(init) -> AtomicI64`, `sync.atomic_bool(init) -> AtomicBool`, `sync.atomic_f64(init) -> AtomicF64`."),
        "Mutex" => Some("```mora\nMutex[T]\n```\nReentrant mutex created with `sync.mutex(init)`. Methods: `.get()`, `.set(v)`, `.swap(v)`, `.lock()`, `.unlock()`, `.try_lock()`."),
        "RwLock" => Some("```mora\nRwLock[T]\n```\nReader-writer lock created with `sync.rwlock(init)`. Reader methods: `.read_lock()`, `.read_unlock()`, `.try_read_lock()`; writer methods: `.write_lock()`, `.write_unlock()`, `.try_write_lock()`; value methods: `.get()`, `.set(v)`, `.swap(v)`."),
        "AtomicI64" => Some("```mora\nAtomicI64\n```\nLock-free i64 created with `sync.atomic_i64(init)`. Methods: `.load()`, `.store(v)`, `.swap(v)`, `.compare_exchange(cur, new) -> bool`, `.fetch_add/sub/and/or/xor(v) -> i64`."),
        "AtomicBool" => Some("```mora\nAtomicBool\n```\nLock-free bool created with `sync.atomic_bool(init)`. Methods: `.load()`, `.store(v)`, `.swap(v)`, `.compare_exchange(cur, new) -> bool`."),
        "AtomicF64" => Some("```mora\nAtomicF64\n```\nLock-free f64 created with `sync.atomic_f64(init)`. Methods: `.load()`, `.store(v)`, `.swap(v)`, `.compare_exchange(cur, new) -> bool`."),
        "Request" => Some("```mora\nRequest { method: str, path: str, query: str, body: str, headers: map[str, str] }\n```\nIncoming HTTP request passed to `http.serve(...)` handlers. Use `req.header(name)` for case-insensitive lookup."),
        "Response" => Some("```mora\nResponse { status: i64, body: str, content_type: str, headers: map[str, str] }\n```\nHTTP response returned by `http.request(...)` or constructed via `http.text`, `http.json`, or `http.response`. Use `resp.header(name)` for case-insensitive lookup."),
        "http" => Some("`http` namespace: `http.get`, `http.post`, `http.get_json`, `http.request`, `http.sse`, `http.serve`, `http.text`, `http.json`, `http.response`, `http.query_param`."),
        "json" => Some("`json` namespace: `json.parse(raw, Type)`, `json.try_parse(raw, Type)`, `json.stringify(val)`."),
        "toml" => Some("`toml` namespace: `toml.parse(raw, Type)`."),
        "yaml" => Some("`yaml` namespace: `yaml.parse(raw, Type)`."),
        "fs" => Some("`fs` namespace: `fs.read`, `fs.write`, `fs.read_bytes`, `fs.write_bytes`, `fs.mmap`, `fs.exists`, `fs.list_dir`, `fs.mkdir`, `fs.remove`, `fs.is_dir`, `fs.file_size`, `fs.rename`, `fs.watch`, `fs.walk_parallel`."),
        "bytes" => Some("`bytes` namespace: `bytes.alloc`, `bytes.from_str`, `bytes.from_list`, `bytes.from_hex`, `bytes.from_base64`, `bytes.from_base64url`, `bytes.read_u16_le/be`, `bytes.write_u16_le/be`, `bytes.read_varint`, `bytes.write_varint`, `bytes.read_varlong`, `bytes.write_varlong`."),
        "env" => Some("`env` namespace: `env.get`, `env.get_or`."),
        "gguf" => Some("`gguf` namespace: `gguf.load`, `gguf.meta`, `gguf.tensors`, `gguf.save`, `gguf.set_meta`."),
        "autograd" => Some("`autograd` namespace: `autograd.reset`, `autograd.track`, `autograd.detach`, `autograd.backward`, `autograd.grad`."),
        "py" => Some("`py` namespace: `py.eval(expr, Type)`, `py.call(module, func, [arg], Type)`."),
        "mcp" => Some("`mcp` namespace: `mcp.tool`, `mcp.serve_stdio`, `mcp.serve_http`, `mcp.dispatch_jsonrpc`."),
        "db" => Some("`db` namespace: `db.exec`, `db.exec_params`, `db.query`, `db.query_params`, `db.put_vec`, `db.get_vec`, `db.load_vecs`, `db.load_vecs_by_keys`, `db.vec_keys`, `db.delete_vec`."),
        "str" => Some("`str` namespace: `str.split`, `str.contains`, `str.starts_with`, `str.ends_with`, `str.lower`, `str.upper`, `str.trim`, `str.replace`, `str.slice`, `str.join`, `str.byte_at`, `str.from_byte`."),
        "time" => Some("`time` namespace: `time.now_ms`, `time.now_iso`, `time.sleep_ms`."),
        "crypto" => Some("`crypto` namespace: `crypto.sha256`, `crypto.sha1`, `crypto.hmac_sha256`, `crypto.jwt_sign`, `crypto.jwt_verify`, `crypto.aes_gcm_encrypt`, `crypto.aes_gcm_decrypt`, `crypto.aes_cbc_encrypt`, `crypto.aes_cbc_decrypt`, `crypto.aes_cfb8_encrypt`, `crypto.aes_cfb8_decrypt`, `crypto.hkdf_sha256`, `crypto.pbkdf2_sha256`, `crypto.scrypt`, `crypto.argon2id`, `crypto.p256_keypair`, `crypto.p256_sign`, `crypto.p256_verify`, `crypto.p256_ecdh`, `crypto.ct_eq`, `crypto.random_hex`, `crypto.uuid4`."),
        "regex" => Some("`regex` namespace: `regex.is_match`, `regex.match`, `regex.find`, `regex.find_all`, `regex.replace`, `regex.captures` (O(nm) Thompson NFA)."),
        "url" => Some("`url` namespace: `url.parse`, `url.encode`, `url.decode`, `url.build_query` (RFC 3986)."),
        "gzip" => Some("`gzip` namespace: `gzip.compress(data)`, `gzip.decompress(data)`."),
        "zip" => Some("`zip` namespace: `zip.create(entries)`, `zip.extract(archive)`, `zip.list(archive)`."),
        "io" => Some("`io` namespace: `io.eprint`, `io.read_line`, `io.read_exact`, `io.write_bytes`."),
        "os" => Some("`os` namespace: `os.args`, `os.exit`, `os.pid`, `os.chmod`, `os.signal_chan`."),
        "proc" => Some("`proc` namespace: `proc.run`, `proc.spawn`."),
        "unix" => Some("`unix` namespace: `unix.listen`, `unix.connect`."),
        "net" => Some("`net` namespace: `net.tcp_listen`, `net.tcp_connect`, `net.tcp_connect_timeout`, `net.tls_upgrade`, `net.udp_bind`, `net.dns_lookup`, `net.tls_connect`."),
        "ws" => Some("`ws` namespace: `ws.listen`, `ws.connect`."),
        "term" => Some("`term` namespace: `term.is_tty`, `term.size`, `term.enable_raw`, `term.disable_raw`, `term.enter_alt_screen`, `term.leave_alt_screen`, `term.read_event`."),
        "pty" => Some("`pty` namespace: `pty.spawn`, `pty.read`, `pty.write`, `pty.write_str`, `pty.output`, `pty.resize`, `pty.pid`, `pty.is_alive`, `pty.child_pids`, `pty.wait`, `pty.kill`, `pty.close`."),
        "sys" => Some("`sys` namespace: `sys.hardware()` -> map[str, str]."),
        "safetensors" => Some("`safetensors` namespace: `safetensors.read_header`, `safetensors.load_bytes`, `safetensors.save`."),
        "tok" => Some("`tok` namespace: `tok.encode`, `tok.decode` (BPE tokenizer)."),
        "ffi" => Some("`ffi` namespace: `ffi.null`, `ffi.is_null`, `ffi.to_int`, `ffi.from_int`, `ffi.callback`, `ffi.dlopen`, `ffi.dlsym`, `ffi.dlclose`, `ffi.bytes_ptr`, `ffi.bytes_from_ptr`."),
        _ => None,
    }
}

pub(super) fn namespace_member_doc(ns: &str, member: &str) -> Option<&'static str> {
    match (ns, member) {
        ("llm", "ask") => Some("```mora\nllm.ask(prompt: str, [Schema]) -> str | Schema\n```"),
        ("llm", "stream") => Some("```mora\nllm.stream(prompt: str, [fn(str) -> void]) -> str\n```"),
        ("llm", "embed") => Some("```mora\nllm.embed(texts: list[str]) -> f32[?N, D]  (requires let/var annotation)\n```"),
        ("llm", "embed_one") => Some("```mora\nllm.embed_one(text: str) -> f32[D]  (requires let/var annotation)\n```"),
        ("llm", "chat") => Some("```mora\nllm.chat(messages: list[map[str, str]], [tools: list[map[str, str]]], [options: map[str, str]]) -> map[str, str]\n```\nMulti-turn OpenAI chat/tool-calling helper returning `role`, `content`, `finish_reason`, `tool_calls`, `model`, `prompt_tokens`, `completion_tokens`, `total_tokens`."),
        ("llm", "decide") => Some("```mora\nllm.decide(prompt: str, Target, [options: map[str, str]]) -> Calibrated[Target]\n```\nConstrained typed decision over unit-variant `enum`, `bool`, `f64`/`f32`/`i64`, or `schema`, returning `Calibrated[Target]` with calibrated `confidence`, `probs`, and `logits`."),
        ("llm", "decide_many") => Some("```mora\nllm.decide_many(context: str, questions: list[str], Target, [options: map[str, str]]) -> list[Calibrated[Target]]\n```\nSingle-pass multi-question decision primitive evaluating multiple questions against one shared context."),
        ("calibrate", "softmax") => Some("```mora\ncalibrate.softmax(logits: list[f64], [temperature: f64]) -> list[f64]\n```"),
        ("calibrate", "temperature_scale") => Some("```mora\ncalibrate.temperature_scale(logits: list[list[f64]], labels: list[i64], [lr: f64, steps: i64]) -> f64\n```"),
        ("calibrate", "ece") => Some("```mora\ncalibrate.ece(probs: list[list[f64]], labels: list[i64], [bins: i64]) -> f64\n```"),
        ("calibrate", "brier") => Some("```mora\ncalibrate.brier(probs: list[list[f64]], labels: list[i64]) -> f64\n```"),
        ("calibrate", "nll") => Some("```mora\ncalibrate.nll(probs: list[list[f64]], labels: list[i64]) -> f64\n```"),
        ("calibrate", "ordinal_probs") => Some("```mora\ncalibrate.ordinal_probs(threshold_logits: list[f64]) -> list[f64]\n```"),
        ("calibrate", "rlcd_contrast") => Some("```mora\ncalibrate.rlcd_contrast(pos_logits: list[f64], neg_logits: list[f64], [alpha: f64, temperature: f64]) -> list[f64]\n```"),
        ("gguf", "load") => Some("```mora\ngguf.load(path: str, name: str) -> f32[..]  (requires annotation; F32/F16/BF16/Q8_0/Q4_0/Q4_K/Q4_K_M/Q6_K)\n```"),
        ("gguf", "meta") => Some("```mora\ngguf.meta(path: str, key: str) -> str\n```"),
        ("gguf", "tensors") => Some("```mora\ngguf.tensors(path: str) -> list[str]\n```"),
        ("gguf", "save") => Some("```mora\ngguf.save(path: str, name: str, tensor: f32[..], [quant: str]) -> void  (f32/f16/bf16/q8_0/q4_0/q4_k/q4_k_m/q6_k)\n```"),
        ("gguf", "set_meta") => Some("```mora\ngguf.set_meta(path: str, key: str, value: str) -> void\n```"),
        ("fs", "read") => Some("```mora\nfs.read(path: str) -> str\n```"),
        ("fs", "write") => Some("```mora\nfs.write(path: str, content: str) -> void\n```"),
        ("fs", "read_bytes") => Some("```mora\nfs.read_bytes(path: str) -> Bytes\n```"),
        ("fs", "write_bytes") => Some("```mora\nfs.write_bytes(path: str, data: Bytes) -> void\n```"),
        ("bytes", "alloc") => Some("```mora\nbytes.alloc(n: i64) -> Bytes\n```"),
        ("bytes", "from_str") => Some("```mora\nbytes.from_str(s: str) -> Bytes\n```"),
        ("bytes", "from_list") => Some("```mora\nbytes.from_list(xs: list[i64]) -> Bytes\n```"),
        ("bytes", "from_hex") => Some("```mora\nbytes.from_hex(s: str) -> Bytes\n```"),
        ("bytes", "from_base64") => Some("```mora\nbytes.from_base64(s: str) -> Bytes\n```"),
        ("bytes", "from_base64url") => Some("```mora\nbytes.from_base64url(s: str) -> Bytes\n```"),
        ("bytes", "write_varint") => Some("```mora\nbytes.write_varint(val: i64) -> Bytes\n```\nSigned zigzag VarInt (max 5 bytes); pair with `bytes.read_varint`."),
        ("bytes", "write_varlong") => Some("```mora\nbytes.write_varlong(val: i64) -> Bytes\n```\nSigned zigzag VarLong (max 10 bytes); pair with `bytes.read_varlong`."),
        ("bytes", "read_varint") => Some("```mora\nbytes.read_varint(b: Bytes, offset: i64) -> i64\n```"),
        ("bytes", "read_varlong") => Some("```mora\nbytes.read_varlong(b: Bytes, offset: i64) -> i64\n```"),
        ("fs", "exists") => Some("```mora\nfs.exists(path: str) -> bool\n```"),
        ("fs", "list_dir") => Some("```mora\nfs.list_dir(path: str) -> list[str]\n```"),
        ("fs", "mkdir") => Some("```mora\nfs.mkdir(path: str) -> void\n```"),
        ("fs", "remove") => Some("```mora\nfs.remove(path: str) -> void\n```"),
        ("fs", "is_dir") => Some("```mora\nfs.is_dir(path: str) -> bool\n```"),
        ("fs", "file_size") => Some("```mora\nfs.file_size(path: str) -> i64\n```"),
        ("fs", "rename") => Some("```mora\nfs.rename(src: str, dst: str) -> void\n```"),
        ("fs", "watch") => Some("```mora\nfs.watch(path: str) -> chan[map[str, str]]\n```"),
        ("fs", "walk_parallel") => Some("```mora\nfs.walk_parallel(root: str, [threads: i64]) -> list[str]\n```"),
        ("fs", "mmap") => Some("```mora\nfs.mmap(path: str) -> Bytes\n```"),
        ("sys", "hardware") => Some("```mora\nsys.hardware() -> map[str, str]\n```"),
        ("safetensors", "read_header") => Some("```mora\nsafetensors.read_header(path: str) -> str\n```"),
        ("safetensors", "load_bytes") => Some("```mora\nsafetensors.load_bytes(path: str, name: str) -> Bytes\n```"),
        ("safetensors", "save") => Some("```mora\nsafetensors.save(path: str, dtypes: map[str, str], shapes: map[str, list[i64]], tensors: map[str, Bytes]) -> void\n```"),
        ("tok", "encode") => Some("```mora\ntok.encode(text: str, vocab: map[str, i64], merges: list[str]) -> list[i64]\n```"),
        ("tok", "decode") => Some("```mora\ntok.decode(ids: list[i64], vocab: map[str, i64]) -> str\n```"),
        ("term", "is_tty") => Some("```mora\nterm.is_tty() -> bool\n```"),
        ("term", "size") => Some("```mora\nterm.size() -> list[i64]\n```"),
        ("term", "enable_raw") => Some("```mora\nterm.enable_raw() -> bool\n```"),
        ("term", "disable_raw") => Some("```mora\nterm.disable_raw() -> void\n```"),
        ("term", "enter_alt_screen") => Some("```mora\nterm.enter_alt_screen() -> void\n```"),
        ("term", "leave_alt_screen") => Some("```mora\nterm.leave_alt_screen() -> void\n```"),
        ("term", "read_event") => Some("```mora\nterm.read_event(timeout_ms: i64) -> Option[map[str, str]]\n```"),
        ("pty", "spawn") => Some("```mora\npty.spawn(cmd: str, args: list[str], [cols: i64], [rows: i64]) -> i64\n```"),
        ("pty", "read") => Some("```mora\npty.read(id: i64, max_bytes: i64, [timeout_ms: i64]) -> Option[Bytes]\n```"),
        ("pty", "write") => Some("```mora\npty.write(id: i64, data: Bytes) -> i64\n```"),
        ("pty", "write_str") => Some("```mora\npty.write_str(id: i64, text: str) -> i64\n```"),
        ("pty", "output") => Some("```mora\npty.output(id: i64) -> chan[Bytes]\n```"),
        ("pty", "resize") => Some("```mora\npty.resize(id: i64, cols: i64, rows: i64) -> bool\n```"),
        ("pty", "pid") => Some("```mora\npty.pid(id: i64) -> i64\n```"),
        ("pty", "is_alive") => Some("```mora\npty.is_alive(id: i64) -> bool\n```"),
        ("pty", "child_pids") => Some("```mora\npty.child_pids(id: i64) -> list[i64]\n```"),
        ("pty", "wait") => Some("```mora\npty.wait(id: i64, [timeout_ms: i64]) -> i64\n```"),
        ("pty", "kill") => Some("```mora\npty.kill(id: i64) -> void\n```"),
        ("pty", "close") => Some("```mora\npty.close(id: i64) -> void\n```"),
        ("str", "split") => Some("```mora\nstr.split(text: str, sep: str) -> list[str]\n```"),
        ("str", "contains") => Some("```mora\nstr.contains(text: str, pat: str) -> bool\n```"),
        ("str", "starts_with") => Some("```mora\nstr.starts_with(text: str, prefix: str) -> bool\n```"),
        ("str", "ends_with") => Some("```mora\nstr.ends_with(text: str, suffix: str) -> bool\n```"),
        ("str", "lower") => Some("```mora\nstr.lower(text: str) -> str\n```"),
        ("str", "upper") => Some("```mora\nstr.upper(text: str) -> str\n```"),
        ("str", "trim") => Some("```mora\nstr.trim(text: str) -> str\n```"),
        ("str", "replace") => Some("```mora\nstr.replace(text: str, from: str, to: str) -> str\n```"),
        ("str", "slice") => Some("```mora\nstr.slice(text: str, start: i64, end: i64) -> str\n```"),
        ("str", "join") => Some("```mora\nstr.join(items: list[str], sep: str) -> str\n```"),
        ("str", "byte_at") => Some("```mora\nstr.byte_at(text: str, idx: i64) -> i64\n```"),
        ("str", "from_byte") => Some("```mora\nstr.from_byte(byte: i64) -> str  (0..=127)\n```"),
        ("os", "args") => Some("```mora\nos.args() -> list[str]\n```"),
        ("os", "exit") => Some("```mora\nos.exit(code: i64) -> void\n```"),
        ("os", "pid") => Some("```mora\nos.pid() -> i64\n```"),
        ("os", "chmod") => Some("```mora\nos.chmod(path: str, mode: i64) -> void\n```"),
        ("os", "signal_chan") => Some("```mora\nos.signal_chan(signals: list[str]) -> chan[str]\n```"),
        ("unix", "listen") => Some("```mora\nunix.listen(path: str, [mode: i64 = 0o600]) -> UnixListener\n```"),
        ("unix", "connect") => Some("```mora\nunix.connect(path: str) -> UnixStream\n```"),
        ("net", "tcp_listen") => Some("```mora\nnet.tcp_listen(addr: str) -> TcpListener\n```"),
        ("net", "tcp_connect") => Some("```mora\nnet.tcp_connect(addr: str) -> TcpStream\n```"),
        ("net", "tls_upgrade") => Some("```mora\nnet.tls_upgrade(stream: TcpStream, server_name: str, ca_file: str) -> Result[bool, str]\n```\nStarts TLS on an open stream in place (start-TLS, e.g. after a Postgres `SSLRequest` answered `S`). Always verifies the chain and that the certificate matches `server_name` (a DNS name, not an IP). `ca_file` is a PEM file that replaces the default roots; pass `\"\"` for the defaults (built-in web roots in the interpreter, the system store in native). Errs if unread plaintext is buffered. Not supported by the Windows native runtime (returns `Err`)."),
        ("net", "tcp_connect_timeout") => Some("```mora\nnet.tcp_connect_timeout(addr: str, ms: i64) -> Option[TcpStream]\n```\nReturns `None` on resolve failure, refusal, or timeout. A positive `ms` also becomes the stream's read timeout (a timed-out `.read()`/`.read_exact()` returns `None`)."),
        ("net", "udp_bind") => Some("```mora\nnet.udp_bind(addr: str) -> UdpSocket\n```"),
        ("net", "dns_lookup") => Some("```mora\nnet.dns_lookup(host: str, [rtype: str = \"A\"]) -> list[str]\n```"),
        ("net", "tls_connect") => Some("```mora\nnet.tls_connect(host: str, port: i64, [sni: str], [alpn: list[str]]) -> map[str, str]\n```"),
        ("url", "parse") => Some("```mora\nurl.parse(raw: str) -> map[str, str]\n```"),
        ("url", "encode") => Some("```mora\nurl.encode(s: str) -> str\n```"),
        ("url", "decode") => Some("```mora\nurl.decode(s: str) -> str\n```"),
        ("url", "build_query") => Some("```mora\nurl.build_query(params: map[str, str]) -> str\n```"),
        ("ws", "listen") => Some("```mora\nws.listen(addr: str) -> WsListener\n```"),
        ("ws", "connect") => Some("```mora\nws.connect(url: str, [headers: map[str, str]]) -> WsConn\n```"),
        ("proc", "run") => Some("```mora\nproc.run(cmd: str, args: list[str], [env: map[str, str]]) -> ProcResult\n```"),
        ("proc", "spawn") => Some("```mora\nproc.spawn(cmd: str, args: list[str], [env: map[str, str]]) -> ChildProc\n```"),
        ("chan", "new") => Some("```mora\nchan.new(T, [cap: i64]) -> chan[T]\n```"),
        ("math", "pi") => Some("```mora\nmath.pi() -> f32\n```"),
        ("math", "e") => Some("```mora\nmath.e() -> f32\n```"),
        ("math", "sin") => Some("```mora\nmath.sin(x: f32) -> f32\n```"),
        ("math", "cos") => Some("```mora\nmath.cos(x: f32) -> f32\n```"),
        ("math", "tan") => Some("```mora\nmath.tan(x: f32) -> f32\n```"),
        ("math", "atan2") => Some("```mora\nmath.atan2(y: f32, x: f32) -> f32\n```"),
        ("math", "sqrt") => Some("```mora\nmath.sqrt(x: f32) -> f32\n```"),
        ("math", "pow") => Some("```mora\nmath.pow(base: f32, exp: f32) -> f32\n```"),
        ("math", "floor") => Some("```mora\nmath.floor(x: f32) -> f32\n```"),
        ("math", "ceil") => Some("```mora\nmath.ceil(x: f32) -> f32\n```"),
        ("math", "abs") => Some("```mora\nmath.abs(x: f32) -> f32\n```"),
        ("math", "min") => Some("```mora\nmath.min(a: f32, b: f32) -> f32\n```"),
        ("math", "max") => Some("```mora\nmath.max(a: f32, b: f32) -> f32\n```"),
        ("math", "clamp") => Some("```mora\nmath.clamp(x: f32, lo: f32, hi: f32) -> f32\n```"),
        ("time", "now_ms") => Some("```mora\ntime.now_ms() -> i64\n```"),
        ("time", "now_iso") => Some("```mora\ntime.now_iso() -> str  (UTC RFC-3339 YYYY-MM-DDTHH:MM:SS.mmmZ)\n```"),
        ("time", "sleep_ms") => Some("```mora\ntime.sleep_ms(ms: i64) -> void\n```"),
        ("crypto", "sha256") => Some("```mora\ncrypto.sha256(text: str) -> str\n```"),
        ("crypto", "keccak256") => Some("```mora\ncrypto.keccak256(data: Bytes) -> str\n```\nCompute 64-char hex Ethereum Keccak-256 digest."),
        ("crypto", "ct_eq") => Some("```mora\ncrypto.ct_eq(a: str, b: str) -> bool\n```"),
        ("crypto", "random_hex") => Some("```mora\ncrypto.random_hex(n_bytes: i64) -> str  (1..=1024)\n```"),
        ("crypto", "uuid4") => Some("```mora\ncrypto.uuid4() -> str\n```"),
        ("crypto", "sha1") => Some("```mora\ncrypto.sha1(text: str) -> str\n```"),
        ("crypto", "hmac_sha256") => Some("```mora\ncrypto.hmac_sha256(key: str, msg: str) -> str\n```"),
        ("crypto", "jwt_sign") => Some("```mora\ncrypto.jwt_sign(payload_json: str, secret: str) -> str\n```"),
        ("crypto", "jwt_verify") => Some("```mora\ncrypto.jwt_verify(token: str, secret: str) -> Option[str]\n```"),
        ("crypto", "aes_gcm_encrypt") => Some("```mora\ncrypto.aes_gcm_encrypt(key: Bytes, nonce: Bytes, plaintext: Bytes, aad: Bytes) -> Bytes\n```"),
        ("crypto", "aes_gcm_decrypt") => Some("```mora\ncrypto.aes_gcm_decrypt(key: Bytes, nonce: Bytes, ciphertext_with_tag: Bytes, aad: Bytes) -> Option[Bytes]\n```"),
        ("crypto", "sha256_bytes") => Some("```mora\ncrypto.sha256_bytes(data: Bytes) -> Bytes\n```\nRaw 32-byte SHA-256 over binary data (`crypto.sha256` takes `str` and returns hex)."),
        ("crypto", "hmac_sha256_bytes") => Some("```mora\ncrypto.hmac_sha256_bytes(key: Bytes, data: Bytes) -> Bytes\n```\nRaw 32-byte HMAC-SHA256 over binary key and data."),
        ("crypto", "blake2b") => Some("```mora\ncrypto.blake2b(data: Bytes, key: Bytes, person: Bytes, digest_size: i64) -> Bytes\n```\nBLAKE2b; empty `key`/`person` mean unkeyed/unpersonalized. `key` <= 64 bytes, `person` <= 16, `digest_size` 1..=64 (same as Python `hashlib.blake2b`)."),
        ("crypto", "hkdf_sha256") => Some("```mora\ncrypto.hkdf_sha256(ikm: Bytes, salt: Bytes, info: Bytes, length: i64) -> Bytes\n```"),
        ("crypto", "pbkdf2_sha256") => Some("```mora\ncrypto.pbkdf2_sha256(password: Bytes, salt: Bytes, iterations: i64, length: i64) -> Bytes\n```"),
        ("crypto", "scrypt") => Some("```mora\ncrypto.scrypt(password: Bytes, salt: Bytes, n: i64, r: i64, p: i64, length: i64) -> Bytes\n```"),
        ("crypto", "argon2id") => Some("```mora\ncrypto.argon2id(password: Bytes, salt: Bytes, mem_kib: i64, iterations: i64, parallelism: i64, length: i64) -> Bytes\n```"),
        ("crypto", "p256_keypair") => Some("```mora\ncrypto.p256_keypair() -> map[str, str]\n```"),
        ("crypto", "p256_sign") => Some("```mora\ncrypto.p256_sign(priv_hex: str, msg: Bytes) -> Bytes\n```"),
        ("crypto", "p256_verify") => Some("```mora\ncrypto.p256_verify(pub_hex: str, msg: Bytes, sig: Bytes) -> bool\n```"),
        ("crypto", "p256_pub_valid") => Some("```mora\ncrypto.p256_pub_valid(pub_hex: str) -> bool\n```\nTrue if `pub_hex` is a 130-char uncompressed SEC1 point on P-256. `p256_ecdh` and `p256_verify` abort on a bad key, so check untrusted keys first."),
        ("crypto", "p256_ecdh") => Some("```mora\ncrypto.p256_ecdh(priv_hex: str, peer_pub_hex: str) -> Bytes\n```"),
        ("crypto", "x25519_keypair") => Some("```mora\ncrypto.x25519_keypair() -> map[str, str]\n```\nGenerate RFC 7748 X25519 keypair (`\"private\"`, `\"public\"`)."),
        ("crypto", "x25519_dh") => Some("```mora\ncrypto.x25519_dh(priv_hex: str, peer_pub_hex: str) -> Bytes\n```\nCompute 32-byte Curve25519 ECDH shared secret."),
        ("crypto", "aes_cbc_encrypt") => Some("```mora\ncrypto.aes_cbc_encrypt(key: Bytes, iv: Bytes, plaintext: Bytes) -> Bytes\n```"),
        ("crypto", "aes_cbc_decrypt") => Some("```mora\ncrypto.aes_cbc_decrypt(key: Bytes, iv: Bytes, ciphertext: Bytes) -> Option[Bytes]\n```"),
        ("crypto", "aes_cfb8_encrypt") => Some("```mora\ncrypto.aes_cfb8_encrypt(key: Bytes, iv: Bytes, plaintext: Bytes) -> Bytes\n```\nAES-CFB8 stream cipher (NIST SP 800-38A CFB8, no padding)."),
        ("crypto", "aes_cfb8_decrypt") => Some("```mora\ncrypto.aes_cfb8_decrypt(key: Bytes, iv: Bytes, ciphertext: Bytes) -> Bytes\n```"),
        ("regex", "is_match") | ("regex", "match") => Some("```mora\nregex.is_match(pattern: str, text: str) -> bool\n```"),
        ("regex", "find") => Some("```mora\nregex.find(pattern: str, text: str) -> Option[str]\n```"),
        ("regex", "find_all") => Some("```mora\nregex.find_all(pattern: str, text: str) -> list[str]\n```"),
        ("regex", "replace") => Some("```mora\nregex.replace(pattern: str, text: str, repl: str) -> str\n```"),
        ("regex", "captures") => Some("```mora\nregex.captures(pattern: str, text: str) -> Option[list[str]]\n```"),
        ("gzip", "compress") => Some("```mora\ngzip.compress(data: Bytes) -> Bytes\n```"),
        ("gzip", "decompress") => Some("```mora\ngzip.decompress(data: Bytes) -> Bytes\n```"),
        ("zip", "create") => Some("```mora\nzip.create(entries: map[str, Bytes]) -> Bytes\n```"),
        ("zip", "extract") => Some("```mora\nzip.extract(archive: Bytes) -> map[str, Bytes]\n```"),
        ("zip", "list") => Some("```mora\nzip.list(archive: Bytes) -> list[str]\n```"),
        ("ffi", "null") => Some("```mora\nffi.null() -> Ptr\n```"),
        ("ffi", "is_null") => Some("```mora\nffi.is_null(p: Ptr) -> bool\n```"),
        ("ffi", "to_int") => Some("```mora\nffi.to_int(p: Ptr) -> i64\n```"),
        ("ffi", "from_int") => Some("```mora\nffi.from_int(addr: i64) -> Ptr\n```"),
        ("ffi", "dlopen") => Some("```mora\nffi.dlopen(path: str) -> Ptr\n```"),
        ("ffi", "dlsym") => Some("```mora\nffi.dlsym(handle: Ptr, symbol: str) -> Ptr\n```"),
        ("ffi", "dlclose") => Some("```mora\nffi.dlclose(handle: Ptr) -> void\n```"),
        ("ffi", "bytes_ptr") => Some("```mora\nffi.bytes_ptr(data: Bytes) -> Ptr\n```"),
        ("ffi", "bytes_from_ptr") => Some("```mora\nffi.bytes_from_ptr(ptr: Ptr, len: i64) -> Bytes\n```"),
        ("ffi", "alloc") => Some("```mora\nffi.alloc(size: i64) -> Ptr\n```"),
        ("ffi", "free") => Some("```mora\nffi.free(ptr: Ptr) -> void\n```"),
        ("ffi", "read_i64") => Some("```mora\nffi.read_i64(ptr: Ptr, offset: i64) -> i64\n```"),
        ("ffi", "write_i64") => Some("```mora\nffi.write_i64(ptr: Ptr, offset: i64, val: i64) -> void\n```"),
        ("ffi", "read_f32") => Some("```mora\nffi.read_f32(ptr: Ptr, offset: i64) -> f32\n```"),
        ("ffi", "write_f32") => Some("```mora\nffi.write_f32(ptr: Ptr, offset: i64, val: f32) -> void\n```"),
        ("ffi", "read_u32") => Some("```mora\nffi.read_u32(ptr: Ptr, offset: i64) -> i64\n```"),
        ("ffi", "write_u32") => Some("```mora\nffi.write_u32(ptr: Ptr, offset: i64, val: i64) -> void\n```"),
        ("ffi", "read_u8") => Some("```mora\nffi.read_u8(ptr: Ptr, offset: i64) -> i64\n```"),
        ("ffi", "write_u8") => Some("```mora\nffi.write_u8(ptr: Ptr, offset: i64, val: i64) -> void\n```"),
        ("ffi", "read_ptr") => Some("```mora\nffi.read_ptr(ptr: Ptr, offset: i64) -> Ptr\n```"),
        ("ffi", "write_ptr") => Some("```mora\nffi.write_ptr(ptr: Ptr, offset: i64, val: Ptr) -> void\n```"),
        ("str", "to_utf16_bytes") => Some("```mora\nstr.to_utf16_bytes(s: str) -> Bytes\n```"),
        ("str", "from_utf16_bytes") => Some("```mora\nstr.from_utf16_bytes(b: Bytes) -> str\n```"),
        ("ffi", "callback") => Some("```mora\nffi.callback(handler_fn) -> Ptr  (--native only)\n```"),
        ("io", "eprint") => Some("```mora\nio.eprint(value: any) -> void\n```"),
        ("io", "read_line") => Some("```mora\nio.read_line() -> str\n```"),
        ("io", "read_exact") => Some("```mora\nio.read_exact(n: i64) -> Option[Bytes]\n```"),
        ("io", "write_bytes") => Some("```mora\nio.write_bytes(data: Bytes) -> i64\n```"),
        ("db", "exec") => Some("```mora\ndb.exec(path: str, sql: str) -> i64\n```"),
        ("db", "exec_params") => Some("```mora\ndb.exec_params(path: str, sql: str, params: list[str]) -> i64\n```"),
        ("db", "query") => Some("```mora\ndb.query(path: str, sql: str, RowSchema) -> list[RowSchema]\n```"),
        ("db", "query_params") => Some("```mora\ndb.query_params(path: str, sql: str, params: list[str], RowSchema) -> list[RowSchema]\n```"),
        ("db", "put_vec") => Some("```mora\ndb.put_vec(path: str, table: str, key: str, vec: f32[D]) -> void\n```"),
        ("db", "get_vec") => Some("```mora\ndb.get_vec(path: str, table: str, key: str) -> f32[?D]\n```"),
        ("db", "load_vecs") => Some("```mora\ndb.load_vecs(path: str, table: str) -> f32[?N, ?D]\n```"),
        ("db", "load_vecs_by_keys") => Some("```mora\ndb.load_vecs_by_keys(path: str, table: str, keys: list[str]) -> f32[?N, ?D]\n```"),
        ("db", "vec_keys") => Some("```mora\ndb.vec_keys(path: str, table: str) -> list[str]\n```"),
        ("db", "delete_vec") => Some("```mora\ndb.delete_vec(path: str, table: str, key: str) -> bool\n```"),
        ("mcp", "tool") => Some("```mora\nmcp.tool(name: str, description: str, handler_fn) -> void\n```"),
        ("mcp", "serve_stdio") => Some("```mora\nmcp.serve_stdio(name: str, version: str) -> void\n```"),
        ("mcp", "serve_http") => Some("```mora\nmcp.serve_http(addr: str, name: str, version: str, [workers: i64]) -> void\n```"),
        ("mcp", "dispatch_jsonrpc") => Some("```mora\nmcp.dispatch_jsonrpc(body: str, name: str, version: str) -> str\n```"),
        ("env", "get") => Some("```mora\nenv.get(key: str) -> str\n```"),
        ("env", "get_or") => Some("```mora\nenv.get_or(key: str, default: str) -> str\n```"),
        ("json", "parse") => Some("```mora\njson.parse(raw: str, TargetType) -> TargetType\n```"),
        ("json", "try_parse") => Some("```mora\njson.try_parse(raw: str, TargetType) -> Result[TargetType, str]\n```"),
        ("json", "stringify") => Some("```mora\njson.stringify(val: any) -> str\n```"),
        ("toml", "parse") => Some("```mora\ntoml.parse(raw: str, TargetType) -> TargetType\n```"),
        ("yaml", "parse") => Some("```mora\nyaml.parse(raw: str, TargetType) -> TargetType\n```"),
        ("http", "get") => Some("```mora\nhttp.get(url: str) -> str\n```"),
        ("http", "post") => Some("```mora\nhttp.post(url: str, body: str) -> str\n```"),
        ("http", "get_json") => Some("```mora\nhttp.get_json(url: str, TargetType) -> TargetType\n```"),
        ("http", "request") => Some("```mora\nhttp.request(method: str, url: str, [headers: map[str, str]], [body: str], [timeout_ms: i64]) -> Response\n```"),
        ("http", "sse") => Some("```mora\nhttp.sse(url: str, [headers: map[str, str]], [body: str], [method: str]) -> chan[map[str, str]]\n```"),
        ("http", "serve") => Some("```mora\nhttp.serve(addr: str, fn(Request) -> Response, [workers: i64]) -> void\n```"),
        ("http", "text") => Some("```mora\nhttp.text(status: i64, body: str) -> Response\n```"),
        ("http", "json") => Some("```mora\nhttp.json(status: i64, value: any) -> Response\n```"),
        ("http", "response") => Some("```mora\nhttp.response(status: i64, content_type: str, body: str, [headers: map[str, str]]) -> Response\n```"),
        ("http", "sse_response") => Some("```mora\nhttp.sse_response(events: chan[map[str, str]], [status: i64], [headers: map[str, str]]) -> Response\n```"),
        ("http", "query_param") => Some("```mora\nhttp.query_param(query: str, key: str) -> Option[str]\n```"),
        ("http", "download") => Some("```mora\nhttp.download(url: str, dest_path: str, [headers: map[str, str]], [resume: bool]) -> i64\n```"),
        ("http", "get_bytes") => Some("```mora\nhttp.get_bytes(url: str, [headers: map[str, str]]) -> Bytes\n```"),
        ("http", "post_bytes") => Some("```mora\nhttp.post_bytes(url: str, body: Bytes, [content_type: str], [headers: map[str, str]]) -> Bytes\n```"),
        ("http", "multipart_encode") => Some("```mora\nhttp.multipart_encode(boundary: str, fields: map[str, str], files: map[str, Bytes]) -> Bytes\n```"),
        ("http", "multipart_parse") => Some("```mora\nhttp.multipart_parse(boundary: str, body: Bytes) -> map[str, Bytes]\n```"),
        ("http", "request_ex") => Some("```mora\nhttp.request_ex(method: str, url: str, headers: map[str, str], body: str, opts: map[str, str]) -> Response\n```\nOpsi `opts`: `follow_redirects`, `proxy` (`http://` atau `socks5://`), `ca_bundle`, `timeout_ms`, `impersonate` (`\"chrome\"` atau nama target libcurl-impersonate; library dimuat dari `MORA_CURL_IMPERSONATE_LIB`; interpreter dan native di Linux/macOS/Android)."),
        ("http", "parse_cookies") => Some("```mora\nhttp.parse_cookies(header_val: str) -> map[str, str]\n```"),
        ("http", "cookie_header") => Some("```mora\nhttp.cookie_header(cookies: map[str, str]) -> str\n```"),
        ("sync", "mutex") => Some("```mora\nsync.mutex(init) -> Mutex[T]\n```"),
        ("sync", "rwlock") => Some("```mora\nsync.rwlock(init) -> RwLock[T]\n```\nReader-writer lock; multiple concurrent readers or one exclusive writer."),
        ("sync", "atomic_i64") => Some("```mora\nsync.atomic_i64(init: i64) -> AtomicI64\n```"),
        ("sync", "atomic_bool") => Some("```mora\nsync.atomic_bool(init: bool) -> AtomicBool\n```"),
        ("sync", "atomic_f64") => Some("```mora\nsync.atomic_f64(init: f64) -> AtomicF64\n```"),
        ("autograd", "reset") => Some("```mora\nautograd.reset() -> void\n```"),
        ("autograd", "track") => Some("```mora\nautograd.track(t: f32[..]) -> f32[..]\n```"),
        ("autograd", "detach") => Some("```mora\nautograd.detach(t: f32[..]) -> f32[..]\n```"),
        ("autograd", "backward") => Some("```mora\nautograd.backward(loss: f32) -> void\n```"),
        ("autograd", "grad") => Some("```mora\nautograd.grad(t: f32[..]) -> f32[..]\n```"),
        ("py", "eval") => Some("```mora\npy.eval(expr: str, TargetType) -> TargetType\n```"),
        ("py", "call") => Some("```mora\npy.call(module: str, func: str, [arg], TargetType) -> TargetType\n```"),
        _ => None,
    }
}

pub(super) fn namespace_completions(ns: &str) -> Option<Vec<Value>> {
    let items: Vec<(&str, &str)> = match ns {
        "llm" => vec![
            ("ask", "llm.ask(prompt, [Schema]) -> str | Schema"),
            ("stream", "llm.stream(prompt, [on_chunk]) -> str"),
            ("embed", "llm.embed(texts: list[str]) -> f32[?N, D]"),
            ("embed_one", "llm.embed_one(text: str) -> f32[D]"),
            ("chat", "llm.chat(messages, [tools], [options]) -> map[str, str]"),
            ("decide", "llm.decide(prompt, Target, [options]) -> Calibrated[Target]"),
            ("decide_many", "llm.decide_many(context, questions, Target, [options]) -> list[Calibrated[Target]]"),
        ],
        "calibrate" => vec![
            ("softmax", "calibrate.softmax(logits, [temperature]) -> list[f64]"),
            ("temperature_scale", "calibrate.temperature_scale(logits, labels, [lr, steps]) -> f64"),
            ("ece", "calibrate.ece(probs, labels, [bins]) -> f64"),
            ("brier", "calibrate.brier(probs, labels) -> f64"),
            ("nll", "calibrate.nll(probs, labels) -> f64"),
            ("ordinal_probs", "calibrate.ordinal_probs(threshold_logits) -> list[f64]"),
            ("rlcd_contrast", "calibrate.rlcd_contrast(pos_logits, neg_logits, [alpha, temperature]) -> list[f64]"),
        ],
        "http" => vec![
            ("get", "http.get(url) -> str"),
            ("post", "http.post(url, body) -> str"),
            ("get_json", "http.get_json(url, TargetType) -> TargetType"),
            ("request", "http.request(method, url, [headers], [body], [timeout_ms]) -> Response"),
            ("sse", "http.sse(url, [headers], [body], [method]) -> chan[map[str, str]]"),
            ("serve", "http.serve(addr, handler, [workers]) -> void"),
            ("text", "http.text(status, body) -> Response"),
            ("json", "http.json(status, value) -> Response"),
            ("response", "http.response(status, content_type, body, [headers]) -> Response"),
            ("sse_response", "http.sse_response(events, [status], [headers]) -> Response"),
            ("query_param", "http.query_param(query, key) -> Option[str]"),
            ("download", "http.download(url, dest_path, [headers], [resume]) -> i64"),
            ("get_bytes", "http.get_bytes(url, [headers]) -> Bytes"),
            ("post_bytes", "http.post_bytes(url, body, [content_type], [headers]) -> Bytes"),
            ("multipart_encode", "http.multipart_encode(boundary, fields, files) -> Bytes"),
            ("multipart_parse", "http.multipart_parse(boundary, body) -> map[str, Bytes]"),
            ("request_ex", "http.request_ex(method, url, headers, body, opts) -> Response"),
            ("parse_cookies", "http.parse_cookies(header_val) -> map[str, str]"),
            ("cookie_header", "http.cookie_header(cookies) -> str"),
        ],
        "json" => vec![
            ("parse", "json.parse(raw, TargetType) -> TargetType"),
            ("try_parse", "json.try_parse(raw, TargetType) -> Result[TargetType, str]"),
            ("stringify", "json.stringify(val) -> str"),
        ],
        "fs" => vec![
            ("read", "fs.read(path) -> str"),
            ("write", "fs.write(path, content) -> void"),
            ("read_bytes", "fs.read_bytes(path) -> Bytes"),
            ("write_bytes", "fs.write_bytes(path, data) -> void"),
            ("exists", "fs.exists(path) -> bool"),
            ("list_dir", "fs.list_dir(path) -> list[str]"),
            ("mkdir", "fs.mkdir(path) -> void"),
            ("remove", "fs.remove(path) -> void"),
            ("is_dir", "fs.is_dir(path) -> bool"),
            ("file_size", "fs.file_size(path) -> i64"),
            ("rename", "fs.rename(src, dst) -> void"),
            ("watch", "fs.watch(path) -> chan[map[str, str]]"),
            ("walk_parallel", "fs.walk_parallel(root, [threads]) -> list[str]"),
            ("mmap", "fs.mmap(path) -> Bytes"),
        ],
        "sys" => vec![("hardware", "sys.hardware() -> map[str, str]")],
        "safetensors" => vec![
            ("read_header", "safetensors.read_header(path) -> str"),
            ("load_bytes", "safetensors.load_bytes(path, name) -> Bytes"),
            ("save", "safetensors.save(path, dtypes, shapes, tensors) -> void"),
        ],
        "tok" => vec![
            ("encode", "tok.encode(text, vocab, merges) -> list[i64]"),
            ("decode", "tok.decode(ids, vocab) -> str"),
        ],
        "term" => vec![
            ("is_tty", "term.is_tty() -> bool"),
            ("size", "term.size() -> list[i64]"),
            ("enable_raw", "term.enable_raw() -> bool"),
            ("disable_raw", "term.disable_raw() -> void"),
            ("enter_alt_screen", "term.enter_alt_screen() -> void"),
            ("leave_alt_screen", "term.leave_alt_screen() -> void"),
            ("read_event", "term.read_event(timeout_ms) -> Option[map[str, str]]"),
        ],
        "pty" => vec![
            ("spawn", "pty.spawn(cmd, args, [cols], [rows]) -> i64"),
            ("read", "pty.read(id, max_bytes, [timeout_ms]) -> Option[Bytes]"),
            ("write", "pty.write(id, data) -> i64"),
            ("write_str", "pty.write_str(id, text) -> i64"),
            ("output", "pty.output(id) -> chan[Bytes]"),
            ("resize", "pty.resize(id, cols, rows) -> bool"),
            ("pid", "pty.pid(id) -> i64"),
            ("is_alive", "pty.is_alive(id) -> bool"),
            ("child_pids", "pty.child_pids(id) -> list[i64]"),
            ("wait", "pty.wait(id, [timeout_ms]) -> i64"),
            ("kill", "pty.kill(id) -> void"),
            ("close", "pty.close(id) -> void"),
        ],
        "bytes" => vec![
            ("alloc", "bytes.alloc(n) -> Bytes"),
            ("from_str", "bytes.from_str(s) -> Bytes"),
            ("from_list", "bytes.from_list(xs) -> Bytes"),
            ("from_hex", "bytes.from_hex(s) -> Bytes"),
            ("from_base64", "bytes.from_base64(s) -> Bytes"),
            ("from_base64url", "bytes.from_base64url(s) -> Bytes"),
            ("write_varint", "bytes.write_varint(val) -> Bytes"),
            ("write_varlong", "bytes.write_varlong(val) -> Bytes"),
            ("read_varint", "bytes.read_varint(b, offset) -> i64"),
            ("read_varlong", "bytes.read_varlong(b, offset) -> i64"),
        ],
        "str" => vec![
            ("split", "str.split(text, sep) -> list[str]"),
            ("contains", "str.contains(text, pat) -> bool"),
            ("starts_with", "str.starts_with(text, prefix) -> bool"),
            ("ends_with", "str.ends_with(text, suffix) -> bool"),
            ("lower", "str.lower(text) -> str"),
            ("upper", "str.upper(text) -> str"),
            ("trim", "str.trim(text) -> str"),
            ("replace", "str.replace(text, from, to) -> str"),
            ("slice", "str.slice(text, start, end) -> str"),
            ("join", "str.join(items, sep) -> str"),
            ("byte_at", "str.byte_at(text, idx) -> i64"),
            ("from_byte", "str.from_byte(byte) -> str"),
        ],
        "os" => vec![
            ("args", "os.args() -> list[str]"),
            ("exit", "os.exit(code) -> void"),
            ("pid", "os.pid() -> i64"),
            ("chmod", "os.chmod(path, mode) -> void"),
            ("signal_chan", "os.signal_chan(signals) -> chan[str]"),
        ],
        "unix" => vec![
            ("listen", "unix.listen(path, [mode]) -> UnixListener"),
            ("connect", "unix.connect(path) -> UnixStream"),
        ],
        "net" => vec![
            ("tcp_listen", "net.tcp_listen(addr) -> TcpListener"),
            ("tcp_connect", "net.tcp_connect(addr) -> TcpStream"),
            ("tcp_connect_timeout", "net.tcp_connect_timeout(addr, ms) -> Option[TcpStream]"),
            ("tls_upgrade", "net.tls_upgrade(stream, server_name, ca_file) -> Result[bool, str]"),
            ("udp_bind", "net.udp_bind(addr) -> UdpSocket"),
            ("dns_lookup", "net.dns_lookup(host, [rtype]) -> list[str]"),
            ("tls_connect", "net.tls_connect(host, port, [sni], [alpn]) -> map[str, str]"),
        ],
        "ws" => vec![
            ("listen", "ws.listen(addr) -> WsListener"),
            ("connect", "ws.connect(url, [headers]) -> WsConn"),
        ],
        "proc" => vec![
            ("run", "proc.run(cmd, args, [env]) -> ProcResult"),
            ("spawn", "proc.spawn(cmd, args, [env]) -> ChildProc"),
        ],
        "chan" => vec![
            ("new", "chan.new(T, [cap]) -> chan[T]"),
        ],
        "sync" => vec![
            ("mutex", "sync.mutex(init) -> Mutex[T]"),
            ("rwlock", "sync.rwlock(init) -> RwLock[T]"),
            ("atomic_i64", "sync.atomic_i64(init) -> AtomicI64"),
            ("atomic_bool", "sync.atomic_bool(init) -> AtomicBool"),
            ("atomic_f64", "sync.atomic_f64(init) -> AtomicF64"),
        ],
        "time" => vec![
            ("now_ms", "time.now_ms() -> i64"),
            ("now_iso", "time.now_iso() -> str"),
            ("sleep_ms", "time.sleep_ms(ms) -> void"),
        ],
        "crypto" => vec![
            ("sha256", "crypto.sha256(text) -> str"),
            ("keccak256", "crypto.keccak256(data) -> str"),
            ("sha1", "crypto.sha1(text) -> str"),
            ("hmac_sha256", "crypto.hmac_sha256(key, msg) -> str"),
            ("jwt_sign", "crypto.jwt_sign(payload_json, secret) -> str"),
            ("jwt_verify", "crypto.jwt_verify(token, secret) -> Option[str]"),
            ("aes_gcm_encrypt", "crypto.aes_gcm_encrypt(key, nonce, plaintext, aad) -> Bytes"),
            ("aes_gcm_decrypt", "crypto.aes_gcm_decrypt(key, nonce, ciphertext_with_tag, aad) -> Option[Bytes]"),
            ("sha256_bytes", "crypto.sha256_bytes(data) -> Bytes"),
            ("hmac_sha256_bytes", "crypto.hmac_sha256_bytes(key, data) -> Bytes"),
            ("blake2b", "crypto.blake2b(data, key, person, digest_size) -> Bytes"),
            ("hkdf_sha256", "crypto.hkdf_sha256(ikm, salt, info, length) -> Bytes"),
            ("pbkdf2_sha256", "crypto.pbkdf2_sha256(password, salt, iterations, length) -> Bytes"),
            ("scrypt", "crypto.scrypt(password, salt, n, r, p, length) -> Bytes"),
            ("argon2id", "crypto.argon2id(password, salt, mem_kib, iterations, parallelism, length) -> Bytes"),
            ("p256_keypair", "crypto.p256_keypair() -> map[str, str]"),
            ("p256_sign", "crypto.p256_sign(priv_hex, msg) -> Bytes"),
            ("p256_verify", "crypto.p256_verify(pub_hex, msg, sig) -> bool"),
            ("p256_ecdh", "crypto.p256_ecdh(priv_hex, peer_pub_hex) -> Bytes"),
            ("p256_pub_valid", "crypto.p256_pub_valid(pub_hex) -> bool"),
            ("x25519_keypair", "crypto.x25519_keypair() -> map[str, str]"),
            ("x25519_dh", "crypto.x25519_dh(priv_hex, peer_pub_hex) -> Bytes"),
            ("aes_cbc_encrypt", "crypto.aes_cbc_encrypt(key, iv, plaintext) -> Bytes"),
            ("aes_cbc_decrypt", "crypto.aes_cbc_decrypt(key, iv, ciphertext) -> Option[Bytes]"),
            ("aes_cfb8_encrypt", "crypto.aes_cfb8_encrypt(key, iv, plaintext) -> Bytes"),
            ("aes_cfb8_decrypt", "crypto.aes_cfb8_decrypt(key, iv, ciphertext) -> Bytes"),
            ("ct_eq", "crypto.ct_eq(a, b) -> bool"),
            ("random_hex", "crypto.random_hex(n_bytes) -> str"),
            ("uuid4", "crypto.uuid4() -> str"),
        ],
        "regex" => vec![
            ("is_match", "regex.is_match(pattern, text) -> bool"),
            ("match", "regex.match(pattern, text) -> bool"),
            ("find", "regex.find(pattern, text) -> Option[str]"),
            ("find_all", "regex.find_all(pattern, text) -> list[str]"),
            ("replace", "regex.replace(pattern, text, repl) -> str"),
            ("captures", "regex.captures(pattern, text) -> Option[list[str]]"),
        ],
        "url" => vec![
            ("parse", "url.parse(raw) -> map[str, str]"),
            ("encode", "url.encode(s) -> str"),
            ("decode", "url.decode(s) -> str"),
            ("build_query", "url.build_query(params) -> str"),
        ],
        "ffi" => vec![
            ("null", "ffi.null() -> Ptr"),
            ("is_null", "ffi.is_null(p) -> bool"),
            ("to_int", "ffi.to_int(p) -> i64"),
            ("from_int", "ffi.from_int(addr) -> Ptr"),
            ("callback", "ffi.callback(handler_fn) -> Ptr"),
        ],
        "io" => vec![
            ("eprint", "io.eprint(value) -> void"),
            ("read_line", "io.read_line() -> str"),
            ("read_exact", "io.read_exact(n) -> Option[Bytes]"),
            ("write_bytes", "io.write_bytes(data) -> i64"),
        ],
        "db" => vec![
            ("exec", "db.exec(path, sql) -> i64"),
            ("exec_params", "db.exec_params(path, sql, params) -> i64"),
            ("query", "db.query(path, sql, RowSchema) -> list[RowSchema]"),
            ("query_params", "db.query_params(path, sql, params, RowSchema) -> list[RowSchema]"),
            ("put_vec", "db.put_vec(path, table, key, vec) -> void"),
            ("get_vec", "db.get_vec(path, table, key) -> f32[?D]"),
            ("load_vecs", "db.load_vecs(path, table) -> f32[?N, ?D]"),
            ("load_vecs_by_keys", "db.load_vecs_by_keys(path, table, keys) -> f32[?N, ?D]"),
            ("vec_keys", "db.vec_keys(path, table) -> list[str]"),
            ("delete_vec", "db.delete_vec(path, table, key) -> bool"),
        ],
        "mcp" => vec![
            ("tool", "mcp.tool(name, description, handler_fn) -> void"),
            ("serve_stdio", "mcp.serve_stdio(name, version) -> void"),
            ("serve_http", "mcp.serve_http(addr, name, version, [workers]) -> void"),
            ("dispatch_jsonrpc", "mcp.dispatch_jsonrpc(body, name, version) -> str"),
        ],
        "env" => vec![
            ("get", "env.get(key) -> str"),
            ("get_or", "env.get_or(key, default) -> str"),
        ],
        "gguf" => vec![
            ("load", "gguf.load(path, name) -> f32[..]"),
            ("meta", "gguf.meta(path, key) -> str"),
            ("tensors", "gguf.tensors(path) -> list[str]"),
            ("save", "gguf.save(path, name, tensor, [quant]) -> void"),
            ("set_meta", "gguf.set_meta(path, key, value) -> void"),
        ],
        "autograd" => vec![
            ("reset", "autograd.reset() -> void"),
            ("track", "autograd.track(t) -> f32[..]"),
            ("detach", "autograd.detach(t) -> f32[..]"),
            ("backward", "autograd.backward(loss: f32) -> void"),
            ("grad", "autograd.grad(t) -> f32[..]"),
        ],
        "py" => vec![
            ("eval", "py.eval(expr, TargetType) -> TargetType"),
            ("call", "py.call(module, func, [arg], TargetType) -> TargetType"),
        ],
        "toml" => vec![
            ("parse", "toml.parse(raw, TargetType) -> TargetType"),
        ],
        "yaml" => vec![
            ("parse", "yaml.parse(raw, TargetType) -> TargetType"),
        ],
        "gzip" => vec![
            ("compress", "gzip.compress(data) -> Bytes"),
            ("decompress", "gzip.decompress(data) -> Bytes"),
        ],
        "zip" => vec![
            ("create", "zip.create(entries) -> Bytes"),
            ("extract", "zip.extract(archive) -> map[str, Bytes]"),
            ("list", "zip.list(archive) -> list[str]"),
        ],
        _ => return None,
    };
    Some(
        items
            .into_iter()
            .map(|(label, detail)| {
                json!({
                    "label": label,
                    "kind": 2,
                    "detail": detail,
                })
            })
            .collect(),
    )
}


pub(super) fn is_keyword_or_primitive(name: &str) -> bool {
    matches!(
        name,
        "fn" | "extern"
            | "import"
            | "let"
            | "var"
            | "if"
            | "else"
            | "for"
            | "in"
            | "while"
            | "return"
            | "break"
            | "continue"
            | "schema"
            | "enum"
            | "impl"
            | "match"
            | "select"
            | "try"
            | "catch"
            | "defer"
            | "spawn"
            | "true"
            | "false"
            | "test"
            | "f32"
            | "i64"
            | "bool"
            | "str"
            | "Bytes"
            | "list"
            | "map"
            | "Option"
            | "Result"
            | "Some"
            | "None"
            | "Ok"
            | "Err"
            | "Task"
            | "Request"
            | "Response"
            | "ProcResult"
            | "ChildProc"
            | "UnixListener"
            | "UnixStream"
            | "Ptr"
            | "chan"
            | "error"
            | "void"
    )
}

pub(super) fn is_builtin_namespace(name: &str) -> bool {
    matches!(
        name,
        "llm"
            | "http"
            | "json"
            | "toml"
            | "yaml"
            | "gzip"
            | "zip"
            | "fs"
            | "bytes"
            | "env"
            | "gguf"
            | "autograd"
            | "py"
            | "mcp"
            | "db"
            | "str"
            | "time"
            | "crypto"
            | "regex"
            | "url"
            | "io"
            | "os"
            | "proc"
            | "chan"
            | "unix"
            | "net"
            | "ws"
            | "ffi"
    )
}

pub(super) fn is_builtin_fn_name(name: &str) -> bool {
    matches!(
        name,
        "rmsnorm"
            | "silu"
            | "rope"
            | "embed"
            | "cache_write"
            | "kv_attention"
            | "causal_attention"
            | "zeros"
            | "ones"
            | "rand"
            | "relu"
            | "exp"
            | "log"
            | "sigmoid"
            | "tanh"
            | "softmax"
            | "transpose"
            | "argmax"
            | "l2_norm"
            | "cosine_sim"
            | "topk"
            | "sum"
            | "mean"
            | "mse_loss"
            | "cross_entropy"
            | "assert"
            | "assert_eq"
            | "assert_near"
            | "print"
            | "len"
            | "join"
    )
}

pub(super) fn is_valid_mora_ident(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return false;
    }
    !is_keyword_or_primitive(name) && !is_builtin_namespace(name) && !is_builtin_fn_name(name)
}

