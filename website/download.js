/* Mora Download Page - OS Installer Tabs, Verified v0.6.2 Release Matrix & Editor LSP Guides */

(function () {
  "use strict";

  var RELEASE_BASE = "https://github.com/MuaraAI/Mora/releases/download/v0.6.2/";

  var DL_I18N = {
    en: {
      "dl.eyebrow": "Download / v0.6.2",
      "dl.title": "Install Mora v0.6.2",
      "dl.lead": "Prebuilt static archives, Debian & Arch packages, Windows installer, Homebrew tap, full SHA-256 checksums, and LSP setup across 8 editors.",
      "dl.pickEyebrow": "Quick Install",
      "dl.pickTitle": "Select your operating system",
      "dl.tabSource": "From Source",
      "dl.szCli": "Parser, static E0301 checker, C99/AVX2 native compiler, VM, LSP, formatter, and package manager.",
      "dl.szRt": "Standalone bytecode bundle host with SQLite, HTTP keep-alive + TLS, MCP, and vector math.",
      "dl.szSlim": "Built with --no-default-features for compact CLI distribution (69.2% smaller than full CLI).",
      "dl.matEyebrow": "Release Artifacts",
      "dl.matTitle": "v0.6.2 Release Matrix & SHA-256 Checksums",
      "dl.colAsset": "Asset",
      "dl.colTarget": "Target / Format",
      "dl.colSize": "Size",
      "dl.edEyebrow": "Editor & LSP Integration",
      "dl.edTitle": "Configure mora lsp across 8 editors"
    },
    id: {
      "dl.eyebrow": "Unduh / v0.6.2",
      "dl.title": "Pasang Mora v0.6.2",
      "dl.lead": "Arsip statis siap pakai, paket Debian & Arch, installer Windows, Homebrew tap, checksum SHA-256 penuh, dan panduan LSP untuk 8 editor.",
      "dl.pickEyebrow": "Pasang Cepat",
      "dl.pickTitle": "Pilih sistem operasi Anda",
      "dl.tabSource": "Dari Sumber",
      "dl.szCli": "Parser, pemeriksa E0301 statis, kompilator native C99/AVX2, VM, LSP, pemformat, dan pengelola paket.",
      "dl.szRt": "Host bundel bytecode mandiri dengan SQLite, HTTP keep-alive + TLS, MCP, dan operasi vektor.",
      "dl.szSlim": "Dikompilasi dengan --no-default-features untuk distribusi CLI ringkas (69.2% lebih kecil).",
      "dl.matEyebrow": "Artefak Rilis",
      "dl.matTitle": "Matriks Rilis v0.6.2 & Checksum SHA-256",
      "dl.colAsset": "Aset",
      "dl.colTarget": "Target / Format",
      "dl.colSize": "Ukuran",
      "dl.edEyebrow": "Integrasi Editor & LSP",
      "dl.edTitle": "Konfigurasi mora lsp di 8 editor"
    }
  };

  var OS_CONFIG = {
    linux: {
      cmd: "curl -fsSL https://mora.muaraai.com/install.sh | sh",
      noteEn: "Supports x86_64 and AArch64 Linux. Debian/Ubuntu (.deb) and Arch (.pkg.tar.zst) packages are listed in the table below.",
      noteId: "Mendukung Linux x86_64 dan AArch64. Paket Debian/Ubuntu (.deb) dan Arch (.pkg.tar.zst) tersedia pada tabel di bawah."
    },
    macos: {
      cmd: "brew install MuaraAI/tap/mora",
      noteEn: "Installs universal Apple Silicon (arm64) & Intel formula from github.com/MuaraAI/homebrew-tap, or extract the .tar.gz archive below.",
      noteId: "Memasang formula Apple Silicon (arm64) & Intel dari github.com/MuaraAI/homebrew-tap, atau ekstrak arsip .tar.gz di bawah."
    },
    windows: {
      cmd: "irm https://mora.muaraai.com/install.ps1 | iex",
      noteEn: "Run in PowerShell to install automatically, or download mora-0.6.2-setup-x86_64.exe / mora-0.6.2-x86_64-pc-windows-msvc.zip from the table below.",
      noteId: "Jalankan di PowerShell untuk pemasangan otomatis, atau unduh mora-0.6.2-setup-x86_64.exe / mora-0.6.2-x86_64-pc-windows-msvc.zip dari tabel di bawah."
    },
    source: {
      cmd: "git clone https://github.com/MuaraAI/Mora.git && cd Mora && cargo build --release",
      noteEn: "Requires Rust toolchain and a C99 compiler (gcc/clang/cl) for --native AOT targets. Build slim runtime with: cargo build --release --no-default-features -p mora-rt.",
      noteId: "Memerlukan toolchain Rust dan kompilator C99 (gcc/clang/cl) untuk target --native AOT. Runtime ramping: cargo build --release --no-default-features -p mora-rt."
    }
  };

  var ASSETS = [
    ["mora-0.6.2-x86_64-unknown-linux-gnu.tar.gz", "Linux x86_64 (tar.gz)", "6.31 MiB", "e544189173c9e04590cbb0861426e14261112ccad01b1e1cc3773eb280483500"],
    ["mora-0.6.2-aarch64-unknown-linux-gnu.tar.gz", "Linux AArch64 (tar.gz)", "6.11 MiB", "1e86351394c32df8b2fab291b264915882894735f5f643623a98564dd41de4f4"],
    ["mora-0.6.2-aarch64-apple-darwin.tar.gz", "macOS Apple Silicon (tar.gz)", "5.58 MiB", "09b668def2c1833bdaaaebb3b40fb6b548a02527af655427507545315e3460b0"],
    ["mora-0.6.2-x86_64-apple-darwin.tar.gz", "macOS Intel x86_64 (tar.gz)", "5.91 MiB", "74ca48d00bbac14d1805f408f4c7085ca75ae453d7ecf908ea1d09f2ec2062b8"],
    ["mora-0.6.2-setup-x86_64.exe", "Windows x86_64 Installer", "4.17 MiB", "adfffc6239ba25022b14107d1d0deadf23c048be6417300c434d461753abb1a6"],
    ["mora-0.6.2-x86_64-pc-windows-msvc.zip", "Windows x86_64 Portable (zip)", "5.93 MiB", "133a7eddde32cec5cadb570bc5d3197d1add602a2a1ded66945c545597b01b21"],
    ["mora_0.6.2_amd64.deb", "Debian / Ubuntu amd64 (.deb)", "2.60 MiB", "d72cfccfbda9e2a40ad5b16399032cf20127a1b455fa4b76637da79444e1e31c"],
    ["mora_0.6.2_arm64.deb", "Debian / Ubuntu arm64 (.deb)", "2.57 MiB", "7096defeacd23b2fc87dc0cee233f823dac585ee99d53b4a796088ff299fec02"],
    ["mora-0.6.2-1-x86_64.pkg.tar.zst", "Arch Linux x86_64 (.pkg.tar.zst)", "2.58 MiB", "c2c9aff38f96eb8a3b047cd7d6b88d7a94967a2cd50513820f441a18967757f5"],
    ["mora-0.6.2-1-aarch64.pkg.tar.zst", "Arch Linux AArch64 (.pkg.tar.zst)", "2.56 MiB", "112bd96517bc92bb68018eb60850ad380a967b2bfcb812359343b1b2b1d8e3dd"],
    ["mora-lang-0.6.2.vsix", "VS Code / Cursor Extension (.vsix)", "20.16 KiB", "a25e04e9073e140e0153e485cfcc0688c4f160e7b35eeaa80d39a7ff8c133c80"]
  ];

  var EDITORS = {
    vscode: {
      title: "VS Code / Cursor (mora-lang-0.6.2.vsix)",
      code: "code --install-extension mora-lang-0.6.2.vsix\n# Includes .mr TextMate grammar, snippets, and auto-launches `mora lsp`"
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
