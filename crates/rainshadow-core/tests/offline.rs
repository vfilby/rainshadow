//! Offline handling: the outbox, connectivity events, fail-fast `Offline` errors.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use rainshadow_core::transport::{AppendOutcome, FetchPage, MemTransport, Transport, TransportError, WriteAuth};
use rainshadow_proto::api::{KeyStatus, ServerInfo};
use rainshadow_proto::ids::{MailboxId, Secret32, ServerNetId};
use rainshadow_core::{BufferId, ChatLine, Client, ClientConfig, ClientError, Event, LineState, NetworkId};

/// Per-client view of a shared `MemTransport` that can be cut off on its own (one client
/// loses its network while the server and everyone else stay up).
struct Cut {
    inner: Arc<MemTransport>,
    down: AtomicBool,
    /// Writes get 401 (a permanent, non-network error).
    unauth: AtomicBool,
    /// What `/v2/info` reports as the server's release.
    version: std::sync::Mutex<Option<String>>,
}

impl Cut {
    fn new(inner: Arc<MemTransport>) -> Arc<Self> {
        Arc::new(Cut {
            inner,
            down: AtomicBool::new(false),
            unauth: AtomicBool::new(false),
            version: std::sync::Mutex::new(Some("0.2.30".into())),
        })
    }
    fn set_version(&self, v: &str) {
        *self.version.lock().unwrap() = Some(v.into());
    }
    fn set(&self, down: bool) {
        self.down.store(down, Ordering::SeqCst);
    }
    fn check(&self) -> Result<(), TransportError> {
        if self.down.load(Ordering::SeqCst) {
            Err(TransportError::Network("tcp connect error: No route to host (os error 65)".into()))
        } else {
            Ok(())
        }
    }
}

#[async_trait]
impl Transport for Cut {
    async fn info(&self) -> Result<ServerInfo, TransportError> {
        self.check()?;
        let mut i = self.inner.info().await?;
        i.version = self.version.lock().unwrap().clone();
        Ok(i)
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
        if self.unauth.load(Ordering::SeqCst) {
            return Err(TransportError::Unauthorized);
        }
        self.inner.rotate_key(net, key, next).await
    }
    async fn register_invite(&self, net: &ServerNetId, key: &Secret32, mb: &MailboxId, h: [u8; 32], ttl: u64) -> Result<(), TransportError> {
        self.check()?;
        if self.unauth.load(Ordering::SeqCst) {
            return Err(TransportError::Unauthorized);
        }
        self.inner.register_invite(net, key, mb, h, ttl).await
    }
    async fn revoke_invite(&self, mb: &MailboxId, key: &Secret32) -> Result<(), TransportError> {
        self.check()?;
        if self.unauth.load(Ordering::SeqCst) {
            return Err(TransportError::Unauthorized);
        }
        self.inner.revoke_invite(mb, key).await
    }
    async fn append(&self, auth: &WriteAuth, mb: &MailboxId, sealed: Vec<u8>, signed: Option<rainshadow_proto::api::EpochSignature>) -> Result<AppendOutcome, TransportError> {
        self.check()?;
        if self.unauth.load(Ordering::SeqCst) {
            return Err(TransportError::Unauthorized);
        }
        self.inner.append(auth, mb, sealed, signed).await
    }
    async fn fetch(&self, mb: &MailboxId, after: u64, limit: u32) -> Result<FetchPage, TransportError> {
        self.check()?;
        self.inner.fetch(mb, after, limit).await
    }
    async fn put_slot(&self, net: &ServerNetId, key: &Secret32, slot: &MailboxId, sealed: Vec<u8>) -> Result<(), TransportError> {
        self.check()?;
        if self.unauth.load(Ordering::SeqCst) {
            return Err(TransportError::Unauthorized);
        }
        self.inner.put_slot(net, key, slot, sealed).await
    }
    async fn get_slot(&self, slot: &MailboxId) -> Result<Option<Vec<u8>>, TransportError> {
        self.check()?;
        self.inner.get_slot(slot).await
    }
    async fn kp_deposit(&self, net: &ServerNetId, key: &Secret32, store: &MailboxId, kps: rainshadow_proto::api::KpDepositRequest) -> Result<rainshadow_proto::api::KpCountResponse, TransportError> {
        self.check()?;
        if self.unauth.load(Ordering::SeqCst) {
            return Err(TransportError::Unauthorized);
        }
        self.inner.kp_deposit(net, key, store, kps).await
    }
    async fn kp_claim(&self, net: &ServerNetId, key: &Secret32, store: &MailboxId, tok: Option<&Secret32>) -> Result<Option<Vec<u8>>, TransportError> {
        self.check()?;
        if self.unauth.load(Ordering::SeqCst) {
            return Err(TransportError::Unauthorized);
        }
        self.inner.kp_claim(net, key, store, tok).await
    }
    async fn kp_count(&self, cn: &ServerNetId, ck: &Secret32, store: &MailboxId, creq: rainshadow_proto::api::KpCountRequest) -> Result<rainshadow_proto::api::KpCountResponse, TransportError> {
        self.check()?;
        self.inner.kp_count(cn, ck, store, creq).await
    }
}

