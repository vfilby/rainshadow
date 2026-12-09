//! HTTP API between clients and `rainshadow-server` (SPEC.md §6). JSON bodies; all byte
//! fields are base64url (no padding) via [`B64`]; mailbox IDs in paths are base64url.
//!
//! | Method | Path                          | Auth  | Body → Response                                  |
//! |--------|-------------------------------|-------|--------------------------------------------------|
//! | GET    | `/v1/info`                    | –     | → [`ServerInfo`]                                 |
//! | POST   | `/v1/mailbox/{id}`            | write | [`AppendRequest`] → 200 [`AppendResponse`] / 409 [`CommitConflict`] / 507 mailbox_full |
//! | GET    | `/v1/mailbox/{id}?after=&limit=` | –  | → 200 [`FetchResponse`] (unknown mailbox = empty) |
//! | PUT    | `/v1/slot/{id}`               | write | [`SlotBody`] → 204                               |
//! | GET    | `/v1/slot/{id}`               | –     | → 200 [`SlotBody`] / 404                         |
//! | POST   | `/v1/kp/{id}`                 | write | [`KpDepositRequest`] → 200 [`KpCountResponse`]   |
//! | POST   | `/v1/kp/{id}/claim`           | write | → 200 [`SlotBody`] (entry removed) / 404         |
//! | GET    | `/v1/kp/{id}/count`           | –     | → 200 [`KpCountResponse`]                        |
//!
//! Errors other than 409 use [`ErrorBody`] with status 400 (bad id/body), 401 (missing/bad
//! write token), 413 (payload > [`MAX_PAYLOAD`]), 507 (mailbox holds
//! [`MAX_ENTRIES_PER_MAILBOX`] live entries).

use serde::{Deserialize, Serialize};

use crate::b64::B64;
use crate::ids::MailboxId;

pub const API_PREFIX: &str = "/v1";
/// `Authorization: Bearer <write token>` is required on every POST/PUT.
/// POC stand-in for Privacy Pass anonymous tokens (SPEC §6.3).
pub const AUTH_SCHEME: &str = "Bearer";
pub const DEFAULT_FETCH_LIMIT: u32 = 100;
pub const MAX_FETCH_LIMIT: u32 = 500;
/// Max decoded payload per entry/slot/key package (equals [`crate::seal::MAX_SEALED_LEN`]).
pub const MAX_PAYLOAD: usize = crate::seal::MAX_SEALED_LEN;
/// Max key packages per deposit request.
pub const MAX_KP_PER_DEPOSIT: usize = 32;
/// Max commit entries one mailbox accepts (SPEC §6.2 "first valid commit wins"). Bounds how
/// much junk a squatter can make every member validate per epoch.
pub const MAX_COMMITS_PER_MAILBOX: u64 = 16;
/// Max live entries per mailbox; appends beyond it get 507 `mailbox_full`.
pub const MAX_ENTRIES_PER_MAILBOX: u64 = 16384;
/// A fetch response carries at most this many payload bytes (at least one entry), then
/// sets `more = true`.
pub const MAX_FETCH_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerInfo {
    /// Always "rainshadow".
    pub software: String,
    /// [`crate::PROTOCOL_VERSION`].
    pub protocol: String,
    /// Retention for entries, slots and key packages, in seconds.
    pub ttl_secs: u64,
    pub max_payload: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppendRequest {
    /// Sealed envelope.
    pub payload: B64,
    /// True for MLS commits. The server keeps up to [`MAX_COMMITS_PER_MAILBOX`] commit
    /// entries per mailbox, in seq order; clients apply the **first valid** one (SPEC
    /// §8.4), so junk can't freeze a group. Past the cap the server answers 409. Because
    /// epoch mailboxes rotate every epoch, this orders commits per group without the server
    /// knowing anything about groups or epochs.
    #[serde(default)]
    pub commit: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppendResponse {
    /// Per-mailbox sequence number assigned to this entry (starts at 1).
    pub seq: u64,
    /// For commit appends: seq of the mailbox's lowest live commit entry (possibly this
    /// one). If it is lower than `seq`, earlier commits exist and the client must check
    /// whether one of them is valid before merging its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_commit_seq: Option<u64>,
}

/// 409 body: the mailbox already holds [`MAX_COMMITS_PER_MAILBOX`] commits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitConflict {
    /// Always "commit_conflict".
    pub error: String,
    /// Seq of the mailbox's first commit entry; fetch from `after = commit_seq - 1`.
    pub commit_seq: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FetchQuery {
    /// Return entries with seq > after. 0 = from the start.
    #[serde(default)]
    pub after: u64,
    pub limit: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub seq: u64,
    pub payload: B64,
    pub commit: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FetchResponse {
    /// Ascending by seq.
    pub entries: Vec<Entry>,
    /// True if more entries exist after the last one returned.
    pub more: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotBody {
    pub payload: B64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KpDepositRequest {
    pub payloads: Vec<B64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KpCountResponse {
    pub count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub error: String,
}

pub fn info_path() -> String {
    format!("{API_PREFIX}/info")
}
pub fn mailbox_path(id: &MailboxId) -> String {
    format!("{API_PREFIX}/mailbox/{}", id.to_b64())
}
pub fn slot_path(id: &MailboxId) -> String {
    format!("{API_PREFIX}/slot/{}", id.to_b64())
}
pub fn kp_path(id: &MailboxId) -> String {
    format!("{API_PREFIX}/kp/{}", id.to_b64())
}
pub fn kp_claim_path(id: &MailboxId) -> String {
    format!("{API_PREFIX}/kp/{}/claim", id.to_b64())
}
pub fn kp_count_path(id: &MailboxId) -> String {
    format!("{API_PREFIX}/kp/{}/count", id.to_b64())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_uses_base64() {
        let r = AppendRequest {
            payload: B64(vec![0xff, 0x00]),
            commit: true,
        };
        let j = serde_json::to_string(&r).unwrap();
        assert_eq!(j, r#"{"payload":"_wA","commit":true}"#);
        assert_eq!(serde_json::from_str::<AppendRequest>(&j).unwrap(), r);
        let d: AppendRequest = serde_json::from_str(r#"{"payload":""}"#).unwrap();
        assert!(!d.commit);
        let id = MailboxId([0u8; 32]);
        assert_eq!(mailbox_path(&id).len(), "/v1/mailbox/".len() + 43);
    }
}
