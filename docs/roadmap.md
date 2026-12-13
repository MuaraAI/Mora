# Mora Roadmap — 0.6.5 to 0.7.0

> Language: **English** | [Bahasa Indonesia](roadmap_ID.md)

This is the canonical release plan from the current **0.6.5** tree to the **0.7.0 completion milestone**. It filters the historical roadmap into release-sized work. Sections 1–2 below describe the current product honestly; Section 3 is retained as the historical phase archive. If the archive and this map disagree, this map wins.

## Release plan
### How to read the plan

- **Landed:** present in `main` or in an official package, with tests or a working example.
- **Partial:** a foundation exists, but one or more backends, platform targets, or end-to-end examples are still missing.
- **Planned:** assigned to a release below; the old phase text is a design source, not evidence of completion.
- **Package/FFI boundary:** intentionally implemented through packages or native libraries instead of expanding the compiler core.

`0.6.5` shipped on 2026-12-13. `0.6.4` was never tagged; its AI-training and GPU-residency gate remains open and carries into `0.6.9`. From `0.6.5`, the planned steps are `0.6.6` (desktop), `0.6.7` (web), `0.6.8` (iOS), `0.6.9`, and `0.7.0`, with no dates promised. Execution order was re-decided on 2026-12-13: native desktop UI in `.mr` comes before the web SDK and iOS.

### Canonical release map

| Release | Theme | Scope assigned to the release | Exit proof |
|---|---|---|---|
| **0.6.4** | AI training first; close out current foundations (not tagged; GPU residency gate still open, carried to 0.6.9) | Local Transformer training in Mora, bounded-memory data loading and resumable checkpoints, a user-defined tensor format, and measured GPU residency on one backend. Remaining browser/CDP, PTY, plugin/scheduler, `fs.watch` and desktop utilities, network inspection, deterministic frame hooks, Windows helpers, and game-server foundations stay in scope behind the AI track. | Train, checkpoint, resume, and evaluate from local text; export and generate text in a fresh Mora process without Python or PyTorch. Read and write a user-defined model format without modifying the compiler. Publish reproducible memory, throughput, and quality results. Every release claim still needs a runnable example or regression test with Interpreter/VM/native coverage or an explicit `E0501` boundary. |
| **0.6.5** | Android target proof — shipped 2026-12-13 | `--target aarch64-linux-android`/`x86_64-linux-android` through the Android NDK (landed); shared JNI library boundary; minimal Android app lifecycle bridge; logging, assets, clipboard, runtime permissions and lifecycle/insets (landed); release-signed APK packaging for direct distribution (landed, AAB deferred); one observable `.mr` feature called from the Android shell | Shipped: installable APKs run on an emulator (API 34 x86_64, CI) and a physical arm64 device (Android 11), call Mora code, and return observable output. CI records the exact NDK, SDK and emulator versions used. A signed v7→v8 upgrade preserved app-private data on device. |
| **0.6.6** | Desktop UI, browser and game runtimes | Native desktop UI written in `.mr` (window, widgets, text input, keyboard focus and lifecycle through the official `packages/platform/ui`; started 2026-12-13 on Linux X11/XWayland); expand `browser-engine` beyond inline styles: `<style>` sheets, class/selector cascade, text wrapping, events and DOM mutation; complete `packages/wgpu`, `packages/imgui`, text-shaping and Tree-sitter bindings; a native editor/viewer example; integrate game rendering, scenes/assets, audio and physics through packages such as Raylib/wgpu; broader image/media formats | A native editor/viewer example written in `.mr` runs on desktop with real window, input and lifecycle (no WebView). A richer HTML sample renders interactively from the pipeline, and a playable desktop game sample uses the game package with a real renderer and input loop. |
| **0.6.7** | Web frontend SDK | Strengthen the browser-facing `--wasm` path beyond WASI-only execution; JS/DOM interop for elements, events and lifecycle; asset embedding and bundling; frontend debugging/source-map support; a small routing/forms/component example | An interactive example written in `.mr` runs in current Chromium, Firefox and WebKit without a hand-written application layer in JavaScript. |
| **0.6.8** | iOS proof and direct backends | `--target aarch64-apple-ios` producing a static library and C header for a Swift/Objective-C shell; signing/provisioning workflow; minimal iOS lifecycle bridge; direct Linux ELF (`x86-64`/`AArch64`), macOS Mach-O (`arm64`) and Wasm object emission where proof shows they are needed; isolated parallel `mora test --fast`; `mora dist` preparation | The iOS example installs and runs on a simulator and a physical device. Direct-backend artifacts run on their named platforms, or the release notes explicitly keep the affected feature on the C99 path. |
| **0.6.9** | Parity, ecosystem and release hardening | Burn down documented Interpreter/VM/native differences, including runtime-error `defer` cleanup in native C99; close remaining `morac` parity gaps; finish low-precision and fused GPU training work assigned by the ML track; prove registry publish, authentication, download and install end to end on the public domain; expand templates, tutorials and examples; refresh benchmarks | A published backend-support matrix matches observed behavior, the registry round trip works outside a local mock, and the release candidate passes the full verification gate on supported platforms. |
| **0.7.0** | Platform completion milestone | Freestanding/bare-metal targets and linker support; kernel MMIO, atomics, memory barriers and interrupt/asm bridges; production-quality Android/iOS packaging paths; reusable ELF/PE/Mach-O/DEX/APK parsing foundations; multi-OS personality foundations; 3D/CAD package foundations (`wgpu`, `imgui`, `gltf`, image/HDR formats) | The release matrix covers runnable Linux, Windows, macOS, Android and iOS examples. Remaining limitations are documented as product boundaries, not hidden roadmap items. |

### 0.6.4 priority: local AI training

