# Native C99 AOT, Komputasi GPU, Bytecode VM & C FFI

> Bahasa: [English](native-aot-and-vm.md) | **Bahasa Indonesia**

Mora mengkompilasi workload komputasi, Transformer, autograd, dan inferensi GGUF lokal melalui **Mora IR**, **Pass Fusi Subgraf GPU opsional (`--gpu`)**, serta **Automatic Arena Memory Planner** menjadi **register Bytecode VM (`--vm`)** bebas dependensi atau kode mesin **Native C99 Multi-Core Auto-SIMD / GPU (`--native` / `--gpu` / `--shared` / `--emit-c`)**.

---

## 1. Matriks Dukungan Backend Eksekusi (`E0501`)

Ketiga mode eksekusi memakai parser, resolver `import`, dan static shape checker yang sama persis. Fitur yang khusus untuk runtime Interpreter ditolak secara eksplisit saat lowering IR dengan kode **`E0501`**:

| Fitur Bahasa | Interpreter (`mora run` / bundle) | Bytecode VM (`--vm`) | Native C99 AOT (`--native` / `--shared`) |
| --- | --- | --- | --- |
| Fungsi, `schema` (termasuk field `str`, `list[T]`, `map[K, V]`, `ProcResult`, `schema` bersarang), blok `impl` (`Type::fn`, `self`, `var self`), closure (`\|x\| ...`, `fn(...) -> ...`), skalar `f64`, kontrol alur (`if`, `while`, `for 0..n`), `import` | Ya | Numerik/Tensor/`schema`/`impl`/`f64` dasar (`list`/`map`/`ProcResult`/closure -> `E0501`) | Ya |
| `list[T]`, `map[K, V]`, `for .. in list[T]`, `.push`, `append`, `.get`/`.has`/`.remove`/`.keys`/`.values`, `enum` (termasuk `list[Self]`/`map[K, Self]`), `Option[T]`, `Result[T, E]`, `match` exhaustive, postfix `?`, `str.*` (`split`, `replace`, `slice`, `join`, `byte_at`, `from_byte`, ...), `fs.*`, `os.{args, exit, pid, chmod}`, `proc.run`, `io.{eprint, read_line}` | Ya | `E0501` | Ya (`C99_SYS_RUNTIME` / `C99_OS_RUNTIME` kondisional, nol overhead jika tak dipakai) |
| Tensor `f32[...]`, `@`, broadcasting `+ - * /`, aktivasi, loss | Ya | Ya | Ya (Auto-SIMD AVX2/NEON + `pthread`) |
| 7 op Transformer (`silu`, `rmsnorm`, `embed`, `rope`, `cache_write`, `kv_attention`, `causal_attention`) | Ya | Ya | Ya |
| `env.get`, `env.get_or`, `env(key)` | Ya | Ya | Ya |
| `gguf.meta`, `gguf.load` (`F32`/`F16`/`BF16`/`Q8_0`/`Q4_0`/`Q4_K`/`Q6_K`) + `AssertTensorShape` (`E0402`) | Ya | Ya | Ya (runtime pure-C99 kondisional) |
| `autograd.*` + literal konstanta `json.parse("<lit>", f32[...])` | Ya | Ya | Ya (tape autograd C99 kondisional, nol overhead jika tak dipakai) |
| Offloading komputasi GPU (`--gpu`, `--emit-gpu`, `GPU_MATMUL_FUSED`) | Tidak | Paritas CPU `GPU_MATMUL_FUSED` | Ya (Vulkan 1.0 live; kodegen CUDA `.cu` & Metal `.metal`/`.mm`) |
| `extern fn` + `--link` & ekspor C ABI (`--shared --emit-header`) | Tidak | Tidak | Ya |
| C99 bare-metal freestanding (`--freestanding` / `--emit-c --freestanding`) | Tidak | Tidak | Ya (`-ffreestanding -nostdlib`, arena statis 64 KiB, `mora_kernel_main`) |
| `gguf.save`, `gguf.set_meta` | Ya | `E0501` | Ya (backend Rust; dicakup `p78_`) |
| `gguf.tensors`, `time.*`, `db.*`, `mcp.*` | Ya | `E0501` | `E0501` |
| `proc.spawn`/`ChildProc`, `chan[T]`/`select`, `os.signal_chan`, `unix.*`, `llm.*` (termasuk `llm.decide`/`llm.decide_many`/`Calibrated[T]`), `calibrate.*`, `http.*`, `toml.parse`, `json.*` non-literal, `py.*`, `spawn`/`join`, `try`/`catch` | Ya | `E0501` | `E0501` |
| Hybrid offload (`mora run --hybrid` / `mora build --hybrid`) | Interpreter + worker C99 IPC tersemat (`MORA_HYBRID=0` opt-out) | Tidak | Ya (offload otomatis untuk fungsi tensor murni) |

Blok `defer` juga berjalan ketika program Interpreter atau `--vm` gagal saat runtime, dengan urutan LIFO dan error asli tetap dipertahankan. Build native C99 saat ini berhenti langsung dari helper runtime, sehingga jalur error-nya belum menjalankan cleanup `defer` yang tertunda.

