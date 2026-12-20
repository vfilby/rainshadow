//! HTTP API (SPEC §6.2), using the types in `rainshadow_proto::api`.
//!
//! Request bodies are read by hand (not with axum's `Json`) so every error, including
//! oversize bodies and bad JSON, comes back as an `ErrorBody`.
//!
//! Writes in a network's scope (`/v2/n/…`) carry the network ID and an inner object ID; the
//! handler checks the key, computes the stored ID `kdf::scoped_id(net, inner)` and keeps
//! neither input (SPEC §6.3).
//!
//! ID-bearing operations carry their IDs in the `X-Rainshadow-Net` and `X-Rainshadow-Id`
//! headers, never in the path, so they stay out of proxies' request logs (SPEC §6.2). The
//! [`Net`] and [`Obj`] extractors read them. The older routes with IDs as path segments are
//! gone: those paths answer 404.

use axum::BoxError;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::error_handling::HandleErrorLayer;
use axum::extract::rejection::QueryRejection;
use axum::extract::{FromRequestParts, Query, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use rainshadow_proto::api::{
    self, AUTH_SCHEME, AppendRequest, AppendResponse, CommitConflict, CreateNetworkRequest,
    CreateNetworkResponse,
    DEFAULT_FETCH_LIMIT,
    Entry,
    ErrorBody,
    FetchBatchRequest,
    FetchBatchResponse,
    FetchQuery,
    FetchResponse,
    KeyProbeRequest,
    KeyProbeResponse,
    KeyStatus,
    KpClaimRequest,
    KpCountRequest,
    KpCountResponse,
    KpDepositRequest,
    MAX_FETCH_BATCH,
    MAX_FETCH_BYTES,
    MAX_FETCH_LIMIT,
    MAX_INVITE_TTL_SECS,
    MAX_KP_PER_DEPOSIT, MAX_PAYLOAD, RegisterInviteRequest, RotateKeyRequest, ServerInfo,
    Signer, SlotBody, FEATURE_IDS_IN_HEADERS, HOOK_HEADER, ID_HEADER, NET_HEADER,
};
use rainshadow_proto::b64::B64;
use rainshadow_proto::hook::{
    self, HookCreateRequest, HookCreateResponse, HookDeleteRequest, HookId, HookSigner, HookSubmitRequest,
    HookSubmitResponse, HookWakeRequest, MAX_HOOK_SEALED, MAX_HOOK_WAKES, PointerRequest, PointerVerdict,
};
use rainshadow_proto::ids::{MailboxId, Secret32, ServerNetId};
use rainshadow_proto::invite::ticket_ok;
use rainshadow_proto::kdf;
use serde::de::DeserializeOwned;
use std::time::Duration;
use tower::limit::GlobalConcurrencyLimitLayer;
use tower::load_shed::LoadShedLayer;
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::timeout::TimeoutLayer;

use crate::AppState;
use crate::db::{AppendOutcome, Db, HookRepoint, HookSubmit, KeyState, KpClaim, KpStatus, MailboxKind};

/// Largest accepted request body: one max-size payload as base64 (4/3) plus JSON framing.
/// Also caps a whole KP deposit, which is far below this in practice (~8 KiB sealed each).
pub const MAX_BODY: usize = MAX_PAYLOAD / 3 * 4 + 4 + 4096;
/// Body cap for requests that carry only hashes and tickets (network creation, key
/// rotation, invite registration): a few hundred bytes of JSON. Read before any check that
/// needs the database, so the cap is what bounds an unauthenticated upload.
pub const SMALL_BODY: usize = 1024;
/// Body cap for a fetch batch: [`MAX_FETCH_BATCH`] items of under 100 bytes each.
pub const BATCH_BODY: usize = 64 * 1024;
/// Body cap for hook management (a pointer: a 1216-byte key, a chain of at most
/// [`rainshadow_proto::hook::MAX_HOOK_CERTS`] certificates, three signatures, as base64 in
/// JSON).
pub const HOOK_BODY: usize = 256 * 1024;
/// Body cap for a sealed hook entry: [`MAX_HOOK_SEALED`] as base64 plus JSON framing.
pub const HOOK_SUBMIT_BODY: usize = MAX_HOOK_SEALED / 3 * 4 + 4 + 1024;
/// Body cap for a hook's wake registrations: [`MAX_HOOK_WAKES`] caps with their slots.
pub const HOOK_WAKE_BODY: usize = MAX_HOOK_WAKES * (rainshadow_proto::wake::MAX_CAP_LEN + 384) / 3 * 4 + 4096;

/// The API with its limits and headers telling caches and proxies (a Cloudflare tunnel,
/// say) not to keep responses.
///
/// Routes run in two pools (SPEC §6.5). Unauthenticated routes (reads, network creation,
/// `/info`) share `max_in_flight` slots; routes that carry a network or invite key share
/// `max_keyed_in_flight`. A flood of anonymous requests can therefore fill only its own
/// pool, and members' writes keep going. Each pool sheds load the same way
/// ([`with_limits`]). A request to a keyed route without a well-formed bearer key is
/// refused with 401 before it takes a slot or reads a body.
pub fn router(state: AppState) -> Router {
    let timeout = state.inner.cfg.request_timeout;
    let anon = state.inner.cfg.max_in_flight.max(1);
    let keyed = state.inner.cfg.max_keyed_in_flight.max(1);
    let app = pooled(anon_routes(state.clone()), anon)
        .merge(pooled(keyed_routes(state), keyed).layer(middleware::from_fn(require_bearer)))
        .fallback(|| async { ApiError::NotFound });
    common(app, timeout)
}

/// Wrap `app` in the server's limits: a deadline per request (408), a cap on requests in
/// flight, and, outside the cap, load shedding: a request that arrives while every slot is
/// taken is refused at once with 503 instead of queueing for a slot until its deadline
/// (SPEC §14, "Server load shedding"). Authentication happens inside the handler, so a
/// queue would let anyone hold the slots with slow requests and stall every client for a
/// deadline per round; refusing keeps the stall to the slow requests themselves. Every
/// response, including a 408 or 503, carries `Cache-Control: no-store` and
/// `X-Content-Type-Options: nosniff`.
pub fn with_limits(app: Router, timeout: Duration, in_flight: usize) -> Router {
    common(pooled(app, in_flight), timeout)
}

/// One pool: `in_flight` slots, load shed (503) outside them.
fn pooled(app: Router, in_flight: usize) -> Router {
    app.layer(
        tower::ServiceBuilder::new()
            .layer(HandleErrorLayer::new(|_: BoxError| async {
                StatusCode::SERVICE_UNAVAILABLE
            }))
            .layer(LoadShedLayer::new())
            .layer(GlobalConcurrencyLimitLayer::new(in_flight.max(1))),
    )
}

/// The deadline and the headers every response carries, outside the pools.
fn common(app: Router, timeout: Duration) -> Router {
    app.layer(
        tower::ServiceBuilder::new()
            .layer(SetResponseHeaderLayer::overriding(
                header::CACHE_CONTROL,
                HeaderValue::from_static("no-store"),
            ))
            .layer(SetResponseHeaderLayer::overriding(
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ))
            .layer(TimeoutLayer::with_status_code(
                StatusCode::REQUEST_TIMEOUT,
                timeout,
            )),
    )
}

/// Routes anyone may call: reads by stored ID, `/info`, network creation (its ticket is
/// checked inside, after a [`SMALL_BODY`] read) and the key probe, which carries a hash of a
/// key's stored hash, never a key (SPEC §6.7).
fn anon_routes(state: AppState) -> Router {
    Router::new()
        .route(api::INFO_PATH, get(info))
        .route(api::NETWORKS_PATH, post(create_network))
        .route(api::FETCH_PATH, post(fetch_batch))
        .route(api::KEY_PROBE_PATH, post(key_probe))
        .route(api::MAILBOX_PATH, get(fetch))
        .route(api::SLOT_PATH, get(slot_get))
        .with_state(state)
}

/// Routes that need a network key or an invite key.
fn keyed_routes(state: AppState) -> Router {
    Router::new()
        .route(api::KEY_PATH, get(key_status).post(key_rotate))
        .route(api::NET_MAILBOX_PATH, post(net_append))
        .route(api::NET_SLOT_PATH, put(net_slot_put))
        .route(api::NET_KP_PATH, post(net_kp_deposit))
        .route(api::NET_KP_CLAIM_PATH, post(net_kp_claim))
        .route(api::NET_KP_COUNT_PATH, post(net_kp_count))
        .route(api::NET_INVITE_PATH, put(net_invite_register))
        .route(api::INVITE_PATH, post(invite_append).delete(invite_revoke))
        // Webhooks (SPEC §8.12): management with the network key, delivery with the hook
        // token. All carry a bearer, so they share the keyed pool.
        .route(api::NET_HOOK_PATH, post(hook_create).put(hook_repoint))
        .route(api::NET_HOOK_DELETE_PATH, post(hook_delete))
        .route(api::NET_HOOK_WAKE_PATH, put(hook_wake))
        .route(api::HOOK_POINTER_PATH, get(hook_pointer))
        .route(api::HOOK_PATH, post(hook_submit))
        .with_state(state)
}

/// Outside the keyed pool: a request without a `Bearer` header holding 32 base64 bytes is
/// answered 401 here, before it can occupy a slot or stream a body. Which key it is, and
/// whether it is valid, is still the handler's job.
async fn require_bearer(req: Request, next: Next) -> Response {
    if bearer_hash(req.headers()).is_err() {
        return ApiError::Unauthorized.into_response();
    }
    next.run(req).await
}

#[derive(Debug)]
enum ApiError {
    BadRequest(&'static str),
    Unauthorized,
    BadTicket,
    /// An epoch mailbox append, or a KeyPackage deposit or count, whose signature is
    /// missing, malformed, for another mailbox or wrong.
    BadSignature,
    /// A claim on an owner-bound KeyPackage store without its claim token.
    BadClaimToken,
    NotFound,
    TooLarge,
    Conflict(u64),
    Full,
    /// Another key is registered for this invite mailbox and hasn't expired.
    InviteTaken,
    /// A hook with this ID exists.
    HookExists,
    /// A re-point whose counter doesn't increase (SPEC §8.12).
    StalePointer,
    /// A re-point whose chain doesn't extend the stored one.
    ChainFork,
    /// A sealed entry for a hook key the pointer has moved past: refetch and reseal.
    StaleKey,
    /// Over the hook's per-minute cap.
    TooMany,
    Internal,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, msg) = match self {
            ApiError::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
            ApiError::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized"),
            ApiError::BadTicket => (StatusCode::FORBIDDEN, "bad_ticket"),
            ApiError::BadSignature => (StatusCode::FORBIDDEN, "bad_signature"),
            ApiError::BadClaimToken => (StatusCode::FORBIDDEN, "bad_claim_token"),
            ApiError::NotFound => (StatusCode::NOT_FOUND, "not_found"),
            ApiError::TooLarge => (StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large"),
            ApiError::Internal => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
            ApiError::Full => (StatusCode::INSUFFICIENT_STORAGE, "mailbox_full"),
            ApiError::InviteTaken => (StatusCode::CONFLICT, "invite_taken"),
            ApiError::HookExists => (StatusCode::CONFLICT, "hook_exists"),
            ApiError::StalePointer => (StatusCode::CONFLICT, "stale_pointer"),
            ApiError::ChainFork => (StatusCode::FORBIDDEN, "chain_fork"),
            ApiError::StaleKey => (StatusCode::CONFLICT, "stale_key"),
            ApiError::TooMany => (StatusCode::TOO_MANY_REQUESTS, "too_many"),
            ApiError::Conflict(commit_seq) => {
                return (
                    StatusCode::CONFLICT,
                    axum::Json(CommitConflict {
                        error: "commit_conflict".into(),
                        commit_seq,
                    }),
                )
                    .into_response();
            }
        };
        (
            status,
            axum::Json(ErrorBody {
                error: msg.to_string(),
            }),
        )
            .into_response()
    }
}

type ApiResult<T> = Result<T, ApiError>;

fn parse_id(s: &str) -> ApiResult<MailboxId> {
    MailboxId::from_b64(s).map_err(|_| ApiError::BadRequest("bad_id"))
}

fn parse_net(s: &str) -> ApiResult<ServerNetId> {
    ServerNetId::from_b64(s).map_err(|_| ApiError::BadRequest("bad_network"))
}

/// The value of an ID header (SPEC §6.2).
fn id_header(parts: &Parts, header: &str) -> Option<String> {
    parts
        .headers
        .get(header)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim().to_string())
}

