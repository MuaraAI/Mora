# Catatan Perubahan (Changelog)

> Bahasa: [English](CHANGELOG.md) | **Bahasa Indonesia**

Seluruh perubahan penting pada **Mora (`.mr`)** dicatat di dokumen ini mengikuti format [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) dan Semantic Versioning.

---

## [Unreleased]

### Direfaktor & Ditingkatkan (Audit P1.1 & P1.2: Modularisasi Inti & Bundle Binary AST)
- **Bundler Binary AST `MORA_BUNDLE_V02!` (`src/bundler/mod.rs`, `src/bundler/codec.rs`, `src/bin/mora_rt.rs`, `src/cli.rs`):** Meng-upgrade `mora build` dari trailer source JSON mentah (`MORA_BUNDLE_V01!`) ke format binary AST + metadata tipe tercek tanpa dependensi baru (`MORA_BUNDLE_V02!`) lengkap dengan string interning, checksum FNV-1a, batas kedalaman/koleksi decoder, serta stream masking agar binary melewati fase lex/parse/check saat startup dan teks source `.mr` mentah tidak bocor lewat `strings` (kompatibilitas baca `MORA_BUNDLE_V01!` tetap terjaga).
- **Modularisasi 4 Modul Inti & Ekstraksi File C99 (`src/codegen_native/`, `src/checker/`, `src/lsp/`, `src/interpreter/`):** Memecah 4 file besar menjadi submodul terstruktur serta mengekstrak 5 template runtime C99 ke file `.c` terpisah di `src/codegen_native/runtime/` via `include_str!()`.

### Diperbaiki & Diperkeras (Audit P0 Hardening, CI & Keterbukaan Dokumentasi)
- **Nol `.unwrap()` Produksi & `RuntimeError` Ramping (`src/diagnostic.rs`, `src/gguf.rs`, `src/bundler.rs`, `src/checker.rs`, `src/db.rs`, `src/interpreter.rs`, `src/lexer.rs`, `src/lsp.rs`, `src/module_loader.rs`, `src/vm.rs`):** Mengubah `RuntimeError::{span, help}` menjadi `Option<Box<...>>`, mengubah `write_gguf_v3` agar mengembalikan `Result`, dan membersihkan seluruh `.unwrap()` di jalur produksi.
- **Nol Warning `clippy` & Unit Test Lokal `ir.rs` (`src/ir.rs`, `src/*.rs`, `tests/integration.rs`):** Membersihkan seluruh error/warning `cargo clippy --all-targets` dan `--no-default-features --bin mora-rt` (`-D warnings` bersih) serta menambahkan 3 unit test lokal di `src/ir.rs`.
- **CI Lintas OS & Keterbukaan Dokumentasi (`.github/workflows/ci.yml`, `README.md`, `README_ID.md`, `docs/benchmarks*.md`, `docs/agents-and-stdlib*.md`):** Menambahkan gate `clippy -- -D warnings`, build slim `--no-default-features --bin mora-rt`, serta matriks build `macos-latest` / `windows-latest` di CI; memperbarui batasan `v0.2`, memperjelas cakupan dependensi lokal `path` `mora.toml`, menambahkan peringatan keamanan RCE untuk `py.eval`, dan memperjelas metodologi benchmark Suite 1 & Suite 2.

