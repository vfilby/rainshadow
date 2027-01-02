//! The public client API. This file is the contract between `rainshadow-core` (implements)
//! and `rainshadow-tui` (consumes). Signatures are frozen for the POC phase; the core builder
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
//! * **server** – a `rainshadow-server` instance (dead-drop relay). Used implicitly: a
//!   creation link ([`Client::create_network`]) or an invite link ([`Client::join_network`])
//!   names it.
//! * **network** – an encrypted community (an MLS group); one nick per network.
//! * **channel** – `#name`; open (in the network directory, self-join) or closed (not listed,
//!   invitation by a member only; `+i` in IRC terms).
//! * **query** – a DM with one other network member.
//! * **buffer** – anything the UI shows as a window: status, network, channel, query.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use rainshadow_proto::ids::{Fingerprint, MemberId, MsgId};

use crate::transport::Transport;

// ---------------------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------------------

/// Builds a transport for a server base URL. Defaults to `HttpTransport`.
pub type TransportFactory = Arc<dyn Fn(&str) -> Arc<dyn Transport> + Send + Sync>;

#[derive(Clone)]
pub struct ClientConfig {
    /// Where all local state lives (SPEC §9). Default: [`ClientConfig::default_data_dir`].
    pub data_dir: PathBuf,
    /// How often the background poller fetches mailboxes. Default 2s.
    pub poll_interval: Duration,
    /// Test hook; `None` = HTTP.
    pub transport_factory: Option<TransportFactory>,
    /// Data key of an encrypted data dir, from [`crate::atrest::unlock`] (passcode) or
    /// [`crate::atrest::unlock_with_keychain_key`]. Required iff the dir is encrypted
    /// (check with [`crate::atrest::inspect`] first); opening fails with
    /// [`ClientError::Encrypted`] otherwise.
    pub data_key: Option<crate::atrest::DataKey>,
    /// Argon2id cost for passcodes set through this client. Default
    /// [`crate::atrest::KdfParams::DEFAULT`]; tests lower it.
    pub kdf_params: crate::atrest::KdfParams,
    /// Relays this client will post wakes to (SPEC §8.9). Caps naming any other relay are
    /// ignored. The relay in this device's own [`crate::push::PushSettings`] is always
    /// allowed. Default: `RAINSHADOW_PUSH_RELAYS` ([`crate::push::relays_from_env`]).
    pub push_relays: Vec<String>,
    /// Each wake waits a random 0..this before going out, so the relay sees a group's
    /// wakes spread out rather than as one burst. Default 3 s; tests use zero.
    pub wake_jitter: Duration,
    /// Test hook; `None` = [`crate::push::HttpWakeSink`].
    pub wake_sink: Option<Arc<dyn crate::push::WakeSink>>,
    /// Where to remember, outside the data dir, that it is encrypted and how far its
    /// rollback counter got (SPEC §9.1, #28). `None`: a whole-dir rollback or a planted
    /// plaintext dir isn't caught. Apps pass the Keychain or a [`crate::atrest::FileAnchor`].
    pub at_rest_anchor: Option<Arc<dyn crate::atrest::AtRestAnchor>>,
    /// This client is a bot (SPEC §8.13): it says so on every network it is on, with this
    /// description (may be empty), and members see it marked as one. `None` for people.
    pub bot: Option<String>,
}

impl ClientConfig {
    /// `~/Library/Application Support/rainshadow` on macOS (`dirs::data_dir()/rainshadow` elsewhere).
    pub fn default_data_dir() -> PathBuf {
        dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("rainshadow")
    }

    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            poll_interval: Duration::from_secs(2),
            transport_factory: None,
            data_key: None,
            kdf_params: crate::atrest::KdfParams::DEFAULT,
            push_relays: crate::push::relays_from_env(),
            wake_jitter: Duration::from_secs(3),
            wake_sink: None,
            at_rest_anchor: None,
            bot: None,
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

/// Local handle for a channel: its MLS group ID (16 bytes). A channel *is* its group;
/// its name is only a label, and several channels may share one (SPEC §8.2a). Never sent to
/// a server outside a sealed envelope. Show [`BufferInfo::title`] (the display name), never
/// this.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ChannelId(pub [u8; 16]);

impl ChannelId {
    pub fn from_slice(b: &[u8]) -> Option<Self> {
        Some(Self(b.try_into().ok()?))
    }

    /// 32 lowercase hex characters.
    pub fn to_hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn from_hex(s: &str) -> Option<Self> {
        if s.len() != 32 || !s.is_ascii() {
            return None;
        }
        let mut out = [0u8; 16];
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
        }
        Some(Self(out))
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
    /// A channel, by its group ID (never its name). Its name is in [`BufferInfo::title`];
    /// turn typed `#name` / `#name~tag` into one with [`Client::resolve_channel`].
    Channel { network: NetworkId, id: ChannelId },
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
    /// The server's release (`X.Y.Z`), once learned from `GET /v2/info`. Every build on main
    /// is a release of everything, so a server older than the newest release needs updating.
    pub version: Option<String>,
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
    /// The network's place in my order (SPEC §8.10), from 0.
    pub sort: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelInfo {
    /// The label name, with leading `#` (what `/join` takes for an open channel).
    pub name: String,
    /// What to show: `name` for open channels, `#name~tag` for closed ones (SPEC §8.2a).
    pub display: String,
    /// My buffer for it, if I'm in this very channel.
    pub buffer: Option<BufferId>,
    pub topic: String,
    /// Closed channels are only listed if I am in them (and only to me).
    pub closed: bool,
    pub joined: bool,
    /// Known only for joined channels.
    pub member_count: Option<usize>,
    /// I created it (listed channels only): I may kick here even without op.
    pub i_created: bool,
    /// Listed, but joined only by invitation (SPEC §8.1a). Always false for closed ones.
    pub invite_only: bool,
    /// Sidebar group the channel is filed under (listed channels only).
    pub group: Option<String>,
    /// I may rename it, change its mode and group: I created it or I'm a network op,
    /// and I'm in it (listed channels only).
    pub can_manage: bool,
}

/// A webhook of a channel (SPEC §8.12), from [`Client::hooks`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HookInfo {
    /// Shown as the sender of its entries.
    pub name: String,
    /// The hook ID, base64url.
    pub id: String,
    /// The hook link for a sealer, on the device that made the hook (the link holds the
    /// attestation seed, which never went to the channel). A bearer capability: whoever
    /// holds it can post here.
    pub link: Option<String>,
    /// Who made it, as shown now.
    pub created_by: String,
    pub mine: bool,
    /// Times its delegated key was rotated (after removals).
    pub rotations: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub id: MemberId,
    /// Falls back to a short hex of `id` if the member has not set a nick yet.
    pub nick: String,
    /// Network op (`@`).
    pub op: bool,
    /// One fingerprint for the person: over all of their device keys (SPEC §3.2); with one
    /// device, that device's key fingerprint.
    pub fingerprint: Fingerprint,
    /// Each of their devices' key fingerprints.
    pub devices: Vec<Fingerprint>,
    pub is_me: bool,
    /// C18: my local compared mark for them (never for me).
    pub compared: Compared,
    /// SPEC §8.13: they said they are a bot, with this description (may be empty). Whoever
    /// runs a bot's gateway can read every channel it is in. `None`: no such claim.
    pub bot: Option<String>,
    /// SPEC §8.14: the ID of their picture ([`Client::avatar_image`]); `None` for the
    /// default one.
    pub avatar: Option<String>,
}

/// One of my devices on a network (SPEC §3.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    pub name: String,
    pub fingerprint: Fingerprint,
    pub this_device: bool,
}

/// Account recovery (SPEC §3.3), as a UI shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryStatus {
    /// A recovery key exists for this account (this device knows its public half).
    pub set_up: bool,
    /// When it was set up (ms since the epoch), if known.
    pub set_up_ms: Option<u64>,
    /// New bindings ask for the key to remove a device.
    pub gating: bool,
    /// The key is held in memory for a while after being typed; nothing to type again.
    pub key_cached: bool,
    pub networks: Vec<NetworkRecovery>,
    /// Not set up, not declined, and on a network: UIs should offer to set it up (SPEC §3.3).
    pub suggested: bool,
}

/// Recovery on one network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkRecovery {
    pub network: NetworkId,
    pub name: String,
    /// My recovery key protects my identity here (a binding is in the network log).
    pub bound: bool,
    /// Removing one of my devices here takes the key.
    pub gating: bool,
    /// Members whose client doesn't know about recovery yet: until they update, no binding
    /// can be published here.
    pub waiting_on: Vec<String>,
}

/// History one of my other devices gets from this one (SPEC §8.10), per network and device:
/// from admitting it there (it will ask) to the end of the upload. Kept for this run only.
/// A UI that just linked a device shows these, so nobody quits before the history is out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryTransfer {
    pub network: NetworkId,
    /// What I call the asking device (its made-up name until it is named).
    pub device: String,
    /// The asking device's fingerprint on this network (as in [`DeviceInfo`]).
    pub fingerprint: Fingerprint,
    pub state: HistoryTransferState,
    /// The last failure: kept while the upload is retried, and for good once `Failed`.
    pub error: Option<String>,
    /// When `state` last changed (ms since the epoch).
    pub at_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryTransferState {
    /// I just admitted this device here; its request hasn't arrived yet.
    Expected,
    /// It asked; I answer at the end of my next poll pass.
    Pending,
    /// Building and uploading the bundle.
    Uploading,
    /// The bundle is on the server and the device has been told where.
    Done,
    /// Given up (`error` says why). The device can ask again with `/device history`.
    Failed,
}

