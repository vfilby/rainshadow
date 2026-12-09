//! The public client API. This file is the contract between `rookery-core` (implements)
//! and `rookery-tui` (consumes). Signatures are frozen for the POC phase; the core builder
//! fills in bodies and may ADD items, but must report any signature change.
//!
//! # Concurrency model
//! Async (tokio). [`Client`] is a cheap `Clone` handle (internally `Arc<...>`); every
//! method takes `&self`, so the TUI can clone it into spawned tasks. Network work happens
//! (a) in the command methods (send, join, ...) and (b) in a background poller started with
//! [`Client::start`], which fetches all live mailboxes every `poll_interval` and emits
//! [`Event`]s. Command methods also emit events for their own effects (local echo),
//! so a UI can render purely from the event stream plus the query methods.
//!
//! Why async: the transport is HTTP (reqwest), polling must not block input handling,
//! and ratatui + crossterm's `EventStream` compose naturally with `tokio::select!`.
//!
//! # Nomenclature (IRC)
//! * **server** – a `rookery-server` instance (dead-drop relay). Added with [`Client::add_server`].
//! * **network** – an encrypted community (an MLS group); one nick per network.
//! * **channel** – `#name`; open (in the network directory, self-join) or invite-only (`+i`).
//! * **query** – a DM with one other network member.
//! * **buffer** – anything the UI shows as a window: status, network, channel, query.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use rookery_proto::ids::{Fingerprint, MemberId, MsgId};

use crate::transport::Transport;

// ---------------------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------------------

/// Builds a transport for `(server_base_url, write_token)`. Defaults to `HttpTransport`.
pub type TransportFactory = Arc<dyn Fn(&str, &str) -> Arc<dyn Transport> + Send + Sync>;

#[derive(Clone)]
pub struct ClientConfig {
    /// Where all local state lives (SPEC §9). Default: [`ClientConfig::default_data_dir`].
    pub data_dir: PathBuf,
    /// How often the background poller fetches mailboxes. Default 2s.
    pub poll_interval: Duration,
    /// Test hook; `None` = HTTP.
    pub transport_factory: Option<TransportFactory>,
}

impl ClientConfig {
    /// `~/Library/Application Support/rookery` on macOS (`dirs::data_dir()/rookery` elsewhere).
    pub fn default_data_dir() -> PathBuf {
        dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("rookery")
    }

    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            poll_interval: Duration::from_secs(2),
            transport_factory: None,
        }
    }
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self::new(Self::default_data_dir())
    }
}

// ---------------------------------------------------------------------------------------
// Identifiers and views
// ---------------------------------------------------------------------------------------

/// Local handle for a network: the network MLS group's 16-byte group ID.
/// Never sent to a server outside a sealed envelope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NetworkId(pub [u8; 16]);

impl std::fmt::Display for NetworkId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for b in &self.0[..4] {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

/// A UI window.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BufferId {
    /// Client-wide status window (server adds, errors, help).
    Status,
    /// Per-network status window (joins to the network, nick changes, directory notices,
    /// and messages sent to the network group itself).
    Network(NetworkId),
    /// `name` includes the leading `#`, normalized lowercase.
    Channel { network: NetworkId, name: String },
    Query { network: NetworkId, peer: MemberId },
}

