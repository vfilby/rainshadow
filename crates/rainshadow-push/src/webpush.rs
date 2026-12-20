//! Web Push (RFC 8030): the [`Pusher`] for [`PushAddress::WebPush`]. Android gets these
//! through UnifiedPush, whose distributor apps (ntfy, Sunup, NextPush, …) hand an app a push
//! resource URL and a key pair; anything that speaks Web Push would do.
//!
//! Each push body is encrypted to the device's keys (RFC 8291, `aes128gcm` per RFC 8188)
//! and the request is signed with the relay's VAPID key (RFC 8292). The push server (the
//! endpoint's host) sees the relay's IP, the endpoint and the size, as Apple does; the
//! body it can't read, not that it holds much.
//!
//! The endpoint comes from inside a cap, and anyone with the relay's public key can mint
//! caps, so the relay is a POST-to-any-URL oracle unless it checks where it is going:
//! `https` only, no redirects, the host resolved first and refused if any address is
//! private, loopback, link-local or otherwise not a public one, optionally restricted to
//! an operator's allowlist of hosts. A host that doesn't resolve is treated like a bad
//! token (paused for an hour), so minted caps can't make the relay keep resolving.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes128Gcm, Nonce};
use async_trait::async_trait;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use p256::elliptic_curve::sec1::ToSec1Point;
use rainshadow_proto::b64;
use rainshadow_proto::wake::{PushAddress, WEBPUSH_AUTH_LEN, WEBPUSH_P256DH_LEN};
use rand::RngCore;
use sha2::Sha256;

use crate::pusher::{Push, PushOutcome, Pusher, fields};

/// RFC 8188 record size. Fixed at 4096: UnifiedPush's connector (and Tink, which it
/// forked) refuse anything else, and one record carries any push of ours.
const RECORD_SIZE: u32 = 4096;
/// Largest message a UnifiedPush distributor passes on (header, ciphertext and tag).
pub const MAX_MESSAGE_LEN: usize = 4096;
/// RFC 8188 header: salt, record size, key ID length, the sender's public key.
const HEADER_LEN: usize = 16 + 4 + 1 + WEBPUSH_P256DH_LEN;
/// A VAPID token lives at most 24 h (RFC 8292 §2); 12 h, reused for an hour per origin.
const VAPID_EXP: Duration = Duration::from_secs(12 * 3600);
const VAPID_REUSE: Duration = Duration::from_secs(3600);
/// Web Push messages wait at the push server this long for the device (seconds).
const TTL_SECS: u32 = 3600;
/// RFC 8030 `Topic` of folded pushes: the server replaces one waiting with the same topic.
const COLLAPSE_TOPIC: &str = "rainshadow";

#[derive(Clone, Debug, Default)]
pub struct WebPushConfig {
    /// VAPID `sub` (`mailto:` or `https:`): how a push server's operator reaches this
    /// relay's. Optional.
    pub contact: Option<String>,
    /// Endpoint hosts the relay will post to (exact, or a parent domain: `ntfy.sh` allows
    /// `up.ntfy.sh`). `None`: any public host.
    pub hosts: Option<Vec<String>>,
}

pub struct WebPushPusher {
    cfg: WebPushConfig,
    vapid: SigningKey,
    /// `k=` of the `Authorization` header: the public key, uncompressed, base64url.
    vapid_pub: String,
    http: reqwest::Client,
    /// One VAPID JWT per origin (`aud`), reused for [`VAPID_REUSE`].
    jwts: Mutex<HashMap<String, (String, Instant)>>,
    /// Tests: allow `http://` endpoints to loopback.
    allow_local: bool,
}

/// Encrypt `plaintext` to a recipient's Web Push keys (RFC 8291 with RFC 8188
/// `aes128gcm`, one record). `p256dh` is the recipient's uncompressed P-256 point,
/// `auth` its 16-byte secret. The result carries the header, so it is the whole body.
pub fn encrypt(p256dh: &[u8], auth: &[u8], plaintext: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut salt = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut salt);
    let eph = random_secret();
    let eph_pub = eph.public_key().to_sec1_point(false);
    encrypt_with(p256dh, auth, plaintext, &salt, eph_pub.as_bytes(), |their| {
        eph.diffie_hellman(their).raw_secret_bytes().to_vec()
    })
}

