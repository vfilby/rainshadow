//! Several devices per member (SPEC §3.2, §8.10). A child of `adversarial_tests` for its
//! harness.

use super::*;

/// Poll everyone, skipping the sweep and cascade delays (they're there to stop devices
/// all committing at once, which these tests don't care about).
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

async fn texts(c: &crate::Client, b: &BufferId) -> Vec<String> {
    c.history(b, 200).await.unwrap().into_iter().map(|l| l.text).collect()
}

async fn unread(c: &crate::Client, b: &BufferId) -> usize {
    c.buffers().await.into_iter().find(|i| &i.id == b).map(|i| i.unread).unwrap_or(usize::MAX)
}

async fn link_device(n: &Net, owner: &crate::Client, new: &crate::Client) {
    let link = owner.create_device_link(n.net).await.unwrap();
    new.add_device(&link).await.unwrap();
    owner.poll_once().await.unwrap();
    new.poll_once().await.unwrap();
}

/// alice links a second device. It joins as alice (same member ID and nick), is brought
/// into her open and closed channels and her query, gets the earlier history, and from
/// then on reads and writes as her. Bob sees one alice throughout.
#[tokio::test]
async fn a_linked_device_is_the_same_person() {
    let n = setup().await;
    let general = n.alice.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    n.bob.join_channel(n.net, "#general").await.unwrap();
    let inner = n.alice.create_channel(n.net, "#inner", true).await.unwrap();
    n.alice.invite(&inner, "bobnick").await.unwrap();
    let q = n.alice.open_query(n.net, "bobnick").await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    n.bob.send(&general, "before the phone", None).await.unwrap();
    n.alice.send(&q, "dm before", None).await.unwrap();
    poll_all(&[&n.alice, &n.bob]).await;

    let phone = n.dave().await;
    link_device(&n, &n.alice, &phone).await;
    let all = [&n.alice, &phone, &n.bob, &n.carol];
    settle(&all).await;

    // Same identity.
    let (a_id, p_id, p_nick) = {
        let a = n.alice.inner.engine.lock().await;
        let p = phone.inner.engine.lock().await;
        let pr = p.net(n.net).unwrap();
        (a.net(n.net).unwrap().my_member, pr.my_member, pr.my_nick.clone())
    };
    assert_eq!(a_id, p_id);
    assert_eq!(p_nick, "alicenick");
    let devs = n.alice.devices(n.net).await.unwrap();
    assert_eq!(devs.len(), 2, "{devs:?}");
    assert!(devs[0].this_device);

    // Everything alice is in, the phone is in.
    let bufs: Vec<BufferId> = phone.buffers().await.into_iter().map(|b| b.id).collect();
    for b in [&general, &inner, &q] {
        assert!(bufs.contains(b), "phone lacks {b:?}: {bufs:?}");
    }
    // Bob sees one alice, with two devices.
    let names = n.bob.names(&inner).await.unwrap();
    assert_eq!(names.len(), 2, "{names:?}");
    let alice = names.iter().find(|m| m.id == a_id).unwrap();
    assert_eq!(alice.devices.len(), 2);

    // History from before the link arrived.
    assert!(texts(&phone, &general).await.contains(&"before the phone".to_string()));
    assert!(texts(&phone, &q).await.contains(&"dm before".to_string()));

    // The phone writes as alice: bob sees alicenick, alice's laptop sees it as hers.
    phone.send(&inner, "from the phone", None).await.unwrap();
    settle(&all).await;
    let line = n.bob.history(&inner, 50).await.unwrap().into_iter().find(|l| l.text == "from the phone").unwrap();
    assert_eq!(line.nick, "alicenick");
    let line = n.alice.history(&inner, 50).await.unwrap().into_iter().find(|l| l.text == "from the phone").unwrap();
    assert!(line.mine);

    // Bob's new messages reach both; reading on one device reads on the other.
    n.bob.send(&inner, "hello both", None).await.unwrap();
    let bob_q = BufferId::Query { network: n.net, peer: a_id };
    n.bob.send(&bob_q, "dm after", None).await.unwrap();
    settle(&all).await;
    assert!(texts(&n.alice, &inner).await.contains(&"hello both".to_string()));
    assert!(texts(&phone, &inner).await.contains(&"hello both".to_string()));
    assert!(texts(&phone, &q).await.contains(&"dm after".to_string()));
    assert!(unread(&phone, &inner).await > 0);
    n.alice.mark_read(&inner).await;
    settle(&all).await;
    assert_eq!(unread(&phone, &inner).await, 0, "read on the laptop, read on the phone");

    // Leaving a channel on the phone leaves it on the laptop too.
    phone.part(&general, None).await.unwrap();
    settle(&all).await;
    assert!(!n.alice.buffers().await.iter().any(|b| b.id == general), "laptop left too");
    let names = n.bob.names(&general).await.unwrap();
    assert_eq!(names.len(), 1, "{names:?}");

    // A lost phone: the laptop removes it. It loses the network; the cascade takes its
    // leaf out of #inner and the query; bob and the laptop carry on.
    let phone_fp = devs.iter().find(|d| !d.this_device).unwrap().fingerprint.to_hex();
    n.alice.remove_device(n.net, &phone_fp).await.unwrap();
    settle(&all).await;
    assert!(phone.networks().await.is_empty(), "the removed device is off the network");
    assert_eq!(n.alice.devices(n.net).await.unwrap().len(), 1);
    for b in [&inner, &bob_q] {
        let leaves = {
            let e = n.bob.inner.engine.lock().await;
            e.load_gref(&GroupRef::from_buffer(b).unwrap()).unwrap().members().count()
        };
        assert_eq!(leaves, 2, "{b:?}");
    }
    n.bob.send(&inner, "still you?", None).await.unwrap();
    settle(&[&n.alice, &n.bob, &n.carol]).await;
    assert!(texts(&n.alice, &inner).await.contains(&"still you?".to_string()));
}

