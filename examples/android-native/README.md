# Mora Android IME demo

The app code is `.mr`. The shared `MoraImeActivity` supplies Android's
`InputConnection` and is the only Java host code in the APK. It still uses
`NativeActivity` and `native_app_glue` to load `libmora_native.so` and invoke
the `.mr` callbacks.

The example calls the [shared Android builder](../../packages/platform/android/README.md).
Its app-specific inputs are `app.mr` and `AndroidManifest.xml`.

```sh
export ANDROID_SDK_ROOT=$HOME/.android-sdk
ANDROID_ABI=arm64 ./build.sh   # needs NDK 27 and mora/morac --target
./run.sh
```

`run.sh` uses a 720×1600 device with the standard Gboard QWERTY layout and an
unlocked screen. It checks navigation and fling, opens the keyboard, taps
two Gboard keys, deletes one, and presses Done. It requires the content
area to shrink when the keyboard opens and recover when it closes.

On the RMX2195, the content height changed from 1529 px to 989 px and back.
IME text reaches the app as UTF-8; the example's 5×7 font only draws its
limited set of glyphs.

This is the mobile foundation direction: Android owns `NativeActivity`, the
bridge owns platform plumbing, and frameworks (UI, input, canvas) belong in
`.mr` packages on top.
