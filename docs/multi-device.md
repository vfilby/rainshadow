# One person, several devices (design proposal)

**Status: built** (December 2026). The normative description is SPEC §3.2 (identity, linking,
the sweep, removal) and §8.10 (read sync, history); this page keeps the reasoning and the
owner's decisions. Replaces the POC shortcut "Single device per identity" (SPEC §12).

The owner uses a desktop, a laptop and a phone. Today each one has to join every network
separately, so it shows up as three people: three nicks, three member IDs, three sets of
channel memberships, and three people to `/kick`. The goal is **one identity per person per
network, with any number of devices behind it**. Other members see one nick and one entry
in the member list. Every device reads and posts as that nick.

## What "identity" means today

* A **member ID** (16 random bytes, per person per network) is the MLS credential. Nicks and
  ops hang off it.
* One **signature key** per member per network. The network group's leaves bind member ID →
  key (§3.1), and every channel/query check uses that binding. A member ID on two leaves
  **binds to nothing** (`policy::binding_from`), and §8.4a refuses any commit that would put
  one ID on two leaves.
* **KP store** and **Welcome inbox** are derived from `network_secret` ‖ member ID (§4), so
  there is exactly one of each per member.
* A **query** is exactly two leaves (§8.3).

## Why devices can't simply share keys

Copying a data dir to a second device clones one MLS leaf onto two machines. Both would
ratchet the same secrets independently. That reuses nonces under the same keys, and as soon as
both commit they fork the group. MLS's answer is that every device is its own **client**
(leaf). The "user" sits above the leaves. That is what this proposal does.

## Proposal: one member ID, one leaf per device

### Identity and binding

* The credential stays the **member ID**. A device is its leaf and is told apart by its own
  **signature key** (fresh per device per network, so networks stay unlinkable).
  **Device fingerprint** = the existing fingerprint of that key.
* The binding becomes **member ID → set of device keys**. A leaf is bound if its member ID is
  a network member and its key is one of that member's device keys. The rule that one ID on
  two leaves binds to nothing goes away. It is replaced by "the same *key* never appears
  twice".
* Nick, op status, channel creator, kick rights and message authorship all key on the
  member ID, so they apply to the person, from whichever device.
* Keeping the credential format unchanged means **no data migration**. Every existing member
  simply has one device.

### Linking a device (`/device link` on an existing device, `/device add <link>` on the new one)

Modelled on the network invite (§7.2), but approved by the member's own device instead of an
op:

1. **Existing device:** mints a single-use link
   (`rainshadow://…/device?v=4&s=<secret>&fp=<my device fp>`). Show it as a QR code on
   desktop and paste-able text in the TUI. Like an invite, it opens a link mailbox.
2. **New device:** scans or pastes the link and posts a `DeviceRequest` holding **one
   KeyPackage per network** of the linking device (fresh key per network). It also shows a
   short code that the user compares on both screens.
3. **Existing device:** the user confirms the code. Then, **for every network**:
   * commits an Add of the new leaf **with its own member ID** to the network group. §8.4a
     gains a rule: *a network Add whose member ID equals the committer's is allowed for
     anyone*. Adding *another* person still needs an op.
   * adds the new leaf to **every channel and query it is in**, open and secret, in one commit
     per group, with Welcomes to the new device. This is the same rule: a leaf whose member
     ID is already in the group may be added by a leaf of that same member.
   * sends `DeviceAccept` over the link mailbox: the Welcomes, plus a **device bundle**
     sealed to the link secret. The bundle holds network state (as a `StateSnapshot`) and
     local-only state: read positions, notify levels, highlight words and followed threads.
     It may also carry recent history (see the open decisions).
4. **New device:** checks that the Welcome sender's fingerprint matches `fp`, joins
   everything, and starts polling.

Other members see `* vince linked a new device (fp xxxx xxxx)` in the network buffer. `/whois`
lists the devices with their fingerprints.

### Staying in sync afterwards

Every device runs its own polling and commits from its own leaf. What changes is that **a
membership change for a person covers all of their devices at once**:

| Action | Today | With devices |
|---|---|---|
| Invite someone to a channel, open a query | claim 1 KP, Add 1 leaf | claim **one KP per device** of the target, Add them all in one commit |
| I `/join` an open channel | external join | the device that joins also Adds my other devices right away (Welcome) |
| I'm invited, or someone opens a query with me | Welcome to me | all my devices are in the same commit, so they all get Welcomes |
| `/part`, `/kick`, network kick, cascade | remove 1 leaf | remove **every leaf of that member ID** in one commit |
| Query | exactly 2 leaves | exactly 2 **member IDs**, any number of leaves each |

A **sibling sweep** acts as a safety net. If a device sees that it is in a group where one of
its own siblings is missing (for example after a race), it Adds that sibling. If it sees itself
in a group that its siblings have left, it parts.

**KP stores and Welcome inboxes become per device:** info = label ‖ member ID ‖ device key
fingerprint. Inviters list a member's devices from the binding and claim one KP from each
store.

**Own messages from another device** are shown as mine: the sender's member ID is mine.
Edits and reactions already check the member ID, not the leaf.

### Removing a device (`/device remove <fp>`, lost or retired laptop)

