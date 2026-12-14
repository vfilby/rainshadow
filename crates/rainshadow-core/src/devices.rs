//! Several devices per member (SPEC §3.2): device links, per-device KeyPackage stores, the
//! sibling sweep that brings my devices into each other's groups, the devices group, and
//! leaving or removing devices. A child module of `engine`.
//!
//! A member is one identity on a network (one member ID, one nick) with one MLS leaf per
//! device. Every device keeps its own MLS state and talks from its own leaf; what makes
//! them one person is the member ID in their credentials, which the network group binds
//! to all of their keys.

use rainshadow_proto::app::SyncBuffer;
use rainshadow_proto::invite::DeviceLink;

use super::*;
use crate::api::{DeviceInfo, DeviceLinkRequestInfo};
use crate::store::LinkRequest;

/// A device link is good for this long: it is pasted between my own devices.
const DEVICE_LINK_TTL_SECS: u64 = 30 * 60;
/// Requests kept per device link while they wait for their code. Only one device should
/// use a link; a few more leave room to tell the right one apart.
const MAX_LINK_REQUESTS: usize = 4;

/// A confirmation code as shown: `123 456`.
pub(crate) fn grouped_code(code: &str) -> String {
    let (a, b) = code.split_at(code.len() / 2);
    format!("{a} {b}")
}
/// A channel I left stays refused (to my other devices' Welcomes) this long.
const PARTED_MS: u64 = 24 * 3600 * 1000;
/// Sweep: wait this long after noticing a missing sibling, plus `SWEEP_STEP_MS` per rank
/// (my devices in the group, by key), so they don't all add it at once.
const SWEEP_FLOOR_MS: u64 = 1_000;
const SWEEP_STEP_MS: u64 = 15_000;
/// A device that finds siblings but no devices group makes one after this long (the
/// linking device normally has, and its Welcome is on the way).
const DEVICES_GROUP_GRACE_MS: u64 = 60_000;

/// What a device is called until its owner names it: a made-up name from its fingerprint
/// (`amber-heron`), the same on every client.
fn default_device_name(fp: &Fingerprint) -> String {
    fp.moniker()
}

impl Engine {
    // ===================================================================================
    // who my devices are
    // ===================================================================================

    /// Signature keys of `m`'s devices on this network, sorted (the network group's leaves).
    pub(super) fn device_keys_of(&self, net: NetworkId, m: &MemberId) -> Vec<Vec<u8>> {
        let mut keys = self
            .binding(net)
            .ok()
            .and_then(|b| b.get(m).cloned())
            .unwrap_or_default();
        keys.sort();
        keys
    }

    pub(super) fn my_device_keys(&self, net: NetworkId) -> Vec<Vec<u8>> {
        match self.net(net) {
            Ok(n) => self.device_keys_of(net, &n.my_member),
            Err(_) => vec![],
        }
    }

    pub(super) fn recently_parted(&self, net: NetworkId, gid: &[u8]) -> bool {
        let now = now_ms();
        self.net(net)
            .is_ok_and(|n| n.parted.iter().any(|(g, until)| g.0 == gid && *until > now))
    }

    pub(super) fn note_parted(&mut self, net: NetworkId, gid: &[u8]) {
        let now = now_ms();
        if let Ok(n) = self.net_mut(net) {
            n.parted.retain(|(g, until)| g.0 != gid && *until > now);
            n.parted.push((B64(gid.to_vec()), now + PARTED_MS));
            self.dirty = true;
        }
    }

    /// What I call one of my devices: the name it gave itself (`/device name`), else its
    /// made-up name.
    pub(super) fn device_name_of(&self, net: NetworkId, key: &[u8]) -> String {
        let named = self.net(net).ok().and_then(|n| {
            if key == n.sig_pub.0 {
                self.state.device_name.clone()
            } else {
                n.device_names.iter().find(|(x, _)| x.0 == key).map(|(_, s)| s.clone())
            }
        });
        named.unwrap_or_else(|| default_device_name(&kdf::fingerprint(key)))
    }

    /// My devices on a network, this one first.
    pub fn devices(&self, net: NetworkId) -> Result<Vec<DeviceInfo>> {
        let n = self.net(net)?;
        let mut out: Vec<DeviceInfo> = self
            .my_device_keys(net)
            .into_iter()
            .map(|k| DeviceInfo {
                name: self.device_name_of(net, &k),
                fingerprint: kdf::fingerprint(&k),
                this_device: k == n.sig_pub.0,
            })
            .collect();
        out.sort_by_key(|d| !d.this_device);
        Ok(out)
    }

