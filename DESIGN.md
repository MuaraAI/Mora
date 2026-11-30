<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/mora-wordmark-dark.svg" />
    <source media="(prefers-color-scheme: light)" srcset="assets/brand/mora-wordmark-light.svg" />
    <img src="assets/brand/mora-wordmark-light.svg" alt="Mora Wordmark" height="36" />
  </picture>
</p>

# Mora (`*.mr`) Brand & Visual Design System

> Language: **English** | [Bahasa Indonesia](DESIGN_ID.md)

This document locks in **Mora**'s visual identity: **Graphite & Vermilion**, executed in a Swiss-Industrial aesthetic that is precise, grounded, and free from generic AI decorative patterns. All vector assets, editor/LSP themes, CLI diagnostics, and documentation surfaces follow the tokens and rules below directly.

---

## 1. Identity & Positioning (Brand DNA)

**Mora** is an AI-first programming language by **MuaraAI** combining compile-time tensor dimension verification with structured AI agent primitives and native C99 compilation.

- **Intentional standalone identity:** Unlike MuaraAI's consumer web products, Mora is a *programming language and compiler*. It stands on a dark carbon neutral base (**Graphite**) paired with one decisive red-orange accent (**Vermilion**) so it stays unmistakable across terminals, code editors, and open-source repositories.
- **Form meaning (*Confluence Ribbon*):** Two curved ribbons converge at the center (**muara** / confluence) to form an interlocking `M`: uniting **Native Tensor Compute** and **AI Agent Workflow** into one continuous geometry.
- **Brand governance:** The **Mora** name, **MuaraAI**, `.mr` extension, and all official logos are governed by [TRADEMARK.md](TRADEMARK.md).

---

## 2. Anti-Slop Filter (Mandatory Design Decisions)

Mora's design system deliberately rejects default visual tropes common in AI-generated interfaces:

1. **Maximum 1 active accent:** Neutral carbon/alabaster base + **1** Vermilion accent (`#E5481F` / `#F2643D` on dark, `#BD3510` on light). No rainbow blue-cyan-purple-yellow gradients.
2. **Zero pasted-on background patterns:** Never place blueprint grids, dot matrices, or radial glow orbs behind banners or hero sections.
3. **Zero fake UI chrome:** Code banners and previews must not include macOS traffic-light dots, glassmorphism (`backdrop-filter`), or stacked decorative pill badges.
4. **One bold focal moment:** Visual boldness lives in the **Flowing Ribbon `M`** curves and a single flash of **Vermilion** on the primary accent (`@` matmul / primary CTA), never scattered across every element.

---

## 3. Logo Blueprint: Flowing Geometric Ribbon `M`

### Mathematical Construction (`viewBox="0 0 64 64"`)

The mark is constructed from two uniform **G1-continuous** ribbons (tangent-continuous transition from straight segments to concentric circular arcs with zero hard corners):

- **Uniform ribbon width:** `8.50` units across vertical legs, shoulder arcs, and diagonal arms.
- **Shoulder arc radii (G1 tangent):** concentric `R_out = 10.30` and `R_in = 1.80`, centered at `(15.30, 19.30)` (left) and `(48.70, 19.30)` (right).
- **Confluence slope:** left and right diagonal arms descend at `66.0°` toward the central axis `x = 32`, with an upper junction peak at `y = 31.49` and lower valley tip at `y = 52.38` (nearly flush with the leg baseline `y = 55.00`).
- **Confluence Weave gap:** The Right Ribbon (**Vermilion**) runs continuously across the center, while the Left Ribbon (**Stream**) terminates parallel with a constant **`3.20`-unit** gap ahead of the Right Ribbon's edge. This creates pure optical depth without gradients or drop shadows.

### Seven Official Variants (`assets/brand/`)

