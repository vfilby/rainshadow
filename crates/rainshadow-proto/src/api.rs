//! HTTP API between clients and `rainshadow-server` (SPEC.md §6). JSON bodies; all byte
//! fields are base64url (no padding) via [`B64`].
//!
//! Object and network IDs travel in headers, never in the URL path (SPEC §6.2): `{net}` =
//! [`ServerNetId`] in [`NET_HEADER`]; `{id}` = a 32-byte [`MailboxId`] in [`ID_HEADER`]: the
//! **inner** ID on `/v2/n/…` writes (the server stores `kdf::scoped_id(net, inner)`), the
//! stored (outer) ID on reads, the raw invite mailbox ID on `/v2/invite`. Proxies log
//! request lines by default, not these headers. Servers that do this list
//! [`FEATURE_IDS_IN_HEADERS`] in [`ServerInfo::features`].
//!
//! | Method | Path               | Headers     | Auth        | Body → Response                                  |
//! |--------|--------------------|-------------|-------------|--------------------------------------------------|
//! | GET    | `/v2/info`         |             | –           | → [`ServerInfo`]                                 |
//! | POST   | `/v2/networks`     |             | ticket      | [`CreateNetworkRequest`] → [`CreateNetworkResponse`] / 403 bad_ticket |
//! | GET    | `/v2/n/key`        | net         | network key | → [`KeyStatus`]                                  |
//! | POST   | `/v2/n/key`        | net         | network key | [`RotateKeyRequest`] → 204                       |
//! | POST   | `/v2/n/key/probe`  | net         | –           | [`KeyProbeRequest`] → 200 [`KeyProbeResponse`]   |
//! | POST   | `/v2/n/mailbox`    | net, id     | network key | [`AppendRequest`] → 200 [`AppendResponse`] / 409 [`CommitConflict`] / 507 mailbox_full |
//! | PUT    | `/v2/n/slot`       | net, id     | network key | [`SlotBody`] → 204                               |
//! | POST   | `/v2/n/kp`         | net, id     | network key | [`KpDepositRequest`] → 200 [`KpCountResponse`]   |
//! | POST   | `/v2/n/kp/claim`   | net, id     | network key | → 200 [`SlotBody`] (entry removed) / 404         |
//! | PUT    | `/v2/n/invite`     | net, id     | network key | [`RegisterInviteRequest`] → 204                  |
//! | POST   | `/v2/invite`       | id          | invite key  | [`AppendRequest`] (no commits) → 200 [`AppendResponse`] |
//! | DELETE | `/v2/invite`       | id          | invite key  | → 204                                            |
//! | POST   | `/v2/fetch`        |             | –           | [`FetchBatchRequest`] → 200 [`FetchBatchResponse`] (pages for a prefix of the request) |
//! | GET    | `/v2/mailbox?after=&limit=` | id | –         | → 200 [`FetchResponse`] (unknown mailbox = empty) |
//! | GET    | `/v2/slot`         | id          | –           | → 200 [`SlotBody`] / 404                         |
//! | GET    | `/v2/kp/count`     | id          | –           | → 200 [`KpCountResponse`]                        |
//!
//! **Legacy routes** (deprecated; servers keep answering them for clients from before
//! [`FEATURE_IDS_IN_HEADERS`]): the same operations with the IDs as base64url path segments
//! instead of headers: `/v2/n/{net}/key`, `/v2/n/{net}/key/probe`,
//! `/v2/n/{net}/mailbox/{id}`, `/v2/n/{net}/slot/{id}`, `/v2/n/{net}/kp/{id}`,
//! `/v2/n/{net}/kp/{id}/claim`, `/v2/n/{net}/invite/{id}`, `/v2/invite/{id}`,
//! `/v2/mailbox/{id}`, `/v2/slot/{id}`, `/v2/kp/{id}/count`. Clients use them only with a
//! server whose [`ServerInfo`] lacks the feature.
//!
//! Errors other than 409 use [`ErrorBody`] with status 400 (bad or missing id/network,
//! bad body), 401 (missing, bad, expired or foreign key), 403 (bad ticket), 413 (payload >
//! [`MAX_PAYLOAD`]), 507 (mailbox holds [`MAX_ENTRIES_PER_MAILBOX`] live entries).

use serde::{Deserialize, Serialize};

use crate::b64::B64;
use crate::ids::{MailboxId, ServerNetId};

