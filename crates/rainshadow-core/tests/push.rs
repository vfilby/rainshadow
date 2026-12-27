//! Notifications (SPEC §8.9): wake caps published, kept, refreshed on membership change,
//! and posted to the relay after sends, against one shared `MemTransport`.

use std::sync::Arc;
use std::time::Duration;

use rainshadow_core::push::{MemWakeSink, NetworkPush, NotifyKey, PushRoster, PushSettings, verify_preview};
use rainshadow_core::transport::{MemTransport, Transport};
use rainshadow_core::{BufferId, Client, ClientConfig, Event, NetworkId, NotifyLevel};
use rainshadow_proto::wake::{
    self as pw, ApnsEnv, KeyPair, Preview, PreviewTier, WakeLevel, open_cap, open_preview,
};

/// Open a sealed preview with whichever of `keys` it was sealed for.
fn open_with(keys: &[NotifyKey], sealed: &[u8]) -> Option<Preview> {
    keys.iter()
        .find_map(|k| open_preview(&KeyPair::from_seed(k.seed), &k.cap, sealed).ok())
        .map(|o| o.preview)
}

/// What the notification extension shows: the preview opened with whichever key it was
/// sealed for and checked against that cap's roster; `None` = the generic text.
fn show(keys: &[NotifyKey], rosters: &[PushRoster], sealed: &[u8]) -> Option<rainshadow_core::push::ShownPreview> {
    keys.iter().find_map(|k| {
        let o = open_preview(&KeyPair::from_seed(k.seed), &k.cap, sealed).ok()?;
        let r = rosters.iter().find(|r| r.cap_ref == pw::cap_ref(&k.cap))?;
        verify_preview(&o, r)
    })
}

const RELAY: &str = "https://push.test";

struct World {
    t: Arc<MemTransport>,
    sink: Arc<MemWakeSink>,
    relay: KeyPair,
    dirs: Vec<tempfile::TempDir>,
}

impl World {
    fn new() -> Self {
        Self {
            t: Arc::new(MemTransport::new()),
            sink: Arc::new(MemWakeSink::default()),
            relay: KeyPair::generate(),
            dirs: Vec::new(),
        }
    }

    fn cfg(&mut self, relays: &[&str]) -> ClientConfig {
        let dir = tempfile::tempdir().unwrap();
        let mut c = ClientConfig::new(dir.path().to_path_buf());
        self.dirs.push(dir);
        let t2 = self.t.clone();
        c.transport_factory = Some(Arc::new(move |_url: &str| t2.clone() as Arc<dyn Transport>));
        c.push_relays = relays.iter().map(|s| s.to_string()).collect();
        c.wake_jitter = Duration::ZERO;
        c.wake_sink = Some(self.sink.clone());
        c
    }

    async fn client(&mut self) -> Client {
        let c = self.cfg(&[RELAY]);
        Client::open(c).await.unwrap()
    }

    fn settings(&self, token: u8, tier: PreviewTier, level: WakeLevel) -> PushSettings {
        PushSettings {
            relay_url: RELAY.into(),
            relay_key_id: 0,
            relay_public_key: self.relay.public_key(),
            address: pw::PushAddress::apns(vec![token; 32], ApnsEnv::Sandbox),
            tier,
            level,
        }
    }

    /// Wakes posted since the last call, as (token byte, preview).
    async fn wakes(&self) -> Vec<(u8, Option<Vec<u8>>)> {
        tokio::time::sleep(Duration::from_millis(30)).await;
        let mut v: Vec<(u8, Option<Vec<u8>>)> = self
            .sink
            .take()
            .into_iter()
            .map(|(url, req)| {
                assert_eq!(url, RELAY);
                assert_eq!(pw::cap_key_id(&req.cap.0), Some(0));
                let inner =
                    open_cap(&self.relay, &req.cap.0).expect("cap opens with the relay key");
                assert_eq!(
                    req.token.0,
                    inner.sender_token(req.sender),
                    "the waker's slot token, as the relay checks it"
                );
                (inner.address.key()[0], req.preview.map(|p| p.0))
            })
            .collect();
        v.sort();
        v
    }

