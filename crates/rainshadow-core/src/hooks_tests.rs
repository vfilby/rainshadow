//! Webhooks (SPEC §8.12) against the in-memory server: a hook made in a channel delivers
//! sealed entries that every member reads, follows the channel through joins and removals
//! (pointer and delegated key), and only those allowed can make or remove one.

use rainshadow_proto::hook::{self, HookBody};
use rainshadow_proto::invite::HookLink;

use super::*;
use crate::transport::HookSubmitOutcome;

impl GroupRef {
    fn channel_id(&self) -> Option<ChannelId> {
        match self {
            GroupRef::Channel(_, id) => Some(*id),
            _ => None,
        }
    }
}

impl Engine {
    /// A commit that lands on the server and is merged here, with none of the follow-ups
    /// (no re-point): what a client that crashed right after `merge_pending_commit` leaves.
    async fn t_commit_no_followups(&mut self, g: &GroupRef) {
        self.sync_group(g).await.unwrap();
        let net = g.net();
        let t = self.transport_for_net(net).unwrap();
        let signer = self.signer(net).unwrap();
        let rec = self.grec(g).unwrap().clone();
        let mut group = self.load_group(&rec.group_id.0).unwrap();
        let params = LeafNodeParameters::builder().with_capabilities(capabilities(&[])).build();
        let b = group.self_update(&self.provider, &signer, params).unwrap();
        let sealed = seal::seal(&rec.cur.seal, &rec.cur.mailbox, &Payload::Mls(to_bytes(b.commit()).unwrap())).unwrap();
        let AppendOutcome::Appended { seq } = t.append_epoch(&rec.cur, sealed).await.unwrap() else {
            panic!("append refused");
        };
        group.merge_pending_commit(&self.provider).unwrap();
        let keys = epoch_secret(&group, &self.provider).unwrap();
        let gr = self.grec_mut(g).unwrap();
        let mut old = gr.cur.clone();
        old.my_seqs.insert(seq);
        gr.prev = Some(old);
        gr.prev_until_ms = now_ms() + PREV_WINDOW_MS;
        gr.cur = MailboxCursor::for_epoch(keys);
        self.dirty = true;
    }
}

/// What `rainshadow-hook send` does: read the pointer, check it against the link's root,
/// seal, submit; on a stale key, once more.
async fn sealer_send(t: &MemTransport, link: &HookLink, text: &str) -> HookSubmitOutcome {
    for _ in 0..2 {
        let view = t.hook_pointer(&link.token, link.hook_id).await.unwrap();
        let (public, _) = view.verify(&link.hook_id, &link.root).expect("pointer verifies against the root in the link");
        let body = HookBody::new("text/plain".into(), vec![], text.as_bytes().to_vec());
        let sealed = hook::seal_hook(&link.hook_id, &public.hook_pk, &body, Some(&link.attest)).unwrap();
        match t.hook_submit(&link.token, link.hook_id, sealed).await.unwrap() {
            HookSubmitOutcome::StaleKey => continue,
            o => return o,
        }
    }
    panic!("the pointer kept moving");
}

/// Lines in `b` on `c` that came from hook `name`.
async fn hook_lines(c: &crate::Client, b: &BufferId, name: &str) -> Vec<String> {
    c.history(b, 500)
        .await
        .unwrap()
        .into_iter()
        .filter(|l| l.kind == LineKind::Privmsg && l.nick == format!("~{name}") && l.from.is_none())
        .map(|l| l.text)
        .collect()
}