/// A fresh P-256 secret from the OS RNG (the crate's own `random` wants another
/// `rand_core`; a scalar from 32 random bytes is the same thing, retried on the one in
/// 2^128 draws that is out of range).
fn random_secret() -> p256::SecretKey {
    loop {
        let mut b = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut b);
        if let Ok(k) = p256::SecretKey::from_slice(&b) {
            return k;
        }
    }
}

/// The deterministic part of [`encrypt`] (tests give it a fixed salt and key).
fn encrypt_with(
    p256dh: &[u8],
    auth: &[u8],
    plaintext: &[u8],
    salt: &[u8; 16],
    as_public: &[u8],
    ecdh: impl FnOnce(&p256::PublicKey) -> Vec<u8>,
) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(p256dh.len() == WEBPUSH_P256DH_LEN && auth.len() == WEBPUSH_AUTH_LEN, "bad recipient keys");
    anyhow::ensure!(as_public.len() == WEBPUSH_P256DH_LEN, "bad sender key");
    let ua_public = p256::PublicKey::from_sec1_bytes(p256dh).map_err(|_| anyhow::anyhow!("bad p256dh"))?;
    let ecdh_secret = ecdh(&ua_public);
    // RFC 8291 §3.3 / §3.4.
    let mut key_info = b"WebPush: info\0".to_vec();
    key_info.extend_from_slice(p256dh);
    key_info.extend_from_slice(as_public);
    let mut ikm = [0u8; 32];
    hkdf::Hkdf::<Sha256>::new(Some(auth), &ecdh_secret)
        .expand(&key_info, &mut ikm)
        .expect("32 bytes is a valid HKDF length");
    let prk = hkdf::Hkdf::<Sha256>::new(Some(salt), &ikm);
    let mut cek = [0u8; 16];
    prk.expand(b"Content-Encoding: aes128gcm\0", &mut cek).expect("16 bytes");
    let mut nonce = [0u8; 12];
    prk.expand(b"Content-Encoding: nonce\0", &mut nonce).expect("12 bytes");
    // One record (sequence 0, so the nonce is used as is): plaintext ‖ 0x02 (last record).
    anyhow::ensure!(
        HEADER_LEN + plaintext.len() + 1 + 16 <= RECORD_SIZE as usize,
        "push too large for one record"
    );
    let mut record = plaintext.to_vec();
    record.push(2);
    let ct = Aes128Gcm::new((&cek).into())
        .encrypt(Nonce::from_slice(&nonce), Payload { msg: &record, aad: &[] })
        .map_err(|_| anyhow::anyhow!("aes-gcm"))?;
    let mut out = Vec::with_capacity(HEADER_LEN + ct.len());
    out.extend_from_slice(salt);
    out.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    out.push(WEBPUSH_P256DH_LEN as u8);
    out.extend_from_slice(as_public);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// `header.claims.signature` for `Authorization: vapid t=…, k=…` (RFC 8292).
pub fn vapid_token(key: &SigningKey, aud: &str, exp: u64, sub: Option<&str>) -> String {
    let header = serde_json::json!({ "typ": "JWT", "alg": "ES256" });
    let mut claims = serde_json::json!({ "aud": aud, "exp": exp });
    if let Some(sub) = sub {
        claims["sub"] = serde_json::Value::String(sub.to_owned());
    }
    let signing_input = format!(
        "{}.{}",
        b64::encode(header.to_string().as_bytes()),
        b64::encode(claims.to_string().as_bytes())
    );
    let sig: Signature = key.sign(signing_input.as_bytes());
    format!("{signing_input}.{}", b64::encode(&sig.to_bytes()))
}