| Preview | File | Color | Usage |
| --- | --- | --- | --- |
| <img src="assets/brand/mora-mark.svg" alt="mora-mark" height="36" /> | [`mora-mark.svg`](assets/brand/mora-mark.svg) | Single Vermilion `#E5481F` | Primary sharp icon working cleanly on both dark and light surfaces. |
| <img src="assets/brand/mora-mark-mono-light.svg" alt="mora-mark-mono-light" height="36" /> | [`mora-mark-mono-light.svg`](assets/brand/mora-mark-mono-light.svg) | Chalk `#F2F0EC` | Watermarks and stamps over dark or photographic backgrounds. |
| <img src="assets/brand/mora-mark-mono-dark.svg" alt="mora-mark-mono-dark" height="36" /> | [`mora-mark-mono-dark.svg`](assets/brand/mora-mark-mono-dark.svg) | Graphite `#121417` | Print documents, monochrome stamps, and light documentation. |
| <img src="assets/brand/mora-file-icon.svg" alt="mora-file-icon" height="36" /> | [`mora-file-icon.svg`](assets/brand/mora-file-icon.svg) | `#16191D` badge (`1px` `#2A2F37`) + `#F2F0EC` & `#E5481F` ribbons | `.mr` file icon for VS Code, Neovim, and web file explorers. |
| <img src="assets/brand/mora-wordmark-dark.svg" alt="mora-wordmark-dark" height="28" /> | [`mora-wordmark-dark.svg`](assets/brand/mora-wordmark-dark.svg) | Two-tone `#F2F0EC` + `#E5481F` + `mora` text | Dark documentation headers and dark-mode READMEs. |
| <img src="assets/brand/mora-wordmark-light.svg" alt="mora-wordmark-light" height="28" /> | [`mora-wordmark-light.svg`](assets/brand/mora-wordmark-light.svg) | Two-tone `#121417` + `#BD3510` + `mora` text | Light documentation headers and presentation slides. |
| <img src="assets/brand/mora-banner.svg" alt="mora-banner" width="180" /> | [`mora-banner.svg`](assets/brand/mora-banner.svg) | `1280x320` solid matte `#0E1012` + vertical rule `#2A2F37` | Primary [README.md](README.md) banner without grids or mock window frames. |

- **Minimum clear space:** At least `25%` of mark height on all sides (`16` units in a `64` viewBox).
- **Minimum size:** `16x16px` for `mora-mark` & `mora-file-icon`; minimum `120px` width for `wordmark`.

---

## 4. Color System & CSS Tokens (`Graphite & Vermilion`)

All contrast ratios below are measured directly using the **WCAG 2.1** relative luminance formula.

### A. Dark Mode Tokens (Default Developer Surface)

| CSS Token | HEX | Role | Measured Contrast (WCAG 2.1) |
| --- | --- | --- | --- |
| `--mora-bg-canvas` | `#0E1012` | Graphite Carbon canvas background | Base |
| `--mora-bg-surface` | `#16191D` | Code panels, sidebar, primary surface | Base |
| `--mora-bg-elevated` | `#1F2329` | Active lines, hover state, popovers | Base |
| `--mora-border-subtle` | `#2A2F37` | Subtle `1px` structural hairline borders | `1.36:1` vs `#16191D` |
| `--mora-text-primary` | `#F2F0EC` | Primary prose, code, left ribbon of mark | `16.75:1` vs canvas / `15.49:1` vs surface (AAA) |
| `--mora-text-secondary` | `#A1A7B0` | Explanatory copy & subheadings | `7.87:1` vs canvas / `7.28:1` vs surface (AAA) |
| `--mora-text-muted` | `#848B96` | Line numbers, comments, metadata | `5.55:1` vs canvas / `5.13:1` vs surface (AA+) |
| `--mora-accent-primary` | `#E5481F` | Vermilion Signal: mark, `@` operator, CTA (`#0E1012` ink) | `4.79:1` vs `#0E1012` (AA) |
| `--mora-accent-text` | `#F2643D` | Links & small accent labels on dark surfaces | `6.05:1` vs canvas / `5.60:1` vs surface (AA+) |
| `--mora-code-dim` | `#E2B97F` | Warm Sand for tensor dimensions `[B, D]` / `?N` | `10.42:1` vs canvas / `9.64:1` vs surface (AAA) |
| `--mora-status-ok` | `#4ADE80` | Passing state (`mora check` OK) | `10.94:1` vs canvas / `10.12:1` vs surface (AAA) |
| `--mora-status-error` | `#F87171` | Error diagnostics `E01xx`–`E05xx` | `6.89:1` vs canvas / `6.37:1` vs surface (AA+) |

### B. Light Mode Tokens (Alabaster Paper)

