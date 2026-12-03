# Pemaketan & Installer Multi-Platform Mora

> Bahasa: [English](README.md) | **Bahasa Indonesia**

Direktori ini berisi skrip pemaketan OS native, definisi installer, serta templat package manager yang dijalankan otomatis oleh [`.github/workflows/release.yml`](../.github/workflows/release.yml) setiap kali tag rilis (`v*`) di-push atau dipicu manual.

---

## 1. Matriks Penamaan Aset Rilis

Untuk tag `vX.Y.Z` (versi `X.Y.Z`):

| Platform & Arsitektur | Nama File Aset | Jenis Paket / Installer |
| --- | --- | --- |
| **Linux `x86_64`** | `mora-X.Y.Z-x86_64-unknown-linux-gnu.tar.gz` | Arsip untuk [`install.sh`](../install.sh) & Homebrew |
| **Linux `ARM64` (`aarch64`)** | `mora-X.Y.Z-aarch64-unknown-linux-gnu.tar.gz` | Arsip untuk [`install.sh`](../install.sh) & Homebrew |
| **Debian / Ubuntu `amd64`** | `mora_X.Y.Z_amd64.deb` | Paket `.deb` via `dpkg -i` / `apt install` |
| **Debian / Ubuntu `arm64`** | `mora_X.Y.Z_arm64.deb` | Paket ARM64 `.deb` via `dpkg -i` / `apt install` |
| **Arch / CachyOS / Manjaro `x86_64`** | `mora-X.Y.Z-1-x86_64.pkg.tar.zst` | Paket binary `pacman -U` |
| **Arch Linux ARM `aarch64`** | `mora-X.Y.Z-1-aarch64.pkg.tar.zst` | Paket binary ARM64 `pacman -U` |
| **macOS Apple Silicon (`arm64`)** | `mora-X.Y.Z-aarch64-apple-darwin.tar.gz` | Arsip untuk [`install.sh`](../install.sh) & Homebrew |
| **macOS Intel (`x86_64`)** | `mora-X.Y.Z-x86_64-apple-darwin.tar.gz` | Arsip untuk [`install.sh`](../install.sh) & Homebrew |
| **Windows `x86_64` GUI Installer** | `mora-X.Y.Z-setup-x86_64.exe` | Installer GUI 1-klik Inno Setup 6 (otomatis set User `PATH`) |
| **Windows `x86_64` Archive** | `mora-X.Y.Z-x86_64-pc-windows-msvc.zip` | Arsip untuk [`install.ps1`](../install.ps1) & ekstrak manual |
| **Ekstensi Editor (`.vsix`)** | `mora-lang-X.Y.Z.vsix` | Paket VSIX untuk VS Code / Cursor / Windsurf / Antigravity / FluxCode |
| **Checksum** | `SHA256SUMS.txt` | Hash SHA-256 yang diverifikasi otomatis oleh `install.sh` / `install.ps1` |

---

## 2. Daftar File di `packaging/`

- [`build-deb.sh`](build-deb.sh): Membangun `mora_<ver>_<amd64|arm64>.deb` memakai `dpkg-deb --build --root-owner-group`.
- [`build-pacman-pkg.sh`](build-pacman-pkg.sh): Membangun `mora-<ver>-1-<x86_64|aarch64>.pkg.tar.zst` berisi `.PKGINFO`, `usr/bin/mora`, dan lisensi Apache-2.0 terkompresi `zstd`.
- [`arch/PKGBUILD`](arch/PKGBUILD): Templat AUR `mora-bin` (`updpkgsums` otomatis mengisi hash dari GitHub Releases).
- [`windows/mora.iss`](windows/mora.iss): Skrip Inno Setup 6 yang menghasilkan `mora-<ver>-setup-x86_64.exe` (`PrivilegesRequired=lowest`, tambah/hapus bersih di `HKCU\Environment\Path`).
- [`homebrew/mora.rb`](homebrew/mora.rb): Templat formula Homebrew tap (`MuaraAI/homebrew-tap`).

---

## 3. Membuild Paket Secara Lokal

```bash
cargo build --release

# Paket Debian / Ubuntu (butuh dpkg-deb)
./packaging/build-deb.sh ./target/release/mora 0.3.0 amd64 ./dist

# Paket Arch / CachyOS (butuh bsdtar atau tar + zstd)
./packaging/build-pacman-pkg.sh ./target/release/mora 0.3.0 x86_64 ./dist
pacman -Qpi ./dist/mora-0.3.0-1-x86_64.pkg.tar.zst
```

---

## 4. Catatan Platform untuk `--native` di Windows

CLI kompiler & runtime `mora.exe` (`check`, `run`, `--vm`, `build`, `test`, `fmt`, `lsp`) berjalan native penuh di Windows `x86_64`. Khusus `mora build --native` dan `--shared` saat ini menghasilkan source C99 yang memakai `<pthread.h>` dan memanggil `cc -std=c99 -O3 -pthread` ([`src/codegen_native.rs`](../src/codegen_native.rs)), sehingga kompilasi AOT C99 di Windows memerlukan MinGW-w64 / MSYS2 / WSL hingga backend thread Win32 native ditambahkan.