### Ditambahkan (Fase 4 Tahap 0.2b: AOT Native C99 untuk `map[K, V]`, `fs.*`, `os.*`, `proc.run`, & `io.*`)
- **Ekstensi IR, Arena & Penjaga `--vm` (`src/ir.rs`, `src/arena_planner.rs`, `src/gpu.rs`, `src/vm.rs`, `src/diagnostic.rs`):** Menambahkan `IrType::{Map, ProcResult}`, `IrLValueStep::MapIndex`, `FsOpKind`, instruksi `MapNew`/`MapLen`/`MapGet`/`MapGetOr`/`MapHas`/`MapSet`/`MapRemove`/`MapKeys`/`MapValues`/`FsOp`/`OsArgs`/`OsExit`/`ProcRun`/`Eprint`/`IoReadLine`, lowering `MapLit`/`MapIndex` dan `schema_is_native` rekursif, pelacakan arena untuk `Map`/`ProcResult` serta alokasi `FsOp`/`IoReadLine`/`ProcRun`, dan pemetaan `"native"` -> `E0501` pada `--vm`.
- **`MoraMap` & `C99_OS_RUNTIME` Kondisional (`src/codegen_native.rs`):** Menambahkan `MoraMap` CoW terurut berbasis binary-search (kunci `str`/`i64`/`bool`, pembersihan `mora_sys_free`, helper `mora_eq_*`/`mora_fmt_*`/`mora_mark_shared_*` di `MapKeys`/`MapValues`/mutasi bersarang), `C99_OS_RUNTIME` kondisional (nol overhead bagi program numerik/non-OS; memakai `int main(int argc, char **argv)` hanya saat `program_uses_os` aktif), primitif POSIX `fs.*`, `os.{args, exit}`, `io.{eprint, read_line}`, serta `proc.run` berbasis `fork`/`execvp` + pipe `poll()` simultan yang mengembalikan `MoraProcResult`.

### Ditambahkan (Fase 4 Tahap 0.2a: AOT Native C99 untuk `str.*`, `list[T]`, `for-in` & `schema` Penuh)
- **Ekstensi IR & Arena (`src/ir.rs`, `src/arena_planner.rs`, `src/gpu.rs`, `src/vm.rs`):** Menambahkan `IrType::List`, rantai mutasi `IrLValueStep`, `StrOpKind`, instruksi `ListNew`/`ListLen`/`ListGet`/`ListSet`/`ListPush`/`ListAppend`/`ShapeToList`/`StrOp`, validasi rekursif `schema_is_native`, disambiguasi `reg_is_shape_list` dengan koersi `ShapeToList`, `Stmt::ForIn`, `append`, dan ke-12 fungsi `str.*` dengan tetap menjaga `--vm` dan IR `ShapeList` lama tetap bersih.
- **`C99_SYS_RUNTIME` Kondisional (`src/codegen_native.rs`):** Hanya dipancarkan bila `program_uses_sys` aktif (nol overhead untuk program tensor/GGUF/GPU murni), menyediakan `g_mora_sys_arena` + kloning CoW `MoraList` terpantau (`mora_sys_free`), pengurutan topologis typedef struct, helper mangled `mora_mark_shared_*` / `mora_eq_*` / `mora_fmt_*` (identik `Value::Display`), mutasi berantai `lvalue_target_c_expr`, parsing `int`/`float` ketat, dan paritas C99 penuh untuk seluruh 12 primitif `str.*`.

### Ditambahkan (Fase 4 Tahap 0.1: Bootstrap & Primitif Inti OS)
- **Tipe Terurut CoW `map[K, V]` (`src/ast.rs`, `src/types.rs`, `src/value.rs`, `src/parser.rs`, `src/checker.rs`, `src/interpreter.rs`, `src/runtime.rs`, `src/fmt.rs`):** Menambahkan tipe `map[K, V]` kelas satu (`K` di `str`, `i64`, `bool`) berbasis `Rc<BTreeMap<MapKey, Value>>` Copy-on-Write, sintaks literal `{ k: v }`, pengecekan anotasi untuk `{}` kosong, baca/tulis `m[k]`, `.get(k, default)`, `.has(k)`, `.remove(k)` (mewajibkan `var` / `E0308`), `.keys()`, `.values()`, `.len()`/`len(m)`, `json.parse(raw, map[str, V])` / `json.stringify`, serta pemformatan kanonik `mora fmt`.
- **Eksekusi Subproses, Penerusan Argumen CLI & Byte String (`src/interpreter.rs`, `src/bundler.rs`, `src/cli.rs`, `src/bin/mora_rt.rs`, `src/diagnostic.rs`, `src/lsp.rs`):** Menambahkan tipe `ProcResult` (`.status`, `.stdout`, `.stderr`), `proc.run(cmd, args, [env: map[str, str]]) -> ProcResult` sinkron, `os.args() -> list[str]`, `os.exit(code: i64)` tanpa tertangkap `try/catch`, penerusan argumen terpadu di `mora run ... -- <args...>` & `mora-rt` via `split_bundled_runtime_args`, `str.byte_at(text, idx) -> i64`, `str.from_byte(b: 0..=127) -> str`, penjaga `E0501` di `--vm`/`--native`, serta dukungan hover/completion/semantic-token LSP penuh.

