//! Commit and membership authorization (SPEC §8.4a). The server can't enforce anything, so
//! every client checks every commit before merging it. The rules here are pure functions
//! over a [`CommitSummary`] built from OpenMLS's staged commit, so they are unit-testable
//! and, given the same log, give the same answer on every honest client (a commit that one
//! client merges and another rejects would fork the group).

use std::collections::HashMap;

use rainshadow_proto::ids::MemberId;
use rainshadow_proto::recovery::RecoveryAuth;

/// A leaf as rainshadow sees it: the member ID from its BasicCredential plus its signature key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LeafId {
    pub member: MemberId,
    pub sig: Vec<u8>,
}

/// Which kind of group a commit is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Network,
    Channel,
    Query,
    /// A member's own devices (SPEC §3.2): every leaf is the same member.
    Devices,
}

#[derive(Clone, Debug)]
pub(crate) enum Committer {
    /// An existing member (their leaf *before* the commit).
    Member(LeafId),
    /// An external joiner (their new leaf).
    External(LeafId),
}

#[derive(Clone, Debug)]
pub(crate) enum Prop {
    Add(LeafId),
    /// `proposer` is who sent the proposal (the committer for inline proposals);
    /// `None` means the external committer.
    Remove {
        removed: LeafId,
        proposer: Option<LeafId>,
    },
    SelfRemove,
    ExternalInit,
    /// A GroupContextExtensions proposal that only sets (`true`) or lifts (`false`) the
    /// invite-only lock of a channel and keeps its label byte-identical (SPEC §8.1a).
    InviteOnly(bool),
    /// Update / PSK / ReInit / custom, and any other GroupContextExtensions: never used by
    /// rainshadow.
    Forbidden(&'static str),
}

#[derive(Clone, Debug)]
pub(crate) struct CommitSummary {
    pub committer: Committer,
    pub props: Vec<Prop>,
    /// The committer's new leaf from the update path, if the commit has a path.
    pub path_leaf: Option<LeafId>,
    /// Leaves of the group before the commit.
    pub members_before: Vec<LeafId>,
    /// Did the group carry the invite-only lock before the commit (SPEC §8.1a)?
    pub locked_before: bool,
}

/// Shared state the rules depend on. Must be identical on all honest clients for a given
/// log position: ops come from the network log, the creator from the network directory,
/// and the binding from the network group's leaves.
pub(crate) struct Ctx<'a> {
    pub kind: Kind,
    pub ops: &'a [MemberId],
    /// Channels only: the creator from the directory entry bound to this group.
    pub channel_creator: Option<MemberId>,
    /// Channels and queries: member ID → signature key of current network members.
    pub binding: Option<&'a Binding>,
    /// Network only: member IDs that left or were removed (SPEC §7.3). From the network
    /// log, or the inviter's `FormerMembersSnapshot` for members who joined later.
    pub former_members: &'a [MemberId],
    /// Network only: account recovery (SPEC §3.3). Members whose binding has gating on,
    /// and the verified, unused permissions from the log.
    pub recovery: Recovery<'a>,
}

/// Recovery state at this log position (SPEC §3.3), from the network log.
#[derive(Clone, Copy, Default)]
pub(crate) struct Recovery<'a> {
    /// Members whose binding has gating on: their devices can't remove each other without a
    /// signed `Unlink`.
    pub gated: &'a [MemberId],
    /// Permissions signed by members' recovery keys, verified when read, not yet used.
    pub auths: &'a [RecoveryAuth],
}

impl Recovery<'_> {
    fn gated(&self, m: &MemberId) -> bool {
        self.gated.contains(m)
    }

    fn unlinks(&self, m: &MemberId, key: &[u8]) -> bool {
        self.auths.iter().any(|a| a.member == *m && a.unlinks(key))
    }

    fn rejoins(&self, m: &MemberId, key: &[u8]) -> bool {
        self.auths.iter().any(|a| a.member == *m && a.rejoins(key))
    }

    /// Is there a rejoin permission for any key of `m`?
    fn has_rejoin(&self, m: &MemberId) -> bool {
        self.auths
            .iter()
            .any(|a| a.member == *m && matches!(a.action, rainshadow_proto::recovery::RecoveryAction::Rejoin { .. }))
    }
}

/// member ID → signature keys of that member's devices, from the network group's leaves
/// (the root of identity). A member has one leaf per device (SPEC §3.2).
pub(crate) type Binding = HashMap<MemberId, Vec<Vec<u8>>>;

/// Build a binding from network leaves.
pub(crate) fn binding_from(leaves: &[LeafId]) -> Binding {
    let mut b: Binding = HashMap::new();
    for l in leaves {
        let keys = b.entry(l.member).or_default();
        if !keys.contains(&l.sig) {
            keys.push(l.sig.clone());
        }
    }
    b
}

