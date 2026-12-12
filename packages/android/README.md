# mora-android

Typed foundation for `.mr` Android apps. The host bridge (NativeActivity +
`native_app_glue`) provides three externs:

- `mora_host_log`
- `mora_host_window_size`
- `mora_host_fill`

Modules: `types.mr` (commands/window/input/rect/color), `android.mr`
(host window/log), `canvas.mr` (batched frames), `font.mr`/`text.mr` (5x7
text), `layout.mr`, `gesture.mr`, `scroll.mr`, `store.mr`, `navigation.mr`,
`input.mr`, and `widget.mr` (button/label/checkbox/list/text field). No Java/Kotlin app code is involved.

See `docs/mobile-foundation.md` and `examples/android-native/`.
