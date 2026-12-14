//! Server-verifiable epoch mailboxes (SPEC §4, §6.2).
//!
//! Every epoch of every group has two Ed25519 keys, derived from the epoch secret `E`
//! (the MLS exporter, [`crate::kdf::EXPORTER_LABEL`]):
//!
//! * the **member key**, which only members of that epoch can derive;
//! * the **join key**, which an open channel also publishes in its join slot, so every
//!   network member can post an external commit (SPEC §8.1).
//!
//! The epoch mailbox's inner ID is a hash of both public keys, so it is bound to them: the
//! server checks that an append to it is signed by one of them, without learning anything
//! about groups or epochs. Members sign everything they post with the member key; external
//! joiners sign with the join key. Anyone holding the network key but neither epoch key
//! (an ex-member, a squatted key, a network member outside the group) can't write there.
//!
//! Ed25519 is not post-quantum; a quantum attacker could forge appends, never read them
//! (issue #34 tracks PQ signatures).

use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};
use hkdf::Hkdf;
use sha2::{Digest, Sha256};

use crate::api::{EpochSignature, Signer};
use crate::b64::B64;
use crate::ids::{MailboxId, SealKey, Secret32};
use crate::kdf::{INFO_SEAL_MSG, MailboxKeys};

/// HKDF-Expand info (PRK = `E`) for the member key's seed.
pub const INFO_SIGN_MEMBER: &[u8] = b"rainshadow/v4/sign/member";
/// HKDF-Expand info (PRK = `E`) for the join key's seed.
pub const INFO_SIGN_JOIN: &[u8] = b"rainshadow/v4/sign/join";
/// Inner ID = SHA-256(MAILBOX_DOMAIN || member public key || join public key).
pub const MAILBOX_DOMAIN: &[u8] = b"rainshadow/v4/mailbox/epoch";
/// What an append signature covers: APPEND_DOMAIN || inner ID || payload.
pub const APPEND_DOMAIN: &[u8] = b"rainshadow/v4/append";

/// Everything one epoch's mailbox needs, derived from its epoch secret.
#[derive(Clone)]
pub struct EpochKeys {
    /// Inner mailbox ID and seal key.
    pub keys: MailboxKeys,
    /// Seed of the member key (members only).
    pub member: Secret32,
    /// Seed of the join key (published in an open channel's join slot).
    pub join: Secret32,
}

impl EpochKeys {
    /// From `E` = MLS `export_secret(EXPORTER_LABEL, b"", 32)` in that epoch.
    pub fn derive(epoch_secret: &[u8; 32]) -> Self {
        let prk = Hkdf::<Sha256>::from_prk(epoch_secret).expect("32-byte PRK is valid");
        let expand = |info: &[u8]| {
            let mut out = [0u8; 32];
            prk.expand(info, &mut out)
                .expect("32 bytes is a valid HKDF-SHA256 output length");
            out
        };
        let member = Secret32(expand(INFO_SIGN_MEMBER));
        let join = Secret32(expand(INFO_SIGN_JOIN));
        let seal = SealKey(expand(INFO_SEAL_MSG));
        let mailbox = mailbox_id(&public_key(&member), &public_key(&join));
        Self {
            keys: MailboxKeys { mailbox, seal },
            member,
            join,
        }
    }

    pub fn member_pub(&self) -> [u8; 32] {
        public_key(&self.member)
    }

    pub fn join_pub(&self) -> [u8; 32] {
        public_key(&self.join)
    }
}

/// What one writer needs to append to an epoch mailbox: the seed of its key, which key
/// that is, and both public keys (which name the mailbox).
#[derive(Clone)]
pub struct EpochWriter {
    pub seed: Secret32,
    pub by: Signer,
    pub member_pub: [u8; 32],
    pub join_pub: [u8; 32],
}

impl EpochWriter {
    /// A member of the epoch.
    pub fn member(k: &EpochKeys) -> Self {
        Self {
            seed: k.member.clone(),
            by: Signer::Member,
            member_pub: k.member_pub(),
            join_pub: k.join_pub(),
        }
    }

    /// An external joiner, from an open channel's join slot.
    pub fn joiner(member_pub: [u8; 32], join_seed: Secret32) -> Self {
        Self {
            join_pub: public_key(&join_seed),
            seed: join_seed,
            by: Signer::Join,
            member_pub,
        }
    }

