# CLI Reference, Diagnostics & LSP 3.17

> Language: **English** | [Bahasa Indonesia](cli-and-diagnostics_ID.md)

Every Mora compiler, bundler, AOT backend, package manager, formatter, test runner, and language server feature ships inside one `mora` binary (`v0.4.0`; `v0.3.0` baseline measured `5,465,056 B` release build), alongside optional standalone bundle stub `mora-rt` (`4,343,392 B` full with TLS + SQLite, or `1,678,256 B` slim `--no-default-features`, `~1.60 MiB`).

---

## 1. CLI Subcommands & Flags

Defined in [`src/cli.rs`](../src/cli.rs):

| Command | Synopsis | Behavior |
| --- | --- | --- |
| **`mora check`** | `mora check [file.mr] [--json]` | Parses, resolves transitive `import`s + `mora.toml` packages, and checks types + tensor shapes without running code (defaults to `[package] entry` in `mora.toml`). Exit `0` (`OK: <file>`) or `1`. |
| **`mora run`** | `mora run [file.mr] [--trace] [--vm] [--hybrid] [--json] [-- <args...>]` | Type/shape checks then executes in Interpreter (default, using `mora.toml` entry if omitted), `--hybrid` C99 tensor offload, or register Bytecode VM (`--vm`). Trailing `<args...>` are forwarded to `os.args()`. |
| **`mora build`** | `mora build [file.mr] -o <out> [--slim] [--hybrid] [--runtime <bin>] [--native] [--emit-c] [--shared] [--target <android-triple>] [--freestanding] [--portable] [--emit-header <h>] [--link <item>...] [--gpu [auto\|vulkan\|cuda\|metal\|none]] [--emit-gpu <path>] [--json]` | Bundles binary AST (`MORA_BUNDLE_V02!`) with `mora-rt-slim` (`--slim`), `mora-rt`, or `mora` (with optional `--hybrid` tensor worker), or lowers to Mora IR + GPU fusion (`--gpu`) + Arena Planner + C99/CUDA/Metal (`--native`, `--emit-c`, `--shared`, `--target` Android shared libraries via the NDK, `--freestanding` bare-metal C99 `-ffreestanding -nostdlib`, `--emit-gpu`). |
| **`mora ir`** | `mora ir [file.mr] [--gpu [auto\|vulkan\|cuda\|metal\|none]] [--json]` | Prints lowered Mora IR functions plus `GPU_MATMUL_FUSED` (when `--gpu`), `ARENA_MARK`, `PROMOTE_TO_CALLER`, and `ARENA_RESET` annotations. |
| **`mora init`** | `mora init [dir] [--name <pkg>] [--template <default\|agent\|mcp\|daemon\|tensor>] [--json]` | Scaffolds a new Mora project (`mora.toml` + starter `src/main.mr`, defaulting to `--template default`). |
| **`mora pkg`** | `mora pkg <list\|check\|add\|lock\|publish> ...` | Manages `mora.toml` `path`/`git`/`version` registry dependencies (`add <name> --path <dir> \| --git <url> \| --version <ver> [--registry <url>]`), verifies imports (`check`), writes SHA-256 `mora.lock` (`lock`), and publishes `mora-pkg-v1` bundles (`publish`). |
| **`mora publish`** | `mora publish [--manifest <path>] [--registry <url>] [--token <tok>] [--dry-run] [--no-verify] [--json]` | Verifies the package, packs a deterministic `mora-pkg-v1` tar-like bundle with SHA-256 integrity, and publishes to the registry (`PUT /v1/packages/{name}/{version}`). |
| **`mora fmt`** | `mora fmt <files...> [--check] [--stdout] [--json]` | Formats `.mr` files canonically while preserving comments. `--check` exits `1` if any file needs formatting; `--stdout` prints a single file to `stdout`. |
| **`mora test`** | `mora test [paths...] [--filter <substr>] [--json]` | Discovers `.mr` files (defaults to `.`), isolates and runs `test "..." { ... }` blocks. `--json` prints a JSON test summary to `stdout`. |
| **`mora lsp`** | `mora lsp` | Starts the pure-Rust Language Server Protocol (`LSP 3.17`) server over `stdio`. |

