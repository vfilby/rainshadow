use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use rainshadow_proto::b64::B64;
use rainshadow_proto::wake::{ApnsEnv, CapInner, KeyPair, RelayInfo, WakeRequest, seal_cap};
use tower::ServiceExt;

use super::*;

#[derive(Default)]
struct Recorder(Mutex<Vec<(Instant, Push)>>);

#[async_trait::async_trait]
impl Pusher for Recorder {
    async fn push(&self, push: Push) -> PushOutcome {
        self.0.lock().unwrap().push((Instant::now(), push));
        PushOutcome::Sent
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
        max_jitter: Duration::ZERO,
        ..Limits::default()
    }
}

fn cap(f: &Fixture, token: u8) -> (Vec<u8>, CapInner) {
    let inner = CapInner::new(vec![token; 32], ApnsEnv::Sandbox, now_ms() + 60_000);
    (seal_cap(4, &f.key.public_key(), &inner).unwrap(), inner)
}

async fn post_wake(f: &Fixture, req: &WakeRequest) -> StatusCode {
    router(f.relay.clone())
        .oneshot(
            Request::post("/v1/wake")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(req).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap()
        .status()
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
            preview: Some(B64(vec![9; 100])),
        },
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    advance(Duration::from_millis(10)).await;
    let pushes = f.rec.take();
    assert_eq!(pushes.len(), 1);
    assert_eq!(pushes[0].1.token, vec![1; 32]);
    assert_eq!(pushes[0].1.env, ApnsEnv::Sandbox);
    assert_eq!(pushes[0].1.preview, Some(vec![9; 100]));
}

#[tokio::test(start_paused = true)]
async fn bad_caps_get_202_and_no_push() {
    let f = fixture(no_jitter());
    let other = KeyPair::generate();
    let inner = CapInner::new(vec![1; 32], ApnsEnv::Sandbox, now_ms() + 60_000);
    let wrong_key = seal_cap(4, &other.public_key(), &inner).unwrap();
    let unknown_id = seal_cap(9, &f.key.public_key(), &inner).unwrap();
    let expired = seal_cap(
        4,
        &f.key.public_key(),
        &CapInner::new(vec![1; 32], ApnsEnv::Sandbox, now_ms() - 1),
    )
    .unwrap();
    for c in [wrong_key, unknown_id, expired, vec![4], vec![]] {
        let st = post_wake(
            &f,
            &WakeRequest {
                cap: B64(c),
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
                preview: None,
            },
        )
        .await;
    }
    advance(Duration::from_secs(3)).await; // past the max jitter
    let mut toks: Vec<Vec<u8>> = f.rec.take().into_iter().map(|(_, p)| p.token).collect();
    toks.sort();
    assert_eq!(toks, vec![vec![1; 32], vec![2; 32]]);
}

#[tokio::test(start_paused = true)]
async fn windows_space_out_pushes() {
    let f = fixture(no_jitter());
    let (a, _) = cap(&f, 1);
    let (b, _) = cap(&f, 1);
    let t0 = Instant::now();
    let w = |c: &Vec<u8>| WakeRequest {
        cap: B64(c.clone()),
        preview: None,
    };
    post_wake(&f, &w(&a)).await;
    advance(Duration::from_millis(1)).await;
    assert_eq!(f.rec.count(), 1);

    // Same group again: waits for the 30 s cap window.
    post_wake(&f, &w(&a)).await;
    advance(Duration::from_secs(29)).await;
    assert_eq!(f.rec.count(), 1);
    advance(Duration::from_secs(2)).await;
    let p = f.rec.take();
    assert_eq!(p.len(), 2);
    assert!(p[1].0 - t0 >= Duration::from_secs(30));

    // Another group on the same device: only the 10 s device window applies.
    let t1 = p[1].0;
    post_wake(&f, &w(&b)).await;
    advance(Duration::from_secs(11)).await;
    let p = f.rec.take();
    assert_eq!(p.len(), 1);
    let gap = p[0].0 - t1;
    assert!(gap >= Duration::from_secs(10) && gap < Duration::from_secs(11));
}

#[tokio::test(start_paused = true)]
async fn latest_preview_wins_when_folded() {
    let f = fixture(Limits::default());
    let (a, _) = cap(&f, 1);
    for p in [Some(vec![1]), Some(vec![2]), None] {
        post_wake(
            &f,
            &WakeRequest {
                cap: B64(a.clone()),
                preview: p.map(B64),
            },
        )
        .await;
    }
    advance(Duration::from_secs(3)).await;
    let p = f.rec.take();
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].1.preview, Some(vec![2]));
}

#[tokio::test(start_paused = true)]
async fn sweep_forgets_idle_devices() {
    let f = fixture(no_jitter());
    let (a, inner) = cap(&f, 1);
    f.relay.wake(inner, None);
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
    f.relay.wake(i1, None);
    f.relay.wake(i2, None);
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
        let inner = CapInner::new(vec![1; 32], ApnsEnv::Sandbox, expires_ms);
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
        let mut inner = CapInner::new(vec![9; 32], ApnsEnv::Sandbox, now_ms() + 60_000);
        inner.cap_id = i.to_be_bytes().repeat(4).try_into().unwrap();
        f.relay.wake(inner, None);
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
