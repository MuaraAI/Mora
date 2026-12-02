# Honest v0.2 Scope, Best-Fit Workloads & Roadmap

> Language: **English** | [Bahasa Indonesia](roadmap_ID.md)

This document states what **Mora v0.2.0** already delivers reliably today, where it is not yet the right tool, and what upgrades are planned next.

---

## 1. Where Mora v0.2.0 Shines Today

1. **Fast-Starting CLI AI Agents, MCP Servers, Structured Extractors & Edge Gateways:**
   - Single-binary bundles (`mora build`) measure **`~3.74 MiB`** with full `mora-rt` (`3,917,344 B` runtime stub) or **`~1.20 MiB`** (`1,258,424 B` stub / `1,258,853 B` app bundle, `72.9%` smaller than full `4,645,408 B` `mora` CLI) with `--slim` / `--no-default-features`, paired with `6.03 ms` IDE MCP cold-start and `~6.4 MiB` Peak RSS (`6.94 ms` on Suite 1 baseline), outperforming `bun --compile` (`109.2 MB`), Node (`~79–104 MiB` RSS), and Python (`~14–60 MiB` RSS).
   - Built-in strict JSON schema validation + automatic retries (`llm.ask(prompt, Schema)`), SSE token streaming (`llm.stream`), cooperative concurrency (`spawn`/`join` without `async`/`await`), persistent HTTP/1.1 keep-alive connection pooling, multi-worker HTTP server (`http.serve`), embedded WAL SQLite + `f32` vector BLOB store (`db.*`), and first-class `mcp.*` stdio/HTTP MCP servers drastically shrink boilerplate (`44–92 LOC` vs `166–366 LOC`) with zero external dependencies.
2. **Offline CPU/GPU Tensor, Autograd & Quantized GGUF Binaries (`--native`, `--gpu`):**
   - `mora build --native` compiles `.mr` MLPs, Transformers, reverse-mode autograd loops, and `F32`/`F16`/`BF16`/`Q8_0`/`Q4_0`/`Q4_K` (`Q4_K_M`)/`Q6_K` GGUF loaders down to standalone **`~49.2–74 KiB`** ELF executables linking only system `libc`/`libm`/`libpthread`.
   - Adding `--gpu` (`auto` / `vulkan`) lowers fused `MatMul + Bias + Activation` subgraphs (`GPU_MATMUL_FUSED`) and tensor ops onto live Vulkan 1.0 SPIR-V compute shaders (`~63.2 KiB` ELF, zero `<vulkan/vulkan.h>` dependency via `libvulkan.so.1` dynamic loading, automatic CPU AVX2/NEON fallback on `MORA_GPU=0` or headless hosts), while `--gpu=cuda` / `--gpu=metal` / `--emit-gpu` generate CUDA C++ and Metal compute kernels & runtimes.
   - With multi-core `pthread` cache-blocked GEMM + AVX2/FMA (or ARM NEON) and O(1) Arena loop resets, `--native` outperforms Mojo 1.2 single-thread SIMD, NumPy OpenBLAS, Julia cold JIT, and PyTorch CPU on local dense MLP compute while preserving compile-time tensor shape guarantees (`E0301`–`E0304`).
3. **Compile-Time Shape-Verified Kernels Exported to C & Python (`--shared`):**
   - Write matrix and Transformer kernels with shape checks in `.mr`, then export `.so` + `.h` (`--shared --emit-header`) for direct invocation from C, Rust, or Python `ctypes`.
4. **AI-Coding-Agent-First Engineering Workflows:**
   - Short context (`SKILL.md`), machine-readable `--json` diagnostics (`E0101`–`E0501`), and LSP 3.17 (`mora lsp`) allow AI coding agents to catch tensor mismatches at `mora check` time (5/5 tasks passing in blind agent evals).

---

## 2. Honest v0.2 Limitations

