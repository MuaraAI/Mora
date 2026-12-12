# ABI consumer

Second independent consumer of the exported `.mr` C ABI. Unlike the Android
spike, this is a plain Mora program: it declares the symbols with `extern fn`,
links the shared library, and runs on the host.

```sh
# morac from a release or a local build
MORA_BIN=/path/to/morac ./run.sh
# consumer_ok add=42 sum=503995607 timeout=-2
```

The library source is shared with the Android spike
(`examples/android-spike/lib.mr`) so both hosts exercise the same exports.
