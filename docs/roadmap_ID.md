# Cakupan Jujur v0.2, Skenario Paling Cocok & Roadmap

> Bahasa: [English](roadmap.md) | **Bahasa Indonesia**

Dokumen ini merangkum secara jujur apa yang sudah matang di **Mora v0.2.0**, kapan sebaiknya tidak memilih Mora terlebih dulu, dan daftar peningkatan prioritas pada rilis berikutnya.

---

## 1. Skenario Terbaik untuk Mora v0.2.0 Saat Ini

1. **AI Agent CLI Cepat, MCP Server, Ekstraktor JSON Ketat & Gateway Edge:**
   - Binary bundle tunggal (`mora build`) kini berukuran **`~3.74 MiB`** dengan `mora-rt` penuh (`3,917,344 B`) atau **`~1.20 MiB`** (stub `1,258,424 B` / bundle `1,258,853 B`, **`72.9%` lebih kecil** dari CLI penuh `4,645,408 B`) lewat `--slim` / `--no-default-features`, disertai cold-start MCP IDE `6.03 ms` dan Peak RSS `~6.4 MiB` (`6.94 ms` di baseline Suite 1), jauh mengungguli `bun --compile` (`109.2 MB`), Node (`~79–104 MiB` RSS), serta Python (`~14–60 MiB` RSS).
   - Validasi JSON schema ketat + retry otomatis (`llm.ask(prompt, Schema)`), SSE token streaming (`llm.stream`), konkurensi tanpa `async`/`await` (`spawn`/`join`), pool koneksi HTTP/1.1 keep-alive, `http.serve` multi-worker, SQLite WAL + store vektor `f32` tersemat (`db.*`), serta MCP server `mcp.*` memangkas drastis boilerplate (`44–92 LOC` vs `166–366 LOC`) tanpa dependensi eksternal.
2. **Binary Inferensi Tensor, Autograd & GGUF Offline (`--native`, `--gpu`):**
   - `mora build --native` mengkompilasi MLP, Transformer, loop training autograd, serta loader `F32`/`F16`/`BF16`/`Q8_0`/`Q4_0`/`Q4_K` (`Q4_K_M`)/`Q6_K` GGUF menjadi ELF mandiri **`~49.2–74 KiB`** yang hanya menautkan `libc`/`libm`/`libpthread` sistem.
   - Menambahkan `--gpu` (`auto` / `vulkan`) menurunkan subgraf terfusi `MatMul + Bias + Aktivasi` (`GPU_MATMUL_FUSED`) dan operasi tensor ke shader compute SPIR-V Vulkan 1.0 secara live (`~63.2 KiB` ELF, nol dependensi `<vulkan/vulkan.h>` lewat dynamic loading `libvulkan.so.1`, dengan fallback otomatis CPU AVX2/NEON saat `MORA_GPU=0` atau tanpa GPU), sementara `--gpu=cuda` / `--gpu=metal` / `--emit-gpu` menghasilkan kernel dan runtime CUDA C++ serta Metal.
   - Berkat GEMM *cache-blocked* multi-core `pthread` + AVX2/FMA (atau ARM NEON) serta reset Arena O(1) per iterasi, `--native` mengungguli Mojo 1.2 SIMD 1-thread, NumPy OpenBLAS, Julia cold JIT, dan PyTorch CPU pada komputasi MLP dense sambil menjaga jaminan shape compile-time (`E0301`–`E0304`).
3. **Kernel Aman-Shape yang Diekspor ke C & Python (`--shared`):**
   - Tulis kernel matriks dan Transformer dengan pengecekan dimensi di `.mr`, lalu ekspor ke `.so` + `.h` (`--shared --emit-header`) untuk dipanggil langsung dari C, Rust, atau Python `ctypes`.
4. **Alur Kerja AI-Coding-Agent-First:**
   - Referensi ringkas (`SKILL.md`), diagnostik JSON mesin (`--json`, `E0101`–`E0501`), serta server LSP 3.17 (`mora lsp`) memungkinkan coding agent menangkap bug dimensi sejak tahap `mora check` (lulus 5/5 tugas evaluasi buta).

---

## 2. Keterbatasan Jujur v0.2

