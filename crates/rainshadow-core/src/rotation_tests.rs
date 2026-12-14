//! v3: rotation on removal, the cascade, the network kick and rekeys (SPEC §7.4, §7.5).
//! A child of `adversarial_tests` for its harness.

use super::*;
use crate::transport::{Link, Scope};

fn gen_state(e: &Engine, net: NetworkId) -> (u32, Secret32, Secret32, bool) {
    let r = e.net(net).unwrap();
    (
        r.generation,
        r.network_secret.clone().unwrap(),
        r.write_key.clone().unwrap(),
        r.key_registered,
    )
}

async fn names_of(c: &crate::Client, b: &BufferId) -> Vec<String> {
    c.names(b).await.unwrap().into_iter().map(|m| m.nick).collect()
}

/// alice kicks carol from the network: alice and bob move to generation 1 (new network
/// secret and write key, derived on both sides without a message), carol's network is
/// dropped, bob (not an op, not #inner's creator) cascades her out of the channels, his
/// query with her goes, her old key stops writing after the grace, and a newcomer joins at
/// the new generation and can join the open channel at its moved join slot.
#[tokio::test]
async fn network_kick_rotates_cascades_and_cuts_the_ex_member_off() {
    let n = setup().await;
    let all = [&n.alice, &n.bob, &n.carol];
    let general = n.alice.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&all).await;
    n.bob.join_channel(n.net, "#general").await.unwrap();
    n.carol.join_channel(n.net, "#general").await.unwrap();
    let inner = n.alice.create_channel(n.net, "#inner", true).await.unwrap();
    n.alice.invite(&inner, "bobnick").await.unwrap();
    n.alice.invite(&inner, "carolnick").await.unwrap();
    n.bob.open_query(n.net, "carolnick").await.unwrap();
    poll_all(&all).await;
    assert_eq!(names_of(&n.bob, &general).await.len(), 3);
    assert_eq!(names_of(&n.bob, &inner).await.len(), 3);

    let (carol_id, sn, (g0, old_secret, old_key, _)) = {
        let e = n.carol.inner.engine.lock().await;
        let r = e.net(n.net).unwrap();
        (r.my_member, r.server_net.unwrap(), gen_state(&e, n.net))
    };
    assert_eq!(g0, 0);

    n.alice.kick_from_network(n.net, "carolnick", Some("bye")).await.unwrap();
    poll_all(&all).await;
    assert!(n.carol.networks().await.is_empty(), "carol's client dropped the network");
    let a = gen_state(&*n.alice.inner.engine.lock().await, n.net);
    let b = gen_state(&*n.bob.inner.engine.lock().await, n.net);
    assert_eq!((a.0, &a.1, &a.2), (b.0, &b.1, &b.2), "both derived the same generation");
    assert_eq!(a.0, 1);
    assert!(a.3 && b.3, "the new key is registered");
    assert_ne!(a.1, old_secret);
    assert_ne!(a.2, old_key);

    // Cascade: only bob's delay runs out, so alice validates *his* removals. He is neither
    // an op nor #inner's creator: only "no longer a network member" allows it.
    poll_all(&[&n.alice, &n.bob]).await;
    for v in n.bob.inner.engine.lock().await.cascade_seen.values_mut() {
        *v = 0;
    }
    n.bob.poll_once().await.unwrap();
    n.alice.poll_once().await.unwrap();
    for c in [&n.alice, &n.bob] {
        for ch in [&general, &inner] {
            let names = names_of(c, ch).await;
            assert_eq!(names.len(), 2, "{names:?}");
            assert!(!names.iter().any(|x| x.contains("carol")), "{names:?}");
        }
    }
    let carol_query = BufferId::Query {
        network: n.net,
        peer: carol_id,
    };
    assert!(!n.bob.buffers().await.iter().any(|b| b.id == carol_query), "query dropped");

    // Carol's old key can write only during the grace.
    let old = Link {
        t: n.t.clone(),
        scope: Scope::Net {
            net: sn,
            key: Some(old_key),
        },
    };
    assert!(old.append(&MailboxId::random(), vec![1]).await.is_ok(), "grace");
    n.t.advance(rainshadow_proto::api::KEY_GRACE_SECS);
    assert!(matches!(
        old.append(&MailboxId::random(), vec![1]).await,
        Err(TransportError::Unauthorized)
    ));
    // Members write with the new key.
    n.bob.send(&general, "still here", None).await.unwrap();
    poll_all(&[&n.alice, &n.bob]).await;
    let h = n.alice.history(&general, 50).await.unwrap();
    assert!(h.iter().any(|l| l.text == "still here"), "{h:?}");

    // A newcomer starts at the new generation, from the snapshot, and finds the open
    // channel at its moved join slot.
    let dave = n.dave().await;
    let link = n.alice.create_invite(n.net).await.unwrap();
    dave.join_network(&link, "davenick").await.unwrap();
    poll_all(&[&n.alice, &n.bob, &dave]).await;
    let d = gen_state(&*dave.inner.engine.lock().await, n.net);
    assert_eq!((d.0, &d.1, &d.2), (a.0, &a.1, &a.2));
    dave.join_channel(n.net, "#general").await.unwrap();
    dave.send(&general, "hi from dave", None).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &dave]).await;
    let h = n.bob.history(&general, 50).await.unwrap();
    assert!(h.iter().any(|l| l.text == "hi from dave"), "{h:?}");

    // Dev info: the generation, scoped IDs, and no secrets.
    let info = n.alice.dev_info(n.net).await.unwrap();
    assert_eq!(info.generation, 1);
    assert_eq!(info.members.len(), 3);
    assert_eq!(info.server_network, sn.to_b64());
    let inner_id = MailboxId::from_b64(&info.network_mailbox.inner).unwrap();
    assert_eq!(info.network_mailbox.stored, kdf::scoped_id(&sn, &inner_id).to_b64());
    assert!(info.groups.iter().any(|g| g.kind == "secret channel" && g.join_slot.is_none()));
    assert!(info.groups.iter().any(|g| g.kind == "channel" && g.join_slot.is_some()));
    let shown = format!("{info:?}");
    for s in [&a.1, &a.2] {
        assert!(!shown.contains(&s.to_b64()) && !shown.contains(&s.to_hex()));
    }
}

