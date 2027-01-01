//! `rainshadow-bot`: the bot gateway (SPEC §8.13).
//!
//! A bot is an ordinary member with its own identity, run headless and always on. It joins a
//! network on an invite link like a person, says it is a bot (`AppBody::Bot`), and is added
//! to channels with `/invite`. The program that decides what the bot says (the *bot
//! program*) never touches MLS: it talks to this gateway over a small local HTTP API.
//!
//! * [`Gateway`] owns the [`Client`], filters its events through a [`Scope`] and keeps the
//!   last [`RING`] of them for `GET /v1/events` (server-sent events, resumable by ID).
//! * [`router`] is the API, behind one bearer token.
//! * [`forward`] POSTs each event to a URL instead, signed with HMAC-SHA256, and posts the
//!   reply it gets back, for bot programs that are a single web handler.
//! * `POST /v1/file` shares a file and `POST /v1/file/get` fetches one, unless the scope
//!   says `no_files`.
//! * `POST /v1/status` sets the bot's activity line ("thinking…"), through a
//!   [`StatusLimiter`] that coalesces bursts.
//!
//! The gateway decrypts everything in every channel the bot is in. The scope limits what
//! the API hands out; it doesn't limit what the gateway (or whoever controls its host)
//! can read.

use std::collections::{HashMap, VecDeque};
use std::convert::Infallible;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures::Stream;
use rainshadow_core::{BufferId, ChatLine, Client, ClientError, Event, LineKind, MsgId, NetworkId};
use rainshadow_dto::{
    BufferDto, BufferRef, ChatLineDto, ErrorDto, EventDto, HistoryPageDto, MemberDto, NetworkDto, msgid_from_str,
    network_from_str,
};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

/// Events kept for `GET /v1/events?since=…`. A bot program that was away longer than this
/// gets a `lagged` event and reads history instead.
pub const RING: usize = 1024;
/// Most lines one history request returns.
pub const MAX_PAGE: usize = 500;
/// At most one activity line goes out per buffer this often; later ones in between are
/// coalesced (the latest wins) and sent when the gap is over.
pub const STATUS_GAP: Duration = Duration::from_secs(3);
/// ... and at most this many per buffer per minute; past that `/v1/status` answers 429.
/// Clears don't count.
pub const STATUS_PER_MINUTE: usize = 10;

// ---------------------------------------------------------------------------------------
// Scope
// ---------------------------------------------------------------------------------------

/// What the API hands out and accepts. The default is everything the bot is in.
#[derive(Clone, Debug, Default)]
pub struct Scope {
    /// `None`: every channel. Otherwise only these: `#name` matches the listed channel of
    /// that name and every secret channel called that; `#name~tag` only that one channel.
    /// Network and status buffers are left out once this is set.
    pub channels: Option<Vec<String>>,
    /// Direct messages are left out.
    pub no_queries: bool,
    /// Nothing is sent: the write routes answer 403.
    pub read_only: bool,
    /// No files are shared or fetched: the file routes answer 403, and forward mode drops
    /// the files in an answer.
    pub no_files: bool,
}

impl Scope {
    /// Whether a channel titled `title` (`#name`, or `#name~tag` for a secret one) is in.
    pub fn channel_ok(&self, title: &str) -> bool {
        let Some(list) = &self.channels else { return true };
        list.iter().any(|c| {
            title.eq_ignore_ascii_case(c)
                || (!c.contains('~')
                    && title.len() > c.len()
                    && title.is_char_boundary(c.len())
                    && title[..c.len()].eq_ignore_ascii_case(c)
                    && title[c.len()..].starts_with('~'))
        })
    }
}

// ---------------------------------------------------------------------------------------
// Gateway
// ---------------------------------------------------------------------------------------

/// One event as the bot program sees it. `id` increases by one per event, for `since`.
#[derive(Clone, Debug, Serialize)]
pub struct Outgoing {
    pub id: u64,
    /// `None` on a `lagged` marker.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event: Option<EventDto>,
    /// Events were lost here (the gateway fell behind, or `since` is older than the ring):
    /// read history to catch up.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub lagged: bool,
    /// For [`forward`]: someone else's message, where a reply goes.
    #[serde(skip)]
    reply_to: Option<(BufferId, MsgId)>,
}

pub struct Gateway {
    client: Arc<Client>,
    scope: Scope,
    /// Channel titles by buffer, for the scope check (events carry only the buffer).
    titles: Mutex<HashMap<BufferId, String>>,
    ring: Mutex<VecDeque<Arc<Outgoing>>>,
    next_id: AtomicU64,
    live: broadcast::Sender<Arc<Outgoing>>,
    status: StatusLimiter,
}

impl Gateway {
    pub async fn new(client: Arc<Client>, scope: Scope) -> Arc<Self> {
        let (live, _) = broadcast::channel(RING);
        let gw = Arc::new(Gateway {
            client,
            scope,
            titles: Mutex::new(HashMap::new()),
            ring: Mutex::new(VecDeque::with_capacity(RING)),
            next_id: AtomicU64::new(1),
            live,
            status: StatusLimiter::default(),
        });
        gw.refresh_titles().await;
        gw
    }

    pub fn client(&self) -> &Arc<Client> {
        &self.client
    }

    pub fn scope(&self) -> &Scope {
        &self.scope
    }

    /// Live events after filtering (what [`forward`] reads).
    pub fn subscribe(&self) -> broadcast::Receiver<Arc<Outgoing>> {
        self.live.subscribe()
    }

