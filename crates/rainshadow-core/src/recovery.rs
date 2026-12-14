//! Account recovery (SPEC §3.3): the recovery key, per-network bindings, signed
//! permissions, recovery links, and the rules that let a member who lost every device (or
//! had one stolen) take their identity back. A child module of `engine`.
//!
//! What a device holds: the account key's *public* half (`State::recovery_account_pk`),
//! learned from its own setup or a sibling. Never the recovery key, except in memory for
//! a few minutes after the user typed it (`Engine::recovery_cache`).

use rainshadow_proto::invite::RecoverLink;
use rainshadow_proto::recovery::{
    self, AccountKey, NetworkKey, RecoveryAction, RecoveryAuth, RecoveryBinding, RecoverySeed,
};

use super::*;
use crate::api::{NetworkRecovery, RecoveryStatus};

/// A typed recovery key is kept in memory this long, so a removal that spans networks (or
/// several recoveries in a row) asks once.
const RECOVERY_CACHE_MS: u64 = 10 * 60 * 1000;
/// A binding that couldn't be published (a member's client doesn't know recovery yet) is
/// tried again, and the reason said again, after this long.
const BIND_RETRY_MS: u64 = 15 * 60 * 1000;
/// Unused permissions kept per member; the oldest go first (a flood from one member).
const MAX_AUTHS_PER_MEMBER: usize = 8;
/// Recovery links last this long on the server, like invites.
const RECOVER_LINK_TTL_SECS: u64 = 7 * 24 * 3600;

impl Engine {
    // ===================================================================================
    // what the log says
    // ===================================================================================

    pub(super) fn binding_of(&self, net: NetworkId, m: &MemberId) -> Option<&RecoveryBinding> {
        self.net(net)
            .ok()?
            .recovery
            .iter()
            .find(|(x, _)| x == m)
            .map(|(_, b)| b)
    }

    pub(super) fn my_binding(&self, net: NetworkId) -> Option<&RecoveryBinding> {
        let me = self.net(net).ok()?.my_member;
        self.binding_of(net, &me)
    }

    /// Removing one of my devices on `net` takes my recovery key.
    pub(super) fn my_gating(&self, net: NetworkId) -> bool {
        self.my_binding(net).is_some_and(|b| b.gating)
    }

    /// Members whose binding has gating on, for the policy.
    pub(super) fn gated_members(n: &NetworkRec) -> Vec<MemberId> {
        n.recovery
            .iter()
            .filter(|(_, b)| b.gating)
            .map(|(m, _)| *m)
            .collect()
    }

    // ===================================================================================
    // status and setup
    // ===================================================================================

    /// Recovery is set up by default at first use (SPEC §3.3): after I create or join a
    /// network, until a key exists or the user says no (`/recovery skip`), the network
    /// buffer suggests one and UIs get [`Event::RecoverySuggested`] to ask.
    pub(super) fn suggest_recovery(&mut self, net: NetworkId) {
        if self.state.recovery_account_pk.is_some() || self.state.recovery_skipped {
            return;
        }
        self.notice(
            &BufferId::Network(net),
            "--",
            "set up a recovery key now: /recovery setup shows a key to write down, once. With it, \
             a stolen device can't remove your others, and a new device can take your identity \
             back if you lose them all. /recovery skip stops this reminder"
                .to_string(),
        );
        self.emit(Event::RecoverySuggested);
    }

    /// `/recovery skip`: don't suggest a recovery key again on this device. `/recovery
    /// setup` still works any time.
    pub fn skip_recovery(&mut self) {
        self.state.recovery_skipped = true;
        self.dirty = true;
    }

    pub fn recovery_status(&self) -> RecoveryStatus {
        let networks = self
            .state
            .networks
            .iter()
            .filter(|n| n.network_secret.is_some())
            .map(|n| {
                let net = NetworkId::from(n.id);
                let b = self.my_binding(net);
                NetworkRecovery {
                    network: net,
                    name: n.name.clone(),
                    bound: b.is_some(),
                    gating: b.is_some_and(|b| b.gating),
                    waiting_on: if b.is_some() {
                        vec![]
                    } else {
                        self.without_recovery(net).unwrap_or_default()
                    },
                }
            })
            .collect();
        RecoveryStatus {
            suggested: self.state.recovery_account_pk.is_none()
                && !self.state.recovery_skipped
                && !self.state.networks.is_empty(),
            set_up: self.state.recovery_account_pk.is_some(),
            set_up_ms: self.state.recovery_setup_ms,
            gating: self.state.recovery_gating.unwrap_or(true),
            key_cached: self
                .recovery_cache
                .as_ref()
                .is_some_and(|(_, until)| now_ms() < *until),
            networks,
        }
    }

