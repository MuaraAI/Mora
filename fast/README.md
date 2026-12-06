# mora-fast

Zero-dependency pure-Rust (`std` only, 0 external crates) Mora compiler, content-addressed build store (`~/.mora/store`), and direct Windows x86-64 PE64 machine-code backend (`--x64`).

Shares Mora's real compiler modules (`lexer`, `parser`, `checker`, `ir`, `arena_planner`, `gpu`, `codegen_native`, `codegen_x64`, `module_loader`, `store`) with pure local `.mr` includes only (no `mora.toml`, `mora.lock`, or registry lookups).

## Build

```powershell
cargo build --release --manifest-path fast/Cargo.toml
```

Produces a `1.87 MiB` standalone `mora-fast.exe` with zero Cargo dependencies.

## Usage

```powershell
# Pure-include type and shape check
mora-fast check examples/impl_methods.mr

# Direct x86-64 Windows PE64 build (no GCC, no MSVC, no LLVM)
mora-fast build tests/flow.mr --x64 -o build/flow_x64.exe

# Native C99 build backed by ~/.mora/store (cached runtime, external .c objects, and binaries)
mora-fast build examples/counter.mr --portable --link platform/windows/win32.c --link=-luser32 --link=-lgdi32 --link=-mwindows -o build/WeaveUICounter.exe

# In-process watch with exponential backoff (20..250 ms)
mora-fast watch examples/counter.mr

# Inspect, SHA-256 verify, or prune ~/.mora/store
mora-fast store status
mora-fast store verify
mora-fast store gc

# In-process microbenchmark
mora-fast bench examples/linear_relu.mr --iters 2000
```

## Measured Benchmarks (Windows x64, `--release`)

All numbers below were measured on Windows x64 (`Instant::now()`, ~100 ns QPC tick granularity) using `mora-fast bench` (2,000 iterations for Mora examples, 500 iterations for multi-file WeaveUI targets).

### Sub-microsecond (nanosecond) operations

| Target | Operation | Median | p95 |
|---|---|---:|---:|
| `examples/linear_relu.mr` (355 B) | `wyhash64` content-key | `100 ns` | `200 ns` |
| `examples/linear_relu.mr` (355 B) | In-memory cache hit (`wy128` + `FastMap`) | `300 ns` | `400 ns` |
| `examples/linear_relu.mr` (355 B) | 8-byte SoA compact lexer (0 heap allocs) | `500 ns` | `800 ns` |
| `examples/impl_methods.mr` (1,022 B) | `wyhash64` content-key | `300 ns` | `400 ns` |
| `examples/impl_methods.mr` (1,022 B) | In-memory cache hit (`wy128` + `FastMap`) | `600 ns` | `700 ns` |
| Minimal 80 B `.mr` (`add` + `print`) | Full AST lexer | `700 ns` | `1.3 us` |

### Frontend and Direct x86-64 PE64 vs GCC

| Target | Metric | Before (GCC / stock) | After (`mora-fast`) | Speedup |
|---|---|---:|---:|---:|
| `WeaveUI/tests/flow.mr` (2 files, 3.6 KB) | Cold `.mr -> .exe` CLI (no-cache) | `1,733.57 ms` (`150 KiB`) | `1.61 ms` (`8 KiB`, `--x64`) | `1,076x` |
| `WeaveUI/tests/flow.mr` | Direct x64 PE64 emit (in-process) | `354.8 us` (C99 emit + GCC) | `22.5 us` | `15.8x` emit |
| `WeaveUI/tests/flow.mr` | Full cold `.mr -> .exe` (in-process) | `~1.73 s` | `338.4 us` | `~5,120x` |
| `WeaveUI/tests/flow.mr` | `lex + parse + check` (in-memory) | `271.5 us` | `141.8 us` | `1.91x` |
| `WeaveUI/examples/counter.mr` + `win32.c` | Warm no-op store hit | `1,348 ms` | `1.10 ms` | `~1,225x` |
| `WeaveUI/examples/counter.mr` + `win32.c` | Cross-worktree store restore | `1,348 ms` | `3.37 ms` | `~400x` |
| `examples/impl_methods.mr` (1,022 B) | `pure-load + check` from disk | `N/A` | `94.7 us` | `< 0.1 ms` |

## Current `--x64` Scope

`--x64` emits standalone Windows x86-64 console PE64 binaries for the scalar/struct subset (`i64`, `f32` SSE2, `bool`, `str`, nested `schema`, `impl` + `var self`, recursion, control flow, `print`, `os.exit`) with a 256 KiB bump arena in `R15`. Programs that link external C files (`win32.c`), lists, maps, tensors, or HTTP use the default cached C99 + `~/.mora/store` path.
