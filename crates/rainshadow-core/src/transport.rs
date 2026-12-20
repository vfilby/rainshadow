//! Server access. The engine talks to servers only through [`Transport`], so tests can
//! swap in [`MemTransport`] (or an in-process `rainshadow-server`) for [`HttpTransport`].
//!
//! [`Transport`] is the raw server API (SPEC §6.2): writes carry their authorization, reads
//! take stored IDs. The engine mostly uses a [`Link`], which binds a transport to one
//! network's scope (or an invite mailbox) and takes **inner** IDs everywhere, computing the
//! stored ID (`kdf::scoped_id`) for reads itself.
//!
//! Transports move *sealed* bytes only; sealing/opening happens in the engine with
//! `rainshadow_proto::seal`.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use rainshadow_proto::api::{
    self, AppendRequest, AppendResponse, CommitConflict, CreateNetworkRequest,
    CreateNetworkResponse,
    EpochSignature,
    FetchBatchRequest,
    FetchBatchResponse,
    FetchItem,
    FetchResponse,
    KeyProbeRequest,
    KeyProbeResponse,
    KeyStatus,
    KpClaimRequest,
    KpCountRequest,
    KpCountResponse,
    KpDepositRequest,
    MAX_FETCH_BATCH,
    RegisterInviteRequest,
    RotateKeyRequest,
    ServerInfo,
    SlotBody,
};
use rainshadow_proto::b64::B64;
use rainshadow_proto::hook::{
    HookCreateRequest, HookCreateResponse, HookDeleteRequest, HookId, HookSigner, HookSubmitRequest, HookSubmitResponse,
    HookWakeReg, HookWakeRequest, PointerRequest, PointerVerdict, PointerView,
};
use rainshadow_proto::ids::{MailboxId, Secret32, ServerNetId};
use rainshadow_proto::epoch::EpochWriter;
use rainshadow_proto::kdf;

#[derive(Clone, Debug, thiserror::Error)]
pub enum TransportError {
    #[error("network error: {0}")]
    Network(String),
    #[error("unauthorized (the server refused this network's write key)")]
    Unauthorized,
    #[error("the server refused the creation ticket (unknown, already used or expired)")]
    BadTicket,
    #[error("the network has no write key yet (still joining)")]
    NoKey,
    #[error("payload too large")]
    TooLarge,
    #[error("server error {status}: {message}")]
    Server { status: u16, message: String },
    #[error("protocol error: {0}")]
    Protocol(String),
    /// The server URL is plain HTTP to another machine (SPEC §6.6). Display-ready.
    #[error("{0}")]
    Insecure(String),
    /// The server answered 404 to an endpoint this client knows: it runs an older release
    /// that predates it (the API version matched, so this isn't an unknown object).
    #[error("the server runs an older release without this endpoint")]
    Unsupported,
}

/// Result of [`Transport::append`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppendOutcome {
    /// Stored at `seq` (or, for a signed payload the mailbox already holds, found there).
    /// Earlier entries may hold a commit: the first *valid* one wins (SPEC §8.4).
    Appended { seq: u64 },
    /// A join-signed append, and the epoch mailbox is at its cap for those
    /// ([`api::MAX_JOINS_PER_MAILBOX`]); `commit_seq` is the first.
    CommitConflict { commit_seq: u64 },
}

/// Result of [`Transport::hook_repoint`] (SPEC §8.12).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HookRepointOutcome {
    Ok,
    /// The server holds a pointer with this counter or a higher one.
    Stale,
    /// The chain doesn't extend the server's.
    Fork,
}

/// Result of [`Transport::hook_submit`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HookSubmitOutcome {
    Appended { seq: u64 },
    /// Sealed to a key the pointer has moved past: refetch the pointer and reseal.
    StaleKey,
}

/// One fetched mailbox entry (payload still sealed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchedEntry {
    pub seq: u64,
    pub sealed: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct FetchPage {
    pub entries: Vec<FetchedEntry>,
    pub more: bool,
}

/// Who is writing (SPEC §6.3).
#[derive(Clone, Debug)]
pub enum WriteAuth {
    /// A network member, in the network's scope: the ID is the inner one.
    Network { net: ServerNetId, key: Secret32 },
    /// An invite key, on the invite mailbox it was registered for: the ID is the raw one.
    Invite { key: Secret32 },
}

/// The server API, exactly SPEC.md §6. One instance per server.
#[async_trait]
pub trait Transport: Send + Sync {
    async fn info(&self) -> Result<ServerInfo, TransportError>;
    /// Redeem a creation ticket; registers `key_hash` as the network's first key.
    async fn create_network(&self, ticket: &str, key_hash: [u8; 32]) -> Result<ServerNetId, TransportError>;
    async fn key_status(&self, net: &ServerNetId, key: &Secret32) -> Result<KeyStatus, TransportError>;
    /// Does the server know the key with this probe (`kdf::key_probe(kdf::key_hash(key))`)?
    /// Unauthenticated: the key itself never leaves the client (SPEC §6.7). `Ok(false)` for
    /// an unknown key or network, [`TransportError::Unsupported`] from a server that predates
    /// the endpoint.
    async fn key_probe(&self, net: &ServerNetId, probe: [u8; 32]) -> Result<bool, TransportError>;
    /// Register `next_hash` as a successor of `key` (SPEC §7.4).
    async fn rotate_key(&self, net: &ServerNetId, key: &Secret32, next_hash: [u8; 32]) -> Result<(), TransportError>;
    /// Let the invite key with hash `invite_hash` append to the raw mailbox `mailbox`.
    async fn register_invite(
        &self,
        net: &ServerNetId,
        key: &Secret32,
        mailbox: &MailboxId,
        invite_hash: [u8; 32],
        ttl_secs: u64,
    ) -> Result<(), TransportError>;
    async fn revoke_invite(&self, mailbox: &MailboxId, invite_key: &Secret32) -> Result<(), TransportError>;
    /// `id` is inner for [`WriteAuth::Network`], raw for [`WriteAuth::Invite`]. `signed` is
    /// required for an epoch mailbox and absent everywhere else (SPEC §6.2).
    async fn append(
        &self,
        auth: &WriteAuth,
        id: &MailboxId,
        sealed: Vec<u8>,
        signed: Option<EpochSignature>,
    ) -> Result<AppendOutcome, TransportError>;
    /// Reads take the stored ID.
    async fn fetch(&self, stored: &MailboxId, after: u64, limit: u32) -> Result<FetchPage, TransportError>;
    /// Read several mailboxes (stored IDs with cursors) in one request where the server
    /// has `POST /v2/fetch`. Returns pages for a **prefix** of `items`, in order, and at
    /// least one page for a non-empty `items`; the caller fetches the rest. The default
    /// fetches one by one.
    async fn fetch_batch(&self, items: &[(MailboxId, u64)], limit: u32) -> Result<Vec<FetchPage>, TransportError> {
        let mut pages = Vec::with_capacity(items.len());
        for (id, after) in items {
            pages.push(self.fetch(id, *after, limit).await?);
        }
        Ok(pages)
    }
    async fn put_slot(&self, net: &ServerNetId, key: &Secret32, inner: &MailboxId, sealed: Vec<u8>) -> Result<(), TransportError>;
    async fn get_slot(&self, stored: &MailboxId) -> Result<Option<Vec<u8>>, TransportError>;
    /// A deposit signed by the store's owner (`kpstore`, SPEC §6.2). Returns the store's
    /// status after it.
    async fn kp_deposit(
        &self,
        net: &ServerNetId,
        key: &Secret32,
        inner: &MailboxId,
        req: KpDepositRequest,
    ) -> Result<KpCountResponse, TransportError>;
    /// Atomically removes and returns one one-time KeyPackage (or returns the last resort,
    /// which stays), or None if the store has neither. `token`: the store's claim token
    /// (none for a store from before owner-bound ones).
    async fn kp_claim(
        &self,
        net: &ServerNetId,
        key: &Secret32,
        inner: &MailboxId,
        token: Option<&Secret32>,
    ) -> Result<Option<Vec<u8>>, TransportError>;
    /// The store's status, for its owner (the request is signed).
    async fn kp_count(
        &self,
        net: &ServerNetId,
        key: &Secret32,
        inner: &MailboxId,
        req: KpCountRequest,
    ) -> Result<KpCountResponse, TransportError>;

    // ----- webhooks (SPEC §8.12); servers without them answer `Unsupported` -----

