//! Per-network write keys, rotation on removal, rekeys, the cascade out of channels and
//! queries, the network kick and dev info (SPEC §7.4, §7.5, §8.5, §10.1). A child module of
//! `engine` so it can reach the engine's private state.

use rand::Rng;
use rainshadow_proto::api::KeyStatus;

use super::*;
use crate::api::{DevGroup, DevInvite, DevMailbox, DevMember, DevNetworkInfo};
use crate::store::{hex, secret_handle};

/// A new network member must send its `Nick` within this long of the Add I saw, or an op's
/// client removes the leaf as one that never finished joining (SPEC §7.4). Long enough for
/// a joiner that was closed right after `/network join` and reopened a while later.
pub(crate) const GHOST_LEAF_MS: u64 = 10 * 60_000;

impl Engine {
    // ===================================================================================
    // generations (SPEC §7.4)
    // ===================================================================================

    /// A network commit that starts a generation was just merged: derive the new network
    /// secret and write key from the epoch it created. Nothing is sent; registering the key
    /// on the server happens next (`register_key`).
    pub(super) fn rotate_local(&mut self, net: NetworkId, group: &MlsGroup) -> Result<()> {
        let (ns, wk) = rotation_keys(group, &self.provider)?;
        let now = now_ms();
        let n = self.net_mut(net)?;
        if n.network_secret.is_none() {
            // A joiner holds commits back until the snapshot; nothing to rotate yet.
            return Ok(());
        }
        n.prev_secret = n.network_secret.take();
        n.prev_secret_until_ms = now + PREV_WELCOME_MS;
        n.prev_welcome_cursor = n.welcome_cursor;
        n.welcome_cursor = 0;
        n.network_secret = Some(ns);
        if n.write_key.as_ref() != Some(&wk) {
            n.prev_write_key = n.write_key.take();
        }
        n.write_key = Some(wk);
        n.generation += 1;
        n.key_registered = false;
        // The KP store moved: top it up at the new address on this pass.
        n.last_kp_check_ms = 0;
        n.republish_joins = true;
        n.rekey_at_ms = None;
        self.dirty = true;
        Ok(())
    }

    /// Register the current key as a successor of the previous one (idempotent; every
    /// member that merges the commit does this, the committer first).
    pub(super) async fn register_key(&mut self, net: NetworkId) -> Result<()> {
        let n = self.net(net)?;
        if n.key_registered {
            return Ok(());
        }
        let (Some(server_net), Some(cur)) = (n.server_net, n.write_key.clone()) else {
            return Ok(());
        };
        let (url, prev) = (n.server_url.clone(), n.prev_write_key.clone());
        let t = self.transport_for(&url)?;
        let r = match prev {
            Some(p) => t.rotate_key(&server_net, &p, kdf::key_hash(&cur.0)).await,
            None => Err(TransportError::Unauthorized),
        };
        match r {
            Ok(()) => {}
            // Our previous key is past its rekey window (or we never had one): fine if
            // someone else registered the current key already.
            Err(TransportError::Unauthorized) => match t.key_status(&server_net, &cur).await {
                Ok(_) => {}
                Err(TransportError::Unauthorized) => {
                    return Err(ClientError::NotPermitted(
                        "the server doesn't know this network's current write key, and the \
                         previous one can't register it anymore; writes will fail until a \
                         member who can rekeys"
                            .into(),
                    ));
                }
                Err(e) => return Err(e.into()),
            },
            Err(e) => return Err(e.into()),
        }
        self.net_mut(net)?.key_registered = true;
        self.dirty = true;
        Ok(())
    }

    /// Per poll pass, after the network sync: finish a rotation (register the key,
    /// republish moved join slots), check the key's status every `KEY_CHECK_MS`, and rekey
    /// if it is expiring without a rotation we know of (SPEC §7.4).
    pub(super) async fn key_upkeep(&mut self, net: NetworkId) -> Result<()> {
        if self.net(net)?.write_key.is_none() {
            return Ok(());
        }
        self.register_key(net).await?;
        if self.net(net)?.republish_joins {
            self.republish_joins(net).await?;
        }
        let n = self.net(net)?;
        let now = now_ms();
        if let Some(at) = n.rekey_at_ms {
            if now >= at {
                return self.rekey(net).await;
            }
            return Ok(());
        }
        if now.saturating_sub(n.last_key_check_ms) < KEY_CHECK_MS {
            return Ok(());
        }
        self.net_mut(net)?.last_key_check_ms = now;
        self.dirty = true;
        if self.key_is_failing(net).await? {
            let delay = rand::thread_rng().gen_range(0..10_000);
            self.net_mut(net)?.rekey_at_ms = Some(now + delay);
        }
        Ok(())
    }

