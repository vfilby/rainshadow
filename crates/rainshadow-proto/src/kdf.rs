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

use hkdf::Hkdf;
use sha2::{Digest, Sha256};

use crate::ids::{Fingerprint, MailboxId, MemberId, MsgId, SealKey, Secret32};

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

pub const MSGID_DOMAIN: &[u8] = b"rainshadow/v1/msgid";
pub const FINGERPRINT_DOMAIN: &[u8] = b"rainshadow/v1/fp";

/// A mailbox address plus the key that seals everything stored in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MailboxKeys {
    pub mailbox: MailboxId,
    pub seal: SealKey,
}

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

/// Per-epoch message mailbox of any MLS group (network, channel, query).
/// `epoch_secret` = MLS `export_secret(EXPORTER_LABEL, b"", 32)` in that epoch.
pub fn epoch_keys(epoch_secret: &[u8; 32]) -> MailboxKeys {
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

/// A network member's Welcome inbox (added to a channel or query), from the network secret.
pub fn welcome_keys(network_secret: &Secret32, member: &MemberId) -> MailboxKeys {
    pair(
        &static_prk(network_secret),
        INFO_MAILBOX_WELCOME,
        INFO_SEAL_WELCOME,
        member.as_bytes(),
    )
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

#[cfg(test)]
mod tests {
    use super::*;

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
            epoch_keys(&[7u8; 32]),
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
    fn msg_id_binds_inputs() {
        let m = MemberId([1u8; 16]);
        let a = msg_id(b"g", &m, b"x");
        assert_ne!(a, msg_id(b"h", &m, b"x"));
        assert_ne!(a, msg_id(b"g", &MemberId([2u8; 16]), b"x"));
        assert_ne!(a, msg_id(b"g", &m, b"y"));
        assert!(a.matches_prefix(&a.to_hex()[..6]));
    }
}
