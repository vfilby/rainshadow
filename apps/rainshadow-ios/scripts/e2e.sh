#!/bin/bash
# End-to-end UI test on a simulator: a real rainshadow-server, the app, and a headless peer.
#   scripts/e2e.sh [simulator id or name]      (default: a booted simulator named Rainshadow-POC)
# Screenshots land in build/e2e-shots/.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
ios="$(cd "$here/.." && pwd)"
repo="$(cd "$ios/../.." && pwd)"
sim="${1:-$(xcrun simctl list devices | grep -m1 "Rainshadow-POC" | grep -oE "[0-9A-F-]{36}")}"
work="$(mktemp -d)"
shots="$ios/build/e2e-shots"
mkdir -p "$shots"
port=$((20000 + RANDOM % 20000))

cleanup() {
  [ -n "${peer_pid:-}" ] && kill "$peer_pid" 2>/dev/null || true
  [ -n "${server_pid:-}" ] && kill "$server_pid" 2>/dev/null || true
  rm -rf "$work"
}
trap cleanup EXIT

export PATH="$HOME/.cargo/bin:$PATH"
cd "$repo"
cargo build --release -q -p rainshadow-server --bin rainshadow-server
cargo build --release -q -p rainshadow-ffi --example peer
target/release/rainshadow-server --listen 127.0.0.1:$port --db "$work/server.db" > "$work/server.log" 2>&1 &
server_pid=$!
sleep 1
link="$(target/release/rainshadow-server --db "$work/server.db" ticket --url "http://127.0.0.1:$port" | grep -o 'rainshadow://[^ ]*' | head -1)"
[ -n "$link" ] || { echo "no creation link"; cat "$work/server.log"; exit 1; }

target/release/examples/peer "$work/bob" "$work/invite" > "$work/peer.log" 2>&1 &
peer_pid=$!

# A clean install: the test starts from first run.
xcrun simctl uninstall "$sim" com.eff3.rainshadow.ios 2>/dev/null || true

cd "$ios"
xcodegen generate -q
TEST_RUNNER_CREATE_LINK="$link" TEST_RUNNER_INVITE_OUT="$work/invite" TEST_RUNNER_SHOTS_DIR="$shots" \
  xcodebuild test -project Rainshadow.xcodeproj -scheme Rainshadow \
    -destination "id=$sim" -derivedDataPath build \
    -only-testing:RainshadowUITests/TwoPartyTests/testSetupCreateInviteAndTalk \
    -resultBundlePath "build/e2e-$(date +%s).xcresult" 2>&1 \
  | grep -E "Test Case|error:|failed|passed|TEST (SUCCEEDED|FAILED)" || true
echo "--- peer"; cat "$work/peer.log"
echo "screenshots: $shots"
