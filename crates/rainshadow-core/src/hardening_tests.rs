//! Regression tests for the hardening fixes of the second security audit (treecheck, op
//! pruning, past-epoch attribution, unfinished joins, prescanned channels). A child of
//! `adversarial_tests` for its harness and evil toolbox.

use openmls_traits::signatures::Signer as _;

use super::*;
use crate::treecheck;

/// A poll that must come back (and come back Ok) within a minute.
async fn poll_ok(c: &crate::Client) {
    tokio::time::timeout(Duration::from_secs(60), c.poll_once())
        .await
        .expect("poll hung")
        .expect("poll failed");
}

/// TLS variable-length prefix (RFC 9420 §2.1.2) for `n` bytes.
fn vl(n: usize) -> Vec<u8> {
    match n {
        n if n < 0x40 => vec![n as u8],
        n if n < 0x4000 => vec![0x40 | (n >> 8) as u8, n as u8],
        n => vec![
            0x80 | (n >> 24) as u8,
            (n >> 16) as u8,
            (n >> 8) as u8,
            n as u8,
        ],
    }
}

/// Rebuild the serialized `MLSMessage(KeyPackage)` `kp` with `init_key` in place of its init
/// key, re-signed by `signer` (the KeyPackage's own signer). Everything else (the leaf node
/// with its own signature, the extensions) is copied as is.
///
/// Layout: MLSMessage header `00 01 00 05` (4) · KeyPackageTBS = version(2) ciphersuite(2)
/// init_key<V> leaf_node extensions<V> · signature<V> (Ed25519: `40 40` + 64).
fn with_init_key(kp: &[u8], init_key: &[u8], signer: &SignatureKeyPair) -> Vec<u8> {
    assert_eq!(&kp[..4], &[0, 1, 0, 5], "MLSMessage(KeyPackage) header");
    assert_eq!(
        &kp[8..10],
        &[0x44, 0xc0],
        "init key is a 1216-byte X-Wing key"
    );
    let sig_at = kp.len() - 66;
    assert_eq!(
        &kp[sig_at..sig_at + 2],
        &[0x40, 0x40],
        "64-byte Ed25519 signature"
    );
    let after_init = 10 + treecheck::XWING_PK_LEN;
    let mut tbs = kp[4..8].to_vec();
    tbs.extend(vl(init_key.len()));
    tbs.extend_from_slice(init_key);
    tbs.extend_from_slice(&kp[after_init..sig_at]);
    // SignWithLabel (RFC 9420 §5.1.2): label<V> content<V>.
    let label = b"MLS 1.0 KeyPackageTBS";
    let mut content = vl(label.len());
    content.extend_from_slice(label);
    content.extend(vl(tbs.len()));
    content.extend_from_slice(&tbs);
    let sig = signer.sign(&content).unwrap();
    assert_eq!(sig.len(), 64);
    let mut out = kp[..4].to_vec();
    out.extend(tbs);
    out.extend(vl(sig.len()));
    out.extend(sig);
    out
}

/// `kp` with its init key cut to 10 bytes (re-signed, so it validates as a KeyPackage).
fn short_init_key(kp: &[u8], signer: &SignatureKeyPair) -> Vec<u8> {
    with_init_key(kp, &[7u8; 10], signer)
}

// ---------------------------------------------------------------------------------------
// treecheck: truncated HPKE keys (RUSTSEC-2026-0331, SPEC §3, §8.4a)
// ---------------------------------------------------------------------------------------