Rencana pengembangan berikutnya di [`docs/roadmap_ID.md`](docs/roadmap_ID.md):
- **Fase 4 (`v0.3` Lanjutan):** Pipe stdio dua arah `proc.*`, konkurensi `chan[T]`/`select`, `os.chmod`/sinyal OS & Unix domain socket (`unix.listen`/`unix.connect`), `http.request` berheader kustom + klien generik `http.sse`, `llm.chat(messages, tools)` multi-turn, `toml.parse` stdlib, serta distribusi registry paket jarak jauh.

---

## [0.2.0] - 2026-12-01

### Ditambahkan (Fase 3 Sprint 2: Fitur Lanjutan LSP 3.17)
- **Penemuan Workspace & Operasi Simbol Lintas File (`src/lsp.rs`):** Menambahkan pemindaian `workspaceFolders` / `rootUri` dan graf paket `mora.toml` untuk mendukung lompat definisi ke `import "pkg"`, `textDocument/references`, `workspace/symbol`, `textDocument/prepareRename`, dan `textDocument/rename` lintas file berbasis ruang lingkup leksikal AST (aman terhadap *shadowing* lokal dan menolak keyword/builtin dengan `-32602`), serta melengkapi completion `argmax`/`l2_norm`/`cosine_sim`/`topk`/`sum`/`mean`/`len` dan namespace `mcp`/`db`/`str`/`time`/`io`.
- **Code Actions Quick-Fix (`src/lsp.rs`):** Mengimplementasikan `textDocument/codeAction` (`quickfix`) yang menghasilkan `WorkspaceEdit` valid untuk `E0301` (`transpose(...)` / dimensi literal), `E0302` (`transpose(...)` / dimensi konstruktor), `E0303` (menyamakan dimensi simbolik di signature fungsi), `E0304` (anotasi shape eksplisit `f32[...]`), dan `E0308` (`let` -> `var`).
- **Semantic Tokens (`src/lsp.rs`):** Mengimplementasikan `textDocument/semanticTokens/full` untuk komentar, cakupan AST, dimensi tensor `Batch`/`?N`, sorotan operator `@`, schema/field, parameter/variabel lokal, dan namespace/builtin selaras [`DESIGN_ID.md`](DESIGN_ID.md).

### Ditambahkan (Fase 3 Sprint 1: Pemisahan Runtime Ramping `mora-rt` & Manajer Paket Native)
- **Binary Runtime Khusus `mora-rt` (`Cargo.toml`, `src/bin/mora_rt.rs`, `src/lib.rs`, `src/db.rs`, `src/runtime.rs`):** Menambahkan feature flag `cli = ["dep:clap"]`, `tls = ["dep:reqwest"]`, dan `sqlite = ["dep:rusqlite"]` di `Cargo.toml` tanpa satu pun crate baru (`Cargo.lock` tidak berubah). Binary `mora-rt` menanggalkan `clap`, `lsp`, `fmt`, `codegen_native`, `gpu`, `ir`, `arena_planner`, dan `vm` (serta stub bersih saat tanpa `sqlite` / `tls`), menghasilkan ukuran `3,917,344 B` (`mora-rt` default) dan `1,258,424 B` (`~1.20 MiB`, `72.9%` lebih kecil dari `mora` `4,645,408 B`) dengan `--no-default-features` (`mora-rt-slim`). Bundel `examples/linear_relu.mr` dengan `mora-rt` ramping menghasilkan executable mandiri `1,258,853 B`.
- **Pemilihan Runtime Cerdas (`src/bundler.rs`, `src/cli.rs`):** Menambahkan `BundleOptions` (`--slim`, `--runtime <bin>`, `MORA_RT_BIN`), deteksi kebutuhan AST (`program_uses_db`, `program_uses_https_literal`), dan pencarian `mora-rt-slim` / `mora-rt` di direktori yang sama dengan fallback mulus ke `mora`.
- **Manajer Paket Native & Lockfile (`src/manifest.rs`, `src/module_loader.rs`, `src/cli.rs`):** Menambahkan parser/serializer `mora.toml` murni Rust, generator checksum SHA-256 `mora.lock`, resolusi impor paket (`import "pkg"` dan `import "pkg/sub"`), perintah `mora init`, `mora pkg <list|check|add|lock>`, serta fallback otomatis ke `[package] entry` pada `mora.toml` saat `[file.mr]` tidak ditulis di `check`, `run`, `build`, dan `ir`.