    async fn refresh_titles(&self) {
        let bufs = self.client.buffers().await;
        let mut t = self.titles.lock().unwrap();
        t.clear();
        for b in bufs {
            t.insert(b.id, b.title);
        }
    }

    /// Whether `b` is inside the scope.
    pub async fn allowed(&self, b: &BufferId) -> bool {
        match b {
            BufferId::Status | BufferId::Network(_) => self.scope.channels.is_none(),
            BufferId::Query { .. } => !self.scope.no_queries,
            BufferId::Channel { .. } => {
                if self.scope.channels.is_none() {
                    return true;
                }
                let known = self.titles.lock().unwrap().get(b).cloned();
                let title = match known {
                    Some(t) => t,
                    None => {
                        self.refresh_titles().await;
                        match self.titles.lock().unwrap().get(b) {
                            Some(t) => t.clone(),
                            None => return false,
                        }
                    }
                };
                self.scope.channel_ok(&title)
            }
        }
    }

    /// Read the client's events until it shuts down: keep channel titles current, drop
    /// what's out of scope or none of the bot program's business, number the rest.
    pub fn spawn_pump(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let gw = self.clone();
        let mut rx = gw.client.subscribe();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(ev) => gw.take(ev).await,
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!("fell {n} events behind the client");
                        gw.refresh_titles().await;
                        gw.publish(None, None);
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        })
    }

    async fn take(&self, ev: Event) {
        match &ev {
            Event::BufferOpened(b) | Event::BufferUpdated(b) => {
                self.titles.lock().unwrap().insert(b.id.clone(), b.title.clone());
            }
            Event::BufferRenamed { from, to } => {
                let mut t = self.titles.lock().unwrap();
                t.remove(from);
                t.insert(to.id.clone(), to.title.clone());
            }
            _ => {}
        }
        let buffer = match &ev {
            Event::Line(l) | Event::LineUpdated(l) | Event::SeamUpdated(l) => Some(&l.buffer),
            Event::LineRemoved { buffer, .. }
            | Event::BufferClosed(buffer)
            | Event::Topic { buffer, .. }
            | Event::MembersChanged(buffer)
            | Event::HistoryChanged(buffer)
            | Event::Status { buffer, .. } => Some(buffer),
            Event::BufferOpened(b) => Some(&b.id),
            Event::BufferRenamed { to, .. } => Some(&to.id),
            Event::Error { buffer, .. } => Some(buffer.as_ref().unwrap_or(&BufferId::Status)),
            Event::NetworkJoined(_) | Event::NetworkLeft(_) | Event::Connectivity { .. } => None,
            // Other bots' activity lines: not something for a bot to act on (two bots
            // answering each other's "thinking…" would loop).
            Event::Activity(_) => return,
            // Unread counts, devices, recovery, notifications, key comparisons: the bot's own
            // housekeeping, not something to act on.
            _ => return,
        };
        if let Some(b) = buffer
            && !self.allowed(b).await
        {
            return;
        }
        let reply_to = match &ev {
            Event::Line(l) => reply_target(l),
            _ => None,
        };
        self.publish(Some(EventDto::from(&ev)), reply_to);
    }

    fn publish(&self, event: Option<EventDto>, reply_to: Option<(BufferId, MsgId)>) {
        let out = Arc::new(Outgoing {
            id: self.next_id.fetch_add(1, Ordering::SeqCst),
            lagged: event.is_none(),
            event,
            reply_to,
        });
        {
            let mut ring = self.ring.lock().unwrap();
            if ring.len() == RING {
                ring.pop_front();
            }
            ring.push_back(out.clone());
        }
        let _ = self.live.send(out);
    }

    /// Events after `since` still in the ring, and whether some were lost before them.
    fn replay(&self, since: u64) -> (Vec<Arc<Outgoing>>, bool) {
        let ring = self.ring.lock().unwrap();
        let first = ring.front().map(|o| o.id).unwrap_or(self.next_id.load(Ordering::SeqCst));
        let lost = since + 1 < first;
        (ring.iter().filter(|o| o.id > since).cloned().collect(), lost)
    }

    async fn network(&self, given: Option<&str>) -> Result<NetworkId, ApiError> {
        if let Some(s) = given {
            return network_from_str(s).map_err(ApiError::from);
        }
        let nets = self.client.networks().await;
        match nets.as_slice() {
            [one] => Ok(one.id),
            [] => Err(ApiError::new(StatusCode::CONFLICT, "no_network", "the bot isn't on a network yet")),
            _ => Err(ApiError::invalid("the bot is on several networks: say which one (network)")),
        }
    }

    async fn buffer(&self, r: &BufferRef) -> Result<BufferId, ApiError> {
        let b = BufferId::try_from(r)?;
        if !self.allowed(&b).await {
            return Err(ApiError::out_of_scope());
        }
        Ok(b)
    }

    fn files_ok(&self) -> Result<(), ApiError> {
        if self.scope.no_files {
            return Err(ApiError::new(StatusCode::FORBIDDEN, "no_files", "this gateway doesn't share or fetch files"));
        }
        Ok(())
    }

    fn writable(&self) -> Result<(), ApiError> {
        if self.scope.read_only {
            return Err(ApiError::new(StatusCode::FORBIDDEN, "read_only", "this gateway is read-only"));
        }
        Ok(())
    }

    /// Set (or clear, `text: None`) the bot's activity line in `b`, through the limiter:
    /// sent now, coalesced and sent when [`STATUS_GAP`] is over, or refused.
    pub async fn set_status(
        self: &Arc<Self>,
        b: &BufferId,
        text: Option<String>,
        thread: Option<MsgId>,
    ) -> Result<(), ApiError> {
        let u = StatusUpdate { text, thread };
        match self.status.admit(b, u.clone(), tokio::time::Instant::now()) {
            Admit::Now => {
                self.client.set_activity(b, u.text.as_deref(), u.thread).await?;
            }
            Admit::Later(due) => {
                let (gw, b) = (self.clone(), b.clone());
                tokio::spawn(async move {
                    tokio::time::sleep_until(due).await;
                    if let Some(u) = gw.status.take_due(&b, tokio::time::Instant::now())
                        && let Err(e) = gw.client.set_activity(&b, u.text.as_deref(), u.thread).await
                    {
                        tracing::warn!("couldn't send the bot's activity line: {e}");
                    }
                });
            }
            Admit::Coalesced | Admit::Skip => {}
            Admit::Limited => {
                return Err(ApiError::new(
                    StatusCode::TOO_MANY_REQUESTS,
                    "rate_limited",
                    format!("at most {STATUS_PER_MINUTE} activity lines a minute per buffer"),
                ));
            }
        }
        Ok(())
    }
}

