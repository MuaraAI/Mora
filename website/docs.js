/* Mora Documentation Page - Topic Filter, Syntax Highlighting & Bilingual i18n */

(function () {
  "use strict";

  var DOCS_I18N = {
    en: {
      "docs.eyebrow": "Documentation / v0.4.1",
      "docs.title": "Learn the Mora Language",
      "docs.lead": "Syntax, static tensor shapes, impl methods, native C99 AOT vs VM execution, AI agents, stdio MCP servers, and CLI diagnostics.",
      "docs.searchLabel": "Filter documentation topics",
      "docs.searchPlaceholder": "Filter topics (e.g. E0301, native, agent)...",
      "docs.grpCore": "Core Language",
      "docs.grpRuntime": "Agents & Runtimes",
      "docs.navQuick": "Quickstart",
      "docs.navSyntax": "Syntax & Control Flow",
      "docs.navTypes": "Types, Structs & Enums",
      "docs.navImpl": "impl Methods & Traits",
      "docs.navTensors": "Tensors & E0301",
      "docs.navAgents": "Agents, @tool & Channels",
      "docs.navMcp": "MCP Stdio Servers",
      "docs.navAot": "Native AOT vs VM",
      "docs.navTool": "CLI & Diagnostics",
      "docs.emptyTitle": "No documentation sections match your filter.",
      "docs.emptyDesc": "Clear the search query to restore all nine language guide sections.",
      "docs.s1Title": "1. Quickstart",
      "docs.s1Desc": "Install the single static mora CLI binary, typecheck a .mr source file, run it in the bytecode VM, or emit a standalone executable.",
      "docs.s2Title": "2. Syntax & Control Flow",
      "docs.s2Desc": "Mora uses explicit mutability with let mut, expression blocks, pattern matching with match, and inline test blocks verified by mora test.",
      "docs.s3Title": "3. Types, Structs & Enums",
      "docs.s3Desc": "Built-in scalars include i8..i64, u8..u64, f16, f32, f64, bool, str, and unit, alongside product structs, tagged enums, Option, and Result.",
      "docs.s4Title": "4. impl Methods & Traits",
      "docs.s4Desc": "Introduced in v0.3.0, impl blocks attach associated methods directly to structs and enums using self receivers, verified across both the VM and Native AOT backends.",
      "docs.s5Title": "5. Tensors & E0301 Shape Checking",
      "docs.s5Desc": "Matrix dimensions are part of the static type. Matrix multiplication @ and fused linear_relu check inner dimensions before code generation and emit diagnostic E0301 on mismatch.",
      "docs.s5NoteTitle": "Static Diagnostic E0301:",
      "docs.s5Note": "Passing w1: Tensor[f32, 256, 128] fails mora check immediately with expected inner dimension 784, got 256.",
      "docs.s6Title": "6. Agents, @tool & Channels",
      "docs.s6Desc": "Mora treats agent declarations and typed @tool schemas as first-class syntax, backed by HTTP/1.1 keep-alive pooling and concurrent spawn/select channels.",
      "docs.s7Title": "7. MCP Stdio Servers",
      "docs.s7Desc": "Build standalone Model Context Protocol stdio servers using db.open_sqlite, vec.cosine_sim, and mcp.serve_stdio in under 100 lines with 4.46 ms cold-start.",
      "docs.s8Title": "8. Native AOT vs Bytecode VM",
      "docs.s8Desc": "Choose Native AOT for CPU-bound tensor loops and AVX2/FMA throughput, or Bytecode Bundling (mora-rt / mora-rt-slim) for AI agents, SQLite, HTTP, and MCP servers.",
      "docs.colBackend": "Execution Mode",
      "docs.colCmd": "Command",
      "docs.colBest": "Best Workload",
      "docs.colNotes": "Runtime Notes",
      "docs.b1Best": "Tensors, ML loops, C99 math",
      "docs.b1Note": "Emits C99 + pthreads + AVX2/FMA (Win32 threads on Windows)",
      "docs.b2Best": "AI agents, MCP, SQLite, CLI",
      "docs.b2Note": "Single binary via mora-rt (4.16 MiB) or mora-rt-slim (1.62 MiB)",
      "docs.b3Best": "Fast dev iteration",
      "docs.b3Note": "Full stdlib (HTTP keep-alive, SQLite, MCP, autograd)",
      "docs.s9Title": "9. CLI Toolchain & Diagnostic Codes",
      "docs.s9Desc": "Every compilation stage exposes deterministic exit behavior and structured diagnostic codes from lexing to runtime guards.",
      "docs.e101": "Lexer errors (unterminated string literal, invalid numeric token).",
      "docs.e201": "Parser errors (unexpected token, missing delimiter).",
      "docs.e301": "Static type and tensor shape mismatches before execution.",
      "docs.e401": "Native C99 AOT lowering or C compiler invocation failures (respects MORA_CC).",
      "docs.e501": "Runtime/VM boundary errors (division by zero, file I/O, socket bounds)."
    },
    id: {
      "docs.eyebrow": "Dokumentasi / v0.4.1",
      "docs.title": "Pelajari Bahasa Mora",
      "docs.lead": "Sintaks, validasi dimensi tensor statis, metode impl, perbandingan Native C99 AOT vs VM, agen AI, server MCP stdio, dan diagnostik CLI.",
      "docs.searchLabel": "Saring topik dokumentasi",
      "docs.searchPlaceholder": "Cari topik (mis. E0301, native, agent)...",
      "docs.grpCore": "Inti Bahasa",
      "docs.grpRuntime": "Agen & Runtime",
      "docs.navQuick": "Mulai Cepat",
      "docs.navSyntax": "Sintaks & Alur Kontrol",
      "docs.navTypes": "Tipe, Struct & Enum",
      "docs.navImpl": "Metode impl & Trait",
      "docs.navTensors": "Tensor & E0301",
      "docs.navAgents": "Agen, @tool & Channel",
      "docs.navMcp": "Server MCP Stdio",
      "docs.navAot": "Native AOT vs VM",
      "docs.navTool": "CLI & Diagnostik",
      "docs.emptyTitle": "Tidak ada bagian dokumentasi yang cocok dengan filter.",
      "docs.emptyDesc": "Kosongkan kolom pencarian untuk menampilkan kesembilan bagian panduan kembali.",
      "docs.s1Title": "1. Mulai Cepat",
      "docs.s1Desc": "Pasang satu biner CLI mora statis, periksa tipe berkas .mr, jalankan di VM bytecode, atau hasilkan biner mandiri.",
      "docs.s2Title": "2. Sintaks & Alur Kontrol",
      "docs.s2Desc": "Mora memakai mutabilitas eksplisit lewat let mut, blok ekspresi, pattern matching dengan match, serta blok test inline via mora test.",
      "docs.s3Title": "3. Tipe, Struct & Enum",
      "docs.s3Desc": "Skalar bawaan mencakup i8..i64, u8..u64, f16, f32, f64, bool, str, dan unit, bersama struct, enum bertag, Option, dan Result.",
      "docs.s4Title": "4. Metode impl & Trait",
      "docs.s4Desc": "Hadir sejak v0.3.0, blok impl menempelkan metode langsung ke struct dan enum dengan receiver self pada VM maupun Native AOT.",
      "docs.s5Title": "5. Tensor & Validasi Dimensi E0301",
      "docs.s5Desc": "Dimensi matriks adalah bagian dari tipe statis. Perkalian matriks @ dan linear_relu memeriksa dimensi dalam sebelum kompilasi dan memicu E0301 jika tidak cocok.",
      "docs.s5NoteTitle": "Diagnostik Statis E0301:",
      "docs.s5Note": "Memberi w1: Tensor[f32, 256, 128] langsung ditolak mora check dengan galat expected inner dimension 784, got 256.",
      "docs.s6Title": "6. Agen, @tool & Channel",
      "docs.s6Desc": "Mora menjadikan deklarasi agent dan skema @tool bertipe sebagai sintaks bawaan, didukung HTTP/1.1 keep-alive pooling serta spawn/select.",
      "docs.s7Title": "7. Server MCP Stdio",
      "docs.s7Desc": "Bangun server Model Context Protocol stdio menggunakan db.open_sqlite, vec.cosine_sim, dan mcp.serve_stdio di bawah 100 baris dengan cold-start 4.46 ms.",
      "docs.s8Title": "8. Native AOT vs Bytecode VM",
      "docs.s8Desc": "Pilih Native AOT untuk loop tensor intensif CPU AVX2/FMA, atau Bundel Bytecode (mora-rt / mora-rt-slim) untuk agen AI, SQLite, HTTP, dan server MCP.",
      "docs.colBackend": "Mode Eksekusi",
      "docs.colCmd": "Perintah",
      "docs.colBest": "Beban Kerja Terbaik",
      "docs.colNotes": "Catatan Runtime",
      "docs.b1Best": "Tensor, loop ML, komputasi C99",
      "docs.b1Note": "Menghasilkan C99 + pthreads + AVX2/FMA (Win32 threads di Windows)",
      "docs.b2Best": "Agen AI, MCP, SQLite, CLI",
      "docs.b2Note": "Biner tunggal lewat mora-rt (4.16 MiB) atau mora-rt-slim (1.62 MiB)",
      "docs.b3Best": "Iterasi pengembangan cepat",
      "docs.b3Note": "Pustaka penuh (HTTP keep-alive, SQLite, MCP, autograd)",
      "docs.s9Title": "9. Perkakas CLI & Kode Diagnostik",
      "docs.s9Desc": "Setiap tahap kompilasi memberikan kode keluar deterministik dan kode diagnostik terstruktur dari lexer hingga batas runtime.",
      "docs.e101": "Galat lexer (literal string tidak ditutup, token numerik tidak valid).",
      "docs.e201": "Galat parser (token tidak terduga, pembatas hilang).",
      "docs.e301": "Ketidakcocokan tipe statis dan dimensi tensor sebelum eksekusi.",
      "docs.e401": "Kegagalan lowering Native C99 AOT atau pemanggilan kompilator C (menggunakan MORA_CC).",
      "docs.e501": "Galat batas runtime/VM (pembagian nol, I/O berkas, batas soket)."
    }
  };

  function highlightAllSnippets() {
    if (!window.MoraSite) {
      return;
    }
    var blocks = document.querySelectorAll("code.mora-snippet");
    for (var i = 0; i < blocks.length; i++) {
      var raw = blocks[i].textContent || "";
      var lines = raw.split("\n");
      var out = "";
      for (var j = 0; j < lines.length; j++) {
        out += '<span class="code-line">' + window.MoraSite.highlightMora(lines[j]) + "</span>";
      }
      blocks[i].innerHTML = out;
    }
  }

  function applyFilter() {
    var input = document.getElementById("docs-search");
    var q = input ? input.value.trim().toLowerCase() : "";
    var sections = document.querySelectorAll(".doc-section");
    var emptyEl = document.getElementById("docs-empty");
    var countEl = document.getElementById("docs-count");
    var shown = 0;

    for (var i = 0; i < sections.length; i++) {
      var sec = sections[i];
      var hay = ((sec.getAttribute("data-doc-keywords") || "") + " " + (sec.textContent || "")).toLowerCase();
      var match = !q || hay.indexOf(q) >= 0;
      if (match) {
        sec.removeAttribute("hidden");
        shown++;
      } else {
        sec.setAttribute("hidden", "");
      }
    }

    if (emptyEl) {
      if (shown === 0) {
        emptyEl.removeAttribute("hidden");
      } else {
        emptyEl.setAttribute("hidden", "");
      }
    }
    if (countEl) {
      var lang = window.MoraSite ? window.MoraSite.getLang() : "en";
      countEl.textContent = shown + (lang === "id" ? " bagian" : " sections");
    }
  }

  function initDocs() {
    if (window.MoraSite) {
      window.MoraSite.registerI18n(DOCS_I18N);
      window.MoraSite.onLangChange(applyFilter);
    }

    highlightAllSnippets();

    var input = document.getElementById("docs-search");
    if (input) {
      input.addEventListener("input", applyFilter);
    }

    var resetBtn = document.getElementById("docs-reset");
    if (resetBtn) {
      resetBtn.addEventListener("click", function () {
        if (input) {
          input.value = "";
          if (typeof input.focus === "function") {
            input.focus();
          }
        }
        applyFilter();
      });
    }

    applyFilter();
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", initDocs);
  } else {
    initDocs();
  }
})();