/// carol publishes a KeyPackage whose init key is 10 bytes long. Before the fix, inviting
/// her made the inviter's client panic inside libcrux-kem ("range end index 1184 out of
/// range") while encrypting the Welcome. Now `parse_kp` refuses it and the invite fails
/// cleanly with `NoKeyPackages`.
#[tokio::test]
async fn truncated_init_key_in_a_key_package_is_refused() {
    let n = setup().await;
    let general = n
        .alice
        .create_channel(n.net, "#general", false)
        .await
        .unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    {
        let mut e = n.carol.inner.engine.lock().await;
        let signer = e.signer(n.net).unwrap();
        let kp = e.t_kp(&signer, e.cred(n.net).unwrap());
        // Layout sanity: re-signing with the original key gives an accepted KeyPackage.
        let orig = e.parse_kp(&kp).unwrap();
        let same = with_init_key(&kp, orig.hpke_init_key().as_slice(), &signer);
        assert!(
            e.parse_kp(&same).is_ok(),
            "re-signed KeyPackage with the real init key"
        );
        let short = short_init_key(&kp, &signer);
        assert!(
            e.parse_kp(&short).is_err(),
            "a 10-byte init key must be refused"
        );
        let me = e.my_member(n.net).unwrap();
        assert!(e.t_drain_kps(n.net, me).await > 0);
        e.t_deposit_kp(n.net, me, short).await;
    }
    let r = n.alice.invite(&general, "carolnick").await;
    assert!(matches!(r, Err(ClientError::NoKeyPackages)), "{r:?}");
    let names = n.alice.names(&general).await.unwrap();
    assert_eq!(names.len(), 1, "{names:?}");
    assert_eq!(names[0].nick, "alicenick");
}

/// Someone holding an invite link posts a JoinRequest whose KeyPackage has a 10-byte init
/// key. Before the fix the inviter's client panicked in `add_members` (Welcome encryption);
/// now the request is skipped and the link still works for a real join.
#[tokio::test]
async fn truncated_init_key_in_a_join_request_is_ignored() {
    let n = setup().await;
    let link = n.alice.create_invite(n.net).await.unwrap();
    let dave = n.dave().await;
    {
        let mut e = dave.inner.engine.lock().await;
        let (s, c) = e.t_forged_cred(MemberId::random());
        let kp = short_init_key(&e.t_kp(&s, c), &s);
        let l = InviteLink::parse(&link).unwrap();
        let k = kdf::invite_keys(&l.invite_secret);
        let p = Payload::JoinRequest {
            key_package: kp,
            nick: "davenick".into(),
        };
        let t = e.invite_link(&l.server_url(), &l.invite_secret).unwrap();
        t.append(
            &k.mailbox,
            seal::seal(&k.seal, &k.mailbox, &p).unwrap(),
            false,
        )
        .await
        .unwrap();
    }
    poll_ok(&n.alice).await;
    assert_eq!(
        n.alice.networks().await[0].member_count,
        3,
        "nobody was added"
    );
    // The bad request didn't burn the invite: dave joins for real with the same link.
    dave.join_network(&link, "davenick").await.unwrap();
    poll_ok(&n.alice).await;
    poll_ok(&dave).await;
    poll_all(&[&n.alice, &n.bob, &n.carol, &dave]).await;
    let nets = dave.networks().await;
    assert_eq!(nets.len(), 1, "{nets:?}");
    assert_eq!(nets[0].name, "fnet-network");
    assert_eq!(n.alice.networks().await[0].member_count, 4);
}

// ---------------------------------------------------------------------------------------
// op status and creator rights go with network membership (SPEC §7.4, §8.4a)
// ---------------------------------------------------------------------------------------