/// One activity line as `/v1/status` was given it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct StatusUpdate {
    text: Option<String>,
    thread: Option<MsgId>,
}

#[derive(Debug, PartialEq, Eq)]
enum Admit {
    /// Send it now.
    Now,
    /// Held back: send what's pending at this instant ([`StatusLimiter::take_due`]).
    Later(tokio::time::Instant),
    /// Replaced the one already held back.
    Coalesced,
    /// A clear with nothing showing: nothing to send.
    Skip,
    Limited,
}

#[derive(Default)]
struct StatusSlot {
    /// When lines went out, within the last minute.
    sent: VecDeque<tokio::time::Instant>,
    pending: Option<StatusUpdate>,
    /// A task will send `pending`.
    armed: bool,
    /// The last thing sent was a clear: another one says nothing new.
    quiet: bool,
}

/// Per buffer: at most one activity line per [`STATUS_GAP`] (bursts coalesce, the latest
/// wins) and [`STATUS_PER_MINUTE`] a minute. A clear always goes at once and drops a
/// held-back line, so an indicator never sticks because of the limit.
#[derive(Default)]
pub struct StatusLimiter {
    slots: Mutex<HashMap<BufferId, StatusSlot>>,
}

impl StatusLimiter {
    fn admit(&self, b: &BufferId, u: StatusUpdate, now: tokio::time::Instant) -> Admit {
        let mut slots = self.slots.lock().unwrap();
        let s = slots.entry(b.clone()).or_default();
        while s.sent.front().is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(60)) {
            s.sent.pop_front();
        }
        if u.text.is_none() {
            let had = s.pending.take().is_some();
            if s.quiet && !had {
                return Admit::Skip;
            }
            s.quiet = true;
            return Admit::Now;
        }
        if s.pending.is_some() {
            s.pending = Some(u);
            return Admit::Coalesced;
        }
        if s.sent.len() >= STATUS_PER_MINUTE {
            return Admit::Limited;
        }
        s.quiet = false;
        match s.sent.back() {
            Some(last) if now < *last + STATUS_GAP => {
                let due = *last + STATUS_GAP;
                s.pending = Some(u);
                s.armed = true;
                Admit::Later(due)
            }
            _ => {
                s.sent.push_back(now);
                Admit::Now
            }
        }
    }

    /// What's held back for `b`, now that its turn came (counted as sent).
    fn take_due(&self, b: &BufferId, now: tokio::time::Instant) -> Option<StatusUpdate> {
        let mut slots = self.slots.lock().unwrap();
        let s = slots.get_mut(b)?;
        s.armed = false;
        let u = s.pending.take()?;
        s.sent.push_back(now);
        Some(u)
    }

    /// The bot said something in `b`: that clears its line for everyone, so a held-back
    /// one mustn't bring it back.
    fn spoke(&self, b: &BufferId) {
        if let Some(s) = self.slots.lock().unwrap().get_mut(b) {
            s.pending = None;
            s.quiet = true;
        }
    }
}

fn is_conversation(b: &BufferId) -> bool {
    matches!(b, BufferId::Channel { .. } | BufferId::Query { .. })
}

/// Someone else's message (not a notice, not mine): where a reply to it goes.
fn reply_target(l: &ChatLine) -> Option<(BufferId, MsgId)> {
    if l.mine || l.kind == LineKind::Notice {
        return None;
    }
    l.id.map(|id| (l.buffer.clone(), id))
}

// ---------------------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------------------

/// `{"kind": …, "message": …}` with a status to match.
#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    body: ErrorDto,
}

impl ApiError {
    fn new(status: StatusCode, kind: &str, message: impl Into<String>) -> Self {
        ApiError { status, body: ErrorDto { kind: kind.into(), message: message.into() } }
    }
    fn invalid(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid", message)
    }
    fn out_of_scope() -> Self {
        Self::new(StatusCode::FORBIDDEN, "out_of_scope", "outside this gateway's scope")
    }
}

impl From<ErrorDto> for ApiError {
    fn from(body: ErrorDto) -> Self {
        let status = match body.kind.as_str() {
            "invalid" | "ambiguous_channel" | "ambiguous_msgid" => StatusCode::BAD_REQUEST,
            k if k.starts_with("no_such") => StatusCode::NOT_FOUND,
            "not_permitted" => StatusCode::FORBIDDEN,
            "no_server" | "offline" | "transport" => StatusCode::BAD_GATEWAY,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        ApiError { status, body }
    }
}

impl From<ClientError> for ApiError {
    fn from(e: ClientError) -> Self {
        ErrorDto::from(e).into()
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(self.body)).into_response()
    }
}

