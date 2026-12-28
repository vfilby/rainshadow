//! Local persisted state (SPEC §9): `state.json` and `history/<buffer>.jsonl`.
//! Owner-only either way (directories 0700, files 0600, review M7); encrypted with the data
//! key when the data dir is encrypted (`atrest`, SPEC §9.1).

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use rainshadow_proto::app::{ChannelAnnouncement, ChannelMeta};
use rainshadow_proto::b64::B64;
use rainshadow_proto::ids::{Fingerprint, MailboxId, MemberId, MsgId, SealKey, Secret32, ServerNetId};
use rainshadow_proto::recovery::{RecoveryAuth, RecoveryBinding};
use rainshadow_proto::kdf::MailboxKeys;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::api::{BufferId, ClientError, NetworkId, Result};

pub(crate) fn storage_err(e: std::io::Error) -> ClientError {
    ClientError::Storage(e.to_string())
}

/// Create `dir` (and parents) if needed and make it owner-only (0700 on unix).
pub fn ensure_private_dir(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir).map_err(storage_err)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(storage_err)?;
    }
    Ok(())
}

/// Write `bytes` to `path` atomically (tmp file + rename). The file is created owner-only
/// (0600 on unix) before any secret is written to it.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        ensure_private_dir(dir)?;
    }
    let tmp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&tmp).map_err(storage_err)?;
    f.write_all(bytes).map_err(storage_err)?;
    f.sync_all().map_err(storage_err)?;
    drop(f);
    std::fs::rename(&tmp, path).map_err(storage_err)
}

/// Create a new owner-only file (0600 from the start) and fsync it. Fails if it exists.
pub(crate) fn write_new_private(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path).map_err(storage_err)?;
    f.write_all(bytes).map_err(storage_err)?;
    f.sync_all().map_err(storage_err)
}

/// `File::try_lock`, except on Android, where std doesn't implement it (it answers
/// "unsupported"): there it's the same `flock(LOCK_EX | LOCK_NB)` std uses on Linux.
#[cfg(not(target_os = "android"))]
fn try_lock(f: &std::fs::File) -> std::result::Result<(), std::fs::TryLockError> {
    f.try_lock()
}

#[cfg(target_os = "android")]
fn try_lock(f: &std::fs::File) -> std::result::Result<(), std::fs::TryLockError> {
    use std::os::fd::AsRawFd;
    // SAFETY: flock on a descriptor this File owns for the duration of the call.
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Ok(());
    }
    let e = std::io::Error::last_os_error();
    if e.raw_os_error() == Some(libc::EWOULDBLOCK) {
        Err(std::fs::TryLockError::WouldBlock)
    } else {
        Err(std::fs::TryLockError::Error(e))
    }
}

/// C5: take an exclusive advisory lock on `<dir>/lock` so two rainshadow clients (TUI and
/// desktop default to the same dir) never write the same state. Held until the returned
/// file is dropped. The file records the holder's pid for the error message.
///
/// The lock is a `flock`, which the kernel drops when the holder exits for any reason, so
/// a `lock` file left behind by a crash is not stale: the next client simply takes it.
/// The pid is only read while someone actually holds the lock. The file is owner-only.
pub fn lock_data_dir(dir: &Path) -> Result<std::fs::File> {
    use std::io::{Read, Seek, Write};
    ensure_private_dir(dir)?;
    let path = dir.join("lock");
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&path).map_err(storage_err)?;
    // Tighten a lock file created by an older build (0644).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = f.set_permissions(std::fs::Permissions::from_mode(0o600));
    }
    match try_lock(&f) {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => {
            let mut pid = String::new();
            let _ = f.read_to_string(&mut pid);
            let pid = pid.trim();
            let who = if pid.is_empty() { String::new() } else { format!(" (pid {pid})") };
            return Err(ClientError::Locked(format!(
                "{} is already open in another rainshadow client{who}; quit it or use a different data dir",
                dir.display()
            )));
        }
        Err(std::fs::TryLockError::Error(e)) => return Err(storage_err(e)),
    }
    f.set_len(0).map_err(storage_err)?;
    f.rewind().map_err(storage_err)?;
    let _ = write!(f, "{}", std::process::id());
    Ok(f)
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Read position in one append-log mailbox.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MailboxCursor {
    pub mailbox: MailboxId,
    pub seal: SealKey,
    /// Last seq processed.
    pub cursor: u64,
    /// Seqs of my own appends not yet passed by `cursor` (skipped when fetched).
    #[serde(default)]
    pub my_seqs: BTreeSet<u64>,
    /// An epoch mailbox I may write to: that epoch's secret `E`, from which its signing
    /// keys come (SPEC §4). `None` for every other mailbox, and for epoch mailboxes saved
    /// by releases before signed epoch mailboxes (see [`GroupRec::legacy`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epoch: Option<Secret32>,
}

impl MailboxCursor {
    pub fn new(keys: MailboxKeys) -> Self {
        Self {
            mailbox: keys.mailbox,
            seal: keys.seal,
            cursor: 0,
            my_seqs: BTreeSet::new(),
            epoch: None,
        }
    }

    /// The mailbox of the epoch whose secret is `epoch` (SPEC §4), as one of its members.
    pub fn for_epoch(epoch: Secret32) -> Self {
        let keys = rainshadow_proto::epoch::EpochKeys::derive(epoch.as_bytes()).keys;
        Self {
            epoch: Some(epoch),
            ..Self::new(keys)
        }
    }

    /// How I sign appends here, if this is an epoch mailbox I'm a member of.
    pub fn writer(&self) -> Option<rainshadow_proto::epoch::EpochWriter> {
        let k = rainshadow_proto::epoch::EpochKeys::derive(self.epoch.as_ref()?.as_bytes());
        Some(rainshadow_proto::epoch::EpochWriter::member(&k))
    }

