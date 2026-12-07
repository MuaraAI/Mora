---
name: mora-lang
description: Use when writing, formatting, type-checking, or debugging Mora (.mr) programs, multi-file imports, tensor shape errors (E0301-E0305), Transformer primitives, or reverse-mode autograd.
license: Apache-2.0
---

# Mora Core Language (`.mr`)

Guide for writing valid **Mora** code that passes `mora check` on the first run without syntax or tensor shape errors.

- For LLM agents, HTTP servers, JSON, `fs.*`, or Python bridge: use `mora-agents`.
- For Bytecode VM (`--vm`), `--native`/`--shared`, C FFI, and quantized GGUF: use `mora-native`.

## Repository & Machine-Readable Docs

- **Repo:** https://github.com/MuaraAI/Mora
- **JSON Index (`llms.json`):** https://raw.githubusercontent.com/MuaraAI/Mora/main/llms.json
- **Guides:** [Language Guide](https://raw.githubusercontent.com/MuaraAI/Mora/main/docs/language-guide.md), [Tensors & Autograd](https://raw.githubusercontent.com/MuaraAI/Mora/main/docs/tensors-and-autograd.md), [Language Stability](https://raw.githubusercontent.com/MuaraAI/Mora/main/docs/stability.md)

## Core CLI

```bash
mora check [file.mr] [--json]               # Parse, resolve imports + mora.toml, verify types + shapes
mora run [file.mr] [--trace] [--vm] [--hybrid] [-- <args...>] # Run via Interpreter, Bytecode VM, or Hybrid offload
mora build [file.mr] -o app [--slim] [--hybrid] [--native] [--staticlib] [--gui] [--x64] [--timings]
mora watch [file.mr] [--native]             # Non-polling OS file watcher (inotify on Linux)
mora doctor                                 # Toolchain & environment health check
mora size <bin>                             # ELF64 / PE / Mach-O 64 / Wasm section size breakdown
mora store <verify|gc>                      # Content-addressed ~/.mora/store integrity & GC
mora self-update [--dev|--nightly|--check]  # SHA-256 verified CLI update
mora init [dir] [--name pkg] [--template T] # Scaffold mora.toml + src/main.mr (default|agent|mcp|daemon|tensor)
mora pkg <list|check|add|lock|publish> ...  # Manage path/git/registry dependencies + SHA-256 mora.lock
mora publish [--registry url] [--dry-run]   # Publish mora-pkg-v1 package bundle to registry
mora fmt file.mr... [--check]               # Canonical formatting (preserves comments)
mora test [paths...] [--filter sub]         # Run isolated `test "..." { ... }` blocks (`--json` supported)
mora lsp                                    # LSP 3.17 server over stdio (used by `editors/`)
```

## Syntax, Modules & Value Semantics (Copy-on-Write)

- Use `{ }` **without semicolons (`;`)**. Top-level items may ONLY be: `import "..."`, `schema`, `enum`, `trait`, `impl`, `fn`, `extern fn`, or `test "name" { ... }` (`fn main()` is required for `run`/`build`, optional for `mora test`).
- **Test assertions:** `assert(cond[, msg])`, `assert_eq(left, right)` (matching type), and `assert_near(a: f32, b: f32, tol: f32)` (failures raise `E0408` / `e.kind == "assertion"`).
- **Multi-file & package `import`:** `import "./rel/path.mr"` resolves relative to the importing file; `import "pkg"` / `import "pkg/sub"` resolves `[dependencies]` (`path`, `git`, or registry `version`) from the nearest `mora.toml` (`[native]` links C libs/headers). Diamond imports are deduplicated automatically; missing paths, undeclared packages, or import cycles fail with `E0204`.
- **Functions:** MUST declare `-> ReturnType` when returning a value (omitting `->` means `void`).
- **Literals & primitive types:** `i64` (decimal, `0o` octal, `0x` hex; bitwise `& | ^ ~ << >>`), `f32` (`1e-5`), `bool`, `str`, `Bytes`, `Ptr`, `error` (`.kind`, `.message`), `Request`, `Response`, `ProcResult`, `ChildProc`, `UnixListener`, `UnixStream`, `TcpListener`, `TcpStream`, `UdpSocket`, `WsListener`, `WsConn`.
- **Compound, generic & algebraic sum types:** `list[T]`, `map[K, V]` (`K` in `str`, `i64`, `bool`), `Option[T]` (`Some`/`None`), `Result[T, E]` (`Ok`/`Err`), `Task[T]`, `chan[T]`, `Mutex[T]`, `schema`, `enum`, generic `Type[T]`, `f32[d1, d2, ...]`.
- **Generics & Traits (`trait`, `impl Trait for Type`, `[T: Trait]`):**
  - `trait Printable { fn render(self) -> str }` and `impl Printable for User { fn render(self) -> str { ... } }` (statically verifies all trait methods, `self`/`var self`, param types, and return types).
  - Generic `schema Box[T] { value: T }`, `impl[T] Box[T] { ... }`, conditional `impl[T: Printable] Printable for Box[T] { ... }`, and generic `fn id[T](x: T) -> T` / bounded `fn show[T: Printable](x: T) -> str` (monomorphized at compile time across Interpreter and `--native`).
- **Sum types, exhaustive `match` & postfix `?`:**
  - `enum Action { Reply(str), Empty }` (recursive AST enums supported via `list[Self]` / `map[K, Self]`; direct by-value cycles fail `E0306`/`E0501`).
  - `match val { Action::Reply(s) => s, Action::Empty => "none" }` verifies exhaustiveness statically (`E0310`).
  - `Option[T]` / `Result[T, E]` methods: `.is_some()`, `.is_none()`, `.is_ok()`, `.is_err()`, `.unwrap_or(default)`, `.ok()`, `.err()`.
  - Postfix `expr?` propagates `None`/`Err` from `Option[T]`/`Result[T, E]` functions (bypasses `try/catch`; return type checked via `E0306`).
- **Methods & `impl` blocks (`schema` & `enum`):**
  - `impl Layer { fn new(d: i64) -> Self { ... }, fn run(self, x: f32[B, 4]) -> f32[B, 2] { ... }, fn step(var self) { ... } }`.
  - Associated functions use `Type::fn(...)`; `Self` resolves to the target type; `var self` requires a mutable `var` receiver (`E0308` on `let`) and performs copy-in/copy-out write-back; user methods shadow built-ins cleanly.
- **Mutability & Copy-on-Write:**
  - `let x = 1` is immutable; `var x = 1` is mutable (`x = 2`, `xs.push(v)`, `xs[0] = v`, `m["k"] = 1`, `m.remove("k")`, `s.field = v`).
  - Empty lists and empty maps MUST declare an explicit type: `var items: list[str] = []`, `var counts: map[str, i64] = {}`.
  - Function parameters are always immutable; copy to `var tmp = param` if local mutation is needed.
- **Control flow & `defer`:** `if / else if / else`, `while cond { ... }`, `for x in xs { ... }`, `for i in 0..n { ... }`, `break`, `continue`, `return`, `defer expr` / `defer { ... }` (LIFO on scope exit/`return`/`break`/`continue`/`?`), `try { ... } catch e { ... }` (`e.kind` includes `"llm"`, `"http"`, `"json"`, `"toml"`, `"yaml"`, `"shape"`, `"python"`, `"autograd"`, `"assertion"`, `"db"`, `"mcp"`, `"proc"`, `"chan"`, `"os"`, `"unix"`, `"net"`, `"ws"`, `"term"`, `"pty"`, `"crypto"`, `"regex"`, `"zip"`, `"ffi"`, `"runtime"`).
- **Binary, Path, Regex, YAML & Archives:** `path.{join, dirname, basename, ext, normalize, is_abs}`, `bytes.{from_str, from_list, len, slice, concat, to_str, to_list, hex, from_hex, base64, from_base64, base64url, from_base64url, read_u16_be/le, read_u32_be/le, read_u64_be/le, write_u16_be/le, write_u32_be/le, write_u64_be/le}`, `regex.{is_match, match, find, find_all, replace, captures}`, `yaml.parse(raw, TargetType)`, `gzip.{compress, decompress}`, `zip.{create, list, extract}`.

## Tensor Shape & Dimension Rules (Mandatory)

1. **Literal dims** (`zeros(4, 32)`, `ones(2, 8)`, `rand(32, 16)`): known at compile time.
2. **Symbolic & runtime dimension arithmetic:** Expressions with `+`, `-`, `*`, `/` and parentheses are simplified canonically (`f32[D, D * 4]`, `f32[Batch, (H * Dh) / H]`, `f32[A + B, 2]`, `f32[?N * 2]`). Two-pass unification solves linear equations like `D * 2 = 8`; zero divisors or negative literal differences fail statically.
3. **Boundary / non-literal tensors MUST carry explicit declaration annotations (`E0304`):**
   - `llm.embed(...)`, `llm.embed_one(...)`, `gguf.load(...)`, `db.load_vecs(...)`, `db.get_vec(...)`, `json.parse(..., f32[...])`, and non-literal `zeros(n, 32)` MUST be assigned as `let w: f32[4, 32] = ...` or use `?N`.
4. **Signature symbols vs runtime `?N` dims:**
   - In function params/returns, use bare symbols: `fn block(x: f32[Batch, D], w: f32[D, H]) -> f32[Batch, H]`. **Never** put `?N` in an `fn` signature.
   - Distinct symbols in one function (`A` vs `B`) never unify automatically (`E0303`).
   - Inside a function body for runtime-sized dimensions, prefix with `?`: `let vecs: f32[?N, 1536] = llm.embed(docs)`. The first `?N` binds `N`; subsequent `?N` occurrences assert exact runtime equality (`kind == "shape"` if violated).
5. **Matmul `@`:** `[M, K] @ [K, N] -> [M, N]`, `[M, K] @ [K] -> [M]`, `[K] @ [K] -> f32`, `[K] @ [K, N] -> [N]` (`E0301`/`E0303`).
6. **Broadcasting `+ - * /`:** NumPy right-aligned broadcasting (`[Batch, 32] + [32] -> [Batch, 32]`) or scalar `f32` (`E0302`).

## Tensor, Transformer & Autograd Primitives

- **Core & Activations:** `zeros(...)`, `ones(...)`, `rand(...)`, `transpose(t2d)`, `relu(t)`, `exp(t)`, `log(t)`, `sigmoid(t)`, `silu(t)`, `tanh(t)`, `softmax(t)` (1D/2D), `argmax(t) -> i64`, `sum(t) -> f32`, `mean(t) -> f32`, `mse_loss(p, t) -> f32`, `cross_entropy(logits2d, targets2d) -> f32`, `v1d[idx] -> f32`, `t.shape -> list[i64]`, plus Interpreter retrieval `l2_norm`, `cosine_sim`, `topk`.
- **Transformer (runs on Interpreter, `--vm`, & `--native`):**
  - `rmsnorm(x, weight, eps)`: 1D `[D]` or 2D `[S, D]` `x`, 1D `[D]` `weight`, `eps: f32`.
  - `embed(table, token_id) -> f32[D]`: fetches row `token_id: i64` from `table: f32[Vocab, D]`.
  - `rope(x, pos, theta_base)`: applies split-half RoPE rotation on 1D `[D]` or 2D `[N, D]` (`D` must be even and `> 0`, `pos: i64`, `theta_base: f32`).
  - `cache_write(cache, pos, row) -> f32[MaxSeq, D]`: returns updated cache with row `pos: i64` set to `row: f32[D]`.
  - `kv_attention(q, k_cache, v_cache, kv_len)`: attention over `0..kv_len` (`q` `[D]`/`[M, D]`, `kv_len: i64`).
  - `causal_attention(q, k, v)`: masked prefill self-attention for `q, k, v: f32[S, D]`.
- **Autograd (reverse-mode, Interpreter, `--vm`, & `--native`):** `autograd.reset()`, `autograd.track(w) -> w`, `autograd.detach(w) -> w`, `autograd.backward(loss: f32)`, `autograd.grad(w) -> dw`. Update rule: `w = autograd.detach(w) - lr * autograd.grad(w)`. Supports `relu`, `exp`, `log`, `sigmoid`, `silu`, `tanh`, `softmax`, `transpose`, `@`, `+ - * /`, `sum`, `mean`, `mse_loss`, `cross_entropy`, and constant `json.parse("<lit>", f32[...])` tensors.

## Compact Example

```text
fn step_block(
    x: f32[D],
    w_rms: f32[D],
    k_cache: f32[MaxS, D],
    v_cache: f32[MaxS, D],
    pos: i64
) -> f32[D] {
    let n = rmsnorm(x, w_rms, 0.00001)
    let r = rope(silu(n), pos, 10000.0)
    let kc = cache_write(k_cache, pos, r)
    let vc = cache_write(v_cache, pos, n)
    return kv_attention(r, kc, vc, pos + 1)
}

fn main() {
    var kc = zeros(8, 16)
    var vc = zeros(8, 16)
    let out = step_block(ones(16), ones(16), kc, vc, 0)
    print(out.shape)
}
```

## Most Common Mistakes

- Writing `;`, `async`/`await`, or parentheses in `catch (e)` (correct: `catch e { ... }`).
- Writing `let x: f32[?N, 4] = ones(2, 4)` in function parameters (`?N` is only for local bodies/boundaries).
- Calling `cache_write(kc, pos, k)` without capturing its return value (`kc = cache_write(kc, pos, k)`).
- Passing an odd `D` dimension to `rope(...)`, or leaving circular `import` paths (`E0204`).
- Mutating a `let xs` binding instead of `var xs`, or writing `int` instead of `i64`.