type ApiResult<T> = Result<Json<T>, ApiError>;

// ---------------------------------------------------------------------------------------
// HTTP API
// ---------------------------------------------------------------------------------------

/// The bot API. Every route but `/healthz` needs `Authorization: Bearer <token>`.
pub fn router(gw: Arc<Gateway>, token: String) -> Router {
    let token = Arc::new(token);
    let api = Router::new()
        .route("/v1/me", get(me))
        .route("/v1/buffers", get(buffers))
        .route("/v1/events", get(events))
        .route("/v1/resolve", post(resolve))
        .route("/v1/history", post(history))
        .route("/v1/thread", post(thread))
        .route("/v1/members", post(members))
        .route("/v1/send", post(send))
        .route("/v1/file", post(send_file).layer(axum::extract::DefaultBodyLimit::max(FILE_UPLOAD_MAX)))
        .route("/v1/file/get", post(get_file))
        .route("/v1/status", post(status))
        .route("/v1/edit", post(edit))
        .route("/v1/react", post(react))
        .route("/v1/topic", post(topic))
        .route("/v1/join", post(join))
        .route("/v1/part", post(part))
        .route("/v1/query", post(query))
        .route(
            "/v1/avatar",
            axum::routing::put(set_avatar).delete(clear_avatar).layer(axum::extract::DefaultBodyLimit::max(AVATAR_UPLOAD_MAX)),
        )
        .layer(middleware::from_fn(move |req: Request, next: Next| {
            let token = token.clone();
            async move { auth(&token, req, next).await }
        }));
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .merge(api)
        .with_state(gw)
}

async fn auth(token: &str, req: Request, next: Next) -> Response {
    use subtle::ConstantTimeEq;
    let given = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    if given.as_bytes().ct_eq(token.as_bytes()).into() {
        next.run(req).await
    } else {
        ApiError::new(StatusCode::UNAUTHORIZED, "unauthorized", "missing or wrong bearer token").into_response()
    }
}

#[derive(Serialize)]
struct MeResp {
    version: &'static str,
    networks: Vec<NetworkDto>,
    read_only: bool,
    /// The channel allowlist, if any.
    channels: Option<Vec<String>>,
    queries: bool,
    files: bool,
}

async fn me(State(gw): State<Arc<Gateway>>) -> Json<MeResp> {
    let networks = gw.client.networks().await.iter().map(Into::into).collect();
    Json(MeResp {
        version: rainshadow_version::VERSION,
        networks,
        read_only: gw.scope.read_only,
        channels: gw.scope.channels.clone(),
        queries: !gw.scope.no_queries,
        files: !gw.scope.no_files,
    })
}

async fn buffers(State(gw): State<Arc<Gateway>>) -> Json<Vec<BufferDto>> {
    let mut out = Vec::new();
    for b in gw.client.buffers().await {
        if gw.allowed(&b.id).await {
            out.push(BufferDto::from(&b));
        }
    }
    Json(out)
}

#[derive(Deserialize)]
struct EventsQuery {
    /// Replay events after this ID first (also taken from `Last-Event-ID`).
    since: Option<u64>,
}

async fn events(
    State(gw): State<Arc<Gateway>>,
    Query(q): Query<EventsQuery>,
    headers: HeaderMap,
) -> Sse<impl Stream<Item = Result<SseEvent, Infallible>>> {
    let since = q.since.or_else(|| {
        headers.get("last-event-id").and_then(|v| v.to_str().ok()).and_then(|s| s.parse().ok())
    });
    // Subscribe before reading the ring, so nothing falls between the two.
    let mut rx = gw.live.subscribe();
    let (backlog, lost) = match since {
        Some(s) => gw.replay(s),
        None => (Vec::new(), false),
    };
    let stream = async_stream(move |tx| async move {
        let mut last = since.unwrap_or(0);
        if lost {
            let _ = tx.send(lagged_frame(last)).await;
        }
        for o in backlog {
            last = o.id;
            if tx.send(frame(&o)).await.is_err() {
                return;
            }
        }
        loop {
            match rx.recv().await {
                Ok(o) if o.id > last => {
                    last = o.id;
                    if tx.send(frame(&o)).await.is_err() {
                        return;
                    }
                }
                Ok(_) => {}
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    if tx.send(lagged_frame(last)).await.is_err() {
                        return;
                    }
                }
                Err(broadcast::error::RecvError::Closed) => return,
            }
        }
    });
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
}

fn frame(o: &Outgoing) -> Result<SseEvent, Infallible> {
    let data = serde_json::to_string(o).unwrap_or_else(|_| "{}".into());
    Ok(SseEvent::default().id(o.id.to_string()).data(data))
}

/// A `lagged` marker on the stream; it has no ID of its own (resuming from `last` is right).
fn lagged_frame(last: u64) -> Result<SseEvent, Infallible> {
    let data = serde_json::json!({ "id": last, "lagged": true }).to_string();
    Ok(SseEvent::default().data(data))
}

/// A stream fed by a task through a small channel.
fn async_stream<F, Fut>(f: F) -> impl Stream<Item = Result<SseEvent, Infallible>>
where
    F: FnOnce(tokio::sync::mpsc::Sender<Result<SseEvent, Infallible>>) -> Fut,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    tokio::spawn(f(tx));
    futures::stream::poll_fn(move |cx| rx.poll_recv(cx))
}

