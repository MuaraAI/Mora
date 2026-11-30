# Mora for Emacs

> Language: **English** | [Bahasa Indonesia](README_ID.md)

Provides `mora-mode` syntax highlighting and automatic `eglot` registration using `mora lsp` over stdio.

## Setup

Add this directory to your `load-path` in `init.el`:

```elisp
(add-to-list 'load-path "/path/to/Mora/editors/emacs")
(require 'mora-mode)
```

Opening any `.mr` file activates `mora-mode`; run `M-x eglot` (built into Emacs 29+) to connect to `mora lsp`.
