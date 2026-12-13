# Mora 0.6.4 AI Training Benchmark Spike Implementation Plan

> **For agentic workers:** Use `subagent-driven-development` or `executing-plans` to run the spike task by task. The spike is exploratory; review the evidence before turning its code into a public package or ABI.

**Goal:** Prove where Mora can train, checkpoint, resume, and evaluate a small Transformer without Python or PyTorch, and where memory or backend gaps still block that workflow. Separately, prove that a model trained from local text can generate text after export and reload in a fresh Mora process.

**Architecture:** Keep the `.mr` model, trainer, dataset reader, and user-defined codec separable. Use `packages/ai/optim` for AdamW. Keep the measurement harness and independent reference outside the trainer so they cannot become runtime dependencies.

**Tech stack:** Mora Interpreter, VM and C99 AOT; Linux for the first controlled measurement; Vulkan as the first GPU candidate; PyTorch as an optional external reference.

**Spec:** [0.6.4 local AI training](roadmap.md#064-priority-local-ai-training). Use the [existing benchmark methodology](benchmarks.md) for child-process wall time and RSS.

## Constraints and fixtures

- Spike sources go under `examples/compare/training/`. Keep generated checkpoints, datasets, binaries, and raw samples out of source control. No benchmark package install or commits without an explicit request.
- FP32 first. Use a decoder-only model with pre-norm, causal self-attention, SwiGLU and tied token embeddings. Use learned absolute position embeddings for this fixture; list RoPE gradient coverage as a separate gap before claiming compatibility with models that require it. No dropout. Fix a train/validation split, seed, token IDs, initial parameter bytes, and AdamW settings for all equivalent runs. Synthetic fixtures prove mechanics and perf; they do not establish model quality on real text.
- **Smoke:** 2 blocks, width 32, FFN width 64, vocabulary 32, context 8. Use equal six-step uninterrupted and three-plus-three resume runs. **Scale:** 8 blocks, width 384, FFN width 1024, vocabulary 1024, context 128, microbatch 1 and accumulation 4. Start with one warmup and five measured optimizer steps per process. Use the same head count (one) for both fixtures. Report the actual parameter and token counts.
- Report Interpreter, VM, native CPU, and GPU separately. Show `E0501` where a compiled path is explicitly unsupported. Record actual GPU dispatch and fallback. Unsupported or unmeasured never counts as a pass.
- A format codec handles bytes and data metadata only. The application selects its codec and supplies the model architecture. Do not load code, libraries, or external paths named by an artifact. No new compiler namespace or file-extension registry for each codec.

## Task 1: Get a correct Mora-only CPU baseline

**Files:** `examples/compare/training/{mora.toml,main.mr,model.mr,dataset.mr,train.mr}`; optional independent reference `examples/compare/training/reference/torch_train.py`.

- [ ] Generate deterministic named FP32 initial weights and separate train/validation token fixtures. Store token sequences in fixed-size binary records; trainer reads through a capped buffer. A file several times larger must not increase the configured read window. Reject a truncated record and an out-of-vocabulary token before training on it.
- [ ] Run forward, causal next-token loss, backward, optimizer update, and validation from `.mr`. Start with the current dense loss as the baseline. Check one-step loss, every trainable parameter's gradient, and updated weights against the reference (`abs_err <= 1e-5 + 1e-4 * abs(reference)` for the smoke fixture); also compare the equivalent CPU backend paths. A mismatch blocks the performance comparison; record the exact failing operation.
- [ ] Compare four microbatches against a single update over the same four sequences. Include unequal counts of valid target tokens; divide by the total valid count and step the optimizer once per accumulation window. Verify matching gradients and updates within the same tolerance. Evaluating a held-out fixture must leave weights and optimizer unchanged. Run the Mora-only smoke again in an environment without Python/PyTorch on `PATH` or as a linked dependency.

## Task 2: Prove a user-defined codec and exact resume

**Files:** `examples/compare/training/{model_io.mr,checkpoint.mr,custom_format.mr,tests/}`. Promote only the interfaces shown necessary to `packages/train` after the spike.

- [ ] Define one package-level boundary shared by the trainer and the example codec: inspect versioned metadata and a named tensor index; read a byte range of a named tensor into caller-owned scratch; write a descriptor and its payload in bounded chunks. Each descriptor includes name, shape, dtype, and payload size. Use ordinary `.mr` package code. If existing byte/file APIs cannot perform bounded I/O, document the missing primitive and add only generic block I/O, not a format-specific builtin.
- [ ] Implement `.mfmt` as a test format, not a release standard: eight-byte magic `MORAFMT1`, four-byte little-endian header length (max 1 MiB), UTF-8 JSON with `version: 1` and a tensor index, then row-major little-endian FP32 payloads. Offsets are relative to payload start. Each entry carries `name`, `shape`, `dtype`, `offset`, and `nbytes`. Use one 64 KiB codec scratch buffer; don't read or copy the full file. Keep the bundled GGUF and SafeTensors I/O as interoperability paths for supported tensors. Smoke-cross-check supported weight names, shapes, and values against a SafeTensors export; a training checkpoint has more state than a weight export.
- [ ] Round-trip two named tensors and metadata, compare exact FP32 bytes, and use the custom codec through the trainer without changes to compiler format dispatch or trainer logic. Reject bad magic, unknown version/dtype, duplicate names, negative or overflowing size/offset arithmetic, shape/size mismatch, overlapping or out-of-bounds ranges, and truncated payloads before untrusted lengths can drive allocations. Exercise a payload larger than the scratch buffer.
- [ ] At optimizer-step boundaries, stream weights and AdamW moments to a sibling temporary checkpoint, then publish the completed checkpoint atomically. Save the optimizer/scheduler config and step, RNG state, dataset fingerprint and cursor, and model config fingerprint. Keep last-good state if writing is interrupted before publication. In a fresh process, resume from step 3 and compare the next batch and final weights, moments, and loss to an uninterrupted six-step run on the same deterministic CPU backend. Reject a mismatched model or dataset. Document that replacing a file atomically is separate from guaranteeing persistence across power loss.

## Task 3: Measure first, then change one memory bottleneck

**Files:** `examples/compare/training/bench_training.py` for orchestration only, plus the selected trainer/runtime change. Reuse the child measurement pattern from [`examples/compare/bench.py`](../examples/compare/bench.py).

- [ ] Compare native CPU baseline vs accumulated microbatches at the same effective batch. Keep the optional PyTorch CPU comparison separate and pin the framework version. Record host, compiler/runtime SHA and flags, FP32 math policy, thread count, affinity, fixture digest, and exact commands. Run isolated child processes with fresh output directories. Keep build time, startup, train, eval, save and resume timing separate. Use one-thread runs first, then equal thread budgets for any multicore comparison.
- [ ] Record child peak RSS, phase-level runtime allocation high-water marks where instrumented, checkpoint bytes, executable size, tokens/s, step times, train loss and held-out loss. Repeat across five fresh processes; report median and range per mode, retain raw records and failed runs. Report an RSS budget only if it is exercised under a stated cap; distinguish per-process RSS from a cgroup cap that also counts file cache and other charges. Treat timeouts or OOMs explicitly and keep scale runs out of smoke CI.
- [ ] Select exactly one next optimization from the profile. If logits/dense targets dominate, try token-ID cross-entropy while retaining numeric parity. If activations dominate, try deterministic rematerialization on one block. If optimizer state dominates, prototype Adafactor in the existing optimizer boundary and compare loss at a fixed token budget; an optimizer change does not get a gradient/update parity claim against AdamW. Re-run the same fixture and report memory savings with any throughput or quality cost.

## Task 4: Close the GPU evidence gap

**Files:** the existing GPU runtime and its regression tests only as needed to gather evidence; use the same `.mr` fixture.

- [ ] Run the small training workload on a real Vulkan device if available. Capture peak VRAM, device bytes allocated, and host-to-device/device-to-host bytes, split by warmup, steady-state steps, and checkpoint/eval. Name persistent buffers and those still copied between steps. Compare CPU/GPU validation loss and gradients with the declared tolerance. CPU fallback, missing telemetry, or source emission alone leaves residency unproven.
- [ ] Use the transfers to identify the minimum runtime gap for keeping weights and optimizer buffers resident across steps. If no device is available or any training stage falls back, record what is missing and leave that backend marked partial. Repeat the same test on a real device before calling it a release capability.

## 0.6.4 release acceptance: raw text to fresh-process inference

Keep Tasks 1–4 unchanged. Run this smaller check separately; it tests whether users can train and use a text model end to end in Mora.

- [ ] Use a checked-in, licensed UTF-8 text fixture with non-ASCII text and a separate, fixed validation split. Record the fixture digest and tokenizer identity. A versioned UTF-8 byte tokenizer with reserved BOS/EOS IDs is enough for this check; tokenizer training, chat templates, and compatibility with a third-party tokenizer are out of scope.
- [ ] Tokenize the text in Mora, train a tiny FP32 decoder, save a training checkpoint, then resume from it and take at least one more optimizer step. Export a serving artifact with the model configuration and tokenizer identity needed for reload.
- [ ] Generate from the same raw prompt before export and after loading the artifact in a fresh Mora process on the same backend. Require identical prompt token IDs, greedy output token IDs (stop at eight tokens or EOS, whichever comes first), and decoded text. Use a fixed prompt that yields nonempty, valid UTF-8 text. Reject a mismatched tokenizer or model configuration before inference.
- [ ] Run without network access, Python, or PyTorch. Record commands, fixture and artifact digests, backend, held-out loss, and generation output. Keep these results separate from the synthetic benchmark comparison.

## Spike exit decision

Deliver the reproducible commands and raw measurements, the custom-format round trip and resume results, and a backend gap table. Rank remaining gaps by whether they block the Mora-only workflow, reduce measured memory, or improve throughput. The spike passes the core proof when CPU train/checkpoint/resume/eval and the user codec round trip work without PyTorch. The GPU result remains a separate 0.6.4 release gate. Publish a speed or RAM comparison only for an equivalent workload whose numerical gate passes. Keep large-model pretraining, QLoRA/NF4, NVMe offload, and distributed training out of this spike.

## Observed spike results (2026-12-11)

Evidence is from scratch programs outside the repository, run with the existing `target/debug/mora` binary (`0.6.3`, SHA-256 `8f35820c146bd7e61b508f75c35b67ab13c501a29efee1aaa8c872a551ab4682`) at repository commit `dc506e5`. A clean offline rebuild was blocked by the uncached `anstream` crate, so these results do not prove a from-source build at HEAD. The scale fixture was not run.

- **CPU numerical parity:** The 21,888-parameter smoke decoder matched a pinned FP32 PyTorch 2.15.0 CPU reference for loss, every gradient, and every updated weight within the plan tolerance on the Interpreter and on a native kernel probe. The full file-based path still returns `E0501` for `bytes.read_u16_le()` and `assert()` under `--vm` and `--native`; the kernel probe removes file and byte input by hard-coding token lists.
- **Stock AdamW defect:** `packages/ai/optim`'s current `tensor_sqrt` approximation failed a small-gradient one-step check (observed `0.9998627`, expected `0.99899`). Parity above uses a spike-local `exp(log(v))` update. Fix and retest the stock optimizer before claiming AdamW parity.
- **Checkpoint resume:** An uninterrupted six-step run and a 3+3-step resumed run produced byte-identical GGUF checkpoints (SHA-256 `3e495175fec256e0a04df934a600249bf3255d5e80bd5d571636e01cbb982d89`), including weights and both AdamW moments. The spike checkpoint binds dataset contents and the batch/optimizer/accumulation policy; mismatched dataset, policy, model configuration, and tokenizer are rejected. A pre-existing `.writing` file is rejected and the last-good checkpoint remains byte-identical. Atomic replacement does not prove power-loss durability.
- **Unequal microbatch accumulation:** Four records with alternating 8- and 5-token targets produced the same loss in all-at-once and accumulated modes. Gradients differed by at most `9.32e-10` and checkpoint tensors by at most `1.77e-8`, with no element outside tolerance.
- **Bounded input matters:** On one pinned core, five fresh Interpreter processes gave median peak RSS of 25,416 KiB (all-at-once) and 24,132 KiB (microbatches). `fs.mmap` on an 18 MiB dataset raised peak RSS to 169,796 KiB for the same step, while streaming fixed 18-byte records kept it at 24,236 KiB. Wall times overlapped between modes, so no speed claim follows. The Interpreter and native `fs.mmap` implementations copy the mapped file to owned bytes; neither is a bounded dataset reader.
- **User codec:** A scratch `.mr` codec streamed a 65,727-byte test file in 64 KiB chunks and returned exact FP32 bytes for a 65,540-byte tensor and a 4-byte tensor. Names, shapes, dtypes, and payload bytes matched a SafeTensors export. Bad magic, version, duplicate name, overlap, out-of-bounds range, dtype, shape, huge header, truncation, and unknown tensor rejection passed. This proves the package-level boundary with existing stream primitives; it is not yet integrated into the trainer or exposed as a supported format.
- **Raw-text acceptance:** A tiny FP32 decoder trained for 20 steps, resumed for 25 more, exported, and reloaded in a fresh offline Mora process. Prompt IDs, greedy output IDs, and completion matched before export and after reload; the output was eight `o` bytes. This proves the mechanics for one prompt, not language quality. Byte-level tokenization is the only tokenizer path exercised.
- **GPU:** A 128x128 control dispatched once with no CPU fallbacks. The full decoder kernel probe dispatched 105 matmuls and 135 elementwise operations with `cpu_fallbacks=0` when `MORA_GPU_MIN_OPS=1`, and its gradients and updates matched the CPU reference. At the default threshold the same small operations fell back to CPU. The runtime exposes no peak-VRAM or transfer-byte counters here, so device residency remains unproven.

## Morac results after Tier A parity (2026-12-11, G-A1)

The spike programs now live in `examples/compare/training/`
(`smoke.mr`, `text.mr`, `fixture.txt`) with reproduction commands in that
directory's README. Evidence below ran through Stage-1 morac (built from
Rust `mora`) and again through Stage-2 morac (morac built by itself), plus
the Rust native reference, at the `feat/morac-http-tier-a` stack.