    /// Network commits: say when a member (me included) added or removed a device. Their
    /// fingerprint changed, so compared marks are rechecked (C18).
    pub(super) fn device_notices(&mut self, g: &GroupRef, before: &[LeafId], after: &[LeafId]) {
        let GroupRef::Network(net) = g else { return };
        let net = *net;
        let Ok(me) = self.my_member(net) else { return };
        let mut changed: Vec<MemberId> = Vec::new();
        let b = BufferId::Network(net);
        for l in after.iter().filter(|l| !before.iter().any(|x| x.sig == l.sig)) {
            if !before.iter().any(|x| x.member == l.member) {
                continue; // a new member, announced by their Nick
            }
            // Others never learn what I call a device, so they see its made-up name.
            let fp = kdf::fingerprint(&l.sig);
            let (name, fp) = (fp.moniker(), fp.grouped());
            let text = if l.member == me {
                let name = self.device_name_of(net, &l.sig);
                format!("you added a device to your identity here: {name} (fingerprint {fp})")
            } else {
                format!("{} added a device: {name} (fingerprint {fp})", self.display_nick(net, &l.member))
            };
            self.notice(&b, "--", text);
            changed.push(l.member);
            // The new device can't read what was said before its Welcome: say again, on the
            // next pass, that this client handles several devices and recovery (SPEC §3.2,
            // §3.3), so it can link, offer and bind without waiting for someone to join.
            if l.member != me
                && let Ok(n) = self.net_mut(net)
            {
                n.md_announced = false;
                n.rc_announced = false;
                self.dirty = true;
            }
        }
        for l in before.iter().filter(|l| !after.iter().any(|x| x.sig == l.sig)) {
            if !after.iter().any(|x| x.member == l.member) {
                continue; // they left, which the seams say
            }
            let fp = kdf::fingerprint(&l.sig);
            let (name, fp) = (fp.moniker(), fp.grouped());
            let text = if l.member == me {
                let name = self.device_name_of(net, &l.sig);
                format!("one of your devices was removed: {name} (fingerprint {fp})")
            } else {
                format!("{} removed a device: {name} (fingerprint {fp})", self.display_nick(net, &l.member))
            };
            self.notice(&b, "--", text);
            changed.push(l.member);
        }
        changed.dedup();
        for m in changed {
            if m != me {
                self.check_compared(net, m);
            }
        }
    }

    // ===================================================================================
    // capability: every member's client must handle several devices (SPEC §3.2)
    // ===================================================================================

    /// Tell the network once that my client handles members with several devices.
    pub(super) async fn announce_multi_device(&mut self, net: NetworkId) -> Result<()> {
        let n = self.net(net)?;
        if n.md_announced || n.network_secret.is_none() {
            return Ok(());
        }
        let g = GroupRef::Network(net);
        self.send_app(&g, AppBody::MultiDevice).await?;
        let me = self.my_member(net)?;
        let n = self.net_mut(net)?;
        if !n.multi_device.contains(&me) {
            n.multi_device.push(me);
        }
        n.md_announced = true;
        self.dirty = true;
        Ok(())
    }

    /// Nicks of network members whose client hasn't said it handles several devices.
    fn without_multi_device(&self, net: NetworkId) -> Result<Vec<String>> {
        let n = self.net(net)?;
        let mut members = self.network_members(net)?;
        members.sort();
        members.dedup();
        Ok(members
            .iter()
            .filter(|m| !n.multi_device.contains(m))
            .map(|m| self.display_nick(net, m))
            .collect())
    }

    pub(super) fn require_multi_device(&self, net: NetworkId) -> Result<()> {
        let old = self.without_multi_device(net)?;
        if old.is_empty() {
            return Ok(());
        }
        Err(ClientError::NotPermitted(format!(
            "not yet: {} on this network {} a rainshadow that doesn't know about several \
             devices per person, and would drop off the network. Ask them to update first",
            old.join(", "),
            if old.len() == 1 { "uses" } else { "use" }
        )))
    }

    // ===================================================================================
    // linking (SPEC §3.2)
    // ===================================================================================

    /// On a device that is on the network: a single-use link that adds another device to
    /// my identity here.
    pub async fn create_device_link(&mut self, net: NetworkId) -> Result<String> {
        let n = self.net(net)?;
        if !n.bootstrapped || n.network_secret.is_none() {
            return Err(ClientError::Invalid("network not ready yet".into()));
        }
        self.require_online_net(net, "/device link")?;
        self.sync_group(&GroupRef::Network(net)).await?;
        self.require_multi_device(net)?;
        let n = self.net(net)?;
        let secret = Secret32::random();
        let fp = kdf::fingerprint(&n.sig_pub.0);
        let link = DeviceLink::new(&n.server_url, secret.clone(), fp, n.my_member)?;
        let k = kdf::invite_keys(&secret);
        let t = self.transport_for_net(net)?;
        let (server_net, key) = match &t.scope {
            Scope::Net { net, key: Some(key) } => (*net, key.clone()),
            _ => return Err(ClientError::Invalid("network not ready yet".into())),
        };
        t.t.register_invite(
            &server_net,
            &key,
            &k.mailbox,
            kdf::key_hash(&kdf::invite_key(&secret).0),
            DEVICE_LINK_TTL_SECS,
        )
        .await?;
        self.net_mut(net)?.invites.push(InviteRec {
            created_ms: now_ms(),
            secret,
            cursor: MailboxCursor::new(k),
            used: false,
            expires_ms: now_ms() + DEVICE_LINK_TTL_SECS * 1000,
            device: true,
            recovery: None,
            link_requests: vec![],
        });
        self.dirty = true;
        Ok(link.to_url())
    }

    /// On the new device: ask to join the network as the identity in the link.
    pub async fn add_device(&mut self, link: &str) -> Result<()> {
        let link = DeviceLink::parse(link)?;
        let url = link.server_url();
        self.require_online(&url, "adding this device")?;
        if let Some((name, _)) = self.network_with_inviter(&link.device_fp) {
            return Err(ClientError::Invalid(format!("this device is already on {name}")));
        }
        if self.state.pending_joins.iter().any(|p| p.inviter_fp == link.device_fp) {
            return Err(ClientError::Invalid(
                "this device is already waiting to be added with a link from that device".into(),
            ));
        }
        self.ensure_server(&url).await?;
        let me = link.member;
        // Last-resort, like a network join (review L1).
        let (sig_pub, kp_bytes) = self.make_member_kp(me)?;
        let k = kdf::invite_keys(&link.secret);
        let p = Payload::JoinRequest {
            key_package: kp_bytes,
            nick: self.state.device_name.clone().unwrap_or_default(),
        };
        let t = self.invite_link(&url, &link.secret)?;
        let mut cursor = MailboxCursor::new(k.clone());
        if let AppendOutcome::Appended { seq, .. } =
            t.append(&k.mailbox, seal::seal(&k.seal, &k.mailbox, &p)?).await?
        {
            cursor.my_seqs.insert(seq);
        }
        self.state.pending_joins.push(PendingJoin {
            created_ms: now_ms(),
            server_url: url,
            invite_secret: link.secret,
            inviter_fp: link.device_fp,
            member: me,
            sig_pub,
            nick: String::new(),
            cursor,
            device: true,
            recover: false,
            link_code: None,
        });
        self.dirty = true;
        self.emit(Event::Status {
            buffer: BufferId::Status,
            text: format!(
                "device request sent; waiting for your other device (fingerprint {}) to add this one",
                link.device_fp.grouped()
            ),
        });
        Ok(())
    }

