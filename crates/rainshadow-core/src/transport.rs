//! Server access. The engine talks to servers only through [`Transport`], so tests can
//! swap in [`MemTransport`] (or an in-process `rainshadow-server`) for [`HttpTransport`].
//!
//! Transports move *sealed* bytes only; sealing/opening happens in the engine with
//! `rainshadow_proto::seal`.

use std::collections::HashMap;
use std::sync::Mutex;

use async_trait::async_trait;
use rainshadow_proto::api::{
    self, AppendRequest, AppendResponse, CommitConflict, FetchResponse, KpCountResponse,
    KpDepositRequest, ServerInfo, SlotBody,
};
use rainshadow_proto::b64::B64;
use rainshadow_proto::ids::MailboxId;

#[derive(Debug, thiserror::Error)]
pub enum TransportError {
    #[error("network error: {0}")]
    Network(String),
    #[error("unauthorized (bad write token)")]
    Unauthorized,
    #[error("payload too large")]
    TooLarge,
    #[error("server error {status}: {message}")]
    Server { status: u16, message: String },
    #[error("protocol error: {0}")]
    Protocol(String),
}

/// Result of [`Transport::append`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppendOutcome {
    /// Stored at `seq`. For commit appends `first_commit_seq` is the mailbox's lowest
    /// commit seq (possibly `seq`): if it is lower, earlier commits exist and the first
    /// *valid* one wins (SPEC §8.4).
    Appended { seq: u64, first_commit_seq: Option<u64> },
    /// `commit = true` and the mailbox is at its commit cap; `commit_seq` is the first.
    CommitConflict { commit_seq: u64 },
}

/// One fetched mailbox entry (payload still sealed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchedEntry {
    pub seq: u64,
    pub sealed: Vec<u8>,
    pub commit: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct FetchPage {
    pub entries: Vec<FetchedEntry>,
    pub more: bool,
}

/// Semantics are exactly SPEC.md §6. One instance per server.
#[async_trait]
pub trait Transport: Send + Sync {
    async fn info(&self) -> Result<ServerInfo, TransportError>;
    async fn append(
        &self,
        mailbox: &MailboxId,
        sealed: Vec<u8>,
        commit: bool,
    ) -> Result<AppendOutcome, TransportError>;
    async fn fetch(
        &self,
        mailbox: &MailboxId,
        after: u64,
        limit: u32,
    ) -> Result<FetchPage, TransportError>;
    async fn put_slot(&self, slot: &MailboxId, sealed: Vec<u8>) -> Result<(), TransportError>;
    async fn get_slot(&self, slot: &MailboxId) -> Result<Option<Vec<u8>>, TransportError>;
    /// Returns the store's count after depositing.
    async fn kp_deposit(
        &self,
        store: &MailboxId,
        sealed: Vec<Vec<u8>>,
    ) -> Result<u64, TransportError>;
    /// Atomically removes and returns one key package, or None if the store is empty.
    async fn kp_claim(&self, store: &MailboxId) -> Result<Option<Vec<u8>>, TransportError>;
    async fn kp_count(&self, store: &MailboxId) -> Result<u64, TransportError>;
}

// ---------------------------------------------------------------------------------------
// HTTP
// ---------------------------------------------------------------------------------------

/// HTTP implementation against `rainshadow-server` (reqwest).
pub struct HttpTransport {
    base_url: String,
    write_token: String,
    http: reqwest::Client,
}

impl HttpTransport {
    /// `base_url` like `http://127.0.0.1:7878` (no trailing slash).
    pub fn new(base_url: &str, write_token: &str) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            write_token: write_token.to_string(),
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(30))
                // Fail fast when the server is down, so the client goes "offline" promptly.
                .connect_timeout(std::time::Duration::from_secs(5))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }

    fn auth(&self) -> String {
        format!("{} {}", api::AUTH_SCHEME, self.write_token)
    }

    async fn error_for(resp: reqwest::Response) -> TransportError {
        let status = resp.status().as_u16();
        match status {
            401 => TransportError::Unauthorized,
            413 => TransportError::TooLarge,
            _ => {
                let message = match resp.json::<api::ErrorBody>().await {
                    Ok(b) => b.error,
                    Err(_) => String::new(),
                };
                TransportError::Server { status, message }
            }
        }
    }
}