    /// Make the account's recovery key: remember its public half, tell my other devices,
    /// and hand the key back to be shown once. Bindings follow on the next passes.
    pub async fn recovery_setup(&mut self) -> Result<String> {
        if self.state.recovery_account_pk.is_some() {
            return Err(ClientError::Invalid(
                "this account already has a recovery key; it was shown once when it was set \
                 up. To replace it you need the old one: /recovery rotate <old key>"
                    .into(),
            ));
        }
        let seed = RecoverySeed::random();
        let account = AccountKey::from_seed(&seed);
        self.state.recovery_account_pk = Some(B64(account.public_key()));
        self.state.recovery_setup_ms = Some(now_ms());
        if self.state.recovery_gating.is_none() {
            self.state.recovery_gating = Some(true);
        }
        self.dirty = true;
        let text = seed.to_text();
        self.recovery_cache = Some((seed, now_ms() + RECOVERY_CACHE_MS));
        let nets: Vec<NetworkId> = self.state.networks.iter().map(|n| n.id.into()).collect();
        for net in nets {
            self.send_recovery_account(net, None).await;
            // Bind right away where it can be done; the pass retries the rest.
            if let Err(e) = self.recovery_pass(net).await {
                self.report(Some(BufferId::Network(net)), &e);
            }
        }
        Ok(text)
    }

    /// Replace the recovery key: a new account key, and on every bound network a new
    /// binding signed by the old network key. Needs the old recovery key.
    pub async fn recovery_rotate(&mut self, old_key: &str) -> Result<String> {
        let old = AccountKey::from_seed(&RecoverySeed::parse(old_key)?);
        if let Some(pk) = &self.state.recovery_account_pk
            && pk.0 != old.public_key()
        {
            return Err(ClientError::Invalid(
                "that isn't this account's current recovery key".into(),
            ));
        }
        // Every binding of mine must open with the old key before anything changes.
        let bound: Vec<NetworkId> = self
            .state
            .networks
            .iter()
            .map(|n| NetworkId::from(n.id))
            .filter(|net| self.my_binding(*net).is_some())
            .collect();
        let mut old_keys = Vec::new();
        for net in &bound {
            old_keys.push((*net, self.network_key(*net, &old)?));
        }
        let seed = RecoverySeed::random();
        let account = AccountKey::from_seed(&seed);
        let new_pk = account.public_key();
        for (net, old_nk) in old_keys {
            let me = self.my_member(net)?;
            let gating = self.my_binding(net).is_some_and(|b| b.gating);
            let nk = NetworkKey::generate();
            let b = nk.bind(&me, &new_pk, gating, Some(&old_nk))?;
            self.publish_binding(net, b).await?;
            let proof = nk.sign_account(&new_pk);
            self.send_recovery_account_with(net, &new_pk, Some(proof)).await;
        }
        self.state.recovery_account_pk = Some(B64(new_pk));
        self.state.recovery_setup_ms = Some(now_ms());
        self.dirty = true;
        let text = seed.to_text();
        self.recovery_cache = Some((seed, now_ms() + RECOVERY_CACHE_MS));
        Ok(text)
    }

