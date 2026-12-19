//! Webhooks (SPEC §8.12): payloads from outside, sealed to a channel's current epoch before
//! the server sees them, appended by the server into that epoch's mailbox.
//!
//! The pieces, all derived from things the channel already has:
//!
//! * **Hook KEM key**: every epoch of a channel has an X-Wing key pair whose seed is
//!   HKDF-Expand(`E`, [`INFO_HOOK_KEM`]), next to the member and join keys (SPEC §4). Every
//!   member of the epoch derives it; the server and the sealer see only the public half.
//! * **Pointer**: where a hook delivers now ([`HookPointer`]): the epoch mailbox (by its two
//!   public keys, so the server derives the inner ID and checks the signature the same way
//!   it checks appends), that epoch's hook public key, and a counter that must strictly
//!   increase. Signed twice: by the epoch **member key**, for the server (a member of that
//!   epoch set it), and by the hook's **delegated key**, for the sealer (the channel's hook
//!   key chain set it). The server can't judge the chain's legitimacy, only that it extends
//!   the one it stored; the sealer can't judge the member key, since a malicious server can
//!   mint a mailbox of its own, so each audience checks the signature meant for it.
//! * **Chain**: a hook's **root key** is made by its creator and never leaves that device;
//!   its public half is in the hook URL, and the hook ID is its hash ([`hook_id`]), so a URL
//!   commits to the root. The root certifies a **delegated key**, shared with the channel in
//!   the [`HookAnnounce`] app message, so any committer can re-point. After a removal the
//!   delegated key is replaced by a new one certified by the old ([`HookCert`]); a sealer
//!   that remembers the newest key it saw rejects a chain that forks below it.
//! * **Envelope**: a hook entry in an epoch mailbox is `0x02 ‖ hook_id (16) ‖ pk_hash (32) ‖
//!   HPKE(enc ‖ ct)` ([`seal_hook`]). The version byte tells a client to open it with the
//!   epoch's hook key instead of the seal key; a client from before webhooks skips it as an
//!   envelope version it doesn't know. `pk_hash` names the hook public key it was sealed
//!   to, so the server refuses a blob sealed to a key its pointer has moved past (the sealer
//!   refetches), and members check it is this epoch's.
//! * **Attestation**: the sealer signs the plaintext, and the key it sealed to, with a key
//!   whose seed is in the hook URL and in the channel but never shown to the server
//!   ([`HookLink::attest`]). Members see whether a payload came through a holder of the URL,
//!   and to which key it was sealed: a server that intercepted and re-sealed is caught.
//!
//! What the server stores and learns is in SPEC §13.

use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::b64::B64;
use crate::ids::{MailboxId, Secret32};
use crate::seal::{BUCKETS, SEAL_AAD_DOMAIN, padded_len};
use crate::wake::{ENC_LEN, KeyPair, PUBLIC_KEY_LEN};
use crate::{ProtoError, Result};

/// HKDF-Expand info (PRK = `E`) for the epoch's hook KEM seed.
pub const INFO_HOOK_KEM: &[u8] = b"rainshadow/v1/hook-kem";
/// Hook ID = SHA-256(HOOK_ID_DOMAIN ‖ root public key)[..16].
pub const HOOK_ID_DOMAIN: &[u8] = b"rainshadow/v1/hook-id\0";
/// Hash of a hook public key, as the envelope header and the pointer name it.
pub const HOOK_PK_DOMAIN: &[u8] = b"rainshadow/v1/hook-pk\0";
/// What a certificate's signer signs: domain ‖ hook_id ‖ u32be(seq) ‖ key.
pub const HOOK_CERT_DOMAIN: &[u8] = b"rainshadow/v1/hook-cert\0";
/// What the member key signs on a pointer: domain ‖ postcard([`HookPointer`]).
pub const HOOK_MEMBER_SIG_DOMAIN: &[u8] = b"rainshadow/v1/hook-member-sig\0";
/// What the delegated key signs on a pointer: domain ‖ postcard([`HookPublic`]).
pub const HOOK_CHAIN_SIG_DOMAIN: &[u8] = b"rainshadow/v1/hook-chain-sig\0";
/// What the member key signs to delete a hook: domain ‖ hook_id ‖ u64be(counter).
pub const HOOK_DELETE_DOMAIN: &[u8] = b"rainshadow/v1/hook-delete\0";
/// What the attestation key signs: domain ‖ hook_id ‖ pk_hash ‖ postcard([`HookBody`]).
pub const HOOK_ATTEST_DOMAIN: &[u8] = b"rainshadow/v1/hook-attest\0";
/// HPKE info for hook envelopes.
pub const HOOK_SEAL_INFO: &[u8] = b"rainshadow/v1/hook-seal";

