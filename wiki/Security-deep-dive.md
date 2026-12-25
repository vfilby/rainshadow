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
  ML-KEM-768. Signatures are still classical; see [Post-quantum](Post-quantum).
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
| Your UnifiedPush app's server | Delivers Android notifications (ntfy.sh, or a server you choose) | That your app received a push |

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

- Objects under opaque 32-byte outer IDs: sealed blobs, their bucketed sizes, a sequence
  number, and an expiry time. Nothing records which network an object belongs to. For a
  group's epoch mailbox, also its two public epoch keys, a hash of each entry, and which
  entries are external commits.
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
  This is the biggest metadata weakness today, and an accepted one (M6 in
  [Known limitations](#known-limitations)). A hoster who cares can front the server with an
  Oblivious HTTP relay run by someone else; see [Run a server](Run-a-server).
- **Which network a write is for.** Since writes need the network's key, the server knows the
  network ID while handling a write. It doesn't store it next to the object.
- **Message volume and size buckets.** Sizes let it tell members' commits, which are usually
  bigger, from chat, and it sees which entries are external commits (joins to an open
  channel). It can tell KeyPackages and slots from messages by the request (L7). It no
  longer gets a commit flag.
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
- **Fork a group**, showing different members different commits. For the network group and
  open channels, members compare epoch authenticators across the two, and a member whose copy
  differs, or who stays behind for 5 minutes, sees a warning. Secret and invite-only channels
  are compared the same way between pairs of their members, inside private conversations they
  already share. A fork of a private conversation still goes unnoticed (L5).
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

- Usually nothing about *X*'s invitations. Each KeyPackage names the inbox its Welcome goes
  to, and only whoever claims it learns that inbox. A member who claims one of *X*'s
  KeyPackages, which uses it up, can see Welcomes to that inbox: that *X* was added to *some*
  channel or direct message, and when, for KeyPackages *X*'s device deposited in the same 2
  days (or as long as the last-resort KeyPackage they got stays in place).
- Whether that group has more than a few dozen members. Welcomes are padded to at least
  64 KiB, so smaller groups, and direct messages, all look alike.

They can't learn the channel's name, whether it's a channel or a direct message, who sent the
invitation, who else is in it, or anything said in it. Those are all inside MLS, and the
Welcome is readable only with *X*'s KeyPackage private key.

### What a malicious network member can do

- **Take KeyPackages.** Any member can take another member's one-time KeyPackages, up to 32 an
  hour per device. Invitations then use the device's last-resort KeyPackage, which has weaker
  forward secrecy until the device replaces it (M2). Only the device itself can put
  KeyPackages in its store or read how many it holds.
- **Stall external joins to an open channel.** Every network member can read a channel's join
  key, so one can fill an epoch's 16 slots for external commits with junk. Members' clients then
  move the channel on by themselves, after a minute at first and up to an hour while the
  flooding goes on. One can also make a joiner back off with a well-formed external commit
  that members reject (H2-residual). They can't touch the mailboxes of groups they're not in:
  the server takes only appends signed with keys from that group's current epoch.
- **Register a new write key**, which forces every member's client to rekey within about a
  minute. It's a nuisance, not a lockout (key squatting).
- **Spam notifications, a little.** Any member of a group can trigger wake-ups for the others'
  devices, but each member gets its own slot: a burst of 20 wake-ups per group, then a
  minute's pause that the device is told about, and extra ones can't delay or crowd out
  another member's. `/notify block <nick>` takes one member's slot away in that
  conversation.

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
  real mailboxes, and group mailboxes need the current epoch's keys anyway. The server can't
  check a rotation against the epoch keys: at the epoch of the removal, the removed member
  still holds them.

## Your devices

Each device has its own MLS leaf and signature key. Devices never share keys or MLS state.

- **Any device is you.** Each of your devices can send as you, invite, link another device, and,
  without a recovery key, remove your other devices. A stolen, unlocked device is a stolen
  identity until you remove that device from another one.
- **A device link alone adds nobody.** When a device uses your link, both devices show a
  6-digit code, and your device lets the new one in only after you type that code there. Each
  code is bound to the requesting device's key and to a value your device sends after the
  request arrives, so someone who intercepts the link can't make their device show your
  code.
- **The recovery key outranks your devices.** It is 32 characters shown once and stored nowhere.
  From it comes an X-Wing account key whose public half your devices share; on each network a
  fresh Ed25519 recovery key is sealed to it and published in the network's log as your
  binding. With gating on, a device removing another needs a permission signed by that key, so
  a thief can't lock you out. Typed on a new device with a recovery link from any member, it
  readmits your identity and removes every other device you had, in one change. Networks can't
  be matched to each other through bindings. See [Recovery key](Recovery-key).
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
- **Rollback, fully.** An older encrypted file, an older copy of the whole directory, or a
  plaintext directory left in place of an encrypted one is refused. The check for the whole
  directory relies on a record kept outside it: in the Keychain on iOS, but on desktops a file
  in your preferences folder, which someone who can write your data directory can usually
  write too.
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
  app asks keyboards not to learn from what you type, and can block screenshots (off by
  default, so people can screenshot an error; it never stopped another camera).
- The Android app lets you go without a passcode. Your data is then protected by the phone's
  screen lock only (Android's file-based encryption), and the app doesn't lock when you leave
  it. The iOS app always has a passcode.
- Invite and device links copied to the clipboard expire after two minutes.
- Photos are re-encoded before sending, which removes location and other EXIF data.

### Client hardening

All clients treat everything from the network as hostile:

- Control characters, bidirectional overrides, zero-width characters, and similar are removed
  from nicks, messages, topics, and names before display.
- Links in messages are never fetched, so no preview and no request until you choose. If a
  link's text differs from its URL, the URL is shown. On the desktop a click hands an `http`
  or `https` link to your default browser; other schemes are refused, and the app's own
  window never navigates. The phone apps show links but don't open them yet.
- Received files are never opened or run automatically. On macOS, saved files are quarantined so
  Gatekeeper checks them. Inline images are shown only if their bytes are PNG, JPEG, GIF, or
  WebP, never SVG.
- Messages over length limits are dropped: 4,096 bytes of text, 390 bytes for topics.
- The desktop app's interface runs in a web view that never sees keys or secrets; the Rust core
  holds them. The phone apps work the same way.

## Notifications

Notifications are optional. The iOS and Android apps receive them. The rainshadow server
learns nothing new from them: wake capabilities travel inside MLS, and wake-ups go to a
separate push relay.

With notifications on:

- **Members of a group** see that you have notifications on there, at which level and preview
  tier. They don't see your device token or push address. (They can tell an Android device
  from an iPhone by the size of the capability.)
- **The push relay** sees device tokens and when each is woken, and the IP address of each
  sender. From timing, it can infer which devices are woken together, which suggests who shares
  a group. The relay sends pushes in batches every few seconds, in random order, so this
  narrows to devices woken in the same batch. It sees which slot of a wake permission each wake-up uses, a number that means
  nothing outside that permission.
- **Apple** (iPhone) or **your UnifiedPush app's server** (Android: ntfy.sh unless you pick
  another, or your own) sees that your app received pushes, and when, from the relay's IP
  address. On Android the push is encrypted to your phone, so the server can't read even the
  "new activity" count. The relay sees which push server your phone uses.
- **The push relay and the rainshadow server together** could match a message at one time with
  pushes a moment later, tying a group's mailbox to device tokens, and with Apple's help, to
  Apple IDs.

If that's more than you're comfortable with, turn notifications off for a network or for the
device. See [Notifications](Notifications).

## Running a server safely

- Put the server where only the people you invite can reach it. Tailscale is the recommended
  setup; see [Run a server](Run-a-server).
- If a reverse proxy terminates TLS, turn off its access log for this site. Write paths and
  some read paths contain mailbox IDs, and an access log would pair them with client IP
  addresses (L6). A leaked ID is a read capability, not a write one: a mailbox only takes
  writes through the path that created it, and an invite mailbox's key can't be replaced by
  another network's members while it is live. Mailbox polling itself sends its IDs in request
  bodies since 0.2.44, so the paths an access log sees are writes, slot reads and key-package
  counts.
- A TLS-terminating service such as a Cloudflare tunnel sees every client's IP address and
  polling pattern, and the bearer network and invite keys on every write. It can't read
  messages or forge valid commits, but with a network's key it could append junk to that
  network's mailboxes. Tailscale Funnel passes TLS through to your own sidecar, so the edge
  sees neither IDs nor keys; prefer it when you can.
- The server limits what anyone who can reach it can consume: separate request pools for
  anonymous and keyed requests, small body caps on routes that carry only tickets and hashes,
  a cap on open connections, and idle timeouts for both HTTP versions. It has no per-IP rate
  limit of its own; a public server should still get one at the proxy or tunnel.
- The container image runs as an unprivileged user on a read-only file system with no
  capabilities.
- Don't run the [bot gateway](Bots) on the server's host unless you accept what it means: the
  gateway is a member, holds the keys to the bot's channels, and stores their decrypted
  history. Whoever controls that host then has the content of those channels, not only the
  server's metadata. The bot's mark (`(bot)` in `/whois` and join notices) is the bot's own
  claim, and its gateway polls around the clock, which also makes it stand out to the
  server.

## Known limitations

These are known, documented, and not yet fixed. IDs match the security review in
[`SPEC.md` section 14](https://github.com/vfilby/rainshadow/blob/main/SPEC.md#14-known-limitations--roadmap-security-review-phase-4).
Fixes are logged on [Security updates](Security-updates). Every row is also a GitHub issue
labelled [`known-limitation`](https://github.com/vfilby/rainshadow/issues?q=is%3Aissue+label%3Aknown-limitation),
with the proposed fix in it.

| ID | Limitation | Planned fix |
|---|---|---|
| L5 | Members compare epoch authenticators for the network group and open channels, and for secret and invite-only channels between pairs of members who already share a private conversation. A server that forks or withholds a private conversation goes unnoticed, and a secret channel is checked only between members who have a private conversation with each other. | Compare private conversations out of band (a safety-number style check). |
| M1-residual | A member who takes one of a device's KeyPackages learns the inbox it names, and so sees invitations to that device for the next couple of days. Welcomes to groups of more than a few dozen members are bigger. | Decoy Welcomes; a fresh inbox per KeyPackage. |
| M2 | Every member can take another member's one-time KeyPackages, up to 32 an hour per device, which moves invitations onto the last-resort KeyPackage and its weaker forward secrecy. | Per-member claim credentials the server can rate-limit without learning who claims. |
| H2-residual | Only holders of a group's current epoch keys can post to its mailbox, but every network member holds an open channel's join key. One can stall external joins to the channel until members' clients move it on, a minute at first and up to an hour while the flooding goes on, or make a joiner back off with a well-formed bad commit, leaving the joiner's leaf behind until its next join. Members can spam their own group. | Members confirm external joins in the new epoch; rate-limited anonymous tokens. |
| Key squatting | A removed member with a modified client can keep write access to the network's storage for up to about 7 days. They can't read anything or write to any group's mailbox. | Per-network quotas. The server can't check a rotation against epoch keys, because the removed member holds the keys of the epoch the removal is posted in. |
| L7 | Size buckets let the server tell members' commits from chat, and it sees which entries are external commits. | Pad commits and chat to shared sizes, with decoy traffic. |
| At rest | Plaintext from before encryption can survive in snapshots and backups; file sizes and counts show. Rollback checks rely on a record outside the data directory, which on desktops is a file that someone who can write the data directory can usually write too. | Pad file sizes; keep the record in the Keychain on the desktop; hardware-backed counters where available. |
| Signatures | MLS signatures, and rainshadow's own signatures outside MLS, are classical Ed25519. A quantum attacker could forge them in a live attack, not read recorded traffic. | ML-DSA-44 through ciphersuite `0x0020` of the MLS post-quantum draft, once rainshadow's crypto provider implements it, with the OpenMLS 0.10 migration or a later protocol bump. The draft has no hybrid signature. See [Post-quantum](Post-quantum). |
| Pinned dependencies | OpenMLS 0.9 pins a libcrux KEM and DRBG with known panics on malformed input, and a SQLite build with a known CVE. Clients length-check every key before libcrux sees it, and the server only ever binds client bytes as values. `cargo audit` runs in CI; `.cargo/audit.toml` lists each accepted advisory with its reason. | Move to OpenMLS 0.10 and its libcrux backend when released. 0.10 changes how the X-Wing KEM derives keys, so this is a protocol version bump with a migration, not a dependency bump. See [Post-quantum](Post-quantum). |

These are accepted: they can't be prevented, or they're how the design works. Their issues
are closed.

- **M6 ([#7](https://github.com/vfilby/rainshadow/issues/7)).** The server can infer the
  membership graph of every group from which IP addresses poll which mailboxes. Batched
  fetches link a client's mailboxes anyway. Hiding IP addresses is the hoster's choice: an
  Oblivious HTTP relay run by someone else, in front of the server.
- **Push metadata ([#15](https://github.com/vfilby/rainshadow/issues/15)).** The relay
  batches pushes, but it and Apple can still link devices woken in the same batch. Oblivious
  HTTP for wake-ups is the hoster's option. If that's too much, turn notifications off.
- **Secrets in app runtimes ([#20](https://github.com/vfilby/rainshadow/issues/20)).** While
  you type the passcode, the phone apps' text field holds it as a string the app can't wipe.
  Everything after the field is wiped.
- **Any device is you ([#24](https://github.com/vfilby/rainshadow/issues/24)).** A stolen
  unlocked device holds your keys: it reads and sends as you until you remove it. With a
  recovery key and gating on, it can't remove your other devices, and the key takes the
  identity back. Encryption at rest covers a locked device.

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