fn net_err(e: reqwest::Error) -> TransportError {
    // Hostnames count too: `mini.l.filby.co` may resolve to a LAN address.
    let lan = e
        .url()
        .and_then(|u| u.host_str())
        .is_some_and(|h| is_lan_host(h) || h.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_err());
    TransportError::Network(describe_net_err(&e, lan))
}

/// The full error chain ("error sending request … : client error (Connect): No route to
/// host (os error 65)"), not just reqwest's top-level message, plus a hint for the macOS
/// Local Network permission, which shows up as a refused route to a LAN address.
fn describe_net_err(e: &(dyn std::error::Error + 'static), lan: bool) -> String {
    let mut msg = e.to_string();
    let mut src = e.source();
    while let Some(s) = src {
        let s_msg = s.to_string();
        if !msg.contains(&s_msg) {
            msg.push_str(": ");
            msg.push_str(&s_msg);
        }
        src = s.source();
    }
    let blocked = msg.contains("os error 65") || msg.contains("No route to host");
    if cfg!(target_os = "macos") && lan && blocked {
        msg.push_str(
            " (macOS may be blocking local network access for this app: System Settings → \
             Privacy & Security → Local Network, allow your terminal or rainshadow.app, then \
             restart it)",
        );
    }
    msg
}

/// Private, link-local or `.local` hosts: the ones macOS's Local Network permission guards.
fn is_lan_host(host: &str) -> bool {
    if host.ends_with(".local") {
        return true;
    }
    match host.trim_matches(['[', ']']).parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => ip.is_private() || ip.is_link_local(),
        Ok(std::net::IpAddr::V6(ip)) => (ip.segments()[0] & 0xfe00) == 0xfc00,
        Err(_) => false,
    }
}

#[cfg(test)]
mod net_err_tests {
    use super::*;

    #[derive(Debug)]
    struct E(&'static str, Option<Box<E>>);
    impl std::fmt::Display for E {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(self.0)
        }
    }
    impl std::error::Error for E {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            self.1.as_deref().map(|e| e as _)
        }
    }

    #[test]
    fn chain_is_included_and_lan_hint_added() {
        let e = E(
            "error sending request for url (http://10.0.1.199:7878/v1/info)",
            Some(Box::new(E("client error (Connect)", Some(Box::new(E("No route to host (os error 65)", None)))))),
        );
        let m = describe_net_err(&e, true);
        assert!(m.contains("client error (Connect): No route to host (os error 65)"), "{m}");
        assert_eq!(m.contains("Local Network"), cfg!(target_os = "macos"), "{m}");
        assert!(!describe_net_err(&e, false).contains("Local Network"));
    }

    #[test]
    fn lan_hosts() {
        for h in ["10.0.1.199", "192.168.1.2", "172.16.0.1", "169.254.1.1", "syl.local", "[fd00::1]"] {
            assert!(is_lan_host(h), "{h}");
        }
        for h in ["127.0.0.1", "8.8.8.8", "mini.l.filby.co", "example.com"] {
            assert!(!is_lan_host(h), "{h}");
        }
    }
}

fn proto_err(e: reqwest::Error) -> TransportError {
    TransportError::Protocol(e.to_string())
}

#[async_trait]
impl Transport for HttpTransport {
    async fn info(&self) -> Result<ServerInfo, TransportError> {
        let resp = self
            .http
            .get(self.url(&api::info_path()))
            .send()
            .await
            .map_err(net_err)?;
        if !resp.status().is_success() {
            return Err(Self::error_for(resp).await);
        }
        let info: ServerInfo = resp.json().await.map_err(proto_err)?;
        if info.software != "rainshadow" {
            return Err(TransportError::Protocol(format!(
                "not a rainshadow server ({})",
                info.software
            )));
        }
        Ok(info)
    }

    async fn append(
        &self,
        mailbox: &MailboxId,
        sealed: Vec<u8>,
        commit: bool,
    ) -> Result<AppendOutcome, TransportError> {
        let resp = self
            .http
            .post(self.url(&api::mailbox_path(mailbox)))
            .header("Authorization", self.auth())
            .json(&AppendRequest {
                payload: B64(sealed),
                commit,
            })
            .send()
            .await
            .map_err(net_err)?;
        match resp.status().as_u16() {
            200 | 201 => {
                let r: AppendResponse = resp.json().await.map_err(proto_err)?;
                Ok(AppendOutcome::Appended {
                    seq: r.seq,
                    first_commit_seq: r.first_commit_seq,
                })
            }
            409 => {
                let c: CommitConflict = resp.json().await.map_err(proto_err)?;
                Ok(AppendOutcome::CommitConflict {
                    commit_seq: c.commit_seq,
                })
            }
            _ => Err(Self::error_for(resp).await),
        }
    }

