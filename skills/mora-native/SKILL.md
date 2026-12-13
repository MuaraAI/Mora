---
name: mora-native
description: Use when compiling Mora programs to Bytecode VM (--vm) or C99 native/shared binaries (--native, --shared), tuning MORA_NUM_THREADS, inspecting Arena IR, binding C ABI extern fn, or loading/saving GGUF models.
license: Apache-2.0
---

# Mora Native AOT, Bytecode VM, C FFI & GGUF

Use this skill for Tokio-free execution via **Mora Bytecode VM (`--vm`)**, **Multi-Core Auto-SIMD C99 AOT (`--native` / `--shared`)**, the **O(1) Arena Memory Planner (`mora ir`)**, and offline **GGUF** weights with zero API keys.

- For core `.mr` syntax, `import`, and the 7 Transformer primitives: use `mora-lang`.

## Repository & Machine-Readable Docs

- **Repo:** https://github.com/MuaraAI/Mora
- **JSON Index (`llms.json`):** https://raw.githubusercontent.com/MuaraAI/Mora/main/llms.json
- **Native AOT & VM Guide:** https://raw.githubusercontent.com/MuaraAI/Mora/main/docs/native-aot-and-vm.md

## Build & Execution Targets

```bash
mora ir app.mr [--gpu=vulkan]                         # Inspect IR (+ GPU_MATMUL_FUSED fusion stats) + Arena Planner
mora run app.mr --vm                                  # Run via register Bytecode VM
mora run app.mr --hybrid                              # Offload pure tensor fns in agent apps to C99 IPC worker
mora build app.mr -o app [--slim] [--hybrid]          # Standalone binary AST bundle (MORA_BUNDLE_V02!)
mora build app.mr -o app --native                     # Native C99 binary (-O3 -march=native -pthread -lm)
mora build lib.mr -o libmora.a --staticlib --emit-header mora.h  # Static library (.a + .h) for C/Rust hosts
mora build app.mr -o app --native --gui               # Windows GUI subsystem (-mwindows / /SUBSYSTEM:WINDOWS)
mora build app.mr -o app --x64                        # Direct zero-C PE64 x86-64 backend (auto-fallbacks cleanly)
mora build app.mr -o app --native --timings           # Per-phase compiler & ~/.mora/store hit breakdown
mora build app.mr -o app --native --gpu=vulkan        # Native + live zero-header Vulkan 1.0 SPIR-V GPU offload
mora build app.mr -o app.cu --emit-c --gpu=cuda --emit-gpu k.cu     # CUDA C++ runtime & kernel emitter
mora build app.mr -o app.mm --emit-c --gpu=metal --emit-gpu k.metal # Metal Shading Language runtime & kernel
mora build app.mr -o app --native --portable          # Omit -march=native for cross-CPU distribution
mora build app.mr -o app.c --emit-c                   # Emit standalone C99 source only
mora build lib.mr -o libmora.so --shared --emit-header mora.h
mora build app.mr -o app --native --link helper.c     # Link external C / .o / .a / .so / -l libraries (or [native] in mora.toml)
mora-fast run app.mr                                  # Zero-dependency fast compiler with ~/.mora/store caching
```

Note: The self-hosting 13-module `morac` compiler (`compiler/`) compiles pure `.mr` systems, tensor, autograd, and GGUF programs via `--native` (`mora.toml`/`mora.lock`, `fmt`, `test`, `run`) and passes 3-stage fixed-point bootstrap (`stage2.c == stage3.c`).

## GPU Compute & Hybrid Offloading (`--gpu`, `--hybrid`)

- **Fusion Pass (`plan_gpu_offload`):** Lowers single-use `2D @ 2D` `MatMul + optional 1D bias + activation (relu|silu|tanh|sigmoid)` into `IrInstr::GpuMatmulFused` (disabled automatically when `autograd.*` is active).
- **Zero-Header Vulkan 1.0 (`--gpu=vulkan` / `--gpu=auto`):** Dynamically loads `libvulkan.so.1` / `libvulkan.1.dylib` via `dlopen`, executes embedded validated SPIR-V 1.0 shaders over persistently mapped staging buffers, and falls back transparently to CPU AVX2/NEON if no Vulkan GPU is available or `MORA_GPU=0`.
- **Hybrid Agent Offload (`--hybrid`):** Automatically compiles pure tensor subgraphs inside mixed agent/MCP/HTTP apps into an embedded C99 worker driven over stdin/stdout binary IPC (`MORA_HYBRID=0` opts out, `MORA_HYBRID_TRACE=1` logs dispatches).
- **Runtime Knobs:** `MORA_GPU=0` (force CPU fallback), `MORA_GPU_TRACE=1` (stderr device + dispatch summary), `MORA_GPU_MIN_OPS=<N>` (default `131072` matmul FLOPs / `65536` elemwise length).

## Backend Compatibility Matrix (Avoid `E0501`)

