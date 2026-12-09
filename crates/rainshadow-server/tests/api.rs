//! End-to-end tests of the HTTP API against the in-process router (SPEC §6).

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use rainshadow_proto::api::{
    self, AppendResponse, CommitConflict, FetchResponse, KpCountResponse,
    MAX_COMMITS_PER_MAILBOX, MAX_ENTRIES_PER_MAILBOX, MAX_FETCH_BYTES, MAX_FETCH_LIMIT,
    MAX_KP_PER_DEPOSIT, MAX_PAYLOAD, ServerInfo, SlotBody,
};
use rainshadow_proto::b64;
use rainshadow_proto::ids::MailboxId;
use rainshadow_server::{AppState, Db, ManualClock, ServerConfig, router};
use serde_json::{Value, json};
use tower::ServiceExt;

const TOKEN: &str = "test-token";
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
            write_token: TOKEN.into(),
            ttl_secs: TTL,
            debug_log_ids: false,
        },
        clock.clone(),
    );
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

fn append_body(payload: &[u8], commit: bool) -> String {
    json!({ "payload": b64::encode(payload), "commit": commit }).to_string()
}

async fn append(app: &Router, id: &MailboxId, payload: &[u8], commit: bool) -> Resp {
    call(
        app,
        Method::POST,
        &api::mailbox_path(id),
        Some(TOKEN),
        Some(append_body(payload, commit)),
    )
    .await
}

async fn fetch(app: &Router, id: &MailboxId, after: u64, limit: Option<u32>) -> FetchResponse {
    let mut uri = format!("{}?after={after}", api::mailbox_path(id));
    if let Some(l) = limit {
        uri.push_str(&format!("&limit={l}"));
    }
    let r = call(app, Method::GET, &uri, None, None).await;
    assert_eq!(r.status, StatusCode::OK);
    r.json()
}

async fn slot_put(app: &Router, id: &MailboxId, payload: &[u8]) -> Resp {
    let body = json!({ "payload": b64::encode(payload) }).to_string();
    call(app, Method::PUT, &api::slot_path(id), Some(TOKEN), Some(body)).await
}

async fn slot_get(app: &Router, id: &MailboxId) -> Resp {
    call(app, Method::GET, &api::slot_path(id), None, None).await
}

async fn kp_deposit(app: &Router, id: &MailboxId, payloads: &[&[u8]]) -> Resp {
    let ps: Vec<String> = payloads.iter().map(|p| b64::encode(p)).collect();
    let body = json!({ "payloads": ps }).to_string();
    call(app, Method::POST, &api::kp_path(id), Some(TOKEN), Some(body)).await
}

async fn kp_claim(app: &Router, id: &MailboxId) -> Resp {
    call(app, Method::POST, &api::kp_claim_path(id), Some(TOKEN), None).await
}

async fn kp_count(app: &Router, id: &MailboxId) -> u64 {
    let r = call(app, Method::GET, &api::kp_count_path(id), None, None).await;
    assert_eq!(r.status, StatusCode::OK);
    r.json::<KpCountResponse>().count
}

#[tokio::test]
async fn info() {
    let s = server();
    let r = call(&s.app, Method::GET, &api::info_path(), None, None).await;
    assert_eq!(r.status, StatusCode::OK);
    let i: ServerInfo = r.json();
    assert_eq!(i.software, "rainshadow");
    assert_eq!(i.protocol, "v1");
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
    assert!(all.entries.iter().all(|e| !e.commit));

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
    assert_eq!(kp_claim(&s.app, &id).await.status, StatusCode::NOT_FOUND);
    assert_eq!(kp_count(&s.app, &id).await, 0);
}

