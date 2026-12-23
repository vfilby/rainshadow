//! Notifications (SPEC §8.9), engine side: publishing my wake caps, keeping the other
//! members', and waking them after I send.
//!
//! * **Publishing.** [`Engine::push_upkeep`] runs after every poll pass. Per group it
//!   compares what I published with what my [`PushSettings`] want and sends a fresh
//!   `WakeCap` when they differ, when the cap is near expiry, or when the group's
//!   membership changed (ex-members hold the old cap; joiners never saw it). Turning
//!   notifications off, or setting the buffer to `/notify quiet`, sends a retraction.
//!   Whenever a published cap is replaced or withdrawn, the relay is told to stop
//!   honouring it (`POST /v1/retract`), so whoever kept a copy can't wake me with it.
//! * **Sender slots.** Every device announces a wake sender key in each group it is in
//!   (`AppBody::WakeSender`). A cap I publish gives each other member's device with a key a
//!   slot and a token only that device can read, except members I blocked there
//!   (`/notify block`); the relay limits wakes per slot.
//! * **Receiving.** Each member's latest valid cap is kept per group, with my slot in it.
//! * **Waking.** After one of my chat lines or files lands on the server, each other
//!   current member with a live cap on an allowed relay, and a slot for me in it, gets one
//!   wake, posted after a random delay, with a preview sealed to them (bound to their cap,
//!   timestamped, and signed with my leaf's key) if their tier asks for one.
//! * **Rosters.** For each of my caps, the devices that may sign previews sealed for it,
//!   with the names I know them by ([`Engine::push_rosters`]); the notification extension
//!   checks signatures against them (#16).

use rainshadow_proto::wake::{
    self as pw, CAP_LIFETIME_MS, CAP_REFRESH_MS, CapInner, KeyPair, PreviewTier,
    RetractRequest, SenderKey, WakeCap, WakeLevel, WakeRequest,
};
use rand::{Rng, RngCore};

use super::usability::mentions_nick;
use super::*;
use crate::api::NotifyLevel;
use crate::push::{NetworkPush, NotifyKey, PushRoster, PushSettings, RosterMember};
use crate::store::{HookSlot, MyWake, NetworkIdS, PeerCap};

/// Least time between two of my wakes for the same cap (see [`Engine::spawn_wake`]).
const WAKE_GAP: Duration = Duration::from_millis(250);

/// What my settings want published in one network's groups.
#[derive(Clone, PartialEq, Eq)]
struct Desired {
    relay: String,
    key_id: u8,
    relay_pk: Vec<u8>,
    address: pw::PushAddress,
    tier: PreviewTier,
    level: WakeLevel,
}