impl HistoryTransferState {
    /// Still owed: quitting now leaves the other device waiting.
    pub fn is_open(self) -> bool {
        matches!(self, Self::Expected | Self::Pending | Self::Uploading)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BufferInfo {
    pub id: BufferId,
    /// Display title: `status`, network name, `#chan` (`#chan~tag` if closed), or peer nick.
    pub title: String,
    pub topic: Option<String>,
    pub unread: usize,
    /// True for closed channels (not in the directory, invitation only).
    pub closed: bool,
    /// Listed channel that is joined only by invitation (SPEC §8.1a).
    pub invite_only: bool,
    /// Sidebar group of a listed channel (set by its creator or an op); `None` = ungrouped.
    pub group: Option<String>,
    /// The sidebar section I see a channel under (SPEC §8.10): my own layout, else its
    /// shared `group`. `None`: the unnamed section at the top (and for other buffers).
    pub section: Option<String>,
    /// A channel's place in its network's sidebar, from 0: sort a network's channels by it
    /// (sections come out contiguous, in my order). 0 for other buffers.
    pub sort: u32,
    /// Unread lines that mention me (see [`ChatLine::mentions_me`]); every unread line in
    /// a query counts. Reset by [`Client::mark_read`].
    pub mentions: usize,
    /// Timestamp (ms since epoch) of the newest line in the buffer; 0 if empty.
    pub last_activity_ms: u64,
    /// C14/C17: unseen lines that need me ([`ForYouReason`]); 0 for quiet buffers. Followed
    /// threads' replies count until the thread is read ([`Client::mark_thread_read`]).
    pub for_you: usize,
    /// C17: how loud this buffer is.
    pub notify: NotifyLevel,
    /// C14: the read position, persisted across restarts.
    pub read: ReadPosition,
}

/// One page of history, oldest first. See [`Client::history_before`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryPage {
    pub lines: Vec<ChatLine>,
    /// Pass back as `before` to get the next older page; `None` = start of history.
    pub before: Option<u64>,
}

/// A network join waiting for the inviter's client to admit me.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingJoinInfo {
    /// Opaque handle for [`Client::cancel_join`] (16 hex chars; not the invite secret).
    pub id: String,
    pub server_url: String,
    /// Fingerprint of the inviter's key, from the link.
    pub inviter_fingerprint: Fingerprint,
    pub nick: String,
    /// When the join request was sent (ms since epoch; 0 if unknown).
    pub since_ms: u64,
    /// Adding this device with a device link: the confirmation code to type on the
    /// linking device, once it has answered (SPEC §3.2).
    pub link_code: Option<String>,
}

/// A mailbox in dev mode (SPEC §10.1): the inner ID clients use, the ID the server stores
/// it under (both base64url), and my cursor in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevMailbox {
    pub inner: String,
    pub stored: String,
    pub cursor: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevMember {
    /// Member ID, hex.
    pub member: String,
    pub nick: String,
    /// Grouped fingerprint (`abcd 1234 …`).
    pub fingerprint: String,
    pub op: bool,
    pub me: bool,
}

/// A channel or query in dev mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevGroup {
    pub buffer: BufferId,
    pub title: String,
    /// "channel", "closed channel" or "query".
    pub kind: String,
    /// MLS group ID, hex.
    pub group_id: String,
    pub epoch: u64,
    pub members: usize,
    pub mailbox: DevMailbox,
    /// The previous epoch's mailbox while it is still polled.
    pub prev_mailbox: Option<DevMailbox>,
    /// Open channels: the join slot at the current generation.
    pub join_slot: Option<DevMailbox>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevInvite {
    pub id: String,
    pub mailbox: String,
    pub created_ms: u64,
    pub expires_ms: u64,
}

/// Everything dev mode shows about one network (SPEC §10.1). Never contains secrets: the
/// write key appears only as a short ID of its hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevNetworkInfo {
    /// Local network ID (the network's MLS group ID), hex.
    pub network_id: String,
    pub name: String,
    pub server_url: String,
    /// The network's ID on the server, base64url (empty while joining).
    pub server_network: String,
    /// Generation of the network secret and write key (SPEC §7.4).
    pub generation: u32,
    /// The network group's MLS epoch.
    pub epoch: u64,
    pub my_member: String,
    pub my_fingerprint: String,
    /// First 8 bytes of the write key's hash, hex (empty while joining).
    pub write_key_id: String,
    /// The current key's registration on the server is confirmed.
    pub key_registered: bool,
    pub network_mailbox: DevMailbox,
    pub prev_network_mailbox: Option<DevMailbox>,
    pub welcome_inbox: Option<DevMailbox>,
    /// The previous generation's Welcome inbox, while it is still polled.
    pub prev_welcome_inbox: Option<DevMailbox>,
    pub kp_store: Option<DevMailbox>,
    /// Unused invites.
    pub invites: Vec<DevInvite>,
    pub members: Vec<DevMember>,
    pub groups: Vec<DevGroup>,
}

/// An invite link I created for a network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InviteInfo {
    /// Opaque handle for [`Client::revoke_invite`] (16 hex chars; not the invite secret).
    pub id: String,
    /// ms since epoch; 0 if unknown (invites created before this field existed).
    pub created_ms: u64,
    /// A join request on it was admitted; used invites can't be revoked.
    pub used: bool,
    /// C20: who it's for, as I noted it (local only; never in the link or sent anywhere).
    pub note: Option<String>,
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
    /// Mentions my current nick in that network (case-insensitive, word boundary), or is
    /// any incoming line in a query. Never true for my own lines or notices.
    pub mentions_me: bool,
    /// Position in the buffer's local history (0 = oldest). Stable; use it to dedupe and
    /// as the `before` cursor for [`Client::history_before`].
    pub seq: u64,
    /// Delivery state of my own messages: `Pending` while queued in the outbox (server
    /// offline), `Failed` if delivery was given up. Always `Sent` for others' lines and
    /// notices. A change arrives as [`Event::LineUpdated`].
    pub state: LineState,
    /// A shared file (SPEC §8.8); `text` is then its caption (may be empty). Get the bytes
    /// with [`Client::fetch_file`] or [`Client::save_file`].
    pub file: Option<FileInfo>,
    /// C16: set on membership notices (seams): who joined or left, who did it and why.
    /// `text` stays the same human-readable notice as before.
    pub change: Option<MemberChange>,
    /// C14/C17: why this line needs me, while it is unseen (after the read position, or in
    /// a followed thread not read yet). `None` once seen, for my own lines and notices, and
    /// in quiet buffers. A new `Event::Line` with `Some` is what deserves a notification.
    pub for_you: Option<ForYouReason>,
}

/// A file attached to a line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileInfo {
    /// Sanitized: no path separators, control or bidi characters; safe to save under.
    pub name: String,
    /// The sender's claimed media type. Don't render by it: sniff the bytes
    /// ([`rainshadow_proto::files::sniff_image`]).
    pub mime: String,
    pub size: u64,
    /// The bytes are kept locally (sent by me or opened before): fetching needs no server.
    pub cached: bool,
}

/// Delivery state of a line (see [`ChatLine::state`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum LineState {
    #[default]
    Sent,
    /// Queued in the outbox; sent automatically when the server is reachable again.
    Pending,
    /// Not delivered and not retried; the reason is display-ready.
    Failed(String),
}

/// A message waiting in the outbox ([`Client::outbox`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingInfo {
    /// Message id of the queued message. For a say/action this is the pending line's id.
    pub id: MsgId,
    pub buffer: BufferId,
    /// Short display text ("hello", "/me waves", "edit: …", "react 👍", "topic: …").
    pub preview: String,
    pub created_ms: u64,
    pub attempts: u32,
    /// Last transient error (display-ready), if any attempt failed.
    pub last_error: Option<String>,
}

/// Reachability of one configured server ([`Client::connectivity`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerConnectivity {
    pub url: String,
    pub online: bool,
    /// When the current online/offline state began (ms since Unix epoch).
    pub since_ms: u64,
    pub last_ok_ms: Option<u64>,
    /// Outbox entries waiting for this server.
    pub queued: usize,
    /// While offline: when the next reconnect probe is due (ms since Unix epoch).
    pub next_retry_ms: Option<u64>,
}

// ---------------------------------------------------------------------------------------
// Phase R (REDESIGN §11, C14–C21): local-only state. Nothing here is ever sent to a server
// or another member; it lives in the data dir's `local.json` (encrypted at rest like the
// rest of local state) and a data dir from before it starts with all of it empty.
// ---------------------------------------------------------------------------------------

/// C14: how far a buffer has been read, on this device only. Nobody is told.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReadPosition {
    /// Lines with a [`ChatLine::seq`] below this were read; the unread divider goes above
    /// the first line from here on that isn't mine.
    pub seq: u64,
    /// Local time (ms) of the last [`Client::mark_read`]: "since you stepped away at …"
    /// while there are unread lines. 0 = never.
    pub at_ms: u64,
    /// `seq` and `at_ms` as they were before the last `mark_read` that passed unread lines.
    /// A UI that marks a buffer read as it opens it draws the divider at `prev_seq` with
    /// "N new since `prev_at_ms`" until the user moves on.
    pub prev_seq: u64,
    pub prev_at_ms: u64,
}

/// C17: how loud a buffer is (`/notify all|you|quiet`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum NotifyLevel {
    /// Every new line is worth a notification. The default for queries and channels.
    #[default]
    All,
    /// Only for-you lines (mentions, highlights, replies to me, followed threads) are loud;
    /// ordinary unread lines still show a dot. The default for network and status buffers.
    ForYou,
    /// Nothing is loud and nothing counts as for you; the buffer shows in catch-up as a
    /// count only.
    Quiet,
}

/// C14/C15/C17: why a line needs me.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ForYouReason {
    /// A line from the other person in a query.
    Direct,
    /// Mentions my nick (word boundary, case-insensitive).
    Mention,
    /// Contains one of my highlight words for that network (the word as I added it).
    Highlight(String),
    /// A reply to a line of mine.
    ReplyToMe,
    /// A new reply in a thread I follow.
    FollowedThread { root: MsgId },
}

/// A line that needs me, with the reason ([`Client::catch_up`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForYouItem {
    pub line: ChatLine,
    pub reason: ForYouReason,
}

/// C14: what is new in one buffer since a read position ([`Client::since`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BufferCatchUp {
    pub buffer: BufferInfo,
    /// The position counted from (the buffer's read position unless one was given).
    pub since_seq: u64,
    /// When that position was set (ms, local); 0 if unknown.
    pub since_ms: u64,
    /// Lines from others after `since_seq` (my own lines and notices don't count).
    pub new_lines: usize,
    /// The newest lines after `since_seq` (at most the limit asked for), oldest first,
    /// notices and my own lines included. Empty for quiet buffers in [`Client::catch_up`].
    pub lines: Vec<ChatLine>,
    /// More lines after `since_seq` than `lines` holds.
    pub more: bool,
}

/// C14: everything new, for the Catch-up view and the TUI's hotlist ([`Client::catch_up`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CatchUp {
    /// Buffers with something after their read position (lines from others, or notices),
    /// newest activity first.
    pub buffers: Vec<BufferCatchUp>,
    /// Every line that needs me and hasn't been seen, newest first, across buffers.
    pub for_you: Vec<ForYouItem>,
}

/// C15: one thread in a buffer ([`Client::thread_summaries`], [`Event::ThreadUpdated`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadSummary {
    pub buffer: BufferId,
    /// The thread's first line (the topmost ancestor in local history).
    pub root: MsgId,
    /// Direct and indirect replies known locally.
    pub replies: usize,
    /// Nicks of everyone who replied, in order of their first reply, each once.
    pub repliers: Vec<String>,
    /// Time of the newest reply (sender-claimed, ms); 0 if none.
    pub last_reply_ms: u64,
    /// Replies from others not seen yet: since the thread was last read
    /// ([`Client::mark_thread_read`]) if I follow it, else since the buffer's read position.
    pub new_replies: usize,
    pub following: bool,
}

