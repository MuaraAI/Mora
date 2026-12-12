# mora-android

Typed foundation for `.mr` Android apps. The host bridge (NativeActivity +
`native_app_glue`) provides three externs:

- `mora_host_log`
- `mora_host_window_size`
- `mora_host_fill`

Applications and frameworks use `AndroidCommand`, `AndroidWindow`,
`AndroidInput`, `android_window`, `android_fill`, `android_log`, and
`android_input_from_raw`. No Java/Kotlin app code is involved.

See `docs/mobile-foundation.md` and `examples/android-native/`.
