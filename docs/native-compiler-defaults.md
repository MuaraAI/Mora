# Native compiler defaults and rollback (P0)

`MORA_NATIVE_COMPILER` chooses the compiler behind `mora build --native`.
Release packages opt a target into the morac default by shipping a
`mora-native-default` marker next to the `mora` binary; source builds and
targets without the marker keep the Rust C99 backend. This file records the
per-target state, the switch procedure, and the rollback path. Support
status lives in `docs/morac-support-matrix.md`.

## Selection

| Input | Behavior |
|---|---|
| `MORA_NATIVE_COMPILER=rust` | Rust C99 backend (also the rollback) |
| `MORA_NATIVE_COMPILER=morac` | Delegate to `MORAC`, a sibling `morac`, or `morac` on `PATH` |
| unset/empty, marker `morac` next to `mora` | morac (release default; Linux x86_64 packages ship it) |
| unset/empty, no marker | Rust C99 backend |
| unknown env value | Exit 2 with `unknown MORA_NATIVE_COMPILER value …` |
| marker with an unknown value | Exit 2 naming the marker file |

Dispatch covers `mora build --native`, `--emit-c`, `--shared`,
`--staticlib`, `--link`, and `--target`. In `morac` mode the following flags
are rejected with exit 2 instead of being ignored: `--freestanding`,
`--portable`, `--fast`, `--lto`, `--pure`, `--no-cache`, `--x64`, `--gui`,
`--timings`, `--emit-header`, `--gpu`.
A `mora.toml` with `[native]` links is also rejected, because morac does not read it; pass `--link` explicitly.

There is no silent fallback. A missing binary or a rejected flag fails the
build:

```sh
# packaged default
mora build --native app.mr -o app

# explicit selection or rollback
MORA_NATIVE_COMPILER=morac MORAC=./morac-preview/morac mora build --native app.mr -o app
MORA_NATIVE_COMPILER=rust mora build --native app.mr -o app
```

## Programs that need the Rust backend

`mora check` does not know which backend will build the program, so these pass
check and still fail under the packaged morac default. Set
`MORA_NATIVE_COMPILER=rust` for them. Observed on Linux x86_64, 2026-12-14:

| Program feature | morac default | Rust backend |
|---|---|---|
| `http.serve` handler taking `Request` | `unknown type 'Request'` (exit 1) | supported |
| Callback types such as `fn(str) -> str` (used by `packages/platform/ui`, so `examples/desktop-native`) | `expected type name (found 'fn')` (exit 1) | accepted by the parser; the desktop example also needs X11 linked |
| `--gpu`, `--freestanding` | rejected, exit 2 | supported |
| `gguf.save`, `gguf.set_meta` | not probed | supported (`p78_`) |

`--freestanding` only proves the build emits a relocatable object with
`mora_kernel_main`. Booting it on an emulator or device is not tested.

## Per-target state

| Target | Default compiler | morac route | Evidence |
|---|---|---|---|
| Linux x86_64 (GNU) | `morac` in packaged releases | Archive, `.deb`, and pacman ship `morac` + `mora-native-default`; source builds stay `rust` | Bootstrap + corpus + fixture on the release lane, see the support matrix |
| Linux aarch64 | `rust` | Not offered | No artifact |
| macOS arm64 | `rust` | Not offered (CI bootstrap only) | Bootstrap CI passes; nothing packaged |
| Windows x64 | `rust` | Not offered | No morac pipeline |

The release job stages `morac` only when the pinned-seed preview build
succeeds. If that build fails, the package is published **without** the
marker and stays on the Rust default; the warning is visible in the job log.

## Promotion gate (per target)

Move a target from `rust` to `morac` default only after every item is
recorded against that exact target:

1. Pinned seed digest and `morac_s2.c == morac_s3.c` on the target.
2. `scripts/morac-corpus.sh` passes with the self-built compiler, plus one
   `.mr`-only feature whose Rust rejection is tested.
3. The training fixture passes (train, resume, export, fresh generate).
4. The support matrix lists every accepted and rejected mode for the target.
5. Rollback rehearsed: `MORA_NATIVE_COMPILER=rust` restores the Rust
   backend on the packaged binary, and the release lane builds one program
   both ways.
6. Release notes name the default, the flag gaps, and the rollback command.

Linux x86_64 met items 1–5 in the `assert_ne`/corpus/switch PRs; the release
lane now exercises both the promoted build and the rollback build.

## Rollback

- **Per invocation, immediate:** `MORA_NATIVE_COMPILER=rust`. No artifact
  change is needed.
- **For a release:** remove `morac` and `mora-native-default` from the
  Linux x86_64 staging step, or revert the target row above. Keep the
  preview archive published so users who opted in can still choose it.
- **After a bad release:** re-publish with the previous staging rules; the
  Rust backend is untouched by morac changes, so no code rollback is
  required for the legacy path.

## Evidence

- `src/native_switch.rs` (env/marker precedence, sibling resolution, no
  silent fallback).
- `tests/native_switch.rs` (delegation, `--link` forwarding, missing binary,
  unsupported flag, unknown value, release marker, env rollback).
- `compiler/corpus/` and `scripts/morac-corpus.sh` (promotion corpus).
- `docs/morac-support-matrix.md` (per-target capability status).