#[tokio::test]
async fn a_hook_delivers_to_every_member_and_follows_the_epoch() {
    let n = setup().await;
    let ch = n.alice.create_channel(n.net, "#builds", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    n.bob.join_channel(n.net, "#builds").await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let link = n.alice.hook_add(&ch, "ci").await.unwrap();
    assert!(HookLink::is_hook_link(&link));
    let link = HookLink::parse(&link).unwrap();
    poll_all(&[&n.alice, &n.bob]).await;
    let bch = chan(&n.bob, n.net, "#builds").await;
    assert_eq!(n.bob.hooks(&bch).await.unwrap().len(), 1, "bob learned the hook from the channel");
    assert!(n.bob.hook_link(&bch, "ci").await.is_err(), "only the maker has the link's attestation seed");
    assert_eq!(n.alice.hook_link(&ch, "ci").await.unwrap(), link.to_url());

    assert!(matches!(sealer_send(&n.t, &link, "build 1 passed").await, HookSubmitOutcome::Appended { .. }));
    poll_all(&[&n.alice, &n.bob]).await;
    assert_eq!(hook_lines(&n.alice, &ch, "ci").await, vec!["build 1 passed"]);
    assert_eq!(hook_lines(&n.bob, &bch, "ci").await, vec!["build 1 passed"]);

    // carol joins by external commit: the epoch moves and she has no hooks. The members
    // re-point, and one of them re-announces the hooks to her.
    n.carol.join_channel(n.net, "#builds").await.unwrap();
    for _ in 0..3 {
        poll_all(&[&n.alice, &n.bob, &n.carol]).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let cch = chan(&n.carol, n.net, "#builds").await;
    // The announce is staggered by rank (up to 2 s per rank); wait it out.
    for _ in 0..60 {
        if !n.carol.hooks(&cch).await.unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    }
    assert_eq!(n.carol.hooks(&cch).await.unwrap().len(), 1, "carol was told about the hook");
    assert!(matches!(sealer_send(&n.t, &link, "build 2 passed").await, HookSubmitOutcome::Appended { .. }));
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    for (c, b) in [(&n.alice, &ch), (&n.bob, &bch), (&n.carol, &cch)] {
        let lines = hook_lines(c, b, "ci").await;
        assert!(lines.contains(&"build 2 passed".to_string()), "{lines:?}");
    }
    // The server never held the text, the token, the delegated or attestation seeds.
    let all = n.t.dump_all();
    let has = |needle: &[u8]| all.iter().any(|b| b.windows(needle.len()).any(|w| w == needle));
    assert!(!has(b"build 2 passed"));
    assert!(!has(link.token.as_bytes()));
    assert!(!has(link.attest.as_bytes()));
    // The attestation seed never went to the channel either: bob has only the public key.
    {
        let e = n.bob.inner.engine.lock().await;
        let g = e.t_chan(n.net, "#builds");
        let h = &e.channel(n.net, &g.channel_id().unwrap()).unwrap().hooks[0];
        assert!(h.attest.is_none() && h.root.is_none());
        assert_eq!(h.attest_pk, hook::public_key(&link.attest));
    }
    let d = n.alice.inner.engine.lock().await;
    let ch_rec = d.channel(n.net, &d.t_chan(n.net, "#builds").channel_id().unwrap()).unwrap();
    assert!(!has(ch_rec.hooks[0].delegated.as_bytes()));
    assert!(!has(ch_rec.hooks[0].root.as_ref().unwrap().as_bytes()));
}

/// A member that missed a hook's announcement (its release predated webhooks, so it skipped
/// the `Hook` message) says so when entries arrive, asks the channel, and gets the hook from
/// someone who may make hooks there: later entries show.
#[tokio::test]
async fn a_member_that_missed_a_hook_asks_for_it() {
    let n = setup().await;
    let ch = n.alice.create_channel(n.net, "#builds", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    n.bob.join_channel(n.net, "#builds").await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let link = HookLink::parse(&n.alice.hook_add(&ch, "ci").await.unwrap()).unwrap();
    poll_all(&[&n.alice, &n.bob]).await;
    let bch = chan(&n.bob, n.net, "#builds").await;
    // What an older release leaves: the channel without the hook.
    {
        let mut e = n.bob.inner.engine.lock().await;
        let g = e.t_chan(n.net, "#builds");
        let id = g.channel_id().unwrap();
        e.net_mut(n.net).unwrap().channels.iter_mut().find(|c| cid(c) == id).unwrap().hooks.clear();
    }
    assert!(n.bob.hooks(&bch).await.unwrap().is_empty());

    assert!(matches!(sealer_send(&n.t, &link, "build 1 passed").await, HookSubmitOutcome::Appended { .. }));
    poll_all(&[&n.bob]).await;
    let said: Vec<String> = n.bob.history(&bch, 50).await.unwrap().into_iter().filter(|l| l.kind == LineKind::Notice).map(|l| l.text).collect();
    assert!(said.iter().any(|t| t.starts_with("entries from a webhook this device doesn't know")), "{said:?}");
    for _ in 0..4 {
        poll_all(&[&n.alice, &n.bob]).await;
    }
    assert_eq!(n.bob.hooks(&bch).await.unwrap().len(), 1, "alice re-announced the hook");
    assert!(n.bob.inner.engine.lock().await.hook_unknown.is_empty());

    assert!(matches!(sealer_send(&n.t, &link, "build 2 passed").await, HookSubmitOutcome::Appended { .. }));
    poll_all(&[&n.alice, &n.bob]).await;
    assert_eq!(hook_lines(&n.bob, &bch, "ci").await, vec!["build 2 passed"]);
}

/// History a device gets from my other one (SPEC §8.10) includes webhook entries: in a
/// channel only a hook posts to, that's all there is to see.
#[tokio::test]
async fn hook_entries_come_with_history_from_my_other_device() {
    use super::devices_tests::{link_device, settle};
    let n = setup().await;
    let ch = n.alice.create_channel(n.net, "#builds", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let link = HookLink::parse(&n.alice.hook_add(&ch, "ci").await.unwrap()).unwrap();
    poll_all(&[&n.alice]).await;
    assert!(matches!(sealer_send(&n.t, &link, "build 1 passed").await, HookSubmitOutcome::Appended { .. }));
    poll_all(&[&n.alice]).await;
    assert_eq!(hook_lines(&n.alice, &ch, "ci").await, vec!["build 1 passed"]);

    let phone = n.dave().await;
    link_device(&n, &n.alice, &phone).await;
    settle(&[&n.alice, &phone, &n.bob, &n.carol]).await;
    assert_eq!(hook_lines(&phone, &ch, "ci").await, vec!["build 1 passed"]);
}

#[tokio::test]
async fn a_removal_rotates_the_delegated_key_and_locks_the_ex_member_out() {
    let n = setup().await;
    let ch = n.alice.create_channel(n.net, "#builds", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    n.bob.join_channel(n.net, "#builds").await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let link = HookLink::parse(&n.alice.hook_add(&ch, "ci").await.unwrap()).unwrap();
    poll_all(&[&n.alice, &n.bob]).await;
    let bch = chan(&n.bob, n.net, "#builds").await;
    assert_eq!(n.bob.hooks(&bch).await.unwrap()[0].rotations, 0);
    // bob keeps what he knows and leaves; alice commits his removal.
    let (bob_delegated, bob_epoch) = {
        let e = n.bob.inner.engine.lock().await;
        let g = e.t_chan(n.net, "#builds");
        let h = e.channel(n.net, &g.channel_id().unwrap()).unwrap().hooks[0].clone();
        (h.delegated.clone(), e.grec(&g).unwrap().cur.epoch.clone().unwrap())
    };
    n.bob.part(&bch, None).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let hooks = n.alice.hooks(&ch).await.unwrap();
    assert_eq!(hooks[0].rotations, 1, "alice's commit rotated the key");
    // A sealer with the link still delivers: the chain grew from the root in the link.
    assert!(matches!(sealer_send(&n.t, &link, "after bob left").await, HookSubmitOutcome::Appended { .. }));
    poll_all(&[&n.alice, &n.bob]).await;
    assert_eq!(hook_lines(&n.alice, &ch, "ci").await, vec!["after bob left"]);
    // bob can't read it: his epoch key is old, and the server's pointer moved past it.
    let view = n.t.hook_pointer(&link.token, link.hook_id).await.unwrap();
    let (public, chain) = view.verify(&link.hook_id, &link.root).unwrap();
    assert_eq!(chain.certs.len(), 2);
    assert_ne!(public.hook_pk, hook::epoch_hook_keypair(bob_epoch.as_bytes()).public_key());
    // Nor can he re-point it with the key he kept: it isn't the chain's newest.
    assert_ne!(chain.current_key(), Some(hook::public_key(&bob_delegated)));
    // An entry sealed to bob's old epoch key is refused.
    let body = HookBody::new(String::new(), vec![], b"stale".to_vec());
    let stale = hook::seal_hook(&link.hook_id, &hook::epoch_hook_keypair(bob_epoch.as_bytes()).public_key(), &body, None).unwrap();
    assert_eq!(n.t.hook_submit(&link.token, link.hook_id, stale).await.unwrap(), HookSubmitOutcome::StaleKey);
}

#[tokio::test]
async fn only_the_channels_managers_make_hooks_in_listed_channels() {
    let n = setup().await;
    let ch = n.alice.create_channel(n.net, "#builds", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    n.carol.join_channel(n.net, "#builds").await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let cch = chan(&n.carol, n.net, "#builds").await;
    let e = n.carol.hook_add(&cch, "mine").await.unwrap_err();
    assert!(matches!(e, ClientError::NotPermitted(_)), "{e}");
    // Names are checked, and so is where.
    assert!(n.alice.hook_add(&ch, "no spaces").await.is_err());
    assert!(n.alice.hook_add(&BufferId::Network(n.net), "x").await.is_err());
    // In a secret channel any member may.
    let sch = n.alice.create_channel(n.net, "#private", true).await.unwrap();
    n.alice.invite(&sch, "carolnick").await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let csch = n
        .carol
        .list_channels(n.net)
        .await
        .unwrap()
        .into_iter()
        .find(|c| c.name == "#private" && c.closed)
        .and_then(|c| c.buffer)
        .expect("carol is in #private");
    let link = n.carol.hook_add(&csch, "alerts").await.unwrap();
    poll_all(&[&n.alice, &n.carol]).await;
    let seen = &n.alice.hooks(&sch).await.unwrap()[0];
    assert_eq!(seen.created_by, "carolnick");
    assert!(seen.link.is_none(), "alice didn't make it: no link");
    // alice (the channel's creator) may remove it; afterwards the link is dead everywhere.
    n.alice.hook_remove(&sch, "alerts").await.unwrap();
    poll_all(&[&n.alice, &n.carol]).await;
    assert!(n.carol.hooks(&csch).await.unwrap().is_empty());
    let link = HookLink::parse(&link).unwrap();
    assert!(matches!(n.t.hook_pointer(&link.token, link.hook_id).await, Err(TransportError::Unauthorized)));
    // A hook announcement forged by someone who may not make one is ignored by the others.
    {
        let mut e = n.carol.inner.engine.lock().await;
        let g = e.t_chan(n.net, "#builds");
        let me = e.my_member(n.net).unwrap();
        let root = Secret32::random();
        let d = Secret32::random();
        let chain = hook::HookChain::new(&root, &d);
        e.send_app(
            &g,
            AppBody::Hook(hook::HookAnnounce {
                hook_id: chain.hook_id(),
                name: "forged".into(),
                created_by: me,
                chain,
                delegated: d,
                created_epoch: 0,
                token: Secret32::random(),
                attest_pk: [1; 32],
                wake_pk: [0; 32],
            }),
        )
        .await
        .unwrap();
    }
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    assert!(n.alice.hooks(&ch).await.unwrap().is_empty(), "carol can't add hooks to alice's listed channel");
}

/// bob keeps the delegated key after leaving and, in the window before alice's rotation
/// lands, points the hook at a mailbox of his own as far forward as the server allows.
/// alice's client sees a pointer ahead of the channel and takes the hook back with the root.
#[tokio::test]
async fn the_maker_takes_back_a_hook_an_ex_member_moved() {
    let n = setup().await;
    let ch = n.alice.create_channel(n.net, "#builds", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    n.bob.join_channel(n.net, "#builds").await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let link = HookLink::parse(&n.alice.hook_add(&ch, "ci").await.unwrap()).unwrap();
    poll_all(&[&n.alice, &n.bob]).await;
    // bob's theft: a pointer at a group of his own, signed with the delegated key he has.
    let (stolen_chain, stolen_key) = {
        let mut e = n.bob.inner.engine.lock().await;
        let g = e.t_chan(n.net, "#builds");
        let h = e.channel(n.net, &g.channel_id().unwrap()).unwrap().hooks[0].clone();
        let ek = rainshadow_proto::epoch::EpochKeys::derive(&[0x42; 32]);
        let p = rainshadow_proto::hook::HookPointer {
            hook_id: h.id,
            counter: rainshadow_proto::hook::MAX_COUNTER_JUMP,
            hook_pk: hook::epoch_hook_keypair(&[0x42; 32]).public_key(),
            member_pk: ek.member_pub(),
            join_pk: ek.join_pub(),
            signed_ms: now_ms(),
        };
        let req = rainshadow_proto::hook::PointerRequest::sign(&p, &ek.member, &h.chain, &h.delegated);
        let t = e.transport_for_net(n.net).unwrap();
        assert_eq!(t.hook_repoint(req).await.unwrap(), crate::transport::HookRepointOutcome::Ok, "the server can't tell");
        (h.chain.clone(), h.delegated.clone())
    };
    // bob leaves. alice's client commits his removal, rotates the key and re-points; the
    // server says "stale", the pointer it holds is ahead of the channel, so she takes the
    // hook back with the root.
    let bch = chan(&n.bob, n.net, "#builds").await;
    n.bob.part(&bch, None).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let view = n.t.hook_pointer(&link.token, link.hook_id).await.unwrap();
    let (public, chain) = view.verify(&link.hook_id, &link.root).unwrap();
    assert_eq!(public.counter, 1, "pointed back at the channel's epoch (one commit: the removal)");
    assert!(chain.last_by_root(), "the root retired the stolen key with a link of its own");
    assert!(matches!(sealer_send(&n.t, &link, "home again").await, HookSubmitOutcome::Appended { .. }));
    poll_all(&[&n.alice]).await;
    assert_eq!(hook_lines(&n.alice, &ch, "ci").await, vec!["home again"]);
    let warned = n.alice.history(&ch, 100).await.unwrap().into_iter().any(|l| l.text.contains("taking it back"));
    assert!(warned);
    // bob's stolen key signs a fork now.
    {
        let mut e = n.bob.inner.engine.lock().await;
        let ek = rainshadow_proto::epoch::EpochKeys::derive(&[0x43; 32]);
        let p = rainshadow_proto::hook::HookPointer {
            hook_id: link.hook_id,
            counter: 2,
            hook_pk: hook::epoch_hook_keypair(&[0x43; 32]).public_key(),
            member_pk: ek.member_pub(),
            join_pk: ek.join_pub(),
            signed_ms: now_ms(),
        };
        let req = rainshadow_proto::hook::PointerRequest::sign(&p, &ek.member, &stolen_chain, &stolen_key);
        let t = e.transport_for_net(n.net).unwrap();
        assert_eq!(t.hook_repoint(req).await.unwrap(), crate::transport::HookRepointOutcome::Fork);
    }
}

#[tokio::test]
async fn a_stale_pointer_is_fixed_by_whoever_notices() {
    let n = setup().await;
    let ch = n.alice.create_channel(n.net, "#builds", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    n.bob.join_channel(n.net, "#builds").await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let link = HookLink::parse(&n.alice.hook_add(&ch, "ci").await.unwrap()).unwrap();
    poll_all(&[&n.alice, &n.bob]).await;
    // alice commits (a leaf refresh) but "crashes" before re-pointing: her hooks_after_commit
    // is skipped by committing through the raw group, as a crashed client would leave it.
    {
        let mut e = n.alice.inner.engine.lock().await;
        let g = e.t_chan(n.net, "#builds");
        e.t_commit_no_followups(&g).await;
    }
    let before = n.t.hook_pointer(&link.token, link.hook_id).await.unwrap();
    let (p0, _) = before.verify(&link.hook_id, &link.root).unwrap();
    assert_eq!(p0.counter, 0, "the server still points at the epoch before alice's commit");
    // bob syncs, sees the channel moved past what he pointed, asks the server, and re-points.
    poll_all(&[&n.bob]).await;
    let after = n.t.hook_pointer(&link.token, link.hook_id).await.unwrap();
    let (p1, _) = after.verify(&link.hook_id, &link.root).unwrap();
    assert_eq!(p1.counter, 1, "bob moved the pointer");
    assert!(matches!(sealer_send(&n.t, &link, "fixed").await, HookSubmitOutcome::Appended { .. }));
    poll_all(&[&n.alice, &n.bob]).await;
    let bch = chan(&n.bob, n.net, "#builds").await;
    assert_eq!(hook_lines(&n.bob, &bch, "ci").await, vec!["fixed"]);
    assert_eq!(hook_lines(&n.alice, &ch, "ci").await, vec!["fixed"]);
}

/// bob (no manager) commits carol's `/part`: his client retires the delegated key like
/// everyone else's (derived from the new epoch), re-points, and alice's next re-point is
/// no fork. Then alice commits another removal right after: the chain still agrees.
#[tokio::test]
async fn any_committer_rotates_and_members_agree() {
    let n = setup().await;
    let ch = n.alice.create_channel(n.net, "#builds", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    n.bob.join_channel(n.net, "#builds").await.unwrap();
    n.carol.join_channel(n.net, "#builds").await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let link = HookLink::parse(&n.alice.hook_add(&ch, "ci").await.unwrap()).unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let cch = chan(&n.carol, n.net, "#builds").await;
    n.carol.part(&cch, None).await.unwrap();
    // bob polls first and commits the pending self-remove.
    poll_all(&[&n.bob]).await;
    poll_all(&[&n.alice, &n.bob]).await;
    let bch = chan(&n.bob, n.net, "#builds").await;
    let (a, b) = (n.alice.hooks(&ch).await.unwrap()[0].clone(), n.bob.hooks(&bch).await.unwrap()[0].clone());
    assert_eq!((a.rotations, b.rotations), (1, 1), "both retired the key once");
    {
        let ea = n.alice.inner.engine.lock().await;
        let eb = n.bob.inner.engine.lock().await;
        let ha = &ea.channel(n.net, &ea.t_chan(n.net, "#builds").channel_id().unwrap()).unwrap().hooks[0];
        let hb = &eb.channel(n.net, &eb.t_chan(n.net, "#builds").channel_id().unwrap()).unwrap().hooks[0];
        assert_eq!(ha.chain, hb.chain, "the same link, derived by each");
        assert_eq!(ha.delegated, hb.delegated);
    }
    // alice now commits a removal of her own (a leaf refresh won't do; add and remove dave).
    let dave = n.dave().await;
    let inv = n.alice.create_invite(n.net).await.unwrap();
    dave.join_network(&inv, "davenick").await.unwrap();
    poll_all(&[&n.alice, &dave, &n.bob]).await;
    dave.join_channel(n.net, "#builds").await.unwrap();
    poll_all(&[&n.alice, &dave, &n.bob]).await;
    let dch = chan(&dave, n.net, "#builds").await;
    dave.part(&dch, None).await.unwrap();
    poll_all(&[&n.alice]).await;
    poll_all(&[&n.alice, &n.bob, &dave]).await;
    assert_eq!(n.alice.hooks(&ch).await.unwrap()[0].rotations, 2);
    assert_eq!(n.bob.hooks(&bch).await.unwrap()[0].rotations, 2);
    // The sealer still delivers, and both read it.
    assert!(matches!(sealer_send(&n.t, &link, "two rotations later").await, HookSubmitOutcome::Appended { .. }));
    poll_all(&[&n.alice, &n.bob]).await;
    assert_eq!(hook_lines(&n.alice, &ch, "ci").await, vec!["two rotations later"]);
    assert_eq!(hook_lines(&n.bob, &bch, "ci").await, vec!["two rotations later"]);
}

/// bob wants notifications for everything: his cap in #builds gives the hook a slot, and a
/// member registers it, so the server can wake him for hook entries (SPEC §8.9, §8.12).
#[tokio::test]
async fn hook_entries_can_wake_members_who_asked() {
    use crate::push::PushSettings;
    use rainshadow_proto::wake::{ApnsEnv, KeyPair, PreviewTier, WakeLevel, open_cap};
    let n = setup().await;
    let relay = KeyPair::generate();
    n.bob
        .set_push(Some(PushSettings {
            relay_url: "https://relay.test".into(),
            relay_key_id: 3,
            relay_public_key: relay.public_key(),
            address: rainshadow_proto::wake::PushAddress::apns(vec![0x5a; 32], ApnsEnv::Sandbox),
            tier: PreviewTier::Activity,
            level: WakeLevel::All,
        }))
        .await
        .unwrap();
    let ch = n.alice.create_channel(n.net, "#builds", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    n.bob.join_channel(n.net, "#builds").await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let link = HookLink::parse(&n.alice.hook_add(&ch, "ci").await.unwrap()).unwrap();
    // bob learns the hook, republishes his cap with a slot for it; someone registers it.
    poll_all(&[&n.alice, &n.bob]).await;
    poll_all(&[&n.alice, &n.bob]).await;
    let wakes = n.t.hook_wakes(&link.hook_id);
    assert_eq!(wakes.len(), 1, "one device asked for everything");
    let inner = open_cap(&relay, &wakes[0].cap.0).expect("bob's cap, sealed to the relay");
    assert_eq!(inner.address.key(), &[0x5a; 32]);
    assert_eq!(wakes[0].token.0, inner.sender_token(wakes[0].sender).to_vec(), "the hook's slot token, unmasked");
    // alice has no push settings: nothing registered for her. bob quieting the channel
    // retracts his cap there, and the registration goes with it.
    n.bob.set_notify(&chan(&n.bob, n.net, "#builds").await, crate::NotifyLevel::Quiet).await.unwrap();
    poll_all(&[&n.alice, &n.bob]).await;
    poll_all(&[&n.alice, &n.bob]).await;
    assert!(n.t.hook_wakes(&link.hook_id).is_empty(), "{:?}", n.t.hook_wakes(&link.hook_id).len());
}

/// alice has a desktop and a phone, both asking for everything in #builds. The hook's wake
/// registration is one set, so each of her devices must list both: one that listed only
/// itself dropped the other whenever it registered last.
#[tokio::test]
async fn hook_entries_wake_every_device_of_mine_that_asked() {
    use super::devices_tests::{link_device, settle};
    use crate::push::PushSettings;
    use rainshadow_proto::wake::{ApnsEnv, KeyPair, PreviewTier, WakeLevel, open_cap};
    let n = setup().await;
    let relay = KeyPair::generate();
    let push = |token: u8| PushSettings {
        relay_url: "https://relay.test".into(),
        relay_key_id: 3,
        relay_public_key: relay.public_key(),
        address: rainshadow_proto::wake::PushAddress::apns(vec![token; 32], ApnsEnv::Sandbox),
        tier: PreviewTier::Activity,
        level: WakeLevel::All,
    };
    let ch = n.alice.create_channel(n.net, "#builds", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let link = HookLink::parse(&n.alice.hook_add(&ch, "ci").await.unwrap()).unwrap();
    let phone = n.dave().await;
    link_device(&n, &n.alice, &phone).await;
    settle(&[&n.alice, &phone, &n.bob, &n.carol]).await;
    n.alice.set_push(Some(push(0x11))).await.unwrap();
    phone.set_push(Some(push(0x22))).await.unwrap();
    settle(&[&n.alice, &phone]).await;
    let mut tokens: Vec<Vec<u8>> = n
        .t
        .hook_wakes(&link.hook_id)
        .iter()
        .map(|w| open_cap(&relay, &w.cap.0).expect("a cap sealed to the relay").address.key().to_vec())
        .collect();
    tokens.sort();
    assert_eq!(tokens, vec![vec![0x11; 32], vec![0x22; 32]], "both of alice's devices are woken");
}
