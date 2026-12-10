# Notifications: sender wake through a blind push relay

*Slug: `notify`. Status: built, 2026-12-10 (normative text: SPEC §8.9, §13.2). Scope: iOS push; the desktop and TUI keep polling while running, and wake others.*

**Changed while building** (SPEC is current):
1. **Relay allowlist.** A cap names its relay URL, so any client can deliver it, but a
   client posts only to relays on its own allowlist (`RAINSHADOW_PUSH_RELAYS`, or the relay the
   iOS app was built with). Otherwise a member could publish a cap naming a server of theirs and
   collect every other member's IP and the timing of each message.
2. **Republish on joins too**, not only removals: joiners never see caps published before they
   arrived.
3. `WakeCap` carries an explicit `tier`; previews are padded to 64-byte steps.
4. **Previews can be spoofed by insiders** (found in review): any member of a group holds the
   cap and notify key, so they can post a preview naming any sender. Listed in SPEC §14; fix is
   signed previews checked against a roster in the shared keychain.

## Decision

Notifications are a usability requirement. They are **on by default and can be turned off**, per
network or for the whole app, by anyone who wants the stronger guarantee. Off means nothing below
happens: no capability is published, so nothing about the device leaves it.

The design: **the sender wakes the recipient.** Each member hands the other members of a group an
opaque *wake capability* inside MLS. After posting, the sender's client passes the recipients'
capabilities to a small **push relay** (`rainshadow-push`), which opens them and sends an APNs
push. The rainshadow server is not involved and learns nothing new. SPEC §0.2 holds unchanged.

## Why not the alternatives

| Option | What it exposes | Verdict |
|---|---|---|
| **Server pushes** (device registers an APNs token per mailbox) | The server stores mailbox → token: the device's whole membership, tied to an identifier Apple maps to an Apple ID. Mailboxes rotate every epoch, so re-registration also links epochs. | Breaks §0.2. No. |
| **Sidecar watches mailboxes** (SimpleX NTF-style; the sidecar polls or is fed appends) | The same mapping, held by a second operator. Only helps if that operator is independent of the server owner, and the APNs key forces it to be the app publisher. | Moves the leak; doesn't remove it. |
| **Device polls in the background** | The same polling the open app does today (SPEC §13, M6): one IP fetching every mailbox of the device, so the server sees co-membership. In the background it would do that all day instead of only while open. On iOS it can't work anyway: the app locks and drops its data key in the background (no mailbox IDs without it), and background refresh runs a few times a day at the OS's choice. | Reveals as much or more, and doesn't deliver. |
| **Sender wake + blind relay** (this proposal) | Server: nothing new. Apple and the relay: when a device is woken. The relay can infer co-membership from timing (see *What each party learns*). | Chosen. |

## Components

### 1. Wake capability (`WakeCap`, new app message)

A new `AppBody` variant, appended after `File` (old clients fail to decode it and drop it,
`engine.rs` `AppMessage::decode`). Valid in **every** group (network, channel, query):

```rust
WakeCap {
    cap: Option<Vec<u8>>,          // None = retract (notifications off for this group)
    tier: PreviewTier,             // Activity | Where | Full (see Preview tiers)
    notify_pk: Option<Vec<u8>>,    // X-Wing public key (1216 bytes); Some iff tier != Activity
    level: WakeLevel,              // All | Direct (mentions + queries)
    expires_ms: u64,               // ≤ 30 days out
}
```

`cap` is an HPKE seal (RFC 9180, X-Wing KEM, ChaCha20-Poly1305) to the relay's public key,
`info = "rainshadow/v1/wake-cap"`, of:

```rust
struct CapInner {
    key_id: u8,          // which relay key sealed it (rotation)
    cap_id: [u8; 16],    // random per (group, device); the relay's rate-limit key
    apns_token: Vec<u8>,
    apns_env: ApnsEnv,   // Sandbox | Production
    expires_ms: u64,     // the relay refuses expired caps
}
```

Rules:

* **Fresh per group.** Every group gets its own `cap_id`, its own HPKE ciphertext (randomized), and
  its own notify keypair. Two networks' members comparing what they hold see nothing in common,
  so §1's "nothing links your nicks across networks" holds.