#[derive(Deserialize)]
struct NameReq {
    network: Option<String>,
    name: String,
}

async fn resolve(State(gw): State<Arc<Gateway>>, Json(r): Json<NameReq>) -> ApiResult<BufferRef> {
    let net = gw.network(r.network.as_deref()).await?;
    let b = gw.client.resolve_channel(net, &r.name).await?;
    if !gw.allowed(&b).await {
        return Err(ApiError::out_of_scope());
    }
    Ok(Json(BufferRef::from(&b)))
}

#[derive(Deserialize)]
struct HistoryReq {
    buffer: BufferRef,
    /// A line's `seq`: lines older than it. Absent: the newest page.
    before: Option<u64>,
    limit: Option<usize>,
}

async fn history(State(gw): State<Arc<Gateway>>, Json(r): Json<HistoryReq>) -> ApiResult<HistoryPageDto> {
    let b = gw.buffer(&r.buffer).await?;
    let limit = r.limit.unwrap_or(100).clamp(1, MAX_PAGE);
    let page = gw.client.history_before(&b, r.before, limit).await?;
    Ok(Json(HistoryPageDto::from(&page)))
}

#[derive(Deserialize)]
struct ThreadReq {
    buffer: BufferRef,
    root: String,
}

async fn thread(State(gw): State<Arc<Gateway>>, Json(r): Json<ThreadReq>) -> ApiResult<Vec<ChatLineDto>> {
    let b = gw.buffer(&r.buffer).await?;
    let root = msgid_from_str(&r.root)?;
    let lines = gw.client.thread(&b, root).await?;
    Ok(Json(lines.iter().map(Into::into).collect()))
}

#[derive(Deserialize)]
struct BufferReq {
    buffer: BufferRef,
}

async fn members(State(gw): State<Arc<Gateway>>, Json(r): Json<BufferReq>) -> ApiResult<Vec<MemberDto>> {
    let b = gw.buffer(&r.buffer).await?;
    let ms = gw.client.names(&b).await?;
    Ok(Json(ms.iter().map(Into::into).collect()))
}

#[derive(Deserialize)]
struct SendReq {
    buffer: BufferRef,
    text: String,
    /// A message ID (64 hex): reply in its thread.
    reply_to: Option<String>,
    /// Send as an action (`/me`).
    #[serde(default)]
    action: bool,
}

#[derive(Serialize)]
struct IdResp {
    id: String,
}

async fn send(State(gw): State<Arc<Gateway>>, Json(r): Json<SendReq>) -> ApiResult<IdResp> {
    gw.writable()?;
    let b = gw.buffer(&r.buffer).await?;
    let reply_to = r.reply_to.as_deref().map(msgid_from_str).transpose()?;
    let id = if r.action {
        gw.client.send_action(&b, &r.text, reply_to).await?
    } else {
        gw.client.send(&b, &r.text, reply_to).await?
    };
    gw.status.spoke(&b);
    Ok(Json(IdResp { id: id.to_hex() }))
}

/// Largest `POST /v1/file` body: the biggest file, in base64, with room for the rest.
pub const FILE_UPLOAD_MAX: usize = (rainshadow_core::files::MAX_FILE_SIZE as usize).div_ceil(3) * 4 + 64 * 1024;

#[derive(Deserialize)]
struct FileReq {
    buffer: BufferRef,
    /// Shown to members and used when they save it; the type follows its extension.
    name: String,
    /// The file's bytes, base64 (standard alphabet, padded).
    data: String,
    #[serde(default)]
    caption: String,
    /// A message ID (64 hex): share it in that message's thread.
    reply_to: Option<String>,
}

/// Share a file in a buffer (SPEC §8.8), as `/attach` does: at most
/// `rainshadow_core::files::MAX_FILE_SIZE`, uploaded encrypted before the message goes out.
async fn send_file(State(gw): State<Arc<Gateway>>, Json(r): Json<FileReq>) -> ApiResult<IdResp> {
    gw.writable()?;
    gw.files_ok()?;
    let b = gw.buffer(&r.buffer).await?;
    let reply_to = r.reply_to.as_deref().map(msgid_from_str).transpose()?;
    let bytes = decode_file(&r.data)?;
    let id = gw.client.send_file_bytes(&b, &r.name, bytes, &r.caption, reply_to).await?;
    gw.status.spoke(&b);
    Ok(Json(IdResp { id: id.to_hex() }))
}

fn decode_file(data: &str) -> Result<Vec<u8>, ApiError> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data.trim())
        .map_err(|_| ApiError::invalid("data isn't base64"))?;
    if bytes.is_empty() {
        return Err(ApiError::invalid("the file is empty"));
    }
    Ok(bytes)
}

#[derive(Deserialize)]
struct FileGetReq {
    buffer: BufferRef,
    /// The line the file was shared on (64 hex).
    id: String,
}

/// The bytes of the file shared on a line; its name and type are in the line's `file`.
async fn get_file(State(gw): State<Arc<Gateway>>, Json(r): Json<FileGetReq>) -> Result<Response, ApiError> {
    gw.files_ok()?;
    let b = gw.buffer(&r.buffer).await?;
    let id = msgid_from_str(&r.id)?;
    let info = gw.client.file_info(&b, id).await?;
    let bytes = gw.client.fetch_file(&b, id).await?;
    // The type is the sharer's claim; an odd one is sent as plain bytes.
    let mime = axum::http::HeaderValue::from_str(&info.mime)
        .unwrap_or(axum::http::HeaderValue::from_static("application/octet-stream"));
    Ok(([(header::CONTENT_TYPE, mime)], bytes).into_response())
}

