//! Webhooks (SPEC §8.12). A child module of `engine` so it can reach the engine's private
//! state.
//!
//! A hook is a channel's: anyone who may manage the channel's directory entry (its creator
//! or a network op; any member, in a secret channel) can add or remove one. Making one is
//! three steps: the server gets the hook's first pointer (`POST /v2/n/hook`), the channel
//! gets the `Hook` app message with everything members need (the delegated key, the token,
//! the attestation seed), and the person gets the hook link for their sealer.
//!
//! From then on the work is keeping the pointer current. Whoever commits in the channel
//! re-points every hook right after the merge ([`Engine::hooks_after_commit`]), and after a
//! commit that removed a leaf also rotates the delegated key, since the removed device held
//! it. Every member checks, on each poll pass, whether its channel moved past what it last
//! pointed, and asks the server where it points before re-pointing itself
//! ([`Engine::hook_upkeep`]): the first member online after a committer that crashed between
//! its commit and its re-point fixes it.
//!
//! Entries arrive in the epoch mailbox like anything else; the envelope's version byte sends
//! them here ([`Engine::process_hook_entry`]), where the epoch's hook key opens them and the
//! attestation says whether a holder of the hook link sealed them.

use rainshadow_proto::api::FEATURE_HOOKS;
use rainshadow_proto::epoch::EpochKeys;
use rainshadow_proto::hook::{
    self, HookAnnounce, HookBody, HookChain, HookCreateRequest, HookDeleteRequest, HookPointer, HookRotate, HookSigner,
    MAX_HOOK_NAME_LEN, POINTER_REFRESH_MS, PointerRequest,
};
use rainshadow_proto::invite::HookLink;

use super::*;
use crate::api::HookInfo;
use crate::store::HookRec;
use crate::transport::HookRepointOutcome;

/// How often a member compares a hook's pointer with the server's while nothing moves.
const HOOK_CHECK_MS: u64 = 10 * 60 * 1000;
/// Delay per rank before re-announcing hooks to a newcomer, so one member does it.
const ANNOUNCE_STAGGER_MS: u64 = 2000;
/// Hooks one channel may have.
pub const MAX_HOOKS_PER_CHANNEL: usize = 16;

/// What one re-point came back with.
enum Put {
    Ok,
    /// The server holds this counter or a later one; `ahead` if later than the channel's
    /// epoch allows.
    Stale { ahead: bool },
    Fork,
    Gone,
}

fn hook_name_ok(name: &str) -> Result<()> {
    if name.is_empty() || name.len() > MAX_HOOK_NAME_LEN {
        return Err(ClientError::Invalid(format!("a hook name is 1 to {MAX_HOOK_NAME_LEN} bytes")));
    }
    if name.chars().any(|c| c.is_whitespace() || c.is_control() || names::is_format_char(c)) {
        return Err(ClientError::Invalid("a hook name has no spaces or control characters".into()));
    }
    Ok(())
}

impl Engine {
    fn hook_channel(&self, buffer: &BufferId, what: &str) -> Result<(NetworkId, ChannelId, ChannelRec)> {
        let BufferId::Channel { network, id } = buffer else {
            return Err(ClientError::Invalid(format!("{what} works in channels")));
        };
        let ch = self.channel(*network, id).cloned().ok_or(ClientError::NoSuchBuffer)?;
        Ok((*network, *id, ch))
    }

    fn channel_mut(&mut self, net: NetworkId, id: &ChannelId) -> Result<&mut ChannelRec> {
        self.net_mut(net)?
            .channels
            .iter_mut()
            .find(|c| cid(c) == *id)
            .ok_or(ClientError::NoSuchBuffer)
    }

    /// Who may add or remove hooks in `ch` (SPEC §8.12): in a listed channel its creator or
    /// a network op; in a secret one any member (the sender of an app message is one).
    fn hook_allowed(&self, net: NetworkId, ch: &ChannelRec, m: &MemberId) -> bool {
        if ch.closed {
            return true;
        }
        let Ok(n) = self.net(net) else { return false };
        n.ops.contains(m) || self.dir_entry(net, &ch.group.group_id.0).is_some_and(|e| e.created_by == *m)
    }

    /// The link a sealer needs for `h` (SPEC §8.12). Only the device that made the hook has
    /// its attestation seed, so only it can show the link.
    fn hook_link(&self, net: NetworkId, h: &HookRec) -> Result<Option<String>> {
        let Some(attest) = &h.attest else { return Ok(None) };
        let url = self.net(net)?.server_url.clone();
        Ok(Some(
            HookLink::new(&url, h.chain.root, h.token.clone(), attest.clone())
                .map_err(|e| ClientError::Invalid(e.to_string()))?
                .to_url(),
        ))
    }

