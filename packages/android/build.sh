#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
# Build a debug NativeActivity APK from a Mora entry point and an Android manifest.
set -euo pipefail
unset CDPATH

fail() { echo "error: $*" >&2; exit 1; }
if [ "$#" -ne 3 ] && { [ "$#" -ne 5 ] || [ "$4" != --assets ]; }; then
    fail "usage: $0 <app.mr> <AndroidManifest.xml> <output.apk> [--assets <directory>]"
fi

host="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
source=$1
manifest=$2
case "$source" in /*) ;; *) source="$PWD/$source" ;; esac
case "$manifest" in /*) ;; *) manifest="$PWD/$manifest" ;; esac
[ -f "$source" ] || fail "Mora entry not found: $source"
[ -f "$manifest" ] || fail "Android manifest not found: $manifest"
[[ "$3" == *.apk && ! -d "$3" ]] || fail "output must be an APK file: $3"

asset_args=()
if [ "$#" -eq 5 ]; then
    assets=$5
    [ -n "$assets" ] || fail 'assets directory is empty'
    case "$assets" in /*) ;; *) assets="$PWD/$assets" ;; esac
    while [[ "$assets" != / && "$assets" == */ ]]; do assets=${assets%/}; done
    [ -d "$assets" ] || fail "assets directory not found: $assets"
    invalid_asset="$(find -P "$assets" ! -type d ! -type f -print -quit)" ||
        fail "cannot inspect assets directory: $assets"
    [ -z "$invalid_asset" ] || fail "assets must contain only regular files and directories: $invalid_asset"
    asset_args=(-A "$assets")
fi

sdk="${ANDROID_SDK_ROOT:-${ANDROID_HOME:-$HOME/.android-sdk}}"
api="${ANDROID_API:-34}"
min_api=26
ndk="${ANDROID_NDK_HOME:-$sdk/ndk/27.0.12077973}"
build_tools="${ANDROID_BUILD_TOOLS:-$sdk/build-tools/34.0.0}"
platform="$sdk/platforms/android-$api/android.jar"
glue="$ndk/sources/android/native_app_glue"
keystore="${ANDROID_DEBUG_KEYSTORE:-$HOME/.android/debug.keystore}"
mora="$(command -v "${MORA_BIN:-mora}")" || fail "mora/morac not found (set MORA_BIN)"

[ -f "$glue/android_native_app_glue.c" ] || fail "native_app_glue not found: $glue"
[ -f "$platform" ] || fail "SDK platform not found: $platform"
[ -f "$keystore" ] || fail "debug keystore not found: $keystore"
for tool in aapt2 zipalign apksigner; do
    [ -x "$build_tools/$tool" ] || fail "build tool not found: $build_tools/$tool"
done
command -v python3 >/dev/null || fail 'python3 not found'

ime="$(python3 - "$manifest" <<'PY'
import sys
import xml.etree.ElementTree as ET

android = '{http://schemas.android.com/apk/res/android}'
root = ET.parse(sys.argv[1]).getroot()
activity = 'ai.muara.mora.android.MoraImeActivity'
package = root.get('package', '')

def activity_name(node):
    name = node.get(android + 'name', '')
    if name.startswith('.'):
        return package + name
    return name if '.' in name else f'{package}.{name}'

for app in root.findall('application'):
    if any(activity_name(node) == activity for node in app.findall('activity')):
        if app.get(android + 'hasCode') == 'false':
            sys.exit(f'error: {activity} requires android:hasCode="true"')
        print('yes')
        break
else:
    print('no')
PY
)"

abi="${ANDROID_ABI:-arm64}"
case "$abi" in
    arm64) target="aarch64-linux-android"; apk_abi="arm64-v8a" ;;
    x86_64) target="x86_64-linux-android"; apk_abi="x86_64" ;;
    *) fail "unsupported ANDROID_ABI '$abi' (use arm64 or x86_64)" ;;
esac

output_dir="$(dirname -- "$3")"
mkdir -p -- "$output_dir"
output_dir="$(cd -- "$output_dir" && pwd)"
output="$output_dir/$(basename -- "$3")"
work="$(mktemp -d "$output_dir/.mora-android.XXXXXXXX")"
trap 'rm -rf -- "$work"' EXIT
export TMPDIR="$work"
library="$work/libmora_native.so"

ANDROID_NDK_HOME="$ndk" ANDROID_API="$min_api" MORA_OPT="${MORA_OPT:--O2}" \
    "$mora" build --shared --target "$target" "$source" -o "$library" \
    --link "$host/host/bridge.c" --link "$host/host/ime.c" \
    --link "$glue/android_native_app_glue.c" \
    --link="-I$glue" --link=-landroid --link=-llog --link=-lm \
    --link=-Wl,--no-undefined --link=-Wl,-z,max-page-size=16384 \
    --link=-Wl,-z,common-page-size=16384

"$build_tools/aapt2" link -o "$work/app.apk" -I "$platform" \
    --manifest "$manifest" --min-sdk-version "$min_api" --target-sdk-version "$api" \
    "${asset_args[@]}"
if [ "$ime" = yes ]; then
    command -v javac >/dev/null || fail 'javac is needed for the IME host'
    [ -x "$build_tools/d8" ] || fail "build tool not found: $build_tools/d8"
    mkdir "$work/classes"
    javac --release 11 -classpath "$platform" -d "$work/classes" \
        "$host/host/java/ai/muara/mora/android/MoraImeActivity.java"
    "$build_tools/d8" --min-api "$min_api" --lib "$platform" --output "$work" \
        "$work/classes/ai/muara/mora/android/"*.class
fi
python3 - "$work" "$apk_abi" <<'PY'
import sys
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile

work, abi = Path(sys.argv[1]), sys.argv[2]
with ZipFile(work / 'app.apk', 'a', ZIP_DEFLATED) as archive:
    archive.write(work / 'libmora_native.so', f'lib/{abi}/libmora_native.so')
    dex = work / 'classes.dex'
    if dex.is_file():
        archive.write(dex, 'classes.dex')
PY

"$build_tools/zipalign" -f 4 "$work/app.apk" "$work/aligned.apk"
MORA_ANDROID_DEBUG_PASSWORD=android "$build_tools/apksigner" sign \
    --ks "$keystore" --ks-pass env:MORA_ANDROID_DEBUG_PASSWORD \
    --key-pass env:MORA_ANDROID_DEBUG_PASSWORD \
    --out "$work/signed.apk" "$work/aligned.apk"
"$build_tools/apksigner" verify "$work/signed.apk"
python3 -c 'import os, sys; os.replace(sys.argv[1], sys.argv[2])' "$work/signed.apk" "$output"
printf 'APK: %s\n' "$output"
