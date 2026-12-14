<p align="center">
  <img src="assets/brand/mora-banner.svg" alt="Mora Programming Language" width="100%" />
</p>

# Mora (`.mr`)

> Bahasa: [English](README.md) | **Bahasa Indonesia**

Mora adalah **bahasa AI-First General-Purpose Systems, CLI/Daemon & Production Backend** dari MuaraAI (`v0.5`, Apache-2.0) untuk menulis layanan backend produksi, tool CLI, orkestrator daemon, AI agent, MCP server, dan komputasi tensor CPU/GPU dalam file `.mr`. Bahasa ini mengecek kesalahan ukuran matriks sebelum program dijalankan, menyediakan pemanggilan LLM terstruktur & tool-calling multi-turn (`schema`, `llm.ask`, `llm.chat`, `llm.stream`), blok `impl` & method pada `schema` / `enum` (`Type::fn`, `self`, `var self`, `Self`), tipe sum `enum` / `Option[T]` / `Result[T, E]` dengan `match` exhaustive serta propagasi `?`, konkurensi terstruktur (`spawn`/`join`, `chan[T]`, `select`), pipe stdio subproses (`proc.spawn`), Unix domain socket (`unix.*`), HTTP/SSE berkustomisasi header (`http.request`/`http.sse`), parser TOML (`toml.parse`), SQLite + vector store tersemat (`db.*`), MCP server (`mcp.*`), starter `mora init --template`, serta dependensi `mora.toml`/`mora.lock` (`path`, `git`, dan registry `mora publish`) langsung di inti bahasa, dilengkapi kompiler *self-hosting* `morac` 13 modul (`compiler/`), lalu mengkompilasinya menjadi bundel AST biner `mora-rt` mandiri (`1.60-4.14 MiB`) atau executable C99 native `~49 KiB` (`--native`, `pthread` POSIX & Win32 `_beginthreadex`).

> **Stabilitas Sintaks Inti (`v0.5+` -> `v1.0.0`):** Sintaks inti Mora sudah dibekukan dan berkembang secara aditif. Kode `.mr` yang ditulis hari ini tetap terkompilasi dan berjalan hingga `v1.0.0`. Lihat [Jaminan Stabilitas](docs/stability_ID.md).

## Keunggulan Utama & Platform 5 Pilar

Mora dirancang dari awal sebagai platform yang ringkas, cepat dikompilasi, dan hemat memori untuk AI, sistem, dan backend produksi:

- **Kompilasi Self-Hosting Cepat:** `mora check` memvalidasi tipe dan dimensi tensor simbolik dalam `~2.2 ms`, dan kompiler self-hosting `morac` me-rebuild dirinya secara native dalam `~10.7-12.6 s` dengan `MORA_OPT=-O0` (tanpa perlu rebuild `cargo`).
- **Binary Native Mungil, Latensi & RAM Rendah:** Executable C99 `--native` berukuran `~49.4-74 KiB` (`6.30 ms` untuk training XOR 400 langkah di C99 native), bundel `--slim` `~1.20 MiB`, dan server MCP melakukan cold start dalam `6.03 ms` dengan jejak RAM minimal.
- **Pengecekan Dimensi Tensor Simbolik Compile-Time:** Memverifikasi dimensi (`Batch`, `D`, `D * 4`, `(H * Dh) / H`, `?N`, matmul `@`) sebelum eksekusi dan langsung menolak ketidakcocokan:

```text
fn linear_relu(
    x: f32[Batch, 512],
    w: f32[512, 256],
    b: f32[256]
) -> f32[Batch, 256] {
    let hidden = x @ w + b
    return relu(hidden)
}

fn main() {
    let input = zeros(4, 512)
    let weights = rand(256, 128) // dimensi salah untuk parameter w
    let bias = zeros(256)

    let features = linear_relu(input, weights, bias)
    print(features.shape)
}
```

Menjalankan `mora check examples/shape_error_demo.mr` langsung menghentikan program pada tahap pengecekan (`~2.2 ms`):

```text
error[E0301]: dimensi tensor tidak cocok pada parameter 'w' di 'linear_relu': mengharapkan f32[512, 256], ditemukan f32[256, 128]
  --> examples/shape_error_demo.mr:15:39
   |
15 |     let features = linear_relu(input, weights, bias)
   |                                       ^^^^^^^
  help: pastikan dimensi bernilai 512 (saat ini '256')
```

Untuk alur RAG dan agent terstruktur, cukup definisikan `schema`, beri anotasi batas runtime `?N` untuk tensor dari API luar, cari konteks dengan `@`, lalu terima struct tervalidasi dalam kurang dari 20 baris (lihat [`examples/mini_rag.mr`](examples/mini_rag.mr)):

```text
schema Answer {
    text: str
    confidence: f32
}

fn top_doc(docs: list[str], vecs: f32[N, D], q: f32[D]) -> str {
    let scores = vecs @ q
    return docs[argmax(scores)]
}

fn main() {
    let docs = ["Toko buka jam 8-17", "Retur maksimal 7 hari", "Ongkir gratis di Pontianak"]
    let vecs: f32[?N, 1536] = llm.embed(docs)
    let q: f32[1536] = llm.embed_one("bisa retur barang?")
    let ctx = top_doc(docs, vecs, q)

    let ans: Answer = llm.ask("Jawab berdasarkan konteks: " + ctx, Answer)
    print(ans.text)
}
```