    /// On the linking device: a `JoinRequest` arrived on a device link. Nothing is admitted
    /// yet: I answer with a fresh nonce for it (`LinkChallenge`), and both devices show the
    /// confirmation code that derives from the handshake. The user types it here
    /// ([`Self::confirm_device_link`]), so a leaked link alone adds nobody (SPEC §3.2).
    pub(super) async fn note_device_request(
        &mut self,
        net: NetworkId,
        secret: &Secret32,
        kp_bytes: &[u8],
        name: &str,
    ) -> Result<()> {
        let kp = self.parse_kp(kp_bytes)?;
        let me = self.my_member(net)?;
        let ln = kp.leaf_node();
        let leaf = leaf_id(ln.credential(), ln.signature_key().as_slice())
            .ok_or_else(|| ClientError::Mls("device key package has no member id".into()))?;
        if leaf.member != me {
            return Err(ClientError::NotPermitted(
                "ignored a request on a device link that isn't for this identity".into(),
            ));
        }
        if self.my_device_keys(net).contains(&leaf.sig) {
            return Ok(());
        }
        let Some(inv) = self.net(net)?.invites.iter().find(|i| &i.secret == secret) else {
            return Ok(());
        };
        if inv.link_requests.iter().any(|r| r.key.0 == leaf.sig) {
            return Ok(());
        }
        if inv.link_requests.len() >= MAX_LINK_REQUESTS {
            return Err(ClientError::NotPermitted(
                "ignored another device asking on the same device link: more than one device has \
                 used it, so it may have leaked. Make a new one with /device link"
                    .into(),
            ));
        }
        let nonce = Secret32::random();
        let k = kdf::invite_keys(secret);
        let url = self.net(net)?.server_url.clone();
        let t = self.invite_link(&url, secret)?;
        let p = Payload::LinkChallenge { key: leaf.sig.clone(), nonce: nonce.0 };
        let seq = match t.append(&k.mailbox, seal::seal(&k.seal, &k.mailbox, &p)?).await? {
            AppendOutcome::Appended { seq, .. } => Some(seq),
            AppendOutcome::CommitConflict { .. } => None,
        };
        let name = names::strip_unsafe(name).trim().chars().take(MAX_DEVICE_NAME).collect::<String>();
        let now = now_ms();
        let Some(inv) = self.net_mut(net)?.invites.iter_mut().find(|i| &i.secret == secret) else {
            return Ok(());
        };
        if let Some(seq) = seq {
            inv.cursor.my_seqs.insert(seq);
        }
        inv.link_requests.push(LinkRequest {
            key_package: B64(kp_bytes.to_vec()),
            key: B64(leaf.sig.clone()),
            name: name.clone(),
            nonce,
            at_ms: now,
        });
        self.dirty = true;
        let fp = kdf::fingerprint(&leaf.sig);
        let shown = if name.is_empty() { fp.moniker() } else { name };
        let several = self.net(net)?.invites.iter().find(|i| &i.secret == secret).map_or(0, |i| i.link_requests.len()) > 1;
        self.notice(
            &BufferId::Network(net),
            "--",
            format!(
                "a device asks to be added as you: {shown} (fingerprint {}). If it is yours, it shows a \
                 6-digit code: type /device confirm <code> here. If you didn't just add a device, \
                 don't: your device link has leaked, and it stops working in 30 minutes{}",
                fp.grouped(),
                if several { ". More than one device has asked on this link" } else { "" }
            ),
        );
        self.emit(Event::DeviceLinkRequest(DeviceLinkRequestInfo {
            network: net,
            name: shown,
            fingerprint: fp,
            since_ms: now,
        }));
        Ok(())
    }

    /// Devices waiting on my device links for their confirmation code, newest last.
    pub fn device_link_requests(&self) -> Vec<DeviceLinkRequestInfo> {
        let now = now_ms();
        let mut out = Vec::new();
        for n in &self.state.networks {
            for inv in n.invites.iter().filter(|i| i.device && !i.used && (i.expires_ms == 0 || i.expires_ms > now)) {
                for r in &inv.link_requests {
                    let fp = kdf::fingerprint(&r.key.0);
                    out.push(DeviceLinkRequestInfo {
                        network: n.id.into(),
                        name: if r.name.is_empty() { fp.moniker() } else { r.name.clone() },
                        fingerprint: fp,
                        since_ms: r.at_ms,
                    });
                }
            }
        }
        out.sort_by_key(|r| r.since_ms);
        out
    }

