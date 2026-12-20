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
//! | POST   | `/v2/n/kp`         | net, id     | network key + owner signature | [`KpDepositRequest`] → 200 [`KpCountResponse`] / 403 bad_signature |
//! | POST   | `/v2/n/kp/claim`   | net, id     | network key + claim token | [`KpClaimRequest`] → 200 [`SlotBody`] (one-time KeyPackage removed; the last resort stays) / 404 / 403 bad_claim_token |
//! | POST   | `/v2/n/kp/count`   | net, id     | network key + owner signature | [`KpCountRequest`] → 200 [`KpCountResponse`] / 403 bad_signature |
//! | PUT    | `/v2/n/invite`     | net, id     | network key | [`RegisterInviteRequest`] → 204                  |
//! | POST   | `/v2/invite`       | id          | invite key  | [`AppendRequest`] (no commits) → 200 [`AppendResponse`] |
//! | DELETE | `/v2/invite`       | id          | invite key  | → 204                                            |
//! | POST   | `/v2/fetch`        |             | –           | [`FetchBatchRequest`] → 200 [`FetchBatchResponse`] (pages for a prefix of the request) |
//! | GET    | `/v2/mailbox?after=&limit=` | id | –         | → 200 [`FetchResponse`] (unknown mailbox = empty) |
//! | GET    | `/v2/slot`         | id          | –           | → 200 [`SlotBody`] / 404                         |
//! | POST   | `/v2/n/hook`       | net         | network key | [`crate::hook::HookCreateRequest`] → 200 [`crate::hook::HookCreateResponse`] / 403 bad_signature / 409 hook_exists |
//! | PUT    | `/v2/n/hook`       | net         | network key | [`crate::hook::PointerRequest`] → 204 / 403 bad_signature, chain_fork / 409 stale_pointer (SPEC §8.12) |
//! | POST   | `/v2/n/hook/delete` | net        | network key | [`crate::hook::HookDeleteRequest`] → 204 / 403 bad_signature |
//! | PUT    | `/v2/n/hook/wake`  | net         | network key | [`crate::hook::HookWakeRequest`] → 204 / 403 bad_signature (the devices to wake for the hook's entries, SPEC §8.9) |
//! | GET    | `/v2/hook/pointer` | hook        | hook token  | → 200 [`crate::hook::PointerView`] |
//! | POST   | `/v2/hook`         | hook        | hook token  | [`crate::hook::HookSubmitRequest`] → 200 [`crate::hook::HookSubmitResponse`] / 409 stale_key / 429 too_many / 507 mailbox_full |
//!
//! `hook` = the 16-byte hook ID in [`HOOK_HEADER`]. Servers with the hook routes list
//! [`FEATURE_HOOKS`] in [`ServerInfo::features`].
//!
//! Older releases also had routes with the IDs as path segments (`/v2/mailbox/{id}` and so
//! on). Servers no longer answer them, and clients refuse a server without
//! [`FEATURE_IDS_IN_HEADERS`].
//!
//! Errors other than 409 use [`ErrorBody`] with status 400 (bad or missing id/network,
//! bad body), 401 (missing, bad, expired or foreign key), 403 (bad ticket, an epoch
//! mailbox append without a valid [`EpochSignature`], a KeyPackage deposit or count without
//! the owner's signature, or a claim without the claim token), 413 (payload > [`MAX_PAYLOAD`]),
//! 507 (mailbox holds [`MAX_ENTRIES_PER_MAILBOX`] live entries).

use serde::{Deserialize, Serialize};

use crate::b64::B64;
use crate::ids::{MailboxId, ServerNetId};

