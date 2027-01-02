//! Application messages (SPEC.md §8): the plaintext of MLS application messages.
//! Encoded with postcard; message ID = [`crate::kdf::msg_id`] over the encoded bytes.
//!
//! Sender identity is *not* in here: receivers take it from the MLS sender's credential
//! (the [`MemberId`] in the BasicCredential), which MLS authenticates.

use rand::RngCore;
use serde::{Deserialize, Serialize};

use crate::ids::{Fingerprint, MemberId, MsgId, Secret32, ServerNetId};
use crate::{ProtoError, Result, kdf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppMessage {
    /// Random; makes identical texts get distinct message IDs.
    pub nonce: [u8; 16],
    /// Sender-claimed wall clock, ms since Unix epoch. Display only; never trusted for ordering.
    pub ts_ms: u64,
    pub body: AppBody,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AppBody {
    // ---- any group (network status buffer, channel, query) ----
    /// PRIVMSG. `reply_to` = IRCv3 `+reply` parent; a "thread" is all messages whose
    /// reply chain reaches a root.
    Privmsg { text: String, reply_to: Option<MsgId> },
    /// CTCP ACTION (/me).
    Action { text: String, reply_to: Option<MsgId> },
    /// Edit of the sender's own earlier message. Receivers ignore edits of others' messages.
    Edit { target: MsgId, text: String },
    /// IRCv3-style reaction (`+draft/react`).
    Reaction { target: MsgId, emoji: String, remove: bool },
    /// Channel topic (channels: ops-only if the channel is +t; POC: any member).
    Topic { topic: String },
    /// Sent right before the sender issues an MLS self-remove proposal.
    Part { reason: Option<String> },

    // ---- network group only (ignored elsewhere) ----
    /// Sender sets their nick for this network.
    Nick { nick: String },
    /// A member announces an open channel (adds the directory entry, keyed by name; only
    /// the creator may update it later).
    ChannelAnnounce(ChannelAnnouncement),
    /// Op removes an open channel from the directory.
    ChannelRetire { name: String },
    /// Op grants/revokes op status. Only accepted from current ops.
    Op { member: MemberId, grant: bool },
    /// Full network state. Sent by the adder immediately after a member is added to the
    /// network (first application message of the new epoch), so the newcomer can
    /// bootstrap. Existing members ignore snapshots (state is built from the log).
    StateSnapshot(NetworkSnapshot),

    // ---- appended after v2 shipped: older clients can't decode these and skip them ----
    // (postcard encodes the variant index, so new variants must only ever be appended)
    /// The channel's creator or a network op changes a directory entry's name, mode or
    /// group (SPEC §8.1a). `None` fields stay as they are.
    ChannelUpdate(ChannelUpdate),
    /// Sent by the adder right after `StateSnapshot`: what `ChannelAnnouncement` can't
    /// carry. Accepted once, only from the snapshot's sender.
    ChannelMetaSnapshot(Vec<ChannelMeta>),
    /// A shared file (channels and queries): where to find it and how to read it
    /// (SPEC §8.8). Older clients skip it.
    File(FileShare),
    /// Any group: wake me for this group through the push relay, or stop (SPEC §8.9).
    /// The latest valid one per (group, member) counts. Older clients skip it.
    WakeCap(crate::wake::WakeCap),

    // ---- several devices per member (SPEC §3.2, §8.10) ----
    /// Network group: the sender's client handles members with several devices. A device
    /// can only be linked once every member has sent this (older clients would reject the
    /// second leaf and fork off the network).
    MultiDevice,
    /// Devices group only (from here down): what this device is called in `/device list`.
    DeviceName { name: String },
    /// I read this buffer up to here, on another device.
    ReadMark(ReadMark),
    /// I followed, unfollowed or read a thread, on another device.
    ThreadMark(ThreadSync),
    /// I left this channel (or, for `SyncBuffer::Network`, the network) on another device:
    /// leave it here too.
    Parted(SyncBuffer),
    /// A device asks its siblings for history since `since_ms` (SPEC §8.10). `from`: the
    /// device that should answer (any if `None`).
    HistoryRequest {
        id: [u8; 16],
        since_ms: u64,
        from: Option<Fingerprint>,
    },
    /// The answer: a [`HistoryBundle`] stored like a shared file's chunks under `secret`.
    HistoryBundle {
        request: [u8; 16],
        secret: Secret32,
        size: u64,
        sha256: [u8; 32],
    },

    // ---- one account on every network (SPEC §3.2 "Account-wide devices") ----
    // Devices group only. A device's ID is a random 16 bytes it keeps for life and tells
    // only its siblings, so they can tell "the laptop" apart across networks (its keys
    // differ on each). Nothing outside a devices group ever carries it.
    /// Who this device is, said on joining my devices group and in answer to a newcomer.
    DeviceId { id: [u8; 16] },
    /// I'm on a network that the sibling `to` isn't: send me a KeyPackage for it (with
    /// credential `member`, a fresh key) and I'll add you. `net` is the network group ID.
    NetworkOffer {
        net: [u8; 16],
        server_url: String,
        name: String,
        member: MemberId,
        to: [u8; 16],
    },
    /// The answer to an offer. `replaces`: the key of an earlier answer of mine that never
    /// got its Welcome (remove that leaf in the same commit).
    NetworkKeyPackage {
        net: [u8; 16],
        key_package: Vec<u8>,
        replaces: Option<Vec<u8>>,
    },
    /// The Welcome into `net` for a `NetworkKeyPackage`, carried back the same way (only
    /// the device that made the KeyPackage can open it).
    NetworkWelcome {
        net: [u8; 16],
        welcome: Vec<u8>,
        server_net: ServerNetId,
    },

    // ---- former members (SPEC §7.3, §8.4a) ----
    /// Network group. Sent by the adder right after `StateSnapshot` and
    /// `ChannelMetaSnapshot`: the member IDs that have left or been removed from the
    /// network, so a joiner refuses the same Adds everyone else does (an op re-adding a
    /// kicked member's ID would inherit their messages). Accepted once, only from the
    /// snapshot's sender; merged with what the joiner saw itself. Older clients skip it.
    FormerMembersSnapshot(Vec<MemberId>),

    // ---- account recovery (SPEC §3.3, §8.4a) ----
    /// Network group: the sender's client enforces the recovery rules. Bindings are only
    /// published once every member has sent this (an older client would merge a device
    /// removal that this one rejects, or reject a recovery that this one merges: a fork).
    RecoveryCapable,
    /// Network group: the sender's recovery key on this network. The first one for a
    /// member is accepted from any of their leaves; a replacement must carry the previous
    /// key's signature (`prev_sig`). Older clients skip it.
    RecoveryBinding(crate::recovery::RecoveryBinding),
    /// Network group: a permission signed by a member's recovery key, sent right before
    /// the commit it authorizes. The sender doesn't matter; the signature does.
    RecoveryAuth(crate::recovery::RecoveryAuth),
    /// Network group. Sent by the adder right after `FormerMembersSnapshot`: every current
    /// member's binding. Accepted once, only from the snapshot's sender.
    RecoverySnapshot(Vec<(MemberId, crate::recovery::RecoveryBinding)>),
    /// Devices group only: my account recovery public key (X-Wing), so every device of
    /// mine binds new networks to the same key. Said when a device sets the key up, when
    /// it joins a devices group, and in answer to a newcomer. The first one a device hears
    /// wins; a replacement (the key was rotated) must carry `proof`: this network's
    /// current recovery key's signature over the new public key, which only someone who
    /// typed the old recovery key can make. `gating`: whether new bindings ask for the key
    /// to remove a device (the account's setting, so every device binds alike).
    RecoveryAccount {
        public_key: Vec<u8>,
        proof: Option<Vec<u8>>,
        gating: Option<bool>,
    },

    // ---- notifications (SPEC §8.9) ----
    /// Any group but a devices group: the sender device's wake sender key there (X25519,
    /// fresh per group). Publishers of wake caps give each key a slot, so this device can
    /// wake them. Said once per group, and again when a cap made after that arrives
    /// without a slot for it (its publisher joined since).
    WakeSender { pk: [u8; 32] },

    // ---- epoch gossip (SPEC §8.11) ----
    /// Network group, open channels and queries only: the epochs the sender's device is at
    /// in other groups the recipients can check. In the network group, the sender's open
    /// channels; in an open channel, the network group; in a query, secret and invite-only
    /// channels both members are in. Sent when one of those moves to a new epoch; at most
    /// [`MAX_EPOCH_CLAIMS`] entries. Older clients skip it (releases 0.2.87 to 0.2.94 drop
    /// it in a query).
    EpochSeen(Vec<EpochSeen>),

    // ---- webhooks (SPEC §8.12) ----
    /// Channels only: a webhook was made here. Accepted from the channel's creator or a
    /// network op in a listed channel, from any member in a secret one. Older clients skip
    /// it, and skip the hook's entries as an envelope version they don't know.
    Hook(crate::hook::HookAnnounce),
    /// Channels only: the hook's delegated key was rotated (after a removal). Accepted from
    /// anyone who may make a hook here, and only if the certificate extends the chain.
    HookKey(crate::hook::HookRotate),
    /// Channels only: the hook is gone (its creator or an op deleted it at the server).
    HookRemove { hook_id: crate::hook::HookId },
    /// Channels only: the sender got entries for this hook but doesn't have it (it missed
    /// the `Hook` message, e.g. on a release that predates webhooks). Anyone who may make a
    /// hook here and has it re-announces, staggered as after an add. Older clients skip it.
    HookAsk { hook_id: crate::hook::HookId },

    // ---- bots (SPEC §8.13) ----
    /// Network group: the sender is a bot, an always-on member run by a gateway
    /// (`rainshadow-bot`). `about`: what it does, as its operator put it (at most
    /// [`MAX_BOT_ABOUT`] bytes, may be empty). Said once per network and again after each
    /// newcomer joins. A claim, not a proof: a client that doesn't send it looks human.
    /// Older clients skip it.
    Bot { about: String },
    /// Channels and queries, from a bot only: what it is doing right now ("thinking…",
    /// "searching email…"), shown beside the composer until it says something, clears it,
    /// or stops refreshing it (SPEC §8.13). `text`: `None` clears it, `Some("")` is a
    /// plain "thinking…", otherwise at most [`crate::names::MAX_ACTIVITY_LEN`] bytes.
    /// `thread`: the thread root it is working in, if any. Never stored, never wakes
    /// anyone; receivers ignore it from members who haven't said they are bots, and once
    /// it is old. Older clients skip it.
    Activity { text: Option<String>, thread: Option<MsgId> },

    // ---- avatars (SPEC §8.14) ----
    /// Network group: the sender's picture, shown beside their nick, or `image: None` once
    /// cleared. The newest `set_ms` per member wins. Said when set, at bootstrap, and again
    /// after each newcomer joins (or a member links a device: neither can read what was said
    /// before its Welcome). Older clients skip it.
    Avatar(crate::avatar::Avatar),

    // ---- my sidebar layout (SPEC §8.10) ----
    /// Devices group only: the order I put my networks in (network group IDs; networks not
    /// listed go after, in the order I joined them). Said on every network, since there is no
    /// account-wide group. The newest `at_ms` wins. Older clients skip it.
    NetworkOrder { nets: Vec<[u8; 16]>, at_ms: u64 },
    /// Devices group only: how I arranged this network's channels: my own sections, in
    /// order, each with its channels (group IDs) in order. No one else sees it. Empty
    /// `sections`: back to the channels' shared groups. The newest `at_ms` wins. Older
    /// clients skip it.
    ChannelLayout { sections: Vec<LayoutSection>, at_ms: u64 },
}

/// Most sections in one [`AppBody::ChannelLayout`], and the longest section name (bytes).
pub const MAX_LAYOUT_SECTIONS: usize = 64;
pub const MAX_SECTION_NAME: usize = 64;

/// One of my sidebar sections (SPEC §8.10). `name` empty: the unnamed one at the top.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayoutSection {
    pub name: String,
    pub channels: Vec<Vec<u8>>,
}

/// Longest [`AppBody::Bot`] `about`, in bytes.
pub const MAX_BOT_ABOUT: usize = 200;

/// Entries in one [`AppBody::EpochSeen`].
pub const MAX_EPOCH_CLAIMS: usize = 64;
/// Bytes of the epoch authenticator an [`EpochSeen`] carries.
pub const EPOCH_AUTH_PREFIX: usize = 16;

/// One group's epoch and the start of its epoch authenticator (RFC 9420 §8.7) as the
/// sender's device sees them (SPEC §8.11). Two members at the same epoch of the same group
/// have the same authenticator unless the server showed them different commits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpochSeen {
    pub group: Vec<u8>,
    pub epoch: u64,
    pub auth: [u8; EPOCH_AUTH_PREFIX],
}

