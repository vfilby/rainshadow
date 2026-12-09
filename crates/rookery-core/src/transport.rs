//! Server access. The engine talks to servers only through [`Transport`], so tests can
//! swap in [`MemTransport`] (or an in-process `rookery-server`) for [`HttpTransport`].
//!
//! Transports move *sealed* bytes only; sealing/opening happens in the engine with
//! `rookery_proto::seal`.

use async_trait::async_trait;
use rookery_proto::api::ServerInfo;
use rookery_proto::ids::MailboxId;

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
    Appended { seq: u64 },
    /// `commit = true` and the mailbox already holds a commit (seq `commit_seq`).
    /// The caller lost the race: discard its pending commit, fetch + apply the winner, retry.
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

/// HTTP implementation against `rookery-server` (reqwest).
pub struct HttpTransport {
    #[allow(dead_code)]
    base_url: String,
    #[allow(dead_code)]
    write_token: String,
    #[allow(dead_code)]
    http: reqwest::Client,
}

impl HttpTransport {
    /// `base_url` like `http://127.0.0.1:7878` (no trailing slash).
    pub fn new(base_url: &str, write_token: &str) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            write_token: write_token.to_string(),
            http: reqwest::Client::new(),
        }
    }
}

#[async_trait]
impl Transport for HttpTransport {
    async fn info(&self) -> Result<ServerInfo, TransportError> {
        todo!("core builder")
    }
    async fn append(
        &self,
        _mailbox: &MailboxId,
        _sealed: Vec<u8>,
        _commit: bool,
    ) -> Result<AppendOutcome, TransportError> {
        todo!("core builder")
    }
    async fn fetch(
        &self,
        _mailbox: &MailboxId,
        _after: u64,
        _limit: u32,
    ) -> Result<FetchPage, TransportError> {
        todo!("core builder")
    }
    async fn put_slot(&self, _slot: &MailboxId, _sealed: Vec<u8>) -> Result<(), TransportError> {
        todo!("core builder")
    }
    async fn get_slot(&self, _slot: &MailboxId) -> Result<Option<Vec<u8>>, TransportError> {
        todo!("core builder")
    }
    async fn kp_deposit(
        &self,
        _store: &MailboxId,
        _sealed: Vec<Vec<u8>>,
    ) -> Result<u64, TransportError> {
        todo!("core builder")
    }
    async fn kp_claim(&self, _store: &MailboxId) -> Result<Option<Vec<u8>>, TransportError> {
        todo!("core builder")
    }
    async fn kp_count(&self, _store: &MailboxId) -> Result<u64, TransportError> {
        todo!("core builder")
    }
}

/// In-memory transport with the same semantics as the server (seq numbering, one commit
/// per mailbox, slot overwrite, KP claim-deletes). No TTL. For core unit/integration tests:
/// share one `Arc<MemTransport>` between several `Client`s to simulate a server.
#[derive(Default)]
pub struct MemTransport {
    // core builder: fill in (e.g. std::sync::Mutex<HashMap<..>>)
}

impl MemTransport {
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl Transport for MemTransport {
    async fn info(&self) -> Result<ServerInfo, TransportError> {
        todo!("core builder")
    }
    async fn append(
        &self,
        _mailbox: &MailboxId,
        _sealed: Vec<u8>,
        _commit: bool,
    ) -> Result<AppendOutcome, TransportError> {
        todo!("core builder")
    }
    async fn fetch(
        &self,
        _mailbox: &MailboxId,
        _after: u64,
        _limit: u32,
    ) -> Result<FetchPage, TransportError> {
        todo!("core builder")
    }
    async fn put_slot(&self, _slot: &MailboxId, _sealed: Vec<u8>) -> Result<(), TransportError> {
        todo!("core builder")
    }
    async fn get_slot(&self, _slot: &MailboxId) -> Result<Option<Vec<u8>>, TransportError> {
        todo!("core builder")
    }
    async fn kp_deposit(
        &self,
        _store: &MailboxId,
        _sealed: Vec<Vec<u8>>,
    ) -> Result<u64, TransportError> {
        todo!("core builder")
    }
    async fn kp_claim(&self, _store: &MailboxId) -> Result<Option<Vec<u8>>, TransportError> {
        todo!("core builder")
    }
    async fn kp_count(&self, _store: &MailboxId) -> Result<u64, TransportError> {
        todo!("core builder")
    }
}
