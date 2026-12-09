//! Adversarial tests (security review, phase 4). Each test plays a malicious network member
//! (or someone holding a leaked invite link) by driving a client's engine internals directly,
//! then checks that honest clients are not fooled. These are child-module tests of `engine`
//! so they can reach private state (provider, network secret, mailbox cursors).

use std::path::Path;

use openmls::prelude::{LeafNodeParameters, NewSignerBundle};

use super::*;
use crate::transport::{FetchPage, MemTransport};

// ---------------------------------------------------------------------------------------
// harness
// ---------------------------------------------------------------------------------------

fn cfg_with(t: Arc<dyn Transport>, dir: &Path) -> ClientConfig {
    let mut c = ClientConfig::new(dir.to_path_buf());
    c.transport_factory = Some(Arc::new(move |_url: &str, _tok: &str| t.clone()));
    c
}

async fn client(t: &Arc<MemTransport>, dir: &Path) -> crate::Client {
    crate::Client::open(cfg_with(t.clone(), dir)).await.unwrap()
}

/// Poll everyone a few rounds. Errors are allowed (attacks provoke them).
async fn poll_all(cs: &[&crate::Client]) {
    for _ in 0..3 {
        for c in cs {
            c.poll_once().await.unwrap();
        }
    }
}

struct Net {
    t: Arc<MemTransport>,
    dirs: Vec<tempfile::TempDir>,
    alice: crate::Client,
    bob: crate::Client,
    carol: crate::Client,
    net: NetworkId,
}

/// alice (op) creates "fnet-network" and invites bob and carol (carol is the attacker in
/// most tests: a legitimate, non-op network member).
async fn setup() -> Net {
    let t = Arc::new(MemTransport::new());
    let dirs: Vec<tempfile::TempDir> = (0..4).map(|_| tempfile::tempdir().unwrap()).collect();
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
        c.join_network(&link, nick).await.unwrap();
        alice.poll_once().await.unwrap();
        c.poll_once().await.unwrap();
    }
    poll_all(&[&alice, &bob, &carol]).await;
    Net {
        t,
        dirs,
        alice,
        bob,
        carol,
        net,
    }
}

impl Net {
    async fn dave(&self) -> crate::Client {
        client(&self.t, self.dirs[3].path()).await
    }
}

fn chan(net: NetworkId, name: &str) -> BufferId {
    BufferId::Channel {
        network: net,
        name: name.to_string(),
    }
}

// ---------------------------------------------------------------------------------------
// evil toolbox (test-only engine methods)
// ---------------------------------------------------------------------------------------

impl Engine {
    fn t_member(&self, net: NetworkId, nick: &str) -> MemberId {
        self.member_by_nick(net, nick).unwrap()
    }

    fn t_secret(&self, net: NetworkId) -> Secret32 {
        self.net(net).unwrap().network_secret.unwrap()
    }

    /// A fresh signature key plus a credential that *claims* `claimed` as its member ID.
    fn t_forged_cred(&self, claimed: MemberId) -> (SignatureKeyPair, CredentialWithKey) {
        let s = SignatureKeyPair::new(SignatureScheme::ED25519).unwrap();
        s.store(self.provider.storage()).unwrap();
        let c = CredentialWithKey {
            credential: BasicCredential::new(claimed.0.to_vec()).into(),
            signature_key: s.public().into(),
        };
        (s, c)
    }

    fn t_kp(&self, signer: &SignatureKeyPair, cred: CredentialWithKey) -> Vec<u8> {
        let b = KeyPackage::builder()
            .build(CS, &self.provider, signer, cred)
            .unwrap();
        to_bytes(&MlsMessageOut::from(b.key_package().clone())).unwrap()
    }

    /// Claim (and discard) every key package in `victim`'s store.
    async fn t_drain_kps(&mut self, net: NetworkId, victim: MemberId) -> usize {
        let k = kdf::kp_keys(&self.t_secret(net), &victim);
        let t = self.transport_for_net(net).unwrap();
        let mut n = 0;
        while t.kp_claim(&k.mailbox).await.unwrap().is_some() {
            n += 1;
        }
        n
    }

    async fn t_deposit_kp(&mut self, net: NetworkId, victim: MemberId, kp: Vec<u8>) {
        let k = kdf::kp_keys(&self.t_secret(net), &victim);
        let t = self.transport_for_net(net).unwrap();
        let sealed = seal::seal(&k.seal, &k.mailbox, &Payload::KeyPackage(kp)).unwrap();
        t.kp_deposit(&k.mailbox, vec![sealed]).await.unwrap();
    }

