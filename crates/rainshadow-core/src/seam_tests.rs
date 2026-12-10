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

#[tokio::test]
async fn network_kick_shows_removing_until_the_cascade_lands() {
    let n = setup().await;
    let all = [&n.alice, &n.bob, &n.carol];
    let general = n.alice.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&all).await;
    n.bob.join_channel(n.net, "#general").await.unwrap();
    n.carol.join_channel(n.net, "#general").await.unwrap();
    poll_all(&all).await;
    let (alice_id, carol_id) = {
        let e = n.alice.inner.engine.lock().await;
        (e.my_member(n.net).unwrap(), e.t_member(n.net, "carolnick"))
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
    // #general: in progress.
    let h = n.alice.history(&general, 200).await.unwrap();
    let (seq, kind, reason, count) = changes(&h, carol_id).last().cloned().unwrap();
    assert_eq!(
        (kind, reason.as_deref(), count),
        (MemberChangeKind::Removing, Some("no longer on the network"), None)
    );
    assert!(h.iter().any(|l| l.seq == seq && l.text.starts_with("removing carolnick from #general")));
    poll_all(&[&n.alice, &n.bob]).await;
    let hb = n.bob.history(&general, 200).await.unwrap();
    let (bob_seq, bob_kind, _, _) = changes(&hb, carol_id).last().cloned().unwrap();
    assert_eq!(bob_kind, MemberChangeKind::Removing, "bob too");

    // Let bob's cascade run: the same line settles, on both sides.
    for v in n.bob.inner.engine.lock().await.cascade_seen.values_mut() {
        *v = 0;
    }
    let evs = n.bob.poll_once().await.unwrap();
    assert!(evs.iter().any(|e| matches!(e, Event::SeamUpdated(l) if l.seq == bob_seq)), "{evs:?}");
    let evs = n.alice.poll_once().await.unwrap();
    assert!(evs.iter().any(|e| matches!(e, Event::SeamUpdated(l) if l.seq == seq)), "{evs:?}");
    for c in [&n.alice, &n.bob] {
        let h = c.history(&general, 200).await.unwrap();
        let ch = changes(&h, carol_id);
        let (_, kind, reason, count) = ch.last().cloned().unwrap();
        assert_eq!(
            (kind, reason.as_deref(), count),
            (MemberChangeKind::Removed, Some("no longer on the network"), Some(2))
        );
        assert_eq!(ch.iter().filter(|x| x.1 != MemberChangeKind::Joined).count(), 1, "one line: {ch:?}");
        assert!(h.iter().any(|l| l.text == "carolnick was removed from #general (no longer on the network)"));
    }
}
