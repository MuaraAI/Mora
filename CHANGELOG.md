# Changelog

> Language: **English** | [Bahasa Indonesia](CHANGELOG_ID.md)

All notable changes to **Mora (`.mr`)** are documented in this file. Format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and Semantic Versioning.

---

## [Unreleased]

### Fixed
- Android builds no longer grow with every frame, event and spawned worker: a void C export now runs in an allocation scope shared with the threads it spawns, freed when the export and those threads have finished. C host code must copy strings it keeps. Other targets keep the previous lifetime. Applies to the Rust native backend.
- Native `http.serve` with `workers > 1` accepts one connection per wakeup, so a burst of connections spreads across the worker loops instead of one loop taking several. The parallel-workers regression test had been failing about 3 runs in 8.
- `mora build --wasm` now fails and removes the output when a `.wasm` target is not a Wasm module (for example `MORA_WASM_CC=cc` writing an ELF with exit 0).
- `packages/game/mora.toml` no longer sets the unknown `edition` field, so `mora pkg check` accepts it.
- A `json.parse` failure inside a native `http.serve` handler (for example `"messages": "text"` where a list is expected) no longer exits the whole server. The request now gets `400 {"error": ...}` and the process keeps serving. The MCP envelope parser restores the outer catch state, so the two nest safely.
- The `android-native` demo worker no longer overwrites a newer run's `story.txt`: it checks that its run is still current before each write, and each run uses its own temp file.
- Native AOT no longer fails to compile with `unknown type name MoraSchema_X` when a `schema` has a `Bytes` field: such schemas were silently dropped from the IR.

### Added
- `crypto.hmac_sha256_bytes(key, data) -> Bytes`: raw 32-byte HMAC-SHA256 over binary keys and data (`crypto.hmac_sha256` only takes `str`). Checked against Python `hmac` in the interpreter and native AOT.
- `packages/crypto/fernet` (`mora-fernet`): Fernet tokens compatible with Python `cryptography.fernet`: `fernet_encrypt`, `fernet_decrypt` with an optional ttl, and deterministic `_at` forms. A malformed token returns `Err` instead of aborting. It reproduces the official spec token byte for byte.
- `crypto.p256_pub_valid(pub_hex) -> bool`: true when a hex string is an uncompressed SEC1 point on P-256. `crypto.p256_ecdh` and `crypto.p256_verify` abort the program on a malformed key, so untrusted keys need this check first. Same result in the interpreter and native AOT.
- `packages/crypto/webpush` (`mora-webpush`): Web Push payload encryption (RFC 8291 `aes128gcm`) and VAPID (RFC 8292) JWTs: `webpush_encrypt`, `webpush_audience`, `vapid_jwt`, `vapid_authorization`, plus deterministic `webpush_encrypt_at`. Malformed subscription keys return `Err` instead of aborting. It reproduces the RFC 8291 appendix A body byte for byte, and the ES256 JWT signature verifies with `openssl`. Sending the request still needs the TLS HTTP client.
- `crypto.blake2b(data, key, person, digest_size) -> Bytes`: BLAKE2b with optional key (up to 64 bytes), personalization (up to 16 bytes) and digest size 1..=64, identical to Python `hashlib.blake2b`. Checked against hashlib digests in the interpreter and native AOT.
- `db.try_exec(path, sql)` and `db.try_exec_params(path, sql, params)` return `Result[i64, str]` instead of ending the process on a SQL error (for example a UNIQUE violation). Combine with `BEGIN` / `COMMIT` / `ROLLBACK` for explicit transactions. Interpreter and native behave the same; `db.exec` and `db.exec_params` are unchanged.
- `Response.header_all(name) -> list[str]` and multi-value `Set-Cookie`. The client no longer comma-joins repeated `Set-Cookie` headers (their `Expires` contains a comma); they are newline-separated, and `.header("set-cookie")` returns that joined value. A `http.response` header value containing `\n` is sent as one header line per entry, so a handler can set several cookies. Native now comma-joins other repeated response headers like the interpreter, instead of keeping the last.
- `net.tcp_connect_timeout(addr, ms) -> Option[TcpStream]`: returns `None` on resolve failure, refusal, or timeout instead of aborting a native process. A positive `ms` also becomes the stream's read timeout, so a timed-out `.read()`/`.read_exact()` returns `None` (drop the stream afterwards). Interpreter and native AOT behave the same. The Redis client now takes `RedisTarget.timeout_ms` and returns `Err` on connect failure.
- `packages/net/redis/src/redis_client.mr`: a blocking Redis connection client over `net.tcp_connect` (`redis_open` with AUTH/SELECT, `redis_exec`, `redis_pipeline`, `redis_get`/`set`/`set_nx`/`del`/`incr`/`expire`/`publish`, `redis_subscribe` + `redis_next_message`, `redis_parse_url`). RESP2 only, no read timeout; a failed connect aborts a native process. `redis.mr` is unchanged so the morac bootstrap test keeps working.
- `scripts/check-packages-isolated.sh` runs `mora pkg check` on every package in place and again on a lone copy, and CI runs it for any PR touching `packages/`. Packages that import siblings by relative path (`browser-engine`, `workflow`, `android-widgets`) or need morac-only builtins (`mcp`, `onnxruntime`) are listed with a reason in `packages/isolation-exceptions.txt`.

### Changed
- Android: `store_shared_get`/`store_shared_set` (16 atomic slots) let a `spawn` worker and the event loop share state, and the host `g_app` is now process-wide so workers can read assets. The `android-native` demo runs LLM load and decode on a worker instead of the touch callback, and cancels it on BACK or Pause.
- `docs/native-compiler-defaults.md` lists the programs that pass `mora check` but need `MORA_NATIVE_COMPILER=rust` (`http.serve` with `Request`, `fn(...)` callback types, `--gpu`, `--freestanding`).
- Native `http.serve(addr, handler, workers)` now honors `workers` (up to 64): each worker runs its own event loop on a shared listener, and a connection stays on the loop that accepted it. `workers <= 1` keeps the single loop. Idle or half-sent connections are closed after 30 s.
- README and `docs/native-aot-and-vm.md` now say `--gpu` needs the Rust native backend (release packages that default to morac exit 2 on it) and that `gguf.save`/`gguf.set_meta` compile natively with the Rust backend.

## [0.6.5] - 2026-12-13

### Added
- Build Android APKs from `.mr` for ARM64 devices and x86_64 emulators using the shared NativeActivity host. Apps can opt into the shared IME host for soft keyboard, clipboard, and runtime permissions.
- Bundle APK assets, store private files, and use lifecycle state and safe-area insets in Android apps.
- Sign APKs for direct distribution. A signed update on Android 11 ARM64 preserved the app's private draft. AAB packaging is not included.

### Known limitations
- GPU residency for the local Transformer training milestone remains unverified.

### Fixed
- Record VM autograd gradients for Transformer and shape operations, L2 normalization, and scalar square root.
- Preserve fused activation when CUDA buffer allocation falls back to CPU.
- Run lexical `defer` blocks on `if`/`while` exit, `break`, `continue`, and `?` in the self-hosted compiler, resolving names in their registration scope.
- Report native integer overflow, division by zero, and out-of-range `int(str)` conversion instead of wrapping, trapping, or saturating silently.
- Reject decimal integer literals outside `i64` and duplicate schema fields in the self-hosted compiler.
- Format `str(tensor)` in native builds, including non-finite values.
- Allow variables named `list` or `map` to index values, and accept multiline, parenthesized, and trailing-comma compound type arguments.
- Report VM runtime errors with source locations where IR carries spans, and report unsupported VM closures as `E0501`.
- Run pending lexical `defer` blocks in LIFO order when a Bytecode VM program fails at runtime, preserving the original error and source location.
- Reject duplicate parameters, duplicate enum variants, duplicate integer/string `match` arms, and `extern fn main` in the self-hosted compiler.
- Reject generic `enum` declarations and `return`/`break`/`continue`/`?` inside `defer`, matching the reference compiler.
- Skip generic impls whose trait bounds are unmet instead of failing schema instantiation, and accept `extern fn` declarations without a return type.

---

## [0.6.3] - 2026-12-08

