# Honest v0.1 Scope, Best-Fit Workloads & Roadmap

> Language: **English** | [Bahasa Indonesia](roadmap_ID.md)

This document states what **Mora v0.1.0** already delivers reliably today, where it is not yet the right tool, and what upgrades are planned next.

---

## 1. Where Mora v0.1.0 Shines Today

1. **Fast-Starting CLI AI Agents, Structured Extractors & Edge Gateways:**
   - Single-binary bundles (`mora build`) measure **`~3.15 MB`** with `~6.9 ms` cold execution and `~4.9–5.1 MiB` Peak RSS locally, beating Go (`6.77 MB`), Bun compiled (`109.2 MB`), Node (`~104 MiB` RSS), and Python (`~60 MiB` RSS).
   - Built-in strict JSON schema validation + automatic retries (`llm.ask(prompt, Schema)`), cooperative concurrency (`spawn`/`join` without `async`/`await`), and HTTP server (`http.serve`) require 4–7x fewer lines of code (`44 LOC` vs `228–316 LOC`) with zero external dependencies.
2. **Offline CPU Tensor & Quantized GGUF Inference Binaries (`--native`):**
   - `mora build --native` compiles `.mr` MLPs and Transformers (including `F32`/`F16`/`BF16`/`Q8_0`/`Q4_0` GGUF loaders) down to standalone **`~49.2 KiB`** ELF executables linking only system `libc`/`libm`/`libpthread`.
   - With multi-core `pthread` cache-blocked GEMM + AVX2/FMA (or ARM NEON) and O(1) Arena loop resets, `--native` outperforms Mojo 1.2 single-thread SIMD, NumPy OpenBLAS, Julia cold JIT, and PyTorch CPU on local dense MLP compute while preserving compile-time tensor shape guarantees (`E0301`–`E0304`).
3. **Compile-Time Shape-Verified Kernels Exported to C & Python (`--shared`):**
   - Write matrix and Transformer kernels with shape checks in `.mr`, then export `.so` + `.h` (`--shared --emit-header`) for seamless invocation from C, Rust, or Python `ctypes`.
4. **AI-Coding-Agent-First Engineering Workflows:**
   - Short context (`SKILL.md`), machine-readable `--json` diagnostics (`E0101`–`E0501`), and LSP 3.17 (`mora lsp`) allow AI coding agents to catch tensor mismatches at `mora check` time (5/5 tasks passing in blind agent evals).

---

## 2. Honest v0.1 Limitations

- **CPU-only execution:** No CUDA, Vulkan, or Metal GPU backend exists in v0.1. Large-scale training or high-throughput GPU LLM serving belongs in PyTorch, JAX, CUDA, or dedicated inference engines today.
- **Interpreter/Native split (`E0501`):** `llm.*`, `http.*`, `json.*`, `fs.*`, `py.*`, `autograd.*`, `gguf.save`, `spawn`/`join`, `try`/`catch`, and `list[T]` only execute in the Interpreter / Bundler; calling them under `--vm` or `--native` is rejected at IR lowering (`E0501`).
- **Missing MCP Server & AI Second Brain primitives in v0.1:** Building a pure-`.mr` IDE MCP server or long-lived AI Second Brain requires several missing stdlib blocks today: no `stdin`/`stderr` or built-in `mcp.*` JSON-RPC transport yet, no `topk` / cosine similarity beyond `argmax`, no mutable cross-request persistence store (`db.*` / SQLite) between `http.serve` requests, and minimal text/directory/time helpers (`fs.*` currently supports `read`, `write`, and `exists` only).
- **Missing production server/network primitives in stdlib:**
  - `llm.*` performs standard request/response calls today; built-in **SSE token streaming** (`llm.stream`) is not yet exposed in stdlib.
  - Plain HTTP requests currently use single-shot `Connection: close` TCP connections rather than a persistent keep-alive connection pool.
  - HTTP serving (`http.serve`) runs on a single-threaded Tokio `LocalSet` event loop (ideal for I/O-bound agent orchestration, not CPU-bound multi-worker web scale).
