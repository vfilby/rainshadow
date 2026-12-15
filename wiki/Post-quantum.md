# Post-quantum cryptography

This page explains what "post-quantum" means for rainshadow: which parts of the system already
resist a quantum computer, which parts don't yet, and what each remaining step waits on. It's
written for security reviewers and for anyone deciding whether rainshadow's protection fits
their needs.

For every algorithm and derivation in detail, see [Cryptography](Cryptography). For the threat
model and the full list of known limitations, see the [Security deep dive](Security-deep-dive).

**Note:** rainshadow is a prototype. Its cryptography hasn't had an external audit, and the
post-quantum algorithms it uses are standardized but young. That's why every post-quantum
algorithm runs alongside a classical one, never alone.

## The goal

A quantum computer large enough to break today's public-key cryptography doesn't exist. It
still shapes what rainshadow does today, because it would threaten two different things on two
different timelines:

- **Confidentiality.** Traffic recorded now can be kept and decrypted later. Key agreement has
  to resist a quantum computer *today*, or everything sent today is exposed the day one exists.
- **Authenticity.** A forged signature only works at the moment of the attack. Signatures have
  to resist a quantum computer *before one exists*, not before.

rainshadow takes them in that order. Post-quantum confidentiality is property 3 of
[`SPEC.md` section 0](https://github.com/vfilby/rainshadow/blob/main/SPEC.md#0-properties-do-not-trade-these-away),
one of the properties later changes aren't allowed to weaken, and it has held since the first
release. Post-quantum signatures are on the roadmap, and the rest of this page says what's
between here and there.

Two rules apply throughout:

1. **Hybrid, never post-quantum alone.** Key agreement combines X25519 with ML-KEM-768. An
   attacker has to break both. If ML-KEM turns out to have a flaw, the protection falls back to
   what every modern messenger offers today, not to nothing.
1. **One ciphersuite, no negotiation.** Every client refuses a KeyPackage, Welcome, or GroupInfo
   that uses any other ciphersuite, so nobody can be talked down to a classical one.

## What resists a quantum computer today

| Where | Mechanism | Notes |
|---|---|---|
| MLS key agreement, in every group | X-Wing (X25519 + ML-KEM-768), ciphersuite `0x004D` | Network, channels, direct messages, and devices groups. Covers Welcomes, commits, and KeyPackages. |
| Everything derived from an MLS epoch | HKDF-SHA256 from the MLS exporter | Mailbox IDs, seal keys, and epoch append keys inherit the protection of the epoch they come from. |
| The outer envelope on every server object | XChaCha20-Poly1305 with 256-bit keys | Symmetric. A quantum computer halves the effective key length, which leaves a 128-bit margin. |
| Push notifications | HPKE with the X-Wing KEM | Wake capabilities sealed to the relay and previews sealed to the recipient's notify key. |
| The recovery account key | An X-Wing HPKE key pair derived from the recovery key | What each network's recovery key is sealed to. |
| Encryption at rest | Argon2id, XChaCha20-Poly1305, AES-256, HKDF-SHA256 | Symmetric. |
| Server write keys, creation tickets, invite secrets, device-link codes | Random 32-byte secrets, SHA-256, HKDF-SHA256 | No public-key cryptography involved. |
| Transport | TLS 1.3 with X25519MLKEM768 first | Only when the other end supports it. See [Transport](#transport) below. |

Hashes are used for fingerprints, message IDs, key hashes on the server, and secret-channel
tags. They're all SHA-256, which keeps enough margin against the known quantum speedups.

In practice this means: a copy of everything the server ever stored, kept until a quantum
computer exists, yields nothing. The same holds for a recording of the TLS traffic to a server
or relay that negotiated the hybrid key exchange.

## What is still classical

Every remaining classical primitive is a signature or another kind of authentication. None of
them lets an attacker read recorded traffic. What they'd let a quantum attacker do is
impersonate someone, live, at the time they have the computer.

| Where | Algorithm | What a quantum attacker could do | Tracking |
|---|---|---|---|
| MLS signatures: every device's key on every network | Ed25519 | Forge a member's commits and messages, or add a device to a group, in a live attack. | [#34](https://github.com/vfilby/rainshadow/issues/34) |
| Epoch mailbox appends: the member key and the join key | Ed25519 | Post entries into an epoch mailbox. Clients drop them when MLS can't verify them, so this is junk, not content. | [#34](https://github.com/vfilby/rainshadow/issues/34) |
| KeyPackage stores | Ed25519 (the device's MLS key) | Deposit or delete KeyPackages in a device's store. | [#34](https://github.com/vfilby/rainshadow/issues/34) |
| Recovery: the per-network recovery key and recovery authorizations | Ed25519 | Forge an unlink or a rejoin for a member. The secret of each recovery key is sealed with X-Wing, so it stays confidential. | [#34](https://github.com/vfilby/rainshadow/issues/34) |
| Notification previews | Ed25519 (the sender's MLS key) | Forge the sender's name in a preview. | [#34](https://github.com/vfilby/rainshadow/issues/34) |
| Invite and device links | The `fp` pins the inviter's Ed25519 key | Impersonate the inviter to someone who holds the link, while the link is valid. | [#34](https://github.com/vfilby/rainshadow/issues/34) |
| Sender slots in wake capabilities | X25519 | Unmask another member's rate-limit token for one capability, which lives at most 7 days. A deliberate choice: the token has no value beyond that. | By design, [`SPEC.md` section 8.9](https://github.com/vfilby/rainshadow/blob/main/SPEC.md#89-notifications-rainshadow_protowake-enginewakers-rainshadow-push) |
| The push relay's login to Apple | ES256 (P-256) JWT | Send pushes as the relay. Apple's requirement; it authenticates nothing between users. | Out of rainshadow's hands |
| TLS certificates, and key exchange when the peer lacks X25519MLKEM768 | Web PKI (RSA, ECDSA); X25519 or P-256 | Impersonate a server or relay and watch metadata and timing. Content never depends on TLS: MLS and the outer envelope protect it either way. | The web PKI has no post-quantum certificates yet |

rainshadow's own Ed25519 uses outside MLS don't depend on OpenMLS, but each is a wire-format
change, so the natural point to move them is together with the MLS suite.

## In progress and waiting on dependencies

Everything below is tracked in two GitHub issues:
[#2](https://github.com/vfilby/rainshadow/issues/2), the OpenMLS upgrade, and
[#34](https://github.com/vfilby/rainshadow/issues/34), post-quantum signatures, which depends
on it. Both carry the `known-limitation` label and appear in the known-limitations tables of
the [Security deep dive](Security-deep-dive#known-limitations) and `SPEC.md` section 14.

### OpenMLS 0.10

rainshadow builds on OpenMLS 0.9 with its libcrux crypto provider, the provider that had the
X-Wing ciphersuite. OpenMLS 0.9 pins a libcrux KEM and a DRBG with known panics on malformed
input (RUSTSEC-2026-0329, -0330, and -0331). Clients check every key's length before libcrux
sees it, and `cargo audit` runs in CI with each accepted advisory and its reason listed in
`.cargo/audit.toml`. Only an OpenMLS release can clear them.

Status on 2026-12-14:

- OpenMLS 0.10.0-rc.2 and `openmls_libcrux_crypto` 0.5.0-rc.2 were published on 2026-12-08,
  built on hpke-rs 0.8 and a fixed libcrux. There's no final 0.10.0 yet. It raises the minimum
  Rust version to 1.94.
- 0.10 changes how the ML-KEM and X-Wing KEMs derive key pairs, to follow the HPKE post-quantum
  draft. OpenMLS's own changelog states that groups using those ciphersuites can't interoperate
  with 0.9, and that KeyPackages and group state written by 0.9 can't be loaded by 0.10.

So the upgrade isn't a dependency bump. It's a protocol version bump with a migration and an
overlap window, under the compatibility policy in
[`SPEC.md` section 6.7](https://github.com/vfilby/rainshadow/blob/main/SPEC.md#67-versions-and-upgrades).
The key-length guard stays after the upgrade: a key of the wrong length can never be encrypted
to, whatever the library does with it.

### Final ciphersuite code points

Ciphersuite `0x004D` is a provisional code point behind OpenMLS's draft feature. The IETF
draft it comes from,
[draft-ietf-mls-pq-ciphersuites](https://datatracker.ietf.org/doc/draft-ietf-mls-pq-ciphersuites/),
finished IETF Last Call on 2026-12-03 at revision -08 and is in IESG evaluation to become a
Proposed Standard. Its final table doesn't contain an X-Wing, ChaCha20-Poly1305, Ed25519
suite. OpenMLS's main branch has already moved to the -08 code points; that change isn't in
the 0.10 release candidates yet.

The suites in -08 that keep a hybrid KEM:

| Code point | Suite | KEM | Signature |
|---|---|---|---|
| `0x0010` | `MLS_128_MLKEM768X25519_AES128GCM_SHA256_Ed25519` | ML-KEM-768 + X25519 | Ed25519 |
| `0x0011` | `MLS_128_MLKEM768X25519_AES256GCM_SHA384_Ed25519` | ML-KEM-768 + X25519 | Ed25519 |
| `0x0020` | `MLS_128_MLKEM768X25519_CHACHA20POLY1305_SHA384_MLDSA44` | ML-KEM-768 + X25519 | ML-DSA-44 |

The hybrid KEM in these suites is the same combination of X25519 and ML-KEM-768 as X-Wing,
specified through the
[HPKE post-quantum draft](https://datatracker.ietf.org/doc/draft-ietf-hpke-pq/) instead of the
[X-Wing draft](https://datatracker.ietf.org/doc/draft-connolly-cfrg-xwing-kem/). Moving to any
of them is a ciphersuite change, and so incompatible with today's groups. Because the OpenMLS
0.10 upgrade is already incompatible, the two changes belong in the same migration. Which suite
to land on is the open decision: `0x0011` keeps Ed25519 and defers the signature question, and
`0x0020` settles it (see the next section).

### Post-quantum signatures

The MLS draft defines no hybrid signature. Its post-quantum option is pure ML-DSA, and the only
suite that pairs it with a hybrid KEM is `0x0020` with ML-DSA-44. So the choice is between
Ed25519 and ML-DSA-44, not between classical and hybrid.

What it waits on:

- **The crypto provider.** OpenMLS 0.9 already implements the ML-DSA suites, but only in its
  RustCrypto provider. The libcrux provider rainshadow uses signs with Ed25519 only. The options
  are an ML-DSA capable libcrux provider, or a switch to the RustCrypto provider for everything.
- **A protocol bump.** A signature change is a ciphersuite change. It can ride the same
  protocol bump as OpenMLS 0.10 and the final code points, or a later one.

What it costs, which is why it isn't a quick decision:

| | Ed25519 | ML-DSA-44 |
|---|---|---|
| Public key | 32 bytes | 1,312 bytes |
| Signature | 64 bytes | 2,420 bytes |

Every leaf of an MLS ratchet tree carries a public key and a signature, so KeyPackages,
Welcomes, GroupInfo, and commits grow by a few kilobytes per member. Welcomes for large groups
already press against the 64 KiB padding limit
([#3](https://github.com/vfilby/rainshadow/issues/3)). The size buckets the server sees and
the measurements in `SPEC.md` section 2 would need redoing. Outside MLS, a signed notification
preview would grow by about 2.4 KB inside a push payload that Apple caps at 4 KB.

Nothing has been built for this yet. Issue #34 tracks it.

### HPKE outside MLS

Push notifications and the recovery account key use HPKE with the X-Wing KEM from hpke-rs 0.7
and its libcrux backend, under the X-Wing draft-06 KEM identifier `0x647a`. hpke-rs 0.8, which
arrives with OpenMLS 0.10, follows the HPKE post-quantum draft. If the KEM identifier or its key
derivation changes, each holder of a key needs a plan:

- **Relay keys** live on the push relay, and the app is built with the relay's public key. A
  relay key rollover handles it.
- **Notify keys** are fresh for every wake capability and live at most 7 days. They roll over
  on their own.
- **The recovery account key** is derived from the recovery key, which is stored nowhere.
  Existing bindings are sealed to the old public key, and a device can compute the new public
  key only from the recovery key itself. A migration would either ask each person to type
  their recovery key once, or keep accepting the old sealing until they do.

X-Wing itself is still an Internet-Draft, at revision -11 of 2026-09-23 on the Independent
Submission stream. The CFRG's hybrid KEM work and the HPKE post-quantum draft define the
equivalent ML-KEM-768 with X25519 construction. Until those are RFCs, identifiers can move.

### Transport

Clients, the server, and the push relay prefer X25519MLKEM768 and fall back to X25519 or
P-256 when the other end doesn't offer it. Two things are outside this repository:

- **Where TLS ends.** Behind Tailscale Funnel or a reverse proxy, that proxy picks the key
  exchange. If you host a server or relay that way, turn on X25519MLKEM768 in the proxy where
  it's available. See [Run a server](Run-a-server) and [Run a push relay](Run-a-push-relay).
- **Certificates.** The web PKI issues no post-quantum certificates yet.

Neither matters for message content, which MLS and the outer envelope protect regardless of
TLS. TLS protects metadata and timing from network observers.

## What this means for you

- Messages, files, and membership changes sent today stay private even if a quantum computer
  is built later. So do your recovery key's secrets and your notification previews.
- Until signatures move, a future quantum computer could let someone impersonate a member in
  a live attack at that time. It couldn't use recorded traffic to do so, and it couldn't read
  anything.
- The next protocol version will change the ciphersuite, so expect a migration with an
  overlap window rather than a silent update. [Security updates](Security-updates) and the
  changelog will say when.

## Further reading

- [Cryptography](Cryptography): every algorithm, key derivation, and encryption layer.
- [Security deep dive](Security-deep-dive): the threat model and all known limitations.
- [`SPEC.md`](https://github.com/vfilby/rainshadow/blob/main/SPEC.md) sections 0, 2, 12,
  and 14: the properties, the stack and its pins, the shortcuts, and the roadmap.
- Issues [#2](https://github.com/vfilby/rainshadow/issues/2) and
  [#34](https://github.com/vfilby/rainshadow/issues/34).
- [draft-ietf-mls-pq-ciphersuites](https://datatracker.ietf.org/doc/draft-ietf-mls-pq-ciphersuites/),
  [draft-ietf-hpke-pq](https://datatracker.ietf.org/doc/draft-ietf-hpke-pq/), and
  [draft-connolly-cfrg-xwing-kem](https://datatracker.ietf.org/doc/draft-connolly-cfrg-xwing-kem/).
- The [OpenMLS changelog](https://github.com/openmls/openmls/blob/main/CHANGELOG.md) for the
  0.10 compatibility notes.
