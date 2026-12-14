//! Owner-bound KeyPackage stores (SPEC §4, §6.2, issue #4).
//!
//! Each device has one store per network generation. Its inner ID is a hash of the device's
//! signature key in the network (its leaf's key, which every member knows) and a tag derived
//! from the network secret:
//!
//! `id = SHA-256(STORE_DOMAIN || device key (32) || tag (32))`, where the tag is the store
//! ID that releases before owner-bound stores used (`kdf::kp_device_keys`).
//!
//! So the server can check, without learning anything else, that:
//!
//! * only the device itself deposits (each deposit is signed with that key), so no other
//!   member can fill the store with junk;
//! * only the device reads its count (also signed);
//! * only holders of the network secret claim: deposits register the hash of a claim token
//!   derived from it ([`crate::kdf::kp_claim_token`]).
//!
//! A store also holds one **last-resort** KeyPackage (RFC 9420 §17.4): a claim on an empty
//! store returns it and leaves it there, so emptying a store no longer stops anyone from
//! adding the device to a group.

use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};

use crate::api::{KpCountRequest, KpDepositRequest, KpOwner};
use crate::b64::B64;
use crate::ids::{MailboxId, MemberId, Secret32};
use crate::kdf::{self, MailboxKeys};

/// Inner ID = SHA-256(STORE_DOMAIN || device key || tag).
pub const STORE_DOMAIN: &[u8] = b"rainshadow/v5/mailbox/kp";
/// A deposit signature covers DEPOSIT_DOMAIN || inner ID || claim hash || u32be(count) ||
/// SHA-256 of each KeyPackage || 0 (no last resort) or 1 || SHA-256 of the last resort.
pub const DEPOSIT_DOMAIN: &[u8] = b"rainshadow/v5/kp-deposit";
/// A count signature covers COUNT_DOMAIN || inner ID.
pub const COUNT_DOMAIN: &[u8] = b"rainshadow/v5/kp-count";
/// HKDF-Expand info (PRK = static PRK of the network secret), followed by the inner ID,
/// for the claim token.
pub const INFO_CLAIM: &[u8] = b"rainshadow/v5/kp-claim";
/// What the server stores of a claim token: SHA-256(CLAIM_HASH_DOMAIN || token).
pub const CLAIM_HASH_DOMAIN: &[u8] = b"rainshadow/v5/claim-hash/kp";

/// Everything one device's store needs.
#[derive(Clone)]
pub struct Store {
    /// Inner ID and seal key.
    pub keys: MailboxKeys,
    /// The device's Ed25519 signature key in the network.
    pub owner: [u8; 32],
    pub tag: [u8; 32],
    /// Sent with every claim.
    pub claim: Secret32,
}

impl Store {
    /// The store of `member`'s device with signature key `device_key`, in the generation
    /// with `network_secret`. `None` if the key isn't an Ed25519 key.
    pub fn derive(network_secret: &Secret32, member: &MemberId, device_key: &[u8]) -> Option<Self> {
        let owner: [u8; 32] = device_key.try_into().ok()?;
        let old = kdf::kp_device_keys(network_secret, member, device_key);
        let tag = old.mailbox.0;
        let id = store_id(&owner, &tag);
        Some(Self {
            claim: kdf::kp_claim_token(network_secret, &id),
            keys: MailboxKeys { mailbox: id, seal: old.seal.clone() },
            owner,
            tag,
        })
    }

    pub fn claim_hash(&self) -> [u8; 32] {
        claim_hash(&self.claim)
    }

    /// What the owner signs to deposit.
    pub fn deposit_message(&self, payloads: &[Vec<u8>], last_resort: Option<&[u8]>) -> Vec<u8> {
        deposit_message(&self.keys.mailbox, &self.claim_hash(), payloads, last_resort)
    }

    /// What the owner signs to read the count.
    pub fn count_message(&self) -> Vec<u8> {
        count_message(&self.keys.mailbox)
    }

    /// A deposit request, with `sig` the owner's signature over [`Store::deposit_message`].
    pub fn deposit_request(&self, payloads: Vec<Vec<u8>>, last_resort: Option<Vec<u8>>, sig: Vec<u8>) -> KpDepositRequest {
        KpDepositRequest {
            payloads: payloads.into_iter().map(B64).collect(),
            last_resort: last_resort.map(B64),
            claim_hash: B64(self.claim_hash().to_vec()),
            owner: self.owner(sig),
        }
    }

    /// A count request, with `sig` the owner's signature over [`Store::count_message`].
    pub fn count_request(&self, sig: Vec<u8>) -> KpCountRequest {
        KpCountRequest { owner: self.owner(sig) }
    }

    fn owner(&self, sig: Vec<u8>) -> KpOwner {
        KpOwner {
            key: B64(self.owner.to_vec()),
            tag: B64(self.tag.to_vec()),
            sig: B64(sig),
        }
    }
}

/// The inner ID of the store owned by `owner` with `tag`.
pub fn store_id(owner: &[u8; 32], tag: &[u8; 32]) -> MailboxId {
    let mut h = Sha256::new();
    h.update(STORE_DOMAIN);
    h.update(owner);
    h.update(tag);
    MailboxId(h.finalize().into())
}

pub fn claim_hash(token: &Secret32) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(CLAIM_HASH_DOMAIN);
    h.update(token.as_bytes());
    h.finalize().into()
}

