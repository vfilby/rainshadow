# rainshadow assets

- `rainshadow.svg` is the app mark: a mountain range on a night-sky tile, with a cloud raining
  on the windward (left) slope and a clear, moonlit sky in the lee. That dry lee side is the
  rain shadow. It's drawn on Apple's 1024 icon grid (an 824 px rounded tile with 100 px
  margins), so it goes straight into a macOS `.icns`. A moonlit rim (`#a3acd6`) traces the skyline
  so the near-black range doesn't sink into the dark sky, and the cloud is kept small so it
  doesn't crowd the peak. It reads down to 16 px: cloud, peak and moon stay distinct; the rain
  streaks and stars drop out.
- `alternatives/` holds the other concepts: `mountains-A.svg` (layered ridgelines into mist under
  a moon), `mountains-C.svg` (a range under a large moon with a raven gliding across it) and
  `mountains-B.svg` (a copy of the chosen mark).
- The terminal client's braille banner lives in `crates/rainshadow-tui/src/banner.rs` and is
  generated from the shapes in `rainshadow.svg` by `scripts/banner.sh` (variants: `rainshadow`,
  `ridge`, `moon`).

Palette: sky `#232b4d` → `#0c1022`, moon and snow `#ece6d3`, mountain ink `#07080c`,
cloud `#c9cfe6`, rain `#8d97c4`. The TUI draws the banner and status buffer in xterm colour 105
(soft violet).

## App icons

The desktop app's icon set (`apps/rainshadow-desktop/src-tauri/icons/`) is generated from
`rainshadow.svg`:

```sh
cd apps/rainshadow-desktop && pnpm icons
```

That needs `rsvg-convert` (`brew install librsvg`); the Tauri CLI produces the `.icns`, `.ico`
and PNG sizes.
