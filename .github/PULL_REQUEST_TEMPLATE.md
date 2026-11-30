<!--
  Note per CONTRIBUTING.md: Direct code pull requests to MuaraAI/Mora are restricted
  to official MuaraAI Core Team members. External contributors are welcome to open
  an Issue or Discussion instead.
-->

## Summary

<!-- Describe what this PR changes and why. Link any related Issue numbers. -->

## Core Team Verification Checklist (`CONTRIBUTING.md` & `skills/mora-compiler/SKILL.md`)

- [ ] **SPDX Header:** Any newly created `.rs` file starts with:
  ```rust
  // SPDX-License-Identifier: Apache-2.0
  // Copyright 2026 MuaraAI
  ```
- [ ] **Licensing & Secrets:** Only permissive dependencies (`MIT`/`Apache-2.0`/`BSD`), zero hardcoded secrets or `.env` files.
- [ ] **Build & Tests:** `cargo test` and `cargo build --release` pass locally.
- [ ] **Mora Tooling:** `./target/release/mora fmt --check examples/*.mr examples/tiny_llm/*.mr` and `./target/release/mora test examples/tests_demo.mr` pass.
- [ ] **Backend Parity / `E0501`:** New compute/runtime features work consistently across `run` / `--vm` / `--native` or fail explicitly with `E0501`.
- [ ] **Agent & Bilingual Docs:** `SKILL.md` stays `<= 400` lines (`wc -l SKILL.md`), and any public `.md` updates maintain matching `*.md` (EN) and `*_ID.md` (ID) pairs without unverified benchmark claims.
