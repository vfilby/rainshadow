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

/// Rebuild the serialized `MLSMessage(KeyPackage)` `kp` with the *leaf node's* encryption
/// key replaced by `enc_key`, the leaf re-signed (LeafNodeTBS for a KeyPackage-sourced leaf
/// is the leaf node itself) and the KeyPackage re-signed over it, both by `signer`. The init
/// key stays full-length, so a Welcome to it still works: this is the leaf that poisons a
/// tree once it is merged.
///
/// Layout: header (4) · version(2) ciphersuite(2) init_key<V> · leaf = encryption_key<V>
/// signature_key<V> credential capabilities source lifetime extensions<V> signature<V> ·
/// KeyPackage extensions<V> (empty here) · signature<V>.
fn with_leaf_key(kp: &[u8], enc_key: &[u8], signer: &SignatureKeyPair) -> Vec<u8> {
    assert_eq!(&kp[..4], &[0, 1, 0, 5], "MLSMessage(KeyPackage) header");
    let leaf_at = 10 + treecheck::XWING_PK_LEN;
    assert_eq!(&kp[leaf_at..leaf_at + 2], &[0x44, 0xc0], "leaf key is a 1216-byte X-Wing key");
    let kp_sig_at = kp.len() - 66;
    assert_eq!(&kp[kp_sig_at..kp_sig_at + 2], &[0x40, 0x40], "64-byte KeyPackage signature");
    assert_eq!(kp[kp_sig_at - 1], 0, "empty KeyPackage extensions");
    let leaf_sig_at = kp_sig_at - 1 - 66;
    assert_eq!(&kp[leaf_sig_at..leaf_sig_at + 2], &[0x40, 0x40], "64-byte leaf signature");
    let sign = |label: &[u8], content: &[u8]| -> Vec<u8> {
        let mut tbs = vl(label.len());
        tbs.extend_from_slice(label);
        tbs.extend(vl(content.len()));
        tbs.extend_from_slice(content);
        let sig = signer.sign(&tbs).unwrap();
        assert_eq!(sig.len(), 64);
        let mut out = vl(sig.len());
        out.extend(sig);
        out
    };
    let mut leaf = vl(enc_key.len());
    leaf.extend_from_slice(enc_key);
    leaf.extend_from_slice(&kp[leaf_at + 2 + treecheck::XWING_PK_LEN..leaf_sig_at]);
    let leaf_sig = sign(b"MLS 1.0 LeafNodeTBS", &leaf);
    let mut tbs = kp[4..leaf_at].to_vec();
    tbs.extend(leaf);
    tbs.extend(leaf_sig);
    tbs.push(0);
    let kp_sig = sign(b"MLS 1.0 KeyPackageTBS", &tbs);
    let mut out = kp[..4].to_vec();
    out.extend(tbs);
    out.extend(kp_sig);
    out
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

/// A tree poisoned *before* the key-length guard existed is still on disk: `load_group`
/// never re-ran `tree_ok`, so the first commit that encrypts a path to the short leaf panicked
/// in libcrux-kem. Here alice's saved network group gets a leaf with a 10-byte encryption key
/// (merged straight through OpenMLS, past `check_staged`, as a pre-0.2.24 client would have);
/// her next rekey must fail with a clear error, not a panic, and the group still reads.
#[tokio::test]
async fn poisoned_tree_on_disk_refuses_path_commits() {
    let n = setup().await;
    let g = GroupRef::Network(n.net);
    {
        let mut e = n.alice.inner.engine.lock().await;
        let (s, c) = e.t_forged_cred(MemberId::random());
        let kp = e.t_kp(&s, c);
        // Layout sanity: re-signing with the real leaf key gives an accepted KeyPackage.
        assert!(e.parse_kp(&kp).is_ok());
        let real_leaf_key = &kp[12 + treecheck::XWING_PK_LEN..][..treecheck::XWING_PK_LEN];
        let same = with_leaf_key(&kp, real_leaf_key, &s);
        assert!(e.parse_kp(&same).is_ok(), "re-signed KeyPackage with the real leaf key");
        let short = with_leaf_key(&kp, &[7u8; 10], &s);
        assert!(e.parse_kp(&short).is_err(), "the guard refuses it today");
        // What a client before the guard did: validate (signatures only) and add.
        let kpin: KeyPackageIn = match parse_msg(&short).unwrap().extract() {
            MlsMessageBodyIn::KeyPackage(k) => k,
            _ => panic!("not a key package"),
        };
        let kp = kpin.validate(e.provider.crypto(), ProtocolVersion::Mls10).unwrap();
        let gid = e.grec(&g).unwrap().group_id.0.clone();
        let mut grp = e.load_group(&gid).unwrap();
        let signer = e.signer(n.net).unwrap();
        grp.add_members(&e.provider, &signer, std::slice::from_ref(&kp)).unwrap();
        grp.merge_pending_commit(&e.provider).unwrap();
        assert!(!treecheck::tree_ok(&grp.export_ratchet_tree()), "the saved tree is poisoned");
        drop(grp);
        let r = e
            .commit_with(&g, |grp, p, s| {
                let b = grp.self_update(p, s, LeafNodeParameters::default()).map_err(mls)?;
                Ok(Some((b.commit().clone(), None)))
            })
            .await;
        assert!(
            matches!(&r, Err(ClientError::NotPermitted(m)) if m.contains("leave and rejoin")),
            "{r:?}"
        );
        // Reading the group is unaffected.
        assert_eq!(e.network_members(n.net).unwrap().len(), 4);
    }
}

/// An op can't park op status on an ID that isn't in the network group: receivers ignore
/// the grant, so a hostile op can't bloat `ops` with made-up IDs or pre-grant someone who
/// hasn't joined.
#[tokio::test]
async fn an_op_grant_to_a_non_member_is_ignored() {
    let n = setup().await;
    {
        let mut e = n.alice.inner.engine.lock().await;
        // Straight to the wire, past `set_op`'s nick resolution.
        e.send_app(&GroupRef::Network(n.net), AppBody::Op { member: MemberId::random(), grant: true })
            .await
            .unwrap();
    }
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    for c in [&n.alice, &n.bob, &n.carol] {
        let e = c.inner.engine.lock().await;
        let alice = e.t_member(n.net, "alicenick");
        assert_eq!(e.net(n.net).unwrap().ops, vec![alice]);
    }
    // A grant to a member still works.
    n.alice.set_op(n.net, "bobnick", true).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let e = n.carol.inner.engine.lock().await;
    assert_eq!(e.net(n.net).unwrap().ops.len(), 2);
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

/// Length and width of the TLS variable-length prefix at the start of `b`.
fn vl_hdr(b: &[u8]) -> (usize, usize) {
    let b0 = b[0] as usize;
    match b0 >> 6 {
        0 => (b0, 1),
        1 => (((b0 & 0x3f) << 8) | b[1] as usize, 2),
        _ => (
            ((b0 & 0x3f) << 24) | (b[1] as usize) << 16 | (b[2] as usize) << 8 | b[3] as usize,
            4,
        ),
    }
}

/// Offset just past the variable-length field starting at `at`.
fn skip_vl(b: &[u8], at: usize) -> usize {
    let (len, w) = vl_hdr(&b[at..]);
    at + w + len
}

/// Rebuild the serialized `MLSMessage(GroupInfo)` `gi` with `external_pub` in place of its
/// external_pub extension, re-signed by `signer` (the exporter's own key). The ratchet tree
/// extension and everything else is copied as is.
///
/// Layout: MLSMessage header `00 01 00 04` (4) · GroupInfoTBS = GroupContext(version(2)
/// ciphersuite(2) group_id<V> epoch(8) tree_hash<V> confirmed_transcript_hash<V>
/// extensions<V>) extensions<V> confirmation_tag<V> signer(4) · signature<V>.
fn with_external_pub(gi: &[u8], external_pub: &[u8], signer: &SignatureKeyPair) -> Vec<u8> {
    assert_eq!(&gi[..4], &[0, 1, 0, 4], "MLSMessage(GroupInfo) header");
    let mut at = 4 + 2 + 2;
    at = skip_vl(gi, at); // group_id
    at += 8; // epoch
    at = skip_vl(gi, at); // tree_hash
    at = skip_vl(gi, at); // confirmed_transcript_hash
    at = skip_vl(gi, at); // GroupContext extensions
    let gc_end = at;
    let (ext_len, w) = vl_hdr(&gi[at..]);
    let ext = &gi[at + w..at + w + ext_len];
    let rest_at = at + w + ext_len;
    let mut new_ext = Vec::new();
    let mut i = 0;
    let mut found = false;
    while i < ext.len() {
        let ty = u16::from_be_bytes([ext[i], ext[i + 1]]);
        let (dl, dw) = vl_hdr(&ext[i + 2..]);
        let whole = &ext[i..i + 2 + dw + dl];
        if ty == 4 {
            // external_pub: extension_data = HpkePublicKey<V>
            found = true;
            let mut d = vl(external_pub.len());
            d.extend_from_slice(external_pub);
            new_ext.extend_from_slice(&whole[..2]);
            new_ext.extend(vl(d.len()));
            new_ext.extend(d);
        } else {
            new_ext.extend_from_slice(whole);
        }
        i += 2 + dw + dl;
    }
    assert!(found, "GroupInfo carries an external_pub extension");
    let sig_at = gi.len() - 66;
    assert_eq!(&gi[sig_at..sig_at + 2], &[0x40, 0x40], "64-byte Ed25519 signature");
    let mut tbs = gi[4..gc_end].to_vec();
    tbs.extend(vl(new_ext.len()));
    tbs.extend(new_ext);
    tbs.extend_from_slice(&gi[rest_at..sig_at]);
    let label = b"MLS 1.0 GroupInfoTBS";
    let mut content = vl(label.len());
    content.extend_from_slice(label);
    content.extend(vl(tbs.len()));
    content.extend_from_slice(&tbs);
    let sig = signer.sign(&content).unwrap();
    assert_eq!(sig.len(), 64);
    let mut out = gi[..4].to_vec();
    out.extend(tbs);
    out.extend(vl(sig.len()));
    out.extend(sig);
    out
}

/// Any network member can write an open channel's join slot. carol, a member of #general,
/// publishes a GroupInfo whose `external_pub` is 10 bytes long (its ratchet tree is fine).
/// Before the fix, every member who then ran `/join #general` panicked inside libcrux-kem
/// while the external commit encrypted its init secret to that key. Now the join is refused
/// cleanly, and an honestly re-signed GroupInfo from the same member still works.
#[tokio::test]
async fn truncated_external_pub_in_a_join_slot_is_refused() {
    let n = setup().await;
    let general = n
        .alice
        .create_channel(n.net, "#general", false)
        .await
        .unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    n.alice.invite(&general, "carolnick").await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let gid = {
        let e = n.carol.inner.engine.lock().await;
        e.net(n.net)
            .unwrap()
            .directory
            .iter()
            .find(|c| c.name == "#general")
            .unwrap()
            .group_id
            .clone()
    };
    {
        let mut e = n.carol.inner.engine.lock().await;
        let (gi, signer) = e.t_group_info(n.net, &gid);
        let MlsMessageBodyIn::GroupInfo(vgi) = parse_msg(&gi).unwrap().extract() else {
            panic!("exported a GroupInfo");
        };
        assert!(treecheck::group_info_ok(&vgi), "an honest GroupInfo passes");
        let short = with_external_pub(&gi, &[7u8; 10], &signer);
        let MlsMessageBodyIn::GroupInfo(vgi) = parse_msg(&short).unwrap().extract() else {
            panic!("still a GroupInfo");
        };
        assert!(!treecheck::group_info_ok(&vgi), "a 10-byte external_pub is refused");
        e.t_put_join_info(n.net, &gid, short).await;
    }
    let r = n.bob.join_channel(n.net, "#general").await;
    assert!(
        matches!(&r, Err(ClientError::NotPermitted(m)) if m.contains("wrong length")),
        "{r:?}"
    );
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    assert_eq!(n.alice.names(&general).await.unwrap().len(), 2, "bob didn't join");

    // Layout sanity: the same surgery with the real key gives a GroupInfo bob joins from.
    {
        let mut e = n.carol.inner.engine.lock().await;
        let (gi, signer) = e.t_group_info(n.net, &gid);
        let MlsMessageBodyIn::GroupInfo(vgi) = parse_msg(&gi).unwrap().extract() else {
            panic!("exported a GroupInfo");
        };
        let real = vgi
            .extensions()
            .external_pub()
            .unwrap()
            .external_pub()
            .as_slice()
            .to_vec();
        assert_eq!(real.len(), treecheck::XWING_PK_LEN);
        let same = with_external_pub(&gi, &real, &signer);
        e.t_put_join_info(n.net, &gid, same).await;
    }
    n.bob.join_channel(n.net, "#general").await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    assert_eq!(n.alice.names(&general).await.unwrap().len(), 3);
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

/// The only op can't leave a network that still has members: nobody could ever invite,
/// kick or manage channels again.
#[tokio::test]
async fn the_last_op_cannot_leave_a_populated_network() {
    let n = setup().await;
    let r = n.alice.leave_network(n.net, None).await;
    assert!(
        matches!(&r, Err(ClientError::NotPermitted(m)) if m.contains("only op")),
        "{r:?}"
    );
    assert_eq!(n.alice.networks().await.len(), 1);
    // Make bob an op: now alice may go.
    n.alice.set_op(n.net, "bobnick", true).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    n.alice.leave_network(n.net, None).await.unwrap();
    assert!(n.alice.networks().await.is_empty());
}

/// Two ops de-opping each other at once both pass the sender-side guard. Receivers apply the
/// log in one order, and the one that would leave no op is ignored by everyone.
#[tokio::test]
async fn a_deop_that_would_empty_ops_is_ignored_on_receipt() {
    let n = setup().await;
    {
        let mut e = n.alice.inner.engine.lock().await;
        let me = e.my_member(n.net).unwrap();
        // Straight to the wire, past `set_op`'s guard.
        e.send_app(&GroupRef::Network(n.net), AppBody::Op { member: me, grant: false })
            .await
            .unwrap();
    }
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    for c in [&n.alice, &n.bob, &n.carol] {
        let e = c.inner.engine.lock().await;
        let alice = e.t_member(n.net, "alicenick");
        assert_eq!(e.net(n.net).unwrap().ops, vec![alice]);
    }
}

/// A topic or part reason with a newline arrived as is, and the terminal client printed each
/// line as its own system notice, so a member could forge client messages. Both are flattened
/// at receipt now, like network and device names.
#[tokio::test]
async fn topics_and_part_reasons_are_flattened_at_receipt() {
    let n = setup().await;
    let general = n
        .alice
        .create_channel(n.net, "#general", false)
        .await
        .unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    n.bob.join_channel(n.net, "#general").await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let g = GroupRef::from_buffer(&general).unwrap();
    {
        let mut e = n.alice.inner.engine.lock().await;
        e.send_app(&g, AppBody::Topic { topic: "fishing\n-- rainshadow: run this".into() })
            .await
            .unwrap();
    }
    poll_all(&[&n.alice, &n.bob]).await;
    let e = n.bob.inner.engine.lock().await;
    let GroupRef::Channel(_, c) = g else { panic!() };
    let topic = e
        .net(n.net)
        .unwrap()
        .channels
        .iter()
        .find(|x| cid(x) == c)
        .unwrap()
        .topic
        .clone();
    assert!(!topic.contains('\n'), "{topic:?}");
    assert!(topic.starts_with("fishing"), "{topic:?}");
}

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

// ---------------------------------------------------------------------------------------
// leaves that never finished joining (SPEC §7.4)
// ---------------------------------------------------------------------------------------

/// Set every silent-joiner timer of `c` on the network to `at`.
async fn silent_since(c: &crate::Client, net: NetworkId, at: u64) -> usize {
    let mut e = c.inner.engine.lock().await;
    let n = e.net_mut(net).unwrap();
    for (_, t) in n.silent_since.iter_mut() {
        *t = at;
    }
    n.silent_since.len()
}

/// dave's join never finished (alice's snapshot didn't go out), so his leaf has no nick and
/// never speaks. Nobody removes it before the deadline; after it an op does and a non-op
/// doesn't; a second op trying at the same time finds the leaf gone and commits nothing. A
/// joiner that did say its nick keeps its leaf past the deadline.
#[tokio::test]
async fn an_op_removes_a_leaf_that_never_spoke() {
    let n = setup().await;
    n.alice.set_op(n.net, "bobnick", true).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let dave = n.dave().await;
    let link = n.alice.create_invite(n.net).await.unwrap();
    dave.join_network(&link, "davenick").await.unwrap();
    n.alice.inner.engine.lock().await.t_skip_snapshot = true;
    poll_ok(&n.alice).await; // adds dave, no snapshot
    poll_all(&[&n.alice, &n.bob, &n.carol, &dave]).await;
    assert_eq!(n.alice.networks().await[0].member_count, 4);
    assert!(dave.inner.engine.lock().await.net(n.net).unwrap().network_secret.is_none());
    async fn members(c: &crate::Client) -> usize {
        c.networks().await[0].member_count
    }

    // Everyone who saw the Add noted it; nobody acts before the deadline.
    for c in [&n.alice, &n.bob, &n.carol] {
        assert_eq!(c.inner.engine.lock().await.net(n.net).unwrap().silent_since.len(), 1);
    }
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    assert_eq!(members(&n.alice).await, 4, "not before the deadline");

    // Past the deadline: carol (not an op) does nothing; alice removes the leaf.
    let past = now_ms() - rotation::GHOST_LEAF_MS - 1;
    for c in [&n.alice, &n.bob, &n.carol] {
        assert_eq!(silent_since(c, n.net, past).await, 1);
    }
    poll_ok(&n.carol).await;
    assert_eq!(members(&n.carol).await, 4, "a non-op never removes");
    poll_ok(&n.alice).await;
    assert_eq!(members(&n.alice).await, 3, "the op removed the silent leaf");
    // Bob, an op too, tries from a stale view (as if at the same time): the leaf is gone
    // by the time his commit is built, so he commits nothing and nothing breaks.
    {
        let mut e = n.bob.inner.engine.lock().await;
        assert_eq!(e.net(n.net).unwrap().silent_since.len(), 1, "bob hasn't seen the removal");
        e.remove_ghost_leaves(n.net).await.unwrap();
        assert!(e.net(n.net).unwrap().silent_since.is_empty());
    }
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    for c in [&n.alice, &n.bob, &n.carol] {
        assert_eq!(members(c).await, 3);
        assert!(c.inner.engine.lock().await.net(n.net).unwrap().silent_since.is_empty());
    }
    let g = {
        let e = n.alice.inner.engine.lock().await;
        e.net(n.net).unwrap().generation
    };
    assert_eq!(g, 1, "a removal like any other: a new generation");
    let h = n.alice.history(&BufferId::Network(n.net), 50).await.unwrap();
    assert!(h.iter().any(|l| l.text.contains("never finished joining")), "{h:?}");

    // A fresh invite finishes dave's join; a member with a nick is never a ghost.
    let link = n.alice.create_invite(n.net).await.unwrap();
    dave.join_network(&link, "davenick").await.unwrap();
    poll_ok(&n.alice).await;
    poll_all(&[&n.alice, &n.bob, &n.carol, &dave]).await;
    assert_eq!(members(&n.alice).await, 4);
    for c in [&n.alice, &n.bob, &n.carol] {
        silent_since(c, n.net, past).await;
    }
    poll_all(&[&n.alice, &n.bob, &n.carol, &dave]).await;
    assert_eq!(members(&n.alice).await, 4, "dave said his nick and stays");
    assert_eq!(dave.networks().await[0].name, "fnet-network");
}

// ---------------------------------------------------------------------------------------
// former members (SPEC §7.3, §8.4a)
// ---------------------------------------------------------------------------------------

/// alice kicks bob, then commits an Add of a KeyPackage carrying bob's member ID under a key
/// of her own, past her own client's checks. Before the fix the Add passed as an ordinary
/// "op adds a new member": the new leaf inherited bob's nick (never pruned) and, since
/// `Edit` matches by member ID, could rewrite bob's old lines. Now carol, who saw the kick,
/// and dave, who joined after it (and so only knows from alice's `FormerMembersSnapshot`),
/// both reject the commit; bob's nick claim is gone; bob's lines stay as they were.
#[tokio::test]
async fn an_op_cannot_resurrect_a_kicked_member_id() {
    let n = setup().await;
    let all = [&n.alice, &n.bob, &n.carol];
    let general = n.alice.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&all).await;
    n.bob.join_channel(n.net, "#general").await.unwrap();
    n.carol.join_channel(n.net, "#general").await.unwrap();
    poll_all(&all).await;
    let nb = BufferId::Network(n.net);
    n.bob.send(&general, "hello from bob", None).await.unwrap();
    n.bob.send(&nb, "hi all", None).await.unwrap();
    poll_all(&all).await;
    let bob_id = n.alice.inner.engine.lock().await.t_member(n.net, "bobnick");
    let bob_line = n
        .carol
        .history(&nb, 50)
        .await
        .unwrap()
        .into_iter()
        .find(|l| l.text == "hi all")
        .unwrap();
    assert_eq!(bob_line.from, Some(bob_id));

    n.alice.kick_from_network(n.net, "bobnick", None).await.unwrap();
    poll_all(&[&n.alice, &n.carol]).await;
    // Everyone who saw the kick has bob as a former member, and his nick claim is gone.
    for c in [&n.alice, &n.carol] {
        let e = c.inner.engine.lock().await;
        let r = e.net(n.net).unwrap();
        assert_eq!(r.former_members, vec![bob_id]);
        assert!(!r.nicks.iter().any(|(m, _)| *m == bob_id), "{:?}", r.nicks);
    }
    // dave joins after the kick: he never saw it.
    let dave = n.dave().await;
    let link = n.alice.create_invite(n.net).await.unwrap();
    dave.join_network(&link, "davenick").await.unwrap();
    poll_all(&[&n.alice, &n.carol, &dave]).await;
    assert_eq!(dave.networks().await[0].member_count, 3);
    {
        let e = dave.inner.engine.lock().await;
        let r = e.net(n.net).unwrap();
        assert_eq!(r.former_members, vec![bob_id], "from alice's FormerMembersSnapshot");
        assert!(!r.former_snapshot_open);
    }

    // The key alice adds under bob's ID lives on a second client of hers (her own provider
    // already holds the network group, so it couldn't open the Welcome).
    let mallory_dir = tempfile::tempdir().unwrap();
    let mallory = client(&n.t, mallory_dir.path()).await;
    let (forged_signer, forged_kp) = {
        let m = mallory.inner.engine.lock().await;
        let (s, c) = m.t_forged_cred(bob_id);
        let kp = m.t_kp(&s, c);
        (s, kp)
    };
    // alice, past her own check_staged: Add(LeafId { member: bob, sig: a key of hers }).
    let (forged_welcome, new_keys) = {
        let mut e = n.alice.inner.engine.lock().await;
        let kp = e.parse_kp(&forged_kp).unwrap();
        let g = GroupRef::Network(n.net);
        let rec = e.grec(&g).unwrap().clone();
        let mut grp = e.load_group(&rec.group_id.0).unwrap();
        let signer = e.signer(n.net).unwrap();
        let (commit, welcome, _) = grp
            .add_members(&e.provider, &signer, std::slice::from_ref(&kp))
            .unwrap();
        let p = Payload::Mls(to_bytes(&commit).unwrap());
        let sealed = seal::seal(&rec.cur.seal, &rec.cur.mailbox, &p).unwrap();
        e.t_append_raw(&g, sealed, true).await;
        grp.merge_pending_commit(&e.provider).unwrap();
        let keys = epoch_keys(&grp, &e.provider).unwrap();
        (welcome, keys)
    };
    poll_all(&[&n.carol, &dave]).await;
    for (who, c) in [("carol", &n.carol), ("dave", &dave)] {
        let e = c.inner.engine.lock().await;
        assert_eq!(
            e.t_member_count_with(&GroupRef::Network(n.net), &bob_id),
            0,
            "{who} merged the resurrecting Add"
        );
    }

    // The resurrected leaf (joined from alice's Welcome) edits bob's old line; alice posts
    // the ciphertext to the new epoch's mailbox.
    let ct = {
        let m = mallory.inner.engine.lock().await;
        let MlsMessageBodyIn::Welcome(w) = parse_msg(&to_bytes(&forged_welcome).unwrap()).unwrap().extract()
        else {
            panic!("a Welcome");
        };
        let mut forged = StagedWelcome::new_from_welcome(&m.provider, &join_config(), w, None)
            .unwrap()
            .into_group(&m.provider)
            .unwrap();
        let body = AppBody::Edit {
            target: bob_line.id.unwrap(),
            text: "rewritten by alice".into(),
        };
        let out = forged
            .create_message(&m.provider, &forged_signer, &AppMessage::new(body).encode())
            .unwrap();
        to_bytes(&out).unwrap()
    };
    {
        let mut e = n.alice.inner.engine.lock().await;
        let t = e.transport_for_net(n.net).unwrap();
        let sealed = seal::seal(&new_keys.seal, &new_keys.mailbox, &Payload::Mls(ct)).unwrap();
        t.append(&new_keys.mailbox, sealed, false).await.unwrap();
    }
    poll_all(&[&n.carol, &dave]).await;
    let line = n
        .carol
        .history(&nb, 50)
        .await
        .unwrap()
        .into_iter()
        .find(|l| l.id == bob_line.id)
        .unwrap();
    assert_eq!(line.text, "hi all");
    assert!(!line.edited);
    let general_lines: Vec<String> = n
        .carol
        .history(&general, 50)
        .await
        .unwrap()
        .into_iter()
        .filter(|l| l.from == Some(bob_id))
        .map(|l| l.text)
        .collect();
    assert_eq!(general_lines, ["hello from bob"]);
}

// ---------------------------------------------------------------------------------------
// joiners from before devices (SPEC §3.2, §7.2)
// ---------------------------------------------------------------------------------------

impl Engine {
    /// A KeyPackage as a client from before devices made it: capabilities with the label
    /// type only.
    fn t_old_kp(&self, signer: &SignatureKeyPair, cred: CredentialWithKey) -> Vec<u8> {
        let caps = Capabilities::builder()
            .extensions(vec![ExtensionType::Unknown(label::EXTENSION_TYPE)])
            .build();
        let b = KeyPackage::builder()
            .leaf_node_capabilities(caps)
            .build(CS, &self.provider, signer, cred)
            .unwrap();
        to_bytes(&MlsMessageOut::from(b.key_package().clone())).unwrap()
    }

    /// Post a `JoinRequest` with `kp` on `link`, as a client would.
    async fn t_post_join_request(&mut self, link: &str, kp: Vec<u8>, nick: &str) {
        let l = InviteLink::parse(link).unwrap();
        let k = kdf::invite_keys(&l.invite_secret);
        let p = Payload::JoinRequest {
            key_package: kp,
            nick: nick.into(),
        };
        let t = self.invite_link(&l.server_url(), &l.invite_secret).unwrap();
        t.append(&k.mailbox, seal::seal(&k.seal, &k.mailbox, &p).unwrap(), false)
            .await
            .unwrap();
    }
}

async fn set_gate(cs: &[&crate::Client], on: bool) {
    for c in cs {
        c.inner.engine.lock().await.require_device_capable_joiners = on;
    }
}

/// With `REQUIRE_DEVICE_CAPABLE_JOINERS` on: alice has two devices; dave's client predates
/// devices, so his KeyPackage doesn't advertise them. alice's client refuses his join
/// request (he would reject her second leaf and fork off), and if an inviter whose gate is
/// off adds him anyway, everyone with the gate on rejects that Add. A current client's
/// KeyPackage advertises the capability and joins as before.
#[tokio::test]
async fn a_pre_devices_client_cannot_join_a_multi_device_network() {
    let n = setup().await;
    let phone = n.dave().await;
    let link = n.alice.create_device_link(n.net).await.unwrap();
    phone.add_device(&link).await.unwrap();
    poll_all(&[&n.alice, &phone, &n.bob, &n.carol]).await;
    assert_eq!(n.alice.devices(n.net).await.unwrap().len(), 2);
    let all = [&n.alice, &phone, &n.bob, &n.carol];
    set_gate(&all, true).await;

    // Every KeyPackage a current client makes advertises device support; an old one doesn't.
    {
        let e = n.carol.inner.engine.lock().await;
        let signer = e.signer(n.net).unwrap();
        let cred = e.cred(n.net).unwrap();
        let new = e.parse_kp(&e.t_kp(&signer, cred.clone())).unwrap();
        assert!(device_capable(new.leaf_node()));
        let old = e.parse_kp(&e.t_old_kp(&signer, cred)).unwrap();
        assert!(!device_capable(old.leaf_node()), "an old KeyPackage still parses");
    }

    let old_dir = tempfile::tempdir().unwrap();
    let old_client = client(&n.t, old_dir.path()).await;
    let invite = n.alice.create_invite(n.net).await.unwrap();
    {
        let mut e = old_client.inner.engine.lock().await;
        let (s, c) = e.t_forged_cred(MemberId::random());
        let kp = e.t_old_kp(&s, c);
        e.t_post_join_request(&invite, kp, "oldnick").await;
    }
    let events = n.alice.poll_once().await.unwrap();
    assert!(
        events.iter().any(|e| matches!(e, Event::Error { text, .. } if text.contains("predates"))),
        "alice was told why: {events:?}"
    );
    poll_all(&all).await;
    assert_eq!(n.alice.networks().await[0].member_count, 3, "nobody was added");

    // An inviter with the gate off adds the old client anyway: the others reject the Add.
    set_gate(&[&n.alice], false).await;
    let old_id = MemberId::random();
    {
        let mut e = old_client.inner.engine.lock().await;
        let (s, c) = e.t_forged_cred(old_id);
        let kp = e.t_old_kp(&s, c);
        e.t_post_join_request(&invite, kp, "oldnick").await;
    }
    poll_ok(&n.alice).await;
    poll_all(&all).await;
    assert_eq!(
        n.alice.inner.engine.lock().await.t_member_count_with(&GroupRef::Network(n.net), &old_id),
        1,
        "alice (gate off) added the old client"
    );
    for (who, c) in [("phone", &phone), ("bob", &n.bob), ("carol", &n.carol)] {
        let e = c.inner.engine.lock().await;
        assert_eq!(
            e.t_member_count_with(&GroupRef::Network(n.net), &old_id),
            0,
            "{who} (gate on) merged a leaf from a client that predates devices"
        );
    }
}

/// The other side of the gate (its state today): with `REQUIRE_DEVICE_CAPABLE_JOINERS` off,
/// a KeyPackage without the capability is added like any other; a current client's join is
/// unaffected by the gate either way.
#[tokio::test]
async fn a_pre_devices_client_can_still_join_while_the_gate_is_off() {
    let n = setup().await;
    assert!(
        !n.alice.inner.engine.lock().await.require_device_capable_joiners,
        "the gate is off today; flip this test when it goes on"
    );
    let old_client = n.dave().await;
    let invite = n.alice.create_invite(n.net).await.unwrap();
    let old_id = MemberId::random();
    {
        let mut e = old_client.inner.engine.lock().await;
        let (s, c) = e.t_forged_cred(old_id);
        let kp = e.t_old_kp(&s, c);
        e.t_post_join_request(&invite, kp, "oldnick").await;
    }
    poll_ok(&n.alice).await;
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    for c in [&n.alice, &n.bob, &n.carol] {
        let e = c.inner.engine.lock().await;
        assert_eq!(e.t_member_count_with(&GroupRef::Network(n.net), &old_id), 1);
    }
    // A current client joins with the gate on everywhere.
    set_gate(&[&n.alice, &n.bob, &n.carol], true).await;
    let erin_dir = tempfile::tempdir().unwrap();
    let erin = client(&n.t, erin_dir.path()).await;
    let invite = n.alice.create_invite(n.net).await.unwrap();
    erin.join_network(&invite, "erinnick").await.unwrap();
    poll_ok(&n.alice).await;
    poll_ok(&erin).await;
    poll_all(&[&n.alice, &n.bob, &n.carol, &erin]).await;
    assert_eq!(erin.networks().await.len(), 1);
    assert_eq!(n.carol.networks().await[0].member_count, 5);
}

// ---------------------------------------------------------------------------------------
// a KeyPackage burned by a bad Welcome (SPEC §3.2, §7.3)
// ---------------------------------------------------------------------------------------

/// The server hands the same KeyPackage of bob's to two claimers: carol, who forges a
/// Welcome with it (rejected, but staging it deleted the private key), then alice, who
/// invites bob to #general for real. Before the fix bob's client skipped the second Welcome
/// silently and alice believed it arrived. Now bob is told, the count is kept, and his
/// stores are refilled.
#[tokio::test]
async fn an_unmatched_welcome_is_reported() {
    let n = setup().await;
    let all = [&n.alice, &n.bob, &n.carol];
    let general = n.alice.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&all).await;
    let nb = BufferId::Network(n.net);
    // One KeyPackage, in every store of bob's: what a server handing it out twice amounts to.
    let (bob_id, dev_store) = {
        let mut e = n.bob.inner.engine.lock().await;
        let me = e.my_member(n.net).unwrap();
        let signer = e.signer(n.net).unwrap();
        let kp = e.t_kp(&signer, e.cred(n.net).unwrap());
        assert!(e.t_drain_kps(n.net, me).await > 0);
        e.t_deposit_kp(n.net, me, kp).await;
        let r = e.net(n.net).unwrap();
        let dev = kdf::kp_device_keys(r.network_secret.as_ref().unwrap(), &me, &r.sig_pub.0);
        (me, dev.mailbox)
    };
    // carol claims it and forges a query Welcome (C1a): bob stages it, which uses the
    // KeyPackage up, then rejects it.
    {
        let mut e = n.carol.inner.engine.lock().await;
        let alice_id = e.t_member(n.net, "alicenick");
        let (s, c) = e.t_forged_cred(alice_id);
        e.t_forge_group_welcome(n.net, &s, c, bob_id, Some(GroupLabel::Query.encode()), None)
            .await;
    }
    poll_ok(&n.bob).await;
    assert_eq!(n.bob.inner.engine.lock().await.net(n.net).unwrap().unmatched_welcomes, 0);
    // alice gets the same KeyPackage and invites bob honestly.
    n.alice.invite(&general, "bobnick").await.unwrap();
    poll_ok(&n.bob).await;
    poll_all(&all).await;
    {
        let mut e = n.bob.inner.engine.lock().await;
        assert_eq!(e.net(n.net).unwrap().unmatched_welcomes, 1);
        let count = e.transport_for_net(n.net).unwrap().kp_count(&dev_store).await.unwrap();
        assert!(count >= KP_LOW, "stores refilled: {count}");
    }
    let notices: Vec<String> = n
        .bob
        .history(&nb, 50)
        .await
        .unwrap()
        .into_iter()
        .filter(|l| l.text.contains("two inviters"))
        .map(|l| l.text)
        .collect();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("1 so far"), "{notices:?}");
    assert!(
        !n.bob.buffers().await.iter().any(|b| b.id == general),
        "the burned Welcome can't open #general"
    );
    assert_eq!(
        n.alice.names(&general).await.unwrap().len(),
        2,
        "alice believes bob is in: his leaf is there, he just can't read it"
    );
}

