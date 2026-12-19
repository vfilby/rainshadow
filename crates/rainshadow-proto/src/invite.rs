//! `rainshadow://` links (SPEC.md §7): network invites and network creation.
//!
//! Invite: `rainshadow://<host>[:<port>]/join?v=3&tls=<0|1>&s=<invite-secret>&fp=<inviter-fp>`
//!
//! * `v`   – [`crate::CLIENT_PROTOCOL`]; links from other versions are refused with a clear error
//! * `tls=1` → server base URL `https://host[:port]`, `tls=0` → `http://…`
//! * `s`   – 32-byte invite secret, base64url; derives the invite mailbox, its seal key and
//!   the invite key that may append to it (and nothing else)
//! * `fp`  – 16-byte fingerprint of the inviter's network signature key, base64url; the
//!   joiner checks that the Welcome's adder matches it (SPEC §7.2)
//!
//! The link is a bearer capability: anyone holding it can request to join until the
//! inviter's client marks it used up (and revokes its key on the server) or it expires.
//!
//! Creation: `rainshadow://<host>[:<port>]/create?v=3&tls=<0|1>&t=<ticket>`, minted by the
//! server owner (`rainshadow-server ticket`); single use (SPEC §7.1).
//!
//! Device: `rainshadow://<host>[:<port>]/device?v=3&tls=<0|1>&s=<secret>&fp=<device-fp>&m=<member>`,
//! made by one of my devices to add another device to my identity on one network
//! (SPEC §3.2). Like an invite, but `fp` is the linking device and `m` the member ID the new
//! device takes. Single use, short-lived.
//!
//! Recover: `rainshadow://<host>[:<port>]/recover?v=3&tls=<0|1>&s=<secret>&fp=<issuer-fp>&m=<member>`,
//! made by any member for a member who lost every device (SPEC §3.3). Like an invite, but
//! the joiner takes the existing member ID `m` and must prove it holds `m`'s recovery key.

use crate::ids::{Fingerprint, MemberId, Secret32};
use crate::{ProtoError, Result};

pub const SCHEME: &str = "rainshadow://";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InviteLink {
    /// `host` or `host:port`.
    pub authority: String,
    pub tls: bool,
    pub invite_secret: Secret32,
    pub inviter_fp: Fingerprint,
}

/// A device link (SPEC §3.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceLink {
    pub authority: String,
    pub tls: bool,
    pub secret: Secret32,
    /// The linking device's fingerprint: the new device checks the Welcome's sender.
    pub device_fp: Fingerprint,
    /// The identity the new device joins as.
    pub member: MemberId,
}

/// A recovery link (SPEC §3.3): issued by any member for a member who lost every device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoverLink {
    pub authority: String,
    pub tls: bool,
    pub secret: Secret32,
    /// The issuing member's device: the recovering device checks the Welcome's sender.
    pub issuer_fp: Fingerprint,
    /// The identity being recovered.
    pub member: MemberId,
}

/// A network creation link carrying a server ticket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateLink {
    pub authority: String,
    pub tls: bool,
    pub ticket: String,
}