    /// `/device confirm <code>`: admit the device waiting on one of my device links whose
    /// confirmation code is `code` (the one it shows). Returns the network it was added to.
    pub async fn confirm_device_link(&mut self, code: &str) -> Result<NetworkId> {
        let code = rainshadow_proto::invite::normalize_link_code(code)
            .ok_or_else(|| ClientError::Invalid("a confirmation code is 6 digits".into()))?;
        let now = now_ms();
        let mut found = Vec::new();
        for n in &self.state.networks {
            let fp = kdf::fingerprint(&n.sig_pub.0);
            for inv in n.invites.iter().filter(|i| i.device && !i.used && (i.expires_ms == 0 || i.expires_ms > now)) {
                for r in &inv.link_requests {
                    let c = rainshadow_proto::invite::device_link_code(&inv.secret, &fp, &r.key.0, &r.nonce.0);
                    if c == code {
                        found.push((NetworkId::from(n.id), inv.secret.clone(), r.key_package.clone(), r.name.clone()));
                    }
                }
            }
        }
        let (net, secret, kp, name) = match found.len() {
            0 => {
                return Err(ClientError::Invalid(
                    "no device waiting to be added shows that code. Check the code on the new device, \
                     and that its link came from this device"
                        .into(),
                ));
            }
            1 => found.pop().expect("one"),
            _ => {
                return Err(ClientError::Invalid(
                    "two devices waiting show that code; make a new link with /device link".into(),
                ));
            }
        };
        self.require_online_net(net, "/device confirm")?;
        self.sync_group(&GroupRef::Network(net)).await?;
        self.handle_device_request(net, &secret, &kp.0, &name).await?;
        if let Some(i) = self.net_mut(net)?.invites.iter_mut().find(|i| i.secret == secret) {
            i.link_requests.clear();
        }
        self.dirty = true;
        Ok(net)
    }

    /// On the new device: the linking device answered my request with its nonce. Work out
    /// the confirmation code and say it (the first answer counts; a forged one only makes
    /// the codes differ).
    pub(super) fn note_link_challenge(&mut self, secret: &Secret32, nonce: &[u8; 32]) {
        let Some(p) = self.state.pending_joins.iter_mut().find(|p| &p.invite_secret == secret) else {
            return;
        };
        if p.link_code.is_some() {
            return;
        }
        let code = rainshadow_proto::invite::device_link_code(&p.invite_secret, &p.inviter_fp, &p.sig_pub.0, nonce);
        p.link_code = Some(code.clone());
        let fp = p.inviter_fp;
        self.dirty = true;
        self.emit(Event::Status {
            buffer: BufferId::Status,
            text: format!(
                "to add this device, type /device confirm {} on your other device (fingerprint {})",
                grouped_code(&code),
                fp.grouped()
            ),
        });
        self.emit(Event::DeviceLinkCode { code, inviter_fingerprint: fp });
    }

    /// On the linking device: a confirmed request. Add the new leaf to the network under my
    /// member ID; the sweep then brings it into my groups.
    pub(super) async fn handle_device_request(
        &mut self,
        net: NetworkId,
        secret: &Secret32,
        kp_bytes: &[u8],
        name: &str,
    ) -> Result<()> {
        let kp = self.parse_kp(kp_bytes)?;
        let me = self.my_member(net)?;
        let ln = kp.leaf_node();
        let leaf = leaf_id(ln.credential(), ln.signature_key().as_slice())
            .ok_or_else(|| ClientError::Mls("device key package has no member id".into()))?;
        if leaf.member != me {
            return Err(ClientError::NotPermitted(
                "ignored a request on a device link that isn't for this identity".into(),
            ));
        }
        if self.my_device_keys(net).contains(&leaf.sig) {
            return Ok(());
        }
        self.require_multi_device(net)?;
        let w = self
            .commit_with(&GroupRef::Network(net), |g, p, s| {
                let (c, w, _) = g.add_members(p, s, std::slice::from_ref(&kp)).map_err(mls)?;
                Ok(Some((c, Some(w))))
            })
            .await?;
        let welcome = w.flatten().ok_or(ClientError::Mls("no welcome produced".into()))?;
        // The new device bootstraps from my snapshot, like any joiner (SPEC §7.2).
        let snap = self.snapshot(net)?;
        self.send_app(&GroupRef::Network(net), AppBody::StateSnapshot(snap)).await?;
        let meta = self.net(net)?.dir_meta.clone();
        if !meta.is_empty() {
            self.send_app(&GroupRef::Network(net), AppBody::ChannelMetaSnapshot(meta)).await?;
        }
        self.send_former_members(net).await?;
        self.send_recovery_snapshot(net).await?;
        let k = kdf::invite_keys(secret);
        let n = self.net(net)?;
        let (url, server_net) = (n.server_url.clone(), n.server_net);
        let t = self.invite_link(&url, secret)?;
        let p = Payload::JoinAccept {
            welcome: to_bytes(&welcome)?,
            network: server_net.ok_or_else(|| ClientError::Invalid("network not ready".into()))?,
        };
        let seq = match t.append(&k.mailbox, seal::seal(&k.seal, &k.mailbox, &p)?).await? {
            AppendOutcome::Appended { seq, .. } => seq,
            AppendOutcome::CommitConflict { .. } => 0,
        };
        let _ = t.t.revoke_invite(&k.mailbox, &kdf::invite_key(secret)).await;
        if let Some(i) = self.net_mut(net)?.invites.iter_mut().find(|i| &i.secret == secret) {
            i.used = true;
            i.cursor.my_seqs.insert(seq);
        }
        let name = names::strip_unsafe(name).trim().chars().take(MAX_DEVICE_NAME).collect::<String>();
        if !name.is_empty() {
            let n = self.net_mut(net)?;
            n.device_names.retain(|(k, _)| k.0 != leaf.sig);
            n.device_names.push((B64(leaf.sig.clone()), name));
        }
        self.dirty = true;
        // It asks for its first week once it's in my devices group (SPEC §8.10).
        self.expect_history(net, &leaf.sig);
        self.ensure_devices_group(net).await?;
        Ok(())
    }

