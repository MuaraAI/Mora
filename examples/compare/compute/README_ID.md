# Mora Native Auto-SIMD vs Mojo, Julia, C99, NumPy & PyTorch CPU

> Bahasa: [English](README.md) | **Bahasa Indonesia**

Perbandingan head-to-head komputasi tensor lokal (**tanpa HTTP/LLM**) untuk memverifikasi performa backend **Mora IR + Automatic Arena Memory Planner + C99 Auto-SIMD AOT (`mora build --native`)** serta **Mora Bytecode VM (`mora run --vm`)**.

Beban kerja identik (`~4.03 GFLOPs` total, tipe `f32`, input & hasil deterministik):
- `x: [64, 512]`, `w1: [512, 512]`, `b1: [512]`, `w2: [512, 256]`, `b2: [256]`
- Loop `80` langkah: `h = silu(x @ w1 + b1)`, `out = relu(h @ w2 + b2)`, `acc += mean(out)`
- Validasi parity numerik otomatis: setiap target harus mencetak `steps=80` dan `checksum` yang konsisten dalam toleransi `< 1e-2` (~`22.657`).

<p align="center">
  <img src="compute_benchmark.svg" alt="Benchmark Compute Mora Native vs Mojo, Julia, C99, NumPy dan PyTorch" width="100%" />
</p>

> Kembali ke benchmark AI Agent 5 bahasa: [../README_ID.md](../README_ID.md) | Metodologi lengkap: [../../../docs/benchmarks_ID.md](../../../docs/benchmarks_ID.md)

## Struktur Paket

- **Mora (`.mr`):** [mora/mlp_compute.mr](mora/mlp_compute.mr) & demo bug dimensi [mora/shape_bug.mr](mora/shape_bug.mr)
- **Mojo (`1.2.0` explicit 8-wide SIMD):** [mojo/mlp_compute.mojo](mojo/mlp_compute.mojo)
- **Julia (`1.13.4` JIT + OpenBLAS):** [julia/mlp_compute.jl](julia/mlp_compute.jl)
- **C99 (`gcc 16.2.1 -O3 -march=native`):** [c/mlp_compute.c](c/mlp_compute.c)
- **Python NumPy (`2.5.4` OpenBLAS):** [python/mlp_numpy.py](python/mlp_numpy.py)
- **Python PyTorch (`2.15.0+cpu`):** [python/mlp_torch.py](python/mlp_torch.py)
- **Harness Pengukuran (`posix_spawnp` + `wait4`):** [bench_compute.py](bench_compute.py)

## Hasil Terukur (Intel i5-6300U AVX2/FMA, Linux `x86_64`)

### 1. Kode, Ukuran Binary, Dependensi & Keamanan Shape

| Metrik | Mora `--native` | Mojo (`1.2.0`) | C99 (`-O3 -march=native`) | Julia (`1.13.4`) | NumPy (`2.5.4`) | PyTorch (`2.15.0+cpu`) |
| --- | --- | --- | --- | --- | --- | --- |
| **Baris kode (non-komentar / total)** | **26 / 28** | 99 / 119 | 99 / 112 | 31 / 39 | 26 / 37 | 27 / 38 |
| **Ukuran binary mandiri** | **50,408 B (~49.2 KiB ELF)** | 63,152 B + **3 Modular `.so`** | **16,288 B (~15.9 KiB ELF)** | Runtime JIT + depot | Python + OpenBLAS | Python + Torch CPU |
| **Check / Build time** | `mora check` **2.56 ms** / `--native` **2.76s** | `mojo build` **9.72s** | `gcc` **210.76 ms** | Cold JIT per proses | N/A | N/A |
| **Bug `[64, 512] @ [256, 256]` tertangkap sebelum run?** | **Ya (`mora check` -> `E0301`)** | Manual di pointer | Manual di C | Error runtime | Error runtime | Error runtime |

