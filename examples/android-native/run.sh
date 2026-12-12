#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
# Drive the demo on a 720x1600 Android device with the standard Gboard QWERTY layout.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
sdk="${ANDROID_SDK_ROOT:-${ANDROID_HOME:-$HOME/.android-sdk}}"
pkg="${2:-ai.muara.nativeapp}"
activity="$pkg/ai.muara.mora.android.MoraImeActivity"
apk="${1:-$here/build/mora-native.apk}"
log="$here/build/logcat.txt"

fail() { echo "error: $*" >&2; exit 1; }
[[ $# -eq 0 || $# -eq 2 ]] || fail "usage: $0 [APK PACKAGE]"
[[ "$pkg" =~ ^[a-zA-Z0-9_]+(\.[a-zA-Z0-9_]+)+$ ]] || fail "invalid Android package"
[ -f "$apk" ] || fail "APK missing; run build.sh first"

adb="$sdk/platform-tools/adb"
[ -x "$adb" ] || adb="$(command -v adb || true)"
[ -x "$adb" ] || fail "adb not found"
mkdir -p "$here/build"

"$adb" install --no-incremental -r "$apk" >/dev/null
"$adb" shell am start -S -W -n "$activity"
trap '"$adb" shell am force-stop "$pkg"' EXIT
pid="$("$adb" shell pidof "$pkg" | tr -d '\r')"
[[ "$pid" =~ ^[0-9]+$ ]] || fail "no unique demo process"

refresh_log() { "$adb" logcat --pid "$pid" -d -s MoraNative:I > "$log"; }

wait_log() {
  for _ in {1..20}; do
    refresh_log
    grep -Eq "$1" "$log" && return
    sleep 0.25
  done
  fail "missing demo event: $1"
}

content_height() {
  sed -n 's/.*name=content_rect content=[0-9]*x\([0-9]*\)$/\1/p' "$log" | tail -1
}

wait_keyboard() {
  for _ in {1..20}; do
    refresh_log
    height="$(content_height)"
    ime_state="$("$adb" shell dumpsys input_method)"
    if [[ "$height" =~ ^[0-9]+$ && "$ime_state" == *"mInputShown=$1"* ]]; then
      if [[ "$1" == true && "$height" -lt "$full_height" ]] ||
         [[ "$1" == false && "$height" -eq "$full_height" ]]; then
        return
      fi
    fi
    sleep 0.25
  done
  fail "keyboard visibility or content height did not change as expected (shown=$1, height=$height)"
}

wait_text_size() {
  for _ in {1..20}; do
    refresh_log
    size="$(sed -n 's/.*mora-android ime length=\([0-9]*\)$/\1/p' "$log" | tail -1)"
    [[ "$size" == "$1" ]] && return
    sleep 0.25
  done
  fail "expected IME text size $1, got ${size:-no event}"
}

wait_log 'name=content_rect content=[0-9]+x[0-9]+$'
wait_log 'name=focus_gained'
wait_log 'window=[0-9]+x[0-9]+ canvas=true'
full_height="$(content_height)"
"$adb" shell input tap 360 288
wait_log 'mora-android route=1$'
"$adb" shell input swipe 360 1200 360 700 300
wait_log 'mora-android fling=[1-9][0-9]*$'
"$adb" shell input tap 114 80
wait_log 'mora-android route=0$'

"$adb" shell input tap 360 410
wait_keyboard true
keyboard_height="$height"
"$adb" shell input tap 75 1307
wait_text_size 1
"$adb" shell input tap 427 1307
wait_text_size 2
"$adb" shell input tap 659 1406
wait_text_size 1
"$adb" shell input tap 661 1510
wait_keyboard false
printf 'PASS: Gboard edit, delete and Done; content height %s -> %s -> %s\n' \
  "$full_height" "$keyboard_height" "$height"
