#!/usr/bin/env bash
# rainshadow demo: builds everything, starts rainshadow-server on all interfaces (so other
# machines on the LAN can connect), mints a network creation link, and prints the commands
# to run two clients in separate terminals, on this machine or another one.
#
#   scripts/demo.sh                          # 0.0.0.0:7878, state in ./.demo
#   HOST=10.0.1.20 scripts/demo.sh           # address clients should use (default: hostname)
#   BIND=127.0.0.1 scripts/demo.sh           # local only
#   PORT=7979 DEMO_DIR=/tmp/rk scripts/demo.sh
#
# Every client, on every machine, must reach the server by the same address ($URL): creation
# and invite links carry the server URL, so 127.0.0.1 links only work on this machine.
# Plain HTTP: message content is end-to-end encrypted, but keys and traffic metadata cross
# the LAN unencrypted. Fine for a home LAN demo, not for the internet. Clients refuse plain
# HTTP to another machine unless RAINSHADOW_ALLOW_INSECURE_HTTP=1, so the commands below
# set it (unless the server is on 127.0.0.1). More creation links:
# target/release/rainshadow-server --db "$DEMO_DIR/server.db" ticket --allow-insecure-http --url "$URL".
#
# Ctrl-C stops the server. Delete $DEMO_DIR to start over.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PORT="${PORT:-7878}"
BIND="${BIND:-0.0.0.0}"
DEMO_DIR="${DEMO_DIR:-$ROOT/.demo}"
if [[ -z "${HOST:-}" ]]; then
  if [[ "$BIND" == "127.0.0.1" ]]; then
    HOST=127.0.0.1
  else
    HOST="$(hostname)"
    # A bare name without a domain may not resolve elsewhere; fall back to the LAN IP.
    if [[ "$HOST" != *.* ]]; then
      HOST="$(ipconfig getifaddr en0 2>/dev/null || ipconfig getifaddr en1 2>/dev/null || echo "$HOST")"
    fi
  fi
fi
URL="http://$HOST:$PORT"

cd "$ROOT"
echo "building (first build compiles OpenMLS + libcrux; give it a minute)…"
cargo build --release -p rainshadow-server -p rainshadow-tui

mkdir -p "$DEMO_DIR/alice" "$DEMO_DIR/bob"
SERVER="$ROOT/target/release/rainshadow-server"
CLIENT="$ROOT/target/release/rainshadow"
# A fresh single-use creation link per run (the owner's way of admitting a network).
CREATE_LINK="$("$SERVER" --db "$DEMO_DIR/server.db" ticket --allow-insecure-http --url "$URL" 2>/dev/null)"
INSECURE=""
if [[ "$HOST" != "127.0.0.1" && "$HOST" != "localhost" ]]; then
  INSECURE="RAINSHADOW_ALLOW_INSECURE_HTTP=1 "
fi

cat <<EOF

  rainshadow demo server: $URL   (listening on $BIND:$PORT, db: $DEMO_DIR/server.db)
  creation link (single use): $CREATE_LINK

  Every client must use $URL (not 127.0.0.1), on this machine and any other.
  On another machine: clone the repo, cargo build --release, then run
  ${INSECURE}target/release/rainshadow --data-dir <dir>; links carry the server address.
  (macOS may ask to allow incoming connections for rainshadow-server: allow it.)

  Terminal 2 (alice):
    ${INSECURE}$CLIENT --data-dir "$DEMO_DIR/alice"
      /network create $CREATE_LINK kpod alice
      /network invite              # prints the link (and copies it to the clipboard)

  Terminal 3 (bob):
    ${INSECURE}$CLIENT --data-dir "$DEMO_DIR/bob"
      /network join <link> bob     # alice's client must be running to admit bob

  Then, in either:
      /join #general               # creates or joins an open channel
      hello, pod!
      /reply <msgid> a threaded reply   (msgids are in the right-hand column)
      /query alice                 # DM
      /join #offshore +i  then  /invite bob   # invite-only channel
      /dev on   then  /dev                # IDs, epochs, generations, fingerprints

  Ctrl-C here stops the server.

EOF

exec "$SERVER" --listen "$BIND:$PORT" --db "$DEMO_DIR/server.db"