/// C16: what a membership seam says happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MemberChangeKind {
    /// `actor` made the channel (or network); `member` is them.
    Created,
    /// `member` joined on their own (an open channel, or the network by invite link).
    Joined,
    /// `actor` added `member` (channel invite).
    Added,
    /// `member` asked to leave (`/part`); they can still read until the removal commit
    /// lands, when this line settles into [`MemberChangeKind::Left`] ([`Event::SeamUpdated`]).
    Leaving,
    /// `member` is out.
    Left,
    /// `member` is no longer on the network and is being taken out of this channel by the
    /// cascade (SPEC §7.4); they can still read until that commit lands, when this line
    /// settles into [`MemberChangeKind::Removed`] ([`Event::SeamUpdated`]).
    Removing,
    /// `actor` (if known) removed `member`.
    Removed,
}

/// C16: a membership change, carried by its notice line ([`ChatLine::change`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberChange {
    pub kind: MemberChangeKind,
    /// Who joined/left; `None` only if unknown.
    pub member: Option<MemberId>,
    /// Their nick when it happened.
    pub nick: String,
    /// `member` is me.
    pub me: bool,
    /// Who did it, as the verified commit states it (`None` when it was the member on their
    /// own, or nobody in particular: the cascade).
    pub actor: Option<MemberId>,
    pub actor_nick: Option<String>,
    /// The leaver's part reason, my own kick reason, or why (e.g. "no longer on the
    /// network"). Never taken from chat text.
    pub reason: Option<String>,
    /// How many members can read from this line on, when known exactly (the group's size
    /// after the change); `None` while in progress or when unknown.
    pub can_read: Option<usize>,
}

impl MemberChange {
    /// The change hasn't landed yet ([`MemberChangeKind::Leaving`] / [`MemberChangeKind::Removing`]).
    pub fn in_progress(&self) -> bool {
        matches!(self.kind, MemberChangeKind::Leaving | MemberChangeKind::Removing)
    }
}

/// C18: whether I compared a member's fingerprint with them (out of band), on this device.
/// Never say "verified" or "trusted" for this in UI copy: it is only as good as the
/// comparison.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Compared {
    #[default]
    Never,
    /// Compared on `at_ms` (local), and the key is still the one I compared.
    Yes { at_ms: u64 },
    /// I compared someone of this nick (or this member) on `at_ms`, but the key is not the
    /// one I compared (a re-join gives a new key). Say so loudly; compare again.
    KeyChanged { at_ms: u64 },
}

/// C18: a local compared mark ([`Client::compared_marks`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComparedMark {
    pub network: NetworkId,
    pub member: MemberId,
    /// Their nick when I compared.
    pub nick: String,
    pub fingerprint: Fingerprint,
    pub at_ms: u64,
}

/// C21: what happened to a line on its way ([`Client::message_path`]), for the path popover
/// and the TUI's `/why`. All of it is local knowledge; rainshadow can't know who read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessagePath {
    pub id: MsgId,
    pub buffer: BufferId,
    pub mine: bool,
    pub state: LineState,
    /// Sender-claimed write time (ms).
    pub written_ms: u64,
    /// My lines: when it was sealed and the server accepted it (ms, local); `None` while
    /// queued or failed, for others' lines, and for my lines from before this was recorded.
    pub sent_ms: Option<u64>,
    /// The server holding it.
    pub server_url: String,
    /// How long that server keeps it (its TTL).
    pub ttl_secs: u64,
    /// When the server drops it: `sent_ms` (else `written_ms`, approximately) + TTL.
    pub held_until_ms: u64,
    /// Who it was sealed for: the group's members in the epoch it was sealed in, as far as
    /// this device knows.
    pub sealed_for: SealedFor,
}

/// C21: who a message was sealed for ([`MessagePath::sealed_for`]). Names are display nicks
/// of everyone but me, sorted; I was always one of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SealedFor {
    /// Recorded on this device as it sealed or opened the message: exact.
    Recorded(Vec<String>),
    /// Not recorded here (older history, a line synced from another device, a message from
    /// a past epoch): worked out backwards from today's members through the `changes` joins
    /// and leaves this device's history shows since. A guess, not a record.
    Estimated { names: Vec<String>, changes: usize },
    /// Not recorded, and this history can't account for every change since.
    Unknown,
    /// Not sealed yet: queued or failed.
    NotSealed,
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
    /// A channel was renamed: `from` no longer exists, `to` is the same buffer under its
    /// new name (history, unread counts and queued messages moved with it).
    BufferRenamed { from: BufferId, to: BufferInfo },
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
    /// A buffer's unread/mention counts, topic, title or last activity changed.
    BufferUpdated(BufferInfo),
    /// A network's name, my nick/op status or member count changed.
    NetworkUpdated(NetworkInfo),
    /// I left (or was removed from) a network; its buffers were closed first.
    NetworkLeft(NetworkId),
    /// Reachability of a server changed (emitted on change only, from the poller).
    /// Superseded by [`Event::Connectivity`], which UIs should prefer; still emitted.
    ServerStatus { url: String, reachable: bool, last_ok_ms: Option<u64> },
    /// A server went offline or came back, or the number of queued outbox messages for it
    /// changed. Drives the "offline" banner: show it while any server is `online: false`.
    Connectivity { server_url: String, online: bool, since_ms: u64, queued: usize },
    /// A server's release or retention changed (learned from `GET /v2/info`: when it is
    /// first used, when it comes back, and about once an hour). Replace the entry with the
    /// same `url`; [`Client::servers`] has the whole list.
    ServerUpdated(ServerEntry),
    /// A line was removed from local history for good ([`Client::discard_pending`]).
    /// Drop it from the view; it will not appear in any history, search or thread again.
    LineRemoved { buffer: BufferId, id: MsgId },
    /// C16: an in-progress seam (no `id`) settled in place: replace the line with the same
    /// `buffer` and `seq`. Its `change` went from `Leaving`/`Removing` to `Left`/`Removed`.
    SeamUpdated(ChatLine),
    /// C15: a thread's follow state, reply count or new-reply count changed (follow,
    /// unfollow, mark read, or a new reply in a thread I follow).
    ThreadUpdated(ThreadSummary),
    /// C18: someone whose fingerprint I compared now has a different key (same member, or
    /// a member claiming the nick I compared). A notice also goes to the network buffer.
    ComparedKeyChanged { network: NetworkId, member: MemberId, nick: String, compared_ms: u64 },
    /// SPEC §8.9: the set of notify keys (what opens previews) or the rosters that check
    /// previews' signatures changed. Re-read [`Client::push_notify_keys`] and
    /// [`Client::push_rosters`] and hand them to the notification extension.
    PushKeysChanged,
    /// Earlier lines were merged into this buffer's history (from my other device, SPEC
    /// §8.10): reload it with [`Client::history`].
    HistoryChanged(BufferId),
    /// History owed to one of my other devices changed state (SPEC §8.10): it was admitted,
    /// asked, is being sent, got it, or the upload failed. Replace the entry with the same
    /// `network` and `fingerprint`; [`Client::history_transfers`] has the whole list.
    HistoryTransfer(HistoryTransfer),
    /// On a linking device: a device asked to be added as me on one of my device links and
    /// waits for its confirmation code (SPEC §3.2). Ask the user to type the code the new
    /// device shows ([`Client::confirm_device_link`]); [`Client::device_link_requests`] has
    /// the whole list.
    DeviceLinkRequest(DeviceLinkRequestInfo),
    /// On a new device: the confirmation code to type on the linking device (also in
    /// [`Client::pending_joins`]).
    DeviceLinkCode { code: String, inviter_fingerprint: Fingerprint },
    /// I created or joined a network without a recovery key set up (SPEC §3.3): offer to
    /// set one up now ([`Client::recovery_setup`]), with a way to decline
    /// ([`Client::skip_recovery`]). [`RecoveryStatus::suggested`] says the same.
    RecoverySuggested,
    /// Someone was admitted on one of my invite links (SPEC §7.2). The one moment the
    /// inviter is sure to be looking: show both fingerprints and ask them to compare with
    /// the person out loud, then [`Client::mark_compared`]. A notice with the same
    /// fingerprints also goes to the network buffer, so it can be found again later.
    InviteAdmitted(InviteAdmittedInfo),
    /// SPEC §8.13: a bot's activity line in a channel or query was set, changed or cleared
    /// (`text: None`). Show the latest per (`buffer`, `member`) beside the composer, or in
    /// the thread's panel when `thread` is set; [`Client::activity`] has the current ones.
    /// Kept in memory only; a clear arrives when it expires, too.
    Activity(BotActivity),
}

/// What a bot says it is doing right now in a buffer (SPEC §8.13).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BotActivity {
    pub buffer: BufferId,
    pub member: MemberId,
    /// As shown now.
    pub nick: String,
    /// `None`: cleared. `Some("")`: a plain "thinking…". Otherwise its own words, at most
    /// [`rainshadow_proto::names::MAX_ACTIVITY_LEN`] bytes, unsafe characters stripped.
    pub text: Option<String>,
    /// The thread root it is working in, if any.
    pub thread: Option<MsgId>,
    /// When it lapses unless the bot refreshes it (ms since the epoch); 0 on a clear.
    pub expires_ms: u64,
}

/// Who just came in on my invite link, and what to read out to them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InviteAdmittedInfo {
    pub network: NetworkId,
    pub member: MemberId,
    /// The nick they asked for in the request.
    pub nick: String,
    /// How the roster shows them right now: the short hex of their id until their nick
    /// announcement arrives. What [`Client::whois`] and [`Client::mark_compared`] accept
    /// today; `nick` works once it shows up.
    pub shown_as: String,
    /// Their identity fingerprint: what they read out to me (SPEC §3.2).
    pub fingerprint: Fingerprint,
    /// Mine, as the invite link carried it: what I read out to them.
    pub my_fingerprint: Fingerprint,
    /// C20: who the invite was for, as I noted it (local only).
    pub note: Option<String>,
}

