#!/usr/bin/env bash
# Local rainshadow demo: builds everything, starts rainshadow-server on localhost with a fresh
# random write token, and prints the commands to run two clients in separate terminals.
#
#   scripts/demo.sh              # port 7878, state in ./.demo
#   PORT=7979 DEMO_DIR=/tmp/rk scripts/demo.sh
#
# Ctrl-C stops the server. Delete $DEMO_DIR to start over.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PORT="${PORT:-7878}"
DEMO_DIR="${DEMO_DIR:-$ROOT/.demo}"
URL="http://127.0.0.1:$PORT"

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

  rainshadow demo server: $URL   (db: $DEMO_DIR/server.db)
  write token:         $TOKEN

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

exec "$SERVER" --listen "127.0.0.1:$PORT" --db "$DEMO_DIR/server.db" --write-token "$TOKEN"
