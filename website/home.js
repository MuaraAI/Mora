/* Mora Homepage - Interactive .mr Workbench & Bilingual Copy */

(function () {
  "use strict";

  var HOME_I18N = {
    en: {
      "home.heroEyebrow": "Systems + AI Agent Language",
      "home.heroTitle": "Native tensors, shape checks, and AI agents in one static binary.",
      "home.heroLead": "Mora validates tensor shapes at compile time, emits native C99 with pthreads and AVX2/FMA kernels, or bundles bytecode into a 1.62 MiB standalone executable with SQLite, HTTP, and MCP built in.",
      "home.ctaInstall": "Install Mora 0.5.0",
      "home.ctaLearn": "Learn Mora",
      "home.cliSize": "5.26 MiB full CLI",
      "home.proofMlp": "Native MLP 80 steps (v0.4.0)",
      "home.proofMcp": "MCP cold-start (5.1 MiB RSS)",
      "home.proofSlim": "Slim runtime (mora-rt-slim)",
      "home.wbDiagOff": "Trigger E0301",
      "home.wbDiagOn": "Fix Shape",
      "home.whyEyebrow": "Why Mora",
      "home.whyTitle": "Static guarantees before runtime, native speed without CMake.",
      "home.whyLink": "Read the language guide",
      "home.p1Title": "Compile-time shape verification",
      "home.p1Desc": "Tensor ranks and inner matrix dimensions are type-checked statically. Catch E0301 mismatches before compiling or allocating memory.",
      "home.p1Link": "Inspect tensor semantics",
      "home.p2Title": "C99 AOT or 1.62 MiB bundle",
      "home.p2Desc": "Compile compute kernels to native ELF executables with pthreads and AVX2/FMA, or bundle bytecode apps using mora-rt-slim.",
      "home.p2Link": "Compare execution backends",
      "home.p3Title": "Agents, SQLite, and MCP built in",
      "home.p3Desc": "Ship AI agent pipelines and stdio MCP servers in under 100 lines with built-in SQLite, cosine vector similarity, JSON, and HTTP pooling.",
      "home.p3Link": "Browse standard library",
      "home.domainsEyebrow": "Build it in Mora",
      "home.domainsTitle": "Four workloads where one binary replaces a multi-runtime stack.",
      "home.d1Title": "Native Tensor Compute & Autograd",
      "home.d1Desc": "Write typed forward passes and SGD/Adam training loops using fused linear_relu, mse_loss, and AVX2/FMA native code generation.",
      "home.d1Link": "Tensor guide in Docs",
      "home.d2Title": "AI Agents & @tool Dispatch",
      "home.d2Desc": "Define structured agents, typed @tool handlers, HTTP/1.1 keep-alive LLM calls, and concurrent channels with spawn and select.",
      "home.d2Link": "Agents & @tool in Docs",
      "home.d3Title": "Low-Latency MCP Servers",
      "home.d3Desc": "Serve local SQLite + vector search tools over stdio JSON-RPC in 92 lines of Mora with 4.46 ms IDE cold-start latency.",
      "home.d3Link": "MCP integration in Docs",
      "home.d4Title": "Standalone CLI & System Tools",
      "home.d4Desc": "Bundle scripts with mora build -o app into single-file executables for Linux, macOS, and Windows without Docker or Python venvs.",
      "home.d4Link": "Download release binaries",
      "home.toolEyebrow": "Toolchain",
      "home.toolTitle": "One binary, complete development workflow.",
      "home.toolLink": "All CLI flags & diagnostics",
      "home.tcCheck": "Parse, typecheck, and enforce static tensor shapes (E0101-E0501).",
      "home.tcRun": "Execute via bytecode VM or pass --native for AOT execution.",
      "home.tcBuild": "Emit C99 and compile standalone ELF/Mach-O/PE or bytecode bundles.",
      "home.tcTest": "Find and run inline test { ... } unit blocks across modules.",
      "home.tcFmt": "Canonical code formatting plus JSON-RPC editor diagnostics and hover.",
      "home.tcPkg": "Lockfile package management, registry publishing, and compiler wrapper.",
      "home.relEyebrow": "Releases & Measured Proof",
      "home.relTitle": "Verified v0.4.0 benchmarks and release history.",
      "home.relBtn": "Full Benchmark Suite",
      "home.r41Title": "Production server & second-brain stdlib primitives",
      "home.r41Note": "Added crypto.{sha256, ct_eq, random_hex, uuid4}, time.now_iso(), http.query_param, mcp.dispatch_jsonrpc, and db.load_vecs_by_keys.",
      "home.r4Title": "Multi-target packaging, slim runtime & IDE support",
      "home.r4Note": "12 release assets with SHA256SUMS, Homebrew tap, Arch .SRCINFO, VS Code VSIX, and 1.62 MiB mora-rt-slim.",
      "home.r3Title": "Native AOT pthreads + AVX2/FMA, impl methods & morac",
      "home.r3Note": "Direct C99 AOT lowering with linear_relu fusion, HTTP/1.1 keep-alive pooling, and struct/enum impl syntax.",
      "home.r2Title": "Bytecode VM, SQLite & MCP stdlib",
      "home.r2Note": "Single-binary bundling with mora-rt, embedded SQLite engine, cosine vector ops, and stdio JSON-RPC server.",
      "home.r1Title": "Core type & tensor shape checker",
      "home.r1Note": "Lexing, parsing, E0301 static shape analysis, agent declarations, and tree-walking evaluator.",
      "home.m1Name": "Suite 3: MCP Cold-Start (mora_bundle)",
      "home.m1Sub": "92 LOC, 0 external deps, 5,116 KiB peak RSS",
      "home.m2Name": "Suite 2: Native MLP v0.4.0 spot-check",
      "home.m2Sub": "80 training steps, 50,600 B ELF, 26 LOC",
      "home.m3Name": "Suite 1: AI Agent Offline (delay=0)",
      "home.m3Sub": "44 code LOC, lowest RSS among 8 tested targets",
      "home.m4Name": "Slim Bundled Runtime (mora-rt-slim)",
      "home.m4Sub": "69.2% smaller than full 5.26 MiB mora CLI",
      "home.mLink": "Inspect all 8-target tables & methodology"
    },
    id: {
      "home.heroEyebrow": "Bahasa Sistem + Agen AI",
      "home.heroTitle": "Tensor native, cek dimensi statis, dan agen AI dalam satu biner.",
      "home.heroLead": "Mora memeriksa dimensi tensor saat kompilasi, menghasilkan kode C99 dengan kernel pthreads dan AVX2/FMA, atau mengemas bytecode menjadi biner mandiri 1.62 MiB dengan SQLite, HTTP, dan MCP bawaan.",
      "home.ctaInstall": "Pasang Mora 0.5.0",
      "home.ctaLearn": "Pelajari Mora",
      "home.cliSize": "5.26 MiB CLI penuh",
      "home.proofMlp": "Native MLP 80 step (v0.4.0)",
      "home.proofMcp": "Cold-start MCP (5.1 MiB RSS)",
      "home.proofSlim": "Runtime ramping (mora-rt-slim)",
      "home.wbDiagOff": "Simulasi E0301",
      "home.wbDiagOn": "Perbaiki Dimensi",
      "home.whyEyebrow": "Mengapa Mora",
      "home.whyTitle": "Jaminan statis sebelum berjalan, kecepatan native tanpa CMake.",
      "home.whyLink": "Baca panduan bahasa",
      "home.p1Title": "Validasi dimensi saat kompilasi",
      "home.p1Desc": "Rank tensor dan dimensi dalam matriks diperiksa secara statis. Tangkap galat E0301 sebelum kompilasi atau alokasi memori.",
      "home.p1Link": "Pelajari aturan tensor",
      "home.p2Title": "C99 AOT atau biner 1.62 MiB",
      "home.p2Desc": "Kompilasi kernel komputasi ke biner ELF dengan pthreads dan AVX2/FMA, atau kemas bytecode dengan mora-rt-slim.",
      "home.p2Link": "Bandingkan backend eksekusi",
      "home.p3Title": "Agen, SQLite, dan MCP bawaan",
      "home.p3Desc": "Bangun pipeline agen AI dan server MCP stdio di bawah 100 baris dengan SQLite, kemiripan kosinus, JSON, dan HTTP pooling.",
      "home.p3Link": "Jelajahi pustaka standar",
      "home.domainsEyebrow": "Bangun dengan Mora",
      "home.domainsTitle": "Empat beban kerja tempat satu biner menggantikan tumpukan multi-runtime.",
      "home.d1Title": "Komputasi Tensor Native & Autograd",
      "home.d1Desc": "Tulis forward pass bertipe dan loop latih SGD/Adam dengan linear_relu terfusi, mse_loss, serta codegen AVX2/FMA.",
      "home.d1Link": "Panduan tensor di Docs",
      "home.d2Title": "Agen AI & Dispatch @tool",
      "home.d2Desc": "Definisikan agen terstruktur, handler @tool bertipe, panggilan LLM HTTP/1.1 keep-alive, dan channel konkuren spawn/select.",
      "home.d2Link": "Agen & @tool di Docs",
      "home.d3Title": "Server MCP Latensi Rendah",
      "home.d3Desc": "Sajikan pencarian vektor SQLite lokal lewat stdio JSON-RPC dalam 92 baris Mora dengan cold-start IDE 4.46 ms.",
      "home.d3Link": "Integrasi MCP di Docs",
      "home.d4Title": "CLI Mandiri & Perkakas Sistem",
      "home.d4Desc": "Kemas skrip dengan mora build -o app menjadi biner tunggal Linux, macOS, dan Windows tanpa Docker atau virtualenv.",
      "home.d4Link": "Unduh biner rilis",
      "home.toolEyebrow": "Rantai Perkakas",
      "home.toolTitle": "Satu biner, alur pengembangan lengkap.",
      "home.toolLink": "Semua flag CLI & diagnostik",
      "home.tcCheck": "Parse, cek tipe, dan tegakkan dimensi tensor statis (E0101-E0501).",
      "home.tcRun": "Jalankan via bytecode VM atau tambahkan --native untuk AOT.",
      "home.tcBuild": "Hasilkan C99 dan kompilasi biner ELF/Mach-O/PE atau bundel bytecode.",
      "home.tcTest": "Temukan dan jalankan blok uji inline test { ... } di semua modul.",
      "home.tcFmt": "Pemformat kode kanonik serta server LSP untuk diagnostik editor.",
      "home.tcPkg": "Manajemen paket lockfile, publikasi registri, dan wrapper morac.",
      "home.relEyebrow": "Rilis & Bukti Terukur",
      "home.relTitle": "Tolok ukur v0.4.0 terverifikasi dan riwayat rilis.",
      "home.relBtn": "Suite Tolok Ukur Lengkap",
      "home.r41Title": "Primitif stdlib server produksi & second-brain",
      "home.r41Note": "Menambahkan crypto.{sha256, ct_eq, random_hex, uuid4}, time.now_iso(), http.query_param, mcp.dispatch_jsonrpc, dan db.load_vecs_by_keys.",
      "home.r4Title": "Paket multi-platform, runtime ramping & dukungan IDE",
      "home.r4Note": "12 aset rilis dengan SHA256SUMS, Homebrew tap, Arch .SRCINFO, ekstensi VS Code VSIX, dan mora-rt-slim 1.62 MiB.",
      "home.r3Title": "Native AOT pthreads + AVX2/FMA, metode impl & morac",
      "home.r3Note": "Kompilasi langsung C99 AOT dengan fusi linear_relu, HTTP/1.1 keep-alive pool, serta sintaks struct/enum impl.",
      "home.r2Title": "Bytecode VM, SQLite & pustaka MCP",
      "home.r2Note": "Bundel biner tunggal lewat mora-rt, mesin SQLite tertanam, operasi vektor kosinus, dan server stdio JSON-RPC.",
      "home.r1Title": "Pemeriksa tipe inti & dimensi tensor",
      "home.r1Note": "Lexer, parser, analisis dimensi statis E0301, deklarasi agen, dan evaluator awal.",
      "home.m1Name": "Suite 3: Cold-Start MCP (mora_bundle)",
      "home.m1Sub": "92 baris, 0 dependensi, peak RSS 5,116 KiB",
      "home.m2Name": "Suite 2: Uji cepat Native MLP v0.4.0",
      "home.m2Sub": "80 langkah latih, biner ELF 50,600 B, 26 baris",
      "home.m3Name": "Suite 1: Agen AI Offline (delay=0)",
      "home.m3Sub": "44 baris kode, RSS terendah dari 8 target uji",
      "home.m4Name": "Runtime Bundel Ramping (mora-rt-slim)",
      "home.m4Sub": "69.2% lebih kecil dari CLI mora penuh 5.26 MiB",
      "home.mLink": "Lihat seluruh tabel 8 target & metodologi"
    }
  };

  var EXAMPLES = {
    mlp: {
      okCmd: "mora build --native mlp.mr && ./mlp",
      errCmd: "mora check mlp.mr",
      errLine: 6,
      okLines: [
        "fn step_mlp(x: Tensor[f32, 64, 784],",
        "            w1: Tensor[f32, 784, 256],",
        "            b1: Tensor[f32, 256],",
        "            w2: Tensor[f32, 256, 10]) -> Tensor[f32, 64, 10] {",
        "  // Static shapes verified before C99/AVX2 codegen",
        "  let h = linear_relu(x, w1, b1);",
        "  return h @ w2;",
        "}",
        "let out = step_mlp(batch, w1, b1, w2);",
        "print(checksum(out));"
      ],
      errLines: [
        "fn step_mlp(x: Tensor[f32, 64, 784],",
        "            w1: Tensor[f32, 128, 256],",
        "            b1: Tensor[f32, 256],",
        "            w2: Tensor[f32, 256, 10]) -> Tensor[f32, 64, 10] {",
        "  // Inner dim 784 != 128 triggers compile-time error",
        "  let h = linear_relu(x, w1, b1);",
        "  return h @ w2;",
        "}",
        "let bad: Tensor[f32, 64, 128] = batch @ w1;",
        "print(checksum(bad));"
      ],
      okOut: "compiled mlp -> 50,600 B native ELF (AVX2/FMA + pthreads)\n80 steps avg: 201.68 ms | checksum = 22.6567",
      errOut: "error[E0301]: matmul inner dimension mismatch at mlp.mr:6:23\n  left shape:  [64, 784]\n  right shape: [128, 256]\n  expected inner dimension 784, got 128"
    },
    mcp: {
      okCmd: "mora build --bundle mcp.mr -o brain-mcp && ./brain-mcp",
      errCmd: "mora check mcp.mr",
      errLine: 7,
      okLines: [
        "use db;",
        "use vec;",
        "use mcp;",
        "",
        "@tool(\"Semantic search over local SQLite notes\")",
        "fn recall(query_emb: Tensor[f32, 384], limit: i64) -> str {",
        "  let conn = db.open_sqlite(\"notes.db\");",
        "  let rows = db.query(conn, \"SELECT id, title, vec FROM notes\");",
        "  return vec.top_k_json(rows, query_emb, limit);",
        "}",
        "",
        "mcp.serve_stdio(recall);"
      ],
      errLines: [
        "use db;",
        "use vec;",
        "use mcp;",
        "",
        "@tool(\"Dimension mismatch caught in vector call\")",
        "fn recall(query_emb: Tensor[f32, 256], stored: Tensor[f32, 384]) -> f32 {",
        "  return vec.cosine_sim(query_emb, stored);",
        "}",
        "",
        "mcp.serve_stdio(recall);"
      ],
      okOut: "bundled brain-mcp -> 92 LOC, 0 external deps\ncold-start: 4.46 ms (5,116 KiB RSS) | warm 33-msg SQLite+Vec: 21.77 ms",
      errOut: "error[E0301]: vector length mismatch at mcp.mr:7:10\n  left shape:  [256]\n  right shape: [384]\n  cosine_sim requires matching 1D vector lengths"
    },
    agent: {
      okCmd: "mora run agent.mr",
      errCmd: "mora check agent.mr",
      errLine: 9,
      okLines: [
        "struct Ticket { id: i64, tier: str }",
        "",
        "impl Ticket {",
        "  fn priority(self) -> str { return self.tier; }",
        "}",
        "",
        "@tool(\"Read account priority by ticket\")",
        "fn get_priority(t: Ticket) -> str { return t.priority(); }",
        "",
        "agent SupportBot { model: \"local-8b\", tools: [get_priority] }",
        "let ans = SupportBot.ask(\"Check ticket #402 tier\");",
        "print(ans);"
      ],
      errLines: [
        "struct Ticket { id: i64, tier: str }",
        "",
        "impl Ticket {",
        "  fn priority(self) -> str { return self.tier; }",
        "}",
        "",
        "@tool(\"Undeclared tensor return mismatch\")",
        "fn score(a: Tensor[f32, 4, 8], b: Tensor[f32, 16, 4]) -> Tensor[f32, 4, 4] {",
        "  return a @ b;",
        "}",
        "",
        "agent SupportBot { model: \"local-8b\", tools: [score] }"
      ],
      okOut: "agent SupportBot verified (1 @tool schema checked, 44 code LOC)\noffline agent run avg: 179.06 ms | Peak RSS: 4,152 KiB",
      errOut: "error[E0301]: matmul inner dimension mismatch at agent.mr:9:10\n  left shape:  [4, 8]\n  right shape: [16, 4]\n  expected inner dimension 8, got 16"
    }
  };

  var activeTab = "mlp";
  var showError = false;

  function renderWorkbench() {
    var spec = EXAMPLES[activeTab] || EXAMPLES.mlp;
    var lines = showError ? spec.errLines : spec.okLines;
    var codeEl = document.getElementById("wb-code");
    var cmdEl = document.getElementById("wb-cmd");
    var statusEl = document.getElementById("wb-status");
    var outEl = document.getElementById("wb-output");
    var diagBtn = document.getElementById("wb-diag-btn");

    if (codeEl && window.MoraSite) {
      var html = "";
      for (var i = 0; i < lines.length; i++) {
        var cls = showError && (i + 1) === spec.errLine ? "code-line code-line-err" : "code-line";
        html += '<span class="' + cls + '">' + window.MoraSite.highlightMora(lines[i]) + "</span>";
      }
      codeEl.innerHTML = html;
    }

    if (cmdEl) {
      cmdEl.textContent = showError ? spec.errCmd : spec.okCmd;
    }
    if (statusEl) {
      if (showError) {
        statusEl.textContent = "FAIL (E0301)";
        statusEl.setAttribute("data-state", "error");
      } else {
        statusEl.textContent = "OK (exit 0)";
        statusEl.removeAttribute("data-state");
      }
    }
    if (outEl) {
      outEl.textContent = showError ? spec.errOut : spec.okOut;
    }
    if (diagBtn && window.MoraSite) {
      diagBtn.setAttribute("aria-pressed", showError ? "true" : "false");
      diagBtn.textContent = window.MoraSite.t(showError ? "home.wbDiagOn" : "home.wbDiagOff");
    }
  }

  function initHome() {
    if (window.MoraSite) {
      window.MoraSite.registerI18n(HOME_I18N);
      window.MoraSite.wireTablist("#wb-tabs", "data-wb-tab", function (tabVal) {
        activeTab = tabVal;
        renderWorkbench();
      });
      window.MoraSite.onLangChange(renderWorkbench);
    }

    var diagBtn = document.getElementById("wb-diag-btn");
    if (diagBtn) {
      diagBtn.addEventListener("click", function () {
        showError = !showError;
        renderWorkbench();
      });
    }

    renderWorkbench();
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", initHome);
  } else {
    initHome();
  }
})();
