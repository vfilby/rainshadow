//! Mailbox and seal-key derivation (SPEC.md §4). All HKDF-SHA256.
//!
//! Two roots:
//! * **Epoch secret** `E` = MLS exporter output: `export_secret(label = EXPORTER_LABEL,
//!   context = b"", len = 32)` for the group's *current* epoch. `E` is used directly as the
//!   HKDF PRK (`Hkdf::from_prk`). Rotates every MLS epoch.
//! * **Static secret** `S` (network secret, channel join secret, invite secret): PRK =
//!   HKDF-Extract(salt = STATIC_SALT, ikm = S).
//!
//! Each derivation is HKDF-Expand(PRK, info, 32) with the info strings below (ASCII, no NUL),
//! optionally followed by the 16 raw bytes of a [`MemberId`].
//!
//! v3 adds (SPEC §4): server scopes ([`scoped_id`]), the per-generation network secret and
//! write key ([`rotation`]), join secrets derived from the network secret
//! ([`channel_join_secret`]), invite keys ([`invite_key`]) and the key hash the server stores
//! ([`key_hash`]).

use hkdf::Hkdf;
use sha2::{Digest, Sha256};

use crate::ids::{Fingerprint, MailboxId, MemberId, MsgId, SealKey, Secret32, ServerNetId};

/// MLS exporter label used to obtain the epoch secret `E`.
pub const EXPORTER_LABEL: &str = "rainshadow/v1/epoch";
/// Salt for HKDF-Extract over static secrets.
pub const STATIC_SALT: &[u8] = b"rainshadow/v1/static";

pub const INFO_MAILBOX_MSG: &[u8] = b"rainshadow/v1/mailbox/msg";
pub const INFO_SEAL_MSG: &[u8] = b"rainshadow/v1/seal/msg";
pub const INFO_MAILBOX_JOIN: &[u8] = b"rainshadow/v1/mailbox/join";
pub const INFO_SEAL_JOIN: &[u8] = b"rainshadow/v1/seal/join";
pub const INFO_MAILBOX_INVITE: &[u8] = b"rainshadow/v1/mailbox/invite";
pub const INFO_SEAL_INVITE: &[u8] = b"rainshadow/v1/seal/invite";
pub const INFO_MAILBOX_KP: &[u8] = b"rainshadow/v1/mailbox/kp";
pub const INFO_SEAL_KP: &[u8] = b"rainshadow/v1/seal/kp";
pub const INFO_MAILBOX_WELCOME: &[u8] = b"rainshadow/v1/mailbox/welcome";
pub const INFO_SEAL_WELCOME: &[u8] = b"rainshadow/v1/seal/welcome";
pub const INFO_MAILBOX_KP_DEVICE: &[u8] = b"rainshadow/v3/mailbox/kp-device";
pub const INFO_SEAL_KP_DEVICE: &[u8] = b"rainshadow/v3/seal/kp-device";
pub const INFO_MAILBOX_INBOX: &[u8] = b"rainshadow/v5/mailbox/inbox";
pub const INFO_SEAL_INBOX: &[u8] = b"rainshadow/v5/seal/inbox";

/// MLS exporter label for a generation's rotation root `R` (SPEC §7.4).
pub const ROTATE_EXPORTER_LABEL: &str = "rainshadow/v3/rotate";
pub const INFO_NETWORK_SECRET: &[u8] = b"rainshadow/v3/network-secret";
pub const INFO_WRITE_KEY: &[u8] = b"rainshadow/v3/write-key";
pub const INFO_JOIN_SECRET: &[u8] = b"rainshadow/v3/join-secret";
pub const INFO_INVITE_KEY: &[u8] = b"rainshadow/v3/invite-key";
pub const SCOPE_DOMAIN: &[u8] = b"rainshadow/v3/scoped";
pub const KEY_HASH_DOMAIN: &[u8] = b"rainshadow/v3/key-hash";
pub const KEY_PROBE_DOMAIN: &[u8] = b"rainshadow/v3/key-probe";

pub const MSGID_DOMAIN: &[u8] = b"rainshadow/v1/msgid";
pub const FINGERPRINT_DOMAIN: &[u8] = b"rainshadow/v1/fp";

/// A mailbox address plus the key that seals everything stored in it. Not `Copy`: the
/// seal key is wiped when the pair is dropped (see `ids.rs`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MailboxKeys {
    pub mailbox: MailboxId,
    pub seal: SealKey,
}

static_assertions::assert_not_impl_any!(MailboxKeys: Copy);

fn expand(prk: &Hkdf<Sha256>, info: &[u8], suffix: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    let parts = [info, suffix];
    prk.expand_multi_info(&parts, &mut out)
        .expect("32 bytes is a valid HKDF-SHA256 output length");
    out
}