/// The envelope version byte of a hook entry (`crate::seal` writes 1).
pub const HOOK_ENVELOPE_VERSION: u8 = 2;
pub const HOOK_ID_LEN: usize = 16;
pub type HookId = [u8; HOOK_ID_LEN];
/// Clear header: version ‖ hook_id ‖ pk_hash.
pub const HOOK_HEADER_LEN: usize = 1 + HOOK_ID_LEN + 32;
/// Longest webhook body a sealer accepts and a member renders.
pub const MAX_HOOK_BODY: usize = 64 * 1024;
pub const MAX_HOOK_HEADERS: usize = 16;
pub const MAX_HOOK_HEADER_NAME: usize = 64;
pub const MAX_HOOK_HEADER_VALUE: usize = 1024;
pub const MAX_HOOK_CONTENT_TYPE: usize = 128;
/// Padded plaintext cap: the biggest body plus headers fits two buckets of the largest size.
pub const MAX_HOOK_PLAINTEXT: usize = 2 * BUCKETS[BUCKETS.len() - 1];
/// Longest sealed hook entry a server stores.
pub const MAX_HOOK_SEALED: usize = HOOK_HEADER_LEN + ENC_LEN + MAX_HOOK_PLAINTEXT + 16;
/// Rotations a hook may go through before its creator must make a new one.
pub const MAX_HOOK_CERTS: usize = 64;
pub const MAX_HOOK_NAME_LEN: usize = 32;
/// Sealed hook entries a server takes per hook per minute.
pub const HOOK_SUBMITS_PER_MINUTE: u64 = 60;
const SIG_LEN: usize = 64;

// ---------------------------------------------------------------------------------------
// keys
// ---------------------------------------------------------------------------------------

/// The ID of the hook whose root public key is `root`.
pub fn hook_id(root: &[u8; 32]) -> HookId {
    let mut h = Sha256::new();
    h.update(HOOK_ID_DOMAIN);
    h.update(root);
    h.finalize()[..HOOK_ID_LEN].try_into().expect("16 of 32")
}

/// The seed of an epoch's hook KEM key pair, from `E` = MLS `export_secret(EXPORTER_LABEL)`.
pub fn epoch_hook_seed(epoch_secret: &[u8; 32]) -> Secret32 {
    let prk = Hkdf::<Sha256>::from_prk(epoch_secret).expect("32-byte PRK is valid");
    let mut out = Secret32([0; 32]);
    prk.expand(INFO_HOOK_KEM, &mut out.0)
        .expect("32 bytes is a valid HKDF-SHA256 output length");
    out
}

/// An epoch's hook key pair (members only; the public half goes in the pointer).
pub fn epoch_hook_keypair(epoch_secret: &[u8; 32]) -> KeyPair {
    KeyPair::from_seed(*epoch_hook_seed(epoch_secret).as_bytes())
}

/// How a hook public key is named in envelopes and compared by the server.
pub fn hook_pk_hash(pk: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(HOOK_PK_DOMAIN);
    h.update(pk);
    h.finalize().into()
}

/// The Ed25519 public key of a seed (root, delegated and attestation keys alike).
pub fn public_key(seed: &Secret32) -> [u8; 32] {
    crate::epoch::public_key(seed)
}

fn sign(seed: &Secret32, msg: &[u8]) -> Vec<u8> {
    SigningKey::from_bytes(seed.as_bytes()).sign(msg).to_bytes().to_vec()
}

fn verify(key: &[u8; 32], msg: &[u8], sig: &[u8]) -> bool {
    let Ok(sig) = <[u8; SIG_LEN]>::try_from(sig) else {
        return false;
    };
    VerifyingKey::from_bytes(key)
        .ok()
        .is_some_and(|k| k.verify_strict(msg, &Signature::from_bytes(&sig)).is_ok())
}

// ---------------------------------------------------------------------------------------
// chain
// ---------------------------------------------------------------------------------------

/// One link of a hook's key chain: `key` is certified by the previous key (the root for
/// `seq` 1), over [`cert_message`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookCert {
    pub seq: u32,
    pub key: [u8; 32],
    pub sig: Vec<u8>,
}

/// A hook's root public key and the delegations from it, oldest first. The newest
/// certificate's key is the one that signs pointers now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookChain {
    pub root: [u8; 32],
    pub certs: Vec<HookCert>,
}

pub fn cert_message(hook_id: &HookId, seq: u32, key: &[u8; 32]) -> Vec<u8> {
    let mut m = Vec::with_capacity(HOOK_CERT_DOMAIN.len() + HOOK_ID_LEN + 4 + 32);
    m.extend_from_slice(HOOK_CERT_DOMAIN);
    m.extend_from_slice(hook_id);
    m.extend_from_slice(&seq.to_be_bytes());
    m.extend_from_slice(key);
    m
}

/// Certify `key` as link `seq` of `hook_id`'s chain with `signer` (the root's seed for
/// `seq` 1, else the previous link's).
pub fn sign_cert(signer: &Secret32, hook_id: &HookId, seq: u32, key: [u8; 32]) -> HookCert {
    HookCert {
        seq,
        key,
        sig: sign(signer, &cert_message(hook_id, seq, &key)),
    }
}

