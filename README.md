# rookery

An end-to-end encrypted, metadata-minimizing chat system with IRC-style naming
(networks, `#channels`, queries, nicks, ops) and a weechat-style terminal client.
A rookery is a raven colony.

* **MLS** (OpenMLS) with the post-quantum hybrid **X-Wing** ciphersuite (X25519 + ML-KEM-768).
* **Dead-drop server:** clients post sealed blobs to rotating, derived 32-byte mailbox IDs
  and poll them. The server has no accounts, user IDs, group IDs or names.
* Self-hosted or central: the same `rookery-server` binary.

Status: proof of concept. See `SPEC.md` for the design and `TEAM.md` for the build plan.

## Layout

| Crate | What |
|---|---|
| `crates/rookery-proto` | wire formats, mailbox derivation, outer seal, invite links |
| `crates/rookery-server` | `rookery-server` relay (axum + SQLite) |
| `crates/rookery-core` | client engine (MLS, mailboxes, local state) |
| `crates/rookery-tui` | `rookery` terminal client |
| `crates/rookery-e2e` | end-to-end tests: real server over HTTP + clients + server-DB plaintext scan |
| `scripts/demo.sh` | local demo: starts a server, prints client commands |

## Build

```sh
cargo build --workspace     # toolchain 1.91.1 is pinned and installed automatically by rustup
cargo test --workspace
```

## Quick start

The fast way is `scripts/demo.sh`: it builds release binaries, starts a server on
`127.0.0.1:7878` with a random write token (kept in `.demo/token`), and prints the exact
commands for two clients. By hand:

```sh
cargo build --release

# 1. server (prints a generated write token on first start; --show-token prints it again)
target/release/rookery-server --listen 127.0.0.1:7878 --db rookery.db

# 2. first client (terminal 2): state defaults to ~/Library/Application Support/rookery
target/release/rookery --data-dir /tmp/rookery-alice
#   /server add http://127.0.0.1:7878 <token>
#   /network create ravenmoot alice
#   /network invite                 → copies a rookery:// link to the clipboard; send it to bob

# 3. second client (terminal 3)
target/release/rookery --data-dir /tmp/rookery-bob
#   /network join <link> bob        (paste the link; or just `/network join bob` to read it
#                                    from the clipboard. alice's client must be running to admit bob)
```

`rookery --fake` runs the UI against canned data, with no server and no crypto.

### Command cheat sheet

| Command | What it does |
|---|---|
| `/server add <url> <token>` · `/server list` | register a dead-drop server |
| `/network create <name> [nick]` | new encrypted network; you're its first op (`@`) |
| `/network invite` | single-use `rookery://` invite link, copied to the clipboard (ops only; stay online until they join) |
| `/network join [<link>] <nick>` | join a network from an invite link (pasted, even if wrapped; omit it to read the clipboard) |
| `/network list` | networks you're on |
| `/nick <nick>` | change your nick on the current network |
| `/list` | channel directory (open channels + `+i` channels you're in) |
| `/join #chan` | join an open channel, or create it if it doesn't exist |
| `/join #chan +i` | create an invite-only channel (never listed in the directory) |
| `/invite <nick> [#chan]` | add a network member to a channel you're in |
| `/part [reason]` · `/close` | leave a channel / close a query |
| `/topic [text]` | show or set the channel topic |
| `/names` · `/whois <nick>` | members (`@` = op) · nick details incl. key fingerprint |
| `/query <nick>` · `/msg <nick\|#chan> <text>` | DM (its own 2-member MLS group) · one-off message |
| `/me <text>` | action |
| `/reply <msgid> <text>` | threaded reply (msgid prefix from the right-hand column; `/ids` or F2 toggles it) |
| `/thread <msgid>` | open the thread view (typing replies in-thread; Esc closes) |
| `/edit <msgid> <text>` · `/react <msgid> <emoji>` | edit your own message · toggle a reaction |
| `/op <nick>` · `/deop <nick>` | grant/revoke network op |
| `/buffer <n>` · Alt-1..9 · Ctrl-N/P | switch buffers |
| `/poll` · `/help [cmd]` · `/quit` | poll now · help · exit |

Keys: PgUp/PgDn scroll, Up/Down input history, Tab completes nicks, Ctrl-A/E/U/K/W edit the line.
