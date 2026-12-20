//! Webhooks end to end (SPEC §8.12): a real `rainshadow-server` over HTTP, two clients with
//! the default `HttpTransport`, and the real sealer (`rainshadow-hook`), once called directly
//! as `send` would and once behind its `serve` endpoint taking a GitHub-signed POST.
//!
//! Checks that an entry reaches both members formatted, that a removal moves the hook to a
//! new key the sealer picks up on its own (one 409, one refetch), that the serve endpoint
//! refuses an unsigned POST, and that the server's database holds neither the payload text
//! nor any of the link's secrets.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use std::sync::Mutex;

use rainshadow_core::push::PushSettings;
use rainshadow_core::{BufferId, Client, ClientConfig, Event, LineKind, NetworkId};
use rainshadow_hook::Sealer;
use rainshadow_hook::serve::{Gate, router};
use rainshadow_proto::hook::HookBody;
use rainshadow_proto::invite::HookLink;
use rainshadow_proto::wake::{ApnsEnv, KeyPair, PreviewTier, PushAddress, WakeLevel};
use rainshadow_push::{Limits, Push, PushOutcome, Pusher, Relay, RelayKeys};
use rainshadow_server::{AppState, Clock, Db, ServerConfig, SystemClock};

const BOB_TOKEN: [u8; 32] = [0x5a; 32];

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
        Limits { batch_window: Duration::ZERO, cap_window: Duration::from_millis(1), token_window: Duration::from_millis(1), ..Limits::default() },
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, rainshadow_push::router(relay)).await.unwrap() });
    url
}

