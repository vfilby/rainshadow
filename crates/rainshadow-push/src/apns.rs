//! Sending pushes: the [`Pusher`] trait, the APNs implementation and a no-op one for
//! development without an Apple key.
//!
//! APNs uses token auth: an ES256 JWT (`iss` = team ID, `kid` = key ID) signed with the
//! `.p8` key, reused for up to an hour (Apple rejects refreshing it more than every 20 min).

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::Context;
use async_trait::async_trait;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use p256::pkcs8::DecodePrivateKey;
use rainshadow_proto::b64;
use rainshadow_proto::wake::{APNS_COUNT_FIELD, APNS_PAUSED_FIELD, APNS_PREVIEW_FIELD, ApnsEnv};

/// One push to one device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Push {
    pub env: ApnsEnv,
    pub token: Vec<u8>,
    /// Sealed preview, passed through opaque.
    pub preview: Option<Vec<u8>>,
    /// A folded push: replaces the device's previous one (one collapse ID) instead of
    /// adding an entry. Preview pushes don't collapse, so each message shows.
    pub collapse: bool,
    /// Wakes this push stands for (1 for a preview push).
    pub folded: u32,
    /// The sender (or the device) hit its limit with this wake: more is waiting, and
    /// nothing more comes for the pause.
    pub paused: bool,
}

/// What the lock screen says when the extension can't do better.
pub const BODY_ACTIVITY: &str = "New activity";
pub const BODY_PAUSED: &str = "More messages are waiting. Notifications paused for a minute.";

#[derive(Debug, PartialEq, Eq)]
pub enum PushOutcome {
    Sent,
    /// The token is dead (app removed, token rotated). Nothing to do: the relay keeps no
    /// table, and the device republishes caps with its new token.
    Gone,
    /// Apple says the token never was one of ours (`BadDeviceToken`, or a token for another
    /// app): what a cap minted for a made-up token looks like. The relay pauses the token
    /// and, in bulk, slows all pushing.
    BadToken,
    Failed(String),
}

#[async_trait]
pub trait Pusher: Send + Sync + 'static {
    async fn push(&self, push: Push) -> PushOutcome;
}

/// The JSON body Apple gets: fixed text (the Notification Service Extension replaces it
/// when it can open the preview), the opaque preview, the fold count when more than one
/// wake is behind it, and the pause flag.
pub fn payload(push: &Push) -> serde_json::Value {
    let body = if push.paused { BODY_PAUSED } else { BODY_ACTIVITY };
    let mut v = serde_json::json!({
        "aps": {
            "alert": { "title": "rainshadow", "body": body },
            "sound": "default",
            "mutable-content": 1,
        }
    });
    if let Some(p) = &push.preview {
        v[APNS_PREVIEW_FIELD] = serde_json::Value::String(b64::encode(p));
    }
    if push.folded > 1 {
        v[APNS_COUNT_FIELD] = serde_json::Value::from(push.folded);
    }
    if push.paused {
        v[APNS_PAUSED_FIELD] = serde_json::Value::Bool(true);
    }
    v
}

/// What to say in logs about a push (never the token).
fn env_name(env: ApnsEnv) -> &'static str {
    match env {
        ApnsEnv::Sandbox => "sandbox",
        ApnsEnv::Production => "production",
    }
}

/// Used when no APNs key is configured: counts pushes, sends nothing.
pub struct NoopPusher;

#[async_trait]
impl Pusher for NoopPusher {
    async fn push(&self, push: Push) -> PushOutcome {
        tracing::info!(
            env = env_name(push.env),
            preview = push.preview.is_some(),
            collapse = push.collapse,
            folded = push.folded,
            paused = push.paused,
            "push not sent: no APNs key configured"
        );
        PushOutcome::Sent
    }
}

pub struct ApnsConfig {
    pub team_id: String,
    pub key_id: String,
    /// The app's bundle ID (`apns-topic`).
    pub topic: String,
}

pub struct ApnsPusher {
    cfg: ApnsConfig,
    key: SigningKey,
    http: reqwest::Client,
    jwt: Mutex<Option<(String, Instant)>>,
    /// Overrides the Apple hosts (tests).
    base_override: Option<String>,
}