impl HookChain {
    /// A new hook's chain: the root certifies the first delegated key.
    pub fn new(root: &Secret32, delegated: &Secret32) -> Self {
        let root_pk = public_key(root);
        let id = hook_id(&root_pk);
        Self {
            root: root_pk,
            certs: vec![sign_cert(root, &id, 1, public_key(delegated))],
        }
    }

    pub fn hook_id(&self) -> HookId {
        hook_id(&self.root)
    }

    /// The key that signs pointers now, if the chain is well formed: at least one link,
    /// at most [`MAX_HOOK_CERTS`], seqs 1, 2, …, each signed by the key before it.
    pub fn verify(&self) -> Option<[u8; 32]> {
        if self.certs.is_empty() || self.certs.len() > MAX_HOOK_CERTS {
            return None;
        }
        let id = self.hook_id();
        let mut signer = self.root;
        for (i, c) in self.certs.iter().enumerate() {
            if c.seq as usize != i + 1 || !verify(&signer, &cert_message(&id, c.seq, &c.key), &c.sig) {
                return None;
            }
            signer = c.key;
        }
        Some(signer)
    }

    /// The newest key, without checking the chain (use after [`HookChain::verify`]).
    pub fn current_key(&self) -> Option<[u8; 32]> {
        self.certs.last().map(|c| c.key)
    }

    /// Whether this chain is `prev` with zero or more links added: same root, and `prev`'s
    /// links are a prefix of these, byte for byte.
    pub fn extends(&self, prev: &HookChain) -> bool {
        self.root == prev.root && self.certs.len() >= prev.certs.len() && self.certs[..prev.certs.len()] == prev.certs[..]
    }

    /// Add a link: `next`'s public key certified by `current` (the newest link's seed).
    pub fn rotate(&self, current: &Secret32, next: &Secret32) -> Option<(HookChain, HookCert)> {
        let last = self.certs.last()?;
        if public_key(current) != last.key || self.certs.len() >= MAX_HOOK_CERTS {
            return None;
        }
        let cert = sign_cert(current, &self.hook_id(), last.seq + 1, public_key(next));
        let mut chain = self.clone();
        chain.certs.push(cert.clone());
        Some((chain, cert))
    }

    pub fn encode(&self) -> Vec<u8> {
        postcard::to_stdvec(self).expect("HookChain encoding is infallible")
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        postcard::from_bytes(bytes).map_err(|e| ProtoError::Encoding(e.to_string()))
    }
}

// ---------------------------------------------------------------------------------------
// pointer
// ---------------------------------------------------------------------------------------

/// Where a hook delivers: signed by the epoch member key for the server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookPointer {
    pub hook_id: HookId,
    /// Epochs since the hook was made (the epoch minus the one in [`HookAnnounce`]); the
    /// server takes a pointer only if this is above what it stored.
    pub counter: u64,
    /// The epoch's hook public key (X-Wing, [`PUBLIC_KEY_LEN`]).
    pub hook_pk: Vec<u8>,
    /// The epoch mailbox's two public keys (`crate::epoch::mailbox_id`).
    pub member_pk: [u8; 32],
    pub join_pk: [u8; 32],
}

/// What the sealer sees of a pointer: signed by the chain's newest key. No mailbox.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookPublic {
    pub hook_id: HookId,
    pub counter: u64,
    pub hook_pk: Vec<u8>,
}

impl HookPointer {
    pub fn public(&self) -> HookPublic {
        HookPublic {
            hook_id: self.hook_id,
            counter: self.counter,
            hook_pk: self.hook_pk.clone(),
        }
    }

    /// The inner ID of the epoch mailbox this points at.
    pub fn mailbox(&self) -> MailboxId {
        crate::epoch::mailbox_id(&self.member_pk, &self.join_pk)
    }

    pub fn encode(&self) -> Vec<u8> {
        postcard::to_stdvec(self).expect("HookPointer encoding is infallible")
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        postcard::from_bytes(bytes).map_err(|e| ProtoError::Encoding(e.to_string()))
    }
}

impl HookPublic {
    pub fn encode(&self) -> Vec<u8> {
        postcard::to_stdvec(self).expect("HookPublic encoding is infallible")
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        postcard::from_bytes(bytes).map_err(|e| ProtoError::Encoding(e.to_string()))
    }
}

fn member_sig_message(pointer_bytes: &[u8]) -> Vec<u8> {
    [HOOK_MEMBER_SIG_DOMAIN, pointer_bytes].concat()
}

fn chain_sig_message(public_bytes: &[u8]) -> Vec<u8> {
    [HOOK_CHAIN_SIG_DOMAIN, public_bytes].concat()
}

