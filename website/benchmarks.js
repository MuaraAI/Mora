/* Mora Benchmarks Page - Interactive Suite Switcher, Charts & Raw Data Tables */

(function () {
  "use strict";

  var BM_I18N = {
    en: {
      "bm.eyebrow": "Benchmarks / v0.4.0 + Baseline",
      "bm.title": "Measured Runtime & Native Compute Benchmarks",
      "bm.lead": "End-to-end process timings, peak RSS memory, binary sizes, and code density across Mora, Rust, Go, Bun, Node, Python, Mojo, NumPy, C99, Julia, and PyTorch.",
      "bm.methTitle": "Hardware & Methodology Disclosure:",
      "bm.methText": "Measured on Intel Core i5-6300U (2C/4T, AVX2/FMA) on Linux x86_64. Mora HTTP clients use HTTP/1.1 Connection: keep-alive pooling (src/runtime.rs), matching Rust and Go against bench.py's Python ThreadingHTTPServer (which exhibits ~40 ms TCP delayed ACK without server TCP_NODELAY).",
      "bm.tabS3": "Suite 3: MCP Server",
      "bm.tabS2": "Suite 2: Native Compute",
      "bm.tabS1": "Suite 1: AI Agent",
      "bm.reproTitle": "Reproduce locally from the repository"
    },
    id: {
      "bm.eyebrow": "Tolok Ukur / v0.4.0 + Baseline",
      "bm.title": "Tolok Ukur Runtime & Komputasi Native Terukur",
      "bm.lead": "Waktu proses end-to-end, peak RSS memori, ukuran biner, dan kepadatan kode antara Mora, Rust, Go, Bun, Node, Python, Mojo, NumPy, C99, Julia, dan PyTorch.",
      "bm.methTitle": "Pengungkapan Perangkat Keras & Metodologi:",
      "bm.methText": "Diukur di Intel Core i5-6300U (2C/4T, AVX2/FMA) pada Linux x86_64. Klien HTTP Mora memakai HTTP/1.1 Connection: keep-alive pooling (src/runtime.rs), menyamai Rust dan Go terhadap Python ThreadingHTTPServer di bench.py (~40 ms TCP delayed ACK tanpa TCP_NODELAY).",
      "bm.tabS3": "Suite 3: Server MCP",
      "bm.tabS2": "Suite 2: Komputasi Native",
      "bm.tabS1": "Suite 1: Agen AI",
      "bm.reproTitle": "Reproduksi secara lokal dari repositori"
    }
  };

  var SUITES = {
    s3: {
      titleEn: "Suite 3: MCP Second Brain Server (bench_mcp.py --runs 5, v0.4.0)",
      titleId: "Suite 3: Server MCP Second Brain (bench_mcp.py --runs 5, v0.4.0)",
      descEn: "Two real IDE workloads: Scenario A (stdio handshake + tools/list cold-start) and Scenario B (33-message SQLite persistence + vector similarity search). Mora implements both in 92 code LOC (103 total) with 0 external deps.",
      descId: "Dua skenario nyata IDE: Skenario A (handshake stdio + cold-start tools/list) dan Skenario B (33 pesan persistensi SQLite + pencarian vektor). Mora menulisnya dalam 92 baris kode (103 total) tanpa dependensi eksternal.",
      barsTitleEn: "Scenario A: IDE Cold-Start Latency (ms, lower is better)",
      barsTitleId: "Skenario A: Latensi Cold-Start IDE (ms, lebih kecil lebih baik)",
      barsMax: 150,
      bars: [
        ["rust_release", 3.43, "3.43 ms", false],
        ["mora_bundle", 4.46, "4.46 ms", true],
        ["go_release", 6.24, "6.24 ms", false],
        ["mora_run", 6.25, "6.25 ms", true],
        ["bun_compile", 42.84, "42.84 ms", false],
        ["python", 54.96, "54.96 ms", false],
        ["node_ts", 141.07, "141.07 ms", false]
      ],
      headers: ["Target", "LOC (Code)", "Deps", "Binary Size", "Cold-Start (A)", "33-Msg SQLite+Vec (B)", "Peak RSS (A / B)"],
      rows: [
        ["mora_bundle", "92", "0", "4,369,597 B", "4.46 ms (3.96-4.79)", "21.77 ms (20.05-23.10)", "5,116 / 5,932 KiB", true],
        ["mora_run", "92", "0", "Script / CLI", "6.25 ms", "24.32 ms", "7,424 / 8,148 KiB", true],
        ["rust_release", "343", "3", "1,448,888 B", "3.43 ms", "5.95 ms", "3,848 / 3,804 KiB", false],
        ["go_release", "327", "0", "2,668,856 B", "6.24 ms", "9.90 ms", "10,856 / 10,864 KiB", false],
        ["bun_compile", "211", "0+", "109,213,872 B", "42.84 ms", "46.92 ms", "35,136 / 40,880 KiB", false],
        ["python", "166", "0 (stdlib)", "Script", "54.96 ms", "58.05 ms", "14,404 / 14,744 KiB", false],
        ["node_ts", "211", "1", "Script", "141.07 ms", "146.50 ms", "78,140 / 79,396 KiB", false]
      ]
    },
    s2: {
      titleEn: "Suite 2: Native MLP Compute (80 steps, ~4.03 GFLOPs, checksum=22.6567)",
      titleId: "Suite 2: Komputasi MLP Native (80 langkah, ~4.03 GFLOPs, checksum=22.6567)",
      descEn: "v0.4.0 native spot-check (3 runs: 203.69, 201.05, 200.28 ms, avg 201.68 ms in 26 LOC, 50,600 B ELF) alongside the full 8-target Suite 2 comparison baseline recorded in docs/benchmarks.md.",
      descId: "Uji cepat native v0.4.0 (3 kali: 203.69, 201.05, 200.28 ms, rata-rata 201.68 ms dalam 26 baris, biner ELF 50,600 B) beserta baseline lengkap 8 target pada docs/benchmarks.md.",
      barsTitleEn: "Native Compute Latency (ms, lower is better)",
      barsTitleId: "Latensi Komputasi Native (ms, lebih kecil lebih baik)",
      barsMax: 3800,
      bars: [
        ["mora_native (v0.4.0 spot)", 201.68, "201.68 ms", true],
        ["mora_native (8-target)", 356.56, "356.56 ms", true],
        ["mojo_native (1.2.0 1T)", 416.81, "416.81 ms", false],
        ["mora_native_1t (baseline)", 422.65, "422.65 ms", true],
        ["numpy (OpenBLAS)", 785.05, "785.05 ms", false],
        ["c99_o3 (naive 3-loop)", 1089.77, "1,089.77 ms", false],
        ["julia (1.13.4 cold JIT)", 3218.25, "3,218.25 ms", false],
        ["pytorch_cpu (2.15.0)", 3731.35, "3,731.35 ms", false]
      ],
      headers: ["Target", "Run Scope", "Mean Latency", "Peak RSS", "Notes"],
      rows: [
        ["mora_native (v0.4.0)", "3-run spot check", "201.68 ms (200.28-203.69)", "N/R", "26 LOC, 50,600 B ELF, linear_relu + AVX2/FMA", true],
        ["mora_native", "8-target baseline", "356.56 ms", "8,668 KiB", "C99 AOT + pthreads + AVX2/FMA + arena", true],
        ["mojo_native (1.2.0)", "8-target baseline", "416.81 ms", "18,772 KiB", "SIMD 1T, 99 LOC + 3 shared .so libs", false],
        ["mora_native_1t", "8-target baseline", "422.65 ms", "8,564 KiB", "MORA_NUM_THREADS=1 single-thread comparison", true],
        ["numpy", "8-target baseline", "785.05 ms", "40,084 KiB", "Python + OpenBLAS float32", false],
        ["c99_o3", "8-target baseline", "1,089.77 ms", "4,160 KiB", "gcc -O3 naive 3-loop 1T C reference", false],
        ["julia (1.13.4)", "8-target baseline", "3,218.25 ms", "321,308 KiB", "Cold process start + JIT warmup", false],
        ["pytorch_cpu (2.15.0)", "8-target baseline", "3,731.35 ms", "254,612 KiB", "Cold Python import + CPU tensor loop", false],
        ["mora_vm", "8-target baseline", "11,571.36 ms", "8,596 KiB", "Bytecode interpreter without AOT", true]
      ]
    },
    s1: {
      titleEn: "Suite 1: AI Agent Offline Workload (bench.py --offline, v0.4.0)",
      titleId: "Suite 1: Beban Kerja Agen AI Offline (bench.py --offline, v0.4.0)",
      descEn: "End-to-end tool-calling agent in 44 code LOC (50 total) with 0 dependencies and verified E0301 static compile check. Tested at 0 ms and 40 ms mock API latency across 8 targets.",
      descId: "Agen pemanggil tool dalam 44 baris kode (50 total) tanpa dependensi dengan pemeriksaan kompilasi E0301 terverifikasi. Diuji pada latensi API tiruan 0 ms dan 40 ms across 8 target.",
      barsTitleEn: "Delay=0 Mean Process Latency (ms, lower is better)",
      barsTitleId: "Delay=0 Rata-Rata Latensi Proses (ms, lebih kecil lebih baik)",
      barsMax: 980,
      bars: [
        ["rust_release", 178.08, "178.08 ms", false],
        ["mora_bundle", 179.06, "179.06 ms", true],
        ["mora_run", 183.05, "183.05 ms", true],
        ["go_release", 189.65, "189.65 ms", false],
        ["bun_ts", 204.18, "204.18 ms", false],
        ["bun_compile", 239.40, "239.40 ms", false],
        ["node_ts", 350.12, "350.12 ms", false],
        ["python", 960.62, "960.62 ms", false]
      ],
      headers: ["Target", "LOC", "Delay=0 Mean (5 runs)", "Delay=40ms Mean (3 runs)", "Peak RSS (delay=0)"],
      rows: [
        ["mora_bundle", "44", "179.06 ms (172.03-181.47)", "210.71 ms (5,688 KiB)", "4,152 KiB (lowest)", true],
        ["mora_run", "44", "183.05 ms", "210.49 ms", "6,496 KiB", true],
        ["rust_release", "267", "178.08 ms", "210.51 ms", "4,928 KiB", false],
        ["go_release", "316", "189.65 ms", "214.05 ms", "14,172 KiB", false],
        ["bun_ts", "-", "204.18 ms", "308.92 ms", "32,920 KiB", false],
        ["bun_compile", "-", "239.40 ms", "258.15 ms", "31,228 KiB", false],
        ["node_ts", "-", "350.12 ms", "456.76 ms", "97,980 KiB", false],
        ["python", "160", "960.62 ms", "912.95 ms", "60,532 KiB", false]
      ]
    }
  };

  var activeSuite = "s3";

  function escapeHtml(s) {
    return String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  }

  function renderSuite() {
    var lang = window.MoraSite ? window.MoraSite.getLang() : "en";
    var spec = SUITES[activeSuite] || SUITES.s3;
    var root = document.getElementById("bench-content");
    if (!root) {
      return;
    }

    var title = lang === "id" ? spec.titleId : spec.titleEn;
    var desc = lang === "id" ? spec.descId : spec.descEn;
    var barsTitle = lang === "id" ? spec.barsTitleId : spec.barsTitleEn;

    var barsHtml = "";
    for (var i = 0; i < spec.bars.length; i++) {
      var b = spec.bars[i];
      var pct = Math.max(2, Math.min(100, (b[1] / spec.barsMax) * 100));
      var fillCls = b[3] ? "bar-fill bar-fill-mora" : "bar-fill";
      barsHtml += '<div class="bar-row">' +
        '<span class="bar-label">' + escapeHtml(b[0]) + "</span>" +
        '<div class="bar-track"><div class="' + fillCls + '" style="width: ' + pct.toFixed(1) + '%;"></div></div>' +
        '<span class="bar-metric">' + escapeHtml(b[2]) + "</span>" +
        "</div>";
    }

    var headHtml = "";
    for (var h = 0; h < spec.headers.length; h++) {
      headHtml += "<th>" + escapeHtml(spec.headers[h]) + "</th>";
    }

    var rowsHtml = "";
    for (var r = 0; r < spec.rows.length; r++) {
      var row = spec.rows[r];
      var isMora = Boolean(row[row.length - 1]);
      rowsHtml += '<tr' + (isMora ? ' class="row-highlight"' : "") + ">";
      for (var c = 0; c < row.length - 1; c++) {
        rowsHtml += "<td>" + (c === 0 ? "<code>" + escapeHtml(row[c]) + "</code>" : escapeHtml(row[c])) + "</td>";
      }
      rowsHtml += "</tr>";
    }

    root.innerHTML =
      '<div class="card" style="margin-bottom: 24px;">' +
        "<h2>" + escapeHtml(title) + "</h2>" +
        "<p>" + escapeHtml(desc) + "</p>" +
        '<div style="margin-top: 8px;">' +
          '<div class="sidebar-group-title" style="margin-bottom: 12px;">' + escapeHtml(barsTitle) + "</div>" +
          '<div class="bar-list">' + barsHtml + "</div>" +
        "</div>" +
      "</div>" +
      '<div class="table-scroll"><table><thead><tr>' + headHtml + "</tr></thead><tbody>" + rowsHtml + "</tbody></table></div>";
  }

  function initBench() {
    if (window.MoraSite) {
      window.MoraSite.registerI18n(BM_I18N);
      window.MoraSite.wireTablist("#bench-tabs", "data-suite", function (val) {
        activeSuite = val || "s3";
        renderSuite();
      });
      window.MoraSite.onLangChange(renderSuite);
    }

    renderSuite();
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", initBench);
  } else {
    initBench();
  }
})();
