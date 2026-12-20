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
//!
//! A cap is sender-bound: it names a relay-only `sender_key`, and its [`WakeCap`] hands
//! each member device a slot and a token for it ([`SenderTokens`]), readable only by that
//! device. A wake must carry a valid (slot, token), and the relay rate-limits per slot, so
//! one member can't spend a cap, and dropping one member from the next cap cuts them off.

use hmac::{Hmac, Mac};
use hpke_rs::hpke_types::{AeadAlgorithm, KdfAlgorithm, KemAlgorithm};
use hpke_rs::{Hpke, HpkeKeyPair, HpkePublicKey, Mode};
use hpke_rs_libcrux::HpkeLibcrux;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use zeroize::Zeroize;

use crate::b64::B64;
use crate::{ProtoError, Result, names};

/// X-Wing public key length (draft-connolly-cfrg-xwing-kem-06).
pub const PUBLIC_KEY_LEN: usize = 1216;
/// X-Wing encapsulated secret length.
pub const ENC_LEN: usize = 1120;
/// Longest `cap` a client accepts or the relay opens: room for a [`PushAddress`] of the
/// largest shape (a Web Push endpoint of [`MAX_ENDPOINT_LEN`] with its keys) next to the
/// IDs and the sender key.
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

/// Most sender slots in one cap (one per member device in the group).
pub const MAX_SENDERS: usize = 1024;
/// Length of a sender token.
pub const SENDER_TOKEN_LEN: usize = 16;

/// Caps with a [`PushAddress`] (current).
const CAP_INFO: &[u8] = b"rainshadow/v2/wake-cap";
/// Caps from before (APNs only); opened, never sealed.
const CAP_INFO_V1: &[u8] = b"rainshadow/v1/wake-cap";
const PREVIEW_INFO: &[u8] = b"rainshadow/v1/preview";
const PREVIEW_SIG_DOMAIN: &[u8] = b"rainshadow/v1/preview-sig\0";
/// Marks a signature after the preview body (padding is zeros).
const PREVIEW_SIGNED: u8 = 1;
/// Ed25519 public key and signature lengths (the sender's MLS signature key).
pub const PREVIEW_SIGNER_LEN: usize = 32;
const PREVIEW_SIG_LEN: usize = 64;
const SENDER_TOKEN_INFO: &[u8] = b"rainshadow/v1/wake-sender";
const SENDER_SEAL_INFO: &[u8] = b"rainshadow/v1/wake-sender-seal";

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

/// Longest APNs or FCM token in a cap (APNs tokens are 32 bytes, FCM tokens about 160).
pub const MAX_PUSH_TOKEN_LEN: usize = 256;
/// Longest Web Push endpoint URL in a cap. UnifiedPush allows 1000 bytes; the ones in use
/// are under 250 (Mozilla's autopush) and the cap has room for this much next to the keys.
pub const MAX_ENDPOINT_LEN: usize = 320;
/// Web Push (RFC 8291) recipient keys: an uncompressed P-256 point and the auth secret.
pub const WEBPUSH_P256DH_LEN: usize = 65;
pub const WEBPUSH_AUTH_LEN: usize = 16;

/// Where a device is reached. Inside the sealed cap, so only the relay sees it; the
/// relay's rate table, bad-address pause and the publisher's retraction proof all key on
/// [`PushAddress::key`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PushAddress {
    /// iOS: APNs device token and environment.
    Apns { token: Vec<u8>, env: ApnsEnv },
    /// Android with Google Play services: an FCM registration token.
    Fcm { token: String },
    /// Android through UnifiedPush (or any Web Push client): the push resource URL
    /// (RFC 8030) and the recipient's RFC 8291 keys. The relay encrypts each push to
    /// `p256dh` / `auth` and signs the request with its VAPID key (RFC 8292).
    WebPush {
        endpoint: String,
        p256dh: Vec<u8>,
        auth: Vec<u8>,
    },
}

impl PushAddress {
    pub fn apns(token: Vec<u8>, env: ApnsEnv) -> Self {
        Self::Apns { token, env }
    }

