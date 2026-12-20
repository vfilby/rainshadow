//! Notifications (SPEC §8.9) over the C ABI.
//!
//! These shapes stay here rather than in `rainshadow-dto`: notify seeds are secrets, and
//! they have to reach Swift, which keeps them in a keychain group shared with the
//! Notification Service Extension. That is the one place a secret crosses the bridge. The
//! extension opens previews with [`open_preview`] (`rs_open_preview`), without a core, and
//! shows one only if a device in the cap's roster (`push_rosters`) signed it (#16).

use rainshadow_core::push::{NetworkPush, PushRoster, PushSettings, RosterMember};
use rainshadow_dto::{ErrorDto, network_from_str, network_to_str};
use rainshadow_proto::b64;
use rainshadow_proto::wake::{ApnsEnv, KeyPair, PreviewTier, PushAddress, WakeLevel};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use crate::state::R;

fn tier_from(s: &str) -> R<PreviewTier> {
    match s {
        "activity" => Ok(PreviewTier::Activity),
        "where" => Ok(PreviewTier::Where),
        "full" => Ok(PreviewTier::Full),
        _ => Err(ErrorDto::invalid(format!("unknown preview tier {s:?}"))),
    }
}

fn tier_str(t: PreviewTier) -> &'static str {
    match t {
        PreviewTier::Activity => "activity",
        PreviewTier::Where => "where",
        PreviewTier::Full => "full",
    }
}

fn level_from(s: &str) -> R<WakeLevel> {
    match s {
        "all" => Ok(WakeLevel::All),
        "direct" => Ok(WakeLevel::Direct),
        _ => Err(ErrorDto::invalid(format!("unknown wake level {s:?}"))),
    }
}

fn level_str(l: WakeLevel) -> &'static str {
    match l {
        WakeLevel::All => "all",
        WakeLevel::Direct => "direct",
    }
}

/// `set_push` argument (camelCase like every argument). Exactly one address: `apnsToken`
/// with `apnsEnv` (iOS), `fcmToken` (Android with Google Play services) or `webPush`
/// (Android through UnifiedPush).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PushIn {
    pub relay_url: String,
    pub relay_key_id: u8,
    /// Base64url.
    pub relay_public_key: String,
    /// Hex, as iOS hands it out.
    #[serde(default)]
    pub apns_token: Option<String>,
    /// `sandbox` | `production`.
    #[serde(default)]
    pub apns_env: Option<String>,
    /// The FCM registration token, as Firebase hands it out.
    #[serde(default)]
    pub fcm_token: Option<String>,
    #[serde(default)]
    pub web_push: Option<WebPushIn>,
    /// `activity` | `where` | `full`.
    pub tier: String,
    /// `all` | `direct`.
    pub level: String,
}

/// A Web Push registration (RFC 8030 / RFC 8291), as a UnifiedPush distributor hands it
/// to the app: the endpoint URL, the app's P-256 public key and auth secret (base64url).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WebPushIn {
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
}

impl PushIn {
    pub fn into_settings(self) -> R<PushSettings> {
        let hex = |s: &str| -> R<Vec<u8>> {
            if !s.len().is_multiple_of(2) {
                return Err(ErrorDto::invalid("APNs token isn't hex"));
            }
            (0..s.len())
                .step_by(2)
                .map(|i| {
                    u8::from_str_radix(&s[i..i + 2], 16)
                        .map_err(|_| ErrorDto::invalid("APNs token isn't hex"))
                })
                .collect()
        };
        let address = match (self.apns_token, self.fcm_token, self.web_push) {
            (Some(token), None, None) => PushAddress::Apns {
                token: hex(&token)?,
                env: match self.apns_env.as_deref() {
                    Some("sandbox") => ApnsEnv::Sandbox,
                    Some("production") => ApnsEnv::Production,
                    Some(e) => return Err(ErrorDto::invalid(format!("unknown APNs environment {e:?}"))),
                    None => return Err(ErrorDto::invalid("apnsToken needs apnsEnv")),
                },
            },
            (None, Some(token), None) => PushAddress::Fcm { token },
            (None, None, Some(w)) => PushAddress::WebPush {
                endpoint: w.endpoint,
                p256dh: b64::decode(&w.p256dh).map_err(|_| ErrorDto::invalid("p256dh isn't base64url"))?,
                auth: b64::decode(&w.auth).map_err(|_| ErrorDto::invalid("auth isn't base64url"))?,
            },
            _ => return Err(ErrorDto::invalid("set_push takes exactly one of apnsToken, fcmToken, webPush")),
        };
        if !address.is_valid() {
            return Err(ErrorDto::invalid(format!("bad {} address", address.kind())));
        }
        Ok(PushSettings {
            relay_url: self.relay_url,
            relay_key_id: self.relay_key_id,
            relay_public_key: b64::decode(&self.relay_public_key)
                .map_err(|_| ErrorDto::invalid("relay public key isn't base64url"))?,
            address,
            tier: tier_from(&self.tier)?,
            level: level_from(&self.level)?,
        })
    }
}

