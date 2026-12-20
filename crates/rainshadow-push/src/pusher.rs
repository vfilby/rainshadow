//! What leaves the relay: one [`Push`] to one [`PushAddress`], sent by the [`Pusher`] for
//! its kind ([`crate::apns`], [`crate::fcm`], [`crate::webpush`]). [`MultiPusher`] routes
//! by kind; [`NoopPusher`] logs instead of sending (development without any key).

use std::sync::Arc;

use async_trait::async_trait;
use rainshadow_proto::b64;
use rainshadow_proto::wake::{
    APNS_COUNT_FIELD, APNS_PAUSED_FIELD, APNS_PREVIEW_FIELD, ApnsEnv, PushAddress,
};

/// One push to one device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Push {
    pub address: PushAddress,
    /// Sealed preview, passed through opaque.
    pub preview: Option<Vec<u8>>,
    /// A folded push: replaces the device's previous one (one collapse ID) instead of
    /// adding an entry. Preview pushes don't collapse, so each message shows.
    pub collapse: bool,
    /// Wakes this push stands for (1 for a preview push).
    pub folded: u32,
    /// The sender (or the device) hit its limit with this wake: more is waiting, and
    /// nothing more comes for the pause.
    pub paused: bool,
}

impl Push {
    /// The device's key at the relay ([`PushAddress::key`]).
    pub fn token(&self) -> &[u8] {
        self.address.key()
    }

    /// The APNs environment, for an APNs address.
    pub fn env(&self) -> Option<ApnsEnv> {
        match &self.address {
            PushAddress::Apns { env, .. } => Some(*env),
            _ => None,
        }
    }
}

/// What the lock screen says when the app can't do better.
pub const BODY_ACTIVITY: &str = "New activity";
pub const BODY_PAUSED: &str = "More messages are waiting. Notifications paused for a minute.";

#[derive(Debug, PartialEq, Eq)]
pub enum PushOutcome {
    Sent,
    /// The address is dead (app removed, token rotated, endpoint unregistered). Nothing to
    /// do: the relay keeps no table, and the device republishes caps with its new address.
    Gone,
    /// The address never was one of ours (APNs `BadDeviceToken`, FCM `INVALID_ARGUMENT`, a
    /// Web Push server that refuses us outright, a host that doesn't resolve): what a cap
    /// minted for a made-up address looks like. The relay pauses the address and, in bulk,
    /// slows all pushing.
    BadToken,
    Failed(String),
}

#[async_trait]
pub trait Pusher: Send + Sync + 'static {
    async fn push(&self, push: Push) -> PushOutcome;
}

/// The fields every platform carries, as JSON: the sealed preview (`p`), the fold count
/// (`n`, when more than one) and the pause flag. APNs puts them beside `aps`
/// ([`crate::apns::payload`]); FCM sends them as its `data` map (strings), Web Push as the
/// encrypted body.
pub fn fields(push: &Push) -> serde_json::Map<String, serde_json::Value> {
    let mut m = serde_json::Map::new();
    if let Some(p) = &push.preview {
        m.insert(APNS_PREVIEW_FIELD.into(), serde_json::Value::String(b64::encode(p)));
    }
    if push.folded > 1 {
        m.insert(APNS_COUNT_FIELD.into(), serde_json::Value::from(push.folded));
    }
    if push.paused {
        m.insert(APNS_PAUSED_FIELD.into(), serde_json::Value::Bool(true));
    }
    m
}

/// Used when no key is configured: counts pushes, sends nothing.
pub struct NoopPusher;

#[async_trait]
impl Pusher for NoopPusher {
    async fn push(&self, push: Push) -> PushOutcome {
        tracing::info!(
            kind = push.address.kind(),
            preview = push.preview.is_some(),
            collapse = push.collapse,
            folded = push.folded,
            paused = push.paused,
            "push not sent: no key configured for this kind of address"
        );
        PushOutcome::Sent
    }
}

/// One pusher per kind of address. A kind without a pusher is logged and counted as
/// sent (a relay run without, say, an FCM account simply doesn't reach those devices).
#[derive(Default)]
pub struct MultiPusher {
    pub apns: Option<Arc<dyn Pusher>>,
    pub fcm: Option<Arc<dyn Pusher>>,
    pub webpush: Option<Arc<dyn Pusher>>,
}

impl MultiPusher {
    pub fn is_empty(&self) -> bool {
        self.apns.is_none() && self.fcm.is_none() && self.webpush.is_none()
    }
}

#[async_trait]
impl Pusher for MultiPusher {
    async fn push(&self, push: Push) -> PushOutcome {
        let p = match &push.address {
            PushAddress::Apns { .. } => &self.apns,
            PushAddress::Fcm { .. } => &self.fcm,
            PushAddress::WebPush { .. } => &self.webpush,
        };
        match p {
            Some(p) => p.push(push).await,
            None => NoopPusher.push(push).await,
        }
    }
}
