//! One account on every network (SPEC §3.2 "Account-wide devices"). A child module of
//! `engine`.
//!
//! Linked devices are one person, so the set of networks is the person's, not the
//! device's: whatever network one of my devices is on, the others must end up on too. A
//! device link (`devices.rs`) only ever puts the new device on one network; this module
//! does the rest, and keeps doing it: a network any of my devices creates or joins later
//! reaches all of them.
//!
//! There is no account-wide mailbox or key (the server can't be asked for one, and it
//! would be something it could correlate). Instead, my devices talk through the devices
//! groups they already share. In steady state all of my devices are on every one of my
//! networks, so any one devices group reaches them all.
//!
//! Each device has an ID (random, for life, `State::device_id`) that it tells only its
//! siblings, in each devices group it joins. Keys differ per network, so this is the only
//! way to say "the laptop is on fnet but not on pod". With that, after every poll pass:
//!
//! 1. A device on network N that knows a sibling S from some other devices group, and
//!    doesn't see S's ID among its devices on N, sends `NetworkOffer{N, to: S}` through
//!    that group.
//! 2. S, if it isn't on N, answers `NetworkKeyPackage{N, kp}` the same way: a last-resort
//!    KeyPackage with N's member ID and a fresh key, which it keeps so a repeated offer
//!    gets the same key back.
//! 3. The offerer commits the Add on N (a member may add a leaf with its own member ID,
//!    SPEC §8.4a), sends the `StateSnapshot` in the new epoch like any adder, and carries
//!    the Welcome back as `NetworkWelcome`. Only S can open it.
//! 4. S joins N as a linked device: the sweep brings it into my channels, queries and N's
//!    devices group, where it says its ID, and it asks for its first week of history.
//!
//! Neither device needs the other online at the same time: everything is buffered in the
//! devices group's mailbox. Offers repeat every `OFFER_INTERVAL_MS` while S stays missing,
//! so a message that fell off the server (TTL) is made up for; if S's answer waited longer
//! than `ANSWER_FRESH_MS`, its Welcome is presumed lost and S answers the next offer with a
//! fresh key, naming the old one so the offerer removes that leaf in the same breath.
//!
//! `/device remove` uses the same IDs the other way: a device removed on one network is
//! removed on every network where its ID is known.

use rainshadow_proto::recovery::{RecoveryAction, RecoveryAuth};

use super::*;
use crate::store::PendingDeviceRemoval;
use crate::store::PendingNetJoin;

/// Offer a network to a sibling again after this long with no sign of it there.
const OFFER_INTERVAL_MS: u64 = 15 * 60 * 1000;
/// An answer that has waited this long when the next offer comes is replaced by a fresh
/// key: its Welcome is presumed lost.
const ANSWER_FRESH_MS: u64 = 60 * 60 * 1000;

impl Engine {
    // ===================================================================================
    // who I am to my other devices
    // ===================================================================================

    pub(super) fn device_id(&self) -> [u8; 16] {
        self.state.device_id.unwrap_or([0; 16])
    }

    /// My devices group on `net` exists and has someone besides me in it.
    fn devices_group_ready(&self, net: NetworkId) -> bool {
        self.net(net).is_ok_and(|n| n.devices.is_some())
            && self
                .load_gref(&GroupRef::Devices(net))
                .is_ok_and(|g| g.members().count() >= 2)
    }

    /// Say my device ID in `net`'s devices group (on joining it, and to a newcomer).
    pub(super) async fn send_device_id(&mut self, net: NetworkId) {
        if !self.devices_group_ready(net) {
            return;
        }
        let id = self.device_id();
        match self.send_devices(net, AppBody::DeviceId { id }).await {
            Ok(()) => {
                if let Ok(n) = self.net_mut(net) {
                    n.id_announced = true;
                    self.dirty = true;
                }
            }
            Err(e) => self.report(Some(BufferId::Network(net)), &e),
        }
        // SPEC §3.3: my siblings bind new networks to the same recovery key.
        self.send_recovery_account(net, None).await;
    }

    /// One of my devices said its ID in `net`'s devices group.
    pub(super) fn note_device_id(&mut self, net: NetworkId, key: &[u8], id: [u8; 16]) {
        if let Ok(n) = self.net_mut(net) {
            n.device_ids.retain(|(k, _)| k.0 != key);
            n.device_ids.push((B64(key.to_vec()), id));
            self.dirty = true;
        }
    }

