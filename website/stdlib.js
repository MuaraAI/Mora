/* Mora Stdlib Reference - Searchable Modules, Category Filter & Bilingual Copy */

(function () {
  "use strict";

  var STDLIB_I18N = {
    en: {
      "std.eyebrow": "Standard Library / v0.6.1",
      "std.title": "Built-In Standard Library Reference",
      "std.lead": "Filter Mora stdlib modules across tensor compute, autograd, GGUF reading, AI agents, stdio MCP, SQLite, HTTP keep-alive, and OS utilities.",
      "std.searchLabel": "Search standard library modules or functions",
      "std.searchPlaceholder": "Search modules or symbols (e.g. cosine_sim, sqlite, gguf)...",
      "std.catAll": "All",
      "std.catMl": "Tensors & ML",
      "std.catAi": "Agents & MCP",
      "std.catSys": "Data & System",
      "std.catCore": "Core & Async",
      "std.emptyTitle": "No stdlib modules match this filter.",
      "std.emptyDesc": "Clear the search query or switch back to the All category."
    },
    id: {
      "std.eyebrow": "Pustaka Standar / v0.6.1",
      "std.title": "Referensi Pustaka Standar Bawaan",
      "std.lead": "Saring modul pustaka Mora mulai dari komputasi tensor, autograd, GGUF, agen AI, MCP stdio, SQLite, HTTP keep-alive, hingga utilitas OS.",
      "std.searchLabel": "Cari modul atau fungsi pustaka standar",
      "std.searchPlaceholder": "Cari modul atau simbol (mis. cosine_sim, sqlite, gguf)...",
      "std.catAll": "Semua",
      "std.catMl": "Tensor & ML",
      "std.catAi": "Agen & MCP",
      "std.catSys": "Data & Sistem",
      "std.catCore": "Inti & Asinkron",
      "std.emptyTitle": "Tidak ada modul pustaka yang cocok dengan filter.",
      "std.emptyDesc": "Kosongkan pencarian atau pilih kategori Semua."
    }
  };

  var MODULES = [
    {
      name: "tensor",
      cat: "ml",
      badgeEn: "Tensors & ML",
      badgeId: "Tensor & ML",
      summaryEn: "Typed multidimensional arrays, fused MLP primitives, losses, and matmul.",
      summaryId: "Array multidimensi bertipe, primitif MLP terfusi, loss, dan perkalian matriks.",
      fns: [
        ["zeros(shape) / ones(shape) / randn(shape)", "Allocate initialized f32/f16 tensors.", "Alokasi tensor f32/f16 terinisialisasi."],
        ["linear_relu(x, w, b)", "Fused linear projection + ReLU lowered cleanly to AVX2/FMA.", "Proyeksi linear + ReLU terfusi yang dikompilasi ke AVX2/FMA."],
        ["mse_loss(pred, target) / softmax(logits)", "Differentiable loss and probability normalization.", "Fungsi loss dan normalisasi probabilitas."],
        ["a @ b / transpose(a)", "Static inner-dim checked matrix multiply (E0301).", "Perkalian matriks dengan cek dimensi statis (E0301)."]
      ]
    },
    {
      name: "autograd",
      cat: "ml",
      badgeEn: "Tensors & ML",
      badgeId: "Tensor & ML",
      summaryEn: "Reverse-mode gradient tape and optimizers for training loops.",
      summaryId: "Tape gradien mode-balik dan pengoptimal untuk loop pelatihan.",
      fns: [
        ["tape_start() / backward(loss)", "Record forward ops and compute reverse gradients.", "Rekam operasi maju dan hitung gradien balik."],
        ["sgd_step(params, lr) / adam_step(params, lr)", "Parameter update steps across tensor buffers.", "Pembaruan parameter di buffer tensor."],
        ["clip_grad(params, max_norm)", "Global L2 gradient clipping guard.", "Pembatasan norma L2 gradien global."]
      ]
    },
    {
      name: "gguf",
      cat: "ml",
      badgeEn: "Tensors & ML",
      badgeId: "Tensor & ML",
      summaryEn: "Native GGUF model header, metadata, and quantized tensor reader.",
      summaryId: "Pembaca header model GGUF, metadata, dan tensor terkuantisasi.",
      fns: [
        ["gguf.open(path) -> GgufFile", "Memory-safe GGUF v2/v3 header and KV table parser.", "Parser header dan tabel KV GGUF v2/v3 aman memori."],
        ["gguf.meta(file, key) -> Option[str]", "Read architecture, tokenizer, and layer counts.", "Baca arsitektur, tokenizer, dan jumlah lapisan."],
        ["gguf.tensor(file, name) -> Tensor", "Load quantized or float weights directly by name.", "Muat bobot terkuantisasi atau float berdasarkan nama."]
      ]
    },
    {
      name: "agent & @tool",
      cat: "ai",
      badgeEn: "Agents & MCP",
      badgeId: "Agen & MCP",
      summaryEn: "First-class agent declarations, JSON-schema @tool hooks, and LLM dispatch.",
      summaryId: "Deklarasi agen bawaan, hook @tool skema JSON, dan pemanggilan LLM.",
      fns: [
        ["@tool(\"description\") fn name(...) -> T", "Register compile-time typed tool handler for agents.", "Daftarkan handler tool bertipe untuk agen saat kompilasi."],
        ["agent Bot { model: ..., tools: [...] }", "Bind model configuration and allowed tool list.", "Ikat konfigurasi model dan daftar tool yang diizinkan."],
        ["Bot.ask(prompt) / MORA_LLM_*", "Execute tool-calling loop over HTTP/1.1 keep-alive.", "Jalankan loop pemanggilan tool lewat HTTP/1.1 keep-alive."]
      ]
    },
    {
      name: "mcp",
      cat: "ai",
      badgeEn: "Agents & MCP",
      badgeId: "Agen & MCP",
      summaryEn: "Stdio JSON-RPC 2.0 Model Context Protocol server toolkit.",
      summaryId: "Perkakas server Model Context Protocol JSON-RPC 2.0 via stdio.",
      fns: [
        ["mcp.tool(name, desc, handler)", "Register Schema-typed MCP tool handler.", "Daftarkan handler tool MCP bertipe Schema."],
        ["mcp.serve_stdio(name, ver) / mcp.serve_http(...)", "Run stdio or dedicated HTTP JSON-RPC 2.0 server.", "Jalankan server JSON-RPC 2.0 via stdio atau HTTP."],
        ["mcp.dispatch_jsonrpc(body, name, ver) -> str", "Dispatch MCP JSON-RPC payload inside http.serve.", "Proses payload JSON-RPC MCP di dalam handler http.serve."]
      ]
    },
    {
      name: "vec",
      cat: "ai",
      badgeEn: "Agents & MCP",
      badgeId: "Agen & MCP",
      summaryEn: "Dense vector similarity and top-k retrieval helpers for local RAG and MCP.",
      summaryId: "Kemiripan vektor padat dan pencarian top-k untuk RAG lokal dan MCP.",
      fns: [
        ["vec.cosine_sim(a, b) -> f32", "Compute cosine similarity over length-matched vectors.", "Hitung kemiripan kosinus dua vektor berukuran sama."],
        ["vec.dot(a, b) / vec.norm(a)", "Fast inner product and Euclidean L2 magnitude.", "Produk skalar dan magnitudo L2 Euclidean."],
        ["vec.top_k_json(rows, q, k) -> str", "Rank stored embeddings and serialize top-k hits.", "Urutkan embedding tersimpan dan serialisasikan hasil top-k."]
      ]
    },
    {
      name: "db",
      cat: "sys",
      badgeEn: "Data & System",
      badgeId: "Data & Sistem",
      summaryEn: "Embedded SQLite driver bundled directly in Mora CLI and mora-rt.",
      summaryId: "Driver SQLite tertanam langsung dalam CLI Mora dan mora-rt.",
      fns: [
        ["db.exec(path, sql) / db.query_params(...)", "Execute SQLite WAL queries returning Schema rows.", "Jalankan query SQLite WAL dan kembalikan baris Schema."],
        ["db.put_vec(...) / db.get_vec(...)", "Store and load f32 little-endian vector BLOBs.", "Simpan dan muat vektor BLOB f32 little-endian."],
        ["db.load_vecs(p, t) / db.load_vecs_by_keys(p, t, keys)", "Load full table or key-filtered vector tensor rows.", "Muat seluruh tabel atau subset vektor sesuai daftar key."]
      ]
    },
    {
      name: "http",
      cat: "sys",
      badgeEn: "Data & System",
      badgeId: "Data & Sistem",
      summaryEn: "Pooled HTTP/1.1 keep-alive + TLS client and minimal HTTP server.",
      summaryId: "Klien HTTP/1.1 keep-alive + TLS dengan koneksi pool serta server minimal.",
      fns: [
        ["http.get(url) / http.request(method, url, ...)", "Reuses open TCP keep-alive sockets per host.", "Memakai ulang soket TCP keep-alive per host."],
        ["http.serve(addr, handler) / http.query_param(q, k)", "Persistent multi-worker server and URL query parser.", "Server multi-worker keep-alive serta parser parameter query URL."]
      ]
    },
    {
      name: "json & toml",
      cat: "sys",
      badgeEn: "Data & System",
      badgeId: "Data & Sistem",
      summaryEn: "Fast strict JSON and TOML parsers/serializers for config and wire protocols.",
      summaryId: "Parser dan serialisator JSON serta TOML ketat untuk konfigurasi dan protokol.",
      fns: [
        ["json.parse(text) / json.stringify(val)", "Typed JSON value decoding and encoding.", "Dekode dan enkode nilai JSON bertipe."],
        ["toml.parse(text) -> Map[str, Any]", "Parse mora.toml manifests and lockfiles.", "Parse manifes mora.toml dan lockfile."]
      ]
    },
    {
      name: "chan",
      cat: "core",
      badgeEn: "Core & Async",
      badgeId: "Inti & Asinkron",
      summaryEn: "Typed message channels paired with spawn and select concurrency.",
      summaryId: "Channel pesan bertipe bersama spawn dan select untuk konkurensi.",
      fns: [
        ["chan.new[T](cap) -> Chan[T]", "Create bounded typed FIFO channel.", "Buat channel FIFO terbatas bertipe."],
        ["spawn { ... } / select { ... }", "Spawn concurrent tasks and await first ready channel.", "Jalankan tugas konkuren dan tunggu channel siap pertama."]
      ]
    },
    {
      name: "proc & fs",
      cat: "sys",
      badgeEn: "Data & System",
      badgeId: "Data & Sistem",
      summaryEn: "Subprocess spawning, environment lookup, and UTF-8 filesystem operations.",
      summaryId: "Eksekusi subproses, pembacaan environment, dan operasi berkas UTF-8.",
      fns: [
        ["proc.run(cmd, args) / proc.env(name)", "Run external tools and inspect env vars safely.", "Jalankan perkakas eksternal dan baca variabel env secara aman."],
        ["fs.read_to_string(path) / fs.write_string(path, s)", "Read/write UTF-8 files with Result/E0501 checks.", "Baca/tulis berkas UTF-8 dengan pengecekan E0501."]
      ]
    },
    {
      name: "unix",
      cat: "core",
      badgeEn: "Core & Async",
      badgeId: "Inti & Asinkron",
      summaryEn: "Unix domain sockets, PID inspection, and monotonic millisecond clocks.",
      summaryId: "Soket domain Unix, inspeksi PID, dan penunjuk waktu milidetik monotonik.",
      fns: [
        ["unix.listen(sock) / unix.connect(sock)", "Low-overhead local IPC stream transport.", "Transpor IPC aliran lokal berbiaya rendah."],
        ["time.now_ms() / time.now_iso() / unix.pid()", "Epoch ms, UTC RFC-3339 timestamps, and process ID.", "Stempel waktu ms, UTC RFC-3339, dan ID proses."]
      ]
    },
    {
      name: "crypto",
      cat: "core",
      badgeEn: "Core & Async",
      badgeId: "Inti & Asinkron",
      summaryEn: "Pure-Rust SHA-256 hashing, constant-time auth comparison, RNG hex, and UUID v4.",
      summaryId: "Hash SHA-256, perbandingan constant-time untuk auth, hex acak RNG, dan UUID v4.",
      fns: [
        ["crypto.sha256(text) -> str / crypto.ct_eq(a, b) -> bool", "Content hashing and constant-time API key verification.", "Hashing konten dan verifikasi API key constant-time."],
        ["crypto.random_hex(n_bytes) / crypto.uuid4()", "CSPRNG hex tokens (1..=1024 B) and RFC 4122 v4 UUIDs.", "Token hex CSPRNG (1..=1024 B) dan UUID v4 RFC 4122."]
      ]
    }
  ];

  var activeCat = "all";

  function escapeHtml(s) {
    return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  }

  function renderModules() {
    var lang = window.MoraSite ? window.MoraSite.getLang() : "en";
    var input = document.getElementById("stdlib-search");
    var q = input ? input.value.trim().toLowerCase() : "";
    var grid = document.getElementById("stdlib-grid");
    var emptyEl = document.getElementById("stdlib-empty");
    var countEl = document.getElementById("stdlib-count");
    if (!grid) {
      return;
    }

    var html = "";
    var shown = 0;

    for (var i = 0; i < MODULES.length; i++) {
      var mod = MODULES[i];
      var catOk = activeCat === "all" || mod.cat === activeCat;
      var summary = lang === "id" ? mod.summaryId : mod.summaryEn;
      var badge = lang === "id" ? mod.badgeId : mod.badgeEn;

      var fnText = "";
      var fnHtml = "";
      for (var j = 0; j < mod.fns.length; j++) {
        var sig = mod.fns[j][0];
        var desc = lang === "id" ? mod.fns[j][2] : mod.fns[j][1];
        fnText += " " + sig + " " + desc;
        fnHtml += '<li class="fn-item"><code class="fn-sig">' + escapeHtml(sig) + '</code><span class="fn-desc">' + escapeHtml(desc) + "</span></li>";
      }

      var searchHay = (mod.name + " " + summary + " " + fnText).toLowerCase();
      var qOk = !q || searchHay.indexOf(q) >= 0;

      if (catOk && qOk) {
        shown++;
        html += '<article class="stdlib-card">' +
          '<div class="stdlib-head"><h3>' + escapeHtml(mod.name) + '</h3><span class="mod-badge">' + escapeHtml(badge) + "</span></div>" +
          "<p>" + escapeHtml(summary) + "</p>" +
          '<ul class="fn-list">' + fnHtml + "</ul>" +
          "</article>";
      }
    }

    grid.innerHTML = html;

    if (emptyEl) {
      if (shown === 0) {
        emptyEl.removeAttribute("hidden");
      } else {
        emptyEl.setAttribute("hidden", "");
      }
    }
    if (countEl) {
      countEl.textContent = shown + (lang === "id" ? " modul" : " modules");
    }
  }

  function initStdlib() {
    if (window.MoraSite) {
      window.MoraSite.registerI18n(STDLIB_I18N);
      window.MoraSite.wireTablist("#stdlib-cats", "data-cat", function (val) {
        activeCat = val || "all";
        renderModules();
      });
      window.MoraSite.onLangChange(renderModules);
    }

    var input = document.getElementById("stdlib-search");
    if (input) {
      input.addEventListener("input", renderModules);
    }

    var resetBtn = document.getElementById("stdlib-reset");
    if (resetBtn) {
      resetBtn.addEventListener("click", function () {
        activeCat = "all";
        if (input) {
          input.value = "";
          if (typeof input.focus === "function") {
            input.focus();
          }
        }
        var tabs = document.querySelectorAll("#stdlib-cats [role='tab']");
        for (var i = 0; i < tabs.length; i++) {
          var isAll = tabs[i].getAttribute("data-cat") === "all";
          tabs[i].setAttribute("aria-selected", isAll ? "true" : "false");
          tabs[i].setAttribute("tabindex", isAll ? "0" : "-1");
        }
        renderModules();
      });
    }

    renderModules();
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", initStdlib);
  } else {
    initStdlib();
  }
})();