    async fn fetch(
        &self,
        mailbox: &MailboxId,
        after: u64,
        limit: u32,
    ) -> Result<FetchPage, TransportError> {
        let resp = self
            .http
            .get(self.url(&api::mailbox_path(mailbox)))
            .query(&[("after", after.to_string()), ("limit", limit.to_string())])
            .send()
            .await
            .map_err(net_err)?;
        if !resp.status().is_success() {
            return Err(Self::error_for(resp).await);
        }
        let r: FetchResponse = resp.json().await.map_err(proto_err)?;
        Ok(FetchPage {
            entries: r
                .entries
                .into_iter()
                .map(|e| FetchedEntry {
                    seq: e.seq,
                    sealed: e.payload.0,
                    commit: e.commit,
                })
                .collect(),
            more: r.more,
        })
    }

    async fn put_slot(&self, slot: &MailboxId, sealed: Vec<u8>) -> Result<(), TransportError> {
        let resp = self
            .http
            .put(self.url(&api::slot_path(slot)))
            .header("Authorization", self.auth())
            .json(&SlotBody {
                payload: B64(sealed),
            })
            .send()
            .await
            .map_err(net_err)?;
        if !resp.status().is_success() {
            return Err(Self::error_for(resp).await);
        }
        Ok(())
    }

    async fn get_slot(&self, slot: &MailboxId) -> Result<Option<Vec<u8>>, TransportError> {
        let resp = self
            .http
            .get(self.url(&api::slot_path(slot)))
            .send()
            .await
            .map_err(net_err)?;
        if resp.status().as_u16() == 404 {
            return Ok(None);
        }
        if !resp.status().is_success() {
            return Err(Self::error_for(resp).await);
        }
        let b: SlotBody = resp.json().await.map_err(proto_err)?;
        Ok(Some(b.payload.0))
    }

    async fn kp_deposit(
        &self,
        store: &MailboxId,
        sealed: Vec<Vec<u8>>,
    ) -> Result<u64, TransportError> {
        let resp = self
            .http
            .post(self.url(&api::kp_path(store)))
            .header("Authorization", self.auth())
            .json(&KpDepositRequest {
                payloads: sealed.into_iter().map(B64).collect(),
            })
            .send()
            .await
            .map_err(net_err)?;
        if !resp.status().is_success() {
            return Err(Self::error_for(resp).await);
        }
        let r: KpCountResponse = resp.json().await.map_err(proto_err)?;
        Ok(r.count)
    }

    async fn kp_claim(&self, store: &MailboxId) -> Result<Option<Vec<u8>>, TransportError> {
        let resp = self
            .http
            .post(self.url(&api::kp_claim_path(store)))
            .header("Authorization", self.auth())
            .send()
            .await
            .map_err(net_err)?;
        if resp.status().as_u16() == 404 {
            return Ok(None);
        }
        if !resp.status().is_success() {
            return Err(Self::error_for(resp).await);
        }
        let b: SlotBody = resp.json().await.map_err(proto_err)?;
        Ok(Some(b.payload.0))
    }

    async fn kp_count(&self, store: &MailboxId) -> Result<u64, TransportError> {
        let resp = self
            .http
            .get(self.url(&api::kp_count_path(store)))
            .send()
            .await
            .map_err(net_err)?;
        if !resp.status().is_success() {
            return Err(Self::error_for(resp).await);
        }
        let r: KpCountResponse = resp.json().await.map_err(proto_err)?;
        Ok(r.count)
    }
}

// ---------------------------------------------------------------------------------------
// In-memory
// ---------------------------------------------------------------------------------------

#[derive(Default)]
struct MemLog {
    next_seq: u64,
    entries: Vec<FetchedEntry>,
}

#[derive(Default)]
struct MemState {
    logs: HashMap<MailboxId, MemLog>,
    slots: HashMap<MailboxId, Vec<u8>>,
    kps: HashMap<MailboxId, Vec<Vec<u8>>>,
}

