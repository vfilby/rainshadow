# CI: the server-side tests (proto, server, push relay) in the toolchain the images build
# with. Nothing is kept: `docker build -f docker/test.Dockerfile .` passes or fails.

ARG RUST_IMAGE=rust:1.92-alpine@sha256:f6c22e0a256c05d44fca23bf530120b5d4a6249a393734884281ca80782329bc

FROM ${RUST_IMAGE}
RUN apk add --no-cache musl-dev gcc g++ make cmake perl
WORKDIR /src
COPY . .
# No .git in the context: CI passes the version and hash (scripts/version.sh --hash);
# without them the binaries say MAJOR.MINOR.0 (unknown) from VERSION.
ARG RAINSHADOW_VERSION=""
ARG RAINSHADOW_GIT_HASH=""
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo test --locked -p rainshadow-proto -p rainshadow-server -p rainshadow-push
