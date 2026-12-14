//! Signed epoch mailboxes (SPEC §4, §6.2; issues #11, #13, #10): who can write to an
//! epoch mailbox, external joins next to junk, and state saved by releases before them.

use super::*;
use crate::transport::WriteAuth;
use rainshadow_proto::ids::SealKey;

/// What an open channel's join slot gives every network member: the join key's writer and
/// the epoch's seal key.
async fn from_join_slot(e: &mut Engine, net: NetworkId, name: &str) -> (EpochWriter, SealKey) {
    let gid = e
        .net(net)
        .unwrap()
        .directory
        .iter()
        .find(|c| c.name == name)
        .unwrap()
        .group_id
        .clone();
    let k = e.t_join_keys(net, &gid);
    let t = e.transport_for_net(net).unwrap();
    let sealed = t.get_slot(&k.mailbox).await.unwrap().unwrap();
    let Payload::EpochJoinInfo {
        member_key,
        join_key,
        epoch_seal,
        ..
    } = seal::open(&k.seal, &k.mailbox, &sealed).unwrap()
    else {
        panic!("join slot holds no EpochJoinInfo")
    };
    (EpochWriter::joiner(member_key, join_key), epoch_seal)
}

/// Entries in a group's current epoch mailbox.
async fn entry_count(e: &mut Engine, g: &GroupRef) -> usize {
    let rec = e.grec(g).unwrap().clone();
    let t = e.transport_for_net(g.net()).unwrap();
    t.fetch(&rec.cur.mailbox, 0, 500).await.unwrap().entries.len()
}

/// #11: whoever holds the network key and an epoch mailbox's ID, but not the epoch's
/// keys, can't post there: not a TLS-terminating proxy that saw a member's write (the
/// inner ID, the bearer key and the signed request), not an ex-member or a squatted key.
/// Unsigned junk and forged signatures are refused, and a replay of the member's request
/// stores nothing. The group goes on.
#[tokio::test]
async fn junk_commits_without_the_epoch_key_are_refused() {
    let n = setup().await;
    let ch = n.bob.create_channel(n.net, "#general", false).await.unwrap();
    n.bob.send(&ch, "first", None).await.unwrap();
    {
        let mut e = n.bob.inner.engine.lock().await;
        let g = e.t_chan(n.net, "#general");
        let rec = e.grec(&g).unwrap().clone();
        let t = e.transport_for_net(n.net).unwrap();
        let before = entry_count(&mut e, &g).await;
        let mb = rec.cur.mailbox;
        let junk = seal::seal(&rec.cur.seal, &mb, &Payload::Mls(vec![1, 2, 3])).unwrap();

        // Unsigned.
        assert!(matches!(t.append(&mb, junk.clone()).await, Err(TransportError::Unauthorized)));
        // Signed by a key of another epoch, naming this mailbox's keys.
        let mine = rec.cur.writer().unwrap();
        let other = MailboxCursor::for_epoch(Secret32::random()).writer().unwrap();
        let forged = EpochWriter {
            member_pub: mine.member_pub,
            join_pub: mine.join_pub,
            ..other
        };
        let r = t.append_signed(&forged, junk.clone()).await;
        assert!(matches!(r, Err(TransportError::Server { status: 403, .. })), "{r:?}");
        // The proxy's replay: bob's exact request for his message.
        let page = t.fetch(&mb, 0, 10).await.unwrap();
        let seen = page.entries.last().unwrap().clone();
        let auth = WriteAuth::Network {
            net: e.net(n.net).unwrap().server_net.unwrap(),
            key: e.net(n.net).unwrap().write_key.clone().unwrap(),
        };
        let r = t.t.append(&auth, &mb, seen.sealed.clone(), Some(mine.sign(&seen.sealed))).await;
        assert_eq!(r.unwrap(), AppendOutcome::Appended { seq: seen.seq });
        assert_eq!(entry_count(&mut e, &g).await, before, "nothing was stored");
    }
    n.alice.join_channel(n.net, "#general").await.expect("the group goes on");
    poll_all(&[&n.alice, &n.bob]).await;
    n.bob.send(&ch, "after", None).await.unwrap();
    poll_all(&[&n.alice, &n.bob]).await;
    let ach = chan(&n.alice, n.net, "#general").await;
    let h = n.alice.history(&ach, 50).await.unwrap();
    assert!(h.iter().any(|l| l.text == "after"), "{h:?}");
}

