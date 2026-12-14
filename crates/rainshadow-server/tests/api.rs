//! End-to-end tests of the HTTP API against the in-process router (SPEC §6).
//!
//! Most tests write into one test network (`NET`, key `KEY` = `TOKEN`) created directly in
//! the database; the helpers take inner IDs and read back by the outer (scoped) ID, like a
//! client does. Admission, keys, rotation and invites have their own tests at the end.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use rainshadow_proto::api::{
    self, AppendRequest, AppendResponse, CommitConflict, EpochSignature, FetchResponse, KpClaimRequest,
    KpCountResponse, KpDepositRequest,
    MAX_ENTRIES_PER_MAILBOX, MAX_FETCH_BYTES, MAX_FETCH_LIMIT, MAX_JOINS_PER_MAILBOX,
    MAX_KP_PER_DEPOSIT, MAX_PAYLOAD, ServerInfo, SlotBody,
};
use rainshadow_proto::b64;
use rainshadow_proto::b64::B64;
use rainshadow_proto::epoch::{EpochKeys, EpochWriter};
use rainshadow_proto::ids::{MailboxId, MemberId, Secret32, ServerNetId};
use rainshadow_proto::kpstore::{self, Store};
use rainshadow_proto::kdf;
use rainshadow_server::db::MailboxKind;
use rainshadow_server::{AppState, Db, ManualClock, ServerConfig, mint_ticket, router};
use serde_json::{Value, json};
use tower::ServiceExt;

/// b64 of `KEY`.
const TOKEN: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc";
const KEY: [u8; 32] = [7; 32];
const NET: ServerNetId = ServerNetId([9; 16]);
const TTL: u64 = 1000;
const T0: u64 = 1_700_000_000;

struct Srv {
    app: Router,
    state: AppState,
    clock: Arc<ManualClock>,
}

fn server() -> Srv {
    server_with_db(Db::open(":memory:").unwrap())
}

fn server_with_db(db: Db) -> Srv {
    let clock = Arc::new(ManualClock::new(T0));
    let state = AppState::new(
        db,
        ServerConfig {
            ttl_secs: TTL,
            network_idle_days: 365,
            debug_log_ids: false,
            ..Default::default()
        },
        clock.clone(),
    );
    // The test network, unless the database already has it (restart test).
    let db = state.db();
    if db.key_state(NET.as_bytes(), &kdf::key_hash(&KEY), T0).unwrap() == rainshadow_server::db::KeyState::Invalid {
        let t = kdf::key_hash(b"test-ticket");
        db.ticket_add(&t, T0).unwrap();
        assert!(db.network_create(&t, &kdf::key_hash(&KEY), NET.as_bytes(), T0).unwrap());
    }
    Srv {
        app: router(state.clone()),
        state,
        clock,
    }
}

struct Resp {
    status: StatusCode,
    body: Vec<u8>,
}

impl Resp {
    fn json<T: serde::de::DeserializeOwned>(&self) -> T {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&self.body)))
    }
    fn error(&self) -> String {
        self.json::<Value>()["error"].as_str().unwrap().to_string()
    }
}

async fn call(app: &Router, method: Method, uri: &str, token: Option<&str>, body: Option<String>) -> Resp {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        b = b.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    let req = match body {
        Some(s) => b
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(s))
            .unwrap(),
        None => b.body(Body::empty()).unwrap(),
    };
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let body = res.into_body().collect().await.unwrap().to_bytes().to_vec();
    Resp { status, body }
}

fn mid(n: u8) -> MailboxId {
    MailboxId([n; 32])
}

/// Where the server stores the test network's object `inner`.
fn outer(inner: &MailboxId) -> MailboxId {
    kdf::scoped_id(&NET, inner)
}

fn append_body(payload: &[u8], commit: bool) -> String {
    json!({ "payload": b64::encode(payload), "commit": commit }).to_string()
}

async fn append(app: &Router, id: &MailboxId, payload: &[u8], commit: bool) -> Resp {
    call_h(
        app,
        Method::POST,
        api::NET_MAILBOX_PATH,
        Some(&NET),
        Some(id),
        Some(TOKEN),
        Some(append_body(payload, commit)),
    )
    .await
}

/// An epoch's keys (SPEC §4), from a made-up epoch secret.
fn epoch(n: u8) -> EpochKeys {
    EpochKeys::derive(&[n; 32])
}

fn member(n: u8) -> EpochWriter {
    EpochWriter::member(&epoch(n))
}

fn joiner(n: u8) -> EpochWriter {
    let k = epoch(n);
    EpochWriter::joiner(k.member_pub(), k.join.clone())
}

/// An append to inner ID `id` carrying `sig` (or none).
async fn append_with(app: &Router, id: &MailboxId, payload: &[u8], sig: Option<EpochSignature>) -> Resp {
    let body = serde_json::to_string(&AppendRequest {
        payload: B64(payload.to_vec()),
        commit: false,
        signed: sig,
    })
    .unwrap();
    call_h(app, Method::POST, api::NET_MAILBOX_PATH, Some(&NET), Some(id), Some(TOKEN), Some(body)).await
}

/// A signed append to `w`'s epoch mailbox.
async fn append_signed(app: &Router, w: &EpochWriter, payload: &[u8]) -> Resp {
    append_with(app, &w.mailbox(), payload, Some(w.sign(payload))).await
}

async fn fetch(app: &Router, id: &MailboxId, after: u64, limit: Option<u32>) -> FetchResponse {
    let mut uri = format!("{}?after={after}", api::MAILBOX_PATH);
    if let Some(l) = limit {
        uri.push_str(&format!("&limit={l}"));
    }
    let r = call_h(app, Method::GET, &uri, None, Some(&outer(id)), None, None).await;
    assert_eq!(r.status, StatusCode::OK);
    r.json()
}

async fn slot_put(app: &Router, id: &MailboxId, payload: &[u8]) -> Resp {
    let body = json!({ "payload": b64::encode(payload) }).to_string();
    call_h(app, Method::PUT, api::NET_SLOT_PATH, Some(&NET), Some(id), Some(TOKEN), Some(body)).await
}

async fn slot_get(app: &Router, id: &MailboxId) -> Resp {
    call_h(app, Method::GET, api::SLOT_PATH, None, Some(&outer(id)), None, None).await
}

/// A KeyPackage store owned by the Ed25519 key with seed `[n; 32]` (SPEC §6.2): only that
/// key deposits and reads the count, and claims need `claim`.
#[derive(Clone)]
struct KpStore {
    seed: [u8; 32],
    store: Store,
}

impl KpStore {
    fn id(&self) -> MailboxId {
        self.store.keys.mailbox
    }
}

fn kp_store(n: u8) -> KpStore {
    let seed = [n; 32];
    let store = Store::derive(&Secret32([n ^ 0x55; 32]), &MemberId([n; 16]), &kpstore::public_key(&seed)).unwrap();
    KpStore { seed, store }
}

fn kp_deposit_body(st: &KpStore, payloads: &[&[u8]], last_resort: Option<&[u8]>) -> KpDepositRequest {
    let ps: Vec<Vec<u8>> = payloads.iter().map(|p| p.to_vec()).collect();
    let sig = kpstore::sign(&st.seed, &st.store.deposit_message(&ps, last_resort));
    st.store.deposit_request(ps, last_resort.map(|p| p.to_vec()), sig)
}

async fn kp_deposit_req(app: &Router, id: &MailboxId, req: &KpDepositRequest) -> Resp {
    let body = serde_json::to_string(req).unwrap();
    call_h(app, Method::POST, api::NET_KP_PATH, Some(&NET), Some(id), Some(TOKEN), Some(body)).await
}

async fn kp_deposit(app: &Router, st: &KpStore, payloads: &[&[u8]]) -> Resp {
    kp_deposit_req(app, &st.id(), &kp_deposit_body(st, payloads, None)).await
}

async fn kp_claim_with(app: &Router, st: &KpStore, token: Option<&Secret32>) -> Resp {
    let body = serde_json::to_string(&KpClaimRequest { token: token.map(|t| B64(t.as_bytes().to_vec())) }).unwrap();
    call_h(app, Method::POST, api::NET_KP_CLAIM_PATH, Some(&NET), Some(&st.id()), Some(TOKEN), Some(body)).await
}

async fn kp_claim(app: &Router, st: &KpStore) -> Resp {
    kp_claim_with(app, st, Some(&st.store.claim)).await
}

async fn kp_status_signed(app: &Router, st: &KpStore, seed: &[u8; 32]) -> Resp {
    let sig = kpstore::sign(seed, &st.store.count_message());
    let body = serde_json::to_string(&st.store.count_request(sig)).unwrap();
    call_h(app, Method::POST, api::NET_KP_COUNT_PATH, Some(&NET), Some(&st.id()), Some(TOKEN), Some(body)).await
}

async fn kp_status(app: &Router, st: &KpStore) -> KpCountResponse {
    let r = kp_status_signed(app, st, &st.seed).await;
    assert_eq!(r.status, StatusCode::OK);
    r.json()
}

async fn kp_count(app: &Router, st: &KpStore) -> u64 {
    kp_status(app, st).await.count
}

#[tokio::test]
async fn info() {
    let s = server();
    let r = call(&s.app, Method::GET, &api::info_path(), None, None).await;
    assert_eq!(r.status, StatusCode::OK);
    let i: ServerInfo = r.json();
    assert_eq!(i.software, "rainshadow");
    assert_eq!(i.protocol, "v4");
    assert_eq!(i.ttl_secs, TTL);
    assert_eq!(i.max_payload, MAX_PAYLOAD as u64);
}

#[tokio::test]
async fn append_and_fetch() {
    let s = server();
    let id = mid(1);
    for (i, p) in [b"one".as_slice(), b"two", b"three"].iter().enumerate() {
        let r = append(&s.app, &id, p, false).await;
        assert_eq!(r.status, StatusCode::OK);
        assert_eq!(r.json::<AppendResponse>().seq, i as u64 + 1);
    }
    let all = fetch(&s.app, &id, 0, None).await;
    assert!(!all.more);
    let seqs: Vec<u64> = all.entries.iter().map(|e| e.seq).collect();
    assert_eq!(seqs, vec![1, 2, 3]);
    assert_eq!(all.entries[1].payload.0, b"two");

    let page = fetch(&s.app, &id, 0, Some(2)).await;
    assert_eq!(page.entries.len(), 2);
    assert!(page.more);
    let rest = fetch(&s.app, &id, 2, Some(2)).await;
    assert_eq!(rest.entries.len(), 1);
    assert_eq!(rest.entries[0].seq, 3);
    assert!(!rest.more);
    assert!(fetch(&s.app, &id, 3, None).await.entries.is_empty());

    // Other mailboxes are independent and start at seq 1.
    let r = append(&s.app, &mid(2), b"x", false).await;
    assert_eq!(r.json::<AppendResponse>().seq, 1);
}