- **GPU Compute Scope:** Vulkan 1.0 Compute (`--gpu=vulkan` / `--gpu=auto`) executes live GPU kernels across `GPU_MATMUL_FUSED`, 2D@2D `MatMul`, and matching-shape elementwise ops; `--gpu=cuda` and `--gpu=metal` emit compilable `.cu` / `.mm` runtimes and `--emit-gpu` kernels (host compilation requires NVIDIA `nvcc` or macOS Xcode Metal SDK). Distributed multi-GPU training and high-throughput LLM serving still belong in PyTorch, JAX, or dedicated inference engines.
- **Interpreter/Native split (`E0501`):** `llm.*`, `http.*`, `mcp.*`, `db.*`, `time.*`, non-literal `json.*`, `py.*`, `gguf.save`, `l2_norm`/`cosine_sim`/`topk`, `spawn`/`join`, and `try`/`catch` execute in the Interpreter / Bundler (`E0501` under `--vm`/`--native`), while `str.*`, `list[T]`, `map[K, V]`, `for-in`, full `schema`, `enum` (including recursive ASTs via `list[Self]`/`map[K, Self]`), `Option[T]`, `Result[T, E]`, exhaustive `match`, postfix `?`, `fs.*`, `os.{args, exit}`, `proc.run`/`ProcResult`, and `io.{eprint, read_line}` compile directly to standalone C99 via `--native` (`C99_SYS_RUNTIME` / `C99_OS_RUNTIME`).
- **Daemon & Systems Orchestration Scope (Phase 4 In Progress):** Stage 0.1 (`map[K, V]`, `proc.run`, `os.args`/`os.exit`, `str` byte ops), Stage 0.2a (`--native` C99 for `str.*`, `list[T]`, `for-in`, full `schema`), Stage 0.2b (`--native` C99 for `map[K, V]`, `fs.*`, `os.{args, exit}`, `proc.run`, `io.{eprint, read_line}`), and Stage 0.2c (`--native` C99 for `enum`, `Option[T]`, `Result[T, E]`, exhaustive `match`, and postfix `?`) are complete; Stage-1 self-hosting (`morac.mr`), streaming pipes/`chan[T]`/`select`/Unix sockets/`http.request`/`llm.chat` remain next.

---

## 3. Roadmap Status & Next Upgrades

### Phase 1: AI Second Brain, First-Class MCP Server & Production Agent Stdlib (Complete)
- **Completed: First-Class MCP Server Primitives (`mcp.*` & `io.*`):** Built-in `mcp.tool`, `mcp.serve_stdio`, and `mcp.serve_http` (`src/mcp.rs`) with automatic JSON `inputSchema` generation from Mora `schema` definitions, plus `io.read_line` and `io.eprint`.
- **Completed: Top-K Vector Retrieval & Cosine Similarity:** Builtins `topk(scores, k)`, `l2_norm`, and `cosine_sim` (`src/tensor.rs`) plus 1D tensor indexing `scores[idx]`.
- **Completed: Embedded SQLite & Hybrid Vector/Metadata Store (`db.*`):** Built-in bundled `rusqlite` WAL database and raw `f32` vector BLOB store (`db.exec`, `db.exec_params`, `db.query`, `db.query_params`, `db.put_vec`, `db.get_vec`, `db.load_vecs`, `db.vec_keys`, `db.delete_vec` in `src/db.rs`).
- **Completed: Knowledge-Vault Text, Directory & Time Stdlib:** `str.*` (`split`, `contains`, `starts_with`, `ends_with`, `lower`, `upper`, `trim`, `replace`, `slice`, `join`), `fs.{list_dir, mkdir, remove, is_dir}`, and `time.{now_ms, sleep_ms}`.
- **Completed: SSE Token Streaming, Persistent HTTP Keep-Alive Pool & Multi-Worker HTTP Server:** `llm.stream` SSE incremental streaming (stdout + per-token callbacks + `spawn`/`join` + `https://` fallback), shared client keep-alive socket pooling (`MAX_IDLE_PER_HOST = 8`, `30s` TTL), and multi-worker `http.serve` / `mcp.serve_http` (`workers: i64` or `MORA_HTTP_WORKERS`) with persistent keep-alive loops (`src/runtime.rs`, `src/interpreter.rs`).
- **Completed: Benchmark Suite #3 (AI Second Brain + MCP Server):** Cross-language 5-language / 8-target comparison ([`examples/compare/mcp/README.md`](../examples/compare/mcp/README.md)) proving `6.03 ms` cold start in `92` code LOC with `100%` Top-K parity.

