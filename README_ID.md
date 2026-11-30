<p align="center">
  <img src="assets/brand/mora-banner.svg" alt="Mora Programming Language" width="100%" />
</p>

# Mora (`.mr`)

> Bahasa: [English](README.md) | **Bahasa Indonesia**

**Mora** adalah bahasa pemrograman AI-first dari **MuaraAI** (`v0.1.0`, Apache-2.0) yang menyatukan **compile-time tensor shape checking**, **autograd reverse-mode**, **primitif AI agent terstruktur**, **loader & checkpoint bobot terkuantisasi GGUF lokal**, **interop Python & C ABI (`extern fn` / `--shared`)**, serta **Mora IR + Automatic Arena Memory Planner + Mora Bytecode VM (`--vm`) + Native C99 Multi-Core Auto-SIMD AOT (`--native`)**.

---

## Pusat Dokumentasi (`docs/`)

Seluruh dokumentasi tersedia dalam **Bahasa Inggris** dan **Bahasa Indonesia** (`*_ID.md`), sementara file skill untuk AI agent (`SKILL.md` dan `skills/*/SKILL.md`) dipertahankan dalam **Bahasa Inggris** agar universal across model.

| Panduan | Bahasa Indonesia | English | Fokus |
| --- | --- | --- | --- |
| **Pusat Dokumentasi** | [docs/README_ID.md](docs/README_ID.md) | [docs/README.md](docs/README.md) | Jalur baca berdasarkan peran & indeks lengkap |
| **Memulai Cepat** | [docs/getting-started_ID.md](docs/getting-started_ID.md) | [docs/getting-started.md](docs/getting-started.md) | Build dari source, tur 5 menit, setup `.env` |
| **Panduan Bahasa** | [docs/language-guide_ID.md](docs/language-guide_ID.md) | [docs/language-guide.md](docs/language-guide.md) | Sintaks `{ }`, semantik CoW, `import`, `test`, `fmt` |
| **Tensor, Transformer & Autograd** | [docs/tensors-and-autograd_ID.md](docs/tensors-and-autograd_ID.md) | [docs/tensors-and-autograd.md](docs/tensors-and-autograd.md) | Sistem shape, `?N`, `@`, 7 op Transformer, autograd, GGUF |
| **AI Agent & Stdlib** | [docs/agents-and-stdlib_ID.md](docs/agents-and-stdlib_ID.md) | [docs/agents-and-stdlib.md](docs/agents-and-stdlib.md) | `llm.*`, `spawn`/`join`, `http.serve`, fast path HTTP/1.1, `json`, `fs`, `py.*` |
| **Native AOT, VM & C FFI** | [docs/native-aot-and-vm_ID.md](docs/native-aot-and-vm_ID.md) | [docs/native-aot-and-vm.md](docs/native-aot-and-vm.md) | Mora IR, Arena Planner O(1), `--vm`, `--native`, `--shared`, `extern fn` |
| **CLI, Diagnostik & LSP** | [docs/cli-and-diagnostics_ID.md](docs/cli-and-diagnostics_ID.md) | [docs/cli-and-diagnostics.md](docs/cli-and-diagnostics.md) | Flag CLI, `--json`, `--trace`, `E0101`–`E0501`, LSP 3.17 |
| **Benchmark & Metodologi** | [docs/benchmarks_ID.md](docs/benchmarks_ID.md) | [docs/benchmarks.md](docs/benchmarks.md) | Laporan lengkap 8 target AI Agent & 8 target Compute |
| **Cakupan v0.1 & Roadmap** | [docs/roadmap_ID.md](docs/roadmap_ID.md) | [docs/roadmap.md](docs/roadmap.md) | Keterbatasan jujur v0.1, skenario ideal, & rencana upgrade |
| **Integrasi Editor** | [editors/README_ID.md](editors/README_ID.md) | [editors/README.md](editors/README.md) | VS Code, Antigravity, Zed, FluxCode, Neovim, Helix, Sublime, Emacs |
| **Sistem Desain Visual** | [DESIGN_ID.md](DESIGN_ID.md) | [DESIGN.md](DESIGN.md) | Palet Graphite & Vermilion, token WCAG 2.1, geometri logo G1 |

---

## Arsitektur & 3 Mode Eksekusi