    /// Device IDs of my devices on `net` that I know of, mine included; entries for keys
    /// that are no longer mine there (removed devices) are dropped on the way.
    fn device_ids_on(&mut self, net: NetworkId) -> HashSet<[u8; 16]> {
        let mine = self.my_device_keys(net);
        let mut out = HashSet::new();
        out.insert(self.device_id());
        let mut pruned = false;
        if let Ok(n) = self.net_mut(net) {
            let before = n.device_ids.len();
            n.device_ids.retain(|(k, _)| mine.contains(&k.0));
            pruned = n.device_ids.len() != before;
            out.extend(n.device_ids.iter().map(|(_, id)| *id));
        }
        if pruned {
            self.dirty = true;
        }
        out
    }

    /// What I call the device with ID `id`, as known on `via` (where it said its ID).
    fn sibling_name(&self, id: [u8; 16], via: NetworkId) -> String {
        self.net(via)
            .ok()
            .and_then(|n| n.device_ids.iter().find(|(_, x)| *x == id).map(|(k, _)| k.0.clone()))
            .map(|k| self.device_name_of(via, &k))
            .unwrap_or_else(|| "a device of yours".into())
    }

    /// Siblings I know from any devices group: (device ID, a network whose devices group
    /// reaches it), without duplicates.
    fn known_siblings(&self) -> Vec<([u8; 16], NetworkId)> {
        let me = self.device_id();
        let mut out: Vec<([u8; 16], NetworkId)> = Vec::new();
        for n in &self.state.networks {
            if n.devices.is_none() {
                continue;
            }
            for (_, id) in &n.device_ids {
                if *id != me && !out.iter().any(|(x, _)| x == id) {
                    out.push((*id, n.id.into()));
                }
            }
        }
        out
    }

    // ===================================================================================
    // after every pass
    // ===================================================================================

    pub(super) async fn account_upkeep(&mut self) {
        let nets: Vec<NetworkId> = self.state.networks.iter().map(|n| n.id.into()).collect();
        for net in &nets {
            if self
                .net(*net)
                .is_ok_and(|n| !n.id_announced && !self.is_offline(&n.server_url))
            {
                self.send_device_id(*net).await;
            }
        }
        for (via, sender, body) in std::mem::take(&mut self.account_in) {
            let r = match body {
                AppBody::NetworkOffer {
                    net,
                    server_url,
                    name,
                    member,
                    to,
                } => {
                    self.answer_offer(via, net, server_url, name, member, to)
                        .await
                }
                AppBody::NetworkKeyPackage {
                    net,
                    key_package,
                    replaces,
                } => self.admit_sibling(via, net, &key_package, replaces).await,
                AppBody::NetworkWelcome {
                    net,
                    welcome,
                    server_net,
                } => {
                    if let Some(p) = self
                        .state
                        .pending_net_joins
                        .iter_mut()
                        .find(|p| p.net == net)
                    {
                        p.welcome = Some((welcome, server_net));
                        self.dirty = true;
                    }
                    Ok(())
                }
                _ => Ok(()),
            };
            let _ = sender;
            if let Err(e) = r {
                self.report(Some(BufferId::Network(via)), &e);
            }
        }
        self.join_offered().await;
        self.offer_networks().await;
        self.retry_device_removals().await;
    }

    // ===================================================================================
    // offering (the device that is on the network)
    // ===================================================================================

