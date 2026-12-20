//! Firebase Cloud Messaging (Android with Google Play services): the [`Pusher`] for
//! [`PushAddress::Fcm`], over the HTTP v1 API.
//!
//! Authentication is a Google service account: the relay signs an RS256 JWT with the
//! account's key and trades it for a bearer token (good for an hour) at the account's
//! token endpoint. RSA signing is aws-lc-rs, the provider the relay's TLS already links.
//!
//! Each push is a data-only message at high priority with the same fields as the other
//! platforms ([`crate::pusher::fields`], as strings: FCM `data` is a string map); folded
//! pushes share one collapse key so the device holds at most one.

use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::Context;
use async_trait::async_trait;
use aws_lc_rs::signature::{RSA_PKCS1_SHA256, RsaKeyPair};
use base64::Engine;
use rainshadow_proto::b64;
use rainshadow_proto::wake::PushAddress;

use crate::pusher::{Push, PushOutcome, Pusher, fields};

const SCOPE: &str = "https://www.googleapis.com/auth/firebase.messaging";
const DEFAULT_TOKEN_URI: &str = "https://oauth2.googleapis.com/token";
const FCM_BASE: &str = "https://fcm.googleapis.com";
/// Messages wait at FCM this long for the device.
const TTL: &str = "3600s";
const COLLAPSE_KEY: &str = "rainshadow";

/// The fields of a service account's JSON key the relay uses.
#[derive(serde::Deserialize)]
struct ServiceAccount {
    project_id: String,
    client_email: String,
    /// PEM, PKCS#8.
    private_key: String,
    #[serde(default)]
    token_uri: Option<String>,
}

pub struct FcmPusher {
    project_id: String,
    client_email: String,
    token_uri: String,
    key: RsaKeyPair,
    http: reqwest::Client,
    /// The bearer token and when it stops being good.
    access: Mutex<Option<(String, Instant)>>,
    base: String,
}

/// PEM (`-----BEGIN PRIVATE KEY-----`) to DER.
fn pem_to_der(pem: &str) -> anyhow::Result<Vec<u8>> {
    let body: String = pem
        .lines()
        .filter(|l| !l.starts_with("-----"))
        .map(str::trim)
        .collect();
    base64::engine::general_purpose::STANDARD
        .decode(body)
        .context("service account private_key is not PEM base64")
}

impl FcmPusher {
    /// From the service account's JSON key file (Firebase console → Project settings →
    /// Service accounts → Generate new private key).
    pub fn new(path: &Path) -> anyhow::Result<Self> {
        let s = std::fs::read_to_string(path)
            .with_context(|| format!("reading FCM service account {}", path.display()))?;
        let sa: ServiceAccount = serde_json::from_str(&s)
            .with_context(|| format!("parsing {}", path.display()))?;
        Self::with_account(sa, None)
    }