Mora memiliki **tiga mode eksekusi** di atas satu frontend parser, resolver multi-file `import` (dengan source map `file:line`), dan static type/shape checker yang sama:

1. **Interpreter & Bundler Tunggal (`mora run` / `mora build`):**
   - *Tree-walking interpreter* single-threaded di atas Tokio `LocalSet` (konkurensi I/O untuk `spawn`/`join` dan `http.serve` tanpa kata kunci `async`/`await`).
   - Mendukung seluruh fitur bahasa: `llm.*`, `http.*`, `json.*`, `fs.*`, `py.*`, `autograd.*`, `gguf.*` (`meta`, `tensors`, `load`, `save`, `set_meta`), primitif Transformer, `try/catch`, dan `list[T]`.
   - `mora build` tanpa flag membundel seluruh graf modul + runtime menjadi satu file executable mandiri **~3.15 MB** (`3,150,929 B`).
   - Memakai `reqwest::Client` secara *lazy* & ter-box (`#[cold]`), fast path langsung `TcpStream` `TCP_NODELAY` satu kali `write_all` + zero-copy `read_buf` HTTP/1.1 untuk `http://`, deserialisasi langsung `Vec<f32>` untuk embedding, serta jalur panas CLI tanpa `clap` (`src/runtime.rs`, `src/cli.rs`).

2. **Mora Bytecode VM (`mora run --vm`):**
   - Mengeksekusi register bytecode hasil lowering **Mora IR** + **Automatic Arena Memory Planner** untuk tensor/Transformer primitives, `env.*`, dan `gguf.meta`/`gguf.load` dengan validasi shape runtime (`E0402`), tanpa startup Tokio runtime maupun kompiler C eksternal.

3. **Native C99 Multi-Core Auto-SIMD AOT & C Shared Library (`mora ir` / `mora build --native` / `--shared` / `--emit-c`):**
   - Menurunkan kode komputasi ke Mora IR, menyisipkan `ARENA_MARK`, `PROMOTE_TO_CALLER`, dan `ARENA_RESET` aman-loop untuk reklamasi tensor temporer secara O(1), lalu menghasilkan C99 mandiri.
   - Mengkompilasi kernel GEMM *cache-blocked* multi-core (`pthread`, `MORA_NUM_THREADS=1..32`) + auto-SIMD **AVX2/FMA** atau **ARM NEON** (`-march=native` secara default, atau `--portable`), kernel Transformer, `env.get`/`env.get_or`, parser GGUF pure-C99 kondisional (`gguf.meta`/`gguf.load` untuk `F32`/`F16`/`BF16`/`Q8_0`/`Q4_0`), C FFI dua arah lewat `extern fn` + `--link`, serta library C dinamis `--shared --emit-header`.
   - Fitur runtime penuh (`autograd.*`, `py.*`, `llm.*`, `http.*`, `fs.*`, `gguf.save`/`set_meta`/`tensors`, `spawn`/`join`, `try/catch`, `list[T]`) ditolak jujur saat compile dengan kode **`E0501`** pada `--vm`, `--native`, `--shared`, dan `--emit-c`.

### Positioning Jujur

Validasi output LLM bertipe via JSON schema juga bisa dibuat di Python (Pydantic/Instructor), TypeScript, Go, atau Rust. Keunggulan pembeda Mora ada pada penyatuan:
- **Pengecekan dimensi tensor sebelum program jalan** (`f32[Batch, 512] @ f32[512, 256]` ditangkap `E0301`–`E0303`) plus anotasi batas runtime eksplisit `?N` (`E0304`, `E0402`).
- **Dua profil deployment komplementer:** bundle agent/CLI **3.15 MB** ber-startup sangat cepat (`~6.94 ms` lokal, `~4.9 MiB` RSS) serta binary native ELF **~49.2 KiB** (`50,408 B`) tanpa dependensi eksternal yang mengungguli Mojo 1.2 SIMD 1-thread, NumPy, Julia cold JIT, dan PyTorch CPU pada komputasi MLP dense lokal.
- **Ramah mesin & developer:** diagnostik `--json` (`E0101`–`E0501`), `--trace` dengan redaksi secret, `mora test` & `mora fmt` bawaan, `mora lsp` murni Rust, dan referensi agent ringkas (`SKILL.md`).

