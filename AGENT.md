# AGENT.md - Engineering Guide for AI Agents Working on Mora

> Repository: `MuaraAI/Mora` (`mora` / `mora-rt`, `mora-fast`, Apache-2.0, Copyright 2026 MuaraAI)
> Language reference for writing `.mr` programs lives in `SKILL.md` (must stay `<= 400` lines).
> Modular agent skills (`npx skills add muaraai/mora`) live in `skills/`.
> This document defines the onboarding CTAs, mandatory workflow, safety guardrails, architecture rules, and verification gates for AI coding agents modifying this repository.

---

## 0. Start Here: Required Reading & Navigation CTAs

Before planning, writing `.mr` code, or editing the compiler, read the files matching your task (keep English `*.md` and Indonesian `*_ID.md` synchronized whenever updating docs):

| Task Area | Read These Files First | What You Will Find |
| --- | --- | --- |
| **Roadmap & Scope** | `docs/roadmap.md`, `docs/roadmap_ID.md` | Phase 6 (`v0.5`) completed Priorities 1–8, Phase 7 (`v0.6`) tracks, Core Compiler Scope Boundaries |
| **Language Stability** | `docs/stability.md`, `docs/stability_ID.md` | Core syntax freeze (`v0.5+` -> `v1.0.0`), additive-only rule, backward-compatibility CI contract |
| **Onboarding & Docs Hub** | `docs/README.md`, `docs/getting-started.md` (`*_ID.md`) | Full bilingual documentation index, installation, quickstart, first project setup |
| **Syntax, Types, Generics & Traits** | `docs/language-guide.md` (`*_ID.md`), `SKILL.md` | `{ }` syntax, `schema`, `enum`/`match`/`?`, `trait`, `impl`, generics `[T: Trait]`, `Bytes`, `defer`, mutability |
| **Tensors, Shapes & Autograd** | `docs/tensors-and-autograd.md` (`*_ID.md`) | Symbolic dims (`Batch`, `?N`), `@` / broadcasting rules, Transformer ops, `autograd.*`, GGUF |
| **Agents, HTTP/SSE, Net, PTY & Stdlib** | `docs/agents-and-stdlib.md` (`*_ID.md`), `examples/packages/` | `llm.*`, `chan`/`Mutex`/`select`, `http.*`, `net.*`, `ws.*`, `term.*`, `pty.*`, `fs.*`, `crypto.*`, `sys.hardware`, `safetensors.*`, `tok.*` |
| **Native AOT, VM, GPU & C-FFI** | `docs/native-aot-and-vm.md` (`*_ID.md`), `skills/mora-native/SKILL.md` | `--native`, `--staticlib`, `--shared`, `--gui`, `--x64`, `--vm`, `--gpu`, `extern fn`, `ffi.*`, `mora-fast` |
| **CLI, Errors & Benchmarks** | `docs/cli-and-diagnostics.md`, `docs/benchmarks.md` (`*_ID.md`) | CLI commands/flags, `E0101`-`E0501` error codes, verified speed/memory methodology |
| **Agent Skills (`npx skills add muaraai/mora`)** | `SKILL.md` (`<= 400` lines), `skills/mora/SKILL.md` | Single-file reference & router to `mora-lang`, `mora-agents`, `mora-native`, `mora-compiler` |
| **Agent Evals & CI Gates** | `evals/tasks.md` (`evals/tasks_ID.md`), `.github/workflows/ci.yml` | 12 Mora `v0.5` agent evaluation tasks, Linux/macOS/Windows Cross-OS CI workflows |

---

## 1. Git, Branching & Release Safety (Mandatory Rules)

1. **Always create a new branch BEFORE writing or editing any file:**
   - Never develop, edit files, or create commits directly on `main`.
   - Before touching any source file, doc, or test, check your current branch (`git branch --show-current`) and create a descriptive topic branch from `main` (e.g., `git checkout -b feat/<slug>`, `fix/<slug>`, `docs/<slug>`, `refactor/<slug>`, or `chore/<slug>`).
   - Isolate unrelated changes into separate branches.

2. **NEVER run `git push`, push tags, or create/merge a Pull Request unless explicitly instructed:**
   - Leave finished commits on your local topic branch and present a concise summary with exact verification results.
   - Only run `git push`, `git push --tags`, `gh pr create`, or merge operations when the user explicitly asks you to push or open a PR in that request.

