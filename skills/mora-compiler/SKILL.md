---
name: mora-compiler
description: Use when developing, extending, debugging, or benchmarking the Mora Rust compiler, type/shape checker, Bytecode VM, Arena Planner, GGUF codec, or C99 native backend in src/ and tests/.
license: Apache-2.0
---

# Mora Compiler Developer Guide (`src/` & `tests/`)

Engineering playbook for the **Mora** Rust compiler and runtime (no unnecessary third-party crates).

## Strict Governance Rules (`CONTRIBUTING.md`)

1. **Authorship:** Source changes in the official repository are restricted to **MuaraAI** Core Team members.
2. **Mandatory New `.rs` File Header:** Every new `.rs` file **MUST** start with these exact two lines:
   ```rust
   // SPDX-License-Identifier: Apache-2.0
   // Copyright 2026 MuaraAI
   ```
3. **Protected Files (Never Modify Unasked):** `LICENSE`, `NOTICE`, `TRADEMARK.md`, `CONTRIBUTING.md`, `FUNDING.yml`, `.gitignore`, and the `example/` folder.
4. **Dependency Licenses & Secrets:** Permissive crates only (`MIT`/`Apache-2.0`/`BSD`, no GPL/AGPL). Never hardcode secrets or API keys.
5. **Benchmark Honesty & `SKILL.md` Cap:** Published speed/memory claims must come solely from actual recorded measurements with documented methodology. Root `SKILL.md` MUST stay **`<= 400` lines**.

## 28-Module Architecture (`src/`)

| Layer | Key Modules | Responsibility |
| --- | --- | --- |
| **Frontend & Modules** | `token.rs`, `lexer.rs`, `span.rs`, `ast.rs`, `parser.rs`, `module_loader.rs`, `fmt.rs`, `diagnostic.rs` | Lexing, multi-file `SourceSegment` mapping, DFS post-order `import` + in-memory overrides, canonical formatter |
| **Type & Shape** | `types.rs`, `checker.rs`, `value.rs` | `Dim::{Lit, Sym, Runtime}`, call-site unification, `extern fn` ABI check, `ident_types`/`ident_defs` IDE data, `test` & `assert*` |
| **Tensor, Storage & Runtime** | `tensor.rs`, `autograd.rs`, `gguf.rs`, `db.rs`, `mcp.rs`, `runtime.rs`, `py_bridge.rs`, `interpreter.rs`, `bundler.rs` | Tensor + RoPE/RMSNorm/Attention + cosine/Top-K, `TapeOp`, GGUF v2/v3, WAL SQLite + `f32` BLOBs, stdio/HTTP MCP server, keep-alive HTTP/1.1 + SSE `llm.stream`, Python worker, `mora test` & interpreter |
| **IR, Arena, VM, Native & DX** | `ir.rs`, `arena_planner.rs`, `vm.rs`, `codegen_native.rs`, `lsp.rs`, `cli.rs`, `lib.rs`, `main.rs` | Register IR, `ARENA_MARK`/`PROMOTE_TO_CALLER`/`ARENA_RESET`, Bytecode VM, C99 AVX2/NEON/`pthread` GEMM, stdio LSP 3.17 (`mora lsp`) |

## Vertical Checklist for Adding a Builtin / Tensor Op

When adding a new language feature or compute kernel, complete the entire vertical pipeline before marking work done:

1. `token.rs` / `lexer.rs` / `ast.rs` / `parser.rs` / `fmt.rs` (when adding syntax; preserve `SourceSegment` line counts in `module_loader.rs`).
2. `tensor.rs` (+ `autograd.rs` `TapeOp` if differentiable) and `checker.rs` (`is_reserved_builtin`, argument & shape verification).
3. `interpreter.rs` (tree-walking execution + autograd tape recording).
4. If supported by `--vm` & `--native`: add `IrInstr` variant (`ir.rs`), classify in `instr_allocates_frame` (`arena_planner.rs`), implement `VmOp` (`vm.rs`), and add C99 helper + `collect_reg_types` + emitter (`codegen_native.rs`). If **not** supported on `--vm`/`--native`, fail explicitly with **`E0501`** in `ir.rs`.
5. Add unit tests in the touched modules plus E2E parity tests (`run` == `run --vm` == `build --native`) in `tests/integration.rs`.

## Diagnostic Error Codes (`src/diagnostic.rs`)

- `E0101`–`E0104`: Lexer (unexpected char, unterminated string/escape, invalid number, unterminated comment).
- `E0201`–`E0204`: Parser & `import` (syntax error, invalid assign target, missing path / cyclic `import`).
- `E0301`–`E0311`: Static checker (`@` mismatch, broadcast mismatch, symbolic conflict, missing annotation `?N`/`gguf.load`/`llm.embed`, unbound `?N`, type/FFI mismatch, undefined symbol, immutability, duplicate decl, control flow, invalid arity).
- `E0401`–`E0408`: Runtime & assertion (`runtime`, `shape`, `json`, `http`, `llm`, `python`, `autograd`, `assertion`).
- `E0501`: Interpreter-only feature invoked under `--vm`, `--native`, `--shared`, or `--emit-c`.

## Critical Technical Invariants

- **Multi-File Source Map (`span.rs` / `module_loader.rs`):** Every stripped `import` directive inside merged source MUST remain replaced by exactly 1 `// [mora-import]` line so `SourceFile::locate_line` maps accurately back to `(original_file, local_line)`.
- **Loop Arena Safety (`arena_planner.rs`):** Parameter variables (`func.params`) reassigned inside loops (`k_cache = cache_write(k_cache, ...)`) MUST trigger `escapes_loop = true` so per-iteration arena resets never clobber live buffers.
- **C99 Strict Aliasing & Memory Hygiene (`codegen_native.rs`):** Target builds invoke `cc -std=c99 -O3 -pthread`. Always use `memcpy` / bit shifts when decoding `f32`/`f64` from GGUF buffers, free temporary `malloc` scratch buffers (`scores`, `cos_tbl`, GGUF `fbuf`) before returning, and emit `C99_GGUF_RUNTIME` only when IR uses `GgufMeta` or `GgufLoad`.

## Mandatory Verification Gate

```bash
cargo build --release --offline
cargo test --offline
./target/debug/mora test examples/tests_demo.mr
./target/debug/mora fmt --check examples/*.mr examples/tiny_llm/*.mr
wc -l SKILL.md
```
