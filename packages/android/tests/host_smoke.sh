#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
set -euo pipefail
unset CDPATH

package="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
sdk="${ANDROID_SDK_ROOT:-${ANDROID_HOME:-$HOME/.android-sdk}}"
build_tools="${ANDROID_BUILD_TOOLS:-$sdk/build-tools/34.0.0}"
export ANDROID_SDK_ROOT="$sdk"
export ANDROID_BUILD_TOOLS="$build_tools"
for path_var in ANDROID_SDK_ROOT ANDROID_BUILD_TOOLS ANDROID_NDK_HOME ANDROID_DEBUG_KEYSTORE MORA_BIN; do
    value="${!path_var-}"
    case "$value" in
        /* | "") ;;
        *) if [[ "$path_var" != MORA_BIN || "$value" == */* ]]; then
               printf -v "$path_var" '%s/%s' "$PWD" "$value"
           fi ;;
    esac
done
abi="${ANDROID_ABI:-arm64}"
case "$abi" in
    arm64) apk_abi=arm64-v8a ;;
    x86_64) apk_abi=x86_64 ;;
    *) echo "unsupported test ABI: $abi" >&2; exit 1 ;;
esac

work="$(cd -- "$(mktemp -d "${TMPDIR:-/tmp}/mora-host-smoke.XXXXXXXX")" && pwd)"
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/external project"
cd "$work/external project"
ln -s "$package/src" android-src
app="ai.muara.mora.hostsmoke.p${work##*.}"

cat > AndroidManifest.xml <<XML
<manifest xmlns:android="http://schemas.android.com/apk/res/android"
    package="$app" android:versionCode="7" android:versionName="0.7">
    <application android:label="Mora Host Smoke" android:hasCode="false"
        android:extractNativeLibs="true" android:theme="@android:style/Theme.Material.Light.NoActionBar">
        <activity android:name="android.app.NativeActivity" android:exported="true">
            <meta-data android:name="android.app.lib_name" android:value="mora_native" />
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
                <category android:name="android.intent.category.LAUNCHER" />
            </intent-filter>
        </activity>
    </application>
</manifest>
XML

cat > 'external app.mr' <<'MORA'
import "./android-src/canvas.mr"

fn android_start() {
    android_log("external-host-start")
}

fn android_command(cmd: i64, window: i64) {
    if window != 0 && android_command_from_raw(cmd) == AndroidCommand::InitWindow {
        let win = android_window(window)
        if canvas_begin(win) {
            let drawn = canvas_clear(win, canvas_color(32, 70, 120))
            let posted = canvas_present(win)
            android_log("external-first-frame=" + str(drawn && posted))
        }
    }
}

fn android_input(kind: i64, action: i64, x: i64, y: i64, code: i64, window: i64) {}
MORA
cp 'external app.mr' 'missing callback.mr'
cat >> 'external app.mr' <<'MORA'

fn android_text(codepoint: i64, window: i64) {}
MORA

builder="$package/build.sh"
if [ ! -x "$builder" ]; then
    echo 'FAIL: external project has no reusable Android APK builder' >&2
    exit 1
fi
apk='out/Mora Host.apk'
"$builder" 'external app.mr' AndroidManifest.xml "$apk"
"$ANDROID_BUILD_TOOLS/aapt2" dump badging "$apk" > badging.txt
grep -Fq "package: name='$app' versionCode='7'" badging.txt
grep -Fq "launchable-activity: name='android.app.NativeActivity'" badging.txt
grep -Fxq "sdkVersion:'26'" badging.txt
python3 - "$apk" "$apk_abi" <<'PY'
import sys
from zipfile import ZipFile

with ZipFile(sys.argv[1]) as archive:
    files = archive.namelist()
    libs = [name for name in files if name.startswith('lib/')]
    assert libs == [f'lib/{sys.argv[2]}/libmora_native.so'], libs
    assert not any(name.endswith('.dex') for name in files), files
PY

before="$(cksum < "$apk")"
if "$builder" 'missing callback.mr' AndroidManifest.xml "$apk" > rejected.log 2>&1; then
    echo 'FAIL: APK build accepted a missing android_text callback' >&2
    exit 1
fi
grep -Fq 'mora_android_text' rejected.log
test "$(cksum < "$apk")" = "$before"
echo "PASS: external no-DEX APK ($apk_abi), manifest metadata, and failed-build output preservation"

sed -e 's/android:hasCode="false"/android:hasCode="true"/' \
    -e 's/android\.app\.NativeActivity/ai.muara.mora.android.MoraImeActivity/' \
    AndroidManifest.xml > ImeManifest.xml
ime_apk='out/Mora IME.apk'
"$builder" 'external app.mr' ImeManifest.xml "$ime_apk"
python3 - "$ime_apk" <<'PY'
import sys
from zipfile import ZipFile

with ZipFile(sys.argv[1]) as archive:
    dex = archive.read('classes.dex')
    assert b'Lai/muara/mora/android/MoraImeActivity;' in dex
PY
echo 'PASS: IME manifest packages the shared host Activity'

if [ "${1:-}" = --device ]; then
    adb=("$ANDROID_SDK_ROOT/platform-tools/adb")
    serial="$("${adb[@]}" get-serialno | tr -d '\r')"
    adb+=(-s "$serial")
    user="$("${adb[@]}" shell am get-current-user | tr -d '\r')"
    installed="$("${adb[@]}" shell pm list packages --user "$user" "$app" | tr -d '\r')"
    if grep -Fxq "package:$app" <<< "$installed"; then
        echo "$app already installed" >&2
        exit 1
    fi
    trap '"${adb[@]}" shell pm uninstall --user "$user" "$app" >/dev/null ||
        echo "Could not remove $app from $serial" >&2; rm -rf -- "$work"' EXIT
    "${adb[@]}" install --user "$user" "$apk"
    "${adb[@]}" shell am start --user "$user" -W -n "$app/android.app.NativeActivity"
    pid="$("${adb[@]}" shell pidof "$app" | tr -d '\r')"
    for _ in {1..20}; do
        "${adb[@]}" logcat --pid "$pid" -d -s MoraNative:I > device.log
        grep -Fq 'external-first-frame=true' device.log && break
        sleep 0.25
    done
    grep -F 'external-host-start' device.log
    grep -F 'external-first-frame=true' device.log
    echo 'PASS: external Android app reached .mr entry and posted a frame'
fi
