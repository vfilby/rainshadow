# rainshadow-server container image.
#
#   docker build -f docker/Dockerfile -t rainshadow-server .
#
# A static (musl) binary on distroless: no shell, no package manager, runs as UID 65532,
# works with a read-only root filesystem. State lives in /data (one SQLite database plus
# the backups taken before schema upgrades). See docker/README.md.

# Bases are pinned by digest (multi-arch indexes); bump them deliberately.
ARG RUST_IMAGE=rust:1.92-alpine@sha256:f6c22e0a256c05d44fca23bf530120b5d4a6249a393734884281ca80782329bc
ARG RUNTIME_IMAGE=gcr.io/distroless/static-debian12:nonroot@sha256:afa5c872c891853ca7fcf1f12c3edb23f7eeef36189728842dd51042ff57f7ab

FROM ${RUST_IMAGE} AS build
# C toolchain for SQLite (bundled) and aws-lc (TLS).
RUN apk add --no-cache musl-dev gcc g++ make cmake perl
WORKDIR /src
COPY . .
# No .git in the context: CI passes the version and hash (scripts/version.sh --hash);
# without them the binaries say MAJOR.MINOR.0 (unknown) from VERSION.
ARG RAINSHADOW_VERSION=""
ARG RAINSHADOW_GIT_HASH=""
# rustup installs the toolchain pinned in rust-toolchain.toml if the image's differs;
# --locked builds exactly what Cargo.lock says.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p rainshadow-server \
 && install -D -m 0755 target/release/rainshadow-server /out/rainshadow-server \
 && install -d -o 65532 -g 65532 -m 0700 /out/data
# Static or it won't run on distroless/static.
RUN ! ldd /out/rainshadow-server 2>/dev/null | grep -q '=>'

FROM ${RUNTIME_IMAGE}
ARG VERSION=dev
LABEL org.opencontainers.image.title="rainshadow-server" \
      org.opencontainers.image.description="rainshadow dead-drop relay: stores sealed, anonymous blobs for end-to-end encrypted chat" \
      org.opencontainers.image.version="${VERSION}" \
      org.opencontainers.image.licenses="AGPL-3.0-or-later" \
      org.opencontainers.image.source="https://github.com/vfilby/rainshadow"
COPY --from=build /out/rainshadow-server /usr/local/bin/rainshadow-server
COPY --from=build --chown=65532:65532 /out/data /data
USER 65532:65532
ENV RAINSHADOW_LISTEN=0.0.0.0:7878 \
    RAINSHADOW_DB=/data/rainshadow.db
VOLUME ["/data"]
EXPOSE 7878
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD ["/usr/local/bin/rainshadow-server", "health"]
ENTRYPOINT ["/usr/local/bin/rainshadow-server"]