    // ===================================================================================
    // key packages, one store per device
    // ===================================================================================

    /// Claim one valid KeyPackage from `store`, signed by `want` (a device key of `target`).
    async fn claim_from(
        &mut self,
        net: NetworkId,
        store: MailboxKeys,
        target: MemberId,
        want: &[u8],
    ) -> Result<Option<KeyPackage>> {
        let t = self.transport_for_net(net)?;
        // Anyone holding the network secret can write to a store, so skip key packages that
        // aren't signed by the expected device key (forged or junk), a few at most.
        for _ in 0..KP_CLAIM_TRIES {
            let Some(sealed) = t.kp_claim(&store.mailbox).await? else {
                return Ok(None);
            };
            let Ok(Payload::KeyPackage(bytes)) = seal::open(&store.seal, &store.mailbox, &sealed) else {
                continue;
            };
            let Ok(kp) = self.parse_kp(&bytes) else { continue };
            let ln = kp.leaf_node();
            let ok = leaf_id(ln.credential(), ln.signature_key().as_slice())
                .is_some_and(|l| l.member == target && l.sig == want);
            if ok {
                return Ok(Some(kp));
            }
        }
        Ok(None)
    }

    /// One KeyPackage for each of `target`'s devices whose key is in `want` (all of them if
    /// `None`). A member with one device may only have the member-wide store (an older
    /// client). Devices with nothing to claim are left out; the caller decides whether
    /// none is an error.
    pub(super) async fn claim_kps(
        &mut self,
        net: NetworkId,
        target: MemberId,
        want: Option<&[Vec<u8>]>,
    ) -> Result<Vec<KeyPackage>> {
        let secret = self
            .net(net)?
            .network_secret
            .clone()
            .ok_or(ClientError::Invalid("network not ready".into()))?;
        let devices = self.device_keys_of(net, &target);
        let single = devices.len() == 1;
        let mut out = Vec::new();
        for key in devices {
            if want.is_some_and(|w| !w.contains(&key)) {
                continue;
            }
            let store = kdf::kp_device_keys(&secret, &target, &key);
            let mut kp = self.claim_from(net, store, target, &key).await?;
            if kp.is_none() && single {
                let legacy = kdf::kp_keys(&secret, &target);
                kp = self.claim_from(net, legacy, target, &key).await?;
            }
            out.extend(kp);
        }
        Ok(out)
    }

    /// Deposit `n` KeyPackages into my device's store, and into the member-wide store while
    /// I'm my only device (so clients from before devices can still invite me).
    pub(super) async fn deposit_device_kps(&mut self, net: NetworkId, n: u64, legacy: bool) -> Result<()> {
        let rec = self.net(net)?;
        let secret = rec.network_secret.clone().ok_or(ClientError::Invalid("network not ready".into()))?;
        let k = if legacy {
            kdf::kp_keys(&secret, &rec.my_member)
        } else {
            kdf::kp_device_keys(&secret, &rec.my_member, &rec.sig_pub.0)
        };
        let kps = self.make_kps(net, n)?;
        let sealed = kps
            .into_iter()
            .map(|kp| seal::seal(&k.seal, &k.mailbox, &Payload::KeyPackage(kp)))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let t = self.transport_for_net(net)?;
        t.kp_deposit(&k.mailbox, sealed).await?;
        self.dirty = true;
        Ok(())
    }

    /// Keep my stores at `KP_LOW`..`KP_TARGET`: the device store always, the member-wide
    /// one while I'm my only device.
    pub(super) async fn top_up_kps(&mut self, net: NetworkId) -> Result<()> {
        let rec = self.net(net)?;
        let secret = rec.network_secret.clone().ok_or(ClientError::Invalid("network not ready".into()))?;
        let dev = kdf::kp_device_keys(&secret, &rec.my_member, &rec.sig_pub.0);
        let legacy = kdf::kp_keys(&secret, &rec.my_member);
        let single = self.my_device_keys(net).len() <= 1;
        let t = self.transport_for_net(net)?;
        let count = t.kp_count(&dev.mailbox).await?;
        if count < KP_LOW {
            self.deposit_device_kps(net, KP_TARGET - count, false).await?;
        }
        if single {
            let count = t.kp_count(&legacy.mailbox).await?;
            if count < KP_LOW {
                self.deposit_device_kps(net, KP_TARGET - count, true).await?;
            }
        }
        Ok(())
    }

    // ===================================================================================
    // the sibling sweep (SPEC §3.2)
    // ===================================================================================

