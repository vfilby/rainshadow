//! In-memory backend with a canned pod, for `rainshadow --fake` and UI tests.
//! Behaves like the real client at the API level (events for local echo, msgid prefixes,
//! threads, reactions) but does no crypto and no I/O.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use rainshadow_core::chantag;
use rainshadow_core::transport::TransportError;
use rainshadow_core::{
    BufferCatchUp, BufferId, BufferInfo, CatchUp, ChannelId, ChannelInfo, ChatLine, ClientError, Compared,
    ComparedMark, DevGroup, DevInvite, DevMailbox, DevMember, DevNetworkInfo, Event, Fingerprint, ForYouItem,
    ForYouReason, HistoryPage, InviteInfo, KeyStatus, LineKind, LineState, Member, MemberChange,
    MemberChangeKind, MemberId, MessagePath, MsgId, NetworkId, NetworkInfo, NotifyLevel, PendingInfo,
    PendingJoinInfo, Reaction, ReadPosition, Result, SealedFor, ServerConnectivity, ServerEntry, ThreadSummary,
};
use tokio::sync::broadcast;

use crate::backend::Backend;

/// Lines of old chatter in lpod's #watch (more than one startup page).
pub const WATCH_BACKLOG: usize = 800;

/// Group IDs of the canned channels.
const GENERAL: ChannelId = ChannelId([0x47; 16]);
const OFFSHORE: ChannelId = ChannelId([0; 16]);
const WATCH: ChannelId = ChannelId([0x57; 16]);

/// Does `text` mention `nick` as a word (case-insensitive)? The real client gets this from
/// the core (`ChatLine::mentions_me`); the fake computes it the same way.
pub fn is_highlight(text: &str, nick: &str) -> bool {
    if nick.is_empty() {
        return false;
    }
    let t = text.to_lowercase();
    let n = nick.to_lowercase();
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let mut start = 0;
    while let Some(i) = t[start..].find(&n) {
        let at = start + i;
        let before = t[..at].chars().next_back();
        let after = t[at + n.len()..].chars().next();
        if !word(before) && !word(after) {
            return true;
        }
        start = at + n.len();
    }
    false
}

