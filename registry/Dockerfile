# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI

FROM rust:1.85-slim-bookworm AS builder

RUN apt-get update && apt-get install -y --no-install-recommends \
    pkg-config libssl-dev ca-certificates \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /src
COPY . .

RUN cargo build --release --locked --bin mora --bin mora-rt \
    && ./target/release/mora check registry/src/main.mr \
    && ./target/release/mora build registry/src/main.mr --runtime ./target/release/mora-rt -o /tmp/mora-registry

FROM debian:bookworm-slim AS runtime

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --home-dir /data --shell /usr/sbin/nologin mora \
    && mkdir -p /data \
    && chown -R mora:mora /data

COPY --from=builder /tmp/mora-registry /usr/local/bin/mora-registry
COPY registry/registry.example.toml /etc/mora-registry/registry.toml

USER mora
WORKDIR /data
VOLUME ["/data"]
EXPOSE 8787

ENV MORA_REGISTRY_ADDR=0.0.0.0:8787 \
    MORA_REGISTRY_DB=/data/mora_registry.db \
    MORA_REGISTRY_WORKERS=4 \
    MORA_REGISTRY_MAX_BODY_BYTES=20971520

HEALTHCHECK --interval=30s --timeout=5s --start-period=5s --retries=3 \
    CMD curl -fsS http://127.0.0.1:8787/health >/dev/null || exit 1

ENTRYPOINT ["/usr/local/bin/mora-registry"]