/// A buffer named the same way on all of a member's devices: a channel is its group, a
/// query its peer.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SyncBuffer {
    Network,
    Channel(Vec<u8>),
    Query(MemberId),
}

/// Read position: up to and including `upto` (or the first line after `upto_ts` if this
/// device doesn't have that line). The newest `at_ms` wins.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadMark {
    pub buffer: SyncBuffer,
    pub upto: Option<MsgId>,
    pub upto_ts: u64,
    pub at_ms: u64,
}

/// A thread's follow state and how far it was read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadSync {
    pub buffer: SyncBuffer,
    pub root: MsgId,
    pub seen_upto: Option<MsgId>,
    pub seen_ts: u64,
    pub following: bool,
    pub muted: bool,
    pub at_ms: u64,
}

/// History sent from one device to another: the chat lines of each buffer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryBundle {
    pub buffers: Vec<(SyncBuffer, Vec<HistoryLine>)>,
    /// Webhook entries (SPEC §8.12), which have no member sender. After `buffers` so an
    /// older client, which stops reading there, still takes the rest.
    pub hooks: Vec<(SyncBuffer, Vec<HookHistoryLine>)>,
}

/// What a bundle from a client before hook history decodes as.
#[derive(Deserialize)]
struct HistoryBundleV1 {
    buffers: Vec<(SyncBuffer, Vec<HistoryLine>)>,
}

