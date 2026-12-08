# Referensi CLI, Diagnostik & LSP 3.17

> Bahasa: [English](cli-and-diagnostics.md) | **Bahasa Indonesia**

Seluruh kompiler, bundler, backend native AOT, manajer paket (`mora.toml`/`mora.lock`), formatter, test runner, dan server bahasa Mora tersedia dalam binary `mora` (`v0.4.0`; baseline `v0.3.0` tercatat `5,465,056 B` termasuk SQLite & SPIR-V 1.0), ditemani binary runner ringan terpisah `mora-rt` (`4,343,392 B` penuh dengan TLS + SQLite, atau `1,678,256 B` / `~1.60 MiB` via `--no-default-features`).

---

## 1. Subperintah & Flag CLI

Didefinisikan di [`src/cli.rs`](../src/cli.rs):

| Perintah | Sinopsis | Perilaku |
| --- | --- | --- |
| **`mora init`** | `mora init [dir] [--name <nama>] [--template <default\|agent\|mcp\|daemon\|tensor>] [--json]` | Menginisialisasi proyek Mora baru dengan manifest `mora.toml` beserta file entry `src/main.mr` (default `--template default`). |
| **`mora pkg`** | `mora pkg <list\|check\|add\|lock\|publish> ...` | Mengelola dependensi `path`/`git`/`version` registry di `mora.toml` (`add <nama> --path <dir> \| --git <url> \| --version <ver> [--registry <url>]`), memvalidasi impor (`check`), menulis SHA-256 `mora.lock`, serta menerbitkan bundel `mora-pkg-v1` (`publish`). |
| **`mora publish`** | `mora publish [--manifest <path>] [--registry <url>] [--token <tok>] [--dry-run] [--no-verify] [--json]` | Memverifikasi paket, mengemas bundel `mora-pkg-v1` deterministik ber-SHA-256, dan mengunggahnya ke registry (`PUT /v1/packages/{name}/{version}`). |
| **`mora check`** | `mora check [file.mr] [--json]` | Mem-parse, menyelesaikan `import` transitif (relatif `./` maupun paket `"pkg"` dari `mora.toml`), serta mengecek tipe dan shape tensor. Jika argumen file dikosongkan, otomatis memakai `[package] entry` di `mora.toml`. |
| **`mora run`** | `mora run [file.mr] [--trace] [--vm] [--hybrid] [--json] [-- <args...>]` | Mengecek tipe/shape lalu menjalankan via Interpreter (default), offload worker C99 (`--hybrid`), atau register Bytecode VM (`--vm`). Argumen setelah `--` diteruskan ke `os.args()`. |
| **`mora build`** | `mora build [file.mr] -o <out> [--slim] [--hybrid] [--runtime <bin>] [--native] [--emit-c] [--shared] [--freestanding] [--portable] [--emit-header <h>] [--link <item>...] [--gpu [auto\|vulkan\|cuda\|metal\|none]] [--emit-gpu <path>] [--json]` | Membundel AST biner (`MORA_BUNDLE_V02!`) dengan `mora-rt-slim` (`--slim`), `mora-rt`, atau `mora` (termasuk opsi worker `--hybrid`), atau menurunkan ke Mora IR + fusi GPU (`--gpu`) + Arena Planner + C99/CUDA/Metal (`--native`, `--emit-c`, `--shared`, `--freestanding` bare-metal C99 `-ffreestanding -nostdlib`). |
| **`mora ir`** | `mora ir [file.mr] [--gpu [auto\|vulkan\|cuda\|metal\|none]] [--json]` | Mencetak fungsi Mora IR beserta anotasi `GPU_MATMUL_FUSED`, `ARENA_MARK`, `PROMOTE_TO_CALLER`, dan `ARENA_RESET`. |
| **`mora fmt`** | `mora fmt <files...> [--check] [--stdout] [--json]` | Memformat file `.mr` secara kanonik dengan menjaga komentar. `--check` exit `1` jika ada perubahan; `--stdout` mencetak 1 file ke `stdout`. |
| **`mora test`** | `mora test [paths...] [--filter <substr>] [--json]` | Menemukan file `.mr` (default `.`) dan menjalankan setiap blok `test "..." { ... }` secara terisolasi. `--json` mencetak ringkasan JSON ke `stdout`. |
| **`mora lsp`** | `mora lsp` | Menjalankan server Language Server Protocol (`LSP 3.17`) murni Rust lewat `stdio`. |