/// `PUT /v2/n/hook` (re-point) and the pointer part of a creation: the pointer as the
/// server and the sealer check it. Byte fields are the postcard encodings the signatures
/// cover, so nothing is re-encoded on the way.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PointerRequest {
    /// postcard([`HookPointer`]).
    pub pointer: B64,
    /// By the epoch member key, over [`HOOK_MEMBER_SIG_DOMAIN`] ‖ `pointer`.
    pub member_sig: B64,
    /// postcard([`HookChain`]).
    pub chain: B64,
    /// By the chain's newest key, over [`HOOK_CHAIN_SIG_DOMAIN`] ‖ postcard([`HookPublic`]).
    pub chain_sig: B64,
}

/// A pointer request that passed [`PointerRequest::verify`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedPointer {
    pub pointer: HookPointer,
    pub chain: HookChain,
    /// The inner ID of the epoch mailbox.
    pub mailbox: MailboxId,
}

impl PointerRequest {
    /// Build and sign: `member` is the epoch's member seed, `delegated` the chain's newest
    /// key's seed.
    pub fn sign(pointer: &HookPointer, member: &Secret32, chain: &HookChain, delegated: &Secret32) -> Self {
        let pointer_bytes = pointer.encode();
        let public_bytes = pointer.public().encode();
        Self {
            member_sig: B64(sign(member, &member_sig_message(&pointer_bytes))),
            chain_sig: B64(sign(delegated, &chain_sig_message(&public_bytes))),
            pointer: B64(pointer_bytes),
            chain: B64(chain.encode()),
        }
    }

    /// The server's check: the pointer decodes with a public key of the right length, the
    /// member signature verifies against the member key it names, the chain is well
    /// formed and names this hook, and its newest key signed the public part.
    pub fn verify(&self) -> Option<VerifiedPointer> {
        let pointer = HookPointer::decode(&self.pointer.0).ok()?;
        if pointer.hook_pk.len() != PUBLIC_KEY_LEN {
            return None;
        }
        if !verify(&pointer.member_pk, &member_sig_message(&self.pointer.0), &self.member_sig.0) {
            return None;
        }
        let chain = HookChain::decode(&self.chain.0).ok()?;
        if chain.hook_id() != pointer.hook_id {
            return None;
        }
        let key = chain.verify()?;
        if !verify(&key, &chain_sig_message(&pointer.public().encode()), &self.chain_sig.0) {
            return None;
        }
        let mailbox = pointer.mailbox();
        Some(VerifiedPointer { pointer, chain, mailbox })
    }

    /// What the server hands a sealer: the public part and the chain, as signed.
    pub fn view(&self) -> Result<PointerView> {
        let pointer = HookPointer::decode(&self.pointer.0)?;
        Ok(PointerView {
            public: B64(pointer.public().encode()),
            chain: self.chain.clone(),
            chain_sig: self.chain_sig.clone(),
        })
    }
}

/// `POST /v2/hook/pointer` response: what a sealer needs to seal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PointerView {
    /// postcard([`HookPublic`]).
    pub public: B64,
    /// postcard([`HookChain`]).
    pub chain: B64,
    pub chain_sig: B64,
}

impl PointerView {
    /// The sealer's check: the chain is well formed, is rooted at `root` (the key from the
    /// hook URL), names `hook_id`, and its newest key signed the public part. Returns the
    /// public part and the chain (so the caller can remember its newest key).
    pub fn verify(&self, hook_id: &HookId, root: &[u8; 32]) -> Option<(HookPublic, HookChain)> {
        let public = HookPublic::decode(&self.public.0).ok()?;
        if public.hook_id != *hook_id || public.hook_pk.len() != PUBLIC_KEY_LEN {
            return None;
        }
        let chain = HookChain::decode(&self.chain.0).ok()?;
        if chain.root != *root || chain.hook_id() != *hook_id {
            return None;
        }
        let key = chain.verify()?;
        if !verify(&key, &chain_sig_message(&self.public.0), &self.chain_sig.0) {
            return None;
        }
        Some((public, chain))
    }
}

/// What the member key signs to delete a hook.
pub fn delete_message(hook_id: &HookId, counter: u64) -> Vec<u8> {
    let mut m = Vec::with_capacity(HOOK_DELETE_DOMAIN.len() + HOOK_ID_LEN + 8);
    m.extend_from_slice(HOOK_DELETE_DOMAIN);
    m.extend_from_slice(hook_id);
    m.extend_from_slice(&counter.to_be_bytes());
    m
}

pub fn sign_delete(member: &Secret32, hook_id: &HookId, counter: u64) -> Vec<u8> {
    sign(member, &delete_message(hook_id, counter))
}

pub fn verify_delete(member_pk: &[u8; 32], hook_id: &HookId, counter: u64, sig: &[u8]) -> bool {
    verify(member_pk, &delete_message(hook_id, counter), sig)
}

