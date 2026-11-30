# Mora vs Bun vs Go vs Rust vs Node vs Python: Hybrid Tensor-RAG & Concurrent Structured AI Agent

> Bahasa: [English](README.md) | **Bahasa Indonesia**

Perbandingan head-to-head lintas **5 bahasa / 8 target eksekusi** pada beban kerja AI engineering yang identik: **batch embedding (`?N x ?D`) -> retrieval dokumen lewat `vecs @ q` + `argmax` -> 3 pemanggilan LLM konkurensi dengan validasi strict JSON schema `TriageAnswer { category: str, urgent: bool, reply: str }` & retry otomatis**.

Semua target menjalankan jumlah HTTP call yang sama persis (`1` batch embedding 4 dokumen + `3` embedding query + `3` chat completions konkurensi).

<p align="center">
  <img src="benchmark.svg" alt="Benchmark Mora vs Bun vs Go vs Rust vs Node vs Python" width="100%" />
</p>

> **Suite Komputasi Tensor Native (`--native`):** Lihat benchmark kedua di [compute/README_ID.md](compute/README_ID.md) ([grafik SVG](compute/compute_benchmark.svg)) yang mengadu **`mora build --native` (C99 + Arena O(1) + AVX2/FMA + `pthread`)** vs **Mojo 1.2**, **Julia 1.13**, **C99 (`-O3 -march=native`)**, **NumPy (OpenBLAS)**, **PyTorch CPU**, dan **Mora Bytecode VM (`--vm`)**. Lihat juga metodologi lengkap di [docs/benchmarks_ID.md](../../docs/benchmarks_ID.md).

## Struktur Paket

- **Mora (`.mr`):** [mora/agent.mr](mora/agent.mr) & demo bug shape [mora/shape_bug.mr](mora/shape_bug.mr)
- **Go (`1.27.4` stdlib `net/http` + `encoding/json`):** [go/main.go](go/main.go), [go/go.mod](go/go.mod), [go/shape_bug.go](go/shape_bug.go)
- **Rust (`tokio` + `reqwest` + `serde` + `serde_json`):** [rust/Cargo.toml](rust/Cargo.toml) & [rust/src/main.rs](rust/src/main.rs)
- **TypeScript (`Bun 1.4.5` `run` & `--compile`, serta `Node v26.13.1` native strip-types):** [ts/agent.ts](ts/agent.ts) & [ts/shape_bug.ts](ts/shape_bug.ts)
- **Python (`3.14.10` `numpy` + `pydantic` + `httpx`):** [python/agent.py](python/agent.py), [python/shape_bug.py](python/shape_bug.py), [python/requirements.txt](python/requirements.txt)
- **Harness Pengukuran (`posix_spawnp` + `wait4`):** [bench.py](bench.py)

## Hasil Terukur (Mesin Uji Lokal `x86_64` Linux)

Diukur lewat [`bench.py`](bench.py) memakai wrapper C `posix_spawnp` + `wait4` (`CLOCK_MONOTONIC` dan `ru_maxrss` murni per proses child tanpa kontaminasi memori parent Python).

### 1. Kode, Dependensi, Build & Keamanan Dimensi Tensor

| Metrik | Mora (`.mr`) | Go (`1.27`) | Rust (`tokio`+`reqwest`) | Bun (`1.4.5` `--compile`) | Node (`v26` TS) | Python (`3.14`) |
| --- | --- | --- | --- | --- | --- | --- |
| **Baris kode (non-komentar / total)** | **44 / 50** | 316 / 345 | 267 / 285 | 228 / 246 | 228 / 246 | 160 / 183 |
| **Dependensi eksternal langsung** | **0** | **0** (stdlib) | 4 langsung (131 crate) | **0** | **0** | 3 PyPI |
| **Check / Build inkremental** | check **2.2 ms** / bundle **6.7 ms** | `go build` **114–423 ms** | **168–2,326 ms** (`78.6s` cold) | `bun --compile` **498–3,571 ms** | strip check **117–179 ms** | `py_compile` **74–88 ms** |
| **Ukuran binary mandiri** | **3,150,929 B (~3.00 MiB)** | 6,766,855 B (~6.45 MiB) | 5,097,848 B (~4.86 MiB) | 109,213,872 B (~104.2 MiB) | Runtime Node | Runtime + venv |
| **Bug `[4, 512] @ [256, 128]` tertangkap sebelum run?** | **Ya (`mora check` -> `E0301`)** | **Tidak** (panic exit `2`) | **Tidak** (`Vec<Vec<f32>>`) | **Tidak** (runtime exit `1`) | **Tidak** (runtime exit `1`) | **Tidak** (runtime exit `1`) |

### 2. Benchmark Offline (Server Mock Lokal, Tanpa Latency Jaringan Luar)

- **Skenario A (`--delay-ms 0`, 5 run):** Mengisolasi overhead startup, inisialisasi runtime + HTTP client, tensor matmul, dan validasi JSON.
- **Skenario B (`--delay-ms 40`, 3 run):** Menguji eksekusi konkurensi 3 request `/chat/completions` (`spawn`/`join` vs goroutine vs `tokio::spawn_local` vs `Promise.all` vs `asyncio.gather`).

