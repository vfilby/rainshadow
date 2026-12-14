//! GUI.md §8 usability additions (C1–C13), multi-client against a shared `MemTransport`.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use rainshadow_core::transport::{AppendOutcome, FetchPage, MemTransport, Transport, TransportError, WriteAuth};
use rainshadow_proto::api::{KeyStatus, ServerInfo};
use rainshadow_proto::ids::{MailboxId, Secret32, ServerNetId};
use rainshadow_core::{BufferId, ChannelInfo, Client, ClientConfig, ClientError, Event, LineKind, NetworkId};

/// Wraps `MemTransport`; can simulate a dead server or a slow one.
struct Flaky {
    inner: Arc<MemTransport>,
    down: AtomicBool,
    slow_fetch: AtomicBool,
}

impl Flaky {
    fn new(inner: Arc<MemTransport>) -> Arc<Self> {
        Arc::new(Flaky { inner, down: AtomicBool::new(false), slow_fetch: AtomicBool::new(false) })
    }
    fn check(&self) -> Result<(), TransportError> {
        if self.down.load(Ordering::SeqCst) {
            Err(TransportError::Network("connection refused".into()))
        } else {
            Ok(())
        }
    }
}

#[async_trait]
impl Transport for Flaky {
    async fn info(&self) -> Result<ServerInfo, TransportError> {
        self.check()?;
        self.inner.info().await
    }
    async fn create_network(&self, ticket: &str, key_hash: [u8; 32]) -> Result<ServerNetId, TransportError> {
        self.check()?;
        self.inner.create_network(ticket, key_hash).await
    }
    async fn key_status(&self, net: &ServerNetId, key: &Secret32) -> Result<KeyStatus, TransportError> {
        self.check()?;
        self.inner.key_status(net, key).await
    }
    async fn key_probe(&self, net: &ServerNetId, probe: [u8; 32]) -> Result<bool, TransportError> {
        self.check()?;
        self.inner.key_probe(net, probe).await
    }
    async fn rotate_key(&self, net: &ServerNetId, key: &Secret32, next: [u8; 32]) -> Result<(), TransportError> {
        self.check()?;
        self.inner.rotate_key(net, key, next).await
    }
    async fn register_invite(&self, net: &ServerNetId, key: &Secret32, mb: &MailboxId, h: [u8; 32], ttl: u64) -> Result<(), TransportError> {
        self.check()?;
        self.inner.register_invite(net, key, mb, h, ttl).await
    }
    async fn revoke_invite(&self, mb: &MailboxId, key: &Secret32) -> Result<(), TransportError> {
        self.check()?;
        self.inner.revoke_invite(mb, key).await
    }
    async fn append(&self, auth: &WriteAuth, mb: &MailboxId, sealed: Vec<u8>, signed: Option<rainshadow_proto::api::EpochSignature>) -> Result<AppendOutcome, TransportError> {
        self.check()?;
        self.inner.append(auth, mb, sealed, signed).await
    }
    async fn fetch(&self, mb: &MailboxId, after: u64, limit: u32) -> Result<FetchPage, TransportError> {
        if self.slow_fetch.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(800)).await;
        }
        self.check()?;
        self.inner.fetch(mb, after, limit).await
    }
    async fn put_slot(&self, net: &ServerNetId, key: &Secret32, slot: &MailboxId, sealed: Vec<u8>) -> Result<(), TransportError> {
        self.check()?;
        self.inner.put_slot(net, key, slot, sealed).await
    }
    async fn get_slot(&self, slot: &MailboxId) -> Result<Option<Vec<u8>>, TransportError> {
        self.check()?;
        self.inner.get_slot(slot).await
    }
    async fn kp_deposit(&self, net: &ServerNetId, key: &Secret32, store: &MailboxId, kps: rainshadow_proto::api::KpDepositRequest) -> Result<rainshadow_proto::api::KpCountResponse, TransportError> {
        self.check()?;
        self.inner.kp_deposit(net, key, store, kps).await
    }
    async fn kp_claim(&self, net: &ServerNetId, key: &Secret32, store: &MailboxId, tok: Option<&Secret32>) -> Result<Option<Vec<u8>>, TransportError> {
        self.check()?;
        self.inner.kp_claim(net, key, store, tok).await
    }
    async fn kp_count(&self, cn: &ServerNetId, ck: &Secret32, store: &MailboxId, creq: rainshadow_proto::api::KpCountRequest) -> Result<rainshadow_proto::api::KpCountResponse, TransportError> {
        self.check()?;
        self.inner.kp_count(cn, ck, store, creq).await
    }
}