1. **Prove the native training loop.** Build the first local, single-device decoder-only Transformer workflow in `.mr`: train from scratch, evaluate on held-out data, save, and resume. Put the loop, bounded dataset reads, and checkpoint policy in `packages/train`; reuse `packages/ai/optim` for AdamW. Start with FP32 and microbatch accumulation normalized by the number of target tokens. A resume checkpoint includes weights, optimizer state, step, RNG state and dataset position. Exported weights alone are a separate artifact.
2. **Let users define model files in Mora.** Provide package-level reader/writer contracts for named tensors, shape, dtype, and versioned metadata, with bounded reads and writes. Prove that an application can supply its own format from `.mr` without a compiler change to register it. Keep GGUF and SafeTensors as interoperability formats for supported tensors. A custom file describes data; it does not supply executable model code or make an unknown architecture runnable.
3. **Measure memory before choosing the next optimization.** Use the same workload to compare peak host RAM, peak VRAM on GPU runs, tokens/s, and validation loss. Check loss and gradient parity, and use timings and allocation data to choose the next bottleneck: token-ID loss, activation recomputation, or optimizer state. On one real GPU backend, trace transfers across steps and name which training buffers remain on device. CPU fallback and code emission do not prove GPU residency.
4. **Prove the raw-text path.** Tokenize local text, train, resume, export, reload in a fresh Mora process, and generate text. Run this [release acceptance check](ai-training-benchmark-spike.md#064-release-acceptance-raw-text-to-fresh-process-inference) separately from the synthetic performance benchmark.
5. **Close the morac training-surface parity gap.** The self-hosting `morac` compiler must build and run the same training programs as the Rust `mora` binary: the `math` scalar subset used by `packages/ai/optim`, streaming file reads (`fs.mmap`, `fs.file_size`), non-literal and scalar `json.parse` annotations plus `json.stringify`, `gguf.save`/`gguf.set_meta`, `crypto.keccak256`, the missing `time` namespace, the `http` client, and the remaining `bytes` varint/base64/concat surface. Publish a probe-backed backend-support matrix for the rest of the standard library in the same milestone; wider parity (concurrency syntax, `net`/`db`/HTTP server, interpreter/VM/LSP in morac) stays with 0.6.9. Plan, measured gaps, and gates: [morac parity plan](morac-parity-plan.md).

The 0.6.4 adoption target is a supported Transformer that users can train and resume without installing Python or PyTorch. PyTorch may serve as an independent benchmark reference. Full framework parity, distributed training, and quantified speed or memory claims beyond measured workloads are outside this release target. Low-precision training, advanced fused kernels, and large-model experiments continue on the ML track for 0.6.9.

Execution starts with the [AI training benchmark spike](ai-training-benchmark-spike.md).

### Self-hosted native platform

Start with the [Linux x86_64 native preview](../packaging/README.md#try-the-morac-native-preview) after the 0.6.4 Tier A stack lands. Keep `mora build --native` as the default during the preview. The gates below order the work without changing the release numbers above or adding a dependency on the GPU residency gate.

| Gate | When to start and what proves it |
|---|---|
| **P0: `morac` owns native builds** | Start with the opt-in archive. Before switching the default on any target, verify its pinned seed and fixed point, run the [compatibility corpus](../compiler/corpus/README.md) and the training fixture with the self-built compiler, and prove that an older seed builds a compiler that can compile a new `.mr`-only feature. Publish the [support matrix](morac-support-matrix.md) and the [per-target defaults and rollback](native-compiler-defaults.md). Keep legacy modes explicit; no silent fallback. The host C compiler and linker remain in scope. |
| **P1: Native AI service** | Start after the preview lands, alongside the P0 compatibility checks. Build one CPU inference endpoint that streams results. Prove that client disconnect stops inference and frees the worker slot, queues and memory stay bounded, and shutdown drains or cancels in-flight work within a deadline. Add SQLite or a second router when a real consumer needs it. |
| **P2: Android host (0.6.5)** | **Status: ABI spike proven.** The debug APK calls `.mr` code on an API 34 emulator and a physical RMX2195 (Android 11, arm64); cancellation, no UI after dispose, ABI v1 deadline/status, host logging/assets/permission checks, and a second independent `.mr` consumer are verified ([evidence](android-abi-spike.md)). 0.6.5 shipped on 2026-12-13, including release-signed APK packaging for direct distribution; AAB/Google Play packaging remains deferred. The mobile foundation direction is NativeActivity/native_app_glue with no app Java/Kotlin ([design](mobile-foundation.md)); the Java Activity is only an ABI harness. |
| **P3: Desktop and iOS hosts (0.6.6 desktop, 0.6.8 iOS)** | Desktop first: one packaged `.mr` desktop app with real window, input and lifecycle (started with `packages/platform/ui` on Linux). Reuse only the Android host contracts that hold across targets for iOS, and verify the iOS app on simulator and device when a Mac is available. |
| **P4: Browser SDK (0.6.7)** | Use a browser-specific host adapter. Prove form events and fetch from `.mr`, with source maps, in the named browsers. This can proceed independently of iOS and desktop. WASI and native web backends have separate contracts. |

### AI capability backlog after the training spike

These are ordered follow-on spikes. They do not add 0.6.4 release gates. Keep the first pass to one real model or provider per lane and record which runtime ran it.

| Order | Gap | First proof |
|---|---|---|
| 1 | System One / Jev | Exercise one typed routing task through Jev's dedicated endpoint. Record score provenance separately from the chat-completions path; absent scores remain unknown. On labeled Indonesian inputs, report macro-F1, Brier score, error at measured coverage, and p95 latency. |
| 1 | Local embedding and retrieval | Load and run one multilingual encoder through a real local runtime; the current `llm.embed` path uses HTTP. Pin the model, query/document preprocessing, pooling, and normalization. Benchmark exact top-k retrieval on Indonesian queries with Recall@k, nDCG@k, and peak RAM before adding an approximate index. |
| 2 | STT | Transcribe a WAV file offline through a real speech backend. Measure word error rate on labeled Indonesian audio, real-time factor, and peak RAM. Add partial/final events when streaming is exercised. |
| 2 | TTS | Generate a playable WAV offline from Indonesian text, including numbers. Verify the voice model's redistribution terms separately from the engine and measure time to first audio. |
| 3 | Live voice | Combine microphone capture, voice activity detection, STT, agent response, TTS, and playback. Measure end-to-end p95 latency and verify that user speech interrupts playback. |
| 3 | Classical ML and Linux IoT | Train a small sensor classifier in Mora, export it, and run it offline on ARM64 Linux. Fit preprocessing on training data only. Report held-out macro-F1, p95 inference latency, and RAM on the device. |
| 4 | TinyML / microcontrollers | After the bare-metal platform proof, run one quantized model on a named board. Record supported operations, fixed arena size, total RAM/flash, and latency; compiling a freestanding object alone does not pass. |

### Language primitives for image/OCR-class workloads

Ordered follow-on work from the 2026-12-11 OpenCV/ddddocr gap analysis, measured against this repo. It does not add 0.6.4 release gates. The assessed consolidation target is one small binary — image decode, preprocess, ONNX inference, CTC decode — not an OpenCV port: the reference OCR stack touches only ~22 `cv2` symbols, and its default text path needs resize, grayscale, normalize, plus one inference runtime.

| Order | Primitive or package | First proof |
|---|---|---|
| P0 | `ffi.callptr` — calling a function pointer returned by `ffi.dlsym` from checker + codegen | A pure-`.mr` binding calls an ORT vtable entry and returns a value (today: `E0307`) |
| P0 | Integer tensors (`i64`/`i8`/`u8` element types) | ONNX `Shape`/`Gather`/`Reshape` index tensors hold exact values without `list[i64]` simulation |
| P1 | `math.*` f64 variants (the type exists; the builtins are f32-only) | A geometry kernel matches its f64 reference within tolerance |
| P1 | Raw `inflate`/`deflate` (today only the gzip container) | A PNG IDAT stream inflates to the reference bytes |
| P1 | Extend `packages/net/protobuf` to parse ONNX graphs, attributes, and initializers | A `common.onnx`-class model loads with named nodes in observed order |
| P2 | `packages/media` grows PNG/JPEG decode plus the measured OpenCV subset (resize, grayscale, threshold, morphology, Canny, contours, template match) | Golden test: Mora preprocess tensor matches the Python reference on 20 captcha images |
| P2 | Real ONNX inference for a bounded operator set (~20 ops), replacing the `packages/ai/onnxruntime` scaffold | End-to-end OCR text matches the reference stack on the same images; footprint measured, not estimated |

Until P2 lands, `packages/ai/onnxruntime` is a schema-only scaffold with no `extern fn` bindings; treat it as unimplemented and use a small C shim through `--link` for any production inference need.

### Category backlog

| Category | Status at 0.6.5 | Target | Proof still required |
|---|---|---|---|
| Core language, checker, `morac`, VM and desktop/server native backends | Landed | 0.6.9 hardening | Full parity pass and native runtime-error cleanup |
| Backend, daemon, HTTP, SQLite, MCP and AI-agent runtime | Landed | 0.6.9 closeout | Remaining automation/control-plane items and examples |
| Tensor, autograd, model formats, and inference/training | Partial | 0.6.9 | Mora-only text training, resume, evaluation and generation after reload; user-defined format round trip; bounded memory benchmark; GPU residency on one verified backend (0.6.4 gate, still open) |
| Web backend and SSR | Landed | 0.6.7 for the frontend | Browser-running `.mr` frontend example |
| Browser engine/viewer | Foundation | 0.6.6 | Stylesheets, selectors, text layout, events and DOM mutation |
| Desktop UI and native editors | Foundation through `webview`, `raylib`, `ui-layout` and native `.mr` `packages/platform/ui` (Linux X11 window/button/text field) | 0.6.6 | Complete native editor/viewer example and release packaging |
| Game foundation | Starter plus Raylib binding | 0.6.6 | Playable game with renderer, assets, audio, input and physics integration |
| Android | Landed: debug and release-signed APK proven on emulator CI and physical arm64 | 0.6.5 (shipped) | Remaining: AAB packaging |
| iOS | Planned target | 0.6.8 | `.a`/header integration proof on simulator and physical device |
| Freestanding/kernel and multi-OS foundations | Planned | 0.7.0 | Bare-metal and personality examples that boot or run under the documented host |
| Packages, registry and developer ecosystem | Partial | 0.6.9 | Public registry round trip, templates and externally usable examples |

The historical Phase 8 heading says `v0.7 - v1.0`. For planning, its deliverables are now assigned to the `0.7.0` completion milestone above. The explicit core boundaries remain unchanged: do not fork Chromium/Gecko, do not rebuild a complete GPU UI stack inside the compiler core, and do not promise bare-metal `no_std` MCU firmware support without an OS allocator.

---

## 1. Where Mora v0.4.0 Shines Today

1. **Fast-Starting CLI AI Agents, MCP Servers, Structured Extractors & Edge Gateways:**
   - Single-binary bundles (`mora build`) measure **`~3.74 MiB`** with full `mora-rt` (`3,917,344 B` runtime stub) or **`~1.20 MiB`** (`1,258,424 B` stub / `1,258,853 B` app bundle, `72.9%` smaller than full `4,645,408 B` `mora` CLI) with `--slim` / `--no-default-features`, paired with `6.03 ms` IDE MCP cold-start and `~6.4 MiB` Peak RSS (`6.94 ms` on Suite 1 baseline), outperforming `bun --compile` (`109.2 MB`), Node (`~79–104 MiB` RSS), and Python (`~14–60 MiB` RSS).
   - Built-in strict JSON schema validation + automatic retries (`llm.ask(prompt, Schema)`), SSE token streaming (`llm.stream`), cooperative concurrency (`spawn`/`join` without `async`/`await`), persistent HTTP/1.1 keep-alive connection pooling, multi-worker HTTP server (`http.serve`), embedded WAL SQLite + `f32` vector BLOB store (`db.*`), and first-class `mcp.*` stdio/HTTP MCP servers drastically shrink boilerplate (`44–92 LOC` vs `166–366 LOC`) with zero external dependencies.
2. **Offline CPU/GPU Tensor, Autograd & Quantized GGUF Binaries (`--native`, `--gpu`):**
   - `mora build --native` compiles `.mr` MLPs, Transformers, `impl` method pipelines, reverse-mode autograd loops, and `F32`/`F16`/`BF16`/`Q8_0`/`Q4_0`/`Q4_K` (`Q4_K_M`)/`Q6_K` GGUF loaders down to standalone **`~49.2–74 KiB`** ELF executables linking only system `libc`/`libm`/`libpthread` (or native Win32 `_beginthreadex` executables on Windows via `cl`/`clang`/`gcc`/`MORA_CC`).
   - Adding `--gpu` (`auto` / `vulkan`) lowers fused `MatMul + Bias + Activation` subgraphs (`GPU_MATMUL_FUSED`) and tensor ops onto live Vulkan 1.0 SPIR-V compute shaders (`~63.2 KiB` ELF, zero `<vulkan/vulkan.h>` dependency via `libvulkan.so.1` dynamic loading, automatic CPU AVX2/NEON fallback on `MORA_GPU=0` or headless hosts), while `--gpu=cuda` / `--gpu=metal` / `--emit-gpu` generate CUDA C++ and Metal compute kernels & runtimes.
   - With multi-core `pthread` cache-blocked GEMM + AVX2/FMA (or ARM NEON) and O(1) Arena loop resets, `--native` outperforms Mojo 1.2 single-thread SIMD, NumPy OpenBLAS, Julia cold JIT, and PyTorch CPU on local dense MLP compute while preserving compile-time tensor shape guarantees (`E0301`–`E0304`).
3. **Compile-Time Shape-Verified Kernels Exported to C & Python (`--shared`):**
   - Write matrix and Transformer kernels with shape checks in `.mr`, then export `.so` + `.h` (`--shared --emit-header`) for direct invocation from C, Rust, or Python `ctypes`.
4. **AI-Coding-Agent-First Engineering Workflows:**
   - Short context (`SKILL.md`), machine-readable `--json` diagnostics (`E0101`–`E0501`), and LSP 3.17 (`mora lsp`) allow AI coding agents to catch tensor mismatches at `mora check` time (5/5 tasks passing in blind agent evals).

---

## 2. Honest v0.4 Limitations

- **GPU Compute Scope:** Vulkan 1.0 Compute (`--gpu=vulkan` / `--gpu=auto`) executes live GPU kernels across `GPU_MATMUL_FUSED`, 2D@2D `MatMul`, and matching-shape elementwise ops; `--gpu=cuda` and `--gpu=metal` emit compilable `.cu` / `.mm` runtimes and `--emit-gpu` kernels (host compilation requires NVIDIA `nvcc` or macOS Xcode Metal SDK). Distributed multi-GPU training and high-throughput LLM serving still belong in PyTorch, JAX, or dedicated inference engines.
- **Interpreter/Native split (`E0501`):** `llm.*`, `http.sse`, `toml.parse`, `py.*`, `gguf.save`, `proc.spawn`/`ChildProc`, `os.signal_chan`, and `try`/`catch` execute in the Interpreter / Bundler (`E0501` under `--vm`/`--native`), while `str.*`, `list[T]`, `map[K, V]`, `for-in`, full `schema`, `enum` (including recursive ASTs via `list[Self]`/`map[K, Self]`), `impl` blocks/methods (`Type::fn`, `self`, `var self`), `Option[T]`, `Result[T, E]`, exhaustive `match`, postfix `?`, `fs.*`, `os.{args, exit, pid, chmod}`, `proc.run`/`ProcResult`, `io.{eprint, read_line}`, `time.*`, `crypto.*`, `json.*`, `db.*`, `l2_norm`/`cosine_sim`/`topk`, `mcp.*`, `http.{serve, get, post, get_json, request}`, `spawn`/`join`, `chan[T]`/`select`, `sync.mutex`/`Mutex[T]`, `unix.*`, and C-ABI FFI (`extern fn`, `Ptr`, `ffi.*`, `[native]`) compile directly to standalone C99 via `--native`.
- **Daemon & Systems Orchestration Scope (Phase 4 Complete):** Stage 0.1 (`map[K, V]`, `proc.run`, `os.args`/`os.exit`, `str` byte ops), Stage 0.2a (`--native` C99 for `str.*`, `list[T]`, `for-in`, full `schema`), Stage 0.2b (`--native` C99 for `map[K, V]`, `fs.*`, `os.{args, exit}`, `proc.run`, `io.{eprint, read_line}`), Stage 0.2c (`--native` C99 for `enum`, `Option[T]`, `Result[T, E]`, exhaustive `match`, postfix `?`), Stage 1 (`compiler/`, pure-Mora self-hosting `morac` passing 3-stage fixed-point bootstrap), Stage 2a (`morac` compile-time `f32[...]` tensor shape algebra `E0301`-`E0305`, NN/Transformer kernels, reverse-mode autograd, and `F32`/`F16`/`BF16`/`Q8_0`/`Q4_0`/`Q4_K`/`Q6_K` GGUF reader), Stage 2b (`morac fmt`, `morac test`, `morac run`, and `mora.toml`/`mora.lock` `path` + `git` dependency resolution across 13 `.mr` modules), Stage 2c (`morac` parity for `0o`/`0x` integer literals, `os.pid()`/`os.chmod()`, and `mora-pkg-v1` remote registry dependency resolution with SHA-256 verification and offline cache), Stage 3a (`proc.spawn` / `ChildProc` non-blocking line-by-line stdio pipes, timeouts, and process-group `kill()`), Stage 3b (`chan[T]` typed channels + fair cancel-safe `select`), Stage 4a (`os.{chmod, pid, signal_chan}` & `unix.*` domain sockets), Stage 4b (`http.request`, `http.sse`, `Request`/`Response` headers), Stage 4c (`llm.chat` multi-turn tool calling, `toml.parse`, `Option[T]` JSON/TOML schema decoding), and Stage 4d (`mora publish` / `mora pkg publish`, `mora pkg add --version [--registry]`, and `mora-pkg-v1` SHA-256 cache/lockfile verification) are all complete.

---

## 3. Roadmap Status & Next Upgrades

### Phase 1: AI Second Brain, First-Class MCP Server & Production Agent Stdlib (Complete)
- **Completed: First-Class MCP Server Primitives (`mcp.*` & `io.*`):** Built-in `mcp.tool`, `mcp.serve_stdio`, and `mcp.serve_http` (`src/mcp.rs`) with automatic JSON `inputSchema` generation from Mora `schema` definitions, plus `io.read_line` and `io.eprint`.
- **Completed: Top-K Vector Retrieval & Cosine Similarity:** Builtins `topk(scores, k)`, `l2_norm`, and `cosine_sim` (`src/tensor.rs`) plus 1D tensor indexing `scores[idx]`.
- **Completed: Embedded SQLite & Hybrid Vector/Metadata Store (`db.*`):** Built-in bundled `rusqlite` WAL database and raw `f32` vector BLOB store (`db.exec`, `db.exec_params`, `db.query`, `db.query_params`, `db.put_vec`, `db.get_vec`, `db.load_vecs`, `db.vec_keys`, `db.delete_vec` in `src/db.rs`).
- **Completed: Knowledge-Vault Text, Directory & Time Stdlib:** `str.*` (`split`, `contains`, `starts_with`, `ends_with`, `lower`, `upper`, `trim`, `replace`, `slice`, `join`), `fs.{list_dir, mkdir, remove, is_dir}`, and `time.{now_ms, sleep_ms}`.
- **Completed: SSE Token Streaming, Persistent HTTP Keep-Alive Pool & Multi-Worker HTTP Server:** `llm.stream` SSE incremental streaming (stdout + per-token callbacks + `spawn`/`join` + `https://` fallback), shared client keep-alive socket pooling (`MAX_IDLE_PER_HOST = 8`, `30s` TTL), and multi-worker `http.serve` / `mcp.serve_http` (`workers: i64` or `MORA_HTTP_WORKERS`) with persistent keep-alive loops (`src/runtime.rs`, `src/interpreter.rs`).
- **Completed: Benchmark Suite #3 (AI Second Brain + MCP Server):** Cross-language 5-language / 8-target comparison ([`examples/compare/mcp/README.md`](../examples/compare/mcp/README.md)) proving `6.03 ms` cold start in `92` code LOC with `100%` Top-K parity.

### Phase 2: GGUF K-Quants, Native Autograd & GPU Compute Backend via Mora IR (Complete)
- **Completed (Sprint 1): Expanded GGUF K-Quant Kernels (`Q4_K` / `Q4_K_M` & `Q6_K`):** Exact 256-element super-block dequantization and encoding across Rust (`src/gguf.rs`), Bytecode VM (`--vm`), and conditional C99 AOT (`src/codegen_native.rs`).
- **Completed (Sprint 1): Native-Compiled Autograd (`--vm` & `--native`):** Lowered `autograd.*` primitives and constant `json.parse("<lit>", f32[...])` tensor literals into Mora IR (`src/ir.rs`), Arena Planner (`src/arena_planner.rs`), Bytecode VM (`src/vm.rs`), and conditional `C99_AUTOGRAD_RUNTIME` (`src/codegen_native.rs`) with O(1) tape resets across epochs (`examples/train_xor.mr` converges identically across all 3 backends).
- **Completed (Sprint 2): GPU Offloading (Vulkan Compute / CUDA / Metal) via Mora IR (`src/gpu.rs`):** Fuses `MatMul + Bias + Activation` subgraphs (`GpuMatmulFused`) in Mora IR, embeds validated SPIR-V 1.0 compute shaders with a zero-header dynamic `libvulkan` runtime & persistent mapped device buffers (`--gpu=vulkan` verified live on Intel HD Graphics 520 with `MORA_GPU=0` CPU fallback parity), and emits standalone CUDA (`.cu`) & Metal (`.metal`/`.mm`) compute kernels & runtimes (`--gpu=cuda`, `--gpu=metal`, `--emit-gpu`).

### Phase 3: Slim `mora-rt` Runtime Split, Package Manifest & Richer LSP (Complete)
- **Completed (Sprint 1): Dedicated `mora-rt` Bundle Binary Split (`--slim`, `--runtime`):** Decoupled `clap`, `lsp.rs`, `fmt.rs`, `codegen_native.rs`, `gpu.rs`, `ir.rs`, `arena_planner.rs`, and `vm.rs` into feature-gated `src/bin/mora_rt.rs`, producing a `3,917,312 B` (~3.74 MiB) full runtime stub (with TLS + SQLite) and `1,258,424 B` (~1.20 MiB, `73.5%` smaller than `4,751,424 B` `mora`) ultra-slim stub with `--no-default-features`.
- **Completed (Sprint 1): Native Package Manager & Manifest (`mora.toml` / `mora.lock`):** Added `mora init`, `mora pkg {list, check, add, lock}` (pure-Rust TOML parser + deterministic SHA-256 lockfile in `src/manifest.rs`), named imports (`import "pkg"` / `import "pkg/sub"`) alongside `./path.mr`, and default project entry discovery across `check`, `run`, `build`, and `ir`.
- **Completed (Sprint 2): Richer LSP 3.17 Intelligence (`src/lsp.rs`):** Added cross-file `references`, `prepareRename`/`rename` (local shadowing-safe + workspace-wide `fn`/`schema`), `workspace/symbol`, package-aware `import "pkg"` definition jumps, quick-fix `codeAction` edits (`E0301`–`E0304`, `E0308`), and full `semanticTokens` aligned with [`DESIGN.md`](../DESIGN.md).

### Phase 4: Systems & Daemon Orchestration (`v0.3` Complete)
Expanding Mora from single-shot AI agents and MCP servers into self-hosting toolchain & always-on daemon/process orchestrators:
1. **Stage 0.1 (Complete on `main`): Bootstrap & Core OS Primitives (`map[K, V]`, `proc.run`, `os.*`, `str` Bytes):** Added ordered CoW `map[K, V]` (`str`/`i64`/`bool` keys, `.get`/`.has`/`.remove`/`.keys`/`.values`/`.len`, `json.parse`/`stringify`), `ProcResult` & synchronous `proc.run(cmd, args, [env])`, `os.args()` / uncatchable `os.exit(code)`, unified `mora run ... -- <args>` + bundled arg forwarding, and `str.byte_at`/`str.from_byte`.
2. **Stage 0.2a (Complete): Native C99 AOT for `str.*`, `list[T]`, `for-in` & Full `schema` (`src/ir.rs`, `src/codegen_native.rs`, `src/arena_planner.rs`):** Conditional `C99_SYS_RUNTIME` (0 overhead if unused) adding CoW `list[T]`, `for item in xs`, arbitrary chained `s.items[i].field = v` mutation, deep structural `==`/`!=`, `Value::Display`-exact formatting, topological schema ordering, and all 12 `str.*` stdlib primitives in standalone native binaries (`--native`).
3. **Stage 0.2b (Complete): Native C99 AOT for OS/Process/Map Compiler Subset (`src/ir.rs`, `src/codegen_native/`, `src/arena_planner.rs`, `src/vm.rs`, `src/diagnostic.rs`):** Sorted CoW `MoraMap` (`str`/`i64`/`bool` keys, `.get`/`.has`/`.remove`/`.keys`/`.values`/`.len`, nested CoW container & schema mutations), conditional `C99_OS_RUNTIME` (`fs.*`, `os.{args, exit}`, `io.{eprint, read_line}`, POSIX `proc.run` + `ProcResult` with multiplexed `poll()` pipes & custom `env`), and clean `E0501` gating on `--vm`.
4. **Stage 0.2c (Complete): Native C99 AOT for `enum` / `Option[T]` / `Result[T, E]` / Exhaustive `match` & Postfix `?` (`src/parser.rs`, `src/checker/`, `src/interpreter/`, `src/bundler/`, `src/ir.rs`, `src/codegen_native/`, `src/fmt.rs`, `src/lsp/`):** Added postfix `?` error/option propagation across all backends (bypassing `try/catch`) and full native C99 support for recursive AST enums (`list[Self]`/`map[K, Self]`), `Option[T]`, `Result[T, E]`, exhaustive `match`, CoW structural helpers (`mora_mark_shared_*`/`mora_eq_*`/`mora_fmt_*`), `Tensor` promotion into `g_mora_sys_arena`, and direct by-value cycle + `--vm` `E0501` gating.
5. **Stage 1, Stage 2a, Stage 2b & Stage 2c (Complete): Self-Hosting Mora Compiler `morac` (`compiler/`, `tests/integration.rs`):** Built the standalone 13-module Mora compiler (`token.mr`, `lexer.mr`, `ast.mr`, `parser.mr`, `manifest.mr`, `loader.mr`, `shapes.mr`, `checker.mr`, `runtime_c.mr`, `runtime_tensor_c.mr`, `codegen_c.mr`, `fmt.mr`, `main.mr`) compiled via `mora build --native` that reproduces itself identically (`stage2.c == stage3.c`) across a 3-stage bootstrap, compiles tensors (`f32[...]` + symbolic algebra `E0301`-`E0305`), NN/Transformer kernels, reverse-mode autograd (`examples/train_xor.mr`), and quantized GGUF (`Q8_0`/`Q4_0`/`Q4_K`/`Q6_K`, `examples/tiny_llm`) natively via `morac_stage2` (`p21_`), provides `morac fmt`, isolated `morac test`, `morac run`, and `mora.toml`/`mora.lock` `path` + `git` dependency resolution (`p22_`), and reaches Stage 2c parity with `0o`/`0x` integer literals, `os.pid()`/`os.chmod()`, and `mora-pkg-v1` registry dependency resolution with SHA-256 lockfile verification and offline cache (`p30_`).
6. **Stage 3a (Complete): Subprocess Bidirectional Pipe Management (`proc.spawn` & `ChildProc`):** Added non-blocking line-by-line `stdin`/`stdout`/`stderr` streaming pipes (`pid`, `is_alive`, `write`, `write_line`, `close_stdin`, `read_line`, `read_stderr_line`, `try_read_line`, `wait`, `kill`), timeout guards, zero-`unsafe` process-group `kill()` / `Drop` cleanup, V2 bundle support, LSP 3.17 completions/hover, and `E0501` gating on `--vm`/`--native` (`p23_`).
7. **Stage 3b (Complete): Multi-Channel Concurrency (`chan[T]` & `select`):** Added typed FIFO channels (`chan([cap])`, `chan.new(T, [cap])`, `.send`, `.try_send`, `.recv([timeout_ms])`, `.try_recv`, `.close`, `.is_closed`, `.len` / `len(ch)`) with cancel-safe `tokio::sync::Notify` backpressure and fair round-robin `select` across channels, `ChildProc` stdout/stderr pipes, `timeout(ms)`, and `default`, plus V2 bundle codec tags (`19`/`15`/`18`), formatter, LSP 3.17 docs/completions, and `E0501` gating (`p24_`).
8. **Stage 4a (Complete): OS Controls, Signals & Unix Domain Sockets (`os.{chmod, pid, signal_chan}` & `unix.*`):** Added `0o`/`0x` integer literals, `os.pid()` / `os.chmod(path, mode)` across Interpreter/Bundler/`--native` C99, zero-`unsafe` `os.signal_chan(signals)` (`SIGINT`, `SIGTERM`, `SIGHUP`, `SIGUSR1`, `SIGUSR2`) via `tokio/signal`, and `UnixListener`/`UnixStream` (`unix.listen`, `unix.connect`, `.accept([timeout_ms])`, `.read_line([timeout_ms])`, `.write`, `.write_line`, `.close`, `.path`, plus cancel-safe `select` integration), V2 codec tags (`20`/`21`/`16`/`17`/`5`), LSP 3.17 docs/completions, and `E0501` gating (`p25_`).
9. **Stage 4b (Complete): Generic HTTP Headers & SSE Client (`http.request`, `http.sse`, `Response.headers`):** Added `HttpResponse.headers: BTreeMap<String, String>`, `http.request(method, url, [headers], [body], [timeout_ms]) -> Response` (validates tokens/CRLF, redacts sensitive headers, returns any status incl. 3xx/4xx/5xx, supports `--slim`), `http.response(status, ct, body, [headers])`, `Request.headers` / `Response.headers` / `Response.header(name)`, and WHATWG `http.sse(url, [headers], [body], [method]) -> chan[map[str, str]]` with cancel-safe `events.close()`, LSP 3.17 docs/completions, and `E0501` gating (`p26_`).
10. **Stage 4c (Complete): Multi-Turn Tool Calling & TOML Stdlib (`llm.chat`, `toml.parse`, `Option[T]` JSON/TOML):** Added pure-Rust TOML 1.0 parser (`toml.parse(raw, TargetType)` in [`src/manifest.rs`](../src/manifest.rs)), `Option[T]` optional field support in `schema_to_json_schema`/`json_value_to_mora_value`, `llm.chat(messages, [tools], [options]) -> map[str, str]` with schema-based or JSON tool calling, LSP 3.17 docs/completions, and `E0501` gating (`p27_`).
11. **Stage 4d (Complete): Remote Package Registry (`mora publish`, `mora pkg add --version`):** Added deterministic `mora-pkg-v1` package bundling/unpacking (`src/manifest.rs`) with path-traversal/size checks and canonical bundle SHA-256 verification pinned in `mora.lock`, offline cache (`MORA_PKG_CACHE` / `~/.mora/pkg/registry`), HTTP transport (`MORA_REGISTRY_URL`, `MORA_REGISTRY_TOKEN`), and `mora publish` / `mora pkg publish` (`--dry-run`, `--no-verify`, `--json`, `p28_`).

---

### Phase 5: Ecosystem, Developer Experience & Language Ergonomics (`v0.4` Complete)
Building on completed Phase 1-4 core capabilities to improve everyday ergonomics, turnkey starters, self-hosted registry ops, and Windows native AOT parity:
1. **Priority 1 (Complete): `mora init --template` Presets & Node 24 CI Modernization (`src/manifest.rs`, `src/cli.rs`, `.github/workflows/`, `tests/integration.rs`):** Added `--template <default|agent|mcp|daemon|tensor>` starter scaffolding generating idiomatic, formatted (`mora fmt --check` clean) `mora.toml` + `src/main.mr` + unit test starters across AI agents, MCP servers, systems daemons (`select` + `chan[T]` + `os.signal_chan` + `toml.parse`), and shape-checked native tensors (`p31_`), plus upgraded GitHub Actions workflows (`checkout@v5`, `setup-node@v5`, `upload-artifact@v6`, `download-artifact@v7`, `github-script@v8`) to Node 24.
2. **Priority 2 (Complete): `mora-registry` Production Deployment Pack (`registry/`):** Added `registry/Dockerfile`, hardened `systemd` unit (`registry/deploy/mora-registry.service`), configurable `max_body_bytes` (`413`) and rolling 60s `publish_rate_limit` (`429` + `Retry-After`) guards, and HTML/JSON index on `GET /` (`registry/src/web.mr`, `p29_`).
3. **Priority 3a (Complete): Native Win32 Threading & Windows C Compiler Driver (`src/codegen_native/`):** Replaced unconditional `<pthread.h>`/`<unistd.h>` in [`preamble.c`](../src/codegen_native/runtime/preamble.c) with `_WIN32` (`_beginthreadex`, `InitOnceExecuteOnce`, `__declspec(dllexport)`) vs POSIX guards, and updated `driver.rs` to auto-detect `cl` (MSVC), `clang`, `gcc`, or `MORA_CC` with platform-correct compiler flags.
4. **Priority 3b (Complete): `v0.4.0` Language Ergonomics (`impl` & Methods on `schema` / `enum`):** Added `impl Target { ... }` blocks supporting associated functions (`Type::fn(...)`), immutable methods (`fn m(self, ...)`), mutating methods (`fn m(var self, ...)` with copy-in/copy-out write-back across nested fields, indexed list elements, early `return`, and postfix `?`), `Self` resolution, user method names shadowing built-ins cleanly, and symbolic tensor shape unification (`f32[B, ...]`) across Lexer, Parser, Checker, Interpreter, V2 Bundler, IR/Arena Planner/GPU/Bytecode VM, Native C99 AOT, Formatter, LSP 3.17, and self-hosted `morac` (`p32_`).
5. **Priority 4 (Homebrew Live / AUR Ready): Public Package Manager Channels:** Published [`MuaraAI/homebrew-tap`](https://github.com/MuaraAI/homebrew-tap) (`brew install muaraai/tap/mora` via [`packaging/homebrew/mora.rb`](../packaging/homebrew/mora.rb) `v0.4.0`) and generated/verified [`packaging/arch/PKGBUILD`](../packaging/arch/PKGBUILD) + [`packaging/arch/.SRCINFO`](../packaging/arch/.SRCINFO) via `makepkg` for AUR `mora-bin` (ready for AUR SSH push).
6. **Priority 5 (Complete): Production Server & Second-Brain Stdlib Primitives (`v0.5` Preparation):** Added `crypto.{sha256, ct_eq, random_hex, uuid4}` (backed by pure-Rust SHA-256 + `getrandom`), `time.now_iso()`, `http.query_param(query, key) -> Option[str]`, `mcp.dispatch_jsonrpc(body, name, ver) -> str` for single-port REST + auth + MCP servers under `http.serve`, and scoped vector loading `db.load_vecs_by_keys(path, table, keys)` (`f32[?N, ?D]`), with full LSP 3.17 completions/hover and `E0304`/`E0501` parity (`p33_`).

---

### Phase 6: AI + General-Purpose Systems, CLI & Daemon Language (`v0.5` Complete)
Unifying Mora into a fast-starting, memory-safe AI-native and general-purpose systems language capable of building CLI tools, background daemons, multiplexers, gateways, proxies, and RAG/agent orchestrators end-to-end:

1. **Priority 1 (Complete - PR #41, #42, #43): Native AOT Stdlib, Adaptive Arena & Windows Parity:** Added Native AOT C99 implementations for `time.*`, `crypto.*`, `json.*`, `db.*`, `mcp.*`, and multi-worker `http.serve` (`p34`-`p36`), modularized core compiler modules with cached native runtime object builds and adaptive arena sizing (`#41`, `#42`), and delivered first-class Windows Native AOT parity + Cross-OS GitHub CI (`#43`).
2. **Priority 2 (Complete - PR #44): First-Class C-ABI FFI & Native Manifest Linking:** Added opaque `Ptr`, flat C-ABI `schema` marshaling, `ffi.{null, is_null, to_int, from_int, callback}`, and `[native]` linking configuration in `mora.toml` (`p37`), unlocking direct zero-glue bindings to `libghostty-vt`, `libtree-sitter`, `whisper.cpp`, `ffmpeg`, `onnxruntime`, and `stable-diffusion.cpp`.
3. **Priority 3 (Complete - PR #45): Native AOT Concurrency, `Mutex[T]`, Unix Domain Sockets & HTTP/HTTPS Client:** Added OS-thread `spawn`/`join` (`pthread` / `_beginthreadex`), reentrant `sync.mutex(init)` / `Mutex[T]`, bounded/unbounded `chan[T]`, atomic round-robin `select` across channels and IPC FDs (`poll()` + wakeup pipe on POSIX, condvar + `select()` on Win32), cross-platform `AF_UNIX` `unix.listen` / `unix.connect`, Native AOT HTTP/HTTPS client (`http.{get, post, get_json, request}` via WinHTTP on Windows and lazy `dlopen` OpenSSL on POSIX), thread-safe `MoraArena`, and daemon spare-slab trimming in `mora_arena_reset` (`p38`).
4. **Priority 3.5 (Complete - PR #46): `mora-fast`, Content-Addressed Build Store & Direct x64 PE64 Backend:** Added the zero-dependency `mora-fast` binary, content-addressed `~/.mora/store` (`bin/`, `obj/`, `idx/` + `.stat` checks) with cached C object reuse, a direct Windows x86-64 PE64 backend (`--x64` for scalar/struct targets without GCC/MSVC/LLVM), and frontend hot-path optimizations (`wyhash64`, 8-byte SoA compact lexer, zero-clone `Parser::bump`, `ScopeStack`, `check_fast`, single-pass module scanning).
5. **Priority 4a (Complete - Pillar 4a): Binary Primitives (`Bytes` + Bitwise) & Deterministic `defer`:** Added complete `i64` bitwise operators (`&`, `|`, `^`, `~`, `<<`, `>>` with `0..63` bounds checks), zero-copy CoW `Bytes` slices/buffers, `fs.{read_bytes, write_bytes}`, `hex`/`base64`/`base64url` codecs, and lexical block-scoped LIFO `defer` across fallthrough, `return`, `break`, `continue`, and `?` (`p39`, full Interpreter/VM/Native AOT parity).
6. **Priority 4b (Complete): Compiler DX, Pre-Release Channels, `fs.{file_size, rename}` & Store Hardening:**
   - **CLI Quick Wins:** `mora build --gui` (Windows GUI subsystem `-mwindows` / `/SUBSYSTEM:WINDOWS` without a console window), `fs.{file_size, rename}` across Interpreter/VM/Native AOT, `mora doctor` (single-line `pass/warn/FAIL` checks), `mora build --timings` (lex/parse/check/IR/arena/emit/cc + store hit breakdown), and `mora size`/`bloat` (ELF64, PE, Mach-O 64, Wasm section breakdown & baseline delta).
   - **Pre-Release Channels & Self-Update:** First-class `-dev`/`--nightly` GitHub pre-releases (via `release.yml`), `install.sh [--dev|--nightly]` + `mora self-update [--dev|--nightly|--check]` with automatic `SHA256SUMS.txt` verification.
   - **Store Hardening & Graceful Fallback:** `mora store verify` (rehash & quarantine corrupt artifacts), CoW reflink cloning (`FICLONE` on Linux / `clonefile` on macOS with copy fallback), and automatic per-file/per-feature fallback from `--x64` to cached C99 with a concise warning.
7. **Priority 5 (Complete): Production Crypto, Regex, Formats & Native AOT `proc.spawn` / Signals:**
   - **Production Crypto, Regex & Config Formats:** `crypto.{hmac_sha256, aes_gcm_encrypt, aes_gcm_decrypt, jwt_sign, jwt_verify, sha1}`, `regex.*` (`is_match`, `match`, `find`, `find_all`, `replace`, `captures`) across Interpreter and Native AOT, `toml.parse` Native AOT parity, `yaml.parse`, and `gzip`/`zip` archive utilities.
   - **Native AOT Signals & Streaming Subprocesses:** Native AOT `os.signal_chan` (`SIGWINCH`, `SIGINT`, `SIGTERM`, `SIGUSR1`, `SIGUSR2`, `SIGHUP`, `SIGCHLD`) and streaming non-blocking `proc.spawn` / `ChildProc` Native AOT parity (line-by-line stdout/stderr, `select`, `.wait()`, and `.kill()`).
8. **Priority 6 (Complete - Batch 1–7, PR #47–#52+): Streaming HTTP, Extended Crypto, Binary Stdio, Raw Sockets (`net.*`) & WebSocket (`ws.*`):**
   - **Streaming HTTP, Binary/Multipart & Native SSE:** `http.download` with HTTP `Range` pause/resume, `http.get_bytes` / `http.post_bytes`, `http.multipart_encode` / `http.multipart_parse`, and Native AOT `http.sse` streaming client parity integrated with `select`.
   - **Stateful HTTP, Binary Stdio & Extended Crypto:** Non-blocking streaming `http.serve` & SSE passthrough (`http.sse_response`), stateful HTTP client (`http.request_ex` with `follow_redirects`, HTTP `CONNECT` & `socks5://` proxies, `ca_bundle`, `timeout_ms`, plus `http.parse_cookies` / `http.cookie_header`), byte-level stdio framing (`io.read_exact` / `io.write_bytes`), and extended `crypto.*` (`hkdf_sha256`, `pbkdf2_sha256`, `scrypt`, `argon2id`, `aes_cbc_encrypt`, `aes_cbc_decrypt`, `p256_keypair`, `p256_sign`, `p256_verify`, `p256_ecdh`).
   - **Raw Sockets (`net.*`) & WebSocket (`ws.*`):** Raw TCP/UDP sockets (`net.*`) and RFC 6455 full-duplex WebSocket client/server (`ws.*`) integrated into `select` for CDP/BiDi browser drivers, realtime audio/log streaming, and wire-protocol DB clients.
9. **Priority 7 (Complete): Terminal, PTY & Native OS File Watcher:**
   - **Terminal & PTY:** `term.*` raw terminal mode (`termios`, alternate screen, terminal dimensions, raw key/mouse event parsing) and `pty.*` pseudo-terminals (POSIX `posix_openpt` PTYs integrated cleanly into `select` via `pty.output`, plus `pty.resize`, `pty.child_pids` inspection, `pty.wait`, and `pty.kill`).
   - **Native OS File Watcher & Parallel Traversal:** Cross-platform `fs.watch`, non-polling `mora watch` via native Linux `inotify` (zero-CPU idle wait with backoff fallback elsewhere), and `fs.walk_parallel` multi-thread directory traversal.
10. **Priority 8 (Complete): Generics & Interfaces/Traits, Advanced C-ABI FFI, AI Telemetry & Ecosystem Packages:**
    - **Generics & Interfaces/Traits:** `trait` declarations, `impl Trait for Type` signature/self conformance verification, parametric generic schemas/functions/impls (`schema Box[T]`, `impl[T] Box[T]`, `fn id[T]`) with trait bounds (`[T: Trait]`), and compile-time AST monomorphization with full Interpreter and Native AOT C99 parity.
    - **Advanced C-ABI FFI & Static Library Export:** `mora build --staticlib` (`.a` + `.h` export for embedding Mora in-process inside Rust/C hosts), `ffi.dlopen` / `ffi.dlsym` / `ffi.dlclose`, and zero-copy `ffi.bytes_ptr` / `ffi.bytes_from_ptr` marshaling.
    - **AI/Systems Bridge:** `sys.hardware()` telemetry (CPU cores, RAM, VRAM, CUDA/Metal/Vulkan availability), `fs.mmap` + standard `safetensors` checkpoint I/O (`safetensors.{read_header, load_bytes, save}`), and fast BPE tokenization (`tok.{encode, decode}`).
    - **Official C-FFI & Wire-Protocol Starter Packages:** Reference packages in `examples/packages/` for `redis`, `postgres`, `treesitter` (`libtree-sitter`), `ghostty_vt` (`libghostty-vt`), `whisper` (`whisper.cpp`), and `ffmpeg`.
11. **Security Hardening (`v0.5.0` Pre-Release, Complete):**
    - Checked arithmetic overflow guards in C99 `mora_tensor_alloc` (`preamble.c`), `mora_gguf_load` (`gguf.c`), `mora_sb_reserve` (`sys.c`), and HTTP chunked decoder (`http.c`).
    - Private `0700` per-invocation worker directories with `O_CREAT|O_EXCL` and SHA-256 verification in `src/hybrid.rs`.
    - GGUF Rust metadata recursion depth cap (`<= 8`) and bounded pre-allocations (`src/gguf.rs`), plus 64 MiB decompression output cap for `gzip`/`zip` (`src/archive.rs`).
    - Upgraded bundled SQLite (`rusqlite 0.43.0` / `libsqlite3-sys 0.40.0`, fixing `RUSTSEC-2026-0459` / `CVE-2026-119375`), `Content-Type` CRLF validation, HTTP server `Transfer-Encoding` & duplicate `Content-Length` rejection, safe `127.0.0.1:port` default bind for `:port`, generic 500 error body, and optional `MORA_MCP_TOKEN` bearer auth.

---

### Phase 7 (`v0.6`): Production Backend/Systems Core, Self-Hosting Cutover, ML/GPU & Web/Desktop Tracks
Once the v0.5 general-purpose systems and streaming networking core is stable, expand along five tracks (incorporating Mira, BLA, REA, and FastSD CPU gap analyses):
- **Self-Hosting Cutover (`morac` Stage 3 - Building Mora in Pure Mora):**
  - **Milestone 7.1 (Complete - PR #57):** 3-stage deterministic fixed-point bootstrap (`scripts/bootstrap-morac.sh`: `morac_s2.c == morac_s3.c`) and zero-Rust `morac Self-Hosting CI` (~55s using Stage 0 `v0.5.0`).
  - **Milestone 7.2 (Complete - PR #58-#61):** `MORA_OPT=-O0` fast dev mode, bitwise operators, `0b` binary literals, LIFO `defer`, CoW `Bytes` + binary `fs.{read_bytes, write_bytes}`, C-ABI FFI (`extern fn`, `Ptr`, `ptr.*`, `Bytes.as_ptr()`, `--link`, `--shared`), and Generics & Traits (`trait`, `impl Trait for Type`, `compiler/src/monomorph.mr`).
  - **Milestone 7.3 (Complete - PR #63):** Cross-OS C driver (`cl`/`lib`/`cc`/`ar`), `--staticlib` emission, `morac doctor` toolchain probe, and Linux + macOS zero-Rust `morac Self-Hosting CI`.
  - **Milestone 7.4 (Complete - PR #64):** Official Stage 3 self-hosting cutover (`morac 0.6.0-dev`), `scripts/build-morac.sh` zero-Rust local self-rebuild, and zero-Rust PR fast-path in `.github/workflows/ci.yml`.
- **Production Backend, Binary & Agent-Tooling Core (Track 1):**
  - **Binary I/O & Crypto Completeness (PR #65-#66, Ed25519):** Endian-aware `bytes.{read_u8, read_u16_le/be, read_u32_le/be, read_u64_le/be, read_f32_le/be, read_leb128, write_u16/u32/u64_le/be, write_f32_le/be, patch}` and pure-C99 `crypto.{sha256, sha512, blake2b, random_bytes, ed25519_keypair, ed25519_keypair_from_seed, ed25519_sign, ed25519_verify}`.
  - **Safe Filesystem, `path.*` & Process Tree Control (PR #65-#67):** `path.{join, dirname, basename, extension, normalize, relative, canonicalize}`, `fs.{glob, stat, lstat, copy, temp_dir, atomic_write, atomic_write_bytes}`, and `proc.{spawn_ex, pid, write_stdin, close_stdin, read_stdout, read_stderr, read_stdout_line, wait, kill_tree}`.
  - **MCP Client & Protocol Completeness (PR #68 - `packages/ai/mcp`):** Pure-`.mr` `McpStdioClient`, `McpHttpClient`, and `McpServer` (`initialize`, `ping`, `tools/*`, `resources/*`, `prompts/*`, `notifications/progress`, `cancel`, `close`).
  - **Production Backend Ergonomics & Packages (PR #69, `redis`, `postgres`, `html`):** Pure-`.mr` `HttpRouter` + OpenAPI 3.1.0 export, stateful `CookieJar`, `RetryPolicy`, typed `CliApp`, `packages/net/redis`, `packages/net/postgres`, and `packages/ui/html` (HTML tokenizer/DOM + CSS selectors).
- **Modular 5-Pillar Pure-`.mr` Runtime Packages (`packages/*`):**
  - **Pillar 2 AI Runtime (`packages/ai/mcp` - PR #68, `packages/ai/onnxruntime`):** Pure-`.mr` JSON parser/serializer + MCP protocol server & stdio/HTTP clients, plus `InferenceBackend` trait + `OrtSession` C-ABI tensor marshaling.
  - **Pillar 3 Media Runtime (`packages/media`):** Pure-`.mr` WAV/PCM16 audio codec & DSP (`gain`, `slice`, `mix`), 24-bit RGB BMP codec (`crop`, `resize_nearest`, `image_to_f32_list`), and non-destructive `MediaTimeline`.
  - **Pillar 4 Application Runtime (`packages/cli`, `packages/net/http` - PR #69):** CLI parser, HTTP router/OpenAPI, `CookieJar`, and `RetryPolicy`.
  - **Pillar 5 Workflow Runtime (`packages/ai/workflow` - PR #70):** Durable atomic-checkpoint `WorkflowEngine` with idempotent enqueue, DAG `depends_on`, exponential backoff retry, dead-letter queue, and crash recovery.
- **ML/Training & Inference Track:** Native low-precision and quantized dtypes (`f16`, `bf16`, `int8`, `int4`), fused CUDA/Metal/Vulkan kernels (GEMM, FlashAttention, RMSNorm, SwiGLU, RoPE, plus Diffusion `Conv2D`, `ConvTranspose2D`, `GroupNorm`, `Upsample`/`Interpolate`, `Reshape`/`Permute`/`Concat`/`Split`), AdamW with cosine LR scheduling, AMP, gradient clipping, and official C-FFI inference runtime adapter packages (`stable-diffusion.cpp`, `openvino`, `onnxruntime`) over `ffi.*` + `trait`.
- **Direct Multi-Arch Native Backend & Packaging Track:** Expand Mora's zero-GCC/zero-LLVM direct backend (building on `codegen_x64` PE64) with SSA optimizer passes (`mora-opt`), Linux ELF (`x86-64`/`AArch64`), macOS Mach-O (`arm64`), and `Wasm` object emitters, alongside `mora test --fast` (isolated parallel test runner), `mora dist`, and `mora docker` multi-stage cache generation.
- **Web & Desktop Track:** Secondary `Mora -> WASM` compilation target (for browser extensions and interactive web dashboards), `PNG`/`JPEG`/`WebP` image decode/encode + resize/crop + image <-> `f32[...]` tensor conversion, Win32/COM FFI ergonomics (`UTF-16` string helpers and `out-ptr` marshaling), alongside official C-FFI packages for lightweight WebView shells, Audio I/O & DSP (PCM/WAV, mic capture, speaker playback), and OS screen capture/input automation.

#### 5-Pillar Modular Platform Architecture (`v0.6` -> `v1.0`, Apache-2.0)
Mora evolves as an AI-first general-purpose application platform with a small compiler core and five modular runtime/package pillars (avoiding `async`/`await` function coloring by building on Mora's existing `spawn`/`join`/`chan[T]`/`select` concurrency):
1. **Mora Developer Platform:** `morac` self-hosting compiler, Bytecode VM, Native C99/direct AOT, C-ABI FFI, LSP 3.17, formatter, test runner, and `mora.toml`/`mora.lock` package ecosystem.
2. **Mora AI Runtime:** `llm.*`, `mcp.*`, `autograd.*`, `gguf`, `safetensors`, `bpe`, static tensor shape checking, plus modular `.mr`/FFI adapters for multimodal, speech/ASR, vision, and inference engines.
3. **Mora Media Runtime:** Modular `.mr` packages over `Bytes` + streaming I/O + C-ABI FFI for audio, video, image decode/encode, codecs, non-destructive timelines, and rendering without bloating the core compiler.
4. **Mora Application Runtime:** `http.*`, `ws.*`, `net.*`, `db.*` SQLite/vectors, `crypto.*`, `regex.*`, `toml`/`yaml`, plus modular `.mr` web router/middleware, storage, and security packages.
5. **Mora Workflow Runtime:** Built on `spawn`/`join`/`chan[T]`/`select` + cancellation tokens + streaming I/O, plus modular `.mr` packages for durable SQLite-backed jobs, workers, scheduling, retries, and crash recovery.

#### Core Compiler Scope Boundaries
- Mora solves C/C++ ecosystem integrations via first-class C-ABI FFI (`[native]`, `extern fn`, `Ptr`, callbacks) and WASM/WebView targets rather than absorbing massive third-party engines into the compiler core.
- Out-of-scope for the core compiler: forking or rewriting full browser engines (Chromium/Gecko), writing a custom GPU UI rendering stack (Vulkan/Metal/Skia scene graph + text shaping) from scratch, or targeting bare-metal `no_std` MCU firmware without an OS allocator.

---

### Phase 7.1 (`v0.6.1-dev`): Win32/GUI FFI, Compiler Parity, AI/PQC & Web/Benchmark Polish

Dev builds use timestamped prerelease tags (`build-dev-YYYY-MM-DD-HH-MM` in `.github/workflows/release.yml`) without bumping SemVer prematurely:

1. **Win32 & GUI FFI Ergonomics (Weave & Desktop Apps):**
   - `UTF-16` string helpers (`str.to_utf16_bytes`, `str.from_utf16_bytes`) for Win32 `*W` APIs (`CreateWindowExW`, DirectWrite, etc.).
   - Out-ptr / COM marshaling helpers (`ffi.alloc`, `ffi.free`, `ffi.read_i64`, `ffi.write_i64`, `ffi.read_ptr`) for `MSG`, `RECT`, and `HRESULT` interop without C glue.
2. **Compiler Parity (`mora` <-> `morac`) & Direct Backend:**
   - Sync `bytes.read_u*`/`write_u*` and `path.*` in the Rust `mora` compiler so all 13 `packages/*` modules (including `packages/media`) pass `mora test` on both `mora` and `morac`.
   - Extend the direct zero-GCC `--x64` backend to emit Linux ELF `x86-64` binaries.
3. **AI Runtime & PQC Depth:**
   - End-to-end `ai_router.call_chat(...)` execution wrapper in `packages/ai/ai-router` combining `http.request_ex`, capability-aware fallback, bounded backoff, and circuit breaking.
   - Pure-Mora `ML-KEM-768` option in `packages/pqc` alongside `liboqs` C-ABI bindings.
4. **Web, Media & Benchmark Polish:**
   - Expand `--wasm` JS/DOM interop helpers for browser-side web frontends alongside Mora's existing HTTP/SSR/WebSocket backend stack (`http.*`, `ws.*`, `packages/net/http`, `packages/ui/html`).
   - Regenerate `examples/compare/compute/compute_benchmark.svg` and `examples/compare/mcp/mcp_benchmark.svg` for 6x16 AVX2/FMA and `mora_native` MCP numbers, plus add a dedicated HTTP + SQLite CRUD throughput benchmark (`req/sec`, p99 latency).

---

### Phase 7.5 (`v0.6.4`): Web Scraping, Browser CDP, Interactive Agent Control Planes & Native Editor Foundations

Target gaps identified for building `agent-reach`, `t3code`/`orca` control planes, `hermes-agent` autonomous runtimes, and `FluxCode` GPUI-class native editors in Mora:

1. **Web Scraping & Browser Automation (`agent-reach` class):**
   - `regex.*` stdlib (`match`, `find_all`, `replace`, `captures`) across Checker, Interpreter, IR, and C99 AOT.
   - `url.parse` / query-string builder + `packages/ui/html` (HTML5/XML DOM, CSS-selector extraction, VTT/SRT/RSS parsing).
   - `packages/browser` high-level Chrome DevTools Protocol (CDP) driver built on `proc` + `ws` + `json`, plus HTTP/SOCKS5 proxy support in `http.request_ex`.
2. **Interactive Agent Control Planes (`t3code` / `orca` class):**
   - `proc.pty_spawn` (Unix `openpty` / Windows ConPTY) with resize & ANSI stream forwarding over `ws.*` for steering interactive coding CLIs (`claude`, `codex`, `opencode`).
   - Mobile companion targets (`--target aarch64-linux-android`, `--target aarch64-apple-ios`).
3. **Autonomous Self-Improving Agents (`hermes-agent` class):**
   - `packages/plugin` hot-reloadable `.so`/`.dll` skill/plugin loader (wrapping `ffi.dlopen` + `--shared`) and persistent semantic memory (`db` SQLite FTS5 + tensor cosine vector index).
   - `packages/scheduler` (cron/interval daemon runner) and chat gateway packages (Telegram/Discord webhook + long-poll).
4. **GPUI-Class Native Editors & Viewers (`FluxCode` class):**
   - `fs.watch` (inotify / ReadDirectoryChangesW / FSEvents), OS clipboard, and native file dialogs.
   - `packages/wgpu` / `packages/imgui` / text-shaping + `Tree-sitter` FFI bindings pairing with `packages/ui/ui-layout` for GPU-accelerated 120fps native UIs and incremental syntax highlighting.
5. **Authorized Security Recon & Network Inspection (`Claude-BugHunter` class):**
   - `net.tls_connect` raw TLS stream with X.509 certificate chain, SNI, and ALPN inspection for custom protocol/HTTP smuggling checks.
   - `net.dns_lookup` (`A`, `AAAA`, `CNAME`, `TXT`, `MX`, `NS`) resolver stdlib for subdomain/SPF/DMARC/SSRF verification.
   - `follow_redirects: false` and proxy (`http`/`socks5`) options in `http.request_ex` for Burp/mitmproxy routing and raw `301`/`302` header inspection.
6. **Programmatic Video & Deterministic Frame Rendering (`hyperframes` / `remotion` class):**
   - Shared-Memory IPC (`sys.shm` via `shm_open`/`mmap`/`CreateFileMapping`) and zero-copy binary pipes for streaming uncompressed frame bitmaps and audio buffers to FFmpeg.
   - Deterministic virtual clock / compositor frame-sync hooks in `packages/browser` & `packages/ui/webview`, plus multi-track PCM audio mixing & frame-accurate muxing in `packages/media`.
7. **Windows Desktop Tooling & Embedded Scripting (`LuaTools` class):**
   - `packages/lua` (`liblua` FFI bindings) for parsing, modifying, and executing Lua plugin configs alongside `packages/native/quickjs`.
   - `os.registry` (Win32 `HKCU`/`HKLM` read/write), `proc.list` / `proc.find` process inspection, and `zlib`/`zstd` archive codec wrappers.
8. **High-Performance Game Servers & Sandboxed Plugin Ecosystems (`Pumpkin-MC` / `Paper` class):**
   - Multi-core concurrency primitives (`sync.rwlock`/`RwLock[T]`, `sync.atomic_{i64,bool,f64}`/`AtomicI64`/`AtomicBool`/`AtomicF64` with `load`/`store`/`swap`/`compare_exchange`/`fetch_*` — **Complete**, `p77_`; work-stealing thread pool remaining) and binary protocol utilities (`bytes.{write,read}_varint|varlong` zigzag, `crypto.aes_cfb8_{encrypt,decrypt}` — **Complete** across Interpreter, Bundler, and Native AOT, `p77_`; `lz4`/`zstd` chunk codecs remaining).
   - Sandboxed WebAssembly plugin host (`packages/wasm` via `wasmtime`/`wasmi` FFI), ABI-stable plugin vtable/event bus (`packages/plugin`), and optional `libjvm` JNI bridge.
9. **System One Models & Type-Safe Calibrated Decisions (`Jev` / `RLCD` class) — Complete:**
   - First-class typed decision primitives (`llm.decide`, `llm.decide_many`, `Calibrated[T]` with fields `value`/`confidence`/`probs`/`logits`/`temperature` and methods `.is_confident()`, `.entropy()`, `.with_temperature()`, `.top_k()`) mapping unit-variant Mora `enum`s, `bool`, `f64`/`f32`/`i64`, and `schema` targets to constrained inference.
   - RLCD & probability calibration modules (`calibrate.{softmax, temperature_scale, ece, brier, nll, ordinal_probs, rlcd_contrast}` in `src/calibrate.rs`, plus `packages/native/rlcd`) and multi-question single-pass `llm.decide_many`; Interpreter/Bundler only (`E0501` under `--vm`/`--native`, `p76_`).
10. **Transformer Training Parity (`autograd.*` + Native `gguf.save` + GPU Autograd):**
   - Differentiable Transformer & embedding ops across Interpreter, Bundler, and C99 Native AOT (`rmsnorm`, `embed` sparse row scatter-add, `causal_attention`, `concat`, `reshape`, `l2_norm`, `math.sqrt`) plus Native AOT `gguf.save` (`f32`/`f16`/`bf16`/`q8_0`/`q4_0`) and `gguf.set_meta` (`p78_`).
   - GPU-accelerated `autograd.*` forward & backward (`MatMul` forward/backward `dA`/`dB` and elementwise broadcast ops routed to `mora_gpu_matmul_tensor` / `mora_gpu_broadcast_op` under `--gpu=vulkan|cuda|metal`, `p79_`). Remaining: persistent device-resident GPU buffers across training steps without CPU round-trips.

---

### Phase 8 (`v0.7` - `v1.0`): Freestanding Kernel/OS, Mobile Targets (Android/iOS) & Multi-OS Personality Foundation

Extend Mora's Zero-GC O(1) Arena + C99 AOT architecture so developers can build bare-metal kernels, OSes, and cross-platform native apps across 5 OS ecosystems (Linux, Windows, macOS, Android, iOS):

1. **8.1 Bare-Metal / Freestanding C99 (`mora build --native --freestanding`):**
   - Emit C99 with zero `libc`, `malloc`, `stdio`, or `pthread` dependencies (relying solely on `<stdint.h>`, `<stddef.h>`, `<stdbool.h>`).
   - Provide a custom kernel allocator hook (`mora_kernel_alloc` / static bump arena) so Mora's O(1) Arena Memory Planner runs directly on top of a kernel's physical/virtual page allocator.
   - Support `--target x86_64-none-elf | aarch64-none-elf | riscv64-none-elf` and custom `--linker-script kernel.ld`.
2. **8.2 Hardware & Low-Level Kernel Primitives:**
   - Volatile MMIO accessors (`mmio.{read,write}_u8`, `u16`, `u32`, `u64`) for UART, APIC, PCIe, NVMe, and framebuffer drivers.
   - Lock-free atomics and memory barriers (`atomic.{load, store, cas, fetch_add, fence}`) for SMP spinlocks and kernel schedulers.
   - Thin inline assembly / interrupt bridge (`__asm__ volatile` wrappers for `inb`/`outb`, `msr`/`mrs`, `cr3`, `syscall`/`iretq`) and `@repr(C)` / `@repr(packed)` / `@align(N)` layout attributes for Page Tables, GDT/IDT, and binary headers.
3. **8.3 Cross-Compilation Across All 5 OS Targets (Desktop + Mobile):**
   - Desktop: Linux, Windows (`--gui`, `--x64`), and macOS (`--native`, `--shared`, `--staticlib`).
   - Mobile: Android (`--target aarch64-linux-android` via Android NDK `clang` + `--shared` JNI `.so`) and iOS (`--target aarch64-apple-ios` via Xcode SDK + `--staticlib` `.a` + `--emit-header` `.h` for Swift/Obj-C).
4. **8.4 Multi-OS Kernel Personality Foundation (`packages/*`):**
   - Reusable executable format parsers & loaders for **ELF64** (Linux/Android), **PE32+** (Windows), **Mach-O** (macOS/iOS), and **DEX/APK** (Android).
   - Per-process syscall personality dispatch tables (Linux ABI, Win32/NT subsystem, Darwin/Mach trap translation) plus Hypervisor/VirtIO-GPU/Audio bridge hooks for isolating proprietary OS workloads inside a unified native OS/kernel.
5. **8.5 3D Graphics, CAD & DCC Foundation (Blender-class Apps):**
   - Double-precision `f64` scalar/vector math and complete `math.{sin, cos, tan, atan2, acos, sqrt, pow, floor, ceil, abs, clamp}` stdlib across Interpreter, VM, and Native C99 AOT.
   - `@repr(C)` contiguous flat struct buffers and zero-copy slices for direct GPU VBO/IBO mesh uploads (`5-10M+` vertices).
   - Official C-ABI FFI packages for Graphics Pipelines (`packages/wgpu` / `packages/vulkan` swapchain + PBR/BVH), Docking/Node-Editor UI (`packages/imgui`), and 3D Asset/HDR I/O (`packages/gltf`, `PNG/EXR/HDR`).