#[tokio::test]
async fn fetch_limit_is_clamped() {
    let s = server();
    let id = mid(3);
    for _ in 0..(MAX_FETCH_LIMIT + 5) {
        assert_eq!(append(&s.app, &id, b"p", false).await.status, StatusCode::OK);
    }
    let big = fetch(&s.app, &id, 0, Some(10_000)).await;
    assert_eq!(big.entries.len(), MAX_FETCH_LIMIT as usize);
    assert!(big.more);
    let zero = fetch(&s.app, &id, 0, Some(0)).await;
    assert_eq!(zero.entries.len(), 1);
    let default = fetch(&s.app, &id, 0, None).await;
    assert_eq!(default.entries.len(), api::DEFAULT_FETCH_LIMIT as usize);
}

#[tokio::test]
async fn unknown_ids_behave_as_empty() {
    let s = server();
    let id = mid(9);
    let f = fetch(&s.app, &id, 0, None).await;
    assert!(f.entries.is_empty());
    assert!(!f.more);
    let r = slot_get(&s.app, &id).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error(), "not_found");
    assert_eq!(kp_claim(&s.app, &kp_store(9)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(kp_count(&s.app, &kp_store(9)).await, 0);
}

/// The commit flag is retired: an older client's commit append is refused rather than
/// stored as something it would then merge on its own.
#[tokio::test]
async fn the_commit_flag_is_refused() {
    let s = server();
    let r = append(&s.app, &mid(4), b"commit", true).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error(), "commit_flag_retired");
    assert!(fetch(&s.app, &mid(4), 0, None).await.entries.is_empty());
}

/// Security review H2-residual (#11): an epoch mailbox takes only appends signed by one of
/// the epoch keys its ID is bound to. A network key holder without them (an ex-member, a
/// squatted key, a network member outside the group) can't post junk commits there, and
/// can't replay what it reads.
#[tokio::test]
async fn junk_commits_without_the_epoch_key_are_refused() {
    let s = server();
    let m = member(1);
    let id = m.mailbox();

    // Before anyone in the epoch writes, an unsigned squat under its ID...
    assert_eq!(append(&s.app, &id, b"squat", false).await.status, StatusCode::OK);
    // ...is swept away by the first signed append.
    let r = append_signed(&s.app, &m, b"commit-a").await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json::<AppendResponse>().seq, 2);
    let f = fetch(&s.app, &id, 0, None).await;
    assert_eq!(f.entries.iter().map(|e| e.payload.0.clone()).collect::<Vec<_>>(), vec![b"commit-a".to_vec()]);

    // No signature: refused once the mailbox is an epoch mailbox.
    let r = append(&s.app, &id, b"junk", false).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    // Another epoch's key, claiming to be this one's.
    let other = member(2);
    let forged = EpochWriter { member_pub: m.member_pub, join_pub: m.join_pub, ..other.clone() };
    let r = append_signed(&s.app, &forged, b"junk").await;
    assert_eq!((r.status, r.error()), (StatusCode::FORBIDDEN, "bad_signature".into()));
    // A good signature, for another mailbox.
    let r = append_with(&s.app, &id, b"junk", Some(other.sign(b"junk"))).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    // A signature over other bytes.
    let r = append_with(&s.app, &id, b"junk", Some(m.sign(b"commit-a"))).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    // Malformed keys.
    let mut bad = m.sign(b"junk");
    bad.member = B64(vec![1; 31]);
    assert_eq!(append_with(&s.app, &id, b"junk", Some(bad)).await.status, StatusCode::FORBIDDEN);

    // A replay of what anyone can read there is answered with the seq it has, not stored.
    let r = append_with(&s.app, &id, b"commit-a", Some(m.sign(b"commit-a"))).await;
    assert_eq!(r.json::<AppendResponse>().seq, 2);
    // Members' entries aren't capped and carry no flag (SPEC §14, L7).
    for i in 0..(MAX_JOINS_PER_MAILBOX + 4) {
        assert_eq!(append_signed(&s.app, &m, format!("m{i}").as_bytes()).await.status, StatusCode::OK);
    }
    let f = fetch(&s.app, &id, 0, Some(MAX_FETCH_LIMIT)).await;
    assert_eq!(f.entries.len() as u64, 1 + MAX_JOINS_PER_MAILBOX + 4);
    let raw = String::from_utf8_lossy(&call_h(&s.app, Method::GET, api::MAILBOX_PATH, None, Some(&outer(&id)), None, None).await.body).to_string();
    assert!(!raw.contains("commit"), "{raw}");
}

/// Every network member can read an open channel's join key, so join-signed appends
/// (external commits) are capped per epoch mailbox; members' appends aren't.
#[tokio::test]
async fn join_signed_appends_are_capped() {
    let s = server();
    let (m, j) = (member(41), joiner(41));
    assert_eq!(append_signed(&s.app, &m, b"app").await.status, StatusCode::OK);
    for i in 0..MAX_JOINS_PER_MAILBOX {
        let r = append_signed(&s.app, &j, format!("c{i}").as_bytes()).await;
        assert_eq!(r.status, StatusCode::OK);
    }
    let r = append_signed(&s.app, &j, b"one too many").await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    let cc: CommitConflict = r.json();
    assert_eq!(cc.error, "commit_conflict");
    assert_eq!(cc.commit_seq, 2);
    // Members still get through, commits included.
    assert_eq!(append_signed(&s.app, &m, b"member commit").await.status, StatusCode::OK);
}

#[tokio::test]
async fn entries_per_mailbox_are_capped() {
    let s = server();
    let id = mid(42);
    for _ in 0..MAX_ENTRIES_PER_MAILBOX {
        s.state
            .db()
            .append(outer(&id).as_bytes(), b"x", false, MailboxKind::Scoped, T0, TTL)
            .unwrap();
    }
    let r = append(&s.app, &id, b"overflow", false).await;
    assert_eq!(r.status, StatusCode::INSUFFICIENT_STORAGE);
    assert_eq!(r.error(), "mailbox_full");
    // Expiry frees room again.
    s.clock.advance(TTL);
    assert_eq!(append(&s.app, &id, b"fits", false).await.status, StatusCode::OK);
}

/// Security review M4: one GET can't make the server build a ~700 MB response.
#[tokio::test]
async fn fetch_is_capped_by_bytes() {
    let s = server();
    let id = mid(43);
    let big = vec![7u8; MAX_PAYLOAD];
    for _ in 0..10 {
        assert_eq!(append(&s.app, &id, &big, false).await.status, StatusCode::OK);
    }
    let f = fetch(&s.app, &id, 0, Some(MAX_FETCH_LIMIT)).await;
    let bytes: usize = f.entries.iter().map(|e| e.payload.0.len()).sum();
    assert!(bytes <= MAX_FETCH_BYTES, "{bytes}");
    assert_eq!(f.entries.len(), MAX_FETCH_BYTES / MAX_PAYLOAD);
    assert!(f.more);
    // A single entry bigger than the cap would still be returned alone (progress).
    let rest = fetch(&s.app, &id, f.entries.last().unwrap().seq, Some(MAX_FETCH_LIMIT)).await;
    assert!(!rest.entries.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn concurrent_commits_get_a_total_order() {
    let s = server();
    let id = member(5).mailbox();
    let n = 48;
    let mut tasks = Vec::new();
    for i in 0..n {
        let app = s.app.clone();
        tasks.push(tokio::spawn(async move {
            // Interleave members' appends with external commits.
            let commit = i % 4 != 0;
            let w = if commit { joiner(5) } else { member(5) };
            let r = append_signed(&app, &w, format!("p{i}").as_bytes()).await;
            (commit, r.status, r.body)
        }));
    }
    let mut stored = Vec::new();
    let mut capped = Vec::new();
    let mut plain = 0;
    for t in tasks {
        let (commit, status, body) = t.await.unwrap();
        let r = Resp { status, body };
        match (commit, status) {
            (true, StatusCode::OK) => stored.push(r.json::<AppendResponse>()),
            (true, StatusCode::CONFLICT) => capped.push(r.json::<CommitConflict>().commit_seq),
            (false, StatusCode::OK) => plain += 1,
            other => panic!("unexpected {other:?}"),
        }
    }
    // 36 external commits race; exactly MAX_JOINS_PER_MAILBOX are stored, the rest are
    // refused.
    assert_eq!(stored.len() as u64, MAX_JOINS_PER_MAILBOX);
    assert_eq!(capped.len() as u64, 36 - MAX_JOINS_PER_MAILBOX);
    assert_eq!(plain, 12);
    // Everyone agrees on which one came first.
    let first = stored.iter().map(|r| r.seq).min().unwrap();
    assert!(capped.iter().all(|&s| s == first));

    let f = fetch(&s.app, &id, 0, None).await;
    let total = 12 + MAX_JOINS_PER_MAILBOX;
    assert_eq!(f.entries.len() as u64, total);
    let seqs: Vec<u64> = f.entries.iter().map(|e| e.seq).collect();
    assert_eq!(seqs, (1..=total).collect::<Vec<_>>(), "seqs are dense and ascending");
}

#[tokio::test]
async fn writes_require_the_network_key() {
    let s = server();
    let id = mid(6);
    let ab = || Some(append_body(b"x", false));
    let sb = || Some(json!({ "payload": "eA" }).to_string());
    let kb = || Some(json!({ "payloads": ["eA"] }).to_string());

    let other = b64::encode(&[8u8; 32]);
    let short = b64::encode(&[7u8; 31]);
    for token in [None, Some("wrong"), Some(""), Some(other.as_str()), Some(short.as_str()), Some("BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcX")] {
        for (m, uri, body) in [
            (Method::POST, api::NET_MAILBOX_PATH, ab()),
            (Method::PUT, api::NET_SLOT_PATH, sb()),
            (Method::POST, api::NET_KP_PATH, kb()),
            (Method::POST, api::NET_KP_CLAIM_PATH, None),
        ] {
            let r = call_h(&s.app, m.clone(), uri, Some(&NET), Some(&id), token, body).await;
            assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{m} {uri} {token:?}");
            assert_eq!(r.error(), "unauthorized");
        }
    }

    // Wrong scheme with the right token.
    let req = Request::builder()
        .method(Method::POST)
        .uri(api::NET_MAILBOX_PATH)
        .header(api::NET_HEADER, NET.to_b64())
        .header(api::ID_HEADER, id.to_b64())
        .header(header::AUTHORIZATION, format!("Basic {TOKEN}"))
        .body(Body::from(append_body(b"x", false)))
        .unwrap();
    assert_eq!(
        s.app.clone().oneshot(req).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );

    // Nothing was written.
    assert!(fetch(&s.app, &id, 0, None).await.entries.is_empty());
    assert_eq!(slot_get(&s.app, &id).await.status, StatusCode::NOT_FOUND);

    // The old unscoped write paths are gone.
    let r = call_h(&s.app, Method::POST, api::MAILBOX_PATH, None, Some(&id), Some(TOKEN), ab()).await;
    assert_eq!(r.status, StatusCode::METHOD_NOT_ALLOWED);

    // Reads never need a key; writes with it succeed.
    assert_eq!(append(&s.app, &id, b"x", false).await.status, StatusCode::OK);
}

#[tokio::test]
async fn bad_requests() {
    let s = server();
    let id = mid(7);

    let ab = || Some(append_body(b"x", false));
    for bad in ["short", "!!!!", &b64::encode(&[0u8; 31]), &b64::encode(&[0u8; 33])] {
        let r = call_ids(&s.app, Method::GET, api::MAILBOX_PATH, None, Some(bad), None, None).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}");
        assert_eq!(r.error(), "bad_id");
        let net = NET.to_b64();
        let r = call_ids(&s.app, Method::POST, api::NET_MAILBOX_PATH, Some(&net), Some(bad), Some(TOKEN), ab()).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST);
        let r = call_ids(&s.app, Method::GET, api::SLOT_PATH, None, Some(bad), None, None).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST);
        let r = call_ids(&s.app, Method::POST, api::NET_KP_COUNT_PATH, Some(&net), Some(bad), Some(TOKEN), Some("{}".into())).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST);
    }
    let r = call_ids(&s.app, Method::POST, api::NET_MAILBOX_PATH, Some("short"), Some(&id.to_b64()), Some(TOKEN), ab()).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error(), "bad_network");

    let mb = |body: String| call_h(&s.app, Method::POST, api::NET_MAILBOX_PATH, Some(&NET), Some(&id), Some(TOKEN), Some(body));
    for body in ["not json", "{}", r#"{"payload":"***"}"#, r#"{"payload":5}"#] {
        let r = mb(body.into()).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(r.error(), "bad_body");
    }
    let r = mb(append_body(b"", false)).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error(), "empty_payload");

    let r = call_h(&s.app, Method::GET, &format!("{}?after=-1", api::MAILBOX_PATH), None, Some(&outer(&id)), None, None).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error(), "bad_query");

    // KP deposit: empty list (without a last resort) and too many.
    let st = kp_store(3);
    let r = kp_deposit(&s.app, &st, &[]).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let many: Vec<&[u8]> = vec![b"k"; MAX_KP_PER_DEPOSIT + 1];
    let r = kp_deposit(&s.app, &st, &many).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error(), "bad_kp_count");
    let max: Vec<&[u8]> = vec![b"k"; MAX_KP_PER_DEPOSIT];
    assert_eq!(kp_deposit(&s.app, &st, &max).await.status, StatusCode::OK);
    let r = kp_deposit_req(&s.app, &st.id(), &kp_deposit_body(&st, &[], Some(b"lr"))).await;
    assert_eq!(r.status, StatusCode::OK, "a last resort alone is a deposit");

    let r = call(&s.app, Method::GET, "/v2/nope", None, None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error(), "not_found");
}

