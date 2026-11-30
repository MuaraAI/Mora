# Native C99 AOT, Bytecode VM, Arena IR & C FFI

> Bahasa: [English](native-aot-and-vm.md) | **Bahasa Indonesia**

Mora mengkompilasi workload komputasi, Transformer, dan inferensi GGUF lokal melalui **Mora IR** serta **Automatic Arena Memory Planner** menjadi **register Bytecode VM (`--vm`)** bebas dependensi atau kode mesin **Native C99 Multi-Core Auto-SIMD (`--native` / `--shared` / `--emit-c`)**.

---

## 1. Matriks Dukungan Backend Eksekusi (`E0501`)

Ketiga mode eksekusi memakai parser, resolver `import`, dan static shape checker yang sama persis. Fitur yang khusus untuk runtime Interpreter ditolak secara eksplisit saat lowering IR dengan kode **`E0501`**:

| Fitur Bahasa | Interpreter (`mora run` / bundle) | Bytecode VM (`--vm`) | Native C99 AOT (`--native` / `--shared`) |
| --- | --- | --- | --- |
| Fungsi, `schema`, kontrol alur (`if`, `while`, `for 0..n`), `import` | Ya | Ya | Ya |
| Tensor `f32[...]`, `@`, broadcasting `+ - * /`, aktivasi, loss | Ya | Ya | Ya (Auto-SIMD AVX2/NEON + `pthread`) |
| 7 op Transformer (`silu`, `rmsnorm`, `embed`, `rope`, `cache_write`, `kv_attention`, `causal_attention`) | Ya | Ya | Ya |
| `env.get`, `env.get_or`, `env(key)` | Ya | Ya | Ya |
| `gguf.meta`, `gguf.load` (`F32`/`F16`/`BF16`/`Q8_0`/`Q4_0`/`Q4_K`/`Q6_K`) + `AssertTensorShape` (`E0402`) | Ya | Ya | Ya (runtime pure-C99 kondisional) |
| `autograd.*` + literal konstanta `json.parse("<lit>", f32[...])` | Ya | Ya | Ya (tape autograd C99 kondisional, nol overhead jika tak dipakai) |
| `extern fn` + `--link` & ekspor C ABI (`--shared --emit-header`) | Tidak | Tidak | Ya |
| `gguf.save`, `gguf.set_meta`, `gguf.tensors`, `fs.*` | Ya | `E0501` | `E0501` |
| `llm.*`, `http.*`, `json.*` non-literal, `py.*`, `spawn`/`join`, `try`/`catch`, `list[T]` | Ya | `E0501` | `E0501` |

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

Pada source C99 yang dihasilkan (`src/codegen_native.rs`):
- Perkalian matriks 2D memakai kernel *cache-blocked* yang ramah auto-vectorization kompiler (**AVX2/FMA** di x86_64, **ARM NEON** di AArch64 dengan `--native`, atau vektorisasi portabel dengan `--portable`).
- Worker thread otomatis memparalelkan baris lewat POSIX threads (`pthread_create`) saat `threads > 1 && m >= 16 && (m * k * n) >= 262144`.
- Atur batas thread saat runtime dengan **`MORA_NUM_THREADS`** (`1..=32`; default membaca `_SC_NPROCESSORS_ONLN`, fallback `1`):

```bash
MORA_NUM_THREADS=1 ./mlp_native
MORA_NUM_THREADS=4 ./mlp_native
```

Pada `examples/compare/compute/mora/mlp_compute.mr`, mode `--native` menghasilkan ELF Linux mandiri berukuran **`50,408 B` (~49.2 KiB)** yang hanya menautkan `libc`/`libm`/`libpthread`.

---

## 4. Runtime GGUF Offline & Autograd Kondisional di Native & VM

Baik `--vm` maupun `--native` mendukung `gguf.meta(path, key)` dan `gguf.load(path, tensor_name)` untuk format `F32`, `F16`, `BF16`, `Q8_0`, `Q4_0`, `Q4_K` (`Q4_K_M`/`Q4_K_S`), serta `Q6_K`, dan loop training `autograd.*`:
- Generator kode C99 hanya menyertakan parser `C99_GGUF_RUNTIME` ketika IR memakai `GgufMeta`/`GgufLoad`, dan `C99_AUTOGRAD_RUNTIME` ketika IR memakai `autograd.*` (nol tambahan ukuran binary atau perubahan C ABI pada kernel inferensi/komputasi murni).
- Urutan dimensi GGML otomatis dibalik ke format row-major Mora `[rows, cols]`.
- `AssertTensorShape` memvalidasi rank serta dimensi aktual saat runtime (`E0402` bila tidak cocok).

```bash
MORA_TINY_LLM_GGUF=./weights.gguf ./tiny_llm_native
```

---

## 5. C ABI FFI Dua Arah (`extern fn`, `--link`, `--shared`, `--emit-header`)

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
