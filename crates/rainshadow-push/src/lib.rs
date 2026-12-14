//! rainshadow-push: the push relay (SPEC.md §8.9).
//!
//! Senders post a member's opaque wake capability; the relay opens it (only the relay can),
//! merges wakes per device, and sends one content-free APNs push. Pushes leave in batches
//! at a jittered interval, in random order, so devices woken together are harder to link by
//! timing. It keeps no table of
//! tokens beyond a few minutes of in-memory rate state, logs no tokens, caps, IPs or
//! timing, and answers every well-formed wake with 202 so callers can't probe which caps
//! are live.
//!
//! Anyone with the relay's public key can mint caps for made-up tokens, so the relay also
//! bounds what one source can cost it: a token bucket per client IP on every POST, a pause
//! on tokens Apple calls bad, and a brief slowdown of all pushing when bad tokens come in
//! bulk. A cap's publisher can retract it (`POST /v1/retract`), which the relay remembers
//! until the cap would have expired.
//!
//! The rainshadow server is not involved: the relay never learns mailboxes, groups or
//! servers.

pub mod apns;
pub mod keys;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::to_bytes;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use rainshadow_proto::wake::{
    self, ApnsEnv, CapInner, MAX_CAP_LEN, MAX_PREVIEW_LEN, RelayInfo, RetractRequest,
    WakeRequest,
};
use rand::Rng;
use rand::seq::SliceRandom;
use tokio::time::Instant;

pub use apns::{ApnsConfig, ApnsPusher, NoopPusher, Push, PushOutcome, Pusher};
pub use keys::{KeyFile, RelayKeys};

/// Largest request body: a max cap and a max preview as base64, plus JSON framing.
pub const MAX_BODY: usize = (MAX_CAP_LEN + MAX_PREVIEW_LEN) / 3 * 4 + 256;
/// Upper bound on what one tracked device costs in memory: token, preview, folded caps and
/// map overhead. `Limits::max_tokens` times this must fit the relay's container (anyone can
/// mint caps for made-up tokens and fill the table with the largest state an entry holds).
pub const MAX_TOKEN_STATE_BYTES: usize = 256 + MAX_PREVIEW_LEN + MAX_CAPS_PER_PUSH * 16 + 128;
/// Longest APNs token the relay acts on (they are 32 bytes today).
pub const MAX_TOKEN_LEN: usize = 256;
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
    /// At most one wake per sender slot of a cap (one member device waking one group on
    /// one device) per this long. Wakes inside the window are dropped, not folded, so one
    /// sender can neither spend the cap's pushes nor overwrite other senders' previews.
    pub sender_window: Duration,
    /// Sender slots tracked at once (bounds memory). When full, entries past their window
    /// are dropped first; if it is still full, the new slot goes untracked.
    pub max_senders: usize,
    /// Pushes leave in batches: a device ready to push joins a batch due within two of these
    /// after that time, or opens one that leaves a random 0..this later (and at least half of
    /// this after the batch before it). So a push waits at most two of these. Pushes in a
    /// batch go out together in random order. Zero sends each push as soon as it is ready
    /// (tests).
    pub batch_window: Duration,
    /// Devices tracked at once; wakes for new devices beyond this are dropped. Bounded by
    /// memory: `max_tokens * MAX_TOKEN_STATE_BYTES` (56 MiB at the default) must fit the
    /// container, since anyone with the relay's public key can fill the table.
    pub max_tokens: usize,
    /// Token bucket per source (client IP) for `POST` requests: this many requests per
    /// second sustained, `source_burst` at once. A source past its bucket gets 429. With
    /// rate state forgotten 5 minutes after a device's last push, one source can hold at
    /// most about `source_rate * 300` minted devices in the table at a time.
    pub source_rate: f64,
    pub source_burst: u32,
    /// Sources tracked at once (bounds memory). When the table is full, buckets that have
    /// refilled are dropped first; if it is still full, the new source goes untracked.
    pub max_sources: usize,
    /// Take the source from the last `X-Forwarded-For` entry instead of the connection.
    /// Only behind a reverse proxy that sets the header; anyone can send one otherwise.
    pub trust_proxy: bool,
    /// After Apple answers `BadDeviceToken` for a token (a token that never existed, as
    /// minted caps carry), wakes for it are dropped for this long.
    pub bad_token_pause: Duration,
    /// Bad tokens remembered at once (bounds memory; the soonest to expire goes first).
    pub max_bad_tokens: usize,
    /// This many `BadDeviceToken` answers within `bad_token_window` slow all pushing: no
    /// push leaves for `bad_token_slowdown`, then the count starts over.
    pub bad_token_burst: usize,
    pub bad_token_window: Duration,
    pub bad_token_slowdown: Duration,
    /// Retracted cap IDs remembered at once, each until its cap's expiry. When full, the
    /// one expiring soonest is dropped (it would have been forgotten first anyway).
    pub max_retracted: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            cap_window: Duration::from_secs(30),
            token_window: Duration::from_secs(10),
            sender_window: Duration::from_secs(60),
            max_senders: 65_536,
            batch_window: Duration::from_secs(3),
            max_tokens: 16_384,
            source_rate: 10.0,
            source_burst: 100,
            max_sources: 65_536,
            trust_proxy: false,
            bad_token_pause: Duration::from_secs(3600),
            max_bad_tokens: 16_384,
            bad_token_burst: 32,
            bad_token_window: Duration::from_secs(60),
            bad_token_slowdown: Duration::from_secs(30),
            max_retracted: 65_536,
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

