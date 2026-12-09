#!/usr/bin/env bash
# Print the TUI banner (braille dots) from the shapes in assets/rainshadow.svg.
# Paste the output into crates/rainshadow-tui/src/banner.rs (ART), indented two spaces.
#
# Usage: scripts/banner.sh [variant] [pixel-width]
#   variant: rainshadow (default: cloud + rain, range, moon) | ridge | moon
#   pixel-width: default 76 → 38 columns
# Needs rsvg-convert and ImageMagick (brew install librsvg imagemagick).
set -euo pipefail
cd "$(dirname "$0")/.."
VARIANT=${1:-rainshadow}
W=${2:-76}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

python3 - "$VARIANT" "$W" "$tmp" <<'EOF'
import re, subprocess, sys
variant, w, tmp = sys.argv[1], int(sys.argv[2]), sys.argv[3]
src = open("assets/rainshadow.svg").read()

def grab(pattern):
    m = re.search(pattern, src, re.S)
    if not m:
        sys.exit(f"banner.sh: shape not found in assets/rainshadow.svg: {pattern}")
    return m.group(0)

black = lambda s: re.sub(r'(fill|stroke)="#[0-9a-fA-F]{6}"', r'\1="#000"', s)
rng = black(grab(r'<path fill="#07080c" d="[^"]*"/>'))
# A white outline keeps the peak from merging into the cloud at braille resolution.
rng = rng.replace('<path ', '<path stroke="#fff" stroke-width="26" stroke-linejoin="round" ', 1)
snow = grab(r'<!-- snowcap -->\s*<path fill="#ece6d3" d="[^"]*"/>').replace('#ece6d3', '#fff')
cloud = black(grab(r'<path fill="#c9cfe6" d="[^"]*"/>'))
rain = black(grab(r'<g stroke="#8d97c4"[^>]*>.*?</g>'))
moon = black(grab(r'<circle cx="715" cy="315" r="100"[^/]*/>'))

shapes = {
    "rainshadow": [cloud, rain, moon, rng, snow],
    "ridge": [rng, snow],
    "moon": [moon, rng, snow],
}[variant]
# Crop: the scene from the top of the cloud to just under the shoulders.
x0, y0, vw, vh = 40, 200, 950, 500
h = round(w * vh / vw / 4) * 4
svg = (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{x0} {y0} {vw} {vh}" width="{vw}" height="{vh}">'
       f'<rect x="{x0}" y="{y0}" width="{vw}" height="{vh}" fill="#fff"/>' + "".join(shapes) + '</svg>')
open(f"{tmp}/b.svg", "w").write(svg)
subprocess.run(["rsvg-convert", f"{tmp}/b.svg", "-o", f"{tmp}/b.png"], check=True)
pbm = subprocess.run(["magick", f"{tmp}/b.png", "-colorspace", "gray", "-resize", f"{w}x{h}!",
                      "-threshold", "55%", "-compress", "none", "pbm:-"],
                     check=True, capture_output=True, text=True).stdout.split()
W, H = int(pbm[1]), int(pbm[2])
px = [int(v) for v in pbm[3:]]
g = [px[i * W:(i + 1) * W] for i in range(H)]
at = lambda x, y: g[y][x] if x < W and y < H else 0
bits = [(0, 0, 1), (0, 1, 2), (0, 2, 4), (1, 0, 8), (1, 1, 16), (1, 2, 32), (0, 3, 64), (1, 3, 128)]
rows = []
for y in range(0, H, 4):
    row = ""
    for x in range(0, W, 2):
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
