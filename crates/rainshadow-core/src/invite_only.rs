//! The invite-only lock of listed channels (SPEC §8.1a). A child module of `engine` so it
//! can reach the engine's private state.
//!
//! The directory's `ChannelUpdate` says what a channel's mode is, but it travels in the
//! network group, so members can't agree on where it falls among the channel's own commits.
//! The lock carries the mode into the channel group: a GroupContext extension that the
//! channel's creator or an op sets and lifts with a GroupContextExtensions commit. While it
//! is set, nobody publishes the channel's GroupInfo and every member rejects external
//! commits, which all members judge the same way because the lock is part of the group.
//!
//! MLS lets a group carry the lock only while every leaf supports its extension type, so
//! clients from before it can't be in a locked channel and never see a lock commit. Until
//! every leaf of a channel supports it, the channel is invite-only by the directory alone,
//! as before; current clients refresh their own leaves, and the lock follows.

use super::*;

impl Engine {
    /// Can I set or lift the lock of the listed channel `gid`? Its creator or a network
    /// op, as for kicks (SPEC §8.4a).
    fn may_lock(&self, net: NetworkId, gid: &[u8]) -> Result<bool> {
        let me = self.my_member(net)?;
        let creator = self.dir_entry(net, gid).is_some_and(|d| d.created_by == me);
        Ok(creator || self.net(net)?.ops.contains(&me))
    }

    /// Whether my own leaf supports the lock, and the members whose other leaves don't.
    fn lock_blockers(grp: &MlsGroup) -> (bool, Vec<MemberId>) {
        let own = grp.own_leaf_index();
        let own_ok = grp.own_leaf_node().is_some_and(lock_capable);
        let mut behind: Vec<MemberId> = Vec::new();
        for m in grp.members() {
            if m.index == own {
                continue;
            }
            let ok = grp.public_group().leaf(m.index).is_some_and(lock_capable);
            if !ok
                && let Some(l) = leaf_id(&m.credential, &m.signature_key)
                && !behind.contains(&l.member)
            {
                behind.push(l.member);
            }
        }
        (own_ok, behind)
    }

    /// An update-path-only commit that also refreshes my leaf's capabilities, so it
    /// supports the lock. Moves the group to a new epoch.
    pub(super) async fn refresh_leaf(&mut self, g: &GroupRef) -> Result<()> {
        self.commit_with(g, |grp, p, s| {
            let params = LeafNodeParameters::builder()
                .with_capabilities(capabilities(&[]))
                .build();
            let b = grp.self_update(p, s, params).map_err(mls)?;
            Ok(Some((b.commit().clone(), None)))
        })
        .await?;
        Ok(())
    }

    /// Set (`lock`) or lift the lock of a listed channel. Returns the members whose leaves
    /// can't carry it yet: then nothing was locked, but the group was moved on all the same
    /// (so the GroupInfo in the join slot is for a dead epoch) and my own leaf refreshed.
    pub(super) async fn set_lock(&mut self, g: &GroupRef, lock: bool) -> Result<Vec<MemberId>> {
        let grp = self.load_gref(g)?;
        if invite_locked(grp.extensions()) == lock {
            return Ok(Vec::new());
        }
        let (own_ok, behind) = Self::lock_blockers(&grp);
        drop(grp);
        if lock && !behind.is_empty() {
            self.refresh_leaf(g).await?;
            return Ok(behind);
        }
        // MLS checks the tree as it is before the commit, my leaf included.
        if !own_ok {
            self.refresh_leaf(g).await?;
        }
        self.commit_with(g, move |grp, p, s| {
            if invite_locked(grp.extensions()) == lock {
                return Ok(None);
            }
            let exts = lock_extensions(grp.extensions(), lock)?;
            let params = LeafNodeParameters::builder()
                .with_capabilities(capabilities(&[]))
                .build();
            let b = grp
                .commit_builder()
                .propose_group_context_extensions(exts)
                .map_err(mls)?
                .leaf_node_parameters(params)
                .load_psks(p.storage())
                .map_err(mls)?
                .build(p.rand(), p.crypto(), s, |_| true)
                .map_err(mls)?
                .stage_commit(p)
                .map_err(mls)?;
            Ok(Some((b.commit().clone(), None)))
        })
        .await?;
        Ok(Vec::new())
    }