/// Tickets are what `rainshadow-server ticket` prints: base64url, at most 128 characters.
pub fn ticket_ok(t: &str) -> bool {
    !t.is_empty()
        && t.len() <= 128
        && t.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn authority_ok(a: &str) -> bool {
    !a.is_empty()
        && a.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-.:[]".contains(&b))
}

/// True if `authority` (`host[:port]`) names this machine: `localhost`, `127.0.0.0/8` or
/// `[::1]`. Plain HTTP is only acceptable there, where nothing crosses a network (SPEC §6.6).
pub fn is_loopback_authority(authority: &str) -> bool {
    let host = if let Some(rest) = authority.strip_prefix('[') {
        match rest.split_once(']') {
            // Only a port may follow the bracket: `[::1]evil.com` is not loopback.
            Some((h, after)) if after.is_empty() || after.starts_with(':') => h,
            _ => return false,
        }
    } else {
        authority.rsplit_once(':').map_or(authority, |(h, _)| h)
    };
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// `http(s)://host[:port]` → whether it is TLS and whether it is loopback.
pub fn server_url_security(server_url: &str) -> Result<(bool, bool)> {
    let (tls, authority) = split_server_url(server_url)?;
    Ok((tls, is_loopback_authority(&authority)))
}

fn server_url(tls: bool, authority: &str) -> String {
    format!("{}://{}", if tls { "https" } else { "http" }, authority)
}

/// `http(s)://host[:port]` (trailing slash allowed) → (tls, authority).
fn split_server_url(server_url: &str) -> Result<(bool, String)> {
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
    Ok((tls, authority))
}

/// `rainshadow://<authority>/<path>?<query>` → (authority, key/value pairs), checking `v`.
fn parse_link<'a>(s: &'a str, path: &str) -> Result<(&'a str, Vec<(&'a str, &'a str)>)> {
    let bad = |m: &str| ProtoError::Invite(m.to_string());
    let rest = s.trim().strip_prefix(SCHEME).ok_or_else(|| bad("not rainshadow://"))?;
    let (authority, query) = rest
        .split_once(&format!("/{path}?"))
        .ok_or_else(|| bad(&format!("missing /{path}?")))?;
    if !authority_ok(authority) {
        return Err(bad("bad authority"));
    }
    let mut kvs = Vec::new();
    for kv in query.split('&') {
        kvs.push(kv.split_once('=').ok_or_else(|| bad("bad query"))?);
    }
    let want = crate::CLIENT_PROTOCOL.to_string();
    match get(&kvs, "v") {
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
    Ok((authority, kvs))
}

fn get<'a>(kvs: &[(&'a str, &'a str)], k: &str) -> Option<&'a str> {
    kvs.iter().find(|(x, _)| *x == k).map(|(_, v)| *v)
}

fn tls_flag(kvs: &[(&str, &str)]) -> Result<bool> {
    match get(kvs, "tls") {
        Some("1") => Ok(true),
        Some("0") => Ok(false),
        _ => Err(ProtoError::Invite("bad tls flag".into())),
    }
}

impl InviteLink {
    /// Base URL for HTTP requests, e.g. `http://127.0.0.1:7878` (no trailing slash).
    pub fn server_url(&self) -> String {
        server_url(self.tls, &self.authority)
    }

    /// Build from a server base URL (`http(s)://host[:port]`, trailing slash allowed).
    pub fn new(server_url: &str, invite_secret: Secret32, inviter_fp: Fingerprint) -> Result<Self> {
        let (tls, authority) = split_server_url(server_url)?;
        Ok(Self {
            authority,
            tls,
            invite_secret,
            inviter_fp,
        })
    }

    pub fn to_url(&self) -> String {
        format!(
            "{SCHEME}{}/join?v={}&tls={}&s={}&fp={}",
            self.authority,
            crate::CLIENT_PROTOCOL,
            if self.tls { 1 } else { 0 },
            self.invite_secret.to_b64(),
            self.inviter_fp.to_b64()
        )
    }

    pub fn parse(s: &str) -> Result<Self> {
        let bad = |m: &str| ProtoError::Invite(m.to_string());
        if s.trim().strip_prefix(SCHEME).is_some_and(|r| r.contains("/create?")) {
            return Err(bad(
                "that is a creation link (use it to create a network); joining needs an \
                 invite link from someone on the network",
            ));
        }
        if DeviceLink::is_device_link(s) {
            return Err(bad(
                "that is a device link: add this device with /device add <link> instead",
            ));
        }
        if RecoverLink::is_recover_link(s) {
            return Err(bad(
                "that is a recovery link: use it with /network recover <link> <nick> instead",
            ));
        }
        let (authority, kvs) = parse_link(s, "join")?;
        Ok(Self {
            authority: authority.to_string(),
            tls: tls_flag(&kvs)?,
            invite_secret: Secret32::from_b64(get(&kvs, "s").ok_or_else(|| bad("missing s"))?)
                .map_err(|_| bad("bad s"))?,
            inviter_fp: Fingerprint::from_b64(get(&kvs, "fp").ok_or_else(|| bad("missing fp"))?)
                .map_err(|_| bad("bad fp"))?,
        })
    }
}

impl DeviceLink {
    pub fn server_url(&self) -> String {
        server_url(self.tls, &self.authority)
    }

    pub fn new(server_url: &str, secret: Secret32, device_fp: Fingerprint, member: MemberId) -> Result<Self> {
        let (tls, authority) = split_server_url(server_url)?;
        Ok(Self {
            authority,
            tls,
            secret,
            device_fp,
            member,
        })
    }

    pub fn to_url(&self) -> String {
        format!(
            "{SCHEME}{}/device?v={}&tls={}&s={}&fp={}&m={}",
            self.authority,
            crate::CLIENT_PROTOCOL,
            if self.tls { 1 } else { 0 },
            self.secret.to_b64(),
            self.device_fp.to_b64(),
            self.member.to_b64()
        )
    }

    /// True if `s` looks like a device link (so UIs can route a pasted link).
    pub fn is_device_link(s: &str) -> bool {
        s.trim().strip_prefix(SCHEME).is_some_and(|r| r.contains("/device?"))
    }

    pub fn parse(s: &str) -> Result<Self> {
        let bad = |m: &str| ProtoError::Invite(m.to_string());
        if !Self::is_device_link(s) {
            return Err(bad(
                "that is not a device link (make one with /device link on a device that is \
                 already on the network)",
            ));
        }
        let (authority, kvs) = parse_link(s, "device")?;
        Ok(Self {
            authority: authority.to_string(),
            tls: tls_flag(&kvs)?,
            secret: Secret32::from_b64(get(&kvs, "s").ok_or_else(|| bad("missing s"))?)
                .map_err(|_| bad("bad s"))?,
            device_fp: Fingerprint::from_b64(get(&kvs, "fp").ok_or_else(|| bad("missing fp"))?)
                .map_err(|_| bad("bad fp"))?,
            member: MemberId::from_b64(get(&kvs, "m").ok_or_else(|| bad("missing m"))?)
                .map_err(|_| bad("bad m"))?,
        })
    }
}

impl RecoverLink {
    pub fn server_url(&self) -> String {
        server_url(self.tls, &self.authority)
    }

    pub fn new(server_url: &str, secret: Secret32, issuer_fp: Fingerprint, member: MemberId) -> Result<Self> {
        let (tls, authority) = split_server_url(server_url)?;
        Ok(Self {
            authority,
            tls,
            secret,
            issuer_fp,
            member,
        })
    }

    pub fn to_url(&self) -> String {
        format!(
            "{SCHEME}{}/recover?v={}&tls={}&s={}&fp={}&m={}",
            self.authority,
            crate::CLIENT_PROTOCOL,
            if self.tls { 1 } else { 0 },
            self.secret.to_b64(),
            self.issuer_fp.to_b64(),
            self.member.to_b64()
        )
    }

    /// True if `s` looks like a recovery link (so UIs can route a pasted link).
    pub fn is_recover_link(s: &str) -> bool {
        s.trim().strip_prefix(SCHEME).is_some_and(|r| r.contains("/recover?"))
    }

    pub fn parse(s: &str) -> Result<Self> {
        let bad = |m: &str| ProtoError::Invite(m.to_string());
        if !Self::is_recover_link(s) {
            return Err(bad(
                "that is not a recovery link (ask someone on the network for one with \
                 /recovery link <your nick>)",
            ));
        }
        let (authority, kvs) = parse_link(s, "recover")?;
        Ok(Self {
            authority: authority.to_string(),
            tls: tls_flag(&kvs)?,
            secret: Secret32::from_b64(get(&kvs, "s").ok_or_else(|| bad("missing s"))?)
                .map_err(|_| bad("bad s"))?,
            issuer_fp: Fingerprint::from_b64(get(&kvs, "fp").ok_or_else(|| bad("missing fp"))?)
                .map_err(|_| bad("bad fp"))?,
            member: MemberId::from_b64(get(&kvs, "m").ok_or_else(|| bad("missing m"))?)
                .map_err(|_| bad("bad m"))?,
        })
    }
}

impl CreateLink {
    pub fn server_url(&self) -> String {
        server_url(self.tls, &self.authority)
    }

    pub fn new(server_url: &str, ticket: &str) -> Result<Self> {
        let (tls, authority) = split_server_url(server_url)?;
        if !ticket_ok(ticket) {
            return Err(ProtoError::Invite("bad ticket".into()));
        }
        Ok(Self {
            authority,
            tls,
            ticket: ticket.to_string(),
        })
    }

    pub fn to_url(&self) -> String {
        format!(
            "{SCHEME}{}/create?v={}&tls={}&t={}",
            self.authority,
            crate::CLIENT_PROTOCOL,
            if self.tls { 1 } else { 0 },
            self.ticket
        )
    }

    pub fn parse(s: &str) -> Result<Self> {
        let bad = |m: &str| ProtoError::Invite(m.to_string());
        if s.trim().strip_prefix(SCHEME).is_some_and(|r| r.contains("/join?")) {
            return Err(bad(
                "that is an invite link (use it to join a network); creating a network needs \
                 a creation link from the server's owner",
            ));
        }
        let (authority, kvs) = parse_link(s, "create")?;
        let t = get(&kvs, "t").ok_or_else(|| bad("missing t"))?;
        if !ticket_ok(t) {
            return Err(bad("bad ticket"));
        }
        Ok(Self {
            authority: authority.to_string(),
            tls: tls_flag(&kvs)?,
            ticket: t.to_string(),
        })
    }
}

/// Digits in a device link confirmation code.
/// A hook link (SPEC §8.12): what a sealer (the `rainshadow-hook` CLI, a GitHub Action, a
/// small service) needs to deliver into one channel's webhook.
///
/// `rainshadow://<host>[:<port>]/hook?v=3&tls=<0|1>&id=<hook id>&r=<root pk>&t=<token>&a=<attest seed>`
///
/// * `id` – the 16-byte hook ID, `hook::hook_id(r)`;
/// * `r`  – the hook's root public key: the sealer's trust anchor for the pointer's key chain,
///   so the server can't hand it a key of its own (SPEC §8.12);
/// * `t`  – the 32-byte hook token: the bearer the server checks on `/v2/hook` routes;
/// * `a`  – the 32-byte attestation seed: signs what the sealer sealed and to which key,
///   for the members; the server never sees it.
///
/// Whoever holds the link can post into the channel (and, with `a`, post attested
/// entries). Any member can delete the hook; the creator keeps the root key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HookLink {
    pub authority: String,
    pub tls: bool,
    pub hook_id: crate::hook::HookId,
    pub root: [u8; 32],
    pub token: Secret32,
    pub attest: Secret32,
}

impl HookLink {
    pub fn server_url(&self) -> String {
        server_url(self.tls, &self.authority)
    }

    pub fn new(server_url: &str, root: [u8; 32], token: Secret32, attest: Secret32) -> Result<Self> {
        let (tls, authority) = split_server_url(server_url)?;
        Ok(Self {
            authority,
            tls,
            hook_id: crate::hook::hook_id(&root),
            root,
            token,
            attest,
        })
    }

    pub fn to_url(&self) -> String {
        format!(
            "{SCHEME}{}/hook?v={}&tls={}&id={}&r={}&t={}&a={}",
            self.authority,
            crate::CLIENT_PROTOCOL,
            if self.tls { 1 } else { 0 },
            crate::b64::encode(&self.hook_id),
            crate::b64::encode(&self.root),
            self.token.to_b64(),
            self.attest.to_b64()
        )
    }

    pub fn is_hook_link(s: &str) -> bool {
        s.trim().strip_prefix(SCHEME).is_some_and(|r| r.contains("/hook?"))
    }

    pub fn parse(s: &str) -> Result<Self> {
        let bad = |m: &str| ProtoError::Invite(m.to_string());
        if !Self::is_hook_link(s) {
            return Err(bad("that is not a hook link (make one with /hook add in a channel)"));
        }
        let (authority, kvs) = parse_link(s, "hook")?;
        let root: [u8; 32] = crate::b64::decode_array(get(&kvs, "r").ok_or_else(|| bad("missing r"))?)
            .map_err(|_| bad("bad r"))?;
        let hook_id: [u8; 16] = crate::b64::decode_array(get(&kvs, "id").ok_or_else(|| bad("missing id"))?)
            .map_err(|_| bad("bad id"))?;
        if hook_id != crate::hook::hook_id(&root) {
            return Err(bad("the hook ID doesn't match the root key"));
        }
        Ok(Self {
            authority: authority.to_string(),
            tls: tls_flag(&kvs)?,
            hook_id,
            root,
            token: Secret32::from_b64(get(&kvs, "t").ok_or_else(|| bad("missing t"))?).map_err(|_| bad("bad t"))?,
            attest: Secret32::from_b64(get(&kvs, "a").ok_or_else(|| bad("missing a"))?).map_err(|_| bad("bad a"))?,
        })
    }
}

pub const LINK_CODE_DIGITS: usize = 6;

/// The confirmation code of one device link request (SPEC §3.2): both devices show it,
/// and the linking device admits the new one only once the user types it there. Derived
/// from the whole handshake: the link's secret, the linking device's fingerprint, the new
/// device's signature key (from its request) and the nonce the linking device sent back
/// for that request. The nonce is made after the request arrived, so whoever sends a
/// request is bound to its key before it can know the code, and can't search for a key
/// whose code matches another device's.
pub fn device_link_code(secret: &Secret32, linking_fp: &Fingerprint, new_key: &[u8], nonce: &[u8; 32]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(b"rainshadow/v1/device-link-code\0");
    h.update(secret.0);
    h.update(linking_fp.0);
    h.update((new_key.len() as u32).to_be_bytes());
    h.update(new_key);
    h.update(nonce);
    let d = h.finalize();
    let n = u64::from_be_bytes(d[..8].try_into().expect("8 bytes")) % 10u64.pow(LINK_CODE_DIGITS as u32);
    format!("{n:0width$}", width = LINK_CODE_DIGITS)
}

/// A typed confirmation code with spaces and dashes removed; `None` unless it is
/// [`LINK_CODE_DIGITS`] digits.
pub fn normalize_link_code(s: &str) -> Option<String> {
    let d: String = s.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
    (d.len() == LINK_CODE_DIGITS && d.chars().all(|c| c.is_ascii_digit())).then_some(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_authorities() {
        for a in ["localhost", "LOCALHOST:7878", "127.0.0.1", "127.8.9.1:80", "[::1]", "[::1]:7878"] {
            assert!(is_loopback_authority(a), "{a}");
        }
        for a in [
            "chat.example.org",
            "chat.example.org:443",
            "localhost.example.org",
            "10.0.1.5:7878",
            "192.168.1.2",
            "[fe80::1]:7878",
            "[::1",
            "",
        ] {
            assert!(!is_loopback_authority(a), "{a}");
        }
        assert_eq!(server_url_security("https://chat.example.org").unwrap(), (true, false));
        assert_eq!(server_url_security("http://127.0.0.1:7878/").unwrap(), (false, true));
        assert_eq!(server_url_security("http://10.0.1.5:7878").unwrap(), (false, false));
        assert!(server_url_security("ftp://x").is_err());
    }

    #[test]
    fn roundtrip() {
        let l = InviteLink::new("http://127.0.0.1:7878/", Secret32::random(), Fingerprint::random())
            .unwrap();
        let u = l.to_url();
        assert!(u.starts_with("rainshadow://127.0.0.1:7878/join?v=3&tls=0&s="));
        assert!(!u.contains("tok="));
        let p = InviteLink::parse(&u).unwrap();
        assert_eq!(p, l);
        assert_eq!(p.server_url(), "http://127.0.0.1:7878");
    }

    #[test]
    fn hook_roundtrip() {
        let root = Secret32::random();
        let root_pk = crate::hook::public_key(&root);
        let l = HookLink::new("https://chat.example", root_pk, Secret32::random(), Secret32::random()).unwrap();
        let u = l.to_url();
        assert!(u.starts_with("rainshadow://chat.example/hook?v=3&tls=1&id="), "{u}");
        assert!(HookLink::is_hook_link(&u));
        let p = HookLink::parse(&u).unwrap();
        assert_eq!(p, l);
        assert_eq!(p.hook_id, crate::hook::hook_id(&root_pk));
        assert_eq!(p.server_url(), "https://chat.example");
        // The ID must be the root's: a link whose root was swapped is refused.
        let other = crate::hook::public_key(&Secret32::random());
        let swapped = u.replace(&crate::b64::encode(&root_pk), &crate::b64::encode(&other));
        assert!(HookLink::parse(&swapped).is_err());
        let inv = InviteLink::new("http://h:1", Secret32::random(), Fingerprint::random()).unwrap().to_url();
        assert!(HookLink::parse(&inv).is_err());
        assert!(!HookLink::is_hook_link(&inv));
    }

    #[test]
    fn create_roundtrip() {
        let l = CreateLink::new("https://chat.example:8443", "Tk_9-a").unwrap();
        let u = l.to_url();
        assert_eq!(u, "rainshadow://chat.example:8443/create?v=3&tls=1&t=Tk_9-a");
        let p = CreateLink::parse(&u).unwrap();
        assert_eq!(p, l);
        assert_eq!(p.server_url(), "https://chat.example:8443");
        assert!(CreateLink::new("http://h", "bad ticket").is_err());
        let inv = InviteLink::new("http://h:1", Secret32::random(), Fingerprint::random())
            .unwrap()
            .to_url();
        let e = CreateLink::parse(&inv).unwrap_err().to_string();
        assert!(e.contains("invite link"), "{e}");
        let e = InviteLink::parse(&u).unwrap_err().to_string();
        assert!(e.contains("creation link"), "{e}");
    }

    #[test]
    fn device_roundtrip() {
        let l = DeviceLink::new("https://chat.example", Secret32::random(), Fingerprint::random(), MemberId::random())
            .unwrap();
        let u = l.to_url();
        assert!(u.starts_with("rainshadow://chat.example/device?v=3&tls=1&s="));
        assert_eq!(DeviceLink::parse(&u).unwrap(), l);
        let e = InviteLink::parse(&u).unwrap_err().to_string();
        assert!(e.contains("device link"), "{e}");
        let inv = InviteLink::new("http://h:1", Secret32::random(), Fingerprint::random())
            .unwrap()
            .to_url();
        assert!(DeviceLink::parse(&inv).is_err());
    }

    #[test]
    fn rejects_garbage() {
        assert!(InviteLink::parse("https://x/join?v=0").is_err());
        assert!(InviteLink::parse("rainshadow://x/join?v=0&tls=0&s=a&fp=a").is_err());
        assert!(InviteLink::new("ftp://x", Secret32::random(), Fingerprint::random()).is_err());
    }

    #[test]
    fn other_versions_say_so() {
        let l = InviteLink::new("http://h:1", Secret32::random(), Fingerprint::random())
            .unwrap()
            .to_url();
        let old = l.replace("v=3", "v=2");
        let e = InviteLink::parse(&old).unwrap_err().to_string();
        assert!(e.contains("older rainshadow") && e.contains("v2"), "{e}");
        let new = l.replace("v=3", "v=4");
        let e = InviteLink::parse(&new).unwrap_err().to_string();
        assert!(e.contains("newer rainshadow"), "{e}");
    }

    #[test]
    fn link_codes_cover_the_whole_handshake() {
        let s = Secret32([1; 32]);
        let fp = Fingerprint([2; 16]);
        let code = device_link_code(&s, &fp, &[3; 32], &[4; 32]);
        assert_eq!(code.len(), LINK_CODE_DIGITS);
        assert!(code.chars().all(|c| c.is_ascii_digit()));
        assert_eq!(code, device_link_code(&s, &fp, &[3; 32], &[4; 32]), "deterministic");
        // Any part changed, another code (these fixed inputs happen not to collide).
        assert_ne!(code, device_link_code(&Secret32([9; 32]), &fp, &[3; 32], &[4; 32]));
        assert_ne!(code, device_link_code(&s, &Fingerprint([9; 16]), &[3; 32], &[4; 32]));
        assert_ne!(code, device_link_code(&s, &fp, &[9; 32], &[4; 32]));
        assert_ne!(code, device_link_code(&s, &fp, &[3; 32], &[9; 32]));
        assert_eq!(normalize_link_code(" 123-456 "), Some("123456".into()));
        assert_eq!(normalize_link_code("123 45"), None);
        assert_eq!(normalize_link_code("12345a"), None);
    }
}
