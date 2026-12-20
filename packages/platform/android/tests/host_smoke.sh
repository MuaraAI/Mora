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
ime_app="${app}.ime"
mkdir -p 'fixture assets/nested'
printf '\000\377Mora\n' > 'fixture assets/nested/seed.bin'
touch 'fixture assets/empty.txt'
python3 -c 'print("mora asset " * 500 + "end", end="")' > 'fixture assets/compressed.txt'
truncate -s "$((16 * 1024 * 1024 + 1))" 'fixture assets/oversized.bin'

cat > AndroidManifest.xml <<XML
<manifest xmlns:android="http://schemas.android.com/apk/res/android"
    package="$app" android:versionCode="7" android:versionName="0.7">
    <uses-permission android:name="android.permission.INTERNET" />
    <uses-permission android:name="android.permission.CAMERA" />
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
import "./android-src/storage.mr"
import "./android-src/services.mr"
import "./android-src/insets.mr"
import "./android-src/store.mr"

fn android_start() {
    android_log("external-host-start")
    let permission = "android.permission.INTERNET"
    let state = android_permission_check(permission)
    if state == AndroidPermission::Unavailable {
        assert(!android_permission_request(permission))
        assert(android_clipboard_read().is_none())
        assert(!android_clipboard_write("unsupported"))
    } else {
        assert(state == AndroidPermission::Granted)
    }
    let seed = android_asset_read("nested/seed.bin")
    assert_eq(seed.unwrap_or(bytes.alloc(0)).to_hex(), "00ff4d6f72610a")
    let empty = android_asset_read("empty.txt")
    assert(empty.is_ok() && empty.unwrap_or(bytes.from_str("not empty")).len() == 0)
    let compressed = android_asset_read("compressed.txt")
    let decoded = compressed.unwrap_or(bytes.alloc(0))
    assert_eq(decoded.len(), 5503)
    assert_eq(decoded.slice(5500, 5503).to_hex(), "656e64")
    assert(android_asset_read("missing.bin").is_err())
    assert(android_asset_read("nested/../nested/seed.bin").is_err())
    assert(android_asset_read("oversized.bin").is_err())
    android_log("external-assets-ok")

    let directory = android_private_files_dir().unwrap_or("")
    assert(directory != "")
    let draft = directory + "/draft.txt"
    if fs.exists(draft) {
        assert_eq(fs.read(draft), "draft survives restart")
        android_log("external-draft-restored")
    } else {
        fs.write(draft, "draft survives restart")
        android_log("external-draft-saved")
    }
}

fn android_command(cmd: i64, window: i64) {
    let tracked = android_state_apply(android_state_unpack(store_get(1)), android_command_from_raw(cmd))
    let _ = store_set(1, android_state_pack(tracked))
    android_log("external-lifecycle=" + android_lifecycle_name(tracked.lifecycle) +
        " window=" + str(tracked.has_window) + " focus=" + str(tracked.focused) +
        " draw=" + str(android_can_draw(tracked)))
    if window != 0 && android_can_draw(tracked) {
        let bounds = android_window(window)
        let inset = android_insets()
        let safe = android_safe_rect(bounds, inset)
        android_log("external-window=" + str(bounds.width) + "x" + str(bounds.height) +
            " insets=" + str(inset.left) + "," + str(inset.top) + "," + str(inset.right) + "," + str(inset.bottom) +
            " safe=" + str(safe.x) + "," + str(safe.y) + "," + str(safe.w) + "," + str(safe.h))
    }
    if android_command_from_raw(cmd) == AndroidCommand::PermissionResult {
        let result = android_permission_result()
        if result == AndroidPermission::Granted {
            android_log("external-permission-result=granted")
        } else if result == AndroidPermission::Denied {
            android_log("external-permission-result=denied")
        }
    }
    if window != 0 && android_command_from_raw(cmd) == AndroidCommand::InitWindow {
        let win = android_window(window)
        let began = canvas_begin(win)
        android_log("external-init-window began=" + str(began))
        if began {
            let drawn = canvas_clear(win, canvas_color(32, 70, 120))
            let posted = canvas_present(win)
            android_log("external-first-frame=" + str(drawn && posted))
        }
    }
}