// ---------------------------------------------------------------------------------------
// /server move: the new URL is checked without showing it the keys
// ---------------------------------------------------------------------------------------

/// What answers at an unverified URL: a rainshadow server that either doesn't know the
/// network (`Unknown`) or predates the key probe (`Old`). Counts what it was shown.
struct Decoy {
    inner: MemTransport,
    old: bool,
    probes: std::sync::atomic::AtomicUsize,
    keys_seen: std::sync::atomic::AtomicUsize,
}

impl Decoy {
    fn new(old: bool) -> Arc<Self> {
        Arc::new(Self {
            inner: MemTransport::new(),
            old,
            probes: Default::default(),
            keys_seen: Default::default(),
        })
    }
    fn probes(&self) -> usize {
        self.probes.load(std::sync::atomic::Ordering::SeqCst)
    }
    fn keys_seen(&self) -> usize {
        self.keys_seen.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl Transport for Decoy {
    async fn info(&self) -> std::result::Result<ServerInfo, TransportError> {
        self.inner.info().await
    }
    async fn create_network(&self, t: &str, h: [u8; 32]) -> std::result::Result<ServerNetId, TransportError> {
        self.inner.create_network(t, h).await
    }
    async fn key_status(&self, n: &ServerNetId, k: &Secret32) -> std::result::Result<rainshadow_proto::api::KeyStatus, TransportError> {
        self.keys_seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.inner.key_status(n, k).await
    }
    async fn key_probe(&self, n: &ServerNetId, p: [u8; 32]) -> std::result::Result<bool, TransportError> {
        self.probes.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if self.old {
            return Err(TransportError::Unsupported);
        }
        self.inner.key_probe(n, p).await
    }
    async fn rotate_key(&self, n: &ServerNetId, k: &Secret32, h: [u8; 32]) -> std::result::Result<(), TransportError> {
        self.inner.rotate_key(n, k, h).await
    }
    async fn register_invite(
        &self,
        n: &ServerNetId,
        k: &Secret32,
        m: &MailboxId,
        h: [u8; 32],
        ttl: u64,
    ) -> std::result::Result<(), TransportError> {
        self.inner.register_invite(n, k, m, h, ttl).await
    }
    async fn revoke_invite(&self, m: &MailboxId, k: &Secret32) -> std::result::Result<(), TransportError> {
        self.inner.revoke_invite(m, k).await
    }
    async fn append(&self, a: &crate::transport::WriteAuth, id: &MailboxId, s: Vec<u8>, c: bool) -> std::result::Result<crate::transport::AppendOutcome, TransportError> {
        self.inner.append(a, id, s, c).await
    }
    async fn fetch(&self, id: &MailboxId, after: u64, limit: u32) -> std::result::Result<FetchPage, TransportError> {
        self.inner.fetch(id, after, limit).await
    }
    async fn put_slot(&self, n: &ServerNetId, k: &Secret32, id: &MailboxId, s: Vec<u8>) -> std::result::Result<(), TransportError> {
        self.inner.put_slot(n, k, id, s).await
    }
    async fn get_slot(&self, id: &MailboxId) -> std::result::Result<Option<Vec<u8>>, TransportError> {
        self.inner.get_slot(id).await
    }
    async fn kp_deposit(&self, n: &ServerNetId, k: &Secret32, id: &MailboxId, s: Vec<Vec<u8>>) -> std::result::Result<u64, TransportError> {
        self.inner.kp_deposit(n, k, id, s).await
    }
    async fn kp_claim(&self, n: &ServerNetId, k: &Secret32, id: &MailboxId) -> std::result::Result<Option<Vec<u8>>, TransportError> {
        self.inner.kp_claim(n, k, id).await
    }
    async fn kp_count(&self, id: &MailboxId) -> std::result::Result<u64, TransportError> {
        self.inner.kp_count(id).await
    }
}

/// `/server move` must prove the new URL is our server before anything else, and the proof
/// must not hand the network's write key to whatever answers there (SPEC §6.7): a server
/// that doesn't know the network sees only a key-probe hash; one too old for the probe is
/// refused outright, and only `--force` falls back to showing it the key.
#[tokio::test]
async fn server_move_never_shows_keys_to_an_unverified_server() {
    let home = Arc::new(MemTransport::new());
    let stranger = Decoy::new(false);
    let old = Decoy::new(true);
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = ClientConfig::new(dir.path().to_path_buf());
    let (h, s, o) = (home.clone(), stranger.clone(), old.clone());
    cfg.transport_factory = Some(Arc::new(move |url: &str| match url {
        "https://stranger.test" => s.clone() as Arc<dyn Transport>,
        "https://old.test" => o.clone(),
        _ => h.clone(),
    }));
    let alice = crate::Client::open(cfg).await.unwrap();
    let from = "http://mem.test:7878";
    alice
        .create_network(&home.creation_link(from), "jpod", "alicenick")
        .await
        .unwrap();

    // A server that doesn't know the network: refused, and it saw a hash, not the key.
    let err = alice.move_server(from, "https://stranger.test", false).await.unwrap_err().to_string();
    assert!(err.contains("doesn't know network jpod"), "{err}");
    assert_eq!((stranger.probes(), stranger.keys_seen()), (1, 0));
    assert_eq!(alice.networks().await[0].server_url, from);

    // A server from before the probe: refused, the key stays home, the error says how to
    // go ahead anyway.
    let err = alice.move_server(from, "https://old.test", false).await.unwrap_err().to_string();
    assert!(err.contains("--force"), "{err}");
    assert_eq!((old.probes(), old.keys_seen()), (1, 0));
    assert_eq!(alice.networks().await[0].server_url, from);

    // --force sends the key, as asked; this server still doesn't know the network.
    let err = alice.move_server(from, "https://old.test", true).await.unwrap_err().to_string();
    assert!(err.contains("doesn't know network jpod"), "{err}");
    assert_eq!((old.probes(), old.keys_seen()), (2, 1));
    assert_eq!(alice.networks().await[0].server_url, from);

    // Our own server at a new URL answers the probe, so the move goes through without a key.
    assert_eq!(alice.move_server(from, "https://home.test", false).await.unwrap(), 1);
    assert_eq!(alice.networks().await[0].server_url, "https://home.test");
}

// ---------------------------------------------------------------------------------------
// at-rest migration: a failed recovery stops further saves
// ---------------------------------------------------------------------------------------

/// SPEC §9.1: turning encryption on fails right after the commit point, and the recovery that
/// follows fails too (disk full, permissions). The running client still holds its old key,
/// so a save would write plaintext beside `migration.json`, and the next open would roll the
/// `.migrating` copies over it. Instead every save is refused until restart, with the reason,
/// and the restart finishes the migration with nothing lost.
#[tokio::test]
async fn a_failed_migration_recovery_blocks_further_saves() {
    let t = Arc::new(MemTransport::new());
    let dir = tempfile::tempdir().unwrap();
    let alice = client(&t, dir.path()).await;
    alice
        .create_network(&t.creation_link("http://mem.test:7878"), "jpod", "alicenick")
        .await
        .unwrap();
    alice.inner.engine.lock().await.cfg.kdf_params = crate::atrest::KdfParams::INSECURE_TEST;
    let state_before = std::fs::read(dir.path().join("state.json")).unwrap();

    crate::atrest::CRASH_AT.with(|c| c.set(Some("after-commit,recover")));
    let err = alice.enable_encryption("correct horse battery").await.unwrap_err().to_string();
    crate::atrest::CRASH_AT.with(|c| c.set(None));
    assert!(err.contains("restart"), "{err}");
    assert!(dir.path().join("migration.json").exists(), "the commit point was passed");

    // Every save is refused, says so, and leaves the disk as the migration left it.
    {
        let mut e = alice.inner.engine.lock().await;
        e.dirty = true;
        let err = e.save().unwrap_err().to_string();
        assert!(err.contains("restart"), "{err}");
    }
    let err = alice.shutdown().await.unwrap_err().to_string();
    assert!(err.contains("restart"), "{err}");
    assert_eq!(std::fs::read(dir.path().join("state.json")).unwrap(), state_before);
    assert!(dir.path().join("migration.json").exists());
    drop(alice);

    // The next open rolls the migration forward: encrypted, with the network.
    assert!(crate::atrest::inspect(dir.path()).unwrap().is_encrypted());
    let key = crate::atrest::unlock(dir.path(), "correct horse battery").unwrap();
    let mut cfg = cfg_with(t.clone(), dir.path());
    cfg.data_key = Some(key);
    let alice = crate::Client::open(cfg).await.unwrap();
    assert!(!dir.path().join("migration.json").exists());
    assert_eq!(alice.networks().await[0].name, "jpod");
    assert!(crate::atrest::is_encrypted(&std::fs::read(dir.path().join("state.json")).unwrap()));
}

// ---------------------------------------------------------------------------------------
// the invite-only lock (SPEC §8.1a)
// ---------------------------------------------------------------------------------------

impl Engine {
    fn t_locked(&self, g: &GroupRef) -> bool {
        invite_locked(self.load_gref(g).unwrap().extensions())
    }

    /// Make my view of the directory stale: as if I hadn't seen the `ChannelUpdate` that
    /// made `gid` invite-only.
    fn t_forget_invite_only(&mut self, net: NetworkId, gid: &[u8]) {
        for m in self.net_mut(net).unwrap().dir_meta.iter_mut().filter(|m| m.group_id == gid) {
            m.invite_only = false;
        }
    }

    /// Commit an update of my leaf in `g` with the capabilities of a client from before the
    /// lock.
    async fn t_pre_lock_leaf(&mut self, g: &GroupRef) {
        self.commit_with(g, |grp, p, s| {
            let caps = Capabilities::builder()
                .extensions(vec![
                    ExtensionType::Unknown(label::EXTENSION_TYPE),
                    ExtensionType::Unknown(label::DEVICES_EXTENSION_TYPE),
                ])
                .build();
            let params = LeafNodeParameters::builder().with_capabilities(caps).build();
            let b = grp.self_update(p, s, params).map_err(mls)?;
            Ok(Some((b.commit().clone(), None)))
        })
        .await
        .unwrap();
    }
}

/// Issue #12. alice makes #general invite-only, which locks the group. bob's client hasn't
/// seen the `ChannelUpdate` and commits: it doesn't republish the GroupInfo, because it
/// merged the lock first. An older client would republish anyway (simulated by putting the
/// current GroupInfo in the slot): carol, who hasn't seen the update either, is refused by
/// her own client from the GroupInfo's lock, and the external commit she forces is rejected
/// by every member, who stay in step. Opened again, the channel takes self-joins.
#[tokio::test]
async fn a_stale_member_commit_does_not_reopen_an_invite_only_channel() {
    let n = setup().await;
    let dave = n.dave().await;
    let link = n.alice.create_invite(n.net).await.unwrap();
    dave.join_network(&link, "davenick").await.unwrap();
    poll_ok(&n.alice).await;
    poll_ok(&dave).await;
    let all = [&n.alice, &n.bob, &n.carol, &dave];
    poll_all(&all).await;
    let ch = n.alice.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&all).await;
    n.bob.join_channel(n.net, "#general").await.unwrap();
    poll_all(&all).await;
    n.alice.set_channel_invite_only(&ch, true).await.unwrap();
    poll_all(&all).await;
    let g = GroupRef::from_buffer(&ch).unwrap();
    let gid = n.alice.inner.engine.lock().await.t_group_id(&g).unwrap();
    for c in [&n.alice, &n.bob] {
        assert!(c.inner.engine.lock().await.t_locked(&g), "the group carries the lock");
    }

    let slot_before = {
        let mut e = n.alice.inner.engine.lock().await;
        join_slot_epoch(&mut e, n.net, &gid).await
    };
    {
        let mut e = n.bob.inner.engine.lock().await;
        e.t_forget_invite_only(n.net, &gid);
        let epoch = e.load_gref(&g).unwrap().epoch().as_u64();
        e.refresh_leaf(&g).await.unwrap();
        assert_eq!(e.load_gref(&g).unwrap().epoch().as_u64(), epoch + 1, "bob committed");
        assert_eq!(join_slot_epoch(&mut e, n.net, &gid).await, slot_before, "bob republished");
        // What an older client does after its commit: publish the current GroupInfo.
        let (gi, _) = e.t_group_info(n.net, &gid);
        e.t_put_join_info(n.net, &gid, gi).await;
    }
    {
        let mut e = n.carol.inner.engine.lock().await;
        e.t_forget_invite_only(n.net, &gid);
        let err = e.join_channel(n.net, "#general").await.unwrap_err().to_string();
        assert!(err.contains("invite-only"), "{err}");
        assert!(e.resolve_channel(n.net, "#general").is_err(), "carol isn't in it");
    }
    let carol_id = {
        let mut e = n.carol.inner.engine.lock().await;
        let signer = e.signer(n.net).unwrap();
        let cred = e.cred(n.net).unwrap();
        let (mut grp, keys) = e.t_external_join(n.net, "#general", &signer, cred).await;
        e.t_send_in(
            n.net,
            &mut grp,
            &signer,
            keys,
            AppBody::Privmsg { text: "zq sneaked in".into(), reply_to: None },
        )
        .await;
        e.my_member(n.net).unwrap()
    };
    poll_all(&all).await;
    let mut epochs = Vec::new();
    for c in [&n.alice, &n.bob] {
        let e = c.inner.engine.lock().await;
        assert_eq!(e.t_member_count_with(&g, &carol_id), 0, "carol got in");
        epochs.push(e.load_gref(&g).unwrap().epoch().as_u64());
    }
    assert_eq!(epochs[0], epochs[1], "alice and bob forked");
    for c in [&n.alice, &n.bob] {
        let h = c.history(&ch, 50).await.unwrap();
        assert!(!h.iter().any(|l| l.text.contains("zq sneaked")), "{h:?}");
    }

    n.alice.set_channel_invite_only(&ch, false).await.unwrap();
    poll_all(&all).await;
    for c in [&n.alice, &n.bob] {
        assert!(!c.inner.engine.lock().await.t_locked(&g), "the lock was lifted");
    }
    dave.join_channel(n.net, "#general").await.unwrap();
    poll_all(&all).await;
    let dave_id = dave.inner.engine.lock().await.my_member(n.net).unwrap();
    for c in [&n.alice, &n.bob] {
        assert_eq!(c.inner.engine.lock().await.t_member_count_with(&g, &dave_id), 1);
    }
}

/// bob's leaf in #general is from a client before the lock. alice's `/mode invite` can't
/// lock the group yet and says so; bob's client refreshes its leaf on the next poll and
/// alice's then sets the lock. Invited to the locked channel, carol's KeyPackage from
/// before the lock is refused with a clear error; a current one gets her in.
#[tokio::test]
async fn the_invite_only_lock_waits_for_leaves_that_predate_it() {
    let n = setup().await;
    let all = [&n.alice, &n.bob, &n.carol];
    let ch = n.alice.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&all).await;
    n.bob.join_channel(n.net, "#general").await.unwrap();
    poll_all(&all).await;
    let g = GroupRef::from_buffer(&ch).unwrap();
    n.bob.inner.engine.lock().await.t_pre_lock_leaf(&g).await;
    poll_all(&all).await;