    /// Claim one KP from `target`'s store without any identity checks.
    async fn t_claim_raw(&mut self, net: NetworkId, target: MemberId) -> KeyPackage {
        let k = kdf::kp_keys(&self.t_secret(net), &target);
        let t = self.transport_for_net(net).unwrap();
        let sealed = t.kp_claim(&k.mailbox).await.unwrap().unwrap();
        let Payload::KeyPackage(b) = seal::open(&k.seal, &k.mailbox, &sealed).unwrap() else {
            panic!("not a kp")
        };
        self.parse_kp(&b).unwrap()
    }

    /// New MLS group owned by (signer, cred), optionally with a chosen group ID / suite.
    fn t_group(
        &self,
        signer: &SignatureKeyPair,
        cred: CredentialWithKey,
        gid: Option<Vec<u8>>,
        cs: Ciphersuite,
    ) -> MlsGroup {
        let gid = gid.unwrap_or_else(|| MemberId::random().0.to_vec());
        let cfg = MlsGroupCreateConfig::builder()
            .ciphersuite(cs)
            .wire_format_policy(PURE_CIPHERTEXT_WIRE_FORMAT_POLICY)
            .use_ratchet_tree_extension(true)
            .build();
        MlsGroup::new_with_group_id(&self.provider, signer, &cfg, GroupId::from_slice(&gid), cred)
            .unwrap()
    }

    /// Build a group as (signer, cred), add `target` with one of their KPs, and drop the
    /// Welcome into their inbox labelled `kind`.
    async fn t_forge_group_welcome(
        &mut self,
        net: NetworkId,
        signer: &SignatureKeyPair,
        cred: CredentialWithKey,
        target: MemberId,
        kind: GroupKind,
        gid: Option<Vec<u8>>,
    ) -> MlsGroup {
        let kp = self.t_claim_raw(net, target).await;
        let mut g = self.t_group(signer, cred, gid, CS);
        let (_c, w, _) = g
            .add_members(&self.provider, signer, std::slice::from_ref(&kp))
            .unwrap();
        g.merge_pending_commit(&self.provider).unwrap();
        self.deliver_welcome(net, target, &w, kind).await.unwrap();
        g
    }

    /// External-join an open channel from the directory as (signer, cred).
    async fn t_external_join(
        &mut self,
        net: NetworkId,
        name: &str,
        signer: &SignatureKeyPair,
        cred: CredentialWithKey,
    ) -> (MlsGroup, MailboxKeys) {
        let ann = self
            .net(net)
            .unwrap()
            .directory
            .iter()
            .find(|c| c.name == name)
            .cloned()
            .unwrap();
        let t = self.transport_for_net(net).unwrap();
        let k = kdf::join_keys(&ann.join_secret);
        let sealed = t.get_slot(&k.mailbox).await.unwrap().unwrap();
        let Payload::JoinInfo {
            group_info,
            epoch_mailbox,
            epoch_seal,
            ..
        } = seal::open(&k.seal, &k.mailbox, &sealed).unwrap()
        else {
            panic!("join slot")
        };
        let MlsMessageBodyIn::GroupInfo(vgi) = parse_msg(&group_info).unwrap().extract() else {
            panic!("gi")
        };
        let (group, bundle) = MlsGroup::external_commit_builder()
            .with_config(join_config())
            .build_group(&self.provider, vgi, cred)
            .unwrap()
            .load_psks(self.provider.storage())
            .unwrap()
            .build(self.provider.rand(), self.provider.crypto(), signer, |_| true)
            .unwrap()
            .finalize(&self.provider)
            .unwrap();
        let (commit, _, _) = bundle.into_contents();
        let p = Payload::Mls(to_bytes(&commit).unwrap());
        t.append(&epoch_mailbox, seal::seal(&epoch_seal, &epoch_mailbox, &p).unwrap(), true)
            .await
            .unwrap();
        let keys = epoch_keys(&group, &self.provider).unwrap();
        (group, keys)
    }

    /// Send an app message from a hand-held group.
    async fn t_send_in(
        &mut self,
        net: NetworkId,
        group: &mut MlsGroup,
        signer: &SignatureKeyPair,
        keys: MailboxKeys,
        body: AppBody,
    ) {
        let t = self.transport_for_net(net).unwrap();
        let bytes = AppMessage::new(body).encode();
        let out = group.create_message(&self.provider, signer, &bytes).unwrap();
        let p = Payload::Mls(to_bytes(&out).unwrap());
        t.append(&keys.mailbox, seal::seal(&keys.seal, &keys.mailbox, &p).unwrap(), false)
            .await
            .unwrap();
    }

    /// Append raw bytes (sealed or not) to a group's current epoch mailbox.
    async fn t_append_raw(&mut self, g: &GroupRef, bytes: Vec<u8>, commit: bool) {
        let rec = self.grec(g).unwrap().clone();
        let t = self.transport_for_net(g.net()).unwrap();
        t.append(&rec.cur.mailbox, bytes, commit).await.unwrap();
    }