fn android_input(kind: i64, action: i64, x: i64, y: i64, code: i64, window: i64) {
    if kind == 1 && action == 0 && code == 32 {
        let sample = "Mora café 日本語 🚀"
        assert(android_clipboard_write(sample))
        assert_eq(android_clipboard_read().unwrap_or(""), sample)
        assert(android_clipboard_write(""))
        assert_eq(android_clipboard_read().unwrap_or("missing"), "")
        android_log("external-clipboard-roundtrip")
    }
    if kind == 2 && action == 1 &&
        android_permission_check("android.permission.CAMERA") == AndroidPermission::Denied {
        assert(android_permission_request("android.permission.CAMERA"))
        assert(!android_permission_request("android.permission.CAMERA"))
    }
}
MORA
cp 'external app.mr' 'missing callback.mr'
cat >> 'external app.mr' <<'MORA'

fn android_text(codepoint: i64, window: i64) {}
MORA

builder="$package/build.sh"
release_args=()
if [[ "${1:-}" == --release || "${1:-}" == --release-device ]]; then
    export MORA_ANDROID_RELEASE_KEYSTORE="$work/test release.jks"
    export MORA_ANDROID_RELEASE_KEY_ALIAS=mora-smoke
    export MORA_ANDROID_RELEASE_STORE_PASSWORD
    MORA_ANDROID_RELEASE_STORE_PASSWORD="$(openssl rand -hex 24)"
    unset MORA_ANDROID_RELEASE_KEY_PASSWORD
    keytool -genkeypair -storetype JKS -keystore "$MORA_ANDROID_RELEASE_KEYSTORE" \
        -alias "$MORA_ANDROID_RELEASE_KEY_ALIAS" -keyalg RSA -keysize 2048 \
        -validity 2 -dname 'CN=Mora APK Smoke' \
        -storepass:env MORA_ANDROID_RELEASE_STORE_PASSWORD \
        -keypass:env MORA_ANDROID_RELEASE_STORE_PASSWORD >/dev/null 2>&1
    expected_cert="$(keytool -exportcert -alias "$MORA_ANDROID_RELEASE_KEY_ALIAS" \
        -keystore "$MORA_ANDROID_RELEASE_KEYSTORE" \
        -storepass:env MORA_ANDROID_RELEASE_STORE_PASSWORD | sha256sum | cut -d ' ' -f 1)"
    release_args=(--release)
fi
if [ ! -x "$builder" ]; then
    echo 'FAIL: external project has no reusable Android APK builder' >&2
    exit 1
fi
apk='out/Mora Host.apk'
"$builder" 'external app.mr' AndroidManifest.xml "$apk" --assets 'fixture assets' "${release_args[@]}"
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
    assert archive.read('assets/nested/seed.bin') == b'\x00\xffMora\n'
    assert archive.read('assets/empty.txt') == b''
    assert archive.getinfo('assets/compressed.txt').compress_type != 0
PY

before="$(cksum < "$apk")"
if "$builder" 'missing callback.mr' AndroidManifest.xml "$apk" "${release_args[@]}" > rejected.log 2>&1; then
    echo 'FAIL: APK build accepted a missing android_text callback' >&2
    exit 1
fi
grep -Fq 'mora_android_text' rejected.log
test "$(cksum < "$apk")" = "$before"
mkdir 'linked assets'
ln -s '../fixture assets/nested/seed.bin' 'linked assets/linked.bin'
if "$builder" 'external app.mr' AndroidManifest.xml "$apk" --assets 'linked assets' "${release_args[@]}" > rejected-assets.log 2>&1; then
    echo 'asset builder accepted a symlink' >&2
    exit 1
fi
grep -Fq 'assets must contain only regular files and directories' rejected-assets.log
test "$(cksum < "$apk")" = "$before"
echo "PASS: external no-DEX APK ($apk_abi), manifest metadata, and failed-build output preservation"

sed -e 's/android:hasCode="false"/android:hasCode="true"/' \
    -e 's/android\.app\.NativeActivity/ai.muara.mora.android.MoraImeActivity/' \
    -e "s/package=\"$app\"/package=\"$ime_app\"/" \
    AndroidManifest.xml > ImeManifest.xml
ime_apk='out/Mora IME.apk'
"$builder" 'external app.mr' ImeManifest.xml "$ime_apk" --assets 'fixture assets' "${release_args[@]}"
python3 - "$ime_apk" <<'PY'
import sys
from zipfile import ZipFile

with ZipFile(sys.argv[1]) as archive:
    dex = archive.read('classes.dex')
    assert b'Lai/muara/mora/android/MoraImeActivity;' in dex
    assert archive.read('assets/nested/seed.bin') == b'\x00\xffMora\n'
PY
echo 'PASS: IME manifest packages the shared host Activity'