    /// Advance the cursor, forgetting own seqs that are now behind it.
    pub fn advance(&mut self, seq: u64) {
        if seq > self.cursor {
            self.cursor = seq;
        }
        let c = self.cursor;
        self.my_seqs.retain(|s| *s > c);
    }
}

/// Mailbox state of one MLS group.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GroupRec {
    pub group_id: B64,
    pub cur: MailboxCursor,
    /// Previous epoch's mailbox, polled until `prev_until_ms` for late app messages.
    pub prev: Option<MailboxCursor>,
    #[serde(default)]
    pub prev_until_ms: u64,
    /// The current epoch's mailbox under the ID releases before signed epoch mailboxes
    /// gave it, when this state was saved by one of them (SPEC §6.7). Read to its end once,
    /// commits included, before `cur`; then dropped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy: Option<MailboxCursor>,
    /// Notifications (SPEC §8.9): my cap here and the other members'.
    #[serde(default)]
    pub wake: GroupWake,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GroupWake {
    /// What I last published in this group (`None`: nothing, or retracted).
    pub mine: Option<MyWake>,
    /// The latest live cap of each other member, as they sent it.
    pub peers: Vec<PeerCap>,
    /// Membership changed since I published: publish a fresh cap (ex-members hold the
    /// old one; joiners never saw it).
    pub dirty: bool,
    /// Seed of my wake sender key here (X25519, `AppBody::WakeSender`); `None` until
    /// announced.
    #[serde(default)]
    pub sender_seed: Option<Secret32>,
    /// When I last announced it (ms).
    #[serde(default)]
    pub sender_said_ms: u64,
    /// A cap made after my last announcement came without a slot for me: announce again.
    #[serde(default)]
    pub sender_unheard: bool,
    /// The other devices' wake sender keys here, by device signature key.
    #[serde(default)]
    pub sender_keys: Vec<(B64, [u8; 32])>,
    /// Members I no longer let wake me here (`/notify block`): my caps give them no slot.
    #[serde(default)]
    pub blocked: Vec<MemberId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MyWake {
    pub relay: String,
    pub relay_key_id: u8,
    /// [`PushAddress::key`](rainshadow_proto::wake::PushAddress::key) of `address`: what
    /// retracts the cap at the relay. (Before `address` existed this was the APNs token.)
    pub token: B64,
    /// The APNs environment; `Production` as a placeholder for other addresses. Kept for
    /// files written before `address`.
    pub env: rainshadow_proto::wake::ApnsEnv,
    /// The address the cap was sealed with. `None` in records from before, which were
    /// APNs: `token` and `env` then say it all ([`MyWake::address`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<rainshadow_proto::wake::PushAddress>,
    pub tier: rainshadow_proto::wake::PreviewTier,
    pub level: rainshadow_proto::wake::WakeLevel,
    pub expires_ms: u64,
    /// Seed of this group's notify key (opens previews); `Some` iff tier isn't Activity.
    pub notify_seed: Option<Secret32>,
    /// The sealed cap as published: what previews for it are bound to, and what retracts it
    /// at the relay when it is replaced. `None` for caps stored before retraction existed
    /// (republished on the next upkeep).
    #[serde(default)]
    pub cap: Option<B64>,
    /// Published with sender slots (SPEC §8.9). Caps from before are republished.
    #[serde(default)]
    pub sender_bound: bool,
    /// The slots this cap gave the channel's webhooks (SPEC §8.12): what a member registers
    /// at the server so it can wake this device for their entries.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hook_slots: Vec<HookSlot>,
}

impl MyWake {
    /// The address this cap was sealed with.
    pub fn address(&self) -> rainshadow_proto::wake::PushAddress {
        self.address.clone().unwrap_or_else(|| rainshadow_proto::wake::PushAddress::Apns {
            token: self.token.0.clone(),
            env: self.env,
        })
    }
}

/// A webhook's slot in a wake cap (SPEC §8.12): the issue's ephemeral key, the slot index
/// and the token masked for the hook's wake key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookSlot {
    pub hook: [u8; 16],
    pub epk: [u8; 32],
    pub slot: u16,
    pub sealed: [u8; 16],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PeerCap {
    pub member: MemberId,
    /// The device's signature key (SPEC §3.2); `None` for caps stored before devices.
    #[serde(default)]
    pub device: Option<B64>,
    pub cap: B64,
    pub relay: String,
    pub tier: rainshadow_proto::wake::PreviewTier,
    pub notify_pk: Option<B64>,
    pub level: rainshadow_proto::wake::WakeLevel,
    pub expires_ms: u64,
    /// My slot in this cap and its token; `None`: the publisher gave me none, so I can't
    /// wake them through it.
    #[serde(default)]
    pub slot: Option<(u16, B64)>,
    /// The channel's webhooks' slots in it (SPEC §8.12).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hook_slots: Vec<HookSlot>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChannelRec {
    /// The group label's name. Not an identity: the group ID is (SPEC §8.2a).
    pub name: String,
    pub group: GroupRec,
    /// Closed channel: not in the directory, joined only by invitation (SPEC §8.2).
    #[serde(alias = "invite_only")]
    pub closed: bool,
    pub topic: String,
    /// Webhooks delivering into this channel (SPEC §8.12). Empty in older data dirs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hooks: Vec<HookRec>,
    /// Someone joined and may not know the hooks: when (ms) this device re-announces them,
    /// unless another member does first. 0 = nothing pending.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub hooks_announce_ms: u64,
}

fn is_zero(v: &u64) -> bool {
    *v == 0
}

/// A webhook of a channel, as every member keeps it (SPEC §8.12): what the `Hook` app
/// message carried, plus, on the creator's device, the root seed.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HookRec {
    pub id: [u8; 16],
    pub name: String,
    pub chain: rainshadow_proto::hook::HookChain,
    /// Seed of the chain's newest key.
    pub delegated: Secret32,
    pub created_epoch: u64,
    pub token: Secret32,
    /// The attestation public key (what entries are checked against).
    pub attest_pk: [u8; 32],
    /// The attestation seed: only where the hook was made (it is in the hook link).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attest: Option<Secret32>,
    pub wake_pk: [u8; 32],
    /// The root seed: only where the hook was made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<Secret32>,
    pub created_by: MemberId,
    /// The counter this device last pointed the server at, or saw it at.
    #[serde(default)]
    pub pointed: u64,
    /// When the pointer was last checked against the server (ms).
    #[serde(default)]
    pub checked_ms: u64,
    /// Hash of the wake registrations this device last sent the server for it (SPEC §8.9).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wake_sent: Option<[u8; 32]>,
    /// When the server first answered that it doesn't know the hook (ms); 0 = it does.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub missing_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct QueryRec {
    pub peer: MemberId,
    pub group: GroupRec,
    #[serde(default)]
    pub topic: String,
    /// I created this group (vs. accepted the peer's Welcome). Only a group I created can
    /// lose a simultaneous-open tie-break (SPEC §8.3).
    #[serde(default)]
    pub created_by_me: bool,
    /// Closed on this device (`/part`, `/close`): the buffer is hidden but the group is
    /// kept, so the peer's next message and my next `/query` land in the group we share
    /// (SPEC §8.3). A new line in it, or `/query`, shows it again.
    #[serde(default)]
    pub hidden: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InviteRec {
    /// ms since epoch; 0 for invites made before this field existed.
    #[serde(default)]
    pub created_ms: u64,
    pub secret: Secret32,
    pub cursor: MailboxCursor,
    pub used: bool,
    /// When its key stops working on the server (ms); 0 = never registered.
    #[serde(default)]
    pub expires_ms: u64,
    /// A device link (SPEC §3.2), not a network invite: accepted only for my own member ID.
    #[serde(default)]
    pub device: bool,
    /// A recovery link (SPEC §3.3) for this member: accepts a `RecoveryRequest` for their
    /// ID that their recovery key signed.
    #[serde(default)]
    pub recovery: Option<MemberId>,
    /// A device link's requests waiting for their confirmation code (SPEC §3.2).
    #[serde(default)]
    pub link_requests: Vec<LinkRequest>,
}

/// A device that asked to be added on one of my device links, not yet confirmed.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LinkRequest {
    pub key_package: B64,
    /// Its signature key (from the KeyPackage).
    pub key: B64,
    pub name: String,
    /// The nonce I sent back for it (`LinkChallenge`); the code derives from it.
    pub nonce: Secret32,
    pub at_ms: u64,
}