    fn t_group_id(&self, g: &GroupRef) -> Option<Vec<u8>> {
        self.grec(g).ok().map(|r| r.group_id.0.clone())
    }

    fn t_member_count_with(&self, g: &GroupRef, m: &MemberId) -> usize {
        member_ids(&self.load_gref(g).unwrap())
            .iter()
            .filter(|x| *x == m)
            .count()
    }
}

// ---------------------------------------------------------------------------------------
// C1 + H5: identity binding
// ---------------------------------------------------------------------------------------

/// C1a: carol forges a query Welcome claiming to be alice (alice's member ID, carol's key).
#[tokio::test]
async fn c1a_forged_query_welcome_is_rejected() {
    let n = setup().await;
    let (alice_id, bob_id) = {
        let mut e = n.carol.inner.engine.lock().await;
        let a = e.t_member(n.net, "alicenick");
        let b = e.t_member(n.net, "bobnick");
        let (s, c) = e.t_forged_cred(a);
        e.t_forge_group_welcome(n.net, &s, c, b, GroupKind::Query, None)
            .await;
        (a, b)
    };
    let _ = bob_id;
    n.bob.poll_once().await.unwrap();
    let q = BufferId::Query {
        network: n.net,
        peer: alice_id,
    };
    assert!(
        !n.bob.buffers().await.iter().any(|b| b.id == q),
        "bob accepted a query Welcome forged by carol in alice's name"
    );
}

/// C1a: an established query must not be replaced by a later Welcome (forged, low group ID).
#[tokio::test]
async fn c1a_existing_query_is_not_replaced() {
    let n = setup().await;
    n.alice.open_query(n.net, "bobnick").await.unwrap();
    poll_all(&[&n.alice, &n.bob]).await;
    let alice_id = n.alice.networks().await[0].my_member;
    let qref = GroupRef::Query(n.net, alice_id);
    let before = n.bob.inner.engine.lock().await.t_group_id(&qref).unwrap();
    {
        let mut e = n.carol.inner.engine.lock().await;
        let b = e.t_member(n.net, "bobnick");
        let (s, c) = e.t_forged_cred(alice_id);
        e.t_forge_group_welcome(n.net, &s, c, b, GroupKind::Query, Some(vec![0u8; 16]))
            .await;
    }
    n.bob.poll_once().await.unwrap();
    let after = n.bob.inner.engine.lock().await.t_group_id(&qref).unwrap();
    assert_eq!(before, after, "bob's query with alice was replaced");
    let qb = BufferId::Query {
        network: n.net,
        peer: n.bob.networks().await[0].my_member,
    };
    n.alice.send(&qb, "still me", None).await.unwrap();
    poll_all(&[&n.alice, &n.bob]).await;
    let qa = BufferId::Query {
        network: n.net,
        peer: alice_id,
    };
    let h = n.bob.history(&qa, 50).await.unwrap();
    assert!(h.iter().any(|l| l.text == "still me"), "{h:?}");
}

/// C1b: carol drains alice's KP store and plants a KP with alice's member ID but carol's key.
#[tokio::test]
async fn c1b_forged_key_package_is_rejected() {
    let n = setup().await;
    let ch = n.bob.create_channel(n.net, "#secret", true).await.unwrap();
    {
        let mut e = n.carol.inner.engine.lock().await;
        let a = e.t_member(n.net, "alicenick");
        assert!(e.t_drain_kps(n.net, a).await > 0);
        let (s, c) = e.t_forged_cred(a);
        let kp = e.t_kp(&s, c);
        e.t_deposit_kp(n.net, a, kp).await;
    }
    let r = n.bob.invite(&ch, "alicenick").await;
    assert!(r.is_err(), "bob invited a forged 'alice' key package into a +i channel");
}

/// C1c: carol external-joins an open channel claiming alice's member ID and speaks as her.
#[tokio::test]
async fn c1c_external_join_impersonation_is_rejected() {
    let n = setup().await;
    let ch = n.bob.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let alice_id = n.alice.networks().await[0].my_member;
    {
        let mut e = n.carol.inner.engine.lock().await;
        let (s, c) = e.t_forged_cred(alice_id);
        let (mut g, keys) = e.t_external_join(n.net, "#general", &s, c).await;
        e.t_send_in(
            n.net,
            &mut g,
            &s,
            keys,
            AppBody::Privmsg {
                text: "hi, alice here".into(),
                reply_to: None,
            },
        )
        .await;
    }
    n.bob.poll_once().await.unwrap();
    let names = n.bob.names(&ch).await.unwrap();
    assert!(
        !names.iter().any(|m| m.id == alice_id),
        "impostor accepted into the channel as alice: {names:?}"
    );
    let h = n.bob.history(&ch, 50).await.unwrap();
    assert!(!h.iter().any(|l| l.text == "hi, alice here"), "{h:?}");
}