fn static_prk(s: &Secret32) -> Hkdf<Sha256> {
    Hkdf::<Sha256>::new(Some(STATIC_SALT), s.as_bytes())
}

fn pair(prk: &Hkdf<Sha256>, mb: &[u8], seal: &[u8], suffix: &[u8]) -> MailboxKeys {
    MailboxKeys {
        mailbox: MailboxId(expand(prk, mb, suffix)),
        seal: SealKey(expand(prk, seal, suffix)),
    }
}

/// A mailbox/seal pair from a static secret (used by [`crate::files::chunk_keys`]).
pub fn static_pair(secret: &Secret32, mb: &[u8], seal: &[u8], suffix: &[u8]) -> MailboxKeys {
    pair(&static_prk(secret), mb, seal, suffix)
}

/// Per-epoch message mailbox of any MLS group (network, channel, query): the inner ID is
/// bound to the epoch's signing keys (`crate::epoch`, SPEC §4). `epoch_secret` = MLS
/// `export_secret(EXPORTER_LABEL, b"", 32)` in that epoch.
pub fn epoch_keys(epoch_secret: &[u8; 32]) -> MailboxKeys {
    crate::epoch::EpochKeys::derive(epoch_secret).keys
}

/// The epoch mailbox as releases before signed epoch mailboxes derived it (same seal key,
/// inner ID from [`INFO_MAILBOX_MSG`]). A client reads it once after upgrading, for what
/// was posted there before (SPEC §6.7); nothing writes to it any more.
pub fn legacy_epoch_keys(epoch_secret: &[u8; 32]) -> MailboxKeys {
    let prk = Hkdf::<Sha256>::from_prk(epoch_secret).expect("32-byte PRK is valid");
    pair(&prk, INFO_MAILBOX_MSG, INFO_SEAL_MSG, &[])
}

/// Join slot of an open channel (holds `Payload::JoinInfo`), from the channel's join secret.
pub fn join_keys(join_secret: &Secret32) -> MailboxKeys {
    pair(&static_prk(join_secret), INFO_MAILBOX_JOIN, INFO_SEAL_JOIN, &[])
}

/// Network invite mailbox, from the invite secret carried in the `rainshadow://` link.
pub fn invite_keys(invite_secret: &Secret32) -> MailboxKeys {
    pair(&static_prk(invite_secret), INFO_MAILBOX_INVITE, INFO_SEAL_INVITE, &[])
}

/// A network member's KeyPackage store, from the network secret.
pub fn kp_keys(network_secret: &Secret32, member: &MemberId) -> MailboxKeys {
    pair(&static_prk(network_secret), INFO_MAILBOX_KP, INFO_SEAL_KP, member.as_bytes())
}

/// One device's KeyPackage store (SPEC §3.2): inviters claim one KP per device of a member.
/// A member with a single device also keeps its [`kp_keys`] store filled, for clients that
/// don't know about devices.
pub fn kp_device_keys(network_secret: &Secret32, member: &MemberId, sig_pub: &[u8]) -> MailboxKeys {
    let fp = fingerprint(sig_pub);
    let mut suffix = member.as_bytes().to_vec();
    suffix.extend_from_slice(fp.as_bytes());
    pair(&static_prk(network_secret), INFO_MAILBOX_KP_DEVICE, INFO_SEAL_KP_DEVICE, &suffix)
}

/// A network member's Welcome inbox (added to a channel or query), from the network secret.
pub fn welcome_keys(network_secret: &Secret32, member: &MemberId) -> MailboxKeys {
    pair(
        &static_prk(network_secret),
        INFO_MAILBOX_WELCOME,
        INFO_SEAL_WELCOME,
        member.as_bytes(),
    )
}

/// The token that claims from the owner-bound KeyPackage store with inner ID `store`
/// (`crate::kpstore`): every current member can derive it; someone who has the network key
/// and saw the store's ID, but not the network secret, can't.
pub fn kp_claim_token(network_secret: &Secret32, store: &MailboxId) -> Secret32 {
    Secret32(expand(&static_prk(network_secret), crate::kpstore::INFO_CLAIM, store.as_bytes()))
}

/// A Welcome inbox from its own secret (SPEC §4, issue #3). A device makes a new one every
/// few days and with every generation, and names it in the KeyPackages it deposits
/// (`Payload::OwnedKeyPackage`); only whoever claims one of those learns it.
pub fn inbox_keys(inbox_secret: &Secret32) -> MailboxKeys {
    pair(&static_prk(inbox_secret), INFO_MAILBOX_INBOX, INFO_SEAL_INBOX, &[])
}

