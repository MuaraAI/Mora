#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
# Build a signed NativeActivity APK from a Mora entry point and an Android manifest.
set -euo pipefail
set +x
set +a
unset CDPATH

fail() { echo "error: $*" >&2; exit 1; }
[ "$#" -ge 3 ] ||
    fail "usage: $0 <app.mr> <AndroidManifest.xml> <output.apk> [--assets <directory>] [--impersonate-lib <libcurl-impersonate.so>] [--release]"

source=$1
manifest=$2
case "$source" in /*) ;; *) source="$PWD/$source" ;; esac
case "$manifest" in /*) ;; *) manifest="$PWD/$manifest" ;; esac
[ -f "$source" ] || fail "Mora entry not found: $source"
[ -f "$manifest" ] || fail "Android manifest not found: $manifest"
[[ "$3" == *.apk && ! -d "$3" ]] || fail "output must be an APK file: $3"

destination=$3
shift 3
assets=
impersonate=
release=no
while [ "$#" -gt 0 ]; do
    case "$1" in
        --assets)
            [ "$#" -ge 2 ] && [ -n "$2" ] && [ -z "$assets" ] ||
                fail '--assets requires one directory and may only appear once'
            assets=$2
            shift
            ;;
        --impersonate-lib)
            [ "$#" -ge 2 ] && [ -n "$2" ] && [ -z "$impersonate" ] ||
                fail '--impersonate-lib requires one file and may only appear once'
            impersonate=$2
            shift
            ;;
        --release)
            [ "$release" = no ] || fail '--release may only appear once'
            release=yes
            ;;
        *) fail "unknown APK build option: $1" ;;
    esac
    shift
done

keystore="${ANDROID_DEBUG_KEYSTORE:-$HOME/.android/debug.keystore}"
signer_args=()
unset store_password key_password
if [ "$release" = yes ]; then
    keystore="${MORA_ANDROID_RELEASE_KEYSTORE:?set MORA_ANDROID_RELEASE_KEYSTORE}"
    alias="${MORA_ANDROID_RELEASE_KEY_ALIAS:?set MORA_ANDROID_RELEASE_KEY_ALIAS}"
    store_password="${MORA_ANDROID_RELEASE_STORE_PASSWORD:?set MORA_ANDROID_RELEASE_STORE_PASSWORD}"
    key_password="${MORA_ANDROID_RELEASE_KEY_PASSWORD-$store_password}"
    signer_args=(--ks-key-alias "$alias")
else
    store_password=android
    key_password=$store_password
fi
unset MORA_ANDROID_RELEASE_STORE_PASSWORD MORA_ANDROID_RELEASE_KEY_PASSWORD
host="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
[ -f "$keystore" ] || fail "keystore not found: $keystore"
[ ! "$destination" -ef "$keystore" ] || fail 'output APK must not overwrite the signing keystore'

asset_args=()
if [ -n "$assets" ]; then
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
mora="$(command -v "${MORA_BIN:-mora}")" || fail "mora/morac not found (set MORA_BIN)"
# The host needs the Rust backend (tensor builtins, extern fns); an explicit value still wins.
export MORA_NATIVE_COMPILER="${MORA_NATIVE_COMPILER:-rust}"

[ -f "$glue/android_native_app_glue.c" ] || fail "native_app_glue not found: $glue"
[ -f "$platform" ] || fail "SDK platform not found: $platform"
for tool in aapt2 zipalign apksigner; do
    [ -x "$build_tools/$tool" ] || fail "build tool not found: $build_tools/$tool"
done
command -v python3 >/dev/null || fail 'python3 not found'

ime="$(python3 - "$manifest" "$release" <<'PY'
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

apps = root.findall('application')
if sys.argv[2] == 'yes' and any(
    app.get(android + 'debuggable', 'false') != 'false' for app in apps
):
    sys.exit('error: release APK requires android:debuggable="false" or omitted')
for app in apps:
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

# libcurl-impersonate needs libc++_shared.so, which Android does not provide; the NDK has it.
impersonate_args=("" "")
if [ -n "$impersonate" ]; then
    case "$impersonate" in /*) ;; *) impersonate="$PWD/$impersonate" ;; esac
    [ -f "$impersonate" ] || fail "impersonate library not found: $impersonate"
    cxx=
    for candidate in "$ndk"/toolchains/llvm/prebuilt/*/sysroot/usr/lib/"$target"/libc++_shared.so; do
        [ -f "$candidate" ] && cxx=$candidate
    done
    [ -n "$cxx" ] || fail "libc++_shared.so not found in the NDK: $ndk"
    python3 - "$impersonate" "$abi" <<'PY'