    /// `h`'s pointer at `g`'s current epoch, signed (by the root too if `reclaim` and this
    /// device has it), and its counter.
    fn hook_pointer_for(&self, g: &GroupRef, h: &HookRec, reclaim: bool) -> Result<(PointerRequest, u64)> {
        let rec = self.grec(g)?;
        let epoch = rec.cur.epoch.clone().ok_or_else(|| {
            ClientError::Invalid("this channel's mailbox predates signed epoch mailboxes; rejoin it first".into())
        })?;
        let ek = EpochKeys::derive(epoch.as_bytes());
        let group = self.load_gref(g)?;
        let counter = group.epoch().as_u64().saturating_sub(h.created_epoch);
        let p = HookPointer {
            hook_id: h.id,
            counter,
            hook_pk: hook::epoch_hook_keypair(epoch.as_bytes()).public_key(),
            member_pk: ek.member_pub(),
            join_pk: ek.join_pub(),
            signed_ms: now_ms(),
        };
        let req = match (&h.root, reclaim) {
            (Some(root), true) => PointerRequest::sign_with_root(&p, &ek.member, &h.chain, &h.delegated, root),
            _ => PointerRequest::sign(&p, &ek.member, &h.chain, &h.delegated),
        };
        Ok((req, counter))
    }

    // ----- commands -----

    /// `/hook add <name>`: a webhook delivering into this channel. Returns the hook link to
    /// give the sealer (the `rainshadow-hook` CLI, a GitHub Action step, a small service).
    pub async fn hook_add(&mut self, buffer: &BufferId, name: &str) -> Result<String> {
        hook_name_ok(name)?;
        let (net, id, ch) = self.hook_channel(buffer, "/hook add")?;
        if ch.hooks.iter().any(|h| h.name == name) {
            return Err(ClientError::Invalid(format!("this channel already has a hook named {name}")));
        }
        if ch.hooks.len() >= MAX_HOOKS_PER_CHANNEL {
            return Err(ClientError::Invalid(format!("a channel has at most {MAX_HOOKS_PER_CHANNEL} hooks")));
        }
        self.require_online_net(net, "/hook add")?;
        let g = GroupRef::Channel(net, id);
        self.sync_group(&g).await?;
        let ch = self.channel(net, &id).cloned().ok_or(ClientError::NoSuchBuffer)?;
        let me = self.my_member(net)?;
        if !self.hook_allowed(net, &ch, &me) {
            return Err(ClientError::NotPermitted(
                "only the channel's creator or a network op can add a webhook to a listed channel".into(),
            ));
        }
        let url = self.net(net)?.server_url.clone();
        let info = self.transport_for(&url)?.info().await?;
        if !info.features.iter().any(|f| f == FEATURE_HOOKS) {
            return Err(ClientError::Invalid(
                "this server doesn't take webhooks yet; ask its owner to update it".into(),
            ));
        }
        let root = Secret32::random();
        let delegated = Secret32::random();
        let chain = HookChain::new(&root, &delegated);
        let created_epoch = self.load_gref(&g)?.epoch().as_u64();
        let attest = Secret32::random();
        let mut h = HookRec {
            id: chain.hook_id(),
            name: name.to_string(),
            chain,
            delegated,
            created_epoch,
            token: Secret32::random(),
            attest_pk: hook::public_key(&attest),
            attest: Some(attest),
            wake_pk: [0; 32],
            root: Some(root),
            created_by: me,
            pointed: 0,
            checked_ms: now_ms(),
        };
        let (req, _) = self.hook_pointer_for(&g, &h, false)?;
        let t = self.transport_for_net(net)?;
        let resp = t
            .hook_create(HookCreateRequest {
                pointer: req,
                token_hash: B64(kdf::key_hash(h.token.as_bytes()).to_vec()),
            })
            .await?;
        h.wake_pk = resp
            .wake_pk
            .0
            .as_slice()
            .try_into()
            .map_err(|_| ClientError::Invalid("the server answered with a malformed wake key".into()))?;
        let announce = HookAnnounce {
            hook_id: h.id,
            name: h.name.clone(),
            chain: h.chain.clone(),
            delegated: h.delegated.clone(),
            created_epoch,
            token: h.token.clone(),
            attest_pk: h.attest_pk,
            wake_pk: h.wake_pk,
        };
        self.send_app(&g, AppBody::Hook(announce)).await?;
        let link = self.hook_link(net, &h)?.expect("the maker has the seed");
        self.channel_mut(net, &id)?.hooks.push(h);
        self.dirty = true;
        self.mark_wake_dirty(&g);
        self.notice(buffer, "--", format!("webhook {name} added: its entries will show here as {name}"));
        Ok(link)
    }

    /// `/hook list`: this channel's hooks.
    pub fn hook_list(&self, buffer: &BufferId) -> Result<Vec<HookInfo>> {
        let (net, _, ch) = self.hook_channel(buffer, "/hook list")?;
        let me = self.my_member(net)?;
        ch.hooks
            .iter()
            .map(|h| {
                Ok(HookInfo {
                    name: h.name.clone(),
                    id: rainshadow_proto::b64::encode(&h.id),
                    link: self.hook_link(net, h)?,
                    created_by: self.display_nick(net, &h.created_by),
                    mine: h.created_by == me,
                    rotations: h.chain.certs.len().saturating_sub(1),
                })
            })
            .collect()
    }