/// bob is kicked from the network but never polls (a modified client would not). Still
/// holding the channel's current epoch and, within the key grace, a working write key, he
/// commits a Remove of carol in #general. `bob_is_op`: bob was made an op (alice created the
/// channel); otherwise bob created the open channel himself. Either way his rights ended
/// with his membership: alice and carol must reject the commit.
async fn kicked_member_cannot_kick_in_channel(bob_is_op: bool) {
    let n = setup().await;
    let all = [&n.alice, &n.bob, &n.carol];
    let creator = if bob_is_op { &n.alice } else { &n.bob };
    let general = creator
        .create_channel(n.net, "#general", false)
        .await
        .unwrap();
    poll_all(&all).await;
    for c in all {
        if !std::ptr::eq(c, creator) {
            c.join_channel(n.net, "#general").await.unwrap();
        }
    }
    if bob_is_op {
        n.alice.set_op(n.net, "bobnick", true).await.unwrap();
    }
    poll_all(&all).await;
    for c in all {
        assert_eq!(c.names(&general).await.unwrap().len(), 3);
    }
    assert_eq!(
        n.carol
            .names(&general)
            .await
            .unwrap()
            .iter()
            .find(|m| m.nick == "bobnick")
            .unwrap()
            .op,
        bob_is_op
    );
    // bob's view of #general, as of now.
    let (rec, mut grp, carol_idx, signer) = {
        let e = n.bob.inner.engine.lock().await;
        let g = e.t_chan(n.net, "#general");
        let rec = e.grec(&g).unwrap().clone();
        let grp = e.load_group(&rec.group_id.0).unwrap();
        let carol_idx = leaf_of(&grp, &e.t_member(n.net, "carolnick")).unwrap();
        (rec, grp, carol_idx, e.signer(n.net).unwrap())
    };
    n.alice
        .kick_from_network(n.net, "bobnick", None)
        .await
        .unwrap();
    poll_ok(&n.alice).await;
    poll_ok(&n.carol).await;
    // bob, from his unchanged state, kicks carol out of the channel.
    {
        let mut e = n.bob.inner.engine.lock().await;
        let (commit, _, _) = grp
            .remove_members(&e.provider, &signer, &[carol_idx])
            .unwrap();
        let p = Payload::Mls(to_bytes(&commit).unwrap());
        let sealed = seal::seal(&rec.cur.seal, &rec.cur.mailbox, &p).unwrap();
        // His old key still writes during the grace (SPEC §7.5).
        let t = e.transport_for_net(n.net).unwrap();
        t.append(&rec.cur.mailbox, sealed, true).await.unwrap();
    }
    poll_all(&[&n.alice, &n.carol]).await;
    for c in [&n.alice, &n.carol] {
        let names = c.names(&general).await.unwrap();
        assert!(
            names.iter().any(|m| m.nick == "carolnick"),
            "carol was removed from #general by the kicked bob: {names:?}"
        );
    }
    assert!(
        n.carol.buffers().await.iter().any(|b| b.id == general),
        "carol lost her #general buffer"
    );
}

/// Before the fix (`prune_ops`) bob stayed in everyone's op list after his network kick, so
/// his channel Remove passed as an op's.
#[tokio::test]
async fn kicked_op_cannot_kick_in_channels() {
    kicked_member_cannot_kick_in_channel(true).await;
}

/// Before the fix (creator filter in `check_staged`) the directory still named bob as
/// #general's creator after his network kick, so his channel Remove passed as the creator's.
#[tokio::test]
async fn kicked_creator_cannot_kick_in_channels() {
    kicked_member_cannot_kick_in_channel(false).await;
}

// ---------------------------------------------------------------------------------------
// past-epoch application messages (max_past_epochs) and leaf reuse
// ---------------------------------------------------------------------------------------