### Phase 2: GGUF K-Quants, Native Autograd & GPU Compute Backend via Mora IR (Complete)
- **Completed (Sprint 1): Expanded GGUF K-Quant Kernels (`Q4_K` / `Q4_K_M` & `Q6_K`):** Exact 256-element super-block dequantization and encoding across Rust (`src/gguf.rs`), Bytecode VM (`--vm`), and conditional C99 AOT (`src/codegen_native.rs`).
- **Completed (Sprint 1): Native-Compiled Autograd (`--vm` & `--native`):** Lowered `autograd.*` primitives and constant `json.parse("<lit>", f32[...])` tensor literals into Mora IR (`src/ir.rs`), Arena Planner (`src/arena_planner.rs`), Bytecode VM (`src/vm.rs`), and conditional `C99_AUTOGRAD_RUNTIME` (`src/codegen_native.rs`) with O(1) tape resets across epochs (`examples/train_xor.mr` converges identically across all 3 backends).
- **Completed (Sprint 2): GPU Offloading (Vulkan Compute / CUDA / Metal) via Mora IR (`src/gpu.rs`):** Fuses `MatMul + Bias + Activation` subgraphs (`GpuMatmulFused`) in Mora IR, embeds validated SPIR-V 1.0 compute shaders with a zero-header dynamic `libvulkan` runtime & persistent mapped device buffers (`--gpu=vulkan` verified live on Intel HD Graphics 520 with `MORA_GPU=0` CPU fallback parity), and emits standalone CUDA (`.cu`) & Metal (`.metal`/`.mm`) compute kernels & runtimes (`--gpu=cuda`, `--gpu=metal`, `--emit-gpu`).

### Phase 3: Slim `mora-rt` Runtime Split, Package Manifest & Richer LSP (Complete)
- **Completed (Sprint 1): Dedicated `mora-rt` Bundle Binary Split (`--slim`, `--runtime`):** Decoupled `clap`, `lsp.rs`, `fmt.rs`, `codegen_native.rs`, `gpu.rs`, `ir.rs`, `arena_planner.rs`, and `vm.rs` into feature-gated `src/bin/mora_rt.rs`, producing a `3,917,312 B` (~3.74 MiB) full runtime stub (with TLS + SQLite) and `1,258,424 B` (~1.20 MiB, `73.5%` smaller than `4,751,424 B` `mora`) ultra-slim stub with `--no-default-features`.
- **Completed (Sprint 1): Native Package Manager & Manifest (`mora.toml` / `mora.lock`):** Added `mora init`, `mora pkg {list, check, add, lock}` (pure-Rust TOML parser + deterministic SHA-256 lockfile in `src/manifest.rs`), named imports (`import "pkg"` / `import "pkg/sub"`) alongside `./path.mr`, and default project entry discovery across `check`, `run`, `build`, and `ir`.
- **Completed (Sprint 2): Richer LSP 3.17 Intelligence (`src/lsp.rs`):** Added cross-file `references`, `prepareRename`/`rename` (local shadowing-safe + workspace-wide `fn`/`schema`), `workspace/symbol`, package-aware `import "pkg"` definition jumps, quick-fix `codeAction` edits (`E0301`–`E0304`, `E0308`), and full `semanticTokens` aligned with [`DESIGN.md`](../DESIGN.md).

