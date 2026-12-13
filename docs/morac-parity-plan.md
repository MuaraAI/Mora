# morac Parity Plan (0.6.4)

Status: scoped into 0.6.4 by the roadmap entry "Close the morac training-surface
parity gap". Evidence below was measured 2026-12-11 with a Stage 1 `morac`
built by the Stage 0 Rust binary (`mora build --native compiler/src/main.mr`,
`MORA_OPT=-O0`, ~7m46s wall on the development machine) plus static registry
inspection of `compiler/src/checker.mr`. Wider parity beyond the training
surface stays with 0.6.9, which already owns "close remaining morac parity
gaps" and the published backend-support matrix exit proof.

## Why parity is a 0.6.4 gate, not a follow-up

0.6.4's flagship proof is a Transformer trained end to end in Mora. Today that
proof only runs on binaries built by the Rust `mora`. The self-hosting claim
— `morac` rebuilds itself byte-identically (Stage 2/3 fixed point, green in
CI) — is hollow for the release's headline workload if morac cannot compile
the training programs. Tier A below closes exactly that hole: the surface the
training programs (`cpu/main.mr`, `text/main.mr`, `packages/ai/optim`) actually
use. Everything else is Tier B/C.

## Measured current state (morac_s1 probes)

Passing today (build + run under morac):

- `assert` / `assert_eq` / `assert_near`, `bytes.from_list`, fixed-width
  `bytes.read_u*` / `write_u*` (the native-path repro program).
- Tensor `ones`/`zeros` with `assert_eq`; `concat(a, b, axis)` including the
  autograd backward split; `examples/impl_methods.mr` and
  `examples/linear_relu.mr` run with expected output.
- `str.contains` / `str.split` (namespace form), list
  push/index/`len`, map literal/index/set.
- `fs.write`, `fs.read`, `fs.rename` (registry + run); `crypto.sha256` over
  `Bytes` returns the same hex as Rust `crypto.sha256` over `str`.
- `json.parse` for dynamic `str` input with `i64`/`f32`/`bool`/`str` or
  rank≤2 tensor annotations (runtime dim checks); `json.stringify` for
  scalars and tensors; `Bytes` `len`, index, `slice`, `to_str`, and `+`
  concatenation pass the checker.
- `gguf.save` (`f32`/`f16`/`bf16`/`q8_0`/`q4_0`) and `gguf.set_meta` next to
  `gguf.meta`/`tensors`/`load`; a morac-written GGUF is byte-identical to the
  Rust native writer's for the same tensors and metadata, and each backend
  reads the other's file.
- `crypto.keccak256` over `Bytes` (hex `str`) with canonical Keccak-256
  vectors, and `crypto.sha256` accepting both `str` and `Bytes` like Rust.
- `bytes` codec surface: `read/write_varint`, `read/write_varlong`,
  `from_base64`/`from_base64url`, `to_base64`/`to_base64url`, `.concat()`,
  `.to_list()`; output matches Rust byte-for-byte.
- `time.now_ms` (wall clock, epoch ms) matching the Rust native contract.
- `http.get` / `http.post` over HTTP/1.1 with redirects, chunked responses,
  64 MB cap, 30 s timeout, and HTTPS via runtime `dlopen` of libssl
  (POSIX; Windows builds stub the client with an explicit error).

Failing today (exact morac errors):

| Surface | morac error | Needed by |
|---|---|---|
| `spawn worker(ch)` statement form | parser: `expected newline or '}' after statement` | concurrency (Tier C) |
| `chan[i64]` annotation with `chan.new` | `unknown generic schema 'chan'` | concurrency (Tier C) |

Namespaces with no morac checker registry at all (static inspection of
`compiler/src/checker.mr`): `regex`, `tok`, `net`, `db`, `term`, `pty`,
`llm`/`ai`, `mcp`, `archive`, `ffi`. Registered: `bytes`, `str`, `fs`,
`crypto`, `os`, `proc`, `env`, `gguf`, `json`, `path`, `math`, `time`,
`http`.

