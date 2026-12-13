//! Notifications (SPEC.md §8.9): wake capabilities, sealed previews and the push relay API.
//!
//! A member hands each group a [`WakeCap`] (an MLS app message). Its `cap` is sealed to the
//! push relay (`rainshadow-push`) and names an APNs token only the relay can read; senders
//! pass it to the relay after posting. Previews are sealed by the sender to the recipient's
//! per-group notify key. Both seals are HPKE (RFC 9180) base mode with the X-Wing KEM,
//! HKDF-SHA256 and ChaCha20-Poly1305, so they keep the post-quantum property of §0.
//!
//! Private keys (the relay's and the notify keys) are 32-byte seeds; the key pair is
//! derived from the seed ([`KeyPair::from_seed`]).

use hpke_rs::hpke_types::{AeadAlgorithm, KdfAlgorithm, KemAlgorithm};
use hpke_rs::{Hpke, HpkeKeyPair, HpkePublicKey, Mode};
use hpke_rs_libcrux::HpkeLibcrux;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

use crate::b64::B64;
use crate::{ProtoError, Result, names};

/// X-Wing public key length (draft-connolly-cfrg-xwing-kem-06).
pub const PUBLIC_KEY_LEN: usize = 1216;
/// X-Wing encapsulated secret length.
pub const ENC_LEN: usize = 1120;
/// Longest `cap` a client accepts or the relay opens. An APNs device token is 32 bytes
/// today; this leaves room for longer ones.
pub const MAX_CAP_LEN: usize = ENC_LEN + 1 + 512;
/// Longest sealed preview. Keeps the APNs payload (4 KiB, base64 inside JSON) in bounds.
pub const MAX_PREVIEW_LEN: usize = 2048;
/// Preview text is cut (at a char boundary) to this many bytes before sealing.
pub const PREVIEW_TEXT_LEN: usize = 300;
/// A preview older than this (by its own `ts_ms`, against the opener's clock, either way)
/// is not shown: the relay keeps the latest sealed preview per device and could re-attach
/// an old one to a later push.
pub const PREVIEW_MAX_AGE_MS: u64 = 3600 * 1000;
/// A cap lives at most this long; receivers and the relay drop caps that claim longer.
/// Short, because only the publisher can retract a cap at the relay (`POST /v1/retract`):
/// an ex-member who kept one can wake the device, at the relay's rate limit, until the
/// publisher republishes (which retracts it) or it expires (SPEC §13.2).
pub const CAP_LIFETIME_MS: u64 = 7 * 24 * 3600 * 1000;
/// Clients republish a cap this long before it expires.
pub const CAP_REFRESH_MS: u64 = 2 * 24 * 3600 * 1000;

const CAP_INFO: &[u8] = b"rainshadow/v1/wake-cap";
const PREVIEW_INFO: &[u8] = b"rainshadow/v1/preview";

/// Which messages wake the member.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WakeLevel {
    /// Every message in the group.
    All,
    /// Mentions of the member's nick, every message in a query, and invitations.
    Direct,
}

/// What the lock screen may show (proposal `notify`, "Preview tiers").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PreviewTier {
    /// "New activity"; no preview is sealed.
    Activity,
    /// Network, channel and sender.
    Where,
    /// Network, channel, sender and text.
    Full,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ApnsEnv {
    Sandbox,
    Production,
}

/// The app message a member sends into a group to be woken for it (`AppBody::WakeCap`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WakeCap {
    /// Sealed [`CapInner`] for the relay ([`seal_cap`]); `None` retracts (notifications
    /// off for this group).
    pub cap: Option<Vec<u8>>,
    pub tier: PreviewTier,
    /// X-Wing public key for previews; `Some` iff `tier != Activity`.
    pub notify_pk: Option<Vec<u8>>,
    pub level: WakeLevel,
    /// ms since Unix epoch; at most [`CAP_LIFETIME_MS`] after the message's own time.
    pub expires_ms: u64,
    /// Base URL of the relay the cap is sealed to. Senders post only to relays on their
    /// own allowlist: a member could otherwise name a server of theirs and collect every
    /// other member's IP and message timing.
    pub relay: String,
}

/// Longest relay URL in a [`WakeCap`].
pub const MAX_RELAY_URL_LEN: usize = 256;