    /// `apns` | `fcm` | `webpush` (logs, settings; never the address itself).
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Apns { .. } => "apns",
            Self::Fcm { .. } => "fcm",
            Self::WebPush { .. } => "webpush",
        }
    }

    /// The bytes that identify the device at the relay: the APNs or FCM token, or the Web
    /// Push endpoint. Known to the device and the relay only (and, for Web Push, the push
    /// server), never to other members, so presenting them proves the publisher
    /// (`POST /v1/retract`).
    pub fn key(&self) -> &[u8] {
        match self {
            Self::Apns { token, .. } => token,
            Self::Fcm { token } => token.as_bytes(),
            Self::WebPush { endpoint, .. } => endpoint.as_bytes(),
        }
    }

    /// Shape check: lengths, and an `https` endpoint. Clients refuse bad settings, the relay
    /// ignores a cap that fails it.
    pub fn is_valid(&self) -> bool {
        match self {
            Self::Apns { token, .. } => !token.is_empty() && token.len() <= MAX_PUSH_TOKEN_LEN,
            Self::Fcm { token } => {
                !token.is_empty()
                    && token.len() <= MAX_PUSH_TOKEN_LEN
                    && token.bytes().all(|b| b.is_ascii_graphic())
            }
            Self::WebPush { endpoint, p256dh, auth } => {
                endpoint.len() <= MAX_ENDPOINT_LEN
                    && endpoint.starts_with("https://")
                    && endpoint.len() > "https://".len()
                    && endpoint.bytes().all(|b| b.is_ascii_graphic())
                    && p256dh.len() == WEBPUSH_P256DH_LEN
                    && p256dh[0] == 4
                    && auth.len() == WEBPUSH_AUTH_LEN
            }
        }
    }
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
    /// Each member device's slot and token for this cap; `Some` iff `cap` is. A device
    /// without a slot can't wake me through this cap.
    pub senders: Option<SenderTokens>,
}

/// The sender slots of one cap ([`issue_sender_tokens`]). Slot `i` is `slots[i]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SenderTokens {
    /// Fresh X25519 public key of this issue.
    pub epk: [u8; 32],
    pub slots: Vec<SenderSlot>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SenderSlot {
    /// The first 8 bytes of the device's wake sender key ([`SenderKey`]): which device the
    /// slot is for.
    pub hint: [u8; 8],
    /// The slot's token, masked with a pad only that device can compute.
    pub sealed: [u8; SENDER_TOKEN_LEN],
}

/// Longest relay URL in a [`WakeCap`].
pub const MAX_RELAY_URL_LEN: usize = 256;

