# Run a push relay

This page shows how to run `rainshadow-push`, the relay that wakes the iOS app when someone
mentions you, sends you a direct message, or invites you. It's for whoever builds and
distributes the iOS app. Most people never need one.

## How the push relay works

The push relay is separate from any rainshadow server, and the server isn't involved in
notifications.

1. A phone that wants notifications gives the other members of each group a **wake
   capability**, inside MLS. The capability is encrypted to the relay's public key, so only the
   relay can read the device token inside it.
1. When someone sends a message, their client posts your capability to the relay.
1. The relay opens it, merges wake-ups for the same device, and sends one content-free push
   through Apple Push Notification service (APNs).

There's one relay per app build, because it needs that app's APNs key. One relay serves users on
every rainshadow server. For what the relay can learn, see
[Security deep dive](Security-deep-dive#notifications).

## Before you begin

- An Apple Developer account with the Push Notifications capability for the app's bundle ID.
- An APNs authentication key (`.p8` file), its key ID, and your team ID.
- A public HTTPS URL for the relay. Phones reach it from anywhere, so a tailnet-only address
  won't work. Use a reverse proxy or Tailscale Funnel.

## Run the relay with Docker

The image is `ghcr.io/vfilby/rainshadow-push`. Its only state is the relay's key file in `/data`.

1. Copy the APNs key into the repository's `docker` directory and make it readable by the
   container's user:

   ```sh
   cp ~/Downloads/AuthKey_XXXXXXXXXX.p8 docker/apns.p8
   chmod 0644 docker/apns.p8
   ```

1. Set the key ID and team ID:

   ```sh
   export RAINSHADOW_PUSH_APNS_KEY_ID=XXXXXXXXXX
   export RAINSHADOW_PUSH_APNS_TEAM_ID=XXXXXXXXXX
   ```

1. Create the relay's key pair. Run this once:

   ```sh
   docker compose -f docker/push.compose.yaml run --rm push key new
   ```

   The command prints a key ID and a public key. You need both to build the app.
1. Start the relay:

   ```sh
   docker compose -f docker/push.compose.yaml up -d
   ```

   It listens on `127.0.0.1:7979`.
1. Put public HTTPS in front of `127.0.0.1:7979`, and turn off its access log. Request timing
   by IP address is exactly what the relay shouldn't keep.

## Run the relay without Docker

1. Install it from the Homebrew tap:

   ```sh
   brew tap vfilby/rainshadow https://github.com/vfilby/rainshadow.git
   brew install --HEAD rainshadow-push
   ```

1. Create the relay's key pair:

   ```sh
   rainshadow-push --keys relay-keys.json key new
   ```

1. Start the relay:

   ```sh
   rainshadow-push --keys relay-keys.json --listen 127.0.0.1:7979 \
     --apns-key AuthKey_XXXXXXXXXX.p8 --apns-key-id XXXXXXXXXX \
     --apns-team-id XXXXXXXXXX --apns-topic com.eff3.rainshadow.ios
   ```

   Or run it as a service with `brew services start rainshadow-push`.

Every option can also be an environment variable, such as `RAINSHADOW_PUSH_LISTEN`,
`RAINSHADOW_PUSH_KEYS`, `RAINSHADOW_PUSH_APNS_KEY`, `RAINSHADOW_PUSH_APNS_KEY_ID`,
`RAINSHADOW_PUSH_APNS_TEAM_ID`, and `RAINSHADOW_PUSH_APNS_TOPIC`, or a line in a TOML file
passed with `--config`.

Without `--apns-key`, the relay logs wake-ups instead of sending them. Use this for development.

## Build the app with your relay

Set these build settings in `apps/rainshadow-ios/project.yml`, or as repository variables for the
TestFlight workflow:

| Setting | Value |
|---|---|
| `RS_PUSH_RELAY_URL` | The relay's public HTTPS URL |
| `RS_PUSH_RELAY_KEY_ID` | The key ID from `key new` |
| `RS_PUSH_RELAY_KEY` | The public key from `key new` |

To print them again, run `key list`. If they're empty, the build has no notifications.

## Let the desktop and terminal clients wake people

The desktop app and the terminal client don't receive pushes, but they send wake-ups for others.
They only send to relays on an allowlist, so a member can't point everyone's client at a server
that collects IP addresses. Set the allowlist before starting the client:

```sh
export RAINSHADOW_PUSH_RELAYS=https://push.example.org
```

Separate several URLs with commas. If the variable is unset, these clients wake nobody.

## Limits

The relay's public key is public, and nothing proves a cap was made by the app, so anyone can
mint caps for made-up device tokens. The relay bounds what a cap can cost it:

- A cap whose expiry lies more than 7 days plus one day of clock skew in the future is
  refused.
- At most 64 caps are folded into one pending push per device.
- Wake-ups are rate-limited to one per 30 seconds per cap and one per 10 seconds per device.
- The rate table holds at most 16384 devices (`--max-tokens`, or `max_tokens` in the config
  file), about 56 MiB when every entry holds the most it can, so minted caps can't grow it
  past the container's 128 MiB.
- Requests time out after 10 seconds, at most 256 are served at once, and a client gets 10
  seconds to send its request head.

Minted caps can still fill the rate table for a few minutes, dropping wake-ups for real
devices meanwhile, and make the relay spend pushes on bad tokens. See
[Known limitations](Security-deep-dive#known-limitations), under "Relay cap minting".

The relay logs nothing about device tokens, caps, or senders; failed Apple requests are
logged without their URL, which would name the token.

Clients accept a relay URL only in the form `https://host[:port]`, with no path.

## Rotate the relay's key

1. Run `key new` to add a key. App builds seal to the newest key they were built with.
1. Ship an app build with the new key.
1. After no build uses the old key and 7 days have passed (a cap's lifetime), retire it:

   ```sh
   rainshadow-push --keys relay-keys.json key retire <id>
   ```

Back up `/data`: losing the key means shipping a new app build.
