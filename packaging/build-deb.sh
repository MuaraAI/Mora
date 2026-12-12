#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
set -euo pipefail

if [ "$#" -ne 4 ] && [ "$#" -ne 5 ]; then
  echo "Usage: $0 <binary_path> <version> <deb_arch: amd64|arm64> <output_dir> [morac_path]" >&2
  exit 1
fi

BIN_PATH="$1"
VERSION="${2#v}"
DEB_ARCH="$3"
OUT_DIR="$4"
MORAC_PATH="${5:-}"

[ -f "$BIN_PATH" ] || { echo "error: binary not found at $BIN_PATH" >&2; exit 1; }
case "$DEB_ARCH" in
  amd64|arm64) ;;
  *) echo "error: unsupported Debian architecture '$DEB_ARCH' (use amd64 or arm64)" >&2; exit 1 ;;
esac

if [ -n "$MORAC_PATH" ]; then
  [ -f "$MORAC_PATH" ] || { echo "error: morac binary not found at $MORAC_PATH" >&2; exit 1; }
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
WORK_DIR="$(mktemp -d)"
trap 'rm -rf "$WORK_DIR"' EXIT

PKG_ROOT="${WORK_DIR}/mora_${VERSION}_${DEB_ARCH}"
mkdir -p "${PKG_ROOT}/DEBIAN" "${PKG_ROOT}/usr/bin" "${PKG_ROOT}/usr/share/doc/mora" "$OUT_DIR"

install -m 0755 "$BIN_PATH" "${PKG_ROOT}/usr/bin/mora"
install -m 0644 "${REPO_ROOT}/LICENSE" "${PKG_ROOT}/usr/share/doc/mora/LICENSE"
install -m 0644 "${REPO_ROOT}/NOTICE" "${PKG_ROOT}/usr/share/doc/mora/NOTICE"
if [ -n "$MORAC_PATH" ]; then
  install -m 0755 "$MORAC_PATH" "${PKG_ROOT}/usr/bin/morac"
  printf 'morac\n' > "${PKG_ROOT}/usr/bin/mora-native-default"
  chmod 0644 "${PKG_ROOT}/usr/bin/mora-native-default"
fi

INSTALLED_SIZE="$(du -sk "${PKG_ROOT}/usr" | awk '{print $1}')"

cat > "${PKG_ROOT}/DEBIAN/control" <<EOF
Package: mora
Version: ${VERSION}
Section: devel
Priority: optional
Architecture: ${DEB_ARCH}
Installed-Size: ${INSTALLED_SIZE}
Depends: libc6
Maintainer: MuaraAI <admin@muaraai.com>
Homepage: https://github.com/MuaraAI/Mora
Description: AI-first programming language with compile-time tensor shapes and native C99 auto-SIMD AOT
 Mora (.mr) unifies compile-time tensor shape verification, reverse-mode autograd,
 7 Transformer primitives, quantized GGUF v2/v3 loading, Python and C ABI FFI,
 structured AI agent primitives, a Bytecode VM (--vm), and native C99 auto-SIMD AOT (--native).
EOF

chmod 0755 "${PKG_ROOT}/DEBIAN"
chmod 0644 "${PKG_ROOT}/DEBIAN/control"

OUT_FILE="${OUT_DIR%/}/mora_${VERSION}_${DEB_ARCH}.deb"
dpkg-deb --build --root-owner-group "$PKG_ROOT" "$OUT_FILE"
echo "Built Debian package: $OUT_FILE"
