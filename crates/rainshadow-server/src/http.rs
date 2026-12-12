//! HTTP API (SPEC §6.2), using the types in `rainshadow_proto::api`.
//!
//! Request bodies are read by hand (not with axum's `Json`) so every error, including
//! oversize bodies and bad JSON, comes back as an `ErrorBody`.
//!
//! Writes in a network's scope (`/v2/n/{net}/…`) carry the network ID and an inner object
//! ID; the handler checks the key, computes the stored ID `kdf::scoped_id(net, inner)` and
//! keeps neither input (SPEC §6.3).

use axum::BoxError;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::error_handling::HandleErrorLayer;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use rainshadow_proto::api::{
    AUTH_SCHEME, AppendRequest, AppendResponse, CommitConflict, CreateNetworkRequest,
    CreateNetworkResponse, DEFAULT_FETCH_LIMIT, Entry, ErrorBody, FetchQuery, FetchResponse,
    KeyProbeRequest, KeyProbeResponse, KeyStatus, KpCountResponse, KpDepositRequest,
    MAX_FETCH_LIMIT, MAX_INVITE_TTL_SECS,
    MAX_KP_PER_DEPOSIT, MAX_PAYLOAD, RegisterInviteRequest, RotateKeyRequest, ServerInfo,
    SlotBody,
};
use rainshadow_proto::b64::B64;
use rainshadow_proto::ids::{MailboxId, ServerNetId};
use rainshadow_proto::invite::ticket_ok;
use rainshadow_proto::kdf;
use serde::de::DeserializeOwned;
use std::time::Duration;
use tower::limit::GlobalConcurrencyLimitLayer;
use tower::load_shed::LoadShedLayer;
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::timeout::TimeoutLayer;

use crate::AppState;
use crate::db::{AppendOutcome, Db, KeyState, MailboxKind};

/// Largest accepted request body: one max-size payload as base64 (4/3) plus JSON framing.
/// Also caps a whole KP deposit, which is far below this in practice (~8 KiB sealed each).
pub const MAX_BODY: usize = MAX_PAYLOAD / 3 * 4 + 4 + 4096;

/// The API with its limits ([`with_limits`]) and headers telling caches and proxies (a
/// Cloudflare tunnel, say) not to keep responses.
pub fn router(state: AppState) -> Router {
    let timeout = state.inner.cfg.request_timeout;
    let in_flight = state.inner.cfg.max_in_flight.max(1);
    with_limits(routes(state), timeout, in_flight)
}

/// Wrap `app` in the server's limits: a deadline per request (408), a cap on requests in
/// flight across all routes, and, outside the cap, load shedding: a request that arrives
/// while every slot is taken is refused at once with 503 instead of queueing for a slot
/// until its deadline (SPEC §14, "Server load shedding"). Authentication happens inside the
/// handler, so a queue would let anyone hold the slots with slow requests and stall every
/// client for a deadline per round; refusing keeps the stall to the slow requests themselves.
/// Every response, including a 408 or 503, carries `Cache-Control: no-store` and
/// `X-Content-Type-Options: nosniff`.
pub fn with_limits(app: Router, timeout: Duration, in_flight: usize) -> Router {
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
            ))
            .layer(HandleErrorLayer::new(|_: BoxError| async {
                StatusCode::SERVICE_UNAVAILABLE
            }))
            .layer(LoadShedLayer::new())
            .layer(GlobalConcurrencyLimitLayer::new(in_flight.max(1))),
    )
}

fn routes(state: AppState) -> Router {
    Router::new()
        .route("/v2/info", get(info))
        .route("/v2/networks", post(create_network))
        .route("/v2/n/{net}/key", get(key_status).post(key_rotate))
        .route("/v2/n/{net}/key/probe", post(key_probe))
        .route("/v2/n/{net}/mailbox/{id}", post(net_append))
        .route("/v2/n/{net}/slot/{id}", put(net_slot_put))
        .route("/v2/n/{net}/kp/{id}", post(net_kp_deposit))
        .route("/v2/n/{net}/kp/{id}/claim", post(net_kp_claim))
        .route("/v2/n/{net}/invite/{id}", put(net_invite_register))
        .route("/v2/invite/{id}", post(invite_append).delete(invite_revoke))
        .route("/v2/mailbox/{id}", get(fetch))
        .route("/v2/slot/{id}", get(slot_get))
        .route("/v2/kp/{id}/count", get(kp_count))
        .fallback(|| async { ApiError::NotFound })
        .with_state(state)
}