    /// `/hook link <name>`: the hook link again (only where the hook was made: the link
    /// holds the attestation seed, which never went to the channel).
    pub fn hook_link_of(&self, buffer: &BufferId, name: &str) -> Result<String> {
        let (net, _, ch) = self.hook_channel(buffer, "/hook link")?;
        let h = ch
            .hooks
            .iter()
            .find(|h| h.name == name)
            .ok_or_else(|| ClientError::Invalid(format!("no hook named {name} here; /hook list shows them")))?;
        self.hook_link(net, h)?.ok_or_else(|| {
            ClientError::NotPermitted(format!(
                "only the device that made {name} has its link ({} made it); remove it and make a new one if the link is lost",
                self.display_nick(net, &h.created_by)
            ))
        })
    }

    /// `/hook remove <name>`: delete the hook at the server and tell the channel.
    pub async fn hook_remove(&mut self, buffer: &BufferId, name: &str) -> Result<()> {
        let (net, id, ch) = self.hook_channel(buffer, "/hook remove")?;
        let h = ch
            .hooks
            .iter()
            .find(|h| h.name == name)
            .cloned()
            .ok_or_else(|| ClientError::Invalid(format!("no hook named {name} here; /hook list shows them")))?;
        self.require_online_net(net, "/hook remove")?;
        let g = GroupRef::Channel(net, id);
        self.sync_group(&g).await?;
        let ch = self.channel(net, &id).cloned().ok_or(ClientError::NoSuchBuffer)?;
        let me = self.my_member(net)?;
        if h.created_by != me && !self.hook_allowed(net, &ch, &me) {
            return Err(ClientError::NotPermitted(
                "only the hook's creator, the channel's creator or a network op can remove it".into(),
            ));
        }
        // The deletion is signed by the current pointer's member key, so point it here first;
        // the hook's maker signs with the root instead, which works whatever the pointer says.
        self.repoint_hooks(&g).await?;
        let (_, counter) = self.hook_pointer_for(&g, &h, false)?;
        let epoch = self.grec(&g)?.cur.epoch.clone().ok_or(ClientError::NoSuchBuffer)?;
        let member = EpochKeys::derive(epoch.as_bytes()).member;
        let (by, key) = match &h.root {
            Some(root) => (HookSigner::Root, root.clone()),
            None => (HookSigner::Member, member),
        };
        let t = self.transport_for_net(net)?;
        match t
            .hook_delete(HookDeleteRequest {
                hook_id: B64(h.id.to_vec()),
                counter,
                by,
                sig: B64(hook::sign_delete(&key, &h.id, counter)),
            })
            .await
        {
            // Already gone at the server: still tell the channel.
            Ok(()) | Err(TransportError::Server { status: 404, .. }) => {}
            Err(TransportError::Server { status: 403, .. }) if by == HookSigner::Member => {
                return Err(ClientError::NotPermitted(
                    "the server's pointer for this hook isn't this channel's (someone moved it): only the device that made the hook can remove it now".into(),
                ));
            }
            Err(e) => return Err(e.into()),
        }
        self.send_app(&g, AppBody::HookRemove { hook_id: h.id }).await?;
        self.channel_mut(net, &id)?.hooks.retain(|x| x.id != h.id);
        self.dirty = true;
        self.mark_wake_dirty(&g);
        self.notice(buffer, "--", format!("webhook {name} removed"));
        Ok(())
    }

    // ----- keeping pointers current -----

    /// After a commit I made in channel `g`: re-point its hooks; if the commit removed a
    /// leaf, rotate their delegated keys first (the removed device held them); if it added
    /// one, announce the hooks again for the newcomer.
    pub(super) async fn hooks_after_commit(&mut self, g: &GroupRef, removed: bool, added: bool) {
        let GroupRef::Channel(net, id) = g else { return };
        if self.channel(*net, id).is_none_or(|c| c.hooks.is_empty()) {
            return;
        }
        if removed && let Err(e) = self.rotate_hooks(g).await {
            self.report(Some(g.buffer()), &e);
        }
        if let Err(e) = self.repoint_hooks(g).await {
            self.report(Some(g.buffer()), &e);
        }
        if added && let Err(e) = self.announce_hooks(g).await {
            self.report(Some(g.buffer()), &e);
        }
    }

    /// Someone else's commit added a leaf to channel `g`: the newcomer has none of the
    /// channel's hooks. One member re-announces them; this device after a delay by its rank
    /// among the members, unless it sees another's announcement first.
    pub(super) fn hooks_joined(&mut self, g: &GroupRef, group: &MlsGroup) {
        let GroupRef::Channel(net, id) = g else { return };
        let Ok(me) = self.my_member(*net) else { return };
        let mut ids = member_ids(group);
        ids.sort();
        ids.dedup();
        let rank = ids.iter().position(|m| *m == me).unwrap_or(0) as u64;
        let Ok(ch) = self.channel_mut(*net, id) else { return };
        if ch.hooks.is_empty() || ch.hooks_announce_ms != 0 {
            return;
        }
        ch.hooks_announce_ms = now_ms() + rank.min(8) * ANNOUNCE_STAGGER_MS;
        self.dirty = true;
    }

