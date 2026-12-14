//! Account recovery (SPEC §3.3): the recovery key, bindings, gating, and taking an identity
//! back. A child of `adversarial_tests` for its harness.

use rainshadow_proto::app::{AppBody, SyncBuffer};

use super::*;

/// Poll everyone, skipping the sweep and cascade delays.
async fn settle(cs: &[&crate::Client]) {
    for _ in 0..6 {
        for c in cs {
            {
                let mut e = c.inner.engine.lock().await;
                for v in e.sweep_seen.values_mut() {
                    *v = 0;
                }
                for v in e.cascade_seen.values_mut() {
                    *v = 0;
                }
            }
            c.poll_once().await.unwrap();
        }
    }
}

async fn link_device(n: &Net, owner: &crate::Client, new: &crate::Client) {
    let link = owner.create_device_link(n.net).await.unwrap();
    new.add_device(&link).await.unwrap();
    confirm_link(owner, new).await;
}

async fn member_of(c: &crate::Client, net: NetworkId) -> MemberId {
    c.networks().await.into_iter().find(|n| n.id == net).unwrap().my_member
}

async fn my_fp(c: &crate::Client, net: NetworkId) -> String {
    c.devices(net).await.unwrap().into_iter().find(|d| d.this_device).unwrap().fingerprint.to_hex()
}

/// `who`'s device count as `viewer` sees it.
async fn devices_seen(viewer: &crate::Client, net: NetworkId, who: &MemberId) -> usize {
    viewer
        .names(&BufferId::Network(net))
        .await
        .unwrap()
        .into_iter()
        .find(|m| m.id == *who)
        .map(|m| m.devices.len())
        .unwrap_or(0)
}

/// Does `viewer`'s network log hold a binding for `who`, and with gating on?
async fn binding_seen(viewer: &crate::Client, net: NetworkId, who: &MemberId) -> Option<bool> {
    let e = viewer.inner.engine.lock().await;
    e.binding_of(net, who).map(|b| b.gating)
}

/// Forget the "tried a minute ago" throttle so the next pass publishes right away.
async fn unthrottle(c: &crate::Client, net: NetworkId) {
    let mut e = c.inner.engine.lock().await;
    e.net_mut(net).unwrap().recovery_bind_ms = 0;
}

async fn fresh_client(n: &Net) -> (tempfile::TempDir, crate::Client) {
    let dir = tempfile::tempdir().unwrap();
    let c = client(&n.t, dir.path()).await;
    (dir, c)
}

/// Recovery is offered by default at first use (#24): creating or joining a network
/// without a key leaves a suggestion in the network buffer and a `RecoverySuggested` event,
/// until the key is set up or the user says skip. A device linked to me isn't asked: it is
/// covered by my account's key.
#[tokio::test]
async fn recovery_is_suggested_at_first_use() {
    let n = setup().await;
    let says_so = |lines: Vec<crate::ChatLine>| lines.iter().any(|l| l.text.contains("/recovery setup"));
    for c in [&n.alice, &n.bob] {
        assert!(c.recovery_status().await.suggested);
        assert!(says_so(c.history(&BufferId::Network(n.net), 200).await.unwrap()));
    }
    let mut rx = n.carol.subscribe();
    let pod = n
        .carol
        .create_network(&n.t.creation_link("http://mem.test:7878"), "pod", "carolnick")
        .await
        .unwrap();
    n.carol.poll_once().await.unwrap();
    let mut saw = false;
    while let Ok(e) = rx.try_recv() {
        saw |= e == Event::RecoverySuggested;
    }
    assert!(saw, "creating a network asks too");
    assert!(says_so(n.carol.history(&BufferId::Network(pod), 200).await.unwrap()));

    n.bob.skip_recovery().await;
    assert!(!n.bob.recovery_status().await.suggested, "skipped");
    n.alice.recovery_setup().await.unwrap();
    assert!(!n.alice.recovery_status().await.suggested, "set up");

    let phone = n.dave().await;
    link_device(&n, &n.alice, &phone).await;
    settle(&[&n.alice, &phone, &n.bob, &n.carol]).await;
    assert!(!says_so(phone.history(&BufferId::Network(n.net), 200).await.unwrap()), "a linked device isn't asked");
    let (_dir, fresh) = fresh_client(&n).await;
    assert!(!fresh.recovery_status().await.suggested, "nothing to protect yet");
}