/// The uncompressed public point of a VAPID key, base64url: what the app registers with
/// its distributor and what goes in `k=`.
pub fn vapid_public(key: &SigningKey) -> String {
    b64::encode(key.verifying_key().to_sec1_point(false).as_bytes())
}

/// Not an address the relay will connect to from the public internet: loopback, private,
/// link-local, CGNAT, multicast, documentation, unspecified, or IPv4-mapped forms of them.
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_multicast()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_unspecified()
                || o[0] == 0
                || (o[0] == 100 && (64..128).contains(&o[1])) // CGNAT 100.64/10
                || (o[0] == 192 && o[1] == 0 && o[2] == 0) // 192.0.0.0/24
                || (o[0] == 198 && (18..20).contains(&o[1])) // benchmarking
                || o[0] >= 240) // reserved and 255.255.255.255
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public_ip(IpAddr::V4(v4));
            }
            let s = v6.segments();
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00 // unique local fc00::/7
                || (s[0] & 0xffc0) == 0xfe80 // link-local fe80::/10
                || (s[0] == 0x2001 && s[1] == 0x0db8) // documentation
                || (s[0] == 0x2001 && s[1] < 0x0200) // IETF protocol assignments, ORCHID, Teredo…
                || (s[0] == 0x0064 && s[1] == 0xff9b) // NAT64 well-known prefix (maps to v4)
                || s[0] == 0) // ::/8 (v4-compatible, etc.)
        }
    }
}

impl WebPushPusher {
    pub fn new(cfg: WebPushConfig, vapid: SigningKey) -> anyhow::Result<Self> {
        Self::build(cfg, vapid, false)
    }

    /// Tests: endpoints may be `http://127.0.0.1:…`.
    #[doc(hidden)]
    pub fn new_allowing_local(cfg: WebPushConfig, vapid: SigningKey) -> anyhow::Result<Self> {
        Self::build(cfg, vapid, true)
    }

    fn build(cfg: WebPushConfig, vapid: SigningKey, allow_local: bool) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .use_preconfigured_tls(crate::apns::tls_config()?)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10))
            .pool_idle_timeout(Duration::from_secs(120))
            .build()?;
        let vapid_pub = vapid_public(&vapid);
        Ok(Self { cfg, vapid, vapid_pub, http, jwts: Mutex::new(HashMap::new()), allow_local })
    }

    pub fn public_key(&self) -> &str {
        &self.vapid_pub
    }

    fn host_allowed(&self, host: &str) -> bool {
        match &self.cfg.hosts {
            None => true,
            Some(hosts) => hosts.iter().any(|h| {
                let h = h.trim_start_matches('.').to_ascii_lowercase();
                host == h || host.ends_with(&format!(".{h}"))
            }),
        }
    }

    /// Parse and vet the endpoint: scheme, allowlist, and every address it resolves to.
    /// `Err(true)`: refuse for good (bad token). `Err(false)`: a passing failure.
    async fn vet(&self, endpoint: &str) -> Result<(reqwest::Url, String), bool> {
        let url = reqwest::Url::parse(endpoint).map_err(|_| true)?;
        let local_ok = self.allow_local && url.scheme() == "http";
        if !(url.scheme() == "https" || local_ok) || url.username() != "" || url.password().is_some() {
            return Err(true);
        }
        let host = url.host_str().ok_or(true)?.to_ascii_lowercase();
        if !self.host_allowed(&host) {
            return Err(true);
        }
        let port = url.port_or_known_default().ok_or(true)?;
        if local_ok {
            return Ok((url.clone(), origin(&url)));
        }
        if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
            return if is_public_ip(ip) { Ok((url.clone(), origin(&url))) } else { Err(true) };
        }
        let addrs: Vec<_> = tokio::net::lookup_host((host.as_str(), port))
            .await
            .map_err(|_| true)?
            .collect();
        if addrs.is_empty() || addrs.iter().any(|a| !is_public_ip(a.ip())) {
            return Err(true);
        }
        Ok((url.clone(), origin(&url)))
    }

    fn authorization(&self, aud: &str) -> String {
        let mut g = self.jwts.lock().expect("vapid lock");
        let now = Instant::now();
        g.retain(|_, (_, at)| now.duration_since(*at) < VAPID_REUSE);
        let t = match g.get(aud) {
            Some((t, _)) => t.clone(),
            None => {
                let exp = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0)
                    + VAPID_EXP.as_secs();
                let t = vapid_token(&self.vapid, aud, exp, self.cfg.contact.as_deref());
                g.insert(aud.to_owned(), (t.clone(), now));
                t
            }
        };
        format!("vapid t={t}, k={}", self.vapid_pub)
    }
}