- **Stage 2 builds the training programs.** A morac that compiled itself
  (`stage2.c == stage3.c` fixed point) builds and runs both fixtures.
- **Smoke numerical parity.** Per-step losses are identical to Rust native
  at printed precision (`3.058034, 3.431347, 2.902842, 2.417473, 2.038097,
  1.700527`) and the final checksum matches (`0.9422421`). Across the 63
  checkpoint tensors (65,760 elements) the largest absolute difference from
  the Rust-native run is `2.94e-6`; zero elements violate
  `abs_err <= 1e-5 + 1e-4*|ref|`.
- **Smoke exact resume.** A 3+3 resumed run produces a byte-identical
  checkpoint to the uninterrupted six-step run on both morac (`b25a4d7a…`)
  and Rust native (`eca5410c…`); cross-backend hashes differ only in low
  float bits within the tolerance above.
- **Raw-text acceptance.** `MORA_TEXT_MODE=train` (20 steps) then `resume`
  (25 more) equals the uninterrupted 45-step `full` run on each backend:
  identical held-out loss, prompt/output ids, completion, and byte-identical
  exported artifact (`d7a8c2d1…` morac, `9137b28f…` Rust). Held-out loss is
  `3.445365` (morac) / `3.427016` (Rust) with fixture SHA-256
  `125133054127f30c805f24e34e905bff91da44656ebae6c231636127e8454de2`.
  With the fixed prompt `Pagi` (`prompt_ids=80,97,103,105`), generation
  feeds each greedy byte back into the model. Both backends emit
  `output_ids=117,32,32,32,32,32,32,32` before export and reproduce it
  in a fresh `gen` process. Strict decoding yields `u` followed by seven
  spaces; empty or invalid output fails the gate instead of being rewritten.
- **Compiler gaps closed to reach the gate:** scalar `math.*` lowering under
  autograd (unwrap input, untracked wrap), `mc_ag_rmsnorm` with the 1-D
  weight gradient, and `mc_ag_causal_attention` with its backward. `embed`,
  `kv_attention`, and `cache_write` remain untracked under autograd on both
  backends; training programs use one-hot embedding via `json.parse` and
  `causal_attention` instead.
