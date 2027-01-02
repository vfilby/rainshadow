//! Phase R local-only state (REDESIGN §11: C14 read positions and catch-up, C15 followed
//! threads, C16 seams, C17 notify levels and highlight words, C18 compared marks, C20 invite
//! notes, C21 message paths). A child module of `engine`.
//!
//! Nothing here is sent to a server or another member. It lives in `local.json`, a private
//! file encrypted at rest like `state.json` (SPEC §9.1). A data dir from before it has no such
//! file and starts with everything empty; a buffer that has history but no read position yet
//! counts as read up to its end (what a restart did before read positions were kept).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::*;
use crate::api::{
    BufferCatchUp, CatchUp, Compared, ComparedMark, ForYouItem, ForYouReason, MemberChange,
    MemberChangeKind, MessagePath, NotifyLevel, SealedFor, ReadPosition, ThreadSummary,
};
use crate::store::{ChangeKind, NetworkIdS, StoredChange, buffer_key, hex, secret_handle};

/// The file, relative to the data dir (listed in `atrest::PRIVATE_FILES`).
pub(crate) const LOCAL_FILE: &str = "local.json";

/// Most highlight words per network, and the longest one (bytes).
const MAX_HIGHLIGHTS: usize = 32;
const MAX_HIGHLIGHT_LEN: usize = 64;
/// Longest invite note (characters).
const MAX_NOTE_CHARS: usize = 200;
/// Thread marks kept per buffer for threads I don't follow (opened ones); followed and
/// unfollowed threads are always kept.
const MAX_SEEN_THREADS: usize = 200;
/// How far back an in-progress seam is looked for when its change lands.
const SEAM_LOOKBACK: usize = 500;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct LocalState {
    /// C14: by `store::buffer_key`.
    #[serde(default)]
    pub read: BTreeMap<String, ReadRec>,
    /// C15: by `store::buffer_key`.
    #[serde(default)]
    pub threads: BTreeMap<String, Vec<ThreadMark>>,
    /// C17: by `store::buffer_key`; absent = the buffer kind's default.
    #[serde(default)]
    pub notify: BTreeMap<String, Notify>,
    /// C17: by network ID (hex).
    #[serde(default)]
    pub highlights: BTreeMap<String, Vec<String>>,
    /// C18.
    #[serde(default)]
    pub compared: Vec<ComparedRec>,
    /// C20: by "<network hex>:<invite id>".
    #[serde(default)]
    pub invite_notes: BTreeMap<String, String>,
    /// C21: the member sets messages were sealed for, by `roster_key` (see
    /// `StoredLine::roster`). One entry per distinct set, so it grows only as membership
    /// changes.
    #[serde(default)]
    pub rosters: BTreeMap<String, Vec<MemberId>>,
    /// My network order (SPEC §8.10): network IDs (hex). Networks not listed go after.
    #[serde(default)]
    pub net_order: Vec<String>,
    /// When `net_order` was set (here or on another device); 0 = never.
    #[serde(default)]
    pub net_order_at: u64,
    /// My own sections and channel order (SPEC §8.10), by network ID (hex).
    #[serde(default)]
    pub layouts: BTreeMap<String, LayoutRec>,
}