ndk="${ANDROID_NDK_HOME:-$ANDROID_SDK_ROOT/ndk/27.0.12077973}"
case "$abi" in
    arm64) triple=aarch64-linux-android; other_triple=x86_64-linux-android ;;
    *) triple=x86_64-linux-android; other_triple=aarch64-linux-android ;;
esac
ndk_clang() { printf '%s\n' "$ndk"/toolchains/llvm/prebuilt/*/bin/"$1"26-clang; }
mkdir stubs
printf 'int mora_stub(void) { return 0; }\n' > stubs/stub.c
"$(ndk_clang "$triple")" -shared -o stubs/libcurl-impersonate.so stubs/stub.c -Wl,-z,max-page-size=16384
"$(ndk_clang "$other_triple")" -shared -o stubs/wrong-abi.so stubs/stub.c
imp_apk='out/Mora Impersonate.apk'
"$builder" 'external app.mr' AndroidManifest.xml "$imp_apk" --impersonate-lib stubs/libcurl-impersonate.so "${release_args[@]}"
python3 - "$imp_apk" "$apk_abi" <<'PY'
import sys
from zipfile import ZipFile

abi = sys.argv[2]
with ZipFile(sys.argv[1]) as archive:
    libs = sorted(name for name in archive.namelist() if name.startswith('lib/'))
    assert libs == [f'lib/{abi}/libc++_shared.so', f'lib/{abi}/libcurl-impersonate.so',
                    f'lib/{abi}/libmora_native.so'], libs
    assert archive.read(f'lib/{abi}/libcurl-impersonate.so')[:4] == b'\x7fELF'
PY
before_imp="$(cksum < "$imp_apk")"
if "$builder" 'external app.mr' AndroidManifest.xml "$imp_apk" --impersonate-lib stubs/wrong-abi.so \
    "${release_args[@]}" > rejected-abi.log 2>&1; then
    echo 'FAIL: APK builder accepted an impersonate library built for the other ABI' >&2
    exit 1
fi
grep -Fq 'is not built for' rejected-abi.log
test "$(cksum < "$imp_apk")" = "$before_imp"
echo 'PASS: --impersonate-lib packages libcurl-impersonate and libc++_shared, and rejects the other ABI'

update_apk='out/Mora Host Update.apk'
if [ "${#release_args[@]}" -ne 0 ]; then
    sed 's/android:versionCode="7"/android:versionCode="8"/' AndroidManifest.xml > UpdateManifest.xml
    sed 's/external-draft-restored/external-v8-draft-restored/' 'external app.mr' > 'updated app.mr'
    "$builder" 'updated app.mr' UpdateManifest.xml "$update_apk" --release --assets 'fixture assets'
    "$ANDROID_BUILD_TOOLS/aapt2" dump badging "$update_apk" > update-badging.txt
    grep -Fq "package: name='$app' versionCode='8'" update-badging.txt
    for signed_apk in "$apk" "$ime_apk" "$update_apk"; do
        "$ANDROID_BUILD_TOOLS/apksigner" verify --print-certs "$signed_apk" > certificate.txt
        grep -Fxq "Signer #1 certificate SHA-256 digest: $expected_cert" certificate.txt
    done
    if MORA_ANDROID_RELEASE_STORE_PASSWORD= "$builder" 'external app.mr' AndroidManifest.xml "$apk" --release; then
        echo 'Unsigned configuration unexpectedly built a release APK' >&2
        exit 1
    fi
    if MORA_ANDROID_RELEASE_KEY_ALIAS=missing-signer \
        "$builder" 'external app.mr' AndroidManifest.xml "$apk" --release > rejected-signing.log 2>&1; then
        echo 'Signing with a nonexistent alias unexpectedly succeeded' >&2
        exit 1
    fi
    grep -Fq 'missing-signer' rejected-signing.log
    test "$(cksum < "$apk")" = "$before"
    cp "$MORA_ANDROID_RELEASE_KEYSTORE" 'fixture assets/copied data.bin'
    if "$builder" 'external app.mr' AndroidManifest.xml "$apk" --release --assets 'fixture assets' > rejected-keystore.log 2>&1; then
        echo 'Release keystore was accepted as an APK asset' >&2
        exit 1
    fi
    grep -Fq 'release keystore must not be included in APK assets' rejected-keystore.log
    test "$(cksum < "$apk")" = "$before"
    echo 'PASS: release APKs match supplied signer; signing and asset safety failures preserve APK'
fi

if [[ "${1:-}" == --device || "${1:-}" == --emulator || "${1:-}" == --release-device ]]; then
    mode="${1:-}"
    adb=("$ANDROID_SDK_ROOT/platform-tools/adb")
    serial="$("${adb[@]}" get-serialno | tr -d '\r')"
    if [ "${1:-}" = --emulator ] && [[ "$serial" != emulator-* ]]; then
        echo 'Clipboard smoke requires a disposable Android emulator' >&2
        exit 1
    fi
    adb+=(-s "$serial")
    user="$("${adb[@]}" shell am get-current-user | tr -d '\r')"
    for fixture in "$app" "$ime_app"; do
        installed="$("${adb[@]}" shell pm list packages --user "$user" "$fixture" | tr -d '\r')"
        if grep -Fxq "package:$fixture" <<< "$installed"; then
            echo "$fixture already installed" >&2
            exit 1
        fi
    done

    installed_fixtures=()
    cleanup() {
        for fixture in "${installed_fixtures[@]}"; do
            "${adb[@]}" shell pm uninstall --user "$user" "$fixture" >/dev/null ||
                echo "Could not remove $fixture from $serial" >&2
        done
        rm -rf -- "$work"
    }
    trap cleanup EXIT

    clear_system_dialogs() {
        [ "${1:-}" = --emulator ] || return 0
        for _ in {1..10}; do
            "${adb[@]}" shell dumpsys window | grep -q 'mCurrentFocus=.*Application Not Responding' || return 0
            "${adb[@]}" shell input keyevent KEYCODE_DPAD_DOWN
            "${adb[@]}" shell input keyevent KEYCODE_ENTER
            sleep 2
        done
    }

    launch_and_check() {
        local fixture=$1 component=$2 expected=$3 pid
        clear_system_dialogs "$mode"
        "${adb[@]}" shell am start --user "$user" -W -n "$fixture/$component"
        pid="$("${adb[@]}" shell pidof -s "$fixture" | tr -d '\r')"
        for _ in {1..20}; do
            "${adb[@]}" logcat --pid "$pid" -d -s MoraNative:I > device.log
            if grep -Fq 'external-first-frame=true' device.log &&
               grep -Fq "$expected" device.log; then
                break
            fi
            sleep 0.25
        done
        grep -F 'external-host-start' device.log
        grep -F 'external-assets-ok' device.log
        grep -F "$expected" device.log
        grep -F 'external-first-frame=true' device.log
    }

    verify_device() {
        local fixture_apk=$1 fixture=$2 component=$3
        "${adb[@]}" install --user "$user" "$fixture_apk"
        installed_fixtures+=("$fixture")
        launch_and_check "$fixture" "$component" external-draft-saved
        "${adb[@]}" shell am force-stop --user "$user" "$fixture"
        launch_and_check "$fixture" "$component" external-draft-restored
        echo "PASS: $component read APK assets, posted a frame and restored its draft after process restart"
    }
    verify_device "$apk" "$app" android.app.NativeActivity
    if [ "$mode" = --emulator ]; then
        restore_display() {
            "${adb[@]}" shell settings put system user_rotation 0 || true
            "${adb[@]}" shell settings put system accelerometer_rotation 1 || true
            "${adb[@]}" shell cmd overlay disable com.android.internal.display.cutout.emulation.tall >/dev/null 2>&1 || true
        }
        trap 'restore_display; cleanup' EXIT

        log_lines() { "${adb[@]}" logcat -d -s MoraNative:I | wc -l; }
        wait_for_new_log() {
            local since=$1 pattern=$2
            for _ in {1..60}; do
                "${adb[@]}" logcat -d -s MoraNative:I | tail -n "+$((since + 1))" > lifecycle.log
                grep -Eq -- "$pattern" lifecycle.log && return 0
                sleep 0.5
            done
            echo "Expected log matching: $pattern" >&2
            cat lifecycle.log >&2
            return 1
        }

        clear_system_dialogs "$mode"
        "${adb[@]}" shell am start --user "$user" -W -n "$app/android.app.NativeActivity"
        wait_for_new_log 0 'external-lifecycle=resumed window=true focus=true draw=true'
        since="$(log_lines)"
        "${adb[@]}" shell input keyevent KEYCODE_HOME
        wait_for_new_log "$since" 'external-lifecycle=paused .*draw=true'
        wait_for_new_log "$since" 'external-lifecycle=stopped window=false focus=false draw=false'
        since="$(log_lines)"
        "${adb[@]}" shell am start --user "$user" -W -n "$app/android.app.NativeActivity"
        wait_for_new_log "$since" 'external-lifecycle=resumed window=true focus=true draw=true'
        echo 'PASS: Android lifecycle state followed background, foreground and focus'

        wait_for_new_log "$since" 'external-window=1080x1920 insets=[0-9]+,([1-9][0-9]*),[0-9]+,[0-9]+ safe='
        since="$(log_lines)"
        "${adb[@]}" shell cmd overlay enable-exclusive --category com.android.internal.display.cutout.emulation.tall
        "${adb[@]}" shell am force-stop "$app"
        "${adb[@]}" shell am start --user "$user" -W -n "$app/android.app.NativeActivity"
        wait_for_new_log "$since" 'external-window=1080x1920 insets=[0-9]+,([1-9][0-9]{2,}),[0-9]+,[0-9]+ safe='
        echo 'PASS: Android safe-area insets reported the status bar and display cutout'

        since="$(log_lines)"
        "${adb[@]}" shell settings put system accelerometer_rotation 0
        "${adb[@]}" shell settings put system user_rotation 1
        wait_for_new_log "$since" 'external-lifecycle=destroyed '
        wait_for_new_log "$since" 'external-window=1[0-9]{3}x1080 insets='
        echo 'PASS: Android recreated the activity on rotation and reported a landscape window'
        since="$(log_lines)"
        restore_display
        wait_for_new_log "$since" 'external-window=1080x1[0-9]{3} insets='
    fi
    if [ "${1:-}" = --release-device ]; then
        "${adb[@]}" install -r --user "$user" "$update_apk"
        "${adb[@]}" shell dumpsys package "$app" > installed-package.txt
        grep -Eq 'versionCode=8([[:space:]]|$)' installed-package.txt
        launch_and_check "$app" android.app.NativeActivity external-v8-draft-restored
        echo 'PASS: Android installed release version 8 over version 7 and restored the private draft'
        exit 0
    fi
    verify_device "$ime_apk" "$ime_app" ai.muara.mora.android.MoraImeActivity
    permission_button() {
        local id=$1 coordinates=
        local dump="/data/local/tmp/$ime_app-permission.xml"
        for _ in {1..40}; do
            "${adb[@]}" shell uiautomator dump "$dump" >&2 || true
            coordinates="$("${adb[@]}" exec-out cat "$dump" | python3 -c '
import re, sys
from xml.etree import ElementTree as ET
try:
    tree = ET.fromstring(sys.stdin.read())
except ET.ParseError:
    sys.exit(1)
wanted = "/" + sys.argv[1]
node = next((n for n in tree.iter("node") if n.get("resource-id", "").endswith(wanted)), None)
if node is None:
    sys.exit(1)
x0, y0, x1, y1 = map(int, re.findall(r"\d+", node.get("bounds")))
print((x0 + x1) // 2, (y0 + y1) // 2)
' "$id")" && break
            coordinates=
            sleep 0.5
        done
        "${adb[@]}" shell rm -f "$dump"
        [ -n "$coordinates" ] || { echo "Permission button $id never appeared" >&2; return 1; }
        local x y
        read -r x y <<< "$coordinates"
        "${adb[@]}" shell input tap "$x" "$y"
    }

    wait_for_result() {
        local result=$1 count=$2
        for _ in {1..20}; do
            "${adb[@]}" logcat --pid "$pid" -d -s MoraNative:I > permission.log
            if [ "$(grep -Fc "external-permission-result=$result" permission.log || true)" -eq "$count" ]; then
                return
            fi
            sleep 0.25
        done
        echo "Expected $count permission result(s): $result" >&2
        return 1
    }

    pid="$("${adb[@]}" shell pidof -s "$ime_app" | tr -d '\r')"
    if [ "${1:-}" = --emulator ]; then
        "${adb[@]}" shell input keyevent 32
        for _ in {1..40}; do
            "${adb[@]}" logcat --pid "$pid" -d -s MoraNative:I > clipboard.log
            grep -Fq 'external-clipboard-roundtrip' clipboard.log && break
            sleep 0.25
        done
        grep -F 'external-clipboard-roundtrip' clipboard.log
        echo 'PASS: Unicode and empty clipboard text survived a round trip through Android'
    fi
    "${adb[@]}" shell input tap 180 300
    permission_button permission_deny_button
    wait_for_result denied 1
    "${adb[@]}" shell input tap 180 300
    permission_button permission_allow_foreground_only_button
    wait_for_result granted 1
    echo 'PASS: Android camera permission dialog delivered denial and grant'
fi