---

## 2. Mora IR & Automatic Arena Memory Planner (`mora ir`)

Inspeksi hasil register IR dan analisis lifetime arena untuk program yang didukung:

```bash
mora ir examples/mlp_bench.mr
mora ir examples/mlp_bench.mr --json
```

`arena_planner.rs` menganalisis lifetime tensor dan string secara statis (`plan_arenas`) untuk melakukan **reklamasi memori temporer secara O(1)** tanpa jeda *garbage collection*:
- **Frame Arena (`ARENA_MARK` / `ARENA_RESET`):** Mengalokasikan nilai antara di dalam satu slab berurutan lalu me-rewind secara O(1) saat keluar frame.
- **Reset Per-Iterasi Loop (`loop_arena_resets`):** Menyisipkan `ARENA_MARK` / `ARENA_RESET` di setiap langkah perulangan bila tidak ada alokasi arena dalam loop yang lolos keluar atau memutasi parameter masuk (pola `k_cache = cache_write(k_cache, ...)` tetap aman).
- **Promosi Return (`PROMOTE_TO_CALLER`):** Nilai kembalian fungsi otomatis dialokasikan atau dipromosikan ke region pemanggil agar reset frame tidak menghapus tensor return yang masih aktif.

---

## 3. Native C99 Auto-SIMD AOT (`--native`, `--portable`, `--emit-c`)

```bash
# Binary native teroptimasi CPU lokal (-std=c99 -O3 -march=native -pthread -lm)
mora build examples/mlp_bench.mr -o ./mlp_native --native

# Binary portabel lintas CPU (tanpa -march=native)
mora build examples/mlp_bench.mr -o ./mlp_portable --native --portable

# Keluarkan source C99 mandiri saja
mora build examples/linear_relu.mr -o ./linear_relu.c --emit-c
```

### Multi-Core Cache-Blocked GEMM & SIMD

Pada source C99 yang dihasilkan (`src/codegen_native/`):

Catatan: Mora juga menyertakan kompiler *self-hosting* `morac` 13 modul berpenulisan murni Mora di [`compiler/`](../compiler/mora.toml) yang mengkompilasi executable native C99 (lengkap dengan pengecek shape simbolik `E0301`-`E0305`, op NN/Transformer, autograd, GGUF, `fmt`, `test`, `run`, serta `mora.toml`/`mora.lock`) dan mereplikasi dirinya identik (`stage2.c == stage3.c`).
- Perkalian matriks 2D memakai kernel *cache-blocked* yang ramah auto-vectorization kompiler (**AVX2/FMA** di x86_64, **ARM NEON** di AArch64 dengan `--native`, atau vektorisasi portabel dengan `--portable`).
- Worker thread otomatis memparalelkan baris lewat POSIX threads (`pthread_create`) atau thread Win32 native (`_beginthreadex` dan `InitOnceExecuteOnce` di Windows) saat `threads > 1 && m >= 16 && (m * k * n) >= 262144`. `driver.rs` mendeteksi otomatis `MORA_CC`, MSVC `cl`, `clang`, atau `gcc`/`cc`.
- Atur batas thread saat runtime dengan **`MORA_NUM_THREADS`** (`1..=32`; default membaca `_SC_NPROCESSORS_ONLN` di POSIX / jumlah CPU aktif di Windows, fallback `1`):

```bash
MORA_NUM_THREADS=1 ./mlp_native
MORA_NUM_THREADS=4 ./mlp_native
```

Pada `examples/compare/compute/mora/mlp_compute.mr`, mode `--native` menghasilkan ELF Linux mandiri berukuran **`50,600 B` (~49.4 KiB)** yang hanya menautkan `libc`/`libm`/`libpthread`.

---

## 4. Backend Komputasi GPU via Mora IR (`--gpu`, `--emit-gpu`)

Tambahkan `--gpu` (`auto`, `vulkan`, `cuda`, `metal`) pada `mora build` atau `mora ir` untuk menurunkan subgraf tensor yang memenuhi syarat ke kernel compute GPU sembari menjaga pengecekan shape statis (`E0301`-`E0304`) dan lifetime memori Arena (`src/gpu.rs`):

```bash
# Inspeksi subgraf GPU terfusi (`GPU_MATMUL_FUSED`) dan statistik offload
mora ir examples/compare/compute/mora/mlp_compute.mr --gpu=vulkan

# Kompilasi executable native dengan runtime Vulkan Compute SPIR-V 1.0 tersemat (tanpa header SDK Vulkan)
mora build examples/compare/compute/mora/mlp_compute.mr -o ./mlp_gpu --native --gpu=vulkan

# Hasilkan kernel CUDA C++ (.cu) atau Metal Shading Language (.metal) mandiri
mora build app.mr -o ./host_cuda.cu --emit-c --gpu=cuda --emit-gpu ./kernels.cu
mora build app.mr -o ./host_metal.mm --emit-c --gpu=metal --emit-gpu ./kernels.metal
```