Reverse divergences to record in the matrix (present in morac, absent or
different in Rust): `bytes.read_f32_le/be`, `bytes.write_f32_le/be`,
`bytes.read_leb128`, `bytes.patch` (checker-registered in morac; no IR kind
on the Rust side).

## Tier A — 0.6.4 release gate: training-surface parity

Work items, in landing order. Each item lands as checker registry
(`compiler/src/checker.mr`) + codegen (`compiler/src/codegen_c.mr`) + runtime
(`compiler/src/runtime_c.mr` / `runtime_tensor_c.mr`) in Mora, with its probe
flipping from expected-fail to pass in the same change.

1. **Probe scaffold first.** Add `tests/morac_parity.rs`: builds morac once
   per run, then compiles+runs one tiny program per surface item below.
   Baseline records today's failures as expected-unsupported; each port
   moves its probe to must-pass. This suite is the gate, not prose.
   _(Landed: `tests/morac_parity.rs`, baseline suite green 2026-12-11. Stage 1
   morac may come from the `mora` build cache on warm machines; cold builds
   take minutes, so the suite builds morac exactly once.)_
2. **`math` namespace (scalar subset).** Start with `sqrt` (the only member
   `packages/ai/optim` uses today); inventory `packages/train` usage when that
   package lands and port what it actually calls. Unblocks the spike's
   `optim` import, currently the first hard failure.
   _(Landed 2026-12-11: full scalar contract — `pi`/`e`, the 13 unary
   members, `atan2`/`pow`/`min`/`max`, `clamp` — in checker + codegen, with
   `<math.h>` added to the runtime include block (`-lm` was already linked).
   Probe flipped to must-pass. The spike now fails next at the `concat`
   tensor builtin, recorded as a new baseline probe for the next slice.)_
3. **`fs.mmap` + `fs.file_size`.** API-compatible with Rust. Implementation
   may read eagerly in morac's runtime; any bounded-memory claim remains
   measured on the Rust native path and the matrix must say so.
   _(Landed 2026-12-11: `mc_fs_mmap` reads eagerly via `mc_fs_read_bytes`
   (API-compatible; the documented difference from Rust's zero-copy mmap
   stands and the bounded-memory claim stays Rust-side). `mc_fs_file_size`
   via `stat`. Both probes flipped to must-pass; the spike still stops
   first at the `concat` tensor builtin.)_
   _(Landed 2026-12-11 — discovered blocker ahead of item 4: `concat(a, b, axis)`
   tensor builtin. Checker unions the axis dimension with a literal-axis
   requirement; `runtime_tensor_c.mr` gains `mc_tensor_concat` and
   `mc_ag_concat` with the `MC_AG_CONCAT` backward split. Probe flipped to
   must-pass. `Bytes.concat` stays in item 7; the spike's next blocker is
   item 4.)_
4. **`json.parse` generalisation.** Accept non-literal string expressions
   and scalar annotations (`i64`, `f32`, `f64`, `bool`, `str`) in addition
   to literal tensor annotations. **`json.stringify`** for the shapes the
   spike uses (scalars, strings, tensors, tokenizer metadata).
   _(Landed 2026-12-11: `json.parse` accepts any `str` expression with
   `i64`/`f32`/`bool`/`str`/rank≤2 tensor annotations; the runtime cursor
   parser (`compiler/src/runtime_json_c.mr`) ports Rust's string/number/bool
   readers, tensor dim validation, and trailing-garbage rejection.
   `json.stringify` covers `i64`/`f32`/`bool`/`str`/tensor; list/map/schema
   serialisation stays 0.6.9. Scalar type annotations (`i64`, `bool`, `str`,
   bare `f32`) are now parsed as type args; `f64` landed later in item 8.
   Probes flipped to must-pass.)_
