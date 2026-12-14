//! Channels are identified by group ID, not name (SPEC §8.2a): any number of channels may
//! share a name, closed ones always show a tag derived from the group ID, and existing data
//! dirs (keyed by name) are migrated. A child of `adversarial_tests`, for its harness.

use std::collections::HashMap;

use super::*;
use crate::atrest::{self, KdfParams};
use crate::store::{STATE_FILE, legacy_channel_key};

async fn title(c: &crate::Client, b: &BufferId) -> String {
    c.buffers()
        .await
        .into_iter()
        .find(|x| x.id == *b)
        .unwrap_or_else(|| panic!("no buffer {b:?}"))
        .title
}

fn texts(h: &[ChatLine]) -> Vec<String> {
    h.iter().map(|l| l.text.clone()).collect()
}

fn tag_of(b: &BufferId) -> String {
    let BufferId::Channel { id: group, .. } = b else {
        panic!("not a channel")
    };
    chantag::channel_tag(&group.0)
}

/// (a) alice is in bob's closed #c; carol then creates an open #c. A bare `/join #c` joins
/// the open one: both buffers exist and each gets its own messages.
#[tokio::test]
async fn closed_member_can_join_open_channel_of_same_name() {
    let n = setup().await;
    let closed = n.bob.create_channel(n.net, "#c", true).await.unwrap();
    n.bob.invite(&closed, "alicenick").await.unwrap();
    let open = n.carol.create_channel(n.net, "#c", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let joined = n.alice.join_channel(n.net, "#c").await.unwrap();
    assert_eq!(joined, open);
    assert_ne!(joined, closed);
    n.bob
        .send(&closed, "in the closed one", None)
        .await
        .unwrap();
    n.carol.send(&open, "in the open one", None).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let hc = texts(&n.alice.history(&closed, 50).await.unwrap());
    let ho = texts(&n.alice.history(&open, 50).await.unwrap());
    assert!(
        hc.contains(&"in the closed one".into()) && !hc.contains(&"in the open one".into()),
        "{hc:?}"
    );
    assert!(
        ho.contains(&"in the open one".into()) && !ho.contains(&"in the closed one".into()),
        "{ho:?}"
    );
    assert_eq!(title(&n.alice, &open).await, "#c");
    assert_eq!(
        title(&n.alice, &closed).await,
        format!("#c~{}", &tag_of(&closed)[..6])
    );
    // Bare #c is the open one; the closed one by its tag.
    assert_eq!(chan(&n.alice, n.net, "#c").await, open);
    assert_eq!(
        chan(&n.alice, n.net, &title(&n.alice, &closed).await).await,
        closed
    );
    // And alice's own reply lands where she sent it.
    n.alice
        .send(&closed, "alice to closed", None)
        .await
        .unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    assert!(texts(&n.bob.history(&closed, 50).await.unwrap()).contains(&"alice to closed".into()));
    assert!(!texts(&n.carol.history(&open, 50).await.unwrap()).contains(&"alice to closed".into()));
}

/// (b) Welcomes to two different closed #c are both accepted, with different tags. (c) every
/// member sees the same name, and the invite notice uses it.
#[tokio::test]
async fn two_closed_channels_with_one_name() {
    let n = setup().await;
    let b1 = n.bob.create_channel(n.net, "#c", true).await.unwrap();
    n.bob.invite(&b1, "alicenick").await.unwrap();
    let b2 = n.carol.create_channel(n.net, "#c", true).await.unwrap();
    n.carol.invite(&b2, "alicenick").await.unwrap();
    n.carol.invite(&b2, "bobnick").await.unwrap();
    let evs = {
        let mut evs = Vec::new();
        for _ in 0..3 {
            evs.extend(n.alice.poll_once().await.unwrap());
            n.bob.poll_once().await.unwrap();
            n.carol.poll_once().await.unwrap();
        }
        evs
    };
    assert!(
        !evs.iter().any(|e| matches!(e, Event::Error { .. })),
        "{evs:?}"
    );
    let mine: Vec<BufferInfo> = n
        .alice
        .buffers()
        .await
        .into_iter()
        .filter(|b| b.closed)
        .collect();
    assert_eq!(mine.len(), 2, "{mine:?}");
    assert_ne!(mine[0].title, mine[1].title);
    for (b, creator) in [(&b1, &n.bob), (&b2, &n.carol)] {
        let t = title(&n.alice, b).await;
        assert_eq!(t, format!("#c~{}", &tag_of(b)[..6]));
        assert_eq!(
            t,
            title(creator, b).await,
            "creator and invitee see one name"
        );
        let h = n.alice.history(b, 50).await.unwrap();
        assert!(
            h.iter()
                .any(|l| l.text.ends_with(&format!("invited you to {t}"))),
            "{h:?}"
        );
    }
    // bob is in both too; his names match alice's.
    assert_eq!(title(&n.bob, &b2).await, title(&n.alice, &b2).await);
    // /list shows both, by display name.
    let l = n.alice.list_channels(n.net).await.unwrap();
    let shown: Vec<&str> = l
        .iter()
        .filter(|c| c.name == "#c")
        .map(|c| c.display.as_str())
        .collect();
    assert_eq!(shown.len(), 2, "{l:?}");
}

/// (e) A closed channel's name doesn't depend on which other channels I'm in.
#[tokio::test]
async fn closed_name_is_independent_of_my_other_channels() {
    let n = setup().await;
    let mine = n.bob.create_channel(n.net, "#c", true).await.unwrap();
    n.bob.invite(&mine, "alicenick").await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let alone = title(&n.alice, &mine).await;
    assert_eq!(alone, format!("#c~{}", &tag_of(&mine)[..6]));
    let other = n.carol.create_channel(n.net, "#c", true).await.unwrap();
    n.carol.invite(&other, "alicenick").await.unwrap();
    n.carol.create_channel(n.net, "#d", false).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    n.alice.join_channel(n.net, "#c").await.unwrap_err(); // no open #c yet
    n.alice.create_channel(n.net, "#c", false).await.unwrap();
    n.alice.create_channel(n.net, "#c", true).await.unwrap();
    n.alice.join_channel(n.net, "#d").await.unwrap();
    assert_eq!(title(&n.alice, &mine).await, alone);
    assert_eq!(
        title(&n.bob, &mine).await,
        alone,
        "and bob, in nothing else, agrees"
    );
    // Notices name it the same way.
    n.alice.part(&other, None).await.unwrap();
    assert_eq!(title(&n.alice, &mine).await, alone);
}

/// Two group IDs whose tags share the first `MIN_TAG_LEN` characters (birthday search over
/// 30 bits: tens of thousands of hashes).
fn colliding_gids() -> (Vec<u8>, Vec<u8>) {
    let mut seen: HashMap<String, Vec<u8>> = HashMap::new();
    for i in 0u64.. {
        let mut gid = [0x5au8; 16];
        gid[..8].copy_from_slice(&i.to_be_bytes());
        let t = chantag::channel_tag(&gid)[..chantag::MIN_TAG_LEN].to_string();
        if let Some(other) = seen.insert(t, gid.to_vec()) {
            return (other, gid.to_vec());
        }
    }
    unreachable!()
}

/// (d) carol crafts two closed #c whose tags collide on the shown characters. Only those two
/// show longer tags (for alice, locally); alice's other channels don't change; input
/// resolution needs the longer prefix.
#[tokio::test]
async fn forced_tag_collision_extends_only_the_colliding_channels() {
    let n = setup().await;
    let other = n.bob.create_channel(n.net, "#c", true).await.unwrap();
    n.bob.invite(&other, "alicenick").await.unwrap();
    let elsewhere = n
        .bob
        .create_channel(n.net, "#elsewhere", true)
        .await
        .unwrap();
    n.bob.invite(&elsewhere, "alicenick").await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let other_before = title(&n.alice, &other).await;
    let elsewhere_before = title(&n.alice, &elsewhere).await;

    let (g1, g2) = colliding_gids();
    let label = GroupLabel::Channel {
        name: "#c".into(),
        closed: true,
    }
    .encode();
    for gid in [&g1, &g2] {
        let mut e = n.carol.inner.engine.lock().await;
        let a = e.t_member(n.net, "alicenick");
        let signer = e.signer(n.net).unwrap();
        let cred = e.cred(n.net).unwrap();
        e.t_forge_group_welcome(
            n.net,
            &signer,
            cred,
            a,
            Some(label.clone()),
            Some(gid.clone()),
        )
        .await;
    }
    poll_all(&[&n.alice]).await;
    let b = |g: &[u8]| BufferId::Channel {
        network: n.net,
        id: ChannelId::from_slice(g).unwrap(),
    };
    let (t1, t2) = (
        title(&n.alice, &b(&g1)).await,
        title(&n.alice, &b(&g2)).await,
    );
    let (f1, f2) = (chantag::channel_tag(&g1), chantag::channel_tag(&g2));
    assert_eq!(&f1[..6], &f2[..6], "precondition");
    let shared = f1
        .bytes()
        .zip(f2.bytes())
        .take_while(|(x, y)| x == y)
        .count();
    assert_eq!(t1, format!("#c~{}", &f1[..shared + 1]));
    assert_eq!(t2, format!("#c~{}", &f2[..shared + 1]));
    assert_ne!(t1, t2);
    assert_eq!(
        title(&n.alice, &other).await,
        other_before,
        "non-colliding #c unchanged"
    );
    assert_eq!(title(&n.alice, &elsewhere).await, elsewhere_before);
    // The 6-character form is ambiguous now; the longer one resolves.
    let short = format!("#c~{}", &f1[..6]);
    match n.alice.resolve_channel(n.net, &short).await {
        Err(ClientError::AmbiguousChannel(m)) => assert!(m.contains(&t1) && m.contains(&t2), "{m}"),
        r => panic!("{r:?}"),
    }
    assert_eq!(chan(&n.alice, n.net, &t1).await, b(&g1));
    assert_eq!(
        chan(&n.alice, n.net, &format!("#c~{f2}")).await,
        b(&g2),
        "full tag"
    );
}

/// (f) Typed names resolve among my channels; ambiguity is an error that lists them.
#[tokio::test]
async fn channel_input_resolution() {
    let n = setup().await;
    let solo = n.bob.create_channel(n.net, "#solo", true).await.unwrap();
    n.bob.invite(&solo, "alicenick").await.unwrap();
    let c1 = n.bob.create_channel(n.net, "#c", true).await.unwrap();
    n.bob.invite(&c1, "alicenick").await.unwrap();
    let c2 = n.carol.create_channel(n.net, "#c", true).await.unwrap();
    n.carol.invite(&c2, "alicenick").await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let a = &n.alice;
    assert_eq!(chan(a, n.net, "#solo").await, solo, "unique bare name");
    assert_eq!(chan(a, n.net, "SOLO").await, solo, "normalized");
    match a.resolve_channel(n.net, "#c").await {
        Err(ClientError::AmbiguousChannel(m)) => {
            assert!(
                m.contains(&title(a, &c1).await) && m.contains(&title(a, &c2).await),
                "{m}"
            )
        }
        r => panic!("{r:?}"),
    }
    let t1 = tag_of(&c1);
    for len in [6, 9, t1.len()] {
        assert_eq!(chan(a, n.net, &format!("#c~{}", &t1[..len])).await, c1);
    }
    assert_eq!(
        chan(a, n.net, &format!("#C~{}", t1[..8].to_uppercase())).await,
        c1
    );
    assert!(matches!(
        a.resolve_channel(n.net, &format!("#c~{}", &t1[..5])).await,
        Err(ClientError::Invalid(_))
    ));
    assert!(matches!(
        a.resolve_channel(n.net, "#nope").await,
        Err(ClientError::NoSuchChannel(_))
    ));
    assert!(matches!(
        a.resolve_channel(n.net, &format!("#solo~{}", &t1[..6]))
            .await,
        Err(ClientError::NoSuchChannel(_))
    ));
    // join_channel with a tag switches to mine; resolving never changes what's shown.
    assert_eq!(
        a.join_channel(n.net, &title(a, &c2).await).await.unwrap(),
        c2
    );
    assert_eq!(title(a, &c1).await, format!("#c~{}", &t1[..6]));
    // A second open #c can't be created; a second closed one can.
    n.alice.create_channel(n.net, "#c", false).await.unwrap();
    assert!(n.alice.create_channel(n.net, "#c", false).await.is_err());
    n.alice.create_channel(n.net, "#c", true).await.unwrap();
    assert_eq!(
        n.alice.resolve_channel(n.net, "#c").await.unwrap(),
        chan(a, n.net, "#c").await
    );
}

/// (h) An inviter learns nothing from whether the invitee already had a channel of that name:
/// the Welcome is accepted (and answered by the same behaviour) either way.
#[tokio::test]
async fn inviter_cannot_tell_whether_the_name_was_taken() {
    for taken in [false, true] {
        let n = setup().await;
        if taken {
            let b = n.bob.create_channel(n.net, "#secret", true).await.unwrap();
            n.bob.invite(&b, "alicenick").await.unwrap();
            n.alice
                .create_channel(n.net, "#secret", false)
                .await
                .unwrap();
            poll_all(&[&n.alice, &n.bob, &n.carol]).await;
        }
        let probe = n
            .carol
            .create_channel(n.net, "#secret", true)
            .await
            .unwrap();
        n.carol.invite(&probe, "alicenick").await.unwrap();
        let mut evs = Vec::new();
        for _ in 0..3 {
            evs.extend(n.alice.poll_once().await.unwrap());
            n.carol.poll_once().await.unwrap();
        }
        assert!(
            !evs.iter().any(|e| matches!(e, Event::Error { .. })),
            "taken={taken}: {evs:?}"
        );
        n.alice.send(&probe, "here", None).await.unwrap();
        n.carol.poll_once().await.unwrap();
        let h = texts(&n.carol.history(&probe, 50).await.unwrap());
        assert!(h.contains(&"here".into()), "taken={taken}: {h:?}");
        assert_eq!(title(&n.alice, &probe).await, title(&n.carol, &probe).await);
    }
}

/// Rewrite a data dir written by this build back into layout 0 (channels keyed by name),
/// the way the previous build left it: history files under name-derived names, no `layout`
/// in state.json, outbox targets by name.
fn to_layout0(
    dir: &Path,
    key: Option<&atrest::DataKey>,
    net: NetworkId,
    chans: &[(BufferId, &str)],
) {
    for (b, name) in chans {
        let new_rel = Paths::history_rel(b);
        let old_rel = format!("history/{}.jsonl", legacy_channel_key(net, name));
        let bytes = atrest::read_file(dir, &new_rel, key).unwrap().unwrap();
        atrest::write_file(dir, &old_rel, key, &bytes).unwrap();
        std::fs::remove_file(dir.join(atrest::disk_rel(key, &new_rel))).unwrap();
    }
    let raw = atrest::read_file(dir, STATE_FILE, key).unwrap().unwrap();
    let mut st: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    st.as_object_mut().unwrap().remove("layout");
    let by_gid: HashMap<String, &str> = chans
        .iter()
        .map(|(b, name)| {
            let BufferId::Channel { id: group, .. } = b else {
                panic!()
            };
            (
                serde_json::to_value(B64(group.0.to_vec()))
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .to_string(),
                *name,
            )
        })
        .collect();
    for e in st["outbox"].as_array_mut().unwrap() {
        let t = e["target"].clone();
        if let Some(v) = t.get("ChannelGroup") {
            let name = by_gid[v[1].as_str().unwrap()];
            e["target"] = serde_json::json!({ "Channel": [v[0].clone(), name] });
        }
    }
    let out = serde_json::to_vec_pretty(&st).unwrap();
    atrest::write_file(dir, STATE_FILE, key, &out).unwrap();
    // That build kept no rollback counters (#28).
    let _ = std::fs::remove_file(dir.join(atrest::COUNTERS_FILE));
}

/// (g) A data dir from before (channels keyed by name) opens with its history and outbox
/// intact, plaintext and encrypted; the old name-derived history files are gone.
#[tokio::test]
async fn layout0_data_dir_is_migrated() {
    for encrypted in [false, true] {
        let Net {
            t,
            dirs,
            alice,
            bob,
            carol,
            net,
        } = setup().await;
        let open = alice.create_channel(net, "#general", false).await.unwrap();
        bob.join_channel(net, "#general").await.unwrap();
        let closed = bob.create_channel(net, "#hideout", true).await.unwrap();
        bob.invite(&closed, "alicenick").await.unwrap();
        poll_all(&[&alice, &bob, &carol]).await;
        alice.send(&open, "open line", None).await.unwrap();
        bob.send(&closed, "closed line", None).await.unwrap();
        poll_all(&[&alice, &bob, &carol]).await;
        let key = if encrypted {
            alice.inner.engine.lock().await.cfg.kdf_params = KdfParams::INSECURE_TEST;
            alice.enable_encryption("migration passcode").await.unwrap();
            Some(atrest::unlock(dirs[0].path(), "migration passcode").unwrap())
        } else {
            None
        };
        t.set_offline(true);
        alice
            .send(&open, "queued while offline", None)
            .await
            .unwrap();
        assert_eq!(alice.outbox().await.len(), 1);
        alice.shutdown().await.unwrap();
        drop(alice);
        to_layout0(
            dirs[0].path(),
            key.as_ref(),
            net,
            &[(open.clone(), "#general"), (closed.clone(), "#hideout")],
        );
        let legacy: Vec<std::path::PathBuf> = ["#general", "#hideout"]
            .iter()
            .map(|n| {
                let rel = format!("history/{}.jsonl", legacy_channel_key(net, n));
                dirs[0].path().join(atrest::disk_rel(key.as_ref(), &rel))
            })
            .collect();
        assert!(legacy.iter().all(|p| p.exists()), "precondition");

        t.set_offline(false);
        let mut c = ClientConfig::new(dirs[0].path().to_path_buf());
        let t2 = t.clone();
        c.transport_factory = Some(Arc::new(move |_u: &str| {
            t2.clone() as Arc<dyn Transport>
        }));
        c.data_key = key.clone();
        let alice = crate::Client::open(c).await.unwrap();
        assert!(
            legacy.iter().all(|p| !p.exists()),
            "old history files are removed"
        );
        assert_eq!(
            alice.inner.engine.lock().await.state.layout,
            crate::store::STATE_LAYOUT
        );
        let ho = texts(&alice.history(&open, 50).await.unwrap());
        assert!(
            ho.contains(&"open line".into()) && ho.contains(&"queued while offline".into()),
            "{ho:?}"
        );
        let hc = texts(&alice.history(&closed, 50).await.unwrap());
        assert!(
            hc.contains(&"closed line".into()),
            "encrypted={encrypted}: {hc:?}"
        );
        // The queued message (outbox target by name) still goes to #general.
        poll_all(&[&alice, &bob]).await;
        assert!(alice.outbox().await.is_empty());
        let hb = texts(&bob.history(&open, 50).await.unwrap());
        assert!(hb.contains(&"queued while offline".into()), "{hb:?}");
        // Reopening doesn't migrate again, and nothing is lost.
        alice.shutdown().await.unwrap();
        drop(alice);
        let mut c = ClientConfig::new(dirs[0].path().to_path_buf());
        let t2 = t.clone();
        c.transport_factory = Some(Arc::new(move |_u: &str| {
            t2.clone() as Arc<dyn Transport>
        }));
        c.data_key = key;
        let alice = crate::Client::open(c).await.unwrap();
        assert!(texts(&alice.history(&closed, 50).await.unwrap()).contains(&"closed line".into()));
    }
}

/// A data dir from a newer build (higher layout) is refused, like a newer protocol.
#[tokio::test]
async fn newer_layout_is_refused() {
    let n = setup().await;
    let paths = Paths {
        rollback: None,
        dir: n.dirs[0].path().to_path_buf(),
        key: None,
        poisoned: false,
    };
    let mut st = n.alice.inner.engine.lock().await.state.clone();
    st.layout = crate::store::STATE_LAYOUT + 1;
    let e = check_layout(&paths, &mut st).unwrap_err().to_string();
    assert!(e.contains("newer rainshadow"), "{e}");
}