/// `set_network_push` argument.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NetworkPushIn {
    pub enabled: bool,
    pub tier: String,
    pub level: String,
}

impl NetworkPushIn {
    pub fn into_push(self) -> R<NetworkPush> {
        Ok(NetworkPush {
            enabled: self.enabled,
            tier: tier_from(&self.tier)?,
            level: level_from(&self.level)?,
        })
    }
}

/// `push_settings` result. No token, no keys: what Settings shows.
#[derive(Serialize)]
pub struct PushOut {
    pub enabled: bool,
    pub relay_url: Option<String>,
    /// `apns` | `fcm` | `webpush` when enabled.
    pub transport: Option<&'static str>,
    pub tier: &'static str,
    pub level: &'static str,
    pub networks: Vec<NetworkPushOut>,
}

#[derive(Serialize)]
pub struct NetworkPushOut {
    pub network: String,
    pub enabled: bool,
    pub tier: &'static str,
    pub level: &'static str,
}

pub fn settings_out(
    (s, nets): (
        Option<PushSettings>,
        Vec<(rainshadow_core::NetworkId, NetworkPush)>,
    ),
) -> PushOut {
    PushOut {
        enabled: s.is_some(),
        relay_url: s.as_ref().map(|s| s.relay_url.clone()),
        transport: s.as_ref().map(|s| s.address.kind()),
        tier: tier_str(s.as_ref().map_or(PreviewTier::Activity, |s| s.tier)),
        level: level_str(s.as_ref().map_or(WakeLevel::Direct, |s| s.level)),
        networks: nets
            .into_iter()
            .map(|(n, p)| NetworkPushOut {
                network: network_to_str(&n),
                enabled: p.enabled,
                tier: tier_str(p.tier),
                level: level_str(p.level),
            })
            .collect(),
    }
}

pub fn network(s: &str) -> R<rainshadow_core::NetworkId> {
    network_from_str(s)
}

/// One entry of `push_rosters`: which cap (base64url of its `cap_ref`), the names to show,
/// and the devices (Ed25519 keys, base64url) that may sign previews sealed for it.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RosterOut {
    pub cap_ref: String,
    pub network: String,
    pub channel: Option<String>,
    pub members: Vec<RosterMemberOut>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RosterMemberOut {
    pub key: String,
    pub nick: String,
}

impl From<&PushRoster> for RosterOut {
    fn from(r: &PushRoster) -> Self {
        RosterOut {
            cap_ref: b64::encode(&r.cap_ref),
            network: r.network.clone(),
            channel: r.channel.clone(),
            members: r
                .members
                .iter()
                .map(|m| RosterMemberOut { key: b64::encode(&m.key), nick: m.nick.clone() })
                .collect(),
        }
    }
}

impl RosterOut {
    fn into_roster(self) -> R<PushRoster> {
        let bad = || ErrorDto::invalid("bad roster");
        Ok(PushRoster {
            cap_ref: b64::decode_array::<16>(&self.cap_ref).map_err(|_| bad())?,
            network: self.network,
            channel: self.channel,
            members: self
                .members
                .into_iter()
                .map(|m| Ok(RosterMember { key: b64::decode(&m.key).map_err(|_| bad())?, nick: m.nick }))
                .collect::<R<_>>()?,
        })
    }
}

/// One entry of `push_notify_keys`: the published cap and the notify seed, base64url.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyIn {
    cap: String,
    seed: String,
}