    /// For every network I'm on, offer it to each sibling I don't see there.
    async fn offer_networks(&mut self) {
        let siblings = self.known_siblings();
        if siblings.is_empty() {
            return;
        }
        let nets: Vec<NetworkId> = self.state.networks.iter().map(|n| n.id.into()).collect();
        let now = now_ms();
        for net in nets {
            let Ok(n) = self.net(net) else { continue };
            if !n.bootstrapped || n.network_secret.is_none() || self.is_offline(&n.server_url) {
                continue;
            }
            let on = self.device_ids_on(net);
            let missing: Vec<([u8; 16], NetworkId)> = siblings
                .iter()
                .filter(|(id, via)| !on.contains(id) && *via != net)
                .filter(|(id, _)| {
                    self.offered
                        .get(&(net.0, *id))
                        .is_none_or(|t| now.saturating_sub(*t) >= OFFER_INTERVAL_MS)
                })
                .copied()
                .collect();
            if missing.is_empty() {
                continue;
            }
            // Someone on the network still runs a client from before devices: adding a
            // second leaf for me would fork them off. Say so, and try again later.
            if let Err(e) = self.require_multi_device(net) {
                let who: Vec<String> = missing.iter().map(|(id, via)| self.sibling_name(*id, *via)).collect();
                for (id, _) in &missing {
                    self.offered.insert((net.0, *id), now);
                }
                let text = format!("{} can't join this network yet: {e}", who.join(", "));
                self.notice(&BufferId::Network(net), "--", text);
                continue;
            }
            let Ok(n) = self.net(net) else { continue };
            let (server_url, name, member) = (n.server_url.clone(), n.name.clone(), n.my_member);
            for (id, via) in missing {
                let offer = AppBody::NetworkOffer {
                    net: net.0,
                    server_url: server_url.clone(),
                    name: name.clone(),
                    member,
                    to: id,
                };
                let first = !self.offered.contains_key(&(net.0, id));
                match self.send_devices(via, offer).await {
                    Ok(()) => {
                        self.offered.insert((net.0, id), now);
                        if first {
                            let who = self.sibling_name(id, via);
                            let text = format!(
                                "offered this network to your device {who}; it joins when it \
                                 next checks in"
                            );
                            self.notice(&BufferId::Network(net), "--", text);
                        }
                    }
                    Err(e) => self.report(Some(BufferId::Network(via)), &e),
                }
            }
        }
    }

    /// A sibling answered an offer with a KeyPackage for `net`: add it under my member ID,
    /// send the snapshot the newcomer bootstraps from, and carry the Welcome back.
    async fn admit_sibling(
        &mut self,
        via: NetworkId,
        gid: [u8; 16],
        kp_bytes: &[u8],
        replaces: Option<Vec<u8>>,
    ) -> Result<()> {
        let net = NetworkId(gid);
        let Ok(n) = self.net(net) else { return Ok(()) };
        if !n.bootstrapped || n.network_secret.is_none() {
            return Ok(()); // the next offer gets another answer
        }
        let me = n.my_member;
        let my_key = n.sig_pub.0.clone();
        let kp = self.parse_kp(kp_bytes)?;
        let ln = kp.leaf_node();
        let leaf = leaf_id(ln.credential(), ln.signature_key().as_slice())
            .ok_or_else(|| ClientError::Mls("device key package has no member id".into()))?;
        if leaf.member != me {
            return Err(ClientError::NotPermitted(
                "ignored a key package from one of your devices that isn't for your identity there"
                    .into(),
            ));
        }
        let mine = self.my_device_keys(net);
        if mine.contains(&leaf.sig) {
            return Ok(()); // already in; its Welcome is (or was) on the way
        }
        self.require_multi_device(net)?;
        // An earlier answer whose Welcome was lost: that leaf is dead, take it out first.
        if let Some(old) = replaces
            && old != my_key
            && mine.contains(&old)
        {
            self.remove_leaf(net, &old).await?;
            if let Ok(n) = self.net_mut(net) {
                n.device_names.retain(|(k, _)| k.0 != old);
                n.device_ids.retain(|(k, _)| k.0 != old);
            }
        }
        let w = self
            .commit_with(&GroupRef::Network(net), |g, p, s| {
                let have: Vec<Vec<u8>> = g.members().map(|m| m.signature_key.clone()).collect();
                if have.contains(&leaf.sig) {
                    return Ok(None);
                }
                let (c, w, _) = g
                    .add_members(p, s, std::slice::from_ref(&kp))
                    .map_err(mls)?;
                Ok(Some((c, Some(w))))
            })
            .await?;
        let Some(Some(welcome)) = w else {
            return Ok(());
        };
        // The new device bootstraps from my snapshot, like any joiner (SPEC §7.2).
        let snap = self.snapshot(net)?;
        self.send_app(&GroupRef::Network(net), AppBody::StateSnapshot(snap))
            .await?;
        let meta = self.net(net)?.dir_meta.clone();
        if !meta.is_empty() {
            self.send_app(&GroupRef::Network(net), AppBody::ChannelMetaSnapshot(meta))
                .await?;
        }
        self.send_former_members(net).await?;
        self.send_recovery_snapshot(net).await?;
        let server_net = self
            .net(net)?
            .server_net
            .ok_or_else(|| ClientError::Invalid("network not ready".into()))?;
        let body = AppBody::NetworkWelcome {
            net: gid,
            welcome: to_bytes(&welcome)?,
            server_net,
        };
        self.send_devices(via, body).await?;
        self.dirty = true;
        // It asks for its first week there once it's in my devices group (SPEC §8.10).
        self.expect_history(net, &leaf.sig);
        self.ensure_devices_group(net).await?;
        Ok(())
    }