/// A device waiting on one of my device links for its confirmation code (SPEC §3.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceLinkRequestInfo {
    pub network: NetworkId,
    /// The name it gave, or its made-up name.
    pub name: String,
    pub fingerprint: Fingerprint,
    pub since_ms: u64,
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
    /// Several of my channels match a typed name; display-ready, lists them.
    #[error("{0}")]
    AmbiguousChannel(String),
    #[error("no such nick {0}")]
    NoSuchNick(String),
    #[error("no server: create a network with a creation link from a server's owner, or join one with an invite link")]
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
    Proto(#[from] rainshadow_proto::ProtoError),
    #[error("mls: {0}")]
    Mls(String),
    #[error("storage: {0}")]
    Storage(String),
    /// Another rainshadow client has this data dir open.
    #[error("{0}")]
    Locked(String),
    /// The server this needs is unreachable. Display-ready ("mini.example:7878 is offline;
    /// /join needs the server, try again when it's back"). Messages are queued instead.
    #[error("{0}")]
    Offline(String),
    /// The data dir is encrypted and no (or the wrong) data key was given: unlock it first.
    #[error("{0}")]
    Encrypted(String),
    /// The passcode doesn't unlock the data dir.
    #[error("wrong passcode")]
    WrongPasscode,
    /// This needs the account's recovery key (SPEC §3.3), and none was given or cached.
    /// Display-ready; UIs prompt for the key and call again with it.
    #[error("{0}")]
    RecoveryKeyRequired(String),
}

pub type Result<T> = std::result::Result<T, ClientError>;

// ---------------------------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------------------------

pub(crate) struct Inner {
    pub(crate) engine: tokio::sync::Mutex<crate::engine::Engine>,
    tx: tokio::sync::broadcast::Sender<Event>,
    /// Poll interval in ms; atomic so [`Client::set_poll_interval`] works while running.
    poll_ms: std::sync::atomic::AtomicU64,
    started: std::sync::atomic::AtomicBool,
    stop: tokio::sync::Notify,
    /// Wakes the poller early ([`Client::retry_now`]).
    wake: tokio::sync::Notify,
    stopped: std::sync::atomic::AtomicBool,
}

/// Cheap-to-clone handle to the client engine.
#[derive(Clone)]
pub struct Client {
    pub(crate) inner: Arc<Inner>,
}

/// Like `with_engine!`, for commands that need a live round trip: a network failure
/// becomes a friendly [`ClientError::Offline`] and marks that server offline.
macro_rules! with_engine_net {
    ($self:ident, |$e:ident| $body:expr) => {{
        let (out, events) = {
            let mut guard = $self.inner.engine.lock().await;
            let $e = &mut *guard;
            let out = $body;
            let out = guard.offline_map(out);
            guard.save_or_report();
            (out, guard.take_events())
        };
        for ev in events {
            let _ = $self.inner.tx.send(ev);
        }
        out
    }};
}

/// Lock the engine, run one async engine method, persist, broadcast its events.
macro_rules! with_engine {
    ($self:ident, |$e:ident| $body:expr) => {{
        let (out, events) = {
            let mut guard = $self.inner.engine.lock().await;
            let $e = &mut *guard;
            let out = $body;
            guard.save_or_report();
            (out, guard.take_events())
        };
        for ev in events {
            let _ = $self.inner.tx.send(ev);
        }
        out
    }};
}

/// `d` ±30%, uniformly: a client's polls don't tick at an exact, recognisable period, and
/// many clients drift apart instead of polling in step (SPEC §12).
fn jittered(d: Duration) -> Duration {
    use rand::Rng;
    d.mul_f64(rand::thread_rng().gen_range(0.7..=1.3))
}

impl Client {
    // ----- lifecycle -----

    /// Open (or create) local state in `config.data_dir`. Does no network I/O.
    pub async fn open(config: ClientConfig) -> Result<Client> {
        let poll_ms = config.poll_interval.as_millis().max(1) as u64;
        let engine = crate::engine::Engine::open(config)?;
        let (tx, _) = tokio::sync::broadcast::channel(4096);
        Ok(Client {
            inner: Arc::new(Inner {
                engine: tokio::sync::Mutex::new(engine),
                tx,
                poll_ms: std::sync::atomic::AtomicU64::new(poll_ms),
                started: std::sync::atomic::AtomicBool::new(false),
                stop: tokio::sync::Notify::new(),
                wake: tokio::sync::Notify::new(),
                stopped: std::sync::atomic::AtomicBool::new(false),
            }),
        })
    }

    /// Subscribe to events. Multiple subscribers allowed (tokio broadcast; lagging
    /// receivers drop old events and should re-query state).
    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<Event> {
        self.inner.tx.subscribe()
    }

    /// Start the background poller (idempotent). Polls every `poll_interval`.
    /// The poller holds only a weak reference: it ends when the last `Client` is dropped
    /// or on [`Client::shutdown`].
    pub fn start(&self) {
        use std::sync::atomic::Ordering;
        if self.inner.started.swap(true, Ordering::SeqCst) {
            return;
        }
        let weak = Arc::downgrade(&self.inner);
        tokio::spawn(async move {
            loop {
                let Some(inner) = weak.upgrade() else { break };
                if inner.stopped.load(Ordering::SeqCst) {
                    break;
                }
                let client = Client { inner };
                let _ = client.poll_once().await;
                let inner = client.inner;
                let interval = jittered(Duration::from_millis(inner.poll_ms.load(Ordering::SeqCst)));
                tokio::select! {
                    _ = tokio::time::sleep(interval) => {}
                    _ = inner.wake.notified() => {}
                    _ = inner.stop.notified() => break,
                }
            }
        });
    }

    /// One full poll pass over every live mailbox; returns the events it produced (they are
    /// also broadcast). Used by tests and by "/poll" in the TUI.
    pub async fn poll_once(&self) -> Result<Vec<Event>> {
        // C1: fetch every mailbox's first page with the engine lock released, so commands
        // and queries never wait on the network for a poll. The pass itself then runs from
        // those pages and only does I/O under the lock when there is something to act on.
        // Offline servers: probe `GET /v1/info` (on their backoff) before planning fetches,
        // so a server that came back is polled and its outbox flushed in this same pass.
        let probes = self.inner.engine.lock().await.probe_plan();
        let mut probe_set = tokio::task::JoinSet::new();
        for (url, t) in probes {
            probe_set.spawn(async move { (url, t.info().await) });
        }
        let mut probe_results = Vec::new();
        while let Some(r) = probe_set.join_next().await {
            if let Ok(r) = r {
                probe_results.push(r);
            }
        }
        let jobs = {
            let mut e = self.inner.engine.lock().await;
            e.apply_probes(probe_results);
            e.fetch_plan()
        };
        // One batched request per server (`POST /v2/fetch`), servers in parallel.
        let mut groups: Vec<(String, Vec<crate::engine::usability::FetchJob>)> = Vec::new();
        for j in jobs {
            match groups.iter_mut().find(|(u, _)| *u == j.url) {
                Some((_, g)) => g.push(j),
                None => groups.push((j.url.clone(), vec![j])),
            }
        }
        let mut set = tokio::task::JoinSet::new();
        for (url, g) in groups {
            set.spawn(crate::engine::usability::fetch_group(url, g));
        }
        let mut results = Vec::new();
        while let Some(r) = set.join_next().await {
            if let Ok(mut r) = r {
                results.append(&mut r);
            }
        }
        let events = {
            let mut e = self.inner.engine.lock().await;
            e.apply_prefetch(results);
            e.poll_pass().await;
            e.take_events()
        };
        for ev in &events {
            let _ = self.inner.tx.send(ev.clone());
        }
        Ok(events)
    }

    /// Persist everything and stop the poller.
    pub async fn shutdown(&self) -> Result<()> {
        use std::sync::atomic::Ordering;
        self.inner.stopped.store(true, Ordering::SeqCst);
        self.inner.stop.notify_waiters();
        let mut e = self.inner.engine.lock().await;
        e.save()
    }

    // ----- the UI's note -----

    /// A small note a UI keeps in the data dir (the TUI's last open buffer; SPEC §9,
    /// `tui-state`). It is a private file like the rest: encrypted when the dir is, and
    /// refused when rolled back to an older version (#28). `None` until first written.
    pub async fn ui_state(&self) -> Result<Option<Vec<u8>>> {
        self.inner.engine.lock().await.ui_state()
    }

    /// Replace the UI's note (see [`Client::ui_state`]).
    pub async fn set_ui_state(&self, bytes: &[u8]) -> Result<()> {
        self.inner.engine.lock().await.set_ui_state(bytes)
    }

    // ----- encryption at rest (SPEC §9.1) -----
    // These run under the engine lock: polling and commands wait until they're done. The
    // Argon2id step takes about a second with the default cost.

    /// Is this client's data dir encrypted, and is Touch ID set up?
    pub async fn encryption_status(&self) -> Result<crate::atrest::AtRest> {
        self.inner.engine.lock().await.encryption_status()
    }

    /// Encrypt the data dir under a new data key wrapped by `passcode` (at least
    /// [`crate::atrest::MIN_PASSCODE_LEN`] characters). Rewrites every private file; crash-safe.
    pub async fn enable_encryption(&self, passcode: &str) -> Result<()> {
        let mut e = self.inner.engine.lock().await;
        let params = e.cfg.kdf_params;
        e.enable_encryption(passcode, params)
    }

    /// Decrypt the data dir back to plaintext files (needs the passcode). Returns the
    /// Keychain account of a Touch ID wrapping that is now useless, for the caller to delete.
    pub async fn disable_encryption(&self, passcode: &str) -> Result<Option<String>> {
        self.inner.engine.lock().await.disable_encryption(passcode)
    }

    /// Replace the passcode (needs the current one). Touch ID, if set up, keeps working.
    pub async fn change_passcode(&self, old: &str, new: &str) -> Result<()> {
        let mut e = self.inner.engine.lock().await;
        let params = e.cfg.kdf_params;
        e.change_passcode(old, new, params)
    }

    /// Add a Keychain wrapping of the data key: core makes a random wrapping key and calls
    /// `store(account, key)` to put it in the Keychain (service
    /// [`crate::atrest::KEYCHAIN_SERVICE`]); the vault only changes if that succeeds.
    /// Returns the account of a replaced wrapping, for the caller to delete.
    pub async fn add_keychain_unlock(
        &self,
        store: impl FnOnce(&str, &[u8; 32]) -> std::result::Result<(), String>,
    ) -> Result<Option<String>> {
        self.inner.engine.lock().await.add_keychain_unlock(store)
    }

    /// Drop the Keychain wrapping; returns its account for the caller to delete.
    pub async fn remove_keychain_unlock(&self) -> Result<Option<String>> {
        self.inner.engine.lock().await.remove_keychain_unlock()
    }

    // ----- servers (/server list) -----

    /// Servers in use. They are added implicitly by creation and invite links.
    pub async fn servers(&self) -> Vec<ServerEntry> {
        self.inner.engine.lock().await.servers()
    }

