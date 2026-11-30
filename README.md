<p align="center">
  <img src="assets/brand/mora-banner.svg" alt="Mora Programming Language" width="100%" />
</p>

# Mora (`.mr`)

> Language: **English** | [Bahasa Indonesia](README_ID.md)

**Mora** is an AI-first programming language by **MuaraAI** (`v0.1.0`, Apache-2.0) that unifies **compile-time tensor shape checking**, **reverse-mode autograd**, **structured AI agent primitives**, **local quantized GGUF weight loading & checkpointing**, **Python & C ABI FFI (`extern fn` / `--shared`)**, and **Mora IR + Automatic Arena Memory Planner + Mora Bytecode VM (`--vm`) + Native C99 Multi-Core Auto-SIMD AOT (`--native`)**.

---

## Documentation Hub

All guides are available in **English** and **Bahasa Indonesia** (`*_ID.md`), while agent skill files (`SKILL.md` and `skills/*/SKILL.md`) are maintained in **English** for universal AI coding agent compatibility.

| Guide | English | Bahasa Indonesia | Focus |
| --- | --- | --- | --- |
| **Documentation Hub** | [docs/README.md](docs/README.md) | [docs/README_ID.md](docs/README_ID.md) | Role-based reading paths & complete index |
| **Getting Started** | [docs/getting-started.md](docs/getting-started.md) | [docs/getting-started_ID.md](docs/getting-started_ID.md) | Build from source, 5-minute tour, `.env` setup |
| **Language Guide** | [docs/language-guide.md](docs/language-guide.md) | [docs/language-guide_ID.md](docs/language-guide_ID.md) | `{ }` syntax, CoW semantics, `import`, `test`, `fmt` |
| **Tensors, Transformer & Autograd** | [docs/tensors-and-autograd.md](docs/tensors-and-autograd.md) | [docs/tensors-and-autograd_ID.md](docs/tensors-and-autograd_ID.md) | Shape system, `?N`, `@`, 7 Transformer ops, autograd, GGUF |
| **AI Agents & Stdlib** | [docs/agents-and-stdlib.md](docs/agents-and-stdlib.md) | [docs/agents-and-stdlib_ID.md](docs/agents-and-stdlib_ID.md) | `llm.*`, `spawn`/`join`, `http.serve`, fast HTTP/1.1 path, `json`, `fs`, `py.*` |
| **Native AOT, VM & C FFI** | [docs/native-aot-and-vm.md](docs/native-aot-and-vm.md) | [docs/native-aot-and-vm_ID.md](docs/native-aot-and-vm_ID.md) | Mora IR, O(1) Arena Planner, `--vm`, `--native`, `--shared`, `extern fn` |
| **CLI, Diagnostics & LSP** | [docs/cli-and-diagnostics.md](docs/cli-and-diagnostics.md) | [docs/cli-and-diagnostics_ID.md](docs/cli-and-diagnostics_ID.md) | Flags, `--json`, `--trace`, `E0101`–`E0501`, LSP 3.17 |
| **Benchmarks & Methodology** | [docs/benchmarks.md](docs/benchmarks.md) | [docs/benchmarks_ID.md](docs/benchmarks_ID.md) | Full 8-target AI Agent & 8-target Compute benchmark reports |
| **Scope & Roadmap** | [docs/roadmap.md](docs/roadmap.md) | [docs/roadmap_ID.md](docs/roadmap_ID.md) | Honest v0.1 limits, sweet spots, and upcoming upgrades |
| **Editor Integrations** | [editors/README.md](editors/README.md) | [editors/README_ID.md](editors/README_ID.md) | VS Code, Antigravity, Zed, FluxCode, Neovim, Helix, Sublime, Emacs |
| **Brand & Design System** | [DESIGN.md](DESIGN.md) | [DESIGN_ID.md](DESIGN_ID.md) | Graphite & Vermilion palette, WCAG 2.1 tokens, G1 logo geometry |

---

## Architecture & Execution Modes