    fn with_account(sa: ServiceAccount, base: Option<String>) -> anyhow::Result<Self> {
        let der = pem_to_der(&sa.private_key)?;
        let key = RsaKeyPair::from_pkcs8(&der).map_err(|e| anyhow::anyhow!("service account key: {e}"))?;
        let http = reqwest::Client::builder()
            .use_preconfigured_tls(crate::apns::tls_config()?)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10))
            .pool_idle_timeout(Duration::from_secs(600))
            .build()?;
        Ok(Self {
            project_id: sa.project_id,
            client_email: sa.client_email,
            token_uri: sa.token_uri.unwrap_or_else(|| DEFAULT_TOKEN_URI.into()),
            key,
            http,
            access: Mutex::new(None),
            base: base.unwrap_or_else(|| FCM_BASE.into()),
        })
    }

    /// Tests: a fake token endpoint and FCM.
    #[doc(hidden)]
    pub fn for_tests(project_id: &str, private_key_pem: &str, token_uri: &str, base: &str) -> anyhow::Result<Self> {
        Self::with_account(
            ServiceAccount {
                project_id: project_id.into(),
                client_email: "relay@test.iam.gserviceaccount.com".into(),
                private_key: private_key_pem.into(),
                token_uri: Some(token_uri.into()),
            },
            Some(base.into()),
        )
    }

    /// The signed assertion for the token endpoint (RFC 7523).
    fn assertion(&self, iat: u64) -> anyhow::Result<String> {
        let header = serde_json::json!({ "alg": "RS256", "typ": "JWT" });
        let claims = serde_json::json!({
            "iss": self.client_email,
            "scope": SCOPE,
            "aud": self.token_uri,
            "iat": iat,
            "exp": iat + 3600,
        });
        let input = format!(
            "{}.{}",
            b64::encode(header.to_string().as_bytes()),
            b64::encode(claims.to_string().as_bytes())
        );
        let mut sig = vec![0u8; self.key.public_modulus_len()];
        self.key
            .sign(&RSA_PKCS1_SHA256, &aws_lc_rs::rand::SystemRandom::new(), input.as_bytes(), &mut sig)
            .map_err(|_| anyhow::anyhow!("rsa sign"))?;
        Ok(format!("{input}.{}", b64::encode(&sig)))
    }

    async fn access_token(&self, force_new: bool) -> anyhow::Result<String> {
        if !force_new
            && let Some((t, until)) = self.access.lock().expect("access lock").as_ref()
            && Instant::now() < *until
        {
            return Ok(t.clone());
        }
        let iat = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let assertion = self.assertion(iat)?;
        #[derive(serde::Deserialize)]
        struct TokenResponse {
            access_token: String,
            #[serde(default)]
            expires_in: Option<u64>,
        }
        let resp = self
            .http
            .post(&self.token_uri)
            .form(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"),
                ("assertion", assertion.as_str()),
            ])
            .send()
            .await
            .map_err(|e| anyhow::anyhow!("token request: {}", e.without_url()))?;
        let status = resp.status();
        anyhow::ensure!(status.is_success(), "token endpoint answered {}", status.as_u16());
        let t: TokenResponse = resp.json().await.context("token response")?;
        // Good for `expires_in`, less a minute of slack.
        let secs = t.expires_in.unwrap_or(3600).saturating_sub(60).max(30);
        *self.access.lock().expect("access lock") = Some((t.access_token.clone(), Instant::now() + Duration::from_secs(secs)));
        Ok(t.access_token)
    }

    fn message(&self, push: &Push, token: &str) -> serde_json::Value {
        let data: serde_json::Map<String, serde_json::Value> = fields(push)
            .into_iter()
            .map(|(k, v)| {
                let s = match v {
                    serde_json::Value::String(s) => s,
                    other => other.to_string(),
                };
                (k, serde_json::Value::String(s))
            })
            .collect();
        let mut android = serde_json::json!({ "priority": "HIGH", "ttl": TTL });
        if push.collapse {
            android["collapse_key"] = serde_json::Value::String(COLLAPSE_KEY.into());
        }
        serde_json::json!({
            "message": {
                "token": token,
                "data": data,
                "android": android,
            }
        })
    }
}

