# rookery: POC specification (protocol v0)

rookery is an end-to-end encrypted, metadata-minimizing chat system with IRC-style naming and
a weechat-style terminal client. A rookery is a raven colony; the raven is the project mark.

This document is the contract between the three POC builders (server, core, TUI). Byte-level
formats are implemented once in `crates/rookery-proto`, and **the code in that crate is
normative** where it and this text disagree.

---

## 0. Properties (do not trade these away)

1. **E2EE always.** Every message, membership change, nick, channel name and topic is inside MLS
   and/or the outer seal. No unencrypted mode.
2. **No user IDs on the server.** The server sees only random-looking 32-byte mailbox IDs,
   sealed blobs of bucketed size, a commit flag, and timing. It never learns nicks, network or
   channel names, member lists, group IDs, epochs or who-talks-to-whom beyond what IP/timing
   leak (out of scope for the POC; see §12).
3. **Post-quantum confidentiality.** MLS ciphersuite `MLS_256_XWING_CHACHA20POLY1305_SHA256_Ed25519`
   (0x004D; X25519 + ML-KEM-768 hybrid KEM). Signatures stay Ed25519 (classical) for now.
4. **FS + PCS** from MLS. Epoch secrets rotate on every commit; mailboxes rotate with them.
5. **Untrusted server.** Clients enforce all authorization (ops, membership, edits).

## 1. Nomenclature

| Term | Meaning |
|---|---|
| **server** | A `rookery-server` instance: a dumb dead-drop relay. Self-hosted or central; same binary. |
| **network** | An encrypted community, implemented as one MLS group (the "workspace"). Holds the nick table, ops, channel directory, network secret. |
| **nick** | Your name inside one network. Backed by a per-network pseudonymous **member ID** and signature key; nothing links your nicks across networks. |
| **channel** | `#name`, its own MLS group. **Open** = announced in the network directory, self-joinable by any network member (MLS external commit). **Invite-only (`+i`)** = never announced; members are added via Welcome. |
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
  identity. Nicks are **not** in credentials; they are app messages (§8).
* **Signature key**: Ed25519, fresh per network; the same key and credential are used in the
  network group and in every channel/query in that network.
* **Fingerprint** = `SHA-256("rookery/v0/fp" || sig_pubkey)[..16]`, shown as `xxxx xxxx …`
  (`/whois`). Used in invite links.
* **Group config** (all groups): ciphersuite 0x004D; `PURE_CIPHERTEXT_WIRE_FORMAT_POLICY`
  (all member commits and app messages are PrivateMessage); `use_ratchet_tree_extension(true)`
  (trees travel in Welcome/GroupInfo, never stored separately on the server);
  `max_past_epochs(3)` (late app messages from the previous epochs still decrypt).
  External commits are necessarily PublicMessage; OpenMLS accepts them under this policy
  (verified). The outer seal hides them from the server.
* **Group IDs**: 16 random bytes. For networks it doubles as the local `NetworkId`.
* **Network secret**: 32 random bytes chosen by the founder and distributed in `StateSnapshot`.
  Root for per-member KeyPackage stores and Welcome inboxes (§4).

## 4. Mailbox derivation

Every server object is addressed by a `MailboxId` (32 bytes) and sealed with a `SealKey`
(32 bytes), derived together as a `MailboxKeys` pair. Implemented in `rookery_proto::kdf`.

* **Epoch root** `E` = `MlsGroup::export_secret(crypto, "rookery/v0/epoch", b"", 32)`
  for the current epoch; used directly as the HKDF-SHA256 PRK.
* **Static root**: PRK = HKDF-Extract(salt = `"rookery/v0/static"`, ikm = secret).
* Each value = HKDF-Expand(PRK, info, 32), where info = label bytes, optionally followed by
  the 16 raw member-ID bytes.

| Object | Root | Mailbox info / Seal info | Server kind |
|---|---|---|---|
| Epoch message mailbox (any group) | `E` | `rookery/v0/mailbox/msg` / `rookery/v0/seal/msg` | append log |
| Open-channel join slot | channel `join_secret` | `rookery/v0/mailbox/join` / `rookery/v0/seal/join` | slot |
| Network invite mailbox | link `invite_secret` | `rookery/v0/mailbox/invite` / `rookery/v0/seal/invite` | append log |
| Member KeyPackage store | `network_secret` | `rookery/v0/mailbox/kp`‖member / `rookery/v0/seal/kp`‖member | kp store |
| Member Welcome inbox | `network_secret` | `rookery/v0/mailbox/welcome`‖member / `rookery/v0/seal/welcome`‖member | append log |

