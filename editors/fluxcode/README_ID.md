# Mora untuk FluxCode

> Bahasa: [English](README.md) | **Bahasa Indonesia**

Paket integrasi drop-in untuk FluxCode yang tinggal di dalam repository Mora tanpa memerlukan perubahan pada FluxCode sendiri.

## Fitur yang Sudah Berjalan

- **Deteksi Proyek & Tugas (`extension.json`):** Mendeteksi proyek `.mr` secara otomatis dan menambahkan tombol aksi `Test`, `Check`, `Run`, `Run VM`, `Format main.mr`, serta `Build Native`, panduan panel AI Agent (`"agent"`), dan lompatan error klik `--> file.mr:line:col` di Terminal FluxCode.
- **Tema, Ikon File & Metadata Bahasa (`../vscode/`):** Memasang paket `.vsix` Mora menghadirkan palet warna **Mora Graphite Dark** (kanvas `#0E1012`, Vermilion `#E5481F`, Warm Sand `#E2B97F`), ikon file `.mr` (`mora-file-icon.svg`), dan label bahasa `Mora`.

## Pemasangan

1. Build dan pastikan binary CLI `mora` tersedia di `PATH`:

```bash
cargo build --release
```

2. Pasang manifes ekstensi FluxCode:

```bash
mkdir -p ~/.fluxcode/extensions/mora
cp editors/fluxcode/extension.json ~/.fluxcode/extensions/mora/extension.json
```

3. Buat dan pasang paket visual (tema `Mora Graphite Dark` dan ikon file `.mr`):

```bash
python3 editors/package-vsix.py --out editors/mora-lang-0.2.0.vsix
```

Lalu pasang `editors/mora-lang-0.2.0.vsix` melalui installer VSIX lokal FluxCode (atau salin `editors/vscode/` ke `~/.fluxcode/vscode-extensions/MuaraAI.mora-lang-0.2.0`).

## Catatan Cakupan Saat Ini

FluxCode tidak menjalankan ekstensi VS Code berbasis JS (`extension.js`) dan klien stdio LSP bawaannya masih dijadwalkan di roadmap Fase 2 FluxCode. Begitu FluxCode mendukung klien stdio LSP, `mora lsp` di sisi Mora sudah langsung siap menyuplai diagnostik live, hover shape tensor, go-to-definition, formatting, simbol, dan completion tanpa perubahan di sisi Mora.
