#!/usr/bin/env sh
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
set -eu

REPO="${MORA_REPO:-MuaraAI/Mora}"
VERSION="${MORA_VERSION:-latest}"
INSTALL_DIR="${MORA_INSTALL_DIR:-}"
RELEASE_BASE_URL="${MORA_RELEASE_BASE_URL:-}"
UNINSTALL=0

usage() {
  cat <<'EOF'
Mora (.mr) Installer

Usage:
  install.sh [--version vX.Y.Z | --dev | --nightly] [--dir /path/to/bin] [--uninstall] [-h|--help]

Environment variables:
  MORA_VERSION           Target release tag (default: latest; or dev/nightly for pre-releases)
  MORA_INSTALL_DIR       Target bin directory (default: ~/.local/bin, or /usr/local/bin for root)
  MORA_RELEASE_BASE_URL  Override base URL (uses <base>/<version>/<asset>; for mirrors/tests)
  MORA_REPO              GitHub repository slug (default: MuaraAI/Mora)
EOF
}

log() {
  printf '%s\n' "$*"
}

err() {
  printf 'error: %s\n' "$*" >&2
  exit 1
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    -v|--version)
      [ "$#" -ge 2 ] || err "$1 requires a version argument"
      VERSION="$2"
      shift 2
      ;;
    --dev|--nightly)
      VERSION="dev"
      shift
      ;;
    -d|--dir)
      [ "$#" -ge 2 ] || err "$1 requires a directory argument"
      INSTALL_DIR="$2"
      shift 2
      ;;
    --uninstall)
      UNINSTALL=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      err "unknown argument: $1 (run with --help)"
      ;;
  esac
done

if [ -z "$INSTALL_DIR" ]; then
  if [ "$(id -u)" -eq 0 ]; then
    INSTALL_DIR="/usr/local/bin"
  else
    INSTALL_DIR="${HOME}/.local/bin"
  fi
fi

TARGET_BIN="${INSTALL_DIR}/mora"

if [ "$UNINSTALL" -eq 1 ]; then
  REMOVED_ANY=0
  for bin_name in mora mora-rt mora-rt-slim morac mora-native-default; do
    BIN_PATH="${INSTALL_DIR}/${bin_name}"
    if [ -f "$BIN_PATH" ] || [ -L "$BIN_PATH" ]; then
      rm -f "$BIN_PATH"
      log "Removed ${BIN_PATH}"
      REMOVED_ANY=1
    fi
  done
  if [ "$REMOVED_ANY" -eq 0 ]; then
    log "Mora is not installed at ${TARGET_BIN}"
  fi
  exit 0
fi

OS_RAW="$(uname -s)"
ARCH_RAW="$(uname -m)"

case "$OS_RAW" in
  Linux) OS_TRIPLE="unknown-linux-gnu" ;;
  Darwin) OS_TRIPLE="apple-darwin" ;;
  *) err "unsupported operating system: ${OS_RAW} (use install.ps1 on Windows)" ;;
esac

case "$ARCH_RAW" in
  x86_64|amd64) ARCH_TRIPLE="x86_64" ;;
  aarch64|arm64) ARCH_TRIPLE="aarch64" ;;
  *) err "unsupported CPU architecture: ${ARCH_RAW}" ;;
esac

TARGET="${ARCH_TRIPLE}-${OS_TRIPLE}"

download() {
  src_url="$1"
  dst_path="$2"
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL --retry 3 "$src_url" -o "$dst_path"
  elif command -v wget >/dev/null 2>&1; then
    wget -qO "$dst_path" "$src_url"
  else
    err "curl or wget is required to download Mora"
  fi
}

resolve_latest_tag() {
  latest_url="https://github.com/${REPO}/releases/latest"
  if command -v curl >/dev/null 2>&1; then
    final_url="$(curl -fsSLI -o /dev/null -w '%{url_effective}' "$latest_url")" || err "failed to resolve latest release from ${latest_url}"
  elif command -v wget >/dev/null 2>&1; then
    final_url="$(wget --max-redirect=5 --spider -S "$latest_url" 2>&1 | awk '/^  Location:/ {loc=$2} END {print loc}' | tr -d '\r')"
    [ -n "$final_url" ] || err "failed to resolve latest release from ${latest_url}"
  else
    err "curl or wget is required to resolve the latest release"
  fi
  tag="${final_url##*/}"
  [ -n "$tag" ] && [ "$tag" != "latest" ] || err "could not parse tag name from ${final_url}"
  printf '%s' "$tag"
}