/// v1 (security review H2): later commits are stored too, so a junk "commit" can't
/// squat the slot; each commit append reports the first commit's seq.
#[tokio::test]
async fn later_commits_are_kept_and_report_the_first() {
    let s = server();
    let id = mid(4);
    assert_eq!(append(&s.app, &id, b"app", false).await.status, StatusCode::OK);
    let c1 = append(&s.app, &id, b"commit-a", true).await;
    assert_eq!(c1.status, StatusCode::OK);
    let r1 = c1.json::<AppendResponse>();
    assert_eq!((r1.seq, r1.first_commit_seq), (2, Some(2)));

    let c2 = append(&s.app, &id, b"commit-b", true).await;
    assert_eq!(c2.status, StatusCode::OK);
    let r2 = c2.json::<AppendResponse>();
    assert_eq!((r2.seq, r2.first_commit_seq), (3, Some(2)));

    // Plain appends don't carry the field.
    let a = append(&s.app, &id, b"app2", false).await;
    let ra = a.json::<AppendResponse>();
    assert_eq!((ra.seq, ra.first_commit_seq), (4, None));
    assert!(!String::from_utf8_lossy(&a.body).contains("first_commit_seq"));

    let f = fetch(&s.app, &id, 0, None).await;
    let commits: Vec<(u64, Vec<u8>)> = f
        .entries
        .iter()
        .filter(|e| e.commit)
        .map(|e| (e.seq, e.payload.0.clone()))
        .collect();
    assert_eq!(commits, vec![(2, b"commit-a".to_vec()), (3, b"commit-b".to_vec())]);
}

#[tokio::test]
async fn commits_per_mailbox_are_capped() {
    let s = server();
    let id = mid(41);
    for i in 0..MAX_COMMITS_PER_MAILBOX {
        let r = append(&s.app, &id, format!("c{i}").as_bytes(), true).await;
        assert_eq!(r.status, StatusCode::OK);
    }
    let r = append(&s.app, &id, b"one too many", true).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    let cc: CommitConflict = r.json();
    assert_eq!(cc.error, "commit_conflict");
    assert_eq!(cc.commit_seq, 1);
    // App messages still go through.
    assert_eq!(append(&s.app, &id, b"app", false).await.status, StatusCode::OK);
}