| Target | Avg / Min / Max (`delay=0`, 5 run) | Peak RSS Max / Avg (`delay=0`) | Avg (`delay=40`, 3 run) | Peak RSS Max / Avg (`delay=40`) |
| --- | --- | --- | --- | --- |
| **`mora_bundle`** (`mora build`) | **6.94 ms** (6.50 / 7.23) | 5,128 / 4,914 KiB (~4.8 MiB) | **57.24 ms** (53.19 / 61.20) | 5,040 / 4,884 KiB (~4.8 MiB) |
| **`mora_run`** (`mora run`) | **7.87 ms** (7.45 / 8.96) | 5,068 / 4,979 KiB (~4.9 MiB) | **50.03 ms** (47.38 / 54.69) | 4,948 / 4,927 KiB (~4.8 MiB) |
| **`rust_release`** (`compare_agent`) | 179.71 ms (178.21 / 181.62) | **4,808 / 4,699 KiB (~4.6 MiB)** | 219.14 ms (217.60 / 220.15) | **4,940 / 4,705 KiB (~4.6 MiB)** |
| **`go_release`** (`go build -ldflags="-s -w"`) | 182.23 ms (174.99 / 188.53) | 14,416 / 12,704 KiB (~12.4 MiB) | 228.10 ms | 12,336 / 12,157 KiB (~11.9 MiB) |
| **`bun_compile`** (`bun build --compile`) | 207.98 ms (191.58 / 220.41) | 31,332 / 31,221 KiB (~30.5 MiB) | 254.39 ms | 31,452 / 31,273 KiB (~30.5 MiB) |
| **`bun_ts`** (`bun run`) | 273.36 ms (186.69 / 407.24) | 39,148 / 39,049 KiB (~38.1 MiB) | 231.92 ms | 39,136 / 38,973 KiB (~38.1 MiB) |
| **`node_ts`** (`node v26`) | 311.80 ms (296.26 / 325.64) | 104,184 / 102,482 KiB (~100 MiB) | 378.19 ms | 103,744 / 101,907 KiB (~99.5 MiB) |
| **`python`** (`agent.py`) | 791.68 ms (766.54 / 813.20) | 60,576 / 60,436 KiB (~59.0 MiB) | 858.43 ms | 60,612 / 60,545 KiB (~59.1 MiB) |

Ringkasan offline:
- **Kecepatan:** Bundle mandiri Mora (`6.94 ms`) berjalan **~25.9x lebih cepat dari Rust (`reqwest`)**, **~26.3x lebih cepat dari Go (`net/http`)**, **~30.0x lebih cepat dari executable hasil `bun build --compile`**, **~39.4x lebih cepat dari `bun run`**, **~44.9x lebih cepat dari Node TS**, dan **~114.1x lebih cepat dari Python** pada `delay=0`.
- **Ukuran Binary & Memori:** Binary bundle Mora (**3.15 MB**) berukuran **34.7x lebih kecil dari binary `bun build --compile` (109.2 MB)**, **2.1x lebih kecil dari Go (6.77 MB)**, dan **1.6x lebih kecil dari Rust (5.10 MB)**; serta memakan **6.1x lebih sedikit Peak RSS daripada `bun_compile`** dan **~11.8x lebih sedikit dari Python** (nyaris seimbang dengan single-purpose Rust `~4.8–4.9 MiB`).
- **Mengapa Mora unggul di workload HTTP agent:** [`src/runtime.rs`](../../src/runtime.rs) memakai `reqwest::Client` secara *lazy* & ter-box di jalur dingin (`#[cold]`), mengaktifkan fast path `TcpStream` + `TCP_NODELAY` satu kali `write_all` + zero-copy `read_buf` untuk traffic `http://`, dan mendeserialisasi tensor embedding `Vec<f32>` langsung; sementara [`src/cli.rs`](../../src/cli.rs) melewati `clap` pada jalur panas eksekusi.

### 3. Tes Live terhadap `deepseek-v4.1-flash` + `text-embedding-3-large` (3072-dim)

Dijalankan terhadap konfigurasi di `examples/.env` (`http://localhost:20128/v1`, `cmc/deepseek/deepseek-v4.1-flash`, `openrouter/openai/text-embedding-3-large`, 1 run per target). Latency total live didominasi oleh waktu respons model/proxy upstream, sedangkan Peak RSS menunjukkan jejak memori nyata pada payload 3072-dimensi:

| Target Live | Wall Time (1 run) | Peak RSS | Status Output `[0..2]` |
| --- | --- | --- | --- |
| **`mora_run`** | 11,159.22 ms | **6,200 KiB (~6.1 MiB)** | 3/3 valid (`TriageAnswer` JSON) |
| **`rust_release`** | 15,630.81 ms | **6,164 KiB (~6.0 MiB)** | 3/3 valid (`serde` JSON) |
| **`go_release`** | 7,907.16 ms | 17,488 KiB (~17.1 MiB) | 3/3 valid (`encoding/json` strict) |
| **`bun_ts`** | 56,134.10 ms | 43,056 KiB (~42.0 MiB) | 3/3 valid (`TriageAnswer` runtime check) |
| **`node_ts`** | 6,976.67 ms | 113,804 KiB (~111.1 MiB) | 3/3 valid (`TriageAnswer` runtime check) |
| **`python`** | 6,858.95 ms | 64,452 KiB (~62.9 MiB) | 3/3 valid (`Pydantic` JSON) |

## Menjalankan Ulang

```bash
# Offline benchmark 5 bahasa / 8 target
python3 examples/compare/bench.py --offline --runs 5 --delay-ms 0
python3 examples/compare/bench.py --offline --runs 3 --delay-ms 40

# Live benchmark menggunakan examples/.env
python3 examples/compare/bench.py --live

# Compute benchmark (Mora --native vs Mojo 1.2 vs Julia 1.13 vs C99 -O3 vs NumPy vs PyTorch vs Mora --vm)
python3 examples/compare/compute/bench_compute.py --runs 5
```
