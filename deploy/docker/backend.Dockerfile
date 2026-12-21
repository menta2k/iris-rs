# iris-rs backend (the `iris` control-plane binary).
# Multi-stage: build with the pinned stable toolchain, run on a slim base.

FROM rust:1-slim AS builder
WORKDIR /src

# System deps for building (TLS, etc.).
RUN apt-get update \
    && apt-get install -y --no-install-recommends pkg-config libssl-dev \
    && rm -rf /var/lib/apt/lists/*

# Cache dependencies: copy manifests first.
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY crates ./crates
COPY bin ./bin

RUN cargo build --release --bin iris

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
