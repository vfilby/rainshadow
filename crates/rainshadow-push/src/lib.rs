//! rainshadow-push: the push relay (SPEC.md §8.9).
//!
//! Senders post a member's opaque wake capability; the relay opens it (only the relay can),
//! merges wakes per device, and sends one content-free APNs push. It keeps no table of
//! tokens beyond a few minutes of in-memory rate state, logs no tokens, caps, IPs or
//! timing, and answers every well-formed wake with 202 so callers can't probe which caps
//! are live.
//!
//! The rainshadow server is not involved: the relay never learns mailboxes, groups or
//! servers.

pub mod apns;
pub mod keys;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use rainshadow_proto::wake::{
    self, ApnsEnv, CapInner, MAX_CAP_LEN, MAX_PREVIEW_LEN, RelayInfo, WakeRequest,
};
use rand::Rng;
use tokio::time::Instant;

pub use apns::{ApnsConfig, ApnsPusher, NoopPusher, Push, PushOutcome, Pusher};
pub use keys::{KeyFile, RelayKeys};

/// Largest request body: a max cap and a max preview as base64, plus JSON framing.
pub const MAX_BODY: usize = (MAX_CAP_LEN + MAX_PREVIEW_LEN) / 3 * 4 + 256;
/// Upper bound on what one tracked device costs in memory: token, preview, folded caps and
/// map overhead. `Limits::max_tokens` times this must fit the relay's container (anyone can
/// mint caps for made-up tokens and fill the table with the largest state an entry holds).
pub const MAX_TOKEN_STATE_BYTES: usize = 256 + MAX_PREVIEW_LEN + MAX_CAPS_PER_PUSH * 16 + 128;
/// A request has this long, head to response (SPEC §6.5 for the server's).
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Requests in flight at once across all routes; more wait, then time out.
const MAX_IN_FLIGHT: usize = 256;

#[derive(Clone, Debug)]
pub struct Limits {
    /// At most one push per cap (one group on one device) per this long.
    pub cap_window: Duration,
    /// At most one push per device per this long.
    pub token_window: Duration,
    /// Each push waits a further random 0..this.
    pub max_jitter: Duration,
    /// Devices tracked at once; wakes for new devices beyond this are dropped. Bounded by
    /// memory: `max_tokens * MAX_TOKEN_STATE_BYTES` (56 MiB at the default) must fit the
    /// container, since anyone with the relay's public key can fill the table.
    pub max_tokens: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            cap_window: Duration::from_secs(30),
            token_window: Duration::from_secs(10),
            max_jitter: Duration::from_secs(2),
            max_tokens: 16_384,
        }
    }
}

/// Rate state is forgotten this long after a device's last push.
const FORGET_AFTER: Duration = Duration::from_secs(5 * 60);
/// Distinct caps remembered per device while one push is scheduled (honest devices hold one
/// cap per group; this bounds what self-minted caps can pile up).
const MAX_CAPS_PER_PUSH: usize = 64;
/// How far past `CAP_LIFETIME_MS` a cap's expiry may lie (the publisher's clock skew).
const CAP_EXPIRY_SLACK_MS: u64 = 24 * 3600 * 1000;

struct TokenState {
    env: ApnsEnv,
    last_sent: Option<Instant>,
    scheduled: bool,
    preview: Option<Vec<u8>>,
    caps: Vec<[u8; 16]>,
}

struct Inner {
    keys: RelayKeys,
    pusher: Arc<dyn Pusher>,
    limits: Limits,
    tokens: Mutex<HashMap<Vec<u8>, TokenState>>,
    caps: Mutex<HashMap<[u8; 16], Instant>>,
}

