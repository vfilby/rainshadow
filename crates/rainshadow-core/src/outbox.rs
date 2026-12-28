//! Offline handling: the persistent outbox of queued messages, per-server connectivity
//! with backoff, and fail-fast `Offline` errors for commands that need the server.
//!
//! * Messages (say, /me, reply, edit, react, topic) go through [`Engine::post_app`]: sent
//!   now when the server is up and nothing is queued ahead of them in that group, else
//!   queued as a *plaintext intent* (`AppMessage`, id fixed at queue time) and encrypted
//!   at flush time, so an epoch change while offline doesn't matter.
//! * The poller probes offline servers with `GET /v1/info` on a backoff (2 s → 30 s, with
//!   jitter); when one answers it is marked online and the outbox flushes in order.
//! * Network failures never surface as `Event::Error`; [`Event::Connectivity`] covers them.

use super::*;
use crate::api::{PendingInfo, ServerConnectivity};
use crate::store::{OutboxEntry, OutboxTarget};
use rainshadow_proto::api::ServerInfo;

const BACKOFF_BASE_MS: u64 = 2_000;
const BACKOFF_MAX_MS: u64 = 30_000;
/// Given-up messages kept for `retry_pending`.
const MAX_FAILED: usize = 200;
/// How old a server's `/v2/info` may get before the poller re-reads it (its release, for
/// "this server needs updating"; its retention).
const INFO_REFRESH_MS: u64 = 60 * 60 * 1000;

/// Reachability of one server URL.
#[derive(Clone, Debug)]
pub(crate) struct ConnState {
    pub online: bool,
    pub since_ms: u64,
    pub last_ok_ms: Option<u64>,
    pub fail_streak: u32,
    pub next_probe_ms: u64,
    /// (online, queued) last reported in an [`Event::Connectivity`].
    pub last_emit: Option<(bool, usize)>,
    /// Why the server answers but can't be used (a client/server version mismatch), as
    /// last reported; cleared once it works again.
    pub incompatible: Option<String>,
}

impl ConnState {
    fn assumed_up() -> Self {
        Self {
            online: true,
            since_ms: now_ms(),
            last_ok_ms: None,
            fail_streak: 0,
            next_probe_ms: 0,
            last_emit: None,
            incompatible: None,
        }
    }
}

/// Network-level failure or a gateway saying the server is down: retry later.
pub(crate) fn is_unavailable(e: &TransportError) -> bool {
    matches!(
        e,
        TransportError::Network(_) | TransportError::Server { status: 502..=504, .. }
    )
}

pub(crate) fn is_unavailable_err(e: &ClientError) -> bool {
    matches!(e, ClientError::Transport(t) if is_unavailable(t))
}

/// `http://mini.example:7878` → `mini.example:7878` (for messages).
fn host_of(url: &str) -> &str {
    url.split_once("://").map(|(_, h)| h).unwrap_or(url)
}

fn backoff_ms(streak: u32) -> u64 {
    let base = (BACKOFF_BASE_MS << streak.saturating_sub(1).min(5)).min(BACKOFF_MAX_MS);
    // ±20% jitter so many clients don't probe in lockstep after an outage.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64)
        .unwrap_or(0);
    let span = base / 5;
    base - span + nanos % (2 * span + 1)
}

fn target_of(g: &GroupRef) -> OutboxTarget {
    match g {
        GroupRef::Network(n) => OutboxTarget::Network((*n).into()),
        GroupRef::Channel(n, c) => OutboxTarget::ChannelGroup((*n).into(), B64(c.0.to_vec())),
        GroupRef::Query(n, p) => OutboxTarget::Query((*n).into(), *p),
        GroupRef::Devices(n) => OutboxTarget::Devices((*n).into()),
    }
}

fn gref_of(t: &OutboxTarget) -> GroupRef {
    match t {
        OutboxTarget::Network(n) => GroupRef::Network((*n).into()),
        // Layout 0, not migrated (the channel was gone): matches no channel.
        OutboxTarget::Channel(n, _) => GroupRef::Channel((*n).into(), ChannelId([0; 16])),
        OutboxTarget::ChannelGroup(n, g) => GroupRef::Channel(
            (*n).into(),
            ChannelId::from_slice(&g.0).unwrap_or(ChannelId([0; 16])),
        ),
        OutboxTarget::Query(n, p) => GroupRef::Query((*n).into(), *p),
        OutboxTarget::Devices(n) => GroupRef::Devices((*n).into()),
    }
}

