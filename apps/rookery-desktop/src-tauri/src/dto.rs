//! Data transfer objects: the only shapes that cross the Tauri bridge into JavaScript.
//!
//! Rules (GUI.md §7):
//! * Display data only. Never secrets, keys, epoch state, mailbox IDs or write tokens.
//! * IDs are strings: network = 32 hex chars (local handle), member = base64url,
//!   msgid = 64 hex chars (the UI shows/uses prefixes like the TUI does).
//! * Every type here derives `ts_rs::TS`; `src/lib/api/bindings.ts` is generated from them.
//!   Regenerate with `UPDATE_BINDINGS=1 cargo test -p rookery-desktop bindings`; the test
//!   fails if the committed file is stale.

use rookery_core::{
    BufferId, BufferInfo, ChannelInfo, ChatLine, ClientError, Event, LineKind, Member,
    NetworkId, NetworkInfo, Reaction, ServerEntry,
};
use rookery_proto::ids::{MemberId, MsgId};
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

/// A UI window. Mirrors `rookery_core::BufferId`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BufferRef {
    Status,
    Network { network: String },
    Channel { network: String, name: String },
    Query { network: String, peer: String },
}

impl From<&BufferId> for BufferRef {
    fn from(b: &BufferId) -> Self {
        match b {
            BufferId::Status => BufferRef::Status,
            BufferId::Network(n) => BufferRef::Network { network: network_to_str(n) },
            BufferId::Channel { network, name } => BufferRef::Channel {
                network: network_to_str(network),
                name: name.clone(),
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
            BufferRef::Channel { network, name } => BufferId::Channel {
                network: network_from_str(network)?,
                name: name.clone(),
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
    /// `status`, network name, `#chan`, or peer nick.
    pub title: String,
    pub topic: Option<String>,
    pub unread: usize,
    pub invite_only: bool,
}

impl From<&BufferInfo> for BufferDto {
    fn from(b: &BufferInfo) -> Self {
        BufferDto {
            id: (&b.id).into(),
            title: b.title.clone(),
            topic: b.topic.clone(),
            unread: b.unread,
            invite_only: b.invite_only,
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
            name: n.name.clone(),
            server_url: n.server_url.clone(),
            my_member: n.my_member.to_b64(),
            my_nick: n.my_nick.clone(),
            my_fingerprint: n.my_fingerprint.grouped(),
            i_am_op: n.i_am_op,
            member_count: n.member_count,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ChannelDto {
    /// With leading `#`.
    pub name: String,
    pub topic: String,
    pub invite_only: bool,
    pub joined: bool,
    pub member_count: Option<usize>,
}

impl From<&ChannelInfo> for ChannelDto {
    fn from(c: &ChannelInfo) -> Self {
        ChannelDto {
            name: c.name.clone(),
            topic: c.topic.clone(),
            invite_only: c.invite_only,
            joined: c.joined,
            member_count: c.member_count,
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
}

impl From<&Member> for MemberDto {
    fn from(m: &Member) -> Self {
        MemberDto {
            id: m.id.to_b64(),
            nick: m.nick.clone(),
            op: m.op,
            fingerprint: m.fingerprint.grouped(),
            is_me: m.is_me,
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
        ReactionDto { emoji: r.emoji.clone(), nicks: r.nicks.clone() }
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
}

impl From<&ChatLine> for ChatLineDto {
    fn from(l: &ChatLine) -> Self {
        ChatLineDto {
            id: l.id.map(|m| m.to_hex()),
            buffer: (&l.buffer).into(),
            from: l.from.map(|m| m.to_b64()),
            nick: l.nick.clone(),
            ts_ms: l.ts_ms,
            kind: l.kind.into(),
            text: l.text.clone(),
            reply_to: l.reply_to.map(|m| m.to_hex()),
            reply_count: l.reply_count,
            edited: l.edited,
            reactions: l.reactions.iter().map(Into::into).collect(),
            mine: l.mine,
        }
    }
}

// ---------------------------------------------------------------------------------------
// Events (forwarded on the `rookery://event` channel)
// ---------------------------------------------------------------------------------------

/// Mirrors `rookery_core::Event`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EventDto {
    Line { line: ChatLineDto },
    LineUpdated { line: ChatLineDto },
    BufferOpened { buffer: BufferDto },
    BufferClosed { buffer: BufferRef },
    Topic { buffer: BufferRef, topic: String, by: Option<String> },
    MembersChanged { buffer: BufferRef },
    NetworkJoined { network: NetworkDto },
    DirectoryChanged { network: String },
    Status { buffer: BufferRef, text: String },
    Error { buffer: Option<BufferRef>, text: String },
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
            Event::Topic { buffer, topic, by } => EventDto::Topic {
                buffer: buffer.into(),
                topic: topic.clone(),
                by: by.clone(),
            },
            Event::MembersChanged(b) => EventDto::MembersChanged { buffer: b.into() },
            Event::NetworkJoined(n) => EventDto::NetworkJoined { network: n.into() },
            Event::DirectoryChanged(n) => EventDto::DirectoryChanged { network: network_to_str(n) },
            Event::Status { buffer, text } => EventDto::Status { buffer: buffer.into(), text: text.clone() },
            Event::Error { buffer, text } => EventDto::Error {
                buffer: buffer.as_ref().map(Into::into),
                text: text.clone(),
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
        };
        ErrorDto { kind: kind.into(), message: e.to_string() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct AppInfoDto {
    pub version: String,
    pub data_dir: String,
    pub poll_ms: u64,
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
        BufferDto::decl(&cfg),
        ServerDto::decl(&cfg),
        NetworkDto::decl(&cfg),
        ChannelDto::decl(&cfg),
        MemberDto::decl(&cfg),
        LineKindDto::decl(&cfg),
        ReactionDto::decl(&cfg),
        ChatLineDto::decl(&cfg),
        EventDto::decl(&cfg),
        ErrorDto::decl(&cfg),
        AppInfoDto::decl(&cfg),
        rookery_commands::Command::decl(&cfg),
    ];
    let mut out = String::from(
        "// GENERATED by apps/rookery-desktop/src-tauri/src/dto.rs (ts-rs). Do not edit.\n\
         // Regenerate: UPDATE_BINDINGS=1 cargo test -p rookery-desktop bindings\n",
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
            "{} is stale; run: UPDATE_BINDINGS=1 cargo test -p rookery-desktop bindings",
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
}
