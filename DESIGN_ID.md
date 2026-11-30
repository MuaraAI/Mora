<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/mora-wordmark-dark.svg" />
    <source media="(prefers-color-scheme: light)" srcset="assets/brand/mora-wordmark-light.svg" />
    <img src="assets/brand/mora-wordmark-light.svg" alt="Mora Wordmark" height="36" />
  </picture>
</p>

# Mora (`*.mr`) Brand & Visual Design System

> Bahasa: [English](DESIGN.md) | **Bahasa Indonesia**

Dokumen ini mengunci identitas visual **Mora**: **Graphite & Vermilion** bergaya Swiss-Industrial yang presisi, hangat secara karakter, dan bersih dari pola dekoratif AI generik. Seluruh aset vektor, tema editor/LSP, CLI diagnostik, serta halaman dokumentasi mengacu langsung ke token dan aturan di bawah.

---

## 1. Identitas & Positioning (Brand DNA)

**Mora** adalah bahasa pemrograman AI-first dari **MuaraAI** yang menggabungkan verifikasi dimensi tensor sejak compile time dengan primitif AI agent dan kompilasi native C99.

- **Identitas terpisah yang disengaja:** Berbeda dari produk web MuaraAI lainnya, Mora adalah *bahasa pemrograman dan compiler*. Ia berdiri dengan karakter netral karbon gelap (**Graphite**) dan satu aksen tegas merah-jingga (**Vermilion**) agar tetap netral, keras, dan mudah dikenali di terminal, editor kode, serta repositori open source.
- **Makna bentuk (*Confluence Ribbon*):** Dua pita lengkung mengalir bertemu di titik tengah (**muara**) menjadi huruf `M` yang menyilang rapi: menggabungkan alur **Native Tensor Compute** dan **AI Agent Workflow** dalam satu bentuk kontinyu.
- **Tata kelola merek:** Nama **Mora**, **MuaraAI**, ekstensi `.mr`, dan seluruh logo resmi mengikuti [TRADEMARK.md](TRADEMARK.md).

---

## 2. Filter Anti-Slop (Keputusan Desain Wajib)

Sistem desain Mora secara sadar menolak pola visual default yang sering muncul pada antarmuka hasil AI:

1. **Maksimal 1 aksen aktif:** Dasar netral karbon/alabaster + **1** warna aksen Vermilion (`#E5481F` / `#F2643D` di gelap, `#BD3510` di terang). Tidak memakai palet pelangi biru-cyan-ungu-kuning.
2. **Nol latar belakang berpola tempelan:** Dilarang menaruh grid blueprint, titik-titik grafis, atau bola cahaya (*radial glow orb*) di belakang banner maupun hero.
3. **Nol krom UI palsu:** Banner atau preview kode tidak memakai titik lampu lalu lintas macOS (merah-kuning-hijau), tidak memakai *glassmorphism* (`backdrop-filter`), dan tidak menumpuk deretan kotak pil dekoratif.
4. **Satu momen berani:** Keberanian visual hadir pada kurva **Flowing Ribbon `M`** dan percikan tunggal **Vermilion** pada aksen utama (`@` matmul / CTA), bukan menyebar warna di mana-mana.

---

## 3. Blueprint Logo: Flowing Geometric Ribbon `M`

### Konstruksi Matematis (`viewBox="0 0 64 64"`)

Logo dibentuk dari dua pita seragam bertangen **G1-kontinu** (transisi garis lurus ke busur lingkaran konsentris tanpa patahan):

- **Lebar pita seragam:** `8.50` unit di seluruh kaki vertikal, lengkung bahu atas, hingga lengan diagonal.
- **Radius lengkung bahu (G1 tangent):** konsentris `R_out = 10.30` dan `R_in = 1.80`, berpusat di `(15.30, 19.30)` (kiri) dan `(48.70, 19.30)` (kanan).
- **Kemiringan pertemuan:** lengan kiri dan kanan menukik pada sudut `66.0°` menuju sumbu pusat `x = 32`, dengan puncak pertemuan atas `y = 31.49` dan ujung lembah bawah `y = 52.38` (hampir sejajar garis dasar kaki `y = 55.00`).
- **Celah *Confluence Weave*:** Pita Kanan (**Vermilion**) berjalan menerus melintasi pusat, sementara Pita Kiri (**Stream**) berhenti sejajar dengan celah paralel konstan **`3.20` unit** sebelum tepi Pita Kanan. Celah ini memberi kedalaman optik murni tanpa gradien maupun bayangan.

### Tujuh Varian Resmi (`assets/brand/`)

