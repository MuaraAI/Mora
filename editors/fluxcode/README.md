# Mora for FluxCode

> Language: **English** | [Bahasa Indonesia](README_ID.md)

Drop-in FluxCode integration pack lived inside the Mora repository with zero changes required in FluxCode itself.

## What Works Today

- **Project Detection & Tasks (`extension.json`):** Automatically detects `.mr` projects and adds `Test`, `Check`, `Run`, `Run VM`, `Format main.mr`, and `Build Native` actions plus AI Agent panel guidance (`"agent"`), and clickable `--> file.mr:line:col` error jumps in FluxCode's Terminal.
- **Theme, File Icon & Language Metadata (`../vscode/`):** Installing the Mora `.vsix` package gives FluxCode the **Mora Graphite Dark** color palette (`#0E1012` canvas, `#E5481F` Vermilion, `#E2B97F` Warm Sand), `.mr` file icon (`mora-file-icon.svg`), and `Mora` language label.

## Installation

1. Build and expose the `mora` CLI binary in your `PATH`:

```bash
cargo build --release
```

2. Install the FluxCode extension manifest:

```bash
mkdir -p ~/.fluxcode/extensions/mora
cp editors/fluxcode/extension.json ~/.fluxcode/extensions/mora/extension.json
```

3. Build and install the visual pack (`Mora Graphite Dark` theme and `.mr` file icon):

```bash
python3 editors/package-vsix.py --out editors/mora-lang-0.2.0.vsix
```

Then install `editors/mora-lang-0.2.0.vsix` from FluxCode's local VSIX installer (or copy `editors/vscode/` to `~/.fluxcode/vscode-extensions/MuaraAI.mora-lang-0.2.0`).

## Current Scope Note

FluxCode does not execute JS-based VS Code extensions (`extension.js`) and its built-in stdio LSP client is still planned in FluxCode's Phase 2 roadmap. Once FluxCode adds stdio LSP client support, `mora lsp` in Mora is already ready to provide live diagnostics, tensor shape hover, go-to-definition, formatting, symbols, and completion without any changes on Mora's side.
