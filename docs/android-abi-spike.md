# Android ABI spike (P2)

Goal: prove the smallest host contract that lets a `.mr` library run inside an
Android app, with cancellation and lifecycle safety, before committing to an
SDK. This is a spike: one Activity, one JNI shim, one versioned ABI rule set.
The Java Activity is an ABI harness, not the app path; the mobile foundation
uses NativeActivity with no app Java/Kotlin ([design](mobile-foundation.md),
[example](../examples/android-native/)).

## ABI v0 rules

1. **Scalars only at the boundary.** `i64`/`f64`/`bool` pass by value; strings
   are `const char *` owned by the callee for the call and freed by
   `mora_free_str` when returned. No raw pointers escape to Java.
2. **Bounded calls.** Long work is split into chunks the host calls in a loop,
   so the host thread can stop between calls. ABI v1 adds a deadline inside a
   call as well; see below.
3. **No UI after dispose.** The Activity sets a disposed flag, shuts the
   executor down, and drops any result that arrives afterwards. Log markers
   prove both the cancellation and the dropped update.
4. **Errors are values.** Runtime failures map to negative return codes; no
   native `abort`/`exit` crosses into Java. ABI v1 defines the codes.
5. **One owner per buffer.** Caller-owned buffers use `(ptr, len)` pairs with
   explicit release; the callee never keeps a reference past the call.

## ABI v1: deadline and status codes

Exported symbol: `mora_abi_work_slice(start, count, deadline_ms) -> i64`.

- `deadline_ms` is an absolute timestamp on the same wall clock the host uses
  (`System.currentTimeMillis()` in Java, `time.now_ms()` in Mora).
- The function checks the deadline every 4096 iterations and returns before
  doing more work.
- Non-negative returns are data. Negative returns are status codes:

| Code | Meaning |
|---|---|
| `-2` | `MORA_TIMEOUT` deadline expired |
| `-3` | `MORA_INVALID_ARG` (negative `count`) |
| `-1` | `MORA_CANCELLED`, reserved for the host adapter; never returned by native code |

The host retries with an advanced `start` only on non-negative results; a
timeout is terminal for that call and must not update the UI.

## Artifacts

- `examples/android-spike/lib.mr` — exported `.mr` library
  (`mora_abi_add`, `mora_abi_checksum_chunk`, `mora_abi_work_slice`).
- `jni_shim.c` — JNI methods matching the Activity declarations, plus a
  native Logcat call.
- `MainActivity.java` — lifecycle, worker, cancellation, deadline status,
  post-dispose drop.
- `AndroidManifest.xml` — launcher Activity, native libs extracted,
  `INTERNET` permission.
- `assets/spike.txt` — packaged asset read by the Activity.
- `build.sh` — Gradle-free APK build (`--shared --target <android-triple>`,
  NDK clang for the JNI shim, javac, d8, aapt2, zipalign, apksigner).
- `run.sh` — uses an attached device or boots an x86_64 emulator, runs three
  scenarios, asserts logcat.
- `examples/abi-consumer/` — second independent consumer: a Mora program that
  links the same `.so` through `extern fn` (no JNI, no Java).

## Commands

```sh
# Toolchain (pinned): SDK platform 34, build-tools 34.0.0,
# NDK 27.0.12077973, JDK 17+, host mora/morac with --shared --target.
export ANDROID_SDK_ROOT=$HOME/.android-sdk
examples/android-spike/build.sh
examples/android-spike/run.sh
```

`run.sh` asserts:

- scenario 1 (timed `finish()` during work via `cancel_after_ms`): `create`,
  `destroy`, and `cancelled_after_dispose`/`dropped_update_after_dispose`.
- scenario 2 (no interruption): `result=... add=42` and `ui_updated`.
- scenario 3 (expired deadline): `status=-2` and no `ui_updated`.

## Current status

- Export check: both `mora build --shared` (Rust) and
  `morac build --shared --emit-header` export `mora_abi_add`,
  `mora_abi_checksum_chunk`, and `mora_abi_work_slice` (verified with
  `nm -D`).
- `morac` now emits the same C ABI as the Rust path: exported wrappers are
  named `mora_<fn>`, non-ABI functions stay skipped, and `--emit-header`
  writes the matching prototypes plus `MoraTensor`/`mora_free_*` helpers.
  Autograd-enabled programs are included: `f32`/tensor boundaries convert
  through `mc_ag_float`/`mc_ag_wrap` and the tape is freed after each call.
- arm64 APK (`SPIKE_ABI=arm64`, built through `--target aarch64-linux-android`
  with both `mora` and `morac`) runs on a physical RMX2195 (Android 11,
  arm64-v8a): all three scenarios pass.
- Device/emulator runs (API 30 physical arm64, API 34 google_apis x86_64
  emulator, NDK 27.0.12077973, build-tools 34.0.0), **morac-built library**:
  **PASS**.
  - Scenario 1: `create chunks=4000 cancel_after_ms=1000` -> `resume` ->
    `pause` -> `destroy` -> `cancelled_after_dispose chunk=396`; no UI
    update after dispose.
  - Scenario 2 (uninterrupted): `create chunks=400` -> `resume` ->
    `result=201599995772 add=42` -> `ui_updated`.
  - Scenario 3 (ABI v1 deadline): `slice_deadline_ms=-1000` ->
    `status=-2 chunk=0`, no `ui_updated`.
  - `run.sh` prints
    `PASS: ABI calls, dispose cancellation, normal completion, and deadline verified`.
- Host basics on the physical device: `asset=spike-asset-42`,
  `permission_INTERNET=GRANTED`, `native_log=ok`, and the native tag
  `MoraSpikeNative: spike native log` in Logcat.
- Second consumer: `examples/abi-consumer/run.sh` builds the same shared
  library with morac, links a separate Mora program against it, and prints
  `consumer_ok add=42 sum=503995607 timeout=-2`.
- Exported calls now end with `mc_free_all()` (plus `mc_ag_free()` for
  autograd) after copying results to heap, so every call starts from a clean
  arena. 50k tensor+autograd calls grew RSS by 268 KB, versus 1820 KB before
  the reset.

## Lifecycle contract for the future SDK

The adapter, not the compiler, owns: Activity lifecycle callbacks, the worker
thread, cancellation tokens, and the decision to drop late results. The core
compiler only exposes typed functions; it never knows about Activity,
recreate, or UI threads.
