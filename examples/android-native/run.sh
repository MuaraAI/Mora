#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
# Install and launch the no-Java NativeActivity; assert .mr entry logs.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
sdk="${ANDROID_SDK_ROOT:-${ANDROID_HOME:-$HOME/.android-sdk}}"
pkg="ai.muara.nativeapp"
activity="$pkg/android.app.NativeActivity"
apk="$here/build/mora-native.apk"
log="$here/build/logcat.txt"

fail() { echo "error: $*" >&2; exit 1; }
[ -f "$apk" ] || fail "APK missing; run build.sh first"

adb="$sdk/platform-tools/adb"
[ -x "$adb" ] || adb="$(command -v adb || true)"
[ -x "$adb" ] || fail "adb not found"

"$adb" shell svc power stayon true >/dev/null 2>&1 || true
"$adb" shell wm dismiss-keyguard >/dev/null 2>&1 || true
"$adb" install -r "$apk" >/dev/null

"$adb" shell am force-stop "$pkg"
"$adb" logcat -c
"$adb" shell am start -W -n "$activity" >/dev/null
for _ in $(seq 1 20); do
  "$adb" logcat -d -s MoraNative:I > "$log"
  grep -q "window=" "$log" && break
  sleep 0.5
done
grep -q "mora-android start" "$log" || fail "mr entry did not log"
grep -q "mora-android cmd=" "$log" || fail "native_app_glue command was not forwarded"
grep -q "window=[0-9]*x[0-9]* canvas=true" "$log" || fail "surface was not acquired/drawn"
grep -q "content=[0-9]*x[0-9]*" "$log" || fail "content rect was not reported"

"$adb" shell input tap 360 288
for _ in $(seq 1 20); do
  "$adb" logcat -d -s MoraNative:I > "$log"
  grep -q "route=1" "$log" && break
  sleep 0.5
done
grep -q "route=1" "$log" || fail "tap did not open the list route"
grep -q "button_pressed" "$log" || fail "button press feedback did not fire"

"$adb" shell input swipe 360 1200 360 700 300
for _ in $(seq 1 20); do
  "$adb" logcat -d -s MoraNative:I > "$log"
  grep -q "scroll=" "$log" && break
  sleep 0.5
done
grep -Eq "scroll=[1-9][0-9]*" "$log" || fail "swipe did not scroll the list"
grep -q "fling=" "$log" || fail "fling impulse did not apply"

"$adb" shell input tap 114 56
for _ in $(seq 1 20); do
  "$adb" logcat -d -s MoraNative:I > "$log"
  grep -q "route=0" "$log" && break
  sleep 0.5
done
grep -q "route=0" "$log" || fail "back button did not return home"

"$adb" shell input text "HI"
for _ in $(seq 1 20); do
  "$adb" logcat -d -s MoraNative:I > "$log"
  grep -q "value=HI" "$log" && break
  sleep 0.5
done
cat "$log"
grep -q "value=HI" "$log" || fail "typed text did not reach the buffer"

"$adb" shell am force-stop "$pkg"
echo "PASS: no-Java app exercised routes, scroll, and text input"