    /// Of KeyPackages claimed to add to `g`, those MLS admits: all of them, unless the
    /// group carries the lock and some come from a client (or a store) from before it.
    pub(super) fn lock_ready_kps(
        &self,
        g: &GroupRef,
        kps: Vec<KeyPackage>,
    ) -> Result<Vec<KeyPackage>> {
        if !invite_locked(self.load_gref(g)?.extensions()) {
            return Ok(kps);
        }
        Ok(kps
            .into_iter()
            .filter(|kp| lock_capable(kp.leaf_node()))
            .collect())
    }

    /// After each poll of a network: bring the lock of my listed channels in line with the
    /// directory. Any member refreshes its own leaf in an invite-only channel that isn't
    /// locked yet; the creator or an op sets the lock once every leaf supports it, and
    /// lifts it from a channel the directory says is open. The `ChannelUpdate` always goes
    /// out before the lock commit, and members read the network log before judging a
    /// channel commit (SPEC §8.5), so this doesn't undo a change it hasn't seen.
    pub(super) async fn invite_only_upkeep(&mut self, net: NetworkId) -> Result<()> {
        let n = self.net(net)?;
        if n.network_secret.is_none() || !n.bootstrapped {
            return Ok(());
        }
        let chans: Vec<(ChannelId, Vec<u8>)> = n
            .channels
            .iter()
            .filter(|c| !c.closed)
            .map(|c| (cid(c), c.group.group_id.0.clone()))
            .collect();
        for (id, gid) in chans {
            if self.dir_entry(net, &gid).is_none() {
                continue;
            }
            let want = self.dir_meta(net, &gid).invite_only;
            let g = GroupRef::Channel(net, id);
            let Ok(grp) = self.load_gref(&g) else {
                continue;
            };
            if invite_locked(grp.extensions()) == want {
                continue;
            }
            let (own_ok, behind) = Self::lock_blockers(&grp);
            drop(grp);
            let may = self.may_lock(net, &gid)?;
            let r = if want && !own_ok {
                self.refresh_leaf(&g).await
            } else if may && (!want || behind.is_empty()) {
                self.set_lock(&g, want).await.map(|_| ())
            } else {
                Ok(())
            };
            if let Err(e) = r {
                self.report(Some(g.buffer()), &e);
            }
            // Lifting the lock reopens the channel: publish its GroupInfo again.
            if !want && let Err(e) = self.publish_join_info(&g).await {
                self.report(Some(g.buffer()), &e);
            }
        }
        Ok(())
    }

    /// Once, in state from before the lock: empty my KeyPackage stores and fill them again,
    /// so whoever invites me to a locked channel claims a KeyPackage MLS admits there.
    /// The private keys of the ones taken out stay in storage, in case someone claimed one
    /// at the same time and sends me a Welcome with it.
    pub(super) async fn refresh_kps_for_lock(&mut self, net: NetworkId) -> Result<()> {
        let rec = self.net(net)?;
        let Some(secret) = rec.network_secret.clone() else {
            return Ok(());
        };
        let dev = kdf::kp_device_keys(&secret, &rec.my_member, &rec.sig_pub.0);
        let legacy = kdf::kp_keys(&secret, &rec.my_member);
        let single = self.my_device_keys(net).len() <= 1;
        let t = self.transport_for_net(net)?;
        let mut stores = vec![(dev, false)];
        if single {
            stores.push((legacy, true));
        }
        for (k, is_legacy) in stores {
            // Bounded: anyone holding the network secret can deposit into a store.
            for _ in 0..4 * KP_TARGET {
                if t.kp_claim(&k.mailbox).await?.is_none() {
                    break;
                }
            }
            self.deposit_device_kps(net, KP_TARGET, is_legacy).await?;
        }
        self.net_mut(net)?.kps_lock_capable = true;
        self.dirty = true;
        Ok(())
    }
}