    /// `/server move <old url> <new url> [--force]`: the same server at a new URL (say, now
    /// behind HTTPS). Checks that the new URL knows this client's networks before changing
    /// anything, by a hash of each key rather than the key itself; `force` lets the check
    /// fall back to sending the keys when the server predates the hash probe. Returns how
    /// many networks moved (SPEC §6.7).
    pub async fn move_server(&self, from: &str, to: &str, force: bool) -> Result<usize> {
        with_engine!(self, |e| e.move_server(from, to, force).await)
    }

    // ----- networks (/network) -----

    /// `/network create <creation link> <name> [nick]` (SPEC §7.1): redeem a single-use
    /// creation link from the server's owner (`rainshadow-server ticket`). I become the new
    /// network's first op with nick `nick`. Fails with [`ClientError::Transport`]
    /// (`BadTicket`) if the ticket is unknown, used or expired.
    pub async fn create_network(&self, creation_link: &str, name: &str, nick: &str) -> Result<NetworkId> {
        with_engine_net!(self, |e| e.create_network(creation_link, name, nick).await)
    }

    /// `/network invite`: create a single-use invite and return the `rainshadow://` link.
    /// Ops only. Registers the link's invite key on the server (7 days). My client
    /// auto-accepts the first JoinRequest on it while I'm online.
    pub async fn create_invite(&self, network: NetworkId) -> Result<String> {
        with_engine_net!(self, |e| e.create_invite(network).await)
    }

    // ----- several devices per person (SPEC §3.2, §8.10) -----

    /// `/device link`: a single-use link (30 minutes) that adds another device to my
    /// identity on this network. Paste it into `/device add` on the new device. Refused
    /// until every member's client handles several devices.
    pub async fn create_device_link(&self, network: NetworkId) -> Result<String> {
        with_engine_net!(self, |e| e.create_device_link(network).await)
    }

    /// `/device add <link>`, on the new device: join the network as the identity in the
    /// link. My other device adds this one on its next poll, then brings it into my
    /// channels and queries and sends the last 7 days of history.
    pub async fn add_device(&self, link: &str) -> Result<()> {
        with_engine_net!(self, |e| e.add_device(link).await)
    }

    /// `/device confirm <code>`, on the linking device: admit the device that shows `code`
    /// (SPEC §3.2). Until then a device link adds nobody. Returns the network.
    pub async fn confirm_device_link(&self, code: &str) -> Result<NetworkId> {
        with_engine_net!(self, |e| e.confirm_device_link(code).await)
    }

    /// Devices waiting on my device links for their confirmation code.
    pub async fn device_link_requests(&self) -> Vec<DeviceLinkRequestInfo> {
        self.inner.engine.lock().await.device_link_requests()
    }

    /// `/device list`: my devices on this network, this one first.
    pub async fn devices(&self, network: NetworkId) -> Result<Vec<DeviceInfo>> {
        self.inner.engine.lock().await.devices(network)
    }

    /// History my other devices are owed by, or got from, this one (SPEC §8.10), this run.
    /// Changes arrive as [`Event::HistoryTransfer`].
    pub async fn history_transfers(&self) -> Vec<HistoryTransfer> {
        self.inner.engine.lock().await.history_transfers()
    }

    /// `/device remove <name or fingerprint> [recovery key]`: take one of my devices off the
    /// network (a lost or retired one). This device: leaves the network here only. Where my
    /// recovery binding has gating on (SPEC §3.3) the recovery key is needed, on this call
    /// or cached from a recent one; else [`ClientError::RecoveryKeyRequired`].
    pub async fn remove_device(&self, network: NetworkId, fingerprint: &str, recovery_key: Option<&str>) -> Result<()> {
        with_engine_net!(self, |e| e.remove_device(network, fingerprint, recovery_key).await)
    }

    // ----- account recovery (SPEC §3.3) -----

    /// Where recovery stands: set up or not, and per network whether my identity is bound.
    pub async fn recovery_status(&self) -> RecoveryStatus {
        self.inner.engine.lock().await.recovery_status()
    }

    /// `/recovery skip`: stop suggesting a recovery key on this device (SPEC §3.3).
    pub async fn skip_recovery(&self) {
        with_engine!(self, |e| e.skip_recovery())
    }

    /// `/recovery setup`: make this account's recovery key and return it, written out, to
    /// show once. It is not stored anywhere; the user writes it down. Each network I'm on
    /// gets a binding over the next passes (once every member's client knows recovery).
    pub async fn recovery_setup(&self) -> Result<String> {
        with_engine_net!(self, |e| e.recovery_setup().await)
    }

    /// `/recovery rotate <old key>`: replace the recovery key. Every bound network gets a
    /// new binding signed by the old key. Returns the new key, to show once.
    pub async fn recovery_rotate(&self, old_key: &str) -> Result<String> {
        with_engine_net!(self, |e| e.recovery_rotate(old_key).await)
    }

    /// `/recovery gating on|off [key]`: whether removing one of my devices takes the key.
    /// Changing it where bindings already exist re-signs them, which takes the key.
    pub async fn set_recovery_gating(&self, on: bool, recovery_key: Option<&str>) -> Result<()> {
        with_engine_net!(self, |e| e.set_recovery_gating(on, recovery_key).await)
    }

    /// `/recovery link <nick>`: a single-use link (7 days) for a member who lost every
    /// device, to come back as themselves with their recovery key. Any member may issue one.
    pub async fn create_recovery_link(&self, network: NetworkId, nick: &str) -> Result<String> {
        with_engine_net!(self, |e| e.create_recovery_link(network, nick).await)
    }

    /// `/network recover <link> <nick> [key]`, on the new device: take back the identity
    /// in the link. Completes asynchronously like a join ([`Event::NetworkJoined`]); the
    /// commit that admits this device removes every other device of that identity.
    pub async fn recover_network(&self, link: &str, recovery_key: Option<&str>, nick: &str) -> Result<()> {
        with_engine_net!(self, |e| e.recover_network(link, recovery_key, nick).await)
    }

    /// Forget the recovery key held in memory since it was last typed.
    pub async fn forget_recovery_key(&self) {
        self.inner.engine.lock().await.recovery_cache = None;
    }

    /// `/device name <name>`: what my other devices call this one.
    pub async fn set_device_name(&self, name: &str) -> Result<()> {
        with_engine_net!(self, |e| e.set_device_name(name).await)
    }

    /// `/device history <days>`: ask my other devices for more history. How it goes is said
    /// in the network buffer.
    pub async fn request_history(&self, network: NetworkId, days: u64) -> Result<()> {
        with_engine_net!(self, |e| e.request_history(network, days).await)
    }

    /// `/device history <days>` typed in `buffer`: as [`Self::request_history`] for its
    /// network, with how it goes (asked, no answer yet, what arrived) said in `buffer`.
    pub async fn request_history_in(&self, buffer: &BufferId, days: u64) -> Result<()> {
        with_engine_net!(self, |e| e.request_history_in(buffer, days).await)
    }

    /// `/network kick <nick> [reason]` (SPEC §7.5): remove a member from the whole network.
    /// Ops only. Starts a new generation; the cascade takes them out of channels and queries.
    pub async fn kick_from_network(&self, network: NetworkId, nick: &str, reason: Option<&str>) -> Result<()> {
        with_engine_net!(self, |e| e.kick_from_network(network, nick, reason).await)
    }

    /// Dev mode (SPEC §10.1): IDs, generations, epochs, mailboxes and fingerprints of a
    /// network. No secrets.
    pub async fn dev_info(&self, network: NetworkId) -> Result<DevNetworkInfo> {
        self.inner.engine.lock().await.dev_info(network)
    }

    /// Dev mode: ask the server about the network's current write key.
    pub async fn dev_check_key(&self, network: NetworkId) -> Result<rainshadow_proto::api::KeyStatus> {
        with_engine_net!(self, |e| e.dev_check_key(network).await)
    }

    /// `/network join <link> <nick>`: post a JoinRequest. Completes asynchronously:
    /// [`Event::NetworkJoined`] fires once the inviter's Welcome arrives.
    pub async fn join_network(&self, link: &str, nick: &str) -> Result<()> {
        with_engine_net!(self, |e| e.join_network(link, nick).await)
    }

    pub async fn networks(&self) -> Vec<NetworkInfo> {
        self.inner.engine.lock().await.networks()
    }

    /// `/nick <nick>` in a network.
    pub async fn set_nick(&self, network: NetworkId, nick: &str) -> Result<()> {
        with_engine_net!(self, |e| e.set_nick(network, nick).await)
    }

    /// SPEC §8.14: my picture on every network, from a PNG, JPEG, GIF or WebP file's bytes
    /// (shrunk here to a small square), or `None` to go back to the default one.
    pub async fn set_avatar(&self, image: Option<Vec<u8>>) -> Result<()> {
        let image = match image {
            Some(b) => Some(
                tokio::task::spawn_blocking(move || crate::engine::avatar::normalize(&b))
                    .await
                    .map_err(|e| ClientError::Invalid(e.to_string()))??,
            ),
            None => None,
        };
        with_engine_net!(self, |e| e.set_avatar(image).await)
    }

    /// The ID of my picture, if I set one (for [`Client::avatar_image`]).
    pub async fn my_avatar(&self) -> Option<String> {
        self.inner.engine.lock().await.my_avatar()
    }

    /// A picture's bytes by its ID (`Member::avatar`, [`Client::my_avatar`]): PNG, JPEG or
    /// WebP of at most 512 px on a side, checked when it arrived.
    pub async fn avatar_image(&self, id: &str) -> Result<Vec<u8>> {
        self.inner.engine.lock().await.avatar_image(id)
    }

    /// `/op <nick>` / `/deop <nick>`. Ops only.
    pub async fn set_op(&self, network: NetworkId, nick: &str, grant: bool) -> Result<()> {
        with_engine_net!(self, |e| e.set_op(network, nick, grant).await)
    }

    // ----- channels -----

    /// `/list`: open channels from the network directory plus closed channels I'm in. Open
    /// and closed channels may share a name: all are listed, closed ones with their tag.
    pub async fn list_channels(&self, network: NetworkId) -> Result<Vec<ChannelInfo>> {
        self.inner.engine.lock().await.list_channels(network)
    }

    /// Create a channel; I become its first member. Open channels are announced in the
    /// network directory (POC: any network member may create one) and error if an open
    /// channel of that name exists. `closed` channels are never announced, only their
    /// members can invite others, and any number may share a name (each shows its tag).
    pub async fn create_channel(
        &self,
        network: NetworkId,
        name: &str,
        closed: bool,
    ) -> Result<BufferId> {
        with_engine_net!(self, |e| e.create_channel(network, name, closed).await)
    }

