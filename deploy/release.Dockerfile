# The published image, built from the release archives rather than from source, so the image and
# the install script ship the same binary. The release workflow unpacks each Linux archive into
# dist/<arch>/ (amd64, arm64) and builds both platforms from this file.
FROM debian:trixie-slim
ARG TARGETARCH
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --home-dir /data --create-home hyperion
# The archive's layout: the binary finds share/hyperion/{web,embed} beside it on its own.
COPY dist/${TARGETARCH}/ /opt/hyperion/
RUN ln -s /opt/hyperion/bin/hyperion /usr/local/bin/hyperion
ENV HYPERION_LISTEN=0.0.0.0:8080 \
    HYPERION_DATA_DIR=/data
USER hyperion
WORKDIR /data
EXPOSE 8080
HEALTHCHECK --interval=10s --timeout=3s --start-period=15s --retries=5 \
  CMD ["hyperion", "healthcheck"]
ENTRYPOINT ["hyperion"]
CMD ["serve", "--with-worker"]