/// A member's picture (SPEC §8.14): its ID (`files/avatar-<id>.bin`), or `None` once
/// cleared, and when they set it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvatarRec {
    pub id: Option<String>,
    pub set_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NetworkRec {
    pub id: NetworkIdS,
    pub name: String,
    pub server_url: String,
    pub my_member: MemberId,
    pub sig_pub: B64,
    pub my_nick: String,
    /// The network's ID on its server (SPEC §7.1). Joiners get it from the JoinAccept.
    #[serde(default)]
    pub server_net: Option<ServerNetId>,
    /// Generation of `network_secret` and `write_key` (SPEC §7.4).
    #[serde(default)]
    pub generation: u32,
    /// None until the StateSnapshot arrives (joiners).
    pub network_secret: Option<Secret32>,
    /// Authorizes writes in the network's scope. None until the snapshot (joiners).
    #[serde(default)]
    pub write_key: Option<Secret32>,
    /// The previous generation's key: registers the current one's hash as its successor.
    #[serde(default)]
    pub prev_write_key: Option<Secret32>,
    /// The current key's registration on the server is confirmed.
    #[serde(default)]
    pub key_registered: bool,
    /// The previous generation's network secret, while its Welcome inbox is still polled
    /// (until `prev_secret_until_ms`), with that inbox's cursor.
    #[serde(default)]
    pub prev_secret: Option<Secret32>,
    #[serde(default)]
    pub prev_secret_until_ms: u64,
    #[serde(default)]
    pub prev_welcome_cursor: u64,
    /// Open channels' join slots moved with a rotation: republish where missing.
    #[serde(default)]
    pub republish_joins: bool,
    /// Last `GET key` status check (ms).
    #[serde(default)]
    pub last_key_check_ms: u64,
    /// A rekey is due at this time (ms): our key is expiring without a rotation we know of.
    #[serde(default)]
    pub rekey_at_ms: Option<u64>,
    /// Nick claims in claim order (earlier claimant wins collisions).
    pub nicks: Vec<(MemberId, String)>,
    pub ops: Vec<MemberId>,
    pub directory: Vec<ChannelAnnouncement>,
    pub group: GroupRec,
    pub channels: Vec<ChannelRec>,
    pub queries: Vec<QueryRec>,
    pub invites: Vec<InviteRec>,
    pub welcome_cursor: u64,
    /// Nick announced and KPs deposited.
    pub bootstrapped: bool,
    /// Joined via invite (emit NetworkJoined at bootstrap).
    pub joined_via_invite: bool,
    #[serde(default)]
    pub last_kp_check_ms: u64,
    /// Joiners: the inviter (Welcome sender matching the link's fingerprint). The only
    /// member whose `StateSnapshot` is accepted (SPEC §7.2).
    #[serde(default)]
    pub snapshot_from: Option<MemberId>,
    /// Directory metadata of listed channels by group ID: invite-only, group (SPEC §8.1a).
    /// Entries for group IDs that left the directory are dropped with them.
    #[serde(default)]
    pub dir_meta: Vec<ChannelMeta>,
    /// Joiners: the inviter's `ChannelMetaSnapshot` (sent right after the snapshot) is still
    /// expected. Set when the snapshot is applied, cleared by the first one accepted.
    #[serde(default)]
    pub meta_snapshot_open: bool,
    /// SPEC §3.2: my devices group on this network (read positions, history), once I have
    /// more than one device.
    #[serde(default)]
    pub devices: Option<GroupRec>,
    /// Members whose client announced `MultiDevice`. Devices can be linked once all have.
    #[serde(default)]
    pub multi_device: Vec<MemberId>,
    /// I announced `MultiDevice` here.
    #[serde(default)]
    pub md_announced: bool,
    /// Members that said they are bots, with their description (SPEC §8.13).
    #[serde(default)]
    pub bots: Vec<(MemberId, String)>,
    /// I announced `Bot` here (bots only; reset when someone joins).
    #[serde(default)]
    pub bot_announced: bool,
    /// Members' pictures (SPEC §8.14), the newest `set_ms` each.
    #[serde(default)]
    pub avatars: Vec<(MemberId, AvatarRec)>,
    /// I said my picture here since the last newcomer (reset when someone joins or links a
    /// device, or when it changes).
    #[serde(default)]
    pub avatar_announced: bool,
    /// My KeyPackage stores hold only KeyPackages that can join a channel with the
    /// invite-only lock (SPEC §8.1a). False in state from before the lock: those stores are
    /// emptied and refilled once.
    #[serde(default)]
    pub kps_lock_capable: bool,
    /// Names of my devices by signature key (from `DeviceName`).
    #[serde(default)]
    pub device_names: Vec<(B64, String)>,
    /// This device joined by a device link: its nick comes from the snapshot.
    #[serde(default)]
    pub linked_device: bool,
    /// Ask for history since this time (ms) once the devices group is up (SPEC §8.10).
    #[serde(default)]
    pub history_wanted: Option<u64>,
    /// The device that linked me: asked for history first.
    #[serde(default)]
    pub linked_by: Option<Fingerprint>,
    /// History requests I sent and haven't had an answer to.
    #[serde(default)]
    pub history_requests: Vec<[u8; 16]>,
    /// Channels I left on purpose (group ID, until ms): my other devices' Welcomes back
    /// into them are refused while they catch up with the `Parted`.
    #[serde(default)]
    pub parted: Vec<(B64, u64)>,
    /// My devices' IDs by signature key on this network (from `DeviceId`): what lets me
    /// tell which sibling is missing from which network (SPEC §3.2).
    #[serde(default)]
    pub device_ids: Vec<(B64, [u8; 16])>,
    /// I said my device ID in this network's devices group.
    #[serde(default)]
    pub id_announced: bool,
    /// New members whose Add I saw and who haven't sent a `Nick` yet, with when (ms). An
    /// op's client removes one that stays silent past `GHOST_LEAF_MS` (SPEC §7.4).
    #[serde(default)]
    pub silent_since: Vec<(MemberId, u64)>,
    /// Member IDs that left or were removed from the network (SPEC §7.3): appended on
    /// every network commit that drops a member's last leaf, and taken from the inviter's
    /// `FormerMembersSnapshot` by joiners. A network Add of one of these is rejected
    /// (§8.4a), so an op can't give a kicked member's ID (and their messages) to a new key.
    #[serde(default)]
    pub former_members: Vec<MemberId>,
    /// Joiners: the inviter's `FormerMembersSnapshot` is still expected. Set when the
    /// snapshot is applied, cleared by the first one accepted.
    #[serde(default)]
    pub former_snapshot_open: bool,
    /// How former members were shown when they left, for the seams that still name them
    /// (the cascade settles "removing X" after the kick). Not claims: a leaver's entry is
    /// pruned from `nicks`, so a later claimant of the same nick gets it plain.
    #[serde(default)]
    pub former_nicks: Vec<(MemberId, String)>,
    /// Welcomes in my inbox that matched none of my KeyPackages while this is my only
    /// device (SPEC §3.2): each one is a KeyPackage of mine that a Welcome staged before
    /// used up, which a server handing one KeyPackage to two claimers would cause.
    #[serde(default)]
    pub unmatched_welcomes: u32,
    /// Account recovery (SPEC §3.3): each member's recovery binding on this network, from
    /// the network log (and the adder's `RecoverySnapshot` for joiners).
    #[serde(default)]
    pub recovery: Vec<(MemberId, RecoveryBinding)>,
    /// Permissions signed by members' recovery keys, verified when read and dropped once a
    /// commit has used them (SPEC §8.4a).
    #[serde(default)]
    pub recovery_auths: Vec<RecoveryAuth>,
    /// Members whose client announced `RecoveryCapable`. Bindings are published once all have.
    #[serde(default)]
    pub recovery_capable: Vec<MemberId>,
    /// I announced `RecoveryCapable` here.
    #[serde(default)]
    pub rc_announced: bool,
    /// Joiners: the inviter's `RecoverySnapshot` is still expected.
    #[serde(default)]
    pub recovery_snapshot_open: bool,
    /// When this device last tried to publish my binding here (ms).
    #[serde(default)]
    pub recovery_bind_ms: u64,
    /// Cross-group epoch gossip (SPEC §8.11).
    #[serde(default)]
    pub epoch_gossip: EpochGossip,
    /// Rejected entries in my open channels' current epochs, to move a channel whose
    /// external-commit cap is full to a fresh epoch (SPEC §8.1).
    #[serde(default)]
    pub join_floods: Vec<JoinFlood>,
    /// My owner-bound KeyPackage store and the Welcome inboxes my KeyPackages name (SPEC §4,
    /// issues #3, #4).
    #[serde(default)]
    pub kp: KpState,
}