pub const API_PREFIX: &str = "/v2";
/// Header carrying the network ID ([`ServerNetId`], base64url) on `/v2/n/…` routes.
pub const NET_HEADER: &str = "x-rainshadow-net";
/// Header carrying the object ID ([`MailboxId`], base64url): inner on `/v2/n/…` writes,
/// stored on reads, raw on `/v2/invite`.
pub const ID_HEADER: &str = "x-rainshadow-id";
/// Header carrying a hook ID (16 bytes, base64url) on the token-authenticated hook routes
/// (SPEC §8.12), so the token is checked before any body is read.
pub const HOOK_HEADER: &str = "x-rainshadow-hook";
/// [`ServerInfo::features`] entry: the server answers the ID-free routes, with IDs in
/// [`NET_HEADER`] and [`ID_HEADER`] (SPEC §6.2). Clients refuse a server that doesn't
/// list it.
pub const FEATURE_IDS_IN_HEADERS: &str = "ids-in-headers";
/// [`ServerInfo::features`] entry: the server has the webhook routes (`crate::hook`,
/// SPEC §8.12). A client offers `/hook add` only on servers that list it.
pub const FEATURE_HOOKS: &str = "hooks";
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
/// One-time KeyPackages a store hands out per hour (SPEC §6.2); past that, claims get its
/// last-resort KeyPackage. Bounds how much work a member who keeps emptying a store makes
/// its owner do.
pub const KP_CLAIMS_PER_HOUR: u64 = 32;
/// Max entries signed with the join key ([`Signer::Join`]: external commits) one epoch
/// mailbox accepts (SPEC §6.2). Every network member can read an open channel's join key,
/// so this bounds how much junk one of them can make the channel's members validate per
/// epoch. Member-signed entries have no cap of their own.
pub const MAX_JOINS_PER_MAILBOX: u64 = 16;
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
    /// Retired: releases before signed epoch mailboxes set this on MLS commits. Servers
    /// refuse `true` (400 `commit_flag_retired`), so an older client can't post an unsigned
    /// commit that it would then merge on its own.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub commit: bool,
    /// Required for an epoch mailbox, absent for every other append log (SPEC §6.2): the
    /// mailbox's two public keys and a signature over the append by one of them. The
    /// inner ID in [`ID_HEADER`] must be `epoch::mailbox_id` of the two keys.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed: Option<EpochSignature>,
}

/// Which epoch key signed an append (`crate::epoch`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Signer {
    /// The member key: anything a member of the epoch posts.
    Member,
    /// The join key: an external commit to an open channel. At most
    /// [`MAX_JOINS_PER_MAILBOX`] per mailbox.
    Join,
}

/// An append's proof that its writer holds one of the epoch mailbox's keys.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpochSignature {
    /// Ed25519 public member key (32 bytes).
    pub member: B64,
    /// Ed25519 public join key (32 bytes).
    pub join: B64,
    pub by: Signer,
    /// Ed25519 signature (64 bytes) over `epoch::APPEND_DOMAIN || inner ID || payload` by
    /// the key `by` names.
    pub sig: B64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppendResponse {
    /// Per-mailbox sequence number assigned to this entry (starts at 1). A signed append
    /// whose payload is already in the mailbox isn't stored again: the answer is the seq
    /// it has.
    pub seq: u64,
}

/// 409 body: the epoch mailbox already holds [`MAX_JOINS_PER_MAILBOX`] entries signed
/// with its join key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitConflict {
    /// Always "commit_conflict".
    pub error: String,
    /// Seq of the mailbox's first join-signed entry.
    pub commit_seq: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FetchQuery {
    /// Return entries with seq > after. 0 = from the start.
    #[serde(default)]
    pub after: u64,
    pub limit: Option<u32>,
}

/// One entry of an append log. Nothing says what it is: the server doesn't flag commits
/// (SPEC §14, L7); a reader that holds the seal key finds out by opening it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub seq: u64,
    pub payload: B64,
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

/// The owner of a KeyPackage store and its signature (`crate::kpstore`): the store's inner
/// ID must be `kpstore::store_id(key, tag)`, and `sig` an Ed25519 signature by `key`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KpOwner {
    /// The device's Ed25519 signature key (32 bytes).
    pub key: B64,
    /// 32 bytes, from the network secret.
    pub tag: B64,
    /// 64 bytes.
    pub sig: B64,
}

