//! Data transfer objects: the only shapes that cross the Tauri bridge into JavaScript.
//!
//! Rules (GUI.md §7):
//! * Display data only. Never secrets, keys, epoch state, mailbox IDs or write tokens.
//!   The one exception is dev mode (SPEC §10.1, `Dev*Dto`): mailbox IDs, epochs and a short
//!   ID of the write key's hash, for watching the protocol. Still never a secret.
//! * IDs are strings: network and channel = 32 hex chars (local handles; a channel is its
//!   group, never its name), member = base64url, msgid = 64 hex chars (the UI shows/uses
//!   prefixes like the TUI does).
//! * Every type here derives `ts_rs::TS`; `src/lib/api/bindings.ts` is generated from them.
//!   Regenerate with `UPDATE_BINDINGS=1 cargo test -p rainshadow-desktop bindings`; the test
//!   fails if the committed file is stale.

use rainshadow_core::{
    BufferCatchUp, BufferId, BufferInfo, CatchUp, ChannelId, ChannelInfo, ChatLine, ClientError, Compared,
    ComparedMark, DevGroup, DevInvite, DevMailbox, DevMember, DevNetworkInfo, Event, ForYouItem, ForYouReason,
    HistoryPage, InviteInfo, KeyStatus, LineKind, LineState, Member, MemberChange, MemberChangeKind, MessagePath,
    NetworkId, NetworkInfo, NotifyLevel, PendingInfo, PendingJoinInfo, Reaction, ReadPosition, ServerConnectivity,
    ServerEntry, ThreadSummary,
};
use rainshadow_proto::ids::{MemberId, MsgId};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

// ---------------------------------------------------------------------------------------
// IDs
// ---------------------------------------------------------------------------------------

pub fn network_to_str(n: &NetworkId) -> String {
    n.0.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn network_from_str(s: &str) -> Result<NetworkId, ErrorDto> {
    let bad = || ErrorDto::invalid(format!("bad network id {s:?}"));
    if s.len() != 32 || !s.is_ascii() {
        return Err(bad());
    }
    let mut out = [0u8; 16];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).map_err(|_| bad())?;
    }
    Ok(NetworkId(out))
}

pub fn channel_from_str(s: &str) -> Result<ChannelId, ErrorDto> {
    ChannelId::from_hex(s).ok_or_else(|| ErrorDto::invalid(format!("bad channel id {s:?}")))
}

pub fn msgid_from_str(s: &str) -> Result<MsgId, ErrorDto> {
    let bad = || ErrorDto::invalid(format!("bad message id {s:?}"));
    if s.len() != 64 || !s.is_ascii() {
        return Err(bad());
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).map_err(|_| bad())?;
    }
    Ok(MsgId(out))
}

pub fn member_from_str(s: &str) -> Result<MemberId, ErrorDto> {
    MemberId::from_b64(s).map_err(|_| ErrorDto::invalid(format!("bad member id {s:?}")))
}

// ---------------------------------------------------------------------------------------
// Buffers
// ---------------------------------------------------------------------------------------

/// A UI window. Mirrors `rainshadow_core::BufferId`. A channel is identified by its group
/// (32 hex chars), never by its name: show the buffer's `title`, and turn typed names into
/// a ref with `resolve_channel`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BufferRef {
    Status,
    Network { network: String },
    /// `id`: the channel's group ID, 32 hex (a channel is its group, never its name).
    Channel { network: String, id: String },
    Query { network: String, peer: String },
}

/// Every string that can come from another network member (text, nicks, topics, channel
/// and network names, reactions, part reasons inside notices) goes through this before it
/// reaches the webview: control and bidi/format characters are removed, as in the TUI.
/// Svelte escapes HTML, so this is about spoofing (RLO, zero-width), not injection.
fn clean(s: &str) -> String {
    rainshadow_core::strip_unsafe(s)
}

impl From<&BufferId> for BufferRef {
    fn from(b: &BufferId) -> Self {
        match b {
            BufferId::Status => BufferRef::Status,
            BufferId::Network(n) => BufferRef::Network { network: network_to_str(n) },
            BufferId::Channel { network, id: group } => BufferRef::Channel {
                network: network_to_str(network),
                id: group.to_hex(),
            },
            BufferId::Query { network, peer } => BufferRef::Query {
                network: network_to_str(network),
                peer: peer.to_b64(),
            },
        }
    }
}

