// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

(function () {
  "use strict";

  var state = {
    lang: "en",
    theme: "dark",
    example: "linear",
    shapeBug: false,
    suite: "mcp",
    installer: "unix",
    template: "agent",
  };

  var I18N = {
    en: {
      skip_link: "Skip to main content",
      nav_examples: "Examples",
      nav_execution: "Execution",
      nav_benchmarks: "Benchmarks",
      nav_install: "Install",
      nav_docs: "Docs",
      theme_to_light: "Light",
      theme_to_dark: "Dark",
      menu_open: "Menu",
      menu_close: "Close",
      hero_title: "Compile-time tensor shapes and built-in AI agents in one language.",
      hero_lead:
        "Mora (.mr) catches matrix dimension mismatches before execution, validates structured LLM outputs and MCP tools without external SDKs, and compiles to standalone ~50 KiB C99 native binaries or 1.62 MiB runtime bundles.",
      hero_cta_primary: "Install Mora v0.4.0",
      hero_cta_secondary: "Read the language guide",
      quick_install_label: "Linux & macOS quick install (v0.4.0)",
      copy_btn: "Copy",
      copied: "Copied",
      copy_failed: "Copy failed: select manually",
      shape_toggle_fail: "Test shape mismatch [4, 512] @ [256, 128]",
      shape_toggle_fix: "Restore valid [4, 512] @ [512, 256]",
      exec_title: "One source language, three compiled execution targets",
      exec_prose:
        "Every target shares the same parser, package resolver, and static shape checker. Features that rely on the async agent runtime fail explicitly at IR lowering with diagnostic E0501 rather than failing silently at runtime.",
      exec_table_caption: "Mora execution backend comparison",
      th_mode: "Mode",
      th_artifact: "Output",
      th_scope: "Supported workload",
      mode_interp_scope:
        "Full language: llm.*, mcp.*, db.*, http.*, toml.parse, chan[T]/select, proc.spawn, unix.*, py.*",
      mode_hybrid_out: "Bundle + C99 IPC worker",
      mode_hybrid_scope:
        "Mixed AI agents offloading pure tensor functions automatically over stdin/stdout IPC",
      mode_native_scope:
        "Tensors, GGUF, autograd, enum/match/?, impl methods, list/map, POSIX pthread & Win32, --gpu=vulkan",
      cap_1_title: "OpenAI-compatible LLM and tool calls without external SDKs",
      cap_1_body:
        "Call llm.ask(prompt, Schema), llm.chat, llm.stream, and llm.embed directly in .mr code. Responses validate against your Mora schema and retry automatically via MORA_LLM_BASE_URL (OpenAI, Ollama, OpenRouter, Groq, DeepSeek).",
      cap_2_title: "Embedded MCP server and SQLite vector retrieval",
      cap_2_body:
        "Expose mcp.tool handlers over mcp.serve_stdio or multi-worker mcp.serve_http with JSON inputSchema generated directly from Mora schemas, backed by bundled WAL SQLite and raw f32 vector blobs via db.*, cosine_sim, and topk.",
      cap_3_title: "impl methods, sum types, and daemon orchestration",
      cap_3_body:
        "Attach Type::fn constructors, self, and var self methods onto schema and enum types in v0.4.0, alongside exhaustive match, ? propagation, typed chan[T] + select multiplexing, proc.spawn, and unix.* domain sockets.",
      cap_4_title: "Offline GGUF, autograd, and 13-module self-hosting morac",
      cap_4_body:
        "Load and save F32, F16, BF16, Q8_0, Q4_0, Q4_K, and Q6_K GGUF tensors, train with reverse-mode autograd.*, or compile pure Mora programs via the 13-module morac compiler passing 3-stage fixed-point bootstrap.",
      bench_title: "Measured benchmarks on v0.4.0",
      bench_subtitle:
        "Every figure below is recorded directly on Linux x86_64 (Intel Core i5-6300U, 2 cores / 4 threads, AVX2/FMA, GCC 16.2.1) using a C posix_spawnp + wait4 timing harness.",
      bench_method_link: "View full methodology",
      suite_mcp: "Suite 3: MCP Second Brain (v0.4.0)",
      suite_compute: "Suite 2: Native Compute (8 Targets)",
      suite_agent: "Suite 1: AI Agent Offline (v0.4.0)",
      bin_native_label: "Native MLP ELF (--native)",
      bin_slim_label: "Slim Runtime (mora-rt-slim)",
      bin_slim_sub: "~1.62 MiB (--no-default-features)",
      bin_rt_label: "Full Runtime (mora-rt)",
      bin_rt_sub: "~4.16 MiB (TLS + SQLite)",
      bin_cli_label: "Full Toolchain CLI (mora)",
      bin_cli_sub: "~5.26 MiB (Compiler + LSP + GPU + morac)",
      install_title: "Install Mora v0.4.0",
      install_prose:
        "Install prebuilt binaries with SHA-256 verification on Linux, macOS, or Windows, or install via Homebrew.",
      inst_source: "From source",
      release_assets_link: "All 12 v0.4.0 release artifacts & SHA256SUMS.txt on GitHub",
      starter_title: "Scaffold a project by workload",
      starter_prose:
        "Use mora init --template to generate a formatted mora.toml manifest, entry module, and runnable tests.",
      starter_extra:
        "Includes pre-configured editors/ support for VS Code, Antigravity, Zed, Neovim, Helix, Sublime, and Emacs via mora lsp.",
    },
    id: {
      skip_link: "Loncat ke konten utama",
      nav_examples: "Contoh",
      nav_execution: "Eksekusi",
      nav_benchmarks: "Benchmark",
      nav_install: "Instalasi",
      nav_docs: "Dokumentasi",
      theme_to_light: "Terang",
      theme_to_dark: "Gelap",
      menu_open: "Menu",
      menu_close: "Tutup",
      hero_title: "Pengecekan dimensi tensor saat kompilasi dan AI agent bawaan dalam satu bahasa.",
      hero_lead:
        "Mora (.mr) menangkap kesalahan ukuran matriks sebelum program dijalankan, memvalidasi output LLM dan tool MCP tanpa SDK eksternal, serta dikompilasi menjadi binary C99 ~50 KiB atau bundel runtime 1.62 MiB.",
      hero_cta_primary: "Pasang Mora v0.4.0",
      hero_cta_secondary: "Baca panduan bahasa",
      quick_install_label: "Instalasi cepat Linux & macOS (v0.4.0)",
      copy_btn: "Salin",
      copied: "Tersalin",
      copy_failed: "Gagal menyalin: pilih teks secara manual",
      shape_toggle_fail: "Uji salah ukuran [4, 512] @ [256, 128]",
      shape_toggle_fix: "Kembalikan valid [4, 512] @ [512, 256]",
      exec_title: "Satu sumber bahasa, tiga target eksekusi terkompilasi",
      exec_prose:
        "Ketiga target memakai parser, resolver paket, dan static shape checker yang sama. Fitur yang bergantung pada runtime agent asinkron ditolak eksplisit saat lowering IR dengan kode E0501, bukan meledak diam-diam saat runtime.",
      exec_table_caption: "Perbandingan backend eksekusi Mora",
      th_mode: "Mode",
      th_artifact: "Keluaran",
      th_scope: "Beban kerja yang didukung",
      mode_interp_scope:
        "Bahasa penuh: llm.*, mcp.*, db.*, http.*, toml.parse, chan[T]/select, proc.spawn, unix.*, py.*",
      mode_hybrid_out: "Bundel + worker IPC C99",
      mode_hybrid_scope:
        "AI agent campuran yang memindahkan fungsi tensor murni otomatis lewat IPC stdin/stdout",
      mode_native_scope:
        "Tensor, GGUF, autograd, enum/match/?, method impl, list/map, POSIX pthread & Win32, --gpu=vulkan",
      cap_1_title: "Pemanggilan LLM OpenAI-compatible dan tool calling tanpa SDK eksternal",
      cap_1_body:
        "Panggil llm.ask(prompt, Schema), llm.chat, llm.stream, dan llm.embed langsung di file .mr. Respons divalidasi terhadap schema Mora dan retry otomatis melalui MORA_LLM_BASE_URL (OpenAI, Ollama, OpenRouter, Groq, DeepSeek).",
      cap_2_title: "Server MCP dan pencarian vektor SQLite tersemat",
      cap_2_body:
        "Sajikan handler mcp.tool lewat mcp.serve_stdio atau mcp.serve_http multi-worker dengan inputSchema JSON otomatis dari schema Mora, ditopang SQLite WAL dan store vektor f32 melalui db.*, cosine_sim, dan topk.",
      cap_3_title: "Method impl, sum type, dan orkestrasi daemon",
      cap_3_body:
        "Tambahkan konstruktor Type::fn serta method self dan var self ke schema maupun enum di v0.4.0, bersama match exhaustive, propagasi ?, chan[T] + select, proc.spawn, serta Unix domain socket.",
      cap_4_title: "GGUF offline, autograd, dan kompiler self-hosting morac 13 modul",
      cap_4_body:
        "Muat dan simpan bobot GGUF F32, F16, BF16, Q8_0, Q4_0, Q4_K, dan Q6_K, jalankan training reverse-mode autograd.*, atau kompilasi program Mora murni lewat morac yang lolos bootstrap 3-tahap.",
      bench_title: "Hasil benchmark terukur di v0.4.0",
      bench_subtitle:
        "Seluruh angka di bawah direkam langsung di Linux x86_64 (Intel Core i5-6300U, 2 core / 4 thread, AVX2/FMA, GCC 16.2.1) memakai harness timing C posix_spawnp + wait4.",
      bench_method_link: "Lihat metodologi lengkap",
      suite_mcp: "Suite 3: MCP Second Brain (v0.4.0)",
      suite_compute: "Suite 2: Compute Native (8 Target)",
      suite_agent: "Suite 1: AI Agent Offline (v0.4.0)",
      bin_native_label: "ELF MLP Native (--native)",
      bin_slim_label: "Runtime Ramping (mora-rt-slim)",
      bin_slim_sub: "~1.62 MiB (--no-default-features)",
      bin_rt_label: "Runtime Penuh (mora-rt)",
      bin_rt_sub: "~4.16 MiB (TLS + SQLite)",
      bin_cli_label: "CLI Toolchain Penuh (mora)",
      bin_cli_sub: "~5.26 MiB (Kompiler + LSP + GPU + morac)",
      install_title: "Pasang Mora v0.4.0",
      install_prose:
        "Pasang binary siap pakai dengan verifikasi SHA-256 di Linux, macOS, atau Windows, atau pasang lewat Homebrew.",
      inst_source: "Build dari source",
      release_assets_link: "Semua 12 aset rilis v0.4.0 & SHA256SUMS.txt di GitHub",
      starter_title: "Buat proyek baru sesuai kebutuhan",
      starter_prose:
        "Gunakan mora init --template untuk membuat manifest mora.toml, modul awal, dan unit test yang terformat rapi.",
      starter_extra:
        "Dilengkapi dukungan editor di editors/ untuk VS Code, Antigravity, Zed, Neovim, Helix, Sublime, dan Emacs via mora lsp.",
    },
  };

  var EXAMPLES = {
    linear: {
      caption_en: "Symbolic Batch dim checked statically across @ matmul",
      caption_id: "Dimensi simbolik Batch dicek statis pada operasi matmul @",
      cmd: "$ mora check examples/linear_relu.mr",
      resultOk: "OK: examples/linear_relu.mr",
      resultErr:
        "error[E0301]: matmul dimension mismatch: [4, 512] @ [256, 128] (help: match left inner dim 512 with right rows 256)",
      linesOk: [
        "fn linear_relu(x: f32[Batch, 512], w: f32[512, 256], b: f32[256]) -> f32[Batch, 256] {",
        "    return relu(x @ w + b)",
        "}",
        "",
        "fn main() {",
        "    let out = linear_relu(zeros(4, 512), rand(512, 256), zeros(256))",
        "    print(out.shape)",
        "}",
      ],
      linesErr: [
        "fn linear_relu(x: f32[Batch, 512], w: f32[512, 256], b: f32[256]) -> f32[Batch, 256] {",
        "    return relu(x @ w + b)",
        "}",
        "",
        "fn main() {",
        "    // Shape bug caught before running any neural kernel",
        "    let bad = linear_relu(zeros(4, 512), rand(256, 128), zeros(128))",
        "    print(bad.shape)",
        "}",
      ],
    },
    agent: {
      caption_en: "44 LOC, zero dependencies, schema-validated concurrent LLM calls",
      caption_id: "44 baris kode, nol dependensi, panggilan LLM paralel tervalidasi schema",
      cmd: "$ mora check examples/compare/mora/agent.mr",
      resultOk: "OK: examples/compare/mora/agent.mr",
      linesOk: [
        "schema Triage {",
        "    category: str",
        "    urgent: bool",
        "    reply: str",
        "}",
        "",
        "fn handle_ticket(q: str, ctx: str) -> Triage {",
        "    return llm.ask(\"Ticket: \" + q + \" Context: \" + ctx, Triage)",
        "}",
        "",
        "fn main() {",
        "    let t = spawn handle_ticket(\"429 rate limit\", \"Limit is 600 req/min\")",
        "    let ans = join(t)",
        "    print(ans.category + \": \" + ans.reply)",
        "}",
      ],
    },
    mcp: {
      caption_en: "First-class MCP stdio/HTTP server with SQLite WAL + f32 cosine retrieval",
      caption_id: "Server MCP stdio/HTTP bawaan dengan SQLite WAL + retrieval kosinus f32",
      cmd: "$ mora check examples/second_brain_mcp.mr",
      resultOk: "OK: examples/second_brain_mcp.mr",
      linesOk: [
        "schema NoteQuery {",
        "    query: str",
        "    limit: i64",
        "}",
        "",
        "fn search_notes(args: NoteQuery) -> str {",
        "    let vecs: f32[?N, 8] = db.load_vecs(\"brain.db\", \"notes\")",
        "    let q: f32[8] = llm.embed_one(args.query)",
        "    let hits = topk(cosine_sim(vecs, q), args.limit)",
        "    return json.stringify(hits)",
        "}",
        "",
        "fn main() {",
        "    mcp.tool(\"search_notes\", \"Search notes\", search_notes)",
        "    mcp.serve_stdio(\"second-brain\", \"0.4.0\")",
        "}",
      ],
    },
    impl: {
      caption_en: "v0.4.0 impl blocks with Type::new, immutable self, and var self methods",
      caption_id: "Blok impl v0.4.0 dengan konstruktor Type::new, self, dan mutasi var self",
      cmd: "$ mora build examples/impl_methods.mr -o /tmp/impl && /tmp/impl",
      resultOk: "eval step=1 sum=24",
      linesOk: [
        "schema LinearLayer {",
        "    w: f32[4, 2]",
        "    b: f32[2]",
        "    steps: i64",
        "}",
        "",
        "impl LinearLayer {",
        "    fn new(w: f32[4, 2], b: f32[2]) -> Self {",
        "        return LinearLayer { w: w, b: b, steps: 0 }",
        "    }",
        "    fn forward(self, x: f32[B, 4]) -> f32[B, 2] {",
        "        return relu(x @ self.w + self.b)",
        "    }",
        "    fn step(var self, delta: i64) -> i64 {",
        "        self.steps = self.steps + delta",
        "        return self.steps",
        "    }",
        "}",
      ],
    },
  };

  var BENCHMARKS = {
    mcp: {
      question_en:
        "How fast does a real SQLite + vector stdio MCP server cold-start and finish a 33-message session?",
      question_id:
        "Seberapa cepat server MCP stdio SQLite + vektor melakukan cold-start dan sesi 33 pesan penuh?",
      unit_en: "Lower is faster (v0.4.0, 5-run average)",
      unit_id: "Lebih kecil lebih cepat (v0.4.0, rata-rata 5 run)",
      note_en:
        "Measured on v0.4.0 (mora-rt bundle 4,369,597 B, 92 LOC vs 343 LOC Rust and 211 LOC Bun/Node). Cold-start tests initialize -> tools/list; full session runs 20 save_note + 10 search_notes calls with 10/10 exact Top-K parity.",
      note_id:
        "Diukur langsung pada v0.4.0 (bundel mora-rt 4,369,597 B, 92 LOC vs 343 LOC Rust dan 211 LOC Bun/Node). Cold-start menguji initialize -> tools/list; sesi penuh menjalankan 20 save_note + 10 search_notes dengan akurasi Top-K 10/10.",
      rows: [
        {
          name: "mora_bundle (92 LOC)",
          ms: 4.46,
          rss: "5,116 KiB",
          extra: "21.77 ms full session",
          mora: true,
        },
        {
          name: "rust_release (343 LOC)",
          ms: 3.43,
          rss: "3,848 KiB",
          extra: "5.95 ms full session",
          mora: false,
        },
        {
          name: "go_release (327 LOC)",
          ms: 6.24,
          rss: "10,856 KiB",
          extra: "9.90 ms full session",
          mora: false,
        },
        {
          name: "bun_compile (211 LOC)",
          ms: 42.84,
          rss: "35,136 KiB",
          extra: "46.92 ms full session",
          mora: false,
        },
        {
          name: "python (166 LOC)",
          ms: 54.96,
          rss: "14,404 KiB",
          extra: "58.05 ms full session",
          mora: false,
        },
        {
          name: "node_ts (211 LOC)",
          ms: 141.07,
          rss: "78,140 KiB",
          extra: "146.50 ms full session",
          mora: false,
        },
      ],
    },
    compute: {
      question_en:
        "How fast does an 80-step 2-layer f32 MLP (~4.03 GFLOPs) run offline without Python or shared runtime libs?",
      question_id:
        "Seberapa cepat MLP f32 2-layer 80 langkah (~4.03 GFLOPs) berjalan offline tanpa Python atau pustaka eksternal?",
      unit_en: "Lower is faster (checksum 22.6567)",
      unit_id: "Lebih kecil lebih cepat (checksum 22.6567)",
      note_en:
        "v0.4.0 --native spot-check measured 201.68 ms avg (50,600 B ELF). Multi-target comparison rows come from the recorded 8-target Suite 2 harness in docs/benchmarks.md (mora_native multi-core AVX2/FMA vs single-thread mojo 1.2 and mora_native_1t 422.65 ms).",
      note_id:
        "Spot-check --native v0.4.0 mencatat rata-rata 201.68 ms (ELF 50,600 B). Angka perbandingan 8-target berasal dari rekaman lengkap Suite 2 di docs/benchmarks_ID.md (mora_native AVX2/FMA multi-core vs mojo 1.2 dan mora_native_1t 422.65 ms).",
      rows: [
        {
          name: "mora --native v0.4.0 spot-check (26 LOC)",
          ms: 201.68,
          rss: "50,600 B ELF",
          extra: "min 200.28 / max 203.69 ms",
          mora: true,
        },
        {
          name: "mora_native Suite 2 baseline (pthread+AVX2)",
          ms: 356.56,
          rss: "8,668 KiB",
          extra: "1-thread: 422.65 ms",
          mora: true,
        },
        {
          name: "mojo_native (1.2.0, 99 LOC)",
          ms: 416.81,
          rss: "18,772 KiB",
          extra: "+ 3 Modular .so deps",
          mora: false,
        },
        {
          name: "numpy (OpenBLAS float32)",
          ms: 785.05,
          rss: "40,084 KiB",
          extra: "runtime shape errors",
          mora: false,
        },
        {
          name: "c99_o3 (naive gcc -O3 1T)",
          ms: 1089.77,
          rss: "4,160 KiB",
          extra: "manual pointer indexing",
          mora: false,
        },
        {
          name: "julia (1.13.4 cold JIT)",
          ms: 3218.25,
          rss: "321,308 KiB",
          extra: "JIT cold startup",
          mora: false,
        },
        {
          name: "pytorch_cpu (2.15.0+cpu)",
          ms: 3731.35,
          rss: "254,612 KiB",
          extra: "Python + Torch CPU",
          mora: false,
        },
      ],
    },
    agent: {
      question_en:
        "How much memory and latency do 3 concurrent structured LLM calls + embeddings take in v0.4.0?",
      question_id:
        "Berapa pemakaian memori dan waktu 3 panggilan LLM terstruktur paralel + embedding di v0.4.0?",
      unit_en: "Peak RSS & wall time (v0.4.0, delay=0 / delay=40 ms)",
      unit_id: "Peak RSS & waktu eksekusi (v0.4.0, delay=0 / delay=40 ms)",
      note_en:
        "Honest methodology disclosure: Mora uses HTTP/1.1 Connection: keep-alive pooling (src/runtime.rs), matching Rust (178.08 ms) and Go (189.65 ms) against Python ThreadingHTTPServer (which triggers ~40 ms delayed ACK per keep-alive response), while mora_bundle holds the lowest Peak RSS (4,152 KiB) in 44 lines of code.",
      note_id:
        "Keterbukaan metodologi: Mora memakai pooling HTTP/1.1 Connection: keep-alive (src/runtime.rs), setara dengan Rust (178.08 ms) dan Go (189.65 ms) terhadap server mock ThreadingHTTPServer Python (terkena ~40 ms delayed ACK), sambil mencatat Peak RSS paling hemat (4,152 KiB) hanya dalam 44 baris kode.",
      rows: [
        {
          name: "mora_bundle (44 LOC, shape check E0301)",
          ms: 179.06,
          rss: "4,152 KiB",
          extra: "210.71 ms at 40ms delay",
          mora: true,
        },
        {
          name: "rust_release (267 LOC, 4 crates)",
          ms: 178.08,
          rss: "4,928 KiB",
          extra: "210.51 ms at 40ms delay",
          mora: false,
        },
        {
          name: "go_release (316 LOC)",
          ms: 189.65,
          rss: "14,172 KiB",
          extra: "214.05 ms at 40ms delay",
          mora: false,
        },
        {
          name: "bun_compile (228 LOC)",
          ms: 239.40,
          rss: "31,228 KiB",
          extra: "258.15 ms at 40ms delay",
          mora: false,
        },
        {
          name: "node_ts (228 LOC)",
          ms: 350.12,
          rss: "97,980 KiB",
          extra: "456.76 ms at 40ms delay",
          mora: false,
        },
        {
          name: "python (160 LOC, 3 PyPI)",
          ms: 960.62,
          rss: "60,532 KiB",
          extra: "912.95 ms at 40ms delay",
          mora: false,
        },
      ],
    },
  };

  var INSTALLERS = {
    unix: {
      hint_en: "Downloads verified release archives for Linux & macOS (x86_64 & ARM64).",
      hint_id: "Mengunduh arsip rilis terverifikasi SHA-256 untuk Linux & macOS (x86_64 & ARM64).",
      cmd: "curl -fsSL https://raw.githubusercontent.com/MuaraAI/Mora/main/install.sh | sh",
    },
    brew: {
      hint_en: "Official Homebrew tap (MuaraAI/homebrew-tap) for macOS & Linux.",
      hint_id: "Tap Homebrew resmi (MuaraAI/homebrew-tap) untuk macOS & Linux.",
      cmd: "brew install muaraai/tap/mora",
    },
    windows: {
      hint_en: "PowerShell installer (or download mora-0.4.0-setup-x86_64.exe from GitHub Releases).",
      hint_id: "Installer PowerShell (atau unduh mora-0.4.0-setup-x86_64.exe dari GitHub Releases).",
      cmd: "irm https://raw.githubusercontent.com/MuaraAI/Mora/main/install.ps1 | iex",
    },
    packages: {
      hint_en: "Install v0.4.0 .deb (Debian/Ubuntu) or .pkg.tar.zst (Arch/CachyOS) from Releases.",
      hint_id: "Pasang paket v0.4.0 .deb (Debian/Ubuntu) atau .pkg.tar.zst (Arch/CachyOS) dari Releases.",
      cmd: "sudo pacman -U mora-0.4.0-1-x86_64.pkg.tar.zst\n# Debian / Ubuntu:\n# sudo apt install ./mora_0.4.0_amd64.deb",
    },
    source: {
      hint_en: "Requires Rust toolchain (plus cc/gcc/clang or Windows MSVC cl for --native).",
      hint_id: "Membutuhkan Rust toolchain (serta cc/gcc/clang atau Windows MSVC cl untuk --native).",
      cmd: "git clone https://github.com/MuaraAI/Mora.git && cd Mora\ncargo build --release --bin mora --bin mora-rt",
    },
  };

  var TEMPLATES = {
    agent: {
      desc_en: "Structured LLM schema extraction starter with unit tests.",
      desc_id: "Templat agent LLM tervalidasi schema lengkap dengan unit test.",
      cmd: "mora init my-agent --template agent",
    },
    mcp: {
      desc_en: "SQLite + f32 vector retrieval MCP stdio/HTTP server starter.",
      desc_id: "Templat MCP server SQLite + pencarian vektor f32 lewat stdio/HTTP.",
      cmd: "mora init my-mcp --template mcp",
    },
    daemon: {
      desc_en: "TOML config, typed chan[T], select multiplexing, and signal handler starter.",
      desc_id: "Templat daemon dengan toml.parse, chan[T], select, dan handler sinyal OS.",
      cmd: "mora init my-daemon --template daemon",
    },
    tensor: {
      desc_en: "Compile-time symbolic tensor layer ready for mora build --native.",
      desc_id: "Templat layer tensor simbolik siap kompilasi mora build --native.",
      cmd: "mora init my-kernel --template tensor",
    },
    "default": {
      desc_en: "Minimal mora.toml manifest, src/main.mr entry, and baseline test.",
      desc_id: "Proyek minimal dengan manifest mora.toml, src/main.mr, dan unit test dasar.",
      cmd: "mora init my-app --template default",
    },
  };

  var KEYWORDS = {
    "fn": true,
    "schema": true,
    "enum": true,
    "impl": true,
    "let": true,
    "var": true,
    "return": true,
    "spawn": true,
    "join": true,
    "Self": true,
    "self": true,
    "str": true,
    "bool": true,
    "i64": true,
    "f32": true,
  };

  function escapeHtml(text) {
    return String(text)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;");
  }

  function highlightLine(line) {
    var trimmed = line.trim();
    if (trimmed.indexOf("//") === 0) {
      return '<span class="tok-cmt">' + escapeHtml(line) + "</span>";
    }
    var out = "";
    var i = 0;
    while (i < line.length) {
      if (line[i] === "@") {
        out += '<span class="tok-op">@</span>';
        i += 1;
        continue;
      }
      if (line.slice(i, i + 4) === "f32[") {
        var end = line.indexOf("]", i);
        if (end !== -1) {
          out += '<span class="tok-kw">f32</span><span class="tok-dim">' + escapeHtml(line.slice(i, end + 1).slice(3)) + "</span>";
          i = end + 1;
          continue;
        }
      }
      if (/[A-Za-z_]/.test(line[i])) {
        var j = i;
        while (j < line.length && /[A-Za-z0-9_]/.test(line[j])) {
          j += 1;
        }
        var word = line.slice(i, j);
        if (KEYWORDS[word]) {
          out += '<span class="tok-kw">' + escapeHtml(word) + "</span>";
        } else {
          out += escapeHtml(word);
        }
        i = j;
        continue;
      }
      out += escapeHtml(line[i]);
      i += 1;
    }
    return out;
  }

  function renderExample() {
    var item = EXAMPLES[state.example];
    var codeEl = document.getElementById("example-code");
    var captionEl = document.getElementById("example-caption");
    var cmdEl = document.getElementById("compiler-cmd");
    var resultEl = document.getElementById("compiler-result");
    var stripEl = document.getElementById("compiler-strip");
    var toggleBtn = document.getElementById("shape-bug-toggle");
    var panelEl = document.getElementById("panel-ex-code");
    if (!item || !codeEl || !captionEl || !cmdEl || !resultEl || !stripEl || !toggleBtn || !panelEl) {
      return;
    }

    var isBug = state.example === "linear" && state.shapeBug;
    var lines = isBug ? item.linesErr : item.linesOk;
    captionEl.textContent = state.lang === "id" ? item.caption_id : item.caption_en;
    cmdEl.textContent = item.cmd;
    stripEl.setAttribute("data-state", isBug ? "error" : "ok");
    resultEl.textContent = isBug ? item.resultErr : item.resultOk;

    toggleBtn.hidden = state.example !== "linear";
    toggleBtn.setAttribute("aria-pressed", isBug ? "true" : "false");
    toggleBtn.textContent = isBug
      ? I18N[state.lang].shape_toggle_fix
      : I18N[state.lang].shape_toggle_fail;

    var rendered = lines.map(function (line, idx) {
      var html = highlightLine(line);
      if (isBug && idx === 6) {
        return '<span class="tok-err">' + html + "</span>";
      }
      return html;
    });
    codeEl.innerHTML = rendered.join("\n");
    panelEl.setAttribute("aria-labelledby", "tab-ex-" + state.example);
  }

  function renderBenchmarks() {
    var suite = BENCHMARKS[state.suite];
    var qEl = document.getElementById("bench-question");
    var unitEl = document.getElementById("bench-unit");
    var barsEl = document.getElementById("bench-bars");
    var noteEl = document.getElementById("bench-note");
    var panelEl = document.getElementById("panel-bench");
    if (!qEl || !unitEl || !barsEl || !noteEl || !panelEl) {
      return;
    }
    panelEl.setAttribute("aria-labelledby", "tab-bench-" + state.suite);

    if (!suite || !Array.isArray(suite.rows) || suite.rows.length === 0) {
      qEl.textContent = state.lang === "id" ? "Data benchmark tidak tersedia" : "Benchmark data unavailable";
      unitEl.textContent = "";
      barsEl.innerHTML =
        '<div class="bench-state">' +
        (state.lang === "id"
          ? "Belum ada data benchmark untuk suite ini. Jalankan bench.py atau bench_mcp.py di repositori."
          : "No benchmark rows loaded for this suite. Run bench.py or bench_mcp.py in the repository.") +
        "</div>";
      noteEl.textContent = "";
      return;
    }

    qEl.textContent = state.lang === "id" ? suite.question_id : suite.question_en;
    unitEl.textContent = state.lang === "id" ? suite.unit_id : suite.unit_en;
    noteEl.textContent = state.lang === "id" ? suite.note_id : suite.note_en;

    var maxMs = suite.rows.reduce(function (acc, row) {
      return row.ms > acc ? row.ms : acc;
    }, 1);

    barsEl.innerHTML = "";
    suite.rows.forEach(function (row) {
      var pct = Math.max(4, Math.round((row.ms / maxMs) * 100));
      var rowEl = document.createElement("div");
      rowEl.className = "bench-row";

      var head = document.createElement("div");
      head.className = "bench-row-head";

      var nameEl = document.createElement("span");
      nameEl.className = "bench-name" + (row.mora ? " is-mora" : "");
      nameEl.textContent = row.name;

      var statEl = document.createElement("span");
      statEl.className = "bench-stats";
      statEl.textContent = row.ms.toFixed(2) + " ms | " + row.rss + " | " + row.extra;

      head.appendChild(nameEl);
      head.appendChild(statEl);

      var track = document.createElement("div");
      track.className = "bar-track";
      track.setAttribute("aria-hidden", "true");

      var fill = document.createElement("div");
      fill.className = "bar-fill" + (row.mora ? " is-mora" : "");
      fill.style.width = pct + "%";
      track.appendChild(fill);

      rowEl.appendChild(head);
      rowEl.appendChild(track);
      barsEl.appendChild(rowEl);
    });
  }

  function renderInstaller() {
    var inst = INSTALLERS[state.installer];
    var hintEl = document.getElementById("installer-hint");
    var cmdEl = document.getElementById("installer-cmd");
    var statusEl = document.getElementById("installer-copy-status");
    if (!inst || !hintEl || !cmdEl) {
      return;
    }
    hintEl.textContent = state.lang === "id" ? inst.hint_id : inst.hint_en;
    cmdEl.textContent = inst.cmd;
    if (statusEl) {
      statusEl.textContent = "";
      statusEl.classList.remove("is-error");
    }
  }

  function renderTemplate() {
    var tpl = TEMPLATES[state.template];
    var descEl = document.getElementById("template-desc");
    var cmdEl = document.getElementById("template-cmd");
    var statusEl = document.getElementById("template-copy-status");
    if (!tpl || !descEl || !cmdEl) {
      return;
    }
    descEl.textContent = state.lang === "id" ? tpl.desc_id : tpl.desc_en;
    cmdEl.textContent = tpl.cmd;
    if (statusEl) {
      statusEl.textContent = "";
      statusEl.classList.remove("is-error");
    }
  }

  function applyTheme(theme) {
    state.theme = theme === "light" ? "light" : "dark";
    document.documentElement.setAttribute("data-theme", state.theme);

    var wordmark = document.getElementById("brand-wordmark");
    if (wordmark) {
      wordmark.src =
        state.theme === "light"
          ? "assets/mora-wordmark-light.svg"
          : "assets/mora-wordmark-dark.svg";
    }

    var toggle = document.getElementById("theme-toggle");
    if (toggle) {
      var isLight = state.theme === "light";
      toggle.setAttribute("aria-pressed", isLight ? "true" : "false");
      toggle.textContent = isLight
        ? I18N[state.lang].theme_to_dark
        : I18N[state.lang].theme_to_light;
      toggle.setAttribute(
        "aria-label",
        isLight ? "Switch to dark theme" : "Switch to light theme"
      );
    }

    try {
      window.localStorage.setItem("mora-theme", state.theme);
    } catch (_err) {
      // Ignore storage failures in restricted contexts.
    }
  }

  function applyLanguage(lang) {
    state.lang = lang === "id" ? "id" : "en";
    document.documentElement.setAttribute("lang", state.lang);

    var dict = I18N[state.lang];
    document.querySelectorAll("[data-i18n]").forEach(function (el) {
      var key = el.getAttribute("data-i18n");
      if (key && Object.prototype.hasOwnProperty.call(dict, key)) {
        el.textContent = dict[key];
      }
    });

    var langBtn = document.getElementById("lang-toggle");
    if (langBtn) {
      langBtn.textContent = state.lang === "en" ? "ID" : "EN";
      langBtn.setAttribute(
        "aria-label",
        state.lang === "en" ? "Switch language to Indonesian" : "Ganti bahasa ke Inggris"
      );
    }

    var menuBtn = document.getElementById("menu-toggle");
    if (menuBtn) {
      var menuOpen = menuBtn.getAttribute("aria-expanded") === "true";
      menuBtn.textContent = menuOpen ? dict.menu_close : dict.menu_open;
    }

    applyTheme(state.theme);
    renderExample();
    renderBenchmarks();
    renderInstaller();
    renderTemplate();
  }

  function wireTablist(containerSelector, attrName, onSelect) {
    var container = document.querySelector(containerSelector);
    if (!container) {
      return;
    }
    var tabs = Array.prototype.slice.call(container.querySelectorAll('[role="tab"]'));

    function activate(tab, moveFocus) {
      tabs.forEach(function (t) {
        var active = t === tab;
        t.setAttribute("aria-selected", active ? "true" : "false");
        t.setAttribute("tabindex", active ? "0" : "-1");
      });
      if (moveFocus) {
        tab.focus();
      }
      var value = tab.getAttribute(attrName);
      if (value !== null) {
        onSelect(value);
      }
    }

    tabs.forEach(function (tab, idx) {
      tab.addEventListener("click", function () {
        activate(tab, false);
      });
      tab.addEventListener("keydown", function (ev) {
        var next = null;
        if (ev.key === "ArrowRight") {
          next = tabs[(idx + 1) % tabs.length];
        } else if (ev.key === "ArrowLeft") {
          next = tabs[(idx - 1 + tabs.length) % tabs.length];
        } else if (ev.key === "Home") {
          next = tabs[0];
        } else if (ev.key === "End") {
          next = tabs[tabs.length - 1];
        }
        if (next) {
          ev.preventDefault();
          activate(next, true);
        }
      });
    });
  }

  function wireCopyButtons() {
    document.querySelectorAll(".copy-btn").forEach(function (btn) {
      btn.addEventListener("click", function () {
        var targetId = btn.getAttribute("data-copy-target");
        var statusId = btn.getAttribute("data-status-target");
        var codeEl = targetId ? document.getElementById(targetId) : null;
        var statusEl = statusId ? document.getElementById(statusId) : null;
        if (!codeEl || !statusEl) {
          return;
        }
        var text = codeEl.textContent || "";

        function showResult(ok) {
          statusEl.classList.toggle("is-error", !ok);
          statusEl.textContent = ok ? I18N[state.lang].copied : I18N[state.lang].copy_failed;
        }

        if (navigator.clipboard && typeof navigator.clipboard.writeText === "function") {
          navigator.clipboard
            .writeText(text)
            .then(function () {
              showResult(true);
            })
            .catch(function () {
              showResult(false);
            });
        } else {
          showResult(false);
        }
      });
    });
  }

  function wireMenuToggle() {
    var menuBtn = document.getElementById("menu-toggle");
    var mobileNav = document.getElementById("mobile-nav");
    if (!menuBtn || !mobileNav) {
      return;
    }

    function setOpen(open) {
      mobileNav.hidden = !open;
      menuBtn.setAttribute("aria-expanded", open ? "true" : "false");
      menuBtn.textContent = open ? I18N[state.lang].menu_close : I18N[state.lang].menu_open;
    }

    menuBtn.addEventListener("click", function () {
      var currentlyOpen = menuBtn.getAttribute("aria-expanded") === "true";
      setOpen(!currentlyOpen);
    });

    mobileNav.querySelectorAll("a").forEach(function (link) {
      link.addEventListener("click", function () {
        setOpen(false);
      });
    });

    document.addEventListener("keydown", function (ev) {
      if (ev.key === "Escape" && menuBtn.getAttribute("aria-expanded") === "true") {
        setOpen(false);
        menuBtn.focus();
      }
    });
  }

  function init() {
    var savedTheme = "dark";
    try {
      var stored = window.localStorage.getItem("mora-theme");
      if (stored === "light" || stored === "dark") {
        savedTheme = stored;
      }
    } catch (_err) {
      savedTheme = "dark";
    }

    var themeBtn = document.getElementById("theme-toggle");
    if (themeBtn) {
      themeBtn.addEventListener("click", function () {
        applyTheme(state.theme === "dark" ? "light" : "dark");
      });
    }

    var langBtn = document.getElementById("lang-toggle");
    if (langBtn) {
      langBtn.addEventListener("click", function () {
        applyLanguage(state.lang === "en" ? "id" : "en");
      });
    }

    var bugBtn = document.getElementById("shape-bug-toggle");
    if (bugBtn) {
      bugBtn.addEventListener("click", function () {
        state.shapeBug = !state.shapeBug;
        renderExample();
      });
    }

    wireTablist(".workbench-tabs", "data-example", function (val) {
      state.example = val;
      renderExample();
    });

    wireTablist(".bench-tabs", "data-suite", function (val) {
      state.suite = val;
      renderBenchmarks();
    });

    wireTablist(".install-tabs", "data-installer", function (val) {
      state.installer = val;
      renderInstaller();
    });

    wireTablist(".template-tabs", "data-template", function (val) {
      state.template = val;
      renderTemplate();
    });

    wireCopyButtons();
    wireMenuToggle();

    state.theme = savedTheme;
    applyLanguage("en");
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", init);
  } else {
    init();
  }
})();