/// The network a request names in the `X-Rainshadow-Net` header. Missing or malformed is
/// 400 `bad_network`.
struct Net(ServerNetId);

impl<S: Send + Sync> FromRequestParts<S> for Net {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> ApiResult<Self> {
        let s = id_header(parts, NET_HEADER).ok_or(ApiError::BadRequest("bad_network"))?;
        parse_net(&s).map(Net)
    }
}

/// The hook a token-authenticated request names in the `X-Rainshadow-Hook` header (SPEC
/// §8.12). Missing or malformed is 400 `bad_hook_id`.
struct HookHdr(HookId);

impl<S: Send + Sync> FromRequestParts<S> for HookHdr {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> ApiResult<Self> {
        let s = id_header(parts, HOOK_HEADER).ok_or(ApiError::BadRequest("bad_hook_id"))?;
        rainshadow_proto::b64::decode_array::<16>(&s)
            .map(HookHdr)
            .map_err(|_| ApiError::BadRequest("bad_hook_id"))
    }
}

/// The object (mailbox, slot, KP store or invite mailbox) a request names in the
/// `X-Rainshadow-Id` header. Missing or malformed is 400 `bad_id`.
struct Obj(MailboxId);

impl<S: Send + Sync> FromRequestParts<S> for Obj {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> ApiResult<Self> {
        let s = id_header(parts, ID_HEADER).ok_or(ApiError::BadRequest("bad_id"))?;
        parse_id(&s).map(Obj)
    }
}

