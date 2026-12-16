# Cryptography

This page describes every cryptographic mechanism in rainshadow: the algorithms, how keys are
derived and rotated, and what each layer protects. It's written for security reviewers and for
anyone who wants to know exactly what happens to their messages.

For what these mechanisms do and don't protect against, see the
[Security deep dive](Security-deep-dive). For byte-level formats, see
[`SPEC.md`](https://github.com/vfilby/rainshadow/blob/main/SPEC.md). Where this page, the spec,
and the code disagree, the code in
[`crates/rainshadow-proto`](https://github.com/vfilby/rainshadow/tree/main/crates/rainshadow-proto)
is authoritative.

**Note:** rainshadow is a prototype. Its cryptography hasn't had an external audit.

## Algorithms at a glance

| Purpose | Algorithm | Implementation |
|---|---|---|
| Group messaging and key agreement | MLS ([RFC 9420](https://www.rfc-editor.org/rfc/rfc9420)), ciphersuite `MLS_256_XWING_CHACHA20POLY1305_SHA256_Ed25519` (`0x004D`) | OpenMLS 0.9 with the libcrux provider |
| Key encapsulation inside MLS | X-Wing: X25519 combined with ML-KEM-768 | libcrux |
| Signatures inside MLS | Ed25519 | libcrux |
| Outer envelope on every server object | XChaCha20-Poly1305 | RustCrypto `chacha20poly1305` |
| Mailbox and key derivation | HKDF-SHA256, the MLS exporter | RustCrypto `hkdf`, `sha2` |
| Server write authorization | 32-byte bearer keys; the server stores SHA-256 hashes | RustCrypto `sha2` |
| Shared files | A random 32-byte key per file, chunks sealed like any server object, SHA-256 of the whole file | RustCrypto |
| Push notifications | HPKE ([RFC 9180](https://www.rfc-editor.org/rfc/rfc9180)) base mode, KEM X-Wing (`0x647a`), HKDF-SHA256, ChaCha20-Poly1305 | `hpke-rs` with libcrux |
| Encryption at rest | Argon2id, XChaCha20-Poly1305, HKDF-SHA256, AES-256 (file names only) | RustCrypto `argon2`, `chacha20poly1305`, `aes` |
| Transport | TLS 1.3 only; key exchange prefers X25519MLKEM768, then X25519, then P-256 | rustls with aws-lc-rs |

All randomness comes from the operating system's random number generator.

## Design goals

The protocol is built around five properties that later changes aren't allowed to weaken:

1. **End-to-end encryption, always.** Every message, membership change, nick, channel name, and
   topic is inside MLS, the outer envelope, or both. There's no unencrypted mode.
1. **No user identifiers on the server.** The server sees random-looking 32-byte mailbox IDs,
   sealed blobs of bucketed sizes, which appends are external commits, and timing. It never
   sees nicks, names,
   member lists, MLS group IDs, or epochs.
1. **Post-quantum confidentiality.** Key agreement uses a hybrid of a classical and a
   post-quantum algorithm, so recorded traffic stays confidential even if one of them breaks.
1. **Forward secrecy and post-compromise security** from MLS. Keys change with every epoch, and
   server addresses change with them.
1. **An untrusted server and untrusted members.** Clients check every authorization rule
   themselves before they accept a change, and never send a change that other honest clients
   would reject.

## Two layers of encryption

Everything a client stores on a server goes through two layers:

```
 ┌─────────────────────────────── outer envelope ───────────────────────────────┐
 │ 0x00 │ nonce (24) │ XChaCha20-Poly1305( seal key, AAD = label ‖ mailbox ID ) │
 │      │            │   ┌───────────────────── inner payload ─────────────────┐│
 │      │            │   │ MLS message: PrivateMessage, commit, Welcome,       ││
 │      │            │   │ KeyPackage, GroupInfo  …  plus zero padding         ││
 │      │            │   └─────────────────────────────────────────────────────┘│
 └──────────────────────────────────────────────────────────────────────────────┘
```

- **The inner layer is MLS.** It provides the end-to-end guarantees: only current members of a
  group can read its messages, every message is authenticated to a member's signature key, and
  keys move forward with every membership change.
- **The outer layer is the seal.** MLS leaves some things readable on the wire: a
  `PrivateMessage` header carries the group ID and epoch in the clear, and KeyPackages,
  Welcomes, GroupInfo, and external commits aren't encrypted to a group at all. Several of these
  contain member credentials and signature keys. The seal hides all of it, and pads the result
  so the server sees only a size bucket.

The seal key comes from the same secret as the mailbox address, so anyone who can find a
mailbox can also open what's in it, and nobody else can. For group mailboxes, that secret is
the MLS epoch, so the seal adds no new holders of plaintext: only the group's members can
derive it.

## MLS configuration

Each of these is its own MLS group:

| Group | Members | Purpose |
|---|---|---|
| Network | Every device of every member | Nicks, ops, the channel directory, and the secrets described in [Network secrets and write keys](#network-secrets-and-write-keys) |
| Channel | Devices of the channel's members | Channel messages |
| Direct message (query) | Devices of exactly two members | Direct messages |
| Devices group | Only one member's devices | Read positions, device names, and history for new devices |

Every group uses the same configuration:

- Ciphersuite `0x004D`, `MLS_256_XWING_CHACHA20POLY1305_SHA256_Ed25519`. Clients refuse a
  Welcome, GroupInfo, or KeyPackage that uses any other ciphersuite.
- `PURE_CIPHERTEXT` wire format policy: member commits and application messages are always
  `PrivateMessage`. External commits are necessarily `PublicMessage`; the outer seal hides them.
- The ratchet tree travels inside Welcomes and GroupInfo. The server never stores a tree.
- `max_past_epochs` is 3, so a message from a recent previous epoch still decrypts.
- Clients reject Update, PSK, ReInit, GroupContextExtensions, and custom proposals in every
  group. Rejecting GroupContextExtensions proposals is what makes a group's label permanent (see
  [Group labels](#group-labels)).

### Post-quantum status

X-Wing combines X25519 and ML-KEM-768. An attacker has to break both to recover an HPKE
secret, so MLS key agreement resists an adversary who records traffic now and has a quantum
computer later.

Signatures are still Ed25519 only. A future quantum computer could forge signatures, but only
for live attacks at that time. It couldn't use them to decrypt recorded traffic. The MLS
post-quantum draft offers pure ML-DSA-44 for this, not a hybrid, and the libcrux provider
rainshadow uses doesn't implement it yet.

TLS uses the X25519MLKEM768 hybrid when the server supports it, so the transport layer has the
same property.

The [Post-quantum](Post-quantum) page lists every classical primitive that remains, what's
being done about each, and what the OpenMLS 0.10 upgrade changes.

### Group labels

Every channel, direct message, and devices group carries a GroupContext extension of type
`0xF2C5` that says what the group is:

```
GroupLabel = Channel { name, closed } | Query | Devices
```

Because the label is part of the GroupContext, it's bound into the MLS key schedule. Every
member agrees on it, and it can't change after the group is created. A Welcome encrypts the
GroupContext to the invitee's KeyPackage, so the label is visible only to the invitee and to
existing members. A network member who isn't invited can't learn a secret channel's name, or
even whether a Welcome was for a channel or a direct message.

## Identities and fingerprints

- **Member ID.** 16 random bytes, generated fresh for each person on each network. It's the MLS
  `BasicCredential` identity of every device that person uses on that network. Nothing links
  your member IDs across networks.
- **Signature key.** Ed25519, generated fresh for each device on each network. A device uses the
  same key in the network group and in every channel and direct message on that network.
- **Device fingerprint.** `SHA-256("rainshadow/v1/fp" ‖ signature public key)`, truncated to
  16 bytes and shown as groups of hex.
- **Identity fingerprint.** For a member with one device, the device fingerprint. For a member
  with several devices, a fingerprint over all their device keys, sorted. It changes when they
  add or remove a device, which is why clients reset compared marks when it changes.

### Identity binding

`BasicCredential` identities are self-asserted, so a member ID means nothing by itself. The
**network group is the root of identity**: a member ID is bound to the signature keys of that
member's leaves in the current network group. Only ops can add a new member ID, and only the
member's own devices can add another leaf with the same member ID.

Every channel and direct-message check uses this binding. A client accepts a leaf in a channel
or direct message only if its member ID belongs to a current network member and its signature
key is one of that member's device keys. The checks run on Welcomes (the sender and every leaf
of the offered group), on claimed KeyPackages, on GroupInfo before an external join, on every
commit, and on every application message. A message from an unbound leaf is dropped.

## Key hierarchy

Every server address and seal key comes from one of a few roots. MLS supplies the roots that
change; random secrets supply the rest.

```
MLS epoch of any group
  └─ export_secret("rainshadow/v1/epoch") = E
       ├─ HKDF-Expand(E, "rainshadow/v4/sign/member")   → member key seed (Ed25519)
       ├─ HKDF-Expand(E, "rainshadow/v4/sign/join")     → join key seed (Ed25519)
       │    └─ SHA-256("rainshadow/v4/mailbox/epoch" ‖ member public key ‖ join public key)
       │                                                → epoch mailbox ID
       └─ HKDF-Expand(E, "rainshadow/v1/seal/msg")      → epoch seal key

MLS epoch of the network group that starts a generation
  └─ export_secret("rainshadow/v3/rotate") = R
       ├─ HKDF-Expand(R, "rainshadow/v3/network-secret") → network secret
       │    └─ static PRK = HKDF-Extract("rainshadow/v1/static", network secret)
       │         ├─ "rainshadow/v3/mailbox|seal/kp-device" ‖ member ‖ fp   → KeyPackage store tag and seal key
       │         │    └─ SHA-256("rainshadow/v5/mailbox/kp" ‖ device key ‖ tag) → device KeyPackage store
       │         ├─ "rainshadow/v5/kp-claim" ‖ store ID                    → claim token
       │         ├─ "rainshadow/v1/mailbox|seal/welcome" ‖ member ID       → Welcome inbox before 0.2.94
       │         ├─ "rainshadow/v1/mailbox|seal/kp" ‖ member ID            → KeyPackage store before 0.2.94
       │         └─ "rainshadow/v3/join-secret" ‖ channel group ID         → channel join secret
       │              └─ "rainshadow/v1/mailbox|seal/join"                 → open-channel join slot
       └─ HKDF-Expand(R, "rainshadow/v3/write-key")     → network write key

Invite secret (random, in the invite link)
  ├─ "rainshadow/v1/mailbox|seal/invite"   → invite mailbox
  └─ "rainshadow/v3/invite-key"            → invite key (server authorization)

File secret (random, inside an MLS message)
  └─ "rainshadow/v1/mailbox|seal/file" ‖ u32be(chunk index) → chunk slot and seal key
```

All derivations are HKDF-SHA256 with 32-byte outputs. MLS exporter outputs are used directly
as the HKDF pseudorandom key. Random static secrets first go through HKDF-Extract with the salt
`rainshadow/v1/static`. Every label is versioned and unique, so no two derivations can produce
the same value.

## Mailboxes and server scoping

Every object on the server has a 32-byte address. Clients work with **inner IDs**, the values
derived in the key hierarchy. The server stores objects under **outer IDs**:

```
outer ID = SHA-256("rainshadow/v3/scoped" ‖ server network ID (16) ‖ inner ID (32))
```

- To write, a client sends the server network ID and the inner ID, with the network's write key.
  The server computes the outer ID, stores the object under it, and forgets both inputs.
- To read, a client asks for the outer ID. Reads aren't authenticated: knowing the outer ID is
  the read capability, and computing it requires the inner ID, which requires the secret it's
  derived from.
- Invite mailboxes are stored under their inner ID, because a joiner isn't in any network yet.

As a result, the server's database doesn't record which objects belong to which network, and a
write key for one network can't produce or touch another network's objects.

The server has three kinds of object, in separate namespaces: append logs (epoch mailboxes,
Welcome inboxes, invite mailboxes), overwritable slots (join slots, file chunks), and KeyPackage
stores, where claiming a KeyPackage removes it.

**Epoch mailboxes are signed.** An epoch mailbox's ID is a hash of the epoch's two public keys,
so the server can check who writes there without learning anything about the group. Members
sign everything they post with the member key, which only that epoch's members can derive. An
external joiner signs its commit with the join key, which an open channel publishes in its join
slot for network members. The server stores an append only if it's signed by one of the two
keys, and doesn't store the same signed payload twice. So someone with the network's write key
but not the epoch, such as an ex-member, a network member outside the group, or a proxy that
saw a write, can't post there.

## The outer envelope

```
sealed = 0x01 ‖ nonce (24) ‖ XChaCha20-Poly1305(seal key, nonce, aad, padded)
aad    = "rainshadow/v1/seal" ‖ 0x01 ‖ inner mailbox ID (32)
padded = u32be(length of inner) ‖ inner ‖ zero padding to the bucket size
inner  = postcard(Payload)
```

- **Nonces** are 24 random bytes. XChaCha20's extended nonce makes random nonces safe for any
  realistic number of messages under one key.
- **The AAD binds the blob to its mailbox and its version byte**, so the server can't move
  ciphertext from one mailbox to another, or relabel its version, without the client
  noticing. Clients still read version 0 envelopes (first byte `0x00`, no version byte in
  the AAD), which older releases wrote.
- **Padding buckets** are 512 bytes, 2 KiB, 8 KiB, 16 KiB, 32 KiB, 64 KiB, and 256 KiB, then
  multiples of 256 KiB. A sealed object is at most 1 MiB.

## Network secrets and write keys

A network's **generation** is a numbered pair of 32-byte secrets:

- The **network secret** is the root for KeyPackage stores (with each device's key) and
  open-channel join slots.
- The **write key** authorizes writes to the network's scope on the server.

Generation 0 is derived when the network is created. A new generation starts with every network
commit that removes someone (a kick, a member leaving, or a device being removed) and with every
**rekey**, a network commit that has an update path and no proposals. Each member derives the
new pair from the rotation root `R` of the epoch that commit creates.

**The derivation is the distribution.** Nothing is sent. Every remaining member derives the same
values when they merge the commit, and the removed member, who isn't in the new epoch, can't. A
client stores each generation's values when it merges the commit, because the exporter of a past
epoch is gone once later commits arrive.

After a removal, the removed member can no longer compute any new KeyPackage store or join slot
address, or claim a KeyPackage that names a new Welcome inbox, so they can't watch invitations
or open-channel GroupInfo.

### Write key rotation on the server

The server can't check MLS, so it can't tell an honest rotation from a member registering a key
of their own. The rules choose availability over a perfect cut-off:

1. Every member that merges a rotating commit calls `POST /v2/n/{net}/key` with the previous
   key, registering the hash of the new one. Repeats are harmless.
1. The first time a key gets a successor, the server starts a 300-second grace period for writes
   already in flight. After that, the old key can't write.
1. For 7 days after the grace period, the old key can still register a successor. This **rekey
   window** lets members who were offline catch up, and means no single member can lock the
   others out by registering first.
1. Clients check their key's status every 30 seconds. If their key is expiring and they know of
   no newer generation, they wait a random 0 to 10 seconds and commit a rekey.

The server stores only `SHA-256("rainshadow/v3/key-hash" ‖ key)`, never a key. Keys travel in
an `Authorization: Bearer` header over TLS.

### Network creation tickets

The server owner mints a single-use **creation ticket**, delivered as a creation link. The
server stores only the ticket's SHA-256 hash and the time it was minted. Redeeming it registers
the founder's write-key hash and returns a fresh random 16-byte server network ID. The server
records neither who the ticket was given to nor who redeemed it. The server network ID is not
the MLS group ID, which the server never sees.

## Joining a network

An invite link looks like this:

```
rainshadow://<host[:port]>/join?v=3&tls=1&s=<invite secret>&fp=<op fingerprint>
```

The link carries no server credential. It works as follows:

1. The op generates a random invite secret and derives the invite mailbox and the **invite key**
   from it. The op registers the invite key's hash for that one mailbox, authorized by the
   network write key, valid for 7 days.
1. The joiner creates a new member ID, signature key, and a **last-resort** KeyPackage, then
   posts a join request to the invite mailbox using the invite key. Because the KeyPackage is
   last-resort, a forged Welcome can't use it up.
1. The op's client, while online, validates the KeyPackage, commits an Add to the network group,
   sends a state snapshot as the first application message of the new epoch, and posts the
   Welcome to the invite mailbox. It then revokes the invite key, so the link stops working.
1. The joiner accepts the Welcome only if the fingerprint of its sender's signature key equals
   the `fp` in the link and the group uses ciphersuite `0x004D`. Anyone holding the link can
   post a fake Welcome, so the joiner ignores mismatches and keeps waiting. It then accepts a
   state snapshot only from that same member.

The `fp` in the link pins the joiner to the op who made it. If you receive an invite link over a
channel you trust, a server or another member can't substitute their own network. The app
shows the inviter's fingerprint so you can compare it out of band. See
[Verify identities](Verify-identities).

A **device link** uses the same mechanism with a 30-minute lifetime. The new device accepts the
Welcome only if the sender's fingerprint matches the link and the sender's member ID matches
the member ID in the link.

## Channels and direct messages

- **Open channels.** The creator derives the channel's join secret from the network secret and
  the channel's group ID, and publishes the current GroupInfo to the join slot. Any network
  member can join with an MLS external commit. Before joining, a client checks that the
  GroupInfo's group ID matches the channel directory, the ciphersuite is `0x004D`, the label says
  it's an open channel, and every leaf is bound. Because the join secret comes from the network
  secret, a network removal moves every join slot too.
- **Secret channels.** No join slot, no join secret, and no GroupInfo is ever published. Members
  add people by claiming one of their KeyPackages, committing an Add, and posting the Welcome
  to the inbox that KeyPackage names.
- **Direct messages.** A two-member group with the `Query` label. A Welcome for one is accepted
  only if its leaves belong to exactly the two members and all are bound.

A secret channel is displayed with a tag derived from its group ID:

```
tag = lowercase base32(SHA-256("rainshadow/v2/chan-tag" ‖ group ID))
shown as  #name~<first 6 characters of tag>
```

Every member computes the same tag, and the tag doesn't depend on which other channels you're
in, so a screenshot or a mention never reveals that you have another channel with the same
name.

## Commit ordering

The server can't tell a real commit from junk, and doesn't know which entries are commits at
all: members sign commits and messages with the same key, and nothing flags them. Clients read
the MLS content type inside each envelope. Every client applies the **lowest numbered commit
that passes validation** and skips the rest, so every honest client converges on the same
commit, and a junk commit costs a validation and nothing more. The server caps only external
commits, at 16 per epoch mailbox, since every network member can sign those.

Before a client sends a commit, it checks the commit against the same rules other clients will
apply. A commit that honest peers would reject would fork the sender off the group, so it's
never sent.

## Authorization rules

Clients enforce every rule before merging a commit. The rules are pure functions in
[`policy.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-core/src/policy.rs),
and their inputs (ops, the channel directory, the network's leaves) come from the shared logs,
so honest clients agree.

| Change | Network group | Channel | Direct message |
|---|---|---|---|
| Add a new member | Ops only | The added leaf must be bound | Only in the creating commit |
| Add another device of an existing member | Only that member's own devices | The added leaf must be bound | Only the member's own devices |
| Remove someone else | Ops only | Network ops, or the creator of an open channel; anyone, if the leaf is no longer bound | Anyone, if the leaf is no longer bound |
| Remove yourself or your own device | Allowed | Allowed | Allowed |
| External commit | Never | The joiner must be bound; only ExternalInit and its own resync Remove | Never |
| Update path | Must keep the committer's credential and signature key | Same | Same |
| Update, PSK, ReInit, GroupContextExtensions, custom proposals | Rejected | Rejected | Rejected |

In every group, no signature key may appear on two leaves.

Op and channel-creator rights belong to current network members. The op list is pruned on every
network commit and when a snapshot is applied, and a channel's creator keeps kick rights only
while they're on the network, so a kicked op or creator loses them with the removal commit, not
when the cascade reaches each channel.

Every encryption key in a ratchet tree, KeyPackage, Welcome, or GroupInfo, and a GroupInfo's external init key, must be a 1216-byte
X-Wing key. Clients check this before the key reaches the KEM library, because the libcrux
version that OpenMLS 0.9 pins panics on a shorter key (RUSTSEC-2026-0331) and OpenMLS doesn't
check lengths itself. A KeyPackage, commit, Welcome, or GroupInfo that fails the check is
rejected.

A message from a past epoch (`max_past_epochs`) is accepted only if its signer, which OpenMLS
verifies against the leaf of that epoch, is still the member at that leaf. Otherwise it's
dropped, so a late message from a removed member is never shown as coming from whoever took
over the leaf.

When someone is removed from the network, the remaining members remove their leaves from every
channel and direct message. This **cascade** is allowed for anyone, because whether a leaf is
still bound is a fact every member can check. To avoid every member committing at once, each
waits `10 s + 5 s × rank` and commits only if the leaf is still there.

## Message IDs

```
message ID = SHA-256("rainshadow/v1/msgid" ‖ 0x00 ‖ u16be(len group ID) ‖ group ID ‖ sender member ID ‖ application message bytes)
```

Replies, edits, and reactions refer to messages by this ID. An edit is accepted only from the
original sender.

## Shared files

1. The sender draws a random 32-byte secret for the file.
1. The file is split into chunks of 768 KiB minus 64 bytes. Chunk *i* is sealed and stored at a
   slot derived from the secret with the info `rainshadow/v1/mailbox/file` or
   `rainshadow/v1/seal/file`, followed by `u32be(i)`. Every full chunk pads to exactly 768 KiB,
   so full chunks all look the same.
1. The sender then posts an MLS message with the file's name, type, size, secret, SHA-256, and
   caption. That message is the only place the secret exists.
1. A recipient checks that every chunk opens with its key and has the expected length, and that
   the reassembled file matches the SHA-256.

Only members of the group that received the message can find or read the file. Chunks are
written with the network write key like any other network object, so a removed member can't
upload any more.

## Notifications

Notifications use a separate, blind **push relay** (`rainshadow-push`). The rainshadow server
isn't involved. The relay has X-Wing key pairs, and the app is built with the relay's URL and
public key.

1. **Wake capability.** A device that wants notifications publishes a `WakeCap` in each group as
   an MLS application message. The cap is HPKE-sealed to the relay's key (info
   `rainshadow/v1/wake-cap`) and contains a random 16-byte cap ID, the device's APNs token, and
   an expiry of at most 7 days. Only the relay can open it, and group members can't see the
   token.
1. **Unlinkability.** Every publication uses a new cap ID, a new HPKE encapsulation, and a new
   notify key, so nothing in two caps from the same device matches, within a group or across
   networks.
1. **Waking.** After sending a message, a sender's client posts the recipient's cap to the relay
   after a random 0 to 3 second delay. Clients only post to relays on their own allowlist, so a
   member can't point everyone's clients at a server they control.
1. **Previews.** If the recipient chose a richer notification, the cap also carries an X-Wing
   **notify public key**. The sender HPKE-seals a preview to it (info `rainshadow/v1/preview`),
   padded to a multiple of 64 bytes. The relay forwards the sealed preview in the push. Only the
   recipient's notification extension, which holds the notify private key, can open it.

The relay answers `202` to every well-formed request whether the cap is valid or not, rate-limits
per sender slot, per cap and per device token (a burst of 20 wake-ups per sender and
conversation, then a minute's pause), and logs nothing about tokens, caps, IP addresses, or
timing. Because anyone with the relay's public key can mint a cap, the relay bounds what a
cap can claim: an expiry at most 7 days plus one day of clock skew in the future, at most 64
caps folded into one pending push per device, and at most 4096 preview pushes waiting to
leave at once. Clients accept a relay URL only as a bare `https`
authority, `https://host[:port]` with no path.

Previews are signed by the sender's device, with its MLS signature key. The iOS app keeps,
for each conversation that can wake it, the member devices and their names, and the
notification extension shows a preview only if one of them signed it, using the app's own
names. An unsigned or forged preview shows "New activity".

## Encryption at rest

New data directories are encrypted by default. The format is in
[`SPEC.md` section 9.1](https://github.com/vfilby/rainshadow/blob/main/SPEC.md#91-encryption-at-rest).

- **Data key.** 32 random bytes, created when encryption is turned on, never written to disk
  unwrapped, and zeroed in memory when dropped. HKDF-SHA256 (extract with an empty salt, then
  expand) derives a file key, a history-name key, and a public key ID from it.
- **Private files** (MLS state, client state, history, shared-file copies) are each stored as:

  ```
  "RSAR" ‖ 0x02 ‖ counter (8) ‖ nonce (24) ‖ XChaCha20-Poly1305 ciphertext and tag
  AAD = "rainshadow/v1/at-rest/file\0" ‖ header (37 bytes) ‖ relative path
  ```

  The path in the AAD stops an attacker from swapping one encrypted file for another. The
  counter stops them from putting back an older version: `counters.json`, encrypted too, keeps
  the latest counter of each file, and the highest counter is also kept outside the directory
  (the iOS Keychain; a file in the preferences folder on desktops; beside the data directory
  on Android), so an older copy of the whole directory is refused as well. So is a plaintext
  directory with data where an encrypted one was. Files from before counters (version `0x01`,
  no counter) are rewritten on the first start. Whether
  a directory is encrypted is decided by its vault and its own state files, never by the bytes
  of a cached shared file: those come from a peer, so `files/` is never sniffed for the `RSAR`
  magic. A plaintext `local.json` found inside an encrypted directory is replaced by an
  encrypted one at the next save.
- **History file names** are encrypted with AES-256 as a single block, so a buffer keeps a
  stable file name without revealing which channel it belongs to.
- **The vault** (`vault.json`) holds one or more wrappings of the data key, each with
  XChaCha20-Poly1305:
  - **Passcode.** The wrapping key is Argon2id v1.3 with 64 MiB of memory, 3 passes, and 1 lane
    (based on RFC 9106's second recommended setting). Parameters are stored per wrapping so
    they can be raised later, and are bounds-checked before anything is allocated. Passcodes
    are at least 8 characters.
  - **Touch ID, Face ID, or fingerprint.** A random wrapping key held by the platform: the macOS
    data-protection Keychain or the iOS Keychain with `BiometryCurrentSet` and
    `WhenPasscodeSetThisDeviceOnly`, or an Android Keystore key that needs a strong biometric
    for every use. Enrolling a new fingerprint or face invalidates it. The passcode wrapping
    always remains as a fallback.

Changing the passcode or adding biometrics rewraps the data key without rewriting any file.
There's no recovery: if you forget the passcode and lose biometric access, the data is gone.

Encryption and decryption of an existing directory use a crash-safe migration with a single
commit point, so an interrupted run either finishes or leaves the old files intact.

## Transport security

- Clients connect to servers only over HTTPS. Plain HTTP is allowed only to loopback addresses,
  or on a LAN when `RAINSHADOW_ALLOW_INSECURE_HTTP=1` is set for a demo.
- TLS 1.3 only, through rustls with the aws-lc-rs provider. Key exchange prefers the hybrid
  X25519MLKEM768, then X25519, then P-256. Certificates are checked against Mozilla's root
  store. The push relay reaches APNs with the same settings.
- Clients don't follow redirects: a link names its server, and a redirect could only lead
  somewhere else or down to HTTP.

The transport protects metadata from network observers. It isn't relied on for message
confidentiality, which MLS and the seal provide even if TLS is terminated by a proxy.

## Domain separation labels

Every hash, HKDF, HPKE, and AEAD use has its own label. The version in a label records when it
was introduced, not the current protocol version.

| Label | Used for |
|---|---|
| `rainshadow/v1/epoch` | MLS exporter: the epoch root `E` |
| `rainshadow/v3/rotate` | MLS exporter: the generation root `R` |
| `rainshadow/v1/static` | HKDF-Extract salt for random static secrets |
| `rainshadow/v1/mailbox/msg` | Epoch mailbox before 0.2.84 (read once after an upgrade) |
| `rainshadow/v1/seal/msg` | Epoch seal key |
| `rainshadow/v4/sign/member`, `rainshadow/v4/sign/join` | Epoch signing key seeds |
| `rainshadow/v4/mailbox/epoch` | Epoch mailbox ID, from the two public keys |
| `rainshadow/v4/append` | What an epoch mailbox append signature covers |
| `rainshadow/v1/mailbox/join`, `…/seal/join` | Open-channel join slot |
| `rainshadow/v1/mailbox/invite`, `…/seal/invite` | Invite mailbox |
| `rainshadow/v1/mailbox/kp`, `…/seal/kp` | Member KeyPackage store before 0.2.94 |
| `rainshadow/v3/mailbox/kp-device`, `…/seal/kp-device` | Device KeyPackage store before 0.2.94; now its tag and seal key |
| `rainshadow/v5/mailbox/kp` | Device KeyPackage store ID, from the device key and the tag |
| `rainshadow/v5/kp-deposit`, `rainshadow/v5/kp-count` | What a store's owner signs |
| `rainshadow/v5/kp-claim`, `rainshadow/v5/claim-hash/kp` | Claim token, and the hash the server keeps |
| `rainshadow/v5/mailbox/inbox`, `…/seal/inbox` | Welcome inbox, from an inbox secret a KeyPackage names |
| `rainshadow/v1/mailbox/welcome`, `…/seal/welcome` | Welcome inbox before 0.2.94 |
| `rainshadow/v1/mailbox/file`, `…/seal/file` | File chunks |
| `rainshadow/v3/network-secret`, `rainshadow/v3/write-key` | Generation secrets |
| `rainshadow/v3/join-secret` | Channel join secret |
| `rainshadow/v3/invite-key` | Invite key |
| `rainshadow/v3/scoped` | Outer IDs on the server |
| `rainshadow/v3/key-hash` | Key hashes stored by the server |
| `rainshadow/v1/seal` | Outer envelope AAD |
| `rainshadow/v1/msgid` | Message IDs |
| `rainshadow/v1/fp` | Fingerprints |
| `rainshadow/v2/chan-tag` | Secret channel tags |
| `rainshadow/v1/wake-cap`, `rainshadow/v1/preview` | HPKE info for wake caps and previews |
| `rainshadow/v1/at-rest/file`, `…/at-rest/wrap`, `…/history-name`, `…/key-id` | Encryption at rest |
| `rainshadow/v1/file-cache` | Names of local copies of shared files |

## Further reading

- [Security deep dive](Security-deep-dive): threat model, what each party learns, and known
  limitations.
- [Post-quantum](Post-quantum): what resists a quantum computer today and what's still to do.
- [`SPEC.md`](https://github.com/vfilby/rainshadow/blob/main/SPEC.md): the full protocol.
- [`crates/rainshadow-proto/src/kdf.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-proto/src/kdf.rs)
  and [`seal.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-proto/src/seal.rs):
  the derivations and envelope in code.