- **Konkurensi Terstruktur & Sintaks Inti Stabil (`v0.5+` -> `v1.0.0`):** `spawn`/`join`, `chan[T]`, `select`, `schema`, `enum`/`match`/`?`, `trait`/`impl`, generik `[T]`, `Bytes`, `Ptr`, `extern fn`, dan LIFO `defer` tanpa breaking change sebelum maupun saat `v1.0.0`.
- **Platform Modular 5 Pilar (`packages/*`):**
  1. **Mora Developer Platform:** Kompiler self-hosting `morac`, Bytecode VM, Native C99/direct AOT, LSP 3.17, `mora fmt`, `mora test`, dan `mora.toml`/`mora.lock`.
  2. **Mora AI Runtime:** `llm.*`, `autograd.*`, `gguf`, `safetensors`, plus `packages/ai/mcp` (client & server MCP stdio/HTTP) dan `packages/ai/onnxruntime` (adapter FFI `InferenceBackend`).
  3. **Mora Media Runtime:** `packages/media` (audio WAV/PCM16 + DSP, gambar BMP 24-bit + konversi tensor `f32`, `MediaTimeline` non-destruktif).
  4. **Mora Application Runtime:** `http.*`, `ws.*`, `db.*` SQLite/vektor, `crypto.*` (SHA-256/512, BLAKE2b, Ed25519), plus `packages/cli`, `packages/net/http` (Router, OpenAPI 3.1, `CookieJar`, `RetryPolicy`), `packages/net/redis`, `packages/net/postgres`, dan `packages/ui/html`.
  5. **Mora Workflow Runtime:** `packages/ai/workflow` (`WorkflowEngine` persisten atomik, enqueue idempoten, DAG `depends_on`, retry exponential backoff, crash recovery).

## Kapan Memilih Mora (dan Batasan Jujur v0.5 / v0.6-dev)

Mora (`v0.5` / `v0.6-dev`) cocok dipilih jika Anda sedang membangun:

1. **AI agent CLI, server MCP, dan AI Second Brain:** `mora build` membundel program `.mr` maupun paket `mora.toml` di atas runtime `mora-rt` menjadi executable mandiri (`~1.20 MiB` via `--slim` / `--no-default-features` atau `~3.74 MiB` dengan TLS + SQLite tersemat) lengkap dengan retry skema `llm.ask`, SSE streaming `llm.stream`, `spawn`/`join`, pool HTTP/1.1 keep-alive, `http.serve` multi-worker, SQLite + vector store (`db.*`), serta MCP server `stdio`/HTTP (`mcp.*`) (`6.03 ms` IDE cold start di Suite 3).
2. **Binary inferensi CPU/GPU offline, autograd & model GGUF terkuantisasi:** `mora build --native` mengkompilasi logika tensor, loop training autograd, dan loader GGUF (`F32`, `F16`, `BF16`, `Q8_0`, `Q4_0`, `Q4_K`/`Q4_K_M`, `Q6_K`) menjadi ELF mandiri `~49.4–74 KiB` bertenaga `pthread` multi-core serta AVX2/FMA atau ARM NEON (`6.30 ms` min untuk 400 epoch XOR di C99 native), sementara `--gpu=vulkan` menyematkan runtime GPU Vulkan 1.0 SPIR-V tanpa header (`63.2 KiB` ELF) dan `--gpu=cuda`/`--gpu=metal` menghasilkan runtime & kernel CUDA/Metal.
3. **Kernel matematika untuk dipanggil dari C atau Python:** cek dimensi matriks di `.mr`, lalu ekspor `.so` + header `.h` lewat `mora build --shared --emit-header` untuk C, Rust, atau Python `ctypes`.
4. **Proyek yang ditulis bersama AI coding agent:** spesifikasi ringkas `SKILL.md`, output diagnostik `mora check --json`, `mora fmt`, serta `mora lsp` (diagnostik, hover, definisi paket, rename lintas file, `codeAction` quick-fix, `semanticTokens`) membantu coding agent memperbaiki bug tensor sebelum kode dijalankan.

Pertimbangkan juga batasan saat ini sebelum memakai Mora di produksi:

- `--gpu` hanya jalan dengan backend native Rust; paket rilis yang default-nya morac (Linux x86_64) menolaknya dengan kode keluar 2 sampai kamu set `MORA_NATIVE_COMPILER=rust` (lihat `docs/native-compiler-defaults.md`). `--gpu=vulkan` mengeksekusi kernel SPIR-V Vulkan 1.0 secara live (dengan fallback CPU otomatis saat `MORA_GPU=0`), sedangkan `--gpu=cuda` dan `--gpu=metal` memancarkan kode `.cu`/`.mm` (kompilasi ke binary membutuhkan `nvcc` atau macOS Xcode SDK). Training multi-GPU terdistribusi dan serving GPU throughput tinggi masih lebih tepat di PyTorch, JAX, atau engine inferensi khusus.
- `list[T]`, `map[K, V]`, `for-in`, `schema` penuh, `enum` (termasuk AST rekursif via `list[Self]` / `map[K, Self]`), `Option[T]`, `Result[T, E]`, `match` exhaustive, operator postfix `?`, `str.*`, `fs.*`, `os.{args, exit, pid, chmod}`, `proc.run`/`ProcResult`, dan `io.{eprint, read_line}` sudah dikompilasi langsung lewat `--native` (`E0501` di `--vm`), sedangkan modul jaringan/agent/DB/streaming (`llm.*`, `http.*`, `mcp.*`, `db.*`, `time.*`, `json.*` non-literal, `toml.*`, `py.*`, `proc.spawn`/`ChildProc`, `chan[T]`/`select`, `os.signal_chan`, `unix.*`, `spawn`/`join`, `try/catch`) berjalan di mode Interpreter dan bundler `mora build` (`mora build` menyematkan binary AST tercek `MORA_BUNDLE_V02!` dengan checksum serta stream masking di atas `mora-rt`, sehingga eksekusi berjalan langsung tanpa parsing ulang source dan teks `.mr` mentah tidak bocor lewat `strings`, walau masking biner ini bukan DRM kriptografis; memakainya dengan `--vm`, `--native`, atau `--shared` ditolak bersih dengan kode `E0501`). Untuk program agent + komputasi campuran, `mora build --hybrid` dan `mora run --hybrid` otomatis meng-offload fungsi tensor murni ke worker C99 native lewat IPC biner tanpa `unsafe` (`MORA_HYBRID=0` untuk menonaktifkan, `MORA_HYBRID_TRACE=1` untuk melacak).
- `mora.toml` / `mora.lock` mendukung dependensi `path` lokal, dependensi `git` (`git`, `rev`, `branch`, `tag`, `subdir`, `entry`), dan dependensi `registry` jarak jauh (`version`, `registry`) lewat `mora publish` / `mora pkg add --version` (`MORA_REGISTRY_URL`, `MORA_REGISTRY_TOKEN`) lengkap dengan pinning SHA-256 di `mora.lock` serta cache lokal offline (`MORA_PKG_CACHE` / `~/.mora/pkg`, `~/.mora/git`).
- Di Windows `x86_64`, CLI dan runtime `mora.exe` berjalan native penuh, sementara kompilasi C99 `--native` / `--shared` saat ini memerlukan MinGW-w64, MSYS2, atau WSL karena kode C hasil emisi memakai `<pthread.h>` dan API POSIX untuk `os`/`proc`.

