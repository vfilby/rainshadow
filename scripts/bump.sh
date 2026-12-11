#!/usr/bin/env bash
# Bump the minor or major version: scripts/bump.sh minor   (0.2.x → 0.3.0)
#                                  scripts/bump.sh major   (0.2.x → 1.0.0)
#
# Versions are MAJOR.MINOR.PATCH. MAJOR.MINOR lives in VERSION and only changes here; PATCH
# is the number of commits since VERSION last changed (scripts/version.sh), so every commit
# on main has its own version and CI releases each one (.github/workflows/desktop.yml).
#
# On a clean, up-to-date main:
#   1. writes VERSION and sets X.Y.0 in the checked-in manifests (Cargo workspace, desktop
#      app, iOS app) so they don't lag far behind, and refreshes Cargo.lock,
#   2. runs the tests (SKIP_TESTS=1 to skip),
#   3. turns CHANGELOG.md's "Unreleased" section into "X.Y",
#   4. commits "Version X.Y" (that commit is X.Y.0) and tags it vX.Y.0,
#   5. points the Homebrew formulas at the tag and commits that (X.Y.1).
# Nothing leaves this machine: it prints the push command at the end.
#
# GIT=cgit scripts/bump.sh … to commit and tag with another git wrapper.
set -euo pipefail

PART="${1:-}"
[[ "$PART" == minor || "$PART" == major ]] || { echo "usage: $0 minor|major" >&2; exit 2; }
GIT="${GIT:-git}"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

die() { echo "bump: $*" >&2; exit 1; }
[[ "$(git rev-parse --abbrev-ref HEAD)" == main ]] || die "not on main"
[[ -z "$(git status --porcelain --untracked-files=no)" ]] || die "uncommitted changes"
grep -q '^## Unreleased' CHANGELOG.md || die "CHANGELOG.md has no '## Unreleased' section"

IFS=. read -r MAJOR MINOR < VERSION
if [[ "$PART" == major ]]; then MAJOR=$((MAJOR + 1)); MINOR=0; else MINOR=$((MINOR + 1)); fi
BASE="$MAJOR.$MINOR"
VERSION="$BASE.0"
TAG="v$VERSION"
git rev-parse -q --verify "refs/tags/$TAG" >/dev/null && die "$TAG already exists"
echo "bump: $(cat VERSION) → $BASE"

# 1. versions
echo "$BASE" > VERSION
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
perl -0pi -e 's/^## Unreleased\n/## Unreleased\n\n## '"$BASE"' ('"$(date -u +%Y-%m-%d)"')\n/m' CHANGELOG.md

# 4. commit and tag
"$GIT" add VERSION Cargo.toml Cargo.lock CHANGELOG.md apps/rainshadow-desktop/src-tauri/tauri.conf.json \
  apps/rainshadow-desktop/package.json apps/rainshadow-ios/project.yml
"$GIT" commit -q -m "Version $BASE"
"$GIT" tag -a "$TAG" -m "rainshadow $VERSION"
REV="$(git rev-parse "$TAG^{commit}")"
[[ "$(scripts/version.sh)" == "$VERSION" ]] || die "scripts/version.sh says $(scripts/version.sh), expected $VERSION"

# 5. Homebrew formulas → the tag. A formula with no stable release yet (HEAD only) gets one,
# right after its `homepage` line.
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

Bumped to $BASE: $TAG is $REV, and the Homebrew formulas point at it. Next:

  git push origin main $TAG

CI then releases main's head ($BASE.1: the desktop app on GitHub, images tagged $BASE.1,
$BASE and latest). Homebrew users get $TAG with \`brew update && brew upgrade rainshadow\`.
EOF