Message ID = `SHA-256("rookery/v0/msgid" || 0x00 || u16be(len gid) || gid || sender member ID || app bytes)`.

## 5. Outer envelope (seal)

Everything a client stores on a server is a sealed `rookery_proto::wire::Payload`:

```
sealed = 0x00 || nonce[24] || XChaCha20-Poly1305(seal_key, nonce, aad, padded)
aad    = "rookery/v0/seal" || mailbox_id[32]      -- binds the blob to its mailbox
padded = u32be(len inner) || inner || zero pad to bucket
inner  = postcard(Payload)
buckets: 512, 2 KiB, 8 KiB, 16 KiB, 32 KiB, 64 KiB, 256 KiB, then multiples of 256 KiB; max sealed 1 MiB
```

Why a second layer on top of MLS: PrivateMessage headers carry `group_id` and `epoch` in the
clear (stable group linkage). External commits, GroupInfo, KeyPackages and Welcomes are not
group-encrypted at all, and they contain credentials (member IDs) and signature keys.

`Payload` variants and where they appear (see `wire.rs`): `Mls` (epoch mailboxes),
`JoinInfo` (join slot), `JoinRequest`/`JoinAccept` (invite mailbox), `KeyPackage` (kp store),
`GroupWelcome{welcome, kind}` (welcome inbox).

## 6. Server

### 6.1 Objects

* **Append log** (mailbox): entries `{seq, payload, commit}`. `seq` starts at 1 and increases
  strictly per mailbox for as long as the server remembers the mailbox.
* **Slot**: one overwritable payload.
* **KP store**: an unordered multiset of payloads. Claiming one removes it.

These are three separate namespaces, even when the same 32-byte ID appears in more than one.
Unknown IDs behave as empty: a fetch returns `[]` and a slot or claim returns 404. Nothing is
pre-registered; the first write creates the object.

### 6.2 HTTP API (JSON, bytes as base64url without padding)

Types and paths: `rookery_proto::api`.

| Method | Path | Auth | Request → Response |
|---|---|---|---|
| GET | `/v0/info` | – | → `ServerInfo{software:"rookery", protocol:"v0", ttl_secs, max_payload}` |
| POST | `/v0/mailbox/{id}` | write | `AppendRequest{payload, commit}` → 200 `AppendResponse{seq}` / **409** `CommitConflict{error:"commit_conflict", commit_seq}` |
| GET | `/v0/mailbox/{id}?after=N&limit=M` | – | → `FetchResponse{entries:[Entry{seq,payload,commit}], more}` (seq > after, ascending, limit default 100, max 500) |
| PUT | `/v0/slot/{id}` | write | `SlotBody{payload}` → 204 |
| GET | `/v0/slot/{id}` | – | → 200 `SlotBody` / 404 |
| POST | `/v0/kp/{id}` | write | `KpDepositRequest{payloads}` (≤32) → `KpCountResponse{count}` |
| POST | `/v0/kp/{id}/claim` | write | → 200 `SlotBody` (removed atomically) / 404 |
| GET | `/v0/kp/{id}/count` | – | → `KpCountResponse` |

Errors other than 409 return `ErrorBody{error}` with status 400 (bad ID or body),
401 (write token), or 413 (payload > 1 MiB).

**Commit ordering:** when `commit: true`, the server atomically checks whether the mailbox
already has a commit entry. If it does, it returns 409 with that entry's seq; otherwise it
appends. Epoch mailboxes are per epoch, so "at most one commit per mailbox" equals "exactly
one winning commit per epoch". That gives a total commit order per group, and the server never
learns about groups or epochs. Non-commit appends are always accepted.

### 6.3 Auth (POC stub)