pub const API_PREFIX: &str = "/v2";
/// Header carrying the network ID ([`ServerNetId`], base64url) on `/v2/n/…` routes.
pub const NET_HEADER: &str = "x-rainshadow-net";
/// Header carrying the object ID ([`MailboxId`], base64url): inner on `/v2/n/…` writes,
/// stored on reads, raw on `/v2/invite`.
pub const ID_HEADER: &str = "x-rainshadow-id";
/// [`ServerInfo::features`] entry: the server answers the ID-free routes, with IDs in
/// [`NET_HEADER`] and [`ID_HEADER`] (SPEC §6.2). Clients use the legacy path routes
/// with a server that doesn't list it.
pub const FEATURE_IDS_IN_HEADERS: &str = "ids-in-headers";
/// `Authorization: Bearer <key b64>`: a network's write key or an invite key (SPEC §6.3).
pub const AUTH_SCHEME: &str = "Bearer";
/// A rotated-out key keeps writing this long (writes already in flight; SPEC §7.4).
pub const KEY_GRACE_SECS: u64 = 300;
/// After its grace, a key may still register a successor this long (the rekey window).
pub const REKEY_WINDOW_SECS: u64 = 7 * 24 * 3600;
/// Longest an invite key may be registered for.
pub const MAX_INVITE_TTL_SECS: u64 = 30 * 24 * 3600;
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
/// Live entries an invite mailbox holds: a handful of JoinRequests and their answers (SPEC
/// §7.2, §3.2), not a group's traffic.
pub const MAX_INVITE_ENTRIES: u64 = 64;
/// Largest payload an invite mailbox accepts. A sealed JoinRequest is under 16 KiB.
pub const MAX_INVITE_PAYLOAD: usize = 64 * 1024;
/// A fetch response carries at most this many payload bytes (at least one entry), then
/// sets `more = true`. A batch ([`FetchBatchRequest`]) shares one such budget across all
/// its pages.
pub const MAX_FETCH_BYTES: usize = 4 * 1024 * 1024;
/// Most mailboxes one [`FetchBatchRequest`] may name; more is a 400.
pub const MAX_FETCH_BATCH: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerInfo {
    /// Always "rainshadow".
    pub software: String,
    /// The server's release, e.g. "0.1.0". Absent from servers before 0.1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// [`crate::PROTOCOL_VERSION`].
    pub protocol: String,
    /// Retention for entries, slots and key packages, in seconds.
    pub ttl_secs: u64,
    pub max_payload: u64,
    /// Optional capabilities, such as [`FEATURE_IDS_IN_HEADERS`]. Absent from older
    /// servers; clients ignore entries they don't know.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateNetworkRequest {
    /// From the owner's creation link (SPEC §7.1).
    pub ticket: String,
    /// `kdf::key_hash` of the founder's generation-0 write key.
    pub key_hash: B64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateNetworkResponse {
    pub network: ServerNetId,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RotateKeyRequest {
    /// `kdf::key_hash` of the successor key.
    pub next_hash: B64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyStatus {
    /// May write now.
    pub valid: bool,
    /// Seconds until it stops writing, if it has a successor (0 = already can't).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_in: Option<u64>,
}

/// `POST /v2/n/{net}/key/probe`: does the server know this write key? Unauthenticated and
/// read-only; the body carries `kdf::key_probe(kdf::key_hash(key))`, never the key, so a
/// client can check that an unverified URL is its server (`/server move`, SPEC §6.7)
/// without showing the key to whatever answers there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyProbeRequest {
    /// `kdf::key_probe` of the key's stored hash.
    pub probe: B64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyProbeResponse {
    /// The network has a key with this probe (writing, or in its rekey window).
    pub known: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterInviteRequest {
    /// `kdf::key_hash` of the invite key.
    pub key_hash: B64,
    /// Capped at [`MAX_INVITE_TTL_SECS`].
    pub ttl_secs: u64,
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

/// One mailbox in a [`FetchBatchRequest`]: the same parameters as a single fetch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FetchItem {
    /// The stored (outer or raw) mailbox ID.
    pub id: MailboxId,
    /// Return entries with seq > after. 0 = from the start.
    #[serde(default)]
    pub after: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// `POST /v2/fetch`: read several mailboxes in one request, so a client's poll is one
/// request per server instead of one per mailbox, and the IDs travel in the body rather
/// than in URL paths that proxies log (SPEC §14, L6). At most [`MAX_FETCH_BATCH`] items.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FetchBatchRequest {
    pub mailboxes: Vec<FetchItem>,
}

/// Pages for a **prefix** of the request's mailboxes, in the same order: `pages[i]`
/// answers `mailboxes[i]`. The server stops once the batch's payload budget
/// ([`MAX_FETCH_BYTES`]) is spent, always answering at least the first mailbox; the client
/// fetches the rest in another batch or one by one. An unknown mailbox is an empty page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FetchBatchResponse {
    pub pages: Vec<FetchResponse>,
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

/// ID-free routes (IDs in [`NET_HEADER`] and [`ID_HEADER`]); see the table above.
pub const KEY_PATH: &str = "/v2/n/key";
pub const KEY_PROBE_PATH: &str = "/v2/n/key/probe";
pub const NET_MAILBOX_PATH: &str = "/v2/n/mailbox";
pub const NET_SLOT_PATH: &str = "/v2/n/slot";
pub const NET_KP_PATH: &str = "/v2/n/kp";
pub const NET_KP_CLAIM_PATH: &str = "/v2/n/kp/claim";
pub const NET_INVITE_PATH: &str = "/v2/n/invite";
pub const INVITE_PATH: &str = "/v2/invite";
pub const MAILBOX_PATH: &str = "/v2/mailbox";
pub const SLOT_PATH: &str = "/v2/slot";
pub const KP_COUNT_PATH: &str = "/v2/kp/count";
pub const INFO_PATH: &str = "/v2/info";
pub const NETWORKS_PATH: &str = "/v2/networks";
pub const FETCH_PATH: &str = "/v2/fetch";

/// Every path a current client sends: none carries an ID.
pub const ID_FREE_PATHS: &[&str] = &[
    INFO_PATH,
    NETWORKS_PATH,
    FETCH_PATH,
    KEY_PATH,
    KEY_PROBE_PATH,
    NET_MAILBOX_PATH,
    NET_SLOT_PATH,
    NET_KP_PATH,
    NET_KP_CLAIM_PATH,
    NET_INVITE_PATH,
    INVITE_PATH,
    MAILBOX_PATH,
    SLOT_PATH,
    KP_COUNT_PATH,
];

pub fn info_path() -> String {
    format!("{API_PREFIX}/info")
}
pub fn networks_path() -> String {
    format!("{API_PREFIX}/networks")
}
/// Batched reads; IDs go in the body.
pub fn fetch_batch_path() -> String {
    format!("{API_PREFIX}/fetch")
}

// Legacy path routes (IDs in the path), for servers without [`FEATURE_IDS_IN_HEADERS`].

pub fn key_path(net: &ServerNetId) -> String {
    format!("{API_PREFIX}/n/{}/key", net.to_b64())
}
pub fn key_probe_path(net: &ServerNetId) -> String {
    format!("{API_PREFIX}/n/{}/key/probe", net.to_b64())
}
/// Read path of a stored (outer or raw) mailbox ID.
pub fn mailbox_path(id: &MailboxId) -> String {
    format!("{API_PREFIX}/mailbox/{}", id.to_b64())
}
pub fn slot_path(id: &MailboxId) -> String {
    format!("{API_PREFIX}/slot/{}", id.to_b64())
}
pub fn kp_count_path(id: &MailboxId) -> String {
    format!("{API_PREFIX}/kp/{}/count", id.to_b64())
}
/// Write paths in a network's scope take the inner ID.
pub fn net_mailbox_path(net: &ServerNetId, inner: &MailboxId) -> String {
    format!("{API_PREFIX}/n/{}/mailbox/{}", net.to_b64(), inner.to_b64())
}
pub fn net_slot_path(net: &ServerNetId, inner: &MailboxId) -> String {
    format!("{API_PREFIX}/n/{}/slot/{}", net.to_b64(), inner.to_b64())
}
pub fn net_kp_path(net: &ServerNetId, inner: &MailboxId) -> String {
    format!("{API_PREFIX}/n/{}/kp/{}", net.to_b64(), inner.to_b64())
}
pub fn net_kp_claim_path(net: &ServerNetId, inner: &MailboxId) -> String {
    format!("{API_PREFIX}/n/{}/kp/{}/claim", net.to_b64(), inner.to_b64())
}
pub fn net_invite_path(net: &ServerNetId, mailbox: &MailboxId) -> String {
    format!("{API_PREFIX}/n/{}/invite/{}", net.to_b64(), mailbox.to_b64())
}
pub fn invite_path(mailbox: &MailboxId) -> String {
    format!("{API_PREFIX}/invite/{}", mailbox.to_b64())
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
        assert_eq!(mailbox_path(&id).len(), "/v2/mailbox/".len() + 43);
        let n = ServerNetId([0u8; 16]);
        assert_eq!(net_mailbox_path(&n, &id).len(), "/v2/n//mailbox/".len() + 22 + 43);
    }
}
