---
name: mora
description: Use when working with the Mora (.mr) programming language or routing between writing Mora programs, building LLM agents and HTTP services, compiling native/GGUF binaries, or developing the Mora Rust compiler.
license: Apache-2.0
---

# Mora (`.mr`) Agent Skill Router

**Mora** is an open-source (**Apache-2.0**) AI-first systems programming language by **MuaraAI** (`v0.5`) uniting compile-time tensor shape checking, parametric generics & `trait`s, `impl` blocks & methods on `schema`/`enum`, algebraic sum types (`enum`/`Option`/`Result`/`match`/`?`), binary `Bytes`/bitwise/`defer`, structured LLM/agent & daemon orchestration primitives (`llm.chat`, `chan`/`Mutex`/`select`, `proc.spawn`, `unix.*`, `net.*`, `ws.*`, `term.*`, `pty.*`, `fs.watch`, `http.request_ex`/`sse`/`sse_response`), extended crypto (`argon2id`, `p256`, `aes_gcm`/`cbc`), AI/systems bridge (`sys.hardware`, `fs.mmap`, `safetensors.*`, `tok.*`), local quantized **GGUF**, C-ABI FFI & `--staticlib` (`ffi.dlopen`, `bytes_ptr`), a Bytecode VM (`--vm`), hybrid offload (`--hybrid`), `mora-fast`, a cross-platform multi-core Auto-SIMD/GPU C99 & direct PE64 native compiler (`--native`, `--x64`), and the self-hosting `morac` compiler (`compiler/`).

## Choose a Sub-Skill by Task

| Your Task | Skill | When to Load |
| --- | --- | --- |
| Write `.mr` code, generics/traits, `Bytes`, packages, tests, tensors | `mora-lang` | `{ }` syntax, `trait`, `impl Trait for Type`, generics `[T: Trait]`, `impl`/`self`/`var self`/`Self`, `enum`/`Option`/`Result`/`match`/`?`, `Bytes`, bitwise, `defer`, `regex.*`, `yaml.parse`, `gzip`/`zip`, `f32[Batch, D]` / `?N` shape rules, `mora watch`/`doctor`/`size`, `autograd.*` |
| Build AI agents, daemons, networking, TUI/PTY, crypto & RAG | `mora-agents` | `llm.ask`/`chat`/`stream`, `chan[T]`/`Mutex[T]`/`select`, `proc.spawn`, `unix.*`, `net.*`, `ws.*`, `term.*`, `pty.*`, `fs.{watch, walk_parallel, mmap}`, `http.{request_ex, sse, serve, sse_response}`, `crypto.*`, `sys.hardware`, `safetensors.*`, `tok.*`, `mcp.*`, `db.*`, `py.*` |
| Run `--vm`, `--native`, `--staticlib`, `--x64`, C FFI & GGUF | `mora-native` | `mora ir`, `mora-fast`, `~/.mora/store`, `--staticlib` (`.a` + `.h`), `--gui`, `--timings`, `ffi.{dlopen, dlsym, bytes_ptr, callback}`, `examples/packages/`, `MORA_NUM_THREADS`, `gguf.*`, `E0501` boundaries, `morac` |
| Develop compiler, VM, LSP, bundler, or C99 backend (`src/*.rs`) | `mora-compiler` | Modular Rust compiler (`src/monomorph.rs`, `src/checker/`, `src/interpreter/`, `src/bundler/`, `src/codegen_native/`, `src/ir/`, `src/lsp/`, `fast/`), C99 runtime include order & Cross-OS rules, 6-command verification suite |

## Repository Reference Map

- **Agent Engineering Guide & Onboarding CTAs:** `AGENT.md`
- **Full Documentation Hub & Roadmap (`docs/`):** `docs/README.md`, `docs/roadmap.md` (`*_ID.md` Indonesian mirrors)
- **AI Agent Evaluation Tasks (`evals/`):** `evals/tasks.md` (`evals/tasks_ID.md`)
- **Single-File Quick Reference:** `SKILL.md` (at repo root, strictly `<= 400` lines, English-only)
- **Official C-FFI & Wire-Protocol Starter Packages:** `examples/packages/` (`redis`, `postgres`, `treesitter`, `ghostty_vt`, `whisper`, `ffmpeg`)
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