* **Latest wins.** Receivers keep the newest valid `WakeCap` per (group, member), drop expired
  ones, and drop all of a member's when the member leaves the group.
* **Republish** after every membership change: removals (ex-members hold the old cap and must
  not keep ringing your phone) *and* joins (MLS gives joiners no history, so they never saw the
  earlier cap and couldn't wake you). Also when the APNs token, level or tier changes, and 7 days
  before expiry. It goes out on the next poll pass.
* Only sent if the client has a token, i.e. only iOS today. The desktop and TUI never send one.

### 2. Sender fan-out (core)

After a `Privmsg` or `Action` (also `File`; not `Edit`, `Reaction`, `Topic`, `Part` or control
messages) lands in the epoch mailbox, the sender's client, for each other member with a live cap:

* skips them if `level = Direct` and the message neither mentions them (core's `mentions_me`
  rule, GUI.md C3, evaluated against *their* nick) nor is in a query;
* otherwise queues one wake: `{cap, preview?}`, where `preview` exists only if they published a
  `notify_pk` (see tiers);
* sends each wake as **its own request**, in random order, each after an independent random
  delay of 0–3 s. No batching: a batch tells the relay exactly who is in the group.

Network-group wakes cover invites: a Welcome for a channel or query wakes the invitee through
their network-group cap with `level` ignored (an invite always counts as direct).

Wakes go out from the outbox like any other send and are dropped (not retried) after 60 s. A
missed wake costs one notification and nothing else.

### 3. Push relay (`rainshadow-push`, new crate and binary)

One endpoint:

```
POST /v1/wake   { cap: b64, preview: b64? }   → 202 (always, even on a bad or expired cap)
GET  /v1/info   → { keys: [{key_id, pk}] }
```

On a wake it opens `cap`, checks `expires_ms`, applies the rate limit and sends to APNs:

* **Rate limit / coalescing:** at most one push per `cap_id` per 30 s and per token per 10 s;
  extras within the window are folded into the next push. The table lives in memory with a
  few-minute TTL; nothing is written to disk.
* **Jitter:** each push leaves after a further random 0–2 s.
* **Payload:** `aps.alert` = "New activity" (localized on device), `mutable-content: 1`,
  `apns-collapse-id` = a constant, so the lock screen holds one notification, not a stack. If a
  preview came with the wake, it rides along opaque as `p` (≤ 2 KiB after sealing; larger previews
  are dropped, not truncated). No `cap_id`, no group hint: the NSE finds its key by trial
  decryption.
* **No logs** of tokens, caps, IPs or timing. `202` regardless of outcome, so a caller can't probe
  which caps are live.

Secrets: the APNs auth key (`.p8`, tied to the app's bundle ID) and the relay's HPKE private keys.
The relay's public keys ship in the app build (pinned), with `/v1/info` for rotation; a retired
key is kept until every cap sealed to it has expired (≤ 30 days).

Because only the holder of the APNs key can push to the app, **there is one relay per app
publisher**, serving every rainshadow server. Self-hosted rainshadow servers need nothing extra.

### 4. iOS: Notification Service Extension

* A new NSE target. Notify private keys are created by core per group, exported over the FFI and
  stored in the keychain (shared access group, `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`).
  They are **not** the data key and open nothing but previews. Leaving a group deletes its key.
* With `p` present the NSE trial-decrypts it against the stored notify keys (a few dozen X-Wing
  decaps; well inside the NSE's time and memory budget) and replaces the alert text. Otherwise
  the alert stays "New activity".
* Tapping opens the app, which unlocks with Face ID or the passcode as today and polls at once.
  The lock model doesn't change: the data key still goes when the app leaves the foreground.
* No badge count: nothing on the device can count unread while locked.

## Preview tiers (per network, setting in the app)

| Tier | `notify_pk` | Lock screen shows | Lands in iOS's notification store |
|---|---|---|---|
| **Activity only** (default) | not published | "New activity" | nothing sensitive |
| **Where** | published | `jpod · #general` | network and channel names |
| **Full** | published | `jpod · #general — orca: they're breaching off Lime Kiln` | names and message text |

The preview is sealed by the sender to the recipient's `notify_pk` for that group (HPKE, X-Wing,
`info = "rainshadow/v1/preview"`), so it keeps §0.3's post-quantum confidentiality in transit.
The sender fills the preview according to the recipient's published `tier`: names for `Where`,
names and text for `Full`. The labels are the sender's view of the network and channel names
(a secret channel's `~tag` is the recipient's local display and isn't included).

The settings copy should say plainly what "Where" and "Full" cost: iOS keeps notification
text on disk outside rainshadow's encryption, the same issue as the desktop's notification DB
(SPEC §9.1).

## What each party learns

To be added to SPEC §13 as its own bullet.

| Party | Learns | Doesn't learn |
|---|---|---|
| rainshadow server | Nothing new. | — |
| Group members | That you have notifications on in this group, and your `level` and tier. | Your APNs token, or anything linking your caps across groups. |
| Ex-members | Nothing after the next removal commit. Until then they can trigger rate-limited wakes. | — |
| Push relay | Device tokens and wake times; how many groups a token has caps in (distinct `cap_id`s); from timing, **which tokens get woken together**, i.e. likely co-membership. Previews' sizes. Without OHTTP, also the sender's IP. | Group IDs, mailboxes, names, content, the server used. |
| Apple | That the app on a device it can tie to an Apple ID got pushes, and when. Ciphertext previews. | Anything inside. |
| Relay + server colluding | By matching an append at *t* to wakes at *t* + ε: which devices belong to which mailbox's group. The server already gets co-membership by IP from polling (M6); this would tie it to an APNs token. | — |
| Relay + Apple (or a legal demand on both) | Co-membership tied to Apple IDs. **This is the real new risk**, and the reason the switch exists. | Content, names. |

Mitigations in this design: one request per wake, random sender delay, relay jitter and
coalescing, no relay logs, per-group caps. Shortcuts that weaken them are listed below.

## Abuse

* Only group members hold a cap; a cap is a bearer token for "wake this device for this group".
* A member can spam wakes; the relay caps them per `cap_id` and per token. Fix for a persistent
  abuser: remove them (republish follows) or turn notifications off for that group.
* Garbage caps cost the relay one HPKE open. Add a per-IP request limit at the front (or at the
  OHTTP gateway).

## POC shortcuts (to add to SPEC §12)

| Shortcut | Proper version |
|---|---|
| Wakes go to the relay over plain HTTPS, so it sees the sender's IP next to the recipient's token | OHTTP through a gateway run by a separate operator (the same fix as M6) |
| Co-membership by timing at the relay, at prototype scale where traffic is thin | Larger batching windows, decoy wakes to random live caps, and mixing at scale |
| O(N) wake requests per message in big channels | Relay-side fan-out tokens issued per group (needs care: a fan-out token *is* a membership list) |
| iOS only | FCM for Android through the same relay, with a `Fcm` variant in `CapInner` |

## Work plan

1. **SPEC**: §8.6 `WakeCap`, a new §8.9 "Notifications" (caps, fan-out, relay API, preview seal),
   §12 and §13 rows above, §14 entry for the relay+Apple risk. `rainshadow_proto::wake` for the
   formats and the seal/open functions, with test vectors.
2. **`rainshadow-push`**: axum service, in-memory rate table, APNs via token auth (HTTP/2),
   `ticket`-style CLI for key generation. Tests with a fake APNs.
3. **core**: cap publication and republish triggers, cap table per group, fan-out after send,
   notify keypairs, FFI to export keys and set the token, tier, and level. `MemTransport`-style
   fake relay for tests; adversarial tests for ex-member caps and cross-group unlinkability.
4. **iOS**: APNs registration, NSE target, keychain access group, settings screen (off / activity
   / where / full, and level per network).
5. **e2e**: real server + relay + fake APNs; assert the server DB and request log contain no new
   fields, and that a removed member's wakes stop after the removal commit.

## Open questions

1. Default level: `Direct` everywhere, or `All` in queries and small channels?
2. Should the relay keep per-token rate state at all, or rely on per-`cap_id` limits plus APNs's
   own throttling, to hold less in memory?
3. Who runs the OHTTP gateway once that lands? It has to be someone other than the relay's operator
   to mean anything.
4. Is the "Full" tier worth offering, given where iOS stores notification text?
