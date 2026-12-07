# Mora Language Stability Guarantee (`v0.5+` -> `v1.0.0`)

> Language: **English** | [Bahasa Indonesia](stability_ID.md)

Mora's core language syntax is **frozen** starting from `v0.5+` through `v1.0.0`. Developers can adopt Mora today for production backends, CLI tools, AI agents, MCP servers, and tensor workloads without fearing syntax breakage across minor upgrades.

---

## 1. Frozen Core Syntax & Semantics

The following language constructs are locked and will not undergo breaking changes before or at `v1.0.0`:

- **Bindings & Functions:** `fn`, `let`, `var`, parameter/return type annotations, block scoping.
- **Data & Sum Types:** `schema`, `enum`, `Option[T]`, `Result[T, E]`, exhaustive `match`, `?` error propagation.
- **Abstraction:** `trait`, `impl Trait for Type`, `impl Type` (`self`, `var self`, `Self`), generics `[T]` and `[T: Trait]`.
- **Control Flow & Resource Safety:** `if`/`else`, `for`/`in`, `while`, `break`, `continue`, `return`, LIFO `defer`.
- **Systems, FFI & Tensors:** `Bytes` (CoW), `Ptr`, `extern fn`, symbolic tensor shapes `f32[N, M]` / `?N`, `@` matmul, structured concurrency (`spawn`/`join`, `chan[T]`, `select`).

Programs written against Mora `v0.5` and `v0.6` will continue to compile and pass without syntax rewrites through `v1.0.0`.

---

## 2. Allowed Evolution Before `v1.0.0`

All pre-`v1.0.0` language and platform work must follow **strictly additive or internal** rules:

1. **Additive Stdlib & `packages/*` APIs:** New functions, types, and modular packages may be added; existing released signatures must not be silently removed or incompatibly altered.
2. **Internal Compiler & Backend Improvements:** Direct native backends (ELF, Mach-O, PE64, WASM), SSA optimizer passes (`mora-opt`), GPU kernels, and `morac` performance improvements must remain transparent to existing valid `.mr` code.
3. **Additive Syntax Ergonomics Only:** Optional syntactic conveniences (such as generic type-argument inference or expression-form `if`) may be introduced only when every previously valid `.mr` program remains 100% valid.

---

## 3. Modular `packages/*` Policy (`0.x`)

Packages under `packages/*` (`mora-mcp`, `mora-cli`, `mora-http`, `mora-workflow`, `mora-media`, `mora-redis`, `mora-postgres`, `mora-html`, `mora-onnxruntime`) follow additive evolution by default. If a breaking change is ever unavoidable before `1.0.0`, it requires an explicit deprecation notice in at least one minor release prior to removal.

---

## 4. Backward-Compatibility CI Contract

The self-hosting compatibility suites (`compiler/tests/v05_core_parity.mr`, `compiler/tests/v06_*.mr`, and `packages/*/tests/*.mr`) act as permanent backward-compatibility gates in `morac Self-Hosting CI`. Every PR to `main` must pass all existing compatibility tests without relaxing assertions.
