//! Notifications (SPEC §8.9): settings, and where wakes go.
//!
//! A device that wants to be woken publishes a wake cap in each of its groups
//! ([`PushSettings`], set by the iOS app). Every client, whatever its platform, posts the
//! caps of the other members to their relay after sending a message, through a
//! [`WakeSink`]: [`HttpWakeSink`] normally, [`MemWakeSink`] in tests.
//!
//! Senders only post to relays on their allowlist ([`crate::ClientConfig::push_relays`],
//! plus the relay in their own settings): a cap naming any other relay is ignored, so a
//! member can't point everyone's client at a server of theirs.

use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use rainshadow_proto::wake::{
    ApnsEnv, PreviewTier, PushAddress, RetractRequest, WakeLevel, WakeRequest,
    relay_retract_path, relay_wake_path,
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

/// How this device is woken. `None` everywhere = notifications off.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "PushSettingsWire")]
pub struct PushSettings {
    /// Relay base URL (`https://push.example`), as built into the app.
    pub relay_url: String,
    /// The relay key to seal caps to, and its X-Wing public key (pinned in the app).
    pub relay_key_id: u8,
    pub relay_public_key: Vec<u8>,
    /// Where the relay reaches this device: an APNs token (iOS), an FCM token or a Web
    /// Push endpoint with its keys (Android).
    pub address: PushAddress,
    /// Defaults for every network without its own [`NetworkPush`].
    pub tier: PreviewTier,
    pub level: WakeLevel,
}

/// `PushSettings` as stored: current files carry `address`; files from before carry the
/// APNs token and environment as two fields.
#[derive(Deserialize)]
struct PushSettingsWire {
    relay_url: String,
    relay_key_id: u8,
    relay_public_key: Vec<u8>,
    #[serde(default)]
    address: Option<PushAddress>,
    #[serde(default)]
    apns_token: Vec<u8>,
    #[serde(default)]
    apns_env: Option<ApnsEnv>,
    tier: PreviewTier,
    level: WakeLevel,
}

impl From<PushSettingsWire> for PushSettings {
    fn from(w: PushSettingsWire) -> Self {
        let address = w.address.unwrap_or(PushAddress::Apns {
            token: w.apns_token,
            env: w.apns_env.unwrap_or(ApnsEnv::Production),
        });
        Self {
            relay_url: w.relay_url,
            relay_key_id: w.relay_key_id,
            relay_public_key: w.relay_public_key,
            address,
            tier: w.tier,
            level: w.level,
        }
    }
}

/// Per-network override of [`PushSettings`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkPush {
    /// `false`: no caps in this network's groups (retracted if published).
    pub enabled: bool,
    pub tier: PreviewTier,
    pub level: WakeLevel,
}

/// What the notification extension needs to open the previews sealed for one of my caps:
/// the cap itself (the preview's associated data) and the seed of the notify key published
/// with it. Wiped on drop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotifyKey {
    pub cap: Vec<u8>,
    pub seed: [u8; 32],
}

impl Zeroize for NotifyKey {
    fn zeroize(&mut self) {
        self.cap.zeroize();
        self.seed.zeroize();
    }
}

/// Who may sign the previews sealed for one of my caps (SPEC §8.9, #16): every other
/// member's device in the cap's group, by its MLS signature key, with the names I know
/// them and the group by. Not secret. The notification extension shows these names, not
/// the ones in the preview, and shows the generic text for a preview no roster key signed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PushRoster {
    /// [`rainshadow_proto::wake::cap_ref`] of the cap: which of my caps this is for.
    pub cap_ref: [u8; 16],
    /// The network's name.
    pub network: String,
    /// The channel's display name; `None` for a query or the network group.
    pub channel: Option<String>,
    pub members: Vec<RosterMember>,
}

/// What the lock screen shows for a preview that checked out against its roster.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownPreview {
    pub network: String,
    pub channel: Option<String>,
    pub sender: String,
    pub text: Option<String>,
    pub invite: bool,
}