**Flag pada executable hasil bundle (`mora build <file> -o app`):**
Menjalankan `./app` langsung mendukung `--trace` dan `--json` di awal via `split_bundled_runtime_args` dan meneruskan sisa argumen pengguna ke `os.args()`.

---

## 2. Environment Variables

| Variabel | Default | Cakupan | Keterangan |
| --- | --- | --- | --- |
| `MORA_LLM_API_KEY` | *(kosong)* | Interpreter | Bearer token API OpenAI-compatible untuk `llm.*` (otomatis disensor jadi `***` saat `--trace`) |
| `MORA_LLM_BASE_URL` | `https://api.openai.com/v1` | Interpreter | Base URL API chat & embeddings |
| `MORA_LLM_MODEL` | `gpt-4o-mini` | Interpreter | Model chat default untuk `llm.ask` |
| `MORA_EMBED_MODEL` | `text-embedding-3-small` | Interpreter | Model embedding default untuk `llm.embed*` |
| `MORA_LLM_MAX_RETRIES` | `2` (maks `5`) | Interpreter | Batas retry otomatis saat validasi `Schema` ketat gagal |
| `MORA_HTTP_WORKERS` | `1` (maks `32`) | Interpreter | Jumlah worker OS default untuk `http.serve` / `mcp.serve_http` |
| `MORA_PYTHON_BIN` | `python3` | Interpreter | Path executable Python untuk `py.eval` / `py.call` |
| `MORA_CC` | Auto (`cc`/`cl`/`clang`/`gcc`) | Native AOT | Override driver kompiler C yang dipakai `--native` dan `--shared` |
| `MORA_NUM_THREADS` | CPU online (`1..=32`) | Native AOT | Jumlah thread worker maksimum untuk GEMM `pthread` / Win32 multi-core |
| `MORA_GPU` | `1` (aktif saat dikompilasi `--gpu`) | Native GPU | Set ke `0` untuk menonaktifkan GPU dan memakai fallback CPU AVX2/NEON |
| `MORA_GPU_TRACE` | `0` | Native GPU | Set ke `1` untuk mencetak info perangkat Vulkan serta statistik dispatch/fallback ke `stderr` |
| `MORA_GPU_MIN_OPS` | `131072` FLOP / `65536` elemen | Native GPU | Ambang batas minimum FLOP matmul atau panjang tensor sebelum dikirim ke GPU |
| `MORA_RT_BIN` | `mora-rt-slim` / `mora-rt` sefolder | Bundler | Menentukan path eksplisit executable stub runtime untuk `mora build` |
| `MORA_PKG_CACHE` | `~/.mora/pkg/registry` | Manajer Paket | Direktori cache lokal offline untuk bundel registry dan checkout git |
| `MORA_REGISTRY_URL` | `https://registry.mora-lang.org` | Manajer Paket | URL registry default untuk `mora publish` dan `mora pkg add --version` |
| `MORA_REGISTRY_TOKEN` | *(kosong)* | Manajer Paket | Token Bearer untuk autentikasi publikasi `mora publish` |
| `MORA_HYBRID` | `1` (saat memakai `--hybrid`) | Hybrid Offload | Set ke `0` untuk menonaktifkan offload worker IPC `--hybrid` saat runtime |
| `MORA_HYBRID_TRACE` | `0` | Hybrid Offload | Set ke `1` untuk mencetak log dispatch IPC `--hybrid` ke `stderr` |

`mora run` dan `mora test` otomatis membaca `<file_dir>/.env` lalu `./.env` tanpa menimpa variabel yang sudah diekspor di shell pengguna.

---

## 3. Format Diagnostik (`--json` & Tampilan Manusia)

Pada setiap error lexer, parser, shape, runtime, maupun backend (`src/diagnostic.rs`), `mora` keluar dengan kode `1` dan mencetak diagnostik ke `stderr`.

### Format Manusia

```text
error[E0301]: matmul dimension mismatch: [4, 512] @ [256, 128]
  --> examples/shape_error_demo.mr:5:12
  |
5 |     return x @ w + b
  |            ^^^^^
  help: pastikan inner dimension kiri (512) sama dengan baris kanan (256)
```

### Format JSON Mesin (`--json`)

Setiap diagnostik dicetak satu objek JSON per baris di `stderr` dengan field persis:

- `code` (`"E0101"`–`"E0501"`)
- `severity` (`"error"` atau `"warning"`)
- `kind` (`"lexer"`, `"syntax"`, `"shape"`, `"type"`, `"runtime"`, `"json"`, `"http"`, `"llm"`, `"python"`, `"autograd"`, `"assertion"`, `"native"`, dll.)
- `message` (`string`)
- `file` (`string`, dipetakan kembali ke file modul aslinya via `SourceSegment`)
- `line` (`integer`, berbasis 1; `0` bila tanpa lokasi spesifik)
- `col` (`integer`)
- `end_col` (`integer`)
- `snippet` (`string`)
- `help` (`string | null`)

---

## 4. Daftar Lengkap Kode Diagnostik (`E0101`–`E0501`)

Konstanta persis dari [`src/diagnostic.rs`](../src/diagnostic.rs):

| Kode | Konstanta | Tahap | Arti & Solusi Umum |
| --- | --- | --- | --- |
| `E0101` | `E0101_UNEXPECTED_CHAR` | Lexer | Karakter tak dikenal di luar string/komentar |
| `E0102` | `E0102_UNTERMINATED_STRING` | Lexer | Literal `"..."` tak tertutup atau escape tidak valid |
| `E0103` | `E0103_INVALID_NUMBER` | Lexer | Format literal angka `i64` atau `f32` tidak valid |
| `E0104` | `E0104_UNTERMINATED_COMMENT` | Lexer | Komentar blok `/* ... */` tidak ditutup |
| `E0201` | `E0201_SYNTAX_ERROR` | Parser | Token tak terduga atau pemisah/statement tidak valid |
| `E0202` | `E0202_EXPECTED_ELEMENT` | Parser | Elemen ekspresi, blok, tipe, atau signature yang diharapkan tidak ada |
| `E0203` | `E0203_INVALID_ASSIGN_TARGET` | Parser | Sisi kiri assignment bukan variabel/indeks/field yang valid |
| `E0204` | `E0204_MODULE_ERROR` | Module Loader | File `import` tidak ditemukan, gagal dibaca, atau membentuk siklus |
| `E0301` | `E0301_MATMUL_SHAPE` | Type/Shape Checker | Dimensi dalam atau rank tidak cocok pada perkalian matriks `@` |
| `E0302` | `E0302_BROADCAST_SHAPE` | Type/Shape Checker | Shape tensor tidak kompatibel pada `+ - * /`, `mse_loss`, atau `cross_entropy` |
| `E0303` | `E0303_SYMBOLIC_DIM_CONFLICT` | Type/Shape Checker | Konflik dimensi simbolik (di pemanggil atau simbol berbeda dalam satu body) |
| `E0304` | `E0304_UNANNOTATED_BOUNDARY` | Type/Shape Checker | Tensor batas runtime/non-literal (`llm.embed*`, `gguf.load`, `zeros`/`ones`/`rand` non-literal) belum dianotasi |
| `E0305` | `E0305_UNBOUND_DIM` | Type/Shape Checker | Simbol dimensi polos tak terdefinisi di body atau pemakaian `?N` terlarang di signature `fn` |
| `E0306` | `E0306_TYPE_MISMATCH` | Type/Shape Checker | Tipe tidak cocok, termasuk tipe tak didukung (`list[T]`/`schema`) pada `extern fn` atau C ABI `--shared` |
| `E0307` | `E0307_UNDEFINED_SYMBOL` | Type/Shape Checker | Variabel, fungsi, nama schema, atau field struct tidak terdefinisi |
| `E0308` | `E0308_IMMUTABILITY` | Type/Shape Checker | Mengubah atau me-reassign binding `let` atau parameter fungsi yang immutable |
| `E0309` | `E0309_DUPLICATE_DECL` | Type/Shape Checker | Deklarasi `fn`, `schema`, parameter, field, atau variabel lokal duplikat |
| `E0310` | `E0310_CONTROL_FLOW` | Type/Shape Checker | `break`/`continue` di luar loop, atau fungsi non-`void` tanpa `return` pada suatu jalur |
| `E0311` | `E0311_INVALID_CALL` | Type/Shape Checker | Jumlah argumen salah atau pemanggilan builtin/target tidak valid |
| `E0401` | `E0401_RUNTIME` | Runtime | Error runtime umum, filesystem (`fs.*`), env hilang, atau argumen runtime invalid (`e.kind == "runtime"`) |
| `E0402` | `E0402_SHAPE_RUNTIME` | Runtime | Ketidakcocokan dimensi `?N` runtime, `gguf.load` `AssertTensorShape`, atau shape invalid (`e.kind == "shape"`) |
| `E0403` | `E0403_JSON` | Runtime | Error parsing JSON atau ketidakcocokan skema (`e.kind == "json"`) |
| `E0404` | `E0404_HTTP` | Runtime | Kegagalan jaringan, DNS, TLS, atau HTTP (`e.kind == "http"`) |
| `E0405` | `E0405_LLM` | Runtime | `MORA_LLM_API_KEY` belum diset, API gagal, atau batas retry skema habis (`e.kind == "llm"`) |
| `E0406` | `E0406_PYTHON` | Runtime | Kegagalan subproses worker Python atau validasi output (`e.kind == "python"`) |
| `E0407` | `E0407_AUTOGRAD` | Runtime | Kesalahan state tape autograd (`e.kind == "autograd"`) |
| `E0408` | `E0408_ASSERTION` | Runtime | Kegagalan `assert`, `assert_eq`, atau `assert_near` (`e.kind == "assertion"`) |
| `E0409` | `E0409_DB` | Runtime | Error SQLite tersemat, constraint, atau vektor BLOB `db.*` (`e.kind == "db"`) |
| `E0410` | `E0410_MCP` | Runtime | Error transport JSON-RPC MCP stdio / HTTP (`e.kind == "mcp"`) |
| `E0501` | `E0501_NATIVE_UNSUPPORTED` | Lowering IR | Fitur khusus Interpreter dipanggil lewat `--vm`, `--native`, `--shared`, atau `--emit-c` |