    /// Send every hook of `g` as a fresh `Hook` message (for members who joined since).
    async fn announce_hooks(&mut self, g: &GroupRef) -> Result<()> {
        let GroupRef::Channel(net, id) = g else { return Ok(()) };
        let hooks = self.channel(*net, id).map(|c| c.hooks.clone()).unwrap_or_default();
        for h in hooks {
            self.send_app(
                g,
                AppBody::Hook(HookAnnounce {
                    hook_id: h.id,
                    name: h.name,
                    chain: h.chain,
                    delegated: h.delegated,
                    created_epoch: h.created_epoch,
                    token: h.token,
                    attest_pk: h.attest_pk,
                    wake_pk: h.wake_pk,
                }),
            )
            .await?;
        }
        if let Ok(ch) = self.channel_mut(*net, id) {
            ch.hooks_announce_ms = 0;
        }
        self.dirty = true;
        Ok(())
    }

    async fn rotate_hooks(&mut self, g: &GroupRef) -> Result<()> {
        let GroupRef::Channel(net, id) = g else { return Ok(()) };
        let hooks = self.channel(*net, id).map(|c| c.hooks.clone()).unwrap_or_default();
        for h in hooks {
            let next = Secret32::random();
            let Some((chain, cert)) = h.chain.rotate(&h.delegated, &next) else {
                self.notice(
                    &g.buffer(),
                    "!!",
                    format!("webhook {}'s key chain is full: remove it and make a new one", h.name),
                );
                continue;
            };
            self.send_app(
                g,
                AppBody::HookKey(HookRotate {
                    hook_id: h.id,
                    cert,
                    delegated: next.clone(),
                }),
            )
            .await?;
            if let Some(x) = self.channel_mut(*net, id)?.hooks.iter_mut().find(|x| x.id == h.id) {
                x.chain = chain;
                x.delegated = next;
            }
            self.dirty = true;
        }
        Ok(())
    }

    /// Point every hook of `g` at its current epoch (SPEC §8.12).
    pub(super) async fn repoint_hooks(&mut self, g: &GroupRef) -> Result<()> {
        let GroupRef::Channel(net, id) = g else { return Ok(()) };
        let hooks = self.channel(*net, id).map(|c| c.hooks.clone()).unwrap_or_default();
        for h in hooks {
            match self.put_pointer(g, &h, false).await? {
                Put::Ok => {}
                // Stale: someone pointed it at this epoch already, which is fine; or past
                // it, which nobody in this epoch could have signed: someone with an old
                // delegated key moved it (SPEC §8.12). The maker takes it back.
                Put::Stale { ahead } => {
                    if ahead && h.root.is_some() {
                        self.notice(&g.buffer(), "!!", format!("webhook {} was moved past this channel's epoch by someone else; taking it back", h.name));
                        self.reclaim_hook(g, &h).await?;
                    } else if ahead {
                        self.notice(
                            &g.buffer(),
                            "!!",
                            format!("webhook {} points past this channel's epoch: someone else (an ex-member?) moved it; only the device that made it can take it back", h.name),
                        );
                    }
                }
                Put::Fork => {
                    // My chain is behind the server's (I missed a `HookKey`, or mine lost
                    // to another's): nothing I can do until the channel tells me the key.
                    tracing::warn!(target: "rainshadow", "hook {}: my key chain doesn't extend the server's", h.name);
                }
                Put::Gone => self.forget_hook(g, &h.id, "it is gone from the server"),
            }
        }
        Ok(())
    }

    /// One `PUT /v2/n/hook` for `h` at `g`'s current epoch; with `reclaim`, root-signed.
    async fn put_pointer(&mut self, g: &GroupRef, h: &HookRec, reclaim: bool) -> Result<Put> {
        let GroupRef::Channel(net, id) = g else { return Ok(Put::Ok) };
        let t = self.transport_for_net(*net)?;
        let (req, counter) = self.hook_pointer_for(g, h, reclaim)?;
        let out = match t.hook_repoint(req).await {
            Ok(HookRepointOutcome::Ok) => Put::Ok,
            Ok(HookRepointOutcome::Stale) => {
                let ahead = match t.hook_pointer(&h.token, h.id).await {
                    Ok(view) => view.verify(&h.id, &h.chain.root).is_none_or(|(p, _)| p.counter > counter),
                    Err(_) => false,
                };
                Put::Stale { ahead }
            }
            Ok(HookRepointOutcome::Fork) => return Ok(Put::Fork),
            Err(TransportError::Server { status: 404, .. }) => return Ok(Put::Gone),
            Err(e) => return Err(e.into()),
        };
        if let Some(x) = self.channel_mut(*net, id)?.hooks.iter_mut().find(|x| x.id == h.id) {
            x.pointed = counter;
            x.checked_ms = now_ms();
        }
        self.dirty = true;
        Ok(out)
    }

