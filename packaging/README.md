# Mora Multi-Platform Packaging & Installers

> Language: **English** | [Bahasa Indonesia](README_ID.md)

This directory contains native OS packaging scripts, installer definitions, and package-manager templates automated by [`.github/workflows/release.yml`](../.github/workflows/release.yml) whenever a release tag (`v*`) is pushed or dispatched.

---

## 1. Release Asset Naming Matrix

For tag `vX.Y.Z` (version `X.Y.Z`):

| Platform & Architecture | Asset Filename | Installer / Package Type |
| --- | --- | --- |
| **Linux `x86_64`** | `mora-X.Y.Z-x86_64-unknown-linux-gnu.tar.gz` | Archive used by [`install.sh`](../install.sh) & Homebrew |
| **Linux `ARM64` (`aarch64`)** | `mora-X.Y.Z-aarch64-unknown-linux-gnu.tar.gz` | Archive used by [`install.sh`](../install.sh) & Homebrew |
| **Debian / Ubuntu `amd64`** | `mora_X.Y.Z_amd64.deb` | `.deb` via `dpkg -i` / `apt install` |
| **Debian / Ubuntu `arm64`** | `mora_X.Y.Z_arm64.deb` | ARM64 `.deb` via `dpkg -i` / `apt install` |
| **Arch / CachyOS / Manjaro `x86_64`** | `mora-X.Y.Z-1-x86_64.pkg.tar.zst` | `pacman -U` binary package |
| **Arch Linux ARM `aarch64`** | `mora-X.Y.Z-1-aarch64.pkg.tar.zst` | `pacman -U` ARM64 binary package |
| **macOS Apple Silicon (`arm64`)** | `mora-X.Y.Z-aarch64-apple-darwin.tar.gz` | Archive used by [`install.sh`](../install.sh) & Homebrew |
| **macOS Intel (`x86_64`)** | `mora-X.Y.Z-x86_64-apple-darwin.tar.gz` | Archive used by [`install.sh`](../install.sh) & Homebrew |
| **Windows `x86_64` GUI Installer** | `mora-X.Y.Z-setup-x86_64.exe` | 1-click Inno Setup 6 GUI installer (auto adds User `PATH`) |
| **Windows `x86_64` Archive** | `mora-X.Y.Z-x86_64-pc-windows-msvc.zip` | Archive used by [`install.ps1`](../install.ps1) & manual unpack |
| **Editor Extension (`.vsix`)** | `mora-lang-X.Y.Z.vsix` | VS Code / Cursor / Windsurf / Antigravity / FluxCode VSIX package |
| **Checksums** | `SHA256SUMS.txt` | SHA-256 digests verified automatically by `install.sh` / `install.ps1` |

---

## 2. Files in `packaging/`

- [`build-deb.sh`](build-deb.sh): Builds `mora_<ver>_<amd64|arm64>.deb` using `dpkg-deb --build --root-owner-group`.
- [`build-pacman-pkg.sh`](build-pacman-pkg.sh): Builds `mora-<ver>-1-<x86_64|aarch64>.pkg.tar.zst` with `.PKGINFO`, `usr/bin/mora`, and Apache-2.0 license files compressed via `zstd`.
- [`arch/PKGBUILD`](arch/PKGBUILD): Ready-to-maintain AUR `mora-bin` `PKGBUILD` template (`updpkgsums` updates checksums from GitHub Releases).
- [`windows/mora.iss`](windows/mora.iss): Inno Setup 6 script producing `mora-<ver>-setup-x86_64.exe` (`PrivilegesRequired=lowest`, safe `HKCU\Environment\Path` add/remove).
- [`homebrew/mora.rb`](homebrew/mora.rb): Homebrew tap formula template (`MuaraAI/homebrew-tap`).

---

## 3. Building Packages Locally

```bash
cargo build --release

# Debian / Ubuntu package (requires dpkg-deb)
./packaging/build-deb.sh ./target/release/mora 0.3.1 amd64 ./dist

# Arch / CachyOS package (requires bsdtar or tar + zstd)
./packaging/build-pacman-pkg.sh ./target/release/mora 0.3.1 x86_64 ./dist
pacman -Qpi ./dist/mora-0.3.1-1-x86_64.pkg.tar.zst
```

---

## 4. Platform Note for Windows `--native`

The `mora.exe` compiler/runtime CLI (`check`, `run`, `--vm`, `build`, `test`, `fmt`, `lsp`) runs natively on Windows `x86_64`. However, `mora build --native` and `--shared` currently emit C99 code using `<pthread.h>` and invoke `cc -std=c99 -O3 -pthread` ([`src/codegen_native.rs`](../src/codegen_native.rs)), so AOT C99 compilation on Windows requires MinGW-w64 / MSYS2 / WSL until a native Win32 thread backend is added.