impl TryFrom<&BufferRef> for BufferId {
    type Error = ErrorDto;
    fn try_from(b: &BufferRef) -> Result<Self, ErrorDto> {
        Ok(match b {
            BufferRef::Status => BufferId::Status,
            BufferRef::Network { network } => BufferId::Network(network_from_str(network)?),
            BufferRef::Channel { network, id: group } => BufferId::Channel {
                network: network_from_str(network)?,
                id: channel_from_str(group)?,
            },
            BufferRef::Query { network, peer } => BufferId::Query {
                network: network_from_str(network)?,
                peer: member_from_str(peer)?,
            },
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BufferDto {
    pub id: BufferRef,
    /// `status`, network name, `#chan` (`#chan~tag` if closed), or peer nick.
    pub title: String,
    pub topic: Option<String>,
    pub unread: usize,
    pub closed: bool,
    /// Listed channel that only members can add people to (`/mode invite`).
    pub invite_only: bool,
    /// Sidebar group of a listed channel, shared by every member; `None` = ungrouped.
    pub group: Option<String>,
    /// Unread lines that mention me; every unread line in a query counts. Reset by `mark_read`.
    pub mentions: usize,
    /// Newest line's timestamp (ms since epoch); 0 if the buffer is empty.
    pub last_activity_ms: u64,
    /// Unseen lines that need me (DMs, mentions, highlights, replies to me, followed
    /// threads); 0 for quiet buffers. The only count the sidebar shows (REDESIGN §0).
    pub for_you: usize,
    /// How loud this buffer is (`set_notify`).
    pub notify: NotifyLevelDto,
    /// Read position on this Mac, persisted across restarts.
    pub read: ReadPositionDto,
}

/// How loud a buffer is (`/notify all|you|quiet`). Quiet buffers never notify, show no dot
/// and count nothing as for you.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum NotifyLevelDto {
    #[default]
    All,
    ForYou,
    Quiet,
}

impl From<NotifyLevel> for NotifyLevelDto {
    fn from(n: NotifyLevel) -> Self {
        match n {
            NotifyLevel::All => NotifyLevelDto::All,
            NotifyLevel::ForYou => NotifyLevelDto::ForYou,
            NotifyLevel::Quiet => NotifyLevelDto::Quiet,
        }
    }
}

impl From<NotifyLevelDto> for NotifyLevel {
    fn from(n: NotifyLevelDto) -> Self {
        match n {
            NotifyLevelDto::All => NotifyLevel::All,
            NotifyLevelDto::ForYou => NotifyLevel::ForYou,
            NotifyLevelDto::Quiet => NotifyLevel::Quiet,
        }
    }
}

/// How far a buffer has been read, on this Mac only (nobody is told).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReadPositionDto {
    /// Lines with a `seq` below this were read; the unread divider goes above the first
    /// later line that isn't mine.
    pub seq: u64,
    /// Local time (ms) of the last `mark_read`: "3 new since you stepped away at 18:20".
    /// 0 = never.
    pub at_ms: u64,
    /// `seq` / `at_ms` before the last `mark_read` that passed unread lines: a view that
    /// marks read as it opens draws its divider here until the user moves on.
    pub prev_seq: u64,
    pub prev_at_ms: u64,
}

impl From<&ReadPosition> for ReadPositionDto {
    fn from(r: &ReadPosition) -> Self {
        ReadPositionDto { seq: r.seq, at_ms: r.at_ms, prev_seq: r.prev_seq, prev_at_ms: r.prev_at_ms }
    }
}

impl From<&BufferInfo> for BufferDto {
    fn from(b: &BufferInfo) -> Self {
        BufferDto {
            id: (&b.id).into(),
            title: clean(&b.title),
            topic: b.topic.as_deref().map(clean),
            unread: b.unread,
            closed: b.closed,
            invite_only: b.invite_only,
            group: b.group.as_deref().map(clean),
            mentions: b.mentions,
            last_activity_ms: b.last_activity_ms,
            for_you: b.for_you,
            notify: b.notify.into(),
            read: (&b.read).into(),
        }
    }
}

// ---------------------------------------------------------------------------------------
// Servers, networks, channels, members
// ---------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ServerDto {
    pub url: String,
    pub ttl_secs: u64,
}

impl From<&ServerEntry> for ServerDto {
    fn from(s: &ServerEntry) -> Self {
        ServerDto { url: s.url.clone(), ttl_secs: s.ttl_secs }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct NetworkDto {
    pub id: String,
    pub name: String,
    pub server_url: String,
    pub my_member: String,
    pub my_nick: String,
    /// Grouped hex, e.g. `5ac6 f8a0 75ca …`, for safety-number comparison.
    pub my_fingerprint: String,
    pub i_am_op: bool,
    pub member_count: usize,
}

impl From<&NetworkInfo> for NetworkDto {
    fn from(n: &NetworkInfo) -> Self {
        NetworkDto {
            id: network_to_str(&n.id),
            name: clean(&n.name),
            server_url: n.server_url.clone(),
            my_member: n.my_member.to_b64(),
            my_nick: clean(&n.my_nick),
            my_fingerprint: n.my_fingerprint.grouped(),
            i_am_op: n.i_am_op,
            member_count: n.member_count,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ChannelDto {
    /// The label name, with leading `#` (what `join_channel` takes for an open channel).
    pub name: String,
    /// What to show: `name` for open channels, `#name~tag` for closed ones.
    pub display: String,
    /// My buffer for it, if I'm in this very channel.
    pub buffer: Option<BufferRef>,
    pub topic: String,
    pub closed: bool,
    pub joined: bool,
    pub member_count: Option<usize>,
    /// I created this channel, so I may kick here without being a network op.
    pub i_created: bool,
    /// Listed, but joined only by invitation (`/join` is refused). Always false for closed ones.
    pub invite_only: bool,
    /// Sidebar group (listed channels only).
    pub group: Option<String>,
    /// I may rename it and change its mode and group: I'm in it and I created it or I'm a
    /// network op (listed channels only).
    pub can_manage: bool,
}

impl From<&ChannelInfo> for ChannelDto {
    fn from(c: &ChannelInfo) -> Self {
        ChannelDto {
            name: clean(&c.name),
            display: clean(&c.display),
            buffer: c.buffer.as_ref().map(BufferRef::from),
            topic: clean(&c.topic),
            closed: c.closed,
            joined: c.joined,
            member_count: c.member_count,
            i_created: c.i_created,
            invite_only: c.invite_only,
            group: c.group.as_deref().map(clean),
            can_manage: c.can_manage,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct MemberDto {
    pub id: String,
    pub nick: String,
    pub op: bool,
    /// Grouped hex.
    pub fingerprint: String,
    pub is_me: bool,
    /// Whether I compared their fingerprint with them, on this Mac (`mark_compared`).
    pub compared: ComparedDto,
}

impl From<&Member> for MemberDto {
    fn from(m: &Member) -> Self {
        MemberDto {
            id: m.id.to_b64(),
            nick: clean(&m.nick),
            op: m.op,
            fingerprint: m.fingerprint.grouped(),
            is_me: m.is_me,
            compared: m.compared.into(),
        }
    }
}

/// A local compared mark's state. UI copy never says "verified" or "trusted".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ComparedDto {
    #[default]
    Never,
    /// Compared on `at_ms` (local) and the key is still the one I compared.
    Yes { at_ms: u64 },
    /// I compared on `at_ms`, but their key changed since: say so loudly, compare again.
    KeyChanged { at_ms: u64 },
}

impl From<Compared> for ComparedDto {
    fn from(c: Compared) -> Self {
        match c {
            Compared::Never => ComparedDto::Never,
            Compared::Yes { at_ms } => ComparedDto::Yes { at_ms },
            Compared::KeyChanged { at_ms } => ComparedDto::KeyChanged { at_ms },
        }
    }
}

/// A compared mark as stored (`compared_marks`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ComparedMarkDto {
    pub network: String,
    pub member: String,
    /// Their nick when I compared.
    pub nick: String,
    /// Grouped hex: the fingerprint I compared.
    pub fingerprint: String,
    pub at_ms: u64,
}

impl From<&ComparedMark> for ComparedMarkDto {
    fn from(m: &ComparedMark) -> Self {
        ComparedMarkDto {
            network: network_to_str(&m.network),
            member: m.member.to_b64(),
            nick: clean(&m.nick),
            fingerprint: m.fingerprint.grouped(),
            at_ms: m.at_ms,
        }
    }
}

// ---------------------------------------------------------------------------------------
// Lines
// ---------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum LineKindDto {
    Privmsg,
    Action,
    Notice,
}

impl From<LineKind> for LineKindDto {
    fn from(k: LineKind) -> Self {
        match k {
            LineKind::Privmsg => LineKindDto::Privmsg,
            LineKind::Action => LineKindDto::Action,
            LineKind::Notice => LineKindDto::Notice,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReactionDto {
    pub emoji: String,
    pub nicks: Vec<String>,
}

impl From<&Reaction> for ReactionDto {
    fn from(r: &Reaction) -> Self {
        ReactionDto { emoji: clean(&r.emoji), nicks: r.nicks.iter().map(|n| clean(n)).collect() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ChatLineDto {
    /// 64 hex chars; None for notices.
    pub id: Option<String>,
    pub buffer: BufferRef,
    pub from: Option<String>,
    /// Sender nick, or a marker for notices (`-->` join, `<--` part, `--` other).
    pub nick: String,
    /// Sender-claimed ms since the Unix epoch (local time for notices).
    pub ts_ms: u64,
    pub kind: LineKindDto,
    pub text: String,
    pub reply_to: Option<String>,
    pub reply_count: usize,
    pub edited: bool,
    pub reactions: Vec<ReactionDto>,
    pub mine: bool,
    /// Highlight: mentions my nick in that network (word boundary, case-insensitive), or is
    /// any incoming line in a query. Never true for my own lines or notices. From core, so
    /// the TUI highlights the same lines.
    pub mentions_me: bool,
    /// Position in the buffer's local history (0 = oldest). Stable: use it to dedupe lines
    /// and as the `before` cursor for `history_before`.
    pub seq: u64,
    /// Delivery of my own lines: `pending` while queued in the outbox (server offline),
    /// `failed` when given up (see `failure`). Always `sent` for others' lines and notices.
    /// Changes arrive as `line_updated`.
    pub state: LineStateDto,
    /// Why delivery failed (display-ready); set only when `state` is `failed`.
    pub failure: Option<String>,
    /// A shared file; `text` is then its caption (may be empty).
    pub file: Option<FileDto>,
    /// Membership notices (seams): who joined or left, who did it and why. `text` is still
    /// the plain notice. In-progress seams settle via `seam_updated`.
    pub change: Option<MemberChangeDto>,
    /// Why this line needs me while it is unseen; null once seen, for my own lines and
    /// notices, and in quiet buffers. Drives the For you rows and notifications.
    pub for_you: Option<ForYouReasonDto>,
}

/// What a seam says happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MemberChangeKindDto {
    /// `actor` made the channel; `member` is them.
    Created,
    /// `member` joined on their own.
    Joined,
    /// `actor` added `member`.
    Added,
    /// `member` asked to leave and can still read until the removal lands ("leaving…").
    Leaving,
    Left,
    /// `member` left the network and is being taken out ("removing scarlet…").
    Removing,
    /// `actor` (if known) removed `member`.
    Removed,
}

impl From<MemberChangeKind> for MemberChangeKindDto {
    fn from(k: MemberChangeKind) -> Self {
        match k {
            MemberChangeKind::Created => MemberChangeKindDto::Created,
            MemberChangeKind::Joined => MemberChangeKindDto::Joined,
            MemberChangeKind::Added => MemberChangeKindDto::Added,
            MemberChangeKind::Leaving => MemberChangeKindDto::Leaving,
            MemberChangeKind::Left => MemberChangeKindDto::Left,
            MemberChangeKind::Removing => MemberChangeKindDto::Removing,
            MemberChangeKind::Removed => MemberChangeKindDto::Removed,
        }
    }
}

/// A membership change carried by its notice line (C16).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct MemberChangeDto {
    pub kind: MemberChangeKindDto,
    /// Member id (base64url); null only if unknown.
    pub member: Option<String>,
    /// Their nick when it happened.
    pub nick: String,
    /// `member` is me.
    pub me: bool,
    /// Who did it (null: they did it themselves, or the cascade).
    pub actor: Option<String>,
    pub actor_nick: Option<String>,
    /// Part reason, my own kick reason, or why ("no longer on the network").
    pub reason: Option<String>,
    /// How many can read from here on, only when known exactly; else say "earlier messages".
    pub can_read: Option<usize>,
    /// Leaving / removing: the change hasn't landed yet.
    pub in_progress: bool,
}

impl From<&MemberChange> for MemberChangeDto {
    fn from(c: &MemberChange) -> Self {
        MemberChangeDto {
            kind: c.kind.into(),
            member: c.member.map(|m| m.to_b64()),
            nick: clean(&c.nick),
            me: c.me,
            actor: c.actor.map(|m| m.to_b64()),
            actor_nick: c.actor_nick.as_deref().map(clean),
            reason: c.reason.as_deref().map(clean),
            can_read: c.can_read,
            in_progress: c.in_progress(),
        }
    }
}

/// A file shared on a line (SPEC §8.8). Bytes: `file_preview` (images), `file_media` (audio),
/// `file_pdf` (PDFs) or `save_file`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct FileDto {
    /// Sanitized (no path separators, control or bidi characters).
    pub name: String,
    /// The sender's claim; never render by it.
    pub mime: String,
    pub size: u64,
    /// The bytes are on this machine (sent or opened before): no server needed.
    pub cached: bool,
    /// Claimed to be a PNG/JPEG/GIF/WebP small enough to show inline. `file_preview` checks
    /// the real bytes and refuses anything else.
    pub previewable: bool,
    /// Claimed (by type or name) to be audio or a PDF: the card offers a player or a page
    /// preview. `file_media` / `file_pdf` sniff the real bytes and refuse anything else.
    pub media: Option<FileMediaDto>,
    /// `open_file` will hand it to its default app once saved: a document, picture, audio or
    /// video (`rainshadow_core::files::OPENABLE_EXTS`, as the TUI's `o`). Anything else is only
    /// saved and shown in Finder.
    pub openable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum FileMediaDto {
    Audio,
    Pdf,
}

/// Largest image shown inline (fetched automatically when its line is shown), and largest
/// PDF previewed.
pub const PREVIEW_MAX: u64 = 16 * 1024 * 1024;

/// The extension of a (sanitized) file name, lower case.
fn ext(name: &str) -> String {
    name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

/// `open_file` hands it to the default app: documents, pictures, audio and video only (the
/// same list as the TUI's `o`: `rainshadow_core::files::OPENABLE_EXTS`).
pub fn openable_name(name: &str) -> bool {
    rainshadow_core::files::openable_name(name)
}

fn media_kind(name: &str, mime: &str) -> Option<FileMediaDto> {
    let e = ext(name);
    if mime == "application/pdf" || e == "pdf" {
        Some(FileMediaDto::Pdf)
    } else if mime.starts_with("audio/") || matches!(e.as_str(), "mp3" | "m4a" | "aac" | "ogg" | "oga" | "opus" | "wav" | "flac") {
        Some(FileMediaDto::Audio)
    } else {
        None
    }
}

impl From<&rainshadow_core::FileInfo> for FileDto {
    fn from(f: &rainshadow_core::FileInfo) -> Self {
        let name = clean(&f.name);
        FileDto {
            media: media_kind(&name, &f.mime),
            openable: openable_name(&name),
            name,
            mime: f.mime.clone(),
            size: f.size,
            cached: f.cached,
            previewable: matches!(f.mime.as_str(), "image/png" | "image/jpeg" | "image/gif" | "image/webp")
                && f.size <= PREVIEW_MAX,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum LineStateDto {
    Sent,
    Pending,
    Failed,
}

impl From<&ChatLine> for ChatLineDto {
    fn from(l: &ChatLine) -> Self {
        let (state, failure) = state_dto(&l.state);
        ChatLineDto {
            id: l.id.map(|m| m.to_hex()),
            buffer: (&l.buffer).into(),
            from: l.from.map(|m| m.to_b64()),
            nick: clean(&l.nick),
            ts_ms: l.ts_ms,
            kind: l.kind.into(),
            text: clean(&l.text),
            reply_to: l.reply_to.map(|m| m.to_hex()),
            reply_count: l.reply_count,
            edited: l.edited,
            reactions: l.reactions.iter().map(Into::into).collect(),
            mine: l.mine,
            mentions_me: l.mentions_me,
            seq: l.seq,
            state,
            failure,
            file: l.file.as_ref().map(Into::into),
            change: l.change.as_ref().map(Into::into),
            for_you: l.for_you.as_ref().map(Into::into),
        }
    }
}

fn state_dto(s: &LineState) -> (LineStateDto, Option<String>) {
    match s {
        LineState::Sent => (LineStateDto::Sent, None),
        LineState::Pending => (LineStateDto::Pending, None),
        LineState::Failed(why) => (LineStateDto::Failed, Some(clean(why))),
    }
}

// ---------------------------------------------------------------------------------------
// Phase R (REDESIGN §11): catch-up, threads, message path. Local knowledge only.
// ---------------------------------------------------------------------------------------

/// Why a line needs me.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ForYouReasonDto {
    /// From the other person in a direct conversation.
    Direct,
    /// Mentions my nick.
    Mention,
    /// Contains one of my highlight words (as I added it).
    Highlight { word: String },
    /// A reply to a line of mine.
    ReplyToMe,
    /// A new reply in a thread I follow (`root`: 64 hex).
    FollowedThread { root: String },
}

impl From<&ForYouReason> for ForYouReasonDto {
    fn from(r: &ForYouReason) -> Self {
        match r {
            ForYouReason::Direct => ForYouReasonDto::Direct,
            ForYouReason::Mention => ForYouReasonDto::Mention,
            ForYouReason::Highlight(w) => ForYouReasonDto::Highlight { word: clean(w) },
            ForYouReason::ReplyToMe => ForYouReasonDto::ReplyToMe,
            ForYouReason::FollowedThread { root } => ForYouReasonDto::FollowedThread { root: root.to_hex() },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ForYouItemDto {
    pub line: ChatLineDto,
    pub reason: ForYouReasonDto,
}

impl From<&ForYouItem> for ForYouItemDto {
    fn from(i: &ForYouItem) -> Self {
        ForYouItemDto { line: (&i.line).into(), reason: (&i.reason).into() }
    }
}

/// What is new in one buffer since a read position (`since`, and each buffer in `catch_up`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BufferCatchUpDto {
    pub buffer: BufferDto,
    /// The position counted from.
    pub since_seq: u64,
    /// When that position was set (ms, local); 0 if unknown.
    pub since_ms: u64,
    /// Lines from others after `since_seq`.
    pub new_lines: usize,
    /// The newest lines after `since_seq` (up to the limit), oldest first, notices and my
    /// own included. Empty for quiet buffers in `catch_up`.
    pub lines: Vec<ChatLineDto>,
    /// More lines than `lines` holds.
    pub more: bool,
}

impl From<&BufferCatchUp> for BufferCatchUpDto {
    fn from(b: &BufferCatchUp) -> Self {
        BufferCatchUpDto {
            buffer: (&b.buffer).into(),
            since_seq: b.since_seq,
            since_ms: b.since_ms,
            new_lines: b.new_lines,
            lines: b.lines.iter().map(Into::into).collect(),
            more: b.more,
        }
    }
}

/// Everything new (`catch_up`): the Catch-up view and the sidebar's For you section.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct CatchUpDto {
    /// Buffers with something new, newest activity first.
    pub buffers: Vec<BufferCatchUpDto>,
    /// Every unseen line that needs me, newest first.
    pub for_you: Vec<ForYouItemDto>,
}

impl From<&CatchUp> for CatchUpDto {
    fn from(c: &CatchUp) -> Self {
        CatchUpDto {
            buffers: c.buffers.iter().map(Into::into).collect(),
            for_you: c.for_you.iter().map(Into::into).collect(),
        }
    }
}

/// One thread (`thread_summaries`, `thread_updated`): the hint sentence and the thread header.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ThreadSummaryDto {
    pub buffer: BufferRef,
    /// The thread's first line, 64 hex.
    pub root: String,
    pub replies: usize,
    /// Everyone who replied, in order of first reply, each once.
    pub repliers: Vec<String>,
    /// Newest reply (ms); 0 if none.
    pub last_reply_ms: u64,
    /// Replies from others not seen yet.
    pub new_replies: usize,
    pub following: bool,
}

impl From<&ThreadSummary> for ThreadSummaryDto {
    fn from(t: &ThreadSummary) -> Self {
        ThreadSummaryDto {
            buffer: (&t.buffer).into(),
            root: t.root.to_hex(),
            replies: t.replies,
            repliers: t.repliers.iter().map(|n| clean(n)).collect(),
            last_reply_ms: t.last_reply_ms,
            new_replies: t.new_replies,
            following: t.following,
        }
    }
}

/// What happened to a line on its way (`message_path`): the path popover and `/why`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct MessagePathDto {
    pub id: String,
    pub buffer: BufferRef,
    pub mine: bool,
    pub state: LineStateDto,
    /// Set only when `state` is `failed`.
    pub failure: Option<String>,
    /// Sender-claimed write time (ms).
    pub written_ms: u64,
    /// My lines: when it was sealed and the server took it (ms, local); null while queued
    /// or failed, for others' lines, and for lines from before this was recorded.
    pub sent_ms: Option<u64>,
    pub server_url: String,
    pub ttl_secs: u64,
    /// When the server drops it (ms).
    pub held_until_ms: u64,
    /// The group's other members now, sorted (seams say who joined since).
    pub members_now: Vec<String>,
}

impl From<&MessagePath> for MessagePathDto {
    fn from(p: &MessagePath) -> Self {
        let (state, failure) = state_dto(&p.state);
        MessagePathDto {
            id: p.id.to_hex(),
            buffer: (&p.buffer).into(),
            mine: p.mine,
            state,
            failure,
            written_ms: p.written_ms,
            sent_ms: p.sent_ms,
            server_url: p.server_url.clone(),
            ttl_secs: p.ttl_secs,
            held_until_ms: p.held_until_ms,
            members_now: p.members_now.iter().map(|n| clean(n)).collect(),
        }
    }
}

// ---------------------------------------------------------------------------------------
// Offline handling: outbox and connectivity
// ---------------------------------------------------------------------------------------

/// A message queued in core's outbox while its server is unreachable (`outbox`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct PendingDto {
    /// Message id (64 hex). For a say/action, the pending line's id: pass to `discard_pending`.
    pub id: String,
    pub buffer: BufferRef,
    /// Short display text ("hello", "/me waves", "edit: …", "react 👍").
    pub preview: String,
    pub created_ms: u64,
    pub attempts: u32,
    /// Last transient error (display-ready), if an attempt failed.
    pub last_error: Option<String>,
}

impl From<&PendingInfo> for PendingDto {
    fn from(p: &PendingInfo) -> Self {
        PendingDto {
            id: p.id.to_hex(),
            buffer: (&p.buffer).into(),
            preview: clean(&p.preview),
            created_ms: p.created_ms,
            attempts: p.attempts,
            last_error: p.last_error.as_deref().map(clean),
        }
    }
}

/// Reachability of one configured server (`connectivity`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ConnectivityDto {
    pub url: String,
    pub online: bool,
    /// When the current online/offline state began (ms since epoch).
    pub since_ms: u64,
    pub last_ok_ms: Option<u64>,
    /// Outbox messages waiting for this server.
    pub queued: usize,
    /// While offline: when core probes again (ms since epoch).
    pub next_retry_ms: Option<u64>,
}

impl From<&ServerConnectivity> for ConnectivityDto {
    fn from(c: &ServerConnectivity) -> Self {
        ConnectivityDto {
            url: c.url.clone(),
            online: c.online,
            since_ms: c.since_ms,
            last_ok_ms: c.last_ok_ms,
            queued: c.queued,
            next_retry_ms: c.next_retry_ms,
        }
    }
}

/// One page of history, oldest first (`history_before`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct HistoryPageDto {
    pub lines: Vec<ChatLineDto>,
    /// Pass back as `before` for the next older page; `null` = start of history reached.
    pub before: Option<u64>,
}

impl From<&HistoryPage> for HistoryPageDto {
    fn from(p: &HistoryPage) -> Self {
        HistoryPageDto { lines: p.lines.iter().map(Into::into).collect(), before: p.before }
    }
}

// ---------------------------------------------------------------------------------------
// Pending joins and invites
// ---------------------------------------------------------------------------------------

/// A network join waiting for the inviter's client to admit me.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct PendingJoinDto {
    /// Opaque handle for `cancel_join` (16 hex chars; not the invite secret).
    pub id: String,
    pub server_url: String,
    /// Inviter's fingerprint from the link, grouped hex. Show it so the user can compare.
    pub inviter_fingerprint: String,
    pub nick: String,
    /// When the request was sent (ms since epoch; 0 if unknown).
    pub since_ms: u64,
}

impl From<&PendingJoinInfo> for PendingJoinDto {
    fn from(p: &PendingJoinInfo) -> Self {
        PendingJoinDto {
            id: p.id.clone(),
            server_url: p.server_url.clone(),
            inviter_fingerprint: p.inviter_fingerprint.grouped(),
            nick: clean(&p.nick),
            since_ms: p.since_ms,
        }
    }
}

/// An invite link I created (the link itself is never stored for display).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct InviteDto {
    /// Opaque handle for `revoke_invite` (16 hex chars; not the invite secret).
    pub id: String,
    /// ms since epoch; 0 if unknown.
    pub created_ms: u64,
    /// Someone was admitted with it; used invites can't be revoked.
    pub used: bool,
    /// Who it's for, as I noted it (local only, never in the link or sent anywhere).
    pub note: Option<String>,
}

impl From<&InviteInfo> for InviteDto {
    fn from(i: &InviteInfo) -> Self {
        InviteDto { id: i.id.clone(), created_ms: i.created_ms, used: i.used, note: i.note.as_deref().map(clean) }
    }
}

// ---------------------------------------------------------------------------------------
// Dev mode (SPEC §10.1): display only, never secrets
// ---------------------------------------------------------------------------------------

/// A mailbox: the inner ID clients derive, the ID the server stores it under (both
/// base64url), and my cursor in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct DevMailboxDto {
    pub inner: String,
    pub stored: String,
    pub cursor: u64,
}

impl From<&DevMailbox> for DevMailboxDto {
    fn from(m: &DevMailbox) -> Self {
        DevMailboxDto { inner: m.inner.clone(), stored: m.stored.clone(), cursor: m.cursor }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct DevMemberDto {
    /// Member ID, hex.
    pub member: String,
    pub nick: String,
    /// Grouped hex.
    pub fingerprint: String,
    pub op: bool,
    pub me: bool,
}

impl From<&DevMember> for DevMemberDto {
    fn from(m: &DevMember) -> Self {
        DevMemberDto {
            member: m.member.clone(),
            nick: clean(&m.nick),
            fingerprint: m.fingerprint.clone(),
            op: m.op,
            me: m.me,
        }
    }
}

/// A channel or query.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct DevGroupDto {
    pub buffer: BufferRef,
    pub title: String,
    /// `channel`, `secret channel` or `query`.
    pub kind: String,
    /// MLS group ID, hex.
    pub group_id: String,
    pub epoch: u64,
    pub members: usize,
    pub mailbox: DevMailboxDto,
    /// The previous epoch's mailbox while it is still polled.
    pub prev_mailbox: Option<DevMailboxDto>,
    /// Open channels: the join slot at the current generation.
    pub join_slot: Option<DevMailboxDto>,
}

impl From<&DevGroup> for DevGroupDto {
    fn from(g: &DevGroup) -> Self {
        DevGroupDto {
            buffer: (&g.buffer).into(),
            title: clean(&g.title),
            kind: g.kind.clone(),
            group_id: g.group_id.clone(),
            epoch: g.epoch,
            members: g.members,
            mailbox: (&g.mailbox).into(),
            prev_mailbox: g.prev_mailbox.as_ref().map(Into::into),
            join_slot: g.join_slot.as_ref().map(Into::into),
        }
    }
}

/// An unused invite: its mailbox, never its secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct DevInviteDto {
    pub id: String,
    pub mailbox: String,
    pub created_ms: u64,
    pub expires_ms: u64,
}

impl From<&DevInvite> for DevInviteDto {
    fn from(i: &DevInvite) -> Self {
        DevInviteDto { id: i.id.clone(), mailbox: i.mailbox.clone(), created_ms: i.created_ms, expires_ms: i.expires_ms }
    }
}

/// Everything the Dev panel shows about one network (`dev_info`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct DevNetworkDto {
    /// Local network ID (the network's MLS group ID), hex.
    pub network_id: String,
    pub name: String,
    pub server_url: String,
    /// The network's ID on the server, base64url (empty while joining).
    pub server_network: String,
    /// Generation of the network secret and write key (rotated by every removal).
    pub generation: u32,
    /// The network group's MLS epoch.
    pub epoch: u64,
    pub my_member: String,
    pub my_fingerprint: String,
    /// First 8 bytes of the write key's hash, hex (empty while joining). Never the key.
    pub write_key_id: String,
    /// The current key's registration on the server is confirmed.
    pub key_registered: bool,
    pub network_mailbox: DevMailboxDto,
    pub prev_network_mailbox: Option<DevMailboxDto>,
    pub welcome_inbox: Option<DevMailboxDto>,
    /// The previous generation's Welcome inbox, while it is still polled.
    pub prev_welcome_inbox: Option<DevMailboxDto>,
    pub kp_store: Option<DevMailboxDto>,
    /// Unused invites.
    pub invites: Vec<DevInviteDto>,
    pub members: Vec<DevMemberDto>,
    pub groups: Vec<DevGroupDto>,
}

impl From<&DevNetworkInfo> for DevNetworkDto {
    fn from(d: &DevNetworkInfo) -> Self {
        let mb = |m: &Option<DevMailbox>| m.as_ref().map(DevMailboxDto::from);
        DevNetworkDto {
            network_id: d.network_id.clone(),
            name: clean(&d.name),
            server_url: d.server_url.clone(),
            server_network: d.server_network.clone(),
            generation: d.generation,
            epoch: d.epoch,
            my_member: d.my_member.clone(),
            my_fingerprint: d.my_fingerprint.clone(),
            write_key_id: d.write_key_id.clone(),
            key_registered: d.key_registered,
            network_mailbox: (&d.network_mailbox).into(),
            prev_network_mailbox: mb(&d.prev_network_mailbox),
            welcome_inbox: mb(&d.welcome_inbox),
            prev_welcome_inbox: mb(&d.prev_welcome_inbox),
            kp_store: mb(&d.kp_store),
            invites: d.invites.iter().map(Into::into).collect(),
            members: d.members.iter().map(Into::into).collect(),
            groups: d.groups.iter().map(Into::into).collect(),
        }
    }
}

/// The server's view of the network's current write key (`dev_check_key`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct KeyStatusDto {
    /// May write now.
    pub valid: bool,
    /// Seconds until it stops writing, if it has a successor (0 = already can't).
    pub expires_in: Option<u64>,
}

impl From<&KeyStatus> for KeyStatusDto {
    fn from(k: &KeyStatus) -> Self {
        KeyStatusDto { valid: k.valid, expires_in: k.expires_in }
    }
}

// ---------------------------------------------------------------------------------------
// Events (forwarded on the `rainshadow://event` channel)
// ---------------------------------------------------------------------------------------

/// Mirrors `rainshadow_core::Event`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EventDto {
    Line { line: ChatLineDto },
    LineUpdated { line: ChatLineDto },
    BufferOpened { buffer: BufferDto },
    BufferClosed { buffer: BufferRef },
    /// A channel was renamed: `from` no longer exists, `to` is the same buffer under its new
    /// name (history and unread counts moved with it). Move per-buffer UI state across.
    BufferRenamed { from: BufferRef, to: BufferDto },
    Topic { buffer: BufferRef, topic: String, by: Option<String> },
    MembersChanged { buffer: BufferRef },
    NetworkJoined { network: NetworkDto },
    DirectoryChanged { network: String },
    Status { buffer: BufferRef, text: String },
    Error { buffer: Option<BufferRef>, text: String },
    /// A buffer's unread/mention counts, topic, title or last activity changed. Replace it
    /// in the sidebar.
    BufferUpdated { buffer: BufferDto },
    /// A network's name, my nick/op status or member count changed.
    NetworkUpdated { network: NetworkDto },
    /// I left (or was removed from) a network. Its `buffer_closed` events come first.
    NetworkLeft { network: String },
    /// A server's reachability changed (only sent on change). Superseded by `connectivity`.
    ServerStatus { url: String, reachable: bool, last_ok_ms: Option<u64> },
    /// A server went offline or came back, or its queued-message count changed. Show the
    /// offline banner while any server is `online: false`; call `connectivity` for retry
    /// timing.
    Connectivity { server_url: String, online: bool, since_ms: u64, queued: usize },
    /// A discarded queued/failed message is gone for good: drop it from the view. Parents
    /// whose reply count changed arrive as `line_updated`.
    LineRemoved { buffer: BufferRef, id: String },
    /// An in-progress seam (no `id`) settled: replace the line with the same `buffer` and
    /// `seq`. Its `change` went from leaving/removing to left/removed.
    SeamUpdated { line: ChatLineDto },
    /// A thread's follow state, reply count or new-reply count changed.
    ThreadUpdated { thread: ThreadSummaryDto },
    /// Someone whose fingerprint I compared now has a different key. Say so loudly; a notice
    /// also goes to the network buffer.
    ComparedKeyChanged { network: String, member: String, nick: String, compared_ms: u64 },
    /// The event stream lagged and dropped events: re-query everything.
    Resync,
}

impl From<&Event> for EventDto {
    fn from(e: &Event) -> Self {
        match e {
            Event::Line(l) => EventDto::Line { line: l.into() },
            Event::LineUpdated(l) => EventDto::LineUpdated { line: l.into() },
            Event::BufferOpened(b) => EventDto::BufferOpened { buffer: b.into() },
            Event::BufferClosed(b) => EventDto::BufferClosed { buffer: b.into() },
            Event::BufferRenamed { from, to } => EventDto::BufferRenamed { from: from.into(), to: to.into() },
            Event::Topic { buffer, topic, by } => EventDto::Topic {
                buffer: buffer.into(),
                topic: clean(topic),
                by: by.as_deref().map(clean),
            },
            Event::MembersChanged(b) => EventDto::MembersChanged { buffer: b.into() },
            Event::NetworkJoined(n) => EventDto::NetworkJoined { network: n.into() },
            Event::DirectoryChanged(n) => EventDto::DirectoryChanged { network: network_to_str(n) },
            Event::Status { buffer, text } => EventDto::Status { buffer: buffer.into(), text: clean(text) },
            Event::Error { buffer, text } => EventDto::Error {
                buffer: buffer.as_ref().map(Into::into),
                text: clean(text),
            },
            Event::BufferUpdated(b) => EventDto::BufferUpdated { buffer: b.into() },
            Event::NetworkUpdated(n) => EventDto::NetworkUpdated { network: n.into() },
            Event::NetworkLeft(n) => EventDto::NetworkLeft { network: network_to_str(n) },
            Event::ServerStatus { url, reachable, last_ok_ms } => EventDto::ServerStatus {
                url: url.clone(),
                reachable: *reachable,
                last_ok_ms: *last_ok_ms,
            },
            Event::Connectivity { server_url, online, since_ms, queued } => EventDto::Connectivity {
                server_url: server_url.clone(),
                online: *online,
                since_ms: *since_ms,
                queued: *queued,
            },
            Event::LineRemoved { buffer, id } => {
                EventDto::LineRemoved { buffer: buffer.into(), id: id.to_hex() }
            }
            Event::SeamUpdated(l) => EventDto::SeamUpdated { line: l.into() },
            Event::ThreadUpdated(t) => EventDto::ThreadUpdated { thread: t.into() },
            Event::ComparedKeyChanged { network, member, nick, compared_ms } => EventDto::ComparedKeyChanged {
                network: network_to_str(network),
                member: member.to_b64(),
                nick: clean(nick),
                compared_ms: *compared_ms,
            },
        }
    }
}

// ---------------------------------------------------------------------------------------
// Command receipts (C19): `rainshadow_commands::effects`
// ---------------------------------------------------------------------------------------

/// Whether a command can be taken back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum UndoKindDto {
    /// Only this device changes; nobody else is told.
    Local,
    /// Another command puts things back.
    Reversible,
    /// Can't be taken back.
    Irreversible,
}

/// One labelled row of a receipt ("what happens", "who sees what", "the person affected",
/// "what the server sees", "undo").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct EffectRowDto {
    pub label: String,
    pub text: String,
}

/// A command's consequences with its arguments filled in (`command_effect`). Commands
/// without catalog text have none: show signature and usage only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct CommandEffectDto {
    /// Command words after the slash (`kick`, `network kick`).
    pub name: String,
    /// One line for a compact preview (the TUI shows this above its input).
    pub preview: String,
    pub rows: Vec<EffectRowDto>,
    pub undo: UndoKindDto,
}

