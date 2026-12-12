# rainshadow

*Gather where the storm doesn't reach. Private communication sheltered from the clouds.*

An end-to-end encrypted, metadata-minimizing chat system with IRC-style naming
(networks, open and secret `#channels`, queries, nicks, ops). Two equal clients on one core: a
weechat-style terminal client and a macOS desktop app, plus native iOS and Android apps (proofs of
concept, `apps/rainshadow-ios`, `apps/rainshadow-android`). A rain shadow is the dry lee side of a mountain range, where the clouds have already dropped
their rain; the mountain range is the project mark.

* **MLS** (OpenMLS) with the post-quantum hybrid **X-Wing** ciphersuite (X25519 + ML-KEM-768).
* **Dead-drop server:** clients post sealed blobs to rotating, derived 32-byte mailbox IDs
  and poll them. The server has no accounts, user IDs, group IDs or names.
* Self-hosted or central: the same `rainshadow-server` binary.
* **Notifications** (iOS) without telling the server anything: members wake each other through a
  blind push relay, `rainshadow-push`, with caps that only the relay can open (SPEC §8.9).

Status: prototype. See `SPEC.md` for the protocol, `GUI.md` for the desktop app, and
`TEAM.md` / `TEAM-GUI.md` for how it was built.

Client protocol **v2** (secret channels): data dirs and invite links from v1 clients don't
work with this version, and say so. Move the old data dir aside, recreate the network and
hand out new links. The server is unchanged (an old server keeps working).

Channels are their MLS groups, not their names: any number of channels may share a name, and
a secret channel always shows a tag derived from its group, like `#offshore~n7edv4`, the same for
every member and never depending on which other channels you're in (SPEC §8.2a). Commands take
`#chan` when that's unambiguous among your channels, or `#chan~tag` (any 6+ characters of the
tag). Data dirs from before this change are migrated when opened.

Files and pictures (up to 64 MB) are shared end to end encrypted too: the file is sealed in
chunks under a fresh key that only travels inside MLS, and stored in ordinary server slots
(SPEC §8.8). TUI: `/attach <path> [caption]`, `/save <msgid>`; app: 📎, drop, or paste.
The server keeps files for its TTL (14 days by default); ones you've sent or opened stay on
your machine.

## Layout

| Path | What |
|---|---|
| `crates/rainshadow-proto` | wire formats, mailbox derivation, outer seal, invite links |
| `crates/rainshadow-server` | `rainshadow-server` relay (axum + SQLite) |
| `crates/rainshadow-push` | `rainshadow-push` push relay for notifications (wake caps → APNs) |
| `crates/rainshadow-core` | client engine (MLS, mailboxes, local state), shared by both clients |
| `crates/rainshadow-commands` | slash-command parser, shared by both clients |
| `crates/rainshadow-tui` | `rainshadow` terminal client |
| `apps/rainshadow-desktop` | `rainshadow.app` desktop client (Tauri 2 + Svelte 5), see its README |
| `crates/rainshadow-dto` | display DTOs shared by the GUI clients (desktop bridge, iOS, Android) |
| `crates/rainshadow-ffi` | C ABI (iOS) and JNI (Android) over the core (JSON DTOs in and out; keys stay in Rust) |
| `apps/rainshadow-ios` | iOS app (SwiftUI, no web view), see its README |
| `apps/rainshadow-android` | Android app for phones and tablets (Kotlin + Compose, no web view, no Google services), see its README |
| `crates/rainshadow-e2e` | end-to-end tests: real server over HTTP + clients + server-DB plaintext scan |
| `scripts/demo.sh` | demo: starts a LAN-reachable server, prints client commands |
| `docker/` | container images and compose files: server (optional Tailscale) and push relay; see its README |
| `HomebrewFormula/` | Homebrew formulas (`rainshadow`, `rainshadow-push`): this repo is its own tap |
| `VERSION`, `crates/rainshadow-version` | MAJOR.MINOR; every binary's version and git hash (see Versions) |
| `scripts/bump.sh`, `scripts/version.sh`, `scripts/publish-image.sh` | bump MAJOR/MINOR; print the version; rebuild a release's images |
| `.github/workflows/images.yml` | CI: server-side tests, then the server and push relay images |
| `.github/workflows/desktop.yml` | CI: the macOS app, released on GitHub for every build on main |
| `.github/workflows/android.yml` | CI: the Android APK, attached to the same release (`scripts/github-release.sh`) |