### Ditambahkan (Fase 2 Sprint 2: Backend Komputasi GPU via Mora IR)
- **Fusi Subgraf GPU & Modul Kernel (`src/gpu.rs`, `src/ir.rs`, `src/arena_planner.rs`, `src/vm.rs`):** Menambahkan `IrInstr::GpuMatmulFused`, `GpuActivation` (`none|relu|silu|tanh|sigmoid`), `GpuTarget` (`none|auto|vulkan|cuda|metal`), serta `plan_gpu_offload` yang memfusikan urutan `MatMul` 2D@2D + bias 1D opsional + aktivasi di Mora IR sembari menjaga verifikasi shape statis dan lifetime memori Arena O(1) (ketika autograd nonaktif), lengkap dengan eksekusi VM untuk `GpuMatmulFused`.
- **Runtime Vulkan 1.0 Live Tanpa Header (`src/gpu.rs`, `src/codegen_native.rs`):** Menyematkan shader compute SPIR-V 1.0 tervalidasi `spirv-val` (`matmul_fused` tile 16x16 shared-memory dan `elem_bin` 256-thread) beserta runtime C99 mandiri yang memuat `libvulkan.so.1` / `libvulkan.1.dylib` via `dlopen` dengan buffer device *persistently mapped*, nol overhead saat `--gpu` tidak dipakai, dan kontrol runtime `MORA_GPU=0`, `MORA_GPU_TRACE=1`, serta `MORA_GPU_MIN_OPS`. Terverifikasi live di `Intel(R) HD Graphics 520 (SKL GT2)` pada `mlp_compute.mr` (`160` dispatch, paritas persis `checksum=22.6567`), `512x512`, dan `1024x1024` GEMM.
- **Emitter CUDA & Metal serta Integrasi CLI (`src/cli.rs`, `src/gpu.rs`):** Menambahkan `--gpu [auto|vulkan|cuda|metal|none]` dan `--emit-gpu <path>` di `mora build` serta `--gpu` di `mora ir`, menghasilkan runtime dan kernel CUDA C++ (`.cu`) maupun Metal Shading Language (`.metal`/`.mm`) beserta `GpuPlanStats`.

### Ditambahkan (Fase 2 Sprint 1: Kernel GGUF K-Quant & Autograd Native/VM)
- **Codec GGUF K-Quant (`src/gguf.rs`, `src/codegen_native.rs`):** Penambahan codec *super-block* 256-elemen akurat untuk `Q4_K` (`Q4_K_M` / `Q4_K_S`, tipe GGML `12`, 144 byte/blok) dan `Q6_K` (tipe GGML `14`, 210 byte/blok) di `gguf.save` (Interpreter) serta `gguf.load` pada Interpreter, Bytecode VM (`--vm`), dan C99 AOT (`--native`).
- **Kompilasi Autograd Native & VM (`src/ir.rs`, `src/arena_planner.rs`, `src/vm.rs`, `src/codegen_native.rs`):** Lowering `TensorConst` untuk literal konstanta `json.parse("<lit>", f32[...])` serta menurunkan `autograd.reset`, `track`, `detach`, `backward`, dan `grad` ke IR, Bytecode VM, dan `C99_AUTOGRAD_RUNTIME` kondisional di seluruh 19 operasi terdiferensialkan tanpa overhead maupun perubahan C ABI untuk build non-autograd (`examples/train_xor.mr` konvergen identik dalam `6.30 ms` di C99 native).
- **Cache Thread Multi-Core (`src/codegen_native.rs`):** Menjaga pengecekan thread `mora_matmul_tensor` di belakang ambang `m >= 16 && work >= 262144` serta men-cache `sysconf(_SC_NPROCESSORS_ONLN)` sekali lewat `pthread_once`, menghilangkan overhead syscall per pemanggilan matmul kecil.

