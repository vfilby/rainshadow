//! Encryption at rest (SPEC §9.1) driven through real client flows over `MemTransport`:
//! nothing private may appear in an encrypted data dir, and everything must come back
//! after a restart with the key.

use std::path::Path;
use std::sync::Arc;

use rainshadow_core::atrest::{self, AtRest, KdfParams};
use rainshadow_core::transport::{MemTransport, Transport};
use rainshadow_core::{BufferId, Client, ClientConfig, ClientError, Event, NetworkId};

const URL: &str = "http://mem.test:7878";
const NETWORK: &str = "kpod-network";
const CHANNEL: &str = "#midnightcouncil";
/// A closed channel: its name must not leak either (SPEC §8.2).
const CLOSED: &str = "#hushedconclave";
const TOPIC: &str = "the topic is the pod says";
const PASS: &str = "correct horse battery";
const FILE_BODY: &[u8] = b"whistle-ledger: the contents of a shared file";

/// [`cfg`] with a [`atrest::FileAnchor`] in `anchor` (outside the data dir), as the apps set up.
fn anchored(t: &Arc<MemTransport>, dir: &Path, key: Option<atrest::DataKey>, anchor: &Path) -> ClientConfig {
    let mut c = cfg(t, dir, key);
    c.at_rest_anchor = Some(Arc::new(atrest::FileAnchor::new(anchor)));
    c
}

/// Copy every file of `from` into `to` (created), like a backup or an older snapshot.
fn copy_dir(from: &Path, to: &Path) {
    for (rel, bytes) in files(from) {
        if rel == "lock" {
            continue;
        }
        let p = to.join(&rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }
}

/// Open, do `f`, close.
async fn session<F, Fut>(c: ClientConfig, f: F)
where
    F: FnOnce(Client) -> Fut,
    Fut: std::future::Future<Output = Client>,
{
    let c = f(Client::open(c).await.unwrap()).await;
    c.shutdown().await.unwrap();
    drop(c);
}

fn cfg(t: &Arc<MemTransport>, dir: &Path, key: Option<atrest::DataKey>) -> ClientConfig {
    let mut c = ClientConfig::new(dir.to_path_buf());
    let t2 = t.clone();
    c.transport_factory = Some(Arc::new(move |_url: &str| {
        t2.clone() as Arc<dyn Transport>
    }));
    c.data_key = key;
    c.kdf_params = KdfParams::INSECURE_TEST;
    c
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


/// Every file under `dir`, recursively.
fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = vec![];
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push((
                    p.strip_prefix(dir).unwrap().display().to_string(),
                    std::fs::read(&p).unwrap(),
                ));
            }
        }
    }
    out
}

