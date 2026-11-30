# Editor Integrations for Mora (`.mr`)

> Language: **English** | [Bahasa Indonesia](README_ID.md)

Mora ships a single built-in **LSP 3.17 server (`mora lsp`)** over standard I/O alongside TextMate grammars, icon themes, and editor configuration packs so `.mr` works across editors with zero extra server downloads.

## Supported Editors

| Editor Family | Package Directory | Capabilities Provided Today | Setup Guide |
| --- | --- | --- | --- |
| **VS Code, Cursor, Windsurf, VSCodium** | `editors/vscode/` (+ `package-vsix.py`) | TextMate syntax, Graphite & Vermilion theme (`Mora Graphite Dark`), `.mr` file icon, full LSP (`diagnostics`, `hover`, `definition`, `formatting`, `symbols`, `completion`) | [editors/vscode/README.md](vscode/README.md) |
| **Antigravity IDE** | `editors/antigravity/` + `editors/vscode/` | Installer script (`install.sh`), `.vsix` + `settings.json` preset, full `mora lsp` intelligence, `Mora Graphite Dark` theme & icon, plus `.agents/skills/` sync for the 5 Mora Agent Skills | [editors/antigravity/README.md](antigravity/README.md) |
| **Zed** | `editors/zed/` | Zed extension manifest (`extension.toml`), `mora` language config (`config.toml`), Zed `v0.2.0` `Mora Graphite Dark` theme, and Rust WASM `zed_extension_api` `mora lsp` launcher | [editors/zed/README.md](zed/README.md) |
| **FluxCode** | `editors/fluxcode/` + `editors/vscode/` | Auto project detection (`*.mr`), task buttons (`Test`, `Check`, `Run`, `Run VM`, `Format`, `Build Native`), clickable `--> file:line:col` error jumps, AI Agent context, `Mora Graphite Dark` theme & `.mr` icon (live LSP activates once FluxCode ships Phase 2 LSP) | [editors/fluxcode/README.md](fluxcode/README.md) |
| **Neovim (0.9+)** | `editors/neovim/` | Filetype `.mr`, Vim syntax highlighting, automatic `mora lsp` client (`vim.lsp.config` / `vim.lsp.start`) | [editors/neovim/README.md](neovim/README.md) |
| **Helix** | `editors/helix/` | Language entry + `mora lsp` + LSP auto-format (`languages.toml`) | [editors/helix/README.md](helix/README.md) |
| **Sublime Text 4** | `editors/sublime/` | Scope `source.mora` via `mora.tmLanguage.json` + Sublime `LSP` client (`LSP-Mora.sublime-settings`) | [editors/sublime/README.md](sublime/README.md) |
| **Emacs (29+)** | `editors/emacs/` | `mora-mode` major mode + `eglot` registration (`mora lsp`) | [editors/emacs/README.md](emacs/README.md) |

## Generic LSP 3.17 Configuration (Any Other Editor)

For Kate, Lapce, Nova, IntelliJ LSP plugins, or custom editors, point the LSP client to:

- **Command:** `mora`
- **Arguments:** `["lsp"]`
- **Transport:** `stdio` (`Content-Length` JSON-RPC 2.0 framing)
- **File extension:** `.mr` (`languageId`: `"mora"`)

Capabilities advertised on `initialize`:

- `textDocumentSync`: `1` (Full)
- `hoverProvider`: `true` (inferred tensor shapes, signatures, schemas, Transformer builtins)
- `definitionProvider`: `true` (local bindings, schemas/functions across `import`, import paths)
- `documentFormattingProvider`: `true` (canonical `mora fmt`)
- `documentSymbolProvider`: `true` (`fn`, `extern fn`, `schema`, `test "..."`)
- `completionProvider`: `{ "triggerCharacters": ["."] }` (keywords, builtins, namespace methods, user symbols)

## Packaging a `.vsix` Installer

Build a portable `.vsix` (no `npm` or `vsce` required) for VS Code, Cursor, Windsurf, VSCodium, or FluxCode:

```bash
python3 editors/package-vsix.py
```
