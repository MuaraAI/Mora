# Mora Language Extension (VS Code & Open VSX)

> Language: **English** | [Bahasa Indonesia](https://github.com/MuaraAI/Mora/blob/main/editors/vscode/README_ID.md)

Syntax highlighting, Graphite & Vermilion color theme (`Mora Graphite Dark`), `.mr` file icon theme, and LSP 3.17 language support powered by `mora lsp` over stdio for the [Mora programming language](https://github.com/MuaraAI/Mora).

Compatible with **Antigravity IDE**, **Cursor**, **Windsurf**, **VSCodium**, **VS Code**, and **FluxCode**.

## Features

- Real-time diagnostics (`E01xx` to `E05xx`, compile-time tensor shape errors, missing `?N` bounds, and multi-file import errors)
- Hover information for inferred tensor shapes (`f32[Batch, D]`, `f32[?N, 1536]`), functions, schemas, Transformer operations, and assertions
- Go to Definition across local bindings, schemas, functions, and `import "./path.mr"` modules
- Document formatting via canonical `mora fmt`
- Document outline symbols (`fn`, `extern fn`, `schema`, `enum`, `impl`, `test "..."`), Phase 4-5 syntax highlighting (`impl`, `Self`, `self`, `select`, `chan[T]`, `0o`/`0x`, `proc.spawn`, `unix.*`, `http.request`/`sse`, `llm.chat`, `toml.parse`), code snippets (`impl`, `method`, Phase 4 templates), and namespace dot-completions (`llm.`, `gguf.`, `autograd.`, `http.`, `toml.`, `json.`, `fs.`, `env.`, `mcp.`, `db.`, `str.`, `time.`, `io.`, `os.`, `proc.`, `unix.`, `chan.`, `py.`)
- Graphite & Vermilion theme (`Mora Graphite Dark`) and `.mr` file icon matching [`DESIGN.md`](https://github.com/MuaraAI/Mora/blob/main/DESIGN.md)

## Requirements

Install the `mora` compiler CLI and make sure it is available on `PATH` (or configure `mora.executablePath` in editor settings):

- Linux / macOS: `curl -fsSL https://raw.githubusercontent.com/MuaraAI/Mora/main/install.sh | sh`
- Windows PowerShell: `irm https://raw.githubusercontent.com/MuaraAI/Mora/main/install.ps1 | iex`
- Installers (`.exe`, `.deb`, `.pkg.tar.zst`) and source instructions: [Mora Releases](https://github.com/MuaraAI/Mora/releases)

## Installation

### From Open VSX Registry

In **Antigravity**, **Cursor**, **Windsurf**, **VSCodium**, or any Open VSX editor, search for **`MuaraAI.mora-lang`** (`Mora Language`) in the Extensions panel and install it.

### From a Local `.vsix` Package

```bash
python3 ../package-vsix.py
code --install-extension ../mora-lang-0.4.0.vsix
```

(The same `.vsix` also installs in Cursor, Windsurf, VSCodium, Antigravity, or FluxCode via local VSIX import, or copy this directory to `~/.vscode/extensions/MuaraAI.mora-lang-0.4.0`.)