// ---------------------------------------------------------------------------------------
// HTTP bodies (SPEC §6.2)
// ---------------------------------------------------------------------------------------

/// `POST /v2/n/hook`: make a hook, with its first pointer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookCreateRequest {
    pub pointer: PointerRequest,
    /// `kdf::key_hash` of the hook token sealers present.
    pub token_hash: B64,
}

/// `POST /v2/n/hook` response.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookCreateResponse {
    /// The hook's wake sender key (X25519 public, 32 bytes): members give it a slot in
    /// their wake caps, and the server wakes them for hook entries with it (SPEC §8.9).
    pub wake_pk: B64,
}

/// `DELETE /v2/n/hook`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookDeleteRequest {
    pub hook_id: B64,
    /// The stored pointer's counter: the signature is by that pointer's member key.
    pub counter: u64,
    /// [`sign_delete`].
    pub member_sig: B64,
}

/// `POST /v2/hook/pointer` (hook token): which hook.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookFetchRequest {
    pub hook_id: B64,
}

/// `POST /v2/hook` (hook token): a sealed entry ([`seal_hook`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookSubmitRequest {
    pub hook_id: B64,
    pub payload: B64,
}

/// `POST /v2/hook` response.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookSubmitResponse {
    pub seq: u64,
}

// ---------------------------------------------------------------------------------------
// envelope
// ---------------------------------------------------------------------------------------

/// What a sealer received, as members render it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookBody {
    /// Random; two identical payloads get distinct message IDs.
    pub nonce: [u8; 16],
    /// The sealer's clock when it sealed (display only).
    pub ts_ms: u64,
    /// The provider's `Content-Type` (may be empty).
    pub content_type: String,
    /// Selected request headers the formatter may want (`X-GitHub-Event`, …).
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HookBody {
    pub fn new(content_type: String, headers: Vec<(String, String)>, body: Vec<u8>) -> Self {
        use rand::RngCore;
        let mut nonce = [0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut nonce);
        let ts_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        Self { nonce, ts_ms, content_type, headers, body }
    }

    /// Within every cap; sealers refuse what isn't, members drop it.
    pub fn is_valid(&self) -> bool {
        self.body.len() <= MAX_HOOK_BODY
            && self.content_type.len() <= MAX_HOOK_CONTENT_TYPE
            && self.headers.len() <= MAX_HOOK_HEADERS
            && self
                .headers
                .iter()
                .all(|(k, v)| !k.is_empty() && k.len() <= MAX_HOOK_HEADER_NAME && v.len() <= MAX_HOOK_HEADER_VALUE)
    }

    pub fn encode(&self) -> Vec<u8> {
        postcard::to_stdvec(self).expect("HookBody encoding is infallible")
    }
}

/// The sealed plaintext: the body and, if the sealer holds the attestation key, its
/// signature over [`attest_message`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct HookInner {
    body: HookBody,
    attest: Option<Vec<u8>>,
}

/// The clear header of a hook entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HookHeader {
    pub hook_id: HookId,
    /// [`hook_pk_hash`] of the key the entry was sealed to.
    pub pk_hash: [u8; 32],
}

/// The header of `sealed`, if it is a hook entry (version byte [`HOOK_ENVELOPE_VERSION`]
/// and long enough to hold anything).
pub fn hook_header(sealed: &[u8]) -> Option<HookHeader> {
    if sealed.first() != Some(&HOOK_ENVELOPE_VERSION) || sealed.len() <= HOOK_HEADER_LEN + ENC_LEN + 16 {
        return None;
    }
    Some(HookHeader {
        hook_id: sealed[1..1 + HOOK_ID_LEN].try_into().expect("16 bytes"),
        pk_hash: sealed[1 + HOOK_ID_LEN..HOOK_HEADER_LEN].try_into().expect("32 bytes"),
    })
}

/// Whether `sealed` starts like a hook entry (cheaper than [`hook_header`]; a client uses
/// it to pick the opener before trying the seal key).
pub fn is_hook_envelope(sealed: &[u8]) -> bool {
    sealed.first() == Some(&HOOK_ENVELOPE_VERSION)
}

fn aad(hook_id: &HookId, pk_hash: &[u8; 32]) -> Vec<u8> {
    let mut a = Vec::with_capacity(SEAL_AAD_DOMAIN.len() + 1 + HOOK_ID_LEN + 32);
    a.extend_from_slice(SEAL_AAD_DOMAIN);
    a.push(HOOK_ENVELOPE_VERSION);
    a.extend_from_slice(hook_id);
    a.extend_from_slice(pk_hash);
    a
}

pub fn attest_message(hook_id: &HookId, pk_hash: &[u8; 32], body_bytes: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(HOOK_ATTEST_DOMAIN.len() + HOOK_ID_LEN + 32 + body_bytes.len());
    m.extend_from_slice(HOOK_ATTEST_DOMAIN);
    m.extend_from_slice(hook_id);
    m.extend_from_slice(pk_hash);
    m.extend_from_slice(body_bytes);
    m
}