/// The key is made once, shown once, and binds every network; with gating on, one of my
/// devices can't remove another without it, and the key (not a guess) does it.
#[tokio::test]
async fn the_recovery_key_binds_networks_and_gates_device_removal() {
    let n = setup().await;
    let phone = n.dave().await;
    link_device(&n, &n.alice, &phone).await;
    let all = [&n.alice, &phone, &n.bob, &n.carol];
    settle(&all).await;
    let alice = member_of(&n.alice, n.net).await;

    let key = n.alice.recovery_setup().await.unwrap();
    assert_eq!(key.split('-').count(), 8, "{key}");
    assert!(
        n.alice.recovery_setup().await.is_err(),
        "a second setup would make a key nobody is protected by"
    );
    settle(&all).await;
    let st = n.alice.recovery_status().await;
    assert!(st.set_up && st.gating);
    assert!(st.networks.iter().all(|x| x.bound && x.gating), "{st:?}");
    // Everyone's log has the binding; the phone learned the account key from its sibling.
    assert_eq!(binding_seen(&n.bob, n.net, &alice).await, Some(true));
    assert_eq!(binding_seen(&n.carol, n.net, &alice).await, Some(true));
    assert!(phone.recovery_status().await.set_up, "siblings share the account key");

    // A stolen phone can't shed the laptop...
    let laptop_fp = my_fp(&n.alice, n.net).await;
    let e = phone.remove_device(n.net, &laptop_fp, None).await.unwrap_err();
    assert!(matches!(e, ClientError::RecoveryKeyRequired(_)), "{e}");
    let e = phone
        .remove_device(n.net, &laptop_fp, Some("AAAA-AAAA-AAAA-AAAA-AAAA-AAAA-AAAA-AAAA"))
        .await
        .unwrap_err();
    assert!(e.to_string().contains("typo") || e.to_string().contains("recovery key"), "{e}");
    settle(&all).await;
    assert_eq!(devices_seen(&n.bob, n.net, &alice).await, 2, "nothing changed");
    // ...and the owner, typing the key, can.
    phone.remove_device(n.net, &laptop_fp, Some(&key)).await.unwrap();
    settle(&all).await;
    assert_eq!(devices_seen(&n.bob, n.net, &alice).await, 1);
    assert!(n.alice.networks().await.is_empty(), "the removed laptop dropped the network");
    assert!(phone.recovery_status().await.key_cached, "typed a moment ago");
    phone.forget_recovery_key().await;
    assert!(!phone.recovery_status().await.key_cached);
}

/// With gating on, a device can't make its siblings leave the network either: `/network
/// leave` takes the key and removes them by commit, and a bare `Parted` from a sibling is
/// ignored.
#[tokio::test]
async fn a_stolen_device_cannot_make_the_others_leave() {
    let n = setup().await;
    let phone = n.dave().await;
    link_device(&n, &n.alice, &phone).await;
    let all = [&n.alice, &phone, &n.bob, &n.carol];
    settle(&all).await;
    let alice = member_of(&n.alice, n.net).await;
    let key = n.alice.recovery_setup().await.unwrap();
    // Leaving as the only op is refused whatever the key: make bob one first.
    n.alice.set_op(n.net, "bobnick", true).await.unwrap();
    settle(&all).await;

    let e = phone.leave_network(n.net, None).await.unwrap_err();
    assert!(matches!(e, ClientError::RecoveryKeyRequired(_)), "{e}");
    // The old way out, said in the devices group, is ignored by a gated sibling.
    {
        let mut e = phone.inner.engine.lock().await;
        e.send_devices(n.net, AppBody::Parted(SyncBuffer::Network)).await.unwrap();
    }
    settle(&all).await;
    assert_eq!(n.alice.networks().await.len(), 1, "the laptop stays");
    assert_eq!(devices_seen(&n.bob, n.net, &alice).await, 2);

    // With the key, leaving takes every device of mine off.
    phone.leave_network(n.net, Some(&key)).await.unwrap();
    settle(&all).await;
    assert!(phone.networks().await.is_empty());
    assert!(n.alice.networks().await.is_empty(), "removed by the leaving device's commit");
    assert_eq!(devices_seen(&n.bob, n.net, &alice).await, 0);
}

