# Tensor, Shape, Primitif Transformer, Autograd & GGUF

> Bahasa: [English](tensors-and-autograd.md) | **Bahasa Indonesia**

Mora menjadikan bentuk (*shape*) tensor sebagai tipe statis kelas satu (`f32[d1, d2, ...]`), mewajibkan anotasi eksplisit pada batas input dinamis, menyediakan 7 primitif Transformer di seluruh backend eksekusi, autograd *reverse-mode*, serta loader/penulis file bobot terkuantisasi **GGUF v2/v3**.

---

## 1. Sistem Tipe Shape Statis

### Dimensi Literal, Simbolik & Runtime `?N`

| Sintaks | Tempat Valid | Makna |
| --- | --- | --- |
| `f32[4, 512]` | Di mana saja (`fn`, `let`, `var`) | Dimensi pasti diketahui saat compile (`zeros(4, 512)`, `rand(512, 256)`) |
| `f32[Batch, D]` | Parameter/return `fn` & body yang merujuk simbol signature | Dimensi simbolik compile-time yang diunifikasi per pemanggilan fungsi |
| `f32[?N, 1536]` | `let`/`var` lokal & `json.parse` / `http.get_json` / `py.*` di dalam body | Dimensi dinamis yang diikat dan divalidasi saat runtime |

### 3 Aturan Shape Wajib

1. **Tensor batas runtime & non-literal wajib diberi anotasi tipe eksplisit (`E0304`):**
   `llm.embed(docs)`, `llm.embed_one(text)`, `gguf.load(path, name)`, serta `zeros(n, 128)` / `ones(...)` / `rand(...)` non-literal harus ditampung ke `let` atau `var` beranotasi:
   ```text
   let vecs: f32[?N, 1536] = llm.embed(docs)
   let q: f32[1536] = llm.embed_one("kebijakan retur")
   let w: f32[32, 16] = gguf.load("model.gguf", "layer0.weight")
   ```
2. **Jangan pernah menaruh `?N` di signature `fn`:** Parameter dan tipe return fungsi selalu memakai simbol polos atau literal:
   ```text
   fn linear_relu(x: f32[Batch, 512], w: f32[512, 256], b: f32[256]) -> f32[Batch, 256] {
       return relu(x @ w + b)
   }
   ```
   Di dalam body fungsi tersebut, `Batch` boleh dipakai langsung karena berasal dari signature. Sebaliknya, dimensi yang baru diketahui saat runtime di dalam body harus diawali `?`:
   - Kemunculan **pertama** `?N` mengikat `N` ke ukuran tensor saat runtime.
   - Kemunculan `?N` **berikutnya** di fungsi yang sama memvalidasi bahwa dimensinya identik (`E0402` / `e.kind == "shape"` bila berbeda).
3. **Simbol berbeda tidak otomatis dianggap sama (`E0303`):** Dalam satu fungsi, `f32[A, C] @ f32[B, D]` ditolak saat compile kecuali kedua dimensi dalam pakai simbol yang sama (atau literal `1` pada broadcasting yang valid).

---

## 2. Perkalian Matriks (`@`) & Broadcasting (`+ - * /`)

### Aturan `@` (Dicek Compile-Time -> `E0301` / `E0303`)

| Shape Kiri | Shape Kanan | Tipe / Shape Hasil | Syarat |
| --- | --- | --- | --- |
| `[M, K]` | `[K, N]` | `f32[M, N]` | Dimensi dalam `K` cocok |
| `[M, K]` | `[K]` | `f32[M]` | Dimensi dalam `K` cocok |
| `[K]` | `[K, N]` | `f32[N]` | Dimensi dalam `K` cocok |
| `[K]` | `[K]` | `f32` (skalar dot product) | Panjang `K` cocok |

Contoh yang langsung ditolak `mora check` sebelum program dijalankan:
```text
// error[E0301]: matmul dimension mismatch: [4, 512] @ [256, 128]
let bad = zeros(4, 512) @ rand(256, 128)
```

### Operasi Elementwise `+ - * /` & Broadcasting (`E0302`)

