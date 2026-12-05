---
name: mora
description: Use when working with the Mora (.mr) programming language or routing between writing Mora programs, building LLM agents and HTTP services, compiling native/GGUF binaries, or developing the Mora Rust compiler.
license: Apache-2.0
---

# Mora (`.mr`) Agent Skill Router

**Mora** is an open-source (**Apache-2.0**) AI-first programming language by **MuaraAI** (`v0.4.0`) uniting compile-time tensor shape checking, `impl` blocks & methods on `schema`/`enum`, algebraic sum types (`enum`/`Option`/`Result`/`match`/`?`), structured LLM/agent & daemon orchestration primitives (`llm.chat`, `chan`/`select`, `proc.spawn`, `unix.*`, `http.request`/`sse`), local quantized **GGUF** loading/checkpointing, a Bytecode VM (`--vm`), hybrid offload (`--hybrid`), a cross-platform multi-core Auto-SIMD/GPU C99 native compiler (`--native`, POSIX `pthread` & Win32 `_beginthreadex`), and the self-hosting `morac` compiler (`compiler/`).

## Choose a Sub-Skill by Task

| Your Task | Skill | When to Load |
| --- | --- | --- |
| Write `.mr` code, `import` packages, tests, LSP, tensors & autograd | `mora-lang` | `{ }` syntax, `impl`/`self`/`var self`/`Self`, `enum`/`Option`/`Result`/`match`/`?`, `map[K, V]`, `0o`/`0x` literals, symbolic dim arithmetic (`D * 4`, `(H * Dh) / H`), `f32[Batch, D]` / `?N` shape rules, `test "..."`, `mora init --template`, `mora.toml`/`mora.lock` + `mora publish`, `mora lsp`, `E0301`-`E0305`, Transformer ops, `autograd.*` |
| Build AI agents, daemons, RAG, HTTP/SSE, MCP, SQLite & Python | `mora-agents` | `schema` + `llm.ask`/`llm.chat`/`llm.stream`, `chan[T]`/`select`, `proc.spawn`/`ChildProc`, `unix.*`, `os.{args, exit, pid, chmod, signal_chan}`, `http.request`/`sse`/`serve`, `toml.parse`, `mcp.*`, `db.*`, `str.*`, `fs.*`, `env`, `py.*` |
| Run `--vm`, `--hybrid`, compile `--native`/`--shared`, C FFI & local GGUF | `mora-native` | `mora ir`, `--hybrid` offload, native C99 support (`str.*`, `list`, `map`, `enum`, `Option`/`Result`/`match`/`?`, `fs.*`, `os.*`, `proc.run`, `io.*`), arena memory, `extern fn`, `--link`, `MORA_NUM_THREADS`, `gguf.*`, `E0501` boundaries, self-hosting `morac` (`compiler/`) |
| Develop compiler, VM, LSP, bundler, or C99 backend (`src/*.rs`) | `mora-compiler` | Modular Rust compiler (`src/checker/`, `src/interpreter/`, `src/bundler/`, `src/codegen_native/`, `src/lsp/`, `bin/mora_rt.rs`, `hybrid.rs`, `manifest.rs`, `gpu.rs`) + 13-module `compiler/` `morac`, vertical checklist, `E01xx`-`E05xx` (`E0409` DB, `E0410` MCP), `arena_planner` |

## Repository Reference Map

- **Full Documentation Hub (`docs/`):** `docs/README.md` (English + Indonesian `*_ID.md` mirrors for every public guide)
- **Single-File Quick Reference:** `SKILL.md` (at repo root, strictly `<= 400` lines, English-only)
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