/// `POST /v2/n/kp`: one-time KeyPackages and, optionally, a last-resort one that replaces
/// the store's (at least one of the two).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KpDepositRequest {
    pub payloads: Vec<B64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_resort: Option<B64>,
    /// `kpstore::claim_hash` of the claim token claims must show (replaces the stored one).
    pub claim_hash: B64,
    /// Signs `kpstore::deposit_message`.
    pub owner: KpOwner,
}

/// `POST /v2/n/kp/count`: only the owner reads the count.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KpCountRequest {
    /// Signs `kpstore::count_message`.
    pub owner: KpOwner,
}

/// `POST /v2/n/kp/claim`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KpClaimRequest {
    /// The store's claim token (`kdf::kp_claim_token`). Stores from before owner-bound ones
    /// have none and take claims without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<B64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KpCountResponse {
    /// Live one-time KeyPackages.
    pub count: u64,
    /// The store holds a last-resort KeyPackage.
    #[serde(default)]
    pub last_resort: bool,
    /// It has been handed out since it was deposited.
    #[serde(default)]
    pub last_resort_used: bool,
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
pub const NET_KP_COUNT_PATH: &str = "/v2/n/kp/count";
pub const NET_INVITE_PATH: &str = "/v2/n/invite";
pub const INVITE_PATH: &str = "/v2/invite";
pub const MAILBOX_PATH: &str = "/v2/mailbox";
pub const SLOT_PATH: &str = "/v2/slot";
pub const INFO_PATH: &str = "/v2/info";
pub const NETWORKS_PATH: &str = "/v2/networks";
pub const FETCH_PATH: &str = "/v2/fetch";
/// Webhooks (SPEC §8.12): a network member makes (POST) or re-points (PUT) a hook.
pub const NET_HOOK_PATH: &str = "/v2/n/hook";
/// A network member deletes a hook (a POST: DELETE bodies don't travel well).
pub const NET_HOOK_DELETE_PATH: &str = "/v2/n/hook/delete";
/// A network member registers the devices to wake for a hook's entries.
pub const NET_HOOK_WAKE_PATH: &str = "/v2/n/hook/wake";
/// A sealer reads where a hook delivers (hook token).
pub const HOOK_POINTER_PATH: &str = "/v2/hook/pointer";
/// A sealer submits a sealed entry (hook token).
pub const HOOK_PATH: &str = "/v2/hook";

/// Every path a current client sends: none carries an ID.
pub const ID_FREE_PATHS: &[&str] = &[
    INFO_PATH,
    NETWORKS_PATH,
    FETCH_PATH,
    NET_HOOK_PATH,
    NET_HOOK_DELETE_PATH,
    NET_HOOK_WAKE_PATH,
    HOOK_POINTER_PATH,
    HOOK_PATH,
    KEY_PATH,
    KEY_PROBE_PATH,
    NET_MAILBOX_PATH,
    NET_SLOT_PATH,
    NET_KP_PATH,
    NET_KP_CLAIM_PATH,
    NET_KP_COUNT_PATH,
    NET_INVITE_PATH,
    INVITE_PATH,
    MAILBOX_PATH,
    SLOT_PATH,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_uses_base64() {
        let r = AppendRequest {
            payload: B64(vec![0xff, 0x00]),
            commit: false,
            signed: None,
        };
        let j = serde_json::to_string(&r).unwrap();
        assert_eq!(j, r#"{"payload":"_wA"}"#);
        assert_eq!(serde_json::from_str::<AppendRequest>(&j).unwrap(), r);
        // What an older client sends on a commit still parses, so the server can refuse it.
        let d: AppendRequest = serde_json::from_str(r#"{"payload":"","commit":true}"#).unwrap();
        assert!(d.commit);
        let s = AppendRequest {
            signed: Some(EpochSignature {
                member: B64(vec![1]),
                join: B64(vec![2]),
                by: Signer::Join,
                sig: B64(vec![3]),
            }),
            ..r
        };
        let j = serde_json::to_string(&s).unwrap();
        assert_eq!(j, r#"{"payload":"_wA","signed":{"member":"AQ","join":"Ag","by":"join","sig":"Aw"}}"#);
    }
}