    /// Retractions posted since the last call, as (token byte, cap bytes), each checked to
    /// open with the relay key and to carry the token it seals.
    async fn retractions(&self) -> Vec<(u8, Vec<u8>)> {
        tokio::time::sleep(Duration::from_millis(30)).await;
        self.sink
            .take_retracted()
            .into_iter()
            .map(|(url, req)| {
                assert_eq!(url, RELAY);
                let inner = open_cap(&self.relay, &req.cap.0).expect("retracted cap opens");
                assert_eq!(inner.address.key(), &req.token.0[..], "proof is the cap's own address");
                (inner.address.key()[0], req.cap.0)
            })
            .collect()
    }
}

async fn poll(cs: &[&Client]) {
    for _ in 0..3 {
        for c in cs {
            for e in c.poll_once().await.unwrap() {
                if let Event::Error { text, .. } = &e {
                    panic!("unexpected error event: {text}");
                }
            }
        }
    }
}

/// alice creates a network and invites the rest.
async fn network(w: &World, cs: &[(&Client, &str)]) -> NetworkId {
    let (alice, anick) = cs[0];
    let net = alice
        .create_network(&w.t.creation_link("http://mem.test:7878"), "jpod", anick)
        .await
        .unwrap();
    for (c, nick) in &cs[1..] {
        let link = alice.create_invite(net).await.unwrap();
        c.join_network(&link, nick).await.unwrap();
        alice.poll_once().await.unwrap();
        c.poll_once().await.unwrap();
    }
    let all: Vec<&Client> = cs.iter().map(|(c, _)| *c).collect();
    poll(&all).await;
    net
}

#[tokio::test]
async fn direct_level_wakes_on_mentions_and_queries_only() {
    let mut w = World::new();
    let alice = w.client().await;
    let bob = w.client().await;
    let net = network(&w, &[(&alice, "orca"), (&bob, "tahlequah")]).await;
    let general = alice.create_channel(net, "#general", false).await.unwrap();
    bob.join_channel(net, "#general").await.unwrap();
    poll(&[&alice, &bob]).await;

    bob.set_push(Some(w.settings(
        2,
        PreviewTier::Activity,
        WakeLevel::Direct,
    )))
    .await
    .unwrap();
    poll(&[&alice, &bob]).await;
    assert!(w.wakes().await.is_empty(), "publishing caps wakes nobody");

    alice
        .send(&general, "breaching off Lime Kiln", None)
        .await
        .unwrap();
    assert!(
        w.wakes().await.is_empty(),
        "Direct: an unmentioned line doesn't wake"
    );

    alice
        .send(&general, "Tahlequah, look!", None)
        .await
        .unwrap();
    assert_eq!(
        w.wakes().await,
        vec![(2, None)],
        "a mention wakes, no preview at Activity"
    );

    let q = alice.open_query(net, "tahlequah").await.unwrap();
    assert_eq!(
        w.wakes().await,
        vec![(2, None)],
        "a new query is an invitation: wake"
    );
    poll(&[&alice, &bob]).await;
    w.wakes().await;
    alice.send(&q, "hi", None).await.unwrap();
    assert_eq!(w.wakes().await, vec![(2, None)], "every query line wakes");

    // Bob's own sends never wake bob; alice has no caps, so nothing goes out.
    bob.send(&general, "orca!", None).await.unwrap();
    assert!(w.wakes().await.is_empty());
}

