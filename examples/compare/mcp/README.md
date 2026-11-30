# Mora vs Rust vs Go vs Bun vs Node vs Python: AI Second Brain + MCP Server

> Language: **English** | [Bahasa Indonesia](README_ID.md)

Head-to-head comparison across **5 languages / 8 execution targets** implementing an identical **stdio Model Context Protocol (MCP JSON-RPC 2.0) AI Second Brain Server** backed by real **SQLite WAL persistence**, **raw `f32` vector BLOB storage**, **cosine similarity**, and **Top-K retrieval**.

All targets run identical MCP tools (`save_note` and `search_notes`), identical deterministic 8-dimensional vector embeddings, identical SQLite schema (`notes` + `note_vecs`), and identical `ORDER BY rowid ASC` tie-breaking. Every single target is verified automatically for `2/2` exposed tools, `20/20` SQLite note+vector saves, and `10/10` exact Top-K search winners on every measured run.

<p align="center">
  <img src="mcp_benchmark.svg" alt="Mora vs Rust vs Go vs Bun vs Node vs Python AI Second Brain MCP Benchmark" width="100%" />
</p>

> **Other Benchmark Suites:** See [Suite 1: AI Agent & RAG (`examples/compare/README.md`)](../README.md) and [Suite 2: Native Tensor Compute (`examples/compare/compute/README.md`)](../compute/README.md), or the complete hub in [docs/benchmarks.md](../../../docs/benchmarks.md).

## Package Structure

- **Mora (`.mr`):** [mora/second_brain.mr](mora/second_brain.mr) (`db.*`, `cosine_sim`, `topk`, `mcp.*`, `str.*`)
- **Rust (`rusqlite` + `serde_json`):** [rust/Cargo.toml](rust/Cargo.toml) & [rust/src/main.rs](rust/src/main.rs)
- **Go (`1.27.4` CGo + system `libsqlite3` + `encoding/json`):** [go/go.mod](go/go.mod) & [go/main.go](go/main.go)
- **Bun (`1.4.5` `bun:sqlite` for `build --compile` & `run`):** [ts/second_brain_bun.ts](ts/second_brain_bun.ts)
- **Node (`v26.13.1` built-in `node:sqlite` native strip-types TS):** [ts/second_brain_node.ts](ts/second_brain_node.ts)
- **Python (`3.14.10` stdlib `sqlite3` + `struct`):** [python/second_brain.py](python/second_brain.py)
- **Measurement Harness (`posix_spawnp` + `wait4`):** [bench_mcp.py](bench_mcp.py)

## Measured Results (Local Linux `x86_64` Test Host)

Measured via [`bench_mcp.py`](bench_mcp.py) using a C `posix_spawnp` + `wait4` wrapper (`CLOCK_MONOTONIC` wall time and clean child-only `ru_maxrss` Peak RSS, `5` runs per scenario with a fresh temporary SQLite WAL database per run after warmup).

### 1. Code Size, External Dependencies & Standalone Binary Size

| Metric | Mora (`.mr`) | Python (`3.14`) | Bun (`1.4.5`) | Node (`v26` TS) | Go (`1.27`) | Rust (`rusqlite`) |
| --- | --- | --- | --- | --- | --- | --- |
| **LOC (code / total)** | **92 / 103** | 166 / 190 | 211 / 224 | 211 / 224 | 327 / 363 | 343 / 366 |
| **External packages** | **0** | **0** (stdlib) | **0** (built-in) | **0** (built-in) | **0** (links `libsqlite3`) | 3 crates |
| **Manual MCP `inputSchema` JSON?** | **No** (auto from `schema`) | Yes | Yes | Yes | Yes | Yes |
| **Standalone binary size** | `4,447,447 B` (~4.24 MiB) | Runtime | `109,213,872 B` (~104.2 MiB) | Runtime | `2,668,856 B` (CGo dynamic `.so`) | **`1,448,888 B`** (~1.38 MiB) |

### 2. Scenario A: IDE MCP Cold-Start (`initialize` + `tools/list`, `5` runs)

Measures cold process launch when an IDE/editor spawns the MCP stdio server, performs handshake, and queries `tools/list`:

