#!/bin/sh
# Run `mora pkg check` on every package in place and again on a lone copy, so a hidden
# import of a sibling folder fails here instead of for the first user. Usage: MORA_BIN=... sh scripts/check-packages-isolated.sh
set -u
root="$(cd "$(dirname "$0")/.." && pwd)"
MORA_BIN="${MORA_BIN:-mora}"
case "$MORA_BIN" in */*) MORA_BIN="$(cd "$root" && cd "$(dirname "$MORA_BIN")" && pwd)/$(basename "$MORA_BIN")" ;; esac
scratch="$(mktemp -d)"
trap 'rm -rf -- "$scratch"' EXIT
fail=0
kind_of() { grep -E "^$1 " "$root/packages/isolation-exceptions.txt" | awk '{print $2}'; }
for manifest in $(cd "$root" && find packages -name mora.toml | sort); do
  dir="$(dirname "$manifest")"
  kind="$(kind_of "$dir")"
  [ "$kind" = "morac-only" ] && { echo "skip  $dir (morac-only)"; continue; }
  if ! (cd "$root" && "$MORA_BIN" pkg check --manifest "$manifest" >/dev/null 2>&1); then
    echo "FAIL  $dir (in repo)"; fail=1; continue
  fi
  [ "$kind" = "monorepo-only" ] && { echo "ok    $dir (repo only)"; continue; }
  copy="$scratch/$(echo "$dir" | tr / _)"
  cp -R "$root/$dir" "$copy"
  if (cd "$copy" && "$MORA_BIN" pkg check --manifest mora.toml >/dev/null 2>&1); then
    echo "ok    $dir"
  else
    echo "FAIL  $dir (alone: imports something outside its folder?)"; fail=1
  fi
done
exit $fail
