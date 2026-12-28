//! Phase R local-only additions (REDESIGN §11, C14–C21), multi-client against a shared
//! `MemTransport`: read positions and catch-up, followed threads, seams, notify levels and
//! highlight words, compared marks, invite notes and message paths.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use rainshadow_core::atrest::{self, KdfParams};
use rainshadow_core::transport::{AppendOutcome, FetchPage, MemTransport, Transport, TransportError, WriteAuth};
use rainshadow_core::{
    BufferId, BufferInfo, ChatLine, Client, ClientConfig, Compared, Event, ForYouReason, LineState,
    MemberChangeKind, MemberId, MsgId, NetworkId, NotifyLevel, SealedFor,
};
use rainshadow_proto::api::{KeyStatus, ServerInfo};
use rainshadow_proto::ids::{MailboxId, Secret32, ServerNetId};

/// `MemTransport` with an off switch (an unreachable server).
struct Flaky {
    inner: Arc<MemTransport>,
    down: AtomicBool,
}

impl Flaky {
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
    c.kdf_params = KdfParams::INSECURE_TEST;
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

async fn info(c: &Client, b: &BufferId) -> BufferInfo {
    c.buffers().await.into_iter().find(|i| &i.id == b).expect("buffer")
}

async fn seams(c: &Client, b: &BufferId) -> Vec<ChatLine> {
    c.history(b, 500).await.unwrap().into_iter().filter(|l| l.change.is_some()).collect()
}

struct Net {
    t: Arc<MemTransport>,
    flaky: Arc<Flaky>,
    dirs: Vec<tempfile::TempDir>,
    alice: Client,
    bob: Client,
    carol: Client,
    net: NetworkId,
    general: BufferId,
}

impl Net {
    fn id_of(&self, c: &Client) -> impl std::future::Future<Output = MemberId> {
        let c = c.clone();
        async move { c.networks().await[0].my_member }
    }
}

/// alice creates "fnet" and invites bob and carol; all three join #general. alice talks
/// through a server that can be switched off.
async fn setup() -> Net {
    let t = Arc::new(MemTransport::new());
    let flaky = Arc::new(Flaky { inner: t.clone(), down: AtomicBool::new(false) });
    let dirs: Vec<tempfile::TempDir> = (0..4).map(|_| tempfile::tempdir().unwrap()).collect();
    let alice = client(flaky.clone(), dirs[0].path()).await;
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
    Net { t, flaky, dirs, alice, bob, carol, net, general }
}

// ---------------------------------------------------------------------------------------
// C14
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn read_positions_survive_a_restart() {
    let Net { t: _t, flaky, dirs, alice, bob, carol: _c, net: _n, general, .. } = setup().await;
    alice.mark_read(&general).await;
    let r0 = info(&alice, &general).await.read;
    assert!(r0.at_ms > 0);
    bob.send(&general, "one", None).await.unwrap();
    bob.send(&general, "two, alice", None).await.unwrap();
    poll(&[&alice, &bob]).await;
    let b = info(&alice, &general).await;
    assert_eq!((b.unread, b.mentions, b.for_you), (2, 1, 1));
    assert_eq!(b.read.seq, r0.seq, "reading nothing moves nothing");

    // since(): what's new from the read position, and when that was.
    let s = alice.since(&general, None, 10).await.unwrap();
    assert_eq!((s.since_seq, s.since_ms, s.new_lines, s.more), (r0.seq, r0.at_ms, 2, false));
    assert_eq!(s.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["one", "two, alice"]);
    let s1 = alice.since(&general, None, 1).await.unwrap();
    assert_eq!((s1.lines.len(), s1.more), (1, true));

    // Restart: the counts come back from the persisted position.
    alice.shutdown().await.unwrap();
    drop(alice);
    let alice = client(flaky.clone(), dirs[0].path()).await;
    let b = info(&alice, &general).await;
    assert_eq!((b.unread, b.mentions, b.for_you), (2, 1, 1), "counts persist across a restart");
    assert_eq!(b.read, info(&alice, &general).await.read);
    assert_eq!(b.read.seq, r0.seq);

    // Reading moves the position and keeps the previous one for the divider.
    alice.mark_read(&general).await;
    let r1 = info(&alice, &general).await.read;
    assert_eq!((r1.prev_seq, r1.prev_at_ms), (r0.seq, r0.at_ms));
    assert!(r1.seq > r0.seq && r1.at_ms >= r0.at_ms);
    alice.shutdown().await.unwrap();
    drop(alice);
    let alice = client(flaky.clone(), dirs[0].path()).await;
    let b = info(&alice, &general).await;
    assert_eq!((b.unread, b.mentions, b.for_you), (0, 0, 0));
    assert_eq!(b.read, r1);

    // My own message doesn't make a read buffer unread, and moves the position past it.
    alice.send(&general, "mine", None).await.unwrap();
    let b = info(&alice, &general).await;
    assert_eq!(b.unread, 0);
    assert_eq!(b.read.seq, r1.seq + 1);
}

#[tokio::test]
async fn an_old_data_dir_opens_with_everything_read() {
    let Net { flaky, dirs, alice, bob, general, .. } = setup().await;
    bob.send(&general, "before the upgrade", None).await.unwrap();
    poll(&[&alice, &bob]).await;
    assert_eq!(info(&alice, &general).await.unread, 1);
    alice.shutdown().await.unwrap();
    drop(alice);
    // A data dir from before phase R has no local.json.
    let local = dirs[0].path().join("local.json");
    assert!(local.exists());
    std::fs::remove_file(&local).unwrap();
    let alice = client(flaky.clone(), dirs[0].path()).await;
    let b = info(&alice, &general).await;
    assert_eq!((b.unread, b.mentions), (0, 0), "existing history counts as read");
    assert_eq!(b.read.seq as usize, alice.history(&general, 1000).await.unwrap().len());
    // New lines count from there, and the file comes back.
    bob.send(&general, "after the upgrade", None).await.unwrap();
    poll(&[&alice, &bob]).await;
    assert_eq!(info(&alice, &general).await.unread, 1);
    assert!(local.exists());
    // A damaged local.json doesn't keep the data dir from opening.
    alice.shutdown().await.unwrap();
    drop(alice);
    std::fs::write(&local, b"{ not json").unwrap();
    let alice = client(flaky.clone(), dirs[0].path()).await;
    assert_eq!(alice.networks().await.len(), 1);
    let evs = alice.poll_once().await.unwrap();
    assert!(
        evs.iter().any(|e| matches!(e, Event::Error { text, .. } if text.contains("local.json"))),
        "{evs:?}"
    );
}

#[tokio::test]
async fn local_state_is_encrypted_at_rest() {
    let Net { alice, bob, general, net, dirs, .. } = setup().await;
    alice.enable_encryption("correct horse battery").await.unwrap();
    alice.add_highlight(net, "spyhoppingorca").await.unwrap();
    alice.create_invite_with_note(net, Some("scarlet-from-offshore")).await.unwrap();
    bob.send(&general, "a spyhoppingorca moment", None).await.unwrap();
    poll(&[&alice, &bob]).await;
    alice.mark_read(&general).await;
    alice.shutdown().await.unwrap();
    let bytes = std::fs::read(dirs[0].path().join("local.json")).unwrap();
    assert!(atrest::is_encrypted(&bytes));
    for needle in [&b"spyhoppingorca"[..], b"scarlet-from-offshore"] {
        assert!(!bytes.windows(needle.len()).any(|w| w == needle));
    }
}

#[tokio::test]
async fn catch_up_lists_what_needs_me_with_reasons() {
    let n = setup().await;
    let (a, b, c, g) = (&n.alice, &n.bob, &n.carol, &n.general);
    a.add_highlight(n.net, "Orca").await.unwrap();
    let root = a.send(g, "who has seen the stale join slot?", None).await.unwrap();
    poll(&[a, b, c]).await;
    a.mark_all_read(None).await;
    assert!(a.catch_up(5).await.for_you.is_empty());

    b.send(g, "hey alice", None).await.unwrap();
    b.send(g, "the orca is back", None).await.unwrap();
    let reply = b.send(g, "me, yesterday", Some(root)).await.unwrap();
    poll(&[a, b, c]).await;
    c.send(g, "same here", Some(reply)).await.unwrap();
    let q = b.open_query(n.net, "alice").await.unwrap();
    b.send(&q, "psst", None).await.unwrap();
    poll(&[a, b, c]).await;

    let cu = a.catch_up(5).await;
    let reasons: HashSet<ForYouReason> = cu.for_you.iter().map(|i| i.reason.clone()).collect();
    let want: HashSet<ForYouReason> = [
        ForYouReason::Direct,
        ForYouReason::Mention,
        ForYouReason::Highlight("Orca".into()),
        ForYouReason::ReplyToMe,
        ForYouReason::FollowedThread { root },
    ]
    .into_iter()
    .collect();
    assert_eq!(reasons, want, "{:?}", cu.for_you);
    assert!(cu.for_you.windows(2).all(|w| w[0].line.ts_ms >= w[1].line.ts_ms), "newest first");
    let gc = cu.buffers.iter().find(|x| &x.buffer.id == g).expect("general in catch-up");
    assert_eq!(gc.new_lines, 4);
    assert_eq!(gc.buffer.for_you, 4);
    assert!(cu.buffers.iter().any(|x| matches!(x.buffer.id, BufferId::Query { .. })));
    // Highlights fold into mentions_me.
    let h = a.history(g, 50).await.unwrap();
    assert!(h.iter().any(|l| l.text == "the orca is back" && l.mentions_me));
    // Each unseen line carries its reason; my own and ordinary lines don't.
    let reason = |t: &str| h.iter().find(|l| l.text == t).unwrap().for_you.clone();
    assert_eq!(reason("hey alice"), Some(ForYouReason::Mention));
    assert_eq!(reason("the orca is back"), Some(ForYouReason::Highlight("Orca".into())));
    assert_eq!(reason("me, yesterday"), Some(ForYouReason::ReplyToMe));
    assert_eq!(reason("same here"), Some(ForYouReason::FollowedThread { root }));
    assert_eq!(reason("who has seen the stale join slot?"), None);
    // ...and so does the live Line event.
    let mut rx = a.subscribe();
    b.send(g, "alice, one more", None).await.unwrap();
    a.poll_once().await.unwrap();
    let mut live = None;
    while let Ok(e) = rx.try_recv() {
        if let Event::Line(l) = e
            && l.text == "alice, one more"
        {
            live = Some(l.for_you);
        }
    }
    assert_eq!(live, Some(Some(ForYouReason::Mention)));

    // Reading the channel clears everything but the followed thread's new reply...
    a.mark_read(g).await;
    let left: Vec<ForYouReason> = a
        .catch_up(5)
        .await
        .for_you
        .into_iter()
        .filter(|i| &i.line.buffer == g)
        .map(|i| i.reason)
        .collect();
    assert_eq!(left, vec![ForYouReason::FollowedThread { root }]);
    assert_eq!(info(a, g).await.for_you, 1);
    // ...which goes when the thread is read.
    a.mark_thread_read(g, root).await.unwrap();
    assert_eq!(info(a, g).await.for_you, 0);

    // Quiet buffers need nothing and show as a count only.
    let aq = a.buffers().await.into_iter().find(|i| matches!(i.id, BufferId::Query { .. })).unwrap().id;
    assert_eq!(info(a, &aq).await.notify, NotifyLevel::All);
    a.set_notify(&aq, NotifyLevel::Quiet).await.unwrap();
    let qi = info(a, &aq).await;
    assert_eq!((qi.notify, qi.for_you, qi.unread), (NotifyLevel::Quiet, 0, 1));
    let cu = a.catch_up(5).await;
    assert!(cu.for_you.is_empty());
    let qc = cu.buffers.iter().find(|x| x.buffer.id == aq).unwrap();
    assert!(qc.lines.is_empty() && qc.new_lines == 1);
    assert_eq!(info(a, &BufferId::Network(n.net)).await.notify, NotifyLevel::ForYou, "network default");

    // /done: everything read.
    a.mark_all_read(Some(n.net)).await;
    let cu = a.catch_up(5).await;
    assert!(cu.buffers.iter().all(|x| x.new_lines == 0), "{:?}", cu.buffers);
}

// ---------------------------------------------------------------------------------------
// C15
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn threads_follow_automatically_and_by_hand() {
    let n = setup().await;
    let (a, b, c, g) = (&n.alice, &n.bob, &n.carol, &n.general);
    let root = c.send(g, "carol's question", None).await.unwrap();
    poll(&[a, b, c]).await;
    // Nobody but carol follows it yet.
    assert!(a.followed_threads().await.is_empty());
    let mut rx = b.subscribe();
    let r1 = b.send(g, "bob answers", Some(root)).await.unwrap();
    let s = b.thread_summary(g, r1).await.unwrap();
    assert_eq!((s.root, s.following, s.replies, s.new_replies), (root, true, 1, 0), "replying follows");
    let mut saw = false;
    while let Ok(e) = rx.try_recv() {
        saw |= matches!(e, Event::ThreadUpdated(t) if t.root == root && t.following);
    }
    assert!(saw, "ThreadUpdated on auto-follow");
    poll(&[a, b, c]).await;
    let cs = c.thread_summary(g, root).await.unwrap();
    assert!(cs.following, "a reply to the thread I started follows it");
    assert_eq!(cs.new_replies, 1);

    // alice follows by hand; nothing old is new.
    let s = a.follow_thread(g, r1).await.unwrap();
    assert_eq!((s.root, s.following, s.new_replies), (root, true, 0));
    b.send(g, "and another thing", Some(r1)).await.unwrap();
    poll(&[a, b, c]).await;
    let s = a.thread_summary(g, root).await.unwrap();
    assert_eq!((s.replies, s.new_replies), (2, 1));
    assert_eq!(s.repliers, vec!["bob".to_string()]);
    assert!(s.last_reply_ms > 0);
    assert_eq!(a.followed_threads().await.len(), 1);
    let all = a.thread_summaries(g).await.unwrap();
    assert_eq!(all.len(), 1);
    a.mark_thread_read(g, root).await.unwrap();
    assert_eq!(a.thread_summary(g, root).await.unwrap().new_replies, 0);

    // Unfollowing also stops auto-follow; a reply of mine follows again.
    let s = c.unfollow_thread(g, root).await.unwrap();
    assert!(!s.following);
    b.send(g, "carol?", Some(root)).await.unwrap();
    poll(&[a, b, c]).await;
    assert!(!c.thread_summary(g, root).await.unwrap().following, "muted threads stay unfollowed");
    c.send(g, "ok ok", Some(root)).await.unwrap();
    assert!(c.thread_summary(g, root).await.unwrap().following);

    // Follow state survives a restart.
    let Net { flaky, dirs, alice, .. } = n;
    alice.shutdown().await.unwrap();
    drop(alice);
    let alice = client(flaky.clone(), dirs[0].path()).await;
    assert_eq!(alice.followed_threads().await.len(), 1);
}

// ---------------------------------------------------------------------------------------
// C16
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn membership_changes_are_seams_with_actor_and_reason() {
    let n = setup().await;
    let (a, b, c, g) = (&n.alice, &n.bob, &n.carol, &n.general);
    let (ida, idb, idc) = (n.id_of(a).await, n.id_of(b).await, n.id_of(c).await);

    // Self-joins of the open channel, as alice saw them, with the count from then on.
    let s = seams(a, g).await;
    let created = s.iter().find(|l| l.change.as_ref().unwrap().kind == MemberChangeKind::Created).unwrap();
    let ch = created.change.as_ref().unwrap();
    assert_eq!((ch.member, ch.me, ch.can_read), (Some(ida), true, Some(1)));
    let joins: Vec<_> = s
        .iter()
        .filter_map(|l| l.change.clone())
        .filter(|c| c.kind == MemberChangeKind::Joined)
        .collect();
    assert_eq!(joins.len(), 2, "{s:?}");
    assert_eq!((joins[0].member, joins[0].actor, joins[0].can_read), (Some(idb), None, Some(2)));
    assert_eq!((joins[1].member, joins[1].can_read), (Some(idc), Some(3)));
    assert!(s.iter().all(|l| l.kind == rainshadow_core::LineKind::Notice && l.id.is_none()));

    // Adding someone to a closed channel: the actor is the adder, on both sides.
    let offshore = a.create_channel(n.net, "#offshore", true).await.unwrap();
    a.invite(&offshore, "bob").await.unwrap();
    poll(&[a, b]).await;
    let added = seams(a, &offshore).await.into_iter().filter_map(|l| l.change).find(|c| c.kind == MemberChangeKind::Added).unwrap();
    assert_eq!((added.member, added.actor, added.actor_nick.as_deref(), added.can_read), (Some(idb), Some(ida), Some("alice"), Some(2)));
    let bn = b.resolve_channel(n.net, "#offshore").await.unwrap();
    let mine = seams(b, &bn).await.into_iter().filter_map(|l| l.change).find(|c| c.me).unwrap();
    assert_eq!((mine.kind, mine.actor), (MemberChangeKind::Added, Some(ida)));

    // A part is in progress until someone commits the removal, then settles in place.
    b.part(&bn, Some("off to #songs")).await.unwrap();
    let evs = a.poll_once().await.unwrap();
    let leaving = evs.iter().find_map(|e| match e {
        Event::Line(l) if l.change.as_ref().is_some_and(|c| c.kind == MemberChangeKind::Leaving) => Some(l.clone()),
        _ => None,
    });
    let leaving = leaving.expect("a Leaving seam");
    let lc = leaving.change.as_ref().unwrap();
    assert!(lc.in_progress());
    assert_eq!((lc.member, lc.reason.as_deref(), lc.can_read), (Some(idb), Some("off to #songs"), None));
    let settled = evs.iter().find_map(|e| match e {
        Event::SeamUpdated(l) => Some(l.clone()),
        _ => None,
    });
    let settled = match settled {
        Some(s) => s,
        None => a
            .poll_once()
            .await
            .unwrap()
            .into_iter()
            .find_map(|e| match e {
                Event::SeamUpdated(l) => Some(l),
                _ => None,
            })
            .expect("SeamUpdated once the removal lands"),
    };
    assert_eq!((settled.buffer.clone(), settled.seq), (offshore.clone(), leaving.seq), "same line");
    let sc = settled.change.unwrap();
    assert_eq!((sc.kind, sc.can_read, sc.reason.as_deref()), (MemberChangeKind::Left, Some(1), Some("off to #songs")));
    let after = seams(a, &offshore).await;
    assert_eq!(after.iter().filter(|l| l.change.as_ref().unwrap().member == Some(idb)).count(), 2, "added + left, one line each");

    // A kick: the commit names the remover; my own seam carries my reason.
    a.kick(g, "carol", Some("too noisy")).await.unwrap();
    poll(&[a, b, c]).await;
    let k = seams(a, g).await.into_iter().filter_map(|l| l.change).find(|c| c.kind == MemberChangeKind::Removed).unwrap();
    assert_eq!((k.member, k.actor, k.reason.as_deref(), k.can_read), (Some(idc), Some(ida), Some("too noisy"), Some(2)));
    let kb = seams(b, g).await.into_iter().filter_map(|l| l.change).find(|c| c.kind == MemberChangeKind::Removed).unwrap();
    assert_eq!((kb.member, kb.actor, kb.reason), (Some(idc), Some(ida), None), "others get the reason as chat");
    let kc = seams(c, g).await.into_iter().filter_map(|l| l.change).find(|c| c.me && c.kind == MemberChangeKind::Removed).unwrap();
    assert_eq!(kc.actor, Some(ida));
}

// ---------------------------------------------------------------------------------------
// C18, C20, C21
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn compared_marks_reset_loudly_on_a_new_key() {
    let n = setup().await;
    let (a, b) = (&n.alice, &n.bob);
    let m = a.mark_compared(n.net, "bob").await.unwrap();
    assert!(matches!(m.compared, Compared::Yes { .. }), "{m:?}");
    let names = a.names(&BufferId::Network(n.net)).await.unwrap();
    assert!(names.iter().any(|x| x.nick == "bob" && matches!(x.compared, Compared::Yes { .. })));
    assert!(names.iter().filter(|x| x.nick != "bob").all(|x| x.compared == Compared::Never));
    assert_eq!(a.compared_marks(n.net).await.unwrap().len(), 1);
    assert!(a.mark_compared(n.net, "alice").await.is_err(), "not myself");

    // bob leaves; someone joins as "bob" with another key.
    b.leave_network(n.net, None).await.unwrap();
    poll(&[a, &n.carol]).await;
    let dave = client(n.t.clone(), n.dirs[3].path()).await;
    let link = a.create_invite(n.net).await.unwrap();
    dave.join_network(&link, "bob").await.unwrap();
    a.poll_once().await.unwrap();
    dave.poll_once().await.unwrap();
    let mut events = vec![];
    for _ in 0..3 {
        events.extend(a.poll_once().await.unwrap());
        dave.poll_once().await.unwrap();
    }
    let ev = events.iter().find_map(|e| match e {
        Event::ComparedKeyChanged { nick, .. } => Some(nick.clone()),
        _ => None,
    });
    assert!(ev.is_some_and(|nk| nk.starts_with("bob")), "{events:?}");
    let new_bob = a.names(&BufferId::Network(n.net)).await.unwrap().into_iter().find(|x| x.nick.starts_with("bob")).unwrap();
    assert!(matches!(new_bob.compared, Compared::KeyChanged { .. }), "{new_bob:?}");
    let nb = a.history(&BufferId::Network(n.net), 100).await.unwrap();
    assert!(nb.iter().any(|l| l.text.contains("is not the one you compared")));
    // Comparing again replaces the stale mark.
    a.mark_compared(n.net, &new_bob.nick).await.unwrap();
    assert_eq!(a.compared_marks(n.net).await.unwrap().len(), 1);
    a.unmark_compared(n.net, &new_bob.nick).await.unwrap();
    assert!(a.compared_marks(n.net).await.unwrap().is_empty());
    assert!(a.unmark_compared(n.net, &new_bob.nick).await.is_err());
}

#[tokio::test]
async fn invite_notes_stay_local_and_show_in_invites() {
    let n = setup().await;
    let a = &n.alice;
    let link = a.create_invite_with_note(n.net, Some("  Granny, from the climbing gym ")).await.unwrap();
    assert!(!link.contains("Granny") && !link.contains("climbing"));
    let inv = a.invites(n.net).await.unwrap();
    let mine = inv.iter().find(|i| i.note.is_some()).unwrap();
    assert_eq!(mine.note.as_deref(), Some("Granny, from the climbing gym"));
    a.set_invite_note(n.net, &mine.id, Some("Granny")).await.unwrap();
    assert!(a.invites(n.net).await.unwrap().iter().any(|i| i.note.as_deref() == Some("Granny")));
    assert!(a.set_invite_note(n.net, "0000000000000000", Some("x")).await.is_err());
    a.revoke_invite(n.net, &mine.id).await.unwrap();
    let plain = a.create_invite(n.net).await.unwrap();
    assert!(!plain.is_empty());
    assert!(a.invites(n.net).await.unwrap().iter().all(|i| i.note.is_none()));

    // The note names the joiner when the invite is used, and the admission brings the
    // comparison to the inviter: both fingerprints in the network buffer, and an event with
    // the same, so the client can show it where the inviter is looking.
    let link = a.create_invite_with_note(n.net, Some("Scarlet")).await.unwrap();
    let dave = client(n.t.clone(), n.dirs[3].path()).await;
    let mut rx = a.subscribe();
    dave.join_network(&link, "scarlet").await.unwrap();
    poll(&[a, &dave]).await;
    let nb = a.history(&BufferId::Network(n.net), 100).await.unwrap();
    assert!(nb.iter().any(|l| l.text == "invite accepted: scarlet is joining (the invite for Scarlet)"), "{nb:?}");
    let dave_net = dave.networks().await[0].clone();
    let me = a.networks().await.into_iter().find(|x| x.id == n.net).unwrap();
    let want = format!(
        "compare fingerprints with scarlet out loud, then mark them as compared. Theirs: {}. Yours: {}",
        dave_net.my_fingerprint.grouped(),
        me.my_fingerprint.grouped()
    );
    assert!(nb.iter().any(|l| l.text == want), "{nb:?}");
    let mut admitted = None;
    while let Ok(e) = rx.try_recv() {
        if let Event::InviteAdmitted(x) = e {
            admitted = Some(x);
        }
    }
    let x = admitted.expect("InviteAdmitted event");
    assert_eq!((x.network, &*x.nick, x.note.as_deref()), (n.net, "scarlet", Some("Scarlet")));
    assert_eq!((x.member, x.fingerprint, x.my_fingerprint), (dave_net.my_member, dave_net.my_fingerprint, me.my_fingerprint));
    // At admission their nick announcement hasn't landed, so they show as their short id
    // (what /whois and /verify take until it does; the poll above has since delivered it).
    assert_eq!(x.shown_as, x.member.to_hex()[..8]);
    let scarlet = a.whois(n.net, "scarlet").await.unwrap();
    assert_eq!((scarlet.id, scarlet.fingerprint), (x.member, x.fingerprint));
    a.mark_compared(n.net, "scarlet").await.unwrap();
    assert!(matches!(a.whois(n.net, "scarlet").await.unwrap().compared, Compared::Yes { .. }));
}

#[tokio::test]
async fn message_path_says_where_a_line_went() {
    let n = setup().await;
    let (a, b, g) = (&n.alice, &n.bob, &n.general);
    let id = a.send(g, "sealed for two", None).await.unwrap();
    let p = a.message_path(g, id).await.unwrap();
    assert!(p.mine);
    assert_eq!(p.state, LineState::Sent);
    let sent = p.sent_ms.expect("sent time recorded");
    assert!(sent >= p.written_ms);
    assert_eq!(p.server_url, "http://mem.test:7878");
    assert!(p.ttl_secs > 0);
    assert_eq!(p.held_until_ms, sent + p.ttl_secs * 1000);
    assert_eq!(p.sealed_for, SealedFor::Recorded(vec!["bob".into(), "carol".into()]));
    poll(&[a, b]).await;
    let theirs = b.message_path(g, id).await.unwrap();
    assert!(!theirs.mine && theirs.sent_ms.is_none());
    assert_eq!(theirs.sealed_for, SealedFor::Recorded(vec!["alice".into(), "carol".into()]));

    // Queued while the server is out of reach: no sent time until it goes out.
    n.flaky.down.store(true, Ordering::SeqCst);
    a.poll_once().await.unwrap();
    let q = a.send(g, "queued", None).await.unwrap();
    let p = a.message_path(g, q).await.unwrap();
    assert_eq!((p.state, p.sent_ms, p.sealed_for), (LineState::Pending, None, SealedFor::NotSealed));
    n.flaky.down.store(false, Ordering::SeqCst);
    a.retry_now().await;
    a.poll_once().await.unwrap();
    a.poll_once().await.unwrap();
    let p = a.message_path(g, q).await.unwrap();
    assert_eq!(p.state, LineState::Sent);
    assert!(p.sent_ms.is_some(), "recorded when the outbox flushed");
    assert_eq!(p.sealed_for, SealedFor::Recorded(vec!["bob".into(), "carol".into()]), "sealed as it flushed");
    // The sent time persists.
    let Net { flaky, dirs, alice, .. } = n;
    alice.shutdown().await.unwrap();
    drop(alice);
    let alice = client(flaky.clone(), dirs[0].path()).await;
    let general = alice.buffers().await.into_iter().find(|b| matches!(b.id, BufferId::Channel { .. })).unwrap().id;
    assert!(alice.message_path(&general, q).await.unwrap().sent_ms.is_some());
}

/// Who a message was sealed for is who was there then, not who is there now: recorded on
/// each device as it sealed or opened it; without the record, worked out from the seams
/// since and said to be a guess.
#[tokio::test]
async fn sealed_for_is_who_was_there_then() {
    let n = setup().await;
    let (a, b, c) = (&n.alice, &n.bob, &n.carol);
    let offshore = a.create_channel(n.net, "#offshore", true).await.unwrap();
    a.invite(&offshore, "bob").await.unwrap();
    poll(&[a, b, c]).await;
    let bo = b.resolve_channel(n.net, "#offshore").await.unwrap();
    let mine = a.send(&offshore, "before carol", None).await.unwrap();
    poll(&[a, b, c]).await;
    let theirs = b.send(&bo, "also before carol", None).await.unwrap();
    poll(&[a, b, c]).await;
    a.invite(&offshore, "carol").await.unwrap();
    poll(&[a, b, c]).await;
    assert_eq!(a.names(&offshore).await.unwrap().len(), 3);
    let after = a.send(&offshore, "with carol", None).await.unwrap();
    poll(&[a, b, c]).await;

    let at = |cl: &Client, b: BufferId, id: MsgId| {
        let cl = cl.clone();
        async move { cl.message_path(&b, id).await.unwrap().sealed_for }
    };
    assert_eq!(at(a, offshore.clone(), mine).await, SealedFor::Recorded(vec!["bob".into()]));
    assert_eq!(at(a, offshore.clone(), theirs).await, SealedFor::Recorded(vec!["bob".into()]));
    assert_eq!(at(b, bo.clone(), mine).await, SealedFor::Recorded(vec!["alice".into()]));
    assert_eq!(at(a, offshore.clone(), after).await, SealedFor::Recorded(vec!["bob".into(), "carol".into()]));
    let co = c.resolve_channel(n.net, "#offshore").await.unwrap();
    assert_eq!(at(c, co, after).await, SealedFor::Recorded(vec!["alice".into(), "bob".into()]));

    // Without the record (local.json lost): worked out from the seam since, and marked so.
    let Net { flaky, dirs, alice, .. } = n;
    alice.shutdown().await.unwrap();
    drop(alice);
    std::fs::remove_file(dirs[0].path().join("local.json")).unwrap();
    let alice = client(flaky.clone(), dirs[0].path()).await;
    assert_eq!(
        at(&alice, offshore.clone(), mine).await,
        SealedFor::Estimated { names: vec!["bob".into()], changes: 1 }
    );
    assert_eq!(
        at(&alice, offshore.clone(), after).await,
        SealedFor::Estimated { names: vec!["bob".into(), "carol".into()], changes: 0 }
    );
}