    /// Remove one leaf of mine from the network group. False: it was already gone.
    pub(super) async fn remove_leaf(&mut self, net: NetworkId, key: &[u8]) -> Result<bool> {
        let target = key.to_vec();
        let r = self
            .commit_with(&GroupRef::Network(net), move |grp, p, s| {
                let idx: Vec<LeafNodeIndex> = grp
                    .members()
                    .filter(|m| m.signature_key == target)
                    .map(|m| m.index)
                    .collect();
                if idx.is_empty() {
                    return Ok(None);
                }
                let (c, w, _) = grp.remove_members(p, s, &idx).map_err(mls)?;
                Ok(Some((c, w)))
            })
            .await?;
        Ok(r.is_some())
    }

    // ===================================================================================
    // answering (the device that isn't on the network yet)
    // ===================================================================================

    /// A fresh signature key and a last-resort KeyPackage with `member` as its credential
    /// (like a network join, review L1): (public key, encoded KeyPackage).
    pub(super) fn make_member_kp(&self, member: MemberId) -> Result<(B64, Vec<u8>)> {
        let signer = SignatureKeyPair::new(SignatureScheme::ED25519).map_err(mls)?;
        signer.store(self.provider.storage()).map_err(mls)?;
        let cred = CredentialWithKey {
            credential: BasicCredential::new(member.0.to_vec()).into(),
            signature_key: signer.public().into(),
        };
        let kp = KeyPackage::builder()
            .mark_as_last_resort()
            .leaf_node_capabilities(capabilities(&[ExtensionType::LastResort]))
            .build(CS, &self.provider, &signer, cred)
            .map_err(mls)?;
        Ok((
            B64(signer.to_public_vec()),
            to_bytes(&MlsMessageOut::from(kp.key_package().clone()))?,
        ))
    }

    /// One of my devices offered me a network I'm not on: answer with a KeyPackage.
    async fn answer_offer(
        &mut self,
        via: NetworkId,
        gid: [u8; 16],
        server_url: String,
        name: String,
        member: MemberId,
        to: [u8; 16],
    ) -> Result<()> {
        if to != self.device_id() || self.net(NetworkId(gid)).is_ok() {
            return Ok(());
        }
        let now = now_ms();
        let (key_package, replaces) = match self
            .state
            .pending_net_joins
            .iter()
            .position(|p| p.net == gid)
        {
            Some(i) => {
                let p = &self.state.pending_net_joins[i];
                if p.member != member {
                    return Err(ClientError::NotPermitted(
                        "ignored an offer of a network under a different identity than an earlier one".into(),
                    ));
                }
                if p.welcome.is_some() || now.saturating_sub(p.created_ms) < ANSWER_FRESH_MS {
                    (p.key_package.clone(), None)
                } else {
                    // My Welcome never came: a fresh key, and the dead leaf's for removal.
                    let old = p.sig_pub.0.clone();
                    let (sig_pub, kp) = self.make_member_kp(member)?;
                    let p = &mut self.state.pending_net_joins[i];
                    p.sig_pub = sig_pub;
                    p.key_package = kp.clone();
                    p.created_ms = now;
                    p.server_url = server_url;
                    p.name = name;
                    (kp, Some(old))
                }
            }
            None => {
                let (sig_pub, kp) = self.make_member_kp(member)?;
                self.state.pending_net_joins.push(PendingNetJoin {
                    net: gid,
                    server_url,
                    name,
                    member,
                    sig_pub,
                    key_package: kp.clone(),
                    created_ms: now,
                    welcome: None,
                });
                (kp, None)
            }
        };
        self.dirty = true;
        self.send_devices(
            via,
            AppBody::NetworkKeyPackage {
                net: gid,
                key_package,
                replaces,
            },
        )
        .await
    }

    /// Join the networks whose Welcome has arrived (kept until their server answers).
    async fn join_offered(&mut self) {
        let ready: Vec<[u8; 16]> = self
            .state
            .pending_net_joins
            .iter()
            .filter(|p| p.welcome.is_some() && !self.is_offline(&p.server_url))
            .map(|p| p.net)
            .collect();
        for gid in ready {
            if let Err(e) = self.join_one_offered(gid).await {
                self.report(Some(BufferId::Status), &e);
            }
        }
    }

