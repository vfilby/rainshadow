# Security deep dive

This page explains rainshadow's threat model: who might attack you, what each party can and
can't learn, what a malicious server or member can do, and which weaknesses are known and not
yet fixed. It's for people deciding whether rainshadow fits their needs and for reviewers
looking for problems.

For the algorithms and key derivations behind these claims, see [Cryptography](Cryptography).

**Note:** rainshadow is a prototype. It hasn't had an external security audit. Don't rely on it
where a failure would put someone in danger.

## Summary

rainshadow protects:

- **What you say.** Messages, files, reactions, edits, and topics are end-to-end encrypted with
  MLS. Only the current members of a channel or direct message can read them.
- **Who you are and who you talk to, from the server.** The server has no accounts. It never
  sees nicks, network or channel names, member lists, or which messages belong to which
  conversation.
- **Secret channels, from the rest of the network.** Members who aren't in a secret channel
  can't learn its name, its members, or that it exists.
- **The future, after someone leaves.** When a member is removed, keys change. They can't read
  anything sent afterwards, and they lose the ability to write to the server.
- **Recorded traffic, from future quantum computers.** Key agreement uses a hybrid of X25519 and
  ML-KEM-768.
- **Your data on a lost device.** Local data is encrypted under a passcode by default.

rainshadow doesn't protect:

- **Your IP address and timing.** The server sees which IP address polls which mailboxes, and
  when. From that, it can work out which clients share a group, though not their names.
- **Against a compromised device.** Anyone who controls an unlocked device you use can read
  everything on it and act as you.
- **What other members do with what they've seen.** Members keep the history they received, and
  can screenshot or forward it.
- **Against a malicious server withholding messages.** A server can delay or drop messages, or
  show different members different views. Clients don't detect this yet.

## Parties

| Party | Who they are | Trusted with |
|---|---|---|
| You and your devices | Every device you've linked to your identity on a network | Everything |
| Members of a conversation | Everyone in a channel or direct message with you | What's said there |
| Network members | Everyone on the same network | Nicks, ops, the list of open channels, device fingerprints |
| Ops | Network operators, marked `@` | Admitting and removing network members |
| Ex-members | People removed from the network or a channel | Nothing new after their removal |
| Server operator | Whoever runs `rainshadow-server`, and anyone with its database | Storing and relaying sealed blobs; nothing about content or identity |
| Network observers | Your ISP, Wi-Fi operator, or anyone on the path | Nothing beyond what TLS exposes |
| Push relay operator | Whoever runs `rainshadow-push` for an app build | Delivering content-free wake-ups |
| Apple | Delivers iOS notifications | That your app received a push |

## What each party can see