    /// The maker takes hook `h` back: a fresh chain from the root (the stolen delegated key
    /// retired), announced to the channel, and a root-signed pointer at this epoch.
    async fn reclaim_hook(&mut self, g: &GroupRef, h: &HookRec) -> Result<()> {
        let GroupRef::Channel(net, id) = g else { return Ok(()) };
        let Some(root) = &h.root else { return Ok(()) };
        let delegated = Secret32::random();
        let chain = HookChain::new(root, &delegated);
        let fresh = HookRec { chain, delegated, ..h.clone() };
        if let Some(x) = self.channel_mut(*net, id)?.hooks.iter_mut().find(|x| x.id == h.id) {
            *x = fresh.clone();
        }
        self.dirty = true;
        self.announce_hooks(g).await?;
        match self.put_pointer(g, &fresh, true).await? {
            Put::Ok => Ok(()),
            Put::Gone => {
                self.forget_hook(g, &h.id, "it is gone from the server");
                Ok(())
            }
            // A root-signed pointer is never stale or a fork at the server.
            Put::Stale { .. } | Put::Fork => Err(ClientError::Invalid(format!(
                "the server refused the root's pointer for webhook {}",
                h.name
            ))),
        }
    }

    fn forget_hook(&mut self, g: &GroupRef, hook_id: &[u8; 16], why: &str) {
        let GroupRef::Channel(net, id) = g else { return };
        let Ok(ch) = self.channel_mut(*net, id) else { return };
        let Some(i) = ch.hooks.iter().position(|h| h.id == *hook_id) else { return };
        let name = ch.hooks.remove(i).name;
        self.dirty = true;
        self.mark_wake_dirty(g);
        self.notice(&g.buffer(), "--", format!("webhook {name} removed: {why}"));
    }

    /// After each poll of a network: for each hook whose channel moved since this device
    /// last pointed it (or every [`HOOK_CHECK_MS`]), ask the server where it points and
    /// re-point if it is behind. Covers a committer that crashed before re-pointing.
    pub(super) async fn hook_upkeep(&mut self, net: NetworkId) -> Result<()> {
        let n = self.net(net)?;
        if n.network_secret.is_none() || !n.bootstrapped {
            return Ok(());
        }
        let chans: Vec<(ChannelId, Vec<HookRec>, u64)> = n
            .channels
            .iter()
            .filter(|c| !c.hooks.is_empty())
            .map(|c| (cid(c), c.hooks.clone(), c.hooks_announce_ms))
            .collect();
        if chans.is_empty() {
            return Ok(());
        }
        let now = now_ms();
        for (id, hooks, announce_ms) in chans {
            let g = GroupRef::Channel(net, id);
            if announce_ms != 0 && now >= announce_ms {
                self.announce_hooks(&g).await?;
            }
            let Ok(group) = self.load_gref(&g) else { continue };
            let epoch = group.epoch().as_u64();
            for h in hooks {
                let counter = epoch.saturating_sub(h.created_epoch);
                let moved = counter > h.pointed;
                let due = now.saturating_sub(h.checked_ms) >= HOOK_CHECK_MS;
                if !moved && !due {
                    continue;
                }
                let t = self.transport_for_net(net)?;
                let at = match t.hook_pointer(&h.token, h.id).await {
                    Ok(view) => match view.verify(&h.id, &h.chain.root) {
                        Some((public, _)) => Some(public),
                        None => {
                            self.notice(
                                &g.buffer(),
                                "!!",
                                format!(
                                    "the server's pointer for webhook {} doesn't verify against its root key: the server may be substituting hook keys",
                                    h.name
                                ),
                            );
                            None
                        }
                    },
                    // Wrong token or no such hook: it was deleted (by another member, or
                    // the server lost it).
                    Err(TransportError::Unauthorized) => {
                        self.forget_hook(&g, &h.id, "it is gone from the server");
                        continue;
                    }
                    Err(e) => return Err(e.into()),
                };
                match at {
                    // Ahead of the channel: nobody in this epoch could have signed that, so
                    // someone with an old delegated key (an ex-member) moved it (SPEC
                    // §8.12). The maker takes it back with the root; others can only say so.
                    Some(p) if p.counter > counter => {
                        if h.root.is_some() {
                            self.notice(&g.buffer(), "!!", format!("webhook {} was moved past this channel's epoch by someone else; taking it back", h.name));
                            self.reclaim_hook(&g, &h).await?;
                        } else {
                            self.notice(
                                &g.buffer(),
                                "!!",
                                format!("webhook {} points past this channel's epoch: someone else (an ex-member?) moved it; only the device that made it can take it back", h.name),
                            );
                            if let Some(x) = self.channel_mut(net, &id)?.hooks.iter_mut().find(|x| x.id == h.id) {
                                x.checked_ms = now;
                            }
                            self.dirty = true;
                        }
                    }
                    Some(p) if p.counter == counter && now.saturating_sub(p.signed_ms) < POINTER_REFRESH_MS => {
                        if let Some(x) = self.channel_mut(net, &id)?.hooks.iter_mut().find(|x| x.id == h.id) {
                            x.pointed = counter;
                            x.checked_ms = now;
                        }
                        self.dirty = true;
                    }
                    _ => {
                        // Behind (or unverifiable, or signed long enough ago that sealers
                        // would soon refuse it): point it here. Entries that landed in the
                        // previous epoch's mailbox meanwhile are read for another window.
                        if let Ok(gr) = self.grec_mut(&g)
                            && gr.prev.is_some()
                        {
                            gr.prev_until_ms = now + PREV_WINDOW_MS;
                        }
                        self.repoint_hooks(&g).await?;
                    }
                }
            }
        }
        Ok(())
    }

