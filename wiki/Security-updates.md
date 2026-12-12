# Security updates

This page logs every security fix in rainshadow, newest first, so you can see what changed and
when. Each entry names the release it shipped in and links to the tests that pin it. Versions
are `0.MINOR.PATCH`, from the
[GitHub releases](https://github.com/vfilby/rainshadow/releases): every push to `main` is a
release. Fixes from before releases were numbered are listed by protocol version and date.

The IDs in parentheses (C1, H2, M5, and so on) match the security review in
[`SPEC.md` section 14](https://github.com/vfilby/rainshadow/blob/main/SPEC.md#14-known-limitations--roadmap-security-review-phase-4),
which is the source of truth for what each fix does. For what is still open, see
[Known limitations](Security-deep-dive#known-limitations) in the Security deep dive.

Report security problems privately through the repository's
[security advisories](https://github.com/vfilby/rainshadow/security/advisories/new), not in a
public issue.

## 0.2.44 (2026-12-12): resource limits for a server anyone can reach

Four changes that bound what an anonymous client can consume on a public server (a Tailscale
Funnel or a tunnel). Nothing here changes who can read or write: outsiders still can't. The
API gains `POST /v2/fetch`; older clients and servers keep working together. Tests live in the
server's [`tests/api.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-server/tests/api.rs)
and `tests/limits.rs`, and the core's `usability.rs`.

- **Batched reads (Medium).** A client's poll was one request per mailbox every 2 seconds,
  with the stored ID in each URL path. The poller now sends one request per server with all
  its mailboxes and cursors in the body, which cuts request volume by the client's mailbox
  count and keeps fetch IDs out of proxy access logs (most of L6). Tests:
  `fetch_batch_answers_each_mailbox_in_order`, `fetch_batch_stops_at_the_payload_budget`,
  `fetch_group_tests`.
- **Separate request pools (Medium).** Anonymous and keyed requests shared one in-flight cap,
  so anyone could fill it with slow reads and stall every member's writes. They now draw on
  separate pools, and a keyed route answers 401 to a request without a well-formed bearer key
  before it takes a slot. Tests: `anonymous_requests_cannot_take_keyed_slots`,
  `keyed_requests_without_a_bearer_never_reach_the_pool`.
- **Body caps before checks (Low).** Network creation read up to about 1.4 MiB before
  checking the ticket, so an anonymous slow upload held a slot for up to a minute. Routes that
  carry only tickets and hashes now take 1 KiB, a fetch batch 64 KiB, refused as the body
  streams in. Test: `small_bodies_are_capped_before_any_check`.
- **Connection limits (Medium).** The request cap didn't count connections, and the 10 second
  header timeout covered HTTP/1 only while TLS also offered HTTP/2, so idle or half-open
  connections could hold descriptors and TLS state without bound. The server now caps open
  connections (`--max-connections`, 1024), drops any connection silent for 10 seconds after
  accept, and pings HTTP/2 connections. Test: `connections_past_the_cap_are_closed_at_accept`.

## 0.2.32 (2026-12-12): five fixes from the open list

Five of the limitations the second pass left open, each closed with a regression test. No
protocol change. Tests live in
[`hardening_tests.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-core/src/hardening_tests.rs),
the FFI crate's `src/tests.rs`, the server's
[`tests/api.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-server/tests/api.rs),
the relay's `src/tests.rs`, and the proto crate's `files.rs`.

- **Poisoned tree on disk (Medium).** The key-length guards added in 0.2.24 check material
  as it arrives, but a client that had accepted a member with a truncated encryption key
  *before* then still had that key in its saved group, and its next membership change or
  rekey crashed the app (libcrux-kem, RUSTSEC-2026-0331). Every commit now checks the saved
  tree first and refuses with an error that says to leave and rejoin the group; reading and
  sending in it still work. Test: `poisoned_tree_on_disk_refuses_path_commits`.
- **FFI lock race (Medium).** On the phones, a call that had just picked up the engine as
  the app locked could slip past the lock's cleanup and run to completion with the data key
  in memory while the screen said locked. Every call now takes a cancellation token before
  it starts, and locking cancels it, however late the call got going. A lock that still
  finds the data in use reports it instead of returning silently. Test:
  `lock_aborts_call_registered_late`.
- **Server load shedding (Medium).** The server (and the push relay) queued requests beyond
  the in-flight cap until the 60-second deadline, so a handful of slow unauthenticated
  requests could stall every client for a minute per round. Requests past the cap are now
  refused at once with 503. Public deployments should also rate-limit per IP at the proxy;
  `docker/README.md` says so. Tests: `requests_past_the_in_flight_cap_are_shed_not_queued`
  (server and relay).
- **Unbounded op grants (Low).** An op could grant op status to any member ID, including one
  not in the network, and the list only shrank on a de-op. Grants to non-members are now
  ignored by every receiver. Test: `an_op_grant_to_a_non_member_is_ignored`.
- **Openable file types (Low).** Open handed macro-capable office documents (`docx`, `xlsx`,
  `pptx`, OpenDocument), RTF, EPUB and third-party-parsed media containers (`heic`, `tiff`,
  `ogg`, `opus`, `webm`, `mkv`) to the OS's default app. The list is now PDF, plain text,
  PNG, JPEG, GIF, WebP, BMP, MP3, M4A, AAC, WAV, FLAC, MP4, MOV and M4V. The other types can
  still be saved, and the in-app player still plays Ogg and Opus. Tests: the `files` tests
  in the proto crate and the desktop's `files.test.ts`.

## 0.2.30 (2026-12-12): audit, second pass

A re-review after the audit fixes landed, covering the fixes themselves, the multi-device
code that landed during the audit, the project's own cryptography, the server and relay, the
app layers, and the dependency tree. No protocol change. Tests are named below; they live in
[`hardening_tests.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-core/src/hardening_tests.rs),
[`devices_tests.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-core/src/devices_tests.rs)
and [`tests/transport_cap.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-core/tests/transport_cap.rs)
in the core crate, the server's
[`tests/api.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-server/tests/api.rs),
and the push relay's `src/tests.rs` and `src/apns.rs`.

### Clients

- **Truncated external key in a join slot (High).** The December audit's key-length guard
  covered a GroupInfo's ratchet tree but not its `external_pub`, the key an external commit
  encrypts its init secret to. Any network member can write an open channel's join slot, so
  a GroupInfo with a 10-byte `external_pub` crashed every member who then ran `/join` on that
  channel (same libcrux panic as before, RUSTSEC-2026-0331). The join now checks that key
  too. Test: `truncated_external_pub_in_a_join_slot_is_refused`.
- **Unbounded server responses (Medium).** Every response from the server was read to its
  end into memory, so a hostile or broken server could crash the app on each poll. Responses
  are capped at 8 MiB, by declared length and as they stream. Tests: `tests/transport_cap.rs`.
- **Device removal skipped unreachable networks (Medium).** Removing a device on one network
  removes it from your others too, but a network whose server was marked offline at that
  moment was skipped, with no retry and no warning, so a stolen device kept it. The removal
  is now kept, reported in the status buffer, and retried every pass. Test:
  `removing_a_device_reaches_offline_networks_later`.
- **Only the creator could link a device (Medium, functional).** Clients announce that they
  understand several devices once, when they join, and a joiner can't read messages from
  before its Welcome, so anyone who joined after the others could never satisfy the linking
  check. Members now say it again whenever someone joins. Test: `a_joiner_can_link_a_device`.
- **Last op leaving (Low).** `/network leave` by the only op of a network with members is
  refused, and a de-op that would leave no op is ignored by every client on receipt, which
  closes the race of two ops de-opping each other at once. Tests:
  `the_last_op_cannot_leave_a_populated_network`,
  `a_deop_that_would_empty_ops_is_ignored_on_receipt`.
- **Forged system notices in the terminal client (Low).** A topic or part reason containing
  a newline was shown as separate `--` system notices with their own timestamps, so a member
  could forge client messages such as an update prompt. Topics and reasons are flattened at
  receipt; reactions with control characters are dropped. Test:
  `topics_and_part_reasons_are_flattened_at_receipt`.
- **Saved files (Low).** Saving creates the file with `create_new`, so a planted symlink is
  never followed; the terminal client's clickable links cover only files it would open; a
  failed quarantine tag is reported and nothing opens. Test:
  `save_does_not_follow_a_dangling_symlink`.
- **iOS device link copy (Medium).** "Copy device link" wrote the link, which makes its holder
  you on every network for 30 minutes, to the general pasteboard with no local-only flag or
  expiry, so Universal Clipboard would sync it to every signed-in Apple device. It now copies
  like the invite link: this device only, cleared after two minutes.
- **Phone app buffers (Low).** The two secret-bearing replies to the apps are built in
  exact-size wiped buffers, and notify seeds leave the core in a wiped vector. On Android a
  failed array copy is an error rather than an empty body.
- **Offered Welcomes (Low).** A Welcome one of your devices sends for an offered network must
  be for that network's group, and the offer's name is sanitized before it is shown. Test:
  `an_offered_welcome_must_match_the_offer`.

### Server

- **Squatted dormant mailboxes (Medium).** The sweep forgets mailboxes idle for two TTLs,
  including which write path owns them. Anyone with a network key and a dormant group's
  leaked outer ID could then register an invite key for it and append once, after which every
  member write came back 401 and the group could never change epoch. A network's own write
  now takes such a mailbox back, dropping the junk and the registration, and a live network
  mailbox can't be registered as an invite mailbox at all. Tests:
  `a_dormant_scoped_mailbox_cannot_be_squatted_by_an_invite_key`,
  `invite_keys_cannot_write_into_scoped_mailboxes`.
- **Invite mailbox caps (Medium).** Whoever held an invite link could store 16 GiB in its
  mailbox. Invite mailboxes now take 64 entries of at most 64 KiB. Test:
  `invite_mailboxes_have_small_caps`.

### Push relay

- **Device tokens in logs (Medium).** A failed APNs request was logged with the HTTP
  library's error text, which ends in the request URL, which ends in the device token. The
  URL is stripped. Test: `request_errors_do_not_name_the_token`.
- **Memory (Medium).** The rate table allowed 200 000 devices; with the largest state each
  can hold (anyone can mint caps) that is about 680 MiB against the 128 MiB container, an
  out-of-memory kill rather than the dropped wakes the known limitation described. The
  default is 16 384 (`--max-tokens`), and requests get a 10-second deadline, a cap of 256 in
  flight and a header-read timeout. Test: `the_default_rate_table_fits_in_memory`.
- **Cap lifetime (Medium).** Republishing a cap doesn't invalidate the old one, so a removed
  member could wake your device for the cap's remaining life, up to 30 days; the spec claimed
  "until the next republish". Caps now live 7 days and are refreshed every 2, and the spec
  says what really happens. A relay-side retraction is tracked as a known limitation.

### Dependencies and supply chain

- `postcard` is built without default features, which drops `heapless` (nine unsound
  advisories) from every binary. The relay signs APNs tokens with p256 0.14, whose
  crypto-bigint is patched; the earlier audit note that nothing signs with P-256 was wrong.
- Three `.cargo/audit.toml` rationales reached the right conclusion for the wrong reason and
  are corrected: the curve25519-dalek bug needs a nightly compiler, not a backend setting; the
  SQLite CVE is a local `-wal` file attack, unrelated to bound parameters; the second libcrux
  panic is on a locally drawn seed, not a key length.
- GitHub Actions are pinned by commit SHA, with Dependabot keeping them and the Rust
  dependencies current. The relay's APNs key path is ignored by git. `SECURITY.md` points at
  private vulnerability reporting, which this page already named but which was disabled on the
  repository until now.

Still open from this pass, each with an issue: the envelope version byte isn't authenticated,
notification previews can be replayed by the relay, `Secret32` keys aren't wiped, an op can
re-add a kicked member's ID, iOS inline images have no pixel cap, Android biometric errors
aren't all caught, and the markdown URL parser deserves a trim. (Load shedding, the poisoned
tree, the FFI lock race and the openable file types were fixed in 0.2.32, above.) See
[Known limitations](Security-deep-dive#known-limitations).

## 0.2.27 (2026-12-11): audit follow-up

The remaining Low and Info findings of the audit, recorded in
[Known limitations](Security-deep-dive#known-limitations), plus two small fixes.

- **Last op (Low).** De-opping the only op is refused, because a network with no op could never
  again invite, kick, or manage listed channels. Make someone else an op first. This protects
  against an honest mistake; a modified client can still do it. Test:
  `the_last_op_cannot_be_deopped` in `hardening_tests.rs`.
- **Secrets handed to the phone apps (Low).** The two FFI calls that give the iOS and Android
  apps a secret (notify seeds, the Android biometric wrapping key) build their reply in a wiped
  buffer instead of leaving JSON copies on the Rust heap.

## 0.2.24 (2026-12-11): security audit

A review of the cryptography, the authorization rules, the server, the push relay, and the
dependency tree. No protocol change. Tests:
[`hardening_tests.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-core/src/hardening_tests.rs),
[`treecheck.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-core/src/treecheck.rs),
and [`tests/at_rest.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-core/tests/at_rest.rs)
in the core crate, the server's
[`tests/api.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-server/tests/api.rs),
and the push relay's
[`src/tests.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-push/src/tests.rs).

### Clients

- **Truncated X-Wing keys (High).** The post-quantum KEM library that OpenMLS 0.9 pins panics
  instead of returning an error when it encapsulates to a public key shorter than 1216 bytes
  (RUSTSEC-2026-0331), and OpenMLS never checks key lengths. A KeyPackage, leaf node, Welcome,
  or GroupInfo carrying such a key would have crashed the inviter, the joiner, or, once merged
  into a tree, every member on their next path commit, with the poisoned tree saved on disk.
  Clients now reject any remote encryption key or init key that isn't 1216 bytes: in
  KeyPackages, after every staged commit, in every Welcome and joined group, and in a join
  slot's GroupInfo before an external commit is built. Tests:
  `truncated_init_key_in_a_key_package_is_refused`,
  `truncated_init_key_in_a_join_request_is_ignored`, and the `treecheck` unit tests.
- **Late messages from a reused leaf (High).** An application message from a past epoch was
  attributed to whoever holds the sender's leaf index now. After a kick and an invite that
  reused the index, a message signed by the removed leaf showed as the new member's and passed
  the edit sender check. The signer's credential, which OpenMLS verifies against the leaf of
  that epoch, must now equal the current leaf's member ID, or the message is dropped. Test:
  `late_message_from_a_removed_leaf_is_not_attributed_to_its_new_holder`.
- **Kicked ops and creators (High).** The op list was never pruned when a member left the
  network, and a listed channel's creator kept kick rights, so a kicked op or creator running a
  modified client could remove everyone from a channel before the cascade reached it. Ops are
  now pruned on every network commit and when a snapshot is applied, and creator rights need
  current membership. Tests: `kicked_op_cannot_kick_in_channels`,
  `kicked_creator_cannot_kick_in_channels`.
- **Unfinished joins (Medium).** A joiner whose inviter went away between the Add commit and
  the state snapshot kept a half-joined network record that refused every further invite from
  that network's members. Such a record no longer counts as being on the network and is
  replaced by the next accepted Welcome for that group. Channels announced before the snapshot
  arrives are kept when it is applied. Tests: `unfinished_join_does_not_block_a_fresh_invite`,
  `channels_announced_before_the_snapshot_survive_it`.
- **Encryption at rest: cached files sniffed for the magic (Medium).** A cached shared file,
  whose bytes come from a peer, that happened to start with the `RSAR` magic was taken for an
  encrypted file in a plaintext directory. That made the directory refuse to encrypt and the
  file unreadable. Cached files are no longer sniffed. A plaintext `local.json` inside an
  encrypted directory was tolerated and left on disk; it is now replaced by the empty state it
  was read as, encrypted, at the next save. Tests:
  `a_cached_file_starting_with_the_magic_is_just_a_file`,
  `plaintext_local_json_in_an_encrypted_dir_is_replaced`.
- **IPv6 loopback (Low).** An authority such as `[::1]evil.com` no longer counts as loopback
  for the plain-HTTP exception. The URL parser refused it anyway. Test: `loopback_authorities`
  in the proto crate.

### Server

- **Invite mailbox scoping (Medium).** Any network key could re-register, and so revoke, the
  invite key of any invite mailbox ID, and could register an invite key for the outer ID of
  another network's epoch mailbox and fill it to the entry cap. Both need a leaked ID (L6).
  Mailboxes now remember which write path created them (schema 2, `mailboxes.kind`) and refuse
  the other. A registration is replaced only by the same key or after it expired; otherwise the
  server answers 409 `invite_taken`. The schema is migrated on first start with the usual
  backup. Tests: `invite_keys_append_to_their_mailbox_only`,
  `invite_keys_cannot_write_into_scoped_mailboxes`,
  `invite_registration_is_first_come_until_expiry`.

### Push relay

- **Cap bounds (Low).** A cap's claimed expiry is bounded to the protocol's cap lifetime (30 days then, 7 since 0.2.30)
  plus a day of clock skew, and the caps folded into one scheduled push are capped at 64 per
  device. Anyone with the relay's public key can mint caps, so these bounds limit what a minted
  cap can cost. Tests: `caps_claiming_a_far_future_expiry_are_refused`,
  `caps_folded_into_one_push_are_bounded`.
- **Relay URL with a path (Low).** A relay URL with a path is refused in settings instead of
  being accepted and then dropped at send time. A relay URL must be `https://host[:port]`.
- **Key zeroing (Low).** The relay's HPKE key pair wipes its seed from memory when dropped.

### Also in this release

- `cargo audit` runs in CI on every push. The advisories that the OpenMLS 0.9 pins make
  unavoidable are listed in
  [`.cargo/audit.toml`](https://github.com/vfilby/rainshadow/blob/main/.cargo/audit.toml)
  with why each doesn't apply.

## Protocol v3 (2026-12-09): per-network write keys

Before releases were numbered. Fixes **M5** and the ex-member half of **M2** and
**M1-residual**:

- The server-wide write token is gone. Writes need the network's own key and are scoped to
  that network, and networks are admitted by owner creation tickets (M5).
- Every network removal rotates the network secret and the write key, so Welcome inboxes,
  KeyPackage stores, and join slots move to addresses an ex-member can't compute (the ex-member
  half of M2 and M1-residual). Current members can still see those; see
  [Known limitations](Security-deep-dive#known-limitations).
- Removing someone from the network cascades them out of every channel and direct message,
  and `/network kick` exists.

Tests:
[`rotation_tests.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-core/src/rotation_tests.rs),
the `m1_*` tests in
[`adversarial_tests.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-core/src/adversarial_tests.rs),
the server's [`tests/api.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-server/tests/api.rs),
and the end-to-end run in
[`crates/rainshadow-e2e`](https://github.com/vfilby/rainshadow/tree/main/crates/rainshadow-e2e).

## Protocol v2 (2026-12-09): group labels inside MLS

Before releases were numbered.

- **Welcome inbox labels (M1).** The label that says what a group is moved into the MLS
  GroupContext. A network member or ex-member reading Welcome inboxes no longer learns channel
  names, whether a channel is open or secret, or that a Welcome is for a direct message. Tests:
  the `m1_*` tests in
  [`adversarial_tests.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-core/src/adversarial_tests.rs).
- **Channels keyed by group ID.** Two channels with the same name no longer collide. Before, a
  Welcome to a second channel with a name you already used was refused, which told the inviter
  so and kept you out, and a secret channel blocked joining the open channel of the same name.
  Secret channels show a tag derived from the group ID that doesn't depend on your other
  channels. Tests:
  [`channel_id_tests.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-core/src/channel_id_tests.rs).

## Protocol v1 (2026-12-08): phase 4 security review

Before releases were numbered. Each fix has an adversarial test in
[`adversarial_tests.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-core/src/adversarial_tests.rs)
or [`policy.rs`](https://github.com/vfilby/rainshadow/blob/main/crates/rainshadow-core/src/policy.rs).

- **C1, H5:** identity binding. A member ID is bound to the signature keys of that member's
  leaves in the network group, and every channel and direct-message check uses it.
- **C2, H1:** commit authorization. Clients check every commit against the authorization
  rules before merging it.
- **H2:** first valid commit wins, so a junk commit can't win a race.
- **H3:** a state snapshot is accepted only from the inviter.
- **H4:** channels are bound to their group.
- **M3:** ciphersuite pinning.
- **M4:** caps on server response sizes.
- **M7:** private modes on local files.
- **L1:** bogus JoinAccepts are ignored.
- **L2:** strings from the network are sanitized before the terminal client shows them.
- **L3:** length caps on remote strings.
- **L4:** bounded page loops when reading from the server.

## Known limitations

What is still open, by design or because the fix is a redesign, is listed in one place:
[Known limitations](Security-deep-dive#known-limitations) in the Security deep dive.