    /// The current key can't write, or is about to stop (it has a successor).
    async fn key_is_failing(&mut self, net: NetworkId) -> Result<bool> {
        Ok(match self.dev_check_key(net).await {
            Ok(st) => !st.valid || st.expires_in.is_some(),
            Err(ClientError::Transport(TransportError::Unauthorized)) => true,
            Err(e) => return Err(e),
        })
    }

    /// The key is expiring without a rotation we know of: sync (we may just be behind),
    /// check again, and if still so commit a network self-update, which starts a new
    /// generation for everyone.
    async fn rekey(&mut self, net: NetworkId) -> Result<()> {
        self.net_mut(net)?.rekey_at_ms = None;
        self.dirty = true;
        self.sync_group(&GroupRef::Network(net)).await?;
        if self.net(net).is_err() || !self.key_is_failing(net).await? {
            return Ok(());
        }
        let g = GroupRef::Network(net);
        let epoch = self.load_gref(&g)?.epoch();
        let r = self
            .commit_with(&g, move |grp, p, s| {
                // Someone else committed first (likely their rekey): leave it to the next check.
                if grp.epoch() != epoch {
                    return Ok(None);
                }
                let params = LeafNodeParameters::builder()
                    .with_capabilities(capabilities(&[]))
                    .build();
                let b = grp.self_update(p, s, params).map_err(mls)?;
                Ok(Some((b.commit().clone(), None)))
            })
            .await?;
        if r.is_some() {
            self.notice(
                &BufferId::Network(net),
                "--",
                "the network's write key was being replaced without a removal; rekeyed".into(),
            );
        }
        Ok(())
    }

    /// After a rotation each open channel's join slot moved: publish where nobody has.
    /// Also after an upgrade to signed epoch mailboxes, once the channel's legacy mailbox
    /// is read (a commit there would make the join info stale at once).
    async fn republish_joins(&mut self, net: NetworkId) -> Result<()> {
        let n = self.net(net)?;
        let Some(ns) = n.network_secret.clone() else {
            return Ok(());
        };
        let chans: Vec<(ChannelId, Vec<u8>, bool)> = n
            .channels
            .iter()
            .filter(|c| !c.closed)
            .map(|c| (cid(c), c.group.group_id.0.clone(), c.group.legacy.is_some()))
            .collect();
        let mut later = false;
        for (c, gid, legacy) in chans {
            if self.dir_meta(net, &gid).invite_only {
                continue;
            }
            if legacy {
                later = true;
                continue;
            }
            let k = kdf::join_keys(&kdf::channel_join_secret(&ns, &gid));
            let t = self.transport_for_net(net)?;
            // Empty, or join info from a release before signed epoch mailboxes, which no
            // joiner can use any more (SPEC §6.7).
            let current = t.get_slot(&k.mailbox).await?.is_some_and(|s| {
                matches!(seal::open(&k.seal, &k.mailbox, &s), Ok(Payload::EpochJoinInfo { .. }))
            });
            if !current {
                self.publish_join_info(&GroupRef::Channel(net, c)).await?;
            }
        }
        self.net_mut(net)?.republish_joins = later;
        self.dirty = true;
        Ok(())
    }

    // ===================================================================================
    // network before channel commits (SPEC §8.5)
    // ===================================================================================

    /// Make sure the network log was read to its end at or after `t` (ms), reading it live
    /// now if not.
    pub(super) async fn network_seen_after(&mut self, net: NetworkId, t: u64) -> Result<()> {
        if self.net_seen.get(&net).is_some_and(|s| *s >= t) {
            return Ok(());
        }
        if let Ok(r) = self.grec(&GroupRef::Network(net)) {
            let key = (r.cur.mailbox, r.cur.cursor);
            self.prefetch.remove(&key);
        }
        Box::pin(self.sync_mailboxes(&GroupRef::Network(net))).await
    }

    // ===================================================================================
    // cascade (SPEC §7.4)
    // ===================================================================================

    /// Take members who left the network out of my channels (by commit, after a ranked
    /// delay) and drop queries with them.
    pub(super) async fn cascade(&mut self, net: NetworkId) -> Result<()> {
        self.cascade_with(net, false).await
    }