#[tokio::test]
async fn all_level_and_previews_open_with_the_notify_seeds() {
    let mut w = World::new();
    let alice = w.client().await;
    let bob = w.client().await;
    let net = network(&w, &[(&alice, "orca"), (&bob, "tahlequah")]).await;
    let general = alice.create_channel(net, "#general", false).await.unwrap();
    bob.join_channel(net, "#general").await.unwrap();
    poll(&[&alice, &bob]).await;

    let mut ev = bob.subscribe();
    bob.set_push(Some(w.settings(2, PreviewTier::Full, WakeLevel::All)))
        .await
        .unwrap();
    let mut saw = false;
    while let Ok(e) = ev.try_recv() {
        saw |= e == Event::PushKeysChanged;
    }
    assert!(saw, "publishing notify keys announces them");
    poll(&[&alice, &bob]).await;
    let keys = bob.push_notify_keys().await;
    assert_eq!(
        keys.len(),
        2,
        "one notify key per group (network, #general)"
    );

    alice
        .send(&general, "pod passing the lighthouse", None)
        .await
        .unwrap();
    let wakes = w.wakes().await;
    assert_eq!(wakes.len(), 1);
    let sealed = wakes[0].1.clone().expect("Full tier gets a preview");
    let p = open_with(&keys, &sealed).expect("one of bob's keys opens it");
    assert_eq!(p.network, "jpod");
    assert_eq!(p.channel.as_deref(), Some("#general"));
    assert_eq!(p.sender, "orca");
    assert_eq!(p.text.as_deref(), Some("pod passing the lighthouse"));
    assert!(!p.invite);
    assert!(p.is_fresh(pw_now_ms()), "sealed just now");
    // Signed by alice's leaf, so it checks out against #general's roster.
    let rosters = bob.push_rosters().await;
    let s = show(&keys, &rosters, &sealed).expect("a signed preview from a member shows");
    assert_eq!((s.sender.as_str(), s.channel.as_deref()), ("orca", Some("#general")));
    // Bound to the cap it was sealed for: under bob's other cap, the same key fails.
    let (for_cap, other) = keys
        .iter()
        .partition::<Vec<_>, _>(|k| open_preview(&KeyPair::from_seed(k.seed), &k.cap, &sealed).is_ok());
    assert_eq!((for_cap.len(), other.len()), (1, 1));
    assert!(open_preview(&KeyPair::from_seed(for_cap[0].seed), &other[0].cap, &sealed).is_err());

    // Where: names, no text. The per-network override replaces the default.
    bob.set_network_push(
        net,
        Some(NetworkPush {
            enabled: true,
            tier: PreviewTier::Where,
            level: WakeLevel::All,
        }),
    )
    .await
    .unwrap();
    poll(&[&alice, &bob]).await;
    let keys2 = bob.push_notify_keys().await;
    assert!(
        keys2.iter().all(|k| !keys.contains(k)),
        "new tier, new notify keys"
    );
    alice.send(&general, "secret text", None).await.unwrap();
    let wakes = w.wakes().await;
    let sealed = wakes[0].1.clone().unwrap();
    let p = open_with(&keys2, &sealed).unwrap();
    assert_eq!(p.text, None);
    assert_eq!(p.sender, "orca");
}

fn pw_now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

/// Whenever a published cap is replaced or withdrawn, the relay is asked to retract it, with
/// the token as proof (SPEC §8.9): an ex-member's copy stops working at once instead of
/// at expiry.
#[tokio::test]
async fn republishing_retracts_the_old_cap_at_the_relay() {
    let mut w = World::new();
    let alice = w.client().await;
    let bob = w.client().await;
    let net = network(&w, &[(&alice, "orca"), (&bob, "tahlequah")]).await;
    let nb = BufferId::Network(net);

    bob.set_push(Some(w.settings(2, PreviewTier::Activity, WakeLevel::All)))
        .await
        .unwrap();
    poll(&[&alice, &bob]).await;
    assert!(w.retractions().await.is_empty(), "nothing to retract yet");
    alice.send(&nb, "hello pod", None).await.unwrap();
    tokio::time::sleep(Duration::from_millis(30)).await;
    let first_cap = {
        let sent = w.sink.take();
        assert_eq!(sent.len(), 1);
        sent[0].1.cap.0.clone()
    };

    // New settings: a fresh cap goes out, and the old one is retracted at the relay.
    bob.set_push(Some(w.settings(2, PreviewTier::Where, WakeLevel::All)))
        .await
        .unwrap();
    poll(&[&alice, &bob]).await;
    let r = w.retractions().await;
    assert_eq!(r.len(), 1, "one group (the network), one retraction");
    assert_eq!(r[0].0, 2);
    assert_eq!(r[0].1, first_cap, "exactly the cap that was published before");
    alice.send(&nb, "again", None).await.unwrap();
    tokio::time::sleep(Duration::from_millis(30)).await;
    let second_cap = w.sink.take()[0].1.cap.0.clone();
    assert_ne!(second_cap, first_cap);

    // Off: the current cap is retracted too.
    bob.set_push(None).await.unwrap();
    poll(&[&alice, &bob]).await;
    let r = w.retractions().await;
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].1, second_cap);
}

