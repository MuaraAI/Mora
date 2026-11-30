# Mora untuk Sublime Text

> Bahasa: [English](README.md) | **Bahasa Indonesia**

Syntax highlighting dan dukungan LSP 3.17 untuk file `.mr` di Sublime Text 4.

## Pengaturan

1. Pastikan binary `mora` sudah terpasang di `PATH` Anda.
2. Salin `../vscode/syntaxes/mora.tmLanguage.json` ke folder `Packages/User/` Sublime agar scope `source.mora` aktif pada file `.mr`.
3. Pasang paket **LSP** lewat Package Control, lalu buka **Preferences -> Package Settings -> LSP -> Settings** dan tambahkan entri `"clients"` dari `LSP-Mora.sublime-settings`.