fn preview(body: &AppBody) -> String {
    let short = |s: &str| {
        let mut t: String = s.chars().take(60).collect();
        if s.chars().count() > 60 {
            t.push('…');
        }
        t
    };
    match body {
        AppBody::Privmsg { text, .. } => short(text),
        AppBody::Action { text, .. } => format!("/me {}", short(text)),
        AppBody::Edit { text, .. } => format!("edit: {}", short(text)),
        AppBody::Reaction { emoji, remove: false, .. } => format!("react {emoji}"),
        AppBody::Reaction { emoji, remove: true, .. } => format!("unreact {emoji}"),
        AppBody::Topic { topic } => format!("topic: {}", short(topic)),
        AppBody::File(f) => format!("file: {}", short(&f.name)),
        AppBody::ChannelAnnounce(a) => format!("directory update for {}", a.name),
        _ => "message".into(),
    }
}

impl Engine {
    // ===================================================================================
    // connectivity
    // ===================================================================================

    pub(crate) fn conn_state(&self, url: &str) -> ConnState {
        self.conn.get(url).cloned().unwrap_or_else(ConnState::assumed_up)
    }

    pub(crate) fn is_offline(&self, url: &str) -> bool {
        !self.conn_state(url).online
    }

    fn net_url(&self, net: NetworkId) -> Option<String> {
        self.net(net).ok().map(|n| n.server_url.clone())
    }

    fn queued_for(&self, url: &str) -> usize {
        self.state
            .outbox
            .iter()
            .filter(|e| self.net_url(gref_of(&e.target).net()).as_deref() == Some(url))
            .count()
    }

    /// Emit [`Event::Connectivity`] if (online, queued) changed since the last one, and
    /// the legacy [`Event::ServerStatus`] when reachability flipped.
    pub(crate) fn emit_conn(&mut self, url: &str) {
        let queued = self.queued_for(url);
        let mut st = self.conn_state(url);
        let now = (st.online, queued);
        let prev = st.last_emit;
        if prev == Some(now) || (prev.is_none() && st.online && queued == 0) {
            // Nothing new (a server that has always been up needs no announcement).
            st.last_emit.get_or_insert(now);
            self.conn.insert(url.to_string(), st);
            return;
        }
        st.last_emit = Some(now);
        let (online, since_ms, last_ok_ms) = (st.online, st.since_ms, st.last_ok_ms);
        self.conn.insert(url.to_string(), st);
        if prev.map(|p| p.0) != Some(online) && !(prev.is_none() && online) {
            self.emit(Event::ServerStatus {
                url: url.to_string(),
                reachable: online,
                last_ok_ms,
            });
        }
        self.emit(Event::Connectivity {
            server_url: url.to_string(),
            online,
            since_ms,
            queued,
        });
    }

    pub(crate) fn mark_online(&mut self, url: &str) {
        let now = now_ms();
        let mut st = self.conn_state(url);
        if !st.online {
            st.online = true;
            st.since_ms = now;
        }
        st.fail_streak = 0;
        st.next_probe_ms = 0;
        st.last_ok_ms = Some(now);
        st.incompatible = None;
        self.conn.insert(url.to_string(), st);
        self.emit_conn(url);
    }

    pub(crate) fn mark_offline(&mut self, url: &str) {
        let now = now_ms();
        let mut st = self.conn_state(url);
        if st.online {
            st.online = false;
            st.since_ms = now;
            st.fail_streak = 0;
        }
        st.fail_streak += 1;
        st.next_probe_ms = now + backoff_ms(st.fail_streak);
        self.conn.insert(url.to_string(), st);
        self.emit_conn(url);
    }

    /// Fail fast for commands that need a live round trip.
    pub(crate) fn require_online(&self, url: &str, what: &str) -> Result<()> {
        if self.is_offline(url) {
            return Err(ClientError::Offline(format!(
                "{} is offline; {what} needs the server, try again when it's back",
                host_of(url)
            )));
        }
        Ok(())
    }

    pub(crate) fn require_online_net(&self, net: NetworkId, what: &str) -> Result<()> {
        match self.net_url(net) {
            Some(url) => self.require_online(&url, what),
            None => Ok(()),
        }
    }