---

## Fitur Utama

- **Sintaks Bersih `{ }` & Modul Multi-File:** Tanpa titik koma (`;`), mendukung `import "./path.mr"` (deduplikasi *diamond*, deteksi siklus & path hilang `E0204`, error menunjuk `file:line` asli), `schema`, `fn`, `extern fn`, `test "nama" { ... }`, `let`/`var` (semantik nilai *copy-on-write*), `if/else`, `while`, `for`, `break`/`continue`, `return`, dan `try { ... } catch e { ... }`.
- **Tensor (`f32`), Primitif Transformer, Aktivasi & Autograd:**
  - Dimensi literal & simbolik dicek compile-time untuk `@`, `+ - * /` (broadcasting ala NumPy), `transpose`, `mse_loss`, `cross_entropy`, dan op Transformer.
  - 7 primitif Transformer di Interpreter, `--vm`, & `--native`: `silu`, `rmsnorm`, `embed`, `rope` (*split-half*), `cache_write`, `kv_attention`, dan `causal_attention`.
  - Autograd *reverse-mode* (`autograd.reset`, `track`, `detach`, `backward`, `grad`) mendukung `relu`, `exp`, `log`, `sigmoid`, `silu`, `tanh`, `softmax`, `transpose`, `@`, `+ - * /`, `sum`, `mean`, `mse_loss`, dan `cross_entropy`.
  - Tensor dari boundary runtime (`llm.embed`, `llm.embed_one`, `gguf.load`, `json.parse`, `http.get_json`, `py.eval`/`py.call`, `zeros`/`ones`/`rand` non-literal) wajib diberi anotasi shape `?N` atau literal (`E0304`) dan divalidasi saat runtime (`E0402`).
- **GGUF Terkuantisasi Offline v2/v3:** `gguf.meta`, `gguf.load` (`F32`, `F16`, `BF16`, `Q8_0`, `Q4_0`) di Interpreter, `--vm`, & `--native`; ditambah `gguf.tensors`, `gguf.save(path, name, tensor, [quant])`, dan `gguf.set_meta` untuk checkpointing upsert di Interpreter.
- **AI Agent Terstruktur & Stdlib:** `llm.ask(prompt, Schema)` dengan validasi skema JSON ketat & retry (`MORA_LLM_MAX_RETRIES`, default `2`, maks `5`), `llm.embed`/`llm.embed_one`, `spawn`/`join`, `http.serve`/`Request`/`Response`, `http.get`/`post`/`get_json`, `json`, `env`, `fs`, `py.eval`/`py.call`, `--trace` (menyensor `MORA_LLM_API_KEY` sebagai `***`), dan `--json`.
- **Tooling Terintegrasi (`mora test`, `mora fmt`, `mora lsp`):** Test runner bawaan dengan blok `test "nama" { ... }` terisolasi plus assertion `assert`, `assert_eq`, `assert_near` (`E0408`), formatter kanonik yang mempertahankan komentar, dan server LSP 3.17 (`editors/README_ID.md`) untuk 8 keluarga editor memakai palet Graphite & Vermilion (`DESIGN_ID.md`).

---

## Memulai, Pemasangan & Contoh CLI

### Instalasi 1-Klik / 1-Perintah (Binary Siap Pakai)

- **Linux & macOS (`x86_64` & `ARM64`):**
  ```bash
  curl -fsSL https://raw.githubusercontent.com/MuaraAI/Mora/main/install.sh | sh
  ```
