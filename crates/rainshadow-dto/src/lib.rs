//! Data transfer objects: the display-only shapes that leave the Rust side of a GUI client.
//! Shared by the desktop app (Tauri → JavaScript; its `dto.rs` re-exports this crate and adds
//! the desktop-only shapes) and the iOS app (C ABI → Swift, `rainshadow-ffi`).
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
    HistoryPage, HookInfo, InviteInfo, KeyStatus, LineKind, LineState, Member, MemberChange, MemberChangeKind, MessagePath, SealedFor,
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

/// `clean` for multi-line text (messages, status, errors): line breaks survive, as in the
/// TUI, so markdown lists, quotes and code blocks keep their lines.
fn clean_text(s: &str) -> String {
    s.split('\n').map(clean).collect::<Vec<_>>().join("\n")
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
    /// The sidebar section I see a channel under: my own layout (synced to my devices, seen
    /// by no one else), else its shared `group`. `None`: the unnamed section at the top.
    #[serde(default)]
    pub section: Option<String>,
    /// A channel's place in its network's sidebar, from 0: sort channels by it (sections
    /// come out contiguous, in my order). 0 for other buffers.
    #[serde(default)]
    pub sort: u32,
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
            section: b.section.as_deref().map(clean),
            sort: b.sort,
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
    /// The server's release (X.Y.Z) from `GET /v2/info`; absent until first read, or when
    /// the server predates reporting it. Older than the newest release = it needs updating.
    #[ts(optional)]
    pub version: Option<String>,
}

