//! Owner-bound KeyPackage stores and the Welcome inboxes their KeyPackages name (SPEC §3.2,
//! §4, §8.2; issues #3, #4). A child module of `engine` so it can reach the engine's
//! private state.
//!
//! Each device deposits into its own store, signed with its key in the network, so no
//! other member can put junk there or read the count. A store keeps a last-resort
//! KeyPackage, so emptying it doesn't stop anyone from adding the device to a group.
//! Every KeyPackage names a Welcome inbox that only whoever claims it learns; a device
//! makes a new inbox every few days and with every generation, and reads each one until
//! no Welcome can come for it any more.

use openmls::prelude::tls_codec::Serialize as _;
use openmls_traits::signatures::Signer as _;
use openmls_traits::storage::StorageProvider as _;
use rainshadow_proto::api::{KpCountResponse, MAX_KP_PER_DEPOSIT};
use rainshadow_proto::kpstore::Store;

use super::*;
use crate::store::InboxRec;

/// New KeyPackages name a new Welcome inbox at least this often, and with every generation.
const INBOX_ROTATE_MS: u64 = 2 * 24 * 3600 * 1000;
/// An inbox is read this long after a KeyPackage naming it was last deposited: past the
/// server's ttl for the KeyPackage and then for the Welcome (14 days each by default).
const INBOX_KEEP_MS: u64 = 30 * 24 * 3600 * 1000;
/// State from before owner-bound stores reads the member-wide inbox this long.
const LEGACY_INBOX_MS: u64 = INBOX_KEEP_MS;
/// A last resort that was handed out is replaced, but at most this often: someone who keeps
/// claiming it can't make the device mint (and keep) one after another.
const LAST_RESORT_ROTATE_MS: u64 = 24 * 3600 * 1000;

/// A KeyPackage claimed from someone's store, and where its Welcome goes.
pub(crate) struct Claimed {
    pub kp: KeyPackage,
    pub member: MemberId,
    /// The inbox it names. `None` for one from a store from before owner-bound ones: its
    /// Welcome goes to the member-wide inbox.
    pub inbox: Option<Secret32>,
}

/// One of my Welcome inboxes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum InboxRef {
    /// Named in my KeyPackages (by inner ID).
    Mine(MailboxId),
    /// The member-wide one from before, of the current or the previous generation.
    Legacy { prev: bool },
}

impl Engine {
    fn my_store(&self, net: NetworkId) -> Result<Store> {
        let n = self.net(net)?;
        let secret = n.network_secret.clone().ok_or(ClientError::Invalid("network not ready".into()))?;
        Store::derive(&secret, &n.my_member, &n.sig_pub.0)
            .ok_or(ClientError::Invalid("this device's key isn't an Ed25519 key".into()))
    }

    /// My store's inner ID, for the dev panel.
    pub(super) fn my_store_id(&self, net: NetworkId) -> Option<MailboxId> {
        self.my_store(net).ok().map(|s| s.keys.mailbox)
    }

    fn sign_as_owner(&self, net: NetworkId, msg: &[u8]) -> Result<Vec<u8>> {
        self.signer(net)?
            .sign(msg)
            .map_err(|e| ClientError::Mls(format!("signing for my KeyPackage store: {e:?}")))
    }

    /// The inbox new KeyPackages name: the newest, unless it's old or from an earlier
    /// generation (then a new one).
    fn current_inbox(&mut self, net: NetworkId) -> Result<Secret32> {
        let now = now_ms();
        let n = self.net_mut(net)?;
        let generation = n.generation;
        let fresh = n
            .kp
            .inboxes
            .last()
            .is_some_and(|i| i.generation == generation && now < i.created_ms + INBOX_ROTATE_MS);
        if !fresh {
            n.kp.inboxes.push(InboxRec {
                secret: Secret32::random(),
                generation,
                created_ms: now,
                used_ms: now,
                last_resort: false,
                cursor: 0,
            });
        }
        let i = n.kp.inboxes.last_mut().expect("there is one");
        i.used_ms = now;
        let secret = i.secret.clone();
        self.dirty = true;
        Ok(secret)
    }