    // ----- receiving -----

    /// A hook app message in channel `g` from `sender` (a verified, bound member).
    pub(super) fn apply_hook_body(&mut self, g: &GroupRef, sender: MemberId, body: AppBody) {
        let GroupRef::Channel(net, id) = g else { return };
        let Some(ch) = self.channel(*net, id).cloned() else { return };
        if !self.hook_allowed(*net, &ch, &sender) {
            return;
        }
        let b = g.buffer();
        let nick = self.display_nick(*net, &sender);
        match body {
            AppBody::Hook(a) => {
                if !a.is_valid() {
                    return;
                }
                if let Some(have) = ch.hooks.iter().find(|h| h.id == a.hook_id) {
                    // A re-announcement: for a newcomer (someone else did it, so I needn't),
                    // or by the maker with a fresh chain from the same root (a reclaim).
                    let reclaim = have.created_by == sender && a.chain.root == have.chain.root && a.chain != have.chain;
                    if let Ok(ch) = self.channel_mut(*net, id) {
                        ch.hooks_announce_ms = 0;
                        if reclaim && let Some(x) = ch.hooks.iter_mut().find(|x| x.id == a.hook_id) {
                            x.chain = a.chain;
                            x.delegated = a.delegated;
                        }
                        self.dirty = true;
                    }
                    return;
                }
                if ch.hooks.iter().any(|h| h.name == a.name) || ch.hooks.len() >= MAX_HOOKS_PER_CHANNEL {
                    return;
                }
                let name = a.name.clone();
                let Ok(ch) = self.channel_mut(*net, id) else { return };
                ch.hooks.push(HookRec {
                    id: a.hook_id,
                    name: a.name,
                    chain: a.chain,
                    delegated: a.delegated,
                    created_epoch: a.created_epoch,
                    token: a.token,
                    attest_pk: a.attest_pk,
                    attest: None,
                    wake_pk: a.wake_pk,
                    root: None,
                    created_by: sender,
                    pointed: 0,
                    checked_ms: 0,
                });
                self.dirty = true;
                self.mark_wake_dirty(g);
                self.notice(&b, "--", format!("{nick} added webhook {name}: its entries will show here as {name}"));
            }
            AppBody::HookKey(r) => {
                let Some(h) = ch.hooks.iter().find(|h| h.id == r.hook_id) else { return };
                // The certificate must be the next link, signed by the current key, for the
                // key whose seed came with it.
                let Some(chain) = h.chain.push_cert(&r.cert, &r.delegated) else { return };
                let Ok(ch) = self.channel_mut(*net, id) else { return };
                if let Some(x) = ch.hooks.iter_mut().find(|x| x.id == r.hook_id) {
                    x.chain = chain;
                    x.delegated = r.delegated;
                }
                self.dirty = true;
            }
            AppBody::HookRemove { hook_id } => {
                let Some(h) = ch.hooks.iter().find(|h| h.id == hook_id) else { return };
                let name = h.name.clone();
                let Ok(ch) = self.channel_mut(*net, id) else { return };
                ch.hooks.retain(|x| x.id != hook_id);
                self.dirty = true;
                self.mark_wake_dirty(g);
                self.notice(&b, "--", format!("{nick} removed webhook {name}"));
            }
            _ => {}
        }
    }

    /// An entry whose envelope version says it is a hook entry (SPEC §8.12): open it with
    /// the epoch's hook key and show it as a line from the hook.
    pub(super) fn process_hook_entry(&mut self, g: &GroupRef, mb: &MailboxCursor, e: &FetchedEntry) -> Outcome {
        let GroupRef::Channel(net, id) = g else {
            return Outcome::Invalid("hook entry outside a channel".into());
        };
        let Some(header) = hook::hook_header(&e.sealed) else {
            return Outcome::Invalid("malformed hook entry".into());
        };
        let Some(h) = self
            .channel(*net, id)
            .and_then(|c| c.hooks.iter().find(|h| h.id == header.hook_id))
            .cloned()
        else {
            return Outcome::Invalid("entry for a hook this channel doesn't have".into());
        };
        let Some(epoch) = mb.epoch.as_ref() else {
            return Outcome::Invalid("hook entry in a mailbox without an epoch".into());
        };
        let kp = hook::epoch_hook_keypair(epoch.as_bytes());
        if header.pk_hash != hook::hook_pk_hash(&kp.public_key()) {
            return Outcome::Invalid("hook entry sealed to another epoch's key".into());
        }
        let opened = match hook::open_hook(&kp, &e.sealed, &h.attest_pk) {
            Ok(o) => o,
            Err(err) => return Outcome::Invalid(format!("hook entry: {err}")),
        };
        let Ok(gid) = self.grec(g).map(|r| r.group_id.0.clone()) else {
            return Outcome::Normal;
        };
        let msg_id = kdf::msg_id(&gid, &MemberId(h.id), &opened.body.encode());
        let text = format_hook(&opened.body, opened.attested);
        self.push_line(
            &g.buffer(),
            StoredLine {
                id: Some(msg_id),
                from: None,
                nick: h.name.clone(),
                ts_ms: opened.body.ts_ms,
                kind: Kind::Privmsg,
                text,
                reply_to: None,
                edited: false,
                reactions: vec![],
                mine: false,
                state: StoredState::Sent,
                file: None,
                change: None,
                sent_ms: None,
            },
        );
        Outcome::Normal
    }
}

