# syntax=docker/dockerfile:1.7
#
# Images for the two rainshadow services. One build stage, one target per image:
#
#   docker build --target push   -t rainshadow-push   .
#   docker build --target server -t rainshadow-server .
#
# Both run as nonroot on distroless (glibc; TLS roots are compiled in) and keep their state
# in /data. See README "Running in Docker".

ARG RUST_VERSION=1.92.0

FROM rust:${RUST_VERSION}-slim-bookworm AS build
ARG RUST_VERSION
# Use the image's toolchain as is (rust-toolchain.toml would fetch clippy and rustfmt).
ENV RUSTUP_TOOLCHAIN=${RUST_VERSION} \
    CARGO_TERM_COLOR=never
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    cargo build --release --locked -p rainshadow-push -p rainshadow-server \
 && mkdir -p /out/data \
 && cp target/release/rainshadow-push target/release/rainshadow-server /out/

# CI: `docker build --target test .` runs the server-side tests in the same toolchain.
FROM build AS test
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    cargo test --locked -p rainshadow-proto -p rainshadow-server -p rainshadow-push

FROM gcr.io/distroless/cc-debian12:nonroot AS push
LABEL org.opencontainers.image.title="rainshadow-push" \
      org.opencontainers.image.description="rainshadow push relay (wake caps to APNs)" \
      org.opencontainers.image.licenses="AGPL-3.0-or-later"
COPY --from=build --chown=65532:65532 /out/data /data
COPY --from=build /out/rainshadow-push /usr/local/bin/rainshadow-push
ENV RAINSHADOW_PUSH_LISTEN=0.0.0.0:7979 \
    RAINSHADOW_PUSH_KEYS=/data/relay-keys.json
VOLUME /data
EXPOSE 7979
ENTRYPOINT ["/usr/local/bin/rainshadow-push"]

FROM gcr.io/distroless/cc-debian12:nonroot AS server
LABEL org.opencontainers.image.title="rainshadow-server" \
      org.opencontainers.image.description="rainshadow dead-drop relay" \
      org.opencontainers.image.licenses="AGPL-3.0-or-later"
COPY --from=build --chown=65532:65532 /out/data /data
COPY --from=build /out/rainshadow-server /usr/local/bin/rainshadow-server
VOLUME /data
EXPOSE 7878
ENTRYPOINT ["/usr/local/bin/rainshadow-server", "--listen", "0.0.0.0:7878", "--db", "/data/rainshadow.db"]
