//! Cross-group epoch gossip (SPEC §8.11, issue #8). A child module of `engine` so it can
//! reach the engine's private state.
//!
//! A server that forks a group (shows members different commits) or withholds a commit
//! keeps each side in its own epoch mailbox, so nothing said inside the group reaches the
//! other side. Another group the same members share does. Each member says, in the network
//! group, the epoch and the start of the epoch authenticator of each open channel it's in,
//! and in each open channel the network group's. A member at the same epoch with a
//! different authenticator, or still short of that epoch after a grace period, is warned in
//! the group's buffer.
//!
//! Only the network group and open channels take part in that. Every network member can
//! already see who is in an open channel; saying so for a secret or invite-only channel or
//! a query would tell every network member who shares it (§13.1). A secret or invite-only
//! channel is compared pairwise instead: I tell up to [`PAIR_PEERS`] of its other members,
//! each inside the query I already share with them. Both of us are in the channel, so
//! nobody learns anything they didn't know. Queries themselves aren't covered: no group
//! other than the query itself holds just the two of us.

use rainshadow_proto::app::{EPOCH_AUTH_PREFIX, EpochSeen, MAX_EPOCH_CLAIMS};

use super::*;
use crate::store::EpochClaim;

/// A claim for an epoch I haven't reached waits this long; then I warn that I'm behind.
pub(super) const BEHIND_GRACE_MS: u64 = 5 * 60 * 1000;
/// Recent epochs remembered per group, to check claims about an epoch I have since left.
const KEEP_EPOCHS: usize = 8;
/// Claims waiting per network.
const MAX_PENDING: usize = 256;
/// Warnings remembered per network, so each is given once.
const MAX_WARNED: usize = 64;
/// Most members I compare each secret or invite-only channel with, pairwise.
pub(super) const PAIR_PEERS: usize = 3;

/// The start of `grp`'s epoch authenticator.
fn auth_prefix(grp: &MlsGroup) -> [u8; EPOCH_AUTH_PREFIX] {
    let mut out = [0; EPOCH_AUTH_PREFIX];
    let a = grp.epoch_authenticator().as_slice();
    let n = a.len().min(EPOCH_AUTH_PREFIX);
    out[..n].copy_from_slice(&a[..n]);
    out
}

/// A gossiped group as I see it now.
struct At {
    g: GroupRef,
    gid: Vec<u8>,
    epoch: u64,
    auth: [u8; EPOCH_AUTH_PREFIX],
}

impl Engine {
    /// The groups of `net` whose epochs I gossip, with their group IDs: the network group
    /// first, then each channel of mine that is listed and open (not invite-only by the
    /// directory or by its lock). Never secret channels, queries or the devices group.
    pub(super) fn gossiped_groups(&self, net: NetworkId) -> Result<Vec<(GroupRef, Vec<u8>)>> {
        let n = self.net(net)?;
        let mut out = vec![(GroupRef::Network(net), n.group.group_id.0.clone())];
        for c in n.channels.iter().filter(|c| !c.closed) {
            let gid = &c.group.group_id.0;
            if self.dir_entry(net, gid).is_none() || self.dir_meta(net, gid).invite_only {
                continue;
            }
            let g = GroupRef::Channel(net, cid(c));
            if self.load_gref(&g).is_ok_and(|grp| !invite_locked(grp.extensions())) {
                out.push((g, gid.clone()));
            }
        }
        Ok(out)
    }

    /// My channels of `net` that [`Self::gossiped_groups`] leaves out (secret and
    /// invite-only ones), with their group IDs: compared pairwise in queries.
    pub(super) fn paired_groups(
        &self,
        net: NetworkId,
        gossiped: &[(GroupRef, Vec<u8>)],
    ) -> Result<Vec<(GroupRef, Vec<u8>)>> {
        Ok(self
            .net(net)?
            .channels
            .iter()
            .filter(|c| !gossiped.iter().any(|(_, gid)| *gid == c.group.group_id.0))
            .map(|c| (GroupRef::Channel(net, cid(c)), c.group.group_id.0.clone()))
            .collect())
    }

    /// `EpochSeen` from `from` in `g`. Keeps the entries `g` may carry (open channels of
    /// mine in the network group, the network group in an open channel, and in a query a
    /// secret or invite-only channel of mine that `from` is in too) for the check after the
    /// poll pass's syncs; drops the rest.
    pub(super) fn hear_epochs(&mut self, g: &GroupRef, from: MemberId, claims: Vec<EpochSeen>) {
        let net = g.net();
        let Ok(groups) = self.gossiped_groups(net) else {
            return;
        };
        let allowed: Vec<Vec<u8>> = match g {
            GroupRef::Network(_) => groups[1..].iter().map(|(_, gid)| gid.clone()).collect(),
            GroupRef::Query(..) => {
                let Ok(paired) = self.paired_groups(net, &groups) else {
                    return;
                };
                paired
                    .into_iter()
                    .filter(|(c, _)| self.load_gref(c).is_ok_and(|grp| member_ids(&grp).contains(&from)))
                    .map(|(_, gid)| gid)
                    .collect()
            }
            _ if groups.iter().any(|(x, _)| x == g) => vec![groups[0].1.clone()],
            _ => return, // a secret or invite-only channel, a devices group
        };
        let now = now_ms();
        let Ok(n) = self.net_mut(net) else {
            return;
        };
        let pending = &mut n.epoch_gossip.pending;
        for c in claims.into_iter().take(MAX_EPOCH_CLAIMS) {
            if !allowed.contains(&c.group)
                || pending
                    .iter()
                    .any(|p| p.group.0 == c.group && p.epoch == c.epoch && p.auth == c.auth)
            {
                continue;
            }
            if pending.len() >= MAX_PENDING {
                pending.remove(0);
            }
            pending.push(EpochClaim {
                group: B64(c.group),
                epoch: c.epoch,
                auth: c.auth,
                from,
                heard_ms: now,
            });
        }
        self.dirty = true;
    }