/// A webhook entry as a channel shows it: the hook's name stands for the sender.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookHistoryLine {
    pub id: MsgId,
    pub hook: String,
    pub ts_ms: u64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryLine {
    pub id: MsgId,
    pub from: MemberId,
    pub ts_ms: u64,
    pub action: bool,
    pub text: String,
    pub reply_to: Option<MsgId>,
    pub edited: bool,
    pub reactions: Vec<(String, Vec<MemberId>)>,
    pub file: Option<FileShare>,
}

impl HistoryBundle {
    pub fn encode(&self) -> Vec<u8> {
        postcard::to_stdvec(self).expect("HistoryBundle encoding is infallible")
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        postcard::from_bytes(bytes)
            .or_else(|_| {
                postcard::from_bytes::<HistoryBundleV1>(bytes).map(|b| Self {
                    buffers: b.buffers,
                    hooks: Vec::new(),
                })
            })
            .map_err(|e| ProtoError::Encoding(e.to_string()))
    }
}

/// A file shared in a channel or query. The chunks live in server slots derived from
/// `secret` ([`crate::files::chunk_keys`]); this message is the only place the secret is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileShare {
    /// Display and save name; must equal [`crate::files::sanitize_file_name`] of itself.
    pub name: String,
    /// Sender's media type. Informational: receivers sniff the bytes before rendering.
    pub mime: String,
    /// Bytes; at most [`crate::files::MAX_FILE_SIZE`]. Gives the chunk count.
    pub size: u64,
    /// Root of the chunk slot IDs and seal keys.
    pub secret: Secret32,
    /// SHA-256 of the whole file, checked after download.
    pub sha256: [u8; 32],
    /// Optional text sent with the file (≤ `MAX_TEXT_LEN`); empty = none.
    pub caption: String,
    pub reply_to: Option<MsgId>,
}