#[derive(Deserialize)]
struct StatusReq {
    buffer: BufferRef,
    /// `null` clears it; `""` is a plain "thinking…".
    text: Option<String>,
    /// A thread root (64 hex): the line shows in that thread.
    thread: Option<String>,
}

/// The bot's activity line in a channel or DM (SPEC §8.13). Best effort: sent now or a
/// moment later (bursts coalesce), never queued; members' clients let it lapse 2 min after
/// the last update (30 s before 0.2.166), so repeat it at least every 20 s while working.
/// The bot's next message clears it.
async fn status(State(gw): State<Arc<Gateway>>, Json(r): Json<StatusReq>) -> ApiResult<serde_json::Value> {
    gw.writable()?;
    let b = gw.buffer(&r.buffer).await?;
    if !matches!(b, BufferId::Channel { .. } | BufferId::Query { .. }) {
        return Err(ApiError::invalid("an activity line goes in a channel or a DM"));
    }
    if r.text.as_ref().is_some_and(|t| t.len() > rainshadow_core::MAX_ACTIVITY_LEN) {
        return Err(ApiError::invalid(format!(
            "text too long (max {} bytes)",
            rainshadow_core::MAX_ACTIVITY_LEN
        )));
    }
    let thread = r.thread.as_deref().map(msgid_from_str).transpose()?;
    gw.set_status(&b, r.text, thread).await?;
    Ok(Json(serde_json::json!({})))
}

#[derive(Deserialize)]
struct EditReq {
    buffer: BufferRef,
    id: String,
    text: String,
}

async fn edit(State(gw): State<Arc<Gateway>>, Json(r): Json<EditReq>) -> ApiResult<serde_json::Value> {
    gw.writable()?;
    let b = gw.buffer(&r.buffer).await?;
    gw.client.edit(&b, msgid_from_str(&r.id)?, &r.text).await?;
    Ok(Json(serde_json::json!({})))
}

#[derive(Deserialize)]
struct ReactReq {
    buffer: BufferRef,
    id: String,
    emoji: String,
    #[serde(default)]
    remove: bool,
}

async fn react(State(gw): State<Arc<Gateway>>, Json(r): Json<ReactReq>) -> ApiResult<serde_json::Value> {
    gw.writable()?;
    let b = gw.buffer(&r.buffer).await?;
    gw.client.react(&b, msgid_from_str(&r.id)?, &r.emoji, r.remove).await?;
    Ok(Json(serde_json::json!({})))
}

#[derive(Deserialize)]
struct TopicReq {
    buffer: BufferRef,
    topic: String,
}

async fn topic(State(gw): State<Arc<Gateway>>, Json(r): Json<TopicReq>) -> ApiResult<serde_json::Value> {
    gw.writable()?;
    let b = gw.buffer(&r.buffer).await?;
    gw.client.set_topic(&b, &r.topic).await?;
    Ok(Json(serde_json::json!({})))
}

/// Largest picture `PUT /v1/avatar` takes; it is shrunk to a small square before it's sent.
pub const AVATAR_UPLOAD_MAX: usize = 16 * 1024 * 1024;

/// The bot's picture on every network (SPEC §8.14), from a PNG, JPEG, GIF or WebP body.
async fn set_avatar(State(gw): State<Arc<Gateway>>, body: axum::body::Bytes) -> ApiResult<serde_json::Value> {
    gw.writable()?;
    if body.is_empty() {
        return Err(ApiError::invalid("send the picture as the request body"));
    }
    gw.client.set_avatar(Some(body.to_vec())).await?;
    Ok(Json(serde_json::json!({ "avatar": gw.client.my_avatar().await })))
}

/// Back to the default picture.
async fn clear_avatar(State(gw): State<Arc<Gateway>>) -> ApiResult<serde_json::Value> {
    gw.writable()?;
    gw.client.set_avatar(None).await?;
    Ok(Json(serde_json::json!({})))
}

/// Join a listed channel (secret ones need an `/invite` from a member).
async fn join(State(gw): State<Arc<Gateway>>, Json(r): Json<NameReq>) -> ApiResult<BufferRef> {
    gw.writable()?;
    if !gw.scope.channel_ok(&r.name) {
        return Err(ApiError::out_of_scope());
    }
    let net = gw.network(r.network.as_deref()).await?;
    let b = gw.client.join_channel(net, &r.name).await?;
    gw.refresh_titles().await;
    Ok(Json(BufferRef::from(&b)))
}

#[derive(Deserialize)]
struct PartReq {
    buffer: BufferRef,
    reason: Option<String>,
}

async fn part(State(gw): State<Arc<Gateway>>, Json(r): Json<PartReq>) -> ApiResult<serde_json::Value> {
    gw.writable()?;
    let b = gw.buffer(&r.buffer).await?;
    gw.client.part(&b, r.reason.as_deref()).await?;
    Ok(Json(serde_json::json!({})))
}

#[derive(Deserialize)]
struct QueryReq {
    network: Option<String>,
    nick: String,
}

/// Open a direct message with a member.
async fn query(State(gw): State<Arc<Gateway>>, Json(r): Json<QueryReq>) -> ApiResult<BufferRef> {
    gw.writable()?;
    if gw.scope.no_queries {
        return Err(ApiError::out_of_scope());
    }
    let net = gw.network(r.network.as_deref()).await?;
    let b = gw.client.open_query(net, &r.nick).await?;
    Ok(Json(BufferRef::from(&b)))
}

