# Benchmarks & Methodology

> Language: **English** | [Bahasa Indonesia](benchmarks_ID.md)

All performance, binary size, and memory figures in this repository come from reproducible harnesses executing child processes via a C wrapper around `posix_spawnp` + `wait4`, measuring `CLOCK_MONOTONIC` wall time and clean child-only `ru_maxrss` peak memory.

- **Test host:** Linux `x86_64` (`Intel(R) Core(TM) i5-6300U CPU @ 2.40GHz`, 2 cores / 4 threads, AVX2/FMA), GCC `16.2.1`.
- **Compiler binary size optimization:** `Cargo.toml` release profile (`opt-level = "z"`, `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, `strip = "symbols"`) reduced `target/release/mora` from `7.53 MB` to **`3,148,960 B`** (~`3.00 MiB`).

---

## Suite 1: Hybrid Tensor-RAG & Concurrent AI Agent (5 Languages / 8 Targets)

Full source and harness: [`examples/compare/README.md`](../examples/compare/README.md) ([`bench.py`](../examples/compare/bench.py)).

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
| **`mora_native`** (`pthread` + AVX2/FMA + arena) | **356.56 ms** (306.98 / 408.57) | 8,668 / 8,566 KiB | `22.656700` |
| **`mojo_native`** (`mojo 1.2.0` SIMD 1T) | 416.81 ms (271.83 / 707.32) | 18,772 / 17,850 KiB | `22.656755` |
| **`mora_native_1t`** (`MORA_NUM_THREADS=1`) | 422.65 ms (347.30 / 481.04) | 8,564 / 8,526 KiB | `22.656700` |
| **`numpy`** (`OpenBLAS float32`) | 785.05 ms (521.65 / 1,303.77) | 40,084 / 39,946 KiB | `22.657161` |
| **`c99_o3`** (`gcc -O3 -march=native`) | 1,089.77 ms (838.94 / 1,541.53) | **4,160 / 4,136 KiB** | `22.657182` |
| **`julia`** (`1.13.4` cold startup + JIT, 3 runs) | 3,218.25 ms (3,110.03 / 3,358.78) | 321,308 / 320,229 KiB | `22.657144` |
| **`pytorch_cpu`** (`torch 2.15.0+cpu`) | 3,731.35 ms (3,457.35 / 4,132.20) | 254,612 / 254,493 KiB | `22.657185` |
| **`mora_vm`** (`mora run --vm`, 1 run) | 11,571.36 ms | 8,596 KiB | `22.656294` |

---

## Reproducing Locally

```bash
# Suite 1: AI Agent benchmark (offline & live)
python3 examples/compare/bench.py --offline --runs 5 --delay-ms 0
python3 examples/compare/bench.py --offline --runs 3 --delay-ms 40
python3 examples/compare/bench.py --live

# Suite 2: Native Compute benchmark
python3 examples/compare/compute/bench_compute.py --runs 5
```
