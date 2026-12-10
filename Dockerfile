# One image: the `hyperion` binary plus the built web app and embed bundle, which the server serves.
# Build: docker build -t hyperion .   Run: see compose.yaml.

FROM oven/bun:1.4.2 AS web
WORKDIR /src
COPY package.json bun.lock ./
COPY web/package.json web/
COPY packages/sdk/package.json packages/sdk/
COPY packages/embed/package.json packages/embed/
RUN bun install --frozen-lockfile
COPY web web
COPY packages packages
RUN cd web && bun run build && cd ../packages/embed && bun run build

FROM rust:1.100-trixie AS rust
WORKDIR /src
COPY migrations migrations
COPY schemas schemas
COPY rust rust
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/rust/target \
    cd rust && cargo build --release --locked -p hyperion-cli \
    && cp target/release/hyperion /usr/local/bin/hyperion

FROM debian:trixie-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --home-dir /data --create-home hyperion
COPY --from=rust /usr/local/bin/hyperion /usr/local/bin/hyperion
COPY --from=web /src/web/dist /app/web
COPY --from=web /src/packages/embed/dist /app/embed
ENV HYPERION_LISTEN=0.0.0.0:8080 \
    HYPERION_WEB_DIR=/app/web \
    HYPERION_EMBED_DIR=/app/embed \
    HYPERION_DATA_DIR=/data
USER hyperion
WORKDIR /data
EXPOSE 8080
# No curl in the image: the binary probes its own /readyz.
HEALTHCHECK --interval=10s --timeout=3s --start-period=15s --retries=5 \
  CMD ["hyperion", "healthcheck"]
ENTRYPOINT ["hyperion"]
CMD ["serve", "--with-worker"]