#[tokio::test]
async fn payload_size_limits() {
    let s = server();
    let id = mid(8);
    let max = vec![0xab; MAX_PAYLOAD];
    let over = vec![0xab; MAX_PAYLOAD + 1];

    assert_eq!(append(&s.app, &id, &max, false).await.status, StatusCode::OK);
    let r = append(&s.app, &id, &over, false).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(r.error(), "payload_too_large");

    assert_eq!(slot_put(&s.app, &id, &max).await.status, StatusCode::NO_CONTENT);
    assert_eq!(slot_put(&s.app, &id, &over).await.status, StatusCode::PAYLOAD_TOO_LARGE);
    let r = kp_deposit(&s.app, &kp_store(8), &[b"ok", &over]).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(kp_count(&s.app, &kp_store(8)).await, 0, "rejected deposit stores nothing");

    // A body far over the limit is refused before parsing.
    let huge = "a".repeat(3 * MAX_PAYLOAD);
    let r = call_h(&s.app, Method::POST, api::NET_MAILBOX_PATH, Some(&NET), Some(&id), Some(TOKEN), Some(huge)).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);

    let f = fetch(&s.app, &id, 0, None).await;
    assert_eq!(f.entries.len(), 1);
    assert_eq!(f.entries[0].payload.0.len(), MAX_PAYLOAD);
}

#[tokio::test]
async fn slots() {
    let s = server();
    let id = mid(10);
    assert_eq!(slot_get(&s.app, &id).await.status, StatusCode::NOT_FOUND);
    let r = slot_put(&s.app, &id, b"v1").await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert!(r.body.is_empty());
    assert_eq!(slot_get(&s.app, &id).await.json::<SlotBody>().payload.0, b"v1");
    slot_put(&s.app, &id, b"v2").await;
    assert_eq!(slot_get(&s.app, &id).await.json::<SlotBody>().payload.0, b"v2");
}

#[tokio::test]
async fn key_packages() {
    let s = server();
    let id = kp_store(11);
    let r = kp_deposit(&s.app, &id, &[b"kp1", b"kp2"]).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json::<KpCountResponse>().count, 2);
    let r = kp_deposit(&s.app, &id, &[b"kp3"]).await;
    assert_eq!(r.json::<KpCountResponse>().count, 3);
    assert_eq!(kp_count(&s.app, &id).await, 3);

    let mut claimed = Vec::new();
    for _ in 0..3 {
        let r = kp_claim(&s.app, &id).await;
        assert_eq!(r.status, StatusCode::OK);
        claimed.push(r.json::<SlotBody>().payload.0);
    }
    assert_eq!(claimed, vec![b"kp1".to_vec(), b"kp2".to_vec(), b"kp3".to_vec()]);
    assert_eq!(kp_count(&s.app, &id).await, 0);
    assert_eq!(kp_claim(&s.app, &id).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn concurrent_kp_claims_never_hand_out_the_same_package() {
    let s = server();
    let id = kp_store(12);
    let kps: Vec<Vec<u8>> = (0..10u8).map(|i| vec![b'k', i]).collect();
    let refs: Vec<&[u8]> = kps.iter().map(|k| k.as_slice()).collect();
    kp_deposit(&s.app, &id, &refs).await;
    let mut tasks = Vec::new();
    for _ in 0..20 {
        let app = s.app.clone();
        let id = id.clone();
        tasks.push(tokio::spawn(async move {
            let r = kp_claim(&app, &id).await;
            (r.status, r.body)
        }));
    }
    let mut got = Vec::new();
    let mut misses = 0;
    for t in tasks {
        let (status, body) = t.await.unwrap();
        match status {
            StatusCode::OK => got.push(Resp { status, body }.json::<SlotBody>().payload.0),
            StatusCode::NOT_FOUND => misses += 1,
            other => panic!("{other}"),
        }
    }
    got.sort();
    assert_eq!(got, kps);
    assert_eq!(misses, 10);
}

#[tokio::test]
async fn namespaces_are_separate() {
    let s = server();
    let st = kp_store(13);
    let id = st.id();
    append(&s.app, &id, b"entry", false).await;
    assert_eq!(slot_get(&s.app, &id).await.status, StatusCode::NOT_FOUND);
    assert_eq!(kp_count(&s.app, &st).await, 0);
    slot_put(&s.app, &id, b"slot").await;
    kp_deposit(&s.app, &st, &[b"kp"]).await;
    let f = fetch(&s.app, &id, 0, None).await;
    assert_eq!(f.entries.len(), 1);
    assert_eq!(f.entries[0].payload.0, b"entry");
    assert_eq!(slot_get(&s.app, &id).await.json::<SlotBody>().payload.0, b"slot");
    assert_eq!(kp_claim(&s.app, &st).await.json::<SlotBody>().payload.0, b"kp");
}

#[tokio::test]
async fn ttl_expiry_entries_slots_kps() {
    let s = server();
    let (mb, sl, kp) = (mid(20), mid(21), kp_store(22));
    append(&s.app, &mb, b"old", false).await;
    slot_put(&s.app, &sl, b"old").await;
    kp_deposit(&s.app, &kp, &[b"old"]).await;

    s.clock.advance(TTL / 2);
    append(&s.app, &mb, b"newer", false).await;
    kp_deposit(&s.app, &kp, &[b"newer"]).await;

    // Just before the first writes expire, everything is visible.
    s.clock.advance(TTL / 2 - 1);
    assert_eq!(fetch(&s.app, &mb, 0, None).await.entries.len(), 2);
    assert_eq!(slot_get(&s.app, &sl).await.status, StatusCode::OK);
    assert_eq!(kp_count(&s.app, &kp).await, 2);

    // At exactly ttl the first writes are gone, even without a sweep.
    s.clock.advance(1);
    let f = fetch(&s.app, &mb, 0, None).await;
    assert_eq!(f.entries.len(), 1);
    assert_eq!(f.entries[0].seq, 2);
    assert_eq!(slot_get(&s.app, &sl).await.status, StatusCode::NOT_FOUND);
    assert_eq!(kp_count(&s.app, &kp).await, 1);
    assert_eq!(kp_claim(&s.app, &kp).await.json::<SlotBody>().payload.0, b"newer");

    let stats = s.state.sweep().unwrap();
    assert_eq!(stats.entries, 1);
    assert_eq!(stats.slots, 1);
    assert_eq!(stats.kps, 1, "the expired kp is still stored until the sweep");

    // A put refreshes a slot's lifetime.
    slot_put(&s.app, &sl, b"a").await;
    s.clock.advance(TTL - 1);
    slot_put(&s.app, &sl, b"b").await;
    s.clock.advance(TTL - 1);
    assert_eq!(slot_get(&s.app, &sl).await.json::<SlotBody>().payload.0, b"b");
}

#[tokio::test]
async fn seq_counter_survives_entry_expiry() {
    let s = server();
    let id = mid(30);
    for _ in 0..3 {
        append(&s.app, &id, b"x", false).await;
    }
    // Entries expire and are swept, but the counter must not restart (SPEC §6.4).
    s.clock.advance(TTL);
    s.state.sweep().unwrap();
    assert!(fetch(&s.app, &id, 0, None).await.entries.is_empty());
    let r = append(&s.app, &id, b"y", false).await;
    assert_eq!(r.json::<AppendResponse>().seq, 4);

    // Counter survives until the mailbox has been empty for a further ttl...
    s.clock.advance(2 * TTL - 1);
    s.state.sweep().unwrap();
    assert_eq!(append(&s.app, &id, b"z", false).await.json::<AppendResponse>().seq, 5);

    // ...and is forgotten after that.
    s.clock.advance(2 * TTL);
    let stats = s.state.sweep().unwrap();
    assert_eq!(stats.mailboxes, 1);
    assert_eq!(append(&s.app, &id, b"w", false).await.json::<AppendResponse>().seq, 1);
}

#[tokio::test]
async fn expired_commits_do_not_count() {
    let s = server();
    let j = joiner(31);
    for i in 0..MAX_JOINS_PER_MAILBOX {
        append_signed(&s.app, &j, &[i as u8]).await;
    }
    assert_eq!(append_signed(&s.app, &j, b"c").await.status, StatusCode::CONFLICT);
    s.clock.advance(TTL);
    // The expired ones are gone from the cap, and from the replay check.
    let r = append_signed(&s.app, &j, &[0]).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json::<AppendResponse>().seq, MAX_JOINS_PER_MAILBOX + 1);
}

