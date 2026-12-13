//! Account recovery (SPEC.md §3.3): a key the person holds, shown once, that outranks
//! their devices.
//!
//! * The **recovery key** is 16 random bytes, shown once as 32 Crockford base32 characters
//!   in groups of four (with a 4-byte checksum) and never stored by any device.
//! * From it, [`AccountKey`] derives an X-Wing HPKE key pair. Devices keep only its
//!   **public** half; it is never published outside a person's own devices groups.
//! * Per network, a fresh Ed25519 [`NetworkKey`] is made, its secret sealed to the account
//!   public key, and the pair published as a [`RecoveryBinding`] in the network log. A
//!   device binds a new network without the recovery key; only someone typing the key can
//!   unseal the network key and sign a [`RecoveryAuth`]. Keys differ per network and the
//!   sealed secret reveals nothing about the account key, so networks stay unlinkable.

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use hpke_rs::{HpkeKeyPair, HpkePublicKey};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::ids::MemberId;
use crate::{ProtoError, Result};

pub const SEED_LEN: usize = 16;
const CHECK_LEN: usize = 4;
/// Characters in the written form, hyphens aside.
pub const KEY_TEXT_CHARS: usize = (SEED_LEN + CHECK_LEN) * 8 / 5;
/// The Ed25519 public key of a network's recovery key.
pub const NETWORK_KEY_LEN: usize = 32;
/// The sealed network secret: X-Wing encapsulation plus the AEAD of 32 bytes.
pub const SEALED_KEY_LEN: usize = crate::wake::ENC_LEN + NETWORK_KEY_LEN + 16;
/// The account public key (X-Wing).
pub const ACCOUNT_KEY_LEN: usize = crate::wake::PUBLIC_KEY_LEN;

const DOMAIN_CHECK: &[u8] = b"rainshadow/v3/recovery/check";
const DOMAIN_ACCOUNT: &[u8] = b"rainshadow/v3/recovery/account";
const DOMAIN_BINDING: &[u8] = b"rainshadow/v3/recovery/binding";
const DOMAIN_AUTH: &[u8] = b"rainshadow/v3/recovery/auth";
const SEAL_INFO: &[u8] = b"rainshadow/v3/recovery/seal";

/// Crockford base32: no I, L, O or U, so the written form survives handwriting.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// The 16-byte recovery key. Wiped on drop; never persisted.
#[derive(Clone, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub struct RecoverySeed([u8; SEED_LEN]);

impl std::fmt::Debug for RecoverySeed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RecoverySeed(..)")
    }
}

fn checksum(seed: &[u8; SEED_LEN]) -> [u8; CHECK_LEN] {
    let mut h = Sha256::new();
    h.update(DOMAIN_CHECK);
    h.update(seed);
    let d = h.finalize();
    let mut c = [0u8; CHECK_LEN];
    c.copy_from_slice(&d[..CHECK_LEN]);
    c
}

