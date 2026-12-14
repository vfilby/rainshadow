//! Owner-bound KeyPackage stores and per-KeyPackage Welcome inboxes (SPEC §4, §6.2;
//! issues #3 and #4). A child of `adversarial_tests` for its harness and evil toolbox.

use openmls_traits::signatures::Signer as _;
use rainshadow_proto::kpstore::Store;

use super::*;

/// A member's own store, as another member derives it.
fn store_of(e: &Engine, net: NetworkId, m: MemberId) -> Store {
    e.t_kp_stores(net, m).remove(0)
}

/// #4: carol holds the network secret and key, so she can name alice's store and derive
/// its claim token. She still can't deposit there (junk) or read its count (to watch for
/// invitations): both need alice's signature.
#[tokio::test]
async fn a_member_cannot_fill_or_watch_another_members_store() {
    let n = setup().await;
    let mut e = n.carol.inner.engine.lock().await;
    let a = e.t_member(n.net, "alicenick");
    let s = store_of(&e, n.net, a);
    let t = e.transport_for_net(n.net).unwrap();
    let signer = e.signer(n.net).unwrap();
    let junk = vec![b"junk".to_vec()];
    let sig = signer.sign(&s.deposit_message(&junk, None)).unwrap();
    let r = t.kp_deposit(&s.keys.mailbox, s.deposit_request(junk, None, sig)).await;
    assert!(matches!(r, Err(TransportError::Server { status: 403, .. })), "{r:?}");
    let sig = signer.sign(&s.count_message()).unwrap();
    let r = t.kp_count(&s.keys.mailbox, s.count_request(sig)).await;
    assert!(matches!(r, Err(TransportError::Server { status: 403, .. })), "{r:?}");
    // Her own store is hers to read.
    assert!(e.my_kp_status(n.net).await.unwrap().count >= KP_LOW);
}

/// #4: carol empties alice's store, claiming every one-time KeyPackage. That no longer
/// stops bob from inviting alice: the store hands out its last resort, and alice joins.
#[tokio::test]
async fn draining_a_store_doesnt_stop_invites() {
    let n = setup().await;
    let all = [&n.alice, &n.bob, &n.carol];
    let ch = n.bob.create_channel(n.net, "#reef", true).await.unwrap();
    {
        let mut e = n.carol.inner.engine.lock().await;
        let a = e.t_member(n.net, "alicenick");
        let s = store_of(&e, n.net, a);
        let t = e.transport_for_net(n.net).unwrap();
        let mut seen = Vec::new();
        loop {
            let kp = t.kp_claim(&s.keys.mailbox, Some(&s.claim)).await.unwrap().unwrap();
            if seen.contains(&kp) {
                break;
            }
            seen.push(kp);
            assert!(seen.len() <= KP_TARGET as usize + 1, "the store never ran dry");
        }
        assert_eq!(seen.len(), KP_TARGET as usize + 1, "every one-time KeyPackage, then the last resort");
    }
    n.bob.invite(&ch, "alicenick").await.unwrap();
    poll_all(&all).await;
    let b = chan(&n.alice, n.net, "#reef").await;
    assert_eq!(b, ch);
    n.bob.send(&ch, "after the drain", None).await.unwrap();
    poll_all(&all).await;
    let h = n.alice.history(&ch, 50).await.unwrap();
    assert!(h.iter().any(|l| l.text == "after the drain"), "{h:?}");
    // alice saw her store run low and refilled it.
    let mut e = n.alice.inner.engine.lock().await;
    e.net_mut(n.net).unwrap().last_kp_check_ms = 0;
    e.top_up_kps(n.net).await.unwrap();
    let s = e.my_kp_status(n.net).await.unwrap();
    assert!(s.count >= KP_LOW && s.last_resort, "{s:?}");
}

/// #3: a Welcome's size grows with its group's, and the inbox it lands in may be read by
/// whoever claimed the KeyPackage (or the server). Padded, a Welcome to a group of two and
/// one to a group of five are the same size.
#[tokio::test]
async fn welcomes_of_different_group_sizes_look_alike() {
    let n = setup().await;
    let dave = n.dave().await;
    let link = n.alice.create_invite(n.net).await.unwrap();
    dave.join_network(&link, "davenick").await.unwrap();
    let all = [&n.alice, &n.bob, &n.carol, &dave];
    poll_all(&all).await;
    let small = n.alice.create_channel(n.net, "#small", true).await.unwrap();
    n.alice.invite(&small, "bobnick").await.unwrap();
    let big = n.alice.create_channel(n.net, "#big", true).await.unwrap();
    for nick in ["carolnick", "davenick"] {
        n.alice.invite(&big, nick).await.unwrap();
    }
    poll_all(&all).await;
    n.alice.invite(&big, "bobnick").await.unwrap();
    poll_all(&all).await;
    assert_eq!(n.alice.names(&big).await.unwrap().len(), 4);

    let (sn, inboxes) = {
        let e = n.bob.inner.engine.lock().await;
        let r = e.net(n.net).unwrap();
        let inboxes: Vec<MailboxKeys> = r.kp.inboxes.iter().map(|i| kdf::inbox_keys(&i.secret)).collect();
        (r.server_net.unwrap(), inboxes)
    };
    let mut sizes = Vec::new();
    for k in &inboxes {
        for (size, p) in read_inbox(&n.t, &sn, k).await {
            let Payload::GroupWelcome { welcome } = p else { panic!("not a Welcome") };
            sizes.push((size, welcome.len()));
        }
    }
    assert_eq!(sizes.len(), 2, "{sizes:?}");
    assert!(sizes[0].1 < sizes[1].1, "the Welcomes themselves differ: {sizes:?}");
    assert_eq!(sizes[0].0, sizes[1].0, "but not once sealed: {sizes:?}");
    assert!(sizes[0].0 > seal::WELCOME_MIN_PADDED, "{sizes:?}");
}

