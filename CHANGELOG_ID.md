# Catatan Perubahan (Changelog)

> Bahasa: [English](CHANGELOG.md) | **Bahasa Indonesia**

Seluruh perubahan penting pada **Mora (`.mr`)** dicatat di dokumen ini mengikuti format [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) dan Semantic Versioning.

---

## [Unreleased]

### Fixed
- Memori build Android tidak lagi bertambah di setiap frame, event, dan worker hasil `spawn`: export C bertipe void sekarang berjalan dalam scope alokasi yang dipakai bersama thread yang di-spawn-nya, dan dibebaskan saat export serta thread tersebut selesai. Kode host C harus menyalin string yang ingin disimpan. Target lain tetap seperti sebelumnya. Berlaku untuk backend native Rust.
- `http.serve` native dengan `workers > 1` menerima satu koneksi per wakeup, jadi lonjakan koneksi tersebar ke semua loop worker, bukan diambil beberapa sekaligus oleh satu loop. Tes regresi worker paralel sebelumnya gagal sekitar 3 dari 8 kali jalan.
- `mora build --wasm` sekarang gagal dan menghapus keluaran saat target `.wasm` bukan modul Wasm (misalnya `MORA_WASM_CC=cc` menulis ELF dengan exit 0).
- `packages/game/mora.toml` tidak lagi memakai field `edition` yang tidak dikenal, jadi `mora pkg check` menerimanya.
- Kegagalan `json.parse` di dalam handler `http.serve` native (misalnya `"messages": "teks"` padahal schema minta list) tidak lagi mematikan seluruh server. Request itu dibalas `400 {"error": ...}` dan proses tetap melayani. Parser envelope MCP memulihkan state catch luar, jadi keduanya aman bersarang.
- Worker demo `android-native` tidak lagi menimpa `story.txt` milik run yang lebih baru: worker mengecek run-nya masih terbaru sebelum menulis, dan tiap run memakai file sementara sendiri.
- AOT native tidak lagi gagal compile dengan `unknown type name MoraSchema_X` saat sebuah `schema` punya field `Bytes`: schema seperti itu sebelumnya diam-diam terbuang dari IR.

### Added
- `packages/net/redis/src/redis_client.mr`: client koneksi Redis (blocking) di atas `net.tcp_connect` (`redis_open` dengan AUTH/SELECT, `redis_exec`, `redis_pipeline`, `redis_get`/`set`/`set_nx`/`del`/`incr`/`expire`/`publish`, `redis_subscribe` + `redis_next_message`, `redis_parse_url`). Hanya RESP2, tanpa read timeout; connect yang gagal mengabort proses native. `redis.mr` tidak diubah supaya tes bootstrap morac tetap jalan.
- `scripts/check-packages-isolated.sh` menjalankan `mora pkg check` pada setiap paket di tempat dan pada salinan tunggal, dan CI menjalankannya untuk PR yang menyentuh `packages/`. Paket yang mengimpor paket tetangga lewat path relatif (`browser-engine`, `workflow`, `android-widgets`) atau butuh builtin khusus morac (`mcp`, `onnxruntime`) dicatat beserta alasannya di `packages/isolation-exceptions.txt`.

### Changed
- Android: `store_shared_get`/`store_shared_set` (16 slot atomik) membuat worker `spawn` dan event loop bisa berbagi state, dan `g_app` di host sekarang berlaku untuk seluruh proses supaya worker bisa membaca asset. Demo `android-native` menjalankan load dan decode LLM di worker, bukan di callback sentuh, dan membatalkannya saat BACK atau Pause.
- `docs/native-compiler-defaults.md` mendaftar program yang lolos `mora check` tetapi butuh `MORA_NATIVE_COMPILER=rust` (`http.serve` dengan `Request`, tipe callback `fn(...)`, `--gpu`, `--freestanding`).
- `http.serve(addr, handler, workers)` native sekarang memakai `workers` (maks 64): tiap worker menjalankan event loop sendiri di listener yang sama, dan satu koneksi tetap di loop yang menerimanya. `workers <= 1` tetap satu loop. Koneksi diam atau request setengah terkirim ditutup setelah 30 detik.
- README dan `docs/native-aot-and-vm_ID.md` sekarang menyebut `--gpu` butuh backend native Rust (paket rilis yang default-nya morac keluar dengan kode 2) dan `gguf.save`/`gguf.set_meta` terkompilasi native dengan backend Rust.

## [0.6.5] - 2026-12-13

### Ditambahkan
- Build APK Android dari `.mr` untuk perangkat ARM64 dan emulator x86_64 lewat host NativeActivity bersama. App bisa memilih host IME untuk keyboard, clipboard, dan izin runtime.
- Sertakan aset dalam APK, simpan file privat, dan gunakan status lifecycle serta inset safe area di app Android.
- Tanda tangani APK untuk distribusi langsung. Upgrade APK bertanda tangan di Android 11 ARM64 mempertahankan draft privat. Pengemasan AAB belum tersedia.

### Batasan
- GPU residency untuk milestone training Transformer lokal belum terverifikasi.

### Diperbaiki
- VM mencatat gradien autograd untuk operasi Transformer dan shape, normalisasi L2, serta akar kuadrat skalar.
- Fallback CPU saat alokasi buffer CUDA gagal tetap menerapkan aktivasi terfusi.
- Menjalankan blok `defer` leksikal pada keluar `if`/`while`, `break`, `continue`, dan `?` di compiler self-hosted, dengan nama yang diresolusi pada scope pendaftarannya.
- Melaporkan overflow integer native, pembagian dengan nol, dan konversi `int(str)` di luar rentang alih-alih membungkus, mentrap, atau menyaturasi diam-diam.
- Menolak literal integer desimal di luar `i64` dan field schema duplikat pada compiler self-hosted.
- Memformat `str(tensor)` pada build native, termasuk nilai non-finit.
- Mengizinkan variabel bernama `list` atau `map` untuk mengindeks nilai, serta menerima argumen tipe majemuk multibaris, dalam tanda kurung, dan dengan trailing comma.
- Melaporkan runtime error VM dengan lokasi source saat IR membawa span, dan melaporkan closure yang tidak didukung di VM sebagai `E0501`.
- Menjalankan blok `defer` leksikal yang tertunda secara LIFO ketika program Bytecode VM gagal saat runtime, dengan error asli dan lokasi source tetap dipertahankan.
- Menolak parameter duplikat, varian enum duplikat, arm `match` integer/string duplikat, dan `extern fn main` pada compiler self-hosted.
- Menolak deklarasi `enum` generik serta `return`/`break`/`continue`/`?` di dalam `defer`, sesuai compiler referensi.
- Melewati impl generik yang bound trait-nya tidak terpenuhi alih-alih gagal saat instansiasi schema, serta menerima deklarasi `extern fn` tanpa tipe return.

---

## [0.6.2] - 2026-12-07

