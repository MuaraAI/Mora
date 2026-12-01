# Mora Language Guide

> Language: **English** | [Bahasa Indonesia](language-guide_ID.md)

Mora (`.mr`) combines concise brace syntax, Copy-on-Write (CoW) value semantics, static type & tensor shape safety, structured schemas, multi-file modules, and built-in unit testing.

---

## 1. Lexical Structure & Program Layout

- **Braces without semicolons:** Blocks use `{ ... }`, and statements do not use `;`.
- **Comments:** Line comments `// ...` and nested/block comments `/* ... */` (preserved by `mora fmt`).
- **Top-level items only:** A `.mr` file may only contain top-level:
  - `import "./rel/path.mr"`
  - `schema Name { ... }`
  - `fn name(...) -> Ret { ... }` (omit `-> Ret` for `void`)
  - `extern fn name(...) -> Ret`
  - `test "description" { ... }`
- **Entry point:** `fn main()` is required for `mora run` and `mora build`. Files containing only `test "name" { ... }` blocks or helper modules for `import` do not need `fn main()`.

---

## 2. Multi-File Modules & Packages (`import` & `mora.toml`)

Split reusable helpers, layers, and schemas across files using relative path imports or named package imports backed by `mora.toml`:

```text
import "./layers.mr"
import "math_pkg"
import "math_pkg/extra"
```

- **Relative imports** (`./...`, `../...`, `/...`) resolve relative to the importing file (`module_loader.rs`).
- **Package imports** (such as `import "math_pkg"` or `import "math_pkg/sub"`) look up `[dependencies]` in the nearest `mora.toml` walking upward from the importing file (`manifest.rs`).
- **Project scaffolding & lockfile:** Use `mora init [dir]`, `mora pkg add <name> --path <dir>`, `mora pkg check`, and `mora pkg lock` (generates deterministic SHA-256 `mora.lock`).
- **Diamond imports** (multiple modules importing the same shared file) are automatically deduplicated in DFS post-order.
- **Diagnostics with source maps:** Type, shape, parse, and runtime errors inside imported modules report their original `file:line:col` cleanly.
- Missing files, undeclared packages, or circular imports fail statically with **`E0204`**.

---

## 3. Primitive & Compound Types

### Primitive Types

| Type | Description | Notes |
| --- | --- | --- |
| `i64` | 64-bit signed integer | Used for counts, indices, token IDs, HTTP statuses (not `int`) |
| `f32` | 32-bit floating point | Default scalar and tensor element type |
| `bool` | Boolean (`true` / `false`) | Used in conditionals and `assert` |
| `str` | UTF-8 string | Concatenates with `+`; `len(s)` / `.len()` returns length |
| `error` | Caught error value in `catch e` | Exposes `.kind: str` and `.message: str` |
| `Request` | Incoming HTTP request | Passed to `http.serve` handler functions |
| `Response` | Outgoing HTTP response | Built with `http.text`, `http.json`, `http.response` |
| `ProcResult` | Subprocess output | Returned by `proc.run` with `.status: i64`, `.stdout: str`, `.stderr: str` |

Conversions: `str(v)`, `int(v)`, `float(v)`.

### Compound Types

| Type | Syntax / Example | Notes |
| --- | --- | --- |
| `schema` | `schema Answer { text: str, confidence: f32 }` | Struct + strict LLM/JSON validation contract |
| `list[T]` | `var xs: list[str] = []` | Homogeneous dynamic list; empty lists require explicit `: list[T]` |
| `map[K, V]` | `var m: map[str, i64] = { "a": 1 }` | Ordered key-value map (`K` in `str`, `i64`, `bool`); `{}` requires annotation |
| `Task[T]` | `let t: Task[Answer] = spawn work()` | Async task handle resolved via `join(t) -> T` |
| `f32[...]` | `f32[Batch, 512]`, `f32[?N, 1536]` | Static/symbolic/boundary rank-N `f32` tensor |

---

## 4. Bindings & Copy-on-Write Value Semantics

Mora enforces explicit mutability with value semantics (Copy-on-Write):

- **Immutable binding (`let`):**
  ```text
  let lr = 0.01
  let docs = ["alpha", "beta"]
  ```
  Reassigning or mutating a `let` binding fails compile-time with **`E0308`**.
- **Mutable binding (`var`):**
  ```text
  var count = 0
  count = count + 1

  var items: list[str] = []
  items.push("first")
  items[0] = "updated"

  var counts: map[str, i64] = {}
  counts["hits"] = 1
  counts.remove("hits")
  ```
  `append(xs, v)` returns a new list without mutating `xs`, whereas `xs.push(v)`, `m[k] = v`, and `m.remove(k)` mutate `var` bindings in place with CoW semantics (`E0308` if immutable). Read-only map methods `.get(k, default)`, `.has(k)`, `.keys()`, `.values()`, and `.len()` / `len(m)` work on both `let` and `var`.