/// #11: every network member can read an open channel's join key, so carol (not in the
/// channel) can fill the epoch's external-commit cap with junk. That blocks external
/// joins for this epoch only: members' commits aren't capped, and the next one moves the
/// channel to a fresh mailbox and a fresh cap.
#[tokio::test]
async fn member_commits_survive_a_full_join_cap() {
    let n = setup().await;
    let ch = n.bob.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    {
        let mut e = n.carol.inner.engine.lock().await;
        let (w, seal_key) = from_join_slot(&mut e, n.net, "#general").await;
        let t = e.transport_for_net(n.net).unwrap();
        let mb = w.mailbox();
        for i in 0..rainshadow_proto::api::MAX_JOINS_PER_MAILBOX {
            let junk = seal::seal(&seal_key, &mb, &Payload::Mls(vec![i as u8; 8])).unwrap();
            assert!(matches!(t.append_signed(&w, junk).await, Ok(AppendOutcome::Appended { .. })));
        }
        let junk = seal::seal(&seal_key, &mb, &Payload::Mls(vec![0xff; 8])).unwrap();
        assert!(matches!(t.append_signed(&w, junk).await, Ok(AppendOutcome::CommitConflict { .. })));
    }
    n.bob.invite(&ch, "alicenick").await.expect("a member's commit isn't capped");
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let names: Vec<String> = n.bob.names(&ch).await.unwrap().into_iter().map(|m| m.nick).collect();
    assert!(names.contains(&"alicenick".to_string()), "{names:?}");
    // The new epoch has a new mailbox and an empty cap: carol joins on her own.
    let cch = n.carol.join_channel(n.net, "#general").await.expect("external join, next epoch");
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    n.carol.send(&cch, "in", None).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    assert!(n.bob.history(&ch, 50).await.unwrap().iter().any(|l| l.text == "in"));
}

/// #11, #13: outsiders can't put anything ahead of a joiner's external commit, and what a
/// join-key holder can put there that isn't a commit for this group and epoch doesn't make
/// the joiner back off. So the joiner's leaf is never a ghost: members merge it, and the
/// joiner is in the epoch they are in.
#[tokio::test]
async fn external_join_survives_outsider_junk() {
    let n = setup().await;
    let ch = n.bob.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    {
        let mut e = n.carol.inner.engine.lock().await;
        let (w, seal_key) = from_join_slot(&mut e, n.net, "#general").await;
        let t = e.transport_for_net(n.net).unwrap();
        let mb = w.mailbox();
        // An outsider's junk commit: no epoch key, so refused.
        let junk = seal::seal(&seal_key, &mb, &Payload::Mls(vec![7; 64])).unwrap();
        assert!(t.append(&mb, junk.clone()).await.is_err());
        let own = MailboxCursor::for_epoch(Secret32::random()).writer().unwrap();
        let claims = EpochWriter {
            member_pub: w.member_pub,
            join_pub: w.join_pub,
            ..own
        };
        assert!(t.append_signed(&claims, junk.clone()).await.is_err());
        // A join-key holder's junk that is no commit for this group: not sealed, not MLS,
        // and a commit of another group.
        t.append_signed(&w, b"not even sealed".to_vec()).await.unwrap();
        t.append_signed(&w, junk).await.unwrap();
        let signer = e.signer(n.net).unwrap();
        let mut other = e.t_group(&signer, e.cred(n.net).unwrap(), None, CS, None);
        let b = other
            .self_update(&e.provider, &signer, LeafNodeParameters::builder().build())
            .unwrap();
        let p = Payload::Mls(to_bytes(b.commit()).unwrap());
        t.append_signed(&w, seal::seal(&seal_key, &mb, &p).unwrap()).await.unwrap();
    }
    let ach = n.alice.join_channel(n.net, "#general").await.expect("join despite the junk");
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    // Members merged alice's join, once; she is in their epoch, both ways.
    let alice_id = n.alice.networks().await[0].my_member;
    {
        let e = n.bob.inner.engine.lock().await;
        let g = e.t_chan(n.net, "#general");
        assert_eq!(e.t_member_count_with(&g, &alice_id), 1);
    }
    n.bob.send(&ch, "welcome", None).await.unwrap();
    n.alice.send(&ach, "thanks", None).await.unwrap();
    poll_all(&[&n.alice, &n.bob]).await;
    assert!(n.alice.history(&ach, 50).await.unwrap().iter().any(|l| l.text == "welcome"));
    assert!(n.bob.history(&ch, 50).await.unwrap().iter().any(|l| l.text == "thanks"));
}

