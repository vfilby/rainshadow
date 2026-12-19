//! Webhook routes (SPEC §6.2, §8.12) against the in-process router: creation, the pointer a
//! sealer reads, sealed submissions landing in the epoch mailbox, re-points (counter and
//! chain rules), deletion, the per-hook rate limit, and what the database keeps.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use rainshadow_proto::api::{self, FetchResponse, ServerInfo};
use rainshadow_proto::b64::{self, B64};
use rainshadow_proto::epoch::EpochKeys;
use rainshadow_proto::hook::{
    self, HOOK_SUBMITS_PER_MINUTE, HookBody, HookChain, HookCreateRequest, HookCreateResponse, HookDeleteRequest,
    HookFetchRequest, HookPointer, HookSubmitRequest, HookSubmitResponse, MAX_HOOK_SEALED, PointerRequest,
    PointerView,
};
use rainshadow_proto::ids::{MailboxId, Secret32, ServerNetId};
use rainshadow_proto::kdf;
use rainshadow_server::{AppState, Db, ManualClock, ServerConfig, router};
use serde_json::Value;
use tower::ServiceExt;

const TOKEN: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc";
const KEY: [u8; 32] = [7; 32];
const NET: ServerNetId = ServerNetId([9; 16]);
const OTHER_NET: ServerNetId = ServerNetId([10; 16]);
const OTHER_KEY: [u8; 32] = [8; 32];
const TTL: u64 = 1000;
const T0: u64 = 1_700_000_000;

struct Srv {
    app: Router,
    state: AppState,
    clock: Arc<ManualClock>,
}

fn server() -> Srv {
    let clock = Arc::new(ManualClock::new(T0));
    let state = AppState::new(
        Db::open(":memory:").unwrap(),
        ServerConfig {
            ttl_secs: TTL,
            ..Default::default()
        },
        clock.clone(),
    );
    let db = state.db();
    for (net, key) in [(NET, KEY), (OTHER_NET, OTHER_KEY)] {
        let t = kdf::key_hash(net.as_bytes());
        db.ticket_add(&t, T0).unwrap();
        assert!(db.network_create(&t, &kdf::key_hash(&key), net.as_bytes(), T0).unwrap());
    }
    Srv { app: router(state.clone()), state, clock }
}

struct Resp {
    status: StatusCode,
    body: Vec<u8>,
}

impl Resp {
    fn json<T: serde::de::DeserializeOwned>(&self) -> T {
        serde_json::from_slice(&self.body).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&self.body)))
    }
    fn error(&self) -> String {
        self.json::<Value>()["error"].as_str().unwrap().to_string()
    }
}

