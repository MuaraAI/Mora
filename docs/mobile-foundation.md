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

- The stock `NativeActivity` mode has `android:hasCode="false"` and no DEX.
  Apps that opt into the shared `MoraImeActivity` get just the host editor
  in `classes.dex`. Their own source is still `.mr`.
- [`packages/platform/android/host/bridge.c`](../packages/platform/android/host/bridge.c) owns
  process entry, lifecycle commands, window/surface, input events, and logging.
  The [shared APK builder](../packages/platform/android/README.md) links it for `.mr`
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
   size/fill and forwards touch/key events, and `packages/platform/android` wraps the
   raw codes as `AndroidCommand`, `AndroidWindow`, and `AndroidInput`
   (`window=720x1600 filled=1`, `input kind=2 action=0 x=300 y=600` on a
   physical RMX2195). Canvas (`canvas_begin`/`fill`/`present`, plus
   `canvas_fill_alpha`, `canvas_round_rect`, `canvas_clip_push`/`canvas_clip_pop`
   and `canvas_image`; the pixel code is in `host/canvas_ops.h`), vsync ticks
   (`frame_request()`, delivered as `AndroidCommand::Frame`), a 5x7 bitmap
   font (`font.mr`/`text.mr`), TrueType text (`ttf.mr`: `ttf_load`,
   `canvas_ttf`, `ttf_width`, `ttf_wrap`; UTF-8 in, system fonts such as
   `/system/fonts/Roboto-Regular.ttf`, rasterized by the vendored
   `stb_truetype.h` in `host/font_ops.h`), PNG/JPEG decoding (`image.mr`: `image_decode`, `canvas_image_scaled`,
   `image_fit`, `image_free`; vendored `stb_image.h` in `host/image_ops.h`),
   multiline input (`input_show_keyboard_multiline` plus `widget_text_area`),
   density (`density.mr`:
   `android_density`, `density_dp`, `density_sp`), light and dark themes (`theme.mr`:
   `theme_current` follows the system night mode live; widgets take an `AndroidTheme`),
   layout/gesture helpers, and a widget layer
   (`packages/ui/android-widgets`: label, button, checkbox, switch, tabs, modal dialog,
   scroll list, text field, route state) on top of it, scroll math (`scroll.mr`), key/text
   input (`input.mr`), and foundation slots (`store.mr`) are in
   `packages/platform/android`. Press feedback, fling impulses, and content-rect-aware
   layout are wired. The IME host delivers UTF-8 snapshots as `TextChanged`.
   On the RMX2195, Gboard reduced the reported content height from 1529 to 989
   pixels; Done restored it to 1529.
3. **Platform services** — logging, bundled APK assets, and app-private
   files are available through the shared host. The opt-in Java host also
   exposes clipboard text and runtime permission checks and requests.
4. **Framework example** — a small `.mr` UI package (canvas + text + buttons)
   that another project can depend on, not a compiler feature.

### Measured baseline

Hello-world apps on one phone (RMX2195, Android 11, 720x1600), release builds.
Each app was installed fresh, then cold-started 10 times with
`am start -S -W` (`TotalTime`), with PSS read from `dumpsys meminfo` three
seconds after each start. The Kotlin app is plain `android.app.Activity` views
with R8 and no AndroidX or Compose, so it is a lower bound for Kotlin.

| App | APK | Cold start, median (range) | PSS, median |
|---|---|---|---|
| Kotlin, one TextView and one Button | 18.3 KB | 538 ms (455 to 2526) | 32.9 MB |
| Mora example, no model asset | 188.9 KB | 504 ms (378 to 1630) | 11.8 MB |

What this supports: Mora uses about 2.8 times less memory in this case. Cold
start is within run-to-run noise, so no speed claim follows from it. The APK is
about 10 times larger because it ships an arm64 native library.

Limits: the screens differ (Mora draws four buttons and a field), each app was
run 10 times in a fixed order, and CPU, battery and frame time were not
measured. No React Native baseline exists yet. On-device inference (100 tokens
in 92 to 104 ms, about 30 MB PSS with the 2-layer model) has no Kotlin
comparison.

### Android ABI notes

- `--target aarch64-linux-android` / `x86_64-linux-android` selects the NDK
  clang wrapper; the library is a normal C ABI `.so`.
- Both the stock and IME hosts keep Android code out of the `.mr` application.
  The IME Activity supplies Android's `InputConnection` on the UI thread.
- `native_app_glue` is compiled into the same `.so`; no Gradle, no AndroidX.

## Web foundation (later)

The same rule applies: `.mr` compiled to the browser target, with a small host
bridge for DOM, events, and lifecycle. Hand-written JavaScript stays at the
foundation layer, not in the application.

## Desktop (default)

`mora build --native` already produces a standalone native binary with no
runtime language shell. Desktop/server remains the default path; mobile and
web reuse its C ABI model.