/// carol, a network member outside #general, fills its current epoch's external-commit cap
/// with junk.
async fn fill_join_cap(n: &Net) {
    let mut e = n.carol.inner.engine.lock().await;
    let (w, seal_key) = from_join_slot(&mut e, n.net, "#general").await;
    let t = e.transport_for_net(n.net).unwrap();
    let mb = w.mailbox();
    for i in 0..rainshadow_proto::api::MAX_JOINS_PER_MAILBOX {
        let junk = seal::seal(&seal_key, &mb, &Payload::Mls(vec![i as u8; 8])).unwrap();
        assert!(matches!(t.append_signed(&w, junk).await, Ok(AppendOutcome::Appended { .. })));
    }
}

async fn epoch_of(c: &crate::Client, net: NetworkId, name: &str) -> u64 {
    let e = c.inner.engine.lock().await;
    e.load_gref(&e.t_chan(net, name)).unwrap().epoch().as_u64()
}

/// #11: once members have rejected a full cap's worth of entries in an open channel's
/// epoch, one of them moves the channel to a fresh epoch after a delay, and the join info
/// it republishes takes joins again. Before that, a joiner is told to wait or ask for an
/// invite.
#[tokio::test]
async fn a_full_join_cap_heals_with_a_member_commit() {
    let n = setup().await;
    n.bob.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    fill_join_cap(&n).await;
    let err = n.alice.join_channel(n.net, "#general").await.unwrap_err().to_string();
    assert!(err.contains("isn't taking joins") && err.contains("/invite"), "{err}");

    n.bob.poll_once().await.unwrap();
    let before = epoch_of(&n.bob, n.net, "#general").await;
    {
        let e = n.bob.inner.engine.lock().await;
        let f = &e.net(n.net).unwrap().join_floods;
        assert!(f.len() == 1 && f[0].full_ms != 0, "bob saw the cap fill: {f:?}");
    }
    n.bob.poll_once().await.unwrap();
    assert_eq!(epoch_of(&n.bob, n.net, "#general").await, before, "not before the delay");

    n.bob.inner.engine.lock().await.t_age_floods(n.net, joinheal::HEAL_BASE_MS);
    n.bob.poll_once().await.unwrap();
    assert_eq!(epoch_of(&n.bob, n.net, "#general").await, before + 1, "healed");
    let ach = n.alice.join_channel(n.net, "#general").await.expect("the fresh epoch takes joins");
    poll_all(&[&n.alice, &n.bob]).await;
    n.alice.send(&ach, "in", None).await.unwrap();
    poll_all(&[&n.alice, &n.bob]).await;
    let bch = chan(&n.bob, n.net, "#general").await;
    assert!(n.bob.history(&bch, 50).await.unwrap().iter().any(|l| l.text == "in"));
}