- **Function parameters are always immutable:** To modify a parameter inside a function body (such as updating a KV cache or accumulator), bind a mutable local copy or assign to a `var` variable in the caller:
  ```text
  var k_cache = zeros(16, 32)
  k_cache = cache_write(k_cache, pos, k)
  ```
- **Struct literals:**
  ```text
  let res = Answer { text: "ok", confidence: 0.95 }
  ```
  If `res` is bound with `var`, fields can be updated via `res.text = "done"`.

---

## 5. Functions & Expressions

- Functions returning a value **must** declare `-> ReturnType`; omitting `->` declares `void`.
- Missing return paths in non-`void` functions are rejected statically (`E0310`).
- Operators: arithmetic `+`, `-`, `*`, `/` (scalars & elementwise broadcasting tensors), matrix multiplication `@`, comparisons `==`, `!=`, `<`, `<=`, `>`, `>=`, and boolean `&&`, `||`, `!`.

---

## 6. Control Flow & Error Handling

### Branching & Loops

```text
if score > 0.8 {
    print("high")
} else if score > 0.4 {
    print("medium")
} else {
    print("low")
}

var i = 0
while i < 10 {
    i = i + 1
}

for item in ["a", "b", "c"] {
    print(item)
}

for step in 0..5 {
    if step == 2 {
        continue
    }
    if step == 4 {
        break
    }
    print(step)
}
```

Note that `0..5` is a half-open range yielding `0, 1, 2, 3, 4`.

### `try { ... } catch e { ... }`

Catch recoverable runtime errors without parentheses around `e`:

```text
try {
    let ans = llm.ask("Summarize incident #42", Summary)
    print(ans.text)
} catch e {
    print(e.kind + ": " + e.message)
}
```

Guaranteed values of `e.kind`:
- `"runtime"` (`E0401`): general runtime, filesystem (`fs.*`), or missing `env` key
- `"shape"` (`E0402`): runtime tensor `?N` mismatch or invalid runtime shape/axis
- `"json"` (`E0403`): invalid JSON payload or schema field mismatch in `json.parse`
- `"http"` (`E0404`): network, DNS, TLS, or HTTP error in `http.*`
- `"llm"` (`E0405`): missing `MORA_LLM_API_KEY`, upstream API failure, or retries exhausted
- `"python"` (`E0406`): Python subprocess or bridge schema validation failure
- `"autograd"` (`E0407`): invalid autograd tape state, untracked grad, or non-scalar backward
- `"assertion"` (`E0408`): failed `assert`, `assert_eq`, or `assert_near`
- `"db"` (`E0409`): SQLite query or vector store error in `db.*`
- `"mcp"` (`E0410`): MCP stdio/HTTP JSON-RPC error in `mcp.*`
- `"proc"`: subprocess spawn failure in `proc.run` (`os.exit(code)` bypasses `try/catch` to exit immediately)

*(See [Native AOT, VM & C FFI](native-aot-and-vm.md) regarding `try/catch` and `--vm`/`--native`.)*

---

## 7. Built-In Testing (`mora test`) & Formatting (`mora fmt`)

### Writing Unit Tests

Use top-level `test "name" { ... }` blocks alongside `assert`, `assert_eq`, and `assert_near`:

```text
import "./tiny_llm/layers.mr"

test "rms_block preserves unit scale" {
    let x = ones(8)
    let w = ones(8)
    let y = rms_block(x, w)
    assert(len(y.shape) == 1, "expected 1D vector")
    assert_eq(y.shape[0], 8)
    assert_near(mean(y), 1.0, 0.001)
}
```

Run tests with isolated state per test block:

```bash
mora test examples/tests_demo.mr
mora test examples/ --filter rms_block
mora test examples/tests_demo.mr --json
```

If an assertion fails inside `test`, it throws `E0408` (`e.kind == "assertion"`), reports the exact test name and failure location, and continues running remaining tests before exiting non-zero.

### Canonical Formatting

```bash
mora fmt src_file.mr                # rewrite file canonically in place (preserves comments)
mora fmt --stdout src_file.mr       # print formatted code to stdout (single file)
mora fmt --check examples/*.mr      # exit 1 if any file differs (CI gate)
```

---

## 8. Common Mistakes to Avoid

- Do **not** write semicolons (`;`), `async`/`await`, or parentheses in `catch (e)` (correct: `catch e { ... }`).
- Use `i64` for integers (never `int`).
- Always annotate empty lists: `var xs: list[i64] = []`.
- Never put `?N` inside `fn` parameter/return types; use plain symbols (`f32[Batch, D]`) in signatures and `?N` only inside local `let`/`var` boundary annotations (see [Tensors, Transformer & Autograd](tensors-and-autograd.md)).
- Mutate only `var` bindings, never `let` bindings or function parameters.