const URL: &str = "http://mem.test:7878";

fn cfg(t: Arc<dyn Transport>, dir: &Path) -> ClientConfig {
    let mut c = ClientConfig::new(dir.to_path_buf());
    c.transport_factory = Some(Arc::new(move |_url: &str| t.clone()));
    c
}

async fn client(t: Arc<dyn Transport>, dir: &Path) -> Client {
    Client::open(cfg(t, dir)).await.unwrap()
}

/// Poll a few rounds; returns every event (and fails on Error events).
async fn poll(cs: &[&Client]) -> Vec<Event> {
    let mut all = Vec::new();
    for _ in 0..3 {
        for c in cs {
            for e in c.poll_once().await.unwrap() {
                if let Event::Error { text, .. } = &e {
                    panic!("unexpected error event: {text}");
                }
                all.push(e);
            }
        }
    }
    all
}

/// `c`'s buffer for a channel typed as `name` (`#name` or `#name~tag`).
async fn chan(c: &Client, net: NetworkId, name: &str) -> BufferId {
    c.resolve_channel(net, name).await.unwrap()
}

fn texts(lines: &[ChatLine]) -> Vec<String> {
    lines.iter().filter(|l| l.id.is_some()).map(|l| l.text.clone()).collect()
}

fn errors(evs: &[Event]) -> Vec<String> {
    evs.iter()
        .filter_map(|e| match e {
            Event::Error { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn connectivity(evs: &[Event]) -> Vec<(bool, usize)> {
    evs.iter()
        .filter_map(|e| match e {
            Event::Connectivity { online, queued, .. } => Some((*online, *queued)),
            _ => None,
        })
        .collect()
}

struct Net {
    mem: Arc<MemTransport>,
    cut: Arc<Cut>,
    dirs: Vec<tempfile::TempDir>,
    alice: Client,
    bob: Client,
    carol: Client,
    net: NetworkId,
}

/// alice (whose network can be cut), bob and carol on "fnet"; alice and bob in #general,
/// carol on the network but not in the channel.
async fn setup() -> Net {
    let mem = Arc::new(MemTransport::new());
    let cut = Cut::new(mem.clone());
    let dirs: Vec<tempfile::TempDir> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let alice = client(cut.clone(), dirs[0].path()).await;
    let bob = client(mem.clone(), dirs[1].path()).await;
    let carol = client(mem.clone(), dirs[2].path()).await;
    let net = alice.create_network(&mem.creation_link(URL), "fnet", "alice").await.unwrap();
    for (c, nick) in [(&bob, "bob"), (&carol, "carol")] {
        let link = alice.create_invite(net).await.unwrap();
        c.join_network(&link, nick).await.unwrap();
        alice.poll_once().await.unwrap();
        c.poll_once().await.unwrap();
    }
    poll(&[&alice, &bob, &carol]).await;
    alice.create_channel(net, "#general", false).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    bob.join_channel(net, "#general").await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    Net { mem, cut, dirs, alice, bob, carol, net }
}

/// Bring alice back: skip the backoff and poll once.
async fn reconnect(n: &Net) -> Vec<Event> {
    n.cut.set(false);
    n.alice.retry_now().await;
    n.alice.poll_once().await.unwrap()
}

#[tokio::test]
async fn queued_sends_deliver_in_order_after_reconnect() {
    let n = setup().await;
    let general = chan(&n.alice, n.net, "#general").await;
    let first = n.alice.send(&general, "before the outage", None).await.unwrap();
    poll(&[&n.alice, &n.bob]).await;

    n.cut.set(true);
    let mut rx = n.alice.subscribe();
    let one = n.alice.send(&general, "one", None).await.unwrap();
    let two = n.alice.send_action(&general, "waves", Some(first)).await.unwrap();
    n.alice.send(&general, "three", Some(first)).await.unwrap();
    n.alice.edit(&general, one, "one!").await.unwrap();
    n.alice.react(&general, first, "👍", false).await.unwrap();

    // Local echo right away, as Pending; no error events.
    let mut evs = Vec::new();
    while let Ok(e) = rx.try_recv() {
        evs.push(e);
    }
    assert!(errors(&evs).is_empty(), "{:?}", errors(&evs));
    let pending: Vec<&ChatLine> = evs
        .iter()
        .filter_map(|e| match e {
            Event::Line(l) if l.state == LineState::Pending => Some(l),
            _ => None,
        })
        .collect();
    assert_eq!(pending.len(), 3, "say, /me and reply echo as Pending: {evs:?}");
    assert!(connectivity(&evs).iter().any(|(online, _)| !online), "went offline: {evs:?}");
    let ob = n.alice.outbox().await;
    assert_eq!(ob.len(), 5);
    assert_eq!(ob[0].id, one);
    assert_eq!(ob[1].id, two);
    assert_eq!(ob[1].preview, "/me waves");
    assert_eq!(ob[3].preview, "edit: one!");
    let hist = n.alice.history(&general, 50).await.unwrap();
    let one_line = hist.iter().find(|l| l.id == Some(one)).unwrap();
    assert_eq!(one_line.state, LineState::Pending);
    assert_eq!(one_line.text, "one!", "edit applies locally right away");

    // Offline polls: no error spam, no repeated connectivity events.
    for _ in 0..4 {
        let evs = n.alice.poll_once().await.unwrap();
        assert!(errors(&evs).is_empty(), "{:?}", errors(&evs));
        assert!(connectivity(&evs).is_empty(), "connectivity only on change: {evs:?}");
    }
    // Bob hears nothing yet.
    poll(&[&n.bob]).await;
    assert!(!texts(&n.bob.history(&general, 50).await.unwrap()).contains(&"one".to_string()));

    let evs = reconnect(&n).await;
    assert!(errors(&evs).is_empty(), "{:?}", errors(&evs));
    assert_eq!(connectivity(&evs).last(), Some(&(true, 0)), "{evs:?}");
    let sent: Vec<_> = evs
        .iter()
        .filter_map(|e| match e {
            Event::LineUpdated(l) if l.state == LineState::Sent && l.mine => l.id,
            _ => None,
        })
        .collect();
    assert!(sent.contains(&one) && sent.contains(&two), "{sent:?}");
    assert!(n.alice.outbox().await.is_empty());
    assert!(n.alice.history(&general, 50).await.unwrap().iter().all(|l| l.state == LineState::Sent));

    poll(&[&n.alice, &n.bob]).await;
    let bob_hist = n.bob.history(&general, 50).await.unwrap();
    let t = texts(&bob_hist);
    let pos = |s: &str| t.iter().position(|x| x == s).unwrap_or_else(|| panic!("{s} missing: {t:?}"));
    assert!(pos("before the outage") < pos("one!"));
    assert!(pos("one!") < pos("waves") && pos("waves") < pos("three"), "in order: {t:?}");
    let reacted = bob_hist.iter().find(|l| l.id == Some(first)).unwrap();
    assert_eq!(reacted.reactions.len(), 1, "queued reaction delivered");
    assert_eq!(reacted.reply_count, 2);
}

#[tokio::test]
async fn outbox_survives_restart() {
    let Net { mem, cut, dirs, alice, bob, carol, net } = setup().await;
    let general = chan(&alice, net, "#general").await;
    cut.set(true);
    let id = alice.send(&general, "written on a plane", None).await.unwrap();
    alice.shutdown().await.unwrap();
    drop(alice);

    // Back on the ground: a fresh process, server still unreachable for now.
    let alice = client(cut.clone(), dirs[0].path()).await;
    let ob = alice.outbox().await;
    assert_eq!(ob.len(), 1);
    assert_eq!(ob[0].id, id);
    let line = alice.history(&general, 10).await.unwrap().into_iter().find(|l| l.id == Some(id)).unwrap();
    assert_eq!(line.state, LineState::Pending);

    cut.set(false);
    let evs = alice.poll_once().await.unwrap();
    assert!(errors(&evs).is_empty(), "{:?}", errors(&evs));
    assert!(alice.outbox().await.is_empty(), "flushed on the first pass after restart");
    poll(&[&alice, &bob]).await;
    assert!(texts(&bob.history(&general, 50).await.unwrap()).contains(&"written on a plane".to_string()));
    drop((mem, carol));
}

#[tokio::test]
async fn epoch_change_while_offline_still_delivers() {
    let n = setup().await;
    let general = chan(&n.alice, n.net, "#general").await;
    n.cut.set(true);
    n.alice.send(&general, "queued before carol joined", None).await.unwrap();
    // The channel's epoch moves on without alice: carol joins.
    n.carol.join_channel(n.net, "#general").await.unwrap();
    poll(&[&n.bob, &n.carol]).await;

    let evs = reconnect(&n).await;
    assert!(errors(&evs).is_empty(), "{:?}", errors(&evs));
    assert!(n.alice.outbox().await.is_empty());
    poll(&[&n.alice, &n.bob, &n.carol]).await;
    for c in [&n.bob, &n.carol] {
        assert!(
            texts(&c.history(&general, 50).await.unwrap()).contains(&"queued before carol joined".to_string()),
            "encrypted in the epoch current at send time"
        );
    }
}

#[tokio::test]
async fn permanent_failure_marks_the_line_failed() {
    let n = setup().await;
    // bob's channel; alice joins it; bob (its creator) may kick.
    n.bob.create_channel(n.net, "#bobs", false).await.unwrap();
    poll(&[&n.alice, &n.bob]).await;
    n.alice.join_channel(n.net, "#bobs").await.unwrap();
    poll(&[&n.alice, &n.bob]).await;
    let bobs = chan(&n.alice, n.net, "#bobs").await;

    n.cut.set(true);
    let id = n.alice.send(&bobs, "you can't kick me", None).await.unwrap();
    n.bob.kick(&bobs, "alice", None).await.unwrap();
    poll(&[&n.bob]).await;

    let mut rx = n.alice.subscribe();
    reconnect(&n).await;
    let mut evs = Vec::new();
    while let Ok(e) = rx.try_recv() {
        evs.push(e);
    }
    assert!(n.alice.outbox().await.is_empty(), "not retried forever");
    let failed_line = evs.iter().any(|e| {
        matches!(e, Event::LineUpdated(l) if l.id == Some(id) && matches!(l.state, LineState::Failed(_)))
    });
    let failed_error = errors(&evs).iter().any(|t| t.contains("couldn't deliver"));
    assert!(failed_line || failed_error, "the user hears the message failed: {evs:?}");
}

#[tokio::test]
async fn offline_commands_fail_fast_with_offline() {
    let n = setup().await;
    let general = chan(&n.alice, n.net, "#general").await;
    n.cut.set(true);
    // Not yet known to be offline: the network failure is mapped, and marks it offline.
    let e = n.alice.create_channel(n.net, "#new", false).await.unwrap_err();
    assert!(matches!(e, ClientError::Offline(_)), "{e:?}");
    assert!(e.to_string().contains("mem.test:7878"), "{e}");
    assert!(!e.to_string().contains("os error"), "friendly, no raw transport text: {e}");
    // Known offline now: every round-trip command fails fast.
    for r in [
        n.alice.create_channel(n.net, "#new2", false).await.map(|_| ()),
        n.alice.join_channel(n.net, "#elsewhere").await.map(|_| ()),
        n.alice.open_query(n.net, "carol").await.map(|_| ()),
        n.alice.invite(&general, "carol").await,
        n.alice.kick(&general, "bob", None).await,
        n.alice.part(&general, None).await,
        n.alice.set_nick(n.net, "alicia").await,
        n.alice.leave_network(n.net, None).await,
        n.alice.create_network(&n.mem.creation_link(URL), "other", "a").await.map(|_| ()),
    ] {
        let e = r.unwrap_err();
        assert!(matches!(e, ClientError::Offline(_)), "{e:?}");
    }
    // Messages still queue.
    n.alice.send(&general, "still fine", None).await.unwrap();
    // A server the client can't reach can't be joined through either, with a friendly error.
    let elsewhere = rainshadow_proto::invite::InviteLink::new(
        "http://elsewhere.test:7878",
        Secret32::random(),
        rainshadow_proto::ids::Fingerprint::random(),
    )
    .unwrap()
    .to_url();
    let e = n.alice.join_network(&elsewhere, "alicia").await.unwrap_err();
    assert!(matches!(e, ClientError::Offline(_)), "{e:?}");
    drop(n.mem);
}

#[tokio::test]
async fn whole_server_outage_and_connectivity_api() {
    let n = setup().await;
    let general = chan(&n.alice, n.net, "#general").await;
    n.mem.set_offline(true);
    let evs = n.bob.poll_once().await.unwrap();
    assert!(errors(&evs).is_empty(), "{:?}", errors(&evs));
    assert_eq!(connectivity(&evs), vec![(false, 0)]);
    assert!(
        evs.iter().any(|e| matches!(e, Event::ServerStatus { reachable: false, .. })),
        "legacy event still emitted"
    );
    n.bob.send(&general, "hello?", None).await.unwrap();
    let c = n.bob.connectivity().await;
    assert_eq!(c.len(), 1);
    assert!(!c[0].online);
    assert_eq!(c[0].queued, 1);
    assert!(c[0].next_retry_ms.is_some());
    // Backoff: polls before the probe is due don't hit the server (and stay quiet).
    for _ in 0..3 {
        let evs = n.bob.poll_once().await.unwrap();
        assert!(errors(&evs).is_empty() && connectivity(&evs).is_empty(), "{evs:?}");
    }
    // Discarding a queued message removes its line for good and updates the queue count.
    let ob = n.bob.outbox().await;
    let mut rx = n.bob.subscribe();
    n.bob.discard_pending(ob[0].id).await.unwrap();
    let mut evs = Vec::new();
    while let Ok(e) = rx.try_recv() {
        evs.push(e);
    }
    assert!(evs.iter().any(|e| matches!(e, Event::LineRemoved { id, .. } if *id == ob[0].id)), "{evs:?}");
    assert_eq!(connectivity(&evs), vec![(false, 0)]);
    assert!(n.bob.history(&general, 50).await.unwrap().iter().all(|l| l.id != Some(ob[0].id)));
    assert!(n.bob.search("hello?", None, 10).await.unwrap().is_empty());
    assert!(n.bob.discard_pending(ob[0].id).await.is_err());

    n.mem.set_offline(false);
    n.bob.retry_now().await;
    let evs = n.bob.poll_once().await.unwrap();
    assert_eq!(connectivity(&evs), vec![(true, 0)]);
    assert!(n.bob.connectivity().await[0].online);
}

#[tokio::test]
async fn refused_key_is_reported_once_not_per_buffer() {
    let n = setup().await;
    // A server that refuses the network's key: simulate by a transport that answers 401 to
    // everything except /v2/info.
    struct Unauth(Arc<MemTransport>);
    #[async_trait]
    impl Transport for Unauth {
        async fn info(&self) -> Result<ServerInfo, TransportError> {
            self.0.info().await
        }
        async fn create_network(&self, _: &str, _: [u8; 32]) -> Result<ServerNetId, TransportError> {
            Err(TransportError::Unauthorized)
        }
        async fn key_status(&self, _: &ServerNetId, _: &Secret32) -> Result<KeyStatus, TransportError> {
            Err(TransportError::Unauthorized)
        }
        async fn key_probe(&self, _: &ServerNetId, _: [u8; 32]) -> Result<bool, TransportError> {
            Ok(false)
        }
        async fn rotate_key(&self, _: &ServerNetId, _: &Secret32, _: [u8; 32]) -> Result<(), TransportError> {
            Err(TransportError::Unauthorized)
        }
        async fn register_invite(&self, _: &ServerNetId, _: &Secret32, _: &MailboxId, _: [u8; 32], _: u64) -> Result<(), TransportError> {
            Err(TransportError::Unauthorized)
        }
        async fn revoke_invite(&self, _: &MailboxId, _: &Secret32) -> Result<(), TransportError> {
            Err(TransportError::Unauthorized)
        }
        async fn append(&self, _: &WriteAuth, _: &MailboxId, _: Vec<u8>, _: Option<rainshadow_proto::api::EpochSignature>) -> Result<AppendOutcome, TransportError> {
            Err(TransportError::Unauthorized)
        }
        async fn fetch(&self, _: &MailboxId, _: u64, _: u32) -> Result<FetchPage, TransportError> {
            Err(TransportError::Unauthorized)
        }
        async fn put_slot(&self, _: &ServerNetId, _: &Secret32, _: &MailboxId, _: Vec<u8>) -> Result<(), TransportError> {
            Err(TransportError::Unauthorized)
        }
        async fn get_slot(&self, _: &MailboxId) -> Result<Option<Vec<u8>>, TransportError> {
            Err(TransportError::Unauthorized)
        }
        async fn kp_deposit(&self, _: &ServerNetId, _: &Secret32, _: &MailboxId, _: rainshadow_proto::api::KpDepositRequest) -> Result<rainshadow_proto::api::KpCountResponse, TransportError> {
            Err(TransportError::Unauthorized)
        }
        async fn kp_claim(&self, _: &ServerNetId, _: &Secret32, _: &MailboxId, _: Option<&Secret32>) -> Result<Option<Vec<u8>>, TransportError> {
            Err(TransportError::Unauthorized)
        }
        async fn kp_count(&self, _: &ServerNetId, _: &Secret32, _: &MailboxId, _: rainshadow_proto::api::KpCountRequest) -> Result<rainshadow_proto::api::KpCountResponse, TransportError> {
            Err(TransportError::Unauthorized)
        }
    }
    let dir = &n.dirs[1];
    let Net { bob, mem, .. } = n;
    bob.shutdown().await.unwrap();
    drop(bob);
    let t: Arc<dyn Transport> = Arc::new(Unauth(mem));
    let bob = client(t, dir.path()).await;
    let mut all = Vec::new();
    for _ in 0..4 {
        all.extend(bob.poll_once().await.unwrap());
    }
    let errs = errors(&all);
    assert_eq!(errs.len(), 1, "one report for the server, not one per buffer or pass: {errs:?}");
    assert!(errs[0].contains("write key"), "{errs:?}");
    assert!(connectivity(&all).is_empty(), "a 401 is not 'offline': {all:?}");
}

#[tokio::test]
async fn failed_message_can_be_retried_or_discarded() {
    let n = setup().await;
    let general = chan(&n.alice, n.net, "#general").await;
    n.cut.set(true);
    let keep = n.alice.send(&general, "retry me", None).await.unwrap();
    let toss = n.alice.send(&general, "throw me away", None).await.unwrap();
    // The server comes back but rejects alice's writes: both are given up on.
    n.cut.unauth.store(true, Ordering::SeqCst);
    reconnect(&n).await;
    assert!(n.alice.outbox().await.is_empty());
    let hist = n.alice.history(&general, 50).await.unwrap();
    for id in [keep, toss] {
        let l = hist.iter().find(|l| l.id == Some(id)).unwrap();
        assert!(matches!(l.state, LineState::Failed(ref why) if why.contains("write key")), "{l:?}");
    }
    let seq_before = hist.iter().find(|l| l.id == Some(keep)).unwrap().seq;

    // Fixed (e.g. the network rekeyed): retry keeps the id and the place.
    n.cut.unauth.store(false, Ordering::SeqCst);
    let mut rx = n.alice.subscribe();
    n.alice.retry_pending(keep).await.unwrap();
    let mut evs = Vec::new();
    while let Ok(e) = rx.try_recv() {
        evs.push(e);
    }
    let states: Vec<LineState> = evs
        .iter()
        .filter_map(|e| match e {
            Event::LineUpdated(l) if l.id == Some(keep) => Some(l.state.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(states, vec![LineState::Pending, LineState::Sent], "{evs:?}");
    let l = n.alice.history(&general, 50).await.unwrap().into_iter().find(|l| l.id == Some(keep)).unwrap();
    assert_eq!((l.seq, l.state), (seq_before, LineState::Sent));
    assert!(n.alice.retry_pending(keep).await.is_err(), "only failed messages can be retried");

    // Discarding the other failed one removes it from history for good.
    n.alice.discard_pending(toss).await.unwrap();
    assert!(n.alice.history(&general, 50).await.unwrap().iter().all(|l| l.id != Some(toss)));
    assert!(n.alice.retry_pending(toss).await.is_err());

    poll(&[&n.alice, &n.bob]).await;
    let t = texts(&n.bob.history(&general, 50).await.unwrap());
    assert!(t.contains(&"retry me".to_string()) && !t.contains(&"throw me away".to_string()), "{t:?}");
}

/// The server's release is kept from `/v2/info` (shown to the user; compared with the newest
/// release to say when the server needs updating) and re-read when the server comes back,
/// with a `ServerUpdated` event when it changed.
#[tokio::test]
async fn server_version_is_kept_and_refreshed_on_reconnect() {
    let n = setup().await;
    let before = n.alice.servers().await;
    assert_eq!(before.len(), 1);
    assert_eq!(before[0].version.as_deref(), Some("0.2.30"));
    // bob talks to the bare MemTransport, which says nothing about its version.
    assert_eq!(n.bob.servers().await[0].version, None);

    // The server is updated while alice is cut off; the probe that finds it back reads it.
    n.cut.set(true);
    n.alice.retry_now().await;
    n.alice.poll_once().await.unwrap();
    n.cut.set_version("0.2.31");
    let evs = reconnect(&n).await;
    let updated: Vec<_> = evs
        .iter()
        .filter_map(|e| match e {
            Event::ServerUpdated(s) => Some((s.url.clone(), s.version.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(updated, vec![(URL.to_string(), Some("0.2.31".to_string()))]);
    assert_eq!(n.alice.servers().await[0].version.as_deref(), Some("0.2.31"));

    // The same version again is no news.
    n.cut.set(true);
    n.alice.retry_now().await;
    n.alice.poll_once().await.unwrap();
    let evs = reconnect(&n).await;
    assert!(!evs.iter().any(|e| matches!(e, Event::ServerUpdated(_))), "{evs:?}");

    // It survives a restart.
    drop(n.alice);
    let again = client(n.cut.clone(), n.dirs[0].path()).await;
    assert_eq!(again.servers().await[0].version.as_deref(), Some("0.2.31"));
}