/// #11: a member who fills every new epoch's cap gets one commit per delay, and the delay
/// doubles with each flooded epoch in a row, up to an hour. Of the channel's members only
/// the first in line commits. An epoch that ends without a full cap resets the delay.
#[tokio::test]
async fn junk_join_floods_cannot_force_endless_commits() {
    assert_eq!(joinheal::heal_delay(1, 0), 2 * joinheal::heal_delay(0, 0));
    assert_eq!(joinheal::heal_delay(1000, 0), joinheal::HEAL_MAX_MS);
    assert_eq!(joinheal::heal_delay(0, 1), joinheal::HEAL_BASE_MS + joinheal::HEAL_STAGGER_MS);

    let n = setup().await;
    n.bob.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    n.alice.join_channel(n.net, "#general").await.unwrap();
    poll_all(&[&n.alice, &n.bob]).await;
    let members = [&n.alice, &n.bob];
    for streak in 0..4 {
        fill_join_cap(&n).await;
        poll_all(&members).await;
        let at = epoch_of(&n.bob, n.net, "#general").await;
        for c in members {
            let e = c.inner.engine.lock().await;
            let f = &e.net(n.net).unwrap().join_floods[0];
            assert!(f.full_ms != 0 && f.streak == streak, "{f:?}");
        }
        let delay = joinheal::heal_delay(streak, 0);
        for c in members {
            c.inner.engine.lock().await.t_age_floods(n.net, delay - 1000);
        }
        poll_all(&members).await;
        assert_eq!(epoch_of(&n.bob, n.net, "#general").await, at, "round {streak}: too early");
        for c in members {
            c.inner.engine.lock().await.t_age_floods(n.net, 1000);
        }
        poll_all(&members).await;
        for c in members {
            assert_eq!(epoch_of(c, n.net, "#general").await, at + 1, "round {streak}: one commit");
        }
    }
    // The last heal's epoch ends without a flood: the next full cap starts from the base.
    {
        let mut e = n.bob.inner.engine.lock().await;
        let g = e.t_chan(n.net, "#general");
        e.refresh_leaf(&g).await.unwrap();
    }
    fill_join_cap(&n).await;
    poll_all(&members).await;
    let e = n.alice.inner.engine.lock().await;
    let f = &e.net(n.net).unwrap().join_floods[0];
    assert!(f.full_ms != 0 && f.streak == 0, "{f:?}");
}

impl Engine {
    /// Make every full cap this client noted on `net` look `ms` older.
    fn t_age_floods(&mut self, net: NetworkId, ms: u64) {
        for f in &mut self.net_mut(net).unwrap().join_floods {
            if f.full_ms != 0 {
                f.full_ms = f.full_ms.saturating_sub(ms);
            }
        }
    }

    /// Make this client's state look like a release before signed epoch mailboxes saved
    /// it: every group's current mailbox under its old ID, without signing keys.
    fn t_to_legacy(&mut self) {
        for i in 0..self.state.networks.len() {
            let gids: Vec<Vec<u8>> = {
                let n = &self.state.networks[i];
                std::iter::once(&n.group)
                    .chain(n.devices.iter())
                    .chain(n.channels.iter().map(|c| &c.group))
                    .chain(n.queries.iter().map(|q| &q.group))
                    .map(|r| r.group_id.0.clone())
                    .collect()
            };
            for gid in gids {
                let e = epoch_secret(&self.load_group(&gid).unwrap(), &self.provider).unwrap();
                let n = &mut self.state.networks[i];
                let rec = std::iter::once(&mut n.group)
                    .chain(n.devices.iter_mut())
                    .chain(n.channels.iter_mut().map(|c| &mut c.group))
                    .chain(n.queries.iter_mut().map(|q| &mut q.group))
                    .find(|r| r.group_id.0 == gid)
                    .unwrap();
                rec.cur = MailboxCursor::new(kdf::legacy_epoch_keys(e.as_bytes()));
                rec.legacy = None;
            }
        }
        self.dirty = true;
    }
}