5. **`gguf.save` + `gguf.set_meta`.** Writer side next to the existing
   reader (`load`/`meta`/`tensors`). Checkpoint+resume under morac is the
   proof, not just compilation.
   _(Landed 2026-12-11: `runtime_gguf_write_c.mr` ports the Rust writer —
   GGUF v3 header, 32-byte alignment, preserved metadata byte blobs,
   `f32`/`f16`/`bf16`/`q8_0`/`q4_0` encoders, upsert by key/name. Verified by
   byte-identical output against the Rust native writer and cross-backend
   read-back probes; `gguf.save` under autograd detaches via `.t`. Checkpoint
   +resume through `packages/train` still needs the spike rebuilt.)_
6. **`crypto.keccak256`** (`Bytes` in, hex `str` out, matching the Rust
   contract) and **sha256 alignment**: morac accepts `str` like Rust while
   keeping `Bytes` accepted; the matrix records the widened contract.
   _(Landed 2026-12-11: `runtime_crypto_keccak_c.mr` ports the Keccak-f[1600]
   permutation with 0x01 padding; `crypto.sha256` takes `str` (via a
   zero-copy `Bytes` view) or `Bytes`, both hex. Verified against canonical
   empty/"abc" vectors and byte-identical to the Rust native backend on a
   200-byte multi-block input.)_
7. **`bytes` completion for the codec surface:** `read/write_varint`,
   `read/write_varlong`, `from_base64`/`from_base64url`,
   `to_base64`/`to_base64url`, `.concat()`, and verify `.to_list()`.
   _(Landed 2026-12-11: `runtime_bytes_codec_c.mr` ports zigzag LEB128
   varint/varlong (5/10-byte read limits), standard and URL-safe base64 with
   Rust's padding/validation rules, plus `.concat()` and `.to_list()`.
   Verified against Rust native output — including the all-byte alphabet
   `AAEC+vv8/f7/` / `AAEC-vv8_f7_`, URL-safe padding input, and truncated or
   overlong varint errors.)_
8. **`time.now_ms`** (and only the `time` members the spike/train code
   calls), plus the `f64()` conversion check from the probe table.
   _(Landed 2026-12-11: `time.now_ms` with the Windows FILETIME / POSIX
   `clock_gettime` split; probe flipped to must-pass and value checked
   against the system clock. `time.sleep_ms`/`now_iso` stay unported — the
   training surface does not call them. `f64()` conversion landed in the same
   pass: real `f64` scalar type (annotation, literals, arithmetic,
   comparisons, `str`/`print` with `%.16g`, `json.parse`/`stringify`,
   `int`/`float` casts); `math.*` stays f32-only, matching Rust.)_
9. **`http` client namespace (promoted to Tier A 2026-12-11).** `http.get` /
   `http.post` matching the Rust contracts, so morac-built agents can reach
   providers and gateways. HTTP server and websocket stay in Tier C.
   Rationale: provider/gateway access is core surface for agent programs,
   not an edge namespace.
   _(Landed 2026-12-11: `runtime_http_c.mr` implements the client side only —
   GET/POST text with Rust's status/error contract, up-to-8 redirects,
   chunked + Content-Length bodies, JSON content-type auto-detection on POST,
   and HTTPS through the same runtime `dlopen` libssl shim Rust uses (SNI +
   hostname verification, 30 s deadline). Verified against a local server
   (200/chunked/302/404/echo) and `https://example.com`. Windows builds emit
   a stub that fails with an explicit error; server/websocket stay Tier C.)_

Acceptance gates:

- **G-A1.** Stage 2 `morac` builds the CPU and raw-text training programs;
  a stepped smoke run matches the Rust-native losses within the spike plan
  tolerances (`docs/ai-training-benchmark-spike.md`), and the full raw-text
  gate (train → resume → export → fresh-process generate) produces
  identical `prompt_ids`/`output_ids`/`completion` lines.
  _(Landed 2026-12-11: fixtures in `examples/compare/training/` run on
  Stage-1 and Stage-2 morac. Smoke losses match Rust native exactly at
  printed precision; cross-backend checkpoint max abs diff `2.94e-6` with
  zero tolerance violations; 3+3 resume is byte-identical per backend.
  Raw-text 20+25 resume equals the 45-step run per backend (held-out loss,
  IDs, decoded text, artifact bytes). The fixed prompt `Pagi` generates
  nonempty, valid UTF-8 without byte replacement. Fresh-process `gen`
  reproduces the pre-export IDs and text. See the spike doc for evidence.)_