3. **NEVER run destructive git commands without explicit approval:**
   - Forbidden unless explicitly requested: `git reset --hard`, `git checkout -- .`, `git clean -fd`, `git push --force`, `git branch -D` on unmerged work, or amending/rebasing already-pushed history.

4. **Commit discipline:**
   - Stage only task-scoped files (never blindly commit debug artifacts, `.env`, or unrelated changes).
   - Use Conventional Commits: `feat(<scope>): ...`, `fix(<scope>): ...`, `docs(<scope>): ...`, `test(<scope>): ...`, `refactor(<scope>): ...`, `chore(<scope>): ...`.
   - Ensure `git status --short` is clean before switching tasks or finishing.

---

## 2. Protected Files, Secrets & Dependencies

1. **Do NOT edit, rename, or delete protected repository files unless explicitly asked:**
   - `LICENSE`, `NOTICE`, `TRADEMARK.md`, `CONTRIBUTING.md`, `FUNDING.yml`, `.gitignore`, `examples/.env`, `example/`, `h.md`.
2. **Secrets hygiene:**
   - Never hardcode or commit API keys, tokens, or credentials (`MORA_LLM_API_KEY`, `.env` secrets) in source files, tests, examples, or docs. Always inject configuration via environment variables.
3. **Dependencies (`Cargo.toml` / `Cargo.lock`):**
   - Zero unapproved external crates: do NOT add, upgrade, or modify crates in `Cargo.toml` or `Cargo.lock` unless the user explicitly approves adding a dependency.
   - Any approved code or dependency must remain compatible with permissive licenses (MIT / Apache-2.0 / BSD). Never copy GPL/AGPL code.
   - Keep Cargo feature gates working both with defaults (`default = ["cli", "tls", "sqlite"]`) and minimal bundle builds (`--no-default-features --bin mora-rt`).
4. **Core Syntax Freeze (`v0.5+` -> `v1.0.0`):**
   - Do NOT introduce breaking changes to frozen `.mr` syntax or semantics documented in `docs/stability.md`. All language/stdlib changes must be strictly additive or internal, and all `compiler/tests/v05_*.mr`, `compiler/tests/v06_*.mr`, and `packages/*/tests/*.mr` compatibility tests must continue to pass without relaxing assertions.

---

## 3. Repository Architecture & Code Standards

### License Headers
Every new `.rs` source file must start with:

```rust
// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
```

### Source Map (`src/` & `fast/`)
- **Frontend & Package Management:** `token.rs`, `span.rs`, `lexer.rs`, `fast_lexer.rs`, `fast_hash.rs`, `ast.rs`, `parser.rs`, `monomorph.rs` (generics & trait-bound instantiation), `module_loader.rs`, `manifest.rs`, `store.rs`.
- **Static Analysis & Diagnostics:** `types.rs`, `checker/` (`mod.rs`, `calls.rs`, `exprs.rs`, `namespaces.rs`, `stmts.rs`, `tests.rs`), `diagnostic.rs` (`E0101`..`E0501`).
- **Interpreter & Runtime:** `value.rs`, `interpreter/` (`mod.rs`, `calls.rs`, `eval.rs`, `sync_eval.rs`, `namespaces.rs`, `server.rs`, `tests.rs`), `runtime/` (`mod.rs`, `client.rs`, `http_wire.rs`, `llm.rs`), `tensor.rs`, `autograd.rs`, `db.rs`, `mcp.rs`, `gguf.rs`, `py_bridge.rs`, `aes_gcm.rs`, `kdf.rs`, `p256.rs`, `regex_engine.rs`, `yaml.rs`, `archive.rs`, `ws.rs`, `term.rs`, `pty.rs`, `fs_ops.rs`, `sys_ai.rs`.
- **Bundler & Slim Stub:** `bundler/` (`mod.rs`, `codec.rs`), `bin/mora_rt.rs` (conditional stubs when `tls` or `sqlite` features are disabled).
- **IR, VM, Native AOT & GPU:** `ir/` (`mod.rs`, `types.rs`, `display.rs`, `hybrid.rs`, `lower_call.rs`, `lower_expr.rs`, `lower_stmt.rs`), `arena_planner.rs`, `vm.rs`, `hybrid.rs`, `codegen_native/` (`mod.rs`, `driver.rs`, `emit_ops.rs`, `sys_types.rs`, `runtime/*`), `codegen_x64.rs`, `gpu.rs`.
- **Developer Tooling & Fast Compiler:** `cli.rs`, `fmt.rs`, `lsp/` (`mod.rs`, `actions.rs`, `docs.rs`, `index.rs`, `protocol.rs`, `semantic_tokens.rs`, `tests.rs`), `fast/` (`mora-fast` zero-dependency cached native compiler).
- **Entry & Library Wiring:** `lib.rs`, `main.rs`, `fast/src/main.rs`.