fn cfg(t: Arc<dyn Transport>, dir: &Path) -> ClientConfig {
    let mut c = ClientConfig::new(dir.to_path_buf());
    c.transport_factory = Some(Arc::new(move |_url: &str| t.clone()));
    c
}

async fn client(t: Arc<dyn Transport>, dir: &Path) -> Client {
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

/// `c`'s buffer for a channel typed as `name` (`#name` or `#name~tag`).
async fn chan(c: &Client, net: NetworkId, name: &str) -> BufferId {
    c.resolve_channel(net, name).await.unwrap()
}

struct Net {
    t: Arc<MemTransport>,
    dirs: Vec<tempfile::TempDir>,
    alice: Client,
    bob: Client,
    carol: Client,
    net: NetworkId,
}

/// alice creates "fnet" and invites bob and carol; all three join #general.
async fn setup() -> Net {
    let t = Arc::new(MemTransport::new());
    let dirs: Vec<tempfile::TempDir> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let alice = client(t.clone(), dirs[0].path()).await;
    let bob = client(t.clone(), dirs[1].path()).await;
    let carol = client(t.clone(), dirs[2].path()).await;
    let net = alice.create_network(&t.creation_link("http://mem.test:7878"), "fnet", "alice").await.unwrap();
    for (c, nick) in [(&bob, "bob"), (&carol, "carol")] {
        let link = alice.create_invite(net).await.unwrap();
        c.join_network(&link, nick).await.unwrap();
        alice.poll_once().await.unwrap();
        c.poll_once().await.unwrap();
    }
    poll(&[&alice, &bob, &carol]).await;
    let general = alice.create_channel(net, "#general", false).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    bob.join_channel(net, "#general").await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    carol.join_channel(net, "#general").await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    assert_eq!(alice.names(&general).await.unwrap().len(), 3);
    Net { t, dirs, alice, bob, carol, net }
}

#[tokio::test]
async fn mentions_activity_and_buffer_updates() {
    let n = setup().await;
    let general = chan(&n.alice, n.net, "#general").await;
    n.alice.mark_read(&general).await;
    n.bob.send(&general, "hey Alice, look at this", None).await.unwrap();
    n.bob.send(&general, "malice aforethought", None).await.unwrap();
    let evs = n.alice.poll_once().await.unwrap();
    let lines: Vec<_> = evs
        .iter()
        .filter_map(|e| match e {
            Event::Line(l) if l.buffer == general => Some(l.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(lines.len(), 2, "{evs:?}");
    assert!(lines[0].mentions_me);
    assert!(!lines[1].mentions_me, "substring is not a mention");
    let upd = evs
        .iter()
        .rev()
        .find_map(|e| match e {
            Event::BufferUpdated(b) if b.id == general => Some(b.clone()),
            _ => None,
        })
        .expect("BufferUpdated after new lines");
    assert_eq!((upd.unread, upd.mentions), (2, 1));
    assert!(upd.last_activity_ms >= lines[1].ts_ms);
    // my own lines never mention me
    let own = n.alice.history(&general, 100).await.unwrap();
    assert!(own.iter().filter(|l| l.mine).all(|l| !l.mentions_me));

    // mark_read resets both and broadcasts the update
    let mut rx = n.alice.subscribe();
    n.alice.mark_read(&general).await;
    let mut saw = false;
    while let Ok(e) = rx.try_recv() {
        if let Event::BufferUpdated(b) = e
            && b.id == general
        {
            assert_eq!((b.unread, b.mentions), (0, 0));
            saw = true;
        }
    }
    assert!(saw, "mark_read must broadcast BufferUpdated");

    // every incoming query line counts as a mention
    let q = n.bob.open_query(n.net, "alice").await.unwrap();
    n.bob.send(&q, "psst", None).await.unwrap();
    poll(&[&n.alice, &n.bob]).await;
    let aq = n
        .alice
        .buffers()
        .await
        .into_iter()
        .find(|b| matches!(b.id, BufferId::Query { .. }))
        .expect("alice has the query");
    assert_eq!(aq.mentions, 1);
    let ql = n.alice.history(&aq.id, 10).await.unwrap();
    assert!(ql.iter().any(|l| l.text == "psst" && l.mentions_me));
}

#[tokio::test]
async fn history_paging_and_seq() {
    let n = setup().await;
    let general = chan(&n.alice, n.net, "#general").await;
    for i in 0..25 {
        n.alice.send(&general, &format!("m{i}"), None).await.unwrap();
    }
    let total = n.alice.history(&general, 1000).await.unwrap();
    for (i, l) in total.iter().enumerate() {
        assert_eq!(l.seq, i as u64, "seq is the history position");
    }
    let len = total.len() as u64;
    let p1 = n.alice.history_before(&general, None, 10).await.unwrap();
    assert_eq!(p1.lines.len(), 10);
    assert_eq!(p1.lines.last().unwrap().text, "m24");
    assert_eq!(p1.before, Some(len - 10));
    let p2 = n.alice.history_before(&general, p1.before, 10).await.unwrap();
    assert_eq!(p2.lines.last().unwrap().seq, len - 11);
    assert_eq!(p2.lines.last().unwrap().text, "m14");
    let mut before = p2.before;
    let mut pages = 2;
    while let Some(b) = before {
        let p = n.alice.history_before(&general, Some(b), 10).await.unwrap();
        assert!(!p.lines.is_empty());
        before = p.before;
        pages += 1;
    }
    assert_eq!(pages, (len as usize).div_ceil(10));
    // the cursor may also be any line's seq
    let p = n.alice.history_before(&general, Some(total[3].seq), 10).await.unwrap();
    assert_eq!(p.lines.len(), 3);
    assert_eq!(p.before, None);
}

#[tokio::test]
async fn search_local_history() {
    let n = setup().await;
    let general = chan(&n.alice, n.net, "#general").await;
    n.alice.send(&general, "the Orca surfaces at midnight", None).await.unwrap();
    n.bob.send(&general, "orcas are dolphins", None).await.unwrap();
    n.bob.send(&general, "unrelated", None).await.unwrap();
    poll(&[&n.alice, &n.bob]).await;
    let hits = n.alice.search("ORCA", None, 10).await.unwrap();
    let texts: Vec<_> = hits.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, vec!["orcas are dolphins", "the Orca surfaces at midnight"], "newest first");
    let one = n.alice.search("orca", Some(&general), 1).await.unwrap();
    assert_eq!(one.len(), 1);
    assert!(n.alice.search("  ", None, 10).await.is_err());
    // notices are not searched
    assert!(n.alice.search("has joined", None, 10).await.unwrap().is_empty());
}

#[tokio::test]
async fn mark_unread_from_a_line() {
    let n = setup().await;
    let general = chan(&n.alice, n.net, "#general").await;
    let a = n.bob.send(&general, "one", None).await.unwrap();
    n.bob.send(&general, "two alice", None).await.unwrap();
    n.alice.send(&general, "mine", None).await.unwrap();
    poll(&[&n.alice, &n.bob]).await;
    n.alice.mark_read(&general).await;
    n.alice.mark_unread(&general, a).await.unwrap();
    let b = n.alice.buffers().await.into_iter().find(|b| b.id == general).unwrap();
    assert_eq!((b.unread, b.mentions), (2, 1), "my own line is not unread");
}

#[tokio::test]
async fn leave_network_cleans_up_everywhere() {
    let n = setup().await;
    let general = chan(&n.alice, n.net, "#general").await;
    let q = n.bob.open_query(n.net, "carol").await.unwrap();
    n.bob.send(&q, "hi", None).await.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol]).await;

    let mut rx = n.bob.subscribe();
    n.bob.leave_network(n.net, None).await.unwrap();
    let mut closed = vec![];
    let mut left = false;
    while let Ok(e) = rx.try_recv() {
        match e {
            Event::BufferClosed(b) => {
                assert!(!left, "BufferClosed comes before NetworkLeft");
                closed.push(b);
            }
            Event::NetworkLeft(id) => {
                assert_eq!(id, n.net);
                left = true;
            }
            _ => {}
        }
    }
    assert!(left);
    assert!(closed.contains(&general) && closed.contains(&BufferId::Network(n.net)), "{closed:?}");
    assert!(n.bob.networks().await.is_empty());
    assert_eq!(n.bob.buffers().await.len(), 1, "only status remains");
    // history files for the network are gone
    let hist_dir = n.dirs[1].path().join("history");
    let left_files = std::fs::read_dir(&hist_dir).map(|d| d.count()).unwrap_or(0);
    assert!(left_files <= 1, "only the status buffer's history may remain");

    poll(&[&n.alice, &n.carol]).await;
    poll(&[&n.alice, &n.carol]).await;
    assert_eq!(n.alice.names(&BufferId::Network(n.net)).await.unwrap().len(), 2);
    assert_eq!(n.alice.names(&general).await.unwrap().len(), 2);
    // carol's query with bob is gone too (SPEC §7.4: queries with ex-members are dropped),
    // not left open with a one-member group in it.
    let carol_queries: Vec<BufferId> = n
        .carol
        .buffers()
        .await
        .into_iter()
        .map(|b| b.id)
        .filter(|b| matches!(b, BufferId::Query { .. }))
        .collect();
    assert!(carol_queries.is_empty(), "carol still has a query with bob: {carol_queries:?}");
    // bob can still be part of nothing, and joining again works with a fresh invite
    let link = n.alice.create_invite(n.net).await.unwrap();
    n.bob.join_network(&link, "bob2").await.unwrap();
    n.alice.poll_once().await.unwrap();
    n.bob.poll_once().await.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    assert_eq!(n.bob.networks().await.len(), 1);
}

/// A client that is behind on the network group (here: it hasn't polled a network kick)
/// must sync before proposing its own removal. A proposal written to a stale epoch's
/// mailbox is never read by the members who moved on, and nothing retries it: the leaver's
/// state is gone a moment later, and they'd stay in everyone's member lists for good.
#[tokio::test]
async fn leave_network_from_a_stale_client_still_removes_it() {
    let n = setup().await;
    let general = chan(&n.alice, n.net, "#general").await;
    n.bob.open_query(n.net, "carol").await.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol]).await;

    // A network-group commit bob doesn't see: alice kicks carol, and only alice polls.
    n.alice.kick_from_network(n.net, "carol", Some("bye")).await.unwrap();
    poll(&[&n.alice]).await;
    assert_eq!(n.alice.names(&BufferId::Network(n.net)).await.unwrap().len(), 2);

    n.bob.leave_network(n.net, None).await.unwrap();
    assert!(n.bob.networks().await.is_empty());
    poll(&[&n.alice]).await;
    poll(&[&n.alice]).await;
    let nicks = |ms: Vec<rainshadow_core::Member>| ms.into_iter().map(|m| m.nick).collect::<Vec<_>>();
    let names = nicks(n.alice.names(&BufferId::Network(n.net)).await.unwrap());
    assert_eq!(names, vec!["alice"], "bob's removal never reached alice: {names:?}");
    // (carol stays in #general until the ranked cascade delay runs out; bob's own part
    // went straight through.)
    let names = nicks(n.alice.names(&general).await.unwrap());
    assert!(!names.iter().any(|x| x == "bob"), "{names:?}");
}

