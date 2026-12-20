//! The sealer side of webhooks (SPEC §8.12): turn a payload into a hook entry the server
//! can store but not read, and hand it in.
//!
//! A [`Sealer`] holds a hook link. To deliver, it reads the hook's pointer from the server,
//! checks it against the root key in the link (so a server can't hand it a key of its own),
//! seals the payload to the epoch hook key the pointer names, signs it with the link's
//! attestation seed, and submits it. If the server says the key is stale (the channel moved
//! on since the pointer was read), it reads the pointer again and tries once more.
//!
//! A long-running sealer ([`Sealer`] in `serve`) also remembers the newest key of the
//! pointer's chain it has seen and refuses a pointer whose chain forks below it: a removed
//! member who kept an old delegated key can't, with a colluding server, turn it back
//! ([`Sealer::continuity`]). A one-shot `send` has nowhere to remember it.

use std::sync::Mutex;

use anyhow::{Context, bail};
use rainshadow_proto::api;
use rainshadow_proto::b64::B64;
use rainshadow_proto::hook::{
    self, HookBody, HookPublic, HookSubmitRequest, HookSubmitResponse, MAX_HOOK_BODY, PointerView,
};
use rainshadow_proto::invite::HookLink;

/// Request headers worth carrying to the channel: what the formatters read (SPEC §8.12).
pub const KEPT_HEADERS: &[&str] = &[
    "content-type",
    "x-github-event",
    "x-github-delivery",
    "x-github-hook-installation-target-type",
    "x-gitlab-event",
    "x-gitea-event",
    "x-forgejo-event",
    "user-agent",
];

/// Where a delivery ended up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delivered {
    /// Seq in the channel's epoch mailbox.
    pub seq: u64,
    /// The pointer counter it was sealed under.
    pub counter: u64,
}

pub struct Sealer {
    link: HookLink,
    base: String,
    http: reqwest::Client,
    /// The newest chain key seen, with the chain length it was at.
    head: Mutex<Option<(usize, [u8; 32])>>,
    /// Cached pointer, so a burst of deliveries costs one read.
    cached: Mutex<Option<HookPublic>>,
}

impl Sealer {
    pub fn new(link: HookLink) -> anyhow::Result<Self> {
        let base = link.server_url();
        if !link.tls
            && !rainshadow_proto::invite::is_loopback_authority(&link.authority)
            && std::env::var_os("RAINSHADOW_ALLOW_INSECURE_HTTP").is_none()
        {
            bail!(
                "the hook link is plain HTTP to {}: the token and the payload would travel in the clear (set RAINSHADOW_ALLOW_INSECURE_HTTP=1 for a LAN demo)",
                link.authority
            );
        }
        let http = reqwest::Client::builder()
            .user_agent(format!("rainshadow-hook/{}", rainshadow_version::VERSION))
            .timeout(std::time::Duration::from_secs(30))
            .build()?;
        Ok(Self { link, base, http, head: Mutex::new(None), cached: Mutex::new(None) })
    }

    pub fn link(&self) -> &HookLink {
        &self.link
    }

    /// The newest chain key this sealer has accepted, if any.
    pub fn continuity(&self) -> Option<[u8; 32]> {
        self.head.lock().unwrap().map(|(_, k)| k)
    }

    fn bearer(&self) -> String {
        format!("{} {}", api::AUTH_SCHEME, self.link.token.to_b64())
    }

    /// Read the pointer from the server and check it (SPEC §8.12).
    pub async fn pointer(&self) -> anyhow::Result<HookPublic> {
        let resp = self
            .http
            .get(format!("{}{}", self.base, api::HOOK_POINTER_PATH))
            .header(api::HOOK_HEADER, rainshadow_proto::b64::encode(&self.link.hook_id))
            .header("Authorization", self.bearer())
            .send()
            .await
            .context("reading the hook's pointer")?;
        match resp.status().as_u16() {
            200 => {}
            401 => bail!("the server doesn't know this hook, or the link's token is wrong (was the hook removed?)"),
            404 => bail!("this server has no webhook routes (it runs a release from before webhooks)"),
            s => bail!("reading the hook's pointer: HTTP {s}"),
        }
        let view: PointerView = resp.json().await.context("the pointer didn't parse")?;
        let (public, chain) = view
            .verify(&self.link.hook_id, &self.link.root)
            .context("the server's pointer doesn't verify against the root key in the link: refusing to seal to it")?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        if !public.is_fresh(now) {
            bail!(
                "the server's pointer was signed too long ago (or in the future): the channel's members have moved on, or the server is replaying an old pointer; refusing to seal to it"
            );
        }
        let newest = chain.current_key().expect("a verified chain has a key");
        {
            let mut head = self.head.lock().unwrap();
            if let Some((len, key)) = *head {
                let same_or_longer = chain.certs.len() >= len && chain.certs[len - 1].key == key;
                if !same_or_longer {
                    bail!(
                        "the server's pointer is signed by a key chain that forks below the one this sealer already accepted: refusing it (SPEC §8.12)"
                    );
                }
            }
            *head = Some((chain.certs.len(), newest));
        }
        *self.cached.lock().unwrap() = Some(public.clone());
        Ok(public)
    }