/// Check an opened preview against the roster of the cap it was sealed for (#16). Shown
/// only if it is signed by a device in the roster; the names come from the roster (my view),
/// not from the preview (the sender's claim), except an invitation's channel, which is
/// not the cap's group. `None`: show the generic text.
pub fn verify_preview(o: &rainshadow_proto::wake::OpenedPreview, roster: &PushRoster) -> Option<ShownPreview> {
    let signer = o.signer?;
    let who = roster.members.iter().find(|m| m.key == signer)?;
    let p = &o.preview;
    Some(ShownPreview {
        network: roster.network.clone(),
        channel: if p.invite { p.channel.clone() } else { roster.channel.clone() },
        sender: who.nick.clone(),
        text: p.text.clone(),
        invite: p.invite,
    })
}

/// One device in a [`PushRoster`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RosterMember {
    /// Ed25519 public key of the device's leaf (32 bytes).
    pub key: Vec<u8>,
    /// The member's nick, as I show it.
    pub nick: String,
}

/// Where senders post wakes, and where a device retracts its own caps.
#[async_trait]
pub trait WakeSink: Send + Sync {
    /// Post one wake. Best effort: failures are dropped (a missed wake costs one
    /// notification).
    async fn wake(&self, relay_url: &str, req: WakeRequest);
    /// Tell the relay to stop honouring one of my caps (SPEC §8.9). Best effort: a missed
    /// retraction leaves the cap live until it expires, as before retraction existed.
    async fn retract(&self, relay_url: &str, req: RetractRequest);
}

/// Posts to `<relay>/v1/wake` with the same rules as server connections (SPEC §6.6): TLS 1.3
/// preferring X25519MLKEM768, plain HTTP only to this machine (or with
/// `RAINSHADOW_ALLOW_INSECURE_HTTP=1`), no redirects.
pub struct HttpWakeSink {
    http: Option<reqwest::Client>,
}

impl Default for HttpWakeSink {
    fn default() -> Self {
        let http = crate::transport::tls_config().ok().and_then(|tls| {
            reqwest::Client::builder()
                .use_preconfigured_tls(tls)
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(15))
                .connect_timeout(Duration::from_secs(5))
                .build()
                .ok()
        });
        Self { http }
    }
}

impl HttpWakeSink {
    async fn post<T: Serialize + Sync>(&self, relay_url: &str, path: String, what: &str, req: &T) {
        let Some(http) = &self.http else { return };
        if let Err(e) = crate::transport::check_server_url(relay_url) {
            tracing::debug!("{what} not sent: {e}");
            return;
        }
        let url = format!("{}{path}", relay_url.trim_end_matches('/'));
        if let Err(e) = http.post(url).json(req).send().await {
            tracing::debug!("{what} not delivered: {e}");
        }
    }
}

#[async_trait]
impl WakeSink for HttpWakeSink {
    async fn wake(&self, relay_url: &str, req: WakeRequest) {
        self.post(relay_url, relay_wake_path(), "wake", &req).await;
    }

    async fn retract(&self, relay_url: &str, req: RetractRequest) {
        self.post(relay_url, relay_retract_path(), "retraction", &req).await;
    }
}

/// Records wakes and retractions instead of sending them (tests).
#[derive(Default)]
pub struct MemWakeSink {
    pub sent: Mutex<Vec<(String, WakeRequest)>>,
    pub retracted: Mutex<Vec<(String, RetractRequest)>>,
}

impl MemWakeSink {
    pub fn take(&self) -> Vec<(String, WakeRequest)> {
        std::mem::take(&mut *self.sent.lock().unwrap())
    }

    pub fn take_retracted(&self) -> Vec<(String, RetractRequest)> {
        std::mem::take(&mut *self.retracted.lock().unwrap())
    }
}

#[async_trait]
impl WakeSink for MemWakeSink {
    async fn wake(&self, relay_url: &str, req: WakeRequest) {
        self.sent.lock().unwrap().push((relay_url.to_string(), req));
    }

    async fn retract(&self, relay_url: &str, req: RetractRequest) {
        self.retracted.lock().unwrap().push((relay_url.to_string(), req));
    }
}

/// `RAINSHADOW_PUSH_RELAYS` (comma-separated relay URLs): the default allowlist.
pub fn relays_from_env() -> Vec<String> {
    std::env::var("RAINSHADOW_PUSH_RELAYS")
        .map(|v| {
            v.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}
