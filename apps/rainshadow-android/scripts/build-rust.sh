#!/bin/bash
# Build rainshadow-ffi (with its JNI entry points, crates/rainshadow-ffi/src/jni.rs) as a
# shared library per Android ABI, where Gradle packages it:
# app/src/main/jniLibs/<abi>/librainshadow_ffi.so.
#
#   scripts/build-rust.sh                  # every ABI the APK ships
#   scripts/build-rust.sh arm64-v8a        # some of them (an emulator on a Mac: arm64-v8a)
#
# Needs the NDK: $ANDROID_NDK_HOME, or the newest one under $ANDROID_HOME/ndk. Always
# optimized: MLS and the post-quantum KEM are far too slow unoptimized.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
android="$(cd "$here/.." && pwd)"
repo="$(cd "$android/../.." && pwd)"

# The oldest Android the app runs on (minSdk in app/build.gradle.kts); keep in sync.
API=24

sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Library/Android/sdk}}"
ndk="${ANDROID_NDK_HOME:-}"
if [ -z "$ndk" ]; then
  ndk="$(ls -d "$sdk"/ndk/* 2>/dev/null | sort -V | tail -1 || true)"
fi
[ -d "$ndk" ] || { echo "build-rust.sh: no NDK (set ANDROID_NDK_HOME)" >&2; exit 2; }
export ANDROID_NDK_HOME="$ndk" ANDROID_NDK_ROOT="$ndk"
case "$(uname -s)" in
  Darwin) host=darwin-x86_64 ;; # the NDK's macOS toolchain is universal
  Linux) host=linux-x86_64 ;;
  *) echo "build-rust.sh: unsupported host $(uname -s)" >&2; exit 2 ;;
esac
bin="$ndk/toolchains/llvm/prebuilt/$host/bin"

abis=("$@")
[ ${#abis[@]} -gt 0 ] || abis=(arm64-v8a armeabi-v7a x86_64)

cd "$repo"
for abi in "${abis[@]}"; do
  case "$abi" in
    arm64-v8a) triple=aarch64-linux-android; clang=aarch64-linux-android ;;
    armeabi-v7a) triple=armv7-linux-androideabi; clang=armv7a-linux-androideabi ;;
    x86_64) triple=x86_64-linux-android; clang=x86_64-linux-android ;;
    *) echo "build-rust.sh: unknown ABI $abi" >&2; exit 2 ;;
  esac
  rustup target list --installed | grep -qx "$triple" || rustup target add "$triple"
  t="${triple//-/_}"
  T="$(echo "$t" | tr '[:lower:]' '[:upper:]')"
  export "CC_$t=$bin/$clang$API-clang"
  export "CXX_$t=$bin/$clang$API-clang++"
  export "AR_$t=$bin/llvm-ar"
  export "CARGO_TARGET_${T}_LINKER=$bin/$clang$API-clang"
  # 16 KB pages (Android 15+ devices may use them); harmless on 4 KB ones.
  export "CARGO_TARGET_${T}_RUSTFLAGS=-C link-arg=-Wl,-z,max-page-size=16384"
  # CARGO_CMD=clippy lints the Android-only code (jni.rs, the core's flock) instead.
  if [ "${CARGO_CMD:-build}" = clippy ]; then
    cargo clippy -p rainshadow-ffi -p rainshadow-core --release --target "$triple" -- -D warnings
    continue
  fi
  # A shared library for Android only (Cargo.toml keeps staticlib + rlib: a cdylib doesn't
  # link for iOS, whose build uses the same crate).
  cargo rustc -p rainshadow-ffi --lib --release --locked --target "$triple" --crate-type cdylib
  out="$android/app/src/main/jniLibs/$abi"
  mkdir -p "$out"
  "$bin/llvm-strip" --strip-unneeded -o "$out/librainshadow_ffi.so" "target/$triple/release/librainshadow_ffi.so"
  echo "built $out/librainshadow_ffi.so"
done
