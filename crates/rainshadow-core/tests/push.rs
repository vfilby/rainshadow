//! Notifications (SPEC §8.9): wake caps published, kept, refreshed on membership change,
//! and posted to the relay after sends, against one shared `MemTransport`.

use std::sync::Arc;
use std::time::Duration;

use rainshadow_core::push::{MemWakeSink, NetworkPush, PushSettings};
use rainshadow_core::transport::{MemTransport, Transport};
use rainshadow_core::{BufferId, Client, ClientConfig, Event, NetworkId};
use rainshadow_proto::wake::{
    self as pw, ApnsEnv, KeyPair, PreviewTier, WakeLevel, open_cap, open_preview,
};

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
            apns_token: vec![token; 32],
            apns_env: ApnsEnv::Sandbox,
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
                (inner.apns_token[0], req.preview.map(|p| p.0))
            })
            .collect();
        v.sort();
        v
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
    let seeds = bob.push_notify_seeds().await;
    assert_eq!(
        seeds.len(),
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
    let p = seeds
        .iter()
        .find_map(|s| open_preview(&KeyPair::from_seed(*s), &sealed).ok())
        .expect("one of bob's seeds opens it");
    assert_eq!(p.network, "jpod");
    assert_eq!(p.channel.as_deref(), Some("#general"));
    assert_eq!(p.sender, "orca");
    assert_eq!(p.text.as_deref(), Some("pod passing the lighthouse"));
    assert!(!p.invite);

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
    let seeds2 = bob.push_notify_seeds().await;
    assert!(
        seeds2.iter().all(|s| !seeds.contains(s)),
        "new tier, new notify keys"
    );
    alice.send(&general, "secret text", None).await.unwrap();
    let wakes = w.wakes().await;
    let sealed = wakes[0].1.clone().unwrap();
    let p = seeds2
        .iter()
        .find_map(|s| open_preview(&KeyPair::from_seed(*s), &sealed).ok())
        .unwrap();
    assert_eq!(p.text, None);
    assert_eq!(p.sender, "orca");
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
    assert!(bob.push_notify_seeds().await.is_empty());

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
    let seeds = bob.push_notify_seeds().await;

    let pod = alice.create_channel(net, "#pod", true).await.unwrap();
    alice.invite(&pod, "tahlequah").await.unwrap();
    let wakes = w.wakes().await;
    assert_eq!(wakes.len(), 1);
    let p = seeds
        .iter()
        .find_map(|s| open_preview(&KeyPair::from_seed(*s), wakes[0].1.as_ref().unwrap()).ok())
        .unwrap();
    assert!(p.invite);
    assert_eq!(p.channel.as_deref(), Some("#pod"));
    assert_eq!(p.sender, "orca");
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
    bad.apns_token.clear();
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