/// In-memory transport with the same semantics as the server (seq numbering, commit and
/// entry caps per mailbox, byte-capped fetches, slot overwrite, KP claim-deletes). No TTL.
/// For core unit/integration tests:
/// share one `Arc<MemTransport>` between several `Client`s to simulate a server.
#[derive(Default)]
pub struct MemTransport {
    state: Mutex<MemState>,
    /// Test fault injection: while set, every call fails with a network error.
    offline: std::sync::atomic::AtomicBool,
}

impl MemTransport {
    pub fn new() -> Self {
        Self::default()
    }

    /// Every byte string currently stored (mailbox entries, slots, key packages), plus all
    /// object IDs. For metadata-leak tests: this is everything a server operator could see.
    pub fn dump_all(&self) -> Vec<Vec<u8>> {
        let s = self.state.lock().unwrap();
        let mut out = Vec::new();
        for (id, log) in &s.logs {
            out.push(id.0.to_vec());
            out.extend(log.entries.iter().map(|e| e.sealed.clone()));
        }
        for (id, v) in &s.slots {
            out.push(id.0.to_vec());
            out.push(v.clone());
        }
        for (id, v) in &s.kps {
            out.push(id.0.to_vec());
            out.extend(v.iter().cloned());
        }
        out
    }

    /// Simulate the server going down (`true`) or coming back (`false`).
    pub fn set_offline(&self, offline: bool) {
        self.offline.store(offline, std::sync::atomic::Ordering::SeqCst);
    }

    fn check_up(&self) -> Result<(), TransportError> {
        if self.offline.load(std::sync::atomic::Ordering::SeqCst) {
            Err(TransportError::Network(
                "tcp connect error: Connection refused (os error 61) [MemTransport offline]".into(),
            ))
        } else {
            Ok(())
        }
    }

    /// Number of distinct (mailbox, slot, kp store) objects.
    pub fn object_count(&self) -> usize {
        let s = self.state.lock().unwrap();
        s.logs.len() + s.slots.len() + s.kps.len()
    }
}

fn check_len(sealed: &[u8]) -> Result<(), TransportError> {
    if sealed.len() > api::MAX_PAYLOAD {
        Err(TransportError::TooLarge)
    } else {
        Ok(())
    }
}

#[async_trait]
impl Transport for MemTransport {
    async fn info(&self) -> Result<ServerInfo, TransportError> {
        tokio::task::yield_now().await;
        self.check_up()?;
        Ok(ServerInfo {
            software: "rainshadow".into(),
            protocol: rainshadow_proto::PROTOCOL_VERSION.into(),
            ttl_secs: 14 * 24 * 3600,
            max_payload: api::MAX_PAYLOAD as u64,
        })
    }

    async fn append(
        &self,
        mailbox: &MailboxId,
        sealed: Vec<u8>,
        commit: bool,
    ) -> Result<AppendOutcome, TransportError> {
        tokio::task::yield_now().await;
        self.check_up()?;
        check_len(&sealed)?;
        let mut s = self.state.lock().unwrap();
        let log = s.logs.entry(*mailbox).or_default();
        if log.entries.len() as u64 >= api::MAX_ENTRIES_PER_MAILBOX {
            return Err(TransportError::Server {
                status: 507,
                message: "mailbox_full".into(),
            });
        }
        let first = log.entries.iter().find(|e| e.commit).map(|e| e.seq);
        if commit && log.entries.iter().filter(|e| e.commit).count() as u64 >= api::MAX_COMMITS_PER_MAILBOX {
            return Ok(AppendOutcome::CommitConflict {
                commit_seq: first.unwrap_or(0),
            });
        }
        log.next_seq += 1;
        let seq = log.next_seq;
        log.entries.push(FetchedEntry {
            seq,
            sealed,
            commit,
        });
        Ok(AppendOutcome::Appended {
            seq,
            first_commit_seq: commit.then(|| first.unwrap_or(seq)),
        })
    }

    async fn fetch(
        &self,
        mailbox: &MailboxId,
        after: u64,
        limit: u32,
    ) -> Result<FetchPage, TransportError> {
        tokio::task::yield_now().await;
        self.check_up()?;
        let limit = limit.clamp(1, api::MAX_FETCH_LIMIT) as usize;
        let s = self.state.lock().unwrap();
        let Some(log) = s.logs.get(mailbox) else {
            return Ok(FetchPage::default());
        };
        let rest: Vec<&FetchedEntry> = log.entries.iter().filter(|e| e.seq > after).collect();
        let mut entries = Vec::new();
        let mut bytes = 0usize;
        for e in rest.iter().take(limit) {
            if !entries.is_empty() && bytes + e.sealed.len() > api::MAX_FETCH_BYTES {
                break;
            }
            bytes += e.sealed.len();
            entries.push((*e).clone());
        }
        Ok(FetchPage {
            more: rest.len() > entries.len(),
            entries,
        })
    }