| Mora Feature | Interpreter | `--vm` | `--native` / `--shared` |
| --- | --- | --- | --- |
| Numeric/Tensor control flow, `trait`, `impl Trait for Type`, generics `[T: Trait]`, `schema`, `impl`, `import` | Yes | Yes | Yes |
| `list[T]`, `map[K, V]`, `Bytes`, bitwise, `defer`, `enum`, `Option`/`Result`/`match`/`?`, `str.*`, `fs.*`, `io.*`, `os.*`, `proc.*`, `chan[T]`/`Mutex[T]`/`select`, `http.*`, `net.*`, `ws.*`, `term.*`, `pty.*`, `crypto.*`, `regex.*`, `yaml.parse`, `gzip`/`zip`, `sys.hardware`, `safetensors.*`, `tok.*`, `time.*`, `db.*`, `mcp.*`, `toml.parse`, `json.*` | Yes | `E0501` (subset) | Yes (modular C99 runtime, 0 overhead if unused) |
| Tensors `@`, broadcasting, symbolic dim arithmetic, activations, losses, 7 Transformer primitives | Yes | Yes | Yes (SIMD AVX2/NEON + `pthread`) |
| `env.get`, `env.get_or`, `env(key)` | Yes | Yes | Yes |
| `gguf.meta`, `gguf.load` + runtime shape check (`E0402`) | Yes | Yes | Yes (conditional pure-C99) |
| `autograd.*` + constant `json.parse("<lit>", f32[...])` | Yes | Yes | Yes (conditional C99 tape) |
| `extern fn`, `Ptr`, `ffi.*` (`dlopen`/`dlsym`/`dlclose`/`bytes_ptr`/`bytes_from_ptr`/`callback`), `--shared`, `--staticlib` | Yes (`ffi.dlopen`/`bytes_ptr`) | No | Yes |
| `gguf.save`, `gguf.set_meta`, `gguf.tensors`, `llm.*`, `py.*` | Yes | `E0501` | `E0501` |

## Multi-Core Threading (`pthread` / Win32) & Arena Memory Model

- **Multi-core matmul:** 2D×2D matrix multiplication in C99 uses cache-blocked **6x16 AVX2/FMA** or **ARM NEON** auto-SIMD microkernels and spawns worker threads (`pthread_create` on POSIX, `_beginthreadex` / `InitOnceExecuteOnce` on Windows; auto-detects MSVC `cl`, `clang`, `gcc`, or `MORA_CC`) when `threads > 1 && m >= 16 && (m * k * n) >= 262144`.
- Tune worker threads with **`MORA_NUM_THREADS`** (`1..=32`; defaults to `_SC_NPROCESSORS_ONLN`, fallback `1`).
- **O(1) Arena Lifetime:** `arena_planner` inserts `ARENA_MARK`/`ARENA_RESET` per loop iteration whenever no arena variable escapes the loop or comes from parameters, and promotes returned values via `PROMOTE_TO_CALLER`.

## C ABI FFI (`extern fn`, `ffi.*`, `--shared`, `--staticlib`)

- Allowed C ABI types in `extern fn` and exported non-`main` functions under `--shared` / `--staticlib`: `i64` (`int64_t`), `f32` (`float`), `bool`, `str` (`const char *`), `Ptr` (`void *`), `void`, `f32[...]` (`MoraTensor`), and flat C-ABI `schema`s.
- `--shared` and `--staticlib` export runtime helpers `mora_tensor_view(...)` and `mora_free_tensor(...)` alongside user `mora_<fn_name>(...)` functions (full prototypes generated via `--emit-header`).
- Dynamic loading & zero-copy `Bytes`: `ffi.dlopen(path)`, `ffi.dlsym(h, sym)`, `ffi.dlclose(h)`, `ffi.bytes_ptr(b)`, `ffi.bytes_from_ptr(p, len)`. Official starter & FFI packages live in `examples/packages/` (`redis`, `postgres`, `treesitter`, `ghostty_vt`, `whisper`, `ffmpeg`) and `packages/ai/onnxruntime`.

## Local GGUF (`F32`, `F16`, `BF16`, `Q8_0`, `Q4_0`, `Q4_K`/`Q4_K_M`, `Q6_K`)

- **Load & Metadata (`interpreter`, `--vm`, `--native`):**
  - `gguf.meta(path, key) -> str` reads GGUF v2/v3 metadata.
  - `let w: f32[32, 16] = gguf.load(path, "layer0.weight")` **MUST** carry a shape annotation (`E0304`). Native and VM backends verify actual tensor shapes at runtime via `AssertTensorShape` (`E0402`). GGML dimensions automatically reverse to row-major `[rows, cols]`.
  - Native codegen emits the `C99_GGUF_RUNTIME` parser only when the lowered IR actually invokes `gguf.meta` or `gguf.load`, and emits `C99_AUTOGRAD_RUNTIME` only when `autograd.*` is used.
- **Checkpoint Upsert (`interpreter` only):**
  - `gguf.set_meta(path, key, value_str)` and `gguf.save(path, name, tensor, [quant])` (optional `"f32"`, `"f16"`, `"bf16"`, `"q8_0"`, `"q4_0"`, `"q4_k"`, `"q4_k_m"`, `"q4_k_s"`, `"q6_k"`; `q8_0`/`q4_0` require element count divisible by `32`, `q4_k`/`q6_k` divisible by `256`). Upserts update/insert the target key or tensor while preserving all existing GGUF entries.

## Short C ABI + GGUF Example

```text
extern fn scale_add(a: f32, b: f32) -> f32

fn main() {
    let p = env.get_or("MORA_GGUF_PATH", "")
    if len(p) > 0 {
        let w: f32[32, 16] = gguf.load(p, "layer0.weight")
        print(mean(w))
    } else {
        print(scale_add(2.0, 3.0))
    }
}
```
