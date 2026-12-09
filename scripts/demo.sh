#!/usr/bin/env bash
# rainshadow demo: builds everything, starts rainshadow-server on all interfaces (so other
# machines on the LAN can connect) with a fresh random write token, and prints the commands
# to run two clients in separate terminals, on this machine or another one.
#
#   scripts/demo.sh                          # 0.0.0.0:7878, state in ./.demo
#   HOST=10.0.1.20 scripts/demo.sh           # address clients should use (default: hostname)
#   BIND=127.0.0.1 scripts/demo.sh           # local only
#   PORT=7979 DEMO_DIR=/tmp/rk scripts/demo.sh
#
# Every client, on every machine, must add the server by the same reachable address ($URL):
# invite links carry the inviter's server URL, so 127.0.0.1 links only work on this machine.
# Plain HTTP: message content is end-to-end encrypted, but the write token and traffic
# metadata cross the LAN unencrypted. Fine for a home LAN demo, not for the internet.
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
# Generated once per demo dir, so clients that already added the server keep working.
if [[ ! -s "$DEMO_DIR/token" ]]; then
  (umask 077; od -An -tx1 -N16 /dev/urandom | tr -d ' \n' >"$DEMO_DIR/token")
fi
TOKEN="$(cat "$DEMO_DIR/token")"
SERVER="$ROOT/target/release/rainshadow-server"
CLIENT="$ROOT/target/release/rainshadow"

cat <<EOF

  rainshadow demo server: $URL   (listening on $BIND:$PORT, db: $DEMO_DIR/server.db)
  write token:         $TOKEN

  Every client must use $URL (not 127.0.0.1), on this machine and any other.
  On another machine: clone the repo, cargo build --release, then run
  target/release/rainshadow --data-dir <dir> and use the same /server add line below.
  (macOS may ask to allow incoming connections for rainshadow-server: allow it.)

  Terminal 2 (alice):
    $CLIENT --data-dir "$DEMO_DIR/alice"
      /server add $URL $TOKEN
      /network create ravenmoot alice
      /network invite              # prints the link (and copies it to the clipboard)

  Terminal 3 (bob):
    $CLIENT --data-dir "$DEMO_DIR/bob"
      /network join <link> bob     # alice's client must be running to admit bob

  Then, in either:
      /join #general               # creates or joins an open channel
      hello, flock!
      /reply <msgid> a threaded reply   (msgids are in the right-hand column)
      /query alice                 # DM
      /join #nest +i  then  /invite bob   # invite-only channel

  Ctrl-C here stops the server.

EOF

exec "$SERVER" --listen "$BIND:$PORT" --db "$DEMO_DIR/server.db" --write-token "$TOKEN"