    async fn put_slot(&self, slot: &MailboxId, sealed: Vec<u8>) -> Result<(), TransportError> {
        tokio::task::yield_now().await;
        self.check_up()?;
        check_len(&sealed)?;
        self.state.lock().unwrap().slots.insert(*slot, sealed);
        Ok(())
    }

    async fn get_slot(&self, slot: &MailboxId) -> Result<Option<Vec<u8>>, TransportError> {
        tokio::task::yield_now().await;
        self.check_up()?;
        Ok(self.state.lock().unwrap().slots.get(slot).cloned())
    }

    async fn kp_deposit(
        &self,
        store: &MailboxId,
        sealed: Vec<Vec<u8>>,
    ) -> Result<u64, TransportError> {
        tokio::task::yield_now().await;
        self.check_up()?;
        if sealed.len() > api::MAX_KP_PER_DEPOSIT {
            return Err(TransportError::Server {
                status: 400,
                message: "too many key packages".into(),
            });
        }
        for p in &sealed {
            check_len(p)?;
        }
        let mut s = self.state.lock().unwrap();
        let v = s.kps.entry(*store).or_default();
        v.extend(sealed);
        Ok(v.len() as u64)
    }

    async fn kp_claim(&self, store: &MailboxId) -> Result<Option<Vec<u8>>, TransportError> {
        tokio::task::yield_now().await;
        self.check_up()?;
        let mut s = self.state.lock().unwrap();
        Ok(s.kps.get_mut(store).and_then(|v| {
            if v.is_empty() {
                None
            } else {
                Some(v.remove(0))
            }
        }))
    }

    async fn kp_count(&self, store: &MailboxId) -> Result<u64, TransportError> {
        tokio::task::yield_now().await;
        self.check_up()?;
        let s = self.state.lock().unwrap();
        Ok(s.kps.get(store).map(|v| v.len() as u64).unwrap_or(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn mem_semantics() {
        let t = MemTransport::new();
        let m = MailboxId([1; 32]);
        assert_eq!(
            t.append(&m, vec![1], false).await.unwrap(),
            AppendOutcome::Appended { seq: 1, first_commit_seq: None }
        );
        assert_eq!(
            t.append(&m, vec![2], true).await.unwrap(),
            AppendOutcome::Appended { seq: 2, first_commit_seq: Some(2) }
        );
        assert_eq!(
            t.append(&m, vec![3], true).await.unwrap(),
            AppendOutcome::Appended { seq: 3, first_commit_seq: Some(2) }
        );
        assert_eq!(
            t.append(&m, vec![4], false).await.unwrap(),
            AppendOutcome::Appended { seq: 4, first_commit_seq: None }
        );
        for i in 2..api::MAX_COMMITS_PER_MAILBOX {
            t.append(&m, vec![i as u8], true).await.unwrap();
        }
        assert_eq!(
            t.append(&m, vec![9], true).await.unwrap(),
            AppendOutcome::CommitConflict { commit_seq: 2 }
        );
        let p = t.fetch(&m, 1, 1).await.unwrap();
        assert_eq!(p.entries.len(), 1);
        assert_eq!(p.entries[0].seq, 2);
        assert!(p.more);
        assert!(t.fetch(&MailboxId([9; 32]), 0, 10).await.unwrap().entries.is_empty());

        assert_eq!(t.get_slot(&m).await.unwrap(), None);
        t.put_slot(&m, vec![5]).await.unwrap();
        t.put_slot(&m, vec![6]).await.unwrap();
        assert_eq!(t.get_slot(&m).await.unwrap(), Some(vec![6]));

        assert_eq!(t.kp_deposit(&m, vec![vec![7], vec![8]]).await.unwrap(), 2);
        assert_eq!(t.kp_claim(&m).await.unwrap(), Some(vec![7]));
        assert_eq!(t.kp_count(&m).await.unwrap(), 1);
        assert_eq!(t.kp_claim(&m).await.unwrap(), Some(vec![8]));
        assert_eq!(t.kp_claim(&m).await.unwrap(), None);
    }
}