| | Message content | Channel names, topics | Who's in a group | That a group exists | Your IP address and timing |
|---|---|---|---|---|---|
| Members of that conversation | Yes | Yes | Yes | Yes | No |
| Network members, open channel | Only if they join | Yes | Yes, if they join | Yes | No |
| Network members, secret channel | No | No | No | No (see [Invitations](#what-network-members-learn)) | No |
| Ex-members | Only what they saw before removal | Only before removal | Only before removal | Only before removal | No |
| Server operator | No | No | Inferred from polling, without names | Inferred from polling | Yes |
| Network observer | No | No | No | No | Yes, but not mailbox IDs |
| Push relay operator | No | No | Inferred from timing, tied to device tokens | No | Yes, for senders of wake-ups |

## The server

The server is a dead drop. Clients post sealed blobs to derived 32-byte addresses and poll them.

### What the server stores

- Objects under opaque 32-byte outer IDs: sealed blobs, their bucketed sizes, a commit flag, a
  sequence number, and an expiry time. Nothing records which network an object belongs to.
- Hashes of unused network creation tickets.
- For each network: a random 16-byte network ID, the hashes of its write keys with their expiry,
  and the day it was last written to (no finer).
- Hashes of invite keys, with the invite mailbox each one may write to.

It stores no accounts, IP addresses, request logs, member lists, or names. Objects expire after
14 days by default. Networks with no writes for a year are deleted.

### What the server sees while handling requests

- **Which IP polls which mailboxes.** Each client polls all its mailboxes every 2 seconds (with
  random jitter), from one IP address and usually one connection. A logging server could link a
  client's mailboxes, follow them from one epoch to the next, and see which clients poll the
  same mailbox. That reveals **who shares a group with whom**, by IP address, without names.
  This is the biggest metadata weakness today (M6 in [Known limitations](#known-limitations)).
- **Which network a write is for.** Since writes need the network's key, the server knows the
  network ID while handling a write. It doesn't store it next to the object.
- **Message volume and size buckets.** The commit flag and sizes let it tell control traffic
  (KeyPackages, Welcomes, commits) from chat (L7).
- **Shared files.** A burst of 768 KiB uploads into one network from one client, then downloads
  of the same slots by others. It can estimate the file's size and who downloaded it, but not
  its name, type, or content.
- **Device links.** A device link uses an invite key with a 30-minute lifetime instead of 7
  days, so the server can tell linking a device from inviting a person, but not whose.

The server doesn't log mailbox IDs, network IDs, or client IP addresses unless started with
`--debug-log-ids`. A reverse proxy in front of it may log request paths, which contain mailbox
IDs; see [Run a server](Run-a-server) for how to turn that off.

### What a malicious server can do

- **Withhold, delay, or drop messages**, for everyone or for some clients.
- **Fork a group**, showing different members different commits. Members don't yet compare
  epoch authenticators, so this goes unnoticed (L5).
- **Refuse service** or delete everything.
- **Correlate metadata** as described in the previous section, and share it with others.

### What a malicious server can't do

- Read any message, name, or membership list. Everything it holds is sealed with keys derived
  from MLS secrets or from secrets in links it never sees.
- Move a blob from one mailbox to another: the seal's authenticated data includes the mailbox
  ID.
- Make a client accept a forged message or membership change: MLS authenticates every message
  and commit, and clients check every commit against the
  [authorization rules](Cryptography#authorization-rules).
- Win a commit race with junk: clients apply the first *valid* commit, not the first one stored.
- Redirect a client: clients don't follow HTTP redirects.
- Substitute its own network for a real one when you join: the invite link pins the fingerprint
  of the op who made it.

## Network members

A network is a community that shares one MLS group. Its members trust each other more than they
trust the server, but not completely.

### What network members learn

Every network member sees:

- Every member's nick, op status, and number of devices, with each device's fingerprint and
  made-up name, and when devices are added or removed.
- The directory of listed channels: names, topics, modes, and sidebar groups.
- Who joins and leaves listed channels, and the current GroupInfo of open channels.

About secret channels and direct messages, a network member who isn't in them can learn only
this:

- That member *X* was added to *some* channel or direct message, and when. Each invitation puts
  one sealed Welcome in *X*'s inbox, which every network member can derive.
- Roughly how big that group is. The Welcome carries the ratchet tree, so its size bucket grows
  with the group: 2 to 3 members fit in 8 KiB, 4 to 7 in 16 KiB, and 8 to 15 in 32 KiB. A
  direct message looks the same as a small channel.
- That one of *X*'s KeyPackages was claimed recently, from the public KeyPackage count.

They can't learn the channel's name, whether it's a channel or a direct message, who sent the
invitation, who else is in it, or anything said in it. Those are all inside MLS, and the
Welcome is readable only with *X*'s KeyPackage private key.

### What a malicious network member can do

- **Drain or poison KeyPackages.** Any member can claim all of another member's KeyPackages, so
  nobody can invite them until their client tops up, or plant junk KeyPackages that block
  invitations (M2).
- **Block membership changes for an epoch** by filling a mailbox's 16-commit limit with junk,
  and stop external joins to an open channel with a plausible-looking junk commit
  (H2-residual).
- **Register a new write key**, which forces every member's client to rekey within about a
  minute. It's a nuisance, not a lockout (key squatting).
- **Spam notifications.** Any member of a group can trigger wake-ups for the others' devices,
  rate-limited to one per 30 seconds per cap and one per 10 seconds per device.
- **Spoof notification previews.** Previews aren't signed, so a group member can make your lock
  screen show a message that names any sender and says anything. The default notification tier
  shows no preview.

A malicious member can't read conversations they're not in, impersonate another member, change
someone's nick, add people without being an op, or remove anyone from a channel unless they're
a current op or the channel's creator. Being kicked from the network ends those rights at
once, before the cascade reaches each channel.

They also can't crash other clients with malformed key material: every encryption key that
arrives from another member (in a KeyPackage, a commit, a Welcome, or a channel's GroupInfo)
is checked to be an X-Wing key of the right length before anything is encrypted to it. The
post-quantum KEM library that OpenMLS 0.9 pins panics on shorter keys (RUSTSEC-2026-0331), so
without this check one hostile member could have taken down a whole channel. A late message
from a member who has since been removed is dropped, never shown as coming from whoever took
over their place in the tree.

## Ops

Ops can invite people to the network, remove anyone from the network, grant and revoke op, and
manage listed channels. An op can't read secret channels or direct messages they're not in.
Removing someone from the network removes them from those too, through the cascade, without
the op learning what they were.

Invites need the op's client to be online: it admits the first join request automatically.
There's no approval step yet.

## Removal and ex-members

When someone is removed from a network:

1. The network commit starts a new generation. Every remaining member derives a new network
   secret and write key from it; the removed member can't.
1. Welcome inboxes, KeyPackage stores, and open-channel join slots move to new addresses the
   removed member can't compute.
1. The server stops accepting the old write key after 300 seconds.
1. Other members remove the ex-member from every channel and direct message, starting at least
   10 seconds after they see the network removal.

An ex-member keeps what they saw before: names, members, and history. They can't read anything
sent after their removal, see new invitations, or write to the network with a stock client.

Two gaps remain:

- **The cascade window.** Until the cascade commit lands in a channel, at least 10 seconds after
  the removal, the ex-member can still read new messages there.
- **Key squatting.** Because the server can't verify MLS, a removed member running a modified
  client can register a write key of their own during the 300-second grace period, or during
  the following 7-day rekey window. That lets them write junk into the network's storage. They
  still can't compute any current address, so they can't read anything or touch the network's
  real mailboxes.

## Your devices

Each device has its own MLS leaf and signature key. Devices never share keys or MLS state.

- **Any device is you.** Each of your devices can send as you, invite, link another device, and
  remove your other devices. A stolen, unlocked device, or a device link someone intercepts
  within its 30 minutes, is a stolen identity until you remove that device from another one.
- **Everyone sees device changes.** Adding or removing a device shows a notice with its
  fingerprint to the whole network, and changes your identity fingerprint, which resets other
  people's compared marks for you.
- **Removing a device is a removal.** It starts a new generation and cascades the device out of
  every group, with the same guarantees as removing a person.
- **The server can link your devices**, because they poll the same mailboxes from different IP
  addresses.

See [Multiple devices](Multiple-devices) for how to link and remove devices.

## Verify who you're talking to

Fingerprints are the only way to be sure a nick belongs to the person you think it does. An op
who admits an impostor under a familiar nick, or an invite link passed through an untrusted
channel, can't be detected any other way.

- When you join, the app shows the fingerprint of the op who invited you. Compare it with them
  over a channel you already trust, such as in person or on a call.
- To compare later, use `/whois <nick>` or the member's card, then mark it with `/verify`. A
  compared mark is stored only on your device, and the client warns you if that person's
  fingerprint changes.

See [Verify identities](Verify-identities).

## Your device

### Encryption at rest

New data directories are encrypted with a random data key, wrapped by your passcode (Argon2id)
and optionally by Touch ID, Face ID, or a fingerprint. The iOS and Android apps always encrypt.
The desktop app and terminal client let you decline on first run.

What this protects: everything private in the data directory, against someone who gets your
disk or a backup.

What it doesn't protect:

- **Data from before you turned it on.** Plaintext can survive in APFS snapshots, Time Machine
  backups, other backups, and unallocated SSD blocks.
- **Rollback.** Someone who can write to your data directory can put back an older encrypted
  file, or delete the vault and plant a plaintext directory.
- **Sizes, counts, and modification times** of files.
- **Memory.** Keys and plaintext are in memory while the client is unlocked, and can reach swap,
  hibernation files, or crash dumps.
- **Notifications.** Notification text that macOS or iOS shows is stored by the operating system,
  outside rainshadow's encryption.

There's no passcode recovery.

### Phone apps

The iOS and Android apps add protections for devices that are often lost or stolen:

- They lock whenever they leave the foreground, dropping the data key and every decrypted line.
- After three wrong passcodes, each attempt waits longer, up to 60 seconds.
- Data is excluded from cloud backups and device transfers, because restored MLS state would
  break your groups.
- The iOS app refuses third-party keyboards and hides content in the app switcher. The Android
  app blocks screenshots by default and asks keyboards not to learn from what you type.
- Invite and device links copied to the clipboard expire after two minutes.
- Photos are re-encoded before sending, which removes location and other EXIF data.

### Client hardening

All clients treat everything from the network as hostile:

- Control characters, bidirectional overrides, zero-width characters, and similar are removed
  from nicks, messages, topics, and names before display.
- Links in messages are shown but never opened or fetched. If a link's text differs from its
  URL, the URL is shown.
- Received files are never opened or run automatically. On macOS, saved files are quarantined so
  Gatekeeper checks them. Inline images are shown only if their bytes are PNG, JPEG, GIF, or
  WebP, never SVG.
- Messages over length limits are dropped: 4,096 bytes of text, 390 bytes for topics.
- The desktop app's interface runs in a web view that never sees keys or secrets; the Rust core
  holds them. The phone apps work the same way.

## Notifications

Notifications are optional. Only the iOS app receives them today. The rainshadow server learns
nothing new from them: wake capabilities travel inside MLS, and wake-ups go to a separate push
relay.

With notifications on:

- **Members of a group** see that you have notifications on there, at which level and preview
  tier. They don't see your device token.
- **The push relay** sees device tokens and when each is woken, and the IP address of each
  sender. From timing, it can infer which devices are woken together, which suggests who shares
  a group.
- **Apple** sees that your app received pushes, and when.
- **The push relay and the rainshadow server together** could match a message at one time with
  pushes a moment later, tying a group's mailbox to device tokens, and with Apple's help, to
  Apple IDs.

If that's more than you're comfortable with, turn notifications off for a network or for the
device. See [Notifications](Notifications).

## Running a server safely

- Put the server where only the people you invite can reach it. Tailscale is the recommended
  setup; see [Run a server](Run-a-server).
- If a reverse proxy terminates TLS, turn off its access log for this site. Request paths contain
  mailbox IDs, and an access log would pair them with client IP addresses (L6). A leaked ID is
  a read capability, not a write one: a mailbox only takes writes through the path that
  created it, and an invite mailbox's key can't be replaced by another network's members
  while it is live.
- A TLS-terminating service such as a Cloudflare tunnel sees every client's IP address and
  polling pattern, but not message content.
- The container image runs as an unprivileged user on a read-only file system with no
  capabilities.

## Known limitations

These are known, documented, and not yet fixed. IDs match the security review in
[`SPEC.md` section 14](https://github.com/vfilby/rainshadow/blob/main/SPEC.md#14-known-limitations--roadmap-security-review-phase-4).
Fixes are logged on [Security updates](Security-updates). Every row is also a GitHub issue
labelled [`known-limitation`](https://github.com/vfilby/rainshadow/issues?q=is%3Aissue+label%3Aknown-limitation),
with the proposed fix in it.

| ID | Limitation | Planned fix |
|---|---|---|
| M6 | The server can infer the membership graph of every group from which IP addresses poll which mailboxes. | Fetch each mailbox through Oblivious HTTP, in random order, with decoy fetches. |
| L5 | A server that forks a group or withholds messages goes unnoticed. | Members compare epoch authenticators and alert on a mismatch. |
| M1-residual | Network members see that someone received an invitation, when, how many, and roughly how big the group is. | Rotate inbox addresses every epoch, pad Welcomes to fixed sizes, add decoys. |
| M2 | Network members can drain or poison another member's KeyPackages and watch when they're invited. | Rotate store addresses every epoch, and hand out claim tokens inside the network group. |
| H2-residual | Anyone who can write to a group's mailbox can fill its 16-commit limit with junk and block membership changes for that epoch, or block external joins to an open channel. | The server accepts only commits signed by a key bound to the epoch. |
| Key squatting | A removed member with a modified client can keep write access to the network's storage for up to about 7 days. They can't read anything. | Server-verifiable rotation and per-network quotas. |
| Window | An ex-member can read channel messages for at least 10 seconds after a network removal. | Commit the cascade in the same pass as the removal. |
| L6 | Mailbox IDs are in URL paths, so reverse-proxy access logs can record them next to client IP addresses. | Move IDs into request bodies, or don't log paths. |
| L7 | Size buckets and the commit flag let the server tell control traffic from chat. | One bucket for control traffic, and server-verifiable commits. |
| Invite-only race | A member whose client hasn't yet seen a channel switch to invite-only can reopen it to self-joins until the next commit. | Order the mode with the channel's own commits. |
| Ghost member | A joiner who backed off from a junk commit may still hold a leaf that other members accepted, until their next join. | Same fix as H2-residual. |
| Any device is you | A stolen unlocked device or intercepted device link is a stolen identity until you remove it. | A confirmation code at link time, and a per-member key that cross-signs devices. |
| Old client joins later | An op can invite someone whose client predates multiple devices into a network that uses them, and that client drops off the network. | Refuse joiners whose KeyPackage doesn't advertise device support. |
| Preview spoofing | Notification previews aren't signed. | Sign previews with the sender's MLS key. |
| Wake spam | Any group member can trigger rate-limited wake-ups for others, and a removed member keeps doing so until the cap they hold expires (7 days at most): the relay can't revoke a cap. | Per-sender limits, per-group mute, and a retraction call at the relay. |
| Push metadata | The push relay, with Apple or the rainshadow server, can link devices woken together. | Oblivious HTTP for wake-ups, wider batching, decoy wake-ups. |
| Relay cap minting | The relay's public key is public and nothing proves a cap came from the app, so anyone can mint caps for made-up device tokens, fill the relay's rate table for a few minutes at a time, and make it spend pushes on bad tokens. | Per-source rate limits, pausing on bad-token answers from Apple, and relay-issued proof of token registration. |
| Server move | `/server move` proves the new URL is the same server by asking it about each network's write key, which shows the keys to whatever answers at that URL. | Probe with the key hash instead. |
| Secrets in app runtimes | On Android the biometric wrapping key crosses to Kotlin as an immutable string that lives until garbage collection, and the phone apps hold the passcode and seeds in their own runtimes while unlocking. The Rust side wipes its copies. | Pass the key as a byte array, and review app-side copies each release. |
| At-rest migration failure | If turning encryption on or off fails after the commit point and recovery fails too, the running client's next save writes a file in the old format until the next open rolls it forward. Needs an I/O failure at exactly that moment. | Refuse further saves after a failed recovery until restart. |
| KeyPackage burned by a bad Welcome | OpenMLS deletes a KeyPackage's private key when a Welcome to it is staged, before the client's checks run. A malicious server that hands one KeyPackage to two claimers can silently break the honest Welcome while the inviter believes it was delivered. | Count unexpected failures and warn; peer confirmation of Welcomes. |
| IDs in error text | Transport error messages carry the request URL, so an error shown in a buffer can name a mailbox ID or network scope. A client log written to disk would hold them. | Strip URLs from transport error messages. |
| Unbounded op grants | Ops can grant op to any member ID, including ones not on the network, and the op list only grows until a de-op, so a hostile op can bloat it. | Ignore grants to non-members, and cap the list to current members on every network commit. |
| At rest | No rollback protection; plaintext from before encryption can survive in snapshots and backups; file sizes and counts show. | Remember encryption outside the directory, and add a monotonic counter. |
| Signatures | MLS signatures are classical Ed25519. | Hybrid ML-DSA signatures when OpenMLS supports them. |
| Pinned dependencies | OpenMLS 0.9 pins a libcrux KEM and DRBG with known panics on malformed input, and a SQLite build with a known CVE. Clients length-check every key before libcrux sees it, and the server only ever binds client bytes as values. `cargo audit` runs in CI; `.cargo/audit.toml` lists each accepted advisory with its reason. | Move to OpenMLS 0.10 and its libcrux backend when released. |
| Envelope version | The outer envelope's version byte isn't covered by its authentication tag. Harmless with one version; a second would let the server relabel ciphertexts. | Bind the version into the seal's associated data at the next protocol bump. |
| Preview replay | Notification previews carry no timestamp and aren't bound to the cap, so the relay can re-attach an old preview to a later push. The app itself shows only what really arrived. | Timestamp previews and bind them to the cap; the extension drops stale ones. |
| Secrets not wiped | The 32-byte secret and seal-key types are copied freely and never zeroed, so network secrets, write keys, invite secrets and notify seeds stay in memory until overwritten. | Make them zeroize on drop. |
| Resurrected member ID | After a kick, an op can add a new leaf carrying the kicked member's ID with a key of their own; it inherits the nick and can edit that member's old messages. | Carry former member IDs in the state snapshot and refuse such adds; prune nicks on removal. |
| Poisoned tree on disk | A client that merged a bad encryption key before the length guard existed isn't re-checked when the group loads; its next membership change still crashes. | Check the tree on load, mark the group broken, and ask the user to rejoin. |
| FFI lock race | A phone-app call that started just as the app locked can run to completion with the data key alive while the screen says locked. | A cancellation token every call watches. |
| iOS image dimensions | Inline images have no pixel cap, so a huge image can get the app killed each time it scrolls into view. Android downsamples. | Decode through a thumbnail API with a 2048 px cap. |
| Android biometric robustness | Some key-store errors surface raw instead of falling back to the passcode cleanly, and locking in the middle of turning biometrics on can leave a stale wrapping. No secret exposure. | Catch every key-store error; make enabling biometrics atomic. |
| Openable file types | Open hands macro-capable office documents and third-party-parsed media containers to the OS's default app. | Trim the list to formats the OS renders itself. |
| Markdown URL parsing | Trailing punctuation after a URL is parsed quadratically, bounded by the message size cap. | Count parentheses once. |
| Server load shedding | The server queues requests beyond its in-flight cap instead of refusing them, so slow unauthenticated requests can stall every client for up to a minute per round. Tailscale-only deployments aren't exposed. | Refuse with 503 behind the limit; per-IP limits at the proxy. |
| Ghost leaf | If an inviter's client dies between adding a joiner and sending the snapshot, the joiner's leaf stays in the network group, unbound to any nick, until an op removes it. The joiner recovers with a fresh invite. | Joiners confirm within a deadline, or ops' clients remove leaves that never spoke. |

The protocol also has deliberate prototype shortcuts, such as invites that need the op online
and history for new devices coming from one other device. They're listed in
[`SPEC.md` section 12](https://github.com/vfilby/rainshadow/blob/main/SPEC.md#12-poc-shortcuts-deliberate-to-revisit).

## Tests that back these claims

- [`adversarial_tests.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-core/src/adversarial_tests.rs)
  attacks the client with forged Welcomes, commits, KeyPackages, and snapshots.
- [`policy.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-core/src/policy.rs)
  tests every authorization rule.
- [`rotation_tests.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-core/src/rotation_tests.rs)
  covers removals, generations, and write-key rotation.
- [`hardening_tests.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-core/src/hardening_tests.rs)
  plays the attacks found in the December 2026 audit: truncated keys in KeyPackages and join
  requests, late messages from a reused leaf, kicked ops and creators acting in channels, and
  joins whose inviter vanished. [`treecheck.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-core/src/treecheck.rs)
  pins the key-length rule.
- The server's [`tests/api.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-server/tests/api.rs)
  checks admission, key rotation, invite-key scoping, and that the two write paths can't reach
  each other's mailboxes.
- [`cargo audit`](https://github.com/vfilby/rainshadow/blob/main/.github/workflows/ci.yml)
  runs on every push, with the accepted advisories explained in
  [`.cargo/audit.toml`](https://github.com/vfilby/rainshadow/blob/main/.cargo/audit.toml).
- The end-to-end tests in
  [`crates/rainshadow-e2e`](https://github.com/vfilby/rainshadow/tree/main/crates/rainshadow-e2e)
  run real clients against a real server over HTTP, then scan the server's database for any
  plaintext name, nick, or message.
- [Security updates](Security-updates) lists every fix with the release it shipped in and the
  test that pins it.

## Report a vulnerability

Report security problems privately through the repository's
[security advisories](https://github.com/vfilby/rainshadow/security/advisories/new), not in a
public issue.