Cara kerja GPU offloading di Mora IR:
- **Fusi Subgraf (`plan_gpu_offload`):** Saat autograd tidak aktif, rangkaian `MatMul` 2D@2D tunggal, penambahan bias 1D opsional (`[M, N] + [N]` atau `[1]`), dan aktivasi (`relu`, `silu`, `tanh`, `sigmoid`) dilebur menjadi satu instruksi `IrInstr::GpuMatmulFused`, memangkas alokasi Arena perantara dan transfer host/device. Matmul 2D@2D mandiri serta operasi elemen berbentuk sama (`+ - * /`) diarahkan melalui `mora_gpu_matmul_tensor` dan `mora_gpu_broadcast_op`.
- **Offload autograd:** Build GPU native dapat mengirim matmul 2D dan operasi elemen dengan shape sama dari runtime autograd ke GPU, tetapi graf training tidak menetap di GPU. Vulkan menyalin operand ke buffer GPU dan hasilnya kembali ke memori host pada setiap operasi yang dikirim. Backward RMSNorm, embedding, dan causal attention berjalan di CPU.
- **Runtime Vulkan 1.0 Live Tanpa Header:** Build `--native` biasa tetap bebas `-ldl` dan bebas kode GPU. Saat `--gpu=vulkan` atau `--gpu=auto` dipakai, `mora` menyematkan biner shader SPIR-V 1.0 tervalidasi (`matmul_fused` tile 16x16 shared-memory dan `elem_bin` 256-thread) lalu memuat `libvulkan.so.1` / `libvulkan.1.dylib` secara dinamis lewat `dlopen`, dengan buffer device *persistently mapped* yang dipakai ulang lintas iterasi loop dan dibersihkan oleh `mora_gpu_free()`.
- **Fallback CPU Otomatis & Kontrol Runtime:**
  - `MORA_GPU=0`: menonaktifkan inisialisasi GPU dan langsung memakai kernel CPU AVX2/NEON.
  - `MORA_GPU_TRACE=1`: mencetak nama perangkat GPU serta jumlah dispatch GPU dan fallback CPU saat keluar (`[mora-gpu] summary ...`).
  - `MORA_GPU_MIN_OPS=<N>`: mengatur ambang minimum FLOP/elemen sebelum dikirim ke GPU (default `131072` FLOP matmul, `65536` elemen; set `1` untuk memaksa tensor kecil dieksekusi di GPU).

---

## 5. Runtime GGUF Offline & Autograd Kondisional di Native & VM

Baik `--vm` maupun `--native` mendukung `gguf.meta(path, key)` dan `gguf.load(path, tensor_name)` untuk format `F32`, `F16`, `BF16`, `Q8_0`, `Q4_0`, `Q4_K` (`Q4_K_M`/`Q4_K_S`), serta `Q6_K`, dan loop training `autograd.*`:
- Generator kode C99 hanya menyertakan parser `C99_GGUF_RUNTIME` ketika IR memakai `GgufMeta`/`GgufLoad`, dan `C99_AUTOGRAD_RUNTIME` ketika IR memakai `autograd.*` (nol tambahan ukuran binary atau perubahan C ABI pada kernel inferensi/komputasi murni).
- Urutan dimensi GGML otomatis dibalik ke format row-major Mora `[rows, cols]`.
- `AssertTensorShape` memvalidasi rank serta dimensi aktual saat runtime (`E0402` bila tidak cocok).

```bash
MORA_TINY_LLM_GGUF=./weights.gguf ./tiny_llm_native
```

---

## 6. C ABI FFI Dua Arah (`extern fn`, `--link`, `--shared`, `--emit-header`)

### Memanggil Library C dari Mora (`extern fn` + `--link`)

Deklarasikan signature C ABI di `.mr` dan tautkan file `.c`, `.o`, `.a`, `.so`, atau `-l<nama>` eksternal:

```text
extern fn scale_add(a: f32, b: f32) -> f32
```

```bash
mora build app.mr -o app --native --link helper.c
```

Tipe C ABI yang valid pada parameter/return `extern fn` maupun fungsi ekspor `--shared` (divalidasi statis oleh `mora check` -> **`E0306`**):
- `i64` -> `int64_t`
- `f32` -> `float`
- `f64` -> `double`
- `bool` -> `bool` / `int`
- `str` -> `const char *`
- `void` -> `void`
- `f32[...]` -> `MoraTensor`

(`list[T]` dan `schema` pada boundary `extern fn` ditolak statis dengan `E0306`.)

### Mengekspor Shared Library dari Mora (`--shared --emit-header`)

Kompilasi [`examples/native_kernel.mr`](../examples/native_kernel.mr) menjadi shared library `.so` beserta header `.h`:

```bash
mora build examples/native_kernel.mr -o ./libkernel.so --shared --emit-header ./kernel.h
```

Shared library yang dihasilkan mengekspor:
- Fungsi non-`main` user dengan prefiks `mora_<nama_fn>(...)`
- Helper tensor C ABI: `mora_tensor_view(float *data, size_t rank, const int64_t *dims)` dan `mora_free_tensor(MoraTensor t)`

Simbol ini siap ditautkan dari C/C++/Rust atau dipanggil langsung dari Python memakai `ctypes`.
