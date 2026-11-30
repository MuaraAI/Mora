# Ekstensi Bahasa Mora (VS Code & Editor Kompatibel)

> Bahasa: [English](README.md) | **Bahasa Indonesia**

Syntax highlighting, tema warna Graphite & Vermilion (`Mora Graphite Dark`), tema ikon file `.mr`, serta kecerdasan bahasa LSP 3.17 berbasis `mora lsp` lewat stdio.

Kompatibel dengan **VS Code**, **Cursor**, **Windsurf**, **VSCodium**, **Antigravity**, dan **FluxCode** (tema, tema ikon, dan registrasi bahasa `.mr`).

## Fitur

- Diagnostik real-time (`E01xx` sampai `E05xx`, ketidakcocokan shape, anotasi hilang, dan error modul `import` multi-file)
- Informasi hover untuk shape tensor terinferensi (`f32[Batch, D]`, `f32[?N, 1536]`), fungsi, schema, primitif Transformer, dan assertion
- Go to Definition lintas binding lokal, schema, fungsi, dan modul `import "./path.mr"`
- Pemformatan dokumen melalui `mora fmt` kanonik
- Simbol outline dokumen (`fn`, `extern fn`, `schema`, `test "..."`) serta dot-completion namespace (`llm.`, `gguf.`, `autograd.`, `http.`, `json.`, `fs.`, `env.`, `py.`)
- Tema Graphite & Vermilion minimalis (`Mora Graphite Dark`) dan ikon file `.mr` selaras [`DESIGN_ID.md`](../../DESIGN_ID.md)

## Paket Lokal & Pemasangan

1. Build binary kompiler di root repository:

```bash
cargo build --release
```

2. Pastikan `mora` ada di `PATH` (atau atur `mora.executablePath` di pengaturan editor).
3. Buat paket installer `.vsix` tanpa dependensi luar:

```bash
python3 ../package-vsix.py
code --install-extension ../mora-lang-0.1.0.vsix
```

(File `.vsix` yang sama juga bisa dipasang di Cursor, Windsurf, VSCodium, maupun FluxCode lewat impor VSIX lokal, atau salin/symlink direktori ini ke `~/.vscode/extensions/muaraai.mora-lang-0.1.0`.)