## Install

```sh
# terminal client and server (builds from source)
brew tap vfilby/rainshadow https://github.com/vfilby/rainshadow.git
brew install rainshadow            # brew upgrade rainshadow for new releases

# server, the usual way
cp docker/env.example docker/.env && $EDITOR docker/.env
docker compose -f docker/compose.yaml up -d
```

Server setup, Tailscale, updates and backups: `docker/README.md`. Release notes:
`CHANGELOG.md`. The macOS app: download the `.dmg` from the latest
[release](https://github.com/vfilby/rainshadow/releases/latest); it tells you when there's a
newer one.

### Versions

`MAJOR.MINOR.PATCH`, e.g. `0.2.17`. MAJOR.MINOR is in `VERSION` and only changes with
`scripts/bump.sh minor|major`; PATCH is the number of commits since `VERSION` last changed,
so every commit has its own number and every build on main is a GitHub release `v0.2.17`.
Binaries also carry the commit they were built from (`rainshadow --version` →
`rainshadow 0.2.17 (3f9c2a1b0)`). `scripts/version.sh --hash` prints both for a checkout;
builds without the git history (Docker, Homebrew) get them from `RAINSHADOW_VERSION` and
`RAINSHADOW_GIT_HASH`.

## Build

Recipes live in the [`justfile`](justfile) (`brew install just`); `just` lists them all.

```sh
just doctor     # check this machine: rustup, Node, pnpm, node_modules, Playwright browsers
just setup      # install the pinned Rust toolchain, node_modules and the test browsers
just build      # cargo build --workspace
just test       # cargo test --workspace + frontend unit tests
just e2e        # Playwright UI tests against the mock backend
just check      # clippy + svelte-check
just app        # debug app   → target/debug/bundle/macos/rainshadow.app
just release    # release app → target/release/bundle/ (.app + .dmg)
```

You need rustup, Node (20.19+ or 22.12+) and pnpm yourself; `just doctor` says what is
missing and how to get it. Without just, the recipes are plain `cargo` and `pnpm` commands:

```sh
cargo build --workspace     # the pinned toolchain (rust-toolchain.toml) is installed by rustup
cargo test --workspace
cd apps/rainshadow-desktop && pnpm install && pnpm tauri build --bundles app
```

## Quick start

### Server

Everyone on a network uses the same server. It only relays sealed, anonymous blobs. Its
owner decides which networks it hosts, by handing out single-use creation links; after that
the owner has nothing to manage (no accounts, no members).

```sh
cargo build --release
target/release/rainshadow-server --listen 127.0.0.1:7878 --db rainshadow.db
# in another terminal, whenever someone may create a network:
target/release/rainshadow-server --db rainshadow.db ticket --url http://127.0.0.1:7878
#   → rainshadow://127.0.0.1:7878/create?v=3&tls=0&t=…   (single use, valid 30 days)
```

Writes need the network's own key, which every member holds and which changes whenever
someone leaves or is removed, so ex-members can't write to (or watch) the network afterwards
(`SPEC.md` §6.3, §7.4).

Clients only use plain HTTP to a server on the same machine. For anyone else the server needs
HTTPS: run it with Docker behind Tailscale (`docker/README.md`), behind your own TLS proxy, or
give it a certificate (`--tls-cert`, `--tls-key`). `ticket --url` must then be the https URL.

`scripts/demo.sh` does this for you and prints the client commands below with a fresh
creation link. It listens on `0.0.0.0` so clients on other machines can connect, and prints
the URL to use (this machine's hostname; override with `HOST=…`, or `BIND=127.0.0.1` for
local only). Creation and invite links carry the server URL, so mint them with that
reachable URL, not `127.0.0.1`. The demo is plain HTTP across the LAN, so its client
commands set `RAINSHADOW_ALLOW_INSECURE_HTTP=1`; never use that beyond a demo.

On a fresh machine: clone, `cargo build --release` for the TUI; for the desktop app also
`cd apps/rainshadow-desktop && pnpm install` (and `pnpm exec playwright install chromium
webkit` only if you want to run the GUI e2e tests).

### Push relay (notifications)

Optional. The iOS app can be woken when someone mentions you, writes in a query or invites
you (SPEC §8.9). Senders' clients pass the recipient's wake cap to the push relay, which opens
it, merges wakes per device and sends one content-free APNs push. The rainshadow server isn't
involved. There is one relay per app build (it needs that app's APNs key), whichever servers
its users are on.

```sh
rainshadow-push --keys relay-keys.json key new     # once: the relay's key; prints ID + public key
rainshadow-push --keys relay-keys.json key list    # what the app is built with (RS_PUSH_RELAY_KEY_ID / _KEY)
rainshadow-push --keys relay-keys.json --listen 127.0.0.1:7979 \
  --apns-key AuthKey_XXXXXXXXXX.p8 --apns-key-id XXXXXXXXXX --apns-team-id XXXXXXXXXX \
  --apns-topic com.eff3.rainshadow.ios
```

Without `--apns-key` it runs and logs instead of pushing (development). Every setting can also
be an environment variable (`RAINSHADOW_PUSH_LISTEN`, `RAINSHADOW_PUSH_KEYS`,
`RAINSHADOW_PUSH_APNS_KEY`, `…_KEY_ID`, `…_TEAM_ID`, `…_TOPIC`) or a line in a TOML file given
with `--config` (`listen = "…"`, `keys = "…"`, `apns_key = "…"`, …). Phones reach it from
anywhere, so it needs public HTTPS in front of it. Running it in Docker (the image
`ghcr.io/vfilby/rainshadow-push`, `docker/push.compose.yaml`): `docker/README.md`,
"Push relay". With Homebrew: `brew install --HEAD rainshadow-push` from this tap (a plain
`brew install` once a release contains it), then `brew services start rainshadow-push`.

**Which relays a client wakes people through.** Only relays on its allowlist, so a member
can't aim everyone's client at a server of theirs: the TUI and desktop app read
`RAINSHADOW_PUSH_RELAYS` (comma-separated URLs; unset = they wake nobody), the iOS app uses the
relay it was built with. Wakes follow the same rules as server connections: HTTPS, or plain
HTTP to this machine only.

### Terminal client

```sh
target/release/rainshadow --data-dir /tmp/rainshadow-alice
#   /network create <creation link> kpod alice
#   /network invite                 → copies a rainshadow:// link to the clipboard; send it to bob

target/release/rainshadow --data-dir /tmp/rainshadow-bob          # another terminal
#   /network join <link> bob        (paste the link; or just `/network join bob` to read it
#                                    from the clipboard. alice's client must be running to admit bob)
```

`rainshadow --fake` runs the UI against canned data, with no server and no crypto.
`/help start` walks through first steps; `/set` shows the settings in `tui.conf`.

### iOS app

`cd apps/rainshadow-ios && xcodegen generate && open Rainshadow.xcodeproj`, then Run. It always
encrypts its data at rest (a passcode on first run, Face ID optional) and locks whenever it
leaves the foreground. Details, security model and the end-to-end test:
`apps/rainshadow-ios/README.md`.

### Android app

Sideloaded: install `rainshadow-X.Y.Z-android.apk` from the latest GitHub release on a phone or
tablet with Android 7.0 or newer; later releases install over it. To build it yourself:
`just android-run` (needs the Android SDK and NDK; `just doctor` checks). Like the iOS app it
always encrypts its data at rest (a passcode on first run, fingerprint or face optional) and
locks whenever it leaves the foreground. Details and security model:
`apps/rainshadow-android/README.md`.

### Desktop app

Open `rainshadow.app`. The first-run screen creates a network (from a creation link) or
joins one with an invite link. **Invite…** in a network's menu makes a link; the copy is
hidden from clipboard managers and cleared after two minutes.

The app and the TUI default to the same data dir (`~/Library/Application Support/rainshadow`,
same identity), and only one client can open it at a time. If the TUI has it open, the app
says so and offers Retry, or a different data dir. `RAINSHADOW_DATA_DIR=<dir>` pins it.

For development, `cd apps/rainshadow-desktop && pnpm dev` runs the UI in a browser against a
mock backend (no server, no crypto).

### Encryption at rest

A new data dir is encrypted from the start: on first run every client asks for a passcode,
and everything private (MLS keys, network secrets and write keys, nicks, channel names,
history, the offline queue) is encrypted with a random key that only the passcode, or Touch ID
in a signed app, unlocks. Clients then ask for it before starting. You can decline on first
run (TUI `--no-encrypt`, or "Continue without encryption" in the app); the files are then
plaintext, readable only by your user (0700/0600). Data dirs from before 0.1 stay as they
were until you encrypt them.

```sh
rainshadow                           # first run: asks for a new passcode twice; later: unlocks
rainshadow --new-passcode-cmd "op read op://Private/rainshadow/password"   # first run, scripted
rainshadow --encrypt                 # encrypt an existing plaintext data dir, exits
rainshadow                           # asks for the passcode (no echo), then starts
rainshadow --passcode-cmd "op read op://Private/rainshadow/password"   # or from a password manager
rainshadow --change-passcode         # rewraps the key; nothing else is rewritten
rainshadow --decrypt                 # back to plaintext files
```

In the app: Settings → Encryption (encrypt, change passcode, Touch ID, decrypt); the unlock
screen comes up at every start. **A forgotten passcode can't be recovered.** Copies of the
plaintext files from before you turned it on can survive in Time Machine backups and APFS
snapshots. Details and limits: `SPEC.md` §9.1.

### Command cheat sheet

Both clients take the same slash commands (the app's composer uses the shared parser).

| Command | What it does |
|---|---|
| `/server list` | servers in use (they come with creation and invite links) |
| `/server move <old url> <new url>` | the same server at a new address (say, now behind HTTPS): moves your networks there after checking it knows them |
| `/network create [<creation link>] <name> [nick]` | new encrypted network from the server owner's creation link (omit it to read the clipboard); you're its first op (`@`) |
| `/network invite` · `invites` · `revoke <id>` | single-use `rainshadow://` invite link (ops only; stay online until they join) · list · revoke |
| `/network join [<link>] <nick>` | join a network from an invite link (pasted, even if wrapped; omit it to read the clipboard) |
| `/network pending` · `cancel <id>` | joins waiting for an inviter · cancel one |
| `/network list` · `/network leave` | networks you're on · leave the current one (on all your devices) |
| `/device link` · `/device add [<link>]` | use another device as you: make a single-use link (30 minutes) on a device that's on the network · paste it on the new one, which joins with your nick, channels, DMs and the last week of history. In the desktop and iPhone apps the link is shown as a QR code: on a phone, Join a network → Scan QR (or paste it there) |
| `/device list` · `remove <name or fingerprint>` · `name <name>` · `history [days]` | your devices here · take a lost or old one off (the network's keys change) · name this one (until then it goes by a made-up name like `amber-heron`; a name you give stays between your devices) · fetch older history from your other device |
| `/network kick <nick> [reason]` | remove someone from the whole network (ops); they're taken out of every channel and query too |
| `/dev [on\|off]` | dev mode: network and channel IDs, epochs, key generations, mailboxes, fingerprints (no secrets) |
| `/nick <nick>` | change your nick on the current network |
| `/list` | channel directory (listed channels with their mode and group, plus secret channels you're in, with their tags) |
| `/join #chan` | join an open channel, or create it if it doesn't exist (even while you're in secret channels of that name); `/join #chan~tag` switches to one of yours |
| `/join #chan secret` | create a secret channel: never listed, its name hidden from everyone outside it, shown as `#chan~tag`; members `/invite` others (`+s` works too; so do the old `closed` and `+i`) |
| `/invite <nick> [#chan]` | add a network member to a channel you're in (`#chan~tag` for a secret one if the name is ambiguous) |
| `/part [reason]` · `/close` | leave a channel / close a query |
| `/topic [text]` | show or set the channel topic |
| `/rename #new` | rename a listed channel (its creator or an op); same buffer, history and unread counts, new name |
| `/mode [invite\|open]` | show or set who can join a listed channel: open = anyone on the network, invite = still listed, but only members can add people (`/invite`) |
| `/group [name]` · `/ungroup` | file a listed channel under a sidebar group everyone sees (creator or op) · take it out |
| `/names` · `/whois <nick>` | member panel (TUI: also F3 or click `[N users ▸]`; `@` = op) · nick details incl. key fingerprint |
| `/query <nick>` · `/msg <nick\|#chan> <text>` | DM (its own 2-member MLS group) · one-off message |
| `/me <text>` | action |
| `/reply <msgid> <text>` | threaded reply (msgid prefix from the right-hand column; `/ids` or F2 toggles it) |
| `/thread <msgid>` | open the thread panel (TUI: also click a message's `[reply]` or `[N replies ▸]`, or Enter on a selected message; typing replies in-thread, Tab/F4 switches pane, Esc closes; `/set threads inline` for inline replies) |
| `/edit <msgid> <text>` · `/react <msgid> <emoji>` | edit your own message · toggle a reaction |
| `/op <nick>` · `/deop <nick>` | grant/revoke network op |
| `/kick <nick> [#chan] [reason]` | remove someone from a channel (ops, or the channel's creator) |
| `/search <text>` · `/unread <msgid>` | search local history · mark unread from a message |
| `/retry [msgid]` · `/discard [all \| <msgid>]` | resend failed messages (same message, same place) and probe offline servers now · drop failed (or, with `all`, queued) messages for good |
| Ctrl-K · Ctrl-G (app: ⌘K) | command palette: jump to a channel, DM or person, join a listed channel, or run a command; `/` `#` `@` narrow it |
| `/buffer <n>` · Alt-1..9 · Ctrl-N/P | switch buffers (TUI; the app uses ⌘1..9, ⌘K) |
| `/poll` · `/help [cmd]` · `/quit` | poll now · help · exit |

Messages are markdown in both clients: `**bold**`, `*italic*`, `~~strike~~`, `` `code` ``,
fenced code blocks, `> ` quotes, `-`/`1.` lists, `#` headings and `[text](https://…)` links
(shown, never opened; the URL is always visible).

### When the server is unreachable

Both clients keep working. A banner across the top says which server is offline and how many
messages are queued; it clears by itself when the server answers again.

- Messages, `/me`, replies, edits, reactions and topics are queued (shown dimmed with ⏳ / a
  clock) and go out in order when the server is back, even after a restart. They're stored
  as intents in the data dir (0600; encrypted there only if the data dir is, see below) and
  MLS-encrypted at send time.
- Commands that need the server (create/join/invite/kick/leave, …) say so plainly instead of
  showing a network error.
- A message the server refuses for good (e.g. you were removed meanwhile) shows as failed
  (✗ / red) with the reason: `/retry` or Retry puts the same message back in the queue,
  `/discard` or Discard drops it for good.

TUI keys: PgUp/PgDn scroll (PgUp at the top loads older history), Up/Down input history,
Tab completes nicks, Ctrl-A/E/U/K/W edit the line; the mouse selects buffers and msgids.
