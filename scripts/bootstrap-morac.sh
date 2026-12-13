#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
# 3-stage self-hosting bootstrap & fixed-point verification for morac (compiler/src/main.mr).
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

if [ -z "${STAGE0_MORA:-}" ]; then
  if [ -x "./target/debug/mora" ]; then
    STAGE0_MORA="./target/debug/mora"
  elif command -v mora >/dev/null 2>&1; then
    STAGE0_MORA="$(command -v mora)"
  else
    echo "error: STAGE0_MORA not set and neither ./target/debug/mora nor mora in PATH found" >&2
    exit 1
  fi
fi

OUT_DIR="${OUT_DIR:-/tmp/morac-bootstrap}"
mkdir -p "$OUT_DIR"
export MORA_OPT="${MORA_OPT:--O0}"

now_ms() {
  python3 -c 'import time; print(int(time.time() * 1000))'
}

sha256_file() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  else
    shasum -a 256 "$1" | awk '{print $1}'
  fi
}

echo "=== morac 3-Stage Bootstrap ==="
echo "Stage 0: $STAGE0_MORA"
echo "Out dir: $OUT_DIR"

T_ALL_START="$(now_ms)"

# Stage 1: Stage 0 (Rust mora) builds morac_s1
T1_START="$(now_ms)"
"$STAGE0_MORA" build --native compiler/src/main.mr -o "$OUT_DIR/morac_s1"
T1_END="$(now_ms)"
echo "Stage 1 (Stage 0 -> morac_s1): $((T1_END - T1_START)) ms"

# Stage 2: morac_s1 emits C and builds morac_s2
T2_START="$(now_ms)"
"$OUT_DIR/morac_s1" emit-c compiler/src/main.mr -o "$OUT_DIR/morac_s2.c"
"$OUT_DIR/morac_s1" build compiler/src/main.mr -o "$OUT_DIR/morac_s2"
T2_END="$(now_ms)"
echo "Stage 2 (morac_s1 -> morac_s2): $((T2_END - T2_START)) ms"

# Stage 3: morac_s2 emits C and builds morac_s3
T3_START="$(now_ms)"
"$OUT_DIR/morac_s2" emit-c compiler/src/main.mr -o "$OUT_DIR/morac_s3.c"
"$OUT_DIR/morac_s2" build compiler/src/main.mr -o "$OUT_DIR/morac_s3"
T3_END="$(now_ms)"
echo "Stage 3 (morac_s2 -> morac_s3): $((T3_END - T3_START)) ms"

# Fixed-point determinism check
HASH_S2="$(sha256_file "$OUT_DIR/morac_s2.c")"
HASH_S3="$(sha256_file "$OUT_DIR/morac_s3.c")"
echo "SHA-256 morac_s2.c: $HASH_S2"
echo "SHA-256 morac_s3.c: $HASH_S3"

if [ "$HASH_S2" != "$HASH_S3" ]; then
  echo "error: fixed-point mismatch between Stage 2 and Stage 3 emitted C99!" >&2
  exit 1
fi
echo "Fixed-point verified: morac_s2.c == morac_s3.c"

# Smoke tests with Stage 3 binary
"$OUT_DIR/morac_s3" version
"$OUT_DIR/morac_s3" doctor
"$OUT_DIR/morac_s3" check examples/linear_relu.mr
"$OUT_DIR/morac_s3" fmt --check compiler/src/main.mr
"$OUT_DIR/morac_s3" build --staticlib examples/linear_relu.mr -o "$OUT_DIR/liblinear_relu.a"
test -s "$OUT_DIR/liblinear_relu.a"
"$OUT_DIR/morac_s3" test compiler/tests/v05_core_parity.mr
"$OUT_DIR/morac_s3" test compiler/tests/v06_binary_path.mr
"$OUT_DIR/morac_s3" test compiler/tests/v06_fs_crypto.mr
"$OUT_DIR/morac_s3" test compiler/tests/v06_proc_spawn.mr
"$OUT_DIR/morac_s3" check packages/ai/mcp/examples/echo_server.mr
"$OUT_DIR/morac_s3" test packages/ai/mcp/tests/mcp_e2e.mr
"$OUT_DIR/morac_s3" test packages/cli/tests/cli_test.mr
"$OUT_DIR/morac_s3" test packages/net/http/tests/http_test.mr
"$OUT_DIR/morac_s3" test packages/ai/workflow/tests/workflow_test.mr
"$OUT_DIR/morac_s3" test packages/media/tests/media_test.mr
"$OUT_DIR/morac_s3" test packages/net/redis/tests/redis_test.mr
"$OUT_DIR/morac_s3" test packages/net/postgres/tests/postgres_test.mr
"$OUT_DIR/morac_s3" test packages/ui/html/tests/html_test.mr
"$OUT_DIR/morac_s3" test packages/ai/onnxruntime/tests/onnxruntime_test.mr

# Stage 3 compiler must accept the compatibility corpus and run the raw-text
# training fixture (P0 gate, not just self-rebuild).
"$REPO_ROOT/scripts/morac-corpus.sh" "$OUT_DIR/morac_s3"
"$OUT_DIR/morac_s3" build examples/compare/training/text.mr -o "$OUT_DIR/text_fixture"
mkdir -p "$OUT_DIR/text_fixture_run"
(
  cd "$OUT_DIR/text_fixture_run"
  MORA_TEXT_FIXTURE="$REPO_ROOT/examples/compare/training/fixture.txt" \
    MORA_TEXT_MODE=full "$OUT_DIR/text_fixture" > full.log
)
grep -q '^held_out=' "$OUT_DIR/text_fixture_run/full.log"
grep -q '^completion=' "$OUT_DIR/text_fixture_run/full.log"

T_ALL_END="$(now_ms)"
echo "Total bootstrap + smoke time: $((T_ALL_END - T_ALL_START)) ms"