    /// Map a network failure from a command to a friendly [`ClientError::Offline`] and mark
    /// the server it was talking to offline (the poller then probes it on a backoff).
    pub(crate) fn offline_map<T>(&mut self, r: Result<T>) -> Result<T> {
        match r {
            Err(e) if is_unavailable_err(&e) => {
                let url = self.last_url.clone();
                if let Some(u) = &url {
                    self.mark_offline(u);
                }
                Err(ClientError::Offline(match url {
                    Some(u) => format!(
                        "{} is unreachable; try again when it's back (messages you send are queued)",
                        host_of(&u)
                    ),
                    None => "the server is unreachable; try again when it's back".into(),
                }))
            }
            other => other,
        }
    }

    /// Offline servers whose next probe is due, plus online servers whose `/v2/info` is
    /// older than [`INFO_REFRESH_MS`] (so a server updated behind the client's back is
    /// noticed within the hour).
    pub(crate) fn probe_plan(&mut self) -> Vec<(String, Arc<dyn Transport>)> {
        let now = now_ms();
        let mut due: Vec<String> = self
            .conn
            .iter()
            .filter(|(_, s)| !s.online && s.next_probe_ms <= now)
            .map(|(u, _)| u.clone())
            .collect();
        for s in &self.state.servers {
            if s.info_ms + INFO_REFRESH_MS <= now && !self.is_offline(&s.url) && !due.contains(&s.url) {
                due.push(s.url.clone());
            }
        }
        due.into_iter()
            .filter_map(|u| self.transport_for(&u).ok().map(|t| (u, t)))
            .collect()
    }

    pub(crate) fn apply_probes(&mut self, results: Vec<(String, std::result::Result<ServerInfo, TransportError>)>) {
        for (url, r) in results {
            self.touch_info(&url);
            match r {
                Ok(info) => {
                    self.record_info(&url, &info);
                    self.mark_online(&url);
                }
                Err(e) if is_unavailable(&e) => self.mark_offline(&url),
                // Reachable but unusable: the server's API differs from this client's (one
                // of them needs updating). Keep it offline, so messages stay queued, and say
                // why once rather than on every probe.
                Err(TransportError::Protocol(m)) => {
                    let mut st = self.conn_state(&url);
                    if st.incompatible.as_deref() != Some(m.as_str()) {
                        st.incompatible = Some(m.clone());
                        self.conn.insert(url.clone(), st);
                        self.emit(Event::Error {
                            buffer: None,
                            text: format!("{}: {m}", host_of(&url)),
                        });
                    }
                    self.mark_offline(&url);
                }
                // Any other HTTP answer means the server is reachable again.
                _ => self.mark_online(&url),
            }
        }
    }

    /// Update reachability from a pass's prefetch results: (url → any ok, any unavailable).
    pub(crate) fn apply_reachability(&mut self, seen: HashMap<String, (bool, bool)>) {
        for (url, (any_ok, any_down)) in seen {
            if any_ok {
                self.mark_online(&url);
            } else if any_down {
                self.mark_offline(&url);
            }
        }
    }

    pub fn connectivity(&self) -> Vec<ServerConnectivity> {
        self.state
            .servers
            .iter()
            .map(|s| {
                let st = self.conn_state(&s.url);
                ServerConnectivity {
                    url: s.url.clone(),
                    online: st.online,
                    since_ms: st.since_ms,
                    last_ok_ms: st.last_ok_ms,
                    queued: self.queued_for(&s.url),
                    next_retry_ms: (!st.online).then_some(st.next_probe_ms),
                }
            })
            .collect()
    }

    pub fn retry_now(&mut self) {
        for st in self.conn.values_mut() {
            if !st.online {
                st.next_probe_ms = 0;
            }
        }
    }

    // ===================================================================================
    // outbox
    // ===================================================================================

    /// Encrypt and append an already-built app message to its group's current epoch
    /// mailbox (syncing the group first).
    pub(crate) async fn send_msg(&mut self, g: &GroupRef, msg: &AppMessage) -> Result<MsgId> {
        self.append_msg(g, msg, true).await
    }

