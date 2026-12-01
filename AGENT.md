# AGENT.md - Engineering Guide for AI Agents Working on Mora

> Repository: `MuaraAI/Mora` (`mora` / `mora-rt`, Apache-2.0, Copyright 2026 MuaraAI)
> Language reference for writing `.mr` programs lives in `SKILL.md` (must stay <= 400 lines).
> This document defines the mandatory workflow, safety guardrails, architecture rules, and verification gates for AI coding agents modifying this repository.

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

---

## 3. Repository Architecture & Code Standards

### License Headers
Every new `.rs` source file must start with:

```rust
// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
```

### Source Map (`src/`)
- **Frontend & Package Management:** `token.rs`, `span.rs`, `lexer.rs`, `ast.rs`, `parser.rs`, `module_loader.rs`, `manifest.rs`.
- **Static Analysis & Diagnostics:** `types.rs`, `checker.rs`, `diagnostic.rs` (`E0101`..`E0501`).
- **Interpreter & Runtime:** `value.rs`, `interpreter.rs`, `runtime.rs`, `tensor.rs`, `autograd.rs`, `db.rs`, `mcp.rs`, `gguf.rs`, `py_bridge.rs`.
- **Bundler & Slim Stub:** `bundler.rs`, `bin/mora_rt.rs` (conditional stubs when `tls` or `sqlite` features are disabled).
- **IR, VM, Native AOT & GPU:** `ir.rs`, `arena_planner.rs`, `vm.rs`, `codegen_native.rs`, `gpu.rs`.
- **Developer Tooling:** `cli.rs`, `fmt.rs`, `lsp.rs` (LSP 3.17).
- **Entry & Library Wiring:** `lib.rs`, `main.rs`.

### Cross-Cutting Engineering Rules
- **Interpreter vs IR/VM/Native boundary (`E0501`):** Any feature that only runs in the Interpreter/Bundler must be rejected cleanly with `E0501` (`unsupported(...)`) in `src/ir.rs`, never silently ignored.
- **LSP & Formatter parity:** Whenever adding syntax, types, builtins, namespaces, or CLI behavior, update `src/fmt.rs` and `src/lsp.rs` (keywords/types/namespaces, hover docs, completions, AST visitors, and semantic tokens) plus unit tests.
- **Clean compilation:** Zero compiler warnings across all targets (`mora`, `mora-rt`, and `mora-rt --no-default-features`).

---

## 4. Mandatory Verification Before Reporting Done

Run the checks matching your change after your **final** edit, and only report exact observed results:

1. **Test suite (required for any code or test change):**
   ```bash
   cargo test --offline --locked
   ```
   Fallback if online crates are not yet cached: `cargo test`. All unit + integration tests must pass with 0 failures and 0 warnings.

2. **Minimal feature build check (required when touching runtime/bundler/AST/checker):**
   ```bash
   cargo check --offline --locked --no-default-features --bin mora-rt
   ```

3. **Release builds & binary checks (required when changing CLI, bundler, runtime, or compiler backends):**
   ```bash
   cargo build --release --offline --locked --no-default-features --bin mora-rt
   cargo build --release --offline --locked --bin mora --bin mora-rt
   ```
   Note: Build `--no-default-features --bin mora-rt` first if measuring slim size, then rebuild default `mora` and `mora-rt` so `target/release/mora-rt` retains full features.

4. **CI Parity Checks (`.github/workflows/ci.yml`):**
   ```bash
   ./target/release/mora fmt --check examples/*.mr examples/tiny_llm/*.mr
   ./target/release/mora test examples/tests_demo.mr
   ./target/release/mora check examples/linear_relu.mr
   test "$(wc -l < SKILL.md)" -le 400
   ```

---

## 5. Documentation & Reporting Rules

1. **Bilingual Docs Sync:** User-facing changes in syntax, stdlib, CLI, diagnostics, roadmap, or release notes must stay synchronized between English (`README.md`, `CHANGELOG.md`, `docs/*.md`) and Indonesian (`README_ID.md`, `CHANGELOG_ID.md`, `docs/*_ID.md`).
2. **`SKILL.md` Cap:** Always keep `SKILL.md` concise and strictly `<= 400` lines (enforced by CI).
3. **Typography:** Avoid Unicode em dashes (`U+2014`) in new or edited markdown, comments, and prose; use commas, colons, parentheses, or ASCII hyphens instead.
4. **Strict Factual Reporting:** Only report test counts, pass/fail statuses, benchmark numbers, binary byte sizes, commit hashes, and file symbols directly observed from tool outputs after the final edit. Never estimate, extrapolate, or modify historical baseline numbers without re-measuring.
