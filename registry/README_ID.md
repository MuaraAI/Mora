# `mora-registry` (Server `mora-pkg-v1`)

> Bahasa: [English](README.md) | **Bahasa Indonesia**

Server registry paket HTTP yang dapat di-self-host, ditulis murni dalam bahasa **Mora (`.mr`)**, mengimplementasikan protokol [`mora-pkg-v1`](../src/manifest.rs) (`mora publish` / `mora pkg add --version`) di atas SQLite WAL tersemat (`db.*`), `http.serve`, `toml.parse`, serta verifikasi SHA-256 FIPS 180-4 murni Mora.

---

## 1. Mulai Cepat

Jalankan langsung dengan `mora` atau kompilasi menjadi binary mandiri:

```bash
# Jalankan langsung dengan setelan default (http://127.0.0.1:8787)
mora run registry/src/main.mr

# Atau bundel menjadi satu executable mandiri dengan runtime mora-rt
mora build registry/src/main.mr -o ./mora-registry

# Jalankan dengan autentikasi Bearer serta port/DB kustom
MORA_REGISTRY_ADDR=0.0.0.0:8787 \
MORA_REGISTRY_DB=/var/lib/mora/registry.db \
MORA_REGISTRY_TOKEN=ganti-dengan-secret-kuat \
MORA_REGISTRY_WORKERS=4 \
./mora-registry
```

Publikasi dan pasang paket dari proyek Mora mana pun:

```bash
# Publikasikan paket library
MORA_REGISTRY_TOKEN=ganti-dengan-secret-kuat \
mora publish --manifest ./my_pkg/mora.toml --registry http://127.0.0.1:8787

# Pasang dari proyek konsumen
mora pkg add my_pkg --version 0.1.0 --registry http://127.0.0.1:8787
mora pkg lock
mora run
```

---

## 2. Konfigurasi

Membaca nilai default, file TOML opsional (`MORA_REGISTRY_CONFIG`; lihat [`registry.example.toml`](registry.example.toml)), lalu ditimpa oleh environment variable (prioritas tertinggi):

| Environment Variable | Kunci TOML | Default | Keterangan |
| --- | --- | --- | --- |
| `MORA_REGISTRY_CONFIG` | *(tidak ada)* | *(kosong)* | Path opsional ke file `.toml` yang di-parse lewat `toml.parse` |
| `MORA_REGISTRY_ADDR` | `addr` | `127.0.0.1:8787` | Alamat bind TCP untuk `http.serve` |
| `MORA_REGISTRY_DB` | `db_path` | `./mora_registry.db` | Path file database SQLite WAL tersemat |
| `MORA_REGISTRY_TOKEN` | `token` | *(kosong = terbuka)* | Token Bearer di header `Authorization: Bearer <tok>` untuk `PUT` publish |
| `MORA_REGISTRY_READ_AUTH` | `read_auth` | `false` | Mewajibkan token Bearer juga pada endpoint `GET /v1/packages*` |
| `MORA_REGISTRY_ALLOW_OVERWRITE` | `allow_overwrite` | `false` | Mengembalikan `409 Conflict` bila `name@version` sudah ada kecuali diset `true` |
| `MORA_REGISTRY_WORKERS` | `workers` | `1` (maks `32`) | Jumlah worker thread OS untuk `http.serve` |
| `MORA_REGISTRY_MAX_BODY_BYTES` | `max_body_bytes` | `20971520` (`20 MiB`) | Batas ukuran payload `PUT` dalam byte (`1024..=67108864`, mengembalikan `413`) |
| `MORA_REGISTRY_PUBLISH_RATE_LIMIT` | `publish_rate_limit` | `0` (tanpa batas) | Batas `PUT` publish per 60 detik bergulir (`0..=10000`, mengembalikan `429`) |

---

## 3. Endpoint API HTTP (`mora-pkg-v1`)

| Method & Path | Autentikasi | Perilaku |
| --- | --- | --- |
| `GET /` | Opsional (`read_auth`) | Menyajikan halaman indeks paket HTML (atau JSON jika `Accept: application/json`) |
| `GET /health` | Publik | Mengembalikan `{ ok, service, protocol, version, packages, versions }` |
| `GET /v1/packages[?q=filter]` | Opsional (`read_auth`) | Daftar paket terurut beserta `latest_version`, `version_count`, dan `total_downloads` |
| `GET /v1/packages/{name}` | Opsional (`read_auth`) | Daftar versi & hash SHA-256 milik `{name}` (`404` jika belum ada) |
| `GET /v1/packages/{name}/{version}` | Opsional (`read_auth`) | Mengirim bundel JSON `mora-pkg-v1` (`X-Mora-Pkg-Sha256`, `Cache-Control: immutable`) & menaikkan counter unduhan |
| `PUT /v1/packages/{name}/{version}` | Bearer (`token`) | Mengecek `max_body_bytes` (`413`) + rate limit (`429`) + keamanan path + `mora.toml` + SHA-256 UTF-8 kanonik (`400` tak valid, `401` token salah, `409` duplikat, `201` sukses) |

---

## 4. Deployment Produksi (`Docker` & `systemd`)

```bash
# Build image kontainer (multi-stage build dengan user non-root dan volume SQLite /data)
docker build -f registry/Dockerfile -t mora-registry:0.4.0 .
docker run -d --name mora-registry -p 8787:8787 \
  -e MORA_REGISTRY_TOKEN=ganti-dengan-secret-kuat \
  -v mora-registry-data:/data mora-registry:0.4.0

# Pemasangan layanan systemd di host Linux (binary di /usr/local/bin/mora-registry)
sudo cp registry/deploy/mora-registry.service /etc/systemd/system/
sudo systemctl daemon-reload && sudo systemctl enable --now mora-registry
```

---

## 5. Pengujian

```bash
mora check registry/src/main.mr
mora test registry/tests/registry_test.mr
```