    /// After each poll of a network (SPEC §8.11): note where my gossiped groups are, check
    /// the claims I heard, and tell the other side about each group that moved to a new
    /// epoch since I last did (secret and invite-only channels: the peers of
    /// [`Self::pair_gossip`]).
    pub(super) async fn epoch_gossip_upkeep(&mut self, net: NetworkId) -> Result<()> {
        let n = self.net(net)?;
        if n.network_secret.is_none() || !n.bootstrapped {
            return Ok(());
        }
        let gossiped = self.gossiped_groups(net)?;
        let paired = self.paired_groups(net, &gossiped)?;
        let open = gossiped.len();
        let mut at: Vec<At> = Vec::new();
        for (g, gid) in gossiped.into_iter().chain(paired) {
            let grp = self.load_gref(&g)?;
            let (epoch, auth) = (grp.epoch().as_u64(), auth_prefix(&grp));
            at.push(At { g, gid, epoch, auth });
        }
        {
            let eg = &mut self.net_mut(net)?.epoch_gossip;
            let before = (eg.seen.len(), eg.said.len());
            eg.seen.retain(|(gid, ..)| at.iter().any(|a| a.gid == gid.0));
            eg.said.retain(|(gid, _)| at.iter().any(|a| a.gid == gid.0));
            let mut changed = before != (eg.seen.len(), eg.said.len());
            for a in &at {
                if eg.seen.iter().any(|(gid, e, _)| gid.0 == a.gid && *e == a.epoch) {
                    continue;
                }
                eg.seen.push((B64(a.gid.clone()), a.epoch, a.auth));
                if eg.seen.iter().filter(|(gid, ..)| gid.0 == a.gid).count() > KEEP_EPOCHS
                    && let Some(i) = eg.seen.iter().position(|(gid, ..)| gid.0 == a.gid)
                {
                    eg.seen.remove(i);
                }
                changed = true;
            }
            if changed {
                self.dirty = true;
            }
        }
        self.check_epoch_claims(net, &at);

        let said = |e: &Engine, gid: &[u8]| -> Option<u64> {
            e.net(net)
                .ok()?
                .epoch_gossip
                .said
                .iter()
                .find(|(x, _)| x.0 == gid)
                .map(|(_, ep)| *ep)
        };
        let fresh = |e: &Engine, a: &At| said(e, &a.gid).is_none_or(|s| s < a.epoch);
        let seen = |a: &At| EpochSeen {
            group: a.gid.clone(),
            epoch: a.epoch,
            auth: a.auth,
        };
        let (at, paired) = at.split_at(open);
        let (network, channels) = at.split_first().expect("the network group comes first");
        let chans: Vec<&At> = channels.iter().filter(|a| fresh(self, a)).collect();
        for batch in chans.chunks(MAX_EPOCH_CLAIMS) {
            let body = AppBody::EpochSeen(batch.iter().map(|a| seen(a)).collect());
            self.send_app(&GroupRef::Network(net), body).await?;
            self.mark_said(net, batch.iter().map(|a| (&a.gid, a.epoch)));
        }
        if fresh(self, network) && !channels.is_empty() {
            for a in channels {
                let body = AppBody::EpochSeen(vec![seen(network)]);
                if let Err(e) = self.send_app(&a.g, body).await {
                    self.report(Some(a.g.buffer()), &e);
                }
            }
            self.mark_said(net, [(&network.gid, network.epoch)]);
        }
        self.pair_gossip(net, paired).await
    }