| Preview | File | Warna | Kegunaan |
| --- | --- | --- | --- |
| <img src="assets/brand/mora-mark.svg" alt="mora-mark" height="36" /> | [`mora-mark.svg`](assets/brand/mora-mark.svg) | Vermilion tunggal `#E5481F` | Ikon utama netral yang tajam baik di latar gelap maupun terang. |
| <img src="assets/brand/mora-mark-mono-light.svg" alt="mora-mark-mono-light" height="36" /> | [`mora-mark-mono-light.svg`](assets/brand/mora-mark-mono-light.svg) | Chalk `#F2F0EC` | Watermark dan stempel di atas latar gelap/fotografi. |
| <img src="assets/brand/mora-mark-mono-dark.svg" alt="mora-mark-mono-dark" height="36" /> | [`mora-mark-mono-dark.svg`](assets/brand/mora-mark-mono-dark.svg) | Graphite `#121417` | Dokumen cetak, stempel hitam-putih, dan docs terang. |
| <img src="assets/brand/mora-file-icon.svg" alt="mora-file-icon" height="36" /> | [`mora-file-icon.svg`](assets/brand/mora-file-icon.svg) | Lencana `#16191D` (`1px` `#2A2F37`) + pita `#F2F0EC` & `#E5481F` | Ikon file `.mr` untuk VS Code, Neovim, dan web explorer. |
| <img src="assets/brand/mora-wordmark-dark.svg" alt="mora-wordmark-dark" height="28" /> | [`mora-wordmark-dark.svg`](assets/brand/mora-wordmark-dark.svg) | Dua-warna `#F2F0EC` + `#E5481F` + teks `mora` | Header docs gelap dan README dark theme. |
| <img src="assets/brand/mora-wordmark-light.svg" alt="mora-wordmark-light" height="28" /> | [`mora-wordmark-light.svg`](assets/brand/mora-wordmark-light.svg) | Dua-warna `#121417` + `#BD3510` + teks `mora` | Header docs terang dan materi presentasi. |
| <img src="assets/brand/mora-banner.svg" alt="mora-banner" width="180" /> | [`mora-banner.svg`](assets/brand/mora-banner.svg) | `1280x320` solid matte `#0E1012` + rule vertikal `#2A2F37` | Banner utama [README_ID.md](README_ID.md) tanpa grid atau mock window. |

- **Clear space minimum:** Jarak kosong sekeliling mark minimal `25%` dari tinggi mark (`16` unit untuk `viewBox 64`).
- **Ukuran minimum:** `16x16px` untuk `mora-mark` & `mora-file-icon`; lebar minimal `120px` untuk `wordmark`.

---

## 4. Sistem Warna & Token CSS (`Graphite & Vermilion`)

Seluruh nilai rasio kontras di bawah diukur langsung memakai formula luminansi relatif **WCAG 2.1**.

### A. Dark Mode Tokens (Default Developer Surface)

| Token CSS | HEX | Peran | Kontras Terukur (WCAG 2.1) |
| --- | --- | --- | --- |
| `--mora-bg-canvas` | `#0E1012` | Latar kanvas Graphite Carbon | Base |
| `--mora-bg-surface` | `#16191D` | Panel kode, sidebar, permukaan utama | Base |
| `--mora-bg-elevated` | `#1F2329` | Baris aktif, hover state, popover | Base |
| `--mora-border-subtle` | `#2A2F37` | Garis pemisah tipis `1px` | `1.36:1` vs `#16191D` |
| `--mora-text-primary` | `#F2F0EC` | Teks utama, kode, pita kiri logo | `16.75:1` vs canvas / `15.49:1` vs surface (AAA) |
| `--mora-text-secondary` | `#A1A7B0` | Paragraf penjelas & subjudul | `7.87:1` vs canvas / `7.28:1` vs surface (AAA) |
| `--mora-text-muted` | `#848B96` | Nomor baris, komentar, metadata | `5.55:1` vs canvas / `5.13:1` vs surface (AA+) |
| `--mora-accent-primary` | `#E5481F` | Vermilion Signal: mark logo, operator `@`, CTA `#0E1012` | `4.79:1` vs `#0E1012` (AA) |
| `--mora-accent-text` | `#F2643D` | Tautan & teks aksen kecil di atas panel gelap | `6.05:1` vs canvas / `5.60:1` vs surface (AA+) |
| `--mora-code-dim` | `#E2B97F` | Warm Sand untuk anotasi dimensi tensor `[B, D]` / `?N` | `10.42:1` vs canvas / `9.64:1` vs surface (AAA) |
| `--mora-status-ok` | `#4ADE80` | Status lulus (`mora check` OK) | `10.94:1` vs canvas / `10.12:1` vs surface (AAA) |
| `--mora-status-error` | `#F87171` | Pesan error `E01xx`–`E05xx` | `6.89:1` vs canvas / `6.37:1` vs surface (AA+) |

### B. Light Mode Tokens (Alabaster Paper)