// ---------------------------------------------------------------------------------------
// Forwarding
// ---------------------------------------------------------------------------------------

/// Where [`forward`] posts events.
#[derive(Clone)]
pub struct Forward {
    pub url: String,
    /// Signs each body: `X-Rainshadow-Signature: sha256=<hex HMAC-SHA256(secret, "<ts>.<body>")>`
    /// with `<ts>` the `X-Rainshadow-Timestamp` header (Unix seconds).
    pub secret: zeroize::Zeroizing<Vec<u8>>,
    /// While the bot program works on someone's message, the buffer shows the bot
    /// "thinking…" (refreshed until it answers; cleared if it doesn't).
    pub status: bool,
}

/// How often forward mode repeats "thinking…" while the bot program is busy: inside the
/// 30 s lapse of clients before 0.2.166 (current ones keep it 2 min).
const FORWARD_STATUS_EVERY: Duration = Duration::from_secs(15);

/// What the bot program may answer a forwarded message with.
#[derive(Deserialize)]
struct ForwardReply {
    text: String,
    /// Reply in the message's thread instead of the channel.
    #[serde(default)]
    thread: bool,
    #[serde(default)]
    action: bool,
    /// Files to share with the answer; `text`, if any, is the first one's caption.
    #[serde(default)]
    files: Vec<ForwardFile>,
}

#[derive(Deserialize)]
struct ForwardFile {
    name: String,
    /// base64
    data: String,
}

/// The signature header's value for `body` sent at `ts`.
pub fn sign(secret: &[u8], ts: u64, body: &[u8]) -> String {
    use hmac::{Hmac, Mac};
    let mut mac = <Hmac<sha2::Sha256> as Mac>::new_from_slice(secret).expect("any key length");
    mac.update(ts.to_string().as_bytes());
    mac.update(b".");
    mac.update(body);
    format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
}

/// POST every event to `fwd.url`, one at a time and in order, except the bot's own lines
/// (so a bot that answers everything doesn't answer itself). A `2xx` answer to a message
/// with a JSON body `{"text": …}` is posted in the same buffer (`"thread": true` replies in
/// the message's thread, `"action": true` sends it as `/me`). Failures are retried three
/// times, then the event is skipped.
pub fn forward(gw: Arc<Gateway>, fwd: Forward) -> tokio::task::JoinHandle<()> {
    let mut rx = gw.subscribe();
    let http = reqwest::Client::builder().timeout(Duration::from_secs(30)).build().expect("http client");
    tokio::spawn(async move {
        loop {
            let o = match rx.recv().await {
                Ok(o) => o,
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    tracing::warn!("forwarding fell {n} events behind; they were skipped");
                    continue;
                }
                Err(broadcast::error::RecvError::Closed) => break,
            };
            if let Some(EventDto::Line { line }) = &o.event
                && line.mine
            {
                continue;
            }
            let body = serde_json::to_vec(&*o).unwrap_or_default();
            // "thinking…" where a reply would go, while the program is on it.
            let status_in = match &o.reply_to {
                Some((b, _)) if fwd.status && !gw.scope.read_only && is_conversation(b) => Some(b.clone()),
                _ => None,
            };
            let reply = match &status_in {
                None => post_with_retry(&http, &fwd, &body).await,
                Some(b) => {
                    let post = post_with_retry(&http, &fwd, &body);
                    tokio::pin!(post);
                    let mut tick = tokio::time::interval(FORWARD_STATUS_EVERY);
                    loop {
                        tokio::select! {
                            r = &mut post => break r,
                            _ = tick.tick() => {
                                if let Err(e) = gw.set_status(b, Some(String::new()), None).await {
                                    tracing::debug!("forward status: {}", e.body.message);
                                }
                            }
                        }
                    }
                }
            };
            let answered = match (&o.reply_to, reply.as_deref().map(serde_json::from_slice::<ForwardReply>)) {
                (Some((buffer, id)), Some(Ok(r)))
                    if (!r.text.is_empty() || !r.files.is_empty()) && !gw.scope.read_only =>
                {
                    post_reply(&gw, buffer, *id, r).await
                }
                _ => false,
            };
            // Its answer cleared the line for everyone; without one, clear it here.
            if let Some(b) = &status_in
                && !answered
                && let Err(e) = gw.set_status(b, None, None).await
            {
                tracing::debug!("forward status: {}", e.body.message);
            }
        }
    })
}

/// Post a forwarded message's answer; whether anything went out.
async fn post_reply(gw: &Gateway, buffer: &BufferId, id: MsgId, r: ForwardReply) -> bool {
    let reply_to = r.thread.then_some(id);
    let files = if gw.scope.no_files && !r.files.is_empty() {
        tracing::warn!("forward: dropped {} file(s) from the answer: this gateway doesn't share files", r.files.len());
        Vec::new()
    } else {
        r.files
    };
    let mut caption = r.text;
    let mut posted = false;
    if files.is_empty() || r.action {
        if !caption.is_empty() {
            let sent = if r.action {
                gw.client.send_action(buffer, &caption, reply_to).await
            } else {
                gw.client.send(buffer, &caption, reply_to).await
            };
            match sent {
                Ok(_) => posted = true,
                Err(e) => tracing::warn!("couldn't post the bot program's reply: {e}"),
            }
        }
        caption = String::new();
    }
    for f in files {
        let sent = match decode_file(&f.data) {
            Ok(bytes) => gw.client.send_file_bytes(buffer, &f.name, bytes, &caption, reply_to).await.map_err(|e| e.to_string()),
            Err(e) => Err(e.body.message),
        };
        match sent {
            Ok(_) => posted = true,
            Err(e) => tracing::warn!("couldn't share {} from the bot program's reply: {e}", f.name),
        }
        caption = String::new();
    }
    if posted {
        gw.status.spoke(buffer);
    }
    posted
}

