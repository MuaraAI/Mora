# No-Java Android app

`app.mr` is the whole app side of this spike. The APK has
`android:hasCode="false"`, no `classes.dex`, and no Java/Kotlin source.
Android's `NativeActivity` loads `libmora_native.so`, `native_app_glue`
forwards the process entry and lifecycle commands, and the bridge calls the
exported `.mr` functions.

```sh
export ANDROID_SDK_ROOT=$HOME/.android-sdk
SPIKE_ABI=arm64 ./build.sh   # needs NDK 27 and mora/morac --target
./run.sh
```

Expected log:

```text
MoraNative: mora-android start
MoraNative: mora-android cmd=10
...
PASS: no-Java NativeActivity entry reached .mr code
```

This is the mobile foundation direction: Android owns `NativeActivity`, the
bridge owns platform plumbing, and frameworks (UI, input, canvas) belong in
`.mr` packages on top.
