#!/usr/bin/env bash
set -euo pipefail

# Zero-Rust local self-rebuild script for morac (Stage 3 Self-Hosting Cutover).
# Rebuilds compiler/src/main.mr using an existing morac binary (or Stage 0 fallback).

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

OUT_BIN="${OUT_BIN:-$HOME/.mora/bin/morac}"
MORAC_BIN="${MORAC_BIN:-}"
STAGE0_MORA="${STAGE0_MORA:-}"
MORA_OPT="${MORA_OPT:--O0}"

if [[ -z "$MORAC_BIN" ]]; then
  if [[ -x "$OUT_BIN" ]]; then
    MORAC_BIN="$OUT_BIN"
  elif command -v morac >/dev/null 2>&1; then
    MORAC_BIN="$(command -v morac)"
  fi
fi

mkdir -p "$(dirname "$OUT_BIN")"
TMP_OUT="${OUT_BIN}.tmp.$$"
trap 'rm -f "$TMP_OUT"' EXIT

START_MS=$(date +%s%3N 2>/dev/null || echo "")

if [[ -n "$MORAC_BIN" ]]; then
  echo "Rebuilding morac using $MORAC_BIN (MORA_OPT=$MORA_OPT)..."
  MORA_OPT="$MORA_OPT" "$MORAC_BIN" build compiler/src/main.mr -o "$TMP_OUT"
else
  if [[ -z "$STAGE0_MORA" ]]; then
    if [[ -x "./target/debug/mora" ]]; then
      STAGE0_MORA="./target/debug/mora"
    elif [[ -x "./target/release/mora" ]]; then
      STAGE0_MORA="./target/release/mora"
    elif command -v mora >/dev/null 2>&1; then
      STAGE0_MORA="$(command -v mora)"
    else
      echo "ERROR: No morac binary found and no Stage 0 mora binary available." >&2
      echo "Run ./scripts/bootstrap-morac.sh first or set MORAC_BIN / STAGE0_MORA." >&2
      exit 1
    fi
  fi
  echo "No existing morac found; bootstrapping via Stage 0 $STAGE0_MORA (MORA_OPT=$MORA_OPT)..."
  MORA_OPT="$MORA_OPT" "$STAGE0_MORA" build compiler/src/main.mr -o "$TMP_OUT"
fi

chmod +x "$TMP_OUT"
mv -f "$TMP_OUT" "$OUT_BIN"

END_MS=$(date +%s%3N 2>/dev/null || echo "")
if [[ -n "$START_MS" && -n "$END_MS" ]]; then
  echo "Built $OUT_BIN in $((END_MS - START_MS)) ms"
else
  echo "Built $OUT_BIN"
fi

"$OUT_BIN" version
"$OUT_BIN" doctor
