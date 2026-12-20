# mora-android

Typed foundation for `.mr` Android apps. `host/bridge.c` connects Android's
`NativeActivity` and the NDK's `native_app_glue` to the application callbacks.

Modules: `types.mr` (commands/window/input/rect/color), `android.mr`
(host window/log), `canvas.mr` (batched frames), `font.mr`/`text.mr` (5x7
text), `layout.mr`, `gesture.mr`, `scroll.mr`, `store.mr`, `frame.mr` and
`input.mr`. The sample widgets and route helper live in
[`packages/ui/android-widgets`](../../ui/android-widgets/src/widget.mr), a
consumer of this package. No Java/Kotlin app code is involved.
`storage.mr` reads bundled assets and locates the app's private files directory.

## Build a debug-signed APK from another project

From your app directory, run:

```sh
/path/to/Mora/packages/platform/android/build.sh app.mr AndroidManifest.xml build/app.apk
```

The host build needs the Android SDK platform 34, Build Tools 34.0.0, NDK
27.0.12077973, Python 3, a JDK for `apksigner`, and a standard Android debug
keystore. Set `ANDROID_SDK_ROOT` for a non-default SDK path or `MORA_BIN` to
select a `mora` with Android `--target` support. The builder sets
`MORA_NATIVE_COMPILER=rust` unless you set it yourself. The builder targets
API 34 by default (`ANDROID_API`); it links for the APK's minimum API 26.
Use `ANDROID_ABI=x86_64` for an x86_64 emulator (default: `arm64`). The app
does not copy bridge sources or use Gradle.

Your `.mr` entry point implements these callbacks. They run on the host event
thread. A window handle is borrowed from Android; do not retain it beyond
its window lifecycle.

```text
fn android_start()
fn android_command(cmd: i64, window: i64)
fn android_input(kind: i64, action: i64, x: i64, y: i64, code: i64, window: i64)
fn android_text(codepoint: i64, window: i64)
```

Import the `.mr` modules you need from `packages/platform/android/src`. Give your
manifest its own package ID, version code, and label. Use `android:hasCode="false"`
and `android:extractNativeLibs="true"` on the application, and set the launcher
activity to `android.app.NativeActivity` with `android.app.lib_name` set to
`mora_native`. See the [example manifest](../../../../examples/android-native/AndroidManifest.xml).

### Opt into the Android soft keyboard

Set `android:hasCode="true"` on the application and use the fully qualified
`ai.muara.mora.android.MoraImeActivity` in place of `android.app.NativeActivity`.
Keep the same `mora_native` library metadata. The builder packages the shared
host Activity with `javac` and D8; the application still supplies only `.mr`
callbacks. Leave the stock manifest unchanged if the app needs a no-DEX APK.

Call `input_show_keyboard(window)` when a field gains focus and
`input_hide_keyboard(window)` when it loses focus. These queue UI requests;
their return values do not confirm visibility. Read `input_text()` on
`AndroidCommand::TextChanged` for the latest UTF-8 snapshot, including live
composition. Snapshots can coalesce. Use `android_content(window)` on
`ContentRectChanged` for layout above the keyboard. `android_text` remains
the raw-key callback outside the IME editor.

The host editor is single-line and accepts up to 255 UTF-8 bytes. Manual
buffer mutations return `false` while the IME has focus, a show/hide request
is in flight, or an edit is pending. The latest editor snapshot takes precedence.

## Lifecycle and safe area

`lifecycle.mr` is a pure model. Keep the state in a `store_set` slot and feed it
every command from `android_command`:

```mora
let state = android_state_apply(android_state_unpack(store_get(1)),
                                android_command_from_raw(cmd))
let _ = store_set(1, android_state_pack(state))
if android_can_draw(state) { /* draw */ }
```

`android_can_draw` is true while a window exists and the activity is started,
resumed, or paused. It turns false after `Stop`, `TermWindow`, or `Destroy`, so
apps stop touching a window the system has taken away. `android_is_foreground`
is true only while resumed; pause work and timers when it is false.

By default Android destroys and recreates the activity on rotation, so the
state starts fresh and apps must reload what they keep in app-private files. To
handle rotation in place instead, declare
`android:configChanges="orientation|screenSize|keyboardHidden"` and react to
`ConfigChanged` or `WindowResized`.

`insets.mr` reports the status bar, navigation bar, and display cutout in
window pixels. Call `android_insets()` after `InitWindow`, `WindowResized`,
`ContentRectChanged`, or `ConfigChanged`, then `android_safe_rect(window,
insets)` for the area to lay out in. Insets read zero before the first layout
and on Android older than API 23. The stock no-DEX host needs no extra Java.

## Build a release-signed APK

Add `--release` after the output path. Both host modes support release signing,
with or without `--assets`.

```sh
MORA_ANDROID_RELEASE_KEYSTORE=/secure/android-release.p12 \
MORA_ANDROID_RELEASE_KEY_ALIAS=my-app \
    /path/to/Mora/packages/platform/android/build.sh app.mr AndroidManifest.xml out/app.apk --release
```

Export `MORA_ANDROID_RELEASE_STORE_PASSWORD` through your secret manager or
CI environment before running the command. Set `MORA_ANDROID_RELEASE_KEY_PASSWORD`
if the private key has a different password. Without it the store password is
used for both. Release mode requires explicit signing settings and rejects
debuggable manifests. Keep the keystore outside the source tree and asset
directory. The builder verifies the signed APK before replacing the output.

For updates, keep the package ID and signer and increment `android:versionCode`.
A release-signed APK cannot replace a debug install signed by a different key.
This workflow produces APKs for direct distribution; it does not create an AAB.

