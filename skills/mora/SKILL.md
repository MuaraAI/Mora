---
name: mora
description: Use when working with the Mora (.mr) programming language or routing between writing Mora programs, building LLM agents and HTTP services, compiling native/GGUF binaries, or developing the Mora Rust compiler.
license: Apache-2.0
---

# Mora (`.mr`) Agent Skill Router

**Mora** is an open-source (**Apache-2.0**) AI-first programming language by **MuaraAI** uniting compile-time tensor shape checking, structured LLM/agent primitives, local quantized **GGUF** loading/checkpointing, a Bytecode VM (`--vm`), and a multi-core Auto-SIMD C99 native compiler (`--native`).

## Choose a Sub-Skill by Task

| Your Task | Skill | When to Load |
| --- | --- | --- |
| Write `.mr` code, `import` modules, tests, LSP, tensors & autograd | `mora-lang` | `{ }` syntax, `f32[Batch, D]` / `?N` shape rules, `test "..."`, `assert*`, `mora test`, `mora lsp`, `editors/`, `E0301`–`E0305`, Transformer ops, `autograd.*` |
| Build AI agents, RAG, HTTP APIs, MCP, SQLite & Python | `mora-agents` | `schema` + `llm.ask`/`llm.stream`, `mcp.*`, `db.*`, `topk`/`cosine_sim`, `spawn`/`join`, `http.serve`, `str.*`, `fs.*`, `env`, `py.*` |
| Run `--vm`, compile `--native`/`--shared`, C FFI & local GGUF | `mora-native` | `mora ir`, arena memory, `extern fn`, `--link`, `MORA_NUM_THREADS`, `gguf.load`/`meta`/`save`/`set_meta`, `E0501` boundaries |
| Develop compiler, VM, LSP, or C99 backend (`src/*.rs`) | `mora-compiler` | 28-module Rust compiler architecture (`db.rs`, `mcp.rs`), `lsp.rs`, `mora test`, vertical op/builtin checklist, error codes `E01xx`–`E05xx`, `arena_planner` |

## Repository Reference Map

- **Full Documentation Hub (`docs/`):** `docs/README.md` (English + Indonesian `*_ID.md` mirrors for every public guide)
- **Single-File Quick Reference:** `SKILL.md` (at repo root, under 240 lines, English-only)
- **Documentation & Error Code Index:** `llms.txt`
- **Multi-Editor Integrations (`vscode`, `antigravity`, `zed`, `fluxcode`, `neovim`, `helix`, `sublime`, `emacs`):** `editors/README.md` (`mora lsp`)
- **CLI Guide & Measured Benchmarks:** `README.md`, `examples/compare/README.md`, `examples/compare/compute/README.md`
- **Licensing & Governance:** `LICENSE` (Apache-2.0), `NOTICE`, `TRADEMARK.md`, `CONTRIBUTING.md`

## Install Skills into Your AI Agent

```bash
# Install all 5 Mora skills together
npx skills add MuaraAI/Mora

# Or install only what is needed to build Mora apps & AI agents
npx skills add MuaraAI/Mora --skill mora-lang --skill mora-agents

# Or install for native compute & GGUF workflows
npx skills add MuaraAI/Mora --skill mora-lang --skill mora-native

# Or install for Mora Core Team compiler contributors
npx skills add MuaraAI/Mora --skill mora-compiler
```

## Repository Contribution Policy

Source code contributions to the official `MuaraAI/Mora` repository follow `CONTRIBUTING.md`: commits to official source files are restricted to **MuaraAI** Core Team members; community developers are welcome to open issues, discuss designs, or fork under Apache License 2.0 and `TRADEMARK.md`.