#[tokio::test]
async fn state_persists_across_restart() {
    // A unique dir, removed on drop with the database and its -wal/-shm files.
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("s.db").to_str().unwrap().to_string();
    let id = mid(40);
    {
        let s = server_with_db(Db::open(&p).unwrap());
        append(&s.app, &id, b"a", false).await;
        append(&s.app, &id, b"b", false).await;
        append_signed(&s.app, &member(40), b"e").await;
        slot_put(&s.app, &id, b"slot").await;
        kp_deposit(&s.app, &kp_store(40), &[b"kp"]).await;
        s.state.db().meta_set("note", "persisted").unwrap();
    }
    {
        let db = Db::open(&p).unwrap();
        assert_eq!(db.meta_get("note").unwrap().as_deref(), Some("persisted"));
        // The network and its key survived too: writes still work.
        let s = server_with_db(db);
        assert_eq!(fetch(&s.app, &id, 0, None).await.entries.len(), 2);
        assert_eq!(append(&s.app, &id, b"c", false).await.json::<AppendResponse>().seq, 3);
        // The epoch mailbox is still one: no unsigned appends, replays answered.
        let e = member(40);
        assert_eq!(append(&s.app, &e.mailbox(), b"x", false).await.status, StatusCode::UNAUTHORIZED);
        assert_eq!(append_signed(&s.app, &e, b"e").await.json::<AppendResponse>().seq, 1);
        assert_eq!(slot_get(&s.app, &id).await.json::<SlotBody>().payload.0, b"slot");
        assert_eq!(kp_count(&s.app, &kp_store(40)).await, 1);
    }
}

#[tokio::test]
async fn storage_holds_only_what_clients_sent() {
    // The server adds nothing of its own to stored blobs.
    let s = server();
    append(&s.app, &mid(50), b"sealed-1", false).await;
    slot_put(&s.app, &mid(51), b"sealed-2").await;
    kp_deposit(&s.app, &kp_store(52), &[b"sealed-3"]).await;
    // Besides the payloads: only opaque 16- and 32-byte IDs and hashes.
    let blobs = s.state.db().all_blobs().unwrap();
    let mut payloads: Vec<Vec<u8>> = blobs
        .iter()
        .filter(|b| b.len() != 16 && b.len() != 32)
        .cloned()
        .collect();
    payloads.sort();
    assert_eq!(
        payloads,
        vec![b"sealed-1".to_vec(), b"sealed-2".to_vec(), b"sealed-3".to_vec()]
    );
    // Objects are stored under their outer IDs; the inner IDs and the network's key are not
    // stored anywhere.
    for inner in [mid(50), mid(51), kp_store(52).id()] {
        assert!(blobs.contains(&outer(&inner).0.to_vec()));
        assert!(!blobs.contains(&inner.0.to_vec()));
    }
    assert!(!blobs.contains(&KEY.to_vec()));
}

