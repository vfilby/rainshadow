//! The outer envelope (SPEC.md §5). Every byte string a client stores on a server
//! (mailbox entries, slots, key packages) is a sealed [`Payload`].
//!
//! Format: `version (1) || nonce (24) || XChaCha20-Poly1305(key, nonce, aad, padded)`
//! * `aad` binds the envelope to its mailbox, so a server cannot move ciphertext between
//!   mailboxes, and (from version 1) to its version byte, so a server cannot relabel a
//!   ciphertext as another version:
//!   * version 0 (legacy, read only): `SEAL_AAD_DOMAIN || mailbox_id (32)`
//!   * version 1 (written): `SEAL_AAD_DOMAIN || 0x01 || mailbox_id (32)`
//!
//!   Every version after 0 must bind its byte the same way. Then a relabelled envelope
//!   always fails to open: its tag was computed over a different AAD than the reader uses.
//!   Versions 0 and 1 have the same plaintext format. Entries, slots and files written
//!   before version 1 stay on the server as version 0, so readers keep accepting it.
//! * `padded` = `u32be(len(inner)) || inner || 0x00…` up to the smallest bucket in
//!   [`BUCKETS`] that fits; beyond the largest bucket, rounded up to a multiple of it.
//! * `inner` = postcard encoding of [`Payload`].
//!
//! Why: MLS PrivateMessage headers carry `group_id` and `epoch` in the clear, and external
//! commits / GroupInfo / KeyPackages / Welcomes are not encrypted to the group at all.
//! The envelope hides all of that (and coarse size) from the server.

