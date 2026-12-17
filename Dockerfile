FROM rust:1.95-slim-bookworm AS build
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && touch src/main.rs && cargo fetch --locked
COPY src/ src/
RUN cargo build --locked --release -j 2 && strip target/release/magic-mirror

FROM debian:bookworm-slim AS runtime
RUN apt-get update && apt-get install -y --no-install-recommends jq ca-certificates \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /mirror
COPY --from=build /build/target/release/magic-mirror /usr/local/bin/
COPY static/ static/
COPY deploy/app-entrypoint.sh /usr/local/bin/
ENTRYPOINT ["/bin/sh", "/usr/local/bin/app-entrypoint.sh"]

FROM runtime AS platform-arm64
LABEL io.hass.arch="aarch64"

FROM runtime AS platform-amd64
LABEL io.hass.arch="amd64"

FROM platform-${TARGETARCH}
ARG BUILD_VERSION=0.1.2
ARG REVISION=local
LABEL io.hass.type="app" \
      io.hass.version="${BUILD_VERSION}" \
      org.opencontainers.image.source="https://github.com/david-hajnal/mushroom" \
      org.opencontainers.image.version="${BUILD_VERSION}" \
      org.opencontainers.image.revision="${REVISION}"
