# Tensors, Shapes, Transformer Primitives, Autograd & GGUF

> Language: **English** | [Bahasa Indonesia](tensors-and-autograd_ID.md)

Mora treats tensor shapes as first-class static types (`f32[d1, d2, ...]`), enforces strict boundary annotations at dynamic inputs, includes 7 Transformer primitives across all execution backends, supports reverse-mode autograd, and reads/writes quantized GGUF v2/v3 model files natively.

---

## 1. Static Shape Type System

### Literal, Symbolic & Runtime `?N` Dimensions

| Syntax | Where Allowed | Meaning |
| --- | --- | --- |
| `f32[4, 512]` | Everywhere (`fn`, `let`, `var`) | Exact compile-time known dimensions (`zeros(4, 512)`, `rand(512, 256)`) |
| `f32[Batch, D]` | `fn` params/return & body referencing signature symbols | Compile-time symbolic dimensions unified per call site |
| `f32[?N, 1536]` | Local `let`/`var` & `json.parse` / `http.get_json` / `py.*` inside a function body | Dynamic dimension checked at runtime |

### The 3 Shape Rules You Must Follow

1. **Boundary & non-literal tensors require an explicit type annotation (`E0304`):**
   `llm.embed(docs)`, `llm.embed_one(text)`, `gguf.load(path, name)`, and non-literal `zeros(n, 128)` / `ones(...)` / `rand(...)` must be bound to an annotated `let` or `var`:
   ```text
   let vecs: f32[?N, 1536] = llm.embed(docs)
   let q: f32[1536] = llm.embed_one("returns policy")
   let w: f32[32, 16] = gguf.load("model.gguf", "layer0.weight")
   ```
2. **Never put `?N` in `fn` signatures:** Function parameters and return types always use plain symbolic or literal dimensions:
   ```text
   fn linear_relu(x: f32[Batch, 512], w: f32[512, 256], b: f32[256]) -> f32[Batch, 256] {
       return relu(x @ w + b)
   }
   ```
   Inside the body of that function, `Batch` may be used bare because it comes from the signature. Any dimension originating from a runtime boundary inside a body uses `?`:
   - The **first** occurrence of `?N` binds `N` to the runtime tensor size.
   - Any **subsequent** occurrence of `?N` in the same function asserts that its runtime dimension matches the bound value (raising `E0402` / `e.kind == "shape"` if not).
3. **Distinct symbols never unify silently (`E0303`):** Within one function body, `f32[A, C] @ f32[B, D]` is rejected statically unless one inner dim is an identical symbol or broadcasting literal `1` where valid.

---

## 2. Matrix Multiplication (`@`) & Broadcasting (`+ - * /`)

### `@` Rules (Checked Compile-Time -> `E0301` / `E0303`)

| Left Shape | Right Shape | Output Type / Shape | Constraint |
| --- | --- | --- | --- |
| `[M, K]` | `[K, N]` | `f32[M, N]` | Inner `K` matches |
| `[M, K]` | `[K]` | `f32[M]` | Inner `K` matches |
| `[K]` | `[K, N]` | `f32[N]` | Inner `K` matches |
| `[K]` | `[K]` | `f32` (scalar dot product) | Length `K` matches |

Example rejected by `mora check` before execution:
```text
// error[E0301]: matmul dimension mismatch: [4, 512] @ [256, 128]
let bad = zeros(4, 512) @ rand(256, 128)
```

### Elementwise `+ - * /` & Broadcasting (`E0302`)

Elementwise arithmetic aligns dimensions from the **right** (NumPy-style):
- `[Batch, 256] + [256] -> [Batch, 256]`
- `[M, 1] * [1, N] -> [M, N]`
- Any tensor with scalar `f32`: `x * 0.5 + 1.0`

---

## 3. Core Tensor Helpers, Activations & Losses

| Category | Builtins | Notes |
| --- | --- | --- |
| **Constructors** | `zeros(d1, ...)`, `ones(d1, ...)`, `rand(d1, ...)` | Literal args produce known static shapes; non-literal args require annotation (`E0304`) |
| **Metadata & Indexing** | `t.shape -> list[i64]`, `v1d[idx] -> f32` | Inspect runtime dimensions or read scalar element from 1D tensors |
| **Transform** | `transpose(t2d)` | Swaps 2D `[R, C] -> [C, R]` |
| **Activations** | `relu(t)`, `exp(t)`, `log(t)`, `sigmoid(t)`, `silu(t)`, `tanh(t)`, `softmax(t)` | Elementwise (`softmax` supports 1D and row-wise 2D) |
| **Vector Retrieval (Interpreter)** | `l2_norm(t) -> f32 \| f32[N]`, `cosine_sim(a, b) -> f32 \| f32[N] \| f32[M, N]`, `topk(scores, k) -> list[i64]` | `cosine_sim` supports 1D/1D, `[N, D]`/`[D]`, `[M, D]`/`[N, D]` (0.0 for zero vectors); `topk` returns top `min(k, N)` indices sorted descending |
| **Reductions** | `argmax(t) -> i64`, `sum(t) -> f32`, `mean(t) -> f32` | `argmax`/`mean` raise runtime error on empty tensors |
| **Losses** | `mse_loss(pred, target) -> f32`, `cross_entropy(logits, targets) -> f32` | `mse_loss` requires identical shapes; `cross_entropy` requires matching 2D `[B, C]` shapes |

---

## 4. The 7 Transformer Primitives