Operasi elementwise disejajarkan dari **kanan** seperti NumPy:
- `[Batch, 256] + [256] -> [Batch, 256]`
- `[M, 1] * [1, N] -> [M, N]`
- Tensor dengan skalar `f32`: `x * 0.5 + 1.0`

---

## 3. Helper Tensor Inti, Aktivasi & Loss

| Kategori | Builtin | Catatan |
| --- | --- | --- |
| **Konstruktor** | `zeros(d1, ...)`, `ones(d1, ...)`, `rand(d1, ...)` | Argumen literal menghasilkan shape statis; argumen non-literal wajib dianotasi (`E0304`) |
| **Metadata & Indexing** | `t.shape -> list[i64]`, `v1d[idx] -> f32` | Membaca dimensi runtime atau mengakses elemen skalar tensor 1D |
| **Transformasi** | `transpose(t2d)` | Menukar axis 2D `[R, C] -> [C, R]` |
| **Aktivasi** | `relu(t)`, `exp(t)`, `log(t)`, `sigmoid(t)`, `silu(t)`, `tanh(t)`, `softmax(t)` | Elementwise (`softmax` mendukung 1D dan 2D per baris) |
| **Retrieval Vektor (Interpreter)** | `l2_norm(t) -> f32 \| f32[N]`, `cosine_sim(a, b) -> f32 \| f32[N] \| f32[M, N]`, `topk(scores, k) -> list[i64]` | `cosine_sim` mendukung 1D/1D, `[N, D]`/`[D]`, `[M, D]`/`[N, D]` (aman zero-norm `0.0`); `topk` mengembalikan `min(k, N)` indeks terurut menurun |
| **Reduksi** | `argmax(t) -> i64`, `sum(t) -> f32`, `mean(t) -> f32` | `argmax`/`mean` melempar error runtime pada tensor kosong |
| **Loss** | `mse_loss(pred, target) -> f32`, `cross_entropy(logits, targets) -> f32` | `mse_loss` mewajibkan shape identik; `cross_entropy` mewajibkan shape 2D `[B, C]` identik |

---

## 4. 7 Primitif Transformer

Ketujuh primitif ini berjalan konsisten di **Interpreter**, **Mora Bytecode VM (`--vm`)**, dan **Native C99 Auto-SIMD (`--native`)**:

| Builtin | Pola Signature | Perilaku & Batasan |
| --- | --- | --- |
| `silu(x)` | `f32[...] -> f32[...]` | Aktivasi Swish / SiLU (`x * sigmoid(x)`), juga didukung tape autograd |
| `rmsnorm(x, w, eps)` | `(f32[D] atau f32[S, D], f32[D], f32) -> shape sama dengan x` | Root Mean Square normalization berbobot `w` |
| `embed(table, token_id)` | `(f32[V, D], i64) -> f32[D]` | Mengambil baris `token_id` dari tabel embedding `table` |
| `rope(x, pos, theta_base)` | `(f32[D] atau f32[N, D], i64, f32) -> shape sama dengan x` | Rotary Position Embedding *split-half*; `D` **wajib genap dan `> 0`** |
| `cache_write(cache, pos, row)` | `(f32[MaxSeq, D], i64, f32[D]) -> f32[MaxSeq, D]` | Mengembalikan cache baru dengan baris `pos` diisi `row` (**wajib tangkap nilai return!**) |
| `kv_attention(q, kc, vc, kv_len)` | `(f32[D] atau f32[M, D], f32[MaxS, D], f32[MaxS, D], i64) -> shape sama dengan q` | Scaled dot-product attention pada prefiks `0..kv_len` (`1 <= kv_len <= MaxS`) |
| `causal_attention(q, k, v)` | `(f32[S, D], f32[S, D], f32[S, D]) -> f32[S, D]` | Masked self-attention segitiga bawah untuk prefill |

Contoh blok SwiGLU FFN & decode step (dari [`examples/tiny_llm/layers.mr`](../examples/tiny_llm/layers.mr) dan [`examples/tiny_llm/main.mr`](../examples/tiny_llm/main.mr)):