**Bundled executable flags (`mora build <file> -o app`):**
Running `./app` directly consumes leading `--trace` and `--json` via `split_bundled_runtime_args` and forwards remaining program flags/arguments to `os.args()`.

---

## 2. Environment Variables

| Variable | Default | Scope | Description |
| --- | --- | --- | --- |
| `MORA_LLM_API_KEY` | *(none)* | Interpreter | Bearer token for OpenAI-compatible `llm.*` calls (always redacted to `***` under `--trace`) |
| `MORA_LLM_BASE_URL` | `https://api.openai.com/v1` | Interpreter | API base URL for chat & embeddings |
| `MORA_LLM_MODEL` | `gpt-4o-mini` | Interpreter | Default chat model for `llm.ask` |
| `MORA_EMBED_MODEL` | `text-embedding-3-small` | Interpreter | Default embedding model for `llm.embed*` |
| `MORA_LLM_MAX_RETRIES` | `2` (max `5`) | Interpreter | Retry limit on strict `Schema` validation failure |
| `MORA_HTTP_WORKERS` | `1` (max `32`) | Interpreter | Default OS worker threads for `http.serve` / `mcp.serve_http` |
| `MORA_PYTHON_BIN` | `python3` | Interpreter | Python executable used by `py.eval` / `py.call` |
| `MORA_CC` | Auto (`cc`/`cl`/`clang`/`gcc`) | Native AOT | Override C compiler driver used by `--native` and `--shared` |
| `ANDROID_NDK_HOME` / `ANDROID_NDK_ROOT` | Auto-detected from `$ANDROID_SDK_ROOT/ndk` | Native AOT | NDK used by `--target aarch64-linux-android` / `x86_64-linux-android` |
| `ANDROID_API` | `34` | Native AOT | NDK API level for the `--target` clang wrapper |
| `MORA_NUM_THREADS` | Online CPUs (`1..=32`) | Native AOT | Maximum worker threads for multi-core `pthread` / Win32 GEMM |
| `MORA_GPU` | `1` (auto when compiled with `--gpu`) | Native GPU | Set to `0` to disable GPU init and force CPU AVX2/NEON fallback |
| `MORA_GPU_TRACE` | `0` | Native GPU | Set to `1` to log selected Vulkan device and exit dispatch/fallback stats to `stderr` |
| `MORA_GPU_MIN_OPS` | `131072` FLOPs / `65536` elems | Native GPU | Minimum matmul FLOP or elementwise length before offloading to GPU |
| `MORA_RT_BIN` | Sibling `mora-rt-slim` / `mora-rt` | Bundler | Override runtime stub binary path used by `mora build` |
| `MORA_PKG_CACHE` | `~/.mora/pkg/registry` | Package Manager | Override local cache path for registry bundles and git checkouts |
| `MORA_REGISTRY_URL` | `https://mora.muaraai.com` | Package Manager | Base URL for `mora publish` and versioned `mora pkg add` |
| `MORA_REGISTRY_TOKEN` | *(none)* | Package Manager | Bearer token sent when publishing via `mora publish` |
| `MORA_HYBRID` | `1` (under `--hybrid`) | Hybrid Offload | Set to `0` to disable `--hybrid` C99 worker IPC offload at runtime |
| `MORA_HYBRID_TRACE` | `0` | Hybrid Offload | Set to `1` to log `--hybrid` C99 IPC dispatches to `stderr` |

`mora run` and `mora test` automatically load `<file_dir>/.env` and `./.env` without overwriting variables already exported in the caller's shell.

---

## 3. Diagnostic Output (`--json` & Human Rendering)

On any lexer, parser, shape, runtime, or backend error (`src/diagnostic.rs`), `mora` exits non-zero (`1`) and renders diagnostics to `stderr`.

### Human Format

```text
error[E0301]: matmul dimension mismatch: [4, 512] @ [256, 128]
  --> examples/shape_error_demo.mr:5:12
  |
5 |     return x @ w + b
  |            ^^^^^
  help: pastikan inner dimension kiri (512) sama dengan baris kanan (256)
```

### Machine JSON Format (`--json`)

Each diagnostic is emitted as one compact JSON object per line on `stderr` with exact fields:

- `code` (`"E0101"`–`"E0501"`)
- `severity` (`"error"` or `"warning"`)
- `kind` (`"lexer"`, `"syntax"`, `"shape"`, `"type"`, `"runtime"`, `"json"`, `"http"`, `"llm"`, `"python"`, `"autograd"`, `"assertion"`, `"native"`, etc.)
- `message` (`string`)
- `file` (`string`, mapped back to the original imported file via `SourceSegment`)
- `line` (`integer`, 1-based; `0` if non-located)
- `col` (`integer`)
- `end_col` (`integer`)
- `snippet` (`string`)
- `help` (`string | null`)

---

## 4. Complete Error Code Reference (`E0101`–`E0501`)

Exact constants from [`src/diagnostic.rs`](../src/diagnostic.rs):

| Code | Constant | Stage | Meaning & Typical Fix |
| --- | --- | --- | --- |
| `E0101` | `E0101_UNEXPECTED_CHAR` | Lexer | Unexpected character outside string/comment |
| `E0102` | `E0102_UNTERMINATED_STRING` | Lexer | Unclosed `"..."` literal or invalid escape sequence |
| `E0103` | `E0103_INVALID_NUMBER` | Lexer | Malformed `i64` or `f32` numeric literal |
| `E0104` | `E0104_UNTERMINATED_COMMENT` | Lexer | Unclosed `/* ... */` block comment |
| `E0201` | `E0201_SYNTAX_ERROR` | Parser | Unexpected token or invalid statement/delimiter |
| `E0202` | `E0202_EXPECTED_ELEMENT` | Parser | Missing expected expression, block, type, or signature element |
| `E0203` | `E0203_INVALID_ASSIGN_TARGET` | Parser | Left-hand side of assignment is not an assignable variable/index/field |
| `E0204` | `E0204_MODULE_ERROR` | Module Loader | Missing `import` file path, unreadable module, or cyclic import dependency |
| `E0301` | `E0301_MATMUL_SHAPE` | Type/Shape Checker | Incompatible inner dimensions or rank in `@` matrix multiplication |
| `E0302` | `E0302_BROADCAST_SHAPE` | Type/Shape Checker | Incompatible tensor shapes in elementwise `+ - * /`, `mse_loss`, or `cross_entropy` |
| `E0303` | `E0303_SYMBOLIC_DIM_CONFLICT` | Type/Shape Checker | Conflicting symbolic tensor dimensions (call site or distinct symbols in body) |
| `E0304` | `E0304_UNANNOTATED_BOUNDARY` | Type/Shape Checker | Boundary or non-literal tensor (`llm.embed*`, `gguf.load`, non-literal `zeros`/`ones`/`rand`) missing explicit type annotation |
| `E0305` | `E0305_UNBOUND_DIM` | Type/Shape Checker | Bare undefined dimension symbol in body or illegal `?N` usage in `fn` signature |
| `E0306` | `E0306_TYPE_MISMATCH` | Type/Shape Checker | Type mismatch, including unsupported types (`list[T]`/`schema`) in `extern fn` or `--shared` C ABI |
| `E0307` | `E0307_UNDEFINED_SYMBOL` | Type/Shape Checker | Unknown variable, function, schema name, or struct field |
| `E0308` | `E0308_IMMUTABILITY` | Type/Shape Checker | Reassigning or mutating a `let` binding or immutable function parameter |
| `E0309` | `E0309_DUPLICATE_DECL` | Type/Shape Checker | Duplicate `fn`, `schema`, parameter, field, or local declaration |
| `E0310` | `E0310_CONTROL_FLOW` | Type/Shape Checker | `break`/`continue` outside loop, or non-`void` function missing return on a path |
| `E0311` | `E0311_INVALID_CALL` | Type/Shape Checker | Wrong argument count or invalid target/builtin call |
| `E0401` | `E0401_RUNTIME` | Runtime | General runtime, filesystem (`fs.*`), missing `env`, or invalid runtime arg (`e.kind == "runtime"`) |
| `E0402` | `E0402_SHAPE_RUNTIME` | Runtime | Runtime `?N` dimension conflict, `gguf.load` `AssertTensorShape` mismatch, or invalid shape (`e.kind == "shape"`) |
| `E0403` | `E0403_JSON` | Runtime | JSON syntax or schema validation error (`e.kind == "json"`) |
| `E0404` | `E0404_HTTP` | Runtime | Network, DNS, TLS, or HTTP failure (`e.kind == "http"`) |
| `E0405` | `E0405_LLM` | Runtime | Missing `MORA_LLM_API_KEY`, upstream API failure, or schema retries exhausted (`e.kind == "llm"`) |
| `E0406` | `E0406_PYTHON` | Runtime | Python worker subprocess or bridge schema failure (`e.kind == "python"`) |
| `E0407` | `E0407_AUTOGRAD` | Runtime | Autograd tape error (`e.kind == "autograd"`) |
| `E0408` | `E0408_ASSERTION` | Runtime | Failed `assert`, `assert_eq`, or `assert_near` (`e.kind == "assertion"`) |
| `E0409` | `E0409_DB` | Runtime | Embedded SQLite query, constraint, or vector BLOB error (`e.kind == "db"`) |
| `E0410` | `E0410_MCP` | Runtime | MCP stdio / Streamable HTTP JSON-RPC transport error (`e.kind == "mcp"`) |
| `E0501` | `E0501_NATIVE_UNSUPPORTED` | IR Lowering | Interpreter-only feature invoked under `--vm`, `--native`, `--shared`, or `--emit-c` |