// ---------------------------------------------------------------------------------------
// rendering
// ---------------------------------------------------------------------------------------

/// Longest text a hook line shows.
const HOOK_TEXT_LEN: usize = names::MAX_TEXT_LEN - 32;

/// One line of chat for a webhook payload: what the provider's format says, when the
/// formatter knows it (GitHub events, Grafana and Alertmanager alerts, Slack-style
/// `{"text": …}`), plain text as is, anything else by size and type. Unattested entries
/// (sealed without the hook link's attestation seed) say so.
pub(crate) fn format_hook(b: &HookBody, attested: bool) -> String {
    let header = |name: &str| {
        b.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    };
    let ct = b.content_type.to_ascii_lowercase();
    let json_like = ct.starts_with("application/json") || ct.contains("+json") || (ct.is_empty() && b.body.first() == Some(&b'{'));
    let text = if json_like {
        serde_json::from_slice::<serde_json::Value>(&b.body).ok().and_then(|v| {
            header("x-github-event")
                .and_then(|ev| github(ev, &v))
                .or_else(|| grafana(&v))
                .or_else(|| v.get("text").and_then(|t| t.as_str()).map(str::to_string))
                .or_else(|| v.get("message").and_then(|t| t.as_str()).map(str::to_string))
        })
    } else if ct.starts_with("text/") || ct.is_empty() {
        std::str::from_utf8(&b.body).ok().map(str::to_string)
    } else {
        None
    };
    let text = text.unwrap_or_else(|| {
        format!(
            "[{} bytes of {}]",
            b.body.len(),
            if b.content_type.is_empty() { "data" } else { b.content_type.as_str() }
        )
    });
    let mut out: String = text
        .chars()
        .filter(|c| *c == '\n' || !(c.is_control() || names::is_format_char(*c)))
        .collect();
    out = out.trim().to_string();
    if out.is_empty() {
        out = "[empty]".into();
    }
    if out.len() > HOOK_TEXT_LEN {
        let mut end = HOOK_TEXT_LEN;
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
        out.push('…');
    }
    if !attested {
        out.push_str(" (unverified)");
    }
    out
}

fn s<'a>(v: &'a serde_json::Value, path: &[&str]) -> Option<&'a str> {
    let mut cur = v;
    for p in path {
        cur = cur.get(p)?;
    }
    cur.as_str()
}

fn first_line(t: &str) -> &str {
    t.lines().next().unwrap_or("")
}

fn github(event: &str, v: &serde_json::Value) -> Option<String> {
    let repo = s(v, &["repository", "full_name"]).unwrap_or("a repository");
    let who = s(v, &["sender", "login"]).unwrap_or("someone");
    let action = s(v, &["action"]).unwrap_or("");
    Some(match event {
        "ping" => format!("GitHub webhook connected to {repo}"),
        "push" => {
            let branch = s(v, &["ref"]).map(|r| r.rsplit('/').next().unwrap_or(r)).unwrap_or("?");
            let n = v.get("commits").and_then(|c| c.as_array()).map(|a| a.len()).unwrap_or(0);
            let msg = s(v, &["head_commit", "message"]).map(first_line).unwrap_or("");
            let who = s(v, &["pusher", "name"]).unwrap_or(who);
            if n == 0 {
                format!("{who} pushed to {repo}:{branch}")
            } else {
                format!("{who} pushed {n} commit{} to {repo}:{branch}: {msg}", if n == 1 { "" } else { "s" })
            }
        }
        "pull_request" => format!(
            "{who} {action} pull request #{} in {repo}: {} {}",
            v.get("number").and_then(|n| n.as_u64()).unwrap_or(0),
            s(v, &["pull_request", "title"]).unwrap_or(""),
            s(v, &["pull_request", "html_url"]).unwrap_or("")
        ),
        "issues" => format!(
            "{who} {action} issue #{} in {repo}: {} {}",
            s(v, &["issue", "number"]).map(str::to_string).or_else(|| v.get("issue").and_then(|i| i.get("number")).and_then(|n| n.as_u64()).map(|n| n.to_string())).unwrap_or_default(),
            s(v, &["issue", "title"]).unwrap_or(""),
            s(v, &["issue", "html_url"]).unwrap_or("")
        ),
        "issue_comment" => format!(
            "{who} commented on #{} in {repo}: {}",
            v.get("issue").and_then(|i| i.get("number")).and_then(|n| n.as_u64()).unwrap_or(0),
            s(v, &["comment", "body"]).map(first_line).unwrap_or("")
        ),
        "release" => format!(
            "{who} {action} release {} of {repo} {}",
            s(v, &["release", "tag_name"]).unwrap_or(""),
            s(v, &["release", "html_url"]).unwrap_or("")
        ),
        "workflow_run" => format!(
            "workflow {} on {repo}:{} {} {}",
            s(v, &["workflow_run", "name"]).unwrap_or(""),
            s(v, &["workflow_run", "head_branch"]).unwrap_or(""),
            s(v, &["workflow_run", "conclusion"]).or_else(|| s(v, &["workflow_run", "status"])).unwrap_or(action),
            s(v, &["workflow_run", "html_url"]).unwrap_or("")
        ),
        _ if action.is_empty() => format!("{event} on {repo} by {who}"),
        _ => format!("{who} {action} {event} on {repo}"),
    })
}