### Cross-Cutting Engineering Rules
- **Interpreter vs IR/VM/Native boundary (`E0501`):** Any feature that only runs in the Interpreter/Bundler must be rejected cleanly with `E0501` (`unsupported(...)`) in `src/ir/`, never silently ignored.
- **LSP, Formatter & `mora-fast` parity:** Whenever adding syntax, types, builtins, namespaces, or modules, update `src/fmt.rs`, `src/lsp/` (keywords/types/namespaces, hover docs, completions, AST visitors, and semantic tokens), `src/bundler/codec.rs`, and `fast/src/main.rs` plus unit tests.
- **C99 Runtime Include Order & Cross-OS Parity (`src/codegen_native/`):**
  - Keep C99 runtime include ordering (`sys.c` -> `os.c` -> `prod.c` -> `db.c` -> `unix.c` -> `net.c` -> `conc.c` -> `http.c` -> `mcp.c`), keep `#define _DARWIN_C_SOURCE` at the top of `runtime/preamble_decl.h` for macOS, avoid POSIX-only `memmem`/`__int128` without `_WIN32` guards, and keep `--staticlib` self-contained without split runtime assumptions.
- **Clean compilation:** Zero compiler warnings across all targets (`mora`, `mora-fast`, `mora-rt`, and `mora-rt --no-default-features`).

---

## 4. Mandatory Verification Before Reporting Done

Run the checks matching your change after your **final** edit, and only report exact observed results:

1. **Full 6-Command Verification Suite (required for any compiler/runtime/test change):**
   ```bash
   cargo clippy --all-targets -- -D warnings
   cargo test --manifest-path fast/Cargo.toml
   cargo build --no-default-features --bin mora-rt
   cargo test --lib -- --test-threads=4
   cargo test --test native_aot -- --test-threads=4
   cargo test --test net_and_agent -- --test-threads=1
   ```
   All tests and clippy checks must pass with 0 failures and 0 warnings.

2. **CI Parity & Docs Checks (`.github/workflows/ci.yml`):**
   ```bash
   cargo fmt --check
   test "$(wc -l < SKILL.md)" -le 400
   ```
   When touching examples, CLI, or formatting, also run `mora fmt --check examples/*.mr examples/tiny_llm/*.mr`, `mora test examples/tests_demo.mr`, and `mora check examples/linear_relu.mr`.

---

## 5. Documentation & Reporting Rules

1. **Bilingual Docs Sync:** User-facing changes in syntax, stdlib, CLI, roadmap, evals, or release notes must stay synchronized between English (`README.md`, `CHANGELOG.md`, `docs/*.md`, `evals/tasks.md`) and Indonesian (`README_ID.md`, `CHANGELOG_ID.md`, `docs/*_ID.md`, `evals/tasks_ID.md`).
2. **Skills Sync (`npx skills add muaraai/mora`):** Keep root `SKILL.md` (`<= 400` lines, enforced by CI) and modular `skills/*/SKILL.md` synchronized with shipped compiler/stdlib features.
3. **Typography:** Avoid Unicode em dashes (`U+2014`) in new or edited markdown, comments, and prose; use commas, colons, parentheses, or ASCII hyphens instead.
4. **Strict Factual Reporting:** Only report test counts, pass/fail statuses, benchmark numbers, binary byte sizes, commit hashes, and file symbols directly observed from tool outputs after the final edit. Never estimate, extrapolate, or modify historical baseline numbers without re-measuring.