impl WakeCap {
    /// Shape check (receivers drop a cap that fails it; senders never build one).
    /// Expiry against the clock is the caller's job.
    pub fn is_valid(&self) -> bool {
        match &self.cap {
            None => self.senders.is_none(),
            Some(c) => {
                self.senders
                    .as_ref()
                    .is_some_and(|s| s.slots.len() <= MAX_SENDERS)
                    && c.len() <= MAX_CAP_LEN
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
            senders: None,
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
    pub address: PushAddress,
    pub expires_ms: u64,
    /// Random per cap: the key of its sender tokens ([`sender_token`]). Only the publisher
    /// and the relay know it.
    pub sender_key: [u8; 32],
}

/// The layout before [`PushAddress`] (caps sealed with info `rainshadow/v1/wake-cap`, APNs
/// only). The relay still opens these; clients no longer seal them.
#[derive(Serialize, Deserialize)]
struct CapInnerV1 {
    cap_id: [u8; 16],
    apns_token: Vec<u8>,
    apns_env: ApnsEnv,
    expires_ms: u64,
    sender_key: [u8; 32],
}

impl From<CapInnerV1> for CapInner {
    fn from(v: CapInnerV1) -> Self {
        Self {
            cap_id: v.cap_id,
            address: PushAddress::Apns { token: v.apns_token, env: v.apns_env },
            expires_ms: v.expires_ms,
            sender_key: v.sender_key,
        }
    }
}

impl CapInner {
    pub fn new(address: PushAddress, expires_ms: u64) -> Self {
        let mut cap_id = [0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut cap_id);
        let mut sender_key = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut sender_key);
        Self {
            cap_id,
            address,
            expires_ms,
            sender_key,
        }
    }

    /// The token of sender slot `slot` of this cap.
    pub fn sender_token(&self, slot: u16) -> [u8; SENDER_TOKEN_LEN] {
        sender_token(&self.sender_key, &self.cap_id, slot)
    }
}

/// `HMAC-SHA256(sender_key, "rainshadow/v1/wake-sender" ‖ cap_id ‖ slot)`, first 16 bytes.
pub fn sender_token(sender_key: &[u8; 32], cap_id: &[u8; 16], slot: u16) -> [u8; SENDER_TOKEN_LEN] {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(sender_key).expect("HMAC takes any key length");
    mac.update(SENDER_TOKEN_INFO);
    mac.update(cap_id);
    mac.update(&slot.to_be_bytes());
    let full = mac.finalize().into_bytes();
    let mut out = [0u8; SENDER_TOKEN_LEN];
    out.copy_from_slice(&full[..SENDER_TOKEN_LEN]);
    out
}

/// A device's wake sender key in one group: an X25519 key pair from a 32-byte seed. Its
/// public half goes to the group (`AppBody::WakeSender`); publishers mask this device's
/// token so only the seed unmasks it. Classical, unlike the rest of §8.9: it guards a
/// rate-limit credential that lives at most a cap's lifetime, inside MLS.
pub struct SenderKey(x25519_dalek::StaticSecret);

impl SenderKey {
    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self(x25519_dalek::StaticSecret::from(seed))
    }

    pub fn public(&self) -> [u8; 32] {
        x25519_dalek::PublicKey::from(&self.0).to_bytes()
    }
}

/// The pad that masks slot `slot`'s token: HKDF-SHA256 of the X25519 shared secret, salted
/// with both public keys. `None` for a non-contributory exchange (a low-order key).
fn sender_pad(shared: x25519_dalek::SharedSecret, epk: &[u8; 32], pk: &[u8; 32], slot: u16) -> Option<[u8; SENDER_TOKEN_LEN]> {
    if !shared.was_contributory() {
        return None;
    }
    let mut salt = [0u8; 64];
    salt[..32].copy_from_slice(epk);
    salt[32..].copy_from_slice(pk);
    let hk = hkdf::Hkdf::<Sha256>::new(Some(&salt), shared.as_bytes());
    let mut info = SENDER_SEAL_INFO.to_vec();
    info.extend_from_slice(&slot.to_be_bytes());
    let mut pad = [0u8; SENDER_TOKEN_LEN];
    hk.expand(&info, &mut pad).expect("16 bytes is a valid HKDF length");
    Some(pad)
}

/// Give each device in `recipients` (their [`SenderKey`] public keys) a slot of `inner`'s
/// cap, in order: slot `i` is `recipients[i]`. Keys that make no shared secret (low order)
/// get a slot nobody can unmask.
pub fn issue_sender_tokens(inner: &CapInner, recipients: &[[u8; 32]]) -> Result<SenderTokens> {
    if recipients.len() > MAX_SENDERS {
        return Err(ProtoError::TooLarge);
    }
    let e = x25519_dalek::StaticSecret::random_from_rng(rand::rngs::OsRng);
    let epk = x25519_dalek::PublicKey::from(&e).to_bytes();
    let slots = recipients
        .iter()
        .enumerate()
        .map(|(i, pk)| {
            let slot = i as u16;
            let shared = e.diffie_hellman(&x25519_dalek::PublicKey::from(*pk));
            let mut sealed = inner.sender_token(slot);
            match sender_pad(shared, &epk, pk, slot) {
                Some(pad) => sealed.iter_mut().zip(pad).for_each(|(t, p)| *t ^= p),
                None => rand::rngs::OsRng.fill_bytes(&mut sealed),
            }
            let mut hint = [0u8; 8];
            hint.copy_from_slice(&pk[..8]);
            SenderSlot { hint, sealed }
        })
        .collect();
    Ok(SenderTokens { epk, slots })
}

/// The token in slot `slot` of an issue with ephemeral key `epk`, unmasked with `key` (the
/// slot's holder: a device, or a webhook's wake key held by the server, SPEC §8.12).
pub fn unmask_sender_token(key: &SenderKey, epk: &[u8; 32], slot: u16, sealed: &[u8; SENDER_TOKEN_LEN]) -> Option<[u8; SENDER_TOKEN_LEN]> {
    let pk = key.public();
    let shared = key.0.diffie_hellman(&x25519_dalek::PublicKey::from(*epk));
    let pad = sender_pad(shared, epk, &pk, slot)?;
    let mut token = *sealed;
    token.iter_mut().zip(pad).for_each(|(t, p)| *t ^= p);
    Some(token)
}

/// My slot and token in `senders`, if the publisher gave me one.
pub fn claim_sender_token(key: &SenderKey, senders: &SenderTokens) -> Option<(u16, [u8; SENDER_TOKEN_LEN])> {
    let pk = key.public();
    let slot = senders.slots.iter().position(|s| s.hint == pk[..8])?;
    let slot = u16::try_from(slot).ok()?;
    let shared = key.0.diffie_hellman(&x25519_dalek::PublicKey::from(senders.epk));
    let pad = sender_pad(shared, &senders.epk, &pk, slot)?;
    let mut token = senders.slots[slot as usize].sealed;
    token.iter_mut().zip(pad).for_each(|(t, p)| *t ^= p);
    Some((slot, token))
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

/// HPKE base-mode seal to an X-Wing public key: `enc ‖ ct`. Shared with `crate::hook`.
pub(crate) fn hpke_seal(pk: &[u8], info: &[u8], aad: &[u8], pt: &[u8]) -> Result<Vec<u8>> {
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

/// The inverse of [`hpke_seal`].
pub(crate) fn hpke_open(key: &KeyPair, info: &[u8], aad: &[u8], sealed: &[u8]) -> Result<Vec<u8>> {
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
    out.extend(hpke_seal(relay_pk, CAP_INFO, &[key_id], &pt)?);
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
    // The info string tells the layouts apart: a cap opens under exactly one of them.
    if let Ok(pt) = hpke_open(key, CAP_INFO, &[key_id], sealed) {
        return postcard::from_bytes(&pt).map_err(|e| ProtoError::Encoding(e.to_string()));
    }
    let pt = hpke_open(key, CAP_INFO_V1, &[key_id], sealed)?;
    postcard::from_bytes::<CapInnerV1>(&pt)
        .map(CapInner::from)
        .map_err(|e| ProtoError::Encoding(e.to_string()))
}

/// Seal a v1-layout cap: what clients before `PushAddress` publish and relays must keep
/// opening until those clients are gone. Tests only.
#[doc(hidden)]
pub fn seal_cap_v1(key_id: u8, relay_pk: &[u8], inner: &CapInner) -> Result<Vec<u8>> {
    let PushAddress::Apns { token, env } = &inner.address else {
        return Err(ProtoError::Encoding("v1 caps are APNs only".into()));
    };
    let v1 = CapInnerV1 {
        cap_id: inner.cap_id,
        apns_token: token.clone(),
        apns_env: *env,
        expires_ms: inner.expires_ms,
        sender_key: inner.sender_key,
    };
    let pt = postcard::to_stdvec(&v1).map_err(|e| ProtoError::Encoding(e.to_string()))?;
    let mut out = vec![key_id];
    out.extend(hpke_seal(relay_pk, CAP_INFO_V1, &[key_id], &pt)?);
    Ok(out)
}

/// Seal a preview to a recipient's notify key, bound to the recipient's wake `cap` (the
/// sealed bytes from their `WakeCap`, as associated data): a preview sealed for one cap
/// never opens under another, even with the same notify key. The plaintext is padded to
/// a multiple of 64 bytes so sizes say little about the text. Unsigned: openers that check
/// signatures (the iOS extension) show the generic text for it; senders use
/// [`seal_signed_preview`].
pub fn seal_preview(notify_pk: &[u8], cap: &[u8], preview: &Preview) -> Result<Vec<u8>> {
    seal_preview_body(notify_pk, cap, preview, None)
}

/// [`seal_preview`], signed by the sender with the Ed25519 key of its MLS leaf (#16).
/// `sign` signs the bytes it is given with the key whose public half is `signer`; it
/// signs [`preview_sig_message`] for this cap and body. The recipient checks the signature
/// against the leaves of the group the cap was published in, so a member can't post a
/// preview in someone else's name.
pub fn seal_signed_preview(
    notify_pk: &[u8],
    cap: &[u8],
    preview: &Preview,
    signer: &[u8; PREVIEW_SIGNER_LEN],
    sign: impl Fn(&[u8]) -> Option<Vec<u8>>,
) -> Result<Vec<u8>> {
    seal_preview_body(notify_pk, cap, preview, Some((signer, &sign)))
}

type Sign<'a> = (&'a [u8; PREVIEW_SIGNER_LEN], &'a dyn Fn(&[u8]) -> Option<Vec<u8>>);

fn seal_preview_body(notify_pk: &[u8], cap: &[u8], preview: &Preview, sign: Option<Sign<'_>>) -> Result<Vec<u8>> {
    let body = postcard::to_stdvec(preview).map_err(|e| ProtoError::Encoding(e.to_string()))?;
    let mut pt = (body.len() as u16).to_be_bytes().to_vec();
    pt.extend_from_slice(&body);
    if let Some((signer, f)) = sign {
        let sig = f(&preview_sig_message(cap, &body)).ok_or(ProtoError::Seal)?;
        if sig.len() != PREVIEW_SIG_LEN {
            return Err(ProtoError::Seal);
        }
        pt.push(PREVIEW_SIGNED);
        pt.extend_from_slice(signer);
        pt.extend_from_slice(&sig);
    }
    pt.resize(pt.len().div_ceil(64) * 64, 0);
    let out = hpke_seal(notify_pk, PREVIEW_INFO, cap, &pt)?;
    if out.len() > MAX_PREVIEW_LEN {
        return Err(ProtoError::TooLarge);
    }
    Ok(out)
}

/// A short, stable name for a cap (`SHA-256(domain ‖ cap)[..16]`): how a device's
/// stored rosters say which of its caps (so which group) they belong to.
pub fn cap_ref(cap: &[u8]) -> [u8; 16] {
    use sha2::Digest;
    let mut h = Sha256::new();
    h.update(b"rainshadow/v1/cap-ref\0");
    h.update(cap);
    h.finalize()[..16].try_into().expect("16 of 32")
}

/// What a preview's sender signs: a domain, the recipient's cap and the preview body
/// (`postcard(Preview)`). The cap ties the signature to the recipient and the group.
pub fn preview_sig_message(cap: &[u8], body: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(PREVIEW_SIG_DOMAIN.len() + 4 + cap.len() + body.len());
    m.extend_from_slice(PREVIEW_SIG_DOMAIN);
    m.extend_from_slice(&(cap.len() as u32).to_be_bytes());
    m.extend_from_slice(cap);
    m.extend_from_slice(body);
    m
}

/// An opened preview, and who signed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenedPreview {
    pub preview: Preview,
    /// The Ed25519 key whose valid signature it carries; `None` if unsigned. Whose key it
    /// is, is the opener's question (a leaf of the cap's group, SPEC §8.9).
    pub signer: Option<[u8; PREVIEW_SIGNER_LEN]>,
}

/// Open a preview sealed to `key` for `cap` (the recipient's own published cap bytes). A
/// signature that is there but doesn't verify is an error. Freshness is the caller's call
/// ([`Preview::is_fresh`]).
pub fn open_preview(key: &KeyPair, cap: &[u8], sealed: &[u8]) -> Result<OpenedPreview> {
    if sealed.len() > MAX_PREVIEW_LEN {
        return Err(ProtoError::TooLarge);
    }
    let pt = hpke_open(key, PREVIEW_INFO, cap, sealed)?;
    let n = u16::from_be_bytes(
        pt.get(..2)
            .ok_or(ProtoError::Seal)?
            .try_into()
            .expect("2 bytes"),
    ) as usize;
    let body = pt.get(2..2 + n).ok_or(ProtoError::Seal)?;
    let preview: Preview = postcard::from_bytes(body).map_err(|e| ProtoError::Encoding(e.to_string()))?;
    let rest = &pt[2 + n..];
    let signer = match rest.first() {
        Some(&PREVIEW_SIGNED) => {
            let pk: [u8; PREVIEW_SIGNER_LEN] = rest
                .get(1..1 + PREVIEW_SIGNER_LEN)
                .ok_or(ProtoError::Seal)?
                .try_into()
                .expect("32 bytes");
            let sig: [u8; PREVIEW_SIG_LEN] = rest
                .get(1 + PREVIEW_SIGNER_LEN..1 + PREVIEW_SIGNER_LEN + PREVIEW_SIG_LEN)
                .ok_or(ProtoError::Seal)?
                .try_into()
                .expect("64 bytes");
            ed25519_dalek::VerifyingKey::from_bytes(&pk)
                .map_err(|_| ProtoError::Seal)?
                .verify_strict(&preview_sig_message(cap, body), &ed25519_dalek::Signature::from_bytes(&sig))
                .map_err(|_| ProtoError::Seal)?;
            Some(pk)
        }
        _ => None,
    };
    Ok(OpenedPreview { preview, signer })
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
    /// The waker's slot in the cap and its token ([`claim_sender_token`]); the relay drops
    /// a wake whose token doesn't match and limits wakes per slot.
    pub sender: u16,
    pub token: B64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<B64>,
}

/// `POST /v1/retract`: the cap's publisher asks the relay to stop honouring the cap until
/// it would have expired. Proof of being the publisher is the address the cap seals
/// ([`PushAddress::key`]): every member holds the cap, but only the device (and the relay)
/// knows the token or endpoint, so a member can't silence another's notifications. The
/// relay answers 202 whatever happens.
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
    /// The relay's VAPID public key (RFC 8292; an uncompressed P-256 point), when it sends
    /// Web Push: what an Android app registers with its UnifiedPush distributor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vapid: Option<B64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayKey {
    pub key_id: u8,
    pub public_key: B64,
}

/// What the relay puts in the push next to the platform's own fields (APNs: beside `aps`;
/// FCM: the `data` map; Web Push: the encrypted JSON body): the sealed preview, if any.
pub const APNS_PREVIEW_FIELD: &str = "p";
/// How many wakes a folded (content-free, collapsing) push stands for, when more than one.
pub const APNS_COUNT_FIELD: &str = "n";
/// `true` on the push that hit a sender's or the device's limit: more messages are waiting
/// and nothing more arrives from that sender (or at all) for the pause (SPEC §8.9).
pub const APNS_PAUSED_FIELD: &str = "paused";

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
        let inner = CapInner::new(PushAddress::apns(vec![7; 32], ApnsEnv::Sandbox), now_ms() + 1000);
        let cap = seal_cap(3, &relay.public_key(), &inner).unwrap();
        assert_eq!(cap_key_id(&cap), Some(3));
        assert!(cap.len() <= MAX_CAP_LEN);
        assert_eq!(open_cap(&relay, &cap).unwrap(), inner);
        // Rebuilt from its seed, the key still opens it.
        let again = KeyPair::from_seed(*relay.seed());
        assert_eq!(open_cap(&again, &cap).unwrap(), inner);
    }

    #[test]
    fn relay_still_opens_v1_caps() {
        let relay = KeyPair::generate();
        let inner = CapInner::new(PushAddress::apns(vec![7; 32], ApnsEnv::Production), 5);
        let v1 = seal_cap_v1(2, &relay.public_key(), &inner).unwrap();
        assert_eq!(open_cap(&relay, &v1).unwrap(), inner);
        let v2 = seal_cap(2, &relay.public_key(), &inner).unwrap();
        assert_eq!(open_cap(&relay, &v2).unwrap(), inner);
        assert_ne!(v1, v2);
    }

    #[test]
    fn largest_addresses_fit_a_cap() {
        let relay = KeyPair::generate();
        let web = PushAddress::WebPush {
            endpoint: format!("https://{}", "x".repeat(MAX_ENDPOINT_LEN - 8)),
            p256dh: vec![4; WEBPUSH_P256DH_LEN],
            auth: vec![9; WEBPUSH_AUTH_LEN],
        };
        assert!(web.is_valid());
        for addr in [
            web,
            PushAddress::Fcm { token: "f".repeat(MAX_PUSH_TOKEN_LEN) },
            PushAddress::apns(vec![1; MAX_PUSH_TOKEN_LEN], ApnsEnv::Production),
        ] {
            let inner = CapInner::new(addr, u64::MAX);
            let cap = seal_cap(0, &relay.public_key(), &inner).unwrap();
            assert!(cap.len() <= MAX_CAP_LEN, "{} bytes for {}", cap.len(), inner.address.kind());
            assert_eq!(open_cap(&relay, &cap).unwrap(), inner);
        }
    }

    #[test]
    fn address_shapes() {
        assert!(!PushAddress::apns(vec![], ApnsEnv::Sandbox).is_valid());
        assert!(!PushAddress::Fcm { token: "a b".into() }.is_valid());
        assert!(PushAddress::Fcm { token: "abc:def-ghi_jkl".into() }.is_valid());
        let ok = PushAddress::WebPush { endpoint: "https://ntfy.sh/upAbc".into(), p256dh: vec![4; 65], auth: vec![0; 16] };
        assert!(ok.is_valid());
        assert_eq!(ok.key(), b"https://ntfy.sh/upAbc");
        assert!(!PushAddress::WebPush { endpoint: "http://ntfy.sh/upAbc".into(), p256dh: vec![4; 65], auth: vec![0; 16] }.is_valid());
        assert!(!PushAddress::WebPush { endpoint: "https://ntfy.sh/upAbc".into(), p256dh: vec![2; 65], auth: vec![0; 16] }.is_valid());
        assert!(!PushAddress::WebPush { endpoint: "https://ntfy.sh/upAbc".into(), p256dh: vec![4; 33], auth: vec![0; 16] }.is_valid());
        assert!(!PushAddress::WebPush { endpoint: "https://".into(), p256dh: vec![4; 65], auth: vec![0; 16] }.is_valid());
    }

    #[test]
    fn caps_for_the_same_token_are_unlinkable_bytes() {
        let relay = KeyPair::generate();
        let inner = CapInner::new(PushAddress::apns(vec![7; 32], ApnsEnv::Production), 1);
        let a = seal_cap(0, &relay.public_key(), &inner).unwrap();
        let b = seal_cap(0, &relay.public_key(), &inner).unwrap();
        assert_ne!(a, b);
        assert_eq!(a.len(), b.len());
    }

    #[test]
    fn cap_rejects_wrong_key_tampering_and_key_id_swap() {
        let relay = KeyPair::generate();
        let other = KeyPair::generate();
        let inner = CapInner::new(PushAddress::apns(vec![1; 32], ApnsEnv::Sandbox), 1);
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
        assert_eq!(open_preview(&k, &cap, &s).unwrap(), OpenedPreview { preview: p.clone(), signer: None });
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
        assert_eq!(open_preview(&k, &cap_a, &s).unwrap().preview, p);
        assert!(open_preview(&k, &cap_b, &s).is_err(), "sealed for cap A, offered as B");
        assert!(open_preview(&k, &[], &s).is_err(), "the pre-binding form (empty AAD)");
        assert!(p.is_fresh(1_000_000 + PREVIEW_MAX_AGE_MS));
        assert!(p.is_fresh(1_000_000 - 60_000), "a sender's clock a little ahead");
        assert!(!p.is_fresh(1_000_000 + PREVIEW_MAX_AGE_MS + 1));
    }

    /// #16: a sender signs its preview with its leaf's Ed25519 key, over the recipient's
    /// cap and the body. The opener learns the signer; a bad signature doesn't open, and a
    /// signature for one cap doesn't carry to another.
    #[test]
    fn signed_preview_names_its_signer() {
        use ed25519_dalek::{Signer as _, SigningKey};
        let k = KeyPair::generate();
        let sk = SigningKey::from_bytes(&[9; 32]);
        let pk = sk.verifying_key().to_bytes();
        let cap = vec![4u8; 1200];
        let p = Preview {
            network: "jpod".into(),
            channel: Some("#general".into()),
            sender: "orca".into(),
            text: Some("x".repeat(PREVIEW_TEXT_LEN)),
            invite: false,
            ts_ms: now_ms(),
        };
        let sign = |m: &[u8]| Some(sk.sign(m).to_bytes().to_vec());
        let s = seal_signed_preview(&k.public_key(), &cap, &p, &pk, sign).unwrap();
        assert!(s.len() <= MAX_PREVIEW_LEN, "a full-length signed preview fits");
        let o = open_preview(&k, &cap, &s).unwrap();
        assert_eq!(o, OpenedPreview { preview: p.clone(), signer: Some(pk) });
        // Claiming someone else's key: the signature doesn't verify, so it doesn't open.
        let other = SigningKey::from_bytes(&[8; 32]).verifying_key().to_bytes();
        let s = seal_signed_preview(&k.public_key(), &cap, &p, &other, sign).unwrap();
        assert!(open_preview(&k, &cap, &s).is_err());
        // A signature over another cap's message.
        let s = seal_signed_preview(&k.public_key(), &cap, &p, &pk, |_| {
            Some(sk.sign(&preview_sig_message(&[5u8; 1200], &postcard::to_stdvec(&p).unwrap())).to_bytes().to_vec())
        })
        .unwrap();
        assert!(open_preview(&k, &cap, &s).is_err());
        // Unsigned previews still open, with no signer.
        let s = seal_preview(&k.public_key(), &cap, &p).unwrap();
        assert_eq!(open_preview(&k, &cap, &s).unwrap().signer, None);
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
            &CapInner::new(PushAddress::apns(vec![0; 32], ApnsEnv::Sandbox), 1),
        )
        .unwrap();
        let ok = WakeCap {
            cap: Some(cap.clone()),
            tier: PreviewTier::Activity,
            notify_pk: None,
            level: WakeLevel::Direct,
            expires_ms: 1,
            relay: "https://push.example".into(),
            senders: Some(SenderTokens { epk: [9; 32], slots: vec![] }),
        };
        assert!(ok.is_valid());
        assert!(WakeCap::retract().is_valid());
        assert!(!WakeCap { senders: None, ..ok.clone() }.is_valid(), "a cap needs its sender slots");
        let slot = SenderSlot { hint: [0; 8], sealed: [0; SENDER_TOKEN_LEN] };
        assert!(
            !WakeCap {
                senders: Some(SenderTokens { epk: [9; 32], slots: vec![slot; MAX_SENDERS + 1] }),
                ..ok.clone()
            }
            .is_valid()
        );
        assert!(
            !WakeCap { senders: ok.senders.clone(), ..WakeCap::retract() }.is_valid(),
            "a retraction carries no slots"
        );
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

    /// Each device unmasks only its own slot's token, which matches what the relay computes
    /// from the cap; another device's seed, or a device without a slot, gets nothing.
    #[test]
    fn sender_tokens_reach_only_their_device() {
        let inner = CapInner::new(PushAddress::apns(vec![1; 32], ApnsEnv::Sandbox), 1);
        let keys: Vec<SenderKey> = (1..=3u8).map(|i| SenderKey::from_seed([i; 32])).collect();
        let pks: Vec<[u8; 32]> = keys[..2].iter().map(SenderKey::public).collect();
        let s = issue_sender_tokens(&inner, &pks).unwrap();
        assert_eq!(s.slots.len(), 2);
        for (i, k) in keys[..2].iter().enumerate() {
            let (slot, token) = claim_sender_token(k, &s).expect("issued a slot");
            assert_eq!(slot, i as u16);
            assert_eq!(token, inner.sender_token(slot));
        }
        assert!(claim_sender_token(&keys[2], &s).is_none(), "no slot for a device left out");
        // Masked: the sealed bytes aren't the token, and a slot's pad differs per device.
        assert_ne!(s.slots[0].sealed, inner.sender_token(0));
        let mut stolen = s.clone();
        stolen.slots[0].hint = s.slots[1].hint;
        let (_, t) = claim_sender_token(&keys[1], &stolen).unwrap();
        assert_ne!(t, inner.sender_token(0), "slot 0's token doesn't unmask under device 1's key");
        // Tokens are bound to the cap: another cap's key gives other tokens.
        let other = CapInner::new(PushAddress::apns(vec![1; 32], ApnsEnv::Sandbox), 1);
        assert_ne!(other.sender_token(0), inner.sender_token(0));
        assert!(issue_sender_tokens(&inner, &vec![[1; 32]; MAX_SENDERS + 1]).is_err());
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
            sender: 2,
            token: B64(vec![5]),
            preview: None,
        };
        let j = serde_json::to_string(&r).unwrap();
        assert_eq!(j, r#"{"cap":"AQID","sender":2,"token":"BQ"}"#);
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
