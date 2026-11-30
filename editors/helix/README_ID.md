# Mora untuk Helix

> Bahasa: [English](README.md) | **Bahasa Indonesia**

Menghubungkan Helix (`hx`) langsung ke `mora lsp` via stdio untuk diagnostik, hover shape tensor, go-to-definition, simbol dokumen, completion, serta auto-format berbasis LSP (`auto-format = true`).

## Pengaturan

1. Pastikan binary `mora` sudah terpasang di `PATH` Anda.
2. Tambahkan isi `languages.toml` dari direktori ini ke `~/.config/helix/languages.toml` (atau `.helix/languages.toml` di root proyek Anda).
3. Verifikasi dengan perintah:

```bash
hx --health mora
```
