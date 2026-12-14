//! IDs stay out of URL paths (SPEC §6.2, issue #9). Reverse proxies log request lines next
//! to client IPs, so a current client puts mailbox, slot, KP store, invite and network IDs in
//! headers or bodies, never in the path or query. An in-process `rainshadow-server` records
//! every request line it receives.
//!
//! The same server can also pose as an older release (no ID-free routes, no `features` in
//! `/v2/info`): clients must then fall back to the legacy path routes, and notice when a
//! server they already talked to is replaced by such a release.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use rainshadow_core::transport::{AppendOutcome, HttpTransport, Transport, WriteAuth};
use rainshadow_core::{Client, ClientConfig, Event};
use rainshadow_proto::api;
use rainshadow_proto::ids::{MailboxId, Secret32};
use rainshadow_proto::kdf;
use rainshadow_server::{AppState, Clock, Db, ServerConfig, SystemClock};

/// What the server saw.
#[derive(Default)]
struct Seen {
    /// Request targets (path and query) in arrival order.
    targets: Mutex<Vec<String>>,
    /// Pose as a release from before ID-free routes.
    old: AtomicBool,
}

impl Seen {
    fn targets(&self) -> Vec<String> {
        self.targets.lock().unwrap().clone()
    }
    fn clear(&self) {
        self.targets.lock().unwrap().clear();
    }
}

struct Server {
    url: String,
    /// A creation link for the client flow.
    create_link: String,
    /// A creation ticket for the raw-transport walk.
    ticket: String,
    seen: Arc<Seen>,
    _dir: tempfile::TempDir,
}

/// Paths that carry IDs in headers, which an older server doesn't have.
fn header_route(path: &str) -> bool {
    api::ID_FREE_PATHS.contains(&path)
        && ![api::INFO_PATH, api::NETWORKS_PATH, api::FETCH_PATH].contains(&path)
}

/// Records each request. When posing as an old server, answers the ID-free routes like a
/// router that lacks them (404 `not_found`) and drops `features` from `/v2/info`.
async fn record(seen: Arc<Seen>, req: Request, next: Next) -> Response {
    let target = req
        .uri()
        .path_and_query()
        .map(|p| p.to_string())
        .unwrap_or_default();
    seen.targets.lock().unwrap().push(target);
    let path = req.uri().path().to_string();
    if !seen.old.load(Ordering::Relaxed) {
        return next.run(req).await;
    }
    if header_route(&path) {
        return (
            StatusCode::NOT_FOUND,
            axum::Json(serde_json::json!({ "error": "not_found" })),
        )
            .into_response();
    }
    let resp = next.run(req).await;
    if path != api::INFO_PATH {
        return resp;
    }
    let (mut parts, body) = resp.into_parts();
    let bytes = axum::body::to_bytes(body, 1 << 20).await.unwrap();
    let mut info: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    info.as_object_mut().unwrap().remove("features");
    parts.headers.remove(axum::http::header::CONTENT_LENGTH);
    Response::from_parts(parts, Body::from(serde_json::to_vec(&info).unwrap()))
}

async fn start_server(old: bool) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("s.db").to_str().unwrap()).unwrap();
    let now = SystemClock.now();
    let flow_ticket = rainshadow_server::mint_ticket(&db, now).unwrap();
    let ticket = rainshadow_server::mint_ticket(&db, now).unwrap();
    let state = AppState::new(db, ServerConfig::default(), SystemClock);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let create_link = rainshadow_proto::invite::CreateLink::new(&url, &flow_ticket)
        .unwrap()
        .to_url();
    let seen = Arc::new(Seen::default());
    seen.old.store(old, Ordering::Relaxed);
    let s = seen.clone();
    let app =
        rainshadow_server::router(state).layer(axum::middleware::from_fn(move |req, next| {
            record(s.clone(), req, next)
        }));
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    Server {
        url,
        create_link,
        ticket,
        seen,
        _dir: dir,
    }
}

