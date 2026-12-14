//! Shared files (SPEC §8.8): chunked upload to slots, the `File` message, download, cache.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use rainshadow_core::transport::{AppendOutcome, FetchPage, MemTransport, Transport, TransportError, WriteAuth};
use rainshadow_core::{BufferId, Client, ClientConfig, ClientError, Event, NetworkId};
use rainshadow_proto::api::{KeyStatus, ServerInfo};
use rainshadow_proto::files::{CHUNK_LEN, MAX_FILE_SIZE};
use rainshadow_proto::ids::{MailboxId, Secret32, ServerNetId};

/// A client's own view of the shared server: can be cut off, and can lose slots ("expired").
struct Cut {
    inner: Arc<MemTransport>,
    down: AtomicBool,
    no_slots: AtomicBool,
}

impl Cut {
    fn new(inner: Arc<MemTransport>) -> Arc<Self> {
        Arc::new(Cut { inner, down: AtomicBool::new(false), no_slots: AtomicBool::new(false) })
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
        if self.no_slots.load(Ordering::SeqCst) {
            return Ok(None);
        }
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

const URL: &str = "http://mem.test:7878";

async fn client(t: Arc<dyn Transport>, dir: &Path) -> Client {
    let mut c = ClientConfig::new(dir.to_path_buf());
    c.transport_factory = Some(Arc::new(move |_url: &str| t.clone()));
    Client::open(c).await.unwrap()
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

struct Net {
    mem: Arc<MemTransport>,
    alice_t: Arc<Cut>,
    bob_t: Arc<Cut>,
    _dirs: Vec<tempfile::TempDir>,
    alice: Client,
    bob: Client,
    carol: Client,
    net: NetworkId,
}

/// alice, bob and carol on "fnet"; alice and bob in #general, carol not.
async fn setup() -> Net {
    let mem = Arc::new(MemTransport::new());
    let (alice_t, bob_t) = (Cut::new(mem.clone()), Cut::new(mem.clone()));
    let dirs: Vec<tempfile::TempDir> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let alice = client(alice_t.clone(), dirs[0].path()).await;
    let bob = client(bob_t.clone(), dirs[1].path()).await;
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
    Net { mem, alice_t, bob_t, _dirs: dirs, alice, bob, carol, net }
}

async fn general(c: &Client, net: NetworkId) -> BufferId {
    c.resolve_channel(net, "#general").await.unwrap()
}

/// Recognizable, incompressible-looking bytes.
fn content(len: usize) -> Vec<u8> {
    let mut x: u32 = 0x1234_5678;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}

#[tokio::test]
async fn file_roundtrip_in_a_channel() {
    let n = setup().await;
    let g = general(&n.alice, n.net).await;
    let data = content(2 * CHUNK_LEN + 1234);
    let id = n
        .alice
        .send_file_bytes(&g, "quarterly report.pdf", data.clone(), "the numbers", None)
        .await
        .unwrap();
    // My own line: cached, never needs the server.
    let mine = n.alice.history(&g, 10).await.unwrap();
    let mine = mine.iter().find(|l| l.id == Some(id)).unwrap();
    let f = mine.file.as_ref().unwrap();
    assert_eq!((f.name.as_str(), f.mime.as_str(), f.size, f.cached), (
        "quarterly report.pdf",
        "application/pdf",
        data.len() as u64,
        true
    ));
    assert_eq!(mine.text, "the numbers");

    poll(&[&n.alice, &n.bob, &n.carol]).await;
    let bg = general(&n.bob, n.net).await;
    let lines = n.bob.history(&bg, 10).await.unwrap();
    let line = lines.iter().find(|l| l.id == Some(id)).expect("bob got the file line");
    let f = line.file.as_ref().unwrap();
    assert_eq!((f.size, f.cached), (data.len() as u64, false));
    assert_eq!(line.text, "the numbers");
    assert_eq!(n.bob.fetch_file(&bg, id).await.unwrap(), data);
    // Now cached: works with the server gone.
    let line = n.bob.history(&bg, 10).await.unwrap().into_iter().find(|l| l.id == Some(id)).unwrap();
    assert!(line.file.unwrap().cached);
    n.bob_t.down.store(true, Ordering::SeqCst);
    assert_eq!(n.bob.fetch_file(&bg, id).await.unwrap(), data);
    n.bob_t.down.store(false, Ordering::SeqCst);

    // Searchable by name.
    let hits = n.bob.search("quarterly", Some(&bg), 10).await.unwrap();
    assert_eq!(hits.len(), 1);

    // carol isn't in the channel: no line anywhere.
    for b in n.carol.buffers().await {
        let h = n.carol.history(&b.id, 100).await.unwrap();
        assert!(h.iter().all(|l| l.file.is_none()));
    }

    // The server holds neither the bytes nor the name.
    let probe = &data[CHUNK_LEN + 100..CHUNK_LEN + 132];
    for blob in n.mem.dump_all() {
        assert!(!blob.windows(probe.len()).any(|w| w == probe), "plaintext on the server");
        assert!(!blob.windows(9).any(|w| w == b"quarterly"), "name on the server");
    }
}

#[tokio::test]
async fn save_never_overwrites_and_empty_files_work() {
    let n = setup().await;
    let g = general(&n.alice, n.net).await;
    let id = n.alice.send_file_bytes(&g, "../notes.txt", b"hello".to_vec(), "", None).await.unwrap();
    let empty = n.alice.send_file_bytes(&g, "empty", vec![], "", None).await.unwrap();
    poll(&[&n.alice, &n.bob]).await;
    let bg = general(&n.bob, n.net).await;
    let out = tempfile::tempdir().unwrap();
    let p1 = n.bob.save_file(&bg, id, out.path()).await.unwrap();
    let p2 = n.bob.save_file(&bg, id, out.path()).await.unwrap();
    assert_eq!(p1, out.path().join("_notes.txt"), "path separators can't escape the dir");
    assert_eq!(p2, out.path().join("_notes (1).txt"));
    assert_eq!(std::fs::read(&p2).unwrap(), b"hello");
    assert_eq!(n.bob.fetch_file(&bg, empty).await.unwrap(), Vec::<u8>::new());
}

#[tokio::test]
async fn expired_chunks_and_offline_uploads_fail_clearly() {
    let n = setup().await;
    let g = general(&n.alice, n.net).await;
    let id = n.alice.send_file_bytes(&g, "a.png", content(1000), "", None).await.unwrap();
    poll(&[&n.alice, &n.bob]).await;
    let bg = general(&n.bob, n.net).await;
    n.bob_t.no_slots.store(true, Ordering::SeqCst);
    let e = n.bob.fetch_file(&bg, id).await.unwrap_err().to_string();
    assert!(e.contains("a.png is no longer on the server"), "{e}");

    n.alice_t.down.store(true, Ordering::SeqCst);
    let before = n.alice.history(&g, 100).await.unwrap().len();
    let e = n.alice.send_file_bytes(&g, "b.png", content(1000), "", None).await.unwrap_err();
    assert!(matches!(e, ClientError::Offline(_)), "{e:?}");
    assert_eq!(n.alice.history(&g, 100).await.unwrap().len(), before, "no line for a failed upload");
}

#[tokio::test]
async fn too_large_and_not_a_file() {
    let n = setup().await;
    let g = general(&n.alice, n.net).await;
    let e = n
        .alice
        .send_file_bytes(&g, "big.bin", vec![0; MAX_FILE_SIZE as usize + 1], "", None)
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("file too large"), "{e}");
    let dir = tempfile::tempdir().unwrap();
    let e = n.alice.send_file(&g, dir.path(), "", None).await.unwrap_err().to_string();
    assert!(e.contains("is not a file"), "{e}");
    let f = dir.path().join("photo.JPG");
    std::fs::write(&f, b"\xFF\xD8\xFFjpeg").unwrap();
    let id = n.alice.send_file(&g, &f, "", None).await.unwrap();
    let l = n.alice.history(&g, 10).await.unwrap().into_iter().find(|l| l.id == Some(id)).unwrap();
    assert_eq!(l.file.unwrap().mime, "image/jpeg");
}