fn hash32(b: &B64) -> ApiResult<[u8; 32]> {
    b.0.as_slice()
        .try_into()
        .map_err(|_| ApiError::BadRequest("bad_hash"))
}

/// The bearer key's hash. Keys are compared by hash lookup, never byte by byte.
fn bearer_hash(headers: &HeaderMap) -> ApiResult<[u8; 32]> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix(AUTH_SCHEME))
        .and_then(|v| v.strip_prefix(' '))
        .ok_or(ApiError::Unauthorized)?;
    let key = rainshadow_proto::b64::decode(token.trim()).map_err(|_| ApiError::Unauthorized)?;
    if key.len() != 32 {
        return Err(ApiError::Unauthorized);
    }
    Ok(kdf::key_hash(&key))
}

/// A write in `net`'s scope: the presented key must be one of the network's writing keys.
async fn require_net_key(state: &AppState, headers: &HeaderMap, net: ServerNetId) -> ApiResult<()> {
    let h = bearer_hash(headers)?;
    let st = with_db(state, move |db, now, _| {
        let st = db.key_state(net.as_bytes(), &h, now)?;
        if matches!(st, KeyState::Valid { .. }) {
            db.network_touch(net.as_bytes(), now)?;
        }
        Ok(st)
    })
    .await?;
    match st {
        KeyState::Valid { .. } => Ok(()),
        _ => Err(ApiError::Unauthorized),
    }
}

async fn read_json<T: DeserializeOwned>(body: Body) -> ApiResult<T> {
    read_json_capped(body, MAX_BODY).await
}

/// Reads at most `cap` bytes of JSON; a longer body is 413 as soon as the cap is passed.
async fn read_json_capped<T: DeserializeOwned>(body: Body, cap: usize) -> ApiResult<T> {
    let bytes = to_bytes(body, cap).await.map_err(|_| ApiError::TooLarge)?;
    serde_json::from_slice(&bytes).map_err(|_| ApiError::BadRequest("bad_body"))
}