impl FileShare {
    /// Receivers drop a share that fails this; senders never build one.
    pub fn is_valid(&self) -> bool {
        use crate::files;
        !self.name.is_empty()
            && files::sanitize_file_name(&self.name) == self.name
            && files::valid_mime(&self.mime)
            && self.size <= files::MAX_FILE_SIZE
            && self.caption.len() <= crate::names::MAX_TEXT_LEN
    }
}

/// Change to a listed channel's directory entry, addressed by group ID (names change).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelUpdate {
    pub group_id: Vec<u8>,
    /// New name (with `#`); must be free in the directory.
    pub name: Option<String>,
    /// Listed but joined only by invitation (members stop publishing join info).
    pub invite_only: Option<bool>,
    /// Sidebar group; `Some("")` files it under no group.
    pub group: Option<String>,
}

/// Directory metadata of one listed channel, beyond its `ChannelAnnouncement`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelMeta {
    pub group_id: Vec<u8>,
    pub invite_only: bool,
    /// Empty = no group.
    pub group: String,
}

/// Directory entry for an open channel. Only open channels are announced; closed channels
/// never appear in the directory, nor anywhere else in the network group (SPEC §8.2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelAnnouncement {
    /// Includes the leading `#`.
    pub name: String,
    pub topic: String,
    /// Must equal the sender of the announcement (receivers drop it otherwise).
    pub created_by: MemberId,
    /// The channel's MLS group ID. Binds the name to one group: joiners reject GroupInfo
    /// and Welcomes for this name that carry any other group ID (SPEC §8.1).
    pub group_id: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkSnapshot {
    pub network_name: String,
    /// The network's ID on its server (SPEC §7.1).
    pub server_network: ServerNetId,
    /// Current generation (SPEC §7.4) of the two secrets below.
    pub generation: u32,
    /// Root for per-member KP stores, Welcome inboxes and open-channel join slots.
    /// Rotates on every removal.
    pub network_secret: Secret32,
    /// Authorizes writes in the network's scope on the server. Rotates with the secret.
    pub write_key: Secret32,
    pub nicks: Vec<(MemberId, String)>,
    pub ops: Vec<MemberId>,
    pub channels: Vec<ChannelAnnouncement>,
}