impl CommandEffectDto {
    /// `vars`: argument values (`nick`, `chan`, `network`, `word`, `emoji`); missing ones get
    /// neutral words ("them", "this channel").
    pub fn new(e: &rainshadow_commands::effects::Effect, vars: &[(&str, &str)]) -> Self {
        use rainshadow_commands::effects::Undo;
        CommandEffectDto {
            name: e.name.into(),
            preview: e.preview(vars),
            rows: e.rows(vars).into_iter().map(|(label, text)| EffectRowDto { label: label.into(), text }).collect(),
            undo: match e.undo {
                Undo::Local(_) => UndoKindDto::Local,
                Undo::Reversible(_) => UndoKindDto::Reversible,
                Undo::Irreversible(_) => UndoKindDto::Irreversible,
            },
        }
    }
}

// ---------------------------------------------------------------------------------------
// Errors and app info
// ---------------------------------------------------------------------------------------

/// Every bridge command returns `Result<T, ErrorDto>`; JS sees a rejected promise with this.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ErrorDto {
    /// Stable machine-readable kind (`no_such_channel`, `not_permitted`, `invalid`, ...).
    pub kind: String,
    /// Human-readable message, already phrased for display.
    pub message: String,
}

impl ErrorDto {
    pub fn invalid(message: impl Into<String>) -> Self {
        ErrorDto { kind: "invalid".into(), message: message.into() }
    }
}