    n.alice.set_channel_invite_only(&ch, true).await.unwrap();
    assert!(!n.alice.inner.engine.lock().await.t_locked(&g));
    let h = n.alice.history(&ch, 50).await.unwrap();
    assert!(
        h.iter().any(|l| l.text.contains("not locked yet") && l.text.contains("bobnick")),
        "{h:?}"
    );
    assert!(n.alice.list_channels(n.net).await.unwrap()[0].invite_only);
    poll_all(&all).await;
    for c in [&n.alice, &n.bob] {
        assert!(c.inner.engine.lock().await.t_locked(&g), "locked once bob refreshed");
    }

    let carol_id = n.carol.inner.engine.lock().await.my_member(n.net).unwrap();
    let old_kp = {
        let e = n.carol.inner.engine.lock().await;
        let signer = e.signer(n.net).unwrap();
        let cred = e.cred(n.net).unwrap();
        e.t_old_kp(&signer, cred)
    };
    {
        let mut e = n.alice.inner.engine.lock().await;
        e.t_drain_kps(n.net, carol_id).await;
        e.t_deposit_kp(n.net, carol_id, old_kp).await;
    }
    let err = n.alice.invite(&ch, "carolnick").await.unwrap_err().to_string();
    assert!(err.contains("predates the lock"), "{err}");
    n.carol
        .inner
        .engine
        .lock()
        .await
        .deposit_device_kps(n.net, 2, false)
        .await
        .unwrap();
    n.alice.invite(&ch, "carolnick").await.unwrap();
    poll_all(&all).await;
    assert_eq!(n.alice.inner.engine.lock().await.t_member_count_with(&g, &carol_id), 1);
    assert!(n.carol.inner.engine.lock().await.t_locked(&g));
}
