//! IDs stay out of URL paths (SPEC §6.2, issue #9). Reverse proxies log request lines next
//! to client IPs, so a current client puts mailbox, slot, KP store, invite and network IDs in
//! headers or bodies, never in the path or query. An in-process `rainshadow-server` records
//! every request line it receives.
//!
//! The same server can also pose as an older release (no ID-free routes, no `features` in
//! `/v2/info`). Clients no longer have the legacy path routes such a server needs: they
//! refuse it with a clear error instead of putting IDs in paths.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use rainshadow_core::transport::{AppendOutcome, HttpTransport, Transport, TransportError, WriteAuth};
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
        .append(&auth, &id, b"entry".to_vec(), None)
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
    // KeyPackage stores are owner-bound (SPEC §6.2).
    let seed = [3u8; 32];
    let store = rainshadow_proto::kpstore::Store::derive(
        &Secret32::random(),
        &rainshadow_proto::ids::MemberId([1; 16]),
        &rainshadow_proto::kpstore::public_key(&seed),
    )
    .unwrap();
    let kid = store.keys.mailbox;
    let kps = vec![b"kp1".to_vec(), b"kp2".to_vec()];
    let sig = rainshadow_proto::kpstore::sign(&seed, &store.deposit_message(&kps, None));
    let r = t.kp_deposit(&net, &key, &kid, store.deposit_request(kps, None, sig)).await.unwrap();
    assert_eq!(r.count, 2);
    let sig = rainshadow_proto::kpstore::sign(&seed, &store.count_message());
    assert_eq!(t.kp_count(&net, &key, &kid, store.count_request(sig)).await.unwrap().count, 2);
    assert!(t.kp_claim(&net, &key, &kid, Some(&store.claim)).await.unwrap().is_some());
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
            None,
        )
        .await
        .unwrap();
    assert!(matches!(r, AppendOutcome::Appended { .. }), "{r:?}");
    t.revoke_invite(&inv, &ik).await.unwrap();
    // Webhooks (SPEC §8.12): make, read the pointer, submit, re-point, delete.
    {
        use rainshadow_core::transport::{HookRepointOutcome, HookSubmitOutcome};
        use rainshadow_proto::b64::B64;
        use rainshadow_proto::epoch::EpochKeys;
        use rainshadow_proto::hook::{self, HookBody, HookChain, HookCreateRequest, HookDeleteRequest, HookPointer, HookSigner, PointerRequest};
        let root = Secret32::random();
        let d1 = Secret32::random();
        let chain = HookChain::new(&root, &d1);
        let token = Secret32::random();
        let pointer = |n: u8, counter: u64| {
            let ek = EpochKeys::derive(&[n; 32]);
            let p = HookPointer {
                hook_id: chain.hook_id(),
                counter,
                hook_pk: hook::epoch_hook_keypair(&[n; 32]).public_key(),
                member_pk: ek.member_pub(),
                join_pk: ek.join_pub(),
                signed_ms: 1_000 + counter,
            };
            (PointerRequest::sign(&p, &ek.member, &chain, &d1), ek)
        };
        let (p0, _) = pointer(1, 0);
        let r = t
            .hook_create(&net, &key, HookCreateRequest { pointer: p0, token_hash: B64(kdf::key_hash(token.as_bytes()).to_vec()) })
            .await
            .unwrap();
        assert_eq!(r.wake_pk.0.len(), 32);
        let view = t.hook_pointer(&token, chain.hook_id()).await.unwrap();
        let (public, _) = view.verify(&chain.hook_id(), &hook::public_key(&root)).unwrap();
        let sealed = hook::seal_hook(&chain.hook_id(), &public.hook_pk, &HookBody::new(String::new(), vec![], b"hi".to_vec()), None).unwrap();
        assert!(matches!(t.hook_submit(&token, chain.hook_id(), sealed).await.unwrap(), HookSubmitOutcome::Appended { .. }));
        let (p1, ek1) = pointer(2, 1);
        assert_eq!(t.hook_repoint(&net, &key, p1).await.unwrap(), HookRepointOutcome::Ok);
        t.hook_wake(&net, &key, hook::HookWakeRequest::sign(&ek1.member, &chain.hook_id(), 1, &[])).await.unwrap();
        t.hook_delete(
            &net,
            &key,
            HookDeleteRequest {
                hook_id: B64(chain.hook_id().to_vec()),
                counter: 1,
                by: HookSigner::Member,
                sig: B64(hook::sign_delete(&ek1.member, &chain.hook_id(), 1)),
            },
        )
        .await
        .unwrap();
    }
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
/// sees no feature, and fails every ID-bearing operation with an error that says to update
/// the server. It never sends an ID in a path.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn clients_refuse_servers_without_ids_in_headers() {
    let server = start_server(true).await;
    let t = HttpTransport::new(&server.url).unwrap();
    let key = Secret32::random();
    let net = t
        .create_network(&server.ticket, kdf::key_hash(key.as_bytes()))
        .await
        .unwrap();
    let too_old = |e: TransportError| {
        assert!(
            matches!(&e, TransportError::Protocol(m) if m.contains("too old") && m.contains("update")),
            "{e:?}"
        );
    };
    too_old(t.key_status(&net, &key).await.unwrap_err());
    let auth = WriteAuth::Network {
        net,
        key: key.clone(),
    };
    too_old(
        t.append(&auth, &MailboxId::random(), b"x".to_vec(), None)
            .await
            .unwrap_err(),
    );
    too_old(t.get_slot(&MailboxId::random()).await.unwrap_err());

    // The client flow stops at the first ID-bearing request, with the same message.
    let dir = tempfile::tempdir().unwrap();
    let alice = client(dir.path()).await;
    let e = alice
        .create_network(&server.create_link, "jpod", "tahlequah")
        .await
        .unwrap_err();
    assert!(e.to_string().contains("too old"), "{e}");

    let targets = server.seen.targets();
    for t in &targets {
        assert!(
            [api::INFO_PATH, api::NETWORKS_PATH].contains(&path_of(t)),
            "sent {t} to a server without ID-free routes"
        );
    }
}

/// A server replaced by an older release while a client runs: the next ID-free request
/// fails (404), and once the client reads `/v2/info` again it refuses the server. No request
/// moves the IDs into the path.
#[tokio::test(flavor = "multi_thread")]
async fn a_downgraded_server_gets_no_ids_in_paths() {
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
    t.append(&auth, &id, b"one".to_vec(), None).await.unwrap();

    server.seen.old.store(true, Ordering::Relaxed);
    server.seen.clear();
    let e = t.append(&auth, &id, b"two".to_vec(), None).await.unwrap_err();
    assert!(matches!(e, TransportError::Server { status: 404, .. }), "{e:?}");
    t.info().await.unwrap();
    let e = t.append(&auth, &id, b"three".to_vec(), None).await.unwrap_err();
    assert!(matches!(&e, TransportError::Protocol(m) if m.contains("too old")), "{e:?}");
    let seen: Vec<String> = server
        .seen
        .targets()
        .iter()
        .map(|t| path_of(t).to_string())
        .collect();
    // The refusal isn't cached: each request reads `/v2/info` again, so an updated server is
    // picked up at once.
    assert_eq!(seen, [api::NET_MAILBOX_PATH, api::INFO_PATH, api::INFO_PATH]);
}