Any of my devices (or an op) commits the Remove of that leaf in the network. That is a
removal, so it **starts a new generation** (§7.4): the lost device loses the network secret
and the write key. The **cascade** is extended from "member no longer in the network" to
"leaf's key no longer bound", which takes it out of every channel and query. This is the
"stolen phone" path, and it already gets the strongest guarantees the protocol has.

### Rolling it out (compatibility)

Older clients would reject a second leaf with the same member ID and fork off the group. So:

* Bump the client protocol to **v4**. Upgraded clients advertise a new **leaf capability**
  (an MLS extension type in their leaf's capabilities) by doing one self-update in each
  network.
* `/device link` is **refused in a network until every leaf advertises the capability**. The
  error says "3 members need to update rainshadow first", which gives an overlap window
  instead of a flag day.
* Data dirs: existing state carries over as "one device". The only new fields are the device
  list per member and the per-device KP and inbox addresses. Old addresses are kept until the
  network's next rotation.

## What it costs

* **Any device is the identity.** A stolen, unlocked device can link further devices.
  Mitigations: the confirm code at link time, visible "linked a new device" notices, `/whois`
  device lists, `/device remove` from any other device, and at-rest encryption (§9.1) on by
  default. Since 2026-12-12 the recovery key (SPEC §3.3) outranks the devices: with gating on
  a device can't remove another without it, and it takes the identity back on a new device.
* **Metadata (§13, M6):** the server sees the same mailboxes polled from several IPs, so it
  can link a person's devices to each other. Push (§13.2): the relay sees several tokens woken
  together.
* **Bigger groups and more commits:** an N-person channel becomes up to ~3N leaves. Invites
  and parts touch several leaves, but each is still a single commit.
* **No shared history in the protocol:** the bundle at link time is the only history
  transfer. A device that's offline for longer than the server TTL still misses messages,
  like today.

## Alternatives considered

* **Clone the data dir / share one leaf:** unsafe (see above).
* **Separate identities marked "same person"** (each device its own member ID, linked by a
  signed claim): this is cosmetic. Nicks, ops, queries and kicks still see three people.
* **Account key that cross-signs device keys** (Matrix/Signal style): stronger verification
  (one fingerprint per person), but it adds a key hierarchy and a second root of trust next
  to the network group. It could be layered onto this design later without changing the
  membership model. **Done in part on 2026-12-12** as the recovery key (SPEC §3.3): not a
  cross-signing root for every device key, but a user-held key, bound per network in the
  network log, that device removals and recoveries are checked against. The membership model
  is unchanged; the network group's leaves are still the root of identity.

## Decisions (owner, 2026-12-10)

1. **Who approves a new device:** the member's own existing device only; no op involved.
2. **History on a new device:** the last 7 days from the linking device, and `/device history
   [days]` fetches more from another of my devices.
3. **Read state:** synced across my devices from the start (read positions and thread marks,
   through the devices group).
4. **Link scope:** per network at first; reversed on 2026-12-11. A device link replicates the
   whole account: every network the linking device is on, and any network either device
   joins or creates later. Invites to *people* stay per network.

## As built, where it differs from the proposal above

* **No protocol bump.** The credential stays the member ID, so existing members are simply
  one device. Instead of a leaf capability, clients announce `MultiDevice` in the network
  group, and linking is refused until every member has.
* **No confirmation code yet.** The linking device admits the first request on a 30-minute,
  single-use link while it is online, like an invite (SPEC §12 lists the code as the proper
  version).
* **Welcome inboxes stay per member**; only KeyPackage stores became per device.
* **Membership follows the person** through the sweep plus `Parted`: there is no special
  "join on all devices" path; whichever device joins, the others are brought in.
* **Networks follow the person too** (added 2026-12-11, SPEC §3.2 "Account-wide devices").
  There is still no account key and no server-side account. Each device has a lifelong ID it
  tells only its siblings; a device that is on a network a sibling isn't offers it through a
  devices group they share, the sibling answers with a KeyPackage, the offerer adds it and
  carries the Welcome back the same way. Offers repeat while the sibling is missing, so
  neither device has to be online at the same time as the other. `/device remove` uses the
  same IDs to take a device off every network at once.
* **A recovery key** (added 2026-12-12, SPEC §3.3; owner's decisions: per member, gating on by
  default, recovery always turns gating on, every other device removed in the recovery
  commit). The account key's public half is the one thing devices share that isn't per
  network; bindings and permissions travel as ordinary network app messages rather than
  MLS group-context extensions, which OpenMLS 0.9 makes awkward and the policy forbids.

## Work (done)

1. `policy.rs`: multi-key binding, same-member Adds, all-leaves removes, a query rule based
   on member IDs, cascade on unbound keys. Adversarial tests for each rule.
2. `kdf` and engine: per-device KP store and Welcome inbox; claim per device; sibling sweep.
3. Link protocol: `DeviceRequest`, `DeviceAccept` and the bundle; `/device link|add|remove|list`.
4. Capability advertisement and gating; protocol v4; state migration.
5. Clients: `/device link` shows the link as a QR code on desktop and iOS (the iOS join
   sheet scans it), with the device list and names on desktop; device list in `/whois` and
   member info. The confirm code is not built (see "No confirmation code yet" above).
6. SPEC §3.1, §4, §7, §8.3, §8.4a, §12, §13 and §14; e2e test with three devices per person.
