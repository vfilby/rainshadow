#!/bin/bash
# Launcher icons for Android 7.x (no adaptive icons before 8.0) from assets/rainshadow.svg.
# Android 8+ uses the adaptive icon (res/mipmap-anydpi-v26, res/drawable/ic_launcher_*.xml).
# Needs rsvg-convert (brew install librsvg).
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
android="$(cd "$here/.." && pwd)"
svg="$android/../../assets/rainshadow.svg"

for spec in mdpi:48 hdpi:72 xhdpi:96 xxhdpi:144 xxxhdpi:192; do
  density="${spec%%:*}"
  px="${spec##*:}"
  out="$android/app/src/main/res/mipmap-$density"
  mkdir -p "$out"
  rsvg-convert -w "$px" -h "$px" "$svg" -o "$out/ic_launcher.png"
  echo "$out/ic_launcher.png"
done