/// H5: someone holding an invite link asks to join with alice's (an op's) member ID.
#[tokio::test]
async fn h5_duplicate_member_id_via_invite_is_rejected() {
    let n = setup().await;
    let link = n.alice.create_invite(n.net).await.unwrap();
    {
        let mut e = n.carol.inner.engine.lock().await;
        let a = e.t_member(n.net, "alicenick");
        let (s, c) = e.t_forged_cred(a);
        let kp = e.t_kp(&s, c);
        let l = InviteLink::parse(&link).unwrap();
        let k = kdf::invite_keys(&l.invite_secret);
        let p = Payload::JoinRequest {
            key_package: kp,
            nick: "alicenick".into(),
        };
        let t = e.transport_for_net(n.net).unwrap();
        t.append(&k.mailbox, seal::seal(&k.seal, &k.mailbox, &p).unwrap(), false)
            .await
            .unwrap();
    }
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let alice_id = n.alice.networks().await[0].my_member;
    for c in [&n.alice, &n.bob] {
        let e = c.inner.engine.lock().await;
        assert_eq!(
            e.t_member_count_with(&GroupRef::Network(n.net), &alice_id),
            1,
            "a second leaf with alice's member ID was added to the network"
        );
    }
}

/// C1d: bob rewrites his own network leaf (UpdatePath) to claim alice's member ID.
#[tokio::test]
async fn c1d_credential_switch_by_update_is_rejected() {
    let n = setup().await;
    let alice_id = n.alice.networks().await[0].my_member;
    {
        let mut e = n.bob.inner.engine.lock().await;
        let g = GroupRef::Network(n.net);
        e.sync_group(&g).await.unwrap();
        let (ns, nc) = e.t_forged_cred(alice_id);
        let old = e.signer(n.net).unwrap();
        let rec = e.grec(&g).unwrap().clone();
        let mut grp = e.load_group(&rec.group_id.0).unwrap();
        let bundle = grp
            .self_update_with_new_signer(
                &e.provider,
                &old,
                NewSignerBundle {
                    signer: &ns,
                    credential_with_key: nc,
                },
                LeafNodeParameters::builder().build(),
            )
            .unwrap();
        let commit = to_bytes(bundle.commit()).unwrap();
        e.t_append_raw(
            &g,
            seal::seal(&rec.cur.seal, &rec.cur.mailbox, &Payload::Mls(commit)).unwrap(),
            true,
        )
        .await;
    }
    n.carol.poll_once().await.unwrap();
    let e = n.carol.inner.engine.lock().await;
    assert_eq!(
        e.t_member_count_with(&GroupRef::Network(n.net), &alice_id),
        1,
        "bob's leaf now also claims alice's member ID"
    );
}

// ---------------------------------------------------------------------------------------
// C2 + H1: commit authorization
// ---------------------------------------------------------------------------------------

/// H1: a non-op member commits an Add of a sock puppet straight into the network group.
#[tokio::test]
async fn h1_non_op_cannot_add_to_network() {
    let n = setup().await;
    {
        let mut e = n.carol.inner.engine.lock().await;
        let (s, c) = e.t_forged_cred(MemberId::random());
        let kpb = KeyPackage::builder()
            .build(CS, &e.provider, &s, c)
            .unwrap()
            .key_package()
            .clone();
        // Built by hand: carol's own client would refuse to send it.
        let g = GroupRef::Network(n.net);
        e.sync_group(&g).await.unwrap();
        let rec = e.grec(&g).unwrap().clone();
        let mut grp = e.load_group(&rec.group_id.0).unwrap();
        let signer = e.signer(n.net).unwrap();
        let (c, _w, _) = grp
            .add_members(&e.provider, &signer, std::slice::from_ref(&kpb))
            .unwrap();
        let sealed =
            seal::seal(&rec.cur.seal, &rec.cur.mailbox, &Payload::Mls(to_bytes(&c).unwrap()))
                .unwrap();
        e.t_append_raw(&g, sealed, true).await;
        // carol's own client also refuses it, once it's no longer pending.
        assert!(
            e.commit_with(&g, |g, p, sg| {
                g.clear_pending_commit(p.storage()).map_err(mls)?;
                let (c, w, _) = g.add_members(p, sg, std::slice::from_ref(&kpb)).map_err(mls)?;
                Ok(Some((c, Some(w))))
            })
            .await
            .is_err()
        );
    }
    poll_all(&[&n.alice, &n.bob]).await;
    assert_eq!(n.alice.networks().await[0].member_count, 3);
    assert_eq!(n.bob.networks().await[0].member_count, 3);
}