## Dibuat Menggunakan Teknologi Apa

Seluruh compiler, checker, VM, manajer paket, formatter, test runner, dan server LSP 3.17 ditulis dengan **Rust (edisi 2021)** (`src/`, 31 file sumber) serta dikompilasi dengan profil `opt-level = "z"`, fat LTO, `codegen-units = 1`, `panic = "abort"`, dan `strip = "symbols"`, menghasilkan binary penuh `mora` **`4,751,424 B`** (`~4.53 MiB`) bersama runner bundle khusus **`3,917,312 B`** (`mora-rt` dengan TLS + SQLite) dan **`1,258,424 B`** (`~1.20 MiB` `mora-rt --no-default-features` ramping) ([`Cargo.toml`](Cargo.toml)).

Hanya 6 crate dependensi langsung di [`Cargo.toml`](Cargo.toml):
- `clap` (parser argumen CLI; `mora run` dan binary bundle melewati `clap` pada jalur eksekusi cepat)
- `serde` dan `serde_json` (serialisasi JSON, output `--json`, validasi schema LLM, MCP JSON-RPC, dan framing LSP 3.17)
- `tokio` (runtime async `LocalSet` yang menggerakkan `spawn`/`join` serta `http.serve` / `mcp.serve_http` multi-worker)
- `reqwest` dengan `rustls-tls` (TLS murni Rust + connection pooling untuk `https://` tanpa ketergantungan OpenSSL; alamat `http://` memakai pool koneksi keep-alive `TcpStream` langsung)
- `rusqlite` fitur `bundled` (database WAL SQLite lokal & store BLOB vektor `f32` `db.*` tanpa perlu server database terpisah)

Dependensi eksternal opsional (hanya dipakai jika fitur dipanggil):
- Kompiler C99 (`cc`, `gcc`, atau `clang`) khusus untuk `mora build --native` dan `--shared`
- `python3` khusus jika kode memanggil `py.eval` atau `py.call`

## Arsitektur

Satu parser, resolver modul multi-file (`import "./path.mr"` dengan pemetaan lokasi `file:line`), dan type/shape checker statis melayani tiga backend eksekusi dan perkakas developer:

```text
File sumber .mr (import "./mod.mr")
  |
  v
[Frontend]         lexer.rs -> parser.rs -> module_loader.rs (peta lokasi file:line)
  |
  v
[Static Checker]   checker/ + types.rs (shape simbolik, aritmetika dim, batas ?N, E0101..E0311)
  |
  +--> [1. Interpreter & Bundler]  `mora run` / `mora build`
  |      interpreter/ + runtime.rs + autograd.rs + py_bridge.rs + gguf.rs + bundler/
  |      Seluruh fitur bahasa + Tokio LocalSet + jalur cepat HTTP/1.1 (binary ~3.15 MB)
  |
  +--> [2. Register Bytecode VM]   `mora run --vm`
  |      ir.rs -> arena_planner.rs (O(1) ARENA_MARK / RESET) -> vm.rs
  |      Eksekusi tensor, Transformer, env.*, dan loader GGUF tanpa Tokio maupun kompiler C
  |
  +--> [3. Native C99, GPU & FFI]  `mora build --native` / `--gpu` / `--shared` / `--emit-c`
  |      ir.rs -> gpu.rs -> arena_planner.rs -> codegen_native/ -> cc / Vulkan / CUDA / Metal
  |      ELF native ~49 KiB (AVX2/NEON), ELF Vulkan GPU ~63 KiB, atau .so + .h C ABI
  |
  +--> [Perkakas Developer]        `mora fmt` (fmt.rs) | `mora test` (cli.rs) | `mora lsp` (lsp/)
```

| Jalur Eksekusi | Perintah | Cocok Untuk | Fitur di Luar Cakupan |
| --- | --- | --- | --- |
| Interpreter & Bundler | `mora run`, `mora build` | AI agent, `llm.*`, `http.serve`, `autograd.*`, `py.*`, `gguf.save` | Tidak ada (bahasa penuh) |
| Bytecode VM | `mora run --vm` | Startup ringan untuk tensor, Transformer, autograd, dan GGUF tanpa `cc` | Ditolak saat kompilasi (`E0501`) |
| Native C99 & GPU AOT | `mora build --native`, `--gpu`, `--shared` | Performa CPU (`~49–74 KiB` ELF), Vulkan live GPU (`--gpu=vulkan`), `.so`/`.h` | Ditolak saat kompilasi (`E0501`) |

## Struktur Proyek