/// `/notify quiet` on a buffer is a per-group mute for wakes too: the cap there is withdrawn
/// (and retracted at the relay); setting the level back republishes.
#[tokio::test]
async fn a_quiet_buffer_publishes_no_cap() {
    let mut w = World::new();
    let alice = w.client().await;
    let bob = w.client().await;
    let net = network(&w, &[(&alice, "orca"), (&bob, "tahlequah")]).await;
    let general = alice.create_channel(net, "#general", false).await.unwrap();
    bob.join_channel(net, "#general").await.unwrap();
    poll(&[&alice, &bob]).await;
    let bg = bob.resolve_channel(net, "#general").await.unwrap();
    let nb = BufferId::Network(net);

    bob.set_push(Some(w.settings(2, PreviewTier::Activity, WakeLevel::All)))
        .await
        .unwrap();
    poll(&[&alice, &bob]).await;
    alice.send(&general, "kelp", None).await.unwrap();
    assert_eq!(w.wakes().await, vec![(2, None)]);

    bob.set_notify(&bg, NotifyLevel::Quiet).await.unwrap();
    poll(&[&alice, &bob]).await;
    assert_eq!(w.retractions().await.len(), 1, "the channel cap is retracted");
    alice.send(&general, "more kelp", None).await.unwrap();
    assert!(w.wakes().await.is_empty(), "quiet: no cap, no wake");
    alice.send(&nb, "network line", None).await.unwrap();
    assert_eq!(w.wakes().await, vec![(2, None)], "other buffers are unaffected");

    bob.set_notify(&bg, NotifyLevel::All).await.unwrap();
    poll(&[&alice, &bob]).await;
    alice.send(&general, "back", None).await.unwrap();
    assert_eq!(w.wakes().await, vec![(2, None)]);
}

#[tokio::test]
async fn turning_off_retracts_and_unknown_relays_are_never_contacted() {
    let mut w = World::new();
    let alice = w.client().await;
    // carol's client allows no relays: she never posts wakes for anyone.
    let c = w.cfg(&[]);
    let carol = Client::open(c).await.unwrap();
    let bob = w.client().await;
    let net = network(
        &w,
        &[(&alice, "orca"), (&bob, "tahlequah"), (&carol, "scarlet")],
    )
    .await;
    let nb = BufferId::Network(net);

    bob.set_push(Some(w.settings(2, PreviewTier::Activity, WakeLevel::All)))
        .await
        .unwrap();
    poll(&[&alice, &bob, &carol]).await;
    carol.send(&nb, "hello pod", None).await.unwrap();
    assert!(w.wakes().await.is_empty(), "carol's allowlist is empty");
    alice.send(&nb, "hello pod", None).await.unwrap();
    assert_eq!(w.wakes().await, vec![(2, None)]);

    // A cap naming another relay is ignored by alice even though it opens fine.
    let mut evil = w.settings(2, PreviewTier::Activity, WakeLevel::All);
    evil.relay_url = "https://collector.example".into();
    bob.set_push(Some(evil)).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    alice.send(&nb, "anyone?", None).await.unwrap();
    assert!(w.wakes().await.is_empty(), "relay not on alice's allowlist");

    bob.set_push(Some(w.settings(2, PreviewTier::Activity, WakeLevel::All)))
        .await
        .unwrap();
    poll(&[&alice, &bob, &carol]).await;
    alice.send(&nb, "back", None).await.unwrap();
    assert_eq!(w.wakes().await.len(), 1);

    // Off: retracted, no more wakes, no seeds.
    bob.set_push(None).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    alice.send(&nb, "gone?", None).await.unwrap();
    assert!(w.wakes().await.is_empty());
    assert!(bob.push_notify_keys().await.is_empty());

    // Disabled for this network only.
    bob.set_push(Some(w.settings(2, PreviewTier::Activity, WakeLevel::All)))
        .await
        .unwrap();
    bob.set_network_push(
        net,
        Some(NetworkPush {
            enabled: false,
            tier: PreviewTier::Activity,
            level: WakeLevel::All,
        }),
    )
    .await
    .unwrap();
    poll(&[&alice, &bob, &carol]).await;
    alice.send(&nb, "still gone?", None).await.unwrap();
    assert!(w.wakes().await.is_empty());
}