impl WakeCap {
    /// Shape check (receivers drop a cap that fails it; senders never build one).
    /// Expiry against the clock is the caller's job.
    pub fn is_valid(&self) -> bool {
        match &self.cap {
            None => true,
            Some(c) => {
                c.len() <= MAX_CAP_LEN
                    && c.len() > ENC_LEN
                    && !self.relay.is_empty()
                    && self.relay.len() <= MAX_RELAY_URL_LEN
                    && match (&self.tier, &self.notify_pk) {
                        (PreviewTier::Activity, None) => true,
                        (PreviewTier::Where | PreviewTier::Full, Some(pk)) => {
                            pk.len() == PUBLIC_KEY_LEN
                        }
                        _ => false,
                    }
            }
        }
    }

    pub fn retract() -> Self {
        Self {
            cap: None,
            tier: PreviewTier::Activity,
            notify_pk: None,
            level: WakeLevel::Direct,
            expires_ms: 0,
            relay: String::new(),
        }
    }
}

/// Normalized relay base URL for allowlist comparison: trimmed, no trailing slash,
/// lowercase scheme and host.
pub fn normalize_relay_url(url: &str) -> String {
    let u = url.trim().trim_end_matches('/');
    match u.find("://") {
        Some(i) => {
            let rest = &u[i + 3..];
            let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
            format!(
                "{}://{}{}",
                u[..i].to_lowercase(),
                host.to_lowercase(),
                path
            )
        }
        None => u.to_string(),
    }
}

/// What only the relay reads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapInner {
    /// Random per (group, device): the relay's rate-limit key.
    pub cap_id: [u8; 16],
    pub apns_token: Vec<u8>,
    pub apns_env: ApnsEnv,
    pub expires_ms: u64,
}

impl CapInner {
    pub fn new(apns_token: Vec<u8>, apns_env: ApnsEnv, expires_ms: u64) -> Self {
        let mut cap_id = [0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut cap_id);
        Self {
            cap_id,
            apns_token,
            apns_env,
            expires_ms,
        }
    }
}

/// What the lock screen shows, sealed to the recipient's notify key with the recipient's
/// cap as associated data ([`seal_preview`]).
///
/// Postcard-encoded, so fields are positional: new ones go at the end. Openers read the
/// body through its length prefix, so an opener that knows fewer fields still parses.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preview {
    pub network: String,
    /// `None` = a query (direct messages).
    pub channel: Option<String>,
    pub sender: String,
    /// Only for [`PreviewTier::Full`]; at most [`PREVIEW_TEXT_LEN`] bytes.
    pub text: Option<String>,
    /// An invitation rather than a message.
    pub invite: bool,
    /// When the sender sealed it (ms since the Unix epoch, the sender's clock). Openers
    /// drop previews older than [`PREVIEW_MAX_AGE_MS`] ([`Preview::is_fresh`]).
    pub ts_ms: u64,
}

impl Preview {
    /// Whether the opener should show it: sealed within [`PREVIEW_MAX_AGE_MS`] of `now_ms`
    /// (either way, so a sender's clock a little ahead doesn't lose previews).
    pub fn is_fresh(&self, now_ms: u64) -> bool {
        self.ts_ms.abs_diff(now_ms) <= PREVIEW_MAX_AGE_MS
    }

    /// Cut fields to their caps (names at their protocol maximums, text at
    /// [`PREVIEW_TEXT_LEN`] with an ellipsis).
    pub fn clamp(mut self) -> Self {
        self.network = cut(&self.network, names::MAX_NETWORK_NAME_LEN).to_string();
        self.channel = self
            .channel
            .map(|c| cut(&c, names::MAX_CHANNEL_LEN + 16).to_string());
        self.sender = cut(&self.sender, names::MAX_NICK_LEN * 4).to_string();
        self.text = self.text.map(|t| {
            if t.len() <= PREVIEW_TEXT_LEN {
                t
            } else {
                format!("{}…", cut(&t, PREVIEW_TEXT_LEN - '…'.len_utf8()))
            }
        });
        self
    }
}

fn cut(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// An X-Wing key pair derived from a 32-byte seed. The seed is wiped on drop (the HPKE
/// private key zeroizes itself): the notification extension derives one per preview.
pub struct KeyPair {
    seed: [u8; 32],
    pair: HpkeKeyPair,
}

impl Drop for KeyPair {
    fn drop(&mut self) {
        self.seed.zeroize();
    }
}

impl KeyPair {
    pub fn generate() -> Self {
        let mut seed = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut seed);
        Self::from_seed(seed)
    }

    pub fn from_seed(seed: [u8; 32]) -> Self {
        let pair = hpke()
            .derive_key_pair(&seed)
            .expect("X-Wing key derivation from a 32-byte seed cannot fail");
        Self { seed, pair }
    }

    pub fn seed(&self) -> &[u8; 32] {
        &self.seed
    }

    pub fn public_key(&self) -> Vec<u8> {
        self.pair.public_key().as_slice().to_vec()
    }
}