#[tokio::test]
async fn real_tcp_listener() {
    // Smoke test over an actual socket with a hand-written HTTP/1.1 request.
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let s = server();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = s.app.clone();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let body = append_body(b"over-tcp", false);
    let req = format!(
        "POST {} HTTP/1.1\r\nHost: x\r\n{}: {}\r\n{}: {}\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        api::NET_MAILBOX_PATH,
        api::NET_HEADER,
        NET.to_b64(),
        api::ID_HEADER,
        mid(60).to_b64(),
        body.len()
    );
    let mut sock = tokio::net::TcpStream::connect(addr).await.unwrap();
    sock.write_all(req.as_bytes()).await.unwrap();
    let mut out = String::new();
    sock.read_to_string(&mut out).await.unwrap();
    assert!(out.starts_with("HTTP/1.1 200"), "{out}");
    assert!(out.ends_with(r#"{"seq":1}"#), "{out}");
}

// ---------------------------------------------------------------------------------------
// v2: admission, keys, rotation, invites (SPEC §6.3, §7.4)
// ---------------------------------------------------------------------------------------

fn key_b64(k: &[u8; 32]) -> String {
    b64::encode(k)
}

async fn create_network(s: &Srv, ticket: &str, key: &[u8; 32]) -> Resp {
    let body = json!({ "ticket": ticket, "key_hash": b64::encode(&kdf::key_hash(key)) }).to_string();
    call(&s.app, Method::POST, &api::networks_path(), None, Some(body)).await
}

async fn net_append(s: &Srv, net: &ServerNetId, key: &[u8; 32], id: &MailboxId) -> StatusCode {
    call_h(
        &s.app,
        Method::POST,
        api::NET_MAILBOX_PATH,
        Some(net),
        Some(id),
        Some(&key_b64(key)),
        Some(append_body(b"x", false)),
    )
    .await
    .status
}

async fn rotate(s: &Srv, net: &ServerNetId, key: &[u8; 32], next: &[u8; 32]) -> StatusCode {
    let body = json!({ "next_hash": b64::encode(&kdf::key_hash(next)) }).to_string();
    call_h(&s.app, Method::POST, api::KEY_PATH, Some(net), None, Some(&key_b64(key)), Some(body))
        .await
        .status
}

async fn key_status(s: &Srv, net: &ServerNetId, key: &[u8; 32]) -> Resp {
    call_h(&s.app, Method::GET, api::KEY_PATH, Some(net), None, Some(&key_b64(key)), None).await
}

#[tokio::test]
async fn tickets_admit_networks_once() {
    let s = server();
    let t = mint_ticket(s.state.db(), T0).unwrap();
    assert_eq!(s.state.db().ticket_count(T0).unwrap(), 1);
    let k = [1u8; 32];
    let r = create_network(&s, &t, &k).await;
    assert_eq!(r.status, StatusCode::OK);
    let net = r.json::<api::CreateNetworkResponse>().network;
    assert_ne!(net, NET);
    assert_eq!(s.state.db().ticket_count(T0).unwrap(), 0);
    assert_eq!(net_append(&s, &net, &k, &mid(1)).await, StatusCode::OK);

    // Single use; unknown and malformed tickets are refused alike.
    for bad in [t.as_str(), "unknown", "has space", ""] {
        let r = create_network(&s, bad, &[2u8; 32]).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{bad}");
        assert_eq!(r.error(), "bad_ticket");
    }
    // Unused tickets expire.
    let t2 = mint_ticket(s.state.db(), T0).unwrap();
    s.clock.advance(rainshadow_server::db::TICKET_TTL_SECS);
    assert_eq!(create_network(&s, &t2, &[3u8; 32]).await.status, StatusCode::FORBIDDEN);
    // The ticket itself is stored nowhere.
    let blobs = s.state.db().all_blobs().unwrap();
    assert!(!blobs.iter().any(|b| b.windows(t.len()).any(|w| w == t.as_bytes())));
}

#[tokio::test]
async fn keys_are_scoped_to_their_network() {
    let s = server();
    let t = mint_ticket(s.state.db(), T0).unwrap();
    let k2 = [2u8; 32];
    let net2 = create_network(&s, &t, &k2).await.json::<api::CreateNetworkResponse>().network;
    let id = mid(70);
    // Each key writes only in its own network.
    assert_eq!(net_append(&s, &NET, &k2, &id).await, StatusCode::UNAUTHORIZED);
    assert_eq!(net_append(&s, &net2, &KEY, &id).await, StatusCode::UNAUTHORIZED);
    assert_eq!(net_append(&s, &net2, &k2, &id).await, StatusCode::OK);
    // The same inner ID in two networks is two different objects.
    assert_eq!(net_append(&s, &NET, &KEY, &id).await, StatusCode::OK);
    assert_eq!(fetch(&s.app, &id, 0, None).await.entries.len(), 1);
    let r = call_h(&s.app, Method::GET, api::MAILBOX_PATH, None, Some(&kdf::scoped_id(&net2, &id)), None, None).await;
    assert_eq!(r.json::<FetchResponse>().entries.len(), 1);
    // Nothing is stored under the inner ID.
    let r = call_h(&s.app, Method::GET, api::MAILBOX_PATH, None, Some(&id), None, None).await;
    assert!(r.json::<FetchResponse>().entries.is_empty());
    // A key for an unknown network is refused.
    assert_eq!(net_append(&s, &ServerNetId([1; 16]), &KEY, &id).await, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn rotation_grace_and_rekey_window() {
    let s = server();
    let (k1, k2, k3) = (KEY, [2u8; 32], [3u8; 32]);
    let st = key_status(&s, &NET, &k1).await.json::<api::KeyStatus>();
    assert_eq!((st.valid, st.expires_in), (true, None));
    // Only keys of the network may rotate.
    assert_eq!(rotate(&s, &NET, &[9u8; 32], &k3).await, StatusCode::UNAUTHORIZED);

    assert_eq!(rotate(&s, &NET, &k1, &k2).await, StatusCode::NO_CONTENT);
    assert_eq!(rotate(&s, &NET, &k1, &k2).await, StatusCode::NO_CONTENT, "idempotent");
    let st = key_status(&s, &NET, &k1).await.json::<api::KeyStatus>();
    assert_eq!((st.valid, st.expires_in), (true, Some(api::KEY_GRACE_SECS)));
    // Both write during the grace.
    assert_eq!(net_append(&s, &NET, &k1, &mid(1)).await, StatusCode::OK);
    assert_eq!(net_append(&s, &NET, &k2, &mid(1)).await, StatusCode::OK);
    s.clock.advance(api::KEY_GRACE_SECS);
    // After it the old key can't write, but may still register a successor (rekey window).
    assert_eq!(net_append(&s, &NET, &k1, &mid(1)).await, StatusCode::UNAUTHORIZED);
    assert_eq!(net_append(&s, &NET, &k2, &mid(1)).await, StatusCode::OK);
    let st = key_status(&s, &NET, &k1).await.json::<api::KeyStatus>();
    assert_eq!((st.valid, st.expires_in), (false, Some(0)));
    assert_eq!(rotate(&s, &NET, &k1, &k3).await, StatusCode::NO_CONTENT);
    assert_eq!(net_append(&s, &NET, &k3, &mid(1)).await, StatusCode::OK);
    // A second successor didn't cut the first one off.
    assert_eq!(net_append(&s, &NET, &k2, &mid(1)).await, StatusCode::OK);
    // Past the rekey window the old key is gone for good.
    s.clock.advance(api::REKEY_WINDOW_SECS);
    assert_eq!(rotate(&s, &NET, &k1, &[4u8; 32]).await, StatusCode::UNAUTHORIZED);
    assert_eq!(key_status(&s, &NET, &k1).await.status, StatusCode::UNAUTHORIZED);
    s.state.sweep().unwrap();
    assert_eq!(rotate(&s, &NET, &k1, &[4u8; 32]).await, StatusCode::UNAUTHORIZED);
    assert_eq!(net_append(&s, &NET, &k2, &mid(1)).await, StatusCode::OK);
}

async fn probe(s: &Srv, net: &ServerNetId, key: &[u8; 32]) -> Resp {
    let p = kdf::key_probe(&kdf::key_hash(key));
    let body = json!({ "probe": b64::encode(&p) }).to_string();
    call_h(&s.app, Method::POST, api::KEY_PROBE_PATH, Some(net), None, None, Some(body)).await
}

/// `/server move` checks an unverified URL with a hash of the key's stored hash, never the
/// key (SPEC §6.7). The probe needs no auth, says `known` for every live key of the network
/// (writing or in its rekey window) and `false` alike for another key, another network or
/// an unknown network, and takes nothing but a 32-byte probe.
#[tokio::test]
async fn key_probe_answers_by_hash_without_the_key() {
    let s = server();
    let r = probe(&s, &NET, &KEY).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.json::<api::KeyProbeResponse>().known);
    assert!(!probe(&s, &NET, &[8u8; 32]).await.json::<api::KeyProbeResponse>().known);
    assert!(!probe(&s, &ServerNetId([1; 16]), &KEY).await.json::<api::KeyProbeResponse>().known);

    // The raw key, or its stored hash, is not a probe: a client that sent either by mistake
    // would get `false`, not a match.
    for not_a_probe in [KEY, kdf::key_hash(&KEY)] {
        let body = json!({ "probe": b64::encode(&not_a_probe) }).to_string();
        let r = call_h(&s.app, Method::POST, api::KEY_PROBE_PATH, Some(&NET), None, None, Some(body)).await;
        assert!(!r.json::<api::KeyProbeResponse>().known);
    }
    let body = json!({ "probe": b64::encode(&[1u8; 16]) }).to_string();
    let r = call_h(&s.app, Method::POST, api::KEY_PROBE_PATH, Some(&NET), None, None, Some(body)).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let r = call_h(&s.app, Method::POST, api::KEY_PROBE_PATH, Some(&NET), None, None, Some("nope".into())).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);

    // Rotation: both keys are known through the grace and the rekey window, then the old one
    // is forgotten.
    let k2 = [2u8; 32];
    assert_eq!(rotate(&s, &NET, &KEY, &k2).await, StatusCode::NO_CONTENT);
    assert!(probe(&s, &NET, &KEY).await.json::<api::KeyProbeResponse>().known);
    assert!(probe(&s, &NET, &k2).await.json::<api::KeyProbeResponse>().known);
    s.clock.advance(api::KEY_GRACE_SECS);
    assert!(probe(&s, &NET, &KEY).await.json::<api::KeyProbeResponse>().known, "rekey window");
    s.clock.advance(api::REKEY_WINDOW_SECS);
    assert!(!probe(&s, &NET, &KEY).await.json::<api::KeyProbeResponse>().known);
    assert!(probe(&s, &NET, &k2).await.json::<api::KeyProbeResponse>().known);
}

async fn reg(s: &Srv, inv: &MailboxId, ik: &[u8; 32], key: &str) -> Resp {
    let body = json!({ "key_hash": b64::encode(&kdf::key_hash(ik)), "ttl_secs": 3600 }).to_string();
    call_h(&s.app, Method::PUT, api::NET_INVITE_PATH, Some(&NET), Some(inv), Some(key), Some(body)).await
}

async fn post(s: &Srv, key: [u8; 32], commit: bool, id: MailboxId) -> Resp {
    let k = key_b64(&key);
    call_h(&s.app, Method::POST, api::INVITE_PATH, None, Some(&id), Some(&k), Some(append_body(b"join", commit))).await
}

#[tokio::test]
async fn invite_keys_append_to_their_mailbox_only() {
    let s = server();
    let inv = mid(80);
    let ik = [5u8; 32];

    // Registering needs the network key.
    assert_eq!(reg(&s, &inv, &ik, &key_b64(&ik)).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reg(&s, &inv, &ik, TOKEN).await.status, StatusCode::NO_CONTENT);

    assert_eq!(post(&s, ik, false, inv).await.status, StatusCode::OK);
    assert_eq!(post(&s, ik, true, inv).await.status, StatusCode::BAD_REQUEST, "no commits");
    assert_eq!(post(&s, ik, false, mid(81)).await.status, StatusCode::UNAUTHORIZED, "other mailbox");
    assert_eq!(post(&s, KEY, false, inv).await.status, StatusCode::UNAUTHORIZED, "network key");
    // Stored under the raw ID; readable without a key.
    let r = call_h(&s.app, Method::GET, api::MAILBOX_PATH, None, Some(&inv), None, None).await;
    assert_eq!(r.json::<FetchResponse>().entries.len(), 1);
    // The invite key can't write in the network's scope.
    assert_eq!(net_append(&s, &NET, &ik, &mid(82)).await, StatusCode::UNAUTHORIZED);

    // Revoked: the key stops working, the entry stays.
    let r = call_h(&s.app, Method::DELETE, api::INVITE_PATH, None, Some(&inv), Some(&key_b64(&ik)), None).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert_eq!(post(&s, ik, false, inv).await.status, StatusCode::UNAUTHORIZED);
    let r = call_h(&s.app, Method::GET, api::MAILBOX_PATH, None, Some(&inv), None, None).await;
    assert_eq!(r.json::<FetchResponse>().entries.len(), 1);

    // Expiry.
    assert_eq!(reg(&s, &inv, &ik, TOKEN).await.status, StatusCode::NO_CONTENT);
    assert_eq!(post(&s, ik, false, inv).await.status, StatusCode::OK);
    s.clock.advance(3600);
    assert_eq!(post(&s, ik, false, inv).await.status, StatusCode::UNAUTHORIZED);
}

/// An invite key never writes into a mailbox created in a network's scope, and a network
/// write never lands in an invite mailbox, even though both live in one ID namespace.
/// Otherwise anyone holding *some* network key could register an "invite key" for the outer
/// ID of another network's epoch mailbox (leaked by a proxy log, say) and fill it with junk
/// until the entry cap froze that group.
#[tokio::test]
async fn invite_keys_cannot_write_into_scoped_mailboxes() {
    let s = server();
    // A group's epoch mailbox, written by its members through the network scope.
    let inner = mid(90);
    assert_eq!(append(&s.app, &inner, b"chat", false).await.status, StatusCode::OK);
    let victim = outer(&inner);
    // The attacker knows the outer ID and holds a network key (here: the same network's,
    // which is the strongest case; any other network's key works the same way).
    let ik = [6u8; 32];
    // A live network mailbox can't be registered as an invite mailbox at all...
    assert_eq!(reg(&s, &victim, &ik, TOKEN).await.status, StatusCode::CONFLICT);
    assert_eq!(post(&s, ik, false, victim).await.status, StatusCode::UNAUTHORIZED);
    // ...and even a registration from before the row had a kind can't write into it.
    s.state
        .db()
        .raw_execute(
            "INSERT INTO invites (mailbox, hash, expires) VALUES (?1, ?2, ?3)",
            &[&&victim.as_bytes()[..], &&kdf::key_hash(&ik)[..], &((T0 + 3600) as i64)],
        )
        .unwrap();
    assert_eq!(post(&s, ik, false, victim).await.status, StatusCode::UNAUTHORIZED);
    let r = call_h(&s.app, Method::GET, api::MAILBOX_PATH, None, Some(&victim), None, None).await;
    assert_eq!(r.json::<FetchResponse>().entries.len(), 1, "nothing was appended");
    // The members keep writing as before.
    assert_eq!(append(&s.app, &inner, b"more", false).await.status, StatusCode::OK);

    // The other way round: a scoped write takes an invite mailbox over, junk and registration
    // included. A stored scoped ID is a hash of the inner one, so only the network itself can
    // produce one; an invite registration under it can only be a squat (see
    // `a_dormant_scoped_mailbox_cannot_be_squatted_by_an_invite_key`).
    let inv = mid(91);
    assert_eq!(reg(&s, &inv, &ik, TOKEN).await.status, StatusCode::NO_CONTENT);
    assert_eq!(post(&s, ik, false, inv).await.status, StatusCode::OK);
    assert!(matches!(
        s.state
            .db()
            .append(inv.as_bytes(), b"x", false, MailboxKind::Scoped, T0, TTL)
            .unwrap(),
        rainshadow_server::db::AppendOutcome::Appended { .. }
    ));
    assert_eq!(post(&s, ik, false, inv).await.status, StatusCode::UNAUTHORIZED);

    // A mailbox from before the rule (kind unknown) takes the kind of its next append.
    let legacy = mid(92);
    s.state
        .db()
        .append(legacy.as_bytes(), b"old", false, MailboxKind::Invite, T0, TTL)
        .unwrap();
    s.state
        .db()
        .raw_execute("UPDATE mailboxes SET kind = NULL WHERE id = ?1", &[&&legacy.as_bytes()[..]])
        .unwrap();
    assert_eq!(reg(&s, &legacy, &ik, TOKEN).await.status, StatusCode::NO_CONTENT);
    assert_eq!(post(&s, ik, false, legacy).await.status, StatusCode::OK);
    // ...and, like any invite mailbox, yields to a scoped write.
    assert!(matches!(
        s.state
            .db()
            .append(legacy.as_bytes(), b"x", false, MailboxKind::Scoped, T0, TTL)
            .unwrap(),
        rainshadow_server::db::AppendOutcome::Appended { .. }
    ));
}

/// The first key registered for an invite mailbox keeps it until it expires: a holder of
/// another network's key who learns the mailbox ID can neither take the invite over nor
/// revoke it. The same key may re-register (refreshing its expiry).
#[tokio::test]
async fn invite_registration_is_first_come_until_expiry() {
    let s = server();
    let inv = mid(93);
    let (ik, other) = ([7u8; 32], [8u8; 32]);
    assert_eq!(reg(&s, &inv, &ik, TOKEN).await.status, StatusCode::NO_CONTENT);
    // Someone else (with a network key of their own) tries to replace it.
    let r = reg(&s, &inv, &other, TOKEN).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.error(), "invite_taken");
    assert_eq!(post(&s, other, false, inv).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(post(&s, ik, false, inv).await.status, StatusCode::OK);
    // ...and can't revoke it: revocation needs the registered key.
    let r = call_h(&s.app, Method::DELETE, api::INVITE_PATH, None, Some(&inv), Some(&key_b64(&other)), None).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(post(&s, ik, false, inv).await.status, StatusCode::OK);
    // The owner re-registers freely (same hash): the expiry moves.
    s.clock.advance(3000);
    assert_eq!(reg(&s, &inv, &ik, TOKEN).await.status, StatusCode::NO_CONTENT);
    s.clock.advance(1000);
    assert_eq!(post(&s, ik, false, inv).await.status, StatusCode::OK, "refreshed");
    // Once it has expired, the mailbox ID is free again.
    s.clock.advance(3600);
    assert_eq!(post(&s, ik, false, inv).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reg(&s, &inv, &other, TOKEN).await.status, StatusCode::NO_CONTENT);
    assert_eq!(post(&s, other, false, inv).await.status, StatusCode::OK);
}

#[tokio::test]
async fn idle_networks_are_forgotten() {
    let s = server();
    assert_eq!(net_append(&s, &NET, &KEY, &mid(1)).await, StatusCode::OK);
    s.clock.advance(300 * 86_400);
    s.state.sweep().unwrap();
    // A write a day keeps it alive...
    assert_eq!(net_append(&s, &NET, &KEY, &mid(1)).await, StatusCode::OK);
    s.clock.advance(300 * 86_400);
    s.state.sweep().unwrap();
    assert_eq!(net_append(&s, &NET, &KEY, &mid(1)).await, StatusCode::OK);
    // ...a year without one doesn't.
    s.clock.advance(366 * 86_400);
    s.state.sweep().unwrap();
    assert_eq!(net_append(&s, &NET, &KEY, &mid(1)).await, StatusCode::UNAUTHORIZED);
    assert_eq!(key_status(&s, &NET, &KEY).await.status, StatusCode::UNAUTHORIZED);
}

/// The sweep forgets idle mailboxes, kind included. Someone holding any network key and a
/// dormant group's leaked outer ID could then register an invite key for it and append,
/// which used to lock the group out of its own epoch mailbox (every member write came back
/// 401). The group's next write takes the mailbox back and drops the junk and the
/// registration.
#[tokio::test]
async fn a_dormant_scoped_mailbox_cannot_be_squatted_by_an_invite_key() {
    let s = server();
    let inner = mid(93);
    assert_eq!(append(&s.app, &inner, b"chat", false).await.status, StatusCode::OK);
    let victim = outer(&inner);
    let ik = [6u8; 32];
    // Idle for two TTLs: the sweep forgets the mailbox row, and with it the kind.
    s.clock.advance(2 * TTL + 1);
    s.state.sweep().unwrap();
    assert_eq!(reg(&s, &victim, &ik, TOKEN).await.status, StatusCode::NO_CONTENT);
    assert_eq!(post(&s, ik, false, victim).await.status, StatusCode::OK);
    // The members' next write wins the mailbox back...
    assert_eq!(append(&s.app, &inner, b"more", false).await.status, StatusCode::OK);
    let r = call_h(&s.app, Method::GET, api::MAILBOX_PATH, None, Some(&victim), None, None).await;
    let entries = r.json::<FetchResponse>().entries;
    assert_eq!(entries.len(), 1, "the squatter's entry is gone: {entries:?}");
    // ...the invite key is out, and the members keep writing.
    assert_eq!(post(&s, ik, false, victim).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reg(&s, &victim, &ik, TOKEN).await.status, StatusCode::CONFLICT);
    assert_eq!(append(&s.app, &inner, b"again", false).await.status, StatusCode::OK);
}

/// Invite mailboxes carry a handful of JoinRequests, so whoever holds an invite link gets
/// small caps: 64 KiB per entry and 64 live entries, not a group mailbox's 1 MiB and 16384.
#[tokio::test]
async fn invite_mailboxes_have_small_caps() {
    let s = server();
    let inv = mid(94);
    let ik = [6u8; 32];
    assert_eq!(reg(&s, &inv, &ik, TOKEN).await.status, StatusCode::NO_CONTENT);
    let k = key_b64(&ik);
    let big = vec![1u8; api::MAX_INVITE_PAYLOAD + 1];
    let r = call_h(&s.app, Method::POST, api::INVITE_PATH, None, Some(&inv), Some(&k), Some(append_body(&big, false))).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    let ok = vec![1u8; api::MAX_INVITE_PAYLOAD];
    let r = call_h(&s.app, Method::POST, api::INVITE_PATH, None, Some(&inv), Some(&k), Some(append_body(&ok, false))).await;
    assert_eq!(r.status, StatusCode::OK);
    for _ in 1..api::MAX_INVITE_ENTRIES {
        assert_eq!(post(&s, ik, false, inv).await.status, StatusCode::OK);
    }
    assert_eq!(post(&s, ik, false, inv).await.status, StatusCode::INSUFFICIENT_STORAGE);
}

/// A server at its in-flight cap refuses the next request at once (503) instead of queueing
/// it behind the slow ones until the deadline, so a handful of slow unauthenticated requests
/// can't stall every client for a deadline per round (SPEC §14, "Server load shedding").
#[tokio::test]
async fn requests_past_the_in_flight_cap_are_shed_not_queued() {
    use axum::routing::get;
    use tokio::sync::Notify;

    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let (s, r) = (started.clone(), release.clone());
    let slow = Router::new().route(
        "/slow",
        get(move || {
            let (s, r) = (s.clone(), r.clone());
            async move {
                s.notify_one();
                r.notified().await;
                "done"
            }
        }),
    );
    let app = rainshadow_server::with_limits(slow, Duration::from_secs(60), 1);

    let get = || Request::builder().uri("/slow").body(Body::empty()).unwrap();
    let first = tokio::spawn(app.clone().oneshot(get()));
    started.notified().await;

    // The one slot is taken: the next request is refused now, not at the deadline.
    let shed = tokio::time::timeout(Duration::from_secs(5), app.clone().oneshot(get()))
        .await
        .expect("a shed request answers at once")
        .unwrap();
    assert_eq!(shed.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        shed.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );

    release.notify_one();
    let first = first.await.unwrap().unwrap();
    assert_eq!(first.status(), StatusCode::OK);

    // The slot is free again.
    release.notify_one();
    let third = app.oneshot(get()).await.unwrap();
    assert_eq!(third.status(), StatusCode::OK);
}

// ---------------------------------------------------------------------------------------
// batched reads, body caps and request pools (SPEC §6.2 `POST /v2/fetch`, §6.5)
// ---------------------------------------------------------------------------------------

fn batch_body(items: &[(&MailboxId, u64)]) -> String {
    let items: Vec<Value> = items
        .iter()
        .map(|(id, after)| json!({ "id": id.to_b64(), "after": after }))
        .collect();
    json!({ "mailboxes": items }).to_string()
}

async fn fetch_batch(app: &Router, items: &[(&MailboxId, u64)]) -> Resp {
    call(app, Method::POST, &api::fetch_batch_path(), None, Some(batch_body(items))).await
}

/// One request answers several mailboxes, in the order asked, with cursors honoured and an
/// unknown mailbox read as empty, exactly like the single `GET`.
#[tokio::test]
async fn fetch_batch_answers_each_mailbox_in_order() {
    let s = server();
    for i in 0..3u8 {
        assert_eq!(append(&s.app, &mid(1), &[i], false).await.status, StatusCode::OK);
    }
    assert_eq!(append(&s.app, &mid(2), b"two", false).await.status, StatusCode::OK);

    let a = outer(&mid(1));
    let b = outer(&mid(2));
    let unknown = mid(99);
    let r = fetch_batch(&s.app, &[(&a, 1), (&unknown, 0), (&b, 0)]).await;
    assert_eq!(r.status, StatusCode::OK, "{}", String::from_utf8_lossy(&r.body));
    let pages = r.json::<api::FetchBatchResponse>().pages;
    assert_eq!(pages.len(), 3);
    assert_eq!(pages[0].entries.iter().map(|e| e.seq).collect::<Vec<_>>(), vec![2, 3]);
    assert_eq!(pages[0].entries[0].payload.0, vec![1]);
    assert!(pages[1].entries.is_empty() && !pages[1].more);
    assert_eq!(pages[2].entries.len(), 1);
    // The same pages the single read gives.
    assert_eq!(pages[0], fetch(&s.app, &mid(1), 1, None).await);
    assert_eq!(pages[2], fetch(&s.app, &mid(2), 0, None).await);
}

/// A batch shares one payload budget: once `MAX_FETCH_BYTES` are spent it stops, so the
/// response is bounded like a single fetch and the client asks again for the rest.
#[tokio::test]
async fn fetch_batch_stops_at_the_payload_budget() {
    let s = server();
    let big = vec![0xAB; MAX_PAYLOAD];
    let per_budget = MAX_FETCH_BYTES / MAX_PAYLOAD; // 4
    for _ in 0..per_budget - 1 {
        assert_eq!(append(&s.app, &mid(1), &big, false).await.status, StatusCode::OK);
    }
    for _ in 0..2 {
        assert_eq!(append(&s.app, &mid(2), &big, false).await.status, StatusCode::OK);
    }
    assert_eq!(append(&s.app, &mid(3), b"small", false).await.status, StatusCode::OK);

    let (a, b, c) = (outer(&mid(1)), outer(&mid(2)), outer(&mid(3)));
    let r = fetch_batch(&s.app, &[(&a, 0), (&b, 0), (&c, 0)]).await;
    assert_eq!(r.status, StatusCode::OK);
    let pages = r.json::<api::FetchBatchResponse>().pages;
    // Mailbox 1 takes 3 MiB, mailbox 2 gets one of its two entries (budget spent, `more`),
    // mailbox 3 isn't answered this time.
    assert_eq!(pages.len(), 2, "pages for a prefix only");
    assert_eq!(pages[0].entries.len(), per_budget - 1);
    assert!(!pages[0].more);
    assert_eq!(pages[1].entries.len(), 1);
    assert!(pages[1].more);

    // A single oversize entry never stalls: the first mailbox always gets at least one.
    let r = fetch_batch(&s.app, &[(&b, 1), (&c, 0)]).await;
    let pages = r.json::<api::FetchBatchResponse>().pages;
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[1].entries[0].payload.0, b"small");
}

#[tokio::test]
async fn fetch_batch_rejects_bad_requests() {
    let s = server();
    let empty = call(&s.app, Method::POST, &api::fetch_batch_path(), None, Some(json!({ "mailboxes": [] }).to_string())).await;
    assert_eq!(empty.status, StatusCode::BAD_REQUEST);
    assert_eq!(empty.error(), "bad_batch");

    let too_many: Vec<Value> = (0..=api::MAX_FETCH_BATCH)
        .map(|_| json!({ "id": mid(1).to_b64(), "after": 0 }))
        .collect();
    let r = call(&s.app, Method::POST, &api::fetch_batch_path(), None, Some(json!({ "mailboxes": too_many }).to_string())).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error(), "bad_batch");

    let garbage = call(&s.app, Method::POST, &api::fetch_batch_path(), None, Some("{".into())).await;
    assert_eq!(garbage.status, StatusCode::BAD_REQUEST);

    let huge = "x".repeat(rainshadow_server::BATCH_BODY + 1);
    let r = call(&s.app, Method::POST, &api::fetch_batch_path(), None, Some(huge)).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
}