    /// Join an existing open channel from the directory (MLS external commit), or return
    /// my buffer if I'm in it. A bare `#name` always means the open channel, even if I'm in
    /// closed channels of that name; `#name~tag` switches to one of mine (SPEC §8.2a).
    /// Errors with `NoSuchChannel` if it's not in the directory. (The TUI's `/join`
    /// calls `create_channel` in that case.)
    pub async fn join_channel(&self, network: NetworkId, name: &str) -> Result<BufferId> {
        with_engine_net!(self, |e| e.join_channel(network, name).await)
    }

    /// Typed `#name` or `#name~tag` → one of my channels (SPEC §8.2a): a tag may be any
    /// prefix of at least 6 characters that is unique among my channels; a bare name works
    /// when it is unambiguous (my open channel of that name, or my only closed one).
    /// `NoSuchChannel`, or `AmbiguousChannel` listing the candidates by display name.
    pub async fn resolve_channel(&self, network: NetworkId, input: &str) -> Result<BufferId> {
        self.inner.engine.lock().await.resolve_channel(network, input)
    }

    /// `/invite <nick> [#chan]`: add a network member to a channel I'm in (claims one of
    /// their key packages, commits an Add, delivers the Welcome to their inbox).
    pub async fn invite(&self, channel: &BufferId, nick: &str) -> Result<()> {
        with_engine_net!(self, |e| e.invite(channel, nick).await)
    }

    /// `/part [reason]`: leave a channel or close a query.
    pub async fn part(&self, buffer: &BufferId, reason: Option<&str>) -> Result<()> {
        with_engine_net!(self, |e| e.part(buffer, reason).await)
    }

    /// `/topic <text>`.
    pub async fn set_topic(&self, channel: &BufferId, topic: &str) -> Result<()> {
        with_engine!(self, |e| e.set_topic(channel, topic).await)
    }

    /// `/rename #new`: rename a listed channel (its creator or a network op).
    pub async fn rename_channel(&self, channel: &BufferId, new_name: &str) -> Result<BufferId> {
        with_engine_net!(self, |e| e.rename_channel(channel, new_name).await)
    }

    /// `/mode invite|open`: make a listed channel invite-only, or open to self-join again
    /// (its creator or a network op).
    pub async fn set_channel_invite_only(&self, channel: &BufferId, invite_only: bool) -> Result<()> {
        with_engine_net!(self, |e| e.set_channel_invite_only(channel, invite_only).await)
    }

    /// `/group <name>` / `/group -`: file a listed channel under a sidebar group, or under
    /// none (its creator or a network op).
    pub async fn set_channel_group(&self, channel: &BufferId, group: Option<&str>) -> Result<()> {
        with_engine_net!(self, |e| e.set_channel_group(channel, group).await)
    }

    // ----- webhooks (SPEC §8.12) -----

    /// `/hook add <name>`: a webhook delivering into this channel (its creator or a network
    /// op; any member of a secret channel). Returns the hook link to give the sealer: the
    /// `rainshadow-hook` CLI, a GitHub Action step, or a small service in front of a provider
    /// that only speaks plain webhooks. Whoever holds the link can post here.
    pub async fn hook_add(&self, channel: &BufferId, name: &str) -> Result<String> {
        with_engine_net!(self, |e| e.hook_add(channel, name).await)
    }

    /// `/hook list`: this channel's webhooks.
    pub async fn hooks(&self, channel: &BufferId) -> Result<Vec<HookInfo>> {
        self.inner.engine.lock().await.hook_list(channel)
    }

    /// `/hook link <name>`: the hook link again.
    pub async fn hook_link(&self, channel: &BufferId, name: &str) -> Result<String> {
        self.inner.engine.lock().await.hook_link_of(channel, name)
    }

    /// `/hook remove <name>`: delete the hook (its creator, the channel's creator or an op).
    pub async fn hook_remove(&self, channel: &BufferId, name: &str) -> Result<()> {
        with_engine_net!(self, |e| e.hook_remove(channel, name).await)
    }

    /// Test hook: take the hook back as its maker does after a hijack (SPEC §8.12).
    #[doc(hidden)]
    pub async fn t_reclaim_hook(&self, channel: &BufferId, name: &str) -> Result<()> {
        with_engine_net!(self, |e| e.t_reclaim_hook(channel, name).await)
    }

    // ----- queries -----

    /// `/query <nick>`: open (or return the existing) DM buffer with a network member.
    pub async fn open_query(&self, network: NetworkId, nick: &str) -> Result<BufferId> {
        with_engine_net!(self, |e| e.open_query(network, nick).await)
    }

    // ----- messages -----

    /// PRIVMSG to a buffer (network, channel or query). `reply_to` sets `+reply`.
    pub async fn send(
        &self,
        buffer: &BufferId,
        text: &str,
        reply_to: Option<MsgId>,
    ) -> Result<MsgId> {
        with_engine!(self, |e| e.send(buffer, text, reply_to, false).await)
    }

    /// `/me <text>`.
    pub async fn send_action(
        &self,
        buffer: &BufferId,
        text: &str,
        reply_to: Option<MsgId>,
    ) -> Result<MsgId> {
        with_engine!(self, |e| e.send(buffer, text, reply_to, true).await)
    }

    /// SPEC §8.13, bots only: say what this bot is doing in a channel or query (`None`
    /// clears it, `Some("")` is a plain "thinking…"), optionally inside a thread. One sealed
    /// message, sent now or not at all: it isn't queued, stored, echoed or woken for, and a
    /// server that is down just drops it (`Ok(false)`). Receivers let it lapse after 30 s,
    /// so a bot that is still busy says it again every 10-20 s; its next message clears it.
    pub async fn set_activity(
        &self,
        buffer: &BufferId,
        text: Option<&str>,
        thread: Option<MsgId>,
    ) -> Result<bool> {
        with_engine!(self, |e| e.set_activity(buffer, text, thread).await)
    }

    /// The bots' activity lines in a buffer now (SPEC §8.13), oldest first.
    pub async fn activity(&self, buffer: &BufferId) -> Vec<BotActivity> {
        self.inner.engine.lock().await.activities(buffer)
    }

    // ----- files (SPEC §8.8) -----

    /// `/attach <path> [caption]`: share a file (at most
    /// [`rainshadow_proto::files::MAX_FILE_SIZE`]) in a buffer. See [`Client::send_file_bytes`].
    pub async fn send_file(
        &self,
        buffer: &BufferId,
        path: &std::path::Path,
        caption: &str,
        reply_to: Option<MsgId>,
    ) -> Result<MsgId> {
        let meta = tokio::fs::metadata(path)
            .await
            .map_err(|e| ClientError::Invalid(format!("{}: {e}", path.display())))?;
        if !meta.is_file() {
            return Err(ClientError::Invalid(format!("{} is not a file", path.display())));
        }
        check_file_size(meta.len())?;
        let bytes = tokio::fs::read(path)
            .await
            .map_err(|e| ClientError::Invalid(format!("{}: {e}", path.display())))?;
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.send_file_bytes(buffer, &name, bytes, caption, reply_to).await
    }

    /// Share a file from memory (pasted image, drag and drop). Encrypts it in chunks under a
    /// fresh secret, uploads them to slots on the buffer's server, then posts the `File`
    /// message (queued in the outbox like any message if the server drops in between).
    /// The upload needs the server: offline it fails with [`ClientError::Offline`]. The
    /// engine is not locked during the upload, so polling and other commands go on.
    pub async fn send_file_bytes(
        &self,
        buffer: &BufferId,
        name: &str,
        bytes: Vec<u8>,
        caption: &str,
        reply_to: Option<MsgId>,
    ) -> Result<MsgId> {
        use rainshadow_proto::files as pf;
        check_file_size(bytes.len() as u64)?;
        if caption.len() > rainshadow_proto::names::MAX_TEXT_LEN {
            return Err(ClientError::Invalid(format!(
                "caption too long (max {} bytes)",
                rainshadow_proto::names::MAX_TEXT_LEN
            )));
        }
        let name = pf::sanitize_file_name(name);
        let target = with_engine!(self, |e| e.file_target(buffer))?;
        let share = rainshadow_proto::app::FileShare {
            mime: pf::mime_for_name(&name).to_string(),
            name,
            size: bytes.len() as u64,
            secret: rainshadow_proto::ids::Secret32::random(),
            sha256: pf::sha256(&bytes),
            caption: caption.to_string(),
            reply_to,
        };
        let bytes = Arc::new(bytes);
        let secret = share.secret.clone();
        let (t, shared) = (target.link.clone(), bytes.clone());
        let r = for_each_chunk(share.size, move |i| {
            let (t, bytes, secret) = (t.clone(), shared.clone(), secret.clone());
            async move {
                let start = i as usize * pf::CHUNK_LEN;
                let end = (start + pf::CHUNK_LEN).min(bytes.len());
                let (slot, sealed) = pf::seal_chunk(&secret, i, &bytes[start..end])?;
                t.put_slot(&slot, sealed).await?;
                Ok(())
            }
        })
        .await;
        let bytes = Arc::try_unwrap(bytes).unwrap_or_else(|b| (*b).clone());
        if let Err(err) = r {
            return with_engine_net!(self, |e| {
                e.last_url = Some(target.url.clone());
                Err::<MsgId, _>(err)
            });
        }
        with_engine!(self, |e| e.post_file(buffer, share, &bytes).await)
    }

    /// The bytes of the file on line `id`: from the local cache, else downloaded from the
    /// server (checked against the size and SHA-256 in the message) and then cached. Fails
    /// once the server has dropped the chunks (its TTL, 14 days by default) unless cached.
    pub async fn fetch_file(&self, buffer: &BufferId, id: MsgId) -> Result<Vec<u8>> {
        use rainshadow_proto::files as pf;
        let (share, cached, target) = {
            let mut e = self.inner.engine.lock().await;
            let share = e.file_share(buffer, id)?;
            let cached = e.read_cached_file(&share);
            let target = match cached {
                Some(_) => None,
                None => Some(e.file_target(buffer)),
            };
            (share, cached, target)
        };
        if let Some(b) = cached {
            return Ok(b);
        }
        let target = match target.expect("not cached") {
            Ok(t) => t,
            Err(err) => return Err(err),
        };
        let n = pf::chunk_count(share.size) as usize;
        let parts = Arc::new(std::sync::Mutex::new(vec![Vec::new(); n]));
        let (secret, size) = (share.secret.clone(), share.size);
        let t = target.link.clone();
        let p2 = parts.clone();
        let r = for_each_chunk(size, move |i| {
            let (t, parts, secret) = (t.clone(), p2.clone(), secret.clone());
            async move {
                let k = pf::chunk_keys(&secret, i);
                let sealed = t
                    .get_slot(&k.mailbox)
                    .await?
                    .ok_or_else(|| ClientError::Invalid(MISSING.into()))?;
                let plain = pf::open_chunk(&secret, size, i, &sealed)
                    .map_err(|_| ClientError::Invalid(CORRUPT.into()))?;
                parts.lock().unwrap()[i as usize] = plain;
                Ok(())
            }
        })
        .await;
        let ttl_days = target.ttl_secs / 86_400;
        let r = r.map_err(|e| match e {
            ClientError::Invalid(m) if m == MISSING => ClientError::Invalid(format!(
                "{} is no longer on the server (it keeps files {} days)",
                share.name,
                ttl_days.max(1)
            )),
            ClientError::Invalid(m) if m == CORRUPT => {
                ClientError::Invalid(format!("{} is damaged on the server", share.name))
            }
            other => other,
        });
        if let Err(err) = r {
            return with_engine_net!(self, |e| {
                e.last_url = Some(target.url.clone());
                Err::<Vec<u8>, _>(err)
            });
        }
        let bytes: Vec<u8> = std::mem::take(&mut *parts.lock().unwrap()).concat();
        if bytes.len() as u64 != share.size || pf::sha256(&bytes) != share.sha256 {
            return Err(ClientError::Invalid(format!("{} is damaged on the server", share.name)));
        }
        with_engine!(self, |e| e.cache_file(buffer, id, &share, &bytes));
        Ok(bytes)
    }