    /// Seal `body` and hand it in; on a stale key, read the pointer again and retry once.
    pub async fn deliver(&self, body: &HookBody) -> anyhow::Result<Delivered> {
        if !body.is_valid() {
            bail!("the payload is over the caps ({MAX_HOOK_BODY} bytes of body, 16 headers)");
        }
        let cached = self.cached.lock().unwrap().clone();
        let mut public = match cached {
            Some(p) => p,
            None => self.pointer().await?,
        };
        for attempt in 0..2 {
            let sealed = hook::seal_hook(&self.link.hook_id, &public.hook_pk, body, Some(&self.link.attest))?;
            let resp = self
                .http
                .post(format!("{}{}", self.base, api::HOOK_PATH))
                .header("Authorization", self.bearer())
                .header(api::HOOK_HEADER, rainshadow_proto::b64::encode(&self.link.hook_id))
                .json(&HookSubmitRequest { payload: B64(sealed) })
                .send()
                .await
                .context("submitting the entry")?;
            match resp.status().as_u16() {
                200 => {
                    let r: HookSubmitResponse = resp.json().await?;
                    return Ok(Delivered { seq: r.seq, counter: public.counter });
                }
                409 if attempt == 0 => {
                    // The channel moved on: seal to its current key.
                    *self.cached.lock().unwrap() = None;
                    public = self.pointer().await?;
                }
                409 => bail!("the hook's key kept moving; try again"),
                401 => bail!("the server refused the link's token (was the hook removed?)"),
                429 => bail!("the hook is over its rate limit (60 entries a minute); try again later"),
                413 => bail!("the entry is too large for the server"),
                s => bail!("submitting the entry: HTTP {s}"),
            }
        }
        unreachable!()
    }
}

/// `HookBody` from an HTTP request as a provider sends it: the content type, the headers in
/// [`KEPT_HEADERS`], the body.
pub fn body_from_request(content_type: Option<&str>, headers: &[(String, String)], body: Vec<u8>) -> HookBody {
    let kept = headers
        .iter()
        .filter(|(k, _)| KEPT_HEADERS.contains(&k.to_ascii_lowercase().as_str()))
        .map(|(k, v)| (k.to_ascii_lowercase(), cut_bytes(v, hook::MAX_HOOK_HEADER_VALUE).to_string()))
        .take(hook::MAX_HOOK_HEADERS)
        .collect();
    HookBody::new(cut_bytes(content_type.unwrap_or(""), hook::MAX_HOOK_CONTENT_TYPE).to_string(), kept, body)
}