#[derive(Default)]
struct Batches {
    due: BTreeMap<Instant, Vec<Vec<u8>>>,
    /// When the last batch left.
    left: Option<Instant>,
}

/// One source's token bucket.
struct Bucket {
    tokens: f64,
    at: Instant,
}

impl Bucket {
    fn refill(&mut self, now: Instant, lim: &Limits) {
        let gained = now.saturating_duration_since(self.at).as_secs_f64() * lim.source_rate;
        self.tokens = (self.tokens + gained).min(f64::from(lim.source_burst));
        self.at = now;
    }

    fn full(&self, lim: &Limits) -> bool {
        self.tokens >= f64::from(lim.source_burst)
    }
}

struct Inner {
    keys: RelayKeys,
    pusher: Arc<dyn Pusher>,
    limits: Limits,
    tokens: Mutex<HashMap<Vec<u8>, TokenState>>,
    caps: Mutex<HashMap<[u8; 16], Instant>>,
    /// Last accepted wake per (cap ID, sender slot).
    senders: Mutex<HashMap<([u8; 16], u16), Instant>>,
    sources: Mutex<HashMap<IpAddr, Bucket>>,
    /// Retracted cap IDs with the cap's expiry (ms since the epoch).
    retracted: Mutex<HashMap<[u8; 16], u64>>,
    /// Tokens Apple called bad, each until when wakes for it are dropped.
    bad_tokens: Mutex<HashMap<Vec<u8>, Instant>>,
    /// Recent `BadDeviceToken` answers (at most `bad_token_burst` kept).
    bad_recent: Mutex<VecDeque<Instant>>,
    /// While set and in the future, no push leaves before it.
    slow_until: Mutex<Option<Instant>>,
    /// Batches due to leave: when, and the devices in each.
    batches: Mutex<Batches>,
    bad_token_answers: AtomicUsize,
}

#[derive(Clone)]
pub struct Relay(Arc<Inner>);

/// What the relay is holding (tests, metrics). Never tokens, caps or sources themselves.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Devices in the rate table.
    pub tracked: usize,
    pub sources: usize,
    pub retracted: usize,
    pub bad_tokens: usize,
    /// `BadDeviceToken` answers from Apple since start.
    pub bad_token_answers: usize,
    /// All pushing is held back right now.
    pub slowed: bool,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Equal, in time that depends only on the lengths.
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

impl Relay {
    pub fn new(keys: RelayKeys, pusher: Arc<dyn Pusher>, limits: Limits) -> Self {
        Self(Arc::new(Inner {
            keys,
            pusher,
            limits,
            tokens: Mutex::new(HashMap::new()),
            caps: Mutex::new(HashMap::new()),
            senders: Mutex::new(HashMap::new()),
            sources: Mutex::new(HashMap::new()),
            retracted: Mutex::new(HashMap::new()),
            bad_tokens: Mutex::new(HashMap::new()),
            bad_recent: Mutex::new(VecDeque::new()),
            slow_until: Mutex::new(None),
            batches: Mutex::new(Batches::default()),
            bad_token_answers: AtomicUsize::new(0),
        }))
    }