#[tokio::test]
async fn kick_needs_op_or_creator() {
    let n = setup().await;
    let general = chan(&n.alice, n.net, "#general").await;
    // carol is neither an op nor the creator of #general
    let created = |cs: Vec<ChannelInfo>| cs.iter().find(|c| c.name == "#general").unwrap().i_created;
    assert!(created(n.alice.list_channels(n.net).await.unwrap()), "alice created #general");
    assert!(!created(n.carol.list_channels(n.net).await.unwrap()));
    let e = n.carol.kick(&general, "bob", Some("spite")).await.unwrap_err();
    assert!(matches!(e, ClientError::NotPermitted(_)), "{e}");
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    // A refused kick sends nothing: no announcement anyone could mistake for a kick.
    let bob_lines = n.bob.history(&general, 100).await.unwrap();
    assert!(
        !bob_lines.iter().any(|l| l.text.contains("spite") || l.text.contains("kick")),
        "refused kick leaked into the channel: {bob_lines:?}"
    );
    assert!(n.alice.kick(&general, "alice", None).await.is_err(), "can't kick yourself");
    n.alice.kick(&general, "bob", Some("too noisy")).await.unwrap();
    let mut bob_closed = false;
    let mut bob_status = Vec::new();
    for _ in 0..3 {
        for e in n.bob.poll_once().await.unwrap() {
            match e {
                Event::BufferClosed(b) if b == general => bob_closed = true,
                Event::Status { text, .. } => bob_status.push(text),
                Event::Line(l) => bob_status.push(l.text),
                _ => {}
            }
        }
        n.carol.poll_once().await.unwrap();
        n.alice.poll_once().await.unwrap();
    }
    assert!(bob_closed, "the kicked member's client closes the channel");
    assert!(
        bob_status.iter().any(|t| t.contains("removed by alice")),
        "bob is told who removed him: {bob_status:?}"
    );
    // ...in a buffer that still exists (the channel's closed), so it stays visible.
    let bob_net = n.bob.history(&BufferId::Network(n.net), 100).await.unwrap();
    assert!(
        bob_net.iter().any(|l| l.text == "left #general (you were removed by alice)"),
        "{bob_net:?}"
    );
    assert_eq!(n.alice.names(&general).await.unwrap().len(), 2);
    assert_eq!(n.carol.names(&general).await.unwrap().len(), 2);
    // Others see the removal as a notice derived from the commit (authenticated), and the
    // reason as ordinary chat after it.
    for c in [&n.carol, &n.alice] {
        let lines = c.history(&general, 100).await.unwrap();
        let notice = lines.iter().position(|l| {
            l.kind == LineKind::Notice && l.text == "bob was removed from #general by alice"
        });
        let reason = lines
            .iter()
            .position(|l| l.kind == LineKind::Action && l.text == "removed bob: too noisy");
        assert!(notice.is_some() && reason.is_some(), "{lines:?}");
        assert!(notice < reason, "the reason comes after the removal");
    }
    assert!(n.alice.kick(&general, "bob", None).await.is_err(), "bob is no longer there");
}

