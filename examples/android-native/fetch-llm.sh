#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
# Fetch the TinyStories-656K GGUF (Apache-2.0, raincandy-u) and write its vocab as APK assets.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
out="$here/build/assets"
url="https://huggingface.co/raincandy-u/TinyStories-656K-Q8_0-GGUF/resolve/main/tinystories-656k-q8_0.gguf"
mkdir -p "$out"
[ -f "$out/model.gguf" ] || curl -fsSL -o "$out/model.gguf" "$url"
python3 - "$out/model.gguf" "$out/vocab.txt" <<'PY'
import struct, sys
data = open(sys.argv[1], "rb").read()
pos = 0
def take(fmt):
    global pos
    v = struct.unpack_from(fmt, data, pos); pos += struct.calcsize(fmt); return v[0]
def string():
    n = take("<Q"); global pos
    s = data[pos:pos + n].decode(); pos += n; return s
SIZES = {0: "B", 1: "b", 2: "H", 3: "h", 4: "I", 5: "i", 6: "f", 7: "?", 10: "Q", 11: "q", 12: "d"}
def value(t):
    if t in SIZES: return take("<" + SIZES[t])
    if t == 8: return string()
    if t == 9:
        et, n = take("<I"), take("<Q")
        return [value(et) for _ in range(n)]
    raise SystemExit(f"unsupported GGUF value type {t}")
assert data[:4] == b"GGUF"
pos = 8
n_tensors, n_kv = take("<Q"), take("<Q")
tokens = None
for _ in range(n_kv):
    key, t = string(), take("<I")
    v = value(t)
    if key == "tokenizer.ggml.tokens": tokens = v
if tokens is None: raise SystemExit("no tokenizer.ggml.tokens")
open(sys.argv[2], "w", encoding="utf-8").write("\n".join(t.replace("\\", "\\\\").replace("\n", "\\n") for t in tokens))
PY
cp "$here/sample.png" "$out/sample.png"
echo "assets: $out"
