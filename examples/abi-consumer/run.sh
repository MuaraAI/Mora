#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
# Build the exported .mr library and the second Mora consumer, then run it.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
mo="${MORA_BIN:-${MORAC_BIN:-morac}}"
[ -x "$mo" ] || command -v "$mo" >/dev/null || mo="$repo/target/release/morac"
[ -x "$mo" ] || command -v "$mo" >/dev/null || {
  echo "error: morac not found; set MORA_BIN or MORAC_BIN" >&2
  exit 1
}

work="$here/build"
rm -rf "$work"
mkdir -p "$work"
lib="$work/libmora_abi.so"

"$mo" build --shared "$repo/examples/android-spike/lib.mr" -o "$lib"
"$mo" build "$here/main.mr" --link "$lib" -o "$work/consumer"

LD_LIBRARY_PATH="$work${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" "$work/consumer"
