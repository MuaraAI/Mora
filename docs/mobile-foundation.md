# Mora platform foundations: mobile, web, desktop

Mora's default native target is desktop/server. Mobile and web are platform
foundations built on the same ABI, not separate app languages. An application
is `.mr`; Android does not require Java or Kotlin app code, and the web
foundation will not require hand-written JavaScript app code.

## Mobile foundation (Android)

The app layer is a shared library produced from `.mr`:

```text
Android OS
  NativeActivity (framework class, no app code)
    native_app_glue (NDK)
      android_main -> bridge.c -> mora_android_start / mora_android_command
        .mr library (app.mr)
```

- `android:hasCode="false"` and no `classes.dex`; the APK carries only the
  manifest, resources, and the native library.
- [`packages/android/host/bridge.c`](../packages/android/host/bridge.c) owns
  process entry, lifecycle commands, window/surface, input events, and logging.
  The [shared APK builder](../packages/android/README.md) links it for `.mr`
  apps outside this repo as well as the demo.
- Frameworks sit above it as `.mr` packages: canvas, widgets, navigation,
  state. The compiler stays free of app-framework concepts.

Current proof: `examples/android-native/` runs on a physical RMX2195
(Android 11, arm64), fills the NativeActivity surface from `.mr`, forwards
touch events, and logs `.mr` output plus lifecycle commands.

### Foundation surface (phases)

1. **Entry + lifecycle** — proven: `mora_android_start`, command forwarding,
   `hasCode=false` APK.
2. **Window, surface, input** — proven: the bridge exposes `ANativeWindow`
   size/fill and forwards touch/key events, and `packages/android` wraps the
   raw codes as `AndroidCommand`, `AndroidWindow`, and `AndroidInput`
   (`window=720x1600 filled=1`, `input kind=2 action=0 x=300 y=600` on a
   physical RMX2195). Canvas (`canvas_begin`/`fill`/`present`), a 5x7 bitmap
   font (`font.mr`/`text.mr`), layout/gesture helpers, and a widget layer
   (`widget.mr`: label, hit-tested button, checkbox, scroll list, text field)
   plus route state (`navigation.mr`), scroll math (`scroll.mr`), key/text
   input (`input.mr`), and foundation slots (`store.mr`) are in
   `packages/android`. Press feedback, fling impulses, and content-rect-aware
   layout (window 1600 vs content 1529 including system bars) are wired. A
   richer framework (timed animation, layout constraints) remains to be
   built, and a NativeActivity soft keyboard still needs an input connection
   before IME resize can be claimed.
3. **Platform services** — logging, assets, permission check/request,
   clipboard, storage paths; all through host externs, never Java in the app.
4. **Framework example** — a small `.mr` UI package (canvas + text + buttons)
   that another project can depend on, not a compiler feature.

### Android ABI notes

- `--target aarch64-linux-android` / `x86_64-linux-android` selects the NDK
  clang wrapper; the library is a normal C ABI `.so`.
- `NativeActivity` is the only Android entry that avoids app Java/Kotlin. It
  is an OS-provided class, not app code.
- `native_app_glue` is compiled into the same `.so`; no Gradle, no AndroidX.

## Web foundation (later)

The same rule applies: `.mr` compiled to the browser target, with a small host
bridge for DOM, events, and lifecycle. Hand-written JavaScript stays at the
foundation layer, not in the application.

## Desktop (default)

`mora build --native` already produces a standalone native binary with no
runtime language shell. Desktop/server remains the default path; mobile and
web reuse its C ABI model.
