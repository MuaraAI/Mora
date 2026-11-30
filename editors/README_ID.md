# Integrasi Editor untuk Mora (`.mr`)

> Bahasa: [English](README.md) | **Bahasa Indonesia**

Mora menyertakan satu **server LSP 3.17 bawaan (`mora lsp`)** melalui standard I/O beserta tata bahasa TextMate, tema ikon, dan paket konfigurasi agar `.mr` bekerja langsung di berbagai editor tanpa unduhan server tambahan.

## Editor yang Didukung

| Keluarga Editor | Direktori Paket | Kemampuan yang Tersedia Saat Ini | Panduan Setup |
| --- | --- | --- | --- |
| **VS Code, Cursor, Windsurf, VSCodium** | `editors/vscode/` (+ `package-vsix.py`) | Syntax TextMate, tema Graphite & Vermilion (`Mora Graphite Dark`), ikon file `.mr`, LSP penuh (`diagnostics`, `hover`, `definition`, `formatting`, `symbols`, `completion`) | [editors/vscode/README_ID.md](vscode/README_ID.md) |
| **Antigravity IDE** | `editors/antigravity/` + `editors/vscode/` | Skrip installer (`install.sh`), preset `.vsix` + `settings.json`, kecerdasan penuh `mora lsp`, tema & ikon `Mora Graphite Dark`, plus sinkronisasi `.agents/skills/` untuk 5 Mora Agent Skills | [editors/antigravity/README_ID.md](antigravity/README_ID.md) |
| **Zed** | `editors/zed/` | Manifes ekstensi Zed (`extension.toml`), konfigurasi bahasa `mora` (`config.toml`), tema Zed `v0.2.0` `Mora Graphite Dark`, serta peluncur Rust WASM `zed_extension_api` `mora lsp` | [editors/zed/README_ID.md](zed/README_ID.md) |
| **FluxCode** | `editors/fluxcode/` + `editors/vscode/` | Deteksi proyek otomatis (`*.mr`), tombol task (`Test`, `Check`, `Run`, `Run VM`, `Format`, `Build Native`), lompat error `--> file:line:col`, konteks AI Agent, tema `Mora Graphite Dark` & ikon `.mr` (LSP langsung aktif begitu FluxCode merilis LSP Fase 2) | [editors/fluxcode/README_ID.md](fluxcode/README_ID.md) |
| **Neovim (0.9+)** | `editors/neovim/` | Filetype `.mr`, syntax highlighting Vim, klien otomatis `mora lsp` (`vim.lsp.config` / `vim.lsp.start`) | [editors/neovim/README_ID.md](neovim/README_ID.md) |
| **Helix** | `editors/helix/` | Entri bahasa + `mora lsp` + auto-format LSP (`languages.toml`) | [editors/helix/README_ID.md](helix/README_ID.md) |
| **Sublime Text 4** | `editors/sublime/` | Scope `source.mora` via `mora.tmLanguage.json` + klien Sublime `LSP` (`LSP-Mora.sublime-settings`) | [editors/sublime/README_ID.md](sublime/README_ID.md) |
| **Emacs (29+)** | `editors/emacs/` | Major mode `mora-mode` + registrasi `eglot` (`mora lsp`) | [editors/emacs/README_ID.md](emacs/README_ID.md) |

## Konfigurasi LSP 3.17 Generik (Editor Lainnya)

Untuk Kate, Lapce, Nova, plugin LSP IntelliJ, atau editor kustom lainnya, arahkan klien LSP ke:

- **Command:** `mora`
- **Arguments:** `["lsp"]`
- **Transport:** `stdio` (framing JSON-RPC 2.0 `Content-Length`)
- **Ekstensi file:** `.mr` (`languageId`: `"mora"`)

Kemampuan yang diiklankan saat `initialize`:

- `textDocumentSync`: `1` (Full)
- `hoverProvider`: `true` (shape tensor terinferensi, signature, schema, builtin Transformer)
- `definitionProvider`: `true` (binding lokal, schema/fungsi lintas `import`, path import)
- `documentFormattingProvider`: `true` (pemformatan kanonik `mora fmt`)
- `documentSymbolProvider`: `true` (`fn`, `extern fn`, `schema`, `test "..."`)
- `completionProvider`: `{ "triggerCharacters": ["."] }` (kata kunci, builtin, metode namespace, simbol user)

## Mempaketkan Installer `.vsix`

Buat paket `.vsix` portabel (tanpa perlu `npm` maupun `vsce`) untuk VS Code, Cursor, Windsurf, VSCodium, atau FluxCode:

```bash
python3 editors/package-vsix.py
```