    /// Bring my other devices into every group I'm in that they're missing from: channels,
    /// queries and the devices group. One of my devices in the group does it (ranked by
    /// key, after a delay), claiming each missing device's KeyPackage and committing the
    /// Adds; the Welcome goes to my inbox, which all my devices read.
    pub(super) async fn sweep_siblings(&mut self, net: NetworkId) -> Result<()> {
        let n = self.net(net)?;
        if n.network_secret.is_none() || !n.bootstrapped {
            return Ok(());
        }
        let me = n.my_member;
        let my_key = n.sig_pub.0.clone();
        let mine = self.my_device_keys(net);
        if mine.len() < 2 || !mine.contains(&my_key) {
            if let Ok(gid) = self.grec(&GroupRef::Network(net)).map(|g| g.group_id.0.clone()) {
                self.sweep_seen.remove(&gid);
            }
            return Ok(());
        }
        self.maybe_make_devices_group(net).await?;
        let n = self.net(net)?;
        let members: HashSet<MemberId> = self.network_members(net)?.into_iter().collect();
        let mut groups: Vec<GroupRef> = n.channels.iter().map(|c| GroupRef::Channel(net, cid(c))).collect();
        groups.extend(
            n.queries
                .iter()
                .filter(|q| members.contains(&q.peer))
                .map(|q| GroupRef::Query(net, q.peer)),
        );
        // Last, so a new device gets its groups before it asks for history.
        if n.devices.is_some() {
            groups.push(GroupRef::Devices(net));
        }
        let now = now_ms();
        for g in groups {
            let Ok(grp) = self.load_gref(&g) else { continue };
            let gid = grp.group_id().as_slice().to_vec();
            if self.recently_parted(net, &gid) {
                continue;
            }
            let mut present: Vec<Vec<u8>> = leaves(&grp)
                .into_iter()
                .filter(|l| l.member == me)
                .map(|l| l.sig)
                .collect();
            present.sort();
            let missing: Vec<Vec<u8>> = mine.iter().filter(|k| !present.contains(k)).cloned().collect();
            if missing.is_empty() {
                self.sweep_seen.remove(&gid);
                continue;
            }
            let first = *self.sweep_seen.entry(gid.clone()).or_insert(now);
            let rank = present.iter().position(|k| *k == my_key).unwrap_or(present.len()) as u64;
            if now < first + SWEEP_FLOOR_MS + SWEEP_STEP_MS * rank {
                continue;
            }
            match self.add_siblings(&g, &missing).await {
                Ok(true) => {
                    self.sweep_seen.remove(&gid);
                }
                // Their stores are empty (a new device bootstraps first): next pass.
                Ok(false) => {}
                Err(e) => self.report(Some(g.buffer()), &e),
            }
        }
        Ok(())
    }

    /// Bring my other devices into a group I just made, joined or opened, in the same
    /// breath, so nothing I say in it is sealed to an epoch they were never in (SPEC §3.2).
    /// Best effort: the sweep catches whatever this misses.
    pub(super) async fn add_my_devices(&mut self, g: &GroupRef) {
        let net = g.net();
        let Ok(n) = self.net(net) else { return };
        let my_key = n.sig_pub.0.clone();
        let missing: Vec<Vec<u8>> = self.my_device_keys(net).into_iter().filter(|k| *k != my_key).collect();
        if missing.is_empty() {
            return;
        }
        if let Err(e) = self.add_siblings(g, &missing).await {
            self.report(Some(g.buffer()), &e);
        }
    }

    /// Claim a KeyPackage for each of my devices in `missing` and Add them in one commit;
    /// the Welcome goes to my inbox, which all my devices read. False: nothing to claim.
    async fn add_siblings(&mut self, g: &GroupRef, missing: &[Vec<u8>]) -> Result<bool> {
        let net = g.net();
        let me = self.my_member(net)?;
        let kps = self.claim_kps(net, me, Some(missing)).await?;
        if kps.is_empty() {
            return Ok(false);
        }
        // A device on a client from before the invite-only lock can't enter a locked
        // channel (SPEC §8.1a); it comes in once it has updated. True: the sweep waits its
        // full delay again before the next try, instead of claiming one every pass.
        let kps = self.lock_ready_kps(g, kps)?;
        if kps.is_empty() {
            return Ok(true);
        }
        let r = self
            .commit_with(g, move |grp, p, s| {
                let have: Vec<Vec<u8>> = grp.members().map(|m| m.signature_key.clone()).collect();
                let add: Vec<KeyPackage> = kps
                    .iter()
                    .filter(|kp| !have.contains(&kp.leaf_node().signature_key().as_slice().to_vec()))
                    .cloned()
                    .collect();
                if add.is_empty() {
                    return Ok(None);
                }
                let (c, w, _) = grp.add_members(p, s, &add).map_err(mls)?;
                Ok(Some((c, Some(w))))
            })
            .await?;
        if let Some(Some(w)) = r {
            self.deliver_welcome(net, me, &w).await?;
        }
        Ok(true)
    }

    // ===================================================================================
    // the devices group (SPEC §3.2)
    // ===================================================================================

    /// Make my devices group if I have none (the linking device does, at linking).
    pub(super) async fn ensure_devices_group(&mut self, net: NetworkId) -> Result<()> {
        if self.net(net)?.devices.is_some() {
            return Ok(());
        }
        let grec = self.new_group(net, &GroupLabel::Devices)?;
        self.net_mut(net)?.devices = Some(grec);
        self.dirty = true;
        self.send_device_name(net).await;
        Ok(())
    }

    /// I have other devices but no devices group: normally the linking device's Welcome is
    /// on its way. If none came for a while, the first of my devices (by key) makes one.
    async fn maybe_make_devices_group(&mut self, net: NetworkId) -> Result<()> {
        let n = self.net(net)?;
        if n.devices.is_some() {
            return Ok(());
        }
        let mine = self.my_device_keys(net);
        if mine.first() != Some(&n.sig_pub.0) {
            return Ok(());
        }
        let key = [b"devices:".as_slice(), &n.group.group_id.0].concat();
        let now = now_ms();
        let first = *self.sweep_seen.entry(key).or_insert(now);
        if now < first + DEVICES_GROUP_GRACE_MS {
            return Ok(());
        }
        self.ensure_devices_group(net).await
    }

