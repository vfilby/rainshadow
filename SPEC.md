# rainshadow: POC specification (client protocol v3)

rainshadow is an end-to-end encrypted, metadata-minimizing chat system with IRC-style naming and
a weechat-style terminal client. A rain shadow is the dry lee side of a mountain range; the range is the project mark.

This document is the contract between the three POC builders (server, core, TUI). Byte-level
formats are implemented once in `crates/rainshadow-proto`, and **the code in that crate is
normative** where it and this text disagree.

**v1** (phase 4, security hardening) changed the wire format: every label is `rainshadow/v1/…`,
the API lives under `/v1`, invite links carry `v=1`, `ChannelAnnouncement` gained `group_id`,
and a mailbox keeps several commits (first *valid* one wins). v0 state and links don't work
with v1. The client-side checks are in §3.1 and §8.4a; what is still open is in §14.

**v2** (closed channels, review M1) is a client-to-client change only. What a channel or
query group *is* (name, open/closed, query) moved out of the Welcome envelope into MLS, as
the **group label** GroupContext extension (§8.2); `Payload::GroupWelcome` lost its `kind`.
Invite links carry `v=2` and `state.json` records `"protocol": 2`
(`rainshadow_proto::CLIENT_PROTOCOL`); a v1 link or a v1 data dir holding networks is
refused with an error that says so, instead of half-working. Unchanged, because nothing they
cover changed: the server and its `/v1` API (it never sees the difference), and the
`rainshadow/v1/…` derivation labels (§4, §5). "Invite-only (`+i`)" channels are now called
**closed** channels; `/join #x +i` still works.

**Later v2 additions** (no version bump): managing listed channels (§8.1a) added two network
app messages, `ChannelUpdate` and `ChannelMetaSnapshot`, appended to `AppBody` so every
existing variant keeps its postcard index. Clients from before them can't decode them and skip
them (§8.5): they keep showing a renamed channel under its old name and can't `/join` it,
keep republishing JoinInfo for invite-only channels (so the mode isn't enforced while such a
client is in the channel), and show no groups. Update every client of a network before using
these.
**Channel identity** (no wire or protocol change): a channel is its MLS group. Clients key
channels by group ID (buffers, history files, the outbox), any number of channels may share a
name, and secret channels always show a tag derived from the group ID, `#name~k3f9qa` (§8.2a).
Data dirs keyed by name are migrated when opened (§9).

**v3** (per-network write keys; review M2, M5) replaces the single server-wide write token,
which every member and ex-member of every network held, with access scoped to one network:
* **Networks are admitted by the server owner** with single-use **creation tickets**
  (`rainshadow-server ticket`), handed out as a creation link (§7.1). Nothing else needs the
  owner: there is no server-side membership, moderation or deletion.
* **Writes need the network's write key** and land in mailboxes **scoped to that network**:
  the server stores `H(server network ID ‖ inner ID)` and forgets both inputs (§6). A key for
  one network can't touch another network's objects, and the stored data doesn't say which
  objects belong together.
* **Removal rotates everything an ex-member could still use** (§7.4): the network secret
  (Welcome inboxes, KP stores, open-channel join slots) and the write key, both derived from
  the new MLS epoch, so remaining members get them without any message and the removed
  member never does; and the removed member is cascaded out of every channel and query.
  `/network kick` removes someone from the whole network (§7.5).
* Invite links carry no token (`v=3`): a single-use **invite key** derived from the link's
  secret is good for the invite mailbox only, and the network key arrives inside MLS (§7.2).
The server API moved to `/v2` (the old one is gone), and v2 data dirs holding networks are
refused like v1 ones (§9). Dev mode in both clients shows the IDs this involves (§10.1).

**Notifications** (no protocol bump; §8.9): a device can ask the other members of each group
to wake it through a push relay (`rainshadow-push`). The cap travels in a new app message,
`WakeCap`, appended to `AppBody`; older clients skip it and simply don't wake anyone. The
rainshadow server and its API are unchanged and learn nothing new.

**Several devices per person** (no protocol bump; §3.2, §8.10): a member is one identity (one
member ID, one nick) with one MLS leaf per device. A device link (`/device link` on a device
that is on the network, `/device add` on the new one, then `/device confirm <code>` on the
first with the code the new one shows) adds a leaf under the same member ID;
the member's devices then bring each other into every channel and query, and share read
positions, thread marks and history through a **devices group** of their own. Clients from
before this would reject a second leaf with an existing member ID and fork off the network,
so every client announces `MultiDevice` in the network group and a device can only be linked
once every member has. Nothing to migrate: an existing member is one device. The server and
its API are unchanged.

**The invite-only lock** (no protocol bump; §8.1a): an invite-only channel's group carries a
GroupContext extension, `0xF2C7`, that makes every member reject external commits, so a
GroupInfo republished by a member that hadn't seen the mode change can't be used to self-join.
Current clients advertise the type in every leaf they make, refresh their own leaves in
invite-only channels, and empty and refill their KeyPackage stores once. MLS lets a group
carry the extension only while every leaf supports it, so a client from before it is never in
a locked channel and never has to judge a lock commit. Until every member of a channel is on
a current client, that channel is invite-only by the directory alone, as before, and a client
from before the lock can't be invited to a locked channel until it updates.

**Signed epoch mailboxes** (server API v3, no client protocol bump; §4, §6.2, §8.4): every
epoch has a member key that only its members can derive and a join key that an open channel
publishes for joiners. The epoch mailbox's ID is a hash of both public keys, and the server
takes an append there only with a signature by one of them, so nobody without the epoch's keys
can post junk commits. The server no longer flags commits; only external commits (signed with
the join key) are capped. Clients and the server update together: a client refuses a server
with another API version, and the server refuses the old commit flag. Existing data dirs load:
each group's current mailbox moves to its new ID, and the old one is read once (§6.7).

**Owner-bound KeyPackage stores** (server API v4, no client protocol bump; §4, §6.2, §13.1):
a device's KeyPackage store is bound to its key in the network, so only it deposits and reads
the count, and claims need a token derived from the network secret. A store keeps a
last-resort KeyPackage, so draining it doesn't stop invitations. Each KeyPackage names the
Welcome inbox its Welcome goes to, which only its claimer learns, and Welcomes are padded to
at least 64 KiB. Clients and the server update together; existing data dirs fill their new
store and read the old inbox for 30 more days (§6.7).

---

## 0. Properties (do not trade these away)

1. **E2EE always.** Every message, membership change, nick, channel name and topic is inside MLS
   and/or the outer seal. No unencrypted mode.
2. **No user IDs on the server.** The server sees only random-looking 32-byte mailbox IDs,
   sealed blobs of bucketed size, which epoch-mailbox appends are external commits, and
   timing. It never learns nicks, network or
   channel names, member lists, group IDs, epochs or who-talks-to-whom beyond what IP/timing
   leak (out of scope for the POC; see §12). Since v3 it does learn, *while handling a
   write*, which opaque network the write belongs to (§6.3); it doesn't store that.
3. **Post-quantum confidentiality.** MLS ciphersuite `MLS_256_XWING_CHACHA20POLY1305_SHA256_Ed25519`
   (0x004D; X25519 + ML-KEM-768 hybrid KEM). Signatures stay Ed25519 (classical) for now;
   the wiki's Post-quantum page tracks what remains classical and why.
4. **FS + PCS** from MLS. Epoch secrets rotate on every commit; mailboxes rotate with them.
5. **Untrusted server, untrusted members.** Clients enforce all authorization (identity
   binding §3.1, commit rules §8.4a, ops, edits) before merging anything, and never send a
   commit their own rules would reject.

## 1. Nomenclature

| Term | Meaning |
|---|---|
| **server** | A `rainshadow-server` instance: a dumb dead-drop relay. Self-hosted or central; same binary. |
| **network** | An encrypted community, implemented as one MLS group (the "workspace"). Holds the nick table, ops, channel directory, network secret. |
| **nick** | Your name inside one network. Backed by a per-network pseudonymous **member ID** and one signature key per device; nothing links your nicks across networks. |
| **device** | One install of a client acting as a member: its own MLS leaf and signature key in every group the member is in (§3.2). A member has one or more. |
| **channel** | `#name`, its own MLS group. **Open** = announced in the network directory, self-joinable by any network member (MLS external commit). **Secret** (IRC `+s`) = never announced, its name and existence hidden from everyone outside it (other network members, ex-members, the server); any member can add others via Welcome (§8.2). The group is the channel; the name is a label several channels may share, and secret ones are shown as `#name~tag` (§8.2a). |
| **query** | A DM: a 2-member MLS group inside a network. |
| **op (`@`)** | Network operator. The founder is the first op. Ops can invite to the network and grant/revoke op. |
| **reply / thread** | IRCv3 `+reply`: a message may name a parent msgid. A thread is a root plus its transitive replies. |
| **buffer** | A UI window: status, network, channel, query. |

## 2. Stack

| Piece | Choice |
|---|---|
| Toolchain | Rust **1.91.1** pinned in `rust-toolchain.toml` (openmls 0.9 requires ≥ 1.91). Edition 2024. |
| MLS | `openmls 0.9.2`, `openmls_traits 0.6`, `openmls_basic_credential 0.6`, `openmls_libcrux_crypto 0.4` (crypto + rand), `openmls_memory_storage 0.6` (feature `persistence`). Features `draft-ietf-mls-pq-ciphersuites` must be on for openmls, openmls_traits, openmls_libcrux_crypto and openmls_memory_storage (otherwise the X-Wing ciphersuite does not exist). Verified: create, external commit, add/Welcome, app messages and exporter all work with 0x004D. |
| Outer seal | XChaCha20-Poly1305 (`chacha20poly1305 0.10`), HKDF-SHA256 (`hkdf 0.12`, `sha2 0.10`), postcard encoding. |
| Server | axum 0.8 + tokio + SQLite (rusqlite, bundled). |
| Client engine | tokio, reqwest 0.12 (rustls). |
| TUI | ratatui + crossterm (`EventStream`) on tokio. |

Observed X-Wing sizes: KeyPackage ~2.7 KB, GroupInfo (with tree) ~2.8 KB, external commit ~5 KB,
add-commit ~7.9 KB, Welcome ~8.1 KB.

## 3. Identities and MLS groups

* **Member ID**: 16 random bytes, fresh per (person, network). It is the MLS `BasicCredential`
  identity of every device of that person (§3.2). Nicks are **not** in credentials; they are
  app messages (§8).
* **Signature key**: Ed25519, fresh per (device, network); a device uses the same key and
  credential in the network group and in every channel/query in that network.
* **Fingerprint** = `SHA-256("rainshadow/v1/fp" || sig_pubkey)[..16]`, shown as `xxxx xxxx …`.
  Used in invite and device links. A member's **identity fingerprint** (`/whois`, compared
  marks) is `kdf::identity_fingerprint` of all their device keys: with one device, that key's
  fingerprint; with several, the fingerprint of the sorted keys, each `u16be(len) ‖ key`. It
  changes when they add or remove a device.
* **Group config** (all groups): ciphersuite 0x004D; `PURE_CIPHERTEXT_WIRE_FORMAT_POLICY`
  (all member commits and app messages are PrivateMessage); `use_ratchet_tree_extension(true)`
  (trees travel in Welcome/GroupInfo, never stored separately on the server);
  `max_past_epochs(3)` (late app messages from the previous epochs still decrypt).
  Every leaf we create (group creation, KeyPackages, external joins) lists the group-label
  extension type `0xF2C5` in its capabilities: MLS only admits leaves that support every
  GroupContext extension, and channel and query groups carry one (§8.2). They also list
  `0xF2C6` (a flag: this client handles several devices, §3.2) and `0xF2C7` (the
  invite-only lock, §8.1a).
  External commits are necessarily PublicMessage; OpenMLS accepts them under this policy
  (verified). The outer seal hides them from the server.
* **Group IDs**: 16 random bytes. For networks it doubles as the local `NetworkId`.
  Channel group IDs are published in the directory (`ChannelAnnouncement.group_id`), which
  binds each open channel name to exactly one group.
* **Network secret** and **write key**: 32 bytes each, derived from the network group's
  epoch at creation and again at every removal (§7.4), numbered by a **generation** (0 at
  creation). Distributed to joiners in `StateSnapshot`. The network secret is the root for
  per-member KeyPackage stores, Welcome inboxes and open-channel join slots (§4); the write
  key authorizes writes on the server (§6.3).
* **Server network ID**: 16 random bytes the server assigns when the network is created
  (§7.1). Not the MLS group ID, which the server never sees.

### 3.1 Identity binding

`BasicCredential` identities are self-asserted, so a member ID means nothing by itself. The
**network group's leaves are the root of identity**: the binding is member ID → the
signature keys of that member's devices, read from the current network group. Only ops add
new members (one leaf each); a further leaf with an existing member ID may only be added by a
leaf of that same member (§3.2); no commit may change a leaf's credential or signature key,
and no key may appear on two leaves (§8.4a). So the binding grows only through op-approved
joins and a member's own device links.

Every channel and query check uses it. A leaf is accepted only if its member ID is a network
member **and** its signature key is one of that member's device keys:

| Where | Check |
|---|---|
| Welcome (channel or query) | the sender and **every** leaf of the offered group are bound, no member ID twice, I'm in it |
| KeyPackage claimed for `/invite`, `/query` | one per device of the target, from that device's store: credential = target's member ID, key = that device's key; up to 4 tries per store skip forged or junk KPs |
| GroupInfo before an external join | every leaf of the resulting group is bound (so its signer is too) |
| External joiner, added member | bound (§8.4a) |
| Application message in a channel or query | the sender's leaf is bound; otherwise dropped |

A channel/query sync first refreshes its network (at most every 500 ms), so a brand-new
network member is known before its first channel message arrives.

### 3.2 Several devices per member (`engine/devices.rs`)

A member is one identity on a network: one member ID, one nick, one op status, one place in
each channel's member list. Each of their **devices** is its own MLS client: its own leaf and
signature key in the network group and in every channel, query and devices group the member
is in, its own MLS state, its own history. Devices never share keys or MLS state: two clients
running one leaf would reuse ratchet secrets and fork every group.

