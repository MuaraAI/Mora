/* Mora Language Portal - Shared Navigation, Theme, Bilingual i18n, and Helpers */

(function () {
  "use strict";

  var BASE_DICT = {
    en: {
      "nav.home": "Home",
      "nav.docs": "Learn",
      "nav.stdlib": "Stdlib",
      "nav.benchmarks": "Benchmarks",
      "nav.download": "Download",
      "nav.github": "GitHub",
      "nav.menu": "Menu",
      "common.copy": "Copy",
      "common.copied": "Copied",
      "common.copyError": "Copy failed: select text manually",
      "common.reset": "Reset filter",
      "footer.tagline": "A statically typed programming language for native compute, AI agents, and MCP servers.",
      "footer.colLang": "Language",
      "footer.colTools": "Resources",
      "footer.colProject": "Project",
      "footer.release": "v0.6.2 Release",
      "footer.checksums": "SHA-256 Checksums",
      "footer.license": "Apache-2.0 License",
      "footer.copyright": "MuaraAI / Mora contributors. Apache-2.0 open source.",
      "notFound.eyebrow": "HTTP 404 / NOT_FOUND",
      "notFound.title": "Page not found.",
      "notFound.lead": "The requested URL does not match any document or installer route in Mora v0.6.2.",
      "notFound.diagHint": "Use one of the canonical routes below to continue:",
      "notFound.ctaHome": "Back to Home",
      "notFound.ctaDocs": "Open Docs",
      "notFound.routesEyebrow": "Portal Index",
      "notFound.routesTitle": "Canonical routes on mora.muaraai.com",
      "notFound.r1Desc": "Overview, interactive .mr workbench, and release highlights.",
      "notFound.r2Desc": "Language syntax, impl methods, tensor shapes (E0301), agents, and Native AOT.",
      "notFound.r3Desc": "Searchable built-in modules: tensor, autograd, gguf, agent, mcp, sqlite, http.",
      "notFound.r4Desc": "Installers, v0.6.2 binary sizes, SHA-256 checksums, and 8 editor LSP configs."
    },
    id: {
      "nav.home": "Beranda",
      "nav.docs": "Dokumentasi",
      "nav.stdlib": "Pustaka",
      "nav.benchmarks": "Tolok Ukur",
      "nav.download": "Unduh",
      "nav.github": "GitHub",
      "nav.menu": "Menu",
      "common.copy": "Salin",
      "common.copied": "Tersalin",
      "common.copyError": "Gagal menyalin: blok teks secara manual",
      "common.reset": "Reset filter",
      "footer.tagline": "Bahasa pemrograman berpengetikan statis untuk komputasi native, agen AI, dan server MCP.",
      "footer.colLang": "Bahasa",
      "footer.colTools": "Sumber Daya",
      "footer.colProject": "Proyek",
      "footer.release": "Rilis v0.6.2",
      "footer.checksums": "Checksum SHA-256",
      "footer.license": "Lisensi Apache-2.0",
      "footer.copyright": "MuaraAI / kontributor Mora. Sumber terbuka Apache-2.0.",
      "notFound.eyebrow": "HTTP 404 / TIDAK DITEMUKAN",
      "notFound.title": "Halaman tidak ditemukan.",
      "notFound.lead": "URL yang diminta tidak cocok dengan dokumen atau rute installer mana pun di Mora v0.6.2.",
      "notFound.diagHint": "Gunakan salah satu rute kanonik di bawah untuk melanjutkan:",
      "notFound.ctaHome": "Kembali ke Beranda",
      "notFound.ctaDocs": "Buka Dokumentasi",
      "notFound.routesEyebrow": "Indeks Portal",
      "notFound.routesTitle": "Rute kanonik di mora.muaraai.com",
      "notFound.r1Desc": "Ringkasan bahasa, workbench .mr interaktif, dan sorotan rilis.",
      "notFound.r2Desc": "Sintaks, metode impl, dimensi tensor (E0301), agen, dan Native AOT.",
      "notFound.r3Desc": "Pustaka standar bawaan: tensor, autograd, gguf, agent, mcp, sqlite, http.",
      "notFound.r4Desc": "Installer, ukuran biner v0.6.2, checksum SHA-256, dan panduan LSP 8 editor."
    }
  };

  var dict = {
    en: Object.assign({}, BASE_DICT.en),
    id: Object.assign({}, BASE_DICT.id)
  };
  var langCallbacks = [];
  var currentTheme = "dark";
  var currentLang = "en";

  function safeStorageGet(key) {
    try {
      return window.localStorage ? window.localStorage.getItem(key) : null;
    } catch (_err) {
      return null;
    }
  }

  function safeStorageSet(key, value) {
    try {
      if (window.localStorage) {
        window.localStorage.setItem(key, value);
      }
    } catch (_err) {
      // Ignore restricted storage contexts
    }
  }

  function t(key) {
    var langMap = dict[currentLang] || dict.en;
    if (Object.prototype.hasOwnProperty.call(langMap, key)) {
      return langMap[key];
    }
    if (Object.prototype.hasOwnProperty.call(dict.en, key)) {
      return dict.en[key];
    }
    return key;
  }

  function applyTheme(theme) {
    currentTheme = theme === "light" ? "light" : "dark";
    document.documentElement.setAttribute("data-theme", currentTheme);
    safeStorageSet("mora-theme", currentTheme);
    var toggle = document.getElementById("theme-toggle");
    if (toggle) {
      toggle.textContent = currentTheme === "dark" ? "Light" : "Dark";
      toggle.setAttribute(
        "aria-label",
        currentTheme === "dark" ? "Switch to light theme" : "Switch to dark theme"
      );
    }
  }

  function translateDOM() {
    document.documentElement.setAttribute("lang", currentLang);
    var nodes = document.querySelectorAll("[data-i18n]");
    for (var i = 0; i < nodes.length; i++) {
      var el = nodes[i];
      var key = el.getAttribute("data-i18n");
      var text = t(key);
      if (text !== key) {
        el.textContent = text;
      }
    }
    var phNodes = document.querySelectorAll("[data-i18n-placeholder]");
    for (var j = 0; j < phNodes.length; j++) {
      var inp = phNodes[j];
      var pkey = inp.getAttribute("data-i18n-placeholder");
      var ptext = t(pkey);
      if (ptext !== pkey) {
        inp.setAttribute("placeholder", ptext);
      }
    }
    var langBtn = document.getElementById("lang-toggle");
    if (langBtn) {
      langBtn.textContent = currentLang === "en" ? "ID" : "EN";
      langBtn.setAttribute(
        "aria-label",
        currentLang === "en" ? "Switch language to Indonesian" : "Ganti bahasa ke Inggris"
      );
    }
  }

  function applyLang(lang) {
    currentLang = lang === "id" ? "id" : "en";
    safeStorageSet("mora-lang", currentLang);
    translateDOM();
    for (var i = 0; i < langCallbacks.length; i++) {
      try {
        langCallbacks[i](currentLang);
      } catch (_err) {
        // Keep other listeners running
      }
    }
  }

  function escapeHtml(str) {
    return str
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  var KW_RE = /^(fn|let|mut|struct|impl|enum|trait|type|if|else|for|in|while|match|return|use|pub|test|agent|tool|spawn|select|true|false)$/;
  var TYPE_RE = /^(i8|i16|i32|i64|u8|u16|u32|u64|f16|f32|f64|bool|str|unit|Tensor|Vec|Map|Option|Result|Agent|Self)$/;

  function highlightMora(line) {
    var text = String(line || "");
    var cmtIdx = text.indexOf("//");
    var codePart = cmtIdx >= 0 ? text.slice(0, cmtIdx) : text;
    var cmtPart = cmtIdx >= 0 ? text.slice(cmtIdx) : "";

    var out = "";
    var i = 0;
    while (i < codePart.length) {
      var ch = codePart[i];
      if (ch === '"') {
        var end = i + 1;
        while (end < codePart.length) {
          if (codePart[end] === "\\" && end + 1 < codePart.length) {
            end += 2;
            continue;
          }
          if (codePart[end] === '"') {
            end++;
            break;
          }
          end++;
        }
        out += '<span class="tok-dim">' + escapeHtml(codePart.slice(i, end)) + "</span>";
        i = end;
        continue;
      }
      if (ch === "@") {
        var j = i + 1;
        while (j < codePart.length && /[A-Za-z0-9_]/.test(codePart[j])) {
          j++;
        }
        out += '<span class="tok-kw">' + escapeHtml(codePart.slice(i, j)) + "</span>";
        i = j;
        continue;
      }
      if (/[A-Za-z_]/.test(ch)) {
        var k = i + 1;
        while (k < codePart.length && /[A-Za-z0-9_]/.test(codePart[k])) {
          k++;
        }
        var word = codePart.slice(i, k);
        if (KW_RE.test(word)) {
          out += '<span class="tok-kw">' + escapeHtml(word) + "</span>";
        } else if (TYPE_RE.test(word)) {
          out += '<span class="tok-dim">' + escapeHtml(word) + "</span>";
        } else {
          out += escapeHtml(word);
        }
        i = k;
        continue;
      }
      if (/[0-9]/.test(ch)) {
        var m = i + 1;
        while (m < codePart.length && /[0-9._]/.test(codePart[m])) {
          m++;
        }
        out += '<span class="tok-dim">' + escapeHtml(codePart.slice(i, m)) + "</span>";
        i = m;
        continue;
      }
      if (/[=<>!+\-*/:&|]/.test(ch)) {
        out += '<span class="tok-op">' + escapeHtml(ch) + "</span>";
        i++;
        continue;
      }
      out += escapeHtml(ch);
      i++;
    }
    if (cmtPart) {
      out += '<span class="tok-cmt">' + escapeHtml(cmtPart) + "</span>";
    }
    return out;
  }

  function wireTablist(selector, attrName, onSelect) {
    var lists = document.querySelectorAll(selector);
    for (var l = 0; l < lists.length; l++) {
      (function (tablist) {
        var tabs = Array.prototype.slice.call(
          tablist.querySelectorAll('[role="tab"], [' + attrName + "]")
        );
        function activate(tab, moveFocus) {
          var val = tab.getAttribute(attrName);
          for (var i = 0; i < tabs.length; i++) {
            var isSelected = tabs[i] === tab;
            tabs[i].setAttribute("aria-selected", isSelected ? "true" : "false");
            if (tabs[i].hasAttribute("tabindex")) {
              tabs[i].setAttribute("tabindex", isSelected ? "0" : "-1");
            }
          }
          if (moveFocus && typeof tab.focus === "function") {
            tab.focus();
          }
          if (typeof onSelect === "function") {
            onSelect(val, tab, tablist);
          }
        }

        for (var i = 0; i < tabs.length; i++) {
          (function (idx, tab) {
            tab.addEventListener("click", function () {
              activate(tab, false);
            });
            tab.addEventListener("keydown", function (ev) {
              var nextIdx = -1;
              if (ev.key === "ArrowRight") {
                nextIdx = (idx + 1) % tabs.length;
              } else if (ev.key === "ArrowLeft") {
                nextIdx = (idx - 1 + tabs.length) % tabs.length;
              } else if (ev.key === "Home") {
                nextIdx = 0;
              } else if (ev.key === "End") {
                nextIdx = tabs.length - 1;
              }
              if (nextIdx >= 0) {
                ev.preventDefault();
                activate(tabs[nextIdx], true);
              }
            });
          })(i, tabs[i]);
        }
      })(lists[l]);
    }
  }

  function wireCopyButtons() {
    var btns = document.querySelectorAll(".copy-btn");
    for (var i = 0; i < btns.length; i++) {
      (function (btn) {
        btn.addEventListener("click", function () {
          var targetId = btn.getAttribute("data-copy-target");
          var text = btn.getAttribute("data-copy-text") || "";
          if (targetId) {
            var srcEl = document.getElementById(targetId);
            if (srcEl) {
              text = srcEl.textContent || "";
            }
          }
          var statusId = btn.getAttribute("data-status-target");
          var statusEl = statusId ? document.getElementById(statusId) : null;

          function setCopied() {
            var orig = btn.getAttribute("data-orig-label") || btn.textContent;
            btn.setAttribute("data-orig-label", orig);
            btn.textContent = t("common.copied");
            if (statusEl) {
              statusEl.removeAttribute("data-error");
              statusEl.textContent = t("common.copied");
            }
            window.setTimeout(function () {
              btn.textContent = t("common.copy");
              if (statusEl) {
                statusEl.textContent = "";
              }
            }, 1800);
          }

          function setFailed() {
            if (statusEl) {
              statusEl.setAttribute("data-error", "true");
              statusEl.textContent = t("common.copyError");
            }
          }

          if (navigator.clipboard && typeof navigator.clipboard.writeText === "function") {
            navigator.clipboard.writeText(text.trim()).then(setCopied, setFailed);
          } else {
            setFailed();
          }
        });
      })(btns[i]);
    }
  }

  function wireMobileMenu() {
    var toggle = document.getElementById("menu-toggle");
    var drawer = document.getElementById("mobile-nav");
    if (!toggle || !drawer) {
      return;
    }

    function closeDrawer(returnFocus) {
      drawer.setAttribute("hidden", "");
      toggle.setAttribute("aria-expanded", "false");
      if (returnFocus && typeof toggle.focus === "function") {
        toggle.focus();
      }
    }

    toggle.addEventListener("click", function () {
      var isHidden = drawer.hasAttribute("hidden");
      if (isHidden) {
        drawer.removeAttribute("hidden");
        toggle.setAttribute("aria-expanded", "true");
      } else {
        closeDrawer(false);
      }
    });

    document.addEventListener("keydown", function (ev) {
      if (ev.key === "Escape" && !drawer.hasAttribute("hidden")) {
        closeDrawer(true);
      }
    });

    var links = drawer.querySelectorAll("a");
    for (var i = 0; i < links.length; i++) {
      links[i].addEventListener("click", function () {
        closeDrawer(false);
      });
    }
  }

  function init() {
    var savedTheme = safeStorageGet("mora-theme");
    applyTheme(savedTheme || "dark");

    var savedLang = safeStorageGet("mora-lang");
    applyLang(savedLang || "en");

    var themeBtn = document.getElementById("theme-toggle");
    if (themeBtn) {
      themeBtn.addEventListener("click", function () {
        applyTheme(currentTheme === "dark" ? "light" : "dark");
      });
    }

    var langBtn = document.getElementById("lang-toggle");
    if (langBtn) {
      langBtn.addEventListener("click", function () {
        applyLang(currentLang === "en" ? "id" : "en");
      });
    }

    wireMobileMenu();
    wireCopyButtons();
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", init);
  } else {
    init();
  }

  window.MoraSite = {
    getLang: function () {
      return currentLang;
    },
    getTheme: function () {
      return currentTheme;
    },
    t: t,
    registerI18n: function (pageDict) {
      if (pageDict && pageDict.en) {
        Object.assign(dict.en, pageDict.en);
      }
      if (pageDict && pageDict.id) {
        Object.assign(dict.id, pageDict.id);
      }
      translateDOM();
    },
    onLangChange: function (fn) {
      if (typeof fn === "function") {
        langCallbacks.push(fn);
      }
    },
    wireTablist: wireTablist,
    highlightMora: highlightMora
  };
})();