    /// The file on line `id` (name, type, size, cached), without fetching anything.
    pub async fn file_info(&self, buffer: &BufferId, id: MsgId) -> Result<FileInfo> {
        let mut e = self.inner.engine.lock().await;
        let f = e.file_share(buffer, id)?;
        Ok(FileInfo { cached: e.file_is_cached(&f), name: f.name, mime: f.mime, size: f.size })
    }

    /// `/save <msgid-prefix> [path]`: fetch the file on line `id` and write it to `dest`.
    /// If `dest` is a directory, the file's own name is used there, with ` (1)`, ` (2)`...
    /// added rather than overwriting anything. Returns the path written.
    pub async fn save_file(
        &self,
        buffer: &BufferId,
        id: MsgId,
        dest: &std::path::Path,
    ) -> Result<std::path::PathBuf> {
        let bytes = self.fetch_file(buffer, id).await?;
        let path = if dest.is_dir() {
            let name = self.inner.engine.lock().await.file_share(buffer, id)?.name;
            crate::engine::files::write_new(dest, &name, &bytes)
                .await
                .map_err(|e| ClientError::Invalid(format!("{}: {e}", dest.join(&name).display())))?
        } else {
            // A path the user named: written as asked, over whatever is there.
            tokio::fs::write(dest, &bytes)
                .await
                .map_err(|e| ClientError::Invalid(format!("{}: {e}", dest.display())))?;
            dest.to_path_buf()
        };
        if !crate::engine::files::mark_downloaded(&path).await {
            return Err(ClientError::Invalid(format!(
                "saved {} but couldn't mark it as a download (Gatekeeper won't check it); \
                 open it yourself if you trust it",
                path.display()
            )));
        }
        Ok(path)
    }

    /// `/edit <msgid-prefix> <text>`: only my own messages.
    pub async fn edit(&self, buffer: &BufferId, target: MsgId, text: &str) -> Result<()> {
        with_engine!(self, |e| e.edit(buffer, target, text).await)
    }

    /// `/react <msgid-prefix> <emoji>` (toggle via `remove`).
    pub async fn react(
        &self,
        buffer: &BufferId,
        target: MsgId,
        emoji: &str,
        remove: bool,
    ) -> Result<()> {
        with_engine!(self, |e| e.react(buffer, target, emoji, remove).await)
    }

    // ----- queries over local state -----

    pub async fn buffers(&self) -> Vec<BufferInfo> {
        self.inner.engine.lock().await.buffers()
    }

    /// Reset a buffer's unread counter (call when the user views it). Added by core.
    /// C14: the read position persists across restarts ([`BufferInfo::read`]).
    pub async fn mark_read(&self, buffer: &BufferId) {
        with_engine!(self, |e| e.mark_read(buffer))
    }

    /// `/names`: members of a channel/query/network buffer.
    pub async fn names(&self, buffer: &BufferId) -> Result<Vec<Member>> {
        self.inner.engine.lock().await.names(buffer)
    }

    /// `/whois <nick>`.
    pub async fn whois(&self, network: NetworkId, nick: &str) -> Result<Member> {
        self.inner.engine.lock().await.whois(network, nick)
    }

    /// Last `limit` lines of a buffer, oldest first.
    pub async fn history(&self, buffer: &BufferId, limit: usize) -> Result<Vec<ChatLine>> {
        self.inner.engine.lock().await.history(buffer, limit)
    }

    /// `/thread <msgid-prefix>`: the root plus all transitive replies, oldest first.
    pub async fn thread(&self, buffer: &BufferId, root: MsgId) -> Result<Vec<ChatLine>> {
        self.inner.engine.lock().await.thread(buffer, root)
    }

    /// Resolve a hex prefix (≥ 4 chars) to a message id in a buffer.
    pub async fn resolve_msgid(&self, buffer: &BufferId, hex_prefix: &str) -> Result<MsgId> {
        self.inner.engine.lock().await.resolve_msgid(buffer, hex_prefix)
    }

    // ----- usability additions (GUI.md §8) -----

    /// C6: up to `limit` lines older than `before` (a [`ChatLine::seq`] or a previous
    /// [`HistoryPage::before`]); `None` = the newest page. Oldest first.
    pub async fn history_before(
        &self,
        buffer: &BufferId,
        before: Option<u64>,
        limit: usize,
    ) -> Result<HistoryPage> {
        self.inner.engine.lock().await.history_before(buffer, before, limit)
    }

    /// C7 `/search <text>`: case-insensitive substring search over local history, in one
    /// buffer or all (`None`). Newest match first, at most `limit`.
    pub async fn search(
        &self,
        query: &str,
        buffer: Option<&BufferId>,
        limit: usize,
    ) -> Result<Vec<ChatLine>> {
        self.inner.engine.lock().await.search(query, buffer, limit)
    }

    /// C4 `/network leave`: leave a network (and every channel/query in it). Sends a
    /// self-remove for each group, then drops all local state for the network and emits
    /// `BufferClosed` for its buffers and finally [`Event::NetworkLeft`].
    /// With recovery gating on and other devices of mine on the network (SPEC §3.3), the
    /// recovery key is needed to take them off; else [`ClientError::RecoveryKeyRequired`].
    pub async fn leave_network(&self, network: NetworkId, recovery_key: Option<&str>) -> Result<()> {
        with_engine_net!(self, |e| e.leave_network(network, recovery_key).await)
    }

    /// C8 `/kick <nick> [#chan] [reason]`: remove a member from a channel. Network ops or
    /// the channel's creator only (SPEC §8.4a).
    pub async fn kick(&self, channel: &BufferId, nick: &str, reason: Option<&str>) -> Result<()> {
        with_engine_net!(self, |e| e.kick(channel, nick, reason).await)
    }

    /// C9: network joins still waiting for the inviter (`/network pending`).
    pub async fn pending_joins(&self) -> Vec<PendingJoinInfo> {
        self.inner.engine.lock().await.pending_joins()
    }

    /// C9 `/network cancel <id>`: forget a pending join (the request stays in the drop
    /// until its TTL, but my client will ignore any Welcome for it).
    pub async fn cancel_join(&self, id: &str) -> Result<()> {
        with_engine!(self, |e| e.cancel_join(id))
    }

    /// C9 `/network invites`: invites I created on a network.
    pub async fn invites(&self, network: NetworkId) -> Result<Vec<InviteInfo>> {
        self.inner.engine.lock().await.invites(network)
    }

    /// C9 `/network revoke <id>`: stop admitting joins on an unused invite.
    pub async fn revoke_invite(&self, network: NetworkId, id: &str) -> Result<()> {
        with_engine!(self, |e| e.revoke_invite(network, id))
    }

    /// C12: mark `from` and every later line in the buffer unread again.
    pub async fn mark_unread(&self, buffer: &BufferId, from: MsgId) -> Result<()> {
        with_engine!(self, |e| e.mark_unread(buffer, from))
    }

    // ----- offline handling -----

    /// Messages queued while a server is unreachable, oldest first.
    pub async fn outbox(&self) -> Vec<PendingInfo> {
        self.inner.engine.lock().await.outbox()
    }

    /// Reachability of every configured server.
    pub async fn connectivity(&self) -> Vec<ServerConnectivity> {
        self.inner.engine.lock().await.connectivity()
    }

    /// Probe offline servers now (skipping the backoff) and flush the outbox if they're
    /// back. Returns immediately; results arrive as events.
    pub async fn retry_now(&self) {
        self.inner.engine.lock().await.retry_now();
        self.inner.wake.notify_one();
    }

    /// Forget a queued (Pending) or given-up (Failed) message for good: it leaves the
    /// outbox and its line is removed from local history ([`Event::LineRemoved`]; no read
    /// API returns it again). Errors with `NoSuchMsgId` if `id` is neither.
    pub async fn discard_pending(&self, id: MsgId) -> Result<()> {
        with_engine!(self, |e| e.discard_pending(id))
    }

    /// Re-queue a `Failed` message: it goes back into the outbox, its line (same id, same
    /// place in history) becomes `Pending` again ([`Event::LineUpdated`]), and if the server
    /// is reachable it is sent right away. Errors with `NoSuchMsgId` if `id` isn't a
    /// failed message.
    pub async fn retry_pending(&self, id: MsgId) -> Result<()> {
        with_engine!(self, |e| e.retry_pending(id).await)
    }

    /// C13: change the background poll interval; takes effect after the current sleep.
    pub fn set_poll_interval(&self, interval: Duration) {
        self.inner
            .poll_ms
            .store(interval.as_millis().max(1) as u64, std::sync::atomic::Ordering::SeqCst);
    }

    // ----- phase R (REDESIGN §11): local only, nothing is sent -----

    /// C14: what's new in a buffer since `since_seq` (default: its read position), with at
    /// most `limit` of the newest lines. Doesn't mark anything read.
    pub async fn since(&self, buffer: &BufferId, since_seq: Option<u64>, limit: usize) -> Result<BufferCatchUp> {
        self.inner.engine.lock().await.since(buffer, since_seq, limit)
    }

    /// C14: everything new across buffers, and every unseen for-you line with its reason
    /// (Catch-up, For you, the TUI hotlist). `limit` caps the lines per buffer.
    pub async fn catch_up(&self, limit: usize) -> CatchUp {
        self.inner.engine.lock().await.catch_up(limit)
    }

