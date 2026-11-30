# Mora vs Rust vs Go vs Bun vs Node vs Python: AI Second Brain + MCP Server

> Bahasa: [English](README.md) | **Bahasa Indonesia**

Perbandingan langsung across **5 bahasa / 8 target eksekusi** pada workload **MCP Server (Model Context Protocol JSON-RPC 2.0 via stdio) + AI Second Brain** berbasis **SQLite WAL**, **penyimpanan vektor BLOB `f32` mentah**, **cosine similarity**, dan **Top-K retrieval**.

Semua target menjalankan tool MCP yang identik (`save_note` dan `search_notes`), embedding deterministik 8-dimensi yang sama persis, skema SQLite identik (`notes` + `note_vecs`), serta pengurutan seri `ORDER BY rowid ASC` yang sama. Setiap run otomatis memverifikasi `2/2` tool MCP, `20/20` penyimpanan SQLite + vektor BLOB, dan `10/10` hasil ranking Top-K yang persis sama.

<p align="center">
  <img src="mcp_benchmark.svg" alt="Benchmark AI Second Brain MCP Mora vs Rust vs Go vs Bun vs Node vs Python" width="100%" />
</p>

> **Suite Benchmark Lainnya:** Lihat [Suite 1: AI Agent & RAG (`examples/compare/README_ID.md`)](../README_ID.md) dan [Suite 2: Komputasi Tensor Native (`examples/compare/compute/README_ID.md`)](../compute/README_ID.md), atau indeks lengkap di [docs/benchmarks_ID.md](../../../docs/benchmarks_ID.md).

## Struktur Paket

- **Mora (`.mr`):** [mora/second_brain.mr](mora/second_brain.mr) (`db.*`, `cosine_sim`, `topk`, `mcp.*`, `str.*`)
- **Rust (`rusqlite` + `serde_json`):** [rust/Cargo.toml](rust/Cargo.toml) & [rust/src/main.rs](rust/src/main.rs)
- **Go (`1.27.4` CGo + `libsqlite3` sistem + `encoding/json`):** [go/go.mod](go/go.mod) & [go/main.go](go/main.go)
- **Bun (`1.4.5` `bun:sqlite` untuk `build --compile` & `run`):** [ts/second_brain_bun.ts](ts/second_brain_bun.ts)
- **Node (`v26.13.1` built-in `node:sqlite` native TS):** [ts/second_brain_node.ts](ts/second_brain_node.ts)
- **Python (`3.14.10` stdlib `sqlite3` + `struct`):** [python/second_brain.py](python/second_brain.py)
- **Harness Pengukuran (`posix_spawnp` + `wait4`):** [bench_mcp.py](bench_mcp.py)

## Hasil Pengukuran (Host Uji Linux `x86_64`)

Diukur memakai [`bench_mcp.py`](bench_mcp.py) dengan pembungkus C `posix_spawnp` + `wait4` (wall time `CLOCK_MONOTONIC` dan memori puncak child murni `ru_maxrss`, `5` run per skenario pada database SQLite WAL sementara baru tiap run setelah warmup).

### 1. Ukuran Kode, Dependensi Eksternal & Ukuran Binary

| Metrik | Mora (`.mr`) | Python (`3.14`) | Bun (`1.4.5`) | Node (`v26` TS) | Go (`1.27`) | Rust (`rusqlite`) |
| --- | --- | --- | --- | --- | --- | --- |
| **Baris kode (kode / total)** | **92 / 103** | 166 / 190 | 211 / 224 | 211 / 224 | 327 / 363 | 343 / 366 |
| **Paket eksternal** | **0** | **0** (stdlib) | **0** (built-in) | **0** (built-in) | **0** (link `libsqlite3`) | 3 crate |
| **Tulis JSON `inputSchema` manual?** | **Tidak** (otomatis dari `schema`) | Ya | Ya | Ya | Ya | Ya |
| **Ukuran binary standalone** | `4,447,447 B` (~4.24 MiB) | Runtime | `109,213,872 B` (~104.2 MiB) | Runtime | `2,668,856 B` (CGo dynamic `.so`) | **`1,448,888 B`** (~1.38 MiB) |

### 2. Skenario A: Cold-Start MCP IDE (`initialize` + `tools/list`, `5` run)

Mengukur waktu start dingin saat editor/IDE menjalankan server MCP stdio, handshake, dan membaca `tools/list`:

