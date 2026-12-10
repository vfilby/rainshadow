# Running rainshadow-server with Docker

The server only relays sealed, anonymous blobs; everything people say is end-to-end encrypted
before it reaches it. What it does see (when and from where clients poll which mailbox) is
still worth keeping to yourself, so put it where only the people you invite can reach it.

## The image

`git.l.filby.co/vfilby/rainshadow-server`, for amd64 and arm64.

* A static binary on `distroless/static`: no shell, no package manager.
* Runs as UID/GID 65532, works with a read-only root filesystem and no capabilities.
* All state is in `/data`: `rainshadow.db` (SQLite) and the backups taken before schema
  upgrades. Files are created mode 0600.
* Listens on `0.0.0.0:7878`, plain HTTP. TLS is the job of whatever sits in front of it
  (Tailscale below, or your proxy), or give the server a certificate itself with
  `RAINSHADOW_TLS_CERT` / `RAINSHADOW_TLS_KEY`. Clients refuse plain HTTP to anything but
  localhost.
* Has a `HEALTHCHECK` (`rainshadow-server health`).
* Configured by environment: `RAINSHADOW_PUBLIC_URL` (the https URL clients use),
  `RAINSHADOW_TTL_SECS` (retention, default 14 days), `RAINSHADOW_NETWORK_IDLE_DAYS`,
  `RAINSHADOW_REQUEST_TIMEOUT_SECS`, `RAINSHADOW_MAX_IN_FLIGHT`, `RUST_LOG`.

Tags: `X.Y.Z` (exact), `X.Y` (moves with patch releases), `latest`.

## Quick start

```sh
cp docker/env.example docker/.env      # set RAINSHADOW_PUBLIC_URL, and the Tailscale lines
docker compose -f docker/compose.yaml up -d
docker compose -f docker/compose.yaml exec rainshadow rainshadow-server ticket
#   → rainshadow://…/create?v=3&tls=1&t=…   single use, valid 30 days
```

Give the creation link to whoever should create a network (often yourself). They invite
everyone else from inside the app; the server has no accounts to manage. Mint one link per
network.

`compose.yaml` runs the container with a read-only root, `cap_drop: ALL`,
`no-new-privileges`, and PID and memory limits. It publishes port 7878 on 127.0.0.1 only.

### With Tailscale (recommended)

Set `COMPOSE_PROFILES=tailscale` and `TS_AUTHKEY` in `.env`. A Tailscale sidecar joins your
tailnet as `TS_HOSTNAME` (default `rainshadow`) and serves the relay at
`https://rainshadow.<tailnet>.ts.net` with a real certificate. Nothing is opened on your router
or firewall, and nothing is reachable from the internet.

* The sidecar uses userspace networking, so it runs unprivileged: no `NET_ADMIN`, no
  `/dev/net/tun`, no root.
* `RAINSHADOW_PUBLIC_URL` must be `https://<TS_HOSTNAME>.<tailnet>.ts.net` (the tailnet name is
  in the admin console under DNS). HTTPS certificates must be enabled for the tailnet.
* Use a tagged auth key (e.g. `tag:rainshadow`, with `TS_EXTRA_ARGS=--advertise-tags=tag:rainshadow`)
  so the node isn't tied to your user and its key doesn't expire. After the first start the
  key can be removed from `.env`: the node's state is kept in the `tailscale` volume.
* **Giving people access:** in the admin console, open the machine → Share, and send each
  person the link. They accept with their own (free) Tailscale account and can reach this one
  machine, nothing else on your tailnet. Restrict them to the relay in your ACL policy, e.g.
  `{"action": "accept", "src": ["autogroup:shared"], "dst": ["tag:rainshadow:443"]}`.
* **People who won't install Tailscale:** `TS_SERVE_FILE=funnel.json` also publishes the relay
  on the internet through Tailscale Funnel. TLS still ends in your sidecar, not at Tailscale, but
  the relay is then public: anyone can reach it, though only ticket holders can create networks
  and only members can write to them.

`docker compose build --pull tailscale` picks up a new Tailscale release (the sidecar is
the official image plus a state directory owned by the unprivileged user).

### Without Tailscale

Leave the profile off and put TLS in front of `127.0.0.1:7878`: a reverse proxy (Caddy, nginx,
Traefik) or a tunnel. Then:

* Set `RAINSHADOW_PUBLIC_URL` to the https URL it serves.
* Turn off its access log for this site, or at least don't keep paths: mailbox IDs are in
  request paths (SPEC §14, L6).
* A Cloudflare tunnel works, but Cloudflare then terminates TLS: it sees every client's IP and
  when it polls which mailbox (not message content). Cloudflare Access can't front the relay,
  because rainshadow's clients aren't browsers.

## Updating

```sh
docker compose -f docker/compose.yaml pull
docker compose -f docker/compose.yaml up -d
```

With `RAINSHADOW_TAG=0.1` that picks up 0.1.x fixes; move the tag yourself for a new minor
release after reading `CHANGELOG.md`.

When a release changes the database schema, the server copies the database to
`/data/rainshadow.db.schema<N>-<time>.bak` before migrating, and logs it. To go back to the
previous release: stop the stack, restore that file as `rainshadow.db` (and delete the
`-wal`/`-shm` files), set `RAINSHADOW_TAG` back and start again. A server refuses a database
written by a newer one rather than touching it.

Clients and servers speak a versioned API. If an update ever changes it, a client that can't
talk to the server says so and keeps its messages queued until one side is updated.

## Backups

```sh
docker compose -f docker/compose.yaml exec rainshadow rainshadow-server backup /data/backup-$(date +%F).db
```

writes a consistent copy while the server runs. Copy it out with `docker compose cp`. Most of
what the server holds expires after the retention period anyway; what matters for continuity
is the networks table (which networks exist and their keys). Without it, everyone has to
recreate their networks.

## Building and publishing

```sh
docker build -f docker/Dockerfile -t rainshadow-server .        # local, this machine's arch
docker compose -f docker/compose.yaml up -d --build             # build and run from source
scripts/publish-image.sh 0.1.0                                  # release: amd64 + arm64, pushed
```

`publish-image.sh` builds from the release tag (not your checkout) and needs
`docker login git.l.filby.co` once.
