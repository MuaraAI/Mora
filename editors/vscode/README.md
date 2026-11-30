# Mora Language Extension (VS Code & Compatible Editors)

> Language: **English** | [Bahasa Indonesia](README_ID.md)

Syntax highlighting, Graphite & Vermilion color theme (`Mora Graphite Dark`), `.mr` file icon theme, and LSP 3.17 language intelligence powered by `mora lsp` over stdio.

Compatible with **VS Code**, **Cursor**, **Windsurf**, **VSCodium**, **Antigravity**, and **FluxCode** (theme, icon theme, and `.mr` language registration).

## Features

- Real-time diagnostics (`E01xx` to `E05xx`, shape mismatches, missing annotations, and multi-file import errors)
- Hover information for inferred tensor shapes (`f32[Batch, D]`, `f32[?N, 1536]`), functions, schemas, Transformer primitives, and assertions
- Go to Definition across local bindings, schemas, functions, and `import "./path.mr"` modules
- Document formatting via canonical `mora fmt`
- Document outline symbols (`fn`, `extern fn`, `schema`, `test "..."`) and namespace dot-completions (`llm.`, `gguf.`, `autograd.`, `http.`, `json.`, `fs.`, `env.`, `py.`)
- Restrained Graphite & Vermilion theme (`Mora Graphite Dark`) and `.mr` file icon matching [`DESIGN.md`](../../DESIGN.md)

## Local Package & Installation

1. Build the compiler binary in the repository root:

```bash
cargo build --release
```

2. Ensure `mora` is on `PATH` (or configure `mora.executablePath` in editor settings).
3. Either package a zero-dependency `.vsix` installer:

```bash
python3 ../package-vsix.py
code --install-extension ../mora-lang-0.1.0.vsix
```

(The same `.vsix` also installs in Cursor, Windsurf, VSCodium, or FluxCode via local VSIX import, or symlink/copy this directory to `~/.vscode/extensions/muaraai.mora-lang-0.1.0`.)
