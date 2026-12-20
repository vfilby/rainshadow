//! Notifications end to end (SPEC §8.9): a real `rainshadow-server` and a real
//! `rainshadow-push` relay over HTTP, clients with the default `HttpTransport` and
//! `HttpWakeSink`. APNs is replaced by a recorder behind the relay's `Pusher` trait.
//!
//! Checks that a mention reaches the relay as one push for the right device with a preview
//! only the recipient's notify key opens, that unmentioned lines don't wake a `Direct`
//! member, and that the server's files never hold the APNs token or the relay URL.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rainshadow_core::push::PushSettings;
use rainshadow_core::{BufferId, Client, ClientConfig, Event};
use rainshadow_proto::wake::{ApnsEnv, KeyPair, PreviewTier, PushAddress, WakeLevel, open_preview};
use rainshadow_push::{Limits, Push, PushOutcome, Pusher, Relay, RelayKeys};
use rainshadow_server::{AppState, Clock, Db, ServerConfig, SystemClock};

const TOKEN: [u8; 32] = [0x5a; 32];

#[derive(Default)]
struct Recorder(Mutex<Vec<Push>>);

#[async_trait::async_trait]
impl Pusher for Recorder {
    async fn push(&self, push: Push) -> PushOutcome {
        self.0.lock().unwrap().push(push);
        PushOutcome::Sent
    }
}

async fn start_relay(key: &KeyPair, rec: Arc<Recorder>) -> String {
    let relay = Relay::new(
        RelayKeys::new(vec![(7, KeyPair::from_seed(*key.seed()))]),
        rec,
        Limits {
            batch_window: Duration::ZERO,
            cap_window: Duration::from_millis(1),
            token_window: Duration::from_millis(1),
            ..Limits::default()
        },
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, rainshadow_push::router(relay)).await.unwrap() });
    url
}