/// A device can't be linked while some member's client doesn't know about devices: it
/// would reject the second leaf and fork off the network.
#[tokio::test]
async fn linking_waits_for_every_client() {
    let n = setup().await;
    {
        let mut e = n.alice.inner.engine.lock().await;
        let carol = e.t_member(n.net, "carolnick");
        e.net_mut(n.net).unwrap().multi_device.retain(|m| *m != carol);
    }
    let err = n.alice.create_device_link(n.net).await.unwrap_err().to_string();
    assert!(err.contains("carolnick"), "{err}");
}

/// Someone else's device link can't make me join as them: the Welcome must come from the
/// identity in the link, and only that identity's devices accept the request.
#[tokio::test]
async fn a_device_link_only_adds_its_own_identity() {
    let n = setup().await;
    let link = n.alice.create_device_link(n.net).await.unwrap();
    // Bob posts a request on alice's link with his own member ID: alice ignores it.
    let mut parsed = rainshadow_proto::invite::DeviceLink::parse(&link).unwrap();
    let bob_id = n.bob.inner.engine.lock().await.net(n.net).unwrap().my_member;
    parsed.member = bob_id;
    let fake = n.dave().await;
    fake.add_device(&parsed.to_url()).await.unwrap();
    for _ in 0..3 {
        let _ = n.alice.poll_once().await;
        fake.poll_once().await.unwrap();
    }
    assert!(fake.networks().await.is_empty());
    let leaves = {
        let e = n.alice.inner.engine.lock().await;
        e.load_gref(&GroupRef::Network(n.net)).unwrap().members().count()
    };
    assert_eq!(leaves, 3, "no leaf was added");
}

