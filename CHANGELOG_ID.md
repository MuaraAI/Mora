# Catatan Perubahan (Changelog)

> Bahasa: [English](CHANGELOG.md) | **Bahasa Indonesia**

Seluruh perubahan penting pada **Mora (`.mr`)** dicatat di dokumen ini mengikuti format [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) dan Semantic Versioning.

---

## [Unreleased]

Rencana pengembangan berikutnya di [`docs/roadmap_ID.md`](docs/roadmap_ID.md):
- **Fase 1 — AI Second Brain, MCP Server Kelas Satu & Stdlib Produksi Agent:** `mcp.*` (`stdio` + Streamable HTTP dengan auto-generate JSON Schema dari `schema` Mora) serta `io.read_line`/`io.eprint`, `topk` / `l2_norm` / `cosine_sim`, embedded SQLite & store vektor (`db.*`), helper teks/direktori/waktu vault, SSE streaming (`llm.stream`), HTTP keep-alive connection pool, `http.serve` multi-worker, serta Benchmark Suite #3 (AI Second Brain + MCP Server).
- **Fase 2 — Backend Komputasi GPU via Mora IR:** Offloading tensor ke CUDA / Vulkan / Metal, kernel GGUF K-quant lebih luas (`Q4_K_M`, `Q6_K`), dan autograd terkompilasi native.
- **Fase 3 — Runtime Ramping & Ekosistem Paket:** Pemisahan runtime khusus `mora-rt` (`< 1 MB`), manajer paket/manifest, serta *code actions* LSP 3.17 lanjutan.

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
  - `reqwest::Client` lazy (`#[cold]`), fast path langsung `TcpStream` `TCP_NODELAY` + zero-copy `read_buf` HTTP/1.1 untuk `http://`, deserialisasi langsung `Vec<f32>`, serta dispatch CLI tanpa `clap` di `src/cli.rs` — menekan binary rilis `mora` ke **`3,148,960 B`** (`~3.00 MiB`).
- **Mora IR, Arena Memory Planner, Bytecode VM & Native C99 AOT (`src/ir.rs`, `src/arena_planner.rs`, `src/vm.rs`, `src/codegen_native.rs`):**
  - `mora ir` untuk inspeksi IR register serta rencana O(1) `ARENA_MARK`, `PROMOTE_TO_CALLER`, dan `ARENA_RESET` aman-loop.
  - Register Bytecode VM (`mora run --vm`) dan C99 AOT multi-core `pthread` (`MORA_NUM_THREADS`) *cache-blocked* AVX2/FMA & ARM NEON (`mora build --native`, `--portable`, `--emit-c`), FFI `extern fn` + `--link`, ekspor shared library C ABI (`--shared --emit-header`), `C99_GGUF_RUNTIME` kondisional, serta penolakan eksplisit `E0501`.
- **Tooling CLI, LSP 3.17, Paket Editor & Sistem Desain:**
  - Test runner `mora test`, formatter kanonik `mora fmt`, diagnostik `--json` (`E0101`–`E0501`), sensor key otomatis `--trace` (`***`), dan server `mora lsp` murni Rust (`src/lsp.rs`).
  - Paket integrasi untuk VS Code / Cursor / Windsurf (`editors/vscode/` + `package-vsix.py`), Antigravity IDE, Zed, FluxCode, Neovim, Helix, Sublime Text, dan Emacs (`editors/`), aset brand SVG Graphite & Vermilion (`assets/brand/`, [`DESIGN_ID.md`](DESIGN_ID.md)), dokumentasi lengkap dwibahasa (`docs/` + `README*.md`), Agent Skills berbahasa Inggris (`SKILL.md`, `skills/`), [`llms.txt`](llms.txt), dan suite benchmark reproduksibel (`examples/compare/` + `examples/compare/compute/`).
