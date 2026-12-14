//! Cross-group epoch gossip (SPEC §8.11, issue #8): a server that shows members different
//! histories of an open channel or the network, or holds one member back, is noticed in
//! the other group; secret channels and queries are never mentioned.

use rainshadow_proto::app::EpochSeen;

use super::*;

impl Engine {
    /// The server shows me a commit nobody else sees: `g` moves to an epoch of my own.
    fn t_fork_off(&mut self, g: &GroupRef) {
        let signer = self.signer(g.net()).unwrap();
        let mut grp = self.load_gref(g).unwrap();
        grp.self_update(&self.provider, &signer, LeafNodeParameters::builder().build())
            .unwrap();
        grp.merge_pending_commit(&self.provider).unwrap();
        let keys = epoch_secret(&grp, &self.provider).unwrap();
        self.grec_mut(g).unwrap().cur = MailboxCursor::for_epoch(keys);
    }

    fn t_epoch(&self, g: &GroupRef) -> u64 {
        self.load_gref(g).unwrap().epoch().as_u64()
    }

    fn t_said(&self, net: NetworkId, gid: &[u8]) -> Option<u64> {
        let said = &self.net(net).unwrap().epoch_gossip.said;
        said.iter().find(|(x, _)| x.0 == gid).map(|(_, e)| *e)
    }
}

/// The divergence warnings in `b` on `c`.
async fn warnings(c: &crate::Client, b: &BufferId) -> Vec<String> {
    c.history(b, 500)
        .await
        .unwrap()
        .into_iter()
        .filter(|l| l.text.contains("different histories"))
        .map(|l| l.text)
        .collect()
}

/// bob's open #general with alice and carol in it.
async fn with_general(n: &Net) -> BufferId {
    let ch = n.bob.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    n.alice.join_channel(n.net, "#general").await.unwrap();
    n.carol.join_channel(n.net, "#general").await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    ch
}

/// The server forks #general: alice is shown a commit of her own while bob and carol move
/// on with bob's. Inside the channel neither side can hear the other; in the network group
/// both do, and each side is warned in #general.
#[tokio::test]
async fn a_forked_open_channel_is_noticed_in_the_network_group() {
    let n = setup().await;
    with_general(&n).await;
    {
        let mut e = n.alice.inner.engine.lock().await;
        let g = e.t_chan(n.net, "#general");
        e.t_fork_off(&g);
    }
    {
        let mut e = n.bob.inner.engine.lock().await;
        let g = e.t_chan(n.net, "#general");
        e.refresh_leaf(&g).await.unwrap();
    }
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let (ea, eb) = {
        let a = n.alice.inner.engine.lock().await;
        let b = n.bob.inner.engine.lock().await;
        (a.t_epoch(&a.t_chan(n.net, "#general")), b.t_epoch(&b.t_chan(n.net, "#general")))
    };
    assert_eq!(ea, eb, "both sides are at the same epoch, with different histories");
    for c in [&n.alice, &n.bob, &n.carol] {
        let ch = chan(c, n.net, "#general").await;
        let w = warnings(c, &ch).await;
        assert_eq!(w.len(), 1, "warned once: {w:?}");
        assert!(w[0].contains("different histories of #general"), "{w:?}");
    }
    // Nothing about it in the network buffer: the network group itself is fine.
    assert!(warnings(&n.bob, &BufferId::Network(n.net)).await.is_empty());
}

/// Joins and commits in an open channel and the network: every member's claims reach the
/// others, match, and raise nothing.
#[tokio::test]
async fn matching_authenticators_raise_nothing() {
    let n = setup().await;
    let ch = with_general(&n).await;
    let gid = {
        let mut e = n.bob.inner.engine.lock().await;
        let g = e.t_chan(n.net, "#general");
        e.refresh_leaf(&g).await.unwrap();
        e.refresh_leaf(&GroupRef::Network(n.net)).await.unwrap();
        e.grec(&g).unwrap().group_id.0.clone()
    };
    n.bob.poll_once().await.unwrap();
    {
        // bob told the network group where #general is; alice hears it before her channel
        // sync catches up, so it waits to be checked.
        let mut e = n.alice.inner.engine.lock().await;
        e.sync_group(&GroupRef::Network(n.net)).await.unwrap();
        let p = &e.net(n.net).unwrap().epoch_gossip.pending;
        assert!(p.iter().any(|c| c.group.0 == gid), "{p:?}");
    }
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    for c in [&n.alice, &n.bob, &n.carol] {
        let e = c.inner.engine.lock().await;
        let g = e.t_chan(n.net, "#general");
        let ng = GroupRef::Network(n.net);
        let ngid = e.grec(&ng).unwrap().group_id.0.clone();
        assert_eq!(e.t_said(n.net, &gid), Some(e.t_epoch(&g)));
        assert_eq!(e.t_said(n.net, &ngid), Some(e.t_epoch(&ng)));
        let eg = &e.net(n.net).unwrap().epoch_gossip;
        assert!(eg.pending.is_empty() && eg.warned.is_empty(), "{eg:?}");
    }
    for c in [&n.alice, &n.bob, &n.carol] {
        let cch = chan(c, n.net, "#general").await;
        assert!(warnings(c, &cch).await.is_empty());
        assert!(warnings(c, &BufferId::Network(n.net)).await.is_empty());
    }
    assert!(warnings(&n.bob, &ch).await.is_empty());
}

