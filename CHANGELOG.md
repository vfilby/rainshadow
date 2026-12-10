# Changelog

Releases are tagged `vX.Y.Z`; container images are tagged `X.Y.Z`, `X.Y` and `latest`
(docker/README.md). `scripts/release.sh` turns "Unreleased" into the release's section.

## Unreleased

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