/// My side of owner-bound KeyPackage stores (SPEC §3.2, §4).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct KpState {
    /// This record has used owner-bound stores. False in state from before them: the first
    /// pass then sets `legacy_inbox_until_ms` and fills the new store.
    #[serde(default)]
    pub owned: bool,
    /// Until then (ms), also read the member-wide Welcome inbox of releases before (SPEC
    /// §6.7): an inviter that claimed one of my KeyPackages from the old store posts there.
    #[serde(default)]
    pub legacy_inbox_until_ms: u64,
    /// Welcome inboxes my KeyPackages name, oldest first. The last is the one new
    /// KeyPackages name while it's young and of the current generation.
    #[serde(default)]
    pub inboxes: Vec<InboxRec>,
    /// My last-resort KeyPackage in the current store: its hash reference, and when (ms)
    /// it was deposited.
    #[serde(default)]
    pub last_resort: Option<B64>,
    #[serde(default)]
    pub last_resort_ms: u64,
    /// Last-resort KeyPackages a newer one replaced, with when (ms). OpenMLS keeps a last
    /// resort's private keys after a Welcome uses it; they are deleted once no Welcome can
    /// come for them any more.
    #[serde(default)]
    pub retired_last_resorts: Vec<(B64, u64)>,
}

/// A Welcome inbox named in my KeyPackages (`kdf::inbox_keys`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InboxRec {
    pub secret: Secret32,
    /// The network generation it was made in: a new generation gets a new inbox.
    pub generation: u32,
    pub created_ms: u64,
    /// Last time (ms) a KeyPackage naming it was deposited, or the last resort naming it
    /// was replaced. Read until long after that.
    pub used_ms: u64,
    /// Named by my current last resort: read for as long as that is in the store.
    #[serde(default)]
    pub last_resort: bool,
    pub cursor: u64,
}

