# Running rainshadow-server with Docker

The server only relays sealed, anonymous blobs; everything people say is end-to-end encrypted
before it reaches it. What it does see (when and from where clients poll which mailbox) is
still worth keeping to yourself, so put it where only the people you invite can reach it.

## The image

`ghcr.io/vfilby/rainshadow-server`, for amd64 and arm64.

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
* Don't log the `X-Rainshadow-Id`, `X-Rainshadow-Net` or `Authorization` headers: clients put
  mailbox IDs, network IDs and write keys there (SPEC §6.2). Request paths carry no IDs. Caddy
  logs nothing unless asked; if you add a `log`, delete those headers with a `format filter`.
  nginx's default format logs none of them. Config examples: the wiki's
  [Run a server](https://github.com/vfilby/rainshadow/wiki/Run-a-server#keep-ids-and-keys-out-of-proxy-logs).
* Rate-limit per client IP at the proxy. The server refuses requests beyond its in-flight caps
  with 503 instead of queueing them, keeps anonymous and keyed requests in separate pools and
  caps open connections (`RAINSHADOW_MAX_CONNECTIONS`, 1024), but it has no per-IP limit of its
  own, so one public client can still take every anonymous slot for the length of its own slow
  requests.
* A Cloudflare tunnel works, but Cloudflare then terminates TLS: it sees every client's IP,
  when it polls which mailbox, and the bearer write key on every write (not message content).
  Tailscale Funnel passes TLS through to the sidecar instead. Cloudflare Access can't front the
  relay, because rainshadow's clients aren't browsers.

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

## Push relay

`ghcr.io/vfilby/rainshadow-push` (`docker/push.Dockerfile`) runs the push relay for the
iOS and Android apps' notifications (SPEC §8.9). It is separate from any rainshadow server:
one relay per app build, because it needs that app's APNs key and the Android build pins its
Web Push (VAPID) key, serving users on every server. Same shape as
the server image: static binary on distroless, UID 65532, read-only root, a health check
(`rainshadow-push health`). Its only state is the relay key in `/data/relay-keys.json`.

```sh
cp ~/Downloads/AuthKey_XXXXXXXXXX.p8 docker/apns.p8 && chmod 0644 docker/apns.p8
export RAINSHADOW_PUSH_APNS_KEY_ID=XXXXXXXXXX RAINSHADOW_PUSH_APNS_TEAM_ID=XXXXXXXXXX
docker compose -f docker/push.compose.yaml run --rm push key new    # once; prints the public key
docker compose -f docker/push.compose.yaml up -d                    # first start also makes the Web Push (VAPID) key
docker compose -f docker/push.compose.yaml run --rm push key list   # …whose public key is the Android build's RS_PUSH_VAPID_KEY
```

* The `.p8` is mounted as a compose secret with its host permissions; the container's user
  (65532) has to be able to read it (`chmod 0644`, or `chown 65532`), and nothing else needs to.
* `key new` prints the key ID and public key the apps are built with
  (`RS_PUSH_RELAY_KEY_ID`, `RS_PUSH_RELAY_KEY`; `apps/rainshadow-ios/README.md`); the relay's
  first start adds the Web Push (VAPID) key, whose public half the Android app pins
  (`RS_PUSH_VAPID_KEY`). `key list` prints them all. Keep `/data` backed up: a new key means a new app build (and, for the VAPID key,
  every Android user re-registering).
* Web Push options: `RAINSHADOW_PUSH_WEBPUSH_CONTACT` (a `mailto:` for push-server
  operators) and `RAINSHADOW_PUSH_WEBPUSH_HOSTS` (restrict endpoints to these hosts). FCM, for
  a future Play-services build: mount a Firebase service-account JSON and point
  `RAINSHADOW_PUSH_FCM_SERVICE_ACCOUNT` at it.
* It listens on `127.0.0.1:7979`. Phones reach it from anywhere, so it needs **public** HTTPS:
  a reverse proxy, or Tailscale Funnel. Its URL is `RS_PUSH_RELAY_URL` in the app build.
  Don't keep its access log: request timing per IP is exactly what it shouldn't remember.
* Rotating the key: `key new` adds one (the app seals to the newest it was built with); retire
  the old one with `key retire <id>` once no build uses it and 30 days have passed.
* For development without Apple: `docker run --rm -p 127.0.0.1:7979:7979 -v push-data:/data
  ghcr.io/vfilby/rainshadow-push` logs pushes instead of sending them.

## Bot gateway

`ghcr.io/vfilby/rainshadow-bot` (`docker/bot.Dockerfile`) runs a bot: an always-on member
that your own program drives over a local HTTP API (SPEC §8.13, wiki page "Bots"). Same
shape as the other images, with a health check (`rainshadow-bot health`). Its state is the
bot's data dir in `/data/bot`, encrypted with the passcode in the `bot_passcode` secret.

```sh
openssl rand -hex 32 > docker/bot-token
openssl rand -base64 24 > docker/bot-passcode
docker compose -f docker/bot.compose.yaml run --rm bot join '<invite link>' --nick orcabot
docker compose -f docker/bot.compose.yaml up -d
```

The gateway decrypts every message in the bot's channels and keeps their history in its
volume. Running it on the same host as `rainshadow-server` puts that content next to a
server that is meant to see none of it; prefer a machine you'd keep the messages on.

## Building and publishing

```sh
docker build -f docker/Dockerfile -t rainshadow-server .        # local, this machine's arch
docker build -f docker/push.Dockerfile -t rainshadow-push .     # the push relay
docker build -f docker/bot.Dockerfile -t rainshadow-bot .       # the bot gateway
docker compose -f docker/compose.yaml up -d --build             # build and run from source
scripts/publish-image.sh 0.1.0                                  # release: amd64 + arm64, pushed
```

`publish-image.sh` rebuilds the images from a release tag (not your checkout) and needs
`docker login ghcr.io` once. CI (`.github/workflows/images.yml`) runs the server-side
tests (`docker/test.Dockerfile`) and builds the images on every push to main, which is a
release: tags `X.Y.Z` (scripts/version.sh), `X.Y`, `latest`, `main` and `sha-…`, pushed to
GHCR with the workflow's own token. Each architecture builds natively on its own runner
(amd64 and arm64, no emulation) and the two are joined into one multi-arch index per image.