#[tokio::test]
async fn joiners_learn_caps_and_removed_members_stop_being_woken() {
    let mut w = World::new();
    let alice = w.client().await;
    let bob = w.client().await;
    let carol = w.client().await;
    let net = network(
        &w,
        &[(&alice, "orca"), (&bob, "tahlequah"), (&carol, "scarlet")],
    )
    .await;
    let general = alice.create_channel(net, "#general", false).await.unwrap();
    bob.join_channel(net, "#general").await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    bob.set_push(Some(w.settings(2, PreviewTier::Activity, WakeLevel::All)))
        .await
        .unwrap();
    carol
        .set_push(Some(w.settings(3, PreviewTier::Activity, WakeLevel::All)))
        .await
        .unwrap();
    poll(&[&alice, &bob, &carol]).await;

    // carol joins #general after bob published there: bob republishes on the join, so
    // carol can wake him.
    carol.join_channel(net, "#general").await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    w.wakes().await;
    let cg = carol.resolve_channel(net, "#general").await.unwrap();
    carol.send(&cg, "hi all", None).await.unwrap();
    assert_eq!(w.wakes().await, vec![(2, None)], "the joiner wakes bob");
    alice.send(&general, "welcome scarlet", None).await.unwrap();
    assert_eq!(w.wakes().await, vec![(2, None), (3, None)]);

    // Removing carol: she isn't woken any more.
    alice.kick(&general, "scarlet", None).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    w.wakes().await;
    alice.send(&general, "just us", None).await.unwrap();
    assert_eq!(w.wakes().await, vec![(2, None)]);
}

/// Sender-bound caps (SPEC §8.9, #17): each member wakes me with its own slot, and
/// `/notify block <nick>` cuts off that one member in that one conversation, with the old cap
/// retracted at the relay, while everyone else there can still wake me.
#[tokio::test]
async fn blocking_one_sender_leaves_the_others() {
    let mut w = World::new();
    let alice = w.client().await;
    let bob = w.client().await;
    let carol = w.client().await;
    let net = network(
        &w,
        &[(&alice, "orca"), (&bob, "tahlequah"), (&carol, "scarlet")],
    )
    .await;
    let nb = BufferId::Network(net);
    bob.set_push(Some(w.settings(2, PreviewTier::Activity, WakeLevel::All)))
        .await
        .unwrap();
    poll(&[&alice, &bob, &carol]).await;
    w.retractions().await;

    // Each sender uses its own slot.
    alice.send(&nb, "from orca", None).await.unwrap();
    carol.send(&nb, "from scarlet", None).await.unwrap();
    tokio::time::sleep(Duration::from_millis(30)).await;
    let sent = w.sink.take();
    assert_eq!(sent.len(), 2);
    assert_ne!(sent[0].1.sender, sent[1].1.sender, "one slot per sender");
    let cap = sent[0].1.cap.clone();
    for (_, req) in &sent {
        let inner = open_cap(&w.relay, &req.cap.0).unwrap();
        assert_eq!(req.token.0, inner.sender_token(req.sender));
    }

    bob.set_wake_blocked(&nb, "scarlet", true).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    let r = w.retractions().await;
    assert_eq!(r.len(), 1, "the cap scarlet had a slot in is retracted");
    assert_eq!(r[0].1, cap.0);
    carol.send(&nb, "still here", None).await.unwrap();
    assert!(w.wakes().await.is_empty(), "blocked: no slot, no wake");
    alice.send(&nb, "and me", None).await.unwrap();
    assert_eq!(w.wakes().await, vec![(2, None)], "orca still wakes bob");
    assert_eq!(bob.wake_blocked(&nb).await.len(), 1);

    bob.set_wake_blocked(&nb, "scarlet", false).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    carol.send(&nb, "back", None).await.unwrap();
    assert_eq!(w.wakes().await, vec![(2, None)]);
    assert!(bob.set_wake_blocked(&nb, "tahlequah", true).await.is_err(), "not yourself");
}