---

## 5. Server LSP 3.17 Bawaan (`mora lsp`)

`mora lsp` (`src/lsp/`) menyediakan antarmuka LSP 3.17 murni Rust melalui `stdio` (framing `Content-Length`, batas 16 MiB) tanpa unduhan server terpisah:

- **`textDocumentSync` (`1` - Full):** diagnostik langsung (`E0101`–`E0501`, mendukung buffer editor belum tersimpan lintas `import` multi-file)
- **`hoverProvider`:** menampilkan shape tensor terinferensi (`f32[Batch, D]`, `f32[?N, 1536]`), signature fungsi, schema, builtin Transformer, & assertion
- **`definitionProvider`:** lompat definisi antar binding lokal, simbol modul hasil `import`, `import "./path.mr"`, serta target paket `mora.toml` `import "pkg"`
- **`referencesProvider` & `renameProvider` (`prepareProvider`):** pencarian referensi dan rename binding lokal (aman shadowing) maupun `fn`/`schema` lintas file di seluruh workspace dan paket terimpor (menolak kata kunci/builtin dengan `-32602`)
- **`workspaceSymbolProvider`:** pencarian simbol `fn`, `extern fn`, `schema`, dan `test "..."` lintas file workspace
- **`codeActionProvider` (`quickfix`):** perbaikan otomatis `E0301` (`transpose(...)` / dimensi matriks), `E0302` (dimensi elementwise / `transpose`), `E0303` (penyatuan dimensi simbolik), `E0304` (anotasi shape eksplisit), dan `E0308` (`let` -> `var`)
- **`semanticTokensProvider` (`full`):** token semantik penuh untuk kata kunci, parameter dimensi tensor (`Batch`, `?N`), sorotan `@`, fungsi, schema, parameter, variabel lokal, field, string, angka, dan komentar selaras [`DESIGN_ID.md`](../DESIGN_ID.md)
- **`documentFormattingProvider`:** pemformatan kanonik lewat `mora fmt`
- **`documentSymbolProvider`:** daftar simbol `fn`, `extern fn`, `schema`, dan `test "..."`
- **`completionProvider` (`triggerCharacters: ["."]`):** kata kunci (`enum`, `match`, `select`), builtin (`argmax`, `l2_norm`, `cosine_sim`, `topk`, `sum`, `mean`, `len`), tipe (`map`, `Option`, `Result`, `chan`, `ProcResult`, `ChildProc`, `UnixListener`, `UnixStream`), metode namespace (`llm.`, `mcp.`, `db.`, `str.`, `os.`, `proc.`, `unix.`, `time.`, `io.`, `gguf.`, `autograd.`, `http.`, `json.`, `toml.`, `fs.`, `env.`, `py.`), & simbol user

Lihat [Pusat Integrasi Editor](../editors/README_ID.md) untuk pemasangan siap pakai di VS Code, Antigravity IDE, Zed, FluxCode, Neovim, Helix, Sublime Text, dan Emacs.
