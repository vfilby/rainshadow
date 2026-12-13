# rainshadow build recipes. `just` lists them; `just doctor` checks this machine.
# Install just: brew install just (or: mise use just).

set shell := ["bash", "-euo", "pipefail", "-c"]

desktop := justfile_directory() / "apps/rainshadow-desktop"
# the desktop bundles for this OS: `just app` builds the first, `just release` all of them
bundles := if os() == "macos" { "app,dmg" } else if os() == "windows" { "nsis,msi" } else { "deb,appimage" }

# list the recipes
default:
    @just --list --unsorted

# --- setup ---------------------------------------------------------------------------

# check that this machine has everything needed to build and test (installs nothing)
[group('setup')]
doctor:
    @scripts/doctor.sh

# install project dependencies: pinned Rust toolchain, node_modules, Playwright browsers
[group('setup')]
setup:
    rustup toolchain install
    cd "{{ desktop }}" && pnpm install --frozen-lockfile
    cd "{{ desktop }}" && pnpm exec playwright install chromium webkit
    @scripts/doctor.sh

# install node_modules when the lockfile has moved past what's installed (pnpm keeps a copy
# of the installed lockfile in node_modules/.pnpm/lock.yaml); every pnpm recipe runs this first
[private]
deps:
    @cd "{{ desktop }}" && cmp -s pnpm-lock.yaml node_modules/.pnpm/lock.yaml 2>/dev/null \
        || pnpm install --frozen-lockfile

# --- build ---------------------------------------------------------------------------

# build every crate (server, TUI, desktop shell) in debug
[group('build')]
build:
    cargo build --workspace

# debug desktop app (rainshadow.app on macOS, NSIS installer on Windows, .deb on Linux) -> target/debug/bundle/
[group('build')]
app: deps
    cd "{{ desktop }}" && pnpm tauri build --debug --bundles {{ replace_regex(bundles, ',.*', '') }}

# release desktop bundles (.app + .dmg, NSIS + .msi, or .deb + AppImage) -> target/release/bundle/
[group('build')]
release: deps
    cd "{{ desktop }}" && pnpm tauri build --bundles {{ bundles }}

# regenerate the app icons from assets/rainshadow.svg (needs rsvg-convert)
[group('build')]
icons: deps
    cd "{{ desktop }}" && pnpm icons

# Android debug APK for one ABI (arm64-v8a: phones and Apple-silicon emulators) -> apps/rainshadow-android/app/build/outputs/apk/debug/
[group('build')]
android abi="arm64-v8a":
    cd apps/rainshadow-android && ./gradlew assembleDebug -PrustAbis={{ abi }}

# Android release APK, every ABI, signed with the debug key (CI signs with the release key)
[group('build')]
android-release:
    cd apps/rainshadow-android && ./gradlew assembleRelease

# build and install the Android debug app on the connected device or emulator
[group('run')]
android-run abi="arm64-v8a":
    cd apps/rainshadow-android && ./gradlew installDebug -PrustAbis={{ abi }}
    adb shell am start -n com.eff3.rainshadow.debug/com.eff3.rainshadow.MainActivity

# --- run -----------------------------------------------------------------------------

# the real desktop app, hot-reloading the UI
[group('run')]
dev: deps
    cd "{{ desktop }}" && pnpm tauri dev

# the UI in a browser against the mock backend (no Rust, no crypto)
[group('run')]
ui: deps
    cd "{{ desktop }}" && pnpm dev

# the terminal client; arguments are passed through, e.g. `just tui --fake`
[group('run')]
tui *args:
    cargo run -p rainshadow-tui -- {{ args }}

# local demo server plus the commands for two clients
[group('run')]
demo:
    scripts/demo.sh

# --- test ----------------------------------------------------------------------------

# Rust tests and frontend unit tests
[group('test')]
test: test-rust test-ui

# cargo test for the whole workspace
[group('test')]
test-rust:
    cargo test --workspace

# vitest unit tests for the frontend
[group('test')]
test-ui: deps
    cd "{{ desktop }}" && pnpm test

# Playwright against the mock backend (chromium + webkit smoke)
[group('test')]
e2e: deps
    cd "{{ desktop }}" && pnpm e2e

# clippy (warnings are errors) and svelte-check
[group('test')]
check: deps
    cargo clippy --workspace --all-targets -- -D warnings
    cd "{{ desktop }}" && pnpm check

# everything a change should pass before it merges
[group('test')]
all: doctor check test e2e