| Token CSS | HEX | Peran | Kontras Terukur (WCAG 2.1) |
| --- | --- | --- | --- |
| `--mora-bg-canvas` | `#F7F6F3` | Kanvas terang Alabaster hangat | Base |
| `--mora-bg-surface` | `#FFFFFF` | Permukaan panel & tabel bersih | Base |
| `--mora-bg-elevated` | `#ECEAE4` | Sorotan kode & baris alternatif | Base |
| `--mora-border-subtle` | `#DAD7CF` | Garis pemisah tipis `1px` | `1.42:1` vs `#FFFFFF` |
| `--mora-text-primary` | `#121417` | Tinta Graphite utama | `17.07:1` vs canvas / `18.45:1` vs `#FFFFFF` (AAA) |
| `--mora-text-secondary` | `#434952` | Teks sekunder dokumentasi | `8.40:1` vs canvas / `9.08:1` vs `#FFFFFF` (AAA) |
| `--mora-text-muted` | `#5F6670` | Komentar kode & caption | `5.37:1` vs canvas / `5.80:1` vs `#FFFFFF` (AA) |
| `--mora-accent-primary` | `#BD3510` | Vermilion Deep: mark light, tautan, tombol (`#FFFFFF` teks) | `5.28:1` vs canvas / `5.71:1` vs `#FFFFFF` (AA) |
| `--mora-accent-text` | `#BD3510` | Aksen teks & CTA di mode terang | `4.74:1` vs `#ECEAE4` (AA) |
| `--mora-code-dim` | `#924D0D` | Amber-earth untuk dimensi tensor `[B, D]` di mode terang | `5.91:1` vs canvas / `6.38:1` vs `#FFFFFF` (AA+) |
| `--mora-status-ok` | `#166534` | Status lulus (`mora check` OK) | `6.60:1` vs canvas / `7.13:1` vs `#FFFFFF` (AA+) |
| `--mora-status-error` | `#B91C1C` | Pesan error `E01xx`–`E05xx` | `5.99:1` vs canvas / `6.47:1` vs `#FFFFFF` (AA+) |

### CSS Custom Properties

```css
:root {
  --mora-bg-canvas: #0E1012;
  --mora-bg-surface: #16191D;
  --mora-bg-elevated: #1F2329;
  --mora-border-subtle: #2A2F37;
  --mora-text-primary: #F2F0EC;
  --mora-text-secondary: #A1A7B0;
  --mora-text-muted: #848B96;
  --mora-accent-primary: #E5481F;
  --mora-accent-text: #F2643D;
  --mora-code-dim: #E2B97F;
  --mora-status-ok: #4ADE80;
  --mora-status-error: #F87171;
}

[data-theme="light"] {
  --mora-bg-canvas: #F7F6F3;
  --mora-bg-surface: #FFFFFF;
  --mora-bg-elevated: #ECEAE4;
  --mora-border-subtle: #DAD7CF;
  --mora-text-primary: #121417;
  --mora-text-secondary: #434952;
  --mora-text-muted: #5F6670;
  --mora-accent-primary: #BD3510;
  --mora-accent-text: #BD3510;
  --mora-code-dim: #924D0D;
  --mora-status-ok: #166534;
  --mora-status-error: #B91C1C;
}
```

---

## 5. Tipografi

- **Display & Wordmark:** `'Space Grotesk', 'Fira Sans', system-ui, sans-serif` (weight `500`, `700`; tracking `-0.03em`). Wordmark `"mora"` ditulis huruf kecil rapat agar seimbang dengan siluet melengkung huruf `M`.
- **Body Dokumentasi:** `'Inter', 'Fira Sans', system-ui, sans-serif` (weight `400`, `500`, `600`; *line-height* `1.6`; panjang baris maksimal `72ch`).
- **Kode `.mr`, Shape & Terminal:** `'JetBrains Mono', 'Adwaita Mono', monospace` (*line-height* `1.55`, aktifkan `font-variant-numeric: tabular-nums`).

---

## 6. Peta Warna Syntax & CLI (Restrained Editorial)

Highlight `.mr` dibatasi pada **4 peran visual** agar dimensi tensor dan error langsung menonjol tanpa kebisingan warna:

| Peran Syntax | Contoh | Dark HEX | Light HEX | ANSI CLI |
| --- | --- | --- | --- | --- |
| Teks & Identifier Biasa | `step`, `x`, `silu`, `llm.ask` | `#F2F0EC` | `#121417` | Default |
| Keyword & Tipe | `fn`, `let`, `var`, `f32`, `i64`, `schema` | `#A1A7B0` | `#434952` | Bold |
| Dimensi Tensor & `?N` | `[Batch, D]`, `[?N, 1536]` | `#E2B97F` | `#924D0D` | Yellow |
| Operator Matmul `@` | `@` | `#E5481F` | `#BD3510` | Red/Orange Bold |
| Komentar & Path | `// comment` | `#848B96` | `#5F6670` | Dim |
| Diagnostik Error | `error[E0301]` | `#F87171` | `#B91C1C` | Red Bold |

---

## 7. Struktur Layout & Kebersihan Aset

- **Skala spasi & radius:** Kelipatan `4px`; sudut ditahan pada `0px` (garis pemisah & tabel), `4px` (blok kode inline), dan `6px` (tombol/panel kode); dilarang `rounded-full` untuk blok fitur atau badge bersusun.
- **Pemisahan hierarki:** Gunakan jarak ruang putih (*whitespace*) dan garis hairline `1px solid var(--mora-border-subtle)`, bukan bayangan tebal.
- **Toleransi viewport:** Semua halaman docs wajib bebas overflow horizontal di lebar `360px` (`min-w-0` + `overflow-x-auto`).
- **Kebersihan copy:** Nol karakter em-dash (U+2014) di UI dan dokumen desain, serta nol emoji dekoratif.