#[tokio::test]
async fn entries_per_mailbox_are_capped() {
    let s = server();
    let id = mid(42);
    for _ in 0..MAX_ENTRIES_PER_MAILBOX {
        s.state.db().append(id.as_bytes(), b"x", false, T0, TTL).unwrap();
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
    let id = mid(5);
    let n = 48;
    let mut tasks = Vec::new();
    for i in 0..n {
        let app = s.app.clone();
        tasks.push(tokio::spawn(async move {
            // Interleave plain appends with the commits.
            let commit = i % 4 != 0;
            let r = append(&app, &id, format!("p{i}").as_bytes(), commit).await;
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
    // 36 commits race; exactly MAX_COMMITS_PER_MAILBOX are stored, the rest are refused.
    assert_eq!(stored.len() as u64, MAX_COMMITS_PER_MAILBOX);
    assert_eq!(capped.len() as u64, 36 - MAX_COMMITS_PER_MAILBOX);
    assert_eq!(plain, 12);
    // Everyone agrees on which commit came first.
    let first = stored.iter().map(|r| r.seq).min().unwrap();
    assert!(stored.iter().all(|r| r.first_commit_seq == Some(first)));
    assert!(capped.iter().all(|&s| s == first));

    let f = fetch(&s.app, &id, 0, None).await;
    let total = 12 + MAX_COMMITS_PER_MAILBOX;
    assert_eq!(f.entries.len() as u64, total);
    assert_eq!(f.entries.iter().filter(|e| e.commit).count() as u64, MAX_COMMITS_PER_MAILBOX);
    let seqs: Vec<u64> = f.entries.iter().map(|e| e.seq).collect();
    assert_eq!(seqs, (1..=total).collect::<Vec<_>>(), "seqs are dense and ascending");
}

#[tokio::test]
async fn writes_require_the_token() {
    let s = server();
    let id = mid(6);
    let mb = api::mailbox_path(&id);
    let slot = api::slot_path(&id);
    let kp = api::kp_path(&id);
    let claim = api::kp_claim_path(&id);
    let ab = || Some(append_body(b"x", false));
    let sb = || Some(json!({ "payload": "eA" }).to_string());
    let kb = || Some(json!({ "payloads": ["eA"] }).to_string());

    for token in [None, Some("wrong"), Some(""), Some("test-tokenX"), Some("test-toke")] {
        for (m, uri, body) in [
            (Method::POST, &mb, ab()),
            (Method::PUT, &slot, sb()),
            (Method::POST, &kp, kb()),
            (Method::POST, &claim, None),
        ] {
            let r = call(&s.app, m.clone(), uri, token, body).await;
            assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{m} {uri} {token:?}");
            assert_eq!(r.error(), "unauthorized");
        }
    }

    // Wrong scheme with the right token.
    let req = Request::builder()
        .method(Method::POST)
        .uri(&mb)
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
    assert_eq!(kp_count(&s.app, &id).await, 0);

    // Reads never need a token; writes with it succeed.
    assert_eq!(append(&s.app, &id, b"x", false).await.status, StatusCode::OK);
}

#[tokio::test]
async fn bad_requests() {
    let s = server();
    let id = mid(7);

    for bad in ["short", "!!!!", &b64::encode(&[0u8; 31]), &b64::encode(&[0u8; 33])] {
        let r = call(&s.app, Method::GET, &format!("/v1/mailbox/{bad}"), None, None).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}");
        assert_eq!(r.error(), "bad_id");
        let r = call(
            &s.app,
            Method::POST,
            &format!("/v1/mailbox/{bad}"),
            Some(TOKEN),
            Some(append_body(b"x", false)),
        )
        .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST);
        let r = call(&s.app, Method::GET, &format!("/v1/slot/{bad}"), None, None).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST);
        let r = call(&s.app, Method::GET, &format!("/v1/kp/{bad}/count"), None, None).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST);
    }

    let mb = api::mailbox_path(&id);
    for body in ["not json", "{}", r#"{"payload":"***"}"#, r#"{"payload":5}"#] {
        let r = call(&s.app, Method::POST, &mb, Some(TOKEN), Some(body.into())).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(r.error(), "bad_body");
    }
    let r = call(&s.app, Method::POST, &mb, Some(TOKEN), Some(append_body(b"", false))).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error(), "empty_payload");

    let r = call(&s.app, Method::GET, &format!("{mb}?after=-1"), None, None).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error(), "bad_query");

    // KP deposit: empty list and too many.
    let r = kp_deposit(&s.app, &id, &[]).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let many: Vec<&[u8]> = vec![b"k"; MAX_KP_PER_DEPOSIT + 1];
    let r = kp_deposit(&s.app, &id, &many).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error(), "bad_kp_count");
    let max: Vec<&[u8]> = vec![b"k"; MAX_KP_PER_DEPOSIT];
    assert_eq!(kp_deposit(&s.app, &id, &max).await.status, StatusCode::OK);

    let r = call(&s.app, Method::GET, "/v1/nope", None, None).await;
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
    let r = kp_deposit(&s.app, &id, &[b"ok", &over]).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(kp_count(&s.app, &id).await, 0, "rejected deposit stores nothing");

    // A body far over the limit is refused before parsing.
    let huge = "a".repeat(3 * MAX_PAYLOAD);
    let r = call(&s.app, Method::POST, &api::mailbox_path(&id), Some(TOKEN), Some(huge)).await;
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
    let id = mid(11);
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
    let id = mid(12);
    let kps: Vec<Vec<u8>> = (0..10u8).map(|i| vec![b'k', i]).collect();
    let refs: Vec<&[u8]> = kps.iter().map(|k| k.as_slice()).collect();
    kp_deposit(&s.app, &id, &refs).await;
    let mut tasks = Vec::new();
    for _ in 0..20 {
        let app = s.app.clone();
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
    let id = mid(13);
    append(&s.app, &id, b"entry", false).await;
    assert_eq!(slot_get(&s.app, &id).await.status, StatusCode::NOT_FOUND);
    assert_eq!(kp_count(&s.app, &id).await, 0);
    slot_put(&s.app, &id, b"slot").await;
    kp_deposit(&s.app, &id, &[b"kp"]).await;
    let f = fetch(&s.app, &id, 0, None).await;
    assert_eq!(f.entries.len(), 1);
    assert_eq!(f.entries[0].payload.0, b"entry");
    assert_eq!(slot_get(&s.app, &id).await.json::<SlotBody>().payload.0, b"slot");
    assert_eq!(kp_claim(&s.app, &id).await.json::<SlotBody>().payload.0, b"kp");
}