/// Network creation carries a ticket and a hash: its body is capped at `SMALL_BODY` and
/// refused before the ticket is looked at, so an anonymous upload can't hold a slot for a
/// megabyte at a time. Rotation and invite registration have the same cap.
#[tokio::test]
async fn small_bodies_are_capped_before_any_check() {
    let s = server();
    let padded = json!({ "ticket": "x".repeat(rainshadow_server::SMALL_BODY), "key_hash": b64::encode(&[1; 32]) }).to_string();
    let r = call(&s.app, Method::POST, &api::networks_path(), None, Some(padded)).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);

    let padded = json!({ "next_hash": b64::encode(&[1; 32]), "pad": "x".repeat(rainshadow_server::SMALL_BODY) }).to_string();
    let r = call_h(&s.app, Method::POST, api::KEY_PATH, Some(&NET), None, Some(TOKEN), Some(padded)).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);

    let padded = json!({ "key_hash": b64::encode(&[1; 32]), "ttl_secs": 60, "pad": "x".repeat(rainshadow_server::SMALL_BODY) }).to_string();
    let r = call_h(&s.app, Method::PUT, api::NET_INVITE_PATH, Some(&NET), Some(&mid(5)), Some(TOKEN), Some(padded)).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);

    // A normal creation still works with the same cap.
    let ticket = mint_ticket(s.state.db(), T0).unwrap();
    let body = json!({ "ticket": ticket, "key_hash": b64::encode(&[1; 32]) }).to_string();
    let r = call(&s.app, Method::POST, &api::networks_path(), None, Some(body)).await;
    assert_eq!(r.status, StatusCode::OK);
}