/// Saying where a secret or invite-only channel or a query is would tell every network
/// member who shares it: those groups are never named, and claims naming them are dropped.
#[tokio::test]
async fn secret_channels_are_never_gossiped() {
    let n = setup().await;
    let secret = n.bob.create_channel(n.net, "#hidden", true).await.unwrap();
    n.bob.invite(&secret, "carolnick").await.unwrap();
    let io = n.bob.create_channel(n.net, "#club", false).await.unwrap();
    n.bob.invite(&io, "carolnick").await.unwrap();
    n.bob.set_channel_invite_only(&io, true).await.unwrap();
    let q = n.bob.open_query(n.net, "carolnick").await.unwrap();
    n.bob.send(&q, "hi", None).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    // Every group moves on once more, so anything that would be said is.
    for c in [&n.bob, &n.carol] {
        let mut e = c.inner.engine.lock().await;
        for name in ["#hidden", "#club"] {
            let g = e.t_chan(n.net, name);
            e.refresh_leaf(&g).await.unwrap();
        }
    }
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;

    let mut hidden = Vec::new();
    for c in [&n.bob, &n.carol] {
        let e = c.inner.engine.lock().await;
        let n_rec = e.net(n.net).unwrap();
        let mut gids: Vec<Vec<u8>> = n_rec.channels.iter().map(|c| c.group.group_id.0.clone()).collect();
        gids.extend(n_rec.queries.iter().map(|q| q.group.group_id.0.clone()));
        assert_eq!(gids.len(), 3, "#hidden, #club and the query");
        let gossiped = e.gossiped_groups(n.net).unwrap();
        assert_eq!(gossiped.len(), 1, "only the network group");
        for gid in &gids {
            assert_eq!(e.t_said(n.net, gid), None, "never named");
        }
        hidden = gids;
    }

    // A claim naming them, or carried in them, is dropped (here: one that would differ).
    let mut e = n.carol.inner.engine.lock().await;
    let bob = e.t_member(n.net, "bobnick");
    let ngid = e.grec(&GroupRef::Network(n.net)).unwrap().group_id.0.clone();
    let bad = |group: Vec<u8>| vec![EpochSeen { group, epoch: 1, auth: [0xee; 16] }];
    for gid in &hidden {
        e.hear_epochs(&GroupRef::Network(n.net), bob, bad(gid.clone()));
    }
    let g = e.t_chan(n.net, "#hidden");
    e.hear_epochs(&g, bob, bad(ngid.clone()));
    e.hear_epochs(&GroupRef::Query(n.net, bob), bob, bad(ngid));
    assert!(e.net(n.net).unwrap().epoch_gossip.pending.is_empty());
}

/// The server holds alice back in #general (bob says it moved on; she never gets there).
/// After the grace she is warned; before it, nothing.
#[tokio::test]
async fn a_member_held_back_is_warned_after_the_grace() {
    let n = setup().await;
    with_general(&n).await;
    let mut e = n.alice.inner.engine.lock().await;
    let g = e.t_chan(n.net, "#general");
    let gid = e.grec(&g).unwrap().group_id.0.clone();
    let bob = e.t_member(n.net, "bobnick");
    let ahead = vec![EpochSeen { group: gid, epoch: e.t_epoch(&g) + 1, auth: [7; 16] }];
    e.hear_epochs(&GroupRef::Network(n.net), bob, ahead);
    e.epoch_gossip_upkeep(n.net).await.unwrap();
    assert_eq!(e.net(n.net).unwrap().epoch_gossip.pending.len(), 1, "waits for the grace");
    assert!(e.net(n.net).unwrap().epoch_gossip.warned.is_empty());

    e.net_mut(n.net).unwrap().epoch_gossip.pending[0].heard_ms -= gossip::BEHIND_GRACE_MS;
    e.epoch_gossip_upkeep(n.net).await.unwrap();
    assert!(e.net(n.net).unwrap().epoch_gossip.pending.is_empty());
    drop(e);
    let ch = chan(&n.alice, n.net, "#general").await;
    let w = warnings(&n.alice, &ch).await;
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(w[0].starts_with("bobnick") && w[0].contains("withholding"), "{w:?}");
}
