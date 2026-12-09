//! HTTP API (SPEC §6.2), using the types in `rainshadow_proto::api`.
//!
//! Request bodies are read by hand (not with axum's `Json`) so every error, including
//! oversize bodies and bad JSON, comes back as an `ErrorBody`.

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use rainshadow_proto::api::{
    AUTH_SCHEME, AppendRequest, AppendResponse, CommitConflict, DEFAULT_FETCH_LIMIT, Entry,
    ErrorBody, FetchQuery, FetchResponse, KpCountResponse, KpDepositRequest, MAX_FETCH_LIMIT,
    MAX_KP_PER_DEPOSIT, MAX_PAYLOAD, ServerInfo, SlotBody,
};
use rainshadow_proto::b64::B64;
use rainshadow_proto::ids::MailboxId;
use serde::de::DeserializeOwned;

use crate::AppState;
use crate::db::{AppendOutcome, Db};

/// Largest accepted request body: one max-size payload as base64 (4/3) plus JSON framing.
/// Also caps a whole KP deposit, which is far below this in practice (~8 KiB sealed each).
pub const MAX_BODY: usize = MAX_PAYLOAD / 3 * 4 + 4 + 4096;

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/v1/info", get(info))
        .route("/v1/mailbox/{id}", post(append).get(fetch))
        .route("/v1/slot/{id}", get(slot_get).put(slot_put))
        .route("/v1/kp/{id}", post(kp_deposit))
        .route("/v1/kp/{id}/claim", post(kp_claim))
        .route("/v1/kp/{id}/count", get(kp_count))
        .fallback(|| async { ApiError::NotFound })
        .with_state(state)
}

#[derive(Debug)]
enum ApiError {
    BadRequest(&'static str),
    Unauthorized,
    NotFound,
    TooLarge,
    Conflict(u64),
    Full,
    Internal,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, msg) = match self {
            ApiError::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
            ApiError::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized"),
            ApiError::NotFound => (StatusCode::NOT_FOUND, "not_found"),
            ApiError::TooLarge => (StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large"),
            ApiError::Internal => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
            ApiError::Full => (StatusCode::INSUFFICIENT_STORAGE, "mailbox_full"),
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

/// Constant-time comparison so the token can't be guessed byte by byte from timing.
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn require_write(state: &AppState, headers: &HeaderMap) -> ApiResult<()> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix(AUTH_SCHEME))
        .and_then(|v| v.strip_prefix(' '))
        .ok_or(ApiError::Unauthorized)?;
    if ct_eq(token.as_bytes(), state.inner.cfg.write_token.as_bytes()) {
        Ok(())
    } else {
        Err(ApiError::Unauthorized)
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

/// Mailbox IDs only appear in logs with `--debug-log-ids` (SPEC §6.5).
fn log_id(state: &AppState, op: &str, id: &MailboxId) {
    if state.inner.cfg.debug_log_ids {
        tracing::debug!(op, id = %id.to_b64());
    }
}

async fn info(State(state): State<AppState>) -> axum::Json<ServerInfo> {
    axum::Json(ServerInfo {
        software: "rainshadow".into(),
        protocol: rainshadow_proto::PROTOCOL_VERSION.into(),
        ttl_secs: state.ttl_secs(),
        max_payload: MAX_PAYLOAD as u64,
    })
}

async fn append(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<axum::Json<AppendResponse>> {
    require_write(&state, &headers)?;
    let id = parse_id(&id)?;
    let req: AppendRequest = read_json(body).await?;
    check_payload(&req.payload)?;
    log_id(&state, "append", &id);
    let outcome = with_db(&state, move |db, now, ttl| {
        db.append(id.as_bytes(), &req.payload.0, req.commit, now, ttl)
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
    }
}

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

async fn slot_put(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<StatusCode> {
    require_write(&state, &headers)?;
    let id = parse_id(&id)?;
    let req: SlotBody = read_json(body).await?;
    check_payload(&req.payload)?;
    log_id(&state, "slot_put", &id);
    with_db(&state, move |db, now, _| {
        db.slot_put(id.as_bytes(), &req.payload.0, now)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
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

async fn kp_deposit(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<axum::Json<KpCountResponse>> {
    require_write(&state, &headers)?;
    let id = parse_id(&id)?;
    let req: KpDepositRequest = read_json(body).await?;
    if req.payloads.is_empty() || req.payloads.len() > MAX_KP_PER_DEPOSIT {
        return Err(ApiError::BadRequest("bad_kp_count"));
    }
    for p in &req.payloads {
        check_payload(p)?;
    }
    log_id(&state, "kp_deposit", &id);
    let payloads: Vec<Vec<u8>> = req.payloads.into_iter().map(|p| p.0).collect();
    let count = with_db(&state, move |db, now, ttl| {
        db.kp_deposit(id.as_bytes(), &payloads, now, ttl)
    })
    .await?;
    Ok(axum::Json(KpCountResponse { count }))
}

async fn kp_claim(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<axum::Json<SlotBody>> {
    require_write(&state, &headers)?;
    let id = parse_id(&id)?;
    log_id(&state, "kp_claim", &id);
    with_db(&state, move |db, now, ttl| db.kp_claim(id.as_bytes(), now, ttl))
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

#[cfg(test)]
mod tests {
    use super::ct_eq;

    #[test]
    fn ct_eq_works() {
        assert!(ct_eq(b"abc", b"abc"));
        assert!(!ct_eq(b"abc", b"abd"));
        assert!(!ct_eq(b"abc", b"ab"));
        assert!(ct_eq(b"", b""));
    }
}
