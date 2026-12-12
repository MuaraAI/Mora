# No-Java Android app

`app.mr` is the whole app side of this spike. The APK has
`android:hasCode="false"`, no `classes.dex`, and no Java/Kotlin source.
Android's `NativeActivity` loads `libmora_native.so`, `native_app_glue`
forwards the process entry and lifecycle commands, and the bridge calls the
exported `.mr` functions.

The example calls the [shared Android builder](../../packages/android/README.md).
Its app-specific inputs are `app.mr` and `AndroidManifest.xml`.

```sh
export ANDROID_SDK_ROOT=$HOME/.android-sdk
ANDROID_ABI=arm64 ./build.sh   # needs NDK 27 and mora/morac --target
./run.sh
```

Expected log:

```text
MoraNative: mora-android start
MoraNative: mora-android cmd=1 name=init_window
MoraNative: mora-android window=720x1600 canvas=true
MoraNative: mora-android button_pressed
MoraNative: mora-android route=1
MoraNative: mora-android scroll=736 impulse=-88
MoraNative: mora-android fling=905
MoraNative: mora-android text cp=72 value=H
...
PASS: no-Java app exercised routes, scroll, and text input
```

The app imports `packages/android/src/widget.mr`: typed lifecycle/window/input,
a 5x7 bitmap text layer, layout/gesture helpers, label/button/checkbox
widgets, route navigation, a scrollable list with fling, text input, press
feedback, and content-rect-aware layout.

Surface fill and touch forwarding require the screen to be on and unlocked
(the run script taps the visible activity).

This is the mobile foundation direction: Android owns `NativeActivity`, the
bridge owns platform plumbing, and frameworks (UI, input, canvas) belong in
`.mr` packages on top.
