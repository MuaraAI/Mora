# `packages/browser-engine`

Lightweight embeddable browser pipeline in pure Mora (Interpreter, Bundler, and `--native`), composed from existing packages:

`packages/html` (HTML5 parse + selectors) → inline-CSS cascade → `packages/ui-layout` (flexbox) → display list → hit-testing, plus `<script>` extraction for `packages/quickjs`.

- `render_html(src, viewport_w, viewport_h) -> list[RenderBox]`: absolute-positioned boxes in paint order (`width`, `height` as `px`/`%`, `flex-direction`, `flex-grow`, `padding`, `gap`, `align-items`, `background`, `color`).
- `build_display_list(boxes) -> list[PaintCmd]`: `rect` and `text` commands for a renderer (`packages/raylib`, `packages/wgpu`, ...).
- `hit_test(boxes, x, y) -> i64`: top-most node id under a point (`-1` if none), for click/hover dispatch.
- `extract_scripts(src) -> list[str]`: `<script>` bodies, to run via `packages/quickjs` (`eval_js_via`).

Scope: inline `style="..."` only (no `<style>` sheets, no text shaping/wrapping, no DOM mutation from JS yet). This is a UI/viewer foundation, not a Chromium replacement.