/// H1: a non-op member proposes removing alice; honest clients must not auto-commit it.
#[tokio::test]
async fn h1_foreign_remove_proposal_is_not_committed() {
    let n = setup().await;
    {
        let mut e = n.carol.inner.engine.lock().await;
        let g = GroupRef::Network(n.net);
        e.sync_group(&g).await.unwrap();
        let a = e.t_member(n.net, "alicenick");
        let rec = e.grec(&g).unwrap().clone();
        let mut grp = e.load_group(&rec.group_id.0).unwrap();
        let idx = leaf_of(&grp, &a).unwrap();
        let signer = e.signer(n.net).unwrap();
        let (prop, _) = grp.propose_remove_member(&e.provider, &signer, idx).unwrap();
        e.t_append_raw(
            &g,
            seal::seal(&rec.cur.seal, &rec.cur.mailbox, &Payload::Mls(to_bytes(&prop).unwrap()))
                .unwrap(),
            false,
        )
        .await;
    }
    poll_all(&[&n.bob, &n.alice]).await;
    assert_eq!(n.bob.networks().await[0].member_count, 3, "alice was kicked");
    assert_eq!(n.alice.networks().await[0].member_count, 3, "alice was kicked");
}

// ---------------------------------------------------------------------------------------
// H2: first valid commit wins
// ---------------------------------------------------------------------------------------

/// H2: carol squats the channel's commit slot with junk; bob can still commit (invite).
#[tokio::test]
async fn h2_squatted_commit_slot_does_not_freeze_member_commits() {
    let n = setup().await;
    let ch = n.bob.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    n.carol.join_channel(n.net, "#general").await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    {
        let mut e = n.carol.inner.engine.lock().await;
        let g = GroupRef::Channel(n.net, "#general".into());
        let rec = e.grec(&g).unwrap().clone();
        let junk = seal::seal(
            &rec.cur.seal,
            &rec.cur.mailbox,
            &Payload::Mls(vec![0x00, 0x01, 0x02, 0x03]),
        )
        .unwrap();
        e.t_append_raw(&g, junk, true).await;
    }
    n.bob.invite(&ch, "alicenick").await.expect("invite despite squatted slot");
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let names: Vec<String> = n.alice.names(&ch).await.unwrap().into_iter().map(|m| m.nick).collect();
    assert!(names.contains(&"alicenick".to_string()), "{names:?}");
    // carol, who squatted, is still in sync
    n.bob.send(&ch, "after squat", None).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let h = n.carol.history(&ch, 50).await.unwrap();
    assert!(h.iter().any(|l| l.text == "after squat"), "{h:?}");
}

/// H2: junk in the commit slot must not block an external join either.
#[tokio::test]
async fn h2_squatted_commit_slot_does_not_block_external_join() {
    let n = setup().await;
    let ch = n.bob.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    {
        let mut e = n.bob.inner.engine.lock().await;
        let g = GroupRef::Channel(n.net, "#general".into());
        e.t_append_raw(&g, b"not even sealed".to_vec(), true).await;
    }
    n.alice
        .join_channel(n.net, "#general")
        .await
        .expect("join despite squatted slot");
    poll_all(&[&n.alice, &n.bob]).await;
    n.alice.send(&ch, "made it", None).await.unwrap();
    poll_all(&[&n.alice, &n.bob]).await;
    let h = n.bob.history(&ch, 50).await.unwrap();
    assert!(h.iter().any(|l| l.text == "made it"), "{h:?}");
}

// ---------------------------------------------------------------------------------------
// H3: snapshot only from the inviter
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn h3_snapshot_only_from_inviter() {
    let n = setup().await;
    let dave = n.dave().await;
    let link = n.alice.create_invite(n.net).await.unwrap();
    dave.join_network(&link, "davenick").await.unwrap();
    n.alice.inner.engine.lock().await.t_skip_snapshot = true;
    n.alice.poll_once().await.unwrap(); // adds dave, no snapshot yet
    n.carol.poll_once().await.unwrap(); // carol sees the add
    {
        let mut e = n.carol.inner.engine.lock().await;
        let me = e.my_member(n.net).unwrap();
        let mut snap = e.snapshot(n.net).unwrap();
        snap.network_name = "pwned".into();
        snap.network_secret = Secret32::random();
        snap.ops = vec![me];
        e.send_app(&GroupRef::Network(n.net), AppBody::StateSnapshot(snap))
            .await
            .unwrap();
    }
    {
        let mut e = n.alice.inner.engine.lock().await;
        let snap = e.snapshot(n.net).unwrap();
        e.send_app(&GroupRef::Network(n.net), AppBody::StateSnapshot(snap))
            .await
            .unwrap();
    }
    dave.poll_once().await.unwrap();
    dave.poll_once().await.unwrap();
    let nets = dave.networks().await;
    assert_eq!(nets.len(), 1);
    assert_eq!(nets[0].name, "fnet-network", "dave took carol's forged snapshot");
    let ops: Vec<String> = dave
        .names(&BufferId::Network(n.net))
        .await
        .unwrap()
        .into_iter()
        .filter(|m| m.op)
        .map(|m| m.nick)
        .collect();
    assert_eq!(ops, vec!["alicenick".to_string()]);
}

