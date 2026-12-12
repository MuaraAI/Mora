# Android ABI spike

One Activity, one JNI shim, one `.mr` library: proves the host contract in
[`docs/android-abi-spike.md`](../../docs/android-abi-spike.md) on an emulator.

```sh
export ANDROID_SDK_ROOT=$HOME/.android-sdk
./build.sh    # requires SDK 34, build-tools 34.0.0, NDK 27.0.12077973, JDK 17+
./run.sh      # boots an x86_64 AVD, installs, checks cancellation + completion
```

Layout: `lib.mr` (exports), `jni_shim.c`, `MainActivity.java`,
`AndroidManifest.xml`; `build.sh` and `run.sh` are Gradle-free.
