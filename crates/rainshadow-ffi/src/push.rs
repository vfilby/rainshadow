//! Notifications (SPEC §8.9) over the C ABI.
//!
//! These shapes stay here rather than in `rainshadow-dto`: notify seeds are secrets, and
//! they have to reach Swift, which keeps them in a keychain group shared with the
//! Notification Service Extension. That is the one place a secret crosses the bridge. The
//! extension opens previews with [`open_preview`] (`rs_open_preview`), without a core.

use rainshadow_core::push::{NetworkPush, PushSettings};
use rainshadow_dto::{ErrorDto, network_from_str, network_to_str};
use rainshadow_proto::b64;
use rainshadow_proto::wake::{ApnsEnv, KeyPair, PreviewTier, WakeLevel};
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

/// `set_push` argument (camelCase like every argument).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PushIn {
    pub relay_url: String,
    pub relay_key_id: u8,
    /// Base64url.
    pub relay_public_key: String,
    /// Hex, as iOS hands it out.
    pub apns_token: String,
    /// `sandbox` | `production`.
    pub apns_env: String,
    /// `activity` | `where` | `full`.
    pub tier: String,
    /// `all` | `direct`.
    pub level: String,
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
        Ok(PushSettings {
            relay_url: self.relay_url,
            relay_key_id: self.relay_key_id,
            relay_public_key: b64::decode(&self.relay_public_key)
                .map_err(|_| ErrorDto::invalid("relay public key isn't base64url"))?,
            apns_token: hex(&self.apns_token)?,
            apns_env: match self.apns_env.as_str() {
                "sandbox" => ApnsEnv::Sandbox,
                "production" => ApnsEnv::Production,
                e => return Err(ErrorDto::invalid(format!("unknown APNs environment {e:?}"))),
            },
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

/// `rs_open_preview` argument.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenIn {
    /// The notify keys from the keychain (what `push_notify_keys` handed out).
    keys: Vec<KeyIn>,
    /// Base64url sealed preview (the push's `p`).
    preview: String,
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
/// (SPEC §8.9). The extension then shows the content-free text.
pub fn open_preview(args: &[u8]) -> R<PreviewOut> {
    open_preview_at(args, now_ms())
}

fn open_preview_at(args: &[u8], now_ms: u64) -> R<PreviewOut> {
    let a: OpenIn = serde_json::from_slice(args)
        .map_err(|e| ErrorDto::invalid(format!("bad arguments: {e}")))?;
    let encoded = Zeroizing::new(a.keys);
    let mut keys: Zeroizing<Vec<([u8; 32], Vec<u8>)>> = Zeroizing::new(Vec::with_capacity(encoded.len()));
    for k in encoded.iter() {
        let seed = b64::decode_array::<32>(&k.seed).map_err(|_| ErrorDto::invalid("bad seed"))?;
        let cap = b64::decode(&k.cap).map_err(|_| ErrorDto::invalid("bad cap"))?;
        keys.push((seed, cap));
    }
    let sealed = b64::decode(&a.preview).map_err(|_| ErrorDto::invalid("bad preview"))?;
    for (seed, cap) in keys.iter() {
        let Ok(p) = rainshadow_proto::wake::open_preview(&KeyPair::from_seed(*seed), cap, &sealed)
        else {
            continue;
        };
        if !p.is_fresh(now_ms) {
            return Err(ErrorDto {
                kind: "stale".into(),
                message: "preview is too old to show".into(),
            });
        }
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
    use rainshadow_proto::wake::{PREVIEW_MAX_AGE_MS, Preview, seal_preview};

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
        let sealed = seal_preview(&b.public_key(), &cap_b, &preview(now_ms())).unwrap();
        let args = serde_json::json!({
            "keys": [key_json(&a, &cap_a), key_json(&b, &cap_b)],
            "preview": b64::encode(&sealed),
        });
        let out = open_preview(args.to_string().as_bytes()).unwrap();
        assert_eq!(out.sender, "orca", "bidi overrides are stripped");
        assert_eq!(out.text.as_deref(), Some("breach"));
        let args = serde_json::json!({ "keys": [key_json(&a, &cap_a)], "preview": b64::encode(&sealed) });
        assert_eq!(
            open_preview(args.to_string().as_bytes()).unwrap_err().kind,
            "no_key"
        );
        // The right key under the wrong cap: the preview was sealed for cap B, not A.
        let args = serde_json::json!({ "keys": [key_json(&b, &cap_a)], "preview": b64::encode(&sealed) });
        assert_eq!(
            open_preview(args.to_string().as_bytes()).unwrap_err().kind,
            "no_key"
        );
    }

    /// The relay could re-attach an old sealed preview to a later push. One sealed more
    /// than an hour ago (by its own timestamp) opens but isn't shown.
    #[test]
    fn stale_preview_is_dropped() {
        let k = KeyPair::generate();
        let cap = vec![3u8; 1300];
        let now = now_ms();
        let args = |ts_ms: u64| {
            let sealed = seal_preview(&k.public_key(), &cap, &preview(ts_ms)).unwrap();
            serde_json::json!({ "keys": [key_json(&k, &cap)], "preview": b64::encode(&sealed) }).to_string()
        };
        assert!(open_preview_at(args(now).as_bytes(), now).is_ok());
        assert!(open_preview_at(args(now - PREVIEW_MAX_AGE_MS).as_bytes(), now).is_ok(), "just inside");
        assert_eq!(
            open_preview_at(args(now - PREVIEW_MAX_AGE_MS - 1).as_bytes(), now).unwrap_err().kind,
            "stale"
        );
        assert_eq!(
            open_preview_at(args(now - 2 * PREVIEW_MAX_AGE_MS).as_bytes(), now).unwrap_err().kind,
            "stale"
        );
        // Through the public entry point, against the real clock.
        assert_eq!(open_preview(args(now - 2 * PREVIEW_MAX_AGE_MS).as_bytes()).unwrap_err().kind, "stale");
        assert!(open_preview(args(now).as_bytes()).is_ok());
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
        assert_eq!(s.apns_token, vec![0, 255, 16]);
        assert_eq!(s.tier, PreviewTier::Where);
    }
}