fn find(hay: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Assert no needle (as given) appears in any file under `dir`.
fn assert_clean(dir: &Path, needles: &[Vec<u8>]) {
    let all = files(dir);
    assert!(
        all.iter().any(|(n, _)| n == "state.json"),
        "{:?}",
        all.iter().map(|f| &f.0).collect::<Vec<_>>()
    );
    assert!(all.iter().any(|(n, _)| n.starts_with("history/")));
    for (name, bytes) in &all {
        for n in needles {
            assert!(
                !find(bytes, n),
                "{name} contains {:?} in plaintext",
                String::from_utf8_lossy(n)
            );
        }
        if name != "lock" && name != atrest::VAULT_FILE {
            assert!(atrest::is_encrypted(bytes), "{name} is not encrypted");
        }
    }
}

/// Secrets as stored in a *plaintext* data dir (alice's), in base64url and hex.
fn secrets_of(plain_dir: &Path) -> Vec<Vec<u8>> {
    let v: serde_json::Value =
        serde_json::from_slice(&std::fs::read(plain_dir.join("state.json")).unwrap()).unwrap();
    let mut b64s = Vec::new();
    for k in ["network_secret", "write_key"] {
        b64s.push(v["networks"][0][k].as_str().expect(k).to_string());
    }
    let mut out = vec![];
    for s in b64s {
        let raw = rainshadow_proto::b64::decode(&s).unwrap();
        out.push(s.into_bytes());
        out.push(hex(&raw).into_bytes());
        out.push(raw);
    }
    out
}

#[tokio::test]
async fn encrypted_data_dirs_hold_no_plaintext() {
    let t = Arc::new(MemTransport::new());
    let dirs: Vec<tempfile::TempDir> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    // alice stays plaintext (to read the shared secrets from); bob encrypts his fresh
    // dir before doing anything; carol migrates an existing dir mid-conversation.
    let alice = Client::open(cfg(&t, dirs[0].path(), None)).await.unwrap();
    let bob = Client::open(cfg(&t, dirs[1].path(), None)).await.unwrap();
    let carol = Client::open(cfg(&t, dirs[2].path(), None)).await.unwrap();
    bob.enable_encryption(PASS).await.unwrap();
    assert!(matches!(
        bob.enable_encryption(PASS).await,
        Err(ClientError::Invalid(_))
    ));
    assert!(matches!(
        carol.enable_encryption("short").await,
        Err(ClientError::Invalid(_))
    ));

    let net = alice
        .create_network(&t.creation_link(URL), NETWORK, "alicenickname")
        .await
        .unwrap();
    for (c, nick) in [(&bob, "bobnickname"), (&carol, "carolnickname")] {
        let link = alice.create_invite(net).await.unwrap();
        c.join_network(&link, nick).await.unwrap();
        alice.poll_once().await.unwrap();
        c.poll_once().await.unwrap();
    }
    poll(&[&alice, &bob, &carol]).await;
    let ch = alice.create_channel(net, CHANNEL, false).await.unwrap();
    alice.set_topic(&ch, TOPIC).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    bob.join_channel(net, CHANNEL).await.unwrap();
    carol.join_channel(net, CHANNEL).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    alice
        .send(&ch, "first message: the orca surfaces", None)
        .await
        .unwrap();
    poll(&[&alice, &bob, &carol]).await;
    // A closed channel bob makes and invites carol to (before carol encrypts).
    let cc = bob.create_channel(net, CLOSED, true).await.unwrap();
    bob.invite(&cc, "carolnickname").await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    bob.send(&cc, "behind closed doors we speak", None)
        .await
        .unwrap();
    poll(&[&alice, &bob, &carol]).await;
    let q = bob.open_query(net, "carolnickname").await.unwrap();
    bob.send(&q, "psst a private whisper", None).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    // A shared file both open: its bytes land in their caches (carol's still plaintext).
    let file_id = alice
        .send_file_bytes(&ch, "ledgeroforcas.txt", FILE_BODY.to_vec(), "", None)
        .await
        .unwrap();
    poll(&[&alice, &bob, &carol]).await;
    assert_eq!(bob.fetch_file(&ch, file_id).await.unwrap(), FILE_BODY);
    assert_eq!(carol.fetch_file(&ch, file_id).await.unwrap(), FILE_BODY);
    assert!(files(dirs[2].path()).iter().any(|(n, b)| n.starts_with("files/") && b == FILE_BODY));

    // carol turns encryption on with history, MLS state and secrets already on disk.
    assert_eq!(carol.encryption_status().await.unwrap(), AtRest::Plaintext);
    // Sanity: while plaintext her dir names the closed channel, so the scan below would see it.
    assert!(
        files(dirs[2].path())
            .iter()
            .any(|(_, b)| find(b, b"hushedconclave"))
    );
    // Plaintext history names are hashes any network member can recompute (which queries
    // and closed channels she has); encrypted, none of them may be left.
    let plain_names: Vec<String> = files(dirs[2].path())
        .into_iter()
        .map(|f| f.0)
        .filter(|n| n.starts_with("history/"))
        .collect();
    assert!(plain_names.len() >= 4, "{plain_names:?}");
    carol.enable_encryption(PASS).await.unwrap();
    assert!(carol.encryption_status().await.unwrap().is_encrypted());
    carol
        .send(&ch, "second message after the switch", None)
        .await
        .unwrap();
    poll(&[&alice, &bob, &carol]).await;
    // Queued while offline: the outbox lives in state.json too.
    t.set_offline(true);
    carol
        .send(&ch, "queued while the server sleeps", None)
        .await
        .unwrap();
    bob.send(&ch, "bob queued this one too", None)
        .await
        .unwrap();
    for c in [&alice, &bob, &carol] {
        c.shutdown().await.unwrap();
    }
    drop((alice, bob, carol));

    let mut needles: Vec<Vec<u8>> = [
        "alicenickname",
        "bobnickname",
        "carolnickname",
        NETWORK,
        CHANNEL,
        "midnightcouncil",
        CLOSED,
        "hushedconclave",
        "behind closed doors",
        TOPIC,
        "the orca surfaces",
        "private whisper",
        "after the switch",
        "server sleeps",
        "bob queued",
        "ledgeroforcas",
        "whistle-ledger",
        "mem.test",
    ]
    .iter()
    .map(|s| s.as_bytes().to_vec())
    .collect();
    needles.extend(secrets_of(dirs[0].path()));
    // Sanity: the plaintext dir does contain them, so the scan would catch a leak.
    let alice_files = files(dirs[0].path());
    for n in [&b"carolnickname"[..], b"the orca surfaces", b"mem.test"] {
        assert!(
            alice_files.iter().any(|(_, b)| find(b, n)),
            "{:?}",
            String::from_utf8_lossy(n)
        );
    }
    assert_clean(dirs[1].path(), &needles);
    assert_clean(dirs[2].path(), &needles);
    let names: Vec<String> = files(dirs[2].path()).into_iter().map(|f| f.0).collect();
    for n in &plain_names {
        assert!(!names.contains(n), "{n} kept its plaintext name");
    }

    // Locked without the key; wrong passcode is a clear error.
    assert!(matches!(
        Client::open(cfg(&t, dirs[2].path(), None)).await.err(),
        Some(ClientError::Encrypted(_))
    ));
    assert!(matches!(
        atrest::unlock(dirs[2].path(), "not the passcode"),
        Err(ClientError::WrongPasscode)
    ));
    // bob's key doesn't open carol's dir.
    let bob_key = atrest::unlock(dirs[1].path(), PASS).unwrap();
    assert!(
        Client::open(cfg(&t, dirs[2].path(), Some(bob_key)))
            .await
            .is_err()
    );

    // With the key everything is back, and chatting continues.
    t.set_offline(false);
    let k = atrest::unlock(dirs[2].path(), PASS).unwrap();
    let carol = Client::open(cfg(&t, dirs[2].path(), Some(k)))
        .await
        .unwrap();
    let alice = Client::open(cfg(&t, dirs[0].path(), None)).await.unwrap();
    let k = atrest::unlock(dirs[1].path(), PASS).unwrap();
    let bob = Client::open(cfg(&t, dirs[1].path(), Some(k)))
        .await
        .unwrap();
    poll(&[&alice, &bob, &carol]).await;
    let h: Vec<String> = carol
        .history(&ch, 50)
        .await
        .unwrap()
        .into_iter()
        .map(|l| l.text)
        .collect();
    for want in [
        "first message: the orca surfaces",
        "second message after the switch",
        "queued while the server sleeps",
        "bob queued this one too",
    ] {
        assert!(h.iter().any(|t| t == want), "{want:?} missing from {h:?}");
    }
    let hc: Vec<String> = carol
        .history(&cc, 50)
        .await
        .unwrap()
        .into_iter()
        .map(|l| l.text)
        .collect();
    assert!(
        hc.iter().any(|t| t == "behind closed doors we speak"),
        "{hc:?}"
    );
    let hq: Vec<String> = carol
        .history(&q_for(&carol, net).await, 50)
        .await
        .unwrap()
        .into_iter()
        .map(|l| l.text)
        .collect();
    assert!(hq.iter().any(|t| t == "psst a private whisper"), "{hq:?}");
    // The cached file came through the migration and needs no server.
    t.set_offline(true);
    assert_eq!(carol.fetch_file(&ch, file_id).await.unwrap(), FILE_BODY);
    t.set_offline(false);
    let ha: Vec<String> = alice
        .history(&ch, 50)
        .await
        .unwrap()
        .into_iter()
        .map(|l| l.text)
        .collect();
    assert!(ha.iter().any(|t| t == "bob queued this one too"), "{ha:?}");

    // Passcode change keeps the data; then turning it off decrypts everything in place.
    assert!(matches!(
        carol
            .change_passcode("nope nope nope", "new passcode here")
            .await,
        Err(ClientError::WrongPasscode)
    ));
    carol
        .change_passcode(PASS, "new passcode here")
        .await
        .unwrap();
    assert!(matches!(
        carol.disable_encryption(PASS).await,
        Err(ClientError::WrongPasscode)
    ));
    assert_eq!(
        carol.disable_encryption("new passcode here").await.unwrap(),
        None
    );
    carol
        .send(&ch, "plaintext again", None)
        .await
        .unwrap();
    carol.shutdown().await.unwrap();
    drop(carol);
    assert_eq!(atrest::inspect(dirs[2].path()).unwrap(), AtRest::Plaintext);
    let carol = Client::open(cfg(&t, dirs[2].path(), None)).await.unwrap();
    let h: Vec<String> = carol
        .history(&ch, 50)
        .await
        .unwrap()
        .into_iter()
        .map(|l| l.text)
        .collect();
    assert!(
        h.iter().any(|t| t == "first message: the orca surfaces"),
        "{h:?}"
    );
    assert!(h.iter().any(|t| t == "plaintext again"), "{h:?}");
    for (name, bytes) in files(dirs[2].path()) {
        assert!(!atrest::is_encrypted(&bytes), "{name} still encrypted");
    }
}

async fn q_for(c: &Client, net: NetworkId) -> BufferId {
    c.buffers()
        .await
        .into_iter()
        .map(|b| b.id)
        .find(|b| matches!(b, BufferId::Query { network, .. } if *network == net))
        .expect("query buffer")
}

#[tokio::test]
async fn plaintext_dir_refuses_a_key_and_inspect_respects_the_lock() {
    let t = Arc::new(MemTransport::new());
    let d = tempfile::tempdir().unwrap();
    let c = Client::open(cfg(&t, d.path(), None)).await.unwrap();
    // Another client has it open: inspect says so instead of touching anything.
    assert!(matches!(
        atrest::inspect(d.path()),
        Err(ClientError::Locked(_))
    ));
    c.enable_encryption(PASS).await.unwrap();
    let k = atrest::unlock(d.path(), PASS).unwrap();
    c.disable_encryption(PASS).await.unwrap();
    c.shutdown().await.unwrap();
    drop(c);
    // A stale key for a now-plaintext dir is refused rather than silently ignored.
    assert!(Client::open(cfg(&t, d.path(), Some(k))).await.is_err());
    assert_eq!(atrest::inspect(d.path()).unwrap(), AtRest::Plaintext);
    assert_eq!(
        atrest::inspect(&d.path().join("does-not-exist")).unwrap(),
        AtRest::Plaintext
    );
}

const PLANTED_FILE: &str = "files/00112233445566778899aabbccddeeff.bin";

/// A cached shared file holds whatever a peer sent. One whose first bytes spell the
/// encrypted-file magic must neither pass for an encrypted file (which would make the dir
/// refuse to encrypt and the cached copy unreadable) nor stop encryption from being turned on.
#[tokio::test]
async fn a_cached_file_starting_with_the_magic_is_just_a_file() {
    let t = Arc::new(MemTransport::new());
    let d = tempfile::tempdir().unwrap();
    let c = Client::open(cfg(&t, d.path(), None)).await.unwrap();
    c.shutdown().await.unwrap();
    drop(c);
    std::fs::create_dir_all(d.path().join("files")).unwrap();
    let mut hostile = b"RSAR\x01".to_vec();
    hostile.extend_from_slice(&[7u8; 100]);
    std::fs::write(d.path().join(PLANTED_FILE), &hostile).unwrap();
    let c = Client::open(cfg(&t, d.path(), None)).await.unwrap();
    c.enable_encryption(PASS).await.unwrap();
    c.shutdown().await.unwrap();
    drop(c);
    assert!(matches!(atrest::inspect(d.path()).unwrap(), AtRest::Encrypted { .. }));
    // The file came along, encrypted like everything else, and opens to the same bytes.
    let k = atrest::unlock(d.path(), PASS).unwrap();
    let on_disk = std::fs::read(d.path().join(PLANTED_FILE)).unwrap();
    assert_ne!(on_disk, hostile);
    let plain = atrest::read_file(d.path(), PLANTED_FILE, Some(&k)).unwrap().unwrap();
    assert_eq!(&plain[..], &hostile[..]);
}

/// A plaintext `local.json` inside an encrypted dir (planted, or left by a bug) is not read
/// and does not stay: the client starts from an empty local state and writes it back
/// encrypted (SPEC §9.1: a plaintext file is an error, not a fallback).
#[tokio::test]
async fn plaintext_local_json_in_an_encrypted_dir_is_replaced() {
    let t = Arc::new(MemTransport::new());
    let d = tempfile::tempdir().unwrap();
    let c = Client::open(cfg(&t, d.path(), None)).await.unwrap();
    c.enable_encryption(PASS).await.unwrap();
    c.shutdown().await.unwrap();
    drop(c);
    let k = atrest::unlock(d.path(), PASS).unwrap();
    std::fs::write(d.path().join("local.json"), br#"{"planted":true}"#).unwrap();
    let c = Client::open(cfg(&t, d.path(), Some(k.clone()))).await.unwrap();
    c.shutdown().await.unwrap();
    drop(c);
    let on_disk = std::fs::read(d.path().join("local.json")).unwrap();
    assert!(
        on_disk.starts_with(b"RSAR"),
        "still plaintext: {}",
        String::from_utf8_lossy(&on_disk)
    );
    assert!(atrest::read_file(d.path(), "local.json", Some(&k)).unwrap().is_some());
}

/// #28: someone who can write the data dir puts back an older encrypted state.json (or the
/// whole dir from an earlier snapshot). Both decrypt fine with the key; both are refused.
#[tokio::test]
async fn a_rolled_back_file_is_refused() {
    let t = Arc::new(MemTransport::new());
    let d = tempfile::tempdir().unwrap();
    let anchor = tempfile::tempdir().unwrap();
    let (dir, a) = (d.path(), anchor.path());
    let link = t.creation_link(URL);
    session(anchored(&t, dir, None, a), |c| async move {
        c.enable_encryption(PASS).await.unwrap();
        c.create_network(&link, NETWORK, "orca").await.unwrap();
        c
    })
    .await;
    let k = atrest::unlock(dir, PASS).unwrap();
    let old_state = std::fs::read(dir.join("state.json")).unwrap();
    let snapshot = tempfile::tempdir().unwrap();
    copy_dir(dir, snapshot.path());

    // Later: a channel, so state.json changes.
    session(anchored(&t, dir, Some(k.clone()), a), |c| async move {
        let net = c.networks().await[0].id;
        c.create_channel(net, CHANNEL, false).await.unwrap();
        c
    })
    .await;
    let new_state = std::fs::read(dir.join("state.json")).unwrap();

    // One file rolled back: refused, with or without the record outside the dir.
    std::fs::write(dir.join("state.json"), &old_state).unwrap();
    for c in [cfg(&t, dir, Some(k.clone())), anchored(&t, dir, Some(k.clone()), a)] {
        let e = Client::open(c).await.err().expect("refused");
        assert!(e.to_string().contains("older version"), "{e}");
    }
    std::fs::write(dir.join("state.json"), &new_state).unwrap();
    session(anchored(&t, dir, Some(k.clone()), a), |c| async move { c }).await;

    // The whole dir from the snapshot, counters and all: only the record outside the dir
    // can tell, and it does.
    for (rel, _) in files(dir) {
        if rel != "lock" {
            std::fs::remove_file(dir.join(rel)).unwrap();
        }
    }
    copy_dir(snapshot.path(), dir);
    let e = Client::open(anchored(&t, dir, Some(k.clone()), a)).await.err().expect("refused");
    assert!(e.to_string().contains("rolled back"), "{e}");
    // A state.json older than counters.json can't be passed off by deleting it either.
    std::fs::remove_file(dir.join("state.json")).unwrap();
    assert!(Client::open(cfg(&t, dir, Some(k))).await.is_err());
}

/// #28: someone removes the vault and leaves a plaintext dir with data of their choosing.
/// The device remembers the dir was encrypted and won't open it as plaintext. An empty dir
/// is a fresh start, and decrypting on purpose is not a plant.
#[tokio::test]
async fn a_planted_plaintext_dir_is_refused() {
    let t = Arc::new(MemTransport::new());
    let d = tempfile::tempdir().unwrap();
    let anchor = tempfile::tempdir().unwrap();
    let (dir, a) = (d.path(), anchor.path());
    let link = t.creation_link(URL);
    session(anchored(&t, dir, None, a), |c| async move {
        c.enable_encryption(PASS).await.unwrap();
        c.create_network(&link, NETWORK, "orca").await.unwrap();
        c
    })
    .await;
    // The attacker's plaintext dir, made by another client, in its place.
    let planted = tempfile::tempdir().unwrap();
    let link = t.creation_link(URL);
    session(cfg(&t, planted.path(), None), |c| async move {
        c.create_network(&link, "not-yours", "mallory").await.unwrap();
        c
    })
    .await;
    for (rel, _) in files(dir) {
        if rel != "lock" {
            std::fs::remove_file(dir.join(rel)).unwrap();
        }
    }
    copy_dir(planted.path(), dir);
    assert_eq!(atrest::inspect(dir).unwrap(), AtRest::Plaintext);
    let e = Client::open(anchored(&t, dir, None, a)).await.err().expect("refused");
    assert!(e.to_string().contains("was encrypted on this device"), "{e}");

    // Emptied instead: a fresh start, and the old record goes.
    for (rel, _) in files(dir) {
        if rel != "lock" {
            std::fs::remove_file(dir.join(rel)).unwrap();
        }
    }
    let link = t.creation_link(URL);
    session(anchored(&t, dir, None, a), |c| async move {
        c.create_network(&link, NETWORK, "orca").await.unwrap();
        c.enable_encryption(PASS).await.unwrap();
        // Decrypting on purpose: the plaintext dir opens afterwards.
        c.disable_encryption(PASS).await.unwrap();
        c
    })
    .await;
    session(anchored(&t, dir, None, a), |c| async move { c }).await;
}

/// #28: an encrypted dir from before counters (version 1 files, no counters.json) opens as
/// before, gets counters on that first open, and is protected from then on.
#[tokio::test]
async fn an_encrypted_dir_from_before_counters_migrates() {
    let t = Arc::new(MemTransport::new());
    let d = tempfile::tempdir().unwrap();
    let anchor = tempfile::tempdir().unwrap();
    let (dir, a) = (d.path(), anchor.path());
    let link = t.creation_link(URL);
    session(cfg(&t, dir, None), |c| async move {
        c.enable_encryption(PASS).await.unwrap();
        let net = c.create_network(&link, NETWORK, "orca").await.unwrap();
        let ch = c.create_channel(net, CHANNEL, false).await.unwrap();
        c.send(&ch, TOPIC, None).await.unwrap();
        c
    })
    .await;
    let k = atrest::unlock(dir, PASS).unwrap();
    atrest::downgrade_to_v1_for_tests(dir, &k).unwrap();
    let v1_state = std::fs::read(dir.join("state.json")).unwrap();
    assert_eq!(v1_state[4], 1, "version 1 file");
    assert!(!dir.join(atrest::COUNTERS_FILE).exists());

    // First open after the upgrade: everything is there, and every file has a counter.
    session(anchored(&t, dir, Some(k.clone()), a), |c| async move {
        let ch = c.buffers().await.into_iter().find(|b| b.title == CHANNEL).expect("channel kept").id;
        assert!(c.history(&ch, 10).await.unwrap().iter().any(|l| l.text == TOPIC), "history kept");
        c
    })
    .await;
    assert!(dir.join(atrest::COUNTERS_FILE).exists());
    for (rel, bytes) in files(dir) {
        if bytes.starts_with(atrest::MAGIC) {
            assert_eq!(bytes[4], atrest::FILE_VERSION, "{rel} rewritten with a counter");
        }
    }
    // The old version 1 state.json is now a rollback.
    std::fs::write(dir.join("state.json"), &v1_state).unwrap();
    assert!(Client::open(anchored(&t, dir, Some(k.clone()), a)).await.is_err());
    // And so is the whole pre-upgrade dir without counters.json, once the device has
    // recorded them.
    std::fs::remove_file(dir.join(atrest::COUNTERS_FILE)).unwrap();
    let e = Client::open(anchored(&t, dir, Some(k), a)).await.err().expect("refused");
    assert!(e.to_string().contains("rolled back"), "{e}");
}

/// #28: the TUI's note (`tui-state`, its last open buffer) goes through the client, so it is
/// encrypted and counted like every other private file: an older version put back is
/// refused instead of read.
#[tokio::test]
async fn the_ui_note_is_counted_too() {
    let t = Arc::new(MemTransport::new());
    let d = tempfile::tempdir().unwrap();
    let anchor = tempfile::tempdir().unwrap();
    let (dir, a) = (d.path(), anchor.path());
    let first = format!("last_buffer = chan:1:{CLOSED}\n");
    let note = first.clone();
    session(anchored(&t, dir, None, a), |c| async move {
        c.enable_encryption(PASS).await.unwrap();
        c.set_ui_state(note.as_bytes()).await.unwrap();
        c
    })
    .await;
    let k = atrest::unlock(dir, PASS).unwrap();
    let old_note = std::fs::read(dir.join("tui-state")).unwrap();
    assert!(atrest::is_encrypted(&old_note));
    assert!(!String::from_utf8_lossy(&old_note).contains(&CLOSED[1..]));

    let want = first.clone();
    session(anchored(&t, dir, Some(k.clone()), a), |c| async move {
        assert_eq!(c.ui_state().await.unwrap().as_deref(), Some(want.as_bytes()));
        c.set_ui_state(b"last_buffer = status\n").await.unwrap();
        c
    })
    .await;

    // The earlier note put back: the client refuses it rather than reopening that buffer.
    std::fs::write(dir.join("tui-state"), &old_note).unwrap();
    session(anchored(&t, dir, Some(k), a), |c| async move {
        let e = c.ui_state().await.unwrap_err();
        assert!(e.to_string().contains("older version"), "{e}");
        c
    })
    .await;
}
