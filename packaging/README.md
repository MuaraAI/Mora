# Mora Multi-Platform Packaging & Installers

> Language: **English** | [Bahasa Indonesia](README_ID.md)

This directory contains native OS packaging scripts, installer definitions, and package-manager templates automated by [`.github/workflows/release.yml`](../.github/workflows/release.yml) whenever a release tag (`v*`) is pushed or dispatched.

---

## 1. Release Asset Naming Matrix

For tag `vX.Y.Z` (version `X.Y.Z`):

| Platform & Architecture | Asset Filename | Installer / Package Type |
| --- | --- | --- |
| **Linux `x86_64`** | `mora-X.Y.Z-x86_64-unknown-linux-gnu.tar.gz` | Archive used by [`install.sh`](../install.sh) & Homebrew |
| **Linux `x86_64` (morac preview)** | `morac-preview-X.Y.Z-x86_64-unknown-linux-gnu.tar.gz` | Separate archive; manual opt-in |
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

Linux `x86_64` release archives, `.deb`, and pacman packages also ship
`morac` plus a `mora-native-default` marker, so `mora build --native`
defaults to the self-hosted compiler on that target. Source builds and the
other targets keep the Rust backend; `MORA_NATIVE_COMPILER=rust` rolls back.
See [`docs/native-compiler-defaults.md`](../docs/native-compiler-defaults.md).

### Try the morac native preview

When your release includes the preview archive, download it and `SHA256SUMS.txt`
from the same release. The preview targets GNU/Linux x86_64 and needs a host
C compiler (`cc` by default) and linker. It does not change `mora`, the
installers, or the default native compiler.
The release publishes the preview only after its bootstrap and smoke checks
pass. The regular packages are still published if the preview cannot be built.

```sh
archive=morac-preview-X.Y.Z-x86_64-unknown-linux-gnu.tar.gz
awk -v asset="$archive" '$2 == asset' SHA256SUMS.txt | sha256sum -c - &&
mkdir -p ./morac-preview &&
tar --no-same-owner -xzf "$archive" -C ./morac-preview &&
./morac-preview/morac build main.mr -o app
```

`morac build` uses the self-hosted native compiler without falling back to
Rust. For modes and flags outside the preview, use the existing `mora`
commands; the equivalent legacy native build is `mora build --native main.mr -o app`.

---

## 2. Files in `packaging/`

- [`build-morac-preview.sh`](build-morac-preview.sh): Verifies the pinned bootstrap seed and smoke-tests the unpacked preview before writing the release archive.
- [`build-deb.sh`](build-deb.sh): Builds `mora_<ver>_<amd64|arm64>.deb` using `dpkg-deb --build --root-owner-group`.
- [`build-pacman-pkg.sh`](build-pacman-pkg.sh): Builds `mora-<ver>-1-<x86_64|aarch64>.pkg.tar.zst` with `.PKGINFO`, `usr/bin/mora`, and Apache-2.0 license files compressed via `zstd`.
- [`arch/PKGBUILD`](arch/PKGBUILD) & [`arch/.SRCINFO`](arch/.SRCINFO): Verified AUR `mora-bin` `PKGBUILD` and `.SRCINFO` (`updpkgsums` updates checksums from GitHub Releases; verified with `makepkg`).
- [`windows/mora.iss`](windows/mora.iss): Inno Setup 6 script producing `mora-<ver>-setup-x86_64.exe` (`PrivilegesRequired=lowest`, safe `HKCU\Environment\Path` add/remove).
- [`homebrew/mora.rb`](homebrew/mora.rb): Official Homebrew formula published in [`MuaraAI/homebrew-tap`](https://github.com/MuaraAI/homebrew-tap) (`brew install muaraai/tap/mora`). On Linux x86_64 it installs `morac` and the `mora-native-default` marker when the release ships them, so Homebrew follows the promoted default.

---

## 3. Building Packages Locally

```bash
cargo build --release

# Debian / Ubuntu package (requires dpkg-deb)
./packaging/build-deb.sh ./target/release/mora 0.4.0 amd64 ./dist

# Arch / CachyOS package (requires bsdtar or tar + zstd)
./packaging/build-pacman-pkg.sh ./target/release/mora 0.4.0 x86_64 ./dist
pacman -Qpi ./dist/mora-0.4.0-1-x86_64.pkg.tar.zst
```

---

## 4. Platform Note for Windows `--native`

The `mora.exe` compiler/runtime CLI (`check`, `run`, `--vm`, `build`, `test`, `fmt`, `lsp`) runs natively on Windows `x86_64`. `mora build --native` and `--shared` also emit native Win32 threading (`_beginthreadex` / `InitOnceExecuteOnce`) and auto-detect `cl` (MSVC Build Tools), `clang`, `gcc`, or `MORA_CC` on Windows (only `C99_OS_RUNTIME` `proc.run` subprocessing remains POSIX-specific).