/// Every device lost (or one stolen): a recovery link from any member plus the key brings
/// the identity back on a new device, and the one commit that admits it removes every
/// device the identity had. Gating is on afterwards whatever it was before.
#[tokio::test]
async fn recovery_brings_an_identity_back_and_boots_every_other_device() {
    let n = setup().await;
    let phone = n.dave().await;
    link_device(&n, &n.alice, &phone).await;
    let all = [&n.alice, &phone, &n.bob, &n.carol];
    settle(&all).await;
    let alice = member_of(&n.alice, n.net).await;
    let key = n.alice.recovery_setup().await.unwrap();
    settle(&all).await;
    // She had chosen not to gate; recovery turns it on regardless.
    n.alice.set_recovery_gating(false, Some(&key)).await.unwrap();
    settle(&all).await;
    assert_eq!(binding_seen(&n.bob, n.net, &alice).await, Some(false));
    assert!(!phone.recovery_status().await.gating, "the setting reaches my other devices");

    // bob (not an op) makes the link; a device that never saw the network uses it.
    assert!(!n.bob.networks().await[0].i_am_op);
    let link = n.bob.create_recovery_link(n.net, "alicenick").await.unwrap();
    assert!(link.contains("/recover?"), "{link}");
    let (_dir, fresh) = fresh_client(&n).await;
    let e = fresh.recover_network(&link, None, "alicenick").await.unwrap_err();
    assert!(matches!(e, ClientError::RecoveryKeyRequired(_)), "{e}");
    let wrong = rainshadow_proto::recovery::RecoverySeed::random().to_text();
    let e = fresh.recover_network(&link, Some(&wrong), "alicenick").await.unwrap_err();
    assert!(e.to_string().contains("doesn't belong"), "{e}");
    fresh.recover_network(&link, Some(&key), "alicenick").await.unwrap();
    n.bob.poll_once().await.unwrap();
    fresh.poll_once().await.unwrap();
    let all = [&n.alice, &phone, &n.bob, &n.carol, &fresh];
    settle(&all).await;

    let back = fresh.networks().await;
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].my_member, alice, "the same identity");
    assert_eq!(back[0].my_nick, "alicenick");
    assert!(n.alice.networks().await.is_empty(), "the old laptop is out");
    assert!(phone.networks().await.is_empty(), "and so is the old phone");
    assert_eq!(devices_seen(&n.bob, n.net, &alice).await, 1);
    assert_eq!(devices_seen(&n.carol, n.net, &alice).await, 1);
    assert_eq!(binding_seen(&n.bob, n.net, &alice).await, Some(true), "gating on after recovery");
    let st = fresh.recovery_status().await;
    assert!(st.set_up && st.networks[0].bound && st.networks[0].gating, "{st:?}");
    // She is herself: ops, channels and speech carry on under the old member ID.
    assert!(back[0].i_am_op);
    fresh.send(&BufferId::Network(n.net), "back on a new laptop", None).await.unwrap();
    settle(&all).await;
    let lines = n.bob.history(&BufferId::Network(n.net), 50).await.unwrap();
    assert!(lines.iter().any(|l| l.text == "back on a new laptop" && l.nick == "alicenick"));
}