/// #3: every KeyPackage names the inbox its Welcome goes to, and only its claimer learns
/// it. carol, a member, can name every inbox the old derivation gave (all empty) but not
/// the one bob's invitation went to.
#[tokio::test]
async fn a_member_cant_tell_when_another_was_invited() {
    let n = setup().await;
    let all = [&n.alice, &n.bob, &n.carol];
    let ch = n.alice.create_channel(n.net, "#kelp", true).await.unwrap();
    n.alice.invite(&ch, "bobnick").await.unwrap();
    poll_all(&all).await;
    assert_eq!(chan(&n.bob, n.net, "#kelp").await, ch);
    let (sn, secret, members) = {
        let e = n.carol.inner.engine.lock().await;
        let r = e.net(n.net).unwrap();
        (r.server_net.unwrap(), e.t_secret(n.net), e.network_members(n.net).unwrap())
    };
    for m in &members {
        assert!(read_welcome_inbox(&n.t, &sn, &secret, m).await.is_empty());
    }
    let e = n.bob.inner.engine.lock().await;
    let mut got = 0;
    for i in &e.net(n.net).unwrap().kp.inboxes {
        got += read_inbox(&n.t, &sn, &kdf::inbox_keys(&i.secret)).await.len();
    }
    assert_eq!(got, 1, "the Welcome is in one of bob's own inboxes");
}

/// State from before owner-bound stores: an inviter that finds the device's new store empty
/// claims from the old one, whose KeyPackage names no inbox, and posts the Welcome to the
/// member-wide inbox. The upgraded device reads that inbox for a while longer, then stops.
#[tokio::test]
async fn an_upgraded_device_reads_its_old_inbox_for_a_while() {
    let n = setup().await;
    let all = [&n.alice, &n.bob, &n.carol];
    let ch = n.alice.create_channel(n.net, "#old", true).await.unwrap();
    {
        let mut e = n.bob.inner.engine.lock().await;
        let r = e.net(n.net).unwrap();
        let (me, secret, sn, key) = (r.my_member, e.t_secret(n.net), r.server_net.unwrap(), r.sig_pub.0.clone());
        // Its new store is empty (it has never filled it)...
        let s = Store::derive(&secret, &me, &key).unwrap();
        n.t.plant_kps(&kdf::scoped_id(&sn, &s.keys.mailbox), vec![]);
        // ...and its old one holds a KeyPackage from before.
        let signer = e.signer(n.net).unwrap();
        let kp = e.t_kp(&signer, e.cred(n.net).unwrap());
        let old = kdf::kp_device_keys(&secret, &me, &key);
        let sealed = seal::seal(&old.seal, &old.mailbox, &Payload::KeyPackage(kp)).unwrap();
        n.t.legacy_kp_deposit(&kdf::scoped_id(&sn, &old.mailbox), vec![sealed]);
        let r = e.net_mut(n.net).unwrap();
        r.kp.owned = false;
        r.last_kp_check_ms = now_ms();
    }
    n.alice.invite(&ch, "bobnick").await.unwrap();
    poll_all(&all).await;
    assert_eq!(chan(&n.bob, n.net, "#old").await, ch, "read from the old inbox");
    {
        let mut e = n.bob.inner.engine.lock().await;
        let r = e.net(n.net).unwrap();
        assert!(r.kp.owned && r.kp.legacy_inbox_until_ms > now_ms());
        assert!(e.welcome_inboxes(n.net).iter().any(|(r, ..)| *r == InboxRef::Legacy { prev: false }));
        // Past the deadline it is no longer read.
        e.net_mut(n.net).unwrap().kp.legacy_inbox_until_ms = 1;
        e.retire_inboxes(n.net).unwrap();
        assert!(!e.welcome_inboxes(n.net).iter().any(|(r, ..)| matches!(r, InboxRef::Legacy { .. })));
        // The new store was filled on the way.
        let s = e.my_kp_status(n.net).await.unwrap();
        assert!(s.count >= KP_LOW && s.last_resort, "{s:?}");
    }
}

/// Inboxes rotate with the generation and with time, and are forgotten once no Welcome can
/// come to them; the newest is always kept.
#[tokio::test]
async fn inboxes_rotate_and_retire() {
    let n = setup().await;
    let mut e = n.alice.inner.engine.lock().await;
    let first = e.net(n.net).unwrap().kp.inboxes.len();
    assert_eq!(first, 1);
    e.deposit_device_kps(n.net, 1, false).await.unwrap();
    assert_eq!(e.net(n.net).unwrap().kp.inboxes.len(), 1, "a young inbox is reused");
    // Old enough: a new one.
    for i in &mut e.net_mut(n.net).unwrap().kp.inboxes {
        i.created_ms = 0;
        i.used_ms = 0;
        i.last_resort = false;
    }
    e.deposit_device_kps(n.net, 1, false).await.unwrap();
    assert_eq!(e.net(n.net).unwrap().kp.inboxes.len(), 2);
    e.retire_inboxes(n.net).unwrap();
    assert_eq!(e.net(n.net).unwrap().kp.inboxes.len(), 1, "the unused old one is gone");
    // A new generation: a new one.
    e.net_mut(n.net).unwrap().generation += 1;
    e.deposit_device_kps(n.net, 1, false).await.unwrap();
    let r = e.net(n.net).unwrap();
    assert_eq!(r.kp.inboxes.len(), 2);
    assert_eq!(r.kp.inboxes[1].generation, r.generation);
}