const JWT_LIFETIME: Duration = Duration::from_secs(40 * 60);
const SANDBOX: &str = "https://api.sandbox.push.apple.com";
const PRODUCTION: &str = "https://api.push.apple.com";

/// TLS for APNs: TLS 1.3 only, preferring the post-quantum hybrid key exchange
/// (X25519MLKEM768), against Mozilla's root store, on the aws-lc-rs provider the server and
/// the core use (the core's `transport::tls_config`, with HTTP/2 first in ALPN: APNs needs
/// it, and reqwest doesn't set ALPN on a preconfigured config).
fn tls_config() -> anyhow::Result<rustls::ClientConfig> {
    use rustls::crypto::aws_lc_rs::{self as provider, kx_group};
    let mut p = provider::default_provider();
    p.kx_groups = vec![kx_group::X25519MLKEM768, kx_group::X25519, kx_group::SECP256R1];
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let mut c = rustls::ClientConfig::builder_with_provider(Arc::new(p))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .context("TLS setup")?
        .with_root_certificates(roots)
        .with_no_client_auth();
    c.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(c)
}

impl ApnsPusher {
    pub fn new(cfg: ApnsConfig, p8_path: &Path) -> anyhow::Result<Self> {
        let pem = std::fs::read_to_string(p8_path)
            .with_context(|| format!("reading APNs key {}", p8_path.display()))?;
        let key = SigningKey::from_pkcs8_pem(&pem).context("APNs key is not a PKCS#8 P-256 key")?;
        Self::with_key(cfg, key, None)
    }

    pub fn with_key(
        cfg: ApnsConfig,
        key: SigningKey,
        base_override: Option<String>,
    ) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .use_preconfigured_tls(tls_config()?)
            .timeout(Duration::from_secs(10))
            .pool_idle_timeout(Duration::from_secs(600))
            .build()?;
        Ok(Self {
            cfg,
            key,
            http,
            jwt: Mutex::new(None),
            base_override,
        })
    }

    fn jwt(&self, force_new: bool) -> String {
        let mut g = self.jwt.lock().expect("jwt lock");
        if !force_new
            && let Some((t, at)) = g.as_ref()
            && at.elapsed() < JWT_LIFETIME
        {
            return t.clone();
        }
        let iat = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let t = provider_token(&self.key, &self.cfg.team_id, &self.cfg.key_id, iat);
        *g = Some((t.clone(), Instant::now()));
        t
    }

    fn url(&self, env: ApnsEnv, token: &[u8]) -> String {
        let base = self.base_override.as_deref().unwrap_or(match env {
            ApnsEnv::Sandbox => SANDBOX,
            ApnsEnv::Production => PRODUCTION,
        });
        format!("{base}/3/device/{}", hex::encode(token))
    }

    async fn send_once(&self, push: &Push, jwt: &str) -> Result<reqwest::Response, reqwest::Error> {
        let expiration = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() + 3600)
            .unwrap_or(0);
        let mut req = self
            .http
            .post(self.url(push.env, &push.token))
            .header("authorization", format!("bearer {jwt}"))
            .header("apns-topic", &self.cfg.topic)
            .header("apns-push-type", "alert")
            .header("apns-priority", "10")
            .header("apns-expiration", expiration.to_string());
        if push.collapse {
            req = req.header("apns-collapse-id", "rainshadow");
        }
        req.json(&payload(push)).send().await
    }
}

/// `header.claims.signature`, all base64url without padding.
pub fn provider_token(key: &SigningKey, team_id: &str, key_id: &str, iat: u64) -> String {
    let header = serde_json::json!({ "alg": "ES256", "kid": key_id });
    let claims = serde_json::json!({ "iss": team_id, "iat": iat });
    let signing_input = format!(
        "{}.{}",
        b64::encode(header.to_string().as_bytes()),
        b64::encode(claims.to_string().as_bytes())
    );
    let sig: Signature = key.sign(signing_input.as_bytes());
    format!("{signing_input}.{}", b64::encode(&sig.to_bytes()))
}

