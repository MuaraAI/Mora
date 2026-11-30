# Mora untuk Zed

> Bahasa: [English](README.md) | **Bahasa Indonesia**

Paket ekstensi native Zed yang menghadirkan deteksi bahasa **Mora (`.mr`)**, tema **Mora Graphite Dark** (`#0E1012` Graphite / `#E5481F` Vermilion), serta `mora lsp` via stdio (`zed_extension_api 0.7.0`).

## Pemasangan (Dev Extension)

1. Build `mora` di root repository dan tambahkan ke `PATH`:

```bash
cargo build --release
```

2. Pastikan target Rust WASM sudah terpasang agar Zed dapat mengkompilasi `editors/zed/` saat pemuatan pertama (butuh akses internet sekali untuk mengunduh `zed_extension_api 0.7.0` dari crates.io):

```bash
rustup target add wasm32-wasip2
```

3. Buka Zed -> Command Palette (`Ctrl+Shift+P` / `Cmd+Shift+P`) -> **`zed: install dev extension`** -> pilih direktori `editors/zed`.

## Path Binary Kustom (`settings.json`)

Jika `mora` tidak berada di `PATH` global, arahkan Zed ke binary hasil build pada `~/.config/zed/settings.json`:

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