### Phase 4: Systems & Daemon Orchestration (`v0.3` In Progress)
Expanding Mora from single-shot AI agents and MCP servers into self-hosting toolchain & always-on daemon/process orchestrators:
1. **Stage 0.1 (Complete on `main`): Bootstrap & Core OS Primitives (`map[K, V]`, `proc.run`, `os.*`, `str` Bytes):** Added ordered CoW `map[K, V]` (`str`/`i64`/`bool` keys, `.get`/`.has`/`.remove`/`.keys`/`.values`/`.len`, `json.parse`/`stringify`), `ProcResult` & synchronous `proc.run(cmd, args, [env])`, `os.args()` / uncatchable `os.exit(code)`, unified `mora run ... -- <args>` + bundled arg forwarding, and `str.byte_at`/`str.from_byte`.
2. **Stage 0.2a (Complete): Native C99 AOT for `str.*`, `list[T]`, `for-in` & Full `schema` (`src/ir.rs`, `src/codegen_native.rs`, `src/arena_planner.rs`):** Conditional `C99_SYS_RUNTIME` (0 overhead if unused) adding CoW `list[T]`, `for item in xs`, arbitrary chained `s.items[i].field = v` mutation, deep structural `==`/`!=`, `Value::Display`-exact formatting, topological schema ordering, and all 12 `str.*` stdlib primitives in standalone native binaries (`--native`).
3. **Stage 0.2b (Complete): Native C99 AOT for OS/Process/Map Compiler Subset (`src/ir.rs`, `src/codegen_native/`, `src/arena_planner.rs`, `src/vm.rs`, `src/diagnostic.rs`):** Sorted CoW `MoraMap` (`str`/`i64`/`bool` keys, `.get`/`.has`/`.remove`/`.keys`/`.values`/`.len`, nested CoW container & schema mutations), conditional `C99_OS_RUNTIME` (`fs.*`, `os.{args, exit}`, `io.{eprint, read_line}`, POSIX `proc.run` + `ProcResult` with multiplexed `poll()` pipes & custom `env`), and clean `E0501` gating on `--vm`.
4. **Stage 0.2c (Complete): Native C99 AOT for `enum` / `Option[T]` / `Result[T, E]` / Exhaustive `match` & Postfix `?` (`src/parser.rs`, `src/checker/`, `src/interpreter/`, `src/bundler/`, `src/ir.rs`, `src/codegen_native/`, `src/fmt.rs`, `src/lsp/`):** Added postfix `?` error/option propagation across all backends (bypassing `try/catch`) and full native C99 support for recursive AST enums (`list[Self]`/`map[K, Self]`), `Option[T]`, `Result[T, E]`, exhaustive `match`, CoW structural helpers (`mora_mark_shared_*`/`mora_eq_*`/`mora_fmt_*`), `Tensor` promotion into `g_mora_sys_arena`, and direct by-value cycle + `--vm` `E0501` gating.
5. **Subprocess Bidirectional Pipe Management (`proc.spawn`):** Non-blocking line-by-line `stdin`/`stdout` JSON-RPC pipes, process-group `kill`, and timeout guards beyond synchronous `proc.run`.
6. **Multi-Channel Concurrency (`chan[T]`, `select`):** Cooperative typed channels and multi-source event `select` across concurrent async tasks.
7. **OS Controls & Unix Domain Sockets (`os.chmod`, signals, `unix.*`):** File mode helpers, `SIGTERM`/`SIGINT` signal hooks, and filesystem-permissioned `unix.listen` / `unix.connect` sockets (`0600`/`0700`).
8. **Generic HTTP Headers & SSE Client (`http.request`, `http.sse`):** Full custom-header HTTP calls (bearer tokens, webhook HMAC verification) and generic SSE streaming client beyond `llm.stream`.
9. **Multi-Turn Tool Calling & TOML/Registry (`llm.chat`, `toml.parse`, `mora publish`):** Structured multi-role tool calling, pure-Rust `toml.parse` stdlib exposure from [`src/manifest.rs`](../src/manifest.rs), and remote package registry distribution in `mora pkg`.