fn base32_encode(bytes: &[u8]) -> String {
    let mut out = String::new();
    let mut acc: u32 = 0;
    let mut bits = 0;
    for &b in bytes {
        acc = (acc << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ALPHABET[((acc >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(ALPHABET[((acc << (5 - bits)) & 31) as usize] as char);
    }
    out
}

fn base32_decode(s: &str, n: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(n);
    let mut acc: u32 = 0;
    let mut bits = 0;
    for c in s.bytes() {
        let v = ALPHABET.iter().position(|a| *a == c)? as u32;
        acc = (acc << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xff) as u8);
        }
    }
    (out.len() == n).then_some(out)
}

/// The written form, normalized: upper case, `I`/`L` → `1`, `O` → `0`, separators dropped.
fn normalize(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| match c.to_ascii_uppercase() {
            'I' | 'L' => '1',
            'O' => '0',
            c => c,
        })
        .collect()
}

impl RecoverySeed {
    pub fn random() -> Self {
        let mut b = [0u8; SEED_LEN];
        rand::rngs::OsRng.fill_bytes(&mut b);
        Self(b)
    }

    pub fn from_bytes(b: [u8; SEED_LEN]) -> Self {
        Self(b)
    }

    /// `XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX`: the seed and a checksum, Crockford base32.
    pub fn to_text(&self) -> String {
        let mut raw = Vec::with_capacity(SEED_LEN + CHECK_LEN);
        raw.extend_from_slice(&self.0);
        raw.extend_from_slice(&checksum(&self.0));
        let s = base32_encode(&raw);
        s.as_bytes()
            .chunks(4)
            .map(|c| std::str::from_utf8(c).unwrap())
            .collect::<Vec<_>>()
            .join("-")
    }

    /// Parse the written form (any case, hyphens and spaces optional, `O`/`I`/`L` forgiven).
    pub fn parse(text: &str) -> Result<Self> {
        let bad = |m: &str| ProtoError::Recovery(m.to_string());
        let s = normalize(text);
        if s.is_empty() {
            return Err(bad("the recovery key is empty"));
        }
        if s.len() != KEY_TEXT_CHARS {
            return Err(bad(&format!(
                "a recovery key is {KEY_TEXT_CHARS} characters in groups of four (this one has {})",
                s.len()
            )));
        }
        let raw = base32_decode(&s, SEED_LEN + CHECK_LEN).ok_or_else(|| bad("not a recovery key"))?;
        let mut seed = [0u8; SEED_LEN];
        seed.copy_from_slice(&raw[..SEED_LEN]);
        if checksum(&seed) != raw[SEED_LEN..] {
            return Err(bad("that recovery key has a typo in it (its checksum doesn't match)"));
        }
        Ok(Self(seed))
    }
}

/// The account recovery key pair (X-Wing), derived from the recovery key. Only its public
/// half ever leaves the moment the key was typed.
pub struct AccountKey {
    pair: HpkeKeyPair,
}

impl std::fmt::Debug for AccountKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AccountKey(..)")
    }
}

impl AccountKey {
    pub fn from_seed(seed: &RecoverySeed) -> Self {
        let hk = hkdf::Hkdf::<Sha256>::new(Some(DOMAIN_ACCOUNT), &seed.0);
        let mut ikm = zeroize::Zeroizing::new([0u8; 32]);
        hk.expand(b"xwing", ikm.as_mut()).expect("32 bytes is a valid HKDF length");
        let pair = crate::wake::hpke()
            .derive_key_pair(ikm.as_ref())
            .expect("X-Wing key derivation from a 32-byte seed cannot fail");
        Self { pair }
    }

    pub fn public_key(&self) -> Vec<u8> {
        self.pair.public_key().as_slice().to_vec()
    }
}

/// A network's recovery key (Ed25519). Made fresh per network, sealed to the account key
/// and then forgotten; recovered only by someone typing the recovery key.
pub struct NetworkKey(SigningKey);

impl std::fmt::Debug for NetworkKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NetworkKey(..)")
    }
}

impl NetworkKey {
    pub fn generate() -> Self {
        let mut b = zeroize::Zeroizing::new([0u8; 32]);
        rand::rngs::OsRng.fill_bytes(b.as_mut());
        Self(SigningKey::from_bytes(&b))
    }

    pub fn public(&self) -> [u8; NETWORK_KEY_LEN] {
        self.0.verifying_key().to_bytes()
    }

    /// Seal the secret to the account public key: what a [`RecoveryBinding`] carries.
    pub fn seal_to(&self, account_pk: &[u8]) -> Result<Vec<u8>> {
        if account_pk.len() != ACCOUNT_KEY_LEN {
            return Err(ProtoError::Length {
                expected: ACCOUNT_KEY_LEN,
                got: account_pk.len(),
            });
        }
        let (enc, ct) = crate::wake::hpke()
            .seal(
                &HpkePublicKey::new(account_pk.to_vec()),
                SEAL_INFO,
                &[],
                self.0.as_bytes(),
                None,
                None,
                None,
            )
            .map_err(|_| ProtoError::Seal)?;
        let mut out = enc;
        out.extend_from_slice(&ct);
        Ok(out)
    }