| CSS Token | HEX | Role | Measured Contrast (WCAG 2.1) |
| --- | --- | --- | --- |
| `--mora-bg-canvas` | `#F7F6F3` | Warm Alabaster light canvas | Base |
| `--mora-bg-surface` | `#FFFFFF` | Clean panel & table surface | Base |
| `--mora-bg-elevated` | `#ECEAE4` | Code highlights & alternating rows | Base |
| `--mora-border-subtle` | `#DAD7CF` | Subtle `1px` structural hairline borders | `1.42:1` vs `#FFFFFF` |
| `--mora-text-primary` | `#121417` | Primary Graphite ink | `17.07:1` vs canvas / `18.45:1` vs `#FFFFFF` (AAA) |
| `--mora-text-secondary` | `#434952` | Secondary documentation prose | `8.40:1` vs canvas / `9.08:1` vs `#FFFFFF` (AAA) |
| `--mora-text-muted` | `#5F6670` | Code comments & captions | `5.37:1` vs canvas / `5.80:1` vs `#FFFFFF` (AA) |
| `--mora-accent-primary` | `#BD3510` | Vermilion Deep: light mark, links, buttons (`#FFFFFF` text) | `5.28:1` vs canvas / `5.71:1` vs `#FFFFFF` (AA) |
| `--mora-accent-text` | `#BD3510` | Accent text & CTAs in light mode | `4.74:1` vs `#ECEAE4` (AA) |
| `--mora-code-dim` | `#924D0D` | Earth-amber for tensor dims `[B, D]` in light mode | `5.91:1` vs canvas / `6.38:1` vs `#FFFFFF` (AA+) |
| `--mora-status-ok` | `#166534` | Passing state (`mora check` OK) | `6.60:1` vs canvas / `7.13:1` vs `#FFFFFF` (AA+) |
| `--mora-status-error` | `#B91C1C` | Error diagnostics `E01xx`–`E05xx` | `5.99:1` vs canvas / `6.47:1` vs `#FFFFFF` (AA+) |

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

## 5. Typography

- **Display & Wordmark:** `'Space Grotesk', 'Fira Sans', system-ui, sans-serif` (weights `500`, `700`; tracking `-0.03em`). The `"mora"` wordmark is set tight in lowercase to balance the curved `M` mark.
- **Documentation Body:** `'Inter', 'Fira Sans', system-ui, sans-serif` (weights `400`, `500`, `600`; *line-height* `1.6`; max measure `72ch`).
- **`.mr` Code, Shapes & Terminal:** `'JetBrains Mono', 'Adwaita Mono', monospace` (*line-height* `1.55`, with `font-variant-numeric: tabular-nums` enabled).

---

## 6. Syntax & CLI Color Map (Restrained Editorial)

`.mr` syntax highlighting is intentionally scoped to **4 visual roles** so tensor dimensions and compiler diagnostics stand out without visual noise:

| Syntax Role | Example | Dark HEX | Light HEX | CLI ANSI |
| --- | --- | --- | --- | --- |
| Regular Text & Identifiers | `step`, `x`, `silu`, `llm.ask` | `#F2F0EC` | `#121417` | Default |
| Keywords & Scalar Types | `fn`, `let`, `var`, `f32`, `i64`, `schema` | `#A1A7B0` | `#434952` | Bold |
| Tensor Dims & `?N` | `[Batch, D]`, `[?N, 1536]` | `#E2B97F` | `#924D0D` | Yellow |
| Matmul Operator `@` | `@` | `#E5481F` | `#BD3510` | Red/Orange Bold |
| Comments & Paths | `// comment` | `#848B96` | `#5F6670` | Dim |
| Error Diagnostics | `error[E0301]` | `#F87171` | `#B91C1C` | Red Bold |

---

## 7. Layout Structure & Asset Hygiene

- **Spacing & corner radius scale:** Multiples of `4px`; radii capped at `0px` (hairline rules & tables), `4px` (inline code spans), and `6px` (buttons/code blocks); avoid `rounded-full` feature cards or stacked pill badges.
- **Visual hierarchy:** Separate sections via generous whitespace and `1px solid var(--mora-border-subtle)` hairline rules rather than heavy drop shadows.
- **Viewport tolerance:** All documentation pages must remain free of horizontal overflow down to `360px` (`min-w-0` + `overflow-x-auto`).
- **Copy hygiene:** Zero em-dash characters (`U+2014`) and zero decorative emojis across design documents and UI copy.