### Ditambahkan (Fase 1: AI Second Brain, First-Class MCP Server & Stdlib Produksi)
- **Server MCP Kelas Satu (`src/mcp.rs`, `E0410`):** Builtin `mcp.tool(nama, deskripsi, handler)`, `mcp.serve_stdio(nama, ver)` (NDJSON + fallback `Content-Length`), dan `mcp.serve_http(addr, nama, ver, [workers])` (`GET /health`, `POST /mcp`, keep-alive + opsi multi-worker) dengan `inputSchema` JSON otomatis dari `schema` Mora.
- **SQLite Tersemat & Store Vektor BLOB (`src/db.rs`, `E0409`):** Bundled `rusqlite 0.33.0` (mode `:memory:` & WAL file) lewat `db.exec`, `db.exec_params`, `db.query`, `db.query_params`, `db.put_vec`, `db.get_vec`, `db.load_vecs`, `db.vec_keys`, dan `db.delete_vec`.
- **Retrieval Vektor & Indexing 1D (`src/tensor.rs`):** Builtin `l2_norm`, `cosine_sim` (1D/1D, `[N, D]`/`[D]`, `[M, D]`/`[N, D]`, aman zero-norm), `topk(scores, k) -> list[i64]`, serta indexing `scores[idx] -> f32`.
- **Stdlib String Vault, Direktori, Waktu & IO:** Tambahan `str.{split, contains, starts_with, ends_with, lower, upper, trim, replace, slice, join}`, `fs.{list_dir, mkdir, remove, is_dir}`, `time.{now_ms, sleep_ms}`, dan `io.{eprint, read_line}`.
- **SSE Token Streaming, Keep-Alive Pool & Multi-Worker HTTP (`src/runtime.rs`, `src/interpreter.rs`):** Streaming inkremental `llm.stream(prompt, [on_chunk_fn])` (mendukung `try/catch` & `spawn`/`join`), pool keep-alive HTTP/1.1 klien (`MAX_IDLE_PER_HOST = 8`, `TTL 30s`, auto-retry soket basi), loop keep-alive server persisten (`timeout=30, max=1000`), serta scaling multi-worker (`workers: i64` atau `MORA_HTTP_WORKERS`) pada `http.serve` & `mcp.serve_http`.
- **Benchmark Suite #3 & Contoh Program:** Menambahkan `examples/second_brain_mcp.mr`, `examples/streaming_agent.mr`, dan benchmark MCP stdio 8-target reproduksibel di `examples/compare/mcp/` (`mora_bundle`: cold start `6.03 ms`, `92` baris kode, `0` paket luar).

---

## [0.1.0] - 2026-11-30

### Ditambahkan
- **Bahasa Inti & Sistem Tipe Shape Statis (`src/checker.rs`, `src/module_loader.rs`):**
  - Sintaks `{ }` bersih tanpa titik koma, semantik nilai *Copy-on-Write* `let`/`var`, `schema`, `fn`, `extern fn`, `try/catch`, serta blok `test "nama" { ... }` dengan `assert`, `assert_eq`, dan `assert_near`.
  - Modul multi-file `import "./path.mr"` dengan deduplikasi *diamond* DFS post-order, deteksi siklus/path hilang (`E0204`), dan pemetaan baris asli `file:line:col` (`src/span.rs`).
  - Pengecekan dimensi tensor saat compile (`f32[Batch, D]`, dimensi literal, broadcasting ala NumPy, kecocokan `@` lewat `E0301`–`E0303`) dan validasi batas dinamis `?N` wajib (`E0304`, `E0305`, `E0402`).
