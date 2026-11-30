# Mora for Zed

> Language: **English** | [Bahasa Indonesia](README_ID.md)

Native Zed extension pack providing **Mora (`.mr`)** language detection, **Mora Graphite Dark** theme (`#0E1012` Graphite / `#E5481F` Vermilion), and `mora lsp` over stdio (`zed_extension_api 0.7.0`).

## Installation (Dev Extension)

1. Build `mora` in the repository root and put it on your `PATH`:

```bash
cargo build --release
```

2. Ensure the Rust WASM target is installed so Zed can compile `editors/zed/` on first load (requires internet access once to download `zed_extension_api 0.7.0` from crates.io):

```bash
rustup target add wasm32-wasip2
```

3. Open Zed -> Command Palette (`Ctrl+Shift+P` / `Cmd+Shift+P`) -> **`zed: install dev extension`** -> select the `editors/zed` directory.

## Custom Binary Path (`settings.json`)

If `mora` is not in your global `PATH`, point Zed to the compiled binary in `~/.config/zed/settings.json`:

```json
{
  "lsp": {
    "mora-lsp": {
      "binary": {
        "path": "/path/to/Mora/target/release/mora",
        "arguments": ["lsp"]
      }
    }
  }
}
```