/// carol is kicked from #general at epoch e and dave is invited, taking her old leaf index.
/// carol then encrypts a message at epoch e (still decryptable: `max_past_epochs`), which a
/// colluding device appends under the channel's current mailbox keys. OpenMLS verifies it
/// against epoch e's tree (carol), but the sender's index now belongs to dave: before the
/// fix the line showed as davenick's. It must be dropped, not attributed to anyone.
#[tokio::test]
async fn late_message_from_a_removed_leaf_is_not_attributed_to_its_new_holder() {
    let n = setup().await;
    let all = [&n.alice, &n.bob, &n.carol];
    let general = n
        .alice
        .create_channel(n.net, "#general", false)
        .await
        .unwrap();
    poll_all(&all).await;
    n.bob.join_channel(n.net, "#general").await.unwrap();
    n.carol.join_channel(n.net, "#general").await.unwrap();
    poll_all(&all).await;
    assert_eq!(n.alice.names(&general).await.unwrap().len(), 3);
    // carol's group at epoch e, kept aside.
    let (mut cgrp, csigner, carol_idx) = {
        let e = n.carol.inner.engine.lock().await;
        let grp = e.load_gref(&e.t_chan(n.net, "#general")).unwrap();
        let carol_idx = leaf_of(&grp, &e.my_member(n.net).unwrap()).unwrap();
        (grp, e.signer(n.net).unwrap(), carol_idx)
    };
    n.alice.kick(&general, "carolnick", None).await.unwrap();
    poll_all(&[&n.alice, &n.bob]).await;
    // dave joins the network and is invited: the lowest blank leaf (carol's) is reused.
    let dave = n.dave().await;
    let link = n.alice.create_invite(n.net).await.unwrap();
    dave.join_network(&link, "davenick").await.unwrap();
    poll_all(&[&n.alice, &n.bob, &dave]).await;
    n.alice.invite(&general, "davenick").await.unwrap();
    poll_all(&[&n.alice, &n.bob, &dave]).await;
    {
        let e = dave.inner.engine.lock().await;
        let grp = e.load_gref(&e.t_chan(n.net, "#general")).unwrap();
        let me = e.my_member(n.net).unwrap();
        assert_eq!(
            leaf_of(&grp, &me),
            Some(carol_idx),
            "dave took carol's old leaf"
        );
    }
    // carol speaks from epoch e; her accomplice seals it for the current epoch mailbox.
    let ct = {
        let e = n.carol.inner.engine.lock().await;
        let body = AppBody::Privmsg {
            text: "from the past".into(),
            reply_to: None,
        };
        let out = cgrp
            .create_message(&e.provider, &csigner, &AppMessage::new(body).encode())
            .unwrap();
        to_bytes(&out).unwrap()
    };
    {
        let mut e = n.alice.inner.engine.lock().await;
        let g = e.t_chan(n.net, "#general");
        let rec = e.grec(&g).unwrap().clone();
        let sealed = seal::seal(&rec.cur.seal, &rec.cur.mailbox, &Payload::Mls(ct)).unwrap();
        e.t_append_raw(&g, sealed, false).await;
    }
    poll_all(&[&n.alice, &n.bob, &dave]).await;
    for c in [&n.alice, &n.bob, &dave] {
        let h = c.history(&general, 50).await.unwrap();
        let ghost: Vec<_> = h.iter().filter(|l| l.text == "from the past").collect();
        assert!(
            ghost.is_empty(),
            "a past-epoch message was shown: {ghost:?}"
        );
        assert!(
            !h.iter()
                .any(|l| l.nick == "davenick" && l.text == "from the past"),
            "attributed to dave: {h:?}"
        );
    }
}

// ---------------------------------------------------------------------------------------
// joins that never got their snapshot (SPEC §7.2)
// ---------------------------------------------------------------------------------------

/// dave was added to the network but the inviter's snapshot never came (the inviter went
/// away in between). A fresh invite must still work: before the fix `join_network` said
/// "you're already on fnet-network" for the network he could never use.
#[tokio::test]
async fn unfinished_join_does_not_block_a_fresh_invite() {
    let n = setup().await;
    let dave = n.dave().await;
    let link1 = n.alice.create_invite(n.net).await.unwrap();
    dave.join_network(&link1, "davenick").await.unwrap();
    n.alice.inner.engine.lock().await.t_skip_snapshot = true;
    poll_ok(&n.alice).await; // adds dave, no snapshot
    poll_ok(&dave).await;
    poll_ok(&dave).await; // still waiting for the snapshot
    {
        let e = dave.inner.engine.lock().await;
        assert!(
            e.net(n.net).unwrap().network_secret.is_none(),
            "no snapshot yet"
        );
    }
    let link2 = n.alice.create_invite(n.net).await.unwrap();
    dave.join_network(&link2, "davenick")
        .await
        .expect("an unfinished join must not block a fresh invite");
    poll_ok(&n.alice).await; // adds dave again, snapshot sent
    poll_all(&[&n.alice, &n.bob, &n.carol, &dave]).await;
    let nets = dave.networks().await;
    assert_eq!(nets.len(), 1, "{nets:?}");
    assert_eq!(nets[0].name, "fnet-network");
    assert!(
        dave.buffers()
            .await
            .iter()
            .any(|b| b.id == BufferId::Network(n.net))
    );
    {
        let e = dave.inner.engine.lock().await;
        assert!(
            e.net(n.net).unwrap().network_secret.is_some(),
            "bootstrapped"
        );
    }
}

