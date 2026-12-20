use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use rainshadow_proto::b64::B64;
use rainshadow_proto::wake::{
    ApnsEnv, CapInner, KeyPair, PushAddress, RelayInfo, RetractRequest, WakeRequest, seal_cap,
    seal_cap_v1,
};
use tower::ServiceExt;

use super::*;

/// Records pushes; answers `BadToken` for tokens starting with 0xbb.
#[derive(Default)]
struct Recorder(Mutex<Vec<(Instant, Push)>>);

#[async_trait::async_trait]
impl Pusher for Recorder {
    async fn push(&self, push: Push) -> PushOutcome {
        let bad = push.token().first() == Some(&0xbb);
        self.0.lock().unwrap().push((Instant::now(), push));
        if bad { PushOutcome::BadToken } else { PushOutcome::Sent }
    }
}

impl Recorder {
    fn count(&self) -> usize {
        self.0.lock().unwrap().len()
    }
    fn take(&self) -> Vec<(Instant, Push)> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

struct Fixture {
    relay: Relay,
    rec: Arc<Recorder>,
    key: KeyPair,
}

fn fixture(limits: Limits) -> Fixture {
    let key = KeyPair::generate();
    let rec = Arc::new(Recorder::default());
    let relay = Relay::new(
        RelayKeys::new(vec![(4, KeyPair::from_seed(*key.seed()))]),
        rec.clone(),
        limits,
    );
    Fixture { relay, rec, key }
}

fn no_jitter() -> Limits {
    Limits {
        batch_window: Duration::ZERO,
        ..Limits::default()
    }
}

fn cap(f: &Fixture, token: u8) -> (Vec<u8>, CapInner) {
    let inner = CapInner::new(PushAddress::apns(vec![token; 32], ApnsEnv::Sandbox), now_ms() + 60_000);
    (seal_cap(4, &f.key.public_key(), &inner).unwrap(), inner)
}

/// A POST from `source` (the connection's peer, as the server would attach it).
async fn post_from<T: serde::Serialize>(f: &Fixture, path: &str, source: IpAddr, req: &T) -> StatusCode {
    let mut r = Request::post(path)
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(req).unwrap()))
        .unwrap();
    r.extensions_mut()
        .insert(ConnectInfo(SocketAddr::new(source, 40_000)));
    router(f.relay.clone()).oneshot(r).await.unwrap().status()
}

async fn post_wake(f: &Fixture, req: &WakeRequest) -> StatusCode {
    post_wake_from(f, IpAddr::from([10, 0, 0, 1]), req).await
}

/// A wake from `source`. An empty token is filled in with the valid one for the request's
/// slot (when the cap opens), as an honest sender's client would; tests of forged tokens
/// pass one that isn't empty.
async fn post_wake_from(f: &Fixture, source: IpAddr, req: &WakeRequest) -> StatusCode {
    let mut req = req.clone();
    if req.token.0.is_empty()
        && let Some(inner) = f.relay.open(&req.cap.0)
    {
        req.token = B64(inner.sender_token(req.sender).to_vec());
    }
    post_from(f, "/v1/wake", source, &req).await
}

/// A wake straight into the relay from sender slot 0, with its valid token.
fn wake0(f: &Fixture, inner: CapInner) {
    let t = inner.sender_token(0);
    f.relay.wake(inner, 0, &t, None);
}

/// A wake from sender slot 0 (token filled in by [`post_wake_from`]).
fn wake_req(cap: &[u8]) -> WakeRequest {
    WakeRequest {
        cap: B64(cap.to_vec()),
        sender: 0,
        token: B64(vec![]),
        preview: None,
    }
}

/// Let spawned pushes run on the paused clock.
async fn advance(d: Duration) {
    tokio::time::sleep(d).await;
    tokio::task::yield_now().await;
}

