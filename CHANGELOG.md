# Changelog

Versions are `MAJOR.MINOR.PATCH`: MAJOR.MINOR is bumped by hand (`scripts/bump.sh`, which
turns "Unreleased" into that version's section) and PATCH counts the commits since, so every
build on main is a release `vX.Y.Z` on GitHub (the macOS app, and images tagged `X.Y.Z`,
`X.Y` and `latest`; docker/README.md). This file has a section per MAJOR.MINOR; each GitHub
release lists its commits.

## Unreleased

### Versions, builds and updates

- Every build has a version and the commit it was built from: `rainshadow --version`,
  `rainshadow-server --version`, the TUI banner, the desktop app's About box and Settings,
  and the iOS app's details all show e.g. `0.2.17 (3f9c2a1b0)`. MAJOR.MINOR lives in
  `VERSION`; PATCH is the number of commits since it last changed (`scripts/version.sh`).
- Every push to main is a release: the macOS app is attached to GitHub release `vX.Y.Z` as
  `rainshadow-X.Y.Z-macos-universal.dmg` (or `.zip`), for Apple silicon and Intel, macOS 13+,
  and the server and push relay images get `X.Y.Z`, `X.Y` and `latest`. The app is ad-hoc
  signed, not notarized: the first launch needs System Settings → Privacy & Security →
  "Open Anyway".
- The desktop app tells you when there's a newer release: a banner (Download, Later) and one
  notification per version. It asks GitHub at launch and every 6 hours; rainshadow menu →
  Check for Updates… asks now. Settings → Check for updates turns it off (it's the only
  request rainshadow makes to anyone but your servers).
- `scripts/release.sh` is now `scripts/bump.sh minor|major`; the Homebrew formulas follow the
  `vX.Y.0` tags it makes.

### Several devices per person

- Use the same identity (nick, channels, DMs, op status) on a desktop, a laptop and a phone:
  `/device link` on a device that's on the network makes a single-use link, `/device add <link>`
  on the new device (iPhone: paste it into Join a network) brings it in with the last 7 days
  of history; `/device history [days]` fetches more. Reading on one device marks it read on the
  others; leaving a channel or the network leaves it everywhere; `/device remove` takes a lost
  device off (SPEC §3.2, §8.10). Each device has its own keys; others see "added a device"
  with its fingerprint.
- Linking waits until everyone on the network has updated (older clients would drop off the
  network). Nothing to migrate.
- `/device link` in the desktop and iPhone apps opens a sheet with the link as a **QR code**:
  on a phone, Join a network → Scan QR. A Copy button is there for a computer. The link is no
  longer copied or printed unasked. The desktop sheet lists your devices, lets you rename
  this one, and says when the new device is in (the code then leaves the screen).
- Devices have names from the start: until you name one it goes by a made-up name worked out
  from its key, like `amber-heron`, instead of "device e6505720". It is the same in every
  client, and "added a device" / "removed a device" in the network buffer say it next to the
  fingerprint, so everyone can tell a member's devices apart. `/device name <name>` gives a
  device a name of your own; that one stays between your devices.
- `/device remove` takes a device's name as well as its fingerprint.
- Fixed: a newly linked device never learned the names of the devices already there.

### Moved to GitHub

- The repository is now https://github.com/vfilby/rainshadow (AGPL-3.0-or-later, `LICENSE`)
  and images are on GHCR: `ghcr.io/vfilby/rainshadow-server`, `ghcr.io/vfilby/rainshadow-push`.
  Existing Homebrew taps: `brew untap vfilby/rainshadow` and tap the new URL. Docker: update
  `RAINSHADOW_IMAGE` if you set it.

### Notifications

- iOS notifications, off until turned on in Settings: mentions and direct messages (or every
  message), and invitations. Other members' apps wake your iPhone through a push relay with a
  cap only the relay can open; the rainshadow server isn't involved and learns nothing new
  (SPEC §8.9, §13.2). The lock screen says "New activity" unless you choose to see the
  network, channel and sender, or the message, which the sender seals to a key on your phone.
- `rainshadow-push`, the push relay: container image (`docker/push.Dockerfile`,
  `docker/push.compose.yaml`) and Homebrew formula (`rainshadow-push`, `--HEAD` until this
  release). `scripts/publish-image.sh` builds both images.
- The TUI and desktop app wake people only through relays in `RAINSHADOW_PUSH_RELAYS`.
- CI: `.github/workflows/images.yml` tests and builds both images.

### Desktop app

- Log layout: the nick column is resized by dragging the line between the nicks and the
  messages (double-click for the default width; ← → when it has focus). The slider in
  Settings is gone; the saved `nick_width` is unchanged.

## 0.1.0 (2026-12-10)

First release meant for running a server for other people.

### Security

- Clients talk to servers over HTTPS only. Plain HTTP is accepted for a server on the same
  machine, and for LAN demos with `RAINSHADOW_ALLOW_INSECURE_HTTP=1`. TLS 1.3, preferring the
  post-quantum hybrid key exchange X25519MLKEM768; redirects aren't followed.
- New data dirs are encrypted at rest from the first run (TUI prompt or `--new-passcode-cmd`,
  desktop setup screen; iOS already did). `--no-encrypt` / "Continue without encryption" opts
  out.
- Poll timing is jittered (±30%).
- Server: request deadline, a cap on requests in flight, a header read timeout, and
  `Cache-Control: no-store` on every response. Database files are owner-only.
- `rainshadow-server ticket` refuses plain-HTTP URLs for anything but localhost.

### Running a server

- Container image (`docker/`): static binary on distroless, non-root, read-only root, health
  check; compose file with an optional, unprivileged Tailscale sidecar that serves the relay on
  your tailnet with no open ports.
- Homebrew: `brew tap vfilby/rainshadow https://git.l.filby.co/vfilby/rainshadow.git` then
  `brew install rainshadow` (terminal client and server).
- The server takes its options from the environment (`RAINSHADOW_*`), serves TLS itself if given
  a certificate (reloaded on renewal), shuts down cleanly on SIGTERM, and has `health` and
  `backup` subcommands.
- `GET /v2/info` reports the server's release.

### Upgrading

- Server databases are versioned. Each upgrade that changes the schema backs the database up
  first (`<db>.schema<N>-<time>.bak`), and a server refuses a database from a newer release.
  Databases from earlier servers are adopted as they are.
- Clients report a client/server API mismatch once, instead of going silently offline.
- Existing client data dirs are unchanged: plaintext ones stay plaintext until `--encrypt` or
  Settings → Encryption.
- A server on plain HTTP across a network has to move behind HTTPS (docker/README.md). Its
  networks follow it with `/server move <old url> <new url>` in each client, which first checks
  that the new address is the same server. Unused invite and creation links with `tls=0` to
  another machine stop working; mint new https ones.
