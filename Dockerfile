FROM rust:1.100-alpine AS chef
# cargo-chef compiles the dependency graph from a recipe, so source-only changes reuse that layer.
RUN apk add --no-cache musl-dev cmake && cargo install cargo-chef --version 0.1.78 --locked
WORKDIR /app

FROM chef AS planner
# The recipe is made from the manifests and targets of the whole workspace, not from its code.
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY src ./src
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS builder
COPY --from=planner /app/recipe.json recipe.json
# -p: only what the program needs, with the same features as the build below.
RUN cargo chef cook --release --locked --recipe-path recipe.json -p sirius-asset-updater
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY src ./src
COPY LICENSE* NOTICE* ./
# Declared after the cook so tag and dev builds share the dependency layer.
ARG VERSION=dev
RUN if [ "$VERSION" != "dev" ]; then grep -Fx "version = \"${VERSION#v}\"" Cargo.toml; fi
RUN cargo build --release --locked -p sirius-asset-updater

# The packages are not pinned, because Alpine deletes old versions. A layer from the build cache keeps
# old root certificates and an old FFmpeg, so build an image for use with
#   docker build --pull --no-cache-filter runtime .
FROM alpine:3.24 AS runtime
RUN apk add --no-cache ca-certificates tzdata ffmpeg && addgroup -S sirius && adduser -S -G sirius sirius
WORKDIR /app
COPY --from=builder /app/LICENSE* /app/NOTICE* /usr/share/licenses/sirius-asset-updater/
COPY --from=builder /app/target/release/sirius-asset-updater /usr/local/bin/sirius-asset-updater
ENV SIRIUS_ASSET_CONFIG_PATH=/app/sirius-asset-config.yaml
# Without huge pages and with freed memory returned at once. With the defaults of mimalloc an export needs almost twice
# the memory, see docs/DEPLOYMENT_CHECKS.md.
ENV MIMALLOC_ALLOW_THP=0 MIMALLOC_PURGE_DELAY=0
ARG VERSION=dev
LABEL org.opencontainers.image.version="${VERSION}"
RUN mkdir -p /app/downloads /app/exports && chown sirius:sirius /app/downloads /app/exports
USER sirius
ENTRYPOINT ["sirius-asset-updater"]
