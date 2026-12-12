//! Notifications (SPEC §8.9), engine side: publishing my wake caps, keeping the other
//! members', and waking them after I send.
//!
//! * **Publishing.** [`Engine::push_upkeep`] runs after every poll pass. Per group it
//!   compares what I published with what my [`PushSettings`] want and sends a fresh
//!   `WakeCap` when they differ, when the cap is near expiry, or when the group's
//!   membership changed (ex-members hold the old cap; joiners never saw it). Turning
//!   notifications off sends a retraction.
//! * **Receiving.** Each member's latest valid cap is kept per group.
//! * **Waking.** After one of my chat lines or files lands on the server, each other
//!   current member with a live cap on an allowed relay gets one wake, posted after a
//!   random delay, with a preview sealed to them if their tier asks for one.

use rainshadow_proto::wake::{
    self as pw, CAP_LIFETIME_MS, CAP_REFRESH_MS, CapInner, KeyPair, PreviewTier, WakeCap,
    WakeLevel, WakeRequest,
};
use rand::Rng;

use super::usability::mentions_nick;
use super::*;
use crate::push::{NetworkPush, PushSettings};
use crate::store::{MyWake, NetworkIdS, PeerCap};

/// What my settings want published in one network's groups.
#[derive(Clone, PartialEq, Eq)]
struct Desired {
    relay: String,
    key_id: u8,
    relay_pk: Vec<u8>,
    token: Vec<u8>,
    env: pw::ApnsEnv,
    tier: PreviewTier,
    level: WakeLevel,
}

impl Desired {
    fn matches(&self, m: &MyWake) -> bool {
        m.relay == self.relay
            && m.relay_key_id == self.key_id
            && m.token.0 == self.token
            && m.env == self.env
            && m.tier == self.tier
            && m.level == self.level
    }
}

/// Longest APNs token accepted in settings (they are 32 bytes today).
const MAX_TOKEN_LEN: usize = 256;
/// A peer's cap may claim to live this much longer than the protocol allows (clock skew).
const EXPIRY_SLACK_MS: u64 = 24 * 3600 * 1000;

impl Engine {
    // ----- settings -----

    pub fn set_push(&mut self, s: Option<PushSettings>) -> Result<()> {
        if let Some(s) = &s {
            if s.relay_url.is_empty() || s.relay_url.len() > pw::MAX_RELAY_URL_LEN {
                return Err(ClientError::Invalid("bad relay URL".into()));
            }
            if s.relay_public_key.len() != pw::PUBLIC_KEY_LEN {
                return Err(ClientError::Invalid("bad relay public key".into()));
            }
            if s.apns_token.is_empty() || s.apns_token.len() > MAX_TOKEN_LEN {
                return Err(ClientError::Invalid("bad APNs token".into()));
            }
        }
        let mut s = s;
        if let Some(s) = &mut s {
            s.relay_url = pw::normalize_relay_url(&s.relay_url);
            // The same rule every wake POST applies (`check_server_url`): http(s), a bare
            // authority, no path. Refused here rather than dropped silently at send time.
            rainshadow_proto::invite::server_url_security(&s.relay_url)
                .map_err(|e| ClientError::Invalid(format!("bad relay URL: {e}")))?;
        }
        self.state.push = s;
        self.dirty = true;
        Ok(())
    }

    pub fn push_settings(&self) -> (Option<PushSettings>, Vec<(NetworkId, NetworkPush)>) {
        (
            self.state.push.clone(),
            self.state
                .push_networks
                .iter()
                .map(|(n, p)| ((*n).into(), *p))
                .collect(),
        )
    }

    pub fn set_network_push(&mut self, net: NetworkId, p: Option<NetworkPush>) -> Result<()> {
        self.net(net)?;
        let key: NetworkIdS = net.into();
        self.state.push_networks.retain(|(n, _)| *n != key);
        if let Some(p) = p {
            self.state.push_networks.push((key, p));
        }
        self.dirty = true;
        Ok(())
    }

    /// Seeds of every notify key I have published and not replaced: what the
    /// notification extension needs to open previews.
    pub fn push_notify_seeds(&self) -> zeroize::Zeroizing<Vec<[u8; 32]>> {
        // Built inside the Zeroizing buffer from the first push, with room for every
        // group up front, so no plain Vec (or a reallocation of one) ever holds a seed.
        // `sort_unstable` sorts in place; `sort` may allocate a scratch buffer.
        let grefs = self.all_grefs();
        let mut v: zeroize::Zeroizing<Vec<[u8; 32]>> = zeroize::Zeroizing::new(Vec::with_capacity(grefs.len()));
        for g in &grefs {
            let Ok(r) = self.grec(g) else { continue };
            if let Some(seed) = r.wake.mine.as_ref().and_then(|m| m.notify_seed.as_ref()) {
                v.push(seed.0);
            }
        }
        v.sort_unstable();
        v.dedup();
        v
    }