/// A body that never finishes, holding whichever pool slot its route uses.
fn endless_body() -> Body {
    Body::from_stream(futures_util::stream::pending::<Result<axum::body::Bytes, std::convert::Infallible>>())
}

fn one_slot_server() -> Srv {
    let clock = Arc::new(ManualClock::new(T0));
    let state = AppState::new(
        Db::open(":memory:").unwrap(),
        ServerConfig {
            ttl_secs: TTL,
            max_in_flight: 1,
            max_keyed_in_flight: 1,
            ..Default::default()
        },
        clock.clone(),
    );
    let t = kdf::key_hash(b"test-ticket");
    state.db().ticket_add(&t, T0).unwrap();
    assert!(state.db().network_create(&t, &kdf::key_hash(&KEY), NET.as_bytes(), T0).unwrap());
    Srv {
        app: router(state.clone()),
        state,
        clock,
    }
}

/// Anonymous and keyed routes draw on separate pools: a flood of slow anonymous requests
/// fills only the anonymous pool, and members' keyed requests keep being served.
#[tokio::test]
async fn anonymous_requests_cannot_take_keyed_slots() {
    let s = one_slot_server();
    // An anonymous batch whose body never arrives: holds the one anonymous slot.
    let held = Request::builder()
        .method(Method::POST)
        .uri(api::fetch_batch_path())
        .header(header::CONTENT_TYPE, "application/json")
        .body(endless_body())
        .unwrap();
    let app = s.app.clone();
    let _holder = tokio::spawn(async move { app.oneshot(held).await });
    tokio::time::sleep(Duration::from_millis(50)).await;

    let shed = call(&s.app, Method::GET, &api::info_path(), None, None).await;
    assert_eq!(shed.status, StatusCode::SERVICE_UNAVAILABLE, "anonymous pool is full");

    let keyed = call_h(&s.app, Method::GET, api::KEY_PATH, Some(&NET), None, Some(TOKEN), None).await;
    assert_eq!(keyed.status, StatusCode::OK, "keyed pool is separate");
    let r = append(&s.app, &mid(1), b"still writing", false).await;
    assert_eq!(r.status, StatusCode::OK);
}

/// The other way round, plus the pre-check: with the keyed pool full, a keyed request
/// without a well-formed bearer key is still answered 401 at once (it never reaches the
/// pool), anonymous reads go on, and a real keyed request is shed.
#[tokio::test]
async fn keyed_requests_without_a_bearer_never_reach_the_pool() {
    let s = one_slot_server();
    let held = Request::builder()
        .method(Method::POST)
        .uri(api::NET_MAILBOX_PATH)
        .header(api::NET_HEADER, NET.to_b64())
        .header(api::ID_HEADER, mid(1).to_b64())
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(endless_body())
        .unwrap();
    let app = s.app.clone();
    let _holder = tokio::spawn(async move { app.oneshot(held).await });
    tokio::time::sleep(Duration::from_millis(50)).await;

    let no_key = call_h(&s.app, Method::GET, api::KEY_PATH, Some(&NET), None, None, None).await;
    assert_eq!(no_key.status, StatusCode::UNAUTHORIZED);
    let short_key = call_h(&s.app, Method::GET, api::KEY_PATH, Some(&NET), None, Some("abc"), None).await;
    assert_eq!(short_key.status, StatusCode::UNAUTHORIZED);
    let shed = call_h(&s.app, Method::GET, api::KEY_PATH, Some(&NET), None, Some(TOKEN), None).await;
    assert_eq!(shed.status, StatusCode::SERVICE_UNAVAILABLE, "keyed pool is full");

    let read = fetch(&s.app, &mid(1), 0, None).await;
    assert!(read.entries.is_empty());
    let info = call(&s.app, Method::GET, &api::info_path(), None, None).await;
    assert_eq!(info.status, StatusCode::OK);
}

// ---------------------------------------------------------------------------------------
// IDs in headers, not paths (SPEC §6.2, issue #9)
// ---------------------------------------------------------------------------------------

/// `call` with the network and object IDs in the `X-Rainshadow-Net` / `X-Rainshadow-Id`
/// headers. Panics on a path that isn't one of the ID-free routes.
async fn call_h(
    app: &Router,
    method: Method,
    uri: &str,
    net: Option<&ServerNetId>,
    id: Option<&MailboxId>,
    token: Option<&str>,
    body: Option<String>,
) -> Resp {
    let net = net.map(|n| n.to_b64());
    let id = id.map(|i| i.to_b64());
    call_ids(app, method, uri, net.as_deref(), id.as_deref(), token, body).await
}

/// [`call_h`] with the header values as given, well-formed or not.
async fn call_ids(
    app: &Router,
    method: Method,
    uri: &str,
    net: Option<&str>,
    id: Option<&str>,
    token: Option<&str>,
    body: Option<String>,
) -> Resp {
    assert!(api::ID_FREE_PATHS.contains(&uri.split('?').next().unwrap()), "{uri}");
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(n) = net {
        b = b.header(api::NET_HEADER, n);
    }
    if let Some(i) = id {
        b = b.header(api::ID_HEADER, i);
    }
    if let Some(t) = token {
        b = b.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    let req = match body {
        Some(s) => b
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(s))
            .unwrap(),
        None => b.body(Body::empty()).unwrap(),
    };
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let body = res.into_body().collect().await.unwrap().to_bytes().to_vec();
    Resp { status, body }
}