async fn post_with_retry(http: &reqwest::Client, fwd: &Forward, body: &[u8]) -> Option<Vec<u8>> {
    for attempt in 0..4u32 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(500 * 2u64.pow(attempt))).await;
        }
        let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let res = http
            .post(&fwd.url)
            .header(header::CONTENT_TYPE, "application/json")
            .header("X-Rainshadow-Timestamp", ts.to_string())
            .header("X-Rainshadow-Signature", sign(&fwd.secret, ts, body))
            .body(body.to_vec())
            .send()
            .await;
        match res {
            Ok(r) if r.status().is_success() => return r.bytes().await.ok().map(|b| b.to_vec()),
            // The bot program said no: retrying won't change its mind.
            Ok(r) if r.status().is_client_error() => {
                tracing::warn!("forward: {} answered {}", fwd.url, r.status());
                return None;
            }
            Ok(r) => tracing::warn!("forward: {} answered {} (attempt {})", fwd.url, r.status(), attempt + 1),
            Err(e) => tracing::warn!("forward: {e} (attempt {})", attempt + 1),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_matches_names_and_tags() {
        let s = Scope { channels: Some(vec!["#ci".into(), "#ops~abc123".into()]), ..Default::default() };
        assert!(s.channel_ok("#ci"));
        assert!(s.channel_ok("#CI"));
        assert!(s.channel_ok("#ci~zz9"), "a secret #ci");
        assert!(!s.channel_ok("#cibot"));
        assert!(s.channel_ok("#ops~abc123"));
        assert!(!s.channel_ok("#ops"), "a tag pins one channel");
        assert!(!s.channel_ok("#ops~other"));
        assert!(Scope::default().channel_ok("#anything"));
    }

    fn up(text: Option<&str>) -> StatusUpdate {
        StatusUpdate { text: text.map(Into::into), thread: None }
    }

    #[test]
    fn status_coalesces_bursts_and_limits_a_minute() {
        let l = StatusLimiter::default();
        let b = BufferId::Status;
        let t0 = tokio::time::Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        assert_eq!(l.admit(&b, up(Some("a")), at(0)), Admit::Now);
        // Within the gap: held back until it's over; later ones replace it.
        assert_eq!(l.admit(&b, up(Some("b")), at(100)), Admit::Later(at(3000)));
        assert_eq!(l.admit(&b, up(Some("c")), at(200)), Admit::Coalesced);
        assert_eq!(l.take_due(&b, at(3000)), Some(up(Some("c"))));
        assert_eq!(l.take_due(&b, at(3001)), None, "taken once");
        // Ten a minute, then 429.
        let mut t = 3000;
        for _ in 0..8 {
            t += 3000;
            assert_eq!(l.admit(&b, up(Some("d")), at(t)), Admit::Now);
        }
        assert_eq!(l.admit(&b, up(Some("e")), at(t + 3000)), Admit::Limited);
        // A clear always goes, and a second clear has nothing to clear.
        assert_eq!(l.admit(&b, up(None), at(t + 3000)), Admit::Now);
        assert_eq!(l.admit(&b, up(None), at(t + 3100)), Admit::Skip);
        // A minute after the first ones, there's room again.
        assert_eq!(l.admit(&b, up(Some("f")), at(60_000 + 3000)), Admit::Now);
        // Other buffers have their own.
        assert_eq!(l.admit(&BufferId::Network(NetworkId([1; 16])), up(Some("g")), at(t)), Admit::Now);
    }

    #[test]
    fn a_clear_or_a_message_drops_a_held_back_line() {
        let l = StatusLimiter::default();
        let b = BufferId::Status;
        let t0 = tokio::time::Instant::now();
        assert_eq!(l.admit(&b, up(Some("a")), t0), Admit::Now);
        assert!(matches!(l.admit(&b, up(Some("b")), t0 + Duration::from_millis(10)), Admit::Later(_)));
        assert_eq!(l.admit(&b, up(None), t0 + Duration::from_millis(20)), Admit::Now);
        assert_eq!(l.take_due(&b, t0 + STATUS_GAP), None);
        assert_eq!(l.admit(&b, up(Some("c")), t0 + STATUS_GAP), Admit::Now);
        assert!(matches!(l.admit(&b, up(Some("d")), t0 + STATUS_GAP + Duration::from_millis(10)), Admit::Later(_)));
        l.spoke(&b);
        assert_eq!(l.take_due(&b, t0 + STATUS_GAP * 2), None);
        assert_eq!(l.admit(&b, up(None), t0 + STATUS_GAP * 2), Admit::Skip, "the message cleared it");
    }

    #[test]
    fn signature_covers_timestamp_and_body() {
        let a = sign(b"k", 1, b"{}");
        assert!(a.starts_with("sha256=") && a.len() == 7 + 64);
        assert_ne!(a, sign(b"k", 2, b"{}"));
        assert_ne!(a, sign(b"k", 1, b"{ }"));
        assert_ne!(a, sign(b"j", 1, b"{}"));
    }
}