    /// A Welcome to a devices group (checked: only my devices). Two can exist if two of my
    /// devices made one at once; the one with the lower group ID wins on every device.
    pub(super) async fn accept_devices_group(
        &mut self,
        net: NetworkId,
        staged: StagedWelcome,
        gid: Vec<u8>,
    ) -> Result<()> {
        if let Some(existing) = self.net(net)?.devices.clone() {
            if existing.group_id.0 <= gid {
                return Ok(());
            }
            let g = GroupRef::Devices(net);
            let _ = self.self_remove(&g).await;
            self.drop_group_quiet(&g)?;
        }
        let group = self.keep_if_tree_ok(staged.into_group(&self.provider).map_err(mls)?)?;
        let keys = epoch_secret(&group, &self.provider)?;
        self.net_mut(net)?.devices = Some(GroupRec {
            group_id: B64(gid),
            cur: MailboxCursor::for_epoch(keys),
            prev: None,
            prev_until_ms: 0,
            legacy: None,
            wake: Default::default(),
        });
        self.dirty = true;
        self.sync_group(&GroupRef::Devices(net)).await?;
        self.announce_device(net).await;
        self.maybe_request_history(net).await;
        Ok(())
    }

    /// Send something to my other devices (best effort: nothing to do without a group).
    pub(super) async fn send_devices(&mut self, net: NetworkId, body: AppBody) -> Result<()> {
        if self.net(net)?.devices.is_none() {
            return Ok(());
        }
        let g = GroupRef::Devices(net);
        if self.load_gref(&g)?.members().count() < 2 {
            return Ok(());
        }
        self.send_app(&g, body).await?;
        Ok(())
    }

    /// On joining my devices group: say my name, or an empty one if I have none, so the
    /// devices already there answer with theirs (they said them before I could hear).
    async fn announce_device(&mut self, net: NetworkId) {
        let name = self.state.device_name.clone().unwrap_or_default();
        if let Err(e) = self.send_devices(net, AppBody::DeviceName { name }).await {
            self.report(Some(BufferId::Network(net)), &e);
        }
        self.send_device_id(net).await;
    }

    pub(super) async fn send_device_name(&mut self, net: NetworkId) {
        if let Some(name) = self.state.device_name.clone()
            && let Err(e) = self.send_devices(net, AppBody::DeviceName { name }).await
        {
            self.report(Some(BufferId::Network(net)), &e);
        }
    }

    /// Name this device (shown in `/device list` on my other devices).
    pub async fn set_device_name(&mut self, name: &str) -> Result<()> {
        let name = names::strip_unsafe(name).trim().to_string();
        if name.is_empty() || name.chars().count() > MAX_DEVICE_NAME {
            return Err(ClientError::Invalid(format!(
                "a device name is 1 to {MAX_DEVICE_NAME} characters"
            )));
        }
        self.state.device_name = Some(name);
        self.dirty = true;
        let nets: Vec<NetworkId> = self.state.networks.iter().map(|n| n.id.into()).collect();
        for net in nets {
            self.send_device_name(net).await;
        }
        Ok(())
    }

    /// An app message in my devices group, from `sender_key` (one of my devices: the
    /// group admits nobody else, SPEC §8.4a).
    pub(super) fn apply_devices_body(&mut self, net: NetworkId, sender_key: &[u8], ts_ms: u64, body: AppBody) {
        if sender_key == self.net(net).map(|n| n.sig_pub.0.clone()).unwrap_or_default() {
            return;
        }
        match body {
            AppBody::DeviceName { name } => {
                let name = names::strip_unsafe(&name).trim().chars().take(MAX_DEVICE_NAME).collect::<String>();
                // A device introduces itself when it joins my devices group (with an empty
                // name if it has none). Mine was said before it was there (to an empty
                // group, at linking), so say it again.
                if self.named_to.insert(sender_key.to_vec()) && !self.names_owed.contains(&net) {
                    self.names_owed.push(net);
                }
                if name.is_empty() {
                    return;
                }
                if let Ok(n) = self.net_mut(net) {
                    n.device_names.retain(|(k, _)| k.0 != sender_key);
                    n.device_names.push((B64(sender_key.to_vec()), name));
                    self.dirty = true;
                }
            }
            AppBody::Parted(b) => {
                // SPEC §3.3: with gating on, my devices don't leave the network on another
                // device's word (a stolen one could shed its siblings that way); leaving
                // takes the recovery key and removes them by commit instead.
                if b == SyncBuffer::Network && self.my_gating(net) {
                    self.notice(
                        &BufferId::Network(net),
                        "--",
                        "your other device says it left this network; this one stays (unlinking \
                         devices here takes your recovery key)"
                            .into(),
                    );
                    return;
                }
                // Right away, so this pass's sweep doesn't bring my other device back in.
                if let SyncBuffer::Channel(gid) = &b {
                    self.note_parted(net, gid);
                }
                self.pending_parts.push((net, b));
            }
            AppBody::RecoveryAccount { public_key, proof, gating } => {
                self.note_recovery_account(net, public_key, proof, gating);
            }
            AppBody::ReadMark(m) => self.apply_read_mark(net, m),
            AppBody::ThreadMark(m) => self.apply_thread_mark(net, m),
            AppBody::HistoryRequest { id, since_ms, from } => {
                let mine = self.net(net).map(|n| kdf::fingerprint(&n.sig_pub.0)).ok();
                if (from.is_none() || from == mine) && !self.history_asks.iter().any(|a| a.id == id) {
                    self.history_asks.push(super::devsync::HistoryAsk {
                        net,
                        id,
                        since: since_ms,
                        asker: sender_key.to_vec(),
                        attempts: 0,
                    });
                    self.set_history_transfer(net, sender_key, HistoryTransferState::Pending, None);
                }
            }
            AppBody::HistoryBundle { request, secret, size, sha256 } => {
                let _ = ts_ms;
                if self.net(net).is_ok_and(|n| n.history_requests.contains(&request)) {
                    self.history_gets.push(super::devsync::HistoryGet { net, request, secret, size, sha256 });
                }
            }
            // Account-wide devices (account.rs): who the sender is across networks, and
            // the offer / key package / Welcome exchange, acted on after the pass.
            AppBody::DeviceId { id } => {
                self.note_device_id(net, sender_key, id);
                if self.named_to.insert(sender_key.to_vec()) && !self.names_owed.contains(&net) {
                    self.names_owed.push(net);
                }
            }
            body @ (AppBody::NetworkOffer { .. } | AppBody::NetworkKeyPackage { .. } | AppBody::NetworkWelcome { .. }) => {
                self.account_in.push((net, sender_key.to_vec(), body));
            }
            _ => {}
        }
    }