/// Every ID-bearing operation works on its ID-free route with the IDs in headers, and the
/// server says so in `/v2/info`.
#[tokio::test]
async fn id_free_routes_take_ids_in_headers() {
    let s = server();
    let app = &s.app;
    let i: ServerInfo = call(app, Method::GET, api::INFO_PATH, None, None).await.json();
    assert!(i.features.iter().any(|f| f == api::FEATURE_IDS_IN_HEADERS));
    let n = Some(&NET);
    let id = mid(1);

    // Mailbox: append (plain and signed), read.
    let r = call_h(app, Method::POST, api::NET_MAILBOX_PATH, n, Some(&id), Some(TOKEN), Some(append_body(b"a", false))).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json::<AppendResponse>().seq, 1);
    let r = call_h(app, Method::POST, api::NET_MAILBOX_PATH, n, Some(&id), Some(TOKEN), Some(append_body(b"c", false))).await;
    assert_eq!(r.json::<AppendResponse>().seq, 2);
    let r = call_h(app, Method::GET, &format!("{}?after=1&limit=5", api::MAILBOX_PATH), None, Some(&outer(&id)), None, None).await;
    let page: FetchResponse = r.json();
    assert_eq!(page.entries.len(), 1);
    assert_eq!(page.entries[0].payload.0, b"c");
    let e = member(1);
    assert_eq!(append_signed(app, &e, b"s").await.json::<AppendResponse>().seq, 1);
    assert_eq!(fetch(app, &e.mailbox(), 0, None).await.entries[0].payload.0, b"s");

    // Slot.
    let body = json!({ "payload": b64::encode(b"slot") }).to_string();
    let r = call_h(app, Method::PUT, api::NET_SLOT_PATH, n, Some(&id), Some(TOKEN), Some(body)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = call_h(app, Method::GET, api::SLOT_PATH, None, Some(&outer(&id)), None, None).await;
    assert_eq!(r.json::<SlotBody>().payload.0, b"slot");
    let r = call_h(app, Method::GET, api::SLOT_PATH, None, Some(&outer(&mid(2))), None, None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // Key packages.
    let st = kp_store(81);
    assert_eq!(kp_deposit(app, &st, &[b"kp1", b"kp2"]).await.json::<KpCountResponse>().count, 2);
    assert_eq!(kp_count(app, &st).await, 2);
    assert_eq!(kp_claim(app, &st).await.status, StatusCode::OK);
    assert_eq!(kp_count(app, &st).await, 1);

    // Invites: register, append, revoke.
    let inv = mid(80);
    let ik = [5u8; 32];
    let body = json!({ "key_hash": b64::encode(&kdf::key_hash(&ik)), "ttl_secs": 3600 }).to_string();
    let r = call_h(app, Method::PUT, api::NET_INVITE_PATH, n, Some(&inv), Some(TOKEN), Some(body)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let ikb = key_b64(&ik);
    let r = call_h(app, Method::POST, api::INVITE_PATH, None, Some(&inv), Some(&ikb), Some(append_body(b"join", false))).await;
    assert_eq!(r.status, StatusCode::OK);
    let r = call_h(app, Method::POST, api::INVITE_PATH, None, Some(&inv), Some(&ikb), Some(append_body(b"join", true))).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "no commits");
    let r = call_h(app, Method::DELETE, api::INVITE_PATH, None, Some(&inv), Some(&ikb), None).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = call_h(app, Method::POST, api::INVITE_PATH, None, Some(&inv), Some(&ikb), Some(append_body(b"join", false))).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED, "revoked");

    // Keys: status, probe, rotate.
    let r = call_h(app, Method::GET, api::KEY_PATH, n, None, Some(TOKEN), None).await;
    assert!(r.json::<api::KeyStatus>().valid);
    let p = kdf::key_probe(&kdf::key_hash(&KEY));
    let body = json!({ "probe": b64::encode(&p) }).to_string();
    let r = call_h(app, Method::POST, api::KEY_PROBE_PATH, n, None, None, Some(body)).await;
    assert!(r.json::<api::KeyProbeResponse>().known);
    let k2 = [2u8; 32];
    let body = json!({ "next_hash": b64::encode(&kdf::key_hash(&k2)) }).to_string();
    let r = call_h(app, Method::POST, api::KEY_PATH, n, None, Some(TOKEN), Some(body)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = call_h(app, Method::GET, api::KEY_PATH, n, None, Some(TOKEN), None).await;
    assert_eq!(r.json::<api::KeyStatus>().expires_in, Some(api::KEY_GRACE_SECS));
}

/// The routes that carried IDs in the path are gone: each answers 404 and writes nothing,
/// with a valid key and well-formed IDs (SPEC §6.2).
#[tokio::test]
async fn legacy_id_paths_are_not_found() {
    let s = server();
    let app = &s.app;
    let net = NET.to_b64();
    let id = mid(1).to_b64();
    let stored = outer(&mid(1)).to_b64();
    let ab = || Some(append_body(b"x", false));
    let reg = json!({ "key_hash": b64::encode(&[1; 32]), "ttl_secs": 60 }).to_string();
    let cases: Vec<(Method, String, Option<String>)> = vec![
        (Method::GET, format!("/v2/n/{net}/key"), None),
        (Method::POST, format!("/v2/n/{net}/key"), Some(json!({ "next_hash": b64::encode(&[1; 32]) }).to_string())),
        (Method::POST, format!("/v2/n/{net}/key/probe"), Some(json!({ "probe": b64::encode(&[0; 32]) }).to_string())),
        (Method::POST, format!("/v2/n/{net}/mailbox/{id}"), ab()),
        (Method::PUT, format!("/v2/n/{net}/slot/{id}"), Some(json!({ "payload": "eA" }).to_string())),
        (Method::POST, format!("/v2/n/{net}/kp/{id}"), Some(json!({ "payloads": ["eA"] }).to_string())),
        (Method::POST, format!("/v2/n/{net}/kp/{id}/claim"), None),
        (Method::PUT, format!("/v2/n/{net}/invite/{id}"), Some(reg)),
        (Method::POST, format!("/v2/invite/{id}"), ab()),
        (Method::DELETE, format!("/v2/invite/{id}"), None),
        (Method::GET, format!("/v2/mailbox/{stored}"), None),
        (Method::GET, format!("/v2/slot/{stored}"), None),
        (Method::GET, format!("/v2/kp/{stored}/count"), None),
    ];
    for (m, uri, body) in cases {
        let r = call(app, m.clone(), &uri, Some(TOKEN), body).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{m} {uri}");
    }
    assert!(fetch(app, &mid(1), 0, None).await.entries.is_empty());
    assert_eq!(slot_get(app, &mid(1)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(kp_count(app, &kp_store(1)).await, 0);
    assert!(key_status(&s, &NET, &KEY).await.json::<api::KeyStatus>().expires_in.is_none());
}

/// An ID-free route without its header, or with a malformed one, is a 400 naming the
/// missing ID. Keyed ones still need a bearer key first (401), and the per-route body caps
/// still apply.
#[tokio::test]
async fn id_free_routes_check_headers_auth_and_body_caps() {
    let s = server();
    let app = &s.app;
    let ab = || Some(append_body(b"x", false));
    let r = call_h(app, Method::POST, api::NET_MAILBOX_PATH, None, Some(&mid(1)), Some(TOKEN), ab()).await;
    assert_eq!((r.status, r.error().as_str()), (StatusCode::BAD_REQUEST, "bad_network"));
    let r = call_h(app, Method::POST, api::NET_MAILBOX_PATH, Some(&NET), None, Some(TOKEN), ab()).await;
    assert_eq!((r.status, r.error().as_str()), (StatusCode::BAD_REQUEST, "bad_id"));
    let r = call_h(app, Method::GET, api::MAILBOX_PATH, None, None, None, None).await;
    assert_eq!((r.status, r.error().as_str()), (StatusCode::BAD_REQUEST, "bad_id"));
    let r = call_h(app, Method::POST, api::KEY_PROBE_PATH, None, None, None, Some("{}".into())).await;
    assert_eq!((r.status, r.error().as_str()), (StatusCode::BAD_REQUEST, "bad_network"));
    let bad = Request::builder()
        .method(Method::GET)
        .uri(api::SLOT_PATH)
        .header(api::ID_HEADER, "not-an-id")
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(bad).await.unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    // No key: 401 from the keyed pool's gate, whatever the headers say.
    let r = call_h(app, Method::POST, api::NET_MAILBOX_PATH, Some(&NET), Some(&mid(1)), None, ab()).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let other = ServerNetId([1; 16]);
    let r = call_h(app, Method::POST, api::NET_MAILBOX_PATH, Some(&other), Some(&mid(1)), Some(TOKEN), ab()).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED, "another network's scope");

    // Body caps: a body far over the payload cap, SMALL_BODY on invite registration and rotation.
    let huge = "a".repeat(3 * MAX_PAYLOAD);
    let r = call_h(app, Method::POST, api::NET_MAILBOX_PATH, Some(&NET), Some(&mid(1)), Some(TOKEN), Some(huge)).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    let padded = json!({ "key_hash": b64::encode(&[1; 32]), "ttl_secs": 60, "pad": "x".repeat(rainshadow_server::SMALL_BODY) }).to_string();
    let r = call_h(app, Method::PUT, api::NET_INVITE_PATH, Some(&NET), Some(&mid(5)), Some(TOKEN), Some(padded)).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    let padded = json!({ "next_hash": b64::encode(&[1; 32]), "pad": "x".repeat(rainshadow_server::SMALL_BODY) }).to_string();
    let r = call_h(app, Method::POST, api::KEY_PATH, Some(&NET), None, Some(TOKEN), Some(padded)).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
}

/// #4: only holders of the network secret claim from an owner-bound store. Someone with the
/// network key who saw the store's ID (a proxy, a squatted key) but not the claim token
/// gets nothing, and nothing is taken.
#[tokio::test]
async fn a_member_without_the_claim_token_cannot_drain_a_store() {
    let s = server();
    let st = kp_store(90);
    kp_deposit(&s.app, &st, &[b"kp1", b"kp2"]).await;
    let r = kp_claim_with(&s.app, &st, None).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(r.error(), "bad_claim_token");
    let r = kp_claim_with(&s.app, &st, Some(&Secret32([1; 32]))).await;
    assert_eq!(r.error(), "bad_claim_token");
    let r = call_h(&s.app, Method::POST, api::NET_KP_CLAIM_PATH, Some(&NET), Some(&st.id()), Some(TOKEN), None).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "a claim has a body");
    assert_eq!(kp_count(&s.app, &st).await, 2, "nothing was taken");
    assert_eq!(kp_claim(&s.app, &st).await.json::<SlotBody>().payload.0, b"kp1");
}

/// #4: only a store's owner deposits (so nobody can fill it with junk) and reads its count
/// (so nobody can watch it to tell when its owner was added to a group).
#[tokio::test]
async fn only_the_owner_deposits_and_reads_the_count() {
    let s = server();
    let st = kp_store(91);
    let other = kp_store(92);
    // Signed by another key, for this store.
    let mut forged = kp_deposit_body(&st, &[b"junk"], None);
    forged.owner.sig = B64(kpstore::sign(&other.seed, &st.store.deposit_message(&[b"junk".to_vec()], None)));
    let r = kp_deposit_req(&s.app, &st.id(), &forged).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(r.error(), "bad_signature");
    // The other key's own valid deposit, sent to this store's ID.
    let r = kp_deposit_req(&s.app, &st.id(), &kp_deposit_body(&other, &[b"junk"], None)).await;
    assert_eq!(r.error(), "bad_signature");
    // A signature over other KeyPackages than the ones sent.
    let mut swapped = kp_deposit_body(&st, &[b"kp"], None);
    swapped.payloads[0] = B64(b"junk".to_vec());
    assert_eq!(kp_deposit_req(&s.app, &st.id(), &swapped).await.error(), "bad_signature");
    assert_eq!(kp_count(&s.app, &st).await, 0);

    kp_deposit(&s.app, &st, &[b"kp"]).await;
    let r = kp_status_signed(&s.app, &st, &other.seed).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(r.error(), "bad_signature");
    // The unauthenticated count route is gone.
    let r = call(&s.app, Method::GET, "/v2/kp/count", None, None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(kp_count(&s.app, &st).await, 1);
}

/// #4: an emptied store still hands out its last-resort KeyPackage, which stays, so
/// draining a store no longer stops anyone from adding its owner to a group. Its owner
/// sees that it was handed out and can replace it.
#[tokio::test]
async fn an_empty_store_hands_out_its_last_resort() {
    let s = server();
    let st = kp_store(93);
    let r = kp_deposit_req(&s.app, &st.id(), &kp_deposit_body(&st, &[b"kp"], Some(b"lr1"))).await;
    let r: KpCountResponse = r.json();
    assert_eq!((r.count, r.last_resort, r.last_resort_used), (1, true, false));
    assert_eq!(kp_claim(&s.app, &st).await.json::<SlotBody>().payload.0, b"kp");
    for _ in 0..3 {
        assert_eq!(kp_claim(&s.app, &st).await.json::<SlotBody>().payload.0, b"lr1");
    }
    let r = kp_status(&s.app, &st).await;
    assert_eq!((r.count, r.last_resort, r.last_resort_used), (0, true, true));
    // One-time KeyPackages go first again; a new last resort replaces the old one.
    let r = kp_deposit_req(&s.app, &st.id(), &kp_deposit_body(&st, &[b"kp2"], Some(b"lr2"))).await;
    assert!(!r.json::<KpCountResponse>().last_resort_used);
    assert_eq!(kp_claim(&s.app, &st).await.json::<SlotBody>().payload.0, b"kp2");
    assert_eq!(kp_claim(&s.app, &st).await.json::<SlotBody>().payload.0, b"lr2");
    // A deposit without one keeps it.
    kp_deposit(&s.app, &st, &[b"kp3"]).await;
    assert!(kp_status(&s.app, &st).await.last_resort);
}

/// #4: a store hands out at most `KP_CLAIMS_PER_HOUR` one-time KeyPackages an hour, then
/// its last resort: someone who keeps emptying it can't make its owner mint more than that.
#[tokio::test]
async fn claims_past_the_hourly_cap_get_the_last_resort() {
    let s = server();
    // Start of an hour, so the test doesn't straddle two.
    s.clock.advance(3600 - T0 % 3600);
    let st = kp_store(94);
    let kps: Vec<Vec<u8>> = (0..MAX_KP_PER_DEPOSIT as u8).map(|i| vec![b'k', i]).collect();
    let refs: Vec<&[u8]> = kps.iter().map(|k| k.as_slice()).collect();
    kp_deposit_req(&s.app, &st.id(), &kp_deposit_body(&st, &refs, Some(b"lr"))).await;
    kp_deposit(&s.app, &st, &[b"extra"]).await;
    for k in kps.iter().take(api::KP_CLAIMS_PER_HOUR as usize) {
        assert_eq!(&kp_claim(&s.app, &st).await.json::<SlotBody>().payload.0, k);
    }
    assert_eq!(kp_claim(&s.app, &st).await.json::<SlotBody>().payload.0, b"lr");
    assert_eq!(kp_count(&s.app, &st).await, MAX_KP_PER_DEPOSIT as u64 + 1 - api::KP_CLAIMS_PER_HOUR);
    // A new hour (the test ttl is shorter than that: deposit again).
    s.clock.advance(3600);
    kp_deposit(&s.app, &st, &[b"fresh"]).await;
    assert_eq!(kp_claim(&s.app, &st).await.json::<SlotBody>().payload.0, b"fresh");
}

/// #4: stores from before owner-bound ones keep answering claims without a token until
/// their KeyPackages expire, but take no new deposits.
#[tokio::test]
async fn a_store_from_before_takes_tokenless_claims_and_no_deposits() {
    let s = server();
    let old = mid(95);
    s.state
        .db()
        .kp_deposit_legacy(kdf::scoped_id(&NET, &old).as_bytes(), &[b"old".to_vec()], T0)
        .unwrap();
    let body = json!({ "payloads": [b64::encode(b"kp")] }).to_string();
    let r = call_h(&s.app, Method::POST, api::NET_KP_PATH, Some(&NET), Some(&old), Some(TOKEN), Some(body)).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "an unsigned deposit is malformed now");
    let body = serde_json::to_string(&KpClaimRequest { token: None }).unwrap();
    let r = call_h(&s.app, Method::POST, api::NET_KP_CLAIM_PATH, Some(&NET), Some(&old), Some(TOKEN), Some(body.clone())).await;
    assert_eq!(r.json::<SlotBody>().payload.0, b"old");
    let r = call_h(&s.app, Method::POST, api::NET_KP_CLAIM_PATH, Some(&NET), Some(&old), Some(TOKEN), Some(body)).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}
