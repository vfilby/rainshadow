//! Full external-commit caps heal themselves (SPEC §8.1, issue #11). A child module of
//! `engine` so it can reach the engine's private state.
//!
//! Every network member can read an open channel's join key, so one can fill an epoch's
//! [`MAX_JOINS_PER_MAILBOX`] external-commit slots with entries members reject. The server
//! then refuses every further external commit in that epoch, and joiners can't get in until
//! the channel moves on. Members can't see which entries were join-signed, but every one of
//! them was rejected, so a member that rejected that many entries in its current epoch
//! takes the cap as full. After a delay it commits an update of its own leaf, which moves
//! the channel to a fresh mailbox with an empty cap, and republishes the join info.
//!
//! The delay doubles with each epoch in a row that ended with a full cap, up to
//! [`HEAL_MAX_MS`], so filling every new epoch forces at most one commit per delay. Members
//! are staggered by their place among the channel's members: the first one online heals,
//! the others see its commit and have nothing left to do.

use rainshadow_proto::api::MAX_JOINS_PER_MAILBOX;

use super::*;
use crate::store::JoinFlood;

/// Delay before healing an epoch whose cap filled, when the epoch before it didn't.
pub(super) const HEAL_BASE_MS: u64 = 60 * 1000;
/// Longest delay: one forced commit an hour, however long the flooding goes on.
pub(super) const HEAL_MAX_MS: u64 = 64 * HEAL_BASE_MS;
/// Added per member ranked before me, so one member heals rather than all of them.
pub(super) const HEAL_STAGGER_MS: u64 = 30 * 1000;
/// Ranks past this one share its delay.
const MAX_RANK: u64 = 8;

/// How long after the cap filled the member at `rank` heals, after `streak` epochs in a
/// row that ended with a full cap.
pub(super) fn heal_delay(streak: u32, rank: u64) -> u64 {
    let base = HEAL_BASE_MS.saturating_mul(1 << streak.min(6));
    base.min(HEAL_MAX_MS) + rank.min(MAX_RANK) * HEAL_STAGGER_MS
}

/// The record for the channel `gid`, counting `mb`. A record for an earlier mailbox is
/// rolled over: its epoch is over.
fn flood_at<'a>(floods: &'a mut Vec<JoinFlood>, gid: &[u8], mb: &MailboxId) -> &'a mut JoinFlood {
    let i = match floods.iter().position(|f| f.group.0 == gid) {
        Some(i) => i,
        None => {
            floods.push(JoinFlood {
                group: B64(gid.to_vec()),
                mailbox: *mb,
                rejected: 0,
                full_ms: 0,
                streak: 0,
            });
            floods.len() - 1
        }
    };
    let f = &mut floods[i];
    if f.mailbox != *mb {
        f.streak = if f.full_ms != 0 { f.streak.saturating_add(1) } else { 0 };
        f.mailbox = *mb;
        f.rejected = 0;
        f.full_ms = 0;
    }
    f
}

impl Engine {
    /// I rejected an entry of `g`'s current epoch mailbox `mb`. Counts toward the epoch's
    /// join cap in channels.
    pub(super) fn note_rejected(&mut self, g: &GroupRef, mb: &MailboxId) {
        let GroupRef::Channel(net, _) = g else { return };
        let Ok(gid) = self.grec(g).map(|r| r.group_id.0.clone()) else {
            return;
        };
        let now = now_ms();
        let Ok(n) = self.net_mut(*net) else { return };
        let f = flood_at(&mut n.join_floods, &gid, mb);
        f.rejected = f.rejected.saturating_add(1);
        if u64::from(f.rejected) >= MAX_JOINS_PER_MAILBOX && f.full_ms == 0 {
            f.full_ms = now;
        }
        self.dirty = true;
    }

    /// After each poll of a network: move each open channel of mine whose current epoch's
    /// join cap filled up, once its delay ran out, to a fresh epoch with an update commit.
    pub(super) async fn join_cap_upkeep(&mut self, net: NetworkId) -> Result<()> {
        let n = self.net(net)?;
        if n.network_secret.is_none() || !n.bootstrapped || n.join_floods.is_empty() {
            return Ok(());
        }
        let me = n.my_member;
        let open: Vec<(GroupRef, Vec<u8>)> = self.gossiped_groups(net)?.into_iter().skip(1).collect();
        let floods = &mut self.net_mut(net)?.join_floods;
        floods.retain(|f| open.iter().any(|(_, gid)| *gid == f.group.0));
        let now = now_ms();
        let mut due: Vec<(GroupRef, u64)> = Vec::new();
        for (g, gid) in open {
            if !self.net(net)?.join_floods.iter().any(|f| f.group.0 == gid) {
                continue;
            }
            let mb = self.grec(&g)?.cur.mailbox;
            let grp = self.load_gref(&g)?;
            let mut ids = member_ids(&grp);
            ids.sort();
            ids.dedup();
            let rank = ids.iter().position(|m| *m == me).unwrap_or(0) as u64;
            let floods = &mut self.net_mut(net)?.join_floods;
            let f = flood_at(floods, &gid, &mb);
            if f.full_ms == 0 {
                if f.streak == 0 && f.rejected == 0 {
                    floods.retain(|f| f.group.0 != gid);
                }
                continue;
            }
            if now.saturating_sub(f.full_ms) >= heal_delay(f.streak, rank) {
                due.push((g, grp.epoch().as_u64()));
            }
        }
        self.dirty = true;
        for (g, epoch) in due {
            let r = self
                .commit_with(&g, move |grp, p, s| {
                    // Someone else healed it, or the channel moved on anyway.
                    if grp.epoch().as_u64() != epoch {
                        return Ok(None);
                    }
                    let params = LeafNodeParameters::builder()
                        .with_capabilities(capabilities(&[]))
                        .build();
                    let b = grp.self_update(p, s, params).map_err(mls)?;
                    Ok(Some((b.commit().clone(), None)))
                })
                .await;
            if let Err(e) = r {
                self.report(Some(g.buffer()), &e);
            }
        }
        Ok(())
    }
}
