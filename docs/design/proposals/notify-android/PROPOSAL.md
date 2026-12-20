# Notifications on Android (and every other platform)

*Slug: `notify-android`. Status: built, 2026-12-19 (normative text: SPEC §8.9, §13.2). Scope:
Android through UnifiedPush, the relay for FCM too; nothing changes for iOS, the desktop or
the TUI. Follows `notify` (the sender-wake design) and keeps every property it has.*

## Decision

**Keep the one relay and the one wake protocol; let a cap name any kind of address.** The
sealed `CapInner` carries a `PushAddress`: an APNs token (iOS, as before), an FCM registration
token (Android with Google Play services) or a Web Push endpoint with its RFC 8291 keys
(Android through UnifiedPush, or anything else that speaks Web Push). Nothing in the sender
path, the server or the MLS messages knows which. The relay routes by kind.

**Android ships UnifiedPush first.** The app keeps its "no Google Play services" line: a
distributor app the user already has (ntfy, Sunup, NextPush, Conversations' …) gives
rainshadow a push resource URL, and the relay posts there, encrypted to the device and signed
with the relay's VAPID key. This needs nothing from Google and nothing the relay operator has
to sign up for: a VAPID key the relay makes itself.

**FCM is built into the relay and the core, but not into the Android app.** The relay takes a
Firebase service account and sends data-only messages; the core and FFI accept an `fcmToken`.
What's missing is the app side (the `firebase-messaging` dependency, a Firebase project, the
project's IDs in the build) and the owner's decision whether to carry Play services code at
all. If that decision is yes, FCM becomes the default on phones that have Play services and
UnifiedPush the path for the rest, the way Molly and Element do it.

**Desktop and the TUI stay as they are.** They run in the foreground, poll while they run, and
already notify on macOS, Windows and Linux. The wiki understated this (macOS only); fixed.

## Why not the alternatives

| Option | Verdict |
|---|---|
| **FCM only** | Needs Play services on the phone and a Google project on our side; de-Googled phones (the ones the Android app was written to run on) get nothing. Still worth having as the zero-setup path for everyone else: built on the relay side, waiting on the app side. |
| **UnifiedPush with the embedded FCM distributor** | One code path in the app, but the relay would have to be the Web Push→FCM gateway for its own endpoints, with a second encryption layer and FCM's collapse and priority controls lost behind it. A direct `Fcm` address is simpler and the proposal `notify` already planned it. |
| **A foreground service holding a connection** | What the design refused for iOS, for the same reasons: the server sees every mailbox of the device from one connection all day, Doze and OEM battery managers kill it anyway, and the app locks and drops its data key in the background. |
| **Web Push without encryption** | UnifiedPush 3.x distributors require RFC 8291, and the push server would see the preview bytes and the counts. The body is small; encrypting it costs one ECDH per push. |

## What changed (SPEC §8.9)

* **`PushAddress`** in `rainshadow_proto::wake`: `Apns{token, env}`, `Fcm{token}`,
  `WebPush{endpoint, p256dh, auth}`. Shape rules: tokens ≤ 256 bytes; endpoints ≤ 320 bytes,
  `https` only; `p256dh` an uncompressed P-256 point (65 bytes), `auth` 16 bytes. The
  address's **key** (token or endpoint bytes) is what the relay's rate table, bad-address
  pause and the publisher's retraction proof use; it stays unknown to other members.
* **Cap layout v2.** `CapInner{cap_id, address, expires_ms, sender_key}`, HPKE info
  `rainshadow/v2/wake-cap`. The relay opens v2 first, then the v1 layout (APNs only, info
  `rainshadow/v1/wake-cap`), so caps from iOS builds before this change keep working until
  they expire or are replaced (7 days at most). Clients only seal v2. `MAX_CAP_LEN` is
  unchanged (1633 bytes): the largest Web Push address fits.
* **Relay.** One `Pusher` per kind behind a router. Web Push: RFC 8188 `aes128gcm` with a
  4096-byte record (what the UnifiedPush connector and Tink accept), one record per push,
  `TTL: 3600`, `Urgency: high`, `Topic: rainshadow` on folded pushes (the push server keeps
  one), `Authorization: vapid t=…, k=…` with a 12-hour ES256 token per origin reused for an
  hour. FCM: HTTP v1, a service-account RS256 assertion traded for a bearer (aws-lc-rs, the
  provider the relay already links), data-only messages at `HIGH` priority with `ttl: 3600s`
  and `collapse_key: rainshadow` on folded pushes. The payload fields are the same on every
  platform (`p`, `n`, `paused`; FCM carries them as strings).
* **The relay as a POST oracle.** Anyone with the relay's public key can mint a cap naming
  any URL. The relay posts only to `https` endpoints on public addresses: the host is
  resolved first and refused if any address is loopback, private, link-local, CGNAT,
  multicast or otherwise not routable from the internet; redirects aren't followed; an
  operator can restrict endpoints to a host allowlist (`--webpush-hosts`). A host that
  doesn't resolve, or a server that refuses the push outright (400, 401, 403, 413), is a bad
  address: paused for an hour and counted toward the bulk slowdown, like `BadDeviceToken`.
  Residual: a host whose DNS answer changes between the check and the connection (rebinding)
  gets one request; the allowlist closes that.
* **Keys.** The relay's key file gains a `vapid` seed (made on the relay's first start, or
  by `key vapid`; `key list` prints its public key; `/v1/info` lists it). Android builds pin it like the relay's HPKE
  key, so it is not rotated casually: distributors bind registrations to it.