#[tokio::test]
async fn ttl_expiry_entries_slots_kps() {
    let s = server();
    let (mb, sl, kp) = (mid(20), mid(21), mid(22));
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
    let id = mid(31);
    append(&s.app, &id, b"c", true).await;
    s.clock.advance(TTL);
    // The expired commit is invisible: the next one is reported as the first.
    let r = append(&s.app, &id, b"c2", true).await;
    assert_eq!(r.status, StatusCode::OK);
    let r = r.json::<AppendResponse>();
    assert_eq!((r.seq, r.first_commit_seq), (2, Some(2)));
}

#[tokio::test]
async fn state_persists_across_restart() {
    let path = std::env::temp_dir().join(format!(
        "rainshadow-server-test-{}-{}.db",
        std::process::id(),
        rand_suffix()
    ));
    let p = path.to_str().unwrap().to_string();
    let id = mid(40);
    {
        let s = server_with_db(Db::open(&p).unwrap());
        append(&s.app, &id, b"a", true).await;
        append(&s.app, &id, b"b", false).await;
        slot_put(&s.app, &id, b"slot").await;
        kp_deposit(&s.app, &id, &[b"kp"]).await;
        s.state.db().meta_set(rainshadow_server::META_WRITE_TOKEN, "persisted").unwrap();
    }
    {
        let db = Db::open(&p).unwrap();
        assert_eq!(
            db.meta_get(rainshadow_server::META_WRITE_TOKEN).unwrap().as_deref(),
            Some("persisted")
        );
        let s = server_with_db(db);
        assert_eq!(fetch(&s.app, &id, 0, None).await.entries.len(), 2);
        let c = append(&s.app, &id, b"c", true).await.json::<AppendResponse>();
        assert_eq!((c.seq, c.first_commit_seq), (3, Some(1)));
        assert_eq!(append(&s.app, &id, b"d", false).await.json::<AppendResponse>().seq, 4);
        assert_eq!(slot_get(&s.app, &id).await.json::<SlotBody>().payload.0, b"slot");
        assert_eq!(kp_count(&s.app, &id).await, 1);
    }
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{p}{suffix}"));
    }
}

#[tokio::test]
async fn storage_holds_only_what_clients_sent() {
    // The server adds nothing of its own to stored blobs.
    let s = server();
    append(&s.app, &mid(50), b"sealed-1", false).await;
    slot_put(&s.app, &mid(51), b"sealed-2").await;
    kp_deposit(&s.app, &mid(52), &[b"sealed-3"]).await;
    let mut blobs = s.state.db().all_blobs().unwrap();
    blobs.sort();
    assert_eq!(
        blobs,
        vec![b"sealed-1".to_vec(), b"sealed-2".to_vec(), b"sealed-3".to_vec()]
    );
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
        "POST {} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        api::mailbox_path(&mid(60)),
        body.len()
    );
    let mut sock = tokio::net::TcpStream::connect(addr).await.unwrap();
    sock.write_all(req.as_bytes()).await.unwrap();
    let mut out = String::new();
    sock.read_to_string(&mut out).await.unwrap();
    assert!(out.starts_with("HTTP/1.1 200"), "{out}");
    assert!(out.ends_with(r#"{"seq":1}"#), "{out}");
}

fn rand_suffix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos() as u64
}