/// Result of checking a leaf against the network binding.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Bound {
    Yes,
    /// The member ID is a network member, but with another key: an impostor, or a device
    /// that was removed.
    WrongKey,
    /// Not (yet) a network member as far as we know.
    Unknown,
}

pub(crate) fn bound(b: &Binding, l: &LeafId) -> Bound {
    match b.get(&l.member) {
        Some(k) if k.contains(&l.sig) => Bound::Yes,
        Some(_) => Bound::WrongKey,
        None => Bound::Unknown,
    }
}

/// Why a commit was rejected.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Reject(pub String);

fn no(s: impl Into<String>) -> Result<(), Reject> {
    Err(Reject(s.into()))
}

fn require_bound(ctx: &Ctx, l: &LeafId, what: &str) -> Result<(), Reject> {
    match ctx.binding {
        None => Ok(()),
        Some(b) => match bound(b, l) {
            Bound::Yes => Ok(()),
            Bound::WrongKey => no(format!("{what}: key does not match the network member")),
            Bound::Unknown => no(format!("{what}: not a network member")),
        },
    }
}

/// May `who` remove other members of this group?
fn may_remove_others(ctx: &Ctx, who: &MemberId) -> bool {
    match ctx.kind {
        Kind::Network => ctx.ops.contains(who),
        Kind::Channel => ctx.ops.contains(who) || ctx.channel_creator.as_ref() == Some(who),
        Kind::Query | Kind::Devices => false,
    }
}

/// Cascade (SPEC §7.4): outside the network group, anyone may remove a leaf that is no
/// longer bound: its member left the network, or that device was removed (§3.2). Every
/// member can check that against the same network log (§8.5).
fn left_network(ctx: &Ctx, l: &LeafId) -> bool {
    ctx.kind != Kind::Network && ctx.binding.is_some_and(|b| bound(b, l) != Bound::Yes)
}

