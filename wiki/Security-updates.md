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

- **Cap bounds (Low).** A cap's claimed expiry is bounded to the protocol's 30-day lifetime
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
