#!/usr/bin/env bash
# Print this checkout's version: MAJOR.MINOR from VERSION, PATCH = commits since VERSION
# last changed (crates/rainshadow-version works out the same at build time).
#   scripts/version.sh          0.2.17
#   scripts/version.sh --hash   0.2.17 3f9c2a1b0
# Needs the full history: in a shallow clone the count would be wrong, so it fails instead.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

BASE="$(tr -d '[:space:]' < VERSION)"
[[ "$BASE" =~ ^[0-9]+\.[0-9]+$ ]] || { echo "version.sh: VERSION must be MAJOR.MINOR, not '$BASE'" >&2; exit 1; }
[[ "$(git rev-parse --is-shallow-repository)" == false ]] || { echo "version.sh: shallow clone; fetch the full history" >&2; exit 1; }
BUMP="$(git log -1 --format=%H -- VERSION)"
if [[ -n "$BUMP" ]]; then PATCH="$(git rev-list --count "$BUMP..HEAD")"; else PATCH=0; fi
if [[ "${1:-}" == --hash ]]; then
  echo "$BASE.$PATCH $(git rev-parse --short=9 HEAD)"
else
  echo "$BASE.$PATCH"
fi