    /// The inner ID of the mailbox this writer appends to.
    pub fn mailbox(&self) -> MailboxId {
        mailbox_id(&self.member_pub, &self.join_pub)
    }

    /// The signature for appending `payload`.
    pub fn sign(&self, payload: &[u8]) -> EpochSignature {
        sign(&self.seed, &self.member_pub, &self.join_pub, self.by, payload)
    }
}

/// The Ed25519 public key of a seed.
pub fn public_key(seed: &Secret32) -> [u8; 32] {
    SigningKey::from_bytes(seed.as_bytes()).verifying_key().to_bytes()
}

/// The inner ID of the epoch mailbox with these two public keys.
pub fn mailbox_id(member_pub: &[u8; 32], join_pub: &[u8; 32]) -> MailboxId {
    let mut h = Sha256::new();
    h.update(MAILBOX_DOMAIN);
    h.update(member_pub);
    h.update(join_pub);
    MailboxId(h.finalize().into())
}

fn message(inner: &MailboxId, payload: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(APPEND_DOMAIN.len() + 32 + payload.len());
    m.extend_from_slice(APPEND_DOMAIN);
    m.extend_from_slice(inner.as_bytes());
    m.extend_from_slice(payload);
    m
}

/// Signs an append of `payload` to the mailbox of (`member_pub`, `join_pub`) with `seed`,
/// which must be the seed of the key `by` names.
pub fn sign(
    seed: &Secret32,
    member_pub: &[u8; 32],
    join_pub: &[u8; 32],
    by: Signer,
    payload: &[u8],
) -> EpochSignature {
    let inner = mailbox_id(member_pub, join_pub);
    let sig = SigningKey::from_bytes(seed.as_bytes()).sign(&message(&inner, payload));
    EpochSignature {
        member: B64(member_pub.to_vec()),
        join: B64(join_pub.to_vec()),
        by,
        sig: B64(sig.to_bytes().to_vec()),
    }
}

/// The inner mailbox ID an append signature is good for, or `None` if it is malformed or
/// doesn't verify against the key it names.
pub fn verify(s: &EpochSignature, payload: &[u8]) -> Option<MailboxId> {
    let member: [u8; 32] = s.member.0.as_slice().try_into().ok()?;
    let join: [u8; 32] = s.join.0.as_slice().try_into().ok()?;
    let sig: [u8; 64] = s.sig.0.as_slice().try_into().ok()?;
    let key = match s.by {
        Signer::Member => member,
        Signer::Join => join,
    };
    let inner = mailbox_id(&member, &join);
    VerifyingKey::from_bytes(&key)
        .ok()?
        .verify_strict(&message(&inner, payload), &Signature::from_bytes(&sig))
        .ok()?;
    Some(inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_verify_only_with_the_epoch_keys() {
        let k = EpochKeys::derive(&[9; 32]);
        let (m, j) = (k.member_pub(), k.join_pub());
        assert_eq!(k.keys.mailbox, mailbox_id(&m, &j));
        // Only the ID moved: the seal key is the one earlier releases derived.
        assert_eq!(k.keys.seal, crate::kdf::legacy_epoch_keys(&[9; 32]).seal);

        let s = sign(&k.member, &m, &j, Signer::Member, b"payload");
        assert_eq!(verify(&s, b"payload"), Some(k.keys.mailbox));
        assert_eq!(verify(&s, b"other payload"), None);
        // The join key signs as the join key only.
        let sj = sign(&k.join, &m, &j, Signer::Join, b"payload");
        assert_eq!(verify(&sj, b"payload"), Some(k.keys.mailbox));
        let lie = EpochSignature { by: Signer::Member, ..sj.clone() };
        assert_eq!(verify(&lie, b"payload"), None);
        // A key from another epoch names another mailbox, and can't sign for this one.
        let other = EpochKeys::derive(&[8; 32]);
        let forged = sign(&other.member, &m, &j, Signer::Member, b"payload");
        assert_eq!(verify(&forged, b"payload"), None);
        assert_ne!(other.keys.mailbox, k.keys.mailbox);
        assert_ne!(k.member_pub(), k.join_pub());
        // A joiner holds the join seed and the public member key: same mailbox.
        let w = EpochWriter::joiner(m, k.join.clone());
        assert_eq!(w.mailbox(), k.keys.mailbox);
        assert_eq!(verify(&w.sign(b"x"), b"x"), Some(k.keys.mailbox));
        assert_eq!(EpochWriter::member(&k).mailbox(), k.keys.mailbox);
    }
}