/// A member registers a key of its own (the server can't tell it from a rotation). The
/// others notice on their next key check and rekey: a network self-update starts a new
/// generation, and everyone keeps writing after the old key's grace.
#[tokio::test]
async fn insider_key_registration_makes_members_rekey() {
    let n = setup().await;
    let all = [&n.alice, &n.bob, &n.carol];
    let (sn, key) = {
        let e = n.carol.inner.engine.lock().await;
        let r = e.net(n.net).unwrap();
        (r.server_net.unwrap(), r.write_key.clone().unwrap())
    };
    n.t.rotate_key(&sn, &key, kdf::key_hash(&[9u8; 32])).await.unwrap();

    n.alice.inner.engine.lock().await.net_mut(n.net).unwrap().last_key_check_ms = 0;
    n.alice.poll_once().await.unwrap();
    {
        let mut e = n.alice.inner.engine.lock().await;
        let r = e.net_mut(n.net).unwrap();
        assert!(r.rekey_at_ms.is_some(), "alice noticed the expiring key");
        r.rekey_at_ms = Some(0);
    }
    n.alice.poll_once().await.unwrap();
    poll_all(&all).await;
    for c in all {
        let e = c.inner.engine.lock().await;
        assert_eq!(e.net(n.net).unwrap().generation, 1, "rekeyed");
    }
    n.t.advance(rainshadow_proto::api::KEY_GRACE_SECS + 1);
    let nb = BufferId::Network(n.net);
    n.bob.send(&nb, "after the rekey", None).await.unwrap();
    poll_all(&all).await;
    let h = n.carol.history(&nb, 50).await.unwrap();
    assert!(h.iter().any(|l| l.text == "after the rekey"), "{h:?}");
}

/// Only ops can kick from the network, and nobody can kick themselves.
#[tokio::test]
async fn network_kick_rules() {
    let n = setup().await;
    let e = n.bob.kick_from_network(n.net, "carolnick", None).await.unwrap_err();
    assert!(matches!(e, ClientError::NotPermitted(_)), "{e:?}");
    let e = n.alice.kick_from_network(n.net, "alicenick", None).await.unwrap_err();
    assert!(matches!(e, ClientError::Invalid(_)), "{e:?}");
    assert_eq!(n.alice.networks().await[0].member_count, 3);
}

