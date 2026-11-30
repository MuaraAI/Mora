# Mora vs Bun vs Go vs Rust vs Node vs Python: Hybrid Tensor-RAG & Concurrent Structured AI Agent

> Language: **English** | [Bahasa Indonesia](README_ID.md)

Head-to-head comparison across **5 languages / 8 execution targets** on an identical AI engineering workload: **batch document embedding (`?N x ?D`) -> retrieval via `vecs @ q` + `argmax` -> 3 concurrent LLM calls with strict JSON schema validation `TriageAnswer { category: str, urgent: bool, reply: str }` & automatic retries**.

Every target executes the exact same HTTP call sequence (`1` 4-document embedding batch + `3` query embeddings + `3` concurrent chat completions).

<p align="center">
  <img src="benchmark.svg" alt="Mora vs Bun vs Go vs Rust vs Node vs Python Benchmark" width="100%" />
</p>

> **Native Tensor Compute Suite (`--native`):** See the second benchmark in [compute/README.md](compute/README.md) ([SVG chart](compute/compute_benchmark.svg)) pitting **`mora build --native` (C99 + O(1) Arena + AVX2/FMA + `pthread`)** against **Mojo 1.2**, **Julia 1.13**, **C99 (`-O3 -march=native`)**, **NumPy (OpenBLAS)**, **PyTorch CPU**, and **Mora Bytecode VM (`--vm`)**. See also the full methodology in [docs/benchmarks.md](../../docs/benchmarks.md).

## Package Structure

- **Mora (`.mr`):** [mora/agent.mr](mora/agent.mr) & shape-bug demo [mora/shape_bug.mr](mora/shape_bug.mr)
- **Go (`1.27.4` stdlib `net/http` + `encoding/json`):** [go/main.go](go/main.go), [go/go.mod](go/go.mod), [go/shape_bug.go](go/shape_bug.go)
- **Rust (`tokio` + `reqwest` + `serde` + `serde_json`):** [rust/Cargo.toml](rust/Cargo.toml) & [rust/src/main.rs](rust/src/main.rs)
- **TypeScript (`Bun 1.4.5` `run` & `--compile`, plus `Node v26.13.1` native strip-types):** [ts/agent.ts](ts/agent.ts) & [ts/shape_bug.ts](ts/shape_bug.ts)
- **Python (`3.14.10` `numpy` + `pydantic` + `httpx`):** [python/agent.py](python/agent.py), [python/shape_bug.py](python/shape_bug.py), [python/requirements.txt](python/requirements.txt)
- **Measurement Harness (`posix_spawnp` + `wait4`):** [bench.py](bench.py)

## Measured Results (Local Linux `x86_64` Test Host)

Measured via [`bench.py`](bench.py) using a C `posix_spawnp` + `wait4` wrapper (`CLOCK_MONOTONIC` wall time and clean child-only `ru_maxrss` with zero parent Python memory contamination).

### 1. Code Size, Dependencies, Build & Tensor Shape Safety

| Metric | Mora (`.mr`) | Go (`1.27`) | Rust (`tokio`+`reqwest`) | Bun (`1.4.5` `--compile`) | Node (`v26` TS) | Python (`3.14`) |
| --- | --- | --- | --- | --- | --- | --- |
| **LOC (non-comment / total)** | **44 / 50** | 316 / 345 | 267 / 285 | 228 / 246 | 228 / 246 | 160 / 183 |
| **Direct dependencies** | **0** | **0** (stdlib) | 4 direct (131 crates) | **0** | **0** | 3 PyPI |
| **Check / Incremental build** | check **2.2 ms** / bundle **6.7 ms** | `go build` **114–423 ms** | **168–2,326 ms** (`78.6s` cold) | `bun --compile` **498–3,571 ms** | strip check **117–179 ms** | `py_compile` **74–88 ms** |
| **Standalone binary size** | **3,150,929 B (~3.00 MiB)** | 6,766,855 B (~6.45 MiB) | 5,097,848 B (~4.86 MiB) | 109,213,872 B (~104.2 MiB) | Node runtime | Runtime + venv |
| **Catches `[4, 512] @ [256, 128]` before running?** | **Yes (`mora check` -> `E0301`)** | **No** (panic exit `2`) | **No** (`Vec<Vec<f32>>`) | **No** (runtime exit `1`) | **No** (runtime exit `1`) | **No** (runtime exit `1`) |

### 2. Offline Benchmark (Local Mock Server, Zero External Network Latency)

- **Scenario A (`--delay-ms 0`, 5 runs):** isolates process startup, runtime + HTTP client init, tensor matmul, and strict JSON validation.
- **Scenario B (`--delay-ms 40`, 3 runs):** tests concurrent execution across 3 `/chat/completions` calls (`spawn`/`join` vs goroutines vs `tokio::spawn_local` vs `Promise.all` vs `asyncio.gather`).

