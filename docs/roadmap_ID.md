# Cakupan Jujur v0.1, Skenario Paling Cocok & Roadmap

> Bahasa: [English](roadmap.md) | **Bahasa Indonesia**

Dokumen ini merangkum secara jujur apa yang sudah matang di **Mora v0.1.0**, kapan sebaiknya tidak memilih Mora terlebih dulu, dan daftar peningkatan prioritas pada rilis berikutnya.

---

## 1. Skenario Terbaik untuk Mora v0.1.0 Saat Ini

1. **AI Agent CLI Cepat, Ekstraktor JSON Ketat & Gateway Edge:**
   - Binary bundle tunggal (`mora build`) hanya berukuran **`~3.15 MB`** dengan eksekusi dingin lokal `~6.9 ms` dan Peak RSS `~4.9–5.1 MiB`, mengungguli binary Go (`6.77 MB`), Bun compile (`109.2 MB`), Node (`~104 MiB` RSS), serta Python (`~60 MiB` RSS).
   - Validasi JSON schema ketat + retry otomatis (`llm.ask(prompt, Schema)`), konkurensi tanpa `async`/`await` (`spawn`/`join`), serta HTTP server (`http.serve`) memakan 4–7x lebih sedikit baris kode (`44 LOC` vs `228–316 LOC`) tanpa dependensi luar.
2. **Binary Inferensi Tensor CPU & GGUF Offline (`--native`):**
   - `mora build --native` mengkompilasi MLP & Transformer (termasuk loader `F32`/`F16`/`BF16`/`Q8_0`/`Q4_0` GGUF) menjadi ELF mandiri **`~49.2 KiB`** yang hanya menautkan `libc`/`libm`/`libpthread` sistem.
   - Berkat GEMM *cache-blocked* multi-core `pthread` + AVX2/FMA (atau ARM NEON) serta reset Arena O(1) per iterasi, `--native` mengungguli Mojo 1.2 SIMD 1-thread, NumPy OpenBLAS, Julia cold JIT, dan PyTorch CPU pada komputasi MLP dense sambil menjaga jaminan shape compile-time (`E0301`–`E0304`).
3. **Kernel Aman-Shape yang Diekspor ke C & Python (`--shared`):**
   - Tulis kernel matriks dan Transformer dengan pengecekan dimensi di `.mr`, lalu ekspor ke `.so` + `.h` (`--shared --emit-header`) untuk dipanggil langsung dari C, Rust, atau Python `ctypes`.
4. **Alur Kerja AI-Coding-Agent-First:**
   - Referensi ringkas (`SKILL.md`), diagnostik JSON mesin (`--json`, `E0101`–`E0501`), serta server LSP 3.17 (`mora lsp`) memungkinkan coding agent menangkap bug dimensi sejak tahap `mora check` (lulus 5/5 tugas evaluasi buta).

---

## 2. Keterbatasan Jujur v0.1

- **Eksekusi masih CPU-only:** Belum tersedia backend GPU CUDA, Vulkan, maupun Metal di v0.1. Training model skala besar atau serving GPU throughput tinggi masih lebih tepat dijalankan di PyTorch, JAX, CUDA, atau engine inferensi khusus.
- **Pemisahan Interpreter vs Native (`E0501`):** `llm.*`, `http.*`, `json.*`, `fs.*`, `py.*`, `autograd.*`, `gguf.save`, `spawn`/`join`, `try`/`catch`, dan `list[T]` saat ini hanya jalan di Interpreter/Bundler; pemakaiannya di `--vm` atau `--native` ditolak eksplisit dengan `E0501`.
- **Belum tersedianya primitif MCP Server & AI Second Brain di v0.1:** Membangun MCP server IDE atau aplikasi *AI Second Brain* murni `.mr` saat ini terganjal beberapa celah stdlib: belum ada `stdin`/`stderr` atau transport JSON-RPC `mcp.*` bawaan, belum ada `topk` / *cosine similarity* selain `argmax`, belum ada store persistensi antar-request (`db.*` / SQLite) pada `http.serve`, serta helper teks/direktori/waktu masih minimal (`fs.*` baru mendukung `read`, `write`, dan `exists`).
- **Primitif produksi jaringan/database yang belum tersedia:**
  - `llm.*` memakai panggilan request/response standar; **SSE token streaming** (`llm.stream`) belum ada di stdlib.
  - Fast path HTTP saat ini membuka koneksi TCP baru (`Connection: close`) alih-alih persistent keep-alive connection pool.
  - HTTP server (`http.serve`) berjalan di satu event loop Tokio `LocalSet` (optimal untuk orkestrasi I/O agent, bukan workload web CPU-bound multi-worker).