async fn start_server(dir: &Path) -> String {
    let db = Db::open(dir.join("rainshadow.db").to_str().unwrap()).unwrap();
    let ticket = rainshadow_server::mint_ticket(&db, SystemClock.now()).unwrap();
    let state = AppState::new(
        db,
        ServerConfig::default(),
        SystemClock,
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let link = rainshadow_proto::invite::CreateLink::new(&url, &ticket).unwrap().to_url();
    tokio::spawn(async move { axum::serve(listener, rainshadow_server::router(state)).await.unwrap() });
    link
}

async fn client(dir: &Path, relay: &str) -> Client {
    let mut cfg = ClientConfig::new(dir.to_path_buf());
    cfg.poll_interval = Duration::from_millis(100);
    cfg.push_relays = vec![relay.to_string()];
    // Some jitter, so the ordering check below means something.
    cfg.wake_jitter = Duration::from_millis(300);
    Client::open(cfg).await.unwrap()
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

async fn pushes(rec: &Recorder, want: usize) -> Vec<Push> {
    for _ in 0..100 {
        if rec.0.lock().unwrap().len() >= want {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // Anything extra would have arrived by now too.
    tokio::time::sleep(Duration::from_millis(100)).await;
    std::mem::take(&mut *rec.0.lock().unwrap())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_mention_reaches_the_relay_and_only_bob_can_read_it() {
    let sdir = tempfile::tempdir().unwrap();
    let link = start_server(sdir.path()).await;
    let relay_key = KeyPair::generate();
    let rec = Arc::new(Recorder::default());
    let relay = start_relay(&relay_key, rec.clone()).await;

    let dirs: Vec<tempfile::TempDir> = (0..2).map(|_| tempfile::tempdir().unwrap()).collect();
    let alice = client(dirs[0].path(), &relay).await;
    let bob = client(dirs[1].path(), &relay).await;
    let net = alice.create_network(&link, "jpod", "tahlequah").await.unwrap();
    let invite = alice.create_invite(net).await.unwrap();
    bob.join_network(&invite, "blackberry").await.unwrap();
    alice.poll_once().await.unwrap();
    bob.poll_once().await.unwrap();
    let general = alice.create_channel(net, "#general", false).await.unwrap();
    bob.join_channel(net, "#general").await.unwrap();
    poll(&[&alice, &bob]).await;

    bob.set_push(Some(PushSettings {
        relay_url: relay.clone(),
        relay_key_id: 7,
        relay_public_key: relay_key.public_key(),
        address: PushAddress::apns(TOKEN.to_vec(), ApnsEnv::Sandbox),
        tier: PreviewTier::Full,
        level: WakeLevel::Direct,
    }))
    .await
    .unwrap();
    poll(&[&alice, &bob]).await;

    alice.send(&general, "kelp forest at slack tide", None).await.unwrap();
    assert!(pushes(&rec, 1).await.is_empty(), "Direct: no wake without a mention");

    alice.send(&general, "blackberry: they're here", None).await.unwrap();
    let got = pushes(&rec, 1).await;
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].token(), TOKEN);
    assert_eq!(got[0].env(), Some(ApnsEnv::Sandbox));
    let sealed = got[0].preview.clone().expect("Full tier: a preview");
    let keys = bob.push_notify_keys().await;
    let k = keys
        .iter()
        .find(|k| open_preview(&KeyPair::from_seed(k.seed), &k.cap, &sealed).is_ok())
        .expect("bob's notify key for #general opens it");
    let o = open_preview(&KeyPair::from_seed(k.seed), &k.cap, &sealed).unwrap();
    assert_eq!(o.preview.text.as_deref(), Some("blackberry: they're here"));
    assert_eq!(o.preview.channel.as_deref(), Some("#general"));
    // Signed by alice's device, which bob's roster for that cap lists (#16).
    let rosters = bob.push_rosters().await;
    let r = rosters.iter().find(|r| r.cap_ref == rainshadow_proto::wake::cap_ref(&k.cap)).unwrap();
    let shown = rainshadow_core::push::verify_preview(&o, r).expect("a member's signed preview shows");
    assert_eq!(shown.channel.as_deref(), Some("#general"));
    assert!(open_preview(&KeyPair::generate(), &k.cap, &sealed).is_err());
    assert!(open_preview(&KeyPair::from_seed(k.seed), &[], &sealed).is_err(), "bound to the cap");

    // A query line always wakes.
    let q = alice.open_query(net, "blackberry").await.unwrap();
    pushes(&rec, 1).await; // the query invitation
    poll(&[&alice, &bob]).await;
    alice.send(&q, "psst", None).await.unwrap();
    assert_eq!(pushes(&rec, 1).await.len(), 1);
    assert!(matches!(q, BufferId::Query { .. }));

    // Lines in a row: each its own push (no collapse), in the order they were sent, despite
    // the random delay before each wake: the client spaces wakes for one cap out, and the
    // relay pushes a device's wakes in arrival order.
    let lines = ["one", "two", "three", "four"];
    for l in lines {
        alice.send(&q, l, None).await.unwrap();
    }
    let got = pushes(&rec, lines.len()).await;
    assert_eq!(got.len(), lines.len(), "{got:?}");
    assert!(got.iter().all(|p| !p.collapse && p.folded == 1 && !p.paused));
    let keys = bob.push_notify_keys().await;
    let texts: Vec<String> = got
        .iter()
        .map(|p| {
            let sealed = p.preview.clone().expect("a preview per line");
            keys.iter()
                .find_map(|k| open_preview(&KeyPair::from_seed(k.seed), &k.cap, &sealed).ok())
                .expect("bob's query key opens it")
                .preview
                .text
                .unwrap()
        })
        .collect();
    assert_eq!(texts, lines);

    // The server never sees the token or the relay: they travel inside MLS.
    let relay_host = relay.trim_start_matches("http://").to_string();
    let hex: String = TOKEN.iter().map(|b| format!("{b:02x}")).collect();
    for e in std::fs::read_dir(sdir.path()).unwrap().flatten() {
        let bytes = std::fs::read(e.path()).unwrap();
        for needle in [&TOKEN[..], hex.as_bytes(), relay_host.as_bytes()] {
            assert!(
                !bytes.windows(needle.len()).any(|w| w == needle),
                "{} holds push metadata",
                e.path().display()
            );
        }
    }
}
