#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
# Boot the spike on an x86_64 emulator and verify lifecycle behavior.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
sdk="${ANDROID_SDK_ROOT:-${ANDROID_HOME:-$HOME/.android-sdk}}"
avd="${SPIKE_AVD:-mora-spike}"
apk="$here/build/mora-spike.apk"
pkg="ai.muara.spike"
activity="$pkg/.MainActivity"
log="$here/build/logcat.txt"

fail() { echo "error: $*" >&2; exit 1; }

[ -f "$apk" ] || fail "APK missing; run $here/build.sh first"
adb="$sdk/platform-tools/adb"
[ -x "$adb" ] || adb="$(command -v adb || true)"
[ -x "$adb" ] || fail "adb not found"

emulator="$sdk/emulator/emulator"
avdmanager="$sdk/cmdline-tools/latest/bin/avdmanager"

started_emulator=0
if ! "$adb" devices | awk 'NR>1 && $2=="device" {found=1} END {exit !found}'; then
  [ -x "$emulator" ] || fail "no device attached and emulator missing at $emulator"
  if ! "$avdmanager" list avd 2>/dev/null | grep -qx "    Name: $avd"; then
    echo "==> creating AVD $avd"
    echo no | "$avdmanager" create avd -n "$avd" --force \
      -k "system-images;android-34;google_apis;x86_64" --device pixel_5 >/dev/null
  fi
  echo "==> booting $avd"
  "$emulator" -avd "$avd" -no-window -no-audio -no-boot-anim -no-snapshot \
    -gpu swiftshader_indirect >"$here/build/emulator.log" 2>&1 &
  started_emulator=1
  "$adb" wait-for-device
  for _ in $(seq 1 120); do
    [ "$("$adb" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = "1" ] && break
    sleep 2
  done
  [ "$("$adb" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = "1" ] \
    || fail "emulator did not finish booting (see $here/build/emulator.log)"
fi

cleanup() {
  if [ "$started_emulator" -eq 1 ] && [ "${KEEP_EMULATOR:-0}" != "1" ]; then
    "$adb" emu kill >/dev/null 2>&1 || true
  fi
}
trap cleanup EXIT

echo "==> preparing device"
"$adb" shell svc power stayon true >/dev/null 2>&1 || true
"$adb" shell input keyevent 224 >/dev/null 2>&1 || true
"$adb" shell wm dismiss-keyguard >/dev/null 2>&1 || true
"$adb" install -r "$apk" >/dev/null

reset_app() {
  "$adb" shell am force-stop "$pkg"
  "$adb" logcat -c
}

echo "==> scenario 1: dispose during work"
reset_app
"$adb" shell am start -W -n "$activity" --el cancel_after_ms 1000 --ei chunks 4000 >/dev/null
for _ in $(seq 1 60); do
  "$adb" logcat -d -s MoraSpike:I > "$log"
  grep -q "destroy" "$log" && grep -Eq "cancelled_after_dispose|dropped_update_after_dispose" "$log" && break
  sleep 0.5
done
cat "$log"
grep -q "create" "$log"
grep -q "destroy" "$log"
if ! grep -Eq "cancelled_after_dispose|dropped_update_after_dispose" "$log"; then
  fail "no cancellation/dropped-update evidence after dispose"
fi

echo "==> scenario 2: normal completion"
reset_app
"$adb" shell am start -W -n "$activity" >/dev/null
for _ in $(seq 1 60); do
  "$adb" logcat -d -s MoraSpike:I > "$log"
  grep -q "ui_updated" "$log" && break
  sleep 2
done
cat "$log"
grep -q "result=" "$log"
grep -q "ui_updated" "$log"
grep -q "add=42" "$log"
grep -q "asset=spike-asset-42" "$log"
grep -q "permission_INTERNET=GRANTED" "$log"
grep -q "native_log=ok" "$log"

echo "==> scenario 3: ABI v1 deadline"
reset_app
"$adb" shell am start -W -n "$activity" --el slice_deadline_ms -1000 >/dev/null
for _ in $(seq 1 20); do
  "$adb" logcat -d -s MoraSpike:I > "$log"
  grep -q "status=" "$log" && break
  sleep 0.5
done
cat "$log"
grep -q "status=-2" "$log" || fail "expired deadline must return status=-2"
if grep -q "ui_updated" "$log"; then
  fail "timed-out call must not update the UI"
fi
echo "PASS: ABI calls, dispose cancellation, normal completion, and deadline verified"
