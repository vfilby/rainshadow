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
    c.transport_factory = Some(Arc::new(move |_url: &str| t.clone()));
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

/// After `new.add_device(link)`: the request reaches the linking device, its confirmation
/// code comes back, and the user types that code on the linking device (SPEC §3.2); then
/// the new device takes its Welcome.
async fn confirm_link(owner: &crate::Client, new: &crate::Client) {
    owner.poll_once().await.unwrap();
    new.poll_once().await.unwrap();
    let code = new
        .pending_joins()
        .await
        .into_iter()
        .find_map(|p| p.link_code)
        .expect("the linking device answered with a code");
    owner.confirm_device_link(&code).await.unwrap();
    new.poll_once().await.unwrap();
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
    let net = alice
        .create_network(&t.creation_link("http://mem.test:7878"), "fnet-network", "alicenick")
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

/// `c`'s buffer for a channel typed as `name` (`#name` or `#name~tag`).
async fn chan(c: &crate::Client, net: NetworkId, name: &str) -> BufferId {
    c.resolve_channel(net, name).await.unwrap()
}

// ---------------------------------------------------------------------------------------
// evil toolbox (test-only engine methods)
// ---------------------------------------------------------------------------------------

impl Engine {
    fn t_member(&self, net: NetworkId, nick: &str) -> MemberId {
        self.member_by_nick(net, nick).unwrap()
    }

    fn t_secret(&self, net: NetworkId) -> Secret32 {
        self.net(net).unwrap().network_secret.clone().unwrap()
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
            .leaf_node_capabilities(capabilities(&[]))
            .build(CS, &self.provider, signer, cred)
            .unwrap();
        to_bytes(&MlsMessageOut::from(b.key_package().clone())).unwrap()
    }

    /// `victim`'s KeyPackage stores, one per device (SPEC §3.2).
    fn t_kp_stores(&self, net: NetworkId, victim: MemberId) -> Vec<rainshadow_proto::kpstore::Store> {
        let secret = self.t_secret(net);
        self.device_keys_of(net, &victim)
            .iter()
            .filter_map(|k| rainshadow_proto::kpstore::Store::derive(&secret, &victim, k))
            .collect()
    }

    /// What a server colluding with a member could do, since only a store's owner deposits:
    /// replace everything in `victim`'s stores (last resorts too) with `copies` copies of
    /// `kp`, naming `inbox` (a random one if `None`). Returns how many KeyPackages were
    /// thrown out.
    fn t_plant_kp(&self, t: &MemTransport, net: NetworkId, victim: MemberId, kp: Vec<u8>, copies: usize, inbox: Option<Secret32>) -> usize {
        let server = self.net(net).unwrap().server_net.unwrap();
        let inbox = inbox.unwrap_or_else(Secret32::random);
        let mut n = 0;
        for s in self.t_kp_stores(net, victim) {
            let p = Payload::OwnedKeyPackage { key_package: kp.clone(), inbox: inbox.clone() };
            let sealed = seal::seal(&s.keys.seal, &s.keys.mailbox, &p).unwrap();
            n += t.plant_kps(&kdf::scoped_id(&server, &s.keys.mailbox), vec![sealed; copies]);
        }
        n
    }

    /// Claim one KP from `target`'s store without any identity checks.
    async fn t_claim_raw(&mut self, net: NetworkId, target: MemberId) -> Claimed {
        let s = self.t_kp_stores(net, target).remove(0);
        let t = self.transport_for_net(net).unwrap();
        let sealed = t.kp_claim(&s.keys.mailbox, Some(&s.claim)).await.unwrap().unwrap();
        let Payload::OwnedKeyPackage { key_package, inbox } = seal::open(&s.keys.seal, &s.keys.mailbox, &sealed).unwrap() else {
            panic!("not a kp")
        };
        Claimed { kp: self.parse_kp(&key_package).unwrap(), member: target, inbox: Some(inbox) }
    }

    /// New MLS group owned by (signer, cred), optionally with a chosen group ID / suite,
    /// labelled `label` (any bytes: a forger may write anything there).
    fn t_group(
        &self,
        signer: &SignatureKeyPair,
        cred: CredentialWithKey,
        gid: Option<Vec<u8>>,
        cs: Ciphersuite,
        label: Option<Vec<u8>>,
    ) -> MlsGroup {
        let gid = gid.unwrap_or_else(|| MemberId::random().0.to_vec());
        let mut b = MlsGroupCreateConfig::builder()
            .ciphersuite(cs)
            .wire_format_policy(PURE_CIPHERTEXT_WIRE_FORMAT_POLICY)
            .use_ratchet_tree_extension(true)
            .capabilities(capabilities(&[]));
        if let Some(l) = label {
            let ext = Extension::Unknown(label::EXTENSION_TYPE, UnknownExtension(l));
            b = b.with_group_context_extensions(Extensions::single(ext).unwrap());
        }
        let cfg = b.build();
        MlsGroup::new_with_group_id(&self.provider, signer, &cfg, GroupId::from_slice(&gid), cred)
            .unwrap()
    }

    /// Build a group as (signer, cred) labelled `label`, add `target` with one of their KPs,
    /// and drop the Welcome into their inbox.
    async fn t_forge_group_welcome(
        &mut self,
        net: NetworkId,
        signer: &SignatureKeyPair,
        cred: CredentialWithKey,
        target: MemberId,
        label: Option<Vec<u8>>,
        gid: Option<Vec<u8>>,
    ) -> MlsGroup {
        let c = self.t_claim_raw(net, target).await;
        let mut g = self.t_group(signer, cred, gid, CS, label);
        let (_c, w, _) = g
            .add_members(&self.provider, signer, std::slice::from_ref(&c.kp))
            .unwrap();
        g.merge_pending_commit(&self.provider).unwrap();
        self.deliver_welcome(net, &[c], &w).await.unwrap();
        g
    }

    /// External-join an open channel from the directory as (signer, cred).
    async fn t_external_join(
        &mut self,
        net: NetworkId,
        name: &str,
        signer: &SignatureKeyPair,
        cred: CredentialWithKey,
    ) -> (MlsGroup, MailboxCursor) {
        let ann = self
            .net(net)
            .unwrap()
            .directory
            .iter()
            .find(|c| c.name == name)
            .cloned()
            .unwrap();
        let t = self.transport_for_net(net).unwrap();
        let k = self.t_join_keys(net, &ann.group_id);
        let sealed = t.get_slot(&k.mailbox).await.unwrap().unwrap();
        let Payload::EpochJoinInfo {
            group_info,
            member_key,
            join_key,
            epoch_seal,
            ..
        } = seal::open(&k.seal, &k.mailbox, &sealed).unwrap()
        else {
            panic!("join slot")
        };
        let writer = EpochWriter::joiner(member_key, join_key);
        let epoch_mailbox = writer.mailbox();
        let MlsMessageBodyIn::GroupInfo(vgi) = parse_msg(&group_info).unwrap().extract() else {
            panic!("gi")
        };
        let (group, bundle) = MlsGroup::external_commit_builder()
            .with_config(join_config())
            .build_group(&self.provider, vgi, cred)
            .unwrap()
            .leaf_node_parameters(
                LeafNodeParameters::builder()
                    .with_capabilities(capabilities(&[]))
                    .build(),
            )
            .load_psks(self.provider.storage())
            .unwrap()
            .build(self.provider.rand(), self.provider.crypto(), signer, |_| true)
            .unwrap()
            .finalize(&self.provider)
            .unwrap();
        let (commit, _, _) = bundle.into_contents();
        let p = Payload::Mls(to_bytes(&commit).unwrap());
        t.append_signed(&writer, seal::seal(&epoch_seal, &epoch_mailbox, &p).unwrap())
            .await
            .unwrap();
        let keys = MailboxCursor::for_epoch(epoch_secret(&group, &self.provider).unwrap());
        (group, keys)
    }

    /// Send an app message from a hand-held group.
    async fn t_send_in(
        &mut self,
        net: NetworkId,
        group: &mut MlsGroup,
        signer: &SignatureKeyPair,
        keys: MailboxCursor,
        body: AppBody,
    ) {
        let t = self.transport_for_net(net).unwrap();
        let bytes = AppMessage::new(body).encode();
        let out = group.create_message(&self.provider, signer, &bytes).unwrap();
        let p = Payload::Mls(to_bytes(&out).unwrap());
        t.append_epoch(&keys, seal::seal(&keys.seal, &keys.mailbox, &p).unwrap())
            .await
            .unwrap();
    }

    /// Append raw bytes (sealed or not) to a group's current epoch mailbox, as a member of
    /// it (signed with the epoch's member key).
    async fn t_append_raw(&mut self, g: &GroupRef, bytes: Vec<u8>) {
        let rec = self.grec(g).unwrap().clone();
        let t = self.transport_for_net(g.net()).unwrap();
        t.append_epoch(&rec.cur, bytes).await.unwrap();
    }

    fn t_group_id(&self, g: &GroupRef) -> Option<Vec<u8>> {
        self.grec(g).ok().map(|r| r.group_id.0.clone())
    }

    /// My channel typed as `name`.
    pub(super) fn t_chan(&self, net: NetworkId, name: &str) -> GroupRef {
        GroupRef::from_buffer(&self.resolve_channel(net, name).unwrap()).unwrap()
    }

    /// Group ID of my channel typed as `name`, if it resolves.
    fn t_chan_gid(&self, net: NetworkId, name: &str) -> Option<Vec<u8>> {
        let b = self.resolve_channel(net, name).ok()?;
        self.t_group_id(&GroupRef::from_buffer(&b).ok()?)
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
        e.t_forge_group_welcome(n.net, &s, c, b, Some(GroupLabel::Query.encode()), None)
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
        let q = Some(GroupLabel::Query.encode());
        e.t_forge_group_welcome(n.net, &s, c, b, q, Some(vec![0u8; 16]))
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
        let e = n.carol.inner.engine.lock().await;
        let a = e.t_member(n.net, "alicenick");
        let (s, c) = e.t_forged_cred(a);
        let kp = e.t_kp(&s, c);
        assert!(e.t_plant_kp(&n.t, n.net, a, kp, 1, None) > 0);
    }
    let r = n.bob.invite(&ch, "alicenick").await;
    assert!(r.is_err(), "bob invited a forged 'alice' key package into a closed channel");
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
        t.append(&k.mailbox, seal::seal(&k.seal, &k.mailbox, &p).unwrap())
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
        e.t_append_raw(&g, sealed).await;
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
        let g = e.t_chan(n.net, "#general");
        let rec = e.grec(&g).unwrap().clone();
        let junk = seal::seal(
            &rec.cur.seal,
            &rec.cur.mailbox,
            &Payload::Mls(vec![0x00, 0x01, 0x02, 0x03]),
        )
        .unwrap();
        e.t_append_raw(&g, junk).await;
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
        let g = e.t_chan(n.net, "#general");
        e.t_append_raw(&g, b"not even sealed".to_vec()).await;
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
    // Labelled as the real channel, so only the group ID / ciphersuite checks can catch it.
    let label = GroupLabel::Channel {
        name: name.into(),
        closed: false,
    };
    let g = e.t_group(&signer, cred, gid, cs, Some(label.encode()));
    let gi = g.export_group_info(e.provider.crypto(), &signer, true).unwrap();
    let ann = e
        .net(net)
        .unwrap()
        .directory
        .iter()
        .find(|c| c.name == name)
        .cloned()
        .unwrap();
    let p = e.t_join_payload(&g, to_bytes(&gi).unwrap());
    let k = e.t_join_keys(net, &ann.group_id);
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
        .t_chan_gid(n.net, "#general")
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
        .t_chan_gid(n.net, "#general");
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
        .t_chan_gid(n.net, "#general")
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
        .t_chan_gid(n.net, "#general")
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
            Some(
                GroupLabel::Channel {
                    name: "#general".into(),
                    closed: false,
                }
                .encode(),
            ),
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
        .t_chan_gid(n.net, "#general");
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
        let t = e.invite_link(&l.server_url(), &l.invite_secret).unwrap();
        let page = t.fetch(&k.mailbox, 0, 10).await.unwrap();
        let Payload::JoinRequest { key_package, .. } =
            seal::open(&k.seal, &k.mailbox, &page.entries[0].sealed).unwrap()
        else {
            panic!("join request")
        };
        let kp = e.parse_kp(&key_package).unwrap();
        let signer = e.signer(n.net).unwrap();
        let cred = e.cred(n.net).unwrap();
        let mut g = e.t_group(&signer, cred, None, CS, None);
        let (_c, w, _) = g
            .add_members(&e.provider, &signer, std::slice::from_ref(&kp))
            .unwrap();
        let p = Payload::JoinAccept {
            welcome: to_bytes(&w).unwrap(),
            network: e.net(n.net).unwrap().server_net.unwrap(),
        };
        t.append(&k.mailbox, seal::seal(&k.seal, &k.mailbox, &p).unwrap())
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
        let g = e.t_chan(n.net, "#general");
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
    async fn info(&self) -> std::result::Result<rainshadow_proto::api::ServerInfo, TransportError> {
        self.0.info().await
    }
    async fn create_network(&self, t: &str, h: [u8; 32]) -> std::result::Result<ServerNetId, TransportError> {
        self.0.create_network(t, h).await
    }
    async fn key_status(&self, n: &ServerNetId, k: &Secret32) -> std::result::Result<rainshadow_proto::api::KeyStatus, TransportError> {
        self.0.key_status(n, k).await
    }
    async fn key_probe(&self, n: &ServerNetId, p: [u8; 32]) -> std::result::Result<bool, TransportError> {
        self.0.key_probe(n, p).await
    }
    async fn rotate_key(&self, n: &ServerNetId, k: &Secret32, h: [u8; 32]) -> std::result::Result<(), TransportError> {
        self.0.rotate_key(n, k, h).await
    }
    async fn register_invite(
        &self,
        n: &ServerNetId,
        k: &Secret32,
        m: &MailboxId,
        h: [u8; 32],
        ttl: u64,
    ) -> std::result::Result<(), TransportError> {
        self.0.register_invite(n, k, m, h, ttl).await
    }
    async fn revoke_invite(&self, m: &MailboxId, k: &Secret32) -> std::result::Result<(), TransportError> {
        self.0.revoke_invite(m, k).await
    }
    async fn append(
        &self,
        a: &crate::transport::WriteAuth,
        m: &MailboxId,
        s: Vec<u8>,
        c: Option<rainshadow_proto::api::EpochSignature>,
    ) -> std::result::Result<AppendOutcome, TransportError> {
        self.0.append(a, m, s, c).await
    }
    async fn fetch(&self, _m: &MailboxId, _a: u64, _l: u32) -> std::result::Result<FetchPage, TransportError> {
        tokio::task::yield_now().await;
        Ok(FetchPage {
            entries: vec![],
            more: true,
        })
    }
    async fn put_slot(&self, n: &ServerNetId, k: &Secret32, m: &MailboxId, s: Vec<u8>) -> std::result::Result<(), TransportError> {
        self.0.put_slot(n, k, m, s).await
    }
    async fn get_slot(&self, m: &MailboxId) -> std::result::Result<Option<Vec<u8>>, TransportError> {
        self.0.get_slot(m).await
    }
    async fn kp_deposit(
        &self,
        n: &ServerNetId,
        k: &Secret32,
        m: &MailboxId,
        s: rainshadow_proto::api::KpDepositRequest,
    ) -> std::result::Result<rainshadow_proto::api::KpCountResponse, TransportError> {
        self.0.kp_deposit(n, k, m, s).await
    }
    async fn kp_claim(&self, n: &ServerNetId, k: &Secret32, m: &MailboxId, tok: Option<&Secret32>) -> std::result::Result<Option<Vec<u8>>, TransportError> {
        self.0.kp_claim(n, k, m, tok).await
    }
    async fn kp_count(&self, cn: &ServerNetId, ck: &Secret32, m: &MailboxId, creq: rainshadow_proto::api::KpCountRequest) -> std::result::Result<rainshadow_proto::api::KpCountResponse, TransportError> {
        self.0.kp_count(cn, ck, m, creq).await
    }
}

#[tokio::test]
async fn l4_endless_empty_pages_terminate() {
    let dir = tempfile::tempdir().unwrap();
    let mem = MemTransport::new();
    let link = mem.creation_link("http://mem.test:7878");
    let t: Arc<dyn Transport> = Arc::new(Spinner(mem));
    let c = crate::Client::open(cfg_with(t, dir.path())).await.unwrap();
    let r = tokio::time::timeout(Duration::from_secs(10), async {
        c.create_network(&link, "spin", "spinner").await.unwrap();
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
            file: None,
            change: None,
            sent_ms: None,
            roster: None,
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
            reactions: vec![("🌊".into(), vec![stranger])],
            mine: true,
            state: Default::default(),
            file: None,
            change: None,
            sent_ms: None,
            roster: None,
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

// ---------------------------------------------------------------------------------------
// M1: closed channels and queries are invisible to the network
// ---------------------------------------------------------------------------------------

const HIDDEN: &str = "#zq-hidden-offshore";
const HIDDEN_TOPIC: &str = "zq hidden topic";
const OPEN: &str = "#zq-open-room";

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// Every file under `dir`, recursively.
fn files_under(dir: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(files_under(&p));
        } else {
            out.push((p.clone(), std::fs::read(&p).unwrap()));
        }
    }
    out
}

/// What someone holding `secret` reads from `member`'s Welcome inbox: (sealed size, payload).
async fn read_welcome_inbox(
    t: &MemTransport,
    net: &ServerNetId,
    secret: &Secret32,
    member: &MemberId,
) -> Vec<(usize, Payload)> {
    read_inbox(t, net, &kdf::welcome_keys(secret, member)).await
}

/// Everything in the inbox `k` (sealed size, payload).
async fn read_inbox(t: &MemTransport, net: &ServerNetId, k: &MailboxKeys) -> Vec<(usize, Payload)> {
    let page = t.fetch(&kdf::scoped_id(net, &k.mailbox), 0, 500).await.unwrap();
    page.entries
        .iter()
        .map(|e| (e.sealed.len(), seal::open(&k.seal, &k.mailbox, &e.sealed).unwrap()))
        .collect()
}

/// M1: alice invites bob to a closed channel, an open channel and a query. carol (a network
/// member who wasn't invited) finds every inbox she can name empty: the Welcomes went to the
/// inbox bob's KeyPackages name, which only their claimer learns (#3). Read there, they are
/// three Welcomes of equal size and nothing else, which neither carol nor dave can decrypt.
/// dave (an ex-member who kept his network secret) finds nothing either: his removal
/// rotated the secret (v3, SPEC §7.4). Nothing either holds mentions the closed channel.
#[tokio::test]
async fn m1_welcome_inboxes_reveal_no_group_label() {
    let n = setup().await;
    let dave = n.dave().await;
    let link = n.alice.create_invite(n.net).await.unwrap();
    dave.join_network(&link, "davenick").await.unwrap();
    poll_all(&[&n.alice, &dave, &n.bob, &n.carol]).await;
    let (dave_secret, members) = {
        let e = dave.inner.engine.lock().await;
        (e.t_secret(n.net), e.network_members(n.net).unwrap())
    };
    assert_eq!(members.len(), 4);
    dave.leave_network(n.net, None).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    assert_eq!(n.alice.networks().await[0].member_count, 3, "dave is out");

    let hidden = n.alice.create_channel(n.net, HIDDEN, true).await.unwrap();
    n.alice.set_topic(&hidden, HIDDEN_TOPIC).await.unwrap();
    n.alice.invite(&hidden, "bobnick").await.unwrap();
    n.alice.send(&hidden, "zq hidden message", None).await.unwrap();
    let open = n.alice.create_channel(n.net, OPEN, false).await.unwrap();
    n.alice.invite(&open, "bobnick").await.unwrap();
    n.alice.open_query(n.net, "bobnick").await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;

    // bob got all three, from the labels inside MLS.
    let bb = n.bob.buffers().await;
    let alice_id = n.alice.networks().await[0].my_member;
    let (bh, bo) = (chan(&n.bob, n.net, HIDDEN).await, chan(&n.bob, n.net, OPEN).await);
    assert_eq!(bh, hidden, "same group, same channel");
    assert!(bb.iter().any(|b| b.id == bh && b.closed), "{bb:?}");
    assert!(bb.iter().any(|b| b.id == bo && !b.closed), "{bb:?}");
    assert!(bb.iter().any(|b| b.id == BufferId::Query { network: n.net, peer: alice_id }));
    let h = n.bob.history(&bh, 50).await.unwrap();
    assert!(h.iter().any(|l| l.text == "zq hidden message"), "{h:?}");

    let (carol_secret, sn) = {
        let e = n.carol.inner.engine.lock().await;
        (e.t_secret(n.net), e.net(n.net).unwrap().server_net.unwrap())
    };
    assert_ne!(carol_secret, dave_secret, "dave's removal rotated the network secret");
    for m in &members {
        assert!(
            read_welcome_inbox(&n.t, &sn, &dave_secret, m).await.is_empty(),
            "an ex-member's old inbox IDs went quiet"
        );
    }
    for m in &members {
        assert!(
            read_welcome_inbox(&n.t, &sn, &carol_secret, m).await.is_empty(),
            "a member can't watch anyone's inbox"
        );
    }
    let bob_inboxes: Vec<MailboxKeys> = {
        let e = n.bob.inner.engine.lock().await;
        e.net(n.net).unwrap().kp.inboxes.iter().map(|i| kdf::inbox_keys(&i.secret)).collect()
    };
    let mut bob_inbox = Vec::new();
    for k in &bob_inboxes {
        for (size, p) in read_inbox(&n.t, &sn, k).await {
            // The envelope holds nothing but the MLS Welcome, which holds no plaintext label.
            let Payload::GroupWelcome { welcome } = p else {
                panic!("not a GroupWelcome")
            };
            for needle in [HIDDEN, &HIDDEN[1..], OPEN, &OPEN[1..], HIDDEN_TOPIC] {
                assert!(!contains(&welcome, needle.as_bytes()), "{needle} readable in an inbox");
            }
            // Neither attacker can open the Welcome itself (it's for bob's KeyPackage).
            for c in [&n.carol, &dave] {
                let e = c.inner.engine.lock().await;
                let MlsMessageBodyIn::Welcome(w) = parse_msg(&welcome).unwrap().extract() else {
                    panic!("not a Welcome")
                };
                assert!(StagedWelcome::new_from_welcome(&e.provider, &join_config(), w, None).is_err());
            }
            bob_inbox.push(size);
        }
    }
    assert_eq!(bob_inbox.len(), 3, "bob's inbox: {bob_inbox:?}");
    assert!(
        bob_inbox.iter().all(|s| *s == bob_inbox[0]),
        "closed channel, open channel and query Welcomes differ in size: {bob_inbox:?}"
    );

    // Nothing carol or dave processed (network log, snapshot, directory, notices) names it.
    let carol_list = n.carol.list_channels(n.net).await.unwrap();
    assert!(!carol_list.iter().any(|c| c.name == HIDDEN), "{carol_list:?}");
    assert!(carol_list.iter().any(|c| c.name == OPEN), "control: open channels are listed");
    n.carol.shutdown().await.unwrap();
    dave.shutdown().await.unwrap();
    for (who, dir) in [("carol", n.dirs[2].path()), ("dave", n.dirs[3].path())] {
        for (p, bytes) in files_under(dir) {
            for needle in [&HIDDEN[1..], HIDDEN_TOPIC, "zq hidden message"] {
                assert!(!contains(&bytes, needle.as_bytes()), "{who}'s {p:?} mentions {needle}");
            }
        }
    }
    // Control: the scan does find it where it belongs.
    n.alice.shutdown().await.unwrap();
    assert!(
        files_under(n.dirs[0].path())
            .iter()
            .any(|(_, b)| contains(b, &HIDDEN.as_bytes()[1..]))
    );
    // And the server never sees it.
    for blob in n.t.dump_all() {
        assert!(!contains(&blob, &HIDDEN.as_bytes()[1..]));
        assert!(!contains(&blob, HIDDEN_TOPIC.as_bytes()));
    }
}

/// A newcomer bootstraps from a StateSnapshot: it carries the directory, never closed
/// channels.
#[tokio::test]
async fn m1_snapshot_omits_closed_channels() {
    let n = setup().await;
    let hidden = n.alice.create_channel(n.net, HIDDEN, true).await.unwrap();
    n.alice.set_topic(&hidden, HIDDEN_TOPIC).await.unwrap();
    n.alice.create_channel(n.net, OPEN, false).await.unwrap();
    let snap = n.alice.inner.engine.lock().await.snapshot(n.net).unwrap();
    let bytes = serde_json::to_vec(&snap).unwrap();
    assert!(!contains(&bytes, &HIDDEN.as_bytes()[1..]));
    assert!(!contains(&bytes, HIDDEN_TOPIC.as_bytes()));
    assert!(contains(&bytes, &OPEN.as_bytes()[1..]), "control");
    let dave = n.dave().await;
    let link = n.alice.create_invite(n.net).await.unwrap();
    dave.join_network(&link, "davenick").await.unwrap();
    poll_all(&[&n.alice, &dave]).await;
    let l = dave.list_channels(n.net).await.unwrap();
    assert!(l.iter().any(|c| c.name == OPEN) && !l.iter().any(|c| c.name == HIDDEN), "{l:?}");
}

/// Welcomes whose label is missing, garbled, trailing-junked or names an invalid channel
/// are ignored, even from a properly bound member.
#[tokio::test]
async fn m1_bad_group_labels_are_rejected() {
    let n = setup().await;
    let before = n.alice.buffers().await.len();
    let mut trailing = GroupLabel::Query.encode();
    trailing.push(0);
    let bad_name = GroupLabel::Channel {
        name: "#Not Valid".into(),
        closed: true,
    };
    for label in [None, Some(vec![0xff, 0xff, 0xff]), Some(trailing), Some(bad_name.encode())] {
        let mut e = n.carol.inner.engine.lock().await;
        let a = e.t_member(n.net, "alicenick");
        let signer = e.signer(n.net).unwrap();
        let cred = e.cred(n.net).unwrap();
        e.t_forge_group_welcome(n.net, &signer, cred, a, label, None).await;
    }
    poll_all(&[&n.alice]).await;
    let after = n.alice.buffers().await;
    assert_eq!(after.len(), before, "alice accepted a badly labelled Welcome: {after:?}");
}

/// The label decides what the group is, and the SPEC §8.2/§8.3 rules apply to it: an open
/// label needs its directory entry, and a query label needs exactly {me, sender}. A closed
/// label may use a directory name (SPEC §8.2a): it is another channel, shown with its tag.
#[tokio::test]
async fn m1_label_rules_are_enforced() {
    let n = setup().await;
    n.bob.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let (a, b) = {
        let e = n.carol.inner.engine.lock().await;
        (e.t_member(n.net, "alicenick"), e.t_member(n.net, "bobnick"))
    };
    let labels = [
        GroupLabel::Channel { name: "#general".into(), closed: true },
        GroupLabel::Channel { name: "#nowhere".into(), closed: false },
    ];
    for label in labels {
        let mut e = n.carol.inner.engine.lock().await;
        let signer = e.signer(n.net).unwrap();
        let cred = e.cred(n.net).unwrap();
        e.t_forge_group_welcome(n.net, &signer, cred, a, Some(label.encode()), None).await;
    }
    // A "query" with three people: carol adds bob and alice at once.
    {
        let mut e = n.carol.inner.engine.lock().await;
        let signer = e.signer(n.net).unwrap();
        let cred = e.cred(n.net).unwrap();
        let kb = e.t_claim_raw(n.net, b).await;
        let ka = e.t_claim_raw(n.net, a).await;
        let mut g = e.t_group(&signer, cred, None, CS, Some(GroupLabel::Query.encode()));
        let (_c, w, _) = g.add_members(&e.provider, &signer, &[kb.kp, ka.kp.clone()]).unwrap();
        e.deliver_welcome(n.net, &[ka], &w).await.unwrap();
    }
    n.alice.poll_once().await.unwrap();
    let ab = n.alice.buffers().await;
    // carol's closed #general is a closed channel of its own, never the open #general.
    let fake = chan(&n.alice, n.net, "#general").await;
    let shown = ab.iter().find(|x| x.id == fake).unwrap();
    assert!(shown.closed && shown.title.starts_with("#general~"), "{shown:?}");
    assert!(n.alice.resolve_channel(n.net, "#nowhere").await.is_err(), "open channel outside the directory");
    let carol_id = n.carol.networks().await[0].my_member;
    assert!(
        !ab.iter().any(|x| x.id == BufferId::Query { network: n.net, peer: carol_id }),
        "three-member query"
    );
    // The real #general still works for her, as a second channel.
    let real = n.alice.join_channel(n.net, "#general").await.unwrap();
    assert_ne!(real, fake);
    assert_eq!(chan(&n.alice, n.net, "#general").await, real, "bare name = the open one");
    let bg = n.bob.list_channels(n.net).await.unwrap();
    let real_gid = n.bob.inner.engine.lock().await.t_chan_gid(n.net, "#general").unwrap();
    assert_eq!(
        n.alice.inner.engine.lock().await.t_group_id(&GroupRef::from_buffer(&real).unwrap()),
        Some(real_gid),
        "{bg:?}"
    );
}

/// carol overwrites #general's join slot with a group that has the real group ID but is
/// labelled as something else: the joiner refuses on the label. The label's *name* is not
/// compared (a renamed channel keeps its first name's label, SPEC §8.1a); it never added
/// anything, since whoever forges a group with the real group ID also picks its label.
#[tokio::test]
async fn m1_join_info_with_wrong_label_is_rejected() {
    let n = setup().await;
    n.bob.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let real = n
        .bob
        .inner
        .engine
        .lock()
        .await
        .t_chan_gid(n.net, "#general")
        .unwrap();
    for label in [
        GroupLabel::Channel { name: "#general".into(), closed: true },
        GroupLabel::Query,
    ] {
        {
            let mut e = n.carol.inner.engine.lock().await;
            let signer = e.signer(n.net).unwrap();
            let cred = e.cred(n.net).unwrap();
            let mut g = e.t_group(&signer, cred, Some(real.clone()), CS, Some(label.encode()));
            let gi = g.export_group_info(e.provider.crypto(), &signer, true).unwrap();
            let ann = e.net(n.net).unwrap().directory[0].clone();
            let p = e.t_join_payload(&g, to_bytes(&gi).unwrap());
            g.delete(e.provider.storage()).unwrap(); // the next round reuses the group ID
            let k = e.t_join_keys(n.net, &ann.group_id);
            let t = e.transport_for_net(n.net).unwrap();
            t.put_slot(&k.mailbox, seal::seal(&k.seal, &k.mailbox, &p).unwrap())
                .await
                .unwrap();
        }
        let r = n.alice.join_channel(n.net, "#general").await;
        let msg = format!("{r:?}");
        assert!(r.is_err() && msg.contains("labelled"), "{label:?}: {msg}");
    }
}

/// Name clash: bob's closed #clash predates carol's open #clash. They are two channels
/// (SPEC §8.2a): both show in his /list, the closed one keeps working and can still be
/// invited to (carol accepts it next to her open one), bob can join the open one too, and the
/// closed one's topic never reaches the directory entry.
#[tokio::test]
async fn m1_closed_and_open_channel_name_clash() {
    let n = setup().await;
    let closed = n.bob.create_channel(n.net, "#clash", true).await.unwrap();
    n.bob.invite(&closed, "alicenick").await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    // carol can't know: her create succeeds and lands in the directory.
    let open = n.carol.create_channel(n.net, "#clash", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let l = n.bob.list_channels(n.net).await.unwrap();
    let clash: Vec<_> = l.iter().filter(|c| c.name == "#clash").collect();
    assert_eq!(clash.len(), 2, "{l:?}");
    assert!(clash.iter().any(|c| c.closed && c.joined && c.display.starts_with("#clash~")));
    assert!(clash.iter().any(|c| !c.closed && !c.joined && c.display == "#clash"));
    let nb = n.bob.history(&BufferId::Network(n.net), 50).await.unwrap();
    assert!(!nb.iter().any(|x| x.text.contains("your closed")), "{nb:?}");

    n.bob.invite(&closed, "carolnick").await.expect("closed channels don't care about the directory");
    let bob_open = n.bob.join_channel(n.net, "#clash").await.unwrap();
    assert_ne!(bob_open, closed);
    n.bob.set_topic(&closed, "zq clash topic").await.unwrap();
    n.bob.send(&closed, "still private", None).await.unwrap();
    n.bob.send(&bob_open, "hello open", None).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let h = n.alice.history(&chan(&n.alice, n.net, "#clash").await, 50).await.unwrap();
    assert!(h.iter().any(|x| x.text == "still private"), "{h:?}");
    // carol is in both now: the bare name is her open one; the closed one needs its tag.
    assert_eq!(chan(&n.carol, n.net, "#clash").await, open);
    let shown = n.bob.buffers().await.into_iter().find(|b| b.id == closed).unwrap().title;
    let carol_closed = chan(&n.carol, n.net, &shown).await;
    let ch = n.carol.history(&carol_closed, 50).await.unwrap();
    assert!(ch.iter().any(|x| x.text == "still private"), "{ch:?}");
    let co = n.carol.history(&open, 50).await.unwrap();
    assert!(co.iter().any(|x| x.text == "hello open"), "{co:?}");
    assert!(!co.iter().any(|x| x.text == "still private"), "{co:?}");
    let cl = n.carol.list_channels(n.net).await.unwrap();
    let c = cl.iter().find(|c| c.name == "#clash" && !c.closed).unwrap();
    assert!(c.topic.is_empty() && c.joined, "{c:?}");
    assert_eq!(c.member_count, Some(2), "carol and bob");
}

// ---------------------------------------------------------------------------------------
// §8.1a: managing listed channels
// ---------------------------------------------------------------------------------------

/// The epoch of the GroupInfo in a listed channel's join slot.
async fn join_slot_epoch(e: &mut Engine, net: NetworkId, gid: &[u8]) -> u64 {
    let ann = e.dir_entry(net, gid).cloned().unwrap();
    let k = e.t_join_keys(net, &ann.group_id);
    let t = e.transport_for_net(net).unwrap();
    let sealed = t.get_slot(&k.mailbox).await.unwrap().unwrap();
    let Payload::EpochJoinInfo { epoch, .. } = seal::open(&k.seal, &k.mailbox, &sealed).unwrap() else {
        panic!("join slot")
    };
    epoch
}

/// Invite-only is enforced by never publishing a current GroupInfo: the one left in the
/// slot goes stale with the rotation commit, member commits don't republish, and an
/// external join that carol (a network member, not in the channel) builds from it lands
/// in a dead epoch.
#[tokio::test]
async fn invite_only_join_slot_stays_stale() {
    let n = setup().await;
    let ch = n.alice.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    n.bob.join_channel(n.net, "#general").await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    n.alice.set_channel_invite_only(&ch, true).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    // A member commit (alice commits bob's /part) must not republish either.
    n.bob.part(&ch, None).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let g = GroupRef::from_buffer(&ch).unwrap();
    let (slot_epoch, epoch, gid) = {
        let mut e = n.alice.inner.engine.lock().await;
        let gid = e.t_group_id(&g).unwrap();
        let grp = e.load_gref(&g).unwrap();
        assert_eq!(grp.members().count(), 1, "bob's part was committed");
        (join_slot_epoch(&mut e, n.net, &gid).await, grp.epoch().as_u64(), gid)
    };
    assert!(slot_epoch + 2 <= epoch, "slot {slot_epoch} vs group {epoch}");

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
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    {
        let e = n.alice.inner.engine.lock().await;
        assert_eq!(e.t_member_count_with(&g, &carol_id), 0);
        assert_eq!(e.t_group_id(&g).unwrap(), gid);
    }
    let h = n.alice.history(&ch, 50).await.unwrap();
    assert!(!h.iter().any(|l| l.text.contains("zq sneaked")), "{h:?}");
}

/// Only the entry's creator or an op may change it; a forged meta snapshot from anyone but
/// the inviter, or after the first one, is ignored.
#[tokio::test]
async fn channel_update_and_meta_snapshot_authorization() {
    let n = setup().await;
    let ch = n.bob.create_channel(n.net, "#general", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let gid = {
        let e = n.bob.inner.engine.lock().await;
        e.t_group_id(&GroupRef::from_buffer(&ch).unwrap()).unwrap()
    };
    // carol (not creator, not op) sends what her client would refuse to.
    {
        let mut e = n.carol.inner.engine.lock().await;
        let ng = GroupRef::Network(n.net);
        let forged = [
            AppBody::ChannelUpdate(ChannelUpdate {
                group_id: gid.clone(),
                name: Some("#hijacked".into()),
                invite_only: Some(true),
                group: Some("Mine".into()),
            }),
            AppBody::ChannelMetaSnapshot(vec![ChannelMeta {
                group_id: gid.clone(),
                invite_only: true,
                group: "Mine".into(),
            }]),
        ];
        for body in forged {
            e.send_app(&ng, body).await.unwrap();
        }
    }
    // bob (creator) sends one that is invalid as a whole: a bad group name.
    {
        let mut e = n.bob.inner.engine.lock().await;
        let ng = GroupRef::Network(n.net);
        let body = AppBody::ChannelUpdate(ChannelUpdate {
            group_id: gid.clone(),
            name: Some("#renamed".into()),
            invite_only: None,
            group: Some("x\u{202e}y".into()),
        });
        e.send_app(&ng, body).await.unwrap();
    }
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    // bob and carol joined with no meta snapshot from alice (nothing to send), so their
    // window for one is still open: carol's forged one must still be refused.
    assert!(n.bob.inner.engine.lock().await.net(n.net).unwrap().meta_snapshot_open);
    for c in [&n.alice, &n.bob, &n.carol] {
        let l = c.list_channels(n.net).await.unwrap();
        let g = l.iter().find(|c| c.name == "#general").expect("not renamed");
        assert!(!g.invite_only && g.group.is_none(), "{g:?}");
    }
    assert!(n.bob.buffers().await.iter().any(|b| b.id == ch));
}

/// State from protocol v1 (no `protocol` field) holding networks is refused with a clear
/// message; a fresh or servers-only state is adopted.
#[tokio::test]
async fn state_from_another_protocol_is_refused() {
    let n = setup().await;
    let mut st = n.alice.inner.engine.lock().await.state.clone();
    assert_eq!(st.protocol, rainshadow_proto::CLIENT_PROTOCOL);
    assert!(check_protocol(&mut st).is_ok());
    st.protocol = 0;
    let e = check_protocol(&mut st).unwrap_err().to_string();
    assert!(e.contains("older rainshadow") && e.contains("protocol v1"), "{e}");
    st.protocol = rainshadow_proto::CLIENT_PROTOCOL + 1;
    assert!(check_protocol(&mut st).unwrap_err().to_string().contains("newer rainshadow"));
    st.networks.clear();
    st.protocol = 0;
    assert!(check_protocol(&mut st).is_ok());
    assert_eq!(st.protocol, rainshadow_proto::CLIENT_PROTOCOL);
}

#[path = "rotation_tests.rs"]
mod rotation_tests;

#[path = "seam_tests.rs"]
mod seam_tests;

#[path = "channel_id_tests.rs"]
mod channel_ids;

#[path = "devices_tests.rs"]
mod devices_tests;

#[path = "layout_tests.rs"]
mod layout_tests;

#[path = "hardening_tests.rs"]
mod hardening_tests;

#[path = "kpstore_tests.rs"]
mod kpstore_tests;

#[path = "recovery_tests.rs"]
mod recovery_tests;

#[path = "signed_epoch_tests.rs"]
mod signed_epoch_tests;

#[path = "gossip_tests.rs"]
mod gossip_tests;

#[path = "hooks_tests.rs"]
mod hooks_tests;

#[path = "avatar_tests.rs"]
mod avatar_tests;
#[path = "bots_tests.rs"]
mod bots_tests;

#[path = "activity_tests.rs"]
mod activity_tests;