impl AppMessage {
    pub fn new(body: AppBody) -> Self {
        let mut nonce = [0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut nonce);
        let ts_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        Self { nonce, ts_ms, body }
    }

    pub fn encode(&self) -> Vec<u8> {
        postcard::to_stdvec(self).expect("AppMessage encoding is infallible")
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        postcard::from_bytes(bytes).map_err(|e| ProtoError::Encoding(e.to_string()))
    }

    /// Encode and compute the message ID in one go.
    pub fn encode_with_id(&self, group_id: &[u8], sender: &MemberId) -> (Vec<u8>, MsgId) {
        let bytes = self.encode();
        let id = kdf::msg_id(group_id, sender, &bytes);
        (bytes, id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hook lines ride after `buffers`: a bundle from an older client still decodes, and an
    /// older client reads a new bundle's member lines and ignores the rest.
    #[test]
    fn history_bundles_cross_versions() {
        #[derive(Serialize)]
        struct V1<'a> {
            buffers: &'a Vec<(SyncBuffer, Vec<HistoryLine>)>,
        }
        let line = HistoryLine {
            id: MsgId::random(),
            from: MemberId::random(),
            ts_ms: 5,
            action: false,
            text: "hi".into(),
            reply_to: None,
            edited: false,
            reactions: vec![],
            file: None,
        };
        let b = HistoryBundle {
            buffers: vec![(SyncBuffer::Channel(vec![1; 16]), vec![line])],
            hooks: vec![(
                SyncBuffer::Channel(vec![1; 16]),
                vec![HookHistoryLine { id: MsgId::random(), hook: "ci".into(), ts_ms: 6, text: "build passed".into() }],
            )],
        };
        assert_eq!(HistoryBundle::decode(&b.encode()).unwrap(), b);
        let old = postcard::to_stdvec(&V1 { buffers: &b.buffers }).unwrap();
        let got = HistoryBundle::decode(&old).unwrap();
        assert_eq!(got.buffers, b.buffers);
        assert!(got.hooks.is_empty());
        let as_old: HistoryBundleV1 = postcard::from_bytes(&b.encode()).unwrap();
        assert_eq!(as_old.buffers, b.buffers);
    }

    /// Appending variants must not move the old ones: a v2 `StateSnapshot`/`Topic` still
    /// decodes to the same index, and old decoders fail cleanly on the new ones.
    #[test]
    fn appended_variants_keep_old_indices() {
        let t = AppMessage::new(AppBody::Topic { topic: "x".into() });
        let b = t.encode();
        // nonce (16) + ts_ms varint, then the variant index.
        let idx_at = 16 + postcard::to_stdvec(&t.ts_ms).unwrap().len();
        assert_eq!(b[idx_at], 4);
        let u = AppMessage::new(AppBody::ChannelUpdate(ChannelUpdate {
            group_id: vec![1; 16],
            name: Some("#b".into()),
            invite_only: Some(true),
            group: None,
        }));
        assert_eq!(AppMessage::decode(&u.encode()).unwrap(), u);
        let m = AppMessage::new(AppBody::ChannelMetaSnapshot(vec![ChannelMeta {
            group_id: vec![2; 16],
            invite_only: false,
            group: "Projects".into(),
        }]));
        assert_eq!(AppMessage::decode(&m.encode()).unwrap(), m);
        let f = AppMessage::new(AppBody::File(FileShare {
            name: "a.png".into(),
            mime: "image/png".into(),
            size: 3,
            secret: Secret32::random(),
            sha256: [0; 32],
            caption: String::new(),
            reply_to: None,
        }));
        let b = f.encode();
        assert_eq!(b[idx_at], 13);
        assert_eq!(AppMessage::decode(&b).unwrap(), f);
        let fm = AppMessage::new(AppBody::FormerMembersSnapshot(vec![MemberId::random()]));
        let b = fm.encode();
        assert_eq!(b[idx_at], 26);
        assert_eq!(AppMessage::decode(&b).unwrap(), fm);
        let rc = AppMessage::new(AppBody::RecoveryCapable);
        assert_eq!(rc.encode()[idx_at], 27, "recovery messages come after former members");
        let ra = AppMessage::new(AppBody::RecoveryAccount { public_key: vec![1; 8], proof: None, gating: Some(true) });
        let b = ra.encode();
        assert_eq!(b[idx_at], 31);
        assert_eq!(AppMessage::decode(&b).unwrap(), ra);
        let bot = AppMessage::new(AppBody::Bot { about: "CI results".into() });
        let b = bot.encode();
        assert_eq!(b[idx_at], 38);
        assert_eq!(AppMessage::decode(&b).unwrap(), bot);
        let act = AppMessage::new(AppBody::Activity { text: Some("searching email".into()), thread: Some(MsgId::random()) });
        let b = act.encode();
        assert_eq!(b[idx_at], 39);
        assert_eq!(AppMessage::decode(&b).unwrap(), act);
        let av = AppMessage::new(AppBody::Avatar(crate::avatar::Avatar { image: Some(vec![1, 2, 3]), set_ms: 7 }));
        let b = av.encode();
        assert_eq!(b[idx_at], 40, "appended last");
        assert_eq!(AppMessage::decode(&b).unwrap(), av);
    }

    /// A client from before `Activity` can't decode it and skips the message (the engine
    /// drops whatever fails to decode), rather than misreading it as another body.
    #[test]
    fn activity_is_unknown_to_older_clients() {
        #[derive(Deserialize)]
        #[allow(dead_code)]
        enum OldBody {
            Privmsg { text: String, reply_to: Option<MsgId> },
        }
        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct OldMessage {
            nonce: [u8; 16],
            ts_ms: u64,
            body: OldBody,
        }
        let act = AppMessage::new(AppBody::Activity { text: None, thread: None });
        assert!(postcard::from_bytes::<OldMessage>(&act.encode()).is_err());
        let hi = AppMessage::new(AppBody::Privmsg { text: "hi".into(), reply_to: None });
        assert!(postcard::from_bytes::<OldMessage>(&hi.encode()).is_ok());
    }

    #[test]
    fn roundtrip() {
        let m = AppMessage::new(AppBody::StateSnapshot(NetworkSnapshot {
            network_name: "fnet".into(),
            server_network: ServerNetId::random(),
            generation: 2,
            network_secret: Secret32::random(),
            write_key: Secret32::random(),
            nicks: vec![(MemberId::random(), "vince".into())],
            ops: vec![],
            channels: vec![ChannelAnnouncement {
                name: "#general".into(),
                topic: "hi".into(),
                created_by: MemberId::random(),
                group_id: vec![7; 16],
            }],
        }));
        let b = m.encode();
        assert_eq!(AppMessage::decode(&b).unwrap(), m);
        let s = MemberId::random();
        let (b2, id) = m.encode_with_id(b"gid", &s);
        assert_eq!(b, b2);
        assert_eq!(id, kdf::msg_id(b"gid", &s, &b));
    }
}