    /// Whether removing one of my devices takes the key, for future bindings and, with the
    /// key, for the ones that exist.
    pub async fn set_recovery_gating(&mut self, on: bool, recovery_key: Option<&str>) -> Result<()> {
        let to_change: Vec<NetworkId> = self
            .state
            .networks
            .iter()
            .map(|n| NetworkId::from(n.id))
            .filter(|net| self.my_binding(*net).is_some_and(|b| b.gating != on))
            .collect();
        if !to_change.is_empty() {
            let account = self.account_key(recovery_key, "changing whether unlinking a device takes the key")?;
            for net in to_change {
                let me = self.my_member(net)?;
                let nk = self.network_key(net, &account)?;
                let cur = self.my_binding(net).cloned().expect("filtered on it");
                let b = nk.regate(&me, &cur, on);
                self.publish_binding(net, b).await?;
            }
        }
        self.state.recovery_gating = Some(on);
        self.dirty = true;
        // My other devices bind new networks with the same setting.
        let nets: Vec<NetworkId> = self.state.networks.iter().map(|n| n.id.into()).collect();
        for net in nets {
            self.send_recovery_account(net, None).await;
        }
        Ok(())
    }

    // ===================================================================================
    // the key, when typed
    // ===================================================================================

    /// The account key from a typed recovery key, or from the one typed a few minutes ago.
    /// `what` names the action for the error asking for it.
    pub(super) fn account_key(&mut self, typed: Option<&str>, what: &str) -> Result<AccountKey> {
        let seed = match typed {
            Some(t) => RecoverySeed::parse(t)?,
            None => match &self.recovery_cache {
                Some((s, until)) if now_ms() < *until => s.clone(),
                _ => {
                    self.recovery_cache = None;
                    return Err(ClientError::RecoveryKeyRequired(format!(
                        "{what} needs your recovery key (the 32 characters you wrote down when you set it up)"
                    )));
                }
            },
        };
        let account = AccountKey::from_seed(&seed);
        if let Some(pk) = &self.state.recovery_account_pk
            && pk.0 != account.public_key()
        {
            return Err(ClientError::Invalid("that isn't this account's recovery key".into()));
        }
        self.recovery_cache = Some((seed, now_ms() + RECOVERY_CACHE_MS));
        Ok(account)
    }

    /// My network recovery key on `net`, unsealed from my binding with the account key.
    pub(super) fn network_key(&self, net: NetworkId, account: &AccountKey) -> Result<NetworkKey> {
        let name = self.net(net)?.name.clone();
        let b = self.my_binding(net).ok_or_else(|| {
            ClientError::Invalid(format!("your identity on {name} has no recovery binding yet"))
        })?;
        NetworkKey::unseal(account, b).map_err(|_| {
            ClientError::Invalid(format!("that recovery key doesn't fit your identity on {name}"))
        })
    }

    /// Sign and publish an `Unlink` for `keys` (my devices on `net`), so the removal commit
    /// that follows passes everyone's policy.
    pub(super) async fn authorize_unlink(
        &mut self,
        net: NetworkId,
        keys: Vec<Vec<u8>>,
        account: &AccountKey,
    ) -> Result<RecoveryAuth> {
        let me = self.my_member(net)?;
        let nk = self.network_key(net, account)?;
        let auth = nk.authorize(me, RecoveryAction::Unlink { keys });
        self.send_auth(net, auth.clone()).await?;
        Ok(auth)
    }

    /// Send a permission into the network group and take it into my own state (own
    /// messages aren't read back).
    pub(super) async fn send_auth(&mut self, net: NetworkId, auth: RecoveryAuth) -> Result<()> {
        self.send_app(&GroupRef::Network(net), AppBody::RecoveryAuth(auth.clone()))
            .await?;
        self.note_auth(net, auth);
        Ok(())
    }

    fn note_auth(&mut self, net: NetworkId, auth: RecoveryAuth) {
        let Ok(n) = self.net_mut(net) else { return };
        if n.recovery_auths.iter().any(|a| a.signature == auth.signature) {
            return;
        }
        let member = auth.member;
        n.recovery_auths.push(auth);
        let mine = n.recovery_auths.iter().filter(|a| a.member == member).count();
        if mine > MAX_AUTHS_PER_MEMBER
            && let Some(i) = n.recovery_auths.iter().position(|a| a.member == member)
        {
            n.recovery_auths.remove(i);
        }
        self.dirty = true;
    }