// ---------------------------------------------------------------------------------------
// H4 + M3: channels bound to their MLS group (and the ciphersuite)
// ---------------------------------------------------------------------------------------

/// Overwrite an open channel's join slot with GroupInfo of a group carol controls.
async fn plant_fake_join_info(e: &mut Engine, net: NetworkId, name: &str, gid: Option<Vec<u8>>, cs: Ciphersuite) {
    let signer = e.signer(net).unwrap();
    let cred = e.cred(net).unwrap();
    let g = e.t_group(&signer, cred, gid, cs);
    let gi = g.export_group_info(e.provider.crypto(), &signer, true).unwrap();
    let ann = e
        .net(net)
        .unwrap()
        .directory
        .iter()
        .find(|c| c.name == name)
        .cloned()
        .unwrap();
    let keys = epoch_keys(&g, &e.provider).unwrap();
    let p = Payload::JoinInfo {
        group_info: to_bytes(&gi).unwrap(),
        epoch: g.epoch().as_u64(),
        epoch_mailbox: keys.mailbox,
        epoch_seal: keys.seal,
    };
    let k = kdf::join_keys(&ann.join_secret);
    let t = e.transport_for_net(net).unwrap();
    t.put_slot(&k.mailbox, seal::seal(&k.seal, &k.mailbox, &p).unwrap())
        .await
        .unwrap();
}

#[tokio::test]
async fn h4_fake_group_info_in_join_slot_is_rejected() {
    let n = setup().await;
    n.bob.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let real = n
        .bob
        .inner
        .engine
        .lock()
        .await
        .t_group_id(&GroupRef::Channel(n.net, "#general".into()))
        .unwrap();
    {
        let mut e = n.carol.inner.engine.lock().await;
        plant_fake_join_info(&mut e, n.net, "#general", None, CS).await;
    }
    let r = n.alice.join_channel(n.net, "#general").await;
    let got = n
        .alice
        .inner
        .engine
        .lock()
        .await
        .t_group_id(&GroupRef::Channel(n.net, "#general".into()));
    assert!(
        r.is_err() || got.as_ref() == Some(&real),
        "alice joined carol's fake #general"
    );
}

#[tokio::test]
async fn m3_classical_ciphersuite_group_info_is_rejected() {
    let n = setup().await;
    n.bob.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let real = n
        .bob
        .inner
        .engine
        .lock()
        .await
        .t_group_id(&GroupRef::Channel(n.net, "#general".into()))
        .unwrap();
    {
        let mut e = n.carol.inner.engine.lock().await;
        plant_fake_join_info(
            &mut e,
            n.net,
            "#general",
            Some(real.clone()),
            Ciphersuite::MLS_128_DHKEMX25519_CHACHA20POLY1305_SHA256_Ed25519,
        )
        .await;
    }
    let r = n.alice.join_channel(n.net, "#general").await;
    assert!(r.is_err(), "alice joined a classical-ciphersuite group");
}

#[tokio::test]
async fn h4_fake_channel_welcome_is_rejected() {
    let n = setup().await;
    n.bob.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let real = n
        .bob
        .inner
        .engine
        .lock()
        .await
        .t_group_id(&GroupRef::Channel(n.net, "#general".into()))
        .unwrap();
    {
        let mut e = n.carol.inner.engine.lock().await;
        let a = e.t_member(n.net, "alicenick");
        let signer = e.signer(n.net).unwrap();
        let cred = e.cred(n.net).unwrap();
        e.t_forge_group_welcome(
            n.net,
            &signer,
            cred,
            a,
            GroupKind::Channel {
                name: "#general".into(),
                invite_only: false,
            },
            None,
        )
        .await;
    }
    n.alice.poll_once().await.unwrap();
    let got = n
        .alice
        .inner
        .engine
        .lock()
        .await
        .t_group_id(&GroupRef::Channel(n.net, "#general".into()));
    assert!(
        got.is_none() || got.as_ref() == Some(&real),
        "alice was put into carol's fake #general"
    );
}