import struct
import sys

path, abi = sys.argv[1], sys.argv[2]
want = {'arm64': 183, 'x86_64': 62}[abi]
with open(path, 'rb') as lib:
    head = lib.read(64)
    if len(head) < 64 or head[:4] != b'\x7fELF' or head[4] != 2 or head[5] != 1:
        sys.exit(f'error: {path} is not a 64-bit little-endian ELF library')
    machine = struct.unpack_from('<H', head, 18)[0]
    if machine != want:
        sys.exit(f'error: {path} is not built for {abi} (ELF machine {machine}, expected {want})')
    phoff = struct.unpack_from('<Q', head, 32)[0]
    phentsize, phnum = struct.unpack_from('<HH', head, 54)
    lib.seek(phoff)
    aligns = []
    for _ in range(phnum):
        header = lib.read(phentsize)
        if struct.unpack_from('<I', header, 0)[0] == 1:
            aligns.append(struct.unpack_from('<Q', header, 48)[0])
if aligns and min(aligns) < 16384:
    print(f'warning: {path} is aligned to {min(aligns)} bytes; devices with 16 KiB pages cannot load it',
          file=sys.stderr)
PY
    impersonate_args=("$impersonate" "$cxx")
fi

output_dir="$(dirname -- "$destination")"
mkdir -p -- "$output_dir"
output_dir="$(cd -- "$output_dir" && pwd)"
output="$output_dir/$(basename -- "$destination")"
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
python3 - "$work" "$apk_abi" "$release" "$keystore" "${impersonate_args[@]}" <<'PY'
import sys
from hashlib import sha256
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile

def digest_of(stream):
    digest = sha256()
    for chunk in iter(lambda: stream.read(65536), b''):
        digest.update(chunk)
    return digest.digest()

work, abi = Path(sys.argv[1]), sys.argv[2]
with ZipFile(work / 'app.apk', 'a', ZIP_DEFLATED) as archive:
    if sys.argv[3] == 'yes':
        keystore = Path(sys.argv[4])
        size = keystore.stat().st_size
        candidates = [entry for entry in archive.infolist()
                      if entry.filename.startswith('assets/') and entry.file_size == size]
        if candidates:
            with keystore.open('rb') as key:
                digest = digest_of(key)
            for entry in candidates:
                with archive.open(entry) as asset:
                    if digest_of(asset) == digest:
                        sys.exit('error: release keystore must not be included in APK assets')
    archive.write(work / 'libmora_native.so', f'lib/{abi}/libmora_native.so')
    if sys.argv[5]:
        archive.write(sys.argv[5], f'lib/{abi}/libcurl-impersonate.so')
        archive.write(sys.argv[6], f'lib/{abi}/libc++_shared.so')
    dex = work / 'classes.dex'
    if dex.is_file():
        archive.write(dex, 'classes.dex')
PY

"$build_tools/zipalign" -f 4 "$work/app.apk" "$work/aligned.apk"
MORA_ANDROID_SIGN_STORE="$store_password" MORA_ANDROID_SIGN_KEY="$key_password" \
    "$build_tools/apksigner" sign --ks "$keystore" "${signer_args[@]}" \
    --ks-pass env:MORA_ANDROID_SIGN_STORE --key-pass env:MORA_ANDROID_SIGN_KEY \
    --out "$work/signed.apk" "$work/aligned.apk"
"$build_tools/apksigner" verify "$work/signed.apk"
python3 -c 'import os, sys; os.replace(sys.argv[1], sys.argv[2])' "$work/signed.apk" "$output"
printf 'APK: %s\n' "$output"