    /// The cascade. `at_once`: commit without the ranked delay. The committer of a network
    /// removal does this right after its commit landed, so the removed member is out of
    /// every channel the committer is in before anyone sends another message there; the
    /// other members' delayed cascade then finds nothing left to do (SPEC §7.4).
    async fn cascade_with(&mut self, net: NetworkId, at_once: bool) -> Result<()> {
        let n = self.net(net)?;
        if n.network_secret.is_none() {
            return Ok(());
        }
        let me = n.my_member;
        let members: HashSet<MemberId> = self.network_members(net)?.into_iter().collect();
        let gone_peers: Vec<MemberId> = self
            .net(net)?
            .queries
            .iter()
            .filter(|q| !members.contains(&q.peer))
            .map(|q| q.peer)
            .collect();
        for p in gone_peers {
            let who = self.display_nick(net, &p);
            self.drop_group_local(&GroupRef::Query(net, p), &format!("{who} is no longer on the network"))?;
        }
        // Channels, queries and my devices group: take out every leaf that is no longer
        // bound, i.e. its member left the network or that device was removed (SPEC §3.2).
        let n = self.net(net)?;
        let mut groups: Vec<GroupRef> = n.channels.iter().map(|c| GroupRef::Channel(net, cid(c))).collect();
        groups.extend(n.queries.iter().map(|q| GroupRef::Query(net, q.peer)));
        if n.devices.is_some() {
            groups.push(GroupRef::Devices(net));
        }
        let binding = self.binding(net)?;
        let now = now_ms();
        for g in groups {
            let Ok(grp) = self.load_gref(&g) else { continue };
            let gid = grp.group_id().as_slice().to_vec();
            let all = leaves(&grp);
            let gone: Vec<LeafId> = all
                .iter()
                .filter(|l| policy::bound(&binding, l) != Bound::Yes)
                .cloned()
                .collect();
            if gone.is_empty() {
                self.cascade_seen.remove(&gid);
                continue;
            }
            let first = *self.cascade_seen.entry(gid.clone()).or_insert(now);
            let mut stay: Vec<MemberId> = all
                .iter()
                .filter(|l| !gone.contains(l))
                .map(|l| l.member)
                .collect();
            stay.sort();
            stay.dedup();
            let rank = stay.iter().position(|m| *m == me).unwrap_or(stay.len()) as u64;
            if !at_once && now < first + CASCADE_FLOOR_MS + CASCADE_STEP_MS * rank {
                continue;
            }
            let b = binding.clone();
            let r = self
                .commit_with(&g, move |grp, p, s| {
                    let idx: Vec<LeafNodeIndex> = grp
                        .members()
                        .filter(|m| {
                            leaf_id(&m.credential, &m.signature_key)
                                .is_none_or(|l| policy::bound(&b, &l) != Bound::Yes)
                        })
                        .map(|m| m.index)
                        .collect();
                    if idx.is_empty() {
                        return Ok(None);
                    }
                    let (c, w, _) = grp.remove_members(p, s, &idx).map_err(mls)?;
                    Ok(Some((c, w)))
                })
                .await;
            match r {
                Ok(Some(_)) => {
                    // The seams ("… was removed from #c (no longer on the network)") come
                    // from the commit itself (membership_notices), as for everyone else.
                    self.cascade_seen.remove(&gid);
                }
                Ok(None) => {}
                Err(e) => self.report(Some(g.buffer()), &e),
            }
        }
        Ok(())
    }

    // ===================================================================================
    // leaves that never finished joining (SPEC §7.4)
    // ===================================================================================

    /// Remember when I saw a new member added without a nick: a joiner whose inviter went
    /// away before the `StateSnapshot` never gets one and never speaks (SPEC §7.2). Only
    /// Adds I witnessed count: a leaf that was already there when I joined may have said
    /// its nick in an epoch I can't read.
    pub(super) fn note_silent_joiners(&mut self, net: NetworkId, joined: &[MemberId]) {
        let now = now_ms();
        let Ok(n) = self.net_mut(net) else { return };
        let me = n.my_member;
        let mut added = false;
        for m in joined {
            if *m == me
                || n.nicks.iter().any(|(x, _)| x == m)
                || n.silent_since.iter().any(|(x, _)| x == m)
            {
                continue;
            }
            n.silent_since.push((*m, now));
            added = true;
        }
        if added {
            self.dirty = true;
        }
    }

