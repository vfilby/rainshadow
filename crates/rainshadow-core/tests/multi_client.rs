//! Multi-client scenarios against one shared `MemTransport` (simulated server).

use std::path::Path;
use std::sync::Arc;

use rainshadow_core::transport::{MemTransport, Transport};
use rainshadow_core::{BufferId, ChatLine, Client, ClientConfig, Event, LineKind, NetworkId};

fn cfg(t: &Arc<MemTransport>, dir: &Path) -> ClientConfig {
    let mut c = ClientConfig::new(dir.to_path_buf());
    let t2 = t.clone();
    c.transport_factory = Some(Arc::new(move |_url: &str, _tok: &str| {
        t2.clone() as Arc<dyn Transport>
    }));
    c
}

async fn client(t: &Arc<MemTransport>, dir: &Path) -> Client {
    Client::open(cfg(t, dir)).await.unwrap()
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

fn texts(lines: &[ChatLine]) -> Vec<String> {
    lines
        .iter()
        .filter(|l| l.kind != LineKind::Notice)
        .map(|l| format!("{}: {}", l.nick, l.text))
        .collect()
}

/// `c`'s buffer for a channel typed as `name` (`#name` or `#name~tag`).
async fn chan(c: &Client, net: NetworkId, name: &str) -> BufferId {
    c.resolve_channel(net, name).await.unwrap()
}

struct Net {
    t: Arc<MemTransport>,
    _dirs: Vec<tempfile::TempDir>,
    alice: Client,
    bob: Client,
    carol: Client,
    net: NetworkId,
}

/// alice creates "fnet" and invites bob and carol.
async fn setup() -> Net {
    let t = Arc::new(MemTransport::new());
    let dirs: Vec<tempfile::TempDir> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let alice = client(&t, dirs[0].path()).await;
    let bob = client(&t, dirs[1].path()).await;
    let carol = client(&t, dirs[2].path()).await;
    alice.add_server("http://mem.test:7878", "tok").await.unwrap();
    let net = alice
        .create_network(None, "fnet-network", "alicenick")
        .await
        .unwrap();

    for (c, nick) in [(&bob, "bobnick"), (&carol, "carolnick")] {
        let link = alice.create_invite(net).await.unwrap();
        assert!(link.starts_with("rainshadow://mem.test:7878/join?"));
        c.join_network(&link, nick).await.unwrap();
        // inviter accepts, joiner completes
        alice.poll_once().await.unwrap();
        let evs = c.poll_once().await.unwrap();
        assert!(
            evs.iter().any(|e| matches!(e, Event::NetworkJoined(i) if i.id == net)),
            "joiner should get NetworkJoined: {evs:?}"
        );
        assert!(evs.iter().any(|e| matches!(e, Event::BufferOpened(b) if b.id == BufferId::Network(net))));
    }
    poll(&[&alice, &bob, &carol]).await;
    Net {
        t,
        _dirs: dirs,
        alice,
        bob,
        carol,
        net,
    }
}

#[tokio::test]
async fn joining_a_network_twice_is_refused() {
    let n = setup().await;
    // A member re-using a fresh invite from the same inviter.
    let link = n.alice.create_invite(n.net).await.unwrap();
    let err = n.bob.join_network(&link, "bobnick").await.unwrap_err();
    assert!(err.to_string().contains("already on fnet-network"), "{err}");
    // The inviter's own link, too.
    let err = n.alice.join_network(&link, "again").await.unwrap_err();
    assert!(err.to_string().contains("already on"), "{err}");
    // Nothing was admitted: still three members.
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    assert_eq!(n.alice.names(&BufferId::Network(n.net)).await.unwrap().len(), 3);
}

#[tokio::test]
async fn network_invite_join_and_nicks() {
    let n = setup().await;
    for c in [&n.alice, &n.bob, &n.carol] {
        let nets = c.networks().await;
        assert_eq!(nets.len(), 1);
        assert_eq!(nets[0].name, "fnet-network");
        assert_eq!(nets[0].member_count, 3);
        let names: Vec<String> = c
            .names(&BufferId::Network(n.net))
            .await
            .unwrap()
            .into_iter()
            .map(|m| format!("{}{}", if m.op { "@" } else { "" }, m.nick))
            .collect();
        assert_eq!(names, vec!["@alicenick", "bobnick", "carolnick"], "{names:?}");
    }
    assert!(n.alice.networks().await[0].i_am_op);
    assert!(!n.bob.networks().await[0].i_am_op);

    // nick change + collision handling
    n.bob.set_nick(n.net, "robert").await.unwrap();
    n.carol.set_nick(n.net, "Robert").await.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    let names: Vec<String> = n
        .alice
        .names(&BufferId::Network(n.net))
        .await
        .unwrap()
        .into_iter()
        .map(|m| m.nick)
        .collect();
    assert!(names.contains(&"robert".to_string()), "{names:?}");
    assert!(names.iter().any(|x| x.starts_with("Robert~")), "{names:?}");

    // ops
    n.alice.set_op(n.net, "robert", true).await.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    assert!(n.bob.networks().await[0].i_am_op);
    assert!(n.carol.set_op(n.net, "alicenick", false).await.is_err());

    // whois / fingerprints agree across clients
    let a_self = n.alice.whois(n.net, "alicenick").await.unwrap();
    let b_view = n.bob.whois(n.net, "alicenick").await.unwrap();
    assert_eq!(a_self.fingerprint, b_view.fingerprint);
    assert_eq!(a_self.fingerprint, n.alice.networks().await[0].my_fingerprint);
}

#[tokio::test]
async fn open_channel_messages_threads_edits_reactions() {
    let n = setup().await;
    let general = n.alice.create_channel(n.net, "#General", false).await.unwrap();
    assert_eq!(general, chan(&n.alice, n.net, "#general").await);
    poll(&[&n.alice, &n.bob, &n.carol]).await;

    let list = n.bob.list_channels(n.net).await.unwrap();
    assert_eq!(list.len(), 1);
    assert!(!list[0].joined);
    assert!(n.bob.join_channel(n.net, "#nope").await.is_err());
    n.bob.join_channel(n.net, "#general").await.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    n.carol.join_channel(n.net, "general").await.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    for c in [&n.alice, &n.bob, &n.carol] {
        assert_eq!(c.names(&general).await.unwrap().len(), 3);
    }

    let root = n.alice.send(&general, "hello rainshadow", None).await.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    let bob_hist = n.bob.history(&general, 50).await.unwrap();
    assert_eq!(texts(&bob_hist), vec!["alicenick: hello rainshadow"]);
    let line = bob_hist.iter().find(|l| l.id == Some(root)).unwrap();
    assert!(!line.mine);

    // threaded replies
    let r1 = n.bob.send(&general, "reply one", Some(root)).await.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    let _r2 = n.carol.send_action(&general, "waves", Some(r1)).await.unwrap();
    let evs = {
        n.carol.poll_once().await.unwrap();
        n.alice.poll_once().await.unwrap()
    };
    assert!(
        evs.iter().any(|e| matches!(e, Event::LineUpdated(l) if l.id == Some(root) && l.reply_count == 2)),
        "ancestor reply count should update: {evs:?}"
    );
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    let th = n.alice.thread(&general, root).await.unwrap();
    assert_eq!(th.len(), 3);
    assert_eq!(th[2].kind, LineKind::Action);
    assert_eq!(th[2].reply_to, Some(r1));
    let hist = n.alice.history(&general, 50).await.unwrap();
    assert_eq!(hist.iter().find(|l| l.id == Some(root)).unwrap().reply_count, 2);
    // prefix resolution
    let pfx = &root.to_hex()[..8];
    assert_eq!(n.carol.resolve_msgid(&general, pfx).await.unwrap(), root);

    // edit (own only) and reactions
    assert!(n.bob.edit(&general, root, "hijack").await.is_err());
    n.alice.edit(&general, root, "hello, rainshadow!").await.unwrap();
    n.bob.react(&general, root, "🐦‍⬛", false).await.unwrap();
    n.carol.react(&general, root, "🐦‍⬛", false).await.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    for c in [&n.alice, &n.bob, &n.carol] {
        let h = c.history(&general, 50).await.unwrap();
        let l = h.iter().find(|l| l.id == Some(root)).unwrap();
        assert_eq!(l.text, "hello, rainshadow!");
        assert!(l.edited);
        assert_eq!(l.reactions.len(), 1);
        assert_eq!(l.reactions[0].nicks.len(), 2);
    }
    n.carol.react(&general, root, "🐦‍⬛", true).await.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    let h = n.alice.history(&general, 50).await.unwrap();
    assert_eq!(
        h.iter().find(|l| l.id == Some(root)).unwrap().reactions[0].nicks,
        vec!["bobnick".to_string()]
    );

    // topic
    n.bob.set_topic(&general, "ravens only").await.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    let bi = n.carol.buffers().await;
    let g = bi.iter().find(|b| b.id == general).unwrap();
    assert_eq!(g.topic.as_deref(), Some("ravens only"));
    // notices are in history
    assert!(n
        .carol
        .history(&general, 100)
        .await
        .unwrap()
        .iter()
        .any(|l| l.kind == LineKind::Notice && l.nick == "-->"));

    // part: carol leaves, the others commit her removal, chat continues
    n.carol.part(&general, Some("bye")).await.unwrap();
    assert!(!n.carol.buffers().await.iter().any(|b| b.id == general));
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    assert_eq!(n.alice.names(&general).await.unwrap().len(), 2);
    assert_eq!(n.bob.names(&general).await.unwrap().len(), 2);
    n.bob.send(&general, "after part", None).await.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    assert!(texts(&n.alice.history(&general, 50).await.unwrap())
        .contains(&"bobnick: after part".to_string()));
    // carol can re-join
    n.carol.join_channel(n.net, "#general").await.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    assert_eq!(n.alice.names(&general).await.unwrap().len(), 3);
}

#[tokio::test]
async fn closed_channel_and_query() {
    let n = setup().await;
    let secret = n.alice.create_channel(n.net, "#secret", true).await.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    assert!(n.bob.list_channels(n.net).await.unwrap().is_empty());
    assert!(n.bob.join_channel(n.net, "#secret").await.is_err());

    n.alice.invite(&secret, "bobnick").await.unwrap();
    let evs = n.bob.poll_once().await.unwrap();
    assert!(evs.iter().any(|e| matches!(e, Event::BufferOpened(b) if b.id == secret && b.closed)));
    n.bob.send(&secret, "psst", None).await.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    assert_eq!(
        texts(&n.alice.history(&secret, 50).await.unwrap()),
        vec!["bobnick: psst"]
    );
    // still invisible to carol
    assert!(n.carol.list_channels(n.net).await.unwrap().is_empty());
    let bl = n.bob.list_channels(n.net).await.unwrap();
    assert_eq!(bl.len(), 1);
    assert!(bl[0].closed && bl[0].joined);

    // query
    let q = n.bob.open_query(n.net, "carolnick").await.unwrap();
    n.bob.send(&q, "hi carol", None).await.unwrap();
    let evs = n.carol.poll_once().await.unwrap();
    let carol_q = evs
        .iter()
        .find_map(|e| match e {
            Event::BufferOpened(b) if matches!(b.id, BufferId::Query { .. }) => Some(b.clone()),
            _ => None,
        })
        .expect("carol gets a query buffer");
    assert_eq!(carol_q.title, "bobnick");
    n.carol.send(&carol_q.id, "hi bob", None).await.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    assert_eq!(
        texts(&n.bob.history(&q, 50).await.unwrap()),
        vec!["bobnick: hi carol", "carolnick: hi bob"]
    );
    assert_eq!(n.carol.names(&carol_q.id).await.unwrap().len(), 2);
    // open_query again returns the same buffer
    assert_eq!(n.bob.open_query(n.net, "carolnick").await.unwrap(), q);
}

#[tokio::test]
async fn concurrent_commits_converge() {
    let n = setup().await;
    let race = n.alice.create_channel(n.net, "#race", false).await.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    // bob and carol external-join at the same time: one wins epoch e, the other retries
    let (b, c) = tokio::join!(
        n.bob.join_channel(n.net, "#race"),
        n.carol.join_channel(n.net, "#race")
    );
    b.unwrap();
    c.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    for c in [&n.alice, &n.bob, &n.carol] {
        assert_eq!(c.names(&race).await.unwrap().len(), 3);
    }
    n.bob.send(&race, "race msg", None).await.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    assert!(texts(&n.carol.history(&race, 50).await.unwrap())
        .contains(&"bobnick: race msg".to_string()));

    // member commits racing: carol parts; alice and bob both try to commit her
    // self-remove proposal in the same poll pass. One wins, the loser processes the
    // winner and finds nothing left to commit.
    n.carol.part(&race, None).await.unwrap();
    let (x, y) = tokio::join!(n.alice.poll_once(), n.bob.poll_once());
    for evs in [x.unwrap(), y.unwrap()] {
        assert!(!evs.iter().any(|e| matches!(e, Event::Error { .. })), "{evs:?}");
    }
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    assert_eq!(n.alice.names(&race).await.unwrap().len(), 2);
    assert_eq!(n.bob.names(&race).await.unwrap().len(), 2);

    // racing adds: alice invites carol to #inner while bob commits a different add
    // (carol back into #race via invite) at the same time.
    let inner = n.alice.create_channel(n.net, "#inner", true).await.unwrap();
    n.alice.invite(&inner, "bobnick").await.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    let (x, y) = tokio::join!(
        n.alice.invite(&inner, "carolnick"),
        n.bob.invite(&race, "carolnick")
    );
    x.unwrap();
    y.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    n.carol.send(&inner, "made it", None).await.unwrap();
    n.carol.send(&race, "back again", None).await.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    assert!(texts(&n.bob.history(&inner, 50).await.unwrap())
        .contains(&"carolnick: made it".to_string()));
    assert!(texts(&n.alice.history(&race, 50).await.unwrap())
        .contains(&"carolnick: back again".to_string()));
    for c in [&n.alice, &n.bob, &n.carol] {
        assert_eq!(c.names(&inner).await.unwrap().len(), 3);
        assert_eq!(c.names(&race).await.unwrap().len(), 3);
    }
}

#[tokio::test]
async fn restart_keeps_state() {
    let t = Arc::new(MemTransport::new());
    let da = tempfile::tempdir().unwrap();
    let db = tempfile::tempdir().unwrap();
    let alice = client(&t, da.path()).await;
    let bob = client(&t, db.path()).await;
    alice.add_server("http://mem.test", "tok").await.unwrap();
    let net = alice.create_network(None, "restartnet", "alicenick").await.unwrap();
    let link = alice.create_invite(net).await.unwrap();
    bob.join_network(&link, "bobnick").await.unwrap();
    poll(&[&alice, &bob]).await;
    let ch = alice.create_channel(net, "#persist", false).await.unwrap();
    poll(&[&alice, &bob]).await;
    bob.join_channel(net, "#persist").await.unwrap();
    alice.send(&ch, "before restart", None).await.unwrap();
    poll(&[&alice, &bob]).await;

    alice.shutdown().await.unwrap();
    drop(alice);
    let alice = client(&t, da.path()).await;
    assert_eq!(alice.networks().await[0].name, "restartnet");
    assert!(texts(&alice.history(&ch, 50).await.unwrap())
        .contains(&"alicenick: before restart".to_string()));
    alice.send(&ch, "after restart", None).await.unwrap();
    bob.send(&ch, "welcome back", None).await.unwrap();
    poll(&[&alice, &bob]).await;
    assert_eq!(
        texts(&bob.history(&ch, 50).await.unwrap()),
        vec![
            "alicenick: before restart",
            "alicenick: after restart",
            "bobnick: welcome back"
        ]
    );
    assert!(texts(&alice.history(&ch, 50).await.unwrap())
        .contains(&"bobnick: welcome back".to_string()));
    // a restarted inviter can still invite
    let carol_dir = tempfile::tempdir().unwrap();
    let carol = client(&t, carol_dir.path()).await;
    let link = alice.create_invite(net).await.unwrap();
    carol.join_network(&link, "carolnick").await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    assert_eq!(carol.networks().await[0].member_count, 3);
}

/// Opt-in end-to-end check of `HttpTransport` against a running `rainshadow-server`:
/// `RAINSHADOW_TEST_SERVER=http://127.0.0.1:7979 RAINSHADOW_TEST_TOKEN=tok cargo test -p rainshadow-core http_smoke`
#[tokio::test]
async fn http_smoke() {
    let (Ok(url), Ok(tok)) = (
        std::env::var("RAINSHADOW_TEST_SERVER"),
        std::env::var("RAINSHADOW_TEST_TOKEN"),
    ) else {
        return;
    };
    let da = tempfile::tempdir().unwrap();
    let db = tempfile::tempdir().unwrap();
    let alice = Client::open(ClientConfig::new(da.path().to_path_buf())).await.unwrap();
    let bob = Client::open(ClientConfig::new(db.path().to_path_buf())).await.unwrap();
    alice.add_server(&url, &tok).await.unwrap();
    let net = alice.create_network(None, "httpnet", "alicenick").await.unwrap();
    let link = alice.create_invite(net).await.unwrap();
    bob.join_network(&link, "bobnick").await.unwrap();
    poll(&[&alice, &bob]).await;
    let ch = alice.create_channel(net, "#http", false).await.unwrap();
    poll(&[&alice, &bob]).await;
    bob.join_channel(net, "#http").await.unwrap();
    alice.send(&ch, "over the wire", None).await.unwrap();
    poll(&[&alice, &bob]).await;
    assert_eq!(
        texts(&bob.history(&ch, 10).await.unwrap()),
        vec!["alicenick: over the wire"]
    );
    let q = bob.open_query(net, "alicenick").await.unwrap();
    bob.send(&q, "dm over http", None).await.unwrap();
    poll(&[&alice, &bob]).await;
    let aq = BufferId::Query {
        network: net,
        peer: bob.networks().await[0].my_member,
    };
    assert_eq!(
        texts(&alice.history(&aq, 10).await.unwrap()),
        vec!["bobnick: dm over http"]
    );
}

#[tokio::test]
async fn fingerprint_mismatch_is_not_joined() {
    let t = Arc::new(MemTransport::new());
    let da = tempfile::tempdir().unwrap();
    let db = tempfile::tempdir().unwrap();
    let alice = client(&t, da.path()).await;
    let bob = client(&t, db.path()).await;
    alice.add_server("http://mem.test", "tok").await.unwrap();
    let net = alice.create_network(None, "n", "alicenick").await.unwrap();
    let link = alice.create_invite(net).await.unwrap();
    // tamper with the fingerprint
    let mut parsed = rainshadow_proto::invite::InviteLink::parse(&link).unwrap();
    parsed.inviter_fp = rainshadow_proto::ids::Fingerprint::random();
    bob.join_network(&parsed.to_url(), "bobnick").await.unwrap();
    alice.poll_once().await.unwrap();
    let evs = bob.poll_once().await.unwrap();
    // The Welcome isn't from the inviter in the link: ignored, and the join keeps waiting
    // (a link holder could otherwise kill it with a bogus JoinAccept; review L1).
    assert!(evs
        .iter()
        .any(|e| matches!(e, Event::Status { text, .. } if text.contains("fingerprint"))));
    assert!(bob.networks().await.is_empty());
    bob.poll_once().await.unwrap();
    assert!(bob.networks().await.is_empty());
}

/// Everything the server stores must be opaque: no nick, channel or network name, message
/// text, or member ID appears anywhere in stored bytes or object IDs.
#[tokio::test]
async fn server_sees_no_plaintext_metadata() {
    let n = setup().await;
    let general = n.alice.create_channel(n.net, "#generalchan", false).await.unwrap();
    let secret = n.alice.create_channel(n.net, "#secretchan", true).await.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    n.bob.join_channel(n.net, "#generalchan").await.unwrap();
    n.alice.invite(&secret, "carolnick").await.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    n.alice
        .send(&general, "the raven flies at midnight", None)
        .await
        .unwrap();
    n.alice.set_topic(&general, "corvid business").await.unwrap();
    n.carol.send(&secret, "nevermore nevermore", None).await.unwrap();
    let q = n.bob.open_query(n.net, "carolnick").await.unwrap();
    n.bob.send(&q, "private whisper", None).await.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol]).await;

    let mut needles: Vec<Vec<u8>> = [
        "alicenick",
        "bobnick",
        "carolnick",
        "generalchan",
        "secretchan",
        "fnet-network",
        "raven flies",
        "corvid business",
        "nevermore",
        "private whisper",
    ]
    .iter()
    .map(|s| s.as_bytes().to_vec())
    .collect();
    for c in [&n.alice, &n.bob, &n.carol] {
        let info = &c.networks().await[0];
        needles.push(info.my_member.0.to_vec());
        needles.push(info.my_fingerprint.0.to_vec());
        needles.push(info.id.0.to_vec()); // network group id
    }
    let blobs = n.t.dump_all();
    assert!(blobs.len() > 20, "expected plenty of stored objects");
    for blob in &blobs {
        for needle in &needles {
            assert!(
                !blob.windows(needle.len()).any(|w| w == needle.as_slice()),
                "plaintext {:?} leaked to the server",
                String::from_utf8_lossy(needle)
            );
        }
    }
}
