//! What my devices tell each other through the devices group (SPEC §8.10): read positions,
//! thread marks, and history for a newly linked device. A child module of `engine`.
//!
//! Read positions are local history indices, which differ between devices (each one keeps
//! its own history). So a position travels as "read up to message X" (with X's timestamp
//! for a device that doesn't have X), and the newest one wins.

use rainshadow_proto::app::{HistoryBundle, HistoryLine, HookHistoryLine, ReadMark, SyncBuffer, ThreadSync};
use rainshadow_proto::files as pf;
use rainshadow_proto::hook;

use super::hooks::HOOK_NICK_PREFIX;
use super::*;
use crate::engine::local::ThreadMark;
use crate::store::buffer_key;

/// A newly linked device asks for this much history (SPEC §8.10).
pub(crate) const HISTORY_DEFAULT_MS: u64 = 7 * 24 * 3600 * 1000;
/// Most history one request may ask for (`/device history`).
pub(crate) const HISTORY_MAX_DAYS: u64 = 3650;
/// Give up answering a request after this many failed uploads. An unreachable server
/// doesn't count: that waits for it to come back.
const HISTORY_ANSWER_TRIES: u32 = 3;
/// A device I admitted that hasn't asked for history after this long is no longer waited
/// for (its request, if it ever comes, is still answered).
const HISTORY_EXPECTED_MS: u64 = 10 * 60 * 1000;
/// Finished transfers kept for [`Engine::history_transfers`].
const HISTORY_KEEP: usize = 64;

/// A history request from one of my other devices, to answer at the end of the pass.
pub(crate) struct HistoryAsk {
    pub net: NetworkId,
    pub id: [u8; 16],
    pub since: u64,
    /// The asker's signature key on `net`.
    pub asker: Vec<u8>,
    /// Failed uploads so far (server unreachable not counted).
    pub attempts: u32,
}

/// A history bundle my other device posted for one of my requests, to fetch.
pub(crate) struct HistoryGet {
    pub net: NetworkId,
    pub request: [u8; 16],
    pub secret: Secret32,
    pub size: u64,
    pub sha256: [u8; 32],
}

impl Engine {
    fn sync_buffer(b: &BufferId) -> Option<(NetworkId, SyncBuffer)> {
        Some(match b {
            BufferId::Status => return None,
            BufferId::Network(n) => (*n, SyncBuffer::Network),
            BufferId::Channel { network, id } => (*network, SyncBuffer::Channel(id.0.to_vec())),
            BufferId::Query { network, peer } => (*network, SyncBuffer::Query(*peer)),
        })
    }

    fn buffer_of(net: NetworkId, s: &SyncBuffer) -> Option<BufferId> {
        Some(match s {
            SyncBuffer::Network => BufferId::Network(net),
            SyncBuffer::Channel(gid) => BufferId::Channel {
                network: net,
                id: ChannelId::from_slice(gid)?,
            },
            SyncBuffer::Query(p) => BufferId::Query { network: net, peer: *p },
        })
    }

    fn has_devices(&self, net: NetworkId) -> bool {
        self.net(net).is_ok_and(|n| n.devices.is_some())
    }

    /// The last line with an ID before history position `seq`: (its ID, its time).
    fn anchor(&self, b: &BufferId, seq: u64) -> (Option<MsgId>, u64) {
        let Some(h) = self.hist.get(b) else { return (None, 0) };
        let end = (seq as usize).min(h.lines.len());
        h.lines[..end]
            .iter()
            .rev()
            .find(|l| l.id.is_some())
            .map(|l| (l.id, l.ts_ms))
            .unwrap_or((None, 0))
    }

    /// The history position just after `upto` (or after the last line at or before `ts`).
    fn position_after(&self, b: &BufferId, upto: Option<MsgId>, ts: u64) -> u64 {
        let Some(h) = self.hist.get(b) else { return 0 };
        if let Some(id) = upto
            && let Some(i) = h.lines.iter().position(|l| l.id == Some(id))
        {
            return i as u64 + 1;
        }
        if upto.is_none() && ts == 0 {
            return 0;
        }
        h.lines.iter().position(|l| l.ts_ms > ts).unwrap_or(h.lines.len()) as u64
    }

    // ===================================================================================
    // read positions and thread marks
    // ===================================================================================

