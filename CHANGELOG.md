# Changelog

> Language: **English** | [Bahasa Indonesia](CHANGELOG_ID.md)

All notable changes to **Mora (`.mr`)** are documented in this file. Format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and Semantic Versioning.

---

## [Unreleased]

### Added (Phase 4 Stage 0.2b: Native C99 AOT for `map[K, V]`, `fs.*`, `os.*`, `proc.run`, & `io.*`)
- **IR, Arena & VM Gating (`src/ir.rs`, `src/arena_planner.rs`, `src/gpu.rs`, `src/vm.rs`, `src/diagnostic.rs`):** Added `IrType::{Map, ProcResult}`, `IrLValueStep::MapIndex`, `FsOpKind`, `MapNew`/`MapLen`/`MapGet`/`MapGetOr`/`MapHas`/`MapSet`/`MapRemove`/`MapKeys`/`MapValues`/`FsOp`/`OsArgs`/`OsExit`/`ProcRun`/`Eprint`/`IoReadLine` instructions, recursive `schema_is_native` and `MapLit`/`MapIndex` lowering, arena tracking for `Map`/`ProcResult` locals and `FsOp`/`IoReadLine`/`ProcRun` allocations, `gpu.rs` register counting, and unified `"native"` -> `E0501` mapping for `--vm`.
- **Conditional `MoraMap` & `C99_OS_RUNTIME` (`src/codegen_native.rs`):** Added sorted binary-search CoW `MoraMap` (`str`/`i64`/`bool` keys, tracked `mora_sys_free`, `mora_eq_*`, `mora_fmt_*`, `mora_mark_shared_*` propagation across `MapKeys`/`MapValues`/nested mutations), conditional `C99_OS_RUNTIME` (zero overhead for numeric or non-OS binaries; dynamically uses `int main(int argc, char **argv)` only when `program_uses_os` is active), POSIX `fs.{read, write, exists, list_dir, mkdir, remove, is_dir}`, `os.{args, exit}`, `io.{eprint, read_line}`, and deadlocked-free multiplexed `poll()` + `fork`/`execvp` `proc.run` returning `MoraProcResult`.

### Added (Phase 4 Stage 0.2a: Native C99 AOT for `str.*`, `list[T]`, `for-in` & Full `schema`)
- **IR & Arena Extensions (`src/ir.rs`, `src/arena_planner.rs`, `src/gpu.rs`, `src/vm.rs`):** Added `IrType::List`, `IrLValueStep` chained lvalue steps, `StrOpKind`, `ListNew`/`ListLen`/`ListGet`/`ListSet`/`ListPush`/`ListAppend`/`ShapeToList`/`StrOp` instructions, recursive `schema_is_native`, `reg_is_shape_list` disambiguation with `ShapeToList` coercion, `Stmt::ForIn`, `append`, and all 12 `str.*` builtins while keeping `--vm` cleanly gated and existing `ShapeList` IR intact.
- **Conditional `C99_SYS_RUNTIME` (`src/codegen_native.rs`):** Emitted only when `program_uses_sys` is true (zero overhead for pure tensor/GGUF/GPU programs), providing `g_mora_sys_arena` + tracked `MoraList` Copy-on-Write cloning (`mora_sys_free`), topologically ordered struct typedefs, per-type mangled `mora_mark_shared_*` / `mora_eq_*` / `mora_fmt_*` (matching `Value::Display`), deep `lvalue_target_c_expr` mutations, strict `int`/`float` string parsing, and exact C99 parity for all 12 `str.*` primitives.

