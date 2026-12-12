//! C16: the network kick's seams, from "removing …" in each channel to the cascade commit
//! that settles them (SPEC §7.4). A child of `adversarial_tests` for its harness (the
//! cascade's delay is shortened through engine state).

use super::*;
use crate::api::MemberChangeKind;

type Seen = (u64, MemberChangeKind, Option<String>, Option<usize>);

fn changes(h: &[crate::ChatLine], m: MemberId) -> Vec<Seen> {
    h.iter()
        .filter_map(|l| {
            l.change
                .as_ref()
                .filter(|c| c.member == Some(m))
                .map(|c| (l.seq, c.kind, c.reason.clone(), c.can_read))
        })
        .collect()
}

/// The one "removing …" line per channel settles into "was removed" when the cascade commit
/// lands. In a channel the kicker is in, that is inside the kick itself (SPEC §7.4); in a
/// channel the kicker isn't in (#side: bob and carol), it waits for another member's
/// delayed cascade.
#[tokio::test]
async fn network_kick_shows_removing_until_the_cascade_lands() {
    let n = setup().await;
    let all = [&n.alice, &n.bob, &n.carol];
    let general = n.alice.create_channel(n.net, "#general", false).await.unwrap();
    let side = n.bob.create_channel(n.net, "#side", false).await.unwrap();
    poll_all(&all).await;
    n.bob.join_channel(n.net, "#general").await.unwrap();
    n.carol.join_channel(n.net, "#general").await.unwrap();
    n.carol.join_channel(n.net, "#side").await.unwrap();
    poll_all(&all).await;
    let (alice_id, carol_id) = {
        let e = n.alice.inner.engine.lock().await;
        (e.my_member(n.net).unwrap(), e.t_member(n.net, "carolnick"))
    };
    let settled = |h: &[crate::ChatLine], chan: &str, count: usize| {
        let ch = changes(h, carol_id);
        let (_, kind, reason, n) = ch.last().cloned().unwrap();
        assert_eq!(
            (kind, reason.as_deref(), n),
            (MemberChangeKind::Removed, Some("no longer on the network"), Some(count))
        );
        assert_eq!(ch.iter().filter(|x| x.1 != MemberChangeKind::Joined).count(), 1, "one line: {ch:?}");
        let text = format!("carolnick was removed from {chan} (no longer on the network)");
        assert!(h.iter().any(|l| l.text == text), "{h:?}");
    };

    n.alice.kick_from_network(n.net, "carolnick", Some("bye")).await.unwrap();
    // The network buffer: removed by alice, with alice's own reason on her side.
    let nb = n.alice.history(&BufferId::Network(n.net), 200).await.unwrap();
    let k = nb
        .iter()
        .filter_map(|l| l.change.clone())
        .find(|c| c.member == Some(carol_id) && c.kind == MemberChangeKind::Removed)
        .expect("network seam");
    assert_eq!((k.actor, k.reason.as_deref()), (Some(alice_id), Some("bye")));
    // #general on alice's side: the kicker cascades in the same call, so the "removing"
    // line was settled before the call returned.
    let h = n.alice.history(&general, 200).await.unwrap();
    settled(&h, "#general", 2);

    poll_all(&[&n.alice, &n.bob]).await;
    // Bob: #general settled in his first pass (the network removal, then the cascade
    // commit); #side, which alice isn't in, is in progress until his own cascade runs.
    let hb = n.bob.history(&general, 200).await.unwrap();
    settled(&hb, "#general", 2);
    let hs = n.bob.history(&side, 200).await.unwrap();
    let (side_seq, kind, reason, count) = changes(&hs, carol_id).last().cloned().unwrap();
    assert_eq!(
        (kind, reason.as_deref(), count),
        (MemberChangeKind::Removing, Some("no longer on the network"), None)
    );
    assert!(hs.iter().any(|l| l.seq == side_seq && l.text.starts_with("removing carolnick from #side")));

    // Let bob's cascade run: the same line settles.
    for v in n.bob.inner.engine.lock().await.cascade_seen.values_mut() {
        *v = 0;
    }
    let evs = n.bob.poll_once().await.unwrap();
    assert!(evs.iter().any(|e| matches!(e, Event::SeamUpdated(l) if l.seq == side_seq)), "{evs:?}");
    let hs = n.bob.history(&side, 200).await.unwrap();
    settled(&hs, "#side", 1);
}