    /// Unseal a binding's network key with the account key; the result must match the
    /// binding's public key, or the binding wasn't made for this account.
    pub fn unseal(account: &AccountKey, binding: &RecoveryBinding) -> Result<Self> {
        let bad = || ProtoError::Recovery("this recovery key doesn't belong to that identity".into());
        if binding.sealed_key.len() <= crate::wake::ENC_LEN {
            return Err(bad());
        }
        let (enc, ct) = binding.sealed_key.split_at(crate::wake::ENC_LEN);
        let pt = crate::wake::hpke()
            .open(enc, account.pair.private_key(), SEAL_INFO, &[], ct, None, None, None)
            .map_err(|_| bad())?;
        let pt = zeroize::Zeroizing::new(pt);
        let bytes: [u8; 32] = pt.as_slice().try_into().map_err(|_| bad())?;
        let key = Self(SigningKey::from_bytes(&bytes));
        if key.public() != binding.public_key {
            return Err(bad());
        }
        Ok(key)
    }

    /// A fresh binding for `member`, sealed to `account_pk`; `prev` signs it as the
    /// replacement of the current binding (none for a member's first).
    pub fn bind(
        &self,
        member: &MemberId,
        account_pk: &[u8],
        gating: bool,
        prev: Option<&NetworkKey>,
    ) -> Result<RecoveryBinding> {
        let mut b = RecoveryBinding {
            public_key: self.public(),
            sealed_key: self.seal_to(account_pk)?,
            gating,
            prev_sig: None,
        };
        if let Some(p) = prev {
            b.prev_sig = Some(p.0.sign(&b.signed_bytes(member)).to_bytes().to_vec());
        }
        Ok(b)
    }

    /// Re-sign the current binding with another gating setting (same keys).
    pub fn regate(&self, member: &MemberId, current: &RecoveryBinding, gating: bool) -> RecoveryBinding {
        let mut b = RecoveryBinding {
            public_key: current.public_key,
            sealed_key: current.sealed_key.clone(),
            gating,
            prev_sig: None,
        };
        b.prev_sig = Some(self.0.sign(&b.signed_bytes(member)).to_bytes().to_vec());
        b
    }

    /// Sign a replacement account public key for my other devices (`RecoveryAccount.proof`).
    pub fn sign_account(&self, account_pk: &[u8]) -> Vec<u8> {
        let mut v = DOMAIN_ACCOUNT.to_vec();
        v.extend_from_slice(account_pk);
        self.0.sign(&v).to_bytes().to_vec()
    }

    pub fn authorize(&self, member: MemberId, action: RecoveryAction) -> RecoveryAuth {
        let mut nonce = [0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut nonce);
        let mut a = RecoveryAuth {
            member,
            action,
            nonce,
            signature: vec![],
        };
        a.signature = self.0.sign(&a.signed_bytes()).to_bytes().to_vec();
        a
    }
}

/// Check a `RecoveryAccount.proof`: `network_pk` (the member's current binding on the
/// network the message came through) signed `account_pk`.
pub fn verify_account(network_pk: &[u8; NETWORK_KEY_LEN], account_pk: &[u8], proof: &[u8]) -> bool {
    let mut v = DOMAIN_ACCOUNT.to_vec();
    v.extend_from_slice(account_pk);
    verify(network_pk, &v, proof)
}

fn verify(pk: &[u8; NETWORK_KEY_LEN], msg: &[u8], sig: &[u8]) -> bool {
    let Ok(vk) = VerifyingKey::from_bytes(pk) else { return false };
    let Ok(sig) = Signature::from_slice(sig) else { return false };
    vk.verify(msg, &sig).is_ok()
}

