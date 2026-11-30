# Cakupan Jujur v0.1, Skenario Paling Cocok & Roadmap

> Bahasa: [English](roadmap.md) | **Bahasa Indonesia**

Dokumen ini merangkum secara jujur apa yang sudah matang di **Mora v0.1.0**, kapan sebaiknya tidak memilih Mora terlebih dulu, dan daftar peningkatan prioritas pada rilis berikutnya.

---

## 1. Skenario Terbaik untuk Mora v0.1.0 Saat Ini

1. **AI Agent CLI Cepat, MCP Server, Ekstraktor JSON Ketat & Gateway Edge:**
   - Binary bundle tunggal (`mora build`) berukuran **`~4.24 MiB`** (`4,447,447 B` di Suite 3 lengkap dengan SQLite bawaan) dengan cold-start MCP IDE `6.03 ms` dan Peak RSS `~6.4 MiB` (`6.94 ms` di baseline Suite 1), jauh mengungguli `bun --compile` (`109.2 MB`), Node (`~79–104 MiB` RSS), serta Python (`~14–60 MiB` RSS).
   - Validasi JSON schema ketat + retry otomatis (`llm.ask(prompt, Schema)`), SSE token streaming (`llm.stream`), konkurensi tanpa `async`/`await` (`spawn`/`join`), pool koneksi HTTP/1.1 keep-alive, `http.serve` multi-worker, SQLite WAL + store vektor `f32` tersemat (`db.*`), serta MCP server `mcp.*` memangkas drastis boilerplate (`44–92 LOC` vs `166–366 LOC`) tanpa dependensi eksternal.
2. **Binary Inferensi Tensor, Autograd & GGUF Offline (`--native`):**
   - `mora build --native` mengkompilasi MLP, Transformer, loop training autograd, serta loader `F32`/`F16`/`BF16`/`Q8_0`/`Q4_0`/`Q4_K` (`Q4_K_M`)/`Q6_K` GGUF menjadi ELF mandiri **`~49.2–74 KiB`** yang hanya menautkan `libc`/`libm`/`libpthread` sistem.
   - Berkat GEMM *cache-blocked* multi-core `pthread` + AVX2/FMA (atau ARM NEON) serta reset Arena O(1) per iterasi, `--native` mengungguli Mojo 1.2 SIMD 1-thread, NumPy OpenBLAS, Julia cold JIT, dan PyTorch CPU pada komputasi MLP dense sambil menjaga jaminan shape compile-time (`E0301`–`E0304`).
3. **Kernel Aman-Shape yang Diekspor ke C & Python (`--shared`):**
   - Tulis kernel matriks dan Transformer dengan pengecekan dimensi di `.mr`, lalu ekspor ke `.so` + `.h` (`--shared --emit-header`) untuk dipanggil langsung dari C, Rust, atau Python `ctypes`.
4. **Alur Kerja AI-Coding-Agent-First:**
   - Referensi ringkas (`SKILL.md`), diagnostik JSON mesin (`--json`, `E0101`–`E0501`), serta server LSP 3.17 (`mora lsp`) memungkinkan coding agent menangkap bug dimensi sejak tahap `mora check` (lulus 5/5 tugas evaluasi buta).

---

## 2. Keterbatasan Jujur v0.1

- **Eksekusi masih CPU-only:** Belum tersedia backend GPU CUDA, Vulkan, maupun Metal. Training model skala besar atau serving GPU throughput tinggi masih lebih tepat dijalankan di PyTorch, JAX, CUDA, atau engine GPU khusus sampai Fase 2 Sprint 2 GPU offloading hadir.
- **Pemisahan Interpreter vs Native (`E0501`):** `llm.*`, `http.*`, `mcp.*`, `db.*`, `str.*`, `fs.*`, `time.*`, `io.*`, `json.*` non-literal, `py.*`, `gguf.save`, `l2_norm`/`cosine_sim`/`topk`, `spawn`/`join`, `try`/`catch`, dan `list[T]` berjalan di Interpreter/Bundler; memakainya di `--vm` atau `--native` ditolak eksplisit saat lowering IR dengan `E0501`.
- **Sisa pekerjaan ekosistem & pemaketan:** Walaupun SQLite tersemat (`db.*`), MCP server kelas satu (`mcp.*`), SSE streaming (`llm.stream`), pool keep-alive HTTP, `http.serve` multi-worker, codec GGUF K-Quant (`Q4_K_M`, `Q6_K`), dan autograd terkompilasi (`--vm` & `--native`) sudah hadir, Mora belum memiliki GPU offloading, package manager (`mora.toml`), maupun binary runtime ramping `< 1 MB` `mora-rt` (dijadwalkan pada Fase 2 Sprint 2 dan Fase 3).