// ---------------------------------------------------------------------------------------
// L1: a bogus JoinAccept must not kill a pending join
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn l1_bogus_join_accept_does_not_abort_join() {
    let n = setup().await;
    let dave = n.dave().await;
    let link = n.alice.create_invite(n.net).await.unwrap();
    dave.join_network(&link, "davenick").await.unwrap();
    {
        // carol holds the (leaked) link: she reads dave's request and answers first.
        let mut e = n.carol.inner.engine.lock().await;
        let l = InviteLink::parse(&link).unwrap();
        let k = kdf::invite_keys(&l.invite_secret);
        let t = e.transport_for_net(n.net).unwrap();
        let page = t.fetch(&k.mailbox, 0, 10).await.unwrap();
        let Payload::JoinRequest { key_package, .. } =
            seal::open(&k.seal, &k.mailbox, &page.entries[0].sealed).unwrap()
        else {
            panic!("join request")
        };
        let kp = e.parse_kp(&key_package).unwrap();
        let signer = e.signer(n.net).unwrap();
        let cred = e.cred(n.net).unwrap();
        let mut g = e.t_group(&signer, cred, None, CS);
        let (_c, w, _) = g
            .add_members(&e.provider, &signer, std::slice::from_ref(&kp))
            .unwrap();
        let p = Payload::JoinAccept {
            welcome: to_bytes(&w).unwrap(),
        };
        t.append(&k.mailbox, seal::seal(&k.seal, &k.mailbox, &p).unwrap(), false)
            .await
            .unwrap();
    }
    dave.poll_once().await.unwrap(); // sees carol's bogus accept first
    n.alice.poll_once().await.unwrap(); // the real inviter accepts
    dave.poll_once().await.unwrap();
    dave.poll_once().await.unwrap();
    let nets = dave.networks().await;
    assert_eq!(nets.len(), 1, "dave's join was aborted by a bogus JoinAccept");
    assert_eq!(nets[0].name, "fnet-network");
}

// ---------------------------------------------------------------------------------------
// L3: remote string caps
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn l3_oversized_remote_strings_are_dropped() {
    let n = setup().await;
    let ch = n.bob.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    n.carol.join_channel(n.net, "#general").await.unwrap();
    let id = n.bob.send(&ch, "react to me", None).await.unwrap();
    poll_all(&[&n.bob, &n.carol]).await;
    {
        let mut e = n.carol.inner.engine.lock().await;
        let g = GroupRef::Channel(n.net, "#general".into());
        e.send_app(
            &g,
            AppBody::Privmsg {
                text: "x".repeat(200_000),
                reply_to: None,
            },
        )
        .await
        .unwrap();
        e.send_app(
            &g,
            AppBody::Reaction {
                target: id,
                emoji: "y".repeat(10_000),
                remove: false,
            },
        )
        .await
        .unwrap();
        e.send_app(
            &g,
            AppBody::Part {
                reason: Some("z".repeat(50_000)),
            },
        )
        .await
        .unwrap();
    }
    n.bob.poll_once().await.unwrap();
    let h = n.bob.history(&ch, 100).await.unwrap();
    for l in &h {
        assert!(l.text.len() <= 8192, "oversized line stored ({} bytes)", l.text.len());
        for r in &l.reactions {
            assert!(r.emoji.len() <= 64, "oversized reaction stored");
        }
    }
}

// ---------------------------------------------------------------------------------------
// L4: a malicious server can't spin the client
// ---------------------------------------------------------------------------------------

/// Wraps MemTransport but answers every fetch with an empty page that claims `more`.
struct Spinner(MemTransport);

#[async_trait::async_trait]
impl Transport for Spinner {
    async fn info(&self) -> std::result::Result<rainshadow_proto::api::ServerInfo, crate::transport::TransportError> {
        self.0.info().await
    }
    async fn append(
        &self,
        m: &rainshadow_proto::ids::MailboxId,
        s: Vec<u8>,
        c: bool,
    ) -> std::result::Result<AppendOutcome, crate::transport::TransportError> {
        self.0.append(m, s, c).await
    }
    async fn fetch(
        &self,
        _m: &rainshadow_proto::ids::MailboxId,
        _a: u64,
        _l: u32,
    ) -> std::result::Result<FetchPage, crate::transport::TransportError> {
        tokio::task::yield_now().await;
        Ok(FetchPage {
            entries: vec![],
            more: true,
        })
    }
    async fn put_slot(
        &self,
        m: &rainshadow_proto::ids::MailboxId,
        s: Vec<u8>,
    ) -> std::result::Result<(), crate::transport::TransportError> {
        self.0.put_slot(m, s).await
    }
    async fn get_slot(
        &self,
        m: &rainshadow_proto::ids::MailboxId,
    ) -> std::result::Result<Option<Vec<u8>>, crate::transport::TransportError> {
        self.0.get_slot(m).await
    }
    async fn kp_deposit(
        &self,
        m: &rainshadow_proto::ids::MailboxId,
        s: Vec<Vec<u8>>,
    ) -> std::result::Result<u64, crate::transport::TransportError> {
        self.0.kp_deposit(m, s).await
    }
    async fn kp_claim(
        &self,
        m: &rainshadow_proto::ids::MailboxId,
    ) -> std::result::Result<Option<Vec<u8>>, crate::transport::TransportError> {
        self.0.kp_claim(m).await
    }
    async fn kp_count(
        &self,
        m: &rainshadow_proto::ids::MailboxId,
    ) -> std::result::Result<u64, crate::transport::TransportError> {
        self.0.kp_count(m).await
    }
}