impl std::fmt::Debug for KeyPair {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("KeyPair(..)")
    }
}

pub(crate) fn hpke() -> Hpke<HpkeLibcrux> {
    Hpke::new(
        Mode::Base,
        KemAlgorithm::XWingDraft06,
        KdfAlgorithm::HkdfSha256,
        AeadAlgorithm::ChaCha20Poly1305,
    )
}

fn seal(pk: &[u8], info: &[u8], aad: &[u8], pt: &[u8]) -> Result<Vec<u8>> {
    if pk.len() != PUBLIC_KEY_LEN {
        return Err(ProtoError::Length {
            expected: PUBLIC_KEY_LEN,
            got: pk.len(),
        });
    }
    let (enc, ct) = hpke()
        .seal(
            &HpkePublicKey::new(pk.to_vec()),
            info,
            aad,
            pt,
            None,
            None,
            None,
        )
        .map_err(|_| ProtoError::Seal)?;
    let mut out = enc;
    out.extend_from_slice(&ct);
    Ok(out)
}

fn open(key: &KeyPair, info: &[u8], aad: &[u8], sealed: &[u8]) -> Result<Vec<u8>> {
    if sealed.len() <= ENC_LEN {
        return Err(ProtoError::Seal);
    }
    let (enc, ct) = sealed.split_at(ENC_LEN);
    hpke()
        .open(enc, key.pair.private_key(), info, aad, ct, None, None, None)
        .map_err(|_| ProtoError::Seal)
}

/// Seal a cap to the relay key `key_id` / `relay_pk`. Wire form: `key_id ‖ enc ‖ ct`
/// (the key ID is in the clear so the relay can pick its key; it is also the AAD).
pub fn seal_cap(key_id: u8, relay_pk: &[u8], inner: &CapInner) -> Result<Vec<u8>> {
    let pt = postcard::to_stdvec(inner).map_err(|e| ProtoError::Encoding(e.to_string()))?;
    let mut out = vec![key_id];
    out.extend(seal(relay_pk, CAP_INFO, &[key_id], &pt)?);
    if out.len() > MAX_CAP_LEN {
        return Err(ProtoError::TooLarge);
    }
    Ok(out)
}

/// The relay key ID a cap was sealed to.
pub fn cap_key_id(cap: &[u8]) -> Option<u8> {
    cap.first().copied()
}

/// Open a cap with the relay key it names ([`cap_key_id`]).
pub fn open_cap(key: &KeyPair, cap: &[u8]) -> Result<CapInner> {
    if cap.len() > MAX_CAP_LEN {
        return Err(ProtoError::TooLarge);
    }
    let (&key_id, sealed) = cap.split_first().ok_or(ProtoError::Seal)?;
    let pt = open(key, CAP_INFO, &[key_id], sealed)?;
    postcard::from_bytes(&pt).map_err(|e| ProtoError::Encoding(e.to_string()))
}

/// Seal a preview to a recipient's notify key, bound to the recipient's wake `cap` (the
/// sealed bytes from their `WakeCap`, as associated data): a preview sealed for one cap
/// never opens under another, even with the same notify key. The plaintext is padded to
/// a multiple of 64 bytes so sizes say little about the text.
pub fn seal_preview(notify_pk: &[u8], cap: &[u8], preview: &Preview) -> Result<Vec<u8>> {
    let body = postcard::to_stdvec(preview).map_err(|e| ProtoError::Encoding(e.to_string()))?;
    let mut pt = (body.len() as u16).to_be_bytes().to_vec();
    pt.extend_from_slice(&body);
    pt.resize(pt.len().div_ceil(64) * 64, 0);
    let out = seal(notify_pk, PREVIEW_INFO, cap, &pt)?;
    if out.len() > MAX_PREVIEW_LEN {
        return Err(ProtoError::TooLarge);
    }
    Ok(out)
}

/// Open a preview sealed to `key` for `cap` (the recipient's own published cap bytes).
/// Freshness is the caller's call ([`Preview::is_fresh`]).
pub fn open_preview(key: &KeyPair, cap: &[u8], sealed: &[u8]) -> Result<Preview> {
    if sealed.len() > MAX_PREVIEW_LEN {
        return Err(ProtoError::TooLarge);
    }
    let pt = open(key, PREVIEW_INFO, cap, sealed)?;
    let n = u16::from_be_bytes(
        pt.get(..2)
            .ok_or(ProtoError::Seal)?
            .try_into()
            .expect("2 bytes"),
    ) as usize;
    let body = pt.get(2..2 + n).ok_or(ProtoError::Seal)?;
    postcard::from_bytes(body).map_err(|e| ProtoError::Encoding(e.to_string()))
}