    /// My read position in `b` changed here: tell my other devices (next poll pass).
    pub(super) fn queue_read_sync(&mut self, b: &BufferId) {
        let Some((net, sb)) = Self::sync_buffer(b) else { return };
        if !self.has_devices(net) {
            return;
        }
        let r = self.local.read.get(&buffer_key(b)).copied().unwrap_or_default();
        let (upto, upto_ts) = self.anchor(b, r.seq);
        self.read_out.insert(
            b.clone(),
            ReadMark { buffer: sb, upto, upto_ts, at_ms: r.at_ms.max(now_ms()) },
        );
    }

    /// My mark for a thread changed here: tell my other devices.
    pub(super) fn queue_thread_sync(&mut self, b: &BufferId, root: MsgId) {
        let Some((net, sb)) = Self::sync_buffer(b) else { return };
        if !self.has_devices(net) {
            return;
        }
        let Some(m) = self.local.threads.get(&buffer_key(b)).and_then(|v| v.iter().find(|m| m.root == root)).cloned()
        else {
            return;
        };
        let (seen_upto, seen_ts) = self.anchor(b, m.seen);
        self.thread_out.insert(
            (b.clone(), root),
            ThreadSync {
                buffer: sb,
                root,
                seen_upto,
                seen_ts,
                following: m.following,
                muted: m.muted,
                at_ms: now_ms(),
            },
        );
    }

    pub(super) fn apply_read_mark(&mut self, net: NetworkId, m: ReadMark) {
        let Some(b) = Self::buffer_of(net, &m.buffer) else { return };
        self.ensure_hist(&b);
        let k = buffer_key(&b);
        let r = self.local.read.get(&k).copied().unwrap_or_default();
        if m.at_ms <= r.at_ms {
            return;
        }
        let seq = self.position_after(&b, m.upto, m.upto_ts);
        let r = self.local.read.entry(k).or_default();
        if seq != r.seq {
            r.prev_seq = r.seq;
            r.prev_at_ms = r.at_ms;
            r.seq = seq;
        }
        r.at_ms = m.at_ms;
        self.local_dirty = true;
        // Don't send it back: this came from there.
        self.read_out.remove(&b);
        self.recount_and_report(&b);
        if let Some(info) = self.buffer_info(&b) {
            self.emit(Event::BufferUpdated(info));
        }
    }

    pub(super) fn apply_thread_mark(&mut self, net: NetworkId, m: ThreadSync) {
        let Some(b) = Self::buffer_of(net, &m.buffer) else { return };
        self.ensure_hist(&b);
        let seen = self.position_after(&b, m.seen_upto, m.seen_ts);
        let marks = self.local.threads.entry(buffer_key(&b)).or_default();
        match marks.iter_mut().find(|x| x.root == m.root) {
            Some(x) => {
                x.seen = x.seen.max(seen);
                x.following = m.following;
                x.muted = m.muted;
            }
            None => marks.push(ThreadMark { root: m.root, seen, following: m.following, muted: m.muted }),
        }
        self.local_dirty = true;
        self.thread_out.remove(&(b.clone(), m.root));
        self.recount_and_report(&b);
        if let Ok(s) = self.thread_summary(&b, m.root) {
            self.emit(Event::ThreadUpdated(s));
        }
    }