fn grafana(v: &serde_json::Value) -> Option<String> {
    let alerts = v.get("alerts")?.as_array()?;
    let status = s(v, &["status"]).unwrap_or("alert").to_ascii_uppercase();
    let mut parts: Vec<String> = alerts
        .iter()
        .take(3)
        .map(|a| {
            let name = s(a, &["labels", "alertname"]).unwrap_or("alert");
            let summary = s(a, &["annotations", "summary"])
                .or_else(|| s(a, &["annotations", "description"]))
                .unwrap_or("");
            if summary.is_empty() { name.to_string() } else { format!("{name}: {summary}") }
        })
        .collect();
    if alerts.len() > 3 {
        parts.push(format!("and {} more", alerts.len() - 3));
    }
    Some(format!("[{status}] {}", parts.join("; ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(ct: &str, headers: &[(&str, &str)], json: &str) -> HookBody {
        HookBody::new(
            ct.into(),
            headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            json.as_bytes().to_vec(),
        )
    }

    #[test]
    fn formats_known_providers_and_falls_back() {
        let push = body(
            "application/json",
            &[("X-GitHub-Event", "push")],
            r#"{"ref":"refs/heads/main","pusher":{"name":"orca"},"repository":{"full_name":"jpod/kelp"},"commits":[{},{}],"head_commit":{"message":"Fix the thing\n\nlong body"}}"#,
        );
        assert_eq!(format_hook(&push, true), "orca pushed 2 commits to jpod/kelp:main: Fix the thing");
        let pr = body(
            "application/json; charset=utf-8",
            &[("x-github-event", "pull_request")],
            r#"{"action":"opened","number":7,"sender":{"login":"orca"},"repository":{"full_name":"jpod/kelp"},"pull_request":{"title":"Add fins","html_url":"https://g/7"}}"#,
        );
        assert_eq!(format_hook(&pr, true), "orca opened pull request #7 in jpod/kelp: Add fins https://g/7");
        let grafana = body(
            "application/json",
            &[],
            r#"{"status":"firing","alerts":[{"labels":{"alertname":"DiskFull"},"annotations":{"summary":"/ at 97%"}}]}"#,
        );
        assert_eq!(format_hook(&grafana, true), "[FIRING] DiskFull: / at 97%");
        let slack = body("application/json", &[], r#"{"text":"deploy done"}"#);
        assert_eq!(format_hook(&slack, false), "deploy done (unverified)");
        let plain = body("text/plain", &[], "hello\x07 there");
        assert_eq!(format_hook(&plain, true), "hello there");
        let bin = HookBody::new("application/octet-stream".into(), vec![], vec![0; 10]);
        assert_eq!(format_hook(&bin, true), "[10 bytes of application/octet-stream]");
        let unknown = body("application/json", &[("X-GitHub-Event", "star")], r#"{"action":"created","sender":{"login":"o"},"repository":{"full_name":"r"}}"#);
        assert_eq!(format_hook(&unknown, true), "o created star on r");
        let long = body("text/plain", &[], &"x".repeat(10_000));
        let out = format_hook(&long, true);
        assert!(out.len() <= HOOK_TEXT_LEN + '…'.len_utf8());
        assert!(out.ends_with('…'));
        let empty = body("text/plain", &[], "   ");
        assert_eq!(format_hook(&empty, true), "[empty]");
    }

    #[test]
    fn names_are_checked() {
        assert!(hook_name_ok("github-ci").is_ok());
        assert!(hook_name_ok("").is_err());
        assert!(hook_name_ok("with space").is_err());
        assert!(hook_name_ok(&"x".repeat(MAX_HOOK_NAME_LEN + 1)).is_err());
    }
}