#[tokio::test]
async fn pending_joins_and_invites() {
    let n = setup().await;
    let dave_dir = tempfile::tempdir().unwrap();
    let dave = client(n.t.clone(), dave_dir.path()).await;

    let link = n.alice.create_invite(n.net).await.unwrap();
    let invs = n.alice.invites(n.net).await.unwrap();
    let open: Vec<_> = invs.iter().filter(|i| !i.used).collect();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].id.len(), 16);
    assert!(open[0].created_ms > 0);
    assert!(!link.contains(&open[0].id), "the handle is not the secret");
    // used invites (bob's, carol's) can't be revoked
    let used = invs.iter().find(|i| i.used).unwrap();
    assert!(n.alice.revoke_invite(n.net, &used.id).await.is_err());
    n.alice.revoke_invite(n.net, &open[0].id).await.unwrap();
    assert!(n.alice.invites(n.net).await.unwrap().iter().all(|i| i.used));

    dave.join_network(&link, "dave").await.unwrap();
    let pj = dave.pending_joins().await;
    assert_eq!(pj.len(), 1);
    assert_eq!(pj[0].nick, "dave");
    assert!(pj[0].since_ms > 0);
    for _ in 0..3 {
        n.alice.poll_once().await.unwrap();
        dave.poll_once().await.unwrap();
    }
    assert!(dave.networks().await.is_empty(), "revoked invite admits nobody");
    assert!(dave.cancel_join("0000000000000000").await.is_err());
    dave.cancel_join(&pj[0].id).await.unwrap();
    assert!(dave.pending_joins().await.is_empty());
}