/// Outer (server-side) ID of an object a network writes: SHA-256(SCOPE_DOMAIN || network ||
/// inner). The server computes it from the request and stores only the result, so its data
/// doesn't say which objects belong to which network (SPEC §6.1).
pub fn scoped_id(network: &ServerNetId, inner: &MailboxId) -> MailboxId {
    let mut h = Sha256::new();
    h.update(SCOPE_DOMAIN);
    h.update(network.as_bytes());
    h.update(inner.as_bytes());
    MailboxId(h.finalize().into())
}

/// A generation's network secret and write key from its rotation root `R` = MLS
/// `export_secret(ROTATE_EXPORTER_LABEL, b"", 32)` in the epoch that starts it (SPEC §7.4).
pub fn rotation(root: &[u8; 32]) -> (Secret32, Secret32) {
    let prk = Hkdf::<Sha256>::from_prk(root).expect("32-byte PRK is valid");
    (
        Secret32(expand(&prk, INFO_NETWORK_SECRET, &[])),
        Secret32(expand(&prk, INFO_WRITE_KEY, &[])),
    )
}

/// An open channel's join secret: follows the network secret, so it rotates with it.
pub fn channel_join_secret(network_secret: &Secret32, group_id: &[u8]) -> Secret32 {
    Secret32(expand(&static_prk(network_secret), INFO_JOIN_SECRET, group_id))
}

/// The key that may append to an invite mailbox, from the link's invite secret.
pub fn invite_key(invite_secret: &Secret32) -> Secret32 {
    Secret32(expand(&static_prk(invite_secret), INFO_INVITE_KEY, &[]))
}

/// What the server stores for a write key, invite key or ticket.
pub fn key_hash(key: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(KEY_HASH_DOMAIN);
    h.update(key);
    h.finalize().into()
}

/// What a client sends to ask a server whether it knows a write key without showing it
/// (`POST /v2/n/{net}/key/probe`, SPEC §6.2, §6.7): a hash of the stored [`key_hash`], so the
/// server can compute it from what it keeps, and whoever answers at an unverified URL
/// learns neither the key nor the value the real server stores.
pub fn key_probe(key_hash: &[u8; 32]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(KEY_PROBE_DOMAIN);
    h.update(key_hash);
    h.finalize().into()
}

/// Message ID = SHA-256(MSGID_DOMAIN || 0x00 || u16be(len(group_id)) || group_id
///                      || sender MemberId (16) || encoded AppMessage bytes).
/// `group_id` is the MLS group ID bytes; `app_bytes` exactly as carried in the MLS
/// application message (postcard encoding of [`crate::app::AppMessage`]).
pub fn msg_id(group_id: &[u8], sender: &MemberId, app_bytes: &[u8]) -> MsgId {
    let mut h = Sha256::new();
    h.update(MSGID_DOMAIN);
    h.update([0u8]);
    h.update((group_id.len() as u16).to_be_bytes());
    h.update(group_id);
    h.update(sender.as_bytes());
    h.update(app_bytes);
    MsgId(h.finalize().into())
}

/// Identity fingerprint of a per-network signature public key.
pub fn fingerprint(signature_public_key: &[u8]) -> Fingerprint {
    let mut h = Sha256::new();
    h.update(FINGERPRINT_DOMAIN);
    h.update(signature_public_key);
    let d: [u8; 32] = h.finalize().into();
    let mut f = [0u8; 16];
    f.copy_from_slice(&d[..16]);
    Fingerprint(f)
}