/// Seal `body` for `hook_id` to the epoch hook public key `hook_pk`, signing it with
/// `attest` if given (the seed from the hook URL). Wire form: `0x02 ‖ hook_id ‖ pk_hash ‖
/// enc ‖ ct`; the plaintext is `u32be(len) ‖ postcard(inner)` padded to the seal buckets.
pub fn seal_hook(hook_id: &HookId, hook_pk: &[u8], body: &HookBody, attest: Option<&Secret32>) -> Result<Vec<u8>> {
    if !body.is_valid() {
        return Err(ProtoError::TooLarge);
    }
    if hook_pk.len() != PUBLIC_KEY_LEN {
        return Err(ProtoError::Length { expected: PUBLIC_KEY_LEN, got: hook_pk.len() });
    }
    let pk_hash = hook_pk_hash(hook_pk);
    let body_bytes = body.encode();
    let attest = attest.map(|a| sign(a, &attest_message(hook_id, &pk_hash, &body_bytes)));
    let inner = postcard::to_stdvec(&HookInner { body: body.clone(), attest })
        .map_err(|e| ProtoError::Encoding(e.to_string()))?;
    let total = padded_len(4 + inner.len());
    if total > MAX_HOOK_PLAINTEXT {
        return Err(ProtoError::TooLarge);
    }
    let mut pt = Vec::with_capacity(total);
    pt.extend_from_slice(&(inner.len() as u32).to_be_bytes());
    pt.extend_from_slice(&inner);
    pt.resize(total, 0);
    let mut out = Vec::with_capacity(HOOK_HEADER_LEN + ENC_LEN + total + 16);
    out.push(HOOK_ENVELOPE_VERSION);
    out.extend_from_slice(hook_id);
    out.extend_from_slice(&pk_hash);
    out.extend(crate::wake::hpke_seal(hook_pk, HOOK_SEAL_INFO, &aad(hook_id, &pk_hash), &pt)?);
    Ok(out)
}

/// An opened hook entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenedHook {
    pub header: HookHeader,
    pub body: HookBody,
    /// The entry carried a valid signature by `attest_pk` over the body and the key it was
    /// sealed to. `false` for an unsigned entry (a sealer without the attestation seed, such
    /// as a server-side one).
    pub attested: bool,
}

/// Open a hook entry with the epoch's hook key. `attest_pk` is the hook's attestation
/// public key: a signature that is there but doesn't verify is an error, not "unattested".
pub fn open_hook(key: &KeyPair, sealed: &[u8], attest_pk: &[u8; 32]) -> Result<OpenedHook> {
    if sealed.len() > MAX_HOOK_SEALED {
        return Err(ProtoError::TooLarge);
    }
    let header = hook_header(sealed).ok_or(ProtoError::Seal)?;
    let pt = crate::wake::hpke_open(key, HOOK_SEAL_INFO, &aad(&header.hook_id, &header.pk_hash), &sealed[HOOK_HEADER_LEN..])?;
    let len = u32::from_be_bytes(pt.get(..4).ok_or(ProtoError::Seal)?.try_into().expect("4 bytes")) as usize;
    let inner = pt.get(4..4 + len).ok_or(ProtoError::Seal)?;
    let inner: HookInner = postcard::from_bytes(inner).map_err(|e| ProtoError::Encoding(e.to_string()))?;
    if !inner.body.is_valid() {
        return Err(ProtoError::TooLarge);
    }
    let attested = match &inner.attest {
        None => false,
        Some(sig) => {
            if !verify(attest_pk, &attest_message(&header.hook_id, &header.pk_hash, &inner.body.encode()), sig) {
                return Err(ProtoError::Seal);
            }
            true
        }
    };
    Ok(OpenedHook { header, body: inner.body, attested })
}

// ---------------------------------------------------------------------------------------
// app messages (channel only; `crate::app::AppBody`)
// ---------------------------------------------------------------------------------------

/// `AppBody::Hook`: a hook was made in this channel. Everything a member needs to re-point
/// it, open its entries and check their attestation; what the server never gets
/// (`delegated`, `token`, `attest`) travels only here, inside MLS.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookAnnounce {
    pub hook_id: HookId,
    /// Shown as the sender of its entries; at most [`MAX_HOOK_NAME_LEN`] bytes.
    pub name: String,
    pub chain: HookChain,
    /// Seed of the chain's newest key.
    pub delegated: Secret32,
    /// The channel's MLS epoch when the hook was made: pointer counters count from it.
    pub created_epoch: u64,
    /// What sealers present to the server (bearer).
    pub token: Secret32,
    /// Seed of the attestation key.
    pub attest: Secret32,
    /// The hook's wake sender key (from the server).
    pub wake_pk: [u8; 32],
}