Run `tests/host_smoke.sh --release` to verify both host modes with a disposable
signer. Use `--release-device` to also install and update the stock APK on a
connected test device, checking that Android preserves the private draft.

`tests/host_smoke.sh --emulator` runs the same device checks plus a Unicode
clipboard round trip. It refuses non-emulator serials so it never touches a
personal phone's clipboard. CI runs it, and `--release-device`, on an API 34
x86_64 emulator (`.github/workflows/android-ci.yml`).

### Clipboard and runtime permissions

Use `storage.mr` for files and `services.mr` for Android clipboard and permission
APIs. The service APIs require `MoraImeActivity` (the Java host opt-in above);
the stock no-DEX host returns unavailable rather than presenting UI.

- From a user action in the focused app, call `android_clipboard_write(text)`
  or `android_clipboard_read()`. Clipboard reads return `Option[str]` and
  support the first item's plain text, up to 64 KiB of UTF-8. Empty text is
  distinct from an unavailable clip. Text containing NUL is outside the native
  string ABI. A successful write means Android accepted the call without a
  synchronous error. The clipboard is shared with Android; don't store secrets
  there.
- Declare permissions in the manifest. Call `android_permission_check(name)`
  to check the current state and `android_permission_request(name)` to queue
  one request at a time per Activity. A `true` return means queued, not granted.
  In `AndroidCommand::PermissionResult`, read `android_permission_result()`
  for `Granted`, `Denied` or `Cancelled`. Recheck state after Activity recreation;
  an outstanding request belongs to the Activity that started it. Do not use
  `android:noHistory="true"` on an Activity that requests permissions.

### Browser-like HTTPS with `impersonate`

`http.request_ex` takes an `impersonate` option that sends a browser's TLS and HTTP/2 fingerprint. On Android it loads [libcurl-impersonate](https://github.com/lexiforest/curl-impersonate/releases) at run time, so the APK has to carry the library. Pass `--impersonate-lib <file>` with the `libcurl-impersonate.so` from the `*-linux-android` archive that matches `ANDROID_ABI` (`aarch64-linux-android` for `arm64`, `x86_64-linux-android` for `x86_64`):

```sh
/path/to/Mora/packages/platform/android/build.sh app.mr AndroidManifest.xml out/app.apk \
    --impersonate-lib /path/to/libcurl-impersonate.so
```

The builder stores it as `lib/<abi>/libcurl-impersonate.so`, adds the NDK's `libc++_shared.so` (the library needs it and Android does not provide it), and rejects a library built for the other ABI. Release 2.4.2 adds about 6.6 MiB to the APK, so leave the flag out unless the app sets `impersonate`. Without the library, a request that sets `impersonate` fails with an error and never falls back to a plain request. That release is aligned to 4 KiB, so the builder warns that devices with 16 KiB pages cannot load it.

### Bundle assets and save private files

Pass `--assets <directory>` after the APK output path to include files under
`assets/` in the APK. Omit it for an APK without bundled assets. The directory
must contain only regular files and directories. Both stock and IME hosts use
the same API.

```mora
import "./android-src/storage.mr"

fn android_start() {
    let seed = android_asset_read("data/seed.bin")
    match android_private_files_dir() {
        Some(directory) => {
            if seed.is_ok() {
                let file = directory + "/draft.bin"
                if !fs.exists(file) {
                    fs.write_bytes(file, seed.unwrap_or(bytes.alloc(0)))
                }
            }
        }
        None => {}
    }
}
```

`android_asset_read(name)` returns `Result[Bytes, str]`. Use an APK-relative
name such as `data/seed.bin`, without the `assets/` prefix. Empty and compressed
assets are supported. Reads are synchronous and limited to 16 MiB of
uncompressed data per asset. Missing, invalid, oversized, or unreadable
assets return an error.

`android_private_files_dir()` returns `Option[str]`. Resolve it from an Android
callback, including `android_start`, and use the existing `fs` functions with
paths rooted there. Resolve it again for each Activity instance. Keep filenames
app-controlled; the `fs` functions accept
ordinary paths and do not confine them to that directory. Files persist across
restarts; Android removes them on clear-data or uninstall. No storage permission
is needed for these files.

`tests/host_smoke.sh` builds both host modes from outside the repo. Add
`--device` with an unlocked device to verify both can read bundled assets,
save a private draft, and restore it after a process restart. The IME
[demo runner](../../../../examples/android-native/README.md) tests the Gboard path.

## Background work

`spawn` runs a function on its own thread on Android. The per-thread `store_get`
and `store_set` slots do not cross threads, so a worker and the event loop talk
through `store_shared_get` and `store_shared_set` (16 atomic slots). The worker
must not draw or call anything bound to the event thread; asset reads and
`android_private_files_dir` work from any thread. To cancel, set a shared flag
that the worker checks between small steps (for example one token) and keep a
run id in a shared slot so a stale worker drops its result. `examples/android-native`
runs its on-device LLM this way: the event loop kept 16 ms frames while a
60 ms-per-token worker generated, BACK stopped it within 23 ms, and Home (Pause)
stopped it too. A call already in flight, such as `llm_load` (about 40 ms on the
RMX2195), cannot be interrupted.

## Memory lifetime

On Android, everything a callback allocates (`android_command`, `android_input`,
`android_text`, `android_start`) is freed when it returns. Threads it spawned
share that allocation scope and keep it alive until they finish, so a worker that
never ends keeps its own scope, and whatever it allocates, for the life of the
process. C host code must copy any string or byte buffer it wants after the call
returns. This applies to the Rust native backend; other targets do not scope
allocations.