**Capability.** A client from before devices binds a member ID on two leaves to nothing and
rejects a second leaf for an existing member, which would fork it off the network. So every
client sends `MultiDevice` (network app message) once per network, and `/device link` is
refused until every current member has (the error names who hasn't). Joiners send it at
bootstrap; upgraded clients on their next pass.

Every leaf a current client makes (group creation, KeyPackages, external joins) also lists
`rainshadow_proto::label::DEVICES_EXTENSION_TYPE` in its capabilities. Nothing uses that
extension: it is a flag an inviter can read off a joiner's KeyPackage before adding them
(§7.2), where `MultiDevice` would come too late.

**Linking** (`rainshadow_proto::invite::DeviceLink`):

```
rainshadow://<host[:port]>/device?v=3&tls=<0|1>&s=<secret b64>&fp=<linking device fp b64>&m=<member ID b64>
```

1. **Existing device:** like an invite (§7.2), registers the secret's invite key (30 minutes)
   and polls the mailbox. Any of my devices may make one, op or not.
2. **New device:** builds a last-resort KeyPackage with credential `m` and a fresh key, and
   appends `JoinRequest{key_package, nick: its device name}`.
3. **Existing device**, on each request: the KP's member ID must be mine and its key new. It
   admits nothing yet. It makes a fresh 32-byte nonce for that request, appends
   `LinkChallenge{key: the KP's signature key, nonce}` (wire payload) and keeps the request
   (at most 4 per link; a notice says when more than one device used the link). The network
   buffer says a device asks to be added, with its name and fingerprint, and
   `Event::DeviceLinkRequest` lets a UI ask for the code.
4. **New device:** takes the first `LinkChallenge` for its own key and shows the
   **confirmation code**: 6 decimal digits, the first 8 bytes (big-endian) of SHA-256
   (`"rainshadow/v1/device-link-code\0"` ‖ link secret ‖ `fp` ‖ u32 length ‖ its signature
   key ‖ nonce) mod 10⁶ (`rainshadow_proto::invite::device_link_code`), in the status buffer,
   in `pending_joins` (`link_code`) and as `Event::DeviceLinkCode`.
5. **Existing device:** the user types that code (`/device confirm <code>`). The device whose
   request yields it is admitted (none: an error; two: refused, make a new link): commit the
   Add to the network group (§8.4a: a member may add a leaf with its own member ID), send
   `StateSnapshot` (and `ChannelMetaSnapshot`) first in the new epoch, answer `JoinAccept`,
   revoke the key, make my devices group if I had none, and drop the link's other requests.
6. **New device:** accepts the Welcome only if its sender's fingerprint is `fp` **and** its
   member ID is `m`; takes the snapshot from `m` (itself, §7.2's `snapshot_from`), takes its
   nick from the snapshot (sends no `Nick`), deposits KPs, and asks for history (§8.10).

The code is what stops a leaked link (#24): whoever holds it can post a request, but the
nonce is made after the request arrives, so the request's key is fixed before its code can be
known, and a thief can't search for a key whose code matches the one the user's own device
shows. A forged `LinkChallenge` only makes the two codes differ. The code is never sent; the
server sees one more sealed entry in the link's mailbox.

**KeyPackage stores.** One per device, bound to the device's key (§4, §6.2): only the device
deposits there or reads its count. Inviters claim one KP from each of the target's devices and
add them all in one commit. A store keeps a last-resort KP, so it is never empty while its
device keeps it up; a device whose store has nothing at all is left out and brought in by the
sweep. Each KP names the Welcome inbox its Welcome goes to (§4), so a Welcome reaches only
the device whose KP it was for. A Welcome in my inbox that matches none of my KPs
(`NoMatchingKeyPackage`) is skipped quietly while I have several devices (a sibling's sweep
may deliver one Welcome for several devices to each of their inboxes). A member with a single
device expects every Welcome in its inbox to match: one that doesn't was to a KP of its own
that an earlier Welcome used up (OpenMLS deletes the private key on staging, before any check of ours), which
is what a server handing one KP to two claimers causes. The client counts these per network
(`unmatched_welcomes`), says so in the network buffer (once per pass) and tops up its stores;
the inviter still believes the Welcome arrived, so the user has to ask to be invited again.

**My devices come along.** Creating a channel, joining an open one, or opening a query
brings my other devices in before the call returns, before I can say anything there: a
channel gets one more commit Adding them (claimed like an invite), a query takes them in the
same commit as the peer. They don't need to be online; the Welcome waits in their inboxes, and
whatever I said meanwhile waits in the group's mailbox at an epoch they're in. Devices with
an empty store are left to the sweep.

**The sibling sweep.** After every pass, for each channel, query and the devices group I'm
in: if one of my devices (a bound key of my member ID) has no leaf there, one of my devices
that is there claims that device's KP and commits the Add, delivering the Welcome to the inbox
that KP names. Ranked like the cascade: my devices in the group sorted by key, the first waits 1 s,
each next one 15 s more. Channels I left on purpose in the last 24 hours (`Parted`, below)
are skipped, and a device refuses its own siblings' Welcomes back into them. A device that
receives a Welcome from my own member ID says "added to this device (you're in it on your
other device)" instead of "invited", and since anything said there before it arrived was
sealed to epochs it never had, it asks my devices for the last 7 days of history (§8.10;
lines it already has are skipped).

**The devices group** (label `Devices`, §8.2): only my devices. The linking device makes it
at linking time; a device with siblings but no group makes one after 60 s if it is the first
of my devices by key. If two exist (two made at once), the one with the lower group ID wins
on every device; the other is left. It carries `DeviceName`, `ReadMark`, `ThreadMark`,
`Parted`, `HistoryRequest` and `HistoryBundle` (§8.10), and the account-wide messages
below: `DeviceId`, `NetworkOffer`, `NetworkKeyPackage`, `NetworkWelcome`.

**Device names** tell devices apart without comparing fingerprints. Every device has a
**made-up name**, `Fingerprint::moniker`: `<adjective>-<noun>` (`amber-heron`), from two
fixed lists of 64 words indexed by the low 6 bits of the fingerprint's last two bytes.
Nothing is sent: every client works it out, for its own devices and for anyone's ("alice
added a device: amber-heron (fingerprint …)"). It is a label, not a check: there are 4096 of
them, anyone can make a key with a given one, and only the fingerprint identifies a key.
`/device name <name>` (1 to 40 characters) gives a device a name of my own instead, shown on
my devices only: nobody else on the network sees it (§13). A device sends `DeviceName` when
it joins the devices group (with an empty name if it has none) and when its name changes; a
device that reads a `DeviceName` from a sibling it hasn't answered since it started sends its
own once, so a new device learns the names of the ones already there (theirs were said before
it joined). An empty name changes nothing on the reader. `/device remove` takes either name
(any case) or a fingerprint prefix of 8 or more hex characters; a name comes first.

**Membership follows the person.** A message from any of my devices is mine on all of them
(edit rights, unread counts, read-over-mine). `/part` sends `Parted(channel)` to my devices
first, then parts; each of my other devices parts too when it reads it. `/network leave`
sends `Parted(Network)` and leaves; my other devices leave too. Leaving is a self-remove
proposal (§8.4a) in each of my groups, built only after syncing that group: one written to
a stale epoch's mailbox is never read, and nothing retries it once my state is gone. A
proposal that can't be sent is reported in the status buffer after the teardown (the
network's buffers are closed by then); until an op runs `/network kick`, the others still
list me. Invites, kicks and network kicks take every leaf of a member at once (they always
matched leaves by member ID).

**Removing a device** (`/device remove <name or fingerprint>`): any of my devices commits the Remove
of that leaf in the network group (§8.4a: a member may remove its own leaves). That starts a
generation (§7.4), so the device loses the network secret and write key, and the cascade
removes its leaf from every channel, query and devices group: a leaf is cascaded when its
key is no longer bound, not only when its member left. The same device is then removed from
every other network where its device ID is known (below), one commit per network. Removing
this device leaves the network on this device only. A removed device is told "this device
was removed by your other device" and forgets the network's groups, its devices group
included: that group's ID never changes, and OpenMLS refuses a Welcome to a group it still
holds, so without this the same device could not be linked again (it came back into the
channels but never into the devices group, hence got no history and no other networks). A
Welcome to a group that is in the store but in none of my records (a leftover) deletes the
leftover first.

**Account-wide devices** (`engine/account.rs`). Linked devices are one person, so the set of
networks belongs to the person: whatever network one of my devices is on, the others end up
on too, whether it was there before the link or is created or joined later. A device link
only ever puts the new device on one network; this is how the rest follow. There is no
account-wide mailbox or key: my devices talk through the devices groups they already share
(in steady state they share every network, so any one group reaches them all).

* **Device ID**: 16 random bytes a device makes on first open and keeps for life
  (`State::device_id`). It is sent only inside devices groups (`DeviceId`, on joining one and
  in answer to a newcomer's `DeviceName`/`DeviceId`, like names). Keys differ per network, so
  the ID is the only way to say "the laptop is on this network but not that one". Each
  network record keeps `device_ids`: key → ID, pruned to keys still bound to me.
* **Offer.** After every pass, for each network N I'm on (bootstrapped, server reachable,
  every member announced `MultiDevice`), for each sibling ID S known from any devices group
  and absent from N's `device_ids`: send `NetworkOffer{N's group ID, server URL, name, my
  member ID on N, to: S}` through a devices group S is in. At most once per 15 minutes per
  (N, S); it repeats while S stays missing, so a message that fell off the server (TTL) is
  made up for.
* **Answer.** S, if the offer is addressed to it and it isn't on N, answers
  `NetworkKeyPackage{N, kp, replaces}` the same way: a last-resort KeyPackage (like a join,
  review L1) with N's member ID and a fresh key, kept in `State::pending_net_joins` so a
  repeated offer gets the same key back. If the pending answer is older than an hour when the
  next offer comes, its Welcome is presumed lost: S makes a fresh key and names the old one in
  `replaces`.
* **Add.** The offerer checks the KeyPackage's member ID is its own on N and the key is new
  (a key already in the group is ignored: its Welcome is on the way or S will re-key),
  removes the `replaces` leaf if it is one of mine there (a rotation, §7.4), commits the Add
  (§8.4a: a member may add a leaf with its own member ID), sends `StateSnapshot` and
  `ChannelMetaSnapshot` first in the new epoch like any adder, carries the Welcome back as
  `NetworkWelcome{N, welcome, server network ID}` (only S's KeyPackage opens it), and makes
  N's devices group if it had none.
* **Join.** S keeps the Welcome with its pending answer until N's server answers
  (`ensure_server`), checks the Welcome's sender is my member ID on N and the ciphersuite,
  and joins as a linked device (nick from the snapshot, `linked_by` = the sender's
  fingerprint, first week of history asked for, §8.10). The sweep brings it into my channels,
  queries and N's devices group, where it says its ID, which stops the offers.

Neither device needs the other online at the same time: all of it waits in the devices
group's mailbox. The server learns nothing new: devices group contents are sealed, and the
Add on N looks like any device link's (§13). Two of my devices may offer the same network to
a third; the second Add finds the key present and does nothing. A device that is not in any
devices group with its siblings (all its networks removed) can't be reached; that is what
`/device remove` means. The offerer's network buffer says when it first offers the network
to a device, and, at most every 15 minutes, when it can't yet because a member runs a
client from before devices.

**Notices.** A network commit that adds or removes a leaf of an existing member puts "*nick*
added a device: amber-heron (fingerprint …)" / "removed a device" in the network buffer for everyone, and
rechecks compared marks (the identity fingerprint changed).

### 3.3 Account recovery (`engine/recovery.rs`, `rainshadow_proto::recovery`)

Every device is the identity (§3.2), so a stolen unlocked device can remove the others, and
losing every device loses the identity. The **recovery key** is a key the person holds that
outranks their devices: typed on a new device it takes the identity back, and (gating) it is
asked for before one device may remove another.

* **The key** is 16 random bytes, shown once as 32 Crockford base32 characters in groups of
  four (`XXXX-XXXX-…`, with a 4-byte checksum; `O`/`I`/`L` are read as `0`/`1`), made by
  `/recovery setup` on any device and stored nowhere. From it HKDF derives the **account
  key**, an X-Wing HPKE key pair. Devices keep only its public half
  (`State::recovery_account_pk`); after the key is typed it stays in memory 10 minutes
  (`/recovery forget` drops it), so a removal spanning several networks asks once.
* **Bindings.** Per network a device makes a fresh Ed25519 **network recovery key**, seals its
  secret to the account public key (HPKE, X-Wing) and sends
  `RecoveryBinding{public_key, sealed_key, gating, prev_sig}` in the network group. Readers
  keep one binding per member (`NetworkRec::recovery`): the first from any leaf of that
  member is taken as is; a later one only if `prev_sig` is the previous key's signature over
  it (a rotation or a gating change), so a stolen device can't rebind to its own key. A device
  binds without the key (it needs only the public half), so a joined or created network is
  bound within a minute; among my devices the one with the lowest key does it. Networks
  stay unlinkable: keys differ per network and an HPKE ciphertext says nothing about its
  recipient. The adder sends `RecoverySnapshot` (every current member's binding) right after
  `FormerMembersSnapshot`, accepted once from `snapshot_from`.
* **Capability.** Clients announce `RecoveryCapable` once per network (and again when a
  member or device joins, like `MultiDevice`); a binding is published only once every member
  has, since an older client would merge a device removal we reject, or reject a recovery we
  merge. `/recovery status` names who hasn't.
* **Permissions.** `RecoveryAuth{member, action, nonce, signature}` is signed by the member's
  network recovery key and sent in the network group right before the commit it authorizes,
  by whoever commits (the signature is what counts). Readers verify it against the member's
  binding and keep it (at most 8 per member) until a commit uses it (§8.4a):
  `Unlink{keys}` lets one of the member's devices remove those leaves while gating is on;
  `Rejoin{key}` lets **anyone** add a leaf with that key under the member's ID (a former
  member's too), provided the same commit removes every other leaf of theirs. A used `Rejoin`
  also sets the member's gating on and takes them off the former-members list.
* **Gating** (`/recovery gating on|off`, the account's setting, on by default; each binding
  carries it and my devices share it through `RecoveryAccount`): with it on, removing one of
  my devices (`/device remove`) needs an `Unlink`, so a stolen device can't lock me out;
  removing the device I'm on (leaving here) never does. `/network leave` with other devices
  of mine on the network removes them by commit with an `Unlink` instead of telling them to
  leave, and a gated device ignores a sibling's `Parted(Network)`. Op rights don't bypass it.
  Deferred removals (a network whose server was unreachable) carry the `Unlink` signed when
  the key was typed. Changing the setting where bindings exist re-signs them with the key.
* **Recovery.** Any member runs `/recovery link <nick>` (current or former nick): it registers
  an invite key (7 days) and posts `RecoveryOffer{binding}` into the link's mailbox:

  ```
  rainshadow://<host[:port]>/recover?v=3&tls=<0|1>&s=<secret b64>&fp=<issuer fp b64>&m=<member ID b64>
  ```

  On the new device `/network recover <link> <nick> --key <key>` reads the offer, unseals the
  network key with the account key (a wrong key fails here, and a forged offer can't be sealed
  to an account key nobody has), makes a last-resort KeyPackage under `m` with a fresh key,
  signs `Rejoin{key}` and posts `RecoveryRequest{key_package, auth, nick}`. The issuer checks
  the permission, sends the `RecoveryAuth`, and commits Add + Remove of every leaf of `m` in
  one commit (any member may: the signature authorizes it), then the snapshots and
  `JoinAccept` as for an invite. The recovering device accepts the Welcome only from `fp`. A
  removed device is told its identity was recovered elsewhere. History isn't recovered; each
  network takes its own link.
* **Rotation.** `/recovery rotate --key <old>` makes a new key and, on every bound network, a
  new binding signed by the old network key; siblings learn the new account key with
  `RecoveryAccount{proof}`, the network key's signature over it, which only the old key could
  make (a first `RecoveryAccount` is taken on trust from a sibling; a replacement is not). A
  lost recovery key can't be replaced.
* **Set up by default at first use.** Creating or joining a network on a device with no
  account key (and not linked to one that has it) leaves a suggestion in the network buffer
  and raises `Event::RecoverySuggested`; `RecoveryStatus::suggested` says the same. The apps
  open their recovery screen once, with "Don't ask again". It stops once the key exists or the
  user runs `/recovery skip` (`State::recovery_skipped`, this device only). Nothing is set up
  without the user: the key has to be written down.
* **What a stolen unlocked device still can do:** read and send as me, link a device (which
  the recovery removes; the link still takes its confirmation code, which the thief types on
  the stolen device), de-op me or kick others if I'm an op, and, if I never set up recovery,
  everything §3.2 says. This is inherent: an unlocked device holds the keys. A device that
  binds first for a member who hasn't yet is the same risk as before recovery existed.

## 4. Mailbox derivation

Every server object is addressed by a `MailboxId` (32 bytes) and sealed with a `SealKey`
(32 bytes), derived together as a `MailboxKeys` pair. Implemented in `rainshadow_proto::kdf`.

* **Epoch root** `E` = `MlsGroup::export_secret(crypto, "rainshadow/v1/epoch", b"", 32)`
  for the current epoch; used directly as the HKDF-SHA256 PRK.
* **Static root**: PRK = HKDF-Extract(salt = `"rainshadow/v1/static"`, ikm = secret).
* Each value = HKDF-Expand(PRK, info, 32), where info = label bytes, optionally followed by
  the 16 raw member-ID bytes.

| Object | Root | Mailbox info / Seal info | Server kind |
|---|---|---|---|
| Epoch message mailbox (any group) | `E` | bound to the epoch's signing keys (below) / `rainshadow/v1/seal/msg` | append log, signed |
| Open-channel join slot | channel `join_secret` | `rainshadow/v1/mailbox/join` / `rainshadow/v1/seal/join` | slot |
| Network invite mailbox | link `invite_secret` | `rainshadow/v1/mailbox/invite` / `rainshadow/v1/seal/invite` | append log |
| Device KeyPackage store (§3.2) | device key, `network_secret` | bound to the device key (below) / `rainshadow/v3/seal/kp-device`‖member‖fingerprint(device key) | kp store, signed |
| Welcome inbox | a device's inbox secret (random) | `rainshadow/v5/mailbox/inbox` / `rainshadow/v5/seal/inbox` | append log |
| Member and device KeyPackage stores before 0.2.94 (claimed from until they expire) | `network_secret` | `rainshadow/v1/mailbox/kp`‖member, `rainshadow/v3/mailbox/kp-device`‖member‖fingerprint(device key) / the matching seal labels | kp store |
| Member Welcome inbox before 0.2.94 (read for 30 days after upgrading) | `network_secret` | `rainshadow/v1/mailbox/welcome`‖member / `rainshadow/v1/seal/welcome`‖member | append log |

**Epoch signing keys** (`rainshadow_proto::epoch`). Every epoch has two Ed25519 keys, whose
32-byte seeds are HKDF-Expand(`E`, info):

| Key | Info | Who holds it |
|---|---|---|
| member key | `rainshadow/v4/sign/member` | members of that epoch |
| join key | `rainshadow/v4/sign/join` | members, and every network member for an open channel (its join slot publishes it, §8.1) |
| hook key (X-Wing, §8.12) | `rainshadow/v1/hook-kem` | members of that epoch; the server and webhook sealers hold the public half |
| hook delegated key (Ed25519, §8.12) | `rainshadow/v1/hook-delegated` ‖ hook ID | members of that epoch, after a removal |

The epoch mailbox's inner ID is `SHA-256("rainshadow/v4/mailbox/epoch" ‖ member public key ‖
join public key)`, so the ID is bound to both keys and the server can check appends against
them (§6.2) without learning anything about groups or epochs. Members sign everything they
post there with the member key, an external joiner signs its commit with the join key. The
signature covers `"rainshadow/v4/append" ‖ inner ID ‖ sealed payload`. Releases before 0.2.84
derived the inner ID as HKDF-Expand(`E`, `rainshadow/v1/mailbox/msg`); the seal key didn't
change. Ed25519 is not post-quantum: a quantum attacker could forge appends (junk), not read
anything (issue #34).

**KeyPackage stores** (`rainshadow_proto::kpstore`, issue #4). A device's store has the inner ID
`SHA-256("rainshadow/v5/mailbox/kp" ‖ device key ‖ tag)`, where the device key is the
device's Ed25519 signature key in the network (its leaf's key, which every member knows) and
the tag is the store's ID before 0.2.94 (`rainshadow/v3/mailbox/kp-device`‖…, from the network
secret, so the store moves with every generation). The device signs every deposit and every
count request with that key (`"rainshadow/v5/kp-deposit"` ‖ inner ID ‖ claim hash ‖
u32be(count) ‖ SHA-256 of each KP ‖ 0, or 1 ‖ SHA-256 of the last resort; and
`"rainshadow/v5/kp-count"` ‖ inner ID), and the server checks the signature against the key the
ID names. Claims show the **claim token** HKDF-Expand(static PRK of `network_secret`,
`"rainshadow/v5/kp-claim"` ‖ inner ID); deposits register
`SHA-256("rainshadow/v5/claim-hash/kp" ‖ token)`.

**Welcome inboxes** (issue #3). A device keeps a list of inbox secrets, each random. Every KP it
deposits is `OwnedKeyPackage{key_package, inbox}` (§5), naming the newest inbox; it makes a new
one when the newest is 2 days old or from an earlier generation. Whoever claims the KP posts
the Welcome to `inbox_keys(inbox)`, the pair from the static PRK of the inbox secret and the
labels above. The device reads each inbox until 30 days after the last KP naming it went out
(or, for the one its last resort names, until 30 days after that is replaced), then forgets
it; the newest is always kept. A Welcome to a KP from a store before 0.2.94, which names no
inbox, goes to the member-wide inbox as before.

These are **inner** IDs, which clients use everywhere (cursors, seal AAD, join info). Every
object except invite mailboxes lives in its network's scope on the server, under the
**outer** ID `SHA-256("rainshadow/v3/scoped" || server network ID (16) || inner ID (32))`
(`kdf::scoped_id`); reads use the outer ID, writes send the network ID and the inner ID
(§6.2). An invite mailbox is stored under its inner ID as is: a joiner isn't in any scope yet.

v3 derivations (`kdf`):

| Value | Derivation |
|---|---|
| rotation root `R` (generation *g*) | `export_secret("rainshadow/v3/rotate", b"", 32)` of the network group in the epoch that starts generation *g* (its creation, or the commit with the removal) |
| `network_secret` | HKDF-Expand(`R`, `rainshadow/v3/network-secret`) |
| write key | HKDF-Expand(`R`, `rainshadow/v3/write-key`) |
| channel `join_secret` | HKDF-Expand(static PRK of `network_secret`, `rainshadow/v3/join-secret` ‖ channel group ID) |
| invite key | HKDF-Expand(static PRK of `invite_secret`, `rainshadow/v3/invite-key`) |
| key hash (what the server stores) | `SHA-256("rainshadow/v3/key-hash" || key)` |

Because the join secret is derived from the network secret, rotating the network secret moves
every open channel's join slot too; `ChannelAnnouncement` no longer carries a join secret.

Message ID = `SHA-256("rainshadow/v1/msgid" || 0x00 || u16be(len gid) || gid || sender member ID || app bytes)`.

## 5. Outer envelope (seal)

Everything a client stores on a server is a sealed `rainshadow_proto::wire::Payload`:

```
sealed = version || nonce[24] || XChaCha20-Poly1305(seal_key, nonce, aad, padded)
aad    = "rainshadow/v1/seal" || mailbox_id[32]            -- version 0x00 (legacy, read only)
aad    = "rainshadow/v1/seal" || 0x01 || mailbox_id[32]    -- version 0x01 (written)
padded = u32be(len inner) || inner || zero pad to bucket
inner  = postcard(Payload)
buckets: 512, 2 KiB, 8 KiB, 16 KiB, 32 KiB, 64 KiB, 256 KiB, then multiples of 256 KiB; max sealed 1 MiB
```

A `GroupWelcome` is padded to at least 64 KiB before the buckets apply (`seal_welcome`): a
Welcome carries the ratchet tree, so its size grows with the group, and this way every group up
to a few dozen members looks the same (64 KiB), then 256 KiB and its multiples.

The AAD binds the blob to its mailbox, and from version 1 to its version byte. Every version
after 0 must include its byte in the AAD. A server that relabels an envelope's version then
makes the receiver check the tag against a different AAD than the sender used, so `open`
fails instead of parsing the plaintext under the wrong format. Versions 0 and 1 share the
plaintext format. Writers produce version 1 (`WRITE_BOUND_ENVELOPE` in `seal.rs`). Readers
accept both, because entries, slots and files written before version 1 stay on the server as
version 0 until they expire, and refuse any other version. Clients from before version 1
existed can't open version 1 envelopes.

Why a second layer on top of MLS: PrivateMessage headers carry `group_id` and `epoch` in the
clear (stable group linkage). External commits, GroupInfo, KeyPackages and Welcomes are not
group-encrypted at all, and they contain credentials (member IDs) and signature keys.

`Payload` variants and where they appear (see `wire.rs`): `Mls` (epoch mailboxes),
`EpochJoinInfo` (join slot; `JoinInfo` from releases before 0.2.84 is only recognized, §8.1),
`JoinRequest`/`JoinAccept{welcome, network}` (invite mailbox;
`network` is the server network ID, so the joiner can read its scope before the snapshot
arrives), `OwnedKeyPackage{key_package, inbox}` (kp store; `KeyPackage` in stores before
0.2.94),
`GroupWelcome{welcome}` (welcome inbox; v1 also had a plaintext `kind` here, see §8.2),
`FileChunk` (file chunk slots, §8.8).

## 6. Server

### 6.1 Objects

* **Append log** (mailbox): entries `{seq, payload}`. `seq` starts at 1 and increases
  strictly per mailbox for as long as the server remembers the mailbox. A mailbox also
  remembers which write path created it (`kind`, schema 2): a network's scope, an invite key,
  or signed appends (an epoch mailbox, schema 3). It refuses an invite append to the other
  two, and an unsigned append to an epoch mailbox; a scoped append takes over an invite
  mailbox, and a signed append takes over either, deleting what's there, since only a squat
  can be there first (all three share one ID namespace). The server keeps, per signed entry,
  the SHA-256 of its payload (to refuse replays) and whether the join key signed it.
* **Slot**: one overwritable payload.
* **KP store**: an unordered multiset of one-time payloads, plus at most one last-resort
  payload. Claiming a one-time payload removes it; a claim on a store without one (or past
  its hourly cap, §6.2) gets the last resort, which stays.

These are three separate namespaces, even when the same 32-byte ID appears in more than one.
Unknown IDs behave as empty: a fetch returns `[]` and a slot or claim returns 404. Nothing is
pre-registered; the first write creates the object. Objects are stored under their **outer**
ID (§4): `scoped_id(network, inner)` for everything a network writes, the raw ID for invite
mailboxes.

Besides those, the server keeps only:
* **tickets**: `SHA-256(ticket)` and when it was minted; deleted when used, or unused after
  30 days;
* **networks**: the 16-byte server network ID and the day it was last written to (UTC day
  number, no finer); deleted after `--network-idle-days` (default 365) without a write,
  with its keys;
* **network keys**: (network, key hash, expiry). A key may write until it has a successor
  and its grace period (300 s) has run out; it may still register a successor for 7 days
  after that (the rekey window, §7.4), then it is deleted;
* **invite keys**: (invite mailbox, key hash, expiry ≤ 30 days);
* **KP store owners** (schema 4): per owner-bound store, the claim-token hash, the last resort,
  whether it was handed out, the one-time claims in the current hour, and when the owner last
  deposited or read the count; deleted `ttl` after that.
* **webhooks** (schema 5, §8.12): per hook, the network that made it, the hash of its token,
  its current pointer (the outer ID of the epoch mailbox it delivers to, the hash of the hook
  public key entries must be sealed to, the member key that set it, its counter and signing
  time, and the signed pointer as sealers read it), its wake key seed and the wake
  registrations, and the entries it took in the current minute. Only the current pointer is
  kept; a re-point overwrites it. Entries a hook appended are marked (`is_hook`), for their
  own cap. Deleted with the network, or by a member.

No IPs, no request logs (§6.5), no mapping from objects to networks except the webhook rows
(which name the epoch mailbox a hooked channel is in, §13), no member anything.

### 6.2 HTTP API (JSON, bytes as base64url without padding)

Types and paths: `rainshadow_proto::api`. IDs travel in request headers, never in the URL
path: `X-Rainshadow-Net` holds the server network ID (16 bytes, b64, written `{net}` below)
and `X-Rainshadow-Id` a mailbox ID (32 bytes, b64, written `{id}`): the inner ID on
`/v2/n/…` writes, the outer (or raw) ID elsewhere. Reverse proxies log request lines by
default and headers only when configured to, so the paths below name an operation and nothing
else (§6.6). The Headers column lists which of the two a route needs; a missing or malformed
one is 400 `bad_network` or `bad_id`.

| Method | Path | Headers | Auth | Request → Response |
|---|---|---|---|---|
| GET | `/v2/info` | – | – | → `ServerInfo{software:"rainshadow", version?, protocol:"v4", ttl_secs, max_payload, features?}`. `features` lists optional capabilities; `"ids-in-headers"` means the server answers the routes below |
| POST | `/v2/networks` | – | ticket in body | `CreateNetworkRequest{ticket, key_hash}` → `CreateNetworkResponse{network}` / 403 `bad_ticket` |
| GET | `/v2/n/key` | net | network key (also in its rekey window) | → `KeyStatus{valid, expires_in?}` (§7.4) |
| POST | `/v2/n/key` | net | network key (also in its rekey window) | `RotateKeyRequest{next_hash}` → 204 (§7.4) |
| POST | `/v2/n/key/probe` | net | – | `KeyProbeRequest{probe}` → `KeyProbeResponse{known}`: whether the network has a key (writing or in its rekey window) whose `SHA-256("rainshadow/v3/key-probe" ‖ stored hash)` is `probe`. `false` alike for an unknown key or network. Read-only; `/server move` uses it (§6.7) |
| POST | `/v2/n/mailbox` | net, id | network key | `AppendRequest{payload, signed?}` → 200 `AppendResponse{seq}` / **403** `bad_signature` / **409** `CommitConflict` / **507** `mailbox_full`. `signed` = `EpochSignature{member, join, by: "member"\|"join", sig}` is required for an epoch mailbox: `{id}` must be the inner ID the two keys name (§4) and `sig` must verify with the key `by` names (below) |
| PUT | `/v2/n/slot` | net, id | network key | `SlotBody{payload}` → 204 |
| POST | `/v2/n/kp` | net, id | network key + owner signature | `KpDepositRequest{payloads, last_resort?, claim_hash, owner}` (≤32 payloads; at least one payload or a last resort) → `KpCountResponse{count, last_resort, last_resort_used}` / **403** `bad_signature`. `owner` = `KpOwner{key, tag, sig}`: `{id}` must be the store ID of `key` and `tag` (§4), and `sig` must verify. Replaces the claim hash, and the last resort if one is given |
| POST | `/v2/n/kp/claim` | net, id | network key + claim token | `KpClaimRequest{token?}` → 200 `SlotBody` (a one-time payload, removed atomically, or the last resort, kept) / 404 / **403** `bad_claim_token`. A store before 0.2.94 takes claims without a token |
| POST | `/v2/n/kp/count` | net, id | network key + owner signature | `KpCountRequest{owner}` → `KpCountResponse` / **403** `bad_signature` |
| PUT | `/v2/n/invite` | net, id | network key | `RegisterInviteRequest{key_hash, ttl_secs}` → 204: the invite key may append to mailbox `{id}` (raw) / **409** `invite_taken` if another key is registered there and hasn't expired (the same key may re-register) |
| POST | `/v2/invite` | id | invite key | `AppendRequest` (unsigned) → 200 `AppendResponse` |
| DELETE | `/v2/invite` | id | invite key | → 204 (the key stops working; entries stay until TTL) |
| POST | `/v2/fetch` | – | – | `FetchBatchRequest{mailboxes:[{id, after, limit?}]}` (1–256 stored IDs) → `FetchBatchResponse{pages:[FetchResponse]}`: one page per mailbox, in order, for a **prefix** of the request. All pages share one 4 MiB payload budget; the server stops after the page that spends it (always answering the first mailbox) and the client asks again for the rest. The poller's normal read: one request per server per pass, with the IDs in the body (§14, L6) |
| GET | `/v2/mailbox?after=N&limit=M` | id | – | → `FetchResponse{entries:[Entry{seq,payload}], more}` (seq > after, ascending, limit default 100, max 500, at most 4 MiB of payload but always ≥ 1 entry). For single reads |
| GET | `/v2/slot` | id | – | → 200 `SlotBody` / 404 |
| POST | `/v2/n/hook` | net | network key | `HookCreateRequest{pointer, token_hash}` → 200 `HookCreateResponse{wake_pk}` / **403** `bad_signature` / **409** `hook_exists` (§8.12) |
| PUT | `/v2/n/hook` | net | network key | `PointerRequest` → 204 / **403** `bad_signature`, `chain_fork` / **409** `stale_pointer` |
| POST | `/v2/n/hook/delete` | net | network key | `HookDeleteRequest{hook_id, counter, by, sig}` → 204 / **403** `bad_signature` |
| PUT | `/v2/n/hook/wake` | net | network key | `HookWakeRequest{hook_id, counter, regs, member_sig}` → 204 / **403** `bad_signature` |
| GET | `/v2/hook/pointer` | hook | hook token | → 200 `PointerView{public, chain, chain_sig}` |
| POST | `/v2/hook` | hook | hook token | `HookSubmitRequest{payload}` → 200 `HookSubmitResponse{seq}` / **409** `stale_key` / **429** `too_many` / **507** `mailbox_full` |

`hook` = the 16-byte hook ID in `X-Rainshadow-Hook`. A server with the hook routes lists
`"hooks"` in `features`; a client offers `/hook add` only there. The hook token is a bearer
like the network key (§6.3), stored as its hash; unknown hook and wrong token both answer 401.

Releases before 0.2.73 had routes with the IDs as path segments (`/v2/mailbox/{id}` and so
on). Servers no longer answer them (404), and clients no longer send them. A client reads
`/v2/info` before its first ID-bearing request to a server. If `features` lacks
`"ids-in-headers"`, the request fails with an error that says the server is too old and
needs updating; it is never sent with IDs in its path. A client caches a yes per server and
asks again after a no, so an updated server is picked up on the next request.

Errors other than 409 return `ErrorBody{error}` with status 400 (bad or missing ID, or bad
body; `commit_flag_retired` for an `AppendRequest` with `"commit": true`, which releases
before 0.2.84 sent), 401 (no or wrong key, a key for another network, or an unsigned append to
an epoch mailbox), 403 (bad ticket, or `bad_signature`), 413 (payload > 1 MiB, or a body over
its route's cap), or 507 (the mailbox holds 16384 live entries).

**Owner-bound KeyPackage stores.** Only a store's device deposits into it and reads its
count, and only holders of the network secret claim from it (§4). So no other member can fill
it with junk or watch its count, and someone with the network key who saw its ID (a
TLS-terminating proxy, a squatted key) can't claim. A store hands out at most 32 one-time
payloads an hour (`KP_CLAIMS_PER_HOUR`); past that, and when it has none, a claim gets the
last resort, so a member who keeps emptying a store can't stop its device being added to
groups, and can't make it mint more than 32 KPs an hour. `KpCountResponse.last_resort_used`
tells the owner to replace it. Releases before 0.2.94 had an unauthenticated
`GET /v2/kp/count` and unsigned deposits; both are gone.

**Signed epoch mailboxes.** An append to an epoch mailbox carries the mailbox's two public
keys and a signature by one of them (§4), and the server stores it only if the keys name the
inner ID in `{id}` and the signature verifies. Only members of the epoch hold the member key,
and only they and (for an open channel) the network's members hold the join key. So whoever
has the network key and an epoch mailbox's ID but not the epoch, such as an ex-member, a
squatted key, a network member outside a secret channel or query, or a TLS-terminating proxy
that saw a write, can't post there. A signed payload that is already live in the mailbox is
not stored again (the answer is its seq), so nobody can fill a mailbox by replaying what they
read, and a retried append is harmless.

**Commit ordering (first *valid* commit wins).** The server doesn't know which entries are
commits: members sign their commits and their messages with the same key, and fetches say
nothing about an entry. Clients find commits by the MLS content type, which is in the clear
inside the sealed envelope. They apply the lowest-seq commit that **validates** (§8.4a) and
skip the rest, so every honest client converges on the same commit, and junk only costs a
validation. Epoch mailboxes are per epoch, so this totally orders commits per group without
the server learning about groups or epochs. The one cap is on entries signed with the join
key, the external commits: a mailbox keeps up to **16** live ones, and past that a join append
gets 409 `CommitConflict` (`commit_seq` = the first). Members' appends are limited only by the
entry cap.

### 6.3 Auth

`Authorization: Bearer <key b64>` on every authenticated request; the server compares
`SHA-256("rainshadow/v3/key-hash" || key)` with what it stored. Reads are unauthenticated:
knowing a 32-byte outer ID is the read capability, and outer IDs can only be computed by
someone who knows the inner ID, i.e. a member who holds the secret it's derived from.

* **Creating a network** needs a ticket. The owner mints one with
  `rainshadow-server --db <path> ticket --url <public url>`, which prints a creation link
  (§7.1); the server keeps only the ticket's hash, not who it was given to. Redeeming it
  registers the founder's write-key hash and returns a fresh random network ID. The two are
  linked only by timing.
* **Network writes** go to `/v2/n/…` with that network's ID in `X-Rainshadow-Net` and its
  key, which every current member holds and nobody else does once removals have rotated it
  (§7.4). The server computes the outer ID from `{net}` and the inner ID, stores under it,
  and keeps neither. A key for one network is refused under another's `{net}`, and can't
  produce another network's outer IDs, so it can't write into another network at all.
* **Invite mailboxes** take writes only with the invite key registered for them (by a
  network member, with the network key), so a leaked or used link is worthless once revoked
  or expired, and is never a write capability for the network.

What the owner (or anyone with the database) can see is in §13. **Later:** Privacy
Pass-style rate-limited anonymous tokens per network (ARC), so writes are unlinkable to a
network even while being handled.

### 6.4 Retention

TTL defaults to 14 days (`--ttl-secs`). Entries expire `ttl` after they are appended (hook
entries like the rest), slots `ttl` after their last put, and KPs `ttl` after deposit.
Webhooks live as long as their network (§6.1). A sweeper runs every 60 s and also
drops expired tickets, network keys past their grace, expired invite keys and idle networks
(§6.1). The per-mailbox seq counter must survive until the mailbox has had no entries for
`ttl`, so cursors never go backwards.

### 6.5 Operational rules

* `rainshadow-server [--listen 127.0.0.1:7878] [--db rainshadow.db] [--ttl-secs N]
  [--network-idle-days N] [--tls-cert PEM --tls-key PEM]` serves. Subcommands, all safe while
  the server is up (SQLite WAL with a busy timeout): `ticket --url <public https url>` mints a
  creation link; `backup <dest>` writes a consistent copy of the database; `health` exits 0 if
  the server at `--listen` answers (container health checks). Every option can be set from
  the environment instead (`RAINSHADOW_LISTEN`, `RAINSHADOW_DB`, `RAINSHADOW_PUBLIC_URL`,
  `RAINSHADOW_TLS_CERT`, …). `:memory:` is for tests.
* Caps: 16 live join-signed entries (external commits) and 16384 live entries per mailbox;
  4 MiB of payload per fetch or fetch batch; 256 mailboxes per batch; 32 one-time KP claims
  per store per hour; 60 webhook entries per hook per minute and 512 live webhook entries
  per mailbox, counted apart from members' (§8.12).
* `--push-relays` (`RAINSHADOW_PUSH_RELAYS`, comma-separated base URLs): the push relays the
  server posts webhook wakes to (§8.12). Members register caps naming a relay; only these are
  called, so a member can't make the server call a host of theirs. Empty by default: webhook
  entries then wake nobody.
* Request deadline 60 s (408). Two request pools, each shedding load (503) when full:
  `--max-in-flight` (256) for unauthenticated routes (reads, `/info`, `/networks`) and
  `--max-keyed-in-flight` (64) for routes that carry a network or invite key, so a flood of
  anonymous requests can't take members' slots. A keyed route refuses a request without a
  well-formed bearer key (401) before it takes a slot or reads a body.
* Connections: `--max-connections` (1024) open at once, counting those still in the TLS
  handshake; further ones are closed at accept. 10 s to send request headers (HTTP/1) or the
  first request (any version); HTTP/2 connections are pinged every 30 s and dropped after 20 s
  without an answer, and may have 32 streams open. Responses carry
  `Cache-Control: no-store`. SIGTERM finishes in-flight requests (up to 10 s) and exits.
* **No request logging of mailbox IDs, network IDs or client IPs** at info level. Debug
  logging may print them only behind an explicit `--debug-log-ids` flag.
* No per-client state, sessions or cookies.
* Body limit 1 MiB plus JSON/base64 overhead (≈1.4 MiB raw) on appends, slots and KP
  deposits. Routes that carry only hashes and tickets (`/networks`, key rotation, invite
  registration) take 1 KiB, and a fetch batch 64 KiB; the cap is enforced as the body
  streams in, before any check that needs the database.

### 6.6 Transport

Clients talk to a server over HTTPS only. Plain HTTP is accepted for loopback servers
(`localhost`, `127.0.0.0/8`, `[::1]`), where nothing crosses a network, and otherwise only with
`RAINSHADOW_ALLOW_INSECURE_HTTP=1` (LAN demos). The check sits where every client transport is
made (`HttpTransport::new`), so links, stored networks and every client go through it;
`rainshadow-server ticket` refuses to mint plain-HTTP links for anything but loopback (unless
`--allow-insecure-http`).

* TLS 1.3 only, rustls with the aws-lc-rs provider. Key exchange prefers the post-quantum hybrid
  X25519MLKEM768, then X25519, then P-256. Mozilla's root store (webpki-roots). The push relay
  reaches APNs with the same settings (HTTP/2), so every binary links one TLS crypto provider.
* Redirects are not followed: a link names its server, and a redirect could only lead elsewhere
  or down to HTTP.
* The server may terminate TLS itself (`--tls-cert/--tls-key`, the same TLS 1.3 settings,
  certificates reloaded when the files change) or sit behind something that does (Tailscale
  serve, a reverse proxy, a tunnel). Request paths carry no IDs (§6.2), but whatever
  terminates TLS sees the `X-Rainshadow-Net` and `X-Rainshadow-Id` headers and, on every
  write, the bearer key in `Authorization`. The proxy must not log those headers (Caddy and
  nginx settings in the wiki's Run a server page, "Keep IDs and keys out of proxy logs"). A
  TLS-terminating service, such as a Cloudflare tunnel, holds a write capability for every
  network it fronts; a tunnel that passes TLS through (Tailscale Funnel) sees neither IDs
  nor keys.

### 6.7 Versions and upgrades

**Compatibility policy.** Clients and servers must not need lock-step upgrades. Once the
protocol settles, every change to the server API or the wire format keeps the old form working
for at least two releases after the new one ships. The server serves old and new forms, and
clients detect what a server supports (`/v2/info` `features`) and fall back. The old form is
removed only after that window. Local data dirs and server databases always migrate in place
and are never refused. Releases 0.2.73 to 0.2.94 (December 2026) broke this policy on purpose
while the protocol was changing quickly: each of API v3 and v4 needed the server and every
client to update together.

* `GET /v2/info` reports `protocol` (the API, [`PROTOCOL_VERSION`]) and, since 0.1, `version`
  (the server release). A client whose probe finds another protocol keeps the server offline,
  queues as usual and reports the mismatch once (`Event::Error`), naming which side to update.
* A client keeps each server's `version` (read when the server is first used, when it comes
  back after being unreachable, and about hourly; `Event::ServerUpdated` on change) and shows
  it. Every build on main releases the clients and the server images under one version, so
  the client's own update check (the newest GitHub release) also says when a server is behind;
  the client marks the network and names the release, and nothing else changes: an older
  server keeps working while the protocol matches.
* The database schema is numbered (`PRAGMA user_version`). A server applies the migrations it
  is missing at start, each in a transaction, after copying the database to
  `<db>.schema<N>-<unix time>.bak`; downgrading means stopping the server and restoring that
  copy. A database with a newer schema than the server knows is refused, never written.
  Released migrations are never edited, only appended.
* **Signed epoch mailboxes** (0.2.84: API v3, schema 3) changed the API without an overlap
  window, so clients and the server update together: a client refuses a server whose
  `protocol` differs (above), and the server refuses the old commit flag. Schema 3 adds a
  payload digest column to entries; stored entries, mailboxes and their seq counters stay as
  they are, and the old epoch mailboxes go quiet and expire. A data dir saved by an older
  client loads as it is: on open, each group's current epoch mailbox moves to the new ID,
  derived from the MLS group, which is at that epoch; the old one is kept as `legacy`
  (`GroupRec`) and read to its end once on the next sync, commits included, before the new
  one, then forgotten. If it holds a commit, the group follows it, and what was posted in the
  new mailbox of the same epoch is read as the previous epoch's late messages. Once a
  channel's legacy mailbox is read, its members republish the join slot in the new format;
  until then a joiner that finds the old format says so and waits.
* **Owner-bound KeyPackage stores** (0.2.94: API v4, schema 4) also changed the API without an
  overlap window. Schema 4 adds the `kp_stores` table; stored KPs stay. Stores from before
  have no row: they take claims without a token and no deposits, and expire within a `ttl`. A
  data dir saved by an older client loads as it is: on its first pass the client fills its
  new store, and it reads the member-wide Welcome inbox (and, for an hour after a rotation, the
  previous generation's) for 30 more days. An inviter whose claim on a device's new store
  finds nothing claims from that device's old store, and for a member with one device the
  member-wide one, and posts the Welcome to the member-wide inbox.
* A server that gets a new address (most often: it moved behind HTTPS) keeps its networks:
  `/server move <old url> <new url>` points a client's networks, pending joins and server list at
  the new URL, after checking that it answers as a rainshadow server and knows each network's
  write key (so it is the same server, not a typo or another one). Nothing has verified the new
  URL at that point, so the check never sends a key: the client asks `POST /v2/n/key/probe`
  with `kdf::key_probe(kdf::key_hash(key))`, a hash of the hash the server stores (§6.2), and a
  wrong or hostile host learns only that 32-byte probe. A server from before the probe (404)
  is refused with an error naming `--force`; `/server move <old> <new> --force` accepts
  the older check, `GET /v2/n/key` with the live key, for that one command.
* Releases are semver tags (`vX.Y.Z`); container images are tagged `X.Y.Z`, `X.Y` and `latest`
  (docker/README.md).

## 7. Networks

### 7.1 Create (`/network create <creation link> <name> [nick]`)

The server owner mints a single-use ticket and hands out the link it prints:

```
rainshadow://<host[:port]>/create?v=3&tls=<0|1>&t=<ticket>
```

1. Generate a member ID and a signature key. Create the MLS group with a random group ID.
2. Derive generation 0 from the new group's epoch (§4): `network_secret` and write key.
3. `POST /v2/networks {ticket, key_hash}` → the server network ID. If the ticket is refused
   nothing is kept locally.
4. Send app messages into the network group: `Nick{nick}` and a `StateSnapshot` (so
   later-added devices and the log are self-describing). Record myself as op locally.
5. Deposit 8 KeyPackages and a last resort into my device's KP store (§4) and start polling my
   Welcome inboxes.

### 7.2 Invite (`/network invite`, ops only) and join (`/network join <link> <nick>`)

```
rainshadow://<host[:port]>/join?v=3&tls=<0|1>&s=<invite_secret b64>&fp=<op fingerprint b64>
```

`v` is the client protocol (3). Links with another `v` are refused with "this link is from an
older/newer rainshadow". The link carries no server credential.

1. **Op:** generate `invite_secret`, derive the invite mailbox and the invite key (§4), and
   register the key for that mailbox with the network key (`PUT /v2/n/invite`,
   7 days). Store the invite locally (single-use) and poll that mailbox.
2. **Joiner:** parse the link and create a member ID, signature key and a **last-resort**
   KeyPackage (so staging a bogus Welcome doesn't consume it). Append
   `JoinRequest{key_package, nick}` to the invite mailbox with the invite key, and poll it.
3. **Op client (automatic while online):** on the first `JoinRequest`:
   * validate the KeyPackage (its member ID must be new to the network: §8.4a rejects a
     second leaf with an existing member ID, e.g. an op's, and one that belonged to a former
     member, §7.3). A KeyPackage whose capabilities lack the devices flag (§3.2) is refused
     with a notice to the op: that client would reject a member's second leaf and fork off.
     Every member also rejects a network Add of such a leaf;
   * `add_members` → commit to the network epoch mailbox (§8.4);
   * merge, then send a `StateSnapshot` as the **first app message of the new epoch**,
     followed by `ChannelMetaSnapshot` (§8.1a, if the directory has metadata) and
     `FormerMembersSnapshot` (§7.3, always);
   * append `JoinAccept{welcome, network}` to the invite mailbox, mark the invite used and
     revoke its key on the server (`DELETE /v2/invite`).
   Later requests are ignored. Expired invites (7 days) are dropped.
4. **Joiner:** on `JoinAccept`, stage the Welcome and **check that
   `fingerprint(welcome_sender().signature_key) == fp`** from the link and that the group
   uses 0x004D. Anyone holding the link can post a `JoinAccept`, so on a mismatch the joiner
   **ignores it and keeps waiting**. Then join and remember the Welcome sender as
   `snapshot_from`: **only that member's `StateSnapshot` is accepted** (another member racing
   a forged snapshot into the new epoch is ignored). The `network` from the `JoinAccept` gives
   the scope to read (it is not secret: it's useless without the write key). Until the
   snapshot is applied the joiner can't judge network commits (it doesn't know the ops) and
   has no write key, so it first processes the epoch's non-commit entries ("prescan") and
   holds back commits until the snapshot is in. Then send `Nick{nick}`, deposit 8 KPs, start
   polling the Welcome inbox and emit `Event::NetworkJoined`. Other members announce the
   newcomer when its `Nick` arrives (`--> bob has joined net`).

### 7.3 Network state

The state is built by applying network-group app messages in log order. A newcomer starts
from the `StateSnapshot{network_name, server_network, generation, network_secret, write_key,
nicks, ops, channels}`:

* nick table: `MemberId → nick`. On collision, the earlier claimant keeps the plain nick;
  later claimants are shown as `nick~abcd` (first 4 hex characters of their member ID);
* op set: the founder, plus `Op{member, grant}` messages from current ops (others ignored);
* channel directory: `ChannelAnnounce` / `ChannelRetire` (POC: any member may announce;
  `created_by` must equal the sender and `group_id` must be 16 bytes; only the creator may
  re-announce an entry, and only to change its topic; retire is ops-only). Entries are
  matched by `group_id`, not name: a re-announce carrying an older name still updates its
  entry. `ChannelUpdate` (§8.1a) renames an entry and sets its mode and group;
* generation, `network_secret` and write key: from the snapshot, then rotated by every
  removal (§7.4);
* former members: the member IDs whose last leaf a network commit removed (a kick, a leave,
  or the last device going). Kept by every member from the commits it merges, and given to a
  joiner by the adder's `FormerMembersSnapshot` right after the snapshot (accepted once, from
  `snapshot_from` only, merged with removals the joiner saw itself; a current member named in
  it is ignored). A network Add of a former member's ID is rejected (§8.4a): a new leaf under
  it would inherit the nick, the right to `Edit` their lines, and their reactions and read
  marks. The nick claim of a member who left is dropped at the same time, so a later claimant
  of that nick gets it plain (the name they were shown under is kept locally for the seams
  that still mention them). The one way back is the member's own recovery key (§3.3): a
  `Rejoin` it signed readmits the ID, and the member leaves this list. Clients from before this message don't know these IDs and would
  merge such an Add; the group then forks along release lines, as any new rule does.

Members are the leaves of the network MLS group.

KP stores: keep at least 4 one-time KPs and a last resort. Every 30 s, and right away after a
rotation (the store moved), a device reads its store's count (a signed request); below 4 it
tops up to 8, and it deposits a new last resort if the store has none, or if the one there was
handed out and the current one is over a day old. The private keys of a replaced last resort
are deleted 30 days later.

### 7.4 Removal, rotation and cascade

A network commit that **removes anyone** (a kick, or a member's own leave committed by
someone else), or a **rekey** (a network commit with an update path and no proposals, see
below), starts a new generation. Every member that merges it (the committer included)
derives, from the epoch the commit creates (§4):

* the new `network_secret`: KP stores and open-channel join slots move to IDs the removed
  member can't compute, and the device's next KPs name a new Welcome inbox;
* the new write key.

These are stored with the network record when the commit is merged (the exporter of a past
epoch is gone once later commits arrive, so they can't be recomputed). Nothing is sent: the
derivation *is* the distribution, and the removed member, not being in the new epoch, can't
do it.

**Key rotation on the server.** Every member that merges such a commit (committer first,
right after its append won) calls `POST /v2/n/key {next_hash}` with the *previous* key.
The server adds the new key hash (if new) and, the first time the previous key gets a
successor, starts that key's grace period (300 s, for writes already in flight); repeating
the call is harmless, and more successors may be added later. After the grace the previous
key, which the removed member holds, can't write anymore; for 7 more days it can still
register a successor (the **rekey window**), so honest members who were offline can always
recover (below). A client whose write is refused syncs the network log (it may be behind) and
retries with the newer key.

The server can't check MLS, so it can't tell an honest rotation from a member registering a
key of its own; the rules above choose availability (no member can lock the others out by
registering first) over ex-members' writes (see "Key squatting", §14). Signed epoch mailboxes
(§6.2) don't change this: the epoch keys the server could check a rotation against are those
of the epoch the removal commit is posted in, which the removed member holds, and nothing the
server sees says which later epoch follows that commit. One more case: an
insider can register a successor *without* any removal, which would let everyone's current
key expire. So clients ask for their key's status every 30 s
(`GET /v2/n/key` → `KeyStatus{valid, expires_in}`), and also whenever a write is
refused. If the current key is in grace or expired and the client knows of no newer
generation (after syncing the network log), it waits a random 0–10 s, checks again, and
commits a **rekey** (a network self-update), which starts a new generation for everyone; it
registers the successor with the old key, which is still in its rekey window.

**After a rotation** each member: tops up its KP store at the new address, naming a new
Welcome inbox; keeps reading its earlier inboxes (§8.5), where a lagging inviter that claimed
from the old store may still deliver;
and, for each open channel it's in that isn't invite-only (in the directory or by its lock,
§8.1a), republishes `JoinInfo` at the new join slot if nobody has yet.

**Cascade.** A member removed from the network must also leave every channel and query, or
they would keep reading those. **The committer of the removal cascades at once:** right
after its network commit landed (`/network kick`), it commits the removal of the member's
leaves from every channel it is in, in the same call, so the removed member reads nothing
sent there after the kick. The ordering rule of §8.5 makes this safe: the cascade commit is
appended after the network removal, so every validator has seen that removal before it
judges the cascade. After every network sync, each member also looks at its channels: a leaf
whose member ID is no longer a network member is removed by a commit (§8.4a allows any
member to commit that); this covers channels the committer isn't in. To avoid a stampede, a
member waits `10 s + 5 s × rank` after first noticing (rank = position of its member ID
among the channel's remaining members, sorted), then commits if the leaf is still there.
Queries whose peer is gone are dropped locally (a query is two members; nobody needs to
commit).

**Leaves that never finished joining.** A joiner whose inviter went away between the Add
commit and the `StateSnapshot` (§7.2) never gets the network secret, never sends its `Nick`,
and never speaks; its leaf would stay in the network group (the joiner itself recovers with
a fresh invite). Every member remembers when it saw a new member ID added without a nick
(`silent_since`; only Adds it witnessed count, since a leaf that was already there when it
joined may have said its nick in an epoch it can't read). An op's client removes a leaf that
is still nickless `GHOST_LEAF_MS` (10 minutes) later, which starts a generation like any
removal. Two ops may both try; the first commit wins and the other finds nothing to remove
(§8.4). A joiner that comes back after the deadline sees that it was removed and joins
again with a fresh invite.

What an ex-member keeps: what they saw before (names, members, history), the server network
ID, and the old IDs, which go quiet and expire. Not: anything sent after the removal, the new
KP store or join slot IDs or the inboxes new KPs name (so no open-channel GroupInfo, and no
invitation timing beyond the inbox of a KP they claimed while a member, for the few days it
was current), or the ability to write anything.

### 7.5 Network kick (`/network kick <nick> [reason]`, ops only)

An op commits the Remove of the member's network leaf (§8.4a: removing someone else from the
network is ops-only). That starts a generation (§7.4); the cascade takes them out of channels
and queries. The reason, if any, is sent as chat in the network buffer after the commit
landed, like `/kick`. You can't kick yourself (`/network leave`).

## 8. Channels, queries, messages

### 8.1 Open channels

* **Create** (`/join #new` when it's not in the directory): new MLS group. Its
  `join_secret` is derived from the current `network_secret` and the group ID (§4), so it
  moves with every rotation (§7.4). Publish `EpochJoinInfo{group_info, epoch, member_key,
  join_key, epoch_seal}` to the join slot: the epoch's public member key, the seed of its join
  key (§4) and its seal key. Then send `ChannelAnnounce{name, topic:"", created_by,
  group_id}` in the network group.
* **Join** (`/join #existing`; a bare `#name` always means the open channel, even while I'm in
  secret channels of that name, §8.2a): read the join slot. Every network member can overwrite it, so
  refuse unless the GroupInfo's group ID equals the directory's `group_id`, its
  ciphersuite is 0x004D, its group label (§8.2) is `Channel{closed: false, ..}`, and every
  leaf of the group is bound (§3.1). The label's name is not compared: a renamed channel
  keeps the label of its first name (§8.1a), and the check never added anything, since
  whoever can forge a group with the directory's group ID also chooses its label. Refuse
  up front if the entry is invite-only, and refuse a GroupInfo whose group carries the
  invite-only lock (§8.1a): its members would reject the join. A slot that still holds
  `JoinInfo` from a release before 0.2.84 is refused with a message that a member must come
  online first (they republish it, §6.7). Build the external commit (OpenMLS adds a Remove of
  my own old leaf if I was already in, "resync"), seal it with `epoch_seal`, and append it to
  the epoch mailbox the two keys name, signed with the join key (§6.2).
  * Earlier entries in the mailbox (any seq below mine): the joiner can't decrypt them, but it
    can open their envelopes and read the MLS content type. It skips what isn't a commit, rules
    out junk (bad seal, not MLS, wrong group ID or epoch in the clear header), and treats any
    other commit as a lost race: drop the group, refetch the slot, retry (up to 5 times, with
    backoff). Same on 409 (the mailbox's external-commit cap); if the last attempt got 409,
    the joiner is told the channel isn't taking joins right now, to try again later or ask
    someone in it for an `/invite` (see "Full join cap" below). Since only holders of the
    epoch's keys can post there, a junk commit that makes a joiner back off can only come
    from a member of the channel or another network member (§14, H2-residual).
  * Otherwise: I'm at the next epoch. Republish the join info.
* **Republish rule:** whoever authors a commit to an open channel republishes the join info
  right after the merge.
* **Full join cap** (`engine/joinheal.rs`): the server takes at most 16 join-signed entries
  per epoch mailbox (§6.2), and every network member holds the join key, so one can fill the
  cap with entries members reject and stall external joins. Members can't tell which entries
  were join-signed, so a member that rejected 16 entries in an open channel's current epoch
  takes the cap as full. After a delay it commits an update of its own leaf, which moves the
  channel to a fresh epoch mailbox with an empty cap, and republishes the join info. The
  delay is 1 minute, doubled for each epoch in a row that ended with a full cap, at most 64
  minutes, plus 30 seconds for each member ranked before it in the channel (by member ID, up
  to 8). The first member in line who is online heals; the commit is built only while the
  channel is still at the full epoch, so the others find nothing to do. A flood therefore
  forces at most one commit per delay, and an epoch that ends without a full cap resets the
  doubling. The heal is an ordinary update commit, which clients without this rule merge
  like any other. State: `NetworkRec::join_floods`, empty in older data dirs.
* **Membership check:** members validate an external join *before* merging it (§8.4a): the
  group must not carry the invite-only lock (§8.1a), the joiner must be a bound network
  member, and the commit may contain nothing but ExternalInit and the joiner's own resync
  Remove. A rejected join is simply skipped; nothing to evict.

### 8.1a Managing listed channels (`/rename`, `/mode`, `/group`)

The entry's creator (`created_by`) or a network op, while in the channel, can change a
directory entry with `ChannelUpdate{group_id, name?, invite_only?, group?}` in the network
group (absent fields stay as they are; `group: ""` clears it). Receivers apply it in log
order, whole or not at all, only if: the entry with that `group_id` exists, the sender is its
creator or a current op, a new `name` is valid, normalized and not the name of another entry,
and a new `group` is valid (1–32 bytes, no control or bidi/format characters, no outer
spaces). Everyone thus ends up with the same directory.

* **Rename** changes the entry's name. Nothing in MLS changes: the group label keeps the
  channel's first name and is never compared to the directory name; listed channels are
  bound to their entry by `group_id` everywhere (join §8.1, Welcome §8.2, kick rights §8.4a,
  topic). A channel is its group (§8.2a), so nothing moves locally: the buffer, its history
  and queued messages stay where they are and only the displayed name changes; the UI gets
  `Event::BufferRenamed{from, to}` with `from == to.id`. A secret channel of mine with the new
  name is no clash: it keeps showing its tag. The old name is free for a new channel. Secret
  channels can't be renamed (they have no entry; their label is their only name).
* **Invite-only** (`/mode invite`; `/mode open` undoes it) keeps the channel listed but
  stops self-joins: `/join` refuses it, and **nobody publishes its GroupInfo** while it is
  invite-only (the republish rule of §8.1 is suspended). Members add people with `/invite`
  (§8.2's procedure). The directory alone can't enforce this: the mode lives in the network
  log and joins and commits in the channel log, so members can't agree on where a
  `ChannelUpdate` falls among the channel's commits. A member that commits before its client
  has seen the update would republish the GroupInfo, and a rule rejecting external joins by
  the directory's mode would fork the members who disagree. So the mode also lives in the
  channel group, as the **invite-only lock** (`engine/invite_only.rs`).
  * **The lock** is a GroupContext extension of type `0xF2C7` with an empty body. A channel
    carrying it has exactly these GroupContext extensions: its label, byte-identical; the
    lock; and `RequiredCapabilities{extensions: [0xF2C5, 0xF2C7]}`, which MLS needs before
    it accepts a GroupContextExtensions proposal with types of its own. Lifting it leaves the
    label and `RequiredCapabilities{extensions: [0xF2C5]}`.
  * **Setting and lifting.** After sending the `ChannelUpdate`, the toggler commits a
    GroupContextExtensions proposal that sets the lock (`/mode invite`) or lifts it
    (`/mode open`, after which it republishes JoinInfo). Only the channel's creator or a
    network op may commit one, the same people who may kick (§8.4a); in a secret channel
    nobody may. The update goes out first and members read the network log before they judge
    a channel commit (§8.5), so whoever merges the lock commit has seen the update too.
  * **What it does.** Every member rejects an external commit to a locked group (§8.4a). The
    lock is part of the group state, so all members agree, and a rejected join forks nobody.
    A member merges the lock before it can commit at a later epoch, so it doesn't republish
    the GroupInfo whatever its view of the directory. Its commit also moves the group on, so
    the GroupInfo left in the join slot is for a dead epoch: an external commit built from
    it lands in a mailbox whose first valid commit is already merged, and is ignored. A
    GroupInfo of a locked group that reaches the slot anyway (from a client that predates
    the lock) can't be used: `/join` refuses it, and members reject the commit.
  * **Older clients.** MLS lets a group carry an extension only while every leaf lists its
    type in its capabilities, and admits new leaves (Adds, external joins) only if they do.
    So a client from before the lock is never in a locked group and never judges a lock
    commit: there is no gate to flip. Until every leaf of a channel lists the type, the
    toggler commits an update-path-only commit instead, as before the lock, and is told
    whose clients hold the lock back. In that state the channel is invite-only by the
    directory alone, and a commit by an older client can still reopen it until the next
    commit by a current one. Inviting a client from before the lock to a locked channel
    fails with a clear error: its KeyPackages don't list the type.
  * **Upkeep.** After each poll, a current client brings the lock of each listed channel it
    is in in line with the directory: in an invite-only channel without the lock, it
    refreshes its own leaf if that doesn't list the type yet (an update-path-only commit
    with current capabilities); the creator or an op sets the lock once every leaf lists
    it, and lifts it from a channel the directory says is open. Clients from before the lock
    filled new stores when owner-bound stores came (0.2.94, §6.7), so inviters claim
    KeyPackages that a locked channel admits.
  * **Not done:** rotating the join secret. Under the lock it adds nothing, since members
    reject joins whatever GroupInfo is in the slot. Without the lock it can't help, because
    a client from before the lock derives the slot from the network secret itself.
* **Group** is a free-text sidebar section shared by every member (Discord-style categories);
  clients list ungrouped channels first, then each group.

Newcomers start from the `StateSnapshot`, whose `ChannelAnnouncement`s can't carry mode or
group, so the adder sends `ChannelMetaSnapshot([{group_id, invite_only, group}])` right
after it (only if any entry has metadata). A joiner accepts one, only from `snapshot_from`,
only after applying the snapshot, and keeps only entries for group IDs in its directory.

`ChannelRetire` drops an entry's metadata with it.

### 8.2 Secret channels (`/join #name secret`, alias `+s`) and the group label

**Terminology.** The channel kinds are **open**, **invite-only** (listed, §8.1a) and **secret**
(IRC `+s`, this section). Secret was formerly called *closed*: the wire format and stored data
still say `closed` (`Channel{closed: true}`, the `closed` fields), and `/join #x closed` and
`+i` are still accepted.

A secret channel is not announced, has no join slot and no join secret, so no GroupInfo of it
is ever published. Only members can add people. `/invite <nick> [#chan]` (any member; also
works for open channels, same path):
1. claim one KP from each of the target's devices' stores (§3.2) and check it is bound to the
   target (§3.1); skip up to 4 that aren't (`NoKeyPackages` if none is left);
2. commit Add (§8.4);
3. append `GroupWelcome{welcome}` to the inbox each claimed KP names (§4).

**Group label.** Every channel and query group carries a GroupContext extension of type
`0xF2C5` (private-use range) holding `postcard(GroupLabel)`, with
`GroupLabel = Channel{name, closed} | Query | Devices` (`Devices`: a member's own devices,
§3.2) (`rainshadow_proto::label`; decoding is strict,
trailing bytes are an error). The creator sets it in `MlsGroupCreateConfig`; nothing can change
it afterwards, because the only GroupContextExtensions proposal honest clients accept sets or
lifts a listed channel's invite-only lock and keeps the label byte-identical (§8.1a, §8.4a). The network group
has none. Being part of the GroupContext, the label is bound into the key schedule, so every
member agrees on it, and a Welcome claiming another label for an existing group is just a
different (fake) group, subject to all the checks below.

The invitee reads the label from the staged Welcome and accepts only if: the sender and every
leaf are bound (§3.1), no member ID appears twice, the ciphersuite is 0x004D, the label
decodes, and then
* `Channel{name, closed}`: `name` is a valid, normalized channel name and the group ID is 16
  bytes. With `closed: false`, the group ID must be a directory entry's (review H4), and the
  channel takes that entry's (current) name, since a renamed channel keeps the label of its
  first name (§8.1a); an open label for a group not in the directory is ignored (it would be a
  fake channel). With `closed: true`, the group ID must not be a directory entry's; the name
  needs nothing from the directory: it may be a listed name or one of my channels' names,
  because a secret channel is shown with its tag and so can't pass for either (§8.2a).
  **A Welcome is never refused because I'm already in a channel of that name**: a refusal
  would tell the inviter so (§8.2a).
* `Query`: §8.3.
* no label, or garbage: ignored.

**Why in MLS, and not HPKE to the KeyPackage.** In v1 the label sat next to the Welcome in
the envelope, sealed only with a key derived from `network_secret`, so every (ex-)member could
read who was invited to which `+i` channel, or got a query, and when (review M1). The Welcome
already encrypts its GroupInfo (and so the GroupContext) to the invitee's KeyPackage init key
(X-Wing HPKE), so a GroupContext extension gets exactly that protection for free, needs no new
crypto or key handling, and additionally makes the label a group-wide fact instead of the
inviter's claim: a member can no longer tell an invitee a different name for the same group.
HPKE-encrypting a separate label to the claimed KeyPackage would protect the label equally
but keep it an unauthenticated per-invite claim, and needs the KP private key looked up and
used before OpenMLS deletes it. The cost: every leaf must advertise the extension type, so v1
KeyPackages and groups don't mix with v2 (hence the version bump).

**Name clashes** don't exist as such: channels are groups, and names only labels (§8.2a).
* Creating an open channel needs the name to be free in the directory (and refuses it if I'm
  already in an open channel of that name, e.g. one an op retired from the directory).
* Creating a secret channel always makes a new one, whatever its name: in the directory, or
  shared with secret channels I'm in.
* Someone (who can't know) may announce an open channel with the name of my secret one, or
  rename a listed channel to it (§8.1a). The directory accepts it, and nothing happens to
  mine: it keeps its members and can still be invited to, `/list` shows both (the secret one
  with its tag), `/join #name` joins the listed one next to it, and a topic set in the secret
  channel never updates the directory entry (that requires the entry's group ID to be the
  channel's own).
* A secret channel can't be renamed: the way out is a new secret channel with another name.
  (Listed channels can, §8.1a.)

*Why the directory rule for secret labels was dropped.* Up to now a Welcome with a secret
label for a directory name was refused, so that a fake secret `#general` couldn't pass for the
listed one. With tags it can't: it shows as `#general~x7c2mq`, not `#general`. Keeping the
rule had costs and no remaining benefit: a later open channel (or a rename) to the same name
cut my secret channel off from new members, and creating a secret channel with a listed name
was refused. (The rule was never an oracle, since it depends only on the directory, which the
inviter knows; the "already in a channel with that name" refusal was, and is gone too.)

Who may add: any current member (§8.4a: a channel Add only needs a bound invitee, and only
members can commit to the group). Non-members can't, since they hold no epoch secrets and
secret channels publish no GroupInfo to join externally.

### 8.2a Channel identity and display names

A channel **is** its MLS group. The group ID is the identity everywhere on the client: buffers
(`BufferId::Channel{network, id}`), `state.json` records, history files (§9), outbox entries
and every lookup. Any number of channels may share a name: an open one and secret ones, or
several secret ones. The name is the group label's (§8.2), the same for every member.

**Display names.** Open channels show the bare `#name`: the directory keeps open names unique.
Secret channels always show `#name~<tag>`:

```
tag = lowercase base32 (RFC 4648 alphabet, no padding) of SHA-256("rainshadow/v2/chan-tag" || group_id)
display = name || "~" || tag[..6]          e.g. #closed~k3f9qa
```

(`rainshadow_proto::chantag`; 52 characters, 6 shown, `~` is never part of a channel name.)
Derived from the group ID alone, so every member shows the same name, and **a secret
channel's displayed name never depends on which other channels you are in**: no
"suffix only on collision", which would leak through screenshots, pastes and mentions that I
have (or had) another channel of that name.

**Silent local extension.** If two of *my* secret channels share the name *and* the shown
characters of their tags, both show a longer prefix of their own tags, git-style: one
character more than the longest prefix they share (`chantag::tag_lens`). This changes only
my display of those two channels; nothing is refused or announced. By chance it needs a
30-bit collision; an inviter can grind one on purpose (about 2^15 group IDs for some pair, 2^30
to hit a given channel of mine), which makes my display of my channel one or two characters
longer. That is visible only on my screen and tells the inviter nothing.

**Secret vs listed + invite-only.** Both are joined only by invitation; they differ in what the
network knows and in how they are named:

| | Secret (`/join #x secret`, §8.2) | Listed, invite-only (`/mode invite`, §8.1a) |
|---|---|---|
| In the directory | no: name, topic, existence hidden from non-members | yes: name, topic, mode and group visible to every network member |
| Group label | `Channel{closed: true}` | `Channel{closed: false}` (a listed channel whose mode says invite-only) |
| Shown as | `#x~tag`, always | `#x` (directory names are unique) |
| Name unique on the network | no, any number may share it | yes |
| Rename, regroup, reopen | no | creator or a network op |
| Join slot | none, ever | exists; its GroupInfo is left stale while invite-only, and the group's lock makes members reject external joins |
| An invitee checks | the group ID is not a directory entry's | the group ID is the directory entry's; name taken from the entry |
| Kick rights | network ops | network ops and the entry's creator |

The kind is fixed for a group's lifetime (the label can't change, §8.4a): a secret channel
can't be listed later, nor a listed one made secret; making a listed channel invite-only hides
nothing it had already published.

**Input** never changes what is shown. Commands that name a channel (`/msg`, `/invite`,
`/kick`, `/join`, buffer switching) accept, among my channels in the network
(`Client::resolve_channel`):
* `#name~tag` with any prefix of the tag of at least 6 characters, matched against the full
  tag; it must match exactly one of my secret channels named `#name`;
* a bare `#name` when it is unambiguous: my open channel of that name, or else my only secret
  one.

Ambiguous input is an error listing the candidates by their display names
(`ClientError::AmbiguousChannel`). `/join #name` (bare) always means the open channel `#name`
(joined, or created if it's not in the directory), even when I'm in secret channels of that
name; `/join #name~tag` switches to one of mine; `/join #name secret` always creates a new
secret channel.

**Never leaves the channel group:** the secret channel's name, label, topic, member list and
messages. Not in the directory, the `StateSnapshot`, any network-group app message, the
network buffer of anyone outside it, or any server-visible object. Tested in
`adversarial_tests.rs` (`m1_*`) and by the HTTP end-to-end server-DB scan.

### 8.3 Queries (`/query <nick>`)

Claim one KP per device of the peer (bound, §3.1) and create a 2-member group labelled
`Query` (§8.2) with a Commit adding them. Deliver `GroupWelcome{welcome}` to the inboxes their
KPs name. After
that, the only Adds are a member's own devices (the sweep, §3.2). A `Query`-labelled Welcome is
accepted only if its leaves are exactly two members, me and the other one, all bound, and the
sender is the other one or one of my own devices. **One query group per peer, the same on
every device of both members:** when a Welcome offers a second group with a peer I already
have a query with, the group with the **lower group ID** wins, whoever created it and
whoever delivered the Welcome; the loser is deleted locally (the buffer, which is per peer,
stays). This is the one rule every party can evaluate the same way from what it has: a
Welcome from my own device may be the creating commit or a sweep (§3.2) into a group the
peer made, so neither the sender nor "I created mine" tells who made which group. It makes
two of my devices that open the same query at once converge (both deliver Welcomes to the
peer's devices and to mine; everyone keeps the lower ID, and the sweep brings stragglers into
it), and it still settles both members opening at once. A peer can make my client switch to
a new group of theirs by choosing a lower ID: a nuisance within a conversation they are
already party to, not a gain. A Welcome for a group ID I already hold is ignored.

**Closing a query** (`/part`, `/close`) hides its buffer on this device and marks what's in
it read. Nothing is sent and the group is kept: I stay a member, keep polling its mailbox
and keep its history. A new message in it (from the peer, or from another device of mine)
shows the buffer again with only the new lines unread, and `/query` with that peer reopens
it into the same group. Clients used to delete the group on close (#52). That left the peer
writing into a group I no longer held, and my next `/query` made a new group with a random
ID that the peer's client could ignore under the lower-ID rule above, so the two sides
could talk into different groups. Closing is per device: my other devices keep the query
open. It works offline. A peer whose older client already deleted its group can't be
reached through the old one until one side opens a new group with a lower ID.

### 8.4 The commit procedure (all groups)

1. Sync, then build the commit at epoch *e* (pending). **Check it against §8.4a first**; a
   commit honest peers would reject is never sent (it would fork us off the group).
2. `append(mailbox(e), seal(Mls(commit)))`, signed with the epoch's member key (§6.2), like
   every other append of mine to the mailbox.
3. **Appended right after what I synced** (`seq` = my cursor + 1): `merge_pending_commit` and
   switch to mailbox(e+1). Then publish follow-ups: join info, Welcome delivery,
   `StateSnapshot`.
4. **Appended after entries I haven't read:** the server doesn't say whether any is a commit,
   so process mailbox(e) up to my seq. If one of them is a valid commit it won: it gets
   merged (which discards my pending commit), and I rebuild and retry. If none is, mine is
   the first valid commit: merge it as in 3.
5. **409**: only join-signed appends are capped, so a member doesn't get one; if a server
   answers 409 anyway, `clear_pending_commit`, back off, retry. Give up after 5 attempts with
   an error.

### 8.4a Authorization rules (checked before merging any commit)

Pure functions in `rainshadow-core/src/policy.rs`; the inputs (ops, directory, network leaves)
come from the shared logs, so honest clients agree.

| | Network | Channel | Query |
|---|---|---|---|
| Add | ops add a new member ID (one leaf); any member adds a leaf with **its own** member ID (a device, §3.2); an existing member's ID by anyone else: never; a former member's ID (§7.3): never; **except** a leaf whose key a `Rejoin` permission signed by that member's recovery key names (§3.3): anyone but the member's own devices may add it, and the same commit must remove every other leaf of that member | added leaf must be bound (§3.1) | the creating commit (lone creator adds the peer's bound devices), then only the committer's own devices |
| Remove someone else | ops only; **or** a leaf of a member being readmitted by `Rejoin` in the same commit (§3.3) | network ops or, in an open channel, its creator (from the directory entry with this group ID; secret channels have no creator here); **anyone, if the removed leaf is no longer bound** (its member left the network or that device was removed: cascade, §7.4) | anyone, if the leaf is no longer bound |
| Remove yourself, or another device of yours (`/part`, `/device remove`) | anyone may commit a self-remove; a member may remove its own leaves, but while its binding has gating on (§3.3) another of its leaves only with an `Unlink` permission naming that key (ops included) | same | same |
| External commit | never | not while the group carries the invite-only lock (§8.1a); joiner bound; only ExternalInit + its own resync Remove | never |
| Update path | must keep the committer's credential **and** signature key | same | same |
| GroupContextExtensions | rejected | only in a listed channel, by network ops or its creator, and only setting or lifting the invite-only lock in its one accepted form, the label byte-identical (§8.1a) | rejected |
| Update / PSK / ReInit / custom proposals | rejected | rejected | rejected |

In every group, no signature key may end up on two leaves; a query ends with at most two
member IDs; a devices group (§3.2) holds one member's leaves only, added and removed by that
member's devices (or cascaded when unbound). Every encryption key the tree holds after the
commit (leaf and parent nodes) must be an X-Wing public key of 1216 bytes
(`rainshadow_core::treecheck`); the same holds for every KeyPackage claimed or received and
for the trees in Welcomes and join-slot GroupInfos. Ops and the channel creator above are
rights of *current* network members: a kicked op or creator has none, from the commit that
removed them.

Rejecting every other GroupContextExtensions proposal is also what keeps a group's label
(§8.2) fixed for its lifetime.

**Standalone proposals** are stored only if they are a member's own Remove/SelfRemove;
anything else (a member proposing to remove someone, a GCE...) is ignored, so honest clients
never auto-commit a change on someone else's behalf. The auto-commit after a poll pass
therefore only ever covers self-removes, plus the cascade of §7.4, which removes only leaves
that are no longer network members (a fact every member can check).

### 8.5 Receiving / polling

For each group, a client polls the **current** epoch mailbox and, for 60 s after an epoch
change, the previous one (late app messages). Entries are processed in seq order:
* `Mls` PrivateMessage app → decode the `AppMessage` and apply it. The sender is the leaf at
  the message's leaf index, **only if** that leaf's member ID equals the credential OpenMLS
  verified the signature against (for a past-epoch message, the leaf of *that* epoch): a late
  message from a leaf that has since been blanked and reused is dropped, never shown as the
  index's new holder's;
* commit → merge and advance (mailbox(e+1) is read from `after=0`);
* proposal → store it only if it is the sender's own removal (§8.4a); the first member to see
  it commits the pending proposals (§8.4);
* anything undecryptable, malformed or rejected by §8.4a → skipped and logged (no error
  event: anyone with a mailbox's seal key can append junk).

Skip **own entries:** a client can't decrypt its own PrivateMessages. Remember the seqs your
own appends got per mailbox and skip them, using the local echo instead. Cursors (last seq
seen) persist per mailbox.

Also poll per network: my Welcome inboxes (every inbox my KPs named in the last 30 days, §4,
and, for 30 days after upgrading from before 0.2.94, the member-wide ones), invite mailboxes
for my unused invites, and (while joining) the invite mailbox I posted to.

**Network before channel commits.** Channel and query commits are judged against the network
(binding, ops, and since v3 who is still a member). Before processing a channel or query page
that holds a commit (by the MLS content type inside the envelope; the server doesn't flag
commits), a client must have read the network log to its end **at a time after
that page was fetched**; if it hasn't, it reads the network again first. A cascade commit is
appended after the network removal it follows, so every validator has seen that removal.

### 8.6 App messages (`rainshadow_proto::app`)

`AppMessage{nonce, ts_ms, body}` (postcard). Bodies:

* `Privmsg{text, reply_to}` and `Action{text, reply_to}`: `reply_to` is the `+reply` parent.
* `Edit{target, text}`: accepted only from the original sender.
* `Reaction{target, emoji, remove}`.
* `Topic{topic}`: POC, any channel member.
* `Part{reason}`: sent before leaving.
* `File(FileShare)`: a shared file (§8.8); appended after v2.
* `WakeCap(WakeCap)`: any group; wake me for this group, or stop (§8.9). Appended after v2.
* `EpochSeen(Vec<EpochSeen>)`: network group and open channels only; the epochs the sender is
  at in the other groups the recipients can check (§8.11).
* Channels only (§8.12): `Hook(HookAnnounce)`, a webhook made here (or announced again for a
  newcomer, or after the maker took it back); `HookKey(HookRotate)`, a delegated-key link
  (no longer sent; taken if it extends the chain); `HookRemove{hook_id}`; `HookAsk{hook_id}`,
  the sender gets entries for a hook it doesn't have (appended after `HookRemove`).
* `Bot{about}`: network group; the sender is a bot (§8.13).
* `Activity{text, thread}`: channels and queries, from bots only; what the bot is doing
  right now, never stored (§8.13).
* `Avatar(Avatar{image, set_ms})`: network group; the sender's picture (§8.14). Appended last.
* Network-only: `Nick`, `ChannelAnnounce`, `ChannelRetire`, `Op`, `StateSnapshot`,
  `ChannelUpdate`, `ChannelMetaSnapshot` (§8.1a), `FormerMembersSnapshot` (§7.3; appended
  after v3), and for recovery (§3.3) `RecoveryCapable`, `RecoveryBinding`, `RecoveryAuth`,
  `RecoverySnapshot`; devices-group only: `RecoveryAccount`.

Sender = the member ID from the authenticated MLS credential of the message, accepted in
channels and queries only if the sender's leaf is bound (§3.1). Message ID per §4.

**Length caps** (bytes; longer remote messages are dropped on receipt, own ones refused):
text / edit 4096, topic 390, part reason 390 (dropped if longer), reaction 32, 32 distinct
reactions per message, bot activity line 64. Network names from a snapshot are stripped of control and
bidi/format characters and truncated to 64 bytes.

**Threads:** the reply graph within one buffer; `reply_count` counts transitive replies.
`/thread <prefix>` opens a thread view.

### 8.7 Parting

`/part` sends `Part{reason}`, then `leave_group` (self-remove proposal), then deletes local
group state. Others commit the proposal. Closing a query is local only in the POC.

### 8.8 Shared files (`/attach`, `/save`; no server or protocol bump)

Pictures, documents, anything up to **64 MB** (`files::MAX_FILE_SIZE`, decimal), in channels
and queries. Code: `rainshadow_proto::files` (normative), `rainshadow-core/src/files.rs`.
The server is unchanged: chunks are ordinary sealed blobs in ordinary slots of the network's
scope, written with its write key like any network write (§6.3); the IDs below are inner IDs.
A member removed later can't write chunks any more, and can only find the chunks of files
whose message they saw while still in the group.

* **Secret:** the sender draws 32 random bytes per file. Nothing else keys the file.
* **Chunks:** the file is cut into chunks of `CHUNK_LEN` = 768 KiB − 64 bytes. Chunk *i*
  (0-based) goes into the slot and under the seal key `chunk_keys(secret, i)`: the §4 static
  derivation (PRK = HKDF-Extract(`rainshadow/v1/static`, secret)) with info
  `rainshadow/v1/mailbox/file` / `rainshadow/v1/seal/file` followed by `u32be(i)`. The blob is
  `seal(Payload::FileChunk(bytes))` (§5; `FileChunk` was appended to `Payload`). A full chunk
  pads to exactly 3 × 256 KiB, the largest bucket under the 1 MiB cap, so every full chunk
  looks the same; the last one is padded to its bucket like any blob. An empty file has no
  chunks.
* **Message:** `AppBody::File(FileShare{name, mime, size, secret, sha256, caption, reply_to})`,
  appended to `AppBody` (clients from before it skip it, §8.5). It is the only place the secret
  exists, so only the group can find or read the file. Receivers drop it unless `name` is
  already sanitized (no `/ \ :`, control or bidi/format characters, no leading dots, ≤ 255
  bytes), `mime` is a plausible `type/subtype` (≤ 127 bytes), `size` ≤ the limit and the
  caption ≤ 4096 bytes. The caption is the line's text: it can be edited (§8.6) and searched,
  as can the file name; replies and reactions work as on any line.
* **Upload:** chunks first, up to 4 at a time, then the message. The upload needs the server
  (offline: an `Offline` error, nothing posted); the message itself goes through the outbox.
  Neither client holds the engine lock during a transfer, so polling goes on.
* **Download:** the chunk count follows from `size`. Each chunk must open with its own key and
  have exactly the expected length; then the whole file must match `sha256`. A missing slot
  means the server dropped it (TTL, §6.4): "no longer on the server".
* **Local copy:** every file I send or open is kept as `files/<hex>.bin` in the data dir (§9),
  where `<hex>` = `SHA-256("rainshadow/v1/file-cache\0" ‖ secret)[..16]`, so a file outlives the
  server's TTL once seen. These are private files like history (encrypted at rest, §9.1).
* **Saving** (`/save`, the app's Save) writes under the sanitized name into a directory
  (default `~/Downloads`), adding ` (1)`, ` (2)`… instead of overwriting, and on macOS tags
  the result `com.apple.quarantine` so Gatekeeper checks it like a browser download; if the
  tag can't be set, the save is reported as failed and nothing opens. Files are created
  with `create_new`, so a planted symlink is never followed. Neither client runs a received
  file; "Open" (TUI `/open`, the app's Open) hands a saved file to the OS's default app only
  if its type is one the OS renders itself (`OPENABLE_EXTS`: PDF, plain text, PNG, JPEG,
  GIF, WebP, BMP, MP3, M4A, AAC, WAV, FLAC, MP4, MOV, M4V), and refuses other types. Formats
  whose default handler is macro-capable or third-party code (office documents, RTF, EPUB,
  HEIC, TIFF, Ogg, WebM, Matroska) can be saved but not opened from rainshadow.
* **Inline images (app):** shown only if the bytes sniff as PNG, JPEG, GIF or WebP (magic
  bytes, whatever `mime` says; never SVG), the file is at most 16 MB, and the header states a
  size of at most 8192 px on a side and 8192² px in all (`files::image_dimensions`; a
  20000 × 20000 PNG is a few KB on the wire and 1.6 GB decoded). Anything else is shown as a
  file card. Such images are fetched when their line scrolls into view; the phone apps also
  downsample to 2048 px on the long side before drawing.

What a network member outside the group learns: nothing (no slot ID or key without the
secret). What the server learns: §13.

### 8.9 Notifications (`rainshadow_proto::wake`, `engine/wake.rs`, `rainshadow-push`)

Optional, per device. The iOS and Android apps ask to be woken; every client wakes others.
Design and threat analysis: `docs/design/proposals/notify/PROPOSAL.md` (the sender-wake
design) and `docs/design/proposals/notify-android/PROPOSAL.md` (addresses other than APNs).

* **Relay.** `rainshadow-push`, one per app publisher (only the holder of the app's APNs key
  and Firebase account can push through them), serving every rainshadow server. It holds
  X-Wing key pairs with IDs 0-255 (32-byte seeds) and one VAPID key (P-256, RFC 8292); the
  app is built with the relay's URL, key ID and public key, and (Android) the VAPID public
  key.
* **Address.** A device is reached at a `PushAddress`: `Apns{token, env}` (iOS),
  `Fcm{token}` (Android with Google Play services) or `WebPush{endpoint, p256dh, auth}`
  (Android through UnifiedPush, or anything else that speaks Web Push, RFC 8030/8291).
  Tokens are at most 256 bytes; an endpoint is `https://…` of at most 320 bytes; `p256dh` is
  an uncompressed P-256 point (65 bytes) and `auth` 16 bytes. Its **key** is the token or
  endpoint bytes: what the relay's rate table and bad-address pause key on, and what proves
  the publisher at retraction. Only the device and the relay know it.
* **HPKE** everywhere below: RFC 9180 base mode, KEM X-Wing draft-06 (`0x647a`), HKDF-SHA256,
  ChaCha20-Poly1305; sealed form `enc (1120) ‖ ciphertext`.
* **`WakeCap{cap, tier, notify_pk, level, expires_ms, relay, senders}`** (app message, any
  group). `cap = key_id ‖ HPKE-Seal(relay key, info "rainshadow/v2/wake-cap", aad key_id,
  postcard(CapInner{cap_id[16] random, address, expires_ms, sender_key[32] random}))`, at
  most 1633 bytes. (Caps sealed with info `"rainshadow/v1/wake-cap"` hold the earlier
  `CapInner{cap_id, apns_token, apns_env, expires_ms, sender_key}`; the relay opens both
  layouts, trying v2 first, so devices on earlier builds keep being woken until their caps
  expire. Clients seal only v2.) `cap = None` retracts. `tier` is `Activity | Where |
  Full`; `notify_pk` (X-Wing, 1216 bytes) is present iff the tier isn't `Activity`. `level` is
  `All | Direct`. `relay` is the relay's base URL (≤ 256 bytes). `expires_ms` ≤ now + 7 days.
  `senders` (below) is present iff `cap` is, with at most 1024 slots. Every publication is
  fresh: a new `cap_id` and `sender_key`, a new encapsulation and a new notify key, so nothing
  in two caps of the same device matches, within a group or across networks.
* **Sender slots** (#17). Every device announces a **wake sender key** in each group it is in
  except devices groups: `WakeSender{pk}`, an X25519 public key from a 32-byte seed kept per
  group (`GroupWake::sender_seed`), once, and again when a cap made after its last
  announcement arrives without a slot for it (the publisher joined since). Readers keep the
  key per device signature key. A cap's `senders = SenderTokens{epk, slots}` gives each other
  member's device in the group that announced a key a slot, in leaf order, except members I
  blocked there (`/notify block <nick>`, `GroupWake::blocked`): slot `i` is
  `SenderSlot{hint: pk[..8], sealed}`, where the slot's **token** is
  `HMAC-SHA256(sender_key, "rainshadow/v1/wake-sender" ‖ cap_id ‖ u16 i)[..16]` and `sealed`
  is the token XOR the first 16 bytes of HKDF-SHA256(salt `epk ‖ pk`, ikm X25519(e, pk),
  info `"rainshadow/v1/wake-sender-seal" ‖ u16 i`), with `e` a fresh X25519 key per cap. Only
  that device can unmask its token; the relay recomputes it from `sender_key`. A
  non-contributory exchange (low-order key) gets a slot nobody can use. X25519 is classical,
  unlike the rest of §8.9: it guards a rate-limit credential that lives at most a cap's
  lifetime, inside MLS. The relay learns a slot number per cap, nothing that links a sender
  across caps.
* **Receiving.** Keep the latest valid cap per (group, sender), with my slot and token in it
  if it has one for me; drop it on retraction, on expiry, or once the sender is no longer in
  the group. Valid: shape as above, expiry in the future and ≤ the message's time + 7 days +
  1 day of skew. Own caps are ignored.
* **Publishing** (after every poll pass, and right away when settings change): send a fresh
  cap in a group when none is published, when the settings for its network differ from what
  was published, when it expires within 2 days, when the group's membership changed since
  (joins too: a joiner never saw the earlier cap; removals: the ex-member holds it), when a
  device's sender key is heard for the first time (a changed key waits for the next
  republish, so nobody can make me republish at will), or when I block or unblock someone
  there. Caps from before sender slots are republished. Send a retraction when notifications
  are turned off, globally or for that network, or when the group's buffer is set to
  `/notify quiet` (a per-group mute: no cap, so nobody there can wake me). The device keeps
  each published cap's bytes; whenever a cap is replaced or withdrawn, the device also
  retracts it at the relay (`POST /v1/retract {cap, token}`, below), so a copy kept by an
  ex-member, or the slot of someone I blocked, stops working at once rather than at expiry.
* **Allowlist.** A client posts wakes only to relays on its own list
  (`ClientConfig::push_relays`, default `RAINSHADOW_PUSH_RELAYS`, comma-separated) plus the
  relay in its own settings; caps naming any other relay are ignored. Otherwise a member could
  name a server of theirs and collect every other member's IP and message timing.
* **Waking.** After one of my `Privmsg`, `Action` or `File` messages is appended to a group
  (sent directly or from the outbox), for each other current member with a live cap on an
  allowed relay that gives me a slot: `All` wakes on every line; `Direct` only in queries or
  when the text (a file's caption or name) mentions their nick (word boundary,
  case-insensitive). After delivering a Welcome to a channel or query, the invitee is woken
  through their **network-group** cap, whatever its level, with `invite = true`. Each wake is
  its own `POST <relay>/v1/wake {cap, sender, token, preview?}` (JSON, base64url; `sender` is
  my slot number), sent after a random 0-3 s delay but never less than 250 ms after my
  previous wake for the same cap (the relay pushes previews in arrival order per device, so
  a conversation's lines must arrive as sent); failures are dropped.
* **Previews.** `Where`: `Preview{network, channel (None for queries), sender, invite,
  ts_ms}`; `Full`: plus `text`, cut to 300 bytes. `ts_ms` is the sender's clock at sealing.
  Plaintext `u16 len ‖ postcard(Preview)` padded with zeros to a multiple of 64, sealed with
  HPKE to the member's `notify_pk`, info `"rainshadow/v1/preview"`, **AAD = the member's
  sealed `cap` bytes** (from the same `WakeCap`), at most 2048 bytes. Names are the sender's
  view. The opener drops a preview whose `ts_ms` is more than an hour from its own clock,
  either way: the relay holds the latest sealed preview per device and could re-attach an
  old one to a later push; binding the cap means it can't move a preview to another of the
  device's caps either (the notify key is fresh per cap anyway).
* **Signed previews** (#16). Every member of a group holds my cap and notify key, so any of
  them could seal a preview naming anyone. The sender signs each preview with its leaf's
  Ed25519 key (its MLS signature key, the same in every group of the network) over
  `"rainshadow/v1/preview-sig\0" ‖ u32 len(cap) ‖ cap ‖ postcard(Preview)`, with the
  recipient's cap. The plaintext becomes `u16 len ‖ postcard(Preview) ‖ 0x01 ‖ signer key
  (32) ‖ signature (64)`, then the zero padding; without the `0x01` it is unsigned. A
  signature that doesn't verify fails the open. The app keeps a **roster** per published
  cap (`Client::push_rosters`, `push_rosters` over the FFI): `cap_ref` (`SHA-256(
  "rainshadow/v1/cap-ref\0" ‖ cap)[..16]`), the network's and channel's names, and each
  other member device's signature key with the nick I know them by. `PushKeysChanged` fires
  when a roster changes too (members, nicks). The extension shows a preview only if a device
  in its cap's roster signed it, and then with the roster's names, not the preview's (an
  invitation keeps the preview's channel, which isn't the cap's group). Unsigned or signed by
  anyone else, it shows the generic text (`unverified`). Notify seeds live in
  `state.json` (encrypted at rest when that's on) next to the cap they were published with;
  the iOS app copies the `(cap, seed)` pairs to a keychain group shared with its
  Notification Service Extension (readable after first unlock, this device only), which
  opens previews with `rs_open_preview` and nothing else, each seed under its own cap. Swift
  never decodes them (#20): the app stores `push_notify_keys`' bytes as they are, and the
  extension reads the item only for the one `rs_open_preview(keys, rosters, preview)` call,
  hands over the keychain's own buffer and zeroes it after; Rust decodes, uses and wipes one
  seed at a time. The rosters (not secret) are a second item in the same keychain group.
* **Relay behaviour.** `POST /v1/wake` answers 202 to every well-formed request, live cap or
  not; `GET /v1/info` lists `{key_id, public_key}` and the relay's `vapid` public key when it
  has one. A cap that names an unknown key, fails to open, has expired, was retracted or
  holds an address of the wrong shape is ignored, and so is a wake whose `token` isn't its
  slot's token (constant-time). **Sender buckets:** each (cap, slot) has a token bucket of
  `sender_burst` wakes (default 20) that refills over `sender_pause` (default 60 s), so a
  burst goes through whole. The wake that finds the bucket empty is the **notice**: it is
  pushed flagged `paused`, the slot is paused for `sender_pause` (its wakes are dropped, not
  folded, so one member can neither spend a cap's pushes nor crowd out another member's),
  and it comes back with a full bucket (tracked slots are bounded by `max_senders`, default
  65 536). **Preview pushes:** a wake that carries a preview is a push of its own, without a
  collapse ID, so each message shows on the lock screen; per device they leave in arrival
  order. Each device has a bucket of `device_burst` (default 60) preview pushes refilled
  over `device_pause` (60 s), across all its caps and senders, with the same notice and
  pause. At most `max_pending` (4096) preview pushes wait to leave at once; past that, a
  preview wake is folded like a content-free one (the latest preview rides along).
  **Folded pushes:** wakes without a preview merge per device into one collapsing push
  (`apns-collapse-id`): at most one per cap per 30 s (`cap_window`) and one per device per
  10 s (`token_window`); the payload's `n` says how many wakes it stands for, and `paused`
  is set if one of them was a notice. **Payload:** `aps.alert` is generic text ("New
  activity", or the pause text on a notice), `mutable-content: 1`, `p` the sealed preview,
  `n` and `paused` as above; the extension replaces the text when it can open the preview,
  threads preview pushes by conversation, and keeps a running count across folded pushes
  that the app clears when it is unlocked. **Batching** (`--batch-window`, default 3 s; 0
  sends each push when it is ready): a push that is ready joins the first pending batch due
  within two windows, or opens one a random 0 to 1 window later and at least half a window
  after the batch before it. A batch leaves at once, devices in random order and each
  device's pushes in order. So a push waits at most two windows, and devices woken a moment
  apart leave together, which makes them harder to link by timing. Rate state is in memory
  and forgotten 5 minutes after a device's last push; nothing about tokens, caps, IPs or
  timing is logged.
  The APNs push is an alert ("New activity", `mutable-content`, one constant collapse ID,
  1 h expiration) with the sealed preview, if any, as `p`.
  **Other addresses** carry the same three fields and nothing else. **FCM:** HTTP v1, a
  data-only message (`data` = `{p?, n?, paused?}` as strings) at `HIGH` priority with
  `ttl: 3600s`, `collapse_key: rainshadow` on folded pushes; the relay authenticates with
  a service-account assertion (RS256, RFC 7523) traded for a bearer token; `UNREGISTERED`
  is a gone address, `INVALID_ARGUMENT` and `SENDER_ID_MISMATCH` are bad ones. **Web Push:**
  the JSON body is encrypted to the device's `p256dh`/`auth` (RFC 8291, `aes128gcm` per
  RFC 8188, one record, record size 4096, a fresh salt and P-256 key per push) and posted
  with `Content-Encoding: aes128gcm`, `TTL: 3600`, `Urgency: high`, `Topic: rainshadow` on
  folded pushes (the push server keeps one) and `Authorization: vapid t=<ES256 JWT, aud =
  the endpoint's origin, exp 12 h, reused 1 h>, k=<VAPID public key>` (RFC 8292). 404 and
  410 are a gone address; 400, 401, 403 and 413 are a bad one.
  **The relay as a POST oracle.** Anyone with the relay's public key can mint a cap naming
  any URL, so the relay posts only to `https` endpoints whose host resolves to public
  addresses only (no loopback, private, link-local, CGNAT, multicast, documentation,
  unspecified or IPv4-mapped forms of these), never follows redirects, and can be
  restricted to a host allowlist (`--webpush-hosts`). A host that doesn't resolve, a
  private one, or one off the allowlist is treated as a bad address (paused, counted
  toward the bulk slowdown) without a request being made. Residual: a host whose answer
  changes between the check and the connection gets one request; the allowlist closes it.
* **Retraction.** `POST /v1/retract {cap, token}` (JSON, base64url) asks the relay to stop
  honouring `cap` until it would have expired. The relay opens the cap and records its
  `cap_id` only if `token` equals the address's key inside (constant-time): every member
  holds the cap, but only the publishing device and the relay know the token or endpoint,
  so a member can't silence another's notifications. Retractions live in a bounded in-memory deny-list
  (`max_retracted`, default 65 536; when full, the one expiring soonest goes). 202 whatever
  happened. This is the one call a device makes to the relay itself, so the relay can tie
  that device's IP to its token (§13.2).
* **Minted caps.** The relay's public key is public and nothing proves a cap came from the
  app, so the relay bounds what a source can cost it: a token bucket per client IP for every
  `POST` (default 10/s sustained, 100 at once; 429 beyond; the connection's peer, or the
  last `X-Forwarded-For` entry only when run with `trust_proxy`); when the platform calls
  an address bad (APNs `BadDeviceToken` or `DeviceTokenNotForTopic`, FCM `INVALID_ARGUMENT`
  or `SENDER_ID_MISMATCH`, a Web Push endpoint that is refused outright or that the relay
  won't post to), wakes for it are dropped for `bad_token_pause` (default 1 h, in a bounded
  table); and `bad_token_burst` such answers within a minute (default 32) hold every push
  back for 30 s. A real address that stopped existing (APNs 410 `Unregistered`, FCM
  `UNREGISTERED`, Web Push 404/410) is not a bad one.
* **The rainshadow server** is not involved: no API, no stored state, nothing new to see.
* **Several devices** (§3.2): caps are kept per (group, sender's device key), so each device
  of a member that asked is woken; a cap from a device that is no longer in the group is
  dropped. An invitation wakes every device of the invitee with a network cap.
* **Android** (`apps/rainshadow-android/.../push/`). The app registers with a UnifiedPush
  distributor (the saved one, the only one installed, or the one the user picks), passing
  the relay's VAPID public key; the distributor's endpoint and Web Push keys become the
  device's `WebPush` address through `set_push {webPush: {endpoint, p256dh, auth}}`. The
  connector decrypts each message; the app's `PushService` shows it. What it needs while the
  app is locked (notify keys as `push_notify_keys` returned them, rosters, the registration,
  the unseen count) is under `noBackupFilesDir/notify`, sealed with an AndroidKeyStore
  AES-GCM key that needs no user authentication, the twin of the iOS keychain group (#20
  holds: Kotlin hands the keys' bytes to `Native.openPreview` and wipes them). An FCM path
  for the app is not built; the relay and core take `Fcm` addresses already.

### 8.10 Between my devices (`engine/devsync.rs`)

App messages in my devices group (§3.2), appended to `AppBody` (`rainshadow_proto::app`):

* **`ReadMark{buffer, upto, upto_ts, at_ms}`**: I read `buffer` up to and including message
  `upto` (`None`: nothing). Read positions are indices into each device's own history, so the
  position travels as a message ID, with its time for a device that lacks that line (it takes
  the first line after `upto_ts`). The newest `at_ms` wins; marking unread travels the same
  way. `SyncBuffer` names a buffer the same way on every device: the network, a channel by
  group ID, a query by peer member ID. Sent at the end of the poll pass after it changed.
* **`ThreadMark{buffer, root, seen_upto, seen_ts, following, muted, at_ms}`**: follow state
  and how far a thread was read; `seen` only moves forward.
* **`DeviceName{name}`**, **`Parted(SyncBuffer)`**: §3.2.
* **`HistoryRequest{id, since_ms, from}`** / **`HistoryBundle{request, secret, size, sha256}`**:
  a newly linked device, once it is in my devices group, asks the device that linked it for
  the last **7 days** (`from` names it, else the first other device in the group);
  `/device history [days]` (1-3650, default 30) asks again for more, with `from` empty so any
  of my other devices may answer: one that is closed or gone can't leave it unanswered.
  A device answers if `from` is empty or names it. Seeing a `HistoryBundle` for a request it
  hasn't answered yet, a device drops it (another of my devices answered first); the asker
  fetches only the first bundle per request. The answering device builds a `HistoryBundle` (postcard: per
  `SyncBuffer`, its chat lines since `since_ms`, with sender, time, text, reply, edits,
  reactions and file shares, never notices; then, after all of those, per channel its
  webhook entries (§8.12) with the hook's name, time and text, so an older client that stops
  reading after the member lines still decodes the bundle, and a bundle from one decodes
  with no webhook entries), trims the oldest lines until it fits in 64 MB,
  and stores it exactly like a shared file's chunks (§8.8) under a fresh `secret`, then posts
  the message. The asker downloads only answers to its own outstanding requests, checks the
  size and SHA-256, and merges the lines into each buffer by time, skipping ones it has. Its
  read position and thread marks keep pointing at the same lines; a buffer that was empty
  counts what arrived as read. UIs reload on `Event::HistoryChanged`.
  The answering device keeps, for this run, where each of its siblings stands with history
  from it, per network: **expected** (it admitted the device there, by link or by offer, and
  the device asks once it is in the devices group), **pending** (asked), **uploading**,
  **done**, or **failed** (three failed uploads; an unreachable server waits instead of
  counting). Every change is `Event::HistoryTransfer`, and `Client::history_transfers`
  lists them, so a UI that just linked a device can say "sending history…" until every
  network's upload is done and ask before it is closed or the app quits while one is still
  owed; otherwise the new device waits for a bundle that never comes. A sent or failed answer
  is also a notice in the network buffer.
  The asking device says how a `/device history` goes in notices in the buffer it was typed
  in (`Client::request_history_in`; the network buffer for `request_history`): which devices
  it asked; after 2 minutes without a bundle, once, that none has answered yet; then how many
  messages arrived and from which device, or that nothing it didn't have did, or why the
  bundle couldn't be fetched. Each buffer that got lines also says how many arrived there.
* **`NetworkOrder{nets, at_ms}`** / **`ChannelLayout{sections, at_ms}`** (`engine/layout.rs`):
  my own sidebar layout, seen by no one else. `NetworkOrder` is the order of my networks
  (network group IDs, at most 256; networks not listed follow in the order I joined them),
  said on every network, since there is no account-wide group. `ChannelLayout` is one
  network's sections in order, each a name (at most 64 bytes; empty: the unnamed section,
  always first) and its channels by group ID in order (at most 64 sections and 1024
  channels; channels I left stay listed, since another device of mine may still be in them).
  It sits on top of the channels' shared groups (§8.1a): a channel I never placed goes into
  my section named like its shared group (case-insensitive), else into a section for that
  group after mine, else into the unnamed one, A to Z among the unplaced. A section exists
  while it holds a channel. Empty `sections` means back to the shared groups. For each, the
  newest `at_ms` wins; both are said again, with their original `at_ms`, to a device that
  joins my devices group. They are kept in `local.json` (§9). `BufferInfo` carries each
  channel's `section` (`None`: the unnamed one) and `sort` (its place in the network's
  list), `NetworkInfo` its `sort`, and `networks()` and `buffers()` come out in that order;
  anything that moves a channel (a regroup, join, part or rename, or a layout change) is
  followed by `Event::BufferUpdated` for every channel whose place changed.

### 8.11 Epoch gossip (`engine/gossip.rs`)

A server can fork a group, showing members different commits, or withhold a commit from
some of them. Each side then sits in its own epoch mailbox (§4), so nothing said inside the
group reaches the other side. Another group the same members share does. Members gossip
across groups. Between the network group and **open** channels (listed, not invite-only by
the directory or by the lock, §8.1a) they do it in front of everyone: every network member can
already see who is in an open channel, while naming a secret or invite-only channel or a query
in the network group would tell every network member who shares it (§13.1). Secret and
invite-only channels are compared **pairwise** instead, inside queries their members already
share.

* **Saying.** After each poll of a network, a client reads the epoch and the first 16 bytes of
  the epoch authenticator (RFC 9420 §8.7) of the network group and each of its open
  channels. For each open channel that moved to a new epoch since it last said so, it sends
  `EpochSeen{group, epoch, auth}` in the network group (one message, at most 64 entries).
  When the network group moved, it sends the network's entry in each of its open channels.
  Nothing is sent while nothing moves.
* **Pairwise.** For each secret or invite-only channel (each channel of mine the network
  group doesn't cover), a client picks up to 3 other members of the channel (`PAIR_PEERS`,
  lowest member IDs first) with whom it already has a query. When the channel moved to a new
  epoch since it last told one of them, it sends `EpochSeen{group, epoch, auth}` for it in
  that query (one message per peer, at most 64 entries). No query is opened for this. Both
  members are in the channel, so the message tells neither of them anything new, and nobody
  else is in the query. Releases 0.2.87 to 0.2.94 drop `EpochSeen` in a query; older ones
  drop the variant.
* **Checking.** A receiver keeps an entry only if the group may carry it (open channels of
  mine in the network group; the network group in an open channel of mine; in a query, a
  secret or invite-only channel of mine that the sender is in) and checks it
  after the pass's syncs. Same epoch: the authenticator must match mine. An epoch I've
  passed: it must match the one I noted then (the last 8 epochs per group are kept). An
  epoch I haven't reached: it waits 5 minutes (`BEHIND_GRACE_MS`), then counts as a
  warning that I'm behind. Entries about groups I left, or that stopped being open, are
  dropped.
* **Warning.** A `!!` notice in the group's buffer and an `Event::Error`, once per group and
  epoch: "*nick* sees a different history of #chan than this device does: the server may be
  showing members different histories of #chan", or, when behind, that the server may be
  withholding messages.
* **Limits.** Queries aren't covered: comparing one needs another group that holds just its
  two members, and naming it anywhere else would tell others that it exists. A secret or
  invite-only channel is checked only between members who have a query with each other, up
  to 3 per member and channel, and only while that query reaches both. The server sees a
  query message soon after a channel's commit, which links the two groups' timing; it can
  already link a client's mailboxes (§13, M6). A member can make others warn by claiming an
  authenticator it doesn't have; the warning names it. Claims waiting per network are capped
  at 256, warnings remembered at 64. State lives in `NetworkRec::epoch_gossip` and defaults
  to empty in older data dirs.

### 8.12 Webhooks (`engine/hooks.rs`, `rainshadow_proto::hook`, `rainshadow-hook`)

A **hook** lets something outside the network (CI, an alert manager, a script) post into one
channel without being a member, and without the server reading what it posts. The server is
a blind drop: it appends sealed entries into the channel's current epoch mailbox and never
holds a key that opens them. Design and flows: `docs/design/proposals/hooks/FLOWS.md`.

**Keys.** Every epoch of a channel has a **hook key**, an X-Wing key pair whose seed is
HKDF-Expand(`E`, `rainshadow/v1/hook-kem`) (§4): every member derives it; nobody else can. A
hook has a **root key** (Ed25519), made by the hook's maker and kept only on that device; the
hook ID is `SHA-256("rainshadow/v1/hook-id\0" ‖ root public key)[..16]`. The root certifies
a **delegated key**, shared with the channel, that signs pointers; the certificates form the
hook's **chain**. A hook also has a **token** (the bearer sealers present), a server-made
**wake key** (X25519, §8.9) and an **attestation key** whose seed is in the hook link only.

**Making one** (`/hook add <name>`; the channel's creator or a network op, any member of a
secret channel; at most 16 per channel; a name is 1–32 bytes without whitespace, control or
format characters, and not a current nick). The maker checks the server lists `"hooks"`,
makes the keys, and `POST /v2/n/hook` with the first pointer and the token's hash; the
server answers with the wake public key. It then sends `Hook{hook_id, name, created_by,
chain, delegated, created_epoch, token, attest_pk, wake_pk}` in the channel and shows the
**hook link** `rainshadow://host/hook?v=3&tls=…&id=<hook ID>&r=<root pk>&t=<token>&a=<attest
seed>`. Whoever holds the link can post into the channel; `/hook link` shows it again only
on the device that made the hook; `/hook remove` revokes it (the maker signs the deletion
with the root; the channel's creator or an op with the current epoch's member key).

**The pointer** (`HookPointer{hook_id, counter, hook_pk, member_pk, join_pk, signed_ms}`)
says where a hook delivers now: the epoch mailbox by its two public keys (the server derives
the inner ID and checks the member signature the way it checks appends), that epoch's hook
public key, a counter (epochs since the hook was made) and a signing time. It is signed
twice, for two audiences: by the epoch **member key**, so the server knows a member of that
epoch set it, and by the chain's newest **delegated key**, so a sealer, which gets the root
public key from its link, knows the server didn't substitute a key of its own. The server
can't judge the chain's legitimacy, only that it extends the stored one; the sealer can't
judge the member key, since a malicious server can mint a mailbox of its own. A member-set
pointer is taken when its counter rises by 1 to 1024 over the stored one and its chain
extends the stored chain, or as a **refresh** (same counter, mailbox and key, later
`signed_ms`). A pointer the **root** also signed is taken whatever is stored, with any
chain rooted at the same root. The counter is capped at `i64::MAX`.

**Following the epoch.** Whoever commits in the channel re-points every hook right after the
merge (§8.4 step 3, with the join info). Every member checks, on each poll pass, whether its
channel moved past what it last pointed, and every 10 minutes regardless: it reads the
pointer (`GET /v2/hook/pointer`, with the token) and re-points if the server is behind, or
if the pointer is older than a day (sealers refuse one older than 7 days, or signed more
than a day in the future). So a quiet channel keeps a valid pointer with nobody online, and
the first member online after a committer that crashed between its commit and its re-point
fixes it, re-opening the previous mailbox's 60 s window (§8.5) to read entries that landed
there meanwhile.

**Removals.** A removed device held the delegated key. Every member of the new epoch
derives the next one, HKDF-Expand(`E`, `rainshadow/v1/hook-delegated` ‖ hook ID), and signs
the link with the current key (Ed25519 is deterministic, so two members rotating at once
make the same link); the committer then re-points. The removed member has neither the new
epoch's member key nor its delegated key, and can't move the pointer back (the counter) nor
point it at a mailbox of its own for a later counter (its chain signature is by a retired
key). Its one window is between the removal commit and the committer's re-point, where its
old keys still sign a valid pointer for up to 1024 counters ahead. A pointer that runs
**ahead** of the channel's epoch is therefore a theft: the maker's client notices (the
server answers `stale_pointer` to its re-point, and the pointer it reads is ahead) and
**reclaims** the hook with a link signed by the root, which retires whatever key is current
while still extending the chain, announces the new chain, and sets a root-signed pointer.
Other members say so once. A chain holds at most 1024 links.

**Newcomers** don't have the channel's hooks. After a commit that added a leaf, the first
channel manager present by rank announces the hooks again (a newcomer takes a hook from a
manager only; a member that already has it takes the chain if it extends its own, which is
how a device that missed a rotation catches up). A member who may not make hooks can't
inject one this way.

**Missed announcements.** A member can be in the channel without a hook: its release
predated webhooks when the `Hook` message came, so it skipped it. When an entry sealed to
the current epoch's hook key names a hook it doesn't have, it says so once in the channel
(a notice), and sends `HookAsk{hook_id}` there, again every 10 minutes while such entries
keep coming. A member who has that hook schedules the same staggered re-announcement as
after an add (only if it may make hooks here; the first announcement clears the others').
Entries that arrived before the hook did are not kept; history from my other devices
(§8.10) brings them if one of them had the hook.

**Entries.** A sealer reads the pointer, checks the chain against the link's root, the
`signed_ms`, and (a long-running one) that the chain extends the newest it saw, then seals
`HookBody{nonce, ts_ms, content_type, headers, body}` (body ≤ 64 KiB, 16 headers) to the
pointer's hook public key: HPKE as in §8.9, info `rainshadow/v1/hook-seal`, plaintext
`u32be(len) ‖ postcard(inner)` padded to the seal buckets (§5), with an attestation (the
attestation key's signature over the hook ID, the key's hash and the body) when the sealer
has the seed. The entry is `0x02 ‖ hook_id ‖ SHA-256("rainshadow/v1/hook-pk\0" ‖ hook_pk)
‖ enc ‖ ct`: envelope version 2, whose AAD binds the hook ID and the key. `POST /v2/hook`
(token, hook ID in `X-Rainshadow-Hook`) appends it into the pointer's mailbox if the key
hash is the pointer's, else 409 `stale_key` and the sealer rereads the pointer. The server
takes 60 per hook per minute and keeps at most 512 live hook entries per mailbox, apart
from members' entries, so a token holder can't fill the mailbox members commit in. A
replayed entry is answered with its seq, not stored again. Members open version-2 entries
with the epoch's hook key (the header's key hash must be this epoch's, the hook ID one of
this channel's) and show them as lines from `~<name>` (no nick starts with `~`), with the
provider's payload formatted (GitHub events, Grafana and Alertmanager alerts, Slack-style
`{"text"}`, plain text) and "(unverified)" when there is no valid attestation. An entry
that doesn't open is ignored without counting toward the join cap (§8.1): any token holder
could post it. A client from before this release ignores version-2 envelopes but counts
them toward the join cap, so a channel with a webhook needs every member on this release.

**Wakes** (§8.9). Members give each hook's wake key a sender slot in their caps, like a
device's. A member registers, per hook, the caps whose level is `All` with the hook's slot
(`PUT /v2/n/hook/wake`, signed by the current pointer's member key; replaced when the set
changes). The set is the caps of every device in the channel, its own member's other
devices included: each registration replaces the last, so a device that left out its
siblings (releases before this one) dropped them. A device keeps its siblings' caps only for
this; its own messages wake none of them. After an entry lands, the server unmasks the hook's slot token in each cap with
the hook's wake seed and posts a wake (no preview) to the cap's relay, if the relay is on
`--push-relays`. The relay rate-limits the hook's slot like any sender's.

**Sealers.** `rainshadow-hook send --link <link> --text|--file|--stdin [-H Name=value]`
seals one payload (a script, a cron job, a GitHub Actions step: the source itself, so
nothing but the provider ever holds the plaintext). `rainshadow-hook serve --link <link>
--listen <addr> [--secret <HMAC secret>] [--bearer <token>]` is a plain webhook endpoint for
providers that can only POST (Grafana, Alertmanager, GitHub without Actions): it checks the
provider's `X-Hub-Signature-256` or a bearer, keeps a few headers (`X-GitHub-Event` and the
like), seals and submits. Without `--secret` or `--bearer` it takes anything that reaches it
and says so. The sealer refuses plain HTTP off loopback unless `RAINSHADOW_ALLOW_INSECURE_HTTP`
is set.

**Residuals** (also §13). A member removed in the window before the committer's re-point
can point the hook at a mailbox of its own until the maker reclaims it (it can't read the
channel; it can divert the hook's entries). An ex-member keeps the token: it can read the
pointer and post entries, which show as "(unverified)" unless it also has the link. A
pointer stale across more than one epoch loses the entries sealed to the epochs between.
The sealer's operator (or the provider itself, for source-sealed hooks) sees payloads; the
server never does.

### 8.13 Bots (`rainshadow-bot`, `AppBody::Bot`)

A bot is an ordinary member: its own identity and leaf, joined on an invite link, added to
channels with `/invite` (secret channels) or by joining (listed ones). No protocol object is
new except the mark. What makes it a bot is how it runs: `rainshadow-bot run` keeps a client
online without a UI and serves a local HTTP API to a separate **bot program**, which decides
what the bot says and never handles keys or MLS. Webhooks (§8.12) are write-only and keep
content from everyone but the sealer; a bot reads and answers, so its gateway holds the
plaintext of every channel it is in.

**The mark.** A client opened with `ClientConfig::bot = Some(about)` sends `AppBody::Bot
{about}` (appended variant; older clients skip it) in each network group: at bootstrap, on
the next pass after an upgrade, and again after each newcomer's `Nick` (the newcomer can't
read what was said before its Welcome), like `MultiDevice` (§3.2). `about` is at most
`MAX_BOT_ABOUT` (200) bytes, stripped of control and format characters. Receivers keep
`(member, about)` per network (`bots`), show `Member::bot`, append " (bot)" to the member's
join notices in channels, and say once in the network buffer: "*nick* is a bot: whoever runs
it can read every channel it is in". The mark is a claim: a bot that doesn't send it looks
like a person, and a person's client could send it. It tells honest members what they're
talking to; it is not a control.

**The gateway** (`crates/rainshadow-bot`). `rainshadow-bot join <invite link> --nick <nick>`
makes the identity and waits for the Welcome (the op who made the link must be online, §7.2).
`rainshadow-bot run` opens the client (data dir encrypted under `--passcode-file` /
`--passcode-cmd`, or plaintext with `--no-encrypt`, §9.1) and serves, behind one bearer token
of at least 32 characters (`--token-file`, `RAINSHADOW_BOT_TOKEN`), on `--listen` (default
`127.0.0.1:7880`):

| Route | Body | Does |
|---|---|---|
| `GET /v1/me` | | version, networks, scope |
| `GET /v1/buffers` | | buffers in scope (`BufferDto`) |
| `GET /v1/events[?since=N]` | | server-sent events `{id, event: EventDto}`; `since` or `Last-Event-ID` replays from a ring of the last 1024; `{lagged: true}` when some were lost |
| `POST /v1/resolve` | `{network?, name}` | `#name` → `BufferRef` |
| `POST /v1/history` | `{buffer, before?, limit?}` | `HistoryPageDto`, at most 500 lines |
| `POST /v1/thread` | `{buffer, root}` | the thread's lines |
| `POST /v1/members` | `{buffer}` | `MemberDto`s |
| `POST /v1/send` | `{buffer, text, reply_to?, action?}` | `{id}` |
| `POST /v1/file` | `{buffer, name, data, caption?, reply_to?}` | share a file (§8.8), `data` base64: `{id}` |
| `POST /v1/file/get` | `{buffer, id}` | the bytes of the file on line `id`, `Content-Type` its `mime` |
| `POST /v1/status` | `{buffer, text: string\|null, thread?}` | the bot's activity line (below): `{}`; 429 `rate_limited` |
| `POST /v1/edit`, `/v1/react`, `/v1/topic` | | as the commands |
| `POST /v1/join` | `{network?, name}` | join a listed channel |
| `PUT /v1/avatar` | the picture's bytes | the bot's picture (§8.14): `{avatar}`, its ID |
| `DELETE /v1/avatar` | | back to the default picture |
| `POST /v1/part`, `/v1/query` | | leave; open a direct message |
| `GET /healthz` | | `ok`, no token |

Buffers, lines and errors are the GUI DTOs (`rainshadow-dto`), so a bot program echoes an
event's `line.buffer` back. `network` may be left out while the bot is on one network.
Events forwarded are lines, line updates and removals, buffer opens, closes and renames,
topics, membership changes, network joins and leaves, connectivity and errors; unread
counts, devices, recovery, notifications and key comparisons are the gateway's own
housekeeping and stay in, and so do other bots' activity lines (two bots answering each
other's "thinking…" would loop).

**Scope.** `--channel <name>` (repeatable) limits the API to those channels: `#name`
matches the listed channel and any secret channel of that name, `#name~tag` one channel.
With a list, network and status buffers are out too. `--no-queries` leaves direct messages
out; `--read-only` refuses every write route (403 `read_only`); `--no-files` refuses both file
routes (403 `no_files`) and drops the files from forward-mode answers. Out-of-scope buffers answer
403 `out_of_scope`, their events are dropped before numbering, and `join` refuses an
out-of-scope name before joining. The scope limits what the API hands out, not what the
gateway decrypts and stores: it is a member of every channel it was added to.

**Forward mode.** With `--forward <url> --forward-secret <s>` the gateway POSTs each event
(the same JSON) to the URL, in order, except the bot's own lines, with
`X-Rainshadow-Timestamp: <unix seconds>` and `X-Rainshadow-Signature: sha256=<hex
HMAC-SHA256(s, "<ts>.<body>")>`. A `2xx` answer to a message whose body is `{"text": …,
"thread"?: bool, "action"?: bool, "files"?: [{name, data}]}` is posted in the same buffer (in
the message's thread with `thread`); with `files` each is shared (`data` base64) and `text`
is the first one's caption, unless `action`, which posts it on its own. Server errors and timeouts are retried three times; a `4xx` is not. With
`--forward-status`, the gateway sets the bot's activity line to "thinking…" in the message's
buffer while the URL works on someone else's message (repeated every 15 s), and clears it if
no answer is posted (an answer clears it by itself).

**Activity line.** A bot can say what it is doing right now, so the people waiting on it
see "*orcabot* is thinking…" or "*orcabot*: searching email…" in place of silence. It is
`AppBody::Activity{text, thread}` (appended; older clients can't decode it and skip it), sent
in a channel or query by `Client::set_activity`, which refuses unless the client is a bot
(`ClientConfig::bot`). `text: None` clears it, `Some("")` is a plain "thinking…", otherwise
at most `MAX_ACTIVITY_LEN` (64) bytes, stripped of control and format characters; `thread` is
the thread root it is working in, if any: for a top-level message, the message it answers.
UIs show it with that thread: under the newest shown message of that thread in the message
list (the root, or a reply in it when replies are shown there; opening the thread), at the
bottom of that thread's panel, and at the bottom of the list when `thread` is `None` or no
message of that thread is shown. It is one
sealed app message per update, sent at once or dropped: it never goes through the outbox, is
not echoed, stored, searched, synced to my other devices or counted as sent, and never
triggers wakes (§8.9: wakes are for `Privmsg`, `Action` and `File` only).

Receivers take it only in channels and queries, never from another device of mine, only if
its `ts_ms` is within 30 s of their own clock (an old one met while catching up is stale)
and within the length limit. Only bots send it, so a valid one from a member not in the
network's `bots` set means I missed that member's `Bot` (offline past the TTL, or on a
client that couldn't decode it then): the line itself is the claim, and I add the member to
`bots` (with an empty `about` until its next `Bot`) and say so in the network buffer, as for
an announcement. Bots never re-announce on a timer or at start: a scheduled append would
mark the device as a bot to the server. They keep, in memory
only, the latest per (buffer, member) and emit `Event::Activity` on a change. It lapses 2
minutes after the last update, a refresh or a new text alike, with no cap from when it was
first set (the bot repeats it while busy, at least every 20 s to cover clients before
0.2.166, which let it lapse after 30 s and hid it 2 minutes after it was first set);
it clears at once when that member sends a `Privmsg`, `Action` or `File` there, sends a
clear, or leaves the group (or the network). Clears are events too, so UIs keep no timers.
The desktop has a setting to hide them.

This is not presence (TEAM-REDESIGN rule 7: no presence, no read receipts). Presence and
receipts are signals *about people*, derived from what their clients see them do, sent
without them saying anything. An activity line is said explicitly by a bot about its own
work: people's clients never send it, and nothing about reading or typing ever produces one.
A modified client that sends one marks its member a bot for everyone, with the same notice
as a `Bot` announcement (the mark was always a self-claim, §12), the same as it could post a
message saying "thinking…".

The gateway's `POST /v1/status` sets it under the same token, scope and `--read-only` rules
as `/v1/send` (network and status buffers: 400 `invalid`; over 64 bytes: 400). Per buffer at
most one line goes out per 3 s, a burst coalescing to the latest (sent when the gap is
over), and ten per minute; past that it answers 429 `rate_limited`. A clear always goes
through at once and drops a held-back line, and so does the bot's own message (`/v1/send`
or a forwarded answer), so a line never sticks because of the limit or comes back after
the answer.

**Picture.** `rainshadow-bot run --avatar <file>` (`RAINSHADOW_BOT_AVATAR`) gives the bot a
picture (§8.14), said on each network only when it differs from the one the bot last set,
never just because the gateway started; `PUT /v1/avatar` sets one from the request body
(at most 16 MB before shrinking) and `DELETE /v1/avatar` clears it, under the token and
`--read-only` like the other writes.

**Where it runs.** The gateway's host, and whoever controls it, can read every message in
the bot's channels and holds their history on disk. Running it on the same host as
`rainshadow-server` puts that plaintext beside the one component that is designed never to
see it (§13), so a compromise of that host exposes those channels' content and not only
metadata. Run it where the members would keep their own messages.

### 8.14 Avatars (`engine/avatar.rs`, `rainshadow_proto::avatar`)

A member's picture, shown beside their nick. It is a claim about themselves, like the nick,
and like the nick it is per network on the wire, while clients keep **one picture per
account**: `Client::set_avatar` says it in every network group I'm in, and in networks I
join later.

* **Message:** `AppBody::Avatar(Avatar{image: Option<bytes>, set_ms})`, appended to
  `AppBody` (older clients skip it), network group only (ignored elsewhere). `image: None`
  clears it. `set_ms` is when the member set or cleared it, by their clock.
* **The picture** travels inline, so it needs no chunks, no server change and nothing that
  outlives the network's keys. Receivers drop the message unless the image sniffs as PNG,
  JPEG or WebP by magic bytes (never GIF, which may move, or SVG), is at most
  `MAX_AVATAR_BYTES` (48 KiB), and its header declares at most `MAX_AVATAR_SIDE` (512) px on
  a side (`avatar::check`). Received pictures are never decoded by the core; the apps draw
  them with the platform's image decoder, as they do inline images (§8.8).
* **Sending:** the client takes any PNG, JPEG, GIF or WebP of at most 8192 px on a side,
  applies its EXIF orientation, crops the centre square and shrinks it to `AVATAR_SIDE`
  (256) px; a picture with transparency stays PNG if that fits, anything else becomes JPEG
  on white at the best quality (then size) that fits (`avatar::normalize`, deterministic,
  so setting the same file again sends nothing). The phone apps convert HEIC and similar
  to JPEG first.
* **Newest wins:** receivers keep, per member, the picture with the greatest `set_ms` and
  ignore one that is older or equal, so a device that is behind, or one that says an old
  picture again, never brings it back. A member can only move their own picture, so
  trusting their clock costs no one else anything.
* **Newcomers:** a member who joins (or a device someone links) can't read what was said
  before its Welcome. After a newcomer's `Nick`, and after a new device's leaf appears, every
  member with a picture says it again on the next pass (as bots do their mark, §8.13);
  receivers that have it ignore the repeat (same `set_ms`). Never on a timer.
* **My other devices:** an `Avatar` from my own member ID set on another device, newer than
  mine, becomes mine (`State::my_avatar`), and this device says it on any network where I'm
  still shown with an older one. A clear is said too (a few bytes) wherever I'm shown with a
  picture.
* **Storage:** pictures are private files `files/avatar-<id>.bin` (encrypted at rest with the
  rest, §9.1), `<id>` = hex of `SHA-256("rainshadow/v1/avatar\0" ‖ bytes)[..16]`, so two
  members with the same picture share a file; a file no member and no setting of mine shows
  any more is deleted. `Member::avatar` carries the ID (`MemberDto.avatar`), the apps fetch
  the bytes with `avatar_image(id)` and cache by ID; a change emits `MembersChanged` for
  every buffer of the network.
* **Default:** without a picture the apps draw an orca (`assets/avatar-orca.svg`) on a disc
  whose colour is FNV-1a-32 of the member ID's base64url text, mod 8, into a fixed palette,
  the same on every app. The terminal client shows no pictures; `/avatar <path>|clear` sets
  or clears mine.

What a network member outside the network learns: nothing. What the server learns: §13.

## 9. Client local storage

`--data-dir`, default `~/Library/Application Support/rainshadow` (`dirs::data_dir()/rainshadow`):

```
rainshadow/
  openmls.json        # MemoryStorage snapshot (all MLS state + signature keys)
  state.json          # servers, networks (server network ID, generation, network secret and
                      # write key), groups, cursors, nick/op/dir tables, invites, outbox;
                      # "protocol": 3 (other versions holding networks are refused at open);
                      # "layout": 1 (channels keyed by group ID; see below)
  history/<buffer>.jsonl   # chat lines (buffer key = stable hash of BufferId; channels by group ID)
  local.json          # local-only state, never sent: read positions, notify levels, highlight
                      # words, followed threads, compared marks, invite notes, my sidebar layout
                      # (§8.10), and the member sets messages were sealed for, by key from each
                      # history line (missing = empty)
  files/<hex>.bin     # shared files I sent or opened (§8.8)
  files/avatar-<id>.bin  # members' pictures (§8.14)
  tui-state           # TUI: last open buffer
  tui.conf            # TUI display settings (never private; stays plaintext)
  vault.json          # only when encrypted (§9.1)
  counters.json       # only when encrypted: rollback counters (§9.1)
  lock                # flock + holder pid
```

Writes go to `*.tmp` and are then renamed (atomic) after every state-changing operation and
after every poll pass that changed anything. The data and history directories are **0700**
and every file is created **0600** before anything is written to it. A custom provider pairs
`openmls_libcrux_crypto::CryptoProvider` (crypto + rand) with
`openmls_memory_storage::MemoryStorage`; the store is serialized in memory and written like
any other private file. Without §9.1 the files are plaintext (owner-only).

**Storage layout.** `state.json` records `"layout"` (`store::STATE_LAYOUT`, now 1: channels
keyed by group ID; a history file is `SHA-256("channel:<network hex>:<group hex>")[..16]` in
hex). A dir without it (layout 0, channels keyed by name, `"chan:<network hex>:<#name>"`) is
migrated at open, plaintext or encrypted: each channel's history is copied to its new name
(re-encrypted in an encrypted dir, since the name is in the AAD), the old files are deleted, and
outbox entries addressed by name are readdressed by group; only then is `state.json` saved with
the new layout. Until that save nothing writes new-named files, so a crash anywhere just reruns
the copy from whatever old files are left. History kept from a channel I had left follows the
directory entry of that name, as it did before. A newer layout is refused with an error, like
a newer protocol.

### 9.1 Encryption at rest

On by default: every client creates a new data dir encrypted under a passcode chosen on first
run (iOS always; desktop and Android setup screens; TUI prompt or `--new-passcode-cmd`). The
desktop app, the Android app and the TUI let the user opt out at that point (Android "Continue
without a passcode", TUI `--no-encrypt`); a plaintext dir on Android is protected by the
phone's file-based encryption alone, and the app doesn't lock on leaving the foreground. An
existing plaintext dir is turned on later per data dir (TUI `--encrypt`, app Settings →
Encryption, Android Settings → "Set a passcode"; Android "Remove passcode" goes back). Code:
`rainshadow_core::atrest` (formats, vault, migration) and `engine/encryption.rs`.

* **Data key (DEK):** 32 random bytes (OS RNG), made when encryption is turned on, never
  written anywhere unwrapped, zeroized on drop. From it, HKDF-SHA256 (extract with an empty
  salt, then expand; `Hkdf::new(None, dek)`) derives
  the file key (`rainshadow/v1/at-rest/file`), the history-name key
  (`…/history-name`) and a public key ID (`…/key-id`, 16 bytes, in the vault).
* **Private files** (`state.json`, `openmls.json`, `local.json`, `history/*.jsonl`,
  `files/*.bin`, `tui-state`), each:
  `"RSAR" ‖ 0x02 (version) ‖ counter (u64, big-endian) ‖ nonce (24 random bytes) ‖
  XChaCha20-Poly1305 ciphertext+tag`. AAD = `"rainshadow/v1/at-rest/file\0" ‖ header (37
  bytes) ‖ relative path` (e.g. `history/<hex>.jsonl`), so a file can't be moved over another
  one, nor its header edited. Version 1 files (`0x01`, no counter, a 29-byte header) are still
  read, as counter 0. Every write is a whole new file: tmp (already ciphertext) + rename. In
  an encrypted dir a plaintext file is an error, not a fallback.
* **Rollback** (#28). `counters.json` (encrypted like the others, as `counters.json`) holds
  `{"g": <highest counter given out>, "files": {<relative path>: <latest counter>}}`. The engine
  reads and writes private files through it (`atrest::Rollback`): each write takes the next
  counter; a read of a file whose counter is below its entry is refused, and so is
  `state.json` or `openmls.json` missing after this device wrote them (the client would
  start over as someone new). A file newer than its entry (a save that crashed before
  `counters.json` caught up) is accepted and recorded. Each save ends with `counters.json`,
  then the **anchor**: a record per data dir outside it (`ClientConfig::at_rest_anchor`,
  trait `atrest::AtRestAnchor`), keyed by a hash of the dir's canonical path, holding
  `{"v":1, "state":"encrypted"|"disabling", "vault":<vault id>, "counter":<g>}`. At open, a
  dir whose `g` is below the anchor's, or that has no `counters.json` when the anchor's
  counter is above 0, is refused (the whole dir rolled back); a record for another vault ID is
  a new dir at that path and is replaced. Opening a plaintext dir that the anchor records as
  encrypted is refused if it holds any private file (a vault removed, a plaintext dir
  planted); an empty one is a fresh start and the record goes. Turning encryption off sets
  the record to `disabling` first and removes it once done. Anchors: the TUI and the desktop
  app share files in `<preferences dir>/rainshadow-at-rest/` (`atrest::default_anchor`;
  `~/Library/Preferences` on macOS, `~/.config` on Linux, `AppData\Roaming` on Windows),
  because they share the default data dir; iOS keeps the record in the Keychain (service
  `rainshadow at-rest`, this device only, after first unlock); Android in
  `no_backup/rainshadow-at-rest/`, beside the data dir. **Migration:** an encrypted dir
  without `counters.json` and with no anchor record past 0 gets counters on its first open:
  every private file is rewritten as version 2 and `counters.json` is written. Turning
  encryption on writes every file at counter 1 with a new `counters.json`; turning it off
  removes it.
* **History file names** are `SHA-256(buffer id)[..16]`, recomputable by anyone who knows the
  network group ID and a channel's group ID or a peer member ID: any network member for open
  channels (group IDs are in the directory) and queries, only the members for secret channels. Encrypted,
  the name is `AES-256(history-name key, those 16 bytes)` in hex: deterministic (a buffer keeps
  its file), reversible with the key (decrypting renames them back), meaningless without it.
  The number of history files (buffers) and their sizes and mtimes stay visible.
* **`vault.json`** (plaintext JSON, nothing secret in it):
  `{"v":1, "id":<16 random bytes>, "key_id":<16>, "keys":[…]}`, each entry one wrapping of the
  DEK with XChaCha20-Poly1305, AAD `"rainshadow/v1/at-rest/wrap\0" ‖ id ‖ kind`:
  * `{"kind":"passcode","kdf":{"alg":"argon2id","m_kib":65536,"t":3,"p":1,"salt":<16 random>},"nonce","wrapped"}`:
    key = Argon2id v1.3 (passcode, salt), 32 bytes. Defaults 64 MiB / 3 passes / 1 lane (RFC
    9106's second recommendation, single lane; measured ≈0.1 s CPU per unlock on Apple
    silicon). Parameters are stored per
    wrapping, so they can be raised later; on load they're bounds-checked (8 KiB–4 GiB,
    t 1–64, p 1–16) before anything is allocated.
  * `{"kind":"keychain","account":<hex>,"nonce","wrapped"}`: key = 32 random bytes kept in the
    macOS Keychain (service `rainshadow data key`) behind Touch ID (desktop; see "Touch ID"
    below).
  Passcodes are at least 8 characters. Wrong passcode → `ClientError::WrongPasscode` (the
  AEAD fails); a DEK whose key ID doesn't match the vault is refused. Changing the passcode or
  adding/removing Touch ID **rewraps only** (vault rewritten atomically, files untouched).
  **There is no recovery:** forget the passcode and lose Touch ID, and the data is gone.
* **Opening:** `atrest::inspect(dir)` says plaintext or encrypted (and whether Touch ID is set
  up); `atrest::unlock(dir, passcode)` / `unlock_with_keychain_key` give the DEK for
  `ClientConfig::data_key`. `Client::open` on an encrypted dir without the right key fails with
  `ClientError::Encrypted`; with a key on a plaintext dir it fails too. Nothing starts or polls
  before that: both clients unlock first.
* **Turning it on/off** (`Client::enable_encryption` / `disable_encryption`, under the engine
  lock): save everything, then (1) write the new version of every private file (and the new
  vault) as `<name>.migrating`, fsync, (2) write `migration.json` (list of renames and
  deletions) atomically: **the commit point**, (3) rename the `.migrating` files over their
  targets, delete old-named files (history names change) and, when decrypting, the vault, then
  delete `migration.json`. Every open (and `inspect`) first recovers: `migration.json` present
  → finish step 3 (idempotent); absent → delete stray `.migrating` files (the old files are
  intact). Leftover `*.tmp` files (possibly plaintext from before) are deleted too. Plaintext
  originals are unlinked once the commit is done. If the change fails and the running client
  can't recover the dir either (an I/O error after the commit point, say), its key may no
  longer match the files, so it refuses every further save with an error that says to restart
  (`store::Paths::poisoned`); the next open recovers. Saving on would put files in the old
  format beside a committed `migration.json`, and the next open would roll the older
  `.migrating` copies over them.
* **Residue the app can't remove:** unlinking doesn't erase. Plaintext from before encryption
  was turned on can survive in APFS snapshots (local Time Machine snapshots, `tmutil
  listlocalsnapshots /`), Time Machine backups, other backups/sync of the data dir, and
  unallocated SSD blocks until reused (APFS on a FileVault disk keeps those encrypted with the
  volume key). Both clients say so when encrypting. Not in scope either: swap/hibernation and
  core dumps (keys and plaintext are in RAM while unlocked; `Zeroizing` buffers cover the DEK,
  derived keys, passcodes in Rust and serialized state, and the 32-byte secrets and seal keys
  (`Secret32`, `SealKey`) are not `Copy` and wipe themselves on drop, but not every copy serde
  or the webview makes is wiped), and macOS's own notification database (notification text,
  §GUI).
* **Not protected:** file sizes, counts and mtimes. Rollback and planted plaintext only as far
  as the anchor reaches: someone who can also write the anchor (a file in the preferences dir
  on desktops; the app's own storage on Android) can roll back the whole dir with it, and a
  client opened without an anchor catches single-file rollbacks only. A rolled-back
  `local.json` or cached file is discarded (local state starts empty, the file is fetched
  again) rather than refused; a rolled-back `tui-state` is refused and the TUI starts in the
  status buffer. The goal is still
  confidentiality against someone who gets the disk or a backup; the counters make tampering
  by someone who can write the data dir show.
* **Clients.** TUI: a no-echo prompt on `/dev/tty` at start (3 tries), or `--passcode-cmd
  "<cmd>"` (run with `sh -c`; stdout minus one trailing newline is the passcode, e.g. `op read
  …`, `security find-generic-password -w …`). Maintenance runs that exit afterwards:
  `--encrypt`, `--change-passcode`, `--decrypt` (new passcode typed twice, or
  `--new-passcode-cmd`). Passcodes never come from argv or the environment. Desktop: an unlock
  screen (a real password form, so password managers can fill it) before the core starts, and
  Settings → Encryption (encrypt, change passcode, Touch ID, decrypt). The app's own files
  (`com.eff3.rainshadow/settings.json`: theme, fonts, poll interval, data dir path; window
  geometry) hold nothing private and stay plaintext.
* **Mobile apps (#20).** The iOS and Android apps call the core through `rainshadow-ffi`.
  Passcodes and the Android biometric wrapping key never go in the JSON arguments (which the
  apps can only build as immutable strings): they are the call's byte body. `setup`, `unlock`,
  `add_passcode`, `remove_passcode` and `erase_all` take the passcode as UTF-8 (`erase_all`
  an empty body when the dir has none; `open_plain` creates or reopens a dir without one and
  takes nothing); `change_passcode` takes old ‖ 0x00 ‖ new;
  `unlock_biometric` takes the 32 raw key bytes (Android) or nothing (iOS, where Rust reads
  the Keychain). The JSON forms are refused. Android sends a `ByteArray` and fills it with
  zeros in `finally`; iOS sends a `[UInt8]` and zeroes it with `memset_s`. The C and JNI entry
  points copy the body into a buffer wiped on drop, and Rust turns it into the passcode
  string in place. What remains: the text field holds the passcode as a platform `String`
  (SwiftUI, Compose) while it is typed, which the app can't wipe, and the JVM may have moved
  or copied arrays before they were cleared.
* **Touch ID** (desktop only, optional): Settings adds a `keychain` wrapping whose key is a
  generic-password item in the **data-protection Keychain** with access control
  `kSecAccessControlBiometryCurrentSet` and `kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly`
  (never synced or migrated to another Mac; unusable once fingerprints are added or removed,
  or the Mac's login password is removed).
  Reading it shows the Touch ID prompt. The passcode wrapping always stays, so the passcode is
  the fallback. The data-protection Keychain needs a properly signed app with a keychain
  access group (see the app README); unsigned and ad-hoc builds get `errSecMissingEntitlement`
  (-34018), and the app then shows why Touch ID isn't available instead of offering it.

## 10. TUI (`rainshadow`)

The layout follows weechat: buffer list on the left, chat in the centre, nick list on the right
(with an `@` prefix for ops), a title/topic bar on top, and a status bar plus input line at the bottom.

* **Remote strings are sanitized at render time:** control characters, bidi overrides and
  isolates, zero-width characters, BOM and tag characters are dropped from nicks, text,
  topics, reactions, buffer titles and network names (ZWJ is kept for emoji sequences).
* **Startup banner:** braille art of the mountain range and the version, shown in the status buffer on start.
* **App icon:** the mountain-range mark is `assets/rainshadow.svg` (PNG sizes are generated from it)
  for a future macOS app. The TUI builder creates both the banner and the icon.

Each line shows `HH:MM  nick │ text`. The first 6 hex characters of the msgid appear dimmed on
the right for use in `/reply`. A reply shows `↳ <parent-nick>: <parent snippet>` above it, and a
thread root shows `[n replies]`.

| Command | Effect |
|---|---|
| `/server list` | servers in use (added implicitly by creation and invite links) |
| `/network create <creation link> <name> [nick]` | create a network with a ticket from the server owner (`Client::create_network`, §7.1) |
| `/network invite` | print an invite link for the current network |
| `/network join <link> <nick>` | join via link |
| `/network kick <nick> [reason]` | remove someone from the whole network (ops, §7.5) |
| `/network leave` | leave the current network |
| `/dev [on\|off]` | dev mode (§10.1); with no argument while on, print the current network's IDs |
| `/nick <nick>` | set nick in current network |
| `/join #chan` | join open channel, or create it (open) if it doesn't exist; `#chan~tag` switches to one of my secret channels |
| `/join #chan secret` (or `+s`; `closed` and `+i` still work) | create a secret channel (always a new one, shown as `#chan~tag`) |
| `/invite <nick> [#chan]` | add member to channel (`#chan` or `#chan~tag`, §8.2a) |
| `/part [reason]` | leave current channel / close query (hides it here, keeps the group, §8.3) |
| `/topic [text]` | show/set topic |
| `/rename #new` | rename a listed channel (creator or op, §8.1a) |
| `/mode [invite\|open]` | show or set whether a listed channel is invite-only |
| `/group [name]`, `/ungroup` | file a listed channel under a sidebar group, or none |
| `/list` | channel directory |
| `/names` | members of current buffer |
| `/whois <nick>` | member ID, fingerprint, op status |
| `/query <nick>` | open DM |
| `/msg <nick\|#chan> <text>` | send without switching buffer |
| `/me <text>` | action |
| `/reply <msgid-prefix> <text>` | threaded reply |
| `/thread <msgid-prefix>` | open thread view |
| `/edit <msgid-prefix> <text>`, `/react <msgid-prefix> <emoji>` | edit own / react |
| `/attach <path> [caption]` | share a file (§8.8); the path may be quoted or `\ `-escaped, as dragging a file into the terminal types it; `~` expands. Runs in the background |
| `/save <msgid-prefix> [path]` | save a shared file (default `~/Downloads`, never overwriting). File lines show `📎 name · size  /save <id>` |
| `/op <nick>`, `/deop <nick>` | ops |
| `/buffer <n>` / Alt-n / Ctrl-n/p, `/close` | buffer navigation |
| `/poll` | poll now |
| `/help`, `/quit` | |

Flags: `--data-dir <path>`, `--poll-ms <n>`, `--passcode-cmd <cmd>`, and the encryption
maintenance runs `--encrypt`, `--change-passcode`, `--decrypt` (`--new-passcode-cmd <cmd>`),
§9.1. Running two clients on one machine for testing means two data dirs.

### 10.1 Dev mode

Both clients have a **dev mode** (TUI `/dev on|off`, stored in `tui.conf`; desktop Settings →
Developer mode) for seeing what the protocol is doing. It is display only and changes nothing
on the wire. `Client::dev_info(network)` returns, for one network:

* local network ID (MLS group ID), server URL, server network ID, generation, network epoch;
* my member ID and fingerprint; a short ID of the current write key (first 8 bytes of its key
  hash, never the key) and whether its registration on the server is still pending;
* the network epoch mailbox (inner and outer ID, cursor) and the previous one while it's
  polled; my newest Welcome inbox and my KP store (inner and outer), and the member-wide
  Welcome inbox from before 0.2.94 while it's read; open invites (mailbox, created, expires);
* every network member: member ID, nick, fingerprint, op, me;
* every channel and query: display name, kind, group ID, epoch, member count, current and
  previous epoch mailbox, join slot for open channels.

`Client::dev_check_key(network)` asks the server whether the write key is valid
(`GET /v2/n/key`). The TUI prints all this with `/dev` and adds group ID and epoch to
the title bar; the desktop app adds a Dev panel (network, this buffer, members) and shows
fingerprints in the nick list. Secrets (network secret, write key, seal keys, invite secrets)
are never shown.

## 11. Polling and retention

The client polls every 2 s (configurable; each wait is randomized ±30% so
polls have no exact period) with one GET per mailbox, and does not batch mailboxes into one
request (batching links them; a per-request linkage
via a shared connection still exists, see §12). A device offline longer than the server TTL
loses those entries. If its epoch mailbox has expired it cannot catch up. The POC reports
`Event::Error` ("out of sync; rejoin"). Peer resync is future work.

Notifications (§8.9) only wake the iOS app's user; the app still fetches by polling once it is
opened and unlocked. Nothing is fetched in the background.

## 12. POC shortcuts (deliberate, to revisit)

| Shortcut | Proper version |
|---|---|
| Per-network write key: the server sees which network a write is for while handling it (not stored) | Privacy Pass-style anonymous rate-limited tokens (ARC), per network |
| All of a client's polls share a connection and IP (TLS-only and jittered polling are done, §6.6, §11) | OHTTP relay per request |
| Network secret rotates only on removals; between removals a device's KP store ID is stable, and the server sees the device's network key on every deposit, so it can link the device's stores across generations too. Welcome inboxes rotate every 2 days but are linked by who polls them (M6) | Blinded owner keys (a per-generation key the server can't link to the last); OHTTP for polls |
| Join slot key: all network members can read an open channel's GroupInfo and current epoch mailbox ID (open channels are network-public anyway) | same |
| Network invites need the op online; auto-accept | Offline invites via an external commit to the network, plus op approval UI |
| Encryption at rest is on by default for new data dirs but can be declined on desktop and in the TUI (§9.1); plaintext dirs are owner-only files. File sizes, counts and mtimes show; no rollback protection; whole-file rewrites | Touch ID by default; per-record encryption (e.g. SQLCipher) instead of rewriting whole files; a monotonic counter against rollback |
| Device links are accepted automatically by the linking device while online, like invites (§3.2); a 30-minute link is the only check | A confirmation code compared on both screens before the Add |
| Networks spread between my devices by offers over the devices groups they share, repeated every 15 minutes while a device is missing; a Welcome lost to the server TTL costs a re-key and a rotation (§3.2 "Account-wide devices") | An account key that cross-signs device keys, so any device can add a sibling to any network without the other being asked |
| Read positions between my devices: newest wins by each device's clock (§8.10) | A per-buffer counter |
| History for a new device comes from one sibling that must be online; it is whatever that device has | Encrypted history bundles kept by the server for a while; resync from any device |
| A query I close on one device stays open on my others (closing a query only hides it on that device, §8.3) | A query-level `Parted` that hides it on every device |
| Topics settable by any channel member, any member may announce channels; only a listed channel's creator or a network op manages it (§8.1a) | Channel ops / modes (`+t`, `+o`) |
| Query creation races (two members, or two of my devices, opening at once) resolved by group-ID order (§8.3); the peer can make me switch groups once per lower ID it picks | Deterministic query group ID derived from both member IDs, once group state is no longer keyed by group ID alone (two distinct groups with one ID would collide in the MLS store) |
| Authorization uses the *current* network state (ops, binding) | Evaluate each channel commit against the network state as of its epoch (needs cross-group ordering) |
| No history for new joiners, no resync from peers | Optional encrypted history bundles; peer resync |
| Sender-claimed timestamps | Same (display only), plus local receive time |
| Shared files (§8.8): whole file in memory, no resumable or background transfer, no progress beyond "uploading"; a file's chunks are uploaded in one burst (size and timing visible, §13); the local file cache has no size limit and isn't cleared when leaving a network; no thumbnails, so an image is fetched in full to show it | Streamed, resumable transfers with progress; uniform chunk padding and decoy traffic; cache limits and cleanup on leave; small encrypted thumbnails in the message |
| Ed25519 signatures, inside MLS and for rainshadow's own signatures (§4 append keys, KP stores, recovery, previews, link `fp`) | ML-DSA-44 via suite 0x0020 of draft-ietf-mls-pq-ciphersuites-08 (the draft has no hybrid signature), once `openmls_libcrux_crypto` implements it; with the move to openmls 0.10 and the draft-08 code points, or a later protocol bump (#34, wiki Post-quantum) |
| Wakes go to the push relay over plain HTTPS, so the relay sees the sender's IP next to the recipient's token (§8.9) | OHTTP through a gateway run by someone other than the relay's operator |
| The relay batches pushes (§8.9), but it and Apple can still tell which devices are woken in the same batch, i.e. likely co-membership (§13.2) | Decoy wakes, mixing at scale; OHTTP for wakes is the hoster's option |
| One wake request per recipient per message: O(N) in big channels | Relay-side fan-out (careful: a fan-out token is a membership list) |
| Caps are republished on every membership change, so a join or leave in a big channel makes every member with notifications send a `WakeCap` | Batch republishing; caps derived per epoch instead of sent |
| Android notifications through UnifiedPush only; the relay and core take FCM addresses but the Android app has no FCM path | `firebase-messaging` behind a build flag: FCM where Play services exist, UnifiedPush elsewhere |
| The push relay trusts DNS once per Web Push (a rebinding window of one request to a private host) | Pin the resolved address for the connection; or require `--webpush-hosts` |
| Webhooks (§8.12): a channel with a hook needs every member on a release that knows them (older clients count hook entries toward the join cap and heal the epoch); a pointer stale across several epochs loses entries; only the hook's maker can reclaim or show the link | A `HooksCapable` announce gating `/hook add` like `MultiDevice`; keeping the last few epochs' hook keys; a root held by every op |
| Bots (§8.13): the bot mark is the bot's own claim (and with it, who may send activity lines); the gateway's scope limits its API, not what it decrypts; one token gives the whole API | A bot role in the credential, granted by an op and checked like op status; channels that refuse bots; per-route tokens |
| Avatars (§8.14): every member with a picture says it again after each join (up to 48 KiB each, in the 64 KiB bucket), and each of their devices does; one picture per account; no per-channel or per-network picture | The adder hands the joiner the pictures (chunked, like history bundles); one device answers per member; a per-network override |

## 13. What the server learns (POC)

* That a mailbox, slot or KP store with some 32-byte ID exists; its entry count, bucketed
  sizes and timing. For an epoch mailbox (§6.2), its two public epoch keys, and which entries
  were signed with the join key: the external commits to an open channel. Members' commits
  and messages carry the same key and no flag, so only their size tells them apart: a commit
  usually lands in a larger bucket than a chat line.
* **Which client reads and writes which mailboxes.** Each client polls all of its mailboxes
  every 2 s, in a fixed order, from one IP and usually one connection: the current and
  previous epoch mailbox of every group and its Welcome inboxes; every 30 s it also reads its
  KP store's count. So the server can:
  * link one client's mailboxes to each other, and across epochs (the new epoch's mailbox
    shows up in the same poll cycle the old one stops);
  * see which clients poll the same mailbox, i.e. **who shares a group with whom**, and so
    reconstruct the membership graph of every group by IP, without learning names;
  * follow a device's KP store until the next removal rotates it (§7.4), and link its Welcome
    inboxes to each other by who polls them.
  (Earlier text said only "link one client's groups but not name them"; that understated
  it. Fix: §14 M6.)
* **Shared files (§8.8):** a burst of slot PUTs of 768 KiB blobs (plus one smaller) into one
  network's scope from one client, then GETs of the same slots from others. So it sees which
  network a file belongs to (the write goes to `/n/{net}/…`, like every network write),
  roughly how big it is (chunk count, last chunk's bucket), who uploaded it, and who
  downloaded it and when; combined with the epoch mailbox append that follows the upload,
  roughly which group it went to. It never sees the name, type, caption or content, and can't
  tell a picture from a document. A member's app fetches inline images on sight, so those
  downloads are near-automatic, while other files are fetched only when someone saves them.
* **Since v3, per write:** which server network ID (and so which network key) the write is
  for, and the inner ID it is computing the outer one from. A server that logs this (it
  doesn't, §6.5) could group the objects a network writes, and see a network's write volume
  and timing. What it **stores** is only what §6.1 lists: outer IDs, which don't say which
  network they belong to, plus the network IDs, key hashes, ticket hashes and invite-key
  hashes, with the day each network was last written to.
* **KeyPackage stores** (§6.2): each device's Ed25519 key in the network (deposits and counts
  are signed with it, so the server can link the device's stores across generations), the
  hash of its claim token, how many KPs it holds, and when one-time KPs and the last resort are
  claimed: so it sees when a device is being added to groups, and from the claimer's IP, by
  whom. Welcomes are padded to 64 KiB or more, so their size says only whether the group has
  more than a few dozen members.
* **Network creation:** a ticket was redeemed at a time, and a network ID appeared. Whoever
  minted the ticket knows whom they gave it to; the server records neither.
* **Several devices** (§3.2): each device polls my mailboxes from its own IP, so the server
  sees the same mailboxes polled from several places and can link my devices to each other
  (as it links co-members, M6). A device link is an invite key with a 30-minute lifetime
  (invites get 7 days), so the server can tell a device being linked from a person being
  invited, but not whose. History for a new device is a burst of file-chunk slots (size and
  timing visible, like a shared file).
* **Recovery** (§3.3): a recovery link is an invite key with the 7-day lifetime of an invite,
  so the server can't tell the two apart; the offer, request and accept in its mailbox are
  sealed like any other. Bindings and permissions are ordinary sealed app messages. The
  server never sees the recovery key, the account key or who recovered.
* **Webhooks** (§8.12), for a channel that has one: which epoch mailbox the channel is in
  now, as an explicit, signed record rather than something inferred from polls (so it
  survives any future unlinking of polls), and how many commits the channel has had since the
  hook was made (the pointer's counter). It stores only the current pointer. It sees each
  entry's arrival time and size bucket, and the caps registered for the hook (opaque, as
  §13.2), which say how many devices want waking there. It never sees the payload: the
  sealer encrypts it to the epoch's hook key before it arrives. It never learns the hook's
  token (a hash), its root, delegated or attestation keys.
* **Bots** (§8.13): nothing new on the wire; a bot is a member and its gateway a client. It
  polls around the clock from one place, so its traffic stands out from people's, who come
  and go. If the gateway runs on the server's host, whoever runs that host has the gateway's
  data dir and memory: the plaintext of every channel the bot is in. A bot's **activity
  line** is one sealed append per update (at most one per 3 s and ten a minute per buffer,
  plus clears) in the group's epoch mailbox, a chat line's size bucket: the server can't tell
  it from a short message, but sees appends from the bot's client while it works, which hint
  that it is busy in that group. The server keeps the sealed entry for the mailbox's
  retention like any other (clients keep nothing), and it never wakes anyone, so the push
  relay sees nothing of it.
  Members of the group see when the bot is working: that is what it is for.
* **Avatars** (§8.14): a picture is a network-group app message, sealed to the 64 KiB bucket
  where other network-group messages are a few KB, so the server sees that a member of that
  network (it can't tell which) set or changed a picture, and, in the burst of appends that
  follows a join, roughly how many members have one. It never sees the picture or whose it
  is.
* It **never** sees member IDs, nicks, group IDs, epochs (beyond a hooked channel's commit
  count), network or channel names, topics, member lists or message content.

### 13.1 What others on the network learn about secret channels and queries

A **network member** who isn't in a secret channel can derive every device's KP store and its
claim token, but not the Welcome inboxes the KPs name (§4): each one is read only by
whoever claims the KP. Before 0.2.94 every member could derive every member's Welcome inbox
and read the count of every store, and so saw when, how often and (from the Welcome's size)
into roughly how big a group anyone was invited (M1-residual, M2). (An **ex-member** could do
the same until v3: their `network_secret` is rotated away at their removal, §7.4.) Since
0.2.94, a member who claims one of *X*'s KPs, which uses it up, learns:
* the inbox it names, and so every Welcome sent with *X*'s KPs that name the same inbox: those
  *X*'s device deposited in the same 2 days, or, if it was *X*'s last resort, any for as long
  as that stays in the store; for each, that *X* was added to **some** channel or query, and
  when;
* the Welcome's size class: up to a few dozen members, all look the same (64 KiB); bigger
  groups take 256 KiB or more;
* from the MLS Welcome header, the KeyPackageRef of the KP it was encrypted to and the
  ciphersuite.

A member who keeps claiming *X*'s one-time KPs (up to 32 an hour per device, §6.2) pushes
invitations onto the last resort, whose inbox they then know, and whose Welcomes lose forward
secrecy until *X*'s device replaces it (at most daily, §7.3).

The **inviter** learns nothing from my client about my other channels: a Welcome is accepted
the same way whether or not I'm already in a channel of that name (§8.2a; test
`inviter_cannot_tell_whether_the_name_was_taken`).

They do **not** learn the channel's name, whether it is a channel or a query, open or secret,
who sent the invitation, who else is in it, its topic or anything said in it: none of that is
outside MLS, and the Welcome itself is readable only with *X*'s KeyPackage private key. The
same holds for the **server**, which can't even open the envelope; it sees what §13 says.
Open channels stay network-public by design: directory, join slot GroupInfo (including its
label) and join events are visible to every network member.

**Devices** (§3.2): every network member sees how many devices each member has, their
fingerprints, and when one is added or removed. Members of a channel or query see the same for
the people in it (a leaf per device). They don't see what its owner calls a device (`DeviceName` stays
in the devices group), only the made-up name anyone can work out from its fingerprint (§3.2).

**Epoch gossip** (§8.11) names a secret or invite-only channel only inside a query between
two of its members, so no one else learns from it who is in the channel.

An **ex-member of a secret channel** keeps whatever they saw while in it (name, history),
and can't read anything after their removal (MLS FS/PCS).

### 13.2 What notifications reveal (§8.9)

The rainshadow server learns nothing new: caps travel inside MLS and wakes go elsewhere.

* **Members of a group** see that a member has notifications on there, with their level and
  tier, and when it was (re)published. They don't see the APNs token or the relay's key, and
  nothing links one device's caps across groups or networks.
* **The push relay** sees device tokens and when each is woken; how many caps a token has
  (one per group, distinct `cap_id`s); preview sizes (padded); and, until OHTTP, the IP of
  each sender. From timing it can infer which devices are woken together, i.e. who is likely
  in a group with whom. Pushes leave in jittered batches (§8.9), so this narrows to devices
  woken in the same batch, but it doesn't go away. When a device retracts a cap (§8.9) the relay also sees that
  device's IP next to its token, once per republish. It never sees groups, mailboxes, names,
  text or which server.
* **Apple** sees that the app on a device it can tie to an Apple ID got pushes, and when.
* **The push server behind a Web Push endpoint** (ntfy.sh, Mozilla's autopush behind Sunup,
  a Nextcloud, the user's own ntfy) stands where Apple does for an Android device: it sees
  that the device got pushes and when, the relay's IP, and one size for all (the record
  pads). It can't read the body. Unlike Apple it is the user's choice. **Google** stands
  there for an FCM address. The relay additionally sees the endpoint's host, i.e. which push
  service a device uses, and other members can tell a Web Push cap from an APNs cap by its
  length (about 200 bytes more), i.e. an Android device from an iPhone; devices groups name
  the platform anyway.
* **Relay and rainshadow server together** could match an append at *t* to pushes at
  *t* + ε and so tie a mailbox's group to device tokens. The server already infers
  co-membership by IP from polling (M6); this would tie it to tokens, and with Apple's help to
  Apple IDs. That is the cost of notifications, and why they can be turned off (per network
  or for the device).
* **Ex-members** keep the cap they held when removed. My device republishes on the
  membership change and retracts the old cap at the relay (§8.9), so their copy stops
  working as soon as that retraction lands; until then (or for as long as my device is
  offline, at most the cap's 7 days), they can trigger rate-limited wakes, and if my tier
  was `Where` or `Full` they still hold the old notify key and can send previews that my
  extension opens only while that key is still in its keychain (it is replaced with the
  cap).
* **Current members** each wake me through their own slot (§8.9): a burst of 20 wakes per
  conversation, then a minute's pause that the last push announces, and a member's extra
  wakes can't delay or crowd out another member's. That is no more than sending real
  messages would do. With a preview tier each message is its own push, so the relay and
  Apple also see how many messages a conversation had, not only that it was active. `/notify block <nick>` takes one member's slot away in
  that conversation, `/notify quiet` everyone's. The phone can't tell which member a wake came
  from, so finding the one to block is up to the user. The relay sees slot numbers, which
  differ per cap and say nothing about who the sender is.

## 14. Known limitations / roadmap (security review, phase 4)

Fixed in v1 (each with an adversarial test in `rainshadow-core/src/adversarial_tests.rs` or
`policy.rs`): identity binding (C1, H5), commit authorization (C2, H1), first valid commit
wins (H2), snapshot only from the inviter (H3), channels bound to their group (H4),
ciphersuite pinning (M3), server response caps (M4), private file modes (M7), bogus
JoinAccepts ignored (L1), TUI string sanitizing (L2), remote length caps (L3), bounded page
loops (L4).

Fixed in v2: **M1** (Welcome-inbox labels). The label moved into MLS (§8.2); a network member
or ex-member reading Welcome inboxes no longer learns channel names, open/secret or "query"
(tests `m1_*`). Residuals, listed in §13.1: that *some* invitation reached a member and when,
per-member invitation counts, and the group-size bucket of the Welcome. Rotating Welcome-inbox
and KP-store IDs per network epoch (part of M2) would also cut ex-members off from those; not
done yet.

Fixed alongside (no protocol change): channels are keyed by group ID (§8.2a). Before, a
Welcome to a second channel with a name I already used was refused ("already in a channel with
that name"), which told the inviter so and kept me out of the channel, and a secret channel
blocked joining the open channel of the same name. Not fixed by refusing name collisions
(refusals are an oracle for private names), and secret channels' tags don't depend on my other
channels (a collision-only suffix would leak them). Tests:
`rainshadow-core/src/channel_id_tests.rs`.

Fixed in v3: **M5** and the ex-member half of **M1-residual** and **M2**. The server-wide
write token is gone: writes need the network's key and are scoped to it (§6.3), networks are
admitted by owner tickets, and every network removal rotates the network secret (Welcome
inboxes, KP stores, join slots) and the write key, and cascades the member out of channels
and queries (§7.4). `/network kick` exists (§7.5). Tests: `rainshadow-core/src/rotation_tests.rs`, `adversarial_tests.rs` (`m1_*`),
server `tests/api.rs`, and the HTTP end-to-end run.

Fixed in the December 2026 audit (no protocol change; tests in
`rainshadow-core/src/hardening_tests.rs`, `treecheck.rs` and server `tests/api.rs`):
* **Truncated X-Wing keys.** `libcrux-kem 0.0.9`, pinned through `hpke-rs-libcrux 0.7` by
  openmls 0.9's libcrux backend, panics instead of erroring when encapsulating to a public
  key shorter than 1216 bytes (RUSTSEC-2026-0331), and OpenMLS never checks key lengths. A
  KeyPackage, leaf node, Welcome or GroupInfo carrying such a key would have crashed the
  inviter, the joiner or (once merged into a tree) every member on its next path commit, with
  the poisoned tree saved on disk. `rainshadow_core::treecheck` now rejects any remote
  encryption key or init key that isn't 1216 bytes: in `parse_kp`, on every staged commit
  (the tree after it), on every staged Welcome (leaves) and joined group (parent nodes), and
  on a join slot's GroupInfo before the external commit is built.
* **Late messages from a reused leaf.** An application message from a past epoch
  (`max_past_epochs`) was attributed to whoever holds the sender's leaf index *now*. After a
  kick and an invite that reused the index, a message signed by the removed leaf showed as the
  new member's and passed the `Edit` sender check. The signer's credential (verified by
  OpenMLS against the leaf of that epoch) must now equal the current leaf's member ID, or the
  message is dropped.
* **Kicked ops and creators.** `ops` was never pruned when a member left the network, and a
  listed channel's `created_by` kept kick rights, so a kicked op or creator (modified client)
  could remove everyone from a channel before the cascade reached it. Ops are pruned on every
  network commit and when a snapshot is applied; creator rights need current membership.
* **Server: invite mailboxes.** Any network key could re-register (and so revoke) the invite
  key of *any* invite mailbox ID, and could register an "invite key" for the outer ID of
  another network's epoch mailbox and fill it to the entry cap (both need a leaked ID, L6).
  Mailboxes now remember which write path created them (schema 2, `mailboxes.kind`) and
  refuse the other; a registration is replaced only by the same key or after it expired
  (409 `invite_taken`).
* **Unfinished joins.** A joiner whose inviter went away between the Add commit and the
  `StateSnapshot` kept a half-joined network record that refused every further invite from
  that network's members. Such a record no longer counts as "on the network" and is replaced
  by the next accepted Welcome for that group. Channels announced in the gap before the
  snapshot are kept when the snapshot is applied, like nicks.
* **At rest.** A cached shared file (`files/*.bin`, peer-supplied bytes) that happened to start
  with the `RSAR` magic was taken for an encrypted file in a plaintext dir, which made the dir
  refuse to encrypt and the file unreadable; `files/` is no longer sniffed. A plaintext
  `local.json` inside an encrypted dir was tolerated and left on disk; it is now replaced by
  the (empty) state it was read as, encrypted, at the next save.
* **Relay.** A cap's claimed expiry is bounded to `CAP_LIFETIME_MS` plus a day of skew, and the
  caps folded into one scheduled push are capped at 64 per device (anyone with the relay's
  public key can mint caps). A relay URL with a path is refused in settings instead of being
  accepted and then dropped at send time. `wake::KeyPair` wipes its seed on drop.
* **Transport.** `[::1]evil.com` and the like no longer count as loopback (the URL parser
  refused them anyway).
* **Last op.** `/deop` of the only op is refused: a network with no op could never again
  invite, kick or manage listed channels (any client could still do it with a modified
  build; this protects against the honest mistake).
* **FFI secrets.** The two calls that hand the app a secret (`push_notify_keys`, the
  Android biometric wrapping key) serialize it by hand into a zeroizing buffer instead of a
  `serde_json::Value`, so no unwiped copy is left on the Rust heap.

Fixed in the second pass of the audit (2026-12-12, release 0.2.30; no protocol change):
* **External join to a truncated `external_pub`.** The join-slot check covered the
  GroupInfo's ratchet tree but not its `external_pub` extension, to which the external commit
  encapsulates its init secret. Any network member can write a channel's join slot, so a
  GroupInfo with a 10-byte `external_pub` crashed every member who ran `/join` on that open
  channel (libcrux-kem, RUSTSEC-2026-0331). `treecheck::group_info_ok` now requires a
  1216-byte `external_pub` as well. Test: `truncated_external_pub_in_a_join_slot_is_refused`.
* **Server: squatted dormant mailboxes.** The sweep forgot idle mailbox rows after two TTLs,
  kind included, so anyone with a network key and a dormant group's leaked outer ID could
  register an invite key for it and append once; every member write then came back 401 and
  the group could never move to a new epoch. A scoped stored ID is a hash nobody can pick, so
  a scoped append now takes such a mailbox back (junk and registration dropped), and a live
  scoped mailbox can't be registered at all (409 `invite_taken`). Tests:
  `a_dormant_scoped_mailbox_cannot_be_squatted_by_an_invite_key`,
  `invite_keys_cannot_write_into_scoped_mailboxes`.
* **Server: invite mailbox caps.** Whoever holds an invite link could store 16384 × 1 MiB in
  its mailbox. Invite mailboxes now take 64 live entries of at most 64 KiB
  (`MAX_INVITE_ENTRIES`, `MAX_INVITE_PAYLOAD`). Test: `invite_mailboxes_have_small_caps`.
* **Client: response size.** Every server response was read to its end into memory, so a
  hostile or broken server could crash the app on each 2-second poll. Bodies are now capped at
  8 MiB, by declared length and as they stream. Tests: `tests/transport_cap.rs`.
* **Devices: removal reaches every network.** `/device remove` skipped networks whose server
  was marked offline at that moment, with no retry and no warning, so a stolen device kept
  those networks. The removal is now kept in `pending_device_removals`, said in the status
  buffer, and retried every pass. Test: `removing_a_device_reaches_offline_networks_later`.
* **Devices: joiners can link.** `MultiDevice` was announced once, and a joiner can't read
  epochs before its Welcome, so only the network's creator (and whoever joined before everyone
  else) could ever link a device. Members now re-announce when someone joins. Test:
  `a_joiner_can_link_a_device`.
* **Devices: offered Welcomes.** A Welcome my sibling sends for an offered network must carry
  that network's group ID, and the offer's name is sanitized before it is shown. Test:
  `an_offered_welcome_must_match_the_offer`.
* **Relay: tokens in logs.** A failed APNs request was logged with reqwest's error text, whose
  URL ends in the device token, against §8.9. The URL is stripped. Test:
  `request_errors_do_not_name_the_token`.
* **Relay: memory.** The rate table's default of 200 000 devices could reach about 680 MiB of
  self-minted state against a 128 MiB container, an OOM kill rather than dropped wakes. The
  default is 16 384 (`--max-tokens`), bounded by `MAX_TOKEN_STATE_BYTES`; requests get a 10 s
  deadline, a cap of 256 in flight (more are refused with 503) and a 10 s header-read
  timeout, like the server's. Test: `the_default_rate_table_fits_in_memory`.
* **Relay: cap lifetime.** `CAP_LIFETIME_MS` is 7 days (was 30) and `CAP_REFRESH_MS` 2 days
  (was 7), bounding how long an ex-member's copy of a cap keeps working (§13.2).
* **Last op leaving.** `/network leave` by the only op of a network that still has members
  is refused, like `/deop`. And a de-op that would leave no op is ignored on receipt by every
  client (all see the same log, so this can't fork), which closes the race of two ops
  de-opping each other in the same window. Tests:
  `the_last_op_cannot_leave_a_populated_network`,
  `a_deop_that_would_empty_ops_is_ignored_on_receipt`.
* **Remote strings in the terminal client.** A topic or part reason was only length-checked
  at receipt, and the TUI printed each of its lines as a separate `--` system notice, so a
  member could forge client messages. Topics and reasons are flattened with `strip_unsafe`
  at receipt, like network and device names; a reaction with control characters is dropped.
  Test: `topics_and_part_reasons_are_flattened_at_receipt`.
* **Saved files.** Saves create the file with `create_new`, so a planted symlink (dangling
  ones pass an `exists()` check) is never followed. The TUI's `file://` links on saved paths
  cover only files `/open` would open. `open` is called by absolute path. A failed
  quarantine tag is reported and the file isn't opened. Test:
  `save_does_not_follow_a_dangling_symlink`.
* **iOS device link copy.** "Copy device link" went to the general pasteboard with no
  local-only flag or expiry (Universal Clipboard would sync a 30-minute identity grant to
  every signed-in device); it now copies like the invite link: this device only, cleared
  after two minutes.
* **FFI buffers.** The two secret-bearing replies are built in exact-capacity buffers (a
  growing `String` frees its earlier buffers unwiped) and the core returns notify seeds in a
  `Zeroizing` vector. A JNI array copy that fails is an error, not an empty body: an empty
  `send_file` body would have published an empty file under the user's name.
* **Dependencies.** `postcard` without default features drops `heapless` (nine unsound
  advisories) from every binary; the relay signs APNs tokens with p256 0.14 (crypto-bigint
  0.7, RUSTSEC-2026-0387 patched); `.cargo/audit.toml` rationales corrected (the
  curve25519-dalek bug needs a nightly compiler, not a cfg; the SQLite CVE is a local `-wal`
  file attack; the second libcrux panic is on a locally drawn seed). Actions are pinned by
  commit SHA with Dependabot keeping them current; `*.p8` is ignored by git; `SECURITY.md`
  points at private vulnerability reporting, which is now enabled on the repository.

Fixed from the second pass's open list (2026-12-12, release 0.2.32; no protocol change):
* **Poisoned tree on disk.** The treecheck guards cover new input (Welcomes, GroupInfos,
  KeyPackages, commits) but a client that merged a leaf with a truncated key before 0.2.24
  kept it, and its next path commit still panicked in libcrux-kem: `commit_with` builds the
  commit (which encapsulates to every copath node) before `check_staged` sees the result.
  `commit_with` now runs `tree_ok` on the saved tree before building, and refuses with a
  `NotPermitted` error that says to leave and rejoin. Reading and sending in the group still
  work. Test: `poisoned_tree_on_disk_refuses_path_commits` (a short-key leaf is merged
  through OpenMLS directly, past the guard, then a rekey must error, not panic).
* **Unbounded op grants.** An `Op { grant: true }` for an ID that isn't in the network group
  is ignored on receipt (`ops` was already capped to members on every network commit, so
  only grants to non-members could bloat it or park op status for someone not yet joined).
  Test: `an_op_grant_to_a_non_member_is_ignored`.
* **FFI lock race.** A call could clone the `Client` before `lock` took the slot and register
  its abort handle after `lock` had drained the in-flight list, then run to the end with the
  data key alive. Calls now take a `CancellationToken` from `State` *before* they start and
  run under it; `lock` swaps the token once the slot is empty and cancels the old one, so a
  late starter is dropped too. A `lock` that still finds the data dir held answers `busy`
  instead of a silent `false`. Test: `lock_aborts_call_registered_late`.
* **Openable file types.** `OPENABLE_EXTS` (§8.8) is PDF, plain text, PNG/JPEG/GIF/WebP/BMP,
  MP3/M4A/AAC/WAV/FLAC and MP4/MOV/M4V: formats every supported OS renders with its own
  code. Office documents, RTF, EPUB, HEIC, TIFF, Ogg, WebM and Matroska can be saved but no
  longer opened from rainshadow. Test: the `files` tests in `rainshadow-proto` and the
  desktop's `files.test.ts`, which keeps the TypeScript copy equal to the Rust list.
* **Server load shedding.** The server and the relay put `tower::load_shed` outside the
  in-flight cap: a request arriving while every slot is taken gets 503 at once instead of
  waiting for a slot until the 60 s deadline, so slow unauthenticated requests stall only
  themselves. Public deployments should still rate-limit per IP at the proxy (docker/README).
  Tests: `requests_past_the_in_flight_cap_are_shed_not_queued` (server and relay).

Resource exhaustion by anyone who can reach the server (2026-12-12, release 0.2.44; the API
gains `POST /v2/fetch`, older clients and servers interoperate):
* **Batched reads.** A client's poll was one `GET /v2/mailbox/{id}` per mailbox every 2 s,
  with every stored ID in a URL path. The poller now sends one `POST /v2/fetch` per server
  with all its (ID, cursor) pairs in the body (§6.2), and loops on the prefix the server
  answers. A server without the route (404) is remembered and read one by one. This is also
  most of L6: fetch IDs no longer appear in paths; slot and KP-count reads still do. Tests:
  `fetch_batch_answers_each_mailbox_in_order`, `fetch_batch_stops_at_the_payload_budget`,
  `fetch_batch_rejects_bad_requests` (server); `fetch_group_tests` (core).
* **Two request pools.** Unauthenticated and keyed routes had one in-flight cap, so anyone
  could fill it with slow reads and stall every member's writes. They now have separate
  pools (§6.5), and a keyed route answers 401 before the pool to a request without a
  well-formed bearer key. Tests: `anonymous_requests_cannot_take_keyed_slots`,
  `keyed_requests_without_a_bearer_never_reach_the_pool`.
* **Body caps before checks.** `POST /v2/networks` read up to ≈1.4 MiB before looking at
  the ticket, so an anonymous slow upload held a slot for up to 60 s. Routes that carry only
  hashes and tickets now take 1 KiB, a fetch batch 64 KiB, refused as the body streams in.
  Test: `small_bodies_are_capped_before_any_check`.
* **Connection limits.** The request cap counted requests, not connections: a connection
  idle, mid-handshake or trickling headers held a descriptor and TLS state unbounded, and the
  10 s header timeout applied to HTTP/1 only while TLS advertised h2. The server now caps open
  connections (`--max-connections`, 1024, enforced in the acceptor so a TLS handshake can't
  start without a permit), drops any connection that sends nothing for 10 s after accept, and
  pings HTTP/2 connections (30 s interval, 20 s timeout, 32 streams each). Test:
  `connections_past_the_cap_are_closed_at_accept`.

Fixed from the open list, worked by a team of agents (2026-12-12, release 0.2.56; no protocol
change; `FormerMembersSnapshot` is appended as a new `AppBody` variant that old clients skip):
* **Resurrected member ID (High).** An op could Add a KeyPackage carrying a kicked member's ID
  under a key of their own; the new leaf inherited the nick and could `Edit` the old member's
  lines in every channel it joined. Every client now keeps the IDs of former members (from the
  commits it merges; joiners from the adder's `FormerMembersSnapshot`) and rejects a network Add
  of one; leavers' nick claims are pruned. Only new clients reject such an Add, so a mixed network
  could fork if an op attempted one before everyone updated. Test:
  `an_op_cannot_resurrect_a_kicked_member_id`.
* **KeyPackage burned by a bad Welcome (Medium).** A Welcome to a KeyPackage an earlier Welcome
  had used up (a server handing one KeyPackage to two claimers) was skipped silently while the
  inviter believed it arrived. A single-device client now counts these, says so in the network
  buffer with what to do, and refills its stores. Test: `an_unmatched_welcome_is_reported`.
* **Relay cap minting (Medium).** Anyone with the relay's public key could mint caps for made-up
  tokens, fill the rate table and spend pushes. The relay now rate-limits every POST per client
  IP (10/s, burst 100), pauses tokens Apple reports as bad for an hour, and holds all pushing for
  30 s when bad tokens arrive in bulk; `--trust-proxy` makes it read `X-Forwarded-For` behind a
  proxy. Tests: `source_bucket_limits_posts_per_ip`, `bad_device_tokens_are_paused`.
* **Wake spam, cap retraction (Medium, partial).** Republishing a wake cap never invalidated the
  old one at the relay, so a removed member's copy worked for the cap's remaining life. Devices
  now retract a replaced or withdrawn cap (`POST /v1/retract`, proven by the device token, which
  only the publishing device and the relay know), and `/notify quiet` withdraws the cap for that
  conversation. Per-sender limits inside a cap still need sender-bound tokens, so #17 stays open.
  Tests: `retracted_cap_no_longer_wakes`, `republishing_retracts_the_old_cap_at_the_relay`.
* **Removal window (Medium).** After `/network kick` the kicked member could still read channel
  messages until another member's cascade commit landed, at least 10 s later. The op that kicks
  now commits the cascade for every channel it is in inside the same call, so nothing sent after
  the kick is readable by the ex-member there; channels the op isn't in still use the delayed
  cascade. Test: `a_kick_removes_the_member_from_shared_channels_in_the_same_pass`.
* **Inline image dimensions (Medium).** `file_preview` handed clients any PNG, JPEG, GIF or WebP
  under 16 MB by magic bytes alone; a 20000×20000 PNG is a few KB on the wire and 1.6 GB decoded,
  and killed the iOS app each time its line scrolled into view. The core now reads the size from
  the header and refuses images over 8192 px on a side, or 8192² px in all, for every client (the
  line shows a file card instead); the iOS app also downsamples to 2048 px like Android. Tests:
  `sniff_image_refuses_huge_dimensions`, `file_preview_refuses_huge_dimensions`.
* **Server move showed keys to an unverified host (Medium).** `/server move` proved the new URL
  was the same server by fetching each network's live write key from it, before anything had
  verified the host. The server now has `POST /v2/n/{net}/key/probe`, which answers whether it
  knows a key from a hash of the stored key hash; the client sends that value and the key stays
  home. Servers from before the probe are refused unless the member adds `--force`. Tests:
  `server_move_never_shows_keys_to_an_unverified_server`, `key_probe_answers_by_hash_without_the_key`.
* **At-rest migration: a failed recovery no longer lets the client save in the old format
  (Low).** If turning encryption on or off failed after the commit point and recovery failed too,
  the client kept its old key and its next save wrote beside a committed `migration.json`, which
  the next open then overwrote with the older `.migrating` copy. The store is now poisoned after a
  failed recovery: every save is refused with an error that says to restart, and the restart
  finishes the migration. Test: `a_failed_migration_recovery_blocks_further_saves`.
* **Mailbox IDs in proxy logs (docs, #9 stays open).** The server itself logs no request paths.
  The operator guide now has "Keep request paths out of proxy logs" with Caddy and nginx
  configuration and a Cloudflare note. Moving the IDs out of URL paths needs a protocol bump.
* **Preview replay (Low).** A sealed notification preview had no timestamp and empty
  associated data, so the push relay could re-attach an old preview to a later push. Previews
  now carry the sealing time and are bound to the recipient's wake cap; the notification
  extension opens each under its own cap and shows nothing older than an hour. Older clients'
  previews show as "New activity" on updated phones until those clients update. Test:
  `stale_preview_is_dropped`.
* **Pre-devices joiners (Low, gated).** KeyPackages now advertise device support
  (`label::DEVICES_EXTENSION_TYPE`). The JoinRequest refusal and network-Add check for leaves
  without it exist behind `REQUIRE_DEVICE_CAPABLE_JOINERS` (off) until every client advertises
  it; flipping it in a mixed fleet would fork the group, so #25 stays open. Tests:
  `a_pre_devices_client_cannot_join_a_multi_device_network`,
  `a_pre_devices_client_can_still_join_while_the_gate_is_off`.
* **Secrets not wiped (Low).** `Secret32` and `SealKey` (network secrets, write keys, invite and
  join secrets, notify seeds, file-share secrets, envelope seal keys) were `Copy` and never
  zeroized, so every holder left the bytes in memory until something overwrote them. They are no
  longer `Copy`, wipe themselves on drop, and the notify-seed list is built in a wiped buffer from
  the start; compile-time assertions pin both properties. Wire format unchanged. Tests:
  `secrets_are_wiped_on_drop`, `secrets_keep_their_wire_format`.
* **Ghost leaf after an unfinished join (Low).** If the inviter's client died between the Add
  commit and the snapshot, the joiner's leaf stayed in the network group forever, nickless and
  holding no secret. Every member now remembers new members it saw added without a nick, and an
  op's client removes a leaf still silent after 10 minutes (`GHOST_LEAF_MS`); a joiner that comes
  back later rejoins with a fresh invite. Test: `an_op_removes_a_leaf_that_never_spoke`.
* **Device sweep race (Low).** Two of my devices opening a query with the same peer at once ended
  up in different query groups, and my other devices kept whichever Welcome reached them first.
  Of two query groups with one peer, every device of both members now keeps the one with the
  lower group ID, so all converge; the sweep brings the rest in (SPEC §8.3 has the trade-offs).
  Test: `two_devices_opening_the_same_query_converge`.
* **Android biometric unlock robustness (Low).** A Keystore error (a corrupt or unrecoverable
  entry) surfaced as a raw exception string and skipped the cleanup, and `enable_biometric_key`
  could be cut off by a lock between writing the vault's wrapping and answering, leaving
  biometrics offered that always failed over to the passcode. Every Keystore call now falls back
  to the passcode with a plain message and forgets the sealed key; `enable_biometric_key` and
  `set_biometric` run to completion under a lock. Test: `enable_biometric_key_not_aborted_by_lock`.
* **Biometric wrapping key crosses to Kotlin as bytes (Low, part of #20).** `enable_biometric_key`
  returned the key as base64 inside a JSON string, so Kotlin held an immutable `String` copy until
  garbage collection. It now returns raw bytes the app wipes after sealing. The passcode in both
  apps' runtimes and the base64 argument of `unlock_biometric` remain (#20 stays open).
* **Push relay linked two TLS crypto providers (Low).** reqwest's `rustls-tls` brought ring in next
  to the aws-lc-rs provider the server and core use. The relay now builds its APNs client from the
  same TLS config as the core (aws-lc-rs, TLS 1.3 only, X25519MLKEM768 first, HTTP/2 ALPN);
  `cargo tree -i ring` is empty on every target.
* **CI tool versions pinned, release builds use `--locked` (Low).** cargo-audit, XcodeGen (release
  zip with a SHA-256 check) and segno (`pip --require-hashes`) are pinned; the desktop, Android and
  iOS release builds and the FFI tests pass `--locked`, so a lockfile rewrite fails the build
  instead of going unnoticed.
* **TUI dropped unmaintained chrono (Low).** The terminal client formats times with jiff;
  `/set timestamp` formats and rendering are unchanged. chrono remains in `Cargo.lock` only through
  a weak optional feature of serde_with that nothing enables, so RUSTSEC-2026-0543 is ignored in
  `.cargo/audit.toml` with that reason.
* **Markdown URL parsing was quadratic in trailing punctuation (Low).** `url_end` recounted
  parentheses over the URL for every trailing character it stripped; the TypeScript port also
  allocated per strip. Both now count once. Test: `url_end_trailing_parens_is_linear` (Rust and
  vitest).

Fixes in release 0.2.73 (2026-12-13; no protocol bump, older clients and servers interoperate):
* **IDs in URL paths (L6, Medium).** Every route that took a mailbox, slot, KP store, invite or
  network ID in its path has an ID-free twin that takes the IDs in the `X-Rainshadow-Net` and
  `X-Rainshadow-Id` headers (§6.2), so reverse-proxy access logs no longer record them. Servers
  advertise `ids-in-headers` in `/v2/info` and keep the legacy routes; clients use the header
  routes when the server advertises them and fall back otherwise. Tests:
  `ids_never_appear_in_request_paths`, `clients_fall_back_to_path_routes_on_older_servers` (e2e),
  `id_free_routes_take_ids_in_headers`, `legacy_path_routes_and_header_routes_share_state` (server).
* **Invite-only race (Medium).** The invite-only mode now also lives in the channel's MLS group as
  a GroupContext extension (`0xF2C7`, §8.1a), set and lifted by the creator or an op with commits
  ordered among the channel's own. Members reject external commits while it is set, and nobody
  republishes JoinInfo, so a member that hadn't seen the `ChannelUpdate` can no longer reopen the
  channel. MLS admits the extension only while every leaf supports it; a channel that still holds
  an older client keeps the directory-only protection until it updates. Tests:
  `a_stale_member_commit_does_not_reopen_an_invite_only_channel`,
  `the_invite_only_lock_waits_for_leaves_that_predate_it`.
* **Envelope version (Low).** Envelope version 1 binds the version byte into the seal AAD (§5);
  readers accept versions 0 and 1, so a relabelled envelope fails its tag check in either
  direction. Writers stay on version 0 until every client reads version 1
  (`WRITE_BOUND_ENVELOPE`). Test: `envelope_version_is_bound`.

Fixes in release 0.2.77 (2026-12-14; no protocol bump, but clients older than 0.2.73 can't use
servers or read envelopes from this release):
* **Pre-devices joiners (Low, #25).** The JoinRequest refusal and the network-Add check for
  leaves without device support (§7.2) are always on; the `REQUIRE_DEVICE_CAPABLE_JOINERS` gate
  is gone. An op's client refuses a joiner whose client predates devices, and every member
  rejects an Add of such a leaf. Tests: `a_pre_devices_client_cannot_join_a_multi_device_network`,
  `a_pre_devices_client_is_refused_even_before_anyone_links_a_device`.
* **Proxy edge (Low, #55).** The legacy routes with IDs in the path are removed; those paths
  answer 404. Clients no longer fall back to them: a server without `ids-in-headers` gets a "too
  old, update it" error (§6.2). The TLS-terminating edge still sees the ID headers and bearer
  keys; §6.6 and the wiki's Run a server page cover logging and tunnel choice. Tests:
  `legacy_id_paths_are_not_found` (server), `ids_never_appear_in_request_paths`,
  `clients_refuse_servers_without_ids_in_headers`, `a_downgraded_server_gets_no_ids_in_paths`
  (e2e).
* **Envelope version (Low, #29).** Writers produce version 1 envelopes, which bind the version
  byte (§5). Readers still accept version 0 for entries, slots and files stored before. Test:
  `envelope_version_is_bound`.

Fixes in release 0.2.81 (2026-12-14; no protocol bump, but wake caps, wake requests, device
links and the mobile apps' bridge calls changed shape, so every client, the push relay and the
apps update together; existing data dirs load as they are):
* **Wake spam (Medium, #17).** Any member holding my wake cap could spend its whole rate
  limit, and its wakes folded into the next push and replaced the preview. Caps are now
  sender-bound (§8.9): each member's device gets a slot and a token only it can read, the
  relay limits wakes per slot (one a minute per cap) and drops the extras instead of folding
  them, and `/notify block <nick>` republishes the cap without that member's slot and retracts
  the old one. The relay learns only a slot number per cap. Tests:
  `one_sender_cannot_spend_the_whole_cap`, `wakes_without_their_slot_token_are_dropped`
  (relay), `sender_tokens_reach_only_their_device` (proto),
  `blocking_one_sender_leaves_the_others` (core).
* **Secrets in app runtimes (Low, #20).** Passcodes and the Android biometric wrapping key
  were JSON string arguments, so the apps held immutable string copies until garbage
  collection. They now cross the bridge as a byte body each app wipes after the call, and Rust
  moves it into a wiped passcode string; the JSON forms are refused (§9.1). The iOS
  notification extension reads the notify keys only for one `rs_open_preview` call, passes the
  keychain's bytes undecoded and zeroes them (§8.9). Tests:
  `secrets_cross_the_bridge_as_bytes_only`, `passcode_bodies_are_moved_not_copied`.
* **Leaked device link (Medium, #24).** A device link admitted the first device that used it.
  Both devices now show a 6-digit code bound to the link, the new device's key and a nonce sent
  after its request, and the linking device admits it only when the user types that code
  (`/device confirm`, §3.2). Recovery is also offered at first use: creating or joining a
  network without a recovery key suggests one until it is set up or skipped (§3.3). Tests:
  `a_leaked_device_link_needs_the_confirmation_code`, `link_codes_cover_the_whole_handshake`,
  `recovery_is_suggested_at_first_use`.
* **IDs in error text (docs).** Transport errors carry the request URL, but since 0.2.77 no
  request path or query carries an ID (`ids_never_appear_in_request_paths`), so the row is
  gone.

Fixes in release 0.2.84 (2026-12-14; server API v3 and database schema 3: clients and the
server update together, and existing data dirs and databases migrate on open, §6.7):
* **Junk commits (H2-residual, Medium, #11).** Anyone holding the network key and an epoch
  mailbox's ID could fill its 16-commit cap with junk and block membership changes and
  external joins for that epoch. Epoch mailboxes are now signed (§4, §6.2): the ID is bound to
  two keys derived from the epoch, and the server takes only appends signed by one of them,
  refuses replays, and caps only the external commits. Ex-members, squatted keys, network
  members outside a group and a proxy that saw a write can't post there at all. A network
  member can still fill an open channel's external-commit cap, which blocks external joins
  until the next member commit, and members can still spam their own group; the row below
  is narrowed to that. Tests: `junk_commits_without_the_epoch_key_are_refused` (core and
  server), `member_commits_survive_a_full_join_cap`, `join_signed_appends_are_capped`,
  `concurrent_commits_get_a_total_order`.
* **Ghost member (Low, #13).** A joiner that backed off from a plausible junk commit left a
  leaf that members had accepted. Outsiders can no longer post anything ahead of a joiner,
  and the joiner skips entries that aren't commits for its group and epoch (it reads the
  content type inside the envelope). What's left needs a network member who crafts a
  well-formed external commit that members reject; it is part of the H2-residual row. Test:
  `external_join_survives_outsider_junk`.
* **Commit flag (L7, Low, #10).** The client-set commit flag is gone from appends and fetches;
  the server refuses it. Members sign commits and messages with the same key, so the server
  no longer knows which of their entries are commits, except by size. It does see which
  entries are external commits. Narrowed row below. Test:
  `junk_commits_without_the_epoch_key_are_refused` (server; fetches carry no flag).
* **Key squatting (#5): not fixed.** Server-verifiable rotation can't work while the server
  can't read MLS: the epoch keys it could check a rotation against belong to the epoch the
  removal commit is posted in, which the removed member holds, and nothing it sees says which
  epoch follows that commit. The row stays, with that reason.
* **Existing state.** A data dir from an older client loads: each group's current epoch
  mailbox moves to its new ID, and the old one is read once, commits included (§6.7). Server
  schema 3 keeps every stored entry. Tests: `state_from_before_signed_epochs_keeps_working`,
  `schema_2_database_migrates_to_signed_epochs`, `the_commit_flag_is_refused`.

Fixes in release 0.2.87 (2026-12-14; no protocol bump: older clients skip `EpochSeen`, and the
relay's API is unchanged):
* **Forks and withholding (L5, #8), narrowed.** Members gossip epoch authenticators between
  the network group and open channels (§8.11). A member at the same epoch of the same group
  with a different authenticator, or still short of an epoch another member reached after 5
  minutes, is warned in that group's buffer. Secret and invite-only channels and queries are
  left out, because gossiping them would reveal who shares them; the row below is narrowed to
  that. Tests: `a_forked_open_channel_is_noticed_in_the_network_group`,
  `matching_authenticators_raise_nothing`, `secret_channels_are_never_gossiped`,
  `a_member_held_back_is_warned_after_the_grace`.
* **Push metadata (#15), accepted.** The relay sends pushes in jittered batches, in random
  order, with a window of `--batch-window` (default 3 s, §8.9), so devices woken together
  are harder to link by timing. What's left is accepted (below). Test:
  `wakes_are_released_in_batches`.
* **Accepted by design:** M6 (#7), Secrets in app runtimes (#20) and Any device is you (#24)
  moved from the table to the accepted list below it.

Fixes in release 0.2.91 (2026-12-14; no protocol bump, but previews, the extension's
`rs_open_preview` and the encrypted file format changed: update every client and the iOS app
together. Encrypted data dirs migrate on their first open; older builds can't read them after):
* **Preview spoofing (#16), fixed.** Senders sign previews with their leaf's key, over the
  recipient's cap; the iOS extension shows one only if a device in that cap's roster signed it,
  with the roster's names (§8.9). Tests: `signed_preview_names_its_signer`,
  `a_forged_preview_shows_the_generic_text` (core and FFI).
* **At rest (#28), narrowed.** Encrypted files carry a counter bound into their AAD, checked
  against `counters.json`, and the highest counter and "this dir is encrypted" are kept
  outside the dir, so a rolled-back file, a rolled-back dir and a planted plaintext dir are
  refused (§9.1). Sizes, counts and mtimes still show, and plaintext from before encryption can
  survive in snapshots and backups; the row below is narrowed to that. Tests:
  `a_rolled_back_file_is_refused`, `a_planted_plaintext_dir_is_refused`,
  `an_encrypted_dir_from_before_counters_migrates`.

Fixes in release 0.2.94 (2026-12-14; server API v4 and database schema 4: clients and the
server update together. Data dirs and server databases carry over on their own, §6.7):
* **KeyPackage stores (M2, #4), narrowed.** A device's store is bound to its key in the
  network: only the device deposits (no junk) and reads the count (no watching), and claims
  need a token derived from the network secret. A store keeps a last-resort KP, so draining it
  no longer stops invitations, and hands out at most 32 one-time KPs an hour (§4, §6.2). The
  row below is narrowed to what members can still do. Tests:
  `a_member_without_the_claim_token_cannot_drain_a_store`,
  `only_the_owner_deposits_and_reads_the_count`, `an_empty_store_hands_out_its_last_resort`,
  `claims_past_the_hourly_cap_get_the_last_resort` (server);
  `a_member_cannot_fill_or_watch_another_members_store`,
  `draining_a_store_doesnt_stop_invites` (core).
* **Invitation timing and size (M1-residual, #3), narrowed.** Each KP names a Welcome inbox
  that only its claimer learns; a device makes a new one every 2 days and with every
  generation. Welcomes are padded to at least 64 KiB, so groups up to a few dozen members
  look alike (§4, §5). Decoy Welcomes are not done (deferred). Tests:
  `a_member_cant_tell_when_another_was_invited`,
  `welcomes_of_different_group_sizes_look_alike`, `m1_welcome_inboxes_reveal_no_group_label`,
  `an_upgraded_device_reads_its_old_inbox_for_a_while`, `inboxes_rotate_and_retire`.

Fixes in release 0.2.99 (2026-12-14; no protocol bump and no server change. This release is
compatible with 0.2.94 clients and servers in any mix: 0.2.94 clients drop `EpochSeen` in a
query and merge the healing commits like any other update. Data dirs load as they are):
* **Forks of secret and invite-only channels (L5, #8), narrowed.** Members compare each
  secret or invite-only channel's epoch authenticator pairwise, inside a query they already
  share with up to 3 other members of it (§8.11). Nobody outside the pair learns who shares
  the channel. Queries stay unchecked; the row below is narrowed to that. Tests:
  `a_forked_secret_channel_is_noticed_in_a_shared_query`,
  `pairwise_gossip_reaches_no_one_outside_the_pair`.
* **Full join caps (H2-residual, #11), narrowed.** A member that rejected a full cap's worth
  of entries in an open channel's epoch moves the channel to a fresh epoch with an update
  commit after a delay, and republishes the join info (§8.1). The delay doubles with each
  flooded epoch in a row, up to an hour, and members are staggered, so a flood forces at
  most one commit per delay. A joiner refused by the cap is told to try again later or ask
  for an invite. Peer confirmation of external joins isn't done: joiners would wait for a
  message that 0.2.94 members never send. Tests: `a_full_join_cap_heals_with_a_member_commit`,
  `junk_join_floods_cannot_force_endless_commits`.

Still open, by design or because the fix is a redesign. Each row is a GitHub issue labelled
`known-limitation` (https://github.com/vfilby/rainshadow/issues?q=label%3Aknown-limitation):

| ID | Limitation | Intended fix |
|---|---|---|
| M1-residual | Since 0.2.94 only whoever claims one of a member's KPs learns the Welcome inbox it names (§13.1). A member who claims one sees, for the next 2 days of that device's KPs (or as long as the last resort they got stays), that the member was invited, and when. Welcomes to groups of more than a few dozen members are bigger (256 KiB and up). The server sees all of this, and who claimed. | Decoy Welcomes (deferred); a fresh inbox per KP once clients can read many inboxes cheaply. |
| M2 | Every current member holds every store's claim token, so one can still claim a member's one-time KPs, up to 32 an hour per device. Invitations then use the last resort, whose Welcomes lose forward secrecy until the device replaces it (at most daily), and whose inbox the drainer knows. | Per-member claim credentials the server can rate-limit without learning who claims (anonymous tokens). |
| Key squatting | Any holder of a still-valid network key may register a successor (§7.4), because the server can't verify MLS. A removed member running a modified client can do so during the 300 s grace and keep **write** access to the network's scope: storage abuse within that network. They can't compute any current object ID, so they read nothing and can't touch the network's real mailboxes. The same holds for 7 days after the grace (the rekey window), which exists so honest members can't be locked out. A current member can also register a successor at any time, which makes every member rekey (a network commit) within about a minute: a nuisance, like H2-residual, not a lockout. Only if every honest member stays offline for the whole 7-day window after such a registration does the network become unwritable. Write revocation therefore holds against stock clients, and is bounded (storage, 7 days to start) against modified ones. Since 0.2.84 such a key can't write to any epoch mailbox either (§6.2). Server-verifiable rotation doesn't help: the epoch keys the server could check belong to the epoch the removal is posted in, which the removed member holds (§7.4). | Per-network quotas; Privacy Pass-style tokens; a rotation the server accepts only when more than one current member's device confirms it, which needs the server to count members it can't see. |
| L5 | Epoch gossip (§8.11) covers the network group and open channels in front of everyone and, since 0.2.99, secret and invite-only channels pairwise, in queries their members already share. A server that forks or withholds a query goes unnoticed: no other group holds just its two members. A secret or invite-only channel is checked only between members who have a query with each other (up to 3 per member and channel). A member can also make others warn by lying about an authenticator (the warning names it). | Compare query authenticators out of band (a safety-number style check). |
| L7 | Size buckets still let the server tell members' commits (usually a larger bucket) from chat in an epoch mailbox, and it sees which entries are external commits (signed with the join key) and each mailbox's two public epoch keys. Routes tell KP stores and slots (GroupInfo, file chunks) from append logs. The commit flag is gone (0.2.84). | Pad handshake messages and chat to shared buckets, with decoy traffic. |
| H2-residual | Since 0.2.84 only holders of an epoch's keys can post to its mailbox. Every network member can read an open channel's join key, so one can fill the epoch's 16 external-commit slots with junk, which blocks external joins until a member's commit moves the channel to a new mailbox (members can still invite). Since 0.2.99 members make that commit by themselves (§8.1), but each flood still blocks joins for the delay, 1 minute at first and up to an hour while the flooding goes on, and costs one update commit per delay. One can also post a well-formed external commit that members reject (a bad confirmation tag, say), which makes a joiner back off; if members accepted the joiner's commit, its leaf stays as a ghost until it joins again (a join resyncs its leaf). Members of a group hold its member key and can spam it, as any insider can disrupt their own group. | Peer confirmation of external joins (a member acknowledges the join in the new epoch, and the joiner waits for it before backing off), once no client predates it; rate-limited anonymous tokens per member. |
| Pinned crypto deps | openmls 0.9 pins `libcrux-kem 0.0.9` and `libcrux-hmac-drbg 0.0.1` (panics on malformed or odd-length input, RUSTSEC-2026-0329/0330/0331) and, through its optional sqlite storage's `links = sqlite3`, `rusqlite 0.37` (bundled SQLite with CVE-2026-119375). The client never hands libcrux an unchecked key length (treecheck) and the server only binds client bytes as blobs. `.cargo/audit.toml` lists each ignored advisory with its reason; CI runs `cargo audit`. | Move to openmls 0.10 / `openmls_libcrux_crypto` 0.5 when released, then drop the ignores. 0.10 changes `DeriveKeyPair` for the X-Wing KEM (groups and stored state from 0.9 don't carry over) and 0x004D isn't in draft-ietf-mls-pq-ciphersuites-08, so this is a protocol bump with a migration and a ciphersuite change (#2, wiki Post-quantum). |
| PQ signatures | Every signature is classical Ed25519 (MLS leaves, §4 append keys, KP stores, recovery keys and auths, preview signatures, link `fp`), and the relay's APNs login is ES256. A quantum attacker could forge them live, not read anything. | ML-DSA-44 via suite 0x0020, with the migration above or a later protocol bump (#34, wiki Post-quantum). |
| At rest | Encryption at rest (§9.1) is on by default for new data dirs (but can be declined, and older dirs stay as they were). Plaintext from before it was turned on can survive in APFS snapshots and backups; sizes, counts and mtimes of files show. Rollback and planted-plaintext checks rely on the anchor outside the dir: on desktops it is a file in the preferences dir, which someone who can write the data dir can usually write too, and on Android it sits in the same app storage. | Pad or bucket file sizes; the Keychain as the desktop anchor once the TUI and unsigned builds can use it; a hardware-backed monotonic counter where the platform has one. |

Accepted limitations. These issues are closed: they can't be prevented, or they are how the
design works.
* **M6 (#7).** The server can infer the group membership graph from which client polls which
  mailboxes (§13); jittered polling only blurs timing. Batched fetches link a client's
  mailboxes anyway. Hiding the client's IP address is the hoster's choice: front the server
  with an OHTTP relay run by another party.
* **Push metadata (#15).** The relay batches pushes (§8.9), but it and Apple can still link
  devices woken in the same batch, and so learn likely co-membership tied to device tokens
  (§13.2). OHTTP for wakes is the hoster's option. Users who need more turn notifications
  off.
* **Secrets in app runtimes (#20).** While the passcode is typed, the iOS and Android text
  fields hold it as a platform `String` the app can't wipe, and the JVM may copy byte arrays
  before the app clears them. Everything after the field is wiped (§9.1).
* **Any device is you (#24).** A stolen, unlocked device holds my keys and reads and sends as
  me until another of my devices or my recovery key (§3.3) removes it. This is inherent;
  encryption at rest covers a locked or powered-off device, and device links need their
  confirmation code (§3.2).
