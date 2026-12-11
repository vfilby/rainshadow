#!/usr/bin/env bash
# Cut a release: scripts/release.sh 0.2.0
#
# On a clean, up-to-date main:
#   1. sets the version everywhere (Cargo workspace, desktop app, iOS app) and refreshes
#      Cargo.lock,
#   2. runs the tests (SKIP_TESTS=1 to skip),
#   3. turns CHANGELOG.md's "Unreleased" section into this version's,
#   4. commits "Release vX.Y.Z" and tags it vX.Y.Z,
#   5. points the Homebrew formula at the tag and commits that.
# Nothing leaves this machine: it prints the push and image-publishing commands at the end.
#
# GIT=cgit scripts/release.sh … to commit and tag with another git wrapper.
set -euo pipefail

VERSION="${1:-}"
if [[ ! "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "usage: $0 X.Y.Z" >&2
  exit 2
fi
TAG="v$VERSION"
GIT="${GIT:-git}"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

die() { echo "release: $*" >&2; exit 1; }
[[ "$(git rev-parse --abbrev-ref HEAD)" == main ]] || die "not on main"
[[ -z "$(git status --porcelain --untracked-files=no)" ]] || die "uncommitted changes"
git rev-parse -q --verify "refs/tags/$TAG" >/dev/null && die "$TAG already exists"
grep -q '^## Unreleased' CHANGELOG.md || die "CHANGELOG.md has no '## Unreleased' section"

echo "release: $TAG"

# 1. version everywhere
perl -0pi -e 's/(\[workspace\.package\]\nversion = ")[^"]*"/${1}'"$VERSION"'"/' Cargo.toml
for f in apps/rainshadow-desktop/src-tauri/tauri.conf.json apps/rainshadow-desktop/package.json; do
  # The top-level "version" (in the first lines; nested objects may have their own).
  perl -pi -e 's/^(\s*"version": ")[^"]*(",?)$/${1}'"$VERSION"'${2}/ if $. <= 5' "$f"
done
perl -pi -e 's/^(\s*MARKETING_VERSION: ")[^"]*"/${1}'"$VERSION"'"/; s/^(\s*CURRENT_PROJECT_VERSION: ")(\d+)"/$1.($2+1).q{"}/e' \
  apps/rainshadow-ios/project.yml
cargo update --workspace --quiet
grep -q "^version = \"$VERSION\"" Cargo.toml || die "couldn't set the Cargo version"

# 2. tests
if [[ "${SKIP_TESTS:-}" != 1 ]]; then
  cargo test --workspace --quiet
fi

# 3. changelog
perl -0pi -e 's/^## Unreleased\n/## Unreleased\n\n## '"$VERSION"' ('"$(date -u +%Y-%m-%d)"')\n/m' CHANGELOG.md

# 4. commit and tag
"$GIT" add Cargo.toml Cargo.lock CHANGELOG.md apps/rainshadow-desktop/src-tauri/tauri.conf.json \
  apps/rainshadow-desktop/package.json apps/rainshadow-ios/project.yml
"$GIT" commit -q -m "Release $TAG"
"$GIT" tag -a "$TAG" -m "rainshadow $VERSION"
REV="$(git rev-parse "$TAG^{commit}")"

# 5. Homebrew formulas → the tag. A formula with no stable release yet (HEAD only, like
# rainshadow-push.rb before its first release) gets one, right after its `homepage` line.
for f in HomebrewFormula/*.rb; do
  if grep -qE 'tag:[[:space:]]+"' "$f"; then
    perl -pi -e 's/(tag:\s+")[^"]*(")/${1}'"$TAG"'${2}/; s/(revision:\s+")[^"]*(")/${1}'"$REV"'${2}/' "$f"
  else
    perl -0pi -e 's/(\n\s*homepage [^\n]*\n)/$1  url "https:\/\/github.com\/vfilby\/rainshadow.git",\n      tag:      "'"$TAG"'",\n      revision: "'"$REV"'"\n/' "$f"
  fi
  grep -q "tag:      \"$TAG\"" "$f" || die "couldn't point $f at $TAG"
  "$GIT" add "$f"
done
"$GIT" commit -q -m "Homebrew formulas: $TAG"

cat <<EOF

Tagged $TAG ($REV) and updated the Homebrew formulas. Next:

  git push origin main $TAG                     # publish the commits and the tag; the tag
                                                # builds the macOS app into a GitHub release
  scripts/publish-image.sh $VERSION             # build and push the container image

Then servers update with \`docker compose pull && docker compose up -d\` and Homebrew users
with \`brew update && brew upgrade rainshadow\`.
EOF