impl Zeroize for KeyIn {
    fn zeroize(&mut self) {
        self.cap.zeroize();
        self.seed.zeroize();
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// What the extension shows.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct PreviewOut {
    pub network: String,
    pub channel: Option<String>,
    pub sender: String,
    pub text: Option<String>,
    pub invite: bool,
}

/// Try every notify key on the sealed preview, each with its own cap as associated data;
/// the first that opens it wins. A preview that opens but is older than
/// [`rainshadow_proto::wake::PREVIEW_MAX_AGE_MS`] is refused (`stale`): the relay keeps
/// the latest sealed preview per device and could re-attach it to a later push
/// (SPEC §8.9). One that no device in its cap's roster signed is refused (`unverified`):
/// every member of the group holds the cap and notify key and could have sealed it (#16).
/// The extension then shows the content-free text. Names come from the roster.
///
/// `keys` is the keychain item exactly as `push_notify_keys` handed it out (a JSON array of
/// `{cap, seed}`, base64url), so the extension never decodes the seeds into strings of its
/// own; it wipes its buffer after the call. `rosters` is `push_rosters`' answer as stored.
/// `preview` is the push's `p` (base64url). One seed at a time is decoded, used and wiped.
pub fn open_preview(keys: &[u8], rosters: &[u8], preview: &[u8]) -> R<PreviewOut> {
    open_preview_at(keys, rosters, preview, now_ms())
}

fn open_preview_at(keys: &[u8], rosters: &[u8], preview: &[u8], now_ms: u64) -> R<PreviewOut> {
    let encoded: Zeroizing<Vec<KeyIn>> = Zeroizing::new(
        serde_json::from_slice(keys).map_err(|e| ErrorDto::invalid(format!("bad notify keys: {e}")))?,
    );
    // No rosters stored (yet): nothing can be checked, so nothing is shown.
    let rosters: Vec<PushRoster> = if rosters.is_empty() {
        Vec::new()
    } else {
        serde_json::from_slice::<Vec<RosterOut>>(rosters)
            .map_err(|e| ErrorDto::invalid(format!("bad rosters: {e}")))?
            .into_iter()
            .map(RosterOut::into_roster)
            .collect::<R<_>>()?
    };
    let preview = std::str::from_utf8(preview).map_err(|_| ErrorDto::invalid("bad preview"))?;
    let sealed = b64::decode(preview).map_err(|_| ErrorDto::invalid("bad preview"))?;
    for k in encoded.iter() {
        let seed = Zeroizing::new(b64::decode_array::<32>(&k.seed).map_err(|_| ErrorDto::invalid("bad seed"))?);
        let cap = b64::decode(&k.cap).map_err(|_| ErrorDto::invalid("bad cap"))?;
        let Ok(o) = rainshadow_proto::wake::open_preview(&KeyPair::from_seed(*seed), &cap, &sealed)
        else {
            continue;
        };
        if !o.preview.is_fresh(now_ms) {
            return Err(ErrorDto {
                kind: "stale".into(),
                message: "preview is too old to show".into(),
            });
        }
        let cap_ref = rainshadow_proto::wake::cap_ref(&cap);
        let shown = rosters
            .iter()
            .find(|r| r.cap_ref == cap_ref)
            .and_then(|r| rainshadow_core::push::verify_preview(&o, r));
        let Some(p) = shown else {
            return Err(ErrorDto {
                kind: "unverified".into(),
                message: "no member of the group signed this preview".into(),
            });
        };
        let clean = |s: String| rainshadow_core::strip_unsafe(&s);
        return Ok(PreviewOut {
            network: clean(p.network),
            channel: p.channel.map(clean),
            sender: clean(p.sender),
            text: p.text.map(clean),
            invite: p.invite,
        });
    }
    Err(ErrorDto {
        kind: "no_key".into(),
        message: "no notify key opens this preview".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer as _, SigningKey};
    use rainshadow_proto::wake::{PREVIEW_MAX_AGE_MS, Preview, cap_ref, seal_preview, seal_signed_preview};

    /// The sender: a device whose key is in the rosters below as "orca".
    fn orca() -> SigningKey {
        SigningKey::from_bytes(&[3; 32])
    }

    fn signed(k: &KeyPair, cap: &[u8], p: &Preview, by: &SigningKey) -> String {
        let pk = by.verifying_key().to_bytes();
        b64::encode(&seal_signed_preview(&k.public_key(), cap, p, &pk, |m| Some(by.sign(m).to_bytes().to_vec())).unwrap())
    }

    /// Rosters for these caps: orca's device, known to me as "orca", in "jpod" / "#general".
    fn rosters(caps: &[&[u8]]) -> String {
        let r: Vec<RosterOut> = caps
            .iter()
            .map(|c| RosterOut {
                cap_ref: b64::encode(&cap_ref(c)),
                network: "jpod".into(),
                channel: Some("#general".into()),
                members: vec![RosterMemberOut { key: b64::encode(&orca().verifying_key().to_bytes()), nick: "orca".into() }],
            })
            .collect();
        serde_json::to_string(&r).unwrap()
    }

    fn preview(ts_ms: u64) -> Preview {
        Preview {
            network: "jpod".into(),
            channel: Some("#general".into()),
            sender: "orca\u{202e}".into(),
            text: Some("breach".into()),
            invite: false,
            ts_ms,
        }
    }

    fn key_json(k: &KeyPair, cap: &[u8]) -> serde_json::Value {
        serde_json::json!({ "cap": b64::encode(cap), "seed": b64::encode(k.seed()) })
    }

    #[test]
    fn open_preview_tries_every_key() {
        let a = KeyPair::generate();
        let b = KeyPair::generate();
        let (cap_a, cap_b) = (vec![1u8; 1300], vec![2u8; 1300]);
        let sealed = signed(&b, &cap_b, &preview(now_ms()), &orca());
        let keys = serde_json::json!([key_json(&a, &cap_a), key_json(&b, &cap_b)]).to_string();
        let r = rosters(&[&cap_a, &cap_b]);
        let out = open_preview(keys.as_bytes(), r.as_bytes(), sealed.as_bytes()).unwrap();
        assert_eq!(out.sender, "orca", "the roster's name, not the preview's (bidi and all)");
        assert_eq!(out.text.as_deref(), Some("breach"));
        let keys = serde_json::json!([key_json(&a, &cap_a)]).to_string();
        assert_eq!(open_preview(keys.as_bytes(), r.as_bytes(), sealed.as_bytes()).unwrap_err().kind, "no_key");
        // The right key under the wrong cap: the preview was sealed for cap B, not A.
        let keys = serde_json::json!([key_json(&b, &cap_a)]).to_string();
        assert_eq!(open_preview(keys.as_bytes(), r.as_bytes(), sealed.as_bytes()).unwrap_err().kind, "no_key");
        assert_eq!(open_preview(b"{}", r.as_bytes(), sealed.as_bytes()).unwrap_err().kind, "invalid");
    }

    /// The relay could re-attach an old sealed preview to a later push. One sealed more
    /// than an hour ago (by its own timestamp) opens but isn't shown.
    #[test]
    fn stale_preview_is_dropped() {
        let k = KeyPair::generate();
        let cap = vec![3u8; 1300];
        let now = now_ms();
        let keys = serde_json::json!([key_json(&k, &cap)]).to_string();
        let keys = keys.as_bytes();
        let r = rosters(&[&cap]);
        let r = r.as_bytes();
        let sealed = |ts_ms: u64| signed(&k, &cap, &preview(ts_ms), &orca());
        assert!(open_preview_at(keys, r, sealed(now).as_bytes(), now).is_ok());
        assert!(open_preview_at(keys, r, sealed(now - PREVIEW_MAX_AGE_MS).as_bytes(), now).is_ok(), "just inside");
        assert_eq!(
            open_preview_at(keys, r, sealed(now - PREVIEW_MAX_AGE_MS - 1).as_bytes(), now).unwrap_err().kind,
            "stale"
        );
        assert_eq!(
            open_preview_at(keys, r, sealed(now - 2 * PREVIEW_MAX_AGE_MS).as_bytes(), now).unwrap_err().kind,
            "stale"
        );
        // Through the public entry point, against the real clock.
        assert_eq!(open_preview(keys, r, sealed(now - 2 * PREVIEW_MAX_AGE_MS).as_bytes()).unwrap_err().kind, "stale");
        assert!(open_preview(keys, r, sealed(now).as_bytes()).is_ok());
    }

    /// #16: any member of the group can seal a preview to my cap. The extension shows only
    /// previews a device in the cap's roster signed, with the roster's names.
    #[test]
    fn a_forged_preview_shows_the_generic_text() {
        let k = KeyPair::generate();
        let cap = vec![6u8; 1300];
        let keys = serde_json::json!([key_json(&k, &cap)]).to_string();
        let keys = keys.as_bytes();
        let r = rosters(&[&cap]);
        let unverified = |sealed: String, r: &[u8]| open_preview(keys, r, sealed.as_bytes()).unwrap_err().kind;
        // Unsigned.
        let p = preview(now_ms());
        assert_eq!(unverified(b64::encode(&seal_preview(&k.public_key(), &cap, &p).unwrap()), r.as_bytes()), "unverified");
        // Signed by a device that isn't in the roster, naming orca.
        assert_eq!(unverified(signed(&k, &cap, &p, &SigningKey::from_bytes(&[4; 32])), r.as_bytes()), "unverified");
        // Signed by orca, but checked against another cap's roster (or none stored yet).
        let other = rosters(&[&[7u8; 1300]]);
        assert_eq!(unverified(signed(&k, &cap, &p, &orca()), other.as_bytes()), "unverified");
        assert_eq!(unverified(signed(&k, &cap, &p, &orca()), b""), "unverified");
        // The real thing: shown, with the roster's names whatever the preview claims.
        let claims = Preview { network: "not jpod".into(), channel: Some("#elsewhere".into()), sender: "carol".into(), ..p };
        let out = open_preview(keys, r.as_bytes(), signed(&k, &cap, &claims, &orca()).as_bytes()).unwrap();
        assert_eq!((out.network.as_str(), out.channel.as_deref(), out.sender.as_str()), ("jpod", Some("#general"), "orca"));
    }

    #[test]
    fn push_in_parses() {
        let k = KeyPair::generate();
        let p: PushIn = serde_json::from_value(serde_json::json!({
            "relayUrl": "https://push.example", "relayKeyId": 0,
            "relayPublicKey": b64::encode(&k.public_key()), "apnsToken": "00ff10",
            "apnsEnv": "sandbox", "tier": "where", "level": "direct",
        }))
        .unwrap();
        let s = p.into_settings().unwrap();
        assert_eq!(s.address, PushAddress::apns(vec![0, 255, 16], ApnsEnv::Sandbox));
        assert_eq!(s.tier, PreviewTier::Where);

        let base = serde_json::json!({
            "relayUrl": "https://push.example", "relayKeyId": 0,
            "relayPublicKey": b64::encode(&k.public_key()), "tier": "activity", "level": "all",
        });
        let with = |extra: serde_json::Value| {
            let mut v = base.clone();
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            serde_json::from_value::<PushIn>(v).unwrap().into_settings()
        };
        let s = with(serde_json::json!({ "fcmToken": "abc:DEF-ghi" })).unwrap();
        assert_eq!(s.address, PushAddress::Fcm { token: "abc:DEF-ghi".into() });
        let s = with(serde_json::json!({ "webPush": {
            "endpoint": "https://ntfy.sh/upXYZ", "p256dh": b64::encode(&[4u8; 65]), "auth": b64::encode(&[1u8; 16]),
        } }))
        .unwrap();
        assert_eq!(s.address, PushAddress::WebPush { endpoint: "https://ntfy.sh/upXYZ".into(), p256dh: vec![4; 65], auth: vec![1; 16] });
        // Exactly one address; shapes are checked.
        assert!(with(serde_json::json!({})).is_err());
        assert!(with(serde_json::json!({ "fcmToken": "a", "apnsToken": "00", "apnsEnv": "sandbox" })).is_err());
        assert!(with(serde_json::json!({ "apnsToken": "00" })).is_err(), "needs apnsEnv");
        assert!(with(serde_json::json!({ "webPush": {
            "endpoint": "http://ntfy.sh/upXYZ", "p256dh": b64::encode(&[4u8; 65]), "auth": b64::encode(&[1u8; 16]),
        } }))
        .is_err());
    }
}
