#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
# Build a no-Java/no-Kotlin Android APK: NativeActivity + native_app_glue call
# into a .mr shared library. Requires SDK platform 34, build-tools 34.0.0,
# NDK 27.0.12077973, and a host mora/morac with --target support.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
sdk="${ANDROID_SDK_ROOT:-${ANDROID_HOME:-$HOME/.android-sdk}}"
api="${ANDROID_API:-34}"
ndk="${ANDROID_NDK_HOME:-$sdk/ndk/27.0.12077973}"
build_tools="${ANDROID_BUILD_TOOLS:-$sdk/build-tools/34.0.0}"
platform="$sdk/platforms/android-$api/android.jar"
abi="${SPIKE_ABI:-arm64}"
mora="${MORA_BIN:-$repo/target/release/mora}"

fail() { echo "error: $*" >&2; exit 1; }

[ -d "$ndk" ] || fail "NDK not found at $ndk (set ANDROID_NDK_HOME)"
[ -f "$platform" ] || fail "platform android-$api not found (set ANDROID_API or ANDROID_SDK_ROOT)"
[ -d "$build_tools" ] || fail "build-tools not found at $build_tools"
[ -x "$mora" ] || fail "host mora/morac not found at $mora (set MORA_BIN)"
[ -f "$ndk/sources/android/native_app_glue/android_native_app_glue.c" ] \
  || fail "native_app_glue missing under $ndk/sources/android/native_app_glue"

case "$abi" in
  x86_64) android_target="x86_64-linux-android"; pkg="x86_64" ;;
  arm64) android_target="aarch64-linux-android"; pkg="arm64-v8a" ;;
  *) fail "unsupported SPIKE_ABI '$abi' (use x86_64 or arm64)" ;;
esac

work="$here/build"
rm -rf "$work"
mkdir -p "$work/apk/lib/$pkg"

echo "==> building libmora_native.so ($pkg)"
ANDROID_NDK_HOME="$ndk" ANDROID_API="$api" MORA_OPT=-O2 \
  "$mora" build --shared --target "$android_target" "$here/app.mr" \
  -o "$work/apk/lib/$pkg/libmora_native.so" \
  --link "$here/bridge.c" \
  --link "$ndk/sources/android/native_app_glue/android_native_app_glue.c" \
  --link="-I$ndk/sources/android/native_app_glue" \
  --link=-landroid --link=-llog --link=-lm

echo "==> linking APK"
"$build_tools/aapt2" link -o "$work/apk/app.apk" -I "$platform" \
  --manifest "$here/AndroidManifest.xml" \
  --min-sdk-version 26 --target-sdk-version "$api" --version-code 1

python3 - "$work/apk" <<'PY'
import os
import sys
import zipfile

root = sys.argv[1]
apk = os.path.join(root, "app.apk")
with zipfile.ZipFile(apk, "a", zipfile.ZIP_DEFLATED) as archive:
    for base, _dirs, files in os.walk(os.path.join(root, "lib")):
        for name in files:
            path = os.path.join(base, name)
            archive.write(path, os.path.relpath(path, root))
PY

"$build_tools/zipalign" -f 4 "$work/apk/app.apk" "$work/app-aligned.apk"

keystore="${ANDROID_DEBUG_KEYSTORE:-$HOME/.android/debug.keystore}"
[ -f "$keystore" ] || fail "debug keystore not found at $keystore"
"$build_tools/apksigner" sign \
  --ks "$keystore" --ks-pass pass:android --key-pass pass:android \
  --out "$work/mora-native.apk" "$work/app-aligned.apk"
"$build_tools/apksigner" verify "$work/mora-native.apk"

echo "APK: $work/mora-native.apk"