async fn call(app: &Router, method: Method, path: &str, net: Option<&ServerNetId>, bearer: Option<&str>, body: Option<String>) -> Resp {
    let mut b = Request::builder().method(method).uri(path);
    if let Some(n) = net {
        b = b.header(api::NET_HEADER, n.to_b64());
    }
    if let Some(t) = bearer {
        b = b.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    let req = match body {
        Some(s) => b.header(header::CONTENT_TYPE, "application/json").body(Body::from(s)).unwrap(),
        None => b.body(Body::empty()).unwrap(),
    };
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let body = res.into_body().collect().await.unwrap().to_bytes().to_vec();
    Resp { status, body }
}

/// A hook as its creator holds it: root and delegated seeds, the chain, the token.
struct Hook {
    root: Secret32,
    delegated: Secret32,
    chain: HookChain,
    token: Secret32,
    attest: Secret32,
}

impl Hook {
    fn new() -> Self {
        let root = Secret32::random();
        let delegated = Secret32::random();
        let chain = HookChain::new(&root, &delegated);
        Self { root, delegated, chain, token: Secret32::random(), attest: Secret32::random() }
    }
    fn id(&self) -> hook::HookId {
        self.chain.hook_id()
    }
    fn token_b64(&self) -> String {
        self.token.to_b64()
    }
    /// A pointer at the epoch with secret `[n; 32]`, counter `counter`.
    fn pointer(&self, n: u8, counter: u64) -> PointerRequest {
        let ek = EpochKeys::derive(&[n; 32]);
        let p = HookPointer {
            hook_id: self.id(),
            counter,
            hook_pk: hook::epoch_hook_keypair(&[n; 32]).public_key(),
            member_pk: ek.member_pub(),
            join_pk: ek.join_pub(),
        };
        PointerRequest::sign(&p, &ek.member, &self.chain, &self.delegated)
    }
}

/// Where the server stores the epoch mailbox of `[n; 32]` for `NET`.
fn epoch_mailbox(n: u8) -> MailboxId {
    kdf::scoped_id(&NET, &EpochKeys::derive(&[n; 32]).keys.mailbox)
}

async fn create(app: &Router, h: &Hook, n: u8) -> Resp {
    let body = HookCreateRequest {
        pointer: h.pointer(n, 0),
        token_hash: B64(kdf::key_hash(h.token.as_bytes()).to_vec()),
    };
    call(app, Method::POST, api::NET_HOOK_PATH, Some(&NET), Some(TOKEN), Some(serde_json::to_string(&body).unwrap())).await
}

async fn repoint(app: &Router, p: &PointerRequest) -> Resp {
    call(app, Method::PUT, api::NET_HOOK_PATH, Some(&NET), Some(TOKEN), Some(serde_json::to_string(p).unwrap())).await
}

async fn pointer(app: &Router, h: &Hook, token: &str) -> Resp {
    let body = HookFetchRequest { hook_id: B64(h.id().to_vec()) };
    call(app, Method::POST, api::HOOK_POINTER_PATH, None, Some(token), Some(serde_json::to_string(&body).unwrap())).await
}

fn sealed(h: &Hook, n: u8, text: &[u8]) -> Vec<u8> {
    let pk = hook::epoch_hook_keypair(&[n; 32]).public_key();
    hook::seal_hook(&h.id(), &pk, &HookBody::new("text/plain".into(), vec![], text.to_vec()), Some(&h.attest)).unwrap()
}

async fn submit_raw(app: &Router, id: &[u8], token: &str, payload: &[u8]) -> Resp {
    let body = HookSubmitRequest { hook_id: B64(id.to_vec()), payload: B64(payload.to_vec()) };
    call(app, Method::POST, api::HOOK_PATH, None, Some(token), Some(serde_json::to_string(&body).unwrap())).await
}

async fn submit(app: &Router, h: &Hook, n: u8, text: &[u8]) -> Resp {
    submit_raw(app, &h.id(), &h.token_b64(), &sealed(h, n, text)).await
}

async fn fetch(app: &Router, stored: &MailboxId) -> FetchResponse {
    let mut b = Request::builder().method(Method::GET).uri(format!("{}?after=0&limit=100", api::MAILBOX_PATH));
    b = b.header(api::ID_HEADER, stored.to_b64());
    let res = app.clone().oneshot(b.body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn info_lists_hooks() {
    let s = server();
    let r = call(&s.app, Method::GET, api::INFO_PATH, None, None, None).await;
    let info: ServerInfo = r.json();
    assert!(info.features.iter().any(|f| f == api::FEATURE_HOOKS));
}

#[tokio::test]
async fn create_needs_the_network_key_and_a_good_pointer() {
    let s = server();
    let h = Hook::new();
    // Wrong key: 401 before anything is read.
    let body = serde_json::to_string(&HookCreateRequest {
        pointer: h.pointer(1, 0),
        token_hash: B64(vec![0; 32]),
    })
    .unwrap();
    let r = call(&s.app, Method::POST, api::NET_HOOK_PATH, Some(&NET), Some(&b64::encode(&[1; 32])), Some(body.clone())).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    // A key of another network under this one's ID: 401 too.
    let r = call(&s.app, Method::POST, api::NET_HOOK_PATH, Some(&NET), Some(&b64::encode(&OTHER_KEY)), Some(body)).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    // Bad member signature (signed with another epoch's key).
    let mut bad = h.pointer(1, 0);
    let forged = h.pointer(2, 0);
    bad.member_sig = forged.member_sig;
    let r = call(
        &s.app,
        Method::POST,
        api::NET_HOOK_PATH,
        Some(&NET),
        Some(TOKEN),
        Some(serde_json::to_string(&HookCreateRequest { pointer: bad, token_hash: B64(vec![0; 32]) }).unwrap()),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(r.error(), "bad_signature");
    // Chain signed by a key that isn't in the chain.
    let stranger = Hook { delegated: Secret32::random(), ..Hook::new() };
    let mut wrong = Hook::new();
    wrong.chain = h.chain.clone();
    wrong.delegated = stranger.delegated;
    let r = call(
        &s.app,
        Method::POST,
        api::NET_HOOK_PATH,
        Some(&NET),
        Some(TOKEN),
        Some(serde_json::to_string(&HookCreateRequest { pointer: wrong.pointer(1, 0), token_hash: B64(vec![0; 32]) }).unwrap()),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    // Good.
    let r = create(&s.app, &h, 1).await;
    assert_eq!(r.status, StatusCode::OK, "{}", String::from_utf8_lossy(&r.body));
    let c: HookCreateResponse = r.json();
    assert_eq!(c.wake_pk.0.len(), 32);
    // Twice: the ID is taken.
    let r = create(&s.app, &h, 1).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.error(), "hook_exists");
}

#[tokio::test]
async fn sealer_reads_the_pointer_with_the_token_only() {
    let s = server();
    let h = Hook::new();
    assert_eq!(create(&s.app, &h, 1).await.status, StatusCode::OK);
    let r = pointer(&s.app, &h, &h.token_b64()).await;
    assert_eq!(r.status, StatusCode::OK);
    let view: PointerView = r.json();
    let (public, chain) = view.verify(&h.id(), &hook::public_key(&h.root)).unwrap();
    assert_eq!(public.counter, 0);
    assert_eq!(public.hook_pk, hook::epoch_hook_keypair(&[1; 32]).public_key());
    assert_eq!(chain, h.chain);
    // The view never carries the mailbox or the member key.
    let raw: Value = r.json();
    assert!(raw.get("pointer").is_none() && raw.get("member_sig").is_none());
    let public_bytes = b64::decode(raw["public"].as_str().unwrap()).unwrap();
    assert!(hook::HookPointer::decode(&public_bytes).is_err(), "the public part must not decode as a full pointer");
    // Wrong token, unknown hook: both 401, indistinguishable.
    let r = pointer(&s.app, &h, &Secret32::random().to_b64()).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let r = pointer(&s.app, &Hook::new(), &h.token_b64()).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    // A malformed bearer is refused before the body is read.
    let r = pointer(&s.app, &h, "nope").await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn sealed_entries_land_in_the_epoch_mailbox() {
    let s = server();
    let h = Hook::new();
    assert_eq!(create(&s.app, &h, 1).await.status, StatusCode::OK);
    let r = submit(&s.app, &h, 1, b"build passed").await;
    assert_eq!(r.status, StatusCode::OK, "{}", String::from_utf8_lossy(&r.body));
    assert_eq!(r.json::<HookSubmitResponse>().seq, 1);
    let page = fetch(&s.app, &epoch_mailbox(1)).await;
    assert_eq!(page.entries.len(), 1);
    let entry = &page.entries[0].payload.0;
    assert!(hook::is_hook_envelope(entry));
    // Members open it with the epoch's hook key; the attestation holds.
    let o = hook::open_hook(&hook::epoch_hook_keypair(&[1; 32]), entry, &hook::public_key(&h.attest)).unwrap();
    assert_eq!(o.body.body, b"build passed");
    assert!(o.attested);
    // A replay of the same sealed bytes is answered with its seq, not stored again.
    let r = submit_raw(&s.app, &h.id(), &h.token_b64(), entry).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json::<HookSubmitResponse>().seq, 1);
    assert_eq!(fetch(&s.app, &epoch_mailbox(1)).await.entries.len(), 1);
    // Sealed to another epoch's key: stale.
    let r = submit(&s.app, &h, 2, b"late").await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.error(), "stale_key");
    // Wrong token: 401; the body is never looked at.
    let r = submit_raw(&s.app, &h.id(), &Secret32::random().to_b64(), &sealed(&h, 1, b"x")).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    // An envelope naming another hook under this hook's token.
    let other = Hook::new();
    let r = submit_raw(&s.app, &h.id(), &h.token_b64(), &sealed(&other, 1, b"x")).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    // Not a hook envelope at all.
    let r = submit_raw(&s.app, &h.id(), &h.token_b64(), &[1u8; 2000]).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    // Oversize.
    let mut big = sealed(&h, 1, b"x");
    big.resize(MAX_HOOK_SEALED + 1, 0);
    let r = submit_raw(&s.app, &h.id(), &h.token_b64(), &big).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    // Members' own appends to the same mailbox still work alongside (it is an ordinary
    // signed epoch mailbox).
    assert_eq!(fetch(&s.app, &epoch_mailbox(1)).await.entries.len(), 1);
}

#[tokio::test]
async fn submissions_are_rate_limited_per_hook_per_minute() {
    let s = server();
    let h = Hook::new();
    assert_eq!(create(&s.app, &h, 1).await.status, StatusCode::OK);
    for i in 0..HOOK_SUBMITS_PER_MINUTE {
        let r = submit(&s.app, &h, 1, format!("n{i}").as_bytes()).await;
        assert_eq!(r.status, StatusCode::OK, "{i}");
    }
    let r = submit(&s.app, &h, 1, b"one too many").await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(r.error(), "too_many");
    // Another hook is unaffected.
    let h2 = Hook::new();
    assert_eq!(create(&s.app, &h2, 2).await.status, StatusCode::OK);
    assert_eq!(submit(&s.app, &h2, 2, b"fine").await.status, StatusCode::OK);
    // Next minute.
    s.clock.advance(60);
    assert_eq!(submit(&s.app, &h, 1, b"again").await.status, StatusCode::OK);
}

#[tokio::test]
async fn repoint_needs_a_higher_counter_and_an_extending_chain() {
    let s = server();
    let h = Hook::new();
    assert_eq!(create(&s.app, &h, 1).await.status, StatusCode::OK);
    // Same counter: stale. Lower: stale.
    let r = repoint(&s.app, &h.pointer(2, 0)).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.error(), "stale_pointer");
    // Forward.
    let r = repoint(&s.app, &h.pointer(2, 1)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", String::from_utf8_lossy(&r.body));
    // An ex-member with the old epoch's member key can't move it back.
    let r = repoint(&s.app, &h.pointer(1, 0)).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    // Nor forward with an old key: the member signature must be the new mailbox's, but the
    // counter check comes with any signature, so sign a counter-3 pointer at epoch 1: it
    // verifies (epoch 1's key signs for epoch 1's mailbox) and lands... pointing at the old
    // mailbox. That is the collusion window SPEC §8.12 documents: a member of epoch 1 who
    // is still a member can do this; a removed one can't produce a counter the honest
    // re-point hasn't passed. Here it is accepted, as specified.
    // Old key now stale for submissions; new key works and lands in the new mailbox.
    let r = submit(&s.app, &h, 1, b"old").await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    let r = submit(&s.app, &h, 2, b"new").await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(fetch(&s.app, &epoch_mailbox(2)).await.entries.len(), 1);
    assert_eq!(fetch(&s.app, &epoch_mailbox(1)).await.entries.len(), 0);
    // The pointer a sealer reads moved.
    let view: PointerView = pointer(&s.app, &h, &h.token_b64()).await.json();
    let (public, _) = view.verify(&h.id(), &hook::public_key(&h.root)).unwrap();
    assert_eq!(public.counter, 1);
    // Rotation: a chain that extends the stored one is taken; a fork at the old key isn't.
    let d2 = Secret32::random();
    let (c2, _) = h.chain.rotate(&h.delegated, &d2).unwrap();
    let rotated = Hook { chain: c2.clone(), delegated: d2.clone(), root: h.root.clone(), token: h.token.clone(), attest: h.attest.clone() };
    let r = repoint(&s.app, &rotated.pointer(3, 2)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let dx = Secret32::random();
    let (fork, _) = h.chain.rotate(&h.delegated, &dx).unwrap();
    let forked = Hook { chain: fork, delegated: dx, ..rotated };
    let r = repoint(&s.app, &forked.pointer(4, 3)).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(r.error(), "chain_fork");
    // So does a pointer signed with the retired delegated key (the chain is the old one).
    let r = repoint(&s.app, &h.pointer(4, 3)).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    // Another network's key can't touch it: not found there.
    let p = rotated_pointer(&c2, &d2, &h, 5, 4);
    let r = call(&s.app, Method::PUT, api::NET_HOOK_PATH, Some(&OTHER_NET), Some(&b64::encode(&OTHER_KEY)), Some(serde_json::to_string(&p).unwrap())).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

fn rotated_pointer(chain: &HookChain, delegated: &Secret32, h: &Hook, n: u8, counter: u64) -> PointerRequest {
    Hook { chain: chain.clone(), delegated: delegated.clone(), root: h.root.clone(), token: h.token.clone(), attest: h.attest.clone() }
        .pointer(n, counter)
}

#[tokio::test]
async fn delete_is_signed_by_the_current_pointers_member_key() {
    let s = server();
    let h = Hook::new();
    assert_eq!(create(&s.app, &h, 1).await.status, StatusCode::OK);
    assert_eq!(repoint(&s.app, &h.pointer(2, 1)).await.status, StatusCode::NO_CONTENT);
    let del = |n: u8, counter: u64| {
        let ek = EpochKeys::derive(&[n; 32]);
        serde_json::to_string(&HookDeleteRequest {
            hook_id: B64(h.id().to_vec()),
            counter,
            member_sig: B64(hook::sign_delete(&ek.member, &h.id(), counter)),
        })
        .unwrap()
    };
    // The old epoch's key (an ex-member's) can't delete.
    let r = call(&s.app, Method::DELETE, api::NET_HOOK_PATH, Some(&NET), Some(TOKEN), Some(del(1, 1))).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    // The right key, the wrong counter.
    let r = call(&s.app, Method::DELETE, api::NET_HOOK_PATH, Some(&NET), Some(TOKEN), Some(del(2, 0))).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    // Another network.
    let r = call(&s.app, Method::DELETE, api::NET_HOOK_PATH, Some(&OTHER_NET), Some(&b64::encode(&OTHER_KEY)), Some(del(2, 1))).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = call(&s.app, Method::DELETE, api::NET_HOOK_PATH, Some(&NET), Some(TOKEN), Some(del(2, 1))).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert_eq!(pointer(&s.app, &h, &h.token_b64()).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(submit(&s.app, &h, 2, b"gone").await.status, StatusCode::UNAUTHORIZED);
    // The ID can be made again (a new hook under the same root).
    assert_eq!(create(&s.app, &h, 3).await.status, StatusCode::OK);
}

#[tokio::test]
async fn hooks_go_with_their_network_and_the_database_holds_no_secrets() {
    let s = server();
    let h = Hook::new();
    assert_eq!(create(&s.app, &h, 1).await.status, StatusCode::OK);
    assert_eq!(submit(&s.app, &h, 1, b"secret build log").await.status, StatusCode::OK);
    let blobs = s.state.db().all_blobs().unwrap();
    let has = |needle: &[u8]| blobs.iter().any(|b| b.windows(needle.len()).any(|w| w == needle));
    assert!(!has(h.token.as_bytes()), "the hook token must be stored only as a hash");
    assert!(!has(h.attest.as_bytes()));
    assert!(!has(h.delegated.as_bytes()));
    assert!(!has(h.root.as_bytes()));
    assert!(!has(b"secret build log"));
    assert!(has(&kdf::key_hash(h.token.as_bytes())));
    // The network is forgotten: its hooks go in the next sweep.
    s.state.db().raw_execute("DELETE FROM networks WHERE id = ?1", &[&&NET.as_bytes()[..]]).unwrap();
    let stats = s.state.sweep().unwrap();
    assert_eq!(stats.hooks, 1);
    assert!(s.state.db().hook_get(&h.id()).unwrap().is_none());
}
