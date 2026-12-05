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

## Compiler Architecture (`src/` & `compiler/`)

| Layer | Key Modules | Responsibility |
| --- | --- | --- |
| **Frontend & Packages** | `token.rs`, `lexer.rs`, `span.rs`, `ast.rs`, `parser.rs`, `module_loader.rs`, `manifest.rs`, `fmt.rs`, `diagnostic.rs` | Lexing (`0o`/`0x`, floats), multi-file `SourceSegment` mapping, `mora.toml`/`mora.lock` + `mora-pkg-v1` registry client + pure-Rust TOML 1.0 parser, canonical formatter |
| **Type & Shape** | `types.rs`, `checker/` (`mod.rs`, `calls.rs`, `exprs.rs`, `namespaces.rs`, `stmts.rs`, `tests.rs`), `value.rs` | `Dim::{Lit, Sym, Runtime}` + symbolic dim algebra, call-site unification, `enum`/`match`/`?` exhaustiveness, `extern fn` ABI check, IDE metadata |
| **Tensor, Storage & Runtime** | `tensor.rs`, `autograd.rs`, `gguf.rs`, `db.rs`, `mcp.rs`, `runtime.rs`, `py_bridge.rs`, `interpreter/` (`mod.rs`, `calls.rs`, `eval.rs`, `namespaces.rs`, `server.rs`, `tests.rs`), `bundler/` (`mod.rs`, `codec.rs`), `bin/mora_rt.rs` | Tensor + Transformer/retrieval kernels, `TapeOp`, GGUF v2/v3, WAL SQLite + `f32` BLOBs, stdio/HTTP MCP server, keep-alive HTTP/1.1 + SSE/requests + `llm.chat`, `chan`/`select`, `proc.spawn`, `unix.*`, `os.signal_chan`, `MORA_BUNDLE_V02!` codec, slim runtime stub |
| **IR, VM, Native, GPU & DX** | `ir.rs`, `arena_planner.rs`, `gpu.rs`, `hybrid.rs`, `vm.rs`, `codegen_native/` (`mod.rs`, `driver.rs`, `emit_fn.rs`, `hybrid.rs`, `sys_types.rs`, `tests.rs`, `runtime/*.c`), `lsp/` (`mod.rs`, `actions.rs`, `docs.rs`, `index.rs`, `protocol.rs`, `semantic_tokens.rs`, `tests.rs`), `cli.rs`, `lib.rs`, `main.rs` | Register IR, `ARENA_MARK`/`PROMOTE_TO_CALLER`/`ARENA_RESET`, `--gpu` Vulkan/CUDA/Metal fusion, `--hybrid` offload, Bytecode VM, C99 AVX2/NEON/POSIX `pthread` + Win32 `_beginthreadex`/`cl`/`MORA_CC` (`C99_SYS_RUNTIME`/`C99_OS_RUNTIME`), `impl` methods (`var self` write-back), stdio LSP 3.17 (`mora lsp`) |
| **Self-Hosting `morac`** | `compiler/mora.toml`, `compiler/src/` (`token`, `lexer`, `ast`, `parser`, `manifest`, `loader`, `shapes`, `checker`, `runtime_c`, `runtime_tensor_c`, `codegen_c`, `fmt`, `main`) | Stage 2c pure-Mora C99 compiler (`impl` methods, `0o`/`0x`, `mora-pkg-v1` registry) passing 3-stage fixed-point bootstrap (`stage2.c == stage3.c`) |

## Vertical Checklist for Adding a Builtin / Tensor Op

When adding a new language feature or compute kernel, complete the entire vertical pipeline before marking work done:

1. `token.rs` / `lexer.rs` / `ast.rs` / `parser.rs` / `fmt.rs` (preserve `SourceSegment` line counts in `module_loader.rs`; update `bundler/codec.rs` tags if AST or `Type`/`TypeAnn` variants change).
2. `tensor.rs` (+ `autograd.rs` `TapeOp` if differentiable) and `checker/` (`is_reserved_builtin`, argument & shape verification).
3. `interpreter/` (tree-walking execution + autograd tape recording) and `lsp/` (`docs.rs`, `semantic_tokens.rs`, `index.rs`, `actions.rs`).
4. If supported by `--vm` & `--native`: add `IrInstr` variant (`ir.rs`), classify in `instr_allocates_frame` (`arena_planner.rs`) & `gpu.rs`, implement `VmOp` (`vm.rs`), and add C99 helper + `collect_reg_types` + emitter (`codegen_native/`). If **not** supported on `--vm`/`--native`, fail explicitly with **`E0501`** in `ir.rs`.
5. Add unit tests in the touched modules plus E2E parity tests (`run` == `run --vm` == `build --native`) in `tests/integration.rs`.

## Diagnostic Error Codes (`src/diagnostic.rs`)

- `E0101`-`E0104`: Lexer (unexpected char, unterminated string/escape, invalid number, unterminated comment).
- `E0201`-`E0204`: Parser & `import` (syntax error, expected element, invalid assign target, missing path / cyclic `import` / undeclared package).
- `E0301`-`E0311`: Static checker (`@` mismatch, broadcast mismatch, symbolic conflict, missing annotation `?N`/`gguf.load`/`llm.embed`, unbound `?N`, type/FFI mismatch, undefined symbol, immutability, duplicate decl, control flow / match exhaustiveness, invalid arity).
- `E0401`-`E0410`: Runtime & assertion (`runtime`, `shape`, `json`, `http`, `llm`, `python`, `autograd`, `assertion`, `db`, `mcp`).
- `E0501`: Interpreter-only feature invoked under `--vm`, `--native`, `--shared`, or `--emit-c`.

## Critical Technical Invariants

- **Binary AST Codec Parity (`src/bundler/codec.rs`):** Keep `MORA_BUNDLE_V02!` binary type/AST/expression tags strictly synchronized across `encode_*` and `decode_*` whenever new `AST`, `Type`, or `SelectSource` variants are added.
- **Multi-File Source Map (`span.rs` / `module_loader.rs`):** Every stripped `import` directive inside merged source MUST remain replaced by exactly 1 `// [mora-import]` line so `SourceFile::locate_line` maps accurately back to `(original_file, local_line)`.
- **Loop Arena Safety (`arena_planner.rs`):** Parameter variables (`func.params`) reassigned inside loops (`k_cache = cache_write(k_cache, ...)`) MUST trigger `escapes_loop = true` so per-iteration arena resets never clobber live buffers.
- **C99 Strict Aliasing & Memory Hygiene (`codegen_native/`):** Target builds invoke `cc -std=c99 -O3 -pthread`. Always use `memcpy` / bit shifts when decoding `f32`/`f64` from GGUF buffers, free temporary `malloc` scratch buffers (`scores`, `cos_tbl`, GGUF `fbuf`) before returning, and emit `C99_GGUF_RUNTIME` only when IR uses `GgufMeta` or `GgufLoad`.

## Mandatory Verification Gate

```bash
cargo clippy --offline --locked --all-targets -- -D warnings
cargo check --offline --locked --no-default-features --bin mora-rt
cargo test --offline --locked
cargo build --release --offline --locked --bin mora --bin mora-rt
./target/release/mora test examples/tests_demo.mr
./target/release/mora fmt --check examples/*.mr examples/tiny_llm/*.mr
wc -l SKILL.md
```