/// A stolen device that made the identity leave the network (gating was off) leaves a
/// former member behind; the recovery key brings even that back.
#[tokio::test]
async fn a_former_member_recovers_with_the_key() {
    let n = setup().await;
    let all = [&n.alice, &n.bob, &n.carol];
    let key = n.bob.recovery_setup().await.unwrap();
    n.bob.set_recovery_gating(false, Some(&key)).await.unwrap();
    settle(&all).await;
    let bob = member_of(&n.bob, n.net).await;
    n.bob.leave_network(n.net, None).await.unwrap();
    settle(&all).await;
    assert_eq!(devices_seen(&n.alice, n.net, &bob).await, 0);
    {
        let e = n.alice.inner.engine.lock().await;
        assert!(e.net(n.net).unwrap().former_members.contains(&bob), "a former member");
    }
    // Without the key, the ID stays gone: an op can't invite it back (SPEC §7.3).
    let link = n.carol.create_recovery_link(n.net, "bobnick").await.unwrap();
    let (_dir, fresh) = fresh_client(&n).await;
    fresh.recover_network(&link, Some(&key), "bobnick").await.unwrap();
    n.carol.poll_once().await.unwrap();
    fresh.poll_once().await.unwrap();
    let all = [&n.alice, &n.carol, &fresh];
    settle(&all).await;
    let back = fresh.networks().await;
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].my_member, bob);
    assert_eq!(devices_seen(&n.alice, n.net, &bob).await, 1);
    {
        let e = n.alice.inner.engine.lock().await;
        assert!(!e.net(n.net).unwrap().former_members.contains(&bob), "current again");
    }
}

/// Nothing is bound while a member runs a client that doesn't know recovery (it would merge
/// what we reject and fork); the status names them, and the binding follows their update.
#[tokio::test]
async fn bindings_wait_for_every_member_to_know_recovery() {
    let n = setup().await;
    let all = [&n.alice, &n.bob, &n.carol];
    let carol = member_of(&n.carol, n.net).await;
    {
        let mut e = n.alice.inner.engine.lock().await;
        e.net_mut(n.net).unwrap().recovery_capable.retain(|m| *m != carol);
    }
    n.alice.recovery_setup().await.unwrap();
    settle(&all).await;
    let st = n.alice.recovery_status().await;
    assert!(!st.networks[0].bound);
    assert_eq!(st.networks[0].waiting_on, vec!["carolnick".to_string()]);
    let alice = member_of(&n.alice, n.net).await;
    assert_eq!(binding_seen(&n.bob, n.net, &alice).await, None);
    // carol updates (her announcement is read again) and the next pass binds.
    {
        let mut e = n.alice.inner.engine.lock().await;
        e.net_mut(n.net).unwrap().recovery_capable.push(carol);
    }
    unthrottle(&n.alice, n.net).await;
    settle(&all).await;
    assert!(n.alice.recovery_status().await.networks[0].bound);
    assert_eq!(binding_seen(&n.bob, n.net, &alice).await, Some(true));
    // A recovery link can't be made for someone with no binding.
    let e = n.alice.create_recovery_link(n.net, "bobnick").await.unwrap_err();
    assert!(e.to_string().contains("never set up"), "{e}");
}

/// Rotation: the old key stops working, the new one works, and only the old key can rotate.
#[tokio::test]
async fn the_key_can_be_replaced_only_with_the_old_one() {
    let n = setup().await;
    let phone = n.dave().await;
    link_device(&n, &n.alice, &phone).await;
    let all = [&n.alice, &phone, &n.bob, &n.carol];
    settle(&all).await;
    let old = n.alice.recovery_setup().await.unwrap();
    settle(&all).await;
    let wrong = rainshadow_proto::recovery::RecoverySeed::random().to_text();
    assert!(n.alice.recovery_rotate(&wrong).await.is_err());
    let new = n.alice.recovery_rotate(&old).await.unwrap();
    assert_ne!(new, old);
    settle(&all).await;
    n.alice.forget_recovery_key().await;
    let phone_fp = my_fp(&phone, n.net).await;
    let e = n.alice.remove_device(n.net, &phone_fp, Some(&old)).await.unwrap_err();
    assert!(e.to_string().contains("recovery key"), "{e}");
    n.alice.remove_device(n.net, &phone_fp, Some(&new)).await.unwrap();
    settle(&all).await;
    let alice = member_of(&n.alice, n.net).await;
    assert_eq!(devices_seen(&n.bob, n.net, &alice).await, 1);
}
