# `mora-registry` (`mora-pkg-v1` Server)

> Language: **English** | [Bahasa Indonesia](README_ID.md)

Self-hostable HTTP package registry server written in pure **Mora (`.mr`)**, implementing the [`mora-pkg-v1`](../src/manifest.rs) protocol (`mora publish` / `mora pkg add --version`) backed by embedded WAL SQLite (`db.*`), `http.serve`, `toml.parse`, and pure-Mora FIPS 180-4 SHA-256 verification.

---

## 1. Quick Start

Run directly with `mora` or build a standalone executable:

```bash
# Run directly with default settings (http://127.0.0.1:8787)
mora run registry/src/main.mr

# Or bundle into a single executable using slim/full mora-rt
mora build registry/src/main.mr -o ./mora-registry

# Start with Bearer auth and custom port/DB
MORA_REGISTRY_ADDR=0.0.0.0:8787 \
MORA_REGISTRY_DB=/var/lib/mora/registry.db \
MORA_REGISTRY_TOKEN=replace-with-strong-secret \
MORA_REGISTRY_WORKERS=4 \
./mora-registry
```

Publish and install packages from any Mora project:

```bash
# Publish a library package
MORA_REGISTRY_TOKEN=replace-with-strong-secret \
mora publish --manifest ./my_pkg/mora.toml --registry http://127.0.0.1:8787

# Consume it from another project
mora pkg add my_pkg --version 0.1.0 --registry http://127.0.0.1:8787
mora pkg lock
mora run
```

---

## 2. Configuration

Load defaults, optional TOML file (`MORA_REGISTRY_CONFIG`; see [`registry.example.toml`](registry.example.toml)), and environment variable overrides (highest priority):

| Environment Variable | TOML Key | Default | Description |
| --- | --- | --- | --- |
| `MORA_REGISTRY_CONFIG` | *(none)* | *(unset)* | Optional path to a `.toml` config file parsed via `toml.parse` |
| `MORA_REGISTRY_ADDR` | `addr` | `127.0.0.1:8787` | TCP bind address for `http.serve` |
| `MORA_REGISTRY_DB` | `db_path` | `./mora_registry.db` | Embedded WAL SQLite database path |
| `MORA_REGISTRY_TOKEN` | `token` | *(empty = open)* | Bearer token required in `Authorization: Bearer <tok>` for `PUT` publish |
| `MORA_REGISTRY_READ_AUTH` | `read_auth` | `false` | Require Bearer token on `GET /v1/packages*` endpoints too |
| `MORA_REGISTRY_ALLOW_OVERWRITE` | `allow_overwrite` | `false` | Return `409 Conflict` if `name@version` already exists unless `true` |
| `MORA_REGISTRY_WORKERS` | `workers` | `1` (max `32`) | OS worker thread count for `http.serve` |
| `MORA_REGISTRY_MAX_BODY_BYTES` | `max_body_bytes` | `20971520` (`20 MiB`) | Max `PUT` payload size in bytes (`1024..=67108864`, returns `413`) |
| `MORA_REGISTRY_PUBLISH_RATE_LIMIT` | `publish_rate_limit` | `0` (unlimited) | Rolling 60s `PUT` publish cap across the server (`0..=10000`, returns `429`) |

---

## 3. HTTP API Endpoints (`mora-pkg-v1`)

| Method & Path | Auth | Behavior |
| --- | --- | --- |
| `GET /` | Optional (`read_auth`) | Serves the HTML package index (or JSON metadata when `Accept: application/json`) |
| `GET /health` | Public | Returns `{ ok, service, protocol, version, packages, versions }` |
| `GET /v1/packages[?q=filter]` | Optional (`read_auth`) | Lists packages sorted by name with `latest_version`, `version_count`, and `total_downloads` |
| `GET /v1/packages/{name}` | Optional (`read_auth`) | Lists published versions and SHA-256 digests for `{name}` (`404` if missing) |
| `GET /v1/packages/{name}/{version}` | Optional (`read_auth`) | Returns stored `mora-pkg-v1` JSON bundle (`X-Mora-Pkg-Sha256`, `Cache-Control: immutable`) and increments download count |
| `PUT /v1/packages/{name}/{version}` | Bearer (`token`) | Enforces `max_body_bytes` (`413`) + rate limit (`429`) + path safety + `mora.toml` + canonical UTF-8 SHA-256 (`400` invalid, `401` bad token, `409` duplicate, `201` ok) |

---

## 4. Production Deployment (`Docker` & `systemd`)

```bash
# Container image (multi-stage build with non-root user and /data SQLite volume)
docker build -f registry/Dockerfile -t mora-registry:0.3.1 .
docker run -d --name mora-registry -p 8787:8787 \
  -e MORA_REGISTRY_TOKEN=replace-with-strong-secret \
  -v mora-registry-data:/data mora-registry:0.3.1

# Linux systemd host install (expects binary at /usr/local/bin/mora-registry)
sudo cp registry/deploy/mora-registry.service /etc/systemd/system/
sudo systemctl daemon-reload && sudo systemctl enable --now mora-registry
```

---

## 5. Testing

```bash
mora check registry/src/main.mr
mora test registry/tests/registry_test.mr
```