Mora runs **three execution modes** on top of one shared parser, multi-file `import` resolver (with `file:line` source mapping), and static type/shape checker:

1. **Interpreter & Single-Binary Bundler (`mora run` / `mora build`):**
   - Single-threaded tree-walking interpreter running on Tokio `LocalSet` (I/O concurrency for `spawn`/`join` and `http.serve` with zero `async`/`await` boilerplate).
   - Supports the complete language surface: `llm.*`, `http.*`, `json.*`, `fs.*`, `py.*`, `autograd.*`, `gguf.*` (`meta`, `tensors`, `load`, `save`, `set_meta`), Transformer primitives, `try/catch`, and `list[T]`.
   - `mora build` (without `--native`) packs the resolved module graph + runtime into a standalone **~3.15 MB** (`3,150,929 B`) native executable.
   - Features a lazy boxed `reqwest::Client` (`#[cold]`), a direct `TcpStream` `TCP_NODELAY` single-write + zero-copy `read_buf` HTTP/1.1 fast path for `http://`, direct `Vec<f32>` embedding deserialization, and a zero-`clap` CLI hot path (`src/runtime.rs`, `src/cli.rs`).

2. **Mora Bytecode VM (`mora run --vm`):**
   - Executes register bytecode lowered from **Mora IR** + the **Automatic Arena Memory Planner** for tensor and Transformer primitives, `env.*`, and `gguf.meta`/`gguf.load` with runtime shape assertions (`E0402`), avoiding Tokio runtime startup and external C compilers.

3. **Native C99 Multi-Core Auto-SIMD AOT & C Shared Library (`mora ir` / `mora build --native` / `--shared` / `--emit-c`):**
   - Lowers compute code to Mora IR, inserts `ARENA_MARK`, `PROMOTE_TO_CALLER`, and loop-safe `ARENA_RESET` instructions for O(1) temporary tensor reclamation, and emits standalone C99.
   - Compiles cache-blocked multi-core GEMM (`pthread`, `MORA_NUM_THREADS=1..32`) + auto-SIMD **AVX2/FMA** or **ARM NEON** (`-march=native` by default, or `--portable`), Transformer kernels, `env.get`/`env.get_or`, conditional pure-C99 `gguf.meta`/`gguf.load` (`F32`/`F16`/`BF16`/`Q8_0`/`Q4_0`), bidirectional C ABI via `extern fn` + `--link`, and shared libraries via `--shared --emit-header`.
   - Interpreter-only runtime features (`autograd.*`, `py.*`, `llm.*`, `http.*`, `fs.*`, `gguf.save`/`set_meta`/`tensors`, `spawn`/`join`, `try/catch`, `list[T]`) are rejected cleanly at compile time with diagnostic code **`E0501`** on `--vm`, `--native`, `--shared`, and `--emit-c`.

### Honest Positioning

Structured LLM schema validation can also be built in Python (Pydantic/Instructor), TypeScript, Go, or Rust. Mora differentiates itself by unifying:
- **Compile-time tensor shape verification** (`f32[Batch, 512] @ f32[512, 256]`) before any code runs (`E0301`–`E0303`) plus explicit `?N` runtime boundaries (`E0304`, `E0402`).
- **Two complementary deployment footprints:** standalone **3.15 MB** fast-starting agent/CLI bundles (`~6.94 ms` local cold run, `~4.9 MiB` RSS) and tiny **~49.2 KiB** (`50,408 B`) dependency-free native ELF compute/GGUF binaries beating Mojo 1.2 single-thread SIMD, NumPy, Julia cold JIT, and PyTorch CPU on local dense MLP compute.
- **Machine-first developer ergonomics:** `--json` structured diagnostics (`E0101`–`E0501`), secret-redacted `--trace`, built-in `mora test` & `mora fmt`, pure-Rust `mora lsp`, and concise Agent Skills (`SKILL.md`).

---

## Key Capabilities

