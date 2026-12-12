# morac support matrix (P0)

Published support matrix for the self-hosted compiler. Status is per target
and capability: **pass** means an executable check ran on that target,
**unsupported** means the compiler fails closed with a named error, and
**untested** means there is no artifact or evidence yet. Do not read
"untested" as working.

Evidence is produced by `scripts/bootstrap-morac.sh` (seed pinned to Mora
v0.5.0, sha256 `e5441891…`), `scripts/morac-corpus.sh`, and
`tests/morac_parity.rs`. `docs/native-compiler-defaults.md` records which
compiler each target defaults to and how to roll back.

Links in cells name the case that proves the status. Last refreshed at the
merge of the `assert_ne` P0 feature; CI reruns the bootstrap and corpus on
every `compiler/**` change.

## Targets

| Target | Artifact | State |
|---|---|---|
| Linux x86_64 (GNU) | `morac` + `mora-native-default` inside the release archive, `.deb`, and pacman package (preview archive also published) | **Default** for packaged releases since the P0 promotion; source builds stay `rust` |
| macOS arm64 | Built inside CI only | Bootstrap evidence, not packaged |
| Windows x64 | None | No morac pipeline |

The packaged default applies only when the release job's pinned-seed preview
build succeeds; otherwise the package ships without the marker and stays on
the Rust default. `MORA_NATIVE_COMPILER=rust` is the immediate rollback.

## Capabilities

| Capability | morac Linux x86_64 | morac macOS arm64 | Windows x64 | Rust `--native` reference |
|---|---|---|---|---|
| Core language: `schema`, `enum`, `trait`, generics, `impl`, `match`, `Option`/`Result`/`?`, `map`, `defer`, `Bytes` | pass ([corpus](../compiler/corpus/pass/types.mr), [v05](../compiler/tests/v05_core_parity.mr)) | pass (bootstrap CI) | untested | pass (builds the compiler itself) |
| Tensors, shape checks, `@`, activations | pass ([corpus](../compiler/corpus/pass/tensors.mr)) | pass (bootstrap CI) | untested | pass (fixture runs) |
| Autograd (`track`/`backward`/`grad`) | pass ([corpus](../compiler/corpus/pass/autograd.mr)) | pass (bootstrap CI) | untested | pass (fixture runs) |
| `json`, `bytes`, `crypto`, `time`, `f64`, `math`, `fs` | pass ([corpus](../compiler/corpus/pass/stdlib.mr)) | pass (bootstrap CI) | untested | pass (repo tests) |
| Relative imports | pass ([corpus](../compiler/corpus/pass/imports/main.mr)) | pass (bootstrap CI) | untested | pass |
| GGUF load | pass (fixture imports a serving artifact) | pass (bootstrap CI) | untested | pass |
| GGUF save / `set_meta` (checkpoint) | pass (fixture writes checkpoints and export) | pass (bootstrap CI) | untested | unsupported (`E0501`, interpreter-only) |
| Training fixture: train, resume, export, fresh generate | pass ([README](../examples/compare/training/README.md)) | pass (bootstrap CI) | untested | pass |
| `assert_ne` (`.mr`-only builtin) | pass ([corpus](../compiler/corpus/pass/assert_ne.mr)) | pass (bootstrap CI) | untested | unsupported (`E0307`, by design) |
| `http.get` / `http.post` | pass (local server, redirect, chunked, 404, HTTPS) | compile-only (bootstrap corpus check) | untested | unsupported (`E0501`) |
| `extern fn`, `--link`, `--shared`, `--staticlib` | pass ([v05](../compiler/tests/v05_core_parity.mr), preview smoke) | pass (bootstrap CI) | untested | pass |
| `check`, `build`, `emit-c`, `test`, `fmt`, `version`, `doctor` | pass (bootstrap + corpus) | pass (bootstrap CI) | untested | pass |
| `http.serve`, `net.*`, `ws.*` | unsupported ([corpus](../compiler/corpus/unsupported/http_serve.mr)) | unsupported (bootstrap corpus) | untested | unsupported (`E0501`) |
| `spawn`, `chan`, `select` | unsupported ([corpus](../compiler/corpus/unsupported/spawn_statement.mr)) | unsupported (bootstrap corpus) | untested | pass |
| `db.*`, `mcp.*`, `llm.*`, `py.*` | unsupported (checker) | unsupported (checker) | untested | unsupported (`E0501`) |
| `--target`, `--emit-header`, `run`, bundle output | unsupported (`unknown flag`) | unsupported | untested | pass |

## Reproduce

```sh
# Linux preview target, self-built compiler
STAGE0_MORA=/path/to/mora-0.5.0 ./scripts/bootstrap-morac.sh
./scripts/morac-corpus.sh /tmp/morac-bootstrap/morac_s3

# Rust reference rejects the .mr-only builtin
cargo test --test morac_parity rust_reference_rejects_morac_only_assert_ne
```

Update a cell only together with the case that proves it; leave a target
`untested` until its artifact actually runs.