    /// `POST /v2/n/hook`: make a hook with its first pointer.
    async fn hook_create(
        &self,
        net: &ServerNetId,
        key: &Secret32,
        req: HookCreateRequest,
    ) -> Result<HookCreateResponse, TransportError> {
        let _ = (net, key, req);
        Err(TransportError::Unsupported)
    }
    /// `PUT /v2/n/hook`: move a hook to the current epoch.
    async fn hook_repoint(
        &self,
        net: &ServerNetId,
        key: &Secret32,
        req: PointerRequest,
    ) -> Result<HookRepointOutcome, TransportError> {
        let _ = (net, key, req);
        Err(TransportError::Unsupported)
    }
    /// `POST /v2/n/hook/delete`.
    async fn hook_delete(&self, net: &ServerNetId, key: &Secret32, req: HookDeleteRequest) -> Result<(), TransportError> {
        let _ = (net, key, req);
        Err(TransportError::Unsupported)
    }
    /// `PUT /v2/n/hook/wake`: the devices to wake for the hook's entries (SPEC §8.9).
    async fn hook_wake(&self, net: &ServerNetId, key: &Secret32, req: HookWakeRequest) -> Result<(), TransportError> {
        let _ = (net, key, req);
        Err(TransportError::Unsupported)
    }
    /// `GET /v2/hook/pointer` with the hook token: where the hook delivers.
    async fn hook_pointer(&self, token: &Secret32, hook_id: HookId) -> Result<PointerView, TransportError> {
        let _ = (token, hook_id);
        Err(TransportError::Unsupported)
    }
    /// `POST /v2/hook` with the hook token: a sealed entry.
    async fn hook_submit(&self, token: &Secret32, hook_id: HookId, sealed: Vec<u8>) -> Result<HookSubmitOutcome, TransportError> {
        let _ = (token, hook_id, sealed);
        Err(TransportError::Unsupported)
    }
}

// ---------------------------------------------------------------------------------------
// Link: a transport bound to a scope, with inner IDs
// ---------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub(crate) enum Scope {
    /// Reads only, by raw ID (a joiner's invite mailbox).
    Raw,
    /// A network's scope. `key` is `None` for a joiner still waiting for the snapshot.
    Net { net: ServerNetId, key: Option<Secret32> },
    /// An invite mailbox, writable with its invite key.
    Invite { key: Secret32 },
}

/// What the engine uses for I/O: the same operations as [`Transport`], all with inner IDs.
#[derive(Clone)]
pub(crate) struct Link {
    pub t: Arc<dyn Transport>,
    pub scope: Scope,
}

impl Link {
    /// Where the server stores the object with inner ID `id`.
    pub fn stored(&self, id: &MailboxId) -> MailboxId {
        match &self.scope {
            Scope::Net { net, .. } => kdf::scoped_id(net, id),
            _ => *id,
        }
    }

    fn net_key(&self) -> Result<(ServerNetId, Secret32), TransportError> {
        match &self.scope {
            Scope::Net { net, key: Some(k) } => Ok((*net, k.clone())),
            Scope::Net { key: None, .. } => Err(TransportError::NoKey),
            _ => Err(TransportError::Unauthorized),
        }
    }

    fn auth(&self) -> Result<WriteAuth, TransportError> {
        match &self.scope {
            Scope::Invite { key } => Ok(WriteAuth::Invite { key: key.clone() }),
            _ => {
                let (net, key) = self.net_key()?;
                Ok(WriteAuth::Network { net, key })
            }
        }
    }

    /// An append to any log but an epoch mailbox.
    pub async fn append(&self, id: &MailboxId, sealed: Vec<u8>) -> Result<AppendOutcome, TransportError> {
        self.t.append(&self.auth()?, id, sealed, None).await
    }
    /// An append to an epoch mailbox, signed by `w` (SPEC §6.2).
    pub async fn append_signed(&self, w: &EpochWriter, sealed: Vec<u8>) -> Result<AppendOutcome, TransportError> {
        let sig = w.sign(&sealed);
        self.t.append(&self.auth()?, &w.mailbox(), sealed, Some(sig)).await
    }
    /// An append to the epoch mailbox `cur`, as a member of that epoch.
    pub async fn append_epoch(&self, cur: &crate::store::MailboxCursor, sealed: Vec<u8>) -> Result<AppendOutcome, TransportError> {
        let w = cur.writer().ok_or_else(|| {
            TransportError::Protocol("this group's mailbox predates signed epoch mailboxes".into())
        })?;
        self.append_signed(&w, sealed).await
    }
    pub async fn fetch(&self, id: &MailboxId, after: u64, limit: u32) -> Result<FetchPage, TransportError> {
        self.t.fetch(&self.stored(id), after, limit).await
    }
    pub async fn put_slot(&self, id: &MailboxId, sealed: Vec<u8>) -> Result<(), TransportError> {
        let (net, key) = self.net_key()?;
        self.t.put_slot(&net, &key, id, sealed).await
    }
    pub async fn get_slot(&self, id: &MailboxId) -> Result<Option<Vec<u8>>, TransportError> {
        self.t.get_slot(&self.stored(id)).await
    }
    pub async fn kp_deposit(&self, id: &MailboxId, req: KpDepositRequest) -> Result<KpCountResponse, TransportError> {
        let (net, key) = self.net_key()?;
        self.t.kp_deposit(&net, &key, id, req).await
    }
    pub async fn kp_claim(&self, id: &MailboxId, token: Option<&Secret32>) -> Result<Option<Vec<u8>>, TransportError> {
        let (net, key) = self.net_key()?;
        self.t.kp_claim(&net, &key, id, token).await
    }
    pub async fn kp_count(&self, id: &MailboxId, req: KpCountRequest) -> Result<KpCountResponse, TransportError> {
        let (net, key) = self.net_key()?;
        self.t.kp_count(&net, &key, id, req).await
    }
    pub async fn hook_create(&self, req: HookCreateRequest) -> Result<HookCreateResponse, TransportError> {
        let (net, key) = self.net_key()?;
        self.t.hook_create(&net, &key, req).await
    }
    pub async fn hook_repoint(&self, req: PointerRequest) -> Result<HookRepointOutcome, TransportError> {
        let (net, key) = self.net_key()?;
        self.t.hook_repoint(&net, &key, req).await
    }
    pub async fn hook_delete(&self, req: HookDeleteRequest) -> Result<(), TransportError> {
        let (net, key) = self.net_key()?;
        self.t.hook_delete(&net, &key, req).await
    }
    pub async fn hook_pointer(&self, token: &Secret32, hook_id: HookId) -> Result<PointerView, TransportError> {
        self.t.hook_pointer(token, hook_id).await
    }
    pub async fn hook_wake(&self, req: HookWakeRequest) -> Result<(), TransportError> {
        let (net, key) = self.net_key()?;
        self.t.hook_wake(&net, &key, req).await
    }
}

// ---------------------------------------------------------------------------------------
// HTTP
// ---------------------------------------------------------------------------------------

/// HTTP implementation against `rainshadow-server` (reqwest).
pub struct HttpTransport {
    base_url: String,
    http: reqwest::Client,
    /// Set once the server answers `POST /v2/fetch` with 404: a server from before batched
    /// reads. Fetches then go one by one for the life of this transport.
    no_batch: AtomicBool,
    /// Set once `/v2/info` lists [`api::FEATURE_IDS_IN_HEADERS`] (SPEC §6.2). Until then
    /// the next ID-bearing request reads it first.
    ids_in_headers: AtomicBool,
}

/// Set to `1` to let clients use plain HTTP to a server on another machine. For LAN demos
/// only (`scripts/demo.sh`): everything, mailbox IDs and network keys included, crosses the
/// network readable.
pub const ALLOW_INSECURE_HTTP_ENV: &str = "RAINSHADOW_ALLOW_INSECURE_HTTP";

/// Whether the client may talk to `base_url` (SPEC §6.6): HTTPS always, plain HTTP only to
/// this machine or with [`ALLOW_INSECURE_HTTP_ENV`].
pub fn check_server_url(base_url: &str) -> Result<(), TransportError> {
    let (tls, loopback) = rainshadow_proto::invite::server_url_security(base_url)
        .map_err(|e| TransportError::Protocol(e.to_string()))?;
    if tls || loopback || std::env::var(ALLOW_INSECURE_HTTP_ENV).is_ok_and(|v| v == "1") {
        Ok(())
    } else {
        Err(TransportError::Insecure(format!(
            "{base_url} is plain HTTP; rainshadow only talks to other machines over HTTPS. \
             Ask the server's owner for an https link"
        )))
    }
}

/// TLS for server connections: TLS 1.3 only, preferring the post-quantum hybrid key
/// exchange (X25519MLKEM768), against Mozilla's root store.
pub(crate) fn tls_config() -> Result<rustls::ClientConfig, TransportError> {
    use rustls::crypto::aws_lc_rs::{self as provider, kx_group};
    let mut p = provider::default_provider();
    p.kx_groups = vec![kx_group::X25519MLKEM768, kx_group::X25519, kx_group::SECP256R1];
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let mut c = rustls::ClientConfig::builder_with_provider(Arc::new(p))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| TransportError::Protocol(format!("TLS setup: {e}")))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    c.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(c)
}