- **Clean `{ }` Syntax & Multi-File Modules:** Semicolon-free syntax with `import "./path.mr"` (automatic diamond deduplication, missing-path & cycle detection `E0204`, diagnostics mapped to original `file:line`), `schema`, `fn`, `extern fn`, `test "name" { ... }`, `let`/`var` Copy-on-Write values, `if/else`, `while`, `for`, `break`/`continue`, `return`, and `try { ... } catch e { ... }`.
- **Tensors (`f32`), Transformer Primitives, Activations & Autograd:**
  - Literal and symbolic dims verified at compile time for `@`, `+ - * /` (NumPy right-aligned broadcasting), `transpose`, `mse_loss`, `cross_entropy`, and Transformer ops.
  - All 7 Transformer primitives across Interpreter, `--vm`, and `--native`: `silu`, `rmsnorm`, `embed`, `rope` (split-half), `cache_write`, `kv_attention`, and `causal_attention`.
  - Reverse-mode autograd (`autograd.reset`, `track`, `detach`, `backward`, `grad`) supporting `relu`, `exp`, `log`, `sigmoid`, `silu`, `tanh`, `softmax`, `transpose`, `@`, `+ - * /`, `sum`, `mean`, `mse_loss`, and `cross_entropy`.
  - Runtime boundary tensors (`llm.embed`, `llm.embed_one`, `gguf.load`, `json.parse`, `http.get_json`, `py.eval`/`py.call`, non-literal `zeros`/`ones`/`rand`) require explicit `?N` or literal annotations (`E0304`) and validate dimensions at runtime (`E0402`).
- **Offline Quantized GGUF v2/v3:** `gguf.meta`, `gguf.load` (`F32`, `F16`, `BF16`, `Q8_0`, `Q4_0`) in Interpreter, `--vm`, and `--native`; plus `gguf.tensors`, `gguf.save(path, name, tensor, [quant])`, and `gguf.set_meta` upsert checkpointing in Interpreter.
- **Structured AI Agents & Stdlib:** `llm.ask(prompt, Schema)` with strict JSON schema validation and retries (`MORA_LLM_MAX_RETRIES`, default `2`, max `5`), `llm.embed`/`llm.embed_one`, `spawn`/`join`, `http.serve`/`Request`/`Response`, `http.get`/`post`/`get_json`, `json`, `env`, `fs`, `py.eval`/`py.call`, `--trace` (redacts `MORA_LLM_API_KEY` to `***`), and `--json`.
- **Integrated Tooling (`mora test`, `mora fmt`, `mora lsp`):** Built-in isolated `test "name" { ... }` blocks with `assert`, `assert_eq`, `assert_near` (`E0408`), canonical comment-preserving formatter, and LSP 3.17 server (`editors/README.md`) across 8 editor families with the Graphite & Vermilion palette (`DESIGN.md`).

---

## Quick Start & Installation

### 1-Click / 1-Command Install (Prebuilt Binaries)

- **Linux & macOS (`x86_64` & `ARM64`):**
  ```bash
  curl -fsSL https://raw.githubusercontent.com/MuaraAI/Mora/main/install.sh | sh
  ```
