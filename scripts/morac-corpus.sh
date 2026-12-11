#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
# Compile (and optionally run) the morac compatibility corpus.
# Usage: scripts/morac-corpus.sh <path-to-morac>
set -euo pipefail

if [ "$#" -ne 1 ]; then
  echo "usage: $0 <path-to-morac>" >&2
  exit 2
fi

morac="$1"
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
corpus="$repo/compiler/corpus"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

[ -x "$morac" ] || { echo "error: not executable: $morac" >&2; exit 2; }
[ -d "$corpus/pass" ] && [ -d "$corpus/unsupported" ] || { echo "error: corpus directories missing" >&2; exit 2; }

version="$("$morac" version 2>&1 | head -1)"
echo "morac corpus: $version"

pass=0
fail=0

fail_case() {
  echo "FAIL $1: $2"
  fail=$((fail + 1))
}

for src in "$corpus"/pass/*.mr "$corpus"/pass/*/main.mr; do
  [ -f "$src" ] || continue
  name="${src#"$corpus/pass/"}"
  out="$work/${name//\//_}"
  marker="$(grep -m1 '^// corpus-run: ' "$src" || true)"
  if [ -z "${marker:-}" ]; then
    echo "PASS $name (check)"
    pass=$((pass + 1))
    continue
  fi
  expect="${marker#// corpus-run: }"
  if ! log="$("$morac" build "$src" -o "$out" 2>&1)"; then
    fail_case "$name" "build failed: ${log//$'\n'/ | }"
    continue
  fi
  if ! actual="$(cd "$work" && "$out" 2>&1)"; then
    fail_case "$name" "run failed: ${actual//$'\n'/ | }"
    continue
  fi
  case "$actual" in
    *"$expect"*) echo "PASS $name (run)"; pass=$((pass + 1)) ;;
    *) fail_case "$name" "stdout missing '$expect': ${actual//$'\n'/ | }" ;;
  esac
done

for src in "$corpus"/unsupported/*.mr; do
  [ -f "$src" ] || continue
  name="unsupported/${src##*/}"
  needle="$(grep -m1 '^// corpus-error: ' "$src" || true)"
  needle="${needle#// corpus-error: }"
  if [ -z "$needle" ]; then
    fail_case "$name" "missing '// corpus-error:' marker"
    continue
  fi
  if log="$("$morac" check "$src" 2>&1)"; then
    fail_case "$name" "unexpectedly compiled"
    continue
  fi
  case "$log" in
    *"$needle"*) echo "PASS $name (rejected)"; pass=$((pass + 1)) ;;
    *) fail_case "$name" "expected error containing '$needle': ${log//$'\n'/ | }" ;;
  esac
done

echo "corpus result: $pass passed, $fail failed"
[ "$fail" -eq 0 ]