/// Existing data must keep working (SPEC §6.7): bob's data dir was saved by the release
/// before signed epoch mailboxes, and alice, still on it, posted a message and a commit to
/// the channel's old-style mailbox before the server was updated. Bob's data dir loads,
/// he reads both from the legacy mailbox, follows the commit, and the two talk in the new
/// mailboxes. The channel's join slot gets join info in the new format.
#[tokio::test]
async fn state_from_before_signed_epochs_keeps_working() {
    let Net {
        t,
        dirs,
        alice,
        bob,
        carol,
        net,
    } = setup().await;
    let ch = alice.create_channel(net, "#general", false).await.unwrap();
    poll_all(&[&alice, &bob, &carol]).await;
    bob.join_channel(net, "#general").await.unwrap();
    poll_all(&[&alice, &bob]).await;
    {
        let mut e = bob.inner.engine.lock().await;
        e.t_to_legacy();
        e.save().unwrap();
    }
    drop(bob);
    {
        // alice as the older client: a message and a self-update commit, unsigned, to the
        // old mailbox; then the old-format join info.
        let mut e = alice.inner.engine.lock().await;
        e.t_to_legacy();
        let g = e.t_chan(net, "#general");
        let rec = e.grec(&g).unwrap().clone();
        let mut grp = e.load_group(&rec.group_id.0).unwrap();
        let signer = e.signer(net).unwrap();
        let link = e.transport_for_net(net).unwrap();
        let body = AppMessage::new(AppBody::Privmsg {
            text: "from the old release".into(),
            reply_to: None,
        })
        .encode();
        let msg = grp.create_message(&e.provider, &signer, &body).unwrap();
        let p = Payload::Mls(to_bytes(&msg).unwrap());
        link.append(&rec.cur.mailbox, seal::seal(&rec.cur.seal, &rec.cur.mailbox, &p).unwrap())
            .await
            .unwrap();
        let bundle = grp
            .self_update(&e.provider, &signer, LeafNodeParameters::builder().build())
            .unwrap();
        let p = Payload::Mls(to_bytes(bundle.commit()).unwrap());
        link.append(&rec.cur.mailbox, seal::seal(&rec.cur.seal, &rec.cur.mailbox, &p).unwrap())
            .await
            .unwrap();
        grp.merge_pending_commit(&e.provider).unwrap();
        let next = epoch_secret(&grp, &e.provider).unwrap();
        e.grec_mut(&g).unwrap().cur = MailboxCursor::new(kdf::legacy_epoch_keys(next.as_bytes()));
        let gi = grp.export_group_info(e.provider.crypto(), &signer, true).unwrap();
        let old = kdf::legacy_epoch_keys(next.as_bytes());
        let p = Payload::JoinInfo {
            group_info: to_bytes(&gi).unwrap(),
            epoch: grp.epoch().as_u64(),
            epoch_mailbox: old.mailbox,
            epoch_seal: old.seal,
        };
        let k = e.t_join_keys(net, &rec.group_id.0);
        link.put_slot(&k.mailbox, seal::seal(&k.seal, &k.mailbox, &p).unwrap())
            .await
            .unwrap();
        // Both upgrade: alice restarts in place, bob from his data dir.
        e.adopt_signed_epochs();
        assert!(e.grec(&g).unwrap().legacy.is_some());
        assert!(e.grec(&g).unwrap().cur.epoch.is_some());
    }
    let bob = client(&t, dirs[1].path()).await;
    poll_all(&[&alice, &bob]).await;
    let bch = chan(&bob, net, "#general").await;
    let h = bob.history(&bch, 50).await.unwrap();
    assert!(h.iter().any(|l| l.text == "from the old release"), "{h:?}");
    {
        let e = bob.inner.engine.lock().await;
        let g = e.t_chan(net, "#general");
        let rec = e.grec(&g).unwrap();
        assert!(rec.legacy.is_none(), "read once, then dropped");
        assert!(rec.cur.epoch.is_some());
        let a = alice.inner.engine.lock().await;
        let ag = a.t_chan(net, "#general");
        assert_eq!(a.grec(&ag).unwrap().cur.mailbox, rec.cur.mailbox, "bob followed the commit");
    }
    alice.send(&ch, "new release", None).await.unwrap();
    bob.send(&bch, "here too", None).await.unwrap();
    poll_all(&[&alice, &bob]).await;
    assert!(bob.history(&bch, 50).await.unwrap().iter().any(|l| l.text == "new release"));
    assert!(alice.history(&ch, 50).await.unwrap().iter().any(|l| l.text == "here too"));
    // The join slot holds the new format again, and carol can join with it.
    let cch = carol.join_channel(net, "#general").await.expect("join with the new join info");
    poll_all(&[&alice, &bob, &carol]).await;
    carol.send(&cch, "hi", None).await.unwrap();
    poll_all(&[&alice, &bob, &carol]).await;
    assert!(alice.history(&ch, 50).await.unwrap().iter().any(|l| l.text == "hi"));
}