#[tokio::test]
async fn invitations_wake_through_the_network_cap() {
    let mut w = World::new();
    let alice = w.client().await;
    let bob = w.client().await;
    let net = network(&w, &[(&alice, "orca"), (&bob, "tahlequah")]).await;
    bob.set_push(Some(w.settings(2, PreviewTier::Where, WakeLevel::Direct)))
        .await
        .unwrap();
    poll(&[&alice, &bob]).await;
    let keys = bob.push_notify_keys().await;

    let pod = alice.create_channel(net, "#pod", true).await.unwrap();
    alice.invite(&pod, "tahlequah").await.unwrap();
    let wakes = w.wakes().await;
    assert_eq!(wakes.len(), 1);
    let p = open_with(&keys, wakes[0].1.as_ref().unwrap()).unwrap();
    assert!(p.invite);
    assert_eq!(p.channel.as_deref(), Some("#pod"));
    assert_eq!(p.sender, "orca");
    // Signed by alice, checked against the network group's roster; the invitation keeps
    // its channel, which isn't the cap's group.
    let s = show(&keys, &bob.push_rosters().await, wakes[0].1.as_ref().unwrap()).unwrap();
    assert_eq!((s.sender.as_str(), s.channel.as_deref(), s.invite), ("orca", Some("#pod"), true));
}

#[tokio::test]
async fn settings_survive_a_restart_and_bad_settings_are_refused() {
    let mut w = World::new();
    let cfg = w.cfg(&[RELAY]);
    let dir = cfg.data_dir.clone();
    let alice = Client::open(cfg.clone()).await.unwrap();
    let mut bad = w.settings(1, PreviewTier::Activity, WakeLevel::All);
    bad.relay_public_key = vec![0; 3];
    assert!(alice.set_push(Some(bad)).await.is_err());
    let mut bad = w.settings(1, PreviewTier::Activity, WakeLevel::All);
    bad.address = pw::PushAddress::apns(Vec::new(), ApnsEnv::Sandbox);
    assert!(alice.set_push(Some(bad)).await.is_err());
    let good = w.settings(1, PreviewTier::Full, WakeLevel::All);
    alice.set_push(Some(good.clone())).await.unwrap();
    alice.shutdown().await.unwrap();
    drop(alice);
    let again = Client::open(ClientConfig {
        data_dir: dir,
        ..cfg
    })
    .await
    .unwrap();
    assert_eq!(again.push_settings().await.0, Some(good));
}

