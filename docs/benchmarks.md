# Benchmarks & Methodology

> Language: **English** | [Bahasa Indonesia](benchmarks_ID.md)

All performance, binary size, and memory figures in this repository come from reproducible harnesses executing child processes via a C wrapper around `posix_spawnp` + `wait4`, measuring `CLOCK_MONOTONIC` wall time and clean child-only `ru_maxrss` peak memory.

- **Test host:** Linux `x86_64` (`Intel(R) Core(TM) i5-6300U CPU @ 2.40GHz`, 2 cores / 4 threads, AVX2/FMA), GCC `16.2.1`.
- **Compiler & split runtime binary sizes:** `Cargo.toml` release profile (`opt-level = "z"`, `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, `strip = "symbols"`) shrank the `v0.1.0` baseline `target/release/mora` to `3,148,960 B` (`~3.00 MiB`). Today at Phase 3 completion (with split runtime, package manager, and full LSP 3.17 intelligence), the full toolchain binary `mora` measures **`4,751,424 B`** (`~4.53 MiB`), the standalone `mora-rt` full runtime stub (TLS + SQLite, zero `clap`/LSP/codegen/VM) measures **`3,917,312 B`** (`~3.74 MiB`), and the ultra-slim `--no-default-features` `mora-rt` stub (`mora-rt-slim`, plain `http://` + full tensor/GGUF/autograd) shrinks by **`73.5%`** down to **`1,258,424 B`** (`~1.20 MiB`; **`1,258,853 B`** for the standalone `linear_relu.mr` app bundle).

---

## Suite 1: Hybrid Tensor-RAG & Concurrent AI Agent (5 Languages / 8 Targets)

> [!IMPORTANT]
> **Methodology Fairness Disclosure:** Offline `delay=0` uses plain `http://127.0.0.1` without TLS. Mora bypasses `clap` and defers `reqwest::Client` TLS initialization lazily in `#[cold]` code, using a raw `TcpStream` fast path on `http://`, whereas the Rust and Go comparison binaries initialize their full TLS/HTTP client pools eagerly at startup. See the **Live Upstream LLM Test** table below for real-world network timings.

Identical end-to-end workload across **Mora (`.mr`)**, **Go `1.27.4`**, **Rust (`tokio` + `reqwest`)**, **Bun `1.4.5` (`--compile` & `run`)**, **Node `v26.13.1` (native TS)**, and **Python `3.14.10` (`numpy` + `pydantic` + `httpx`)**:
1. Batch-embed 4 documents (`?N x ?D`).
2. Compute document-query similarity `vecs @ q` + `argmax`.
3. Issue 3 concurrent `llm.ask` chat completion calls with strict `TriageAnswer { category: str, urgent: bool, reply: str }` schema validation and automatic retries.

<p align="center">
  <img src="../examples/compare/benchmark.svg" alt="Mora vs Bun vs Go vs Rust vs Node vs Python AI Agent Benchmark" width="100%" />
</p>

### Static Metrics & Shape Safety

| Metric | Mora (`.mr`) | Go (`1.27`) | Rust (`tokio`+`reqwest`) | Bun (`1.4.5 --compile`) | Node (`v26` TS) | Python (`3.14`) |
| --- | --- | --- | --- | --- | --- | --- |
| **LOC (non-comment / total)** | **44 / 50** | 316 / 345 | 267 / 285 | 228 / 246 | 228 / 246 | 160 / 183 |
| **Direct dependencies** | **0** | **0** (stdlib) | 4 direct (131 crates) | **0** | **0** | 3 PyPI |
| **Check / Incremental build** | check **2.2 ms** / bundle **6.7 ms** | `go build` **114–423 ms** | **168–2,326 ms** (`78.6s` cold) | `bun --compile` **498–3,571 ms** | strip check **117–179 ms** | `py_compile` **74–88 ms** |
| **Standalone binary size** | **3,150,929 B** (~3.00 MiB) | 6,766,855 B (~6.45 MiB) | 5,097,848 B (~4.86 MiB) | 109,213,872 B (~104.2 MiB) | Node runtime | Python + venv |
| **Catches `[4,512] @ [256,128]` statically?** | **Yes (`mora check` -> `E0301`)** | No (panic exit `2`) | No (`Vec<Vec<f32>>`) | No (runtime exit `1`) | No (runtime exit `1`) | No (runtime exit `1`) |

### Offline Mock Server Results

- **`--delay-ms 0` (`5` runs):** isolates cold process startup, HTTP/JSON initialization, tensor matmul, and strict schema validation.
- **`--delay-ms 40` (`3` runs):** isolates concurrency across 3 parallel LLM requests (`spawn`/`join` vs goroutines vs `tokio::spawn_local` vs `Promise.all` vs `asyncio.gather`).

| Target | Avg / Min / Max (`delay=0`, 5 runs) | Peak RSS Max / Avg (`delay=0`) | Avg (`delay=40`, 3 runs) | Peak RSS Max / Avg (`delay=40`) |
| --- | --- | --- | --- | --- |
| **`mora_bundle`** (`mora build`) | **6.94 ms** (6.50 / 7.23) | 5,128 / 4,914 KiB | **57.24 ms** (53.19 / 61.20) | 5,040 / 4,884 KiB |
| **`mora_run`** (`mora run`) | **7.87 ms** (7.45 / 8.96) | 5,068 / 4,979 KiB | **50.03 ms** (47.38 / 54.69) | 4,948 / 4,927 KiB |
| **`rust_release`** (`compare_agent`) | 179.71 ms (178.21 / 181.62) | **4,808 / 4,699 KiB** | 219.14 ms (217.60 / 220.15) | **4,940 / 4,705 KiB** |
| **`go_release`** (`net/http`) | 182.23 ms (174.99 / 188.53) | 14,416 / 12,704 KiB | 228.10 ms | 12,336 / 12,157 KiB |
| **`bun_compile`** (`bun --compile`) | 207.98 ms (191.58 / 220.41) | 31,332 / 31,221 KiB | 254.39 ms | 31,452 / 31,273 KiB |
| **`bun_ts`** (`bun run`) | 273.36 ms (186.69 / 407.24) | 39,148 / 39,049 KiB | 231.92 ms | 39,136 / 38,973 KiB |
| **`node_ts`** (`node v26`) | 311.80 ms (296.26 / 325.64) | 104,184 / 102,482 KiB | 378.19 ms | 103,744 / 101,907 KiB |
| **`python`** (`agent.py`) | 791.68 ms (766.54 / 813.20) | 60,576 / 60,436 KiB | 858.43 ms | 60,612 / 60,545 KiB |

### Live Upstream LLM Test (`deepseek-v4.1-flash` + `text-embedding-3-large`)

Executed once per target against `http://localhost:20128/v1` (`cmc/deepseek/deepseek-v4.1-flash`, `openrouter/openai/text-embedding-3-large`, 3072-dim embeddings). Total wall time is dominated by upstream model latency, while Peak RSS reflects real memory footprint on 3072-dim payloads:

| Target Live | Wall Time (1 run) | Peak RSS | Verified Output (`[0..2]`) |
| --- | --- | --- | --- |
| **`mora_run`** | 11,159.22 ms | **6,200 KiB** (~6.1 MiB) | 3/3 valid JSON (`TriageAnswer`) |
| **`rust_release`** | 15,630.81 ms | **6,164 KiB** (~6.0 MiB) | 3/3 valid JSON (`serde`) |
| **`go_release`** | 7,907.16 ms | 17,488 KiB (~17.1 MiB) | 3/3 valid JSON (`encoding/json`) |
| **`bun_ts`** | 56,134.10 ms | 43,056 KiB (~42.0 MiB) | 3/3 valid JSON |
| **`node_ts`** | 6,976.67 ms | 113,804 KiB (~111.1 MiB) | 3/3 valid JSON |
| **`python`** | 6,858.95 ms | 64,452 KiB (~62.9 MiB) | 3/3 valid JSON (`Pydantic`) |

*(Note: Why is Mora ~26x faster than `rust_release` and `go_release` in offline `delay=0`? Mora defers TLS client initialization lazily in `#[cold]` code and uses a `TCP_NODELAY` + zero-copy `read_buf` HTTP/1.1 fast path for plain `http://` alongside zero-`clap` CLI dispatch; Rust and Go benchmark clients initialize TLS/HTTP transport pools unconditionally. On HTTPS endpoints, `mora` falls back to `reqwest`.)*

---

## Suite 2: Native Tensor Compute (8 Targets)

Full source and harness: [`examples/compare/compute/README.md`](../examples/compare/compute/README.md) ([`bench_compute.py`](../examples/compare/compute/bench_compute.py)).

> [!IMPORTANT]
> **Thread-Count & Optimization Disclosure:** `mora_native` (`175.06 ms`, 6x16 AVX2/FMA microkernel) uses multi-core `pthread` + cache-blocked AVX2/FMA microkernels, whereas `c99_o3` (`1,089.77 ms` naive 3-loop C without OpenMP/tiling/BLAS) and `mojo_native` (`416.81 ms` standalone `mojo==1.2.0`) execute single-threaded. Compare `mojo_native` directly against **`mora_native_1t`** (`155.32 ms`, `MORA_NUM_THREADS=1`, **2.68x faster than Mojo 1.2**) for single-thread parity.

Deterministic 80-step 2-layer `f32` MLP (`~4.03 GFLOPs` total: `x[64,512] -> 512x512 SiLU -> 512x256 ReLU`, checksum `~22.657`, parity tolerance `< 1e-2`):

<p align="center">
  <img src="../examples/compare/compute/compute_benchmark.svg" alt="Mora Native vs Mojo, Julia, C99, NumPy and PyTorch Compute Benchmark" width="100%" />
</p>

### Static Comparison

| Metric | Mora `--native` | Mojo (`1.2.0`) | C99 (`-O3 -march=native`) | Julia (`1.13.4`) | NumPy (`2.5.4`) | PyTorch (`2.15.0+cpu`) |
| --- | --- | --- | --- | --- | --- | --- |
| **LOC (non-comment / total)** | **26 / 28** | 99 / 119 | 99 / 112 | 31 / 39 | 26 / 37 | 27 / 38 |
| **Standalone binary** | **50,408 B** (~49.2 KiB ELF) | 63,152 B + **3 Modular `.so`** | **16,288 B** (~15.9 KiB ELF) | JIT + depot | Python + OpenBLAS | Python + Torch CPU |
| **Check / Build time** | check **2.56 ms** / `--native` **2.76s** | `mojo build` **9.72s** | `gcc` **210.76 ms** | Cold JIT per run | N/A | N/A |
| **Static `[64,512]@[256,256]` check** | **Yes (`E0301`)** | Manual pointer indexing | Manual C indexing | Runtime error | Runtime error | Runtime error |

*(Mojo 1.2 note: In standalone `mojo==1.2.0`, `parallelize` moved into `max.algorithm`, so [`mlp_compute.mojo`](../examples/compare/compute/mojo/mlp_compute.mojo) executes single-threaded 8-wide AVX2 SIMD, making `mora_native_1t` its direct single-thread apples-to-apples counterpart. Furthermore, `mojo build` dynamically links `libKGENCompilerRTShared.so`, `libMSupportGlobals.so`, and `libAsyncRTRuntimeGlobals.so`, whereas `mora build --native` links only system `libc`/`libm`/`libpthread`.)*

### End-to-End Execution, Peak RSS & Numerical Parity (`5` runs unless noted)

| Target | Avg / Min / Max | Peak RSS Max / Avg | Checksum |
| --- | --- | --- | --- |
| **`mora_native_1t`** (`MORA_NUM_THREADS=1`, 6x16 AVX2/FMA) | **155.32 ms** | 8,564 KiB | `22.656700` |
| **`mora_native`** (`pthread` + 6x16 AVX2/FMA + arena) | **175.06 ms** | 8,668 KiB | `22.656700` |
| **`mojo_native`** (`mojo 1.2.0` SIMD 1T) | 416.81 ms (271.83 / 707.32) | 18,772 / 17,850 KiB | `22.656755` |
| **`mora_vm`** (`mora run --vm`) | 433.72 ms | 8,596 KiB | `22.656294` |
| **`numpy`** (`OpenBLAS float32`) | 785.05 ms (521.65 / 1,303.77) | 40,084 / 39,946 KiB | `22.657161` |
| **`c99_o3`** (`gcc -O3 -march=native`) | 1,089.77 ms (838.94 / 1,541.53) | **4,160 / 4,136 KiB** | `22.657182` |
| **`julia`** (`1.13.4` cold startup + JIT, 3 runs) | 3,218.25 ms (3,110.03 / 3,358.78) | 321,308 / 320,229 KiB | `22.657144` |
| **`pytorch_cpu`** (`torch 2.15.0+cpu`) | 3,731.35 ms (3,457.35 / 4,132.20) | 254,612 / 254,493 KiB | `22.657185` |

### Vulkan Compute GPU Parity & Scaling (`--native --gpu=vulkan`)

Measured on the host integrated GPU **`Intel(R) HD Graphics 520 (SKL GT2)`** (24 EUs, unified host-coherent DDR4, Mesa Vulkan `1.4.363`) using warm standalone C99 binaries (`--native` vs `--native --gpu=vulkan`, `MORA_GPU_TRACE=1` confirming zero CPU fallbacks):

| Workload | CPU `--native` Min / Med | Vulkan GPU `--gpu=vulkan` Min / Med | Checksum Parity (`MORA_GPU=0` Matches) |
| --- | --- | --- | --- |
| `mlp_compute.mr` (80 steps, `64x512->256`, 160 fused dispatches) | **221.4 ms** / 228.8 ms (`50,600 B` ELF) | 515.0 ms / 542.0 ms (`64,744 B` ELF) | `22.6567` == `22.6567` (`MORA_GPU=0`: `209.2 ms` min) |
| Dense Fused GEMM `[512,512]@[512,512] + bias + silu` x 20 | **238.1 ms** / 239.1 ms | 335.6 ms / 337.9 ms (`20` GPU dispatches) | `0.6862597` == `0.6862597` |
| Dense Fused GEMM `[1024,1024]@[1024,1024] + bias + silu` x 5 | **570.3 ms** / 596.7 ms | 659.9 ms / 720.3 ms (`5` GPU dispatches) | `0.07739893` == `0.07739893` (`1.15x` gap) |

On a 24-EU Gen9 integrated GPU sharing host DDR4 memory, 4-core AVX2/FMA keeps small batches hot in CPU cache, while larger matrix dimensions amortize one-time Mesa SPIR-V pipeline compilation and close the wall-clock gap to `1.15x` at `1024x1024`.

---

## Suite 3: AI Second Brain + MCP Server (5 Languages / 8 Targets)

Full source and harness: [`examples/compare/mcp/README.md`](../examples/compare/mcp/README.md) ([`bench_mcp.py`](../examples/compare/mcp/bench_mcp.py)).

Identical stdio MCP JSON-RPC 2.0 Second Brain workload backed by real SQLite WAL persistence, 8-dim raw `f32` vector BLOB storage, cosine similarity, and Top-K retrieval (`save_note` and `search_notes`):
1. **Scenario A (IDE Cold-Start, `5` runs):** `initialize` -> `notifications/initialized` -> `tools/list` (`2/2` tools verified).
2. **Scenario B (Full 33-msg Session, `5` runs):** `initialize` -> `notifications/initialized` -> `tools/list` -> `20x save_note` -> `10x search_notes` (`20/20` DB saves and `10/10` exact Top-K matches verified per run).

<p align="center">
  <img src="../examples/compare/mcp/mcp_benchmark.svg" alt="Mora vs Rust vs Go vs Bun vs Node vs Python AI Second Brain MCP Benchmark" width="100%" />
</p>

| Target | LOC (code / total) | External Deps / Binary | Cold Start (`5` runs avg) | Cold RSS Max | Full Session (`5` runs avg) | Session RSS Max |
| --- | --- | --- | --- | --- | --- | --- |
| **`mora_bundle`** (`mora build`) | **92 / 103** | **0** / `4,447,447 B` | **6.03 ms** (4.63 / 7.42) | 6,508 KiB | **24.93 ms** (20.79 / 34.41) | 7,536 KiB |
| **`mora_run`** (`mora run`) | **92 / 103** | **0** / Shared `mora` CLI | **6.89 ms** (5.46 / 8.27) | 6,556 KiB | **32.94 ms** (24.54 / 53.61) | 7,400 KiB |
| **`rust_release`** (`rusqlite`) | 343 / 366 | 3 crates / **`1,448,888 B`** | **3.50 ms** (2.77 / 4.63) | **3,548 KiB** | **6.62 ms** (5.72 / 8.15) | **3,476 KiB** |
| **`go_release`** (CGo `libsqlite3`) | 327 / 363 | Links `.so` / `2,668,856 B` | 8.80 ms (6.50 / 13.20) | 10,728 KiB | 14.20 ms (11.89 / 18.91) | 10,984 KiB |
| **`bun_compile`** (`bun:sqlite`) | 211 / 224 | **0** / `109,213,872 B` | 50.89 ms (46.84 / 54.95) | 35,144 KiB | 54.51 ms (49.98 / 60.28) | 40,776 KiB |
| **`bun_ts`** (`bun run`) | 211 / 224 | Bun 1.4.5 runtime | 94.53 ms (61.02 / 179.59) | 38,096 KiB | 69.08 ms (55.94 / 92.96) | 43,428 KiB |
| **`python`** (stdlib `sqlite3`) | 166 / 190 | Python 3.14 runtime | 113.40 ms (97.16 / 127.40) | 14,552 KiB | 132.17 ms (91.91 / 253.17) | 14,860 KiB |
| **`node_ts`** (`node:sqlite`) | 211 / 224 | Node v26 runtime | 312.81 ms (196.78 / 514.98) | 80,616 KiB | 327.96 ms (210.25 / 561.20) | 82,672 KiB |

---

## Reproducing Locally

```bash
# Suite 1: AI Agent benchmark (offline & live)
python3 examples/compare/bench.py --offline --runs 5 --delay-ms 0
python3 examples/compare/bench.py --offline --runs 3 --delay-ms 40
python3 examples/compare/bench.py --live

# Suite 2: Native Compute benchmark
python3 examples/compare/compute/bench_compute.py --runs 5

# Suite 3: AI Second Brain + MCP Server benchmark
python3 examples/compare/mcp/bench_mcp.py --runs 5

# Suite 4: High-Concurrency HTTP + SQLite CRUD benchmark
python3 examples/compare/http_crud/bench_http_crud.py
```

---

## Suite 4: High-Concurrency HTTP + SQLite CRUD Server (4 Targets)

Full source, harness, and JSON results: [`examples/compare/http_crud/bench_http_crud.py`](../examples/compare/http_crud/bench_http_crud.py) ([`results.json`](../examples/compare/http_crud/results.json)).

16 concurrent keep-alive worker threads x 200 HTTP/1.1 requests (`3,200` total requests across `GET /health`, `POST /items`, `GET /items`, `GET /items/count`) backed by SQLite WAL persistence (`0` errors across all targets):

| Target | Binary | Cold Start | Idle RSS | Peak RSS | Req/sec | p50 (ms) | p99 (ms) | Errors |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **`mora_native_lto`** (`mora build --native --lto`) | **1.18 MiB** (`1,240,368 B`) | 31.41 ms | **3,812 KiB** | 8,676 KiB | 3,719.7 | 3.401 | 14.503 | 0 |
| `go_release` (`net/http` + CGo `libsqlite3`) | 6.36 MiB (`6,673,624 B`) | 38.12 ms | 10,636 KiB | 16,780 KiB | 3,569.9 | 3.503 | 15.786 | 0 |
| `rust_release` (`TcpListener` + `rusqlite` LTO) | 1.36 MiB (`1,422,240 B`) | **10.24 ms** | 3,956 KiB | **4,576 KiB** | 4,161.6 | 3.210 | **11.289** | 0 |
| `bun_compile` (`Bun.serve` + `bun:sqlite`) | 104.15 MiB (`109,209,776 B`) | 15.22 ms | 47,364 KiB | 59,676 KiB | **4,282.7** | **3.087** | 11.634 | 0 |
