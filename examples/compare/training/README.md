# Training spike fixtures (draft)

Draft 0.6.4 spike programs, not a package API. Plan and evidence:
`docs/ai-training-benchmark-spike.md`.

- `smoke.mr` — 21,888-parameter decoder (V=32, C=8, D=32, FFN=64, 2 blocks,
  SwiGLU, tied embeddings) trained for six steps; `split3` + `resume` prove
  exact checkpoint resume against the uninterrupted run.
- `text.mr` — raw-text gate: UTF-8 byte tokenizer (BOS=256, EOS=257), tiny
  decoder (V=258, C=16, D=16, FFN=32, 1 block); `train` 20 steps, `resume`
  25 more, `export` a serving GGUF, `gen` in a fresh process.
- `fixture.txt` — original UTF-8 fixture (Indonesian, accented Latin,
  Japanese). SHA-256 `125133054127f30c805f24e34e905bff91da44656ebae6c231636127e8454de2`.

Deterministic weights come from `mat_json` (a formula rendered to JSON and
parsed in-language), so every backend starts from identical bytes.

## Commands

Rust reference (native):

```sh
target/debug/mora build --native examples/compare/training/smoke.mr -o /tmp/smoke_rust
cd /tmp/spike && MORA_SPIKE_MODE=full /tmp/smoke_rust

target/debug/mora build --native examples/compare/training/text.mr -o /tmp/text_rust
cd /tmp/text_r && MORA_TEXT_MODE=full /tmp/text_rust
```

Stage-2 morac (built by a Stage-2 morac, i.e. self-hosted):

```sh
/morac build examples/compare/training/smoke.mr -o /tmp/smoke_morac
/tmp/spike_m && MORA_SPIKE_MODE=full /tmp/smoke_morac
```

Modes: `smoke.mr` — `full` (6 steps), `split3` (3 steps + checkpoint),
`resume` (load at step 3 + 3 steps). `text.mr` — `full` (45 steps),
`train` (20), `resume` (20 + 25), `gen` (fresh process from the exported
artifact). Checkpoint/artifact paths come from `MORA_SPIKE_CKPT`,
`MORA_TEXT_CKPT`, `MORA_TEXT_MODEL`; `MORA_TEXT_FIXTURE` defaults to
`fixture.txt` in the working directory.

## Recorded results (2026-12-11, commit after Tier A)

- Smoke losses per step are identical to Rust native on both backends
  (`3.058034, 3.431347, 2.902842, 2.417473, 2.038097, 1.700527`), and the
  3+3 resumed run produces a byte-identical checkpoint per backend.
- Cross-backend smoke checkpoint: max abs difference `2.94e-6` over 65,760
  elements, 0 elements outside `1e-5 + 1e-4*|ref|`.
- Raw-text gate: 20+25 resumed run equals the 45-step uninterrupted run
  (identical held-out loss, prompt/output ids, completion, and artifact
  bytes). Held-out loss `3.445365` (morac) / `3.427016` (Rust); exported
  artifact `d7a8c2d1…` (morac) / `9137b28f…` (Rust).
- `MORA_TEXT_MODE=gen` in a fresh process reproduces the pre-export lines
  `prompt_ids=77,111,114,97,32`, `output_ids=117,117,3,117,230,230,230,230`,
  `completion=uuu????`.