impl From<&ServerEntry> for ServerDto {
    fn from(s: &ServerEntry) -> Self {
        ServerDto { url: s.url.clone(), ttl_secs: s.ttl_secs, version: s.version.clone() }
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
    /// The network's place in my order, from 0: sort networks by it.
    #[serde(default)]
    pub sort: u32,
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
            sort: n.sort,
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
    /// They said they are a bot (SPEC §8.13), with this description (may be empty);
    /// `null` for people. Whoever runs a bot can read every channel it is in.
    pub bot: Option<String>,
    /// Their picture's ID (SPEC §8.14), for `avatar_image`; `null` for the default one.
    /// Changes with the picture, so it can key a cache.
    pub avatar: Option<String>,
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
            bot: m.bot.as_deref().map(clean),
            avatar: m.avatar.clone(),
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

pub fn media_kind(name: &str, mime: &str) -> Option<FileMediaDto> {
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
            text: clean_text(&l.text),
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
    /// Who it was sealed for: the members in the epoch it was sealed in, as far as this
    /// device knows.
    pub sealed_for: SealedForDto,
}

/// Who a message was sealed for (`MessagePathDto::sealed_for`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SealedForDto {
    pub how: SealedHowDto,
    /// Everyone but me, sorted (I was always one of them). Empty for `unknown` and
    /// `not_sealed`.
    pub names: Vec<String>,
    /// `estimated`: how many joins and leaves since were undone to get `names`.
    pub changes: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SealedHowDto {
    /// Recorded on this device as it sealed or opened the message: exact.
    Recorded,
    /// Not recorded here: worked out from today's members and the joins and leaves this
    /// device's history shows since. A guess, to be shown as one.
    Estimated,
    /// Not recorded, and the history here can't account for every change since.
    Unknown,
    /// Queued or failed: not sealed yet.
    NotSealed,
}

impl From<&SealedFor> for SealedForDto {
    fn from(s: &SealedFor) -> Self {
        let names = |v: &[String]| v.iter().map(|n| clean(n)).collect();
        match s {
            SealedFor::Recorded(v) => SealedForDto { how: SealedHowDto::Recorded, names: names(v), changes: 0 },
            SealedFor::Estimated { names: v, changes } => {
                SealedForDto { how: SealedHowDto::Estimated, names: names(v), changes: *changes as u32 }
            }
            SealedFor::Unknown => SealedForDto { how: SealedHowDto::Unknown, names: vec![], changes: 0 },
            SealedFor::NotSealed => SealedForDto { how: SealedHowDto::NotSealed, names: vec![], changes: 0 },
        }
    }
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
            sealed_for: (&p.sealed_for).into(),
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
    /// Adding this device with a device link: the 6-digit code to type on the linking
    /// device, once it has answered (SPEC §3.2). Show it large.
    pub link_code: Option<String>,
}

impl From<&PendingJoinInfo> for PendingJoinDto {
    fn from(p: &PendingJoinInfo) -> Self {
        PendingJoinDto {
            id: p.id.clone(),
            server_url: p.server_url.clone(),
            inviter_fingerprint: p.inviter_fingerprint.grouped(),
            nick: clean(&p.nick),
            since_ms: p.since_ms,
            link_code: p.link_code.clone(),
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

/// One of my devices on a network (SPEC §3.2): `/device list`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct DeviceDto {
    pub name: String,
    /// Grouped hex.
    pub fingerprint: String,
    pub this_device: bool,
}

impl From<&rainshadow_core::DeviceInfo> for DeviceDto {
    fn from(d: &rainshadow_core::DeviceInfo) -> Self {
        DeviceDto { name: clean(&d.name), fingerprint: d.fingerprint.grouped(), this_device: d.this_device }
    }
}

/// Account recovery (SPEC §3.3): `/recovery status`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct RecoveryStatusDto {
    /// A recovery key exists for this account.
    pub set_up: bool,
    /// When it was set up (ms since the epoch), if known.
    pub set_up_ms: Option<u64>,
    /// New bindings ask for the key to remove a device.
    pub gating: bool,
    /// The key is held in memory for a few minutes after being typed.
    pub key_cached: bool,
    pub networks: Vec<NetworkRecoveryDto>,
    /// Not set up and not declined, on a network: offer to set it up (`recovery_setup`), or
    /// let the user decline (`skip_recovery`).
    pub suggested: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct NetworkRecoveryDto {
    pub network: String,
    pub name: String,
    /// My recovery key protects my identity here.
    pub bound: bool,
    /// Removing one of my devices here takes the key.
    pub gating: bool,
    /// Members whose client doesn't know recovery yet (no binding until they update).
    pub waiting_on: Vec<String>,
}

impl From<&rainshadow_core::RecoveryStatus> for RecoveryStatusDto {
    fn from(s: &rainshadow_core::RecoveryStatus) -> Self {
        RecoveryStatusDto {
            set_up: s.set_up,
            set_up_ms: s.set_up_ms,
            gating: s.gating,
            key_cached: s.key_cached,
            networks: s
                .networks
                .iter()
                .map(|n| NetworkRecoveryDto {
                    network: network_to_str(&n.network),
                    name: clean(&n.name),
                    bound: n.bound,
                    gating: n.gating,
                    waiting_on: n.waiting_on.iter().map(|w| clean(w)).collect(),
                })
                .collect(),
            suggested: s.suggested,
        }
    }
}

/// History one of my other devices gets from this one (SPEC §8.10), per network and device:
/// `history_transfers`, updated by the `history_transfer` event. While any entry is
/// `expected`, `pending` or `uploading`, the device link sheet isn't done and quitting
/// leaves the other device waiting.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct HistoryTransferDto {
    pub network: String,
    /// What this device calls the other one.
    pub device: String,
    /// The other device's fingerprint on that network (grouped hex, as in `DeviceDto`).
    pub fingerprint: String,
    pub state: HistoryTransferStateDto,
    /// The last failure, kept while retrying and for good once `failed`.
    pub error: Option<String>,
    /// When `state` last changed.
    pub at_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum HistoryTransferStateDto {
    /// Just admitted there; it hasn't asked yet.
    Expected,
    /// Asked; answered at the end of the next poll pass.
    Pending,
    Uploading,
    Done,
    /// Given up: `error` says why. `/device history` on the other device asks again.
    Failed,
}

impl From<&rainshadow_core::HistoryTransfer> for HistoryTransferDto {
    fn from(t: &rainshadow_core::HistoryTransfer) -> Self {
        use rainshadow_core::HistoryTransferState as S;
        HistoryTransferDto {
            network: network_to_str(&t.network),
            device: clean(&t.device),
            fingerprint: t.fingerprint.grouped(),
            state: match t.state {
                S::Expected => HistoryTransferStateDto::Expected,
                S::Pending => HistoryTransferStateDto::Pending,
                S::Uploading => HistoryTransferStateDto::Uploading,
                S::Done => HistoryTransferStateDto::Done,
                S::Failed => HistoryTransferStateDto::Failed,
            },
            error: t.error.as_deref().map(clean_text),
            at_ms: t.at_ms,
        }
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
    /// A server's release or retention changed (read from `/v2/info` when it is first used,
    /// when it comes back, and about hourly). Replace the `servers` entry with the same url.
    ServerUpdated { server: ServerDto },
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
    /// The notify keys changed (SPEC §8.9): re-read them and hand them to the notification
    /// extension.
    PushKeysChanged,
    /// The event stream lagged and dropped events: re-query everything.
    Resync,
    /// Earlier lines arrived in this buffer's history (from another of my devices): reload it.
    HistoryChanged { buffer: BufferRef },
    /// History owed to another of my devices changed state (SPEC §8.10). Replace the entry
    /// with the same `network` and `fingerprint`; `history_transfers` lists them all.
    HistoryTransfer { transfer: HistoryTransferDto },
    /// A device asked to be added as me on one of my device links (SPEC §3.2): ask for the
    /// 6-digit code it shows, and pass it to `confirm_device_link`. `device_link_requests`
    /// lists them all.
    DeviceLinkRequest { request: DeviceLinkRequestDto },
    /// On the device being added: the code to type on the linking device (also
    /// `link_code` in `pending_joins`).
    DeviceLinkCode { code: String, inviter_fingerprint: String },
    /// I created or joined a network without a recovery key: offer to set one up
    /// (`recovery_setup`) or let the user decline (`skip_recovery`).
    RecoverySuggested,
    /// Someone was admitted on one of my invite links: the moment to compare fingerprints
    /// with them out loud and mark them compared (`mark_compared`). `nick` is what they
    /// asked for; `shown_as` is how the roster shows them right now (the short hex of
    /// their id until their nick arrives), and is what `whois` / `mark_compared` accept
    /// today. Both fingerprints are grouped for display. The same text also went to the
    /// network buffer as a notice.
    InviteAdmitted {
        network: String,
        member: String,
        nick: String,
        shown_as: String,
        fingerprint: String,
        my_fingerprint: String,
        note: Option<String>,
    },
    /// A bot's activity line in a buffer was set, changed or cleared (`text: null`). Keep
    /// the latest per (`buffer`, `member`); drop it on a clear.
    Activity { activity: ActivityDto },
}

/// What a bot says it is doing right now (SPEC §8.13): "<nick> is thinking…" when `text`
/// is empty, "<nick>: <text>" otherwise. Shown dimmed beside the composer, or in the
/// thread panel when `thread` is set. Never stored; it lapses by itself (a clear arrives).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ActivityDto {
    pub buffer: BufferRef,
    /// base64url.
    pub member: String,
    pub nick: String,
    /// `None`: cleared. `""`: a plain "thinking…".
    pub text: Option<String>,
    /// The thread root (64 hex) it is working in, if any.
    pub thread: Option<String>,
    /// When it lapses unless refreshed (ms since the epoch); 0 on a clear.
    pub expires_ms: u64,
}

impl From<&rainshadow_core::BotActivity> for ActivityDto {
    fn from(a: &rainshadow_core::BotActivity) -> Self {
        ActivityDto {
            buffer: (&a.buffer).into(),
            member: a.member.to_b64(),
            nick: clean(&a.nick),
            text: a.text.as_deref().map(clean),
            thread: a.thread.map(|t| t.to_hex()),
            expires_ms: a.expires_ms,
        }
    }
}

/// A device waiting on one of my device links for its confirmation code.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct DeviceLinkRequestDto {
    pub network: String,
    pub name: String,
    /// Grouped hex.
    pub fingerprint: String,
    pub since_ms: u64,
}

impl From<&rainshadow_core::DeviceLinkRequestInfo> for DeviceLinkRequestDto {
    fn from(r: &rainshadow_core::DeviceLinkRequestInfo) -> Self {
        DeviceLinkRequestDto {
            network: network_to_str(&r.network),
            name: clean(&r.name),
            fingerprint: r.fingerprint.grouped(),
            since_ms: r.since_ms,
        }
    }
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
            Event::Status { buffer, text } => EventDto::Status { buffer: buffer.into(), text: clean_text(text) },
            Event::Error { buffer, text } => EventDto::Error {
                buffer: buffer.as_ref().map(Into::into),
                text: clean_text(text),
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
            Event::ServerUpdated(s) => EventDto::ServerUpdated { server: s.into() },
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
            Event::PushKeysChanged => EventDto::PushKeysChanged,
            Event::HistoryChanged(b) => EventDto::HistoryChanged { buffer: b.into() },
            Event::HistoryTransfer(t) => EventDto::HistoryTransfer { transfer: t.into() },
            Event::DeviceLinkRequest(r) => EventDto::DeviceLinkRequest { request: r.into() },
            Event::DeviceLinkCode { code, inviter_fingerprint } => EventDto::DeviceLinkCode {
                code: code.clone(),
                inviter_fingerprint: inviter_fingerprint.grouped(),
            },
            Event::RecoverySuggested => EventDto::RecoverySuggested,
            Event::InviteAdmitted(a) => EventDto::InviteAdmitted {
                network: network_to_str(&a.network),
                member: a.member.to_b64(),
                nick: clean(&a.nick),
                shown_as: clean(&a.shown_as),
                fingerprint: a.fingerprint.grouped(),
                my_fingerprint: a.my_fingerprint.grouped(),
                note: a.note.as_deref().map(clean),
            },
            Event::Activity(a) => EventDto::Activity { activity: a.into() },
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
            ClientError::RecoveryKeyRequired(_) => "recovery_key_required",
        };
        ErrorDto { kind: kind.into(), message: e.to_string() }
    }
}

/// A channel's webhook (SPEC §8.12): `/hook list`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct HookDto {
    /// Shown as the sender of its entries, as `~name`.
    pub name: String,
    /// Hook ID, base64url.
    pub id: String,
    /// The hook link, only on the device that made the hook (it holds the attestation seed,
    /// which never went to the channel). A bearer capability: whoever holds it can post.
    pub link: Option<String>,
    /// Who made it, as shown now.
    pub created_by: String,
    pub mine: bool,
    /// Times its delegated key was rotated (after removals).
    pub rotations: u32,
}

impl From<&HookInfo> for HookDto {
    fn from(h: &HookInfo) -> Self {
        HookDto {
            name: clean(&h.name),
            id: h.id.clone(),
            link: h.link.clone(),
            created_by: clean(&h.created_by),
            mine: h.mine,
            rotations: u32::try_from(h.rotations).unwrap_or(u32::MAX),
        }
    }
}
