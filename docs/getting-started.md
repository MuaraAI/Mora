# Getting Started with Mora (`.mr`)

> Language: **English** | [Bahasa Indonesia](getting-started_ID.md)

This guide covers installing Mora via 1-command/OS packages or building from source, verifying your toolchain, running your first shape-checked programs, configuring `.env` safely, and compiling standalone bundles or native SIMD binaries.

---

## 1. One-Command & Native OS Installers

- **Linux & macOS (`x86_64` & `ARM64`):**
  ```bash
  curl -fsSL https://raw.githubusercontent.com/MuaraAI/Mora/main/install.sh | sh
  ```
- **Windows (`x86_64` PowerShell):**
  ```powershell
  irm https://raw.githubusercontent.com/MuaraAI/Mora/main/install.ps1 | iex
  ```
  Or double-click `mora-0.4.0-setup-x86_64.exe` from [GitHub Releases](https://github.com/MuaraAI/Mora/releases).
- **Debian / Ubuntu (`.deb` for `amd64` & `arm64`):**
  ```bash
  sudo apt install ./mora_0.4.0_amd64.deb
  ```
- **Arch / CachyOS / Manjaro (`pacman` for `x86_64` & `aarch64`):**
  ```bash
  sudo pacman -U mora-0.4.0-1-x86_64.pkg.tar.zst
  ```

- **Homebrew (macOS & Linux):**
  ```bash
  brew install muaraai/tap/mora
  ```

See [`packaging/README.md`](../packaging/README.md) for Homebrew tap and AUR `PKGBUILD` details.

---

## 2. Prerequisites & Building from Source

- **Rust toolchain (`cargo` / `rustc`):** Required to build the `mora` compiler and `mora-rt` runtime (`Cargo.toml` uses Rust edition `2021` with 6 direct crates: `clap`, `serde`, `serde_json`, `tokio`, `reqwest`, `rusqlite`).
- **C99 compiler (`cc`, `gcc`, `clang`, or Windows `cl` / `MORA_CC`):** Optional, only needed when compiling ahead-of-time native binaries or C shared libraries via `mora build --native` or `mora build --shared`. *(On POSIX, `--native` links `-pthread -lm`; on Windows, `--native` uses Win32 `_beginthreadex` threading natively and auto-detects MSVC `cl`, `clang`, `gcc`, or `MORA_CC`.)*
- **Python 3 (`python3` or `MORA_PYTHON_BIN`):** Optional, only needed when running programs that invoke `py.eval` or `py.call`.

Clone or enter the Mora workspace and compile the optimized release binaries:

```bash
cargo build --release --bin mora --bin mora-rt
# Optional 1.60 MiB slim runtime without reqwest TLS or bundled rusqlite:
# cargo build --release --no-default-features --bin mora-rt
```

This produces `./target/release/mora` (`4,751,424 B`), `./target/release/mora-rt` (`3,917,312 B`), or `1,258,424 B` slim under `--no-default-features` (`opt-level = "z"`, `lto = "fat"`, `strip = "symbols"` in `Cargo.toml`).

Optionally place `./target/release/mora` on your `PATH` (for example, symlink or copy to `~/.local/bin/mora`):

```bash
mkdir -p ~/.local/bin
ln -sf "$(pwd)/target/release/mora" ~/.local/bin/mora
mora --help
```

To verify the compiler test suite itself:

```bash
cargo test --offline
```

All 58 unit tests and 18 integration tests should pass cleanly.

---

## 3. Five-Minute Tour

### Step 1: Compile-Time Shape Checking (`mora check`)

Inspect a valid neural network layer and an intentional shape mismatch without executing any runtime code:

```bash
./target/release/mora check examples/linear_relu.mr
# OK: examples/linear_relu.mr

./target/release/mora check examples/shape_error_demo.mr
# error[E0301]: matmul dimension mismatch: [4, 512] @ [256, 128]
```

Add `--json` for machine-readable diagnostics on `stderr`:

```bash
./target/release/mora check examples/shape_error_demo.mr --json
```

### Step 2: Run Locally with Interpreter or Bytecode VM

Execute offline examples via the AST interpreter (`mora run`) or the register Bytecode VM (`mora run --vm`):

```bash
./target/release/mora run examples/linear_relu.mr
./target/release/mora run examples/train_xor.mr
./target/release/mora run examples/mlp_bench.mr --vm
```

### Step 3: Run Built-In Unit Tests & Canonical Formatter

```bash
./target/release/mora test examples/tests_demo.mr
./target/release/mora fmt --check examples/*.mr examples/tiny_llm/*.mr
```

### Step 4: Package a Standalone Executable Bundle (`~3.15 MB`)

Bundle a `.mr` program (and all transitive `import`s) together with the Mora runtime into one executable with zero external runtime dependencies:

```bash
./target/release/mora build examples/linear_relu.mr -o ./linear_relu_app
./linear_relu_app
```

Bundled apps also support `--trace` and `--json` flags at runtime.

### Step 5: Compile to Native C99 Auto-SIMD (`--native`)

Inspect Mora IR + Arena Memory Planner decisions first, then compile a pure compute or GGUF program to a standalone machine binary (`~49.2 KiB` on Linux `x86_64` for compute workloads):

```bash
./target/release/mora ir examples/mlp_bench.mr
./target/release/mora build examples/mlp_bench.mr -o ./mlp_native --native
./mlp_native
```

For cross-CPU distribution without `-march=native` host-specific instructions, add `--portable`:

```bash
./target/release/mora build examples/mlp_bench.mr -o ./mlp_portable --native --portable
```

---

## 4. Configuring `.env` for LLM & RAG Examples

Never hardcode API keys in `.mr` files or commit secrets to Git. Copy [`examples/.env.example`](../examples/.env.example) to `examples/.env` (`.env` files are excluded in `.gitignore`):

```bash
cp examples/.env.example examples/.env
```

Edit `examples/.env` with your credentials:

```env
MORA_LLM_API_KEY=your-api-key-here
MORA_LLM_BASE_URL=https://api.openai.com/v1
MORA_LLM_MODEL=gpt-4o-mini
MORA_EMBED_MODEL=text-embedding-3-small
MORA_LLM_MAX_RETRIES=2
```

**Auto-load precedence:** When running `mora run <file.mr>` or `mora test`, Mora automatically loads `<file_dir>/.env` first and then `./.env`, without overwriting any environment variable already exported in your shell.

Run a traced RAG pipeline safely (`MORA_LLM_API_KEY` is redacted as `***`):

```bash
./target/release/mora run examples/mini_rag.mr --trace
```

---

## 5. Next Steps

- **Learn the language:** [Language Guide](language-guide.md)
- **Set up your editor (`mora lsp`):** [Editor Integrations Hub](../editors/README.md) (VS Code, Cursor, Windsurf, Antigravity IDE, Zed, FluxCode, Neovim, Helix, Sublime Text, Emacs)
- **Build AI agents & APIs:** [AI Agents & Stdlib](agents-and-stdlib.md)
- **Optimize native compute & GGUF:** [Tensors, Transformer & Autograd](tensors-and-autograd.md) and [Native AOT, VM & C FFI](native-aot-and-vm.md)
