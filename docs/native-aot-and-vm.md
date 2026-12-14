# Native C99 AOT, GPU Compute, Bytecode VM & C FFI

> Language: **English** | [Bahasa Indonesia](native-aot-and-vm_ID.md)

Mora compiles compute, Transformer, autograd, and local GGUF inference workloads through **Mora IR**, an optional **GPU Subgraph Fusion Pass (`--gpu`)**, and an **Automatic Arena Memory Planner** into either a dependency-free **register Bytecode VM (`--vm`)** or standalone **Native C99 Multi-Core Auto-SIMD / GPU machine code (`--native` / `--gpu` / `--shared` / `--emit-c`)**.

---

## 1. Execution Backend Support Matrix (`E0501`)

All three execution modes share the same parser, `import` module resolver, and static shape checker. Backend restrictions are reported as **`E0501`** where supported; some VM runtime restrictions may report `E0401`.

| Language Feature | Interpreter (`mora run` / bundle) | Bytecode VM (`--vm`) | Native C99 AOT (`--native` / `--shared`) |
| --- | --- | --- | --- |
| Functions, `schema` (incl. `str`, `list[T]`, `map[K, V]`, `ProcResult`, nested `schema`), `impl` blocks (`Type::fn`, `self`, `var self`), closures (`\|x\| ...`, `fn(...) -> ...`), `f64` double-precision scalars, control flow (`if`, `while`, `for 0..n`), `import` | Yes | Numeric/Tensor/`schema`/`impl`/`f64` (`list`/`map`/`ProcResult`/closures -> `E0501`) | Yes |
| `list[T]`, `map[K, V]`, `for .. in list[T]`, `.push`, `append`, `.get`/`.has`/`.remove`/`.keys`/`.values`, `enum` (incl. `list[Self]`/`map[K, Self]`), `Option[T]`, `Result[T, E]`, exhaustive `match`, postfix `?`, `str.*` (`split`, `replace`, `slice`, `join`, `byte_at`, `from_byte`, ...), `fs.*`, `os.{args, exit, pid, chmod}`, `proc.run`, `io.{eprint, read_line}` | Yes | `E0501` | Yes (conditional `C99_SYS_RUNTIME` / `C99_OS_RUNTIME`, 0 overhead if unused) |
| Tensors `f32[...]`, `@`, broadcasting `+ - * /`, activations, losses | Yes | Yes | Yes (Auto-SIMD AVX2/NEON + `pthread`) |
| 7 Transformer ops (`silu`, `rmsnorm`, `embed`, `rope`, `cache_write`, `kv_attention`, `causal_attention`) | Yes | Yes | Yes |
| `env.get`, `env.get_or`, `env(key)` | Yes | Yes | Yes |
| `gguf.meta`, `gguf.load` (`F32`/`F16`/`BF16`/`Q8_0`/`Q4_0`/`Q4_K`/`Q6_K`) + `AssertTensorShape` (`E0402`) | Yes | Yes | Yes (conditional pure C99 runtime) |
| `autograd.*` + constant `json.parse("<lit>", f32[...])` | Yes | Yes | Yes (conditional C99 autograd tape, 0 overhead if unused) |
| GPU compute offloading (`--gpu`, `--emit-gpu`, `GPU_MATMUL_FUSED`) | No | `GPU_MATMUL_FUSED` CPU parity | Yes (Vulkan 1.0 live; CUDA `.cu` & Metal `.metal`/`.mm` codegen) |
| `extern fn` + `--link` & C ABI shared exports (`--shared --emit-header`) | No | No | Yes |
| Bare-metal freestanding C99 (`--freestanding` / `--emit-c --freestanding`) | No | No | Yes (`-ffreestanding -nostdlib`, 64 KiB static arena, `mora_kernel_main`) |
| `gguf.save`, `gguf.set_meta` | Yes | `E0501` | Yes (Rust backend; covered by `p78_`) |
| `gguf.tensors`, `time.*`, `db.*`, `mcp.*` | Yes | `E0501` | `E0501` |
| `proc.spawn`/`ChildProc`, `chan[T]`/`select`, `os.signal_chan`, `unix.*`, `llm.*` (incl. `llm.decide`/`llm.decide_many`/`Calibrated[T]`), `calibrate.*`, `http.*`, `toml.parse`, non-literal `json.*`, `py.*`, `spawn`/`join`, `try`/`catch` | Yes | `E0501` | `E0501` |
| Hybrid offload (`mora run --hybrid` / `mora build --hybrid`) | Interpreter + embedded C99 worker IPC (`MORA_HYBRID=0` opt-out) | No | Yes (automatic offload for pure tensor functions) |

`defer` blocks also run when an Interpreter or `--vm` program fails at runtime, in LIFO order and with the original error preserved. Native C99 builds currently terminate directly from runtime helpers, so their error paths do not run pending `defer` cleanup yet.

---

## 2. Mora IR & Automatic Arena Memory Planner (`mora ir`)