/// One fingerprint for a member with several device keys (SPEC §3.2): the fingerprint of
/// the sorted keys, length-prefixed. With one key it is [`fingerprint`] of that key, so a
/// member with one device keeps the fingerprint people compared.
pub fn identity_fingerprint(keys: &[Vec<u8>]) -> Fingerprint {
    if let [one] = keys {
        return fingerprint(one);
    }
    let mut sorted = keys.to_vec();
    sorted.sort();
    let mut buf = Vec::new();
    for k in sorted {
        buf.extend_from_slice(&(k.len() as u16).to_be_bytes());
        buf.extend_from_slice(&k);
    }
    fingerprint(&buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `expand` concatenates `info || suffix` without a length prefix, so no label may be a
    /// prefix of another: `…/kp` next to `…/kp2` would let a chosen suffix alias derivations.
    #[test]
    fn labels_are_prefix_free() {
        let labels: &[&[u8]] = &[
            INFO_MAILBOX_MSG,
            INFO_SEAL_MSG,
            INFO_MAILBOX_JOIN,
            INFO_SEAL_JOIN,
            INFO_MAILBOX_INVITE,
            INFO_SEAL_INVITE,
            INFO_MAILBOX_KP,
            INFO_SEAL_KP,
            INFO_MAILBOX_WELCOME,
            INFO_SEAL_WELCOME,
            INFO_MAILBOX_KP_DEVICE,
            INFO_SEAL_KP_DEVICE,
            INFO_MAILBOX_INBOX,
            INFO_SEAL_INBOX,
            crate::kpstore::STORE_DOMAIN,
            crate::kpstore::DEPOSIT_DOMAIN,
            crate::kpstore::COUNT_DOMAIN,
            crate::kpstore::INFO_CLAIM,
            crate::kpstore::CLAIM_HASH_DOMAIN,
            INFO_NETWORK_SECRET,
            INFO_WRITE_KEY,
            INFO_JOIN_SECRET,
            INFO_INVITE_KEY,
            SCOPE_DOMAIN,
            KEY_HASH_DOMAIN,
            KEY_PROBE_DOMAIN,
            crate::epoch::INFO_SIGN_MEMBER,
            crate::epoch::INFO_SIGN_JOIN,
            crate::epoch::MAILBOX_DOMAIN,
            crate::epoch::APPEND_DOMAIN,
            MSGID_DOMAIN,
            FINGERPRINT_DOMAIN,
            crate::hook::INFO_HOOK_KEM,
            crate::hook::INFO_HOOK_DELEGATED,
            crate::hook::HOOK_ID_DOMAIN,
            crate::hook::HOOK_PK_DOMAIN,
            crate::hook::HOOK_CERT_DOMAIN,
            crate::hook::HOOK_MEMBER_SIG_DOMAIN,
            crate::hook::HOOK_CHAIN_SIG_DOMAIN,
            crate::hook::HOOK_DELETE_DOMAIN,
            crate::hook::HOOK_ATTEST_DOMAIN,
            crate::hook::HOOK_ROOT_SIG_DOMAIN,
            crate::hook::HOOK_WAKE_DOMAIN,
            crate::hook::HOOK_SEAL_INFO,
        ];
        for (i, a) in labels.iter().enumerate() {
            for (j, b) in labels.iter().enumerate() {
                assert!(
                    i == j || !b.starts_with(a),
                    "{} is a prefix of {}",
                    String::from_utf8_lossy(a),
                    String::from_utf8_lossy(b)
                );
            }
        }
    }

    #[test]
    fn derivations_are_deterministic_and_distinct() {
        let s = Secret32([7u8; 32]);
        let m = MemberId([1u8; 16]);
        let a = join_keys(&s);
        assert_eq!(a, join_keys(&s));
        let all = [
            join_keys(&s),
            invite_keys(&s),
            kp_keys(&s, &m),
            welcome_keys(&s, &m),
            kp_device_keys(&s, &m, b"key"),
            inbox_keys(&s),
            epoch_keys(&[7u8; 32]),
            legacy_epoch_keys(&[7u8; 32]),
        ];
        for i in 0..all.len() {
            assert_ne!(all[i].mailbox.0, all[i].seal.0);
            for j in i + 1..all.len() {
                assert_ne!(all[i].mailbox, all[j].mailbox);
            }
        }
        assert_ne!(kp_keys(&s, &m), kp_keys(&s, &MemberId([2u8; 16])));
    }

    #[test]
    fn v3_derivations() {
        let n = ServerNetId([1; 16]);
        let i = MailboxId([2; 32]);
        assert_ne!(scoped_id(&n, &i), i);
        assert_ne!(scoped_id(&n, &i), scoped_id(&ServerNetId([3; 16]), &i));
        assert_ne!(scoped_id(&n, &i), scoped_id(&n, &MailboxId([4; 32])));
        let (ns, wk) = rotation(&[5; 32]);
        assert_ne!(ns, wk);
        assert_ne!(rotation(&[6; 32]).0, ns);
        assert_ne!(channel_join_secret(&ns, b"g1"), channel_join_secret(&ns, b"g2"));
        assert_ne!(channel_join_secret(&ns, b"g1"), channel_join_secret(&wk, b"g1"));
        assert_ne!(invite_key(&ns).0, invite_keys(&ns).mailbox.0);
        assert_ne!(key_hash(&ns.0), key_hash(&wk.0));
        // The probe is a function of the stored hash only, and differs from it and the key.
        let h = key_hash(&wk.0);
        assert_eq!(key_probe(&h), key_probe(&h));
        assert_ne!(key_probe(&h), h);
        assert_ne!(key_probe(&h), wk.0);
        assert_ne!(key_probe(&h), key_probe(&key_hash(&ns.0)));
    }

    #[test]
    fn msg_id_binds_inputs() {
        let m = MemberId([1u8; 16]);
        let a = msg_id(b"g", &m, b"x");
        assert_ne!(a, msg_id(b"h", &m, b"x"));
        assert_ne!(a, msg_id(b"g", &MemberId([2u8; 16]), b"x"));
        assert_ne!(a, msg_id(b"g", &m, b"y"));
        assert!(a.matches_prefix(&a.to_hex()[..6]));
    }
}