impl HttpTransport {
    /// `base_url` like `https://chat.example.org` (no trailing slash). Refuses plain HTTP
    /// to other machines ([`check_server_url`]).
    pub fn new(base_url: &str) -> Result<Self, TransportError> {
        check_server_url(base_url)?;
        let http = reqwest::Client::builder()
            .use_preconfigured_tls(tls_config()?)
            .https_only(!base_url.starts_with("http://"))
            // A redirect could only lead somewhere the link didn't name (or down to HTTP).
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(30))
            // Fail fast when the server is down, so the client goes "offline" promptly.
            .connect_timeout(std::time::Duration::from_secs(5))
            .build()
            .map_err(|e| TransportError::Network(format!("HTTP client setup: {e}")))?;
        Ok(Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            http,
            no_batch: AtomicBool::new(false),
            ids_in_headers: AtomicBool::new(false),
        })
    }

    /// Fails unless this server takes IDs in headers. Read from `/v2/info` and cached once
    /// it says yes; a no is asked again next time, so an updated server is picked up. A
    /// server older than that only has routes with IDs in the path, which this client no
    /// longer uses.
    async fn check_ids_in_headers(&self) -> Result<(), TransportError> {
        if self.ids_in_headers.load(Ordering::Relaxed) {
            return Ok(());
        }
        self.info().await?;
        if self.ids_in_headers.load(Ordering::Relaxed) {
            return Ok(());
        }
        Err(TransportError::Protocol(
            "this server is too old for this client (it puts IDs in request paths); ask its \
             owner to update it"
                .into(),
        ))
    }

    /// A request for one operation on the ID-free `path`, with `net` and `id` in headers.
    fn route(
        &self,
        method: reqwest::Method,
        path: &str,
        net: Option<&ServerNetId>,
        id: Option<&MailboxId>,
    ) -> reqwest::RequestBuilder {
        let mut rb = self.http.request(method, self.url(path));
        if let Some(n) = net {
            rb = rb.header(api::NET_HEADER, n.to_b64());
        }
        if let Some(i) = id {
            rb = rb.header(api::ID_HEADER, i.to_b64());
        }
        rb
    }

    /// Sends the request `build` makes, once the server is known to take IDs in headers.
    async fn send_ids(
        &self,
        build: impl FnOnce() -> reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, TransportError> {
        self.check_ids_in_headers().await?;
        build().send().await.map_err(net_err)
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }

    fn bearer(key: &Secret32) -> String {
        format!("{} {}", api::AUTH_SCHEME, key.to_b64())
    }

    async fn error_for(resp: reqwest::Response) -> TransportError {
        let status = resp.status().as_u16();
        match status {
            401 => TransportError::Unauthorized,
            413 => TransportError::TooLarge,
            _ => {
                let message = match read_json::<api::ErrorBody>(resp).await {
                    Ok(b) => b.error,
                    Err(_) => String::new(),
                };
                if status == 403 && message == "bad_ticket" {
                    return TransportError::BadTicket;
                }
                TransportError::Server { status, message }
            }
        }
    }

    async fn no_content(resp: reqwest::Response) -> Result<(), TransportError> {
        if resp.status().is_success() {
            Ok(())
        } else {
            Err(Self::error_for(resp).await)
        }
    }
}

fn page_from(r: FetchResponse) -> FetchPage {
    FetchPage {
        entries: r
            .entries
            .into_iter()
            .map(|e| FetchedEntry {
                seq: e.seq,
                sealed: e.payload.0,
            })
            .collect(),
        more: r.more,
    }
}

/// The trait's default, spelled out for a transport that overrides `fetch_batch`.
async fn fetch_one_by_one(t: &HttpTransport, items: &[(MailboxId, u64)], limit: u32) -> Result<Vec<FetchPage>, TransportError> {
    let mut pages = Vec::with_capacity(items.len());
    for (id, after) in items {
        pages.push(t.fetch(id, *after, limit).await?);
    }
    Ok(pages)
}

fn net_err(e: reqwest::Error) -> TransportError {
    // Hostnames count too: `chat.example.net` may resolve to a LAN address.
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
        for h in ["127.0.0.1", "8.8.8.8", "chat.example.net", "example.com"] {
            assert!(!is_lan_host(h), "{h}");
        }
    }
}
/// Largest response body the client reads into memory. The server never sends more than
/// one fetch page ([`api::MAX_FETCH_BYTES`] of payload plus base64 and framing); a hostile
/// or broken server gets no further than this instead of filling the client's memory.
const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