// ---- relay HTTP API ----

/// Relay API prefix.
pub const RELAY_PREFIX: &str = "/v1";

pub fn relay_wake_path() -> String {
    format!("{RELAY_PREFIX}/wake")
}

pub fn relay_info_path() -> String {
    format!("{RELAY_PREFIX}/info")
}

pub fn relay_retract_path() -> String {
    format!("{RELAY_PREFIX}/retract")
}

/// `POST /v1/wake`. The relay answers 202 whatever happens to it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WakeRequest {
    pub cap: B64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<B64>,
}

/// `POST /v1/retract`: the cap's publisher asks the relay to stop honouring the cap until
/// it would have expired. Proof of being the publisher is the APNs token the cap seals:
/// every member holds the cap, but only the device (and the relay) knows the token, so a
/// member can't silence another's notifications. The relay answers 202 whatever happens.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetractRequest {
    pub cap: B64,
    pub token: B64,
}

/// `GET /v1/info`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayInfo {
    /// `"rainshadow-push"`.
    pub software: String,
    pub keys: Vec<RelayKey>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayKey {
    pub key_id: u8,
    pub public_key: B64,
}

/// What the relay puts in the APNs payload next to `aps`: the sealed preview, if any.
pub const APNS_PREVIEW_FIELD: &str = "p";

#[cfg(test)]
mod tests {
    use super::*;