```text
fn swiglu_ffn(x: f32[D], w_gate: f32[D, H], w_up: f32[D, H], w_down: f32[H, D]) -> f32[D] {
    let gate = silu(x @ w_gate)
    let up = x @ w_up
    return (gate * up) @ w_down
}

// Selalu tampung nilai kembali dari cache_write:
k_cache = cache_write(k_cache, pos, k)
v_cache = cache_write(v_cache, pos, v)
let attn = kv_attention(q, k_cache, v_cache, pos + 1)
```

---

## 5. Autograd Reverse-Mode (`autograd.*`)

Diferensiasi otomatis *reverse-mode* tersedia di **Interpreter** (`mora run` / `mora build`), **Mora Bytecode VM (`--vm`)**, dan **Native C99 AOT (`--native`)** (termasuk inisialisasi literal konstanta `json.parse("<lit>", f32[...])`). Cakupan operator berbeda antar-runtime:

- `autograd.reset()`: bersihkan tape sebelum setiap forward pass
- `autograd.track(w) -> w`: daftarkan parameter tensor ke tape gradien
- `autograd.detach(w) -> w`: lepaskan tensor dari tape saat update bobot
- `autograd.backward(loss: f32)`: propagasi balik gradien dari skalar loss
- `autograd.grad(w) -> dw`: ambil gradien terakumulasi sesuai shape `w`

Operasi terdiferensialkan yang didukung: `relu`, `exp`, `log`, `sigmoid`, `silu`, `tanh`, `softmax`, `transpose`, `@`, `+`, `-`, `*`, `/`, `sum`, `mean`, `mse_loss`, dan `cross_entropy`.

Interpreter, VM, dan runtime native juga mencatat gradien untuk `rmsnorm`, `embed`, `causal_attention`, `reshape`, `concat`, `l2_norm`, dan `math.sqrt`. RMSNorm mencatat gradien untuk input dan weight, tetapi tidak untuk `eps`. `rope`, `cache_write`, dan `kv_attention` saat ini tidak mencatat gradien.

Pola loop training (terverifikasi pada [`examples/train_xor.mr`](../examples/train_xor.mr) di Interpreter, `--vm`, dan `--native`):

```text
for step in 0..400 {
    autograd.reset()
    w1 = autograd.track(w1)
    let loss = mse_loss(sigmoid(tanh(x @ w1 + b1) @ w2 + b2), y)
    autograd.backward(loss)
    w1 = autograd.detach(w1) - 1.0 * autograd.grad(w1)
}
```

---

## 6. Bobot Terkuantisasi GGUF v2/v3 Offline & Checkpointing

Mora membaca dan menulis file GGUF v2/v3 lokal secara offline tanpa dependensi eksternal untuk tipe `F32`, `F16`, `BF16`, `Q8_0`, `Q4_0`, `Q4_K` (`Q4_K_M`/`Q4_K_S`), dan `Q6_K`:

| Fungsi | Signature / Aturan | Backend Didukung |
| --- | --- | --- |
| `gguf.meta(path, key)` | `(str, str) -> str` | Interpreter, `--vm`, `--native` |
| `gguf.load(path, name)` | `(str, str) -> f32[...]`; **wajib beranotasi** (`E0304`), verifikasi runtime lewat `AssertTensorShape` (`E0402`), dimensi GGML otomatis dibalik ke row-major `[rows, cols]` | Interpreter, `--vm`, `--native` |
| `gguf.tensors(path)` | `(str) -> list[str]` | Interpreter |
| `gguf.set_meta(path, key, val_str)` | `(str, str, str) -> void` (upsert metadata sambil mempertahankan isi file yang ada) | Interpreter |
| `gguf.save(path, name, tensor, [quant])` | `quant` opsional: `"f32"`, `"f16"`, `"bf16"`, `"q8_0"`, `"q4_0"`, `"q4_k"` (`"q4_k_m"` / `"q4_k_s"`), `"q6_k"` (default `"f32"`); `q8_0`/`q4_0` butuh jumlah elemen kelipatan `32`, `q4_k`/`q6_k` kelipatan `256` | Interpreter |

Lihat contoh kerja lengkap di [`examples/local_gguf_inference.mr`](../examples/local_gguf_inference.mr) dan [`examples/checkpoint_gguf.mr`](../examples/checkpoint_gguf.mr).
