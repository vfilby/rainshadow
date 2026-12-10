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
use rainshadow_proto::wake::{ApnsEnv, PreviewTier, WakeLevel, WakeRequest, relay_wake_path};
use serde::{Deserialize, Serialize};

/// How this device is woken. `None` everywhere = notifications off.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushSettings {
    /// Relay base URL (`https://push.example`), as built into the app.
    pub relay_url: String,
    /// The relay key to seal caps to, and its X-Wing public key (pinned in the app).
    pub relay_key_id: u8,
    pub relay_public_key: Vec<u8>,
    /// APNs device token and environment.
    pub apns_token: Vec<u8>,
    pub apns_env: ApnsEnv,
    /// Defaults for every network without its own [`NetworkPush`].
    pub tier: PreviewTier,
    pub level: WakeLevel,
}

/// Per-network override of [`PushSettings`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkPush {
    /// `false`: no caps in this network's groups (retracted if published).
    pub enabled: bool,
    pub tier: PreviewTier,
    pub level: WakeLevel,
}

/// Where senders post wakes.
#[async_trait]
pub trait WakeSink: Send + Sync {
    /// Post one wake. Best effort: failures are dropped (a missed wake costs one
    /// notification).
    async fn wake(&self, relay_url: &str, req: WakeRequest);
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

#[async_trait]
impl WakeSink for HttpWakeSink {
    async fn wake(&self, relay_url: &str, req: WakeRequest) {
        let Some(http) = &self.http else { return };
        if let Err(e) = crate::transport::check_server_url(relay_url) {
            tracing::debug!("wake not sent: {e}");
            return;
        }
        let url = format!("{}{}", relay_url.trim_end_matches('/'), relay_wake_path());
        if let Err(e) = http.post(url).json(&req).send().await {
            tracing::debug!("wake not delivered: {e}");
        }
    }
}

/// Records wakes instead of sending them (tests).
#[derive(Default)]
pub struct MemWakeSink {
    pub sent: Mutex<Vec<(String, WakeRequest)>>,
}

impl MemWakeSink {
    pub fn take(&self) -> Vec<(String, WakeRequest)> {
        std::mem::take(&mut *self.sent.lock().unwrap())
    }
}

#[async_trait]
impl WakeSink for MemWakeSink {
    async fn wake(&self, relay_url: &str, req: WakeRequest) {
        self.sent.lock().unwrap().push((relay_url.to_string(), req));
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