    /// One KeyPackage (its bytes and TLS-encoded hash reference); its private keys go to
    /// storage.
    fn build_kp(&self, net: NetworkId, last_resort: bool) -> Result<(Vec<u8>, Vec<u8>)> {
        let signer = self.signer(net)?;
        let cred = self.cred(net)?;
        let mut b = KeyPackage::builder().leaf_node_capabilities(capabilities(&[ExtensionType::LastResort]));
        if last_resort {
            b = b.mark_as_last_resort();
        }
        let bundle = b.build(CS, &self.provider, &signer, cred).map_err(mls)?;
        let kp = bundle.key_package();
        let hash = kp.hash_ref(self.provider.crypto()).map_err(mls)?;
        let hash = hash.tls_serialize_detached().map_err(|e| ClientError::Mls(e.to_string()))?;
        Ok((to_bytes(&MlsMessageOut::from(kp.clone()))?, hash))
    }

    /// Deposit `n` one-time KeyPackages into my store, and a new last resort if
    /// `last_resort` (it replaces the one there).
    pub(super) async fn deposit_device_kps(&mut self, net: NetworkId, n: u64, last_resort: bool) -> Result<KpCountResponse> {
        let store = self.my_store(net)?;
        let inbox = self.current_inbox(net)?;
        let seal = |bytes: Vec<u8>| {
            let p = Payload::OwnedKeyPackage { key_package: bytes, inbox: inbox.clone() };
            seal::seal(&store.keys.seal, &store.keys.mailbox, &p)
        };
        let mut sealed = Vec::new();
        for _ in 0..n.min(MAX_KP_PER_DEPOSIT as u64) {
            sealed.push(seal(self.build_kp(net, false)?.0)?);
        }
        let lr = match last_resort {
            true => {
                let (bytes, hash) = self.build_kp(net, true)?;
                Some((seal(bytes)?, hash))
            }
            false => None,
        };
        let lr_sealed = lr.as_ref().map(|(p, _)| p.clone());
        let sig = self.sign_as_owner(net, &store.deposit_message(&sealed, lr_sealed.as_deref()))?;
        let req = store.deposit_request(sealed, lr_sealed, sig);
        let t = self.transport_for_net(net)?;
        let status = t.kp_deposit(&store.keys.mailbox, req).await?;
        if let Some((_, hash)) = lr {
            self.replace_last_resort(net, hash, &inbox)?;
        }
        self.dirty = true;
        Ok(status)
    }

    /// Bookkeeping after a new last resort went into my store: the one it replaced (and its
    /// inbox) is kept for a while for Welcomes already on their way.
    fn replace_last_resort(&mut self, net: NetworkId, hash: Vec<u8>, inbox: &Secret32) -> Result<()> {
        let now = now_ms();
        let n = self.net_mut(net)?;
        if let Some(old) = n.kp.last_resort.replace(B64(hash)) {
            n.kp.retired_last_resorts.push((old, now));
        }
        n.kp.last_resort_ms = now;
        for i in &mut n.kp.inboxes {
            if i.last_resort {
                i.last_resort = false;
                i.used_ms = now;
            }
            if &i.secret == inbox {
                i.last_resort = true;
            }
        }
        self.dirty = true;
        Ok(())
    }

    /// Keep my store at `KP_LOW`..`KP_TARGET` one-time KeyPackages, with a last resort
    /// that hasn't been handed out (replaced at most daily).
    pub(super) async fn top_up_kps(&mut self, net: NetworkId) -> Result<()> {
        let s = self.my_kp_status(net).await?;
        let since = now_ms().saturating_sub(self.net(net)?.kp.last_resort_ms);
        let lr = !s.last_resort || (s.last_resort_used && since > LAST_RESORT_ROTATE_MS);
        let n = if s.count < KP_LOW { KP_TARGET - s.count } else { 0 };
        if n > 0 || lr {
            self.deposit_device_kps(net, n, lr).await?;
        }
        Ok(())
    }