/// carol announces #late in the epoch dave joined in, before alice's snapshot (which
/// predates it) arrives. dave's prescan reads the announcement; the snapshot must not
/// replace the directory and drop it (it is newer than the snapshot, like the nicks).
#[tokio::test]
async fn channels_announced_before_the_snapshot_survive_it() {
    let n = setup().await;
    let dave = n.dave().await;
    let link = n.alice.create_invite(n.net).await.unwrap();
    dave.join_network(&link, "davenick").await.unwrap();
    n.alice.inner.engine.lock().await.t_skip_snapshot = true;
    poll_ok(&n.alice).await; // add only
    poll_ok(&n.carol).await;
    n.carol.create_channel(n.net, "#late", false).await.unwrap();
    poll_ok(&dave).await; // Welcome, then the prescan reads the announcement
    poll_ok(&dave).await;
    {
        let e = dave.inner.engine.lock().await;
        let r = e.net(n.net).unwrap();
        assert!(r.network_secret.is_none(), "no snapshot yet");
        assert!(
            r.directory.iter().any(|c| c.name == "#late"),
            "prescan read #late"
        );
    }
    // alice's snapshot, built from what she knows (not #late: she hasn't synced since).
    {
        let mut e = n.alice.inner.engine.lock().await;
        let snap = e.snapshot(n.net).unwrap();
        assert!(!snap.channels.iter().any(|c| c.name == "#late"), "{snap:?}");
        e.send_app(&GroupRef::Network(n.net), AppBody::StateSnapshot(snap))
            .await
            .unwrap();
    }
    poll_all(&[&n.alice, &n.carol, &dave]).await;
    let list = dave.list_channels(n.net).await.unwrap();
    assert!(
        list.iter().any(|c| c.name == "#late"),
        "#late dropped by the snapshot: {list:?}"
    );
    dave.join_channel(n.net, "#late").await.unwrap();
    poll_all(&[&n.carol, &dave]).await;
    let late = chan(&dave, n.net, "#late").await;
    let names = dave.names(&late).await.unwrap();
    assert_eq!(names.len(), 2, "{names:?}");
}

// ---------------------------------------------------------------------------------------
// the last op (SPEC §14)
// ---------------------------------------------------------------------------------------

/// A network with no op can never again invite, kick or manage listed channels, so the only
/// op can't de-op themself; once someone else is an op, they can.
#[tokio::test]
async fn the_last_op_cannot_be_deopped() {
    let n = setup().await;
    let r = n.alice.set_op(n.net, "alicenick", false).await;
    assert!(matches!(r, Err(ClientError::NotPermitted(_))), "{r:?}");
    let ops = |ms: Vec<crate::Member>| ms.into_iter().filter(|m| m.op).map(|m| m.nick).collect::<Vec<_>>();
    assert_eq!(ops(n.alice.names(&BufferId::Network(n.net)).await.unwrap()), ["alicenick"]);
    n.alice.set_op(n.net, "bobnick", true).await.unwrap();
    n.alice.set_op(n.net, "alicenick", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    assert_eq!(ops(n.bob.names(&BufferId::Network(n.net)).await.unwrap()), ["bobnick"]);
}
