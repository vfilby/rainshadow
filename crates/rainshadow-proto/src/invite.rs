//! `rainshadow://` network invite links (SPEC.md §7).
//!
//! `rainshadow://<host>[:<port>]/join?v=2&tls=<0|1>&tok=<write-token>&s=<invite-secret>&fp=<inviter-fp>`
//!
//! * `v`   – [`crate::CLIENT_PROTOCOL`]; links from other versions are refused with a clear error
//! * `tls=1` → server base URL `https://host[:port]`, `tls=0` → `http://…`
//! * `tok` – the server's write token (POC auth stub; `[A-Za-z0-9_-]+`)
//! * `s`   – 32-byte invite secret, base64url; derives the invite mailbox + seal key
//! * `fp`  – 16-byte fingerprint of the inviter's network signature key, base64url; the
//!   joiner checks that the Welcome's adder matches it (SPEC §7.2)
//!
//! The link is a bearer capability: anyone holding it can request to join until the
//! inviter's client marks it used up.

use crate::ids::{Fingerprint, Secret32};
use crate::{ProtoError, Result};

pub const SCHEME: &str = "rainshadow://";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InviteLink {
    /// `host` or `host:port`.
    pub authority: String,
    pub tls: bool,
    pub write_token: String,
    pub invite_secret: Secret32,
    pub inviter_fp: Fingerprint,
}

fn token_ok(t: &str) -> bool {
    !t.is_empty()
        && t.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn authority_ok(a: &str) -> bool {
    !a.is_empty()
        && a.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-.:[]".contains(&b))
}

impl InviteLink {
    /// Base URL for HTTP requests, e.g. `http://127.0.0.1:7878` (no trailing slash).
    pub fn server_url(&self) -> String {
        format!(
            "{}://{}",
            if self.tls { "https" } else { "http" },
            self.authority
        )
    }

    /// Build from a server base URL (`http(s)://host[:port]`, trailing slash allowed).
    pub fn new(
        server_url: &str,
        write_token: &str,
        invite_secret: Secret32,
        inviter_fp: Fingerprint,
    ) -> Result<Self> {
        let (tls, rest) = if let Some(r) = server_url.strip_prefix("https://") {
            (true, r)
        } else if let Some(r) = server_url.strip_prefix("http://") {
            (false, r)
        } else {
            return Err(ProtoError::Invite("server url must be http(s)://".into()));
        };
        let authority = rest.trim_end_matches('/').to_string();
        if !authority_ok(&authority) {
            return Err(ProtoError::Invite("bad server authority".into()));
        }
        if !token_ok(write_token) {
            return Err(ProtoError::Invite("bad write token".into()));
        }
        Ok(Self {
            authority,
            tls,
            write_token: write_token.to_string(),
            invite_secret,
            inviter_fp,
        })
    }

    pub fn to_url(&self) -> String {
        format!(
            "{SCHEME}{}/join?v={}&tls={}&tok={}&s={}&fp={}",
            self.authority,
            crate::CLIENT_PROTOCOL,
            if self.tls { 1 } else { 0 },
            self.write_token,
            self.invite_secret.to_b64(),
            self.inviter_fp.to_b64()
        )
    }

    pub fn parse(s: &str) -> Result<Self> {
        let bad = |m: &str| ProtoError::Invite(m.to_string());
        let rest = s.trim().strip_prefix(SCHEME).ok_or_else(|| bad("not rainshadow://"))?;
        let (authority, query) = rest
            .split_once("/join?")
            .ok_or_else(|| bad("missing /join?"))?;
        if !authority_ok(authority) {
            return Err(bad("bad authority"));
        }
        let (mut v, mut tls, mut tok, mut sec, mut fp) = (None, None, None, None, None);
        for kv in query.split('&') {
            let (k, val) = kv.split_once('=').ok_or_else(|| bad("bad query"))?;
            match k {
                "v" => v = Some(val),
                "tls" => tls = Some(val),
                "tok" => tok = Some(val),
                "s" => sec = Some(val),
                "fp" => fp = Some(val),
                _ => {} // forward compatible
            }
        }
        let want = crate::CLIENT_PROTOCOL.to_string();
        match v {
            Some(v) if v == want => {}
            Some(v) if v.parse::<u32>().is_ok_and(|n| n < crate::CLIENT_PROTOCOL) => {
                return Err(ProtoError::Invite(format!(
                    "this link is from an older rainshadow (protocol v{v}; this one speaks \
                     v{want}); ask for a new link from an up-to-date client"
                )));
            }
            Some(v) if v.parse::<u32>().is_ok() => {
                return Err(ProtoError::Invite(format!(
                    "this link is from a newer rainshadow (protocol v{v}; this one speaks \
                     v{want}); update this client"
                )));
            }
            _ => return Err(bad("unsupported version")),
        }
        let tls = match tls {
            Some("1") => true,
            Some("0") => false,
            _ => return Err(bad("bad tls flag")),
        };
        let tok = tok.ok_or_else(|| bad("missing tok"))?;
        if !token_ok(tok) {
            return Err(bad("bad tok"));
        }
        Ok(Self {
            authority: authority.to_string(),
            tls,
            write_token: tok.to_string(),
            invite_secret: Secret32::from_b64(sec.ok_or_else(|| bad("missing s"))?)
                .map_err(|_| bad("bad s"))?,
            inviter_fp: Fingerprint::from_b64(fp.ok_or_else(|| bad("missing fp"))?)
                .map_err(|_| bad("bad fp"))?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let l = InviteLink::new(
            "http://127.0.0.1:7878/",
            "tok_EN-1",
            Secret32::random(),
            Fingerprint::random(),
        )
        .unwrap();
        let u = l.to_url();
        assert!(u.starts_with("rainshadow://127.0.0.1:7878/join?v=2&tls=0&tok=tok_EN-1&s="));
        let p = InviteLink::parse(&u).unwrap();
        assert_eq!(p, l);
        assert_eq!(p.server_url(), "http://127.0.0.1:7878");
    }

    #[test]
    fn rejects_garbage() {
        assert!(InviteLink::parse("https://x/join?v=0").is_err());
        assert!(InviteLink::parse("rainshadow://x/join?v=0&tls=0&tok=a&s=a&fp=a").is_err());
        assert!(InviteLink::new("ftp://x", "t", Secret32::random(), Fingerprint::random()).is_err());
    }

    #[test]
    fn other_versions_say_so() {
        let l = InviteLink::new("http://h:1", "t", Secret32::random(), Fingerprint::random())
            .unwrap()
            .to_url();
        let old = l.replace("v=2", "v=1");
        let e = InviteLink::parse(&old).unwrap_err().to_string();
        assert!(e.contains("older rainshadow") && e.contains("v1"), "{e}");
        let new = l.replace("v=2", "v=3");
        let e = InviteLink::parse(&new).unwrap_err().to_string();
        assert!(e.contains("newer rainshadow"), "{e}");
    }
}