    fn desired_wake(&self, net: NetworkId) -> Option<Desired> {
        let s = self.state.push.as_ref()?;
        let key: NetworkIdS = net.into();
        let (tier, level) = match self.state.push_networks.iter().find(|(n, _)| *n == key) {
            Some((_, p)) if !p.enabled => return None,
            Some((_, p)) => (p.tier, p.level),
            None => (s.tier, s.level),
        };
        Some(Desired {
            relay: s.relay_url.clone(),
            key_id: s.relay_key_id,
            relay_pk: s.relay_public_key.clone(),
            token: s.apns_token.clone(),
            env: s.apns_env,
            tier,
            level,
        })
    }

    /// Relays I'll post wakes to: my configured allowlist plus my own relay.
    fn relay_allowed(&self, url: &str) -> bool {
        let u = pw::normalize_relay_url(url);
        self.state.push.as_ref().is_some_and(|s| s.relay_url == u)
            || self
                .cfg
                .push_relays
                .iter()
                .any(|r| pw::normalize_relay_url(r) == u)
    }

    // ----- publishing -----

    /// Bring my published caps in line with my settings (see the module docs).
    pub(crate) async fn push_upkeep(&mut self) {
        let before = self.push_notify_seeds();
        let now = now_ms();
        for g in self.all_grefs() {
            let net = g.net();
            if self
                .net(net)
                .is_ok_and(|r| self.is_offline(&r.server_url) || r.network_secret.is_none())
            {
                continue;
            }
            let Ok(rec) = self.grec(&g) else { continue };
            let desired = self.desired_wake(net);
            let need = match (&desired, &rec.wake.mine) {
                (None, None) => false,
                (None, Some(_)) => true,
                (Some(d), Some(m)) => {
                    rec.wake.dirty || !d.matches(m) || m.expires_ms < now + CAP_REFRESH_MS
                }
                (Some(_), None) => true,
            };
            if !need {
                continue;
            }
            if let Err(e) = self.publish_wake(&g, desired.as_ref()).await {
                self.report(Some(g.buffer()), &e);
            }
        }
        if self.push_notify_seeds() != before {
            self.emit(Event::PushKeysChanged);
        }
    }

    async fn publish_wake(&mut self, g: &GroupRef, d: Option<&Desired>) -> Result<()> {
        let Some(d) = d else {
            self.send_app(g, AppBody::WakeCap(WakeCap::retract()))
                .await?;
            let w = &mut self.grec_mut(g)?.wake;
            w.mine = None;
            w.dirty = false;
            self.dirty = true;
            return Ok(());
        };
        let expires_ms = now_ms() + CAP_LIFETIME_MS;
        let inner = CapInner::new(d.token.clone(), d.env, expires_ms);
        let cap = pw::seal_cap(d.key_id, &d.relay_pk, &inner)?;
        let (seed, notify_pk) = match d.tier {
            PreviewTier::Activity => (None, None),
            PreviewTier::Where | PreviewTier::Full => {
                let kp = KeyPair::generate();
                (Some(Secret32(*kp.seed())), Some(kp.public_key()))
            }
        };
        let body = WakeCap {
            cap: Some(cap),
            tier: d.tier,
            notify_pk,
            level: d.level,
            expires_ms,
            relay: d.relay.clone(),
        };
        self.send_app(g, AppBody::WakeCap(body)).await?;
        let w = &mut self.grec_mut(g)?.wake;
        w.mine = Some(MyWake {
            relay: d.relay.clone(),
            relay_key_id: d.key_id,
            token: B64(d.token.clone()),
            env: d.env,
            tier: d.tier,
            level: d.level,
            expires_ms,
            notify_seed: seed,
        });
        w.dirty = false;
        self.dirty = true;
        Ok(())
    }

    /// The group's membership changed: publish a fresh cap on the next upkeep.
    pub(crate) fn mark_wake_dirty(&mut self, g: &GroupRef) {
        if let Ok(r) = self.grec_mut(g)
            && r.wake.mine.is_some()
        {
            r.wake.dirty = true;
            self.dirty = true;
        }
    }

    // ----- receiving -----

    pub(crate) fn apply_wake_cap(
        &mut self,
        g: &GroupRef,
        sender: MemberId,
        device: Option<&[u8]>,
        ts_ms: u64,
        c: WakeCap,
    ) {
        if self.my_member(g.net()).is_ok_and(|me| me == sender) || !c.is_valid() {
            return;
        }
        let now = now_ms();
        let Ok(rec) = self.grec_mut(g) else { return };
        // The latest cap per device (SPEC §3.2): a member's phone and tablet both get woken.
        let device = device.map(|d| B64(d.to_vec()));
        rec.wake.peers.retain(|p| p.member != sender || (p.device.is_some() && p.device != device));
        if let Some(cap) = c.cap
            && c.expires_ms > now
            && c.expires_ms <= ts_ms.max(now) + CAP_LIFETIME_MS + EXPIRY_SLACK_MS
        {
            rec.wake.peers.push(PeerCap {
                member: sender,
                device,
                cap: B64(cap),
                relay: pw::normalize_relay_url(&c.relay),
                tier: c.tier,
                notify_pk: c.notify_pk.map(B64),
                level: c.level,
                expires_ms: c.expires_ms,
            });
        }
        self.dirty = true;
    }

