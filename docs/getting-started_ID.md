# Memulai Cepat dengan Mora (`.mr`)

> Bahasa: [English](getting-started.md) | **Bahasa Indonesia**

Panduan ini membahas instalasi Mora via 1-perintah/paket OS maupun build dari source, verifikasi toolchain, menjalankan program shape-checked pertama Anda, mengatur `.env` secara aman, serta membundel agent dan mengkompilasi binary native SIMD.

---

## 1. Installer 1-Perintah & Paket OS Native

- **Linux & macOS (`x86_64` & `ARM64`):**
  ```bash
  curl -fsSL https://raw.githubusercontent.com/MuaraAI/Mora/main/install.sh | sh
  ```
- **Windows (`x86_64` PowerShell):**
  ```powershell
  irm https://raw.githubusercontent.com/MuaraAI/Mora/main/install.ps1 | iex
  ```
  Atau klik 2x `mora-0.4.0-setup-x86_64.exe` dari [GitHub Releases](https://github.com/MuaraAI/Mora/releases).
- **Debian / Ubuntu (`.deb` untuk `amd64` & `arm64`):**
  ```bash
  sudo apt install ./mora_0.4.0_amd64.deb
  ```
- **Arch / CachyOS / Manjaro (`pacman` untuk `x86_64` & `aarch64`):**
  ```bash
  sudo pacman -U mora-0.4.0-1-x86_64.pkg.tar.zst
  ```

- **Homebrew (macOS & Linux):**
  ```bash
  brew install muaraai/tap/mora
  ```

Lihat [`packaging/README_ID.md`](../packaging/README_ID.md) untuk rincian Homebrew tap dan `PKGBUILD` AUR.

---

## 2. Prasyarat & Build dari Source

- **Rust toolchain (`cargo` / `rustc`):** Wajib untuk mem-build kompiler `mora` dan runtime `mora-rt` (`Cargo.toml` memakai Rust edition `2021` dengan 6 crate langsung: `clap`, `serde`, `serde_json`, `tokio`, `reqwest`, `rusqlite`).
- **Kompiler C99 (`cc`, `gcc`, `clang`, atau `cl` / `MORA_CC` di Windows):** Opsional, hanya dibutuhkan saat memakai `mora build --native` atau `mora build --shared`. *(Di POSIX, `--native` menautkan `-pthread -lm`; di Windows, `--native` memakai threading Win32 `_beginthreadex` secara native dan otomatis mendeteksi MSVC `cl`, `clang`, `gcc`, atau `MORA_CC`.)*
- **Python 3 (`python3` atau `MORA_PYTHON_BIN`):** Opsional, hanya dibutuhkan jika program memanggil `py.eval` atau `py.call`.

Masuk ke direktori repository Mora dan build binary rilis yang teroptimasi:

```bash
cargo build --release --bin mora --bin mora-rt
# Opsional runtime ramping 1.60 MiB tanpa reqwest TLS maupun rusqlite:
# cargo build --release --no-default-features --bin mora-rt
```

Perintah ini menghasilkan `./target/release/mora` (`4,751,424 B`), `./target/release/mora-rt` (`3,917,312 B`), atau `1,258,424 B` ramping via `--no-default-features` (`opt-level = "z"`, `lto = "fat"`, `strip = "symbols"` di `Cargo.toml`).

Agar praktis dipanggil dari mana saja, tautkan ke `PATH` Anda (misal `~/.local/bin/mora`):

```bash
mkdir -p ~/.local/bin
ln -sf "$(pwd)/target/release/mora" ~/.local/bin/mora
mora --help
```

Untuk memverifikasi test suite kompiler Mora sendiri:

```bash
cargo test --offline
```

Seluruh 58 unit test dan 18 integration test harus lulus.

---

## 3. Tur Lima Menit

### Langkah 1: Pengecekan Shape Compile-Time (`mora check`)

Periksa layer neural network yang valid maupun mismatch dimensi tanpa menjalankan kode runtime:

```bash
./target/release/mora check examples/linear_relu.mr
# OK: examples/linear_relu.mr

./target/release/mora check examples/shape_error_demo.mr
# error[E0301]: matmul dimension mismatch: [4, 512] @ [256, 128]
```

Tambahkan `--json` untuk output diagnostik per baris JSON di `stderr`:

```bash
./target/release/mora check examples/shape_error_demo.mr --json
```

### Langkah 2: Jalankan Lokal via Interpreter atau Bytecode VM

Jalankan contoh offline memakai interpreter AST (`mora run`) atau Bytecode VM berbasis register (`mora run --vm`):

```bash
./target/release/mora run examples/linear_relu.mr
./target/release/mora run examples/train_xor.mr
./target/release/mora run examples/mlp_bench.mr --vm
```

### Langkah 3: Jalankan Unit Test Bawaan & Formatter Kanonik

```bash
./target/release/mora test examples/tests_demo.mr
./target/release/mora fmt --check examples/*.mr examples/tiny_llm/*.mr
```

### Langkah 4: Bundel Menjadi Executable Mandiri (`~3.15 MB`)

Kemas kode `.mr` (termasuk seluruh `import` transitif) bersama runtime Mora ke satu file executable tanpa dependensi runtime eksternal:

```bash
./target/release/mora build examples/linear_relu.mr -o ./linear_relu_app
./linear_relu_app
```

Executable hasil bundle juga menerima flag `--trace` dan `--json` saat dijalankan.

### Langkah 5: Kompilasi ke Native C99 Auto-SIMD (`--native`)

Inspeksi Mora IR serta keputusan Arena Memory Planner terlebih dulu, lalu kompilasi workload compute/GGUF menjadi binary mesin mandiri (`~49.2 KiB` pada Linux `x86_64` untuk compute):

```bash
./target/release/mora ir examples/mlp_bench.mr
./target/release/mora build examples/mlp_bench.mr -o ./mlp_native --native
./mlp_native
```

Untuk distribusi lintas CPU tanpa instruksi spesifik mesin build (`-march=native`), tambahkan `--portable`:

```bash
./target/release/mora build examples/mlp_bench.mr -o ./mlp_portable --native --portable
```

---

## 4. Konfigurasi `.env` untuk Contoh LLM & RAG

Jangan pernah menulis API key di dalam kode `.mr` atau melakukan commit secret ke Git. Salin [`examples/.env.example`](../examples/.env.example) ke `examples/.env` (`.env` otomatis diabaikan lewat `.gitignore`):

```bash
cp examples/.env.example examples/.env
```

Isi kredensial Anda pada `examples/.env`:

```env
MORA_LLM_API_KEY=api-key-anda-di-sini
MORA_LLM_BASE_URL=https://api.openai.com/v1
MORA_LLM_MODEL=gpt-4o-mini
MORA_EMBED_MODEL=text-embedding-3-small
MORA_LLM_MAX_RETRIES=2
```

**Urutan prioritas auto-load:** Saat menjalankan `mora run <file.mr>` atau `mora test`, Mora otomatis membaca `<file_dir>/.env` lalu `./.env` tanpa menimpa environment variable shell yang sudah aktif.

Jalankan pipeline RAG dengan tracing aman (`MORA_LLM_API_KEY` otomatis disensor menjadi `***`):

```bash
./target/release/mora run examples/mini_rag.mr --trace
```

---

## 5. Langkah Berikutnya

- **Pelajari sintaks & tipe:** [Panduan Bahasa](language-guide_ID.md)
- **Pasang dukungan editor (`mora lsp`):** [Pusat Integrasi Editor](../editors/README_ID.md) (VS Code, Cursor, Windsurf, Antigravity IDE, Zed, FluxCode, Neovim, Helix, Sublime Text, Emacs)
- **Bangun AI agent & API server:** [AI Agent & Stdlib](agents-and-stdlib_ID.md)
- **Optimalkan tensor & GGUF native:** [Tensor, Transformer & Autograd](tensors-and-autograd_ID.md) dan [Native AOT, VM & C FFI](native-aot-and-vm_ID.md)