All 7 primitives run identically across **Interpreter**, **Mora Bytecode VM (`--vm`)**, and **Native C99 Auto-SIMD (`--native`)**:

| Builtin | Signature Pattern | Behavior & Constraints |
| --- | --- | --- |
| `silu(x)` | `f32[...] -> f32[...]` | Swish / SiLU activation (`x * sigmoid(x)`), also differentiable under autograd |
| `rmsnorm(x, w, eps)` | `(f32[D] or f32[S, D], f32[D], f32) -> same shape as x` | Root Mean Square normalization weighted by `w` |
| `embed(table, token_id)` | `(f32[V, D], i64) -> f32[D]` | Row lookup by `token_id` from embedding table `table` |
| `rope(x, pos, theta_base)` | `(f32[D] or f32[N, D], i64, f32) -> same shape as x` | Split-half Rotary Position Embedding; `D` **must be even and `> 0`** |
| `cache_write(cache, pos, row)` | `(f32[MaxSeq, D], i64, f32[D]) -> f32[MaxSeq, D]` | Returns updated cache with row `pos` set to `row` (**always capture return value!**) |
| `kv_attention(q, kc, vc, kv_len)` | `(f32[D] or f32[M, D], f32[MaxS, D], f32[MaxS, D], i64) -> same shape as q` | Scaled dot-product attention over prefix `0..kv_len` (`1 <= kv_len <= MaxS`) |
| `causal_attention(q, k, v)` | `(f32[S, D], f32[S, D], f32[S, D]) -> f32[S, D]` | Prefill lower-triangular causal self-attention |

Example SwiGLU FFN and decode step (from [`examples/tiny_llm/layers.mr`](../examples/tiny_llm/layers.mr) and [`examples/tiny_llm/main.mr`](../examples/tiny_llm/main.mr)):

```text
fn swiglu_ffn(x: f32[D], w_gate: f32[D, H], w_up: f32[D, H], w_down: f32[H, D]) -> f32[D] {
    let gate = silu(x @ w_gate)
    let up = x @ w_up
    return (gate * up) @ w_down
}

// Always assign the return value of cache_write:
k_cache = cache_write(k_cache, pos, k)
v_cache = cache_write(v_cache, pos, v)
let attn = kv_attention(q, k_cache, v_cache, pos + 1)
```

---

## 5. Reverse-Mode Autograd (`autograd.*`)

Reverse-mode automatic differentiation is available in the **Interpreter** (`mora run` / `mora build`), **Mora Bytecode VM (`--vm`)**, and **Native C99 AOT (`--native`)** (including compile-time constant `json.parse("<lit>", f32[...])` tensor initializers). Operator coverage varies between runtimes:

- `autograd.reset()`: clear tape before each forward pass
- `autograd.track(w) -> w`: register a parameter tensor on the tape
- `autograd.detach(w) -> w`: stop gradient flow for parameter updates
- `autograd.backward(loss: f32)`: backpropagate scalar loss through the tape
- `autograd.grad(w) -> dw`: read accumulated gradient matching `w`'s shape

Differentiable ops supported on the tape: `relu`, `exp`, `log`, `sigmoid`, `silu`, `tanh`, `softmax`, `transpose`, `@`, `+`, `-`, `*`, `/`, `sum`, `mean`, `mse_loss`, and `cross_entropy`.

The interpreter, VM, and native runtime also record gradients for `rmsnorm`, `embed`, `causal_attention`, `reshape`, `concat`, `l2_norm`, and `math.sqrt`. RMSNorm records gradients for its input and weight, not `eps`. `rope`, `cache_write`, and `kv_attention` do not currently record gradients.

Training loop pattern (verified in [`examples/train_xor.mr`](../examples/train_xor.mr) across Interpreter, `--vm`, and `--native`):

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

## 6. Offline GGUF v2/v3 Quantized Weights & Checkpointing

Mora reads and writes standard GGUF v2/v3 files offline with zero external dependencies across `F32`, `F16`, `BF16`, `Q8_0`, `Q4_0`, `Q4_K` (`Q4_K_M`/`Q4_K_S`), and `Q6_K`:

| Function | Signature / Rule | Supported Backends |
| --- | --- | --- |
| `gguf.meta(path, key)` | `(str, str) -> str` | Interpreter, `--vm`, `--native` |
| `gguf.load(path, name)` | `(str, str) -> f32[...]`; **must annotate** (`E0304`), runtime check via `AssertTensorShape` (`E0402`), GGML dimensions automatically reversed to row-major `[rows, cols]` | Interpreter, `--vm`, `--native` |
| `gguf.tensors(path)` | `(str) -> list[str]` | Interpreter |
| `gguf.set_meta(path, key, val_str)` | `(str, str, str) -> void` (upserts metadata while preserving file contents) | Interpreter |
| `gguf.save(path, name, tensor, [quant])` | Optional `quant`: `"f32"`, `"f16"`, `"bf16"`, `"q8_0"`, `"q4_0"`, `"q4_k"` (`"q4_k_m"` / `"q4_k_s"`), `"q6_k"` (default `"f32"`); `q8_0`/`q4_0` require element count divisible by `32`, `q4_k`/`q6_k` divisible by `256` | Interpreter |

See [`examples/local_gguf_inference.mr`](../examples/local_gguf_inference.mr) and [`examples/checkpoint_gguf.mr`](../examples/checkpoint_gguf.mr) for complete working examples.