impl From<ClientError> for ErrorDto {
    fn from(e: ClientError) -> Self {
        let kind = match &e {
            ClientError::NoSuchNetwork => "no_such_network",
            ClientError::NoSuchBuffer => "no_such_buffer",
            ClientError::NoSuchChannel(_) => "no_such_channel",
            ClientError::AmbiguousChannel(_) => "ambiguous_channel",
            ClientError::NoSuchNick(_) => "no_such_nick",
            ClientError::NoServer => "no_server",
            ClientError::NotPermitted(_) => "not_permitted",
            ClientError::AmbiguousMsgId(_) => "ambiguous_msgid",
            ClientError::NoSuchMsgId(_) => "no_such_msgid",
            ClientError::Invalid(_) => "invalid",
            ClientError::NoKeyPackages => "no_key_packages",
            ClientError::Transport(_) => "transport",
            ClientError::Proto(_) => "protocol",
            ClientError::Mls(_) => "mls",
            ClientError::Storage(_) => "storage",
            ClientError::Locked(_) => "locked",
            ClientError::Offline(_) => "offline",
            ClientError::Encrypted(_) => "encrypted",
            ClientError::WrongPasscode => "wrong_passcode",
        };
        ErrorDto { kind: kind.into(), message: e.to_string() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct AppInfoDto {
    pub version: String,
    pub data_dir: String,
    /// `RAINSHADOW_DATA_DIR` pins the data dir (the UI can't switch it).
    pub data_dir_from_env: bool,
    pub poll_ms: u64,
    /// Set when the core could not open the data dir (e.g. another rainshadow client has it
    /// open). Every other core command then fails with kind `startup`; show this message
    /// with a Retry button that calls `retry_startup`.
    pub startup_error: Option<String>,
    /// The data dir is encrypted and not unlocked yet (SPEC §9.1): show the unlock screen
    /// (`unlock` / `unlock_touch_id`) before anything else. The core isn't running.
    pub locked: bool,
    /// Offer "Unlock with Touch ID" on the unlock screen.
    pub touch_id_unlock: bool,
}

/// Encryption at rest for Settings (SPEC §9.1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct EncryptionDto {
    pub encrypted: bool,
    /// A Touch ID (Keychain) unlock is set up.
    pub touch_id: bool,
    /// Touch ID unlock can be set up in this build on this Mac.
    pub touch_id_available: bool,
    /// Why not, when it isn't (unsigned build, no Touch ID, …). Display-ready.
    pub touch_id_unavailable_reason: Option<String>,
    pub min_passcode_len: u32,
}

// ---------------------------------------------------------------------------------------
// App events (on the `rainshadow://app` channel): native UI → webview
// ---------------------------------------------------------------------------------------

/// Menu bar actions. The menu item id is the snake_case name.
///
/// Phase R: `status_buffer` and `prev_unread` are no longer in the menu (⌘0 is `catch_up`;
/// the status buffer's notices live in Catch-up). `next_unread` stays as "Next for You" with
/// no shortcut: ⌥A and ⌥↑/⌥↓ (select a line) are the webview's, matched on `KeyboardEvent.code`.
/// `toggle_nicklist` (⌘⇧L) now means the Who can read panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MenuAction {
    Settings,
    NewNetwork,
    JoinNetwork,
    Invite,
    NewChannel,
    ToggleNicklist,
    ToggleMsgids,
    ThemeSystem,
    ThemeDark,
    ThemeLight,
    StatusBuffer,
    QuickSwitcher,
    PrevBuffer,
    NextBuffer,
    NextUnread,
    PrevUnread,
    Find,
    /// ⌘0: open Catch-up (the GUI's buffer 0).
    CatchUp,
    /// ⌘⇧D: switch the current buffer between Letter and Log.
    ToggleDensity,
    /// ⌘/: the keys sheet.
    KeysSheet,
    /// ⌘⇧F: search all buffers.
    SearchAll,
}

impl MenuAction {
    pub const ALL: [MenuAction; 21] = [
        MenuAction::Settings,
        MenuAction::NewNetwork,
        MenuAction::JoinNetwork,
        MenuAction::Invite,
        MenuAction::NewChannel,
        MenuAction::ToggleNicklist,
        MenuAction::ToggleMsgids,
        MenuAction::ThemeSystem,
        MenuAction::ThemeDark,
        MenuAction::ThemeLight,
        MenuAction::StatusBuffer,
        MenuAction::QuickSwitcher,
        MenuAction::PrevBuffer,
        MenuAction::NextBuffer,
        MenuAction::NextUnread,
        MenuAction::PrevUnread,
        MenuAction::Find,
        MenuAction::CatchUp,
        MenuAction::ToggleDensity,
        MenuAction::KeysSheet,
        MenuAction::SearchAll,
    ];