#[tokio::test(start_paused = true)]
async fn wake_pushes_once_and_passes_the_preview_through() {
    let f = fixture(no_jitter());
    let (c, _) = cap(&f, 1);
    let st = post_wake(
        &f,
        &WakeRequest {
            cap: B64(c),
            sender: 0,
            token: B64(vec![]),
            preview: Some(B64(vec![9; 100])),
        },
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    advance(Duration::from_millis(10)).await;
    let pushes = f.rec.take();
    assert_eq!(pushes.len(), 1);
    assert_eq!(pushes[0].1.token(), &[1; 32]);
    assert_eq!(pushes[0].1.env(), Some(ApnsEnv::Sandbox));
    assert_eq!(pushes[0].1.preview, Some(vec![9; 100]));
    assert!(!pushes[0].1.collapse, "a preview push shows on its own");
    assert!(!pushes[0].1.paused);
    assert_eq!(pushes[0].1.folded, 1);
}

#[tokio::test(start_paused = true)]
async fn bad_caps_get_202_and_no_push() {
    let f = fixture(no_jitter());
    let other = KeyPair::generate();
    let inner = CapInner::new(PushAddress::apns(vec![1; 32], ApnsEnv::Sandbox), now_ms() + 60_000);
    let wrong_key = seal_cap(4, &other.public_key(), &inner).unwrap();
    let unknown_id = seal_cap(9, &f.key.public_key(), &inner).unwrap();
    let expired = seal_cap(
        4,
        &f.key.public_key(),
        &CapInner::new(PushAddress::apns(vec![1; 32], ApnsEnv::Sandbox), now_ms() - 1),
    )
    .unwrap();
    for c in [wrong_key, unknown_id, expired, vec![4], vec![]] {
        let st = post_wake(
            &f,
            &WakeRequest {
                cap: B64(c),
                sender: 0,
                token: B64(vec![]),
                preview: None,
            },
        )
        .await;
        assert_eq!(st, StatusCode::ACCEPTED);
    }
    advance(Duration::from_secs(1)).await;
    assert_eq!(f.rec.count(), 0);
    assert_eq!(f.relay.tracked(), 0);
}

#[tokio::test(start_paused = true)]
async fn malformed_and_oversize_requests_are_refused() {
    let f = fixture(no_jitter());
    let r = router(f.relay.clone())
        .oneshot(Request::post("/v1/wake").body(Body::from("nope")).unwrap())
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    let st = post_wake(
        &f,
        &WakeRequest {
            cap: B64(vec![0; 10]),
            sender: 0,
            token: B64(vec![]),
            preview: Some(B64(vec![0; MAX_PREVIEW_LEN + 1])),
        },
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
}

#[tokio::test(start_paused = true)]
async fn a_burst_folds_into_one_push_per_device() {
    let f = fixture(Limits::default());
    let (a1, _) = cap(&f, 1); // device 1, group A
    let (b1, _) = cap(&f, 1); // device 1, group B
    let (a2, _) = cap(&f, 2); // device 2, group A
    for c in [&a1, &b1, &a2, &a1, &a1] {
        post_wake(
            &f,
            &WakeRequest {
                cap: B64(c.clone()),
                sender: 0,
                token: B64(vec![]),
                preview: None,
            },
        )
        .await;
    }
    advance(Duration::from_secs(3)).await; // past the batch window
    let mut toks: Vec<Vec<u8>> = f.rec.take().into_iter().map(|(_, p)| p.token().to_vec()).collect();
    toks.sort();
    assert_eq!(toks, vec![vec![1; 32], vec![2; 32]]);
}

#[tokio::test(start_paused = true)]
async fn windows_space_out_pushes() {
    let f = fixture(no_jitter());
    let (a, _) = cap(&f, 1);
    let (b, _) = cap(&f, 1);
    let t0 = Instant::now();
    let w = |c: &Vec<u8>, sender: u16| WakeRequest {
        cap: B64(c.clone()),
        sender,
        token: B64(vec![]),
        preview: None,
    };
    post_wake(&f, &w(&a, 0)).await;
    advance(Duration::from_millis(1)).await;
    assert_eq!(f.rec.count(), 1);

    // Same group again, another sender: waits for the 30 s cap window.
    post_wake(&f, &w(&a, 1)).await;
    advance(Duration::from_secs(29)).await;
    assert_eq!(f.rec.count(), 1);
    advance(Duration::from_secs(2)).await;
    let p = f.rec.take();
    assert_eq!(p.len(), 2);
    assert!(p[1].0 - t0 >= Duration::from_secs(30));

    // Another group on the same device: only the 10 s device window applies.
    let t1 = p[1].0;
    post_wake(&f, &w(&b, 0)).await;
    advance(Duration::from_secs(11)).await;
    let p = f.rec.take();
    assert_eq!(p.len(), 1);
    let gap = p[0].0 - t1;
    assert!(gap >= Duration::from_secs(10) && gap < Duration::from_secs(11));
}

/// Wakes with previews are pushes of their own, in the order they arrived; content-free
/// wakes fold into one collapsing push that counts them.
#[tokio::test(start_paused = true)]
async fn previews_push_one_by_one_in_order_and_the_rest_fold() {
    let f = fixture(Limits::default());
    let (a, _) = cap(&f, 1);
    let (b, _) = cap(&f, 1);
    for (c, sender, p) in [
        (&a, 0, Some(vec![1])),
        (&a, 1, None),
        (&a, 0, Some(vec![2])),
        (&b, 0, None),
        (&a, 2, Some(vec![3])),
        (&a, 1, None),
    ] {
        post_wake(
            &f,
            &WakeRequest {
                cap: B64(c.clone()),
                sender,
                token: B64(vec![]),
                preview: p.map(B64),
            },
        )
        .await;
        // Let the relay take the wake, but don't move the clock: a batch opens a random
        // 0..3 s later, and advancing between wakes could let one leave (and start a
        // 10 s token window) before the next content-free wake arrived.
        tokio::task::yield_now().await;
    }
    advance(Duration::from_secs(6)).await;
    let p = f.rec.take();
    let previews: Vec<Vec<u8>> = p.iter().filter_map(|(_, p)| p.preview.clone()).collect();
    assert_eq!(previews, vec![vec![1], vec![2], vec![3]], "{p:?}");
    assert!(p.iter().filter(|(_, p)| p.preview.is_some()).all(|(_, p)| !p.collapse && p.folded == 1));
    let folded: Vec<&Push> = p.iter().map(|(_, p)| p).filter(|p| p.preview.is_none()).collect();
    assert_eq!(folded.len(), 1, "one folded push for the three content-free wakes: {p:?}");
    assert!(folded[0].collapse);
    assert_eq!(folded[0].folded, 3);
    assert!(!folded[0].paused);
    assert_eq!(f.relay.stats().pending, 0);
}

/// A device's preview pushes have a bucket of their own across all caps and senders: when
/// it runs dry, the push that emptied it says so, and nothing more comes for the pause.
#[tokio::test(start_paused = true)]
async fn device_bucket_pauses_preview_pushes_with_one_notice() {
    let f = fixture(Limits {
        sender_burst: 0,
        device_burst: 3,
        device_pause: Duration::from_secs(60),
        ..no_jitter()
    });
    let (a, _) = cap(&f, 1);
    let (b, _) = cap(&f, 1);
    let w = |c: &Vec<u8>, n: u8| WakeRequest {
        cap: B64(c.clone()),
        sender: 0,
        token: B64(vec![]),
        preview: Some(B64(vec![n])),
    };
    for (c, n) in [(&a, 1), (&b, 2), (&a, 3), (&b, 4), (&a, 5), (&a, 6)] {
        post_wake(&f, &w(c, n)).await;
        advance(Duration::from_millis(1)).await;
    }
    let p = f.rec.take();
    let got: Vec<(Option<Vec<u8>>, bool)> = p.iter().map(|(_, p)| (p.preview.clone(), p.paused)).collect();
    assert_eq!(
        got,
        vec![
            (Some(vec![1]), false),
            (Some(vec![2]), false),
            (Some(vec![3]), false),
            (Some(vec![4]), true),
        ],
        "three go, the fourth is the notice, the rest are dropped"
    );
    // Content-free wakes still fold through (they cost no preview push).
    post_wake(
        &f,
        &WakeRequest {
            cap: B64(a.clone()),
            sender: 0,
            token: B64(vec![]),
            preview: None,
        },
    )
    .await;
    advance(Duration::from_millis(1)).await;
    assert_eq!(f.rec.take().len(), 1);
    // After the pause the bucket is full again.
    advance(Duration::from_secs(60)).await;
    post_wake(&f, &w(&a, 7)).await;
    advance(Duration::from_millis(1)).await;
    let p = f.rec.take();
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].1.preview, Some(vec![7]));
    assert!(!p[0].1.paused);
}