Inspect the lowered register IR and arena lifetime decisions for any supported program:

```bash
mora ir examples/mlp_bench.mr
mora ir examples/mlp_bench.mr --json
```

`arena_planner.rs` statically analyzes tensor and string lifetimes (`plan_arenas`) to provide **O(1) temporary memory reclamation** without garbage collection pauses:
- **Frame Arenas (`ARENA_MARK` / `ARENA_RESET`):** Allocates transient computation intermediates inside a contiguous frame slab and rewinds in O(1) when leaving the scope.
- **Per-Iteration Loop Resets (`loop_arena_resets`):** Inserts `ARENA_MARK` / `ARENA_RESET` around loop steps whenever no arena allocation inside the loop escapes the loop or mutates an incoming function parameter (`k_cache = cache_write(k_cache, ...)` stays loop-safe).
- **Return Promotion (`PROMOTE_TO_CALLER`):** Values returned from a function are automatically allocated in or promoted to the caller's region so frame resets never invalidate live return tensors.

---

## 3. Native C99 Auto-SIMD AOT (`--native`, `--portable`, `--emit-c`)

```bash
# Host-tuned native binary (-std=c99 -O3 -march=native -pthread -lm)
mora build examples/mlp_bench.mr -o ./mlp_native --native

# Cross-CPU portable binary (omits -march=native)
mora build examples/mlp_bench.mr -o ./mlp_portable --native --portable

# Standalone generated C99 source only
mora build examples/linear_relu.mr -o ./linear_relu.c --emit-c
```

### Multi-Core Cache-Blocked GEMM & SIMD

In generated C99 code (`src/codegen_native/`):

Note: Mora also ships a 13-module pure-Mora self-hosting compiler `morac` under [`compiler/`](../compiler/mora.toml) that compiles native C99 executables (including symbolic tensor checks `E0301`-`E0305`, NN/Transformer ops, autograd, GGUF, `fmt`, `test`, `run`, and `mora.toml`/`mora.lock`) and reproduces itself identically (`stage2.c == stage3.c`).
- 2D matrix multiplications use cache-blocked kernels tailored for compiler auto-vectorization (**AVX2/FMA** on x86_64, **ARM NEON** on AArch64 when built with `--native`, or baseline portable vectorization with `--portable`).
- Worker threads parallelize rows automatically using POSIX threads (`pthread_create`) or Win32 native threads (`_beginthreadex` and `InitOnceExecuteOnce` on Windows) whenever `threads > 1 && m >= 16 && (m * k * n) >= 262144`. `driver.rs` auto-detects `MORA_CC`, MSVC `cl`, `clang`, or `gcc`/`cc`.
- Tune worker thread concurrency at runtime via **`MORA_NUM_THREADS`** (clamped to `1..=32`; defaults to online CPU count `_SC_NPROCESSORS_ONLN` on POSIX / active processors on Windows, falling back to `1`):

```bash
MORA_NUM_THREADS=1 ./mlp_native
MORA_NUM_THREADS=4 ./mlp_native
```

For `examples/compare/compute/mora/mlp_compute.mr`, `--native` produces a standalone **`50,600 B` (~49.4 KiB)** Linux ELF linked only against `libc`/`libm`/`libpthread`.

---

## 4. GPU Compute Backend via Mora IR (`--gpu`, `--emit-gpu`)

Pass `--gpu` (`auto`, `vulkan`, `cuda`, `metal`) on `mora build` or `mora ir` to lower eligible tensor subgraphs onto GPU compute kernels while preserving static shape checking (`E0301`-`E0304`) and Arena memory lifetimes (`src/gpu.rs`):

```bash
# Inspect fused GPU IR subgraphs (`GPU_MATMUL_FUSED`) and statistics
mora ir examples/compare/compute/mora/mlp_compute.mr --gpu=vulkan

# Compile native executable with embedded SPIR-V 1.0 Vulkan Compute runtime (zero Vulkan SDK headers needed)
mora build examples/compare/compute/mora/mlp_compute.mr -o ./mlp_gpu --native --gpu=vulkan

# Emit standalone CUDA C++ (.cu) or Metal Shading Language (.metal) kernels
mora build app.mr -o ./host_cuda.cu --emit-c --gpu=cuda --emit-gpu ./kernels.cu
mora build app.mr -o ./host_metal.mm --emit-c --gpu=metal --emit-gpu ./kernels.metal
```