    fn now_ms() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
    }

    #[test]
    fn cap_round_trip() {
        let relay = KeyPair::generate();
        assert_eq!(relay.public_key().len(), PUBLIC_KEY_LEN);
        let inner = CapInner::new(vec![7; 32], ApnsEnv::Sandbox, now_ms() + 1000);
        let cap = seal_cap(3, &relay.public_key(), &inner).unwrap();
        assert_eq!(cap_key_id(&cap), Some(3));
        assert!(cap.len() <= MAX_CAP_LEN);
        assert_eq!(open_cap(&relay, &cap).unwrap(), inner);
        // Rebuilt from its seed, the key still opens it.
        let again = KeyPair::from_seed(*relay.seed());
        assert_eq!(open_cap(&again, &cap).unwrap(), inner);
    }

    #[test]
    fn caps_for_the_same_token_are_unlinkable_bytes() {
        let relay = KeyPair::generate();
        let inner = CapInner::new(vec![7; 32], ApnsEnv::Production, 1);
        let a = seal_cap(0, &relay.public_key(), &inner).unwrap();
        let b = seal_cap(0, &relay.public_key(), &inner).unwrap();
        assert_ne!(a, b);
        assert_eq!(a.len(), b.len());
    }

    #[test]
    fn cap_rejects_wrong_key_tampering_and_key_id_swap() {
        let relay = KeyPair::generate();
        let other = KeyPair::generate();
        let inner = CapInner::new(vec![1; 32], ApnsEnv::Sandbox, 1);
        let cap = seal_cap(1, &relay.public_key(), &inner).unwrap();
        assert!(open_cap(&other, &cap).is_err());
        let mut bad = cap.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert!(open_cap(&relay, &bad).is_err());
        let mut swapped = cap.clone();
        swapped[0] = 2; // key ID is bound as AAD
        assert!(open_cap(&relay, &swapped).is_err());
        assert!(open_cap(&relay, &[]).is_err());
        assert!(open_cap(&relay, &cap[..ENC_LEN]).is_err());
    }

    #[test]
    fn preview_round_trip_padding_and_clamp() {
        let k = KeyPair::generate();
        let cap = vec![7u8; 100];
        let p = Preview {
            network: "jpod".into(),
            channel: Some("#general".into()),
            sender: "orca".into(),
            text: Some("x".repeat(1000)),
            invite: false,
            ts_ms: now_ms(),
        }
        .clamp();
        assert!(p.text.as_ref().unwrap().len() <= PREVIEW_TEXT_LEN);
        assert!(p.text.as_ref().unwrap().ends_with('…'));
        let s = seal_preview(&k.public_key(), &cap, &p).unwrap();
        assert!(s.len() <= MAX_PREVIEW_LEN);
        assert_eq!(open_preview(&k, &cap, &s).unwrap(), p);
        assert!(open_preview(&KeyPair::generate(), &cap, &s).is_err());
        // Short texts of different lengths seal to the same size.
        let short = |t: &str| {
            seal_preview(
                &k.public_key(),
                &cap,
                &Preview {
                    text: Some(t.into()),
                    ..p.clone()
                },
            )
            .unwrap()
            .len()
        };
        assert_eq!(short("hi"), short("hello there"));
    }

    /// The relay can re-attach a preview to a later push for the same device. Bound to the
    /// cap it was sealed for, it doesn't open under any other cap, with the same notify key
    /// or another; and its own timestamp says whether it is recent.
    #[test]
    fn preview_is_bound_to_its_cap_and_dated() {
        let k = KeyPair::generate();
        let cap_a = vec![1u8; 1200];
        let cap_b = vec![2u8; 1200];
        let p = Preview {
            network: "jpod".into(),
            channel: None,
            sender: "orca".into(),
            text: None,
            invite: false,
            ts_ms: 1_000_000,
        };
        let s = seal_preview(&k.public_key(), &cap_a, &p).unwrap();
        assert_eq!(open_preview(&k, &cap_a, &s).unwrap(), p);
        assert!(open_preview(&k, &cap_b, &s).is_err(), "sealed for cap A, offered as B");
        assert!(open_preview(&k, &[], &s).is_err(), "the pre-binding form (empty AAD)");
        assert!(p.is_fresh(1_000_000 + PREVIEW_MAX_AGE_MS));
        assert!(p.is_fresh(1_000_000 - 60_000), "a sender's clock a little ahead");
        assert!(!p.is_fresh(1_000_000 + PREVIEW_MAX_AGE_MS + 1));
    }

    #[test]
    fn clamp_cuts_at_char_boundaries() {
        let p = Preview {
            network: "🐋".repeat(40),
            channel: None,
            sender: "a".into(),
            text: Some("é".repeat(400)),
            invite: false,
            ts_ms: 0,
        }
        .clamp();
        assert!(p.network.len() <= names::MAX_NETWORK_NAME_LEN);
        assert!(p.text.unwrap().len() <= PREVIEW_TEXT_LEN);
    }

    #[test]
    fn wakecap_shape() {
        let relay = KeyPair::generate();
        let cap = seal_cap(
            0,
            &relay.public_key(),
            &CapInner::new(vec![0; 32], ApnsEnv::Sandbox, 1),
        )
        .unwrap();
        let ok = WakeCap {
            cap: Some(cap.clone()),
            tier: PreviewTier::Activity,
            notify_pk: None,
            level: WakeLevel::Direct,
            expires_ms: 1,
            relay: "https://push.example".into(),
        };
        assert!(ok.is_valid());
        assert!(WakeCap::retract().is_valid());
        assert!(
            !WakeCap {
                relay: String::new(),
                ..ok.clone()
            }
            .is_valid()
        );
        assert!(
            !WakeCap {
                relay: "x".repeat(MAX_RELAY_URL_LEN + 1),
                ..ok.clone()
            }
            .is_valid()
        );
        let full = WakeCap {
            tier: PreviewTier::Full,
            notify_pk: Some(KeyPair::generate().public_key()),
            ..ok.clone()
        };
        assert!(full.is_valid());
        assert!(
            !WakeCap {
                notify_pk: None,
                ..full.clone()
            }
            .is_valid()
        );
        assert!(
            !WakeCap {
                notify_pk: Some(vec![0; 10]),
                ..full
            }
            .is_valid()
        );
        assert!(
            !WakeCap {
                cap: Some(vec![0; MAX_CAP_LEN + 1]),
                ..ok
            }
            .is_valid()
        );
    }

    #[test]
    fn relay_urls_normalize() {
        assert_eq!(
            normalize_relay_url(" HTTPS://Push.Example.com/ "),
            "https://push.example.com"
        );
        assert_eq!(
            normalize_relay_url("http://h:7979/Base/"),
            "http://h:7979/Base"
        );
    }

    #[test]
    fn wake_request_json() {
        let r = WakeRequest {
            cap: B64(vec![1, 2, 3]),
            preview: None,
        };
        let j = serde_json::to_string(&r).unwrap();
        assert_eq!(j, r#"{"cap":"AQID"}"#);
        assert_eq!(serde_json::from_str::<WakeRequest>(&j).unwrap(), r);
        let r = RetractRequest {
            cap: B64(vec![1, 2, 3]),
            token: B64(vec![4]),
        };
        let j = serde_json::to_string(&r).unwrap();
        assert_eq!(j, r#"{"cap":"AQID","token":"BA"}"#);
        assert_eq!(serde_json::from_str::<RetractRequest>(&j).unwrap(), r);
        assert_eq!(relay_retract_path(), "/v1/retract");
    }
}