/// One network's sidebar layout: my sections in order, each with its channels (group IDs,
/// hex) in order. Empty: the channels' shared groups.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct LayoutRec {
    pub sections: Vec<SectionRec>,
    pub at_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct SectionRec {
    pub name: String,
    pub channels: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub(crate) struct ReadRec {
    pub seq: u64,
    #[serde(default)]
    pub at_ms: u64,
    #[serde(default)]
    pub prev_seq: u64,
    #[serde(default)]
    pub prev_at_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct ThreadMark {
    pub root: MsgId,
    /// Replies at a history position below this were seen in the thread view.
    pub seen: u64,
    #[serde(default)]
    pub following: bool,
    /// Explicitly unfollowed: never auto-follow it again (a reply of mine still does).
    #[serde(default)]
    pub muted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Notify {
    All,
    ForYou,
    Quiet,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct ComparedRec {
    pub network: NetworkIdS,
    pub member: MemberId,
    pub nick: String,
    pub fingerprint: Fingerprint,
    pub at_ms: u64,
    /// Members I was already warned about (key changed since the comparison).
    #[serde(default)]
    pub warned: Vec<MemberId>,
}

impl From<Notify> for NotifyLevel {
    fn from(n: Notify) -> Self {
        match n {
            Notify::All => NotifyLevel::All,
            Notify::ForYou => NotifyLevel::ForYou,
            Notify::Quiet => NotifyLevel::Quiet,
        }
    }
}

impl From<NotifyLevel> for Notify {
    fn from(n: NotifyLevel) -> Self {
        match n {
            NotifyLevel::All => Notify::All,
            NotifyLevel::ForYou => Notify::ForYou,
            NotifyLevel::Quiet => Notify::Quiet,
        }
    }
}

impl From<ChangeKind> for MemberChangeKind {
    fn from(k: ChangeKind) -> Self {
        match k {
            ChangeKind::Created => MemberChangeKind::Created,
            ChangeKind::Joined => MemberChangeKind::Joined,
            ChangeKind::Added => MemberChangeKind::Added,
            ChangeKind::Leaving => MemberChangeKind::Leaving,
            ChangeKind::Left => MemberChangeKind::Left,
            ChangeKind::Removing => MemberChangeKind::Removing,
            ChangeKind::Removed => MemberChangeKind::Removed,
        }
    }
}

/// Read `local.json`; a missing file is an empty state. An unreadable one is replaced by an
/// empty state too (it holds nothing that can't be rebuilt), with a message saying so.
pub(crate) fn load(paths: &Paths) -> (LocalState, Option<String>) {
    let why = match paths.read(LOCAL_FILE) {
        Ok(None) => return (LocalState::default(), None),
        Ok(Some(b)) => match serde_json::from_slice(&b) {
            Ok(l) => return (l, None),
            Err(e) => e.to_string(),
        },
        Err(e) => e.to_string(),
    };
    (
        LocalState::default(),
        Some(format!(
            "{LOCAL_FILE} couldn't be read ({why}): read positions, followed threads, notify levels, highlight words, compared marks and invite notes start empty"
        )),
    )
}

/// `id → (parent, mine)` over a buffer's lines with an id.
type Parents = HashMap<MsgId, (Option<MsgId>, bool)>;

fn parents_of(lines: &[StoredLine]) -> Parents {
    lines
        .iter()
        .filter_map(|l| l.id.map(|id| (id, (l.reply_to, l.mine))))
        .collect()
}

/// The topmost ancestor of `id` that is in local history (`id` itself if it has none).
fn root_of(parents: &Parents, id: MsgId) -> MsgId {
    let mut cur = id;
    for _ in 0..64 {
        match parents.get(&cur).and_then(|(p, _)| *p) {
            Some(p) if parents.contains_key(&p) => cur = p,
            _ => break,
        }
    }
    cur
}

fn net_key(net: NetworkId) -> String {
    hex(&net.0)
}

fn note_key(net: NetworkId, id: &str) -> String {
    format!("{}:{id}", net_key(net))
}

/// A highlight word or invite note as stored: trimmed, no control or bidi characters.
fn clean_text(s: &str) -> String {
    rainshadow_proto::names::strip_unsafe(s).trim().to_string()
}

pub(crate) fn change(
    kind: ChangeKind,
    member: Option<MemberId>,
    nick: &str,
    actor: Option<(MemberId, String)>,
    reason: Option<String>,
    can_read: Option<usize>,
) -> StoredChange {
    let (actor, actor_nick) = match actor {
        Some((a, n)) => (Some(a), Some(n)),
        None => (None, None),
    };
    StoredChange { kind, member, nick: nick.to_string(), actor, actor_nick, reason, can_read }
}

impl Engine {
    // ===================================================================================
    // persistence
    // ===================================================================================

    pub(crate) fn save_local(&mut self) -> Result<()> {
        if self.local_dirty {
            let b = Zeroizing::new(
                serde_json::to_vec_pretty(&self.local).map_err(|e| ClientError::Storage(e.to_string()))?,
            );
            self.paths.write(LOCAL_FILE, &b)?;
            self.local_dirty = false;
        }
        Ok(())
    }

    /// Called when a buffer's history is first loaded: a buffer without a read position
    /// (older data dir) is read up to its end.
    pub(super) fn init_read(&mut self, b: &BufferId, len: usize) {
        if let std::collections::btree_map::Entry::Vacant(v) = self.local.read.entry(buffer_key(b)) {
            v.insert(ReadRec { seq: len as u64, ..Default::default() });
            self.local_dirty = true;
        }
    }

    /// Forget a buffer's local state (its history is gone).
    pub(super) fn forget_local(&mut self, b: &BufferId) {
        let k = buffer_key(b);
        let a = self.local.read.remove(&k).is_some();
        let t = self.local.threads.remove(&k).is_some();
        let n = self.local.notify.remove(&k).is_some();
        self.local_dirty |= a || t || n;
    }

    /// Forget a network's local state (I left it).
    pub(super) fn forget_local_network(&mut self, net: NetworkId) {
        let nk = net_key(net);
        self.local.highlights.remove(&nk);
        self.local.compared.retain(|c| NetworkId::from(c.network) != net);
        let prefix = format!("{nk}:");
        self.local.invite_notes.retain(|k, _| !k.starts_with(&prefix));
        self.local_dirty = true;
    }

    fn read_rec(&self, b: &BufferId) -> ReadRec {
        self.local.read.get(&buffer_key(b)).copied().unwrap_or_default()
    }

    pub(super) fn read_position(&self, b: &BufferId) -> ReadPosition {
        let r = self.read_rec(b);
        ReadPosition { seq: r.seq, at_ms: r.at_ms, prev_seq: r.prev_seq, prev_at_ms: r.prev_at_ms }
    }

    // ===================================================================================
    // C14: counting, read positions, catch-up
    // ===================================================================================

    /// Recompute a loaded buffer's unread, mention and for-you counts from its read
    /// position and thread marks.
    pub(super) fn recount(&mut self, b: &BufferId) {
        let Some(h) = self.hist.get(b) else { return };
        let read = (self.read_rec(b).seq as usize).min(h.lines.len());
        let mut unread = 0;
        let mut mentions = 0;
        for l in h.lines[read..].iter().filter(|l| !l.state.is_discarded()) {
            if !l.mine {
                unread += 1;
            }
            if self.mentions_me(b, l) {
                mentions += 1;
            }
        }
        let for_you = self.pending_for_you(b).len();
        let h = self.hist.get_mut(b).expect("checked above");
        h.unread = unread;
        h.mentions = mentions;
        h.for_you = for_you;
    }

    /// Recount and emit `BufferUpdated` if any count changed.
    pub(super) fn recount_and_report(&mut self, b: &BufferId) {
        let before = self.hist.get(b).map(|h| (h.unread, h.mentions, h.for_you));
        self.recount(b);
        let after = self.hist.get(b).map(|h| (h.unread, h.mentions, h.for_you));
        if before != after
            && let Some(info) = self.buffer_info(b)
        {
            self.emit(Event::BufferUpdated(info));
        }
    }

    /// Lines in a loaded buffer that need me and weren't seen: (history index, reason).
    fn pending_for_you(&self, b: &BufferId) -> Vec<(usize, ForYouReason)> {
        let Some(h) = self.hist.get(b) else { return vec![] };
        if self.notify_level(b) == NotifyLevel::Quiet {
            return vec![];
        }
        let lines = &h.lines;
        let read = (self.read_rec(b).seq as usize).min(lines.len());
        let marks: HashMap<MsgId, &ThreadMark> = self
            .local
            .threads
            .get(&buffer_key(b))
            .map(|v| v.iter().map(|m| (m.root, m)).collect())
            .unwrap_or_default();
        let start = marks
            .values()
            .filter(|m| m.following)
            .map(|m| m.seen as usize)
            .min()
            .unwrap_or(read)
            .min(read);
        if start >= lines.len() {
            return vec![];
        }
        let parents = parents_of(lines);
        let mut out = Vec::new();
        for (i, l) in lines.iter().enumerate().skip(start) {
            let Some(id) = l.id else { continue };
            if l.mine || l.kind == Kind::Notice || l.state.is_discarded() {
                continue;
            }
            let root = root_of(&parents, id);
            let mark = marks.get(&root).filter(|_| root != id);
            let Some(reason) = self.reason_of(b, l, &parents, root, mark.is_some_and(|m| m.following)) else {
                continue;
            };
            let pending = match &reason {
                ForYouReason::FollowedThread { .. } => mark.is_some_and(|m| i as u64 >= m.seen),
                _ => i >= read && mark.is_none_or(|m| i as u64 >= m.seen),
            };
            if pending {
                out.push((i, reason));
            }
        }
        out
    }

    /// Set [`ChatLine::for_you`] on lines rendered from `b` (one pass over the buffer).
    pub(super) fn tag_for_you(&self, b: &BufferId, lines: &mut [ChatLine]) {
        if lines.is_empty() {
            return;
        }
        let pending: HashMap<u64, ForYouReason> =
            self.pending_for_you(b).into_iter().map(|(i, r)| (i as u64, r)).collect();
        if pending.is_empty() {
            return;
        }
        for l in lines.iter_mut().filter(|l| &l.buffer == b) {
            l.for_you = pending.get(&l.seq).cloned();
        }
    }

    fn reason_of(
        &self,
        b: &BufferId,
        l: &StoredLine,
        parents: &Parents,
        root: MsgId,
        followed: bool,
    ) -> Option<ForYouReason> {
        let net = match b {
            BufferId::Status => return None,
            BufferId::Query { .. } => return Some(ForYouReason::Direct),
            BufferId::Network(n) | BufferId::Channel { network: n, .. } => *n,
        };
        let n = self.net(net).ok()?;
        if usability::mentions_nick(&l.text, &n.my_nick) {
            return Some(ForYouReason::Mention);
        }
        if let Some(w) = self.highlight_hit(net, &l.text) {
            return Some(ForYouReason::Highlight(w));
        }
        if l.reply_to.is_some_and(|p| parents.get(&p).is_some_and(|(_, mine)| *mine)) {
            return Some(ForYouReason::ReplyToMe);
        }
        if followed {
            return Some(ForYouReason::FollowedThread { root });
        }
        None
    }

    pub(super) fn highlight_hit(&self, net: NetworkId, text: &str) -> Option<String> {
        self.local
            .highlights
            .get(&net_key(net))?
            .iter()
            .find(|w| usability::mentions_nick(text, w))
            .cloned()
    }

    /// The read position moves past my own message when everything before it was read, so
    /// writing in a buffer doesn't leave it looking unread.
    pub(super) fn advance_read_over_mine(&mut self, b: &BufferId, idx: usize) {
        if let Some(r) = self.local.read.get_mut(&buffer_key(b))
            && r.seq == idx as u64
        {
            r.seq += 1;
            self.local_dirty = true;
        }
    }

    pub fn mark_read(&mut self, b: &BufferId) {
        self.ensure_hist(b);
        let len = self.hist[b].lines.len() as u64;
        let unread = self.hist[b].unread;
        let now = now_ms();
        let r = self.local.read.entry(buffer_key(b)).or_default();
        if r.seq < len {
            if unread > 0 {
                r.prev_seq = r.seq;
                r.prev_at_ms = r.at_ms;
            }
            r.seq = len;
        }
        r.at_ms = now;
        self.local_dirty = true;
        self.queue_read_sync(b);
        self.recount_and_report(b);
    }

    pub(super) fn set_read_seq(&mut self, b: &BufferId, seq: u64) {
        let r = self.local.read.entry(buffer_key(b)).or_default();
        r.seq = seq;
        r.at_ms = now_ms();
        self.local_dirty = true;
        self.queue_read_sync(b);
        self.recount_and_report(b);
    }

    pub fn mark_all_read(&mut self, network: Option<NetworkId>) {
        let ids: Vec<BufferId> = self
            .buffers()
            .into_iter()
            .map(|i| i.id)
            .filter(|b| network.is_none() || b.network() == network)
            .collect();
        for b in ids {
            let len = self.hist.get(&b).map_or(0, |h| h.lines.len() as u64);
            let roots: Vec<MsgId> = match self.local.threads.get_mut(&buffer_key(&b)) {
                Some(marks) => marks
                    .iter_mut()
                    .filter(|m| m.following && m.seen < len)
                    .map(|m| {
                        m.seen = len;
                        m.root
                    })
                    .collect(),
                None => vec![],
            };
            self.local_dirty |= !roots.is_empty();
            self.mark_read(&b);
            for r in roots {
                if let Ok(s) = self.thread_summary(&b, r) {
                    self.emit(Event::ThreadUpdated(s));
                }
            }
        }
    }

    pub fn since(&mut self, b: &BufferId, since_seq: Option<u64>, limit: usize) -> Result<BufferCatchUp> {
        let info = self.buffer_info(b).ok_or(ClientError::NoSuchBuffer)?;
        let h = &self.hist[b];
        let len = h.lines.len();
        let r = self.read_rec(b);
        let from = since_seq.unwrap_or(r.seq).min(len as u64);
        let since_ms = if from == r.seq {
            r.at_ms
        } else if from == r.prev_seq {
            r.prev_at_ms
        } else {
            0
        };
        let after: Vec<usize> = (from as usize..len).filter(|i| !h.lines[*i].state.is_discarded()).collect();
        let new_lines = after.iter().filter(|i| !h.lines[**i].mine).count();
        let counts = Self::reply_counts(&h.lines);
        let skip = after.len().saturating_sub(limit);
        let mut lines: Vec<ChatLine> = after[skip..]
            .iter()
            .map(|i| self.render(b, *i, &h.lines[*i], &counts))
            .collect();
        self.tag_for_you(b, &mut lines);
        Ok(BufferCatchUp { buffer: info, since_seq: from, since_ms, new_lines, lines, more: skip > 0 })
    }

    pub fn catch_up(&mut self, limit: usize) -> CatchUp {
        let ids: Vec<BufferId> = self.buffers().into_iter().map(|i| i.id).collect();
        let mut out = CatchUp::default();
        for b in ids {
            let Ok(mut c) = self.since(&b, None, limit) else { continue };
            let h = &self.hist[&b];
            let notices = h.lines[c.since_seq as usize..]
                .iter()
                .any(|l| l.kind == Kind::Notice && !l.state.is_discarded());
            if c.new_lines > 0 || notices || c.buffer.for_you > 0 {
                if c.buffer.notify == NotifyLevel::Quiet {
                    c.lines.clear();
                }
                out.buffers.push(c);
            }
            let counts = Self::reply_counts(&h.lines);
            for (i, reason) in self.pending_for_you(&b) {
                let mut line = self.render(&b, i, &h.lines[i], &counts);
                line.for_you = Some(reason.clone());
                out.for_you.push(ForYouItem { line, reason });
            }
        }
        out.buffers.sort_by(|a, b| b.buffer.last_activity_ms.cmp(&a.buffer.last_activity_ms));
        out.for_you.sort_by(|a, b| b.line.ts_ms.cmp(&a.line.ts_ms).then(b.line.seq.cmp(&a.line.seq)));
        out
    }

    // ===================================================================================
    // C15: threads
    // ===================================================================================

    fn marks_mut(&mut self, b: &BufferId) -> &mut Vec<ThreadMark> {
        self.local_dirty = true;
        self.local.threads.entry(buffer_key(b)).or_default()
    }

    fn mark_of(&self, b: &BufferId, root: &MsgId) -> Option<&ThreadMark> {
        self.local.threads.get(&buffer_key(b))?.iter().find(|m| &m.root == root)
    }

    /// The root of the thread `msg` is in. `NoSuchMsgId` if `msg` isn't in the buffer.
    fn thread_root(&mut self, b: &BufferId, msg: MsgId) -> Result<MsgId> {
        self.ensure_hist(b);
        let h = &self.hist[b];
        if !h.lines.iter().any(|l| l.id == Some(msg) && !l.state.is_discarded()) {
            return Err(ClientError::NoSuchMsgId(msg.to_hex()[..6].to_string()));
        }
        Ok(root_of(&parents_of(&h.lines), msg))
    }

    /// C15 auto-follow, for a line just pushed at `idx`: I replied (follow, seen), or
    /// someone replied in a thread I started or mentioned me in a reply (follow from here).
    /// Returns the thread's root if I follow it now.
    pub(super) fn auto_follow(&mut self, b: &BufferId, idx: usize) -> Option<MsgId> {
        let h = self.hist.get(b)?;
        let l = h.lines.get(idx)?;
        let id = l.id?;
        l.reply_to?;
        if l.kind == Kind::Notice {
            return None;
        }
        let parents = parents_of(&h.lines);
        let root = root_of(&parents, id);
        if root == id {
            return None;
        }
        let mine = l.mine;
        let started = parents.get(&root).is_some_and(|(_, m)| *m);
        let mentioned = !mine
            && b.network()
                .and_then(|n| self.net(n).ok())
                .is_some_and(|n| usability::mentions_nick(&l.text, &n.my_nick));
        let marks = self.local.threads.get(&buffer_key(b));
        let existing = marks.and_then(|v| v.iter().find(|m| m.root == root));
        let following = existing.is_some_and(|m| m.following);
        let muted = existing.is_some_and(|m| m.muted);
        if mine {
            let seen = idx as u64 + 1;
            let marks = self.marks_mut(b);
            match marks.iter_mut().find(|m| m.root == root) {
                Some(m) => {
                    m.following = true;
                    m.muted = false;
                    m.seen = m.seen.max(seen);
                }
                None => marks.push(ThreadMark { root, seen, following: true, muted: false }),
            }
            return Some(root);
        }
        if following {
            return Some(root);
        }
        if muted || !(started || mentioned) {
            return None;
        }
        let marks = self.marks_mut(b);
        match marks.iter_mut().find(|m| m.root == root) {
            Some(m) => {
                m.following = true;
                m.seen = m.seen.min(idx as u64);
            }
            None => marks.push(ThreadMark { root, seen: idx as u64, following: true, muted: false }),
        }
        Some(root)
    }

    pub fn set_following(&mut self, b: &BufferId, msg: MsgId, on: bool) -> Result<ThreadSummary> {
        let root = self.thread_root(b, msg)?;
        let len = self.hist[b].lines.len() as u64;
        let marks = self.marks_mut(b);
        match marks.iter_mut().find(|m| m.root == root) {
            Some(m) => {
                if on && !m.following {
                    m.seen = len;
                }
                m.following = on;
                m.muted = !on;
            }
            None => marks.push(ThreadMark { root, seen: len, following: on, muted: !on }),
        }
        self.queue_thread_sync(b, root);
        self.recount_and_report(b);
        let s = self.thread_summary(b, root)?;
        self.emit(Event::ThreadUpdated(s.clone()));
        Ok(s)
    }

    pub fn mark_thread_read(&mut self, b: &BufferId, msg: MsgId) -> Result<()> {
        let root = self.thread_root(b, msg)?;
        let len = self.hist[b].lines.len() as u64;
        let marks = self.marks_mut(b);
        let changed = match marks.iter_mut().find(|m| m.root == root) {
            Some(m) if m.seen >= len => false,
            Some(m) => {
                m.seen = len;
                true
            }
            None => {
                marks.push(ThreadMark { root, seen: len, following: false, muted: false });
                // Keep the opened-only marks bounded (oldest first).
                let extra = marks.iter().filter(|m| !m.following && !m.muted).count();
                if extra > MAX_SEEN_THREADS {
                    let mut drop = extra - MAX_SEEN_THREADS;
                    marks.retain(|m| {
                        if drop > 0 && !m.following && !m.muted {
                            drop -= 1;
                            false
                        } else {
                            true
                        }
                    });
                }
                true
            }
        };
        if changed {
            self.queue_thread_sync(b, root);
            self.recount_and_report(b);
            let s = self.thread_summary(b, root)?;
            self.emit(Event::ThreadUpdated(s));
        }
        Ok(())
    }

    /// Summaries of every thread in a loaded buffer (roots with replies, plus marked
    /// roots that are in history), in root order.
    fn summaries(&self, b: &BufferId) -> Vec<ThreadSummary> {
        let Some(h) = self.hist.get(b) else { return vec![] };
        let parents = parents_of(&h.lines);
        let read = self.read_rec(b).seq;
        let net = b.network();
        let mut by_root: BTreeMap<usize, ThreadSummary> = BTreeMap::new();
        let pos: HashMap<MsgId, usize> = h
            .lines
            .iter()
            .enumerate()
            .filter_map(|(i, l)| l.id.map(|id| (id, i)))
            .collect();
        let empty = |root: MsgId| {
            let m = self.mark_of(b, &root);
            ThreadSummary {
                buffer: b.clone(),
                root,
                replies: 0,
                repliers: vec![],
                last_reply_ms: 0,
                new_replies: 0,
                following: m.is_some_and(|m| m.following),
            }
        };
        if let Some(marks) = self.local.threads.get(&buffer_key(b)) {
            for m in marks {
                if let Some(p) = pos.get(&m.root)
                    && (m.following || m.muted)
                {
                    by_root.insert(*p, empty(m.root));
                }
            }
        }
        for (i, l) in h.lines.iter().enumerate() {
            let Some(id) = l.id else { continue };
            if l.reply_to.is_none() || l.state.is_discarded() {
                continue;
            }
            let root = root_of(&parents, id);
            if root == id {
                continue;
            }
            let Some(rp) = pos.get(&root) else { continue };
            let s = by_root.entry(*rp).or_insert_with(|| empty(root));
            s.replies += 1;
            s.last_reply_ms = s.last_reply_ms.max(l.ts_ms);
            if let Some(f) = l.from {
                let nick = match net {
                    Some(n) => self.display_nick(n, &f),
                    None => short_hex(&f),
                };
                if !s.repliers.contains(&nick) {
                    s.repliers.push(nick);
                }
            }
            if !l.mine {
                let seen = match self.mark_of(b, &root) {
                    Some(m) if m.following => m.seen,
                    Some(m) => m.seen.max(read),
                    None => read,
                };
                if i as u64 >= seen {
                    s.new_replies += 1;
                }
            }
        }
        by_root.into_values().collect()
    }

    pub fn thread_summaries(&mut self, b: &BufferId) -> Result<Vec<ThreadSummary>> {
        self.buffer_info(b).ok_or(ClientError::NoSuchBuffer)?;
        Ok(self.summaries(b))
    }

    pub fn thread_summary(&mut self, b: &BufferId, msg: MsgId) -> Result<ThreadSummary> {
        let root = self.thread_root(b, msg)?;
        let s = self.summaries(b).into_iter().find(|s| s.root == root);
        Ok(s.unwrap_or_else(|| ThreadSummary {
            buffer: b.clone(),
            root,
            replies: 0,
            repliers: vec![],
            last_reply_ms: 0,
            new_replies: 0,
            following: self.mark_of(b, &root).is_some_and(|m| m.following),
        }))
    }

    pub fn followed_threads(&mut self) -> Vec<ThreadSummary> {
        let ids: Vec<BufferId> = self.buffers().into_iter().map(|i| i.id).collect();
        let mut out: Vec<ThreadSummary> = ids
            .iter()
            .filter(|b| self.local.threads.get(&buffer_key(b)).is_some_and(|v| v.iter().any(|m| m.following)))
            .flat_map(|b| self.summaries(b).into_iter().filter(|s| s.following))
            .collect();
        out.sort_by(|a, b| b.last_reply_ms.cmp(&a.last_reply_ms));
        out
    }

    // ===================================================================================
    // C16: seams
    // ===================================================================================

    /// A membership notice with its structured change.
    pub(super) fn seam(&mut self, b: &BufferId, marker: &str, text: String, change: StoredChange) {
        self.push_line(
            b,
            StoredLine {
                id: None,
                from: None,
                nick: marker.to_string(),
                ts_ms: now_ms(),
                kind: Kind::Notice,
                text,
                reply_to: None,
                edited: false,
                reactions: vec![],
                mine: true,
                state: StoredState::Sent,
                file: None,
                change: Some(change),
                sent_ms: None,
                roster: None,
            },
        );
    }

    /// Settle `member`'s latest seam in `b` if it is still in progress (Leaving/Removing):
    /// it becomes `kind` with the final count (and `text`, if given). Emits `SeamUpdated`.
    /// False if there is no such seam (the caller then adds a new one).
    pub(super) fn settle_seam(
        &mut self,
        b: &BufferId,
        member: &MemberId,
        kind: ChangeKind,
        text: Option<String>,
        can_read: usize,
    ) -> bool {
        self.ensure_hist(b);
        let h = self.hist.get_mut(b).expect("loaded");
        let len = h.lines.len();
        let start = len.saturating_sub(SEAM_LOOKBACK);
        let Some(i) = (start..len)
            .rev()
            .find(|i| h.lines[*i].change.as_ref().is_some_and(|c| c.member.as_ref() == Some(member)))
        else {
            return false;
        };
        let l = &mut h.lines[i];
        let c = l.change.as_mut().expect("found above");
        if !matches!(c.kind, ChangeKind::Leaving | ChangeKind::Removing) {
            return false;
        }
        c.kind = kind;
        c.can_read = Some(can_read);
        if let Some(t) = text {
            l.text = t;
        }
        h.dirty = true;
        let counts = Self::reply_counts(&h.lines);
        let line = self.render(b, i, &self.hist[b].lines[i], &counts);
        self.emit(Event::SeamUpdated(line));
        true
    }

    pub(super) fn render_change(&self, b: &BufferId, c: &StoredChange) -> MemberChange {
        let me = b.network().and_then(|n| self.net(n).ok()).map(|n| n.my_member);
        MemberChange {
            kind: c.kind.into(),
            member: c.member,
            nick: c.nick.clone(),
            me: c.member.is_some() && c.member == me,
            actor: c.actor,
            actor_nick: c.actor_nick.clone(),
            reason: c.reason.clone(),
            can_read: c.can_read,
        }
    }

    /// Members of a group right now (for seam counts).
    pub(super) fn group_size(&self, g: &GroupRef) -> Option<usize> {
        self.load_gref(g).ok().map(|grp| distinct_members(&grp))
    }

    // ===================================================================================
    // C17: notify levels and highlight words
    // ===================================================================================

    pub(super) fn notify_level(&self, b: &BufferId) -> NotifyLevel {
        match self.local.notify.get(&buffer_key(b)) {
            Some(n) => (*n).into(),
            None => match b {
                BufferId::Query { .. } | BufferId::Channel { .. } => NotifyLevel::All,
                BufferId::Network(_) | BufferId::Status => NotifyLevel::ForYou,
            },
        }
    }

    pub fn set_notify(&mut self, b: &BufferId, level: NotifyLevel) -> Result<()> {
        self.buffer_info(b).ok_or(ClientError::NoSuchBuffer)?;
        self.local.notify.insert(buffer_key(b), level.into());
        self.local_dirty = true;
        self.recount(b);
        if let Some(info) = self.buffer_info(b) {
            self.emit(Event::BufferUpdated(info));
        }
        Ok(())
    }

    pub fn highlights(&self, net: NetworkId) -> Result<Vec<String>> {
        self.net(net)?;
        Ok(self.local.highlights.get(&net_key(net)).cloned().unwrap_or_default())
    }

    pub fn set_highlight(&mut self, net: NetworkId, word: &str, add: bool) -> Result<Vec<String>> {
        self.net(net)?;
        let w = clean_text(word);
        if w.is_empty() {
            return Err(ClientError::Invalid("highlight what?".into()));
        }
        if w.len() > MAX_HIGHLIGHT_LEN {
            return Err(ClientError::Invalid(format!("highlight words are at most {MAX_HIGHLIGHT_LEN} bytes")));
        }
        let list = self.local.highlights.entry(net_key(net)).or_default();
        let pos = list.iter().position(|x| x.to_lowercase() == w.to_lowercase());
        match (add, pos) {
            (true, Some(_)) => {}
            (true, None) if list.len() >= MAX_HIGHLIGHTS => {
                return Err(ClientError::Invalid(format!("at most {MAX_HIGHLIGHTS} highlight words per network")));
            }
            (true, None) => list.push(w),
            (false, Some(i)) => {
                list.remove(i);
            }
            (false, None) => return Err(ClientError::Invalid(format!("{w:?} isn't a highlight word here"))),
        }
        let out = list.clone();
        if out.is_empty() {
            self.local.highlights.remove(&net_key(net));
        }
        self.local_dirty = true;
        let loaded: Vec<BufferId> = self.hist.keys().filter(|b| b.network() == Some(net)).cloned().collect();
        for b in loaded {
            self.recount_and_report(&b);
        }
        Ok(out)
    }

    // ===================================================================================
    // C18: compared marks
    // ===================================================================================

    /// The nick `id` claimed (without a collision suffix), else its display nick.
    pub(super) fn claimed_nick(&self, net: NetworkId, id: &MemberId) -> String {
        self.net(net)
            .ok()
            .and_then(|n| n.nicks.iter().find(|(m, _)| m == id).map(|(_, s)| s.clone()))
            .unwrap_or_else(|| self.display_nick(net, id))
    }

    /// `nick` is the nick `id` claimed ([`Self::claimed_nick`]): a re-joiner under the
    /// same name shows with a suffix, and must still match the mark.
    pub(super) fn compared_state(&self, net: NetworkId, id: &MemberId, fp: &Fingerprint, nick: &str) -> Compared {
        let marks = self.local.compared.iter().filter(|c| NetworkId::from(c.network) == net);
        let mut by_nick = None;
        for c in marks {
            if &c.member == id {
                return if &c.fingerprint == fp {
                    Compared::Yes { at_ms: c.at_ms }
                } else {
                    Compared::KeyChanged { at_ms: c.at_ms }
                };
            }
            if c.nick.to_lowercase() == nick.to_lowercase() {
                by_nick = Some(c.at_ms);
            }
        }
        match by_nick {
            Some(at_ms) => Compared::KeyChanged { at_ms },
            None => Compared::Never,
        }
    }

    fn member_in_network(&self, net: NetworkId, nick: &str) -> Result<Member> {
        self.whois(net, nick)
    }

    pub fn mark_compared(&mut self, net: NetworkId, nick: &str) -> Result<Member> {
        let m = self.member_in_network(net, nick)?;
        if m.is_me {
            return Err(ClientError::Invalid("that's you: compare your fingerprint with someone else".into()));
        }
        let claimed = self.claimed_nick(net, &m.id);
        let lower = claimed.to_lowercase();
        self.local.compared.retain(|c| {
            NetworkId::from(c.network) != net || (c.member != m.id && c.nick.to_lowercase() != lower)
        });
        self.local.compared.push(ComparedRec {
            network: net.into(),
            member: m.id,
            nick: claimed,
            fingerprint: m.fingerprint,
            at_ms: now_ms(),
            warned: vec![],
        });
        self.local_dirty = true;
        self.members_changed_all(net);
        self.member_in_network(net, nick)
    }

    pub fn unmark_compared(&mut self, net: NetworkId, nick: &str) -> Result<()> {
        self.net(net)?;
        let id = self.member_by_nick(net, nick).ok();
        let lower = match &id {
            Some(i) => self.claimed_nick(net, i).to_lowercase(),
            None => nick.trim().to_lowercase(),
        };
        let before = self.local.compared.len();
        self.local.compared.retain(|c| {
            NetworkId::from(c.network) != net || (Some(c.member) != id && c.nick.to_lowercase() != lower)
        });
        if self.local.compared.len() == before {
            return Err(ClientError::Invalid(format!("you haven't marked {} as compared", nick.trim())));
        }
        self.local_dirty = true;
        self.members_changed_all(net);
        Ok(())
    }

    pub fn compared_marks(&self, net: NetworkId) -> Result<Vec<ComparedMark>> {
        self.net(net)?;
        Ok(self
            .local
            .compared
            .iter()
            .filter(|c| NetworkId::from(c.network) == net)
            .map(|c| ComparedMark {
                network: net,
                member: c.member,
                nick: c.nick.clone(),
                fingerprint: c.fingerprint,
                at_ms: c.at_ms,
            })
            .collect())
    }

    /// After `member` claimed a nick: if their key isn't the one I compared for them (or
    /// for that nick), say so once, loudly.
    pub(super) fn check_compared(&mut self, net: NetworkId, member: MemberId) {
        if self.local.compared.is_empty() || self.my_member(net).ok() == Some(member) {
            return;
        }
        let nick = self.display_nick(net, &member);
        let Ok(grp) = self.load_gref(&GroupRef::Network(net)) else { return };
        let Some(m) = grp
            .members()
            .filter_map(|x| self.to_member(net, &x))
            .find(|x| x.id == member)
        else {
            return;
        };
        let claimed = self.claimed_nick(net, &member);
        let Compared::KeyChanged { at_ms } = self.compared_state(net, &member, &m.fingerprint, &claimed) else {
            return;
        };
        let lower = claimed.to_lowercase();
        let Some(rec) = self.local.compared.iter_mut().find(|c| {
            NetworkId::from(c.network) == net && (c.member == member || c.nick.to_lowercase() == lower)
        }) else {
            return;
        };
        if rec.warned.contains(&member) {
            return;
        }
        rec.warned.push(member);
        self.local_dirty = true;
        self.notice(
            &BufferId::Network(net),
            "!!",
            format!(
                "{nick}'s key is not the one you compared: this is a different key (a new device or someone else using the name). Compare fingerprints again before relying on it."
            ),
        );
        self.emit(Event::ComparedKeyChanged { network: net, member, nick, compared_ms: at_ms });
    }

    // ===================================================================================
    // C20: invite notes
    // ===================================================================================

    pub async fn create_invite_with_note(&mut self, net: NetworkId, note: Option<&str>) -> Result<String> {
        let link = self.create_invite(net).await?;
        let note = note.map(clean_text).filter(|n| !n.is_empty());
        if let Some(n) = note
            && let Some(i) = self.net(net)?.invites.last()
        {
            let id = secret_handle(&i.secret);
            self.local.invite_notes.insert(note_key(net, &id), n.chars().take(MAX_NOTE_CHARS).collect());
            self.local_dirty = true;
        }
        Ok(link)
    }

    pub fn set_invite_note(&mut self, net: NetworkId, id: &str, note: Option<&str>) -> Result<()> {
        let id = id.trim().to_ascii_lowercase();
        if !self.net(net)?.invites.iter().any(|i| secret_handle(&i.secret) == id) {
            return Err(ClientError::Invalid(format!("no invite {id}")));
        }
        match note.map(clean_text).filter(|n| !n.is_empty()) {
            Some(n) => self.local.invite_notes.insert(note_key(net, &id), n.chars().take(MAX_NOTE_CHARS).collect()),
            None => self.local.invite_notes.remove(&note_key(net, &id)),
        };
        self.local_dirty = true;
        Ok(())
    }

    pub(super) fn invite_note(&self, net: NetworkId, id: &str) -> Option<String> {
        self.local.invite_notes.get(&note_key(net, id)).cloned()
    }

    pub(super) fn forget_invite_note(&mut self, net: NetworkId, id: &str) {
        if self.local.invite_notes.remove(&note_key(net, id)).is_some() {
            self.local_dirty = true;
        }
    }

    // ===================================================================================
    // C21: message path
    // ===================================================================================

    /// Note when the server accepted my message `id` (sent now) and the roster key it was
    /// sealed for: on its line if it already exists (outbox flush), else for the line about
    /// to be pushed.
    pub(crate) fn note_sent(&mut self, g: &GroupRef, id: MsgId, roster: String) {
        let now = now_ms();
        let b = g.buffer();
        if let Some(h) = self.hist.get_mut(&b)
            && let Some(l) = h.lines.iter_mut().rev().take(2000).find(|l| l.id == Some(id) && l.mine)
        {
            if l.sent_ms.is_none() {
                l.sent_ms = Some(now);
                h.dirty = true;
            }
            if l.roster.is_none() {
                l.roster = Some(roster);
                h.dirty = true;
            }
            return;
        }
        self.sent_pending.insert(id, (now, roster));
    }

    /// Keep a group's members (one entry per person, devices folded) in the roster table and
    /// return its key: the first 8 bytes of SHA-256 over the sorted IDs, hex.
    pub(crate) fn keep_roster(&mut self, mut members: Vec<MemberId>) -> String {
        members.sort();
        members.dedup();
        let mut d = Sha256::new();
        for m in &members {
            d.update(m.as_bytes());
        }
        let key = hex(&d.finalize()[..8]);
        if !self.local.rosters.contains_key(&key) {
            self.local.rosters.insert(key.clone(), members);
            self.local_dirty = true;
        }
        key
    }

    /// Who line `i` of `b` was sealed for. What this device recorded as it sealed or opened
    /// it, else worked out backwards from today's members through the membership seams after
    /// it, else unknown: a seam that names no member, contradicts the members worked out at
    /// that point, or counts a different number of readers means this history doesn't hold
    /// every change.
    fn sealed_for(&self, b: &BufferId, net: NetworkId, i: usize) -> SealedFor {
        let me = self.net(net).ok().map(|n| n.my_member);
        let h = &self.hist[b];
        let names = |set: &[MemberId]| {
            let mut v: Vec<String> =
                set.iter().filter(|m| Some(**m) != me).map(|m| self.display_nick(net, m)).collect();
            v.sort_by_key(|n| n.to_lowercase());
            v
        };
        if let Some(set) = h.lines[i].roster.as_ref().and_then(|k| self.local.rosters.get(k)) {
            return SealedFor::Recorded(names(set));
        }
        let Ok(group) = GroupRef::from_buffer(b).and_then(|g| self.load_gref(&g)) else {
            return SealedFor::Unknown;
        };
        let seams = h.lines[i + 1..].iter().filter_map(|l| l.change.as_ref());
        match estimate_members(member_ids(&group), seams) {
            Some((set, changes)) => SealedFor::Estimated { names: names(&set), changes },
            None => SealedFor::Unknown,
        }
    }

    pub fn message_path(&mut self, b: &BufferId, id: MsgId) -> Result<MessagePath> {
        let net = b.network().ok_or(ClientError::NoSuchBuffer)?;
        self.ensure_hist(b);
        let h = &self.hist[b];
        let (i, l) = h
            .lines
            .iter()
            .enumerate()
            .find(|(_, l)| l.id == Some(id) && !l.state.is_discarded())
            .ok_or_else(|| ClientError::NoSuchMsgId(id.to_hex()[..6].to_string()))?;
        let counts = Self::reply_counts(&h.lines);
        let line = self.render(b, i, l, &counts);
        let n = self.net(net)?;
        let ttl_secs = self
            .state
            .servers
            .iter()
            .find(|s| s.url == n.server_url)
            .map(|s| s.ttl_secs)
            .unwrap_or(14 * 86_400);
        let sent_ms = if l.mine { l.sent_ms } else { None };
        // Not sealed yet: queued or failed.
        let sealed_for = match l.state {
            StoredState::Sent => self.sealed_for(b, net, i),
            _ => SealedFor::NotSealed,
        };
        Ok(MessagePath {
            id,
            buffer: b.clone(),
            mine: line.mine,
            state: line.state,
            written_ms: line.ts_ms,
            sent_ms,
            server_url: n.server_url.clone(),
            ttl_secs,
            held_until_ms: sent_ms.unwrap_or(line.ts_ms) + ttl_secs * 1000,
            sealed_for,
        })
    }
}

/// C21: the members before `seams` (oldest first), worked out backwards from `now`, and how
/// many changes that undid. `None` when the seams can't account for it: one names no member,
/// says someone joined who isn't there at that point or left who is, or counts a different
/// number of readers than the members worked out.
pub(crate) fn estimate_members<'a>(
    now: Vec<MemberId>,
    seams: impl DoubleEndedIterator<Item = &'a StoredChange>,
) -> Option<(Vec<MemberId>, usize)> {
    let mut set = now;
    set.sort();
    set.dedup();
    let mut changes = 0;
    for c in seams.rev() {
        // In progress: it settles in place when the change lands.
        if matches!(c.kind, ChangeKind::Leaving | ChangeKind::Removing) {
            continue;
        }
        let m = c.member?;
        if c.can_read.is_some_and(|n| n != set.len()) {
            return None;
        }
        let joined = matches!(c.kind, ChangeKind::Created | ChangeKind::Joined | ChangeKind::Added);
        if set.contains(&m) != joined {
            return None;
        }
        if joined {
            set.retain(|x| *x != m);
        } else {
            set.push(m);
        }
        changes += 1;
    }
    Some((set, changes))
}

#[cfg(test)]
mod estimate_tests {
    use super::*;

    fn m(b: u8) -> MemberId {
        MemberId::from_slice(&[b; 16]).unwrap()
    }

    fn seam(kind: ChangeKind, who: u8, can_read: Option<usize>) -> StoredChange {
        change(kind, Some(m(who)), "x", None, None, can_read)
    }

    #[test]
    fn undoes_joins_and_leaves_newest_first() {
        // then: 1, 2, 3; 4 added (4 readers), 3 left (3), 5 joined (4).
        let seams = [
            seam(ChangeKind::Added, 4, Some(4)),
            seam(ChangeKind::Left, 3, Some(3)),
            seam(ChangeKind::Leaving, 9, None),
            seam(ChangeKind::Joined, 5, Some(4)),
        ];
        let (mut set, n) = estimate_members(vec![m(1), m(2), m(4), m(5), m(2)], seams.iter()).unwrap();
        set.sort();
        assert_eq!((set, n), (vec![m(1), m(2), m(3)], 3));
        assert_eq!(estimate_members(vec![m(1)], std::iter::empty()), Some((vec![m(1)], 0)));
    }

    #[test]
    fn a_gap_in_the_history_is_unknown_not_a_guess() {
        // A join of someone who isn't here now: a leave this history doesn't show.
        assert_eq!(estimate_members(vec![m(1)], [seam(ChangeKind::Joined, 2, None)].iter()), None);
        // A leave of someone who is: a rejoin it doesn't show.
        assert_eq!(estimate_members(vec![m(1), m(2)], [seam(ChangeKind::Left, 2, None)].iter()), None);
        // The count of readers doesn't match.
        assert_eq!(estimate_members(vec![m(1), m(2)], [seam(ChangeKind::Joined, 2, Some(3))].iter()), None);
        // A seam that names no one.
        let blank = change(ChangeKind::Left, None, "x", None, None, None);
        assert_eq!(estimate_members(vec![m(1)], [blank].iter()), None);
    }
}
