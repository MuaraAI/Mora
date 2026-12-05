<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../assets/brand/mora-wordmark-dark.svg" />
    <source media="(prefers-color-scheme: light)" srcset="../assets/brand/mora-wordmark-light.svg" />
    <img src="../assets/brand/mora-wordmark-light.svg" alt="Mora Wordmark" height="36" />
  </picture>
</p>

# Mora Documentation Hub

> Language: **English** | [Bahasa Indonesia](README_ID.md)

Welcome to the complete technical documentation for **Mora (`.mr`)**, the AI-first programming language by **MuaraAI** (`v0.4.0`, Apache-2.0).

---

## Reading Paths by Role

| Role | Recommended Starting Path |
| --- | --- |
| **First-Time Developer** | [Getting Started](getting-started.md) -> [Language Guide](language-guide.md) -> [CLI, Diagnostics & LSP](cli-and-diagnostics.md) |
| **AI Agent & RAG Builder** | [AI Agents & Stdlib](agents-and-stdlib.md) -> [Language Guide](language-guide.md) -> [Benchmarks](benchmarks.md) |
| **ML, Transformer & GGUF Engineer** | [Tensors, Transformer & Autograd](tensors-and-autograd.md) -> [Native AOT, VM & C FFI](native-aot-and-vm.md) |
| **Systems / C / Python Interop** | [Native AOT, VM & C FFI](native-aot-and-vm.md) -> [Benchmarks](benchmarks.md) -> [Scope & Roadmap](roadmap.md) |
| **Editor & IDE User** | [Editor Integrations](../editors/README.md) -> [CLI, Diagnostics & LSP](cli-and-diagnostics.md) |
| **AI Coding Agent / LLM Tooling** | [`SKILL.md`](../SKILL.md) (one-file spec) & [`skills/mora/SKILL.md`](../skills/mora/SKILL.md) (5-skill modular router) & [`llms.txt`](../llms.txt) |

---

## Complete Guide Index (`docs/`)

| Guide | English | Bahasa Indonesia | Topics Covered |
| --- | --- | --- | --- |
| **Documentation Hub** | [README.md](README.md) | [README_ID.md](README_ID.md) | Navigation map and reading paths |
| **Getting Started** | [getting-started.md](getting-started.md) | [getting-started_ID.md](getting-started_ID.md) | Building `mora` from source, first check/run/test/build/native workflow, `.env` loading |
| **Language Guide** | [language-guide.md](language-guide.md) | [language-guide_ID.md](language-guide_ID.md) | `{ }` syntax, `import` + `mora.toml`, `schema`/`enum`/`impl`/`Option`/`Result`/`match`/`?`, CoW `let`/`var`, `map`/`chan`, `test`, `fmt` |
| **Tensors, Transformer & Autograd** | [tensors-and-autograd.md](tensors-and-autograd.md) | [tensors-and-autograd_ID.md](tensors-and-autograd_ID.md) | Literal/symbolic arithmetic/`?N` shapes, `@` & broadcasting, activations/losses, 7 Transformer ops, `autograd.*`, GGUF |
| **AI Agents & Stdlib** | [agents-and-stdlib.md](agents-and-stdlib.md) | [agents-and-stdlib_ID.md](agents-and-stdlib_ID.md) | `llm.ask`/`chat`/`stream`/`embed`, `mcp.*`, `db.*`, `http.request`/`sse`/`serve`, `toml.parse`, `chan[T]`/`select`, `proc.*`, `unix.*`, `os.*`, `fs.*`, `py.*` |
| **Native AOT, VM & C FFI** | [native-aot-and-vm.md](native-aot-and-vm.md) | [native-aot-and-vm_ID.md](native-aot-and-vm_ID.md) | Backend compatibility (`E0501`), Mora IR, `--hybrid` offload, Arena Planner, `--vm`, `--native`/`--shared`, `extern fn`, GGUF C99, self-hosting `morac` |
| **CLI, Diagnostics & LSP** | [cli-and-diagnostics.md](cli-and-diagnostics.md) | [cli-and-diagnostics_ID.md](cli-and-diagnostics_ID.md) | All subcommands/flags (`pkg`/`publish`/`--hybrid`), env vars, `E0101`-`E0501`, `--json`, LSP 3.17 |
| **Benchmarks & Methodology** | [benchmarks.md](benchmarks.md) | [benchmarks_ID.md](benchmarks_ID.md) | Suite 1 AI Agent, Suite 2 Native Compute, and Suite 3 MCP Server reports |
| **Scope & Roadmap** | [roadmap.md](roadmap.md) | [roadmap_ID.md](roadmap_ID.md) | Phase 1-4 complete, Phase 5 (`v0.4.0`) ecosystem & `impl` methods, honest scope, and next upgrades |

---

## Companion Repository Documents

- [Project Overview (`README.md`)](../README.md) ([Bahasa Indonesia](../README_ID.md))
- [Editor Integrations Hub (`editors/README.md`)](../editors/README.md) ([Bahasa Indonesia](../editors/README_ID.md))
- [Brand & Visual Design System (`DESIGN.md`)](../DESIGN.md) ([Bahasa Indonesia](../DESIGN_ID.md))
- [AI Agent Benchmark Suite (`examples/compare/README.md`)](../examples/compare/README.md) ([Bahasa Indonesia](../examples/compare/README_ID.md))
- [Compute Benchmark Suite (`examples/compare/compute/README.md`)](../examples/compare/compute/README.md) ([Bahasa Indonesia](../examples/compare/compute/README_ID.md))
- [AI Second Brain MCP Benchmark Suite (`examples/compare/mcp/README.md`)](../examples/compare/mcp/README.md) ([Bahasa Indonesia](../examples/compare/mcp/README_ID.md))
- [AI Agent Evaluation Tasks (`evals/tasks.md`)](../evals/tasks.md) ([Bahasa Indonesia](../evals/tasks_ID.md))
- **English-only Agent & Machine Indexes:** [`SKILL.md`](../SKILL.md), [`skills/mora/SKILL.md`](../skills/mora/SKILL.md), [`llms.txt`](../llms.txt)
- **Licensing & Governance:** [`LICENSE`](../LICENSE), [`NOTICE`](../NOTICE), [`TRADEMARK.md`](../TRADEMARK.md), [`CONTRIBUTING.md`](../CONTRIBUTING.md), [`CODE_OF_CONDUCT.md`](../CODE_OF_CONDUCT.md), [`SECURITY.md`](../SECURITY.md), [`CHANGELOG.md`](../CHANGELOG.md)