/// Past `max_pending` preview pushes waiting to leave, a preview wake folds like a
/// content-free one (and keeps its preview), so minted caps can't pile previews up.
#[tokio::test(start_paused = true)]
async fn pending_ceiling_folds_previews() {
    let f = fixture(Limits {
        max_pending: 2,
        ..Limits::default()
    });
    for d in 1..=4u8 {
        let (c, _) = cap(&f, d);
        post_wake(
            &f,
            &WakeRequest {
                cap: B64(c),
                sender: 0,
                token: B64(vec![]),
                preview: Some(B64(vec![d])),
            },
        )
        .await;
    }
    assert_eq!(f.relay.stats().pending, 2);
    advance(Duration::from_secs(6)).await;
    let p = f.rec.take();
    assert_eq!(p.len(), 4);
    assert_eq!(p.iter().filter(|(_, p)| !p.collapse).count(), 2, "{p:?}");
    assert!(p.iter().all(|(_, p)| p.preview.is_some()), "folded ones keep the latest preview");
    assert_eq!(f.relay.stats().pending, 0);
}

#[tokio::test(start_paused = true)]
async fn sweep_forgets_idle_devices() {
    let f = fixture(no_jitter());
    let (a, inner) = cap(&f, 1);
    wake0(&f, inner);
    advance(Duration::from_millis(1)).await;
    assert_eq!(f.relay.tracked(), 1);
    advance(Duration::from_secs(6 * 60)).await;
    f.relay.sweep();
    assert_eq!(f.relay.tracked(), 0);
    // And the cap window is gone with it: the next wake goes straight out.
    post_wake(
        &f,
        &WakeRequest {
            cap: B64(a),
            sender: 0,
            token: B64(vec![]),
            preview: None,
        },
    )
    .await;
    advance(Duration::from_millis(1)).await;
    assert_eq!(f.rec.count(), 2);
}

#[tokio::test(start_paused = true)]
async fn table_limit_drops_new_devices() {
    let f = fixture(Limits {
        max_tokens: 1,
        ..no_jitter()
    });
    let (_, i1) = cap(&f, 1);
    let (_, i2) = cap(&f, 2);
    wake0(&f, i1);
    wake0(&f, i2);
    advance(Duration::from_millis(1)).await;
    assert_eq!(f.rec.count(), 1);
}