/// SPEC §7.4: the committer of a network removal cascades in the same call. When
/// `/network kick` returns, carol is already out of #general on alice's side (no poll pass
/// in between), the channel moved to an epoch carol's saved state can't derive, and what
/// alice says next lands in a mailbox carol can't compute. Bob, polling later, finds nothing
/// left to cascade.
#[tokio::test]
async fn a_kick_removes_the_member_from_shared_channels_in_the_same_pass() {
    let n = setup().await;
    let all = [&n.alice, &n.bob, &n.carol];
    let general = n.alice.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&all).await;
    n.bob.join_channel(n.net, "#general").await.unwrap();
    n.carol.join_channel(n.net, "#general").await.unwrap();
    poll_all(&all).await;
    assert_eq!(names_of(&n.alice, &general).await.len(), 3);
    let g = GroupRef::from_buffer(&general).unwrap();
    // Carol's view of the channel as of now: her epoch and mailbox.
    let (carol_mb, carol_epoch, sn) = {
        let e = n.carol.inner.engine.lock().await;
        let r = e.grec(&g).unwrap().clone();
        let grp = e.load_group(&r.group_id.0).unwrap();
        (r.cur.clone(), grp.epoch().as_u64(), e.net(n.net).unwrap().server_net.unwrap())
    };

    n.alice.kick_from_network(n.net, "carolnick", None).await.unwrap();

    // No poll pass: the cascade commit landed inside the kick call.
    let names = names_of(&n.alice, &general).await;
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(!names.iter().any(|x| x.contains("carol")), "{names:?}");
    let (alice_mb, alice_epoch) = {
        let e = n.alice.inner.engine.lock().await;
        let r = e.grec(&g).unwrap().clone();
        (r.cur.clone(), e.load_group(&r.group_id.0).unwrap().epoch().as_u64())
    };
    assert_eq!(alice_epoch, carol_epoch + 1, "one commit: the cascade");
    assert_ne!(alice_mb.mailbox, carol_mb.mailbox, "the channel moved mailboxes");
    n.alice.send(&general, "after the kick", None).await.unwrap();

    // Carol's old mailbox holds nothing new but the commit that removed her; alice's
    // message went to the new epoch's mailbox, whose ID carol can't derive.
    let link = Link {
        t: n.t.clone(),
        scope: Scope::Net { net: sn, key: None },
    };
    let page = link.fetch(&carol_mb.mailbox, carol_mb.cursor, FETCH_LIMIT).await.unwrap();
    let new: Vec<_> = page
        .entries
        .iter()
        .filter(|e| !carol_mb.my_seqs.contains(&e.seq))
        .collect();
    assert_eq!(new.len(), 1, "{new:?}");
    assert!(is_commit(&carol_mb, new[0]), "only the cascade commit");
    let page = link.fetch(&alice_mb.mailbox, 0, FETCH_LIMIT).await.unwrap();
    assert!(page.entries.iter().any(|e| !is_commit(&alice_mb, e)), "the message is in the new mailbox");

    // Bob's delayed cascade finds nothing to do; he still gets the seam from the commit.
    poll_all(&[&n.alice, &n.bob]).await;
    for v in n.bob.inner.engine.lock().await.cascade_seen.values_mut() {
        *v = 0;
    }
    n.bob.poll_once().await.unwrap();
    let names = names_of(&n.bob, &general).await;
    assert_eq!(names.len(), 2, "{names:?}");
    let h = n.bob.history(&general, 50).await.unwrap();
    assert!(h.iter().any(|l| l.text == "after the kick"), "{h:?}");
    assert!(
        h.iter().any(|l| l.text.contains("carolnick was removed from #general")),
        "{h:?}"
    );
    // Alice's channel epoch didn't move again: bob committed nothing.
    let e = n.alice.inner.engine.lock().await;
    let r = e.grec(&g).unwrap().clone();
    assert_eq!(e.load_group(&r.group_id.0).unwrap().epoch().as_u64(), alice_epoch);
}
