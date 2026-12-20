//! rainshadow-push: the push relay (SPEC.md §8.9).
//!
//! Senders post a member's opaque wake capability; the relay opens it (only the relay can)
//! and sends a push to the address inside: APNs (iOS), FCM or Web Push (Android, the
//! latter through UnifiedPush). A wake that carries a sealed preview becomes a push of its own,
//! without a collapse ID and in order per device, so the lock screen shows each message;
//! content-free wakes are merged per device into one collapsing push that says how many it
//! stands for. Pushes leave in batches at a jittered interval, devices in random order, so
//! devices woken together are harder to link by timing. The relay keeps no table of tokens
//! beyond a few minutes of in-memory rate state, logs no tokens, caps, IPs or timing, and
//! answers every well-formed wake with 202 so callers can't probe which caps are live.
//!
//! Bursts are allowed, floods are not: each sender slot of a cap has a token bucket
//! (`sender_burst` wakes at once, refilled over `sender_pause`). When it runs dry the slot
//! is paused for `sender_pause`: the wake that hit the limit still goes, flagged so the
//! device can say that more is waiting, and the rest are dropped, not folded, so one sender
//! can't spend a cap's pushes. Each device has the same bucket for its preview pushes
//! across all caps and senders (`device_burst`).
//!
//! Anyone with the relay's public key can mint caps for made-up addresses, so the relay
//! also bounds what one source can cost it: a token bucket per client IP on every POST, a
//! pause on addresses the platform calls bad (and on Web Push endpoints it won't post to:
//! private hosts, hosts that don't resolve), a brief slowdown of all pushing when bad
//! addresses come in bulk,
//! and a ceiling on preview pushes waiting to leave. A cap's publisher can retract it
//! (`POST /v1/retract`), which the relay remembers until the cap would have expired.
//!
//! The rainshadow server is not involved: the relay never learns mailboxes, groups or
//! servers.

pub mod apns;
pub mod fcm;
pub mod keys;
pub mod pusher;
pub mod webpush;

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
use rainshadow_proto::b64::B64;
use rainshadow_proto::wake::{
    self, CapInner, MAX_CAP_LEN, MAX_PREVIEW_LEN, PushAddress, RelayInfo, RetractRequest,
    WakeRequest,
};
use rand::Rng;
use rand::seq::SliceRandom;
use tokio::time::Instant;

pub use apns::{ApnsConfig, ApnsPusher};
pub use fcm::FcmPusher;
pub use keys::{KeyFile, RelayKeys};
pub use pusher::{MultiPusher, NoopPusher, Push, PushOutcome, Pusher};
pub use webpush::{WebPushConfig, WebPushPusher};

/// Largest request body: a max cap and a max preview as base64, plus JSON framing.
pub const MAX_BODY: usize = (MAX_CAP_LEN + MAX_PREVIEW_LEN) / 3 * 4 + 256;
/// Upper bound on what one tracked device costs in memory: address, a folded preview,
/// folded caps, buckets and map overhead. `Limits::max_tokens` times this must fit the relay's
/// container (anyone can mint caps for made-up tokens and fill the table with the largest
/// state an entry holds).
pub const MAX_TOKEN_STATE_BYTES: usize = 2 * MAX_TOKEN_LEN + MAX_PREVIEW_LEN + MAX_CAPS_PER_PUSH * 16 + 192;
/// Upper bound on one preview push waiting in a batch: address, preview, framing.
pub const MAX_PENDING_BYTES: usize = MAX_TOKEN_LEN + MAX_PREVIEW_LEN + 64;
/// Longest address key ([`PushAddress::key`]) the relay acts on: a Web Push endpoint.
pub const MAX_TOKEN_LEN: usize = wake::MAX_ENDPOINT_LEN;
/// A request has this long, head to response (SPEC §6.5 for the server's).
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Requests in flight at once across all routes; more wait, then time out.
const MAX_IN_FLIGHT: usize = 256;