    // ----- waking -----

    /// After `body` (mine) landed in `g`: wake the members who want it.
    pub(crate) fn fan_out_wakes(&mut self, g: &GroupRef, body: &AppBody) {
        let text = match body {
            AppBody::Privmsg { text, .. } | AppBody::Action { text, .. } => text.clone(),
            AppBody::File(f) if !f.caption.is_empty() => f.caption.clone(),
            AppBody::File(f) => f.name.clone(),
            _ => return,
        };
        let net = g.net();
        let Ok((members, keys)) = self.load_gref(g).map(|grp| {
            (member_ids(&grp), grp.members().map(|m| m.signature_key).collect::<Vec<_>>())
        }) else {
            return;
        };
        // A cap from a device that left (or was removed) goes with it (SPEC §3.2).
        let here = |p: &PeerCap| members.contains(&p.member) && p.device.as_ref().is_none_or(|d| keys.contains(&d.0));
        let Ok(n) = self.net(net) else { return };
        let me = n.my_member;
        let now = now_ms();
        let is_query = matches!(g, GroupRef::Query(..));
        let channel = self.preview_channel(g);
        let network = n.name.clone();
        let sender = n.my_nick.clone();
        let raw_nick = |m: &MemberId| n.nicks.iter().find(|(x, _)| x == m).map(|(_, s)| s.clone());
        let mut jobs = Vec::new();
        let Ok(rec) = self.grec(g) else { return };
        for p in &rec.wake.peers {
            if p.member == me
                || !here(p)
                || p.expires_ms <= now
                || !self.relay_allowed(&p.relay)
            {
                continue;
            }
            if p.level == WakeLevel::Direct {
                let mentioned = raw_nick(&p.member).is_some_and(|nick| mentions_nick(&text, &nick));
                if !is_query && !mentioned {
                    continue;
                }
            }
            let preview = seal_preview_for(p, &network, &channel, &sender, &text, false);
            jobs.push((
                p.relay.clone(),
                WakeRequest {
                    cap: p.cap.clone(),
                    preview,
                },
            ));
        }
        // Drop caps of members who are gone.
        if let Ok(rec) = self.grec_mut(g) {
            let before = rec.wake.peers.len();
            rec.wake
                .peers
                .retain(|p| here(p) && p.expires_ms > now);
            if rec.wake.peers.len() != before {
                self.dirty = true;
            }
        }
        for (relay, req) in jobs {
            self.spawn_wake(relay, req);
        }
    }

    /// I just delivered `target` a Welcome to `g`: wake them through their network cap
    /// (an invitation always counts as direct).
    pub(crate) fn wake_invite(&mut self, g: &GroupRef, target: MemberId) {
        let net = g.net();
        let Ok(n) = self.net(net) else { return };
        let now = now_ms();
        let channel = self.preview_channel(g);
        // Every device of theirs that asked to be woken (SPEC §3.2).
        let jobs: Vec<(String, WakeRequest)> = n
            .group
            .wake
            .peers
            .iter()
            .filter(|p| p.member == target && p.expires_ms > now && self.relay_allowed(&p.relay))
            .map(|p| {
                let preview = seal_preview_for(p, &n.name, &channel, &n.my_nick, "", true);
                (p.relay.clone(), WakeRequest { cap: p.cap.clone(), preview })
            })
            .collect();
        for (relay, req) in jobs {
            self.spawn_wake(relay, req);
        }
    }

    /// The channel name a preview shows: the group label's name; `None` for queries and
    /// the network buffer.
    fn preview_channel(&self, g: &GroupRef) -> Option<String> {
        match g {
            GroupRef::Channel(n, c) => self.channel(*n, c).map(|ch| ch.name.clone()),
            _ => None,
        }
    }

    fn spawn_wake(&self, relay: String, req: WakeRequest) {
        let sink = self.wake_sink.clone();
        let jitter = self.cfg.wake_jitter;
        let delay = if jitter.is_zero() {
            Duration::ZERO
        } else {
            rand::thread_rng().gen_range(Duration::ZERO..jitter)
        };
        tokio::spawn(async move {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            sink.wake(&relay, req).await;
        });
    }
}

/// The sealed preview `p` asked for, if any (and if it seals within the size cap).
fn seal_preview_for(
    p: &PeerCap,
    network: &str,
    channel: &Option<String>,
    sender: &str,
    text: &str,
    invite: bool,
) -> Option<B64> {
    let pk = p.notify_pk.as_ref()?;
    let text = match p.tier {
        PreviewTier::Activity => return None,
        PreviewTier::Where => None,
        PreviewTier::Full => (!text.is_empty()).then(|| text.to_string()),
    };
    let preview = pw::Preview {
        network: network.to_string(),
        channel: channel.clone(),
        sender: sender.to_string(),
        text,
        invite,
    }
    .clamp();
    pw::seal_preview(&pk.0, &preview).ok().map(B64)
}