#[derive(Debug)]
enum ApiError {
    BadRequest(&'static str),
    Unauthorized,
    BadTicket,
    NotFound,
    TooLarge,
    Conflict(u64),
    Full,
    /// Another key is registered for this invite mailbox and hasn't expired.
    InviteTaken,
    Internal,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, msg) = match self {
            ApiError::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
            ApiError::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized"),
            ApiError::BadTicket => (StatusCode::FORBIDDEN, "bad_ticket"),
            ApiError::NotFound => (StatusCode::NOT_FOUND, "not_found"),
            ApiError::TooLarge => (StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large"),
            ApiError::Internal => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
            ApiError::Full => (StatusCode::INSUFFICIENT_STORAGE, "mailbox_full"),
            ApiError::InviteTaken => (StatusCode::CONFLICT, "invite_taken"),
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
    let bytes = to_bytes(body, MAX_BODY)
        .await
        .map_err(|_| ApiError::TooLarge)?;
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
    })
}

// ---------------------------------------------------------------------------------------
// admission and keys
// ---------------------------------------------------------------------------------------

async fn create_network(
    State(state): State<AppState>,
    body: Body,
) -> ApiResult<axum::Json<CreateNetworkResponse>> {
    let req: CreateNetworkRequest = read_json(body).await?;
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
    Path(net): Path<String>,
    headers: HeaderMap,
) -> ApiResult<axum::Json<KeyStatus>> {
    let net = parse_net(&net)?;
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
    Path(net): Path<String>,
    body: Body,
) -> ApiResult<axum::Json<KeyProbeResponse>> {
    let net = parse_net(&net)?;
    let req: KeyProbeRequest = read_json(body).await?;
    let probe = hash32(&req.probe)?;
    let hashes = with_db(&state, move |db, now, _| db.live_key_hashes(net.as_bytes(), now)).await?;
    let known = hashes.iter().any(|h| kdf::key_probe(h) == probe);
    Ok(axum::Json(KeyProbeResponse { known }))
}