/// Reads a JSON response body, refusing more than [`MAX_RESPONSE_BYTES`]: by the declared
/// length first, then as the body streams in.
async fn read_json<T: serde::de::DeserializeOwned>(mut resp: reqwest::Response) -> Result<T, TransportError> {
    let too_large = || TransportError::Protocol("response too large".into());
    if resp.content_length().is_some_and(|n| n > MAX_RESPONSE_BYTES as u64) {
        return Err(too_large());
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(net_err)? {
        if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(too_large());
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map_err(|e| TransportError::Protocol(e.to_string()))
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
        if resp.status().as_u16() == 404 {
            // A server that predates the v2 API has no /v2/info.
            return Err(TransportError::Protocol(format!(
                "this server speaks an older rainshadow API (it needs protocol {}); ask its \
                 owner to update it",
                rainshadow_proto::PROTOCOL_VERSION
            )));
        }
        if !resp.status().is_success() {
            return Err(Self::error_for(resp).await);
        }
        let info: ServerInfo = read_json(resp).await?;
        if info.software != "rainshadow" {
            return Err(TransportError::Protocol(format!(
                "not a rainshadow server ({})",
                info.software
            )));
        }
        if info.protocol != rainshadow_proto::PROTOCOL_VERSION {
            return Err(TransportError::Protocol(format!(
                "this server speaks rainshadow API {} (this client needs {})",
                info.protocol,
                rainshadow_proto::PROTOCOL_VERSION
            )));
        }
        let headers = info.features.iter().any(|f| f == api::FEATURE_IDS_IN_HEADERS);
        self.ids_in_headers.store(headers, Ordering::Relaxed);
        Ok(info)
    }

    async fn create_network(&self, ticket: &str, key_hash: [u8; 32]) -> Result<ServerNetId, TransportError> {
        let resp = self
            .http
            .post(self.url(&api::networks_path()))
            .json(&CreateNetworkRequest {
                ticket: ticket.to_string(),
                key_hash: B64(key_hash.to_vec()),
            })
            .send()
            .await
            .map_err(net_err)?;
        if !resp.status().is_success() {
            return Err(Self::error_for(resp).await);
        }
        let r: CreateNetworkResponse = read_json(resp).await?;
        Ok(r.network)
    }

    async fn key_status(&self, net: &ServerNetId, key: &Secret32) -> Result<KeyStatus, TransportError> {
        let resp = self
            .send_ids(
                || {
                    self.route(reqwest::Method::GET, api::KEY_PATH, Some(net), None)
                        .header("Authorization", Self::bearer(key))
                },
            )
            .await?;
        if !resp.status().is_success() {
            return Err(Self::error_for(resp).await);
        }
        read_json(resp).await
    }

    async fn key_probe(&self, net: &ServerNetId, probe: [u8; 32]) -> Result<bool, TransportError> {
        let body = KeyProbeRequest {
            probe: B64(probe.to_vec()),
        };
        let resp = self
            .send_ids(
                || {
                    self.route(reqwest::Method::POST, api::KEY_PROBE_PATH, Some(net), None)
                        .json(&body)
                },
            )
            .await?;
        if resp.status().as_u16() == 404 {
            // The server answers for an unknown network with `known: false`, so a 404 is the
            // route itself missing: a release from before the probe existed.
            return Err(TransportError::Unsupported);
        }
        if !resp.status().is_success() {
            return Err(Self::error_for(resp).await);
        }
        let r: KeyProbeResponse = read_json(resp).await?;
        Ok(r.known)
    }

    async fn rotate_key(&self, net: &ServerNetId, key: &Secret32, next_hash: [u8; 32]) -> Result<(), TransportError> {
        let body = RotateKeyRequest {
            next_hash: B64(next_hash.to_vec()),
        };
        let resp = self
            .send_ids(
                || {
                    self.route(reqwest::Method::POST, api::KEY_PATH, Some(net), None)
                        .header("Authorization", Self::bearer(key))
                        .json(&body)
                },
            )
            .await?;
        Self::no_content(resp).await
    }

    async fn register_invite(
        &self,
        net: &ServerNetId,
        key: &Secret32,
        mailbox: &MailboxId,
        invite_hash: [u8; 32],
        ttl_secs: u64,
    ) -> Result<(), TransportError> {
        let body = RegisterInviteRequest {
            key_hash: B64(invite_hash.to_vec()),
            ttl_secs,
        };
        let resp = self
            .send_ids(
                || {
                    self.route(reqwest::Method::PUT, api::NET_INVITE_PATH, Some(net), Some(mailbox))
                        .header("Authorization", Self::bearer(key))
                        .json(&body)
                },
            )
            .await?;
        Self::no_content(resp).await
    }

    async fn revoke_invite(&self, mailbox: &MailboxId, invite_key: &Secret32) -> Result<(), TransportError> {
        let resp = self
            .send_ids(
                || {
                    self.route(reqwest::Method::DELETE, api::INVITE_PATH, None, Some(mailbox))
                        .header("Authorization", Self::bearer(invite_key))
                },
            )
            .await?;
        Self::no_content(resp).await
    }

    async fn append(
        &self,
        auth: &WriteAuth,
        id: &MailboxId,
        sealed: Vec<u8>,
        signed: Option<EpochSignature>,
    ) -> Result<AppendOutcome, TransportError> {
        let body = AppendRequest {
            payload: B64(sealed),
            commit: false,
            signed,
        };
        let resp = self
            .send_ids(
                || {
                    let rb = match auth {
                        WriteAuth::Network { net, .. } => {
                            self.route(reqwest::Method::POST, api::NET_MAILBOX_PATH, Some(net), Some(id))
                        }
                        WriteAuth::Invite { .. } => {
                            self.route(reqwest::Method::POST, api::INVITE_PATH, None, Some(id))
                        }
                    };
                    let key = match auth {
                        WriteAuth::Network { key, .. } | WriteAuth::Invite { key } => key,
                    };
                    rb.header("Authorization", Self::bearer(key)).json(&body)
                },
            )
            .await?;
        match resp.status().as_u16() {
            200 | 201 => {
                let r: AppendResponse = read_json(resp).await?;
                Ok(AppendOutcome::Appended { seq: r.seq })
            }
            409 => {
                let c: CommitConflict = read_json(resp).await?;
                Ok(AppendOutcome::CommitConflict {
                    commit_seq: c.commit_seq,
                })
            }
            _ => Err(Self::error_for(resp).await),
        }
    }

    async fn fetch(&self, stored: &MailboxId, after: u64, limit: u32) -> Result<FetchPage, TransportError> {
        let resp = self
            .send_ids(
                || {
                    self.route(reqwest::Method::GET, api::MAILBOX_PATH, None, Some(stored))
                        .query(&[("after", after.to_string()), ("limit", limit.to_string())])
                },
            )
            .await?;
        if !resp.status().is_success() {
            return Err(Self::error_for(resp).await);
        }
        let r: FetchResponse = read_json(resp).await?;
        Ok(page_from(r))
    }

    /// One `POST /v2/fetch` for the first [`MAX_FETCH_BATCH`] items; the server answers a
    /// prefix of those. A 404 means an older server: remember that and fetch one by one.
    async fn fetch_batch(&self, items: &[(MailboxId, u64)], limit: u32) -> Result<Vec<FetchPage>, TransportError> {
        if items.is_empty() {
            return Ok(Vec::new());
        }
        if self.no_batch.load(Ordering::Relaxed) {
            return fetch_one_by_one(self, items, limit).await;
        }
        let chunk = &items[..items.len().min(MAX_FETCH_BATCH)];
        let resp = self
            .http
            .post(self.url(&api::fetch_batch_path()))
            .json(&FetchBatchRequest {
                mailboxes: chunk
                    .iter()
                    .map(|(id, after)| FetchItem {
                        id: *id,
                        after: *after,
                        limit: Some(limit),
                    })
                    .collect(),
            })
            .send()
            .await
            .map_err(net_err)?;
        if resp.status().as_u16() == 404 {
            self.no_batch.store(true, Ordering::Relaxed);
            return fetch_one_by_one(self, items, limit).await;
        }
        if !resp.status().is_success() {
            return Err(Self::error_for(resp).await);
        }
        let r: FetchBatchResponse = read_json(resp).await?;
        let mut pages: Vec<FetchPage> = r.pages.into_iter().map(page_from).collect();
        // A server may answer fewer than asked, never more.
        pages.truncate(chunk.len());
        if pages.is_empty() {
            return Err(TransportError::Protocol("empty fetch batch".into()));
        }
        Ok(pages)
    }

    async fn put_slot(&self, net: &ServerNetId, key: &Secret32, inner: &MailboxId, sealed: Vec<u8>) -> Result<(), TransportError> {
        let body = SlotBody {
            payload: B64(sealed),
        };
        let resp = self
            .send_ids(
                || {
                    self.route(reqwest::Method::PUT, api::NET_SLOT_PATH, Some(net), Some(inner))
                        .header("Authorization", Self::bearer(key))
                        .json(&body)
                },
            )
            .await?;
        Self::no_content(resp).await
    }

    async fn get_slot(&self, stored: &MailboxId) -> Result<Option<Vec<u8>>, TransportError> {
        let resp = self
            .send_ids(
                || self.route(reqwest::Method::GET, api::SLOT_PATH, None, Some(stored)),
            )
            .await?;
        if resp.status().as_u16() == 404 {
            return Ok(None);
        }
        if !resp.status().is_success() {
            return Err(Self::error_for(resp).await);
        }
        let b: SlotBody = read_json(resp).await?;
        Ok(Some(b.payload.0))
    }

    async fn kp_deposit(
        &self,
        net: &ServerNetId,
        key: &Secret32,
        inner: &MailboxId,
        req: KpDepositRequest,
    ) -> Result<KpCountResponse, TransportError> {
        let resp = self
            .send_ids(
                || {
                    self.route(reqwest::Method::POST, api::NET_KP_PATH, Some(net), Some(inner))
                        .header("Authorization", Self::bearer(key))
                        .json(&req)
                },
            )
            .await?;
        if !resp.status().is_success() {
            return Err(Self::error_for(resp).await);
        }
        read_json(resp).await
    }

    async fn kp_claim(
        &self,
        net: &ServerNetId,
        key: &Secret32,
        inner: &MailboxId,
        token: Option<&Secret32>,
    ) -> Result<Option<Vec<u8>>, TransportError> {
        let body = KpClaimRequest { token: token.map(|t| B64(t.as_bytes().to_vec())) };
        let resp = self
            .send_ids(
                || {
                    self.route(reqwest::Method::POST, api::NET_KP_CLAIM_PATH, Some(net), Some(inner))
                        .header("Authorization", Self::bearer(key))
                        .json(&body)
                },
            )
            .await?;
        if resp.status().as_u16() == 404 {
            return Ok(None);
        }
        if !resp.status().is_success() {
            return Err(Self::error_for(resp).await);
        }
        let b: SlotBody = read_json(resp).await?;
        Ok(Some(b.payload.0))
    }

    async fn kp_count(
        &self,
        net: &ServerNetId,
        key: &Secret32,
        inner: &MailboxId,
        req: KpCountRequest,
    ) -> Result<KpCountResponse, TransportError> {
        let resp = self
            .send_ids(
                || {
                    self.route(reqwest::Method::POST, api::NET_KP_COUNT_PATH, Some(net), Some(inner))
                        .header("Authorization", Self::bearer(key))
                        .json(&req)
                },
            )
            .await?;
        if !resp.status().is_success() {
            return Err(Self::error_for(resp).await);
        }
        read_json(resp).await
    }

    async fn hook_create(
        &self,
        net: &ServerNetId,
        key: &Secret32,
        req: HookCreateRequest,
    ) -> Result<HookCreateResponse, TransportError> {
        let resp = self
            .send_ids(|| {
                self.route(reqwest::Method::POST, api::NET_HOOK_PATH, Some(net), None)
                    .header("Authorization", Self::bearer(key))
                    .json(&req)
            })
            .await?;
        match resp.status().as_u16() {
            200 => read_json(resp).await,
            // The route itself is missing: a server from before webhooks.
            404 => Err(TransportError::Unsupported),
            _ => Err(Self::error_for(resp).await),
        }
    }

    async fn hook_repoint(
        &self,
        net: &ServerNetId,
        key: &Secret32,
        req: PointerRequest,
    ) -> Result<HookRepointOutcome, TransportError> {
        let resp = self
            .send_ids(|| {
                self.route(reqwest::Method::PUT, api::NET_HOOK_PATH, Some(net), None)
                    .header("Authorization", Self::bearer(key))
                    .json(&req)
            })
            .await?;
        if resp.status().is_success() {
            return Ok(HookRepointOutcome::Ok);
        }
        match Self::error_for(resp).await {
            TransportError::Server { status: 409, message } if message == "stale_pointer" => Ok(HookRepointOutcome::Stale),
            TransportError::Server { status: 403, message } if message == "chain_fork" => Ok(HookRepointOutcome::Fork),
            e => Err(e),
        }
    }

    async fn hook_delete(&self, net: &ServerNetId, key: &Secret32, req: HookDeleteRequest) -> Result<(), TransportError> {
        let resp = self
            .send_ids(|| {
                self.route(reqwest::Method::POST, api::NET_HOOK_DELETE_PATH, Some(net), None)
                    .header("Authorization", Self::bearer(key))
                    .json(&req)
            })
            .await?;
        Self::no_content(resp).await
    }

    async fn hook_wake(&self, net: &ServerNetId, key: &Secret32, req: HookWakeRequest) -> Result<(), TransportError> {
        let resp = self
            .send_ids(|| {
                self.route(reqwest::Method::PUT, api::NET_HOOK_WAKE_PATH, Some(net), None)
                    .header("Authorization", Self::bearer(key))
                    .json(&req)
            })
            .await?;
        Self::no_content(resp).await
    }

    async fn hook_pointer(&self, token: &Secret32, hook_id: HookId) -> Result<PointerView, TransportError> {
        let resp = self
            .send_ids(|| {
                self.route(reqwest::Method::GET, api::HOOK_POINTER_PATH, None, None)
                    .header(api::HOOK_HEADER, rainshadow_proto::b64::encode(&hook_id))
                    .header("Authorization", Self::bearer(token))
            })
            .await?;
        if !resp.status().is_success() {
            return Err(Self::error_for(resp).await);
        }
        read_json(resp).await
    }

    async fn hook_submit(&self, token: &Secret32, hook_id: HookId, sealed: Vec<u8>) -> Result<HookSubmitOutcome, TransportError> {
        let body = HookSubmitRequest { payload: B64(sealed) };
        let resp = self
            .send_ids(|| {
                self.route(reqwest::Method::POST, api::HOOK_PATH, None, None)
                    .header(api::HOOK_HEADER, rainshadow_proto::b64::encode(&hook_id))
                    .header("Authorization", Self::bearer(token))
                    .json(&body)
            })
            .await?;
        if resp.status().is_success() {
            let r: HookSubmitResponse = read_json(resp).await?;
            return Ok(HookSubmitOutcome::Appended { seq: r.seq });
        }
        match Self::error_for(resp).await {
            TransportError::Server { status: 409, message } if message == "stale_key" => Ok(HookSubmitOutcome::StaleKey),
            e => Err(e),
        }
    }
}

// ---------------------------------------------------------------------------------------
// In-memory
// ---------------------------------------------------------------------------------------

#[derive(Default)]
struct MemLog {
    next_seq: u64,
    /// Like the server's mailbox kind: an epoch mailbox (signed appends only) or not.
    signed: Option<bool>,
    entries: Vec<MemEntry>,
}

struct MemEntry {
    e: FetchedEntry,
    /// Signed with the join key (capped per mailbox).
    join: bool,
    /// A hook entry (its own cap per mailbox).
    hook: bool,
}

struct MemKpStore {
    claim_hash: [u8; 32],
    last_resort: Option<Vec<u8>>,
    last_resort_used: bool,
    /// (hour, one-time claims in it)
    claims: (u64, u64),
}

#[derive(Default)]
struct MemState {
    logs: HashMap<MailboxId, MemLog>,
    slots: HashMap<MailboxId, Vec<u8>>,
    kps: HashMap<MailboxId, Vec<Vec<u8>>>,
    /// Owner-bound stores: what the server's `kp_stores` table keeps.
    kp_stores: HashMap<MailboxId, MemKpStore>,
    /// Ticket hashes not yet redeemed.
    tickets: Vec<[u8; 32]>,
    /// (network, key hash) → expiry (secs on the mem clock) once it has a successor.
    keys: HashMap<(ServerNetId, [u8; 32]), Option<u64>>,
    /// Raw invite mailbox → (invite key hash, expiry).
    invites: HashMap<MailboxId, ([u8; 32], u64)>,
    /// Webhooks (SPEC §8.12), like the server's `hooks` table.
    hooks: HashMap<HookId, MemHook>,
}

struct MemHook {
    net: ServerNetId,
    token_hash: [u8; 32],
    counter: u64,
    /// Outer ID of the epoch mailbox.
    mailbox: MailboxId,
    pk_hash: [u8; 32],
    member_pk: [u8; 32],
    pointer: PointerRequest,
    wake_seed: Secret32,
    wake_regs: Vec<HookWakeReg>,
}

/// In-memory transport with the same semantics as the server: seq numbering, signed epoch
/// mailboxes (signature check, join cap, no replays, no unsigned appends), entry caps per
/// mailbox, byte-capped fetches, slot overwrite, owner-bound KP stores (signed deposits and
/// counts, claim tokens, the hourly claim cap, last resorts), and the admission and
/// auth rules (tickets, scoped writes, key grace and rekey window, invite keys). No TTL for objects. Its clock is the wall clock plus [`MemTransport::advance`].
/// For core unit/integration tests: share one `Arc<MemTransport>` between several
/// `Client`s to simulate a server.
#[derive(Default)]
pub struct MemTransport {
    state: Mutex<MemState>,
    /// Test fault injection: while set, every call fails with a network error.
    offline: std::sync::atomic::AtomicBool,
    /// Seconds added to the wall clock.
    skew: std::sync::atomic::AtomicU64,
}

impl MemTransport {
    pub fn new() -> Self {
        Self::default()
    }

    /// Mint a creation ticket, like `rainshadow-server ticket`.
    pub fn mint_ticket(&self) -> String {
        let t = Secret32::random().to_b64();
        self.state
            .lock()
            .unwrap()
            .tickets
            .push(kdf::key_hash(t.as_bytes()));
        t
    }

    /// A creation link for this server, reached as `url` (e.g. `http://mem.test`).
    pub fn creation_link(&self, url: &str) -> String {
        rainshadow_proto::invite::CreateLink::new(url, &self.mint_ticket())
            .expect("valid url")
            .to_url()
    }

    /// What the server would wake for an entry of hook `id` (SPEC §8.12): each registered
    /// cap with the hook's slot token unmasked, as the relay would receive it.
    pub fn hook_wakes(&self, id: &HookId) -> Vec<rainshadow_proto::wake::WakeRequest> {
        let s = self.state.lock().unwrap();
        let Some(h) = s.hooks.get(id) else { return vec![] };
        let key = rainshadow_proto::wake::SenderKey::from_seed(h.wake_seed.0);
        h.wake_regs
            .iter()
            .filter_map(|r| {
                let token = rainshadow_proto::wake::unmask_sender_token(&key, &r.epk, r.slot, &r.sealed)?;
                Some(rainshadow_proto::wake::WakeRequest {
                    cap: B64(r.cap.clone()),
                    sender: r.slot,
                    token: B64(token.to_vec()),
                    preview: None,
                })
            })
            .collect()
    }

    /// Move this server's clock forward (key grace, rekey window, invite expiry).
    pub fn advance(&self, secs: u64) {
        self.skew.fetch_add(secs, std::sync::atomic::Ordering::SeqCst);
    }

    fn now(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
            + self.skew.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Every stored byte string (mailbox entries, slots, key packages), plus all stored
    /// object IDs and the admission/auth records. For metadata-leak tests: this is
    /// everything a server operator could see.
    pub fn dump_all(&self) -> Vec<Vec<u8>> {
        let s = self.state.lock().unwrap();
        let mut out = Vec::new();
        for (id, log) in &s.logs {
            out.push(id.0.to_vec());
            out.extend(log.entries.iter().map(|e| e.e.sealed.clone()));
        }
        for (id, v) in &s.slots {
            out.push(id.0.to_vec());
            out.push(v.clone());
        }
        for (id, v) in &s.kps {
            out.push(id.0.to_vec());
            out.extend(v.iter().cloned());
        }
        for (id, k) in &s.kp_stores {
            out.push(id.0.to_vec());
            out.push(k.claim_hash.to_vec());
            out.extend(k.last_resort.iter().cloned());
        }
        for t in &s.tickets {
            out.push(t.to_vec());
        }
        for (net, h) in s.keys.keys() {
            out.push(net.0.to_vec());
            out.push(h.to_vec());
        }
        for (m, (h, _)) in &s.invites {
            out.push(m.0.to_vec());
            out.push(h.to_vec());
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

    /// Number of networks the server knows.
    pub fn network_count(&self) -> usize {
        let s = self.state.lock().unwrap();
        let mut nets: Vec<ServerNetId> = s.keys.keys().map(|(n, _)| *n).collect();
        nets.sort();
        nets.dedup();
        nets.len()
    }

    /// The key's state as the server sees it: Some(true) writes, Some(false) only in the
    /// rekey window, None invalid.
    fn key_state(s: &MemState, net: &ServerNetId, key: &Secret32, now: u64) -> Option<(bool, Option<u64>)> {
        match s.keys.get(&(*net, kdf::key_hash(&key.0)))? {
            None => Some((true, None)),
            Some(e) if *e > now => Some((true, Some(*e))),
            Some(e) if e + api::REKEY_WINDOW_SECS > now => Some((false, Some(*e))),
            Some(_) => None,
        }
    }

    fn kp_status(s: &MemState, id: &MailboxId) -> KpCountResponse {
        let st = s.kp_stores.get(id);
        KpCountResponse {
            count: s.kps.get(id).map(|v| v.len() as u64).unwrap_or(0),
            last_resort: st.is_some_and(|st| st.last_resort.is_some()),
            last_resort_used: st.is_some_and(|st| st.last_resort.is_some() && st.last_resort_used),
        }
    }

    /// What a server colluding with a member could do (only the owner deposits otherwise):
    /// replace everything in a store, its last resort included, with `sealed`. Returns how
    /// many KeyPackages were thrown out.
    pub fn plant_kps(&self, stored: &MailboxId, sealed: Vec<Vec<u8>>) -> usize {
        let mut s = self.state.lock().unwrap();
        let mut n = s.kps.insert(*stored, sealed).map(|v| v.len()).unwrap_or(0);
        if let Some(st) = s.kp_stores.get_mut(stored) {
            n += st.last_resort.take().map_or(0, |_| 1);
        }
        n
    }

    /// Put KeyPackages into a store the way releases before owner-bound stores did:
    /// unsigned, no claim token (migration tests).
    pub fn legacy_kp_deposit(&self, stored: &MailboxId, sealed: Vec<Vec<u8>>) {
        self.state.lock().unwrap().kps.entry(*stored).or_default().extend(sealed);
    }

    fn require_key(&self, s: &MemState, net: &ServerNetId, key: &Secret32) -> Result<(), TransportError> {
        match Self::key_state(s, net, key, self.now()) {
            Some((true, _)) => Ok(()),
            _ => Err(TransportError::Unauthorized),
        }
    }

    /// `signed`: `None` for an unsigned append, else whether the join key signed it.
    fn append_in(s: &mut MemState, id: MailboxId, sealed: Vec<u8>, signed: Option<bool>) -> Result<AppendOutcome, TransportError> {
        Self::append_kind(s, id, sealed, signed, false)
    }

    fn append_kind(s: &mut MemState, id: MailboxId, sealed: Vec<u8>, signed: Option<bool>, hook: bool) -> Result<AppendOutcome, TransportError> {
        let log = s.logs.entry(id).or_default();
        match (log.signed, signed) {
            (Some(true), None) => return Err(TransportError::Unauthorized),
            // A signed append takes over a squatted mailbox, like the server's.
            (Some(false), Some(_)) => log.entries.clear(),
            _ => {}
        }
        log.signed = Some(signed.is_some());
        if signed.is_some()
            && let Some(had) = log.entries.iter().find(|e| e.e.sealed == sealed)
        {
            return Ok(AppendOutcome::Appended { seq: had.e.seq });
        }
        if log.entries.len() as u64 >= api::MAX_ENTRIES_PER_MAILBOX
            || (hook && log.entries.iter().filter(|e| e.hook).count() as u64 >= rainshadow_proto::hook::MAX_HOOK_ENTRIES_PER_MAILBOX)
        {
            return Err(TransportError::Server {
                status: 507,
                message: "mailbox_full".into(),
            });
        }
        let join = signed == Some(true);
        let first = log.entries.iter().find(|e| e.join).map(|e| e.e.seq);
        if join && log.entries.iter().filter(|e| e.join).count() as u64 >= api::MAX_JOINS_PER_MAILBOX {
            return Ok(AppendOutcome::CommitConflict {
                commit_seq: first.unwrap_or(0),
            });
        }
        log.next_seq += 1;
        let seq = log.next_seq;
        log.entries.push(MemEntry {
            e: FetchedEntry { seq, sealed },
            join,
            hook,
        });
        Ok(AppendOutcome::Appended { seq })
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
            version: None,
            protocol: rainshadow_proto::PROTOCOL_VERSION.into(),
            ttl_secs: 14 * 24 * 3600,
            max_payload: api::MAX_PAYLOAD as u64,
            features: vec![api::FEATURE_IDS_IN_HEADERS.into(), api::FEATURE_HOOKS.into()],
        })
    }

    async fn create_network(&self, ticket: &str, key_hash: [u8; 32]) -> Result<ServerNetId, TransportError> {
        tokio::task::yield_now().await;
        self.check_up()?;
        let mut s = self.state.lock().unwrap();
        let h = kdf::key_hash(ticket.as_bytes());
        let Some(i) = s.tickets.iter().position(|t| *t == h) else {
            return Err(TransportError::BadTicket);
        };
        s.tickets.remove(i);
        let net = ServerNetId::random();
        s.keys.insert((net, key_hash), None);
        Ok(net)
    }

    async fn key_status(&self, net: &ServerNetId, key: &Secret32) -> Result<KeyStatus, TransportError> {
        tokio::task::yield_now().await;
        self.check_up()?;
        let s = self.state.lock().unwrap();
        let now = self.now();
        match Self::key_state(&s, net, key, now) {
            Some((valid, exp)) => Ok(KeyStatus {
                valid,
                expires_in: exp.map(|e| e.saturating_sub(now)),
            }),
            None => Err(TransportError::Unauthorized),
        }
    }

    async fn key_probe(&self, net: &ServerNetId, probe: [u8; 32]) -> Result<bool, TransportError> {
        tokio::task::yield_now().await;
        self.check_up()?;
        let s = self.state.lock().unwrap();
        let now = self.now();
        // Like the server: every key still known (writing or in its rekey window).
        Ok(s.keys.iter().any(|((n, h), exp)| {
            n == net
                && exp.is_none_or(|e| e + api::REKEY_WINDOW_SECS > now)
                && kdf::key_probe(h) == probe
        }))
    }

    async fn rotate_key(&self, net: &ServerNetId, key: &Secret32, next_hash: [u8; 32]) -> Result<(), TransportError> {
        tokio::task::yield_now().await;
        self.check_up()?;
        let mut s = self.state.lock().unwrap();
        let now = self.now();
        if Self::key_state(&s, net, key, now).is_none() {
            return Err(TransportError::Unauthorized);
        }
        s.keys.entry((*net, next_hash)).or_insert(None);
        let kh = kdf::key_hash(&key.0);
        if kh != next_hash
            && let Some(e) = s.keys.get_mut(&(*net, kh))
            && e.is_none()
        {
            *e = Some(now + api::KEY_GRACE_SECS);
        }
        Ok(())
    }

    async fn register_invite(
        &self,
        net: &ServerNetId,
        key: &Secret32,
        mailbox: &MailboxId,
        invite_hash: [u8; 32],
        ttl_secs: u64,
    ) -> Result<(), TransportError> {
        tokio::task::yield_now().await;
        self.check_up()?;
        let mut s = self.state.lock().unwrap();
        self.require_key(&s, net, key)?;
        let exp = self.now() + ttl_secs.clamp(1, api::MAX_INVITE_TTL_SECS);
        s.invites.insert(*mailbox, (invite_hash, exp));
        Ok(())
    }

    async fn revoke_invite(&self, mailbox: &MailboxId, invite_key: &Secret32) -> Result<(), TransportError> {
        tokio::task::yield_now().await;
        self.check_up()?;
        let mut s = self.state.lock().unwrap();
        match s.invites.get(mailbox) {
            Some((h, exp)) if *h == kdf::key_hash(&invite_key.0) && *exp > self.now() => {
                s.invites.remove(mailbox);
                Ok(())
            }
            _ => Err(TransportError::Unauthorized),
        }
    }

    async fn append(
        &self,
        auth: &WriteAuth,
        id: &MailboxId,
        sealed: Vec<u8>,
        signed: Option<EpochSignature>,
    ) -> Result<AppendOutcome, TransportError> {
        tokio::task::yield_now().await;
        self.check_up()?;
        check_len(&sealed)?;
        let mut s = self.state.lock().unwrap();
        let stored = match auth {
            WriteAuth::Network { net, key } => {
                self.require_key(&s, net, key)?;
                kdf::scoped_id(net, id)
            }
            WriteAuth::Invite { key } => {
                match s.invites.get(id) {
                    Some((h, exp)) if *h == kdf::key_hash(&key.0) && *exp > self.now() => {}
                    _ => return Err(TransportError::Unauthorized),
                }
                if signed.is_some() {
                    return Err(TransportError::Server {
                        status: 400,
                        message: "no_commits_here".into(),
                    });
                }
                *id
            }
        };
        let signed = match &signed {
            None => None,
            Some(sig) => {
                if rainshadow_proto::epoch::verify(sig, &sealed) != Some(*id) {
                    return Err(TransportError::Server {
                        status: 403,
                        message: "bad_signature".into(),
                    });
                }
                Some(sig.by == api::Signer::Join)
            }
        };
        Self::append_in(&mut s, stored, sealed, signed)
    }

    async fn fetch(&self, stored: &MailboxId, after: u64, limit: u32) -> Result<FetchPage, TransportError> {
        tokio::task::yield_now().await;
        self.check_up()?;
        let limit = limit.clamp(1, api::MAX_FETCH_LIMIT) as usize;
        let s = self.state.lock().unwrap();
        let Some(log) = s.logs.get(stored) else {
            return Ok(FetchPage::default());
        };
        let rest: Vec<&FetchedEntry> = log.entries.iter().map(|e| &e.e).filter(|e| e.seq > after).collect();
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

    async fn put_slot(&self, net: &ServerNetId, key: &Secret32, inner: &MailboxId, sealed: Vec<u8>) -> Result<(), TransportError> {
        tokio::task::yield_now().await;
        self.check_up()?;
        check_len(&sealed)?;
        let mut s = self.state.lock().unwrap();
        self.require_key(&s, net, key)?;
        s.slots.insert(kdf::scoped_id(net, inner), sealed);
        Ok(())
    }

    async fn get_slot(&self, stored: &MailboxId) -> Result<Option<Vec<u8>>, TransportError> {
        tokio::task::yield_now().await;
        self.check_up()?;
        Ok(self.state.lock().unwrap().slots.get(stored).cloned())
    }

    async fn kp_deposit(
        &self,
        net: &ServerNetId,
        key: &Secret32,
        inner: &MailboxId,
        req: KpDepositRequest,
    ) -> Result<KpCountResponse, TransportError> {
        tokio::task::yield_now().await;
        self.check_up()?;
        if req.payloads.len() > api::MAX_KP_PER_DEPOSIT || (req.payloads.is_empty() && req.last_resort.is_none()) {
            return Err(TransportError::Server {
                status: 400,
                message: "bad_kp_count".into(),
            });
        }
        for p in req.payloads.iter().chain(&req.last_resort) {
            check_len(&p.0)?;
        }
        let mut s = self.state.lock().unwrap();
        self.require_key(&s, net, key)?;
        let claim_hash: Option<[u8; 32]> = req.claim_hash.0.as_slice().try_into().ok();
        let (Some(claim_hash), true) = (claim_hash, rainshadow_proto::kpstore::verify_deposit(&req) == Some(*inner)) else {
            return Err(TransportError::Server { status: 403, message: "bad_signature".into() });
        };
        let id = kdf::scoped_id(net, inner);
        s.kps.entry(id).or_default().extend(req.payloads.into_iter().map(|p| p.0));
        let st = s.kp_stores.entry(id).or_insert(MemKpStore {
            claim_hash,
            last_resort: None,
            last_resort_used: false,
            claims: (0, 0),
        });
        st.claim_hash = claim_hash;
        if let Some(lr) = req.last_resort {
            st.last_resort = Some(lr.0);
            st.last_resort_used = false;
        }
        Ok(Self::kp_status(&s, &id))
    }

    async fn kp_claim(
        &self,
        net: &ServerNetId,
        key: &Secret32,
        inner: &MailboxId,
        token: Option<&Secret32>,
    ) -> Result<Option<Vec<u8>>, TransportError> {
        tokio::task::yield_now().await;
        self.check_up()?;
        let hour = self.now() / 3600;
        let mut s = self.state.lock().unwrap();
        self.require_key(&s, net, key)?;
        let id = kdf::scoped_id(net, inner);
        let mut claims = 0;
        if let Some(st) = s.kp_stores.get(&id) {
            if token.map(rainshadow_proto::kpstore::claim_hash) != Some(st.claim_hash) {
                return Err(TransportError::Server { status: 403, message: "bad_claim_token".into() });
            }
            if st.claims.0 == hour {
                claims = st.claims.1;
            }
        }
        if claims < api::KP_CLAIMS_PER_HOUR
            && let Some(v) = s.kps.get_mut(&id)
            && !v.is_empty()
        {
            let kp = v.remove(0);
            if let Some(st) = s.kp_stores.get_mut(&id) {
                st.claims = (hour, claims + 1);
            }
            return Ok(Some(kp));
        }
        Ok(s.kp_stores.get_mut(&id).and_then(|st| {
            let lr = st.last_resort.clone()?;
            st.last_resort_used = true;
            Some(lr)
        }))
    }

    async fn kp_count(
        &self,
        net: &ServerNetId,
        key: &Secret32,
        inner: &MailboxId,
        req: KpCountRequest,
    ) -> Result<KpCountResponse, TransportError> {
        tokio::task::yield_now().await;
        self.check_up()?;
        let s = self.state.lock().unwrap();
        self.require_key(&s, net, key)?;
        if rainshadow_proto::kpstore::verify_count(&req) != Some(*inner) {
            return Err(TransportError::Server { status: 403, message: "bad_signature".into() });
        }
        Ok(Self::kp_status(&s, &kdf::scoped_id(net, inner)))
    }

    async fn hook_create(
        &self,
        net: &ServerNetId,
        key: &Secret32,
        req: HookCreateRequest,
    ) -> Result<HookCreateResponse, TransportError> {
        use rainshadow_proto::hook;
        tokio::task::yield_now().await;
        self.check_up()?;
        let mut s = self.state.lock().unwrap();
        self.require_key(&s, net, key)?;
        let Some(v) = req.pointer.verify() else {
            return Err(TransportError::Server { status: 403, message: "bad_signature".into() });
        };
        let token_hash: [u8; 32] = req
            .token_hash
            .0
            .as_slice()
            .try_into()
            .map_err(|_| TransportError::Server { status: 400, message: "bad_hash".into() })?;
        if s.hooks.contains_key(&v.pointer.hook_id) {
            return Err(TransportError::Server { status: 409, message: "hook_exists".into() });
        }
        let wake_seed = Secret32::random();
        s.hooks.insert(
            v.pointer.hook_id,
            MemHook {
                net: *net,
                token_hash,
                counter: v.pointer.counter,
                mailbox: kdf::scoped_id(net, &v.mailbox),
                pk_hash: hook::hook_pk_hash(&v.pointer.hook_pk),
                member_pk: v.pointer.member_pk,
                pointer: req.pointer,
                wake_seed: wake_seed.clone(),
                wake_regs: Vec::new(),
            },
        );
        Ok(HookCreateResponse {
            wake_pk: B64(rainshadow_proto::wake::SenderKey::from_seed(wake_seed.0).public().to_vec()),
        })
    }

    async fn hook_repoint(
        &self,
        net: &ServerNetId,
        key: &Secret32,
        req: PointerRequest,
    ) -> Result<HookRepointOutcome, TransportError> {
        use rainshadow_proto::hook;
        tokio::task::yield_now().await;
        self.check_up()?;
        let mut s = self.state.lock().unwrap();
        self.require_key(&s, net, key)?;
        let Some(v) = req.verify() else {
            return Err(TransportError::Server { status: 403, message: "bad_signature".into() });
        };
        let Some(h) = s.hooks.get_mut(&v.pointer.hook_id).filter(|h| h.net == *net) else {
            return Err(TransportError::Server { status: 404, message: "not_found".into() });
        };
        let prev = h.pointer.verify().expect("the stored pointer verified when stored");
        match PointerRequest::accepts(&prev, &v) {
            PointerVerdict::Ok => {}
            PointerVerdict::Stale => return Ok(HookRepointOutcome::Stale),
            PointerVerdict::Fork => return Ok(HookRepointOutcome::Fork),
        }
        h.counter = v.pointer.counter;
        h.mailbox = kdf::scoped_id(net, &v.mailbox);
        h.pk_hash = hook::hook_pk_hash(&v.pointer.hook_pk);
        h.member_pk = v.pointer.member_pk;
        h.pointer = req;
        Ok(HookRepointOutcome::Ok)
    }

    async fn hook_delete(&self, net: &ServerNetId, key: &Secret32, req: HookDeleteRequest) -> Result<(), TransportError> {
        use rainshadow_proto::hook;
        tokio::task::yield_now().await;
        self.check_up()?;
        let mut s = self.state.lock().unwrap();
        self.require_key(&s, net, key)?;
        let id: HookId = req
            .hook_id
            .0
            .as_slice()
            .try_into()
            .map_err(|_| TransportError::Server { status: 400, message: "bad_hook_id".into() })?;
        let Some(h) = s.hooks.get(&id).filter(|h| h.net == *net) else {
            return Err(TransportError::Server { status: 404, message: "not_found".into() });
        };
        let ok = match req.by {
            HookSigner::Member => req.counter == h.counter && hook::verify_delete(&h.member_pk, &id, req.counter, &req.sig.0),
            HookSigner::Root => {
                let root = h.pointer.verify().expect("stored pointer verifies").chain.root;
                hook::verify_delete(&root, &id, req.counter, &req.sig.0)
            }
        };
        if !ok {
            return Err(TransportError::Server { status: 403, message: "bad_signature".into() });
        }
        s.hooks.remove(&id);
        Ok(())
    }

    async fn hook_wake(&self, net: &ServerNetId, key: &Secret32, req: HookWakeRequest) -> Result<(), TransportError> {
        tokio::task::yield_now().await;
        self.check_up()?;
        let mut s = self.state.lock().unwrap();
        self.require_key(&s, net, key)?;
        let id: HookId = req
            .hook_id
            .0
            .as_slice()
            .try_into()
            .map_err(|_| TransportError::Server { status: 400, message: "bad_hook_id".into() })?;
        let Some(h) = s.hooks.get_mut(&id).filter(|h| h.net == *net) else {
            return Err(TransportError::Server { status: 404, message: "not_found".into() });
        };
        let Some((_, regs)) = req.verify(&h.member_pk, h.counter) else {
            return Err(TransportError::Server { status: 403, message: "bad_signature".into() });
        };
        h.wake_regs = regs;
        Ok(())
    }

    async fn hook_pointer(&self, token: &Secret32, hook_id: HookId) -> Result<PointerView, TransportError> {
        tokio::task::yield_now().await;
        self.check_up()?;
        let s = self.state.lock().unwrap();
        match s.hooks.get(&hook_id) {
            Some(h) if h.token_hash == kdf::key_hash(&token.0) => {
                h.pointer.view().map_err(|_| TransportError::Server { status: 500, message: "internal".into() })
            }
            _ => Err(TransportError::Unauthorized),
        }
    }

    async fn hook_submit(&self, token: &Secret32, hook_id: HookId, sealed: Vec<u8>) -> Result<HookSubmitOutcome, TransportError> {
        use rainshadow_proto::hook;
        tokio::task::yield_now().await;
        self.check_up()?;
        if sealed.len() > hook::MAX_HOOK_SEALED {
            return Err(TransportError::TooLarge);
        }
        let mut s = self.state.lock().unwrap();
        let (mailbox, pk_hash) = match s.hooks.get(&hook_id) {
            Some(h) if h.token_hash == kdf::key_hash(&token.0) => (h.mailbox, h.pk_hash),
            _ => return Err(TransportError::Unauthorized),
        };
        let Some(header) = hook::hook_header(&sealed).filter(|h| h.hook_id == hook_id) else {
            return Err(TransportError::Server { status: 400, message: "bad_hook_envelope".into() });
        };
        if header.pk_hash != pk_hash {
            return Ok(HookSubmitOutcome::StaleKey);
        }
        match Self::append_kind(&mut s, mailbox, sealed, Some(false), true)? {
            AppendOutcome::Appended { seq } => Ok(HookSubmitOutcome::Appended { seq }),
            AppendOutcome::CommitConflict { .. } => Err(TransportError::Server { status: 507, message: "mailbox_full".into() }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_http_only_to_this_machine() {
        // Assumes RAINSHADOW_ALLOW_INSECURE_HTTP isn't set in the test environment.
        assert!(HttpTransport::new("https://chat.example.org").is_ok());
        assert!(HttpTransport::new("https://chat.example.org:8443/").is_ok());
        assert!(HttpTransport::new("http://127.0.0.1:7878").is_ok());
        assert!(HttpTransport::new("http://localhost:7878").is_ok());
        assert!(HttpTransport::new("http://[::1]:7878").is_ok());
        for url in ["http://10.0.1.5:7878", "http://chat.example.org", "http://192.168.1.4"] {
            match HttpTransport::new(url) {
                Err(TransportError::Insecure(m)) => assert!(m.contains("HTTPS"), "{m}"),
                other => panic!("{url}: {:?}", other.map(|_| ())),
            }
        }
    }

    #[tokio::test]
    async fn mem_semantics() {
        let t = Arc::new(MemTransport::new());
        let k = Secret32([7; 32]);
        let net = t.create_network(&t.mint_ticket(), kdf::key_hash(&k.0)).await.unwrap();
        let l = Link {
            t: t.clone(),
            scope: Scope::Net { net, key: Some(k) },
        };
        let m = MailboxId([1; 32]);
        assert_eq!(l.append(&m, vec![1]).await.unwrap(), AppendOutcome::Appended { seq: 1 });
        assert_eq!(l.append(&m, vec![2]).await.unwrap(), AppendOutcome::Appended { seq: 2 });
        let p = l.fetch(&m, 1, 1).await.unwrap();
        assert_eq!(p.entries.len(), 1);
        assert_eq!(p.entries[0].seq, 2);
        assert!(!p.more);

        // An epoch mailbox: signed appends only, the join key capped, no replays.
        let ek = rainshadow_proto::epoch::EpochKeys::derive(&[3; 32]);
        let member = EpochWriter::member(&ek);
        let joiner = EpochWriter::joiner(ek.member_pub(), ek.join.clone());
        let e = member.mailbox();
        assert_eq!(l.append_signed(&member, vec![1]).await.unwrap(), AppendOutcome::Appended { seq: 1 });
        assert_eq!(l.append_signed(&member, vec![1]).await.unwrap(), AppendOutcome::Appended { seq: 1 });
        assert!(matches!(l.append(&e, vec![2]).await, Err(TransportError::Unauthorized)));
        for i in 0..api::MAX_JOINS_PER_MAILBOX {
            l.append_signed(&joiner, vec![10 + i as u8]).await.unwrap();
        }
        assert_eq!(
            l.append_signed(&joiner, vec![99]).await.unwrap(),
            AppendOutcome::CommitConflict { commit_seq: 2 }
        );
        assert!(matches!(l.append_signed(&member, vec![99]).await, Ok(AppendOutcome::Appended { .. })));
        let other = EpochWriter::member(&rainshadow_proto::epoch::EpochKeys::derive(&[4; 32]));
        let forged = other.sign(&[5]);
        assert!(matches!(
            t.append(&l.auth().unwrap(), &e, vec![5], Some(forged)).await,
            Err(TransportError::Server { status: 403, .. })
        ));
        assert!(l.fetch(&MailboxId([9; 32]), 0, 10).await.unwrap().entries.is_empty());
        // Stored under the scoped ID only.
        assert!(t.fetch(&m, 0, 10).await.unwrap().entries.is_empty());

        assert_eq!(l.get_slot(&m).await.unwrap(), None);
        l.put_slot(&m, vec![5]).await.unwrap();
        l.put_slot(&m, vec![6]).await.unwrap();
        assert_eq!(l.get_slot(&m).await.unwrap(), Some(vec![6]));

        // KeyPackage stores are owner-bound (SPEC §6.2).
        let seed = [3u8; 32];
        let device = rainshadow_proto::kpstore::public_key(&seed);
        let ks = rainshadow_proto::kpstore::Store::derive(&Secret32([4; 32]), &rainshadow_proto::ids::MemberId([1; 16]), &device).unwrap();
        let km = ks.keys.mailbox;
        let kps = vec![vec![7], vec![8]];
        let sig = rainshadow_proto::kpstore::sign(&seed, &ks.deposit_message(&kps, Some(&[9])));
        let r = l.kp_deposit(&km, ks.deposit_request(kps.clone(), Some(vec![9]), sig)).await.unwrap();
        assert_eq!((r.count, r.last_resort, r.last_resort_used), (2, true, false));
        let forged = ks.deposit_request(kps, None, rainshadow_proto::kpstore::sign(&[5; 32], b"x"));
        assert!(matches!(l.kp_deposit(&km, forged).await, Err(TransportError::Server { status: 403, .. })));
        assert!(matches!(l.kp_claim(&km, None).await, Err(TransportError::Server { status: 403, .. })));
        assert_eq!(l.kp_claim(&km, Some(&ks.claim)).await.unwrap(), Some(vec![7]));
        let count = |l: Link, ks: rainshadow_proto::kpstore::Store| async move {
            let sig = rainshadow_proto::kpstore::sign(&seed, &ks.count_message());
            l.kp_count(&ks.keys.mailbox, ks.count_request(sig)).await.unwrap()
        };
        assert_eq!(count(l.clone(), ks.clone()).await.count, 1);
        assert_eq!(l.kp_claim(&km, Some(&ks.claim)).await.unwrap(), Some(vec![8]));
        // Empty: the last resort, which stays.
        assert_eq!(l.kp_claim(&km, Some(&ks.claim)).await.unwrap(), Some(vec![9]));
        assert_eq!(l.kp_claim(&km, Some(&ks.claim)).await.unwrap(), Some(vec![9]));
        let r = count(l.clone(), ks.clone()).await;
        assert_eq!((r.count, r.last_resort, r.last_resort_used), (0, true, true));
        // A store from before takes claims without a token.
        t.legacy_kp_deposit(&l.stored(&m), vec![vec![6]]);
        assert_eq!(l.kp_claim(&m, None).await.unwrap(), Some(vec![6]));
        assert_eq!(l.kp_claim(&m, None).await.unwrap(), None);

        // Wrong key, no key, used ticket.
        let bad = Link {
            t: t.clone(),
            scope: Scope::Net { net, key: Some(Secret32([8; 32])) },
        };
        assert!(matches!(bad.append(&m, vec![1]).await, Err(TransportError::Unauthorized)));
        let none = Link {
            t: t.clone(),
            scope: Scope::Net { net, key: None },
        };
        assert!(matches!(none.append(&m, vec![1]).await, Err(TransportError::NoKey)));
        assert!(matches!(t.create_network("nope", [0; 32]).await, Err(TransportError::BadTicket)));
    }

    #[tokio::test]
    async fn mem_rotation_and_invites() {
        let t = Arc::new(MemTransport::new());
        let (k1, k2) = (Secret32([1; 32]), Secret32([2; 32]));
        let net = t.create_network(&t.mint_ticket(), kdf::key_hash(&k1.0)).await.unwrap();
        let link = |k: Secret32| Link {
            t: t.clone(),
            scope: Scope::Net { net, key: Some(k) },
        };
        let m = MailboxId([1; 32]);
        t.rotate_key(&net, &k1, kdf::key_hash(&k2.0)).await.unwrap();
        assert!(link(k1.clone()).append(&m, vec![1]).await.is_ok(), "grace");
        t.advance(api::KEY_GRACE_SECS);
        assert!(link(k1.clone()).append(&m, vec![1]).await.is_err());
        assert!(link(k2.clone()).append(&m, vec![1]).await.is_ok());
        let st = t.key_status(&net, &k1).await.unwrap();
        assert!(!st.valid);

        let inv = MailboxId([3; 32]);
        let ik = Secret32([4; 32]);
        t.register_invite(&net, &k2, &inv, kdf::key_hash(&ik.0), 60).await.unwrap();
        let il = Link {
            t: t.clone(),
            scope: Scope::Invite { key: ik.clone() },
        };
        assert!(il.append(&inv, vec![1]).await.is_ok());
        assert!(il.append(&MailboxId([5; 32]), vec![1]).await.is_err());
        assert_eq!(il.fetch(&inv, 0, 10).await.unwrap().entries.len(), 1);
        t.revoke_invite(&inv, &ik).await.unwrap();
        assert!(il.append(&inv, vec![1]).await.is_err());
    }
}
