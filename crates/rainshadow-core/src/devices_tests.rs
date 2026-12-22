//! Several devices per member (SPEC §3.2, §8.10). A child of `adversarial_tests` for its
//! harness.

use super::*;

/// Poll everyone, skipping the sweep and cascade delays (they're there to stop devices
/// all committing at once, which these tests don't care about).
pub(super) async fn settle(cs: &[&crate::Client]) {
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

pub(super) async fn link_device(n: &Net, owner: &crate::Client, new: &crate::Client) {
    let link = owner.create_device_link(n.net).await.unwrap();
    new.add_device(&link).await.unwrap();
    confirm_link(owner, new).await;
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
    n.alice.remove_device(n.net, &phone_fp, None).await.unwrap();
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

/// A device link that leaks (#24) adds nobody by itself: whoever uses it waits for the
/// confirmation code to be typed on the linking device, and each request's code is bound to
/// that request's key and a nonce sent after it arrived, so the thief's code differs from
/// the one the user's own new device shows. The user types their device's code; only that
/// device is admitted.
#[tokio::test]
async fn a_leaked_device_link_needs_the_confirmation_code() {
    let n = setup().await;
    let link = n.alice.create_device_link(n.net).await.unwrap();
    let thief = n.dave().await;
    thief.add_device(&link).await.unwrap();
    for _ in 0..3 {
        n.alice.poll_once().await.unwrap();
        thief.poll_once().await.unwrap();
    }
    assert!(thief.networks().await.is_empty(), "not admitted without the code");
    assert_eq!(n.alice.devices(n.net).await.unwrap().len(), 1);
    let waiting = n.alice.device_link_requests().await;
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert!(
        texts(&n.alice, &BufferId::Network(n.net)).await.iter().any(|t| t.contains("/device confirm")),
        "the network buffer asks for the code"
    );
    let thief_code = thief.pending_joins().await[0].link_code.clone().expect("the thief sees a code too");

    // The user's own phone uses the same link and shows its own code.
    let dir = tempfile::tempdir().unwrap();
    let phone = client(&n.t, dir.path()).await;
    phone.add_device(&link).await.unwrap();
    n.alice.poll_once().await.unwrap();
    phone.poll_once().await.unwrap();
    let code = phone.pending_joins().await[0].link_code.clone().expect("a code");
    assert_ne!(code, thief_code, "one code per request");
    assert_eq!(n.alice.device_link_requests().await.len(), 2);

    // A code nobody shows admits nobody.
    let wrong = if code == "000000" || thief_code == "000000" { "999999" } else { "000000" };
    assert!(n.alice.confirm_device_link(wrong).await.is_err());
    assert!(n.alice.confirm_device_link("12345").await.is_err(), "not 6 digits");

    n.alice.confirm_device_link(&crate::engine::devices::grouped_code(&code)).await.unwrap();
    for _ in 0..3 {
        n.alice.poll_once().await.unwrap();
        phone.poll_once().await.unwrap();
        thief.poll_once().await.unwrap();
    }
    assert_eq!(phone.networks().await.len(), 1, "the phone is in");
    assert!(thief.networks().await.is_empty(), "the thief never is");
    assert_eq!(n.alice.devices(n.net).await.unwrap().len(), 2);
    assert!(n.alice.device_link_requests().await.is_empty(), "the link is used up");
    assert!(n.alice.confirm_device_link(&thief_code).await.is_err(), "and its other request with it");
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

    // Leaving the network on the phone leaves it on the laptop. (alice is the only op, and
    // the only op can't leave while others remain: bob takes over first.)
    n.alice.set_op(n.net, "bobnick", true).await.unwrap();
    settle(&all).await;
    phone.leave_network(n.net, None).await.unwrap();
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
    // Empty the phone's store, last resort included, as if it had been closed for longer
    // than the server keeps them.
    {
        let e = n.alice.inner.engine.lock().await;
        let r = e.net(n.net).unwrap();
        let phone_key = e.my_device_keys(n.net).into_iter().find(|k| *k != r.sig_pub.0).unwrap();
        let s = rainshadow_proto::kpstore::Store::derive(r.network_secret.as_ref().unwrap(), &r.my_member, &phone_key).unwrap();
        assert!(n.t.plant_kps(&kdf::scoped_id(&r.server_net.unwrap(), &s.keys.mailbox), vec![]) > 0);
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
    let e = n.alice.remove_device(n.net, &made_up, None).await.unwrap_err().to_string();
    assert!(e.contains("none of your devices is called"), "{e}");
    let e = n.alice.remove_device(n.net, "abc", None).await.unwrap_err().to_string();
    assert!(e.contains("at least 8 hex characters"), "{e}");
    n.alice.remove_device(n.net, "pocket", None).await.unwrap();
    settle(&[&n.alice, &n.bob]).await;
    assert_eq!(names(n.alice.devices(n.net).await.unwrap()), [("desk".to_string(), true)]);
}

// ---------------------------------------------------------------------------------------
// one account on every network (SPEC §3.2 "Account-wide devices", account.rs)
// ---------------------------------------------------------------------------------------

/// Poll everyone until the account has settled: like `settle`, and offers aren't held back.
async fn settle_account(cs: &[&crate::Client]) {
    for _ in 0..3 {
        for c in cs {
            c.inner.engine.lock().await.offered.clear();
        }
        settle(cs).await;
    }
}

async fn network_named(c: &crate::Client, name: &str) -> Option<crate::api::NetworkInfo> {
    c.networks().await.into_iter().find(|n| n.name == name)
}

/// A join seam counts people, not devices: with alice on two devices, a newcomer's "has
/// joined" line says four can read (alice, bob, carol, the newcomer), not five.
#[tokio::test]
async fn a_join_seam_counts_people_not_devices() {
    let n = setup().await;
    let phone = n.dave().await;
    link_device(&n, &n.alice, &phone).await;
    settle(&[&n.alice, &phone, &n.bob, &n.carol]).await;

    let dir = tempfile::tempdir().unwrap();
    let eve = client(&n.t, dir.path()).await;
    let link = n.alice.create_invite(n.net).await.unwrap();
    eve.join_network(&link, "evenick").await.unwrap();
    settle(&[&n.alice, &phone, &n.bob, &n.carol, &eve]).await;

    for (who, c) in [("alice", &n.alice), ("phone", &phone), ("bob", &n.bob)] {
        let h = c.history(&BufferId::Network(n.net), 200).await.unwrap();
        let seam = h
            .iter()
            .find(|l| l.text == "evenick has joined fnet-network")
            .and_then(|l| l.change.as_ref())
            .unwrap_or_else(|| panic!("{who}: no join seam in {:?}", h.iter().map(|l| &l.text).collect::<Vec<_>>()));
        assert_eq!(seam.can_read, Some(4), "{who}: people, not leaves");
    }
}

/// A network I create on one device shows up on my other devices, as me, with my channels
/// following; nobody else is dragged along.
#[tokio::test]
async fn a_network_made_on_one_device_reaches_my_others() {
    let n = setup().await;
    let phone = n.dave().await;
    link_device(&n, &n.alice, &phone).await;
    let all = [&n.alice, &phone, &n.bob, &n.carol];
    settle(&all).await;
    assert_eq!(phone.networks().await.len(), 1);

    let pod = n
        .alice
        .create_network(&n.t.creation_link("http://mem.test:7878"), "pod", "alicenick")
        .await
        .unwrap();
    settle_account(&all).await;

    let on_phone = network_named(&phone, "pod").await.expect("the phone is on pod");
    assert_eq!(on_phone.id, pod);
    let a = network_named(&n.alice, "pod").await.unwrap();
    assert_eq!(on_phone.my_member, a.my_member, "same identity");
    assert_eq!(on_phone.my_nick, "alicenick");
    assert_eq!(n.alice.devices(pod).await.unwrap().len(), 2, "{:?}", n.alice.devices(pod).await.unwrap());
    assert!(network_named(&n.bob, "pod").await.is_none(), "bob isn't me");
    // Offers stop once the phone is seen there.
    let before = n.alice.inner.engine.lock().await.offered.clone();
    settle(&all).await;
    assert_eq!(n.alice.inner.engine.lock().await.offered, before, "no more offers for pod");

    // The new network behaves like any linked one: a channel the phone makes there is on
    // the laptop too, and what's said reaches both.
    let orcas = phone.create_channel(pod, "#orcas", false).await.unwrap();
    phone.send(&orcas, "breach", None).await.unwrap();
    settle_account(&all).await;
    assert!(n.alice.buffers().await.iter().any(|b| b.id == orcas), "laptop is in #orcas");
    assert!(texts(&n.alice, &orcas).await.contains(&"breach".to_string()));
}

/// Linking a device on one network links it on all of them, and a third device learns of
/// a network through either of the others.
#[tokio::test]
async fn a_device_link_replicates_the_whole_account() {
    let n = setup().await;
    let pod = n
        .alice
        .create_network(&n.t.creation_link("http://mem.test:7878"), "pod", "alicenick")
        .await
        .unwrap();
    poll_all(&[&n.alice]).await;

    // Linked on fnet only; pod follows.
    let phone = n.dave().await;
    link_device(&n, &n.alice, &phone).await;
    let all = [&n.alice, &phone, &n.bob, &n.carol];
    settle_account(&all).await;
    assert!(network_named(&phone, "pod").await.is_some(), "{:?}", phone.networks().await);
    assert_eq!(network_named(&phone, "pod").await.unwrap().id, pod);
    assert_eq!(network_named(&phone, "fnet-network").await.unwrap().id, n.net);

    // A third device, linked from the phone on pod, gets fnet (where bob and carol are)
    // from whichever device answers first.
    let tablet_dir = tempfile::tempdir().unwrap();
    let tablet = client(&n.t, tablet_dir.path()).await;
    let link = phone.create_device_link(pod).await.unwrap();
    tablet.add_device(&link).await.unwrap();
    confirm_link(&phone, &tablet).await;
    let all = [&n.alice, &phone, &tablet, &n.bob, &n.carol];
    settle_account(&all).await;
    assert_eq!(tablet.networks().await.len(), 2, "{:?}", tablet.networks().await);
    assert_eq!(n.alice.devices(n.net).await.unwrap().len(), 3);
    assert_eq!(n.alice.devices(pod).await.unwrap().len(), 3);
    // Bob sees one alice with three devices.
    let names = n.bob.names(&BufferId::Network(n.net)).await.unwrap();
    let alice = names.iter().find(|m| m.nick == "alicenick").unwrap();
    assert_eq!(alice.devices.len(), 3);

    // Removing the tablet on one network removes it everywhere.
    let tablet_fp = tablet.devices(n.net).await.unwrap()[0].fingerprint.to_hex();
    n.alice.remove_device(n.net, &tablet_fp, None).await.unwrap();
    settle_account(&all).await;
    assert!(tablet.networks().await.is_empty(), "{:?}", tablet.networks().await);
    assert_eq!(n.alice.devices(n.net).await.unwrap().len(), 2);
    assert_eq!(n.alice.devices(pod).await.unwrap().len(), 2);
    // ...and it isn't offered the networks again: it's no longer one of mine.
    settle_account(&all).await;
    assert!(tablet.networks().await.is_empty());
}

/// The same phone, linked, removed and linked again (a new key, the same device ID, the
/// same data dir): it comes back whole, with the devices group, the history it missed and
/// my other networks, not held back by what its first life left on disk.
#[tokio::test]
async fn a_removed_device_can_be_linked_again() {
    let n = setup().await;
    let tfos = n
        .alice
        .create_network(&n.t.creation_link("http://mem.test:7878"), "tfos", "alicenick")
        .await
        .unwrap();
    let chatter = n.alice.create_channel(n.net, "#chatter", false).await.unwrap();
    let trips = n.alice.create_channel(n.net, "#trip-planning", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    n.bob.join_channel(n.net, "#chatter").await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    n.bob.send(&chatter, "before any phone", None).await.unwrap();
    poll_all(&[&n.alice, &n.bob]).await;

    let phone = n.dave().await;
    link_device(&n, &n.alice, &phone).await;
    let all = [&n.alice, &phone, &n.bob, &n.carol];
    settle_account(&all).await;
    assert!(network_named(&phone, "tfos").await.is_some(), "{:?}", phone.networks().await);
    assert!(texts(&phone, &chatter).await.contains(&"before any phone".to_string()));

    // Removed from the desktop...
    let phone_fp = n
        .alice
        .devices(n.net)
        .await
        .unwrap()
        .into_iter()
        .find(|d| !d.this_device)
        .unwrap()
        .fingerprint
        .to_hex();
    n.alice.remove_device(n.net, &phone_fp, None).await.unwrap();
    settle_account(&all).await;
    assert!(phone.networks().await.is_empty(), "{:?}", phone.networks().await);
    n.bob.send(&chatter, "while the phone was out", None).await.unwrap();
    poll_all(&[&n.alice, &n.bob]).await;

    // ...and linked again: the same device, the same data dir. The desktop's sweep brings
    // it into the desktop's groups before the phone's own fallback could make any.
    link_device(&n, &n.alice, &phone).await;
    for _ in 0..4 {
        for v in n.alice.inner.engine.lock().await.sweep_seen.values_mut() {
            *v = 0;
        }
        n.alice.poll_once().await.unwrap();
        phone.poll_once().await.unwrap();
    }
    settle_account(&all).await;
    let bufs: Vec<BufferId> = phone.buffers().await.into_iter().map(|b| b.id).collect();
    for b in [&chatter, &trips] {
        assert!(bufs.contains(b), "phone lacks {b:?}: {bufs:?}");
    }
    assert!(
        phone.inner.engine.lock().await.net(n.net).unwrap().devices.is_some(),
        "the phone is back in the devices group"
    );
    assert!(
        texts(&phone, &chatter).await.contains(&"while the phone was out".to_string()),
        "history it missed: {:?}",
        texts(&phone, &chatter).await
    );
    assert!(network_named(&phone, "tfos").await.is_some(), "{:?}", phone.networks().await);
    assert_eq!(n.alice.devices(n.net).await.unwrap().len(), 2);
    assert_eq!(n.alice.devices(tfos).await.unwrap().len(), 2);
    // Bob still sees one alice, with two devices.
    let names = n.bob.names(&chatter).await.unwrap();
    assert_eq!(names.len(), 2, "{names:?}");
    assert_eq!(names.iter().find(|m| m.nick == "alicenick").unwrap().devices.len(), 2);
}

/// `/device remove` on one network removes the device from my other networks too. When one
/// of those servers is unreachable at the time, that removal is kept and retried, not
/// dropped: a stolen device must not keep a network because its server blinked.
#[tokio::test]
async fn removing_a_device_reaches_offline_networks_later() {
    let n = setup().await;
    let pod_url = "http://pod.test:7878";
    let pod = n
        .alice
        .create_network(&n.t.creation_link(pod_url), "pod", "alicenick")
        .await
        .unwrap();
    poll_all(&[&n.alice]).await;
    let phone = n.dave().await;
    link_device(&n, &n.alice, &phone).await;
    let all = [&n.alice, &phone, &n.bob, &n.carol];
    settle_account(&all).await;
    assert_eq!(n.alice.devices(pod).await.unwrap().len(), 2);

    // pod's server goes dark for alice; she removes the phone on fnet.
    n.alice.inner.engine.lock().await.mark_offline(pod_url);
    let phone_fp = n
        .alice
        .devices(n.net)
        .await
        .unwrap()
        .iter()
        .find(|d| !d.this_device)
        .unwrap()
        .fingerprint
        .to_hex();
    n.alice.remove_device(n.net, &phone_fp, None).await.unwrap();
    {
        let e = n.alice.inner.engine.lock().await;
        assert_eq!(e.state.pending_device_removals.len(), 1, "pod's removal is kept");
        let leaves = e.load_gref(&GroupRef::Network(pod)).unwrap().members().count();
        assert_eq!(leaves, 2, "not removed from pod yet");
    }
    // The server comes back: the next passes finish the job.
    n.alice.inner.engine.lock().await.mark_online(pod_url);
    settle_account(&all).await;
    assert!(
        n.alice.inner.engine.lock().await.state.pending_device_removals.is_empty(),
        "retried and done"
    );
    assert_eq!(n.alice.devices(pod).await.unwrap().len(), 1);
    assert!(phone.networks().await.is_empty(), "{:?}", phone.networks().await);
}

/// Linking isn't only for the network's creator. bob joined after alice said her client
/// knows about several devices, and could never read that; members say it again whenever
/// someone joins, so bob's client can link a device too.
#[tokio::test]
async fn a_joiner_can_link_a_device() {
    let n = setup().await;
    let phone = n.dave().await;
    link_device(&n, &n.bob, &phone).await;
    let all = [&n.alice, &n.bob, &phone, &n.carol];
    settle(&all).await;
    let names = n.alice.names(&BufferId::Network(n.net)).await.unwrap();
    let bob = names.iter().find(|m| m.nick == "bobnick").unwrap();
    assert_eq!(bob.devices.len(), 2, "{names:?}");
}

/// A Welcome my sibling sends for an offered network must be for that network: one for some
/// other group is dropped and the offer stays pending.
#[tokio::test]
async fn an_offered_welcome_must_match_the_offer() {
    let n = setup().await;
    let pod_url = "http://pod.test:7878";
    let pod = n
        .alice
        .create_network(&n.t.creation_link(pod_url), "pod", "alicenick")
        .await
        .unwrap();
    poll_all(&[&n.alice]).await;
    let phone = n.dave().await;
    link_device(&n, &n.alice, &phone).await;
    // pod's server is unreachable for the phone (and stays so: no reconnect probe, which
    // the in-memory server would answer): it answers alice's offer and keeps the Welcome
    // she sends back, but can't join yet.
    {
        let mut e = phone.inner.engine.lock().await;
        e.mark_offline(pod_url);
        let mut st = e.conn_state(pod_url);
        st.next_probe_ms = u64::MAX;
        e.conn.insert(pod_url.to_string(), st);
    }
    settle_account(&[&n.alice, &phone, &n.bob, &n.carol]).await;
    let wrong = [0xEE; 16];
    {
        let mut e = phone.inner.engine.lock().await;
        let p = e
            .state
            .pending_net_joins
            .iter_mut()
            .find(|p| p.net == pod.0)
            .expect("pod's offer is pending");
        assert!(p.welcome.is_some(), "the Welcome arrived");
        // As if the sibling had been talked into sending the wrong group: the Welcome is
        // for pod, the offer it answers names another network.
        p.net = wrong;
        e.mark_online(pod_url);
    }
    phone.poll_once().await.unwrap();
    assert!(network_named(&phone, "pod").await.is_none(), "{:?}", phone.networks().await);
    let e = phone.inner.engine.lock().await;
    let p = e
        .state
        .pending_net_joins
        .iter()
        .find(|p| p.net == wrong)
        .expect("still pending");
    assert!(p.welcome.is_none(), "the mismatched Welcome was dropped");
}

/// Someone else's device can't ride an offer: an offer addressed to another device is
/// ignored, and a KeyPackage with another member ID is refused.
#[tokio::test]
async fn offers_only_add_my_own_identity() {
    let n = setup().await;
    let phone = n.dave().await;
    link_device(&n, &n.alice, &phone).await;
    let all = [&n.alice, &phone, &n.bob, &n.carol];
    settle(&all).await;
    let pod = n
        .alice
        .create_network(&n.t.creation_link("http://mem.test:7878"), "pod", "alicenick")
        .await
        .unwrap();
    // An offer meant for another device is left alone. (Alice's real offer is held back.)
    let phone_id = phone.inner.engine.lock().await.device_id();
    {
        let mut e = n.alice.inner.engine.lock().await;
        let me = e.my_member(pod).unwrap();
        e.send_devices(
            n.net,
            AppBody::NetworkOffer {
                net: pod.0,
                server_url: "http://mem.test:7878".into(),
                name: "pod".into(),
                member: me,
                to: [9; 16],
            },
        )
        .await
        .unwrap();
        e.offered.insert((pod.0, phone_id), now_ms());
    }
    phone.poll_once().await.unwrap();
    assert!(phone.inner.engine.lock().await.state.pending_net_joins.is_empty(), "not for me");

    // The phone, taken over by someone who wants bob's seat, answers with a KeyPackage
    // claiming bob's member ID: no leaf is added.
    {
        let mut e = phone.inner.engine.lock().await;
        let bob = e.t_member(n.net, "bobnick");
        let (_, kp) = e.make_member_kp(bob).unwrap();
        e.send_devices(n.net, AppBody::NetworkKeyPackage { net: pod.0, key_package: kp, replaces: None })
            .await
            .unwrap();
    }
    n.alice.poll_once().await.unwrap();
    let leaves = {
        let e = n.alice.inner.engine.lock().await;
        e.load_gref(&GroupRef::Network(pod)).unwrap().members().count()
    };
    assert_eq!(leaves, 1, "no leaf for a foreign member ID");
}

/// The linking device knows what history it owes a new device (SPEC §8.10): owed from the
/// moment it admits the device, asked, uploading, done; on every network the link replicated
/// to. UIs gate their "Done" button and quitting on it (issue #1).
#[tokio::test]
async fn the_linking_device_knows_what_history_it_owes() {
    use crate::api::HistoryTransferState as S;
    let n = setup().await;
    let pod = n
        .alice
        .create_network(&n.t.creation_link("http://mem.test:7878"), "pod", "alicenick")
        .await
        .unwrap();
    let general = n.alice.create_channel(n.net, "#general", false).await.unwrap();
    n.alice.send(&general, "before the phone", None).await.unwrap();
    poll_all(&[&n.alice]).await;
    assert!(n.alice.history_transfers().await.is_empty());

    let mut rx = n.alice.subscribe();
    let phone = n.dave().await;
    let link = n.alice.create_device_link(n.net).await.unwrap();
    phone.add_device(&link).await.unwrap();
    n.alice.poll_once().await.unwrap();
    assert!(n.alice.history_transfers().await.is_empty(), "nothing owed before the code is confirmed");
    phone.poll_once().await.unwrap();
    let code = phone.pending_joins().await.into_iter().find_map(|p| p.link_code).unwrap();
    n.alice.confirm_device_link(&code).await.unwrap();
    // Admitted: owed, before the phone has asked.
    let owed = n.alice.history_transfers().await;
    assert_eq!(owed.len(), 1, "{owed:?}");
    assert_eq!((owed[0].network, owed[0].state), (n.net, S::Expected));
    assert!(owed[0].state.is_open());

    phone.poll_once().await.unwrap();
    let all = [&n.alice, &phone, &n.bob, &n.carol];
    settle_account(&all).await;
    // Sent on both networks; nothing open, so the dialog's Done needs no warning.
    let ts = n.alice.history_transfers().await;
    assert_eq!(ts.len(), 2, "{ts:?}");
    assert!(ts.iter().all(|t| t.state == S::Done && t.error.is_none()), "{ts:?}");
    let mut nets: Vec<NetworkId> = ts.iter().map(|t| t.network).collect();
    nets.sort_by_key(|x| x.0);
    let mut want = vec![n.net, pod];
    want.sort_by_key(|x| x.0);
    assert_eq!(nets, want);
    let phone_fp = phone.devices(n.net).await.unwrap()[0].fingerprint;
    assert!(ts.iter().any(|t| t.network == n.net && t.fingerprint == phone_fp));
    assert!(texts(&phone, &general).await.contains(&"before the phone".to_string()));

    // The events walked fnet's transfer through every state, in order.
    let mut states = Vec::new();
    loop {
        match rx.try_recv() {
            Ok(Event::HistoryTransfer(t)) if t.network == n.net => states.push(t.state),
            Ok(_) | Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {}
            Err(_) => break,
        }
    }
    assert_eq!(states, vec![S::Expected, S::Pending, S::Uploading, S::Done], "{states:?}");
    // The network buffer says so too (the TUI has no other display for it).
    assert!(
        texts(&n.alice, &BufferId::Network(n.net))
            .await
            .iter()
            .any(|t| t.starts_with("sent ") && t.ends_with("the history it asked for")),
    );
}

/// An upload that fails because the server is unreachable waits for the server; any other
/// failure is retried a few times, then given up with the reason (the device can ask again).
#[tokio::test]
async fn history_uploads_wait_for_the_server_and_give_up_on_other_errors() {
    use crate::api::HistoryTransferState as S;
    use crate::engine::devsync::HistoryAsk;
    let n = setup().await;
    let phone = n.dave().await;
    link_device(&n, &n.alice, &phone).await;
    let all = [&n.alice, &phone, &n.bob, &n.carol];
    settle(&all).await;
    let phone_key = phone.inner.engine.lock().await.net(n.net).unwrap().sig_pub.0.clone();

    // Asked again while the server is down: still pending, with the error, not given up.
    n.alice.inner.engine.lock().await.history_asks.push(HistoryAsk {
        net: n.net,
        id: [7; 16],
        since: 0,
        asker: phone_key.clone(),
        attempts: 0,
    });
    n.t.set_offline(true);
    for _ in 0..5 {
        let _ = n.alice.poll_once().await;
    }
    let t = n.alice.history_transfers().await.into_iter().find(|t| t.network == n.net).unwrap();
    assert_eq!(t.state, S::Pending, "{t:?}");
    assert!(t.error.is_some());
    assert_eq!(n.alice.inner.engine.lock().await.history_asks.len(), 1);
    // Back: answered.
    n.t.set_offline(false);
    n.alice.poll_once().await.unwrap();
    let t = n.alice.history_transfers().await.into_iter().find(|t| t.network == n.net).unwrap();
    assert_eq!((t.state, t.error), (S::Done, None));

    // A request this device can't answer (a network it isn't on) is tried three times.
    let bogus = NetworkId([9; 16]);
    n.alice.inner.engine.lock().await.history_asks.push(HistoryAsk {
        net: bogus,
        id: [8; 16],
        since: 0,
        asker: phone_key,
        attempts: 0,
    });
    n.alice.poll_once().await.unwrap();
    n.alice.poll_once().await.unwrap();
    assert_eq!(n.alice.inner.engine.lock().await.history_asks.len(), 1, "still retrying");
    n.alice.poll_once().await.unwrap();
    assert!(n.alice.inner.engine.lock().await.history_asks.is_empty(), "given up");
    let t = n.alice.history_transfers().await.into_iter().find(|t| t.network == bogus).unwrap();
    assert_eq!(t.state, S::Failed);
    assert!(t.error.as_deref().is_some_and(|e| e.contains("no such network")), "{t:?}");
}

/// `c`'s query group ID with `peer` on the network, if it has one.
async fn query_gid(c: &crate::Client, net: NetworkId, peer: MemberId) -> Option<Vec<u8>> {
    let e = c.inner.engine.lock().await;
    e.net(net)
        .unwrap()
        .queries
        .iter()
        .find(|q| q.peer == peer)
        .map(|q| q.group.group_id.0.clone())
}

/// SPEC §8.3: alice's laptop and phone open a query with bob at the same time, so two
/// groups exist and Welcomes for both reach bob and alice's own inbox. Everyone settles on
/// the one with the lower group ID, and what any of the three says reaches the other two.
#[tokio::test]
async fn two_devices_opening_the_same_query_converge() {
    let n = setup().await;
    let phone = n.dave().await;
    link_device(&n, &n.alice, &phone).await;
    let all = [&n.alice, &phone, &n.bob, &n.carol];
    settle(&all).await;
    let (alice_id, bob_id) = {
        let e = n.alice.inner.engine.lock().await;
        (e.net(n.net).unwrap().my_member, e.t_member(n.net, "bobnick"))
    };

    let q = n.alice.open_query(n.net, "bobnick").await.unwrap();
    phone.open_query(n.net, "bobnick").await.unwrap();
    let g1 = query_gid(&n.alice, n.net, bob_id).await.unwrap();
    let g2 = query_gid(&phone, n.net, bob_id).await.unwrap();
    assert_ne!(g1, g2, "two groups were made");
    let winner = g1.clone().min(g2.clone());

    settle(&all).await;
    assert_eq!(query_gid(&n.alice, n.net, bob_id).await.as_ref(), Some(&winner));
    assert_eq!(query_gid(&phone, n.net, bob_id).await.as_ref(), Some(&winner));
    assert_eq!(query_gid(&n.bob, n.net, alice_id).await.as_ref(), Some(&winner));

    let bob_q = BufferId::Query {
        network: n.net,
        peer: alice_id,
    };
    n.alice.send(&q, "from the laptop", None).await.unwrap();
    phone.send(&q, "from the phone", None).await.unwrap();
    n.bob.send(&bob_q, "from bob", None).await.unwrap();
    settle(&all).await;
    for (c, b) in [(&n.alice, &q), (&phone, &q), (&n.bob, &bob_q)] {
        let t = texts(c, b).await;
        for want in ["from the laptop", "from the phone", "from bob"] {
            assert!(t.contains(&want.to_string()), "{want:?} missing in {t:?}");
        }
    }
    // Still one group each, and the same one.
    for c in [&n.alice, &phone] {
        let e = c.inner.engine.lock().await;
        assert_eq!(e.net(n.net).unwrap().queries.len(), 1);
    }
}

/// #52, SPEC §8.3: closing a query only hides it on that device. The group stays, so bob's
/// next message reaches alice (and shows the buffer again, with only the new line unread),
/// and her next `/query` reuses the group instead of making one bob may never join. Her
/// phone, where she didn't close it, keeps it open throughout.
#[tokio::test]
async fn a_closed_query_reopens_into_a_group_both_sides_share() {
    let n = setup().await;
    let phone = n.dave().await;
    link_device(&n, &n.alice, &phone).await;
    let all = [&n.alice, &phone, &n.bob, &n.carol];
    settle(&all).await;
    let (alice_id, bob_id) = {
        let e = n.alice.inner.engine.lock().await;
        (e.net(n.net).unwrap().my_member, e.t_member(n.net, "bobnick"))
    };
    let q = n.alice.open_query(n.net, "bobnick").await.unwrap();
    let bob_q = BufferId::Query {
        network: n.net,
        peer: alice_id,
    };
    n.alice.send(&q, "hello bob", None).await.unwrap();
    settle(&all).await;
    let shared = query_gid(&n.alice, n.net, bob_id).await.unwrap();
    assert_eq!(query_gid(&n.bob, n.net, alice_id).await.as_ref(), Some(&shared));
    n.bob.send(&bob_q, "seen before closing", None).await.unwrap();
    settle(&all).await;
    assert_eq!(unread(&n.alice, &q).await, 1);

    // Close: the buffer goes, here only; the group doesn't.
    n.alice.part(&q, None).await.unwrap();
    assert!(!n.alice.buffers().await.iter().any(|b| b.id == q), "still listed after closing");
    assert_eq!(query_gid(&n.alice, n.net, bob_id).await.as_ref(), Some(&shared));
    assert!(phone.buffers().await.iter().any(|b| b.id == q), "closing is per device");

    // Bob writes into the group alice still holds: it shows again, with only that unread.
    n.bob.send(&bob_q, "are you there", None).await.unwrap();
    settle(&all).await;
    assert!(n.alice.buffers().await.iter().any(|b| b.id == q), "bob's message didn't reopen it");
    assert!(texts(&n.alice, &q).await.contains(&"are you there".to_string()));
    assert_eq!(unread(&n.alice, &q).await, 1, "what was there at close counts as read");

    // Close again and reopen with /query: the same group, which bob and the phone share.
    n.alice.part(&q, None).await.unwrap();
    assert_eq!(n.alice.open_query(n.net, "bobnick").await.unwrap(), q);
    assert!(n.alice.buffers().await.iter().any(|b| b.id == q));
    n.alice.send(&q, "back again", None).await.unwrap();
    settle(&all).await;
    for (who, c, peer) in [("alice", &n.alice, bob_id), ("phone", &phone, bob_id), ("bob", &n.bob, alice_id)] {
        assert_eq!(query_gid(c, n.net, peer).await.as_ref(), Some(&shared), "{who} switched groups");
    }
    assert!(texts(&n.bob, &bob_q).await.contains(&"back again".to_string()));
    assert!(texts(&phone, &q).await.contains(&"back again".to_string()));
}

/// Taking the device you're on off a network (`/device remove` naming itself) is not you
/// leaving: you're still there on your other devices. No channel says "alicenick has left",
/// not for bob and not on her other device; bob just sees one device fewer.
#[tokio::test]
async fn a_device_removing_itself_is_not_me_leaving() {
    let n = setup().await;
    let general = n.alice.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    n.bob.join_channel(n.net, "#general").await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;

    let phone = n.dave().await;
    link_device(&n, &n.alice, &phone).await;
    let all = [&n.alice, &phone, &n.bob, &n.carol];
    settle(&all).await;
    let a_id = n.alice.inner.engine.lock().await.net(n.net).unwrap().my_member;
    assert_eq!(n.bob.names(&general).await.unwrap().iter().find(|m| m.id == a_id).unwrap().devices.len(), 2);

    let me = phone.devices(n.net).await.unwrap().into_iter().find(|d| d.this_device).unwrap();
    phone.remove_device(n.net, &me.fingerprint.to_hex(), None).await.unwrap();
    settle(&all).await;

    assert!(phone.networks().await.is_empty(), "the device is off the network");
    for (who, c) in [("alice", &n.alice), ("bob", &n.bob)] {
        let left: Vec<String> = texts(c, &general).await.into_iter().filter(|t| t.contains("has left")).collect();
        assert!(left.is_empty(), "{who} saw {left:?}");
    }
    assert_eq!(n.alice.devices(n.net).await.unwrap().len(), 1);
    let names = n.bob.names(&general).await.unwrap();
    let alice = names.iter().find(|m| m.id == a_id).unwrap();
    assert_eq!(alice.devices.len(), 1, "{names:?}");

    // Leaving the network for real still tells every channel.
    n.bob.leave_network(n.net, None).await.unwrap();
    settle(&[&n.alice, &n.bob, &n.carol]).await;
    let left: Vec<String> = texts(&n.alice, &general).await.into_iter().filter(|t| t.contains("has left")).collect();
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(left[0].contains("left the network"), "{left:?}");
}

/// The Dev panel (SPEC §10.1) lists every leaf of the network group: with a second device,
/// the same member ID shows twice, once per device fingerprint. The desktop's panel keyed
/// its rows by member ID and rendered nothing at all for such a network.
#[tokio::test]
async fn dev_info_lists_one_row_per_device() {
    let n = setup().await;
    let phone = n.dave().await;
    link_device(&n, &n.alice, &phone).await;
    settle(&[&n.alice, &phone, &n.bob, &n.carol]).await;
    let info = n.alice.dev_info(n.net).await.unwrap();
    let mine: Vec<_> = info.members.iter().filter(|m| m.member == info.my_member).collect();
    assert_eq!(mine.len(), 2, "{:?}", info.members);
    assert_ne!(mine[0].fingerprint, mine[1].fingerprint);
    assert!(mine.iter().all(|m| m.me && m.nick == "alicenick"));
}

/// Notices (not chat lines) in `b` on `c`.
async fn notices(c: &crate::Client, b: &BufferId) -> Vec<String> {
    c.history(b, 200).await.unwrap().into_iter().filter(|l| l.kind == LineKind::Notice).map(|l| l.text).collect()
}

/// `/device history` asks every other device of mine, so one that's closed (or gone) can't
/// leave it unanswered; the first answer wins and the rest stand down. Every step is said
/// in the buffer it was typed in: asked, what arrived (or that nothing new did), and that
/// nobody has answered yet.
#[tokio::test]
async fn device_history_asks_every_device_and_says_how_it_goes() {
    let n = setup().await;
    let general = n.alice.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let phone = n.dave().await;
    link_device(&n, &n.alice, &phone).await;
    let tablet_dir = tempfile::tempdir().unwrap();
    let tablet = client(&n.t, tablet_dir.path()).await;
    link_device(&n, &n.alice, &tablet).await;
    let all = [&n.alice, &phone, &tablet, &n.bob, &n.carol];
    settle(&all).await;
    // Something only the laptop has: three weeks old, before the phone's first week.
    {
        let mut e = n.alice.inner.engine.lock().await;
        let old = now_ms() - 21 * 24 * 3600 * 1000;
        let bob = e.t_member(n.net, "bobnick");
        e.apply_body(&GroupRef::from_buffer(&general).unwrap(), bob, MsgId::random(), old, AppBody::Privmsg { text: "ancient".into(), reply_to: None }, false);
    }

    // The tablet is closed: only the phone and the laptop poll.
    phone.request_history_in(&general, 30).await.unwrap();
    let said = notices(&phone, &general).await;
    assert!(said.iter().any(|t| t.starts_with("asked your other devices (") && t.ends_with("waiting for an answer")), "{said:?}");
    settle(&[&n.alice, &phone]).await;
    assert!(texts(&phone, &general).await.contains(&"ancient".to_string()));
    let said = notices(&phone, &general).await;
    assert_eq!(said.iter().filter(|t| t.starts_with("1 earlier message arrived from ")).count(), 1, "{said:?}");

    // The tablet opens, sees the request and the laptop's answer, and doesn't send its own.
    settle(&[&tablet]).await;
    assert!(tablet.inner.engine.lock().await.history_asks.is_empty());
    let sent = notices(&tablet, &BufferId::Network(n.net)).await;
    assert!(!sent.iter().any(|t| t.contains("the history it asked for")), "{sent:?}");
    settle(&[&n.alice, &phone]).await;
    let said = notices(&phone, &general).await;
    assert_eq!(said.iter().filter(|t| t.contains("arrived from") || t.contains("sent its history")).count(), 1, "{said:?}");

    // Asked again: nothing new, and it says so.
    phone.request_history_in(&general, 30).await.unwrap();
    settle(&[&n.alice, &phone]).await;
    let said = notices(&phone, &general).await;
    assert!(said.iter().any(|t| t.ends_with("sent its history: nothing you didn't already have")), "{said:?}");

    // Nobody else open: after a while, it says no answer yet (once).
    phone.request_history_in(&general, 30).await.unwrap();
    for w in phone.inner.engine.lock().await.history_waits.iter_mut() {
        w.at_ms -= devsync::HISTORY_NUDGE_MS + 1;
    }
    phone.poll_once().await.unwrap();
    phone.poll_once().await.unwrap();
    let said = notices(&phone, &general).await;
    assert_eq!(said.iter().filter(|t| t.starts_with("no answer to the history request yet")).count(), 1, "{said:?}");
}