### Added (Phase 4 Stage 0.1: Bootstrap & Core OS Primitives)
- **Ordered CoW `map[K, V]` Type (`src/ast.rs`, `src/types.rs`, `src/value.rs`, `src/parser.rs`, `src/checker.rs`, `src/interpreter.rs`, `src/runtime.rs`, `src/fmt.rs`):** Added first-class `map[K, V]` (`K` in `str`, `i64`, `bool`) backed by `Rc<BTreeMap<MapKey, Value>>` Copy-on-Write semantics, literal syntax `{ k: v }`, explicit `{}` annotation checking, `m[k]` read/assign, `.get(k, default)`, `.has(k)`, `.remove(k)` (enforcing `var` mutability `E0308`), `.keys()`, `.values()`, `.len()`/`len(m)`, `json.parse(raw, map[str, V])` / `json.stringify`, and canonical `mora fmt` formatting.
- **Process Execution, CLI Arg Forwarding & Byte Strings (`src/interpreter.rs`, `src/bundler.rs`, `src/cli.rs`, `src/bin/mora_rt.rs`, `src/diagnostic.rs`, `src/lsp.rs`):** Added `ProcResult` (`.status`, `.stdout`, `.stderr`), synchronous `proc.run(cmd, args, [env: map[str, str]]) -> ProcResult`, `os.args() -> list[str]`, uncatchable `os.exit(code: i64)` (bypasses `try/catch`), `split_bundled_runtime_args` / `mora run ... -- <args...>` argument forwarding, `str.byte_at(text, idx) -> i64`, `str.from_byte(b: 0..=127) -> str`, `E0501` guards for VM/Native lowering, and full LSP hover/completion/semantic-token support.

Planned next upgrades tracked in [`docs/roadmap.md`](docs/roadmap.md):
- **Phase 4 (`v0.3` Next Stages):** Bidirectional `proc.*` stdio pipes, `chan[T]`/`select` concurrency, `os.chmod`/signals & Unix sockets (`unix.listen`/`unix.connect`), custom-header `http.request` + generic `http.sse` client, multi-turn `llm.chat(messages, tools)`, `toml.parse` stdlib exposure, and remote package registry distribution.

---

## [0.2.0] - 2026-12-01

### Added (Phase 3 Sprint 2: Richer LSP 3.17 Intelligence)
- **Workspace Discovery & Cross-File Symbol Operations (`src/lsp.rs`):** Added `workspaceFolders` / `rootUri` scanning and transitive `mora.toml` package traversal to support package-aware `textDocument/definition` (`import "pkg"`), `textDocument/references`, `workspace/symbol`, `textDocument/prepareRename`, and cross-file AST lexical `textDocument/rename` (with local shadowing isolation and `-32602` validation on keywords/builtins). Also completed `argmax`, `l2_norm`, `cosine_sim`, `topk`, `sum`, `mean`, `len`, and `mcp`/`db`/`str`/`time`/`io` completions.
- **Quick-Fix Code Actions (`src/lsp.rs`):** Implemented `textDocument/codeAction` (`codeActionKinds: ["quickfix"]`) emitting validated `WorkspaceEdit` fixes for `E0301` (`transpose(...)` / literal dims), `E0302` (`transpose(...)` / matching ctor dims), `E0303` (unify conflicting symbolic dims across function signatures), `E0304` (infer explicit `f32[...]` tensor boundary annotations), and `E0308` (`let` -> `var`).
- **Semantic Tokens (`src/lsp.rs`):** Implemented `textDocument/semanticTokens/full` with full comment, AST scope, tensor `Dim` parameter (`Batch`, `?N`), Vermilion `@`, schema/field, parameter/local, and namespace/builtin classification aligned with [`DESIGN.md`](DESIGN.md).