    async fn join_one_offered(&mut self, gid: [u8; 16]) -> Result<()> {
        let Some(p) = self
            .state
            .pending_net_joins
            .iter()
            .find(|p| p.net == gid)
            .cloned()
        else {
            return Ok(());
        };
        let Some((bytes, server_net)) = p.welcome.clone() else {
            return Ok(());
        };
        let drop_welcome = |e: &mut Self| {
            if let Some(p) = e.state.pending_net_joins.iter_mut().find(|p| p.net == gid) {
                p.welcome = None;
                e.dirty = true;
            }
        };
        if self.net(NetworkId(gid)).is_ok() {
            self.state.pending_net_joins.retain(|p| p.net != gid);
            self.dirty = true;
            return Ok(());
        }
        let MlsMessageBodyIn::Welcome(w) = parse_msg(&bytes)?.extract() else {
            drop_welcome(self);
            return Ok(());
        };
        let staged = match self.stage_welcome(w) {
            Ok(Some(s)) => s,
            _ => {
                // Not for the key I'm waiting with (an answer I replaced): wait for the next.
                drop_welcome(self);
                return Ok(());
            }
        };
        let sender = staged.welcome_sender().map_err(mls)?;
        let inviter = member_id_of(sender.credential());
        // From my identity there, with our ciphersuite, and for the network the offer named
        // (not some other group my sibling was talked into sending me).
        if inviter != Some(p.member)
            || staged.group_context().ciphersuite() != CS
            || staged.group_context().group_id().as_slice() != gid
        {
            drop_welcome(self);
            return Err(ClientError::NotPermitted(
                "ignored a Welcome into an offered network that wasn't from your identity \
                 there, or wasn't for that network"
                    .into(),
            ));
        }
        let fp = kdf::fingerprint(sender.signature_key().as_slice());
        // The server first: a Welcome for a server I can't reach keeps until I can.
        self.ensure_server(&p.server_url).await?;
        self.state.pending_net_joins.retain(|p| p.net != gid);
        self.dirty = true;
        // The offer's name is shown until the snapshot brings the real one (review L2).
        let name = names::strip_unsafe(&p.name);
        let j = NetworkJoin {
            server_url: p.server_url.clone(),
            server_net,
            member: p.member,
            sig_pub: p.sig_pub.clone(),
            nick: String::new(),
            name: name.clone(),
            inviter: p.member,
            device: Some(fp),
            recover: false,
        };
        self.adopt_network_welcome(staged, j).await?;
        self.emit(Event::Status {
            buffer: BufferId::Status,
            text: format!("your other device added this one to {name}"),
        });
        Ok(())
    }

    // ===================================================================================
    // removing a device everywhere
    // ===================================================================================

    /// `key` (one of my devices on `net`) was removed there: remove the same device from
    /// every other network where I know it by its ID. Returns the networks it left.
    pub(super) async fn remove_device_elsewhere(
        &mut self,
        net: NetworkId,
        key: &[u8],
        account: Option<&rainshadow_proto::recovery::AccountKey>,
    ) -> Vec<String> {
        let Some(id) = self.net(net).ok().and_then(|n| {
            n.device_ids
                .iter()
                .find(|(k, _)| k.0 == key)
                .map(|(_, id)| *id)
        }) else {
            return vec![];
        };
        if let Ok(n) = self.net_mut(net) {
            n.device_ids.retain(|(k, _)| k.0 != key);
            self.dirty = true;
        }
        let targets: Vec<(NetworkId, Vec<u8>, String)> = self
            .state
            .networks
            .iter()
            .filter(|n| NetworkId::from(n.id) != net)
            .filter_map(|n| {
                let (k, _) = n.device_ids.iter().find(|(_, x)| *x == id)?;
                Some((n.id.into(), k.0.clone(), n.name.clone()))
            })
            .collect();
        let mut left = Vec::new();
        for (o, k, name) in targets {
            // SPEC §3.3: sign the permission now, while the recovery key is at hand, even
            // for a network whose server can't be reached: the retry sends it first.
            let auth = match (self.my_gating(o), account) {
                (true, Some(a)) => match self.network_key(o, a) {
                    Ok(nk) => Some(nk.authorize(
                        self.my_member(o).unwrap_or(MemberId([0; 16])),
                        RecoveryAction::Unlink { keys: vec![k.clone()] },
                    )),
                    Err(e) => {
                        self.report(Some(BufferId::Network(o)), &e);
                        continue;
                    }
                },
                (true, None) => {
                    self.report(
                        Some(BufferId::Network(o)),
                        &ClientError::NotPermitted(format!(
                            "the device stays on {name}: removing it there needs your recovery key"
                        )),
                    );
                    continue;
                }
                (false, _) => None,
            };
            if self.net(o).is_ok_and(|n| self.is_offline(&n.server_url)) {
                self.defer_device_removal(id, o, &name, auth);
                continue;
            }
            if let Some(a) = &auth
                && let Err(e) = self.send_auth(o, a.clone()).await
            {
                self.report(Some(BufferId::Network(o)), &e);
                self.defer_device_removal(id, o, &name, auth);
                continue;
            }
            match self.remove_leaf(o, &k).await {
                Ok(_) => {
                    if let Ok(n) = self.net_mut(o) {
                        n.device_names.retain(|(x, _)| x.0 != k);
                        n.device_ids.retain(|(x, _)| x.0 != k);
                    }
                    self.dirty = true;
                    left.push(name);
                }
                Err(e) => {
                    self.report(Some(BufferId::Network(o)), &e);
                    self.defer_device_removal(id, o, &name, auth);
                }
            }
        }
        left
    }

