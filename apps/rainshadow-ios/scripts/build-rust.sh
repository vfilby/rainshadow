#!/bin/bash
# Build rainshadow-ffi as a static library for the iOS slice being built.
#
# From Xcode (a build phase): picks the slice from PLATFORM_NAME. By hand:
#   scripts/build-rust.sh sim      # aarch64-apple-ios-sim
#   scripts/build-rust.sh device   # aarch64-apple-ios
# Output: <repo>/target/<triple>/release/librainshadow_ffi.a (always optimized: MLS and the
# post-quantum KEM are far too slow unoptimized).
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../../.." && pwd)"

which="${1:-}"
if [ -z "$which" ]; then
  case "${PLATFORM_NAME:-}" in
    iphonesimulator) which=sim ;;
    iphoneos) which=device ;;
    *) echo "build-rust.sh: say sim or device (PLATFORM_NAME=${PLATFORM_NAME:-unset})" >&2; exit 2 ;;
  esac
fi
case "$which" in
  sim) triple=aarch64-apple-ios-sim ;;
  device) triple=aarch64-apple-ios ;;
  *) echo "build-rust.sh: unknown slice $which" >&2; exit 2 ;;
esac

# Xcode exports SDKROOT and friends for the iOS SDK; host build scripts (build.rs, proc
# macros) must not see them or they link against the wrong SDK.
unset SDKROOT LIBRARY_PATH CPATH MACOSX_DEPLOYMENT_TARGET TVOS_DEPLOYMENT_TARGET WATCHOS_DEPLOYMENT_TARGET
export IPHONEOS_DEPLOYMENT_TARGET=17.0
export PATH="$HOME/.cargo/bin:/opt/homebrew/opt/rustup/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin"

cd "$repo"
rustup target list --installed | grep -qx "$triple" || rustup target add "$triple"
cargo build -p rainshadow-ffi --release --locked --target "$triple"
echo "built $repo/target/$triple/release/librainshadow_ffi.a"
