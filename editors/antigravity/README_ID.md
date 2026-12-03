# Mora untuk Antigravity IDE

> Bahasa: [English](README.md) | **Bahasa Indonesia**

Paket integrasi lengkap untuk **Google Antigravity IDE**: syntax highlighting, tema warna **Mora Graphite Dark**, tema ikon file `.mr`, kecerdasan bahasa `mora lsp` lewat stdio, preset pengaturan, serta 5 Agent Skills Mora.

## 1. Pasang Ekstensi (`.vsix`)

Build binary CLI Mora di root repository dan jalankan skrip installer:

```bash
cargo build --release
./editors/antigravity/install.sh
```

Jika perintah `antigravity` belum ada di `PATH`, skrip akan menghasilkan `editors/mora-lang-0.3.0.vsix` untuk dipasang langsung dari UI:

1. Buka panel Extensions (`Ctrl+Shift+X` atau `Cmd+Shift+X`).
2. Klik `...` (More Actions) di pojok kanan atas panel Extensions.
3. Pilih **Install from VSIX...** lalu pilih `editors/mora-lang-0.3.0.vsix`.

*(Alternatif offline: salin folder `editors/vscode/` ke `~/.antigravity-ide/extensions/MuaraAI.mora-lang-0.3.0`.)*

## 2. Pengaturan yang Disarankan (`settings.json`)

Gabungkan isi `editors/antigravity/settings.json` ke User Settings Antigravity IDE (`Ctrl+,` -> Open Settings JSON) untuk mengaktifkan tema `Mora Graphite Dark`, ikon `.mr`, format-on-save (`mora fmt`), serta path binary `mora` kustom bila perlu.

## 3. Pasang Mora Agent Skills ke Workspace Antigravity

Agar agent Antigravity menulis kode `.mr` yang lolos shape checking sesuai konvensi [`SKILL.md`](../../SKILL.md), salin 5 skill Mora (`mora`, `mora-lang`, `mora-agents`, `mora-native`, `mora-compiler`) ke `.agents/skills/` proyek mana pun:

```bash
./editors/antigravity/install.sh --with-skills /path/to/your-workspace
```

Atau pasang melalui `skills` CLI:

```bash
npx skills add MuaraAI/Mora
```