    /// C14 `/done [network]`: mark every buffer, and every thread I follow, read in one
    /// network (or everywhere). Emits `BufferUpdated` / `ThreadUpdated` for what changed.
    pub async fn mark_all_read(&self, network: Option<NetworkId>) {
        with_engine!(self, |e| e.mark_all_read(network))
    }

    /// C15 `/follow [msgid]`: follow the thread `msg` is in (any line of it). New replies
    /// then count as for you until [`Client::mark_thread_read`].
    pub async fn follow_thread(&self, buffer: &BufferId, msg: MsgId) -> Result<ThreadSummary> {
        with_engine!(self, |e| e.set_following(buffer, msg, true))
    }

    /// C15 `/unfollow [msgid]`: stop following (also stops auto-follow of that thread).
    pub async fn unfollow_thread(&self, buffer: &BufferId, msg: MsgId) -> Result<ThreadSummary> {
        with_engine!(self, |e| e.set_following(buffer, msg, false))
    }

    /// C15: I've seen this thread's replies (call when the thread view shows them).
    pub async fn mark_thread_read(&self, buffer: &BufferId, msg: MsgId) -> Result<()> {
        with_engine!(self, |e| e.mark_thread_read(buffer, msg))
    }

    /// C15: every thread in a buffer (roots with replies, or followed), oldest root first.
    pub async fn thread_summaries(&self, buffer: &BufferId) -> Result<Vec<ThreadSummary>> {
        self.inner.engine.lock().await.thread_summaries(buffer)
    }

    /// C15: one thread, by any of its lines.
    pub async fn thread_summary(&self, buffer: &BufferId, msg: MsgId) -> Result<ThreadSummary> {
        self.inner.engine.lock().await.thread_summary(buffer, msg)
    }

    /// C15: threads I follow, in every buffer, newest reply first.
    pub async fn followed_threads(&self) -> Vec<ThreadSummary> {
        self.inner.engine.lock().await.followed_threads()
    }

    // ---- my sidebar layout (SPEC §8.10): private, synced to my other devices ----

    /// Put a channel in my section `section` (`""`: the unnamed one at the top; a new name
    /// makes a new section at the end), before `before` if that is in the same section,
    /// else last.
    pub async fn move_channel(&self, channel: &BufferId, section: &str, before: Option<&BufferId>) -> Result<()> {
        self.inner.engine.lock().await.move_channel(channel, section, before)
    }

    /// Move a channel one place up or down, into the next section past either end of its own.
    pub async fn step_channel(&self, channel: &BufferId, up: bool) -> Result<()> {
        self.inner.engine.lock().await.step_channel(channel, up)
    }

    /// Move one of my sections before `before` (`None`: to the end).
    pub async fn move_section(&self, net: NetworkId, name: &str, before: Option<&str>) -> Result<()> {
        self.inner.engine.lock().await.move_section(net, name, before)
    }

    /// Move one of my sections one place up or down.
    pub async fn step_section(&self, net: NetworkId, name: &str, up: bool) -> Result<()> {
        self.inner.engine.lock().await.step_section(net, name, up)
    }

    /// Rename one of my sections; to another one's name (or `""`), merge into it.
    pub async fn rename_section(&self, net: NetworkId, from: &str, to: &str) -> Result<()> {
        self.inner.engine.lock().await.rename_section(net, from, to)
    }

    /// Forget my layout for `net`: back to the channels' shared groups.
    pub async fn reset_layout(&self, net: NetworkId) -> Result<()> {
        self.inner.engine.lock().await.reset_layout(net)
    }

    /// Move a network before `before` (`None`: to the end) in my order.
    pub async fn move_network(&self, net: NetworkId, before: Option<NetworkId>) -> Result<()> {
        self.inner.engine.lock().await.move_network(net, before)
    }

    /// Move a network one place up or down in my order.
    pub async fn step_network(&self, net: NetworkId, up: bool) -> Result<()> {
        self.inner.engine.lock().await.step_network(net, up)
    }

    /// C17 `/notify all|you|quiet`. A quiet buffer also publishes no wake cap (SPEC §8.9),
    /// so its members can't wake this device.
    pub async fn set_notify(&self, buffer: &BufferId, level: NotifyLevel) -> Result<()> {
        with_engine!(self, |e| {
            e.set_notify(buffer, level)?;
            e.push_upkeep().await;
            Ok(())
        })
    }

    /// `/notify block <nick>` / `/notify unblock <nick>` (SPEC §8.9): whether `nick` may
    /// wake this device through `buffer`'s conversation. Blocking republishes my cap there
    /// without a slot for them and retracts the old one at the relay. Returns their member
    /// ID.
    pub async fn set_wake_blocked(&self, buffer: &BufferId, nick: &str, blocked: bool) -> Result<MemberId> {
        with_engine!(self, |e| {
            let m = e.set_wake_blocked(buffer, nick, blocked)?;
            e.push_upkeep().await;
            Ok(m)
        })
    }

    /// Members blocked from waking this device through `buffer`'s conversation.
    pub async fn wake_blocked(&self, buffer: &BufferId) -> Vec<MemberId> {
        let e = self.inner.engine.lock().await;
        e.wake_blocked(buffer)
    }

    /// C17 `/highlight add <word>`: lines containing it (word boundary, case-insensitive)
    /// count as mentions in that network. Returns the list.
    pub async fn add_highlight(&self, network: NetworkId, word: &str) -> Result<Vec<String>> {
        with_engine!(self, |e| e.set_highlight(network, word, true))
    }

    /// C17 `/highlight del <word>`. Returns the list.
    pub async fn remove_highlight(&self, network: NetworkId, word: &str) -> Result<Vec<String>> {
        with_engine!(self, |e| e.set_highlight(network, word, false))
    }

    /// C17 `/highlight list`.
    pub async fn highlights(&self, network: NetworkId) -> Result<Vec<String>> {
        self.inner.engine.lock().await.highlights(network)
    }

    /// C18 `/verify <nick>`: remember that I compared this member's fingerprint with them,
    /// on this device only. Returns them with the new mark.
    pub async fn mark_compared(&self, network: NetworkId, nick: &str) -> Result<Member> {
        with_engine!(self, |e| e.mark_compared(network, nick))
    }

    /// C18 `/unverify <nick>`: forget the mark (also a stale one for that nick).
    pub async fn unmark_compared(&self, network: NetworkId, nick: &str) -> Result<()> {
        with_engine!(self, |e| e.unmark_compared(network, nick))
    }

    /// C18: my compared marks on a network.
    pub async fn compared_marks(&self, network: NetworkId) -> Result<Vec<ComparedMark>> {
        self.inner.engine.lock().await.compared_marks(network)
    }

    /// C20 `/network invite [note]`: like [`Client::create_invite`], with a local note
    /// saying who it's for (shown in [`Client::invites`], never sent).
    pub async fn create_invite_with_note(&self, network: NetworkId, note: Option<&str>) -> Result<String> {
        with_engine_net!(self, |e| e.create_invite_with_note(network, note).await)
    }

    /// C20: change or clear (`None` / empty) an invite's note.
    pub async fn set_invite_note(&self, network: NetworkId, id: &str, note: Option<&str>) -> Result<()> {
        with_engine!(self, |e| e.set_invite_note(network, id, note))
    }

    // ----- notifications (SPEC §8.9) -----

    /// Turn notifications on (or change them) for this device, or off with `None`.
    /// Caps are published, replaced or retracted in every group right away where the
    /// server is reachable, and on later poll passes elsewhere.
    pub async fn set_push(&self, settings: Option<crate::push::PushSettings>) -> Result<()> {
        with_engine!(self, |e| {
            e.set_push(settings)?;
            e.push_upkeep().await;
            Ok(())
        })
    }

    /// Current settings and per-network overrides.
    pub async fn push_settings(
        &self,
    ) -> (Option<crate::push::PushSettings>, Vec<(NetworkId, crate::push::NetworkPush)>) {
        self.inner.engine.lock().await.push_settings()
    }

    /// Override (or with `None`, stop overriding) the settings for one network.
    pub async fn set_network_push(
        &self,
        network: NetworkId,
        p: Option<crate::push::NetworkPush>,
    ) -> Result<()> {
        with_engine!(self, |e| {
            e.set_network_push(network, p)?;
            e.push_upkeep().await;
            Ok(())
        })
    }

    /// My live notify keys, each with the cap it was published for: give them to the
    /// notification extension so it can open previews
    /// ([`rainshadow_proto::wake::open_preview`] with the cap as associated data). Changes
    /// are announced with [`Event::PushKeysChanged`].
    pub async fn push_notify_keys(&self) -> zeroize::Zeroizing<Vec<crate::push::NotifyKey>> {
        self.inner.engine.lock().await.push_notify_keys()
    }

    /// For each of my live caps, the devices that may sign previews sealed for it, with
    /// the names to show (SPEC §8.9, #16). Not secret. Give them to the notification
    /// extension with the notify keys; changes are announced with [`Event::PushKeysChanged`].
    pub async fn push_rosters(&self) -> Vec<crate::push::PushRoster> {
        self.inner.engine.lock().await.push_rosters()
    }

    /// C21 `/why <msgid>`: the path a line took, from local knowledge.
    pub async fn message_path(&self, buffer: &BufferId, id: MsgId) -> Result<MessagePath> {
        self.inner.engine.lock().await.message_path(buffer, id)
    }
}

// ---------------------------------------------------------------------------------------
// file transfer helpers (SPEC §8.8)
// ---------------------------------------------------------------------------------------

const MISSING: &str = "\0file chunk missing";
const CORRUPT: &str = "\0file chunk damaged";

fn check_file_size(n: u64) -> Result<()> {
    let max = rainshadow_proto::files::MAX_FILE_SIZE;
    if n > max {
        return Err(ClientError::Invalid(format!(
            "file too large ({}; the limit is {})",
            rainshadow_proto::files::human_size(n),
            rainshadow_proto::files::human_size(max)
        )));
    }
    Ok(())
}

/// Run `job(i)` for every chunk of a file of `size` bytes, a few at a time; first error wins.
async fn for_each_chunk<F, Fut>(size: u64, job: F) -> Result<()>
where
    F: Fn(u32) -> Fut,
    Fut: std::future::Future<Output = Result<()>> + Send + 'static,
{
    let n = rainshadow_proto::files::chunk_count(size);
    let mut set = tokio::task::JoinSet::new();
    let mut next = 0u32;
    loop {
        while next < n && set.len() < crate::engine::files::FILE_PARALLELISM {
            set.spawn(job(next));
            next += 1;
        }
        match set.join_next().await {
            None => return Ok(()),
            Some(Ok(Ok(()))) => {}
            Some(Ok(Err(e))) => return Err(e),
            Some(Err(e)) => return Err(ClientError::Storage(format!("file transfer: {e}"))),
        }
    }
}