/// `scheme://host[:port]` of an endpoint: the VAPID audience.
fn origin(url: &reqwest::Url) -> String {
    let mut o = format!("{}://{}", url.scheme(), url.host_str().unwrap_or_default());
    if let Some(p) = url.port() {
        o.push_str(&format!(":{p}"));
    }
    o
}

#[async_trait]
impl Pusher for WebPushPusher {
    async fn push(&self, push: Push) -> PushOutcome {
        let PushAddress::WebPush { endpoint, p256dh, auth } = &push.address else {
            return PushOutcome::Failed(format!("webpush: not a Web Push address ({})", push.address.kind()));
        };
        let (url, aud) = match self.vet(endpoint).await {
            Ok(v) => v,
            Err(true) => return PushOutcome::BadToken,
            Err(false) => return PushOutcome::Failed("webpush: endpoint not vetted".into()),
        };
        let body = serde_json::Value::Object(fields(&push)).to_string();
        let sealed = match encrypt(p256dh, auth, body.as_bytes()) {
            Ok(s) => s,
            Err(e) => return PushOutcome::Failed(format!("webpush seal: {e}")),
        };
        let mut req = self
            .http
            .post(url)
            .header("authorization", self.authorization(&aud))
            .header("content-encoding", "aes128gcm")
            .header("content-type", "application/octet-stream")
            .header("ttl", TTL_SECS.to_string())
            .header("urgency", "high");
        if push.collapse {
            req = req.header("topic", COLLAPSE_TOPIC);
        }
        let resp = match req.body(sealed).send().await {
            Ok(r) => r,
            // The error text would name the endpoint (SPEC §8.9: nothing about addresses is
            // logged).
            Err(e) => return PushOutcome::Failed(format!("webpush request: {}", e.without_url())),
        };
        match resp.status().as_u16() {
            200..=299 => PushOutcome::Sent,
            404 | 410 => PushOutcome::Gone,
            // Refused outright: not a push resource, or a server that won't take our VAPID
            // key. The device has to register again either way.
            400 | 401 | 403 | 413 => PushOutcome::BadToken,
            s => PushOutcome::Failed(format!("webpush {s}")),
        }
    }
}

/// The relay's VAPID key from its 32-byte seed (the key file's `vapid`).
pub fn vapid_key(seed: &[u8; 32]) -> anyhow::Result<SigningKey> {
    SigningKey::from_slice(seed).map_err(|_| anyhow::anyhow!("VAPID seed is not a P-256 scalar"))
}

/// A fresh VAPID seed.
pub fn new_vapid_seed() -> [u8; 32] {
    random_secret().to_bytes().into()
}