#[tokio::test]
async fn info_lists_public_keys() {
    let f = fixture(no_jitter());
    let r = router(f.relay.clone())
        .oneshot(Request::get("/v1/info").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let body = r.into_body().collect().await.unwrap().to_bytes();
    let info: RelayInfo = serde_json::from_slice(&body).unwrap();
    assert_eq!(info.software, "rainshadow-push");
    assert_eq!(info.keys.len(), 1);
    assert_eq!(info.keys[0].key_id, 4);
    assert_eq!(info.keys[0].public_key.0, f.key.public_key());
}

/// Anyone with the relay's public key can mint a cap, so the relay bounds what one can claim:
/// an expiry past the protocol's lifetime (plus a day of skew) is refused outright.
#[test]
fn caps_claiming_a_far_future_expiry_are_refused() {
    let f = fixture(no_jitter());
    let mk = |expires_ms: u64| {
        let inner = CapInner::new(PushAddress::apns(vec![1; 32], ApnsEnv::Sandbox), expires_ms);
        seal_cap(4, &f.key.public_key(), &inner).unwrap()
    };
    let now = now_ms();
    let life = rainshadow_proto::wake::CAP_LIFETIME_MS;
    assert!(f.relay.open(&mk(now + 60_000)).is_some());
    assert!(f.relay.open(&mk(now + life + 3_600_000)).is_some(), "skew allowed");
    assert!(f.relay.open(&mk(now + life + 2 * 24 * 3_600_000)).is_none());
    assert!(f.relay.open(&mk(u64::MAX)).is_none());
    assert!(f.relay.open(&mk(now - 1)).is_none(), "expired");
}

/// Self-minted caps with fresh IDs for one device must not grow that device's state without
/// bound while its push is scheduled.
#[tokio::test(start_paused = true)]
async fn caps_folded_into_one_push_are_bounded() {
    let f = fixture(no_jitter());
    for i in 0..200u32 {
        let mut inner = CapInner::new(PushAddress::apns(vec![9; 32], ApnsEnv::Sandbox), now_ms() + 60_000);
        inner.cap_id = i.to_be_bytes().repeat(4).try_into().unwrap();
        wake0(&f, inner);
    }
    let tokens = f.relay.0.tokens.lock().unwrap();
    let st = tokens.get(&vec![9u8; 32]).unwrap();
    assert!(st.caps.len() <= MAX_CAPS_PER_PUSH, "{}", st.caps.len());
}

/// The default rate table fits the relay's container (128 MiB in docker/push.compose.yaml)
/// with room to spare, even when every entry holds the largest state it can.
#[test]
fn the_default_rate_table_fits_in_memory() {
    let worst = Limits::default().max_tokens * crate::MAX_TOKEN_STATE_BYTES;
    assert!(worst <= 64 * 1024 * 1024, "{worst} bytes");
    let pending = Limits::default().max_pending * crate::MAX_PENDING_BYTES;
    assert!(pending <= 16 * 1024 * 1024, "{pending} bytes");
}

/// The publisher retracts a cap (`POST /v1/retract` with the cap and the token it seals):
/// the relay stops honouring it until its expiry. Any other token proves nothing, and the
/// device's other caps still wake it.
#[tokio::test(start_paused = true)]
async fn retracted_cap_no_longer_wakes() {
    let f = fixture(no_jitter());
    let (a, inner_a) = cap(&f, 1); // device 1, group A
    let (b, _) = cap(&f, 1); // device 1, group B
    post_wake(&f, &wake_req(&a)).await;
    advance(Duration::from_millis(1)).await;
    assert_eq!(f.rec.take().len(), 1);
    advance(Duration::from_secs(60)).await;

    // A member who holds the cap but not the token can't retract it.
    let st = post_from(
        &f,
        "/v1/retract",
        IpAddr::from([10, 0, 0, 2]),
        &RetractRequest {
            cap: B64(a.clone()),
            token: B64(vec![2; 32]),
        },
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED, "202 whatever happened");
    assert_eq!(f.relay.stats().retracted, 0);
    post_wake(&f, &wake_req(&a)).await;
    advance(Duration::from_millis(1)).await;
    assert_eq!(f.rec.take().len(), 1, "still live");
    advance(Duration::from_secs(60)).await;

    // The publisher can.
    let st = post_from(
        &f,
        "/v1/retract",
        IpAddr::from([10, 0, 0, 3]),
        &RetractRequest {
            cap: B64(a.clone()),
            token: B64(inner_a.address.key().to_vec()),
        },
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    assert_eq!(f.relay.stats().retracted, 1);
    post_wake(&f, &wake_req(&a)).await;
    advance(Duration::from_secs(1)).await;
    assert_eq!(f.rec.count(), 0, "retracted: no push");
    post_wake(&f, &wake_req(&b)).await;
    advance(Duration::from_millis(1)).await;
    assert_eq!(f.rec.take().len(), 1, "the device's other cap still wakes it");
}

/// The deny list is bounded: minted caps can be retracted too (the minter knows the token),
/// so when it is full the retraction expiring soonest goes.
#[test]
fn retractions_are_bounded() {
    let f = fixture(Limits {
        max_retracted: 3,
        ..no_jitter()
    });
    let now = now_ms();
    let mk = |i: u8, exp: u64| {
        let mut inner = CapInner::new(PushAddress::apns(vec![i; 32], ApnsEnv::Sandbox), exp);
        inner.cap_id = [i; 16];
        inner
    };
    for (i, exp) in [(1, now + 50_000), (2, now + 10_000), (3, now + 30_000)] {
        let inner = mk(i, exp);
        assert!(f.relay.retract(&inner, inner.address.key()));
    }
    let late = mk(4, now + 40_000);
    assert!(f.relay.retract(&late, late.address.key()));
    assert_eq!(f.relay.stats().retracted, 3);
    assert!(!f.relay.is_retracted(&[2; 16]), "the soonest to expire went");
    assert!(f.relay.is_retracted(&[1; 16]));
    assert!(f.relay.is_retracted(&[4; 16]));
    let wrong = mk(5, now + 1000);
    assert!(!f.relay.retract(&wrong, &[9; 32]), "token mismatch records nothing");
    let expired = mk(6, now - 1);
    assert!(!f.relay.retract(&expired, expired.address.key()), "nothing to deny");
    assert_eq!(f.relay.stats().retracted, 3);
}

/// Each client IP has a token bucket for POSTs: past its burst it gets 429 until the bucket
/// refills, while other sources are untouched.
#[tokio::test(start_paused = true)]
async fn source_bucket_limits_posts_per_ip() {
    let f = fixture(Limits {
        source_rate: 1.0,
        source_burst: 3,
        ..no_jitter()
    });
    let (c, _) = cap(&f, 1);
    let a = IpAddr::from([10, 0, 0, 1]);
    let b = IpAddr::from([10, 0, 0, 2]);
    for _ in 0..3 {
        assert_eq!(post_wake_from(&f, a, &wake_req(&c)).await, StatusCode::ACCEPTED);
    }
    assert_eq!(
        post_wake_from(&f, a, &wake_req(&c)).await,
        StatusCode::TOO_MANY_REQUESTS
    );
    // Retractions draw on the same bucket.
    let r = RetractRequest {
        cap: B64(c.clone()),
        token: B64(vec![0; 32]),
    };
    assert_eq!(post_from(&f, "/v1/retract", a, &r).await, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(post_wake_from(&f, b, &wake_req(&c)).await, StatusCode::ACCEPTED);
    advance(Duration::from_millis(1100)).await;
    assert_eq!(post_wake_from(&f, a, &wake_req(&c)).await, StatusCode::ACCEPTED, "refilled one");
    assert_eq!(
        post_wake_from(&f, a, &wake_req(&c)).await,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(f.relay.stats().sources, 2);
    // Idle buckets refill and are swept.
    advance(Duration::from_secs(10)).await;
    f.relay.sweep();
    assert_eq!(f.relay.stats().sources, 0);
}

/// `X-Forwarded-For` names the source only when the relay is told to trust its proxy;
/// otherwise anyone could pick a fresh bucket per request.
#[tokio::test(start_paused = true)]
async fn forwarded_for_counts_only_when_trusted() {
    let limits = Limits {
        source_rate: 1.0,
        source_burst: 1,
        ..no_jitter()
    };
    let post = |f: &Fixture, xff: &str| {
        let mut r = Request::post("/v1/wake")
            .header("content-type", "application/json")
            .header("x-forwarded-for", xff)
            .body(Body::from(serde_json::to_vec(&wake_req(&[])).unwrap()))
            .unwrap();
        r.extensions_mut()
            .insert(ConnectInfo(SocketAddr::new(IpAddr::from([10, 0, 0, 1]), 1)));
        router(f.relay.clone()).oneshot(r)
    };
    let f = fixture(limits.clone());
    assert_eq!(post(&f, "1.1.1.1").await.unwrap().status(), StatusCode::ACCEPTED);
    assert_eq!(
        post(&f, "2.2.2.2").await.unwrap().status(),
        StatusCode::TOO_MANY_REQUESTS,
        "untrusted header: same peer, same bucket"
    );
    let f = fixture(Limits {
        trust_proxy: true,
        ..limits
    });
    assert_eq!(post(&f, "1.1.1.1").await.unwrap().status(), StatusCode::ACCEPTED);
    assert_eq!(post(&f, "9.9.9.9, 2.2.2.2").await.unwrap().status(), StatusCode::ACCEPTED);
    assert_eq!(
        post(&f, "3.3.3.3, 2.2.2.2").await.unwrap().status(),
        StatusCode::TOO_MANY_REQUESTS,
        "the last entry (set by our proxy) is the source"
    );
}

/// A `BadDeviceToken` answer pauses that token; wakes for it are dropped without a push.
#[tokio::test(start_paused = true)]
async fn bad_device_tokens_are_paused() {
    let f = fixture(Limits {
        bad_token_pause: Duration::from_secs(600),
        bad_token_burst: 0,
        ..no_jitter()
    });
    let (bad, _) = cap(&f, 0xbb);
    post_wake(&f, &wake_req(&bad)).await;
    advance(Duration::from_millis(1)).await;
    assert_eq!(f.rec.take().len(), 1, "Apple had to be asked once");
    let s = f.relay.stats();
    assert_eq!((s.bad_tokens, s.bad_token_answers), (1, 1));
    for _ in 0..5 {
        advance(Duration::from_secs(60)).await;
        post_wake(&f, &wake_req(&bad)).await;
    }
    advance(Duration::from_secs(1)).await;
    assert_eq!(f.rec.count(), 0, "paused: nothing sent");
    assert_eq!(f.relay.stats().bad_token_answers, 1);
    // A second cap for the same token is paused with it; another device isn't.
    let (bad2, _) = cap(&f, 0xbb);
    let (good, _) = cap(&f, 1);
    post_wake(&f, &wake_req(&bad2)).await;
    post_wake(&f, &wake_req(&good)).await;
    advance(Duration::from_millis(1)).await;
    let p = f.rec.take();
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].1.token(), &[1; 32]);
    // The pause ends.
    advance(Duration::from_secs(600)).await;
    f.relay.sweep();
    assert_eq!(f.relay.stats().bad_tokens, 0);
    post_wake(&f, &wake_req(&bad)).await;
    advance(Duration::from_millis(1)).await;
    assert_eq!(f.rec.take().len(), 1);
}

/// Bad tokens in bulk mean someone is spending our pushes on minted caps: every push is
/// held back for a while.
#[tokio::test(start_paused = true)]
async fn a_burst_of_bad_tokens_slows_all_pushing() {
    let f = fixture(Limits {
        bad_token_burst: 3,
        bad_token_window: Duration::from_secs(60),
        bad_token_slowdown: Duration::from_secs(30),
        ..no_jitter()
    });
    // Three distinct bad tokens (0xbb first byte, different tails) within the window.
    for i in 0..3u8 {
        let mut inner = CapInner::new(PushAddress::apns(vec![0xbb, i, 0, 0], ApnsEnv::Sandbox), now_ms() + 60_000);
        inner.cap_id = [i; 16];
        wake0(&f, inner);
        advance(Duration::from_millis(1)).await;
    }
    assert_eq!(f.rec.take().len(), 3);
    assert!(f.relay.stats().slowed);
    let t0 = Instant::now();
    let (good, _) = cap(&f, 1);
    post_wake(&f, &wake_req(&good)).await;
    advance(Duration::from_secs(29)).await;
    assert_eq!(f.rec.count(), 0, "held");
    advance(Duration::from_secs(2)).await;
    let p = f.rec.take();
    assert_eq!(p.len(), 1);
    assert!(p[0].0 - t0 >= Duration::from_secs(29), "{:?}", p[0].0 - t0);
    assert!(!f.relay.stats().slowed);
}

/// A relay at its in-flight cap refuses the next request at once (503) instead of queueing
/// it until the deadline (SPEC §14, "Server load shedding").
#[tokio::test]
async fn requests_past_the_in_flight_cap_are_shed_not_queued() {
    use axum::Router;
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
    let app = with_limits(slow, Duration::from_secs(60), 1);
    let get = || Request::get("/slow").body(Body::empty()).unwrap();
    let first = tokio::spawn(app.clone().oneshot(get()));
    started.notified().await;
    let shed = tokio::time::timeout(Duration::from_secs(5), app.clone().oneshot(get()))
        .await
        .expect("a shed request answers at once")
        .unwrap();
    assert_eq!(shed.status(), StatusCode::SERVICE_UNAVAILABLE);
    release.notify_one();
    assert_eq!(first.await.unwrap().unwrap().status(), StatusCode::OK);
    release.notify_one();
    assert_eq!(app.oneshot(get()).await.unwrap().status(), StatusCode::OK);
}

/// One member spamming a cap (SPEC §8.9, #17): its slot gets one wake per sender window and
/// its extra wakes are dropped, not folded, so another member's wake still goes out on the
/// cap's own schedule with that member's preview, and the spammer gets fewer pushes than
/// the cap window alone would allow.
#[tokio::test(start_paused = true)]
async fn one_sender_cannot_spend_the_whole_cap() {
    let f = fixture(no_jitter());
    let burst = Limits::default().sender_burst as usize;
    let (a, _) = cap(&f, 1);
    let w = |sender: u16, preview: u8| WakeRequest {
        cap: B64(a.clone()),
        sender,
        token: B64(vec![]),
        preview: Some(B64(vec![preview])),
    };
    // A burst from one member goes through whole, each message its own push, in order.
    for i in 0..burst as u8 {
        post_wake(&f, &w(0, i)).await;
        advance(Duration::from_millis(1)).await;
    }
    let p = f.rec.take();
    assert_eq!(p.len(), burst);
    assert!(p.iter().all(|(_, p)| !p.paused && !p.collapse));
    assert_eq!(p.last().unwrap().1.preview, Some(vec![burst as u8 - 1]));

    // The next one is the notice; after it the spammer is paused and an honest member's
    // wake still goes through, untouched.
    post_wake(&f, &w(0, 100)).await;
    post_wake(&f, &w(0, 101)).await;
    post_wake(&f, &w(1, 7)).await;
    post_wake(&f, &w(0, 102)).await;
    advance(Duration::from_millis(1)).await;
    let p = f.rec.take();
    let got: Vec<(Option<Vec<u8>>, bool)> = p.iter().map(|(_, p)| (p.preview.clone(), p.paused)).collect();
    assert_eq!(got, vec![(Some(vec![100]), true), (Some(vec![7]), false)]);

    // Ten minutes of a wake a second from the spammer alone: a burst and a notice per
    // pause, nothing in between.
    let t1 = Instant::now();
    while Instant::now() - t1 < Duration::from_secs(600) {
        post_wake(&f, &w(0, 4)).await;
        advance(Duration::from_secs(1)).await;
    }
    advance(Duration::from_secs(1)).await;
    let p = f.rec.take();
    // The bucket refills a third of a wake a second while being drained at one a second,
    // so each burst runs about 30 wakes, then the notice, then a minute of silence.
    let n = p.len();
    assert!((150..=230).contains(&n), "{n}");
    let notices: Vec<Instant> = p.iter().filter(|(_, p)| p.paused).map(|(t, _)| *t).collect();
    assert!((5..=8).contains(&notices.len()), "{}", notices.len());
    for t in notices {
        let after = p
            .iter()
            .filter(|(u, _)| *u > t && *u < t + Duration::from_secs(60))
            .count();
        assert_eq!(after, 0, "nothing leaves during a pause");
    }
}

/// Content-free wakes fold per device, and the push says how many it stands for; a
/// sender's notice folded in flags it.
#[tokio::test(start_paused = true)]
async fn folded_pushes_count_their_wakes() {
    let f = fixture(Limits {
        sender_burst: 2,
        ..no_jitter()
    });
    let (a, _) = cap(&f, 1);
    let w = |sender: u16| WakeRequest {
        cap: B64(a.clone()),
        sender,
        token: B64(vec![]),
        preview: None,
    };
    post_wake(&f, &w(0)).await;
    advance(Duration::from_millis(1)).await;
    let p = f.rec.take();
    assert_eq!(p.len(), 1);
    assert_eq!((p[0].1.folded, p[0].1.collapse, p[0].1.paused), (1, true, false));
    // Inside the cap window the next wakes fold into one push: two more from slot 0 (the
    // second empties its bucket: the notice), one from slot 1, one dropped.
    post_wake(&f, &w(0)).await;
    post_wake(&f, &w(1)).await;
    post_wake(&f, &w(0)).await;
    post_wake(&f, &w(0)).await;
    advance(Duration::from_secs(31)).await;
    let p = f.rec.take();
    assert_eq!(p.len(), 1);
    assert_eq!((p[0].1.folded, p[0].1.collapse, p[0].1.paused), (3, true, true));
}

/// A wake needs the token of the slot it names: a member can't use another slot, guess a
/// token, or wake with a cap alone.
#[tokio::test(start_paused = true)]
async fn wakes_without_their_slot_token_are_dropped() {
    let f = fixture(no_jitter());
    let (a, inner) = cap(&f, 1);
    let mut req = wake_req(&a);
    for (sender, token) in [
        (1, inner.sender_token(0).to_vec()), // slot 0's token, claimed as slot 1
        (0, vec![0; 16]),
        (0, inner.sender_token(0)[..15].to_vec()),
    ] {
        req.sender = sender;
        req.token = B64(token);
        assert_eq!(post_wake(&f, &req).await, StatusCode::ACCEPTED, "202 whatever happened");
    }
    advance(Duration::from_secs(1)).await;
    assert_eq!(f.rec.count(), 0);
    assert_eq!(f.relay.tracked(), 0);
    req.sender = 0;
    req.token = B64(inner.sender_token(0).to_vec());
    post_wake(&f, &req).await;
    advance(Duration::from_millis(1)).await;
    assert_eq!(f.rec.count(), 1);
}

#[tokio::test(start_paused = true)]
async fn wakes_are_released_in_batches() {
    let window = Duration::from_secs(3);
    let f = fixture(Limits {
        batch_window: window,
        ..Limits::default()
    });
    let t0 = Instant::now();
    // Five devices woken 300 ms apart, each through two groups.
    for d in 1..=5u8 {
        for _ in 0..2 {
            wake0(&f, cap(&f, d).1);
        }
        advance(Duration::from_millis(300)).await;
    }
    advance(window * 2).await;
    let p = f.rec.take();
    let mut toks: Vec<Vec<u8>> = p.iter().map(|(_, p)| p.token().to_vec()).collect();
    toks.sort();
    assert_eq!(toks, (1..=5u8).map(|d| vec![d; 32]).collect::<Vec<_>>(), "one push per device");
    // Every device woken before the first batch left goes out in it, at the same instant.
    let first = p.iter().map(|(t, _)| *t).min().unwrap();
    let in_first = p.iter().filter(|(t, _)| *t == first).count() as u128;
    assert_eq!(in_first, ((first - t0).as_millis() / 300 + 1).min(5));
    let mut times: Vec<Instant> = p.iter().map(|(t, _)| *t).collect();
    times.sort();
    times.dedup();
    assert!(times.len() <= 2, "at most two batches for wakes 1.2 s apart: {times:?}");
    if let [a, b] = times[..] {
        assert!(b - a >= window / 2, "batches at least half a window apart");
    }
    // Latency stays bounded: at most two windows past the last wake.
    assert!(times[times.len() - 1] - t0 < Duration::from_millis(1200) + window * 2);

    // A later wake for another device opens a batch of its own, a random 0..window later.
    let t1 = Instant::now();
    wake0(&f, cap(&f, 9).1);
    advance(window).await;
    let p = f.rec.take();
    assert_eq!(p.len(), 1);
    assert!(p[0].0 - t1 < window);
}

/// A cap in the layout before `PushAddress` (an iOS build from before the Android work)
/// still wakes its device.
#[tokio::test(start_paused = true)]
async fn v1_caps_still_open() {
    let f = fixture(no_jitter());
    let inner = CapInner::new(PushAddress::apns(vec![1; 32], ApnsEnv::Sandbox), now_ms() + 60_000);
    let cap = seal_cap_v1(4, &f.key.public_key(), &inner).unwrap();
    assert_eq!(post_wake(&f, &wake_req(&cap)).await, StatusCode::ACCEPTED);
    advance(Duration::from_millis(10)).await;
    let pushes = f.rec.take();
    assert_eq!(pushes.len(), 1);
    assert_eq!(pushes[0].1.token(), &[1; 32]);
}

/// Web Push and FCM addresses go through the same table: the device key is the endpoint
/// or token, retraction proves itself with it, and a malformed address is ignored.
#[tokio::test(start_paused = true)]
async fn other_address_kinds() {
    let f = fixture(no_jitter());
    let web = PushAddress::WebPush {
        endpoint: "https://ntfy.sh/upAbCdEf".into(),
        p256dh: vec![4; 65],
        auth: vec![7; 16],
    };
    let inner = CapInner::new(web.clone(), now_ms() + 60_000);
    let cap = seal_cap(4, &f.key.public_key(), &inner).unwrap();
    let req = wake_req(&cap);
    assert_eq!(post_wake(&f, &req).await, StatusCode::ACCEPTED);
    advance(Duration::from_millis(10)).await;
    let pushes = f.rec.take();
    assert_eq!(pushes.len(), 1);
    assert_eq!(pushes[0].1.address, web);
    assert_eq!(pushes[0].1.token(), b"https://ntfy.sh/upAbCdEf");

    // Retraction: the endpoint is the proof.
    assert!(!f.relay.retract(&inner, b"https://ntfy.sh/other"));
    assert!(f.relay.retract(&inner, b"https://ntfy.sh/upAbCdEf"));
    assert_eq!(post_wake(&f, &req).await, StatusCode::ACCEPTED);
    advance(Duration::from_millis(50)).await;
    assert_eq!(f.rec.count(), 0, "retracted");

    // A plain-http endpoint never gets past `open`.
    let bad = CapInner::new(
        PushAddress::WebPush { endpoint: "http://ntfy.sh/up".into(), p256dh: vec![4; 65], auth: vec![7; 16] },
        now_ms() + 60_000,
    );
    assert!(f.relay.open(&seal_cap(4, &f.key.public_key(), &bad).unwrap()).is_none());

    let fcm = CapInner::new(PushAddress::Fcm { token: "dEvIcE:token-123".into() }, now_ms() + 60_000);
    let fcm_cap = seal_cap(4, &f.key.public_key(), &fcm).unwrap();
    assert_eq!(post_wake(&f, &wake_req(&fcm_cap)).await, StatusCode::ACCEPTED);
    advance(Duration::from_millis(10)).await;
    let pushes = f.rec.take();
    assert_eq!(pushes.len(), 1);
    assert_eq!(pushes[0].1.token(), b"dEvIcE:token-123");
}

/// `/v1/info` carries the VAPID public key when the relay has one.
#[tokio::test]
async fn info_lists_vapid() {
    let key = KeyPair::generate();
    let relay = Relay::new(
        RelayKeys::new(vec![(4, KeyPair::from_seed(*key.seed()))]).with_vapid([0x42; 32]),
        Arc::new(Recorder::default()),
        no_jitter(),
    );
    let info = relay.info();
    assert_eq!(info.vapid.as_ref().map(|v| v.0.len()), Some(65));
    assert_eq!(info.vapid.as_ref().map(|v| v.0[0]), Some(4));
    let json = serde_json::to_string(&info).unwrap();
    assert!(json.contains("\"vapid\""));
    let f = fixture(no_jitter());
    assert!(f.relay.info().vapid.is_none());
}