Every POST/PUT needs `Authorization: Bearer <write-token>`. The token is one per server, set
with `--write-token` (or generated and printed on first start, then persisted). Clients get it
from `/server add` or from an invite link. Reads are unauthenticated: knowing a 32-byte
mailbox ID is the read capability. **Later:** replace the token with Privacy Pass-style
anonymous, rate-limited tokens, so writes are unlinkable even to the token issuer.

### 6.4 Retention

TTL defaults to 14 days (`--ttl-secs`). Entries expire `ttl` after they are appended, slots
`ttl` after their last put, and KPs `ttl` after deposit. A sweeper runs every 60 s. The
per-mailbox seq counter must survive until the mailbox has had no entries for `ttl`, so
cursors never go backwards.

### 6.5 Operational rules

* Bind address `--listen 127.0.0.1:7878` by default, and `--db <path>` (SQLite; `:memory:` for tests).
* **No request logging of mailbox IDs or client IPs** at info level. Debug logging may print
  them only behind an explicit `--debug-log-ids` flag.
* No per-client state, sessions or cookies.
* Body limit 1 MiB plus JSON/base64 overhead (≈1.4 MiB raw).

## 7. Networks

### 7.1 Create (`/network create <name>`)

1. Generate a member ID, a signature key and the network secret. Create the MLS group with a
   random group ID.
2. Send app messages into the network group: `Nick{nick}` and a `StateSnapshot` (so
   later-added devices and the log are self-describing). Record myself as op locally.
3. Deposit 8 KeyPackages into my KP store (§4) and start polling my Welcome inbox.

### 7.2 Invite (`/network invite`, ops only) and join (`/network join <link> <nick>`)

```
rookery://<host[:port]>/join?v=0&tls=<0|1>&tok=<write-token>&s=<invite_secret b64>&fp=<op fingerprint b64>
```

1. **Op:** generate `invite_secret` and derive the invite mailbox (§4). Store the invite
   locally (single-use) and poll that mailbox.
2. **Joiner:** parse the link, add the server, and create a member ID, signature key and
   KeyPackage. Append `JoinRequest{key_package, nick}` to the invite mailbox and poll it.
3. **Op client (automatic while online):** on the first `JoinRequest`:
   * validate the KeyPackage;
   * `add_members` → commit to the network epoch mailbox with `commit=true` (§8.4);
   * merge, then send a `StateSnapshot` as the **first app message of the new epoch**;
   * append `JoinAccept{welcome}` to the invite mailbox and mark the invite used.
   Later requests are ignored.
4. **Joiner:** on `JoinAccept`, stage the Welcome and **check that
   `fingerprint(welcome_sender().signature_key) == fp`** from the link (abort on mismatch).
   Then join, read the new epoch mailbox from `after=0`, and apply the `StateSnapshot`.
   Send `Nick{nick}`, deposit 8 KPs, and start polling the Welcome inbox.
   Emit `Event::NetworkJoined`.

### 7.3 Network state

The state is built by applying network-group app messages in log order. A newcomer starts
from the `StateSnapshot`:

* nick table: `MemberId → nick`. On collision, the earlier claimant keeps the plain nick;
  later claimants are shown as `nick~abcd` (first 4 hex characters of their member ID);
* op set: the founder, plus `Op{member, grant}` messages from current ops (others ignored);
* channel directory: `ChannelAnnounce` / `ChannelRetire` (POC: any member may announce; retire is ops-only);
* `network_secret` (never rotated in the POC).

Members are the leaves of the network MLS group. A member removed from the network loses
access to future epochs; the channels they're in are not cleaned up automatically (§12).

KP stores: keep at least 4 KPs. After processing any epoch, if `kp_count < 4`, top up to 8.

## 8. Channels, queries, messages

### 8.1 Open channels

