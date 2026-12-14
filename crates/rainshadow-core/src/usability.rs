//! Usability additions for the GUI and TUI (GUI.md §8, C1–C13). A child module of
//! `engine` so it can reach the engine's private state.

use super::*;
use crate::api::{HistoryPage, InviteInfo, PendingJoinInfo};
use crate::store::secret_handle;

/// One mailbox fetch the poller does *without* holding the engine lock (C1).
pub(crate) struct FetchJob {
    pub t: Link,
    pub url: String,
    pub mailbox: MailboxId,
    pub after: u64,
}

/// The result of a [`FetchJob`], handed back to [`Engine::apply_prefetch`].
pub(crate) type FetchResult = (String, MailboxId, u64, std::result::Result<FetchPage, TransportError>);

/// Fetch one server's jobs as batches ([`Transport::fetch_batch`]): the server answers a
/// prefix of each request, so this loops until every job has a page. If a batch fails, the
/// remaining jobs all record that error (the pass reads a network error on any mailbox as
/// the server being unavailable); if a server answers nothing at all, the rest are fetched
/// one by one so a poll never stalls on a quirky server.
pub(crate) async fn fetch_group(url: String, jobs: Vec<FetchJob>) -> Vec<FetchResult> {
    let mut out = Vec::with_capacity(jobs.len());
    let Some(first) = jobs.first() else { return out };
    let t = first.t.t.clone();
    let items: Vec<(MailboxId, u64)> = jobs.iter().map(|j| (j.t.stored(&j.mailbox), j.after)).collect();
    let mut i = 0;
    while i < jobs.len() {
        match t.fetch_batch(&items[i..], FETCH_LIMIT).await {
            Ok(pages) if !pages.is_empty() => {
                for p in pages.into_iter().take(jobs.len() - i) {
                    let j = &jobs[i];
                    out.push((url.clone(), j.mailbox, j.after, Ok(p)));
                    i += 1;
                }
            }
            Ok(_) => {
                for j in &jobs[i..] {
                    let r = j.t.fetch(&j.mailbox, j.after, FETCH_LIMIT).await;
                    out.push((url.clone(), j.mailbox, j.after, r));
                }
                break;
            }
            Err(e) => {
                for j in &jobs[i..] {
                    out.push((url.clone(), j.mailbox, j.after, Err(e.clone())));
                }
                break;
            }
        }
    }
    out
}