#[async_trait]
impl Pusher for FcmPusher {
    async fn push(&self, push: Push) -> PushOutcome {
        let PushAddress::Fcm { token } = &push.address else {
            return PushOutcome::Failed(format!("fcm: not an FCM address ({})", push.address.kind()));
        };
        let body = self.message(&push, token);
        let url = format!("{}/v1/projects/{}/messages:send", self.base, self.project_id);
        let mut force_new = false;
        for _ in 0..2 {
            let bearer = match self.access_token(force_new).await {
                Ok(t) => t,
                Err(e) => return PushOutcome::Failed(format!("fcm auth: {e}")),
            };
            let resp = match self.http.post(&url).bearer_auth(bearer).json(&body).send().await {
                Ok(r) => r,
                Err(e) => return PushOutcome::Failed(format!("fcm request: {}", e.without_url())),
            };
            let status = resp.status();
            if status.is_success() {
                return PushOutcome::Sent;
            }
            let err = resp
                .json::<serde_json::Value>()
                .await
                .ok()
                .and_then(|v| v["error"]["status"].as_str().map(str::to_owned))
                .unwrap_or_default();
            match (status.as_u16(), err.as_str()) {
                (401, _) if !force_new => force_new = true,
                (404, _) => return PushOutcome::Gone,
                // A token that never was one (or one of another project's app).
                (400, "INVALID_ARGUMENT") | (403, "SENDER_ID_MISMATCH") => return PushOutcome::BadToken,
                (s, e) => return PushOutcome::Failed(format!("fcm {s} {e}")),
            }
        }
        PushOutcome::Failed("fcm: bearer token refused twice".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aws_lc_rs::encoding::AsDer;
    use aws_lc_rs::rsa::KeySize;
    use axum::http::{HeaderMap, StatusCode};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn test_key_pem() -> String {
        let kp = RsaKeyPair::generate(KeySize::Rsa2048).unwrap();
        let der = kp.as_der().unwrap();
        let b = base64::engine::general_purpose::STANDARD.encode(der.as_ref());
        let lines: Vec<&str> = b.as_bytes().chunks(64).map(|c| std::str::from_utf8(c).unwrap()).collect();
        format!("-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n", lines.join("\n"))
    }

    /// A fake Google: the token endpoint checks the assertion's shape and hands out bearer
    /// tokens (a new one each time); FCM checks the bearer and the message, answers by
    /// token.
    #[tokio::test]
    async fn fcm_statuses_and_token_refresh() {
        let tokens_issued = Arc::new(AtomicUsize::new(0));
        let sends = Arc::new(Mutex::new(Vec::<(HeaderMap, serde_json::Value)>::new()));
        let (ti, se) = (tokens_issued.clone(), sends.clone());
        let app = axum::Router::new()
            .route(
                "/token",
                axum::routing::post(move |body: String| {
                    let ti = ti.clone();
                    async move {
                        assert!(body.contains("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer"), "{body}");
                        let assertion = body.split("assertion=").nth(1).unwrap().split('&').next().unwrap();
                        let parts: Vec<&str> = assertion.split('.').collect();
                        assert_eq!(parts.len(), 3);
                        let claims: serde_json::Value = serde_json::from_slice(&b64::decode(parts[1]).unwrap()).unwrap();
                        assert_eq!(claims["scope"], SCOPE);
                        assert_eq!(claims["iss"], "relay@test.iam.gserviceaccount.com");
                        assert_eq!(b64::decode(parts[2]).unwrap().len(), 256, "RSA-2048 signature");
                        let n = ti.fetch_add(1, Ordering::SeqCst) + 1;
                        (StatusCode::OK, format!(r#"{{"access_token":"tok{n}","expires_in":3600,"token_type":"Bearer"}}"#))
                    }
                }),
            )
            .route(
                "/v1/projects/{project}/messages:send",
                axum::routing::post(move |axum::extract::Path(project): axum::extract::Path<String>, h: HeaderMap, body: String| {
                    let se = se.clone();
                    async move {
                        assert_eq!(project, "orca-chat");
                        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
                        let tok = v["message"]["token"].as_str().unwrap().to_string();
                        let bearer = h["authorization"].to_str().unwrap().to_string();
                        se.lock().unwrap().push((h, v));
                        // The first bearer is "expired" once.
                        if bearer == "Bearer tok1" {
                            return (StatusCode::UNAUTHORIZED, r#"{"error":{"status":"UNAUTHENTICATED"}}"#.to_string());
                        }
                        match tok.as_str() {
                            "gone" => (StatusCode::NOT_FOUND, r#"{"error":{"status":"NOT_FOUND","details":[{"errorCode":"UNREGISTERED"}]}}"#.into()),
                            "bad" => (StatusCode::BAD_REQUEST, r#"{"error":{"status":"INVALID_ARGUMENT"}}"#.into()),
                            "other" => (StatusCode::FORBIDDEN, r#"{"error":{"status":"SENDER_ID_MISMATCH"}}"#.into()),
                            "busy" => (StatusCode::TOO_MANY_REQUESTS, r#"{"error":{"status":"QUOTA_EXCEEDED"}}"#.into()),
                            _ => (StatusCode::OK, r#"{"name":"projects/orca-chat/messages/1"}"#.into()),
                        }
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let base = format!("http://{addr}");
        let p = FcmPusher::for_tests("orca-chat", &test_key_pem(), &format!("{base}/token"), &base).unwrap();
        let push = |t: &str, collapse: bool| Push {
            address: PushAddress::Fcm { token: t.into() },
            preview: (!collapse).then(|| vec![1, 2, 3]),
            collapse,
            folded: if collapse { 4 } else { 1 },
            paused: collapse,
        };
        assert_eq!(p.push(push("ok", true)).await, PushOutcome::Sent);
        assert_eq!(tokens_issued.load(Ordering::SeqCst), 2, "refused once, re-authenticated once");
        assert_eq!(p.push(push("ok", false)).await, PushOutcome::Sent);
        assert_eq!(tokens_issued.load(Ordering::SeqCst), 2, "the bearer is reused");
        assert_eq!(p.push(push("gone", true)).await, PushOutcome::Gone);
        assert_eq!(p.push(push("bad", true)).await, PushOutcome::BadToken);
        assert_eq!(p.push(push("other", true)).await, PushOutcome::BadToken);
        assert!(matches!(p.push(push("busy", true)).await, PushOutcome::Failed(_)));

        let sends = sends.lock().unwrap();
        // sends[0] was the 401; sends[1] is the folded push, sends[2] the preview push.
        let folded = &sends[1].1["message"];
        assert_eq!(folded["android"]["priority"], "HIGH");
        assert_eq!(folded["android"]["ttl"], TTL);
        assert_eq!(folded["android"]["collapse_key"], COLLAPSE_KEY);
        assert_eq!(folded["data"]["n"], "4", "data values are strings");
        assert_eq!(folded["data"]["paused"], "true");
        assert!(folded["data"].get("p").is_none());
        let preview = &sends[2].1["message"];
        assert!(preview["android"].get("collapse_key").is_none());
        assert_eq!(preview["data"]["p"], "AQID");
        assert!(preview["data"].get("n").is_none());
    }

    #[test]
    fn pem_round_trip() {
        let pem = test_key_pem();
        let der = pem_to_der(&pem).unwrap();
        assert!(RsaKeyPair::from_pkcs8(&der).is_ok());
        assert!(pem_to_der("-----BEGIN PRIVATE KEY-----\n!!!\n-----END PRIVATE KEY-----").is_err());
    }
}