### Added (Phase 3 Sprint 1: Slim `mora-rt` Runtime Split & Native Package Manager)
- **Dedicated `mora-rt` Runtime Binary (`Cargo.toml`, `src/bin/mora_rt.rs`, `src/lib.rs`, `src/db.rs`, `src/runtime.rs`):** Feature-gated `cli = ["dep:clap"]`, `tls = ["dep:reqwest"]`, and `sqlite = ["dep:rusqlite"]` in `Cargo.toml` with zero new external crates (`Cargo.lock` untouched). Added `[[bin]] name = "mora-rt"` stripping `clap`, `lsp`, `fmt`, `codegen_native`, `gpu`, `ir`, `arena_planner`, and `vm` (plus clean compile-time stubs when built without `sqlite` / `tls`), yielding `3,917,344 B` (`mora-rt` default) and `1,258,424 B` (`~1.20 MiB`, `72.9%` smaller than `4,645,408 B` `mora`) with `--no-default-features` (`mora-rt-slim`). Bundling `examples/linear_relu.mr` against slim `mora-rt` produces a `1,258,853 B` standalone executable.
- **Smart Runtime Selection (`src/bundler.rs`, `src/cli.rs`):** Added `BundleOptions` (`--slim`, `--runtime <bin>`, `MORA_RT_BIN`), AST capability detection (`program_uses_db`, `program_uses_https_literal`), and sibling `mora-rt-slim` / `mora-rt` lookup with transparent fallback to `mora` when `mora-rt` is absent.
- **Native Package Manager & Lockfile (`src/manifest.rs`, `src/module_loader.rs`, `src/cli.rs`):** Implemented zero-crate `mora.toml` parser/serializer, FIPS 180-4 SHA-256 `mora.lock` generator, package import resolution (`import "pkg"` and `import "pkg/sub"` alongside relative `./path.mr`), `mora init`, `mora pkg <list|check|add|lock>`, and automatic fallback to `[package] entry` in `mora.toml` when `[file.mr]` is omitted on `check`, `run`, `build`, and `ir`.

### Added (Phase 2 Sprint 2: GPU Compute Backend via Mora IR)
- **GPU Subgraph Fusion & Kernel Module (`src/gpu.rs`, `src/ir.rs`, `src/arena_planner.rs`, `src/vm.rs`):** Added `IrInstr::GpuMatmulFused`, `GpuActivation` (`none|relu|silu|tanh|sigmoid`), `GpuTarget` (`none|auto|vulkan|cuda|metal`), and `plan_gpu_offload` fusing single-use `2D @ 2D` `MatMul + optional 1D bias + activation` sequences in Mora IR while retaining static tensor shape checks and O(1) Arena memory lifetimes (when autograd is inactive). Added matching VM execution for `GpuMatmulFused`.
- **Zero-Header Live Vulkan 1.0 Compute Runtime (`src/gpu.rs`, `src/codegen_native.rs`):** Embedded `spirv-val`-validated SPIR-V 1.0 compute shaders (`matmul_fused` 16x16 shared-memory tiled kernel & `elem_bin` 256-thread kernel) and a self-contained C99 runtime dynamically loading `libvulkan.so.1` / `libvulkan.1.dylib` via `dlopen` with persistently mapped growable device buffers, zero changes/overhead when `--gpu` is omitted, and runtime knobs `MORA_GPU=0`, `MORA_GPU_TRACE=1`, and `MORA_GPU_MIN_OPS`. Verified live on `Intel(R) HD Graphics 520 (SKL GT2)` across `mlp_compute.mr` (`160` dispatches, exact `checksum=22.6567` parity), `512x512`, and `1024x1024` GEMMs.
- **CUDA & Metal Compute Emitters + CLI Integration (`src/cli.rs`, `src/gpu.rs`):** Added `--gpu [auto|vulkan|cuda|metal|none]` and `--emit-gpu <path>` to `mora build` and `--gpu` to `mora ir`, emitting complete CUDA C++ (`.cu`) and Metal Shading Language (`.metal`/`.mm`) runtimes & kernels alongside `GpuPlanStats`.