> **Catatan teknis Mojo 1.2:** Pada paket standalone `mojo==1.2.0`, fungsi paralel multi-core (`parallelize`) telah dipindah ke paket `max` (`max.algorithm`), sehingga [`mlp_compute.mojo`](mojo/mlp_compute.mojo) menjalankan loop SIMD 8-lebar AVX2 pada 1 thread (setara langsung dengan `mora_native_1t`), dan binary hasil `mojo build` masih menautkan 3 shared library Modular secara dinamis (`libKGENCompilerRTShared.so`, `libMSupportGlobals.so`, `libAsyncRTRuntimeGlobals.so`). Sementara binary `mora build --native` murni mandiri hanya bergantung pada `libc`/`libm`/`libpthread` sistem dan menyertakan multi-core `pthread` cache-blocked matmul secara bawaan.

### 2. Kecepatan Eksekusi End-to-End, Memori & Parity Numerik (`5` run)

| Target | Avg / Min / Max | Peak RSS Max / Avg | Checksum (`parity < 1e-3`) |
| --- | --- | --- | --- |
| **`mora_native`** (`pthread` + AVX2/FMA + arena) | **356.56 ms** (306.98 / 408.57) | 8,668 / 8,566 KiB (~8.4 MiB) | `22.656700` |
| **`mojo_native`** (`mojo 1.2.0` SIMD 1T) | 416.81 ms (271.83 / 707.32) | 18,772 / 17,850 KiB (~17.4 MiB) | `22.656755` |
| **`mora_native_1t`** (`MORA_NUM_THREADS=1`) | 422.65 ms (347.30 / 481.04) | 8,564 / 8,526 KiB (~8.3 MiB) | `22.656700` |
| **`numpy`** (`OpenBLAS float32`) | 785.05 ms (521.65 / 1,303.77) | 40,084 / 39,946 KiB (~39.0 MiB) | `22.657161` |
| **`c99_o3`** (`gcc -O3 -march=native`) | 1,089.77 ms (838.94 / 1,541.53) | **4,160 / 4,136 KiB (~4.0 MiB)** | `22.657182` |
| **`julia`** (`1.13.4` cold startup + JIT, 3 run) | 3,218.25 ms (3,110.03 / 3,358.78) | 321,308 / 320,229 KiB (~312.7 MiB) | `22.657144` |
| **`pytorch_cpu`** (`torch 2.15.0+cpu`) | 3,731.35 ms (3,457.35 / 4,132.20) | 254,612 / 254,493 KiB (~248.5 MiB) | `22.657185` |
| **`mora_vm`** (`mora run --vm`, 1 run) | 11,571.36 ms | 8,596 KiB (~8.4 MiB) | `22.656294` |

Ringkasan jujur:
- **#1 Tercepat secara End-to-End:** `mora build --native` (**356.56 ms**) unggul di atas **Mojo 1.2** (`416.81 ms`), **NumPy OpenBLAS** (`785.05 ms`), **C99 `-O3 -march=native`** (`1,089.77 ms`), **Julia 1.13 cold JIT** (`3,218.25 ms`, **9.0x lebih cepat**), **PyTorch CPU** (`3,731.35 ms`, **10.5x lebih cepat**), serta **32.5x lebih cepat dibanding Mora Bytecode VM (`--vm`)**, dalam **26 baris kode bertipe aman** dan binary mandiri **49.2 KiB** (tanpa `.so` eksternal).
- **Memori:** Peak RSS `mora_native` (**~8.4 MiB**) **2.2x lebih irit daripada binary Mojo (`~17.4 MiB`)**, **4.6x lebih irit daripada NumPy (`~39.0 MiB`)**, **29.4x lebih irit daripada PyTorch (`~248.5 MiB`)**, dan **37.1x lebih irit daripada Julia (`~312.7 MiB`)**. C99 murni tetap lebih kecil (`~4.0 MiB`) karena binary Mora mengalokasikan arena slab default berukuran tetap untuk reset temporer O(1).

## Menjalankan Ulang

```bash
python3 examples/compare/compute/bench_compute.py --runs 5
```