    pub fn limits(&self) -> &Limits {
        &self.0.limits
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
            && inner.apns_token.len() <= MAX_TOKEN_LEN)
            .then_some(inner)
    }

    // ----- per-source limits -----

    /// Take one request from `source`'s bucket; `false` = over the limit (429).
    pub fn admit(&self, source: IpAddr) -> bool {
        let lim = &self.0.limits;
        if lim.source_rate <= 0.0 || lim.source_burst == 0 {
            return true;
        }
        let now = Instant::now();
        let mut sources = self.0.sources.lock().expect("sources lock");
        if !sources.contains_key(&source) && sources.len() >= lim.max_sources {
            sources.retain(|_, b| {
                b.refill(now, lim);
                !b.full(lim)
            });
            if sources.len() >= lim.max_sources {
                return true; // untracked rather than refused: a full table isn't a lockout
            }
        }
        let b = sources.entry(source).or_insert(Bucket {
            tokens: f64::from(lim.source_burst),
            at: now,
        });
        b.refill(now, lim);
        if b.tokens >= 1.0 {
            b.tokens -= 1.0;
            true
        } else {
            false
        }
    }

    /// The source of a request: the last `X-Forwarded-For` entry when the relay trusts its
    /// proxy, else the connection's peer. Unspecified when neither is known (tests, or a
    /// server started without connect info), so such requests share one bucket.
    pub fn source_of(&self, req: &Request) -> IpAddr {
        if self.0.limits.trust_proxy
            && let Some(v) = req.headers().get("x-forwarded-for")
            && let Ok(s) = v.to_str()
            && let Some(last) = s.rsplit(',').next()
            && let Ok(ip) = last.trim().parse::<IpAddr>()
        {
            return ip;
        }
        req.extensions()
            .get::<ConnectInfo<std::net::SocketAddr>>()
            .map(|c| c.0.ip())
            .unwrap_or(IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED))
    }

    // ----- retraction -----

    /// Stop honouring `inner`'s cap until it expires, if `token` proves the caller is its
    /// publisher (SPEC §8.9). Returns whether it was recorded (callers answer 202 anyway).
    pub fn retract(&self, inner: &CapInner, token: &[u8]) -> bool {
        let now = now_ms();
        if inner.expires_ms <= now || !ct_eq(&inner.apns_token, token) {
            return false;
        }
        let lim = &self.0.limits;
        let mut retracted = self.0.retracted.lock().expect("retracted lock");
        if !retracted.contains_key(&inner.cap_id) && retracted.len() >= lim.max_retracted {
            retracted.retain(|_, exp| *exp > now);
            if retracted.len() >= lim.max_retracted
                && let Some(soonest) = retracted.iter().min_by_key(|(_, exp)| **exp).map(|(id, _)| *id)
            {
                retracted.remove(&soonest);
            }
        }
        retracted.insert(inner.cap_id, inner.expires_ms);
        true
    }

    fn is_retracted(&self, cap_id: &[u8; 16]) -> bool {
        self.0
            .retracted
            .lock()
            .expect("retracted lock")
            .get(cap_id)
            .is_some_and(|exp| *exp > now_ms())
    }

    // ----- bad tokens -----

    fn is_paused(&self, token: &[u8], now: Instant) -> bool {
        self.0
            .bad_tokens
            .lock()
            .expect("bad tokens lock")
            .get(token)
            .is_some_and(|until| *until > now)
    }

    /// Apple said `token` is bad: pause it, and if bad answers are coming in bulk, hold
    /// back every push for a while (a minting attack is spending our pushes).
    fn note_bad_token(&self, token: Vec<u8>, now: Instant) {
        let lim = &self.0.limits;
        self.0.bad_token_answers.fetch_add(1, Ordering::Relaxed);
        {
            let mut bad = self.0.bad_tokens.lock().expect("bad tokens lock");
            if !bad.contains_key(&token) && bad.len() >= lim.max_bad_tokens {
                bad.retain(|_, until| *until > now);
                if bad.len() >= lim.max_bad_tokens
                    && let Some(soonest) = bad.iter().min_by_key(|(_, u)| **u).map(|(t, _)| t.clone())
                {
                    bad.remove(&soonest);
                }
            }
            bad.insert(token, now + lim.bad_token_pause);
        }
        if lim.bad_token_burst == 0 {
            return;
        }
        let mut recent = self.0.bad_recent.lock().expect("bad recent lock");
        while recent
            .front()
            .is_some_and(|t| now.saturating_duration_since(*t) > lim.bad_token_window)
        {
            recent.pop_front();
        }
        recent.push_back(now);
        if recent.len() >= lim.bad_token_burst {
            recent.clear();
            tracing::warn!(
                "{} bad device tokens within {:?}: holding all pushes for {:?}",
                lim.bad_token_burst,
                lim.bad_token_window,
                lim.bad_token_slowdown
            );
            *self.0.slow_until.lock().expect("slow lock") = Some(now + lim.bad_token_slowdown);
        }
    }

    fn slow_until(&self, now: Instant) -> Option<Instant> {
        self.0
            .slow_until
            .lock()
            .expect("slow lock")
            .filter(|t| *t > now)
    }

    // ----- waking -----

    /// Whether sender slot `slot` of cap `cap_id` may wake now; if so, its window starts.
    fn admit_sender(&self, cap_id: [u8; 16], slot: u16, now: Instant) -> bool {
        let lim = &self.0.limits;
        let mut senders = self.0.senders.lock().expect("senders lock");
        if let Some(last) = senders.get(&(cap_id, slot))
            && now.saturating_duration_since(*last) < lim.sender_window
        {
            return false;
        }
        if !senders.contains_key(&(cap_id, slot)) && senders.len() >= lim.max_senders {
            senders.retain(|_, t| now.saturating_duration_since(*t) < lim.sender_window);
            if senders.len() >= lim.max_senders {
                return true; // untracked: the cap and token windows still apply
            }
        }
        senders.insert((cap_id, slot), now);
        true
    }

    /// Queue a wake for the device behind `inner` from sender slot `sender` (proven by
    /// `token`), merging it with any push already scheduled for that device.
    pub fn wake(&self, inner: CapInner, sender: u16, token: &[u8], preview: Option<Vec<u8>>) {
        let lim = &self.0.limits;
        let now = Instant::now();
        if self.is_retracted(&inner.cap_id)
            || self.is_paused(&inner.apns_token, now)
            || !ct_eq(&inner.sender_token(sender), token)
            || !self.admit_sender(inner.cap_id, sender, now)
        {
            return;
        }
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
        let slow = self.slow_until(now).unwrap_or(now);
        let ready = now.max(cap_ready).max(token_ready).max(slow);
        st.scheduled = true;
        let token = inner.apns_token;
        drop(tokens);
        self.schedule(token, ready);
    }

    /// Put `token`'s push in the first batch due within two windows after `ready`, or open
    /// one a random 0..window later, at least half a window after the batch before it. A new
    /// batch lands before `ready + 1.5 windows` and the next one is past `ready + 2 windows`,
    /// so batches stay at least half a window apart.
    fn schedule(&self, token: Vec<u8>, ready: Instant) {
        let window = self.0.limits.batch_window;
        if window.is_zero() {
            let relay = self.clone();
            tokio::spawn(async move {
                tokio::time::sleep_until(ready).await;
                relay.fire(token).await;
            });
            return;
        }
        let mut b = self.0.batches.lock().expect("batches lock");
        if let Some((_, devices)) = b.due.range_mut(ready..=ready + window * 2).next() {
            devices.push(token);
            return;
        }
        let before = b.due.range(..ready).next_back().map(|(t, _)| *t).or(b.left);
        let earliest = before.map_or(ready, |t| ready.max(t + window / 2));
        let at = earliest + rand::thread_rng().gen_range(Duration::ZERO..window);
        b.due.entry(at).or_default().push(token);
        drop(b);
        let relay = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep_until(at).await;
            let mut devices = {
                let mut b = relay.0.batches.lock().expect("batches lock");
                b.left = Some(b.left.map_or(at, |l| l.max(at)));
                b.due.remove(&at).unwrap_or_default()
            };
            devices.shuffle(&mut rand::thread_rng());
            for token in devices {
                let relay = relay.clone();
                tokio::spawn(async move { relay.fire(token).await });
            }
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
                token: token.clone(),
                preview: st.preview.take(),
            }
        };
        match self.0.pusher.push(push).await {
            PushOutcome::Sent | PushOutcome::Gone => {}
            PushOutcome::BadToken => self.note_bad_token(token, Instant::now()),
            PushOutcome::Failed(e) => tracing::warn!("push failed: {e}"),
        }
    }

    /// Drop rate state nobody needs any more. Run every minute or so.
    pub fn sweep(&self) {
        let now = Instant::now();
        let lim = &self.0.limits;
        self.0
            .tokens
            .lock()
            .expect("tokens lock")
            .retain(|_, st| st.scheduled || st.last_sent.is_some_and(|t| now - t < FORGET_AFTER));
        let w = lim.cap_window;
        self.0
            .caps
            .lock()
            .expect("caps lock")
            .retain(|_, t| now - *t < w);
        let sw = lim.sender_window;
        self.0
            .senders
            .lock()
            .expect("senders lock")
            .retain(|_, t| now - *t < sw);
        self.0.sources.lock().expect("sources lock").retain(|_, b| {
            b.refill(now, lim);
            !b.full(lim)
        });
        let wall = now_ms();
        self.0
            .retracted
            .lock()
            .expect("retracted lock")
            .retain(|_, exp| *exp > wall);
        self.0
            .bad_tokens
            .lock()
            .expect("bad tokens lock")
            .retain(|_, until| *until > now);
    }

    /// Devices currently in the rate table (tests, metrics).
    pub fn tracked(&self) -> usize {
        self.0.tokens.lock().expect("tokens lock").len()
    }

    pub fn stats(&self) -> Stats {
        let now = Instant::now();
        Stats {
            tracked: self.tracked(),
            sources: self.0.sources.lock().expect("sources lock").len(),
            retracted: self.0.retracted.lock().expect("retracted lock").len(),
            bad_tokens: self.0.bad_tokens.lock().expect("bad tokens lock").len(),
            bad_token_answers: self.0.bad_token_answers.load(Ordering::Relaxed),
            slowed: self.slow_until(now).is_some(),
        }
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
/// trickles its body must not hold it. Serve it with connect info
/// (`into_make_service_with_connect_info::<SocketAddr>()`) so per-source limits see the
/// peer's address.
pub fn router(relay: Relay) -> Router {
    let app = Router::new()
        .route(&wake::relay_wake_path(), post(wake_handler))
        .route(&wake::relay_retract_path(), post(retract_handler))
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

/// The source's bucket, then the body (bounded), then JSON. `Err` is the response to send.
async fn post_body<T: serde::de::DeserializeOwned>(relay: &Relay, req: Request) -> Result<T, Response> {
    if !relay.admit(relay.source_of(&req)) {
        return Err(StatusCode::TOO_MANY_REQUESTS.into_response());
    }
    let Ok(bytes) = to_bytes(req.into_body(), MAX_BODY).await else {
        return Err(StatusCode::PAYLOAD_TOO_LARGE.into_response());
    };
    serde_json::from_slice::<T>(&bytes).map_err(|_| StatusCode::BAD_REQUEST.into_response())
}

async fn wake_handler(State(relay): State<Relay>, req: Request) -> Response {
    let req: WakeRequest = match post_body(&relay, req).await {
        Ok(r) => r,
        Err(resp) => return resp,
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
        relay.wake(inner, req.sender, &req.token.0, req.preview.map(|p| p.0));
    }
    StatusCode::ACCEPTED.into_response()
}

async fn retract_handler(State(relay): State<Relay>, req: Request) -> Response {
    let req: RetractRequest = match post_body(&relay, req).await {
        Ok(r) => r,
        Err(resp) => return resp,
    };
    if req.cap.0.len() > MAX_CAP_LEN || req.token.0.len() > MAX_TOKEN_LEN {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if let Some(inner) = relay.open(&req.cap.0) {
        relay.retract(&inner, &req.token.0);
    }
    StatusCode::ACCEPTED.into_response()
}

#[cfg(test)]
mod tests;