    // ===================================================================================
    // parting and leaving on every device
    // ===================================================================================

    /// My other device left a channel or the network: do the same here (after the pass,
    /// since parting is async).
    pub(super) async fn apply_pending_parts(&mut self) {
        for (net, b) in std::mem::take(&mut self.pending_parts) {
            let r = match b {
                SyncBuffer::Network => {
                    if self.net(net).is_err() {
                        continue;
                    }
                    self.leave_network_here(net, "you left it on another device", false).await
                }
                SyncBuffer::Channel(gid) => {
                    let Some(id) = ChannelId::from_slice(&gid) else { continue };
                    let buffer = BufferId::Channel { network: net, id };
                    if self.channel(net, &id).is_none() {
                        continue;
                    }
                    // The device that left told the channel; this one just follows.
                    self.part_here(&buffer, Some("left on another device"), false).await
                }
                SyncBuffer::Query(_) => continue,
            };
            if let Err(e) = r {
                self.report(Some(BufferId::Network(net)), &e);
            }
        }
    }

    // ===================================================================================
    // removing a device
    // ===================================================================================

    /// Remove one of my devices from the network (a lost or retired one). Starts a new
    /// generation (SPEC §7.4), so it loses the network secret and write key, and the
    /// cascade takes it out of every channel and query. `fp` is the device's name as
    /// `/device list` shows it (any case), or its fingerprint (or a prefix of at least 8
    /// hex characters). This device: leave the network here only.
    pub async fn remove_device(&mut self, net: NetworkId, fp: &str, recovery_key: Option<&str>) -> Result<()> {
        let fp = fp.trim();
        let mine = self.my_device_keys(net);
        let named = |e: &Self, keys: &[Vec<u8>]| -> Vec<Vec<u8>> {
            keys.iter()
                .filter(|k| !fp.is_empty() && e.device_name_of(net, k).to_lowercase() == fp.to_lowercase())
                .cloned()
                .collect()
        };
        // A fingerprint is hex and spaces, nothing else; anything else can only be a name.
        let is_hex = fp.chars().all(|c| c.is_ascii_hexdigit() || c == ' ');
        let want: String = fp.chars().filter(|c| c.is_ascii_hexdigit()).collect::<String>().to_ascii_lowercase();
        if named(self, &mine).is_empty() && (!is_hex || want.len() < 8) {
            return Err(ClientError::Invalid(if is_hex {
                "give the device's name, or at least 8 hex characters of its fingerprint (see /device list)".into()
            } else {
                format!("none of your devices is called {fp} (see /device list)")
            }));
        }
        self.require_online_net(net, "/device remove")?;
        self.sync_group(&GroupRef::Network(net)).await?;
        let mine = self.my_device_keys(net);
        let mut hits = named(self, &mine);
        let by_name = !hits.is_empty();
        if !by_name && is_hex {
            hits = mine.into_iter().filter(|k| kdf::fingerprint(k).to_hex().starts_with(&want)).collect();
        }
        let key = match hits.as_slice() {
            [one] => one.clone(),
            [] => return Err(ClientError::Invalid(format!("none of your devices has the name or fingerprint {fp}"))),
            _ if by_name => {
                return Err(ClientError::Invalid(format!(
                    "several of your devices are called {fp}; give the fingerprint of the one you mean (see /device list)"
                )));
            }
            _ => return Err(ClientError::Invalid(format!("{fp} matches several of your devices; type more of it"))),
        };
        if key == self.net(net)?.sig_pub.0 {
            let name = self.net(net)?.name.clone();
            // Only this device goes; I'm still there on the others, so no channel hears
            // that I left.
            return self
                .leave_network_here(net, &format!("this device left {name}; your other devices are still on it"), false)
                .await;
        }
        // SPEC §3.3: wherever gating is on for me, the removal needs the recovery key's
        // signed permission. Ask for the key once, for every network the device is on.
        let elsewhere_nets = self.device_networks_elsewhere(net, &key);
        let gated = self.my_gating(net) || elsewhere_nets.iter().any(|o| self.my_gating(*o));
        let account = if gated {
            Some(self.account_key(recovery_key, "removing one of your devices")?)
        } else {
            None
        };
        if let Some(a) = &account
            && self.my_gating(net)
        {
            self.authorize_unlink(net, vec![key.clone()], a).await?;
        }
        if !self.remove_leaf(net, &key).await? {
            return Err(ClientError::Invalid("that device is already gone".into()));
        }
        if let Ok(n) = self.net_mut(net) {
            n.device_names.retain(|(k, _)| k.0 != key);
        }
        self.dirty = true;
        // One account: the device goes from every network I know it on (account.rs).
        let elsewhere = self.remove_device_elsewhere(net, &key, account.as_ref()).await;
        if !elsewhere.is_empty() {
            self.notice(
                &BufferId::Network(net),
                "--",
                format!("that device was also removed from {}", elsewhere.join(", ")),
            );
        }
        Ok(())
    }
}

/// Longest device name (characters).
pub(crate) const MAX_DEVICE_NAME: usize = 40;
