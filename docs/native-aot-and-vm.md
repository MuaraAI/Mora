# Native C99 AOT, Bytecode VM, Arena IR & C FFI

> Language: **English** | [Bahasa Indonesia](native-aot-and-vm_ID.md)

Mora compiles compute, Transformer, and local GGUF inference workloads through **Mora IR** and an **Automatic Arena Memory Planner** into either a dependency-free **register Bytecode VM (`--vm`)** or standalone **Native C99 Multi-Core Auto-SIMD machine code (`--native` / `--shared` / `--emit-c`)**.

---

## 1. Execution Backend Support Matrix (`E0501`)

All three execution modes share the same parser, `import` module resolver, and static shape checker. Features restricted to the Interpreter runtime fail clearly at IR lowering time with diagnostic code **`E0501`**:

| Language Feature | Interpreter (`mora run` / bundle) | Bytecode VM (`--vm`) | Native C99 AOT (`--native` / `--shared`) |
| --- | --- | --- | --- |
| Functions, `schema`, control flow (`if`, `while`, `for 0..n`), `import` | Yes | Yes | Yes |
| Tensors `f32[...]`, `@`, broadcasting `+ - * /`, activations, losses | Yes | Yes | Yes (Auto-SIMD AVX2/NEON + `pthread`) |
| 7 Transformer ops (`silu`, `rmsnorm`, `embed`, `rope`, `cache_write`, `kv_attention`, `causal_attention`) | Yes | Yes | Yes |
| `env.get`, `env.get_or`, `env(key)` | Yes | Yes | Yes |
| `gguf.meta`, `gguf.load` (`F32`/`F16`/`BF16`/`Q8_0`/`Q4_0`/`Q4_K`/`Q6_K`) + `AssertTensorShape` (`E0402`) | Yes | Yes | Yes (conditional pure C99 runtime) |
| `autograd.*` + constant `json.parse("<lit>", f32[...])` | Yes | Yes | Yes (conditional C99 autograd tape, 0 overhead if unused) |
| `extern fn` + `--link` & C ABI shared exports (`--shared --emit-header`) | No | No | Yes |
| `gguf.save`, `gguf.set_meta`, `gguf.tensors`, `fs.*` | Yes | `E0501` | `E0501` |
| `llm.*`, `http.*`, non-literal `json.*`, `py.*`, `spawn`/`join`, `try`/`catch`, `list[T]` | Yes | `E0501` | `E0501` |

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

In generated C99 code (`src/codegen_native.rs`):
- 2D matrix multiplications use cache-blocked kernels tailored for compiler auto-vectorization (**AVX2/FMA** on x86_64, **ARM NEON** on AArch64 when built with `--native`, or baseline portable vectorization with `--portable`).
- Worker threads parallelize rows automatically using POSIX threads (`pthread_create`) whenever `threads > 1 && m >= 16 && (m * k * n) >= 262144`.
- Tune worker thread concurrency at runtime via **`MORA_NUM_THREADS`** (clamped to `1..=32`; defaults to online CPU count `_SC_NPROCESSORS_ONLN`, falling back to `1`):

```bash
MORA_NUM_THREADS=1 ./mlp_native
MORA_NUM_THREADS=4 ./mlp_native
```

For `examples/compare/compute/mora/mlp_compute.mr`, `--native` produces a standalone **`50,408 B` (~49.2 KiB)** Linux ELF linked only against `libc`/`libm`/`libpthread`.

---

## 4. Conditional Offline GGUF & Autograd Runtimes in Native & VM

Both `--vm` and `--native` support `gguf.meta(path, key)` and `gguf.load(path, tensor_name)` across `F32`, `F16`, `BF16`, `Q8_0`, `Q4_0`, `Q4_K` (`Q4_K_M`/`Q4_K_S`), and `Q6_K`, as well as reverse-mode `autograd.*` loops:
- Code generation emits `C99_GGUF_RUNTIME` only when the lowered IR actually uses `GgufMeta` or `GgufLoad`, and emits `C99_AUTOGRAD_RUNTIME` only when the IR uses `autograd.*` (zero binary bloat or C ABI changes for pure inference/compute kernels).
- GGML dimension ordering is automatically reversed to Mora row-major `[rows, cols]`.
- `AssertTensorShape` validates the loaded rank and literal/bound dimensions at runtime (`E0402` on mismatch).

```bash
MORA_TINY_LLM_GGUF=./weights.gguf ./tiny_llm_native
```

---

## 5. Bidirectional C ABI FFI (`extern fn`, `--link`, `--shared`, `--emit-header`)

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

Generated shared libraries export:
- User non-`main` functions prefixed as `mora_<fn_name>(...)`
- C runtime tensor helpers `mora_tensor_view(float *data, size_t rank, const int64_t *dims)` and `mora_free_tensor(MoraTensor t)`

These can be linked from any C/C++/Rust application or loaded directly from Python via `ctypes`.