#[async_trait]
impl Pusher for ApnsPusher {
    async fn push(&self, push: Push) -> PushOutcome {
        let mut force_new = false;
        for _ in 0..2 {
            let jwt = self.jwt(force_new);
            let resp = match self.send_once(&push, &jwt).await {
                Ok(r) => r,
                // reqwest's error text ends in the request URL, which names the device
                // token: strip it (SPEC §8.9: nothing about tokens is logged).
                Err(e) => {
                    return PushOutcome::Failed(format!("apns request: {}", e.without_url()));
                }
            };
            let status = resp.status();
            if status.is_success() {
                return PushOutcome::Sent;
            }
            let reason = resp
                .json::<serde_json::Value>()
                .await
                .ok()
                .and_then(|v| v["reason"].as_str().map(str::to_owned))
                .unwrap_or_default();
            match (status.as_u16(), reason.as_str()) {
                (403, "ExpiredProviderToken") if !force_new => force_new = true,
                (410, _) => return PushOutcome::Gone,
                (400, "BadDeviceToken") | (400, "DeviceTokenNotForTopic") => {
                    return PushOutcome::BadToken;
                }
                _ => {
                    return PushOutcome::Failed(format!(
                        "apns {} {} ({})",
                        status.as_u16(),
                        reason,
                        env_name(push.env)
                    ));
                }
            }
        }
        PushOutcome::Failed("apns: provider token refused twice".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::VerifyingKey;
    use p256::ecdsa::signature::Verifier;

    /// A fixed P-256 key for tests (any 32-byte scalar below the group order).
    fn test_key() -> SigningKey {
        SigningKey::from_slice(&[0x42; 32]).unwrap()
    }

    #[test]
    fn provider_token_verifies() {
        let key = test_key();
        let t = provider_token(&key, "TEAM123456", "KEY1234567", 1_700_000_000);
        let parts: Vec<&str> = t.split('.').collect();
        assert_eq!(parts.len(), 3);
        let header: serde_json::Value =
            serde_json::from_slice(&b64::decode(parts[0]).unwrap()).unwrap();
        assert_eq!(header["alg"], "ES256");
        assert_eq!(header["kid"], "KEY1234567");
        let claims: serde_json::Value =
            serde_json::from_slice(&b64::decode(parts[1]).unwrap()).unwrap();
        assert_eq!(claims["iss"], "TEAM123456");
        let sig = Signature::from_slice(&b64::decode(parts[2]).unwrap()).unwrap();
        VerifyingKey::from(&key)
            .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig)
            .unwrap();
    }

    /// A request that fails before APNs answers (here: connection refused) is reported
    /// without the URL, which would name the device token.
    #[tokio::test]
    async fn request_errors_do_not_name_the_token() {
        let key = test_key();
        let cfg = ApnsConfig {
            key_id: "KEY1234567".into(),
            team_id: "TEAM123456".into(),
            topic: "app".into(),
        };
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = closed.local_addr().unwrap().port();
        drop(closed);
        let p = ApnsPusher::with_key(cfg, key, Some(format!("http://127.0.0.1:{port}"))).unwrap();
        let push = Push {
            env: ApnsEnv::Sandbox,
            token: vec![0xab; 32],
            preview: None,
            collapse: true,
            folded: 1,
            paused: false,
        };
        match p.push(push).await {
            PushOutcome::Failed(msg) => {
                assert!(!msg.contains("abab"), "{msg}");
                assert!(!msg.contains("127.0.0.1"), "{msg}");
            }
            other => panic!("{other:?}"),
        }
    }

    /// A fake APNs: checks the request, answers by token: `aa…` ok, `bb…` 410, `dd…`
    /// BadDeviceToken, `cc…` ExpiredProviderToken once per JWT it hasn't seen refreshed.
    #[tokio::test]
    async fn apns_statuses_and_token_refresh() {
        use axum::extract::Path as AxPath;
        use axum::http::{HeaderMap, StatusCode};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let calls = Arc::new(AtomicUsize::new(0));
        let seen_jwts = Arc::new(Mutex::new(Vec::<String>::new()));
        let (c2, j2) = (calls.clone(), seen_jwts.clone());
        let app = axum::Router::new().route(
            "/3/device/{tok}",
            axum::routing::post(
                move |AxPath(tok): AxPath<String>, h: HeaderMap, body: String| {
                    let (calls, jwts) = (c2.clone(), j2.clone());
                    async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        assert_eq!(h["apns-topic"], "co.example.rainshadow");
                        assert_eq!(h["apns-push-type"], "alert");
                        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
                        assert_eq!(v["aps"]["mutable-content"], 1);
                        // Folded pushes collapse (the `cc…` and `aa…` ones here); preview
                        // pushes don't.
                        let collapses = h.get("apns-collapse-id").map(|c| c.to_str().unwrap().to_string());
                        if v.get(APNS_PREVIEW_FIELD).is_some() {
                            assert_eq!(collapses, None, "{tok}");
                        } else {
                            assert_eq!(collapses.as_deref(), Some("rainshadow"), "{tok}");
                        }
                        let jwt = h["authorization"].to_str().unwrap().to_string();
                        let first = {
                            let mut j = jwts.lock().unwrap();
                            let first = j.is_empty();
                            j.push(jwt);
                            first
                        };
                        match &tok[..2] {
                            "aa" => (StatusCode::OK, String::new()),
                            "bb" => (StatusCode::GONE, r#"{"reason":"Unregistered"}"#.into()),
                            "dd" => (
                                StatusCode::BAD_REQUEST,
                                r#"{"reason":"BadDeviceToken"}"#.into(),
                            ),
                            _ if first => (
                                StatusCode::FORBIDDEN,
                                r#"{"reason":"ExpiredProviderToken"}"#.into(),
                            ),
                            _ => (StatusCode::OK, String::new()),
                        }
                    }
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let p = ApnsPusher::with_key(
            ApnsConfig {
                team_id: "TEAM123456".into(),
                key_id: "KEY1234567".into(),
                topic: "co.example.rainshadow".into(),
            },
            test_key(),
            Some(format!("http://{addr}")),
        )
        .unwrap();
        let push = |b: u8| Push {
            env: ApnsEnv::Sandbox,
            token: vec![b; 32],
            // `bb…` and `dd…` go as preview pushes, the others folded.
            preview: (b == 0xbb || b == 0xdd).then(|| vec![1, 2, 3]),
            collapse: !(b == 0xbb || b == 0xdd),
            folded: 1,
            paused: false,
        };
        assert_eq!(p.push(push(0xcc)).await, PushOutcome::Sent);
        // Refused once, retried once with a re-signed token. (Within one second it is
        // byte-identical: ES256 here is deterministic, RFC 6979, and `iat` has 1 s
        // resolution. Real refusals come after ≥ 1 h, so the new one has a new `iat`.)
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert!(seen_jwts.lock().unwrap()[0].starts_with("bearer "));
        assert_eq!(p.push(push(0xaa)).await, PushOutcome::Sent);
        assert_eq!(p.push(push(0xbb)).await, PushOutcome::Gone);
        assert_eq!(p.push(push(0xdd)).await, PushOutcome::BadToken);
        // The refreshed token is reused.
        let j = seen_jwts.lock().unwrap();
        assert_eq!(j[1], j[2]);
    }

    #[test]
    fn payload_shape() {
        let base = Push {
            env: ApnsEnv::Sandbox,
            token: vec![1; 32],
            preview: None,
            collapse: true,
            folded: 1,
            paused: false,
        };
        let p = payload(&base);
        assert_eq!(p["aps"]["mutable-content"], 1);
        assert_eq!(p["aps"]["alert"]["body"], BODY_ACTIVITY);
        assert!(p.get(APNS_PREVIEW_FIELD).is_none());
        assert!(p.get(APNS_COUNT_FIELD).is_none(), "one wake: no count");
        assert!(p.get(APNS_PAUSED_FIELD).is_none());

        let p = payload(&Push {
            preview: Some(vec![1, 2, 3]),
            collapse: false,
            ..base.clone()
        });
        assert_eq!(p[APNS_PREVIEW_FIELD], "AQID");

        let p = payload(&Push {
            folded: 7,
            paused: true,
            ..base
        });
        assert_eq!(p[APNS_COUNT_FIELD], 7);
        assert_eq!(p[APNS_PAUSED_FIELD], true);
        assert_eq!(p["aps"]["alert"]["body"], BODY_PAUSED);
    }
}