impl HookAnnounce {
    pub fn is_valid(&self) -> bool {
        !self.name.is_empty()
            && self.name.len() <= MAX_HOOK_NAME_LEN
            && !self.name.chars().any(|c| c.is_control() || c.is_whitespace())
            && self.chain.hook_id() == self.hook_id
            && self.chain.verify().is_some_and(|k| k == public_key(&self.delegated))
    }
}

/// `AppBody::HookKey`: the delegated key was rotated (after a removal). `cert` extends
/// the chain; `delegated` is the new key's seed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookRotate {
    pub hook_id: HookId,
    pub cert: HookCert,
    pub delegated: Secret32,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chain() -> (Secret32, Secret32, HookChain) {
        let root = Secret32::random();
        let d1 = Secret32::random();
        let chain = HookChain::new(&root, &d1);
        (root, d1, chain)
    }

    #[test]
    fn epoch_hook_key_is_per_epoch_and_deterministic() {
        let a = epoch_hook_keypair(&[1; 32]);
        let b = epoch_hook_keypair(&[1; 32]);
        let c = epoch_hook_keypair(&[2; 32]);
        assert_eq!(a.public_key(), b.public_key());
        assert_ne!(a.public_key(), c.public_key());
        assert_eq!(a.public_key().len(), PUBLIC_KEY_LEN);
        // Distinct from the epoch's other derivations.
        let ek = crate::epoch::EpochKeys::derive(&[1; 32]);
        assert_ne!(epoch_hook_seed(&[1; 32]).0, ek.member.0);
        assert_ne!(epoch_hook_seed(&[1; 32]).0, ek.join.0);
        assert_ne!(epoch_hook_seed(&[1; 32]).0, ek.keys.seal.0);
    }

    #[test]
    fn chain_verifies_rotates_and_extends() {
        let (root, d1, c1) = chain();
        assert_eq!(c1.hook_id(), hook_id(&public_key(&root)));
        assert_eq!(c1.verify(), Some(public_key(&d1)));
        let d2 = Secret32::random();
        let (c2, cert) = c1.rotate(&d1, &d2).unwrap();
        assert_eq!(cert.seq, 2);
        assert_eq!(c2.verify(), Some(public_key(&d2)));
        assert!(c2.extends(&c1));
        assert!(!c1.extends(&c2));
        assert!(c2.extends(&c2));
        // A rotation signed by a key that isn't the newest is refused.
        assert!(c2.rotate(&d1, &Secret32::random()).is_none());
        // A fork at d1 (an ex-member who kept d1) is a valid chain but doesn't extend c2.
        let (fork, _) = c1.rotate(&d1, &Secret32::random()).unwrap();
        assert!(fork.verify().is_some());
        assert!(!fork.extends(&c2));
        assert!(!c2.extends(&fork));
        // Tampering.
        let mut bad = c2.clone();
        bad.certs[1].key = [9; 32];
        assert!(bad.verify().is_none());
        let mut bad = c2.clone();
        bad.certs[1].seq = 3;
        assert!(bad.verify().is_none());
        let mut bad = c2.clone();
        bad.root = [7; 32];
        assert!(bad.verify().is_none());
        let empty = HookChain { root: c1.root, certs: vec![] };
        assert!(empty.verify().is_none());
        assert_eq!(HookChain::decode(&c2.encode()).unwrap(), c2);
    }

    fn pointer(hook_id: HookId, counter: u64, epoch: &[u8; 32]) -> (HookPointer, crate::epoch::EpochKeys) {
        let ek = crate::epoch::EpochKeys::derive(epoch);
        let p = HookPointer {
            hook_id,
            counter,
            hook_pk: epoch_hook_keypair(epoch).public_key(),
            member_pk: ek.member_pub(),
            join_pk: ek.join_pub(),
        };
        (p, ek)
    }

    #[test]
    fn pointer_signatures_bind_each_audience() {
        let (root, d1, c1) = chain();
        let (p, ek) = pointer(c1.hook_id(), 0, &[3; 32]);
        let req = PointerRequest::sign(&p, &ek.member, &c1, &d1);
        let v = req.verify().unwrap();
        assert_eq!(v.pointer, p);
        assert_eq!(v.mailbox, ek.keys.mailbox);
        assert_eq!(v.chain, c1);
        // The sealer's view verifies against the root from the URL, and only that root.
        let view = req.view().unwrap();
        let (public, seen) = view.verify(&c1.hook_id(), &public_key(&root)).unwrap();
        assert_eq!(public, p.public());
        assert_eq!(seen, c1);
        assert!(view.verify(&c1.hook_id(), &[0; 32]).is_none());
        assert!(view.verify(&[0; 16], &public_key(&root)).is_none());
        // Signed by the wrong member key (another epoch): the server refuses.
        let other = crate::epoch::EpochKeys::derive(&[4; 32]);
        assert!(PointerRequest::sign(&p, &other.member, &c1, &d1).verify().is_none());
        // Signed by a key that isn't in the chain: both refuse.
        let bad = PointerRequest::sign(&p, &ek.member, &c1, &Secret32::random());
        assert!(bad.verify().is_none());
        assert!(bad.view().unwrap().verify(&c1.hook_id(), &public_key(&root)).is_none());
        // A chain for another hook.
        let (_, d_other, c_other) = chain();
        assert!(PointerRequest::sign(&p, &ek.member, &c_other, &d_other).verify().is_none());
        // Tampered public part: the chain signature no longer covers it.
        let mut t = req.clone();
        let mut pp = HookPointer::decode(&t.pointer.0).unwrap();
        pp.counter = 5;
        t.pointer = B64(pp.encode());
        assert!(t.verify().is_none());
        // Delete signatures.
        let sig = sign_delete(&ek.member, &p.hook_id, 0);
        assert!(verify_delete(&ek.member_pub(), &p.hook_id, 0, &sig));
        assert!(!verify_delete(&ek.member_pub(), &p.hook_id, 1, &sig));
        assert!(!verify_delete(&other.member_pub(), &p.hook_id, 0, &sig));
    }

    #[test]
    fn hook_entries_open_only_with_the_epoch_key_and_attest() {
        let (_, _, c1) = chain();
        let id = c1.hook_id();
        let attest = Secret32::random();
        let attest_pk = public_key(&attest);
        let epoch = [5; 32];
        let kp = epoch_hook_keypair(&epoch);
        let body = HookBody::new("application/json".into(), vec![("x-github-event".into(), "push".into())], b"{\"a\":1}".to_vec());
        let sealed = seal_hook(&id, &kp.public_key(), &body, Some(&attest)).unwrap();
        assert!(is_hook_envelope(&sealed));
        assert!(!is_hook_envelope(&[1, 2, 3]));
        let h = hook_header(&sealed).unwrap();
        assert_eq!(h.hook_id, id);
        assert_eq!(h.pk_hash, hook_pk_hash(&kp.public_key()));
        // Padded: small bodies all look alike.
        let other = seal_hook(&id, &kp.public_key(), &HookBody::new(String::new(), vec![], vec![0; 300]), None).unwrap();
        assert_eq!(sealed.len(), other.len());
        assert!(sealed.len() <= MAX_HOOK_SEALED);
        let o = open_hook(&kp, &sealed, &attest_pk).unwrap();
        assert_eq!(o.body, body);
        assert!(o.attested);
        assert_eq!(o.header, h);
        // Unsigned: opens, not attested.
        let o = open_hook(&kp, &other, &attest_pk).unwrap();
        assert!(!o.attested);
        // Wrong attestation key: an error, not "unattested".
        assert!(open_hook(&kp, &sealed, &public_key(&Secret32::random())).is_err());
        // Another epoch's key can't open it.
        assert!(open_hook(&epoch_hook_keypair(&[6; 32]), &sealed, &attest_pk).is_err());
        // The header is authenticated: relabelling the hook ID or key hash fails.
        let mut t = sealed.clone();
        t[1] ^= 1;
        assert!(open_hook(&kp, &t, &attest_pk).is_err());
        let mut t = sealed.clone();
        t[1 + HOOK_ID_LEN] ^= 1;
        assert!(open_hook(&kp, &t, &attest_pk).is_err());
        let mut t = sealed.clone();
        t[0] = 1;
        assert!(hook_header(&t).is_none());
        // Caps.
        let big = HookBody::new(String::new(), vec![], vec![0; MAX_HOOK_BODY + 1]);
        assert!(!big.is_valid());
        assert!(seal_hook(&id, &kp.public_key(), &big, None).is_err());
        let max = HookBody::new(String::new(), vec![], vec![0; MAX_HOOK_BODY]);
        let s = seal_hook(&id, &kp.public_key(), &max, Some(&attest)).unwrap();
        assert!(s.len() <= MAX_HOOK_SEALED);
        assert_eq!(open_hook(&kp, &s, &attest_pk).unwrap().body, max);
    }

    #[test]
    fn announce_is_checked() {
        let (_, d1, c1) = chain();
        let a = HookAnnounce {
            hook_id: c1.hook_id(),
            name: "github-ci".into(),
            chain: c1.clone(),
            delegated: d1.clone(),
            created_epoch: 3,
            token: Secret32::random(),
            attest: Secret32::random(),
            wake_pk: [1; 32],
        };
        assert!(a.is_valid());
        assert!(!HookAnnounce { name: "with space".into(), ..a.clone() }.is_valid());
        assert!(!HookAnnounce { name: String::new(), ..a.clone() }.is_valid());
        assert!(!HookAnnounce { hook_id: [0; 16], ..a.clone() }.is_valid());
        assert!(!HookAnnounce { delegated: Secret32::random(), ..a.clone() }.is_valid());
    }
}