pub fn deposit_message(id: &MailboxId, claim_hash: &[u8; 32], payloads: &[Vec<u8>], last_resort: Option<&[u8]>) -> Vec<u8> {
    let mut m = Vec::with_capacity(DEPOSIT_DOMAIN.len() + 32 * (payloads.len() + 4) + 5);
    m.extend_from_slice(DEPOSIT_DOMAIN);
    m.extend_from_slice(id.as_bytes());
    m.extend_from_slice(claim_hash);
    m.extend_from_slice(&(payloads.len() as u32).to_be_bytes());
    for p in payloads {
        m.extend_from_slice(&Sha256::digest(p));
    }
    match last_resort {
        None => m.push(0),
        Some(p) => {
            m.push(1);
            m.extend_from_slice(&Sha256::digest(p));
        }
    }
    m
}

pub fn count_message(id: &MailboxId) -> Vec<u8> {
    let mut m = COUNT_DOMAIN.to_vec();
    m.extend_from_slice(id.as_bytes());
    m
}

/// Signs `message` with an Ed25519 seed (tests and tools; clients sign with their MLS key).
pub fn sign(seed: &[u8; 32], message: &[u8]) -> Vec<u8> {
    SigningKey::from_bytes(seed).sign(message).to_bytes().to_vec()
}

/// The Ed25519 public key of a seed.
pub fn public_key(seed: &[u8; 32]) -> [u8; 32] {
    SigningKey::from_bytes(seed).verifying_key().to_bytes()
}

/// The inner ID `owner` names, if its signature over `message(id)` verifies.
fn verify_owner(owner: &KpOwner, message: impl FnOnce(&MailboxId) -> Vec<u8>) -> Option<MailboxId> {
    let key: [u8; 32] = owner.key.0.as_slice().try_into().ok()?;
    let tag: [u8; 32] = owner.tag.0.as_slice().try_into().ok()?;
    let sig: [u8; 64] = owner.sig.0.as_slice().try_into().ok()?;
    let id = store_id(&key, &tag);
    VerifyingKey::from_bytes(&key)
        .ok()?
        .verify_strict(&message(&id), &Signature::from_bytes(&sig))
        .ok()?;
    Some(id)
}

/// The inner ID a deposit is good for, or `None` if it is malformed or its signature doesn't
/// verify. The server also checks that it is the ID the request names.
pub fn verify_deposit(r: &KpDepositRequest) -> Option<MailboxId> {
    let claim: [u8; 32] = r.claim_hash.0.as_slice().try_into().ok()?;
    let payloads: Vec<Vec<u8>> = r.payloads.iter().map(|p| p.0.clone()).collect();
    verify_owner(&r.owner, |id| {
        deposit_message(id, &claim, &payloads, r.last_resort.as_ref().map(|p| p.0.as_slice()))
    })
}

/// The inner ID a count request is good for.
pub fn verify_count(r: &KpCountRequest) -> Option<MailboxId> {
    verify_owner(&r.owner, count_message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device() -> ([u8; 32], Vec<u8>) {
        let seed = [5u8; 32];
        (seed, public_key(&seed).to_vec())
    }

    #[test]
    fn only_the_owner_signs_for_its_store() {
        let (seed, key) = device();
        let ns = Secret32([7; 32]);
        let m = MemberId([1; 16]);
        let s = Store::derive(&ns, &m, &key).unwrap();
        let kps = vec![b"kp1".to_vec(), b"kp2".to_vec()];
        let sig = sign(&seed, &s.deposit_message(&kps, Some(b"lr")));
        let req = s.deposit_request(kps.clone(), Some(b"lr".to_vec()), sig);
        assert_eq!(verify_deposit(&req), Some(s.keys.mailbox));
        // Changing what is deposited breaks the signature.
        let mut other = req.clone();
        other.payloads[1] = B64(b"junk".to_vec());
        assert_eq!(verify_deposit(&other), None);
        let mut other = req.clone();
        other.last_resort = None;
        assert_eq!(verify_deposit(&other), None);
        let mut other = req.clone();
        other.claim_hash = B64(vec![0; 32]);
        assert_eq!(verify_deposit(&other), None);
        // Another key can sign, but only for its own store.
        let sig = sign(&[6; 32], &s.deposit_message(&kps, None));
        assert_eq!(verify_deposit(&s.deposit_request(kps.clone(), None, sig)), None);

        let sig = sign(&seed, &s.count_message());
        assert_eq!(verify_count(&s.count_request(sig)), Some(s.keys.mailbox));
        let sig = sign(&seed, &s.deposit_message(&[], None));
        assert_eq!(verify_count(&s.count_request(sig)), None, "a deposit signature isn't a count one");
    }

    #[test]
    fn stores_move_with_the_generation() {
        let (_, key) = device();
        let m = MemberId([1; 16]);
        let a = Store::derive(&Secret32([7; 32]), &m, &key).unwrap();
        let b = Store::derive(&Secret32([8; 32]), &m, &key).unwrap();
        assert_ne!(a.keys.mailbox, b.keys.mailbox);
        assert_ne!(a.claim, b.claim);
        assert_ne!(a.keys.mailbox, kdf::kp_device_keys(&Secret32([7; 32]), &m, &key).mailbox);
        assert!(Store::derive(&Secret32([7; 32]), &m, b"short").is_none());
    }
}