| Target | Avg / Min / Max (`delay=0`, 5 runs) | Peak RSS Max / Avg (`delay=0`) | Avg (`delay=40`, 3 runs) | Peak RSS Max / Avg (`delay=40`) |
| --- | --- | --- | --- | --- |
| **`mora_bundle`** (`mora build`) | **6.94 ms** (6.50 / 7.23) | 5,128 / 4,914 KiB (~4.8 MiB) | **57.24 ms** (53.19 / 61.20) | 5,040 / 4,884 KiB (~4.8 MiB) |
| **`mora_run`** (`mora run`) | **7.87 ms** (7.45 / 8.96) | 5,068 / 4,979 KiB (~4.9 MiB) | **50.03 ms** (47.38 / 54.69) | 4,948 / 4,927 KiB (~4.8 MiB) |
| **`rust_release`** (`compare_agent`) | 179.71 ms (178.21 / 181.62) | **4,808 / 4,699 KiB (~4.6 MiB)** | 219.14 ms (217.60 / 220.15) | **4,940 / 4,705 KiB (~4.6 MiB)** |
| **`go_release`** (`go build -ldflags="-s -w"`) | 182.23 ms (174.99 / 188.53) | 14,416 / 12,704 KiB (~12.4 MiB) | 228.10 ms | 12,336 / 12,157 KiB (~11.9 MiB) |
| **`bun_compile`** (`bun build --compile`) | 207.98 ms (191.58 / 220.41) | 31,332 / 31,221 KiB (~30.5 MiB) | 254.39 ms | 31,452 / 31,273 KiB (~30.5 MiB) |
| **`bun_ts`** (`bun run`) | 273.36 ms (186.69 / 407.24) | 39,148 / 39,049 KiB (~38.1 MiB) | 231.92 ms | 39,136 / 38,973 KiB (~38.1 MiB) |
| **`node_ts`** (`node v26`) | 311.80 ms (296.26 / 325.64) | 104,184 / 102,482 KiB (~100 MiB) | 378.19 ms | 103,744 / 101,907 KiB (~99.5 MiB) |
| **`python`** (`agent.py`) | 791.68 ms (766.54 / 813.20) | 60,576 / 60,436 KiB (~59.0 MiB) | 858.43 ms | 60,612 / 60,545 KiB (~59.1 MiB) |

Offline summary:
- **Speed:** Mora's standalone bundle (`6.94 ms`) runs **~25.9x faster than Rust (`reqwest`)**, **~26.3x faster than Go (`net/http`)**, **~30.0x faster than `bun build --compile`**, **~39.4x faster than `bun run`**, **~44.9x faster than Node TS**, and **~114.1x faster than Python** at `delay=0`.
- **Binary Size & Memory:** Mora's bundle binary (**3.15 MB**) is **34.7x smaller than `bun build --compile` (109.2 MB)**, **2.1x smaller than Go (6.77 MB)**, and **1.6x smaller than Rust (5.10 MB)**; using **6.1x less Peak RSS than `bun_compile`** and **~11.8x less than Python** (nearly matching single-purpose Rust at `~4.8–4.9 MiB`).
- **Why Mora excels on HTTP agent workloads:** [`src/runtime.rs`](../../src/runtime.rs) keeps `reqwest::Client` lazy & boxed on a cold path (`#[cold]`), uses a direct `TcpStream` + `TCP_NODELAY` single `write_all` + zero-copy `read_buf` fast path for plain `http://` traffic, and deserializes `Vec<f32>` embeddings directly; meanwhile [`src/cli.rs`](../../src/cli.rs) bypasses `clap` on the hot execution path.

### 3. Live Test Against `deepseek-v4.1-flash` + `text-embedding-3-large` (3072-dim)

Executed using `examples/.env` (`http://localhost:20128/v1`, `cmc/deepseek/deepseek-v4.1-flash`, `openrouter/openai/text-embedding-3-large`, 1 run per target). Total live wall time is dominated by upstream model/proxy response time, while Peak RSS reflects real memory footprint on 3072-dimensional payloads:

| Target Live | Wall Time (1 run) | Peak RSS | Output `[0..2]` Status |
| --- | --- | --- | --- |
| **`mora_run`** | 11,159.22 ms | **6,200 KiB (~6.1 MiB)** | 3/3 valid (`TriageAnswer` JSON) |
| **`rust_release`** | 15,630.81 ms | **6,164 KiB (~6.0 MiB)** | 3/3 valid (`serde` JSON) |
| **`go_release`** | 7,907.16 ms | 17,488 KiB (~17.1 MiB) | 3/3 valid (`encoding/json` strict) |
| **`bun_ts`** | 56,134.10 ms | 43,056 KiB (~42.0 MiB) | 3/3 valid (`TriageAnswer` runtime check) |
| **`node_ts`** | 6,976.67 ms | 113,804 KiB (~111.1 MiB) | 3/3 valid (`TriageAnswer` runtime check) |
| **`python`** | 6,858.95 ms | 64,452 KiB (~62.9 MiB) | 3/3 valid (`Pydantic` JSON) |

## Reproducing

```bash
# Offline benchmark: 5 languages / 8 targets
python3 examples/compare/bench.py --offline --runs 5 --delay-ms 0
python3 examples/compare/bench.py --offline --runs 3 --delay-ms 40

# Live benchmark using examples/.env
python3 examples/compare/bench.py --live

# Compute benchmark (Mora --native vs Mojo 1.2 vs Julia 1.13 vs C99 -O3 vs NumPy vs PyTorch vs Mora --vm)
python3 examples/compare/compute/bench_compute.py --runs 5
```
