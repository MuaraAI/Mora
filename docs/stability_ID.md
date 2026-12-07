# Jaminan Stabilitas Bahasa Mora (`v0.5+` -> `v1.0.0`)

> Bahasa: [English](stability.md) | **Bahasa Indonesia**

Sintaks inti bahasa Mora berstatus **frozen (dibekukan)** mulai dari `v0.5+` hingga `v1.0.0`. Developer dapat langsung memakai Mora hari ini untuk backend produksi, tool CLI, AI agent, MCP server, dan komputasi tensor tanpa khawatir kode rusak saat upgrade versi minor.

---

## 1. Sintaks & Semantik Inti yang Dibekukan

Konstruk bahasa berikut sudah dikunci dan tidak akan mengalami *breaking change* sebelum maupun saat `v1.0.0`:

- **Binding & Fungsi:** `fn`, `let`, `var`, anotasi tipe parameter/return, dan scoping blok.
- **Data & Tipe Sum:** `schema`, `enum`, `Option[T]`, `Result[T, E]`, `match` exhaustive, serta propagasi error `?`.
- **Abstraksi:** `trait`, `impl Trait for Type`, `impl Type` (`self`, `var self`, `Self`), serta generik `[T]` dan `[T: Trait]`.
- **Alur Kontrol & Keamanan Resource:** `if`/`else`, `for`/`in`, `while`, `break`, `continue`, `return`, dan LIFO `defer`.
- **Sistem, FFI & Tensor:** `Bytes` (CoW), `Ptr`, `extern fn`, dimensi tensor simbolik `f32[N, M]` / `?N`, operator matmul `@`, serta konkurensi terstruktur (`spawn`/`join`, `chan[T]`, `select`).

Program `.mr` yang ditulis untuk Mora `v0.5` dan `v0.6` akan tetap terkompilasi dan berjalan hingga `v1.0.0` tanpa perlu menulis ulang sintaks.

---

## 2. Perubahan yang Diizinkan Sebelum `v1.0.0`

Seluruh pengembangan sebelum `v1.0.0` wajib bersifat **aditif atau internal**:

1. **Penambahan Aditif Stdlib & `packages/*`:** Fungsi, tipe, dan paket modular baru boleh ditambahkan; signature yang sudah dirilis tidak boleh dihapus atau diubah secara tidak kompatibel.
2. **Peningkatan Internal Kompiler & Backend:** Backend native langsung (ELF, Mach-O, PE64, WASM), pass optimizer SSA (`mora-opt`), kernel GPU, serta peningkatan performa `morac` harus transparan bagi kode `.mr` yang sudah valid.
3. **Ergonomi Sintaks Aditif:** Kemudahan sintaks opsional (seperti inferensi argumen tipe generik atau `if`-expression) hanya boleh ditambahkan jika seluruh program `.mr` sebelumnya tetap 100% valid.

---

## 3. Kebijakan Paket Modular `packages/*` (`0.x`)

Paket di `packages/*` (`mora-mcp`, `mora-cli`, `mora-http`, `mora-workflow`, `mora-media`, `mora-redis`, `mora-postgres`, `mora-html`, `mora-onnxruntime`) mengutamakan perubahan aditif. Jika perubahan memecah kompatibilitas sebelum `1.0.0` benar-benar tak terhindarkan, wajib didahului *deprecation notice* minimal satu rilis minor sebelumnya.

---

## 4. Kontrak Backward-Compatibility di CI

Suite kompatibilitas self-hosting (`compiler/tests/v05_core_parity.mr`, `compiler/tests/v06_*.mr`, dan `packages/*/tests/*.mr`) menjadi gerbang kompatibilitas permanen di `morac Self-Hosting CI`. Setiap PR ke `main` wajib meluluskan seluruh tes kompatibilitas yang ada tanpa melonggarkan asersi.
