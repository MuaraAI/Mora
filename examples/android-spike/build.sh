#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
# Build the Android ABI spike APK without Gradle.
# Requires: Android SDK platform 34, build-tools 34.0.0, NDK 27.0.12077973,
# a host `mora` binary with --shared support, and JDK 17+.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
sdk="${ANDROID_SDK_ROOT:-${ANDROID_HOME:-$HOME/.android-sdk}}"
api="${ANDROID_API:-34}"
ndk="${ANDROID_NDK_HOME:-$sdk/ndk/27.0.12077973}"
build_tools="${ANDROID_BUILD_TOOLS:-$sdk/build-tools/34.0.0}"
platform="$sdk/platforms/android-$api/android.jar"
abi="${SPIKE_ABI:-x86_64}"
mora="${MORA_BIN:-$repo/target/release/mora}"

fail() { echo "error: $*" >&2; exit 1; }

[ -d "$ndk" ] || fail "NDK not found at $ndk (set ANDROID_NDK_HOME)"
[ -f "$platform" ] || fail "platform android-$api not found (set ANDROID_API or ANDROID_SDK_ROOT)"
[ -d "$build_tools" ] || fail "build-tools 34.0.0 not found at $build_tools"
[ -x "$mora" ] || fail "host mora binary not found at $mora (set MORA_BIN)"
command -v javac >/dev/null || fail "javac is required"
java_home="$(dirname "$(dirname "$(readlink -f "$(command -v javac)")")")"

case "$abi" in
  x86_64) triple="x86_64-linux-android$api"; pkg="x86_64" ;;
  arm64) triple="aarch64-linux-android$api"; pkg="arm64-v8a" ;;
  *) fail "unsupported SPIKE_ABI '$abi' (use x86_64 or arm64)" ;;
esac

work="$here/build"
rm -rf "$work"
mkdir -p "$work/apk/lib/$pkg" "$work/classes" "$work/dex" "$work/gen"
toolchain="$ndk/toolchains/llvm/prebuilt/linux-x86_64/bin"
[ -x "$toolchain/$triple-clang" ] || fail "NDK compiler missing: $toolchain/$triple-clang"

cat > "$work/ndk-cc.sh" <<EOF
#!/bin/sh
exec "$toolchain/$triple-clang" "\$@"
EOF
chmod +x "$work/ndk-cc.sh"

echo "==> building libmora_abi.so ($pkg)"
lib_flags=(build --shared --emit-header "$work/libmora_abi.h")
if [[ "$(basename "$mora")" != morac* ]]; then
  lib_flags+=(--portable)
fi
MORA_CC="$work/ndk-cc.sh" MORA_OPT=-O2 \
  "$mora" "${lib_flags[@]}" "$here/lib.mr" \
  -o "$work/apk/lib/$pkg/libmora_abi.so"

echo "==> building libmora_spike.so"
"$toolchain/$triple-clang" -shared -fPIC -O2 \
  -I"$java_home/include" -I"$java_home/include/linux" \
  "$here/jni_shim.c" \
  -L"$work/apk/lib/$pkg" -lmora_abi -Wl,-rpath,'$ORIGIN' \
  -o "$work/apk/lib/$pkg/libmora_spike.so"

echo "==> compiling Java"
javac --release 11 -classpath "$platform" -d "$work/classes" "$here/MainActivity.java"

echo "==> dexing"
"$build_tools/d8" --release --lib "$platform" --min-api 26 \
  --output "$work/dex" "$work/classes/ai/muara/spike/MainActivity.class"
cp "$work/dex/classes.dex" "$work/apk/classes.dex"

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
    archive.write(os.path.join(root, "classes.dex"), "classes.dex")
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
  --out "$work/mora-spike.apk" "$work/app-aligned.apk"
"$build_tools/apksigner" verify "$work/mora-spike.apk"

echo "APK: $work/mora-spike.apk"