```text
Mora/
|-- src/                          Compiler Rust, runtime, VM, backend C99 AOT, dan server LSP
|   |-- lexer.rs, token.rs        Tokenizer dan daftar token bahasa
|   |-- ast.rs, parser.rs         Sintaks kurung kurawal AST dan parser recursive-descent
|   |-- span.rs, module_loader.rs Resolver `import` multi-file (`./` + paket `mora.toml`) dengan deduplikasi DFS
|   |-- manifest.rs               Parser manifest `mora.toml` murni Rust & resolver SHA-256 `mora.lock`
|   |-- types.rs, checker/        Pengecekan shape simbolik, aritmetika dim, batas ?N, dan aturan tipe statis
|   |-- diagnostic.rs             Pemformat pesan error manusia & `--json` (E0101..E0501)
|   |-- interpreter/              Evaluator AST dan koordinator Tokio LocalSet / HTTP worker
|   |-- runtime.rs                `llm.*` (incl. SSE `llm.stream`), pool keep-alive `http.*`, `json`, `env`
|   |-- db.rs, mcp.rs             SQLite WAL tersemat + vektor BLOB `f32` (`db.*`) & server MCP stdio/HTTP (`mcp.*`)
|   |-- tensor.rs, autograd.rs    Kernel tensor CPU f32, cosine/Top-K, 7 op Transformer, autograd reverse-mode
|   |-- gguf.rs, py_bridge.rs     Loader/checkpoint GGUF v2/v3 (`F32/F16/BF16/Q8_0/Q4_0/Q4_K/Q6_K`) & bridge Python
|   |-- ir.rs, arena_planner.rs   Lowering ke Mora IR (`lower_hybrid_subset`) dan manajemen memori arena O(1) aman-loop
|   |-- gpu.rs, hybrid.rs         Fusi subgraf GPU (`GPU_MATMUL_FUSED`), Vulkan SPIR-V, dan offload IPC C99 hybrid tanpa `unsafe`
|   |-- vm.rs, codegen_native/    Register Bytecode VM dan generator C99 SIMD/GPU multi-core + runtime `.c`
|   |-- bundler/, bin/mora_rt.rs  Pembungkus AST biner V2/V3 (`MORA_BUNDLE_V02!`, `--hybrid`, `--slim`) & binary runner `mora-rt`
|   `-- cli.rs, fmt.rs, lsp/      Dispatch CLI (`init`, `pkg`) tanpa `clap` di jalur cepat, formatter, LSP 3.17
|-- compiler/                     Kompiler Stage 2b *self-hosting* `morac` ditulis murni dalam Mora (13 modul `.mr` -> C99 dengan tensor, autograd, GGUF, `fmt`/`test`/`run` & `mora.toml`; bootstrap *fixed-point* 3 tahap)
|-- tests/integration.rs          51 integration test end-to-end (checker, VM, AOT, *self-hosting* `morac` Tahap 1-2b, `proc.spawn`, `chan[T]`/`select`, `os.chmod`/sinyal/`unix.*`, `http.request`/`http.sse`, `llm.chat`/`toml.parse`, `mora publish`/registry, sum type + `?`, offload hybrid, Vulkan GPU, K-quant, autograd, SQLite, MCP, `mora-rt`, paket, LSP 3.17)
|-- docs/                         Panduan dwibahasa lengkap (`*.md` EN dan `*_ID.md` ID, 9 pasang)
|-- examples/                     Program `.mr`, `tiny_llm/`, `second_brain_mcp.mr`, `streaming_agent.mr`, & `compare/`
|-- editors/                      Paket ekstensi & setup VS Code, Antigravity, Zed, FluxCode, Neovim, Helix, Sublime, Emacs
|-- packaging/                    Skrip `.deb`, Arch `pacman`, AUR `PKGBUILD`, installer Inno Setup `.iss`, templat Homebrew
|-- skills/ & SKILL.md            5 modul Agent Skills (`mora`, `mora-lang`, `mora-agents`, `mora-native`, `mora-compiler`)
|-- assets/brand/                 7 aset logo SVG resmi Graphite & Vermilion serta banner README
|-- evals/                        Tugas evaluasi coding agent buta (`tasks.md`, `tasks_ID.md`)
|-- .github/                      Workflow CI, kebijakan PR tim inti, dan workflow Release multi-platform
`-- install.sh, install.ps1       Skrip instalasi 1-perintah untuk Linux, macOS, dan Windows
```

## Pemasangan & Perintah Utama

### Installer Siap Pakai (Linux, macOS, Windows)

Di Linux dan macOS (`x86_64` dan `ARM64`):

```bash
curl -fsSL https://raw.githubusercontent.com/MuaraAI/Mora/main/install.sh | sh
```

Di Windows (`x86_64` PowerShell, otomatis menambahkan lokasi ke User `PATH`):

```powershell
irm https://raw.githubusercontent.com/MuaraAI/Mora/main/install.ps1 | iex
```

