# Honest v0.1 Scope, Best-Fit Workloads & Roadmap

> Language: **English** | [Bahasa Indonesia](roadmap_ID.md)

This document states what **Mora v0.1.0** already delivers reliably today, where it is not yet the right tool, and what upgrades are planned next.

---

## 1. Where Mora v0.1.0 Shines Today

1. **Fast-Starting CLI AI Agents, MCP Servers, Structured Extractors & Edge Gateways:**
   - Single-binary bundles (`mora build`) measure **`~4.24 MiB`** (`4,447,447 B` in Suite 3 with bundled SQLite included) with `6.03 ms` IDE MCP cold-start and `~6.4 MiB` Peak RSS (`6.94 ms` on Suite 1 baseline), outperforming `bun --compile` (`109.2 MB`), Node (`~79–104 MiB` RSS), and Python (`~14–60 MiB` RSS).
   - Built-in strict JSON schema validation + automatic retries (`llm.ask(prompt, Schema)`), SSE token streaming (`llm.stream`), cooperative concurrency (`spawn`/`join` without `async`/`await`), persistent HTTP/1.1 keep-alive connection pooling, multi-worker HTTP server (`http.serve`), embedded WAL SQLite + `f32` vector BLOB store (`db.*`), and first-class `mcp.*` stdio/HTTP MCP servers drastically shrink boilerplate (`44–92 LOC` vs `166–366 LOC`) with zero external dependencies.
2. **Offline CPU Tensor, Autograd & Quantized GGUF Binaries (`--native`):**
   - `mora build --native` compiles `.mr` MLPs, Transformers, reverse-mode autograd loops, and `F32`/`F16`/`BF16`/`Q8_0`/`Q4_0`/`Q4_K` (`Q4_K_M`)/`Q6_K` GGUF loaders down to standalone **`~49.2–74 KiB`** ELF executables linking only system `libc`/`libm`/`libpthread`.
   - With multi-core `pthread` cache-blocked GEMM + AVX2/FMA (or ARM NEON) and O(1) Arena loop resets, `--native` outperforms Mojo 1.2 single-thread SIMD, NumPy OpenBLAS, Julia cold JIT, and PyTorch CPU on local dense MLP compute while preserving compile-time tensor shape guarantees (`E0301`–`E0304`).
3. **Compile-Time Shape-Verified Kernels Exported to C & Python (`--shared`):**
   - Write matrix and Transformer kernels with shape checks in `.mr`, then export `.so` + `.h` (`--shared --emit-header`) for direct invocation from C, Rust, or Python `ctypes`.
4. **AI-Coding-Agent-First Engineering Workflows:**
   - Short context (`SKILL.md`), machine-readable `--json` diagnostics (`E0101`–`E0501`), and LSP 3.17 (`mora lsp`) allow AI coding agents to catch tensor mismatches at `mora check` time (5/5 tasks passing in blind agent evals).

---

## 2. Honest v0.1 Limitations

- **CPU-only execution:** No CUDA, Vulkan, or Metal GPU backend exists yet. Large-scale training or high-throughput GPU LLM serving belongs in PyTorch, JAX, CUDA, or dedicated inference engines until Phase 2 Sprint 2 GPU offloading lands.
- **Interpreter/Native split (`E0501`):** `llm.*`, `http.*`, `mcp.*`, `db.*`, `str.*`, `fs.*`, `time.*`, `io.*`, non-literal `json.*`, `py.*`, `gguf.save`, `l2_norm`/`cosine_sim`/`topk`, `spawn`/`join`, `try`/`catch`, and `list[T]` only execute in the Interpreter / Bundler; calling them under `--vm` or `--native` is rejected cleanly at IR lowering (`E0501`).
- **Remaining ecosystem & packaging work:** While embedded SQLite (`db.*`), first-class MCP servers (`mcp.*`), SSE streaming (`llm.stream`), HTTP keep-alive connection pooling, multi-worker `http.serve`, GGUF K-Quant codecs (`Q4_K_M`, `Q6_K`), and native-compiled autograd (`--vm` & `--native`) are shipped, Mora still does not ship GPU compute offloading, a package manager/registry (`mora.toml`), or a sub-`1 MB` stripped `mora-rt` bundle binary (remaining in Phase 2 Sprint 2 and Phase 3).

