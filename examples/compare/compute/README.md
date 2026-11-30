# Mora Native Auto-SIMD vs Mojo, Julia, C99, NumPy & PyTorch CPU

> Language: **English** | [Bahasa Indonesia](README_ID.md)

Head-to-head local tensor compute comparison (**without HTTP/LLM I/O**) verifying the **Mora IR + Automatic Arena Memory Planner + C99 Auto-SIMD AOT (`mora build --native`)** backend and **Mora Bytecode VM (`mora run --vm`)**.

Identical deterministic workload (`~4.03 GFLOPs` total, `f32`):
- `x: [64, 512]`, `w1: [512, 512]`, `b1: [512]`, `w2: [512, 256]`, `b2: [256]`
- `80`-step loop: `h = silu(x @ w1 + b1)`, `out = relu(h @ w2 + b2)`, `acc += mean(out)`
- Automated numerical parity verification: every target must print `steps=80` and a matching `checksum` within `< 1e-2` (~`22.657`).

<p align="center">
  <img src="compute_benchmark.svg" alt="Mora Native vs Mojo, Julia, C99, NumPy and PyTorch Benchmark" width="100%" />
</p>

> Back to the 5-language AI Agent benchmark: [../README.md](../README.md) | Full methodology: [../../../docs/benchmarks.md](../../../docs/benchmarks.md)

## Package Structure

- **Mora (`.mr`):** [mora/mlp_compute.mr](mora/mlp_compute.mr) & shape-bug demo [mora/shape_bug.mr](mora/shape_bug.mr)
- **Mojo (`1.2.0` explicit 8-wide SIMD):** [mojo/mlp_compute.mojo](mojo/mlp_compute.mojo)
- **Julia (`1.13.4` JIT + OpenBLAS):** [julia/mlp_compute.jl](julia/mlp_compute.jl)
- **C99 (`gcc 16.2.1 -O3 -march=native`):** [c/mlp_compute.c](c/mlp_compute.c)
- **Python NumPy (`2.5.4` OpenBLAS):** [python/mlp_numpy.py](python/mlp_numpy.py)
- **Python PyTorch (`2.15.0+cpu`):** [python/mlp_torch.py](python/mlp_torch.py)
- **Measurement Harness (`posix_spawnp` + `wait4`):** [bench_compute.py](bench_compute.py)

## Measured Results (Intel i5-6300U AVX2/FMA, Linux `x86_64`)

### 1. Code Size, Binary Footprint, Dependencies & Shape Safety

| Metric | Mora `--native` | Mojo (`1.2.0`) | C99 (`-O3 -march=native`) | Julia (`1.13.4`) | NumPy (`2.5.4`) | PyTorch (`2.15.0+cpu`) |
| --- | --- | --- | --- | --- | --- | --- |
| **LOC (non-comment / total)** | **26 / 28** | 99 / 119 | 99 / 112 | 31 / 39 | 26 / 37 | 27 / 38 |
| **Standalone binary size** | **50,408 B (~49.2 KiB ELF)** | 63,152 B + **3 Modular `.so`** | **16,288 B (~15.9 KiB ELF)** | Runtime JIT + depot | Python + OpenBLAS | Python + Torch CPU |
| **Check / Build time** | `mora check` **2.56 ms** / `--native` **2.76s** | `mojo build` **9.72s** | `gcc` **210.76 ms** | Cold JIT per process | N/A | N/A |
| **Catches `[64, 512] @ [256, 256]` statically?** | **Yes (`mora check` -> `E0301`)** | Manual pointer offsets | Manual C indexing | Runtime error | Runtime error | Runtime error |

> **Mojo 1.2 technical note:** In the standalone `mojo==1.2.0` package, multi-core `parallelize` moved into `max` (`max.algorithm`), so [`mlp_compute.mojo`](mojo/mlp_compute.mojo) runs a single-threaded 8-wide AVX2 SIMD loop (matching `mora_native_1t`), and `mojo build` binaries still dynamically link 3 Modular shared libraries (`libKGENCompilerRTShared.so`, `libMSupportGlobals.so`, `libAsyncRTRuntimeGlobals.so`). By contrast, `mora build --native` links only system `libc`/`libm`/`libpthread` and includes multi-core `pthread` cache-blocked matmul out of the box.

### 2. End-to-End Speed, Peak RSS & Numerical Parity (`5` runs)

| Target | Avg / Min / Max | Peak RSS Max / Avg | Checksum (`parity < 1e-3`) |
| --- | --- | --- | --- |
| **`mora_native`** (`pthread` + AVX2/FMA + arena) | **356.56 ms** (306.98 / 408.57) | 8,668 / 8,566 KiB (~8.4 MiB) | `22.656700` |
| **`mojo_native`** (`mojo 1.2.0` SIMD 1T) | 416.81 ms (271.83 / 707.32) | 18,772 / 17,850 KiB (~17.4 MiB) | `22.656755` |
| **`mora_native_1t`** (`MORA_NUM_THREADS=1`) | 422.65 ms (347.30 / 481.04) | 8,564 / 8,526 KiB (~8.3 MiB) | `22.656700` |
| **`numpy`** (`OpenBLAS float32`) | 785.05 ms (521.65 / 1,303.77) | 40,084 / 39,946 KiB (~39.0 MiB) | `22.657161` |
| **`c99_o3`** (`gcc -O3 -march=native`) | 1,089.77 ms (838.94 / 1,541.53) | **4,160 / 4,136 KiB (~4.0 MiB)** | `22.657182` |
| **`julia`** (`1.13.4` cold startup + JIT, 3 runs) | 3,218.25 ms (3,110.03 / 3,358.78) | 321,308 / 320,229 KiB (~312.7 MiB) | `22.657144` |
| **`pytorch_cpu`** (`torch 2.15.0+cpu`) | 3,731.35 ms (3,457.35 / 4,132.20) | 254,612 / 254,493 KiB (~248.5 MiB) | `22.657185` |
| **`mora_vm`** (`mora run --vm`, 1 run) | 11,571.36 ms | 8,596 KiB (~8.4 MiB) | `22.656294` |

Honest summary:
- **#1 Fastest End-to-End:** `mora build --native` (**356.56 ms**) leads **Mojo 1.2** (`416.81 ms`), **NumPy OpenBLAS** (`785.05 ms`), **C99 `-O3 -march=native`** (`1,089.77 ms`), **Julia 1.13 cold JIT** (`3,218.25 ms`, **9.0x faster**), **PyTorch CPU** (`3,731.35 ms`, **10.5x faster**), and runs **32.5x faster than Mora Bytecode VM (`--vm`)**, all from **26 lines of shape-checked code** and a **49.2 KiB** standalone ELF binary.
- **Memory:** `mora_native` Peak RSS (**~8.4 MiB**) uses **2.2x less memory than Mojo (`~17.4 MiB`)**, **4.6x less than NumPy (`~39.0 MiB`)**, **29.4x less than PyTorch (`~248.5 MiB`)**, and **37.1x less than Julia (`~312.7 MiB`)**. Plain C99 stays smaller (`~4.0 MiB`) because Mora pre-allocates a fixed default arena slab for O(1) temporary resets.

## Reproducing

```bash
python3 examples/compare/compute/bench_compute.py --runs 5
```
