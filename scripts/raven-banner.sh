#!/usr/bin/env bash
# Print the TUI banner raven (half-block text) from assets/raven.svg.
# Paste the output into crates/rookery-tui/src/banner.rs (RAVEN), indented two spaces.
# Needs rsvg-convert and ImageMagick (brew install librsvg imagemagick).
set -euo pipefail
cd "$(dirname "$0")/.."
W=${1:-44}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# Silhouette only: branch, legs, raven body and eye, black on white, cropped to the bird.
python3 - "$tmp/raven.svg" <<'EOF'
import re, sys
src = open("assets/raven.svg").read()
body = src.split("<!-- branch -->")[1].split("<!-- wing line")[0]
svg = ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="150 260 720 600" width="720" height="600">'
       '<rect x="150" y="260" width="720" height="600" fill="#fff"/>'
       + body + '<circle cx="604" cy="364" r="10" fill="#fff"/></svg>')
open(sys.argv[1], "w").write(svg)
EOF

H=$(( W * 600 / 720 )); H=$(( H + H % 2 ))
rsvg-convert "$tmp/raven.svg" -o "$tmp/raven.png"
magick "$tmp/raven.png" -colorspace gray -resize "${W}x${H}!" -threshold 55% -compress none "pbm:$tmp/raven.pbm"

python3 - "$tmp/raven.pbm" <<'EOF'
import sys
t = open(sys.argv[1]).read().split()
w, h = int(t[1]), int(t[2])
px = [int(x) for x in t[3:]]
g = [px[i * w:(i + 1) * w] for i in range(h)]
rows = []
for y in range(0, h, 2):
    a, b = g[y], g[y + 1] if y + 1 < h else [0] * w
    rows.append("".join("█" if p and q else "▀" if p else "▄" if q else " " for p, q in zip(a, b)).rstrip())
while rows and not rows[0].strip():
    rows.pop(0)
while rows and not rows[-1].strip():
    rows.pop()
print("\n".join(rows))
EOF