impl Desired {
    fn matches(&self, m: &MyWake) -> bool {
        m.relay == self.relay
            && m.relay_key_id == self.key_id
            && m.address() == self.address
            && m.tier == self.tier
            && m.level == self.level
    }
}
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
            if !s.address.is_valid() {
                return Err(ClientError::Invalid(format!("bad {} address", s.address.kind())));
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

    /// Every notify key I have published and not replaced, with the cap it was published
    /// for: what the notification extension needs to open previews.
    pub fn push_notify_keys(&self) -> zeroize::Zeroizing<Vec<NotifyKey>> {
        // Built inside the Zeroizing buffer from the first push, with room for every
        // group up front, so no plain Vec (or a reallocation of one) ever holds a seed.
        let grefs = self.all_grefs();
        let mut v: zeroize::Zeroizing<Vec<NotifyKey>> =
            zeroize::Zeroizing::new(Vec::with_capacity(grefs.len()));
        for g in &grefs {
            let Ok(r) = self.grec(g) else { continue };
            let Some(m) = r.wake.mine.as_ref() else { continue };
            let (Some(cap), Some(seed)) = (m.cap.as_ref(), m.notify_seed.as_ref()) else { continue };
            v.push(NotifyKey { cap: cap.0.clone(), seed: seed.0 });
        }
        v.sort_unstable_by(|a, b| a.seed.cmp(&b.seed));
        v.dedup_by(|a, b| a.seed == b.seed);
        v
    }

    /// For each of my live caps, who may sign the previews sealed for it: every other
    /// member's device in the cap's group (SPEC §8.9). Empty while notifications are off.
    pub fn push_rosters(&self) -> Vec<PushRoster> {
        let mut out = Vec::new();
        for g in self.all_grefs() {
            if matches!(g, GroupRef::Devices(_)) {
                continue;
            }
            let Ok(r) = self.grec(&g) else { continue };
            let Some(cap) = r.wake.mine.as_ref().and_then(|m| m.cap.as_ref()) else { continue };
            let (Ok(n), Ok(grp)) = (self.net(g.net()), self.load_gref(&g)) else { continue };
            let members = grp
                .members()
                .filter_map(|m| {
                    let id = member_id_of(&m.credential)?;
                    (id != n.my_member).then(|| RosterMember {
                        key: m.signature_key,
                        nick: Self::display_nick_in(n, &id),
                    })
                })
                .collect();
            out.push(PushRoster {
                cap_ref: pw::cap_ref(&cap.0),
                network: n.name.clone(),
                channel: self.preview_channel(&g),
                members,
            });
        }
        out
    }

    fn desired_wake(&self, g: &GroupRef) -> Option<Desired> {
        let s = self.state.push.as_ref()?;
        // A quiet buffer (`/notify quiet`) wants nothing from this group: no cap there, so
        // its members can't wake me (SPEC §8.9).
        if self.notify_level(&g.buffer()) == NotifyLevel::Quiet {
            return None;
        }
        let net = g.net();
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
            address: s.address.clone(),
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
        let before = self.push_notify_keys();
        let now = now_ms();
        for g in self.all_grefs() {
            let net = g.net();
            if self
                .net(net)
                .is_ok_and(|r| self.is_offline(&r.server_url) || r.network_secret.is_none())
            {
                continue;
            }
            if !matches!(g, GroupRef::Devices(_))
                && let Err(e) = self.announce_wake_sender(&g, now).await
            {
                self.report(Some(g.buffer()), &e);
            }
            let Ok(rec) = self.grec(&g) else { continue };
            let desired = self.desired_wake(&g);
            let need = match (&desired, &rec.wake.mine) {
                (None, None) => false,
                (None, Some(_)) => true,
                (Some(d), Some(m)) => {
                    rec.wake.dirty
                        || !d.matches(m)
                        || m.cap.is_none() // stored before caps were kept: can't be retracted
                        || !m.sender_bound // published before sender slots
                        || m.expires_ms < now + CAP_REFRESH_MS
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
        // Rosters change with members and nicks, not only with caps (#16).
        let rosters = if self.state.push.is_some() || self.push_rosters_seen.is_some() {
            Some(self.push_rosters())
        } else {
            None
        };
        let rosters_changed = rosters.is_some() && rosters != self.push_rosters_seen;
        self.push_rosters_seen = rosters;
        if self.push_notify_keys() != before || rosters_changed {
            self.emit(Event::PushKeysChanged);
        }
    }

    async fn publish_wake(&mut self, g: &GroupRef, d: Option<&Desired>) -> Result<()> {
        let Some(d) = d else {
            self.send_app(g, AppBody::WakeCap(WakeCap::retract()))
                .await?;
            let w = &mut self.grec_mut(g)?.wake;
            let old = w.mine.take();
            w.dirty = false;
            self.dirty = true;
            self.retract_at_relay(old);
            return Ok(());
        };
        let expires_ms = now_ms() + CAP_LIFETIME_MS;
        let inner = CapInner::new(d.address.clone(), expires_ms);
        let cap = pw::seal_cap(d.key_id, &d.relay_pk, &inner)?;
        let senders = pw::issue_sender_tokens(&inner, &self.wake_recipients(g)?)?;
        let hook_slots = self.hook_slots_in(g, &senders);
        let (seed, notify_pk) = match d.tier {
            PreviewTier::Activity => (None, None),
            PreviewTier::Where | PreviewTier::Full => {
                let kp = KeyPair::generate();
                (Some(Secret32(*kp.seed())), Some(kp.public_key()))
            }
        };
        let body = WakeCap {
            cap: Some(cap.clone()),
            tier: d.tier,
            notify_pk,
            level: d.level,
            expires_ms,
            relay: d.relay.clone(),
            senders: Some(senders),
        };
        self.send_app(g, AppBody::WakeCap(body)).await?;
        let w = &mut self.grec_mut(g)?.wake;
        let old = w.mine.replace(MyWake {
            relay: d.relay.clone(),
            relay_key_id: d.key_id,
            token: B64(d.address.key().to_vec()),
            env: match &d.address {
                pw::PushAddress::Apns { env, .. } => *env,
                _ => pw::ApnsEnv::Production,
            },
            address: Some(d.address.clone()),
            tier: d.tier,
            level: d.level,
            expires_ms,
            notify_seed: seed,
            cap: Some(B64(cap)),
            sender_bound: true,
            hook_slots,
        });
        w.dirty = false;
        self.dirty = true;
        self.retract_at_relay(old);
        Ok(())
    }

    /// The sender keys my next cap in `g` gives a slot: every other member's device there
    /// that announced one, except members I blocked here. Keys of devices that left are
    /// forgotten.
    fn wake_recipients(&mut self, g: &GroupRef) -> Result<Vec<[u8; 32]>> {
        let me = self.my_member(g.net())?;
        let here = leaves(&self.load_gref(g)?);
        let w = &mut self.grec_mut(g)?.wake;
        w.sender_keys.retain(|(d, _)| here.iter().any(|l| l.sig == d.0));
        let mut pks: Vec<[u8; 32]> = here
            .iter()
            .filter(|l| l.member != me && !w.blocked.contains(&l.member))
            .filter_map(|l| w.sender_keys.iter().find(|(d, _)| d.0 == l.sig).map(|(_, k)| *k))
            .collect();
        // The channel's webhooks get a slot each (SPEC §8.12): the server wakes me for
        // their entries with it.
        if let GroupRef::Channel(net, id) = g
            && let Some(ch) = self.channel(*net, id)
        {
            pks.extend(ch.hooks.iter().map(|h| h.wake_pk));
        }
        pks.truncate(pw::MAX_SENDERS);
        Ok(pks)
    }

    /// The slots `senders` gave the webhooks of channel `g` (by the hint, the first bytes
    /// of each hook's wake key).
    fn hook_slots_in(&self, g: &GroupRef, senders: &pw::SenderTokens) -> Vec<HookSlot> {
        let GroupRef::Channel(net, id) = g else { return vec![] };
        let Some(ch) = self.channel(*net, id) else { return vec![] };
        ch.hooks
            .iter()
            .filter_map(|h| {
                let i = senders.slots.iter().position(|s| s.hint == h.wake_pk[..8])?;
                Some(HookSlot {
                    hook: h.id,
                    epk: senders.epk,
                    slot: u16::try_from(i).ok()?,
                    sealed: senders.slots[i].sealed,
                })
            })
            .collect()
    }

    /// Announce my wake sender key in `g` (SPEC §8.9): once, and again when a cap made
    /// after my last announcement arrived without a slot for me (its publisher joined
    /// since). A publisher republishes only for keys new to it, so this doesn't loop.
    async fn announce_wake_sender(&mut self, g: &GroupRef, now: u64) -> Result<()> {
        let w = &self.grec(g)?.wake;
        let seed = match &w.sender_seed {
            None => {
                let mut s = Secret32([0; 32]);
                rand::rngs::OsRng.fill_bytes(&mut s.0);
                s
            }
            Some(s) if w.sender_unheard => s.clone(),
            Some(_) => return Ok(()),
        };
        let pk = SenderKey::from_seed(seed.0).public();
        self.send_app(g, AppBody::WakeSender { pk }).await?;
        let w = &mut self.grec_mut(g)?.wake;
        w.sender_seed = Some(seed);
        w.sender_said_ms = now;
        w.sender_unheard = false;
        self.dirty = true;
        Ok(())
    }

    /// `/notify block <nick>` (`blocked`) or `unblock`: whether `nick` may wake me through
    /// `b`'s group. Takes effect with the next cap, published on the next upkeep; the old
    /// cap is retracted at the relay, so the blocked member's slot stops working.
    pub fn set_wake_blocked(&mut self, b: &BufferId, nick: &str, blocked: bool) -> Result<MemberId> {
        let g = group_of(b).ok_or_else(|| ClientError::Invalid("not in a conversation".into()))?;
        let m = self.member_by_nick(g.net(), nick)?;
        if self.my_member(g.net())? == m {
            return Err(ClientError::Invalid("that's you".into()));
        }
        let w = &mut self.grec_mut(&g)?.wake;
        let had = w.blocked.contains(&m);
        if had != blocked {
            if blocked {
                w.blocked.push(m);
            } else {
                w.blocked.retain(|x| *x != m);
            }
            if w.mine.is_some() {
                w.dirty = true;
            }
            self.dirty = true;
        }
        Ok(m)
    }

    /// Who I blocked from waking me through `b`'s group, by member ID.
    pub fn wake_blocked(&self, b: &BufferId) -> Vec<MemberId> {
        group_of(b)
            .and_then(|g| self.grec(&g).ok())
            .map(|r| r.wake.blocked.clone())
            .unwrap_or_default()
    }

    /// A cap I replaced or withdrew is retracted at its relay (SPEC §8.9): the relay keeps
    /// no table of caps, so without this anyone who kept a copy (an ex-member) could wake
    /// me with it until it expired. Proof is the token the cap seals, which only this
    /// device and the relay know. Best effort, like wakes.
    fn retract_at_relay(&self, old: Option<MyWake>) {
        let Some(old) = old else { return };
        let Some(cap) = old.cap else { return };
        let req = RetractRequest {
            cap,
            token: old.token,
        };
        let sink = self.wake_sink.clone();
        let relay = old.relay;
        tokio::spawn(async move {
            sink.retract(&relay, req).await;
        });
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
        // My other device's cap is kept too, for webhooks: a hook's wake registration is one
        // set per hook, so each of my devices must list all of mine that asked, or the last
        // to register drops the rest (SPEC §8.12). My own messages never wake them:
        // fan_out_wakes skips my member.
        let mine = self.my_member(g.net()).is_ok_and(|me| me == sender);
        if (mine && device.is_none()) || !c.is_valid() {
            return;
        }
        let now = now_ms();
        let hook_slots = c.senders.as_ref().map(|s| self.hook_slots_in(g, s)).unwrap_or_default();
        let Ok(rec) = self.grec_mut(g) else { return };
        // The latest cap per device (SPEC §3.2): a member's phone and tablet both get woken.
        let device = device.map(|d| B64(d.to_vec()));
        rec.wake.peers.retain(|p| p.member != sender || (p.device.is_some() && p.device != device));
        if let Some(cap) = c.cap
            && c.expires_ms > now
            && c.expires_ms <= ts_ms.max(now) + CAP_LIFETIME_MS + EXPIRY_SLACK_MS
        {
            let slot = match (&c.senders, &rec.wake.sender_seed) {
                (Some(s), Some(seed)) => pw::claim_sender_token(&SenderKey::from_seed(seed.0), s),
                _ => None,
            };
            // My devices give each other no slot (apply_wake_sender): nothing to say again.
            if slot.is_none() && !mine && ts_ms >= rec.wake.sender_said_ms {
                // Made after I last said my key, without me: they joined since (or blocked
                // me). Say it again; a cap made before that needs nothing new from me.
                rec.wake.sender_unheard = true;
            }
            rec.wake.peers.push(PeerCap {
                slot: slot.map(|(i, t)| (i, B64(t.to_vec()))),
                hook_slots,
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

    /// Another device's wake sender key in `g`. A device I haven't heard from gets a slot
    /// in my next cap, published at once; a changed key waits for the next republish (an
    /// honest device never changes it), so nobody can make me republish at will.
    pub(crate) fn apply_wake_sender(&mut self, g: &GroupRef, sender: &LeafId, pk: [u8; 32]) {
        if matches!(g, GroupRef::Devices(_)) || self.my_member(g.net()).is_ok_and(|me| me == sender.member) {
            return;
        }
        let Ok(rec) = self.grec_mut(g) else { return };
        let w = &mut rec.wake;
        match w.sender_keys.iter_mut().find(|(d, _)| d.0 == sender.sig) {
            Some((_, k)) => *k = pk,
            None => {
                if w.sender_keys.len() >= 2 * pw::MAX_SENDERS {
                    w.sender_keys.remove(0);
                }
                w.sender_keys.push((B64(sender.sig.clone()), pk));
                if w.mine.is_some() {
                    w.dirty = true;
                }
            }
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
        let signer = self.preview_signer(net);
        let mut jobs = Vec::new();
        let Ok(rec) = self.grec(g) else { return };
        for p in &rec.wake.peers {
            let Some((slot, token)) = &p.slot else { continue };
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
            let preview = seal_preview_for(p, &network, &channel, &sender, &text, false, signer.as_ref());
            jobs.push((
                p.relay.clone(),
                WakeRequest {
                    cap: p.cap.clone(),
                    sender: *slot,
                    token: token.clone(),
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
        let signer = self.preview_signer(net);
        // Every device of theirs that asked to be woken (SPEC §3.2).
        let jobs: Vec<(String, WakeRequest)> = n
            .group
            .wake
            .peers
            .iter()
            .filter(|p| p.member == target && p.expires_ms > now && self.relay_allowed(&p.relay))
            .filter_map(|p| {
                let (sender, token) = p.slot.clone()?;
                let preview = seal_preview_for(p, &n.name, &channel, &n.my_nick, "", true, signer.as_ref());
                Some((p.relay.clone(), WakeRequest { cap: p.cap.clone(), sender, token, preview }))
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

    /// My leaf's signature key in `net` (the same in every group of the network), for
    /// signing previews.
    fn preview_signer(&self, net: NetworkId) -> Option<PreviewSigner> {
        let pk: [u8; pw::PREVIEW_SIGNER_LEN] = self.net(net).ok()?.sig_pub.0.as_slice().try_into().ok()?;
        Some(PreviewSigner { pk, key: self.signer(net).ok()? })
    }

    /// Post `req` after a random delay (so the relay can't read send times off the server's
    /// clock), but never before the previous wake for the same cap plus [`WAKE_GAP`]: the
    /// relay pushes each preview on its own, in arrival order per device, so two of my
    /// messages in one conversation must arrive in the order I sent them.
    fn spawn_wake(&self, relay: String, req: WakeRequest) {
        let sink = self.wake_sink.clone();
        let jitter = self.cfg.wake_jitter;
        let now = tokio::time::Instant::now();
        let mut at = if jitter.is_zero() {
            now
        } else {
            now + rand::thread_rng().gen_range(Duration::ZERO..jitter)
        };
        {
            let mut order = self.wake_order.lock().expect("wake order lock");
            order.retain(|_, t| *t > now);
            let key = pw::cap_ref(&req.cap.0);
            if let Some(prev) = order.get(&key) {
                at = at.max(*prev + WAKE_GAP);
            }
            order.insert(key, at);
        }
        tokio::spawn(async move {
            if at > now {
                tokio::time::sleep_until(at).await;
            }
            sink.wake(&relay, req).await;
        });
    }
}

/// The group behind a conversation buffer.
fn group_of(b: &BufferId) -> Option<GroupRef> {
    match b {
        BufferId::Network(n) => Some(GroupRef::Network(*n)),
        BufferId::Channel { network, id } => Some(GroupRef::Channel(*network, *id)),
        BufferId::Query { network, peer } => Some(GroupRef::Query(*network, *peer)),
        BufferId::Status => None,
    }
}

/// My signature key in a network, for signing previews (#16).
struct PreviewSigner {
    pk: [u8; pw::PREVIEW_SIGNER_LEN],
    key: SignatureKeyPair,
}

/// The sealed preview `p` asked for, if any (and if it seals within the size cap), signed
/// with `signer`. Without a signer it goes unsigned, and the recipient shows the generic text.
fn seal_preview_for(
    p: &PeerCap,
    network: &str,
    channel: &Option<String>,
    sender: &str,
    text: &str,
    invite: bool,
    signer: Option<&PreviewSigner>,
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
        ts_ms: now_ms(),
    }
    .clamp();
    // Bound to the recipient's cap: the relay can't re-attach it to a push for another of
    // their caps, and its timestamp lets the opener drop it once it is old (SPEC §8.9).
    let sealed = match signer {
        Some(s) => pw::seal_signed_preview(&pk.0, &p.cap.0, &preview, &s.pk, |m| {
            openmls_traits::signatures::Signer::sign(&s.key, m).ok()
        }),
        None => pw::seal_preview(&pk.0, &p.cap.0, &preview),
    };
    sealed.ok().map(B64)
}