async fn client(dir: &std::path::Path) -> Client {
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

/// Three clients through a network's life: creation, two joins, a channel, messages, a
/// kick (key rotation) and more messages afterwards.
async fn client_flow(server: &Server) {
    let dirs: Vec<tempfile::TempDir> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let alice = client(dirs[0].path()).await;
    let bob = client(dirs[1].path()).await;
    let carol = client(dirs[2].path()).await;
    let net = alice
        .create_network(&server.create_link, "jpod", "tahlequah")
        .await
        .unwrap();
    for (c, nick) in [(&bob, "blackberry"), (&carol, "ruffles")] {
        let link = alice.create_invite(net).await.unwrap();
        c.join_network(&link, nick).await.unwrap();
        poll(&[&alice, c]).await;
    }
    poll(&[&alice, &bob, &carol]).await;
    let chan = alice.create_channel(net, "#kelp", false).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    assert_eq!(bob.join_channel(net, "#kelp").await.unwrap(), chan);
    assert_eq!(carol.join_channel(net, "#kelp").await.unwrap(), chan);
    poll(&[&alice, &bob, &carol]).await;
    alice.send(&chan, "the pod surfaces", None).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    alice.kick_from_network(net, "ruffles", None).await.unwrap();
    poll(&[&alice, &bob]).await;
    carol.poll_once().await.unwrap();
    bob.send(&chan, "still here", None).await.unwrap();
    poll(&[&alice, &bob]).await;
    let lines = alice.history(&chan, 50).await.unwrap();
    assert!(lines.iter().any(|l| l.text == "still here"), "{lines:?}");
}

/// Every [`Transport`] operation once, on a fresh transport, checking the answers.
async fn transport_walk(server: &Server) {
    let t = HttpTransport::new(&server.url).unwrap();
    let key = Secret32::random();
    let net = t
        .create_network(&server.ticket, kdf::key_hash(key.as_bytes()))
        .await
        .unwrap();
    assert!(t.key_status(&net, &key).await.unwrap().valid);
    assert!(
        t.key_probe(&net, kdf::key_probe(&kdf::key_hash(key.as_bytes())))
            .await
            .unwrap()
    );
    let auth = WriteAuth::Network {
        net,
        key: key.clone(),
    };
    let id = MailboxId::random();
    let stored = kdf::scoped_id(&net, &id);
    let r = t
        .append(&auth, &id, b"entry".to_vec(), false)
        .await
        .unwrap();
    assert!(matches!(r, AppendOutcome::Appended { seq: 1, .. }), "{r:?}");
    assert_eq!(t.fetch(&stored, 0, 10).await.unwrap().entries.len(), 1);
    assert_eq!(
        t.fetch_batch(&[(stored, 0)], 10).await.unwrap()[0]
            .entries
            .len(),
        1
    );
    t.put_slot(&net, &key, &id, b"slot".to_vec()).await.unwrap();
    assert_eq!(t.get_slot(&stored).await.unwrap().unwrap(), b"slot");
    assert_eq!(t.get_slot(&MailboxId::random()).await.unwrap(), None);
    assert_eq!(
        t.kp_deposit(&net, &key, &id, vec![b"kp1".to_vec(), b"kp2".to_vec()])
            .await
            .unwrap(),
        2
    );
    assert_eq!(t.kp_count(&stored).await.unwrap(), 2);
    assert!(t.kp_claim(&net, &key, &id).await.unwrap().is_some());
    let inv = MailboxId::random();
    let ik = Secret32::random();
    t.register_invite(&net, &key, &inv, kdf::key_hash(ik.as_bytes()), 600)
        .await
        .unwrap();
    let r = t
        .append(
            &WriteAuth::Invite { key: ik.clone() },
            &inv,
            b"join".to_vec(),
            false,
        )
        .await
        .unwrap();
    assert!(matches!(r, AppendOutcome::Appended { .. }), "{r:?}");
    t.revoke_invite(&inv, &ik).await.unwrap();
    t.rotate_key(&net, &key, kdf::key_hash(Secret32::random().as_bytes()))
        .await
        .unwrap();
}

fn path_of(target: &str) -> &str {
    target.split('?').next().unwrap()
}

/// A current client against a current server: every request line it sends is one of the
/// fixed ID-free paths, and a query carries only the read cursor and page size.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ids_never_appear_in_request_paths() {
    let server = start_server(false).await;
    client_flow(&server).await;
    transport_walk(&server).await;

    let targets = server.seen.targets();
    assert!(
        targets.len() > 50,
        "the flow made {} requests",
        targets.len()
    );
    for t in &targets {
        assert!(
            api::ID_FREE_PATHS.contains(&path_of(t)),
            "ID-bearing path: {t}"
        );
        if let Some((_, q)) = t.split_once('?') {
            for kv in q.split('&') {
                let k = kv.split('=').next().unwrap();
                assert!(["after", "limit"].contains(&k), "query carries {kv}: {t}");
                assert!(kv.len() < 30, "query value too long to be a cursor: {t}");
            }
        }
    }
    // Every ID-free route was exercised.
    for p in api::ID_FREE_PATHS {
        assert!(targets.iter().any(|t| path_of(t) == *p), "{p} never used");
    }
}

