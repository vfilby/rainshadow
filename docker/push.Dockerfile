# rainshadow-push container image: the push relay for notifications (SPEC §8.9).
#
#   docker build -f docker/push.Dockerfile -t rainshadow-push .
#
# Same shape as the server image (docker/Dockerfile): a static (musl) binary on distroless,
# no shell, UID 65532, read-only root. State is the relay's key file in /data; the APNs key is
# mounted read-only. See docker/README.md, "Push relay".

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
    cargo build --release --locked -p rainshadow-push \
 && install -D -m 0755 target/release/rainshadow-push /out/rainshadow-push \
 && install -d -o 65532 -g 65532 -m 0700 /out/data
# Static or it won't run on distroless/static.
RUN ! ldd /out/rainshadow-push 2>/dev/null | grep -q '=>'

FROM ${RUNTIME_IMAGE}
ARG VERSION=dev
LABEL org.opencontainers.image.title="rainshadow-push" \
      org.opencontainers.image.description="rainshadow push relay: opens wake capabilities and sends content-free APNs pushes" \
      org.opencontainers.image.version="${VERSION}" \
      org.opencontainers.image.licenses="AGPL-3.0-or-later" \
      org.opencontainers.image.source="https://github.com/vfilby/rainshadow"
COPY --from=build /out/rainshadow-push /usr/local/bin/rainshadow-push
COPY --from=build --chown=65532:65532 /out/data /data
USER 65532:65532
ENV RAINSHADOW_PUSH_LISTEN=0.0.0.0:7979 \
    RAINSHADOW_PUSH_KEYS=/data/relay-keys.json
VOLUME ["/data"]
EXPOSE 7979
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD ["/usr/local/bin/rainshadow-push", "health"]
ENTRYPOINT ["/usr/local/bin/rainshadow-push"]