How GPU offloading works under the hood:
- **Subgraph Fusion (`plan_gpu_offload`):** When autograd is inactive, single-use `2D @ 2D` `MatMul`, optional `1D` bias addition (`[M, N] + [N]` or `[1]`), and activation (`relu`, `silu`, `tanh`, `sigmoid`) collapse into one `IrInstr::GpuMatmulFused`, eliminating intermediate Arena allocations and host/device roundtrips. Standalone 2D@2D matmuls and matching-shape tensor elementwise ops (`+ - * /`) dispatch via `mora_gpu_matmul_tensor` and `mora_gpu_broadcast_op`.
- **Autograd offload:** Native GPU builds can dispatch 2D matmul and matching-shape elementwise operations from the autograd runtime, but the training graph is not GPU-resident. Vulkan copies operands into mapped GPU buffers and copies results back to host memory for each dispatched operation. RMSNorm, embedding, and causal-attention backward run on the CPU.
- **Zero-Header Live Vulkan 1.0 Runtime:** Non-GPU `--native` builds stay completely untouched (no `-ldl`, no GPU code). When `--gpu=vulkan` or `--gpu=auto` is passed, `mora` embeds pre-validated SPIR-V 1.0 compute shaders (`matmul_fused` 16x16 shared-memory tiled kernel and `elem_bin` 256-thread kernel) and loads `libvulkan.so.1` / `libvulkan.1.dylib` at runtime via `dlopen`, keeping persistently mapped growable device staging buffers (`HOST_VISIBLE | HOST_COHERENT`, preferring `DEVICE_LOCAL`) reused across loop iterations and freed cleanly via `mora_gpu_free()`.
- **Automatic CPU Fallback & Runtime Tuning:**
  - `MORA_GPU=0`: disables GPU initialization and runs exact CPU AVX2/NEON fallback kernels.
  - `MORA_GPU_TRACE=1`: prints selected GPU device name and exit dispatch/fallback counters (`[mora-gpu] summary ...`).
  - `MORA_GPU_MIN_OPS=<N>`: sets minimum FLOP/element threshold before dispatching to GPU (defaults to `131072` FLOPs for matmul, `65536` elements for elementwise; set `1` to force small tensors onto GPU).

---

## 5. Conditional Offline GGUF & Autograd Runtimes in Native & VM

Both `--vm` and `--native` support `gguf.meta(path, key)` and `gguf.load(path, tensor_name)` across `F32`, `F16`, `BF16`, `Q8_0`, `Q4_0`, `Q4_K` (`Q4_K_M`/`Q4_K_S`), and `Q6_K`, as well as reverse-mode `autograd.*` loops:
- Code generation emits `C99_GGUF_RUNTIME` only when the lowered IR actually uses `GgufMeta` or `GgufLoad`, and emits `C99_AUTOGRAD_RUNTIME` only when the IR uses `autograd.*` (zero binary bloat or C ABI changes for pure inference/compute kernels).
- GGML dimension ordering is automatically reversed to Mora row-major `[rows, cols]`.
- `AssertTensorShape` validates the loaded rank and literal/bound dimensions at runtime (`E0402` on mismatch).

```bash
MORA_TINY_LLM_GGUF=./weights.gguf ./tiny_llm_native
```

---

## 6. Bidirectional C ABI FFI (`extern fn`, `--link`, `--shared`, `--emit-header`)

### Calling C Libraries from Mora (`extern fn` + `--link`)

Declare C ABI signatures directly in `.mr` and link extra `.c`, `.o`, `.a`, `.so`, or `-l<name>` libraries:

```text
extern fn scale_add(a: f32, b: f32) -> f32
```

```bash
mora build app.mr -o app --native --link helper.c
```

Supported C ABI types for both `extern fn` parameters/returns and exported `--shared` functions (enforced statically by `mora check` -> **`E0306`**):
- `i64` -> `int64_t`
- `f32` -> `float`
- `f64` -> `double`
- `bool` -> `bool` / `int`
- `str` -> `const char *`
- `void` -> `void`
- `f32[...]` -> `MoraTensor`

(`list[T]` and `schema` across `extern fn` boundaries are rejected statically with `E0306`.)

### Exporting a Mora Shared Library (`--shared --emit-header`)

Compile [`examples/native_kernel.mr`](../examples/native_kernel.mr) into a C shared library and matching `.h` header:

```bash
mora build examples/native_kernel.mr -o ./libkernel.so --shared --emit-header ./kernel.h
```

Cross-compile for Android through the NDK without a `MORA_CC` wrapper:

```bash
ANDROID_NDK_HOME=$HOME/.android-sdk/ndk/27.0.12077973 ANDROID_API=34 \
  mora build examples/native_kernel.mr -o ./libmora_abi.so --shared \
  --target aarch64-linux-android
```

Supported targets are `aarch64-linux-android` and `x86_64-linux-android`;
`--target` requires `--shared`. The NDK is resolved from `ANDROID_NDK_HOME` /
`ANDROID_NDK_ROOT`, then `$ANDROID_SDK_ROOT/ndk`, then
`$HOME/.android-sdk/ndk`; `ANDROID_API` selects the clang wrapper (default
`34`). `morac build` accepts the same `--target` flag.

Generated shared libraries export:
- User non-`main` functions prefixed as `mora_<fn_name>(...)`
- C runtime tensor helpers `mora_tensor_view(float *data, size_t rank, const int64_t *dims)` and `mora_free_tensor(MoraTensor t)`

These can be linked from any C/C++/Rust application or loaded directly from Python via `ctypes`.
