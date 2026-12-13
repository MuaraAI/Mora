#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
# Build the example with the shared Android package host.
set -euo pipefail
unset CDPATH

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
ANDROID_ABI="${ANDROID_ABI:-${SPIKE_ABI:-arm64}}" \
MORA_BIN="${MORA_BIN:-$repo/target/release/mora}" \
    exec "$repo/packages/platform/android/build.sh" "$here/app.mr" \
    "$here/AndroidManifest.xml" "$here/build/mora-native.apk"