- **G-A2.** `tests/morac_parity.rs` Tier A probes all pass in CI.
- **G-A3.** Fixed-point bootstrap stays green after every item
  (`stage2.c == stage3.c`; Stage 3 CI jobs on Ubuntu and macOS).

## Tier B — 0.6.4 closeout (non-gating)

- **Published backend-support matrix.** Extend the probe suite across the
  remaining registered namespaces (`os`, `proc`, `path`, `env`, full `str`
  member list, list/map methods, remaining `crypto`/`fs`/`gguf` members)
  and record pass / explicit-unsupported in `docs/native-aot-and-vm.md`.
  Rule: unsupported must stay an explicit compile error — never a silent
  miscompile or a stub that returns wrong results.
- **Compatibility corpus (P0).** `compiler/corpus/` holds `pass/*.mr`
  cases (checked, or built and run when marked `// corpus-run:`) and
  `unsupported/*.mr` cases whose `// corpus-error:` marker must match the
  compiler's explicit rejection. `scripts/morac-corpus.sh <morac>` runs it;
  `scripts/bootstrap-morac.sh` runs the same corpus and the raw-text
  fixture with the Stage 3 compiler, so acceptance and rejection are both
  gated on the self-built binary.
  `assert_ne` is the current `.mr`-only feature: its corpus case must run
  under Stage 3, while
  `tests/morac_parity.rs::rust_reference_rejects_morac_only_assert_ne`
  keeps the Rust reference failing closed.
  The published status per target is `docs/morac-support-matrix.md`;
  compiler selection and rollback are `docs/native-compiler-defaults.md`
  (`MORA_NATIVE_COMPILER`, no silent fallback).
- **Divergence register.** `read_f32_*`/`write_f32_*`/`read_leb128`/`patch`
  and the sha256 contract: document which side is canonical per item;
  aligning Rust to morac or vice versa is a separate decision per item, not
  part of Tier A.

## Tier C — post-0.6.4 (feeds the 0.6.9 row)

- Parser/concurrency parity: `spawn <call>` statement form, `chan(...)` /
  `chan.new` constructor alignment, `select`, child-process surfaces.
- Missing namespaces: `net`, `db`, `regex`, `tok`, `term`, `pty`,
  `llm`/`ai`, `mcp`, `archive`, `ffi`. (HTTP client moved to Tier A item 9;
  HTTP server and websocket remain here.)
- Execution-model parity: interpreter, `--vm`, LSP, hybrid/GPU planning in
  morac. 0.6.9 keeps the closing gate: the published matrix matches
  observed behavior on every row.

## Non-goals for 0.6.4

- No new Rust-only contracts: anything the training surface needs lands in
  both checkers in the same milestone (Tier A order above).
- No `morac` performance claims beyond measured bootstrap/probe timings.
- The bounded-memory dataset measurement stays a Rust-native result; morac
  `fs.mmap` semantics are documented, not marketed as equivalent.

## Risks

- **Iteration cost.** A Stage 1 morac build measured ~7m46s wall (debug
  Stage 0, `-O0`). The probe suite must build morac once and reuse it;
  per-item full bootstraps are CI jobs, not inner-loop checks.
- **Dual maintenance is the point and the cost.** Every Tier A item is
  checker + codegen + runtime written in Mora and then self-compiled three
  times. Underestimate by counting only the checker registry.
- **Contract drift.** sha256 already diverged once. Tier A item 6 and the
  Tier B register exist specifically to stop silent divergence; new
  divergences found by probes block the gate.