- **Cakupan Komputasi GPU:** Vulkan 1.0 Compute (`--gpu=vulkan` / `--gpu=auto`) mengeksekusi kernel GPU secara live untuk `GPU_MATMUL_FUSED`, `MatMul` 2D@2D, dan operasi elemen berbentuk sama; `--gpu=cuda` dan `--gpu=metal` memancarkan source runtime `.cu` / `.mm` serta kernel `--emit-gpu` (kompilasi host membutuhkan NVIDIA `nvcc` atau Metal SDK macOS). Training multi-GPU terdistribusi dan serving LLM skala besar tetap lebih tepat di PyTorch, JAX, atau engine inferensi khusus.
- **Pemisahan Interpreter vs Native (`E0501`):** `llm.*`, `http.*`, `mcp.*`, `db.*`, `time.*`, `json.*` non-literal, `py.*`, `gguf.save`, `l2_norm`/`cosine_sim`/`topk`, `spawn`/`join`, dan `try`/`catch` berjalan di Interpreter/Bundler (`E0501` di `--vm`/`--native`), sementara `str.*`, `list[T]`, `map[K, V]`, `for-in`, `schema` penuh, `enum` (termasuk AST rekursif via `list[Self]`/`map[K, Self]`), `Option[T]`, `Result[T, E]`, `match` exhaustive, operator postfix `?`, `fs.*`, `os.{args, exit}`, `proc.run`/`ProcResult`, dan `io.{eprint, read_line}` dikompilasi langsung ke C99 mandiri lewat `--native` (`C99_SYS_RUNTIME` / `C99_OS_RUNTIME`).
- **Cakupan Orkestrasi Daemon & Sistem (Fase 4 Berjalan):** Tahap 0.1 (`map[K, V]`, `proc.run`, `os.args`/`os.exit`, byte `str`), Tahap 0.2a (`--native` C99 untuk `str.*`, `list[T]`, `for-in`, dan `schema` penuh), Tahap 0.2b (`--native` C99 untuk `map[K, V]`, `fs.*`, `os.{args, exit}`, `proc.run`, dan `io.{eprint, read_line}`), Tahap 0.2c (`--native` C99 untuk `enum`, `Option[T]`, `Result[T, E]`, `match` exhaustive, dan postfix `?`), serta Tahap 1 (`compiler/`, kompiler *self-hosting* `morac` murni `.mr` dengan bootstrap *fixed-point* 3 tahap) sudah selesai; pipe streaming/`chan[T]`/`select`/Unix socket/`http.request`/`llm.chat` dijadwalkan berikutnya.

---

## 3. Status Roadmap & Peningkatan Berikutnya

### Fase 1: AI Second Brain, First-Class MCP Server & Stdlib Produksi Agent (Selesai)
- **Selesai: Primitif MCP Server Kelas Satu (`mcp.*` & `io.*`):** Server `mcp.tool`, `mcp.serve_stdio`, dan `mcp.serve_http` bawaan (`src/mcp.rs`) dengan generasi `inputSchema` JSON otomatis dari definisi `schema` Mora, ditambah `io.read_line` dan `io.eprint`.
- **Selesai: Retrieval Vektor Top-K & Cosine Similarity:** Builtin `topk(scores, k)`, `l2_norm`, dan `cosine_sim` (`src/tensor.rs`) serta indexing tensor 1D `scores[idx]`.
- **Selesai: SQLite Tersemat & Store Vektor BLOB (`db.*`):** Database WAL `rusqlite` tersemat beserta store vektor `f32` (`db.exec`, `db.exec_params`, `db.query`, `db.query_params`, `db.put_vec`, `db.get_vec`, `db.load_vecs`, `db.vec_keys`, `db.delete_vec` di `src/db.rs`).
- **Selesai: Stdlib Teks, Direktori & Waktu Knowledge Vault:** `str.*` (`split`, `contains`, `starts_with`, `ends_with`, `lower`, `upper`, `trim`, `replace`, `slice`, `join`), `fs.{list_dir, mkdir, remove, is_dir}`, dan `time.{now_ms, sleep_ms}`.
- **Selesai: SSE Token Streaming, Keep-Alive Pool HTTP & Server Multi-Worker:** Streaming inkremental `llm.stream` (stdout + callback + `spawn`/`join` + fallback `https://`), pool soket HTTP/1.1 keep-alive klien (`MAX_IDLE_PER_HOST = 8`, `TTL 30s`), serta multi-worker `http.serve` & `mcp.serve_http` (`workers: i64` atau `MORA_HTTP_WORKERS`) dengan loop keep-alive persisten (`src/runtime.rs`, `src/interpreter.rs`).
- **Selesai: Benchmark Suite #3 (AI Second Brain + MCP Server):** Komparasi 5 bahasa / 8 target ([`examples/compare/mcp/README_ID.md`](../examples/compare/mcp/README_ID.md)) dengan cold-start `6.03 ms` dalam `92` baris kode dan paritas Top-K `100%`.

