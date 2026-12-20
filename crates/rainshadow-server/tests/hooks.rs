//! Webhook routes (SPEC §6.2, §8.12) against the in-process router: creation, the pointer a
//! sealer reads, sealed submissions landing in the epoch mailbox, re-points (counter, chain
//! and refresh rules, the root's override), deletion, the per-hook rate limit, the per-mailbox
//! cap on hook entries, and what the database keeps.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use rainshadow_proto::api::{self, AppendRequest, FetchResponse, ServerInfo};
use rainshadow_proto::b64::{self, B64};
use rainshadow_proto::epoch::{EpochKeys, EpochWriter};
use rainshadow_proto::hook::{
    self, HOOK_SUBMITS_PER_MINUTE, HookBody, HookChain, HookCreateRequest, HookCreateResponse, HookDeleteRequest,
    HookPointer, HookSigner, HookSubmitRequest, HookSubmitResponse, MAX_COUNTER_JUMP, MAX_HOOK_ENTRIES_PER_MAILBOX,
    MAX_HOOK_SEALED, PointerRequest, PointerView,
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

struct Call<'a> {
    method: Method,
    path: &'a str,
    net: Option<&'a ServerNetId>,
    hook: Option<&'a [u8]>,
    bearer: Option<&'a str>,
    body: Option<String>,
}

