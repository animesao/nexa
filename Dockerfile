# Dockerfile for Nexa — published to GitHub Packages (ghcr.io/animesao/nexa)
#
# Multi-stage build:
#   1. builder: compiles the nexa binary from source
#   2. runner:  ships only the binary on a small Ubuntu base
#
# Usage:
#   docker build -t ghcr.io/animesao/nexa:0.1.0 .
#   docker run ghcr.io/animesao/nexa:0.1.0 --version

# ---------------------------------------------------------------
# Stage 1: builder
# ---------------------------------------------------------------
FROM rust:1.85 AS builder

WORKDIR /build

# Cargo.lock is required for reproducible --locked builds.
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY apps ./apps

RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/build/target \
    cargo build --locked --release -p nexa-cli

# ---------------------------------------------------------------
# Stage 2: runner
# ---------------------------------------------------------------
FROM ubuntu:22.04 AS runner

RUN apt-get update && apt-get install -y --no-install-recommends \
        ca-certificates \
        curl \
    && rm -rf /var/lib/apt/lists/*

COPY --from=builder /build/target/release/nexa /usr/local/bin/nexa

RUN nexa --version

ENTRYPOINT ["nexa"]
CMD ["--help"]