### Added (Phase 2 Sprint 1: GGUF K-Quant Kernels & Native/VM Autograd)
- **GGUF K-Quant Codecs (`src/gguf.rs`, `src/codegen_native.rs`):** Added exact 256-element super-block codecs for `Q4_K` (`Q4_K_M` / `Q4_K_S`, GGML type `12`, 144 bytes/block) and `Q6_K` (GGML type `14`, 210 bytes/block) across `gguf.save` (Interpreter) and `gguf.load` across Interpreter, Bytecode VM (`--vm`), and C99 AOT (`--native`).
- **Native & VM Autograd Compilation (`src/ir.rs`, `src/arena_planner.rs`, `src/vm.rs`, `src/codegen_native.rs`):** Added `TensorConst` lowering for constant `json.parse("<lit>", f32[...])` literals plus IR/VM/C99 lowering for `autograd.reset`, `track`, `detach`, `backward`, and `grad` across all 19 differentiable tensor/scalar ops. Conditional `C99_AUTOGRAD_RUNTIME` adds zero overhead or C ABI change to non-autograd `--native`/`--shared` builds (`examples/train_xor.mr` converges identically across all 3 runtimes in `6.30 ms` native C99).
- **Multi-Core Thread Caching (`src/codegen_native.rs`):** Guarded `mora_matmul_tensor` thread-count lookup behind `m >= 16 && work >= 262144` and cached `sysconf(_SC_NPROCESSORS_ONLN)` once via `pthread_once`, eliminating per-call syscall latency on small matrix multiplies.

### Added (Phase 1: AI Second Brain, First-Class MCP Server & Production Stdlib)
- **First-Class MCP Server (`src/mcp.rs`, `E0410`):** Built-in `mcp.tool(name, desc, handler)`, `mcp.serve_stdio(name, ver)` (NDJSON + `Content-Length` fallback), and `mcp.serve_http(addr, name, ver, [workers])` (`GET /health`, `POST /mcp`, persistent keep-alive + multi-worker option) with automatic JSON `inputSchema` generation from Mora `schema` definitions.
- **Embedded SQLite & Vector BLOB Store (`src/db.rs`, `E0409`):** Bundled `rusqlite 0.33.0` (`MORA_BRAIN_DB` / `:memory:` / WAL mode) providing `db.exec`, `db.exec_params`, `db.query`, `db.query_params`, `db.put_vec`, `db.get_vec`, `db.load_vecs`, `db.vec_keys`, and `db.delete_vec`.
- **Vector Retrieval & 1D Tensor Indexing (`src/tensor.rs`):** Builtins `l2_norm`, `cosine_sim` (1D/1D, `[N, D]`/`[D]`, `[M, D]`/`[N, D]`, zero-norm safe), `topk(scores, k) -> list[i64]`, and 1D indexing `scores[idx] -> f32`.
- **Vault String, Directory, Time & IO Stdlib:** Added `str.{split, contains, starts_with, ends_with, lower, upper, trim, replace, slice, join}`, `fs.{list_dir, mkdir, remove, is_dir}`, `time.{now_ms, sleep_ms}`, and `io.{eprint, read_line}`.
- **SSE Token Streaming, Keep-Alive Pool & Multi-Worker HTTP (`src/runtime.rs`, `src/interpreter.rs`):** Added `llm.stream(prompt, [on_chunk_fn])` incremental SSE streaming (works inside `try/catch` & `spawn`/`join`), HTTP/1.1 client keep-alive connection pooling (`MAX_IDLE_PER_HOST = 8`, `30s` TTL, stale-socket retry), server-side persistent keep-alive loops (`timeout=30, max=1000`), and optional multi-worker scaling (`workers: i64` or `MORA_HTTP_WORKERS`) for `http.serve` & `mcp.serve_http`.
- **Benchmark Suite #3 & Examples:** Added `examples/second_brain_mcp.mr`, `examples/streaming_agent.mr`, and reproducible 8-target stdio MCP benchmark in `examples/compare/mcp/` (`mora_bundle`: `6.03 ms` cold start, `92` code LOC, `0` external deps).

---

## [0.1.0] - 2026-11-30

### Added
- **Core Language & Static Shape Type System (`src/checker.rs`, `src/module_loader.rs`):**
  - Clean brace `{ }` syntax without semicolons, Copy-on-Write `let`/`var` semantics, `schema`, `fn`, `extern fn`, `try/catch`, and `test "name" { ... }` blocks with `assert`, `assert_eq`, and `assert_near`.
  - Relative multi-file `import "./path.mr"` with DFS post-order diamond deduplication, missing/cycle checks (`E0204`), and original `file:line:col` diagnostic source maps (`src/span.rs`).
  - Compile-time tensor shape verification (`f32[Batch, D]`, literal dims, NumPy right-aligned broadcasting, `@` shape compatibility `E0301`–`E0303`) and mandatory runtime boundary `?N` checks (`E0304`, `E0305`, `E0402`).