| Target | Rata-rata / Min / Maks (`5` run) | Peak RSS Maks / Rata-rata | Output Terverifikasi |
| --- | --- | --- | --- |
| **`rust_release`** (`rusqlite` bundled) | **3.50 ms** (2.77 / 4.63) | **3,548 / 3,506 KiB** (~3.5 MiB) | 2/2 tool |
| **`mora_bundle`** (`mora build`) | **6.03 ms** (4.63 / 7.42) | 6,508 / 6,340 KiB (~6.4 MiB) | 2/2 tool |
| **`mora_run`** (`mora run`) | **6.89 ms** (5.46 / 8.27) | 6,556 / 6,464 KiB (~6.4 MiB) | 2/2 tool |
| **`go_release`** (CGo `libsqlite3`) | 8.80 ms (6.50 / 13.20) | 10,728 / 9,900 KiB (~10.5 MiB) | 2/2 tool |
| **`bun_compile`** (`bun build --compile`) | 50.89 ms (46.84 / 54.95) | 35,144 / 34,956 KiB (~34.3 MiB) | 2/2 tool |
| **`bun_ts`** (`bun run`) | 94.53 ms (61.02 / 179.59) | 38,096 / 37,781 KiB (~37.2 MiB) | 2/2 tool |
| **`python`** (`second_brain.py`) | 113.40 ms (97.16 / 127.40) | 14,552 / 14,495 KiB (~14.2 MiB) | 2/2 tool |
| **`node_ts`** (`node v26`) | 312.81 ms (196.78 / 514.98) | 80,616 / 79,358 KiB (~78.7 MiB) | 2/2 tool |

### 3. Skenario B: Sesi Lengkap Second Brain MCP (`33` pesan JSON-RPC, `5` run)

Alur penuh tiap run: `initialize` + `notifications/initialized` + `tools/list` + `20x save_note` (tulis SQLite WAL + BLOB `f32` 8-dim) + `10x search_notes` (muat semua vektor SQLite + cosine similarity + ranking Top-K + join baris SQLite):

| Target | Rata-rata / Min / Maks (`5` run) | Peak RSS Maks / Rata-rata | Paritas Pencarian |
| --- | --- | --- | --- |
| **`rust_release`** (`rusqlite` bundled) | **6.62 ms** (5.72 / 8.15) | **3,476 / 3,367 KiB** (~3.4 MiB) | 10/10 identik |
| **`go_release`** (CGo `libsqlite3`) | 14.20 ms (11.89 / 18.91) | 10,984 / 10,042 KiB (~10.7 MiB) | 10/10 identik |
| **`mora_bundle`** (`mora build`) | **24.93 ms** (20.79 / 34.41) | 7,536 / 7,337 KiB (~7.4 MiB) | 10/10 identik |
| **`mora_run`** (`mora run`) | **32.94 ms** (24.54 / 53.61) | 7,400 / 7,313 KiB (~7.2 MiB) | 10/10 identik |
| **`bun_compile`** (`bun build --compile`) | 54.51 ms (49.98 / 60.28) | 40,776 / 40,620 KiB (~39.8 MiB) | 10/10 identik |
| **`bun_ts`** (`bun run`) | 69.08 ms (55.94 / 92.96) | 43,428 / 43,377 KiB (~42.4 MiB) | 10/10 identik |
| **`python`** (`second_brain.py`) | 132.17 ms (91.91 / 253.17) | 14,860 / 14,706 KiB (~14.5 MiB) | 10/10 identik |
| **`node_ts`** (`node v26`) | 327.96 ms (210.25 / 561.20) | 82,672 / 81,794 KiB (~80.7 MiB) | 10/10 identik |

Kesimpulan utama:
- **Server MCP + SQLite minim boilerplate (92 baris kode):** Mora memangkas 55% hingga 73% boilerplate dibanding Python (166 baris), TypeScript (211 baris), Go (327 baris), dan Rust (343 baris), menghasilkan `inputSchema` JSON MCP otomatis dari `schema` `.mr` sekaligus mengecek dimensi tensor sejak kompilasi (`f32[8]`, `f32[?N, 8]`).
- **8.4x hingga 51.9x lebih cepat saat cold-start MCP IDE dibanding JS/Python:** `mora_bundle` menyala dalam **6.03 ms** (**6.4 MiB** Peak RSS) dibanding `bun_compile` (**50.89 ms**, **34.3 MiB**, **109.2 MB** ELF), Python (**113.40 ms**, **14.2 MiB**), dan Node (**312.81 ms**, **78.7 MiB**), bahkan lebih cepat dari Go CGo (**8.80 ms**).
- **2.2x hingga 13.2x lebih cepat pada sesi penuh SQLite+Vektor dibanding JS/Python:** Untuk 33 request JSON-RPC dengan transaksi SQLite WAL asli, `mora_bundle` selesai dalam **24.93 ms** dengan **7.4 MiB** Peak RSS (`5.4x` lebih hemat RAM dari `bun_compile`, `11.0x` dari Node). Implementasi compiled-AOT Rust (`6.62 ms`) dan Go (`14.20 ms`) unggul pada throughput SQLite berurutan dengan konsekuensi ~3.6x lebih banyak kode manual.

## Reproduksi Lokal

```bash
cargo build --release --offline
python3 examples/compare/mcp/bench_mcp.py --runs 5
```
