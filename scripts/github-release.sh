#!/usr/bin/env bash
# Publish files to this commit's GitHub release, shared by the app workflows (desktop.yml,
# android.yml), which build the same version in parallel:
#   scripts/github-release.sh <version> <section file> <file>...
# Makes release v<version> at $GITHUB_SHA if it's missing (notes: the commits since the
# previous release), adds the section file to its notes unless that section's first line is
# there already, and uploads the files (replacing ones with the same name). Safe to run from
# both workflows at once. Needs GH_TOKEN and GITHUB_SHA.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

VERSION="$1"
SECTION="$2"
shift 2
TAG="v$VERSION"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

if ! gh release view "$TAG" >/dev/null 2>&1; then
  PREV="$(git describe --tags --abbrev=0 --match 'v*' HEAD^ 2>/dev/null || true)"
  {
    echo "Built from $GITHUB_SHA."
    if [ -n "$PREV" ]; then
      echo
      echo "### Changes since $PREV"
      echo
      git log --no-merges --format='- %s (%h)' "$PREV..HEAD"
    fi
  } > "$WORK/notes.md"
  # The other workflow may have made it a moment ago: that's fine.
  gh release create "$TAG" --target "$GITHUB_SHA" --title "rainshadow $VERSION" \
    --notes-file "$WORK/notes.md" --latest \
    || gh release view "$TAG" >/dev/null
fi

# Add this app's section to the notes. Both workflows may edit at once and one edit can
# undo the other, so check and retry.
if [ -s "$SECTION" ]; then
  MARK="$(head -1 "$SECTION")"
  for _ in 1 2 3 4 5; do
    gh release view "$TAG" --json body --jq .body > "$WORK/body.md"
    grep -qxF -- "$MARK" "$WORK/body.md" && break
    { cat "$WORK/body.md"; echo; cat "$SECTION"; } > "$WORK/new.md"
    gh release edit "$TAG" --notes-file "$WORK/new.md" >/dev/null
    sleep $((RANDOM % 5 + 2))
  done
fi

gh release upload "$TAG" "$@" --clobber
