#!/usr/bin/env bash
# Print the TUI banner raven (braille dots) from assets/raven.svg.
# Paste the output into crates/rainshadow-tui/src/banner.rs (RAVEN), indented two spaces,
# then re-apply the eye touch-up described there.
# Usage: scripts/raven-banner.sh [pixel-width]   (default 64 → 32 columns)
# Needs rsvg-convert and ImageMagick (brew install librsvg imagemagick).
set -euo pipefail
cd "$(dirname "$0")/.."
W=${1:-64}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# Silhouette only: branch, legs, raven body and eye, black on white, cropped to the bird.
python3 - "$tmp/raven.svg" <<'EOF'
import sys
src = open("assets/raven.svg").read()
body = src.split("<!-- branch -->")[1].split("<!-- wing line")[0]
svg = ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="150 260 720 600" width="720" height="600">'
       '<rect x="150" y="260" width="720" height="600" fill="#fff"/>'
       + body + '<circle cx="604" cy="364" r="10" fill="#fff"/></svg>')
open(sys.argv[1], "w").write(svg)
EOF

H=$(( W * 600 / 720 )); H=$(( H - H % 4 ))
rsvg-convert "$tmp/raven.svg" -o "$tmp/raven.png"
magick "$tmp/raven.png" -colorspace gray -resize "${W}x${H}!" -threshold 55% -compress none "pbm:$tmp/raven.pbm"

python3 - "$tmp/raven.pbm" <<'EOF'
import sys
t = open(sys.argv[1]).read().split()
w, h = int(t[1]), int(t[2])
px = [int(x) for x in t[3:]]
g = [px[i * w:(i + 1) * w] for i in range(h)]
at = lambda x, y: g[y][x] if x < w and y < h else 0
# Braille cell = 2x4 dots; bit for (dx, dy).
bits = [(0, 0, 1), (0, 1, 2), (0, 2, 4), (1, 0, 8), (1, 1, 16), (1, 2, 32), (0, 3, 64), (1, 3, 128)]
rows = []
for y in range(0, h, 4):
    row = ""
    for x in range(0, w, 2):
        v = sum(b for dx, dy, b in bits if at(x + dx, y + dy))
        row += chr(0x2800 + v) if v else " "
    rows.append(row.rstrip())
while rows and not rows[0].strip():
    rows.pop(0)
while rows and not rows[-1].strip():
    rows.pop()
ind = min(len(r) - len(r.lstrip()) for r in rows if r.strip())
print("\n".join(r[ind:] for r in rows))
EOF
