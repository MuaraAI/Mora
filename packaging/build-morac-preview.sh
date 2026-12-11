#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
set -euo pipefail

if [ "$#" -lt 1 ] || [ "$#" -gt 2 ]; then
  echo "Usage: $0 <output.tar.gz> [cached-stage0.tar.gz]" >&2
  exit 1
fi
if [ "$(uname -s)/$(uname -m)" != Linux/x86_64 ]; then
  echo "error: morac preview packaging requires Linux x86_64" >&2
  exit 1
fi

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
seed="${2:-$work/seed.tar.gz}"
seed_sha256=e544189173c9e04590cbb0861426e14261112ccad01b1e1cc3773eb280483500
if [ "$#" -eq 1 ]; then
  curl -fsSL --retry 2 --max-time 120 \
    https://github.com/MuaraAI/Mora/releases/download/v0.5.0/mora-0.5.0-x86_64-unknown-linux-gnu.tar.gz \
    -o "$seed"
fi
actual=$(sha256sum < "$seed")
if [ "${actual%% *}" != "$seed_sha256" ]; then
  echo "error: Mora v0.5.0 Stage 0 archive checksum mismatch" >&2
  exit 1
fi
tar -xzf "$seed" -C "$work" mora

STAGE0_MORA="$work/mora" OUT_DIR="$work/bootstrap" "$repo/scripts/bootstrap-morac.sh"

mkdir -p "$work/stage" "$work/smoke"
install -m 755 "$work/bootstrap/morac_s3" "$work/stage/morac"
install -m 644 "$repo/LICENSE" "$repo/NOTICE" "$work/stage/"
tar -C "$work/stage" -czf "$work/preview.tar.gz" morac LICENSE NOTICE
tar -xzf "$work/preview.tar.gz" -C "$work/smoke"

(
  cd "$work/smoke"
  ./morac version
  fixture="$repo/examples/compare/training"
  ./morac build "$fixture/text.mr" -o text
  export MORA_TEXT_FIXTURE="$fixture/fixture.txt" MORA_TEXT_PROMPT=Pagi
  unset MORA_TEXT_CKPT MORA_TEXT_MODEL
  MORA_TEXT_MODE=train ./text > train.log
  MORA_TEXT_MODE=resume ./text > resume.log
  MORA_TEXT_MODE=gen ./text > gen.log
  grep -qx 'saved step=20' train.log
  grep -qx 'saved step=45' resume.log
  for field in prompt_ids output_ids completion; do
    grep "^$field=." resume.log > before
    grep "^$field=." gen.log > after
    cmp before after
  done
)

mkdir -p "$(dirname "$1")"
mv -T -- "$work/preview.tar.gz" "$1"
printf 'Built and smoke-tested morac preview: %s\n' "$1"