* **Core.** `PushSettings.address: PushAddress` (state files from before load as APNs).
  `MyWake` keeps the address it was sealed with; `token` stays the retraction proof.
* **FFI.** `set_push` takes exactly one of `apnsToken`+`apnsEnv`, `fcmToken`, `webPush{endpoint,
  p256dh, auth}` (base64url). `push_settings` says which (`transport`). `Native.openPreview`
  is `rs_open_preview` over JNI: the push handler opens previews without a core.
* **Android.** `org.unifiedpush.android:connector` 3.3. Registration goes through the saved
  distributor, the only one installed, or the picker the connector shows; the relay's VAPID
  key is passed so distributors that insist on one accept us. The connector decrypts
  messages; `PushServiceImpl` shows them. Notify keys, rosters and the registration live under
  `noBackupFilesDir/notify`, sealed with an AndroidKeyStore AES-GCM key that needs no user
  authentication (the handler runs with the screen locked), the twin of the iOS "after first
  unlock, this device only" keychain group. Previews are entries of their own grouped by
  conversation; content-free wakes fold into one entry with a running count, cleared at
  unlock. Settings mirror iOS: the switch (Android 13+ asks the permission first), "Notify me
  about", "Notifications show", plus "Delivered by" with a picker when several distributors
  are installed. `/notify block` works. The build takes `RS_PUSH_RELAY_URL`, `_KEY_ID`, `_KEY`
  and `RS_PUSH_VAPID_KEY` (repository variables in CI, Gradle properties locally).

## What each party learns (additions to §13.2)

* **The push server** (ntfy.sh, Mozilla's autopush behind Sunup, a self-hosted ntfy, a
  Nextcloud) stands where Apple does for iOS: it sees that a device got pushes and when, the
  relay's IP, and the size of each (padded by the record, so one size for all). It can't read
  the body. Unlike Apple it is the user's choice, and can be the user's own server.
* **The relay** additionally sees the endpoint's host, which says which push service a device
  uses. With FCM, Google stands where Apple does.
* **Members** learn nothing new: the cap is opaque, the same size whichever address is in it
  (padded by HPKE? no: the inner length shows through the ciphertext. A Web Push cap is
  ~200 bytes longer than an APNs cap, so a member can tell an Android/UnifiedPush device from
  an iPhone. Devices groups already carry the platform in the device name; accepted.)

## POC shortcuts (to add to SPEC §12)

| Shortcut | Proper version |
|---|---|
| FCM in the relay and core only; the Android app has no FCM path | `firebase-messaging` behind a build flag, FCM when Play services exist, UnifiedPush otherwise |
| The relay trusts DNS once per push (rebinding window) | Pin the resolved address for the connection (a custom resolver), or require the allowlist |
| One Android device holds one registration; a second distributor replaces the first | Fine for now: one phone, one push app |

## Work plan (done unless marked)

1. Proto: `PushAddress`, cap v2 with v1 opening, tests including the RFC 8291 vector.
2. Relay: router, Web Push (encrypt, VAPID, vet), FCM (assertion, bearer, messages), key
   file `vapid`, flags, `/v1/info`; tests with fake push servers.
3. Core and FFI: settings, publication, JNI `openPreview`.
4. Android: connector, service, store, notifier, settings, CI variables.
5. Docs: SPEC, wiki (Notifications, Android app, Run a push relay), changelog, READMEs.
6. **Not done:** an end-to-end run on a phone with a distributor against the production relay
   (needs the relay deployed and an app build with the variables set); the
   Android FCM path (needs a Firebase project and the Play-services decision).

## Open questions

1. Carry Play services code for FCM, or stay UnifiedPush-only and tell people to install ntfy?
2. Should the production relay restrict `--webpush-hosts` (e.g. to `ntfy.sh` and the
   owner's own ntfy) or post to any public host?
3. Default for new Android installs: off until turned on (as iOS today), or a one-time card
   after the first network join (the iOS follow-up that is also still open)?
