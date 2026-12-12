# mora-android

Typed foundation for `.mr` Android apps. `host/bridge.c` connects Android's
`NativeActivity` and the NDK's `native_app_glue` to the application callbacks.

Modules: `types.mr` (commands/window/input/rect/color), `android.mr`
(host window/log), `canvas.mr` (batched frames), `font.mr`/`text.mr` (5x7
text), `layout.mr`, `gesture.mr`, `scroll.mr`, `store.mr`, `navigation.mr`,
`input.mr`, and `widget.mr` (button/label/checkbox/list/text field). No Java/Kotlin app code is involved.

## Build a debug-signed APK from another project

From your app directory, run:

```sh
/path/to/Mora/packages/android/build.sh app.mr AndroidManifest.xml build/app.apk
```

The host build needs the Android SDK platform 34, Build Tools 34.0.0, NDK
27.0.12077973, Python 3, a JDK for `apksigner`, and a standard Android debug
keystore. Set `ANDROID_SDK_ROOT` for a non-default SDK path or `MORA_BIN` to
select a `mora` or `morac` with Android `--target` support. The builder targets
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

Import the `.mr` modules you need from `packages/android/src`. Give your
manifest its own package ID, version code, and label. Use `android:hasCode="false"`
and `android:extractNativeLibs="true"` on the application, and set the launcher
activity to `android.app.NativeActivity` with `android.app.lib_name` set to
`mora_native`. See the [example manifest](../../examples/android-native/AndroidManifest.xml).

`tests/host_smoke.sh` builds a separate app from outside the repo. Add
`--device` with an unlocked Android device attached to launch it and check
that `.mr` posts a frame.