---

## 3. Status Roadmap & Peningkatan Berikutnya

### Fase 1: AI Second Brain, First-Class MCP Server & Stdlib Produksi Agent (Selesai)
- **Selesai: Primitif MCP Server Kelas Satu (`mcp.*` & `io.*`):** Server `mcp.tool`, `mcp.serve_stdio`, dan `mcp.serve_http` bawaan (`src/mcp.rs`) dengan generasi `inputSchema` JSON otomatis dari definisi `schema` Mora, ditambah `io.read_line` dan `io.eprint`.
- **Selesai: Retrieval Vektor Top-K & Cosine Similarity:** Builtin `topk(scores, k)`, `l2_norm`, dan `cosine_sim` (`src/tensor.rs`) serta indexing tensor 1D `scores[idx]`.
- **Selesai: SQLite Tersemat & Store Vektor BLOB (`db.*`):** Database WAL `rusqlite` tersemat beserta store vektor `f32` (`db.exec`, `db.exec_params`, `db.query`, `db.query_params`, `db.put_vec`, `db.get_vec`, `db.load_vecs`, `db.vec_keys`, `db.delete_vec` di `src/db.rs`).
- **Selesai: Stdlib Teks, Direktori & Waktu Knowledge Vault:** `str.*` (`split`, `contains`, `starts_with`, `ends_with`, `lower`, `upper`, `trim`, `replace`, `slice`, `join`), `fs.{list_dir, mkdir, remove, is_dir}`, dan `time.{now_ms, sleep_ms}`.
- **Selesai: SSE Token Streaming, Keep-Alive Pool HTTP & Server Multi-Worker:** Streaming inkremental `llm.stream` (stdout + callback + `spawn`/`join` + fallback `https://`), pool soket HTTP/1.1 keep-alive klien (`MAX_IDLE_PER_HOST = 8`, `TTL 30s`), serta multi-worker `http.serve` & `mcp.serve_http` (`workers: i64` atau `MORA_HTTP_WORKERS`) dengan loop keep-alive persisten (`src/runtime.rs`, `src/interpreter.rs`).
- **Selesai: Benchmark Suite #3 (AI Second Brain + MCP Server):** Komparasi 5 bahasa / 8 target ([`examples/compare/mcp/README_ID.md`](../examples/compare/mcp/README_ID.md)) dengan cold-start `6.03 ms` dalam `92` baris kode dan paritas Top-K `100%`.

### Fase 2: GGUF K-Quant, Autograd Native & Backend GPU via Mora IR
- **Selesai (Sprint 1): Kernel K-Quant GGUF (`Q4_K` / `Q4_K_M` & `Q6_K`):** Dekuantisasi dan encoding *super-block* 256-elemen akurat di Rust (`src/gguf.rs`), Bytecode VM (`--vm`), dan C99 AOT kondisional (`src/codegen_native.rs`).
- **Selesai (Sprint 1): Autograd Terkompilasi (`--vm` & `--native`):** Menurunkan primitif `autograd.*` dan literal `json.parse("<lit>", f32[...])` ke Mora IR (`src/ir.rs`), Arena Planner (`src/arena_planner.rs`), Bytecode VM (`src/vm.rs`), dan `C99_AUTOGRAD_RUNTIME` kondisional (`src/codegen_native.rs`) dengan reset tape O(1) lintas epoch (`examples/train_xor.mr` konvergen identik di ketiga backend).
- **Berikutnya (Sprint 2): GPU Offloading (Vulkan Compute / CUDA / Metal):** Lowering subgraf tensor Mora IR ke kernel GPU sembari mempertahankan verifikasi shape compile-time dan lifetime memori host/device.

### Fase 3: Pemisahan Runtime Ramping & Ekosistem Paket
- **Binary Runtime Khusus `mora-rt` (`< 1 MB`):** Memisahkan `clap`, `lsp.rs`, `fmt.rs`, dan `codegen_native.rs` dari bundle executable (`mora build`) agar binary agent maupun MCP server menyusut di bawah `1 MB`.
- **Manajer Paket & Manifest:** Dukungan `mora.toml` dan resolusi paket mendampingi `import "./path.mr"`.
- **Fitur Lanjutan LSP 3.17:** *Rename symbol* lintas file, *code actions* perbaikan cepat untuk `E0301`–`E0304`, dan *semantic tokens* selaras [`DESIGN_ID.md`](../DESIGN_ID.md).