/// Joining an open channel, following a thread and leaving the network on one device do
/// the same on the other; `/device history` fetches more than the first week.
#[tokio::test]
async fn joins_threads_history_and_leaving_follow_me() {
    let n = setup().await;
    let general = n.bob.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    n.alice.join_channel(n.net, "#general").await.unwrap();
    poll_all(&[&n.alice, &n.bob]).await;
    // A message from three weeks ago (sender-claimed time).
    {
        let mut e = n.alice.inner.engine.lock().await;
        let old = now_ms() - 21 * 24 * 3600 * 1000;
        let me = e.my_member(n.net).unwrap();
        let bob = e.t_member(n.net, "bobnick");
        let id = MsgId::random();
        e.apply_body(&GroupRef::from_buffer(&general).unwrap(), bob, id, old, AppBody::Privmsg { text: "ancient".into(), reply_to: None }, false);
        let _ = me;
    }
    let phone = n.dave().await;
    link_device(&n, &n.alice, &phone).await;
    let all = [&n.alice, &phone, &n.bob, &n.carol];
    settle(&all).await;
    assert!(!texts(&phone, &general).await.contains(&"ancient".to_string()), "older than a week");
    phone.request_history(n.net, 30).await.unwrap();
    settle(&all).await;
    assert!(texts(&phone, &general).await.contains(&"ancient".to_string()), "fetched on request");

    // The phone joins an open channel: the laptop is brought in too.
    let music = n.carol.create_channel(n.net, "#music", false).await.unwrap();
    settle(&all).await;
    phone.join_channel(n.net, "#music").await.unwrap();
    settle(&all).await;
    assert!(n.alice.buffers().await.iter().any(|b| b.id == music), "laptop joined #music");
    assert_eq!(n.carol.names(&music).await.unwrap().len(), 2);

    // Following a thread on the laptop follows it on the phone.
    let root = n.bob.send(&general, "thread root", None).await.unwrap();
    settle(&all).await;
    n.alice.follow_thread(&general, root).await.unwrap();
    settle(&all).await;
    let followed = phone.followed_threads().await;
    assert!(followed.iter().any(|t| t.root == root), "{followed:?}");

    // Leaving the network on the phone leaves it on the laptop.
    phone.leave_network(n.net).await.unwrap();
    settle(&all).await;
    assert!(phone.networks().await.is_empty());
    assert!(n.alice.networks().await.is_empty(), "the laptop left too");
    let leaves = {
        let e = n.bob.inner.engine.lock().await;
        e.load_gref(&GroupRef::Network(n.net)).unwrap().members().count()
    };
    assert_eq!(leaves, 2, "bob and carol");
}

/// What I make, join or open on one device, my other devices are in from the start, even
/// while they're closed: what I say there right away reaches them (no sweep needed).
#[tokio::test]
async fn my_other_devices_are_in_what_i_start() {
    let n = setup().await;
    let phone = n.dave().await;
    link_device(&n, &n.alice, &phone).await;
    let all = [&n.alice, &phone, &n.bob, &n.carol];
    settle(&all).await;
    let open = n.bob.create_channel(n.net, "#pod", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob]).await;

    // The phone is closed: only the laptop and bob poll from here.
    let chatter = n.alice.create_channel(n.net, "#chatter", false).await.unwrap();
    n.alice.send(&chatter, "yo", None).await.unwrap();
    let secret = n.alice.create_channel(n.net, "#secret", true).await.unwrap();
    n.alice.send(&secret, "hush", None).await.unwrap();
    let q = n.alice.open_query(n.net, "bobnick").await.unwrap();
    n.alice.send(&q, "dm", None).await.unwrap();
    n.alice.join_channel(n.net, "#pod").await.unwrap();
    n.alice.send(&open, "joined", None).await.unwrap();
    poll_all(&[&n.bob]).await;

    // The phone opens and polls, without the laptop sweeping it in.
    for _ in 0..4 {
        phone.poll_once().await.unwrap();
    }
    for (b, text) in [(&chatter, "yo"), (&secret, "hush"), (&q, "dm"), (&open, "joined")] {
        assert!(texts(&phone, b).await.contains(&text.to_string()), "phone lacks {text:?} in {b:?}");
    }
    // Bob, who was added with the phone in one commit, has it too.
    let alice = n.alice.inner.engine.lock().await.net(n.net).unwrap().my_member;
    let bob_q = BufferId::Query { network: n.net, peer: alice };
    assert!(texts(&n.bob, &bob_q).await.contains(&"dm".to_string()));
}