    /// [`Engine::send_msg`]; `track: false` for an ephemeral body (a bot's activity, SPEC
    /// §8.13): no delivery tracking and no wakes.
    pub(crate) async fn append_msg(&mut self, g: &GroupRef, msg: &AppMessage, track: bool) -> Result<MsgId> {
        self.sync_group(g).await?;
        let net = g.net();
        let t = self.transport_for_net(net)?;
        let signer = self.signer(net)?;
        let me = self.my_member(net)?;
        let rec = self.grec(g)?.clone();
        let mut group = self.load_group(&rec.group_id.0)?;
        let (bytes, id) = msg.encode_with_id(&rec.group_id.0, &me);
        let out = group
            .create_message(&self.provider, &signer, &bytes)
            .map_err(mls)?;
        let sealed = seal::seal(&rec.cur.seal, &rec.cur.mailbox, &Payload::Mls(to_bytes(&out)?))?;
        match t.append_epoch(&rec.cur, sealed).await? {
            AppendOutcome::Appended { seq, .. } => {
                self.grec_mut(g)?.cur.my_seqs.insert(seq);
                self.dirty = true;
                if track {
                    let roster = self.keep_roster(member_ids(&group));
                    self.note_sent(g, id, roster);
                    self.fan_out_wakes(g, &msg.body);
                }
                Ok(id)
            }
            AppendOutcome::CommitConflict { .. } => {
                Err(ClientError::Mls("server rejected app message as commit".into()))
            }
        }
    }

    /// Send `body` to `g` now, or queue it if its server is offline (or something is
    /// already queued for that group, to keep order). Returns (id, message, queued).
    /// Errors other than "server unavailable" are returned as-is and nothing is queued.
    pub(crate) async fn post_app(
        &mut self,
        g: &GroupRef,
        body: AppBody,
    ) -> Result<(MsgId, AppMessage, bool)> {
        let net = g.net();
        let url = self.net(net)?.server_url.clone();
        let me = self.my_member(net)?;
        let gid = self.grec(g)?.group_id.0.clone();
        let msg = AppMessage::new(body);
        let (_, id) = msg.encode_with_id(&gid, &me);
        let target = target_of(g);
        let behind = self.state.outbox.iter().any(|e| e.target == target);
        if !behind && !self.is_offline(&url) {
            match self.send_msg(g, &msg).await {
                Ok(_) => return Ok((id, msg, false)),
                Err(e) if is_unavailable_err(&e) => self.mark_offline(&url),
                Err(e) => return Err(e),
            }
        }
        self.state.outbox.push(OutboxEntry {
            id,
            target,
            msg: msg.clone(),
            created_ms: now_ms(),
            attempts: 0,
            last_error: None,
        });
        self.dirty = true;
        self.emit_conn(&url);
        Ok((id, msg, true))
    }

    /// Set the delivery state of my line `id` in `g`'s buffer; emits `LineUpdated`.
    /// Returns false if there is no such line (edits, reactions, topics).
    fn set_line_state(&mut self, g: &GroupRef, id: MsgId, state: StoredState) -> bool {
        let b = g.buffer();
        self.ensure_hist(&b);
        let Some(h) = self.hist.get_mut(&b) else { return false };
        let Some(l) = h.lines.iter_mut().rev().find(|l| l.id == Some(id) && l.mine) else {
            return false;
        };
        if l.state == state {
            return true;
        }
        l.state = state;
        h.dirty = true;
        if let Some(cl) = self.render_id(&b, &id) {
            self.emit(Event::LineUpdated(cl));
        }
        true
    }

    fn give_up(&mut self, e: &OutboxEntry, reason: String) {
        let g = gref_of(&e.target);
        let mut kept = e.clone();
        kept.last_error = Some(reason.clone());
        self.state.failed.push(kept);
        if self.state.failed.len() > MAX_FAILED {
            let drop = self.state.failed.len() - MAX_FAILED;
            self.state.failed.drain(..drop);
        }
        if !self.set_line_state(&g, e.id, StoredState::Failed(reason.clone())) {
            let what = preview(&e.msg.body);
            self.emit(Event::Error {
                buffer: Some(g.buffer()),
                text: format!("couldn't deliver {what}: {reason}"),
            });
        }
    }

