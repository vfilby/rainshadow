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

use rainshadow_core::{BufferId, Client, ClientConfig, Event, LineKind, NetworkId};
use rainshadow_hook::Sealer;
use rainshadow_hook::serve::{Gate, router};
use rainshadow_proto::hook::HookBody;
use rainshadow_proto::invite::HookLink;
use rainshadow_server::{AppState, Clock, Db, ServerConfig, SystemClock};

const PUSH_TEXT: &str = "Fix the kelp parser";
const SECRET: &[u8] = b"github-shared-secret";

async fn start_server(dir: &Path) -> String {
    let db = Db::open(dir.join("rainshadow.db").to_str().unwrap()).unwrap();
    let ticket = rainshadow_server::mint_ticket(&db, SystemClock.now()).unwrap();
    let state = AppState::new(db, ServerConfig::default(), SystemClock);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let link = rainshadow_proto::invite::CreateLink::new(&url, &ticket).unwrap().to_url();
    tokio::spawn(async move { axum::serve(listener, rainshadow_server::router(state)).await.unwrap() });
    link
}

async fn client(dir: &Path) -> Client {
    let mut cfg = ClientConfig::new(dir.to_path_buf());
    cfg.poll_interval = Duration::from_millis(100);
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
        .filter(|l| l.kind == LineKind::Privmsg && l.nick == name && l.from.is_none())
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
    let create = start_server(sdir.path()).await;
    let dirs: Vec<tempfile::TempDir> = (0..2).map(|_| tempfile::tempdir().unwrap()).collect();
    let alice = client(dirs[0].path()).await;
    let bob = client(dirs[1].path()).await;
    let net = alice.create_network(&create, "kpod", "alicenick").await.unwrap();
    let inv = alice.create_invite(net).await.unwrap();
    bob.join_network(&inv, "bobnick").await.unwrap();
    poll(&[&alice, &bob]).await;
    let ch = alice.create_channel(net, "#builds", false).await.unwrap();
    poll(&[&alice, &bob]).await;
    bob.join_channel(net, "#builds").await.unwrap();
    poll(&[&alice, &bob]).await;
    let bch = chan(&bob, net, "#builds").await;

    // alice makes the hook; bob learns it from the channel.
    let link = alice.hook_add(&ch, "ci").await.unwrap();
    poll(&[&alice, &bob]).await;
    assert_eq!(bob.hooks(&bch).await.unwrap().len(), 1);
    let link = HookLink::parse(&link).unwrap();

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
    poll(&[&alice, &bob]).await;
    let want = format!("orca pushed 1 commit to jpod/kelp:main: {PUSH_TEXT}");
    assert_eq!(hook_lines(&alice, &ch, "ci").await, vec![want.clone()]);
    assert_eq!(hook_lines(&bob, &bch, "ci").await, vec![want.clone()]);

    // `rainshadow-hook serve` in front: a GitHub-signed POST is taken, an unsigned one is not.
    let app = router(Gate { sealer: sealer.clone(), secret: Some(SECRET.to_vec()), bearer: None });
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