    /// End of a poll pass: send queued marks, answer history requests, fetch bundles.
    pub(super) async fn device_sync_upkeep(&mut self) {
        let reads: Vec<(BufferId, ReadMark)> = self.read_out.drain().collect();
        for (b, m) in reads {
            let Some(net) = b.network() else { continue };
            if let Err(e) = self.send_devices(net, AppBody::ReadMark(m)).await {
                self.report(Some(BufferId::Network(net)), &e);
            }
        }
        let threads: Vec<((BufferId, MsgId), ThreadSync)> = self.thread_out.drain().collect();
        for ((b, _), m) in threads {
            let Some(net) = b.network() else { continue };
            if let Err(e) = self.send_devices(net, AppBody::ThreadMark(m)).await {
                self.report(Some(BufferId::Network(net)), &e);
            }
        }
        for net in std::mem::take(&mut self.names_owed) {
            self.send_device_name(net).await;
            self.send_device_id(net).await;
        }
        self.prune_history_transfers();
        for mut ask in std::mem::take(&mut self.history_asks) {
            let net = ask.net;
            self.set_history_transfer(net, &ask.asker, HistoryTransferState::Uploading, None);
            match self.answer_history(net, ask.id, ask.since).await {
                Ok(()) => {
                    self.set_history_transfer(net, &ask.asker, HistoryTransferState::Done, None);
                    let name = self.device_name_of(net, &ask.asker);
                    self.notice(&BufferId::Network(net), "--", format!("sent {name} the history it asked for"));
                }
                Err(e) => {
                    // A server that's down isn't a failed attempt: the ask waits for it.
                    if !outbox::is_unavailable_err(&e) && !matches!(e, ClientError::Offline(_)) {
                        ask.attempts += 1;
                    }
                    let text = e.to_string();
                    if ask.attempts < HISTORY_ANSWER_TRIES {
                        self.set_history_transfer(net, &ask.asker, HistoryTransferState::Pending, Some(text));
                        self.history_asks.push(ask);
                    } else {
                        self.set_history_transfer(net, &ask.asker, HistoryTransferState::Failed, Some(text));
                        let name = self.device_name_of(net, &ask.asker);
                        self.notice(
                            &BufferId::Network(net),
                            "--",
                            format!("couldn't send {name} the history it asked for ({e}); it can ask again with /device history"),
                        );
                    }
                    self.report(Some(BufferId::Network(net)), &e);
                }
            }
        }
        for g in std::mem::take(&mut self.history_gets) {
            if let Err(e) = self.fetch_history(g.net, g.request, g.secret, g.size, g.sha256).await {
                self.report(Some(BufferId::Network(g.net)), &e);
            }
        }
        let nets: Vec<NetworkId> = self.state.networks.iter().map(|n| n.id.into()).collect();
        for net in nets {
            self.maybe_request_history(net).await;
        }
        self.account_upkeep().await;
    }

    // ===================================================================================
    // history owed to my other devices: what the UI shows (SPEC §8.10)
    // ===================================================================================

    /// I admitted one of my devices onto `net` (a device link, or an offer it answered):
    /// once it's in my devices group it asks for its first week. Owed until then.
    pub(super) fn expect_history(&mut self, net: NetworkId, key: &[u8]) {
        let fp = kdf::fingerprint(key);
        if self.history_out.iter().any(|t| t.network == net && t.fingerprint == fp && t.state.is_open()) {
            return;
        }
        self.set_history_transfer(net, key, HistoryTransferState::Expected, None);
    }

    /// Record where `key`'s history from this device stands on `net`, and tell the UI.
    pub(super) fn set_history_transfer(
        &mut self,
        net: NetworkId,
        key: &[u8],
        state: HistoryTransferState,
        error: Option<String>,
    ) {
        let t = HistoryTransfer {
            network: net,
            device: self.device_name_of(net, key),
            fingerprint: kdf::fingerprint(key),
            state,
            error,
            at_ms: now_ms(),
        };
        match self.history_out.iter_mut().find(|x| x.network == net && x.fingerprint == t.fingerprint) {
            Some(x) => *x = t.clone(),
            None => self.history_out.push(t.clone()),
        }
        if self.history_out.len() > HISTORY_KEEP
            && let Some(i) = self.history_out.iter().position(|x| !x.state.is_open())
        {
            self.history_out.remove(i);
        }
        self.emit(Event::HistoryTransfer(t));
    }

    /// Where each of my devices stands with history from this one (this run).
    pub fn history_transfers(&self) -> Vec<HistoryTransfer> {
        self.history_out.clone()
    }

