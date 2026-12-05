# Ekstensi Bahasa Mora (VS Code & Open VSX)

> Bahasa: [English](https://github.com/MuaraAI/Mora/blob/main/editors/vscode/README.md) | **Bahasa Indonesia**

Syntax highlighting, tema warna Graphite & Vermilion (`Mora Graphite Dark`), tema ikon file `.mr`, serta dukungan bahasa LSP 3.17 berbasis `mora lsp` lewat stdio untuk [bahasa pemrograman Mora](https://github.com/MuaraAI/Mora).

Kompatibel dengan **Antigravity IDE**, **Cursor**, **Windsurf**, **VSCodium**, **VS Code**, dan **FluxCode**.

## Fitur

- Diagnostik real-time (`E01xx` sampai `E05xx`, ketidakcocokan shape tensor saat kompilasi, anotasi `?N` hilang, dan error modul `import` multi-file)
- Informasi hover untuk shape tensor terinferensi (`f32[Batch, D]`, `f32[?N, 1536]`), fungsi, schema, primitif Transformer, dan assertion
- Go to Definition lintas binding lokal, schema, fungsi, dan modul `import "./path.mr"`
- Pemformatan dokumen melalui `mora fmt` kanonik
- Simbol outline dokumen (`fn`, `extern fn`, `schema`, `enum`, `impl`, `test "..."`), syntax highlighting Fase 4-5 (`impl`, `Self`, `self`, `select`, `chan[T]`, `0o`/`0x`, `proc.spawn`, `unix.*`, `http.request`/`sse`, `llm.chat`, `toml.parse`), snippet kode bawaan (`impl`, `method`, templat Fase 4), serta dot-completion namespace (`llm.`, `gguf.`, `autograd.`, `http.`, `toml.`, `json.`, `fs.`, `env.`, `mcp.`, `db.`, `str.`, `time.`, `io.`, `os.`, `proc.`, `unix.`, `chan.`, `py.`)
- Tema Graphite & Vermilion (`Mora Graphite Dark`) dan ikon file `.mr` selaras [`DESIGN_ID.md`](https://github.com/MuaraAI/Mora/blob/main/DESIGN_ID.md)

## Prasyarat

Pasang binary CLI `mora` dan pastikan tersedia di `PATH` (atau atur `mora.executablePath` di pengaturan editor):

- Linux / macOS: `curl -fsSL https://raw.githubusercontent.com/MuaraAI/Mora/main/install.sh | sh`
- Windows PowerShell: `irm https://raw.githubusercontent.com/MuaraAI/Mora/main/install.ps1 | iex`
- Installer (`.exe`, `.deb`, `.pkg.tar.zst`) dan panduan source: [Mora Releases](https://github.com/MuaraAI/Mora/releases)

## Pemasangan

### Dari Open VSX Registry

Di **Antigravity**, **Cursor**, **Windsurf**, **VSCodium**, atau editor berbasis Open VSX lainnya, cari **`MuaraAI.mora-lang`** (`Mora Language`) di panel Extensions lalu klik pasang.

### Dari Paket `.vsix` Lokal

```bash
python3 ../package-vsix.py
code --install-extension ../mora-lang-0.4.0.vsix
```

(File `.vsix` yang sama juga bisa dipasang di Cursor, Windsurf, VSCodium, Antigravity, maupun FluxCode lewat impor VSIX lokal, atau salin direktori ini ke `~/.vscode/extensions/MuaraAI.mora-lang-0.4.0`.)