async fn key_rotate(
    State(state): State<AppState>,
    Path(net): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<StatusCode> {
    let net = parse_net(&net)?;
    let h = bearer_hash(&headers)?;
    let req: RotateKeyRequest = read_json(body).await?;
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
    req: AppendRequest,
    kind: MailboxKind,
) -> ApiResult<axum::Json<AppendResponse>> {
    check_payload(&req.payload)?;
    log_id(state, "append", &id);
    let outcome = with_db(state, move |db, now, ttl| {
        db.append(id.as_bytes(), &req.payload.0, req.commit, kind, now, ttl)
    })
    .await?;
    match outcome {
        AppendOutcome::Appended {
            seq,
            first_commit_seq,
        } => Ok(axum::Json(AppendResponse {
            seq,
            first_commit_seq,
        })),
        AppendOutcome::Conflict { commit_seq } => Err(ApiError::Conflict(commit_seq)),
        AppendOutcome::Full => Err(ApiError::Full),
        // The key is good for the other write path, not for this mailbox.
        AppendOutcome::WrongKind => Err(ApiError::Unauthorized),
    }
}

async fn net_append(
    State(state): State<AppState>,
    Path((net, id)): Path<(String, String)>,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<axum::Json<AppendResponse>> {
    let net = parse_net(&net)?;
    let id = parse_id(&id)?;
    require_net_key(&state, &headers, net).await?;
    let req: AppendRequest = read_json(body).await?;
    do_append(&state, kdf::scoped_id(&net, &id), req, MailboxKind::Scoped).await
}

async fn net_slot_put(
    State(state): State<AppState>,
    Path((net, id)): Path<(String, String)>,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<StatusCode> {
    let net = parse_net(&net)?;
    let id = parse_id(&id)?;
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

async fn net_kp_deposit(
    State(state): State<AppState>,
    Path((net, id)): Path<(String, String)>,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<axum::Json<KpCountResponse>> {
    let net = parse_net(&net)?;
    let id = parse_id(&id)?;
    require_net_key(&state, &headers, net).await?;
    let req: KpDepositRequest = read_json(body).await?;
    if req.payloads.is_empty() || req.payloads.len() > MAX_KP_PER_DEPOSIT {
        return Err(ApiError::BadRequest("bad_kp_count"));
    }
    for p in &req.payloads {
        check_payload(p)?;
    }
    let id = kdf::scoped_id(&net, &id);
    log_id(&state, "kp_deposit", &id);
    let payloads: Vec<Vec<u8>> = req.payloads.into_iter().map(|p| p.0).collect();
    let count = with_db(&state, move |db, now, ttl| {
        db.kp_deposit(id.as_bytes(), &payloads, now, ttl)
    })
    .await?;
    Ok(axum::Json(KpCountResponse { count }))
}

async fn net_kp_claim(
    State(state): State<AppState>,
    Path((net, id)): Path<(String, String)>,
    headers: HeaderMap,
) -> ApiResult<axum::Json<SlotBody>> {
    let net = parse_net(&net)?;
    let id = parse_id(&id)?;
    require_net_key(&state, &headers, net).await?;
    let id = kdf::scoped_id(&net, &id);
    log_id(&state, "kp_claim", &id);
    with_db(&state, move |db, now, ttl| db.kp_claim(id.as_bytes(), now, ttl))
        .await?
        .map(|p| axum::Json(SlotBody { payload: B64(p) }))
        .ok_or(ApiError::NotFound)
}

// ---------------------------------------------------------------------------------------
// invite mailboxes
// ---------------------------------------------------------------------------------------

async fn net_invite_register(
    State(state): State<AppState>,
    Path((net, id)): Path<(String, String)>,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<StatusCode> {
    let net = parse_net(&net)?;
    let id = parse_id(&id)?;
    require_net_key(&state, &headers, net).await?;
    let req: RegisterInviteRequest = read_json(body).await?;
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
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<axum::Json<AppendResponse>> {
    let id = parse_id(&id)?;
    require_invite_key(&state, &headers, id).await?;
    let req: AppendRequest = read_json(body).await?;
    if req.commit {
        return Err(ApiError::BadRequest("no_commits_here"));
    }
    // Invite mailboxes carry JoinRequests, not a group's traffic: a smaller payload cap than
    // a network's (the entry cap is per kind too, in `Db::append`).
    if req.payload.0.len() > rainshadow_proto::api::MAX_INVITE_PAYLOAD {
        return Err(ApiError::TooLarge);
    }
    do_append(&state, id, req, MailboxKind::Invite).await
}

async fn invite_revoke(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    let id = parse_id(&id)?;
    require_invite_key(&state, &headers, id).await?;
    with_db(&state, move |db, _, _| db.invite_revoke(id.as_bytes())).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------------------
// reads (by stored ID; unauthenticated)
// ---------------------------------------------------------------------------------------

async fn fetch(
    State(state): State<AppState>,
    Path(id): Path<String>,
    query: Result<Query<FetchQuery>, QueryRejection>,
) -> ApiResult<axum::Json<FetchResponse>> {
    let id = parse_id(&id)?;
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
    Ok(axum::Json(FetchResponse {
        entries: entries
            .into_iter()
            .map(|e| Entry {
                seq: e.seq,
                payload: B64(e.payload),
                commit: e.commit,
            })
            .collect(),
        more,
    }))
}

async fn slot_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<axum::Json<SlotBody>> {
    let id = parse_id(&id)?;
    log_id(&state, "slot_get", &id);
    with_db(&state, move |db, now, ttl| db.slot_get(id.as_bytes(), now, ttl))
        .await?
        .map(|p| axum::Json(SlotBody { payload: B64(p) }))
        .ok_or(ApiError::NotFound)
}

async fn kp_count(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<axum::Json<KpCountResponse>> {
    let id = parse_id(&id)?;
    log_id(&state, "kp_count", &id);
    let count = with_db(&state, move |db, now, ttl| db.kp_count(id.as_bytes(), now, ttl)).await?;
    Ok(axum::Json(KpCountResponse { count }))
}