- **Tensors, 7 Transformer Primitives, Autograd & Local GGUF:**
  - Tensor helpers, activations, reductions, and losses (`zeros`, `ones`, `rand`, `transpose`, `relu`, `exp`, `log`, `sigmoid`, `silu`, `tanh`, `softmax`, `argmax`, `sum`, `mean`, `mse_loss`, `cross_entropy`).
  - End-to-end Transformer primitives across Interpreter, `--vm`, and `--native`: `silu`, `rmsnorm`, `embed`, `rope` (split-half), `cache_write`, `kv_attention`, and `causal_attention`.
  - Reverse-mode automatic differentiation (`autograd.reset`, `track`, `detach`, `backward`, `grad`).
  - Offline GGUF v2/v3 weight loading (`gguf.meta`, `gguf.load` for `F32`, `F16`, `BF16`, `Q8_0`, `Q4_0`) across Interpreter, `--vm`, and `--native`, plus `gguf.tensors`, `gguf.set_meta`, and `gguf.save` upsert checkpointing in Interpreter.
- **AI Agent Primitives, Concurrency, HTTP & Python Interop (`src/runtime.rs`, `src/interpreter.rs`, `src/py_bridge.rs`):**
  - Structured `llm.ask(prompt, Schema)` with strict schema validation and retries (`MORA_LLM_MAX_RETRIES`), `llm.embed` / `llm.embed_one`, cooperative `spawn`/`join` over Tokio `LocalSet`, HTTP server `http.serve` (`Request`/`Response`, `http.text`/`json`/`response`), HTTP client (`http.get`/`post`/`get_json`), `json`, `env`, `fs`, and isolated `py.eval` / `py.call`.
  - Lazy boxed `reqwest::Client` (`#[cold]`), direct `TcpStream` `TCP_NODELAY` + zero-copy `read_buf` HTTP/1.1 fast path for plain `http://`, direct `Vec<f32>` embedding deserialization, and zero-`clap` hot dispatch in `src/cli.rs`, shrinking release `mora` to **`3,148,960 B`** (`~3.00 MiB`).
- **Mora IR, Arena Memory Planner, Bytecode VM & Native C99 AOT (`src/ir.rs`, `src/arena_planner.rs`, `src/vm.rs`, `src/codegen_native.rs`):**
  - `mora ir` inspecting lowered register IR and O(1) `ARENA_MARK`, `PROMOTE_TO_CALLER`, and loop-safe `ARENA_RESET` plans.
  - Register Bytecode VM (`mora run --vm`) and multi-core `pthread` (`MORA_NUM_THREADS`) cache-blocked AVX2/FMA & ARM NEON C99 AOT (`mora build --native`, `--portable`, `--emit-c`), bidirectional `extern fn` + `--link`, C ABI shared exports (`--shared --emit-header`), conditional `C99_GGUF_RUNTIME`, and explicit `E0501` boundary reporting.
- **CLI Tooling, LSP 3.17, Editor Packs & Design System:**
  - Built-in `mora test` runner, canonical comment-preserving `mora fmt`, structured `--json` diagnostics (`E0101`–`E0501`), `--trace` API key redaction (`***`), and pure-Rust `mora lsp` (`src/lsp.rs`).
  - Integrations for VS Code / Cursor / Windsurf (`editors/vscode/` + `package-vsix.py`), Antigravity IDE, Zed, FluxCode, Neovim, Helix, Sublime Text, and Emacs (`editors/`), Graphite & Vermilion SVG brand suite (`assets/brand/`, [`DESIGN.md`](DESIGN.md)), complete bilingual docs (`docs/` + `README*.md`), English Agent Skills (`SKILL.md`, `skills/`), [`llms.txt`](llms.txt), and reproducible benchmark suites (`examples/compare/` + `examples/compare/compute/`).