| Target | Avg / Min / Max (`5` runs) | Peak RSS Max / Avg | Verified Output |
| --- | --- | --- | --- |
| **`rust_release`** (`rusqlite` bundled) | **3.50 ms** (2.77 / 4.63) | **3,548 / 3,506 KiB** (~3.5 MiB) | 2/2 tools |
| **`mora_bundle`** (`mora build`) | **6.03 ms** (4.63 / 7.42) | 6,508 / 6,340 KiB (~6.4 MiB) | 2/2 tools |
| **`mora_run`** (`mora run`) | **6.89 ms** (5.46 / 8.27) | 6,556 / 6,464 KiB (~6.4 MiB) | 2/2 tools |
| **`go_release`** (CGo `libsqlite3`) | 8.80 ms (6.50 / 13.20) | 10,728 / 9,900 KiB (~10.5 MiB) | 2/2 tools |
| **`bun_compile`** (`bun build --compile`) | 50.89 ms (46.84 / 54.95) | 35,144 / 34,956 KiB (~34.3 MiB) | 2/2 tools |
| **`bun_ts`** (`bun run`) | 94.53 ms (61.02 / 179.59) | 38,096 / 37,781 KiB (~37.2 MiB) | 2/2 tools |
| **`python`** (`second_brain.py`) | 113.40 ms (97.16 / 127.40) | 14,552 / 14,495 KiB (~14.2 MiB) | 2/2 tools |
| **`node_ts`** (`node v26`) | 312.81 ms (196.78 / 514.98) | 80,616 / 79,358 KiB (~78.7 MiB) | 2/2 tools |

### 3. Scenario B: Full Second Brain MCP Session (`33` JSON-RPC messages, `5` runs)

Full workflow per run: `initialize` + `notifications/initialized` + `tools/list` + `20x save_note` (SQLite WAL insert + 8-dim `f32` BLOB write) + `10x search_notes` (load all vectors from SQLite + cosine similarity + Top-K ranking + SQLite row join):

| Target | Avg / Min / Max (`5` runs) | Peak RSS Max / Avg | Verified Search Parity |
| --- | --- | --- | --- |
| **`rust_release`** (`rusqlite` bundled) | **6.62 ms** (5.72 / 8.15) | **3,476 / 3,367 KiB** (~3.4 MiB) | 10/10 exact |
| **`go_release`** (CGo `libsqlite3`) | 14.20 ms (11.89 / 18.91) | 10,984 / 10,042 KiB (~10.7 MiB) | 10/10 exact |
| **`mora_bundle`** (`mora build`) | **24.93 ms** (20.79 / 34.41) | 7,536 / 7,337 KiB (~7.4 MiB) | 10/10 exact |
| **`mora_run`** (`mora run`) | **32.94 ms** (24.54 / 53.61) | 7,400 / 7,313 KiB (~7.2 MiB) | 10/10 exact |
| **`bun_compile`** (`bun build --compile`) | 54.51 ms (49.98 / 60.28) | 40,776 / 40,620 KiB (~39.8 MiB) | 10/10 exact |
| **`bun_ts`** (`bun run`) | 69.08 ms (55.94 / 92.96) | 43,428 / 43,377 KiB (~42.4 MiB) | 10/10 exact |
| **`python`** (`second_brain.py`) | 132.17 ms (91.91 / 253.17) | 14,860 / 14,706 KiB (~14.5 MiB) | 10/10 exact |
| **`node_ts`** (`node v26`) | 327.96 ms (210.25 / 561.20) | 82,672 / 81,794 KiB (~80.7 MiB) | 10/10 exact |

Key takeaways:
- **Zero-boilerplate MCP + SQLite in 92 code LOC:** Mora removes 55% to 73% of boilerplate compared to Python (166 LOC), TypeScript (211 LOC), Go (327 LOC), and Rust (343 LOC), generating strict MCP JSON `inputSchema` directly from `.mr` `schema` types and validating tensor shapes at compile time (`f32[8]`, `f32[?N, 8]`).
- **8.4x to 51.9x faster IDE MCP cold start than JS/Python:** `mora_bundle` starts MCP in **6.03 ms** (**6.4 MiB** Peak RSS) vs `bun_compile` (**50.89 ms**, **34.3 MiB**, **109.2 MB** ELF), Python (**113.40 ms**, **14.2 MiB**), and Node (**312.81 ms**, **78.7 MiB**), while also launching faster than CGo Go (**8.80 ms**).
- **2.2x to 13.2x faster full SQLite+Vector session than JS/Python:** Across all 33 JSON-RPC requests with persistent SQLite WAL I/O, `mora_bundle` completes in **24.93 ms** at **7.4 MiB** Peak RSS (`5.4x` less RAM than `bun_compile`, `11.0x` less than Node). Purpose-built ahead-of-time compiled Rust (`6.62 ms`) and Go (`14.20 ms`) lead raw steady-state throughput at the cost of ~3.6x more manual SQLite/JSON-RPC code.

## Reproducing Locally

```bash
cargo build --release --offline
python3 examples/compare/mcp/bench_mcp.py --runs 5
```