* **Create** (`/join #new` when it's not in the directory): new MLS group plus a random
  `join_secret`. Publish `JoinInfo{group_info, epoch, epoch_mailbox, epoch_seal}` to the join
  slot, then send `ChannelAnnounce{name, topic:"", join_secret, created_by}` in the network group.
* **Join** (`/join #existing`): read the join slot and build an external commit from
  `group_info`. Seal it with `epoch_seal` and append it to `epoch_mailbox` with `commit=true`.
  * On 409: refetch the slot and retry (up to 5 times, with backoff).
  * On success: I'm at the next epoch. Republish `JoinInfo`.
* **Republish rule:** whoever authors a commit to an open channel republishes `JoinInfo`
  right after the merge.
* **Membership check:** a member processing an external join checks that the joiner's member
  ID is a current network member. If not, the first member to notice commits a Remove (§12).

### 8.2 Invite-only channels (`/join #name +i`)

Not announced and with no join slot. `/invite <nick> [#chan]`:
1. claim one KP from the target's KP store (`NoKeyPackages` if empty);
2. commit Add (CAS);
3. append `GroupWelcome{welcome, kind: Channel{name, invite_only}}` to the target's Welcome inbox.

`/invite` also works for open channels, using the same path.

### 8.3 Queries (`/query <nick>`)

Claim the peer's KP and create a 2-member group with a Commit. Deliver
`GroupWelcome{kind: Query}` to their inbox. If both sides open a query at once, keep the group
with the lower group ID and drop the other locally (POC).

### 8.4 The commit procedure (all groups)

1. Build the commit at epoch *e* (pending).
2. `append(mailbox(e), seal(Mls(commit)), commit=true)`.
3. **Appended:** `merge_pending_commit` and switch the current mailbox to mailbox(e+1). Then
   publish any follow-ups: `JoinInfo`, Welcome delivery, `StateSnapshot`.
4. **409:** `clear_pending_commit`, then fetch mailbox(e) and process everything up to and
   including the winning commit. Rebuild if the change still applies; give up after 5 attempts
   with `Event::Error`.

### 8.5 Receiving / polling

For each group, a client polls the **current** epoch mailbox and, for 60 s after an epoch
change, the previous one (late app messages). Entries are processed in seq order:
* `Mls` PrivateMessage app → decode the `AppMessage` and apply it;
* commit → merge and advance (mailbox(e+1) is read from `after=0`);
* proposal (e.g. self-remove from `/part`) → store it; the first member to see it commits the pending proposals (CAS).

Skip **own entries:** a client can't decrypt its own PrivateMessages. Remember the seqs your
own appends got per mailbox and skip them, using the local echo instead. Cursors (last seq
seen) persist per mailbox.

Also poll per network: my Welcome inbox, invite mailboxes for my unused invites, and (while
joining) the invite mailbox I posted to.

### 8.6 App messages (`rookery_proto::app`)

`AppMessage{nonce, ts_ms, body}` (postcard). Bodies:

* `Privmsg{text, reply_to}` and `Action{text, reply_to}`: `reply_to` is the `+reply` parent.
* `Edit{target, text}`: accepted only from the original sender.
* `Reaction{target, emoji, remove}`.
* `Topic{topic}`: POC, any channel member.
* `Part{reason}`: sent before leaving.
* Network-only: `Nick`, `ChannelAnnounce`, `ChannelRetire`, `Op`, `StateSnapshot`.

Sender = the member ID from the authenticated MLS credential of the message. Message ID per §4.

**Threads:** the reply graph within one buffer; `reply_count` counts transitive replies.
`/thread <prefix>` opens a thread view.

### 8.7 Parting

`/part` sends `Part{reason}`, then `leave_group` (self-remove proposal), then deletes local
group state. Others commit the proposal. Closing a query is local only in the POC.

## 9. Client local storage

`--data-dir`, default `~/Library/Application Support/rookery` (`dirs::data_dir()/rookery`):

```
rookery/
  openmls.json        # MemoryStorage::save_to_file snapshot (all MLS state + signature keys)
  state.json          # servers (+tokens), networks, groups, cursors, nick/op/dir tables, invites
  history/<buffer>.jsonl   # chat lines (buffer key = stable hash of BufferId)
```

Writes go to `*.tmp` and are then renamed (atomic) after every state-changing operation and
after every poll pass that changed anything. A custom provider pairs
`openmls_libcrux_crypto::CryptoProvider` (crypto + rand) with
`openmls_memory_storage::MemoryStorage` (save/load via its `persistence` feature).
**POC: plaintext at rest** (§12).

## 10. TUI (`rookery`)

The layout follows weechat: buffer list on the left, chat in the centre, nick list on the right
(with an `@` prefix for ops), a title/topic bar on top, and a status bar plus input line at the bottom.

* **Startup banner:** an ASCII-art raven and the version, shown in the status buffer on start.
* **App icon:** the raven mark goes in `assets/` (e.g. `assets/rookery-icon.svg` plus PNG sizes)
  for a future macOS app. The TUI builder creates both the banner and the icon.

Each line shows `HH:MM  nick │ text`. The first 6 hex characters of the msgid appear dimmed on
the right for use in `/reply`. A reply shows `↳ <parent-nick>: <parent snippet>` above it, and a
thread root shows `[n replies]`.

| Command | Effect |
|---|---|
| `/server add <url> <token>` | add a server |
| `/network create <name> [nick]` | create network (`Client::create_network`) |
| `/network invite` | print an invite link for the current network |
| `/network join <link> <nick>` | join via link |
| `/nick <nick>` | set nick in current network |
| `/join #chan` | join open channel, or create it (open) if it doesn't exist |
| `/join #chan +i` | create invite-only channel |
| `/invite <nick> [#chan]` | add member to channel |
| `/part [reason]` | leave current channel / close query |
| `/topic [text]` | show/set topic |
| `/list` | channel directory |
| `/names` | members of current buffer |
| `/whois <nick>` | member ID, fingerprint, op status |
| `/query <nick>` | open DM |
| `/msg <nick\|#chan> <text>` | send without switching buffer |
| `/me <text>` | action |
| `/reply <msgid-prefix> <text>` | threaded reply |
| `/thread <msgid-prefix>` | open thread view |
| `/edit <msgid-prefix> <text>`, `/react <msgid-prefix> <emoji>` | edit own / react |
| `/op <nick>`, `/deop <nick>` | ops |
| `/buffer <n>` / Alt-n / Ctrl-n/p, `/close` | buffer navigation |
| `/poll` | poll now |
| `/help`, `/quit` | |

Flags: `--data-dir <path>`, `--poll-ms <n>`. Running two clients on one machine for testing means
two data dirs.

## 11. Polling and retention

There is no push. The client polls every 2 s (configurable) with one GET per mailbox, and does
not batch mailboxes into one request (batching links them; a per-request linkage
via a shared connection still exists, see §12). A device offline longer than the server TTL
loses those entries. If its epoch mailbox has expired it cannot catch up. The POC reports
`Event::Error` ("out of sync; rejoin"). Peer resync is future work.

## 12. POC shortcuts (deliberate, to revisit)

| Shortcut | Proper version |
|---|---|
| Shared per-server write token | Privacy Pass anonymous rate-limited tokens |
| Plain HTTP on localhost; all of a client's polls share a connection and IP | TLS, OHTTP relay per request, jittered polling |
| Network secret never rotates; KP store / Welcome inbox IDs are stable per member (linkable pseudonyms on the server) | Rotate network secret on member removal; derive KP/Welcome mailboxes per network epoch |
| Join slot key: all network members can read an open channel's GroupInfo and current epoch mailbox ID (open channels are network-public anyway) | same, but rotate `join_secret` when a member leaves the network |
| Open-channel membership check is detect-and-remove after the fact | Pre-commit validation via a membership proof inside the external commit (e.g. signed network-member attestation in an extension) |
| Network invites need the op online; auto-accept | Offline invites via an external commit to the network, plus op approval UI |
| Removing a member from the network doesn't remove them from its channels | Cascade removes |
| Plaintext local state (`openmls.json`, history) | Keychain-wrapped key + encrypted SQLite (SQLCipher) |
| Single device per identity | Per-device leaves + device linking |
| Topics settable by any channel member, any member may announce channels | Channel ops / modes (`+t`, `+o`) |
| Query creation race resolved locally | Deterministic query group ID derived from both member IDs |
| No history for new joiners, no resync from peers | Optional encrypted history bundles; peer resync |
| Sender-claimed timestamps | Same (display only), plus local receive time |
| Ed25519 signatures | Hybrid ML-DSA when OpenMLS supports it for 0x004D-like suites |

## 13. What the server learns (POC)

* That a mailbox, slot or KP store with some 32-byte ID exists; its entry count, bucketed
  sizes, commit flags and timing.
* Which mailboxes a given connection or IP touches (§12): enough to link one client's groups
  in real time, but not to name them.
* It **never** sees member IDs, nicks, group IDs, epochs, network or channel names, topics,
  member lists or message content.