    /// Tell up to [`PAIR_PEERS`] other members of each secret or invite-only channel in
    /// `paired` where I am in it, each in the query I share with them, when it moved to a
    /// new epoch since I last told them. No query is opened for this: members I have no
    /// query with aren't told.
    async fn pair_gossip(&mut self, net: NetworkId, paired: &[At]) -> Result<()> {
        let me = self.my_member(net)?;
        let queries: Vec<MemberId> = self.net(net)?.queries.iter().map(|q| q.peer).collect();
        {
            let ps = &mut self.net_mut(net)?.epoch_gossip.pair_said;
            let before = ps.len();
            ps.retain(|(p, gid, _)| queries.contains(p) && paired.iter().any(|a| a.gid == gid.0));
            if ps.len() != before {
                self.dirty = true;
            }
        }
        let mut to: Vec<(MemberId, Vec<&At>)> = Vec::new();
        for a in paired {
            let mut peers = member_ids(&self.load_gref(&a.g)?);
            peers.sort();
            peers.dedup();
            let peers = peers.into_iter().filter(|p| *p != me && queries.contains(p));
            for p in peers.take(PAIR_PEERS) {
                let told = self.net(net)?.epoch_gossip.pair_said.iter().any(|(x, gid, e)| {
                    *x == p && gid.0 == a.gid && *e >= a.epoch
                });
                if told {
                    continue;
                }
                match to.iter_mut().find(|(x, _)| *x == p) {
                    Some((_, list)) => list.push(a),
                    None => to.push((p, vec![a])),
                }
            }
        }
        for (p, list) in to {
            let q = GroupRef::Query(net, p);
            for batch in list.chunks(MAX_EPOCH_CLAIMS) {
                let body = AppBody::EpochSeen(
                    batch
                        .iter()
                        .map(|a| EpochSeen {
                            group: a.gid.clone(),
                            epoch: a.epoch,
                            auth: a.auth,
                        })
                        .collect(),
                );
                if let Err(e) = self.send_app(&q, body).await {
                    self.report(Some(q.buffer()), &e);
                    break;
                }
                let ps = &mut self.net_mut(net)?.epoch_gossip.pair_said;
                for a in batch {
                    ps.retain(|(x, gid, _)| !(*x == p && gid.0 == a.gid));
                    ps.push((p, B64(a.gid.clone()), a.epoch));
                }
                self.dirty = true;
            }
        }
        Ok(())
    }

    fn mark_said<'a>(&mut self, net: NetworkId, groups: impl IntoIterator<Item = (&'a Vec<u8>, u64)>) {
        let Ok(n) = self.net_mut(net) else { return };
        for (gid, epoch) in groups {
            let said = &mut n.epoch_gossip.said;
            said.retain(|(x, _)| x.0 != *gid);
            said.push((B64(gid.clone()), epoch));
        }
        self.dirty = true;
    }

    /// Compare each claim with my own view: same epoch, or one I passed and remember, must
    /// have the same authenticator; one I haven't reached waits [`BEHIND_GRACE_MS`]. Claims
    /// about groups I'm no longer in (or that stopped being open) are dropped.
    fn check_epoch_claims(&mut self, net: NetworkId, at: &[At]) {
        let now = now_ms();
        let Ok(n) = self.net_mut(net) else { return };
        let eg = &mut n.epoch_gossip;
        if eg.pending.is_empty() {
            return;
        }
        let mut warn: Vec<(GroupRef, EpochClaim, bool)> = Vec::new();
        let mut keep = Vec::new();
        for c in std::mem::take(&mut eg.pending) {
            let Some(a) = at.iter().find(|a| a.gid == c.group.0) else {
                continue;
            };
            if c.epoch == a.epoch {
                if c.auth != a.auth {
                    warn.push((a.g.clone(), c, false));
                }
            } else if c.epoch < a.epoch {
                let mine = eg.seen.iter().find(|(gid, e, _)| gid.0 == a.gid && *e == c.epoch);
                if mine.is_some_and(|(_, _, auth)| *auth != c.auth) {
                    warn.push((a.g.clone(), c, false));
                }
            } else if now.saturating_sub(c.heard_ms) >= BEHIND_GRACE_MS {
                warn.push((a.g.clone(), c, true));
            } else {
                keep.push(c);
            }
        }
        eg.pending = keep;
        self.dirty = true;
        for (g, c, behind) in warn {
            self.warn_diverged(&g, &c, behind);
        }
    }

    /// Tell the user that `c` disagrees with what this device sees of `g` (`behind`: it
    /// never reached `c`'s epoch). Once per group and epoch.
    fn warn_diverged(&mut self, g: &GroupRef, c: &EpochClaim, behind: bool) {
        let net = g.net();
        let Ok(n) = self.net_mut(net) else { return };
        let warned = &mut n.epoch_gossip.warned;
        if warned.iter().any(|(gid, e)| *gid == c.group && *e == c.epoch) {
            return;
        }
        if warned.len() >= MAX_WARNED {
            warned.remove(0);
        }
        warned.push((c.group.clone(), c.epoch));
        let me = n.my_member;
        let who = if c.from == me {
            "your other device".to_string()
        } else {
            self.display_nick(net, &c.from)
        };
        let where_ = self.where_name(g);
        let text = if behind {
            format!(
                "{who} is at a later state of {where_} that this device hasn't seen after {} minutes: \
                 the server may be withholding messages or showing members different histories of {where_}",
                BEHIND_GRACE_MS / 60_000
            )
        } else {
            format!(
                "{who} sees a different history of {where_} than this device does: \
                 the server may be showing members different histories of {where_}"
            )
        };
        let b = g.buffer();
        self.notice(&b, "!!", text.clone());
        self.emit(Event::Error {
            buffer: Some(b),
            text,
        });
    }
}
