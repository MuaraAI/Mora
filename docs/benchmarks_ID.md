# Benchmark & Metodologi Pengujian

> Bahasa: [English](benchmarks.md) | **Bahasa Indonesia**

Seluruh angka kecepatan, ukuran binary, dan memori di repository ini dihasilkan oleh harness reproduksibel yang mengeksekusi proses child lewat wrapper C `posix_spawnp` + `wait4`, mengukur waktu dinding `CLOCK_MONOTONIC` serta memori puncak murni proses child (`ru_maxrss`).

- **Mesin uji:** Linux `x86_64` (`Intel(R) Core(TM) i5-6300U CPU @ 2.40GHz`, 2 core / 4 thread, AVX2/FMA), GCC `16.2.1`.
- **Ukuran binary compiler & runtime terpisah:** Profil rilis `Cargo.toml` (`opt-level = "z"`, `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, `strip = "symbols"`) memangkas baseline `v0.1.0` ke `3,148,960 B` (~`3.00 MiB`). Setelah Fase 3 tuntas (runtime terpisah, manajer paket, dan LSP 3.17 lengkap), binary penuh `mora` berukuran **`4,751,424 B`** (~`4.53 MiB`), stub runtime penuh `mora-rt` (TLS + SQLite, tanpa `clap`/LSP/codegen/VM) **`3,917,312 B`** (~`3.74 MiB`), dan stub ultra-ramping `--no-default-features` (`mora-rt-slim`, `http://` + penuh tensor/GGUF/autograd) menyusut **`73.5%`** menjadi **`1,258,424 B`** (~`1.20 MiB`; **`1,258,853 B`** untuk executable bundle `linear_relu.mr`).

---

## Suite 1: Hybrid Tensor-RAG & AI Agent Konkurensi (5 Bahasa / 8 Target)

> [!IMPORTANT]
> **Keterbukaan Metodologi:** Mode offline `delay=0` memakai server mock `http://127.0.0.1` polos tanpa TLS. Mora melewati `clap` dan menunda pembangunan `reqwest::Client` (TLS) secara lazy di kode `#[cold]`, memakai fast path `TcpStream` mentah untuk `http://`, sedangkan binary pembanding Rust dan Go menginisialisasi pool client TLS sejak awal proses. Lihat tabel **Tes Live LLM Upstream** di bawah untuk angka jaringan nyata.

Beban kerja end-to-end yang identik di **Mora (`.mr`)**, **Go `1.27.4`**, **Rust (`tokio` + `reqwest`)**, **Bun `1.4.5` (`--compile` & `run`)**, **Node `v26.13.1` (native TS)**, dan **Python `3.14.10` (`numpy` + `pydantic` + `httpx`)**:
1. Batch-embed 4 dokumen (`?N x ?D`).
2. Hitung retrieval dokumen lewat `vecs @ q` + `argmax`.
3. Jalankan 3 panggilan konkurensi `llm.ask` dengan validasi strict JSON schema `TriageAnswer { category: str, urgent: bool, reply: str }` & retry otomatis.

<p align="center">
  <img src="../examples/compare/benchmark.svg" alt="Benchmark AI Agent Mora vs Bun vs Go vs Rust vs Node vs Python" width="100%" />
</p>

### Metrik Statis & Keamanan Shape

| Metrik | Mora (`.mr`) | Go (`1.27`) | Rust (`tokio`+`reqwest`) | Bun (`1.4.5 --compile`) | Node (`v26` TS) | Python (`3.14`) |
| --- | --- | --- | --- | --- | --- | --- |
| **LOC (non-komentar / total)** | **44 / 50** | 316 / 345 | 267 / 285 | 228 / 246 | 228 / 246 | 160 / 183 |
| **Dependensi langsung** | **0** | **0** (stdlib) | 4 langsung (131 crate) | **0** | **0** | 3 PyPI |
| **Check / Build inkremental** | check **2.2 ms** / bundle **6.7 ms** | `go build` **114–423 ms** | **168–2,326 ms** (`78.6s` cold) | `bun --compile` **498–3,571 ms** | strip check **117–179 ms** | `py_compile` **74–88 ms** |
| **Ukuran binary mandiri** | **3,150,929 B** (~3.00 MiB) | 6,766,855 B (~6.45 MiB) | 5,097,848 B (~4.86 MiB) | 109,213,872 B (~104.2 MiB) | Runtime Node | Python + venv |
| **Menangkap `[4,512] @ [256,128]` statis?** | **Ya (`mora check` -> `E0301`)** | Tidak (panic exit `2`) | Tidak (`Vec<Vec<f32>>`) | Tidak (exit `1` runtime) | Tidak (exit `1` runtime) | Tidak (exit `1` runtime) |

### Hasil Server Mock Offline

- **`--delay-ms 0` (`5` run):** mengisolasi startup proses dingin, inisialisasi HTTP/JSON, matmul tensor, dan validasi schema ketat.
- **`--delay-ms 40` (`3` run):** menguji konkurensi 3 request LLM paralel (`spawn`/`join` vs goroutine vs `tokio::spawn_local` vs `Promise.all` vs `asyncio.gather`).

| Target | Avg / Min / Max (`delay=0`, 5 run) | Peak RSS Max / Avg (`delay=0`) | Avg (`delay=40`, 3 run) | Peak RSS Max / Avg (`delay=40`) |
| --- | --- | --- | --- | --- |
| **`mora_bundle`** (`mora build`) | **6.94 ms** (6.50 / 7.23) | 5,128 / 4,914 KiB | **57.24 ms** (53.19 / 61.20) | 5,040 / 4,884 KiB |
| **`mora_run`** (`mora run`) | **7.87 ms** (7.45 / 8.96) | 5,068 / 4,979 KiB | **50.03 ms** (47.38 / 54.69) | 4,948 / 4,927 KiB |
| **`rust_release`** (`compare_agent`) | 179.71 ms (178.21 / 181.62) | **4,808 / 4,699 KiB** | 219.14 ms (217.60 / 220.15) | **4,940 / 4,705 KiB** |
| **`go_release`** (`net/http`) | 182.23 ms (174.99 / 188.53) | 14,416 / 12,704 KiB | 228.10 ms | 12,336 / 12,157 KiB |
| **`bun_compile`** (`bun --compile`) | 207.98 ms (191.58 / 220.41) | 31,332 / 31,221 KiB | 254.39 ms | 31,452 / 31,273 KiB |
| **`bun_ts`** (`bun run`) | 273.36 ms (186.69 / 407.24) | 39,148 / 39,049 KiB | 231.92 ms | 39,136 / 38,973 KiB |
| **`node_ts`** (`node v26`) | 311.80 ms (296.26 / 325.64) | 104,184 / 102,482 KiB | 378.19 ms | 103,744 / 101,907 KiB |
| **`python`** (`agent.py`) | 791.68 ms (766.54 / 813.20) | 60,576 / 60,436 KiB | 858.43 ms | 60,612 / 60,545 KiB |

### Tes Live LLM Upstream (`deepseek-v4.1-flash` + `text-embedding-3-large`)

Dijalankan 1 run per target ke `http://localhost:20128/v1` (`cmc/deepseek/deepseek-v4.1-flash`, `openrouter/openai/text-embedding-3-large`, vektor 3072 dimensi). Waktu dinding total didominasi respons model upstream, sedangkan Peak RSS menunjukkan jejak memori nyata pada payload 3072-dimensi:

| Target Live | Wall Time (1 run) | Peak RSS | Output Terverifikasi (`[0..2]`) |
| --- | --- | --- | --- |
| **`mora_run`** | 11,159.22 ms | **6,200 KiB** (~6.1 MiB) | 3/3 JSON valid (`TriageAnswer`) |
| **`rust_release`** | 15,630.81 ms | **6,164 KiB** (~6.0 MiB) | 3/3 JSON valid (`serde`) |
| **`go_release`** | 7,907.16 ms | 17,488 KiB (~17.1 MiB) | 3/3 JSON valid (`encoding/json`) |
| **`bun_ts`** | 56,134.10 ms | 43,056 KiB (~42.0 MiB) | 3/3 JSON valid |
| **`node_ts`** | 6,976.67 ms | 113,804 KiB (~111.1 MiB) | 3/3 JSON valid |
| **`python`** | 6,858.95 ms | 64,452 KiB (~62.9 MiB) | 3/3 JSON valid (`Pydantic`) |

*(Catatan: Mengapa Mora ~26x lebih cepat dibanding `rust_release` dan `go_release` di mode offline `delay=0`? Mora menunda pembangunan client TLS secara lazy pada fungsi `#[cold]`, memakai fast path `TcpStream` `TCP_NODELAY` + zero-copy `read_buf` HTTP/1.1 untuk `http://` polos, serta melewati `clap` di jalur panas CLI; sedangkan client benchmark Rust dan Go menginisialisasi pool/transport TLS sejak awal. Untuk endpoint HTTPS, `mora` otomatis memakai `reqwest`.)*

---

## Suite 2: Komputasi Tensor Native (8 Target)

Source dan harness lengkap: [`examples/compare/compute/README_ID.md`](../examples/compare/compute/README_ID.md) ([`bench_compute.py`](../examples/compare/compute/bench_compute.py)).

> [!IMPORTANT]
> **Keterbukaan Jumlah Thread & Optimasi:** `mora_native` (`175.06 ms`, microkernel AVX2/FMA 6x16) memakai multi-core `pthread` + microkernel AVX2/FMA ter-tiling, sedangkan `c99_o3` (`1,089.77 ms` loop C 3-lapis naif tanpa OpenMP/tiling/BLAS) dan `mojo_native` (`416.81 ms` `mojo==1.2.0`) berjalan 1 thread. Gunakan **`mora_native_1t`** (`155.32 ms`, `MORA_NUM_THREADS=1`, **2,68x lebih cepat dari Mojo 1.2**) sebagai pembanding 1-thread langsung terhadap `mojo_native`.

Beban kerja 80-iterasi MLP 2-layer `f32` deterministik (`~4.03 GFLOPs` total: `x[64,512] -> 512x512 SiLU -> 512x256 ReLU`, checksum `~22.657`, toleransi parity `< 1e-2`):

<p align="center">
  <img src="../examples/compare/compute/compute_benchmark.svg" alt="Benchmark Compute Mora Native vs Mojo, Julia, C99, NumPy dan PyTorch" width="100%" />
</p>

### Perbandingan Statis

| Metrik | Mora `--native` | Mojo (`1.2.0`) | C99 (`-O3 -march=native`) | Julia (`1.13.4`) | NumPy (`2.5.4`) | PyTorch (`2.15.0+cpu`) |
| --- | --- | --- | --- | --- | --- | --- |
| **LOC (non-komentar / total)** | **26 / 28** | 99 / 119 | 99 / 112 | 31 / 39 | 26 / 37 | 27 / 38 |
| **Binary mandiri** | **50,408 B** (~49.2 KiB ELF) | 63,152 B + **3 `.so` Modular** | **16,288 B** (~15.9 KiB ELF) | JIT + depot | Python + OpenBLAS | Python + Torch CPU |
| **Waktu Check / Build** | check **2.56 ms** / `--native` **2.76s** | `mojo build` **9.72s** | `gcc` **210.76 ms** | Cold JIT per proses | N/A | N/A |
| **Cek statis `[64,512]@[256,256]`** | **Ya (`E0301`)** | Indeks pointer manual | Indeks C manual | Error runtime | Error runtime | Error runtime |

*(Catatan Mojo 1.2: Di paket standalone `mojo==1.2.0`, fungsi paralel multi-core `parallelize` telah dipindah ke `max.algorithm`, sehingga [`mlp_compute.mojo`](../examples/compare/compute/mojo/mlp_compute.mojo) menjalankan loop SIMD 8-lebar AVX2 pada 1 thread, setara langsung dengan `mora_native_1t`. Binary hasil `mojo build` juga masih menautkan `libKGENCompilerRTShared.so`, `libMSupportGlobals.so`, dan `libAsyncRTRuntimeGlobals.so`, sedangkan `mora build --native` hanya bergantung pada `libc`/`libm`/`libpthread` sistem.)*

### Eksekusi End-to-End, Peak RSS & Parity Numerik (`5` run kecuali disebut)

| Target | Avg / Min / Max | Peak RSS Max / Avg | Checksum |
| --- | --- | --- | --- |
| **`mora_native_1t`** (`MORA_NUM_THREADS=1`, 6x16 AVX2/FMA) | **155.32 ms** | 8,564 KiB | `22.656700` |
| **`mora_native`** (`pthread` + 6x16 AVX2/FMA + arena) | **175.06 ms** | 8,668 KiB | `22.656700` |
| **`mojo_native`** (`mojo 1.2.0` SIMD 1T) | 416.81 ms (271.83 / 707.32) | 18,772 / 17,850 KiB | `22.656755` |
| **`mora_vm`** (`mora run --vm`) | 433.72 ms | 8,596 KiB | `22.656294` |
| **`numpy`** (`OpenBLAS float32`) | 785.05 ms (521.65 / 1,303.77) | 40,084 / 39,946 KiB | `22.657161` |
| **`c99_o3`** (`gcc -O3 -march=native`) | 1,089.77 ms (838.94 / 1,541.53) | **4,160 / 4,136 KiB** | `22.657182` |
| **`julia`** (`1.13.4` cold startup + JIT, 3 run) | 3,218.25 ms (3,110.03 / 3,358.78) | 321,308 / 320,229 KiB | `22.657144` |
| **`pytorch_cpu`** (`torch 2.15.0+cpu`) | 3,731.35 ms (3,457.35 / 4,132.20) | 254,612 / 254,493 KiB | `22.657185` |

### Paritas & Skalabilitas GPU Vulkan Compute (`--native --gpu=vulkan`)

Diukur pada GPU terintegrasi host **`Intel(R) HD Graphics 520 (SKL GT2)`** (24 EU, memori DDR4 terpadu, Mesa Vulkan `1.4.363`) memakai binary C99 terkompilasi (`--native` vs `--native --gpu=vulkan`, `MORA_GPU_TRACE=1` memverifikasi nol fallback CPU):

| Beban Kerja | CPU `--native` Min / Med | Vulkan GPU `--gpu=vulkan` Min / Med | Paritas Checksum (`MORA_GPU=0` Identik) |
| --- | --- | --- | --- |
| `mlp_compute.mr` (80 langkah, `64x512->256`, 160 dispatch terfusi) | **221.4 ms** / 228.8 ms (`50,600 B` ELF) | 515.0 ms / 542.0 ms (`64,744 B` ELF) | `22.6567` == `22.6567` (`MORA_GPU=0`: `209.2 ms` min) |
| Dense Fused GEMM `[512,512]@[512,512] + bias + silu` x 20 | **238.1 ms** / 239.1 ms | 335.6 ms / 337.9 ms (`20` dispatch GPU) | `0.6862597` == `0.6862597` |
| Dense Fused GEMM `[1024,1024]@[1024,1024] + bias + silu` x 5 | **570.3 ms** / 596.7 ms | 659.9 ms / 720.3 ms (`5` dispatch GPU) | `0.07739893` == `0.07739893` (selisih `1.15x`) |

Pada iGPU Gen9 24-EU dengan bandwidth memori terpadu, AVX2/FMA 4-thread unggul pada batch kecil di cache CPU, sementara ukuran matriks yang lebih besar meredam biaya kompilasi pipeline SPIR-V Mesa satu kali hingga selisih menyusut menjadi `1.15x` pada `1024x1024`.

---

## Suite 3: AI Second Brain + MCP Server (5 Bahasa / 8 Target)

Source dan harness lengkap: [`examples/compare/mcp/README_ID.md`](../examples/compare/mcp/README_ID.md) ([`bench_mcp.py`](../examples/compare/mcp/bench_mcp.py)).

Beban kerja stdio MCP JSON-RPC 2.0 Second Brain identik berbasis persistensi SQLite WAL nyata, penyimpanan vektor BLOB `f32` 8-dimensi, cosine similarity, serta pencarian Top-K (`save_note` dan `search_notes`):
1. **Skenario A (Cold-Start IDE, `5` run):** `initialize` -> `notifications/initialized` -> `tools/list` (verifikasi `2/2` tool).
2. **Skenario B (Sesi Penuh 33-pesan, `5` run):** `initialize` -> `notifications/initialized` -> `tools/list` -> `20x save_note` -> `10x search_notes` (verifikasi `20/20` tulis SQLite dan `10/10` peringkat Top-K identik di setiap run).

<p align="center">
  <img src="../examples/compare/mcp/mcp_benchmark.svg" alt="Benchmark AI Second Brain MCP Mora vs Rust vs Go vs Bun vs Node vs Python" width="100%" />
</p>

| Target | LOC (kode / total) | Dependensi / Binary | Cold Start (`5` run avg) | Cold RSS Maks | Sesi Penuh (`5` run avg) | Session RSS Maks |
| --- | --- | --- | --- | --- | --- | --- |
| **`mora_bundle`** (`mora build`) | **92 / 103** | **0** / `4,447,447 B` | **6.03 ms** (4.63 / 7.42) | 6,508 KiB | **24.93 ms** (20.79 / 34.41) | 7,536 KiB |
| **`mora_run`** (`mora run`) | **92 / 103** | **0** / CLI `mora` bersama | **6.89 ms** (5.46 / 8.27) | 6,556 KiB | **32.94 ms** (24.54 / 53.61) | 7,400 KiB |
| **`rust_release`** (`rusqlite`) | 343 / 366 | 3 crate / **`1,448,888 B`** | **3.50 ms** (2.77 / 4.63) | **3,548 KiB** | **6.62 ms** (5.72 / 8.15) | **3,476 KiB** |
| **`go_release`** (CGo `libsqlite3`) | 327 / 363 | Link `.so` / `2,668,856 B` | 8.80 ms (6.50 / 13.20) | 10,728 KiB | 14.20 ms (11.89 / 18.91) | 10,984 KiB |
| **`bun_compile`** (`bun:sqlite`) | 211 / 224 | **0** / `109,213,872 B` | 50.89 ms (46.84 / 54.95) | 35,144 KiB | 54.51 ms (49.98 / 60.28) | 40,776 KiB |
| **`bun_ts`** (`bun run`) | 211 / 224 | Runtime Bun 1.4.5 | 94.53 ms (61.02 / 179.59) | 38,096 KiB | 69.08 ms (55.94 / 92.96) | 43,428 KiB |
| **`python`** (stdlib `sqlite3`) | 166 / 190 | Runtime Python 3.14 | 113.40 ms (97.16 / 127.40) | 14,552 KiB | 132.17 ms (91.91 / 253.17) | 14,860 KiB |
| **`node_ts`** (`node:sqlite`) | 211 / 224 | Runtime Node v26 | 312.81 ms (196.78 / 514.98) | 80,616 KiB | 327.96 ms (210.25 / 561.20) | 82,672 KiB |

---

## Menjalankan Ulang di Mesin Lokal

```bash
# Suite 1: Benchmark AI Agent (offline & live)
python3 examples/compare/bench.py --offline --runs 5 --delay-ms 0
python3 examples/compare/bench.py --offline --runs 3 --delay-ms 40
python3 examples/compare/bench.py --live

# Suite 2: Benchmark Native Compute
python3 examples/compare/compute/bench_compute.py --runs 5

# Suite 3: Benchmark AI Second Brain + MCP Server
python3 examples/compare/mcp/bench_mcp.py --runs 5

# Suite 4: Benchmark Server HTTP + SQLite CRUD Konkurensi Tinggi
python3 examples/compare/http_crud/bench_http_crud.py
```

---

## Suite 4: Server HTTP + SQLite CRUD Konkurensi Tinggi (4 Target)

Source, harness, dan hasil JSON lengkap: [`examples/compare/http_crud/bench_http_crud.py`](../examples/compare/http_crud/bench_http_crud.py) ([`results.json`](../examples/compare/http_crud/results.json)).

16 worker keep-alive konkuren x 200 HTTP/1.1 request (total `3,200` request ke `GET /health`, `POST /items`, `GET /items`, `GET /items/count`) dengan persistensi SQLite WAL (`0` error di seluruh target):

| Target | Binary | Cold Start | Idle RSS | Peak RSS | Req/sec | p50 (ms) | p99 (ms) | Error |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **`mora_native_lto`** (`mora build --native --lto`) | **1.18 MiB** (`1,240,368 B`) | 31.41 ms | **3,812 KiB** | 8,676 KiB | 3,719.7 | 3.401 | 14.503 | 0 |
| `go_release` (`net/http` + CGo `libsqlite3`) | 6.36 MiB (`6,673,624 B`) | 38.12 ms | 10,636 KiB | 16,780 KiB | 3,569.9 | 3.503 | 15.786 | 0 |
| `rust_release` (`TcpListener` + `rusqlite` LTO) | 1.36 MiB (`1,422,240 B`) | **10.24 ms** | 3,956 KiB | **4,576 KiB** | 4,161.6 | 3.210 | **11.289** | 0 |
| `bun_compile` (`Bun.serve` + `bun:sqlite`) | 104.15 MiB (`109,209,776 B`) | 15.22 ms | 47,364 KiB | 59,676 KiB | **4,282.7** | **3.087** | 11.634 | 0 |