/// Word-boundary, case-insensitive match of `nick` in `text` (C3).
pub(crate) fn mentions_nick(text: &str, nick: &str) -> bool {
    let nick = nick.trim().to_lowercase();
    if nick.is_empty() {
        return false;
    }
    let text = text.to_lowercase();
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut from = 0;
    while let Some(i) = text[from..].find(&nick) {
        let start = from + i;
        let end = start + nick.len();
        let before_ok = text[..start].chars().next_back().is_none_or(|c| !word(c));
        let after_ok = text[end..].chars().next().is_none_or(|c| !word(c));
        if before_ok && after_ok {
            return true;
        }
        from = start + text[start..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

impl Engine {
    // ===================================================================================
    // C1: poll without holding the engine lock across network I/O
    // ===================================================================================

    /// Every mailbox the next poll pass will read first, with its cursor. Built under the
    /// lock (cheap); the caller fetches them with the lock released and hands the results
    /// to [`Engine::apply_prefetch`] before running [`Engine::poll_pass`].
    pub(crate) fn fetch_plan(&mut self) -> Vec<FetchJob> {
        self.prefetch_window = (now_ms(), 0);
        let mut jobs = Vec::new();
        let pjs: Vec<(String, MailboxId, u64)> = self
            .state
            .pending_joins
            .iter()
            .map(|p| (p.server_url.clone(), p.cursor.mailbox, p.cursor.cursor))
            .collect();
        for (url, mailbox, after) in pjs {
            if self.is_offline(&url) {
                continue;
            }
            if let Ok(t) = self.raw_link(&url) {
                jobs.push(FetchJob { t, url, mailbox, after });
            }
        }
        let now = now_ms();
        let nets: Vec<NetworkId> = self.state.networks.iter().map(|n| n.id.into()).collect();
        for net in nets {
            if self.net(net).is_ok_and(|r| self.is_offline(&r.server_url)) {
                continue;
            }
            let Ok(t) = self.transport_for_net(net) else { continue };
            let Ok(n) = self.net(net) else { continue };
            let url = n.server_url.clone();
            // Invite mailboxes aren't in the network's scope: read them by raw ID.
            let invites: Vec<(MailboxId, u64)> = n
                .invites
                .iter()
                .filter(|i| !i.used)
                .map(|i| (i.cursor.mailbox, i.cursor.cursor))
                .collect();
            if let Ok(raw) = self.raw_link(&url) {
                for (mailbox, after) in invites {
                    jobs.push(FetchJob { t: raw.clone(), url: url.clone(), mailbox, after });
                }
            }
            let Ok(n) = self.net(net) else { continue };
            let mut cursors: Vec<(MailboxId, u64)> = Vec::new();
            let group = |g: &GroupRec, out: &mut Vec<(MailboxId, u64)>| {
                out.push((g.cur.mailbox, g.cur.cursor));
                if let Some(p) = &g.prev
                    && now <= g.prev_until_ms
                {
                    out.push((p.mailbox, p.cursor));
                }
            };
            // A joiner without the snapshot reads its network log live (prescan).
            if let Some(secret) = n.network_secret.as_ref() {
                group(&n.group, &mut cursors);
                let k = kdf::welcome_keys(secret, &n.my_member);
                cursors.push((k.mailbox, n.welcome_cursor));
                if let Some(prev) = n.prev_secret.as_ref().filter(|_| now <= n.prev_secret_until_ms) {
                    let k = kdf::welcome_keys(prev, &n.my_member);
                    cursors.push((k.mailbox, n.prev_welcome_cursor));
                }
            }
            for c in &n.channels {
                group(&c.group, &mut cursors);
            }
            for q in &n.queries {
                group(&q.group, &mut cursors);
            }
            for (mailbox, after) in cursors {
                jobs.push(FetchJob { t: t.clone(), url: url.clone(), mailbox, after });
            }
        }
        jobs
    }

    /// Stash prefetched pages for the coming poll pass and update server reachability
    /// (C11: emits [`Event::ServerStatus`] when it changes).
    pub(crate) fn apply_prefetch(&mut self, results: Vec<FetchResult>) {
        let now = now_ms();
        self.prefetch_window.1 = now;
        let mut seen: HashMap<String, (bool, bool)> = HashMap::new(); // url -> (any ok, any network error)
        for (url, mailbox, after, r) in results {
            let e = seen.entry(url).or_default();
            match &r {
                Ok(_) => e.0 = true,
                Err(t) if super::outbox::is_unavailable(t) => e.1 = true,
                Err(_) => {}
            }
            self.prefetch.insert((mailbox, after), r);
        }
        let _ = now;
        self.apply_reachability(seen);
    }

    /// A poll-path fetch: use the page the poller prefetched without the lock if there is
    /// one for exactly this (mailbox, cursor); otherwise fetch now. Also returns bounds on
    /// when the page was fetched (ms), for the ordering rule of SPEC §8.5.
    pub(super) async fn fetch_page(
        &mut self,
        t: &Link,
        mailbox: &MailboxId,
        after: u64,
    ) -> Result<(FetchPage, u64, u64)> {
        match self.prefetch.remove(&(*mailbox, after)) {
            Some(r) => Ok((r?, self.prefetch_window.0, self.prefetch_window.1)),
            None => {
                let lo = now_ms();
                let page = t.fetch(mailbox, after, FETCH_LIMIT).await?;
                Ok((page, lo, now_ms()))
            }
        }
    }

    // ===================================================================================
    // C3: mentions
    // ===================================================================================

    pub(super) fn mentions_me(&self, b: &BufferId, l: &StoredLine) -> bool {
        if l.mine || l.kind == Kind::Notice {
            return false;
        }
        match b {
            BufferId::Status => false,
            BufferId::Query { .. } => true,
            // C17: highlight words count as mentions.
            BufferId::Network(net) | BufferId::Channel { network: net, .. } => {
                self.net(*net).is_ok_and(|n| mentions_nick(&l.text, &n.my_nick))
                    || self.highlight_hit(*net, &l.text).is_some()
            }
        }
    }

    // ===================================================================================
    // C6 / C7 / C12: history
    // ===================================================================================

    pub fn history_before(
        &mut self,
        buffer: &BufferId,
        before: Option<u64>,
        limit: usize,
    ) -> Result<HistoryPage> {
        self.ensure_hist(buffer);
        let h = &self.hist[buffer];
        let len = h.lines.len();
        let end = before.map_or(len, |b| (b as usize).min(len));
        let start = end.saturating_sub(limit);
        let counts = Self::reply_counts(&h.lines);
        let mut lines: Vec<ChatLine> = h.lines[start..end]
            .iter()
            .enumerate()
            .filter(|(_, l)| !l.state.is_discarded())
            .map(|(i, l)| self.render(buffer, start + i, l, &counts))
            .collect();
        self.tag_for_you(buffer, &mut lines);
        Ok(HistoryPage {
            lines,
            before: (start > 0).then_some(start as u64),
        })
    }

    pub fn search(
        &mut self,
        query: &str,
        buffer: Option<&BufferId>,
        limit: usize,
    ) -> Result<Vec<ChatLine>> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Err(ClientError::Invalid("search for what?".into()));
        }
        let ids: Vec<BufferId> = match buffer {
            Some(b) => vec![b.clone()],
            None => self.buffers().into_iter().map(|i| i.id).collect(),
        };
        let mut hits = Vec::new();
        for b in ids {
            self.ensure_hist(&b);
            let h = &self.hist[&b];
            let counts = Self::reply_counts(&h.lines);
            let from = hits.len();
            for (i, l) in h.lines.iter().enumerate() {
                if l.kind != Kind::Notice
                    && !l.state.is_discarded()
                    && (l.text.to_lowercase().contains(&q)
                        || l.file.as_ref().is_some_and(|f| f.name.to_lowercase().contains(&q)))
                {
                    hits.push(self.render(&b, i, l, &counts));
                }
            }
            self.tag_for_you(&b, &mut hits[from..]);
        }
        hits.sort_by(|a, b| b.ts_ms.cmp(&a.ts_ms).then(b.seq.cmp(&a.seq)));
        hits.truncate(limit);
        Ok(hits)
    }

    pub fn mark_unread(&mut self, buffer: &BufferId, from: MsgId) -> Result<()> {
        self.ensure_hist(buffer);
        let h = &self.hist[buffer];
        let idx = h
            .lines
            .iter()
            .position(|l| l.id == Some(from))
            .ok_or_else(|| ClientError::NoSuchMsgId(from.to_hex()[..6].to_string()))?;
        // C14: the read position moves back (and persists).
        self.set_read_seq(buffer, idx as u64);
        if let Some(info) = self.buffer_info(buffer) {
            self.emit(Event::BufferUpdated(info));
        }
        Ok(())
    }

    // ===================================================================================
    // C4: leave a network
    // ===================================================================================

    /// Best effort: propose my own removal from a group (the remaining members commit it,
    /// SPEC §8.4a). No-op if I'm the only member, or if the group is gone.
    ///
    /// Syncs the group first so the proposal is built for its current epoch. One written to
    /// a stale epoch's mailbox is never read by members who have moved on, and nothing
    /// retries it (the leaver drops its state a moment later), so they would keep listing
    /// the leaver for good.
    pub(super) async fn self_remove(&mut self, g: &GroupRef) -> Result<()> {
        let net = g.net();
        self.sync_group(g).await?;
        // The sync may have dropped the group (the peer, or I, left the network already).
        let Ok(rec) = self.grec(g).cloned() else { return Ok(()) };
        let t = self.transport_for_net(net)?;
        let signer = self.signer(net)?;
        let mut group = self.load_group(&rec.group_id.0)?;
        if group.members().count() > 1 {
            let prop = group.leave_group(&self.provider, &signer).map_err(mls)?;
            let sealed = seal::seal(&rec.cur.seal, &rec.cur.mailbox, &Payload::Mls(to_bytes(&prop)?))?;
            t.append_epoch(&rec.cur, sealed).await?;
        }
        Ok(())
    }

    /// Leave the network on every device of mine (SPEC §3.2). With gating on (SPEC §3.3)
    /// my other devices are removed by commit, which takes the recovery key, instead of
    /// being told to leave (a stolen device could tell them that).
    pub async fn leave_network(&mut self, net: NetworkId, recovery_key: Option<&str>) -> Result<()> {
        self.require_online_net(net, "/network leave")?;
        // Like `/deop` of the last op: a network with no op could never again invite, kick
        // or manage listed channels.
        let n = self.net(net)?;
        if n.ops.len() == 1
            && n.ops[0] == n.my_member
            && self.network_members(net).is_ok_and(|m| m.len() > 1)
        {
            return Err(ClientError::NotPermitted(
                "you are the only op: make someone else an op first (/op <nick>), or the \
                 network could never again invite, kick or manage channels"
                    .into(),
            ));
        }
        let my_key = self.net(net)?.sig_pub.0.clone();
        let siblings: Vec<Vec<u8>> = self.my_device_keys(net).into_iter().filter(|k| *k != my_key).collect();
        if self.my_gating(net) && !siblings.is_empty() {
            let account = self.account_key(recovery_key, "leaving a network with your other devices on it")?;
            self.sync_group(&GroupRef::Network(net)).await?;
            self.authorize_unlink(net, siblings.clone(), &account).await?;
            self.remove_leaves(net, &siblings).await?;
        } else {
            let body = AppBody::Parted(rainshadow_proto::app::SyncBuffer::Network);
            if let Err(e) = self.send_devices(net, body).await {
                self.report(Some(BufferId::Network(net)), &e);
            }
        }
        let name = self.net(net)?.name.clone();
        self.leave_network_here(net, &format!("you left {name}"), true).await
    }

    /// Leave the network on this device only. `announce` tells every channel I'm leaving
    /// (see [`Self::part_here`]): yes when I'm leaving the network, no when only this device
    /// is, or another device of mine already said so.
    pub(super) async fn leave_network_here(&mut self, net: NetworkId, why: &str, announce: bool) -> Result<()> {
        let n = self.net(net)?;
        let chans: Vec<ChannelId> = n.channels.iter().map(cid).collect();
        let peers: Vec<MemberId> = n.queries.iter().map(|q| q.peer).collect();
        let name = n.name.clone();
        let nick = n.my_nick.clone();
        // Every step is best effort, and the network's buffers close in a moment, taking
        // anything reported to them along. So failures are collected and shown in the
        // status buffer after the teardown.
        let mut failed: Vec<String> = vec![];
        for c in chans {
            let b = BufferId::Channel { network: net, id: c };
            let what = self.where_name(&GroupRef::Channel(net, c));
            if let Err(e) = self.part_here(&b, Some("left the network"), announce).await {
                self.leave_failed(&mut failed, &e, format!("couldn't send your part from {what} ({e})"));
            }
        }
        for p in peers {
            let g = GroupRef::Query(net, p);
            let what = self.where_name(&g);
            if let Err(e) = self.self_remove(&g).await {
                self.leave_failed(&mut failed, &e, format!("couldn't send your removal from the {what} ({e})"));
            }
        }
        if self.net(net).is_ok_and(|n| n.devices.is_some())
            && let Err(e) = self.self_remove(&GroupRef::Devices(net)).await
        {
            self.leave_failed(&mut failed, &e, format!("couldn't send your removal from your devices group ({e})"));
        }
        if let Err(e) = self.self_remove(&GroupRef::Network(net)).await {
            self.leave_failed(
                &mut failed,
                &e,
                format!(
                    "couldn't send your removal from the network ({e}); the others will keep listing \
                     you until an op runs /network kick {nick}"
                ),
            );
        }
        self.drop_network_local(net, why);
        for text in failed {
            self.emit(Event::Error {
                buffer: Some(BufferId::Status),
                text: format!("leaving {name}: {text}"),
            });
        }
        Ok(())
    }

    /// Record one failed best-effort step of [`Self::leave_network_here`]. An unreachable
    /// server is still marked offline, as `report` would.
    fn leave_failed(&mut self, failed: &mut Vec<String>, e: &ClientError, text: String) {
        if outbox::is_unavailable_err(e)
            && let Some(u) = self.last_url.clone()
        {
            self.mark_offline(&u);
        }
        failed.push(text);
    }

    /// Forget everything about a network locally: its MLS groups, history files and
    /// record. Emits `BufferClosed` for each of its buffers, then `NetworkLeft`.
    pub(super) fn drop_network_local(&mut self, net: NetworkId, why: &str) {
        let Ok(n) = self.net(net) else { return };
        let mut groups: Vec<GroupRef> = n
            .channels
            .iter()
            .map(|c| GroupRef::Channel(net, cid(c)))
            .collect();
        groups.extend(n.queries.iter().map(|q| GroupRef::Query(net, q.peer)));
        for g in &groups {
            let _ = self.drop_group_quiet(g);
            let b = g.buffer();
            self.forget_history(&b);
            self.emit(Event::BufferClosed(b));
        }
        // The devices group too: its ID never changes, so if this device is linked again
        // the Welcome back into it is to a group the store would otherwise still hold
        // (SPEC §3.2). The sweep's memory of this network goes with it, so a relinked
        // device waits the grace period again before making a devices group of its own.
        if self.net(net).is_ok_and(|n| n.devices.is_some()) {
            let _ = self.drop_group_quiet(&GroupRef::Devices(net));
        }
        if let Ok(gid) = self.grec(&GroupRef::Network(net)).map(|g| g.group_id.0.clone()) {
            if let Ok(mut grp) = self.load_group(&gid) {
                let _ = grp.delete(self.provider.storage());
            }
            self.sweep_seen.remove(&gid);
            self.sweep_seen.remove(&[b"devices:".as_slice(), &gid].concat());
        }
        let nb = BufferId::Network(net);
        self.forget_history(&nb);
        self.state.networks.retain(|n| NetworkId::from(n.id) != net);
        self.net_synced.remove(&net);
        self.forget_local_network(net);
        self.dirty = true;
        self.emit(Event::BufferClosed(nb));
        self.emit(Event::Status {
            buffer: BufferId::Status,
            text: why.to_string(),
        });
        self.emit(Event::NetworkLeft(net));
    }

    fn forget_history(&mut self, b: &BufferId) {
        self.forget_local(b);
        self.hist.remove(b);
        let _ = std::fs::remove_file(self.paths.history(b));
    }

    // ===================================================================================
    // C8: kick
    // ===================================================================================

    pub async fn kick(
        &mut self,
        channel: &BufferId,
        nick: &str,
        reason: Option<&str>,
    ) -> Result<()> {
        let BufferId::Channel { network: net, id: group } = channel else {
            return Err(ClientError::Invalid("/kick works in channels".into()));
        };
        let net = *net;
        self.require_online_net(net, "/kick")?;
        let ch = self.channel(net, group).cloned().ok_or(ClientError::NoSuchBuffer)?;
        let name = self.channel_display(net, group).unwrap_or_else(|| ch.name.clone());
        let target = self.member_by_nick(net, nick)?;
        if target == self.my_member(net)? {
            return Err(ClientError::Invalid("use /part to leave a channel".into()));
        }
        let g = GroupRef::Channel(net, *group);
        self.sync_group(&g).await?;
        if !member_ids(&self.load_gref(&g)?).contains(&target) {
            return Err(ClientError::Invalid(format!("{nick} is not in {name}")));
        }
        // Rights first, so a refused kick sends nothing at all (same rule as SPEC §8.4a,
        // which every member re-checks on the commit itself).
        let me = self.my_member(net)?;
        let gid = self.load_gref(&g)?.group_id().as_slice().to_vec();
        let n = self.net(net)?;
        // Same rule as the commit policy (check_staged): open channels only.
        let creator = !ch.closed
            && n.directory
                .iter()
                .any(|d| d.name == ch.name && d.group_id == gid && d.created_by == me);
        if !n.ops.contains(&me) && !creator {
            return Err(ClientError::NotPermitted(
                "only network ops or the channel's creator can kick".into(),
            ));
        }
        let who = self.display_nick(net, &target);
        let reason = reason
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(|r| r.chars().take(names::MAX_REASON_LEN).collect::<String>());
        // C16: my seam for this removal carries the reason (others get it as chat below).
        if let Some(r) = &reason {
            self.kick_reasons.insert(target, r.clone());
        }
        let removed = self
            .commit_with(&g, |grp, p, s| {
                let idx: Vec<LeafNodeIndex> = grp
                    .members()
                    .filter(|m| member_id_of(&m.credential) == Some(target))
                    .map(|m| m.index)
                    .collect();
                if idx.is_empty() {
                    return Ok(None);
                }
                let (c, w, _) = grp.remove_members(p, s, &idx).map_err(mls)?;
                Ok(Some((c, w)))
            })
            .await?;
        if removed.is_none() {
            return Err(ClientError::Invalid(format!("{nick} is not in {name}")));
        }
        // Everyone, me included, gets the seam from the Remove commit itself (it names the
        // commit's signer): membership_notices.
        // The reason is ordinary chat, sent only once the removal has landed. The kicked
        // member no longer sees it.
        if let Some(r) = reason {
            self.send(&g.buffer(), &format!("removed {who}: {r}"), None, true).await?;
        }
        Ok(())
    }

    // ===================================================================================
    // C9: pending joins and invites
    // ===================================================================================

    pub fn pending_joins(&self) -> Vec<PendingJoinInfo> {
        self.state
            .pending_joins
            .iter()
            .map(|p| PendingJoinInfo {
                id: secret_handle(&p.invite_secret),
                server_url: p.server_url.clone(),
                inviter_fingerprint: p.inviter_fp,
                nick: if p.device { "(you, on this device)".into() } else { p.nick.clone() },
                since_ms: p.created_ms,
                link_code: p.link_code.clone(),
            })
            .collect()
    }

    pub fn cancel_join(&mut self, id: &str) -> Result<()> {
        let id = id.trim().to_ascii_lowercase();
        let before = self.state.pending_joins.len();
        self.state
            .pending_joins
            .retain(|p| secret_handle(&p.invite_secret) != id);
        if self.state.pending_joins.len() == before {
            return Err(ClientError::Invalid(format!("no pending join {id}")));
        }
        self.dirty = true;
        self.emit(Event::Status {
            buffer: BufferId::Status,
            text: format!("cancelled pending join {id}"),
        });
        Ok(())
    }

    pub fn invites(&self, net: NetworkId) -> Result<Vec<InviteInfo>> {
        Ok(self
            .net(net)?
            .invites
            .iter()
            // Device links (SPEC §3.2) aren't invites to anyone.
            .filter(|i| !i.device)
            .map(|i| {
                let id = secret_handle(&i.secret);
                InviteInfo { note: self.invite_note(net, &id), id, created_ms: i.created_ms, used: i.used }
            })
            .collect())
    }

    pub fn revoke_invite(&mut self, net: NetworkId, id: &str) -> Result<()> {
        let id = id.trim().to_ascii_lowercase();
        let n = self.net_mut(net)?;
        let Some(pos) = n.invites.iter().position(|i| secret_handle(&i.secret) == id) else {
            return Err(ClientError::Invalid(format!("no invite {id}")));
        };
        if n.invites[pos].used {
            return Err(ClientError::NotPermitted("that invite was already used".into()));
        }
        n.invites.remove(pos);
        self.dirty = true;
        self.forget_invite_note(net, &id);
        self.emit(Event::Status {
            buffer: BufferId::Network(net),
            text: format!("revoked invite {id}; joins on that link will be ignored"),
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::mentions_nick;

    #[test]
    fn nick_mentions_need_word_boundaries() {
        assert!(mentions_nick("hey bob, look", "bob"));
        assert!(mentions_nick("BOB!", "bob"));
        assert!(mentions_nick("@bob: hi", "Bob"));
        assert!(mentions_nick("thanks bob", "bob"));
        assert!(!mentions_nick("bobby tables", "bob"));
        assert!(!mentions_nick("kebob", "bob"));
        assert!(!mentions_nick("bob_2 is here", "bob"));
        assert!(mentions_nick("bobby and bob", "bob"));
        assert!(mentions_nick("ünï bob", "bob"));
        assert!(!mentions_nick("anything", ""));
    }
}

#[cfg(test)]
mod fetch_group_tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use async_trait::async_trait;
    use rainshadow_proto::api::{KeyStatus, ServerInfo};
    use rainshadow_proto::ids::{MailboxId, Secret32, ServerNetId};

    use super::{FetchJob, fetch_group};
    use crate::transport::{AppendOutcome, FetchPage, FetchedEntry, Link, Scope, Transport, TransportError, WriteAuth};

    /// Serves fetches from a table and answers batches with at most `prefix` pages (or an
    /// error), counting calls. Everything else is unreachable from `fetch_group`.
    struct Table {
        prefix: usize,
        fail: bool,
        single: AtomicUsize,
        batches: AtomicUsize,
    }

    fn page(seq: u64) -> FetchPage {
        FetchPage {
            entries: vec![FetchedEntry {
                seq,
                sealed: vec![seq as u8],
            }],
            more: false,
        }
    }

    #[async_trait]
    impl Transport for Table {
        async fn info(&self) -> Result<ServerInfo, TransportError> {
            unreachable!()
        }
        async fn create_network(&self, _: &str, _: [u8; 32]) -> Result<ServerNetId, TransportError> {
            unreachable!()
        }
        async fn key_status(&self, _: &ServerNetId, _: &Secret32) -> Result<KeyStatus, TransportError> {
            unreachable!()
        }
        async fn key_probe(&self, _: &ServerNetId, _: [u8; 32]) -> Result<bool, TransportError> {
            unreachable!()
        }
        async fn rotate_key(&self, _: &ServerNetId, _: &Secret32, _: [u8; 32]) -> Result<(), TransportError> {
            unreachable!()
        }
        async fn register_invite(&self, _: &ServerNetId, _: &Secret32, _: &MailboxId, _: [u8; 32], _: u64) -> Result<(), TransportError> {
            unreachable!()
        }
        async fn revoke_invite(&self, _: &MailboxId, _: &Secret32) -> Result<(), TransportError> {
            unreachable!()
        }
        async fn append(&self, _: &WriteAuth, _: &MailboxId, _: Vec<u8>, _: Option<rainshadow_proto::api::EpochSignature>) -> Result<AppendOutcome, TransportError> {
            unreachable!()
        }
        async fn fetch(&self, stored: &MailboxId, after: u64, _: u32) -> Result<FetchPage, TransportError> {
            self.single.fetch_add(1, Ordering::SeqCst);
            Ok(page(stored.0[0] as u64 * 100 + after))
        }
        async fn fetch_batch(&self, items: &[(MailboxId, u64)], limit: u32) -> Result<Vec<FetchPage>, TransportError> {
            self.batches.fetch_add(1, Ordering::SeqCst);
            if self.fail {
                return Err(TransportError::Network("down".into()));
            }
            let mut out = Vec::new();
            for (id, after) in items.iter().take(self.prefix) {
                out.push(self.fetch(id, *after, limit).await?);
                self.single.fetch_sub(1, Ordering::SeqCst);
            }
            Ok(out)
        }
        async fn put_slot(&self, _: &ServerNetId, _: &Secret32, _: &MailboxId, _: Vec<u8>) -> Result<(), TransportError> {
            unreachable!()
        }
        async fn get_slot(&self, _: &MailboxId) -> Result<Option<Vec<u8>>, TransportError> {
            unreachable!()
        }
        async fn kp_deposit(&self, _: &ServerNetId, _: &Secret32, _: &MailboxId, _: Vec<Vec<u8>>) -> Result<u64, TransportError> {
            unreachable!()
        }
        async fn kp_claim(&self, _: &ServerNetId, _: &Secret32, _: &MailboxId) -> Result<Option<Vec<u8>>, TransportError> {
            unreachable!()
        }
        async fn kp_count(&self, _: &MailboxId) -> Result<u64, TransportError> {
            unreachable!()
        }
    }

    fn jobs(t: &Arc<Table>, n: u8) -> Vec<FetchJob> {
        (1..=n)
            .map(|i| FetchJob {
                t: Link {
                    t: t.clone() as Arc<dyn Transport>,
                    scope: Scope::Raw,
                },
                url: "http://s".into(),
                mailbox: MailboxId([i; 32]),
                after: i as u64,
            })
            .collect()
    }

    /// A server that answers a prefix of each batch is asked again for the rest; every job
    /// ends up with its own page and no single fetches are made.
    #[tokio::test]
    async fn prefixes_are_followed_up_until_every_job_has_a_page() {
        let t = Arc::new(Table {
            prefix: 2,
            fail: false,
            single: AtomicUsize::new(0),
            batches: AtomicUsize::new(0),
        });
        let out = fetch_group("http://s".into(), jobs(&t, 5)).await;
        assert_eq!(out.len(), 5);
        for (url, mailbox, after, r) in out {
            assert_eq!(url, "http://s");
            let i = mailbox.0[0] as u64;
            assert_eq!(after, i);
            assert_eq!(r.unwrap().entries[0].seq, i * 100 + i, "page for its own job");
        }
        assert_eq!(t.batches.load(Ordering::SeqCst), 3, "2 + 2 + 1");
        assert_eq!(t.single.load(Ordering::SeqCst), 0);
    }

    /// One failed batch marks every remaining job with that error, so the pass sees the
    /// server as unavailable rather than half-read.
    #[tokio::test]
    async fn a_failed_batch_fails_all_remaining_jobs() {
        let t = Arc::new(Table {
            prefix: 2,
            fail: true,
            single: AtomicUsize::new(0),
            batches: AtomicUsize::new(0),
        });
        let out = fetch_group("http://s".into(), jobs(&t, 3)).await;
        assert_eq!(out.len(), 3);
        assert!(out.iter().all(|(_, _, _, r)| matches!(r, Err(TransportError::Network(_)))));
        assert_eq!(t.batches.load(Ordering::SeqCst), 1);
    }

    /// A server that returns no pages at all gets the rest fetched one by one.
    #[tokio::test]
    async fn an_empty_answer_falls_back_to_single_fetches() {
        let t = Arc::new(Table {
            prefix: 0,
            fail: false,
            single: AtomicUsize::new(0),
            batches: AtomicUsize::new(0),
        });
        let out = fetch_group("http://s".into(), jobs(&t, 3)).await;
        assert_eq!(out.len(), 3);
        assert!(out.iter().all(|(_, _, _, r)| r.is_ok()));
        assert_eq!(t.batches.load(Ordering::SeqCst), 1);
        assert_eq!(t.single.load(Ordering::SeqCst), 3);
    }
}