/// Check a commit against SPEC §8.4a. `Ok(())` means honest clients merge it.
pub(crate) fn check_commit(ctx: &Ctx, s: &CommitSummary) -> Result<(), Reject> {
    let mut removed: Vec<&LeafId> = Vec::new();
    let mut added: Vec<&LeafId> = Vec::new();
    // Members readmitted by a recovery permission in this commit, and members whose
    // leaves were removed on the strength of one (SPEC §3.3).
    let mut rejoins: Vec<MemberId> = Vec::new();
    let mut rejoin_removes: Vec<MemberId> = Vec::new();
    match &s.committer {
        Committer::External(j) => {
            if ctx.kind != Kind::Channel {
                return no("external commits are only allowed for open channels");
            }
            // The lock is part of the group's own state, so every member judges this the
            // same way, whatever it has seen of the directory (SPEC §8.1a).
            if s.locked_before {
                return no("the channel is invite-only: external commits are locked out");
            }
            require_bound(ctx, j, "external joiner")?;
            if s.path_leaf.as_ref() != Some(j) {
                return no("external commit without the joiner's leaf");
            }
            let mut inits = 0;
            for p in &s.props {
                match p {
                    Prop::ExternalInit => inits += 1,
                    // Resync: the joiner may replace its own earlier leaf, nothing else.
                    Prop::Remove { removed: r, .. } if r == j => removed.push(r),
                    Prop::Remove { .. } => {
                        return no("external commit removes someone other than the joiner");
                    }
                    Prop::Add(_) => return no("external commit adds members"),
                    Prop::SelfRemove => return no("external commit carries a self-remove"),
                    Prop::InviteOnly(_) => return no("external commit changes the invite-only lock"),
                    Prop::Forbidden(k) => return no(format!("external commit carries {k}")),
                }
            }
            if inits != 1 {
                return no("external commit without exactly one ExternalInit");
            }
            added.push(j);
        }
        Committer::Member(c) => {
            if let Some(pl) = &s.path_leaf
                && pl != c
            {
                return no("commit changes the committer's credential or signature key");
            }
            for p in &s.props {
                match p {
                    Prop::Add(l) => {
                        match ctx.kind {
                            // Only the creating commit: the creator alone adds the peer.
                            // The creating commit (the lone creator adds the peer's devices),
                            // or a member adding another device of its own (§3.2). The
                            // two-member rule is checked below.
                            Kind::Query => {
                                let creating = s.members_before.len() == 1 && s.members_before[0] == *c;
                                let sibling = l.member == c.member;
                                if !creating && !sibling {
                                    return no("queries never add members after creation");
                                }
                                require_bound(ctx, l, "query peer")?;
                            }
                            // Ops add new members; a member adds devices of its own; anyone
                            // readmits a member whose recovery key signed for this very leaf
                            // (SPEC §3.3), which the end of this function holds to removing
                            // every other leaf of theirs.
                            Kind::Network => {
                                let sibling = l.member == c.member;
                                if ctx.recovery.rejoins(&l.member, &l.sig) {
                                    if sibling {
                                        return no("a member can't recover its own identity from a device that still has it");
                                    }
                                    if rejoins.contains(&l.member) {
                                        return no("member ID would appear twice");
                                    }
                                    rejoins.push(l.member);
                                    added.push(l);
                                    continue;
                                }
                                if !ctx.ops.contains(&c.member) && !sibling {
                                    return no("only ops may add members to the network");
                                }
                                let existing = s.members_before.iter().any(|m| m.member == l.member);
                                if existing && !sibling {
                                    return no("only a member's own device may add another device of theirs");
                                }
                                // A member ID that left stays gone: a new leaf under it would
                                // inherit the old member's nick, messages (`Edit`), reactions
                                // and read marks. Nobody is both a former and a current
                                // member, so `sibling` can't hold here.
                                if ctx.former_members.contains(&l.member) {
                                    return no("member ID belongs to a former member of the network");
                                }
                                // An op adds a new member with one device; more come by linking.
                                if !sibling && added.iter().any(|a| a.member == l.member) {
                                    return no("member ID would appear twice");
                                }
                            }
                            Kind::Channel => require_bound(ctx, l, "added member")?,
                            Kind::Devices => {
                                if l.member != c.member {
                                    return no("a devices group holds one member's devices only");
                                }
                                require_bound(ctx, l, "added device")?;
                            }
                        }
                        added.push(l);
                    }
                    Prop::Remove { removed: r, proposer } => {
                        let by = proposer.as_ref().unwrap_or(c);
                        // Removing yourself, or another device of your own (SPEC §3.2).
                        let own = by.member == r.member;
                        // Recovery (SPEC §3.3): a member's recovery key signed for a new
                        // leaf of theirs; the committer takes every other leaf out with it.
                        let recovering = ctx.kind == Kind::Network && ctx.recovery.has_rejoin(&r.member);
                        if recovering && by != r {
                            rejoin_removes.push(r.member);
                        } else if own && by != r && ctx.kind == Kind::Network && ctx.recovery.gated(&r.member) {
                            // One of the member's devices removing another while gating is
                            // on: only with the recovery key's say-so.
                            if !ctx.recovery.unlinks(&r.member, &r.sig) {
                                return no("removing one of this member's devices needs their recovery key");
                            }
                        } else if !own && !may_remove_others(ctx, &by.member) && !left_network(ctx, r) {
                            return no("not allowed to remove other members");
                        }
                        removed.push(r);
                    }
                    Prop::SelfRemove => {}
                    // The same people who may kick in a channel: its creator and network ops
                    // (SPEC §8.1a, §8.4a). Not the cascade exception: that is about leaves.
                    Prop::InviteOnly(lock) => {
                        if ctx.kind != Kind::Channel || !may_remove_others(ctx, &c.member) {
                            let what = if *lock { "lock" } else { "unlock" };
                            return no(format!("only the channel's creator or an op may {what} it"));
                        }
                    }
                    Prop::ExternalInit => return no("ExternalInit in a member commit"),
                    Prop::Forbidden(k) => return no(format!("commit carries {k}")),
                }
            }
        }
    }
    // A recovery (SPEC §3.3) is all or nothing: the readmitted leaf comes in and every
    // other leaf of that member goes, in the one commit, so whoever held the identity
    // loses it the moment its owner gets it back.
    for m in &rejoin_removes {
        if !rejoins.contains(m) {
            return no("a recovery permission only removes devices alongside the recovering leaf");
        }
    }
    for m in &rejoins {
        let left_behind = s
            .members_before
            .iter()
            .any(|l| l.member == *m && !removed.contains(&l));
        if left_behind {
            return no("a recovery must remove every other device of the member");
        }
    }
    // No signature key may end up on two leaves (a device is one leaf).
    let after: Vec<&LeafId> = s
        .members_before
        .iter()
        .filter(|m| !removed.contains(m))
        .chain(added.iter().copied())
        .collect();
    for (i, a) in after.iter().enumerate() {
        if after[..i].iter().any(|b| b.sig == a.sig) {
            return no("a signature key would appear twice");
        }
    }
    let mut ids: Vec<MemberId> = after.iter().map(|l| l.member).collect();
    ids.sort();
    ids.dedup();
    match ctx.kind {
        Kind::Query if ids.len() > 2 => return no("a query is between two members"),
        Kind::Devices if ids.len() > 1 => return no("a devices group holds one member's devices only"),
        _ => {}
    }
    Ok(())
}