/// At most `max` bytes of `s`, cut at a character boundary (the caps are in bytes).
fn cut_bytes(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// GitHub-style `sha256=<hex>` HMAC of the body with the provider secret, compared in
/// constant time. Gitea, Forgejo and many others use the same header or value shape.
pub fn hmac_ok(secret: &[u8], body: &[u8], signature_header: &str) -> bool {
    use hmac::{Hmac, Mac};
    use subtle::ConstantTimeEq;
    let Some(hex_sig) = signature_header.trim().strip_prefix("sha256=") else {
        return false;
    };
    let Ok(sig) = hex::decode(hex_sig.trim()) else {
        return false;
    };
    let mut mac = <Hmac<sha2::Sha256> as Mac>::new_from_slice(secret).expect("HMAC takes any key length");
    mac.update(body);
    let want = mac.finalize().into_bytes();
    want.as_slice().ct_eq(&sig).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_matches_githubs_scheme() {
        // openssl dgst -sha256 -hmac "secret" <<< -n 'hello'
        let sig = "sha256=88aab3ede8d3adf94d26ab90d3bafd4a2083070c3bcce9c014ee04a443847c0b";
        assert!(hmac_ok(b"secret", b"hello", sig));
        assert!(hmac_ok(b"secret", b"hello", &format!("  {}  ", sig.to_uppercase().replace("SHA256=", "sha256="))));
        assert!(!hmac_ok(b"secret", b"hellp", sig));
        assert!(!hmac_ok(b"wrong", b"hello", sig));
        assert!(!hmac_ok(b"secret", b"hello", "sha1=abcd"));
        assert!(!hmac_ok(b"secret", b"hello", "sha256=zz"));
    }

    #[test]
    fn only_useful_headers_are_kept() {
        let b = body_from_request(
            Some("application/json"),
            &[
                ("X-GitHub-Event".into(), "push".into()),
                ("Authorization".into(), "Bearer nope".into()),
                ("Cookie".into(), "session=1".into()),
                ("X-Hub-Signature-256".into(), "sha256=..".into()),
            ],
            b"{}".to_vec(),
        );
        assert_eq!(b.headers, vec![("x-github-event".to_string(), "push".to_string())]);
        assert_eq!(b.content_type, "application/json");
    }
}

// ---------------------------------------------------------------------------------------
// serve: a plain webhook endpoint in front of the sealer
// ---------------------------------------------------------------------------------------

pub mod serve {
    //! `rainshadow-hook serve`: listen for plain webhooks and seal each one.

    use std::sync::Arc;

    use axum::Router;
    use axum::body::{Body, to_bytes};
    use axum::extract::{Request, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::{IntoResponse, Response};
    use axum::routing::post;
    use rainshadow_proto::hook::MAX_HOOK_BODY;

    use super::{Sealer, body_from_request, hmac_ok};

    /// What lets a request in. With a secret, the GitHub-style signature must match; with
    /// a bearer, the token must. With both, either suffices. With neither, only an
    /// explicitly `open` gate takes anything (the CLI warns when it makes one).
    pub struct Gate {
        pub sealer: Arc<Sealer>,
        pub secret: Option<Vec<u8>>,
        pub bearer: Option<String>,
        /// Take unauthenticated requests. Never set this by omission.
        pub open: bool,
    }

    /// The app: every POST, at any path, is one webhook.
    pub fn router(gate: Gate) -> Router {
        Router::new()
            .route("/", post(take))
            .route("/{*path}", post(take))
            .with_state(Arc::new(gate))
    }

    /// One incoming webhook: check it, seal it, deliver it. The provider gets 202 on
    /// delivery, 401 when it didn't prove itself, 502 when the rainshadow server refused.
    async fn take(State(g): State<Arc<Gate>>, req: Request) -> Response {
        let (parts, body) = req.into_parts();
        let Ok(bytes) = to_bytes(body, MAX_HOOK_BODY + 1).await else {
            return StatusCode::PAYLOAD_TOO_LARGE.into_response();
        };
        if bytes.len() > MAX_HOOK_BODY {
            return StatusCode::PAYLOAD_TOO_LARGE.into_response();
        }
        if !authorized(&g, &parts.headers, &bytes) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        let headers: Vec<(String, String)> = parts
            .headers
            .iter()
            .filter_map(|(k, v)| Some((k.as_str().to_string(), v.to_str().ok()?.to_string())))
            .collect();
        let ct = parts.headers.get("content-type").and_then(|v| v.to_str().ok());
        let body = body_from_request(ct, &headers, bytes.to_vec());
        match g.sealer.deliver(&body).await {
            Ok(d) => {
                tracing::info!(seq = d.seq, "delivered");
                (StatusCode::ACCEPTED, Body::empty()).into_response()
            }
            Err(e) => {
                tracing::warn!("delivery failed: {e:#}");
                (StatusCode::BAD_GATEWAY, Body::empty()).into_response()
            }
        }
    }

    fn authorized(g: &Gate, headers: &HeaderMap, body: &[u8]) -> bool {
        use subtle::ConstantTimeEq;
        let by_secret = g.secret.as_ref().is_some_and(|s| {
            ["x-hub-signature-256", "x-gitea-signature", "x-signature-256"]
                .iter()
                .filter_map(|h| headers.get(*h))
                .filter_map(|v| v.to_str().ok())
                .any(|sig| hmac_ok(s, body, sig) || hmac_ok(s, body, &format!("sha256={sig}")))
        });
        let by_bearer = g.bearer.as_ref().is_some_and(|b| {
            headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.strip_prefix("Bearer "))
                .is_some_and(|t| bool::from(t.trim().as_bytes().ct_eq(b.as_bytes())))
        });
        (g.open && g.secret.is_none() && g.bearer.is_none()) || by_secret || by_bearer
    }
}