#[tokio::test]
async fn l4_endless_empty_pages_terminate() {
    let dir = tempfile::tempdir().unwrap();
    let t: Arc<dyn Transport> = Arc::new(Spinner(MemTransport::new()));
    let c = crate::Client::open(cfg_with(t, dir.path())).await.unwrap();
    let r = tokio::time::timeout(Duration::from_secs(10), async {
        c.add_server("http://mem.test:7878", "tok").await.unwrap();
        c.create_network(None, "spin", "spinner").await.unwrap();
        c.poll_once().await.unwrap();
    })
    .await;
    assert!(r.is_ok(), "client looped forever on empty `more` pages");
}

// ---------------------------------------------------------------------------------------
// M7: private file permissions
// ---------------------------------------------------------------------------------------

#[cfg(unix)]
#[tokio::test]
async fn m7_state_files_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let n = setup().await;
    let ch = n.bob.create_channel(n.net, "#general", false).await.unwrap();
    n.bob.send(&ch, "hello", None).await.unwrap();
    let dir = n.dirs[1].path();
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(dir), 0o700, "data dir");
    assert_eq!(mode(&dir.join("history")), 0o700, "history dir");
    for f in ["state.json", "openmls.json"] {
        assert_eq!(mode(&dir.join(f)), 0o600, "{f}");
    }
    for f in std::fs::read_dir(dir.join("history")).unwrap() {
        let p = f.unwrap().path();
        assert_eq!(mode(&p), 0o600, "{p:?}");
    }
}

// ---------------------------------------------------------------------------------------
// cosmetic: network join notices name the nick, not the member ID
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn network_join_notice_uses_nick() {
    let n = setup().await;
    let h = n.alice.history(&BufferId::Network(n.net), 100).await.unwrap();
    let notices: Vec<&str> = h
        .iter()
        .filter(|l| l.kind == LineKind::Notice)
        .map(|l| l.text.as_str())
        .collect();
    assert!(
        notices.iter().any(|t| t.starts_with("bobnick has joined")),
        "{notices:?}"
    );
    assert!(
        !notices.iter().any(|t| t.contains(" is bobnick")),
        "join shown by member ID first: {notices:?}"
    );
    let _ = chan(n.net, "#x");
}

/// A line that arrives before its sender's Nick is rendered with a raw member ID. When the
/// Nick lands, the line must be re-sent (LineUpdated) with the nick, not only fixed on
/// reload (G3 bug a).
#[tokio::test]
async fn line_before_nick_is_refreshed_when_nick_arrives() {
    let n = setup().await;
    let mut e = n.alice.inner.engine.lock().await;
    let stranger = MemberId::random();
    let b = BufferId::Network(n.net);
    let reacted = MsgId::random();
    e.push_line(
        &b,
        StoredLine {
            id: Some(MsgId::random()),
            from: Some(stranger),
            nick: short_hex(&stranger),
            ts_ms: 1,
            kind: Kind::Privmsg,
            text: "hi from a latecomer".into(),
            reply_to: None,
            edited: false,
            reactions: vec![],
            mine: false,
            state: Default::default(),
        },
    );
    e.push_line(
        &b,
        StoredLine {
            id: Some(reacted),
            from: None,
            nick: "x".into(),
            ts_ms: 2,
            kind: Kind::Privmsg,
            text: "react to me".into(),
            reply_to: None,
            edited: false,
            reactions: vec![("🪶".into(), vec![stranger])],
            mine: true,
            state: Default::default(),
        },
    );
    let early = e.take_events();
    assert!(
        early.iter().any(|ev| matches!(ev, Event::Line(l) if l.nick == short_hex(&stranger))),
        "precondition: line first shown by member ID: {early:?}"
    );
    e.apply_network_body(n.net, stranger, AppBody::Nick { nick: "latecomer".into() });
    let evs = e.take_events();
    assert!(
        evs.iter().any(|ev| matches!(ev,
            Event::LineUpdated(l) if l.nick == "latecomer" && l.text == "hi from a latecomer")),
        "line not refreshed with the nick: {evs:?}"
    );
    assert!(
        evs.iter().any(|ev| matches!(ev,
            Event::LineUpdated(l) if l.id == Some(reacted)
                && l.reactions.iter().any(|r| r.nicks == vec!["latecomer".to_string()]))),
        "reaction nick not refreshed: {evs:?}"
    );
    // Re-announcing the same nick changes nothing, so nothing is re-sent.
    e.apply_network_body(n.net, stranger, AppBody::Nick { nick: "latecomer".into() });
    assert!(!e.take_events().iter().any(|ev| matches!(ev, Event::LineUpdated(_))));
}