async fn call(app: &Router, c: Call<'_>) -> Resp {
    let mut b = Request::builder().method(c.method).uri(c.path);
    if let Some(n) = c.net {
        b = b.header(api::NET_HEADER, n.to_b64());
    }
    if let Some(h) = c.hook {
        b = b.header(api::HOOK_HEADER, b64::encode(h));
    }
    if let Some(t) = c.bearer {
        b = b.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    let req = match c.body {
        Some(s) => b.header(header::CONTENT_TYPE, "application/json").body(Body::from(s)).unwrap(),
        None => b.body(Body::empty()).unwrap(),
    };
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let body = res.into_body().collect().await.unwrap().to_bytes().to_vec();
    Resp { status, body }
}

async fn net_call(app: &Router, method: Method, path: &str, net: &ServerNetId, key: &str, body: String) -> Resp {
    call(app, Call { method, path, net: Some(net), hook: None, bearer: Some(key), body: Some(body) }).await
}

/// A hook as its creator holds it: root and delegated seeds, the chain, the token.
#[derive(Clone)]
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
    fn raw_pointer(&self, n: u8, counter: u64, signed_ms: u64) -> (HookPointer, EpochKeys) {
        let ek = EpochKeys::derive(&[n; 32]);
        let p = HookPointer {
            hook_id: self.id(),
            counter,
            hook_pk: hook::epoch_hook_keypair(&[n; 32]).public_key(),
            member_pk: ek.member_pub(),
            join_pk: ek.join_pub(),
            signed_ms,
        };
        (p, ek)
    }
    /// A pointer at the epoch with secret `[n; 32]`, counter `counter`, signed at `signed_ms`.
    fn pointer_at(&self, n: u8, counter: u64, signed_ms: u64) -> PointerRequest {
        let (p, ek) = self.raw_pointer(n, counter, signed_ms);
        PointerRequest::sign(&p, &ek.member, &self.chain, &self.delegated)
    }
    fn pointer(&self, n: u8, counter: u64) -> PointerRequest {
        self.pointer_at(n, counter, 1_000 + counter)
    }
    fn root_pointer(&self, n: u8, counter: u64) -> PointerRequest {
        let (p, ek) = self.raw_pointer(n, counter, 5_000);
        PointerRequest::sign_with_root(&p, &ek.member, &self.chain, &self.delegated, &self.root)
    }
    fn rotated(&self) -> Hook {
        let d2 = Secret32::random();
        let (chain, _) = self.chain.rotate(&self.delegated, &d2).unwrap();
        Hook { chain, delegated: d2, ..self.clone() }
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
    net_call(app, Method::POST, api::NET_HOOK_PATH, &NET, TOKEN, serde_json::to_string(&body).unwrap()).await
}

async fn repoint(app: &Router, p: &PointerRequest) -> Resp {
    net_call(app, Method::PUT, api::NET_HOOK_PATH, &NET, TOKEN, serde_json::to_string(p).unwrap()).await
}

async fn pointer(app: &Router, h: &Hook, token: &str) -> Resp {
    call(app, Call { method: Method::GET, path: api::HOOK_POINTER_PATH, net: None, hook: Some(&h.id()), bearer: Some(token), body: None }).await
}

fn sealed(h: &Hook, n: u8, text: &[u8]) -> Vec<u8> {
    let pk = hook::epoch_hook_keypair(&[n; 32]).public_key();
    hook::seal_hook(&h.id(), &pk, &HookBody::new("text/plain".into(), vec![], text.to_vec()), Some(&h.attest)).unwrap()
}

async fn submit_raw(app: &Router, id: &[u8], token: &str, payload: &[u8]) -> Resp {
    let body = serde_json::to_string(&HookSubmitRequest { payload: B64(payload.to_vec()) }).unwrap();
    call(app, Call { method: Method::POST, path: api::HOOK_PATH, net: None, hook: Some(id), bearer: Some(token), body: Some(body) }).await
}

async fn submit(app: &Router, h: &Hook, n: u8, text: &[u8]) -> Resp {
    submit_raw(app, &h.id(), &h.token_b64(), &sealed(h, n, text)).await
}

async fn delete(app: &Router, h: &Hook, by: HookSigner, key: &Secret32, counter: u64) -> Resp {
    let body = serde_json::to_string(&HookDeleteRequest {
        hook_id: B64(h.id().to_vec()),
        counter,
        by,
        sig: B64(hook::sign_delete(key, &h.id(), counter)),
    })
    .unwrap();
    net_call(app, Method::POST, api::NET_HOOK_DELETE_PATH, &NET, TOKEN, body).await
}

async fn fetch(app: &Router, stored: &MailboxId) -> FetchResponse {
    let mut b = Request::builder().method(Method::GET).uri(format!("{}?after=0&limit=500", api::MAILBOX_PATH));
    b = b.header(api::ID_HEADER, stored.to_b64());
    let res = app.clone().oneshot(b.body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

/// A member's own append to the epoch mailbox of `[n; 32]`.
async fn member_append_id(app: &Router, n: u8, payload: &[u8]) -> Resp {
    let w = EpochWriter::member(&EpochKeys::derive(&[n; 32]));
    let body = serde_json::to_string(&AppendRequest { payload: B64(payload.to_vec()), commit: false, signed: Some(w.sign(payload)) }).unwrap();
    let req = Request::builder()
        .method(Method::POST)
        .uri(api::NET_MAILBOX_PATH)
        .header(api::NET_HEADER, NET.to_b64())
        .header(api::ID_HEADER, w.mailbox().to_b64())
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let body = res.into_body().collect().await.unwrap().to_bytes().to_vec();
    Resp { status, body }
}

#[tokio::test]
async fn info_lists_hooks() {
    let s = server();
    let r = call(&s.app, Call { method: Method::GET, path: api::INFO_PATH, net: None, hook: None, bearer: None, body: None }).await;
    let info: ServerInfo = r.json();
    assert!(info.features.iter().any(|f| f == api::FEATURE_HOOKS));
}

#[tokio::test]
async fn create_needs_the_network_key_and_a_good_pointer() {
    let s = server();
    let h = Hook::new();
    let body = serde_json::to_string(&HookCreateRequest { pointer: h.pointer(1, 0), token_hash: B64(vec![0; 32]) }).unwrap();
    // Wrong key: 401 before anything is read. A key of another network under this one's ID too.
    let r = net_call(&s.app, Method::POST, api::NET_HOOK_PATH, &NET, &b64::encode(&[1; 32]), body.clone()).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let r = net_call(&s.app, Method::POST, api::NET_HOOK_PATH, &NET, &b64::encode(&OTHER_KEY), body).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    // Bad member signature (another epoch's key).
    let mut bad = h.pointer(1, 0);
    bad.member_sig = h.pointer(2, 0).member_sig;
    let r = net_call(
        &s.app,
        Method::POST,
        api::NET_HOOK_PATH,
        &NET,
        TOKEN,
        serde_json::to_string(&HookCreateRequest { pointer: bad, token_hash: B64(vec![0; 32]) }).unwrap(),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(r.error(), "bad_signature");
    // Chain signed by a key that isn't in the chain.
    let wrong = Hook { delegated: Secret32::random(), ..h.clone() };
    let r = net_call(
        &s.app,
        Method::POST,
        api::NET_HOOK_PATH,
        &NET,
        TOKEN,
        serde_json::to_string(&HookCreateRequest { pointer: wrong.pointer(1, 0), token_hash: B64(vec![0; 32]) }).unwrap(),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    // A token hash of the wrong length.
    let r = net_call(
        &s.app,
        Method::POST,
        api::NET_HOOK_PATH,
        &NET,
        TOKEN,
        serde_json::to_string(&HookCreateRequest { pointer: h.pointer(1, 0), token_hash: B64(vec![0; 31]) }).unwrap(),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    // Good; twice: the ID is taken.
    let r = create(&s.app, &h, 1).await;
    assert_eq!(r.status, StatusCode::OK, "{}", String::from_utf8_lossy(&r.body));
    assert_eq!(r.json::<HookCreateResponse>().wake_pk.0.len(), 32);
    let r = create(&s.app, &h, 1).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.error(), "hook_exists");
    // A body over the cap is refused as it streams in.
    let huge = format!("{{\"pointer\":\"{}\"}}", "x".repeat(rainshadow_server::HOOK_BODY + 10));
    let r = net_call(&s.app, Method::PUT, api::NET_HOOK_PATH, &NET, TOKEN, huge).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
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
    assert!(hook::HookPointer::decode(&b64::decode(raw["public"].as_str().unwrap()).unwrap()).is_err());
    // Wrong token, unknown hook, malformed bearer, missing header: 401 or 400, never a pointer.
    assert_eq!(pointer(&s.app, &h, &Secret32::random().to_b64()).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(pointer(&s.app, &Hook::new(), &h.token_b64()).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(pointer(&s.app, &h, "nope").await.status, StatusCode::UNAUTHORIZED);
    let r = call(&s.app, Call { method: Method::GET, path: api::HOOK_POINTER_PATH, net: None, hook: None, bearer: Some(&h.token_b64()), body: None }).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let r = call(&s.app, Call { method: Method::GET, path: api::HOOK_POINTER_PATH, net: None, hook: Some(&[1; 15]), bearer: Some(&h.token_b64()), body: None }).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn sealed_entries_land_in_the_epoch_mailbox_beside_members_entries() {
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
    let o = hook::open_hook(&hook::epoch_hook_keypair(&[1; 32]), entry, &hook::public_key(&h.attest)).unwrap();
    assert_eq!(o.body.body, b"build passed");
    assert!(o.attested);
    // A member's own append lands in the same mailbox, after it.
    let r = member_append_id(&s.app, 1, b"a members sealed message").await;
    assert_eq!(r.status, StatusCode::OK, "{}", String::from_utf8_lossy(&r.body));
    assert_eq!(fetch(&s.app, &epoch_mailbox(1)).await.entries.len(), 2);
    // A replay of the same sealed bytes is answered with its seq, not stored again.
    let r = submit_raw(&s.app, &h.id(), &h.token_b64(), entry).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json::<HookSubmitResponse>().seq, 1);
    assert_eq!(fetch(&s.app, &epoch_mailbox(1)).await.entries.len(), 2);
    // Sealed to another epoch's key: stale.
    let r = submit(&s.app, &h, 2, b"late").await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.error(), "stale_key");
    // Wrong token: 401 before the body is looked at (a huge body is never read).
    let r = submit_raw(&s.app, &h.id(), &Secret32::random().to_b64(), &sealed(&h, 1, b"x")).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    // An envelope naming another hook under this hook's token.
    let r = submit_raw(&s.app, &h.id(), &h.token_b64(), &sealed(&Hook::new(), 1, b"x")).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    // Not a hook envelope at all.
    let r = submit_raw(&s.app, &h.id(), &h.token_b64(), &[1u8; 2000]).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    // Oversize payload, and an oversize body.
    let mut big = sealed(&h, 1, b"x");
    big.resize(MAX_HOOK_SEALED + 1, 0);
    let r = submit_raw(&s.app, &h.id(), &h.token_b64(), &big).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    let huge = format!("{{\"payload\":\"{}\"}}", "A".repeat(rainshadow_server::HOOK_SUBMIT_BODY + 10));
    let r = call(&s.app, Call { method: Method::POST, path: api::HOOK_PATH, net: None, hook: Some(&h.id()), bearer: Some(&h.token_b64()), body: Some(huge) }).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    // The largest valid entry fits the body cap.
    let max = HookBody::new("application/octet-stream".into(), vec![], vec![7; hook::MAX_HOOK_BODY]);
    let big_ok = hook::seal_hook(&h.id(), &hook::epoch_hook_keypair(&[1; 32]).public_key(), &max, Some(&h.attest)).unwrap();
    let r = submit_raw(&s.app, &h.id(), &h.token_b64(), &big_ok).await;
    assert_eq!(r.status, StatusCode::OK, "{}", String::from_utf8_lossy(&r.body));
}

#[tokio::test]
async fn hook_entries_have_their_own_cap_in_a_mailbox() {
    let s = server();
    let h = Hook::new();
    assert_eq!(create(&s.app, &h, 1).await.status, StatusCode::OK);
    for i in 0..MAX_HOOK_ENTRIES_PER_MAILBOX {
        if i % HOOK_SUBMITS_PER_MINUTE == 0 {
            s.clock.advance(60);
        }
        let r = submit(&s.app, &h, 1, format!("n{i}").as_bytes()).await;
        assert_eq!(r.status, StatusCode::OK, "{i}: {}", String::from_utf8_lossy(&r.body));
    }
    s.clock.advance(60);
    let r = submit(&s.app, &h, 1, b"one too many").await;
    assert_eq!(r.status, StatusCode::INSUFFICIENT_STORAGE);
    assert_eq!(r.error(), "mailbox_full");
    // Members still append (their cap is the mailbox's own).
    let r = member_append_id(&s.app, 1, b"still room for members").await;
    assert_eq!(r.status, StatusCode::OK);
    // Hook entries expire like the rest: after the TTL there is room again.
    s.clock.advance(TTL + 1);
    let r = submit(&s.app, &h, 1, b"after expiry").await;
    assert_eq!(r.status, StatusCode::OK);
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
    // A stale-key submission doesn't count; another hook is unaffected.
    s.clock.advance(60);
    for _ in 0..3 {
        assert_eq!(submit(&s.app, &h, 2, b"stale").await.status, StatusCode::CONFLICT);
    }
    for i in 0..HOOK_SUBMITS_PER_MINUTE {
        assert_eq!(submit(&s.app, &h, 1, format!("m{i}").as_bytes()).await.status, StatusCode::OK, "{i}");
    }
    assert_eq!(submit(&s.app, &h, 1, b"over").await.status, StatusCode::TOO_MANY_REQUESTS);
    let h2 = Hook::new();
    assert_eq!(create(&s.app, &h2, 2).await.status, StatusCode::OK);
    assert_eq!(submit(&s.app, &h2, 2, b"fine").await.status, StatusCode::OK);
    s.clock.advance(60);
    assert_eq!(submit(&s.app, &h, 1, b"again").await.status, StatusCode::OK);
}

#[tokio::test]
async fn repoint_follows_the_counter_chain_and_refresh_rules() {
    let s = server();
    let h = Hook::new();
    assert_eq!(create(&s.app, &h, 1).await.status, StatusCode::OK);
    // Same counter at another mailbox: stale. Lower: stale. Forward by one: taken.
    let r = repoint(&s.app, &h.pointer(2, 0)).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.error(), "stale_pointer");
    let r = repoint(&s.app, &h.pointer(2, 1)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", String::from_utf8_lossy(&r.body));
    assert_eq!(repoint(&s.app, &h.pointer(1, 0)).await.status, StatusCode::CONFLICT, "can't go back");
    // A refresh: same place, later signing time; not with an earlier one.
    assert_eq!(repoint(&s.app, &h.pointer_at(2, 1, 9_000)).await.status, StatusCode::NO_CONTENT);
    assert_eq!(repoint(&s.app, &h.pointer_at(2, 1, 8_000)).await.status, StatusCode::CONFLICT);
    let view: PointerView = pointer(&s.app, &h, &h.token_b64()).await.json();
    let (public, _) = view.verify(&h.id(), &hook::public_key(&h.root)).unwrap();
    assert_eq!((public.counter, public.signed_ms), (1, 9_000));
    // Too far forward: stale (the removal-window griefing bound). Just within: taken.
    assert_eq!(repoint(&s.app, &h.pointer(3, 1 + MAX_COUNTER_JUMP + 1)).await.status, StatusCode::CONFLICT);
    assert_eq!(repoint(&s.app, &h.pointer(3, 1 + MAX_COUNTER_JUMP)).await.status, StatusCode::NO_CONTENT);
    // Old key stale for submissions; new key works and lands in the new mailbox.
    assert_eq!(submit(&s.app, &h, 2, b"old").await.status, StatusCode::CONFLICT);
    assert_eq!(submit(&s.app, &h, 3, b"new").await.status, StatusCode::OK);
    assert_eq!(fetch(&s.app, &epoch_mailbox(3)).await.entries.len(), 1);
    assert_eq!(fetch(&s.app, &epoch_mailbox(2)).await.entries.len(), 0);
    // Rotation: a chain that extends the stored one is taken; a fork at the old key isn't,
    // nor a pointer signed with the retired key.
    let rotated = h.rotated();
    let c = 1 + MAX_COUNTER_JUMP;
    assert_eq!(repoint(&s.app, &rotated.pointer(4, c + 1)).await.status, StatusCode::NO_CONTENT);
    let forked = h.rotated();
    let r = repoint(&s.app, &forked.pointer(5, c + 2)).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(r.error(), "chain_fork");
    assert_eq!(repoint(&s.app, &h.pointer(5, c + 2)).await.status, StatusCode::FORBIDDEN);
    // Another network's key: not found there.
    let r = net_call(&s.app, Method::PUT, api::NET_HOOK_PATH, &OTHER_NET, &b64::encode(&OTHER_KEY), serde_json::to_string(&rotated.pointer(6, c + 3)).unwrap()).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_root_takes_a_hijacked_hook_back() {
    let s = server();
    let h = Hook::new();
    assert_eq!(create(&s.app, &h, 1).await.status, StatusCode::OK);
    // An ex-member who kept the delegated key and holds the network key points the hook at
    // a mailbox of their own, as far forward as the server allows (the removal window).
    let thief = Hook { root: Secret32::random(), ..h.clone() };
    assert_eq!(repoint(&s.app, &thief.pointer(9, MAX_COUNTER_JUMP)).await.status, StatusCode::NO_CONTENT);
    // Honest members at counter 1 or 2 are now "stale"...
    assert_eq!(repoint(&s.app, &h.pointer(2, 1)).await.status, StatusCode::CONFLICT);
    // ...and can't delete with their member key (the stored pointer's is the thief's).
    let ek2 = EpochKeys::derive(&[2; 32]);
    assert_eq!(delete(&s.app, &h, HookSigner::Member, &ek2.member, MAX_COUNTER_JUMP).await.status, StatusCode::FORBIDDEN);
    // The creator, with the root key, points it home with a fresh chain (the stolen
    // delegated key retired) and any counter; or deletes it outright.
    let fresh = Hook { chain: HookChain::new(&h.root, &Secret32::random()), ..h.clone() };
    let fresh_d = Secret32::random();
    let fresh = Hook { chain: HookChain::new(&h.root, &fresh_d), delegated: fresh_d, ..fresh };
    let r = repoint(&s.app, &fresh.root_pointer(2, 1)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", String::from_utf8_lossy(&r.body));
    let view: PointerView = pointer(&s.app, &h, &h.token_b64()).await.json();
    let (public, chain) = view.verify(&h.id(), &hook::public_key(&h.root)).unwrap();
    assert_eq!(public.counter, 1);
    assert_eq!(chain, fresh.chain);
    // The thief's key is off the chain: their re-points are forks now.
    assert_eq!(repoint(&s.app, &thief.pointer(9, 2)).await.status, StatusCode::FORBIDDEN);
    // A root signature by the wrong root is a bad signature; the root can't be guessed.
    let liar = Hook { root: Secret32::random(), ..fresh.clone() };
    assert_eq!(repoint(&s.app, &liar.root_pointer(3, 2)).await.status, StatusCode::FORBIDDEN);
    // Root delete, whatever the counter.
    assert_eq!(delete(&s.app, &h, HookSigner::Root, &Secret32::random(), 1).await.status, StatusCode::FORBIDDEN);
    assert_eq!(delete(&s.app, &h, HookSigner::Root, &h.root, 12345).await.status, StatusCode::NO_CONTENT);
    assert_eq!(pointer(&s.app, &h, &h.token_b64()).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn delete_by_a_member_names_the_current_pointer() {
    let s = server();
    let h = Hook::new();
    assert_eq!(create(&s.app, &h, 1).await.status, StatusCode::OK);
    assert_eq!(repoint(&s.app, &h.pointer(2, 1)).await.status, StatusCode::NO_CONTENT);
    let ek1 = EpochKeys::derive(&[1; 32]);
    let ek2 = EpochKeys::derive(&[2; 32]);
    // The old epoch's key (an ex-member's) can't delete; the right key with the wrong
    // counter can't; another network can't; a hook that doesn't exist is 404.
    assert_eq!(delete(&s.app, &h, HookSigner::Member, &ek1.member, 1).await.status, StatusCode::FORBIDDEN);
    assert_eq!(delete(&s.app, &h, HookSigner::Member, &ek2.member, 0).await.status, StatusCode::FORBIDDEN);
    let body = serde_json::to_string(&HookDeleteRequest {
        hook_id: B64(h.id().to_vec()),
        counter: 1,
        by: HookSigner::Member,
        sig: B64(hook::sign_delete(&ek2.member, &h.id(), 1)),
    })
    .unwrap();
    let r = net_call(&s.app, Method::POST, api::NET_HOOK_DELETE_PATH, &OTHER_NET, &b64::encode(&OTHER_KEY), body).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(delete(&s.app, &Hook::new(), HookSigner::Member, &ek2.member, 1).await.status, StatusCode::NOT_FOUND);
    assert_eq!(delete(&s.app, &h, HookSigner::Member, &ek2.member, 1).await.status, StatusCode::NO_CONTENT);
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
    for secret in [&h.token, &h.attest, &h.delegated, &h.root] {
        assert!(!has(secret.as_bytes()), "a secret in the database");
        assert!(!has(b64::encode(secret.as_bytes()).as_bytes()), "a secret in the database, as base64");
    }
    assert!(!has(b"secret build log"));
    assert!(has(&kdf::key_hash(h.token.as_bytes())), "the token hash is what's kept");
    // A live network keeps its hooks through a sweep; a forgotten one loses them.
    assert_eq!(s.state.sweep().unwrap().hooks, 0);
    s.state.db().raw_execute("DELETE FROM networks WHERE id = ?1", &[&&NET.as_bytes()[..]]).unwrap();
    assert_eq!(s.state.sweep().unwrap().hooks, 1);
    assert!(s.state.db().hook_get(&h.id()).unwrap().is_none());
}

/// A waker that records what the server would send the relay.
#[derive(Default)]
struct Recorder(std::sync::Mutex<Vec<(String, rainshadow_proto::wake::WakeRequest)>>);

impl rainshadow_server::HookWaker for Recorder {
    fn wake(&self, relay: String, req: rainshadow_proto::wake::WakeRequest) {
        self.0.lock().unwrap().push((relay, req));
    }
}

#[tokio::test]
async fn hook_entries_wake_the_registered_devices_through_allowed_relays() {
    use rainshadow_proto::hook::{HookWakeReg, HookWakeRequest};
    use rainshadow_proto::wake::{ApnsEnv, CapInner, PushAddress, SenderKey, issue_sender_tokens};
    let rec = Arc::new(Recorder::default());
    let clock = Arc::new(ManualClock::new(T0));
    let state = AppState::with_waker(
        Db::open(":memory:").unwrap(),
        ServerConfig { ttl_secs: TTL, push_relays: vec!["https://push.example/".into()], ..Default::default() },
        clock.clone(),
        rec.clone(),
    );
    let db = state.db();
    let t = kdf::key_hash(NET.as_bytes());
    db.ticket_add(&t, T0).unwrap();
    assert!(db.network_create(&t, &kdf::key_hash(&KEY), NET.as_bytes(), T0).unwrap());
    let app = router(state.clone());
    let h = Hook::new();
    let r = create(&app, &h, 1).await;
    assert_eq!(r.status, StatusCode::OK);
    let wake_pk: [u8; 32] = r.json::<HookCreateResponse>().wake_pk.0.try_into().unwrap();
    // Two devices publish caps giving the hook a slot: one names the allowed relay, one a
    // relay of its own. A member registers both.
    let mut regs = Vec::new();
    let mut inners = Vec::new();
    for (i, relay) in ["https://PUSH.example", "https://evil.example"].iter().enumerate() {
        let inner = CapInner::new(PushAddress::apns(vec![i as u8; 32], ApnsEnv::Sandbox), T0 * 1000 + 100_000);
        let senders = issue_sender_tokens(&inner, &[[9; 32], wake_pk]).unwrap();
        regs.push(HookWakeReg {
            cap: vec![0xCA; rainshadow_proto::wake::ENC_LEN + 60 + i],
            relay: relay.to_string(),
            epk: senders.epk,
            slot: 1,
            sealed: senders.slots[1].sealed,
        });
        inners.push(inner);
    }
    let ek1 = EpochKeys::derive(&[1; 32]);
    // Signed for the wrong counter, or by another epoch's key: refused.
    let bad = serde_json::to_string(&HookWakeRequest::sign(&ek1.member, &h.id(), 1, &regs)).unwrap();
    assert_eq!(net_call(&app, Method::PUT, api::NET_HOOK_WAKE_PATH, &NET, TOKEN, bad).await.status, StatusCode::FORBIDDEN);
    let bad = serde_json::to_string(&HookWakeRequest::sign(&EpochKeys::derive(&[2; 32]).member, &h.id(), 0, &regs)).unwrap();
    assert_eq!(net_call(&app, Method::PUT, api::NET_HOOK_WAKE_PATH, &NET, TOKEN, bad).await.status, StatusCode::FORBIDDEN);
    let good = serde_json::to_string(&HookWakeRequest::sign(&ek1.member, &h.id(), 0, &regs)).unwrap();
    let r = net_call(&app, Method::PUT, api::NET_HOOK_WAKE_PATH, &NET, TOKEN, good).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", String::from_utf8_lossy(&r.body));
    // An entry lands: one wake, to the allowed relay, with the hook's token for that cap.
    assert_eq!(submit(&app, &h, 1, b"deploy").await.status, StatusCode::OK);
    let wakes = std::mem::take(&mut *rec.0.lock().unwrap());
    assert_eq!(wakes.len(), 1, "{wakes:?}");
    let (relay, w) = &wakes[0];
    assert_eq!(relay, "https://push.example");
    assert_eq!(w.cap.0, regs[0].cap);
    assert_eq!(w.sender, 1);
    assert_eq!(w.token.0, inners[0].sender_token(1).to_vec(), "the server unmasked the slot with the hook's wake key");
    assert!(w.preview.is_none());
    let _ = SenderKey::from_seed([0; 32]);
    // A stale-key submission wakes nobody; a replay neither.
    assert_eq!(submit(&app, &h, 2, b"stale").await.status, StatusCode::CONFLICT);
    assert!(rec.0.lock().unwrap().is_empty());
    // Clearing the registrations stops the wakes.
    let none = serde_json::to_string(&HookWakeRequest::sign(&ek1.member, &h.id(), 0, &[])).unwrap();
    assert_eq!(net_call(&app, Method::PUT, api::NET_HOOK_WAKE_PATH, &NET, TOKEN, none).await.status, StatusCode::NO_CONTENT);
    assert_eq!(submit(&app, &h, 1, b"quiet").await.status, StatusCode::OK);
    assert!(rec.0.lock().unwrap().is_empty());
}