fn hex16(seed: u64) -> String {
    bytes::<8>(seed).iter().map(|b| format!("{b:02x}")).collect()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// A canned mailbox for dev mode: the inner and stored IDs only look the part.
fn dev_mailbox(seed: u64, cursor: u64) -> DevMailbox {
    DevMailbox { inner: hex16(seed), stored: hex16(seed ^ 0x5707ed), cursor }
}

/// `rainshadow://host[:port]/create?v=3&tls=<0|1>&t=<ticket>` → (server URL, ticket).
fn parse_creation_link(link: &str) -> Result<(String, String)> {
    let bad = || ClientError::Invalid("not a creation link (rainshadow://host/create?v=3&tls=0&t=…)".into());
    let rest = link.trim().strip_prefix("rainshadow://").ok_or_else(bad)?;
    let (host, query) = rest.split_once("/create?").ok_or_else(bad)?;
    let param = |k: &str| query.split('&').find_map(|kv| kv.strip_prefix(k)?.strip_prefix('='));
    let ticket = param("t").filter(|t| !t.is_empty()).ok_or_else(bad)?;
    let scheme = if param("tls") == Some("1") { "https" } else { "http" };
    Ok((format!("{scheme}://{host}"), ticket.into()))
}

/// A channel: its group ID is its identity; `info.display` / `info.buffer` are filled in
/// when listed.
struct Chan {
    group: ChannelId,
    info: ChannelInfo,
    members: Vec<MemberId>,
    creator: Option<MemberId>,
}

impl Chan {
    fn new(group: ChannelId, name: &str, topic: &str, closed: bool, members: Vec<MemberId>, me: Option<MemberId>) -> Chan {
        let joined = me.is_some_and(|m| members.contains(&m));
        Chan {
            group,
            info: ChannelInfo {
                name: name.into(),
                display: name.into(),
                buffer: None,
                topic: topic.into(),
                closed,
                joined,
                member_count: joined.then_some(members.len()),
                i_created: false,
                invite_only: false,
                group: None,
                can_manage: false,
            },
            members,
            creator: None,
        }
    }

    fn creator(mut self, c: MemberId) -> Chan {
        self.creator = Some(c);
        self
    }

    fn invite_only(mut self) -> Chan {
        self.info.invite_only = true;
        self
    }

    /// File it under a sidebar group.
    fn filed(mut self, g: &str) -> Chan {
        self.info.group = Some(g.into());
        self
    }
}

struct Net {
    info: NetworkInfo,
    members: Vec<Member>,
    chans: Vec<Chan>,
}

impl Net {
    /// Display names, in `chans` order, like the core: closed channels I'm in show their
    /// tag (longer only where two of mine with one name share the shown part).
    fn displays(&self) -> Vec<String> {
        let tags: Vec<Option<String>> = self
            .chans
            .iter()
            .map(|c| (c.info.closed && c.info.joined).then(|| chantag::channel_tag(&c.group.0)))
            .collect();
        let mine: Vec<chantag::Chan> = self
            .chans
            .iter()
            .zip(&tags)
            .map(|(c, t)| chantag::Chan { name: &c.info.name, tag: t.as_deref() })
            .collect();
        chantag::display_names(&mine)
    }

    fn display(&self, group: &ChannelId) -> String {
        let i = self.chans.iter().position(|c| c.group == *group);
        i.and_then(|i| self.displays().into_iter().nth(i)).unwrap_or_else(|| "#?".into())
    }

    fn chan_mut(&mut self, group: &ChannelId) -> Result<&mut Chan> {
        self.chans.iter_mut().find(|c| c.group == *group).ok_or(ClientError::NoSuchBuffer)
    }

    /// Typed `#name` / `#name~tag` among my channels (same rules as the core).
    fn resolve(&self, network: NetworkId, input: &str) -> Result<BufferId> {
        let input = input.trim().to_ascii_lowercase();
        let input = if input.starts_with('#') { input } else { format!("#{input}") };
        let mine: Vec<&Chan> = self.chans.iter().filter(|c| c.info.joined).collect();
        let tags: Vec<Option<String>> =
            mine.iter().map(|c| c.info.closed.then(|| chantag::channel_tag(&c.group.0))).collect();
        let list: Vec<chantag::Chan> = mine
            .iter()
            .zip(&tags)
            .map(|(c, t)| chantag::Chan { name: &c.info.name, tag: t.as_deref() })
            .collect();
        match chantag::resolve(&input, &list) {
            chantag::Resolved::One(i) => Ok(BufferId::Channel { network, id: mine[i].group }),
            chantag::Resolved::None => Err(ClientError::NoSuchChannel(input)),
            chantag::Resolved::Ambiguous(hits) => {
                let shown: Vec<String> = hits.iter().map(|i| self.display(&mine[*i].group)).collect();
                Err(ClientError::AmbiguousChannel(format!(
                    "{input} could be any of {}; type the one you mean",
                    shown.join(", ")
                )))
            }
            chantag::Resolved::Invalid(why) => Err(ClientError::Invalid(why)),
        }
    }
}

struct State {
    servers: Vec<ServerEntry>,
    nets: Vec<Net>,
    buffers: Vec<BufferInfo>,
    lines: BTreeMap<BufferId, Vec<ChatLine>>,
    pending: Vec<PendingJoinInfo>,
    invites: BTreeMap<NetworkId, Vec<InviteInfo>>,
    /// Dev mode: `(generation, network epoch)` per network; absent = `(0, 1)`.
    epochs: BTreeMap<NetworkId, (u32, u64)>,
    counter: u64,
    now_ms: u64,
    /// Interactive (`--fake`): new lines use wall-clock time. Tests keep a fixed clock.
    live: bool,
    /// `/fake offline`: the server is "unreachable"; messages queue like the core's outbox.
    offline: bool,
    /// Queued messages (pending line ids), oldest first.
    outbox: Vec<(MsgId, BufferId)>,
    /// Shared files' bytes, by line.
    files: BTreeMap<MsgId, Vec<u8>>,
    /// Phase R local state (the core keeps it in `local.json`): read positions, notify
    /// levels, highlight words, compared marks, followed threads.
    local: Local,
}

#[derive(Default)]
struct Local {
    read: BTreeMap<BufferId, ReadPosition>,
    notify: BTreeMap<BufferId, NotifyLevel>,
    highlights: BTreeMap<NetworkId, Vec<String>>,
    compared: Vec<ComparedMark>,
    /// Followed threads → `seq` of the newest reply I've seen.
    follows: BTreeMap<(BufferId, MsgId), u64>,
    /// Threads I unfollowed by hand (no auto-follow again).
    unfollowed: Vec<(BufferId, MsgId)>,
    /// When I sent my lines (C21), by id.
    sent: BTreeMap<MsgId, u64>,
}

/// Canned backend. Cheap to clone.
#[derive(Clone)]
pub struct FakeBackend {
    st: Arc<Mutex<State>>,
    tx: broadcast::Sender<Event>,
    /// Simulated pod members answer your messages after a short delay.
    bots: bool,
    /// The TUI's note, in memory only: the fake has no data dir of its own.
    ui_state: Arc<Mutex<Option<Vec<u8>>>>,
}

fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e3779b97f4a7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

fn bytes<const N: usize>(seed: u64) -> [u8; N] {
    let mut out = [0u8; N];
    for (i, chunk) in out.chunks_mut(8).enumerate() {
        let v = splitmix(seed.wrapping_mul(1000).wrapping_add(i as u64)).to_le_bytes();
        chunk.copy_from_slice(&v[..chunk.len()]);
    }
    out
}

fn member(seed: u64, nick: &str, op: bool, me: bool) -> Member {
    Member {
        id: MemberId(bytes(seed)),
        nick: nick.into(),
        op,
        fingerprint: Fingerprint(bytes(seed + 77)),
        devices: vec![Fingerprint(bytes(seed + 77))],
        is_me: me,
        compared: Default::default(),
        bot: None,
        avatar: None,
    }
}

impl State {
    fn next_id(&mut self) -> MsgId {
        self.counter += 1;
        MsgId(bytes(0x5eed_0000 + self.counter))
    }

    fn tick(&mut self) -> u64 {
        self.now_ms += 1000;
        if self.live {
            let wall = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            self.now_ms = self.now_ms.max(wall);
        }
        self.now_ms
    }

    fn net(&self, id: NetworkId) -> Result<&Net> {
        self.nets.iter().find(|n| n.info.id == id).ok_or(ClientError::NoSuchNetwork)
    }

    fn net_mut(&mut self, id: NetworkId) -> Result<&mut Net> {
        self.nets.iter_mut().find(|n| n.info.id == id).ok_or(ClientError::NoSuchNetwork)
    }

    fn member_by_nick(&self, net: NetworkId, nick: &str) -> Result<Member> {
        self.net(net)?
            .members
            .iter()
            .find(|m| m.nick.eq_ignore_ascii_case(nick))
            .cloned()
            .ok_or_else(|| ClientError::NoSuchNick(nick.into()))
    }

    fn nick_of(&self, net: NetworkId, id: MemberId) -> String {
        self.net(net)
            .ok()
            .and_then(|n| n.members.iter().find(|m| m.id == id))
            .map(|m| m.nick.clone())
            .unwrap_or_else(|| "?".into())
    }

    fn me(&self, net: NetworkId) -> Result<Member> {
        Ok(self.net(net)?.members.iter().find(|m| m.is_me).cloned().expect("me"))
    }

    fn title_of(&self, b: &BufferId) -> String {
        match b {
            BufferId::Status => "status".into(),
            BufferId::Network(n) => self.net(*n).map(|n| n.info.name.clone()).unwrap_or_default(),
            BufferId::Channel { network, id: group } => {
                self.net(*network).map(|n| n.display(group)).unwrap_or_else(|_| "#?".into())
            }
            BufferId::Query { network, peer } => self.nick_of(*network, *peer),
        }
    }

    fn chan(&self, b: &BufferId) -> Option<&Chan> {
        let BufferId::Channel { network, id: group } = b else { return None };
        self.net(*network).ok()?.chans.iter().find(|c| c.group == *group)
    }

    fn chan_mut(&mut self, b: &BufferId) -> Result<&mut Chan> {
        let BufferId::Channel { network, id: group } = b else {
            return Err(ClientError::Invalid("that works in channels".into()));
        };
        self.net_mut(*network)?.chan_mut(group)
    }

    /// Like the core: a listed channel I'm in, and I created it or I'm an op.
    fn check_manage(&self, b: &BufferId, what: &str) -> Result<()> {
        let c = self.chan(b).ok_or(ClientError::NoSuchBuffer)?;
        if c.info.closed {
            return Err(ClientError::NotPermitted(format!(
                "{} is secret (not listed): secret channels can't be renamed, regrouped or opened yet",
                self.title_of(b)
            )));
        }
        let me = self.me(b.network().expect("channel"))?;
        if !me.op && c.creator != Some(me.id) {
            return Err(ClientError::NotPermitted(format!(
                "only {}'s creator or a network op can {what}",
                c.info.name
            )));
        }
        Ok(())
    }

    /// Copy a channel's mode and group into its buffer.
    fn sync_buffer_meta(&mut self, b: &BufferId) -> Option<BufferInfo> {
        let (io, g) = self.chan(b).map(|c| (c.info.invite_only, c.info.group.clone()))?;
        let info = self.buffers.iter_mut().find(|x| &x.id == b)?;
        info.invite_only = io;
        info.group = g;
        self.relayout();
        self.buffers.iter().find(|x| &x.id == b).cloned()
    }

    /// No layout of my own in the demo: each network's sections are its shared groups, A
    /// to Z, and `sort` follows.
    fn relayout(&mut self) {
        let key = |b: &BufferInfo| (b.group.as_deref().map(str::to_lowercase), b.title.to_lowercase());
        let mut chans: Vec<(NetworkId, (Option<String>, String), usize)> = self
            .buffers
            .iter()
            .enumerate()
            .filter_map(|(i, b)| match &b.id {
                BufferId::Channel { network, .. } => Some((*network, key(b), i)),
                _ => None,
            })
            .collect();
        chans.sort();
        let mut prev = None;
        let mut n = 0u32;
        for (net, _, i) in chans {
            if prev != Some(net) {
                prev = Some(net);
                n = 0;
            }
            let b = &mut self.buffers[i];
            b.section = b.group.clone();
            b.sort = n;
            n += 1;
        }
    }

    fn open_buffer(&mut self, id: BufferId, topic: Option<String>, closed: bool) -> BufferInfo {
        if let Some(b) = self.buffers.iter().find(|b| b.id == id) {
            return b.clone();
        }
        let (invite_only, group) =
            self.chan(&id).map(|c| (c.info.invite_only, c.info.group.clone())).unwrap_or_default();
        let info = BufferInfo {
            title: self.title_of(&id),
            id: id.clone(),
            topic,
            unread: 0,
            closed,
            invite_only,
            section: group.clone(),
            group,
            sort: 0,
            mentions: 0,
            last_activity_ms: 0,
            for_you: 0,
            notify: Default::default(),
            read: Default::default(),
        };
        self.buffers.push(info);
        self.relayout();
        self.lines.entry(id.clone()).or_default();
        self.buffers.iter().find(|b| b.id == id).cloned().expect("just pushed")
    }

    /// Append, assigning the buffer-local `seq` like the core does.
    fn push_line(&mut self, mut l: ChatLine) -> ChatLine {
        let v = self.lines.entry(l.buffer.clone()).or_default();
        l.seq = v.last().map(|x| x.seq + 1).unwrap_or(0);
        v.push(l.clone());
        if let Some(b) = self.buffers.iter_mut().find(|b| b.id == l.buffer) {
            b.last_activity_ms = l.ts_ms;
        }
        l
    }

    /// Count an incoming line as unread (and a mention) like the core's counters.
    fn bump(&mut self, l: &ChatLine) -> Option<BufferInfo> {
        if l.mine || l.kind == LineKind::Notice {
            return None;
        }
        let b = self.buffers.iter_mut().find(|b| b.id == l.buffer)?;
        b.unread += 1;
        if l.mentions_me {
            b.mentions += 1;
        }
        let b = b.clone();
        Some(self.decorate(b))
    }

    fn mentions_me(&self, buffer: &BufferId, from: &Member, text: &str) -> bool {
        if from.is_me {
            return false;
        }
        if matches!(buffer, BufferId::Query { .. }) {
            return true;
        }
        let Some(net) = buffer.network() else { return false };
        let nick = self.me(net).map(|m| m.nick).unwrap_or_default();
        is_highlight(text, &nick)
            || self.local.highlights.get(&net).is_some_and(|ws| ws.iter().any(|w| is_highlight(text, w)))
    }

    fn notice(&mut self, buffer: &BufferId, marker: &str, text: &str) -> ChatLine {
        self.notice_with(buffer, marker, text, None)
    }

    /// A membership seam (C16): the same notice text, plus who, by whom and how many can read.
    fn seam(
        &mut self,
        buffer: &BufferId,
        text: &str,
        kind: MemberChangeKind,
        who: &Member,
        actor: Option<&Member>,
        reason: Option<&str>,
    ) -> ChatLine {
        let can_read = self.chan(buffer).map(|c| c.members.len());
        let change = MemberChange {
            kind,
            member: Some(who.id),
            nick: who.nick.clone(),
            me: who.is_me,
            actor: actor.map(|a| a.id),
            actor_nick: actor.map(|a| a.nick.clone()),
            reason: reason.map(str::to_string),
            can_read,
        };
        let marker = match kind {
            MemberChangeKind::Created | MemberChangeKind::Joined | MemberChangeKind::Added => "-->",
            _ => "<--",
        };
        self.notice_with(buffer, marker, text, Some(change))
    }

    fn notice_with(&mut self, buffer: &BufferId, marker: &str, text: &str, change: Option<MemberChange>) -> ChatLine {
        let ts = self.tick();
        self.push_line(ChatLine {
            id: None,
            buffer: buffer.clone(),
            from: None,
            nick: marker.into(),
            ts_ms: ts,
            kind: LineKind::Notice,
            text: text.into(),
            reply_to: None,
            reply_count: 0,
            edited: false,
            reactions: vec![],
            mine: false,
            mentions_me: false,
            seq: 0,
            state: Default::default(),
            file: None,
            change,
            for_you: None,
        })
    }

    /// Someone shares a file (seed data): a message with `caption` carrying `bytes`.
    fn file_message(&mut self, buffer: &BufferId, from: &Member, name: &str, bytes: Vec<u8>, caption: &str) {
        let (line, _) = self.message(buffer, from, LineKind::Privmsg, caption, None);
        let Some(id) = line.id else { return };
        let info = rainshadow_core::FileInfo {
            name: name.into(),
            mime: rainshadow_core::files::mime_for_name(name).into(),
            size: bytes.len() as u64,
            cached: false,
        };
        if let Ok(l) = self.find_line_mut(buffer, id) {
            l.file = Some(info);
        }
        self.files.insert(id, bytes);
    }

    /// Append a message; bumps reply counts up the thread. Returns the line and updated ancestors.
    fn message(
        &mut self,
        buffer: &BufferId,
        from: &Member,
        kind: LineKind,
        text: &str,
        reply_to: Option<MsgId>,
    ) -> (ChatLine, Vec<ChatLine>) {
        let id = self.next_id();
        let ts = self.tick();
        let mentions_me = self.mentions_me(buffer, from, text);
        let line = self.push_line(ChatLine {
            id: Some(id),
            buffer: buffer.clone(),
            from: Some(from.id),
            nick: from.nick.clone(),
            ts_ms: ts,
            kind,
            text: text.into(),
            reply_to,
            reply_count: 0,
            edited: false,
            reactions: vec![],
            mine: from.is_me,
            mentions_me,
            seq: 0,
            state: Default::default(),
            file: None,
            change: None,
            for_you: None,
        });
        let mut updated = Vec::new();
        let mut cur = reply_to;
        let lines = self.lines.get_mut(buffer).expect("buffer");
        while let Some(p) = cur {
            match lines.iter_mut().find(|l| l.id == Some(p)) {
                Some(pl) => {
                    pl.reply_count += 1;
                    updated.push(pl.clone());
                    cur = pl.reply_to;
                }
                None => break,
            }
        }
        self.auto_follow(&line);
        // Like the core: a new line says why it's for me, while unseen.
        let mut line = line;
        line.for_you = self.for_you_lines(buffer).into_iter().find(|(x, _)| x.id == line.id).map(|(_, r)| r);
        (line, updated)
    }

    fn find_line_mut(&mut self, buffer: &BufferId, id: MsgId) -> Result<&mut ChatLine> {
        self.lines
            .get_mut(buffer)
            .and_then(|v| v.iter_mut().find(|l| l.id == Some(id)))
            .ok_or_else(|| ClientError::NoSuchMsgId(id.to_hex()[..6].into()))
    }
}

// ----- phase R (REDESIGN §11): the local-only state, like the core's -----
impl State {
    fn notify_of(&self, b: &BufferId) -> NotifyLevel {
        self.local.notify.get(b).copied().unwrap_or(match b {
            BufferId::Status | BufferId::Network(_) => NotifyLevel::ForYou,
            _ => NotifyLevel::All,
        })
    }

    fn next_seq(&self, b: &BufferId) -> u64 {
        self.lines.get(b).and_then(|v| v.last()).map(|l| l.seq + 1).unwrap_or(0)
    }

    /// The root of the thread `id` is in (itself if it isn't a reply).
    fn root_of(&self, b: &BufferId, id: MsgId) -> MsgId {
        let Some(v) = self.lines.get(b) else { return id };
        let mut cur = id;
        for _ in 0..64 {
            match v.iter().find(|l| l.id == Some(cur)).and_then(|l| l.reply_to) {
                Some(p) if v.iter().any(|l| l.id == Some(p)) => cur = p,
                _ => break,
            }
        }
        cur
    }

    /// Every reply under `root`, oldest first.
    fn replies(&self, b: &BufferId, root: MsgId) -> Vec<&ChatLine> {
        let Some(v) = self.lines.get(b) else { return vec![] };
        let mut ids = vec![root];
        let mut out = vec![];
        for l in v {
            if l.reply_to.is_some_and(|p| ids.contains(&p)) {
                if let Some(id) = l.id {
                    ids.push(id);
                }
                out.push(l);
            }
        }
        out
    }

    /// Lines that need me and haven't been seen, oldest first, with the reason.
    fn for_you_lines(&self, b: &BufferId) -> Vec<(ChatLine, ForYouReason)> {
        if self.notify_of(b) == NotifyLevel::Quiet {
            return vec![];
        }
        let Some(v) = self.lines.get(b) else { return vec![] };
        let read = self.local.read.get(b).map(|r| r.seq).unwrap_or(0);
        let my_ids: Vec<MsgId> = v.iter().filter(|l| l.mine).filter_map(|l| l.id).collect();
        let me = b.network().and_then(|n| self.me(n).ok());
        let mut out = vec![];
        for l in v.iter().filter(|l| !l.mine && l.kind != LineKind::Notice) {
            let Some(id) = l.id else { continue };
            if l.reply_to.is_some() {
                let root = self.root_of(b, id);
                if let Some(seen) = self.local.follows.get(&(b.clone(), root)) {
                    if l.seq > *seen {
                        out.push((l.clone(), ForYouReason::FollowedThread { root }));
                    }
                    continue;
                }
            }
            if l.seq < read {
                continue;
            }
            let reason = if matches!(b, BufferId::Query { .. }) {
                Some(ForYouReason::Direct)
            } else if l.reply_to.is_some_and(|p| my_ids.contains(&p)) {
                Some(ForYouReason::ReplyToMe)
            } else if l.mentions_me {
                let nick = me.as_ref().map(|m| m.nick.as_str()).unwrap_or("");
                if is_highlight(&l.text, nick) {
                    Some(ForYouReason::Mention)
                } else {
                    let words = b.network().and_then(|n| self.local.highlights.get(&n)).cloned().unwrap_or_default();
                    words.into_iter().find(|w| is_highlight(&l.text, w)).map(ForYouReason::Highlight)
                }
            } else {
                None
            };
            if let Some(r) = reason {
                out.push((l.clone(), r));
            }
        }
        out
    }

    /// A buffer's info with the local fields filled in.
    fn decorate(&self, mut i: BufferInfo) -> BufferInfo {
        i.for_you = self.for_you_lines(&i.id).len();
        i.notify = self.notify_of(&i.id);
        i.read = self.local.read.get(&i.id).copied().unwrap_or_default();
        i
    }

    fn info(&self, b: &BufferId) -> Option<BufferInfo> {
        self.buffers.iter().find(|x| &x.id == b).cloned().map(|i| self.decorate(i))
    }

    /// Read up to the end: the position moves, the counters clear.
    fn read_all(&mut self, b: &BufferId) -> bool {
        let next = self.next_seq(b);
        let now = self.now_ms;
        let Some(info) = self.buffers.iter_mut().find(|x| &x.id == b) else { return false };
        let had = info.unread > 0;
        info.unread = 0;
        info.mentions = 0;
        let r = self.local.read.entry(b.clone()).or_default();
        if r.seq == next && !had {
            return false;
        }
        if had {
            r.prev_seq = r.seq;
            r.prev_at_ms = r.at_ms;
        }
        r.seq = next;
        r.at_ms = now;
        true
    }

    fn thread_summary(&self, b: &BufferId, root: MsgId) -> Option<ThreadSummary> {
        self.lines.get(b)?.iter().find(|l| l.id == Some(root))?;
        let replies = self.replies(b, root);
        let seen = self.local.follows.get(&(b.clone(), root)).copied();
        let read = self.local.read.get(b).map(|r| r.seq).unwrap_or(0);
        let mut repliers: Vec<String> = vec![];
        for r in &replies {
            if !repliers.contains(&r.nick) {
                repliers.push(r.nick.clone());
            }
        }
        let new_replies = replies
            .iter()
            .filter(|r| !r.mine && seen.map_or(r.seq >= read, |s| r.seq > s))
            .count();
        Some(ThreadSummary {
            buffer: b.clone(),
            root,
            replies: replies.len(),
            repliers,
            last_reply_ms: replies.last().map(|r| r.ts_ms).unwrap_or(0),
            new_replies,
            following: seen.is_some(),
        })
    }

    /// Follow (or stop following) the thread `msg` is in; the replies so far count as seen.
    fn set_following(&mut self, b: &BufferId, msg: MsgId, on: bool) -> Result<ThreadSummary> {
        let root = self.root_of(b, msg);
        let last = self.replies(b, root).last().map(|l| l.seq).unwrap_or(0);
        let key = (b.clone(), root);
        if on {
            self.local.unfollowed.retain(|k| *k != key);
            self.local.follows.insert(key, last);
        } else {
            self.local.follows.remove(&key);
            if !self.local.unfollowed.contains(&key) {
                self.local.unfollowed.push(key);
            }
        }
        self.thread_summary(b, root).ok_or_else(|| ClientError::NoSuchMsgId(msg.to_hex()[..6].into()))
    }

    /// Auto-follow (like the core): threads I reply in, and threads under my own lines.
    fn auto_follow(&mut self, l: &ChatLine) {
        let (Some(id), Some(_)) = (l.id, l.reply_to) else { return };
        let root = self.root_of(&l.buffer, id);
        let key = (l.buffer.clone(), root);
        if self.local.unfollowed.contains(&key) || self.local.follows.contains_key(&key) {
            return;
        }
        let root_mine = self.lines.get(&l.buffer).and_then(|v| v.iter().find(|x| x.id == Some(root))).is_some_and(|x| x.mine);
        if l.mine {
            self.local.follows.insert(key, l.seq);
        } else if root_mine {
            self.local.follows.insert(key, l.seq.saturating_sub(1));
        }
    }

    fn compared_of(&self, net: NetworkId, m: &Member) -> Compared {
        if m.is_me {
            return Compared::Never;
        }
        let marks = self.local.compared.iter().filter(|c| c.network == net);
        for c in marks {
            if c.member == m.id || c.nick.eq_ignore_ascii_case(&m.nick) {
                return if c.member == m.id && c.fingerprint == m.fingerprint {
                    Compared::Yes { at_ms: c.at_ms }
                } else {
                    Compared::KeyChanged { at_ms: c.at_ms }
                };
            }
        }
        Compared::Never
    }

    fn with_compared(&self, net: NetworkId, mut m: Member) -> Member {
        m.compared = self.compared_of(net, &m);
        m
    }
}

/// `len` bytes of a fake file starting with `magic` (enough for the OS to know its kind).
fn fake_bytes(magic: &[u8], len: usize) -> Vec<u8> {
    let mut v = magic.to_vec();
    v.resize(len.max(magic.len()), b' ');
    v
}

impl FakeBackend {
    /// A pod with two networks, channels, a query, a thread, reactions and a highlight.
    /// `start_ms` anchors timestamps (tests pass a constant).
    pub fn new(start_ms: u64, bots: bool) -> Self {
        let (tx, _) = broadcast::channel(1024);
        let mut st = State {
            servers: vec![ServerEntry { url: "http://127.0.0.1:7878".into(), ttl_secs: 14 * 86400, version: None }],
            nets: vec![],
            buffers: vec![],
            lines: BTreeMap::new(),
            pending: vec![],
            invites: BTreeMap::new(),
            epochs: BTreeMap::new(),
            counter: 0,
            now_ms: start_ms,
            live: false,
            offline: false,
            outbox: vec![],
            files: BTreeMap::new(),
            local: Local::default(),
        };
        st.open_buffer(BufferId::Status, None, false);

        let jpod = NetworkId(bytes(1));
        let me = member(10, "tahlequah", true, true);
        let berry = member(11, "blackberry", true, false);
        let ruffles = member(12, "ruffles", false, false);
        let granny = member(13, "granny", false, false);
        let scarlet = member(14, "scarlet", false, false);
        let all = vec![me.clone(), berry.clone(), ruffles.clone(), granny.clone(), scarlet.clone()];
        let ids = |ms: &[&Member]| ms.iter().map(|m| m.id).collect::<Vec<_>>();
        st.nets.push(Net {
            info: NetworkInfo {
                id: jpod,
                name: "jpod".into(),
                server_url: "http://127.0.0.1:7878".into(),
                my_member: me.id,
                my_nick: me.nick.clone(),
                my_fingerprint: me.fingerprint,
                i_am_op: true,
                member_count: all.len(),
                sort: 0,
            },
            members: all.clone(),
            chans: vec![
                Chan::new(GENERAL, "#general", "Salish Sea · be kind to the pod", false, ids(&[&me, &berry, &ruffles, &granny, &scarlet]), Some(me.id))
                    .creator(berry.id),
                Chan::new(ChannelId(bytes(102)), "#songs", "calls, dialects, old stories", false, ids(&[&berry, &granny]), Some(me.id))
                    .creator(berry.id),
                Chan::new(ChannelId(bytes(103)), "#shallows", "calves", false, ids(&[&berry, &scarlet]), Some(me.id))
                    .creator(scarlet.id)
                    .invite_only()
                    .filed("pod"),
                // All-zero group ID: its tag is the proto test vector (`#offshore~n7edv4`), same
                // as the desktop mock's.
                Chan::new(OFFSHORE, "#offshore", "ops only", true, ids(&[&me, &berry]), Some(me.id)).creator(me.id),
            ],
        });
        let nb = BufferId::Network(jpod);
        st.open_buffer(nb.clone(), None, false);
        st.notice(&nb, "--", "network jpod: 5 members, you are an op");

        let general = BufferId::Channel { network: jpod, id: GENERAL };
        st.open_buffer(general.clone(), Some("Salish Sea · be kind to the pod".into()), false);
        st.seam(&general, "tahlequah joined #general", MemberChangeKind::Joined, &me, None, None);
        st.notice(&general, "--", "topic: be kind (set by blackberry)");
        st.notice(&general, "--", "topic: Salish Sea · be kind to the pod (set by blackberry)");
        let (root, _) = st.message(&general, &berry, LineKind::Privmsg, "has anyone seen a stale join slot after an external commit?", None);
        let rid = root.id;
        st.message(&general, &ruffles, LineKind::Privmsg, "only when the committer went offline before republishing", rid);
        let (r2, _) = st.message(&general, &granny, LineKind::Privmsg, "the server says: 409", rid);
        // Shared files (`s` / `o` on a selected one, or click its name).
        st.file_message(&general, &berry, "guest-wifi-quarter.pdf", fake_bytes(b"%PDF-1.4\n", 26_412), "new guest wifi, valid through March");
        st.file_message(&general, &granny, "j-pod-calls.mp3", fake_bytes(b"ID3\x04\x00", 418_304), "");
        st.message(&general, &scarlet, LineKind::Action, "breaches approvingly", None);
        // I follow the stale-join-slot thread and had seen its replies.
        let seen = r2.seq;
        if let Some(rid) = rid {
            st.local.follows.insert((general.clone(), rid), seen);
        }
        let (hl, _) = st.message(&general, &berry, LineKind::Privmsg, "tahlequah: can you look at the GroupInfo republish path?", None);
        st.message(&general, &ruffles, LineKind::Privmsg, "mailboxes rotate every epoch, so the server can't link them", None);
        // ... and since then: one new reply in it.
        let general_read = st.next_seq(&general);
        st.message(&general, &ruffles, LineKind::Privmsg, "it came back after the next commit, so: stale until then", rid);
        if let Some(id) = r2.id {
            let l = st.find_line_mut(&general, id).expect("line");
            l.reactions.push(Reaction { emoji: "🌊".into(), nicks: vec!["tahlequah".into(), "scarlet".into()] });
        }
        let _ = hl;

        let offshore = BufferId::Channel { network: jpod, id: OFFSHORE };
        st.open_buffer(offshore.clone(), Some("ops only".into()), true);
        let shown = st.title_of(&offshore);
        st.notice(&offshore, "-->", &format!("tahlequah created {shown} (secret: not listed; members invite others)"));
        st.message(&offshore, &berry, LineKind::Privmsg, "secret: not listed in the directory, server sees only a random mailbox", None);

        let q = BufferId::Query { network: jpod, peer: berry.id };
        st.open_buffer(q.clone(), None, false);
        st.message(&q, &berry, LineKind::Privmsg, "echolocating, reporting in", None);
        st.message(&q, &me, LineKind::Privmsg, "surfacing at dawn", None);
        let q_read = st.next_seq(&q);
        st.message(&q, &berry, LineKind::Privmsg, "the kelp bed is full again", None);
        st.message(&q, &berry, LineKind::Privmsg, "can you check it before dawn?", None);

        // Second network.
        let nw = NetworkId(bytes(2));
        let me2 = member(20, "tahlequah", false, true);
        let sent = member(21, "sentinel", true, false);
        st.nets.push(Net {
            info: NetworkInfo {
                id: nw,
                name: "lpod".into(),
                server_url: "http://127.0.0.1:7878".into(),
                my_member: me2.id,
                my_nick: me2.nick.clone(),
                my_fingerprint: me2.fingerprint,
                i_am_op: false,
                member_count: 2,
                sort: 0,
            },
            members: vec![me2.clone(), sent.clone()],
            chans: vec![
                Chan::new(WATCH, "#watch", "all quiet", false, vec![me2.id, sent.id], Some(me2.id))
                    .creator(sent.id)
                    .filed("the wall"),
            ],
        });
        st.open_buffer(BufferId::Network(nw), None, false);
        let w = BufferId::Channel { network: nw, id: WATCH };
        st.open_buffer(w.clone(), Some("all quiet".into()), false);
        // A long backlog, so paging older history (PgUp at the top) has something to load.
        for n in 1..=WATCH_BACKLOG {
            let who = if n % 3 == 0 { &me2 } else { &sent };
            st.message(&w, who, LineKind::Privmsg, &format!("watch log {n}: nothing stirs on the wall"), None);
        }
        st.message(&w, &sent, LineKind::Privmsg, "all quiet on the wall", None);

        // Everything read, except what's waiting for you: in #general a mention, another
        // line and a reply in the thread I follow (read from `general_read - 2`); in the
        // DM with blackberry two lines. Read 20 minutes ago.
        let read_at = st.now_ms.saturating_sub(20 * 60_000);
        let ids: Vec<BufferId> = st.buffers.iter().map(|b| b.id.clone()).collect();
        for b in ids {
            let seq = if b == general {
                general_read - 2
            } else if b == q {
                q_read
            } else {
                st.next_seq(&b)
            };
            st.local.read.insert(b, ReadPosition { seq, at_ms: read_at, prev_seq: 0, prev_at_ms: 0 });
        }
        for b in st.buffers.iter_mut() {
            if b.id == general {
                b.unread = 3;
                b.mentions = 1;
            }
            if b.id == q {
                b.unread = 2;
                b.mentions = 2;
            }
        }
        let ws = st.now_ms;
        st.pending.push(PendingJoinInfo {
            id: "9a1f03c2b7d4e6f0".into(),
            server_url: "http://127.0.0.1:7878".into(),
            inviter_fingerprint: Fingerprint(bytes(31337)),
            nick: "tahlequah".into(),
            since_ms: ws.saturating_sub(5 * 60_000),
            link_code: None,
        });
        st.invites.insert(
            jpod,
            vec![
                InviteInfo { id: "51c2a0e9d3b4f718".into(), created_ms: ws.saturating_sub(86_400_000), used: true, note: None },
                InviteInfo { id: "c0ffee4b1d2a3e5f".into(), created_ms: ws.saturating_sub(3_600_000), used: false, note: None },
            ],
        );

        // Someone was removed from jpod once: generation 1.
        st.epochs.insert(jpod, (1, 9));

        st.live = bots;
        FakeBackend { st: Arc::new(Mutex::new(st)), tx, bots, ui_state: Arc::default() }
    }

    /// First run: no servers, no networks (`rainshadow --fake-empty`).
    pub fn empty(start_ms: u64, bots: bool) -> Self {
        let (tx, _) = broadcast::channel(1024);
        let mut st = State {
            servers: vec![],
            nets: vec![],
            buffers: vec![],
            lines: BTreeMap::new(),
            pending: vec![],
            invites: BTreeMap::new(),
            epochs: BTreeMap::new(),
            counter: 0,
            now_ms: start_ms,
            live: bots,
            offline: false,
            outbox: vec![],
            files: BTreeMap::new(),
            local: Local::default(),
        };
        st.open_buffer(BufferId::Status, None, false);
        FakeBackend { st: Arc::new(Mutex::new(st)), tx, bots, ui_state: Arc::default() }
    }

    fn emit(&self, e: Event) {
        let _ = self.tx.send(e);
    }

    fn server_url(&self) -> String {
        self.lock().servers.first().map(|s| s.url.clone()).unwrap_or_else(|| "http://127.0.0.1:7878".into())
    }

    fn emit_connectivity(&self, online: bool, queued: usize) {
        let url = self.server_url();
        let since = self.lock().now_ms;
        self.emit(Event::Connectivity { server_url: url, online, since_ms: since, queued });
    }

    /// Commands that need the server fail fast while it's "offline", like the core's.
    fn need_server(&self, what: &str) -> Result<()> {
        if self.lock().offline {
            let host = crate::app::host_of(&self.server_url());
            return Err(ClientError::Offline(format!(
                "{host} is offline; {what} needs the server, try again when it's back"
            )));
        }
        Ok(())
    }

    /// Deliver everything queued (the server came back).
    fn flush(&self) {
        let sent: Vec<ChatLine> = {
            let mut st = self.lock();
            let q = std::mem::take(&mut st.outbox);
            q.into_iter()
                .filter_map(|(id, b)| {
                    let now = st.now_ms;
                    st.local.sent.insert(id, now);
                    let l = st.find_line_mut(&b, id).ok()?;
                    l.state = LineState::Sent;
                    Some(l.clone())
                })
                .collect()
        };
        for l in sent {
            self.emit(Event::LineUpdated(l));
        }
        self.emit_connectivity(true, 0);
    }

    /// Test hook: the server permanently refused a queued message (e.g. kicked meanwhile).
    #[cfg(test)]
    pub fn fail_pending(&self, id: MsgId, why: &str) {
        let (l, n, offline) = {
            let mut st = self.lock();
            let Some(pos) = st.outbox.iter().position(|(x, _)| *x == id) else { return };
            let (_, b) = st.outbox.remove(pos);
            let Ok(l) = st.find_line_mut(&b, id) else { return };
            l.state = LineState::Failed(why.into());
            let l = l.clone();
            (l, st.outbox.len(), st.offline)
        };
        self.emit(Event::LineUpdated(l));
        self.emit_connectivity(!offline, n);
    }

    /// Someone else says `text` in `buffer`.
    #[cfg(test)]
    pub fn inject(&self, buffer: &BufferId, nick: &str, text: &str) {
        let Some(net) = buffer.network() else { return };
        let (line, info) = {
            let mut st = self.lock();
            let Ok(from) = st.member_by_nick(net, nick) else { return };
            let (line, _) = st.message(buffer, &from, LineKind::Privmsg, text, None);
            let info = st.bump(&line);
            (line, info)
        };
        self.emit(Event::Line(line));
        if let Some(i) = info {
            self.emit(Event::BufferUpdated(i));
        }
    }

    /// Someone else replies to `parent` in `buffer` (bumps reply counts up the thread).
    #[cfg(test)]
    pub fn inject_reply(&self, buffer: &BufferId, nick: &str, text: &str, parent: MsgId) {
        let Some(net) = buffer.network() else { return };
        let (line, ups, info) = {
            let mut st = self.lock();
            let Ok(from) = st.member_by_nick(net, nick) else { return };
            let (line, ups) = st.message(buffer, &from, LineKind::Privmsg, text, Some(parent));
            let info = st.bump(&line);
            (line, ups, info)
        };
        self.emit(Event::Line(line.clone()));
        self.thread_event(&line);
        for u in ups {
            self.emit(Event::LineUpdated(u));
        }
        if let Some(i) = info {
            self.emit(Event::BufferUpdated(i));
        }
    }

    /// A reply landed: if its thread is followed, say so (C15 `ThreadUpdated`).
    fn thread_event(&self, l: &ChatLine) {
        let (Some(id), Some(_)) = (l.id, l.reply_to) else { return };
        let t = {
            let st = self.lock();
            let root = st.root_of(&l.buffer, id);
            st.local.follows.contains_key(&(l.buffer.clone(), root)).then(|| st.thread_summary(&l.buffer, root)).flatten()
        };
        if let Some(t) = t {
            self.emit(Event::ThreadUpdated(t));
        }
    }

    /// Test hook: `nick` re-joined with a new key (C18: a compared mark goes stale, loudly).
    #[cfg(test)]
    /// Someone was admitted on one of my invites: they show as the short hex of their id
    /// until their nick arrives, as in the core. Emits the core's notices and the event.
    pub fn admit_on_invite(&self, network: NetworkId, nick: &str, note: Option<&str>) {
        let (notices, ev) = {
            let mut st = self.lock();
            st.counter += 1;
            let seed = 0xad31 + st.counter;
            let mut m = member(seed, nick, false, false);
            m.nick = m.id.to_hex()[..8].to_string();
            let Ok(n) = st.net_mut(network) else { return };
            let my_fingerprint = n.info.my_fingerprint;
            n.members.push(m.clone());
            let note_s = note.map(|x| format!(" (the invite for {x})")).unwrap_or_default();
            let b = BufferId::Network(network);
            let n1 = st.notice(&b, "--", &format!("invite accepted: {nick} is joining{note_s}"));
            let n2 = st.notice(
                &b,
                "--",
                &format!(
                    "compare fingerprints with {nick} out loud, then mark them as compared. Theirs: {}. Yours: {}",
                    m.fingerprint.grouped(),
                    my_fingerprint.grouped()
                ),
            );
            let ev = Event::InviteAdmitted(rainshadow_core::InviteAdmittedInfo {
                network,
                member: m.id,
                nick: nick.into(),
                shown_as: m.nick.clone(),
                fingerprint: m.fingerprint,
                my_fingerprint,
                note: note.map(Into::into),
            });
            (vec![n1, n2], ev)
        };
        for n in notices {
            self.emit(Event::Line(n));
        }
        self.emit(ev);
        self.emit(Event::MembersChanged(BufferId::Network(network)));
    }

    #[cfg(test)]
    pub fn rekey(&self, network: NetworkId, nick: &str) {
        let ev = {
            let mut st = self.lock();
            let Ok(m) = st.member_by_nick(network, nick) else { return };
            st.counter += 1;
            let fp = Fingerprint(bytes(0xfeed + st.counter));
            if let Ok(n) = st.net_mut(network) {
                for x in n.members.iter_mut().filter(|x| x.id == m.id) {
                    x.fingerprint = fp;
                }
            }
            st.local.compared.iter().find(|c| c.network == network && c.member == m.id).map(|c| c.at_ms).map(|at| {
                let text = format!("{}'s key changed since you compared it", m.nick);
                let note = st.notice(&BufferId::Network(network), "!!", &text);
                (note, Event::ComparedKeyChanged { network, member: m.id, nick: m.nick.clone(), compared_ms: at })
            })
        };
        if let Some((note, ev)) = ev {
            self.emit(Event::Line(note));
            self.emit(ev);
        }
        self.emit(Event::MembersChanged(BufferId::Network(network)));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.st.lock().expect("fake state")
    }

    fn post(&self, buffer: &BufferId, text: &str, reply_to: Option<MsgId>, kind: LineKind) -> Result<MsgId> {
        let net = buffer.network().ok_or_else(|| ClientError::Invalid("can't send to status".into()))?;
        let (line, ups, queued) = {
            let mut st = self.lock();
            let me = st.me(net)?;
            if !st.buffers.iter().any(|b| &b.id == buffer) {
                return Err(ClientError::NoSuchBuffer);
            }
            let (mut line, ups) = st.message(buffer, &me, kind, text, reply_to);
            let queued = if st.offline {
                // Like the core: the line exists locally as Pending until the server is back.
                line.state = LineState::Pending;
                let id = line.id.expect("id");
                if let Ok(l) = st.find_line_mut(buffer, id) {
                    l.state = LineState::Pending;
                }
                st.outbox.push((id, buffer.clone()));
                Some(st.outbox.len())
            } else {
                let now = st.now_ms;
                st.local.sent.insert(line.id.expect("id"), now);
                None
            };
            (line, ups, queued)
        };
        let id = line.id.expect("id");
        self.emit(Event::Line(line));
        for u in ups {
            self.emit(Event::LineUpdated(u));
        }
        if let Some(n) = queued {
            self.emit_connectivity(false, n);
            return Ok(id);
        }
        if self.bots && kind == LineKind::Privmsg {
            self.spawn_bot_reply(buffer.clone(), net, text.to_string(), id);
        }
        Ok(id)
    }

    fn spawn_bot_reply(&self, buffer: BufferId, net: NetworkId, text: String, parent: MsgId) {
        let this = self.clone();
        tokio::spawn(async move {
            let reply = {
                let st = this.lock();
                let Ok(n) = st.net(net) else { return };
                let pool: Vec<Member> = match &buffer {
                    BufferId::Query { peer, .. } => n.members.iter().filter(|m| m.id == *peer).cloned().collect(),
                    BufferId::Channel { id: group, .. } => {
                        let ids = n.chans.iter().find(|c| c.group == *group).map(|c| c.members.clone()).unwrap_or_default();
                        n.members.iter().filter(|m| !m.is_me && ids.contains(&m.id)).cloned().collect()
                    }
                    _ => n.members.iter().filter(|m| !m.is_me).cloned().collect(),
                };
                if pool.is_empty() {
                    return;
                }
                let who = pool[(text.len() + st.counter as usize) % pool.len()].clone();
                let lines = ["click.", "whistle.", "noted, swimming it over", "the pod says: lgtm", "the mailbox rotated; read you on the next epoch"];
                (who, lines[text.len() % lines.len()])
            };
            let (who, msg) = reply;
            let threaded = text.ends_with('?');
            // It says it's working on it, as a bot does (SPEC §8.13), and the answer clears it.
            let activity = |text: Option<&str>| {
                Event::Activity(rainshadow_core::BotActivity {
                    buffer: buffer.clone(),
                    member: who.id,
                    nick: who.nick.clone(),
                    text: text.map(Into::into),
                    thread: threaded.then_some(parent),
                    expires_ms: if text.is_some() { crate::app::now_ms() + 120_000 } else { 0 },
                })
            };
            this.emit(activity(Some(if threaded { "looking it up" } else { "" })));
            tokio::time::sleep(Duration::from_millis(900)).await;
            let (line, ups, info) = {
                let mut st = this.lock();
                let (line, ups) = st.message(&buffer, &who, LineKind::Privmsg, msg, threaded.then_some(parent));
                let info = st.bump(&line);
                (line, ups, info)
            };
            this.emit(Event::Line(line.clone()));
            this.emit(activity(None));
            this.thread_event(&line);
            for u in ups {
                this.emit(Event::LineUpdated(u));
            }
            if let Some(i) = info {
                this.emit(Event::BufferUpdated(i));
            }
        });
    }
}

fn no_layout() -> ClientError {
    ClientError::Invalid("the demo keeps no sidebar layout".into())
}

#[async_trait]
impl Backend for FakeBackend {
    fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.tx.subscribe()
    }

    fn start(&self) {}

    async fn poll_once(&self) -> Result<Vec<Event>> {
        Ok(vec![])
    }

    async fn shutdown(&self) -> Result<()> {
        Ok(())
    }

    async fn servers(&self) -> Vec<ServerEntry> {
        self.lock().servers.clone()
    }

    async fn move_server(&self, from: &str, to: &str, _force: bool) -> Result<usize> {
        let mut s = self.lock();
        let from = from.trim_end_matches('/');
        let Some(e) = s.servers.iter_mut().find(|e| e.url == from) else {
            return Err(ClientError::Invalid(format!("nothing uses {from}")));
        };
        e.url = to.trim_end_matches('/').to_string();
        Ok(0)
    }

    async fn create_network(&self, creation_link: &str, name: &str, nick: &str) -> Result<NetworkId> {
        let (url, ticket) = parse_creation_link(creation_link)?;
        self.need_server("/network create")?;
        // `t=used` stands in for a ticket the server refuses.
        if ticket == "used" {
            return Err(ClientError::Transport(TransportError::BadTicket));
        }
        let (info, buf, note) = {
            let mut st = self.lock();
            if !st.servers.iter().any(|s| s.url == url) {
                st.servers.push(ServerEntry { url: url.clone(), ttl_secs: 14 * 86400, version: None });
            }
            st.counter += 1;
            let id = NetworkId(bytes(900 + st.counter));
            let me = member(1000 + st.counter, nick, true, true);
            st.nets.push(Net {
                info: NetworkInfo {
                    id,
                    name: name.into(),
                    server_url: url,
                    my_member: me.id,
                    my_nick: nick.into(),
                    my_fingerprint: me.fingerprint,
                    i_am_op: true,
                    member_count: 1,
                    sort: 0,
                },
                members: vec![me],
                chans: vec![],
            });
            let b = BufferId::Network(id);
            let info = st.open_buffer(b.clone(), None, false);
            let note = st.notice(&b, "--", &format!("created network {name}; you are {nick} (@)"));
            (id, info, note)
        };
        self.emit(Event::BufferOpened(buf));
        self.emit(Event::Line(note));
        Ok(info)
    }

    async fn create_invite(&self, network: NetworkId) -> Result<String> {
        self.need_server("/network invite")?;
        let mut st = self.lock();
        if !st.net(network)?.info.i_am_op {
            return Err(ClientError::NotPermitted("only ops can invite to the network".into()));
        }
        st.counter += 1;
        let (c, now) = (st.counter, st.now_ms);
        st.invites.entry(network).or_default().push(InviteInfo { id: hex16(8800 + c), created_ms: now, used: false, note: None });
        let n = st.net(network)?;
        let secret = MsgId(bytes(4242 + st.counter)).to_hex();
        Ok(format!(
            "rainshadow://127.0.0.1:7878/join?v=3&tls=0&s={secret}&fp={}",
            n.info.my_fingerprint.to_hex()
        ))
    }

    async fn kick_from_network(&self, network: NetworkId, nick: &str, reason: Option<&str>) -> Result<()> {
        self.need_server("/network kick")?;
        let nb = BufferId::Network(network);
        let (note, chans, queries, seams) = {
            let mut st = self.lock();
            let me = st.me(network)?;
            if !st.net(network)?.info.i_am_op {
                return Err(ClientError::NotPermitted("only ops can remove someone from the network".into()));
            }
            let target = st.member_by_nick(network, nick)?;
            if target.is_me {
                return Err(ClientError::Invalid("use /network leave to leave".into()));
            }
            let n = st.net_mut(network)?;
            n.members.retain(|m| m.id != target.id);
            n.info.member_count = n.members.len();
            let name = n.info.name.clone();
            // The cascade: out of every channel; queries with them are dropped.
            let mut chans = vec![];
            for c in n.chans.iter_mut().filter(|c| c.members.contains(&target.id)) {
                c.members.retain(|m| *m != target.id);
                if c.info.joined {
                    c.info.member_count = Some(c.members.len());
                    chans.push(BufferId::Channel { network, id: c.group });
                }
            }
            let gone = BufferId::Query { network, peer: target.id };
            let queries: Vec<BufferId> = st.buffers.iter().filter(|b| b.id == gone).map(|b| b.id.clone()).collect();
            st.buffers.retain(|b| b.id != gone);
            st.lines.remove(&gone);
            // A removal starts a generation (SPEC §7.4).
            let e = st.epochs.entry(network).or_insert((0, 1));
            *e = (e.0 + 1, e.1 + 1);
            let note = st.notice(&nb, "<--", &format!("{} was removed from {name} by {}", target.nick, me.nick));
            // Each channel they were in says so with a seam (C16): nobody in particular did it.
            let mut seams = vec![];
            for c in &chans {
                let title = st.title_of(c);
                let text = format!("{} was removed from {title} (no longer on the network)", target.nick);
                seams.push(st.seam(c, &text, MemberChangeKind::Removed, &target, None, Some("no longer on the network")));
            }
            (note, chans, queries, seams)
        };
        self.emit(Event::Line(note));
        for l in seams {
            self.emit(Event::Line(l));
        }
        self.emit(Event::MembersChanged(nb.clone()));
        for c in chans {
            self.emit(Event::MembersChanged(c));
        }
        for q in queries {
            self.emit(Event::BufferClosed(q));
        }
        if let Some(r) = reason.map(str::trim).filter(|r| !r.is_empty()) {
            self.post(&nb, &format!("removed {nick}: {r}"), None, LineKind::Action)?;
        }
        Ok(())
    }

    async fn dev_info(&self, network: NetworkId) -> Result<DevNetworkInfo> {
        let st = self.lock();
        let n = st.net(network)?;
        let (generation, epoch) = st.epochs.get(&network).copied().unwrap_or((0, 1));
        let seed = (u64::from(network.0[0]) << 32) | (u64::from(generation) << 16);
        let me = n.members.iter().find(|m| m.is_me).expect("me");
        let members = n
            .members
            .iter()
            .map(|m| DevMember {
                member: m.id.to_hex(),
                nick: m.nick.clone(),
                fingerprint: m.fingerprint.grouped(),
                op: m.op,
                me: m.is_me,
            })
            .collect();
        let mut groups: Vec<DevGroup> = n
            .chans
            .iter()
            .zip(n.displays())
            .filter(|(c, _)| c.info.joined)
            .map(|(c, title)| {
                let e = c.members.len() as u64 + 2;
                let gs = u64::from_le_bytes(c.group.0[..8].try_into().expect("8 bytes"));
                DevGroup {
                    buffer: BufferId::Channel { network, id: c.group },
                    title,
                    kind: if c.info.closed { "secret channel" } else { "channel" }.into(),
                    group_id: c.group.to_hex(),
                    epoch: e,
                    members: c.members.len(),
                    mailbox: dev_mailbox(gs ^ e, 3),
                    prev_mailbox: None,
                    join_slot: (!c.info.closed && !c.info.invite_only).then(|| dev_mailbox(gs ^ seed, 0)),
                }
            })
            .collect();
        for b in st.buffers.iter().filter(|b| b.id.network() == Some(network)) {
            if let BufferId::Query { peer, .. } = b.id {
                let gs = u64::from_le_bytes(peer.0[..8].try_into().expect("8 bytes"));
                groups.push(DevGroup {
                    buffer: b.id.clone(),
                    title: b.title.clone(),
                    kind: "query".into(),
                    group_id: hex(&bytes::<16>(gs)),
                    epoch: 1,
                    members: 2,
                    mailbox: dev_mailbox(gs, 2),
                    prev_mailbox: None,
                    join_slot: None,
                });
            }
        }
        let invites = st
            .invites
            .get(&network)
            .into_iter()
            .flatten()
            .filter(|i| !i.used)
            .map(|i| DevInvite {
                id: i.id.clone(),
                mailbox: hex16(i.created_ms),
                created_ms: i.created_ms,
                expires_ms: i.created_ms + 7 * 86_400_000,
            })
            .collect();
        Ok(DevNetworkInfo {
            network_id: hex(&network.0),
            name: n.info.name.clone(),
            server_url: n.info.server_url.clone(),
            server_network: hex16(seed ^ 0x5e),
            generation,
            epoch,
            my_member: me.id.to_hex(),
            my_fingerprint: me.fingerprint.grouped(),
            write_key_id: hex16(seed ^ 0x6e7),
            key_registered: true,
            network_mailbox: dev_mailbox(seed ^ epoch, 4),
            prev_network_mailbox: None,
            welcome_inbox: Some(dev_mailbox(seed ^ 0x3e1, 0)),
            prev_welcome_inbox: (generation > 0).then(|| dev_mailbox((seed - (1 << 16)) ^ 0x3e1, 0)),
            kp_store: Some(dev_mailbox(seed ^ 0x6b9, 0)),
            invites,
            members,
            groups,
        })
    }

    async fn dev_check_key(&self, network: NetworkId) -> Result<KeyStatus> {
        self.need_server("/dev")?;
        self.lock().net(network)?;
        Ok(KeyStatus { valid: true, expires_in: None })
    }

    async fn join_network(&self, link: &str, nick: &str) -> Result<()> {
        if !link.starts_with("rainshadow://") {
            return Err(ClientError::Invalid("not a rainshadow:// link".into()));
        }
        let (info, buf) = {
            let mut st = self.lock();
            st.counter += 1;
            let id = NetworkId(bytes(5000 + st.counter));
            let me = member(6000 + st.counter, nick, false, true);
            let op = member(7000 + st.counter, "inviter", true, false);
            let info = NetworkInfo {
                id,
                name: format!("joined-{}", st.counter),
                server_url: "http://127.0.0.1:7878".into(),
                my_member: me.id,
                my_nick: nick.into(),
                my_fingerprint: me.fingerprint,
                i_am_op: false,
                member_count: 2,
                sort: 0,
            };
            st.nets.push(Net { info: info.clone(), members: vec![me, op], chans: vec![] });
            let buf = st.open_buffer(BufferId::Network(id), None, false);
            (info, buf)
        };
        self.emit(Event::BufferOpened(buf));
        self.emit(Event::NetworkJoined(info));
        Ok(())
    }

    async fn networks(&self) -> Vec<NetworkInfo> {
        self.lock().nets.iter().map(|n| n.info.clone()).collect()
    }

    async fn set_avatar(&self, image: Option<Vec<u8>>) -> Result<()> {
        // Same checks as the real client, so `--fake` refuses what it would.
        if let Some(b) = image {
            rainshadow_core::avatar_normalize(&b)?;
        }
        Ok(())
    }
    async fn set_nick(&self, network: NetworkId, nick: &str) -> Result<()> {
        self.need_server("/nick")?;
        let note = {
            let mut st = self.lock();
            if st.net(network)?.members.iter().any(|m| !m.is_me && m.nick.eq_ignore_ascii_case(nick)) {
                return Err(ClientError::Invalid(format!("nick {nick} is taken")));
            }
            let n = st.net_mut(network)?;
            let old = n.info.my_nick.clone();
            n.info.my_nick = nick.into();
            for m in n.members.iter_mut().filter(|m| m.is_me) {
                m.nick = nick.into();
            }
            st.notice(&BufferId::Network(network), "--", &format!("{old} is now known as {nick}"))
        };
        self.emit(Event::Line(note));
        self.emit(Event::MembersChanged(BufferId::Network(network)));
        Ok(())
    }

    async fn set_op(&self, network: NetworkId, nick: &str, grant: bool) -> Result<()> {
        self.need_server("/op")?;
        let note = {
            let mut st = self.lock();
            if !st.net(network)?.info.i_am_op {
                return Err(ClientError::NotPermitted("you are not an op".into()));
            }
            let target = st.member_by_nick(network, nick)?;
            let n = st.net_mut(network)?;
            for m in n.members.iter_mut().filter(|m| m.id == target.id) {
                m.op = grant;
            }
            let me = n.info.my_nick.clone();
            let mode = if grant { "+o" } else { "-o" };
            st.notice(&BufferId::Network(network), "--", &format!("mode {mode} {} by {me}", target.nick))
        };
        self.emit(Event::Line(note));
        self.emit(Event::MembersChanged(BufferId::Network(network)));
        Ok(())
    }

    async fn list_channels(&self, network: NetworkId) -> Result<Vec<ChannelInfo>> {
        let st = self.lock();
        let n = st.net(network)?;
        Ok(n.chans
            .iter()
            .zip(n.displays())
            .filter(|(c, _)| !c.info.closed || c.info.joined)
            .map(|(c, display)| ChannelInfo {
                display,
                buffer: c.info.joined.then_some(BufferId::Channel { network, id: c.group }),
                ..c.info.clone()
            })
            .collect())
    }

    async fn create_channel(&self, network: NetworkId, name: &str, closed: bool) -> Result<BufferId> {
        self.need_server("/join")?;
        let (b, buf, note) = {
            let mut st = self.lock();
            let me = st.me(network)?;
            st.counter += 1;
            let group = ChannelId(bytes(0xc4a0_0000 + st.counter));
            let n = st.net_mut(network)?;
            // Open names are unique; a closed channel is always a new one (SPEC §8.2a).
            if !closed && n.chans.iter().any(|c| c.info.name == name && !c.info.closed) {
                return Err(ClientError::Invalid(format!("{name} already exists; /join {name}")));
            }
            n.chans.push(Chan::new(group, name, "", closed, vec![me.id], Some(me.id)).creator(me.id));
            let b = BufferId::Channel { network, id: group };
            let buf = st.open_buffer(b.clone(), None, closed);
            let mode = if closed { " (secret: not listed; members invite others)" } else { "" };
            let text = format!("{} created {}{mode}", me.nick, buf.title);
            let note = st.seam(&b, &text, MemberChangeKind::Created, &me, Some(&me), None);
            (b, buf, note)
        };
        self.emit(Event::BufferOpened(buf));
        self.emit(Event::Line(note));
        if !closed {
            self.emit(Event::DirectoryChanged(network));
        }
        Ok(b)
    }

    async fn join_channel(&self, network: NetworkId, name: &str) -> Result<BufferId> {
        if name.contains(chantag::TAG_SEP) {
            return self.resolve_channel(network, name).await;
        }
        self.need_server("/join")?;
        let (b, buf, note) = {
            let mut st = self.lock();
            let me = st.me(network)?;
            let n = st.net_mut(network)?;
            // A bare name is the open channel, whatever closed ones of that name I'm in.
            let c = n
                .chans
                .iter_mut()
                .find(|c| c.info.name == name && !c.info.closed)
                .ok_or_else(|| ClientError::NoSuchChannel(name.into()))?;
            if c.info.invite_only && !c.info.joined {
                return Err(ClientError::NotPermitted(format!(
                    "{name} is invite-only: ask someone in it to /invite you"
                )));
            }
            c.info.joined = true;
            if !c.members.contains(&me.id) {
                c.members.push(me.id);
            }
            c.info.member_count = Some(c.members.len());
            let (topic, io) = (c.info.topic.clone(), c.info.closed);
            let b = BufferId::Channel { network, id: c.group };
            let buf = st.open_buffer(b.clone(), (!topic.is_empty()).then_some(topic), io);
            let note = st.seam(&b, &format!("{} joined {name}", me.nick), MemberChangeKind::Joined, &me, None, None);
            (b, buf, note)
        };
        self.emit(Event::BufferOpened(buf));
        self.emit(Event::Line(note));
        Ok(b)
    }

    async fn resolve_channel(&self, network: NetworkId, input: &str) -> Result<BufferId> {
        self.lock().net(network)?.resolve(network, input)
    }

    async fn invite(&self, channel: &BufferId, nick: &str) -> Result<()> {
        self.need_server("/invite")?;
        let BufferId::Channel { network, id: group } = channel else {
            return Err(ClientError::Invalid("/invite needs a channel".into()));
        };
        let note = {
            let mut st = self.lock();
            let target = st.member_by_nick(*network, nick)?;
            let me = st.me(*network)?;
            let name = st.title_of(channel);
            let c = st.net_mut(*network)?.chan_mut(group)?;
            if c.members.contains(&target.id) {
                return Err(ClientError::Invalid(format!("{nick} is already in {name}")));
            }
            c.members.push(target.id);
            c.info.member_count = Some(c.members.len());
            let text = format!("{} added {} to {name}", me.nick, target.nick);
            st.seam(channel, &text, MemberChangeKind::Added, &target, Some(&me), None)
        };
        self.emit(Event::Line(note));
        self.emit(Event::MembersChanged(channel.clone()));
        Ok(())
    }

    async fn part(&self, buffer: &BufferId, _reason: Option<&str>) -> Result<()> {
        self.need_server("/part")?;
        {
            let mut st = self.lock();
            match buffer {
                BufferId::Channel { network, id: group } => {
                    let me = st.me(*network)?;
                    if let Ok(c) = st.net_mut(*network)?.chan_mut(group) {
                        c.info.joined = false;
                        c.members.retain(|m| *m != me.id);
                        c.info.member_count = None;
                    }
                }
                BufferId::Query { .. } => {}
                _ => return Err(ClientError::Invalid("can only /part channels and queries".into())),
            }
            st.buffers.retain(|b| &b.id != buffer);
            st.lines.remove(buffer);
        }
        self.emit(Event::BufferClosed(buffer.clone()));
        Ok(())
    }

    async fn rename_channel(&self, channel: &BufferId, new_name: &str) -> Result<BufferId> {
        self.need_server("/rename")?;
        let BufferId::Channel { network, .. } = channel else {
            return Err(ClientError::Invalid("/rename works in channels".into()));
        };
        let new = rainshadow_commands::chan_name(new_name);
        let (info, note) = {
            let mut st = self.lock();
            st.check_manage(channel, "rename it")?;
            if st.net(*network)?.chans.iter().any(|c| c.info.name == new && !c.info.closed) {
                return Err(ClientError::Invalid(format!("{new} is already listed")));
            }
            let me = st.me(*network)?;
            let old = std::mem::replace(&mut st.chan_mut(channel)?.info.name, new.clone());
            // Like the core: same buffer (a channel is its group), new title.
            let title = st.title_of(channel);
            let b = st.buffers.iter_mut().find(|b| &b.id == channel).ok_or(ClientError::NoSuchBuffer)?;
            b.title = title;
            let info = b.clone();
            let note = st.notice(channel, "--", &format!("{} renamed {old} to {new}", me.nick));
            (info, note)
        };
        self.emit(Event::BufferRenamed { from: channel.clone(), to: info });
        self.emit(Event::Line(note));
        self.emit(Event::DirectoryChanged(*network));
        Ok(channel.clone())
    }

    async fn set_channel_invite_only(&self, channel: &BufferId, invite_only: bool) -> Result<()> {
        self.need_server("/mode")?;
        let (info, note) = {
            let mut st = self.lock();
            st.check_manage(channel, if invite_only { "make it invite-only" } else { "open it" })?;
            let me = st.me(channel.network().expect("channel"))?;
            let c = st.chan_mut(channel)?;
            c.info.invite_only = invite_only;
            let name = c.info.name.clone();
            let text = if invite_only {
                format!("{} made {name} invite-only (members /invite others)", me.nick)
            } else {
                format!("{} opened {name}: anyone on the network can /join it", me.nick)
            };
            let note = st.notice(channel, "--", &text);
            (st.sync_buffer_meta(channel), note)
        };
        if let Some(i) = info {
            self.emit(Event::BufferUpdated(i));
        }
        self.emit(Event::Line(note));
        self.emit(Event::DirectoryChanged(channel.network().expect("channel")));
        Ok(())
    }

    async fn move_channel(&self, _: &BufferId, _: &str, _: Option<&BufferId>) -> Result<()> {
        Err(no_layout())
    }
    async fn step_channel(&self, _: &BufferId, _: bool) -> Result<()> {
        Err(no_layout())
    }
    async fn step_section(&self, _: NetworkId, _: &str, _: bool) -> Result<()> {
        Err(no_layout())
    }
    async fn rename_section(&self, _: NetworkId, _: &str, _: &str) -> Result<()> {
        Err(no_layout())
    }
    async fn reset_layout(&self, _: NetworkId) -> Result<()> {
        Err(no_layout())
    }
    async fn step_network(&self, _: NetworkId, _: bool) -> Result<()> {
        Err(no_layout())
    }

    async fn set_channel_group(&self, channel: &BufferId, group: Option<&str>) -> Result<()> {
        self.need_server("/group")?;
        let group = group.map(str::trim).filter(|g| !g.is_empty()).map(String::from);
        let (info, note) = {
            let mut st = self.lock();
            st.check_manage(channel, "change its group")?;
            let me = st.me(channel.network().expect("channel"))?;
            let c = st.chan_mut(channel)?;
            c.info.group = group.clone();
            let name = c.info.name.clone();
            let text = match &group {
                Some(g) => format!("{} filed {name} under {g}", me.nick),
                None => format!("{} took {name} out of its group", me.nick),
            };
            let note = st.notice(channel, "--", &text);
            st.sync_buffer_meta(channel);
            // Regrouping one channel can move the others (SPEC §8.10): like the core, say each.
            let net = channel.network().expect("channel");
            let infos: Vec<BufferInfo> = st
                .buffers
                .iter()
                .filter(|b| matches!(&b.id, BufferId::Channel { network, .. } if *network == net))
                .map(|b| st.decorate(b.clone()))
                .collect();
            (infos, note)
        };
        for i in info {
            self.emit(Event::BufferUpdated(i));
        }
        self.emit(Event::Line(note));
        self.emit(Event::DirectoryChanged(channel.network().expect("channel")));
        Ok(())
    }

    async fn set_topic(&self, channel: &BufferId, topic: &str) -> Result<()> {
        let BufferId::Channel { network, id: group } = channel else {
            return Err(ClientError::Invalid("/topic needs a channel".into()));
        };
        let (note, by) = {
            let mut st = self.lock();
            let me = st.me(*network)?;
            let c = st.net_mut(*network)?.chan_mut(group)?;
            c.info.topic = topic.into();
            for b in st.buffers.iter_mut().filter(|b| &b.id == channel) {
                b.topic = Some(topic.into());
            }
            (st.notice(channel, "--", &format!("{} changed the topic to: {topic}", me.nick)), me.nick)
        };
        self.emit(Event::Topic { buffer: channel.clone(), topic: topic.into(), by: Some(by) });
        self.emit(Event::Line(note));
        Ok(())
    }

    async fn open_query(&self, network: NetworkId, nick: &str) -> Result<BufferId> {
        let (b, buf) = {
            let mut st = self.lock();
            let peer = st.member_by_nick(network, nick)?;
            if peer.is_me {
                return Err(ClientError::Invalid("that's you".into()));
            }
            let b = BufferId::Query { network, peer: peer.id };
            let buf = st.open_buffer(b.clone(), None, false);
            (b, buf)
        };
        self.emit(Event::BufferOpened(buf));
        Ok(b)
    }

    async fn send(&self, buffer: &BufferId, text: &str, reply_to: Option<MsgId>) -> Result<MsgId> {
        self.post(buffer, text, reply_to, LineKind::Privmsg)
    }

    async fn send_action(&self, buffer: &BufferId, text: &str, reply_to: Option<MsgId>) -> Result<MsgId> {
        self.post(buffer, text, reply_to, LineKind::Action)
    }

    async fn send_file(
        &self,
        buffer: &BufferId,
        path: &std::path::Path,
        caption: &str,
        reply_to: Option<MsgId>,
    ) -> Result<MsgId> {
        let bytes = std::fs::read(path).map_err(|e| ClientError::Invalid(format!("{}: {e}", path.display())))?;
        let name = rainshadow_core::files::sanitize_file_name(
            &path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        );
        let net = buffer.network().ok_or_else(|| ClientError::Invalid("can't send to status".into()))?;
        let (line, ups) = {
            let mut st = self.lock();
            if st.offline {
                return Err(ClientError::Offline("the server is offline; sending a file needs it".into()));
            }
            let me = st.me(net)?;
            let (mut line, ups) = st.message(buffer, &me, LineKind::Privmsg, caption, reply_to);
            let id = line.id.expect("id");
            let info = rainshadow_core::FileInfo {
                mime: rainshadow_core::files::mime_for_name(&name).into(),
                name,
                size: bytes.len() as u64,
                cached: true,
            };
            line.file = Some(info.clone());
            st.find_line_mut(buffer, id)?.file = Some(info);
            st.files.insert(id, bytes);
            (line, ups)
        };
        let id = line.id.expect("id");
        self.emit(Event::Line(line));
        for u in ups {
            self.emit(Event::LineUpdated(u));
        }
        Ok(id)
    }

    async fn save_file(&self, buffer: &BufferId, id: MsgId, dest: &std::path::Path) -> Result<std::path::PathBuf> {
        let (name, bytes) = {
            let mut st = self.lock();
            let name = st
                .find_line_mut(buffer, id)?
                .file
                .as_ref()
                .map(|f| f.name.clone())
                .ok_or_else(|| ClientError::Invalid("that message has no file".into()))?;
            (name, st.files.get(&id).cloned().unwrap_or_default())
        };
        let path = if dest.is_dir() { dest.join(name) } else { dest.to_path_buf() };
        std::fs::write(&path, bytes).map_err(|e| ClientError::Invalid(format!("{}: {e}", path.display())))?;
        Ok(path)
    }

    async fn edit(&self, buffer: &BufferId, target: MsgId, text: &str) -> Result<()> {
        let l = {
            let mut st = self.lock();
            let l = st.find_line_mut(buffer, target)?;
            if !l.mine {
                return Err(ClientError::NotPermitted("you can only edit your own messages".into()));
            }
            l.text = text.into();
            l.edited = true;
            l.clone()
        };
        self.emit(Event::LineUpdated(l));
        Ok(())
    }

    async fn react(&self, buffer: &BufferId, target: MsgId, emoji: &str, remove: bool) -> Result<()> {
        let l = {
            let mut st = self.lock();
            let net = buffer.network().ok_or(ClientError::NoSuchBuffer)?;
            let me = st.me(net)?.nick;
            let l = st.find_line_mut(buffer, target)?;
            match l.reactions.iter_mut().position(|r| r.emoji == emoji) {
                Some(i) => {
                    let r = &mut l.reactions[i];
                    r.nicks.retain(|n| n != &me);
                    if !remove {
                        r.nicks.push(me);
                    }
                    if r.nicks.is_empty() {
                        l.reactions.remove(i);
                    }
                }
                None if !remove => l.reactions.push(Reaction { emoji: emoji.into(), nicks: vec![me] }),
                None => {}
            }
            l.clone()
        };
        self.emit(Event::LineUpdated(l));
        Ok(())
    }

    async fn mark_read(&self, buffer: &BufferId) {
        let info = {
            let mut st = self.lock();
            if !st.read_all(buffer) {
                return;
            }
            st.info(buffer)
        };
        if let Some(i) = info {
            self.emit(Event::BufferUpdated(i));
        }
    }

    async fn ui_state(&self) -> Option<Vec<u8>> {
        self.ui_state.lock().unwrap().clone()
    }

    async fn set_ui_state(&self, bytes: &[u8]) -> Result<()> {
        *self.ui_state.lock().unwrap() = Some(bytes.to_vec());
        Ok(())
    }

    async fn buffers(&self) -> Vec<BufferInfo> {
        let st = self.lock();
        st.buffers.iter().map(|b| st.decorate(b.clone())).collect()
    }

    async fn names(&self, buffer: &BufferId) -> Result<Vec<Member>> {
        let st = self.lock();
        let net = buffer.network().ok_or(ClientError::NoSuchBuffer)?;
        let n = st.net(net)?;
        Ok(match buffer {
            BufferId::Channel { id: group, .. } => {
                let c = n.chans.iter().find(|c| c.group == *group).ok_or(ClientError::NoSuchBuffer)?;
                n.members.iter().filter(|m| c.members.contains(&m.id)).map(|m| st.with_compared(net, m.clone())).collect()
            }
            BufferId::Query { peer, .. } => {
                n.members.iter().filter(|m| m.is_me || m.id == *peer).map(|m| st.with_compared(net, m.clone())).collect()
            }
            _ => n.members.iter().map(|m| st.with_compared(net, m.clone())).collect(),
        })
    }

    async fn whois(&self, network: NetworkId, nick: &str) -> Result<Member> {
        let st = self.lock();
        let m = st.member_by_nick(network, nick)?;
        Ok(st.with_compared(network, m))
    }

    async fn thread(&self, buffer: &BufferId, root: MsgId) -> Result<Vec<ChatLine>> {
        let st = self.lock();
        let v = st.lines.get(buffer).ok_or(ClientError::NoSuchBuffer)?;
        let mut ids = vec![root];
        let mut out = Vec::new();
        for l in v {
            let is_root = l.id == Some(root);
            let in_thread = l.reply_to.is_some_and(|p| ids.contains(&p));
            if is_root || in_thread {
                if let Some(id) = l.id {
                    ids.push(id);
                }
                out.push(l.clone());
            }
        }
        if out.is_empty() {
            return Err(ClientError::NoSuchMsgId(root.to_hex()[..6].into()));
        }
        Ok(out)
    }

    async fn resolve_msgid(&self, buffer: &BufferId, hex_prefix: &str) -> Result<MsgId> {
        if hex_prefix.len() < 4 {
            return Err(ClientError::Invalid("msgid prefix needs at least 4 hex chars".into()));
        }
        let st = self.lock();
        let v = st.lines.get(buffer).ok_or(ClientError::NoSuchBuffer)?;
        let hits: Vec<MsgId> = v.iter().filter_map(|l| l.id).filter(|id| id.matches_prefix(hex_prefix)).collect();
        match hits.as_slice() {
            [one] => Ok(*one),
            [] => Err(ClientError::NoSuchMsgId(hex_prefix.into())),
            _ => Err(ClientError::AmbiguousMsgId(hex_prefix.into())),
        }
    }

    async fn history_before(&self, buffer: &BufferId, before: Option<u64>, limit: usize) -> Result<HistoryPage> {
        let st = self.lock();
        let v = st.lines.get(buffer).ok_or(ClientError::NoSuchBuffer)?;
        let older: Vec<&ChatLine> = v.iter().filter(|l| before.is_none_or(|b| l.seq < b)).collect();
        let page: Vec<ChatLine> = older[older.len().saturating_sub(limit)..].iter().map(|l| (*l).clone()).collect();
        let before = page.first().map(|l| l.seq).filter(|s| *s > 0);
        Ok(HistoryPage { lines: page, before })
    }

    async fn search(&self, query: &str, buffer: Option<&BufferId>, limit: usize) -> Result<Vec<ChatLine>> {
        let q = query.to_lowercase();
        let st = self.lock();
        let mut hits: Vec<ChatLine> = st
            .lines
            .iter()
            .filter(|(b, _)| buffer.is_none_or(|x| x == *b))
            .flat_map(|(_, v)| v.iter())
            .filter(|l| l.kind != LineKind::Notice && l.text.to_lowercase().contains(&q))
            .cloned()
            .collect();
        hits.sort_by(|a, b| b.ts_ms.cmp(&a.ts_ms));
        hits.truncate(limit);
        Ok(hits)
    }

    async fn leave_network(&self, network: NetworkId, _recovery_key: Option<&str>) -> Result<()> {
        self.need_server("/network leave")?;
        let closed = {
            let mut st = self.lock();
            st.net(network)?;
            st.nets.retain(|n| n.info.id != network);
            let closed: Vec<BufferId> =
                st.buffers.iter().filter(|b| b.id.network() == Some(network)).map(|b| b.id.clone()).collect();
            st.buffers.retain(|b| b.id.network() != Some(network));
            st.lines.retain(|b, _| b.network() != Some(network));
            st.invites.remove(&network);
            closed
        };
        // Channels and queries first, the network buffer last, then NetworkLeft (as core).
        let (net_bufs, rest): (Vec<_>, Vec<_>) = closed.into_iter().partition(|b| matches!(b, BufferId::Network(_)));
        for b in rest.into_iter().chain(net_bufs) {
            self.emit(Event::BufferClosed(b));
        }
        self.emit(Event::NetworkLeft(network));
        Ok(())
    }

    async fn kick(&self, channel: &BufferId, nick: &str, reason: Option<&str>) -> Result<()> {
        self.need_server("/kick")?;
        let BufferId::Channel { network, id: group } = channel else {
            return Err(ClientError::Invalid("/kick needs a channel".into()));
        };
        let note = {
            let mut st = self.lock();
            let me = st.me(*network)?;
            let target = st.member_by_nick(*network, nick)?;
            let i_am_op = st.net(*network)?.info.i_am_op;
            let name = st.title_of(channel);
            let c = st.net_mut(*network)?.chan_mut(group)?;
            if !i_am_op && c.creator != Some(me.id) {
                return Err(ClientError::NotPermitted("only ops or the channel's creator can kick".into()));
            }
            if target.is_me {
                return Err(ClientError::Invalid("use /part to leave".into()));
            }
            if !c.members.contains(&target.id) {
                return Err(ClientError::Invalid(format!("{nick} is not in {name}")));
            }
            c.members.retain(|m| *m != target.id);
            c.info.member_count = Some(c.members.len());
            // Like core: an authenticated removal notice, then the reason as ordinary chat.
            let text = format!("{} was removed from {name} by {}", target.nick, me.nick);
            let why = reason.map(str::trim).filter(|r| !r.is_empty());
            st.seam(channel, &text, MemberChangeKind::Removed, &target, Some(&me), why)
        };
        self.emit(Event::Line(note));
        self.emit(Event::MembersChanged(channel.clone()));
        if let Some(r) = reason.map(str::trim).filter(|r| !r.is_empty()) {
            self.post(channel, &format!("removed {nick}: {r}"), None, LineKind::Action)?;
        }
        Ok(())
    }

    async fn pending_joins(&self) -> Vec<PendingJoinInfo> {
        self.lock().pending.clone()
    }

    async fn cancel_join(&self, id: &str) -> Result<()> {
        let mut st = self.lock();
        let before = st.pending.len();
        st.pending.retain(|p| !p.id.starts_with(id));
        if st.pending.len() == before {
            return Err(ClientError::Invalid(format!("no pending join {id}")));
        }
        Ok(())
    }

    async fn invites(&self, network: NetworkId) -> Result<Vec<InviteInfo>> {
        let st = self.lock();
        st.net(network)?;
        Ok(st.invites.get(&network).cloned().unwrap_or_default())
    }

    async fn revoke_invite(&self, network: NetworkId, id: &str) -> Result<()> {
        let mut st = self.lock();
        let v = st.invites.get_mut(&network).ok_or_else(|| ClientError::Invalid(format!("no invite {id}")))?;
        let i = v
            .iter()
            .position(|x| x.id.starts_with(id))
            .ok_or_else(|| ClientError::Invalid(format!("no invite {id}")))?;
        if v[i].used {
            return Err(ClientError::Invalid("that invite was already used".into()));
        }
        v.remove(i);
        Ok(())
    }

    async fn outbox(&self) -> Vec<PendingInfo> {
        let mut st = self.lock();
        let q = st.outbox.clone();
        q.into_iter()
            .filter_map(|(id, b)| {
                let l = st.find_line_mut(&b, id).ok()?.clone();
                Some(PendingInfo {
                    id,
                    buffer: b,
                    preview: l.text.chars().take(40).collect(),
                    created_ms: l.ts_ms,
                    attempts: 0,
                    last_error: None,
                })
            })
            .collect()
    }

    async fn retry_now(&self) {
        let offline = self.lock().offline;
        if !offline {
            self.flush();
        }
    }

    async fn discard_pending(&self, id: MsgId) -> Result<()> {
        // Like the core: queued or failed, the message is dropped and its line removed.
        let (buffer, n) = {
            let mut st = self.lock();
            let queued = st.outbox.iter().position(|(x, _)| *x == id);
            let buffer = match queued {
                Some(pos) => st.outbox.remove(pos).1,
                None => {
                    let b = st
                        .lines
                        .iter()
                        .find(|(_, v)| v.iter().any(|l| l.id == Some(id) && matches!(l.state, LineState::Failed(_))))
                        .map(|(b, _)| b.clone());
                    b.ok_or_else(|| ClientError::Invalid("that message isn't queued or failed".into()))?
                }
            };
            if let Some(v) = st.lines.get_mut(&buffer) {
                v.retain(|l| l.id != Some(id));
            }
            (buffer, st.outbox.len())
        };
        self.emit(Event::LineRemoved { buffer, id });
        let offline = self.lock().offline;
        self.emit_connectivity(!offline, n);
        Ok(())
    }

    async fn retry_pending(&self, id: MsgId) -> Result<()> {
        let (l, n, offline) = {
            let mut st = self.lock();
            let b = st
                .lines
                .iter()
                .find(|(_, v)| v.iter().any(|l| l.id == Some(id) && matches!(l.state, LineState::Failed(_))))
                .map(|(b, _)| b.clone())
                .ok_or_else(|| ClientError::Invalid("that message didn't fail".into()))?;
            let l = st.find_line_mut(&b, id)?;
            l.state = LineState::Pending;
            let l = l.clone();
            st.outbox.push((id, b));
            (l, st.outbox.len(), st.offline)
        };
        self.emit(Event::LineUpdated(l));
        self.emit_connectivity(!offline, n);
        if !offline {
            self.flush();
        }
        Ok(())
    }

    async fn connectivity(&self) -> Vec<ServerConnectivity> {
        let st = self.lock();
        vec![ServerConnectivity {
            url: st.servers.first().map(|s| s.url.clone()).unwrap_or_else(|| "http://127.0.0.1:7878".into()),
            online: !st.offline,
            since_ms: st.now_ms,
            last_ok_ms: None,
            queued: st.outbox.len(),
            next_retry_ms: None,
        }]
    }

    fn simulate_offline(&self, offline: bool) -> bool {
        let (changed, n) = {
            let mut st = self.lock();
            let changed = st.offline != offline;
            st.offline = offline;
            (changed, st.outbox.len())
        };
        if changed {
            let url = self.server_url();
            self.emit(Event::ServerStatus { url, reachable: !offline, last_ok_ms: None });
            if offline {
                self.emit_connectivity(false, n);
            } else {
                // Connectivity first (so the UI can say how many go out), then the flush.
                self.emit_connectivity(true, n);
                self.flush();
            }
        }
        true
    }

    async fn catch_up(&self, limit: usize) -> CatchUp {
        let st = self.lock();
        let mut cu = CatchUp::default();
        for info in &st.buffers {
            let b = &info.id;
            let read = st.local.read.get(b).copied().unwrap_or_default();
            let after: Vec<&ChatLine> =
                st.lines.get(b).map(|v| v.iter().filter(|l| l.seq >= read.seq).collect()).unwrap_or_default();
            if after.iter().any(|l| !l.mine) {
                let quiet = st.notify_of(b) == NotifyLevel::Quiet;
                let lines = if quiet {
                    vec![]
                } else {
                    after.iter().rev().take(limit).rev().map(|l| (*l).clone()).collect()
                };
                cu.buffers.push(BufferCatchUp {
                    buffer: st.decorate(info.clone()),
                    since_seq: read.seq,
                    since_ms: read.at_ms,
                    new_lines: after.iter().filter(|l| !l.mine && l.kind != LineKind::Notice).count(),
                    lines,
                    more: after.len() > limit,
                });
            }
            cu.for_you.extend(st.for_you_lines(b).into_iter().map(|(line, reason)| ForYouItem { line, reason }));
        }
        cu.buffers.sort_by(|a, b| b.buffer.last_activity_ms.cmp(&a.buffer.last_activity_ms));
        cu.for_you.sort_by(|a, b| b.line.ts_ms.cmp(&a.line.ts_ms));
        cu
    }

    async fn mark_all_read(&self, network: Option<NetworkId>) {
        let (infos, threads) = {
            let mut st = self.lock();
            let ids: Vec<BufferId> =
                st.buffers.iter().filter(|b| network.is_none() || b.id.network() == network).map(|b| b.id.clone()).collect();
            let mut infos = vec![];
            for b in &ids {
                if st.read_all(b) {
                    infos.push(b.clone());
                }
            }
            let keys: Vec<(BufferId, MsgId)> =
                st.local.follows.keys().filter(|(b, _)| network.is_none() || b.network() == network).cloned().collect();
            let mut threads = vec![];
            for (b, root) in keys {
                let last = st.replies(&b, root).last().map(|l| l.seq).unwrap_or(0);
                st.local.follows.insert((b.clone(), root), last);
                threads.extend(st.thread_summary(&b, root));
                if !infos.contains(&b) {
                    infos.push(b);
                }
            }
            (infos.iter().filter_map(|b| st.info(b)).collect::<Vec<_>>(), threads)
        };
        for i in infos {
            self.emit(Event::BufferUpdated(i));
        }
        for t in threads {
            self.emit(Event::ThreadUpdated(t));
        }
    }

    async fn follow_thread(&self, buffer: &BufferId, msg: MsgId, follow: bool) -> Result<ThreadSummary> {
        let (t, info) = {
            let mut st = self.lock();
            let t = st.set_following(buffer, msg, follow)?;
            (t, st.info(buffer))
        };
        self.emit(Event::ThreadUpdated(t.clone()));
        if let Some(i) = info {
            self.emit(Event::BufferUpdated(i));
        }
        Ok(t)
    }

    async fn mark_thread_read(&self, buffer: &BufferId, msg: MsgId) -> Result<()> {
        let up = {
            let mut st = self.lock();
            let root = st.root_of(buffer, msg);
            let key = (buffer.clone(), root);
            let last = st.replies(buffer, root).last().map(|l| l.seq).unwrap_or(0);
            match st.local.follows.get(&key) {
                Some(seen) if *seen < last => {
                    st.local.follows.insert(key, last);
                    Some((st.thread_summary(buffer, root), st.info(buffer)))
                }
                _ => None,
            }
        };
        if let Some((t, i)) = up {
            if let Some(t) = t {
                self.emit(Event::ThreadUpdated(t));
            }
            if let Some(i) = i {
                self.emit(Event::BufferUpdated(i));
            }
        }
        Ok(())
    }

    async fn thread_summaries(&self, buffer: &BufferId) -> Result<Vec<ThreadSummary>> {
        let st = self.lock();
        let v = st.lines.get(buffer).ok_or(ClientError::NoSuchBuffer)?;
        let roots: Vec<MsgId> = v
            .iter()
            .filter(|l| {
                l.reply_to.is_none()
                    && l.id.is_some_and(|id| l.reply_count > 0 || st.local.follows.contains_key(&(buffer.clone(), id)))
            })
            .filter_map(|l| l.id)
            .collect();
        Ok(roots.into_iter().filter_map(|r| st.thread_summary(buffer, r)).collect())
    }

    async fn followed_threads(&self) -> Vec<ThreadSummary> {
        let st = self.lock();
        let mut v: Vec<ThreadSummary> = st.local.follows.keys().filter_map(|(b, r)| st.thread_summary(b, *r)).collect();
        v.sort_by(|a, b| b.last_reply_ms.cmp(&a.last_reply_ms));
        v
    }

    async fn set_wake_blocked(&self, buffer: &BufferId, _nick: &str, _blocked: bool) -> Result<()> {
        if !self.lock().buffers.iter().any(|b| &b.id == buffer) {
            return Err(ClientError::NoSuchBuffer);
        }
        Ok(())
    }

    async fn hook_add(&self, _buffer: &BufferId, _name: &str) -> Result<String> {
        Err(ClientError::Invalid("the fake backend has no server to take webhooks".into()))
    }

    async fn hooks(&self, _buffer: &BufferId) -> Result<Vec<rainshadow_core::HookInfo>> {
        Ok(vec![])
    }

    async fn hook_link(&self, _buffer: &BufferId, name: &str) -> Result<String> {
        Err(ClientError::Invalid(format!("no hook named {name} here")))
    }

    async fn hook_remove(&self, _buffer: &BufferId, name: &str) -> Result<()> {
        Err(ClientError::Invalid(format!("no hook named {name} here")))
    }

    async fn set_notify(&self, buffer: &BufferId, level: NotifyLevel) -> Result<()> {
        let info = {
            let mut st = self.lock();
            if !st.buffers.iter().any(|b| &b.id == buffer) {
                return Err(ClientError::NoSuchBuffer);
            }
            st.local.notify.insert(buffer.clone(), level);
            st.info(buffer)
        };
        if let Some(i) = info {
            self.emit(Event::BufferUpdated(i));
        }
        Ok(())
    }

    async fn set_highlight(&self, network: NetworkId, word: &str, add: bool) -> Result<Vec<String>> {
        let w = word.trim();
        if w.is_empty() || w.contains(char::is_whitespace) || w.chars().count() > 32 {
            return Err(ClientError::Invalid("a highlight is one word, up to 32 characters".into()));
        }
        let mut st = self.lock();
        st.net(network)?;
        let list = st.local.highlights.entry(network).or_default();
        if add {
            if !list.iter().any(|x| x.eq_ignore_ascii_case(w)) {
                list.push(w.to_string());
            }
        } else {
            list.retain(|x| !x.eq_ignore_ascii_case(w));
        }
        Ok(list.clone())
    }

    async fn highlights(&self, network: NetworkId) -> Result<Vec<String>> {
        let st = self.lock();
        st.net(network)?;
        Ok(st.local.highlights.get(&network).cloned().unwrap_or_default())
    }

    async fn mark_compared(&self, network: NetworkId, nick: &str) -> Result<Member> {
        let m = {
            let mut st = self.lock();
            let m = st.member_by_nick(network, nick)?;
            if m.is_me {
                return Err(ClientError::Invalid("that's you: compare with the other person's /whois".into()));
            }
            let at_ms = st.now_ms;
            st.local.compared.retain(|c| !(c.network == network && (c.member == m.id || c.nick.eq_ignore_ascii_case(&m.nick))));
            st.local.compared.push(ComparedMark { network, member: m.id, nick: m.nick.clone(), fingerprint: m.fingerprint, at_ms });
            st.with_compared(network, m)
        };
        self.emit(Event::MembersChanged(BufferId::Network(network)));
        Ok(m)
    }

    async fn unmark_compared(&self, network: NetworkId, nick: &str) -> Result<()> {
        {
            let mut st = self.lock();
            st.net(network)?;
            let before = st.local.compared.len();
            st.local.compared.retain(|c| !(c.network == network && c.nick.eq_ignore_ascii_case(nick)));
            if st.local.compared.len() == before {
                return Err(ClientError::Invalid(format!("you haven't marked {nick} as compared")));
            }
        }
        self.emit(Event::MembersChanged(BufferId::Network(network)));
        Ok(())
    }

    async fn create_invite_with_note(&self, network: NetworkId, note: Option<&str>) -> Result<String> {
        let link = self.create_invite(network).await?;
        let note = note.map(str::trim).filter(|n| !n.is_empty()).map(str::to_string);
        if let Some(i) = self.lock().invites.get_mut(&network).and_then(|v| v.last_mut()) {
            i.note = note;
        }
        Ok(link)
    }

    async fn message_path(&self, buffer: &BufferId, id: MsgId) -> Result<MessagePath> {
        let st = self.lock();
        let l = st
            .lines
            .get(buffer)
            .and_then(|v| v.iter().find(|l| l.id == Some(id)))
            .cloned()
            .ok_or_else(|| ClientError::NoSuchMsgId(id.to_hex()[..6].into()))?;
        let net = buffer.network().ok_or(ClientError::NoSuchBuffer)?;
        let n = st.net(net)?;
        let ttl_secs = st.servers.iter().find(|s| s.url == n.info.server_url).map(|s| s.ttl_secs).unwrap_or(14 * 86_400);
        let sent_ms = if l.mine && l.state == LineState::Sent { st.local.sent.get(&id).copied() } else { None };
        let ids: Vec<MemberId> = match buffer {
            BufferId::Channel { id: g, .. } => n.chans.iter().find(|c| c.group == *g).map(|c| c.members.clone()).unwrap_or_default(),
            BufferId::Query { peer, .. } => vec![*peer],
            _ => n.members.iter().map(|m| m.id).collect(),
        };
        // The fake keeps no seams: everyone there now, as if recorded when it was sealed.
        let mut names: Vec<String> =
            n.members.iter().filter(|m| !m.is_me && ids.contains(&m.id)).map(|m| m.nick.clone()).collect();
        names.sort();
        let sealed_for = if l.state == LineState::Sent { SealedFor::Recorded(names) } else { SealedFor::NotSealed };
        Ok(MessagePath {
            id,
            buffer: buffer.clone(),
            mine: l.mine,
            state: l.state.clone(),
            written_ms: l.ts_ms,
            sent_ms,
            server_url: n.info.server_url.clone(),
            ttl_secs,
            held_until_ms: sent_ms.unwrap_or(l.ts_ms) + ttl_secs * 1000,
            sealed_for,
        })
    }

    async fn mark_unread(&self, buffer: &BufferId, from: MsgId) -> Result<()> {
        let info = {
            let mut st = self.lock();
            let v = st.lines.get(buffer).ok_or(ClientError::NoSuchBuffer)?;
            let pos = v
                .iter()
                .position(|l| l.id == Some(from))
                .ok_or_else(|| ClientError::NoSuchMsgId(from.to_hex()[..6].into()))?;
            let tail: Vec<ChatLine> = v[pos..].iter().filter(|l| !l.mine && l.kind != LineKind::Notice).cloned().collect();
            let seq = v[pos].seq;
            let b = st.buffers.iter_mut().find(|b| &b.id == buffer).ok_or(ClientError::NoSuchBuffer)?;
            b.unread = tail.len();
            b.mentions = tail.iter().filter(|l| l.mentions_me).count();
            st.local.read.entry(buffer.clone()).or_default().seq = seq;
            st.info(buffer).ok_or(ClientError::NoSuchBuffer)?
        };
        self.emit(Event::BufferUpdated(info));
        Ok(())
    }
}