/// A member's recovery key on one network, as published in the network log (SPEC §3.3).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryBinding {
    /// The network recovery key (Ed25519) that signs this member's [`RecoveryAuth`]s.
    pub public_key: [u8; NETWORK_KEY_LEN],
    /// Its secret, sealed to the member's account key: what lets the recovery key, typed
    /// on any device, sign for this network.
    pub sealed_key: Vec<u8>,
    /// Removing one of this member's devices needs a [`RecoveryAuth`].
    pub gating: bool,
    /// Replacing or changing a binding: the *previous* network key's signature over this
    /// one. A member's first binding has none (its sender being one of the member's
    /// leaves is what authorizes it).
    pub prev_sig: Option<Vec<u8>>,
}

impl RecoveryBinding {
    pub fn well_formed(&self) -> bool {
        self.sealed_key.len() == SEALED_KEY_LEN
            && self.prev_sig.as_ref().is_none_or(|s| s.len() == 64)
            && VerifyingKey::from_bytes(&self.public_key).is_ok()
    }

    fn signed_bytes(&self, member: &MemberId) -> Vec<u8> {
        let mut v = Vec::with_capacity(DOMAIN_BINDING.len() + 16 + 32 + self.sealed_key.len() + 1);
        v.extend_from_slice(DOMAIN_BINDING);
        v.extend_from_slice(&member.0);
        v.extend_from_slice(&self.public_key);
        v.extend_from_slice(&self.sealed_key);
        v.push(self.gating as u8);
        v
    }

    /// Does `prev` (the member's current binding) authorize this one as its replacement?
    pub fn replaces(&self, member: &MemberId, prev: &RecoveryBinding) -> bool {
        self.prev_sig
            .as_ref()
            .is_some_and(|s| verify(&prev.public_key, &self.signed_bytes(member), s))
    }
}

/// What a [`RecoveryAuth`] permits (SPEC §8.4a).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecoveryAction {
    /// Admit a leaf with this signature key under the member's ID, remove every other leaf
    /// of theirs in the same commit, and turn gating on. Any member may commit it.
    Rejoin { key: Vec<u8> },
    /// Remove these leaves (signature keys) of the member's. Lets one of their devices
    /// remove another while gating is on.
    Unlink { keys: Vec<Vec<u8>> },
}

/// A permission signed by a member's network recovery key, sent in the network group
/// right before the commit it authorizes (by anyone: the signature is what counts).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryAuth {
    pub member: MemberId,
    pub action: RecoveryAction,
    pub nonce: [u8; 16],
    pub signature: Vec<u8>,
}

impl RecoveryAuth {
    fn signed_bytes(&self) -> Vec<u8> {
        let mut v = DOMAIN_AUTH.to_vec();
        v.extend_from_slice(&self.member.0);
        v.extend_from_slice(&self.nonce);
        v.extend(postcard::to_stdvec(&self.action).expect("RecoveryAction encoding is infallible"));
        v
    }

    pub fn verify(&self, pk: &[u8; NETWORK_KEY_LEN]) -> bool {
        let keys_ok = match &self.action {
            RecoveryAction::Rejoin { key } => !key.is_empty() && key.len() <= 64,
            RecoveryAction::Unlink { keys } => {
                !keys.is_empty() && keys.len() <= 16 && keys.iter().all(|k| !k.is_empty() && k.len() <= 64)
            }
        };
        keys_ok && verify(pk, &self.signed_bytes(), &self.signature)
    }

    /// Does this permit removing a leaf with signature key `key`?
    pub fn unlinks(&self, key: &[u8]) -> bool {
        matches!(&self.action, RecoveryAction::Unlink { keys } if keys.iter().any(|k| k == key))
    }

