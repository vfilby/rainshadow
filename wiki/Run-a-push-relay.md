# Run a push relay

This page shows how to run `rainshadow-push`, the relay that wakes the iOS and Android apps
when someone mentions you, sends you a direct message, or invites you. It's for whoever
builds and distributes the apps. Most people never need one.

## How the push relay works

The push relay is separate from any rainshadow server, and the server isn't involved in
notifications.

1. A phone that wants notifications gives the other members of each group a **wake
   capability**, inside MLS. The capability is encrypted to the relay's public key, so only the
   relay can read the device token inside it.
1. When someone sends a message, their client posts your capability to the relay.
1. The relay opens it, merges wake-ups for the same device, and sends one content-free push:
   through Apple Push Notification service (APNs) to an iPhone, or as an encrypted Web Push
   message to the UnifiedPush app on an Android phone. (It can also send through Firebase
   Cloud Messaging, for a future Android build with Google Play services.)

There's one relay per app build, because it needs that app's APNs key and signs Web Push
messages with a key the Android build pins. One relay serves users on every rainshadow
server. For what the relay can learn, see
[Security deep dive](Security-deep-dive#notifications).

## Before you begin

- For iOS: an Apple Developer account with the Push Notifications capability for the app's
  bundle ID, and an APNs authentication key (`.p8` file), its key ID, and your team ID.
- For Android: nothing to sign up for. The relay makes its own Web Push (VAPID) key.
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
1. Make the relay's Web Push key, for Android. Run this once:

   ```sh
   docker compose -f docker/push.compose.yaml run --rm push key vapid
   ```

   It prints the VAPID public key the Android build pins. Keep it: distributors bind
   registrations to it, so a new key means every Android user turns notifications off and on.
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

1. Create the relay's key pair, and its Web Push key for Android:

   ```sh
   rainshadow-push --keys relay-keys.json key new
   rainshadow-push --keys relay-keys.json key vapid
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

Web Push is on whenever the key file holds a VAPID key. Two options go with it:

| Option | Does |
|---|---|
| `--webpush-contact mailto:you@example.org` | Put in every Web Push request, so a push server's operator can reach you. Optional. |
| `--webpush-hosts ntfy.sh,push.example.org` | Only post to these hosts (and their subdomains). Unset, the relay posts to any public host; private and local addresses are always refused. |

To send through Firebase Cloud Messaging as well, pass `--fcm-service-account` with the
JSON key of a Firebase service account (Firebase console > Project settings > Service
accounts). No shipped Android build uses FCM yet.

Without `--apns-key`, a VAPID key, or a service account, the relay logs wake-ups of that
kind instead of sending them. Use this for development.

### Behind a reverse proxy

The relay rate-limits requests by client IP address. Behind a reverse proxy, every request
arrives from the proxy's address, so the whole world shares one limit. If your proxy sets
`X-Forwarded-For`, start the relay with `--trust-proxy` (or `RAINSHADOW_PUSH_TRUST_PROXY=true`,
or `trust_proxy = true` in the config file). The relay then uses the last address in the
header, which is the one your proxy appended. Don't set it without such a proxy: anyone can
send the header and pick their own limit.

## Build the apps with your relay

Set these build settings in `apps/rainshadow-ios/project.yml`, as Gradle properties for the
Android app (`-PrsPushRelayUrl=…` and so on), or as repository variables for the TestFlight
and Android workflows:

| Setting | Value | Used by |
|---|---|---|
| `RS_PUSH_RELAY_URL` | The relay's public HTTPS URL | iOS, Android |
| `RS_PUSH_RELAY_KEY_ID` | The key ID from `key new` | iOS, Android |
| `RS_PUSH_RELAY_KEY` | The public key from `key new` | iOS, Android |
| `RS_PUSH_VAPID_KEY` | The public key from `key vapid` | Android |

To print them again, run `key list`. If the URL or key is empty, the build has no
notifications. If only the VAPID key is empty, UnifiedPush apps that insist on one (Sunup
does, ntfy doesn't) refuse to register the app.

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
mint caps for made-up device tokens. The relay bounds what a cap, and the source sending it,
can cost:

- A cap whose expiry lies more than 7 days plus one day of clock skew in the future is
  refused.
- Each member gets a burst allowance per conversation and device: 20 wake-ups at once,
  refilling over a minute (`--sender-burst`, or `sender_burst` in the config file; 0 turns
  it off). When it runs out, that member's wake-ups there pause for a minute; the wake-up
  that hit the limit is still pushed, flagged so the device can say more is waiting, and the
  rest are dropped.
- A wake-up with a preview is a push of its own, so each message shows; a device takes up
  to 60 of them at once across all conversations and members, refilling over a minute, then
  the same pause with one notice (`--device-burst`, `device_burst`; 0 turns it off). At most
  4096 such pushes wait to leave at once across the relay; past that, a preview wake-up is
  folded like a content-free one.
- Wake-ups without a preview fold into one collapsing push per device: at most one per 30
  seconds per cap and one per 10 seconds per device, carrying how many wake-ups it stands
  for. At most 64 caps are folded into one pending push.
- Pushes leave in batches, devices in random order and each device's pushes in order, so
  devices woken together are harder to link by timing. A push waits a random 0 to 3 seconds for its batch, at most 6
  (`--batch-window`, or `batch_window` in the config file; seconds, 0 to 60; 0 sends each
  push at once).
- The rate table holds at most 16384 devices (`--max-tokens`, or `max_tokens` in the config
  file), about 56 MiB when every entry holds the most it can, so minted caps can't grow it
  past the container's 128 MiB.
- Each client IP address has a token bucket for `POST` requests: 100 at once, then 10 per
  second (`--source-burst`, `--source-rate`; `source_burst`, `source_rate` in the config
  file; 0 turns the rate limit off). Past the bucket, the relay answers 429. Because a
  device's rate state is forgotten 5 minutes after its last push, one address can keep at
  most about 3000 minted devices in the table at a time, not 16384. The bucket table holds
  65536 addresses; the relay stores no address anywhere else and never logs them.
- When Apple answers `BadDeviceToken` for a device token, which is what a token that never
  existed gets, the relay drops wake-ups for that token for an hour instead of asking Apple
  again. When 32 such answers arrive within a minute (`--bad-token-burst`, `bad_token_burst`;
  0 turns this off), someone is spending the relay's pushes on minted caps, and the relay
  holds every push back for 30 seconds. A real token that stopped existing (Apple's
  `Unregistered`) isn't counted.
- Requests time out after 10 seconds, at most 256 are served at once, and a client gets 10
  seconds to send its request head.

What remains: a flood from many addresses still fills the rate table for a few minutes at
a time. Caps that carry a relay-issued proof of token registration would end that; see
[Known limitations](Security-deep-dive#known-limitations).

The relay logs nothing about device tokens, caps, or senders; failed Apple requests are
logged without their URL, which would name the token.

## Retracted caps

When a phone replaces one of its caps (new settings, a member joined or left, the cap is
near expiry, the conversation was set to quiet) or turns notifications off, it asks the
relay to stop honouring the old cap with `POST /v1/retract`, proving it owns the cap by
sending the device token the cap seals. Other members hold the cap but not the token, so
they can't retract each other's caps. The relay keeps retracted cap IDs in memory until the
cap would have expired, at most 7 days, in a table of 65536 entries. A restart forgets
them; the phone republishes within its normal cycle, and the old cap expires on its own.

Clients accept a relay URL only in the form `https://host[:port]`, with no path.

## Rotate the relay's key

The VAPID key isn't rotated: Android registrations are bound to it, and a new one means
every Android user turns notifications off and on again. The HPKE keys are:

1. Run `key new` to add a key. App builds seal to the newest key they were built with.
1. Ship an app build with the new key.
1. After no build uses the old key and 7 days have passed (a cap's lifetime), retire it:

   ```sh
   rainshadow-push --keys relay-keys.json key retire <id>
   ```

Back up `/data`: losing the key means shipping a new app build.
