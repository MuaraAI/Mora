# Changelog

> Language: **English** | [Bahasa Indonesia](CHANGELOG_ID.md)

All notable changes to **Mora (`.mr`)** are documented in this file. Format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and Semantic Versioning.

---

## [Unreleased]

Planned next upgrades tracked in [`docs/roadmap.md`](docs/roadmap.md):
- **Phase 1 — AI Second Brain, First-Class MCP Server & Production Stdlib:** `mcp.*` (`stdio` + Streamable HTTP with auto JSON Schema generation from Mora `schema`) and `io.read_line`/`io.eprint`, `topk` / `l2_norm` / `cosine_sim`, embedded SQLite & vector store (`db.*`), vault string/directory/time helpers, SSE streaming (`llm.stream`), persistent HTTP keep-alive connection pooling, multi-worker `http.serve`, and Benchmark Suite #3 (AI Second Brain + MCP Server).
- **Phase 2 — GPU Compute Backend via Mora IR:** CUDA / Vulkan / Metal tensor offloading, extended GGUF K-quant kernels (`Q4_K_M`, `Q6_K`), and native-compiled autograd.
- **Phase 3 — Ultra-Slim Runtime Split & Package Ecosystem:** Dedicated `< 1 MB` `mora-rt` bundle runtime separation, package manifest/registry tooling, and richer LSP 3.17 code actions.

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
  - Lazy boxed `reqwest::Client` (`#[cold]`), direct `TcpStream` `TCP_NODELAY` + zero-copy `read_buf` HTTP/1.1 fast path for plain `http://`, direct `Vec<f32>` embedding deserialization, and zero-`clap` hot dispatch in `src/cli.rs` — shrinking release `mora` to **`3,148,960 B`** (`~3.00 MiB`).
- **Mora IR, Arena Memory Planner, Bytecode VM & Native C99 AOT (`src/ir.rs`, `src/arena_planner.rs`, `src/vm.rs`, `src/codegen_native.rs`):**
  - `mora ir` inspecting lowered register IR and O(1) `ARENA_MARK`, `PROMOTE_TO_CALLER`, and loop-safe `ARENA_RESET` plans.
  - Register Bytecode VM (`mora run --vm`) and multi-core `pthread` (`MORA_NUM_THREADS`) cache-blocked AVX2/FMA & ARM NEON C99 AOT (`mora build --native`, `--portable`, `--emit-c`), bidirectional `extern fn` + `--link`, C ABI shared exports (`--shared --emit-header`), conditional `C99_GGUF_RUNTIME`, and explicit `E0501` boundary reporting.
- **CLI Tooling, LSP 3.17, Editor Packs & Design System:**
  - Built-in `mora test` runner, canonical comment-preserving `mora fmt`, structured `--json` diagnostics (`E0101`–`E0501`), `--trace` API key redaction (`***`), and pure-Rust `mora lsp` (`src/lsp.rs`).
  - Integrations for VS Code / Cursor / Windsurf (`editors/vscode/` + `package-vsix.py`), Antigravity IDE, Zed, FluxCode, Neovim, Helix, Sublime Text, and Emacs (`editors/`), Graphite & Vermilion SVG brand suite (`assets/brand/`, [`DESIGN.md`](DESIGN.md)), complete bilingual docs (`docs/` + `README*.md`), English Agent Skills (`SKILL.md`, `skills/`), [`llms.txt`](llms.txt), and reproducible benchmark suites (`examples/compare/` + `examples/compare/compute/`).