/// A current client against a server from before ID-free routes: it reads `/v2/info` once,
/// sees no feature, and uses the legacy path routes for everything, never trying an
/// ID-free route it would get a 404 from.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn clients_fall_back_to_path_routes_on_older_servers() {
    let server = start_server(true).await;
    client_flow(&server).await;
    server.seen.clear();
    transport_walk(&server).await;

    let targets = server.seen.targets();
    let infos = targets
        .iter()
        .filter(|t| path_of(t) == api::INFO_PATH)
        .count();
    assert_eq!(infos, 1, "the answer is cached per server: {targets:?}");
    for t in &targets {
        assert!(!header_route(path_of(t)), "tried an ID-free route: {t}");
    }
    assert!(
        targets
            .iter()
            .any(|t| t.starts_with("/v2/n/") && path_of(t) != api::NETWORKS_PATH)
    );
}

/// A server replaced by an older release while a client runs: the first ID-free request
/// gets a 404, the client reads `/v2/info` again and retries on the legacy path. Once the
/// server is upgraded again, the next `/v2/info` read moves the client back.
#[tokio::test(flavor = "multi_thread")]
async fn a_downgraded_server_is_noticed_without_failing_a_request() {
    let server = start_server(false).await;
    let t = HttpTransport::new(&server.url).unwrap();
    let key = Secret32::random();
    let net = t
        .create_network(&server.ticket, kdf::key_hash(key.as_bytes()))
        .await
        .unwrap();
    let auth = WriteAuth::Network {
        net,
        key: key.clone(),
    };
    let id = MailboxId::random();
    t.append(&auth, &id, b"one".to_vec(), false).await.unwrap();
    assert_eq!(
        path_of(server.seen.targets().last().unwrap()),
        api::NET_MAILBOX_PATH
    );

    server.seen.old.store(true, Ordering::Relaxed);
    server.seen.clear();
    let r = t.append(&auth, &id, b"two".to_vec(), false).await.unwrap();
    assert!(matches!(r, AppendOutcome::Appended { seq: 2, .. }), "{r:?}");
    let seen: Vec<String> = server
        .seen
        .targets()
        .iter()
        .map(|t| path_of(t).to_string())
        .collect();
    assert_eq!(seen[..2], [api::NET_MAILBOX_PATH, api::INFO_PATH]);
    assert_eq!(seen[2], api::net_mailbox_path(&net, &id));

    server.seen.old.store(false, Ordering::Relaxed);
    t.info().await.unwrap();
    server.seen.clear();
    t.append(&auth, &id, b"three".to_vec(), false)
        .await
        .unwrap();
    let seen: Vec<String> = server
        .seen
        .targets()
        .iter()
        .map(|t| path_of(t).to_string())
        .collect();
    assert_eq!(seen, [api::NET_MAILBOX_PATH]);
}