use chacha20poly1305::aead::{Aead, KeyInit, Payload as AeadPayload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rand::RngCore;

use crate::ids::{MailboxId, SealKey};
use crate::wire::Payload;
use crate::{ProtoError, Result};

/// The legacy envelope version, whose AAD doesn't include the version byte. Read, no
/// longer written.
pub const ENVELOPE_V0: u8 = 0;
/// Version 1: the version byte is bound into the AAD.
pub const ENVELOPE_V1: u8 = 1;
/// Whether [`seal`] writes version 1 (SPEC §5). On since every client in use reads it;
/// clients from before #29 can't open these envelopes. Readers accept both versions, and a
/// v0 envelope relabelled as v1 (or the reverse) is checked against the wrong AAD and fails.
pub const WRITE_BOUND_ENVELOPE: bool = true;
/// The version [`seal`] writes.
pub const ENVELOPE_VERSION: u8 = if WRITE_BOUND_ENVELOPE {
    ENVELOPE_V1
} else {
    ENVELOPE_V0
};
pub const NONCE_LEN: usize = 24;
pub const TAG_LEN: usize = 16;
pub const SEAL_AAD_DOMAIN: &[u8] = b"rainshadow/v1/seal";

/// Padded plaintext sizes. Typical X-Wing sizes: KeyPackage ~2.7 KB, GroupInfo ~2.8 KB,
/// external commit ~5 KB, add-commit ~8 KB, Welcome ~8 KB.
pub const BUCKETS: [usize; 7] = [512, 2048, 8192, 16384, 32768, 65536, 262144];

/// Maximum sealed envelope size accepted by servers (also enforced in [`crate::api`]).
pub const MAX_SEALED_LEN: usize = 1024 * 1024;

pub fn padded_len(framed_len: usize) -> usize {
    for b in BUCKETS {
        if framed_len <= b {
            return b;
        }
    }
    let big = *BUCKETS.last().unwrap();
    framed_len.div_ceil(big) * big
}

/// The AAD for `version`, or `None` for a version this client doesn't know.
fn aad(version: u8, mailbox: &MailboxId) -> Option<Vec<u8>> {
    let mut a = Vec::with_capacity(SEAL_AAD_DOMAIN.len() + 1 + 32);
    a.extend_from_slice(SEAL_AAD_DOMAIN);
    match version {
        ENVELOPE_V0 => {}
        ENVELOPE_V1 => a.push(version),
        _ => return None,
    }
    a.extend_from_slice(mailbox.as_bytes());
    Some(a)
}

/// Seal a payload for storage in `mailbox`.
pub fn seal(key: &SealKey, mailbox: &MailboxId, payload: &Payload) -> Result<Vec<u8>> {
    seal_as(ENVELOPE_VERSION, key, mailbox, payload)
}

/// Least padded size of a sealed Welcome ([`seal_welcome`]): every group up to a few dozen
/// members fits, so their Welcomes all look alike (SPEC §5, #3).
pub const WELCOME_MIN_PADDED: usize = 65536;

/// Seal a Welcome padded to at least [`WELCOME_MIN_PADDED`], then to the usual buckets
/// (256 KiB, then multiples of it): a Welcome's size grows with its group's, and this
/// leaves three or four size classes where the buckets alone leave seven.
pub fn seal_welcome(key: &SealKey, mailbox: &MailboxId, payload: &Payload) -> Result<Vec<u8>> {
    seal_min(ENVELOPE_VERSION, key, mailbox, payload, WELCOME_MIN_PADDED)
}

/// Seal with an explicit envelope version (0 or 1).
pub fn seal_as(
    version: u8,
    key: &SealKey,
    mailbox: &MailboxId,
    payload: &Payload,
) -> Result<Vec<u8>> {
    seal_min(version, key, mailbox, payload, 0)
}

fn seal_min(version: u8, key: &SealKey, mailbox: &MailboxId, payload: &Payload, min: usize) -> Result<Vec<u8>> {
    let aad = aad(version, mailbox).ok_or(ProtoError::EnvelopeVersion(version))?;
    let inner = postcard::to_stdvec(payload).map_err(|e| ProtoError::Encoding(e.to_string()))?;
    let framed_len = 4 + inner.len();
    let total = padded_len(framed_len.max(min));
    if 1 + NONCE_LEN + total + TAG_LEN > MAX_SEALED_LEN {
        return Err(ProtoError::TooLarge);
    }
    let mut padded = Vec::with_capacity(total);
    padded.extend_from_slice(&(inner.len() as u32).to_be_bytes());
    padded.extend_from_slice(&inner);
    padded.resize(total, 0);

    let mut nonce = [0u8; NONCE_LEN];
    rand::rngs::OsRng.fill_bytes(&mut nonce);
    let cipher = XChaCha20Poly1305::new(key.as_bytes().into());
    let ct = cipher
        .encrypt(
            XNonce::from_slice(&nonce),
            AeadPayload {
                msg: &padded,
                aad: &aad,
            },
        )
        .map_err(|_| ProtoError::Seal)?;

    let mut out = Vec::with_capacity(1 + NONCE_LEN + ct.len());
    out.push(version);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// Open a sealed envelope fetched from `mailbox`.
pub fn open(key: &SealKey, mailbox: &MailboxId, sealed: &[u8]) -> Result<Payload> {
    if sealed.len() < 1 + NONCE_LEN + TAG_LEN + 4 {
        return Err(ProtoError::Seal);
    }
    let aad = aad(sealed[0], mailbox).ok_or(ProtoError::EnvelopeVersion(sealed[0]))?;
    let nonce = XNonce::from_slice(&sealed[1..1 + NONCE_LEN]);
    let cipher = XChaCha20Poly1305::new(key.as_bytes().into());
    let padded = cipher
        .decrypt(
            nonce,
            AeadPayload {
                msg: &sealed[1 + NONCE_LEN..],
                aad: &aad,
            },
        )
        .map_err(|_| ProtoError::Seal)?;
    let len = u32::from_be_bytes(padded[..4].try_into().unwrap()) as usize;
    if 4 + len > padded.len() {
        return Err(ProtoError::Seal);
    }
    postcard::from_bytes(&padded[4..4 + len]).map_err(|e| ProtoError::Encoding(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::Secret32;
    use crate::kdf;

    #[test]
    fn roundtrip_and_padding() {
        let k = kdf::invite_keys(&Secret32::random());
        let p = Payload::Mls(vec![42u8; 3000]);
        let s = seal(&k.seal, &k.mailbox, &p).unwrap();
        assert_eq!(s.len(), 1 + NONCE_LEN + 8192 + TAG_LEN);
        assert_eq!(open(&k.seal, &k.mailbox, &s).unwrap(), p);
    }

    #[test]
    fn wrong_mailbox_or_key_fails() {
        let k = kdf::invite_keys(&Secret32::random());
        let other = kdf::invite_keys(&Secret32::random());
        let s = seal(&k.seal, &k.mailbox, &Payload::KeyPackage(vec![1, 2, 3])).unwrap();
        assert!(open(&k.seal, &other.mailbox, &s).is_err());
        assert!(open(&other.seal, &k.mailbox, &s).is_err());
    }

    #[test]
    fn sizes_hide_small_differences() {
        let k = kdf::invite_keys(&Secret32::random());
        let a = seal(&k.seal, &k.mailbox, &Payload::Mls(vec![0; 10])).unwrap();
        let b = seal(&k.seal, &k.mailbox, &Payload::Mls(vec![0; 400])).unwrap();
        assert_eq!(a.len(), b.len());
        assert_eq!(padded_len(300_000), 2 * 262144);
    }

    /// #29: the version byte is authenticated, so a server can't relabel an envelope.
    #[test]
    fn envelope_version_is_bound() {
        let k = kdf::invite_keys(&Secret32::random());
        let p = Payload::Mls(vec![7u8; 100]);
        for (version, other) in [(ENVELOPE_V0, ENVELOPE_V1), (ENVELOPE_V1, ENVELOPE_V0)] {
            let s = seal_as(version, &k.seal, &k.mailbox, &p).unwrap();
            assert_eq!(s[0], version);
            assert_eq!(open(&k.seal, &k.mailbox, &s).unwrap(), p);
            let mut relabelled = s.clone();
            relabelled[0] = other;
            assert!(matches!(
                open(&k.seal, &k.mailbox, &relabelled),
                Err(ProtoError::Seal)
            ));
            relabelled[0] = 2;
            assert!(matches!(
                open(&k.seal, &k.mailbox, &relabelled),
                Err(ProtoError::EnvelopeVersion(2))
            ));
        }
        assert!(seal_as(2, &k.seal, &k.mailbox, &p).is_err());
        // New envelopes are version 1; version 0 ones (stored before) still open, above.
        assert_eq!(seal(&k.seal, &k.mailbox, &p).unwrap()[0], ENVELOPE_V1);
    }
}
