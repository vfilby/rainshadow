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

## Unreleased: notification bursts

No protocol bump and no server change.

- **Notification spam limits, reshaped (#17).** The push relay allowed one wake-up a minute
  per sender slot and dropped the rest, which also dropped honest bursts. Each slot now has
  20 wake-ups that refill over a minute; when they run out, the slot pauses for a minute, the
  wake-up that hit the limit is pushed with a `paused` flag so the device can say that more
  is waiting, and the rest are dropped, not folded. A device takes 60 preview pushes a
  minute across all senders before the same pause, and the relay holds at most 4096 preview
  pushes waiting to leave, so minted caps can't pile previews up in memory. Previews are
  now pushed one per message without a collapse ID, so one sender's wake-ups can't replace
  another's preview any more. Tests: `one_sender_cannot_spend_the_whole_cap`,
  `device_bucket_pauses_preview_pushes_with_one_notice`, `pending_ceiling_folds_previews`,
  `folded_pushes_count_their_wakes`.
- **The terminal client's last-buffer note is rollback-checked (#28, narrowed).** The TUI
  wrote `tui-state` (which buffer was open) itself, encrypted but without a counter, so it
  was the one private file an attacker who can write the data dir could roll back unnoticed.
  It now goes through the client like every other private file: counted in `counters.json`
  and covered by the anchor outside the data dir. A rolled-back note is refused and the TUI
  starts in the status buffer. Test: `the_ui_note_is_counted_too`.

## 0.2.99 (2026-12-14): pairwise checks for secret channels, self-healing join slots

No protocol bump and no server change. This release is compatible with 0.2.94: clients and
servers of both releases can be mixed. Existing data directories load as they are.

- **Forks of secret and invite-only channels (L5, narrowed).** A server could show members of
  a secret or invite-only channel different histories without anyone noticing, because
  comparing those channels in the network group would show everyone who is in them. Members
  now compare them pairwise: a client tells up to 3 other members of the channel its epoch and
  authenticator, each inside a private conversation they already share, and a mismatch raises
  the same warning as for open channels. Nobody outside the pair learns who is in the
  channel. Private conversations themselves are still unchecked. Tests:
  `a_forked_secret_channel_is_noticed_in_a_shared_query` and
  `pairwise_gossip_reaches_no_one_outside_the_pair` in
  `rainshadow-core/src/gossip_tests.rs`.
- **Full join slots (H2-residual, narrowed).** A network member could fill an open channel's
  16 external-commit slots with junk and block joins until a member happened to commit. A
  member's client now notices a full cap and, after a delay, moves the channel to a fresh
  epoch with an update commit and republishes the join info. The delay starts at a minute
  and doubles with each flooded epoch in a row, up to an hour, so flooding can't make members
  commit without end. Someone turned away while the slots are full is told to try again later
  or ask for an invite. Tests: `a_full_join_cap_heals_with_a_member_commit` and
  `junk_join_floods_cannot_force_endless_commits` in
  `rainshadow-core/src/signed_epoch_tests.rs`.

## 0.2.94 (2026-12-14): owner-bound KeyPackage stores, private invitation inboxes

Server API v4 and database schema 4: update the server and every client together. Existing
data directories and server databases carry over on their own.

- **KeyPackage draining, junk and counts (M2, narrowed).** Any network member could take all
  of another member's KeyPackages, so nobody could invite them until their client refilled
  its store, fill the store with junk KeyPackages, and read its count to see when they were
  invited. Each device's store is now bound to the device's key in the network: the server
  takes deposits and count requests only when that key signs them, and claims only with a
  token derived from the network secret. A store keeps a last-resort KeyPackage, which a
  claim on an empty store returns and leaves in place, and hands out at most 32 one-time
  KeyPackages an hour. Members can still take one-time KeyPackages, which moves invitations
  onto the last resort. Tests: `a_member_without_the_claim_token_cannot_drain_a_store`,
  `only_the_owner_deposits_and_reads_the_count`, `an_empty_store_hands_out_its_last_resort`
  and `claims_past_the_hourly_cap_get_the_last_resort` in the server's `tests/api.rs`;
  `a_member_cannot_fill_or_watch_another_members_store` and
  `draining_a_store_doesnt_stop_invites` in `rainshadow-core/src/kpstore_tests.rs`.
- **Invitation timing and group size (M1-residual, narrowed).** Every network member could
  read every member's Welcome inbox, so they saw when anyone was invited, how often, and from
  the Welcome's size roughly how big the group was. Each KeyPackage now names the inbox its
  Welcome goes to, and only whoever claims it learns that inbox. A device starts a new inbox
  every 2 days and with every network generation. Welcomes are padded to at least 64 KiB, so
  groups of up to a few dozen members look alike. A member who claims one of a device's
  KeyPackages can still watch that inbox. Decoy Welcomes are deferred. Tests:
  `a_member_cant_tell_when_another_was_invited`,
  `welcomes_of_different_group_sizes_look_alike`, `an_upgraded_device_reads_its_old_inbox_for_a_while`
  and `inboxes_rotate_and_retire` in `kpstore_tests.rs`, and
  `m1_welcome_inboxes_reveal_no_group_label` in `adversarial_tests.rs`.

## 0.2.91 (2026-12-14): signed notification previews, rollback checks at rest

No protocol bump, but notification previews, the iOS extension's bridge call and the
encrypted file format changed: update every client and the iOS app together. Encrypted data
directories update themselves on their first start.

- **Preview spoofing (fixed).** Every member of a conversation holds your wake-up capability
  and preview key, so any of them could post a notification preview naming anyone and saying
  anything. Senders now sign previews with their device's MLS signature key. The iOS app keeps
  a list of the member devices for each conversation that can wake it, and the notification
  extension shows a preview only if one of them signed it, with the app's own names for the
  sender, channel and network. Anything else shows "New activity". Tests:
  `signed_preview_names_its_signer` in the protocol crate's `wake.rs`,
  `a_forged_preview_shows_the_generic_text` in the core's `tests/push.rs` and the FFI's
  `push.rs`.
- **At rest (narrowed).** Someone who could write an encrypted data directory could put back
  an older encrypted file, or remove the vault and leave a plaintext directory of their own.
  Each encrypted file now carries a counter, bound into its encryption, and `counters.json`
  keeps the latest one per file, so an older file is refused. The highest counter, and the
  fact that the directory is encrypted, are also kept outside it, so a whole directory put
  back from a backup is refused, and so is a plaintext directory with data where an encrypted
  one was. Existing encrypted directories get counters on their first start. File sizes,
  counts and dates still show, and plaintext from before encryption can still be in backups.
  On desktops the outside record is a file in the preferences folder. Tests:
  `a_rolled_back_file_is_refused`, `a_planted_plaintext_dir_is_refused`,
  `an_encrypted_dir_from_before_counters_migrates` in the core's `tests/at_rest.rs`.

## 0.2.87 (2026-12-14): epoch gossip, push batching, accepted limitations

No protocol bump: older clients skip the new gossip message, and the push relay's API is
unchanged. Existing data directories load as they are.

- **Forks and withholding (L5, narrowed).** A server could show members different histories of
  a group, or hold one member back, and nobody would notice. Members now gossip epoch
  authenticators between the network group and open channels: after a channel moves to a new
  epoch, each member says so in the network group, and after the network group moves, in each
  open channel. A member whose copy differs, or who hasn't caught up after 5 minutes, sees a
  warning in that conversation. Secret and invite-only channels and private conversations
  aren't covered, because gossiping them would show every network member who shares them.
  Tests: `a_forked_open_channel_is_noticed_in_the_network_group`,
  `matching_authenticators_raise_nothing`, `secret_channels_are_never_gossiped`,
  `a_member_held_back_is_warned_after_the_grace` in the core's `gossip_tests.rs`.
- **Push metadata (accepted).** The push relay sends pushes in batches, every few seconds, in
  random order (`--batch-window`, default 3 seconds), so devices woken together are harder to
  link by timing. The relay and Apple can still link devices woken in the same batch; that is
  accepted, and Oblivious HTTP for wake-ups is the hoster's option. Test:
  `wakes_are_released_in_batches` in the relay's `src/tests.rs`.
- **Accepted limitations.** M6 (polling reveals the membership graph), Secrets in app runtimes,
  and Any device is you are closed as accepted: they can't be prevented, or they're how the
  design works. They're listed under [Known limitations](Security-deep-dive#known-limitations)
  with the reasons. [Run a server](Run-a-server) now explains how to hide client IP addresses
  with an Oblivious HTTP relay.

## 0.2.84 (2026-12-14): signed group mailboxes

Server API v3 and database schema 3, so the server and every client update together. Existing
data directories and server databases carry over on their own: each group's mailbox moves to
its new address, and the old one is read once. Tests live in the core's
`signed_epoch_tests.rs`, the server's `tests/api.rs` and `tests/ops.rs`, and the proto crate's
`epoch.rs`.

- **Junk commits (Medium).** Anyone with the network key and a group mailbox's address, such as
  an ex-member, a network member outside the group, or a proxy that saw a write, could fill the
  mailbox's 16-commit limit with junk and block membership changes and external joins for that
  epoch. Each epoch now has a member key and a join key derived from it, the mailbox address is
  bound to both, and the server stores a write only if one of them signed it, and never the
  same signed write twice. Only external commits are capped. A network member can still stall
  external joins to an open channel until the next member commit, and members can spam their
  own group; **H2-residual** stays listed for that (#11). Tests:
  `junk_commits_without_the_epoch_key_are_refused`, `member_commits_survive_a_full_join_cap`,
  `join_signed_appends_are_capped`.
- **Ghost member (Low).** A joiner that backed off from a plausible junk commit left a leaf
  that members had accepted. Outsiders can't post ahead of a joiner any more, and the joiner
  skips anything that isn't a commit for its group and epoch. What's left needs a network
  member who crafts a bad external commit; it is part of **H2-residual** (#13). Test:
  `external_join_survives_outsider_junk`.
- **Commit flag (Low).** Clients no longer tell the server which writes are commits, and fetches
  don't say. Members sign commits and messages with the same key, so only sizes tell them
  apart; the server still sees which writes are external commits. **L7** stays listed,
  narrowed (#10). Test: `junk_commits_without_the_epoch_key_are_refused` (server).
- **Key squatting: not fixed.** Checking key rotations against the epoch keys doesn't work: the
  removed member holds the keys of the epoch the removal is posted in, and the server can't
  tell which epoch follows it. A squatted key can no longer write to any group's mailbox.
  **Key squatting** stays listed (#5).
- **Existing state.** Tests: `state_from_before_signed_epochs_keeps_working`,
  `schema_2_database_migrates_to_signed_epochs`, `the_commit_flag_is_refused`.

## 0.2.81 (2026-12-14): per-sender wake limits, secrets as bytes, device link codes

No protocol bump, but wake caps, wake requests, device links and the phone apps' bridge calls
changed shape, so every client, the push relay and the apps update together. Existing data
directories load as they are. Tests live in the push relay's `src/tests.rs`, the proto crate's
`wake.rs` and `invite.rs`, the core's `tests/push.rs`, `devices_tests.rs` and
`recovery_tests.rs`, and the FFI crate's `src/tests.rs`.

- **Wake spam (Medium).** Any member holding your wake cap could spend its whole rate limit,
  and their extra wake-ups folded into the next push and replaced its preview. Caps are now
  sender-bound: each member's device gets a slot and a token that only it can read, and the
  push relay allows one wake-up a minute per slot and drops the rest. `/notify block <nick>`
  republishes your cap without that member's slot and retracts the old one at the relay. The
  relay learns only a slot number per cap. Closes **Wake spam** (#17). Tests:
  `one_sender_cannot_spend_the_whole_cap`, `wakes_without_their_slot_token_are_dropped`,
  `sender_tokens_reach_only_their_device`, `blocking_one_sender_leaves_the_others`.
- **Secrets in app runtimes (Low).** The phone apps sent passcodes, and Android sent its
  biometric key, as JSON text, which stays in memory as immutable strings. They now send them
  as bytes that they wipe after the call, and the core refuses the old JSON form. The iOS
  notification extension reads the notify keys from the keychain only while it opens a
  preview, hands over the keychain's own bytes and wipes them. The passcode field still holds
  what you type; that residual stays listed (#20). Tests:
  `secrets_cross_the_bridge_as_bytes_only`, `passcode_bodies_are_moved_not_copied`.
- **Leaked device link (Medium).** A device link let in the first device that used it. Now
  both devices show a 6-digit code, and the linking device lets the new one in only after you
  type that code there. The code covers the link, the new device's key and a value sent after
  its request arrives, so a thief with your link can't make their device show your code. Also,
  creating or joining a network without a recovery key now suggests one until you set it up or
  skip it. A stolen unlocked device can still read and send as you until it's removed; that
  stays listed under **Any device is you** (#24). Tests:
  `a_leaked_device_link_needs_the_confirmation_code`, `link_codes_cover_the_whole_handshake`,
  `recovery_is_suggested_at_first_use`.
- **IDs in error text (docs).** Transport errors include the request URL, but since 0.2.77 no
  request path or query carries an ID (`ids_never_appear_in_request_paths`), so this
  limitation is removed.

## 0.2.77 (2026-12-14): old clients retired

No protocol bump, but clients older than 0.2.73 can't use servers from this release and can't
read the envelopes it writes. Tests live in the core's `hardening_tests.rs`, the server's
`tests/api.rs`, the e2e crate's `tests/ids_out_of_paths.rs` and the proto crate's `seal.rs`.

- **Pre-devices joiners (Low).** The refusal of joiners whose client predates several devices
  per member is now always on. An op's client refuses their join request, and every member
  rejects an Add of their leaf, so they can't fork off a network where members have several
  devices. Closes the **Old client joins later** limitation (#25). Tests:
  `a_pre_devices_client_cannot_join_a_multi_device_network`,
  `a_pre_devices_client_is_refused_even_before_anyone_links_a_device`.
- **Proxy edge (Low).** The server no longer answers the old routes that put IDs in the path,
  and clients no longer fall back to them. A client tells you to update a server that lacks the
  header routes. Reverse-proxy access logs now see no IDs from any client. Whatever terminates
  TLS still sees the ID headers and bearer write keys; [Run a server](Run-a-server) covers what
  not to log and why Tailscale Funnel is preferred over a Cloudflare tunnel (#55). Tests:
  `legacy_id_paths_are_not_found`, `ids_never_appear_in_request_paths`,
  `clients_refuse_servers_without_ids_in_headers`, `a_downgraded_server_gets_no_ids_in_paths`.
- **Envelope version (Low).** Clients now write envelope version 1, whose authentication tag
  covers the version byte. They still read version 0, so entries, slots and files stored before
  this release stay readable (#29). Test: `envelope_version_is_bound`.

## 0.2.73 (2026-12-13): IDs out of URL paths, invite-only lock, envelope version

No protocol bump: older clients and servers keep working with this release. Tests live in the
e2e crate's `tests/ids_out_of_paths.rs`, the server's `tests/api.rs`, the core's
`hardening_tests.rs` and the proto crate's `seal.rs`.

- **IDs in URL paths (L6, Medium).** Mailbox, slot, key-package, invite and network IDs were in
  request paths, so reverse-proxy access logs recorded them next to client IP addresses. Every
  such route now has an ID-free twin that takes the IDs in `X-Rainshadow-Net` and
  `X-Rainshadow-Id` headers. Servers advertise `ids-in-headers` in `/v2/info` and keep the old
  routes for older clients; current clients use the new routes whenever the server has them.
  Older clients, and current clients on older servers, still use paths, and a TLS-terminating
  proxy still sees IDs and bearer keys (the **Proxy edge** row in Known limitations). Tests:
  `ids_never_appear_in_request_paths`, `clients_fall_back_to_path_routes_on_older_servers`.
- **Invite-only race (Medium).** Invite-only channels were enforced only by not publishing the
  channel's GroupInfo. A member who committed before seeing the `ChannelUpdate`, or any older
  client, republished it and let any network member self-join until the next commit by an
  up-to-date member. The mode now also lives in the channel group as a GroupContext extension
  that the creator or an op sets with a commit ordered among the channel's own, and every
  member rejects self-joins while it is set. MLS admits the extension only while every leaf
  supports it, so older clients stay out of locked channels instead of forking; a channel that
  still holds one keeps the old protection until it updates. Tests:
  `a_stale_member_commit_does_not_reopen_an_invite_only_channel`,
  `the_invite_only_lock_waits_for_leaves_that_predate_it`.
- **Envelope version (Low).** The outer envelope's version byte wasn't covered by its
  authentication tag. Envelope version 1 binds it into the associated data, and clients accept
  versions 0 and 1, so a server that relabels an envelope makes it fail to open in either
  direction. Clients still write version 0 until every client reads version 1. Test:
  `envelope_version_is_bound`.

## 0.2.56 (2026-12-12): the open list, worked by a team

Fixes for 19 items from the known-limitations list, each with a regression test where
behaviour changed. No protocol change. Tests live in the core's `hardening_tests.rs`,
`rotation_tests.rs` and `devices_tests.rs`, the proto crate's `ids.rs` and `files.rs`, the FFI
crate's `src/tests.rs`, the relay's `src/tests.rs` and the server's `tests/api.rs`.

- **Resurrected member ID (High).** An op could Add a KeyPackage carrying a kicked member's ID
  under a key of their own; the new leaf inherited the nick and could `Edit` the old member's
  lines in every channel it joined. Every client now keeps the IDs of former members (from the
  commits it merges; joiners from the adder's `FormerMembersSnapshot`) and rejects a network Add
  of one; leavers' nick claims are pruned. Only new clients reject such an Add, so a mixed network
  could fork if an op attempted one before everyone updated. Test:
  `an_op_cannot_resurrect_a_kicked_member_id`.
- **KeyPackage burned by a bad Welcome (Medium).** A Welcome to a KeyPackage an earlier Welcome
  had used up (a server handing one KeyPackage to two claimers) was skipped silently while the
  inviter believed it arrived. A single-device client now counts these, says so in the network
  buffer with what to do, and refills its stores. Test: `an_unmatched_welcome_is_reported`.
- **Relay cap minting (Medium).** Anyone with the relay's public key could mint caps for made-up
  tokens, fill the rate table and spend pushes. The relay now rate-limits every POST per client
  IP (10/s, burst 100), pauses tokens Apple reports as bad for an hour, and holds all pushing for
  30 s when bad tokens arrive in bulk; `--trust-proxy` makes it read `X-Forwarded-For` behind a
  proxy. Tests: `source_bucket_limits_posts_per_ip`, `bad_device_tokens_are_paused`.
- **Wake spam, cap retraction (Medium, partial).** Republishing a wake cap never invalidated the
  old one at the relay, so a removed member's copy worked for the cap's remaining life. Devices
  now retract a replaced or withdrawn cap (`POST /v1/retract`, proven by the device token, which
  only the publishing device and the relay know), and `/notify quiet` withdraws the cap for that
  conversation. Per-sender limits inside a cap still need sender-bound tokens, so #17 stays open.
  Tests: `retracted_cap_no_longer_wakes`, `republishing_retracts_the_old_cap_at_the_relay`.
- **Removal window (Medium).** After `/network kick` the kicked member could still read channel
  messages until another member's cascade commit landed, at least 10 s later. The op that kicks
  now commits the cascade for every channel it is in inside the same call, so nothing sent after
  the kick is readable by the ex-member there; channels the op isn't in still use the delayed
  cascade. Test: `a_kick_removes_the_member_from_shared_channels_in_the_same_pass`.
- **Inline image dimensions (Medium).** `file_preview` handed clients any PNG, JPEG, GIF or WebP
  under 16 MB by magic bytes alone; a 20000×20000 PNG is a few KB on the wire and 1.6 GB decoded,
  and killed the iOS app each time its line scrolled into view. The core now reads the size from
  the header and refuses images over 8192 px on a side, or 8192² px in all, for every client (the
  line shows a file card instead); the iOS app also downsamples to 2048 px like Android. Tests:
  `sniff_image_refuses_huge_dimensions`, `file_preview_refuses_huge_dimensions`.
- **Server move showed keys to an unverified host (Medium).** `/server move` proved the new URL
  was the same server by fetching each network's live write key from it, before anything had
  verified the host. The server now has `POST /v2/n/{net}/key/probe`, which answers whether it
  knows a key from a hash of the stored key hash; the client sends that value and the key stays
  home. Servers from before the probe are refused unless the member adds `--force`. Tests:
  `server_move_never_shows_keys_to_an_unverified_server`, `key_probe_answers_by_hash_without_the_key`.
- **At-rest migration: a failed recovery no longer lets the client save in the old format
  (Low).** If turning encryption on or off failed after the commit point and recovery failed too,
  the client kept its old key and its next save wrote beside a committed `migration.json`, which
  the next open then overwrote with the older `.migrating` copy. The store is now poisoned after a
  failed recovery: every save is refused with an error that says to restart, and the restart
  finishes the migration. Test: `a_failed_migration_recovery_blocks_further_saves`.
- **Mailbox IDs in proxy logs (docs, #9 stays open).** The server itself logs no request paths.
  The operator guide now has "Keep request paths out of proxy logs" with Caddy and nginx
  configuration and a Cloudflare note. Moving the IDs out of URL paths needs a protocol bump.
- **Preview replay (Low).** A sealed notification preview had no timestamp and empty
  associated data, so the push relay could re-attach an old preview to a later push. Previews
  now carry the sealing time and are bound to the recipient's wake cap; the notification
  extension opens each under its own cap and shows nothing older than an hour. Older clients'
  previews show as "New activity" on updated phones until those clients update. Test:
  `stale_preview_is_dropped`.
- **Pre-devices joiners (Low, gated).** KeyPackages now advertise device support
  (`label::DEVICES_EXTENSION_TYPE`). The JoinRequest refusal and network-Add check for leaves
  without it exist behind `REQUIRE_DEVICE_CAPABLE_JOINERS` (off) until every client advertises
  it; flipping it in a mixed fleet would fork the group, so #25 stays open. Tests:
  `a_pre_devices_client_cannot_join_a_multi_device_network`,
  `a_pre_devices_client_can_still_join_while_the_gate_is_off`.
- **Secrets not wiped (Low).** `Secret32` and `SealKey` (network secrets, write keys, invite and
  join secrets, notify seeds, file-share secrets, envelope seal keys) were `Copy` and never
  zeroized, so every holder left the bytes in memory until something overwrote them. They are no
  longer `Copy`, wipe themselves on drop, and the notify-seed list is built in a wiped buffer from
  the start; compile-time assertions pin both properties. Wire format unchanged. Tests:
  `secrets_are_wiped_on_drop`, `secrets_keep_their_wire_format`.
- **Ghost leaf after an unfinished join (Low).** If the inviter's client died between the Add
  commit and the snapshot, the joiner's leaf stayed in the network group forever, nickless and
  holding no secret. Every member now remembers new members it saw added without a nick, and an
  op's client removes a leaf still silent after 10 minutes (`GHOST_LEAF_MS`); a joiner that comes
  back later rejoins with a fresh invite. Test: `an_op_removes_a_leaf_that_never_spoke`.
- **Device sweep race (Low).** Two of my devices opening a query with the same peer at once ended
  up in different query groups, and my other devices kept whichever Welcome reached them first.
  Of two query groups with one peer, every device of both members now keeps the one with the
  lower group ID, so all converge; the sweep brings the rest in (SPEC §8.3 has the trade-offs).
  Test: `two_devices_opening_the_same_query_converge`.
- **Android biometric unlock robustness (Low).** A Keystore error (a corrupt or unrecoverable
  entry) surfaced as a raw exception string and skipped the cleanup, and `enable_biometric_key`
  could be cut off by a lock between writing the vault's wrapping and answering, leaving
  biometrics offered that always failed over to the passcode. Every Keystore call now falls back
  to the passcode with a plain message and forgets the sealed key; `enable_biometric_key` and
  `set_biometric` run to completion under a lock. Test: `enable_biometric_key_not_aborted_by_lock`.
- **Biometric wrapping key crosses to Kotlin as bytes (Low, part of #20).** `enable_biometric_key`
  returned the key as base64 inside a JSON string, so Kotlin held an immutable `String` copy until
  garbage collection. It now returns raw bytes the app wipes after sealing. The passcode in both
  apps' runtimes and the base64 argument of `unlock_biometric` remain (#20 stays open).
- **Push relay linked two TLS crypto providers (Low).** reqwest's `rustls-tls` brought ring in next
  to the aws-lc-rs provider the server and core use. The relay now builds its APNs client from the
  same TLS config as the core (aws-lc-rs, TLS 1.3 only, X25519MLKEM768 first, HTTP/2 ALPN);
  `cargo tree -i ring` is empty on every target.
- **CI tool versions pinned, release builds use `--locked` (Low).** cargo-audit, XcodeGen (release
  zip with a SHA-256 check) and segno (`pip --require-hashes`) are pinned; the desktop, Android and
  iOS release builds and the FFI tests pass `--locked`, so a lockfile rewrite fails the build
  instead of going unnoticed.
- **TUI dropped unmaintained chrono (Low).** The terminal client formats times with jiff;
  `/set timestamp` formats and rendering are unchanged. chrono remains in `Cargo.lock` only through
  a weak optional feature of serde_with that nothing enables, so RUSTSEC-2026-0543 is ignored in
  `.cargo/audit.toml` with that reason.
- **Markdown URL parsing was quadratic in trailing punctuation (Low).** `url_end` recounted
  parentheses over the URL for every trailing character it stripped; the TypeScript port also
  allocated per strip. Both now count once. Test: `url_end_trailing_parens_is_linear` (Rust and
  vitest).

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

Still open from this pass, each with an issue: the envelope version byte isn't authenticated
(a protocol bump). Load shedding, the poisoned tree, the FFI lock race and the openable file
types were fixed in 0.2.32; the preview replay, unwiped secrets, resurrected member IDs, iOS
image dimensions, Android biometric errors and the markdown URL parser in 0.2.56, above. See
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