    /// Does this permit a rejoin with signature key `key`?
    pub fn rejoins(&self, key: &[u8]) -> bool {
        matches!(&self.action, RecoveryAction::Rejoin { key: k } if k == key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_text_roundtrips_and_forgives() {
        let s = RecoverySeed::random();
        let t = s.to_text();
        assert_eq!(t.len(), KEY_TEXT_CHARS + 7, "{t}");
        assert_eq!(t.split('-').count(), 8);
        assert_eq!(RecoverySeed::parse(&t).unwrap(), s);
        let lower = t.to_lowercase().replace('-', " ");
        assert_eq!(RecoverySeed::parse(&lower).unwrap(), s);
        // O for 0, I/L for 1: still the same key.
        let sloppy = t.replace('0', "O").replace('1', "l");
        assert_eq!(RecoverySeed::parse(&sloppy).unwrap(), s);
    }

    #[test]
    fn key_text_rejects_typos() {
        let s = RecoverySeed::random();
        let t = s.to_text();
        let mut chars: Vec<char> = t.chars().collect();
        let i = chars.iter().position(|c| *c != '-').unwrap();
        chars[i] = if chars[i] == 'A' { 'B' } else { 'A' };
        let typo: String = chars.into_iter().collect();
        assert!(RecoverySeed::parse(&typo).is_err());
        assert!(RecoverySeed::parse("").is_err());
        assert!(RecoverySeed::parse("ABCD-EFGH").is_err());
        assert!(RecoverySeed::parse("not a key at all").is_err());
    }

    #[test]
    fn account_key_is_deterministic_and_seals_network_keys() {
        let s = RecoverySeed::random();
        let a1 = AccountKey::from_seed(&s);
        let a2 = AccountKey::from_seed(&RecoverySeed::parse(&s.to_text()).unwrap());
        assert_eq!(a1.public_key(), a2.public_key());
        assert_eq!(a1.public_key().len(), ACCOUNT_KEY_LEN);
        let m = MemberId::random();
        let nk = NetworkKey::generate();
        let b = nk.bind(&m, &a1.public_key(), true, None).unwrap();
        assert!(b.well_formed());
        assert_eq!(b.sealed_key.len(), SEALED_KEY_LEN);
        let back = NetworkKey::unseal(&a2, &b).unwrap();
        assert_eq!(back.public(), nk.public());
        // Another account's key opens nothing.
        let other = AccountKey::from_seed(&RecoverySeed::random());
        assert!(NetworkKey::unseal(&other, &b).is_err());
    }

    #[test]
    fn auths_verify_against_the_binding_key_only() {
        let m = MemberId::random();
        let nk = NetworkKey::generate();
        let a = nk.authorize(m, RecoveryAction::Unlink { keys: vec![vec![7; 32]] });
        assert!(a.verify(&nk.public()));
        assert!(a.unlinks(&[7; 32]));
        assert!(!a.unlinks(&[8; 32]));
        assert!(!a.rejoins(&[7; 32]));
        assert!(!a.verify(&NetworkKey::generate().public()));
        let mut tampered = a.clone();
        tampered.action = RecoveryAction::Unlink { keys: vec![vec![8; 32]] };
        assert!(!tampered.verify(&nk.public()));
        let mut other_member = a.clone();
        other_member.member = MemberId::random();
        assert!(!other_member.verify(&nk.public()));
        let r = nk.authorize(m, RecoveryAction::Rejoin { key: vec![1; 32] });
        assert!(r.verify(&nk.public()) && r.rejoins(&[1; 32]));
        let empty = nk.authorize(m, RecoveryAction::Unlink { keys: vec![] });
        assert!(!empty.verify(&nk.public()), "an empty unlink permits nothing");
    }

    #[test]
    fn a_binding_is_replaced_only_by_the_previous_key() {
        let m = MemberId::random();
        let acct = AccountKey::from_seed(&RecoverySeed::random());
        let k1 = NetworkKey::generate();
        let b1 = k1.bind(&m, &acct.public_key(), true, None).unwrap();
        let k2 = NetworkKey::generate();
        let b2 = k2.bind(&m, &acct.public_key(), false, Some(&k1)).unwrap();
        assert!(b2.replaces(&m, &b1));
        assert!(!b2.replaces(&MemberId::random(), &b1));
        let forged = k2.bind(&m, &acct.public_key(), false, Some(&k2)).unwrap();
        assert!(!forged.replaces(&m, &b1));
        let unsigned = k2.bind(&m, &acct.public_key(), false, None).unwrap();
        assert!(!unsigned.replaces(&m, &b1));
        let off = k1.regate(&m, &b1, false);
        assert!(off.replaces(&m, &b1) && !off.gating);
    }
}
