# Mora untuk Emacs

> Bahasa: [English](README.md) | **Bahasa Indonesia**

Menyediakan major mode `mora-mode` untuk syntax highlighting dan registrasi otomatis `eglot` menggunakan `mora lsp` melalui stdio.

## Pengaturan

Tambahkan direktori ini ke `load-path` di `init.el`:

```elisp
(add-to-list 'load-path "/path/to/Mora/editors/emacs")
(require 'mora-mode)
```

Membuka file `.mr` mana saja akan mengaktifkan `mora-mode`; jalankan `M-x eglot` (bawaan Emacs 29+) untuk terhubung ke `mora lsp`.