/// What I said and heard about the epochs of a network's group and channels (SPEC §8.11).
/// Every list is bounded.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct EpochGossip {
    /// By group ID: the last epoch I told the other members about.
    pub said: Vec<(B64, u64)>,
    /// Authenticator prefixes of my groups' recent epochs (group ID, epoch, prefix), to
    /// check claims about an epoch I have since left.
    pub seen: Vec<(B64, u64, [u8; 16])>,
    /// Claims not checked yet: I haven't reached their epoch.
    pub pending: Vec<EpochClaim>,
    /// (group ID, epoch) I already warned about: one warning each.
    pub warned: Vec<(B64, u64)>,
    /// By peer and group ID: the last epoch of a secret or invite-only channel I told that
    /// peer about, in our query.
    #[serde(default)]
    pub pair_said: Vec<(MemberId, B64, u64)>,
}

/// An open channel's current epoch as far as its join cap goes (SPEC §8.1): how many
/// entries in its mailbox I rejected, when that reached the cap, and how many epochs in a
/// row ended with a full cap.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JoinFlood {
    pub group: B64,
    /// The epoch mailbox counted.
    pub mailbox: MailboxId,
    pub rejected: u32,
    /// When `rejected` reached the cap (ms); 0 while it hasn't.
    pub full_ms: u64,
    /// Epochs in a row, before this one, that ended with a full cap.
    pub streak: u32,
}

/// Another member's `EpochSeen` entry, waiting for me to reach its epoch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpochClaim {
    pub group: B64,
    pub epoch: u64,
    pub auth: [u8; 16],
    pub from: MemberId,
    pub heard_ms: u64,
}

/// A network one of my devices offered me (SPEC §3.2 "Account-wide devices"): the
/// KeyPackage I answered with, kept until its Welcome arrives so a repeated offer gets the
/// same key back, and the Welcome itself until the network's server can be reached.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PendingNetJoin {
    /// The network's group ID.
    pub net: [u8; 16],
    pub server_url: String,
    pub name: String,
    pub member: MemberId,
    pub sig_pub: B64,
    pub key_package: Vec<u8>,
    pub created_ms: u64,
    /// The Welcome (and the network's server ID), once it arrived.
    #[serde(default)]
    pub welcome: Option<(Vec<u8>, ServerNetId)>,
}

/// A removal of one of my devices from a network that couldn't be done when the device was
/// removed elsewhere (its server was unreachable, or the commit failed).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PendingDeviceRemoval {
    /// The device's ID (`DeviceId`), the same on every network.
    pub device_id: [u8; 16],
    /// The network's group ID.
    pub net: [u8; 16],
    pub name: String,
    /// The `Unlink` the recovery key signed for that network when it was typed, if gating
    /// is on there (SPEC §3.3): sent before the removal commit, so the user isn't asked again.
    #[serde(default)]
    pub auth: Option<RecoveryAuth>,
}

/// Serde-friendly NetworkId.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkIdS(pub MemberId);