    /// Ops: remove network leaves that haven't sent their `Nick` within `GHOST_LEAF_MS` of
    /// the Add I saw. Two ops may both try; the first commit wins and the other finds the
    /// leaf gone (SPEC §8.4).
    pub(super) async fn remove_ghost_leaves(&mut self, net: NetworkId) -> Result<()> {
        let n = self.net(net)?;
        if n.network_secret.is_none() || n.silent_since.is_empty() {
            return Ok(());
        }
        let me = n.my_member;
        // Forget the ones that spoke or left (everyone keeps the list; ops act on it).
        let members = self.network_members(net)?;
        let nicks: Vec<MemberId> = n.nicks.iter().map(|(m, _)| *m).collect();
        {
            let n = self.net_mut(net)?;
            let before = n.silent_since.len();
            n.silent_since.retain(|(m, _)| members.contains(m) && !nicks.contains(m));
            if n.silent_since.len() != before {
                self.dirty = true;
            }
        }
        let n = self.net(net)?;
        if !n.ops.contains(&me) {
            return Ok(());
        }
        let now = now_ms();
        let due: Vec<MemberId> = n
            .silent_since
            .iter()
            .filter(|(_, since)| now >= since + GHOST_LEAF_MS)
            .map(|(m, _)| *m)
            .collect();
        if due.is_empty() {
            return Ok(());
        }
        let g = GroupRef::Network(net);
        let targets = due.clone();
        let removed = self
            .commit_with(&g, move |grp, p, s| {
                let idx: Vec<LeafNodeIndex> = grp
                    .members()
                    .filter(|m| member_id_of(&m.credential).is_some_and(|id| targets.contains(&id)))
                    .map(|m| m.index)
                    .collect();
                if idx.is_empty() {
                    return Ok(None);
                }
                let (c, w, _) = grp.remove_members(p, s, &idx).map_err(mls)?;
                Ok(Some((c, w)))
            })
            .await?;
        if removed.is_some() {
            let what = if due.len() == 1 { "a member that" } else { "members that" };
            self.notice(
                &g.buffer(),
                "--",
                format!(
                    "removed {what} never finished joining (no nick within {} minutes)",
                    GHOST_LEAF_MS / 60_000
                ),
            );
        }
        if let Ok(n) = self.net_mut(net) {
            n.silent_since.retain(|(m, _)| !due.contains(m));
            self.dirty = true;
        }
        Ok(())
    }

    // ===================================================================================
    // network kick (SPEC §7.5)
    // ===================================================================================