    /// The menu item id (= the serde name).
    pub fn id(self) -> String {
        match serde_json::to_value(self) {
            Ok(serde_json::Value::String(s)) => s,
            _ => unreachable!("unit variants serialize to strings"),
        }
    }

    pub fn from_id(id: &str) -> Option<MenuAction> {
        serde_json::from_value(serde_json::Value::String(id.to_string())).ok()
    }
}

/// Native-side events for the webview on [`crate::bridge::APP_CHANNEL`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AppEventDto {
    /// A menu item (or its keyboard shortcut) was chosen.
    Menu { action: MenuAction },
    /// Switch to this buffer (the user activated the app right after a notification for it).
    OpenBuffer { buffer: BufferRef },
}

// ---------------------------------------------------------------------------------------
// TypeScript bindings
// ---------------------------------------------------------------------------------------

/// Path of the generated bindings, relative to this crate.
pub const BINDINGS_PATH: &str = "../src/lib/api/bindings.ts";

/// The full text of `src/lib/api/bindings.ts`.
pub fn bindings() -> String {
    let cfg = ts_rs::Config::new().with_large_int("number");
    let decls = [
        BufferRef::decl(&cfg),
        NotifyLevelDto::decl(&cfg),
        ReadPositionDto::decl(&cfg),
        BufferDto::decl(&cfg),
        ServerDto::decl(&cfg),
        NetworkDto::decl(&cfg),
        ChannelDto::decl(&cfg),
        ComparedDto::decl(&cfg),
        MemberDto::decl(&cfg),
        ComparedMarkDto::decl(&cfg),
        LineKindDto::decl(&cfg),
        ReactionDto::decl(&cfg),
        LineStateDto::decl(&cfg),
        FileDto::decl(&cfg),
        FileMediaDto::decl(&cfg),
        MemberChangeKindDto::decl(&cfg),
        MemberChangeDto::decl(&cfg),
        ChatLineDto::decl(&cfg),
        ForYouReasonDto::decl(&cfg),
        ForYouItemDto::decl(&cfg),
        BufferCatchUpDto::decl(&cfg),
        CatchUpDto::decl(&cfg),
        ThreadSummaryDto::decl(&cfg),
        MessagePathDto::decl(&cfg),
        UndoKindDto::decl(&cfg),
        EffectRowDto::decl(&cfg),
        CommandEffectDto::decl(&cfg),
        HistoryPageDto::decl(&cfg),
        PendingJoinDto::decl(&cfg),
        InviteDto::decl(&cfg),
        DevMailboxDto::decl(&cfg),
        DevMemberDto::decl(&cfg),
        DevGroupDto::decl(&cfg),
        DevInviteDto::decl(&cfg),
        DevNetworkDto::decl(&cfg),
        KeyStatusDto::decl(&cfg),
        PendingDto::decl(&cfg),
        ConnectivityDto::decl(&cfg),
        EventDto::decl(&cfg),
        ErrorDto::decl(&cfg),
        AppInfoDto::decl(&cfg),
        EncryptionDto::decl(&cfg),
        MenuAction::decl(&cfg),
        AppEventDto::decl(&cfg),
        crate::settings::ThemeDto::decl(&cfg),
        crate::settings::NotificationDetail::decl(&cfg),
        crate::settings::Density::decl(&cfg),
        crate::settings::CatchUpOnLaunch::decl(&cfg),
        crate::settings::SettingsDto::decl(&cfg),
        rainshadow_commands::NotifyChoice::decl(&cfg),
        rainshadow_commands::PrivacyTopic::decl(&cfg),
        rainshadow_commands::Command::decl(&cfg),
    ];
    let mut out = String::from(
        "// GENERATED by apps/rainshadow-desktop/src-tauri/src/dto.rs (ts-rs). Do not edit.\n\
         // Regenerate: UPDATE_BINDINGS=1 cargo test -p rainshadow-desktop bindings\n",
    );
    for d in decls {
        out.push_str("\nexport ");
        out.push_str(&d);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_media_and_openable() {
        assert_eq!(media_kind("a.pdf", "application/octet-stream"), Some(FileMediaDto::Pdf));
        assert_eq!(media_kind("a.bin", "application/pdf"), Some(FileMediaDto::Pdf));
        assert_eq!(media_kind("tone.OPUS", "application/octet-stream"), Some(FileMediaDto::Audio));
        assert_eq!(media_kind("a.m4a", "audio/mp4"), Some(FileMediaDto::Audio));
        assert_eq!(media_kind("a.png", "image/png"), None);
        assert!(openable_name("notes.PDF") && openable_name("song.mp3") && openable_name("a.docx"));
        for bad in ["Installer.app", "run.command", "x.SH", "setup.pkg", "a.dmg", "Makefile", "link.webloc", "a.zip"] {
            assert!(!openable_name(bad), "{bad}");
        }
    }

    #[test]
    fn bindings_are_up_to_date() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(BINDINGS_PATH);
        let want = bindings();
        if std::env::var_os("UPDATE_BINDINGS").is_some() {
            std::fs::write(&path, &want).unwrap();
            return;
        }
        let have = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            have == want,
            "{} is stale; run: UPDATE_BINDINGS=1 cargo test -p rainshadow-desktop bindings",
            path.display()
        );
    }

    #[test]
    fn ids_round_trip() {
        let n = NetworkId([7; 16]);
        assert_eq!(network_from_str(&network_to_str(&n)).unwrap(), n);
        let m = MsgId([9; 32]);
        assert_eq!(msgid_from_str(&m.to_hex()).unwrap(), m);
        let b = BufferId::Query { network: n, peer: MemberId([3; 16]) };
        let r: BufferRef = (&b).into();
        assert_eq!(BufferId::try_from(&r).unwrap(), b);
        assert!(network_from_str("zz").is_err());
    }

    #[test]
    fn events_serialize_with_type_tag() {
        let e = EventDto::BufferClosed { buffer: BufferRef::Status };
        assert_eq!(
            serde_json::to_string(&e).unwrap(),
            r#"{"type":"buffer_closed","buffer":{"kind":"status"}}"#
        );
    }

    const NET: NetworkId = NetworkId([7; 16]);

    fn chan() -> BufferId {
        BufferId::Channel { network: NET, id: ChannelId([3; 16]) }
    }

    fn info() -> BufferInfo {
        BufferInfo {
            id: chan(),
            title: "#general".into(),
            topic: Some("click".into()),
            unread: 4,
            closed: false,
            invite_only: true,
            group: Some("Pro\u{202e}jects".into()),
            mentions: 2,
            last_activity_ms: 1_700_000_000_000,
            for_you: 3,
            notify: NotifyLevel::ForYou,
            read: ReadPosition { seq: 10, at_ms: 20, prev_seq: 5, prev_at_ms: 15 },
        }
    }

    fn line() -> ChatLine {
        ChatLine {
            id: Some(MsgId([9; 32])),
            buffer: chan(),
            from: Some(MemberId([3; 16])),
            nick: "blackberry".into(),
            ts_ms: 5,
            kind: LineKind::Action,
            text: "breaches".into(),
            reply_to: Some(MsgId([8; 32])),
            reply_count: 1,
            edited: true,
            reactions: vec![Reaction { emoji: "🌊".into(), nicks: vec!["tahlequah".into()] }],
            mine: false,
            mentions_me: true,
            seq: 42,
            state: Default::default(),
            file: None,
            change: None,
            for_you: Some(ForYouReason::Mention),
        }
    }

    /// Inputs the GUI's mock parser (src/lib/api/mock.ts `parseMock`) must parse exactly like
    /// rainshadow-commands. The expected results are generated from the real parser into
    /// `commands.fixture.json`; a vitest checks the mock against it (review L5).
    const PARSE_CASES: &[&str] = &[
        "", "   ", "hello pod", "//not a command", "/me breaches", "/me",
        "/server add http://h:7878 tok", "/server add http://h:7878", "/server list", "/server",
        "/network create kpod", "/network create kpod alice",
        "/network create rainshadow://h:7878/create?v=3&tls=0&t=abc kpod",
        "/network create rainshadow://h:7878/create?v=3&tls=0&t=abc kpod alice",
        "/network create rainshadow://h:7878/create?v=3&tls=0&t=abc", "/network invite",
        "/network kick carol", "/network kick carol too noisy", "/network kick",
        "/network join rainshadow://h/join?v=3 bob", "/network join bob", "/network join",
        "/network list", "/network", "/network leave", "/network part", "/network pending",
        "/network cancel 0123456789abcdef", "/network invites", "/network revoke 0123456789abcdef",
        "/network bogus", "/nick tahlequah", "/nick", "/join #general", "/join general",
        "/join #Ops +s", "/join #Ops secret", "/join #Ops +i", "/join #Ops closed", "/join ops open", "/join #ops closed now", "/join #ops +x", "/join", "/invite bob", "/invite bob #ops", "/invite", "/part",
        "/part bye all", "/topic", "/topic new topic here", "/list", "/names", "/whois bob",
        "/whois", "/query blackberry", "/query", "/msg bob hi there", "/msg #general hi", "/msg bob",
        "/reply a64a yes", "/reply a64a", "/thread a64a", "/thread", "/edit a64a fixed",
        "/edit a64a", "/react a64a 🌊", "/react a64a", "/op bob", "/deop bob", "/op",
        "/kick bob", "/kick bob #general", "/kick bob #general too noisy", "/kick bob too noisy",
        "/kick", "/search orca", "/find orca", "/search", "/unread a64a", "/unread",
        "/buffer 3", "/buffer", "/close", "/poll", "/ids", "/help", "/help kick", "/quit",
        "/frobnicate", "/QUERY Blackberry", "/rename #lobby", "/rename Lobby", "/rename",
        "/rename #a #b", "/mode", "/mode invite", "/mode Invite-Only", "/mode open", "/mode +i",
        "/group", "/group  Side projects ", "/ungroup", "/dev", "/dev on", "/dev OFF", "/dev maybe",
        "/attach ~/a.png", "/attach ~/a.png look at this", "/attach \"My Report.pdf\" q3",
        "/attach /Users/v/My\\ Report.pdf", "/upload a.txt", "/attach", "/save a64a",
        "/save a64a ~/x.pdf", "/save a64a two words", "/save xyz", "/save", "/save ~/Desktop",
        "/save \"./out dir\"", "/save x.pdf", "/open", "/open A64A", "/open a64a b", "/open xyz",
        // phase R (REDESIGN §5, §12)
        "/network invite for granny from the meetup", "/catchup", "/catch-up", "/catchup now", "/done",
        "/done jpod", "/done a b", "/follow", "/follow a64a", "/follow xyz", "/unfollow a64a",
        "/notify", "/notify all", "/notify You", "/notify quiet", "/notify loud", "/highlight",
        "/highlight list", "/highlight add orca", "/highlight del orca", "/highlight add", "/hl add click",
        "/verify blackberry", "/verify", "/unverify blackberry", "/why a64a", "/why", "/privacy",
        "/privacy server", "/privacy network", "/privacy here", "/privacy elsewhere", "/next", "/back",
    ];

    fn parse_fixture() -> String {
        let cases: Vec<serde_json::Value> = PARSE_CASES
            .iter()
            .map(|input| match rainshadow_commands::parse(input) {
                Ok(c) => serde_json::json!({ "input": input, "ok": c }),
                Err(m) => serde_json::json!({
                    "input": input,
                    "error": if m.is_empty() { "empty" } else { "usage" },
                }),
            })
            .collect();
        let mut s = serde_json::to_string_pretty(&cases).unwrap();
        s.push('\n');
        s
    }

    #[test]
    fn command_fixture_is_up_to_date() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/lib/api/commands.fixture.json");
        let want = parse_fixture();
        if std::env::var_os("UPDATE_BINDINGS").is_some() {
            std::fs::write(&path, &want).unwrap();
            return;
        }
        let have = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            have == want,
            "commands.fixture.json is stale: UPDATE_BINDINGS=1 cargo test -p rainshadow-desktop fixture"
        );
    }

    /// Write (UPDATE_BINDINGS=1) or check a file generated from Rust for the frontend.
    fn generated(rel: &str, want: String) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(rel);
        if std::env::var_os("UPDATE_BINDINGS").is_some() {
            std::fs::write(&path, &want).unwrap();
            return;
        }
        let have = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(have == want, "{rel} is stale: UPDATE_BINDINGS=1 cargo test -p rainshadow-desktop fixture");
    }

    fn pretty(v: &impl serde::Serialize) -> String {
        let mut s = serde_json::to_string_pretty(v).unwrap();
        s.push('\n');
        s
    }

    /// Messages the app's markdown port (src/lib/markdown.ts) must parse exactly like
    /// `rainshadow_commands::markdown` (the TUI's).
    const MARKDOWN_CASES: &[&str] = &[
        "", "hello pod", "a **bold** move", "*i* _j_ ***both*** ~~gone~~", "*a **b** c*",
        "snake_case_name", "2 * 3 * 4", "**unclosed", "a ** b ** c", "~5 min", "~single~",
        "file_*.rs", r"\*not\* italic", r"C:\path", "run `cargo *test*` now", "`` a ` b ``",
        "a ` b", "*a `*` b*", "see https://example.org/x_(y).", "[the docs](https://ex.org/d) ok",
        "[x](javascript:alert(1))", "xhttp://a.b", "https://a.b/_x_", "**see https://a.b/c**",
        "# Title\n> quoted *bit*\n- one\n  - two\n3. three\nplain #general\n#nothash", ">_<", ">",
        "```rust\nfn main() {}\n  x\n```\nafter", "```ls -la```", "```oops\nmore", "```\n**x**\n```",
        "```two words\nbody\n```", "1) first\n10. tenth\n1234. no", "+ plus\n\t- tab", "## h2 **b**\n### h3\n#### h4",
        "line one\r\nline two", "🧑‍🔬 *orcá* _salmón_ **日本**", "_a_b_", "a_b_ c", "__dunder__ x",
        "* item with *it*", "-not a list", "*", "**", "``", "[](https://a.b)", "[a](https://a.b c)",
    ];

    #[test]
    fn markdown_fixture_is_up_to_date() {
        let cases: Vec<serde_json::Value> = MARKDOWN_CASES
            .iter()
            .map(|input| {
                serde_json::json!({
                    "input": input,
                    "blocks": rainshadow_commands::markdown::parse(input),
                    "plain": rainshadow_commands::markdown::plain(input),
                })
            })
            .collect();
        generated("src/lib/markdown.fixture.json", pretty(&cases));
    }

    #[test]
    fn palette_fixtures_are_up_to_date() {
        use rainshadow_commands::palette;
        generated("src/lib/palette.catalog.json", pretty(&palette::CATALOG));
        let cases: Vec<serde_json::Value> = palette::FUZZY_CASES
            .iter()
            .map(|(q, t)| serde_json::json!({ "query": q, "target": t, "score": palette::fuzzy_score(q, t) }))
            .collect();
        generated("src/lib/fuzzy.fixture.json", pretty(&cases));
    }

    /// The command catalog's effect text (C19), for the mock backend and a vitest of the
    /// receipt's TS `fill`: the raw templates, and every effect filled with no arguments and
    /// with sample ones, as `command_effect` returns it.
    #[test]
    fn effects_fixture_is_up_to_date() {
        use rainshadow_commands::effects::EFFECTS;
        let sample = [("nick", "scarlet"), ("chan", "#offshore~n7edv4"), ("network", "jpod"), ("word", "orca"), ("emoji", "🌊")];
        let cases: Vec<serde_json::Value> = EFFECTS
            .iter()
            .map(|e| {
                serde_json::json!({
                    "template": e,
                    "empty": CommandEffectDto::new(e, &[]),
                    "sample": CommandEffectDto::new(e, &sample),
                })
            })
            .collect();
        generated("src/lib/effects.fixture.json", pretty(&serde_json::json!({ "sample_vars": sample, "effects": cases })));
    }

    #[test]
    fn command_effects_fill_and_label() {
        let k = CommandEffectDto::new(rainshadow_commands::effects::effect("kick").unwrap(), &[("nick", "scarlet")]);
        assert_eq!((k.name.as_str(), k.undo), ("kick", UndoKindDto::Irreversible));
        assert!(k.preview.starts_with("Removes scarlet from this channel"), "{}", k.preview);
        let labels: Vec<_> = k.rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, ["what happens", "who sees what", "the person affected", "what the server sees", "undo"]);
        assert!(k.rows.iter().all(|r| !r.text.contains('{')));
    }

    #[test]
    fn remote_strings_are_stripped_of_spoofing_chars() {
        let mut l = line();
        l.nick = "mal\u{202e}lory".into();
        l.text = "pay \u{202e}0001\u{200b} now\u{7}".into();
        l.reactions = vec![Reaction { emoji: "🌊\u{202e}".into(), nicks: vec!["x\u{2066}y".into()] }];
        let d = ChatLineDto::from(&l);
        assert_eq!(d.nick, "mallory");
        assert_eq!(d.text, "pay 0001 now");
        assert_eq!(d.reactions[0].emoji, "🌊");
        assert_eq!(d.reactions[0].nicks, vec!["xy".to_string()]);
        let ev = EventDto::from(&Event::Topic {
            buffer: chan(),
            topic: "t\u{202e}opic".into(),
            by: Some("a\u{200f}b".into()),
        });
        let EventDto::Topic { topic, by, .. } = ev else { panic!() };
        assert_eq!((topic.as_str(), by.as_deref()), ("topic", Some("ab")));
        let mut n = net();
        n.name = "j\u{202e}pod".into();
        assert_eq!(NetworkDto::from(&n).name, "jpod");
    }

    fn net() -> NetworkInfo {
        NetworkInfo {
            id: NET,
            name: "jpod".into(),
            server_url: "http://127.0.0.1:7878".into(),
            my_member: MemberId([1; 16]),
            my_nick: "alice".into(),
            my_fingerprint: rainshadow_core::Fingerprint([0xab; 16]),
            i_am_op: true,
            member_count: 3,
        }
    }

    fn tag(e: &EventDto) -> String {
        serde_json::to_value(e).unwrap()["type"].as_str().unwrap().to_string()
    }

    /// Every core event variant has a real DTO (no catch-all to `resync`), with the right tag.
    #[test]
    fn every_core_event_converts() {
        let cases: Vec<(Event, &str)> = vec![
            (Event::Line(line()), "line"),
            (Event::LineUpdated(line()), "line_updated"),
            (Event::BufferOpened(info()), "buffer_opened"),
            (Event::BufferClosed(chan()), "buffer_closed"),
            (Event::BufferRenamed { from: chan(), to: info() }, "buffer_renamed"),
            (Event::Topic { buffer: chan(), topic: "t".into(), by: Some("alice".into()) }, "topic"),
            (Event::MembersChanged(chan()), "members_changed"),
            (Event::NetworkJoined(net()), "network_joined"),
            (Event::DirectoryChanged(NET), "directory_changed"),
            (Event::Status { buffer: BufferId::Status, text: "s".into() }, "status"),
            (Event::Error { buffer: None, text: "e".into() }, "error"),
            (Event::BufferUpdated(info()), "buffer_updated"),
            (Event::NetworkUpdated(net()), "network_updated"),
            (Event::NetworkLeft(NET), "network_left"),
            (
                Event::ServerStatus { url: "http://x".into(), reachable: false, last_ok_ms: Some(1) },
                "server_status",
            ),
            (Event::LineRemoved { buffer: chan(), id: MsgId([7; 32]) }, "line_removed"),
            (
                Event::Connectivity { server_url: "http://x".into(), online: false, since_ms: 1, queued: 2 },
                "connectivity",
            ),
            (Event::SeamUpdated(line()), "seam_updated"),
            (Event::ThreadUpdated(summary()), "thread_updated"),
            (
                Event::ComparedKeyChanged {
                    network: NET,
                    member: MemberId([3; 16]),
                    nick: "black\u{202e}berry".into(),
                    compared_ms: 4,
                },
                "compared_key_changed",
            ),
        ];
        for (ev, want) in cases {
            assert_eq!(tag(&EventDto::from(&ev)), want, "{ev:?}");
        }
        assert_eq!(
            EventDto::from(&Event::NetworkLeft(NET)),
            EventDto::NetworkLeft { network: "07".repeat(16) }
        );
        assert_eq!(
            EventDto::from(&Event::ServerStatus { url: "u".into(), reachable: true, last_ok_ms: None }),
            EventDto::ServerStatus { url: "u".into(), reachable: true, last_ok_ms: None }
        );
        assert_eq!(
            EventDto::from(&Event::ComparedKeyChanged {
                network: NET,
                member: MemberId([3; 16]),
                nick: "black\u{202e}berry".into(),
                compared_ms: 4,
            }),
            EventDto::ComparedKeyChanged {
                network: "07".repeat(16),
                member: MemberId([3; 16]).to_b64(),
                nick: "blackberry".into(),
                compared_ms: 4,
            }
        );
    }

    #[test]
    fn line_and_buffer_fields_map() {
        let l = ChatLineDto::from(&line());
        assert_eq!(l.id.as_deref(), Some("09".repeat(32).as_str()));
        assert_eq!(l.reply_to.as_deref(), Some("08".repeat(32).as_str()));
        assert_eq!(l.kind, LineKindDto::Action);
        assert!(l.mentions_me && l.edited && !l.mine);
        assert_eq!((l.seq, l.reply_count, l.ts_ms), (42, 1, 5));
        assert_eq!(l.reactions, vec![ReactionDto { emoji: "🌊".into(), nicks: vec!["tahlequah".into()] }]);
        assert_eq!(l.for_you, Some(ForYouReasonDto::Mention));

        let b = BufferDto::from(&info());
        assert_eq!((b.unread, b.mentions, b.last_activity_ms), (4, 2, 1_700_000_000_000));
        assert_eq!(b.id, BufferRef::Channel { network: "07".repeat(16), id: "03".repeat(16) });
        assert!(b.invite_only);
        assert_eq!(b.group.as_deref(), Some("Projects"), "group names are stripped like topics");

        let n = NetworkDto::from(&net());
        assert_eq!(n.my_fingerprint, rainshadow_core::Fingerprint([0xab; 16]).grouped());
        assert_eq!(n.id, "07".repeat(16));
    }

    #[test]
    fn offline_shapes_map() {
        let mut l = line();
        l.mine = true;
        l.state = LineState::Pending;
        let d = ChatLineDto::from(&l);
        assert_eq!((d.state, d.failure.as_deref()), (LineStateDto::Pending, None));
        l.state = LineState::Failed("server rejected it\u{202e}".into());
        let d = ChatLineDto::from(&l);
        assert_eq!((d.state, d.failure.as_deref()), (LineStateDto::Failed, Some("server rejected it")));
        assert_eq!(ChatLineDto::from(&line()).state, LineStateDto::Sent);

        let p = PendingDto::from(&PendingInfo {
            id: MsgId([9; 32]),
            buffer: chan(),
            preview: "hello".into(),
            created_ms: 3,
            attempts: 2,
            last_error: Some("timed out".into()),
        });
        assert_eq!((p.id, p.preview.as_str(), p.attempts), ("09".repeat(32), "hello", 2));
        assert_eq!(p.buffer, BufferRef::Channel { network: "07".repeat(16), id: "03".repeat(16) });

        let c = ConnectivityDto::from(&ServerConnectivity {
            url: "http://mini:7878".into(),
            online: false,
            since_ms: 10,
            last_ok_ms: Some(5),
            queued: 3,
            next_retry_ms: Some(18),
        });
        assert_eq!((c.online, c.queued, c.next_retry_ms), (false, 3, Some(18)));
        assert_eq!(ErrorDto::from(ClientError::Offline("mini is offline".into())).kind, "offline");
    }

    #[test]
    fn paging_pending_and_invites_map() {
        let p = HistoryPageDto::from(&HistoryPage { lines: vec![line()], before: Some(41) });
        assert_eq!((p.lines.len(), p.before), (1, Some(41)));

        let j = PendingJoinDto::from(&PendingJoinInfo {
            id: "00112233aabbccdd".into(),
            server_url: "http://x".into(),
            inviter_fingerprint: rainshadow_core::Fingerprint([0xcd; 16]),
            nick: "bob".into(),
            since_ms: 7,
        });
        assert_eq!(j.inviter_fingerprint, rainshadow_core::Fingerprint([0xcd; 16]).grouped());
        assert_eq!((j.id.as_str(), j.nick.as_str(), j.since_ms), ("00112233aabbccdd", "bob", 7));

        let i = InviteDto::from(&InviteInfo {
            id: "ffeeddccbbaa9988".into(),
            created_ms: 3,
            used: true,
            note: Some("for gran\u{202e}ny".into()),
        });
        assert_eq!(
            i,
            InviteDto { id: "ffeeddccbbaa9988".into(), created_ms: 3, used: true, note: Some("for granny".into()) }
        );
    }

    fn summary() -> ThreadSummary {
        ThreadSummary {
            buffer: chan(),
            root: MsgId([8; 32]),
            replies: 3,
            repliers: vec!["ruffles".into(), "gran\u{200b}ny".into()],
            last_reply_ms: 51,
            new_replies: 1,
            following: true,
        }
    }

    #[test]
    fn phase_r_buffer_and_member_fields_map() {
        let b = BufferDto::from(&info());
        assert_eq!((b.for_you, b.notify), (3, NotifyLevelDto::ForYou));
        assert_eq!(b.read, ReadPositionDto { seq: 10, at_ms: 20, prev_seq: 5, prev_at_ms: 15 });
        for (core, dto, s) in [
            (NotifyLevel::All, NotifyLevelDto::All, "all"),
            (NotifyLevel::ForYou, NotifyLevelDto::ForYou, "for_you"),
            (NotifyLevel::Quiet, NotifyLevelDto::Quiet, "quiet"),
        ] {
            assert_eq!(NotifyLevelDto::from(core), dto);
            assert_eq!(NotifyLevel::from(dto), core);
            assert_eq!(serde_json::to_value(dto).unwrap(), s);
        }

        let mut m = Member {
            id: MemberId([3; 16]),
            nick: "blackberry".into(),
            op: false,
            fingerprint: rainshadow_core::Fingerprint([0xcd; 16]),
            is_me: false,
            compared: Compared::Never,
        };
        let json = |m: &Member| serde_json::to_value(MemberDto::from(m).compared).unwrap();
        assert_eq!(json(&m), serde_json::json!({ "state": "never" }));
        m.compared = Compared::Yes { at_ms: 9 };
        assert_eq!(json(&m), serde_json::json!({ "state": "yes", "at_ms": 9 }));
        m.compared = Compared::KeyChanged { at_ms: 9 };
        assert_eq!(json(&m), serde_json::json!({ "state": "key_changed", "at_ms": 9 }));

        let mark = ComparedMarkDto::from(&ComparedMark {
            network: NET,
            member: MemberId([3; 16]),
            nick: "black\u{202e}berry".into(),
            fingerprint: rainshadow_core::Fingerprint([0xcd; 16]),
            at_ms: 4,
        });
        assert_eq!((mark.network, mark.nick.as_str(), mark.at_ms), ("07".repeat(16), "blackberry", 4));
        assert_eq!(mark.fingerprint, rainshadow_core::Fingerprint([0xcd; 16]).grouped());
    }

    #[test]
    fn seams_map_every_kind() {
        use MemberChangeKind as K;
        let kinds = [
            (K::Created, "created", false),
            (K::Joined, "joined", false),
            (K::Added, "added", false),
            (K::Leaving, "leaving", true),
            (K::Left, "left", false),
            (K::Removing, "removing", true),
            (K::Removed, "removed", false),
        ];
        for (kind, name, in_progress) in kinds {
            let mut l = line();
            l.kind = LineKind::Notice;
            l.change = Some(MemberChange {
                kind,
                member: Some(MemberId([4; 16])),
                nick: "gr\u{202e}anny".into(),
                me: false,
                actor: Some(MemberId([3; 16])),
                actor_nick: Some("blackberry".into()),
                reason: Some("no longer on the network\u{200f}".into()),
                can_read: (!in_progress).then_some(5),
            });
            let d = ChatLineDto::from(&l).change.unwrap();
            assert_eq!(serde_json::to_value(d.kind).unwrap(), name);
            assert_eq!(d.in_progress, in_progress, "{name}");
            assert_eq!((d.nick.as_str(), d.reason.as_deref()), ("granny", Some("no longer on the network")));
            assert_eq!(d.member, Some(MemberId([4; 16]).to_b64()));
            assert_eq!(d.can_read, (!in_progress).then_some(5));
        }
        assert_eq!(ChatLineDto::from(&line()).change, None);
    }

    #[test]
    fn catch_up_threads_and_paths_map() {
        let reasons = [
            (ForYouReason::Direct, serde_json::json!({ "kind": "direct" })),
            (ForYouReason::Mention, serde_json::json!({ "kind": "mention" })),
            (ForYouReason::Highlight("or\u{200b}ca".into()), serde_json::json!({ "kind": "highlight", "word": "orca" })),
            (ForYouReason::ReplyToMe, serde_json::json!({ "kind": "reply_to_me" })),
            (
                ForYouReason::FollowedThread { root: MsgId([8; 32]) },
                serde_json::json!({ "kind": "followed_thread", "root": "08".repeat(32) }),
            ),
        ];
        for (r, want) in reasons {
            assert_eq!(serde_json::to_value(ForYouReasonDto::from(&r)).unwrap(), want);
        }

        let c = CatchUpDto::from(&CatchUp {
            buffers: vec![BufferCatchUp {
                buffer: info(),
                since_seq: 10,
                since_ms: 20,
                new_lines: 3,
                lines: vec![line()],
                more: true,
            }],
            for_you: vec![ForYouItem { line: line(), reason: ForYouReason::ReplyToMe }],
        });
        let b = &c.buffers[0];
        assert_eq!((b.since_seq, b.since_ms, b.new_lines, b.lines.len(), b.more), (10, 20, 3, 1, true));
        assert_eq!(b.buffer.title, "#general");
        assert_eq!((c.for_you[0].line.seq, &c.for_you[0].reason), (42, &ForYouReasonDto::ReplyToMe));

        let t = ThreadSummaryDto::from(&summary());
        assert_eq!(t.root, "08".repeat(32));
        assert_eq!(t.repliers, vec!["ruffles".to_string(), "granny".to_string()]);
        assert_eq!((t.replies, t.new_replies, t.last_reply_ms, t.following), (3, 1, 51, true));

        let mut p = MessagePath {
            id: MsgId([9; 32]),
            buffer: chan(),
            mine: true,
            state: LineState::Sent,
            written_ms: 1,
            sent_ms: Some(2),
            server_url: "http://jpod:7878".into(),
            ttl_secs: 14 * 86_400,
            held_until_ms: 2 + 14 * 86_400_000,
            members_now: vec!["ruffles".into(), "black\u{202e}berry".into()],
        };
        let d = MessagePathDto::from(&p);
        assert_eq!((d.state, d.failure.as_deref(), d.sent_ms), (LineStateDto::Sent, None, Some(2)));
        assert_eq!(d.members_now, vec!["ruffles".to_string(), "blackberry".to_string()]);
        assert_eq!((d.ttl_secs, d.held_until_ms), (14 * 86_400, 2 + 14 * 86_400_000));
        p.state = LineState::Failed("refused".into());
        p.sent_ms = None;
        let d = MessagePathDto::from(&p);
        assert_eq!((d.state, d.failure.as_deref(), d.sent_ms), (LineStateDto::Failed, Some("refused"), None));
    }

    #[test]
    fn dev_info_maps_without_secrets() {
        let mb = |s: &str| DevMailbox { inner: format!("{s}-in"), stored: format!("{s}-st"), cursor: 3 };
        let d = DevNetworkDto::from(&DevNetworkInfo {
            network_id: "07".repeat(16),
            name: "j\u{202e}pod".into(),
            server_url: "http://x".into(),
            server_network: "c2VydmVy".into(),
            generation: 2,
            epoch: 9,
            my_member: "01".repeat(16),
            my_fingerprint: "abab abab".into(),
            write_key_id: "0011223344556677".into(),
            key_registered: true,
            network_mailbox: mb("net"),
            prev_network_mailbox: None,
            welcome_inbox: Some(mb("wel")),
            prev_welcome_inbox: None,
            kp_store: Some(mb("kp")),
            invites: vec![DevInvite { id: "aa".into(), mailbox: "inv".into(), created_ms: 1, expires_ms: 2 }],
            members: vec![DevMember {
                member: "01".repeat(16),
                nick: "al\u{200b}ice".into(),
                fingerprint: "abab".into(),
                op: true,
                me: true,
            }],
            groups: vec![DevGroup {
                buffer: chan(),
                title: "#general".into(),
                kind: "channel".into(),
                group_id: "03".repeat(16),
                epoch: 4,
                members: 2,
                mailbox: mb("g"),
                prev_mailbox: None,
                join_slot: Some(mb("slot")),
            }],
        });
        assert_eq!((d.name.as_str(), d.members[0].nick.as_str()), ("jpod", "alice"));
        assert_eq!((d.generation, d.epoch, d.write_key_id.as_str()), (2, 9, "0011223344556677"));
        assert_eq!(d.kp_store.as_ref().map(|m| m.stored.as_str()), Some("kp-st"));
        assert_eq!(d.groups[0].buffer, BufferRef::Channel { network: "07".repeat(16), id: "03".repeat(16) });
        assert_eq!(d.groups[0].join_slot.as_ref().map(|m| m.cursor), Some(3));
        let k = KeyStatusDto::from(&KeyStatus { valid: true, expires_in: Some(300) });
        assert_eq!(serde_json::to_string(&k).unwrap(), r#"{"valid":true,"expires_in":300}"#);
    }

    #[test]
    fn errors_have_stable_kinds() {
        assert_eq!(ErrorDto::from(ClientError::Locked("busy (pid 1)".into())).kind, "locked");
        assert_eq!(ErrorDto::from(ClientError::NoSuchNick("x".into())).kind, "no_such_nick");
        let e = ErrorDto::from(ClientError::Locked("already open by another rainshadow client".into()));
        assert_eq!(e.message, "already open by another rainshadow client");
    }

    #[test]
    fn app_events_serialize() {
        let m = AppEventDto::Menu { action: MenuAction::QuickSwitcher };
        assert_eq!(serde_json::to_string(&m).unwrap(), r#"{"type":"menu","action":"quick_switcher"}"#);
        let o = AppEventDto::OpenBuffer { buffer: BufferRef::Status };
        assert_eq!(serde_json::to_string(&o).unwrap(), r#"{"type":"open_buffer","buffer":{"kind":"status"}}"#);
    }
}