    /// Remove several of my leaves from the network group in one commit.
    pub(super) async fn remove_leaves(&mut self, net: NetworkId, keys: &[Vec<u8>]) -> Result<bool> {
        let targets = keys.to_vec();
        let r = self
            .commit_with(&GroupRef::Network(net), move |grp, p, s| {
                let idx: Vec<LeafNodeIndex> = grp
                    .members()
                    .filter(|m| targets.contains(&m.signature_key))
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
    // the network log
    // ===================================================================================

    pub(super) fn apply_recovery_body(&mut self, net: NetworkId, sender: MemberId, body: AppBody) {
        let b = BufferId::Network(net);
        let Ok(n) = self.net(net) else { return };
        let me = n.my_member;
        match body {
            AppBody::RecoveryCapable => {
                let n = self.net_mut(net).unwrap();
                if !n.recovery_capable.contains(&sender) {
                    n.recovery_capable.push(sender);
                    self.dirty = true;
                }
            }
            AppBody::RecoveryBinding(nb) => {
                if !nb.well_formed() {
                    return;
                }
                let gating = nb.gating;
                let first;
                {
                    let n = self.net_mut(net).unwrap();
                    match n.recovery.iter_mut().find(|(m, _)| *m == sender) {
                        // Only the current key authorizes its own replacement; anything else
                        // (a stolen device re-binding to its own key) is ignored.
                        Some((_, cur)) => {
                            if !nb.replaces(&sender, cur) {
                                return;
                            }
                            *cur = nb;
                            first = false;
                        }
                        None => {
                            n.recovery.push((sender, nb));
                            first = true;
                        }
                    }
                    self.dirty = true;
                }
                if sender == me {
                    let text = if first {
                        format!(
                            "your recovery key now protects your identity here{}",
                            if gating { " (removing one of your devices takes the key)" } else { "" }
                        )
                    } else if gating {
                        "recovery: removing one of your devices here now takes the key".into()
                    } else {
                        "recovery: your devices can remove each other here again without the key".into()
                    };
                    self.notice(&b, "--", text);
                    if let Ok(info) = self.network_info(net) {
                        self.emit(Event::NetworkUpdated(info));
                    }
                }
            }
            AppBody::RecoveryAuth(a) => {
                let Some(binding) = self.binding_of(net, &a.member) else { return };
                if !a.verify(&binding.public_key) {
                    return;
                }
                self.note_auth(net, a);
            }
            AppBody::RecoverySnapshot(list) => {
                // Only right after the inviter's snapshot, only from the inviter. What the
                // joiner saw itself in the meantime stays.
                if !n.recovery_snapshot_open || n.snapshot_from != Some(sender) {
                    return;
                }
                let members = self.network_members(net).unwrap_or_default();
                let n = self.net_mut(net).unwrap();
                n.recovery_snapshot_open = false;
                for (m, nb) in list {
                    if nb.well_formed() && members.contains(&m) && !n.recovery.iter().any(|(x, _)| *x == m) {
                        n.recovery.push((m, nb));
                    }
                }
                self.dirty = true;
            }
            _ => {}
        }
    }

    /// After a network commit: drop the permissions it used. A `Rejoin` whose key is now a
    /// leaf has done its work: the member is back, gating goes on for them, and they are
    /// no longer a former member. An `Unlink` whose keys are all gone is spent.
    pub(super) fn settle_recovery(&mut self, net: NetworkId, after: &[LeafId]) {
        let Ok(n) = self.net(net) else { return };
        if n.recovery_auths.is_empty() {
            return;
        }
        let present = |k: &[u8]| after.iter().any(|l| l.sig == k);
        let mut rejoined: Vec<MemberId> = Vec::new();
        let mut keep: Vec<RecoveryAuth> = Vec::new();
        for a in n.recovery_auths.clone() {
            match &a.action {
                RecoveryAction::Rejoin { key } if present(key) => rejoined.push(a.member),
                RecoveryAction::Unlink { keys } if keys.iter().all(|k| !present(k)) => {}
                _ => keep.push(a),
            }
        }
        if keep.len() == n.recovery_auths.len() {
            return;
        }
        {
            let n = self.net_mut(net).unwrap();
            n.recovery_auths = keep;
            for m in &rejoined {
                n.former_members.retain(|x| x != m);
                if let Some((_, b)) = n.recovery.iter_mut().find(|(x, _)| x == m) {
                    b.gating = true;
                }
            }
            self.dirty = true;
        }
        for m in rejoined {
            let nick = self.display_nick(net, &m);
            self.notice(
                &BufferId::Network(net),
                "--",
                format!("{nick} recovered their identity with their recovery key; their other devices were removed"),
            );
        }
    }

    pub(super) async fn send_recovery_snapshot(&mut self, net: NetworkId) -> Result<()> {
        let list = self.net(net)?.recovery.clone();
        self.send_app(&GroupRef::Network(net), AppBody::RecoverySnapshot(list))
            .await?;
        Ok(())
    }

    /// Tell the network once that my client enforces the recovery rules.
    pub(super) async fn announce_recovery_capable(&mut self, net: NetworkId) -> Result<()> {
        let n = self.net(net)?;
        if n.rc_announced || n.network_secret.is_none() {
            return Ok(());
        }
        self.send_app(&GroupRef::Network(net), AppBody::RecoveryCapable).await?;
        let me = self.my_member(net)?;
        let n = self.net_mut(net)?;
        if !n.recovery_capable.contains(&me) {
            n.recovery_capable.push(me);
        }
        n.rc_announced = true;
        self.dirty = true;
        Ok(())
    }

    /// Nicks of members whose client hasn't said it knows recovery.
    fn without_recovery(&self, net: NetworkId) -> Result<Vec<String>> {
        let n = self.net(net)?;
        let mut members = self.network_members(net)?;
        members.sort();
        members.dedup();
        Ok(members
            .iter()
            .filter(|m| !n.recovery_capable.contains(m))
            .map(|m| self.display_nick(net, m))
            .collect())
    }

    pub(super) fn require_recovery_capable(&self, net: NetworkId) -> Result<()> {
        let old = self.without_recovery(net)?;
        if old.is_empty() {
            return Ok(());
        }
        Err(ClientError::NotPermitted(format!(
            "not yet: {} on this network {} a rainshadow that doesn't know about recovery \
             keys, and would drop off the network. Ask them to update first",
            old.join(", "),
            if old.len() == 1 { "uses" } else { "use" }
        )))
    }

    /// Every pass: announce the capability once, and publish my binding when every member
    /// can follow it. Among my devices, the one with the lowest key does it (SPEC §3.3), so
    /// two of them never race to bind.
    pub(super) async fn recovery_pass(&mut self, net: NetworkId) -> Result<()> {
        let n = self.net(net)?;
        if n.network_secret.is_none() || !n.bootstrapped {
            return Ok(());
        }
        if !n.rc_announced {
            self.announce_recovery_capable(net).await?;
        }
        let Some(pk) = self.state.recovery_account_pk.clone() else {
            return Ok(());
        };
        if self.my_binding(net).is_some() {
            return Ok(());
        }
        let n = self.net(net)?;
        let mine = self.my_device_keys(net);
        if mine.iter().min().is_some_and(|k| *k != n.sig_pub.0) {
            return Ok(()); // another device of mine binds
        }
        if now_ms().saturating_sub(n.recovery_bind_ms) < BIND_RETRY_MS {
            return Ok(());
        }
        self.net_mut(net)?.recovery_bind_ms = now_ms();
        self.dirty = true;
        let waiting = self.without_recovery(net)?;
        if !waiting.is_empty() {
            self.notice(
                &BufferId::Network(net),
                "--",
                format!(
                    "your recovery key can't protect your identity here yet: {} {} a rainshadow \
                     that doesn't know about recovery keys",
                    waiting.join(", "),
                    if waiting.len() == 1 { "uses" } else { "use" }
                ),
            );
            return Ok(());
        }
        let me = self.my_member(net)?;
        let gating = self.state.recovery_gating.unwrap_or(true);
        let nk = NetworkKey::generate();
        let b = nk.bind(&me, &pk.0, gating, None)?;
        self.publish_binding(net, b).await
    }

    /// Send a binding of mine and take it into my own state, as readers will.
    async fn publish_binding(&mut self, net: NetworkId, b: RecoveryBinding) -> Result<()> {
        let me = self.my_member(net)?;
        self.send_app(&GroupRef::Network(net), AppBody::RecoveryBinding(b.clone()))
            .await?;
        self.apply_recovery_body(net, me, AppBody::RecoveryBinding(b));
        Ok(())
    }

    // ===================================================================================
    // my other devices
    // ===================================================================================

    /// A sibling said the account's recovery public key. The first one heard wins; a
    /// different one needs the proof only the (old) recovery key can make.
    pub(super) fn note_recovery_account(
        &mut self,
        net: NetworkId,
        pk: Vec<u8>,
        proof: Option<Vec<u8>>,
        gating: Option<bool>,
    ) {
        if pk.len() != recovery::ACCOUNT_KEY_LEN {
            return;
        }
        match &self.state.recovery_account_pk {
            Some(cur) if cur.0 == pk => {
                // The account's gating setting travels with it, so my devices bind alike.
                if gating.is_some() && gating != self.state.recovery_gating {
                    self.state.recovery_gating = gating;
                    self.dirty = true;
                }
                return;
            }
            Some(_) => {
                let Some(b) = self.my_binding(net) else { return };
                let ok = proof
                    .as_deref()
                    .is_some_and(|p| recovery::verify_account(&b.public_key, &pk, p));
                if !ok {
                    return;
                }
            }
            None => {}
        }
        self.state.recovery_account_pk = Some(B64(pk));
        if self.state.recovery_setup_ms.is_none() {
            self.state.recovery_setup_ms = Some(now_ms());
        }
        if gating.is_some() {
            self.state.recovery_gating = gating;
        }
        self.dirty = true;
        self.notice(
            &BufferId::Network(net),
            "--",
            "your other device set up a recovery key for this account; new networks will be bound to it".into(),
        );
    }

    /// Say my account recovery public key in `net`'s devices group, if I have one.
    pub(super) async fn send_recovery_account(&mut self, net: NetworkId, proof: Option<Vec<u8>>) {
        let Some(pk) = self.state.recovery_account_pk.clone() else { return };
        self.send_recovery_account_with(net, &pk.0, proof).await;
    }

    async fn send_recovery_account_with(&mut self, net: NetworkId, pk: &[u8], proof: Option<Vec<u8>>) {
        if self.net(net).is_ok_and(|n| n.devices.is_none()) {
            return;
        }
        let body = AppBody::RecoveryAccount {
            public_key: pk.to_vec(),
            proof,
            gating: self.state.recovery_gating,
        };
        if let Err(e) = self.send_devices(net, body).await {
            self.report(Some(BufferId::Network(net)), &e);
        }
    }

    // ===================================================================================
    // recovery links
    // ===================================================================================

    /// A member by nick, current or former (someone whose devices were all removed, or who
    /// was made to leave, is former until they recover).
    fn member_by_nick_or_former(&self, net: NetworkId, nick: &str) -> Result<MemberId> {
        let n = self.net(net)?;
        let want = nick.trim().trim_start_matches('@').to_lowercase();
        // One entry per member, whatever their device count.
        let mut members = self.network_members(net)?;
        members.sort();
        members.dedup();
        let hits: Vec<MemberId> = members
            .into_iter()
            .filter(|m| Self::display_nick_in(n, m).to_lowercase() == want)
            .collect();
        if let [one] = hits.as_slice() {
            return Ok(*one);
        }
        n.former_nicks
            .iter()
            .find(|(_, k)| k.to_lowercase() == want)
            .map(|(m, _)| *m)
            .ok_or_else(|| ClientError::NoSuchNick(nick.to_string()))
    }

    /// Issue a recovery link for `nick` (SPEC §3.3): registers an invite key, posts the
    /// member's binding into the link's mailbox for the recovering device to read, and
    /// remembers the link so my client admits the request.
    pub async fn create_recovery_link(&mut self, net: NetworkId, nick: &str) -> Result<String> {
        let n = self.net(net)?;
        if !n.bootstrapped || n.network_secret.is_none() {
            return Err(ClientError::Invalid("network not ready yet".into()));
        }
        self.require_online_net(net, "/recovery link")?;
        self.sync_group(&GroupRef::Network(net)).await?;
        let target = self.member_by_nick_or_former(net, nick)?;
        let me = self.my_member(net)?;
        if target == me {
            return Err(ClientError::Invalid(
                "to take your own identity back, ask someone else on the network for a recovery \
                 link and use it on the new device with /network recover"
                    .into(),
            ));
        }
        let shown = self.display_nick(net, &target);
        let Some(binding) = self.binding_of(net, &target).cloned() else {
            return Err(ClientError::Invalid(format!(
                "{shown} never set up a recovery key here, so there is nothing to recover with; an \
                 op can invite them again as a new member"
            )));
        };
        self.require_recovery_capable(net)?;
        let n = self.net(net)?;
        let secret = Secret32::random();
        let fp = kdf::fingerprint(&n.sig_pub.0);
        let link = RecoverLink::new(&n.server_url, secret.clone(), fp, target)?;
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
            RECOVER_LINK_TTL_SECS,
        )
        .await?;
        // The offer: the binding whose sealed key the recovery key opens.
        let url = self.net(net)?.server_url.clone();
        let il = self.invite_link(&url, &secret)?;
        let p = Payload::RecoveryOffer { binding };
        let mut cursor = MailboxCursor::new(k.clone());
        if let AppendOutcome::Appended { seq, .. } =
            il.append(&k.mailbox, seal::seal(&k.seal, &k.mailbox, &p)?, false).await?
        {
            cursor.my_seqs.insert(seq);
        }
        self.net_mut(net)?.invites.push(InviteRec {
            created_ms: now_ms(),
            secret,
            cursor,
            used: false,
            expires_ms: now_ms() + RECOVER_LINK_TTL_SECS * 1000,
            device: false,
            recovery: Some(target),
            link_requests: vec![],
        });
        self.dirty = true;
        self.notice(
            &BufferId::Network(net),
            "--",
            format!(
                "recovery link made for {shown}: only their recovery key can use it; when they do, \
                 every device they had here is removed"
            ),
        );
        Ok(link.to_url())
    }

    /// On the new device: take back the identity in a recovery link with the recovery key.
    pub async fn recover_network(&mut self, link: &str, recovery_key: Option<&str>, nick: &str) -> Result<()> {
        names::validate_nick(nick)?;
        let link = RecoverLink::parse(link)?;
        let url = link.server_url();
        self.require_online(&url, "recovering an identity")?;
        if let Some(n) = self.state.networks.iter().find(|n| n.my_member == link.member) {
            return Err(ClientError::Invalid(format!(
                "this device already holds that identity (on {}); recovery is for a device that doesn't",
                n.name
            )));
        }
        if self.state.pending_joins.iter().any(|p| p.inviter_fp == link.issuer_fp) {
            return Err(ClientError::Invalid(
                "a request with a link from that device is already waiting".into(),
            ));
        }
        let account = self.account_key(recovery_key, "recovering your identity")?;
        self.ensure_server(&url).await?;
        // The issuer posted the binding first; it opens only with the right recovery key.
        let k = kdf::invite_keys(&link.secret);
        let t = self.raw_link(&url)?;
        let (page, _, _) = self.fetch_page(&t, &k.mailbox, 0).await?;
        let mut binding = None;
        for e in &page.entries {
            if let Ok(Payload::RecoveryOffer { binding: b }) = seal::open(&k.seal, &k.mailbox, &e.sealed)
                && b.well_formed()
                && NetworkKey::unseal(&account, &b).is_ok()
            {
                binding = Some(b);
                break;
            }
        }
        let Some(binding) = binding else {
            return Err(if page.entries.is_empty() {
                ClientError::Invalid(
                    "that recovery link isn't ready (or has expired); ask for a fresh one".into(),
                )
            } else {
                ClientError::Invalid(
                    "this recovery key doesn't belong to the identity in that link".into(),
                )
            });
        };
        let nk = NetworkKey::unseal(&account, &binding)?;
        let me = link.member;
        let (sig_pub, kp_bytes) = self.make_member_kp(me)?;
        let auth = nk.authorize(me, RecoveryAction::Rejoin { key: sig_pub.0.clone() });
        let p = Payload::RecoveryRequest {
            key_package: kp_bytes,
            auth,
            nick: nick.to_string(),
        };
        let il = self.invite_link(&url, &link.secret)?;
        let mut cursor = MailboxCursor::new(k.clone());
        if let AppendOutcome::Appended { seq, .. } =
            il.append(&k.mailbox, seal::seal(&k.seal, &k.mailbox, &p)?, false).await?
        {
            cursor.my_seqs.insert(seq);
        }
        self.state.pending_joins.push(PendingJoin {
            created_ms: now_ms(),
            server_url: url,
            invite_secret: link.secret,
            inviter_fp: link.issuer_fp,
            member: me,
            sig_pub,
            nick: nick.to_string(),
            cursor,
            device: false,
            recover: true,
            link_code: None,
        });
        // This device now knows the account key's public half.
        if self.state.recovery_account_pk.is_none() {
            self.state.recovery_account_pk = Some(B64(account.public_key()));
            self.state.recovery_setup_ms = Some(now_ms());
        }
        self.dirty = true;
        self.emit(Event::Status {
            buffer: BufferId::Status,
            text: format!(
                "recovery request sent; waiting for the device that made the link (fingerprint {}) \
                 to admit this one. Your other devices there will be removed",
                link.issuer_fp.grouped()
            ),
        });
        Ok(())
    }

    /// On the issuing device: a `RecoveryRequest` arrived on a recovery link. Admit the new
    /// leaf under the member's ID and remove every other leaf of theirs, in one commit the
    /// signed permission (sent first) makes everyone accept.
    pub(super) async fn handle_recovery_request(
        &mut self,
        net: NetworkId,
        secret: &Secret32,
        kp_bytes: &[u8],
        auth: RecoveryAuth,
        nick: &str,
    ) -> Result<()> {
        let Some(target) = self
            .net(net)?
            .invites
            .iter()
            .find(|i| &i.secret == secret)
            .and_then(|i| i.recovery)
        else {
            return Ok(());
        };
        let kp = self.parse_kp(kp_bytes)?;
        let ln = kp.leaf_node();
        let leaf = leaf_id(ln.credential(), ln.signature_key().as_slice())
            .ok_or_else(|| ClientError::Mls("recovery key package has no member id".into()))?;
        if leaf.member != target || auth.member != target {
            return Err(ClientError::NotPermitted(
                "ignored a recovery request that isn't for the identity the link was made for".into(),
            ));
        }
        let Some(binding) = self.binding_of(net, &target).cloned() else {
            return Err(ClientError::Invalid("the member's recovery binding is gone".into()));
        };
        if !auth.verify(&binding.public_key) || !auth.rejoins(&leaf.sig) {
            return Err(ClientError::NotPermitted(
                "ignored a recovery request whose permission the member's recovery key didn't sign".into(),
            ));
        }
        self.require_recovery_capable(net)?;
        self.sync_group(&GroupRef::Network(net)).await?;
        self.send_auth(net, auth).await?;
        let w = self
            .commit_with(&GroupRef::Network(net), |g, p, s| {
                let idx: Vec<LeafNodeIndex> = g
                    .members()
                    .filter(|m| member_id_of(&m.credential) == Some(target))
                    .map(|m| m.index)
                    .collect();
                let bundle = g
                    .commit_builder()
                    .propose_adds([kp.clone()])
                    .propose_removals(idx)
                    .load_psks(p.storage())
                    .map_err(mls)?
                    .build(p.rand(), p.crypto(), s, |_| true)
                    .map_err(mls)?
                    .stage_commit(p)
                    .map_err(mls)?;
                let (c, w, _) = bundle.into_messages();
                Ok(Some((c, w)))
            })
            .await?;
        let welcome = w.flatten().ok_or(ClientError::Mls("no welcome produced".into()))?;
        // The newcomer bootstraps from my snapshot, like any joiner (SPEC §7.2).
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
        let seq = match t.append(&k.mailbox, seal::seal(&k.seal, &k.mailbox, &p)?, false).await? {
            AppendOutcome::Appended { seq, .. } => seq,
            AppendOutcome::CommitConflict { .. } => 0,
        };
        let _ = t.t.revoke_invite(&k.mailbox, &kdf::invite_key(secret)).await;
        if let Some(i) = self.net_mut(net)?.invites.iter_mut().find(|i| &i.secret == secret) {
            i.used = true;
            i.cursor.my_seqs.insert(seq);
        }
        self.dirty = true;
        let shown = self.display_nick(net, &target);
        self.notice(
            &BufferId::Network(net),
            "--",
            format!("recovery accepted: {shown} ({nick}) is back on a new device"),
        );
        Ok(())
    }
}