#[derive(Clone, Debug)]
pub struct Limits {
    /// At most one folded (content-free) push per cap (one group on one device) per this
    /// long.
    pub cap_window: Duration,
    /// At most one folded push per device per this long.
    pub token_window: Duration,
    /// Wakes one sender slot of a cap (one member device waking one group on one device)
    /// may send at once; its bucket refills to this over `sender_pause`. 0: no limit.
    pub sender_burst: u32,
    /// When a slot's bucket runs dry, the slot is paused this long: the wake that hit the
    /// limit is pushed, flagged `paused`, and the rest are dropped (not folded, so one
    /// sender can neither spend the cap's pushes nor crowd out other senders). Also the
    /// bucket's refill period, so a slot comes back from a pause with a full bucket.
    pub sender_pause: Duration,
    /// Preview pushes one device may get at once, across all its caps and senders; refills
    /// over `device_pause`. 0: no limit.
    pub device_burst: u32,
    /// The device's pause when its bucket runs dry; also its refill period.
    pub device_pause: Duration,
    /// Preview pushes waiting in batches at once, across all devices (bounds memory:
    /// `max_pending * MAX_PENDING_BYTES`). Past it, a wake with a preview is folded like a
    /// content-free one.
    pub max_pending: usize,
    /// Sender slots tracked at once (bounds memory). When full, idle slots (full bucket,
    /// not paused) are dropped first; if it is still full, the new slot goes untracked.
    pub max_senders: usize,
    /// Pushes leave in batches: a device ready to push joins a batch due within two of these
    /// after that time, or opens one that leaves a random 0..this later (and at least half of
    /// this after the batch before it). So a push waits at most two of these. Pushes in a
    /// batch go out together, devices in random order and each device's pushes in order.
    /// Zero sends each push as soon as it is ready (tests).
    pub batch_window: Duration,
    /// Devices tracked at once; wakes for new devices beyond this are dropped. Bounded by
    /// memory: `max_tokens * MAX_TOKEN_STATE_BYTES` (57 MiB at the default) must fit the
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
            sender_burst: 20,
            sender_pause: Duration::from_secs(60),
            device_burst: 60,
            device_pause: Duration::from_secs(60),
            max_pending: 4096,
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

/// A token bucket: `burst` at once, refilled at `rate` a second up to `burst`.
#[derive(Clone, Copy)]
struct Bucket {
    tokens: f64,
    at: Instant,
}

impl Bucket {
    fn full_at(now: Instant, burst: u32) -> Self {
        Self {
            tokens: f64::from(burst),
            at: now,
        }
    }

    fn refill(&mut self, now: Instant, rate: f64, burst: u32) {
        let cap = f64::from(burst);
        if rate.is_finite() {
            let gained = now.saturating_duration_since(self.at).as_secs_f64() * rate;
            self.tokens = (self.tokens + gained).min(cap);
        } else {
            self.tokens = cap;
        }
        self.at = now;
    }

    fn full(&self, burst: u32) -> bool {
        self.tokens >= f64::from(burst)
    }

    fn take(&mut self) -> bool {
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

/// Tokens a second that refill `burst` over `period`.
fn refill_rate(burst: u32, period: Duration) -> f64 {
    let s = period.as_secs_f64();
    if s > 0.0 { f64::from(burst) / s } else { f64::INFINITY }
}

/// A bucket and the pause that follows running it dry.
struct Limited {
    bucket: Bucket,
    paused_until: Option<Instant>,
}

/// What a limited bucket says about one more wake.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Admit {
    Go,
    /// The wake that empties the bucket: it goes, flagged, and the pause starts.
    Notice,
    /// Inside a pause.
    Drop,
}

impl Limited {
    fn new(now: Instant, burst: u32) -> Self {
        Self {
            bucket: Bucket::full_at(now, burst),
            paused_until: None,
        }
    }

    fn admit(&mut self, now: Instant, burst: u32, pause: Duration) -> Admit {
        if burst == 0 {
            return Admit::Go;
        }
        if let Some(until) = self.paused_until {
            if until > now {
                return Admit::Drop;
            }
            self.paused_until = None;
        }
        self.bucket.refill(now, refill_rate(burst, pause), burst);
        if self.bucket.take() {
            Admit::Go
        } else {
            self.paused_until = Some(now + pause);
            Admit::Notice
        }
    }

    /// Nothing worth remembering: a full bucket and no pause.
    fn idle(&mut self, now: Instant, burst: u32, pause: Duration) -> bool {
        self.bucket.refill(now, refill_rate(burst, pause), burst);
        self.bucket.full(burst) && self.paused_until.is_none_or(|u| u <= now)
    }

