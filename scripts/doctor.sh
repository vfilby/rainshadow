#!/usr/bin/env bash
# Checks that this machine can build and test rainshadow. Read-only: installs nothing.
#
#   scripts/doctor.sh        (or: just doctor)
#
# Exit status is 1 if anything required is missing; optional tools only warn.
# `just setup` installs the project-level pieces (toolchain, node_modules, test browsers).
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DESKTOP="$ROOT/apps/rainshadow-desktop"
cd "$ROOT" || exit 1

# The doctor must not change the machine: stop rustup from installing the pinned toolchain
# as a side effect of `rustc --version`.
export RUSTUP_AUTO_INSTALL=0

if [[ -t 1 ]]; then
  GREEN=$'\033[32m' RED=$'\033[31m' YELLOW=$'\033[33m' DIM=$'\033[2m' RESET=$'\033[0m'
else
  GREEN="" RED="" YELLOW="" DIM="" RESET=""
fi

failures=0
warnings=0

ok() { printf '  %sok%s       %-22s %s%s%s\n' "$GREEN" "$RESET" "$1" "$DIM" "${2:-}" "$RESET"; }
fail() {
  failures=$((failures + 1))
  printf '  %smissing%s  %-22s %s\n' "$RED" "$RESET" "$1" "$2"
  printf '           %sfix: %s%s\n' "$DIM" "$3" "$RESET"
}
warn() {
  warnings=$((warnings + 1))
  printf '  %soptional%s %-22s %s\n' "$YELLOW" "$RESET" "$1" "$2"
  printf '           %sfix: %s%s\n' "$DIM" "$3" "$RESET"
}
have() { command -v "$1" >/dev/null 2>&1; }
first_line() { "$@" 2>/dev/null | head -n 1; }

echo "System"
if [[ "$(uname -s)" == "Darwin" ]]; then
  if clt="$(xcode-select -p 2>/dev/null)" && have cc; then
    ok "C toolchain" "$clt"
  else
    fail "C toolchain" "Xcode Command Line Tools not found" "xcode-select --install"
  fi
else
  if have cc; then
    ok "C toolchain" "$(first_line cc --version)"
  else
    fail "C toolchain" "no C compiler (cc)" "install gcc or clang"
  fi
  echo "  ${DIM}note: the desktop app is built and tested on macOS only${RESET}"
fi

echo "Rust"
want_rust="$(sed -n 's/^channel *= *"\(.*\)"/\1/p' rust-toolchain.toml)"
if have rustup; then
  ok "rustup" "$(first_line rustup --version)"
else
  fail "rustup" "not on PATH" \
    "brew install rustup, then add \"\$(brew --prefix rustup)/bin\" to PATH (or use https://rustup.rs)"
fi
if have cargo && have rustc; then
  if got_rust="$(rustc --version 2>/dev/null)" && [[ "$got_rust" == "rustc $want_rust "* ]]; then
    ok "rustc $want_rust" "$got_rust"
    for component in fmt clippy; do
      if v="$(cargo "$component" --version 2>/dev/null)"; then
        ok "cargo $component" "$v"
      else
        fail "cargo $component" "component not installed" "just setup   (rustup toolchain install)"
      fi
    done
  else
    fail "rustc $want_rust" "pinned toolchain not installed (rust-toolchain.toml)" \
      "just setup   (rustup toolchain install)"
  fi
else
  fail "cargo / rustc" "not on PATH" "install rustup (above); its bin dir provides cargo and rustc"
fi

echo "Node"
if have node; then
  # vite 8 needs ^20.19.0 || >=22.12.0
  if node -e 'const [a,b]=process.versions.node.split(".").map(Number);process.exit((a===20&&b>=19)||(a===22&&b>=12)||a>22?0:1)'; then
    ok "node" "$(node --version)"
  else
    fail "node" "$(node --version) is too old for vite (needs ^20.19 or >=22.12)" "mise use node@22 (or brew install node)"
  fi
