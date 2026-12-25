#!/usr/bin/env bash
# Build and push the container images for a release tag, for amd64 and arm64:
#
#   docker login ghcr.io          # once
#   scripts/publish-image.sh 0.2.0
#
# Images: rainshadow-server (docker/Dockerfile), rainshadow-push (docker/push.Dockerfile) and
# rainshadow-bot (docker/bot.Dockerfile); the last two are skipped for tags from before they
# existed. Each gets NAME:X.Y.Z, NAME:X.Y and NAME:latest.
# Builds from the tag's tree (a clean worktree), never from whatever is checked out.
# REGISTRY defaults to GHCR (ghcr.io); IMAGES="server" (or "push", "bot") builds just one.
set -euo pipefail

VERSION="${1:-}"
if [[ ! "$VERSION" =~ ^([0-9]+)\.([0-9]+)\.[0-9]+$ ]]; then
  echo "usage: $0 X.Y.Z" >&2
  exit 2
fi
MINOR="${BASH_REMATCH[1]}.${BASH_REMATCH[2]}"
TAG="v$VERSION"
REGISTRY="${REGISTRY:-ghcr.io/vfilby}"
IMAGES="${IMAGES:-server push bot}"
PLATFORMS="${PLATFORMS:-linux/amd64,linux/arm64}"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

git -C "$ROOT" rev-parse -q --verify "refs/tags/$TAG" >/dev/null || {
  echo "publish-image: no tag $TAG (releases are tagged by .github/workflows/desktop.yml; git fetch --tags)" >&2
  exit 1
}

SRC="$(mktemp -d)"
trap 'git -C "$ROOT" worktree remove --force "$SRC" >/dev/null 2>&1 || true; rm -rf "$SRC"' EXIT
git -C "$ROOT" worktree add --detach "$SRC" "$TAG" >/dev/null
REV="$(git -C "$ROOT" rev-parse "$TAG^{commit}")"
HASH="$(git -C "$ROOT" rev-parse --short=9 "$TAG^{commit}")"

# Multi-platform builds need a docker-container builder.
docker buildx inspect rainshadow >/dev/null 2>&1 || docker buildx create --name rainshadow --driver docker-container >/dev/null

for which in $IMAGES; do
  case "$which" in
    server) dockerfile=docker/Dockerfile; image="$REGISTRY/rainshadow-server" ;;
    push) dockerfile=docker/push.Dockerfile; image="$REGISTRY/rainshadow-push" ;;
    bot) dockerfile=docker/bot.Dockerfile; image="$REGISTRY/rainshadow-bot" ;;
    *) echo "publish-image: unknown image $which" >&2; exit 2 ;;
  esac
  if [[ ! -f "$SRC/$dockerfile" ]]; then
    echo "publish-image: $TAG has no $dockerfile; skipping $which"
    continue
  fi
  docker buildx build --builder rainshadow \
    --platform "$PLATFORMS" \
    --file "$SRC/$dockerfile" \
    --build-arg "VERSION=$VERSION" \
    --build-arg "RAINSHADOW_VERSION=$VERSION" --build-arg "RAINSHADOW_GIT_HASH=$HASH" \
    --label "org.opencontainers.image.revision=$REV" \
    --provenance=true --sbom=true \
    --tag "$image:$VERSION" --tag "$image:$MINOR" --tag "$image:latest" \
    --push "$SRC"
  echo "pushed $image:$VERSION ($MINOR, latest) for $PLATFORMS"
done