    fn paused(&self, now: Instant) -> bool {
        self.paused_until.is_some_and(|u| u > now)
    }
}

struct TokenState {
    address: PushAddress,
    /// The last push of any kind (rate state is forgotten `FORGET_AFTER` after it).
    last_sent: Option<Instant>,
    /// The last folded push (`token_window`).
    last_folded: Option<Instant>,
    /// A folded push is scheduled.
    scheduled: bool,
    /// Wakes folded into it, and whether one of them hit a sender's limit.
    folded: u32,
    paused: bool,
    /// Latest preview folded in (only while preview pushes are degraded to folding).
    preview: Option<Vec<u8>>,
    caps: Vec<[u8; 16]>,
    /// Preview pushes to this device.
    device: Limited,
}

impl TokenState {
    fn new(address: PushAddress, now: Instant, lim: &Limits) -> Self {
        Self {
            address,
            last_sent: None,
            last_folded: None,
            scheduled: false,
            folded: 0,
            paused: false,
            preview: None,
            caps: Vec::new(),
            device: Limited::new(now, lim.device_burst),
        }
    }
}

/// One push waiting to leave: a device's folded push (built when it leaves, from the
/// device's state) or a preview push of its own.
enum Job {
    Folded(Vec<u8>),
    Preview(Push),
}

impl Job {
    fn token(&self) -> &[u8] {
        match self {
            Job::Folded(t) => t,
            Job::Preview(p) => p.token(),
        }
    }
}

#[derive(Default)]
struct Batches {
    due: BTreeMap<Instant, Vec<Job>>,
    /// When the last batch left.
    left: Option<Instant>,
}

struct Inner {
    keys: RelayKeys,
    pusher: Arc<dyn Pusher>,
    limits: Limits,
    tokens: Mutex<HashMap<Vec<u8>, TokenState>>,
    caps: Mutex<HashMap<[u8; 16], Instant>>,
    /// Each (cap ID, sender slot)'s bucket.
    senders: Mutex<HashMap<([u8; 16], u16), Limited>>,
    sources: Mutex<HashMap<IpAddr, Bucket>>,
    /// Retracted cap IDs with the cap's expiry (ms since the epoch).
    retracted: Mutex<HashMap<[u8; 16], u64>>,
    /// Tokens Apple called bad, each until when wakes for it are dropped.
    bad_tokens: Mutex<HashMap<Vec<u8>, Instant>>,
    /// Recent `BadDeviceToken` answers (at most `bad_token_burst` kept).
    bad_recent: Mutex<VecDeque<Instant>>,
    /// While set and in the future, no push leaves before it.
    slow_until: Mutex<Option<Instant>>,
    /// Batches due to leave: when, and the pushes in each.
    batches: Mutex<Batches>,
    /// Preview pushes waiting in batches.
    pending: AtomicUsize,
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
    /// Preview pushes waiting to leave.
    pub pending: usize,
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
            pending: AtomicUsize::new(0),
            bad_token_answers: AtomicUsize::new(0),
        }))
    }

    pub fn limits(&self) -> &Limits {
        &self.0.limits
    }

    /// Open a cap; `None` for anything the relay won't act on (unknown key, bad seal,
    /// expired, an address of the wrong shape). Callers can't tell these apart.
    pub fn open(&self, cap: &[u8]) -> Option<CapInner> {
        let key = self.0.keys.get(wake::cap_key_id(cap)?)?;
        let inner = wake::open_cap(key, cap).ok()?;
        let now = now_ms();
        // A cap lives at most CAP_LIFETIME_MS (SPEC §8.9); anyone with the relay's public
        // key can mint one, so a claimed expiry far in the future is refused rather than
        // honoured until the relay key is retired.
        (inner.expires_ms > now
            && inner.expires_ms <= now + wake::CAP_LIFETIME_MS + CAP_EXPIRY_SLACK_MS
            && inner.address.is_valid()
            && inner.address.key().len() <= MAX_TOKEN_LEN)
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
                b.refill(now, lim.source_rate, lim.source_burst);
                !b.full(lim.source_burst)
            });
            if sources.len() >= lim.max_sources {
                return true; // untracked rather than refused: a full table isn't a lockout
            }
        }
        let b = sources
            .entry(source)
            .or_insert_with(|| Bucket::full_at(now, lim.source_burst));
        b.refill(now, lim.source_rate, lim.source_burst);
        b.take()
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
        if inner.expires_ms <= now || !ct_eq(inner.address.key(), token) {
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

    fn is_bad(&self, token: &[u8], now: Instant) -> bool {
        self.0
            .bad_tokens
            .lock()
            .expect("bad tokens lock")
            .get(token)
            .is_some_and(|until| *until > now)
    }

    /// The platform said `token` (an address key) is bad: pause it, and if bad answers are
    /// coming in bulk, hold back every push for a while (a minting attack is spending our
    /// pushes).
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

    /// One more wake from sender slot `slot` of cap `cap_id`: whether it goes, goes with
    /// the pause notice, or is dropped.
    fn admit_sender(&self, cap_id: [u8; 16], slot: u16, now: Instant) -> Admit {
        let lim = &self.0.limits;
        if lim.sender_burst == 0 {
            return Admit::Go;
        }
        let mut senders = self.0.senders.lock().expect("senders lock");
        let key = (cap_id, slot);
        if !senders.contains_key(&key) && senders.len() >= lim.max_senders {
            senders.retain(|_, s| !s.idle(now, lim.sender_burst, lim.sender_pause));
            if senders.len() >= lim.max_senders {
                return Admit::Go; // untracked: the device's limits still apply
            }
        }
        senders
            .entry(key)
            .or_insert_with(|| Limited::new(now, lim.sender_burst))
            .admit(now, lim.sender_burst, lim.sender_pause)
    }

    /// Queue a wake for the device behind `inner` from sender slot `sender` (proven by
    /// `token`). With a preview it becomes a push of its own; without one it is merged
    /// with the device's pending folded push.
    pub fn wake(&self, inner: CapInner, sender: u16, token: &[u8], preview: Option<Vec<u8>>) {
        let lim = &self.0.limits;
        let now = Instant::now();
        let key = inner.address.key().to_vec();
        if self.is_retracted(&inner.cap_id)
            || self.is_bad(&key, now)
            || !ct_eq(&inner.sender_token(sender), token)
        {
            return;
        }
        let mut notice = match self.admit_sender(inner.cap_id, sender, now) {
            Admit::Drop => return,
            Admit::Notice => true,
            Admit::Go => false,
        };
        let mut tokens = self.0.tokens.lock().expect("tokens lock");
        if !tokens.contains_key(&key) && tokens.len() >= lim.max_tokens {
            tracing::warn!("rate table full; wake dropped");
            return;
        }
        let st = tokens
            .entry(key.clone())
            .or_insert_with(|| TokenState::new(inner.address.clone(), now, lim));
        // Same key, possibly new details (an APNs environment, Web Push keys): the latest
        // cap's address is the one to push to.
        st.address = inner.address.clone();
        let slow = self.slow_until(now).unwrap_or(now);
        // A preview is a push of its own, unless too many are already waiting to leave.
        if preview.is_some() && self.0.pending.load(Ordering::Relaxed) < lim.max_pending {
            match st.device.admit(now, lim.device_burst, lim.device_pause) {
                Admit::Drop => return,
                Admit::Notice => notice = true,
                Admit::Go => {}
            }
            let push = Push {
                address: inner.address,
                preview,
                collapse: false,
                folded: 1,
                paused: notice,
            };
            drop(tokens);
            self.0.pending.fetch_add(1, Ordering::Relaxed);
            self.schedule(Job::Preview(push), now.max(slow));
            return;
        }
        if preview.is_some() {
            st.preview = preview;
        }
        st.folded = st.folded.saturating_add(1);
        st.paused |= notice;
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
        let token_ready = st.last_folded.map(|t| t + lim.token_window).unwrap_or(now);
        let ready = now.max(cap_ready).max(token_ready).max(slow);
        st.scheduled = true;
        drop(tokens);
        self.schedule(Job::Folded(key), ready);
    }

    /// Put `job` in the first batch due within two windows after `ready`, or open one a
    /// random 0..window later, at least half a window after the batch before it. A new
    /// batch lands before `ready + 1.5 windows` and the next one is past `ready + 2 windows`,
    /// so batches stay at least half a window apart. A batch leaves with its devices in
    /// random order and each device's pushes in the order they arrived.
    fn schedule(&self, job: Job, ready: Instant) {
        let window = self.0.limits.batch_window;
        if window.is_zero() {
            let relay = self.clone();
            tokio::spawn(async move {
                tokio::time::sleep_until(ready).await;
                relay.fire(job).await;
            });
            return;
        }
        let mut b = self.0.batches.lock().expect("batches lock");
        if let Some((_, jobs)) = b.due.range_mut(ready..=ready + window * 2).next() {
            jobs.push(job);
            return;
        }
        let before = b.due.range(..ready).next_back().map(|(t, _)| *t).or(b.left);
        let earliest = before.map_or(ready, |t| ready.max(t + window / 2));
        let at = earliest + rand::thread_rng().gen_range(Duration::ZERO..window);
        b.due.entry(at).or_default().push(job);
        drop(b);
        let relay = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep_until(at).await;
            let jobs = {
                let mut b = relay.0.batches.lock().expect("batches lock");
                b.left = Some(b.left.map_or(at, |l| l.max(at)));
                b.due.remove(&at).unwrap_or_default()
            };
            let mut by_device: Vec<(Vec<u8>, Vec<Job>)> = Vec::new();
            let mut index: HashMap<Vec<u8>, usize> = HashMap::new();
            for job in jobs {
                let token = job.token().to_vec();
                let i = *index.entry(token.clone()).or_insert_with(|| {
                    by_device.push((token, Vec::new()));
                    by_device.len() - 1
                });
                by_device[i].1.push(job);
            }
            by_device.shuffle(&mut rand::thread_rng());
            for (_, jobs) in by_device {
                let relay = relay.clone();
                tokio::spawn(async move {
                    for job in jobs {
                        relay.fire(job).await;
                    }
                });
            }
        });
    }

    async fn fire(&self, job: Job) {
        let now = Instant::now();
        let push = {
            let mut tokens = self.0.tokens.lock().expect("tokens lock");
            match job {
                Job::Preview(p) => {
                    self.0.pending.fetch_sub(1, Ordering::Relaxed);
                    if let Some(st) = tokens.get_mut(p.token()) {
                        st.last_sent = Some(now);
                    }
                    p
                }
                Job::Folded(token) => {
                    let Some(st) = tokens.get_mut(&token) else {
                        return;
                    };
                    st.scheduled = false;
                    st.last_sent = Some(now);
                    st.last_folded = Some(now);
                    let mut caps = self.0.caps.lock().expect("caps lock");
                    for c in st.caps.drain(..) {
                        caps.insert(c, now);
                    }
                    let push = Push {
                        address: st.address.clone(),
                        preview: st.preview.take(),
                        collapse: true,
                        folded: st.folded.max(1),
                        paused: st.paused,
                    };
                    st.folded = 0;
                    st.paused = false;
                    push
                }
            }
        };
        let token = push.token().to_vec();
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
        self.0.tokens.lock().expect("tokens lock").retain(|_, st| {
            st.scheduled
                || st.device.paused(now)
                || st.last_sent.is_some_and(|t| now - t < FORGET_AFTER)
        });
        let w = lim.cap_window;
        self.0
            .caps
            .lock()
            .expect("caps lock")
            .retain(|_, t| now - *t < w);
        self.0
            .senders
            .lock()
            .expect("senders lock")
            .retain(|_, s| !s.idle(now, lim.sender_burst, lim.sender_pause));
        self.0.sources.lock().expect("sources lock").retain(|_, b| {
            b.refill(now, lim.source_rate, lim.source_burst);
            !b.full(lim.source_burst)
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
            pending: self.0.pending.load(Ordering::Relaxed),
            bad_token_answers: self.0.bad_token_answers.load(Ordering::Relaxed),
            slowed: self.slow_until(now).is_some(),
        }
    }

    pub fn info(&self) -> RelayInfo {
        RelayInfo {
            software: "rainshadow-push".into(),
            keys: self.0.keys.public(),
            vapid: self
                .0
                .keys
                .vapid_seed()
                .and_then(|s| webpush::vapid_key(s).ok())
                .map(|k| B64(rainshadow_proto::b64::decode(&webpush::vapid_public(&k)).unwrap_or_default())),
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