- **Windows (`x86_64` PowerShell, otomatis atur User `PATH`):**
  ```powershell
  irm https://raw.githubusercontent.com/MuaraAI/Mora/main/install.ps1 | iex
  ```
  Atau unduh installer GUI 1-klik (`mora-0.1.0-setup-x86_64.exe`), paket `.deb` (`amd64` / `arm64`), paket `pacman` Arch/CachyOS (`.pkg.tar.zst`), maupun `.tar.gz` langsung dari [GitHub Releases](https://github.com/MuaraAI/Mora/releases) (lihat [`packaging/README_ID.md`](packaging/README_ID.md)).

### Build dari Source

Membutuhkan Rust; opsional kompiler C `cc`/`gcc`/`clang` untuk `--native`/`--shared`, `python3` untuk `py.*` (catatan: di Windows, `mora.exe` berjalan native penuh sedangkan mode `--native` C99 saat ini membutuhkan MinGW-w64 / MSYS2 / WSL):

```bash
cargo build --release
```

Menjalankan alur kerja utama:

```bash
# Cek tipe & shape tensor tanpa eksekusi
./target/release/mora check examples/linear_relu.mr
./target/release/mora check examples/shape_error_demo.mr
./target/release/mora check examples/shape_error_demo.mr --json

# Jalankan via Interpreter atau Mora Bytecode VM (--vm)
./target/release/mora run examples/linear_relu.mr
./target/release/mora run examples/mlp_bench.mr --vm

# Training MLP XOR dari nol dengan Autograd & uji Python bridge (100% lokal)
./target/release/mora run examples/train_xor.mr
./target/release/mora run examples/interop_python.mr

# Demo LLM / Mini-RAG / Parallel Agents (otomatis membaca examples/.env atau env shell; salin examples/.env.example)
export MORA_LLM_API_KEY="api-key-anda"
export MORA_LLM_BASE_URL="https://api.openai.com/v1" # atau endpoint OpenAI-compatible/DeepSeek
export MORA_LLM_MODEL="gpt-4o-mini"
export MORA_EMBED_MODEL="text-embedding-3-small"
./target/release/mora run examples/mini_rag.mr --trace
./target/release/mora run examples/parallel_agents.mr

# Bundel modul + runtime menjadi satu executable mandiri (~3.15 MB)
./target/release/mora build examples/linear_relu.mr -o ./linear_relu_app
./linear_relu_app

# Kompilasi Native C99 Auto-SIMD AOT (--native), binary portabel lintas CPU, & library C ABI (--shared)
./target/release/mora ir examples/mlp_bench.mr
./target/release/mora build examples/mlp_bench.mr -o ./mlp_native --native
./target/release/mora build examples/mlp_bench.mr -o ./mlp_portable --native --portable
./target/release/mora build examples/native_kernel.mr -o ./libkernel.so --shared --emit-header ./kernel.h
./target/release/mora build examples/linear_relu.mr -o ./linear_relu.c --emit-c
./mlp_native

# Inferensi GGUF terkuantisasi 100% offline & Tiny Transformer multi-file
MORA_GGUF_PATH="./model.gguf" ./target/release/mora run examples/local_gguf_inference.mr
./target/release/mora run examples/tiny_llm/main.mr --vm
./target/release/mora build examples/tiny_llm/main.mr -o ./tiny_llm_native --native
MORA_NUM_THREADS=4 ./tiny_llm_native
./target/release/mora run examples/checkpoint_gguf.mr

# Format kode kanonik & jalankan unit test
./target/release/mora fmt examples/*.mr examples/tiny_llm/*.mr
./target/release/mora fmt --check examples/*.mr examples/tiny_llm/*.mr
./target/release/mora test examples/tests_demo.mr
./target/release/mora test examples/tests_demo.mr --json

# Server API Agent HTTP & server LSP 3.17
MORA_ADDR="127.0.0.1:8080" ./target/release/mora run examples/agent_api.mr
./target/release/mora lsp
```

---

## Benchmark Terukur

Diukur pada Linux `x86_64` (`Intel(R) Core(TM) i5-6300U CPU @ 2.40GHz`, 2 core / 4 thread, AVX2/FMA, GCC `16.2.1`) memakai harness C `posix_spawnp` + `wait4` (`CLOCK_MONOTONIC` dan `ru_maxrss` murni proses child). Binary rilis `mora` berukuran **`3,148,960 B`** (~3.00 MiB) dan seluruh **58 unit test + 18 integration test** lulus secara offline (`cargo test --offline`).

### 1. AI Agent & Hybrid Tensor-RAG (5 Bahasa / 8 Target Eksekusi)

Beban kerja: batch embedding 4 dokumen (`?N x ?D`) + retrieval `vecs @ q` / `argmax` + 3 panggilan konkurensi `llm.ask` dengan validasi strict JSON schema `TriageAnswer` & retry otomatis. Laporan lengkap: [examples/compare/README_ID.md](examples/compare/README_ID.md) dan [docs/benchmarks_ID.md](docs/benchmarks_ID.md).

<p align="center">
  <img src="examples/compare/benchmark.svg" alt="Benchmark AI Agent Mora vs Bun vs Go vs Rust vs Node vs Python" width="100%" />
</p>

| Target | LOC (non-komentar / total) | Ukuran Binary / Paket | Bug Shape (`[4,512]@[256,128]`) | Offline `delay=0` (avg 5 run) | Peak RSS Max (`delay=0`) | Offline `delay=40` (avg 3 run) |
| --- | --- | --- | --- | --- | --- | --- |
| **`mora_bundle`** (`mora build`) | **44 / 50** | **3,150,929 B** (~3.00 MiB) | **Compile-time (`E0301`, `2.2 ms`)** | **6.94 ms** | 5,128 KiB | **57.24 ms** |
| **`mora_run`** (`mora run`) | **44 / 50** | CLI `mora` bersama | **Compile-time (`E0301`, `2.2 ms`)** | **7.87 ms** | 5,068 KiB | **50.03 ms** |
| **`rust_release`** (`tokio`+`reqwest`) | 267 / 285 | 5,097,848 B (131 crate) | Runtime (`Vec<Vec<f32>>`) | 179.71 ms | **4,808 KiB** | 219.14 ms |
| **`go_release`** (`net/http`) | 316 / 345 | 6,766,855 B | Panic runtime (exit `2`) | 182.23 ms | 14,416 KiB | 228.10 ms |
| **`bun_compile`** (`bun 1.4.5 --compile`) | 228 / 246 | 109,213,872 B (~104.2 MiB) | Runtime (exit `1`) | 207.98 ms | 31,332 KiB | 254.39 ms |
| **`bun_ts`** (`bun run`) | 228 / 246 | Runtime Bun 1.4.5 | Runtime (exit `1`) | 273.36 ms | 39,148 KiB | 231.92 ms |
| **`node_ts`** (`node v26.13.1`) | 228 / 246 | Runtime Node v26 | Runtime (exit `1`) | 311.80 ms | 104,184 KiB | 378.19 ms |
| **`python`** (`3.14`+`httpx`+`numpy`) | 160 / 183 | Python venv + 3 PyPI | Runtime (exit `1`) | 791.68 ms | 60,576 KiB | 858.43 ms |

### 2. Komputasi Tensor Lokal (`--native` vs Mojo 1.2, Julia 1.13, C99, NumPy, PyTorch CPU, `--vm`)

Beban kerja: 80 iterasi MLP 2-layer deterministik (`64x512 -> 512x512 SiLU -> 512x256 ReLU`, `~4.03 GFLOPs` `f32`) dengan validasi parity checksum numerik ketat (`~22.657`, toleransi `< 1e-2`). Laporan lengkap: [examples/compare/compute/README_ID.md](examples/compare/compute/README_ID.md) dan [docs/benchmarks_ID.md](docs/benchmarks_ID.md).

<p align="center">
  <img src="examples/compare/compute/compute_benchmark.svg" alt="Benchmark Compute Mora Native vs Mojo, Julia, C99, NumPy dan PyTorch" width="100%" />
</p>

| Target | LOC | Binary / Runtime | Bug Shape (`[64,512]@[256,256]`) | Avg Waktu (`5` run) | Peak RSS Max | Checksum |
| --- | --- | --- | --- | --- | --- | --- |
| **`mora_native`** (`--native`) | **26 / 28** | **50,408 B** (~49.2 KiB ELF) | **Compile-time (`E0301`, `2.56 ms`)** | **356.56 ms** | 8,668 KiB | `22.656700` |
| **`mojo_native`** (`mojo 1.2.0` 1T SIMD) | 99 / 119 | 63,152 B + 3 `.so` Modular | Indeks pointer manual | 416.81 ms | 18,772 KiB | `22.656755` |
| **`mora_native_1t`** (`MORA_NUM_THREADS=1`) | **26 / 28** | **50,408 B** (~49.2 KiB ELF) | **Compile-time (`E0301`)** | 422.65 ms | 8,564 KiB | `22.656700` |
| **`numpy`** (`2.5.4` OpenBLAS) | 26 / 37 | Python + OpenBLAS | Error runtime | 785.05 ms | 40,084 KiB | `22.657161` |
| **`c99_o3`** (`gcc 16.2.1 -O3 -march=native`) | 99 / 112 | **16,288 B** ELF | Indeks loop manual | 1,089.77 ms | **4,160 KiB** | `22.657182` |
| **`julia`** (`1.13.4` cold JIT, 3 run) | 31 / 39 | Julia JIT + depot | Error runtime | 3,218.25 ms | 321,308 KiB | `22.657144` |
| **`pytorch_cpu`** (`2.15.0+cpu`) | 27 / 38 | Python + Torch CPU | Error runtime | 3,731.35 ms | 254,612 KiB | `22.657185` |
| **`mora_vm`** (`mora run --vm`, 1 run) | **26 / 28** | CLI `mora` bersama | **Compile-time (`E0301`)** | 11,571.36 ms | 8,596 KiB | `22.656294` |

*(Evaluasi AI coding agent buta menggunakan `SKILL.md` dan [`evals/tasks_ID.md`](evals/tasks_ID.md): **5/5 tugas** lulus `mora check` serta menghasilkan output terverifikasi di `mora run`.)*

---

## Daftar Contoh Program

- [`examples/linear_relu.mr`](examples/linear_relu.mr) — Layer neural network dengan pengecekan shape compile-time (`f32[Batch, 512] @ f32[512, 256]`).
- [`examples/shape_error_demo.mr`](examples/shape_error_demo.mr) — Demo mismatch dimensi (`[4, 512] @ [256, 128]`) yang ditangkap `mora check` dengan `E0301` dan petunjuk `help:`.
- [`examples/mlp_bench.mr`](examples/mlp_bench.mr) — Loop MLP 2-layer 50 langkah untuk Mora IR, arena reset O(1) per iterasi, `--vm`, dan `--native` Auto-SIMD.
- [`examples/train_xor.mr`](examples/train_xor.mr) — Training MLP 2-layer pada XOR dari nol memakai `autograd.reset/track/backward/grad/detach`, `tanh`, `sigmoid`, dan `mse_loss`.
- [`examples/interop_python.mr`](examples/interop_python.mr) — Jembatan Mora <-> Python (`py.call` / `py.eval`) dengan validasi skema dan shape `?R`.
- [`examples/native_kernel.mr`](examples/native_kernel.mr) — Kernel compute native diekspor ke `.so` + `.h` (`--shared --emit-header`) untuk dipanggil C atau Python `ctypes`.
- [`examples/local_gguf_inference.mr`](examples/local_gguf_inference.mr) — Inferensi lokal 100% offline memuat bobot GGUF terkuantisasi (`F32`/`F16`/`BF16`/`Q8_0`/`Q4_0`).
- [`examples/checkpoint_gguf.mr`](examples/checkpoint_gguf.mr) — Upsert checkpoint GGUF (`f32`/`q8_0`/`q4_0`), `gguf.set_meta`, logging `fs.*`, serta validasi reload.
- [`examples/tiny_llm/layers.mr`](examples/tiny_llm/layers.mr) & [`examples/tiny_llm/main.mr`](examples/tiny_llm/main.mr) — Tiny Transformer multi-file (`import "./layers.mr"`) dengan prefill `causal_attention`, autoregressive KV-cache decode (`embed`, `rmsnorm`, `silu`, `rope`, `cache_write`, `kv_attention`), dan opsi GGUF di Interpreter/`--vm`/`--native`.
- [`examples/tests_demo.mr`](examples/tests_demo.mr) — Unit test `.mr` memakai `test "..." { ... }` serta `assert`/`assert_eq`/`assert_near`.
- [`examples/mini_rag.mr`](examples/mini_rag.mr) — Mini-RAG dengan `llm.embed`, `top_doc` terverifikasi compile-time, dan `llm.ask(..., Answer)`.
- [`examples/parallel_agents.mr`](examples/parallel_agents.mr) — 50 panggilan `llm.ask` konkurensi memakai `spawn` dan `join`.
- [`examples/agent_api.mr`](examples/agent_api.mr) — Server HTTP Agent API (`/health`, `/ask`, `/batch`) berbasis `http.serve`, `Request`/`Response`, `spawn`/`join`, dan `llm.ask`.
- [`examples/compare/`](examples/compare/README_ID.md) & [`examples/compare/compute/`](examples/compare/compute/README_ID.md) — Benchmark reproduksibel 8 target AI Agent dan 8 target Compute.

---

## Kecocokan di v0.1 & Roadmap

**Skenario terbaik saat ini (v0.1):**
- AI agent CLI, ekstraktor skema JSON ketat, dan proxy HTTP agent ringan (`3.15 MB` binary tunggal, eksekusi dingin `~6.9 ms`, RSS `~5 MiB`).
- Binary inferensi tensor CPU & GGUF terkuantisasi untuk edge/offline (`49 KiB` ELF mandiri, nol venv/Python, AVX2/FMA atau ARM NEON + multi-core `pthread`).
- Kernel komputasi & Transformer aman-shape yang diekspor ke C/Python (`--shared --emit-header`).
- Modul yang ditulis bersama AI coding agent agar error dimensi langsung tertangkap oleh `mora check --json`, LSP, dan `SKILL.md`.

**Rencana peningkatan berikutnya (lihat [docs/roadmap_ID.md](docs/roadmap_ID.md)):** primitif MCP Server kelas satu (`mcp.*` stdio/HTTP), retrieval vektor Top-K/cosine, stdlib SQLite + teks/direktori/waktu (untuk benchmark **AI Second Brain + MCP Server**), backend komputasi GPU (CUDA / Vulkan / Metal) lewat Mora IR, SSE streaming `llm.stream` + HTTP keep-alive pool, pemisahan runtime `< 1 MB` `mora-rt`, serta manajer paket.

---

## Dokumen AI Agent & Tata Kelola

### Aset Logo Resmi

| Ikon Utama | Ikon File `.mr` | Wordmark Adaptif (Gelap / Terang) |
| --- | --- | --- |
| <img src="assets/brand/mora-mark.svg" alt="Mora Mark" height="36" /> | <img src="assets/brand/mora-file-icon.svg" alt="Mora File Icon" height="36" /> | <picture><source media="(prefers-color-scheme: dark)" srcset="assets/brand/mora-wordmark-dark.svg" /><source media="(prefers-color-scheme: light)" srcset="assets/brand/mora-wordmark-light.svg" /><img src="assets/brand/mora-wordmark-light.svg" alt="Mora Wordmark" height="32" /></picture> |
| [`mora-mark.svg`](assets/brand/mora-mark.svg) | [`mora-file-icon.svg`](assets/brand/mora-file-icon.svg) | [Seluruh 7 SVG resmi (`DESIGN_ID.md`)](DESIGN_ID.md#3-blueprint-logo-flowing-geometric-ribbon-m) |

- [`SKILL.md`](SKILL.md) — Referensi bahasa ringkas berbahasa Inggris untuk AI coding agent (`234` baris).
- [`skills/mora/SKILL.md`](skills/mora/SKILL.md) — Paket modular **5 Agent Skills** (`mora`, `mora-lang`, `mora-agents`, `mora-native`, `mora-compiler`); pasang lewat `npx skills add MuaraAI/Mora`.
- [`llms.txt`](llms.txt) — Indeks dokumentasi dan kode diagnostik untuk mesin/agent.
- [`DESIGN_ID.md`](DESIGN_ID.md) / [`DESIGN.md`](DESIGN.md) — Sistem desain visual Graphite & Vermilion beserta spesifikasi SVG logo.
- [`LICENSE`](LICENSE) — Apache License 2.0.
- [`NOTICE`](NOTICE) & [`TRADEMARK.md`](TRADEMARK.md) — Pemberitahuan hak cipta & kebijakan merek MuaraAI.
- [`CONTRIBUTING.md`](CONTRIBUTING.md) — Kebijakan kontribusi dan standar engineering Core Team MuaraAI.
- [`CODE_OF_CONDUCT_ID.md`](CODE_OF_CONDUCT_ID.md) — Standar komunitas Contributor Covenant v2.1.
- [`SECURITY_ID.md`](SECURITY_ID.md) — Pelaporan kerentanan privat lewat GitHub Security Advisories.
- [`CHANGELOG_ID.md`](CHANGELOG_ID.md) — Riwayat rilis (`v0.1.0` & roadmap `[Unreleased]`).
- **Kontak:** [admin@muaraai.com](mailto:admin@muaraai.com)