### Fase 2: GGUF K-Quant, Autograd Native & Backend GPU via Mora IR (Selesai)
- **Selesai (Sprint 1): Kernel K-Quant GGUF (`Q4_K` / `Q4_K_M` & `Q6_K`):** Dekuantisasi dan encoding *super-block* 256-elemen akurat di Rust (`src/gguf.rs`), Bytecode VM (`--vm`), dan C99 AOT kondisional (`src/codegen_native.rs`).
- **Selesai (Sprint 1): Autograd Terkompilasi (`--vm` & `--native`):** Menurunkan primitif `autograd.*` dan literal `json.parse("<lit>", f32[...])` ke Mora IR (`src/ir.rs`), Arena Planner (`src/arena_planner.rs`), Bytecode VM (`src/vm.rs`), dan `C99_AUTOGRAD_RUNTIME` kondisional (`src/codegen_native.rs`) dengan reset tape O(1) lintas epoch (`examples/train_xor.mr` konvergen identik di ketiga backend).
- **Selesai (Sprint 2): GPU Offloading (Vulkan Compute / CUDA / Metal) via Mora IR (`src/gpu.rs`):** Memfusikan subgraf `MatMul + Bias + Aktivasi` (`GpuMatmulFused`) di Mora IR, menyematkan shader compute SPIR-V 1.0 tervalidasi bersama runtime dinamis `libvulkan` tanpa header & buffer device persisten (`--gpu=vulkan` terverifikasi live di Intel HD Graphics 520 dengan paritas fallback CPU `MORA_GPU=0`), serta menghasilkan kernel & runtime CUDA (`.cu`) dan Metal (`.metal`/`.mm`) (`--gpu=cuda`, `--gpu=metal`, `--emit-gpu`).

### Fase 3: Pemisahan Runtime Ramping, Manifest Paket & LSP Lanjutan (Selesai)
- **Selesai (Sprint 1): Binary Bundle Terpisah `mora-rt` (`--slim`, `--runtime`):** Memisahkan `clap`, `lsp.rs`, `fmt.rs`, `codegen_native.rs`, `gpu.rs`, `ir.rs`, `arena_planner.rs`, dan `vm.rs` ke target opsional `src/bin/mora_rt.rs`, menghasilkan stub penuh `3,917,312 B` (~3.74 MiB, dengan TLS + SQLite) dan stub ultra-ramping `1,258,424 B` (~1.20 MiB, `73.5%` lebih kecil dari `mora` `4,751,424 B`) dengan `--no-default-features`.
- **Selesai (Sprint 1): Manajer Paket & Manifest Native (`mora.toml` / `mora.lock`):** Menambahkan `mora init`, `mora pkg {list, check, add, lock}` (parser TOML murni Rust + SHA-256 lockfile deterministik di `src/manifest.rs`), import paket bernama (`import "pkg"` / `import "pkg/sub"`) mendampingi `./path.mr`, serta resolusi entry default lewat `mora.toml`.
- **Selesai (Sprint 2): Fitur Lanjutan LSP 3.17 (`src/lsp.rs`):** Menambahkan `references`, `prepareRename`/`rename` lintas file (aman shadowing lokal + lintas workspace `fn`/`schema`), `workspace/symbol`, lompat definisi ke `import "pkg"`, *code action* quick-fix (`E0301`–`E0304`, `E0308`), dan `semanticTokens` penuh selaras [`DESIGN_ID.md`](../DESIGN_ID.md).