### Added
- **Responsive UI Layout Package (`packages/ui-layout`, PR #110):** Added pure-Mora Flexbox/Box layout solver (`LayoutStyle`, `LayoutBox`, `compute_flex`, `dpi_scale`, `scale_box`, `breakpoint_name`) for desktop, mobile, and web UI frameworks.
- **Native `f64` Double-Precision Scalar Type (PR #111):** Added `f64` across Lexer, AST, Parser, Checker, Interpreter, IR, VM, Native C99 AOT (`double`, `%.16g`), and Bundler, with `f64(...)` conversion and literal coercion.
- **First-Class Closures & Lambdas (PR #112):** Added `|x| ...`, `|| ...`, and `fn(T1, ...) -> R` function types with by-value captures across Parser, Checker, Interpreter, IR, Native C99 AOT (`MoraClosure`), Bundler, and LSP.
- **Bare-Metal Freestanding C99 Mode (PR #113):** Added `mora build --native --freestanding` emitting standalone C99 without `<stdio.h>`, `<stdlib.h>`, `malloc`, or `pthread` (using a 64 KiB static bump arena and `mora_kernel_main`), compiling via `-ffreestanding -nostdlib -fno-builtin -c`.
- **Direct GitHub Package Install (PR #109):** Added `mora pkg add github.com/owner/repo[@tag]` shorthand resolution.

---

## [0.6.2] - 2026-12-07

### Added
- **Cryptography & Web3 Foundation (PRs #102-#103):** Added pure-Rust and pure-C99 RFC 7748 X25519 (`crypto.x25519_keypair`, `crypto.x25519_dh`), Ethereum Keccak-256 (`crypto.keccak256` with `0x01` domain padding), and `packages/web3` (`mora-web3` for ERC-20 ABI selectors, EIP-55 checksums, ABI word encoding, RLP, and EVM JSON-RPC 2.0).
- **Scalar Math Stdlib (`math.*`, PR #106):** Added `math.{pi, e, sin, cos, tan, asin, acos, atan, atan2, sqrt, pow, floor, ceil, round, abs, exp, ln, min, max, clamp}` across Checker, Interpreter, IR, Native C99 AOT (`<math.h>` + autograd `MoraAgF32`), and LSP.
- **Formal Verification & 17-Role AI Agent Packages (PRs #104-#105):** Added `packages/verify` (`mora-verify` Lean 4 & Z3 orchestrator with `sorry`/`admit` detection and repair prompts) and `packages/agent` (`mora-agent` 17-role orchestrator, dependency planner, executor, judge with human escalation, advisor council, and budget guardrails).
- **Phase 8 Roadmap (PR #101):** Added Phase 8.1-8.5 (`docs/roadmap.md`) covering freestanding bare-metal C99, hardware MMIO/atomics/inline-asm, 5-OS targets (Linux/Windows/macOS/Android/iOS), multi-OS kernel personalities, and 3D graphics/CAD/DCC foundations.

---

## [0.6.1] - 2026-12-07

### Added
- **Tooling & Native Optimization (PR #96):** Added `mora build --native --lto` (whole-program `-flto` + `-Wl,-s` on Linux, `/GL` + `/LTCG` on MSVC) and `mora bench` built-in microbenchmark runner (`fn bench_*` with `--iters`, `--warmup`, `--filter`, `--json`).
- **Desktop, Game & Win32 FFI Primitives (PRs #90, #98):** Added `ffi.{alloc, free, read_i64, write_i64, read_f32, write_f32, read_u32, write_u32, read_u8, write_u8, read_ptr, write_ptr}` and `str.{to_utf16_bytes, from_utf16_bytes}` across Interpreter, IR, C99 Native AOT, and LSP.
- **Stdlib Parity & Modular Packages (PRs #91-#95, #98-#99):** Added `bytes.*` endian I/O, `Bytes.set`, `path.*` parity, `ai_router.call_chat`, plus 9 new official packages under `packages/` (`protobuf`, `context`, `graph`, `quickjs`, `hls`, `tls-impersonate`, `raylib`, `collections`, `sync`).

### Performance
- **SQLite Prepared Statement Cache & Suite 4 HTTP CRUD Benchmark (PR #97):** Added a 64-slot SQLite prepared statement cache in `src/codegen_native/runtime/db.c` and `serde_helpers.rs`. In Suite 4 (`16` concurrent keep-alive workers, `3,200` requests), `mora_native_lto` hits **`3,719.7 req/sec`**, `3.401 ms` p50, `14.503 ms` p99, `31.41 ms` cold start, `1.18 MiB` binary, and `3,812 KiB` idle RSS (beating `go_release` across every metric).

---

## [0.6.0] - 2026-12-07

### Added
- **Self-Hosting `morac` Stage 3 Cutover & Fast CI (PR #64):** Completed Stage 3 self-hosting bootstrap (`morac 0.6.0-dev`), `scripts/build-morac.sh` zero-Rust self-rebuild, and zero-Rust PR fast-path in CI.
- **Track 1 Stdlib & 13 Official Modular Packages (PRs #65-#74, #83-#84, #86, `pqc`):** Added `bytes.*` endian binary I/O, `path.*`, `fs.{stat, lstat, copy, temp_dir, atomic_write, glob}`, `crypto.{random_bytes, sha512, blake2b, ed25519_*}`, `proc.{spawn_ex, kill_tree, read_stdout, read_stderr}`, plus 13 pure-`.mr`/FFI packages under `packages/` (`cli`, `http`, `mcp`, `workflow`, `media`, `redis`, `postgres`, `html`, `onnxruntime`, `ai-router`, `optim`, `webview`, `pqc` NIST FIPS 203 ML-KEM / FIPS 204 ML-DSA + hybrid AES-256-GCM envelope).
- **ML/Tensor Ops, DX, WebAssembly & LSP (PRs #83-#86):** Added compile-time shape-checked `reshape`, `permute`, `concat`, and `split` across Interpreter/`--vm`/`--native`, `mora test --fast` parallel runner, `mora docker` multi-stage Dockerfile generator, `mora build --wasm` (`emcc`/`clang wasm32-wasi`/`--emit-c`), 9Router/OpenAI gateway compatibility tests, and enriched LSP tensor-shape hover.
- **Core Syntax Freeze, `llms.json` & Prerelease Workflow (PRs #75-#78, #81-#82):** Formalized `v0.5+` -> `v1.0.0` syntax stability (`docs/stability.md`), added machine-readable `llms.json` + canonical GitHub/raw URLs across all skills, and added `build-dev-YYYY-MM-DD-HH-MM` prerelease tag support in `release.yml`.

### Performance
- **6x16 AVX2/FMA GEMM Microkernel (PRs #79-#80):** Cut Suite 2 `mora_native_1t` from `422.65 ms` to `155.32 ms` (2.68x faster than Mojo 1.2 1T), `mora_native` from `356.56 ms` to `175.06 ms`, and `mora_vm` from `11,571.36 ms` to `433.72 ms` (26.7x speedup), while Suite 3 `mora_native` MCP + SQLite hits `3.21 ms` cold start and `5.52 ms` full 33-msg session (faster than Rust `rusqlite`).

---

## [0.5.0] - 2026-12-06

### Added
- **Native AOT & Cross-OS Parity (PRs #41-#45):** Added first-class Windows Native AOT parity (MSVC `/Fo` multi-source C builds, `InitializeSRWLock`, CI `windows-latest` coverage), C-ABI FFI (`Ptr`, `extern fn`, C-ABI schemas, callbacks, `[native]` manifest config, `dlopen`/`staticlib`), AOT concurrency (`spawn`/`join`, `chan[T]`, `select`, `Mutex[T]`), Unix domain sockets (`unix.*`), and Native AOT HTTP client/server.
- **`mora-fast` & Content-Addressed Store (PR #46):** Added zero-dependency `mora-fast`, `~/.mora/store` CoW reflink build store, direct x64 PE64 backend fallback (`--x64`), `mora size`, `mora doctor`, `mora self-update`, `install.sh --dev`, `--gui`, and `--timings`.
- **Core Language & Stdlib Expansion (PRs #47-#53):** Added bitwise operators, CoW `Bytes`, LIFO `defer`, `regex.*` (Thompson NFA), `toml.parse`/`yaml.parse`, `gzip.*`/`zip.*`, `os.signal_chan`, `proc.spawn`/`ChildProc`, `http.download` (`Range` resume)/`get_bytes`/`post_bytes`/`multipart`/`http.sse`/`http.request_ex`/cookies, `crypto` (SHA-1, HMAC-SHA256, JWT, AES-128/256-GCM, AES-CBC PKCS#7, HKDF-SHA256, PBKDF2-SHA256, scrypt, Argon2id, P-256 ECDH/ECDSA), `io.read_exact`/`write_bytes`, `net.*` TCP/UDP with `select`, `ws.*` RFC 6455 WebSocket client/server, `http.sse_writer`, SOCKS5 proxy, `term.*`/`pty.*`/`fs.watch`/`fs.walk_parallel`, `sys.*`/`mmap`/`safetensors`/`bpe`, and Generics + Traits (`trait` / `impl Trait for Type`).

### Security & Tooling
- **Security Hardening, Docs, Evals, Skills & CI (PR #54):** Fixed 9 security audit findings (C99 runtime `SIZE_MAX`/`MORA_HTTP_MAX_BODY_BYTES` overflow & chunked framing guards, `hybrid.rs` SHA-256 + `0700` private dir + `O_CREAT|O_EXCL`, GGUF nesting depth/alloc caps, archive 64 MiB decompression cap, `rusqlite` `0.43.0` upgrade for `RUSTSEC-2026-0459`, HTTP CRLF/request-smuggling guards, `127.0.0.1` default server bind + constant-time `MORA_MCP_TOKEN`, and WebSocket/TCP `accept()` blocking mode fixes), updated AI-First General-Purpose Systems / CLI / Daemon / Production Backend positioning, expanded `evals/tasks*.md` to 12 tasks, synced `SKILL.md`/`skills/`/`AGENT.md`, and optimized PR CI.

---

## [0.4.1] - 2026-12-05

### Added
- **Production Server & Second-Brain Stdlib Primitives (Phase 5 Priority 5, PR #38):** Added `crypto` namespace (`crypto.sha256`, `crypto.ct_eq`, `crypto.random_hex`, `crypto.uuid4`), `time.now_iso()` UTC RFC-3339 timestamps, `http.query_param(query, key) -> Option[str]`, `mcp.dispatch_jsonrpc(body, name, ver) -> str` for single-port REST + auth + MCP servers under `http.serve`, and batched scoped vector retrieval `db.load_vecs_by_keys(path, table, keys)` (`f32[?N, ?D]`), with LSP 3.17 hover/completions/`E0304`/`E0501` support and integration suite `p33_second_brain_stdlib_primitives`.
- **5-Page Mora Language Portal, Domain Installer Proxy & Technical SEO (`website/`, PR #36, PR #37):** Redesigned `website/` into a multi-page language portal (`index.html`, `docs.html`, `stdlib.html`, `benchmarks.html`, `download.html`, custom `404.html`), added transparent Vercel installer rewrites (`/install.sh`, `/install`, `/install.ps1` on `mora.muaraai.com`), `robots.txt`, `sitemap.xml`, `llms.txt`, `og-card.png`, and JSON-LD `@graph` schemas.

---

## [0.4.0] - 2026-12-05

### Added
- **`impl` Blocks & Methods on `schema` and `enum` (PR #31):** Added full-stack `impl Target { ... }` support across Lexer, Parser, Type/Shape Checker, Interpreter, V2 Bundler (`MORA_BUNDLE_V02!`), IR/Arena Planner/GPU/Bytecode VM, Native C99 AOT (`mora_m<len>_<T>_<m>`), Formatter, LSP 3.17 (hover, outline symbols, `Type::`/`obj.` completions), and self-hosted 3-stage `morac` (`mc_m<len>_<T>_<m>`, verified in `p32_v04_impl_methods_full_stack`):
  - Associated constructors & functions (`Type::fn(...)`), `Self` resolution across types, struct literals, and variant paths (`Self::Variant`), immutable `self` methods, and mutating `var self` methods (`E0308` on `let` receivers, copy-in/copy-out write-back across nested fields, indexed list elements, early `return`, `spawn`, and postfix `?`).
  - User-defined methods cleanly shadow built-in methods (e.g. `.len()`, `.get()`) and unify symbolic tensor dimensions (`f32[B, 4] -> f32[B, 2]`).
  - Added idiomatic showcase [`examples/impl_methods.mr`](examples/impl_methods.mr) and synced editor syntax grammars/snippets (`editors/vscode/`, `editors/neovim/`, `editors/emacs/`).
- **Native Win32 Threading & Windows C Compiler Driver (PR #30):** Replaced unconditional `<pthread.h>`/`<unistd.h>` includes in [`src/codegen_native/runtime/preamble.c`](src/codegen_native/runtime/preamble.c) with `_WIN32` (`_beginthreadex`, `InitOnceExecuteOnce`, `__declspec(dllexport)`) vs POSIX guards, and updated `src/codegen_native/driver.rs` to auto-detect `MORA_CC`, MSVC `cl`, `clang`, or `gcc` with platform-appropriate compiler flags.
- **`mora-registry` Production Deployment Pack (PR #29):** Added [`registry/Dockerfile`](registry/Dockerfile), hardened `systemd` unit [`registry/deploy/mora-registry.service`](registry/deploy/mora-registry.service), configurable `max_body_bytes` (`413`) and rolling 60s `publish_rate_limit` (`429` + `Retry-After`) guards, and HTML/JSON web index at `GET /` (`registry/src/web.mr`).
- **`mora init --template` Project Starters (PR #28):** Added `--template <default|agent|mcp|daemon|tensor>` to `mora init` (`src/manifest.rs`, `src/cli.rs`), scaffolding formatted `mora.toml` + `src/main.mr` + `test` blocks across AI agent, MCP server, daemon orchestrator, and shape-checked tensor projects (`p31_init_templates_check_fmt_test_and_run`).

### Changed & Packaging
- **GitHub Actions Node 24 Modernization (PR #28):** Updated CI and release workflows to Node 24-compatible actions (`actions/checkout@v5`, `actions/setup-node@v5`, `actions/upload-artifact@v6`, `actions/download-artifact@v7`, `actions/github-script@v8`).
- **Verified Checksum Pinning (PR #27):** Pinned verified `v0.3.1` SHA-256 digests in [`packaging/homebrew/mora.rb`](packaging/homebrew/mora.rb) and [`packaging/arch/PKGBUILD`](packaging/arch/PKGBUILD).
- **Bilingual Docs & AI Skills Sync:** Updated `README*.md`, `SKILL.md`, `skills/mora*/SKILL.md`, `llms.txt`, and `docs/*` (EN + ID) for `v0.4.0` (`impl` methods, `--template`, `MORA_CC`, Win32 native AOT, and Phase 5 status).

---

## [0.3.1] - 2026-12-04

### Added
- **Self-Hostable Package Registry Server (`registry/`, PR #23):** Added pure-Mora `mora-registry` server (`registry/src/main.mr`, `registry/mora.toml`, `registry/tests/registry_test.mr`) with SQLite WAL persistence (`db.*`), pure-Mora FIPS 180-4 SHA-256 `mora-pkg-v1` bundle validation (`path\0content\0` sorted canonical hash), bearer-token publish auth, read-auth mode, bilingual guides (`registry/README.md` / `registry/README_ID.md`), and end-to-end integration test `p29_mora_registry_server_e2e`.
- **Stage 2c Self-Hosting `morac` Parity & Full Multi-Byte UTF-8 (`compiler/src/`, `tests/integration.rs`, PR #24, PR #25):**
  - Added `0o`/`0O` octal and `0x`/`0X` hex integer literal lexing (`_` separators, `i64` bounds & invalid radix diagnostics in `compiler/src/lexer.mr`) and byte-exact `morac fmt` formatting (`compiler/src/fmt.mr`).
  - Added `os.pid() -> i64` and `os.chmod(path: str, mode: i64) -> void` across `checker.mr`, `codegen_c.mr`, and `runtime_c.mr` (`mc_os_pid`, `mc_os_chmod`).
  - Added `mora-pkg-v1` remote registry dependency resolution (`pkg = { version = "...", [registry = "..."] }`) in `compiler/src/manifest.mr` with pure-Mora JSON bundle parsing (zero `try/catch`), `curl` HTTP fetch, offline cache (`MORA_PKG_CACHE`/`MORA_HOME`/`HOME`), and SHA-256 tamper verification against `mora.lock` / `.mora-pkg-sha256`.
  - Upgraded `compiler/src/{lexer,fmt,manifest}.mr` with synchronized character/byte cursors (`lex_utf8_width`, `mf_utf8_lead_width`) so multi-byte UTF-8 comments, string literals, and `mora.toml` manifests work identically to the Rust compiler, verified in `p30_stage2c_morac_radix_os_and_registry_deps`.
- **VS Code Extension Grammar Updates & Snippets (`editors/vscode/`, PR #25):** Updated `syntaxes/mora.tmLanguage.json` (`_` separators in decimal/float literals, `void`, `swiglu_ffn`), added 18 Phase 4 code snippets in `editors/vscode/snippets/mora.json` (`fn`, `main`, `schema`, `enum`, `match`, `test`, `chan`, `select`, `procspawn`, `sigchan`, `unixlisten`, `httpserve`, `httpreq`, `httpsse`, `llmask`, `llmchat`, `tomlparse`, `mcptool`), and updated extension metadata and READMEs.

### Fixed
- **Release VSIX & Checksums (PR #22):** Added a deterministic `build-vsix` job in `.github/workflows/release.yml`, fixed the race condition in `.github/workflows/publish-extension.yml`, updated `packaging/README*.md`, and pinned verified `v0.3.0` SHA-256 checksums in `packaging/homebrew/mora.rb` and `packaging/arch/PKGBUILD`.

---

## [0.3.0] - 2026-12-03

### Added (Phase 4 Stage 4d: Remote Package Registry Client & `mora publish`)
- **Package Registry Publishing, Versioned Installs & Tamper-Verified `mora.lock` Caching (`src/manifest.rs`, `src/cli.rs`, `tests/integration.rs`):** Added `DependencySource::Registry { version, registry }` and `LockedDep.{version, registry}` supporting `pkg = { version = "...", [registry = "..."] }` in `mora.toml` and `mora pkg add <name> --version <semver> [--registry <url>]`, added deterministic `mora-pkg-v1` package bundler/unpacker (`pack_package_bundle`, `unpack_package_bundle` with path-traversal/duplicate/size guards and canonical bundle SHA-256 verification pinned in `mora.lock`), local offline cache (`MORA_PKG_CACHE` / `~/.mora/pkg/registry`), HTTP transport via `RuntimeClient::http_request` (`MORA_REGISTRY_URL` defaulting to `https://registry.mora-lang.org`, `MORA_REGISTRY_TOKEN`), and `mora publish` / `mora pkg publish` (`--manifest`, `--registry`, `--token`, `--dry-run`, `--no-verify`, `--json`), verified offline and end-to-end across `mora run`, `mora build`, and `mora build --native` in `p28_phase4_pkg_registry_publish_and_install`.

### Added (Phase 4 Stage 4c: Multi-Turn Tool Calling `llm.chat` & Pure-Rust TOML Parser `toml.parse`)
- **OpenAI Multi-Turn Chat/Tool Calling, `toml.parse` Stdlib & `Option[T]` JSON/TOML Decoding (`src/{manifest,runtime,ir}.rs`, `src/checker/`, `src/interpreter/`, `src/bundler/mod.rs`, `src/lsp/`, `tests/integration.rs`):** Added pure-Rust TOML 1.0 parser `parse_toml_to_json` in `src/manifest.rs` exposed to Mora as `toml.parse(raw: str, TargetType) -> TargetType` (tables, dotted keys, `[[array_of_tables]]`, nested inline tables, multiline basic/literal strings, escapes, signed/radixed ints, floats, and `e.kind == "toml"` diagnostics), added `Type::Option(inner)` schema omission from `required` and null/missing decoding in `schema_to_json_schema`/`json_value_to_mora_value`, plus `llm.chat(messages: list[map[str, str]], [tools: list[map[str, str]]], [options: map[str, str]]) -> map[str, str]` (supporting `"schema"`/`"parameters"` JSON tool definitions, `model`/`temperature`/`max_tokens`/`tool_choice`/`response_format`, safe reply-map pushback into message history, and `prompt_tokens`/`completion_tokens`/`total_tokens`/`finish_reason`/`tool_calls` return fields), LSP 3.17 hover/completions, `E0501` gating on `--vm`/`--native`, and E2E verification in `p27_phase4_llm_chat_tools_and_toml_parse`.

### Added (Phase 4 Stage 4b: Generic HTTP Requests/Headers `http.request`, `Response.headers` & Generic SSE Client `http.sse`)
- **Custom-Header HTTP Requests, Full Response Headers & Generic SSE Streams (`src/{value,runtime}.rs`, `src/checker/`, `src/interpreter/`, `src/bundler/`, `src/ir.rs`, `src/lsp/docs.rs`, `tests/integration.rs`):** Added `HttpResponse.headers: BTreeMap<String, String>`, `http.request(method: str, url: str, [headers: map[str, str]], [body: str], [timeout_ms: i64]) -> Response` (validates HTTP method/CRLF/control chars, redacts sensitive auth headers in logs/errors, keeps 3xx/4xx/5xx status codes in `Response` instead of throwing, enforces optional `timeout_ms`, works across plain HTTP keep-alive pool and TLS `reqwest` as well as `--slim` `not(feature = "tls")`), `http.response(status, content_type, body, [headers])` 4th optional custom header map (filtering framing overrides in `write_http_response_with_keep_alive`), `Request.headers` / `Response.headers` (`map[str, str]`) and `Response.header(name)` case-insensitive lookup, plus WHATWG-compliant `http.sse(url: str, [headers: map[str, str]], [body: str], [method: str]) -> chan[map[str, str]]` (`"event"`, `"data"`, `"id"`, optional `"retry"`) with BOM/\r\n/\r/multi-line `data:` handling and cancel-safe `events.close()` TCP drop cleanup (`E0501` gated on `--vm`/`--native`), LSP 3.17 docs/completions, and E2E verification in `p26_phase4_http_request_and_generic_sse`.

### Added (Phase 4 Stage 4a: OS Controls `os.{chmod, pid}`, Signal Channels `os.signal_chan` & Unix Domain Sockets `unix.*`)
- **Octal/Hex Literals, Signal Channels & Unix Domain Sockets (`Cargo.toml`, `src/{lexer,ast,types,value,ir,vm,fmt}.rs`, `src/checker/`, `src/interpreter/`, `src/bundler/`, `src/codegen_native/`, `src/lsp/`, `tests/integration.rs`):** Added `0o`/`0x` integer literal lexing (`src/lexer.rs`, `src/fmt.rs`), `os.pid() -> i64` and `os.chmod(path: str, mode: i64) -> void` across Interpreter, Bundler, and `--native` C99 (`IrInstr::OsPid`/`IrInstr::OsChmod`), zero-`unsafe` `os.signal_chan(signals: list[str]) -> chan[str]` using `tokio/signal` (`SIGINT`, `SIGTERM`, `SIGHUP`, `SIGUSR1`, `SIGUSR2`), and `UnixListener` / `UnixStream` (`unix.listen(path, [mode = 0o600])`, `unix.connect(path)`, `.accept([timeout_ms])`, `.read_line([timeout_ms])`, `.write`, `.write_line`, `.close`, `.path`, plus cancel-safe `select` support on `.accept()` and `.read_line()`), V2 codec tags (`Type::UnixListener=20`, `Type::UnixStream=21`, `TypeAnn::UnixListener=16`, `TypeAnn::UnixStream=17`, `SelectSource::UnixAccept=5`), LSP 3.17 docs/completions/tokens, `E0501` gating for `unix.*`/`os.signal_chan`, and E2E verification in `p25_phase4_os_chmod_signals_and_unix_sockets`.

### Added (Phase 4 Stage 3b: Multi-Channel Concurrency `chan[T]` & `select`)
- **Typed Channels `chan[T]` & Multiplexed `select` (`src/{ast,parser,types,value,ir,fmt}.rs`, `src/checker/`, `src/interpreter/`, `src/bundler/`, `src/lsp/`, `tests/integration.rs`):** Added `chan[T]` (`TypeAnn::Chan` tag `15` / `Type::Chan` tag `19` and `ExprKind::Select` tag `18` in `MORA_BUNDLE_V02!`), contextual `chan([cap])` / `chan.new(T, [cap])` (unbounded and bounded FIFO backpressure), 7 methods (`.send(v) -> bool`, `.try_send(v) -> bool`, `.recv([timeout_ms]) -> Option[T]`, `.try_recv() -> Option[T]`, `.close() -> void`, `.is_closed() -> bool`, `.len() -> i64` plus `len(ch)`), cancel-safe `tokio::sync::Notify` wakeups without holding `RefCell` borrows across `.await`, and fair round-robin `select { ... }` over channel receivers, `ChildProc` stdout/stderr pipes (`.read_line()` / `.read_stderr_line()`), `timeout(ms)`, and `default` (supporting both `src => v { ... }` blocks and `let v = src => expr` values), LSP 3.17 hover/completions/tokens, clean `E0501` gating on `--vm`/`--native`/`--shared`, and E2E verification in `p24_phase4_chan_and_select_concurrency`.

### Added (Phase 4 Stage 3a: Bidirectional Subprocess Pipes `proc.spawn` & `ChildProc`)
- **Bidirectional Streaming Subprocess Handle (`src/{ast,parser,types,value,runtime}.rs`, `src/checker/`, `src/interpreter/`, `src/bundler/codec.rs`, `src/ir.rs`, `src/lsp/`, `tests/integration.rs`):** Added `ChildProc` type (`TypeAnn::ChildProc` tag `14` / `Type::ChildProc` tag `18` in `MORA_BUNDLE_V02!`) and `proc.spawn(cmd: str, args: list[str], [env: map[str, str]]) -> ChildProc` with non-blocking line-buffered `stdout`/`stderr` reader channels, zero-`unsafe` process-group isolation (`CommandExt::process_group(0)` + `kill(-pgid)` on Unix `Drop`/`kill()`/timeout), 10 async methods (`.pid()`, `.is_alive()`, `.write(s)`, `.write_line(s)`, `.close_stdin()`, `.read_line([timeout_ms])`, `.read_stderr_line([timeout_ms])`, `.try_read_line()`, `.wait([timeout_ms])`, `.kill()`), full `.spawn` postfix parser & tight formatter spacing (`src/fmt.rs`), LSP 3.17 hover/completions/tokens, clean `E0501` gating on `--vm`/`--native`/`--shared`, and E2E verification in `p23_phase4_proc_spawn_bidirectional_pipes_timeout_and_kill`.

### Added (Phase 4 Stage 2b: Self-Hosting `morac fmt`, `morac test`, `morac run` & `mora.toml`/`mora.lock` Package Resolution)
- **Canonical Formatter & Test Runner CLI (`compiler/src/{fmt,lexer,ast,parser,checker,codegen_c,main}.mr`):** Added comment-preserving [`compiler/src/fmt.mr`](compiler/src/fmt.mr) (`morac fmt <files...> [--check] [--stdout]`) producing byte-for-byte identical output to Rust `mora fmt` (including semicolon normalization and inline `schema`/`map`/struct literals), contextual top-level `test "name" { ... }` AST/parser/checker/C99 test-harness generation (`emit_c99_tests` + `morac test [paths...] [--filter substr]` with per-test process isolation), and `morac run [file.mr] [-- <args...>]` with stdout/stderr and exit-code forwarding.
- **Manifest & Package Dependency Resolution (`compiler/src/{manifest,loader,main}.mr`, `tests/integration.rs`):** Added pure-Mora [`compiler/src/manifest.mr`](compiler/src/manifest.mr) (`mora.toml` parser, `mora.lock` reader, pure-Mora SHA-256 slugger, `path` and `git` dependency resolution including `pkg/sub` submodules and omitted `<file.mr>` default entry discovery across `check`/`run`/`emit-c`/`build`). Verified 13-module fixed-point bootstrap (`stage2.c == stage3.c` in `p20_`) and end-to-end `morac_stage2` tool/manifest parity in `p22_stage2b_morac_fmt_test_run_and_manifest`.

### Added (Phase 4 Stage 2a: Self-Hosting `morac` Tensors, Shape Checker `E0301`-`E0305`, Autograd & Quantized GGUF)
- **Symbolic Tensor Shape Engine & Compile-Time Checker (`compiler/src/{lexer,ast,parser,shapes,checker}.mr`):** Added scientific-notation float lexing (`1e-5`, `1.5E+3`), `f32[...]` type annotations, `Expr::TypeArg`, and `@` matrix multiplication precedence in `morac`, plus [`compiler/src/shapes.mr`](compiler/src/shapes.mr) implementing canonical algebraic dimension simplification (`+`, `-`, `*`, `/`, e.g. `A + B == B + A`, `(H * Dh) / H == Dh`) and two-pass call-site linear solving, catching `E0301`-`E0305` statically before C99 codegen.
- **Native Tensor, Reverse-Mode Autograd & Quantized GGUF Runtime (`compiler/src/{runtime_tensor_c,codegen_c,main}.mr`, `tests/integration.rs`):** Added conditional C99 runtimes in [`compiler/src/runtime_tensor_c.mr`](compiler/src/runtime_tensor_c.mr) for `McTensor`, multi-core `pthread` + NEON/AVX2 GEMM, 7 Transformer & NN primitives (`cross_entropy`, `softmax`, `rmsnorm`, `rope`, `embed`, `cache_write`, `kv_attention`, `swiglu_ffn`), `vector.*` retrieval (`l2_norm`, `cosine_sim`, `topk`), assertions (`assert`, `assert_eq`, `assert_near`), compile-time `json.parse("<lit>", f32[...])`, reverse-mode `autograd.*` (`track`, `backward`, `grad`, `value`, `zero_grad`, `reset`, `exp`), and GGUF v2/v3 `meta`/`tensors`/`load` with `F32`, `F16`, `BF16`, `Q8_0`, `Q4_0`, `Q4_K` (`Q4_K_M`), and `Q6_K` dequantization. Verified 11-module fixed-point bootstrap (`stage2.c == stage3.c` in `p20_`) and end-to-end `morac_stage2` compilation/execution parity on `linear_relu.mr`, `mlp_bench.mr`, `native_kernel.mr`, `train_xor.mr`, `local_gguf_inference.mr`, and `examples/tiny_llm` in `p21_stage2a_morac_tensor_shape_autograd_gguf`.

### Added (Phase 4 Stage 1: Self-Hosting Mora Compiler `morac` in Pure Mora)
- **Self-Hosting Compiler (`compiler/mora.toml`, `compiler/src/{token,lexer,ast,parser,loader,checker,runtime_c,codegen_c,main}.mr`, `tests/integration.rs`):** Built `morac 0.3.0` purely in `.mr` (tokenizer, lexer, recursive enum AST + relative multi-file `import` loader, precedence-climbing parser, static type/mutability/cycle/match-exhaustiveness/`?` checker, CoW `McList`/`McMap`/POSIX runtime generator, topological C99 emitter, and `check`/`emit-c`/`build` CLI), passing 3-stage fixed-point self-compilation (`mora build --native` -> `morac_stage1` -> `morac_stage2` -> `morac_stage3` with byte-for-byte identical `stage2.c == stage3.c` verified in `p20_stage1_self_hosting_morac_fixed_point_bootstrap`).

### Added (Phase 4 Stage 0.2c: Native C99 Sum Types `enum` / `Option[T]` / `Result[T, E]` / `match` & Postfix `?`)
- **Postfix `?` Propagation Operator (`src/ast.rs`, `src/parser.rs`, `src/checker/exprs.rs`, `src/interpreter/`, `src/bundler/`, `src/fmt.rs`, `src/lsp/`):** Added postfix `expr?` propagation for `Option[T]` and `Result[T, E]` with return-type compatibility checking (`E0306`), short-circuit early return in the interpreter (never swallowed by `try/catch`), V2 binary AST tag `17`, canonical `mora fmt` spacing, and `mora lsp` indexing/actions.
- **Native C99 AOT for Algebraic Sum Types & Recursive ASTs (`src/ir.rs`, `src/arena_planner.rs`, `src/gpu.rs`, `src/vm.rs`, `src/codegen_native/`):** Lowered `enum` (including recursive AST enums via `list[Self]` / `map[K, Self]`), `Option[T]`, `Result[T, E]`, exhaustive `match`, Option/Result methods (`.is_some`, `.is_none`, `.is_ok`, `.is_err`, `.unwrap_or`, `.ok`, `.err`), and `?` into `IrType::{Option, Result, Enum}` and 7 sum-type IR instructions (`OptionSome`, `OptionNone`, `ResultOk`, `ResultErr`, `EnumInit`, `SumTag`, `SumField`) with unified composite typedef ordering, CoW `mora_mark_shared_*` / `mora_eq_*` / `mora_fmt_*`, `Tensor` arena promotion into `g_mora_sys_arena`, direct by-value cycle `E0501` rejection, and clean `E0501` gating on `--vm`.

### Added (Audit P2.3: Algebraic Sum Types `enum`, `Option[T]`, `Result[T, E]` & Exhaustive `match`)
- **Tagged Unions, `Option[T]` / `Result[T, E]`, and Exhaustive `match` (`src/token.rs`, `src/lexer.rs`, `src/ast.rs`, `src/parser.rs`, `src/types.rs`, `src/checker/`, `src/value.rs`, `src/interpreter/`, `src/runtime.rs`, `src/bundler/`, `src/ir.rs`, `src/fmt.rs`, `src/lsp/`):** Added user-defined tagged union declarations (`enum Name { Variant, Payload(T1, T2) }`), built-in `Option[T]` (`Some`/`None`, `.is_some()`, `.is_none()`, `.unwrap_or(default)`) and `Result[T, E]` (`Ok`/`Err`, `.is_ok()`, `.is_err()`, `.unwrap_or(default)`, `.ok()`, `.err()`) generic sum types, and exhaustive `match` expressions/statements (compile-time `E0310` checks for missing variants, `E0309` duplicate arm detection, `E0306` arity/type unification, block arms with early `return`/`break`/`continue`), full `MORA_BUNDLE_V02!` binary AST roundtripping + `--hybrid` tensor offload compatibility, `json.stringify` support, canonical `mora fmt`, `mora lsp` support, and clean `E0501` gating on `--vm`/`--native`.

### Added (Audit P2.1: Hybrid Native Tensor Offload for Mixed Agent Programs)
- **Zero-`unsafe` Hybrid Native Offload (`src/hybrid.rs`, `src/ir.rs`, `src/codegen_native/hybrid.rs`, `src/bundler/codec.rs`, `src/bundler/mod.rs`, `src/interpreter/mod.rs`, `src/runtime.rs`, `src/bin/mora_rt.rs`, `src/cli.rs`):** Added `--hybrid` to `mora build` and `mora run` so pure native-compatible tensor functions inside mixed AI agent programs (`llm.*`, `http.*`, `db.*`, `mcp.*`, `spawn`/`join`, `try/catch`) are automatically isolated by `lower_hybrid_subset`, compiled into a persistent C99 Arena/AVX2/NEON/GPU worker, embedded in V3 `MORA_BUNDLE_V02!` trailers (`codec.rs`), and transparently offloaded over persistent length-prefixed stdin/stdout binary IPC (`MORA_HYBRID=0` opt-out, `MORA_HYBRID_TRACE=1` trace, automatic bypass when autograd tracks inputs).

### Added (Audit P2.2: `git` Dependency Support in `mora.toml` & `mora.lock`)
- **`git` Dependencies & Deterministic Lockfile Pinning (`src/manifest.rs`, `src/cli.rs`, `tests/integration.rs`):** Added `DependencySource::Git` (`git`, `rev`, `branch`, `tag`, `subdir`, `entry`) alongside local `path` dependencies in `mora.toml`, `mora pkg add <name> --git <url> [--rev|--branch|--tag] [--subdir]`, bare-repo + checkout cache (`MORA_PKG_CACHE`, `MORA_HOME/git`, `~/.mora/git`), `mora.lock` commit SHA + SHA-256 pinning (`parse_lockfile`, `write_lockfile`), transitive git/path lock traversal, and strict validation against option/flag injection (`-` prefixes, path traversal in `subdir`, conflicting refs).

### Added, Refactored & Upgraded (Audit P1.1 - P1.3: Modular Core, Binary AST Bundle & Symbolic Dim Arithmetic)
- **Symbolic Dimension Arithmetic (`src/ast.rs`, `src/types.rs`, `src/parser.rs`, `src/checker/`, `src/bundler/codec.rs`, `src/runtime.rs`, `src/interpreter/`, `src/ir.rs`, `src/lsp/`, `src/fmt.rs`):** Added symbolic and runtime dimension arithmetic expressions supporting `+`, `-`, `*`, `/`, and parentheses (such as `f32[D, D * 4]`, `f32[Batch, (H * Dh) / H]`, `f32[A + B, 2]`, and `f32[?N * 2]`), canonical algebraic simplification (`A + B == B + A`, `2 * D == D * 2`, `(H * Dh) / H == Dh`, `D + D == D * 2`), two-pass call-site linear unification (e.g., solving `D` from `D * 2 = 8`), static checks rejecting division by zero / non-exact literal division / negative literal subtraction, V2 binary AST codec support, runtime `?N` expression evaluation, and full parity across Interpreter, Bytecode VM, C99 Native AOT, `mora build`, `mora fmt`, and `mora lsp`.
- **`MORA_BUNDLE_V02!` Binary AST Bundler (`src/bundler/mod.rs`, `src/bundler/codec.rs`, `src/bin/mora_rt.rs`, `src/cli.rs`):** Upgraded `mora build` from plaintext V1 JSON source trailers (`MORA_BUNDLE_V01!`) to a zero-dependency binary AST + pre-checked type metadata format (`MORA_BUNDLE_V02!`) with string interning, FNV-1a checksum verification, depth/collection bounds checks, and stream masking so executables skip lex/parse/check at startup and avoid raw `.mr` text leakage via `strings` (preserving legacy `MORA_BUNDLE_V01!` decoding compatibility).
- **Modularized Core Modules & Extracted C99 Runtimes (`src/codegen_native/`, `src/checker/`, `src/lsp/`, `src/interpreter/`):** Split the 4 largest compiler/runtime files into focused submodules and extracted the 5 embedded C99 runtime templates into lintable `.c` files under `src/codegen_native/runtime/` via `include_str!()`.

### Fixed & Hardened (Audit P0 Hardening, CI & Documentation Clarity)
- **Zero Production `.unwrap()` & Smaller `RuntimeError` (`src/diagnostic.rs`, `src/gguf.rs`, `src/bundler.rs`, `src/checker.rs`, `src/db.rs`, `src/interpreter.rs`, `src/lexer.rs`, `src/lsp.rs`, `src/module_loader.rs`, `src/vm.rs`):** Boxed `RuntimeError::{span, help}` to eliminate `result_large_err`, converted `write_gguf_v3` overflow checks into `Result` propagation, and eliminated all remaining `.unwrap()` calls across production Rust paths.
- **Zero-Warning `clippy` & Local `ir.rs` Unit Tests (`src/ir.rs`, `src/*.rs`, `tests/integration.rs`):** Resolved all `cargo clippy --all-targets` and `--no-default-features --bin mora-rt` warnings (`-D warnings` clean) and added local lowering/E0501 unit tests in `src/ir.rs`.
- **Hardened CI & Docs Transparency (`.github/workflows/ci.yml`, `README.md`, `README_ID.md`, `docs/benchmarks*.md`, `docs/agents-and-stdlib*.md`):** Added `clippy -- -D warnings`, `--no-default-features --bin mora-rt` builds, and `macos-latest` / `windows-latest` matrix builds to CI; synchronized `v0.2` limits, clarified local `path`-only `mora.toml` dependencies, added `py.eval` RCE security warnings, and added explicit methodology disclosures under Suite 1 & Suite 2 benchmarks.

### Added (Phase 4 Stage 0.2b: Native C99 AOT for `map[K, V]`, `fs.*`, `os.*`, `proc.run`, & `io.*`)
- **IR, Arena & VM Gating (`src/ir.rs`, `src/arena_planner.rs`, `src/gpu.rs`, `src/vm.rs`, `src/diagnostic.rs`):** Added `IrType::{Map, ProcResult}`, `IrLValueStep::MapIndex`, `FsOpKind`, `MapNew`/`MapLen`/`MapGet`/`MapGetOr`/`MapHas`/`MapSet`/`MapRemove`/`MapKeys`/`MapValues`/`FsOp`/`OsArgs`/`OsExit`/`ProcRun`/`Eprint`/`IoReadLine` instructions, recursive `schema_is_native` and `MapLit`/`MapIndex` lowering, arena tracking for `Map`/`ProcResult` locals and `FsOp`/`IoReadLine`/`ProcRun` allocations, `gpu.rs` register counting, and unified `"native"` -> `E0501` mapping for `--vm`.
- **Conditional `MoraMap` & `C99_OS_RUNTIME` (`src/codegen_native.rs`):** Added sorted binary-search CoW `MoraMap` (`str`/`i64`/`bool` keys, tracked `mora_sys_free`, `mora_eq_*`, `mora_fmt_*`, `mora_mark_shared_*` propagation across `MapKeys`/`MapValues`/nested mutations), conditional `C99_OS_RUNTIME` (zero overhead for numeric or non-OS binaries; dynamically uses `int main(int argc, char **argv)` only when `program_uses_os` is active), POSIX `fs.{read, write, exists, list_dir, mkdir, remove, is_dir}`, `os.{args, exit}`, `io.{eprint, read_line}`, and deadlocked-free multiplexed `poll()` + `fork`/`execvp` `proc.run` returning `MoraProcResult`.

### Added (Phase 4 Stage 0.2a: Native C99 AOT for `str.*`, `list[T]`, `for-in` & Full `schema`)
- **IR & Arena Extensions (`src/ir.rs`, `src/arena_planner.rs`, `src/gpu.rs`, `src/vm.rs`):** Added `IrType::List`, `IrLValueStep` chained lvalue steps, `StrOpKind`, `ListNew`/`ListLen`/`ListGet`/`ListSet`/`ListPush`/`ListAppend`/`ShapeToList`/`StrOp` instructions, recursive `schema_is_native`, `reg_is_shape_list` disambiguation with `ShapeToList` coercion, `Stmt::ForIn`, `append`, and all 12 `str.*` builtins while keeping `--vm` cleanly gated and existing `ShapeList` IR intact.
- **Conditional `C99_SYS_RUNTIME` (`src/codegen_native.rs`):** Emitted only when `program_uses_sys` is true (zero overhead for pure tensor/GGUF/GPU programs), providing `g_mora_sys_arena` + tracked `MoraList` Copy-on-Write cloning (`mora_sys_free`), topologically ordered struct typedefs, per-type mangled `mora_mark_shared_*` / `mora_eq_*` / `mora_fmt_*` (matching `Value::Display`), deep `lvalue_target_c_expr` mutations, strict `int`/`float` string parsing, and exact C99 parity for all 12 `str.*` primitives.

### Added (Phase 4 Stage 0.1: Bootstrap & Core OS Primitives)
- **Ordered CoW `map[K, V]` Type (`src/ast.rs`, `src/types.rs`, `src/value.rs`, `src/parser.rs`, `src/checker.rs`, `src/interpreter.rs`, `src/runtime.rs`, `src/fmt.rs`):** Added first-class `map[K, V]` (`K` in `str`, `i64`, `bool`) backed by `Rc<BTreeMap<MapKey, Value>>` Copy-on-Write semantics, literal syntax `{ k: v }`, explicit `{}` annotation checking, `m[k]` read/assign, `.get(k, default)`, `.has(k)`, `.remove(k)` (enforcing `var` mutability `E0308`), `.keys()`, `.values()`, `.len()`/`len(m)`, `json.parse(raw, map[str, V])` / `json.stringify`, and canonical `mora fmt` formatting.
- **Process Execution, CLI Arg Forwarding & Byte Strings (`src/interpreter.rs`, `src/bundler.rs`, `src/cli.rs`, `src/bin/mora_rt.rs`, `src/diagnostic.rs`, `src/lsp.rs`):** Added `ProcResult` (`.status`, `.stdout`, `.stderr`), synchronous `proc.run(cmd, args, [env: map[str, str]]) -> ProcResult`, `os.args() -> list[str]`, uncatchable `os.exit(code: i64)` (bypasses `try/catch`), `split_bundled_runtime_args` / `mora run ... -- <args...>` argument forwarding, `str.byte_at(text, idx) -> i64`, `str.from_byte(b: 0..=127) -> str`, `E0501` guards for VM/Native lowering, and full LSP hover/completion/semantic-token support.

---

## [0.2.0] - 2026-12-01

### Added (Phase 3 Sprint 2: Richer LSP 3.17 Intelligence)
- **Workspace Discovery & Cross-File Symbol Operations (`src/lsp.rs`):** Added `workspaceFolders` / `rootUri` scanning and transitive `mora.toml` package traversal to support package-aware `textDocument/definition` (`import "pkg"`), `textDocument/references`, `workspace/symbol`, `textDocument/prepareRename`, and cross-file AST lexical `textDocument/rename` (with local shadowing isolation and `-32602` validation on keywords/builtins). Also completed `argmax`, `l2_norm`, `cosine_sim`, `topk`, `sum`, `mean`, `len`, and `mcp`/`db`/`str`/`time`/`io` completions.
- **Quick-Fix Code Actions (`src/lsp.rs`):** Implemented `textDocument/codeAction` (`codeActionKinds: ["quickfix"]`) emitting validated `WorkspaceEdit` fixes for `E0301` (`transpose(...)` / literal dims), `E0302` (`transpose(...)` / matching ctor dims), `E0303` (unify conflicting symbolic dims across function signatures), `E0304` (infer explicit `f32[...]` tensor boundary annotations), and `E0308` (`let` -> `var`).
- **Semantic Tokens (`src/lsp.rs`):** Implemented `textDocument/semanticTokens/full` with full comment, AST scope, tensor `Dim` parameter (`Batch`, `?N`), Vermilion `@`, schema/field, parameter/local, and namespace/builtin classification aligned with [`DESIGN.md`](DESIGN.md).

### Added (Phase 3 Sprint 1: Slim `mora-rt` Runtime Split & Native Package Manager)
- **Dedicated `mora-rt` Runtime Binary (`Cargo.toml`, `src/bin/mora_rt.rs`, `src/lib.rs`, `src/db.rs`, `src/runtime.rs`):** Feature-gated `cli = ["dep:clap"]`, `tls = ["dep:reqwest"]`, and `sqlite = ["dep:rusqlite"]` in `Cargo.toml` with zero new external crates (`Cargo.lock` untouched). Added `[[bin]] name = "mora-rt"` stripping `clap`, `lsp`, `fmt`, `codegen_native`, `gpu`, `ir`, `arena_planner`, and `vm` (plus clean compile-time stubs when built without `sqlite` / `tls`), yielding `3,917,344 B` (`mora-rt` default) and `1,258,424 B` (`~1.20 MiB`, `72.9%` smaller than `4,645,408 B` `mora`) with `--no-default-features` (`mora-rt-slim`). Bundling `examples/linear_relu.mr` against slim `mora-rt` produces a `1,258,853 B` standalone executable.
- **Smart Runtime Selection (`src/bundler.rs`, `src/cli.rs`):** Added `BundleOptions` (`--slim`, `--runtime <bin>`, `MORA_RT_BIN`), AST capability detection (`program_uses_db`, `program_uses_https_literal`), and sibling `mora-rt-slim` / `mora-rt` lookup with transparent fallback to `mora` when `mora-rt` is absent.
- **Native Package Manager & Lockfile (`src/manifest.rs`, `src/module_loader.rs`, `src/cli.rs`):** Implemented zero-crate `mora.toml` parser/serializer, FIPS 180-4 SHA-256 `mora.lock` generator, package import resolution (`import "pkg"` and `import "pkg/sub"` alongside relative `./path.mr`), `mora init`, `mora pkg <list|check|add|lock>`, and automatic fallback to `[package] entry` in `mora.toml` when `[file.mr]` is omitted on `check`, `run`, `build`, and `ir`.

### Added (Phase 2 Sprint 2: GPU Compute Backend via Mora IR)
- **GPU Subgraph Fusion & Kernel Module (`src/gpu.rs`, `src/ir.rs`, `src/arena_planner.rs`, `src/vm.rs`):** Added `IrInstr::GpuMatmulFused`, `GpuActivation` (`none|relu|silu|tanh|sigmoid`), `GpuTarget` (`none|auto|vulkan|cuda|metal`), and `plan_gpu_offload` fusing single-use `2D @ 2D` `MatMul + optional 1D bias + activation` sequences in Mora IR while retaining static tensor shape checks and O(1) Arena memory lifetimes (when autograd is inactive). Added matching VM execution for `GpuMatmulFused`.
- **Zero-Header Live Vulkan 1.0 Compute Runtime (`src/gpu.rs`, `src/codegen_native.rs`):** Embedded `spirv-val`-validated SPIR-V 1.0 compute shaders (`matmul_fused` 16x16 shared-memory tiled kernel & `elem_bin` 256-thread kernel) and a self-contained C99 runtime dynamically loading `libvulkan.so.1` / `libvulkan.1.dylib` via `dlopen` with persistently mapped growable device buffers, zero changes/overhead when `--gpu` is omitted, and runtime knobs `MORA_GPU=0`, `MORA_GPU_TRACE=1`, and `MORA_GPU_MIN_OPS`. Verified live on `Intel(R) HD Graphics 520 (SKL GT2)` across `mlp_compute.mr` (`160` dispatches, exact `checksum=22.6567` parity), `512x512`, and `1024x1024` GEMMs.
- **CUDA & Metal Compute Emitters + CLI Integration (`src/cli.rs`, `src/gpu.rs`):** Added `--gpu [auto|vulkan|cuda|metal|none]` and `--emit-gpu <path>` to `mora build` and `--gpu` to `mora ir`, emitting complete CUDA C++ (`.cu`) and Metal Shading Language (`.metal`/`.mm`) runtimes & kernels alongside `GpuPlanStats`.

### Added (Phase 2 Sprint 1: GGUF K-Quant Kernels & Native/VM Autograd)
- **GGUF K-Quant Codecs (`src/gguf.rs`, `src/codegen_native.rs`):** Added exact 256-element super-block codecs for `Q4_K` (`Q4_K_M` / `Q4_K_S`, GGML type `12`, 144 bytes/block) and `Q6_K` (GGML type `14`, 210 bytes/block) across `gguf.save` (Interpreter) and `gguf.load` across Interpreter, Bytecode VM (`--vm`), and C99 AOT (`--native`).
- **Native & VM Autograd Compilation (`src/ir.rs`, `src/arena_planner.rs`, `src/vm.rs`, `src/codegen_native.rs`):** Added `TensorConst` lowering for constant `json.parse("<lit>", f32[...])` literals plus IR/VM/C99 lowering for `autograd.reset`, `track`, `detach`, `backward`, and `grad` across all 19 differentiable tensor/scalar ops. Conditional `C99_AUTOGRAD_RUNTIME` adds zero overhead or C ABI change to non-autograd `--native`/`--shared` builds (`examples/train_xor.mr` converges identically across all 3 runtimes in `6.30 ms` native C99).
- **Multi-Core Thread Caching (`src/codegen_native.rs`):** Guarded `mora_matmul_tensor` thread-count lookup behind `m >= 16 && work >= 262144` and cached `sysconf(_SC_NPROCESSORS_ONLN)` once via `pthread_once`, eliminating per-call syscall latency on small matrix multiplies.

### Added (Phase 1: AI Second Brain, First-Class MCP Server & Production Stdlib)
- **First-Class MCP Server (`src/mcp.rs`, `E0410`):** Built-in `mcp.tool(name, desc, handler)`, `mcp.serve_stdio(name, ver)` (NDJSON + `Content-Length` fallback), and `mcp.serve_http(addr, name, ver, [workers])` (`GET /health`, `POST /mcp`, persistent keep-alive + multi-worker option) with automatic JSON `inputSchema` generation from Mora `schema` definitions.
- **Embedded SQLite & Vector BLOB Store (`src/db.rs`, `E0409`):** Bundled `rusqlite 0.33.0` (`MORA_BRAIN_DB` / `:memory:` / WAL mode) providing `db.exec`, `db.exec_params`, `db.query`, `db.query_params`, `db.put_vec`, `db.get_vec`, `db.load_vecs`, `db.vec_keys`, and `db.delete_vec`.
- **Vector Retrieval & 1D Tensor Indexing (`src/tensor.rs`):** Builtins `l2_norm`, `cosine_sim` (1D/1D, `[N, D]`/`[D]`, `[M, D]`/`[N, D]`, zero-norm safe), `topk(scores, k) -> list[i64]`, and 1D indexing `scores[idx] -> f32`.
- **Vault String, Directory, Time & IO Stdlib:** Added `str.{split, contains, starts_with, ends_with, lower, upper, trim, replace, slice, join}`, `fs.{list_dir, mkdir, remove, is_dir}`, `time.{now_ms, sleep_ms}`, and `io.{eprint, read_line}`.
- **SSE Token Streaming, Keep-Alive Pool & Multi-Worker HTTP (`src/runtime.rs`, `src/interpreter.rs`):** Added `llm.stream(prompt, [on_chunk_fn])` incremental SSE streaming (works inside `try/catch` & `spawn`/`join`), HTTP/1.1 client keep-alive connection pooling (`MAX_IDLE_PER_HOST = 8`, `30s` TTL, stale-socket retry), server-side persistent keep-alive loops (`timeout=30, max=1000`), and optional multi-worker scaling (`workers: i64` or `MORA_HTTP_WORKERS`) for `http.serve` & `mcp.serve_http`.
- **Benchmark Suite #3 & Examples:** Added `examples/second_brain_mcp.mr`, `examples/streaming_agent.mr`, and reproducible 8-target stdio MCP benchmark in `examples/compare/mcp/` (`mora_bundle`: `6.03 ms` cold start, `92` code LOC, `0` external deps).

---

## [0.1.0] - 2026-11-30

### Added
- **Core Language & Static Shape Type System (`src/checker.rs`, `src/module_loader.rs`):**
  - Clean brace `{ }` syntax without semicolons, Copy-on-Write `let`/`var` semantics, `schema`, `fn`, `extern fn`, `try/catch`, and `test "name" { ... }` blocks with `assert`, `assert_eq`, and `assert_near`.
  - Relative multi-file `import "./path.mr"` with DFS post-order diamond deduplication, missing/cycle checks (`E0204`), and original `file:line:col` diagnostic source maps (`src/span.rs`).
  - Compile-time tensor shape verification (`f32[Batch, D]`, literal dims, NumPy right-aligned broadcasting, `@` shape compatibility `E0301`–`E0303`) and mandatory runtime boundary `?N` checks (`E0304`, `E0305`, `E0402`).
- **Tensors, 7 Transformer Primitives, Autograd & Local GGUF:**
  - Tensor helpers, activations, reductions, and losses (`zeros`, `ones`, `rand`, `transpose`, `relu`, `exp`, `log`, `sigmoid`, `silu`, `tanh`, `softmax`, `argmax`, `sum`, `mean`, `mse_loss`, `cross_entropy`).
  - End-to-end Transformer primitives across Interpreter, `--vm`, and `--native`: `silu`, `rmsnorm`, `embed`, `rope` (split-half), `cache_write`, `kv_attention`, and `causal_attention`.
  - Reverse-mode automatic differentiation (`autograd.reset`, `track`, `detach`, `backward`, `grad`).
  - Offline GGUF v2/v3 weight loading (`gguf.meta`, `gguf.load` for `F32`, `F16`, `BF16`, `Q8_0`, `Q4_0`) across Interpreter, `--vm`, and `--native`, plus `gguf.tensors`, `gguf.set_meta`, and `gguf.save` upsert checkpointing in Interpreter.
- **AI Agent Primitives, Concurrency, HTTP & Python Interop (`src/runtime.rs`, `src/interpreter.rs`, `src/py_bridge.rs`):**
  - Structured `llm.ask(prompt, Schema)` with strict schema validation and retries (`MORA_LLM_MAX_RETRIES`), `llm.embed` / `llm.embed_one`, cooperative `spawn`/`join` over Tokio `LocalSet`, HTTP server `http.serve` (`Request`/`Response`, `http.text`/`json`/`response`), HTTP client (`http.get`/`post`/`get_json`), `json`, `env`, `fs`, and isolated `py.eval` / `py.call`.
  - Lazy boxed `reqwest::Client` (`#[cold]`), direct `TcpStream` `TCP_NODELAY` + zero-copy `read_buf` HTTP/1.1 fast path for plain `http://`, direct `Vec<f32>` embedding deserialization, and zero-`clap` hot dispatch in `src/cli.rs`, shrinking release `mora` to **`3,148,960 B`** (`~3.00 MiB`).
- **Mora IR, Arena Memory Planner, Bytecode VM & Native C99 AOT (`src/ir.rs`, `src/arena_planner.rs`, `src/vm.rs`, `src/codegen_native.rs`):**
  - `mora ir` inspecting lowered register IR and O(1) `ARENA_MARK`, `PROMOTE_TO_CALLER`, and loop-safe `ARENA_RESET` plans.
  - Register Bytecode VM (`mora run --vm`) and multi-core `pthread` (`MORA_NUM_THREADS`) cache-blocked AVX2/FMA & ARM NEON C99 AOT (`mora build --native`, `--portable`, `--emit-c`), bidirectional `extern fn` + `--link`, C ABI shared exports (`--shared --emit-header`), conditional `C99_GGUF_RUNTIME`, and explicit `E0501` boundary reporting.
- **CLI Tooling, LSP 3.17, Editor Packs & Design System:**
  - Built-in `mora test` runner, canonical comment-preserving `mora fmt`, structured `--json` diagnostics (`E0101`–`E0501`), `--trace` API key redaction (`***`), and pure-Rust `mora lsp` (`src/lsp.rs`).
  - Integrations for VS Code / Cursor / Windsurf (`editors/vscode/` + `package-vsix.py`), Antigravity IDE, Zed, FluxCode, Neovim, Helix, Sublime Text, and Emacs (`editors/`), Graphite & Vermilion SVG brand suite (`assets/brand/`, [`DESIGN.md`](DESIGN.md)), complete bilingual docs (`docs/` + `README*.md`), English Agent Skills (`SKILL.md`, `skills/`), [`llms.txt`](llms.txt), and reproducible benchmark suites (`examples/compare/` + `examples/compare/compute/`).