fn check_payload(p: &B64) -> ApiResult<()> {
    if p.0.is_empty() {
        Err(ApiError::BadRequest("empty_payload"))
    } else if p.0.len() > MAX_PAYLOAD {
        Err(ApiError::TooLarge)
    } else {
        Ok(())
    }
}

/// Runs a database call off the async runtime.
async fn with_db<R, F>(state: &AppState, f: F) -> ApiResult<R>
where
    F: FnOnce(&Db, u64, u64) -> rusqlite::Result<R> + Send + 'static,
    R: Send + 'static,
{
    let s = state.clone();
    tokio::task::spawn_blocking(move || f(s.db(), s.now(), s.ttl_secs()))
        .await
        .map_err(|e| {
            tracing::error!("db task failed: {e}");
            ApiError::Internal
        })?
        .map_err(|e| {
            tracing::error!("db error: {e}");
            ApiError::Internal
        })
}

/// Object and network IDs only appear in logs with `--debug-log-ids` (SPEC §6.5).
fn log_id(state: &AppState, op: &str, id: &MailboxId) {
    if state.inner.cfg.debug_log_ids {
        tracing::debug!(op, id = %id.to_b64());
    }
}

async fn info(State(state): State<AppState>) -> axum::Json<ServerInfo> {
    axum::Json(ServerInfo {
        software: "rainshadow".into(),
        version: Some(rainshadow_version::VERSION.into()),
        protocol: rainshadow_proto::PROTOCOL_VERSION.into(),
        ttl_secs: state.ttl_secs(),
        max_payload: MAX_PAYLOAD as u64,
        features: vec![FEATURE_IDS_IN_HEADERS.into(), api::FEATURE_HOOKS.into()],
    })
}

// ---------------------------------------------------------------------------------------
// admission and keys
// ---------------------------------------------------------------------------------------

async fn create_network(
    State(state): State<AppState>,
    body: Body,
) -> ApiResult<axum::Json<CreateNetworkResponse>> {
    let req: CreateNetworkRequest = read_json_capped(body, SMALL_BODY).await?;
    if !ticket_ok(&req.ticket) {
        return Err(ApiError::BadTicket);
    }
    let key = hash32(&req.key_hash)?;
    let ticket = kdf::key_hash(req.ticket.as_bytes());
    let network = ServerNetId::random();
    let ok = with_db(&state, move |db, now, _| {
        db.network_create(&ticket, &key, network.as_bytes(), now)
    })
    .await?;
    if !ok {
        return Err(ApiError::BadTicket);
    }
    Ok(axum::Json(CreateNetworkResponse { network }))
}

async fn key_status(
    State(state): State<AppState>,
    Net(net): Net,
    headers: HeaderMap,
) -> ApiResult<axum::Json<KeyStatus>> {
    let h = bearer_hash(&headers)?;
    let (st, now) = with_db(&state, move |db, now, _| {
        Ok((db.key_state(net.as_bytes(), &h, now)?, now))
    })
    .await?;
    match st {
        KeyState::Valid { expires } => Ok(axum::Json(KeyStatus {
            valid: true,
            expires_in: expires.map(|e| e.saturating_sub(now)),
        })),
        KeyState::Rekey => Ok(axum::Json(KeyStatus {
            valid: false,
            expires_in: Some(0),
        })),
        KeyState::Invalid => Err(ApiError::Unauthorized),
    }
}

/// Does the network have a key whose `kdf::key_probe(stored hash)` is the body's `probe`?
/// Unauthenticated and read-only: `/server move` asks this of a URL it hasn't verified yet,
/// so the request must not carry the key itself (SPEC §6.7). The answer is the same for an
/// unknown network and an unknown key, and a probe is a one-way function of a 32-byte hash,
/// so there is nothing to enumerate.
async fn key_probe(
    State(state): State<AppState>,
    Net(net): Net,
    body: Body,
) -> ApiResult<axum::Json<KeyProbeResponse>> {
    let req: KeyProbeRequest = read_json(body).await?;
    let probe = hash32(&req.probe)?;
    let hashes = with_db(&state, move |db, now, _| db.live_key_hashes(net.as_bytes(), now)).await?;
    let known = hashes.iter().any(|h| kdf::key_probe(h) == probe);
    Ok(axum::Json(KeyProbeResponse { known }))
}

async fn key_rotate(
    State(state): State<AppState>,
    Net(net): Net,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<StatusCode> {
    let h = bearer_hash(&headers)?;
    let req: RotateKeyRequest = read_json_capped(body, SMALL_BODY).await?;
    let next = hash32(&req.next_hash)?;
    let ok = with_db(&state, move |db, now, _| {
        db.key_rotate(net.as_bytes(), &h, &next, now)
    })
    .await?;
    if ok {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::Unauthorized)
    }
}

// ---------------------------------------------------------------------------------------
// writes in a network's scope
// ---------------------------------------------------------------------------------------

async fn do_append(
    state: &AppState,
    id: MailboxId,
    payload: B64,
    join: bool,
    kind: MailboxKind,
) -> ApiResult<axum::Json<AppendResponse>> {
    check_payload(&payload)?;
    log_id(state, "append", &id);
    let outcome = with_db(state, move |db, now, ttl| {
        db.append(id.as_bytes(), &payload.0, join, kind, now, ttl)
    })
    .await?;
    match outcome {
        AppendOutcome::Appended { seq } => Ok(axum::Json(AppendResponse { seq })),
        AppendOutcome::Conflict { commit_seq } => Err(ApiError::Conflict(commit_seq)),
        AppendOutcome::Full => Err(ApiError::Full),
        // The key is good for the other write path, not for this mailbox; or an unsigned
        // append to an epoch mailbox.
        AppendOutcome::WrongKind => Err(ApiError::Unauthorized),
    }
}

