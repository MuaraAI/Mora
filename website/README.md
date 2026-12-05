# Mora Landing Page (`website/`)

Static HTML, CSS, and vanilla JavaScript landing page for **Mora (`.mr`)**, aligned with [`DESIGN.md`](../DESIGN.md) (`Graphite & Vermilion`) and verified `v0.4.0` benchmarks. Zero build step or npm dependencies.

## Local Preview

```bash
python3 -m http.server -d website 4173
```

Open `http://127.0.0.1:4173/` in a browser.

## Deployment

Upload or point **GitHub Pages** or **Cloudflare Pages** directly at the `website/` directory (build command: none, output directory: `website`).