    /// Stop waiting on devices that are no longer mine on that network, and on ones that
    /// never asked. Each becomes `Failed` with the reason, so a UI waiting on it moves on.
    fn prune_history_transfers(&mut self) {
        let now = now_ms();
        let mut gone: Vec<(usize, &'static str)> = Vec::new();
        for (i, t) in self.history_out.iter().enumerate() {
            if !t.state.is_open() {
                continue;
            }
            let mine = self.my_device_keys(t.network).iter().any(|k| kdf::fingerprint(k) == t.fingerprint);
            if !mine {
                gone.push((i, "it is no longer one of your devices there"));
            } else if t.state == HistoryTransferState::Expected && now.saturating_sub(t.at_ms) > HISTORY_EXPECTED_MS {
                gone.push((i, "it didn't ask for history; it can with /device history"));
            }
        }
        for (i, why) in gone {
            let t = &mut self.history_out[i];
            t.state = HistoryTransferState::Failed;
            t.error = Some(why.to_string());
            t.at_ms = now;
            let t = t.clone();
            self.emit(Event::HistoryTransfer(t));
        }
    }

    // ===================================================================================
    // history for a new device (SPEC §8.10)
    // ===================================================================================

    /// A linked device asks for its first week once it's in my devices group with another
    /// device to answer.
    pub(super) async fn maybe_request_history(&mut self, net: NetworkId) {
        let Ok(n) = self.net(net) else { return };
        let Some(since) = n.history_wanted else { return };
        if n.devices.is_none() {
            return;
        }
        let from = n.linked_by;
        match self.send_history_request(net, since, from).await {
            Ok(true) => {
                if let Ok(n) = self.net_mut(net) {
                    n.history_wanted = None;
                    self.dirty = true;
                }
            }
            Ok(false) => {}
            Err(e) => self.report(Some(BufferId::Network(net)), &e),
        }
    }

    /// My other device brought this one into a group it was already in: whatever was said
    /// there before that was sealed to epochs this device never had. Ask my devices for
    /// the recent history (coalesced with any ask still pending; import skips lines I have).
    pub(super) fn want_history_after_sibling_add(&mut self, net: NetworkId) {
        let since = now_ms().saturating_sub(HISTORY_DEFAULT_MS);
        if let Ok(n) = self.net_mut(net) {
            n.history_wanted = Some(n.history_wanted.map_or(since, |w| w.min(since)));
            self.dirty = true;
        }
    }

    /// Returns false if no other device is in the devices group yet.
    async fn send_history_request(&mut self, net: NetworkId, since_ms: u64, from: Option<Fingerprint>) -> Result<bool> {
        let g = GroupRef::Devices(net);
        let Ok(grp) = self.load_gref(&g) else { return Ok(false) };
        let me = self.net(net)?.sig_pub.0.clone();
        let others: Vec<Fingerprint> = grp
            .members()
            .filter(|m| m.signature_key != me)
            .map(|m| kdf::fingerprint(&m.signature_key))
            .collect();
        if others.is_empty() {
            return Ok(false);
        }
        // One device answers: the one asked for if it's here, else the first.
        let from = from.filter(|f| others.contains(f)).or_else(|| others.first().copied());
        let mut id = [0u8; 16];
        id.copy_from_slice(&MemberId::random().0);
        self.send_app(&g, AppBody::HistoryRequest { id, since_ms, from }).await?;
        let n = self.net_mut(net)?;
        n.history_requests.push(id);
        self.dirty = true;
        Ok(true)
    }

    /// `/device history <days>`: ask one of my other devices for more history.
    pub async fn request_history(&mut self, net: NetworkId, days: u64) -> Result<()> {
        if days == 0 || days > HISTORY_MAX_DAYS {
            return Err(ClientError::Invalid(format!("days must be 1 to {HISTORY_MAX_DAYS}")));
        }
        self.require_online_net(net, "/device history")?;
        let since = now_ms().saturating_sub(days * 24 * 3600 * 1000);
        let from = self.net(net)?.linked_by;
        if !self.send_history_request(net, since, from).await? {
            return Err(ClientError::Invalid(
                "none of your other devices is on this network yet (link one with /device link)".into(),
            ));
        }
        self.notice(
            &BufferId::Network(net),
            "--",
            format!("asked your other device for the last {days} days of history"),
        );
        Ok(())
    }

    /// Build the bundle a sibling asked for: chat lines since `since`, in every buffer of
    /// this network I'm in, without notices (those are this device's own).
    fn history_since(&mut self, net: NetworkId, since: u64) -> Result<HistoryBundle> {
        let n = self.net(net)?;
        let mut bufs = vec![BufferId::Network(net)];
        bufs.extend(n.channels.iter().map(|c| BufferId::Channel { network: net, id: cid(c) }));
        bufs.extend(n.queries.iter().map(|q| BufferId::Query { network: net, peer: q.peer }));
        let mut out = HistoryBundle::default();
        for b in bufs {
            self.ensure_hist(&b);
            let Some((_, sb)) = Self::sync_buffer(&b) else { continue };
            let lines: Vec<HistoryLine> = self.hist[&b]
                .lines
                .iter()
                .filter(|l| l.ts_ms >= since && l.kind != Kind::Notice && l.state == StoredState::Sent)
                .filter_map(|l| {
                    Some(HistoryLine {
                        id: l.id?,
                        from: l.from?,
                        ts_ms: l.ts_ms,
                        action: l.kind == Kind::Action,
                        text: l.text.clone(),
                        reply_to: l.reply_to,
                        edited: l.edited,
                        reactions: l.reactions.clone(),
                        file: l.file.clone(),
                    })
                })
                .collect();
            // Webhook entries (SPEC §8.12) have no member sender: the hook's name is theirs.
            let hooks: Vec<HookHistoryLine> = self.hist[&b]
                .lines
                .iter()
                .filter(|l| l.ts_ms >= since && l.kind == Kind::Privmsg && l.state == StoredState::Sent && l.from.is_none())
                .filter_map(|l| {
                    let hook = l.nick.strip_prefix(HOOK_NICK_PREFIX).filter(|h| hook::name_ok(h))?;
                    Some(HookHistoryLine { id: l.id?, hook: hook.to_string(), ts_ms: l.ts_ms, text: l.text.clone() })
                })
                .collect();
            if !lines.is_empty() {
                out.buffers.push((sb.clone(), lines));
            }
            if !hooks.is_empty() {
                out.hooks.push((sb, hooks));
            }
        }
        // Too big for one transfer: drop the oldest lines until it fits.
        while out.encode().len() as u64 > pf::MAX_FILE_SIZE {
            for (_, lines) in out.buffers.iter_mut() {
                let cut = lines.len().div_ceil(10);
                lines.drain(..cut);
            }
            for (_, lines) in out.hooks.iter_mut() {
                let cut = lines.len().div_ceil(10);
                lines.drain(..cut);
            }
            out.buffers.retain(|(_, l)| !l.is_empty());
            out.hooks.retain(|(_, l)| !l.is_empty());
        }
        Ok(out)
    }

    /// Upload the bundle like a shared file's chunks and tell the devices group where it is.
    async fn answer_history(&mut self, net: NetworkId, request: [u8; 16], since: u64) -> Result<()> {
        let bundle = self.history_since(net, since)?;
        let bytes = bundle.encode();
        let secret = Secret32::random();
        let t = self.transport_for_net(net)?;
        for i in 0..pf::chunk_count(bytes.len() as u64) {
            let start = i as usize * pf::CHUNK_LEN;
            let end = (start + pf::CHUNK_LEN).min(bytes.len());
            let (slot, sealed) = pf::seal_chunk(&secret, i, &bytes[start..end])?;
            t.put_slot(&slot, sealed).await?;
        }
        let body = AppBody::HistoryBundle {
            request,
            secret,
            size: bytes.len() as u64,
            sha256: pf::sha256(&bytes),
        };
        self.send_devices(net, body).await
    }

    async fn fetch_history(
        &mut self,
        net: NetworkId,
        request: [u8; 16],
        secret: Secret32,
        size: u64,
        sha: [u8; 32],
    ) -> Result<()> {
        if size > pf::MAX_FILE_SIZE {
            return Ok(());
        }
        let t = self.transport_for_net(net)?;
        let mut bytes = Vec::with_capacity(size as usize);
        for i in 0..pf::chunk_count(size) {
            let k = pf::chunk_keys(&secret, i);
            let Some(sealed) = t.get_slot(&k.mailbox).await? else {
                return Err(ClientError::Invalid("history from your other device is no longer on the server".into()));
            };
            bytes.extend(pf::open_chunk(&secret, size, i, &sealed)?);
        }
        if bytes.len() as u64 != size || pf::sha256(&bytes) != sha {
            return Err(ClientError::Invalid("history from your other device arrived damaged".into()));
        }
        let bundle = HistoryBundle::decode(&bytes)?;
        if let Ok(n) = self.net_mut(net) {
            n.history_requests.retain(|r| *r != request);
            self.dirty = true;
        }
        let mut per_buffer: Vec<(BufferId, Vec<HistoryLine>, Vec<HookHistoryLine>)> = Vec::new();
        for (sb, lines) in bundle.buffers {
            if let Some(b) = Self::buffer_of(net, &sb) {
                per_buffer.push((b, lines, Vec::new()));
            }
        }
        for (sb, hooks) in bundle.hooks {
            // Only channels have hooks.
            let Some(b @ BufferId::Channel { .. }) = Self::buffer_of(net, &sb) else { continue };
            match per_buffer.iter_mut().find(|(x, _, _)| *x == b) {
                Some((_, _, h)) => h.extend(hooks),
                None => per_buffer.push((b, Vec::new(), hooks)),
            }
        }
        let mut count = 0;
        for (b, lines, hooks) in per_buffer {
            count += self.import_history(net, &b, lines, hooks);
        }
        if count > 0 {
            self.notice(
                &BufferId::Network(net),
                "--",
                format!("{count} earlier messages arrived from your other device"),
            );
        }
        Ok(())
    }

    /// Merge lines into a buffer's history by time, skipping ones I have. Read position
    /// and thread marks keep pointing at the same lines; a buffer that had nothing counts
    /// everything that arrived as read (it was read on the other device, or will be marked
    /// so by its next read mark).
    fn import_history(
        &mut self,
        net: NetworkId,
        b: &BufferId,
        lines: Vec<HistoryLine>,
        hooks: Vec<HookHistoryLine>,
    ) -> usize {
        let me = self.my_member(net).ok();
        self.ensure_hist(b);
        let h = &self.hist[b];
        let have: HashSet<MsgId> = h.lines.iter().filter_map(|l| l.id).collect();
        let mut new: Vec<StoredLine> = lines
            .into_iter()
            .filter(|l| !have.contains(&l.id) && l.text.len() <= names::MAX_TEXT_LEN)
            .filter(|l| l.file.as_ref().is_none_or(|f| f.is_valid()))
            .map(|l| StoredLine {
                id: Some(l.id),
                from: Some(l.from),
                nick: short_hex(&l.from),
                ts_ms: l.ts_ms,
                kind: if l.action { Kind::Action } else { Kind::Privmsg },
                text: l.text,
                reply_to: l.reply_to,
                edited: l.edited,
                reactions: l.reactions,
                mine: Some(l.from) == me,
                state: StoredState::Sent,
                file: l.file,
                change: None,
                sent_ms: None,
            })
            .collect();
        new.extend(
            hooks
                .into_iter()
                .filter(|l| !have.contains(&l.id) && l.text.len() <= names::MAX_TEXT_LEN && hook::name_ok(&l.hook))
                .map(|l| StoredLine {
                    id: Some(l.id),
                    from: None,
                    nick: format!("{HOOK_NICK_PREFIX}{}", l.hook),
                    ts_ms: l.ts_ms,
                    kind: Kind::Privmsg,
                    text: l.text,
                    reply_to: None,
                    edited: false,
                    reactions: vec![],
                    mine: false,
                    state: StoredState::Sent,
                    file: None,
                    change: None,
                    sent_ms: None,
                }),
        );
        if new.is_empty() {
            return 0;
        }
        new.sort_by_key(|l| l.ts_ms);
        let count = new.len();
        let old = std::mem::take(&mut self.hist.get_mut(b).expect("loaded").lines);
        let was_empty = old.is_empty();
        // old index → new index
        let mut moved = Vec::with_capacity(old.len());
        let mut merged = Vec::with_capacity(old.len() + new.len());
        let mut incoming = new.into_iter().peekable();
        for l in old {
            while incoming.peek().is_some_and(|n| n.ts_ms < l.ts_ms) {
                merged.push(incoming.next().expect("peeked"));
            }
            moved.push(merged.len() as u64);
            merged.push(l);
        }
        merged.extend(incoming);
        let len = merged.len() as u64;
        let remap = |i: u64| moved.get(i as usize).copied().unwrap_or(len);
        let h = self.hist.get_mut(b).expect("loaded");
        h.lines = merged;
        h.dirty = true;
        let k = buffer_key(b);
        if let Some(r) = self.local.read.get_mut(&k) {
            r.seq = if was_empty { len } else { remap(r.seq) };
            r.prev_seq = remap(r.prev_seq);
        }
        if let Some(marks) = self.local.threads.get_mut(&k) {
            for m in marks.iter_mut() {
                m.seen = remap(m.seen);
            }
        }
        self.local_dirty = true;
        self.recount_and_report(b);
        self.emit(Event::HistoryChanged(b.clone()));
        count
    }
}