    /// Send queued messages for servers that are online, in order. Stops at the first
    /// "unavailable" failure per server; permanent failures mark the line Failed.
    pub(crate) async fn flush_outbox(&mut self) {
        if self.state.outbox.is_empty() {
            return;
        }
        let entries = std::mem::take(&mut self.state.outbox);
        let mut keep = Vec::new();
        let mut blocked: HashSet<String> = HashSet::new();
        let mut touched: HashSet<String> = HashSet::new();
        for mut e in entries {
            let g = gref_of(&e.target);
            let Some(url) = self.net_url(g.net()) else {
                self.give_up(&e, "you're no longer on that network".into());
                continue;
            };
            if blocked.contains(&url) || self.is_offline(&url) {
                keep.push(e);
                continue;
            }
            touched.insert(url.clone());
            if self.grec(&g).is_err() {
                self.give_up(&e, "that channel or query is gone".into());
                continue;
            }
            match self.send_msg(&g, &e.msg).await {
                Ok(_) => {
                    self.set_line_state(&g, e.id, StoredState::Sent);
                }
                Err(err) if is_unavailable_err(&err) => {
                    e.attempts += 1;
                    e.last_error = Some(format!("{} is unreachable", host_of(&url)));
                    keep.push(e);
                    blocked.insert(url.clone());
                    self.mark_offline(&url);
                }
                Err(err) => self.give_up(&e, err.to_string()),
            }
        }
        // Anything queued while we were sending (not possible today: &mut self) stays last.
        keep.append(&mut self.state.outbox);
        self.state.outbox = keep;
        self.dirty = true;
        for url in touched {
            self.emit_conn(&url);
        }
    }

    pub fn outbox(&self) -> Vec<PendingInfo> {
        self.state
            .outbox
            .iter()
            .map(|e| PendingInfo {
                id: e.id,
                buffer: gref_of(&e.target).buffer(),
                preview: preview(&e.msg.body),
                created_ms: e.created_ms,
                attempts: e.attempts,
                last_error: e.last_error.clone(),
            })
            .collect()
    }

    pub fn discard_pending(&mut self, id: MsgId) -> Result<()> {
        let e = if let Some(pos) = self.state.outbox.iter().position(|e| e.id == id) {
            self.state.outbox.remove(pos)
        } else if let Some(pos) = self.state.failed.iter().position(|e| e.id == id) {
            self.state.failed.remove(pos)
        } else {
            return Err(ClientError::NoSuchMsgId(id.to_hex()[..6].to_string()));
        };
        self.dirty = true;
        let g = gref_of(&e.target);
        self.remove_line(&g, e.id);
        if let Some(url) = self.net_url(g.net()) {
            self.emit_conn(&url);
        }
        Ok(())
    }

    /// Hide my line `id` for good (stored as Discarded so `seq` positions stay stable);
    /// emits `LineRemoved`, and `LineUpdated` for its thread ancestors (reply counts).
    fn remove_line(&mut self, g: &GroupRef, id: MsgId) {
        let b = g.buffer();
        self.ensure_hist(&b);
        let Some(h) = self.hist.get_mut(&b) else { return };
        let Some(l) = h.lines.iter_mut().rev().find(|l| l.id == Some(id) && l.mine) else {
            return;
        };
        let parent = l.reply_to;
        l.state = StoredState::Discarded;
        h.dirty = true;
        self.emit(Event::LineRemoved { buffer: b.clone(), id });
        let mut cur = parent;
        let mut depth = 0;
        while let Some(p) = cur {
            depth += 1;
            if depth > 64 {
                break;
            }
            match self.render_id(&b, &p) {
                Some(cl) => {
                    cur = cl.reply_to;
                    self.emit(Event::LineUpdated(cl));
                }
                None => break,
            }
        }
    }

    pub async fn retry_pending(&mut self, id: MsgId) -> Result<()> {
        let Some(pos) = self.state.failed.iter().position(|e| e.id == id) else {
            return Err(ClientError::NoSuchMsgId(id.to_hex()[..6].to_string()));
        };
        let mut e = self.state.failed.remove(pos);
        e.attempts = 0;
        e.last_error = None;
        let g = gref_of(&e.target);
        self.state.outbox.push(e);
        self.dirty = true;
        self.set_line_state(&g, id, StoredState::Pending);
        if let Some(url) = self.net_url(g.net()) {
            self.emit_conn(&url);
            if !self.is_offline(&url) {
                self.flush_outbox().await;
            }
        }
        Ok(())
    }
}
