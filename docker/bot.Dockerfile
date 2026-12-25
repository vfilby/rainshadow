# rainshadow-bot container image: the bot gateway (SPEC §8.13).
#
#   docker build -f docker/bot.Dockerfile -t rainshadow-bot .
#
# Same shape as the server image (docker/Dockerfile): a static (musl) binary on distroless,
# no shell, UID 65532, read-only root. State is the bot's data dir in /data: its identity and
# the decrypted history of every channel it is in. See the wiki page "Bots".
#
# The gateway reads every message in the bot's channels. Running it on the same host as
# rainshadow-server puts that plaintext next to the server that is meant to see none.

# Bases are pinned by digest (multi-arch indexes), the same as docker/Dockerfile; bump together.
ARG RUST_IMAGE=rust:1.92-alpine@sha256:f6c22e0a256c05d44fca23bf530120b5d4a6249a393734884281ca80782329bc
ARG RUNTIME_IMAGE=gcr.io/distroless/static-debian12:nonroot@sha256:afa5c872c891853ca7fcf1f12c3edb23f7eeef36189728842dd51042ff57f7ab

FROM ${RUST_IMAGE} AS build
RUN apk add --no-cache musl-dev gcc g++ make cmake perl
WORKDIR /src
COPY . .
# No .git in the context: CI passes the version and hash (scripts/version.sh --hash);
# without them the binaries say MAJOR.MINOR.0 (unknown) from VERSION.
ARG RAINSHADOW_VERSION=""
ARG RAINSHADOW_GIT_HASH=""
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p rainshadow-bot \
 && install -D -m 0755 target/release/rainshadow-bot /out/rainshadow-bot \
 && install -d -o 65532 -g 65532 -m 0700 /out/data
# Static or it won't run on distroless/static.
RUN ! ldd /out/rainshadow-bot 2>/dev/null | grep -q '=>'

FROM ${RUNTIME_IMAGE}
ARG VERSION=dev
LABEL org.opencontainers.image.title="rainshadow-bot" \
      org.opencontainers.image.description="rainshadow bot gateway: an always-on member that bot programs drive over a local HTTP API" \
      org.opencontainers.image.version="${VERSION}" \
      org.opencontainers.image.licenses="AGPL-3.0-or-later" \
      org.opencontainers.image.source="https://github.com/vfilby/rainshadow"
COPY --from=build /out/rainshadow-bot /usr/local/bin/rainshadow-bot
COPY --from=build --chown=65532:65532 /out/data /data
USER 65532:65532
ENV RAINSHADOW_BOT_LISTEN=0.0.0.0:7880 \
    RAINSHADOW_BOT_DATA_DIR=/data/bot
VOLUME ["/data"]
EXPOSE 7880
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD ["/usr/local/bin/rainshadow-bot", "health"]
ENTRYPOINT ["/usr/local/bin/rainshadow-bot"]
CMD ["run"]
