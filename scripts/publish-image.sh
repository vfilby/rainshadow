#!/usr/bin/env bash
# Build and push the rainshadow-server image for a release tag, for amd64 and arm64:
#
#   docker login git.l.filby.co          # once
#   scripts/publish-image.sh 0.2.0
#
# Pushes IMAGE:X.Y.Z, IMAGE:X.Y and IMAGE:latest. Builds from the tag's tree (a clean
# worktree), never from whatever is checked out. IMAGE defaults to the Forgejo registry.
set -euo pipefail

VERSION="${1:-}"
if [[ ! "$VERSION" =~ ^([0-9]+)\.([0-9]+)\.[0-9]+$ ]]; then
  echo "usage: $0 X.Y.Z" >&2
  exit 2
fi
MINOR="${BASH_REMATCH[1]}.${BASH_REMATCH[2]}"
TAG="v$VERSION"
IMAGE="${IMAGE:-git.l.filby.co/vfilby/rainshadow-server}"
PLATFORMS="${PLATFORMS:-linux/amd64,linux/arm64}"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

git -C "$ROOT" rev-parse -q --verify "refs/tags/$TAG" >/dev/null || {
  echo "publish-image: no tag $TAG (run scripts/release.sh $VERSION first)" >&2
  exit 1
}

SRC="$(mktemp -d)"
trap 'git -C "$ROOT" worktree remove --force "$SRC" >/dev/null 2>&1 || true; rm -rf "$SRC"' EXIT
git -C "$ROOT" worktree add --detach "$SRC" "$TAG" >/dev/null

# Multi-platform builds need a docker-container builder.
docker buildx inspect rainshadow >/dev/null 2>&1 || docker buildx create --name rainshadow --driver docker-container >/dev/null

docker buildx build --builder rainshadow \
  --platform "$PLATFORMS" \
  --file "$SRC/docker/Dockerfile" \
  --build-arg "VERSION=$VERSION" \
  --label "org.opencontainers.image.revision=$(git -C "$ROOT" rev-parse "$TAG^{commit}")" \
  --provenance=true --sbom=true \
  --tag "$IMAGE:$VERSION" --tag "$IMAGE:$MINOR" --tag "$IMAGE:latest" \
  --push "$SRC"

echo "pushed $IMAGE:$VERSION ($MINOR, latest) for $PLATFORMS"