    pub async fn kick_from_network(&mut self, net: NetworkId, nick: &str, reason: Option<&str>) -> Result<()> {
        self.require_online_net(net, "/network kick")?;
        let me = self.my_member(net)?;
        if !self.net(net)?.ops.contains(&me) {
            return Err(ClientError::NotPermitted(
                "only ops can remove people from the network".into(),
            ));
        }
        let g = GroupRef::Network(net);
        self.sync_group(&g).await?;
        let target = self.member_by_nick(net, nick)?;
        if target == me {
            return Err(ClientError::Invalid("use /network leave to leave the network".into()));
        }
        let who = self.display_nick(net, &target);
        let reason = reason
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(|r| r.chars().take(names::MAX_REASON_LEN).collect::<String>());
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
            return Err(ClientError::Invalid(format!("{nick} is not on the network")));
        }
        // Same pass, no delay: the kicked member reads nothing more in the channels I'm in
        // (SPEC §7.4). Every validator sees my network removal before this commit (§8.5).
        if let Err(e) = self.cascade_with(net, true).await {
            self.report(Some(g.buffer()), &e);
        }
        // The seam comes from the Remove commit itself (membership_notices), as for everyone.
        if let Some(r) = reason {
            self.send(&g.buffer(), &format!("removed {who}: {r}"), None, true).await?;
        }
        Ok(())
    }

    // ===================================================================================
    // dev mode (SPEC §10.1)
    // ===================================================================================

    fn dev_mailbox(scope: Option<&ServerNetId>, inner: &MailboxId, cursor: u64) -> DevMailbox {
        let stored = match scope {
            Some(n) => kdf::scoped_id(n, inner),
            None => *inner,
        };
        DevMailbox {
            inner: inner.to_b64(),
            stored: stored.to_b64(),
            cursor,
        }
    }

    pub fn dev_info(&self, net: NetworkId) -> Result<DevNetworkInfo> {
        let n = self.net(net)?;
        let sn = n.server_net.as_ref();
        let mb = |inner: &MailboxId, cursor: u64| Self::dev_mailbox(sn, inner, cursor);
        let grp = self.load_group(&n.group.group_id.0)?;
        let members = grp
            .members()
            .filter_map(|m| {
                let id = member_id_of(&m.credential)?;
                Some(DevMember {
                    member: id.to_hex(),
                    nick: Self::display_nick_in(n, &id),
                    fingerprint: kdf::fingerprint(&m.signature_key).grouped(),
                    op: n.ops.contains(&id),
                    me: id == n.my_member,
                })
            })
            .collect();
        let mut groups = Vec::new();
        let shown = channel_displays(n);
        for (c, title) in n.channels.iter().zip(shown) {
            let g = self.load_group(&c.group.group_id.0).ok();
            let join_slot = match (c.closed, n.network_secret.as_ref()) {
                (false, Some(ns)) => {
                    Some(mb(&kdf::join_keys(&kdf::channel_join_secret(ns, &c.group.group_id.0)).mailbox, 0))
                }
                _ => None,
            };
            groups.push(DevGroup {
                buffer: BufferId::Channel {
                    network: net,
                    id: cid(c),
                },
                title,
                kind: if c.closed { "secret channel" } else { "channel" }.into(),
                group_id: hex(&c.group.group_id.0),
                epoch: g.as_ref().map(|g| g.epoch().as_u64()).unwrap_or(0),
                members: g.as_ref().map(|g| g.members().count()).unwrap_or(0),
                mailbox: mb(&c.group.cur.mailbox, c.group.cur.cursor),
                prev_mailbox: c.group.prev.as_ref().map(|p| mb(&p.mailbox, p.cursor)),
                join_slot,
            });
        }
        for q in &n.queries {
            let g = self.load_group(&q.group.group_id.0).ok();
            groups.push(DevGroup {
                buffer: BufferId::Query {
                    network: net,
                    peer: q.peer,
                },
                title: Self::display_nick_in(n, &q.peer),
                kind: "query".into(),
                group_id: hex(&q.group.group_id.0),
                epoch: g.as_ref().map(|g| g.epoch().as_u64()).unwrap_or(0),
                members: g.as_ref().map(|g| g.members().count()).unwrap_or(0),
                mailbox: mb(&q.group.cur.mailbox, q.group.cur.cursor),
                prev_mailbox: q.group.prev.as_ref().map(|p| mb(&p.mailbox, p.cursor)),
                join_slot: None,
            });
        }
        let now = now_ms();
        Ok(DevNetworkInfo {
            network_id: hex(&n.group.group_id.0),
            name: n.name.clone(),
            server_url: n.server_url.clone(),
            server_network: n.server_net.map(|s| s.to_b64()).unwrap_or_default(),
            generation: n.generation,
            epoch: grp.epoch().as_u64(),
            my_member: n.my_member.to_hex(),
            my_fingerprint: kdf::fingerprint(&n.sig_pub.0).grouped(),
            write_key_id: n
                .write_key
                .as_ref()
                .map(|k| hex(&kdf::key_hash(&k.0)[..8]))
                .unwrap_or_default(),
            key_registered: n.key_registered,
            network_mailbox: mb(&n.group.cur.mailbox, n.group.cur.cursor),
            prev_network_mailbox: n.group.prev.as_ref().map(|p| mb(&p.mailbox, p.cursor)),
            welcome_inbox: n
                .network_secret
                .as_ref()
                .map(|s| mb(&kdf::welcome_keys(s, &n.my_member).mailbox, n.welcome_cursor)),
            prev_welcome_inbox: n
                .prev_secret
                .as_ref()
                .filter(|_| now <= n.prev_secret_until_ms)
                .map(|s| mb(&kdf::welcome_keys(s, &n.my_member).mailbox, n.prev_welcome_cursor)),
            kp_store: n
                .network_secret
                .as_ref()
                .map(|s| mb(&kdf::kp_keys(s, &n.my_member).mailbox, 0)),
            invites: n
                .invites
                .iter()
                .filter(|i| !i.used)
                .map(|i| DevInvite {
                    id: secret_handle(&i.secret),
                    mailbox: i.cursor.mailbox.to_b64(),
                    created_ms: i.created_ms,
                    expires_ms: i.expires_ms,
                })
                .collect(),
            members,
            groups,
        })
    }

    /// Ask the server about the current write key (`GET /v2/n/{net}/key`).
    pub async fn dev_check_key(&mut self, net: NetworkId) -> Result<KeyStatus> {
        let n = self.net(net)?;
        let (Some(server_net), Some(key)) = (n.server_net, n.write_key.clone()) else {
            return Err(ClientError::Invalid("network not ready yet".into()));
        };
        let url = n.server_url.clone();
        let t = self.transport_for(&url)?;
        Ok(t.key_status(&server_net, &key).await?)
    }
}