pub type SharedPusher = Arc<dyn Pusher>;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use p256::ecdsa::VerifyingKey;
    use p256::ecdsa::signature::Verifier;

    /// The recipient side of RFC 8291 (what the UnifiedPush connector does on the phone).
    pub(crate) fn decrypt(ua_secret: &p256::SecretKey, auth: &[u8], body: &[u8]) -> Vec<u8> {
        assert!(body.len() > HEADER_LEN);
        let salt = &body[..16];
        let rs = u32::from_be_bytes(body[16..20].try_into().unwrap());
        assert_eq!(rs, RECORD_SIZE);
        assert_eq!(body[20] as usize, WEBPUSH_P256DH_LEN);
        let as_public = &body[21..21 + WEBPUSH_P256DH_LEN];
        let ct = &body[HEADER_LEN..];
        let their = p256::PublicKey::from_sec1_bytes(as_public).unwrap();
        let shared = ua_secret.diffie_hellman(&their);
        let ua_public = ua_secret.public_key().to_sec1_point(false);
        let mut key_info = b"WebPush: info\0".to_vec();
        key_info.extend_from_slice(ua_public.as_bytes());
        key_info.extend_from_slice(as_public);
        let mut ikm = [0u8; 32];
        hkdf::Hkdf::<Sha256>::new(Some(auth), shared.raw_secret_bytes())
            .expand(&key_info, &mut ikm)
            .unwrap();
        let prk = hkdf::Hkdf::<Sha256>::new(Some(salt), &ikm);
        let mut cek = [0u8; 16];
        prk.expand(b"Content-Encoding: aes128gcm\0", &mut cek).unwrap();
        let mut nonce = [0u8; 12];
        prk.expand(b"Content-Encoding: nonce\0", &mut nonce).unwrap();
        let mut pt = Aes128Gcm::new((&cek).into())
            .decrypt(Nonce::from_slice(&nonce), Payload { msg: ct, aad: &[] })
            .unwrap();
        // Strip the delimiter and padding.
        while pt.last() == Some(&0) {
            pt.pop();
        }
        assert_eq!(pt.pop(), Some(2), "last-record delimiter");
        pt
    }

    pub(crate) fn recipient() -> (p256::SecretKey, Vec<u8>, Vec<u8>) {
        let sk = random_secret();
        let pk = sk.public_key().to_sec1_point(false).as_bytes().to_vec();
        let mut auth = vec![0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut auth);
        (sk, pk, auth)
    }

    #[test]
    fn encrypt_round_trip() {
        let (sk, pk, auth) = recipient();
        let body = encrypt(&pk, &auth, b"{\"n\":3}").unwrap();
        assert!(body.len() <= MAX_MESSAGE_LEN);
        assert_eq!(decrypt(&sk, &auth, &body), b"{\"n\":3}");
        // Wrong auth secret: fails to open.
        let mut wrong = auth.clone();
        wrong[0] ^= 1;
        let r = std::panic::catch_unwind(|| decrypt(&sk, &wrong, &body));
        assert!(r.is_err());
    }

    /// RFC 8291 appendix A: the published example, byte for byte.
    #[test]
    fn rfc8291_test_vector() {
        let ua_private = b64::decode("q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94").unwrap();
        let ua_public = b64::decode("BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4").unwrap();
        let auth = b64::decode("BTBZMqHH6r4Tts7J_aSIgg").unwrap();
        let salt = b64::decode("DGv6ra1nlYgDCS1FRnbzlw").unwrap();
        let as_private = b64::decode("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw").unwrap();
        let as_public = b64::decode("BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8").unwrap();
        let expected = b64::decode("DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN").unwrap();
        let as_sk = p256::SecretKey::from_slice(&as_private).unwrap();
        assert_eq!(as_sk.public_key().to_sec1_point(false).as_bytes(), &as_public[..]);
        let salt: [u8; 16] = salt.try_into().unwrap();
        let body = encrypt_with(&ua_public, &auth, b"When I grow up, I want to be a watermelon", &salt, &as_public, |their| {
            as_sk.diffie_hellman(their).raw_secret_bytes().to_vec()
        })
        .unwrap();
        assert_eq!(body, expected);
        let ua_sk = p256::SecretKey::from_slice(&ua_private).unwrap();
        assert_eq!(decrypt(&ua_sk, &auth, &body), b"When I grow up, I want to be a watermelon");
    }

    #[test]
    fn vapid_token_verifies_and_names_the_origin() {
        let key = SigningKey::from_slice(&[0x42; 32]).unwrap();
        let t = vapid_token(&key, "https://ntfy.sh", 1_700_000_000, Some("mailto:ops@example"));
        let parts: Vec<&str> = t.split('.').collect();
        assert_eq!(parts.len(), 3);
        let header: serde_json::Value = serde_json::from_slice(&b64::decode(parts[0]).unwrap()).unwrap();
        assert_eq!(header["alg"], "ES256");
        let claims: serde_json::Value = serde_json::from_slice(&b64::decode(parts[1]).unwrap()).unwrap();
        assert_eq!(claims["aud"], "https://ntfy.sh");
        assert_eq!(claims["sub"], "mailto:ops@example");
        let sig = Signature::from_slice(&b64::decode(parts[2]).unwrap()).unwrap();
        VerifyingKey::from(&key)
            .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig)
            .unwrap();
        assert_eq!(b64::decode(&vapid_public(&key)).unwrap().len(), 65);
    }

    #[test]
    fn public_ip_policy() {
        for bad in ["127.0.0.1", "10.1.2.3", "192.168.0.1", "172.16.5.5", "169.254.169.254", "100.64.0.1", "0.0.0.0", "224.0.0.1", "::1", "fe80::1", "fd00::1", "::ffff:10.0.0.1", "64:ff9b::a00:1", "::"] {
            assert!(!is_public_ip(bad.parse().unwrap()), "{bad}");
        }
        for ok in ["1.1.1.1", "8.8.8.8", "140.82.112.3", "2606:4700:4700::1111", "2a00:1450:4001:80b::200e"] {
            assert!(is_public_ip(ok.parse().unwrap()), "{ok}");
        }
    }

    fn pusher(hosts: Option<Vec<String>>, local: bool) -> WebPushPusher {
        let key = SigningKey::from_slice(&[0x42; 32]).unwrap();
        let cfg = WebPushConfig { contact: None, hosts };
        if local { WebPushPusher::new_allowing_local(cfg, key).unwrap() } else { WebPushPusher::new(cfg, key).unwrap() }
    }

    fn push_to(endpoint: &str, pk: &[u8], auth: &[u8], collapse: bool) -> Push {
        Push {
            address: PushAddress::WebPush { endpoint: endpoint.into(), p256dh: pk.to_vec(), auth: auth.to_vec() },
            preview: (!collapse).then(|| vec![1, 2, 3]),
            collapse,
            folded: if collapse { 3 } else { 1 },
            paused: false,
        }
    }

    /// Endpoints the relay must never connect to come back as bad tokens before any
    /// request is made.
    #[tokio::test]
    async fn refuses_private_plain_and_unlisted_endpoints() {
        let (_, pk, auth) = recipient();
        let p = pusher(None, false);
        for bad in [
            "http://ntfy.sh/up123",
            "https://127.0.0.1/up123",
            "https://10.0.0.5:8443/up",
            "https://[::1]/up",
            "https://169.254.169.254/latest/meta-data",
            "https://user:pw@ntfy.sh/up",
            "ftp://ntfy.sh/up",
            "https://localhost/up",
        ] {
            assert_eq!(p.push(push_to(bad, &pk, &auth, true)).await, PushOutcome::BadToken, "{bad}");
        }
        let listed = pusher(Some(vec!["ntfy.sh".into()]), false);
        assert_eq!(listed.push(push_to("https://push.example.org/up", &pk, &auth, true)).await, PushOutcome::BadToken);
        assert!(listed.host_allowed("up.ntfy.sh"));
        assert!(listed.host_allowed("ntfy.sh"));
        assert!(!listed.host_allowed("notntfy.sh"));
    }

    /// A fake push server: checks the headers, decrypts the body, answers by path.
    #[tokio::test]
    async fn posts_encrypted_bodies_with_vapid() {
        use axum::extract::Path as AxPath;
        use axum::http::{HeaderMap, StatusCode};
        use std::sync::atomic::{AtomicUsize, Ordering};

        let (sk, pk, auth) = recipient();
        let got = Arc::new(Mutex::new(Vec::<(HeaderMap, Vec<u8>)>::new()));
        let calls = Arc::new(AtomicUsize::new(0));
        let (g2, c2) = (got.clone(), calls.clone());
        let app = axum::Router::new().route(
            "/up/{id}",
            axum::routing::post(move |AxPath(id): AxPath<String>, h: HeaderMap, body: axum::body::Bytes| {
                let (got, calls) = (g2.clone(), c2.clone());
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    got.lock().unwrap().push((h, body.to_vec()));
                    match id.as_str() {
                        "ok" => StatusCode::CREATED,
                        "gone" => StatusCode::GONE,
                        "nope" => StatusCode::FORBIDDEN,
                        _ => StatusCode::INTERNAL_SERVER_ERROR,
                    }
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let base = format!("http://{addr}/up");
        let p = pusher(None, true);

        assert_eq!(p.push(push_to(&format!("{base}/ok"), &pk, &auth, true)).await, PushOutcome::Sent);
        assert_eq!(p.push(push_to(&format!("{base}/ok"), &pk, &auth, false)).await, PushOutcome::Sent);
        assert_eq!(p.push(push_to(&format!("{base}/gone"), &pk, &auth, true)).await, PushOutcome::Gone);
        assert_eq!(p.push(push_to(&format!("{base}/nope"), &pk, &auth, true)).await, PushOutcome::BadToken);
        assert!(matches!(p.push(push_to(&format!("{base}/down"), &pk, &auth, true)).await, PushOutcome::Failed(_)));
        assert_eq!(calls.load(Ordering::SeqCst), 5);

        let got = got.lock().unwrap();
        let (h, body) = &got[0];
        assert_eq!(h["content-encoding"], "aes128gcm");
        assert_eq!(h["ttl"], "3600");
        assert_eq!(h["urgency"], "high");
        assert_eq!(h["topic"], COLLAPSE_TOPIC);
        let authz = h["authorization"].to_str().unwrap();
        assert!(authz.starts_with("vapid t="), "{authz}");
        assert!(authz.contains(&format!(", k={}", p.public_key())), "{authz}");
        let folded: serde_json::Value = serde_json::from_slice(&decrypt(&sk, &auth, body)).unwrap();
        assert_eq!(folded["n"], 3);
        assert!(folded.get("p").is_none());
        let (h, body) = &got[1];
        assert!(h.get("topic").is_none(), "preview pushes don't collapse");
        let preview: serde_json::Value = serde_json::from_slice(&decrypt(&sk, &auth, body)).unwrap();
        assert_eq!(preview["p"], "AQID");
        // One VAPID token per origin, reused.
        let a = got[0].0["authorization"].to_str().unwrap();
        let b = got[1].0["authorization"].to_str().unwrap();
        assert_eq!(a, b);
        // The token's audience is the endpoint's origin.
        let t = a.strip_prefix("vapid t=").unwrap().split(',').next().unwrap();
        let claims: serde_json::Value = serde_json::from_slice(&b64::decode(t.split('.').nth(1).unwrap()).unwrap()).unwrap();
        assert_eq!(claims["aud"], format!("http://{addr}"));
    }

    /// A push with the largest preview still fits one record and one UnifiedPush message.
    #[test]
    fn largest_push_fits_one_message() {
        let (_, pk, auth) = recipient();
        let push = Push {
            address: PushAddress::WebPush { endpoint: "https://x".into(), p256dh: pk.clone(), auth: auth.clone() },
            preview: Some(vec![7; rainshadow_proto::wake::MAX_PREVIEW_LEN]),
            collapse: false,
            folded: 1,
            paused: true,
        };
        let body = serde_json::Value::Object(fields(&push)).to_string();
        let sealed = encrypt(&pk, &auth, body.as_bytes()).unwrap();
        assert!(sealed.len() <= MAX_MESSAGE_LEN, "{}", sealed.len());
    }
}