/// An append in a network's scope. With an epoch signature (SPEC §6.2) the inner ID must
/// be the one the signature's two keys name, and the signature must verify: then the
/// mailbox is an epoch mailbox, which takes no unsigned appends.
async fn net_append(
    State(state): State<AppState>,
    Net(net): Net,
    Obj(id): Obj,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<axum::Json<AppendResponse>> {
    require_net_key(&state, &headers, net).await?;
    let req: AppendRequest = read_json(body).await?;
    if req.commit {
        return Err(ApiError::BadRequest("commit_flag_retired"));
    }
    let Some(sig) = &req.signed else {
        return do_append(&state, kdf::scoped_id(&net, &id), req.payload, false, MailboxKind::Scoped).await;
    };
    check_payload(&req.payload)?;
    if rainshadow_proto::epoch::verify(sig, &req.payload.0) != Some(id) {
        return Err(ApiError::BadSignature);
    }
    let join = sig.by == Signer::Join;
    do_append(&state, kdf::scoped_id(&net, &id), req.payload, join, MailboxKind::Signed).await
}

async fn net_slot_put(
    State(state): State<AppState>,
    Net(net): Net,
    Obj(id): Obj,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<StatusCode> {
    require_net_key(&state, &headers, net).await?;
    let req: SlotBody = read_json(body).await?;
    check_payload(&req.payload)?;
    let id = kdf::scoped_id(&net, &id);
    log_id(&state, "slot_put", &id);
    with_db(&state, move |db, now, _| {
        db.slot_put(id.as_bytes(), &req.payload.0, now)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

fn kp_response(s: KpStatus) -> axum::Json<KpCountResponse> {
    axum::Json(KpCountResponse {
        count: s.count,
        last_resort: s.last_resort,
        last_resort_used: s.last_resort_used,
    })
}

/// Only the store's owner deposits: the request is signed by the key the store's ID names
/// (SPEC §6.2, issue #4).
async fn net_kp_deposit(
    State(state): State<AppState>,
    Net(net): Net,
    Obj(id): Obj,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<axum::Json<KpCountResponse>> {
    require_net_key(&state, &headers, net).await?;
    let req: KpDepositRequest = read_json(body).await?;
    if req.payloads.len() > MAX_KP_PER_DEPOSIT || (req.payloads.is_empty() && req.last_resort.is_none()) {
        return Err(ApiError::BadRequest("bad_kp_count"));
    }
    for p in req.payloads.iter().chain(&req.last_resort) {
        check_payload(p)?;
    }
    if rainshadow_proto::kpstore::verify_deposit(&req) != Some(id) {
        return Err(ApiError::BadSignature);
    }
    let claim_hash: [u8; 32] = req.claim_hash.0.as_slice().try_into().map_err(|_| ApiError::BadSignature)?;
    let id = kdf::scoped_id(&net, &id);
    log_id(&state, "kp_deposit", &id);
    let payloads: Vec<Vec<u8>> = req.payloads.into_iter().map(|p| p.0).collect();
    let last_resort = req.last_resort.map(|p| p.0);
    let status = with_db(&state, move |db, now, ttl| {
        db.kp_deposit(id.as_bytes(), &payloads, last_resort.as_deref(), &claim_hash, now, ttl)
    })
    .await?;
    Ok(kp_response(status))
}

async fn net_kp_claim(
    State(state): State<AppState>,
    Net(net): Net,
    Obj(id): Obj,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<axum::Json<SlotBody>> {
    require_net_key(&state, &headers, net).await?;
    let req: KpClaimRequest = read_json_capped(body, SMALL_BODY).await?;
    let token_hash = match req.token {
        Some(t) => {
            let t = Secret32(t.0.as_slice().try_into().map_err(|_| ApiError::BadClaimToken)?);
            Some(rainshadow_proto::kpstore::claim_hash(&t))
        }
        None => None,
    };
    let id = kdf::scoped_id(&net, &id);
    log_id(&state, "kp_claim", &id);
    match with_db(&state, move |db, now, ttl| db.kp_claim(id.as_bytes(), token_hash, now, ttl)).await? {
        KpClaim::Found(p) => Ok(axum::Json(SlotBody { payload: B64(p) })),
        KpClaim::Empty => Err(ApiError::NotFound),
        KpClaim::BadToken => Err(ApiError::BadClaimToken),
    }
}

/// Only the store's owner reads its count: anyone else could tell from it when the owner
/// was added to a group (issue #4).
async fn net_kp_count(
    State(state): State<AppState>,
    Net(net): Net,
    Obj(id): Obj,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<axum::Json<KpCountResponse>> {
    require_net_key(&state, &headers, net).await?;
    let req: KpCountRequest = read_json_capped(body, SMALL_BODY).await?;
    if rainshadow_proto::kpstore::verify_count(&req) != Some(id) {
        return Err(ApiError::BadSignature);
    }
    let id = kdf::scoped_id(&net, &id);
    log_id(&state, "kp_count", &id);
    let status = with_db(&state, move |db, now, ttl| db.kp_status(id.as_bytes(), now, ttl)).await?;
    Ok(kp_response(status))
}

// ---------------------------------------------------------------------------------------
// invite mailboxes
// ---------------------------------------------------------------------------------------

async fn net_invite_register(
    State(state): State<AppState>,
    Net(net): Net,
    Obj(id): Obj,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<StatusCode> {
    require_net_key(&state, &headers, net).await?;
    let req: RegisterInviteRequest = read_json_capped(body, SMALL_BODY).await?;
    let h = hash32(&req.key_hash)?;
    let ttl = req.ttl_secs.clamp(1, MAX_INVITE_TTL_SECS);
    log_id(&state, "invite_register", &id);
    let ok = with_db(&state, move |db, now, _| {
        db.invite_register(id.as_bytes(), &h, now.saturating_add(ttl), now)
    })
    .await?;
    if ok {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::InviteTaken)
    }
}

async fn require_invite_key(state: &AppState, headers: &HeaderMap, id: MailboxId) -> ApiResult<()> {
    let h = bearer_hash(headers)?;
    let ok = with_db(state, move |db, now, _| db.invite_ok(id.as_bytes(), &h, now)).await?;
    if ok { Ok(()) } else { Err(ApiError::Unauthorized) }
}

async fn invite_append(
    State(state): State<AppState>,
    Obj(id): Obj,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<axum::Json<AppendResponse>> {
    require_invite_key(&state, &headers, id).await?;
    let req: AppendRequest = read_json(body).await?;
    if req.commit || req.signed.is_some() {
        return Err(ApiError::BadRequest("no_commits_here"));
    }
    // Invite mailboxes carry JoinRequests, not a group's traffic: a smaller payload cap than
    // a network's (the entry cap is per kind too, in `Db::append`).
    if req.payload.0.len() > rainshadow_proto::api::MAX_INVITE_PAYLOAD {
        return Err(ApiError::TooLarge);
    }
    do_append(&state, id, req.payload, false, MailboxKind::Invite).await
}

async fn invite_revoke(
    State(state): State<AppState>,
    Obj(id): Obj,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    require_invite_key(&state, &headers, id).await?;
    with_db(&state, move |db, _, _| db.invite_revoke(id.as_bytes())).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------------------
// reads (by stored ID; unauthenticated)
// ---------------------------------------------------------------------------------------

async fn fetch(
    State(state): State<AppState>,
    Obj(id): Obj,
    query: Result<Query<FetchQuery>, QueryRejection>,
) -> ApiResult<axum::Json<FetchResponse>> {
    let Query(q) = query.map_err(|_| ApiError::BadRequest("bad_query"))?;
    let limit = q
        .limit
        .unwrap_or(DEFAULT_FETCH_LIMIT)
        .clamp(1, MAX_FETCH_LIMIT);
    log_id(&state, "fetch", &id);
    let (entries, more) = with_db(&state, move |db, now, ttl| {
        db.fetch(id.as_bytes(), q.after, limit, now, ttl)
    })
    .await?;
    Ok(axum::Json(page(entries, more)))
}

fn page(entries: Vec<crate::db::StoredEntry>, more: bool) -> FetchResponse {
    FetchResponse {
        entries: entries
            .into_iter()
            .map(|e| Entry {
                seq: e.seq,
                payload: B64(e.payload),
            })
            .collect(),
        more,
    }
}

/// `POST /v2/fetch`: one page per requested mailbox, in order, for as many as fit one
/// [`MAX_FETCH_BYTES`] budget (always at least the first). Empty mailboxes cost nothing, so
/// a quiet client's whole poll is one request and one database task.
async fn fetch_batch(
    State(state): State<AppState>,
    body: Body,
) -> ApiResult<axum::Json<FetchBatchResponse>> {
    let req: FetchBatchRequest = read_json_capped(body, BATCH_BODY).await?;
    if req.mailboxes.is_empty() || req.mailboxes.len() > MAX_FETCH_BATCH {
        return Err(ApiError::BadRequest("bad_batch"));
    }
    let items: Vec<(MailboxId, u64, u32)> = req
        .mailboxes
        .iter()
        .map(|m| {
            (
                m.id,
                m.after,
                m.limit.unwrap_or(DEFAULT_FETCH_LIMIT).clamp(1, MAX_FETCH_LIMIT),
            )
        })
        .collect();
    for (id, _, _) in &items {
        log_id(&state, "fetch", id);
    }
    let pages = with_db(&state, move |db, now, ttl| {
        let mut budget = MAX_FETCH_BYTES;
        let mut pages = Vec::with_capacity(items.len());
        for (id, after, limit) in items {
            let (entries, more) = db.fetch_within(id.as_bytes(), after, limit, budget, now, ttl)?;
            let used: usize = entries.iter().map(|e| e.payload.len()).sum();
            budget = budget.saturating_sub(used);
            pages.push(page(entries, more));
            if budget == 0 {
                break;
            }
        }
        Ok(pages)
    })
    .await?;
    Ok(axum::Json(FetchBatchResponse { pages }))
}

async fn slot_get(
    State(state): State<AppState>,
    Obj(id): Obj,
) -> ApiResult<axum::Json<SlotBody>> {
    log_id(&state, "slot_get", &id);
    with_db(&state, move |db, now, ttl| db.slot_get(id.as_bytes(), now, ttl))
        .await?
        .map(|p| axum::Json(SlotBody { payload: B64(p) }))
        .ok_or(ApiError::NotFound)
}

// ---------------------------------------------------------------------------------------
// webhooks (SPEC §8.12)
// ---------------------------------------------------------------------------------------

fn hook_id_of(b: &B64) -> ApiResult<HookId> {
    b.0.as_slice()
        .try_into()
        .map_err(|_| ApiError::BadRequest("bad_hook_id"))
}

/// The pointer part of a creation or re-point: verified, with the pieces the row keeps.
struct Pointed {
    verified: hook::VerifiedPointer,
    pk_hash: [u8; 32],
    /// The request as sealers will read it back (`PointerRequest::view`).
    stored: Vec<u8>,
}

fn verify_pointer(req: &PointerRequest) -> ApiResult<Pointed> {
    let verified = req.verify().ok_or(ApiError::BadSignature)?;
    let stored = serde_json::to_vec(req).map_err(|_| ApiError::Internal)?;
    Ok(Pointed {
        pk_hash: hook::hook_pk_hash(&verified.pointer.hook_pk),
        verified,
        stored,
    })
}

/// The stored pointer, verified again (it was when stored, so this can't fail for a row the
/// server wrote).
fn stored_pointer(stored: &[u8]) -> Option<hook::VerifiedPointer> {
    let req: PointerRequest = serde_json::from_slice(stored).ok()?;
    req.verify()
}

/// `POST /v2/n/hook`: a network member makes a hook. The pointer's signatures are checked
/// here; the server learns which epoch mailbox it delivers to and nothing about the group.
async fn hook_create(
    State(state): State<AppState>,
    Net(net): Net,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<axum::Json<HookCreateResponse>> {
    require_net_key(&state, &headers, net).await?;
    let req: HookCreateRequest = read_json_capped(body, HOOK_BODY).await?;
    let token_hash = hash32(&req.token_hash)?;
    let p = verify_pointer(&req.pointer)?;
    let mailbox = kdf::scoped_id(&net, &p.verified.mailbox);
    log_id(&state, "hook_create", &mailbox);
    let wake_seed = Secret32::random();
    let wake_pk = rainshadow_proto::wake::SenderKey::from_seed(wake_seed.0).public();
    let ok = with_db(&state, move |db, now, _| {
        db.hook_create(
            &p.verified.pointer.hook_id,
            net.as_bytes(),
            &token_hash,
            p.verified.pointer.counter,
            mailbox.as_bytes(),
            &p.pk_hash,
            &p.verified.pointer.member_pk,
            &p.stored,
            p.verified.pointer.signed_ms,
            wake_seed.as_bytes(),
            now,
        )
    })
    .await?;
    if !ok {
        return Err(ApiError::HookExists);
    }
    Ok(axum::Json(HookCreateResponse { wake_pk: B64(wake_pk.to_vec()) }))
}

/// `PUT /v2/n/hook`: re-point after a commit, refresh a pointer's signing time, or (signed
/// by the root) take the hook back (`PointerRequest::accepts`, SPEC §8.12).
async fn hook_repoint(
    State(state): State<AppState>,
    Net(net): Net,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<StatusCode> {
    require_net_key(&state, &headers, net).await?;
    let req: PointerRequest = read_json_capped(body, HOOK_BODY).await?;
    let p = verify_pointer(&req)?;
    let mailbox = kdf::scoped_id(&net, &p.verified.mailbox);
    log_id(&state, "hook_repoint", &mailbox);
    let out = with_db(&state, move |db, now, _| {
        let new = p.verified.clone();
        db.hook_repoint(
            &p.verified.pointer.hook_id,
            net.as_bytes(),
            p.verified.pointer.counter,
            mailbox.as_bytes(),
            &p.pk_hash,
            &p.verified.pointer.member_pk,
            &p.stored,
            p.verified.pointer.signed_ms,
            |stored| match stored_pointer(stored) {
                Some(prev) => PointerRequest::accepts(&prev, &new),
                None => PointerVerdict::Fork,
            },
            now,
        )
    })
    .await?;
    match out {
        HookRepoint::Ok => Ok(StatusCode::NO_CONTENT),
        HookRepoint::NotFound => Err(ApiError::NotFound),
        HookRepoint::Stale => Err(ApiError::StalePointer),
        HookRepoint::Fork => Err(ApiError::ChainFork),
    }
}

/// `POST /v2/n/hook/delete`: signed by the member key of the current pointer and naming its
/// counter (a member of the channel's current epoch; who may is the clients' rule), or by
/// the hook's root key (its creator), whatever the pointer says.
async fn hook_delete(
    State(state): State<AppState>,
    Net(net): Net,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<StatusCode> {
    require_net_key(&state, &headers, net).await?;
    let req: HookDeleteRequest = read_json_capped(body, SMALL_BODY).await?;
    let id = hook_id_of(&req.hook_id)?;
    let row = with_db(&state, move |db, _, _| db.hook_get(&id)).await?;
    let Some(row) = row.filter(|r| r.network == *net.as_bytes()) else {
        return Err(ApiError::NotFound);
    };
    let only_if = match req.by {
        HookSigner::Member => {
            if req.counter != row.counter || !hook::verify_delete(&row.member_pk, &id, req.counter, &req.sig.0) {
                return Err(ApiError::BadSignature);
            }
            Some((row.counter, row.member_pk))
        }
        HookSigner::Root => {
            let root = stored_pointer(&row.pointer).ok_or(ApiError::Internal)?.chain.root;
            if !hook::verify_delete(&root, &id, req.counter, &req.sig.0) {
                return Err(ApiError::BadSignature);
            }
            None
        }
    };
    let gone = with_db(&state, move |db, _, _| db.hook_delete(&id, net.as_bytes(), only_if)).await?;
    // A member-signed deletion that found the pointer moved meanwhile was for the old one.
    if gone { Ok(StatusCode::NO_CONTENT) } else { Err(ApiError::BadSignature) }
}

/// `PUT /v2/n/hook/wake`: the devices to wake for the hook's entries (SPEC §8.9, §8.12),
/// signed by the current pointer's member key. Replaces what was registered.
async fn hook_wake(
    State(state): State<AppState>,
    Net(net): Net,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<StatusCode> {
    require_net_key(&state, &headers, net).await?;
    let req: HookWakeRequest = read_json_capped(body, HOOK_WAKE_BODY).await?;
    let id = hook_id_of(&req.hook_id)?;
    let row = with_db(&state, move |db, _, _| db.hook_get(&id)).await?;
    let Some(row) = row.filter(|r| r.network == *net.as_bytes()) else {
        return Err(ApiError::NotFound);
    };
    let Some((_, regs)) = req.verify(&row.member_pk, row.counter) else {
        return Err(ApiError::BadSignature);
    };
    let bytes = (!regs.is_empty()).then(|| req.regs.0.clone());
    let ok = with_db(&state, move |db, now, _| db.hook_set_wake(&id, net.as_bytes(), bytes.as_deref(), now)).await?;
    if ok { Ok(StatusCode::NO_CONTENT) } else { Err(ApiError::NotFound) }
}

/// After a hook entry landed: wake the registered devices through their relays, if the
/// relay is one this server posts to. The token is the hook's slot in each cap, unmasked
/// with the hook's wake key; the relay checks and rate-limits it like any sender's.
fn wake_for_hook(state: &AppState, row: &crate::db::HookRow) {
    let Some(bytes) = &row.wake_regs else { return };
    let Ok(regs) = hook::decode_wake_regs(bytes) else { return };
    let key = rainshadow_proto::wake::SenderKey::from_seed(row.wake_seed);
    let allowed: Vec<String> = state.inner.cfg.push_relays.iter().map(|r| rainshadow_proto::wake::normalize_relay_url(r)).collect();
    for r in regs {
        let relay = rainshadow_proto::wake::normalize_relay_url(&r.relay);
        if !allowed.contains(&relay) {
            continue;
        }
        let Some(token) = rainshadow_proto::wake::unmask_sender_token(&key, &r.epk, r.slot, &r.sealed) else {
            continue;
        };
        state.inner.waker.wake(
            relay,
            rainshadow_proto::wake::WakeRequest {
                cap: B64(r.cap),
                sender: r.slot,
                token: B64(token.to_vec()),
                preview: None,
            },
        );
    }
}

/// The hook named in a token-authenticated request, if the bearer is its token. Unknown
/// hook and wrong token look the same (401), so a token can't be used to enumerate.
async fn hook_for_token(state: &AppState, headers: &HeaderMap, id: HookId) -> ApiResult<crate::db::HookRow> {
    let h = bearer_hash(headers)?;
    let row = with_db(state, move |db, _, _| db.hook_get(&id)).await?;
    match row {
        Some(r) if r.token_hash == h => Ok(r),
        _ => Err(ApiError::Unauthorized),
    }
}

/// `GET /v2/hook/pointer` (hook token, hook ID in the header): where the hook delivers, as
/// the sealer checks it against the root key in its link. The epoch mailbox stays here.
async fn hook_pointer(
    State(state): State<AppState>,
    HookHdr(id): HookHdr,
    headers: HeaderMap,
) -> ApiResult<axum::Json<hook::PointerView>> {
    let row = hook_for_token(&state, &headers, id).await?;
    let stored: PointerRequest = serde_json::from_slice(&row.pointer).map_err(|_| ApiError::Internal)?;
    Ok(axum::Json(stored.view().map_err(|_| ApiError::Internal)?))
}

/// `POST /v2/hook` (hook token, hook ID in the header): a sealed entry. The token is checked
/// before the body is read; the entry's clear header must name this hook and the key the
/// current pointer holds, else 409 `stale_key` and the sealer refetches.
async fn hook_submit(
    State(state): State<AppState>,
    HookHdr(id): HookHdr,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<axum::Json<HookSubmitResponse>> {
    let h = bearer_hash(&headers)?;
    let row = hook_for_token(&state, &headers, id).await?;
    let req: HookSubmitRequest = read_json_capped(body, HOOK_SUBMIT_BODY).await?;
    if req.payload.0.len() > MAX_HOOK_SEALED {
        return Err(ApiError::TooLarge);
    }
    let header = hook::hook_header(&req.payload.0).ok_or(ApiError::BadRequest("bad_hook_envelope"))?;
    if header.hook_id != id {
        return Err(ApiError::BadRequest("bad_hook_envelope"));
    }
    let out = with_db(&state, move |db, now, ttl| {
        db.hook_submit(&id, &h, &header.pk_hash, &req.payload.0, now, ttl)
    })
    .await?;
    match out {
        HookSubmit::Appended { seq } => {
            wake_for_hook(&state, &row);
            Ok(axum::Json(HookSubmitResponse { seq }))
        }
        // Same answer for a missing hook and a wrong token.
        HookSubmit::NotFound | HookSubmit::BadToken => Err(ApiError::Unauthorized),
        HookSubmit::StaleKey => Err(ApiError::StaleKey),
        HookSubmit::RateLimited => Err(ApiError::TooMany),
        HookSubmit::Full => Err(ApiError::Full),
    }
}
