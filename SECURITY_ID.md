# Kebijakan Keamanan (Security Policy)

> Bahasa: [English](SECURITY.md) | **Bahasa Indonesia**

## Versi yang Didukung

Hanya cabang rilis saat ini yang mendapatkan pembaruan keamanan:

| Versi | Didukung |
| --- | --- |
| `0.1.x` | Ya |

---

## Melaporkan Celah Keamanan

**Harap jangan melaporkan kerentanan keamanan melalui GitHub Issues atau Discussions publik.**

Laporkan temuan keamanan secara privat lewat **GitHub Private Vulnerability Reporting / Security Advisories** atau email resmi tim:

- Kirim lewat GitHub Advisories: [https://github.com/MuaraAI/Mora/security/advisories/new](https://github.com/MuaraAI/Mora/security/advisories/new)
- Kontak keamanan langsung: **[admin@muaraai.com](mailto:admin@muaraai.com)**

Saat mengirim laporan, sertakan detail berikut:
1. Versi Mora / hash commit, sistem operasi, serta arsitektur CPU.
2. Mode eksekusi terkait (`mora check`, `mora run`, `mora build`, `--vm`, `--native`, `--shared`, atau `mora lsp`).
3. Reproduksi minimal program `.mr` atau input rusak (misal file GGUF, JSON, request HTTP, payload LSP).
4. Dampak yang diamati (korupsi memori, panic, akses file/perintah tak sah, atau kebocoran secret).

Tim akan menanggapi advisory privat secara tepat waktu dan berkoordinasi sebelum publikasi perbaikan.

---

## Cakupan Keamanan Mora

Laporan keamanan sangat diprioritaskan pada area berikut:

- **Native C99 Codegen & Parser GGUF (`--native`, `--shared`, `gguf.*`):** Keamanan memori, integer overflow, pembacaan di luar batas, serta parsing file model `.gguf` tak tepercaya ([`src/gguf.rs`](src/gguf.rs), [`src/codegen_native.rs`](src/codegen_native.rs)).
- **Client/Server HTTP & Secret LLM (`http.*`, `llm.*`, `--trace`):** Framing HTTP/1.1, fallback TLS, parsing request di `http.serve`, serta jaminan redaksi `MORA_LLM_API_KEY` (`***`) di trace maupun diagnostik error ([`src/runtime.rs`](src/runtime.rs), [`src/interpreter.rs`](src/interpreter.rs)).
- **Isolasi Python Bridge (`py.eval`, `py.call`):** Serialisasi batas worker dan validasi output ketat ([`src/py_bridge.rs`](src/py_bridge.rs)).
- **Server LSP (`mora lsp`):** Batas ukuran payload (`MAX_CONTENT_LENGTH`) serta resolusi path modul `import` di [`src/lsp.rs`](src/lsp.rs) dan [`src/module_loader.rs`](src/module_loader.rs).

---

## Kebersihan Kredensial Pengguna

- Jangan pernah menaruh `MORA_LLM_API_KEY` atau token di dalam file sumber `.mr` maupun melakukan commit file `.env`.
- Gunakan [`examples/.env.example`](examples/.env.example) sebagai templat aman dan simpan kredensial hanya pada environment variable atau file `.env` yang ter-ignore.
- Gunakan flag `--trace` daripada `print` manual saat men-debug request LLM agar Mora otomatis menyensor API key.
