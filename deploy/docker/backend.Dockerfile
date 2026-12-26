# iris-rs backend (the `iris` control-plane binary).
# Multi-stage: build with the pinned stable toolchain, run on a slim base.

# Build the Vue SPA first; it is embedded into the binary (embed-ui feature) so
# the container serves the web UI on :8080 with no separate frontend process.
FROM node:22-alpine AS web
WORKDIR /web
COPY frontend/package.json frontend/package-lock.json* ./
RUN npm ci || npm install
COPY frontend ./
RUN npm run build

# Pin the builder to bookworm so its glibc matches the bookworm runtime below
# (a bare rust:1-slim now resolves to trixie/glibc 2.39, which the bookworm
# runtime cannot load).
FROM rust:1-slim-bookworm AS builder
WORKDIR /src

# System deps for building (TLS, etc.).
RUN apt-get update \
    && apt-get install -y --no-install-recommends pkg-config libssl-dev \
    && rm -rf /var/lib/apt/lists/*

# Cache dependencies: copy manifests first.
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY crates ./crates
COPY bin ./bin
# Workspace members' manifests must all be present for cargo to load the workspace,
# even though only the `iris` bin is built (the e2e test harness is not compiled here).
COPY tests ./tests
# The built SPA, embedded by the embed-ui feature (rust-embed reads frontend/dist).
COPY --from=web /web/dist ./frontend/dist

RUN cargo build --release --bin iris --features embed-ui

FROM debian:bookworm-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --home /var/lib/iris --shell /usr/sbin/nologin iris

COPY --from=builder /src/target/release/iris /usr/local/bin/iris
COPY configs/iris.example.yaml /etc/iris/iris.yaml

USER iris
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/iris"]
CMD ["--config", "/etc/iris/iris.yaml"]
