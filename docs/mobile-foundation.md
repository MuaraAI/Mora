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
- The bridge owns Android plumbing: process entry, lifecycle commands,
  future window/surface/input wiring, logging, assets, permissions.
- Frameworks sit above it as `.mr` packages: canvas, widgets, navigation,
  state. The compiler stays free of app-framework concepts.

Current proof: `examples/android-native/` runs on a physical RMX2195
(Android 11, arm64) and logs `.mr` output plus lifecycle commands.

### Foundation surface (phases)

1. **Entry + lifecycle** — proven: `mora_android_start`, command forwarding,
   `hasCode=false` APK.
2. **Window, surface, input** — C bridge exposes `ANativeWindow`, buffer
   geometry, touch/key events; `.mr` package wraps them with typed values.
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