Tersedia juga installer GUI Windows (`mora-0.5.0-setup-x86_64.exe`), paket `.deb` (`amd64` atau `arm64`), paket `pacman` Arch/CachyOS (`.pkg.tar.zst`), dan arsip `.tar.gz` di halaman [GitHub Releases](https://github.com/MuaraAI/Mora/releases) (rincian lengkap di [`packaging/README_ID.md`](packaging/README_ID.md)). Catatan: arsip rilis kini ikut menyertakan `mora`, `mora-rt`, dan `mora-rt-slim`.

### Build dari Source

**Self-Hosting Zero-Rust (`morac`, Direkomendasikan):** cukup memakai kompiler C99 (`cc`/`gcc`/`clang`/`cl`) dan binary `morac` (atau `mora` Stage 0) yang sudah terpasang:

```bash
# Rebuild cepat morac tanpa Rust (~11 detik, MORA_OPT=-O0 -> ~/.mora/bin/morac)
./scripts/build-morac.sh

# Bootstrap 3-tahap deterministik fixed-point + seluruh 13 suite tes kompiler & paket
./scripts/bootstrap-morac.sh
```

**Toolchain Rust Stage 0 (Opsional - khusus runner bundel `mora-rt`, `--vm`, dan `mora lsp`):**

```bash
cargo build --release --bin mora --bin mora-rt
# Opsional runtime ramping 1.20 MiB tanpa reqwest TLS maupun rusqlite:
# cargo build --release --no-default-features --bin mora-rt
```

Alur perintah yang paling sering dipakai:

```bash
# Manifest proyek & manajer paket (mora.toml / mora.lock)
./target/release/mora init --dir ./my_app --name my_app
./target/release/mora pkg check
./target/release/mora pkg lock

# Cek tipe dan ukuran matriks tanpa mengeksekusi
./target/release/mora check examples/linear_relu.mr
./target/release/mora check examples/shape_error_demo.mr
./target/release/mora check examples/shape_error_demo.mr --json

# Jalankan lewat Interpreter atau Mora Bytecode VM (--vm)
./target/release/mora run examples/linear_relu.mr
./target/release/mora run examples/mlp_bench.mr --vm

# Training XOR offline via Autograd & uji Python bridge
./target/release/mora run examples/train_xor.mr
./target/release/mora run examples/interop_python.mr

# Demo LLM, Mini-RAG & Parallel Agents (otomatis baca examples/.env; salin examples/.env.example)
export MORA_LLM_API_KEY="api-key-anda"
export MORA_LLM_BASE_URL="https://api.openai.com/v1"
export MORA_LLM_MODEL="gpt-4o-mini"
export MORA_EMBED_MODEL="text-embedding-3-small"
./target/release/mora run examples/mini_rag.mr --trace
./target/release/mora run examples/parallel_agents.mr

# Bundel modul + runtime menjadi satu executable mandiri (otomatis pakai mora-rt / --slim)
./target/release/mora build examples/linear_relu.mr -o ./linear_relu_app
./target/release/mora build examples/linear_relu.mr -o ./linear_relu_slim --slim
./linear_relu_app

# Kompilasi C99 Auto-SIMD (--native), GPU Vulkan live (--gpu=vulkan), binary portabel, & shared library (--shared)
./target/release/mora ir examples/mlp_bench.mr --gpu=vulkan
./target/release/mora build examples/mlp_bench.mr -o ./mlp_native --native
# --gpu butuh backend Rust. Paket rilis yang default-nya morac (Linux x86_64) keluar dengan kode 2 pada --gpu; set MORA_NATIVE_COMPILER=rust.
MORA_NATIVE_COMPILER=rust ./target/release/mora build examples/mlp_bench.mr -o ./mlp_gpu --native --gpu=vulkan
./target/release/mora build examples/mlp_bench.mr -o ./mlp_portable --native --portable
./target/release/mora build examples/native_kernel.mr -o ./libkernel.so --shared --emit-header ./kernel.h
./target/release/mora build examples/linear_relu.mr -o ./linear_relu.c --emit-c
MORA_GPU_TRACE=1 ./mlp_gpu

# Inferensi GGUF terkuantisasi offline & Tiny Transformer multi-file
MORA_GGUF_PATH="./model.gguf" ./target/release/mora run examples/local_gguf_inference.mr
./target/release/mora run examples/tiny_llm/main.mr --vm
./target/release/mora build examples/tiny_llm/main.mr -o ./tiny_llm_native --native
MORA_NUM_THREADS=4 ./tiny_llm_native
./target/release/mora run examples/checkpoint_gguf.mr

# Format kode kanonik, unit test bawaan, HTTP server, dan LSP 3.17
./target/release/mora fmt examples/*.mr examples/tiny_llm/*.mr
./target/release/mora fmt --check examples/*.mr examples/tiny_llm/*.mr
./target/release/mora test examples/tests_demo.mr
./target/release/mora test examples/tests_demo.mr --json
MORA_ADDR="127.0.0.1:8080" ./target/release/mora run examples/agent_api.mr
./target/release/mora lsp
```

## Benchmark Terukur

Seluruh angka di bawah diukur di Linux `x86_64` (`Intel(R) Core(TM) i5-6300U CPU @ 2.40GHz`, 2 core / 4 thread, AVX2/FMA, GCC `16.2.1`) memakai harness C `posix_spawnp` + `wait4` (`CLOCK_MONOTONIC` dan `ru_maxrss` murni proses child). Setelah Fase 3 tuntas, pemisahan toolchain & runtime mencatat ukuran **`4,751,424 B`** (`~4.53 MiB`) untuk `mora`, **`3,917,312 B`** (`~3.74 MiB`) untuk `mora-rt` penuh, serta **`1,258,424 B`** (`~1.20 MiB`, `73.5%` lebih kecil) untuk `mora-rt --no-default-features` (`mora-rt-slim`), seluruh **80 unit test + 33 integration test** lulus dengan `cargo test --offline`, dan evaluasi buta AI coding agent lulus **5/5** tugas memakai `SKILL.md` ([`evals/tasks_ID.md`](evals/tasks_ID.md)). *(Suite 1 & 2 di bawah mempertahankan angka baseline terukur `v0.1.0`; Suite 3 serta skala Vulkan GPU di `docs/benchmarks_ID.md` berasal dari rilis berikutnya.)*

### 1. AI Agent & Hybrid Tensor-RAG (5 Bahasa / 8 Target Eksekusi)

Beban kerja: batch embedding 4 dokumen (`?N x ?D`), retrieval `vecs @ q` / `argmax`, serta 3 panggilan konkurensi `llm.ask` dengan validasi strict JSON schema `TriageAnswer` dan retry otomatis. Laporan lengkap: [examples/compare/README_ID.md](examples/compare/README_ID.md) dan [docs/benchmarks_ID.md](docs/benchmarks_ID.md).

<p align="center">
  <img src="examples/compare/benchmark.svg" alt="Benchmark AI Agent Mora vs Bun vs Go vs Rust vs Node vs Python" width="100%" />
</p>

| Target | LOC (kode / total) | Ukuran Binary / Paket | Bug Shape (`[4,512]@[256,128]`) | Offline `delay=0` (avg 5 run) | Peak RSS Max (`delay=0`) | Offline `delay=40` (avg 3 run) |
| --- | --- | --- | --- | --- | --- | --- |
| **`mora_bundle`** (`mora build`) | **44 / 50** | **3,150,929 B** (~3.00 MiB) | **Compile-time (`E0301`, `2.2 ms`)** | **6.94 ms** | 5,128 KiB | **57.24 ms** |
| **`mora_run`** (`mora run`) | **44 / 50** | CLI `mora` bersama | **Compile-time (`E0301`, `2.2 ms`)** | **7.87 ms** | 5,068 KiB | **50.03 ms** |
| `rust_release` (`tokio`+`reqwest`) | 267 / 285 | 5,097,848 B (131 crate) | Runtime (`Vec<Vec<f32>>`) | 179.71 ms | **4,808 KiB** | 219.14 ms |
| `go_release` (`net/http`) | 316 / 345 | 6,766,855 B | Panic runtime (exit `2`) | 182.23 ms | 14,416 KiB | 228.10 ms |
| `bun_compile` (`bun 1.4.5 --compile`) | 228 / 246 | 109,213,872 B (~104.2 MiB) | Runtime (exit `1`) | 207.98 ms | 31,332 KiB | 254.39 ms |
| `bun_ts` (`bun run`) | 228 / 246 | Runtime Bun 1.4.5 | Runtime (exit `1`) | 273.36 ms | 39,148 KiB | 231.92 ms |
| `node_ts` (`node v26.13.1`) | 228 / 246 | Runtime Node v26 | Runtime (exit `1`) | 311.80 ms | 104,184 KiB | 378.19 ms |
| `python` (`3.14`+`httpx`+`numpy`) | 160 / 183 | Python venv + 3 PyPI | Runtime (exit `1`) | 791.68 ms | 60,576 KiB | 858.43 ms |

> [!NOTE]
> **Keterbukaan Metodologi Suite 1:** Selisih waktu offline `delay=0` (`6.94 ms` vs `179.71 ms` pada `rust_release`) terjadi karena pengujian lokal memakai `http://127.0.0.1` polos: Mora melewati `clap` serta menunda inisialisasi TLS `reqwest` secara lazy, sedangkan baseline Rust memuat pool TLS `reqwest::Client` sejak startup. Pada skenario server upstream nyata ([`docs/benchmarks_ID.md`](docs/benchmarks_ID.md#tes-live-llm-upstream-deepseek-v41-flash--text-embedding-3-large)), latensi didominasi I/O (`11,159 ms` Mora vs `6,859 ms` Python / `6,977 ms` Node / `7,907 ms` Go / `15,631 ms` Rust).

### 2. Komputasi Tensor Lokal (`--native` vs Mojo 1.2, Julia 1.13, C99, NumPy, PyTorch CPU, `--vm`)

Beban kerja: 80 iterasi MLP 2-layer deterministik (`64x512 -> 512x512 SiLU -> 512x256 ReLU`, `~4.03 GFLOPs` `f32`) dengan pengecekan checksum numerik ketat (`~22.657`, toleransi `< 1e-2`). Laporan lengkap: [examples/compare/compute/README_ID.md](examples/compare/compute/README_ID.md) dan [docs/benchmarks_ID.md](docs/benchmarks_ID.md).

<p align="center">
  <img src="examples/compare/compute/compute_benchmark.svg" alt="Benchmark Compute Mora Native vs Mojo, Julia, C99, NumPy dan PyTorch" width="100%" />
</p>

| Target | LOC | Binary / Runtime | Bug Shape (`[64,512]@[256,256]`) | Avg Waktu (`5` run) | Peak RSS Max | Checksum |
| --- | --- | --- | --- | --- | --- | --- |
| **`mora_native_1t`** (`MORA_NUM_THREADS=1`) | **26 / 28** | **50,408 B** (~49.2 KiB ELF) | **Compile-time (`E0301`)** | **155.32 ms** | 8,564 KiB | `22.656700` |
| **`mora_native`** (`--native`) | **26 / 28** | **50,408 B** (~49.2 KiB ELF) | **Compile-time (`E0301`, `2.56 ms`)** | **175.06 ms** | 8,668 KiB | `22.656700` |
| `mojo_native` (`mojo 1.2.0` 1T SIMD) | 99 / 119 | 63,152 B + 3 `.so` Modular | Indeks pointer manual | 416.81 ms | 18,772 KiB | `22.656755` |
| `mora_vm` (`mora run --vm`, 1 run) | **26 / 28** | CLI `mora` bersama | **Compile-time (`E0301`)** | 433.72 ms | 8,596 KiB | `22.656294` |
| `numpy` (`2.5.4` OpenBLAS) | 26 / 37 | Python + OpenBLAS | Error runtime | 785.05 ms | 40,084 KiB | `22.657161` |
| `c99_o3` (`gcc 16.2.1 -O3 -march=native`) | 99 / 112 | **16,288 B** ELF | Indeks loop manual | 1,089.77 ms | **4,160 KiB** | `22.657182` |
| `julia` (`1.13.4` cold JIT, 3 run) | 31 / 39 | Julia JIT + depot | Error runtime | 3,218.25 ms | 321,308 KiB | `22.657144` |
| `pytorch_cpu` (`2.15.0+cpu`) | 27 / 38 | Python + Torch CPU | Error runtime | 3,731.35 ms | 254,612 KiB | `22.657185` |

> [!NOTE]
> **Keterbukaan Metodologi Suite 2:** `mora_native` (`175.06 ms`) memakai multi-core `pthread` + microkernel AVX2/FMA 6x16 ter-tiling, sedangkan `c99_o3` (`1,089.77 ms` loop 3-lapis naif) dan `mojo_native` (`416.81 ms` `mojo 1.2` standalone) berjalan 1 thread. Saat dikunci sama-sama 1 thread (`MORA_NUM_THREADS=1`), `mora_native_1t` (`155.32 ms`) mengungguli `mojo_native` (`416.81 ms`) sebesar 2,68x tanpa ketergantungan library `.so` eksternal Modular.

### 3. AI Second Brain + MCP Server (5 Bahasa / 8 Target Eksekusi)

Beban kerja: server MCP stdio JSON-RPC 2.0 berbasis persistensi WAL SQLite nyata + penyimpanan vektor BLOB `f32` 8-dimensi + pencarian Top-K cosine similarity (`save_note` dan `search_notes`). Skenario A mengukur cold-start MCP IDE (`initialize` + `tools/list`), sedangkan Skenario B menjalankan sesi penuh 33 pesan JSON-RPC (`20x save_note` + `10x search_notes` dengan verifikasi kesamaan Top-K ketat di setiap run). Laporan lengkap: [examples/compare/mcp/README_ID.md](examples/compare/mcp/README_ID.md) dan [docs/benchmarks_ID.md](docs/benchmarks_ID.md).

<p align="center">
  <img src="examples/compare/mcp/mcp_benchmark.svg" alt="Benchmark AI Second Brain MCP Mora vs Rust vs Go vs Bun vs Node vs Python" width="100%" />
</p>

| Target | LOC (kode / total) | Binary / Dependensi | Cold Start (`5` run) | Cold RSS Maks | Sesi 33-msg | Session RSS Maks |
| --- | --- | --- | --- | --- | --- | --- |
| **`mora_native`** (`mora build --native`) | **92 / 103** | **`1,377,712 B`** (0 paket) | **3.21 ms** | **3,452 KiB** | **5.52 ms** | 3,620 KiB |
| `rust_release` (`rusqlite`) | 343 / 366 | `1,448,888 B` (3 crate) | 3.50 ms | 3,548 KiB | 6.62 ms | **3,476 KiB** |
| **`mora_bundle`** (`mora build`) | **92 / 103** | `4,447,447 B` (0 paket) | 6.03 ms | 6,508 KiB | 24.93 ms | 7,536 KiB |
| **`mora_run`** (`mora run`) | **92 / 103** | CLI `mora` bersama | 6.89 ms | 6,556 KiB | 32.94 ms | 7,400 KiB |
| `go_release` (CGo `libsqlite3`) | 327 / 363 | `2,668,856 B` (link `.so`) | 8.80 ms | 10,728 KiB | 14.20 ms | 10,984 KiB |
| `bun_compile` (`bun:sqlite`) | 211 / 224 | `109,213,872 B` (0 paket) | 50.89 ms | 35,144 KiB | 54.51 ms | 40,776 KiB |
| `bun_ts` (`bun run`) | 211 / 224 | Runtime Bun 1.4.5 | 94.53 ms | 38,096 KiB | 69.08 ms | 43,428 KiB |
| `python` (stdlib `sqlite3`) | 166 / 190 | Runtime Python 3.14 | 113.40 ms | 14,552 KiB | 132.17 ms | 14,860 KiB |
| `node_ts` (`node:sqlite`) | 211 / 224 | Runtime Node v26 | 312.81 ms | 80,616 KiB | 327.96 ms | 82,672 KiB |

### 4. Server HTTP + SQLite CRUD Konkurensi Tinggi (4 Target)

Beban kerja: 16 worker keep-alive konkuren x 200 HTTP/1.1 request (total `3,200` request ke `GET /health`, `POST /items`, `GET /items`, `GET /items/count`) dengan persistensi SQLite WAL (`0` error di seluruh target). Harness & kode: [examples/compare/http_crud/bench_http_crud.py](examples/compare/http_crud/bench_http_crud.py) dan [examples/compare/http_crud/results.json](examples/compare/http_crud/results.json).

| Target | Binary | Cold Start | Idle RSS | Peak RSS | Req/sec | p50 (ms) | p99 (ms) | Error |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **`mora_native_lto`** (`mora build --native --lto`) | **1.18 MiB** (`1,240,368 B`) | 31.41 ms | **3,812 KiB** | 8,676 KiB | 3,719.7 | 3.401 | 14.503 | 0 |
| `go_release` (`net/http` + CGo `libsqlite3`) | 6.36 MiB (`6,673,624 B`) | 38.12 ms | 10,636 KiB | 16,780 KiB | 3,569.9 | 3.503 | 15.786 | 0 |
| `rust_release` (`TcpListener` + `rusqlite` LTO) | 1.36 MiB (`1,422,240 B`) | **10.24 ms** | 3,956 KiB | **4,576 KiB** | 4,161.6 | 3.210 | **11.289** | 0 |
| `bun_compile` (`Bun.serve` + `bun:sqlite`) | 104.15 MiB (`109,209,776 B`) | 15.22 ms | 47,364 KiB | 59,676 KiB | **4,282.7** | **3.087** | 11.634 | 0 |

## Pusat Dokumentasi

Seluruh panduan tersedia dalam Bahasa Indonesia (`*_ID.md`) dan Bahasa Inggris. File Agent Skills (`SKILL.md`, `skills/*/SKILL.md`) tetap berbahasa Inggris agar konsisten dibaca berbagai model AI.

| Panduan | Bahasa Indonesia | English | Fokus |
| --- | --- | --- | --- |
| Pusat Dokumentasi | [docs/README_ID.md](docs/README_ID.md) | [docs/README.md](docs/README.md) | Jalur baca berdasarkan peran & indeks lengkap |
| Memulai Cepat | [docs/getting-started_ID.md](docs/getting-started_ID.md) | [docs/getting-started.md](docs/getting-started.md) | Build dari source, tur 5 menit, setup `.env` |
| Panduan Bahasa | [docs/language-guide_ID.md](docs/language-guide_ID.md) | [docs/language-guide.md](docs/language-guide.md) | Sintaks `{ }`, semantik CoW, `import`, `test`, `fmt` |
| Tensor, Transformer & Autograd | [docs/tensors-and-autograd_ID.md](docs/tensors-and-autograd_ID.md) | [docs/tensors-and-autograd.md](docs/tensors-and-autograd.md) | Sistem shape, `?N`, `@`, 7 op Transformer, autograd, GGUF |
| AI Agent & Stdlib | [docs/agents-and-stdlib_ID.md](docs/agents-and-stdlib_ID.md) | [docs/agents-and-stdlib.md](docs/agents-and-stdlib.md) | `llm.*` (`llm.stream`), `mcp.*`, `db.*`, keep-alive `http.*`, `str.*`, `fs.*`, `py.*` |
| Native AOT, GPU, VM & C FFI | [docs/native-aot-and-vm_ID.md](docs/native-aot-and-vm_ID.md) | [docs/native-aot-and-vm.md](docs/native-aot-and-vm.md) | Mora IR, fusi GPU (`--gpu`), Arena Planner O(1), `--vm`, `--native`, `--shared`, `extern fn` |
| CLI, Diagnostik & LSP | [docs/cli-and-diagnostics_ID.md](docs/cli-and-diagnostics_ID.md) | [docs/cli-and-diagnostics.md](docs/cli-and-diagnostics.md) | Flag (`--gpu`, `--emit-gpu`), `--json`, `--trace`, `E0101`–`E0501`, LSP 3.17 |
| Benchmark & Metodologi | [docs/benchmarks_ID.md](docs/benchmarks_ID.md) | [docs/benchmarks.md](docs/benchmarks.md) | Laporan Suite 1 Agent, Suite 2 Compute (+ Vulkan GPU), & Suite 3 MCP Server |
| Cakupan & Roadmap | [docs/roadmap_ID.md](docs/roadmap_ID.md) | [docs/roadmap.md](docs/roadmap.md) | Fase 6-7 (`v0.5`-`v0.6`), `morac` self-hosting, dan 5 pilar runtime modular |
| Stabilitas Bahasa | [docs/stability_ID.md](docs/stability_ID.md) | [docs/stability.md](docs/stability.md) | Pembekuan sintaks inti (`v0.5+` -> `v1.0.0`) & kontrak kompatibilitas |
| Integrasi Editor | [editors/README_ID.md](editors/README_ID.md) | [editors/README.md](editors/README.md) | VS Code, Antigravity, Zed, FluxCode, Neovim, Helix, Sublime, Emacs |
| Sistem Desain Visual | [DESIGN_ID.md](DESIGN_ID.md) | [DESIGN.md](DESIGN.md) | Palet Graphite & Vermilion, token WCAG 2.1, geometri logo G1 |

## Daftar Contoh Program

| File Contoh | Yang Didemonstrasikan |
| --- | --- |
| [`examples/linear_relu.mr`](examples/linear_relu.mr) | Layer neural network dengan pengecekan shape compile-time (`f32[Batch, 512] @ f32[512, 256]`) |
| [`examples/shape_error_demo.mr`](examples/shape_error_demo.mr) | Demo mismatch dimensi `[4, 512] @ [256, 128]` yang langsung ditangkap `mora check` (`E0301`) |
| [`examples/mlp_bench.mr`](examples/mlp_bench.mr) | Loop MLP 2-layer 50 langkah untuk Mora IR, reset arena O(1), `--vm`, dan `--native` |
| [`examples/train_xor.mr`](examples/train_xor.mr) | Training MLP XOR dari nol via `autograd.reset/track/backward/grad/detach` dan `mse_loss` |
| [`examples/interop_python.mr`](examples/interop_python.mr) | Jembatan Mora <-> Python (`py.call` / `py.eval`) dengan validasi skema dan shape `?R` |
| [`examples/native_kernel.mr`](examples/native_kernel.mr) | Kernel compute native diekspor menjadi `.so` + `.h` (`--shared --emit-header`) untuk C atau `ctypes` |
| [`examples/local_gguf_inference.mr`](examples/local_gguf_inference.mr) | Inferensi lokal offline memuat bobot GGUF terkuantisasi (`F32`, `F16`, `BF16`, `Q8_0`, `Q4_0`) |
| [`examples/checkpoint_gguf.mr`](examples/checkpoint_gguf.mr) | Simpan/upsert checkpoint GGUF, `gguf.set_meta`, logging `fs.*`, dan cek ulang |
| [`examples/tiny_llm/layers.mr`](examples/tiny_llm/layers.mr) & [`main.mr`](examples/tiny_llm/main.mr) | Tiny Transformer multi-file (`causal_attention` prefill, KV-cache decode) di `--vm` dan `--native` |
| [`examples/tests_demo.mr`](examples/tests_demo.mr) | Unit test terisolasi `test "nama" { ... }` memakai `assert`, `assert_eq`, dan `assert_near` |
| [`examples/mini_rag.mr`](examples/mini_rag.mr) | Batch embedding, retrieval vektor (`vecs @ q`), dan output tervalidasi `llm.ask(..., Answer)` |
| [`examples/parallel_agents.mr`](examples/parallel_agents.mr) | 50 panggilan `llm.ask` bersamaan memakai `spawn` dan `join` |
| [`examples/agent_api.mr`](examples/agent_api.mr) | Server HTTP API (`/health`, `/ask`, `/batch`) berbasis `http.serve` |
| [`examples/second_brain_mcp.mr`](examples/second_brain_mcp.mr) | AI Second Brain + server MCP `stdio`/HTTP berbasis SQLite `db.*` & cosine `topk` |
| [`examples/streaming_agent.mr`](examples/streaming_agent.mr) | SSE token streaming (`llm.stream` stdout & callback) + `http.serve` multi-worker |
| [`examples/compare/`](examples/compare/README_ID.md), [`compute/`](examples/compare/compute/README_ID.md) & [`mcp/`](examples/compare/mcp/README_ID.md) | Harness reproduksibel untuk ketiga suite benchmark 8 target |

## Aset Logo, Berkas AI Agent & Tata Kelola

| Ikon Utama | Ikon File `.mr` | Wordmark Adaptif (Gelap / Terang) |
| --- | --- | --- |
| <img src="assets/brand/mora-mark.svg" alt="Mora Mark" height="36" /> | <img src="assets/brand/mora-file-icon.svg" alt="Mora File Icon" height="36" /> | <picture><source media="(prefers-color-scheme: dark)" srcset="assets/brand/mora-wordmark-dark.svg" /><source media="(prefers-color-scheme: light)" srcset="assets/brand/mora-wordmark-light.svg" /><img src="assets/brand/mora-wordmark-light.svg" alt="Mora Wordmark" height="32" /></picture> |
| [`mora-mark.svg`](assets/brand/mora-mark.svg) | [`mora-file-icon.svg`](assets/brand/mora-file-icon.svg) | [Seluruh 7 SVG resmi (`DESIGN_ID.md`)](DESIGN_ID.md#3-blueprint-logo-flowing-geometric-ribbon-m) |

- Berkas khusus AI coding agent: [`SKILL.md`](SKILL.md) (spesifikasi bahasa ringkas berbahasa Inggris, 234 baris), [`skills/mora/SKILL.md`](skills/mora/SKILL.md) (paket 5 modul skill lewat `npx skills add MuaraAI/Mora`), dan [`llms.txt`](llms.txt) (indeks dokumentasi & kode diagnostik).
- Tata kelola dan riwayat rilis: [`LICENSE`](LICENSE) (Apache License 2.0), [`NOTICE`](NOTICE), [`TRADEMARK.md`](TRADEMARK.md), [`CONTRIBUTING.md`](CONTRIBUTING.md), [`CODE_OF_CONDUCT_ID.md`](CODE_OF_CONDUCT_ID.md), [`SECURITY_ID.md`](SECURITY_ID.md), [`CHANGELOG_ID.md`](CHANGELOG_ID.md), dan [`docs/roadmap_ID.md`](docs/roadmap_ID.md).
- Kontak: [admin@muaraai.com](mailto:admin@muaraai.com).
- Dukungan & Donasi: [Saweria](https://saweria.co/MuaraAI) | [SociaBuzz](https://sociabuzz.com/muaraai).