#[derive(Clone)]
pub struct Relay(Arc<Inner>);

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl Relay {
    pub fn new(keys: RelayKeys, pusher: Arc<dyn Pusher>, limits: Limits) -> Self {
        Self(Arc::new(Inner {
            keys,
            pusher,
            limits,
            tokens: Mutex::new(HashMap::new()),
            caps: Mutex::new(HashMap::new()),
        }))
    }

    /// Open a cap; `None` for anything the relay won't act on (unknown key, bad seal,
    /// expired, empty token). Callers can't tell these apart.
    pub fn open(&self, cap: &[u8]) -> Option<CapInner> {
        let key = self.0.keys.get(wake::cap_key_id(cap)?)?;
        let inner = wake::open_cap(key, cap).ok()?;
        let now = now_ms();
        // A cap lives at most CAP_LIFETIME_MS (SPEC §8.9); anyone with the relay's public
        // key can mint one, so a claimed expiry far in the future is refused rather than
        // honoured until the relay key is retired.
        (inner.expires_ms > now
            && inner.expires_ms <= now + wake::CAP_LIFETIME_MS + CAP_EXPIRY_SLACK_MS
            && !inner.apns_token.is_empty()
            && inner.apns_token.len() <= 256)
            .then_some(inner)
    }

    /// Queue a wake for the device behind `inner`, merging it with any push already
    /// scheduled for that device.
    pub fn wake(&self, inner: CapInner, preview: Option<Vec<u8>>) {
        let lim = &self.0.limits;
        let now = Instant::now();
        let mut tokens = self.0.tokens.lock().expect("tokens lock");
        if !tokens.contains_key(&inner.apns_token) && tokens.len() >= lim.max_tokens {
            tracing::warn!("rate table full; wake dropped");
            return;
        }
        let st = tokens
            .entry(inner.apns_token.clone())
            .or_insert_with(|| TokenState {
                env: inner.apns_env,
                last_sent: None,
                scheduled: false,
                preview: None,
                caps: Vec::new(),
            });
        st.env = inner.apns_env;
        if preview.is_some() {
            st.preview = preview;
        }
        // Caps folded into the scheduled push, bounded: self-minted caps with fresh IDs
        // must not grow a token's state without limit while the push waits.
        if !st.caps.contains(&inner.cap_id) && st.caps.len() < MAX_CAPS_PER_PUSH {
            st.caps.push(inner.cap_id);
        }
        if st.scheduled {
            return; // folded into the push already on its way
        }
        let cap_ready = self
            .0
            .caps
            .lock()
            .expect("caps lock")
            .get(&inner.cap_id)
            .map(|t| *t + lim.cap_window)
            .unwrap_or(now);
        let token_ready = st.last_sent.map(|t| t + lim.token_window).unwrap_or(now);
        let jitter = if lim.max_jitter.is_zero() {
            Duration::ZERO
        } else {
            rand::thread_rng().gen_range(Duration::ZERO..lim.max_jitter)
        };
        let at = now.max(cap_ready).max(token_ready) + jitter;
        st.scheduled = true;
        drop(tokens);
        let relay = self.clone();
        let token = inner.apns_token;
        tokio::spawn(async move {
            tokio::time::sleep_until(at).await;
            relay.fire(token).await;
        });
    }

    async fn fire(&self, token: Vec<u8>) {
        let now = Instant::now();
        let push = {
            let mut tokens = self.0.tokens.lock().expect("tokens lock");
            let Some(st) = tokens.get_mut(&token) else {
                return;
            };
            st.scheduled = false;
            st.last_sent = Some(now);
            let mut caps = self.0.caps.lock().expect("caps lock");
            for c in st.caps.drain(..) {
                caps.insert(c, now);
            }
            Push {
                env: st.env,
                token,
                preview: st.preview.take(),
            }
        };
        match self.0.pusher.push(push).await {
            PushOutcome::Sent | PushOutcome::Gone => {}
            PushOutcome::Failed(e) => tracing::warn!("push failed: {e}"),
        }
    }

    /// Drop rate state nobody needs any more. Run every minute or so.
    pub fn sweep(&self) {
        let now = Instant::now();
        self.0
            .tokens
            .lock()
            .expect("tokens lock")
            .retain(|_, st| st.scheduled || st.last_sent.is_some_and(|t| now - t < FORGET_AFTER));
        let w = self.0.limits.cap_window;
        self.0
            .caps
            .lock()
            .expect("caps lock")
            .retain(|_, t| now - *t < w);
    }

    /// Devices currently in the rate table (tests, metrics).
    pub fn tracked(&self) -> usize {
        self.0.tokens.lock().expect("tokens lock").len()
    }

    pub fn info(&self) -> RelayInfo {
        RelayInfo {
            software: "rainshadow-push".into(),
            keys: self.0.keys.public(),
        }
    }
}

pub fn spawn_sweeper(relay: Relay, every: Duration) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut t = tokio::time::interval(every);
        loop {
            t.tick().await;
            relay.sweep();
        }
    })
}

/// The API with its limits ([`with_limits`]). The relay is a public endpoint; a client that
/// trickles its body must not hold it.
pub fn router(relay: Relay) -> Router {
    let app = Router::new()
        .route(&wake::relay_wake_path(), post(wake_handler))
        .route(&wake::relay_info_path(), get(info_handler))
        .route("/healthz", get(|| async { "ok" }))
        .fallback(|| async { StatusCode::NOT_FOUND })
        .with_state(relay);
    with_limits(app, REQUEST_TIMEOUT, MAX_IN_FLIGHT)
}

/// Wrap `app` in the relay's limits: a deadline per request (408), a cap on requests in
/// flight, and, outside the cap, load shedding: a request that arrives while every slot is
/// taken is refused at once with 503 instead of queueing for a slot until its deadline, so
/// slow requests stall only themselves (SPEC §14, "Server load shedding").
pub fn with_limits(app: Router, timeout: Duration, in_flight: usize) -> Router {
    app.layer(
        tower::ServiceBuilder::new()
            .layer(tower_http::timeout::TimeoutLayer::with_status_code(
                StatusCode::REQUEST_TIMEOUT,
                timeout,
            ))
            .layer(axum::error_handling::HandleErrorLayer::new(
                |_: axum::BoxError| async { StatusCode::SERVICE_UNAVAILABLE },
            ))
            .layer(tower::load_shed::LoadShedLayer::new())
            .layer(tower::limit::GlobalConcurrencyLimitLayer::new(
                in_flight.max(1),
            )),
    )
}

async fn info_handler(State(relay): State<Relay>) -> Response {
    axum::Json(relay.info()).into_response()
}

async fn wake_handler(State(relay): State<Relay>, body: Body) -> Response {
    let Ok(bytes) = to_bytes(body, MAX_BODY).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    let Ok(req) = serde_json::from_slice::<WakeRequest>(&bytes) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if req.cap.0.len() > MAX_CAP_LEN
        || req
            .preview
            .as_ref()
            .is_some_and(|p| p.0.len() > MAX_PREVIEW_LEN)
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if let Some(inner) = relay.open(&req.cap.0) {
        relay.wake(inner, req.preview.map(|p| p.0));
    }
    StatusCode::ACCEPTED.into_response()
}

#[cfg(test)]
mod tests;