async fn pushes(rec: &Recorder, want: usize) -> Vec<Push> {
    for _ in 0..100 {
        if rec.0.lock().unwrap().len() >= want {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    std::mem::take(&mut *rec.0.lock().unwrap())
}

const PUSH_TEXT: &str = "Fix the kelp parser";
const SECRET: &[u8] = b"github-shared-secret";

async fn start_server(dir: &Path, relay: &str) -> String {
    let db = Db::open(dir.join("rainshadow.db").to_str().unwrap()).unwrap();
    let ticket = rainshadow_server::mint_ticket(&db, SystemClock.now()).unwrap();
    let state = AppState::new(db, ServerConfig { push_relays: vec![relay.to_string()], ..Default::default() }, SystemClock);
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

async fn hook_lines(c: &Client, b: &BufferId, name: &str) -> Vec<String> {
    c.history(b, 200)
        .await
        .unwrap()
        .into_iter()
        .filter(|l| l.kind == LineKind::Privmsg && l.nick == format!("~{name}") && l.from.is_none())
        .map(|l| l.text)
        .collect()
}

async fn chan(c: &Client, net: NetworkId, name: &str) -> BufferId {
    c.resolve_channel(net, name).await.unwrap()
}

fn sign(body: &[u8]) -> String {
    use hmac::{Hmac, Mac};
    let mut mac = <Hmac<sha2::Sha256> as Mac>::new_from_slice(SECRET).unwrap();
    mac.update(body);
    format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_webhook_reaches_the_channel_sealed_and_survives_a_removal() {
    let sdir = tempfile::tempdir().unwrap();
    let relay_key = KeyPair::generate();
    let rec = Arc::new(Recorder::default());
    let relay = start_relay(&relay_key, rec.clone()).await;
    let create = start_server(sdir.path(), &relay).await;
    let dirs: Vec<tempfile::TempDir> = (0..2).map(|_| tempfile::tempdir().unwrap()).collect();
    let alice = client(dirs[0].path(), &relay).await;
    let bob = client(dirs[1].path(), &relay).await;
    // bob's phone wants every line.
    bob.set_push(Some(PushSettings {
        relay_url: relay.clone(),
        relay_key_id: 7,
        relay_public_key: relay_key.public_key(),
        address: PushAddress::apns(BOB_TOKEN.to_vec(), ApnsEnv::Sandbox),
        tier: PreviewTier::Activity,
        level: WakeLevel::All,
    }))
    .await
    .unwrap();
    let net = alice.create_network(&create, "kpod", "alicenick").await.unwrap();
    let inv = alice.create_invite(net).await.unwrap();
    bob.join_network(&inv, "bobnick").await.unwrap();
    poll(&[&alice, &bob]).await;
    let ch = alice.create_channel(net, "#builds", false).await.unwrap();
    poll(&[&alice, &bob]).await;
    bob.join_channel(net, "#builds").await.unwrap();
    poll(&[&alice, &bob]).await;
    let bch = chan(&bob, net, "#builds").await;

    // alice makes the hook; bob learns it from the channel, republishes his cap with a slot
    // for it, and a member registers that at the server.
    let link = alice.hook_add(&ch, "ci").await.unwrap();
    poll(&[&alice, &bob]).await;
    poll(&[&alice, &bob]).await;
    assert_eq!(bob.hooks(&bch).await.unwrap().len(), 1);
    let link = HookLink::parse(&link).unwrap();
    let _ = pushes(&rec, 0).await; // whatever the cap exchange woke so far

    // `rainshadow-hook send`: the real sealer against the real server.
    let sealer = Arc::new(Sealer::new(link.clone()).unwrap());
    let push = serde_json::json!({
        "ref": "refs/heads/main",
        "pusher": {"name": "orca"},
        "repository": {"full_name": "jpod/kelp"},
        "commits": [{}],
        "head_commit": {"message": PUSH_TEXT}
    });
    let body = HookBody::new(
        "application/json".into(),
        vec![("x-github-event".into(), "push".into())],
        serde_json::to_vec(&push).unwrap(),
    );
    let d = sealer.deliver(&body).await.unwrap();
    assert!(d.seq >= 1);
    assert_eq!(d.counter, 0);
    // The server woke bob's phone through the relay, with no preview (it has nothing to say).
    let got = pushes(&rec, 1).await;
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].token(), BOB_TOKEN);
    assert!(got[0].preview.is_none());
    poll(&[&alice, &bob]).await;
    let want = format!("orca pushed 1 commit to jpod/kelp:main: {PUSH_TEXT}");
    assert_eq!(hook_lines(&alice, &ch, "ci").await, vec![want.clone()]);
    assert_eq!(hook_lines(&bob, &bch, "ci").await, vec![want.clone()]);

    // `rainshadow-hook serve` in front: a GitHub-signed POST is taken, an unsigned one is not.
    let app = router(Gate { sealer: sealer.clone(), secret: Some(SECRET.to_vec()), bearer: None, open: false });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let serve_url = format!("http://{}/github", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let http = reqwest::Client::new();
    let raw = serde_json::to_vec(&serde_json::json!({"text": "deploy done"})).unwrap();
    let r = http.post(&serve_url).header("content-type", "application/json").body(raw.clone()).send().await.unwrap();
    assert_eq!(r.status().as_u16(), 401, "unsigned");
    let r = http
        .post(&serve_url)
        .header("content-type", "application/json")
        .header("x-hub-signature-256", sign(&raw))
        .body(raw.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 202, "signed");
    poll(&[&alice, &bob]).await;
    assert_eq!(hook_lines(&bob, &bch, "ci").await, vec![want.clone(), "deploy done".to_string()]);

    // bob leaves; alice's client commits his removal, rotates the hook's key and re-points.
    // The sealer's cached pointer is now stale: its next delivery gets a 409, rereads the
    // pointer (chain of two, still rooted in the link), and lands in the new epoch.
    bob.part(&bch, None).await.unwrap();
    poll(&[&alice, &bob]).await;
    assert_eq!(alice.hooks(&ch).await.unwrap()[0].rotations, 1);
    let before = sealer.continuity().unwrap();
    let d = sealer.deliver(&HookBody::new("text/plain".into(), vec![], b"after bob".to_vec())).await.unwrap();
    assert_eq!(d.counter, 1, "sealed under the new pointer");
    assert_ne!(sealer.continuity().unwrap(), before, "the sealer followed the rotation");
    poll(&[&alice, &bob]).await;
    assert_eq!(hook_lines(&alice, &ch, "ci").await.last().unwrap(), "after bob");
    assert!(bob.hooks(&bch).await.is_err() || hook_lines(&bob, &bch, "ci").await.len() == 2, "bob is out");

    // The maker takes the hook back (as after a hijack): a root-signed link. The same
    // long-running sealer follows it: the chain grew, it didn't fork.
    alice.t_reclaim_hook(&ch, "ci").await.unwrap();
    let before = sealer.continuity().unwrap();
    // The epoch didn't move, so a delivery alone wouldn't reread the pointer; read it.
    sealer.pointer().await.expect("the reclaimed chain extends what the sealer remembers");
    assert_ne!(sealer.continuity().unwrap(), before, "the sealer followed the root's link");
    let d = sealer.deliver(&HookBody::new("text/plain".into(), vec![], b"after reclaim".to_vec())).await.unwrap();
    assert_eq!(d.counter, 1);
    poll(&[&alice]).await;
    assert_eq!(hook_lines(&alice, &ch, "ci").await.last().unwrap(), "after reclaim");

    // The database: sealed entries only, no payload text, none of the link's secrets, the
    // token only as a hash.
    let db = rusqlite::Connection::open_with_flags(
        sdir.path().join("rainshadow.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let mut blobs: Vec<Vec<u8>> = Vec::new();
    for sql in ["SELECT payload FROM entries", "SELECT pointer FROM hooks", "SELECT token_hash FROM hooks"] {
        let mut st = db.prepare(sql).unwrap();
        for b in st.query_map([], |r| r.get::<_, Vec<u8>>(0)).unwrap() {
            blobs.push(b.unwrap());
        }
    }
    let has = |needle: &[u8]| blobs.iter().any(|b| b.windows(needle.len()).any(|w| w == needle));
    assert!(!has(PUSH_TEXT.as_bytes()));
    assert!(!has(b"deploy done"));
    assert!(!has(b"after bob"));
    assert!(!has(link.token.as_bytes()));
    assert!(!has(link.attest.as_bytes()));
    assert!(has(&rainshadow_proto::kdf::key_hash(link.token.as_bytes())));
}