#[tokio::test]
async fn data_dir_is_locked_while_open() {
    let t: Arc<dyn Transport> = Arc::new(MemTransport::new());
    let dir = tempfile::tempdir().unwrap();
    let c = client(t.clone(), dir.path()).await;
    let Err(e) = Client::open(cfg(t.clone(), dir.path())).await else {
        panic!("second open of the same data dir must fail");
    };
    assert!(matches!(e, ClientError::Locked(_)), "{e}");
    assert!(e.to_string().contains("already open"), "{e}");
    assert!(e.to_string().contains(&std::process::id().to_string()), "names the pid: {e}");
    drop(c);
    let _again = client(t, dir.path()).await;
}

#[tokio::test]
async fn server_status_events_on_change() {
    let mem = Arc::new(MemTransport::new());
    let link = mem.creation_link("http://mem.test:7878");
    let flaky = Flaky::new(mem);
    let dir = tempfile::tempdir().unwrap();
    let c = client(flaky.clone(), dir.path()).await;
    c.create_network(&link, "solo", "me").await.unwrap();
    let status = |evs: &[Event]| {
        evs.iter()
            .filter_map(|e| match e {
                Event::ServerStatus { reachable, .. } => Some(*reachable),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert!(status(&c.poll_once().await.unwrap()).is_empty(), "no event while nothing changes");
    flaky.down.store(true, Ordering::SeqCst);
    assert_eq!(status(&c.poll_once().await.unwrap()), vec![false]);
    assert!(status(&c.poll_once().await.unwrap()).is_empty(), "only on change");
    flaky.down.store(false, Ordering::SeqCst);
    // Offline servers are re-probed on a backoff; skip it.
    c.retry_now().await;
    assert_eq!(status(&c.poll_once().await.unwrap()), vec![true]);
}

#[tokio::test]
async fn polling_does_not_hold_the_lock_during_fetches() {
    let mem = Arc::new(MemTransport::new());
    let link = mem.creation_link("http://mem.test:7878");
    let flaky = Flaky::new(mem);
    let dir = tempfile::tempdir().unwrap();
    let c = client(flaky.clone(), dir.path()).await;
    let net = c.create_network(&link, "solo", "me").await.unwrap();
    let a = c.create_channel(net, "#a", false).await.unwrap();
    flaky.slow_fetch.store(true, Ordering::SeqCst);
    let poller = {
        let c = c.clone();
        tokio::spawn(async move { c.poll_once().await })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    // The poll is stuck in slow fetches; queries must not wait for it.
    let t0 = std::time::Instant::now();
    let bufs = tokio::time::timeout(Duration::from_millis(300), c.buffers()).await;
    assert!(bufs.is_ok(), "buffers() blocked behind the poller's network I/O");
    assert!(t0.elapsed() < Duration::from_millis(300));
    let hist = tokio::time::timeout(Duration::from_millis(300), c.history(&a, 10)).await;
    assert!(hist.is_ok());
    poller.await.unwrap().unwrap();
}

#[tokio::test]
async fn poll_interval_is_live() {
    let t: Arc<dyn Transport> = Arc::new(MemTransport::new());
    let dir = tempfile::tempdir().unwrap();
    let c = client(t, dir.path()).await;
    c.set_poll_interval(Duration::from_millis(50));
    c.start();
    c.set_poll_interval(Duration::from_secs(5));
    c.shutdown().await.unwrap();
}