impl BufferId {
    pub fn network(&self) -> Option<NetworkId> {
        match self {
            BufferId::Status => None,
            BufferId::Network(n) => Some(*n),
            BufferId::Channel { network, .. } | BufferId::Query { network, .. } => Some(*network),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerEntry {
    /// e.g. `http://127.0.0.1:7878`
    pub url: String,
    pub ttl_secs: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkInfo {
    pub id: NetworkId,
    pub name: String,
    pub server_url: String,
    pub my_member: MemberId,
    pub my_nick: String,
    /// Fingerprint of my per-network signature key (for safety-number comparison).
    pub my_fingerprint: Fingerprint,
    pub i_am_op: bool,
    pub member_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelInfo {
    /// With leading `#`.
    pub name: String,
    pub topic: String,
    /// Invite-only channels are only listed if I am in them.
    pub invite_only: bool,
    pub joined: bool,
    /// Known only for joined channels.
    pub member_count: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub id: MemberId,
    /// Falls back to a short hex of `id` if the member has not set a nick yet.
    pub nick: String,
    /// Network op (`@`).
    pub op: bool,
    pub fingerprint: Fingerprint,
    pub is_me: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BufferInfo {
    pub id: BufferId,
    /// Display title: `status`, network name, `#chan`, or peer nick.
    pub title: String,
    pub topic: Option<String>,
    pub unread: usize,
    /// True for channels with `+i`.
    pub invite_only: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Privmsg,
    /// `/me`
    Action,
    /// Client-generated notice (join/part/topic/nick/system). `id` is None.
    Notice,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reaction {
    pub emoji: String,
    pub nicks: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatLine {
    /// None for notices.
    pub id: Option<MsgId>,
    pub buffer: BufferId,
    pub from: Option<MemberId>,
    /// Sender nick at the time of rendering (or "*" / "--" style marker for notices).
    pub nick: String,
    /// Sender-claimed timestamp (ms since Unix epoch); local time for notices.
    pub ts_ms: u64,
    pub kind: LineKind,
    pub text: String,
    /// IRCv3 `+reply` parent.
    pub reply_to: Option<MsgId>,
    /// Number of direct + indirect replies known (threads).
    pub reply_count: usize,
    pub edited: bool,
    pub reactions: Vec<Reaction>,
    pub mine: bool,
}

// ---------------------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// A new line in a buffer (incoming message, own echo, or notice).
    Line(ChatLine),
    /// An existing line changed (edit, reaction, reply count). Match on `id`.
    LineUpdated(ChatLine),
    /// A buffer appeared (joined channel, new query, joined network).
    BufferOpened(BufferInfo),
    /// A buffer went away (parted, kicked, network left).
    BufferClosed(BufferId),
    /// Topic changed (or learned on join).
    Topic { buffer: BufferId, topic: String, by: Option<String> },
    /// Membership or nicks changed; re-query [`Client::names`].
    MembersChanged(BufferId),
    /// Joining a network via invite link completed.
    NetworkJoined(NetworkInfo),
    /// The network's channel directory changed; re-query [`Client::list_channels`].
    DirectoryChanged(NetworkId),
    /// Informational text for a buffer (e.g. "invite accepted for nick foo").
    Status { buffer: BufferId, text: String },
    /// Something failed in the background (polling, decrypt, commit retry exhausted).
    Error { buffer: Option<BufferId>, text: String },
}

// ---------------------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------------------

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("no such network")]
    NoSuchNetwork,
    #[error("no such buffer")]
    NoSuchBuffer,
    #[error("no such channel {0}")]
    NoSuchChannel(String),
    #[error("no such nick {0}")]
    NoSuchNick(String),
    #[error("no server configured; use /server add <url> <token>")]
    NoServer,
    #[error("not permitted: {0}")]
    NotPermitted(String),
    #[error("message id prefix {0:?} is ambiguous")]
    AmbiguousMsgId(String),
    #[error("no message matches {0:?}")]
    NoSuchMsgId(String),
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error("peer has no key packages available (they must come online)")]
    NoKeyPackages,
    #[error("transport: {0}")]
    Transport(#[from] crate::transport::TransportError),
    #[error("protocol: {0}")]
    Proto(#[from] rookery_proto::ProtoError),
    #[error("mls: {0}")]
    Mls(String),
    #[error("storage: {0}")]
    Storage(String),
}

pub type Result<T> = std::result::Result<T, ClientError>;

// ---------------------------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------------------------

/// Cheap-to-clone handle to the client engine.
#[derive(Clone)]
pub struct Client {
    #[allow(dead_code)]
    pub(crate) inner: Arc<()>, // core builder: replace with real shared state
}

impl Client {
    // ----- lifecycle -----

    /// Open (or create) local state in `config.data_dir`. Does no network I/O.
    pub async fn open(config: ClientConfig) -> Result<Client> {
        let _ = config;
        todo!("core builder")
    }

    /// Subscribe to events. Multiple subscribers allowed (tokio broadcast; lagging
    /// receivers drop old events and should re-query state).
    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<Event> {
        todo!("core builder")
    }

    /// Start the background poller (idempotent). Polls every `poll_interval`.
    pub fn start(&self) {
        todo!("core builder")
    }

    /// One full poll pass over every live mailbox; returns the events it produced (they are
    /// also broadcast). Used by tests and by "/poll" in the TUI.
    pub async fn poll_once(&self) -> Result<Vec<Event>> {
        todo!("core builder")
    }

    /// Persist everything and stop the poller.
    pub async fn shutdown(&self) -> Result<()> {
        todo!("core builder")
    }

    // ----- servers (/server) -----

    /// `/server add <url> <token>`: verify via `GET /v0/info` and remember.
    pub async fn add_server(&self, url: &str, write_token: &str) -> Result<ServerEntry> {
        let _ = (url, write_token);
        todo!("core builder")
    }

    pub async fn servers(&self) -> Vec<ServerEntry> {
        todo!("core builder")
    }

    // ----- networks (/network) -----

    /// `/network create <name>`: new network group on `server_url` (or the only/first
    /// configured server if None). I become its first op with nick `nick`.
    pub async fn create_network(
        &self,
        server_url: Option<&str>,
        name: &str,
        nick: &str,
    ) -> Result<NetworkId> {
        let _ = (server_url, name, nick);
        todo!("core builder")
    }

    /// `/network invite`: create a single-use invite and return the `rookery://` link.
    /// Ops only. My client auto-accepts the first JoinRequest on it while I'm online.
    pub async fn create_invite(&self, network: NetworkId) -> Result<String> {
        let _ = network;
        todo!("core builder")
    }

    /// `/network join <link> <nick>`: post a JoinRequest. Completes asynchronously:
    /// [`Event::NetworkJoined`] fires once the inviter's Welcome arrives.
    pub async fn join_network(&self, link: &str, nick: &str) -> Result<()> {
        let _ = (link, nick);
        todo!("core builder")
    }

    pub async fn networks(&self) -> Vec<NetworkInfo> {
        todo!("core builder")
    }

    /// `/nick <nick>` in a network.
    pub async fn set_nick(&self, network: NetworkId, nick: &str) -> Result<()> {
        let _ = (network, nick);
        todo!("core builder")
    }

    /// `/op <nick>` / `/deop <nick>`. Ops only.
    pub async fn set_op(&self, network: NetworkId, nick: &str, grant: bool) -> Result<()> {
        let _ = (network, nick, grant);
        todo!("core builder")
    }

    // ----- channels -----

    /// `/list`: open channels from the network directory plus invite-only channels I'm in.
    pub async fn list_channels(&self, network: NetworkId) -> Result<Vec<ChannelInfo>> {
        let _ = network;
        todo!("core builder")
    }

    /// Create a channel; I become its first member. Open channels are announced in the
    /// network directory (POC: any network member may create one); `invite_only` (`+i`)
    /// channels are never announced. Errors if an open channel of that name exists.
    pub async fn create_channel(
        &self,
        network: NetworkId,
        name: &str,
        invite_only: bool,
    ) -> Result<BufferId> {
        let _ = (network, name, invite_only);
        todo!("core builder")
    }

    /// Join an existing open channel from the directory (MLS external commit).
    /// Errors with `NoSuchChannel` if it's not in the directory. (The TUI's `/join`
    /// calls `create_channel` in that case.)
    pub async fn join_channel(&self, network: NetworkId, name: &str) -> Result<BufferId> {
        let _ = (network, name);
        todo!("core builder")
    }

    /// `/invite <nick> [#chan]`: add a network member to a channel I'm in (claims one of
    /// their key packages, commits an Add, delivers the Welcome to their inbox).
    pub async fn invite(&self, channel: &BufferId, nick: &str) -> Result<()> {
        let _ = (channel, nick);
        todo!("core builder")
    }

    /// `/part [reason]`: leave a channel or close a query.
    pub async fn part(&self, buffer: &BufferId, reason: Option<&str>) -> Result<()> {
        let _ = (buffer, reason);
        todo!("core builder")
    }

    /// `/topic <text>`.
    pub async fn set_topic(&self, channel: &BufferId, topic: &str) -> Result<()> {
        let _ = (channel, topic);
        todo!("core builder")
    }

    // ----- queries -----

    /// `/query <nick>`: open (or return the existing) DM buffer with a network member.
    pub async fn open_query(&self, network: NetworkId, nick: &str) -> Result<BufferId> {
        let _ = (network, nick);
        todo!("core builder")
    }

    // ----- messages -----

    /// PRIVMSG to a buffer (network, channel or query). `reply_to` sets `+reply`.
    pub async fn send(
        &self,
        buffer: &BufferId,
        text: &str,
        reply_to: Option<MsgId>,
    ) -> Result<MsgId> {
        let _ = (buffer, text, reply_to);
        todo!("core builder")
    }

    /// `/me <text>`.
    pub async fn send_action(
        &self,
        buffer: &BufferId,
        text: &str,
        reply_to: Option<MsgId>,
    ) -> Result<MsgId> {
        let _ = (buffer, text, reply_to);
        todo!("core builder")
    }

    /// `/edit <msgid-prefix> <text>`: only my own messages.
    pub async fn edit(&self, buffer: &BufferId, target: MsgId, text: &str) -> Result<()> {
        let _ = (buffer, target, text);
        todo!("core builder")
    }

    /// `/react <msgid-prefix> <emoji>` (toggle via `remove`).
    pub async fn react(
        &self,
        buffer: &BufferId,
        target: MsgId,
        emoji: &str,
        remove: bool,
    ) -> Result<()> {
        let _ = (buffer, target, emoji, remove);
        todo!("core builder")
    }

    // ----- queries over local state -----

    pub async fn buffers(&self) -> Vec<BufferInfo> {
        todo!("core builder")
    }

    /// `/names`: members of a channel/query/network buffer.
    pub async fn names(&self, buffer: &BufferId) -> Result<Vec<Member>> {
        let _ = buffer;
        todo!("core builder")
    }

    /// `/whois <nick>`.
    pub async fn whois(&self, network: NetworkId, nick: &str) -> Result<Member> {
        let _ = (network, nick);
        todo!("core builder")
    }

    /// Last `limit` lines of a buffer, oldest first.
    pub async fn history(&self, buffer: &BufferId, limit: usize) -> Result<Vec<ChatLine>> {
        let _ = (buffer, limit);
        todo!("core builder")
    }

    /// `/thread <msgid-prefix>`: the root plus all transitive replies, oldest first.
    pub async fn thread(&self, buffer: &BufferId, root: MsgId) -> Result<Vec<ChatLine>> {
        let _ = (buffer, root);
        todo!("core builder")
    }

    /// Resolve a hex prefix (≥ 4 chars) to a message id in a buffer.
    pub async fn resolve_msgid(&self, buffer: &BufferId, hex_prefix: &str) -> Result<MsgId> {
        let _ = (buffer, hex_prefix);
        todo!("core builder")
    }
}