resolve_prerelease_tag() {
  api_url="https://api.github.com/repos/${REPO}/releases?per_page=20"
  if command -v curl >/dev/null 2>&1; then
    rel_json="$(curl -fsSL -H 'Accept: application/vnd.github+json' "$api_url")" || err "failed to query releases from ${api_url}"
  elif command -v wget >/dev/null 2>&1; then
    rel_json="$(wget -qO- --header='Accept: application/vnd.github+json' "$api_url")" || err "failed to query releases from ${api_url}"
  else
    err "curl or wget is required to resolve pre-release tag"
  fi
  tag="$(printf '%s' "$rel_json" | tr '\n' ' ' | grep -oE '"tag_name"[[:space:]]*:[[:space:]]*"[^"]+"|"prerelease"[[:space:]]*:[[:space:]]*(true|false)' | awk '
    /^"tag_name"/ {
      t = $0
      sub(/^"tag_name"[[:space:]]*:[[:space:]]*"/, "", t)
      sub(/"$/, "", t)
    }
    /^"prerelease":[[:space:]]*true/ {
      if (t != "") { print t; exit }
    }
  ')"
  [ -n "$tag" ] || err "no pre-release (-dev/-alpha/-beta/-rc) found in ${REPO}"
  printf '%s' "$tag"
}

if [ "$VERSION" = "latest" ]; then
  [ -z "$RELEASE_BASE_URL" ] || err "MORA_RELEASE_BASE_URL requires an explicit --version tag (or MORA_VERSION)"
  VERSION="$(resolve_latest_tag)"
elif [ "$VERSION" = "dev" ] || [ "$VERSION" = "nightly" ]; then
  [ -z "$RELEASE_BASE_URL" ] || err "MORA_RELEASE_BASE_URL requires an explicit --version tag (or MORA_VERSION)"
  VERSION="$(resolve_prerelease_tag)"
fi

case "$VERSION" in
  v*) VER_NUM="${VERSION#v}" ;;
  *)
    VER_NUM="$VERSION"
    VERSION="v${VERSION}"
    ;;
esac

ASSET="mora-${VER_NUM}-${TARGET}.tar.gz"

if [ -n "$RELEASE_BASE_URL" ]; then
  BASE="${RELEASE_BASE_URL%/}/${VERSION}"
else
  BASE="https://github.com/${REPO}/releases/download/${VERSION}"
fi

ASSET_URL="${BASE}/${ASSET}"
SUMS_URL="${BASE}/SHA256SUMS.txt"

TMP_DIR="$(mktemp -d 2>/dev/null || mktemp -d -t mora-install)"
cleanup() {
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT INT TERM

log "Installing Mora ${VERSION} (${TARGET}) into ${INSTALL_DIR}..."
download "$ASSET_URL" "${TMP_DIR}/${ASSET}" || err "failed to download ${ASSET_URL}"
download "$SUMS_URL" "${TMP_DIR}/SHA256SUMS.txt" || err "failed to download ${SUMS_URL}"

EXPECTED_SHA="$(awk -v file="$ASSET" '$2 == file || $2 == ("*" file) { print $1; exit }' "${TMP_DIR}/SHA256SUMS.txt")"
[ -n "$EXPECTED_SHA" ] || err "checksum entry for ${ASSET} not found in SHA256SUMS.txt"

if command -v sha256sum >/dev/null 2>&1; then
  ACTUAL_SHA="$(sha256sum "${TMP_DIR}/${ASSET}" | awk '{print $1}')"
elif command -v shasum >/dev/null 2>&1; then
  ACTUAL_SHA="$(shasum -a 256 "${TMP_DIR}/${ASSET}" | awk '{print $1}')"
else
  err "sha256sum or shasum is required to verify download integrity"
fi

if [ "$ACTUAL_SHA" != "$EXPECTED_SHA" ]; then
  err "SHA-256 mismatch for ${ASSET} (expected ${EXPECTED_SHA}, got ${ACTUAL_SHA})"
fi
log "Verified SHA-256: ${ACTUAL_SHA}"

mkdir -p "${TMP_DIR}/unpack" "$INSTALL_DIR"
tar -xzf "${TMP_DIR}/${ASSET}" -C "${TMP_DIR}/unpack"

[ -f "${TMP_DIR}/unpack/mora" ] || err "archive ${ASSET} did not contain expected 'mora' binary"
TMP_DST="${TMP_DIR}/mora.stage"
cp "${TMP_DIR}/unpack/mora" "$TMP_DST"
chmod 755 "$TMP_DST"
mv -f "$TMP_DST" "$TARGET_BIN"

for rt_name in mora-rt mora-rt-slim; do
  if [ -f "${TMP_DIR}/unpack/${rt_name}" ]; then
    RT_STAGE="${TMP_DIR}/${rt_name}.stage"
    cp "${TMP_DIR}/unpack/${rt_name}" "$RT_STAGE"
    chmod 755 "$RT_STAGE"
    mv -f "$RT_STAGE" "${INSTALL_DIR}/${rt_name}"
    log "Installed runtime: ${INSTALL_DIR}/${rt_name}"
  fi
done

for extra_name in morac mora-native-default; do
  if [ -f "${TMP_DIR}/unpack/${extra_name}" ]; then
    EXTRA_STAGE="${TMP_DIR}/${extra_name}.stage"
    cp "${TMP_DIR}/unpack/${extra_name}" "$EXTRA_STAGE"
    if [ "$extra_name" = "mora-native-default" ]; then
      chmod 644 "$EXTRA_STAGE"
    else
      chmod 755 "$EXTRA_STAGE"
    fi
    mv -f "$EXTRA_STAGE" "${INSTALL_DIR}/${extra_name}"
    log "Installed: ${INSTALL_DIR}/${extra_name}"
  fi
done

log "Installed: ${TARGET_BIN}"
if "$TARGET_BIN" --version >/dev/null 2>&1; then
  log "Version: $("$TARGET_BIN" --version)"
fi

case ":${PATH}:" in
  *":${INSTALL_DIR}:"*) ;;
  *)
    log ""
    log "Add ${INSTALL_DIR} to your PATH to invoke 'mora' directly:"
    log "  export PATH=\"${INSTALL_DIR}:\$PATH\""
    ;;
esac
