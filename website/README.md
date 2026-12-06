# Mora Website

Static 5-page programming language portal for Mora (`https://mora-lang.vercel.app` / `https://mora.muaraai.com`), built in plain HTML, CSS, and vanilla JS with zero build dependencies.

## Pages

- `index.html` + `home.js`: Overview, quick-install bar, 3-tab interactive `.mr` workbench with `E0301` toggle, workload domains, toolchain matrix, and release/benchmark summary.
- `docs.html` + `docs.js`: Searchable 9-section language guide (quickstart, syntax, types, `impl`, tensors/E0301, agents, MCP stdio, Native AOT vs VM, diagnostic codes).
- `stdlib.html` + `stdlib.js`: Category-filterable and searchable standard library reference across 12 built-in modules.
- `download.html` + `download.js`: OS/source installer selector, v0.5.0 binary footprint cards, full 12-asset release matrix with verified SHA-256 checksums, and 8 editor LSP setup guides.
- `benchmarks.html` + `benchmarks.js`: Interactive Suite 1/2/3 comparison charts and complete benchmark tables with methodology disclosures.

## Local Preview

```sh
python3 -m http.server --directory website 4173
```

Open `http://127.0.0.1:4173`. `vercel.json` enables `cleanUrls: true` for extensionless routes in production.