### Ditambahkan
- **Pondasi Kriptografi & Web3 (PR #102-#103):** Menambahkan RFC 7748 X25519 pure-Rust & pure-C99 (`crypto.x25519_keypair`, `crypto.x25519_dh`), Ethereum Keccak-256 (`crypto.keccak256` padding `0x01`), serta `packages/web3` (`mora-web3` untuk selector ABI ERC-20, checksum EIP-55, encoding word ABI, RLP, dan JSON-RPC 2.0 EVM).
- **Stdlib Matematika Skalar (`math.*`, PR #106):** Menambahkan `math.{pi, e, sin, cos, tan, asin, acos, atan, atan2, sqrt, pow, floor, ceil, round, abs, exp, ln, min, max, clamp}` di Checker, Interpreter, IR, Native C99 AOT (`<math.h>` + autograd `MoraAgF32`), dan LSP.
- **Paket Verifikasi Formal & Agen AI 17-Role (PR #104-#105):** Menambahkan `packages/verify` (`mora-verify` orkestrator Lean 4 & Z3 dengan deteksi `sorry`/`admit` dan prompt perbaikan) dan `packages/agent` (`mora-agent` orkestrator 17 role, planner dependensi, executor, judge dengan eskalasi manusia, advisor council, dan guard budget).
- **Roadmap Fase 8 (PR #101):** Menambahkan Fase 8.1-8.5 (`docs/roadmap_ID.md`) meliputi C99 bare-metal freestanding, primitif MMIO/atomics/inline-asm, target 5 OS (Linux/Windows/macOS/Android/iOS), multi-OS kernel personality, dan pondasi grafis 3D/CAD/DCC.

---

## [0.6.1] - 2026-12-07

### Ditambahkan
- **Tooling & Optimasi Native (PR #96):** Menambahkan `mora build --native --lto` (LTO seluruh program `-flto` + `-Wl,-s` di Linux, `/GL` + `/LTCG` di MSVC) dan runner microbenchmark bawaan `mora bench` (`fn bench_*` dengan `--iters`, `--warmup`, `--filter`, `--json`).
- **Primitif FFI Desktop, Game & Win32 (PR #90, #98):** Menambahkan `ffi.{alloc, free, read_i64, write_i64, read_f32, write_f32, read_u32, write_u32, read_u8, write_u8, read_ptr, write_ptr}` serta `str.{to_utf16_bytes, from_utf16_bytes}` di Interpreter, IR, Native C99 AOT, dan LSP.
- **Paritas Stdlib & Paket Modular (PR #91-#95, #98-#99):** Menambahkan I/O biner endian `bytes.*`, `Bytes.set`, paritas `path.*`, `ai_router.call_chat`, serta 9 paket resmi baru di `packages/` (`protobuf`, `context`, `graph`, `quickjs`, `hls`, `tls-impersonate`, `raylib`, `collections`, `sync`).

### Performa
- **Cache Prepared Statement SQLite & Benchmark Suite 4 HTTP CRUD (PR #97):** Menambahkan cache 64-slot prepared statement SQLite di `src/codegen_native/runtime/db.c` dan `serde_helpers.rs`. Pada Suite 4 (`16` worker keep-alive konkuren, `3,200` request), `mora_native_lto` mencatat **`3,719.7 req/sec`**, p50 `3.401 ms`, p99 `14.503 ms`, cold start `31.41 ms`, binary `1.18 MiB`, dan idle RSS `3,812 KiB` (mengalahkan `go_release` di setiap metrik).

---

## [0.6.0] - 2026-12-07

### Ditambahkan
- **Cutover Self-Hosting `morac` Tahap 3 & CI Cepat (PR #64):** Menyelesaikan bootstrap self-hosting tahap 3 (`morac 0.6.0-dev`), `scripts/build-morac.sh` rebuild tanpa Rust, dan jalur cepat PR zero-Rust di CI.
- **Stdlib Track 1 & 13 Paket Modular Resmi (PR #65-#74, #83-#84, #86, `pqc`):** Menambahkan `bytes.*` I/O biner endian, `path.*`, `fs.{stat, lstat, copy, temp_dir, atomic_write, glob}`, `crypto.{random_bytes, sha512, blake2b, ed25519_*}`, `proc.{spawn_ex, kill_tree, read_stdout, read_stderr}`, serta 13 paket pure-`.mr`/FFI di `packages/` (`cli`, `http`, `mcp`, `workflow`, `media`, `redis`, `postgres`, `html`, `onnxruntime`, `ai-router`, `optim`, `webview`, `pqc` NIST FIPS 203 ML-KEM / FIPS 204 ML-DSA + hybrid AES-256-GCM envelope).
- **Op Tensor/ML, DX, WebAssembly & LSP (PR #83-#86):** Menambahkan `reshape`, `permute`, `concat`, dan `split` di Interpreter/`--vm`/`--native`, runner paralel `mora test --fast`, generator `mora docker`, target `mora build --wasm`, test kompatibilitas 9Router/OpenAI, serta hover bentuk tensor di `mora lsp`.
- **Pembekuan Sintaks Inti, `llms.json` & Workflow Prerelease (PR #75-#78, #81-#82):** Meresmikan stabilitas sintaks `v0.5+` -> `v1.0.0` (`docs/stability.md`), menambahkan index `llms.json` + link GitHub/raw di seluruh skill, dan mendukung tag prerelease `build-dev-YYYY-MM-DD-HH-MM`.

### Performa
- **Microkernel GEMM AVX2/FMA 6x16 (PR #79-#80):** Mempercepat Suite 2 `mora_native_1t` dari `422.65 ms` menjadi `155.32 ms` (2,68x lebih cepat dari Mojo 1.2 1T), `mora_native` menjadi `175.06 ms`, dan `mora_vm` menjadi `433.72 ms` (26,7x lebih cepat), serta Suite 3 `mora_native` MCP + SQLite mencatat cold start `3.21 ms` dan sesi 33-msg `5.52 ms` (mengungguli Rust `rusqlite`).

---

## [0.5.0] - 2026-12-06

### Ditambahkan
- **Paritas Native AOT & Cross-OS (PR #41-#45):** Menambahkan paritas Windows Native AOT penuh (MSVC `/Fo` multi-source C build, `InitializeSRWLock`, cakupan CI `windows-latest`), C-ABI FFI (`Ptr`, `extern fn`, skema C-ABI, callback, konfigurasi `[native]`, `dlopen`/`staticlib`), konkurensi AOT (`spawn`/`join`, `chan[T]`, `select`, `Mutex[T]`), Unix domain socket (`unix.*`), serta HTTP client/server Native AOT.
- **`mora-fast` & Content-Addressed Store (PR #46):** Menambahkan `mora-fast` tanpa dependensi eksternal, store CoW reflink `~/.mora/store`, backend PE64 x64 langsung (`--x64`), `mora size`, `mora doctor`, `mora self-update`, `install.sh --dev`, `--gui`, dan `--timings`.
- **Ekspansi Bahasa Inti & Stdlib (PR #47-#53):** Menambahkan operator bitwise, CoW `Bytes`, LIFO `defer`, `regex.*` (Thompson NFA), `toml.parse`/`yaml.parse`, `gzip.*`/`zip.*`, `os.signal_chan`, `proc.spawn`/`ChildProc`, `http.download` (resume `Range`)/`get_bytes`/`post_bytes`/`multipart`/`http.sse`/`http.request_ex`/cookies, `crypto` (SHA-1, HMAC-SHA256, JWT, AES-128/256-GCM, AES-CBC PKCS#7, HKDF-SHA256, PBKDF2-SHA256, scrypt, Argon2id, P-256 ECDH/ECDSA), `io.read_exact`/`write_bytes`, `net.*` TCP/UDP dengan `select`, `ws.*` WebSocket client/server RFC 6455, `http.sse_writer`, proxy SOCKS5, `term.*`/`pty.*`/`fs.watch`/`fs.walk_parallel`, `sys.*`/`mmap`/`safetensors`/`bpe`, serta Generics + Traits (`trait` / `impl Trait for Type`).

### Keamanan & Tooling
- **Penguatan Keamanan, Dokumentasi, Evals, Skills & CI (PR #54):** Memperbaiki 9 temuan audit keamanan (penjaga overflow `SIZE_MAX`/`MORA_HTTP_MAX_BODY_BYTES` & chunked framing di runtime C99, SHA-256 + direktori privat `0700` + `O_CREAT|O_EXCL` di `hybrid.rs`, batas kedalaman/alokasi GGUF, batas dekompresi arsip 64 MiB, upgrade `rusqlite` `0.43.0` untuk `RUSTSEC-2026-0459`, validasi CRLF/request-smuggling HTTP, bind default `127.0.0.1` + `MORA_MCP_TOKEN` constant-time, serta fix blocking mode `accept()` WebSocket/TCP), pembaruan positioning AI-First General-Purpose Systems / CLI / Daemon / Production Backend, perluasan `evals/tasks*.md` menjadi 12 tugas, sinkronisasi `SKILL.md`/`skills/`/`AGENT.md`, dan optimasi CI PR.

---

## [0.4.1] - 2026-12-05

### Ditambahkan
- **Primitif Stdlib Server Produksi & Second-Brain (Fase 5 Prioritas 5, PR #38):** Menambahkan namespace `crypto` (`crypto.sha256`, `crypto.ct_eq`, `crypto.random_hex`, `crypto.uuid4`), stempel waktu UTC RFC-3339 `time.now_iso()`, `http.query_param(query, key) -> Option[str]`, `mcp.dispatch_jsonrpc(body, name, ver) -> str` untuk server satu port REST + auth + MCP di `http.serve`, serta pemuatan vektor batch `db.load_vecs_by_keys(path, table, keys)` (`f32[?N, ?D]`), lengkap dengan hover/completion LSP 3.17, `E0304`/`E0501`, dan suite uji `p33_second_brain_stdlib_primitives`.
- **Portal Bahasa Mora 5 Halaman, Proxy Installer Domain & SEO Teknis (`website/`, PR #36, PR #37):** Merancang ulang `website/` menjadi portal multi-halaman (`index.html`, `docs.html`, `stdlib.html`, `benchmarks.html`, `download.html`, `404.html`), menambahkan rewrite installer domain (`/install.sh`, `/install`, `/install.ps1`), `robots.txt`, `sitemap.xml`, `llms.txt`, `og-card.png`, dan skema JSON-LD `@graph`.

---

## [0.4.0] - 2026-12-05

### Ditambahkan
- **Blok `impl` & Method pada `schema` dan `enum` (PR #31):** Menambahkan dukungan penuh `impl Target { ... }` di Lexer, Parser, Type/Shape Checker, Interpreter, Bundler V2 (`MORA_BUNDLE_V02!`), IR/Arena Planner/GPU/Bytecode VM, C99 AOT native (`mora_m<len>_<T>_<m>`), Formatter, LSP 3.17 (hover, simbol outline, completion `Type::`/`obj.`), dan `morac` *self-hosted* 3 tahap (`mc_m<len>_<T>_<m>`, terverifikasi di `p32_v04_impl_methods_full_stack`):
  - Fungsi/konstruktor asosiasi (`Type::fn(...)`), resolusi `Self` di tipe, struct literal, dan varian (`Self::Variant`), method immutabel `self`, serta method mutasi `var self` (`E0308` pada `let`, write-back copy-in/copy-out pada field bersarang, elemen list terindeks, `return` awal, `spawn`, dan postfix `?`).
  - Nama method pengguna mendahului method built-in tanpa bentrok (mis. `.len()`, `.get()`) dan menyatukan dimensi tensor simbolik (`f32[B, 4] -> f32[B, 2]`).
  - Menambahkan contoh idiomatik [`examples/impl_methods.mr`](examples/impl_methods.mr) dan menyelaraskan grammar/snippet editor (`editors/vscode/`, `editors/neovim/`, `editors/emacs/`).
- **Threading Win32 Native & Driver Compiler C Windows (PR #30):** Mengganti `#include <pthread.h>`/`<unistd.h>` tanpa syarat di [`src/codegen_native/runtime/preamble.c`](src/codegen_native/runtime/preamble.c) dengan guard `_WIN32` (`_beginthreadex`, `InitOnceExecuteOnce`, `__declspec(dllexport)`) vs POSIX, serta memperbarui `src/codegen_native/driver.rs` untuk mendeteksi otomatis `MORA_CC`, MSVC `cl`, `clang`, atau `gcc` dengan flag kompilasi yang sesuai.
- **Paket Produksi `mora-registry` (PR #29):** Menambahkan [`registry/Dockerfile`](registry/Dockerfile), unit `systemd` [`registry/deploy/mora-registry.service`](registry/deploy/mora-registry.service), penjaga batas ukuran `max_body_bytes` (`413`) serta rate limit publish 60 detik (`429` + `Retry-After`), dan halaman indeks HTML/JSON di `GET /` (`registry/src/web.mr`).
- **Templat Proyek `mora init --template` (PR #28):** Menambahkan `--template <default|agent|mcp|daemon|tensor>` ke `mora init` (`src/manifest.rs`, `src/cli.rs`) untuk langsung membuat `mora.toml` + `src/main.mr` + blok `test` terformat rapi untuk proyek AI agent, MCP server, daemon orchestrator, maupun tensor native (`p31_init_templates_check_fmt_test_and_run`).

### Diubah & Pemaketan
- **Modernisasi GitHub Actions Node 24 (PR #28):** Memperbarui workflow CI dan rilis ke aksi kompatibel Node 24 (`actions/checkout@v5`, `actions/setup-node@v5`, `actions/upload-artifact@v6`, `actions/download-artifact@v7`, `actions/github-script@v8`).
- **Pinning Checksum Terverifikasi (PR #27):** Menyematkan hash SHA-256 `v0.3.1` terverifikasi di [`packaging/homebrew/mora.rb`](packaging/homebrew/mora.rb) dan [`packaging/arch/PKGBUILD`](packaging/arch/PKGBUILD).
- **Sinkronisasi Dokumentasi Dwibahasa & AI Skills:** Memperbarui `README*.md`, `SKILL.md`, `skills/mora*/SKILL.md`, `llms.txt`, dan `docs/*` (EN + ID) untuk `v0.4.0` (method `impl`, `--template`, `MORA_CC`, C99 Win32 native, dan status Fase 5).

---

## [0.3.1] - 2026-12-04

### Ditambahkan
- **Server Registry Paket Mandiri (`registry/`, PR #23):** Menambahkan server `mora-registry` murni Mora (`registry/src/main.mr`, `registry/mora.toml`, `registry/tests/registry_test.mr`) dengan penyimpanan SQLite WAL (`db.*`), validasi bundel `mora-pkg-v1` & SHA-256 FIPS 180-4 murni Mora (`path\0content\0` terurut kanonik), autentikasi bearer publish, mode read-auth opsional, panduan dwibahasa (`registry/README.md` / `registry/README_ID.md`), dan pengujian E2E `p29_mora_registry_server_e2e`.
- **Paritas Kompiler Self-Hosting `morac` Tahap 2c & UTF-8 Penuh (`compiler/src/`, `tests/integration.rs`, PR #24, PR #25):**
  - Menambahkan lexing literal integer oktal `0o`/`0O` dan heksadesimal `0x`/`0X` (pemisah `_`, validasi batas `i64` & radix tak valid di `compiler/src/lexer.mr`) serta format identik `morac fmt` (`compiler/src/fmt.mr`).
  - Menambahkan `os.pid() -> i64` dan `os.chmod(path: str, mode: i64) -> void` pada `checker.mr`, `codegen_c.mr`, dan `runtime_c.mr` (`mc_os_pid`, `mc_os_chmod`).
  - Menambahkan resolusi dependensi registry jarak jauh `mora-pkg-v1` (`pkg = { version = "...", [registry = "..."] }`) pada `compiler/src/manifest.mr` dengan parser JSON murni Mora (tanpa `try/catch`), transport HTTP lewat `curl`, cache offline (`MORA_PKG_CACHE`/`MORA_HOME`/`HOME`), serta verifikasi SHA-256 anti-tamper terhadap `mora.lock` / `.mora-pkg-sha256`.
  - Memperbarui `compiler/src/{lexer,fmt,manifest}.mr` dengan kursor karakter/byte tersinkron (`lex_utf8_width`, `mf_utf8_lead_width`) agar komentar, literal string, dan `mora.toml` UTF-8 multi-byte bekerja identik dengan kompiler Rust, teruji di `p30_stage2c_morac_radix_os_and_registry_deps`.
- **Update Grammar & Snippet Ekstensi VS Code (`editors/vscode/`, PR #25):** Memperbarui `syntaxes/mora.tmLanguage.json` (pemisah `_` di literal angka desimal/float, `void`, `swiglu_ffn`), menambahkan 18 snippet kode Fase 4 pada `editors/vscode/snippets/mora.json` (`fn`, `main`, `schema`, `enum`, `match`, `test`, `chan`, `select`, `procspawn`, `sigchan`, `unixlisten`, `httpserve`, `httpreq`, `httpsse`, `llmask`, `llmchat`, `tomlparse`, `mcptool`), dan memperbarui metadata serta README ekstensi.

### Diperbaiki
- **VSIX Rilis & Checksum (PR #22):** Menambahkan job deterministik `build-vsix` pada `.github/workflows/release.yml`, memperbaiki race condition pada `.github/workflows/publish-extension.yml`, memperbarui `packaging/README*.md`, serta menyematkan checksum SHA-256 terverifikasi `v0.3.0` di `packaging/homebrew/mora.rb` dan `packaging/arch/PKGBUILD`.

---

## [0.3.0] - 2026-12-03

### Ditambahkan (Fase 4 Tahap 4d: Klien Registry Paket Jarak Jauh & `mora publish`)
- **Publikasi Paket ke Registry, Instalasi Berversi & Cache Terverifikasi `mora.lock` (`src/manifest.rs`, `src/cli.rs`, `tests/integration.rs`):** Menambahkan `DependencySource::Registry { version, registry }` serta `LockedDep.{version, registry}` untuk deklarasi `pkg = { version = "...", [registry = "..."] }` di `mora.toml` maupun `mora pkg add <name> --version <semver> [--registry <url>]`, pengemas/pembuka bundel deterministik `mora-pkg-v1` (`pack_package_bundle`, `unpack_package_bundle` berpenjaga anti path-traversal/duplikat/ukuran serta verifikasi SHA-256 kanonik bundel terhadap `mora.lock`), cache lokal offline (`MORA_PKG_CACHE` / `~/.mora/pkg/registry`), transport HTTP via `RuntimeClient::http_request` (`MORA_REGISTRY_URL` default `https://registry.mora-lang.org`, `MORA_REGISTRY_TOKEN`), serta perintah `mora publish` / `mora pkg publish` (`--manifest`, `--registry`, `--token`, `--dry-run`, `--no-verify`, `--json`), teruji end-to-end termasuk eksekusi offline di `mora run`, `mora build`, dan `mora build --native` lewat `p28_phase4_pkg_registry_publish_and_install`.

### Ditambahkan (Fase 4 Tahap 4c: Tool Calling Multi-Turn `llm.chat` & Parser TOML Murni Rust `toml.parse`)
- **Chat/Tool Calling OpenAI Multi-Peran, Stdlib `toml.parse` & Dekode `Option[T]` JSON/TOML (`src/{manifest,runtime,ir}.rs`, `src/checker/`, `src/interpreter/`, `src/bundler/mod.rs`, `src/lsp/`, `tests/integration.rs`):** Menambahkan parser TOML 1.0 murni Rust `parse_toml_to_json` pada `src/manifest.rs` yang diekspos sebagai `toml.parse(raw: str, TargetType) -> TargetType` (mendukung tabel, dotted key, `[[array_of_tables]]`, inline table bersarang, string multiline, escape unicode, integer berbagai basis/float, dan error `e.kind == "toml"`), dukungan `Type::Option(inner)` pada `schema_to_json_schema`/`json_value_to_mora_value` (opsional pada `required` dan dekode field hilang/null menjadi `None`), serta `llm.chat(messages: list[map[str, str]], [tools: list[map[str, str]]], [options: map[str, str]]) -> map[str, str]` (definisi tool lewat `"schema"` Mora atau JSON `"parameters"`, opsi `model`/`temperature`/`max_tokens`/`tool_choice`/`response_format`, pengembalian `role`/`content`/`finish_reason`/`tool_calls`/usage token, serta aman di-`push` langsung ke riwayat pesan), docs/completion LSP 3.17, penjagaan `E0501` pada `--vm`/`--native`, dan verifikasi E2E pada `p27_phase4_llm_chat_tools_and_toml_parse`.

### Ditambahkan (Fase 4 Tahap 4b: Request & Header HTTP Generik `http.request`, `Response.headers` & Klien SSE `http.sse`)
- **Request HTTP Berheader Kustom, Header Response Penuh & Stream SSE Generik (`src/{value,runtime}.rs`, `src/checker/`, `src/interpreter/`, `src/bundler/`, `src/ir.rs`, `src/lsp/docs.rs`, `tests/integration.rs`):** Menambahkan `HttpResponse.headers: BTreeMap<String, String>`, `http.request(method: str, url: str, [headers: map[str, str]], [body: str], [timeout_ms: i64]) -> Response` (validasi method/CRLF/karakter kontrol, penyensoran header otorisasi sensitif di trace/error, mengembalikan status 3xx/4xx/5xx langsung pada `Response`, timeout `timeout_ms` opsional, berjalan lewat keep-alive pool HTTP, TLS `reqwest`, dan runtime ramping `--slim`), argumen opsional ke-4 `headers` di `http.response(status, content_type, body, [headers])` (menyaring override header framing di `write_http_response_with_keep_alive`), field `Request.headers` / `Response.headers` (`map[str, str]`) dan lookup `Response.header(name)` *case-insensitive*, serta `http.sse(url: str, [headers: map[str, str]], [body: str], [method: str]) -> chan[map[str, str]]` berstandar WHATWG (`"event"`, `"data"`, `"id"`, opsional `"retry"`) dengan penutup koneksi *cancel-safe* saat `events.close()`, docs/completion LSP 3.17, penjagaan `E0501` di `--vm`/`--native`, serta verifikasi E2E pada `p26_phase4_http_request_and_generic_sse`.

### Ditambahkan (Fase 4 Tahap 4a: Kontrol OS `os.{chmod, pid}`, Kanal Sinyal `os.signal_chan` & Unix Domain Socket `unix.*`)
- **Literal Oktal/Heksadesimal, Kanal Sinyal & Unix Domain Socket (`Cargo.toml`, `src/{lexer,ast,types,value,ir,vm,fmt}.rs`, `src/checker/`, `src/interpreter/`, `src/bundler/`, `src/codegen_native/`, `src/lsp/`, `tests/integration.rs`):** Menambahkan lexing literal integer `0o`/`0x` (`src/lexer.rs`, `src/fmt.rs`), `os.pid() -> i64` dan `os.chmod(path: str, mode: i64) -> void` di Interpreter, Bundler, maupun C99 `--native` (`IrInstr::OsPid`/`IrInstr::OsChmod`), `os.signal_chan(signals: list[str]) -> chan[str]` bebas `unsafe` memakai `tokio/signal` (`SIGINT`, `SIGTERM`, `SIGHUP`, `SIGUSR1`, `SIGUSR2`), serta `UnixListener` / `UnixStream` (`unix.listen(path, [mode = 0o600])`, `unix.connect(path)`, `.accept([timeout_ms])`, `.read_line([timeout_ms])`, `.write`, `.write_line`, `.close`, `.path`, plus dukungan `select` *cancel-safe* untuk `.accept()` dan `.read_line()`), tag codec V2 (`Type::UnixListener=20`, `Type::UnixStream=21`, `TypeAnn::UnixListener=16`, `TypeAnn::UnixStream=17`, `SelectSource::UnixAccept=5`), docs/completion/semantic-token LSP 3.17, penjagaan `E0501` pada `unix.*`/`os.signal_chan`, serta verifikasi E2E pada `p25_phase4_os_chmod_signals_and_unix_sockets`.

### Ditambahkan (Fase 4 Tahap 3b: Kanal Konkurensi Multi-Sumber `chan[T]` & `select`)
- **Kanal Bertipe `chan[T]` & Multiplexing `select` (`src/{ast,parser,types,value,ir,fmt}.rs`, `src/checker/`, `src/interpreter/`, `src/bundler/`, `src/lsp/`, `tests/integration.rs`):** Menambahkan `chan[T]` (`TypeAnn::Chan` tag `15` / `Type::Chan` tag `19` dan `ExprKind::Select` tag `18` di `MORA_BUNDLE_V02!`), konstruktor kontekstual `chan([cap])` / `chan.new(T, [cap])` (unbounded dan bounded *backpressure* FIFO), 7 method (`.send(v) -> bool`, `.try_send(v) -> bool`, `.recv([timeout_ms]) -> Option[T]`, `.try_recv() -> Option[T]`, `.close() -> void`, `.is_closed() -> bool`, `.len() -> i64` serta `len(ch)`), wakeup `tokio::sync::Notify` *cancel-safe* tanpa memegang borrow `RefCell` melewati `.await`, serta `select { ... }` *round-robin* yang adil untuk kanal `chan[T]`, pipe `stdout`/`stderr` `ChildProc` (`.read_line()` / `.read_stderr_line()`), `timeout(ms)`, dan `default` (mendukung blok `src => v { ... }` maupun ekspresi `let v = src => expr`), hover/completion/semantic-token LSP 3.17, penjagaan bersih `E0501` pada `--vm`/`--native`/`--shared`, serta verifikasi E2E pada `p24_phase4_chan_and_select_concurrency`.

### Ditambahkan (Fase 4 Tahap 3a: Pipe Subproses Dua Arah `proc.spawn` & `ChildProc`)
- **Handle Subproses Streaming Dua Arah (`src/{ast,parser,types,value,runtime}.rs`, `src/checker/`, `src/interpreter/`, `src/bundler/codec.rs`, `src/ir.rs`, `src/lsp/`, `tests/integration.rs`):** Menambahkan tipe `ChildProc` (`TypeAnn::ChildProc` tag `14` / `Type::ChildProc` tag `18` di `MORA_BUNDLE_V02!`) dan `proc.spawn(cmd: str, args: list[str], [env: map[str, str]]) -> ChildProc` dengan pembaca pipe `stdout`/`stderr` non-blocking per baris, isolasi *process-group* tanpa `unsafe` (`CommandExt::process_group(0)` + `kill(-pgid)` saat `Drop`/`kill()`/timeout di Unix), 10 method async (`.pid()`, `.is_alive()`, `.write(s)`, `.write_line(s)`, `.close_stdin()`, `.read_line([timeout_ms])`, `.read_stderr_line([timeout_ms])`, `.try_read_line()`, `.wait([timeout_ms])`, `.kill()`), dukungan member `.spawn` di parser & formatter rapat (`src/fmt.rs`), hover/completion/semantic-token LSP 3.17, penjagaan bersih `E0501` pada `--vm`/`--native`/`--shared`, serta pengujian E2E `p23_phase4_proc_spawn_bidirectional_pipes_timeout_and_kill`.

### Ditambahkan (Fase 4 Tahap 2b: `morac fmt`, `morac test`, `morac run` & Resolusi Paket `mora.toml`/`mora.lock`)
- **Formatter Kanonik & Test Runner CLI (`compiler/src/{fmt,lexer,ast,parser,checker,codegen_c,main}.mr`):** Menambahkan [`compiler/src/fmt.mr`](compiler/src/fmt.mr) (`morac fmt <files...> [--check] [--stdout]`) dengan pemeliharaan komentar yang menghasilkan format identik byte-per-byte dengan `mora fmt` (termasuk normalisasi `;` serta literal `schema`/`map`/struct satu baris), parsing/checking/emisi C99 blok `test "nama" { ... }` kontekstual (`emit_c99_tests` + `morac test [paths...] [--filter substr]` terisolasi per test), serta `morac run [file.mr] [-- <args...>]` dengan penerusan argumen dan exit code.
- **Manifest & Resolusi Dependensi Paket (`compiler/src/{manifest,loader,main}.mr`, `tests/integration.rs`):** Menambahkan [`compiler/src/manifest.mr`](compiler/src/manifest.mr) murni Mora (parser `mora.toml`, pembaca `mora.lock`, SHA-256 murni Mora untuk slug repo git, resolusi dependensi `path` & `git` termasuk submodul `pkg/sub`, serta penemuan entry default ketika `<file.mr>` dihilangkan pada `check`/`run`/`emit-c`/`build`). Lolos bootstrap *fixed-point* 13 modul (`stage2.c == stage3.c` di `p20_`) serta pengujian lengkap `p22_stage2b_morac_fmt_test_run_and_manifest` lewat `morac_stage2`.

### Ditambahkan (Fase 4 Tahap 2a: Tensor, Shape Checker `E0301`-`E0305`, Autograd & GGUF di Kompiler *Self-Hosting* `morac`)
- **Mesin Shape Tensor Simbolik & Static Checker (`compiler/src/{lexer,ast,parser,shapes,checker}.mr`):** Menambahkan lexing float notasi ilmiah (`1e-5`, `1.5E+3`), anotasi tipe `f32[...]`, `Expr::TypeArg`, dan presedens perkalian matriks `@` di `morac`, serta [`compiler/src/shapes.mr`](compiler/src/shapes.mr) untuk penyederhanaan aljabar dimensi (`+`, `-`, `*`, `/`, seperti `A + B == B + A`, `(H * Dh) / H == Dh`) dan solver linear call-site dua-pass sehingga error `E0301`-`E0305` tertangkap statis sebelum generasi C99.
- **Runtime Tensor Native, Autograd Reverse-Mode & GGUF Terkuantisasi (`compiler/src/{runtime_tensor_c,codegen_c,main}.mr`, `tests/integration.rs`):** Menambahkan runtime C99 kondisional pada [`compiler/src/runtime_tensor_c.mr`](compiler/src/runtime_tensor_c.mr) untuk `McTensor`, GEMM `pthread` multi-core + NEON/AVX2, primitif NN/Transformer (`cross_entropy`, `softmax`, `rmsnorm`, `rope`, `embed`, `cache_write`, `kv_attention`, `swiglu_ffn`), retrieval `vector.*` (`l2_norm`, `cosine_sim`, `topk`), asersi (`assert`, `assert_eq`, `assert_near`), `json.parse("<lit>", f32[...])`, autograd reverse-mode `autograd.*` (`track`, `backward`, `grad`, `value`, `zero_grad`, `reset`, `exp`), serta reader `gguf.{meta, tensors, load}` (GGUF v2/v3 `F32`, `F16`, `BF16`, `Q8_0`, `Q4_0`, `Q4_K`/`Q4_K_M`, `Q6_K`). Lolos bootstrap *fixed-point* 11 modul (`stage2.c == stage3.c` di `p20_`) serta paritas kompilasi/eksekusi `morac_stage2` pada `linear_relu.mr`, `mlp_bench.mr`, `native_kernel.mr`, `train_xor.mr`, `local_gguf_inference.mr`, dan `examples/tiny_llm` di `p21_stage2a_morac_tensor_shape_autograd_gguf`.

### Ditambahkan (Fase 4 Tahap 1: Kompiler Mora *Self-Hosting* `morac` Murni Berbahasa Mora)
- **Kompiler *Self-Hosting* (`compiler/mora.toml`, `compiler/src/{token,lexer,ast,parser,loader,checker,runtime_c,codegen_c,main}.mr`, `tests/integration.rs`):** Membangun `morac 0.3.0` murni dalam file `.mr` (tokenizer, lexer, AST enum rekursif + loader `import` relatif multi-file, parser precedence-climbing, static checker tipe/mutabilitas/siklus/kelengkapan `match`/`?`, generator runtime C99 CoW `McList`/`McMap`/POSIX, emitter C99 topologis, serta CLI `check`/`emit-c`/`build`), lulus bootstrap *fixed-point* 3 tahap (`mora build --native` -> `morac_stage1` -> `morac_stage2` -> `morac_stage3` dengan kesamaan byte-per-byte `stage2.c == stage3.c` teruji pada `p20_stage1_self_hosting_morac_fixed_point_bootstrap`).

### Ditambahkan (Fase 4 Tahap 0.2c: Sum Type Native C99 `enum` / `Option[T]` / `Result[T, E]` / `match` & Operator Postfix `?`)
- **Operator Propagasi Postfix `?` (`src/ast.rs`, `src/parser.rs`, `src/checker/exprs.rs`, `src/interpreter/`, `src/bundler/`, `src/fmt.rs`, `src/lsp/`):** Menambahkan propagasi postfix `expr?` untuk `Option[T]` dan `Result[T, E]` lengkap dengan pemeriksaan kecocokan tipe return (`E0306`), short-circuit return dini di interpreter (tidak pernah tertelan `try/catch`), tag AST biner V2 `17`, pemformatan kanonik `mora fmt`, serta dukungan `mora lsp`.
- **AOT Native C99 untuk Sum Type Aljabar & AST Rekursif (`src/ir.rs`, `src/arena_planner.rs`, `src/gpu.rs`, `src/vm.rs`, `src/codegen_native/`):** Menurunkan `enum` (termasuk enum AST rekursif melalui `list[Self]` / `map[K, Self]`), `Option[T]`, `Result[T, E]`, `match` exhaustive, method Option/Result (`.is_some`, `.is_none`, `.is_ok`, `.is_err`, `.unwrap_or`, `.ok`, `.err`), dan `?` ke `IrType::{Option, Result, Enum}` serta 7 instruksi IR sum-type (`OptionSome`, `OptionNone`, `ResultOk`, `ResultErr`, `EnumInit`, `SumTag`, `SumField`) dengan pengurutan typedef komposit terpadu, helper CoW `mora_mark_shared_*` / `mora_eq_*` / `mora_fmt_*`, promosi tensor ke `g_mora_sys_arena`, penolakan siklus rekursif by-value langsung dengan `E0501`, dan penjagaan `E0501` bersih pada `--vm`.

### Ditambahkan (Audit P2.3: Sum Type `enum`, `Option[T]`, `Result[T, E]` & `match` Exhaustive)
- **Tagged Union, `Option[T]` / `Result[T, E]`, dan `match` Exhaustive (`src/token.rs`, `src/lexer.rs`, `src/ast.rs`, `src/parser.rs`, `src/types.rs`, `src/checker/`, `src/value.rs`, `src/interpreter/`, `src/runtime.rs`, `src/bundler/`, `src/ir.rs`, `src/fmt.rs`, `src/lsp/`):** Menambahkan deklarasi tagged union `enum` (`enum Nama { Varian, Payload(T1, T2) }`), tipe sum generik bawaan `Option[T]` (`Some`/`None`, `.is_some()`, `.is_none()`, `.unwrap_or(default)`) dan `Result[T, E]` (`Ok`/`Err`, `.is_ok()`, `.is_err()`, `.unwrap_or(default)`, `.ok()`, `.err()`), serta ekspresi/statement `match` dengan verifikasi kelengkapan cabang pada compile-time (`E0310` untuk varian yang belum ditangani, `E0309` untuk cabang duplikat, `E0306` untuk ketidakcocokan arity/tipe, dukungan blok cabang dengan `return`/`break`/`continue`), kompatibilitas penuh bundel AST biner `MORA_BUNDLE_V02!` dan offload `--hybrid`, serialisasi `json.stringify`, pemformatan kanonik `mora fmt`, kecerdasan `mora lsp`, serta penjagaan bersih `E0501` di `--vm`/`--native`.

### Ditambahkan (Audit P2.1: Offload Tensor Native Hybrid untuk Program Agent Campuran)
- **Hybrid Native Offload Tanpa `unsafe` (`src/hybrid.rs`, `src/ir.rs`, `src/codegen_native/hybrid.rs`, `src/bundler/codec.rs`, `src/bundler/mod.rs`, `src/interpreter/mod.rs`, `src/runtime.rs`, `src/bin/mora_rt.rs`, `src/cli.rs`):** Menambahkan flag `--hybrid` pada `mora build` dan `mora run` sehingga fungsi tensor murni di dalam program AI agent campuran (`llm.*`, `http.*`, `db.*`, `mcp.*`, `spawn`/`join`, `try/catch`) otomatis diisolasi lewat `lower_hybrid_subset`, dikompilasi menjadi worker native C99 Arena/AVX2/NEON/GPU persisten, disematkan dalam trailer V3 `MORA_BUNDLE_V02!`, serta dijalankan melalui IPC biner stdin/stdout tanpa `unsafe` Rust (`MORA_HYBRID=0` untuk opt-out, `MORA_HYBRID_TRACE=1` untuk trace, dan bypass otomatis jika tensor sedang dilacak autograd).

### Ditambahkan (Audit P2.2: Dukungan Dependensi `git` di `mora.toml` & `mora.lock`)
- **Dependensi `git` & Pinning Lockfile Deterministik (`src/manifest.rs`, `src/cli.rs`, `tests/integration.rs`):** Menambahkan `DependencySource::Git` (`git`, `rev`, `branch`, `tag`, `subdir`, `entry`) di samping dependensi `path` lokal pada `mora.toml`, perintah `mora pkg add <name> --git <url> [--rev|--branch|--tag] [--subdir]`, cache bare-repo dan checkout terisolasi (`MORA_PKG_CACHE`, `MORA_HOME/git`, `~/.mora/git`), pinning commit SHA + SHA-256 di `mora.lock` (`parse_lockfile`, `write_lockfile`), penelusuran dependensi transitif path/git, serta validasi ketat terhadap injeksi argumen/path (awalan `-`, `..` pada `subdir`, dan kombinasi ref yang saling bertentangan).

### Ditambahkan, Direfaktor & Ditingkatkan (Audit P1.1 - P1.3: Modularisasi Inti, Bundle Binary AST & Aritmetika Dimensi Simbolik)
- **Aritmetika Dimensi Simbolik (`src/ast.rs`, `src/types.rs`, `src/parser.rs`, `src/checker/`, `src/bundler/codec.rs`, `src/runtime.rs`, `src/interpreter/`, `src/ir.rs`, `src/lsp/`, `src/fmt.rs`):** Menambahkan ekspresi aritmetika dimensi simbolik dan runtime yang mendukung `+`, `-`, `*`, `/`, serta tanda kurung (seperti `f32[D, D * 4]`, `f32[Batch, (H * Dh) / H]`, `f32[A + B, 2]`, dan `f32[?N * 2]`), penyederhanaan aljabar kanonik (`A + B == B + A`, `2 * D == D * 2`, `(H * Dh) / H == Dh`, `D + D == D * 2`), unifikasi linear dua-pass di call-site (misalnya menurunkan `D` dari `D * 2 = 8`), penolakan statis pembagian nol / pembagian literal tak bulat / pengurangan literal negatif, dukungan codec binary AST V2, evaluasi ekspresi `?N` runtime, serta paritas penuh di Interpreter, Bytecode VM, C99 Native AOT, `mora build`, `mora fmt`, dan `mora lsp`.
- **Bundler Binary AST `MORA_BUNDLE_V02!` (`src/bundler/mod.rs`, `src/bundler/codec.rs`, `src/bin/mora_rt.rs`, `src/cli.rs`):** Meng-upgrade `mora build` dari trailer source JSON mentah (`MORA_BUNDLE_V01!`) ke format binary AST + metadata tipe tercek tanpa dependensi baru (`MORA_BUNDLE_V02!`) lengkap dengan string interning, checksum FNV-1a, batas kedalaman/koleksi decoder, serta stream masking agar binary melewati fase lex/parse/check saat startup dan teks source `.mr` mentah tidak bocor lewat `strings` (kompatibilitas baca `MORA_BUNDLE_V01!` tetap terjaga).
- **Modularisasi 4 Modul Inti & Ekstraksi File C99 (`src/codegen_native/`, `src/checker/`, `src/lsp/`, `src/interpreter/`):** Memecah 4 file besar menjadi submodul terstruktur serta mengekstrak 5 template runtime C99 ke file `.c` terpisah di `src/codegen_native/runtime/` via `include_str!()`.

### Diperbaiki & Diperkeras (Audit P0 Hardening, CI & Keterbukaan Dokumentasi)
- **Nol `.unwrap()` Produksi & `RuntimeError` Ramping (`src/diagnostic.rs`, `src/gguf.rs`, `src/bundler.rs`, `src/checker.rs`, `src/db.rs`, `src/interpreter.rs`, `src/lexer.rs`, `src/lsp.rs`, `src/module_loader.rs`, `src/vm.rs`):** Mengubah `RuntimeError::{span, help}` menjadi `Option<Box<...>>`, mengubah `write_gguf_v3` agar mengembalikan `Result`, dan membersihkan seluruh `.unwrap()` di jalur produksi.
- **Nol Warning `clippy` & Unit Test Lokal `ir.rs` (`src/ir.rs`, `src/*.rs`, `tests/integration.rs`):** Membersihkan seluruh error/warning `cargo clippy --all-targets` dan `--no-default-features --bin mora-rt` (`-D warnings` bersih) serta menambahkan 3 unit test lokal di `src/ir.rs`.
- **CI Lintas OS & Keterbukaan Dokumentasi (`.github/workflows/ci.yml`, `README.md`, `README_ID.md`, `docs/benchmarks*.md`, `docs/agents-and-stdlib*.md`):** Menambahkan gate `clippy -- -D warnings`, build slim `--no-default-features --bin mora-rt`, serta matriks build `macos-latest` / `windows-latest` di CI; memperbarui batasan `v0.2`, memperjelas cakupan dependensi lokal `path` `mora.toml`, menambahkan peringatan keamanan RCE untuk `py.eval`, dan memperjelas metodologi benchmark Suite 1 & Suite 2.

### Ditambahkan (Fase 4 Tahap 0.2b: AOT Native C99 untuk `map[K, V]`, `fs.*`, `os.*`, `proc.run`, & `io.*`)
- **Ekstensi IR, Arena & Penjaga `--vm` (`src/ir.rs`, `src/arena_planner.rs`, `src/gpu.rs`, `src/vm.rs`, `src/diagnostic.rs`):** Menambahkan `IrType::{Map, ProcResult}`, `IrLValueStep::MapIndex`, `FsOpKind`, instruksi `MapNew`/`MapLen`/`MapGet`/`MapGetOr`/`MapHas`/`MapSet`/`MapRemove`/`MapKeys`/`MapValues`/`FsOp`/`OsArgs`/`OsExit`/`ProcRun`/`Eprint`/`IoReadLine`, lowering `MapLit`/`MapIndex` dan `schema_is_native` rekursif, pelacakan arena untuk `Map`/`ProcResult` serta alokasi `FsOp`/`IoReadLine`/`ProcRun`, dan pemetaan `"native"` -> `E0501` pada `--vm`.
- **`MoraMap` & `C99_OS_RUNTIME` Kondisional (`src/codegen_native.rs`):** Menambahkan `MoraMap` CoW terurut berbasis binary-search (kunci `str`/`i64`/`bool`, pembersihan `mora_sys_free`, helper `mora_eq_*`/`mora_fmt_*`/`mora_mark_shared_*` di `MapKeys`/`MapValues`/mutasi bersarang), `C99_OS_RUNTIME` kondisional (nol overhead bagi program numerik/non-OS; memakai `int main(int argc, char **argv)` hanya saat `program_uses_os` aktif), primitif POSIX `fs.*`, `os.{args, exit}`, `io.{eprint, read_line}`, serta `proc.run` berbasis `fork`/`execvp` + pipe `poll()` simultan yang mengembalikan `MoraProcResult`.

### Ditambahkan (Fase 4 Tahap 0.2a: AOT Native C99 untuk `str.*`, `list[T]`, `for-in` & `schema` Penuh)
- **Ekstensi IR & Arena (`src/ir.rs`, `src/arena_planner.rs`, `src/gpu.rs`, `src/vm.rs`):** Menambahkan `IrType::List`, rantai mutasi `IrLValueStep`, `StrOpKind`, instruksi `ListNew`/`ListLen`/`ListGet`/`ListSet`/`ListPush`/`ListAppend`/`ShapeToList`/`StrOp`, validasi rekursif `schema_is_native`, disambiguasi `reg_is_shape_list` dengan koersi `ShapeToList`, `Stmt::ForIn`, `append`, dan ke-12 fungsi `str.*` dengan tetap menjaga `--vm` dan IR `ShapeList` lama tetap bersih.
- **`C99_SYS_RUNTIME` Kondisional (`src/codegen_native.rs`):** Hanya dipancarkan bila `program_uses_sys` aktif (nol overhead untuk program tensor/GGUF/GPU murni), menyediakan `g_mora_sys_arena` + kloning CoW `MoraList` terpantau (`mora_sys_free`), pengurutan topologis typedef struct, helper mangled `mora_mark_shared_*` / `mora_eq_*` / `mora_fmt_*` (identik `Value::Display`), mutasi berantai `lvalue_target_c_expr`, parsing `int`/`float` ketat, dan paritas C99 penuh untuk seluruh 12 primitif `str.*`.

### Ditambahkan (Fase 4 Tahap 0.1: Bootstrap & Primitif Inti OS)
- **Tipe Terurut CoW `map[K, V]` (`src/ast.rs`, `src/types.rs`, `src/value.rs`, `src/parser.rs`, `src/checker.rs`, `src/interpreter.rs`, `src/runtime.rs`, `src/fmt.rs`):** Menambahkan tipe `map[K, V]` kelas satu (`K` di `str`, `i64`, `bool`) berbasis `Rc<BTreeMap<MapKey, Value>>` Copy-on-Write, sintaks literal `{ k: v }`, pengecekan anotasi untuk `{}` kosong, baca/tulis `m[k]`, `.get(k, default)`, `.has(k)`, `.remove(k)` (mewajibkan `var` / `E0308`), `.keys()`, `.values()`, `.len()`/`len(m)`, `json.parse(raw, map[str, V])` / `json.stringify`, serta pemformatan kanonik `mora fmt`.
- **Eksekusi Subproses, Penerusan Argumen CLI & Byte String (`src/interpreter.rs`, `src/bundler.rs`, `src/cli.rs`, `src/bin/mora_rt.rs`, `src/diagnostic.rs`, `src/lsp.rs`):** Menambahkan tipe `ProcResult` (`.status`, `.stdout`, `.stderr`), `proc.run(cmd, args, [env: map[str, str]]) -> ProcResult` sinkron, `os.args() -> list[str]`, `os.exit(code: i64)` tanpa tertangkap `try/catch`, penerusan argumen terpadu di `mora run ... -- <args...>` & `mora-rt` via `split_bundled_runtime_args`, `str.byte_at(text, idx) -> i64`, `str.from_byte(b: 0..=127) -> str`, penjaga `E0501` di `--vm`/`--native`, serta dukungan hover/completion/semantic-token LSP penuh.

---

## [0.2.0] - 2026-12-01

### Ditambahkan (Fase 3 Sprint 2: Fitur Lanjutan LSP 3.17)
- **Penemuan Workspace & Operasi Simbol Lintas File (`src/lsp.rs`):** Menambahkan pemindaian `workspaceFolders` / `rootUri` dan graf paket `mora.toml` untuk mendukung lompat definisi ke `import "pkg"`, `textDocument/references`, `workspace/symbol`, `textDocument/prepareRename`, dan `textDocument/rename` lintas file berbasis ruang lingkup leksikal AST (aman terhadap *shadowing* lokal dan menolak keyword/builtin dengan `-32602`), serta melengkapi completion `argmax`/`l2_norm`/`cosine_sim`/`topk`/`sum`/`mean`/`len` dan namespace `mcp`/`db`/`str`/`time`/`io`.
- **Code Actions Quick-Fix (`src/lsp.rs`):** Mengimplementasikan `textDocument/codeAction` (`quickfix`) yang menghasilkan `WorkspaceEdit` valid untuk `E0301` (`transpose(...)` / dimensi literal), `E0302` (`transpose(...)` / dimensi konstruktor), `E0303` (menyamakan dimensi simbolik di signature fungsi), `E0304` (anotasi shape eksplisit `f32[...]`), dan `E0308` (`let` -> `var`).
- **Semantic Tokens (`src/lsp.rs`):** Mengimplementasikan `textDocument/semanticTokens/full` untuk komentar, cakupan AST, dimensi tensor `Batch`/`?N`, sorotan operator `@`, schema/field, parameter/variabel lokal, dan namespace/builtin selaras [`DESIGN_ID.md`](DESIGN_ID.md).

### Ditambahkan (Fase 3 Sprint 1: Pemisahan Runtime Ramping `mora-rt` & Manajer Paket Native)
- **Binary Runtime Khusus `mora-rt` (`Cargo.toml`, `src/bin/mora_rt.rs`, `src/lib.rs`, `src/db.rs`, `src/runtime.rs`):** Menambahkan feature flag `cli = ["dep:clap"]`, `tls = ["dep:reqwest"]`, dan `sqlite = ["dep:rusqlite"]` di `Cargo.toml` tanpa satu pun crate baru (`Cargo.lock` tidak berubah). Binary `mora-rt` menanggalkan `clap`, `lsp`, `fmt`, `codegen_native`, `gpu`, `ir`, `arena_planner`, dan `vm` (serta stub bersih saat tanpa `sqlite` / `tls`), menghasilkan ukuran `3,917,344 B` (`mora-rt` default) dan `1,258,424 B` (`~1.20 MiB`, `72.9%` lebih kecil dari `mora` `4,645,408 B`) dengan `--no-default-features` (`mora-rt-slim`). Bundel `examples/linear_relu.mr` dengan `mora-rt` ramping menghasilkan executable mandiri `1,258,853 B`.
- **Pemilihan Runtime Cerdas (`src/bundler.rs`, `src/cli.rs`):** Menambahkan `BundleOptions` (`--slim`, `--runtime <bin>`, `MORA_RT_BIN`), deteksi kebutuhan AST (`program_uses_db`, `program_uses_https_literal`), dan pencarian `mora-rt-slim` / `mora-rt` di direktori yang sama dengan fallback mulus ke `mora`.
- **Manajer Paket Native & Lockfile (`src/manifest.rs`, `src/module_loader.rs`, `src/cli.rs`):** Menambahkan parser/serializer `mora.toml` murni Rust, generator checksum SHA-256 `mora.lock`, resolusi impor paket (`import "pkg"` dan `import "pkg/sub"`), perintah `mora init`, `mora pkg <list|check|add|lock>`, serta fallback otomatis ke `[package] entry` pada `mora.toml` saat `[file.mr]` tidak ditulis di `check`, `run`, `build`, dan `ir`.

### Ditambahkan (Fase 2 Sprint 2: Backend Komputasi GPU via Mora IR)
- **Fusi Subgraf GPU & Modul Kernel (`src/gpu.rs`, `src/ir.rs`, `src/arena_planner.rs`, `src/vm.rs`):** Menambahkan `IrInstr::GpuMatmulFused`, `GpuActivation` (`none|relu|silu|tanh|sigmoid`), `GpuTarget` (`none|auto|vulkan|cuda|metal`), serta `plan_gpu_offload` yang memfusikan urutan `MatMul` 2D@2D + bias 1D opsional + aktivasi di Mora IR sembari menjaga verifikasi shape statis dan lifetime memori Arena O(1) (ketika autograd nonaktif), lengkap dengan eksekusi VM untuk `GpuMatmulFused`.
- **Runtime Vulkan 1.0 Live Tanpa Header (`src/gpu.rs`, `src/codegen_native.rs`):** Menyematkan shader compute SPIR-V 1.0 tervalidasi `spirv-val` (`matmul_fused` tile 16x16 shared-memory dan `elem_bin` 256-thread) beserta runtime C99 mandiri yang memuat `libvulkan.so.1` / `libvulkan.1.dylib` via `dlopen` dengan buffer device *persistently mapped*, nol overhead saat `--gpu` tidak dipakai, dan kontrol runtime `MORA_GPU=0`, `MORA_GPU_TRACE=1`, serta `MORA_GPU_MIN_OPS`. Terverifikasi live di `Intel(R) HD Graphics 520 (SKL GT2)` pada `mlp_compute.mr` (`160` dispatch, paritas persis `checksum=22.6567`), `512x512`, dan `1024x1024` GEMM.
- **Emitter CUDA & Metal serta Integrasi CLI (`src/cli.rs`, `src/gpu.rs`):** Menambahkan `--gpu [auto|vulkan|cuda|metal|none]` dan `--emit-gpu <path>` di `mora build` serta `--gpu` di `mora ir`, menghasilkan runtime dan kernel CUDA C++ (`.cu`) maupun Metal Shading Language (`.metal`/`.mm`) beserta `GpuPlanStats`.

### Ditambahkan (Fase 2 Sprint 1: Kernel GGUF K-Quant & Autograd Native/VM)
- **Codec GGUF K-Quant (`src/gguf.rs`, `src/codegen_native.rs`):** Penambahan codec *super-block* 256-elemen akurat untuk `Q4_K` (`Q4_K_M` / `Q4_K_S`, tipe GGML `12`, 144 byte/blok) dan `Q6_K` (tipe GGML `14`, 210 byte/blok) di `gguf.save` (Interpreter) serta `gguf.load` pada Interpreter, Bytecode VM (`--vm`), dan C99 AOT (`--native`).
- **Kompilasi Autograd Native & VM (`src/ir.rs`, `src/arena_planner.rs`, `src/vm.rs`, `src/codegen_native.rs`):** Lowering `TensorConst` untuk literal konstanta `json.parse("<lit>", f32[...])` serta menurunkan `autograd.reset`, `track`, `detach`, `backward`, dan `grad` ke IR, Bytecode VM, dan `C99_AUTOGRAD_RUNTIME` kondisional di seluruh 19 operasi terdiferensialkan tanpa overhead maupun perubahan C ABI untuk build non-autograd (`examples/train_xor.mr` konvergen identik dalam `6.30 ms` di C99 native).
- **Cache Thread Multi-Core (`src/codegen_native.rs`):** Menjaga pengecekan thread `mora_matmul_tensor` di belakang ambang `m >= 16 && work >= 262144` serta men-cache `sysconf(_SC_NPROCESSORS_ONLN)` sekali lewat `pthread_once`, menghilangkan overhead syscall per pemanggilan matmul kecil.

### Ditambahkan (Fase 1: AI Second Brain, First-Class MCP Server & Stdlib Produksi)
- **Server MCP Kelas Satu (`src/mcp.rs`, `E0410`):** Builtin `mcp.tool(nama, deskripsi, handler)`, `mcp.serve_stdio(nama, ver)` (NDJSON + fallback `Content-Length`), dan `mcp.serve_http(addr, nama, ver, [workers])` (`GET /health`, `POST /mcp`, keep-alive + opsi multi-worker) dengan `inputSchema` JSON otomatis dari `schema` Mora.
- **SQLite Tersemat & Store Vektor BLOB (`src/db.rs`, `E0409`):** Bundled `rusqlite 0.33.0` (mode `:memory:` & WAL file) lewat `db.exec`, `db.exec_params`, `db.query`, `db.query_params`, `db.put_vec`, `db.get_vec`, `db.load_vecs`, `db.vec_keys`, dan `db.delete_vec`.
- **Retrieval Vektor & Indexing 1D (`src/tensor.rs`):** Builtin `l2_norm`, `cosine_sim` (1D/1D, `[N, D]`/`[D]`, `[M, D]`/`[N, D]`, aman zero-norm), `topk(scores, k) -> list[i64]`, serta indexing `scores[idx] -> f32`.
- **Stdlib String Vault, Direktori, Waktu & IO:** Tambahan `str.{split, contains, starts_with, ends_with, lower, upper, trim, replace, slice, join}`, `fs.{list_dir, mkdir, remove, is_dir}`, `time.{now_ms, sleep_ms}`, dan `io.{eprint, read_line}`.
- **SSE Token Streaming, Keep-Alive Pool & Multi-Worker HTTP (`src/runtime.rs`, `src/interpreter.rs`):** Streaming inkremental `llm.stream(prompt, [on_chunk_fn])` (mendukung `try/catch` & `spawn`/`join`), pool keep-alive HTTP/1.1 klien (`MAX_IDLE_PER_HOST = 8`, `TTL 30s`, auto-retry soket basi), loop keep-alive server persisten (`timeout=30, max=1000`), serta scaling multi-worker (`workers: i64` atau `MORA_HTTP_WORKERS`) pada `http.serve` & `mcp.serve_http`.
- **Benchmark Suite #3 & Contoh Program:** Menambahkan `examples/second_brain_mcp.mr`, `examples/streaming_agent.mr`, dan benchmark MCP stdio 8-target reproduksibel di `examples/compare/mcp/` (`mora_bundle`: cold start `6.03 ms`, `92` baris kode, `0` paket luar).

---

## [0.1.0] - 2026-11-30

### Ditambahkan
- **Bahasa Inti & Sistem Tipe Shape Statis (`src/checker.rs`, `src/module_loader.rs`):**
  - Sintaks `{ }` bersih tanpa titik koma, semantik nilai *Copy-on-Write* `let`/`var`, `schema`, `fn`, `extern fn`, `try/catch`, serta blok `test "nama" { ... }` dengan `assert`, `assert_eq`, dan `assert_near`.
  - Modul multi-file `import "./path.mr"` dengan deduplikasi *diamond* DFS post-order, deteksi siklus/path hilang (`E0204`), dan pemetaan baris asli `file:line:col` (`src/span.rs`).
  - Pengecekan dimensi tensor saat compile (`f32[Batch, D]`, dimensi literal, broadcasting ala NumPy, kecocokan `@` lewat `E0301`–`E0303`) dan validasi batas dinamis `?N` wajib (`E0304`, `E0305`, `E0402`).
- **Tensor, 7 Primitif Transformer, Autograd & GGUF Lokal:**
  - Helper tensor, aktivasi, reduksi, dan fungsi loss (`zeros`, `ones`, `rand`, `transpose`, `relu`, `exp`, `log`, `sigmoid`, `silu`, `tanh`, `softmax`, `argmax`, `sum`, `mean`, `mse_loss`, `cross_entropy`).
  - Primitif Transformer end-to-end di Interpreter, `--vm`, & `--native`: `silu`, `rmsnorm`, `embed`, `rope` (*split-half*), `cache_write`, `kv_attention`, dan `causal_attention`.
  - Autograd *reverse-mode* (`autograd.reset`, `track`, `detach`, `backward`, `grad`).
  - Loader bobot GGUF v2/v3 offline (`gguf.meta`, `gguf.load` untuk `F32`, `F16`, `BF16`, `Q8_0`, `Q4_0`) di Interpreter, `--vm`, & `--native`, ditambah `gguf.tensors`, `gguf.set_meta`, serta checkpoint upsert `gguf.save` di Interpreter.
- **Primitif AI Agent, Konkurensi, HTTP & Python Bridge (`src/runtime.rs`, `src/interpreter.rs`, `src/py_bridge.rs`):**
  - `llm.ask(prompt, Schema)` tervalidasi ketat dengan auto-retry (`MORA_LLM_MAX_RETRIES`), `llm.embed` / `llm.embed_one`, konkurensi `spawn`/`join` di atas Tokio `LocalSet`, server `http.serve` (`Request`/`Response`, `http.text`/`json`/`response`), client `http.get`/`post`/`get_json`, `json`, `env`, `fs`, dan `py.eval` / `py.call` terisolasi.
  - `reqwest::Client` lazy (`#[cold]`), fast path langsung `TcpStream` `TCP_NODELAY` + zero-copy `read_buf` HTTP/1.1 untuk `http://`, deserialisasi langsung `Vec<f32>`, serta dispatch CLI tanpa `clap` di `src/cli.rs`, menekan binary rilis `mora` ke **`3,148,960 B`** (`~3.00 MiB`).
- **Mora IR, Arena Memory Planner, Bytecode VM & Native C99 AOT (`src/ir.rs`, `src/arena_planner.rs`, `src/vm.rs`, `src/codegen_native.rs`):**
  - `mora ir` untuk inspeksi IR register serta rencana O(1) `ARENA_MARK`, `PROMOTE_TO_CALLER`, dan `ARENA_RESET` aman-loop.
  - Register Bytecode VM (`mora run --vm`) dan C99 AOT multi-core `pthread` (`MORA_NUM_THREADS`) *cache-blocked* AVX2/FMA & ARM NEON (`mora build --native`, `--portable`, `--emit-c`), FFI `extern fn` + `--link`, ekspor shared library C ABI (`--shared --emit-header`), `C99_GGUF_RUNTIME` kondisional, serta penolakan eksplisit `E0501`.
- **Tooling CLI, LSP 3.17, Paket Editor & Sistem Desain:**
  - Test runner `mora test`, formatter kanonik `mora fmt`, diagnostik `--json` (`E0101`–`E0501`), sensor key otomatis `--trace` (`***`), dan server `mora lsp` murni Rust (`src/lsp.rs`).
  - Paket integrasi untuk VS Code / Cursor / Windsurf (`editors/vscode/` + `package-vsix.py`), Antigravity IDE, Zed, FluxCode, Neovim, Helix, Sublime Text, dan Emacs (`editors/`), aset brand SVG Graphite & Vermilion (`assets/brand/`, [`DESIGN_ID.md`](DESIGN_ID.md)), dokumentasi lengkap dwibahasa (`docs/` + `README*.md`), Agent Skills berbahasa Inggris (`SKILL.md`, `skills/`), [`llms.txt`](llms.txt), dan suite benchmark reproduksibel (`examples/compare/` + `examples/compare/compute/`).