    /// What my store holds (a signed request: nobody else can ask).
    pub(super) async fn my_kp_status(&mut self, net: NetworkId) -> Result<KpCountResponse> {
        let store = self.my_store(net)?;
        let sig = self.sign_as_owner(net, &store.count_message())?;
        let t = self.transport_for_net(net)?;
        Ok(t.kp_count(&store.keys.mailbox, store.count_request(sig)).await?)
    }

    /// State from before owner-bound stores: read the member-wide inbox for a while longer
    /// and fill the new store on this pass. Its KeyPackages can all join a channel with the
    /// invite-only lock (SPEC §8.1a).
    pub(super) fn migrate_kp_stores(&mut self, net: NetworkId) -> Result<()> {
        let n = self.net_mut(net)?;
        if n.kp.owned {
            return Ok(());
        }
        n.kp.owned = true;
        n.kp.legacy_inbox_until_ms = now_ms() + LEGACY_INBOX_MS;
        n.kps_lock_capable = true;
        n.last_kp_check_ms = 0;
        self.dirty = true;
        Ok(())
    }

    /// Claim one valid KeyPackage of `target`'s device with key `want` from the store
    /// `keys`. `token`: the claim token of an owner-bound store; `None` for one from before,
    /// which holds bare KeyPackages.
    async fn claim_one(
        &mut self,
        net: NetworkId,
        keys: &MailboxKeys,
        token: Option<&Secret32>,
        target: MemberId,
        want: &[u8],
    ) -> Result<Option<Claimed>> {
        let t = self.transport_for_net(net)?;
        // A store from before took deposits from anyone holding the network secret: skip
        // KeyPackages that aren't signed by the expected device key, a few at most.
        for _ in 0..KP_CLAIM_TRIES {
            let Some(sealed) = t.kp_claim(&keys.mailbox, token).await? else {
                return Ok(None);
            };
            let (bytes, inbox) = match seal::open(&keys.seal, &keys.mailbox, &sealed) {
                Ok(Payload::OwnedKeyPackage { key_package, inbox }) if token.is_some() => (key_package, Some(inbox)),
                Ok(Payload::KeyPackage(bytes)) if token.is_none() => (bytes, None),
                _ => continue,
            };
            let Ok(kp) = self.parse_kp(&bytes) else { continue };
            let ln = kp.leaf_node();
            let ok = leaf_id(ln.credential(), ln.signature_key().as_slice())
                .is_some_and(|l| l.member == target && l.sig == want);
            if ok {
                return Ok(Some(Claimed { kp, member: target, inbox }));
            }
        }
        Ok(None)
    }