impl From<NetworkId> for NetworkIdS {
    fn from(n: NetworkId) -> Self {
        NetworkIdS(MemberId(n.0))
    }
}
impl From<NetworkIdS> for NetworkId {
    fn from(n: NetworkIdS) -> Self {
        NetworkId(n.0.0)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PendingJoin {
    /// When the join request was sent (ms); 0 for joins made before this field existed.
    #[serde(default)]
    pub created_ms: u64,
    pub server_url: String,
    pub invite_secret: Secret32,
    pub inviter_fp: Fingerprint,
    pub member: MemberId,
    pub sig_pub: B64,
    pub nick: String,
    pub cursor: MailboxCursor,
    /// A device link (SPEC §3.2): `member` is my existing identity.
    #[serde(default)]
    pub device: bool,
    /// A recovery (SPEC §3.3): `member` is the identity being recovered; the issuer's
    /// Welcome brings this device in as its only leaf.
    #[serde(default)]
    pub recover: bool,
    /// A device link's confirmation code, once the linking device has answered (SPEC §3.2):
    /// the user types it on that device.
    #[serde(default)]
    pub link_code: Option<String>,
}

/// A server in use (added implicitly by creation and invite links).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ServerRec {
    pub url: String,
    pub ttl_secs: u64,
    /// The server's release (`version` in `GET /v2/info`), if it says. Shown to the user and
    /// compared with the newest release to tell when the server needs updating.
    #[serde(default)]
    pub version: Option<String>,
    /// When `/v2/info` was last read (ms since Unix epoch); re-read every so often so a
    /// server updated behind the client's back is noticed.
    #[serde(default)]
    pub info_ms: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct State {
    /// My picture on every network (SPEC §8.14); `id: None` once cleared.
    #[serde(default)]
    pub my_avatar: Option<AvatarRec>,
    pub servers: Vec<ServerRec>,
    pub networks: Vec<NetworkRec>,
    pub pending_joins: Vec<PendingJoin>,
    /// This device's ID (SPEC §3.2): random, for life, told only to my other devices.
    /// Made on first open.
    #[serde(default)]
    pub device_id: Option<[u8; 16]>,
    /// Networks my other devices offered me that I'm not on yet.
    #[serde(default)]
    pub pending_net_joins: Vec<PendingNetJoin>,
    /// Devices of mine removed on one network but not yet on another whose server couldn't
    /// be reached at the time (SPEC §3.2); retried every pass until done.
    #[serde(default)]
    pub pending_device_removals: Vec<PendingDeviceRemoval>,
    /// Messages queued while their server was unreachable, oldest first. Plaintext
    /// intents (encrypted at send time, so epoch changes while offline are fine); this
    /// file is 0600 like the rest of local state.
    #[serde(default)]
    pub outbox: Vec<OutboxEntry>,
    /// Outbox entries given up on (permanent failure), newest last, kept so
    /// `retry_pending` can re-queue them. Capped.
    #[serde(default)]
    pub failed: Vec<OutboxEntry>,
    /// Client protocol this state was written for (`rainshadow_proto::CLIENT_PROTOCOL`);
    /// 0 = written before the field existed (protocol v1).
    #[serde(default)]
    pub protocol: u32,
    /// Local storage layout ([`STATE_LAYOUT`]); 0 = channels keyed by name (before
    /// channels were keyed by group ID), migrated at open.
    #[serde(default)]
    pub layout: u32,
    /// How this device is woken (SPEC §8.9); `None` = notifications off.
    #[serde(default)]
    pub push: Option<crate::push::PushSettings>,
    /// Per-network overrides of `push`.
    #[serde(default)]
    pub push_networks: Vec<(NetworkIdS, crate::push::NetworkPush)>,
    /// What this device calls itself in `/device list` on my other devices.
    #[serde(default)]
    pub device_name: Option<String>,
    /// Account recovery (SPEC §3.3): the account key's public half (X-Wing), from this
    /// device's own setup or a sibling's `RecoveryAccount`. Network bindings are sealed to
    /// it. The key itself is never stored.
    #[serde(default)]
    pub recovery_account_pk: Option<B64>,
    /// When the recovery key was set up (ms), on whichever device did it.
    #[serde(default)]
    pub recovery_setup_ms: Option<u64>,
    /// Whether new bindings ask for the recovery key to remove a device (`None` = yes).
    #[serde(default)]
    pub recovery_gating: Option<bool>,
    /// The user said not to suggest a recovery key again (`/recovery skip`, SPEC §3.3).
    #[serde(default)]
    pub recovery_skipped: bool,
}

/// Current local layout: 1 = channels (buffers, history files, outbox) keyed by group ID.
pub const STATE_LAYOUT: u32 = 1;

/// Which group an outbox entry is for (serde-friendly `GroupRef`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OutboxTarget {
    Network(NetworkIdS),
    /// Layout 0 (by channel name); rewritten to `ChannelGroup` at open.
    Channel(NetworkIdS, String),
    /// A channel by group ID.
    ChannelGroup(NetworkIdS, B64),
    Query(NetworkIdS, MemberId),
    /// My devices group (SPEC §3.2).
    Devices(NetworkIdS),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OutboxEntry {
    /// Message id (fixed at queue time: it depends only on the group id, sender and the
    /// encoded message, none of which change when the epoch does).
    pub id: MsgId,
    pub target: OutboxTarget,
    pub msg: rainshadow_proto::app::AppMessage,
    pub created_ms: u64,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default)]
    pub last_error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Privmsg,
    Action,
    Notice,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StoredLine {
    pub id: Option<MsgId>,
    pub from: Option<MemberId>,
    /// Marker for notices (`-->`, `<--`, `--`); fallback nick otherwise.
    pub nick: String,
    pub ts_ms: u64,
    pub kind: Kind,
    pub text: String,
    pub reply_to: Option<MsgId>,
    pub edited: bool,
    pub reactions: Vec<(String, Vec<MemberId>)>,
    pub mine: bool,
    /// Delivery state of my own lines (absent in older history = sent).
    #[serde(default, skip_serializing_if = "StoredState::is_sent")]
    pub state: StoredState,
    /// A shared file (SPEC §8.8); `text` is then its caption.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<rainshadow_proto::app::FileShare>,
    /// C16: a membership notice's structured form (seam).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<StoredChange>,
    /// C21: my lines: when the server accepted it (ms, local).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_ms: Option<u64>,
    /// C21: who it was sealed for, recorded on this device as it was sealed or opened: a key
    /// into `local::LocalState::rosters`. Absent when this device didn't see the epoch's
    /// members (older history, lines synced from another device, a message from a past
    /// epoch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roster: Option<String>,
}

/// C16: see [`crate::api::MemberChange`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredChange {
    pub kind: ChangeKind,
    #[serde(default)]
    pub member: Option<MemberId>,
    pub nick: String,
    #[serde(default)]
    pub actor: Option<MemberId>,
    #[serde(default)]
    pub actor_nick: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub can_read: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChangeKind {
    Created,
    Joined,
    Added,
    Leaving,
    Left,
    Removing,
    Removed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum StoredState {
    #[default]
    Sent,
    Pending,
    Failed(String),
    /// Discarded by the user: kept in storage (so `seq` positions stay stable) but never
    /// returned by any read API.
    Discarded,
}

impl StoredState {
    pub fn is_sent(&self) -> bool {
        *self == StoredState::Sent
    }

    pub fn is_discarded(&self) -> bool {
        *self == StoredState::Discarded
    }
}

#[derive(Default)]
pub struct Hist {
    pub lines: Vec<StoredLine>,
    pub unread: usize,
    /// Unread lines that mention me (C2).
    pub mentions: usize,
    /// Unseen lines that need me (C14; see `api::ForYouReason`).
    pub for_you: usize,
    pub dirty: bool,
}

/// Stable file key for a buffer's history. Channels by group ID (layout 1).
pub fn buffer_key(b: &BufferId) -> String {
    let canon = match b {
        BufferId::Status => "status".to_string(),
        BufferId::Network(n) => format!("net:{}", hex(&n.0)),
        BufferId::Channel { network, id: group } => {
            format!("channel:{}:{}", hex(&network.0), hex(&group.0))
        }
        BufferId::Query { network, peer } => format!("query:{}:{}", hex(&network.0), peer.to_hex()),
    };
    key_of(&canon)
}

/// Layout 0's key for a channel's history: by name.
pub(crate) fn legacy_channel_key(network: NetworkId, name: &str) -> String {
    key_of(&format!("chan:{}:{name}", hex(&network.0)))
}

fn key_of(canon: &str) -> String {
    let d = Sha256::digest(canon.as_bytes());
    hex(&d[..16])
}

/// Move a layout-0 data dir to layout 1 (channels keyed by group ID): copy each channel's
/// history file to its new name (in an encrypted dir it is re-encrypted, since the name is
/// in the AAD), delete the old files, rewrite outbox targets, then save `state.json` with
/// the new layout. Crash-safe: until `state.json` says layout 1 nothing writes new-named
/// files, so a rerun copies again from any old file still there, and an old file is only
/// deleted once every copy is written. A channel I left keeps its history if an open
/// channel of that name is listed in the directory (as it did under layout 0).
pub fn migrate_layout(paths: &Paths, state: &mut State) -> Result<()> {
    let mut moves: Vec<(String, BufferId)> = Vec::new();
    for n in &state.networks {
        let net: NetworkId = n.id.into();
        let mut seen: Vec<&str> = Vec::new();
        let mine = n.channels.iter().map(|c| (c.name.as_str(), &c.group.group_id.0[..]));
        let listed = n.directory.iter().map(|d| (d.name.as_str(), &d.group_id[..]));
        for (name, gid) in mine.chain(listed) {
            let Some(group) = crate::api::ChannelId::from_slice(gid) else { continue };
            if seen.contains(&name) {
                continue;
            }
            seen.push(name);
            moves.push((legacy_channel_key(net, name), BufferId::Channel { network: net, id: group }));
        }
    }
    let mut old_files = Vec::new();
    for (old, b) in &moves {
        let old_rel = format!("history/{old}.jsonl");
        if let Some(bytes) = paths.read(&old_rel)? {
            paths.write(&Paths::history_rel(b), &bytes)?;
            old_files.push(paths.dir.join(crate::atrest::disk_rel(paths.key.as_ref(), &old_rel)));
        }
    }
    if !old_files.is_empty() {
        sync_dir(&paths.dir.join("history"));
        for f in old_files {
            let _ = std::fs::remove_file(f);
        }
        sync_dir(&paths.dir.join("history"));
    }
    for o in state.outbox.iter_mut().chain(state.failed.iter_mut()) {
        if let OutboxTarget::Channel(n, name) = &o.target {
            let net: NetworkId = (*n).into();
            let gid = state
                .networks
                .iter()
                .find(|x| NetworkId::from(x.id) == net)
                .and_then(|x| x.channels.iter().find(|c| &c.name == name))
                .map(|c| c.group.group_id.clone());
            if let Some(g) = gid {
                o.target = OutboxTarget::ChannelGroup(*n, g);
            }
        }
    }
    state.layout = STATE_LAYOUT;
    paths.save_state(state)
}

fn sync_dir(dir: &Path) {
    if let Ok(f) = std::fs::File::open(dir) {
        let _ = f.sync_all();
    }
}

/// Opaque 16-hex handle for an invite secret (pending joins, invites). One-way, so the
/// handle can be shown and logged without revealing the secret.
pub fn secret_handle(s: &Secret32) -> String {
    let d = Sha256::digest([b"rainshadow/v1/handle".as_slice(), s.0.as_slice()].concat());
    hex(&d[..8])
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub struct Paths {
    pub dir: PathBuf,
    /// The data key when the dir is encrypted (SPEC §9.1); `None` = plaintext.
    pub key: Option<crate::atrest::DataKey>,
    /// Set when an encryption change failed past its commit point and recovering failed
    /// too (SPEC §9.1): `key` may no longer match the disk, so every write is refused until
    /// the client restarts and `Client::open` finishes the migration. Sticky on purpose.
    pub poisoned: bool,
    /// Rollback counters of an encrypted dir (#28); `None` for a plaintext one.
    pub rollback: Option<std::sync::Mutex<crate::atrest::Rollback>>,
}

/// What every refused write says while [`Paths::poisoned`] is set.
pub const POISONED_MSG: &str = "the data dir is part-way through an encryption change that \
    couldn't be finished; nothing more is saved until you restart the client, which finishes it";

pub const STATE_FILE: &str = "state.json";
pub const OPENMLS_FILE: &str = "openmls.json";
/// The UI's own note (the TUI's last open buffer, SPEC §9): a private file like the
/// others, so it is encrypted and counted with them (#28).
pub const UI_STATE_FILE: &str = "tui-state";

impl Paths {
    /// A buffer's history file, relative to the data dir.
    pub fn history_rel(b: &BufferId) -> String {
        format!("history/{}.jsonl", buffer_key(b))
    }
    /// Its path on disk (the name is encrypted in an encrypted dir, `atrest::disk_rel`).
    pub fn history(&self, b: &BufferId) -> PathBuf {
        self.dir.join(crate::atrest::disk_rel(self.key.as_ref(), &Self::history_rel(b)))
    }

    /// Read a private file (decrypted if the dir is encrypted); `None` if it's missing. In
    /// an encrypted dir, a version older than the last one written is refused (#28).
    pub fn read(&self, rel: &str) -> Result<Option<Zeroizing<Vec<u8>>>> {
        match (&self.key, &self.rollback) {
            (Some(k), Some(rb)) => rb.lock().expect("rollback lock").read(&self.dir, rel, k),
            _ => crate::atrest::read_file(&self.dir, rel, self.key.as_ref()),
        }
    }

    /// Write a private file atomically (encrypted if the dir is encrypted). Refused while
    /// [`Paths::poisoned`]: the file would be in a format the next open replaces.
    pub fn write(&self, rel: &str, plain: &[u8]) -> Result<()> {
        if self.poisoned {
            return Err(ClientError::Storage(POISONED_MSG.into()));
        }
        match (&self.key, &self.rollback) {
            (Some(k), Some(rb)) => rb.lock().expect("rollback lock").write(&self.dir, rel, k, plain),
            _ => crate::atrest::write_file(&self.dir, rel, self.key.as_ref(), plain),
        }
    }

    /// After a save: record the rollback counters (#28).
    pub fn flush(&self) -> Result<()> {
        if self.poisoned {
            return Err(ClientError::Storage(POISONED_MSG.into()));
        }
        match (&self.key, &self.rollback) {
            (Some(k), Some(rb)) => rb.lock().expect("rollback lock").flush(&self.dir, k),
            _ => Ok(()),
        }
    }

    pub fn load_state(&self) -> Result<State> {
        match self.read(STATE_FILE)? {
            Some(b) => serde_json::from_slice(&b)
                .map_err(|e| ClientError::Storage(format!("state.json: {e}"))),
            None => Ok(State::default()),
        }
    }

    pub fn save_state(&self, s: &State) -> Result<()> {
        let b = Zeroizing::new(serde_json::to_vec_pretty(s).map_err(|e| ClientError::Storage(e.to_string()))?);
        self.write(STATE_FILE, &b)
    }

    pub fn load_history(&self, b: &BufferId) -> Result<Vec<StoredLine>> {
        match self.read(&Self::history_rel(b))? {
            Some(bytes) => Ok(String::from_utf8_lossy(&bytes)
                .lines()
                .filter(|l| !l.trim().is_empty())
                .filter_map(|l| serde_json::from_str(l).ok())
                .collect()),
            None => Ok(vec![]),
        }
    }

    pub fn save_history(&self, b: &BufferId, lines: &[StoredLine]) -> Result<()> {
        let mut out = Zeroizing::new(String::new());
        for l in lines {
            out.push_str(&serde_json::to_string(l).map_err(|e| ClientError::Storage(e.to_string()))?);
            out.push('\n');
        }
        self.write(&Self::history_rel(b), out.as_bytes())
    }

    pub fn save_histories(&self, h: &mut HashMap<BufferId, Hist>) -> Result<()> {
        for (b, hist) in h.iter_mut() {
            if hist.dirty {
                self.save_history(b, &hist.lines)?;
                hist.dirty = false;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod lock_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn mode(p: &Path) -> u32 {
        std::fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn leftover_lock_file_is_taken_and_made_private() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("lock");
        // What an older build or a crashed client leaves behind: a world-readable file
        // naming a dead pid, with no one holding the flock.
        std::fs::write(&p, "999999").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        let held = lock_data_dir(d.path()).expect("stale lock file must not block");
        assert_eq!(mode(&p), 0o600);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), std::process::id().to_string());
        drop(held);
    }

    #[test]
    fn held_lock_refuses_with_pid_then_frees_on_drop() {
        let d = tempfile::tempdir().unwrap();
        let held = lock_data_dir(d.path()).unwrap();
        assert_eq!(mode(&d.path().join("lock")), 0o600);
        match lock_data_dir(d.path()) {
            Err(ClientError::Locked(m)) => {
                assert!(m.contains(&format!("pid {}", std::process::id())), "{m}")
            }
            other => panic!("expected Locked, got {other:?}"),
        }
        drop(held);
        lock_data_dir(d.path()).expect("lock is free after the holder drops it");
    }
    // The SIGKILL case lives in tests/data_dir_lock.rs: spawning a process from this test
    // binary would let the child briefly inherit other tests' lock fds (fork before exec).
}
