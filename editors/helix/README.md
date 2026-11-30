# Mora for Helix

> Language: **English** | [Bahasa Indonesia](README_ID.md)

Connects Helix (`hx`) directly to `mora lsp` over stdio for diagnostics, tensor shape hover, go-to-definition, document symbols, completion, and LSP-based formatting (`auto-format = true`).

## Setup

1. Ensure the `mora` binary is installed in your `PATH`.
2. Append the contents of `languages.toml` from this directory into `~/.config/helix/languages.toml` (or `.helix/languages.toml` in your project root).
3. Verify with:

```bash
hx --health mora
```
