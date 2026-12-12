# Pemaketan & Installer Multi-Platform Mora

> Bahasa: [English](README.md) | **Bahasa Indonesia**

Direktori ini berisi skrip pemaketan OS native, definisi installer, serta templat package manager yang dijalankan otomatis oleh [`.github/workflows/release.yml`](../.github/workflows/release.yml) setiap kali tag rilis (`v*`) di-push atau dipicu manual.

---

## 1. Matriks Penamaan Aset Rilis

Untuk tag `vX.Y.Z` (versi `X.Y.Z`):

| Platform & Arsitektur | Nama File Aset | Jenis Paket / Installer |
| --- | --- | --- |
| **Linux `x86_64`** | `mora-X.Y.Z-x86_64-unknown-linux-gnu.tar.gz` | Arsip untuk [`install.sh`](../install.sh) & Homebrew |
| **Linux `x86_64` (preview morac)** | `morac-preview-X.Y.Z-x86_64-unknown-linux-gnu.tar.gz` | Arsip terpisah; pilih secara manual |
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

Arsip rilis Linux `x86_64`, `.deb`, dan paket pacman juga menyertakan
`morac` serta penanda `mora-native-default`, jadi `mora build --native`
default ke compiler self-hosted pada target itu. Build dari sumber dan
target lain tetap memakai backend Rust; `MORA_NATIVE_COMPILER=rust`
mengembalikannya. Lihat [`docs/native-compiler-defaults.md`](../docs/native-compiler-defaults.md).

### Coba preview native morac

Kalau rilis menyertakan arsip preview, unduh arsip dan `SHA256SUMS.txt` dari
rilis yang sama. Preview menargetkan GNU/Linux x86_64 dan membutuhkan
compiler C host (`cc` secara default) serta linker. Preview tidak mengubah
`mora`, installer, atau compiler native bawaan.
Rilis hanya menyertakan preview kalau bootstrap dan smoke test lulus.
Paket reguler tetap dirilis kalau preview gagal dibangun.

```sh
archive=morac-preview-X.Y.Z-x86_64-unknown-linux-gnu.tar.gz
awk -v asset="$archive" '$2 == asset' SHA256SUMS.txt | sha256sum -c - &&
mkdir -p ./morac-preview &&
tar --no-same-owner -xzf "$archive" -C ./morac-preview &&
./morac-preview/morac build main.mr -o app
```

`morac build` memakai compiler native self-hosted tanpa fallback ke Rust.
Untuk mode atau flag di luar preview, pakai perintah `mora` yang sudah ada:
`mora build --native main.mr -o app` untuk build native lewat jalur lama.

---

## 2. Daftar File di `packaging/`

- [`build-morac-preview.sh`](build-morac-preview.sh): Memverifikasi seed bootstrap dan menjalankan smoke test dari arsip yang sudah diekstrak sebelum menulis arsip rilis.
- [`build-deb.sh`](build-deb.sh): Membangun `mora_<ver>_<amd64|arm64>.deb` memakai `dpkg-deb --build --root-owner-group`.
- [`build-pacman-pkg.sh`](build-pacman-pkg.sh): Membangun `mora-<ver>-1-<x86_64|aarch64>.pkg.tar.zst` berisi `.PKGINFO`, `usr/bin/mora`, dan lisensi Apache-2.0 terkompresi `zstd`.
- [`arch/PKGBUILD`](arch/PKGBUILD) & [`arch/.SRCINFO`](arch/.SRCINFO): Paket AUR `mora-bin` (`PKGBUILD` & `.SRCINFO` terverifikasi `makepkg`; `updpkgsums` memperbarui hash dari GitHub Releases).
- [`windows/mora.iss`](windows/mora.iss): Skrip Inno Setup 6 yang menghasilkan `mora-<ver>-setup-x86_64.exe` (`PrivilegesRequired=lowest`, tambah/hapus bersih di `HKCU\Environment\Path`).
- [`homebrew/mora.rb`](homebrew/mora.rb): Formula Homebrew resmi yang sudah terbit di [`MuaraAI/homebrew-tap`](https://github.com/MuaraAI/homebrew-tap) (`brew install muaraai/tap/mora`). Di Linux x86_64 formula memasang `morac` dan penanda `mora-native-default` kalau rilis menyertakannya, jadi Homebrew ikut default yang dipromosikan.

---

## 3. Membuild Paket Secara Lokal

```bash
cargo build --release

# Paket Debian / Ubuntu (butuh dpkg-deb)
./packaging/build-deb.sh ./target/release/mora 0.4.0 amd64 ./dist

# Paket Arch / CachyOS (butuh bsdtar atau tar + zstd)
./packaging/build-pacman-pkg.sh ./target/release/mora 0.4.0 x86_64 ./dist
pacman -Qpi ./dist/mora-0.4.0-1-x86_64.pkg.tar.zst
```

---

## 4. Catatan Platform untuk `--native` di Windows

CLI kompiler & runtime `mora.exe` (`check`, `run`, `--vm`, `build`, `test`, `fmt`, `lsp`) berjalan native penuh di Windows `x86_64`. `mora build --native` dan `--shared` kini juga memancarkan threading Win32 native (`_beginthreadex` / `InitOnceExecuteOnce`) serta mendeteksi otomatis `cl` (MSVC Build Tools), `clang`, `gcc`, atau `MORA_CC` di Windows (hanya `C99_OS_RUNTIME` subproses `proc.run` yang tetap khusus POSIX).