/// When my other device could only be brought in late (its KeyPackages ran out), it asks
/// for the history it missed in that channel.
#[tokio::test]
async fn a_device_brought_in_late_gets_what_it_missed() {
    let n = setup().await;
    let phone = n.dave().await;
    link_device(&n, &n.alice, &phone).await;
    let all = [&n.alice, &phone, &n.bob, &n.carol];
    settle(&all).await;
    // Use up the phone's KeyPackages, as if it had been closed for a long time.
    {
        let mut e = n.alice.inner.engine.lock().await;
        let me = e.net(n.net).unwrap().my_member;
        let phone_key = e.my_device_keys(n.net).into_iter().find(|k| *k != e.net(n.net).unwrap().sig_pub.0).unwrap();
        while !e.claim_kps(n.net, me, Some(std::slice::from_ref(&phone_key))).await.unwrap().is_empty() {}
    }
    // ...and the phone tops up on its next poll, not after the usual wait.
    phone.inner.engine.lock().await.net_mut(n.net).unwrap().last_kp_check_ms = 0;
    let chatter = n.alice.create_channel(n.net, "#chatter", false).await.unwrap();
    n.alice.send(&chatter, "yo", None).await.unwrap();
    // The phone tops up, the laptop's sweep brings it in, the phone asks for history.
    settle(&all).await;
    assert!(phone.buffers().await.iter().any(|b| b.id == chatter), "swept in");
    assert!(texts(&phone, &chatter).await.contains(&"yo".to_string()), "{:?}", texts(&phone, &chatter).await);
}

/// Until its owner names it, a device goes by a made-up name worked out from its
/// fingerprint: the same on each of my devices and in the notice everyone else sees. A name
/// I give one (`/device name`) replaces it on my devices only, and a new device learns the
/// names of the ones already there. `/device remove` takes either kind of name.
#[tokio::test]
async fn devices_have_made_up_names_until_they_are_named() {
    let n = setup().await;
    let phone = n.dave().await;
    n.alice.set_device_name("desk").await.unwrap();
    link_device(&n, &n.alice, &phone).await;
    settle(&[&n.alice, &phone, &n.bob]).await;

    let names = |ds: Vec<crate::DeviceInfo>| ds.into_iter().map(|d| (d.name, d.this_device)).collect::<Vec<_>>();
    let phone_fp = phone.devices(n.net).await.unwrap()[0].fingerprint;
    let made_up = phone_fp.moniker();
    let mut words = made_up.split('-');
    assert!(words.next().is_some_and(|w| !w.is_empty()) && words.next().is_some_and(|w| !w.is_empty()));
    assert_eq!(words.next(), None);
    assert_eq!(names(n.alice.devices(n.net).await.unwrap()), [("desk".to_string(), true), (made_up.clone(), false)]);
    // the phone was told "desk" although it joined after the name was said
    assert_eq!(names(phone.devices(n.net).await.unwrap()), [(made_up.clone(), true), ("desk".to_string(), false)]);

    // everyone else sees the made-up name next to the fingerprint, never "desk"
    let said = texts(&n.bob, &BufferId::Network(n.net)).await;
    let line = said.iter().find(|t| t.contains("added a device")).expect("bob is told");
    assert_eq!(line, &format!("alicenick added a device: {made_up} (fingerprint {})", phone_fp.grouped()));
    assert!(!said.iter().any(|t| t.contains("desk")));

    // a name of my own replaces it, on my devices
    phone.set_device_name("Pocket").await.unwrap();
    settle(&[&n.alice, &phone]).await;
    assert_eq!(names(n.alice.devices(n.net).await.unwrap())[1].0, "Pocket");

    // removing by name: the given one (any case); the made-up one stops matching once renamed
    let e = n.alice.remove_device(n.net, &made_up).await.unwrap_err().to_string();
    assert!(e.contains("none of your devices is called"), "{e}");
    let e = n.alice.remove_device(n.net, "abc").await.unwrap_err().to_string();
    assert!(e.contains("at least 8 hex characters"), "{e}");
    n.alice.remove_device(n.net, "pocket").await.unwrap();
    settle(&[&n.alice, &n.bob]).await;
    assert_eq!(names(n.alice.devices(n.net).await.unwrap()), [("desk".to_string(), true)]);
}
