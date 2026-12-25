# Run a server

This page shows how to run `rainshadow-server`, the relay that everyone on a network connects
to, and how to let people create networks on it. It's for whoever hosts rainshadow for a group.

## How the server works

The server is a dead drop. Clients post sealed, padded blobs to random-looking 32-byte addresses
and poll them for new ones. The server has no accounts, no member lists, and no names. It can't
read anything it stores.

As the owner, you decide which networks the server hosts by handing out single-use **creation
links**. After a network exists, it needs nothing from you: its members invite and remove people
themselves.

The server still sees which IP addresses poll which addresses, and when. Run it where only the
people you invite can reach it. For details, see [Security deep dive](Security-deep-dive#the-server).

**Important:** The [bot gateway](Bots) is not part of the server, and it can read every message
in the bot's channels. Running it on the server's host puts that content next to a server that
is meant to see none of it. See [Choose where to run the gateway](Bots#choose-where-to-run-the-gateway).

## Before you begin

- A Linux or macOS host with Docker and Docker Compose, for the recommended setup.
- A way to serve HTTPS. Clients refuse plain HTTP to anything but the same machine. Choose one:
  - **Tailscale** (recommended): the server is reachable only by people you share it with, with a
    real certificate and no open ports.
  - **Your own reverse proxy or tunnel**, such as Caddy, nginx, or Traefik.
  - **A certificate for the server itself**, with `--tls-cert` and `--tls-key`.
- The URL clients will use. Creation and invite links contain it, so choose it before you hand
  out links.

## Run the server with Docker and Tailscale

The image is `ghcr.io/vfilby/rainshadow-server`, for amd64 and arm64. It's a static binary on a
distroless base, runs as an unprivileged user, and keeps all its state in `/data`.

1. In the Tailscale admin console, enable HTTPS certificates for your tailnet, and create a
   tagged auth key, for example with the tag `tag:rainshadow`.
1. Clone the repository and copy the environment template:

   ```sh
   git clone https://github.com/vfilby/rainshadow.git
   cd rainshadow
   cp docker/env.example docker/.env
   ```

1. Edit `docker/.env` and set these values:

   ```sh
   RAINSHADOW_PUBLIC_URL=https://rainshadow.<your-tailnet>.ts.net
   COMPOSE_PROFILES=tailscale
   TS_AUTHKEY=tskey-auth-...
   TS_EXTRA_ARGS=--advertise-tags=tag:rainshadow
   ```

   Your tailnet name is in the admin console under **DNS**.
1. Start the stack:

   ```sh
   docker compose -f docker/compose.yaml up -d
   ```

   A Tailscale sidecar joins your tailnet as `rainshadow` and serves the relay at
   `https://rainshadow.<your-tailnet>.ts.net`. Nothing is opened on your router or firewall.
1. Optional: after the first start, remove `TS_AUTHKEY` from `docker/.env`. The node's state is
   kept in the `tailscale` volume.

### Give people access

1. In the Tailscale admin console, open the machine and click **Share**.
1. Send each person the share link. They accept it with their own free Tailscale account, and
   can reach only this machine.
1. Optional: restrict shared users to the relay in your ACL policy:

   ```json
   {"action": "accept", "src": ["autogroup:shared"], "dst": ["tag:rainshadow:443"]}
   ```

### Make the server public with Tailscale Funnel

If some people won't install Tailscale, set `TS_SERVE_FILE=funnel.json` in `docker/.env` and
restart the stack. The relay is then reachable from the internet. TLS still ends in your
sidecar, not at Tailscale. Anyone can reach the server, but only people with a creation link can
create networks, and only members can write to them.

## Run the server with Docker behind your own proxy

1. Copy `docker/env.example` to `docker/.env` and set `RAINSHADOW_PUBLIC_URL` to the HTTPS URL
   your proxy serves. Leave `COMPOSE_PROFILES` unset.
1. Start the stack:

   ```sh
   docker compose -f docker/compose.yaml up -d
   ```

   The server listens on `127.0.0.1:7878` on the host.
1. Point your reverse proxy or tunnel at `127.0.0.1:7878`.
1. Don't let the proxy log the ID or `Authorization` headers. See
   [Keep IDs and keys out of proxy logs](#keep-ids-and-keys-out-of-proxy-logs).

**Note:** a service that terminates TLS for you, such as a Cloudflare tunnel, sees every
client's IP address and when it polls which mailbox, and on every write it sees the network's
bearer write key. With that key it could append junk to the network's mailboxes, though it
can't read messages or forge valid commits. Tailscale Funnel passes TLS through to your
sidecar instead, so prefer it when you can. Cloudflare Access can't front the relay, because
rainshadow clients aren't browsers.

### Keep IDs and keys out of proxy logs

Clients send mailbox IDs and network IDs in the `X-Rainshadow-Id` and `X-Rainshadow-Net`
request headers, and write keys in the `Authorization` header. Request paths name only the
operation, for example `/v2/mailbox?after=12` (SPEC §6.2). The server no longer answers the
older routes that put IDs in the path, and clients refuse a server that predates the header
routes, so update the server before its clients.

The server itself never logs IDs: its request handling has no access log, and object IDs
appear only at debug level behind `--debug-log-ids`. Whatever terminates TLS in front of it
is a different matter. Never log the `X-Rainshadow-Id`, `X-Rainshadow-Net` or `Authorization`
headers. Most proxies leave request headers out of their logs by default, but a "log all
headers" option puts the IDs and write keys next to the client's IP address and the time,
which is exactly the pairing the design avoids (SPEC §6.5). An access log still records when
each IP address polls, so turn it off if you don't need it.

**Caddy.** Caddy has no access log unless you turn one on, so the simplest option is not to.
If you want a log for errors and status codes, delete the ID and key headers from it:

```caddyfile
rainshadow.example.net {
    reverse_proxy 127.0.0.1:7878
    log {
        output file /var/log/caddy/rainshadow.log
        format filter {
            request>headers>Authorization delete
            request>headers>X-Rainshadow-Id delete
            request>headers>X-Rainshadow-Net delete
        }
    }
}
```

**nginx.** nginx's default `combined` log format records no request headers other than
`Referer` and `User-Agent`. Keep it that way: don't add `$http_x_rainshadow_id`,
`$http_x_rainshadow_net` or `$http_authorization` to a `log_format`. To keep no log at all:

```nginx
server {
    server_name rainshadow.example.net;
    access_log off;
    location / {
        proxy_pass http://127.0.0.1:7878;
    }
}
```

**Cloudflare.** Cloudflare records request paths in its own logs (Logpush, Instant Logs, the
dashboard's analytics and security events) by default, and you don't control that retention
the way you control a local log file. Current clients keep IDs out of those paths, but
Cloudflare terminates TLS, so it still receives the headers that carry them. If you front the
server with a Cloudflare tunnel, treat Cloudflare as a party that sees which mailbox each
client IP polls and when.

### Hide client IP addresses with Oblivious HTTP

The server sees which IP address polls which mailboxes, and so can infer who shares a group
with whom. If that matters to you, front the server, and the push relay if you run one, with
an Oblivious HTTP (OHTTP) relay run by a different party. The relay sees client IP addresses
but not requests; your server sees requests but only the relay's address. Neither alone can
link the two. Rainshadow doesn't ship an OHTTP relay or gateway; this is the hoster's choice.

## Run the server without Docker

Docker is the recommended setup. Without it, you can run the same binary directly.

### Run the binary on Linux

Every release includes `rainshadow-server` for Linux in the same tarball as the terminal
client, `rainshadow-X.Y.Z-linux-x86_64.tar.gz` or `rainshadow-X.Y.Z-linux-aarch64.tar.gz`.
The binary is statically linked and needs nothing else installed. To download and check it,
see [Getting started](Getting-started#linux).

```sh
tar xzf rainshadow-X.Y.Z-linux-x86_64.tar.gz
sudo install -m 755 rainshadow-server /usr/local/bin
rainshadow-server --listen 127.0.0.1:7878 --db /var/lib/rainshadow/rainshadow.db
```

The binary takes the same settings as the container, as flags or as environment variables:
`--listen` or `RAINSHADOW_LISTEN`, and `--db` or `RAINSHADOW_DB`. See the
[Configuration reference](#configuration-reference). Unlike the image, it listens on
`127.0.0.1:7878` and writes `rainshadow.db` in the current directory unless you tell it
otherwise.

Clients still need HTTPS. Choose one of the options in [Before you begin](#before-you-begin):
Tailscale, for example with `tailscale serve --bg 7878`; your own reverse proxy; or
`--tls-cert` and `--tls-key`. To keep the server running, write a systemd unit for it, or
use the container instead.

### Install with Homebrew

The Homebrew formula installs `rainshadow-server` with the terminal client, on macOS and
Linux:

```sh
brew tap vfilby/rainshadow https://github.com/vfilby/rainshadow.git
brew install rainshadow
brew services start rainshadow
```

The service listens on `127.0.0.1:7878` with its database in Homebrew's `var/rainshadow`
directory. Put TLS in front of it, for example with `tailscale serve --bg 7878`.

For anything long-running, the container image is the supported setup.

## Let someone create a network

Each network needs its own single-use creation link. To mint one, run the `ticket` subcommand
against the server's database. It's safe while the server is running.

- With Docker:

  ```sh
  docker compose -f docker/compose.yaml exec rainshadow rainshadow-server ticket
  ```

- Without Docker:

  ```sh
  rainshadow-server --db /var/lib/rainshadow/rainshadow.db ticket --url https://chat.example.org
  ```

The command prints a link like this:

```
rainshadow://rainshadow.example.ts.net/create?v=3&tls=1&t=…
```

Give it to whoever should create the network, often yourself. It works once and expires after
30 days. The server stores only a hash of the ticket, not who you gave it to. The person who
redeems it becomes the network's first op and invites everyone else. See
[Networks](Networks#create-a-network).

## Configuration reference

Every option can be a command-line flag or an environment variable.

| Flag | Environment variable | Default | Description |
|---|---|---|---|
| `--listen` | `RAINSHADOW_LISTEN` | `127.0.0.1:7878` (`0.0.0.0:7878` in the image) | Address and port to listen on. |
| `--db` | `RAINSHADOW_DB` | `rainshadow.db` (`/data/rainshadow.db` in the image) | SQLite database path. |
| `--tls-cert`, `--tls-key` | `RAINSHADOW_TLS_CERT`, `RAINSHADOW_TLS_KEY` | None | PEM certificate and key, to serve TLS 1.3 directly. Reloaded when the files change. |
| `--ttl-secs` | `RAINSHADOW_TTL_SECS` | `1209600` (14 days) | How long messages and files stay on the server. |
| `--network-idle-days` | `RAINSHADOW_NETWORK_IDLE_DAYS` | `365` | Delete a network and its keys after this many days without a write. |
| `--request-timeout-secs` | `RAINSHADOW_REQUEST_TIMEOUT_SECS` | `60` | Request deadline. |
| `--max-in-flight` | `RAINSHADOW_MAX_IN_FLIGHT` | `256` | Unauthenticated requests (reads, `/info`, network creation) handled at once; more are refused with 503 right away, so a burst of slow requests stalls only itself. |
| `--max-keyed-in-flight` | `RAINSHADOW_MAX_KEYED_IN_FLIGHT` | `64` | Requests that carry a network or invite key handled at once. A separate pool, so a flood of anonymous requests can't stall members' writes. |
| `--push-relays` | `RAINSHADOW_PUSH_RELAYS` | empty | Push relays (base URLs, comma-separated) the server may post [webhook](Webhooks) wakes to. Only caps naming one of these are woken. Empty: webhook entries wake nobody. |
| `--max-connections` | `RAINSHADOW_MAX_CONNECTIONS` | `1024` | Open connections at once, counting those still in the TLS handshake. Further connections are closed as they arrive. Raise it if you expect more clients than this polling at once. |
| `--debug-log-ids` | None | Off | Allow mailbox IDs in debug logs. Never use in production. |
| `ticket --url` | `RAINSHADOW_PUBLIC_URL` | None | The public URL that creation links carry. |

Subcommands:

| Subcommand | Description |
|---|---|
| `ticket` | Mint a single-use creation link and exit. |
| `backup <dest>` | Write a consistent copy of the database. |
| `health` | Exit with status 0 if the server at `--listen` answers. Used by container health checks. |

Docker Compose also reads these from `docker/.env`:

| Variable | Description |
|---|---|
| `RAINSHADOW_IMAGE`, `RAINSHADOW_TAG` | Image and tag. Tags are an exact release (`0.2.17`), a minor line (`0.2`), or `latest`. |
| `RAINSHADOW_HOST_PORT` | Host port on `127.0.0.1` for a proxy on the same machine. |
| `COMPOSE_PROFILES` | `tailscale` to run the Tailscale sidecar. |
| `TS_AUTHKEY`, `TS_HOSTNAME`, `TS_SERVE_FILE`, `TS_EXTRA_ARGS` | Tailscale sidecar settings. |

## Update the server

```sh
docker compose -f docker/compose.yaml pull
docker compose -f docker/compose.yaml up -d
```

If `RAINSHADOW_TAG` is a minor line such as `0.2`, this picks up patch releases. Read the
[changelog](https://github.com/vfilby/rainshadow/blob/main/CHANGELOG.md) before you move to a new
minor release.

When a release changes the database schema, the server first copies the database to
`/data/rainshadow.db.schema<N>-<time>.bak` and logs the path. A server refuses to open a
database written by a newer version. Release 0.2.24 introduced schema 2, which records which
write path created each mailbox so that invite keys and network keys can't reach each other's
mailboxes. It's applied on first start with the usual backup. From that release, a client that
tries to register an invite key for a mailbox another live key already holds gets
`409 invite_taken`.
Since 0.2.30, a network's own write takes back a mailbox that an invite key registered after
the sweep had forgotten it, a mailbox a network is writing to can't be registered as an invite
mailbox, and invite mailboxes hold at most 64 entries of 64 KiB each.

Release 0.2.84 introduced schema 3 and client API v3 (signed group mailboxes). Update the
server and every client together: a client refuses a server that speaks another API version,
and the server refuses commits from clients older than 0.2.84. The migration keeps every
stored message, and clients carry their networks over on their own. To roll back past 0.2.84,
roll back the clients too.

Release 0.2.94 introduced schema 4 and client API v4 (KeyPackage stores bound to their
device). Update the server and every client together, as for 0.2.84. The migration adds a
table and keeps every stored KeyPackage; KeyPackages deposited before it can still be claimed
until they expire. To roll back past 0.2.94, roll back the clients too.

If a release changes the client API, clients that can't talk to the server say so and keep
their messages queued until one side is updated.

Clients show the server's version (from `GET /v2/info`) in each network's menu or details,
and mark the network with an info icon when the server runs an older release than the newest
one on GitHub. They re-read the version about once an hour and whenever the server comes
back, so the icon clears within the hour of an update.

### Roll back an update

1. Stop the stack.
1. Restore the backup file as `/data/rainshadow.db`, and delete `rainshadow.db-wal` and
   `rainshadow.db-shm`.
1. Set `RAINSHADOW_TAG` to the previous release.
1. Start the stack.

## Back up the server

To write a consistent copy while the server runs:

```sh
docker compose -f docker/compose.yaml exec rainshadow \
  rainshadow-server backup /data/backup-$(date +%F).db
```

Copy it off the host with `docker compose cp`. Most of what the server holds expires after the
retention period anyway. What matters for continuity is the networks table: without it,
everyone has to recreate their networks.

## Move the server to a new address

If the server's URL changes, for example because you moved it behind HTTPS, its networks keep
working. Each member runs this once in any client:

```
/server move <old URL> <new URL>
```

The client checks that the new address is the same server before it moves anything: it asks
`POST /v2/n/{net}/key/probe` whether the server knows each network's write key, sending a hash
of the key rather than the key. Update the server before members run the command. A server
from before this endpoint can't answer, and clients then refuse to move unless the member adds
`--force`, which sends the keys the old way.

## Try it on a local network

To try rainshadow without TLS, run the demo script from a clone of the repository:

```sh
scripts/demo.sh
```

It builds and starts a server reachable on your local network, mints a creation link, and prints
the client commands to use. Because it uses plain HTTP, the client commands set
`RAINSHADOW_ALLOW_INSECURE_HTTP=1`.

**Caution:** never set `RAINSHADOW_ALLOW_INSECURE_HTTP` outside a demo. Without TLS, anyone on the
network path sees which mailboxes each client polls.

## What's next

- [Run a push relay](Run-a-push-relay) if you build the iOS app and want notifications.
- [Security deep dive](Security-deep-dive#running-a-server-safely) for what the server can see.
