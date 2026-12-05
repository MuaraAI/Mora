<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../assets/brand/mora-wordmark-dark.svg" />
    <source media="(prefers-color-scheme: light)" srcset="../assets/brand/mora-wordmark-light.svg" />
    <img src="../assets/brand/mora-wordmark-light.svg" alt="Mora Wordmark" height="36" />
  </picture>
</p>

# Pusat Dokumentasi Mora

> Bahasa: [English](README.md) | **Bahasa Indonesia**

Selamat datang di dokumentasi teknis lengkap **Mora (`.mr`)**, bahasa pemrograman AI-first dari **MuaraAI** (`v0.4.0`, Apache-2.0).

---

## Jalur Baca Berdasarkan Peran

| Peran | Jalur Mulai yang Disarankan |
| --- | --- |
| **Developer Baru** | [Memulai Cepat](getting-started_ID.md) -> [Panduan Bahasa](language-guide_ID.md) -> [CLI, Diagnostik & LSP](cli-and-diagnostics_ID.md) |
| **Pembuat AI Agent & RAG** | [AI Agent & Stdlib](agents-and-stdlib_ID.md) -> [Panduan Bahasa](language-guide_ID.md) -> [Benchmark](benchmarks_ID.md) |
| **Engineer ML, Transformer & GGUF** | [Tensor, Transformer & Autograd](tensors-and-autograd_ID.md) -> [Native AOT, VM & C FFI](native-aot-and-vm_ID.md) |
| **Engineer Sistem / C / Python Interop** | [Native AOT, VM & C FFI](native-aot-and-vm_ID.md) -> [Benchmark](benchmarks_ID.md) -> [Cakupan & Roadmap](roadmap_ID.md) |
| **Pengguna Editor & IDE** | [Integrasi Editor](../editors/README_ID.md) -> [CLI, Diagnostik & LSP](cli-and-diagnostics_ID.md) |
| **AI Coding Agent / Tooling LLM** | [`SKILL.md`](../SKILL.md) (spesifikasi 1 file), [`skills/mora/SKILL.md`](../skills/mora/SKILL.md) (5 skill modular), & [`llms.txt`](../llms.txt) |

---

## Indeks Lengkap Panduan (`docs/`)

| Panduan | Bahasa Indonesia | English | Cakupan Topik |
| --- | --- | --- | --- |
| **Pusat Dokumentasi** | [README_ID.md](README_ID.md) | [README.md](README.md) | Peta navigasi & jalur baca |
| **Memulai Cepat** | [getting-started_ID.md](getting-started_ID.md) | [getting-started.md](getting-started.md) | Build dari source, tur 5 menit check/run/test/build/native, setup `.env` |
| **Panduan Bahasa** | [language-guide_ID.md](language-guide_ID.md) | [language-guide.md](language-guide.md) | Sintaks `{ }`, `import` + `mora.toml`, `schema`/`enum`/`impl`/`Option`/`Result`/`match`/`?`, CoW `let`/`var`, `map`/`chan`, `test`, `fmt` |
| **Tensor, Transformer & Autograd** | [tensors-and-autograd_ID.md](tensors-and-autograd_ID.md) | [tensors-and-autograd.md](tensors-and-autograd.md) | Shape literal/aljabar simbolik/`?N`, `@` & broadcasting, aktivasi/loss, 7 op Transformer, `autograd.*`, GGUF |
| **AI Agent & Stdlib** | [agents-and-stdlib_ID.md](agents-and-stdlib_ID.md) | [agents-and-stdlib.md](agents-and-stdlib.md) | `llm.ask`/`chat`/`stream`/`embed`, `mcp.*`, `db.*`, `http.request`/`sse`/`serve`, `toml.parse`, `chan[T]`/`select`, `proc.*`, `unix.*`, `os.*`, `fs.*`, `py.*` |
| **Native AOT, VM & C FFI** | [native-aot-and-vm_ID.md](native-aot-and-vm_ID.md) | [native-aot-and-vm.md](native-aot-and-vm.md) | Matriks backend (`E0501`), Mora IR, `--hybrid` offload, Arena Planner, `--vm`, `--native`/`--shared`, `extern fn`, GGUF C99, `morac` |
| **CLI, Diagnostik & LSP** | [cli-and-diagnostics_ID.md](cli-and-diagnostics_ID.md) | [cli-and-diagnostics.md](cli-and-diagnostics.md) | Semua subperintah/flag (`pkg`/`publish`/`--hybrid`), env var, tabel kode `E0101`-`E0501`, `--json`, LSP 3.17 |
| **Benchmark & Metodologi** | [benchmarks_ID.md](benchmarks_ID.md) | [benchmarks.md](benchmarks.md) | Suite 1 AI Agent, Suite 2 Compute Native, dan Suite 3 MCP Server |
| **Cakupan & Roadmap** | [roadmap_ID.md](roadmap_ID.md) | [roadmap.md](roadmap.md) | Fase 1-4 selesai, ekosistem Fase 5 (`v0.4.0`) & method `impl`, cakupan jujur, dan peningkatan berikutnya |

---

## Dokumen Pendamping Repository

- [Ikhtisar Proyek (`README_ID.md`)](../README_ID.md) ([English](../README.md))
- [Pusat Integrasi Editor (`editors/README_ID.md`)](../editors/README_ID.md) ([English](../editors/README.md))
- [Sistem Desain Visual (`DESIGN_ID.md`)](../DESIGN_ID.md) ([English](../DESIGN.md))
- [Suite Benchmark AI Agent (`examples/compare/README_ID.md`)](../examples/compare/README_ID.md) ([English](../examples/compare/README.md))
- [Suite Benchmark Compute (`examples/compare/compute/README_ID.md`)](../examples/compare/compute/README_ID.md) ([English](../examples/compare/compute/README.md))
- [Suite Benchmark AI Second Brain MCP (`examples/compare/mcp/README_ID.md`)](../examples/compare/mcp/README_ID.md) ([English](../examples/compare/mcp/README.md))
- [Tugas Evaluasi AI Agent (`evals/tasks_ID.md`)](../evals/tasks_ID.md) ([English](../evals/tasks.md))
- **Referensi Agent & Indeks Mesin (Khusus Bahasa Inggris):** [`SKILL.md`](../SKILL.md), [`skills/mora/SKILL.md`](../skills/mora/SKILL.md), [`llms.txt`](../llms.txt)
- **Lisensi & Tata Kelola:** [`LICENSE`](../LICENSE), [`NOTICE`](../NOTICE), [`TRADEMARK.md`](../TRADEMARK.md), [`CONTRIBUTING.md`](../CONTRIBUTING.md), [`CODE_OF_CONDUCT_ID.md`](../CODE_OF_CONDUCT_ID.md), [`SECURITY_ID.md`](../SECURITY_ID.md), [`CHANGELOG_ID.md`](../CHANGELOG_ID.md)