### Fase 4: Orkestrasi Sistem & Daemon (`v0.3` Berjalan)
Memperluas Mora dari AI agent & server MCP menjadi *toolchain* bootstrap mandiri dan orkestrator daemon/subproses:
1. **Tahap 0.1 (Selesai di `main`): Bootstrap & Primitif Inti OS (`map[K, V]`, `proc.run`, `os.*`, Byte `str`):** Menambahkan `map[K, V]` CoW terurut (kunci `str`/`i64`/`bool`, `.get`/`.has`/`.remove`/`.keys`/`.values`/`.len`, `json.parse`/`stringify`), `ProcResult` & `proc.run(cmd, args, [env])` sinkron, `os.args()` / `os.exit(code)` (tak tertangkap `try/catch`), penerusan argumen terpadu di `mora run ... -- <args>` maupun bundle, serta `str.byte_at`/`str.from_byte`.
2. **Tahap 0.2a (Selesai): AOT Native C99 untuk `str.*`, `list[T]`, `for-in` & `schema` Penuh (`src/ir.rs`, `src/codegen_native.rs`, `src/arena_planner.rs`):** Menambahkan `C99_SYS_RUNTIME` kondisional (nol overhead saat tak dipakai) meliputi `list[T]` CoW, `for item in xs`, mutasi rantai `s.items[i].field = v`, kesetaraan struktural `==`/`!=`, format tampilan identik `Value::Display`, pengurutan struct topologis, serta seluruh 12 fungsi `str.*` pada executable `--native`.
3. **Tahap 0.2b (Selesai): AOT Native C99 untuk Subset OS/Proses/Map Kompiler (`src/ir.rs`, `src/codegen_native/`, `src/arena_planner.rs`, `src/vm.rs`, `src/diagnostic.rs`):** `MoraMap` CoW terurut (kunci `str`/`i64`/`bool`, `.get`/`.has`/`.remove`/`.keys`/`.values`/`.len`, mutasi CoW wadah bersarang & schema), `C99_OS_RUNTIME` kondisional (`fs.*`, `os.{args, exit}`, `io.{eprint, read_line}`, `proc.run` POSIX + `ProcResult` dengan pipe `poll()` simultan & `env` kustom), serta penjaga `E0501` bersih di `--vm`.
4. **Tahap 0.2c (Selesai): AOT Native C99 untuk `enum` / `Option[T]` / `Result[T, E]` / `match` Exhaustive & Operator Postfix `?` (`src/parser.rs`, `src/checker/`, `src/interpreter/`, `src/bundler/`, `src/ir.rs`, `src/codegen_native/`, `src/fmt.rs`, `src/lsp/`):** Menambahkan propagasi postfix `?` lintas backend (melewati `try/catch`) dan dukungan C99 native penuh untuk enum AST rekursif (`list[Self]`/`map[K, Self]`), `Option[T]`, `Result[T, E]`, `match` exhaustive, helper CoW struktural (`mora_mark_shared_*`/`mora_eq_*`/`mora_fmt_*`), promosi `Tensor` ke `g_mora_sys_arena`, serta penolakan siklus by-value langsung dan penjaga `--vm` dengan `E0501`.
5. **Tahap 1 (Selesai): Kompiler Mora *Self-Hosting* `morac` (`compiler/`, `tests/integration.rs`):** Membangun kompiler Mora mandiri (`token.mr`, `lexer.mr`, `ast.mr`, `parser.mr`, `loader.mr`, `checker.mr`, `runtime_c.mr`, `codegen_c.mr`, `main.mr`) yang dikompilasi lewat `mora build --native` dan mereplikasi dirinya identik byte-per-byte (`stage2.c == stage3.c`) dalam bootstrap 3 tahap.
6. **Manajemen Pipe Dua Arah (`proc.spawn`):** Pipe `stdin`/`stdout` JSON-RPC non-blocking baris demi baris, terminasi (`kill`), dan batas timeout melengkapi `proc.run`.
6. **Kanal Konkurensi (`chan[T]`, `select`):** Channel komunikasi dua arah bertipe aman dan `select` multi-sumber antar task asinkron.
7. **Kontrol OS Lanjutan & Unix Socket (`os.chmod`, sinyal, `unix.*`):** Pengatur izin file, penanganan sinyal `SIGTERM`/`SIGINT`, serta socket Unix (`unix.listen` / `unix.connect`, `0600`/`0700`).
8. **Header Kustom HTTP & Klien SSE Generik (`http.request`, `http.sse`):** Pemanggilan HTTP berheader kustom (Bearer auth, verifikasi HMAC webhook) serta klien streaming SSE umum di luar `llm.stream`.
9. **Multi-Turn Tool Calling & TOML/Registry (`llm.chat`, `toml.parse`, `mora publish`):** Percakapan LLM multi-peran dengan tool calling OpenAI, parser `toml.parse` stdlib dari [`src/manifest.rs`](../src/manifest.rs), serta distribusi paket jarak jauh pada `mora pkg`.
