# rainshadow assets

- `raven.svg` is the app mark: a raven perched on a branch in front of a pale moon, on a night-sky
  tile. It's drawn on Apple's 1024 icon grid (an 824 px rounded tile with 100 px margins), so it
  can go straight into a macOS `.icns`.
- The terminal client's ASCII raven banner lives in `crates/rainshadow-tui/src/banner.rs`.

Palette: sky `#232b4d` → `#0c1022`, moon `#ece6d3`, raven `#07080c`, wing sheen `#2a3150`.
The TUI uses xterm colour 105 (soft violet) for the banner and status buffer.

## Building a macOS `.icns` (for a future GUI app)

Requires `rsvg-convert` (`brew install librsvg`) and `iconutil` (included with macOS).

```sh
mkdir -p build/rainshadow.iconset
for s in 16 32 128 256 512; do
  rsvg-convert -w $s        -h $s        assets/raven.svg -o build/rainshadow.iconset/icon_${s}x${s}.png
  rsvg-convert -w $((s*2))  -h $((s*2))  assets/raven.svg -o build/rainshadow.iconset/icon_${s}x${s}@2x.png
done
iconutil -c icns build/rainshadow.iconset -o build/rainshadow.icns
```

At 16 and 32 px, the moon and silhouette still read clearly, but the wing line and eye don't
show. If a simpler small-size variant is ever needed, drop the wing path and the branch twig.
