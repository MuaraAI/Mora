# Native compiler defaults and rollback (P0)

`MORA_NATIVE_COMPILER` chooses the compiler behind `mora build --native`.
The default stays Rust until a target passes the promotion gate below.
This file records the per-target state, the switch procedure, and the
rollback path. Support status lives in `docs/morac-support-matrix.md`.

## Selection

| Value | Behavior |
|---|---|
| unset, empty, `rust` | Rust C99 backend (current default everywhere) |
| `morac` | Delegate to the self-hosted compiler binary named by `MORAC`, or `morac` on `PATH` |
| anything else | Exit 2 with `unknown MORA_NATIVE_COMPILER value …` |

Dispatch covers `mora build --native`, `--emit-c`, `--shared`,
`--staticlib`, and `--link`. In `morac` mode these flags are rejected with
exit 2 instead of being ignored: `--freestanding`, `--portable`, `--fast`,
`--lto`, `--pure`, `--no-cache`, `--x64`, `--gui`, `--timings`,
`--emit-header`, `--gpu`. A `mora.toml` with `[native]` links is also
rejected, because morac does not read it; pass `--link` explicitly.

There is no silent fallback. A missing binary or a rejected flag fails the
build:

```sh
MORA_NATIVE_COMPILER=morac MORAC=./morac-preview/morac \
  mora build --native app.mr -o app
```

## Per-target state

| Target | Default compiler | morac route | Evidence |
|---|---|---|---|
| Linux x86_64 (GNU) | `rust` | Opt-in preview archive | Preview packaging + bootstrap + corpus + fixture, see the support matrix |
| Linux aarch64 | `rust` | Not offered | No artifact |
| macOS arm64 | `rust` | Not offered (CI bootstrap only) | Bootstrap CI passes; nothing packaged |
| Windows x64 | `rust` | Not offered | No morac pipeline |

## Promotion gate (per target)

Move a target from `rust` to `morac` default only after every item is
recorded against that exact target:

1. Pinned seed digest and `morac_s2.c == morac_s3.c` on the target.
2. `scripts/morac-corpus.sh` passes with the self-built compiler, plus one
   `.mr`-only feature whose Rust rejection is tested.
3. The training fixture passes (train, resume, export, fresh generate).
4. The support matrix lists every accepted and rejected mode for the target.
5. Rollback rehearsed: unsetting `MORA_NATIVE_COMPILER` restores the Rust
   backend, and the previous release artifact still builds the workload.
6. Release notes name the default, the flag gaps, and the rollback command.

## Rollback

- **Per invocation, immediate:** unset `MORA_NATIVE_COMPILER` (or set
  `rust`). No artifact change is needed.
- **For a release:** revert the target row above and the release job's
  exported default to `rust`; keep the preview archive published so users
  who opted in can still choose it.
- **After a bad release:** re-publish with the previous defaults; the Rust
  backend is untouched by morac changes, so no code rollback is required
  for the legacy path.

## Evidence
- `compiler/corpus/` is the promotion corpus; `scripts/morac-corpus.sh <morac>`
  runs it against any candidate compiler.
- `tests/native_switch.rs` (delegation, `--link` forwarding, missing binary,
  unsupported flag, unknown value).
- `docs/morac-support-matrix.md` (per-target capability status).