- **Windows (`x86_64` PowerShell, adds to User `PATH`):**
  ```powershell
  irm https://raw.githubusercontent.com/MuaraAI/Mora/main/install.ps1 | iex
  ```
  Or download the 1-click GUI installer (`mora-0.1.0-setup-x86_64.exe`), `.deb` (`amd64` / `arm64`), Arch/CachyOS `pacman` package (`.pkg.tar.zst`), or macOS/Linux `.tar.gz` directly from [GitHub Releases](https://github.com/MuaraAI/Mora/releases) (see [`packaging/README.md`](packaging/README.md)).

### Build from Source

Requires Rust; optional `cc`/`gcc`/`clang` for `--native`/`--shared`, `python3` for `py.*` (note: on Windows, `mora.exe` works natively while `--native` C99 compilation currently requires MinGW-w64 / MSYS2 / WSL):

```bash
cargo build --release
```

Run core workflows:

```bash
# Type & tensor shape checking without executing
./target/release/mora check examples/linear_relu.mr
./target/release/mora check examples/shape_error_demo.mr
./target/release/mora check examples/shape_error_demo.mr --json

# Execute with Interpreter or Mora Bytecode VM (--vm)
./target/release/mora run examples/linear_relu.mr
./target/release/mora run examples/mlp_bench.mr --vm

# Train a 2-layer XOR MLP locally with Autograd & test Python bridge (100% offline)
./target/release/mora run examples/train_xor.mr
./target/release/mora run examples/interop_python.mr

# LLM / Mini-RAG / Parallel Agents (auto-loads examples/.env or shell env vars; copy examples/.env.example)
export MORA_LLM_API_KEY="your-api-key"
export MORA_LLM_BASE_URL="https://api.openai.com/v1" # or any OpenAI-compatible proxy/DeepSeek endpoint
export MORA_LLM_MODEL="gpt-4o-mini"
export MORA_EMBED_MODEL="text-embedding-3-small"
./target/release/mora run examples/mini_rag.mr --trace
./target/release/mora run examples/parallel_agents.mr

# Bundle modules + runtime into a standalone executable (~3.15 MB)
./target/release/mora build examples/linear_relu.mr -o ./linear_relu_app
./linear_relu_app

# Native C99 Auto-SIMD AOT (--native), portable cross-CPU binary, C ABI shared library (--shared)
./target/release/mora ir examples/mlp_bench.mr
./target/release/mora build examples/mlp_bench.mr -o ./mlp_native --native
./target/release/mora build examples/mlp_bench.mr -o ./mlp_portable --native --portable
./target/release/mora build examples/native_kernel.mr -o ./libkernel.so --shared --emit-header ./kernel.h
./target/release/mora build examples/linear_relu.mr -o ./linear_relu.c --emit-c
./mlp_native

# 100% offline GGUF quantized inference & multi-file Tiny Transformer
MORA_GGUF_PATH="./model.gguf" ./target/release/mora run examples/local_gguf_inference.mr
./target/release/mora run examples/tiny_llm/main.mr --vm
./target/release/mora build examples/tiny_llm/main.mr -o ./tiny_llm_native --native
MORA_NUM_THREADS=4 ./tiny_llm_native
./target/release/mora run examples/checkpoint_gguf.mr

# Canonical formatting & unit test runner
./target/release/mora fmt examples/*.mr examples/tiny_llm/*.mr
./target/release/mora fmt --check examples/*.mr examples/tiny_llm/*.mr
./target/release/mora test examples/tests_demo.mr
./target/release/mora test examples/tests_demo.mr --json

# HTTP Agent API Server & LSP 3.17 server
MORA_ADDR="127.0.0.1:8080" ./target/release/mora run examples/agent_api.mr
./target/release/mora lsp
```

---

## Verified Benchmarks

Measured on `x86_64` Linux (`Intel(R) Core(TM) i5-6300U CPU @ 2.40GHz`, 2 cores / 4 threads, AVX2/FMA, GCC `16.2.1`) using a C `posix_spawnp` + `wait4` harness (`CLOCK_MONOTONIC` wall time and clean child-only `ru_maxrss`). The release `mora` binary measures **`3,148,960 B`** (~3.00 MiB) and all **58 unit + 18 integration tests** pass offline (`cargo test --offline`).

### 1. AI Agent & Hybrid Tensor-RAG (5 Languages / 8 Execution Targets)

Workload: batch document embedding (`?N x ?D`) + `vecs @ q` / `argmax` retrieval + 3 concurrent `llm.ask` calls with strict `TriageAnswer` schema validation & automatic retries. Full report: [examples/compare/README.md](examples/compare/README.md) and [docs/benchmarks.md](docs/benchmarks.md).

<p align="center">
  <img src="examples/compare/benchmark.svg" alt="Mora vs Bun vs Go vs Rust vs Node vs Python AI Agent Benchmark" width="100%" />
</p>

| Target | LOC (non-comment / total) | Binary / Package | Shape Bug (`[4,512]@[256,128]`) | Offline `delay=0` (5 runs avg) | Peak RSS Max (`delay=0`) | Offline `delay=40` (3 runs avg) |
| --- | --- | --- | --- | --- | --- | --- |
| **`mora_bundle`** (`mora build`) | **44 / 50** | **3,150,929 B** (~3.00 MiB) | **Compile-time (`E0301`, `2.2 ms`)** | **6.94 ms** | 5,128 KiB | **57.24 ms** |
| **`mora_run`** (`mora run`) | **44 / 50** | Shared `mora` CLI | **Compile-time (`E0301`, `2.2 ms`)** | **7.87 ms** | 5,068 KiB | **50.03 ms** |
| **`rust_release`** (`tokio`+`reqwest`) | 267 / 285 | 5,097,848 B (131 crates) | Runtime (`Vec<Vec<f32>>`) | 179.71 ms | **4,808 KiB** | 219.14 ms |
| **`go_release`** (`net/http`) | 316 / 345 | 6,766,855 B | Runtime panic (exit `2`) | 182.23 ms | 14,416 KiB | 228.10 ms |
| **`bun_compile`** (`bun 1.4.5 --compile`) | 228 / 246 | 109,213,872 B (~104.2 MiB) | Runtime (exit `1`) | 207.98 ms | 31,332 KiB | 254.39 ms |
| **`bun_ts`** (`bun run`) | 228 / 246 | Bun 1.4.5 runtime | Runtime (exit `1`) | 273.36 ms | 39,148 KiB | 231.92 ms |
| **`node_ts`** (`node v26.13.1`) | 228 / 246 | Node v26 runtime | Runtime (exit `1`) | 311.80 ms | 104,184 KiB | 378.19 ms |
| **`python`** (`3.14`+`httpx`+`numpy`) | 160 / 183 | Python venv + 3 PyPI | Runtime (exit `1`) | 791.68 ms | 60,576 KiB | 858.43 ms |

### 2. Local Tensor Compute (`--native` vs Mojo 1.2, Julia 1.13, C99, NumPy, PyTorch CPU, `--vm`)

Workload: deterministic 80-step 2-layer MLP (`64x512 -> 512x512 SiLU -> 512x256 ReLU`, `~4.03 GFLOPs` total `f32`) with strict numerical checksum parity (`~22.657`, tolerance `< 1e-2`). Full report: [examples/compare/compute/README.md](examples/compare/compute/README.md) and [docs/benchmarks.md](docs/benchmarks.md).

<p align="center">
  <img src="examples/compare/compute/compute_benchmark.svg" alt="Mora Native vs Mojo, Julia, C99, NumPy and PyTorch Compute Benchmark" width="100%" />
</p>

| Target | LOC | Binary / Runtime | Shape Bug (`[64,512]@[256,256]`) | Avg Time (`5` runs) | Peak RSS Max | Checksum |
| --- | --- | --- | --- | --- | --- | --- |
| **`mora_native`** (`--native`) | **26 / 28** | **50,408 B** (~49.2 KiB ELF) | **Compile-time (`E0301`, `2.56 ms`)** | **356.56 ms** | 8,668 KiB | `22.656700` |
| **`mojo_native`** (`mojo 1.2.0` 1T SIMD) | 99 / 119 | 63,152 B + 3 Modular `.so` | Manual pointer index | 416.81 ms | 18,772 KiB | `22.656755` |
| **`mora_native_1t`** (`MORA_NUM_THREADS=1`) | **26 / 28** | **50,408 B** (~49.2 KiB ELF) | **Compile-time (`E0301`)** | 422.65 ms | 8,564 KiB | `22.656700` |
| **`numpy`** (`2.5.4` OpenBLAS) | 26 / 37 | Python + OpenBLAS | Runtime error | 785.05 ms | 40,084 KiB | `22.657161` |
| **`c99_o3`** (`gcc 16.2.1 -O3 -march=native`) | 99 / 112 | **16,288 B** ELF | Manual loop index | 1,089.77 ms | **4,160 KiB** | `22.657182` |
| **`julia`** (`1.13.4` cold JIT, 3 runs) | 31 / 39 | Julia JIT + depot | Runtime error | 3,218.25 ms | 321,308 KiB | `22.657144` |
| **`pytorch_cpu`** (`2.15.0+cpu`) | 27 / 38 | Python + Torch CPU | Runtime error | 3,731.35 ms | 254,612 KiB | `22.657185` |
| **`mora_vm`** (`mora run --vm`, 1 run) | **26 / 28** | Shared `mora` CLI | **Compile-time (`E0301`)** | 11,571.36 ms | 8,596 KiB | `22.656294` |

*(Blind AI coding agent evaluation using only `SKILL.md` and [`evals/tasks.md`](evals/tasks.md): **5/5 tasks** passed `mora check` and produced verified outputs in `mora run`.)*

---

## Example Programs

- [`examples/linear_relu.mr`](examples/linear_relu.mr) — Neural network layer with compile-time shape checking (`f32[Batch, 512] @ f32[512, 256]`).
- [`examples/shape_error_demo.mr`](examples/shape_error_demo.mr) — Intentional shape mismatch (`[4, 512] @ [256, 128]`) caught by `mora check` with `E0301` and actionable `help:`.
- [`examples/mlp_bench.mr`](examples/mlp_bench.mr) — 50-step 2-layer MLP loop exercising Mora IR, O(1) arena loop resets, `--vm`, and `--native` Auto-SIMD.
- [`examples/train_xor.mr`](examples/train_xor.mr) — 2-layer MLP trained on XOR from scratch via `autograd.reset/track/backward/grad/detach`, `tanh`, `sigmoid`, and `mse_loss`.
- [`examples/interop_python.mr`](examples/interop_python.mr) — Bidirectional Mora/Python bridge (`py.call` / `py.eval`) with schema and `?R` tensor validation.
- [`examples/native_kernel.mr`](examples/native_kernel.mr) — Native compute kernel exported to `.so` + `.h` (`--shared --emit-header`) for C or Python `ctypes`.
- [`examples/local_gguf_inference.mr`](examples/local_gguf_inference.mr) — 100% offline inference loading quantized GGUF tensors (`F32`/`F16`/`BF16`/`Q8_0`/`Q4_0`).
- [`examples/checkpoint_gguf.mr`](examples/checkpoint_gguf.mr) — GGUF checkpoint upsert (`f32`/`q8_0`/`q4_0`), `gguf.set_meta`, `fs.*` logging, and reload check.
- [`examples/tiny_llm/layers.mr`](examples/tiny_llm/layers.mr) & [`examples/tiny_llm/main.mr`](examples/tiny_llm/main.mr) — Multi-file Tiny Transformer (`import "./layers.mr"`) with `causal_attention` prefill, KV-cached autoregressive decode (`embed`, `rmsnorm`, `silu`, `rope`, `cache_write`, `kv_attention`), and optional GGUF weights across Interpreter/`--vm`/`--native`.
- [`examples/tests_demo.mr`](examples/tests_demo.mr) — Built-in `.mr` unit tests with `test "..." { ... }` and `assert`/`assert_eq`/`assert_near`.
- [`examples/mini_rag.mr`](examples/mini_rag.mr) — Mini-RAG retrieval with `llm.embed`, compile-time checked `top_doc`, and typed `llm.ask(..., Answer)`.
- [`examples/parallel_agents.mr`](examples/parallel_agents.mr) — 50 concurrent `llm.ask` calls orchestrated with `spawn` and `join`.
- [`examples/agent_api.mr`](examples/agent_api.mr) — Concurrent HTTP Agent API server (`/health`, `/ask`, `/batch`) built on `http.serve`, `Request`/`Response`, `spawn`/`join`, and `llm.ask`.
- [`examples/compare/`](examples/compare/README.md) & [`examples/compare/compute/`](examples/compare/compute/README.md) — Reproducible 8-target AI Agent and 8-target Tensor Compute benchmarks.

---

## Where Mora Shines & Roadmap

**Best fit in v0.1:**
- Fast-starting CLI AI agents, structured schema extractors, and lightweight HTTP agent proxies (`3.15 MB` standalone binary, `~6.9 ms` cold execution, `~5 MiB` RSS).
- Edge/offline CPU tensor & quantized GGUF inference binaries (`49 KiB` native ELF, `0` Python/venv dependencies, AVX2/FMA or ARM NEON + multi-core `pthread`).
- Shape-verified compute & Transformer kernels exported to C/Python (`--shared --emit-header`).
- AI-coding-agent-authored modules where `mora check --json`, LSP diagnostics, and `SKILL.md` catch shape bugs before execution.

**Planned upgrades (see [docs/roadmap.md](docs/roadmap.md)):** First-class MCP server primitives (`mcp.*` stdio/HTTP), Top-K/cosine vector retrieval, embedded SQLite + text/dir/time stdlib (targeting an **AI Second Brain + MCP Server** benchmark track), GPU compute backends (CUDA / Vulkan / Metal) via Mora IR, built-in SSE streaming (`llm.stream`) + HTTP keep-alive connection pooling, ultra-slim `< 1 MB` `mora-rt` bundle separation, and a package manifest.

---

## AI Agent Resources & Governance

### Brand Marks

| Primary Mark | `.mr` File Icon | Adaptive Wordmark (Dark / Light) |
| --- | --- | --- |
| <img src="assets/brand/mora-mark.svg" alt="Mora Mark" height="36" /> | <img src="assets/brand/mora-file-icon.svg" alt="Mora File Icon" height="36" /> | <picture><source media="(prefers-color-scheme: dark)" srcset="assets/brand/mora-wordmark-dark.svg" /><source media="(prefers-color-scheme: light)" srcset="assets/brand/mora-wordmark-light.svg" /><img src="assets/brand/mora-wordmark-light.svg" alt="Mora Wordmark" height="32" /></picture> |
| [`mora-mark.svg`](assets/brand/mora-mark.svg) | [`mora-file-icon.svg`](assets/brand/mora-file-icon.svg) | [All 7 official SVGs (`DESIGN.md`)](DESIGN.md#3-logo-blueprint-flowing-geometric-ribbon-m) |

- [`SKILL.md`](SKILL.md) — Single-file English language specification tailored for AI coding agents (`234` lines).
- [`skills/mora/SKILL.md`](skills/mora/SKILL.md) — Modular **5 Agent Skills** pack (`mora`, `mora-lang`, `mora-agents`, `mora-native`, `mora-compiler`); install via `npx skills add MuaraAI/Mora`.
- [`llms.txt`](llms.txt) — Machine-readable documentation & diagnostic code index.
- [`DESIGN.md`](DESIGN.md) / [`DESIGN_ID.md`](DESIGN_ID.md) — Graphite & Vermilion visual design system and brand SVG specifications.
- [`LICENSE`](LICENSE) — Apache License 2.0.
- [`NOTICE`](NOTICE) & [`TRADEMARK.md`](TRADEMARK.md) — MuaraAI copyright notice & trademark policy.
- [`CONTRIBUTING.md`](CONTRIBUTING.md) — MuaraAI Core Team engineering & contribution policy.
- [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md) — Contributor Covenant v2.1 community standards.
- [`SECURITY.md`](SECURITY.md) — Vulnerability disclosure via GitHub Security Advisories.
- [`CHANGELOG.md`](CHANGELOG.md) — Release history (`v0.1.0` & `[Unreleased]` roadmap).
- **Contact:** [admin@muaraai.com](mailto:admin@muaraai.com)
