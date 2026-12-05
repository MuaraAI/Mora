/* Mora Download Page - OS Installer Tabs, Verified v0.4.0 Release Matrix & Editor LSP Guides */

(function () {
  "use strict";

  var RELEASE_BASE = "https://github.com/MuaraAI/Mora/releases/download/v0.4.0/";

  var DL_I18N = {
    en: {
      "dl.eyebrow": "Download / v0.4.0",
      "dl.title": "Install Mora v0.4.0",
      "dl.lead": "Prebuilt static archives, Debian & Arch packages, Windows installer, Homebrew tap, full SHA-256 checksums, and LSP setup across 8 editors.",
      "dl.pickEyebrow": "Quick Install",
      "dl.pickTitle": "Select your operating system",
      "dl.tabSource": "From Source",
      "dl.szCli": "Parser, static E0301 checker, C99/AVX2 native compiler, VM, LSP, formatter, and package manager.",
      "dl.szRt": "Standalone bytecode bundle host with SQLite, HTTP keep-alive + TLS, MCP, and vector math.",
      "dl.szSlim": "Built with --no-default-features for compact CLI distribution (69.2% smaller than full CLI).",
      "dl.matEyebrow": "Release Artifacts",
      "dl.matTitle": "v0.4.0 Release Matrix & SHA-256 Checksums",
      "dl.colAsset": "Asset",
      "dl.colTarget": "Target / Format",
      "dl.colSize": "Size",
      "dl.edEyebrow": "Editor & LSP Integration",
      "dl.edTitle": "Configure mora lsp across 8 editors"
    },
    id: {
      "dl.eyebrow": "Unduh / v0.4.0",
      "dl.title": "Pasang Mora v0.4.0",
      "dl.lead": "Arsip statis siap pakai, paket Debian & Arch, installer Windows, Homebrew tap, checksum SHA-256 penuh, dan panduan LSP untuk 8 editor.",
      "dl.pickEyebrow": "Pasang Cepat",
      "dl.pickTitle": "Pilih sistem operasi Anda",
      "dl.tabSource": "Dari Sumber",
      "dl.szCli": "Parser, pemeriksa E0301 statis, kompilator native C99/AVX2, VM, LSP, pemformat, dan pengelola paket.",
      "dl.szRt": "Host bundel bytecode mandiri dengan SQLite, HTTP keep-alive + TLS, MCP, dan operasi vektor.",
      "dl.szSlim": "Dikompilasi dengan --no-default-features untuk distribusi CLI ringkas (69.2% lebih kecil).",
      "dl.matEyebrow": "Artefak Rilis",
      "dl.matTitle": "Matriks Rilis v0.4.0 & Checksum SHA-256",
      "dl.colAsset": "Aset",
      "dl.colTarget": "Target / Format",
      "dl.colSize": "Ukuran",
      "dl.edEyebrow": "Integrasi Editor & LSP",
      "dl.edTitle": "Konfigurasi mora lsp di 8 editor"
    }
  };

  var OS_CONFIG = {
    linux: {
      cmd: "curl -fsSL https://raw.githubusercontent.com/MuaraAI/Mora/main/install.sh | sh",
      noteEn: "Supports x86_64 and AArch64 Linux. Debian/Ubuntu (.deb) and Arch (.pkg.tar.zst) packages are listed in the table below.",
      noteId: "Mendukung Linux x86_64 dan AArch64. Paket Debian/Ubuntu (.deb) dan Arch (.pkg.tar.zst) tersedia pada tabel di bawah."
    },
    macos: {
      cmd: "brew install MuaraAI/tap/mora",
      noteEn: "Installs universal Apple Silicon (arm64) & Intel formula from github.com/MuaraAI/homebrew-tap, or extract the .tar.gz archive below.",
      noteId: "Memasang formula Apple Silicon (arm64) & Intel dari github.com/MuaraAI/homebrew-tap, atau ekstrak arsip .tar.gz di bawah."
    },
    windows: {
      cmd: "curl -LO https://github.com/MuaraAI/Mora/releases/download/v0.4.0/mora-0.4.0-setup-x86_64.exe",
      noteEn: "Run mora-0.4.0-setup-x86_64.exe or extract mora-0.4.0-x86_64-pc-windows-msvc.zip and add mora.exe to PATH.",
      noteId: "Jalankan mora-0.4.0-setup-x86_64.exe atau ekstrak mora-0.4.0-x86_64-pc-windows-msvc.zip lalu tambahkan mora.exe ke PATH."
    },
    source: {
      cmd: "git clone https://github.com/MuaraAI/Mora.git && cd Mora && cargo build --release",
      noteEn: "Requires Rust toolchain and a C99 compiler (gcc/clang/cl) for --native AOT targets. Build slim runtime with: cargo build --release --no-default-features -p mora-rt.",
      noteId: "Memerlukan toolchain Rust dan kompilator C99 (gcc/clang/cl) untuk target --native AOT. Runtime ramping: cargo build --release --no-default-features -p mora-rt."
    }
  };

  var ASSETS = [
    ["mora-0.4.0-x86_64-unknown-linux-gnu.tar.gz", "Linux x86_64 (tar.gz)", "5.35 MiB", "db5f16a34a0a2c10b3c5c56d9ac117c0b6b554dcb81cfca2a17286fc0741fd45"],
    ["mora-0.4.0-aarch64-unknown-linux-gnu.tar.gz", "Linux AArch64 (tar.gz)", "5.19 MiB", "0f5274d0b12105d3ddd60d404f7ab092fa4b983419a6bc3f295b18df805b9d6e"],
    ["mora-0.4.0-aarch64-apple-darwin.tar.gz", "macOS Apple Silicon (tar.gz)", "4.76 MiB", "28c75765f76bdee127aa8d997059fbb258b4e419915436d1974ae4bd9d105c84"],
    ["mora-0.4.0-x86_64-apple-darwin.tar.gz", "macOS Intel x86_64 (tar.gz)", "5.03 MiB", "0e85a99dc66e73c89cd5921d197818483255cf5240e3ac959cae41c063642499"],
    ["mora-0.4.0-setup-x86_64.exe", "Windows x86_64 Installer", "3.84 MiB", "429d2f684ba8fce6e1ede250e44979fa217a98ab42cc52d5dbe8176c347efb54"],
    ["mora-0.4.0-x86_64-pc-windows-msvc.zip", "Windows x86_64 Portable (zip)", "5.04 MiB", "57df05791e4c927a47804b6e80f989ef6124fbbcdd389209201d90c879b28de6"],
    ["mora_0.4.0_amd64.deb", "Debian / Ubuntu amd64 (.deb)", "2.20 MiB", "28c9f19e0ece0204ed64a6bc1682d677b2e517de80c3c04fef12dded1c3878aa"],
    ["mora_0.4.0_arm64.deb", "Debian / Ubuntu arm64 (.deb)", "2.17 MiB", "c30676b645d20f36c0bd13932b044cd2dd71695ebb0ddfd553e494e0ed3209e8"],
    ["mora-0.4.0-1-x86_64.pkg.tar.zst", "Arch Linux x86_64 (.pkg.tar.zst)", "2.18 MiB", "c253df4d3b4bb0a38760d4ab86048fff204251eb6b0c59c1d9375e44e80e954e"],
    ["mora-0.4.0-1-aarch64.pkg.tar.zst", "Arch Linux AArch64 (.pkg.tar.zst)", "2.16 MiB", "923f75e1d42f8057ac30b8c258fe54ef4bcf11b210eb1643e2168e6c3c2b3ad6"],
    ["mora-lang-0.4.0.vsix", "VS Code / Cursor Extension (.vsix)", "20.16 KiB", "3e1316cfd51d44ee95e076d19f87271149c3ccff707b2176138a329441d2b960"]
  ];

  var EDITORS = {
    vscode: {
      title: "VS Code / Cursor (mora-lang-0.4.0.vsix)",
      code: "code --install-extension mora-lang-0.4.0.vsix\n# Includes .mr TextMate grammar, snippets, and auto-launches `mora lsp`"
    },
    neovim: {
      title: "Neovim (nvim-lspconfig)",
      code: "vim.filetype.add({ extension = { mr = 'mora' } })\nvim.lsp.config('mora', {\n  cmd = { 'mora', 'lsp' },\n  filetypes = { 'mora' },\n  root_markers = { 'mora.toml', '.git' },\n})\nvim.lsp.enable('mora')"
    },
    helix: {
      title: "Helix (~/.config/helix/languages.toml)",
      code: "[[language]]\nname = \"mora\"\nscope = \"source.mora\"\nfile-types = [\"mr\"]\ncomment-token = \"//\"\nlanguage-servers = [\"mora-lsp\"]\n\n[language-server.mora-lsp]\ncommand = \"mora\"\nargs = [\"lsp\"]"
    },
    zed: {
      title: "Zed (~/.config/zed/settings.json)",
      code: "{\n  \"lsp\": {\n    \"mora-lsp\": {\n      \"binary\": { \"path\": \"mora\", \"arguments\": [\"lsp\"] }\n    }\n  }\n}"
    },
    emacs: {
      title: "Emacs (eglot)",
      code: "(with-eval-after-load 'eglot\n  (add-to-list 'eglot-server-programs '(mora-mode . (\"mora\" \"lsp\"))))"
    },
    sublime: {
      title: "Sublime Text (LSP.sublime-settings)",
      code: "{\n  \"clients\": {\n    \"mora\": {\n      \"enabled\": true,\n      \"command\": [\"mora\", \"lsp\"],\n      \"selector\": \"source.mora\"\n    }\n  }\n}"
    },
    jetbrains: {
      title: "JetBrains IDEs (LSP4IJ / TextMate bundle)",
      code: "Settings -> Languages & Frameworks -> Language Servers -> Add\nCommand: mora lsp\nFile patterns: *.mr"
    },
    vim: {
      title: "Vim 9+ (vim-lsp)",
      code: "augroup mora_lsp\n  autocmd! BufRead,BufNewFile *.mr setfiletype mora\n  autocmd User lsp_setup call lsp#register_server({\n    \\ 'name': 'mora-lsp',\n    \\ 'cmd': {server_info->['mora', 'lsp']},\n    \\ 'allowlist': ['mora'],\n    \\ })\naugroup END"
    }
  };

  var activeOs = "linux";
  var activeEd = "vscode";

  function escapeHtml(s) {
    return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
  }

  function renderOs() {
    var lang = window.MoraSite ? window.MoraSite.getLang() : "en";
    var cfg = OS_CONFIG[activeOs] || OS_CONFIG.linux;
    var cmdEl = document.getElementById("os-install-cmd");
    var noteEl = document.getElementById("os-install-note");
    if (cmdEl) {
      cmdEl.textContent = cfg.cmd;
    }
    if (noteEl) {
      noteEl.textContent = lang === "id" ? cfg.noteId : cfg.noteEn;
    }
  }

  function renderMatrix() {
    var tbody = document.getElementById("release-matrix-body");
    if (!tbody) {
      return;
    }
    var html = "";
    for (var i = 0; i < ASSETS.length; i++) {
      var a = ASSETS[i];
      var url = RELEASE_BASE + a[0];
      html += "<tr>" +
        '<td><a href="' + escapeHtml(url) + '" target="_blank" rel="noopener noreferrer"><code>' + escapeHtml(a[0]) + "</code></a></td>" +
        "<td>" + escapeHtml(a[1]) + "</td>" +
        '<td class="mono">' + escapeHtml(a[2]) + "</td>" +
        '<td class="sha-cell">' + escapeHtml(a[3]) + "</td>" +
        "</tr>";
    }
    tbody.innerHTML = html;
  }

  function renderEditor() {
    var ed = EDITORS[activeEd] || EDITORS.vscode;
    var fnEl = document.getElementById("ed-filename");
    var codeEl = document.getElementById("ed-snippet");
    if (fnEl) {
      fnEl.textContent = ed.title;
    }
    if (codeEl) {
      codeEl.textContent = ed.code;
    }
  }

  function initDownload() {
    if (window.MoraSite) {
      window.MoraSite.registerI18n(DL_I18N);
      window.MoraSite.wireTablist("#os-tabs", "data-os", function (val) {
        activeOs = val || "linux";
        renderOs();
      });
      window.MoraSite.wireTablist("#editor-tabs", "data-ed", function (val) {
        activeEd = val || "vscode";
        renderEditor();
      });
      window.MoraSite.onLangChange(renderOs);
    }

    renderOs();
    renderMatrix();
    renderEditor();
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", initDownload);
  } else {
    initDownload();
  }
})();