- **Tensor, 7 Primitif Transformer, Autograd & GGUF Lokal:**
  - Helper tensor, aktivasi, reduksi, dan fungsi loss (`zeros`, `ones`, `rand`, `transpose`, `relu`, `exp`, `log`, `sigmoid`, `silu`, `tanh`, `softmax`, `argmax`, `sum`, `mean`, `mse_loss`, `cross_entropy`).
  - Primitif Transformer end-to-end di Interpreter, `--vm`, & `--native`: `silu`, `rmsnorm`, `embed`, `rope` (*split-half*), `cache_write`, `kv_attention`, dan `causal_attention`.
  - Autograd *reverse-mode* (`autograd.reset`, `track`, `detach`, `backward`, `grad`).
  - Loader bobot GGUF v2/v3 offline (`gguf.meta`, `gguf.load` untuk `F32`, `F16`, `BF16`, `Q8_0`, `Q4_0`) di Interpreter, `--vm`, & `--native`, ditambah `gguf.tensors`, `gguf.set_meta`, serta checkpoint upsert `gguf.save` di Interpreter.
- **Primitif AI Agent, Konkurensi, HTTP & Python Bridge (`src/runtime.rs`, `src/interpreter.rs`, `src/py_bridge.rs`):**
  - `llm.ask(prompt, Schema)` tervalidasi ketat dengan auto-retry (`MORA_LLM_MAX_RETRIES`), `llm.embed` / `llm.embed_one`, konkurensi `spawn`/`join` di atas Tokio `LocalSet`, server `http.serve` (`Request`/`Response`, `http.text`/`json`/`response`), client `http.get`/`post`/`get_json`, `json`, `env`, `fs`, dan `py.eval` / `py.call` terisolasi.
  - `reqwest::Client` lazy (`#[cold]`), fast path langsung `TcpStream` `TCP_NODELAY` + zero-copy `read_buf` HTTP/1.1 untuk `http://`, deserialisasi langsung `Vec<f32>`, serta dispatch CLI tanpa `clap` di `src/cli.rs`, menekan binary rilis `mora` ke **`3,148,960 B`** (`~3.00 MiB`).
- **Mora IR, Arena Memory Planner, Bytecode VM & Native C99 AOT (`src/ir.rs`, `src/arena_planner.rs`, `src/vm.rs`, `src/codegen_native.rs`):**
  - `mora ir` untuk inspeksi IR register serta rencana O(1) `ARENA_MARK`, `PROMOTE_TO_CALLER`, dan `ARENA_RESET` aman-loop.
  - Register Bytecode VM (`mora run --vm`) dan C99 AOT multi-core `pthread` (`MORA_NUM_THREADS`) *cache-blocked* AVX2/FMA & ARM NEON (`mora build --native`, `--portable`, `--emit-c`), FFI `extern fn` + `--link`, ekspor shared library C ABI (`--shared --emit-header`), `C99_GGUF_RUNTIME` kondisional, serta penolakan eksplisit `E0501`.
- **Tooling CLI, LSP 3.17, Paket Editor & Sistem Desain:**
  - Test runner `mora test`, formatter kanonik `mora fmt`, diagnostik `--json` (`E0101`–`E0501`), sensor key otomatis `--trace` (`***`), dan server `mora lsp` murni Rust (`src/lsp.rs`).
  - Paket integrasi untuk VS Code / Cursor / Windsurf (`editors/vscode/` + `package-vsix.py`), Antigravity IDE, Zed, FluxCode, Neovim, Helix, Sublime Text, dan Emacs (`editors/`), aset brand SVG Graphite & Vermilion (`assets/brand/`, [`DESIGN_ID.md`](DESIGN_ID.md)), dokumentasi lengkap dwibahasa (`docs/` + `README*.md`), Agent Skills berbahasa Inggris (`SKILL.md`, `skills/`), [`llms.txt`](llms.txt), dan suite benchmark reproduksibel (`examples/compare/` + `examples/compare/compute/`).