- **Ekosistem & stdlib umum masih minimal:** Belum ada driver SQLite/database bawaan, belum ada package manager/lockfile, dan autograd baru berjalan di Interpreter.

---

## 3. Rencana Peningkatan (Roadmap)

### Fase 1: AI Second Brain, First-Class MCP Server & Stdlib Produksi Agent
- **Primitif MCP Server Kelas Satu (`mcp.*` & `io.*`):** Server *Model Context Protocol* bawaan lewat **`stdio`** maupun **Streamable HTTP** (`mcp.tool(...)`, `mcp.serve_stdio()`, `mcp.serve_http(...)`) yang otomatis menurunkan JSON Schema input/output tool MCP langsung dari definisi `schema` Mora (melanjutkan pola framing JSON-RPC stdio yang sudah ada di [`src/lsp.rs`](../src/lsp.rs)), ditambah primitif `io.read_line` / `io.eprint`.
- **Retrieval Vektor Top-K & Cosine Similarity:** Builtin native `topk(scores, k)`, `l2_norm`, dan `cosine_sim` mendampingi `@` serta `argmax` agar pencarian memori semantik mengembalikan ranking Top-K, bukan hanya Top-1.
- **SQLite Tersemat & Store Hibrida Vektor/Metadata (`db.*`):** Persistensi lokal bawaan untuk catatan AI Second Brain, tag, timestamp, log audit, dan matriks embedding, sehingga state tetap awet lintas request stateless `http.serve` maupun tool MCP tanpa server DB eksternal.
- **Stdlib Teks, Direktori & Waktu untuk Knowledge Vault:** Pemrosesan/chunking teks (`str.split`, `str.contains`, `str.slice`, `str.lower`), pemindaian folder (`fs.list_dir`, `fs.mkdir`), serta timestamp (`time.now_ms`).
- **SSE Token Streaming, Persistent HTTP Keep-Alive Pool & HTTP Server Multi-Worker:** Streaming respons LLM (`llm.stream` di dalam `try/catch` maupun `spawn`/`join`), pool koneksi keep-alive HTTP/HTTPS bersama di [`src/runtime.rs`](../src/runtime.rs), serta opsi `SO_REUSEPORT` / multi-worker untuk `http.serve`.
- **Rencana Benchmark Suite #3: AI Second Brain + MCP Server:** Adu head-to-head lintas bahasa (**Mora** vs **Python `fastmcp`** vs **TypeScript/Bun `@modelcontextprotocol/sdk`** vs **Go `mcp-go`** vs **Rust `rmcp`**) mengukur waktu cold-start saat IDE dibuka, idle background Peak RSS, ukuran binary mandiri, latensi pencarian hibrida Top-K, dan LOC.

### Fase 2: Backend Komputasi GPU via Mora IR
- **GPU Offloading (CUDA / Vulkan / Metal):** Lowering subgraf tensor Mora IR ke kernel GPU sembari mempertahankan verifikasi shape compile-time dan lifetime memori host/device.
- **Dukungan Kernel K-Quant GGUF Lebih Luas:** Penambahan kernel dekuantisasi & matmul native untuk format populer seperti `Q4_K_M` dan `Q6_K` melengkapi `F32`/`F16`/`BF16`/`Q8_0`/`Q4_0`.
- **Autograd Terkompilasi Native:** Menurunkan loop forward+backward tertentu ke Mora IR dan backend `--native`.

### Fase 3: Pemisahan Runtime Ramping & Ekosistem Paket
- **Binary Runtime Khusus `mora-rt` (`< 1 MB`):** Memisahkan `clap`, `lsp.rs`, `fmt.rs`, dan `codegen_native.rs` dari bundle executable (`mora build`) agar binary agent maupun MCP server menyusut di bawah `1 MB`.
- **Manajer Paket & Manifest:** Dukungan `mora.toml` dan resolusi paket mendampingi `import "./path.mr"`.
- **Fitur Lanjutan LSP 3.17:** *Rename symbol* lintas file, *code actions* perbaikan cepat untuk `E0301`–`E0304`, dan *semantic tokens* selaras [`DESIGN_ID.md`](../DESIGN_ID.md).