    /// The other networks `key` (one of my devices on `net`) is known to be on, by its ID.
    pub(super) fn device_networks_elsewhere(&self, net: NetworkId, key: &[u8]) -> Vec<NetworkId> {
        let Some(id) = self
            .net(net)
            .ok()
            .and_then(|n| n.device_ids.iter().find(|(k, _)| k.0 == key).map(|(_, id)| *id))
        else {
            return vec![];
        };
        self.state
            .networks
            .iter()
            .filter(|n| NetworkId::from(n.id) != net && n.device_ids.iter().any(|(_, x)| *x == id))
            .map(|n| n.id.into())
            .collect()
    }

    /// Remember that device `id` still has to go from `net`, and say so: a removed device
    /// that keeps a network because its server blinked would be a stolen device that still
    /// reads (SPEC §3.2). Retried by [`Self::retry_device_removals`].
    fn defer_device_removal(
        &mut self,
        id: [u8; 16],
        net: NetworkId,
        name: &str,
        auth: Option<RecoveryAuth>,
    ) {
        let rec = PendingDeviceRemoval {
            device_id: id,
            net: net.0,
            name: name.to_string(),
            auth,
        };
        if self
            .state
            .pending_device_removals
            .iter()
            .any(|q| q.device_id == rec.device_id && q.net == rec.net)
        {
            return;
        }
        self.state.pending_device_removals.push(rec);
        self.dirty = true;
        self.emit(Event::Status {
            buffer: BufferId::Status,
            text: format!(
                "the device is not yet removed from {name}: its server can't be reached; \
                 trying again every pass"
            ),
        });
    }

    /// Finish device removals that couldn't reach their network's server.
    async fn retry_device_removals(&mut self) {
        for p in self.state.pending_device_removals.clone() {
            let net = NetworkId(p.net);
            let forget = |e: &mut Self| {
                e.state.pending_device_removals.retain(|q| *q != p);
                e.dirty = true;
            };
            let Ok(n) = self.net(net) else {
                forget(self);
                continue;
            };
            if self.is_offline(&n.server_url) {
                continue;
            }
            // Already gone from there (someone else removed it, or the ID was pruned).
            let Some((k, _)) = n.device_ids.iter().find(|(_, x)| *x == p.device_id).cloned() else {
                forget(self);
                continue;
            };
            // SPEC §3.3: the permission signed when the key was typed goes first.
            if let Some(a) = &p.auth
                && let Err(e) = self.send_auth(net, a.clone()).await
            {
                self.report(Some(BufferId::Network(net)), &e);
                continue;
            }
            match self.remove_leaf(net, &k.0).await {
                Ok(_) => {
                    if let Ok(n) = self.net_mut(net) {
                        n.device_names.retain(|(x, _)| x.0 != k.0);
                        n.device_ids.retain(|(x, _)| x.0 != k.0);
                    }
                    forget(self);
                    self.notice(
                        &BufferId::Network(net),
                        "--",
                        format!("removed the device from {} as well", p.name),
                    );
                }
                Err(e) => self.report(Some(BufferId::Network(net)), &e),
            }
        }
    }
}
