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
use zeroize::Zeroizing;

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
    /// Base64url notify seeds (from the keychain).
    seeds: Vec<String>,
    /// Base64url sealed preview (the push's `p`).
    preview: String,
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

/// Try every seed on the sealed preview; the first that opens it wins.
pub fn open_preview(args: &[u8]) -> R<PreviewOut> {
    let a: OpenIn = serde_json::from_slice(args)
        .map_err(|e| ErrorDto::invalid(format!("bad arguments: {e}")))?;
    let encoded = Zeroizing::new(a.seeds);
    let seeds: Zeroizing<Vec<[u8; 32]>> = Zeroizing::new(
        encoded
            .iter()
            .map(|s| b64::decode_array::<32>(s))
            .collect::<Result<_, _>>()
            .map_err(|_| ErrorDto::invalid("bad seed"))?,
    );
    let sealed = b64::decode(&a.preview).map_err(|_| ErrorDto::invalid("bad preview"))?;
    for seed in seeds.iter() {
        if let Ok(p) = rainshadow_proto::wake::open_preview(&KeyPair::from_seed(*seed), &sealed) {
            let clean = |s: String| rainshadow_core::strip_unsafe(&s);
            return Ok(PreviewOut {
                network: clean(p.network),
                channel: p.channel.map(clean),
                sender: clean(p.sender),
                text: p.text.map(clean),
                invite: p.invite,
            });
        }
    }
    Err(ErrorDto {
        kind: "no_key".into(),
        message: "no notify key opens this preview".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rainshadow_proto::wake::{Preview, seal_preview};

    #[test]
    fn open_preview_tries_every_seed() {
        let a = KeyPair::generate();
        let b = KeyPair::generate();
        let sealed = seal_preview(
            &b.public_key(),
            &Preview {
                network: "jpod".into(),
                channel: Some("#general".into()),
                sender: "orca\u{202e}".into(),
                text: Some("breach".into()),
                invite: false,
            },
        )
        .unwrap();
        let args = serde_json::json!({
            "seeds": [b64::encode(a.seed()), b64::encode(b.seed())],
            "preview": b64::encode(&sealed),
        });
        let out = open_preview(args.to_string().as_bytes()).unwrap();
        assert_eq!(out.sender, "orca", "bidi overrides are stripped");
        assert_eq!(out.text.as_deref(), Some("breach"));
        let args = serde_json::json!({ "seeds": [b64::encode(a.seed())], "preview": b64::encode(&sealed) });
        assert_eq!(
            open_preview(args.to_string().as_bytes()).unwrap_err().kind,
            "no_key"
        );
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