---

## 5. Built-In LSP 3.17 Server (`mora lsp`)

`mora lsp` (`src/lsp/`) runs a zero-external-server LSP 3.17 JSON-RPC interface over `stdio` (`Content-Length` framed, 16 MiB cap):

- **`textDocumentSync` (`1` - Full)** with live diagnostics (`E0101`–`E0501`, including open editor buffer overrides across multi-file `import`s)
- **`hoverProvider`:** displays inferred tensor shapes (`f32[Batch, D]`, `f32[?N, 1536]`), functions, schemas, Transformer builtins, and test assertions
- **`definitionProvider`:** jumps across local bindings, imported symbols, `import "./path.mr"`, and `mora.toml` package `import "pkg"` targets
- **`referencesProvider` & `renameProvider` (`prepareProvider`):** finds references and renames shadowing-safe locals or cross-file top-level `fn`/`schema` symbols across workspace `.mr` files and imported packages (rejecting keywords/builtins with JSON-RPC `-32602`)
- **`workspaceSymbolProvider`:** searches `fn`, `extern fn`, `schema`, and `test "..."` symbols across the workspace
- **`codeActionProvider` (`quickfix`):** automatic fixes for `E0301` (`transpose(...)` / matrix dims), `E0302` (elementwise dims / `transpose`), `E0303` (symbolic dimension unification), `E0304` (explicit tensor boundary shape annotations), and `E0308` (`let` -> `var`)
- **`semanticTokensProvider` (`full`):** semantic token stream covering keywords, tensor `Dim` parameters (`Batch`, `?N`), Vermilion `@` highlight, functions, schemas, parameters, locals, fields, strings, numbers, and comments aligned with [`DESIGN.md`](../DESIGN.md)
- **`documentFormattingProvider`:** canonical formatting via `mora fmt`
- **`documentSymbolProvider`:** outlines `fn`, `extern fn`, `schema`, and `test "..."` blocks
- **`completionProvider` (`triggerCharacters: ["."]`):** keywords (`enum`, `match`, `select`), builtins (`argmax`, `l2_norm`, `cosine_sim`, `topk`, `sum`, `mean`, `len`), types (`map`, `Option`, `Result`, `chan`, `ProcResult`, `ChildProc`, `UnixListener`, `UnixStream`), namespace methods (`llm.`, `mcp.`, `db.`, `str.`, `os.`, `proc.`, `unix.`, `time.`, `io.`, `gguf.`, `autograd.`, `http.`, `json.`, `toml.`, `fs.`, `env.`, `py.`), and in-scope symbols

See the [Editor Integrations Hub](../editors/README.md) for pre-packaged setup across VS Code, Antigravity IDE, Zed, FluxCode, Neovim, Helix, Sublime Text, and Emacs.