---

## 3. Roadmap Status & Next Upgrades

### Phase 1: AI Second Brain, First-Class MCP Server & Production Agent Stdlib (Complete)
- **Completed: First-Class MCP Server Primitives (`mcp.*` & `io.*`):** Built-in `mcp.tool`, `mcp.serve_stdio`, and `mcp.serve_http` (`src/mcp.rs`) with automatic JSON `inputSchema` generation from Mora `schema` definitions, plus `io.read_line` and `io.eprint`.
- **Completed: Top-K Vector Retrieval & Cosine Similarity:** Builtins `topk(scores, k)`, `l2_norm`, and `cosine_sim` (`src/tensor.rs`) plus 1D tensor indexing `scores[idx]`.
- **Completed: Embedded SQLite & Hybrid Vector/Metadata Store (`db.*`):** Built-in bundled `rusqlite` WAL database and raw `f32` vector BLOB store (`db.exec`, `db.exec_params`, `db.query`, `db.query_params`, `db.put_vec`, `db.get_vec`, `db.load_vecs`, `db.vec_keys`, `db.delete_vec` in `src/db.rs`).
- **Completed: Knowledge-Vault Text, Directory & Time Stdlib:** `str.*` (`split`, `contains`, `starts_with`, `ends_with`, `lower`, `upper`, `trim`, `replace`, `slice`, `join`), `fs.{list_dir, mkdir, remove, is_dir}`, and `time.{now_ms, sleep_ms}`.
- **Completed: SSE Token Streaming, Persistent HTTP Keep-Alive Pool & Multi-Worker HTTP Server:** `llm.stream` SSE incremental streaming (stdout + per-token callbacks + `spawn`/`join` + `https://` fallback), shared client keep-alive socket pooling (`MAX_IDLE_PER_HOST = 8`, `30s` TTL), and multi-worker `http.serve` / `mcp.serve_http` (`workers: i64` or `MORA_HTTP_WORKERS`) with persistent keep-alive loops (`src/runtime.rs`, `src/interpreter.rs`).
- **Completed: Benchmark Suite #3 (AI Second Brain + MCP Server):** Cross-language 5-language / 8-target comparison ([`examples/compare/mcp/README.md`](../examples/compare/mcp/README.md)) proving `6.03 ms` cold start in `92` code LOC with `100%` Top-K parity.

### Phase 2: GGUF K-Quants, Native Autograd & GPU Compute Backend via Mora IR
- **Completed (Sprint 1): Expanded GGUF K-Quant Kernels (`Q4_K` / `Q4_K_M` & `Q6_K`):** Exact 256-element super-block dequantization and encoding across Rust (`src/gguf.rs`), Bytecode VM (`--vm`), and conditional C99 AOT (`src/codegen_native.rs`).
- **Completed (Sprint 1): Native-Compiled Autograd (`--vm` & `--native`):** Lowered `autograd.*` primitives and constant `json.parse("<lit>", f32[...])` tensor literals into Mora IR (`src/ir.rs`), Arena Planner (`src/arena_planner.rs`), Bytecode VM (`src/vm.rs`), and conditional `C99_AUTOGRAD_RUNTIME` (`src/codegen_native.rs`) with O(1) tape resets across epochs (`examples/train_xor.mr` converges identically across all 3 backends).
- **Next (Sprint 2): GPU Offloading (Vulkan Compute / CUDA / Metal):** Lower eligible tensor subgraphs from Mora IR onto GPU kernels while retaining compile-time shape checking and Arena memory lifetimes on host & device.

### Phase 3: Ultra-Slim Runtime Split & Package Ecosystem
- **Dedicated `< 1 MB` `mora-rt` Bundle Binary:** Decouple `clap`, `lsp.rs`, `fmt.rs`, and `codegen_native.rs` from bundled runtime executables (`mora build`) to shrink agent & MCP server bundles below `1 MB`.
- **Package Manager & Registry Manifest:** Native `mora.toml` / module dependency resolution alongside existing relative `import "./path.mr"`.
- **Richer LSP 3.17 Intelligence:** Cross-file rename, quick-fix code actions for `E0301`–`E0304`, and semantic tokens aligned with [`DESIGN.md`](../DESIGN.md).
