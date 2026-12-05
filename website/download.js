/* Mora Download Page - OS Installer Tabs, Verified v0.4.1 Release Matrix & Editor LSP Guides */

(function () {
  "use strict";

  var RELEASE_BASE = "https://github.com/MuaraAI/Mora/releases/download/v0.4.1/";

  var DL_I18N = {
    en: {
      "dl.eyebrow": "Download / v0.4.1",
      "dl.title": "Install Mora v0.4.1",
      "dl.lead": "Prebuilt static archives, Debian & Arch packages, Windows installer, Homebrew tap, full SHA-256 checksums, and LSP setup across 8 editors.",
      "dl.pickEyebrow": "Quick Install",
      "dl.pickTitle": "Select your operating system",
      "dl.tabSource": "From Source",
      "dl.szCli": "Parser, static E0301 checker, C99/AVX2 native compiler, VM, LSP, formatter, and package manager.",
      "dl.szRt": "Standalone bytecode bundle host with SQLite, HTTP keep-alive + TLS, MCP, and vector math.",
      "dl.szSlim": "Built with --no-default-features for compact CLI distribution (69.2% smaller than full CLI).",
      "dl.matEyebrow": "Release Artifacts",
      "dl.matTitle": "v0.4.1 Release Matrix & SHA-256 Checksums",
      "dl.colAsset": "Asset",
      "dl.colTarget": "Target / Format",
      "dl.colSize": "Size",
      "dl.edEyebrow": "Editor & LSP Integration",
      "dl.edTitle": "Configure mora lsp across 8 editors"
    },
    id: {
      "dl.eyebrow": "Unduh / v0.4.1",
      "dl.title": "Pasang Mora v0.4.1",
      "dl.lead": "Arsip statis siap pakai, paket Debian & Arch, installer Windows, Homebrew tap, checksum SHA-256 penuh, dan panduan LSP untuk 8 editor.",
      "dl.pickEyebrow": "Pasang Cepat",
      "dl.pickTitle": "Pilih sistem operasi Anda",
      "dl.tabSource": "Dari Sumber",
      "dl.szCli": "Parser, pemeriksa E0301 statis, kompilator native C99/AVX2, VM, LSP, pemformat, dan pengelola paket.",
      "dl.szRt": "Host bundel bytecode mandiri dengan SQLite, HTTP keep-alive + TLS, MCP, dan operasi vektor.",
      "dl.szSlim": "Dikompilasi dengan --no-default-features untuk distribusi CLI ringkas (69.2% lebih kecil).",
      "dl.matEyebrow": "Artefak Rilis",
      "dl.matTitle": "Matriks Rilis v0.4.1 & Checksum SHA-256",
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
      noteEn: "Run in PowerShell to install automatically, or download mora-0.4.1-setup-x86_64.exe / mora-0.4.1-x86_64-pc-windows-msvc.zip from the table below.",
      noteId: "Jalankan di PowerShell untuk pemasangan otomatis, atau unduh mora-0.4.1-setup-x86_64.exe / mora-0.4.1-x86_64-pc-windows-msvc.zip dari tabel di bawah."
    },
    source: {
      cmd: "git clone https://github.com/MuaraAI/Mora.git && cd Mora && cargo build --release",
      noteEn: "Requires Rust toolchain and a C99 compiler (gcc/clang/cl) for --native AOT targets. Build slim runtime with: cargo build --release --no-default-features -p mora-rt.",
      noteId: "Memerlukan toolchain Rust dan kompilator C99 (gcc/clang/cl) untuk target --native AOT. Runtime ramping: cargo build --release --no-default-features -p mora-rt."
    }
  };

  var ASSETS = [
    ["mora-0.4.1-x86_64-unknown-linux-gnu.tar.gz", "Linux x86_64 (tar.gz)", "5.38 MiB", "4449e040c19793a1fe7e23ace35d67e8b1fdb19929cc54a029629e79d038660e"],
    ["mora-0.4.1-aarch64-unknown-linux-gnu.tar.gz", "Linux AArch64 (tar.gz)", "5.22 MiB", "6320e84c5cbc32d6431e99afdd207b7565439ee2648ea2f3cdeca9ca3b96ab76"],
    ["mora-0.4.1-aarch64-apple-darwin.tar.gz", "macOS Apple Silicon (tar.gz)", "4.78 MiB", "ec2230c3885e3a62303ace26366f448b7e3247b5999dbe5990a5e43c43e8e2a2"],
    ["mora-0.4.1-x86_64-apple-darwin.tar.gz", "macOS Intel x86_64 (tar.gz)", "5.06 MiB", "172da5ad623106b50a29999725275b8d5f601632ea28ba844ad2cc86035a3169"],
    ["mora-0.4.1-setup-x86_64.exe", "Windows x86_64 Installer", "3.85 MiB", "fb068c4e8a5e3395b35158fbba4c8fa281536adda466f3a3b60d0153dc31c372"],
    ["mora-0.4.1-x86_64-pc-windows-msvc.zip", "Windows x86_64 Portable (zip)", "5.07 MiB", "5981da000dd3bbae43dc05d6d326b68e2745bcec43cc1e69031745a6ff2e4f01"],
    ["mora_0.4.1_amd64.deb", "Debian / Ubuntu amd64 (.deb)", "2.21 MiB", "ba5fc031709a99532a1bf145d527dbeaa2eaa7fc3628d040c61c140850579617"],
    ["mora_0.4.1_arm64.deb", "Debian / Ubuntu arm64 (.deb)", "2.18 MiB", "6d767529450713433509f01170d214cfb97657e9fcccf262685b39ce586edaa5"],
    ["mora-0.4.1-1-x86_64.pkg.tar.zst", "Arch Linux x86_64 (.pkg.tar.zst)", "2.19 MiB", "e95e445bff2f46d01e9c9f678ccb476c7b2f2c5b93f626dadadee015868689dd"],
    ["mora-0.4.1-1-aarch64.pkg.tar.zst", "Arch Linux AArch64 (.pkg.tar.zst)", "2.17 MiB", "d663f545de7ad83c9212b7983af80e5e351826145766c4e2174c7162a6034185"],
    ["mora-lang-0.4.1.vsix", "VS Code / Cursor Extension (.vsix)", "20.16 KiB", "c473d2828c1b9f7dba62a0173bdf37fb648654fda194489445c9cf7f2c8a0e7d"]
  ];

  var EDITORS = {
    vscode: {
      title: "VS Code / Cursor (mora-lang-0.4.1.vsix)",
      code: "code --install-extension mora-lang-0.4.1.vsix\n# Includes .mr TextMate grammar, snippets, and auto-launches `mora lsp`"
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