    /// One KeyPackage for each of `target`'s devices whose key is in `want` (all of them if
    /// `None`). Devices with nothing to claim are left out; the caller decides whether none
    /// is an error. Stores from before owner-bound ones are tried after a device's own store
    /// turns up empty, until they have emptied out (SPEC §6.7).
    pub(super) async fn claim_kps(
        &mut self,
        net: NetworkId,
        target: MemberId,
        want: Option<&[Vec<u8>]>,
    ) -> Result<Vec<Claimed>> {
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
            let mut kp = None;
            if let Some(store) = Store::derive(&secret, &target, &key) {
                kp = self.claim_one(net, &store.keys, Some(&store.claim), target, &key).await?;
            }
            if kp.is_none() {
                let old = kdf::kp_device_keys(&secret, &target, &key);
                kp = self.claim_one(net, &old, None, target, &key).await?;
            }
            if kp.is_none() && single {
                let old = kdf::kp_keys(&secret, &target);
                kp = self.claim_one(net, &old, None, target, &key).await?;
            }
            out.extend(kp);
        }
        Ok(out)
    }

    /// Post `welcome` to the inbox each claimed KeyPackage names (once per inbox), padded so
    /// that Welcomes to groups of different sizes look alike (SPEC §5).
    pub(super) async fn deliver_welcome(&mut self, net: NetworkId, claimed: &[Claimed], welcome: &MlsMessageOut) -> Result<()> {
        let secret = self
            .net(net)?
            .network_secret
            .clone()
            .ok_or(ClientError::Invalid("network not ready".into()))?;
        // No label out here: it's inside the Welcome (SPEC §8.2).
        let p = Payload::GroupWelcome { welcome: to_bytes(welcome)? };
        let t = self.transport_for_net(net)?;
        let mut sent: Vec<MailboxId> = Vec::new();
        for c in claimed {
            let k = match &c.inbox {
                Some(s) => kdf::inbox_keys(s),
                None => kdf::welcome_keys(&secret, &c.member),
            };
            if sent.contains(&k.mailbox) {
                continue;
            }
            sent.push(k.mailbox);
            t.append(&k.mailbox, seal::seal_welcome(&k.seal, &k.mailbox, &p)?).await?;
        }
        Ok(())
    }

    /// My Welcome inboxes to read now, with their keys and cursors.
    pub(super) fn welcome_inboxes(&self, net: NetworkId) -> Vec<(InboxRef, MailboxKeys, u64)> {
        let Ok(n) = self.net(net) else { return Vec::new() };
        let now = now_ms();
        let mut out: Vec<(InboxRef, MailboxKeys, u64)> = n
            .kp
            .inboxes
            .iter()
            .map(|i| {
                let k = kdf::inbox_keys(&i.secret);
                (InboxRef::Mine(k.mailbox), k, i.cursor)
            })
            .collect();
        if !n.kp.owned || now < n.kp.legacy_inbox_until_ms {
            if let Some(s) = n.network_secret.as_ref() {
                out.push((InboxRef::Legacy { prev: false }, kdf::welcome_keys(s, &n.my_member), n.welcome_cursor));
            }
            // A lagging inviter may still deliver to the previous generation's inbox.
            if let Some(p) = n.prev_secret.as_ref().filter(|_| now <= n.prev_secret_until_ms) {
                out.push((InboxRef::Legacy { prev: true }, kdf::welcome_keys(p, &n.my_member), n.prev_welcome_cursor));
            }
        }
        out
    }

    pub(super) fn set_inbox_cursor(&mut self, net: NetworkId, r: &InboxRef, cursor: u64) -> Result<()> {
        let n = self.net_mut(net)?;
        match r {
            InboxRef::Legacy { prev: false } => n.welcome_cursor = cursor,
            InboxRef::Legacy { prev: true } => n.prev_welcome_cursor = cursor,
            InboxRef::Mine(id) => {
                if let Some(i) = n.kp.inboxes.iter_mut().find(|i| kdf::inbox_keys(&i.secret).mailbox == *id) {
                    i.cursor = cursor;
                }
            }
        }
        self.dirty = true;
        Ok(())
    }

    /// After a full read of my inboxes: forget the ones no Welcome can come to any more,
    /// and the private keys of last resorts replaced long enough ago.
    pub(super) fn retire_inboxes(&mut self, net: NetworkId) -> Result<()> {
        let now = now_ms();
        let n = self.net_mut(net)?;
        let before = (n.kp.inboxes.len(), n.kp.retired_last_resorts.len());
        let newest = n.kp.inboxes.len().saturating_sub(1);
        let mut idx = 0;
        n.kp.inboxes.retain(|i| {
            let keep = idx == newest || i.last_resort || now < i.used_ms + INBOX_KEEP_MS;
            idx += 1;
            keep
        });
        if n.kp.legacy_inbox_until_ms != 0 && now >= n.kp.legacy_inbox_until_ms {
            n.kp.legacy_inbox_until_ms = 0;
        }
        let (old, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut n.kp.retired_last_resorts)
            .into_iter()
            .partition(|(_, at)| now >= at + INBOX_KEEP_MS);
        n.kp.retired_last_resorts = keep;
        let changed = before != (n.kp.inboxes.len(), n.kp.retired_last_resorts.len());
        for (hash, _) in old {
            if let Ok(r) = openmls::prelude::KeyPackageRef::tls_deserialize_exact(&hash.0) {
                let _ = self.provider.storage().delete_key_package(&r);
            }
        }
        if changed {
            self.dirty = true;
        }
        Ok(())
    }
}