- **Limited general-purpose stdlib & ecosystem:** No built-in SQLite/database client, no package registry/lockfile manager, and autograd is currently Interpreter-only.

---

## 3. Planned Upgrade Roadmap

### Phase 1: AI Second Brain, First-Class MCP Server & Production Agent Stdlib
- **First-Class MCP Server Primitives (`mcp.*` & `io.*`):** Built-in Model Context Protocol server over **`stdio`** and **Streamable HTTP** (`mcp.tool(...)`, `mcp.serve_stdio()`, `mcp.serve_http(...)`) that automatically generates MCP tool input/output JSON Schemas directly from Mora `schema` definitions (building on the JSON-RPC stdio framing pattern already implemented in [`src/lsp.rs`](../src/lsp.rs)), plus `io.read_line` / `io.eprint` primitives.
- **Top-K Vector Retrieval & Cosine Similarity:** Native `topk(scores, k)`, `l2_norm`, and `cosine_sim` builtins alongside existing `@` and `argmax` so semantic memory retrieval returns ranked Top-K hits instead of only Top-1.
- **Embedded SQLite & Hybrid Vector/Metadata Store (`db.*`):** Built-in local persistence for AI Second Brain notes, tags, timestamps, audit logs, and embedding matrices, enabling durable state across stateless `http.serve` and MCP tool requests with zero external DB server.
- **Knowledge-Vault Text, Directory & Time Stdlib:** Text chunking/manipulation (`str.split`, `str.contains`, `str.slice`, `str.lower`), directory scanning (`fs.list_dir`, `fs.mkdir`), and timestamps (`time.now_ms`).
- **Built-in SSE Token Streaming, Persistent HTTP Keep-Alive Pool & Multi-Worker HTTP Server:** Streaming chat completions (`llm.stream` inside `try/catch` and `spawn`/`join`), shared HTTP/HTTPS keep-alive connection pooling in [`src/runtime.rs`](../src/runtime.rs), and optional `SO_REUSEPORT` / multi-worker scaling for `http.serve`.
- **Planned Benchmark Suite #3 — AI Second Brain + MCP Server:** Cross-language head-to-head comparison (**Mora** vs **Python `fastmcp`** vs **TypeScript/Bun `@modelcontextprotocol/sdk`** vs **Go `mcp-go`** vs **Rust `rmcp`**) measuring IDE cold-start latency, idle background Peak RSS, standalone binary size, Top-K hybrid search speed, and LOC.

### Phase 2: GPU Compute Backend via Mora IR
- **GPU Offloading (CUDA / Vulkan / Metal):** Lower annotated tensor subgraphs from Mora IR onto GPU kernels while retaining exact compile-time shape checking and Arena memory lifetimes on host & device.
- **Expanded GGUF K-Quant Kernels:** Native C99 / GPU dequantization & matmul kernels for common community GGUF formats beyond `F32`/`F16`/`BF16`/`Q8_0`/`Q4_0` (such as `Q4_K_M` and `Q6_K`).
- **Native-Compiled Autograd:** Bring selected forward+backward training loops into Mora IR and `--native`.

### Phase 3: Ultra-Slim Runtime Split & Package Ecosystem
- **Dedicated `< 1 MB` `mora-rt` Bundle Binary:** Decouple `clap`, `lsp.rs`, `fmt.rs`, and `codegen_native.rs` from bundled runtime executables (`mora build`) to shrink agent & MCP server bundles below `1 MB`.
- **Package Manager & Registry Manifest:** Native `mora.toml` / module dependency resolution alongside existing relative `import "./path.mr"`.
- **Richer LSP 3.17 Intelligence:** Cross-file rename, quick-fix code actions for `E0301`–`E0304`, and semantic tokens aligned with [`DESIGN.md`](../DESIGN.md).