else
  fail "node" "not on PATH" "mise use node@22 (or brew install node)"
fi
if have pnpm; then
  ok "pnpm" "$(first_line pnpm --version)"
else
  fail "pnpm" "not on PATH" "brew install pnpm (or: corepack enable pnpm)"
fi

echo "Desktop app ($(basename "$DESKTOP"))"
# Call the binaries in node_modules/.bin directly: `pnpm exec` may run an install first.
modules="$DESKTOP/node_modules"
if ! have node; then
  echo "  ${DIM}skipped: needs node${RESET}"
elif [[ -f "$modules/.modules.yaml" && -x "$modules/.bin/tauri" && -x "$modules/.bin/vite" ]]; then
  ok "node_modules" "tauri-cli $("$modules/.bin/tauri" --version 2>/dev/null | awk '{print $2}')"
  if [[ "$DESKTOP/pnpm-lock.yaml" -nt "$modules/.modules.yaml" ]]; then
    warn "node_modules" "pnpm-lock.yaml is newer than the last install" "just setup   (pnpm install --frozen-lockfile)"
  fi
  if [[ -x "$modules/.bin/playwright" ]]; then
    for browser in chromium webkit; do
      dirs="$(cd "$DESKTOP" && "$modules/.bin/playwright" install --dry-run "$browser" 2>/dev/null |
        sed -n 's/^ *Install location: *//p')"
      missing=""
      while IFS= read -r dir; do
        [[ -n "$dir" && ! -d "$dir" ]] && missing="$dir"
      done <<<"$dirs"
      if [[ -z "$dirs" ]]; then
        fail "playwright $browser" "could not ask playwright where it installs browsers" "just setup"
      elif [[ -n "$missing" ]]; then
        fail "playwright $browser" "not downloaded ($(basename "$missing")); needed by 'just e2e'" \
          "just setup   (playwright install chromium webkit)"
      else
        ok "playwright $browser" "$(basename "$(head -n 1 <<<"$dirs")")"
      fi
    done
  else
    fail "playwright" "not in node_modules" "just setup"
  fi
else
  fail "node_modules" "JS dependencies not installed" "just setup   (pnpm install --frozen-lockfile)"
fi

echo "Android app (optional: apps/rainshadow-android)"
sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Library/Android/sdk}}"
if have java && java -version 2>&1 | grep -qE 'version "(1[7-9]|[2-9][0-9])'; then
  ok "JDK 17+" "$(java -version 2>&1 | head -n 1)"
else
  warn "JDK 17+" "Gradle and the Android build need Java 17 or newer" "brew install openjdk@17"
fi
if [[ -d "$sdk/platforms" ]]; then
  ok "Android SDK" "$sdk"
else
  warn "Android SDK" "no SDK at $sdk (set ANDROID_HOME)" "Android Studio, or: brew install android-commandlinetools"
fi
ndk="${ANDROID_NDK_HOME:-$(ls -d "$sdk"/ndk/* 2>/dev/null | sort -V | tail -1)}"
if [[ -n "$ndk" && -d "$ndk" ]]; then
  ok "Android NDK" "$ndk"
else
  warn "Android NDK" "scripts/build-rust.sh needs it for the Rust core" "sdkmanager 'ndk;27.1.12297006'"
fi

echo "Optional"
if have just; then
  ok "just" "$(first_line just --version)"
else
  warn "just" "not on PATH; recipes in ./justfile need it" "brew install just (or: mise use just)"
fi
if have rsvg-convert; then
  ok "rsvg-convert" "$(first_line rsvg-convert --version)"
else
  warn "rsvg-convert" "only needed to regenerate app icons ('just icons')" "brew install librsvg"
fi

echo
if ((failures > 0)); then
  echo "${RED}doctor: $failures required item(s) missing${RESET}, $warnings optional"
  exit 1
fi
echo "${GREEN}doctor: ready to build and test${RESET} ($warnings optional item(s) missing)"