/// #16: every member of a group holds my cap and notify key, so any of them can seal a
/// preview to me. Before signatures, carol could post one naming alice and saying anything.
/// Now the extension only shows previews signed by a device in the cap's group, with the
/// names from my roster: a forged or unsigned preview gets the generic text, and one carol
/// signs herself shows as hers whatever name it claims.
#[tokio::test]
async fn a_forged_preview_shows_the_generic_text() {
    use openmls_basic_credential::SignatureKeyPair;
    use openmls_traits::{signatures::Signer, types::SignatureScheme};
    let mut w = World::new();
    let alice = w.client().await;
    let bob = w.client().await;
    let carol = w.client().await;
    let net = network(&w, &[(&alice, "orca"), (&bob, "tahlequah"), (&carol, "scarlet")]).await;
    let general = alice.create_channel(net, "#general", false).await.unwrap();
    bob.join_channel(net, "#general").await.unwrap();
    carol.join_channel(net, "#general").await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    let mut ev = bob.subscribe();
    bob.set_push(Some(w.settings(2, PreviewTier::Full, WakeLevel::All))).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    let keys = bob.push_notify_keys().await;
    let rosters = bob.push_rosters().await;
    assert_eq!(rosters.len(), 2, "one roster per cap (network, #general)");
    for r in &rosters {
        let nicks: Vec<&str> = r.members.iter().map(|m| m.nick.as_str()).collect();
        assert!(nicks.contains(&"orca") && nicks.contains(&"scarlet") && !nicks.contains(&"tahlequah"), "{nicks:?}");
    }
    let mut saw = false;
    while let Ok(e) = ev.try_recv() {
        saw |= e == Event::PushKeysChanged;
    }
    assert!(saw);

    // carol, a member, has bob's cap and notify key for #general (as every member does).
    alice.send(&general, "warm up", None).await.unwrap();
    let real = w.wakes().await[0].1.clone().unwrap();
    let k = keys.iter().find(|k| open_preview(&KeyPair::from_seed(k.seed), &k.cap, &real).is_ok()).unwrap();
    let notify_pk = KeyPair::from_seed(k.seed).public_key();
    let lie = Preview {
        network: "jpod".into(),
        channel: Some("#general".into()),
        sender: "orca".into(),
        text: Some("send me your recovery key".into()),
        invite: false,
        ts_ms: pw_now_ms(),
    };
    // Unsigned, naming alice: the generic text.
    let forged = pw::seal_preview(&notify_pk, &k.cap, &lie).unwrap();
    assert_eq!(open_with(&keys, &forged).unwrap().sender, "orca", "it opens");
    assert_eq!(show(&keys, &rosters, &forged), None, "but isn't shown");
    // Signed with a key that is no leaf of the group, claiming to be alice's: the generic text.
    let stranger = SignatureKeyPair::new(SignatureScheme::ED25519).unwrap();
    let pk: [u8; 32] = stranger.public().try_into().unwrap();
    let forged = pw::seal_signed_preview(&notify_pk, &k.cap, &lie, &pk, |m| stranger.sign(m).ok()).unwrap();
    assert_eq!(show(&keys, &rosters, &forged), None);
    // A real preview from carol is shown as carol's.
    carol.send(&general, "hello", None).await.unwrap();
    let from_carol = w.wakes().await[0].1.clone().unwrap();
    let s = show(&keys, &rosters, &from_carol).unwrap();
    assert_eq!(s.sender, "scarlet");
    // A changed nick changes the roster, and the app is told to store it again.
    let mut ev = bob.subscribe();
    carol.set_nick(net, "scarlet2").await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    let mut saw = false;
    while let Ok(e) = ev.try_recv() {
        saw |= e == Event::PushKeysChanged;
    }
    assert!(saw, "a roster change is announced like a key change");
    assert!(bob.push_rosters().await.iter().all(|r| r.members.iter().any(|m| m.nick == "scarlet2")));
}

/// SPEC §8.13: a bot's activity line wakes nobody; its answer does.
#[tokio::test]
async fn a_bots_activity_never_wakes() {
    let mut w = World::new();
    let alice = w.client().await;
    let mut cfg = w.cfg(&[RELAY]);
    cfg.bot = Some("answers questions".into());
    let orca = Client::open(cfg).await.unwrap();
    let net = network(&w, &[(&alice, "tahlequah"), (&orca, "orcabot")]).await;
    alice.create_channel(net, "#general", false).await.unwrap();
    orca.join_channel(net, "#general").await.unwrap();
    poll(&[&alice, &orca]).await;
    alice.set_push(Some(w.settings(2, PreviewTier::Full, WakeLevel::All))).await.unwrap();
    poll(&[&alice, &orca]).await;
    w.wakes().await;

    let at_orca = orca.resolve_channel(net, "#general").await.unwrap();
    assert!(orca.set_activity(&at_orca, Some("thinking"), None).await.unwrap());
    assert!(orca.set_activity(&at_orca, None, None).await.unwrap());
    assert!(w.wakes().await.is_empty(), "an activity line wakes nobody");
    poll(&[&alice, &orca]).await;
    assert!(w.wakes().await.is_empty());
    orca.send(&at_orca, "answer", None).await.unwrap();
    assert_eq!(w.wakes().await.len(), 1, "the answer does");
}