/// May a received standalone proposal be stored (and later auto-committed)? Only
/// self-removes (`/part`): everything else would let any member make honest clients
/// commit changes on their behalf.
pub(crate) fn proposal_ok(p: &Prop, proposer: &LeafId) -> bool {
    match p {
        Prop::SelfRemove => true,
        Prop::Remove { removed, .. } => removed == proposer,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaf(n: u8) -> LeafId {
        LeafId {
            member: MemberId([n; 16]),
            sig: vec![n; 32],
        }
    }

    fn evil(n: u8, key: u8) -> LeafId {
        LeafId {
            member: MemberId([n; 16]),
            sig: vec![key; 32],
        }
    }

    struct T {
        ops: Vec<MemberId>,
        binding: Binding,
        former: Vec<MemberId>,
        gated: Vec<MemberId>,
        auths: Vec<RecoveryAuth>,
    }

    fn t() -> T {
        T {
            ops: vec![leaf(1).member],
            binding: binding_from(&[leaf(1), leaf(2), leaf(3), leaf(4)]),
            former: vec![],
            gated: vec![],
            auths: vec![],
        }
    }

    impl T {
        fn ctx(&self, kind: Kind, creator: Option<u8>) -> Ctx<'_> {
            Ctx {
                kind,
                ops: &self.ops,
                channel_creator: creator.map(|c| leaf(c).member),
                binding: (kind != Kind::Network).then_some(&self.binding),
                former_members: &self.former,
                recovery: Recovery {
                    gated: &self.gated,
                    auths: &self.auths,
                },
            }
        }

        /// A recovery permission for member `n`, signed by a throwaway key (the policy
        /// trusts the engine to have verified it).
        fn auth(&mut self, n: u8, action: rainshadow_proto::recovery::RecoveryAction) {
            let k = rainshadow_proto::recovery::NetworkKey::generate();
            self.auths.push(k.authorize(leaf(n).member, action));
        }
    }

    fn member_commit(c: LeafId, props: Vec<Prop>, before: Vec<LeafId>) -> CommitSummary {
        CommitSummary {
            path_leaf: Some(c.clone()),
            committer: Committer::Member(c),
            props,
            members_before: before,
            locked_before: false,
        }
    }

    fn external(j: LeafId, props: Vec<Prop>, before: Vec<LeafId>) -> CommitSummary {
        CommitSummary {
            path_leaf: Some(j.clone()),
            committer: Committer::External(j),
            props,
            members_before: before,
            locked_before: false,
        }
    }

    /// C2: an external joiner may not remove anyone but its own old leaf.
    #[test]
    fn c2_external_commit_cannot_remove_others() {
        let t = t();
        let ctx = t.ctx(Kind::Channel, Some(2));
        let before = vec![leaf(2), leaf(3)];
        let s = external(
            leaf(4),
            vec![
                Prop::ExternalInit,
                Prop::Remove {
                    removed: leaf(2),
                    proposer: None,
                },
                Prop::Remove {
                    removed: leaf(3),
                    proposer: None,
                },
            ],
            before.clone(),
        );
        assert!(check_commit(&ctx, &s).is_err());
        // Plain join and resync are fine.
        let ok = external(leaf(4), vec![Prop::ExternalInit], before.clone());
        assert_eq!(check_commit(&ctx, &ok), Ok(()));
        let mut b2 = before.clone();
        b2.push(leaf(4));
        let resync = external(
            leaf(4),
            vec![
                Prop::ExternalInit,
                Prop::Remove {
                    removed: leaf(4),
                    proposer: None,
                },
            ],
            b2,
        );
        assert_eq!(check_commit(&ctx, &resync), Ok(()));
    }

    #[test]
    fn c2_external_commit_rejects_psk_gce_and_adds() {
        let t = t();
        let ctx = t.ctx(Kind::Channel, None);
        for p in [
            Prop::Forbidden("PSK"),
            Prop::Forbidden("GroupContextExtensions"),
            Prop::Add(leaf(3)),
        ] {
            let s = external(leaf(4), vec![Prop::ExternalInit, p], vec![leaf(2)]);
            assert!(check_commit(&ctx, &s).is_err());
        }
        // ...and is never allowed into networks or queries.
        for kind in [Kind::Network, Kind::Query] {
            let s = external(leaf(4), vec![Prop::ExternalInit], vec![leaf(2)]);
            assert!(check_commit(&t.ctx(kind, None), &s).is_err());
        }
    }

    /// C1c: an external joiner must be the network member it claims to be.
    #[test]
    fn c1_external_joiner_must_be_bound() {
        let t = t();
        let ctx = t.ctx(Kind::Channel, None);
        let impostor = evil(2, 99);
        let s = external(impostor, vec![Prop::ExternalInit], vec![leaf(3)]);
        assert_eq!(
            check_commit(&ctx, &s),
            Err(Reject("external joiner: key does not match the network member".into()))
        );
        let stranger = leaf(9);
        let s = external(stranger, vec![Prop::ExternalInit], vec![leaf(3)]);
        assert!(check_commit(&ctx, &s).is_err());
    }

    /// C1d: a member can't rewrite its own leaf to another identity or key.
    #[test]
    fn c1_update_path_cannot_change_identity() {
        let t = t();
        for kind in [Kind::Network, Kind::Channel, Kind::Query] {
            let mut s = member_commit(leaf(2), vec![], vec![leaf(1), leaf(2)]);
            s.path_leaf = Some(evil(1, 2));
            assert!(check_commit(&t.ctx(kind, None), &s).is_err());
            s.path_leaf = Some(evil(2, 77));
            assert!(check_commit(&t.ctx(kind, None), &s).is_err());
        }
    }

    /// H1 / H5: only ops add to the network; never a duplicate member ID.
    #[test]
    fn h1_network_adds_need_op_and_fresh_ids() {
        let t = t();
        let ctx = t.ctx(Kind::Network, None);
        let before = vec![leaf(1), leaf(2), leaf(3)];
        let by_op = member_commit(leaf(1), vec![Prop::Add(leaf(7))], before.clone());
        assert_eq!(check_commit(&ctx, &by_op), Ok(()));
        let by_member = member_commit(leaf(2), vec![Prop::Add(leaf(7))], before.clone());
        assert!(check_commit(&ctx, &by_member).is_err());
        // An op can't add a leaf for someone else's member ID (an impostor device)...
        let dup = member_commit(leaf(1), vec![Prop::Add(evil(2, 50))], before.clone());
        assert!(check_commit(&ctx, &dup).is_err());
        let twice = member_commit(leaf(1), vec![Prop::Add(leaf(7)), Prop::Add(evil(7, 8))], before.clone());
        assert!(check_commit(&ctx, &twice).is_err());
        // ...but any member may add a device of its own (SPEC §3.2), op or not.
        let own = member_commit(leaf(2), vec![Prop::Add(evil(2, 50))], before.clone());
        assert_eq!(check_commit(&ctx, &own), Ok(()));
        let own_op = member_commit(leaf(1), vec![Prop::Add(evil(1, 50))], before.clone());
        assert_eq!(check_commit(&ctx, &own_op), Ok(()));
        // Never a key that is already a leaf.
        let same_key = member_commit(leaf(2), vec![Prop::Add(leaf(2))], before);
        assert!(check_commit(&ctx, &same_key).is_err());
    }

    /// SPEC §7.3, §8.4a: a member ID that left the network can't come back under a new key,
    /// not even by an op's Add (it would inherit the old member's nick and messages). The
    /// list only binds network Adds: channel Adds are judged by the binding.
    #[test]
    fn a_former_member_id_cannot_be_added_again() {
        let mut t = t();
        t.former = vec![leaf(9).member];
        let net = t.ctx(Kind::Network, None);
        let before = vec![leaf(1), leaf(2)];
        let back = member_commit(leaf(1), vec![Prop::Add(evil(9, 50))], before.clone());
        assert_eq!(
            check_commit(&net, &back),
            Err(Reject("member ID belongs to a former member of the network".into()))
        );
        let same_key = member_commit(leaf(1), vec![Prop::Add(leaf(9))], before.clone());
        assert!(check_commit(&net, &same_key).is_err());
        // A fresh ID from the same op is fine; so is the rest of the commit without the Add.
        let fresh = member_commit(leaf(1), vec![Prop::Add(leaf(7))], before);
        assert_eq!(check_commit(&net, &fresh), Ok(()));
    }

    /// SPEC §3.2: devices remove each other; a removed device is cascaded out by anyone.
    #[test]
    fn devices_remove_each_other_and_are_cascaded() {
        let t = t();
        let net = t.ctx(Kind::Network, None);
        let before = vec![leaf(1), leaf(2), evil(2, 20), leaf(3)];
        let rm = |by: LeafId, who: LeafId| {
            member_commit(by, vec![Prop::Remove { removed: who, proposer: None }], before.clone())
        };
        assert_eq!(check_commit(&net, &rm(leaf(2), evil(2, 20))), Ok(()));
        assert!(check_commit(&net, &rm(leaf(3), evil(2, 20))).is_err());
        // In a channel, the binding no longer has device 20: anyone takes it out.
        let ch = t.ctx(Kind::Channel, None);
        let before_ch = vec![leaf(2), evil(2, 20), leaf(3)];
        let s = member_commit(
            leaf(3),
            vec![Prop::Remove { removed: evil(2, 20), proposer: None }],
            before_ch.clone(),
        );
        assert_eq!(check_commit(&ch, &s), Ok(()));
        let s = member_commit(
            leaf(3),
            vec![Prop::Remove { removed: leaf(2), proposer: None }],
            before_ch,
        );
        assert!(check_commit(&ch, &s).is_err());
    }

    /// SPEC §3.2: queries stay between two members, whatever their devices.
    #[test]
    fn queries_take_devices_of_their_two_members() {
        let mut t = t();
        t.binding = binding_from(&[leaf(1), leaf(2), evil(2, 20), leaf(3), evil(3, 30)]);
        let q = t.ctx(Kind::Query, None);
        let create = member_commit(leaf(2), vec![Prop::Add(leaf(3)), Prop::Add(evil(3, 30))], vec![leaf(2)]);
        assert_eq!(check_commit(&q, &create), Ok(()));
        let three = member_commit(leaf(2), vec![Prop::Add(leaf(3)), Prop::Add(leaf(1))], vec![leaf(2)]);
        assert!(check_commit(&q, &three).is_err());
        // Later: my own device, yes; the peer's device or a third member, no.
        let pair = vec![leaf(2), leaf(3)];
        let sib = member_commit(leaf(2), vec![Prop::Add(evil(2, 20))], pair.clone());
        assert_eq!(check_commit(&q, &sib), Ok(()));
        let peer_dev = member_commit(leaf(2), vec![Prop::Add(evil(3, 30))], pair.clone());
        assert!(check_commit(&q, &peer_dev).is_err());
        let other = member_commit(leaf(3), vec![Prop::Add(leaf(1))], pair);
        assert!(check_commit(&q, &other).is_err());
    }

    #[test]
    fn devices_groups_hold_one_member() {
        let mut t = t();
        t.binding = binding_from(&[leaf(1), leaf(2), evil(2, 20)]);
        let d = t.ctx(Kind::Devices, None);
        let ok = member_commit(leaf(2), vec![Prop::Add(evil(2, 20))], vec![leaf(2)]);
        assert_eq!(check_commit(&d, &ok), Ok(()));
        let other = member_commit(leaf(2), vec![Prop::Add(leaf(1))], vec![leaf(2)]);
        assert!(check_commit(&d, &other).is_err());
        let forged = member_commit(leaf(2), vec![Prop::Add(evil(2, 66))], vec![leaf(2)]);
        assert!(check_commit(&d, &forged).is_err());
    }

    /// H1: removing others needs op (network) or op/creator (channel); never in queries.
    #[test]
    fn h1_removals() {
        let t = t();
        let before = vec![leaf(1), leaf(2), leaf(3)];
        let rm = |by: u8, who: u8, proposer: Option<u8>| {
            member_commit(
                leaf(by),
                vec![Prop::Remove {
                    removed: leaf(who),
                    proposer: proposer.map(leaf),
                }],
                before.clone(),
            )
        };
        let net = t.ctx(Kind::Network, None);
        assert!(check_commit(&net, &rm(2, 1, None)).is_err());
        assert_eq!(check_commit(&net, &rm(1, 2, None)), Ok(()));
        // Anyone may commit someone's self-remove proposal...
        assert_eq!(check_commit(&net, &rm(2, 3, Some(3))), Ok(()));
        // ...but not someone else's foreign remove proposal.
        assert!(check_commit(&net, &rm(2, 1, Some(3))).is_err());
        let ch = t.ctx(Kind::Channel, Some(3));
        assert_eq!(check_commit(&ch, &rm(3, 2, None)), Ok(()));
        assert!(check_commit(&ch, &rm(2, 3, None)).is_err());
        let q = t.ctx(Kind::Query, None);
        assert!(check_commit(&q, &rm(2, 3, None)).is_err());
        assert_eq!(check_commit(&q, &rm(2, 3, Some(3))), Ok(()));
    }

    #[test]
    fn channel_adds_must_be_bound_and_queries_add_only_at_creation() {
        let t = t();
        let ch = t.ctx(Kind::Channel, None);
        let before = vec![leaf(2)];
        assert_eq!(
            check_commit(&ch, &member_commit(leaf(2), vec![Prop::Add(leaf(3))], before.clone())),
            Ok(())
        );
        assert!(
            check_commit(&ch, &member_commit(leaf(2), vec![Prop::Add(evil(3, 66))], before.clone()))
                .is_err()
        );
        let q = t.ctx(Kind::Query, None);
        let pair = vec![leaf(2), leaf(4)];
        assert!(check_commit(&q, &member_commit(leaf(2), vec![Prop::Add(leaf(3))], pair)).is_err());
        // ...except the creating commit, by the lone creator, adding one bound peer.
        let create = member_commit(leaf(2), vec![Prop::Add(leaf(3))], vec![leaf(2)]);
        assert_eq!(check_commit(&q, &create), Ok(()));
        let impostor = member_commit(leaf(2), vec![Prop::Add(evil(3, 9))], vec![leaf(2)]);
        assert!(check_commit(&q, &impostor).is_err());
        let two = member_commit(leaf(2), vec![Prop::Add(leaf(3)), Prop::Add(leaf(4))], vec![leaf(2)]);
        assert!(check_commit(&q, &two).is_err(), "three members");
    }

    #[test]
    fn forbidden_proposals_are_rejected() {
        let t = t();
        for k in ["Update", "PSK", "ReInit", "GroupContextExtensions", "custom"] {
            let s = member_commit(leaf(1), vec![Prop::Forbidden(k)], vec![leaf(1)]);
            assert!(check_commit(&t.ctx(Kind::Network, None), &s).is_err(), "{k}");
        }
    }

    /// SPEC §8.1a: the channel's creator or an op sets and lifts the invite-only lock, nobody
    /// else, and only in channels; while it is set, no external commit is accepted, not even
    /// from a bound network member.
    #[test]
    fn the_invite_only_lock_is_for_creators_and_ops_and_stops_external_commits() {
        let t = t();
        let ch = t.ctx(Kind::Channel, Some(2));
        let before = vec![leaf(1), leaf(2), leaf(3)];
        for on in [true, false] {
            for (who, ok) in [(1, true), (2, true), (3, false)] {
                let s = member_commit(leaf(who), vec![Prop::InviteOnly(on)], before.clone());
                assert_eq!(check_commit(&ch, &s).is_ok(), ok, "lock {on} by {who}");
            }
            let s = member_commit(leaf(1), vec![Prop::InviteOnly(on)], vec![leaf(1)]);
            for kind in [Kind::Network, Kind::Query, Kind::Devices] {
                assert!(check_commit(&t.ctx(kind, None), &s).is_err(), "{kind:?}");
            }
        }
        let mut join = external(leaf(4), vec![Prop::ExternalInit], before.clone());
        assert_eq!(check_commit(&ch, &join), Ok(()));
        join.locked_before = true;
        assert!(check_commit(&ch, &join).is_err(), "locked");
        let lift = external(leaf(4), vec![Prop::ExternalInit, Prop::InviteOnly(false)], before);
        assert!(check_commit(&ch, &lift).is_err(), "a joiner can't lift the lock");
        // Members' own commits are unaffected by the lock.
        let mut kick = member_commit(
            leaf(2),
            vec![Prop::Remove {
                removed: leaf(3),
                proposer: None,
            }],
            vec![leaf(1), leaf(2), leaf(3)],
        );
        kick.locked_before = true;
        assert_eq!(check_commit(&ch, &kick), Ok(()));
    }

    #[test]
    fn only_self_remove_proposals_are_stored() {
        assert!(proposal_ok(&Prop::SelfRemove, &leaf(2)));
        let own = Prop::Remove {
            removed: leaf(2),
            proposer: Some(leaf(2)),
        };
        assert!(proposal_ok(&own, &leaf(2)));
        let foreign = Prop::Remove {
            removed: leaf(1),
            proposer: Some(leaf(2)),
        };
        assert!(!proposal_ok(&foreign, &leaf(2)));
        assert!(!proposal_ok(&Prop::Add(leaf(5)), &leaf(2)));
        assert!(!proposal_ok(&Prop::Forbidden("GroupContextExtensions"), &leaf(2)));
    }

    /// SPEC §3.3: with gating on, a member's device can't remove another without an
    /// `Unlink` signed by the recovery key; removing itself stays free; ops gain nothing.
    #[test]
    fn gated_members_need_the_recovery_key_to_unlink() {
        use rainshadow_proto::recovery::RecoveryAction;
        let mut t = t();
        t.gated = vec![leaf(2).member, leaf(1).member];
        let before = vec![leaf(1), evil(1, 10), leaf(2), evil(2, 20), leaf(3)];
        let rm = |by: LeafId, who: LeafId| {
            member_commit(by, vec![Prop::Remove { removed: who, proposer: None }], before.clone())
        };
        let net = t.ctx(Kind::Network, None);
        assert_eq!(
            check_commit(&net, &rm(leaf(2), evil(2, 20))),
            Err(Reject("removing one of this member's devices needs their recovery key".into()))
        );
        // The op's own other device is just as protected: op rights don't bypass gating.
        assert!(check_commit(&net, &rm(leaf(1), evil(1, 10))).is_err());
        // Ungated members remove their devices as before; ops still kick others.
        assert_eq!(check_commit(&net, &rm(leaf(3), leaf(3))), Ok(()));
        assert_eq!(check_commit(&net, &rm(leaf(1), leaf(3))), Ok(()));
        assert_eq!(check_commit(&net, &rm(leaf(1), leaf(2))), Ok(()), "an op kicks a gated member whole");
        // Leaving on this device (removing one's own leaf) needs no key.
        let own = member_commit(evil(2, 20), vec![Prop::Remove { removed: evil(2, 20), proposer: None }], before.clone());
        assert_eq!(check_commit(&net, &own), Ok(()));
        // With an Unlink for that key, fine; an Unlink for another key, no.
        t.auth(2, RecoveryAction::Unlink { keys: vec![vec![20; 32]] });
        let net = t.ctx(Kind::Network, None);
        assert_eq!(check_commit(&net, &rm(leaf(2), evil(2, 20))), Ok(()));
        assert!(check_commit(&net, &rm(evil(2, 20), leaf(2))).is_err());
        // Someone else's Unlink doesn't help, and a key signed for another member neither.
        t.auths.clear();
        t.auth(3, RecoveryAction::Unlink { keys: vec![vec![20; 32]] });
        let net = t.ctx(Kind::Network, None);
        assert!(check_commit(&net, &rm(leaf(2), evil(2, 20))).is_err());
        // Gating is a network rule: in the devices group, siblings still remove each other.
        let d = t.ctx(Kind::Devices, None);
        let s = member_commit(leaf(2), vec![Prop::Remove { removed: evil(2, 20), proposer: None }], vec![leaf(2), evil(2, 20)]);
        assert_eq!(check_commit(&d, &s), Ok(()));
    }

    /// SPEC §3.3: a `Rejoin` lets anyone readmit the member under a new key, provided
    /// every other leaf of theirs goes in the same commit; a former member comes back.
    #[test]
    fn a_recovery_readmits_and_boots_every_other_device() {
        use rainshadow_proto::recovery::RecoveryAction;
        let mut t = t();
        t.gated = vec![leaf(2).member];
        let before = vec![leaf(1), leaf(2), evil(2, 20), leaf(3)];
        let rejoin = |by: u8, removes: Vec<LeafId>| {
            let mut props = vec![Prop::Add(evil(2, 50))];
            props.extend(removes.into_iter().map(|r| Prop::Remove { removed: r, proposer: None }));
            member_commit(leaf(by), props, before.clone())
        };
        // Without a permission: an existing member's ID by someone else, never.
        let net = t.ctx(Kind::Network, None);
        assert!(check_commit(&net, &rejoin(3, vec![leaf(2), evil(2, 20)])).is_err());
        t.auth(2, RecoveryAction::Rejoin { key: vec![50; 32] });
        let net = t.ctx(Kind::Network, None);
        // A plain member (not an op) commits it, removing both old leaves.
        assert_eq!(check_commit(&net, &rejoin(3, vec![leaf(2), evil(2, 20)])), Ok(()));
        assert_eq!(check_commit(&net, &rejoin(1, vec![leaf(2), evil(2, 20)])), Ok(()));
        // Leaving one of the old leaves behind is refused.
        assert_eq!(
            check_commit(&net, &rejoin(3, vec![leaf(2)])),
            Err(Reject("a recovery must remove every other device of the member".into()))
        );
        assert!(check_commit(&net, &rejoin(3, vec![])).is_err());
        // The permission names one key: another key under that ID is still an impostor.
        let other = member_commit(
            leaf(3),
            vec![
                Prop::Add(evil(2, 51)),
                Prop::Remove { removed: leaf(2), proposer: None },
                Prop::Remove { removed: evil(2, 20), proposer: None },
            ],
            before.clone(),
        );
        assert!(check_commit(&net, &other).is_err());
        // Removing the member's leaves on the strength of a Rejoin without adding it: no.
        let only_removes = member_commit(
            leaf(3),
            vec![
                Prop::Remove { removed: leaf(2), proposer: None },
                Prop::Remove { removed: evil(2, 20), proposer: None },
            ],
            before.clone(),
        );
        assert!(check_commit(&net, &only_removes).is_err());
        // The member's own surviving device can't be the one to "recover" (it would be a
        // device link in disguise, and a stolen one could use it to shed its siblings).
        let by_self = member_commit(
            leaf(2),
            vec![Prop::Add(evil(2, 50)), Prop::Remove { removed: evil(2, 20), proposer: None }],
            before.clone(),
        );
        assert!(check_commit(&net, &by_self).is_err());
        // A former member recovers too: the ID comes back under the signed key only.
        t.former = vec![leaf(2).member];
        let net = t.ctx(Kind::Network, None);
        let gone = vec![leaf(1), leaf(3)];
        let back = member_commit(leaf(3), vec![Prop::Add(evil(2, 50))], gone.clone());
        assert_eq!(check_commit(&net, &back), Ok(()));
        let impostor = member_commit(leaf(1), vec![Prop::Add(evil(2, 51))], gone);
        assert!(check_commit(&net, &impostor).is_err());
    }

    #[test]
    fn a_member_binds_all_its_device_keys() {
        let b = binding_from(&[leaf(1), evil(1, 5), leaf(2)]);
        assert_eq!(bound(&b, &leaf(1)), Bound::Yes);
        assert_eq!(bound(&b, &evil(1, 5)), Bound::Yes);
        assert_eq!(bound(&b, &leaf(2)), Bound::Yes);
        assert_eq!(bound(&b, &evil(2, 9)), Bound::WrongKey);
        assert_eq!(bound(&b, &leaf(8)), Bound::Unknown);
    }
}
