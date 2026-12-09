# Dockerfile for Nexa — published to GitHub Packages (ghcr.io/animesao/nexa)
#
# The binary is pre-built by the release workflow and copied into the image.
#
# Usage:
#   docker run ghcr.io/animesao/nexa:0.1.0 --version

FROM ubuntu:22.04

RUN apt-get update && apt-get install -y --no-install-recommends \
        ca-certificates \
        curl \
    && rm -rf /var/lib/apt/lists/*

COPY dist/nexa /usr/local/bin/nexa

RUN nexa --version

ENTRYPOINT ["nexa"]
CMD ["--help"]
